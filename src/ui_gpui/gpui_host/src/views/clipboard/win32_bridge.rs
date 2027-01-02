// ─────────────────────────────────────────────────────────────────────────────
// views/clipboard/win32_bridge.rs — GPUI 剪贴板窗口 Win32 深度融合与安全子类
//
// 100% 承袭 Tools3000 剪贴板悬浮窗全部历史修复与系统铁律：
//   1. 无焦点悬浮（WS_EX_NOACTIVATE + WS_EX_TOOLWINDOW + WM_MOUSEACTIVATE -> MA_NOACTIVATE）；
//   2. 跨系统圆角双保险（Win11 纯硬件 DWMWCP_ROUND，Win10/Server/RDP 自动 RGN 降级，最大化 0 圆角）
//      + 无边框非客户区保护（WM_NCCALCSIZE / WM_GETMINMAXINFO / WM_STYLECHANGING / WM_NCACTIVATE / 条件 WM_NCPAINT）；
//   3. WM_CLOSE 0ms 隐藏（绝不销毁热窗）+ WM_QUERYENDSESSION/WM_ENDSESSION 0ms 放行关机；
//   4. KeyboardPipeline 拦截 SC_KEYMENU / SC_CONTEXTHELP / WM_HELP / WM_MENUCHAR；
//   5. IME 组合态追踪 + ImmGetCompositionStringW 实时自愈；
//   6. WM_SETTINGCHANGE / WM_THEMECHANGED / WM_SYSCOLORCHANGE / WM_DWMCOMPOSITIONCHANGED 热同步；
//   7. WM_CLIP_BEGIN_NATIVE_DRAG / WM_CLIP_BEGIN_PIN_DRAG 脱离 GPUI 借用栈于顶层消息泵同步派发；
//   8. 异步 WM_SYSCOMMAND SC_MOVE 拖移与 8 向 SC_SIZE 缩放 + 两阶段跨混合 DPI 精准落位。
// ─────────────────────────────────────────────────────────────────────────────

use std::cell::RefCell;
use std::collections::HashSet;
use std::ffi::c_void;
use std::rc::Rc;
use std::sync::atomic::{AtomicBool, AtomicI32, AtomicIsize, AtomicU32, AtomicU64, Ordering};
use std::sync::{Mutex, OnceLock};

use serde_json::{json, Value};
use t3k_clipboard_ui_core::win32_policy::{
    ensure_resizable_frameless_style, resolve_win32_enter_fallback_key,
    resolve_win32_shortcut_command, should_emit_window_activated, should_emit_window_deactivated,
    should_notify_capabilities_refresh, strip_frameless_caption_style, strip_frameless_ex_style,
    theme_background_colorref_for_contrast, LocalWin32Event, MIN_WINDOW_HEIGHT_DIP,
    MIN_WINDOW_WIDTH_DIP,
};
use tools3000_win32_shell::{
    apply_dwm_surface_backdrop, cleanup_dwm_backdrop_cache,
    ensure_resizable_frameless_style_in_place, hit_test_8way_with_top_edge, is_resize_hit_test,
    strip_no_activate_style_in_place, DwmBackdropMode, NoActivateDragSession, NoActivateDragStep,
    DEFAULT_RESIZE_CORNER_DIP, DEFAULT_RESIZE_EDGE_DIP,
    DEFAULT_TOP_RESIZE_EDGE_WITH_DRAG_STRIP_DIP, NO_ACTIVATE_DRAG_TIMER_ID,
};
use windows::core::BOOL;
use windows::Win32::Foundation::{COLORREF, HWND, LPARAM, LRESULT, POINT, RECT, WPARAM};
use windows::Win32::Graphics::Dwm::{
    DwmGetWindowAttribute, DwmIsCompositionEnabled, DwmSetWindowAttribute,
    DWMWA_NCRENDERING_ENABLED, DWMWA_USE_IMMERSIVE_DARK_MODE, DWMWA_WINDOW_CORNER_PREFERENCE,
    DWMWCP_DONOTROUND, DWMWCP_ROUND,
};
use windows::Win32::Graphics::Gdi::{
    CreateRoundRectRgn, CreateSolidBrush, DeleteObject, FillRect, GetMonitorInfoW,
    MonitorFromPoint, MonitorFromWindow, ScreenToClient, SetWindowRgn, HDC, MONITORINFO,
    MONITOR_DEFAULTTONEAREST,
};
use windows::Win32::System::LibraryLoader::{GetModuleHandleW, GetProcAddress, LoadLibraryW};
use windows::Win32::System::Threading::{AttachThreadInput, GetCurrentThreadId};
use windows::Win32::UI::Controls::WM_MOUSELEAVE;
use windows::Win32::UI::HiDpi::GetDpiForWindow;
use windows::Win32::UI::Input::KeyboardAndMouse::{
    GetAsyncKeyState, GetDoubleClickTime, GetFocus, GetKeyState, ReleaseCapture, SetActiveWindow,
    SetFocus, TrackMouseEvent, TME_LEAVE, TRACKMOUSEEVENT, VK_CONTROL, VK_ESCAPE, VK_LBUTTON,
    VK_LWIN, VK_MBUTTON, VK_MENU, VK_RBUTTON, VK_RWIN, VK_SHIFT,
};
use windows::Win32::UI::Shell::{DefSubclassProc, RemoveWindowSubclass, SetWindowSubclass};
use windows::Win32::UI::WindowsAndMessaging::{
    AllowSetForegroundWindow, BringWindowToTop, DefWindowProcW, GetClientRect, GetCursorPos,
    GetForegroundWindow, GetSystemMetrics, GetWindowLongPtrW, GetWindowRect,
    GetWindowThreadProcessId, IsChild, IsIconic, IsWindow, IsWindowVisible, IsZoomed,
    LockSetForegroundWindow, PostMessageW, SendMessageTimeoutW, SetForegroundWindow,
    SetWindowLongPtrW, SetWindowPos, ShowWindow, ShowWindowAsync, SwitchToThisWindow, ASFW_ANY,
    GWL_EXSTYLE, GWL_STYLE, HTCLIENT, HWND_NOTOPMOST, HWND_TOPMOST, LSFW_UNLOCK, MA_ACTIVATE,
    MA_NOACTIVATE, MINMAXINFO, MNC_CLOSE, NCCALCSIZE_PARAMS, SC_CONTEXTHELP, SC_KEYMENU,
    SIZE_MAXIMIZED, SIZE_MINIMIZED, SIZE_RESTORED, SMTO_ABORTIFHUNG, SM_REMOTESESSION,
    SM_SWAPBUTTON, STYLESTRUCT, SWP_FRAMECHANGED, SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOSIZE,
    SWP_NOZORDER, SWP_SHOWWINDOW, SW_HIDE, SW_MAXIMIZE, SW_RESTORE, SW_SHOWNOACTIVATE,
    WA_INACTIVE, WM_ACTIVATE, WM_APP, WM_CANCELMODE, WM_CAPTURECHANGED, WM_CLOSE, WM_DPICHANGED,
    WM_DWMCOMPOSITIONCHANGED, WM_ENDSESSION, WM_ENTERSIZEMOVE, WM_ERASEBKGND, WM_EXITSIZEMOVE,
    WM_GETMINMAXINFO, WM_HELP, WM_KEYDOWN, WM_LBUTTONDBLCLK, WM_LBUTTONDOWN, WM_LBUTTONUP,
    WM_MENUCHAR, WM_MOUSEACTIVATE, WM_MOUSEMOVE, WM_NCACTIVATE, WM_NCCALCSIZE, WM_NCDESTROY,
    WM_NCHITTEST, WM_NCLBUTTONDBLCLK, WM_NCLBUTTONDOWN, WM_NCPAINT, WM_NULL, WM_QUERYENDSESSION,
    WM_RBUTTONDOWN, WM_RBUTTONUP, WM_SETCURSOR, WM_SETTINGCHANGE, WM_SIZE, WM_STYLECHANGING,
    WM_SYSCOMMAND, WM_SYSKEYDOWN, WM_TIMER, WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW, WS_EX_TOPMOST,
};

const CLIP_SUBCLASS_ID: usize = 0x5433_4743; // "T3GC"
const WM_CLIP_BEGIN_NATIVE_DRAG: u32 = WM_APP + 0x51;
const WM_CLIP_BEGIN_PIN_DRAG: u32 = WM_APP + 0x52;
const WM_CLIP_ENTER_FALLBACK: u32 = WM_APP + 0x54;
const WM_CLIP_ESCAPE_FALLBACK: u32 = WM_APP + 0x55;
/// 高权限 P1 `WH_MOUSE_LL` / `WH_KEYBOARD_LL` 向下投递的跨 UIPI 外部物理松手、取消与无焦修饰键透传消息（与 `overlay_nav.rs` 严格对齐）
pub const WM_CLIP_EXTERNAL_POINTER_UP: u32 = WM_APP + 0x56;
pub const WM_CLIP_EXTERNAL_DRAG_CANCEL: u32 = WM_APP + 0x57;
pub const WM_CLIP_EXTERNAL_POINTER_MODS: u32 = WM_APP + 0x58;

const WM_IME_STARTCOMPOSITION_MSG: u32 = 0x010D;
const WM_IME_ENDCOMPOSITION_MSG: u32 = 0x010E;
const WM_SYSCOLORCHANGE_MSG: u32 = 0x0015;
const WM_THEMECHANGED_MSG: u32 = 0x031A;
const VK_PROCESSKEY_CODE: u16 = 0x00E5;
const GCS_COMPSTR: u32 = 0x0008;

static CLIP_NO_ACTIVATE_MODE: AtomicBool = AtomicBool::new(true);
static CLIP_ACTIVE_HWND: AtomicIsize = AtomicIsize::new(0);
static CLIP_SHOW_EPOCH: AtomicU64 = AtomicU64::new(0);
static CLIP_IN_SIZE_MOVE: AtomicBool = AtomicBool::new(false);
static CLIP_USING_WIN10_RGN: AtomicBool = AtomicBool::new(false);
static CLIP_IME_COMPOSING: AtomicBool = AtomicBool::new(false);
static CLIP_LAST_DARK: AtomicBool = AtomicBool::new(false);
static CLIP_LAST_MAXIMIZED: AtomicBool = AtomicBool::new(false);
static CLIP_LAST_DWM_MODE: AtomicU32 = AtomicU32::new(0);
static CLIP_TRANSLUCENT_BACKDROP: AtomicBool = AtomicBool::new(false);
static CLIP_TRACKING_MOUSE_LEAVE: AtomicBool = AtomicBool::new(false);
static CLIP_SUPPRESS_DEACTIVATE_NOTIFY: AtomicBool = AtomicBool::new(false);
static CLIP_OS_SHUTDOWN_IN_PROGRESS: AtomicBool = AtomicBool::new(false);
static CLIP_LAST_CAPS_REVISION: AtomicU64 = AtomicU64::new(0);
static UNDO_TOAST_ACTIVE: AtomicBool = AtomicBool::new(false);
static CLIP_SEARCH_RECT_LEFT: AtomicI32 = AtomicI32::new(0);
static CLIP_SEARCH_RECT_TOP: AtomicI32 = AtomicI32::new(0);
static CLIP_SEARCH_RECT_RIGHT: AtomicI32 = AtomicI32::new(0);
static CLIP_SEARCH_RECT_BOTTOM: AtomicI32 = AtomicI32::new(0);
static CLIP_DETAIL_RECT_LEFT: AtomicI32 = AtomicI32::new(0);
static CLIP_DETAIL_RECT_TOP: AtomicI32 = AtomicI32::new(0);
static CLIP_DETAIL_RECT_RIGHT: AtomicI32 = AtomicI32::new(0);
static CLIP_DETAIL_RECT_BOTTOM: AtomicI32 = AtomicI32::new(0);
static CLIP_MODAL_TYPING_ACTIVE: AtomicBool = AtomicBool::new(false);
static CLIP_LAST_TYPING_ZONES_HASH: AtomicU64 = AtomicU64::new(0);
static CLIP_LAST_REQUEST_FOCUS_MS: AtomicU64 = AtomicU64::new(0);
static CLIP_LAST_RESYNC_SIZE_PACKED: AtomicU64 = AtomicU64::new(0);
static CLIP_RESIZE_ENABLED: AtomicBool = AtomicBool::new(true);
static CLIP_MIN_WIDTH_DIP: AtomicI32 = AtomicI32::new(MIN_WINDOW_WIDTH_DIP);
/// 内核鼠标消息 `wParam` 与高权限 P1 `WH_MOUSE_LL` 透传实时锁存的修饰键位图（`MK_SHIFT | MK_CONTROL`），
/// 彻底绕开无焦 (`WS_EX_NOACTIVATE`) 及 High-IL 前景跨 UIPI 场景下 GPUI `GetKeyState` 返回 0 的盲区。
const MK_SHIFT_FLAG: u32 = 0x0004;
const MK_CONTROL_FLAG: u32 = 0x0008;
static LAST_POINTER_MOD_FLAGS: AtomicU32 = AtomicU32::new(0);
static EXTERNAL_POINTER_MOD_FLAGS: AtomicU32 = AtomicU32::new(0);

#[inline]
pub const fn extract_pointer_mod_flags(wparam_low: u32) -> u32 {
    wparam_low & (MK_SHIFT_FLAG | MK_CONTROL_FLAG)
}

#[inline]
pub fn last_pointer_had_ctrl() -> bool {
    let flags = LAST_POINTER_MOD_FLAGS.load(Ordering::Acquire)
        | EXTERNAL_POINTER_MOD_FLAGS.load(Ordering::Acquire);
    (flags & MK_CONTROL_FLAG) != 0
}

#[inline]
pub fn last_pointer_had_shift() -> bool {
    let flags = LAST_POINTER_MOD_FLAGS.load(Ordering::Acquire)
        | EXTERNAL_POINTER_MOD_FLAGS.load(Ordering::Acquire);
    (flags & MK_SHIFT_FLAG) != 0
}

const REQUEST_FOCUS_COALESCE_MS: u64 = 24;

static PENDING_NATIVE_DRAG_ITEM_IDS: OnceLock<Mutex<Vec<u64>>> = OnceLock::new();
static PENDING_PIN_DRAG_ITEM_ID: AtomicU64 = AtomicU64::new(0);
static PENDING_PIN_DRAG_TRIGGER: AtomicU32 = AtomicU32::new(0);

static ESCAPE_HANDLED_BY_GPUI: AtomicBool = AtomicBool::new(false);
static ESCAPE_FALLBACK_POSTED: AtomicBool = AtomicBool::new(false);
static ENTER_HANDLED_BY_GPUI: AtomicBool = AtomicBool::new(false);
static ENTER_FALLBACK_POSTED: AtomicBool = AtomicBool::new(false);
static ENTER_FALLBACK_SHIFT: AtomicBool = AtomicBool::new(false);

pub type HostEventSink = Rc<dyn Fn(&str, Value) + 'static>;
pub type LocalEventSink = Rc<dyn Fn(LocalWin32Event) + 'static>;
pub type NativeDragSink = Rc<dyn Fn(HWND, Vec<u64>, bool) + 'static>;
pub type PinDragSink = Rc<dyn Fn(HWND, u64, u32, bool) + 'static>;
pub type CloseRequestSink = Rc<dyn Fn() + 'static>;
pub type EscapeFallbackSink = Rc<dyn Fn() + 'static>;

fn pending_native_drag_ids_lock() -> &'static Mutex<Vec<u64>> {
    PENDING_NATIVE_DRAG_ITEM_IDS.get_or_init(|| Mutex::new(Vec::new()))
}

thread_local! {
    static SUBCLASSED_HWNDS: RefCell<HashSet<isize>> = RefCell::new(HashSet::new());
    static HOST_EVENT_SINK: RefCell<Option<HostEventSink>> = RefCell::new(None);
    static LOCAL_EVENT_SINK: RefCell<Option<LocalEventSink>> = RefCell::new(None);
    static NATIVE_DRAG_SINK: RefCell<Option<NativeDragSink>> = RefCell::new(None);
    static PIN_DRAG_SINK: RefCell<Option<PinDragSink>> = RefCell::new(None);
    static CLOSE_REQUEST_SINK: RefCell<Option<CloseRequestSink>> = RefCell::new(None);
    static ESCAPE_FALLBACK_SINK: RefCell<Option<EscapeFallbackSink>> = RefCell::new(None);
    static CLIP_NO_ACTIVATE_DRAG: RefCell<NoActivateDragSession> =
        const { RefCell::new(NoActivateDragSession::new()) };
}

pub fn set_host_event_sink(sink: Option<HostEventSink>) {
    HOST_EVENT_SINK.with(|c| *c.borrow_mut() = sink);
}

pub fn set_local_event_sink(sink: Option<LocalEventSink>) {
    LOCAL_EVENT_SINK.with(|c| *c.borrow_mut() = sink);
}

pub fn set_native_drag_sink(sink: Option<NativeDragSink>) {
    NATIVE_DRAG_SINK.with(|c| *c.borrow_mut() = sink);
}

pub fn set_pin_drag_sink(sink: Option<PinDragSink>) {
    PIN_DRAG_SINK.with(|c| *c.borrow_mut() = sink);
}

pub fn set_close_request_sink(sink: Option<CloseRequestSink>) {
    CLOSE_REQUEST_SINK.with(|c| *c.borrow_mut() = sink);
}

pub fn set_escape_fallback_sink(sink: Option<EscapeFallbackSink>) {
    ESCAPE_FALLBACK_SINK.with(|c| *c.borrow_mut() = sink);
}

pub fn cleanup_thread_local_sinks() {
    set_host_event_sink(None);
    set_local_event_sink(None);
    set_native_drag_sink(None);
    set_pin_drag_sink(None);
    set_close_request_sink(None);
    set_escape_fallback_sink(None);
    CLIP_IN_SIZE_MOVE.store(false, Ordering::Release);
    CLIP_NO_ACTIVATE_DRAG.with(|d| d.borrow_mut().reset());
    CLIP_IME_COMPOSING.store(false, Ordering::Release);
    if let Ok(mut g) = pending_native_drag_ids_lock().lock() {
        g.clear();
    }
    PENDING_PIN_DRAG_ITEM_ID.store(0, Ordering::Release);
    PENDING_PIN_DRAG_TRIGGER.store(0, Ordering::Release);
    CLIP_SUPPRESS_DEACTIVATE_NOTIFY.store(false, Ordering::Release);
    UNDO_TOAST_ACTIVE.store(false, Ordering::Release);
}

fn emit_host(method: &str, payload: Value) {
    let cb = HOST_EVENT_SINK.with(|c| c.borrow().clone());
    if let Some(f) = cb {
        f(method, payload);
    }
}

fn emit_local(ev: LocalWin32Event) {
    let cb = LOCAL_EVENT_SINK.with(|c| c.borrow().clone());
    if let Some(f) = cb {
        f(ev);
    }
}

/// RAII 本地主动隐藏抑制守卫（防止粘贴归焦/Esc/关闭时发出伪 `windowDeactivated`）
pub struct ScopedLocalHideGuard {
    prev: bool,
}

impl ScopedLocalHideGuard {
    pub fn enter() -> Self {
        let prev = CLIP_SUPPRESS_DEACTIVATE_NOTIFY.swap(true, Ordering::AcqRel);
        Self { prev }
    }
}

impl Drop for ScopedLocalHideGuard {
    fn drop(&mut self) {
        CLIP_SUPPRESS_DEACTIVATE_NOTIFY.store(self.prev, Ordering::Release);
    }
}

#[inline]
pub fn set_active_hwnd(hwnd: isize) {
    CLIP_ACTIVE_HWND.store(hwnd, Ordering::Release);
}

#[inline]
pub fn active_hwnd_raw() -> isize {
    CLIP_ACTIVE_HWND.load(Ordering::Acquire)
}

#[inline]
pub fn active_hwnd() -> HWND {
    HWND(CLIP_ACTIVE_HWND.load(Ordering::Acquire) as *mut c_void)
}

#[inline]
pub fn set_show_epoch(epoch: u64) {
    if epoch > 0 {
        CLIP_SHOW_EPOCH.store(epoch, Ordering::Release);
    }
}

#[inline]
pub fn current_show_epoch() -> u64 {
    CLIP_SHOW_EPOCH.load(Ordering::Acquire)
}

#[inline]
pub fn set_undo_toast_active(active: bool) {
    UNDO_TOAST_ACTIVE.store(active, Ordering::Release);
}

/// 同步剪贴板原生 Win32 非客户区 8 向缩放开关与动态最小逻辑宽度（单栏 380 / 双栏 560 DIP）。
#[inline]
pub fn set_resize_policy(enabled: bool, min_width_dip: i32) {
    CLIP_RESIZE_ENABLED.store(enabled, Ordering::Release);
    CLIP_MIN_WIDTH_DIP.store(min_width_dip.max(MIN_WINDOW_WIDTH_DIP), Ordering::Release);
}

/// 同步顶栏搜索框的客户区物理矩形与模态打字状态（供 `WM_MOUSEACTIVATE` 精准放行打字区激活）
#[allow(dead_code)]
pub fn update_typing_hit_zones(
    search_left: i32,
    search_top: i32,
    search_right: i32,
    search_bottom: i32,
    modal_typing_active: bool,
) {
    let _ = update_typing_hit_zones_with_detail(
        (search_left, search_top, search_right, search_bottom),
        (0, 0, 0, 0),
        modal_typing_active,
    );
}

/// 同步顶栏搜索框 + 右侧只读正文预览区的客户区物理矩形与模态打字状态；
/// 仅当几何或模态状态实际变化时返回 `true`（便于幂等上报给 P1 `WH_MOUSE_LL` 做 T=0ms 预协同，0 刷屏）。
pub fn update_typing_hit_zones_with_detail(
    search_rect: (i32, i32, i32, i32),
    detail_rect: (i32, i32, i32, i32),
    modal_typing_active: bool,
) -> bool {
    CLIP_SEARCH_RECT_LEFT.store(search_rect.0, Ordering::Release);
    CLIP_SEARCH_RECT_TOP.store(search_rect.1, Ordering::Release);
    CLIP_SEARCH_RECT_RIGHT.store(search_rect.2, Ordering::Release);
    CLIP_SEARCH_RECT_BOTTOM.store(search_rect.3, Ordering::Release);
    CLIP_DETAIL_RECT_LEFT.store(detail_rect.0, Ordering::Release);
    CLIP_DETAIL_RECT_TOP.store(detail_rect.1, Ordering::Release);
    CLIP_DETAIL_RECT_RIGHT.store(detail_rect.2, Ordering::Release);
    CLIP_DETAIL_RECT_BOTTOM.store(detail_rect.3, Ordering::Release);
    CLIP_MODAL_TYPING_ACTIVE.store(modal_typing_active, Ordering::Release);

    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    for v in [
        search_rect.0,
        search_rect.1,
        search_rect.2,
        search_rect.3,
        detail_rect.0,
        detail_rect.1,
        detail_rect.2,
        detail_rect.3,
        i32::from(modal_typing_active),
    ] {
        h ^= (v as u32) as u64;
        h = h.wrapping_mul(0x0000_0100_0000_01b3);
    }
    let hash = h.max(1);
    CLIP_LAST_TYPING_ZONES_HASH.swap(hash, Ordering::AcqRel) != hash
}

/// 纯策略：判定连续 `requestFocus` IPC 是否应在极短去重窗口内合并，
/// 消除单次点击搜索框依次经过 `WM_MOUSEACTIVATE` -> `capture_any_mouse_down` -> `InputEvent::Focus`
/// 引发的 3 连发跨进程焦点风暴；`force_emit == true` 或超过窗口期时必发。
#[inline]
pub const fn should_coalesce_request_focus_ipc(
    now_ms: u64,
    last_emit_ms: u64,
    force_emit: bool,
) -> bool {
    if force_emit || last_emit_ms == 0 || now_ms < last_emit_ms {
        return false;
    }
    now_ms - last_emit_ms < REQUEST_FOCUS_COALESCE_MS
}

#[inline]
fn monotonic_ms_local() -> u64 {
    static START: OnceLock<std::time::Instant> = OnceLock::new();
    START.get_or_init(std::time::Instant::now).elapsed().as_millis() as u64
}

/// 去重发射 `requestFocus` 给高权限 P1（`WM_MOUSEACTIVATE` 首击强制直发，紧随的 GPUI 二次回调自动合并）。
pub fn emit_request_focus_coalesced(hwnd: HWND, source: &str, force_emit: bool) {
    let now = monotonic_ms_local();
    let prev = CLIP_LAST_REQUEST_FOCUS_MS.load(Ordering::Acquire);
    if should_coalesce_request_focus_ipc(now, prev, force_emit) {
        return;
    }
    CLIP_LAST_REQUEST_FOCUS_MS.store(now, Ordering::Release);
    emit_host(
        "requestFocus",
        json!({ "hwnd": hwnd.0 as isize as i64, "source": source }),
    );
}

/// 纯策略：当首帧 `render()` 尚未回写物理搜索热区时，基于真实 Win32 客户区物理宽高与 DPI
/// 计算保守的顶栏搜索框安全命中带（绝不触碰右侧置顶/最大化/关闭按钮）。
pub fn fallback_search_rect_for_client(phys_w: i32, phys_h: i32, dpi: u32) -> (i32, i32, i32, i32) {
    if phys_w < 240 || phys_h < 120 {
        return (0, 0, 0, 0);
    }
    let scale = (dpi.max(96) as f32) / 96.0;
    let l = ((92.0 * scale).round() as i32).min(phys_w / 3);
    let r = (phys_w - (248.0 * scale).round() as i32).max(l + (48.0 * scale).round() as i32);
    let t = (8.0 * scale).round() as i32;
    let b = (48.0 * scale).round() as i32;
    (l.max(0), t.max(0), r.min(phys_w), b.min(phys_h))
}

/// 纯策略：收到 `WM_ACTIVATE(WA_ACTIVE/WA_CLICKACTIVE)` 时结合真实 Win32 `WS_EX_NOACTIVATE` 位消解跨进程竞态：
/// 当 P1 跨进程先摘除 `WS_EX_NOACTIVATE` 并前置激活剪贴板（例如无焦态按 `Ctrl+F`），而异步 `setNoActivate(false)`
/// IPC 尚未送达时，若真实窗口已不含 `WS_EX_NOACTIVATE`，应立即视为已退出无焦态，避免吞掉首次激活事件。
#[inline]
pub const fn resolve_effective_no_activate_on_wm_activate(
    cached_no_activate: bool,
    hw_has_no_activate_style: bool,
) -> bool {
    cached_no_activate && hw_has_no_activate_style
}

/// 纯策略判定：`WM_MOUSEACTIVATE` 在无焦悬浮态 (`no_activate_mode == true`) 下是否应立即放行真激活 (`MA_ACTIVATE`)：
/// - 仅响应真实鼠标按下消息（左键/右键/双击），绝不因鼠标移动误激活；
/// - 处于备注弹窗/详情文本内联编辑态，或点击命中顶栏搜索框（±4px 焦点环容差）时返回 `true`，
///   让 Windows 在 `WM_LBUTTONDOWN` 之前同步激活剪贴板并置键盘焦点，彻底消除跨进程前台锁阻断打字；
/// - 点击卡片列表、筛选条、预览按钮区或窗口控制按钮仍返回 `false`（继续返回 `MA_NOACTIVATE` 保持无焦悬浮态）。
#[allow(dead_code)]
pub fn should_activate_on_mouse_activate(
    no_activate_mode: bool,
    modal_typing_active: bool,
    client_x: i32,
    client_y: i32,
    search_rect: (i32, i32, i32, i32),
    mouse_msg: u32,
) -> bool {
    should_activate_on_mouse_activate_with_zones(
        no_activate_mode,
        modal_typing_active,
        client_x,
        client_y,
        search_rect,
        (0, 0, 0, 0),
        mouse_msg,
    )
}

/// 扩展多热区版：同时覆盖顶栏搜索框（±4px 焦点环容差）、右侧只读正文划词区（±2px 容差）与模态编辑态。
pub fn should_activate_on_mouse_activate_with_zones(
    no_activate_mode: bool,
    modal_typing_active: bool,
    client_x: i32,
    client_y: i32,
    search_rect: (i32, i32, i32, i32),
    detail_rect: (i32, i32, i32, i32),
    mouse_msg: u32,
) -> bool {
    if !no_activate_mode {
        return false;
    }
    let is_mouse_press = matches!(
        mouse_msg,
        WM_LBUTTONDOWN | WM_RBUTTONDOWN | WM_LBUTTONDBLCLK
    );
    if !is_mouse_press {
        return false;
    }
    if modal_typing_active {
        return true;
    }
    let (l, t, r, b) = search_rect;
    if r > l && b > t {
        const TOL: i32 = 4;
        if client_x >= l.saturating_sub(TOL)
            && client_x <= r.saturating_add(TOL)
            && client_y >= t.saturating_sub(TOL)
            && client_y <= b.saturating_add(TOL)
        {
            return true;
        }
    }
    let (dl, dt, dr, db) = detail_rect;
    if dr > dl && db > dt {
        const DETAIL_TOL: i32 = 2;
        if client_x >= dl.saturating_sub(DETAIL_TOL)
            && client_x <= dr.saturating_add(DETAIL_TOL)
            && client_y >= dt.saturating_sub(DETAIL_TOL)
            && client_y <= db.saturating_add(DETAIL_TOL)
        {
            return true;
        }
    }
    false
}

/// 查询当前剪贴板窗口的真实 Win32 客户区逻辑宽高（用于视图层第二道防线校验 `viewport_size` 漂移）
pub fn client_logical_size(hwnd: HWND, scale_factor: f32) -> Option<(f32, f32)> {
    if hwnd.0.is_null() || !unsafe { IsWindow(Some(hwnd)).as_bool() } {
        return None;
    }
    let mut rc = RECT::default();
    if unsafe { GetClientRect(hwnd, &mut rc).is_err() } {
        return None;
    }
    let phys_w = rc.right - rc.left;
    let phys_h = rc.bottom - rc.top;
    if phys_w < 100 || phys_h < 100 {
        return None;
    }
    let s = scale_factor.max(1.0);
    Some((phys_w as f32 / s, phys_h as f32 / s))
}

/// 若渲染层探测到 GPUI `viewport_size` 与真实 Win32 客户区尺寸发生滞后漂移，
/// 幂等异步 `PostMessageW(WM_SIZE)` 脱离 `AppCell` 借用栈触发 GPUI 重同步 SwapChain 与视口（同尺寸仅发 1 次防死循环）。
pub fn post_async_wm_size_resync_if_needed(hwnd: HWND) -> bool {
    if hwnd.0.is_null() || !unsafe { IsWindow(Some(hwnd)).as_bool() } {
        return false;
    }
    let mut rc = RECT::default();
    if unsafe { GetClientRect(hwnd, &mut rc).is_err() } {
        return false;
    }
    let phys_w = (rc.right - rc.left).max(0) as u32;
    let phys_h = (rc.bottom - rc.top).max(0) as u32;
    if phys_w < 100 || phys_h < 100 {
        return false;
    }
    let packed = ((hwnd.0 as usize as u64 & 0xFFFF_FFFF) << 32)
        | ((phys_h & 0xFFFF) as u64) << 16
        | (phys_w & 0xFFFF) as u64;
    if CLIP_LAST_RESYNC_SIZE_PACKED.swap(packed, Ordering::AcqRel) == packed {
        return false;
    }
    let size_type = if unsafe { IsZoomed(hwnd).as_bool() } {
        SIZE_MAXIMIZED as usize
    } else {
        SIZE_RESTORED as usize
    };
    let lp = LPARAM((((phys_h & 0xFFFF) << 16) | (phys_w & 0xFFFF)) as isize);
    unsafe { PostMessageW(Some(hwnd), WM_SIZE, WPARAM(size_type), lp).is_ok() }
}

#[inline]
pub fn mark_escape_handled() {
    ESCAPE_HANDLED_BY_GPUI.store(true, Ordering::Release);
}

#[inline]
pub fn mark_enter_handled() {
    ENTER_HANDLED_BY_GPUI.store(true, Ordering::Release);
}

#[inline]
pub fn is_enter_already_handled() -> bool {
    ENTER_HANDLED_BY_GPUI.load(Ordering::Acquire)
}

#[inline]
pub fn is_shift_key_down() -> bool {
    unsafe {
        ((GetKeyState(VK_SHIFT.0 as i32) as u16) & 0x8000) != 0
            || ((GetAsyncKeyState(VK_SHIFT.0 as i32) as u16) & 0x8000) != 0
    }
}

/// 读取 Windows 系统双击间隔（ms，安全夹紧至 250..=700ms，与原发行版原生双击手感一致）
#[inline]
pub fn system_double_click_time_ms() -> u64 {
    let raw = unsafe { GetDoubleClickTime() } as u64;
    if raw == 0 {
        500
    } else {
        raw.clamp(250, 700)
    }
}

#[inline]
fn encode_dwm_mode(mode: DwmBackdropMode) -> u32 {
    match mode {
        DwmBackdropMode::None => 0,
        DwmBackdropMode::Mica => 1,
        DwmBackdropMode::MicaAlt => 2,
        DwmBackdropMode::Acrylic => 3,
    }
}

#[inline]
fn decode_dwm_mode(raw: u32) -> DwmBackdropMode {
    match raw {
        1 => DwmBackdropMode::Mica,
        2 => DwmBackdropMode::MicaAlt,
        3 => DwmBackdropMode::Acrylic,
        _ => DwmBackdropMode::None,
    }
}

#[inline]
#[allow(dead_code)]
pub fn is_os_shutdown_in_progress() -> bool {
    CLIP_OS_SHUTDOWN_IN_PROGRESS.load(Ordering::Acquire)
}

#[inline]
#[allow(dead_code)]
pub fn is_in_size_move() -> bool {
    CLIP_IN_SIZE_MOVE.load(Ordering::Acquire)
}

#[inline]
pub fn is_ime_composing() -> bool {
    CLIP_IME_COMPOSING.load(Ordering::Acquire)
}

#[inline]
pub fn is_primary_mouse_button_down() -> bool {
    unsafe {
        let vk = if GetSystemMetrics(SM_SWAPBUTTON) != 0 {
            VK_RBUTTON.0 as i32
        } else {
            VK_LBUTTON.0 as i32
        };
        (GetAsyncKeyState(vk) as u16 & 0x8000) != 0
    }
}

#[inline]
pub fn is_middle_mouse_button_down() -> bool {
    unsafe { (GetAsyncKeyState(VK_MBUTTON.0 as i32) as u16 & 0x8000) != 0 }
}

#[inline]
pub fn is_pin_drag_button_down(trigger_kind: u32) -> bool {
    if trigger_kind == 2 {
        is_middle_mouse_button_down()
    } else {
        is_primary_mouse_button_down()
    }
}

#[inline]
pub fn is_window_visible(hwnd: HWND) -> bool {
    if hwnd.0.is_null() {
        return false;
    }
    unsafe { IsWindow(Some(hwnd)).as_bool() && IsWindowVisible(hwnd).as_bool() }
}

#[inline]
pub fn is_window_maximized(hwnd: HWND) -> bool {
    if hwnd.0.is_null() {
        return false;
    }
    unsafe { IsZoomed(hwnd).as_bool() }
}

#[inline]
pub fn is_hwnd_foreground(hwnd: HWND) -> bool {
    if hwnd.0.is_null() {
        return false;
    }
    unsafe { IsWindow(Some(hwnd)).as_bool() && GetForegroundWindow() == hwnd }
}

pub fn allow_foreground_handoff_if_active(hwnd: HWND) -> bool {
    let was_fg = is_hwnd_foreground(hwnd);
    if was_fg {
        unsafe {
            let _ = AllowSetForegroundWindow(ASFW_ANY);
        }
    }
    was_fg
}

/// 0.1ms 极速隐藏并释放 Win32 前台权（专供粘贴快路径），返回隐藏前本窗是否位于前台
pub fn hide_hwnd_fast_release_foreground(hwnd: HWND) -> bool {
    if hwnd.0.is_null() || !unsafe { IsWindow(Some(hwnd)).as_bool() } {
        return false;
    }
    let was_fg = allow_foreground_handoff_if_active(hwnd);
    unsafe {
        let _ = ShowWindow(hwnd, SW_HIDE);
    }
    was_fg
}

/// 显示窗口而不抢夺当前外部应用前景焦点
pub fn show_hwnd_no_activate(hwnd: HWND, topmost: bool) {
    if hwnd.0.is_null() || !unsafe { IsWindow(Some(hwnd)).as_bool() } {
        return;
    }
    set_window_topmost(hwnd, topmost);
    unsafe {
        let insert_after = if topmost { HWND_TOPMOST } else { HWND_NOTOPMOST };
        let _ = SetWindowPos(
            hwnd,
            Some(insert_after),
            0,
            0,
            0,
            0,
            SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE | SWP_SHOWWINDOW,
        );
        let _ = ShowWindow(hwnd, SW_SHOWNOACTIVATE);
    }
}

#[inline]
unsafe fn is_clipboard_foreground_owned(hwnd: HWND) -> bool {
    let fg = unsafe { GetForegroundWindow() };
    !fg.0.is_null() && (fg == hwnd || unsafe { IsChild(hwnd, fg).as_bool() })
}

#[inline]
unsafe fn is_clipboard_keyboard_focus_owned(hwnd: HWND) -> bool {
    let focus = unsafe { GetFocus() };
    !focus.0.is_null() && (focus == hwnd || unsafe { IsChild(hwnd, focus).as_bool() })
}

/// 统一 3 级前景破锁与 Win32 键盘焦点落地：
/// 同时服务于 `restore_and_show_clipboard_hwnd`（呼出获焦）与 `activate_window_for_typing`（无焦态点击输入框升级为真获焦）。
unsafe fn promote_clipboard_foreground_and_keyboard_focus(
    hwnd: HWND,
    topmost: bool,
    ensure_visible: bool,
) -> bool {
    let insert_after = if topmost { HWND_TOPMOST } else { HWND_NOTOPMOST };
    let show_flag = if ensure_visible {
        SWP_SHOWWINDOW
    } else {
        windows::Win32::UI::WindowsAndMessaging::SET_WINDOW_POS_FLAGS(0)
    };
    unsafe {
        let _ = SetWindowPos(
            hwnd,
            Some(insert_after),
            0,
            0,
            0,
            0,
            SWP_NOMOVE | SWP_NOSIZE | show_flag,
        );
        let _ = AllowSetForegroundWindow(ASFW_ANY);
        let _ = LockSetForegroundWindow(LSFW_UNLOCK);
        let _ = BringWindowToTop(hwnd);
        let _ = SetForegroundWindow(hwnd);
        let _ = SetActiveWindow(hwnd);
        let _ = SetFocus(Some(hwnd));

        if !is_clipboard_foreground_owned(hwnd) || !is_clipboard_keyboard_focus_owned(hwnd) {
            let fg = GetForegroundWindow();
            let cur_tid = GetCurrentThreadId();
            let fg_tid = if !fg.0.is_null() {
                GetWindowThreadProcessId(fg, None)
            } else {
                0
            };
            let mut probe_res: usize = 0;
            let fg_healthy = !fg.0.is_null()
                && fg_tid != 0
                && fg_tid != cur_tid
                && SendMessageTimeoutW(
                    fg,
                    WM_NULL,
                    WPARAM(0),
                    LPARAM(0),
                    SMTO_ABORTIFHUNG,
                    50,
                    Some(&mut probe_res),
                )
                .0 != 0;
            let attached = if fg_healthy {
                AttachThreadInput(cur_tid, fg_tid, true).as_bool()
            } else {
                false
            };

            let _ = SetWindowPos(
                hwnd,
                Some(insert_after),
                0,
                0,
                0,
                0,
                SWP_NOMOVE | SWP_NOSIZE | show_flag,
            );
            let _ = BringWindowToTop(hwnd);
            let _ = SetForegroundWindow(hwnd);
            let _ = SetActiveWindow(hwnd);
            let _ = SetFocus(Some(hwnd));

            if attached {
                let _ = AttachThreadInput(cur_tid, fg_tid, false);
            }
            if !is_clipboard_foreground_owned(hwnd) {
                SwitchToThisWindow(hwnd, true);
                let _ = SetWindowPos(
                    hwnd,
                    Some(insert_after),
                    0,
                    0,
                    0,
                    0,
                    SWP_NOMOVE | SWP_NOSIZE | show_flag,
                );
                let _ = BringWindowToTop(hwnd);
                let _ = SetForegroundWindow(hwnd);
                let _ = SetActiveWindow(hwnd);
                let _ = SetFocus(Some(hwnd));
            }
        }

        if topmost {
            let _ = SetWindowPos(
                hwnd,
                Some(HWND_TOPMOST),
                0,
                0,
                0,
                0,
                SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE,
            );
        }
        if is_clipboard_foreground_owned(hwnd) && !is_clipboard_keyboard_focus_owned(hwnd) {
            let _ = SetActiveWindow(hwnd);
            let _ = SetFocus(Some(hwnd));
        }
        is_clipboard_foreground_owned(hwnd)
    }
}

/// 若窗口处于最小化态：
/// - `preserve_focus == false` 时执行 `SW_RESTORE`；
/// - `preserve_focus == true` 时严禁调用会激活窗口的 `SW_RESTORE`，改为非激活 `SW_SHOWNOACTIVATE`。
pub fn restore_hwnd_if_iconic(hwnd: HWND, preserve_focus: bool) {
    if hwnd.0.is_null() || !unsafe { IsWindow(Some(hwnd)).as_bool() } {
        return;
    }
    if unsafe { IsIconic(hwnd).as_bool() } {
        if preserve_focus {
            set_no_activate_mode(hwnd, true);
        }
        unsafe {
            let _ = ShowWindow(
                hwnd,
                if preserve_focus {
                    SW_SHOWNOACTIVATE
                } else {
                    SW_RESTORE
                },
            );
        }
    }
}

/// 统一恢复、置顶 (`HWND_TOPMOST`) 并显示剪贴板窗口；
/// 当 `preserve_focus == false` 时摘除 `WS_EX_NOACTIVATE`，执行 `SWP_SHOWWINDOW` +
/// `SetWindowPos(HWND_TOPMOST)` + 前台激活自愈（`BringWindowToTop` + `SetForegroundWindow` +
/// 失败时执行原版前景锁兜底：`LockSetForegroundWindow` / 安全 `AttachThreadInput` / `SwitchToThisWindow`）。
/// 返回是否成功取得前景焦点。
pub fn restore_and_show_clipboard_hwnd(
    hwnd: HWND,
    preserve_focus: bool,
    topmost: bool,
) -> bool {
    if hwnd.0.is_null() || !unsafe { IsWindow(Some(hwnd)).as_bool() } {
        return false;
    }
    let _ = tools3000_win32_shell::ensure_window_on_current_virtual_desktop(hwnd);
    set_no_activate_mode(hwnd, preserve_focus);
    restore_hwnd_if_iconic(hwnd, preserve_focus);

    if preserve_focus {
        show_hwnd_no_activate(hwnd, topmost);
        return false;
    }

    set_window_topmost(hwnd, topmost);
    unsafe { promote_clipboard_foreground_and_keyboard_focus(hwnd, topmost, true) }
}

/// 0ms 本地强制隐藏，确保 X 按钮 / Esc / WM_CLOSE 永不被阻塞
pub fn force_hide_hwnd(hwnd: HWND, keep_topmost: bool) {
    CLIP_IN_SIZE_MOVE.store(false, Ordering::Release);
    CLIP_NO_ACTIVATE_DRAG.with(|d| {
        let _ = d.borrow_mut().finish(hwnd);
    });
    CLIP_IME_COMPOSING.store(false, Ordering::Release);
    if let Ok(mut g) = pending_native_drag_ids_lock().lock() {
        g.clear();
    }
    PENDING_PIN_DRAG_ITEM_ID.store(0, Ordering::Release);
    PENDING_PIN_DRAG_TRIGGER.store(0, Ordering::Release);
    ESCAPE_HANDLED_BY_GPUI.store(false, Ordering::Release);
    ESCAPE_FALLBACK_POSTED.store(false, Ordering::Release);
    ENTER_HANDLED_BY_GPUI.store(false, Ordering::Release);
    ENTER_FALLBACK_POSTED.store(false, Ordering::Release);
    ENTER_FALLBACK_SHIFT.store(false, Ordering::Release);
    CLIP_TRACKING_MOUSE_LEAVE.store(false, Ordering::Release);
    CLIP_MODAL_TYPING_ACTIVE.store(false, Ordering::Release);
    CLIP_LAST_REQUEST_FOCUS_MS.store(0, Ordering::Release);
    if hwnd.0.is_null() || !unsafe { IsWindow(Some(hwnd)).as_bool() } {
        return;
    }
    set_no_activate_mode(hwnd, true);
    if !keep_topmost {
        set_window_topmost(hwnd, false);
    }
    unsafe {
        let _ = ShowWindow(hwnd, SW_HIDE);
    }
}

/// 异步投递至顶层消息泵执行同线程原生 OLE 拖拽（支持单条与保序多选批量条目，完全脱离 GPUI 回调借用栈）
pub fn request_begin_native_drag_items(hwnd: HWND, item_ids: Vec<u64>) -> bool {
    let clean: Vec<u64> = item_ids.into_iter().filter(|&id| id != 0).collect();
    if hwnd.0.is_null() || clean.is_empty() || !unsafe { IsWindow(Some(hwnd)).as_bool() } {
        return false;
    }
    if let Ok(mut g) = pending_native_drag_ids_lock().lock() {
        *g = clean;
    } else {
        return false;
    }
    unsafe { PostMessageW(Some(hwnd), WM_CLIP_BEGIN_NATIVE_DRAG, WPARAM(0), LPARAM(0)).is_ok() }
}

/// 单条原生拖拽兼容入口（委托至保序批量接口）
#[allow(dead_code)]
pub fn request_begin_native_drag(hwnd: HWND, item_id: u64) -> bool {
    request_begin_native_drag_items(hwnd, vec![item_id])
}

/// 异步投递至顶层消息泵执行 #561-B 三入口拖出贴图模态追踪
pub fn request_begin_pin_drag(hwnd: HWND, item_id: u64, trigger_kind: u32) -> bool {
    if hwnd.0.is_null() || item_id == 0 || trigger_kind == 0 || !unsafe { IsWindow(Some(hwnd)).as_bool() }
    {
        return false;
    }
    PENDING_PIN_DRAG_TRIGGER.store(trigger_kind, Ordering::Release);
    PENDING_PIN_DRAG_ITEM_ID.store(item_id, Ordering::Release);
    unsafe { PostMessageW(Some(hwnd), WM_CLIP_BEGIN_PIN_DRAG, WPARAM(0), LPARAM(0)).is_ok() }
}

pub fn set_no_activate_mode(hwnd: HWND, no_activate: bool) {
    CLIP_NO_ACTIVATE_MODE.store(no_activate, Ordering::Release);
    if hwnd.0.is_null() || !unsafe { IsWindow(Some(hwnd)).as_bool() } {
        return;
    }
    unsafe {
        let ex = GetWindowLongPtrW(hwnd, GWL_EXSTYLE);
        let next = if no_activate {
            ex | WS_EX_TOOLWINDOW.0 as isize | WS_EX_NOACTIVATE.0 as isize
        } else {
            (ex | WS_EX_TOOLWINDOW.0 as isize) & !(WS_EX_NOACTIVATE.0 as isize)
        };
        if next != ex {
            SetWindowLongPtrW(hwnd, GWL_EXSTYLE, next);
            let _ = SetWindowPos(
                hwnd,
                None,
                0,
                0,
                0,
                0,
                SWP_NOMOVE | SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE | SWP_FRAMECHANGED,
            );
        }
    }
}

/// 非阻塞快路径交互激活：专供 `WM_MOUSEACTIVATE`、`WM_LBUTTONDOWN`、GPUI `capture_any_mouse_down` 与 `apply_no_activate`
/// 等热路径/持锁栈调用。严禁在此执行 50ms `SendMessageTimeoutW` 或重入型 `SwitchToThisWindow`，
/// 避免在 Medium-IL 进程面对 High-IL 前景靶窗时卡顿 UI 线程、破坏 `SetCapture` 或延迟高权限 P1 破锁。
pub fn activate_window_for_typing_fast(hwnd: HWND) -> bool {
    set_no_activate_mode(hwnd, false);
    if hwnd.0.is_null() || !unsafe { IsWindow(Some(hwnd)).as_bool() } {
        return false;
    }
    unsafe {
        if is_clipboard_foreground_owned(hwnd) && is_clipboard_keyboard_focus_owned(hwnd) {
            return true;
        }
        let _ = AllowSetForegroundWindow(ASFW_ANY);
        let _ = LockSetForegroundWindow(LSFW_UNLOCK);
        let _ = BringWindowToTop(hwnd);
        let _ = SetForegroundWindow(hwnd);
        let _ = SetActiveWindow(hwnd);
        let _ = SetFocus(Some(hwnd));
        if is_clipboard_foreground_owned(hwnd) && !is_clipboard_keyboard_focus_owned(hwnd) {
            let _ = SetActiveWindow(hwnd);
            let _ = SetFocus(Some(hwnd));
        }
        is_clipboard_foreground_owned(hwnd)
    }
}

#[allow(dead_code)]
pub fn activate_window_for_typing(hwnd: HWND) -> bool {
    set_no_activate_mode(hwnd, false);
    if hwnd.0.is_null() || !unsafe { IsWindow(Some(hwnd)).as_bool() } {
        return false;
    }
    unsafe { promote_clipboard_foreground_and_keyboard_focus(hwnd, true, false) }
}

/// 收到 P1 `setNoActivate(false)` 响应后，若剪贴板输入框正处于打字态则非阻塞自愈前景与 Win32 键盘焦点
pub fn ensure_keyboard_focus_if_typing(hwnd: HWND) -> bool {
    if hwnd.0.is_null() || !unsafe { IsWindow(Some(hwnd)).as_bool() } {
        return false;
    }
    unsafe {
        if is_clipboard_foreground_owned(hwnd) {
            if !is_clipboard_keyboard_focus_owned(hwnd) {
                let _ = SetActiveWindow(hwnd);
                let _ = SetFocus(Some(hwnd));
            }
            true
        } else {
            activate_window_for_typing_fast(hwnd)
        }
    }
}

pub fn set_window_topmost(hwnd: HWND, topmost: bool) {
    if hwnd.0.is_null() || !unsafe { IsWindow(Some(hwnd)).as_bool() } {
        return;
    }
    unsafe {
        let ex = GetWindowLongPtrW(hwnd, GWL_EXSTYLE);
        let next = if topmost {
            ex | WS_EX_TOPMOST.0 as isize
        } else {
            ex & !(WS_EX_TOPMOST.0 as isize)
        };
        if next != ex {
            SetWindowLongPtrW(hwnd, GWL_EXSTYLE, next);
        }
        let insert_after = if topmost { HWND_TOPMOST } else { HWND_NOTOPMOST };
        let _ = SetWindowPos(
            hwnd,
            Some(insert_after),
            0,
            0,
            0,
            0,
            SWP_NOMOVE | SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE,
        );
        let _ = SetWindowPos(
            hwnd,
            Some(insert_after),
            0,
            0,
            0,
            0,
            SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE,
        );
    }
}

pub fn set_window_maximized(hwnd: HWND, maximized: bool) {
    if hwnd.0.is_null() || !unsafe { IsWindow(Some(hwnd)).as_bool() } {
        return;
    }
    if is_window_maximized(hwnd) == maximized {
        return;
    }
    CLIP_LAST_MAXIMIZED.store(maximized, Ordering::Release);
    // 使用 ShowWindowAsync 严防在 GPUI 持有 AppCell 可变借用期间同步重入 WM_SIZE 吞掉视口 resize
    unsafe {
        let _ = ShowWindowAsync(hwnd, if maximized { SW_MAXIMIZE } else { SW_RESTORE });
    }
}

/// 两阶段跨混合 DPI 零漂移精准落位
pub fn apply_window_rect_two_stage(
    hwnd: HWND,
    left: i32,
    top: i32,
    right: i32,
    bottom: i32,
    topmost: bool,
) {
    if hwnd.0.is_null() || !unsafe { IsWindow(Some(hwnd)).as_bool() } {
        return;
    }
    let target_w = (right - left).max(300);
    let target_h = (bottom - top).max(240);
    let insert_after = if topmost { HWND_TOPMOST } else { HWND_NOTOPMOST };
    unsafe {
        let _ = SetWindowPos(
            hwnd,
            Some(insert_after),
            left,
            top,
            target_w,
            target_h,
            SWP_NOACTIVATE,
        );
        let mut actual = RECT::default();
        if GetWindowRect(hwnd, &mut actual).is_ok()
            && (actual.left != left
                || actual.top != top
                || (actual.right - actual.left) != target_w
                || (actual.bottom - actual.top) != target_h)
        {
            let _ = SetWindowPos(
                hwnd,
                Some(insert_after),
                left,
                top,
                target_w,
                target_h,
                SWP_NOACTIVATE,
            );
        }
    }
}

#[inline]
fn pack_lparam(x: i32, y: i32) -> LPARAM {
    let lx = (x as i16) as u16 as isize;
    let ly = (y as i16) as u16 as isize;
    LPARAM((ly << 16) | lx)
}

/// 完成一次无焦指针直拖后的统一收尾通知（同步解除 sizeMove 态、刷新圆角/上报持久化边界）
fn finalize_no_activate_drag_notify(hwnd: HWND, moved: bool) {
    CLIP_IN_SIZE_MOVE.store(false, Ordering::Release);
    emit_host("sizeMoveEnd", json!({}));
    if moved && !hwnd.0.is_null() {
        let mut rc = RECT::default();
        if unsafe { GetWindowRect(hwnd, &mut rc).is_ok() } {
            let dpi = unsafe { GetDpiForWindow(hwnd).max(96) };
            let maxd = unsafe { IsZoomed(hwnd).as_bool() };
            let dark = CLIP_LAST_DARK.load(Ordering::Acquire);
            apply_popup_chrome(hwnd, dark, 12, maxd);
            emit_host(
                "boundsChanged",
                json!({
                    "left": rc.left,
                    "top": rc.top,
                    "right": rc.right,
                    "bottom": rc.bottom,
                    "dpi": dpi,
                    "maximized": maxd,
                }),
            );
        }
    }
    emit_local(LocalWin32Event::PointerGrabCancel);
}

/// 方案 A：通用层无焦指针直拖（零抢焦、零 `SWP_FRAMECHANGED`、零 `SetForegroundWindow` 前景锁依赖）：
/// 无论窗口处于 `WS_EX_NOACTIVATE` 无焦态还是激活态，也无论前景窗是同 IL 浏览器还是 High-IL `antigravity.exe`
/// （跨 UIPI 屏蔽 `GetAsyncKeyState` 时自动切换至内核 `WM_MOUSEMOVE(wParam)` + `WM_LBUTTONUP` + P1 低级钩子协同），
/// 首次按住顶栏/底栏即可 0ms 跟手平滑拖移，且全过程绝不抢走目标应用输入光标焦点。
pub fn begin_window_drag_move(hwnd: HWND) {
    if hwnd.0.is_null() || !unsafe { IsWindow(Some(hwnd)).as_bool() } || is_window_maximized(hwnd) {
        return;
    }
    let started = CLIP_NO_ACTIVATE_DRAG.with(|d| d.borrow_mut().begin(hwnd));
    if started {
        CLIP_IN_SIZE_MOVE.store(true, Ordering::Release);
        emit_host("sizeMoveBegin", json!({}));
    }
}

/// 8 向无边框缩放方向单一事实源常量（与 Win32 `SC_SIZE + WMSZ_*` 1:1 对齐：
/// 1=W(0xF001), 2=E(0xF002), 3=N(0xF003), 4=NW(0xF004), 5=NE(0xF005), 6=S(0xF006), 7=SW(0xF007), 8=SE(0xF008)）
pub const RESIZE_DIR_W: i32 = 1;
pub const RESIZE_DIR_E: i32 = 2;
pub const RESIZE_DIR_N: i32 = 3;
pub const RESIZE_DIR_NW: i32 = 4;
pub const RESIZE_DIR_NE: i32 = 5;
pub const RESIZE_DIR_S: i32 = 6;
pub const RESIZE_DIR_SW: i32 = 7;
pub const RESIZE_DIR_SE: i32 = 8;

/// 纯函数：将 8 向缩放方向码映射为 Win32 `WM_SYSCOMMAND` `SC_SIZE` `WPARAM`（严格对齐 `WMSZ_*` 1..=8）。
pub const fn sc_size_wparam_for_resize_dir(dir_code: i32) -> Option<usize> {
    match dir_code {
        RESIZE_DIR_W => Some(0xF001),
        RESIZE_DIR_E => Some(0xF002),
        RESIZE_DIR_N => Some(0xF003),
        RESIZE_DIR_NW => Some(0xF004),
        RESIZE_DIR_NE => Some(0xF005),
        RESIZE_DIR_S => Some(0xF006),
        RESIZE_DIR_SW => Some(0xF007),
        RESIZE_DIR_SE => Some(0xF008),
        _ => None,
    }
}

/// 异步触发 8 向原生 `SC_SIZE` 拖拽缩放（兼容入口；主路径已升级为原生 `WM_NCHITTEST` + `WM_NCLBUTTONDOWN` 直通内核）
#[allow(dead_code)]
pub fn begin_window_drag_resize(hwnd: HWND, dir_code: i32) {
    if hwnd.0.is_null() || !unsafe { IsWindow(Some(hwnd)).as_bool() } || is_window_maximized(hwnd) {
        return;
    }
    if !is_primary_mouse_button_down() {
        return;
    }
    let Some(sc_size) = sc_size_wparam_for_resize_dir(dir_code) else {
        return;
    };
    sanitize_frameless_window_styles(hwnd);
    set_no_activate_mode(hwnd, false);
    emit_request_focus_coalesced(hwnd, "resizeEdge", true);
    let _ = activate_window_for_typing_fast(hwnd);
    unsafe {
        let _ = ReleaseCapture();
        let mut pt = POINT::default();
        let lp = if GetCursorPos(&mut pt).is_ok() {
            pack_lparam(pt.x, pt.y)
        } else {
            LPARAM(0)
        };
        let _ = PostMessageW(Some(hwnd), WM_SYSCOMMAND, WPARAM(sc_size), lp);
    }
}

/// 实时校验物理鼠标光标是否位于当前剪贴板窗口客户区内（阻断拖放后幽灵悬停预览）
pub fn is_cursor_inside_client_area(hwnd: HWND) -> bool {
    if hwnd.0.is_null() || !is_window_visible(hwnd) {
        return false;
    }
    unsafe {
        let mut pt = POINT::default();
        let mut rc = RECT::default();
        GetCursorPos(&mut pt).is_ok()
            && ScreenToClient(hwnd, &mut pt).as_bool()
            && GetClientRect(hwnd, &mut rc).is_ok()
            && pt.x >= rc.left
            && pt.x < rc.right
            && pt.y >= rc.top
            && pt.y < rc.bottom
    }
}

/// 实时查询窗口物理屏幕矩形与 DPI
#[allow(dead_code)]
pub fn query_window_dpi(hwnd: HWND) -> u32 {
    if hwnd.0.is_null() {
        return 96;
    }
    unsafe { GetDpiForWindow(hwnd).max(96) }
}

type ImmGetContextFn = unsafe extern "system" fn(HWND) -> isize;
type ImmGetCompositionStringWFn = unsafe extern "system" fn(isize, u32, *mut c_void, u32) -> i32;
type ImmReleaseContextFn = unsafe extern "system" fn(HWND, isize) -> i32;

struct Imm32Api {
    get_context: ImmGetContextFn,
    get_comp_str_w: ImmGetCompositionStringWFn,
    release_context: ImmReleaseContextFn,
}

fn imm32_api() -> Option<&'static Imm32Api> {
    static CACHED: OnceLock<Option<Imm32Api>> = OnceLock::new();
    CACHED
        .get_or_init(|| unsafe {
            let hmod = GetModuleHandleW(windows::core::w!("imm32.dll"))
                .or_else(|_| LoadLibraryW(windows::core::w!("imm32.dll")))
                .ok()?;
            let p_get = GetProcAddress(hmod, windows::core::s!("ImmGetContext"))?;
            let p_str = GetProcAddress(hmod, windows::core::s!("ImmGetCompositionStringW"))?;
            let p_rel = GetProcAddress(hmod, windows::core::s!("ImmReleaseContext"))?;
            Some(Imm32Api {
                get_context: std::mem::transmute::<
                    unsafe extern "system" fn() -> isize,
                    ImmGetContextFn,
                >(p_get),
                get_comp_str_w: std::mem::transmute::<
                    unsafe extern "system" fn() -> isize,
                    ImmGetCompositionStringWFn,
                >(p_str),
                release_context: std::mem::transmute::<
                    unsafe extern "system" fn() -> isize,
                    ImmReleaseContextFn,
                >(p_rel),
            })
        })
        .as_ref()
}

/// 实时核验并自愈 IME 组字态（杜绝第三方中文输入法切窗漏发 WM_IME_ENDCOMPOSITION 锁死 Enter/Esc）
pub fn reconcile_ime_composing_state(hwnd: HWND) -> bool {
    if !CLIP_IME_COMPOSING.load(Ordering::Acquire) {
        return false;
    }
    if hwnd.0.is_null() || !unsafe { IsWindow(Some(hwnd)).as_bool() } {
        if CLIP_IME_COMPOSING.swap(false, Ordering::AcqRel) {
            emit_local(LocalWin32Event::ImeChanged(false));
        }
        return false;
    }
    let Some(api) = imm32_api() else {
        return CLIP_IME_COMPOSING.load(Ordering::Acquire);
    };
    let genuinely_composing = unsafe {
        let himc = (api.get_context)(hwnd);
        if himc == 0 {
            false
        } else {
            let bytes = (api.get_comp_str_w)(himc, GCS_COMPSTR, std::ptr::null_mut(), 0);
            let _ = (api.release_context)(hwnd, himc);
            bytes > 0
        }
    };
    if !genuinely_composing && CLIP_IME_COMPOSING.swap(false, Ordering::AcqRel) {
        emit_local(LocalWin32Event::ImeChanged(false));
    }
    genuinely_composing
}

fn is_windows_11_or_later() -> bool {
    static CACHED: OnceLock<bool> = OnceLock::new();
    *CACHED.get_or_init(|| {
        type RtlGetVersionFn = unsafe extern "system" fn(*mut Osversioninfoexw) -> i32;
        #[repr(C)]
        struct Osversioninfoexw {
            dw_os_version_info_size: u32,
            dw_major_version: u32,
            dw_minor_version: u32,
            dw_build_number: u32,
            dw_platform_id: u32,
            sz_csd_version: [u16; 128],
            w_service_pack_major: u16,
            w_service_pack_minor: u16,
            w_suite_mask: u16,
            w_product_type: u8,
            w_reserved: u8,
        }
        unsafe {
            let Some(hmod) = GetModuleHandleW(windows::core::w!("ntdll.dll")).ok() else {
                return false;
            };
            let Some(proc) = GetProcAddress(hmod, windows::core::s!("RtlGetVersion")) else {
                return false;
            };
            let f: RtlGetVersionFn = std::mem::transmute(proc);
            let mut info: Osversioninfoexw = std::mem::zeroed();
            info.dw_os_version_info_size = std::mem::size_of::<Osversioninfoexw>() as u32;
            if f(&mut info) == 0 {
                info.dw_major_version > 10
                    || (info.dw_major_version == 10 && info.dw_build_number >= 22000)
            } else {
                false
            }
        }
    })
}

pub fn should_use_win11_hardware_corners() -> bool {
    if !is_windows_11_or_later() {
        return false;
    }
    unsafe {
        if GetSystemMetrics(SM_REMOTESESSION) != 0 {
            return false;
        }
        DwmIsCompositionEnabled().map(|b| b.as_bool()).unwrap_or(false)
    }
}

unsafe fn apply_win10_round_region(hwnd: HWND, radius_dip: i32) {
    unsafe {
        let mut rc = RECT::default();
        if GetWindowRect(hwnd, &mut rc).is_ok() {
            let w = (rc.right - rc.left).max(1);
            let h = (rc.bottom - rc.top).max(1);
            let dpi = GetDpiForWindow(hwnd).max(96);
            let r = ((radius_dip as f32 * dpi as f32 / 96.0).round() as i32).max(2);
            let rgn = CreateRoundRectRgn(0, 0, w + 1, h + 1, r * 2, r * 2);
            if !rgn.0.is_null() && SetWindowRgn(hwnd, Some(rgn), false) == 0 {
                let _ = DeleteObject(rgn.into());
            }
        }
    }
}

pub fn sanitize_frameless_window_styles(hwnd: HWND) {
    if hwnd.0.is_null() || !unsafe { IsWindow(Some(hwnd)).as_bool() } {
        return;
    }
    unsafe {
        let cur_style = GetWindowLongPtrW(hwnd, GWL_STYLE) as u32;
        let clean_style = ensure_resizable_frameless_style(cur_style);
        let style_changed = clean_style != cur_style;
        if style_changed {
            SetWindowLongPtrW(hwnd, GWL_STYLE, clean_style as isize);
        }
        let cur_ex = GetWindowLongPtrW(hwnd, GWL_EXSTYLE) as u32;
        let clean_ex = strip_frameless_ex_style(cur_ex);
        let ex_changed = clean_ex != cur_ex;
        if ex_changed {
            SetWindowLongPtrW(hwnd, GWL_EXSTYLE, clean_ex as isize);
        }
        if style_changed || ex_changed {
            let _ = SetWindowPos(
                hwnd,
                None,
                0,
                0,
                0,
                0,
                SWP_NOMOVE | SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE | SWP_FRAMECHANGED,
            );
        }
    }
}

/// 跨系统圆角双保险、5 档 DWM 硬件表面材质与暗色属性同步（严守无边框双保险铁律）
pub fn apply_popup_chrome_with_material(
    hwnd: HWND,
    dark: bool,
    radius_dip: i32,
    maximized: bool,
    dwm_mode: DwmBackdropMode,
) {
    CLIP_LAST_DARK.store(dark, Ordering::Release);
    CLIP_LAST_MAXIMIZED.store(maximized, Ordering::Release);
    CLIP_LAST_DWM_MODE.store(encode_dwm_mode(dwm_mode), Ordering::Release);
    if hwnd.0.is_null() || !unsafe { IsWindow(Some(hwnd)).as_bool() } {
        CLIP_TRANSLUCENT_BACKDROP.store(false, Ordering::Release);
        return;
    }
    ensure_window_subclass(hwnd);
    sanitize_frameless_window_styles(hwnd);
    let hc = tools3000_win32_shell::runtime_capabilities().high_contrast;
    let effective_mode = if hc { DwmBackdropMode::None } else { dwm_mode };
    let translucent_ok = apply_dwm_surface_backdrop(hwnd, dark, effective_mode);
    CLIP_TRANSLUCENT_BACKDROP.store(translucent_ok, Ordering::Release);
    unsafe {
        let dark_val: i32 = if dark { 1 } else { 0 };
        let _ = DwmSetWindowAttribute(
            hwnd,
            DWMWA_USE_IMMERSIVE_DARK_MODE,
            &dark_val as *const _ as *const c_void,
            std::mem::size_of::<i32>() as u32,
        );

        let corner_pref = if maximized || radius_dip <= 0 {
            DWMWCP_DONOTROUND
        } else {
            DWMWCP_ROUND
        };
        let hw_corners = should_use_win11_hardware_corners();
        let dwm_ok = hw_corners
            && DwmSetWindowAttribute(
                hwnd,
                DWMWA_WINDOW_CORNER_PREFERENCE,
                &corner_pref as *const _ as *const c_void,
                std::mem::size_of_val(&corner_pref) as u32,
            )
            .is_ok();

        if maximized || radius_dip <= 0 || dwm_ok {
            CLIP_USING_WIN10_RGN.store(false, Ordering::Release);
            let _ = SetWindowRgn(hwnd, None, false);
        } else {
            CLIP_USING_WIN10_RGN.store(true, Ordering::Release);
            apply_win10_round_region(hwnd, radius_dip);
        }
    }
}

/// 跨系统圆角双保险与暗色 DWM 属性同步（沿用最近一次设置的材质模式）
pub fn apply_popup_chrome(hwnd: HWND, dark: bool, radius_dip: i32, maximized: bool) {
    let mode = decode_dwm_mode(CLIP_LAST_DWM_MODE.load(Ordering::Acquire));
    apply_popup_chrome_with_material(hwnd, dark, radius_dip, maximized, mode);
}

/// 清理剪贴板 HWND 关联的 DWM 材质缓存（`purgeWindow` 或窗口销毁前调用，防止句柄复用污染）
pub fn cleanup_clipboard_backdrop_cache(hwnd: HWND) {
    CLIP_TRANSLUCENT_BACKDROP.store(false, Ordering::Release);
    CLIP_TRACKING_MOUSE_LEAVE.store(false, Ordering::Release);
    if !hwnd.0.is_null() {
        cleanup_dwm_backdrop_cache(hwnd);
    }
}

pub fn ensure_window_subclass(hwnd: HWND) {
    if hwnd.0.is_null() {
        return;
    }
    let raw = hwnd.0 as isize;
    let needs = SUBCLASSED_HWNDS.with(|s| !s.borrow().contains(&raw));
    if !needs {
        return;
    }
    unsafe {
        if SetWindowSubclass(hwnd, Some(clip_gpui_subclass_proc), CLIP_SUBCLASS_ID, 0).as_bool() {
            SUBCLASSED_HWNDS.with(|s| {
                s.borrow_mut().insert(raw);
            });
            CLIP_LAST_MAXIMIZED.store(IsZoomed(hwnd).as_bool(), Ordering::Release);
        }
    }
}

unsafe fn query_monitor_info(hwnd: HWND) -> Option<MONITORINFO> {
    unsafe {
        let hmon = MonitorFromWindow(hwnd, MONITOR_DEFAULTTONEAREST);
        if hmon.0.is_null() {
            return None;
        }
        let mut mi = MONITORINFO {
            cbSize: std::mem::size_of::<MONITORINFO>() as u32,
            ..Default::default()
        };
        if GetMonitorInfoW(hmon, &mut mi).as_bool() {
            Some(mi)
        } else {
            None
        }
    }
}

unsafe extern "system" fn clip_gpui_subclass_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
    uid: usize,
    ref_data: usize,
) -> LRESULT {
    match std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| unsafe {
        clip_gpui_subclass_proc_inner(hwnd, msg, wparam, lparam, uid, ref_data)
    })) {
        Ok(res) => res,
        Err(_) => unsafe { DefSubclassProc(hwnd, msg, wparam, lparam) },
    }
}

unsafe fn clip_gpui_subclass_proc_inner(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
    _uid: usize,
    _ref_data: usize,
) -> LRESULT {
    if matches!(
        msg,
        WM_LBUTTONDOWN | WM_LBUTTONUP | WM_RBUTTONDOWN | WM_RBUTTONUP | WM_MOUSEMOVE
    ) {
        LAST_POINTER_MOD_FLAGS.store(
            extract_pointer_mod_flags(wparam.0 as u32),
            Ordering::Release,
        );
    }
    unsafe {
    match msg {
        WM_NCDESTROY => {
            let raw = hwnd.0 as isize;
            CLIP_TRACKING_MOUSE_LEAVE.store(false, Ordering::Release);
            CLIP_IN_SIZE_MOVE.store(false, Ordering::Release);
            CLIP_NO_ACTIVATE_DRAG.with(|d| {
                let _ = d.borrow_mut().finish(hwnd);
            });
            cleanup_dwm_backdrop_cache(hwnd);
            SUBCLASSED_HWNDS.with(|s| {
                if let Ok(mut set) = s.try_borrow_mut() {
                    set.remove(&raw);
                }
            });
            let _ = RemoveWindowSubclass(hwnd, Some(clip_gpui_subclass_proc), CLIP_SUBCLASS_ID);
        }
        WM_TIMER => {
            if wparam.0 == NO_ACTIVATE_DRAG_TIMER_ID {
                let step = CLIP_NO_ACTIVATE_DRAG.with(|d| d.borrow_mut().update(hwnd));
                match step {
                    NoActivateDragStep::Moved { .. } | NoActivateDragStep::Unchanged => {
                        return LRESULT(0);
                    }
                    NoActivateDragStep::Finished { moved } => {
                        finalize_no_activate_drag_notify(hwnd, moved);
                        return LRESULT(0);
                    }
                    NoActivateDragStep::Cancelled => {
                        finalize_no_activate_drag_notify(hwnd, false);
                        return LRESULT(0);
                    }
                    NoActivateDragStep::NotActive => {}
                }
            }
        }
        WM_MOUSEMOVE => {
            let step = CLIP_NO_ACTIVATE_DRAG
                .with(|d| d.borrow_mut().update_from_mouse_move(hwnd, wparam.0 as u32));
            match step {
                NoActivateDragStep::Moved { .. } | NoActivateDragStep::Unchanged => {
                    return LRESULT(0);
                }
                NoActivateDragStep::Finished { moved } => {
                    finalize_no_activate_drag_notify(hwnd, moved);
                    return LRESULT(0);
                }
                NoActivateDragStep::Cancelled => {
                    finalize_no_activate_drag_notify(hwnd, false);
                    return LRESULT(0);
                }
                NoActivateDragStep::NotActive => {}
            }
            if is_window_visible(hwnd) && !CLIP_TRACKING_MOUSE_LEAVE.swap(true, Ordering::AcqRel) {
                let mut tme = TRACKMOUSEEVENT {
                    cbSize: std::mem::size_of::<TRACKMOUSEEVENT>() as u32,
                    dwFlags: TME_LEAVE,
                    hwndTrack: hwnd,
                    dwHoverTime: 0,
                };
                if TrackMouseEvent(&mut tme).is_err() {
                    CLIP_TRACKING_MOUSE_LEAVE.store(false, Ordering::Release);
                }
            }
        }
        WM_LBUTTONUP | WM_RBUTTONUP => {
            let swapped = GetSystemMetrics(SM_SWAPBUTTON) != 0;
            let is_primary_up = if swapped {
                msg == WM_RBUTTONUP
            } else {
                msg == WM_LBUTTONUP
            };
            let active_drag = CLIP_NO_ACTIVATE_DRAG.with(|d| d.borrow().is_active_for(hwnd));
            if active_drag && is_primary_up {
                let moved = CLIP_NO_ACTIVATE_DRAG
                    .with(|d| d.borrow_mut().finish(hwnd))
                    .unwrap_or(false);
                finalize_no_activate_drag_notify(hwnd, moved);
            }
        }
        WM_RBUTTONDOWN => {
            let cancelled = CLIP_NO_ACTIVATE_DRAG.with(|d| d.borrow_mut().cancel(hwnd));
            if cancelled {
                finalize_no_activate_drag_notify(hwnd, false);
                return LRESULT(0);
            }
        }
        WM_CAPTURECHANGED => {
            // 非前景 WS_EX_NOACTIVATE 窗口可能无法持久保持内核 Capture；
            // 仅当 GetAsyncKeyState 处于可信同 IL 态且主键确已松开时收尾，跨 UIPI 态交由
            // WM_MOUSEMOVE(wParam) / WM_LBUTTONUP / P1 WM_CLIP_EXTERNAL_POINTER_UP 协同收尾。
            let should_finish = CLIP_NO_ACTIVATE_DRAG.with(|d| {
                let b = d.borrow();
                b.is_active_for(hwnd)
                    && b.is_async_key_state_trustworthy()
                    && !is_primary_mouse_button_down()
            });
            if should_finish {
                let moved = CLIP_NO_ACTIVATE_DRAG
                    .with(|d| d.borrow_mut().finish(hwnd))
                    .unwrap_or(false);
                finalize_no_activate_drag_notify(hwnd, moved);
            }
        }
        WM_CLIP_EXTERNAL_POINTER_MODS => {
            EXTERNAL_POINTER_MOD_FLAGS.store(
                extract_pointer_mod_flags(wparam.0 as u32),
                Ordering::Release,
            );
            return LRESULT(0);
        }
        WM_CLIP_EXTERNAL_POINTER_UP => {
            let raw_msg = wparam.0 as u32;
            EXTERNAL_POINTER_MOD_FLAGS.store(
                extract_pointer_mod_flags(lparam.0 as u32),
                Ordering::Release,
            );
            super::native_drag::notify_external_pointer_up(raw_msg);
            let swapped = GetSystemMetrics(SM_SWAPBUTTON) != 0;
            let is_primary_up = if swapped {
                raw_msg == WM_RBUTTONUP
            } else {
                raw_msg == WM_LBUTTONUP
            };
            if is_primary_up
                && CLIP_NO_ACTIVATE_DRAG.with(|d| d.borrow().is_active_for(hwnd))
                && let Some(moved) = CLIP_NO_ACTIVATE_DRAG.with(|d| d.borrow_mut().finish(hwnd))
            {
                finalize_no_activate_drag_notify(hwnd, moved);
            }
            return LRESULT(0);
        }
        WM_CLIP_EXTERNAL_DRAG_CANCEL => {
            super::native_drag::notify_external_drag_cancel();
            if CLIP_NO_ACTIVATE_DRAG.with(|d| d.borrow_mut().cancel(hwnd)) {
                finalize_no_activate_drag_notify(hwnd, false);
            }
            return LRESULT(0);
        }
        WM_CANCELMODE => {
            if let Some(moved) = CLIP_NO_ACTIVATE_DRAG.with(|d| d.borrow_mut().finish(hwnd)) {
                finalize_no_activate_drag_notify(hwnd, moved);
            }
        }
        WM_MOUSELEAVE => {
            CLIP_TRACKING_MOUSE_LEAVE.store(false, Ordering::Release);
            emit_local(LocalWin32Event::MouseLeave);
        }
        WM_CLIP_BEGIN_NATIVE_DRAG => {
            let item_ids = pending_native_drag_ids_lock()
                .lock()
                .map(|mut g| std::mem::take(&mut *g))
                .unwrap_or_default();
            if !item_ids.is_empty() {
                let async_trustworthy = is_primary_mouse_button_down();
                let _ = ReleaseCapture();
                let cb = NATIVE_DRAG_SINK.with(|c| c.borrow().clone());
                if let Some(f) = cb {
                    f(hwnd, item_ids, async_trustworthy);
                }
                emit_local(LocalWin32Event::PointerGrabCancel);
            }
            return LRESULT(0);
        }
        WM_CLIP_BEGIN_PIN_DRAG => {
            let item_id = PENDING_PIN_DRAG_ITEM_ID.swap(0, Ordering::AcqRel);
            let trigger_kind = PENDING_PIN_DRAG_TRIGGER.swap(0, Ordering::AcqRel);
            if item_id != 0 && trigger_kind != 0 {
                let async_trustworthy = is_pin_drag_button_down(trigger_kind);
                let _ = ReleaseCapture();
                let cb = PIN_DRAG_SINK.with(|c| c.borrow().clone());
                if let Some(f) = cb {
                    f(hwnd, item_id, trigger_kind, async_trustworthy);
                }
                emit_local(LocalWin32Event::PointerGrabCancel);
            }
            return LRESULT(0);
        }
        WM_CLIP_ESCAPE_FALLBACK => {
            ESCAPE_FALLBACK_POSTED.store(false, Ordering::Release);
            if !ESCAPE_HANDLED_BY_GPUI.swap(false, Ordering::AcqRel)
                && is_window_visible(hwnd)
                && !reconcile_ime_composing_state(hwnd)
            {
                let cb = ESCAPE_FALLBACK_SINK.with(|c| c.borrow().clone());
                if let Some(f) = cb {
                    f();
                } else {
                    force_hide_hwnd(hwnd, false);
                    emit_host("hideWindow", json!({ "showEpoch": current_show_epoch() }));
                }
            }
            return LRESULT(0);
        }
        WM_CLIP_ENTER_FALLBACK => {
            ENTER_FALLBACK_POSTED.store(false, Ordering::Release);
            let handled = ENTER_HANDLED_BY_GPUI.swap(false, Ordering::AcqRel);
            let shift = ENTER_FALLBACK_SHIFT.swap(false, Ordering::AcqRel);
            if !handled && is_window_visible(hwnd) && !reconcile_ime_composing_state(hwnd) {
                emit_local(LocalWin32Event::EnterFallback { shift });
            }
            return LRESULT(0);
        }
        WM_KEYDOWN | WM_SYSKEYDOWN => {
            let vk = (wparam.0 & 0xFFFF) as u16;
            let ime_composing = if vk == VK_PROCESSKEY_CODE {
                is_ime_composing()
            } else {
                reconcile_ime_composing_state(hwnd)
            };
            if is_window_visible(hwnd) && !ime_composing {
                let is_mod_down = |mod_vk: i32| -> bool {
                    ((GetKeyState(mod_vk) as u16) & 0x8000) != 0
                        || ((GetAsyncKeyState(mod_vk) as u16) & 0x8000) != 0
                };
                let ctrl = is_mod_down(VK_CONTROL.0 as i32);
                let alt = is_mod_down(VK_MENU.0 as i32)
                    || msg == WM_SYSKEYDOWN
                    || ((lparam.0 as usize) & 0x2000_0000) != 0;
                let shift = is_mod_down(VK_SHIFT.0 as i32);
                let win_down = is_mod_down(VK_LWIN.0 as i32) || is_mod_down(VK_RWIN.0 as i32);
                if ctrl
                    && !alt
                    && !shift
                    && !win_down
                    && vk == 0x5A
                    && UNDO_TOAST_ACTIVE.load(Ordering::Acquire)
                {
                    emit_local(LocalWin32Event::KeyCommand {
                        key: "UndoTrash",
                        digit: 0,
                        alt: false,
                        ctrl: true,
                        shift: false,
                    });
                    return LRESULT(0);
                }
                if let Some((cmd_key, digit)) =
                    resolve_win32_shortcut_command(vk, ctrl, alt, shift, win_down)
                {
                    emit_local(LocalWin32Event::KeyCommand {
                        key: cmd_key,
                        digit,
                        alt,
                        ctrl,
                        shift,
                    });
                    return LRESULT(0);
                }
                if msg == WM_KEYDOWN
                    && let Some(shift_for_enter) =
                        resolve_win32_enter_fallback_key(vk, ctrl, alt, shift, win_down)
                    {
                        ENTER_HANDLED_BY_GPUI.store(false, Ordering::Release);
                        let res = DefSubclassProc(hwnd, msg, wparam, lparam);
                        if !ENTER_HANDLED_BY_GPUI.load(Ordering::Acquire)
                            && is_window_visible(hwnd)
                            && !reconcile_ime_composing_state(hwnd)
                        {
                            ENTER_FALLBACK_SHIFT.store(shift_for_enter, Ordering::Release);
                            if !ENTER_FALLBACK_POSTED.swap(true, Ordering::AcqRel)
                                && PostMessageW(Some(hwnd), WM_CLIP_ENTER_FALLBACK, WPARAM(0), LPARAM(0))
                                    .is_err()
                            {
                                ENTER_FALLBACK_POSTED.store(false, Ordering::Release);
                            }
                        }
                        return res;
                    }
                if msg == WM_KEYDOWN && wparam.0 == VK_ESCAPE.0 as usize {
                    ESCAPE_HANDLED_BY_GPUI.store(false, Ordering::Release);
                    let res = DefSubclassProc(hwnd, msg, wparam, lparam);
                    if !ESCAPE_HANDLED_BY_GPUI.load(Ordering::Acquire)
                        && is_window_visible(hwnd)
                        && !reconcile_ime_composing_state(hwnd)
                        && !ESCAPE_FALLBACK_POSTED.swap(true, Ordering::AcqRel)
                        && PostMessageW(Some(hwnd), WM_CLIP_ESCAPE_FALLBACK, WPARAM(0), LPARAM(0))
                            .is_err()
                    {
                        ESCAPE_FALLBACK_POSTED.store(false, Ordering::Release);
                    }
                    return res;
                }
            }
        }
        WM_QUERYENDSESSION => {
            CLIP_OS_SHUTDOWN_IN_PROGRESS.store(true, Ordering::Release);
            return LRESULT(1);
        }
        WM_ENDSESSION => {
            let ending = wparam.0 != 0;
            CLIP_OS_SHUTDOWN_IN_PROGRESS.store(ending, Ordering::Release);
            if ending {
                force_hide_hwnd(hwnd, false);
            }
            emit_host("osEndSession", json!({ "ending": ending }));
            return LRESULT(0);
        }
        WM_CLOSE => {
            if CLIP_OS_SHUTDOWN_IN_PROGRESS.load(Ordering::Acquire) {
                force_hide_hwnd(hwnd, false);
                emit_host("osEndSession", json!({ "ending": true }));
                return LRESULT(0);
            }
            let cb = CLOSE_REQUEST_SINK.with(|c| c.borrow().clone());
            if let Some(f) = cb {
                f();
            } else {
                force_hide_hwnd(hwnd, false);
                emit_host("hideWindow", json!({ "showEpoch": current_show_epoch() }));
            }
            return LRESULT(0);
        }
        WM_GETMINMAXINFO => {
            if lparam.0 != 0 {
                let mmi = &mut *(lparam.0 as *mut MINMAXINFO);
                let dpi = GetDpiForWindow(hwnd).max(96) as f32;
                let scale = dpi / 96.0;
                let min_w_dip = CLIP_MIN_WIDTH_DIP
                    .load(Ordering::Acquire)
                    .max(MIN_WINDOW_WIDTH_DIP);
                mmi.ptMinTrackSize.x = (min_w_dip as f32 * scale).round() as i32;
                mmi.ptMinTrackSize.y = (MIN_WINDOW_HEIGHT_DIP as f32 * scale).round() as i32;
                if let Some(mi) = query_monitor_info(hwnd) {
                    mmi.ptMaxPosition.x = mi.rcWork.left - mi.rcMonitor.left;
                    mmi.ptMaxPosition.y = mi.rcWork.top - mi.rcMonitor.top;
                    mmi.ptMaxSize.x = mi.rcWork.right - mi.rcWork.left;
                    mmi.ptMaxSize.y = mi.rcWork.bottom - mi.rcWork.top;
                }
                return LRESULT(0);
            }
        }
        WM_NCHITTEST => {
            let can_resize =
                CLIP_RESIZE_ENABLED.load(Ordering::Acquire) && !IsZoomed(hwnd).as_bool();
            if can_resize {
                let mut rc = RECT::default();
                if GetWindowRect(hwnd, &mut rc).is_ok() {
                    let x = ((lparam.0 & 0xFFFF) as u16 as i16) as i32;
                    let y = (((lparam.0 >> 16) & 0xFFFF) as u16 as i16) as i32;
                    let scale = (GetDpiForWindow(hwnd).max(96) as f32) / 96.0;
                    let edge_px = (DEFAULT_RESIZE_EDGE_DIP * scale).round().max(6.0) as i32;
                    let top_edge_px = (DEFAULT_TOP_RESIZE_EDGE_WITH_DRAG_STRIP_DIP * scale)
                        .round()
                        .max(3.0) as i32;
                    let corner_px = (DEFAULT_RESIZE_CORNER_DIP * scale).round().max(10.0) as i32;
                    let hit = hit_test_8way_with_top_edge(
                        x,
                        y,
                        rc.left,
                        rc.top,
                        rc.right,
                        rc.bottom,
                        edge_px,
                        top_edge_px,
                        corner_px,
                    );
                    if is_resize_hit_test(hit) {
                        return LRESULT(hit as isize);
                    }
                }
            }
            // 未命中缩放区（含锁定尺寸/最大化态）时显式返回 HTCLIENT，防止 GPUI 顶边命中越权缩放
            return LRESULT(HTCLIENT as isize);
        }
        WM_SETCURSOR => {
            let ht = (lparam.0 & 0xFFFF) as u32;
            if is_resize_hit_test(ht) {
                return DefWindowProcW(hwnd, msg, wparam, lparam);
            }
        }
        WM_NCLBUTTONDOWN | WM_NCLBUTTONDBLCLK => {
            let ht = wparam.0 as u32;
            if is_resize_hit_test(ht) {
                if CLIP_RESIZE_ENABLED.load(Ordering::Acquire) && !IsZoomed(hwnd).as_bool() {
                    // 临界区严禁调 SetWindowPos(..., SWP_FRAMECHANGED)：就地确保可调样式并摘除
                    // WS_EX_NOACTIVATE，避免同步非客户区重算打断无焦态首次原生 SC_SIZE 启动。
                    let _ = ensure_resizable_frameless_style_in_place(hwnd);
                    CLIP_NO_ACTIVATE_MODE.store(false, Ordering::Release);
                    let _ = strip_no_activate_style_in_place(hwnd);
                    return DefWindowProcW(hwnd, msg, wparam, lparam);
                }
                return LRESULT(0);
            }
        }
        WM_STYLECHANGING => {
            if lparam.0 != 0 {
                let ss = &mut *(lparam.0 as *mut STYLESTRUCT);
                if wparam.0 as i32 == GWL_STYLE.0 {
                    ss.styleNew = strip_frameless_caption_style(ss.styleNew);
                } else if wparam.0 as i32 == GWL_EXSTYLE.0 {
                    ss.styleNew = strip_frameless_ex_style(ss.styleNew);
                }
            }
        }
        WM_NCCALCSIZE => {
            if wparam.0 != 0 && lparam.0 != 0 && IsZoomed(hwnd).as_bool()
                && let Some(mi) = query_monitor_info(hwnd) {
                    let params = &mut *(lparam.0 as *mut NCCALCSIZE_PARAMS);
                    params.rgrc[0] = mi.rcWork;
                }
            return LRESULT(0);
        }
        WM_NCACTIVATE => {
            if !IsIconic(hwnd).as_bool() {
                return DefSubclassProc(hwnd, msg, wparam, LPARAM(-1));
            }
        }
        WM_NCPAINT => {
            if !should_use_win11_hardware_corners() || CLIP_USING_WIN10_RGN.load(Ordering::Acquire)
            {
                return LRESULT(0);
            }
            let mut nc_enabled = BOOL(1);
            let dwm_query_ok = DwmGetWindowAttribute(
                hwnd,
                DWMWA_NCRENDERING_ENABLED,
                &mut nc_enabled as *mut _ as *mut c_void,
                std::mem::size_of::<BOOL>() as u32,
            )
            .is_ok();
            if !dwm_query_ok || !nc_enabled.as_bool() {
                return LRESULT(0);
            }
        }
        WM_ERASEBKGND => {
            if !CLIP_TRANSLUCENT_BACKDROP.load(Ordering::Acquire) && wparam.0 != 0 {
                let hdc = HDC(wparam.0 as *mut c_void);
                let mut rc = RECT::default();
                if GetClientRect(hwnd, &mut rc).is_ok() {
                    let dark = CLIP_LAST_DARK.load(Ordering::Acquire);
                    let hc = tools3000_win32_shell::runtime_capabilities().high_contrast;
                    let brush = CreateSolidBrush(COLORREF(
                        theme_background_colorref_for_contrast(dark, hc),
                    ));
                    if !brush.0.is_null() {
                        let _ = FillRect(hdc, &rc, brush);
                        let _ = DeleteObject(brush.into());
                    }
                }
            }
            return LRESULT(1);
        }
        WM_DWMCOMPOSITIONCHANGED => {
            let caps = tools3000_win32_shell::refresh_runtime_capabilities();
            let prev_rev = CLIP_LAST_CAPS_REVISION.swap(caps.revision, Ordering::AcqRel);
            let dark = CLIP_LAST_DARK.load(Ordering::Acquire);
            let maxd = IsZoomed(hwnd).as_bool();
            apply_popup_chrome(hwnd, dark, 12, maxd);
            if should_notify_capabilities_refresh(prev_rev, caps.revision) {
                emit_local(LocalWin32Event::SystemCapabilitiesChanged);
            }
        }
        WM_SETTINGCHANGE | WM_THEMECHANGED_MSG | WM_SYSCOLORCHANGE_MSG => {
            let res = DefSubclassProc(hwnd, msg, wparam, lparam);
            let caps = tools3000_win32_shell::refresh_runtime_capabilities();
            let prev_rev = CLIP_LAST_CAPS_REVISION.swap(caps.revision, Ordering::AcqRel);
            if should_notify_capabilities_refresh(prev_rev, caps.revision) {
                let dark = CLIP_LAST_DARK.load(Ordering::Acquire);
                let maxd = IsZoomed(hwnd).as_bool();
                apply_popup_chrome(hwnd, dark, 12, maxd);
                emit_local(LocalWin32Event::SystemCapabilitiesChanged);
            }
            return res;
        }
        WM_SIZE => {
            CLIP_LAST_RESYNC_SIZE_PACKED.store(0, Ordering::Release);
            let res = DefSubclassProc(hwnd, msg, wparam, lparam);
            let maxd = IsZoomed(hwnd).as_bool();
            let prev_maxd = CLIP_LAST_MAXIMIZED.swap(maxd, Ordering::AcqRel);
            if maxd != prev_maxd {
                let dark = CLIP_LAST_DARK.load(Ordering::Acquire);
                apply_popup_chrome(hwnd, dark, 12, maxd);
                emit_local(LocalWin32Event::MaximizedChanged(maxd));
                emit_host("maximizeChanged", json!({ "maximized": maxd }));
            } else if !maxd
                && wparam.0 != SIZE_MINIMIZED as usize
                && CLIP_USING_WIN10_RGN.load(Ordering::Acquire)
            {
                let w = (lparam.0 & 0xFFFF) as i32;
                let h = ((lparam.0 >> 16) & 0xFFFF) as i32;
                if w > 0 && h > 0 {
                    apply_win10_round_region(hwnd, 12);
                }
            }
            return res;
        }
        WM_MOUSEACTIVATE => {
            let cached_no_activate = CLIP_NO_ACTIVATE_MODE.load(Ordering::Acquire);
            let hw_has_no_activate =
                (GetWindowLongPtrW(hwnd, GWL_EXSTYLE) as u32 & WS_EX_NOACTIVATE.0) != 0;
            let no_activate = cached_no_activate || hw_has_no_activate;
            if no_activate {
                let ht = (lparam.0 & 0xFFFF) as u32;
                let mouse_msg = ((lparam.0 as usize >> 16) & 0xFFFF) as u32;
                if is_resize_hit_test(ht)
                    && matches!(mouse_msg, WM_LBUTTONDOWN | WM_LBUTTONDBLCLK)
                {
                    // 仅就地摘除 WS_EX_NOACTIVATE（零 SWP_FRAMECHANGED），放行 MA_ACTIVATE 给内核原生激活，
                    // 确保紧随其后的 WM_NCLBUTTONDOWN -> SC_SIZE 首次即 1px 不差生效。
                    CLIP_NO_ACTIVATE_MODE.store(false, Ordering::Release);
                    let _ = strip_no_activate_style_in_place(hwnd);
                    emit_request_focus_coalesced(hwnd, "resizeEdge", true);
                    emit_local(LocalWin32Event::FocusChanged(true));
                    return LRESULT(MA_ACTIVATE as isize);
                }
                let modal_typing = CLIP_MODAL_TYPING_ACTIVE.load(Ordering::Acquire);
                let mut search_rect = (
                    CLIP_SEARCH_RECT_LEFT.load(Ordering::Acquire),
                    CLIP_SEARCH_RECT_TOP.load(Ordering::Acquire),
                    CLIP_SEARCH_RECT_RIGHT.load(Ordering::Acquire),
                    CLIP_SEARCH_RECT_BOTTOM.load(Ordering::Acquire),
                );
                if search_rect.2 <= search_rect.0 || search_rect.3 <= search_rect.1 {
                    let mut crc = RECT::default();
                    if GetClientRect(hwnd, &mut crc).is_ok() {
                        let dpi = GetDpiForWindow(hwnd).max(96);
                        search_rect = fallback_search_rect_for_client(
                            crc.right - crc.left,
                            crc.bottom - crc.top,
                            dpi,
                        );
                    }
                }
                let detail_rect = (
                    CLIP_DETAIL_RECT_LEFT.load(Ordering::Acquire),
                    CLIP_DETAIL_RECT_TOP.load(Ordering::Acquire),
                    CLIP_DETAIL_RECT_RIGHT.load(Ordering::Acquire),
                    CLIP_DETAIL_RECT_BOTTOM.load(Ordering::Acquire),
                );
                let mut pt = POINT::default();
                let (cx, cy) = if GetCursorPos(&mut pt).is_ok()
                    && ScreenToClient(hwnd, &mut pt).as_bool()
                {
                    (pt.x, pt.y)
                } else {
                    (-10_000, -10_000)
                };
                if should_activate_on_mouse_activate_with_zones(
                    no_activate,
                    modal_typing,
                    cx,
                    cy,
                    search_rect,
                    detail_rect,
                    mouse_msg,
                ) {
                    // 无焦态首击搜索框/正文划词区/编辑态黄金时序：
                    // 1. 立即摘除 WS_EX_NOACTIVATE；
                    // 2. 0ms 优先直发 requestFocus 给高权限 P1（破除 Medium-IL vs High-IL UIPI 限制）；
                    // 3. 本地仅跑非阻塞快路径（0 SendMessageTimeoutW 50ms 阻塞、0 SwitchToThisWindow 重入）；
                    // 4. 返回 MA_ACTIVATE 放行后续 WM_LBUTTONDOWN。
                    set_no_activate_mode(hwnd, false);
                    emit_request_focus_coalesced(hwnd, "mouseActivate", true);
                    emit_local(LocalWin32Event::FocusChanged(true));
                    let _ = activate_window_for_typing_fast(hwnd);
                    return LRESULT(MA_ACTIVATE as isize);
                }
                return LRESULT(MA_NOACTIVATE as isize);
            }
        }
        WM_SYSCOMMAND => {
            let cmd = (wparam.0 & 0xFFF0) as u32;
            if cmd == SC_KEYMENU || cmd == SC_CONTEXTHELP {
                return LRESULT(0);
            }
        }
        WM_HELP => return LRESULT(0),
        WM_MENUCHAR => return LRESULT(((MNC_CLOSE as usize) << 16) as isize),
        WM_IME_STARTCOMPOSITION_MSG => {
            CLIP_IME_COMPOSING.store(true, Ordering::Release);
            emit_local(LocalWin32Event::ImeChanged(true));
        }
        WM_IME_ENDCOMPOSITION_MSG => {
            CLIP_IME_COMPOSING.store(false, Ordering::Release);
            emit_local(LocalWin32Event::ImeChanged(false));
        }
        WM_ACTIVATE => {
            let state = (wparam.0 & 0xFFFF) as u32;
            let active = state != WA_INACTIVE;
            let cached_no_activate = CLIP_NO_ACTIVATE_MODE.load(Ordering::Acquire);
            if active {
                let hw_has_no_activate =
                    (GetWindowLongPtrW(hwnd, GWL_EXSTYLE) as u32 & WS_EX_NOACTIVATE.0) != 0;
                let effective_no_activate = resolve_effective_no_activate_on_wm_activate(
                    cached_no_activate,
                    hw_has_no_activate,
                );
                if cached_no_activate && !effective_no_activate {
                    CLIP_NO_ACTIVATE_MODE.store(false, Ordering::Release);
                }
                if should_emit_window_activated(active, effective_no_activate) {
                    emit_local(LocalWin32Event::FocusChanged(true));
                    emit_host("windowActivated", json!({ "prevHwnd": lparam.0 }));
                }
            } else {
                emit_local(LocalWin32Event::FocusChanged(false));
                if CLIP_IME_COMPOSING.swap(false, Ordering::AcqRel) {
                    emit_local(LocalWin32Event::ImeChanged(false));
                }
                if should_emit_window_deactivated(
                    false,
                    CLIP_SUPPRESS_DEACTIVATE_NOTIFY.load(Ordering::Acquire),
                ) {
                    emit_host(
                        "windowDeactivated",
                        json!({ "showEpoch": current_show_epoch() }),
                    );
                }
            }
        }
        WM_ENTERSIZEMOVE => {
            CLIP_IN_SIZE_MOVE.store(true, Ordering::Release);
            emit_host("sizeMoveBegin", json!({}));
        }
        WM_EXITSIZEMOVE => {
            CLIP_IN_SIZE_MOVE.store(false, Ordering::Release);
            emit_host("sizeMoveEnd", json!({}));
            let mut rc = RECT::default();
            if GetWindowRect(hwnd, &mut rc).is_ok() {
                let dpi = GetDpiForWindow(hwnd).max(96);
                let maxd = IsZoomed(hwnd).as_bool();
                let dark = CLIP_LAST_DARK.load(Ordering::Acquire);
                apply_popup_chrome(hwnd, dark, 12, maxd);
                emit_host(
                    "boundsChanged",
                    json!({
                        "left": rc.left,
                        "top": rc.top,
                        "right": rc.right,
                        "bottom": rc.bottom,
                        "dpi": dpi,
                        "maximized": maxd,
                    }),
                );
            }
            emit_local(LocalWin32Event::PointerGrabCancel);
        }
        WM_DPICHANGED => {
            let dpi = ((wparam.0 & 0xFFFF) as u32).max(96);
            let handled_by_no_activate_drag = if lparam.0 != 0 {
                let suggested = *(lparam.0 as *const RECT);
                CLIP_NO_ACTIVATE_DRAG.with(|d| d.borrow_mut().handle_dpi_changed(hwnd, suggested))
            } else {
                false
            };
            let res = if handled_by_no_activate_drag {
                LRESULT(0)
            } else {
                DefSubclassProc(hwnd, msg, wparam, lparam)
            };
            let dark = CLIP_LAST_DARK.load(Ordering::Acquire);
            let maxd = IsZoomed(hwnd).as_bool();
            apply_popup_chrome(hwnd, dark, 12, maxd);
            emit_local(LocalWin32Event::DpiChanged(dpi));
            emit_host("dpiChanged", json!({ "dpi": dpi }));
            return res;
        }
        _ => {}
    }
    DefSubclassProc(hwnd, msg, wparam, lparam)
    }
}

/// 当宿主未下发有效落位矩形时，基于光标所在显示器工作区计算 760×560 居中安全起点（防止撑爆全屏）。
pub fn compute_fallback_centered_origin(width_px: i32, height_px: i32) -> (i32, i32) {
    unsafe {
        let mut pt = POINT::default();
        let _ = GetCursorPos(&mut pt);
        let hmon = MonitorFromPoint(pt, MONITOR_DEFAULTTONEAREST);
        let mut mi = MONITORINFO {
            cbSize: std::mem::size_of::<MONITORINFO>() as u32,
            ..Default::default()
        };
        if GetMonitorInfoW(hmon, &mut mi).as_bool() {
            let w = mi.rcWork;
            let cx = w.left + ((w.right - w.left) - width_px) / 2;
            let cy = w.top + ((w.bottom - w.top) - height_px) / 2;
            return (cx.max(w.left + 8), cy.max(w.top + 8));
        }
    }
    (240, 140)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn eight_way_resize_codes_match_win32_sc_size_wmsz_constants() {
        assert_eq!(sc_size_wparam_for_resize_dir(RESIZE_DIR_W), Some(0xF001));
        assert_eq!(sc_size_wparam_for_resize_dir(RESIZE_DIR_E), Some(0xF002));
        assert_eq!(sc_size_wparam_for_resize_dir(RESIZE_DIR_N), Some(0xF003));
        assert_eq!(sc_size_wparam_for_resize_dir(RESIZE_DIR_NW), Some(0xF004));
        assert_eq!(sc_size_wparam_for_resize_dir(RESIZE_DIR_NE), Some(0xF005));
        assert_eq!(sc_size_wparam_for_resize_dir(RESIZE_DIR_S), Some(0xF006));
        assert_eq!(sc_size_wparam_for_resize_dir(RESIZE_DIR_SW), Some(0xF007));
        assert_eq!(sc_size_wparam_for_resize_dir(RESIZE_DIR_SE), Some(0xF008));
        assert_eq!(sc_size_wparam_for_resize_dir(0), None);
        assert_eq!(sc_size_wparam_for_resize_dir(9), None);
        assert_eq!(sc_size_wparam_for_resize_dir(-1), None);
    }

    #[test]
    fn mouse_activate_promotes_typing_zones_while_preserving_focus_free_list_clicks() {
        let search_rect = (140, 12, 770, 72);
        // 1. 无焦悬浮态点击顶栏搜索框正中央（含 150% DPI 靶心 x=456, y=42）-> 放行真激活 MA_ACTIVATE
        assert!(should_activate_on_mouse_activate(
            true,
            false,
            456,
            42,
            search_rect,
            WM_LBUTTONDOWN
        ));
        // 2. 宽容 4px 焦点环边缘点击同样放行，但纯鼠标移动绝不触发误激活
        assert!(should_activate_on_mouse_activate(
            true,
            false,
            136,
            76,
            search_rect,
            WM_LBUTTONDOWN
        ));
        assert!(!should_activate_on_mouse_activate(
            true,
            false,
            456,
            42,
            search_rect,
            WM_MOUSEMOVE
        ));
        // 3. 点击卡片列表区（y=192）与顶栏右侧控制按钮（x=1008）严格维持无焦悬浮态 MA_NOACTIVATE
        assert!(!should_activate_on_mouse_activate(
            true,
            false,
            210,
            192,
            search_rect,
            WM_LBUTTONDOWN
        ));
        assert!(!should_activate_on_mouse_activate(
            true,
            false,
            1008,
            42,
            search_rect,
            WM_LBUTTONDOWN
        ));
        // 4. 备注弹窗或详情文本编辑态打开时，任意左/右键按下均放行激活打字
        assert!(should_activate_on_mouse_activate(
            true,
            true,
            210,
            300,
            search_rect,
            WM_LBUTTONDOWN
        ));
        // 5. 已经处于常规激活态时无需拦截
        assert!(!should_activate_on_mouse_activate(
            false,
            false,
            456,
            42,
            search_rect,
            WM_LBUTTONDOWN
        ));
    }

    #[test]
    fn wm_activate_syncs_cross_process_no_activate_strip() {
        assert!(!resolve_effective_no_activate_on_wm_activate(true, false));
        assert!(resolve_effective_no_activate_on_wm_activate(true, true));
        assert!(!resolve_effective_no_activate_on_wm_activate(false, true));
        assert!(!resolve_effective_no_activate_on_wm_activate(false, false));
    }

    #[test]
    fn mouse_activate_zones_and_fallback_cover_150dpi_search_and_detail_viewer() {
        // 1. 首帧兜底矩形在 150% DPI 1140x840 下精准覆盖搜索框靶心 (456, 42) 且避开置顶按钮 (1008, 42)
        let fb = fallback_search_rect_for_client(1140, 840, 144);
        assert!(should_activate_on_mouse_activate(
            true,
            false,
            456,
            42,
            fb,
            WM_LBUTTONDOWN
        ));
        assert!(!should_activate_on_mouse_activate(
            true,
            false,
            1008,
            42,
            fb,
            WM_LBUTTONDOWN
        ));

        // 2. 右侧只读正文预览区 (Step 4b 靶心 x=821, y=270) 放行 MA_ACTIVATE，底部操作栏 (y=750) 保持无焦
        let detail_rect = (660, 255, 1120, 710);
        assert!(should_activate_on_mouse_activate_with_zones(
            true,
            false,
            821,
            270,
            fb,
            detail_rect,
            WM_LBUTTONDOWN
        ));
        assert!(!should_activate_on_mouse_activate_with_zones(
            true,
            false,
            821,
            750,
            fb,
            detail_rect,
            WM_LBUTTONDOWN
        ));

        // 3. requestFocus 短窗口合并策略：强制首击必发，24ms 内重复回调合并，超过 24ms 允许补发
        assert!(!should_coalesce_request_focus_ipc(100, 100, true));
        assert!(!should_coalesce_request_focus_ipc(100, 0, false));
        assert!(should_coalesce_request_focus_ipc(110, 100, false));
        assert!(should_coalesce_request_focus_ipc(123, 100, false));
        assert!(!should_coalesce_request_focus_ipc(124, 100, false));
    }

    #[test]
    fn pointer_mod_flags_preserve_ctrl_and_shift_across_no_activate_and_uipi() {
        assert_eq!(extract_pointer_mod_flags(0x0001), 0);
        assert_eq!(extract_pointer_mod_flags(0x0009), MK_CONTROL_FLAG);
        assert_eq!(extract_pointer_mod_flags(0x0005), MK_SHIFT_FLAG);
        assert_eq!(
            extract_pointer_mod_flags(0x000D),
            MK_CONTROL_FLAG | MK_SHIFT_FLAG
        );
    }
}

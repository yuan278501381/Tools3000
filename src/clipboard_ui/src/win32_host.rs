// ─────────────────────────────────────────────────────────────────────────────
// win32_host.rs — Slint 剪贴板窗口的 Win32 原生深度融合层
//
// 核心能力（严格对齐 Tools3000 工程铁律与 ClipboardWindow.cpp 全部历史修复）:
//   1. 出生即 WS_EX_NOACTIVATE + WS_EX_TOOLWINDOW（杜绝 Win11 ForegroundStaging 劫持）；
//   2. 跨系统通用圆角双保险（Win11 纯硬件 DWMWCP_ROUND / Win10 RGN 降级，最大化 0 圆角）
//      + 无边框非客户区保护（WM_NCCALCSIZE 工作区对齐防遮挡任务栏 / WM_NCACTIVATE / 条件 WM_NCPAINT）；
//   3. 同线程原生 OLE 拖拽派发（WM_CLIP_BEGIN_NATIVE_DRAG 在拥有 HWND 的 Slint 线程直接运行 DoDragDrop，
//      彻底根治跨线程 SetCapture 静默失效导致的 4 分钟主线程卡死）；
//   4. 0ms 零阻塞可靠关闭（拦截 WM_CLOSE 避免销毁热窗 + force_hide_hwnd）；
//   5. 异步 WM_SYSCOMMAND 拖移/8向缩放 + 四点闭合抓手锁定 + 混合 DPI 两阶段精准落位；
//   6. KeyboardPipeline 拦截 SC_KEYMENU/SC_CONTEXTHELP/WM_HELP/WM_MENUCHAR + IME 组合态追踪。
// ─────────────────────────────────────────────────────────────────────────────

use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
use std::ffi::c_void;
use std::rc::Rc;
use std::sync::atomic::{AtomicBool, AtomicIsize, AtomicU32, AtomicU64, Ordering};
use std::sync::OnceLock;

use raw_window_handle::{HasWindowHandle, RawWindowHandle};
use windows::Win32::Foundation::{BOOL, COLORREF, HWND, LPARAM, LRESULT, POINT, RECT, WPARAM};
use windows::Win32::Graphics::Dwm::{
    DwmGetWindowAttribute, DwmIsCompositionEnabled, DwmSetWindowAttribute,
    DWMWA_NCRENDERING_ENABLED, DWMWA_USE_IMMERSIVE_DARK_MODE, DWMWA_WINDOW_CORNER_PREFERENCE,
    DWMWCP_DONOTROUND, DWMWCP_ROUND,
};
use windows::Win32::Graphics::Gdi::{
    CreateBitmap, CreateDIBSection, CreateRoundRectRgn, CreateSolidBrush, DeleteObject, FillRect,
    GetMonitorInfoW, InvalidateRect, MonitorFromWindow, RedrawWindow, ScreenToClient, SetWindowRgn,
    BITMAPINFO, BITMAPINFOHEADER, BI_RGB, DIB_RGB_COLORS, HBITMAP, HDC, HRGN, MONITORINFO,
    MONITOR_DEFAULTTONEAREST, RDW_ALLCHILDREN, RDW_FRAME, RDW_INVALIDATE, RDW_UPDATENOW,
};
use windows::Win32::System::LibraryLoader::{GetModuleHandleW, GetProcAddress, LoadLibraryW};
use windows::Win32::UI::HiDpi::{GetDpiForWindow, GetSystemMetricsForDpi};
use windows::Win32::UI::Input::{RegisterRawInputDevices, RAWINPUTDEVICE, RIDEV_REMOVE};
use windows::Win32::UI::Input::KeyboardAndMouse::{
    GetAsyncKeyState, GetKeyState, ReleaseCapture, VK_CONTROL, VK_ESCAPE, VK_LBUTTON, VK_LWIN,
    VK_MBUTTON, VK_MENU, VK_RBUTTON, VK_RETURN, VK_RWIN, VK_SHIFT,
};
use windows::Win32::UI::Shell::{DefSubclassProc, RemoveWindowSubclass, SetWindowSubclass};
use windows::Win32::UI::WindowsAndMessaging::{
    AllowSetForegroundWindow, CreateIconIndirect, DestroyIcon, GetClientRect, GetCursor,
    GetCursorPos, GetForegroundWindow, GetSystemMetrics, GetWindowLongPtrW, GetWindowRect,
    IsIconic, IsWindow, IsWindowVisible, IsZoomed, LoadCursorW, PostMessageW, SetCursor,
    SetForegroundWindow, SetWindowLongPtrW, SetWindowPos, ShowWindow, ASFW_ANY, GWL_EXSTYLE,
    GWL_STYLE, HCURSOR, HICON, HTCLIENT, HWND_NOTOPMOST, HWND_TOPMOST, ICONINFO, IDC_SIZEALL,
    MA_NOACTIVATE, MINMAXINFO, MNC_CLOSE, NCCALCSIZE_PARAMS, SC_CONTEXTHELP, SC_KEYMENU, SC_MOVE,
    SIZE_MINIMIZED, SM_CXCURSOR, SM_REMOTESESSION, SM_SWAPBUTTON, STYLESTRUCT, SWP_FRAMECHANGED,
    SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOSIZE, SWP_NOZORDER, SW_HIDE, SW_MAXIMIZE, SW_RESTORE,
    WA_INACTIVE, WM_ACTIVATE, WM_APP, WM_CANCELMODE, WM_CAPTURECHANGED, WM_CLOSE, WM_DPICHANGED,
    WM_DWMCOMPOSITIONCHANGED, WM_ENDSESSION, WM_ENTERSIZEMOVE, WM_ERASEBKGND, WM_EXITSIZEMOVE,
    WM_GETMINMAXINFO, WM_HELP, WM_KEYDOWN, WM_LBUTTONDBLCLK, WM_LBUTTONDOWN, WM_LBUTTONUP,
    WM_MBUTTONDBLCLK, WM_MBUTTONDOWN, WM_MBUTTONUP, WM_MENUCHAR, WM_MOUSEACTIVATE,
    WM_MOUSEHWHEEL, WM_MOUSEMOVE, WM_MOUSEWHEEL, WM_MOVING,
    WM_NCACTIVATE, WM_NCCALCSIZE, WM_NCDESTROY, WM_NCPAINT, WM_QUERYENDSESSION, WM_SETCURSOR,
    WM_SETTINGCHANGE, WM_SIZE, WM_STYLECHANGING, WM_SYSCOMMAND, WM_SYSKEYDOWN, WS_BORDER,
    WS_CAPTION, WS_DLGFRAME, WS_EX_CLIENTEDGE, WS_EX_DLGMODALFRAME, WS_EX_NOACTIVATE,
    WS_EX_TOOLWINDOW, WS_EX_TOPMOST, WS_EX_WINDOWEDGE, WS_SYSMENU,
};

const CLIP_SUBCLASS_ID: usize = 0x5433_434C; // "T3CL"
const WM_CLIP_BEGIN_NATIVE_DRAG: u32 = WM_APP + 0x41;
const WM_CLIP_SYNC_CURSOR: u32 = WM_APP + 0x42;
const WM_CLIP_RESET_POINTER_GRAB: u32 = WM_APP + 0x43;
const WM_CLIP_ESCAPE_FALLBACK: u32 = WM_APP + 0x44;
const WM_CLIP_GROUP_NAV_FALLBACK: u32 = WM_APP + 0x45;
const WM_CLIP_ENTER_FALLBACK: u32 = WM_APP + 0x46;
const WM_CLIP_BEGIN_PIN_DRAG: u32 = WM_APP + 0x47;
const HID_USAGE_PAGE_GENERIC: u16 = 0x01;
const HID_USAGE_GENERIC_MOUSE: u16 = 0x02;
const HID_USAGE_GENERIC_KEYBOARD: u16 = 0x06;
const WM_IME_STARTCOMPOSITION_MSG: u32 = 0x010D;
const WM_IME_ENDCOMPOSITION_MSG: u32 = 0x010E;
const WM_SYSCOLORCHANGE_MSG: u32 = 0x0015;
const WM_THEMECHANGED_MSG: u32 = 0x031A;
const VK_PROCESSKEY_CODE: u16 = 0x00E5;
const GCS_COMPSTR: u32 = 0x0008;
const MK_LBUTTON_MASK: usize = 0x0001;
const MK_MBUTTON_MASK: usize = 0x0010;

const MIN_WINDOW_WIDTH_DIP: i32 = 380;
const MIN_WINDOW_HEIGHT_DIP: i32 = 360;

static CLIP_NO_ACTIVATE_MODE: AtomicBool = AtomicBool::new(true);
static CLIP_ACTIVE_HWND: AtomicIsize = AtomicIsize::new(0);
static CLIP_SHOW_EPOCH: AtomicU64 = AtomicU64::new(0);
static CLIP_IN_SIZE_MOVE: AtomicBool = AtomicBool::new(false);
static CLIP_PENDING_MOVE_DRAG: AtomicBool = AtomicBool::new(false);
static CLIP_DRAGGING_WINDOW: AtomicBool = AtomicBool::new(false);
static CLIP_WINIT_LBUTTON_DOWN: AtomicBool = AtomicBool::new(false);
static CLIP_WINIT_MBUTTON_DOWN: AtomicBool = AtomicBool::new(false);
static CLIP_RESETTING_POINTER_GRAB: AtomicBool = AtomicBool::new(false);
static CLIP_HOVERING_GRAB_ZONE: AtomicBool = AtomicBool::new(false);
static CURSOR_SYNC_POSTED: AtomicBool = AtomicBool::new(false);
static POINTER_RESET_POSTED: AtomicBool = AtomicBool::new(false);
static POINTER_RESET_REHOVER: AtomicBool = AtomicBool::new(false);
static CLIP_USING_WIN10_RGN: AtomicBool = AtomicBool::new(false);
static CLIP_APPLYING_PROGRAMMATIC_BOUNDS: AtomicBool = AtomicBool::new(false);
static CLIP_IME_COMPOSING: AtomicBool = AtomicBool::new(false);
static CLIP_LAST_DARK: AtomicBool = AtomicBool::new(false);
static CLIP_LAST_MAXIMIZED: AtomicBool = AtomicBool::new(false);
static PENDING_NATIVE_DRAG_ITEM_ID: AtomicU64 = AtomicU64::new(0);
static PENDING_PIN_DRAG_ITEM_ID: AtomicU64 = AtomicU64::new(0);
static PENDING_PIN_DRAG_TRIGGER: AtomicU32 = AtomicU32::new(0);
static ESCAPE_HANDLED_BY_SLINT: AtomicBool = AtomicBool::new(false);
static ESCAPE_FALLBACK_POSTED: AtomicBool = AtomicBool::new(false);
static ENTER_HANDLED_BY_SLINT: AtomicBool = AtomicBool::new(false);
static ENTER_FALLBACK_POSTED: AtomicBool = AtomicBool::new(false);
static ENTER_FALLBACK_SHIFT: AtomicBool = AtomicBool::new(false);
static GROUP_NAV_SEQ: AtomicU64 = AtomicU64::new(0);
static GROUP_NAV_HANDLED_SEQ: AtomicU64 = AtomicU64::new(0);
static CLIP_SUPPRESS_DEACTIVATE_NOTIFY: AtomicBool = AtomicBool::new(false);
static UNDO_TOAST_ACTIVE: AtomicBool = AtomicBool::new(false);
static CLIP_OS_SHUTDOWN_IN_PROGRESS: AtomicBool = AtomicBool::new(false);
static CLIP_LAST_CAPS_REVISION: AtomicU64 = AtomicU64::new(0);

#[inline]
pub(crate) const fn should_notify_capabilities_refresh(prev_rev: u64, next_rev: u64) -> bool {
    next_rev != 0 && prev_rev != next_rev
}

#[inline]
pub fn sync_last_caps_revision(rev: u64) {
    if rev != 0 {
        CLIP_LAST_CAPS_REVISION.store(rev, Ordering::Release);
    }
}

pub fn is_os_shutdown_in_progress() -> bool {
    CLIP_OS_SHUTDOWN_IN_PROGRESS.load(Ordering::Acquire)
}

#[cfg(test)]
pub(crate) fn set_os_shutdown_in_progress_for_test(active: bool) {
    CLIP_OS_SHUTDOWN_IN_PROGRESS.store(active, Ordering::Release);
}

pub fn set_undo_toast_active(active: bool) {
    UNDO_TOAST_ACTIVE.store(active, Ordering::Release);
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CreateWindowHints {
    pub active: bool,
    pub skip_taskbar: bool,
    /// 可选目标初始物理矩形 (x, y, width, height)：用于冷启或闲置重建时在首个 HWND 出生瞬间精准落位，
    /// 彻底消除默认居中闪跳与 winit ShownFirstTime 尺寸被抹回 preferred-width/height 的缺陷。
    pub initial_rect: Option<(i32, i32, u32, u32)>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LocalWin32Event {
    FocusChanged(bool),
    ImeChanged(bool),
    MaximizedChanged(bool),
    DpiChanged(u32),
    /// 模态循环（DoDragDrop / SC_MOVE / SC_SIZE）吞掉 WM_LBUTTONUP 后的原子指针捕获复位通知
    PointerGrabCancel,
    /// Win32 硬件 VK 级窗内快捷键（绕过中文 IME 字符变换与 WM_SYSKEYDOWN 差异，0 双重触发）
    KeyCommand {
        key: &'static str,
        digit: i32,
        alt: bool,
        ctrl: bool,
        shift: bool,
    },
    /// Win32 事后分组切换兜底（仅当 Slint 无焦点/未同步处理时投递，经序列号防双触 + 焦点策略二次核验）
    GroupNavFallback {
        step: i32,
        is_bare_arrow: bool,
    },
    /// Win32 事后回车粘贴兜底（仅当窗口获焦态 Slint 未消费 VK_RETURN 且非编辑/弹窗态时投递，支持 Shift+Enter 纯文本粘贴）
    EnterFallback {
        shift: bool,
    },
    /// 系统辅助功能或外观设置变更（WM_SETTINGCHANGE / WM_THEMECHANGED / WM_SYSCOLORCHANGE / WM_DWMCOMPOSITIONCHANGED），
    /// 通知 Slint 热同步高对比度、降动画与系统文本缩放。
    SystemCapabilitiesChanged,
}

#[derive(Default)]
struct SubclassVisualState {
    subclassed_hwnds: HashSet<isize>,
    grab_cursors_by_size: HashMap<u32, (isize, isize)>,
    cached_sizeall_cursor: isize,
}

impl SubclassVisualState {
    fn destroy_cursors(&mut self) {
        for (_, (grab, grabbing)) in self.grab_cursors_by_size.drain() {
            unsafe {
                if grab != 0 {
                    let _ = DestroyIcon(HICON(grab as *mut c_void));
                }
                if grabbing != 0 {
                    let _ = DestroyIcon(HICON(grabbing as *mut c_void));
                }
            }
        }
    }
}

pub type HostWindowEventSink = Rc<dyn Fn(&str) + 'static>;
pub type NativeDragTriggerSink = Rc<dyn Fn(HWND, u64, bool) + 'static>;
pub type PinDragTriggerSink = Rc<dyn Fn(HWND, u64, u32, bool) + 'static>;
pub type CloseRequestSink = Rc<dyn Fn() + 'static>;
pub type EndSessionSink = Rc<dyn Fn(bool) + 'static>;
pub type EscapeFallbackSink = Rc<dyn Fn() + 'static>;
pub type LocalStateSink = Rc<dyn Fn(LocalWin32Event) + 'static>;

thread_local! {
    static PENDING_CREATE_HINTS: std::cell::Cell<Option<CreateWindowHints>> =
        const { std::cell::Cell::new(None) };
    static SUBCLASS_STATE: RefCell<SubclassVisualState> =
        RefCell::new(SubclassVisualState::default());
    static HOST_EVENT_SINK: RefCell<Option<HostWindowEventSink>> =
        RefCell::new(None);
    static NATIVE_DRAG_TRIGGER_SINK: RefCell<Option<NativeDragTriggerSink>> =
        RefCell::new(None);
    static PIN_DRAG_TRIGGER_SINK: RefCell<Option<PinDragTriggerSink>> =
        RefCell::new(None);
    static CLOSE_REQUEST_SINK: RefCell<Option<CloseRequestSink>> =
        RefCell::new(None);
    static END_SESSION_SINK: RefCell<Option<EndSessionSink>> =
        RefCell::new(None);
    static ESCAPE_FALLBACK_SINK: RefCell<Option<EscapeFallbackSink>> =
        RefCell::new(None);
    static LOCAL_STATE_SINK: RefCell<Option<LocalStateSink>> =
        RefCell::new(None);
}

pub struct WindowCreateHintsGuard {
    prev: Option<CreateWindowHints>,
}

impl WindowCreateHintsGuard {
    pub fn enter(no_activate: bool, initial_rect: Option<(i32, i32, u32, u32)>) -> Self {
        let hints = CreateWindowHints {
            active: !no_activate,
            skip_taskbar: true,
            initial_rect,
        };
        let prev = PENDING_CREATE_HINTS.with(|c| c.replace(Some(hints)));
        Self { prev }
    }
}

impl Drop for WindowCreateHintsGuard {
    fn drop(&mut self) {
        PENDING_CREATE_HINTS.with(|c| c.set(self.prev));
    }
}

pub fn current_create_hints() -> Option<CreateWindowHints> {
    PENDING_CREATE_HINTS.with(|c| c.get())
}

pub fn set_host_event_sink(sink: Option<HostWindowEventSink>) {
    HOST_EVENT_SINK.with(|cell| {
        *cell.borrow_mut() = sink;
    });
}

pub fn set_native_drag_trigger_sink(sink: Option<NativeDragTriggerSink>) {
    NATIVE_DRAG_TRIGGER_SINK.with(|cell| {
        *cell.borrow_mut() = sink;
    });
}

pub fn set_pin_drag_trigger_sink(sink: Option<PinDragTriggerSink>) {
    PIN_DRAG_TRIGGER_SINK.with(|cell| {
        *cell.borrow_mut() = sink;
    });
}

pub fn set_close_request_sink(sink: Option<CloseRequestSink>) {
    CLOSE_REQUEST_SINK.with(|cell| {
        *cell.borrow_mut() = sink;
    });
}

pub fn set_end_session_sink(sink: Option<EndSessionSink>) {
    END_SESSION_SINK.with(|cell| {
        *cell.borrow_mut() = sink;
    });
}

pub fn set_escape_fallback_sink(sink: Option<EscapeFallbackSink>) {
    ESCAPE_FALLBACK_SINK.with(|cell| {
        *cell.borrow_mut() = sink;
    });
}

pub fn mark_escape_handled_by_slint() {
    ESCAPE_HANDLED_BY_SLINT.store(true, Ordering::Release);
}

pub fn mark_enter_handled_by_slint() {
    ENTER_HANDLED_BY_SLINT.store(true, Ordering::Release);
}

pub fn mark_group_nav_handled_by_slint() {
    let cur = GROUP_NAV_SEQ.load(Ordering::Acquire);
    GROUP_NAV_HANDLED_SEQ.fetch_max(cur, Ordering::AcqRel);
}

pub(crate) fn build_winit_raw_input_remove_devices() -> [RAWINPUTDEVICE; 2] {
    [
        RAWINPUTDEVICE {
            usUsagePage: HID_USAGE_PAGE_GENERIC,
            usUsage: HID_USAGE_GENERIC_MOUSE,
            dwFlags: RIDEV_REMOVE,
            hwndTarget: HWND(std::ptr::null_mut()),
        },
        RAWINPUTDEVICE {
            usUsagePage: HID_USAGE_PAGE_GENERIC,
            usUsage: HID_USAGE_GENERIC_KEYBOARD,
            dwFlags: RIDEV_REMOVE,
            hwndTarget: HWND(std::ptr::null_mut()),
        },
    ]
}

/// 彻底移除 winit 0.30 在 EventLoop::new 时自动注册的同进程鼠标/键盘 Raw Input 监听，
/// 杜绝其在 Win10/Win11 上干扰同进程宿主 Tools3000.exe 的全局 WH_KEYBOARD_LL 钩子管线。
pub fn unregister_winit_raw_input_devices() -> bool {
    let devices = build_winit_raw_input_remove_devices();
    unsafe {
        RegisterRawInputDevices(&devices, std::mem::size_of::<RAWINPUTDEVICE>() as u32).is_ok()
    }
}

pub fn set_local_state_sink(sink: Option<LocalStateSink>) {
    LOCAL_STATE_SINK.with(|cell| {
        *cell.borrow_mut() = sink;
    });
}

fn emit_host_event(json: &str) {
    let cb = HOST_EVENT_SINK.with(|cell| cell.borrow().clone());
    if let Some(sink) = cb {
        sink(json);
    }
}

fn emit_local_state(ev: LocalWin32Event) {
    let cb = LOCAL_STATE_SINK.with(|cell| cell.borrow().clone());
    if let Some(sink) = cb {
        sink(ev);
    }
}

pub fn cleanup_thread_local_resources() {
    SUBCLASS_STATE.with(|s| {
        if let Ok(mut st) = s.try_borrow_mut() {
            st.destroy_cursors();
            st.subclassed_hwnds.clear();
        }
    });
    set_host_event_sink(None);
    set_native_drag_trigger_sink(None);
    set_pin_drag_trigger_sink(None);
    set_close_request_sink(None);
    set_end_session_sink(None);
    set_escape_fallback_sink(None);
    set_local_state_sink(None);
    CLIP_IN_SIZE_MOVE.store(false, Ordering::Release);
    CLIP_PENDING_MOVE_DRAG.store(false, Ordering::Release);
    CLIP_DRAGGING_WINDOW.store(false, Ordering::Release);
    CLIP_WINIT_LBUTTON_DOWN.store(false, Ordering::Release);
    CLIP_WINIT_MBUTTON_DOWN.store(false, Ordering::Release);
    CLIP_RESETTING_POINTER_GRAB.store(false, Ordering::Release);
    CLIP_HOVERING_GRAB_ZONE.store(false, Ordering::Release);
    CURSOR_SYNC_POSTED.store(false, Ordering::Release);
    POINTER_RESET_POSTED.store(false, Ordering::Release);
    POINTER_RESET_REHOVER.store(false, Ordering::Release);
    CLIP_IME_COMPOSING.store(false, Ordering::Release);
    PENDING_NATIVE_DRAG_ITEM_ID.store(0, Ordering::Release);
    PENDING_PIN_DRAG_ITEM_ID.store(0, Ordering::Release);
    PENDING_PIN_DRAG_TRIGGER.store(0, Ordering::Release);
    ESCAPE_HANDLED_BY_SLINT.store(false, Ordering::Release);
    ESCAPE_FALLBACK_POSTED.store(false, Ordering::Release);
    ENTER_HANDLED_BY_SLINT.store(false, Ordering::Release);
    ENTER_FALLBACK_POSTED.store(false, Ordering::Release);
    ENTER_FALLBACK_SHIFT.store(false, Ordering::Release);
    CLIP_SUPPRESS_DEACTIVATE_NOTIFY.store(false, Ordering::Release);
    UNDO_TOAST_ACTIVE.store(false, Ordering::Release);
    CLIP_LAST_CAPS_REVISION.store(0, Ordering::Release);
    mark_group_nav_handled_by_slint();
}

/// RAII 守卫：在主动本地隐藏（粘贴归焦 / Esc / 关闭按钮 / 宿主 hide）期间抑制 WM_ACTIVATE(WA_INACTIVE)
/// 向 C++ 宿主发送多余的 windowDeactivated，彻底消除其抢在 pasteItem 之前触发提前 hide() 与
/// 覆写 m_previousForegroundHwnd / 清空 m_focusActivated 的竞态，同时保留本地焦点/IME/拖拽复位。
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
pub fn is_primary_mouse_button_down() -> bool {
    unsafe {
        let primary_vk = if GetSystemMetrics(SM_SWAPBUTTON) != 0 {
            VK_RBUTTON.0 as i32
        } else {
            VK_LBUTTON.0 as i32
        };
        (GetAsyncKeyState(primary_vk) as u16 & 0x8000) != 0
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
pub(crate) fn make_client_lparam(x: i32, y: i32) -> LPARAM {
    let lx = (x as i16) as u16 as isize;
    let ly = (y as i16) as u16 as isize;
    LPARAM((ly << 16) | lx)
}

#[inline]
pub(crate) fn should_auto_heal_pointer_grab_on_mousemove(
    wparam_has_mk_lbutton: bool,
    primary_down: bool,
    tracked_lbutton_down: bool,
    in_size_move: bool,
) -> bool {
    !in_size_move && !wparam_has_mk_lbutton && !primary_down && tracked_lbutton_down
}

#[inline]
pub(crate) fn should_force_closed_grab_cursor(
    dragging_window: bool,
    in_size_move: bool,
    primary_down: bool,
) -> bool {
    dragging_window && in_size_move && primary_down
}

/// 判定 Win32 WM_ACTIVATE 是否应向 Slint 本地状态与 C++ 宿主上报「窗口已交互激活」(#117)：
/// 当处于无焦点悬浮态 (CLIP_NO_ACTIVATE_MODE == true) 时，winit::show() 期间可能短暂剥离
/// WS_EX_NOACTIVATE 触发瞬态 WM_ACTIVATE(WA_ACTIVE)；此时绝不可上报 windowActivated 或 FocusChanged(true)，
/// 否则会破坏宿主的无焦点导航与窗外点击隐藏守护！
#[inline]
pub(crate) fn should_emit_window_activated(active: bool, no_activate_mode: bool) -> bool {
    active && !no_activate_mode
}

/// 判定 Win32 WM_ACTIVATE(WA_INACTIVE) 是否应向 C++ 宿主上报 windowDeactivated：
/// 主动本地隐藏（如获焦态按 Enter 粘贴）期间由 ScopedLocalHideGuard 置位抑制，
/// 避免伪 windowDeactivated 抢跑在 pasteItem 之前把宿主状态清零。
#[inline]
pub(crate) fn should_emit_window_deactivated(active: bool, suppress_local_hide: bool) -> bool {
    !active && !suppress_local_hide
}

/// 立即同步无焦点原子状态标记（供 FFI 跨线程入口提前消解 setNoActivate 与 SetForegroundWindow 之间的竞态）
#[inline]
pub fn set_no_activate_flag(no_activate: bool) {
    CLIP_NO_ACTIVATE_MODE.store(no_activate, Ordering::Release);
}

#[inline]
pub fn is_no_activate_mode() -> bool {
    CLIP_NO_ACTIVATE_MODE.load(Ordering::Acquire)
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

/// 纯函数：将 Win32 硬件 VK 码 + 修饰键状态解析为与输入法/键盘布局无关的窗内快捷命令。
/// 支持主键盘 1-9 与小键盘 Num1-Num9 的 Alt / Alt+Shift 速贴，以及 Ctrl+F / Ctrl+P。
#[inline]
pub(crate) fn resolve_win32_shortcut_command(
    vk: u16,
    ctrl: bool,
    alt: bool,
    shift: bool,
    win_down: bool,
) -> Option<(&'static str, i32)> {
    if win_down {
        return None;
    }
    if alt && !ctrl {
        if (0x31..=0x39).contains(&vk) {
            return Some(("AltDigit", (vk - 0x30) as i32));
        }
        if (0x61..=0x69).contains(&vk) {
            return Some(("AltDigit", (vk - 0x60) as i32));
        }
        if !shift {
            match vk {
                // VK_UP=0x26, VK_DOWN=0x28, VK_HOME=0x24：多条置顶极速调序（直接吃掉 WM_SYSKEYDOWN 零蜂鸣）
                0x26 => return Some(("PinMoveUp", 0)),
                0x28 => return Some(("PinMoveDown", 0)),
                0x24 => return Some(("PinMoveTop", 0)),
                _ => {}
            }
        }
    }
    if !ctrl && !alt && !shift && vk == 0x71 {
        // VK_F2 = 0x71：任何获焦态/中文 IME 态下按下 F2 零延迟直达编辑备注
        return Some(("EditNote", 0));
    }
    if ctrl && !alt && !shift {
        match vk {
            0x46 => return Some(("FocusSearch", 0)),
            0x50 => return Some(("TogglePin", 0)),
            _ => {}
        }
    }
    None
}

/// 纯函数：解析 Win32 硬件 VK 码的分组切换候选意图，返回 `(step, is_bare_arrow)`：
/// - `step`: `-1` 上一分组 / `+1` 下一分组；
/// - `is_bare_arrow`: `true` 表示裸 `VK_LEFT`/`VK_RIGHT`（须在搜索框失焦或为空时生效）；
///   `false` 表示 `Ctrl+Left/Right`、`Alt+Left/Right`、`Ctrl+Tab` / `Ctrl+Shift+Tab`
///   （搜索框含关键词时也可无缝切换，并天然对接 Tools3000 鼠标摇杆导航/多标签手势）。
#[inline]
pub(crate) fn resolve_win32_group_nav_command(
    vk: u16,
    ctrl: bool,
    alt: bool,
    shift: bool,
    win_down: bool,
) -> Option<(i32, bool)> {
    if win_down {
        return None;
    }
    // VK_LEFT = 0x25, VK_RIGHT = 0x27, VK_TAB = 0x09
    match vk {
        0x25 => {
            if shift || (ctrl && alt) {
                return None;
            }
            Some((-1, !ctrl && !alt))
        }
        0x27 => {
            if shift || (ctrl && alt) {
                return None;
            }
            Some((1, !ctrl && !alt))
        }
        0x09 => {
            if ctrl && !alt {
                Some((if shift { -1 } else { 1 }, false))
            } else {
                None
            }
        }
        _ => None,
    }
}

#[inline]
pub(crate) const fn pack_group_nav_wparam(step: i32, is_bare_arrow: bool) -> usize {
    let dir_bit: usize = if step < 0 { 0 } else { 1 };
    let bare_bit: usize = if is_bare_arrow { 2 } else { 0 };
    dir_bit | bare_bit
}

#[inline]
pub(crate) const fn unpack_group_nav_wparam(raw: usize) -> (i32, bool) {
    let step = if (raw & 1) == 0 { -1 } else { 1 };
    let is_bare_arrow = (raw & 2) != 0;
    (step, is_bare_arrow)
}

/// 纯函数：解析 Win32 硬件 VK_RETURN 是否属于回车粘贴兜底候选键（仅裸 Enter 与 Shift+Enter，屏蔽 Ctrl/Alt/Win 组合）。
/// 返回 `Some(shift)` 表示允许兜底及其 Shift 纯文本修饰态。
#[inline]
pub(crate) fn resolve_win32_enter_fallback_key(
    vk: u16,
    ctrl: bool,
    alt: bool,
    shift: bool,
    win_down: bool,
) -> Option<bool> {
    if vk == VK_RETURN.0 && !ctrl && !alt && !win_down {
        Some(shift)
    } else {
        None
    }
}

/// 纯函数：判定 Win32 事后回车兜底 (WM_CLIP_ENTER_FALLBACK) 是否应执行粘贴（SSOT，杜绝双重粘贴与编辑/弹窗态误贴）：
/// - 窗口必须可见、非真实 IME 组字态、且 Slint 未同步消费本次按键；
/// - 详情正文编辑、新建分组、重命名分组、分组选择弹窗或右键菜单打开时严格屏蔽。
#[inline]
pub(crate) fn should_dispatch_enter_fallback(
    window_visible: bool,
    ime_composing: bool,
    handled_by_slint: bool,
    detail_is_editing: bool,
    creating_group: bool,
    renaming_group: bool,
    group_picker_open: bool,
    ctx_menu_open: bool,
) -> bool {
    window_visible
        && !ime_composing
        && !handled_by_slint
        && !detail_is_editing
        && !creating_group
        && !renaming_group
        && !group_picker_open
        && !ctx_menu_open
}

#[inline]
fn schedule_cursor_sync(hwnd: HWND) {
    if hwnd.0.is_null() {
        return;
    }
    if !CURSOR_SYNC_POSTED.swap(true, Ordering::AcqRel) {
        unsafe {
            if IsWindow(hwnd).as_bool() {
                let _ = PostMessageW(hwnd, WM_CLIP_SYNC_CURSOR, WPARAM(0), LPARAM(0));
            } else {
                CURSOR_SYNC_POSTED.store(false, Ordering::Release);
            }
        }
    }
}

#[inline]
fn apply_vector_grab_cursor_if_sizeall(hwnd: HWND, closed: bool) -> bool {
    unsafe {
        if is_sizeall_cursor(GetCursor()) {
            let custom = resolve_grab_cursor(hwnd, closed);
            if custom != 0 {
                SetCursor(HCURSOR(custom as *mut c_void));
                return true;
            }
        }
    }
    false
}

/// 由 Slint WindowDragStrip 在 about_to_wait 刷新悬停/按下态后回调，
/// 通过单次合并的 WM_CLIP_SYNC_CURSOR 在下一微秒把 winit 的 IDC_SIZEALL 替换为高保真矢量抓手，
/// 彻底消灭缓冲鼠标移动引发的抓手滞后与十字箭头闪烁。
pub fn notify_grab_hover_state(hwnd: HWND, hovering: bool, pressed: bool) {
    CLIP_HOVERING_GRAB_ZONE.store(hovering, Ordering::Release);
    if hwnd.0.is_null() || !unsafe { IsWindow(hwnd).as_bool() } {
        return;
    }
    if hovering {
        let closed = pressed || is_primary_mouse_button_down();
        let _ = apply_vector_grab_cursor_if_sizeall(hwnd, closed);
        schedule_cursor_sync(hwnd);
    }
}

/// 异步投递顶层指针捕获复位消息（100% 脱离 Slint 回调与 winit EventLoopRunner 借用栈，杜绝 RefCell 重入崩溃！）
pub fn schedule_pointer_grab_reset(hwnd: HWND, rehover_client: bool) {
    CLIP_PENDING_MOVE_DRAG.store(false, Ordering::Release);
    CLIP_DRAGGING_WINDOW.store(false, Ordering::Release);
    CLIP_HOVERING_GRAB_ZONE.store(false, Ordering::Release);
    if rehover_client {
        POINTER_RESET_REHOVER.store(true, Ordering::Release);
    }
    if hwnd.0.is_null() {
        return;
    }
    if !POINTER_RESET_POSTED.swap(true, Ordering::AcqRel) {
        unsafe {
            if IsWindow(hwnd).as_bool() {
                let _ = PostMessageW(hwnd, WM_CLIP_RESET_POINTER_GRAB, WPARAM(0), LPARAM(0));
            } else {
                POINTER_RESET_POSTED.store(false, Ordering::Release);
            }
        }
    }
}

/// 仅限在操作系统顶层 DispatchMessageW 入口（脱离任何 Slint/winit 活跃借用栈）执行的三步原子指针捕获复位：
/// 根治 winit 0.30 + i-slint-backend-winit 1.19 在 Win32 模态循环 DoDragDrop / SC_MOVE / SC_SIZE
/// 吞掉 WM_LBUTTONUP 后导致的 TouchArea.grabbed 与 WinitWindowAdapter.pressed 永久泄漏。
fn execute_pointer_grab_reset_at_top_level(hwnd: HWND, rehover_client: bool) {
    if CLIP_RESETTING_POINTER_GRAB.swap(true, Ordering::AcqRel) {
        return;
    }
    struct ResetGuard;
    impl Drop for ResetGuard {
        fn drop(&mut self) {
            CLIP_RESETTING_POINTER_GRAB.store(false, Ordering::Release);
        }
    }
    let _guard = ResetGuard;

    CLIP_PENDING_MOVE_DRAG.store(false, Ordering::Release);
    CLIP_DRAGGING_WINDOW.store(false, Ordering::Release);
    CLIP_HOVERING_GRAB_ZONE.store(false, Ordering::Release);

    // Step 1: 通知 Slint 派发 WindowEvent::PointerExited -> 走 MouseEvent::Exit：
    // 清空 TouchArea.pressed/grabbed/has_hover 并置回默认光标（绝对不误触 clicked / double-clicked）
    emit_local_state(LocalWin32Event::PointerGrabCancel);

    if hwnd.0.is_null() || !unsafe { IsWindow(hwnd).as_bool() } {
        CLIP_WINIT_LBUTTON_DOWN.store(false, Ordering::Release);
        CLIP_WINIT_MBUTTON_DOWN.store(false, Ordering::Release);
        return;
    }
    let is_subclassed = SUBCLASS_STATE.with(|s| s.borrow().subclassed_hwnds.contains(&(hwnd.0 as isize)));
    if !is_subclassed {
        CLIP_WINIT_LBUTTON_DOWN.store(false, Ordering::Release);
        CLIP_WINIT_MBUTTON_DOWN.store(false, Ordering::Release);
        return;
    }

    // Step 2: 若 winit 侧存在未配对的 WM_LBUTTONDOWN / WM_MBUTTONDOWN，补发一次界外 (-10000, -10000) 抬起，
    // 同步归零 winit.capture_count 并将 WinitWindowAdapter.pressed 置 false（恢复 CursorLeft 监听）。
    if CLIP_WINIT_LBUTTON_DOWN.swap(false, Ordering::AcqRel) {
        unsafe {
            let _ = DefSubclassProc(hwnd, WM_LBUTTONUP, WPARAM(0), make_client_lparam(-10000, -10000));
        }
    }
    if CLIP_WINIT_MBUTTON_DOWN.swap(false, Ordering::AcqRel) {
        unsafe {
            let _ = DefSubclassProc(hwnd, WM_MBUTTONUP, WPARAM(0), make_client_lparam(-10000, -10000));
        }
    }

    // Step 3: 若鼠标仍位于可见窗口客户区内，立即补发真实坐标的 WM_MOUSEMOVE，
    // 让 Slint 瞬间重算当前真实悬停控件与精确光标（彻底清除残留 ↔ / 抓手）。
    if rehover_client && is_window_visible(hwnd) && !CLIP_IN_SIZE_MOVE.load(Ordering::Acquire) {
        unsafe {
            let mut pt = POINT::default();
            let mut rc = RECT::default();
            if GetCursorPos(&mut pt).is_ok()
                && ScreenToClient(hwnd, &mut pt).as_bool()
                && GetClientRect(hwnd, &mut rc).is_ok()
                && pt.x >= rc.left
                && pt.x < rc.right
                && pt.y >= rc.top
                && pt.y < rc.bottom
            {
                let _ = DefSubclassProc(hwnd, WM_MOUSEMOVE, WPARAM(0), make_client_lparam(pt.x, pt.y));
                schedule_cursor_sync(hwnd);
            }
        }
    }
}

pub fn extract_win32_hwnd(win: &slint::Window) -> Option<HWND> {
    let wh = win.window_handle();
    let raw = wh.window_handle().ok()?.as_raw();
    match raw {
        RawWindowHandle::Win32(h) => Some(HWND(h.hwnd.get() as *mut c_void)),
        _ => None,
    }
}

pub fn set_active_hwnd(hwnd: isize) {
    CLIP_ACTIVE_HWND.store(hwnd, Ordering::Release);
}

pub fn active_hwnd() -> isize {
    CLIP_ACTIVE_HWND.load(Ordering::Acquire)
}

pub fn is_window_visible(hwnd: HWND) -> bool {
    if hwnd.0.is_null() {
        return false;
    }
    unsafe { IsWindow(hwnd).as_bool() && IsWindowVisible(hwnd).as_bool() }
}

pub fn is_hwnd_foreground(hwnd: HWND) -> bool {
    if hwnd.0.is_null() {
        return false;
    }
    unsafe { IsWindow(hwnd).as_bool() && GetForegroundWindow() == hwnd }
}

/// 若本窗当前持有 Win32 系统前台焦点，立即调用 AllowSetForegroundWindow(ASFW_ANY) 解除前景锁，
/// 保障紧随其后的目标窗口恢复（含跨进程 Chrome/Edge）不被 Windows 拒绝切焦。
pub fn allow_foreground_handoff_if_active(hwnd: HWND) -> bool {
    let was_fg = is_hwnd_foreground(hwnd);
    if was_fg {
        unsafe {
            let _ = AllowSetForegroundWindow(ASFW_ANY);
        }
    }
    was_fg
}

/// 0.1ms 极速隐藏并释放 Win32 前台权（专供粘贴快路径在 emit_host_action 之前调用）：
/// 不触发 winit 内部的 SetWindowPos(SWP_FRAMECHANGED) / 样式重构，将窗体瞬间撤下并归还前台给目标窗，
/// 返回调用前本窗是否真实处于前台获焦态。
pub fn hide_hwnd_fast_release_foreground(hwnd: HWND) -> bool {
    if hwnd.0.is_null() || !unsafe { IsWindow(hwnd).as_bool() } {
        return false;
    }
    let was_fg = allow_foreground_handoff_if_active(hwnd);
    unsafe {
        let _ = ShowWindow(hwnd, SW_HIDE);
    }
    was_fg
}

pub fn is_ime_composing() -> bool {
    CLIP_IME_COMPOSING.load(Ordering::Acquire)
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
                get_context: std::mem::transmute(p_get),
                get_comp_str_w: std::mem::transmute(p_str),
                release_context: std::mem::transmute(p_rel),
            })
        })
        .as_ref()
}

/// 实时核验并自愈 IME 组字态（根治第三方中文输入法切窗漏发 WM_IME_ENDCOMPOSITION 导致
/// CLIP_IME_COMPOSING 永久卡死 true、进而全面屏蔽 Enter / Escape 的顽疾）：
/// 仅在原子标记为 true 时通过 ImmGetCompositionStringW(GCS_COMPSTR) 实查底层真实组字串；
/// 若真实无活跃组字串（<= 0 或无 IMC），自动复位标记并同步通知 Slint 刷新 ime-composing。
pub fn reconcile_ime_composing_state(hwnd: HWND) -> bool {
    if !CLIP_IME_COMPOSING.load(Ordering::Acquire) {
        return false;
    }
    if hwnd.0.is_null() || !unsafe { IsWindow(hwnd).as_bool() } {
        if CLIP_IME_COMPOSING.swap(false, Ordering::AcqRel) {
            emit_local_state(LocalWin32Event::ImeChanged(false));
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
        emit_local_state(LocalWin32Event::ImeChanged(false));
    }
    genuinely_composing
}

pub fn is_in_size_move() -> bool {
    CLIP_IN_SIZE_MOVE.load(Ordering::Acquire)
}

/// 异步投递至当前 Slint 窗口线程顶层消息循环执行 OLE DoDragDrop：
/// 1) 避开 Slint TouchArea 回调栈内重入 RefCell；
/// 2) 100% 保证 DoDragDrop 运行在拥有 HWND 且收到 WM_LBUTTONDOWN 的同一线程。
pub fn request_begin_native_drag(hwnd: HWND, item_id: u64) -> bool {
    if hwnd.0.is_null() || item_id == 0 || !unsafe { IsWindow(hwnd).as_bool() } {
        return false;
    }
    PENDING_NATIVE_DRAG_ITEM_ID.store(item_id, Ordering::Release);
    unsafe { PostMessageW(hwnd, WM_CLIP_BEGIN_NATIVE_DRAG, WPARAM(0), LPARAM(0)).is_ok() }
}

/// 异步投递至当前 Slint 窗口线程顶层消息循环执行原生拖出贴图追踪：
/// 脱离 Slint TouchArea 回调栈避免 RefCell 重入，且与 HWND 保持同线程零阻塞主线程。
pub fn request_begin_pin_drag(hwnd: HWND, item_id: u64, trigger_kind: u32) -> bool {
    if hwnd.0.is_null() || item_id == 0 || trigger_kind == 0 || !unsafe { IsWindow(hwnd).as_bool() }
    {
        return false;
    }
    PENDING_PIN_DRAG_TRIGGER.store(trigger_kind, Ordering::Release);
    PENDING_PIN_DRAG_ITEM_ID.store(item_id, Ordering::Release);
    unsafe { PostMessageW(hwnd, WM_CLIP_BEGIN_PIN_DRAG, WPARAM(0), LPARAM(0)).is_ok() }
}

/// 0ms 本地强制隐藏，确保 X 按钮 / Esc / WM_CLOSE 永不被后端或模态循环阻塞
pub fn force_hide_hwnd(hwnd: HWND, keep_topmost: bool) {
    CLIP_IN_SIZE_MOVE.store(false, Ordering::Release);
    CLIP_PENDING_MOVE_DRAG.store(false, Ordering::Release);
    CLIP_DRAGGING_WINDOW.store(false, Ordering::Release);
    CLIP_HOVERING_GRAB_ZONE.store(false, Ordering::Release);
    CURSOR_SYNC_POSTED.store(false, Ordering::Release);
    CLIP_IME_COMPOSING.store(false, Ordering::Release);
    PENDING_NATIVE_DRAG_ITEM_ID.store(0, Ordering::Release);
    PENDING_PIN_DRAG_ITEM_ID.store(0, Ordering::Release);
    PENDING_PIN_DRAG_TRIGGER.store(0, Ordering::Release);
    ESCAPE_HANDLED_BY_SLINT.store(false, Ordering::Release);
    ESCAPE_FALLBACK_POSTED.store(false, Ordering::Release);
    ENTER_HANDLED_BY_SLINT.store(false, Ordering::Release);
    ENTER_FALLBACK_POSTED.store(false, Ordering::Release);
    ENTER_FALLBACK_SHIFT.store(false, Ordering::Release);
    mark_group_nav_handled_by_slint();
    // 异步排队顶层复位，绝不在 Slint 回调（如点击 X 按钮 / 点击粘贴）栈内重入 dispatch_event！
    schedule_pointer_grab_reset(hwnd, false);
    if hwnd.0.is_null() || !unsafe { IsWindow(hwnd).as_bool() } {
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

/// 异步投递 SC_MOVE (0xF012)：对齐 begin_window_drag_resize，先摘除 WS_EX_NOACTIVATE 并激活窗口，
/// 彻底根治无焦点态下 Win32 SC_MOVE 拖移循环静默失败导致剪贴板弹窗无法拖动移动的问题！
pub fn begin_window_drag_move(hwnd: HWND) {
    if hwnd.0.is_null() || !unsafe { IsWindow(hwnd).as_bool() } {
        return;
    }
    if !is_primary_mouse_button_down() {
        schedule_pointer_grab_reset(hwnd, true);
        return;
    }
    // 仅武装待入态，严格待 WM_ENTERSIZEMOVE 真实进入系统拖移循环后才置 CLIP_DRAGGING_WINDOW=true，
    // 彻底杜绝用户极速松手未触发 WM_EXITSIZEMOVE 时闭合抓手永久泄漏！
    CLIP_PENDING_MOVE_DRAG.store(true, Ordering::Release);
    set_no_activate_mode(hwnd, false);
    emit_host_event(r#"{"action":"requestFocus"}"#);
    unsafe {
        let _ = SetForegroundWindow(hwnd);
        let _ = ReleaseCapture();
        let closed = resolve_grab_cursor(hwnd, true);
        if closed != 0 {
            SetCursor(HCURSOR(closed as *mut c_void));
        }
        let mut pt = POINT::default();
        let lp = if GetCursorPos(&mut pt).is_ok() {
            make_client_lparam(pt.x, pt.y)
        } else {
            LPARAM(0)
        };
        let _ = PostMessageW(hwnd, WM_SYSCOMMAND, WPARAM(0xF012), lp);
    }
}

/// 异步投递 8 向 SC_SIZE (0xF001..0xF008)：对齐 ClipboardWindow.cpp，先获焦再释放捕获避免失效
pub fn begin_window_drag_resize(hwnd: HWND, dir_code: i32) {
    if hwnd.0.is_null() || !unsafe { IsWindow(hwnd).as_bool() } || is_window_maximized(hwnd) {
        return;
    }
    if !is_primary_mouse_button_down() {
        schedule_pointer_grab_reset(hwnd, true);
        return;
    }
    let sc_size: usize = match dir_code {
        1 => 0xF003, // North
        2 => 0xF006, // South
        3 => 0xF001, // West
        4 => 0xF002, // East
        5 => 0xF004, // NorthWest
        6 => 0xF005, // NorthEast
        7 => 0xF007, // SouthWest
        8 => 0xF008, // SouthEast
        _ => return,
    };
    CLIP_PENDING_MOVE_DRAG.store(false, Ordering::Release);
    CLIP_DRAGGING_WINDOW.store(false, Ordering::Release);
    set_no_activate_mode(hwnd, false);
    emit_host_event(r#"{"action":"requestFocus"}"#);
    unsafe {
        let _ = SetForegroundWindow(hwnd);
        let _ = ReleaseCapture();
        let mut pt = POINT::default();
        let lp = if GetCursorPos(&mut pt).is_ok() {
            make_client_lparam(pt.x, pt.y)
        } else {
            LPARAM(0)
        };
        let _ = PostMessageW(hwnd, WM_SYSCOMMAND, WPARAM(sc_size), lp);
    }
}

/// 两阶段跨混合 DPI 零漂移精准落位（对齐 ClipboardWindow.cpp:884-898）
pub fn apply_window_rect_two_stage(
    hwnd: HWND,
    left: i32,
    top: i32,
    right: i32,
    bottom: i32,
    topmost: bool,
) {
    if hwnd.0.is_null() || !unsafe { IsWindow(hwnd).as_bool() } {
        return;
    }
    let target_w = (right - left).max(300);
    let target_h = (bottom - top).max(240);
    let insert_after = if topmost { HWND_TOPMOST } else { HWND_NOTOPMOST };

    struct ProgrammaticBoundsGuard;
    impl Drop for ProgrammaticBoundsGuard {
        fn drop(&mut self) {
            CLIP_APPLYING_PROGRAMMATIC_BOUNDS.store(false, Ordering::Release);
        }
    }
    CLIP_APPLYING_PROGRAMMATIC_BOUNDS.store(true, Ordering::Release);
    let _guard = ProgrammaticBoundsGuard;

    unsafe {
        let _ = SetWindowPos(
            hwnd,
            insert_after,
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
                insert_after,
                left,
                top,
                target_w,
                target_h,
                SWP_NOACTIVATE,
            );
        }
    }
}

pub fn set_no_activate_mode(hwnd: HWND, no_activate: bool) {
    CLIP_NO_ACTIVATE_MODE.store(no_activate, Ordering::Release);
    if hwnd.0.is_null() || !unsafe { IsWindow(hwnd).as_bool() } {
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
                HWND(std::ptr::null_mut()),
                0,
                0,
                0,
                0,
                SWP_NOMOVE | SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE | SWP_FRAMECHANGED,
            );
        }
    }
}

pub fn activate_window_for_typing(hwnd: HWND) {
    set_no_activate_mode(hwnd, false);
    if !hwnd.0.is_null() && unsafe { IsWindow(hwnd).as_bool() } {
        unsafe {
            let _ = SetForegroundWindow(hwnd);
        }
    }
}

pub fn set_window_topmost(hwnd: HWND, topmost: bool) {
    if hwnd.0.is_null() || !unsafe { IsWindow(hwnd).as_bool() } {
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
            insert_after,
            0,
            0,
            0,
            0,
            SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE,
        );
    }
}

pub fn set_window_maximized(hwnd: HWND, maximized: bool) {
    if hwnd.0.is_null() || !unsafe { IsWindow(hwnd).as_bool() } {
        return;
    }
    // 严格防止未变化时调用 ShowWindow(SW_RESTORE) 误抢外部焦点（破坏桌面/资源管理器 F2 重命名！）
    if is_window_maximized(hwnd) == maximized {
        return;
    }
    CLIP_LAST_MAXIMIZED.store(maximized, Ordering::Release);
    unsafe {
        let _ = ShowWindow(hwnd, if maximized { SW_MAXIMIZE } else { SW_RESTORE });
    }
}

pub fn is_window_maximized(hwnd: HWND) -> bool {
    if hwnd.0.is_null() {
        return false;
    }
    unsafe { IsZoomed(hwnd).as_bool() }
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
            let ntdll = GetModuleHandleW(windows::core::w!("ntdll.dll")).ok();
            let Some(hmod) = ntdll else { return false };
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

/// 纯函数：与 ThemeTokens.bg-base 严格对齐的 Win32 COLORREF (BGR 顺序)，供 WM_ERASEBKGND 首帧零白闪兜底
#[inline]
pub fn theme_background_colorref(dark: bool) -> u32 {
    if dark {
        // #111216 -> BGR 0x00161211
        0x0016_1211
    } else {
        // #FAFAFA -> BGR 0x00FAFAFA
        0x00FA_FAFA
    }
}

/// 纯函数：支持高对比度模式的 Win32 COLORREF (BGR 顺序)，常规态严格复用 `theme_background_colorref`
#[inline]
pub fn theme_background_colorref_for_contrast(dark: bool, high_contrast: bool) -> u32 {
    if high_contrast {
        if dark {
            // #000000 -> BGR 0x00000000
            0x0000_0000
        } else {
            // #FFFFFF -> BGR 0x00FFFFFF
            0x00FF_FFFF
        }
    } else {
        theme_background_colorref(dark)
    }
}

/// 为 Win10 / Server / 非 DWM 硬件圆角环境实时按当前窗口矩形刷新圆角 RGN（消除拖拽缩放裁切残影）
unsafe fn apply_win10_round_region(hwnd: HWND, radius_dip: i32) {
    let mut rc = RECT::default();
    if GetWindowRect(hwnd, &mut rc).is_ok() {
        let w = (rc.right - rc.left).max(1);
        let h = (rc.bottom - rc.top).max(1);
        let dpi = GetDpiForWindow(hwnd).max(96);
        let r = ((radius_dip as f32 * dpi as f32 / 96.0).round() as i32).max(2);
        let rgn = CreateRoundRectRgn(0, 0, w + 1, h + 1, r * 2, r * 2);
        if !rgn.0.is_null() && SetWindowRgn(hwnd, rgn, false) == 0 {
            let _ = DeleteObject(rgn);
        }
    }
}

/// 强制整窗客户区失效并触发即时 WM_PAINT 刷新：
/// 彻底封死 softbuffer 0.4 隐藏态预渲染将 buffer.presented 置 true (age=1) 后的局部脏矩形残留，
/// 以及 SWP_FRAMECHANGED / 异步字体热切 / 深浅色切换后的局部缺画。
pub fn force_full_window_repaint(hwnd: HWND) {
    if hwnd.0.is_null() || !unsafe { IsWindow(hwnd).as_bool() } {
        return;
    }
    unsafe {
        let _ = InvalidateRect(hwnd, None, false);
        let _ = RedrawWindow(
            hwnd,
            None,
            None,
            RDW_INVALIDATE | RDW_UPDATENOW | RDW_FRAME | RDW_ALLCHILDREN,
        );
    }
}

/// 当前系统会话是否启用 Windows 11 原生硬件圆角（排除 Win10 / Server 2019 / Server 2022 / RDP 会话）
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

/// 纯函数：剥离 winit 默认为 no-frame 顶层窗保留的标题栏/经典边框位（WS_CAPTION | WS_DLGFRAME | WS_BORDER | WS_SYSMENU），
/// 同时完整保留 WS_THICKFRAME / WS_MAXIMIZEBOX / WS_MINIMIZEBOX，彻底消灭 Win10/Server 2019/RDP 顶部蓝色标题栏条且不损 8 向缩放与最大化！
#[inline]
pub(crate) const fn strip_frameless_caption_style(style: u32) -> u32 {
    style & !(WS_CAPTION.0 | WS_DLGFRAME.0 | WS_BORDER.0 | WS_SYSMENU.0)
}

/// 纯函数：剥离 winit 默认保留的经典 3D 边框扩展样式位（WS_EX_WINDOWEDGE | WS_EX_DLGMODALFRAME | WS_EX_CLIENTEDGE）
#[inline]
pub(crate) const fn strip_frameless_ex_style(ex_style: u32) -> u32 {
    ex_style & !(WS_EX_WINDOWEDGE.0 | WS_EX_DLGMODALFRAME.0 | WS_EX_CLIENTEDGE.0)
}

/// 剥离 winit 默认标题栏与 3D 边框样式（仅在样式变化时才触发 SWP_FRAMECHANGED，零冗余重绘）
pub fn sanitize_frameless_window_styles(hwnd: HWND) {
    if hwnd.0.is_null() || !unsafe { IsWindow(hwnd).as_bool() } {
        return;
    }
    unsafe {
        let cur_style = GetWindowLongPtrW(hwnd, GWL_STYLE) as u32;
        let clean_style = strip_frameless_caption_style(cur_style);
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
                HWND(std::ptr::null_mut()),
                0,
                0,
                0,
                0,
                SWP_NOMOVE | SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE | SWP_FRAMECHANGED,
            );
        }
    }
}

/// 跨系统圆角双保险（Win11 纯硬件 DWMWCP_ROUND，Win10/Server/RDP 自动降级 CreateRoundRectRgn；最大化 0 圆角）
pub fn apply_popup_chrome(hwnd: HWND, dark: bool, radius_dip: i32, maximized: bool) {
    CLIP_LAST_DARK.store(dark, Ordering::Release);
    CLIP_LAST_MAXIMIZED.store(maximized, Ordering::Release);
    if hwnd.0.is_null() || !unsafe { IsWindow(hwnd).as_bool() } {
        return;
    }
    // 必须先挂载子类并剥离 winit 默认保留的 WS_CAPTION/WS_BORDER/WS_SYSMENU，
    // 彻底封死 Win10/Server 2019/RDP 下 SetWindowRgn 诱发经典 GDI 蓝色标题栏条的路径
    ensure_window_subclass(hwnd);
    sanitize_frameless_window_styles(hwnd);
    unsafe {
        // 深浅色沉浸式 DWM 阴影与边框适配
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
            // Win11 硬件圆角或最大化态必须清除旧 RGN，杜绝旧式 Win7/Win98 窗框降级
            CLIP_USING_WIN10_RGN.store(false, Ordering::Release);
            let _ = SetWindowRgn(hwnd, HRGN(std::ptr::null_mut()), false);
        } else {
            CLIP_USING_WIN10_RGN.store(true, Ordering::Release);
            apply_win10_round_region(hwnd, radius_dip);
        }
    }
}

pub fn ensure_window_subclass(hwnd: HWND) {
    if hwnd.0.is_null() {
        return;
    }
    let raw = hwnd.0 as isize;
    let needs = SUBCLASS_STATE.with(|s| !s.borrow().subclassed_hwnds.contains(&raw));
    if !needs {
        return;
    }
    unsafe {
        if SetWindowSubclass(hwnd, Some(clip_subclass_proc), CLIP_SUBCLASS_ID, 0).as_bool() {
            SUBCLASS_STATE.with(|s| {
                s.borrow_mut().subclassed_hwnds.insert(raw);
            });
            CLIP_LAST_MAXIMIZED.store(IsZoomed(hwnd).as_bool(), Ordering::Release);
        }
    }
}

#[inline]
fn sd_capsule(px: f32, py: f32, ax: f32, ay: f32, bx: f32, by: f32, r: f32) -> f32 {
    let pax = px - ax;
    let pay = py - ay;
    let bax = bx - ax;
    let bay = by - ay;
    let denom = (bax * bax + bay * bay).max(1e-6);
    let h = ((pax * bax + pay * bay) / denom).clamp(0.0, 1.0);
    let dx = pax - bax * h;
    let dy = pay - bay * h;
    (dx * dx + dy * dy).sqrt() - r
}

#[inline]
fn sd_round_box(px: f32, py: f32, cx: f32, cy: f32, hx: f32, hy: f32, r: f32) -> f32 {
    let qx = (px - cx).abs() - hx + r;
    let qy = (py - cy).abs() - hy + r;
    let ox = qx.max(0.0);
    let oy = qy.max(0.0);
    (ox * ox + oy * oy).sqrt() + qx.max(qy).min(0.0) - r
}

fn create_vector_hand_cursor(size: u32, closed: bool) -> isize {
    let dim = size.clamp(24, 96) as i32;
    let bmi = BITMAPINFO {
        bmiHeader: BITMAPINFOHEADER {
            biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
            biWidth: dim,
            biHeight: -dim,
            biPlanes: 1,
            biBitCount: 32,
            biCompression: BI_RGB.0,
            ..Default::default()
        },
        ..Default::default()
    };
    let mut bits_ptr: *mut c_void = std::ptr::null_mut();
    let color_bmp: HBITMAP = unsafe {
        match CreateDIBSection(
            HDC(std::ptr::null_mut()),
            &bmi,
            DIB_RGB_COLORS,
            &mut bits_ptr,
            None,
            0,
        ) {
            Ok(b) if !b.0.is_null() && !bits_ptr.is_null() => b,
            _ => return 0,
        }
    };
    let pixels =
        unsafe { std::slice::from_raw_parts_mut(bits_ptr as *mut u8, (dim * dim * 4) as usize) };
    let scale = dim as f32 / 32.0;
    let outline_w = (1.35 * scale).max(1.1);
    let aa = 0.85_f32;

    for y in 0..dim {
        for x in 0..dim {
            let ux = (x as f32 + 0.5) / scale;
            let uy = (y as f32 + 0.5) / scale;
            let d_units = if !closed {
                let d_palm = sd_round_box(ux, uy, 16.5, 20.5, 5.8, 5.2, 3.2);
                let d_thumb = sd_capsule(ux, uy, 8.2, 16.8, 12.2, 21.8, 1.85);
                let d_f1 = sd_capsule(ux, uy, 11.6, 8.0, 12.2, 17.5, 1.65);
                let d_f2 = sd_capsule(ux, uy, 15.2, 6.2, 15.4, 17.0, 1.70);
                let d_f3 = sd_capsule(ux, uy, 18.8, 7.2, 18.6, 17.2, 1.65);
                let d_f4 = sd_capsule(ux, uy, 22.0, 10.2, 21.2, 18.4, 1.55);
                d_palm
                    .min(d_thumb)
                    .min(d_f1)
                    .min(d_f2)
                    .min(d_f3)
                    .min(d_f4)
            } else {
                let d_palm = sd_round_box(ux, uy, 16.2, 19.6, 6.0, 5.0, 3.4);
                let d_knuckle = sd_round_box(ux, uy, 16.6, 13.8, 5.8, 2.7, 2.1);
                let d_thumb = sd_capsule(ux, uy, 10.0, 16.2, 13.6, 19.2, 2.0);
                d_palm.min(d_knuckle).min(d_thumb)
            };
            let d_px = d_units * scale;
            let fill_a = ((0.5 - d_px) / aa).clamp(0.0, 1.0);
            let outer_a = ((outline_w + 0.5 - d_px) / aa).clamp(0.0, 1.0);
            let idx = ((y * dim + x) * 4) as usize;
            if outer_a > 0.001 {
                let gray = (fill_a * 252.0 + (1.0 - fill_a) * 28.0).clamp(0.0, 255.0);
                let alpha = (outer_a * 255.0).round().clamp(0.0, 255.0) as u8;
                let premul = ((gray * (alpha as f32 / 255.0)).round().clamp(0.0, 255.0)) as u8;
                pixels[idx] = premul;
                pixels[idx + 1] = premul;
                pixels[idx + 2] = premul;
                pixels[idx + 3] = alpha;
            }
        }
    }

    let mask_bmp = unsafe { CreateBitmap(dim, dim, 1, 1, None) };
    let icon_info = ICONINFO {
        fIcon: false.into(),
        xHotspot: (dim / 2) as u32,
        yHotspot: (dim / 2) as u32,
        hbmMask: mask_bmp,
        hbmColor: color_bmp,
    };
    let hicon = unsafe { CreateIconIndirect(&icon_info).ok() };
    unsafe {
        let _ = DeleteObject(color_bmp);
        if !mask_bmp.0.is_null() {
            let _ = DeleteObject(mask_bmp);
        }
    }
    hicon.map(|h| h.0 as isize).unwrap_or(0)
}

fn resolve_grab_cursor(hwnd: HWND, closed: bool) -> isize {
    let dpi = unsafe { GetDpiForWindow(hwnd).max(96) };
    let size = unsafe { GetSystemMetricsForDpi(SM_CXCURSOR, dpi).clamp(24, 96) as u32 };
    SUBCLASS_STATE.with(|s| {
        let mut st = s.borrow_mut();
        let entry = st.grab_cursors_by_size.entry(size).or_insert_with(|| {
            (
                create_vector_hand_cursor(size, false),
                create_vector_hand_cursor(size, true),
            )
        });
        if closed {
            entry.1
        } else {
            entry.0
        }
    })
}

fn is_sizeall_cursor(cur: HCURSOR) -> bool {
    if cur.0.is_null() {
        return false;
    }
    let sizeall = SUBCLASS_STATE.with(|s| {
        let mut st = s.borrow_mut();
        if st.cached_sizeall_cursor == 0 {
            st.cached_sizeall_cursor = unsafe {
                LoadCursorW(None, IDC_SIZEALL)
                    .map(|c| c.0 as isize)
                    .unwrap_or(0)
            };
        }
        st.cached_sizeall_cursor
    });
    sizeall != 0 && cur.0 as isize == sizeall
}

unsafe fn query_monitor_info(hwnd: HWND) -> Option<MONITORINFO> {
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

unsafe extern "system" fn clip_subclass_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
    uid: usize,
    ref_data: usize,
) -> LRESULT {
    // 关键安全铁律：绝不允许任何 Rust panic 跨越 Win32 extern "system" 边界触发进程 abort！
    match std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        clip_subclass_proc_inner(hwnd, msg, wparam, lparam, uid, ref_data)
    })) {
        Ok(res) => res,
        Err(_) => DefSubclassProc(hwnd, msg, wparam, lparam),
    }
}

unsafe fn clip_subclass_proc_inner(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
    _uid: usize,
    _ref_data: usize,
) -> LRESULT {
    match msg {
        WM_NCDESTROY => {
            let raw = hwnd.0 as isize;
            SUBCLASS_STATE.with(|s| {
                if let Ok(mut st) = s.try_borrow_mut() {
                    st.subclassed_hwnds.remove(&raw);
                }
            });
            let _ = RemoveWindowSubclass(hwnd, Some(clip_subclass_proc), CLIP_SUBCLASS_ID);
        }
        WM_CLIP_BEGIN_NATIVE_DRAG => {
            let item_id = PENDING_NATIVE_DRAG_ITEM_ID.swap(0, Ordering::AcqRel);
            if item_id != 0 {
                let lbutton_down = is_primary_mouse_button_down();
                let _ = ReleaseCapture();
                let cb = NATIVE_DRAG_TRIGGER_SINK.with(|c| c.borrow().clone());
                if let Some(f) = cb {
                    f(hwnd, item_id, lbutton_down);
                }
                // DoDragDrop 模态循环会吞掉物理 WM_LBUTTONUP；在顶层消息出口立即原子复位 Slint + winit 双层捕获！
                execute_pointer_grab_reset_at_top_level(hwnd, true);
            }
            return LRESULT(0);
        }
        WM_CLIP_BEGIN_PIN_DRAG => {
            let item_id = PENDING_PIN_DRAG_ITEM_ID.swap(0, Ordering::AcqRel);
            let trigger_kind = PENDING_PIN_DRAG_TRIGGER.swap(0, Ordering::AcqRel);
            if item_id != 0 && trigger_kind != 0 {
                let button_down = is_pin_drag_button_down(trigger_kind);
                let _ = ReleaseCapture();
                let cb = PIN_DRAG_TRIGGER_SINK.with(|c| c.borrow().clone());
                if let Some(f) = cb {
                    f(hwnd, item_id, trigger_kind, button_down);
                }
                // 拖贴模态循环会吞掉物理左键或中键抬起消息；顶层出口立即原子复位 Slint + winit 捕获！
                execute_pointer_grab_reset_at_top_level(hwnd, true);
            }
            return LRESULT(0);
        }
        WM_CLIP_SYNC_CURSOR => {
            CURSOR_SYNC_POSTED.store(false, Ordering::Release);
            if !CLIP_IN_SIZE_MOVE.load(Ordering::Acquire) && is_window_visible(hwnd) {
                let closed = is_primary_mouse_button_down();
                let _ = apply_vector_grab_cursor_if_sizeall(hwnd, closed);
            }
            return LRESULT(0);
        }
        WM_CLIP_RESET_POINTER_GRAB => {
            POINTER_RESET_POSTED.store(false, Ordering::Release);
            let rehover = POINTER_RESET_REHOVER.swap(false, Ordering::AcqRel);
            if !CLIP_IN_SIZE_MOVE.load(Ordering::Acquire) {
                execute_pointer_grab_reset_at_top_level(hwnd, rehover);
            }
            return LRESULT(0);
        }
        WM_CLIP_ESCAPE_FALLBACK => {
            ESCAPE_FALLBACK_POSTED.store(false, Ordering::Release);
            if !ESCAPE_HANDLED_BY_SLINT.swap(false, Ordering::AcqRel)
                && is_window_visible(hwnd)
                && !reconcile_ime_composing_state(hwnd)
            {
                let cb = ESCAPE_FALLBACK_SINK.with(|c| c.borrow().clone());
                if let Some(f) = cb {
                    f();
                } else {
                    force_hide_hwnd(hwnd, false);
                    let payload = format!(
                        r#"{{"action":"hideWindow","showEpoch":{}}}"#,
                        current_show_epoch()
                    );
                    emit_host_event(&payload);
                }
            }
            return LRESULT(0);
        }
        WM_CLIP_GROUP_NAV_FALLBACK => {
            let seq = (lparam.0 as usize) as u64;
            let (step, is_bare_arrow) = unpack_group_nav_wparam(wparam.0);
            if seq > GROUP_NAV_HANDLED_SEQ.load(Ordering::Acquire)
                && is_window_visible(hwnd)
                && !reconcile_ime_composing_state(hwnd)
            {
                GROUP_NAV_HANDLED_SEQ.fetch_max(seq, Ordering::AcqRel);
                emit_local_state(LocalWin32Event::GroupNavFallback {
                    step,
                    is_bare_arrow,
                });
            }
            return LRESULT(0);
        }
        WM_CLIP_ENTER_FALLBACK => {
            ENTER_FALLBACK_POSTED.store(false, Ordering::Release);
            let handled = ENTER_HANDLED_BY_SLINT.swap(false, Ordering::AcqRel);
            let shift = ENTER_FALLBACK_SHIFT.swap(false, Ordering::AcqRel);
            let ime_composing = reconcile_ime_composing_state(hwnd);
            if !handled && is_window_visible(hwnd) && !ime_composing {
                emit_local_state(LocalWin32Event::EnterFallback { shift });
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
                // 同步结合 GetKeyState（消息队列逻辑态）与 GetAsyncKeyState（实时物理态），
                // 保障 SendInput 毫秒级批量注入的鼠标摇杆快捷键（Alt+Left/Right、Ctrl+Tab）100% 精准识别。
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
                if ctrl && !alt && !shift && !win_down && vk == 0x5A
                    && UNDO_TOAST_ACTIVE.load(Ordering::Acquire)
                {
                    emit_local_state(LocalWin32Event::KeyCommand {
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
                    emit_local_state(LocalWin32Event::KeyCommand {
                        key: cmd_key,
                        digit,
                        alt,
                        ctrl,
                        shift,
                    });
                    return LRESULT(0);
                }
                if let Some((step, is_bare_arrow)) =
                    resolve_win32_group_nav_command(vk, ctrl, alt, shift, win_down)
                {
                    let seq = GROUP_NAV_SEQ.fetch_add(1, Ordering::AcqRel) + 1;
                    let res = DefSubclassProc(hwnd, msg, wparam, lparam);
                    if GROUP_NAV_HANDLED_SEQ.load(Ordering::Acquire) < seq
                        && is_window_visible(hwnd)
                        && !reconcile_ime_composing_state(hwnd)
                    {
                        let _ = PostMessageW(
                            hwnd,
                            WM_CLIP_GROUP_NAV_FALLBACK,
                            WPARAM(pack_group_nav_wparam(step, is_bare_arrow)),
                            LPARAM((seq as usize) as isize),
                        );
                    }
                    if msg == WM_SYSKEYDOWN && alt && !ctrl {
                        return LRESULT(0);
                    }
                    return res;
                }
                if msg == WM_KEYDOWN {
                    if let Some(shift_for_enter) =
                        resolve_win32_enter_fallback_key(vk, ctrl, alt, shift, win_down)
                    {
                        ENTER_HANDLED_BY_SLINT.store(false, Ordering::Release);
                        let res = DefSubclassProc(hwnd, msg, wparam, lparam);
                        if !ENTER_HANDLED_BY_SLINT.load(Ordering::Acquire)
                            && is_window_visible(hwnd)
                            && !reconcile_ime_composing_state(hwnd)
                        {
                            ENTER_FALLBACK_SHIFT.store(shift_for_enter, Ordering::Release);
                            if !ENTER_FALLBACK_POSTED.swap(true, Ordering::AcqRel) {
                                if PostMessageW(
                                    hwnd,
                                    WM_CLIP_ENTER_FALLBACK,
                                    WPARAM(0),
                                    LPARAM(0),
                                )
                                .is_err()
                                {
                                    ENTER_FALLBACK_POSTED.store(false, Ordering::Release);
                                }
                            }
                        }
                        return res;
                    }
                }
                if msg == WM_KEYDOWN && wparam.0 == VK_ESCAPE.0 as usize {
                    ESCAPE_HANDLED_BY_SLINT.store(false, Ordering::Release);
                    let res = DefSubclassProc(hwnd, msg, wparam, lparam);
                    if !ESCAPE_HANDLED_BY_SLINT.load(Ordering::Acquire)
                        && is_window_visible(hwnd)
                        && !reconcile_ime_composing_state(hwnd)
                        && !ESCAPE_FALLBACK_POSTED.swap(true, Ordering::AcqRel)
                    {
                        if PostMessageW(hwnd, WM_CLIP_ESCAPE_FALLBACK, WPARAM(0), LPARAM(0)).is_err() {
                            ESCAPE_FALLBACK_POSTED.store(false, Ordering::Release);
                        }
                    }
                    return res;
                }
            }
        }
        WM_QUERYENDSESSION => {
            // 0ms 放行系统关机/注销，绝不透传给 winit 触发 on_close_requested -> KeepWindowShown 拦死关机
            CLIP_OS_SHUTDOWN_IN_PROGRESS.store(true, Ordering::Release);
            return LRESULT(1);
        }
        WM_ENDSESSION => {
            let ending = wparam.0 != 0;
            CLIP_OS_SHUTDOWN_IN_PROGRESS.store(ending, Ordering::Release);
            if ending {
                force_hide_hwnd(hwnd, false);
                let cb = END_SESSION_SINK.with(|c| c.borrow().clone());
                if let Some(f) = cb {
                    f(true);
                } else {
                    emit_host_event(r#"{"action":"osEndSession","ending":true}"#);
                }
            } else {
                let cb = END_SESSION_SINK.with(|c| c.borrow().clone());
                if let Some(f) = cb {
                    f(false);
                }
            }
            return LRESULT(0);
        }
        WM_CLOSE => {
            if CLIP_OS_SHUTDOWN_IN_PROGRESS.load(Ordering::Acquire) {
                force_hide_hwnd(hwnd, false);
                let cb = END_SESSION_SINK.with(|c| c.borrow().clone());
                if let Some(f) = cb {
                    f(true);
                } else {
                    emit_host_event(r#"{"action":"osEndSession","ending":true}"#);
                }
                return LRESULT(0);
            }
            // Alt+F4 / 鼠标手势 ↓← / 外部 WM_CLOSE 绝不销毁热窗，瞬间隐藏并回告宿主
            let cb = CLOSE_REQUEST_SINK.with(|c| c.borrow().clone());
            if let Some(f) = cb {
                f();
            } else {
                force_hide_hwnd(hwnd, false);
                let payload = format!(
                    r#"{{"action":"hideWindow","showEpoch":{}}}"#,
                    current_show_epoch()
                );
                emit_host_event(&payload);
            }
            return LRESULT(0);
        }
        WM_GETMINMAXINFO => {
            if lparam.0 != 0 {
                let mmi = &mut *(lparam.0 as *mut MINMAXINFO);
                let dpi = GetDpiForWindow(hwnd).max(96) as f32;
                let scale = dpi / 96.0;
                mmi.ptMinTrackSize.x = (MIN_WINDOW_WIDTH_DIP as f32 * scale).round() as i32;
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
            if wparam.0 != 0 && lparam.0 != 0 && IsZoomed(hwnd).as_bool() {
                if let Some(mi) = query_monitor_info(hwnd) {
                    let params = &mut *(lparam.0 as *mut NCCALCSIZE_PARAMS);
                    params.rgrc[0] = mi.rcWork;
                }
            }
            return LRESULT(0);
        }
        WM_NCACTIVATE => {
            if !IsIconic(hwnd).as_bool() {
                // lparam = -1：保持 winit 激活态同步，同时严格禁止 DefWindowProc 重绘任何非客户区蓝条
                return DefSubclassProc(hwnd, msg, wparam, LPARAM(-1));
            }
        }
        WM_NCPAINT => {
            // 非 Win11 硬件圆角态（Win10 / Server 2019 / Server 2022 / RDP）一律截断 WM_NCPAINT 杜绝蓝条；
            // Win11 DWM 硬件圆角态仅在非客户区渲染关闭时截断，保留原生硬件圆角与柔和阴影。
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
            // Win10 / 慢机 / 深色 / 高对比度模式首帧零白闪/零黑框铁律：用与 ThemeTokens.bg-base 严丝合缝的纯色画刷填充客户区
            if wparam.0 != 0 {
                let hdc = HDC(wparam.0 as *mut c_void);
                let mut rc = RECT::default();
                if GetClientRect(hwnd, &mut rc).is_ok() {
                    let dark = CLIP_LAST_DARK.load(Ordering::Acquire);
                    let high_contrast =
                        tools3000_win32_shell::runtime_capabilities().high_contrast;
                    let brush = CreateSolidBrush(COLORREF(
                        theme_background_colorref_for_contrast(dark, high_contrast),
                    ));
                    if !brush.0.is_null() {
                        let _ = FillRect(hdc, &rc, brush);
                        let _ = DeleteObject(brush);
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
                emit_local_state(LocalWin32Event::SystemCapabilitiesChanged);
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
                emit_local_state(LocalWin32Event::SystemCapabilitiesChanged);
            }
            return res;
        }
        WM_SIZE => {
            let res = DefSubclassProc(hwnd, msg, wparam, lparam);
            let maxd = IsZoomed(hwnd).as_bool();
            let prev_maxd = CLIP_LAST_MAXIMIZED.swap(maxd, Ordering::AcqRel);
            if maxd != prev_maxd {
                let dark = CLIP_LAST_DARK.load(Ordering::Acquire);
                apply_popup_chrome(hwnd, dark, 12, maxd);
                emit_local_state(LocalWin32Event::MaximizedChanged(maxd));
                let payload = format!(r#"{{"action":"maximizeChanged","maximized":{}}}"#, maxd);
                emit_host_event(&payload);
            } else if !maxd
                && wparam.0 != SIZE_MINIMIZED as usize
                && CLIP_USING_WIN10_RGN.load(Ordering::Acquire)
            {
                // Win10 / Server / 非硬件圆角降级态：拖拽缩放期间实时刷新圆角 RGN，彻底消灭旧 RGN 裁切与直角黑边残影
                let w = (lparam.0 & 0xFFFF) as i32;
                let h = ((lparam.0 >> 16) & 0xFFFF) as i32;
                if w > 0 && h > 0 {
                    apply_win10_round_region(hwnd, 12);
                }
            }
            return res;
        }
        WM_MOUSEACTIVATE => {
            if CLIP_NO_ACTIVATE_MODE.load(Ordering::Acquire) {
                return LRESULT(MA_NOACTIVATE as isize);
            }
        }
        WM_SYSCOMMAND => {
            let cmd = (wparam.0 & 0xFFF0) as u32;
            if cmd == SC_KEYMENU || cmd == SC_CONTEXTHELP {
                return LRESULT(0);
            }
            if cmd == SC_MOVE {
                if is_primary_mouse_button_down() {
                    CLIP_PENDING_MOVE_DRAG.store(true, Ordering::Release);
                    let closed = resolve_grab_cursor(hwnd, true);
                    if closed != 0 {
                        SetCursor(HCURSOR(closed as *mut c_void));
                    }
                } else {
                    CLIP_PENDING_MOVE_DRAG.store(false, Ordering::Release);
                    CLIP_DRAGGING_WINDOW.store(false, Ordering::Release);
                }
            }
        }
        WM_HELP => return LRESULT(0),
        WM_MENUCHAR => return LRESULT(((MNC_CLOSE as usize) << 16) as isize),
        WM_IME_STARTCOMPOSITION_MSG => {
            CLIP_IME_COMPOSING.store(true, Ordering::Release);
            emit_local_state(LocalWin32Event::ImeChanged(true));
        }
        WM_IME_ENDCOMPOSITION_MSG => {
            CLIP_IME_COMPOSING.store(false, Ordering::Release);
            emit_local_state(LocalWin32Event::ImeChanged(false));
        }
        WM_ACTIVATE => {
            let state = (wparam.0 & 0xFFFF) as u32;
            let active = state != WA_INACTIVE;
            let no_activate_mode = CLIP_NO_ACTIVATE_MODE.load(Ordering::Acquire);
            if active {
                if should_emit_window_activated(active, no_activate_mode) {
                    emit_local_state(LocalWin32Event::FocusChanged(true));
                    emit_host_event(r#"{"action":"windowActivated"}"#);
                }
            } else {
                emit_local_state(LocalWin32Event::FocusChanged(false));
                if !CLIP_IN_SIZE_MOVE.load(Ordering::Acquire) {
                    CLIP_PENDING_MOVE_DRAG.store(false, Ordering::Release);
                    CLIP_DRAGGING_WINDOW.store(false, Ordering::Release);
                    if !is_primary_mouse_button_down() && CLIP_WINIT_LBUTTON_DOWN.load(Ordering::Acquire) {
                        schedule_pointer_grab_reset(hwnd, false);
                    }
                }
                if CLIP_IME_COMPOSING.swap(false, Ordering::AcqRel) {
                    emit_local_state(LocalWin32Event::ImeChanged(false));
                }
                if should_emit_window_deactivated(
                    false,
                    CLIP_SUPPRESS_DEACTIVATE_NOTIFY.load(Ordering::Acquire),
                ) {
                    let payload = format!(
                        r#"{{"action":"windowDeactivated","showEpoch":{}}}"#,
                        current_show_epoch()
                    );
                    emit_host_event(&payload);
                }
            }
        }
        WM_ENTERSIZEMOVE => {
            CLIP_IN_SIZE_MOVE.store(true, Ordering::Release);
            if CLIP_PENDING_MOVE_DRAG.swap(false, Ordering::AcqRel) {
                CLIP_DRAGGING_WINDOW.store(true, Ordering::Release);
                let closed = resolve_grab_cursor(hwnd, true);
                if closed != 0 {
                    SetCursor(HCURSOR(closed as *mut c_void));
                }
            }
            emit_host_event(r#"{"action":"sizeMoveBegin"}"#);
        }
        WM_MOVING => {
            if should_force_closed_grab_cursor(
                CLIP_DRAGGING_WINDOW.load(Ordering::Acquire),
                CLIP_IN_SIZE_MOVE.load(Ordering::Acquire),
                is_primary_mouse_button_down(),
            ) {
                let closed = resolve_grab_cursor(hwnd, true);
                if closed != 0 {
                    SetCursor(HCURSOR(closed as *mut c_void));
                }
            }
        }
        WM_EXITSIZEMOVE => {
            CLIP_IN_SIZE_MOVE.store(false, Ordering::Release);
            CLIP_PENDING_MOVE_DRAG.store(false, Ordering::Release);
            CLIP_DRAGGING_WINDOW.store(false, Ordering::Release);
            let mut rc = RECT::default();
            if GetWindowRect(hwnd, &mut rc).is_ok() {
                let dpi = GetDpiForWindow(hwnd).max(96);
                let maxd = IsZoomed(hwnd).as_bool();
                let dark = CLIP_LAST_DARK.load(Ordering::Acquire);
                apply_popup_chrome(hwnd, dark, 12, maxd);
                let payload = format!(
                    r#"{{"action":"boundsChanged","left":{},"top":{},"right":{},"bottom":{},"dpi":{},"maximized":{}}}"#,
                    rc.left, rc.top, rc.right, rc.bottom, dpi, maxd
                );
                emit_host_event(&payload);
            }
            // SC_MOVE / SC_SIZE 模态循环吞掉物理 WM_LBUTTONUP；退出后立即排队顶层原子复位 Slint + winit 双层捕获，
            // 彻底根绝缩放后 ↔ 光标卡在卡片正中央与后续点击无响应！
            schedule_pointer_grab_reset(hwnd, true);
        }
        WM_CANCELMODE => {
            if !CLIP_IN_SIZE_MOVE.load(Ordering::Acquire) {
                CLIP_PENDING_MOVE_DRAG.store(false, Ordering::Release);
                CLIP_DRAGGING_WINDOW.store(false, Ordering::Release);
                if !is_primary_mouse_button_down() {
                    schedule_pointer_grab_reset(hwnd, true);
                }
            }
        }
        WM_CAPTURECHANGED => {
            if !CLIP_IN_SIZE_MOVE.load(Ordering::Acquire) {
                CLIP_PENDING_MOVE_DRAG.store(false, Ordering::Release);
                CLIP_DRAGGING_WINDOW.store(false, Ordering::Release);
                if !is_primary_mouse_button_down() && CLIP_WINIT_LBUTTON_DOWN.load(Ordering::Acquire) {
                    schedule_pointer_grab_reset(hwnd, true);
                }
            }
        }
        WM_DPICHANGED => {
            let dpi = ((wparam.0 & 0xFFFF) as u32).max(96);
            // 必须透传给 DefSubclassProc，确保 winit 0.30 更新 Slint scale_factor（清晰度零模糊）；
            // 若处于程序化两阶段落位期，apply_window_rect_two_stage 的二段 SetWindowPos 会精确修正坐标。
            let res = DefSubclassProc(hwnd, msg, wparam, lparam);
            let dark = CLIP_LAST_DARK.load(Ordering::Acquire);
            let maxd = IsZoomed(hwnd).as_bool();
            apply_popup_chrome(hwnd, dark, 12, maxd);
            emit_local_state(LocalWin32Event::DpiChanged(dpi));
            let payload = format!(r#"{{"action":"dpiChanged","dpi":{}}}"#, dpi);
            emit_host_event(&payload);
            return res;
        }
        WM_SETCURSOR => {
            let primary_down = is_primary_mouse_button_down();
            if should_force_closed_grab_cursor(
                CLIP_DRAGGING_WINDOW.load(Ordering::Acquire),
                CLIP_IN_SIZE_MOVE.load(Ordering::Acquire),
                primary_down,
            ) {
                let closed = resolve_grab_cursor(hwnd, true);
                if closed != 0 {
                    SetCursor(HCURSOR(closed as *mut c_void));
                    return LRESULT(1);
                }
            }
            if (lparam.0 & 0xFFFF) as u32 == HTCLIENT {
                let res = DefSubclassProc(hwnd, msg, wparam, lparam);
                if apply_vector_grab_cursor_if_sizeall(hwnd, primary_down) {
                    return LRESULT(1);
                }
                return res;
            }
        }
        WM_LBUTTONDOWN | WM_LBUTTONDBLCLK => {
            if !CLIP_RESETTING_POINTER_GRAB.load(Ordering::Acquire) {
                if CLIP_WINIT_LBUTTON_DOWN.load(Ordering::Acquire) {
                    execute_pointer_grab_reset_at_top_level(hwnd, false);
                }
                CLIP_WINIT_LBUTTON_DOWN.store(true, Ordering::Release);
            }
            let res = DefSubclassProc(hwnd, msg, wparam, lparam);
            let _ = apply_vector_grab_cursor_if_sizeall(hwnd, true);
            if CLIP_HOVERING_GRAB_ZONE.load(Ordering::Acquire) {
                schedule_cursor_sync(hwnd);
            }
            return res;
        }
        WM_LBUTTONUP => {
            CLIP_PENDING_MOVE_DRAG.store(false, Ordering::Release);
            if !CLIP_IN_SIZE_MOVE.load(Ordering::Acquire) {
                CLIP_DRAGGING_WINDOW.store(false, Ordering::Release);
            }
            CLIP_WINIT_LBUTTON_DOWN.store(false, Ordering::Release);
            let res = DefSubclassProc(hwnd, msg, wparam, lparam);
            let _ = apply_vector_grab_cursor_if_sizeall(hwnd, false);
            if CLIP_HOVERING_GRAB_ZONE.load(Ordering::Acquire) {
                schedule_cursor_sync(hwnd);
            }
            return res;
        }
        WM_MBUTTONDOWN | WM_MBUTTONDBLCLK => {
            if !CLIP_RESETTING_POINTER_GRAB.load(Ordering::Acquire) {
                CLIP_WINIT_MBUTTON_DOWN.store(true, Ordering::Release);
            }
            return DefSubclassProc(hwnd, msg, wparam, lparam);
        }
        WM_MBUTTONUP => {
            CLIP_WINIT_MBUTTON_DOWN.store(false, Ordering::Release);
            return DefSubclassProc(hwnd, msg, wparam, lparam);
        }
        WM_MOUSEMOVE => {
            let wparam_lbutton = (wparam.0 & MK_LBUTTON_MASK) != 0;
            let wparam_mbutton = (wparam.0 & MK_MBUTTON_MASK) != 0;
            let primary_down = is_primary_mouse_button_down();
            let middle_down = is_middle_mouse_button_down();
            let in_size_move = CLIP_IN_SIZE_MOVE.load(Ordering::Acquire);
            if !wparam_lbutton && !primary_down && !in_size_move {
                CLIP_PENDING_MOVE_DRAG.store(false, Ordering::Release);
                CLIP_DRAGGING_WINDOW.store(false, Ordering::Release);
            }
            // 自愈看门狗：物理主键或中键已松开但 winit 仍停留在按下捕获态 -> 转发本次 WM_MOUSEMOVE 前即刻自愈，
            // 数学上封死任何捕获或光标残留存活超过 1 帧！
            if should_auto_heal_pointer_grab_on_mousemove(
                wparam_lbutton,
                primary_down,
                CLIP_WINIT_LBUTTON_DOWN.load(Ordering::Acquire),
                in_size_move,
            ) || should_auto_heal_pointer_grab_on_mousemove(
                wparam_mbutton,
                middle_down,
                CLIP_WINIT_MBUTTON_DOWN.load(Ordering::Acquire),
                in_size_move,
            ) {
                execute_pointer_grab_reset_at_top_level(hwnd, false);
            }
            let res = DefSubclassProc(hwnd, msg, wparam, lparam);
            let _ = apply_vector_grab_cursor_if_sizeall(hwnd, wparam_lbutton && primary_down);
            return res;
        }
        WM_MOUSEWHEEL | WM_MOUSEHWHEEL => {
            // 根治 winit 0.30 忽略 WM_MOUSEWHEEL lParam 坐标导致快捷键呼出后/无焦点态首滚被
            // Slint Flickable 因陈旧 cursor_pos=(-10000,-10000) 丢弃的顽疾：
            // 透传滚轮前先按真实屏幕坐标同步一次轻量 WM_MOUSEMOVE 刷新 winit/Slint 悬停位。
            let in_size_move = CLIP_IN_SIZE_MOVE.load(Ordering::Acquire);
            if !in_size_move {
                let wparam_lbutton = (wparam.0 & MK_LBUTTON_MASK) != 0;
                let primary_down = is_primary_mouse_button_down();
                if should_auto_heal_pointer_grab_on_mousemove(
                    wparam_lbutton,
                    primary_down,
                    CLIP_WINIT_LBUTTON_DOWN.load(Ordering::Acquire),
                    in_size_move,
                ) {
                    execute_pointer_grab_reset_at_top_level(hwnd, false);
                }
                sync_cursor_before_wheel(hwnd, wparam, lparam);
            }
            return DefSubclassProc(hwnd, msg, wparam, lparam);
        }
        _ => {}
    }
    DefSubclassProc(hwnd, msg, wparam, lparam)
}

/// 从 Win32 LPARAM 有符号解包 16 位屏幕/客户区坐标（完整支持副屏负坐标）
#[inline]
pub(crate) fn unpack_signed_lparam_point(lparam: LPARAM) -> (i32, i32) {
    let x = ((lparam.0 & 0xFFFF) as u16 as i16) as i32;
    let y = (((lparam.0 >> 16) & 0xFFFF) as u16 as i16) as i32;
    (x, y)
}

/// 判定客户区坐标是否落在有效客户矩形内
#[inline]
pub(crate) fn client_point_inside_rect(x: i32, y: i32, rc: &RECT) -> bool {
    x >= rc.left && x < rc.right && y >= rc.top && y < rc.bottom
}

/// 实时校验物理鼠标光标是否落在指定可见窗口的客户区内（用于阻断拖放到外部窗口后幽灵悬停预览）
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
            && client_point_inside_rect(pt.x, pt.y, &rc)
    }
}

static WHEEL_CURSOR_THROTTLE: crate::scroll_pool::WheelCursorThrottle =
    crate::scroll_pool::WheelCursorThrottle::new();

pub(crate) fn reset_wheel_cursor_throttle() {
    WHEEL_CURSOR_THROTTLE.reset();
}

/// 在转发 WM_MOUSEWHEEL / WM_MOUSEHWHEEL 给 winit 前，优先以消息携带的屏幕物理坐标（失败时兜底实时物理光标）
/// 仅当坐标变化或首次同步时补发轻量客户区 WM_MOUSEMOVE，杜绝原地连续滚轮每格触发冗余悬停重算导致卡片闪烁。
unsafe fn sync_cursor_before_wheel(hwnd: HWND, wparam: WPARAM, lparam: LPARAM) {
    let mut rc = RECT::default();
    if GetClientRect(hwnd, &mut rc).is_err() {
        return;
    }
    let (sx, sy) = unpack_signed_lparam_point(lparam);
    let mut pt = POINT { x: sx, y: sy };
    let mut valid_client_pt =
        ScreenToClient(hwnd, &mut pt).as_bool() && client_point_inside_rect(pt.x, pt.y, &rc);
    if !valid_client_pt {
        let mut live_pt = POINT::default();
        if GetCursorPos(&mut live_pt).is_ok()
            && ScreenToClient(hwnd, &mut live_pt).as_bool()
            && client_point_inside_rect(live_pt.x, live_pt.y, &rc)
        {
            pt = live_pt;
            valid_client_pt = true;
        }
    }
    if valid_client_pt && WHEEL_CURSOR_THROTTLE.should_dispatch(pt.x, pt.y) {
        let move_wparam = WPARAM(wparam.0 & 0xFFFF);
        let _ = DefSubclassProc(hwnd, WM_MOUSEMOVE, move_wparam, make_client_lparam(pt.x, pt.y));
    }
}

#[cfg(test)]
#[path = "win32_host_tests.rs"]
mod tests;

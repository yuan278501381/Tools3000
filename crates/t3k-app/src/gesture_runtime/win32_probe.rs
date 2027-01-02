//! 手势运行时纯 Win32 轻量窗口分类、多屏边缘/DPI 探测、两阶段点击重放与 40ms 关窗闭环。
//!
//! 严守冷启 0 重型 DLL 红线：仅使用 `user32` / `kernel32` / `advapi32` 基础系统 API，
//! 零 `gdi32` 渲染、零 `d2d1`、零 `dcomp`、零跨进程 `SendMessage` 阻塞！

use std::ffi::{OsStr, c_void};
use std::os::windows::ffi::OsStrExt;
use std::sync::OnceLock;
use std::time::Duration;

use t3k_gesture::constants::{
    MOUSE_MOD_ALT, MOUSE_MOD_CTRL, MOUSE_MOD_SHIFT, MOUSE_MOD_WIN, REINJECT_CLICK_HOLD_MS,
};
use t3k_gesture::{
    CloseTabFallbackPolicy, DoubleClickThreshold, EmptySpaceHitTarget, GestureBypassModifier,
    GestureHookFilter, GestureHookPointClass, HookPlatformProbe, MouseEventType,
    ReinjectFailureGuard, ScreenEdgeZone, ScreenRect, TrackPoint, WindowScopeContext,
    is_desktop_candidate_window_chain, is_gesture_exempt_interactive_class_name,
    is_gesture_pass_through_class_name, is_productivity_toolkit_class_name,
    is_system_desktop_or_shell_class_name, is_system_transient_shell_menu_class_name,
    is_taskbar_candidate_window_chain, is_taskbar_host_class_name,
    key_stroke_should_close_window_with_exe,
};
use t3k_system::game_policy::{
    GameDetectionInput, GameMatchReason, RectPx as GameRectPx, evaluate_game_runtime_policy,
};
use t3k_hooks::constants::{TAG_INTERNAL_KB, TAG_INTERNAL_MOUSE};
use t3k_logging::{t3k_error, t3k_warn};
use windows::Win32::Foundation::{CloseHandle, HANDLE, HWND, LPARAM, POINT, RECT, WPARAM};
use windows::Win32::Security::{
    GetTokenInformation, TOKEN_ELEVATION, TOKEN_QUERY, TokenElevation,
};
use windows::Win32::System::LibraryLoader::{
    GetModuleHandleW, GetProcAddress, LOAD_LIBRARY_SEARCH_SYSTEM32, LoadLibraryExW,
};
use windows::Win32::System::Threading::{
    AttachThreadInput, GetCurrentProcess, GetCurrentThreadId, OpenProcess, OpenProcessToken,
    PROCESS_NAME_WIN32, PROCESS_QUERY_INFORMATION, PROCESS_QUERY_LIMITED_INFORMATION,
    QueryFullProcessImageNameW, SetEvent,
};
use windows::Win32::UI::Input::KeyboardAndMouse::{
    INPUT, INPUT_0, INPUT_KEYBOARD, INPUT_MOUSE, KEYBDINPUT, KEYEVENTF_EXTENDEDKEY,
    KEYEVENTF_KEYUP, MAPVK_VK_TO_VSC, MOUSEEVENTF_MIDDLEDOWN, MOUSEEVENTF_MIDDLEUP,
    MOUSEEVENTF_RIGHTDOWN, MOUSEEVENTF_RIGHTUP, MOUSEEVENTF_XDOWN, MOUSEEVENTF_XUP, MOUSEINPUT,
    MapVirtualKeyW, SendInput, VIRTUAL_KEY,
};
use windows::Win32::UI::WindowsAndMessaging::{
    ASFW_ANY, AllowSetForegroundWindow, BringWindowToTop, FindWindowExW, GA_ROOT, GA_ROOTOWNER,
    GW_HWNDNEXT, GWL_EXSTYLE, GWL_STYLE, GetAncestor, GetClassNameW, GetClientRect, GetClipCursor,
    GetCursorPos, GetForegroundWindow, GetParent, GetSystemMetrics, GetTopWindow, GetWindow,
    GetWindowLongPtrW, GetWindowRect, GetWindowTextW, GetWindowThreadProcessId, IsIconic,
    IsWindow, IsWindowVisible, LSFW_UNLOCK, LockSetForegroundWindow, PostMessageW, SC_CLOSE,
    SM_CXDOUBLECLK, SM_CXVIRTUALSCREEN, SM_CYDOUBLECLK, SM_CYVIRTUALSCREEN, SM_SWAPBUTTON,
    SM_XVIRTUALSCREEN, SM_YVIRTUALSCREEN, SW_RESTORE, SetForegroundWindow, ShowWindow, WM_CLOSE,
    WM_SYSCOMMAND, WS_CAPTION, WS_EX_LAYERED, WS_EX_TRANSPARENT, WS_POPUP, WindowFromPoint,
};
use windows::core::{BOOL, PCWSTR, PWSTR, s};

const MONITOR_DEFAULTTONEAREST: u32 = 2;
const XBUTTON1_DATA: u32 = 0x0001;
const XBUTTON2_DATA: u32 = 0x0002;
const VK_F24_U16: u16 = 0x87;
const DWMWA_CLOAKED_ID: u32 = 14;
const ACTIVATE_WAIT_TIMEOUT_MS: u64 = 80;
const CONFLICT_MOD_WAIT_TIMEOUT_MS: u64 = 120;

#[repr(C)]
struct MonitorInfoW {
    cb_size: u32,
    rc_monitor: RECT,
    rc_work: RECT,
    dw_flags: u32,
}

#[cfg(windows)]
#[link(name = "user32")]
unsafe extern "system" {
    fn MonitorFromPoint(pt: POINT, dw_flags: u32) -> *mut c_void;
    fn MonitorFromWindow(hwnd: HWND, dw_flags: u32) -> *mut c_void;
    fn GetMonitorInfoW(hMonitor: *mut c_void, lpmi: *mut c_void) -> BOOL;
    fn ClientToScreen(hwnd: HWND, lp_point: *mut POINT) -> i32;
    fn GetAsyncKeyState(v_key: i32) -> i16;
    fn GetDoubleClickTime() -> u32;
}

#[repr(C)]
struct NtUnicodeString {
    length: u16,
    maximum_length: u16,
    buffer: *mut u16,
}

#[repr(C)]
struct SystemProcessIdInformation {
    process_id: *mut c_void,
    image_name: NtUnicodeString,
}

type NtQuerySystemInformationFn =
    unsafe extern "system" fn(u32, *mut c_void, u32, *mut u32) -> i32;

const SYSTEM_PROCESS_ID_INFORMATION_CLASS: u32 = 88;

/// 免进程句柄穿透内核反作弊（ACE/EAC/BE/Vanguard）查询进程映像路径（走已加载的 `ntdll.dll`，0 额外 DLL 预载）。
fn query_process_image_path_via_ntdll(pid: u32) -> Option<String> {
    static FN_PTR: OnceLock<Option<NtQuerySystemInformationFn>> = OnceLock::new();
    let nt_query = (*FN_PTR.get_or_init(|| unsafe {
        let dll = to_wide_null("ntdll.dll");
        let hmod = GetModuleHandleW(PCWSTR(dll.as_ptr())).ok()?;
        let proc = GetProcAddress(hmod, s!("NtQuerySystemInformation"))?;
        Some(std::mem::transmute::<
            unsafe extern "system" fn() -> isize,
            NtQuerySystemInformationFn,
        >(proc))
    }))?;
    let mut buf = [0u16; 512];
    let mut info = SystemProcessIdInformation {
        process_id: pid as usize as *mut c_void,
        image_name: NtUnicodeString {
            length: 0,
            maximum_length: (buf.len() * std::mem::size_of::<u16>()) as u16,
            buffer: buf.as_mut_ptr(),
        },
    };
    let status = unsafe {
        nt_query(
            SYSTEM_PROCESS_ID_INFORMATION_CLASS,
            (&mut info as *mut SystemProcessIdInformation).cast::<c_void>(),
            std::mem::size_of::<SystemProcessIdInformation>() as u32,
            std::ptr::null_mut(),
        )
    };
    if status < 0 || info.image_name.length == 0 {
        return None;
    }
    let u16_len = (info.image_name.length as usize / 2).min(buf.len());
    Some(String::from_utf16_lossy(&buf[..u16_len]))
}

const MDT_EFFECTIVE_DPI: i32 = 0;

type GetDpiForMonitorFn = unsafe extern "system" fn(*mut c_void, i32, *mut u32, *mut u32) -> i32;

fn resolve_get_dpi_for_monitor() -> Option<GetDpiForMonitorFn> {
    static FN_PTR: OnceLock<Option<GetDpiForMonitorFn>> = OnceLock::new();
    *FN_PTR.get_or_init(|| unsafe {
        let shcore: Vec<u16> = OsStr::new("shcore.dll")
            .encode_wide()
            .chain(std::iter::once(0))
            .collect();
        let hmod = LoadLibraryExW(
            PCWSTR(shcore.as_ptr()),
            None,
            LOAD_LIBRARY_SEARCH_SYSTEM32,
        )
        .ok()?;
        let proc = GetProcAddress(hmod, s!("GetDpiForMonitor"))?;
        Some(std::mem::transmute::<
            unsafe extern "system" fn() -> isize,
            GetDpiForMonitorFn,
        >(proc))
    })
}

fn to_wide_null(s: &str) -> Vec<u16> {
    OsStr::new(s)
        .encode_wide()
        .chain(std::iter::once(0))
        .collect()
}

pub(crate) fn get_window_class_name(hwnd: HWND) -> String {
    if hwnd.0.is_null() {
        return String::new();
    }
    let mut buf = [0u16; 128];
    let len = unsafe { GetClassNameW(hwnd, &mut buf) };
    if len <= 0 {
        return String::new();
    }
    String::from_utf16_lossy(&buf[..len as usize])
}

pub(crate) fn get_window_title(hwnd: HWND) -> String {
    if hwnd.0.is_null() {
        return String::new();
    }
    let mut buf = [0u16; 256];
    let len = unsafe { GetWindowTextW(hwnd, &mut buf) };
    if len <= 0 {
        return String::new();
    }
    String::from_utf16_lossy(&buf[..len as usize])
}

/// 极轻量读取窗口屏幕矩形（~1us，0 堆分配、0 OpenProcess），供后台看门狗与前景轮询快路径几何比对。
pub(crate) fn query_window_screen_rect(hwnd: HWND) -> ScreenRect {
    if hwnd.0.is_null() {
        return ScreenRect::default();
    }
    let mut rc = RECT::default();
    if unsafe { GetWindowRect(hwnd, &mut rc) }.is_ok() {
        ScreenRect::new(rc.left, rc.top, rc.right, rc.bottom)
    } else {
        ScreenRect::default()
    }
}

/// 纯策略：后台窗口轮询在 `hwnd`、窗口矩形与配置版本均未变化且未满复验周期时跳过重量级 `OpenProcess`/`DwmGetWindowAttribute` 探测。
#[inline]
pub(crate) const fn should_skip_cached_foreground_reprobe(
    force: bool,
    same_hwnd: bool,
    same_rect: bool,
    same_revision: bool,
    elapsed_ms: u64,
    recheck_interval_ms: u64,
) -> bool {
    !force && same_hwnd && same_rect && same_revision && elapsed_ms < recheck_interval_ms
}

/// 获取窗口所属进程完整映像路径（`OpenProcess` 被反作弊拒访时自动回退免句柄 `NtQuerySystemInformation`）。
pub(crate) fn get_process_full_path_from_window(hwnd: HWND) -> String {
    if hwnd.0.is_null() {
        return String::new();
    }
    let mut pid = 0u32;
    unsafe {
        let _ = GetWindowThreadProcessId(hwnd, Some(&mut pid));
    }
    if pid == 0 {
        return String::new();
    }
    if let Ok(hproc) = unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid) } {
        let mut buf = [0u16; 512];
        let mut len = buf.len() as u32;
        let ok = unsafe {
            QueryFullProcessImageNameW(hproc, PROCESS_NAME_WIN32, PWSTR(buf.as_mut_ptr()), &mut len)
        }
        .is_ok();
        unsafe {
            let _ = CloseHandle(hproc);
        }
        if ok && len > 0 {
            return String::from_utf16_lossy(&buf[..len as usize]);
        }
    }
    query_process_image_path_via_ntdll(pid).unwrap_or_default()
}

pub(crate) fn get_process_name_from_window(hwnd: HWND) -> String {
    let full = get_process_full_path_from_window(hwnd);
    if full.is_empty() {
        return String::new();
    }
    full.rsplit(['\\', '/']).next().unwrap_or("").to_string()
}

/// 识别 Windows 桌面顶层宿主（`Progman` 或直接承载 `SHELLDLL_DefView` 的 `WorkerW`）。
pub(crate) fn is_desktop_host_window(hwnd: HWND, cls: &str) -> bool {
    if hwnd.0.is_null() {
        return false;
    }
    if cls == "Progman" {
        return true;
    }
    if cls == "WorkerW" {
        let child_cls = to_wide_null("SHELLDLL_DefView");
        let found = unsafe {
            FindWindowExW(
                Some(hwnd),
                None,
                PCWSTR(child_cls.as_ptr()),
                PCWSTR::null(),
            )
        };
        return found.is_ok_and(|h| !h.0.is_null());
    }
    false
}

/// 检查是否存在全局模态交互浮层处于可见状态（截图 / 长截图 / 非穿透标注画板 / 取窗器 / QuickLook）。
pub(crate) fn is_global_modal_overlay_visible() -> bool {
    let check_cls = |name: &str, require_interactive: bool| -> bool {
        let wname = to_wide_null(name);
        let mut cur: Option<HWND> = None;
        for _ in 0..32 {
            let next = unsafe {
                FindWindowExW(None, cur, PCWSTR(wname.as_ptr()), PCWSTR::null()).ok()
            };
            let Some(h) = next.filter(|h| !h.0.is_null()) else {
                break;
            };
            cur = Some(h);
            if !unsafe { IsWindowVisible(h) }.as_bool() {
                continue;
            }
            if require_interactive {
                let ex = unsafe { GetWindowLongPtrW(h, GWL_EXSTYLE) } as u32;
                if (ex & WS_EX_TRANSPARENT.0) != 0 {
                    continue;
                }
            }
            return true;
        }
        false
    };
    check_cls("Tools3000_CaptureOverlay", false)
        || check_cls("Tools3000_ScrollCaptureOverlay", false)
        || check_cls("Tools3000_ScreenAnnotatorOverlay", true)
        || check_cls("Tools3000_ScreenAnnotatorCanvas", true)
        || check_cls("Tools3000_ScreenWindowPicker", false)
        || check_cls("Tools3000_QuickLookNativeHost", false)
        || check_cls("Tools3000_QuickLookVideoHost", false)
        || check_cls("Tools3000_QuickLookPreviewHost", false)
}

type DwmGetWindowAttributeFn =
    unsafe extern "system" fn(HWND, u32, *mut c_void, u32) -> i32;

/// 惰性查询已加载的 `dwmapi.dll!DwmGetWindowAttribute`（冷启绝不主动预载 `dwmapi.dll`）。
fn resolve_dwm_get_window_attribute() -> Option<DwmGetWindowAttributeFn> {
    static FN_PTR: OnceLock<Option<DwmGetWindowAttributeFn>> = OnceLock::new();
    *FN_PTR.get_or_init(|| unsafe {
        let dll = to_wide_null("dwmapi.dll");
        let hmod = GetModuleHandleW(PCWSTR(dll.as_ptr())).ok()?;
        let proc = GetProcAddress(hmod, s!("DwmGetWindowAttribute"))?;
        Some(std::mem::transmute::<
            unsafe extern "system" fn() -> isize,
            DwmGetWindowAttributeFn,
        >(proc))
    })
}

/// 探测窗口是否被 DWM 隐藏（Win11 UWP/跨虚拟桌面隐形 Cloaked 窗口必须滤除，防止按键打入黑洞）。
pub(crate) fn is_window_cloaked(hwnd: HWND) -> bool {
    if hwnd.0.is_null() {
        return false;
    }
    let Some(dwm_get) = resolve_dwm_get_window_attribute() else {
        return false;
    };
    let mut cloaked: u32 = 0;
    let hr = unsafe {
        dwm_get(
            hwnd,
            DWMWA_CLOAKED_ID,
            (&mut cloaked as *mut u32).cast::<c_void>(),
            std::mem::size_of::<u32>() as u32,
        )
    };
    hr >= 0 && cloaked != 0
}

/// 探测当前进程是否以管理员权限运行（UAC 提权态）。
pub(crate) fn is_current_process_elevated() -> bool {
    let mut token = HANDLE::default();
    if unsafe { OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut token) }.is_err() {
        return false;
    }
    let mut elev = TOKEN_ELEVATION::default();
    let mut ret_len = 0u32;
    let ok = unsafe {
        GetTokenInformation(
            token,
            TokenElevation,
            Some((&mut elev as *mut TOKEN_ELEVATION).cast::<c_void>()),
            std::mem::size_of::<TOKEN_ELEVATION>() as u32,
            &mut ret_len,
        )
    }
    .is_ok();
    unsafe {
        let _ = CloseHandle(token);
    }
    ok && elev.TokenIsElevated != 0
}

/// 查询当前物理光标屏幕坐标。
pub(crate) fn get_cursor_pos_win32() -> (i32, i32) {
    let mut pt = POINT::default();
    if unsafe { GetCursorPos(&mut pt) }.is_ok() {
        (pt.x, pt.y)
    } else {
        (0, 0)
    }
}

/// 穿透自身手势透明浮层与 Win11 Cloaked 隐形窗后命中物理坐标下方真实顶层窗（零跨进程消息阻塞）。
pub(crate) fn window_from_point_skipping_gesture_overlay(x: i32, y: i32) -> Option<HWND> {
    let pt = POINT { x, y };
    let mut hit = unsafe { WindowFromPoint(pt) };
    if hit.0.is_null() || !unsafe { IsWindow(Some(hit)) }.as_bool() {
        return None;
    }
    let hit_cls = get_window_class_name(hit);
    let init_root = unsafe { GetAncestor(hit, GA_ROOT) };
    let init_root_cls = if !init_root.0.is_null() && init_root != hit {
        get_window_class_name(init_root)
    } else {
        String::new()
    };
    if is_gesture_pass_through_class_name(&hit_cls)
        || is_gesture_pass_through_class_name(&init_root_cls)
    {
        let mut cur = unsafe { GetTopWindow(None) }.ok();
        let mut guard = 0;
        while let Some(w) = cur.filter(|h| !h.0.is_null()) {
            if guard >= 512 {
                break;
            }
            guard += 1;
            if unsafe { IsWindowVisible(w) }.as_bool() && !is_window_cloaked(w) {
                let ex = unsafe { GetWindowLongPtrW(w, GWL_EXSTYLE) } as u32;
                let is_click_through =
                    (ex & WS_EX_LAYERED.0) != 0 && (ex & WS_EX_TRANSPARENT.0) != 0;
                if !is_click_through {
                    let mut rc = RECT::default();
                    if unsafe { GetWindowRect(w, &mut rc) }.is_ok()
                        && x >= rc.left
                        && x < rc.right
                        && y >= rc.top
                        && y < rc.bottom
                    {
                        let c = get_window_class_name(w);
                        if !c.is_empty() && !is_gesture_pass_through_class_name(&c) {
                            hit = w;
                            break;
                        }
                    }
                }
            }
            cur = unsafe { GetWindow(w, GW_HWNDNEXT) }.ok();
        }
    }
    let root = unsafe { GetAncestor(hit, GA_ROOT) };
    let chosen = if !root.0.is_null() && unsafe { IsWindow(Some(root)) }.as_bool() {
        root
    } else {
        hit
    };
    Some(chosen)
}

/// 单次低开销分类光标下目标窗口（供 `WH_MOUSE_LL` 仅在按键按下瞬间调用，1000Hz Move 绝不调用）。
pub(crate) fn classify_gesture_hook_point(x: i32, y: i32) -> GestureHookPointClass {
    let mut out = GestureHookPointClass::default();
    if is_global_modal_overlay_visible() {
        out.is_exempt_overlay = true;
        return out;
    }
    let pt = POINT { x, y };
    let mut hit = unsafe { WindowFromPoint(pt) };
    if hit.0.is_null() || !unsafe { IsWindow(Some(hit)) }.as_bool() {
        return out;
    }
    let hit_cls = get_window_class_name(hit);
    if is_gesture_pass_through_class_name(&hit_cls)
        && let Some(real_w) = window_from_point_skipping_gesture_overlay(x, y)
    {
        hit = real_w;
    }

    let mut classify_single = |w: HWND, check_desktop: bool| {
        if w.0.is_null() || !unsafe { IsWindow(Some(w)) }.as_bool() {
            return;
        }
        let cls = get_window_class_name(w);
        if cls.is_empty() {
            return;
        }
        if is_gesture_exempt_interactive_class_name(&cls) {
            out.is_exempt_overlay = true;
        }
        if is_system_transient_shell_menu_class_name(&cls) {
            out.is_transient_shell_menu = true;
        }
        if is_taskbar_host_class_name(&cls) {
            out.is_taskbar_host = true;
        }
        if check_desktop && !out.is_desktop_host && is_desktop_host_window(w, &cls) {
            out.is_desktop_host = true;
        }
    };

    classify_single(hit, true);
    let root = unsafe { GetAncestor(hit, GA_ROOT) };
    let chosen_root = if !root.0.is_null() && unsafe { IsWindow(Some(root)) }.as_bool() {
        root
    } else {
        hit
    };
    out.root_hwnd = chosen_root.0 as usize;
    if chosen_root != hit {
        classify_single(chosen_root, true);
    }
    let owner = unsafe { GetAncestor(hit, GA_ROOTOWNER) };
    if !owner.0.is_null() && owner != hit && owner != chosen_root {
        classify_single(owner, false);
    }
    out
}

/// 探测指定物理坐标所在显示器的物理有效 DPI 缩放比例 (`1.0..=4.0`)。
///
/// 严禁使用 `GetDpiForWindow(WindowFromPoint)`：老旧 DPI-Unaware 窗口在 200% 副屏会欺骗返回 96 DPI。
pub(crate) fn detect_dpi_scale_at_point(x: i32, y: i32) -> f64 {
    let hmon = unsafe { MonitorFromPoint(POINT { x, y }, MONITOR_DEFAULTTONEAREST) };
    if !hmon.is_null()
        && let Some(get_dpi_for_mon) = resolve_get_dpi_for_monitor()
    {
        let mut dpi_x: u32 = 0;
        let mut dpi_y: u32 = 0;
        // dpi-ssot: 手势物理坐标跨屏缩放探测（规避 DPI-Unaware 窗口欺骗，直采物理显示器 EFFECTIVE_DPI）
        let hr = unsafe { get_dpi_for_mon(hmon, MDT_EFFECTIVE_DPI, &mut dpi_x, &mut dpi_y) };
        if hr >= 0 && dpi_x >= 96 {
            return (f64::from(dpi_x) / 96.0).clamp(1.0, 4.0);
        }
    }
    1.0
}

/// 检测坐标是否位于所属显示器极边 4dp 容差带内。
pub(crate) fn detect_screen_edge_zone_at_point(x: i32, y: i32, tolerance_dp: i32) -> ScreenEdgeZone {
    let hmon = unsafe { MonitorFromPoint(POINT { x, y }, MONITOR_DEFAULTTONEAREST) };
    if hmon.is_null() {
        return ScreenEdgeZone::None;
    }
    let mut mi = MonitorInfoW {
        cb_size: std::mem::size_of::<MonitorInfoW>() as u32,
        rc_monitor: RECT::default(),
        rc_work: RECT::default(),
        dw_flags: 0,
    };
    if !unsafe { GetMonitorInfoW(hmon, (&mut mi as *mut MonitorInfoW).cast()) }.as_bool() {
        return ScreenEdgeZone::None;
    }
    let scale = detect_dpi_scale_at_point(x, y);
    let tol = ((f64::from(tolerance_dp.max(2)) * scale).round() as i32).max(2);
    let rc = mi.rc_monitor;
    if y <= rc.top + tol {
        return ScreenEdgeZone::Top;
    }
    if y >= rc.bottom - 1 - tol {
        return ScreenEdgeZone::Bottom;
    }
    if x <= rc.left + tol {
        return ScreenEdgeZone::Left;
    }
    if x >= rc.right - 1 - tol {
        return ScreenEdgeZone::Right;
    }
    ScreenEdgeZone::None
}

/// 探测窗口是否属于全屏独占或游戏进程（1:1 复接 `t3k_system::game_policy` 四重正交策略 + 无边框铺满屏）：
/// 1. 硬排除平台启动器/工具（Steam/Epic/WeGame）与系统桌面/任务栏；
/// 2. 命中显式游戏进程名 / 游戏库目录 / 窗口化游戏专用类名 / `ClipCursor` 鼠标限位即判定为游戏（含窗口化经典与反作弊游戏）；
/// 3. 否则对非生产力工具包窗检查是否无标题栏铺满所属物理显示器。
pub(crate) fn is_window_fullscreen_game_or_exclusive(
    hwnd: HWND,
    cls: &str,
    exe_full_path: &str,
) -> bool {
    if hwnd.0.is_null() || !unsafe { IsWindowVisible(hwnd) }.as_bool() {
        return false;
    }
    if is_taskbar_host_class_name(cls) || is_desktop_host_window(hwnd, cls) {
        return false;
    }

    let mut wrc = RECT::default();
    let has_wrc = unsafe { GetWindowRect(hwnd, &mut wrc) }.is_ok();
    let style = unsafe { GetWindowLongPtrW(hwnd, GWL_STYLE) } as u32;
    let has_caption = (style & WS_CAPTION.0) == WS_CAPTION.0;
    let is_popup_or_borderless = (style & WS_POPUP.0) != 0 || !has_caption;

    let mut covers_monitor = false;
    if has_wrc {
        let hmon = unsafe { MonitorFromWindow(hwnd, MONITOR_DEFAULTTONEAREST) };
        if !hmon.is_null() {
            let mut mi = MonitorInfoW {
                cb_size: std::mem::size_of::<MonitorInfoW>() as u32,
                rc_monitor: RECT::default(),
                rc_work: RECT::default(),
                dw_flags: 0,
            };
            if unsafe { GetMonitorInfoW(hmon, (&mut mi as *mut MonitorInfoW).cast()) }.as_bool() {
                let mrc = mi.rc_monitor;
                covers_monitor = wrc.left <= mrc.left + 1
                    && wrc.top <= mrc.top + 1
                    && wrc.right >= mrc.right - 1
                    && wrc.bottom >= mrc.bottom - 1;
            }
        }
    }
    let is_borderless_fullscreen = is_popup_or_borderless && covers_monitor;

    // 仅在前台窗口与当前探测窗口一致时才采集 GetClipCursor，避免后台非活跃窗口误命中
    let fg = unsafe { GetForegroundWindow() };
    let clip_rect = if has_wrc && fg == hwnd {
        let mut crc = RECT::default();
        if unsafe { GetClipCursor(&mut crc) }.is_ok() {
            Some(GameRectPx {
                left: crc.left,
                top: crc.top,
                right: crc.right,
                bottom: crc.bottom,
            })
        } else {
            None
        }
    } else {
        None
    };
    let vdesk = unsafe {
        let vx = GetSystemMetrics(SM_XVIRTUALSCREEN);
        let vy = GetSystemMetrics(SM_YVIRTUALSCREEN);
        let vw = GetSystemMetrics(SM_CXVIRTUALSCREEN);
        let vh = GetSystemMetrics(SM_CYVIRTUALSCREEN);
        (vw > 0 && vh > 0).then_some(GameRectPx {
            left: vx,
            top: vy,
            right: vx + vw,
            bottom: vy + vh,
        })
    };
    let win_rect_px = has_wrc.then_some(GameRectPx {
        left: wrc.left,
        top: wrc.top,
        right: wrc.right,
        bottom: wrc.bottom,
    });

    let reason = evaluate_game_runtime_policy(&GameDetectionInput {
        exe_path: exe_full_path,
        window_class: cls,
        loaded_modules: &[],
        clip_rect,
        virtual_desktop_rect: vdesk,
        window_rect: win_rect_px,
        is_d3d_exclusive_fullscreen: is_borderless_fullscreen,
    });
    match reason {
        GameMatchReason::ExplicitProcessList
        | GameMatchReason::GameLibraryPath
        | GameMatchReason::DedicatedWindowClass
        | GameMatchReason::DedicatedRuntimeModule
        | GameMatchReason::ClipCursorConfined => return true,
        GameMatchReason::ExcludedLauncherOrUtility => return false,
        GameMatchReason::NotGame => {}
    }

    if is_productivity_toolkit_class_name(cls) {
        return false;
    }
    is_borderless_fullscreen
}

/// 探测目标窗口是否运行在比当前宿主更高的完整性级别（UIPI 盲区，含内核反作弊/PPL `ERROR_ACCESS_DENIED`）。
///
/// 严禁在 `WH_MOUSE_LL` 按下回调里调用！仅在后台看门狗/上下文线程调用。
pub(crate) fn is_window_higher_integrity(hwnd: HWND) -> bool {
    if hwnd.0.is_null() {
        return false;
    }
    let mut pid = 0u32;
    unsafe {
        let _ = GetWindowThreadProcessId(hwnd, Some(&mut pid));
    }
    if pid == 0 || pid == std::process::id() {
        return false;
    }
    if is_current_process_elevated_cached() {
        return false;
    }
    // `QUERY_LIMITED` 返回 ERROR_ACCESS_DENIED(5) 多见于反作弊/PPL/高权限保护进程，按高完整性处理
    let h_lim = match unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid) } {
        Ok(h) => h,
        Err(err) => {
            return err.code().0 as u32 == 0x8007_0005;
        }
    };
    unsafe {
        let _ = CloseHandle(h_lim);
    }
    let Ok(h_full) = (unsafe { OpenProcess(PROCESS_QUERY_INFORMATION, false, pid) }) else {
        return true;
    };
    let mut h_tok = HANDLE::default();
    let tok_ok = unsafe { OpenProcessToken(h_full, TOKEN_QUERY, &mut h_tok) }.is_ok();
    unsafe {
        let _ = CloseHandle(h_full);
    }
    if !tok_ok {
        return true;
    }
    let mut elev = TOKEN_ELEVATION::default();
    let mut ret_len = 0u32;
    let info_ok = unsafe {
        GetTokenInformation(
            h_tok,
            TokenElevation,
            Some((&mut elev as *mut TOKEN_ELEVATION).cast()),
            std::mem::size_of::<TOKEN_ELEVATION>() as u32,
            &mut ret_len,
        )
    }
    .is_ok();
    unsafe {
        let _ = CloseHandle(h_tok);
    }
    info_ok && elev.TokenIsElevated != 0
}

/// 同时检查前台窗口与当前物理光标下窗口是否处于高完整性 UIPI 盲区（1:1 对齐 `v1.7.25` `GestureEngine.cpp:3153`）。
pub(crate) fn is_point_or_foreground_higher_integrity(pt: TrackPoint) -> bool {
    let fg = unsafe { GetForegroundWindow() };
    if !fg.0.is_null() && is_window_higher_integrity(fg) {
        return true;
    }
    if let Some(under) = window_from_point_skipping_gesture_overlay(pt.x, pt.y)
        && under != fg
        && is_window_higher_integrity(under)
    {
        return true;
    }
    false
}

/// 读取系统真实双击时间与容差半径（`GetDoubleClickTime` + `SM_CXDOUBLECLK`/`SM_CYDOUBLECLK`）。
pub(crate) fn query_system_double_click_threshold() -> DoubleClickThreshold {
    let ms = unsafe { GetDoubleClickTime() };
    let dx = unsafe { GetSystemMetrics(SM_CXDOUBLECLK) };
    let dy = unsafe { GetSystemMetrics(SM_CYDOUBLECLK) };
    DoubleClickThreshold {
        max_interval_ms: if ms == 0 { 500 } else { i64::from(ms) },
        max_delta_x: (dx / 2).max(4),
        max_delta_y: (dy / 2).max(4),
    }
}

/// Fail-Closed 探测物理坐标 `(x, y)` 是否命中桌面或任务栏空白处（供 `#499` `LDBL` 空白处双击预设调用）。
///
/// 仅依赖轻量 Win32 窗口父链与跨 PID 校验，绝不误触第三方任务栏嵌入控件（TrafficMonitor/EverythingToolbar）、
/// 开始按钮、系统托盘图标、编辑框或上下文菜单。
pub(crate) fn probe_empty_space_double_click_target(x: i32, y: i32) -> EmptySpaceHitTarget {
    if is_global_modal_overlay_visible() {
        return EmptySpaceHitTarget::None;
    }
    let pt = POINT { x, y };
    let hit = unsafe { WindowFromPoint(pt) };
    if hit.0.is_null() || !unsafe { IsWindow(Some(hit)) }.as_bool() {
        return EmptySpaceHitTarget::None;
    }
    let hit_cls = get_window_class_name(hit);
    if hit_cls.is_empty() || is_gesture_pass_through_class_name(&hit_cls) {
        return EmptySpaceHitTarget::None;
    }
    let mut hit_pid = 0u32;
    unsafe {
        let _ = GetWindowThreadProcessId(hit, Some(&mut hit_pid));
    }

    let mut ancestors: Vec<String> = Vec::with_capacity(8);
    let mut cur = hit;
    let mut root = hit;
    for _ in 0..16 {
        let parent = unsafe { GetParent(cur) }.unwrap_or_default();
        if parent.0.is_null() || parent == cur {
            break;
        }
        ancestors.push(get_window_class_name(parent));
        root = parent;
        cur = parent;
    }
    let mut root_pid = 0u32;
    unsafe {
        let _ = GetWindowThreadProcessId(root, Some(&mut root_pid));
    }
    let anc_refs: Vec<&str> = ancestors.iter().map(String::as_str).collect();
    let root_cls = anc_refs.last().copied().unwrap_or(hit_cls.as_str());

    if is_taskbar_candidate_window_chain(&hit_cls, &anc_refs, hit_pid, root_pid) {
        // 仅允许直接命中任务栏容器壳本体或非按钮/非图标类子窗
        if matches!(
            hit_cls.as_str(),
            "Shell_TrayWnd" | "Shell_SecondaryTrayWnd" | "ReBarWindow32" | "MSTaskSwWClass"
        ) {
            return EmptySpaceHitTarget::Taskbar;
        }
        return EmptySpaceHitTarget::None;
    }

    let root_has_def_view = is_desktop_host_window(root, root_cls);
    if is_desktop_candidate_window_chain(&hit_cls, &anc_refs, root_has_def_view, hit_pid, root_pid)
    {
        // SysListView32 需通过 MSAA `AccessibleObjectFromPoint` (延迟加载 oleacc.dll) 排除桌面图标项，Fail-Closed 保底
        if hit_cls == "SysListView32" {
            if is_desktop_listview_empty_at_point(x, y) {
                return EmptySpaceHitTarget::Desktop;
            }
            return EmptySpaceHitTarget::None;
        }
        return EmptySpaceHitTarget::Desktop;
    }
    EmptySpaceHitTarget::None
}

/// 惰性延迟加载 `oleacc.dll!AccessibleObjectFromPoint` 校验桌面 `SysListView32` 指定点是否为空白区（非图标）。
/// 严禁在冷启加载 `oleacc.dll`；若探测不可用则按 Fail-Closed 返回 `false`（绝不误触桌面图标）。
fn is_desktop_listview_empty_at_point(x: i32, y: i32) -> bool {
    use windows::Win32::System::Variant::VARIANT;
    use windows::Win32::UI::Accessibility::IAccessible;
    type AccessibleObjectFromPointFn =
        unsafe extern "system" fn(POINT, *mut *mut c_void, *mut VARIANT) -> i32;

    static FN_PTR: OnceLock<Option<AccessibleObjectFromPointFn>> = OnceLock::new();
    let Some(fn_ptr) = *FN_PTR.get_or_init(|| unsafe {
        let dll = to_wide_null("oleacc.dll");
        let hmod = LoadLibraryExW(
            PCWSTR(dll.as_ptr()),
            None,
            LOAD_LIBRARY_SEARCH_SYSTEM32,
        )
        .ok()?;
        let proc = GetProcAddress(hmod, s!("AccessibleObjectFromPoint"))?;
        Some(std::mem::transmute::<
            unsafe extern "system" fn() -> isize,
            AccessibleObjectFromPointFn,
        >(proc))
    }) else {
        return false;
    };

    let mut acc_raw: *mut c_void = std::ptr::null_mut();
    let mut var_child = VARIANT::default();
    let hr = unsafe { fn_ptr(POINT { x, y }, &mut acc_raw, &mut var_child) };
    if hr < 0 || acc_raw.is_null() {
        return false;
    }
    let acc: IAccessible = unsafe { std::mem::transmute(acc_raw) };
    let child_id = unsafe { var_child.Anonymous.Anonymous.Anonymous.lVal };
    let is_child_self = child_id == 0; // CHILDID_SELF
    let role_var = unsafe { acc.get_accRole(&var_child) }.ok();
    let role = role_var
        .as_ref()
        .map(|v| unsafe { v.Anonymous.Anonymous.Anonymous.lVal })
        .unwrap_or(0);
    t3k_gesture::double_click::is_desktop_empty_space_msaa_hit(
        &t3k_gesture::MsaaDesktopSnapshot {
            query_succeeded: true,
            is_child_self,
            role,
        },
    )
}

fn is_current_process_elevated_cached() -> bool {
    static ELEVATED: OnceLock<bool> = OnceLock::new();
    *ELEVATED.get_or_init(|| unsafe {
        let mut h_tok = HANDLE::default();
        if OpenProcessToken(
            windows::Win32::System::Threading::GetCurrentProcess(),
            TOKEN_QUERY,
            &mut h_tok,
        )
        .is_err()
        {
            return false;
        }
        let mut elev = TOKEN_ELEVATION::default();
        let mut ret_len = 0u32;
        let ok = GetTokenInformation(
            h_tok,
            TokenElevation,
            Some((&mut elev as *mut TOKEN_ELEVATION).cast()),
            std::mem::size_of::<TOKEN_ELEVATION>() as u32,
            &mut ret_len,
        )
        .is_ok();
        let _ = CloseHandle(h_tok);
        ok && elev.TokenIsElevated != 0
    })
}

/// 采集指定窗口的 `WindowScopeContext` 与窗口/客户区矩形（后台线程专用）。
pub(crate) fn probe_window_scope_context(hwnd: HWND) -> (WindowScopeContext, ScreenRect, ScreenRect) {
    if hwnd.0.is_null() || !unsafe { IsWindow(Some(hwnd)) }.as_bool() {
        return (
            WindowScopeContext::default(),
            ScreenRect::default(),
            ScreenRect::default(),
        );
    }
    let root = unsafe { GetAncestor(hwnd, GA_ROOT) };
    let target = if !root.0.is_null() && unsafe { IsWindow(Some(root)) }.as_bool() {
        root
    } else {
        hwnd
    };
    let cls = get_window_class_name(target);
    let exe_full = get_process_full_path_from_window(target);
    let exe = exe_full
        .rsplit(['\\', '/'])
        .next()
        .unwrap_or("")
        .to_string();
    let title = get_window_title(target);
    let is_tb = is_taskbar_host_class_name(&cls);
    let is_desk = is_desktop_host_window(target, &cls);
    let is_fs_game = is_window_fullscreen_game_or_exclusive(target, &cls, &exe_full);

    let mut wrc = RECT::default();
    let win_rect = if unsafe { GetWindowRect(target, &mut wrc) }.is_ok() {
        ScreenRect::new(wrc.left, wrc.top, wrc.right, wrc.bottom)
    } else {
        ScreenRect::default()
    };

    let mut crc = RECT::default();
    let client_rect = if unsafe { GetClientRect(target, &mut crc) }.is_ok()
        && crc.right > crc.left
        && crc.bottom > crc.top
    {
        let mut tl = POINT {
            x: crc.left,
            y: crc.top,
        };
        let mut br = POINT {
            x: crc.right,
            y: crc.bottom,
        };
        if unsafe { ClientToScreen(target, &mut tl) } != 0
            && unsafe { ClientToScreen(target, &mut br) } != 0
        {
            ScreenRect::new(tl.x, tl.y, br.x, br.y)
        } else {
            win_rect
        }
    } else {
        win_rect
    };

    let ctx = WindowScopeContext {
        hwnd: target.0 as usize,
        process_name: exe,
        class_name: cls,
        window_title: title,
        is_desktop: is_desk,
        is_taskbar: is_tb,
        is_fullscreen_or_game: is_fs_game,
    };
    (ctx, win_rect, client_rect)
}

/// 读取当前修饰键掩码（在 `GestureDispatchWorker` 后台线程中调用）。
pub(crate) fn query_live_gesture_modifiers() -> u8 {
    let mut mods = 0u8;
    unsafe {
        if (GetAsyncKeyState(0x11) as u16 & 0x8000) != 0 {
            mods |= MOUSE_MOD_CTRL;
        }
        if (GetAsyncKeyState(0x12) as u16 & 0x8000) != 0 {
            mods |= MOUSE_MOD_ALT;
        }
        if (GetAsyncKeyState(0x10) as u16 & 0x8000) != 0 {
            mods |= MOUSE_MOD_SHIFT;
        }
    }
    mods
}

/// 原版 `WH_MOUSE_LL` 钩子热路径平台探针实现。
pub(crate) struct Win32HookPlatformProbe {
    wake_event_raw: usize,
}

impl Win32HookPlatformProbe {
    pub(crate) const fn new(wake_event_raw: usize) -> Self {
        Self { wake_event_raw }
    }
}

impl HookPlatformProbe for Win32HookPlatformProbe {
    fn classify_point(&self, x: i32, y: i32) -> GestureHookPointClass {
        classify_gesture_hook_point(x, y)
    }

    fn detect_screen_edge(&self, x: i32, y: i32) -> ScreenEdgeZone {
        detect_screen_edge_zone_at_point(x, y, 4)
    }

    fn is_bypass_modifier_pressed(&self, modifier: GestureBypassModifier) -> bool {
        let down = |vk: i32| -> bool { (unsafe { GetAsyncKeyState(vk) } as u16 & 0x8000) != 0 };
        match modifier {
            GestureBypassModifier::None => false,
            GestureBypassModifier::Ctrl => down(0x11),
            GestureBypassModifier::Alt => down(0x12),
            GestureBypassModifier::Shift => down(0x10),
            GestureBypassModifier::Win => down(0x5B) || down(0x5C),
        }
    }

    fn is_logical_left_button_physically_down(&self) -> bool {
        let vk = if unsafe { GetSystemMetrics(SM_SWAPBUTTON) } != 0 {
            0x02 // VK_RBUTTON
        } else {
            0x01 // VK_LBUTTON
        };
        (unsafe { GetAsyncKeyState(vk) } as u16 & 0x8000) != 0
    }

    fn is_vk_physically_down(&self, vk: u16) -> bool {
        (unsafe { GetAsyncKeyState(i32::from(vk)) } as u16 & 0x8000) != 0
    }

    fn notify_worker(&self) {
        if self.wake_event_raw != 0 {
            unsafe {
                let _ = SetEvent(HANDLE(self.wake_event_raw as *mut c_void));
            }
        }
    }
}

fn build_mouse_reinject_pair(trigger: MouseEventType) -> Option<([INPUT; 2], &'static str)> {
    let (down_flag, up_flag, data, label) = match trigger {
        MouseEventType::RightDown | MouseEventType::RightUp => {
            (MOUSEEVENTF_RIGHTDOWN, MOUSEEVENTF_RIGHTUP, 0, "右")
        }
        MouseEventType::MiddleDown | MouseEventType::MiddleUp => {
            (MOUSEEVENTF_MIDDLEDOWN, MOUSEEVENTF_MIDDLEUP, 0, "中")
        }
        MouseEventType::X1Down | MouseEventType::X1Up => {
            (MOUSEEVENTF_XDOWN, MOUSEEVENTF_XUP, XBUTTON1_DATA, "侧键1")
        }
        MouseEventType::X2Down | MouseEventType::X2Up => {
            (MOUSEEVENTF_XDOWN, MOUSEEVENTF_XUP, XBUTTON2_DATA, "侧键2")
        }
        _ => return None,
    };
    let mk = |flags| INPUT {
        r#type: INPUT_MOUSE,
        Anonymous: INPUT_0 {
            mi: MOUSEINPUT {
                dx: 0,
                dy: 0,
                mouseData: data,
                dwFlags: flags,
                time: 0,
                dwExtraInfo: TAG_INTERNAL_MOUSE,
            },
        },
    };
    Some(([mk(down_flag), mk(up_flag)], label))
}

/// 原版两阶段真实按压节奏回放 (`DOWN -> 10ms -> UP`) + `#331` SendInput 拦截熔断自愈！
///
/// 彻底解决 Windows 11 XAML / WinUI 3 InputSite 丢弃 0ms 同帧合并 `SendInput(2)` 的问题，
/// 并在杀软/驱动连续 2 次拦截时自动切回 0ms 原生右键并通知用户，永不瘫痪！
pub(crate) fn reinject_trigger_click_staged<F>(
    trigger: MouseEventType,
    guard: &ReinjectFailureGuard,
    hook_filter: &GestureHookFilter,
    now_ms: u64,
    on_toast: F,
) where
    F: FnOnce(&str),
{
    let Some((pair, label)) = build_mouse_reinject_pair(trigger) else {
        return;
    };
    let sz = std::mem::size_of::<INPUT>() as i32;
    let sent_down = unsafe { SendInput(&pair[0..1], sz) };
    if sent_down != 1 {
        handle_reinject_failure(trigger, label, sent_down, guard, hook_filter, now_ms, on_toast);
        return;
    }
    std::thread::sleep(Duration::from_millis(u64::from(REINJECT_CLICK_HOLD_MS)));
    let sent_up = unsafe { SendInput(&pair[1..2], sz) };
    if sent_up != 1 {
        handle_reinject_failure(trigger, label, sent_up, guard, hook_filter, now_ms, on_toast);
        return;
    }
    guard.record_success(trigger);
}

fn handle_reinject_failure<F>(
    trigger: MouseEventType,
    label: &str,
    sent: u32,
    guard: &ReinjectFailureGuard,
    hook_filter: &GestureHookFilter,
    now_ms: u64,
    on_toast: F,
) where
    F: FnOnce(&str),
{
    t3k_error!("补发{}键点击失败: sent={}", label, sent);
    let outcome = guard.record_failure(trigger, now_ms);
    if outcome.tripped_now {
        hook_filter.set_reinject_blocked_button_mask(outcome.tripped_mask);
        t3k_warn!(
            "检测到系统安全软件或驱动持续拦截鼠标模拟输入，已自动恢复该键原生直通: mask=0x{:08X}",
            outcome.tripped_mask
        );
    }
    if outcome.should_notify_toast {
        on_toast("检测到系统安全软件或驱动拦截了鼠标模拟输入，已自动恢复原生右键。请将 Tools3000 加入白名单后在手势设置中重新开启。");
    }
}

/// 起始静止超时 / 异步命中黑名单时补发原生按下（若物理按键已松开则自动补齐成对 DOWN+UP，杜绝孤立 DOWN 粘滞）。
pub(crate) fn reinject_trigger_down_only_guarded(
    trigger: MouseEventType,
    hw_was_pressed: bool,
    hook_filter: &GestureHookFilter,
) {
    let Some((pair, _)) = build_mouse_reinject_pair(trigger) else {
        return;
    };
    let swapped = unsafe { GetSystemMetrics(SM_SWAPBUTTON) } != 0;
    let vk = match trigger {
        MouseEventType::RightDown => {
            if swapped {
                0x01 // 左手鼠标互换后逻辑右键对应物理左键 VK_LBUTTON
            } else {
                0x02 // VK_RBUTTON
            }
        }
        MouseEventType::MiddleDown => 0x04,
        MouseEventType::X1Down => 0x05,
        MouseEventType::X2Down => 0x06,
        _ => 0,
    };
    let async_down = vk != 0 && (unsafe { GetAsyncKeyState(vk) } as u16 & 0x8000) != 0;
    let still_held =
        hw_was_pressed || hook_filter.is_hardware_button_pressed(trigger) || async_down;
    let sz = std::mem::size_of::<INPUT>() as i32;
    unsafe {
        if still_held {
            let _ = SendInput(&pair[0..1], sz);
        } else {
            let _ = SendInput(&pair, sz);
        }
    }
}

/// 释放物理 `Alt` 前先注入中立 `VK_F24` 脉冲，彻底阻断 Windows 激活 `SC_KEYMENU` 菜单模态死锁。
pub(crate) fn ensure_alt_released_neutralized() {
    let alt_down = (unsafe { GetAsyncKeyState(0x12) } as u16 & 0x8000) != 0;
    if !alt_down {
        return;
    }
    let mk_kb = |vk: u16, up: bool| INPUT {
        r#type: INPUT_KEYBOARD,
        Anonymous: INPUT_0 {
            ki: KEYBDINPUT {
                wVk: VIRTUAL_KEY(vk),
                wScan: 0,
                dwFlags: if up { KEYEVENTF_KEYUP } else { Default::default() },
                time: 0,
                dwExtraInfo: TAG_INTERNAL_KB,
            },
        },
    };
    let seq = [
        mk_kb(VK_F24_U16, false),
        mk_kb(VK_F24_U16, true),
        mk_kb(0xA4, true), // VK_LMENU
        mk_kb(0xA5, true), // VK_RMENU
    ];
    unsafe {
        let _ = SendInput(&seq, std::mem::size_of::<INPUT>() as i32);
    }
}

#[inline]
fn is_extended_vk_win32(vk: u16) -> bool {
    matches!(
        vk,
        0x21..=0x28 | 0x2C..=0x2E | 0x5B..=0x5D | 0x6F | 0x90 | 0xA3 | 0xA5
    )
}

#[inline]
fn mk_internal_kb_input(vk: u16, up: bool, ext: bool) -> INPUT {
    let scan = unsafe { MapVirtualKeyW(u32::from(vk), MAPVK_VK_TO_VSC) } as u16;
    let mut flags = Default::default();
    if up {
        flags |= KEYEVENTF_KEYUP;
    }
    if ext || is_extended_vk_win32(vk) {
        flags |= KEYEVENTF_EXTENDEDKEY;
    }
    INPUT {
        r#type: INPUT_KEYBOARD,
        Anonymous: INPUT_0 {
            ki: KEYBDINPUT {
                wVk: VIRTUAL_KEY(vk),
                wScan: scan,
                dwFlags: flags,
                time: 0,
                dwExtraInfo: TAG_INTERNAL_KB,
            },
        },
    }
}

fn send_f24_unlock_pulse() {
    let pulse = [
        mk_internal_kb_input(VK_F24_U16, false, false),
        mk_internal_kb_input(VK_F24_U16, true, false),
    ];
    unsafe {
        let _ = SendInput(&pulse, std::mem::size_of::<INPUT>() as i32);
    }
}

/// RAII 线程输入队列临时挂接守卫（确保离开作用域必定解绑，绝不泄露输入队列关联）。
struct ScopedThreadInputAttach {
    from_tid: u32,
    to_tid: u32,
    attached: bool,
}

impl ScopedThreadInputAttach {
    fn try_attach(from_tid: u32, to_tid: u32) -> Self {
        let attached = if from_tid != 0 && to_tid != 0 && from_tid != to_tid {
            unsafe { AttachThreadInput(from_tid, to_tid, true) }.as_bool()
        } else {
            false
        };
        Self {
            from_tid,
            to_tid,
            attached,
        }
    }
}

impl Drop for ScopedThreadInputAttach {
    fn drop(&mut self) {
        if self.attached {
            unsafe {
                let _ = AttachThreadInput(self.from_tid, self.to_tid, false);
            }
        }
    }
}

/// 1:1 复刻 `v1.7.25` 跨进程前景激活协议：
/// `AllowSetForegroundWindow(ASFW_ANY)` + `LockSetForegroundWindow(LSFW_UNLOCK)` +
/// `AttachThreadInput` RAII + `SW_RESTORE`/`BringWindowToTop`/`SetForegroundWindow` +
/// `VK_F24` 解锁脉冲 + `<=80ms` 轮询确认。
pub(crate) fn activate_target_window(target_hwnd: HWND, allow_wait: bool) -> bool {
    if target_hwnd.0.is_null() || !unsafe { IsWindow(Some(target_hwnd)) }.as_bool() {
        return false;
    }
    let root = {
        let r = unsafe { GetAncestor(target_hwnd, GA_ROOT) };
        if !r.0.is_null() && unsafe { IsWindow(Some(r)) }.as_bool() {
            r
        } else {
            target_hwnd
        }
    };
    if unsafe { GetForegroundWindow() } == root {
        return true;
    }

    let cls = get_window_class_name(root);
    if is_system_desktop_or_shell_class_name(&cls) {
        return false;
    }

    unsafe {
        if IsIconic(root).as_bool() {
            let _ = ShowWindow(root, SW_RESTORE);
        }
        let _ = AllowSetForegroundWindow(ASFW_ANY);
        let _ = LockSetForegroundWindow(LSFW_UNLOCK);
    }

    let fg = unsafe { GetForegroundWindow() };
    let cur_tid = unsafe { GetCurrentThreadId() };
    let fg_tid = if fg.0.is_null() {
        0
    } else {
        unsafe { GetWindowThreadProcessId(fg, None) }
    };
    let target_tid = unsafe { GetWindowThreadProcessId(root, None) };

    {
        let _attach_fg = ScopedThreadInputAttach::try_attach(cur_tid, fg_tid);
        let _attach_target = ScopedThreadInputAttach::try_attach(cur_tid, target_tid);
        unsafe {
            let _ = BringWindowToTop(root);
            let _ = SetForegroundWindow(root);
        }
    }

    if unsafe { GetForegroundWindow() } == root {
        return true;
    }

    // 首次被 Windows 前景锁拒绝时注入无害 VK_F24 脉冲解锁并二次激活
    send_f24_unlock_pulse();
    unsafe {
        let _ = AllowSetForegroundWindow(ASFW_ANY);
        let _ = BringWindowToTop(root);
        let _ = SetForegroundWindow(root);
    }

    if !allow_wait {
        return unsafe { GetForegroundWindow() } == root;
    }
    let deadline = std::time::Instant::now() + Duration::from_millis(ACTIVATE_WAIT_TIMEOUT_MS);
    while std::time::Instant::now() < deadline {
        if unsafe { GetForegroundWindow() } == root {
            return true;
        }
        std::thread::sleep(Duration::from_millis(8));
    }
    (unsafe { GetForegroundWindow() }) == root
}

/// 若物理键盘上存在与目标组合键冲突的修饰键被按住，有界等待 `<=120ms` 放开后定向清粘滞，
/// 释放 Alt 前必插 `VK_F24` 抑制 `SC_KEYMENU` 抢焦。
fn clean_conflicting_modifiers(target_mods: u8) {
    let is_down = |vk: i32| (unsafe { GetAsyncKeyState(vk) } as u16 & 0x8000) != 0;
    let check_conflict = || -> (bool, bool, bool, bool) {
        let ctrl = (target_mods & MOUSE_MOD_CTRL) == 0 && (is_down(0xA2) || is_down(0xA3));
        let alt = (target_mods & MOUSE_MOD_ALT) == 0 && (is_down(0xA4) || is_down(0xA5));
        let shift = (target_mods & MOUSE_MOD_SHIFT) == 0 && (is_down(0xA0) || is_down(0xA1));
        let win = (target_mods & MOUSE_MOD_WIN) == 0 && (is_down(0x5B) || is_down(0x5C));
        (ctrl, alt, shift, win)
    };

    let deadline = std::time::Instant::now() + Duration::from_millis(CONFLICT_MOD_WAIT_TIMEOUT_MS);
    loop {
        let (c, a, s, w) = check_conflict();
        if !c && !a && !s && !w {
            return;
        }
        if std::time::Instant::now() >= deadline {
            let mut release = Vec::with_capacity(12);
            if a {
                // 释放 Alt 前必发 VK_F24 阻止目标窗触发菜单栏抢焦 (SC_KEYMENU)
                release.push(mk_internal_kb_input(VK_F24_U16, false, false));
                release.push(mk_internal_kb_input(VK_F24_U16, true, false));
                release.push(mk_internal_kb_input(0xA4, true, false));
                release.push(mk_internal_kb_input(0xA5, true, true));
            }
            if c {
                release.push(mk_internal_kb_input(0xA2, true, false));
                release.push(mk_internal_kb_input(0xA3, true, true));
            }
            if s {
                release.push(mk_internal_kb_input(0xA0, true, false));
                release.push(mk_internal_kb_input(0xA1, true, false));
            }
            if w {
                release.push(mk_internal_kb_input(0x5B, true, true));
                release.push(mk_internal_kb_input(0x5C, true, true));
            }
            if !release.is_empty() {
                unsafe {
                    let _ = SendInput(&release, std::mem::size_of::<INPUT>() as i32);
                }
            }
            return;
        }
        std::thread::sleep(Duration::from_millis(6));
    }
}

/// 原版 `docs/gesture-input.md` 关窗闭环：
/// `GA_ROOTOWNER -> 系统壳/非CabinetWClass explorer拦截 -> PostMessage(SC_CLOSE + WM_CLOSE) -> 观察 <= 40ms -> 仍可见才激活 + SendInput Alt+F4`。
pub(crate) fn close_window_gracefully(target_hwnd: HWND) {
    if target_hwnd.0.is_null() || !unsafe { IsWindow(Some(target_hwnd)) }.as_bool() {
        return;
    }
    let owner = unsafe { GetAncestor(target_hwnd, GA_ROOTOWNER) };
    let close_target = if !owner.0.is_null() && unsafe { IsWindow(Some(owner)) }.as_bool() {
        owner
    } else {
        target_hwnd
    };
    let cls = get_window_class_name(close_target);
    if is_system_desktop_or_shell_class_name(&cls)
        || is_taskbar_host_class_name(&cls)
        || is_desktop_host_window(close_target, &cls)
    {
        return;
    }
    let exe = get_process_name_from_window(close_target);
    if exe.eq_ignore_ascii_case("explorer.exe") && cls != "CabinetWClass" {
        return;
    }
    unsafe {
        let _ = PostMessageW(
            Some(close_target),
            WM_SYSCOMMAND,
            WPARAM(SC_CLOSE as usize),
            LPARAM(0),
        );
        let _ = PostMessageW(Some(close_target), WM_CLOSE, WPARAM(0), LPARAM(0));
    }
    for _ in 0..4 {
        std::thread::sleep(Duration::from_millis(10));
        if !unsafe { IsWindow(Some(close_target)) }.as_bool()
            || !unsafe { IsWindowVisible(close_target) }.as_bool()
        {
            return;
        }
    }
    // 40ms 后仍可见：按完整跨进程激活协议前置目标窗口并兜底发送 Alt+F4 (TAG_INTERNAL_KB)
    let _ = activate_target_window(close_target, true);
    let seq = [
        mk_internal_kb_input(0xA4, false, false),
        mk_internal_kb_input(0x73, false, false),
        mk_internal_kb_input(0x73, true, false),
        mk_internal_kb_input(0xA4, true, false),
    ];
    let sent = unsafe { SendInput(&seq, std::mem::size_of::<INPUT>() as i32) };
    if sent != seq.len() as u32 {
        t3k_warn!(
            "关窗兜底 Alt+F4 发送受阻: sent={}, expected={}, cls={}",
            sent,
            seq.len(),
            cls
        );
    }
}

/// 发送手势快捷键完整闭环：
/// 系统壳保护 -> `#435` CloseTab 精确判定（带 `process_exe`）-> 跨进程窗口激活 ->
/// 冲突修饰键清理 -> **`TAG_INTERNAL_KB` 原子正向按下/逆序释放** + 发送失败诊断日志。
pub(crate) fn send_gesture_keystroke_to_window(
    modifiers: u8,
    virtual_key: u16,
    target_hwnd: Option<HWND>,
    close_tab_policy: CloseTabFallbackPolicy,
) {
    if virtual_key == 0 {
        return;
    }
    let ks = t3k_gesture::KeyStroke {
        modifiers,
        virtual_key,
    };
    if !ks.is_global_action()
        && let Some(hwnd) = target_hwnd
        && unsafe { IsWindow(Some(hwnd)) }.as_bool()
    {
        let cls = get_window_class_name(hwnd);
        let exe = get_process_name_from_window(hwnd);
        let is_close_shortcut = ((modifiers & MOUSE_MOD_ALT) != 0 && virtual_key == 0x73)
            || (modifiers == MOUSE_MOD_CTRL && virtual_key == b'W' as u16);
        if is_close_shortcut
            && (is_system_desktop_or_shell_class_name(&cls)
                || is_desktop_host_window(hwnd, &cls)
                || (exe.eq_ignore_ascii_case("explorer.exe") && cls != "CabinetWClass"))
        {
            return;
        }
        if key_stroke_should_close_window_with_exe(
            modifiers,
            virtual_key,
            &cls,
            &exe,
            close_tab_policy,
        ) {
            close_window_gracefully(hwnd);
            return;
        }
        if !activate_target_window(hwnd, true) {
            t3k_warn!(
                "手势目标窗口激活未完全确认，继续投递按键: key={}, cls={}, exe={}",
                ks.to_display_string(),
                cls,
                exe
            );
        }
    }

    clean_conflicting_modifiers(modifiers);
    if (modifiers & MOUSE_MOD_ALT) == 0 {
        ensure_alt_released_neutralized();
    }

    // 构造原子按键序列：正向按下修饰键 -> 主键按下/抬起 -> 逆序释放修饰键（一律打 TAG_INTERNAL_KB 免疫自身钩子）
    let mut down_mods: Vec<(u16, bool)> = Vec::with_capacity(4);
    if (modifiers & MOUSE_MOD_CTRL) != 0 {
        down_mods.push((0xA2, false)); // VK_LCONTROL
    }
    if (modifiers & MOUSE_MOD_ALT) != 0 {
        down_mods.push((0xA4, false)); // VK_LMENU
    }
    if (modifiers & MOUSE_MOD_SHIFT) != 0 {
        down_mods.push((0xA0, false)); // VK_LSHIFT
    }
    if (modifiers & MOUSE_MOD_WIN) != 0 {
        down_mods.push((0x5B, true)); // VK_LWIN
    }

    let mut seq = Vec::with_capacity(down_mods.len() * 2 + 2);
    for &(vk, ext) in &down_mods {
        seq.push(mk_internal_kb_input(vk, false, ext));
    }
    let main_ext = is_extended_vk_win32(virtual_key);
    seq.push(mk_internal_kb_input(virtual_key, false, main_ext));
    seq.push(mk_internal_kb_input(virtual_key, true, main_ext));
    for &(vk, ext) in down_mods.iter().rev() {
        seq.push(mk_internal_kb_input(vk, true, ext));
    }

    let sent = unsafe { SendInput(&seq, std::mem::size_of::<INPUT>() as i32) };
    if sent != seq.len() as u32 {
        t3k_warn!(
            "手势快捷键 SendInput 发送不完整（可能受 UIPI 或安全软件拦截）: key={}, sent={}, expected={}",
            ks.to_display_string(),
            sent,
            seq.len()
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn detect_dpi_scale_at_point_uses_monitor_effective_dpi_without_unaware_window_spoof() {
        let scale = detect_dpi_scale_at_point(0, 0);
        assert!((1.0..=4.0).contains(&scale));
        assert!(resolve_get_dpi_for_monitor().is_some());
    }

    #[test]
    fn cached_foreground_reprobe_skips_when_window_geometry_and_revision_unchanged() {
        assert!(should_skip_cached_foreground_reprobe(false, true, true, true, 80, 400));
        assert!(!should_skip_cached_foreground_reprobe(false, true, true, true, 400, 400));
        assert!(!should_skip_cached_foreground_reprobe(true, true, true, true, 10, 400));
        assert!(!should_skip_cached_foreground_reprobe(false, false, true, true, 10, 400));
        assert!(!should_skip_cached_foreground_reprobe(false, true, false, true, 10, 400));
        assert!(!should_skip_cached_foreground_reprobe(false, true, true, false, 10, 400));
    }
}

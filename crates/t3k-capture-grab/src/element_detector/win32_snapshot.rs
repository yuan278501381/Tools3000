//! Win32 冻屏瞬时顶层窗口 Z-Order 拓扑快照、懒扫描深层子 HWND 与动态 `dwmapi.dll` 辅助 (`win32_snapshot.rs`)。
//!
//! 1:1 对齐 `main:src/capture/WindowElementDetector.cpp` 维度 1：
//! 1. 仅使用动态 `LoadLibraryW("dwmapi.dll")` + `GetProcAddress("DwmGetWindowAttribute")`，零静态重型 DLL 预载；
//! 2. 严格采集 `DWMWA_EXTENDED_FRAME_BOUNDS` 去除 Win11 ~7px 隐形阴影边框；
//! 3. 过滤 `IsIconic`、`!IsWindowVisible`、`DWMWA_CLOAKED`、`WS_EX_LAYERED | WS_EX_TRANSPARENT`、
//!    `LWA_ALPHA == 0`、`Progman`/`WorkerW`/`*Shadow*`/`*DropShadow*`/`tooltips_class*`、无标题无框 `Chrome_WidgetWin_0`
//!    与非获焦全屏无标题 `Windows.UI.Core.CoreWindow` 幽灵窗；
//! 4. 集成 `#448` 巨型虚拟网格表格与工业 CAD/3D DCC 进程识别，自动降级深层 UIA/MSAA 探测；
//! 5. 懒扫描深层子 HWND（每窗会话最多 1 次，上限 180 子窗），识别浏览器渲染子窗 (`Chrome_RenderWidgetHostHWND`)。

use std::ffi::c_void;
use std::mem::size_of;
use std::sync::OnceLock;

use t3k_graphics::RectI;
use windows::Win32::Foundation::{CloseHandle, HWND, LPARAM, POINT, RECT};
use windows::Win32::Graphics::Gdi::{
    ClientToScreen, GetMonitorInfoW, MONITOR_DEFAULTTONEAREST, MONITORINFO, MonitorFromPoint,
    MonitorFromWindow,
};
use windows::Win32::System::LibraryLoader::{
    GetModuleHandleW, GetProcAddress, LOAD_LIBRARY_SEARCH_SYSTEM32, LoadLibraryExW,
};
use windows::Win32::System::Threading::{
    OpenProcess, PROCESS_NAME_WIN32, PROCESS_QUERY_LIMITED_INFORMATION, QueryFullProcessImageNameW,
};
use windows::Win32::UI::WindowsAndMessaging::{
    EnumChildWindows, EnumWindows, GA_ROOT, GWL_EXSTYLE, GWL_STYLE, GetAncestor, GetClassNameW,
    GetClientRect, GetForegroundWindow, GetLayeredWindowAttributes, GetSystemMetrics,
    GetWindowLongPtrW, GetWindowRect, GetWindowTextW, GetWindowThreadProcessId, IsIconic, IsWindow,
    IsWindowVisible, IsZoomed, LWA_ALPHA, SM_CXSCREEN, SM_CYSCREEN, WINDOW_EX_STYLE,
    WS_CAPTION, WS_EX_LAYERED, WS_EX_TRANSPARENT, WS_THICKFRAME, WindowFromPoint,
};
use windows::core::{BOOL, HRESULT, PCSTR, PCWSTR, PWSTR};

use super::policy::{
    is_preferred_browser_content_child_class, should_skip_deep_accessibility_probe,
};
use super::{
    CAPTURE_OVERLAY_CLASS_NAME, HIERARCHY_MIN_CANDIDATE_EDGE_PX,
    SCROLL_CAPTURE_OVERLAY_CLASS_NAME, TopWindowSnapshot,
};

const DWMWA_EXTENDED_FRAME_BOUNDS_ATTR: u32 = 9;
const DWMWA_CLOAKED_ATTR: u32 = 14;
const DWMWA_WINDOW_CORNER_PREFERENCE_ATTR: u32 = 33;
const MAX_LAZY_CHILD_HWNDS: usize = 180;
const MAX_BROWSER_CONTENT_CHILDREN: usize = 16;

type FnDwmGetWindowAttribute = unsafe extern "system" fn(HWND, u32, *mut c_void, u32) -> HRESULT;

fn resolve_dwm_get_window_attribute() -> Option<FnDwmGetWindowAttribute> {
    static FN_PTR: OnceLock<Option<usize>> = OnceLock::new();
    let addr = (*FN_PTR.get_or_init(|| {
        let dll_w: Vec<u16> = "dwmapi.dll\0".encode_utf16().collect();
        let hmod = unsafe {
            GetModuleHandleW(PCWSTR(dll_w.as_ptr()))
                .or_else(|_| {
                    LoadLibraryExW(PCWSTR(dll_w.as_ptr()), None, LOAD_LIBRARY_SEARCH_SYSTEM32)
                })
                .ok()?
        };
        let proc =
            unsafe { GetProcAddress(hmod, PCSTR(c"DwmGetWindowAttribute".as_ptr().cast())) }?;
        Some(proc as usize)
    }))?;
    Some(unsafe { std::mem::transmute::<usize, FnDwmGetWindowAttribute>(addr) })
}

#[inline]
pub(crate) fn dwm_get_u32_attr(hwnd: HWND, attr: u32) -> Option<u32> {
    let func = resolve_dwm_get_window_attribute()?;
    let mut val = 0u32;
    let hr = unsafe {
        func(
            hwnd,
            attr,
            (&mut val as *mut u32).cast::<c_void>(),
            size_of::<u32>() as u32,
        )
    };
    hr.is_ok().then_some(val)
}

#[inline]
pub(crate) fn dwm_get_extended_frame_bounds(hwnd: HWND) -> Option<RectI> {
    let func = resolve_dwm_get_window_attribute()?;
    let mut rc = RECT::default();
    let hr = unsafe {
        func(
            hwnd,
            DWMWA_EXTENDED_FRAME_BOUNDS_ATTR,
            (&mut rc as *mut RECT).cast::<c_void>(),
            size_of::<RECT>() as u32,
        )
    };
    if hr.is_ok() && rc.right > rc.left && rc.bottom > rc.top {
        Some(RectI::new(rc.left, rc.top, rc.right, rc.bottom))
    } else {
        None
    }
}

/// 缓存的子 HWND 描述（懒扫描每顶层窗口最多 1 次）。
#[derive(Debug, Clone, PartialEq)]
pub struct CachedChildHwndSnapshot {
    pub hwnd_token: u64,
    pub local_rect: RectI,
    pub class_name: String,
    pub description: String,
    pub corner_radius: f32,
}

/// 浏览器/Electron 渲染内容子窗口句柄与局部矩形。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct BrowserContentChildSnapshot {
    pub hwnd_token: u64,
    pub local_rect: RectI,
}

/// 清洗控件/窗口展示标签文本，折合控制字符与多余空白并安全截断 UTF-8 字符数。
pub fn sanitize_label_text(text: &str, max_chars: usize) -> String {
    let mut clean = String::with_capacity(text.len().min(max_chars * 4));
    let mut last_space = false;
    for ch in text.chars() {
        if (ch as u32) < 0x20 || (ch as u32) == 0x7F {
            if !last_space && !clean.is_empty() {
                clean.push(' ');
                last_space = true;
            }
            continue;
        }
        if ch.is_whitespace() {
            if !last_space && !clean.is_empty() {
                clean.push(' ');
                last_space = true;
            }
        } else {
            clean.push(ch);
            last_space = false;
        }
    }
    while clean.ends_with(' ') {
        clean.pop();
    }
    let char_count = clean.chars().count();
    if char_count > max_chars && max_chars > 2 {
        let mut out: String = clean.chars().take(max_chars - 2).collect();
        out.push_str("...");
        out
    } else {
        clean
    }
}

pub fn format_candidate_desc(type_label: &str, title: &str, rc: RectI) -> String {
    if title.is_empty() {
        format!("{type_label} ({}x{})", rc.width(), rc.height())
    } else {
        format!("{type_label}: {title} ({}x{})", rc.width(), rc.height())
    }
}

pub fn classify_win32_class_name(class_name: &str, is_top_level: bool) -> &'static str {
    if is_top_level {
        return "Window";
    }
    let lower = class_name.to_ascii_lowercase();
    if lower.contains("button") {
        "Button"
    } else if lower.contains("edit") {
        "Input"
    } else if lower.contains("static") {
        "Label"
    } else if lower.contains("combo") {
        "ComboBox"
    } else if lower.contains("list") {
        "List"
    } else if lower.contains("tree") {
        "TreeView"
    } else if lower.contains("tab") {
        "Tab"
    } else if lower.contains("toolbar") {
        "Toolbar"
    } else {
        "Control"
    }
}

pub fn get_window_class_name(hwnd: HWND) -> String {
    let mut buf = [0u16; 128];
    let len = unsafe { GetClassNameW(hwnd, &mut buf) };
    if len <= 0 {
        String::new()
    } else {
        String::from_utf16_lossy(&buf[..len as usize])
    }
}

pub fn get_window_title_text(hwnd: HWND) -> String {
    let mut buf = [0u16; 128];
    let len = unsafe { GetWindowTextW(hwnd, &mut buf) };
    if len <= 0 {
        String::new()
    } else {
        String::from_utf16_lossy(&buf[..len as usize])
    }
}

/// 按窗口句柄低权限查询所属进程全路径与可执行文件名（用于 `#448` CAD/Excel 降级判定）。
pub fn query_window_process_name_and_path(hwnd: HWND) -> (String, String) {
    let mut pid = 0u32;
    unsafe {
        GetWindowThreadProcessId(hwnd, Some(&mut pid));
    }
    if pid == 0 {
        return (String::new(), String::new());
    }
    let Ok(handle) = (unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid) })
    else {
        return (String::new(), String::new());
    };
    let mut buf = [0u16; 512];
    let mut len = buf.len() as u32;
    let ok = unsafe {
        QueryFullProcessImageNameW(handle, PROCESS_NAME_WIN32, PWSTR(buf.as_mut_ptr()), &mut len)
    }
    .is_ok();
    unsafe {
        let _ = CloseHandle(handle);
    }
    if !ok || len == 0 {
        return (String::new(), String::new());
    }
    let full_path = String::from_utf16_lossy(&buf[..len as usize]);
    let leaf = full_path
        .rsplit(['\\', '/'])
        .next()
        .unwrap_or("")
        .to_string();
    (leaf, full_path)
}

/// 判定顶层窗口是否应被跳过（1:1 对齐 `main:WindowElementDetector.cpp::isIgnoredTopLevelClass`）。
pub fn is_ignored_top_level_class_meta(
    cls: &str,
    has_title: bool,
    style_bits: u32,
    screen_rect: RectI,
    primary_screen_size: (i32, i32),
    is_foreground: bool,
) -> bool {
    if cls.contains("Shadow") || cls.contains("DropShadow") || cls.contains("tooltips_class") {
        return true;
    }
    if cls == "Chrome_WidgetWin_0"
        && !has_title
        && (style_bits & WS_CAPTION.0) == 0
        && (style_bits & WS_THICKFRAME.0) == 0
    {
        return true;
    }
    if cls == "Windows.UI.Core.CoreWindow" {
        let full_cover = screen_rect.width() >= primary_screen_size.0
            && screen_rect.height() >= primary_screen_size.1;
        return !has_title && full_cover && !is_foreground;
    }
    matches!(
        cls,
        CAPTURE_OVERLAY_CLASS_NAME
            | SCROLL_CAPTURE_OVERLAY_CLASS_NAME
            | "Tools3000_ShortcutHintOverlay"
            | "Progman"
            | "WorkerW"
            | "EdgeUiInputTopWndClass"
            | "EdgeUiInputWndClass"
            | "DummyDwmListenerWindow"
            | "Shell_InputSwitchTopLevelWindow"
            | "Internet Explorer_Hidden"
            | "Shell_Dim"
    )
}

#[inline]
pub fn is_browser_or_electron_top_level_class(cls: &str) -> bool {
    cls == "Chrome_WidgetWin_1" || cls == "MozillaWindowClass"
}

/// 判断给定窗口是否应跳过深层 UIA/MSAA/子窗探测（巨型虚拟网格或工业 CAD/3D DCC）。
pub fn should_skip_deep_accessibility_probe_for_hwnd(hwnd: HWND, class_name: &str) -> bool {
    if !class_name.is_empty() && should_skip_deep_accessibility_probe("", class_name, "") {
        return true;
    }
    if hwnd.0.is_null() || !unsafe { IsWindow(Some(hwnd)).as_bool() } {
        return false;
    }
    let resolved_class = if class_name.is_empty() {
        get_window_class_name(hwnd)
    } else {
        class_name.to_string()
    };
    let (proc_name, full_path) = query_window_process_name_and_path(hwnd);
    should_skip_deep_accessibility_probe(&proc_name, &resolved_class, &full_path)
}

fn detect_window_corner_radius(hwnd: HWND, screen_frame: RectI, is_taskbar: bool) -> f32 {
    if is_taskbar || hwnd.0.is_null() || unsafe { IsZoomed(hwnd).as_bool() } {
        return 0.0;
    }
    let hmon = unsafe { MonitorFromWindow(hwnd, MONITOR_DEFAULTTONEAREST) };
    if !hmon.is_invalid() {
        let mut mi = MONITORINFO {
            cbSize: size_of::<MONITORINFO>() as u32,
            ..Default::default()
        };
        if unsafe { GetMonitorInfoW(hmon, &mut mi).as_bool() } {
            let fills_mon = screen_frame.left <= mi.rcMonitor.left + 2
                && screen_frame.top <= mi.rcMonitor.top + 2
                && screen_frame.right >= mi.rcMonitor.right - 2
                && screen_frame.bottom >= mi.rcMonitor.bottom - 2;
            let fills_work = screen_frame.left <= mi.rcWork.left + 2
                && screen_frame.top <= mi.rcWork.top + 2
                && screen_frame.right >= mi.rcWork.right - 2
                && screen_frame.bottom >= mi.rcWork.bottom - 2;
            if fills_mon || fills_work {
                return 0.0;
            }
        }
    }
    if let Some(pref) = dwm_get_u32_attr(hwnd, DWMWA_WINDOW_CORNER_PREFERENCE_ATTR) {
        match pref {
            1 => return 0.0, // DWMWCP_DONOTROUND
            3 => return 4.0, // DWMWCP_ROUNDSMALL
            2 => return 8.0, // DWMWCP_ROUND
            _ => {}
        }
    }
    let caps = t3k_system::RuntimeCapabilitiesHub::global().snapshot();
    if caps.os_build < 22_000 {
        return 0.0;
    }
    let style = unsafe { GetWindowLongPtrW(hwnd, GWL_STYLE) as u32 };
    if (style & WS_CAPTION.0) != 0 || (style & WS_THICKFRAME.0) != 0 {
        8.0
    } else {
        6.0
    }
}

/// 冻屏瞬间一次性预采集全桌面可见顶层窗口 Z-Order 拓扑快照（去除 Win11 隐形阴影、过滤幽灵窗）。
pub fn capture_top_level_window_snapshot(
    excluded_overlay_hwnds: &[u64],
    virtual_origin: (i32, i32),
    screen_size: (i32, i32),
) -> Vec<TopWindowSnapshot> {
    struct EnumCtx<'a> {
        excluded: &'a [u64],
        origin: (i32, i32),
        screen_size: (i32, i32),
        primary_size: (i32, i32),
        foreground_raw: usize,
        out: Vec<TopWindowSnapshot>,
    }

    unsafe extern "system" fn enum_proc(hwnd: HWND, lparam: LPARAM) -> BOOL {
        if lparam.0 == 0 {
            return true.into();
        }
        let ctx = unsafe { &mut *(lparam.0 as *mut EnumCtx<'_>) };
        let token = hwnd.0 as usize as u64;
        if ctx.excluded.contains(&token) {
            return true.into();
        }
        if unsafe { IsIconic(hwnd).as_bool() || !IsWindowVisible(hwnd).as_bool() } {
            return true.into();
        }
        if dwm_get_u32_attr(hwnd, DWMWA_CLOAKED_ATTR).is_some_and(|c| c != 0) {
            return true.into();
        }

        let ex_style = WINDOW_EX_STYLE(unsafe { GetWindowLongPtrW(hwnd, GWL_EXSTYLE) as u32 });
        if (ex_style.0 & (WS_EX_LAYERED.0 | WS_EX_TRANSPARENT.0))
            == (WS_EX_LAYERED.0 | WS_EX_TRANSPARENT.0)
        {
            return true.into();
        }
        if (ex_style.0 & WS_EX_LAYERED.0) != 0 {
            let mut alpha = 255u8;
            let mut flags = windows::Win32::UI::WindowsAndMessaging::LAYERED_WINDOW_ATTRIBUTES_FLAGS(0);
            if unsafe { GetLayeredWindowAttributes(hwnd, None, Some(&mut alpha), Some(&mut flags)) }
                .is_ok()
                && (flags.0 & LWA_ALPHA.0) != 0
                && alpha == 0
            {
                return true.into();
            }
        }

        let screen_frame = if let Some(ext) = dwm_get_extended_frame_bounds(hwnd) {
            ext
        } else {
            let mut rc = RECT::default();
            if unsafe { GetWindowRect(hwnd, &mut rc) }.is_err() {
                return true.into();
            }
            RectI::new(rc.left, rc.top, rc.right, rc.bottom)
        };
        if screen_frame.width() <= HIERARCHY_MIN_CANDIDATE_EDGE_PX
            || screen_frame.height() <= HIERARCHY_MIN_CANDIDATE_EDGE_PX
        {
            return true.into();
        }

        let cls = get_window_class_name(hwnd);
        let raw_title = get_window_title_text(hwnd);
        let style_bits = unsafe { GetWindowLongPtrW(hwnd, GWL_STYLE) as u32 };
        let is_fg = (hwnd.0 as usize) == ctx.foreground_raw;
        if is_ignored_top_level_class_meta(
            &cls,
            !raw_title.is_empty(),
            style_bits,
            screen_frame,
            ctx.primary_size,
            is_fg,
        ) {
            return true.into();
        }

        let mut local_frame = RectI::new(
            screen_frame.left - ctx.origin.0,
            screen_frame.top - ctx.origin.1,
            screen_frame.right - ctx.origin.0,
            screen_frame.bottom - ctx.origin.1,
        );
        if ctx.screen_size.0 > 0 && ctx.screen_size.1 > 0 {
            local_frame = RectI::new(
                local_frame.left.clamp(0, ctx.screen_size.0),
                local_frame.top.clamp(0, ctx.screen_size.1),
                local_frame.right.clamp(0, ctx.screen_size.0),
                local_frame.bottom.clamp(0, ctx.screen_size.1),
            );
        }
        if local_frame.width() <= HIERARCHY_MIN_CANDIDATE_EDGE_PX
            || local_frame.height() <= HIERARCHY_MIN_CANDIDATE_EDGE_PX
        {
            return true.into();
        }

        let is_taskbar = cls == "Shell_TrayWnd" || cls == "Shell_SecondaryTrayWnd";
        let is_browser_or_electron = is_browser_or_electron_top_level_class(&cls);
        let skip_deep_uia = should_skip_deep_accessibility_probe_for_hwnd(hwnd, &cls);
        let title = sanitize_label_text(&raw_title, 14);
        let frame_corner_radius = detect_window_corner_radius(hwnd, screen_frame, is_taskbar);

        let mut has_distinct_client = false;
        let mut local_client = RectI::default();
        if !is_taskbar {
            let mut client_rc = RECT::default();
            if unsafe { GetClientRect(hwnd, &mut client_rc) }.is_ok()
                && (client_rc.right - client_rc.left) > HIERARCHY_MIN_CANDIDATE_EDGE_PX
                && (client_rc.bottom - client_rc.top) > HIERARCHY_MIN_CANDIDATE_EDGE_PX
            {
                let mut tl = POINT {
                    x: client_rc.left,
                    y: client_rc.top,
                };
                let mut br = POINT {
                    x: client_rc.right,
                    y: client_rc.bottom,
                };
                if unsafe {
                    ClientToScreen(hwnd, &mut tl).as_bool() && ClientToScreen(hwnd, &mut br).as_bool()
                } {
                    let cand = RectI::new(
                        local_frame.left.max(tl.x - ctx.origin.0),
                        local_frame.top.max(tl.y - ctx.origin.1),
                        local_frame.right.min(br.x - ctx.origin.0),
                        local_frame.bottom.min(br.y - ctx.origin.1),
                    );
                    let max_delta = (cand.left - local_frame.left)
                        .abs()
                        .max((cand.top - local_frame.top).abs())
                        .max((cand.right - local_frame.right).abs())
                        .max((cand.bottom - local_frame.bottom).abs());
                    if cand.width() > HIERARCHY_MIN_CANDIDATE_EDGE_PX
                        && cand.height() > HIERARCHY_MIN_CANDIDATE_EDGE_PX
                        && max_delta > 6
                    {
                        has_distinct_client = true;
                        local_client = cand;
                    }
                }
            }
        }

        ctx.out.push(TopWindowSnapshot {
            hwnd_token: token,
            class_name: cls,
            title,
            screen_frame_rect: screen_frame,
            local_frame_rect: local_frame,
            local_client_rect: local_client,
            has_distinct_client,
            is_visible: true,
            is_taskbar,
            is_browser_or_electron,
            frame_corner_radius,
            skip_deep_uia,
        });
        true.into()
    }

    let primary_w = unsafe { GetSystemMetrics(SM_CXSCREEN) }.max(1);
    let primary_h = unsafe { GetSystemMetrics(SM_CYSCREEN) }.max(1);
    let fg = unsafe { GetForegroundWindow() }.0 as usize;

    let mut ctx = EnumCtx {
        excluded: excluded_overlay_hwnds,
        origin: virtual_origin,
        screen_size,
        primary_size: (primary_w, primary_h),
        foreground_raw: fg,
        out: Vec::with_capacity(32),
    };
    unsafe {
        let _ = EnumWindows(
            Some(enum_proc),
            LPARAM((&mut ctx as *mut EnumCtx<'_>) as isize),
        );
    }
    ctx.out
}

/// 懒扫描指定顶层窗口下的深层可见子 HWND（含浏览器内容渲染子窗 `Chrome_RenderWidgetHostHWND`）。
pub fn scan_child_hwnds_for_top_window(
    top_hwnd_token: u64,
    parent_local_rect: RectI,
    virtual_origin: (i32, i32),
    skip_deep_uia: bool,
) -> (Vec<CachedChildHwndSnapshot>, Vec<BrowserContentChildSnapshot>) {
    if skip_deep_uia || top_hwnd_token == 0 {
        return (Vec::new(), Vec::new());
    }
    let hwnd = HWND(top_hwnd_token as usize as *mut c_void);
    if !unsafe { IsWindow(Some(hwnd)).as_bool() } {
        return (Vec::new(), Vec::new());
    }

    struct ChildCtx {
        origin: (i32, i32),
        parent_local: RectI,
        children: Vec<CachedChildHwndSnapshot>,
        browser_children: Vec<BrowserContentChildSnapshot>,
    }

    unsafe extern "system" fn child_proc(child: HWND, lparam: LPARAM) -> BOOL {
        if lparam.0 == 0 {
            return true.into();
        }
        let ctx = unsafe { &mut *(lparam.0 as *mut ChildCtx) };
        if ctx.children.len() >= MAX_LAZY_CHILD_HWNDS {
            return false.into();
        }
        if !unsafe { IsWindowVisible(child).as_bool() } {
            return true.into();
        }
        let mut rc = RECT::default();
        if unsafe { GetWindowRect(child, &mut rc) }.is_err() {
            return true.into();
        }
        let local = RectI::new(
            ctx.parent_local.left.max(rc.left - ctx.origin.0),
            ctx.parent_local.top.max(rc.top - ctx.origin.1),
            ctx.parent_local.right.min(rc.right - ctx.origin.0),
            ctx.parent_local.bottom.min(rc.bottom - ctx.origin.1),
        );
        if local.width() <= HIERARCHY_MIN_CANDIDATE_EDGE_PX
            || local.height() <= HIERARCHY_MIN_CANDIDATE_EDGE_PX
        {
            return true.into();
        }
        let cls = get_window_class_name(child);
        let child_token = child.0 as usize as u64;
        if is_preferred_browser_content_child_class(&cls)
            && ctx.browser_children.len() < MAX_BROWSER_CONTENT_CHILDREN
        {
            ctx.browser_children.push(BrowserContentChildSnapshot {
                hwnd_token: child_token,
                local_rect: local,
            });
        }
        let ex_style = WINDOW_EX_STYLE(unsafe { GetWindowLongPtrW(child, GWL_EXSTYLE) as u32 });
        if (ex_style.0 & WS_EX_TRANSPARENT.0) != 0 {
            return true.into();
        }
        let title = sanitize_label_text(&get_window_title_text(child), 12);
        let type_label = classify_win32_class_name(&cls, false);
        let corner_radius = if local.width().min(local.height()) <= 64 {
            4.0
        } else {
            5.0
        };
        ctx.children.push(CachedChildHwndSnapshot {
            hwnd_token: child_token,
            local_rect: local,
            class_name: cls,
            description: format_candidate_desc(type_label, &title, local),
            corner_radius,
        });
        true.into()
    }

    let mut ctx = ChildCtx {
        origin: virtual_origin,
        parent_local: parent_local_rect,
        children: Vec::new(),
        browser_children: Vec::new(),
    };
    unsafe {
        let _ = EnumChildWindows(
            Some(hwnd),
            Some(child_proc),
            LPARAM((&mut ctx as *mut ChildCtx) as isize),
        );
    }
    (ctx.children, ctx.browser_children)
}

/// 查询光标所在物理显示器在画布局部坐标系中的矩形（用于同步探测追加 `MonitorDisplay` 层级）。
pub fn query_monitor_local_rect_for_point(
    screen_pt: (i32, i32),
    virtual_origin: (i32, i32),
) -> Option<RectI> {
    let hmon = unsafe {
        MonitorFromPoint(
            POINT {
                x: screen_pt.0,
                y: screen_pt.1,
            },
            MONITOR_DEFAULTTONEAREST,
        )
    };
    if hmon.is_invalid() {
        return None;
    }
    let mut mi = MONITORINFO {
        cbSize: size_of::<MONITORINFO>() as u32,
        ..Default::default()
    };
    if !unsafe { GetMonitorInfoW(hmon, &mut mi).as_bool() } {
        return None;
    }
    let local = RectI::new(
        mi.rcMonitor.left - virtual_origin.0,
        mi.rcMonitor.top - virtual_origin.1,
        mi.rcMonitor.right - virtual_origin.0,
        mi.rcMonitor.bottom - virtual_origin.1,
    );
    local.is_valid().then_some(local)
}

fn is_single_overlay_covering_point(hwnd: HWND, screen_pt: (i32, i32)) -> bool {
    if hwnd.0.is_null() || !unsafe { IsWindow(Some(hwnd)).as_bool() && IsWindowVisible(hwnd).as_bool() }
    {
        return false;
    }
    let ex_style = WINDOW_EX_STYLE(unsafe { GetWindowLongPtrW(hwnd, GWL_EXSTYLE) as u32 });
    if (ex_style.0 & (WS_EX_LAYERED.0 | WS_EX_TRANSPARENT.0))
        == (WS_EX_LAYERED.0 | WS_EX_TRANSPARENT.0)
    {
        return false;
    }
    if (ex_style.0 & WS_EX_LAYERED.0) != 0 {
        let mut alpha = 255u8;
        let mut flags = windows::Win32::UI::WindowsAndMessaging::LAYERED_WINDOW_ATTRIBUTES_FLAGS(0);
        if unsafe { GetLayeredWindowAttributes(hwnd, None, Some(&mut alpha), Some(&mut flags)) }
            .is_ok()
            && (flags.0 & LWA_ALPHA.0) != 0
            && alpha == 0
        {
            return false;
        }
    }
    let mut rc = RECT::default();
    if unsafe { GetWindowRect(hwnd, &mut rc) }.is_err() {
        return false;
    }
    screen_pt.0 >= rc.left
        && screen_pt.0 < rc.right
        && screen_pt.1 >= rc.top
        && screen_pt.1 < rc.bottom
}

/// 判定任一主/副屏截图覆盖层窗口是否可见且覆盖指定屏幕坐标（用于通道 1 `ElementFromPointBuildCache` 门控）。
pub fn is_any_capture_overlay_covering_point(
    overlay_hwnds: &[u64],
    screen_pt: (i32, i32),
) -> bool {
    for &tok in overlay_hwnds {
        if tok != 0 && is_single_overlay_covering_point(HWND(tok as usize as *mut c_void), screen_pt)
        {
            return true;
        }
    }
    let pt_hwnd = unsafe {
        WindowFromPoint(POINT {
            x: screen_pt.0,
            y: screen_pt.1,
        })
    };
    if !pt_hwnd.0.is_null() {
        let root = unsafe { GetAncestor(pt_hwnd, GA_ROOT) };
        let target = if !root.0.is_null() && unsafe { IsWindow(Some(root)).as_bool() } {
            root
        } else {
            pt_hwnd
        };
        let cls = get_window_class_name(target);
        if cls == CAPTURE_OVERLAY_CLASS_NAME && is_single_overlay_covering_point(target, screen_pt)
        {
            return true;
        }
    }
    false
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ignored_top_level_class_filters_shadows_desktop_and_ghost_windows() {
        let normal_rc = RectI::new(100, 100, 900, 700);
        let full_rc = RectI::new(0, 0, 1920, 1080);

        assert!(is_ignored_top_level_class_meta("Progman", false, 0, full_rc, (1920, 1080), false));
        assert!(is_ignored_top_level_class_meta("WorkerW", false, 0, full_rc, (1920, 1080), false));
        assert!(is_ignored_top_level_class_meta(
            "SysDropShadow",
            false,
            0,
            normal_rc,
            (1920, 1080),
            false
        ));
        assert!(is_ignored_top_level_class_meta(
            "Chrome_WidgetWin_0",
            false,
            0,
            normal_rc,
            (1920, 1080),
            false
        ));
        assert!(is_ignored_top_level_class_meta(
            "Windows.UI.Core.CoreWindow",
            false,
            0,
            full_rc,
            (1920, 1080),
            false
        ));
        // 获焦或有标题的 CoreWindow（如开始菜单）应放行
        assert!(!is_ignored_top_level_class_meta(
            "Windows.UI.Core.CoreWindow",
            true,
            0,
            normal_rc,
            (1920, 1080),
            true
        ));
        // 常规 Chrome/VS Code 窗口放行
        assert!(!is_ignored_top_level_class_meta(
            "Chrome_WidgetWin_1",
            true,
            WS_CAPTION.0 | WS_THICKFRAME.0,
            normal_rc,
            (1920, 1080),
            false
        ));
    }
}

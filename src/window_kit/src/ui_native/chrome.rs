// ─────────────────────────────────────────────────────────────────────────────
// ui_native/chrome.rs — 纯原生 Win32 无边框窗口壳层、8 向缩放命中、跨 OS 圆角双保险、
//                       键盘防抢焦拦截与 2x2 超采样 SDF 高清抓手 HCURSOR 缓存
//
// 核心工程铁律:
//   1. 同步 CreateWindowExW 绝不携带 WS_CAPTION / WS_BORDER / WS_DLGFRAME / WS_SYSMENU，
//      从出生第一帧即彻底根除 Win10 / Windows Server 2019/2022 / RDP 蓝色标题栏条；
//   2. 统一处理 WM_NCCALCSIZE / WM_NCACTIVATE / WM_NCPAINT / WM_ERASEBKGND /
//      SC_KEYMENU / SC_CONTEXTHELP / WM_HELP / WM_MENUCHAR / WM_DPICHANGED /
//      WM_DWMCOMPOSITIONCHANGED / WM_MOUSEACTIVATE / WM_NCHITTEST / WM_GETMINMAXINFO；
//   3. Win11 本地桌面启用硬件圆角 DWMWCP_ROUND（绝不叠加 SetWindowRgn），
//      Win10 / Server / RDP 自动回退平滑圆角 RGN，最大化态自动归零去圆角。
// ─────────────────────────────────────────────────────────────────────────────

use crate::core::geometry::{clamp_finite_f32, clamp_i32_safe, RectI};
use crate::core::topology::{apply_cross_os_popup_chrome, should_use_win11_hardware_corners};
use crate::core::win_utils::to_wide;
use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
use std::ffi::c_void;
use windows::core::PCWSTR;
use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, POINT, RECT, WPARAM};
use windows::Win32::Graphics::Gdi::{
    CreateBitmap, CreateDIBSection, DeleteObject, GetMonitorInfoW, MonitorFromRect,
    MonitorFromWindow, ScreenToClient, BITMAPINFO, BITMAPINFOHEADER, BI_RGB, DIB_RGB_COLORS,
    HBITMAP, HBRUSH, MONITORINFO, MONITOR_DEFAULTTONEAREST,
};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::HiDpi::{GetDpiForWindow, GetSystemMetricsForDpi};
use windows::Win32::UI::Input::KeyboardAndMouse::ReleaseCapture;
use windows::Win32::UI::WindowsAndMessaging::{
    CreateIconIndirect, CreateWindowExW, DefWindowProcW, DestroyIcon, GetWindowRect, IsIconic,
    IsWindow, IsZoomed, LoadCursorW, RegisterClassExW, SendMessageW, SetCursor, SetWindowLongPtrW,
    SetWindowPos, CS_DBLCLKS, GWL_EXSTYLE, HCURSOR, HICON, HTBOTTOM, HTBOTTOMLEFT, HTBOTTOMRIGHT,
    HTCAPTION, HTCLIENT, HTLEFT, HTRIGHT, HTTOP, HTTOPLEFT, HTTOPRIGHT, HWND_NOTOPMOST,
    HWND_TOPMOST, ICONINFO, IDC_ARROW, IDC_HAND, IDC_IBEAM, IDC_SIZEWE, MA_NOACTIVATE, MINMAXINFO,
    MNC_CLOSE, NCCALCSIZE_PARAMS, SC_CONTEXTHELP, SC_KEYMENU, SET_WINDOW_POS_FLAGS, SM_CXCURSOR,
    SWP_FRAMECHANGED, SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOSIZE, SWP_NOZORDER, WINDOW_EX_STYLE,
    WINDOW_STYLE, WM_DPICHANGED, WM_DWMCOMPOSITIONCHANGED, WM_ERASEBKGND, WM_GETMINMAXINFO,
    WM_HELP, WM_MENUCHAR, WM_MOUSEACTIVATE, WM_NCACTIVATE, WM_NCCALCSIZE, WM_NCHITTEST,
    WM_NCLBUTTONDOWN, WM_NCPAINT, WM_SYSCOMMAND, WNDCLASSEXW, WNDPROC, WS_BORDER, WS_CAPTION,
    WS_CLIPCHILDREN, WS_CLIPSIBLINGS, WS_DLGFRAME, WS_EX_CLIENTEDGE, WS_EX_DLGMODALFRAME,
    WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW, WS_EX_TOPMOST, WS_EX_WINDOWEDGE, WS_MAXIMIZEBOX,
    WS_MINIMIZEBOX, WS_POPUP, WS_SYSMENU, WS_THICKFRAME,
};

/// 逻辑指针光标类型
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NativeCursorKind {
    Arrow,
    Hand,
    IBeam,
    ColResize,
    Grab,
    Grabbing,
}

/// 纯原生无边框窗口配置
#[derive(Debug, Clone, Copy)]
pub struct FramelessChromeSpec {
    pub dark: bool,
    pub radius_dip: i32,
    pub resizable: bool,
    pub no_activate: bool,
    pub min_width_dip: i32,
    pub min_height_dip: i32,
}

impl Default for FramelessChromeSpec {
    fn default() -> Self {
        Self {
            dark: false,
            radius_dip: 8,
            resizable: false,
            no_activate: false,
            min_width_dip: 320,
            min_height_dip: 140,
        }
    }
}

/// 纯函数：剥离触发 Win10/Server 蓝色标题栏条的样式位，同时保留 8 向拖缩与裁剪位
#[inline]
pub const fn strip_frameless_caption_style(style: u32) -> u32 {
    style & !(WS_CAPTION.0 | WS_DLGFRAME.0 | WS_BORDER.0 | WS_SYSMENU.0)
}

/// 纯函数：剥离经典 3D 边框扩展样式位
#[inline]
pub const fn strip_frameless_ex_style(ex_style: u32) -> u32 {
    ex_style & !(WS_EX_WINDOWEDGE.0 | WS_EX_DLGMODALFRAME.0 | WS_EX_CLIENTEDGE.0)
}

/// 构造干净的无边框主样式（100% 不含 WS_CAPTION / WS_BORDER / WS_DLGFRAME / WS_SYSMENU）
#[inline]
pub const fn build_frameless_popup_style(resizable: bool) -> WINDOW_STYLE {
    let mut raw = WS_POPUP.0 | WS_CLIPCHILDREN.0 | WS_CLIPSIBLINGS.0;
    if resizable {
        raw |= WS_THICKFRAME.0 | WS_MINIMIZEBOX.0 | WS_MAXIMIZEBOX.0;
    }
    WINDOW_STYLE(strip_frameless_caption_style(raw))
}

/// 构造干净的无边框扩展样式
#[inline]
pub const fn build_frameless_popup_ex_style(
    tool_window: bool,
    topmost: bool,
    no_activate: bool,
) -> WINDOW_EX_STYLE {
    let mut raw = 0u32;
    if tool_window {
        raw |= WS_EX_TOOLWINDOW.0;
    }
    if topmost {
        raw |= WS_EX_TOPMOST.0;
    }
    if no_activate {
        raw |= WS_EX_NOACTIVATE.0;
    }
    WINDOW_EX_STYLE(strip_frameless_ex_style(raw))
}

thread_local! {
    static REGISTERED_CLASSES: RefCell<HashSet<String>> = RefCell::new(HashSet::new());
    static CURSOR_PALETTE: RefCell<CursorPalette> = RefCell::new(CursorPalette::default());
}

/// 按类名幂等注册纯原生 Win32 窗口类（含双击支持，无默认背景画刷防白闪）
pub fn ensure_window_class_registered(class_name: &str, wnd_proc: WNDPROC) -> Result<(), String> {
    let already = REGISTERED_CLASSES.with(|c| c.borrow().contains(class_name));
    if already {
        return Ok(());
    }
    let wide = to_wide(class_name);
    unsafe {
        let hinst = GetModuleHandleW(None).unwrap_or_default();
        let cursor = LoadCursorW(None, IDC_ARROW).unwrap_or_default();
        let wc = WNDCLASSEXW {
            cbSize: std::mem::size_of::<WNDCLASSEXW>() as u32,
            style: CS_DBLCLKS,
            lpfnWndProc: wnd_proc,
            hInstance: hinst.into(),
            hCursor: cursor,
            hbrBackground: HBRUSH::default(),
            lpszClassName: PCWSTR(wide.as_ptr()),
            ..Default::default()
        };
        let atom = RegisterClassExW(&wc);
        if atom == 0 {
            let err = windows::Win32::Foundation::GetLastError();
            // ERROR_CLASS_ALREADY_EXISTS (1410)
            if err.0 != 1410 {
                return Err(format!("RegisterClassExW({class_name}) failed: {:?}", err));
            }
        }
    }
    REGISTERED_CLASSES.with(|c| {
        c.borrow_mut().insert(class_name.to_string());
    });
    Ok(())
}

/// 同步创建零标题栏纯原生顶层浮窗（初始隐藏，调用方按需 ShowWindow）
#[allow(clippy::too_many_arguments)]
pub fn create_frameless_popup_window(
    class_name: &str,
    title: &str,
    rect: RectI,
    resizable: bool,
    tool_window: bool,
    topmost: bool,
    no_activate: bool,
    wnd_proc: WNDPROC,
) -> Result<HWND, String> {
    ensure_window_class_registered(class_name, wnd_proc)?;
    let cls_w = to_wide(class_name);
    let title_w = to_wide(title);
    let style = build_frameless_popup_style(resizable);
    let ex_style = build_frameless_popup_ex_style(tool_window, topmost, no_activate);
    let w = rect.width().max(120);
    let h = rect.height().max(64);
    unsafe {
        let hinst = GetModuleHandleW(None).unwrap_or_default();
        let hwnd = CreateWindowExW(
            ex_style,
            PCWSTR(cls_w.as_ptr()),
            PCWSTR(title_w.as_ptr()),
            style,
            rect.left,
            rect.top,
            w,
            h,
            None,
            None,
            Some(hinst.into()),
            None,
        )
        .map_err(|e| format!("CreateWindowExW({class_name}) failed: {e}"))?;
        if hwnd.0.is_null() {
            return Err(format!("CreateWindowExW({class_name}) returned null HWND"));
        }
        Ok(hwnd)
    }
}

#[inline]
pub fn window_dpi(hwnd: HWND) -> u32 {
    unsafe { GetDpiForWindow(hwnd).max(96) }
}

#[inline]
pub fn scaled_radius_px(hwnd: HWND, radius_dip: i32) -> i32 {
    if radius_dip <= 0 {
        return 0;
    }
    let dpi = window_dpi(hwnd);
    ((radius_dip as f32 * dpi as f32 / 96.0).round() as i32).max(2)
}

/// 施加跨 Win10 / Server 2019+ / Win11 硬件/RGN 圆角与暗色标题栏属性双保险
pub fn apply_frameless_chrome(
    hwnd: HWND,
    dark: bool,
    width_px: i32,
    height_px: i32,
    maximized: bool,
    radius_dip: i32,
) {
    if hwnd.0.is_null() || !unsafe { IsWindow(Some(hwnd)).as_bool() } {
        return;
    }
    let is_max = maximized || unsafe { IsZoomed(hwnd).as_bool() };
    let radius_px = if is_max || radius_dip <= 0 {
        0
    } else {
        scaled_radius_px(hwnd, radius_dip)
    };
    apply_cross_os_popup_chrome(hwnd, dark, width_px.max(1), height_px.max(1), radius_px);
}

pub fn refresh_frameless_chrome_from_window(hwnd: HWND, dark: bool, radius_dip: i32) {
    if hwnd.0.is_null() || !unsafe { IsWindow(Some(hwnd)).as_bool() } {
        return;
    }
    let mut rc = RECT::default();
    if unsafe { GetWindowRect(hwnd, &mut rc).is_ok() } {
        let w = (rc.right - rc.left).max(1);
        let h = (rc.bottom - rc.top).max(1);
        apply_frameless_chrome(hwnd, dark, w, h, false, radius_dip);
    }
}

/// 动态切换 `WS_EX_NOACTIVATE`（供 QuickSwitch 零抢焦导航态 <-> 可聚焦中文搜索态瞬切）
pub fn set_hwnd_no_activate(hwnd: HWND, no_activate: bool) {
    if hwnd.0.is_null() || !unsafe { IsWindow(Some(hwnd)).as_bool() } {
        return;
    }
    unsafe {
        let cur = windows::Win32::UI::WindowsAndMessaging::GetWindowLongPtrW(hwnd, GWL_EXSTYLE)
            as u32;
        let next = if no_activate {
            cur | WS_EX_NOACTIVATE.0
        } else {
            cur & !WS_EX_NOACTIVATE.0
        };
        if next != cur {
            let _ = SetWindowLongPtrW(hwnd, GWL_EXSTYLE, next as isize);
        }
    }
}

/// 动态更新置顶 Z-Order（不抢焦）
pub fn set_hwnd_topmost(hwnd: HWND, topmost: bool) {
    if hwnd.0.is_null() || !unsafe { IsWindow(Some(hwnd)).as_bool() } {
        return;
    }
    unsafe {
        let _ = SetWindowPos(
            hwnd,
            if topmost { Some(HWND_TOPMOST) } else { Some(HWND_NOTOPMOST) },
            0,
            0,
            0,
            0,
            SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE,
        );
    }
}

/// 触发原生 OS 144Hz 窗口平滑拖动
pub fn begin_native_window_move(hwnd: HWND) {
    if hwnd.0.is_null() || unsafe { IsZoomed(hwnd).as_bool() } {
        return;
    }
    unsafe {
        let _ = ReleaseCapture();
        let _ = SendMessageW(hwnd, WM_NCLBUTTONDOWN, Some(WPARAM(HTCAPTION as usize)), Some(LPARAM(0)));
    }
}

/// 纯函数：8 向自由缩放命中判定（客户端物理坐标）
pub fn hit_test_8way(
    client_x: i32,
    client_y: i32,
    width: i32,
    height: i32,
    edge_px: i32,
    corner_px: i32,
) -> isize {
    let e = clamp_i32_safe(edge_px, 4, 16);
    let c = clamp_i32_safe(corner_px, e, 24);
    let near_l = client_x < e;
    let near_r = client_x >= width - e;
    let near_t = client_y < e;
    let near_b = client_y >= height - e;

    if (client_x < c && client_y < c) || (near_l && near_t) {
        return HTTOPLEFT as isize;
    }
    if (client_x >= width - c && client_y < c) || (near_r && near_t) {
        return HTTOPRIGHT as isize;
    }
    if (client_x < c && client_y >= height - c) || (near_l && near_b) {
        return HTBOTTOMLEFT as isize;
    }
    if (client_x >= width - c && client_y >= height - c) || (near_r && near_b) {
        return HTBOTTOMRIGHT as isize;
    }
    if near_l {
        return HTLEFT as isize;
    }
    if near_r {
        return HTRIGHT as isize;
    }
    if near_t {
        return HTTOP as isize;
    }
    if near_b {
        return HTBOTTOM as isize;
    }
    HTCLIENT as isize
}

/// 统一无边框非客户区与键盘防抢焦消息拦截器。
/// 返回 `Some(LRESULT)` 表示已完整消费，返回 `None` 表示交由窗口自有逻辑继续处理。
pub fn handle_frameless_chrome_message(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
    spec: FramelessChromeSpec,
) -> Option<LRESULT> {
    unsafe {
        match msg {
            WM_ERASEBKGND => Some(LRESULT(1)),
            WM_NCCALCSIZE => {
                if wparam.0 != 0 && lparam.0 != 0 && IsZoomed(hwnd).as_bool() {
                    let params = &mut *(lparam.0 as *mut NCCALCSIZE_PARAMS);
                    let hmon = MonitorFromRect(&params.rgrc[0], MONITOR_DEFAULTTONEAREST);
                    let mut mi = MONITORINFO {
                        cbSize: std::mem::size_of::<MONITORINFO>() as u32,
                        ..Default::default()
                    };
                    if GetMonitorInfoW(hmon, &mut mi).as_bool() {
                        params.rgrc[0] = mi.rcWork;
                    }
                }
                Some(LRESULT(0))
            }
            WM_NCACTIVATE => {
                if !IsIconic(hwnd).as_bool() {
                    return Some(DefWindowProcW(hwnd, msg, wparam, LPARAM(-1)));
                }
                None
            }
            WM_NCPAINT => {
                if !should_use_win11_hardware_corners() {
                    return Some(LRESULT(0));
                }
                None
            }
            WM_SYSCOMMAND => {
                let cmd = (wparam.0 as u32) & 0xFFF0;
                if cmd == SC_KEYMENU || cmd == SC_CONTEXTHELP {
                    return Some(LRESULT(0));
                }
                None
            }
            WM_MENUCHAR => Some(LRESULT(((MNC_CLOSE as usize) << 16) as isize)),
            WM_HELP => Some(LRESULT(1)),
            WM_MOUSEACTIVATE => {
                if spec.no_activate {
                    return Some(LRESULT(MA_NOACTIVATE as isize));
                }
                None
            }
            WM_DWMCOMPOSITIONCHANGED => {
                refresh_frameless_chrome_from_window(hwnd, spec.dark, spec.radius_dip);
                None
            }
            WM_DPICHANGED => {
                if lparam.0 != 0 {
                    let suggested = *(lparam.0 as *const RECT);
                    let w = (suggested.right - suggested.left).max(120);
                    let h = (suggested.bottom - suggested.top).max(64);
                    let _ = SetWindowPos(
                        hwnd,
                        None,
                        suggested.left,
                        suggested.top,
                        w,
                        h,
                        SWP_NOZORDER | SWP_NOACTIVATE | SWP_FRAMECHANGED,
                    );
                    apply_frameless_chrome(hwnd, spec.dark, w, h, false, spec.radius_dip);
                }
                Some(LRESULT(0))
            }
            WM_GETMINMAXINFO => {
                if lparam.0 != 0 {
                    let mmi = &mut *(lparam.0 as *mut MINMAXINFO);
                    let scale = window_dpi(hwnd) as f32 / 96.0;
                    mmi.ptMinTrackSize.x = (spec.min_width_dip as f32 * scale).round() as i32;
                    mmi.ptMinTrackSize.y = (spec.min_height_dip as f32 * scale).round() as i32;
                    let hmon = MonitorFromWindow(hwnd, MONITOR_DEFAULTTONEAREST);
                    let mut mi = MONITORINFO {
                        cbSize: std::mem::size_of::<MONITORINFO>() as u32,
                        ..Default::default()
                    };
                    if GetMonitorInfoW(hmon, &mut mi).as_bool() {
                        mmi.ptMaxPosition.x = mi.rcWork.left - mi.rcMonitor.left;
                        mmi.ptMaxPosition.y = mi.rcWork.top - mi.rcMonitor.top;
                        mmi.ptMaxSize.x = mi.rcWork.right - mi.rcWork.left;
                        mmi.ptMaxSize.y = mi.rcWork.bottom - mi.rcWork.top;
                    }
                    return Some(LRESULT(0));
                }
                None
            }
            WM_NCHITTEST => {
                if !spec.resizable || IsZoomed(hwnd).as_bool() {
                    return Some(LRESULT(HTCLIENT as isize));
                }
                let sx = (lparam.0 & 0xFFFF) as i16 as i32;
                let sy = ((lparam.0 >> 16) & 0xFFFF) as i16 as i32;
                let mut pt = POINT { x: sx, y: sy };
                let _ = ScreenToClient(hwnd, &mut pt);
                let mut rc = RECT::default();
                if GetWindowRect(hwnd, &mut rc).is_ok() {
                    let w = (rc.right - rc.left).max(1);
                    let h = (rc.bottom - rc.top).max(1);
                    let scale = window_dpi(hwnd) as f32 / 96.0;
                    let edge = (6.0 * scale).round() as i32;
                    let corner = (10.0 * scale).round() as i32;
                    return Some(LRESULT(hit_test_8way(pt.x, pt.y, w, h, edge, corner)));
                }
                Some(LRESULT(HTCLIENT as isize))
            }
            _ => None,
        }
    }
}

/// 更新已存在窗口的物理尺寸、位置与置顶状态（可选静默不抢焦）
pub fn position_frameless_window(
    hwnd: HWND,
    rect: RectI,
    topmost: bool,
    no_activate: bool,
) {
    if hwnd.0.is_null() || !unsafe { IsWindow(Some(hwnd)).as_bool() } {
        return;
    }
    let flags = if no_activate {
        SWP_NOACTIVATE
    } else {
        SET_WINDOW_POS_FLAGS(0)
    };
    let z = if topmost { HWND_TOPMOST } else { HWND_NOTOPMOST };
    unsafe {
        let _ = SetWindowPos(
            hwnd,
            Some(z),
            rect.left,
            rect.top,
            rect.width().max(120),
            rect.height().max(64),
            flags,
        );
    }
}

// ─────────────────────────────────────────────────────────────────────────────
// 2x2 超采样 SDF 高清张开/握紧矢量抓手 HCURSOR 缓存（与全仓桌面交互手感 100% 统一）
// ─────────────────────────────────────────────────────────────────────────────

#[derive(Default)]
struct CursorPalette {
    grab_cursors_by_size: HashMap<u32, (isize, isize)>,
}

impl CursorPalette {
    fn clear(&mut self) {
        for (_, (open_h, closed_h)) in self.grab_cursors_by_size.drain() {
            unsafe {
                if open_h != 0 {
                    let _ = DestroyIcon(HICON(open_h as *mut c_void));
                }
                if closed_h != 0 {
                    let _ = DestroyIcon(HICON(closed_h as *mut c_void));
                }
            }
        }
    }
}

impl Drop for CursorPalette {
    fn drop(&mut self) {
        self.clear();
    }
}

/// 冷路径彻底释放线程本地缓存的自定义抓手 HCURSOR（归零 GDI 句柄）
pub fn release_cached_cursors() {
    CURSOR_PALETTE.with(|c| {
        if let Ok(mut pal) = c.try_borrow_mut() {
            pal.clear();
        }
    });
}

/// 根据逻辑光标类型设置当前窗口光标（支持 DPI 感知高清张开/握紧抓手）
pub fn apply_native_cursor(hwnd: HWND, kind: NativeCursorKind) {
    unsafe {
        match kind {
            NativeCursorKind::Arrow => {
                if let Ok(hc) = LoadCursorW(None, IDC_ARROW) {
                    let _ = SetCursor(Some(hc));
                }
            }
            NativeCursorKind::Hand => {
                if let Ok(hc) = LoadCursorW(None, IDC_HAND) {
                    let _ = SetCursor(Some(hc));
                }
            }
            NativeCursorKind::IBeam => {
                if let Ok(hc) = LoadCursorW(None, IDC_IBEAM) {
                    let _ = SetCursor(Some(hc));
                }
            }
            NativeCursorKind::ColResize => {
                if let Ok(hc) = LoadCursorW(None, IDC_SIZEWE) {
                    let _ = SetCursor(Some(hc));
                }
            }
            NativeCursorKind::Grab | NativeCursorKind::Grabbing => {
                let grabbing = matches!(kind, NativeCursorKind::Grabbing);
                if let Some(hc) = resolve_grab_hcursor_for_hwnd(hwnd, grabbing) {
                    let _ = SetCursor(Some(hc));
                } else if let Ok(hc) = LoadCursorW(None, IDC_ARROW) {
                    let _ = SetCursor(Some(hc));
                }
            }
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
    let h = clamp_finite_f32((pax * bax + pay * bay) / denom, 0.0, 1.0);
    let dx = pax - bax * h;
    let dy = pay - bay * h;
    (dx * dx + dy * dy).sqrt() - r
}

#[inline]
fn sd_round_box(px: f32, py: f32, cx: f32, cy: f32, hx: f32, hy: f32, r: f32) -> f32 {
    let qx = (px - cx).abs() - (hx - r).max(0.0);
    let qy = (py - cy).abs() - (hy - r).max(0.0);
    let ox = qx.max(0.0);
    let oy = qy.max(0.0);
    (ox * ox + oy * oy).sqrt() + qx.max(qy).min(0.0) - r
}

fn eval_hand_cursor_sdf(x: f32, y: f32, grabbing: bool) -> (f32, f32) {
    if !grabbing {
        let palm = sd_round_box(x, y, 12.1, 14.8, 4.35, 3.85, 2.35);
        let wrist = sd_round_box(x, y, 12.2, 18.2, 3.15, 1.9, 1.45);
        let thumb = sd_capsule(x, y, 8.3, 15.8, 4.9, 12.1, 1.18);
        let idx_f = sd_capsule(x, y, 8.5, 11.4, 8.15, 5.25, 1.12);
        let mid_f = sd_capsule(x, y, 10.9, 10.9, 10.85, 4.05, 1.14);
        let rng_f = sd_capsule(x, y, 13.3, 11.1, 13.55, 4.75, 1.12);
        let pnk_f = sd_capsule(x, y, 15.5, 12.3, 16.05, 7.15, 1.02);
        let body = palm
            .min(wrist)
            .min(thumb)
            .min(idx_f)
            .min(mid_f)
            .min(rng_f)
            .min(pnk_f);
        let c1 = sd_capsule(x, y, 9.65, 8.5, 9.7, 12.3, 0.36);
        let c2 = sd_capsule(x, y, 12.1, 8.0, 12.1, 12.2, 0.36);
        let c3 = sd_capsule(x, y, 14.45, 9.0, 14.4, 12.6, 0.36);
        (body, c1.min(c2).min(c3))
    } else {
        let fist = sd_round_box(x, y, 12.2, 14.1, 4.45, 3.65, 2.5);
        let wrist = sd_round_box(x, y, 12.3, 17.5, 3.2, 1.75, 1.35);
        let thumb = sd_capsule(x, y, 8.2, 14.8, 6.1, 11.7, 1.28);
        let k1 = sd_capsule(x, y, 8.6, 11.3, 8.6, 8.75, 1.24);
        let k2 = sd_capsule(x, y, 10.95, 11.0, 10.95, 8.35, 1.26);
        let k3 = sd_capsule(x, y, 13.3, 11.2, 13.3, 8.75, 1.24);
        let k4 = sd_capsule(x, y, 15.45, 11.9, 15.55, 9.7, 1.14);
        let body = fist
            .min(wrist)
            .min(thumb)
            .min(k1)
            .min(k2)
            .min(k3)
            .min(k4);
        let c1 = sd_capsule(x, y, 9.75, 8.9, 9.75, 12.4, 0.38);
        let c2 = sd_capsule(x, y, 12.1, 8.6, 12.1, 12.3, 0.38);
        let c3 = sd_capsule(x, y, 14.4, 9.2, 14.4, 12.5, 0.38);
        (body, c1.min(c2).min(c3))
    }
}

/// 2x2 超采样生成 32-bit BGRA 抗锯齿抓手光标像素缓冲
pub fn rasterize_hand_cursor_bgra(size_px: u32, grabbing: bool) -> Vec<u8> {
    let dim = clamp_i32_safe(size_px as i32, 24, 96) as u32;
    let mut bgra = vec![0u8; (dim as usize) * (dim as usize) * 4];
    let scale = 24.0 / (dim as f32);
    let outline_w = 1.08_f32;
    let aa_w = (scale * 0.85).max(0.35);

    let smoothstep = |e0: f32, e1: f32, v: f32| -> f32 {
        let t = clamp_finite_f32((v - e0) / (e1 - e0), 0.0, 1.0);
        t * t * (3.0 - 2.0 * t)
    };

    for py in 0..dim {
        for px in 0..dim {
            let mut acc_r = 0.0_f32;
            let mut acc_g = 0.0_f32;
            let mut acc_b = 0.0_f32;
            let mut acc_a = 0.0_f32;

            for sy in 0..2 {
                for sx in 0..2 {
                    let fx = (px as f32 + 0.25 + 0.5 * sx as f32) * scale;
                    let fy = (py as f32 + 0.25 + 0.5 * sy as f32) * scale;
                    let (d_body, d_crease) = eval_hand_cursor_sdf(fx, fy, grabbing);
                    let (d_shadow, _) = eval_hand_cursor_sdf(fx - 0.35, fy - 0.85, grabbing);

                    let shadow_a = (1.0 - smoothstep(0.6, outline_w + 1.35, d_shadow)) * 0.24;
                    let mut out_r = 0.0_f32;
                    let mut out_g = 0.0_f32;
                    let mut out_b = 0.0_f32;
                    let mut out_a = shadow_a;

                    let stroke_cov = 1.0 - smoothstep(outline_w - aa_w, outline_w + aa_w, d_body);
                    if stroke_cov > 0.0 {
                        let inv = 1.0 - stroke_cov;
                        out_r = (20.0 / 255.0) * stroke_cov + out_r * inv;
                        out_g = (22.0 / 255.0) * stroke_cov + out_g * inv;
                        out_b = (26.0 / 255.0) * stroke_cov + out_b * inv;
                        out_a = stroke_cov + out_a * inv;
                    }

                    let fill_cov = 1.0 - smoothstep(-aa_w, aa_w, d_body);
                    if fill_cov > 0.0 {
                        let crease_cov =
                            (1.0 - smoothstep(-aa_w * 0.7, aa_w * 0.7, d_crease)) * 0.78;
                        let fr = 1.0 * (1.0 - crease_cov) + (28.0 / 255.0) * crease_cov;
                        let fg = 1.0 * (1.0 - crease_cov) + (32.0 / 255.0) * crease_cov;
                        let fb = 1.0 * (1.0 - crease_cov) + (38.0 / 255.0) * crease_cov;
                        let inv = 1.0 - fill_cov;
                        out_r = fr * fill_cov + out_r * inv;
                        out_g = fg * fill_cov + out_g * inv;
                        out_b = fb * fill_cov + out_b * inv;
                        out_a = fill_cov + out_a * inv;
                    }

                    acc_r += out_r;
                    acc_g += out_g;
                    acc_b += out_b;
                    acc_a += out_a;
                }
            }

            let a = clamp_finite_f32(acc_a * 0.25, 0.0, 1.0);
            let idx = ((py * dim + px) as usize) * 4;
            if a > 0.002 {
                let inv_a = 1.0 / (a * 4.0);
                bgra[idx] = (clamp_finite_f32(acc_b * inv_a, 0.0, 1.0) * 255.0).round() as u8;
                bgra[idx + 1] = (clamp_finite_f32(acc_g * inv_a, 0.0, 1.0) * 255.0).round() as u8;
                bgra[idx + 2] = (clamp_finite_f32(acc_r * inv_a, 0.0, 1.0) * 255.0).round() as u8;
                bgra[idx + 3] = (a * 255.0).round() as u8;
            }
        }
    }
    bgra
}

pub fn create_hand_hcursor_for_size(size_px: u32, grabbing: bool) -> isize {
    let dim = clamp_i32_safe(size_px as i32, 24, 96) as u32;
    let bgra = rasterize_hand_cursor_bgra(dim, grabbing);
    unsafe {
        let bmi = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER {
                biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: dim as i32,
                biHeight: -(dim as i32),
                biPlanes: 1,
                biBitCount: 32,
                biCompression: BI_RGB.0,
                ..Default::default()
            },
            ..Default::default()
        };
        let mut bits: *mut c_void = std::ptr::null_mut();
        let Ok(color_bmp) =
            CreateDIBSection(None, &bmi, DIB_RGB_COLORS, &mut bits, None, 0)
        else {
            return 0;
        };
        if color_bmp.0.is_null() || bits.is_null() {
            if !color_bmp.0.is_null() {
                let _ = DeleteObject(color_bmp.into());
            }
            return 0;
        }
        std::ptr::copy_nonoverlapping(bgra.as_ptr(), bits as *mut u8, bgra.len());

        let mask_stride = ((dim as usize).div_ceil(16)) * 2;
        let mask_zeros = vec![0u8; mask_stride * (dim as usize)];
        let mask_bmp: HBITMAP = CreateBitmap(
            dim as i32,
            dim as i32,
            1,
            1,
            Some(mask_zeros.as_ptr() as *const c_void),
        );
        if mask_bmp.0.is_null() {
            let _ = DeleteObject(color_bmp.into());
            return 0;
        }

        let hotspot = dim / 2;
        let icon_info = ICONINFO {
            fIcon: false.into(),
            xHotspot: hotspot,
            yHotspot: hotspot,
            hbmMask: mask_bmp,
            hbmColor: color_bmp,
        };
        let created = CreateIconIndirect(&icon_info);
        let _ = DeleteObject(color_bmp.into());
        let _ = DeleteObject(mask_bmp.into());
        match created {
            Ok(hicon) if !hicon.0.is_null() => hicon.0 as isize,
            _ => 0,
        }
    }
}

fn resolve_grab_hcursor_for_hwnd(hwnd: HWND, grabbing: bool) -> Option<HCURSOR> {
    let dpi = window_dpi(hwnd);
    let target_size = unsafe {
        let sm = GetSystemMetricsForDpi(SM_CXCURSOR, dpi);
        if (24..=96).contains(&sm) {
            sm as u32
        } else {
            clamp_i32_safe((32.0 * (dpi as f32 / 96.0)).round() as i32, 32, 64) as u32
        }
    };
    let raw = CURSOR_PALETTE.with(|c| {
        let mut pal = c.borrow_mut();
        let pair = pal.grab_cursors_by_size.entry(target_size).or_insert_with(|| {
            (
                create_hand_hcursor_for_size(target_size, false),
                create_hand_hcursor_for_size(target_size, true),
            )
        });
        if grabbing { pair.1 } else { pair.0 }
    });
    if raw != 0 {
        Some(HCURSOR(raw as *mut c_void))
    } else {
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn frameless_popup_style_never_contains_caption_and_preserves_8way_resize() {
        let resizable = build_frameless_popup_style(true).0;
        assert_eq!(resizable & WS_CAPTION.0, 0);
        assert_eq!(resizable & WS_DLGFRAME.0, 0);
        assert_eq!(resizable & WS_BORDER.0, 0);
        assert_eq!(resizable & WS_SYSMENU.0, 0);
        assert_ne!(resizable & WS_POPUP.0, 0);
        assert_ne!(resizable & WS_THICKFRAME.0, 0);
        assert_ne!(resizable & WS_CLIPCHILDREN.0, 0);
        assert_ne!(resizable & WS_CLIPSIBLINGS.0, 0);

        let fixed = build_frameless_popup_style(false).0;
        assert_eq!(fixed & WS_CAPTION.0, 0);
        assert_eq!(fixed & WS_THICKFRAME.0, 0);

        let ex = build_frameless_popup_ex_style(true, true, true).0;
        assert_eq!(ex & WS_EX_WINDOWEDGE.0, 0);
        assert_eq!(ex & WS_EX_DLGMODALFRAME.0, 0);
        assert_eq!(ex & WS_EX_CLIENTEDGE.0, 0);
        assert_ne!(ex & WS_EX_TOOLWINDOW.0, 0);
        assert_ne!(ex & WS_EX_TOPMOST.0, 0);
        assert_ne!(ex & WS_EX_NOACTIVATE.0, 0);
    }

    #[test]
    fn hit_test_8way_covers_all_edges_corners_and_client() {
        assert_eq!(hit_test_8way(2, 2, 800, 600, 6, 10), HTTOPLEFT as isize);
        assert_eq!(hit_test_8way(798, 2, 800, 600, 6, 10), HTTOPRIGHT as isize);
        assert_eq!(hit_test_8way(2, 598, 800, 600, 6, 10), HTBOTTOMLEFT as isize);
        assert_eq!(hit_test_8way(798, 598, 800, 600, 6, 10), HTBOTTOMRIGHT as isize);
        assert_eq!(hit_test_8way(400, 2, 800, 600, 6, 10), HTTOP as isize);
        assert_eq!(hit_test_8way(400, 598, 800, 600, 6, 10), HTBOTTOM as isize);
        assert_eq!(hit_test_8way(2, 300, 800, 600, 6, 10), HTLEFT as isize);
        assert_eq!(hit_test_8way(798, 300, 800, 600, 6, 10), HTRIGHT as isize);
        assert_eq!(hit_test_8way(400, 300, 800, 600, 6, 10), HTCLIENT as isize);
    }

    #[test]
    fn rasterizes_antialiased_open_and_closed_grab_hand_cursors() {
        for (dim, grabbing) in [(32u32, false), (32u32, true), (48u32, false), (48u32, true)] {
            let bgra = rasterize_hand_cursor_bgra(dim, grabbing);
            assert_eq!(bgra.len(), (dim as usize) * (dim as usize) * 4);
            for (cx, cy) in [(0, 0), (dim - 1, 0), (0, dim - 1), (dim - 1, dim - 1)] {
                let idx = ((cy * dim + cx) as usize) * 4;
                assert_eq!(bgra[idx + 3], 0);
            }
            let raw = create_hand_hcursor_for_size(dim, grabbing);
            assert_ne!(raw, 0);
            unsafe {
                assert!(DestroyIcon(HICON(raw as *mut c_void)).is_ok());
            }
        }
    }
}

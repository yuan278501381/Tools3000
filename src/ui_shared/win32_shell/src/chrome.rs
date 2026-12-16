// ─────────────────────────────────────────────────────────────────────────────
// chrome.rs — 跨 UI 引擎纯 Win32 无边框窗口壳层底座 (零 Slint / 零 GPUI 依赖)
//
// 一次打磨，Slint / GPUI / 原生独立进程全仓共享：
//   1. 彻底补齐 WS_THICKFRAME | WS_SYSMENU | WS_MINIMIZEBOX | WS_MAXIMIZEBOX，
//      保障所有可调无边框应用窗 100% 具备原生 8 向缩放、Aero Snap 与 Win+方向键；
//   2. Win11 DWM 硬件圆角 + Win10/Server/RDP SetWindowRgn 双保险，且严禁在 Win11
//      DWM 合成态叠加 SetWindowRgn 或无条件截断 WM_NCPAINT 导致旧式标题栏闪现；
//   3. 跨进程前景激活破锁 (force_foreground_window)，杜绝窗口卡在任务栏闪烁；
//   4. 跨混合 DPI 显示器两阶段零漂移落位 + 托盘外点退场看门狗 + 中文 IME 探针。
// ─────────────────────────────────────────────────────────────────────────────

use std::cell::RefCell;
use std::collections::HashMap;
use std::sync::{Mutex, OnceLock};

use serde::{Deserialize, Serialize};
use windows::Win32::Foundation::{COLORREF, HWND, LPARAM, LRESULT, POINT, RECT, WPARAM};
use windows::Win32::Graphics::Dwm::{
    DwmExtendFrameIntoClientArea, DwmIsCompositionEnabled, DwmSetWindowAttribute,
    DWMWA_BORDER_COLOR, DWMWA_USE_IMMERSIVE_DARK_MODE, DWMWA_WINDOW_CORNER_PREFERENCE,
    DWMWCP_DONOTROUND, DWMWCP_ROUND, DWMWINDOWATTRIBUTE, DWM_WINDOW_CORNER_PREFERENCE,
};
use windows::Win32::System::SystemInformation::OSVERSIONINFOW;
use crate::hardware_probe::{probe_windows_gpu_environment, GpuAdapterClass, RenderFallbackPolicy};
use windows::Win32::Graphics::Gdi::{
    CreateRoundRectRgn, GetMonitorInfoW, MonitorFromWindow, SetWindowRgn, MONITORINFO,
    MONITOR_DEFAULTTONEAREST,
};
use windows::Win32::System::Threading::{AttachThreadInput, GetCurrentThreadId};
use windows::Win32::UI::Controls::MARGINS;
use windows::Win32::UI::HiDpi::GetDpiForWindow;
use windows::Win32::UI::Input::Ime::{
    ImmGetCompositionStringW, ImmGetContext, ImmReleaseContext, GCS_COMPSTR,
};
use windows::Win32::UI::Input::KeyboardAndMouse::{
    GetAsyncKeyState, SetFocus, VK_LBUTTON, VK_MBUTTON, VK_RBUTTON,
};
use windows::Win32::UI::Shell::{DefSubclassProc, RemoveWindowSubclass, SetWindowSubclass};
use windows::Win32::UI::WindowsAndMessaging::{
    BringWindowToTop, GetCursorPos, GetForegroundWindow, GetWindowLongPtrW, GetWindowRect,
    GetWindowThreadProcessId, IsIconic, IsWindow, IsZoomed, SetForegroundWindow,
    SetWindowLongPtrW, SetWindowPos, ShowWindow, ShowWindowAsync, SwitchToThisWindow, GWL_EXSTYLE, GWL_STYLE,
    HTBOTTOM, HTBOTTOMLEFT, HTBOTTOMRIGHT, HTCLIENT, HTLEFT, HTRIGHT, HTTOP, HTTOPLEFT,
    HTTOPRIGHT, HWND_NOTOPMOST, HWND_TOPMOST, SET_WINDOW_POS_FLAGS, SIZE_MINIMIZED, SWP_FRAMECHANGED,
    SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOSIZE, SWP_NOZORDER, SW_HIDE, SW_MAXIMIZE, SW_RESTORE,
    SW_SHOW, SW_SHOWMAXIMIZED, WM_DWMCOMPOSITIONCHANGED, WM_DPICHANGED, WM_IME_COMPOSITION,
    WM_IME_ENDCOMPOSITION, WM_IME_STARTCOMPOSITION, WM_NCACTIVATE, WM_NCCALCSIZE, WM_NCHITTEST,
    WM_NCDESTROY, WM_NCPAINT, WM_SIZE, WS_CAPTION, WS_CLIPCHILDREN, WS_CLIPSIBLINGS,
    WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW, WS_EX_TOPMOST, WS_MAXIMIZEBOX, WS_MINIMIZEBOX, WS_POPUP,
    WS_SYSMENU, WS_THICKFRAME,
};

const UNIVERSAL_SUBCLASS_ID: usize = 0x7330_0057;

#[derive(Debug, Clone)]
pub struct UniversalWindowChromeConfig {
    pub dark: bool,
    pub radius_dip: f32,
    pub is_popup_style: bool,
    pub resizable: bool,
    pub resize_border_dip: f32,
    pub topmost: bool,
    pub tool_window: bool,
    pub no_activate: bool,
}

impl Default for UniversalWindowChromeConfig {
    fn default() -> Self {
        Self {
            dark: true,
            radius_dip: 12.0,
            is_popup_style: false,
            resizable: true,
            resize_border_dip: 6.0,
            topmost: false,
            tool_window: false,
            no_activate: false,
        }
    }
}

struct SubclassState {
    cfg: UniversalWindowChromeConfig,
    using_win10_rgn: bool,
    ime_composing: bool,
}

thread_local! {
    static SUBCLASS_STATES: RefCell<HashMap<isize, SubclassState>> = RefCell::new(HashMap::new());
}

#[inline]
pub fn window_dpi_scale(hwnd: HWND) -> f32 {
    if hwnd.0.is_null() {
        return 1.0;
    }
    let dpi = unsafe { GetDpiForWindow(hwnd) };
    if dpi == 0 {
        1.0
    } else {
        dpi as f32 / 96.0
    }
}

#[inline]
pub fn is_window_maximized(hwnd: HWND) -> bool {
    if hwnd.0.is_null() {
        return false;
    }
    unsafe { IsZoomed(hwnd).as_bool() }
}

/// 纯函数：计算窗口 8 向缩放边缘命中码（可 100% 单元测试防回退）
pub fn hit_test_8way_rect(
    cursor_x: i32,
    cursor_y: i32,
    left: i32,
    top: i32,
    right: i32,
    bottom: i32,
    border_px: i32,
) -> u32 {
    if border_px <= 0 || right <= left || bottom <= top {
        return HTCLIENT;
    }
    let on_left = cursor_x >= left && cursor_x < left + border_px;
    let on_right = cursor_x < right && cursor_x >= right - border_px;
    let on_top = cursor_y >= top && cursor_y < top + border_px;
    let on_bottom = cursor_y < bottom && cursor_y >= bottom - border_px;

    match (on_left, on_right, on_top, on_bottom) {
        (true, _, true, _) => HTTOPLEFT,
        (_, true, true, _) => HTTOPRIGHT,
        (true, _, _, true) => HTBOTTOMLEFT,
        (_, true, _, true) => HTBOTTOMRIGHT,
        (true, _, _, _) => HTLEFT,
        (_, true, _, _) => HTRIGHT,
        (_, _, true, _) => HTTOP,
        (_, _, _, true) => HTBOTTOM,
        _ => HTCLIENT,
    }
}

/// 纯函数：计算无边框应用窗应有的 Win32 GWL_STYLE 位
pub fn compute_frameless_style_bits(current_style: isize, is_popup_style: bool, resizable: bool) -> isize {
    let mut style = current_style;
    if is_popup_style {
        let strip = (WS_CAPTION.0
            | WS_THICKFRAME.0
            | WS_SYSMENU.0
            | WS_MINIMIZEBOX.0
            | WS_MAXIMIZEBOX.0) as isize;
        style &= !strip;
        style |= (WS_POPUP.0 | WS_CLIPCHILDREN.0 | WS_CLIPSIBLINGS.0) as isize;
    } else {
        // 关键修复：无边框独立应用窗必须保留 WS_THICKFRAME + WS_SYSMENU + MIN/MAXBOX，
        // 否则 Windows 将彻底禁用 8 向缩放、Aero Snap 与 Win+方向键分屏！
        style &= !(WS_CAPTION.0 as isize);
        style &= !(WS_POPUP.0 as isize);
        style |= (WS_CLIPCHILDREN.0 | WS_CLIPSIBLINGS.0 | WS_SYSMENU.0 | WS_MINIMIZEBOX.0) as isize;
        if resizable {
            style |= (WS_THICKFRAME.0 | WS_MAXIMIZEBOX.0) as isize;
        } else {
            style &= !((WS_THICKFRAME.0 | WS_MAXIMIZEBOX.0) as isize);
        }
    }
    style
}

fn apply_win10_round_region(hwnd: HWND, radius_dip: f32) {
    unsafe {
        let mut rc = RECT::default();
        if GetWindowRect(hwnd, &mut rc).is_err() {
            return;
        }
        let w = rc.right - rc.left;
        let h = rc.bottom - rc.top;
        if w <= 0 || h <= 0 {
            return;
        }
        let diam = ((radius_dip * window_dpi_scale(hwnd) * 2.0).round() as i32).max(2);
        let rgn = CreateRoundRectRgn(0, 0, w + 1, h + 1, diam, diam);
        if !rgn.0.is_null() {
            let _ = SetWindowRgn(hwnd, rgn, false);
        }
    }
}

/// 跨 Win10 / Win11 / Server / RDP 通用无边框圆角与 8 向缩放双保险
pub fn apply_universal_chrome(hwnd: HWND, cfg: &UniversalWindowChromeConfig) {
    if hwnd.0.is_null() || !unsafe { IsWindow(hwnd).as_bool() } {
        return;
    }
    let raw = hwnd.0 as isize;
    unsafe {
        let cur_style = GetWindowLongPtrW(hwnd, GWL_STYLE);
        let next_style = compute_frameless_style_bits(cur_style, cfg.is_popup_style, cfg.resizable);
        if next_style != cur_style {
            SetWindowLongPtrW(hwnd, GWL_STYLE, next_style);
        }

        let mut ex = GetWindowLongPtrW(hwnd, GWL_EXSTYLE);
        if cfg.tool_window {
            ex |= WS_EX_TOOLWINDOW.0 as isize;
        } else {
            ex &= !(WS_EX_TOOLWINDOW.0 as isize);
        }
        if cfg.no_activate {
            ex |= WS_EX_NOACTIVATE.0 as isize;
        } else {
            ex &= !(WS_EX_NOACTIVATE.0 as isize);
        }
        if cfg.topmost {
            ex |= WS_EX_TOPMOST.0 as isize;
        } else {
            ex &= !(WS_EX_TOPMOST.0 as isize);
        }
        SetWindowLongPtrW(hwnd, GWL_EXSTYLE, ex);

        let dark_val: i32 = if cfg.dark { 1 } else { 0 };
        let _ = DwmSetWindowAttribute(
            hwnd,
            DWMWA_USE_IMMERSIVE_DARK_MODE,
            (&dark_val as *const i32).cast(),
            std::mem::size_of::<i32>() as u32,
        );

        let border_color: COLORREF = if cfg.dark {
            COLORREF(0x003B_2C25) // #252C3B
        } else {
            COLORREF(0x00EF_E6E2) // #E2E6EF
        };
        let _ = DwmSetWindowAttribute(
            hwnd,
            DWMWA_BORDER_COLOR,
            (&border_color as *const COLORREF).cast(),
            std::mem::size_of::<COLORREF>() as u32,
        );

        // 保留 1px DWM 玻璃阴影边沿（确保无边框下仍有优雅系统阴影与 Win11 硬件圆角）
        if !cfg.is_popup_style {
            let margins = MARGINS {
                cxLeftWidth: 0,
                cxRightWidth: 0,
                cyTopHeight: 1,
                cyBottomHeight: 0,
            };
            let _ = DwmExtendFrameIntoClientArea(hwnd, &margins);
        }

        let maximized = IsZoomed(hwnd).as_bool();
        let dwm_enabled = DwmIsCompositionEnabled().map(|b| b.as_bool()).unwrap_or(false);
        let pref: DWM_WINDOW_CORNER_PREFERENCE = if maximized {
            DWMWCP_DONOTROUND
        } else {
            DWMWCP_ROUND
        };
        let dwm_round_ok = dwm_enabled
            && DwmSetWindowAttribute(
                hwnd,
                DWMWA_WINDOW_CORNER_PREFERENCE,
                (&pref as *const DWM_WINDOW_CORNER_PREFERENCE).cast(),
                std::mem::size_of::<DWM_WINDOW_CORNER_PREFERENCE>() as u32,
            )
            .is_ok();

        let using_rgn = if maximized || dwm_round_ok {
            let _ = SetWindowRgn(hwnd, None, false);
            false
        } else {
            apply_win10_round_region(hwnd, cfg.radius_dip);
            true
        };

        SUBCLASS_STATES.with(|cell| {
            if let Ok(mut map) = cell.try_borrow_mut() {
                if let Some(st) = map.get_mut(&raw) {
                    st.cfg = cfg.clone();
                    st.using_win10_rgn = using_rgn;
                }
            }
        });

        let insert_after = if cfg.topmost { HWND_TOPMOST } else { HWND_NOTOPMOST };
        let _ = SetWindowPos(
            hwnd,
            insert_after,
            0,
            0,
            0,
            0,
            SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE | SWP_FRAMECHANGED,
        );
    }
}

unsafe extern "system" fn universal_frameless_subclass_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
    _uid: usize,
    _ref_data: usize,
) -> LRESULT {
    let raw = hwnd.0 as isize;
    match msg {
        WM_NCCALCSIZE => {
            // 无论 wParam 真假一律返回 0，让整个窗口矩形归客户区绘制，消除系统标题栏残影
            return LRESULT(0);
        }
        WM_NCACTIVATE => {
            if !IsIconic(hwnd).as_bool() {
                return LRESULT(1);
            }
        }
        WM_NCPAINT => {
            let using_rgn = SUBCLASS_STATES.with(|cell| {
                cell.try_borrow()
                    .ok()
                    .and_then(|m| m.get(&raw).map(|s| s.using_win10_rgn))
                    .unwrap_or(false)
            });
            // 严禁在 DWM 合成开启时无条件截断 WM_NCPAINT，仅在非 DWM/Win10 RGN 回退态截断
            if using_rgn {
                return LRESULT(0);
            }
        }
        WM_NCHITTEST => {
            let (resizable, border_dip) = SUBCLASS_STATES.with(|cell| {
                cell.try_borrow()
                    .ok()
                    .and_then(|m| m.get(&raw).map(|s| (s.cfg.resizable, s.cfg.resize_border_dip)))
                    .unwrap_or((false, 0.0))
            });
            if resizable && border_dip > 0.0 && !IsZoomed(hwnd).as_bool() {
                let mut rc = RECT::default();
                if GetWindowRect(hwnd, &mut rc).is_ok() {
                    let x = (lparam.0 & 0xFFFF) as i16 as i32;
                    let y = ((lparam.0 >> 16) & 0xFFFF) as i16 as i32;
                    let border_px = (border_dip * window_dpi_scale(hwnd)).round().max(5.0) as i32;
                    let hit = hit_test_8way_rect(x, y, rc.left, rc.top, rc.right, rc.bottom, border_px);
                    if hit != HTCLIENT {
                        return LRESULT(hit as isize);
                    }
                }
            }
        }
        WM_DPICHANGED => {
            let res = DefSubclassProc(hwnd, msg, wparam, lparam);
            let cfg_opt = SUBCLASS_STATES.with(|cell| {
                cell.try_borrow()
                    .ok()
                    .and_then(|m| m.get(&raw).map(|s| s.cfg.clone()))
            });
            if let Some(cfg) = cfg_opt {
                apply_universal_chrome(hwnd, &cfg);
            }
            return res;
        }
        WM_DWMCOMPOSITIONCHANGED => {
            let cfg_opt = SUBCLASS_STATES.with(|cell| {
                cell.try_borrow()
                    .ok()
                    .and_then(|m| m.get(&raw).map(|s| s.cfg.clone()))
            });
            if let Some(cfg) = cfg_opt {
                apply_universal_chrome(hwnd, &cfg);
            }
        }
        WM_SIZE => {
            let (using_rgn, radius_dip) = SUBCLASS_STATES.with(|cell| {
                cell.try_borrow()
                    .ok()
                    .and_then(|m| m.get(&raw).map(|s| (s.using_win10_rgn, s.cfg.radius_dip)))
                    .unwrap_or((false, 12.0))
            });
            if using_rgn && wparam.0 != SIZE_MINIMIZED as usize && !IsZoomed(hwnd).as_bool() {
                apply_win10_round_region(hwnd, radius_dip);
            }
        }
        WM_IME_STARTCOMPOSITION => {
            SUBCLASS_STATES.with(|cell| {
                if let Ok(mut map) = cell.try_borrow_mut() {
                    if let Some(s) = map.get_mut(&raw) {
                        s.ime_composing = true;
                    }
                }
            });
        }
        WM_IME_COMPOSITION => {
            let composing = (lparam.0 as u32 & GCS_COMPSTR.0) != 0;
            SUBCLASS_STATES.with(|cell| {
                if let Ok(mut map) = cell.try_borrow_mut() {
                    if let Some(s) = map.get_mut(&raw) {
                        s.ime_composing = composing;
                    }
                }
            });
        }
        WM_IME_ENDCOMPOSITION => {
            SUBCLASS_STATES.with(|cell| {
                if let Ok(mut map) = cell.try_borrow_mut() {
                    if let Some(s) = map.get_mut(&raw) {
                        s.ime_composing = false;
                    }
                }
            });
        }
        WM_NCDESTROY => {
            cleanup_dwm_backdrop_cache(hwnd);
            SUBCLASS_STATES.with(|cell| {
                if let Ok(mut map) = cell.try_borrow_mut() {
                    map.remove(&raw);
                }
            });
            let _ = RemoveWindowSubclass(hwnd, Some(universal_frameless_subclass_proc), UNIVERSAL_SUBCLASS_ID);
        }
        _ => {}
    }
    DefSubclassProc(hwnd, msg, wparam, lparam)
}

/// 为任意无边框 HWND 挂载通用 Win32 8 向缩放/圆角/防闪框/IME 追踪 Subclass
pub fn install_universal_frameless_subclass(hwnd: HWND, cfg: UniversalWindowChromeConfig) -> bool {
    if hwnd.0.is_null() || !unsafe { IsWindow(hwnd).as_bool() } {
        return false;
    }
    let raw = hwnd.0 as isize;
    SUBCLASS_STATES.with(|cell| {
        if let Ok(mut map) = cell.try_borrow_mut() {
            map.insert(
                raw,
                SubclassState {
                    cfg: cfg.clone(),
                    using_win10_rgn: false,
                    ime_composing: false,
                },
            );
        }
    });
    let ok = unsafe {
        SetWindowSubclass(
            hwnd,
            Some(universal_frameless_subclass_proc),
            UNIVERSAL_SUBCLASS_ID,
            0,
        )
        .as_bool()
    };
    apply_universal_chrome(hwnd, &cfg);
    ok
}

pub fn uninstall_universal_frameless_subclass(hwnd: HWND) {
    if hwnd.0.is_null() {
        return;
    }
    let raw = hwnd.0 as isize;
    SUBCLASS_STATES.with(|cell| {
        if let Ok(mut map) = cell.try_borrow_mut() {
            map.remove(&raw);
        }
    });
    unsafe {
        let _ = RemoveWindowSubclass(hwnd, Some(universal_frameless_subclass_proc), UNIVERSAL_SUBCLASS_ID);
    }
}

pub fn apply_window_rect_two_stage(
    hwnd: HWND,
    x: i32,
    y: i32,
    w: i32,
    h: i32,
    topmost: bool,
    no_activate: bool,
) {
    if hwnd.0.is_null() || !unsafe { IsWindow(hwnd).as_bool() } {
        return;
    }
    let set_once = || {
        let mut flags = if topmost { SET_WINDOW_POS_FLAGS(0) } else { SWP_NOZORDER };
        if no_activate {
            flags |= SWP_NOACTIVATE;
        }
        let insert = if topmost { HWND_TOPMOST } else { HWND_NOTOPMOST };
        unsafe {
            let _ = SetWindowPos(hwnd, insert, x, y, w.max(1), h.max(1), flags);
        }
    };
    let prev_dpi = unsafe { GetDpiForWindow(hwnd) };
    set_once();
    let next_dpi = unsafe { GetDpiForWindow(hwnd) };
    if next_dpi != prev_dpi {
        set_once();
    }
}

pub fn center_window_with_dip_size(
    hwnd: HWND,
    width_dip: i32,
    height_dip: i32,
    topmost: bool,
) -> Option<(u32, u32)> {
    if hwnd.0.is_null() || !unsafe { IsWindow(hwnd).as_bool() } {
        return None;
    }
    if is_window_maximized(hwnd) {
        unsafe {
            let _ = ShowWindow(hwnd, SW_RESTORE);
        }
    }
    let scale = window_dpi_scale(hwnd).max(1.0);
    let mon = unsafe { MonitorFromWindow(hwnd, MONITOR_DEFAULTTONEAREST) };
    let mut mi = MONITORINFO {
        cbSize: std::mem::size_of::<MONITORINFO>() as u32,
        ..Default::default()
    };
    let work = if unsafe { GetMonitorInfoW(mon, &mut mi).as_bool() } {
        mi.rcWork
    } else {
        RECT {
            left: 0,
            top: 0,
            right: 1920,
            bottom: 1040,
        }
    };
    let work_w = (work.right - work.left).max(400);
    let work_h = (work.bottom - work.top).max(300);
    let margin = (16.0 * scale).round() as i32;
    let phys_w = ((width_dip.max(480) as f32 * scale).round() as i32).clamp(400, (work_w - margin * 2).max(400));
    let phys_h = ((height_dip.max(360) as f32 * scale).round() as i32).clamp(300, (work_h - margin * 2).max(300));
    let x = work.left + (work_w - phys_w) / 2;
    let y = work.top + (work_h - phys_h) / 2;
    apply_window_rect_two_stage(hwnd, x, y, phys_w, phys_h, topmost, true);
    Some((phys_w as u32, phys_h as u32))
}

pub fn set_window_topmost(hwnd: HWND, topmost: bool) {
    if hwnd.0.is_null() || !unsafe { IsWindow(hwnd).as_bool() } {
        return;
    }
    unsafe {
        let _ = SetWindowPos(
            hwnd,
            if topmost { HWND_TOPMOST } else { HWND_NOTOPMOST },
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
    if is_window_maximized(hwnd) == maximized {
        return;
    }
    unsafe {
        let _ = ShowWindow(hwnd, if maximized { SW_MAXIMIZE } else { SW_RESTORE });
    }
}

pub fn force_hide_hwnd(hwnd: HWND) {
    if hwnd.0.is_null() || !unsafe { IsWindow(hwnd).as_bool() } {
        return;
    }
    // 必须使用 ShowWindowAsync 而非同步 ShowWindow，防止在 GPUI/Slint 回调持有 AppCell/Entity
    // 可变借用期间同步重入 WndProc(WM_ACTIVATE/WM_SHOWWINDOW) 引发 BorrowMutError 静默吞键或卡死。
    unsafe {
        let _ = ShowWindowAsync(hwnd, SW_HIDE);
    }
}

/// 跨进程稳态前台激活与最小化还原（消除窗口卡在任务栏闪烁）
pub fn force_foreground_window(hwnd: HWND, want_maximized: bool, keep_topmost: bool) -> bool {
    if hwnd.0.is_null() || !unsafe { IsWindow(hwnd).as_bool() } {
        return false;
    }
    unsafe {
        let is_iconic = IsIconic(hwnd).as_bool();
        let show_cmd = if want_maximized {
            SW_SHOWMAXIMIZED
        } else if is_iconic {
            SW_RESTORE
        } else {
            SW_SHOW
        };
        let _ = ShowWindow(hwnd, show_cmd);
        let _ = BringWindowToTop(hwnd);
        let _ = SetForegroundWindow(hwnd);
        if GetForegroundWindow() == hwnd {
            let _ = SetFocus(hwnd);
            return true;
        }

        let fg = GetForegroundWindow();
        let cur_tid = GetCurrentThreadId();
        let fg_tid = if !fg.0.is_null() {
            GetWindowThreadProcessId(fg, None)
        } else {
            0
        };
        let attached = fg_tid != 0 && fg_tid != cur_tid && AttachThreadInput(cur_tid, fg_tid, true).as_bool();

        if !keep_topmost {
            let _ = SetWindowPos(hwnd, HWND_TOPMOST, 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE);
            let _ = SetWindowPos(hwnd, HWND_NOTOPMOST, 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE);
        } else {
            let _ = SetWindowPos(hwnd, HWND_TOPMOST, 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE);
        }
        let _ = BringWindowToTop(hwnd);
        let _ = SetForegroundWindow(hwnd);
        let _ = SetFocus(hwnd);

        if attached {
            let _ = AttachThreadInput(cur_tid, fg_tid, false);
        }
        if GetForegroundWindow() != hwnd {
            SwitchToThisWindow(hwnd, true);
            let _ = SetForegroundWindow(hwnd);
        }
        GetForegroundWindow() == hwnd
    }
}

#[inline]
pub fn is_any_mouse_button_down() -> bool {
    unsafe {
        let l = (GetAsyncKeyState(VK_LBUTTON.0 as i32) as u16 & 0x8000) != 0;
        let r = (GetAsyncKeyState(VK_RBUTTON.0 as i32) as u16 & 0x8000) != 0;
        let m = (GetAsyncKeyState(VK_MBUTTON.0 as i32) as u16 & 0x8000) != 0;
        l || r || m
    }
}

pub fn is_cursor_outside_hwnd(hwnd: HWND) -> bool {
    if hwnd.0.is_null() || !unsafe { IsWindow(hwnd).as_bool() } {
        return false;
    }
    unsafe {
        let mut pt = POINT::default();
        let mut rc = RECT::default();
        if GetCursorPos(&mut pt).is_ok() && GetWindowRect(hwnd, &mut rc).is_ok() {
            return pt.x < rc.left || pt.x >= rc.right || pt.y < rc.top || pt.y >= rc.bottom;
        }
    }
    false
}

/// 双保险判断指定窗口当前是否处于中文/东亚 IME 组字态
pub fn is_ime_composing(hwnd: HWND) -> bool {
    if hwnd.0.is_null() {
        return false;
    }
    let raw = hwnd.0 as isize;
    let tracked = SUBCLASS_STATES.with(|cell| {
        cell.try_borrow()
            .ok()
            .and_then(|m| m.get(&raw).map(|s| s.ime_composing))
            .unwrap_or(false)
    });
    if tracked {
        return true;
    }
    unsafe {
        let himc = ImmGetContext(hwnd);
        if himc.0.is_null() {
            return false;
        }
        let bytes = ImmGetCompositionStringW(himc, GCS_COMPSTR, None, 0);
        let _ = ImmReleaseContext(hwnd, himc);
        bytes > 0
    }
}

/// Windows 11 22H2+ (Build >= 22621) 官方 DWM 系统级表面材质枚举（零 SetWindowCompositionAttribute 拖窗掉帧）
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DwmBackdropMode {
    None,
    Mica,
    MicaAlt,
    Acrylic,
}

impl DwmBackdropMode {
    pub fn from_material_id(id: &str) -> Self {
        match id.trim().to_ascii_lowercase().as_str() {
            "mica" => Self::Mica,
            "mica_alt" | "mica-alt" | "micaalt" => Self::MicaAlt,
            "acrylic" | "frosted" | "glass" => Self::Acrylic,
            _ => Self::None,
        }
    }

    #[inline]
    pub const fn dwmsbt_value(self) -> u32 {
        match self {
            Self::None => 1,    // DWMSBT_NONE
            Self::Mica => 2,    // DWMSBT_MAINWINDOW
            Self::Acrylic => 3, // DWMSBT_TRANSIENTWINDOW (Win11 官方满帧系统亚克力)
            Self::MicaAlt => 4, // DWMSBT_TABBEDWINDOW
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BackdropCapabilityReport {
    pub windows_build: u32,
    pub dwm_composition_enabled: bool,
    pub is_software_or_remote: bool,
    pub supports_win11_backdrop: bool,
    pub summary_zh: String,
}

/// 通过 ntdll!RtlGetVersion 读取真实 Windows 内核 Build 号（不受清单虚拟化欺骗，x64 / ARM64 通用）
pub fn query_windows_build_number() -> u32 {
    #[link(name = "ntdll")]
    extern "system" {
        fn RtlGetVersion(lpVersionInformation: *mut OSVERSIONINFOW) -> i32;
    }
    let mut info = OSVERSIONINFOW {
        dwOSVersionInfoSize: std::mem::size_of::<OSVERSIONINFOW>() as u32,
        ..Default::default()
    };
    let status = unsafe { RtlGetVersion(&mut info) };
    if status == 0 {
        info.dwBuildNumber
    } else {
        0
    }
}

/// 纯函数：根据主机硬件与系统能力裁决实际生效的 DWM 材质（Win10 / VM / WARP / RDP 自动回退纯色瓷纸）
#[inline]
pub const fn resolve_effective_dwm_backdrop(
    requested: DwmBackdropMode,
    supports_win11_backdrop: bool,
) -> DwmBackdropMode {
    if supports_win11_backdrop {
        requested
    } else {
        DwmBackdropMode::None
    }
}

/// 探测本机是否支持 Windows 11 22H2+ 原生硬件 DWM 云母与亚克力合成（结果缓存，O(1) 零抖动）
pub fn probe_backdrop_capabilities() -> &'static BackdropCapabilityReport {
    static CAP: OnceLock<BackdropCapabilityReport> = OnceLock::new();
    CAP.get_or_init(|| {
        let windows_build = query_windows_build_number();
        let dwm_composition_enabled = unsafe {
            DwmIsCompositionEnabled()
                .map(|b| b.as_bool())
                .unwrap_or(false)
        };
        let gpu = probe_windows_gpu_environment();
        let is_software_or_remote = gpu.is_remote_session
            || matches!(gpu.recommended_policy, RenderFallbackPolicy::SoftwareWarp)
            || matches!(
                gpu.adapter_class,
                GpuAdapterClass::SoftwareWarp | GpuAdapterClass::VirtualGpu
            );
        let supports_win11_backdrop =
            windows_build >= 22621 && dwm_composition_enabled && !is_software_or_remote;

        let summary_zh = if supports_win11_backdrop {
            format!("Windows 11 原生 DWM 硬件材质已就绪 (Build {windows_build})")
        } else if is_software_or_remote {
            "当前为虚拟机 / 远程桌面或软渲染环境，半透材质自动平滑降级为纯净瓷纸".to_string()
        } else if windows_build > 0 && windows_build < 22621 {
            format!("当前系统 Build {windows_build} 低于 Win11 22H2，云母与亚克力自动平滑降级为纯净瓷纸")
        } else {
            "系统桌面窗口合成 (DWM) 未启用，材质自动平滑降级为纯净瓷纸".to_string()
        };

        BackdropCapabilityReport {
            windows_build,
            dwm_composition_enabled,
            is_software_or_remote,
            supports_win11_backdrop,
            summary_zh,
        }
    })
}

/// 单窗口已施加的 DWM 材质与沉浸暗黑态快照（用于每 HWND 精确幂等去重）
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct DwmBackdropWindowState {
    dark: bool,
    mode: DwmBackdropMode,
}

/// 纯函数输出：本次 DWM 同步所需执行的最小 Win32 属性集合（零冗余调用、零玻璃树重建）
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DwmBackdropDiff {
    pub need_zero_margins: bool,
    pub need_dark_and_border: bool,
    pub need_backdrop_attr: bool,
}

impl DwmBackdropDiff {
    #[inline]
    pub const fn is_noop(self) -> bool {
        !self.need_zero_margins && !self.need_dark_and_border && !self.need_backdrop_attr
    }
}

/// 纯函数：比对同一 HWND 的上次与目标 DWM 态，裁决最小增量属性集合
#[inline]
pub const fn compute_dwm_backdrop_diff(
    prev: Option<(bool, DwmBackdropMode)>,
    next_dark: bool,
    next_effective: DwmBackdropMode,
) -> DwmBackdropDiff {
    match prev {
        None => DwmBackdropDiff {
            need_zero_margins: true,
            need_dark_and_border: true,
            need_backdrop_attr: true,
        },
        Some((prev_dark, prev_mode)) => {
            let mode_same = matches!(
                (prev_mode, next_effective),
                (DwmBackdropMode::None, DwmBackdropMode::None)
                    | (DwmBackdropMode::Mica, DwmBackdropMode::Mica)
                    | (DwmBackdropMode::Acrylic, DwmBackdropMode::Acrylic)
                    | (DwmBackdropMode::MicaAlt, DwmBackdropMode::MicaAlt)
            );
            DwmBackdropDiff {
                need_zero_margins: false,
                need_dark_and_border: prev_dark != next_dark,
                need_backdrop_attr: !mode_same,
            }
        }
    }
}

static DWM_BACKDROP_CACHE: OnceLock<Mutex<HashMap<isize, DwmBackdropWindowState>>> = OnceLock::new();

fn dwm_backdrop_cache() -> &'static Mutex<HashMap<isize, DwmBackdropWindowState>> {
    DWM_BACKDROP_CACHE.get_or_init(|| Mutex::new(HashMap::new()))
}

/// 窗口销毁时清理对应 HWND 的 DWM 状态缓存，防止系统复用同一句柄号后误命中旧缓存
pub fn cleanup_dwm_backdrop_cache(hwnd: HWND) {
    if hwnd.0.is_null() {
        return;
    }
    if let Ok(mut map) = dwm_backdrop_cache().lock() {
        map.remove(&(hwnd.0 as isize));
    }
}

/// 强制为指定顶层窗口全量重写 DWM 沉浸暗黑态、边框色与系统级表面材质（忽略旧缓存）
///
/// 适用场景：新建窗口 / 关闭后重新打开的窗口（防范 Windows 句柄池复用旧 HWND 误命中缓存，
/// 以及防范 GPUI `open_window` 初始化收尾阶段按系统浅色主题覆写 `DWMWA_USE_IMMERSIVE_DARK_MODE`）。
pub fn apply_dwm_surface_backdrop_force(
    hwnd: HWND,
    dark: bool,
    requested: DwmBackdropMode,
) -> bool {
    cleanup_dwm_backdrop_cache(hwnd);
    apply_dwm_surface_backdrop(hwnd, dark, requested)
}

/// 强制为无标题栏悬浮弹窗全量重写 Win11 硬件圆角与 DWM 材质（忽略旧缓存）
pub fn apply_dwm_popup_surface_backdrop_force(
    hwnd: HWND,
    dark: bool,
    requested: DwmBackdropMode,
) -> bool {
    cleanup_dwm_backdrop_cache(hwnd);
    apply_dwm_popup_surface_backdrop(hwnd, dark, requested)
}

/// 为任意 GPUI / 原生 Win32 顶层窗口原子施加 Windows 11 官方 DWM 材质与沉浸深浅色同步
///
/// 零闪烁核心保障：
///   - 每个 HWND 独立维护状态缓存，`DwmExtendFrameIntoClientArea({0,0,0,0})` 全生命周期至多调用 1 次；
///   - `DWMWA_USE_IMMERSIVE_DARK_MODE` / `DWMWA_BORDER_COLOR` 仅在首次或深浅色真正变化时写入；
///   - `DWMWA_SYSTEMBACKDROP_TYPE` 仅在首次或材质模式真正变化时写入（如纯净瓷纸 <-> 护眼暖纸或切换强调色时 0 次 Win32 DWM 调用）。
/// 返回值 `true` 表示当前窗口处于真实硬件半透材质态，`false` 表示纯色实底或安全降级态
pub fn apply_dwm_surface_backdrop(
    hwnd: HWND,
    dark: bool,
    requested: DwmBackdropMode,
) -> bool {
    if hwnd.0.is_null() || !unsafe { IsWindow(hwnd).as_bool() } {
        return false;
    }
    let cap = probe_backdrop_capabilities();
    let effective = resolve_effective_dwm_backdrop(requested, cap.supports_win11_backdrop);
    let raw = hwnd.0 as isize;

    let prev = dwm_backdrop_cache()
        .lock()
        .ok()
        .and_then(|map| map.get(&raw).copied());
    let diff = compute_dwm_backdrop_diff(prev.map(|s| (s.dark, s.mode)), dark, effective);
    if diff.is_noop() {
        return cap.windows_build >= 22621 && effective != DwmBackdropMode::None;
    }

    let mut translucent_ok = cap.windows_build >= 22621 && effective != DwmBackdropMode::None;

    unsafe {
        // 1. 仅在首次或深浅色变化时同步沉浸暗色模式与中性描边色（避免无谓重绘非客户区）
        if diff.need_dark_and_border {
            let dark_val: i32 = if dark { 1 } else { 0 };
            let _ = DwmSetWindowAttribute(
                hwnd,
                DWMWA_USE_IMMERSIVE_DARK_MODE,
                (&dark_val as *const i32).cast(),
                std::mem::size_of::<i32>() as u32,
            );

            let border_color: COLORREF = if dark {
                COLORREF(0x0038_2E2B)
            } else {
                COLORREF(0x00DF_D7D4)
            };
            let _ = DwmSetWindowAttribute(
                hwnd,
                DWMWA_BORDER_COLOR,
                (&border_color as *const COLORREF).cast(),
                std::mem::size_of::<COLORREF>() as u32,
            );
        }

        // 2. Win11 22H2+ (Build >= 22621) 通过 DWMWA_SYSTEMBACKDROP_TYPE (38) 增量切换硬件材质：
        //    - MARGINS 全 0 仅在窗口首次初始化时设置一次，杜绝重复 DwmExtendFrameIntoClientArea 引发的玻璃树重建闪屏；
        //    - 严禁调用 DwmExtendFrameIntoClientArea(-1) 以免系统强调色标题栏与原生按钮重绘叠影。
        const DWMWA_SYSTEMBACKDROP_TYPE_ATTR: DWMWINDOWATTRIBUTE = DWMWINDOWATTRIBUTE(38);
        if cap.windows_build >= 22621 {
            if diff.need_zero_margins {
                let zero_margins = MARGINS {
                    cxLeftWidth: 0,
                    cxRightWidth: 0,
                    cyTopHeight: 0,
                    cyBottomHeight: 0,
                };
                let _ = DwmExtendFrameIntoClientArea(hwnd, &zero_margins);
            }
            if diff.need_backdrop_attr {
                let val = effective.dwmsbt_value();
                let ok = DwmSetWindowAttribute(
                    hwnd,
                    DWMWA_SYSTEMBACKDROP_TYPE_ATTR,
                    (&val as *const u32).cast(),
                    std::mem::size_of::<u32>() as u32,
                )
                .is_ok();
                translucent_ok = effective != DwmBackdropMode::None && ok;
            }
        }
    }

    if let Ok(mut map) = dwm_backdrop_cache().lock() {
        // 顺手清理已失效的旧句柄，避免长驻进程字典缓慢增长
        if map.len() > 32 {
            map.retain(|&k, _| unsafe { IsWindow(HWND(k as *mut _)).as_bool() });
        }
        map.insert(
            raw,
            DwmBackdropWindowState {
                dark,
                mode: effective,
            },
        );
    }

    translucent_ok
}

/// 为无标题栏悬浮弹窗（托盘右键菜单 / 超级面板）应用 Win11 硬件圆角与官方 5 档 DWM 材质
///
/// 相比标准窗口：
/// - GPUI 创建 `WindowKind::PopUp` 时将 `DWMWA_BORDER_COLOR` 置为 `NONE` 且未设置硬件圆角偏好；
/// - Win11 (Build >= 22000) 下首次接入时主动启用 `DWMWA_WINDOW_CORNER_PREFERENCE = DWMWCP_ROUND`，
///   确保 Mica / MicaAlt / Acrylic 硬件玻璃与原生系统阴影被精准裁切在 8px 硬件圆角内，彻底杜绝直角玻璃溢出；
/// - 随后复用 `apply_dwm_surface_backdrop` 享受 100% 相同的每 HWND 差分幂等缓存（零重复 Win32 调用、零闪烁）。
pub fn apply_dwm_popup_surface_backdrop(
    hwnd: HWND,
    dark: bool,
    requested: DwmBackdropMode,
) -> bool {
    if hwnd.0.is_null() || !unsafe { IsWindow(hwnd).as_bool() } {
        return false;
    }

    let cap = probe_backdrop_capabilities();
    let raw = hwnd.0 as isize;
    let first_seen = dwm_backdrop_cache()
        .lock()
        .ok()
        .map(|map| !map.contains_key(&raw))
        .unwrap_or(true);

    if first_seen && cap.windows_build >= 22000 {
        unsafe {
            let pref: DWM_WINDOW_CORNER_PREFERENCE = DWMWCP_ROUND;
            let _ = DwmSetWindowAttribute(
                hwnd,
                DWMWA_WINDOW_CORNER_PREFERENCE,
                (&pref as *const DWM_WINDOW_CORNER_PREFERENCE).cast(),
                std::mem::size_of::<DWM_WINDOW_CORNER_PREFERENCE>() as u32,
            );
        }
    }

    apply_dwm_surface_backdrop(hwnd, dark, requested)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dwm_backdrop_resolution_gracefully_degrades_on_unsupported_hosts() {
        assert_eq!(DwmBackdropMode::from_material_id("mica"), DwmBackdropMode::Mica);
        assert_eq!(DwmBackdropMode::from_material_id("mica_alt"), DwmBackdropMode::MicaAlt);
        assert_eq!(DwmBackdropMode::from_material_id("acrylic"), DwmBackdropMode::Acrylic);
        assert_eq!(DwmBackdropMode::from_material_id("solid"), DwmBackdropMode::None);
        assert_eq!(DwmBackdropMode::from_material_id("warm"), DwmBackdropMode::None);

        assert_eq!(DwmBackdropMode::None.dwmsbt_value(), 1);
        assert_eq!(DwmBackdropMode::Mica.dwmsbt_value(), 2);
        assert_eq!(DwmBackdropMode::Acrylic.dwmsbt_value(), 3);
        assert_eq!(DwmBackdropMode::MicaAlt.dwmsbt_value(), 4);

        assert_eq!(resolve_effective_dwm_backdrop(DwmBackdropMode::Mica, true), DwmBackdropMode::Mica);
        assert_eq!(resolve_effective_dwm_backdrop(DwmBackdropMode::Acrylic, true), DwmBackdropMode::Acrylic);
        assert_eq!(resolve_effective_dwm_backdrop(DwmBackdropMode::Mica, false), DwmBackdropMode::None);
        assert_eq!(resolve_effective_dwm_backdrop(DwmBackdropMode::MicaAlt, false), DwmBackdropMode::None);
        assert_eq!(resolve_effective_dwm_backdrop(DwmBackdropMode::Acrylic, false), DwmBackdropMode::None);
    }

    #[test]
    fn frameless_resizable_window_always_retains_ws_thickframe_for_8way_resize_and_aero_snap() {
        let stripped = compute_frameless_style_bits(WS_POPUP.0 as isize, false, true);
        assert_ne!(stripped & (WS_THICKFRAME.0 as isize), 0);
        assert_ne!(stripped & (WS_MAXIMIZEBOX.0 as isize), 0);
        assert_ne!(stripped & (WS_MINIMIZEBOX.0 as isize), 0);
        assert_ne!(stripped & (WS_SYSMENU.0 as isize), 0);
        assert_eq!(stripped & (WS_CAPTION.0 as isize), 0);
        assert_eq!(stripped & (WS_POPUP.0 as isize), 0);

        let popup = compute_frameless_style_bits(stripped, true, false);
        assert_eq!(popup & (WS_THICKFRAME.0 as isize), 0);
        assert_ne!(popup & (WS_POPUP.0 as isize), 0);
    }

    #[test]
    fn dwm_backdrop_diff_suppresses_redundant_calls_and_only_mutates_changed_attrs() {
        // 首次初始化：margins + dark + backdrop 三项全置位
        let first = compute_dwm_backdrop_diff(None, false, DwmBackdropMode::Mica);
        assert!(first.need_zero_margins);
        assert!(first.need_dark_and_border);
        assert!(first.need_backdrop_attr);
        assert!(!first.is_noop());

        // 同态重入（例如切换强调色 / 重复 IPC 回声）：零次 Win32 调用
        let same = compute_dwm_backdrop_diff(Some((false, DwmBackdropMode::Mica)), false, DwmBackdropMode::Mica);
        assert!(same.is_noop());

        // 纯净瓷纸 <-> 护眼暖纸（均为 DwmBackdropMode::None）：零次 Win32 调用
        let solid_warm = compute_dwm_backdrop_diff(Some((false, DwmBackdropMode::None)), false, DwmBackdropMode::None);
        assert!(solid_warm.is_noop());

        // 仅切材质（云母 -> 亚克力）：不触碰 margins 与 dark/border，只更新 backdrop 属性
        let mat_only = compute_dwm_backdrop_diff(Some((false, DwmBackdropMode::Mica)), false, DwmBackdropMode::Acrylic);
        assert!(!mat_only.need_zero_margins);
        assert!(!mat_only.need_dark_and_border);
        assert!(mat_only.need_backdrop_attr);

        // 仅切深浅色：不触碰 margins 与 backdrop，只更新 dark/border
        let dark_only = compute_dwm_backdrop_diff(Some((false, DwmBackdropMode::Mica)), true, DwmBackdropMode::Mica);
        assert!(!dark_only.need_zero_margins);
        assert!(dark_only.need_dark_and_border);
        assert!(!dark_only.need_backdrop_attr);
    }

    #[test]
    fn hit_test_8way_detects_all_edges_and_corners() {
        assert_eq!(hit_test_8way_rect(102, 102, 100, 100, 900, 700, 6), HTTOPLEFT);
        assert_eq!(hit_test_8way_rect(898, 102, 100, 100, 900, 700, 6), HTTOPRIGHT);
        assert_eq!(hit_test_8way_rect(102, 698, 100, 100, 900, 700, 6), HTBOTTOMLEFT);
        assert_eq!(hit_test_8way_rect(898, 698, 100, 100, 900, 700, 6), HTBOTTOMRIGHT);
        assert_eq!(hit_test_8way_rect(102, 400, 100, 100, 900, 700, 6), HTLEFT);
        assert_eq!(hit_test_8way_rect(898, 400, 100, 100, 900, 700, 6), HTRIGHT);
        assert_eq!(hit_test_8way_rect(400, 102, 100, 100, 900, 700, 6), HTTOP);
        assert_eq!(hit_test_8way_rect(400, 698, 100, 100, 900, 700, 6), HTBOTTOM);
        assert_eq!(hit_test_8way_rect(400, 400, 100, 100, 900, 700, 6), HTCLIENT);
    }
}

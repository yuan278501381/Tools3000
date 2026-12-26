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
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Mutex, OnceLock};

use serde::{Deserialize, Serialize};
use windows::Win32::Foundation::{COLORREF, HWND, LPARAM, LRESULT, POINT, RECT, WPARAM};
use windows::Win32::Graphics::Dwm::{
    DwmExtendFrameIntoClientArea, DwmIsCompositionEnabled, DwmSetWindowAttribute,
    DWMWA_BORDER_COLOR, DWMWA_USE_IMMERSIVE_DARK_MODE, DWMWA_WINDOW_CORNER_PREFERENCE,
    DWMWCP_DONOTROUND, DWMWCP_ROUND, DWMWINDOWATTRIBUTE, DWM_WINDOW_CORNER_PREFERENCE,
};
use crate::capabilities::{
    runtime_capabilities, BackdropTier, RenderTier, RuntimeCapabilities, WIN11_BACKDROP_MIN_BUILD,
};
use crate::maximize_guard::{
    clamp_maximized_nccalcsize_rect, clamp_maximized_windowpos_rect,
    compute_minmax_maximize_bounds, is_immersive_color_set_lparam,
    is_window_covering_full_monitor, query_desired_maximized_outer_rect_for_monitor,
    query_maximized_bounds_for_monitor, query_primary_monitor_work_origin,
    screen_rect_to_workspace_rect, set_hwnd_full_monitor_covered,
    should_heal_shrunken_maximized_window, window_resize_frame_thickness, PhysicalRect,
};
use windows::Win32::Graphics::Gdi::{
    CreateRoundRectRgn, GetMonitorInfoW, MonitorFromRect, MonitorFromWindow, SetWindowRgn,
    HMONITOR, MONITORINFO, MONITOR_DEFAULTTONEAREST,
};
use windows::Win32::System::Threading::{AttachThreadInput, GetCurrentThreadId};
use windows::Win32::UI::Controls::MARGINS;
use windows::Win32::UI::HiDpi::GetDpiForWindow;
use windows::Win32::UI::Input::Ime::{
    ImmGetCompositionStringW, ImmGetContext, ImmReleaseContext, GCS_COMPSTR, GCS_RESULTSTR,
};
use windows::Win32::UI::Input::KeyboardAndMouse::{
    GetAsyncKeyState, SetFocus, VK_LBUTTON, VK_MBUTTON, VK_RBUTTON,
};
use windows::Win32::UI::Shell::{DefSubclassProc, RemoveWindowSubclass, SetWindowSubclass};
use windows::Win32::UI::WindowsAndMessaging::{
    BringWindowToTop, GetClassNameW, GetClientRect, GetCursorPos, GetForegroundWindow,
    GetWindowLongPtrW, GetWindowPlacement, GetWindowRect, GetWindowThreadProcessId,
    IsHungAppWindow, IsIconic, IsWindow, IsWindowVisible, IsZoomed, PostMessageW,
    SendMessageTimeoutW, SetForegroundWindow, SetWindowLongPtrW, SetWindowPlacement, SetWindowPos,
    ShowWindowAsync, SwitchToThisWindow, GWL_EXSTYLE, GWL_STYLE, HTBOTTOM, HTBOTTOMLEFT,
    HTBOTTOMRIGHT, HTCLIENT, HTLEFT, HTRIGHT, HTTOP, HTTOPLEFT, HTTOPRIGHT, HWND_NOTOPMOST,
    HWND_TOPMOST, MINMAXINFO, NCCALCSIZE_PARAMS, SHOW_WINDOW_CMD, SIZE_MAXIMIZED, SIZE_MINIMIZED,
    SIZE_RESTORED, SMTO_ABORTIFHUNG, SMTO_BLOCK, SWP_ASYNCWINDOWPOS, SWP_FRAMECHANGED,
    SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOSIZE, SWP_NOZORDER, SW_HIDE, SW_MAXIMIZE, SW_RESTORE,
    SW_SHOW, SW_SHOWMAXIMIZED, WINDOWPLACEMENT, WINDOWPOS, WM_APP, WM_DISPLAYCHANGE, WM_DPICHANGED,
    WM_DWMCOMPOSITIONCHANGED, WM_GETMINMAXINFO, WM_IME_COMPOSITION, WM_IME_ENDCOMPOSITION,
    WM_IME_STARTCOMPOSITION, WM_NCACTIVATE, WM_NCCALCSIZE, WM_NCDESTROY, WM_NCHITTEST, WM_NCPAINT,
    WM_NULL, WM_SETTINGCHANGE, WM_SHOWWINDOW, WM_SIZE, WM_THEMECHANGED, WM_WINDOWPOSCHANGING,
    WS_CAPTION,
    WS_CLIPCHILDREN, WS_CLIPSIBLINGS, WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW, WS_EX_TOPMOST,
    WS_MAXIMIZEBOX, WS_MINIMIZEBOX, WS_POPUP, WS_SYSMENU, WS_THICKFRAME,
};

const UNIVERSAL_SUBCLASS_ID: usize = 0x7330_0057;
const GPUI_MAXIMIZE_GUARD_SUBCLASS_ID: usize = 0x7330_0058;
const GPUI_IME_OBSERVER_SUBCLASS_ID: usize = 0x7330_0059;
/// 异步自愈异常缩框最大化窗口的私有消息（严禁在 WM_SHOWWINDOW 内同步重入 SetWindowPos）
const WM_APP_HEAL_MAXIMIZED_GEOM: u32 = WM_APP + 0x3052;

/// 跨线程 `AttachThreadInput` 探活超时上限（毫秒）：超过此阈值视为目标线程繁忙或挂起，严禁挂载输入队列
pub const ATTACH_THREAD_PROBE_TIMEOUT_MS: u32 = 50;

/// 显示拓扑 / 系统主题 / 辅助功能设置变更的单调递增运行期代次（初始为 1）
static DISPLAY_OR_THEME_CHANGE_EPOCH: AtomicU64 = AtomicU64::new(1);

/// 读取当前进程显示拓扑与系统主题/辅助功能变更代次（单调递增，O(1) 无锁），
/// 供 GPUI / 渲染管线精准嗅探 `WM_DISPLAYCHANGE`、`WM_SETTINGCHANGE` 与 `WM_THEMECHANGED`。
#[inline]
pub fn display_or_theme_change_epoch() -> u64 {
    DISPLAY_OR_THEME_CHANGE_EPOCH.load(Ordering::Acquire)
}

#[inline]
fn notify_display_or_theme_changed() {
    let _ = crate::capabilities::refresh_runtime_capabilities();
    DISPLAY_OR_THEME_CHANGE_EPOCH.fetch_add(1, Ordering::AcqRel);
}

#[cfg(test)]
pub fn bump_display_or_theme_change_epoch_for_test() -> u64 {
    DISPLAY_OR_THEME_CHANGE_EPOCH.fetch_add(1, Ordering::AcqRel) + 1
}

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
    was_maximized: bool,
}

/// `WM_SIZE` `lparam` 打包辅助（低 16 位为客户区宽，高 16 位为客户区高）
#[inline]
pub const fn pack_wm_size_lparam(width: i32, height: i32) -> LPARAM {
    let w = (if width < 0 { 0 } else { width } as u32) & 0xFFFF;
    let h = (if height < 0 { 0 } else { height } as u32) & 0xFFFF;
    LPARAM(((h << 16) | w) as usize as isize)
}

/// `WM_SIZE` `lparam` 解包辅助（按无符号 16 位读取真实客户区物理像素宽高）
#[inline]
pub const fn unpack_wm_size_lparam(lparam: LPARAM) -> (i32, i32) {
    let raw = lparam.0 as usize;
    let w = (raw & 0xFFFF) as i32;
    let h = ((raw >> 16) & 0xFFFF) as i32;
    (w, h)
}

/// 异步幂等 `WM_SIZE` 补发指令（零侵入兜底上游 `gpui-pre-windows` 最小化恢复/RDP 重连跳过 SwapChain resize 缺陷）
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SwapchainResyncAction {
    pub size_type: usize,
    pub width: i32,
    pub height: i32,
}

/// 纯函数状态机：追踪窗口最小化恢复、隐藏复显、DPI/分辨率变化后的 DirectComposition D3D11 SwapChain 同步需求，
/// 内置单次幂等重入守卫 (`pending_swapchain_resync`)，100% 杜绝二次补发死循环。
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub struct SwapchainResyncTracker {
    pub was_minimized: bool,
    pub pending_swapchain_resync: bool,
    pub last_client_w: i32,
    pub last_client_h: i32,
}

impl SwapchainResyncTracker {
    /// 处理已透传给 GPUI 的 `WM_SIZE` 消息：
    /// - `SIZE_MINIMIZED`：置 `was_minimized = true`，取消挂起补发；
    /// - 最小化恢复后的首条非最小化 `WM_SIZE`：此时 GPUI 已消费 `restore_from_minimized`（并错误跳过 `renderer.resize()`），
    ///   立即触发一次幂等异步 `WM_SIZE` 补发，让 GPUI 二次收到时 `restore_from_minimized == None` 并 100% 重建 SwapChain；
    /// - 补发 `WM_SIZE` 到达时自动清除 `pending_swapchain_resync`，彻底封死循环。
    pub fn on_wm_size(
        &mut self,
        size_type: usize,
        client_w: i32,
        client_h: i32,
    ) -> Option<SwapchainResyncAction> {
        if size_type == SIZE_MINIMIZED as usize {
            self.was_minimized = true;
            self.pending_swapchain_resync = false;
            return None;
        }
        if client_w > 0 && client_h > 0 {
            self.last_client_w = client_w;
            self.last_client_h = client_h;
        }
        if self.was_minimized {
            self.was_minimized = false;
            if client_w > 0 && client_h > 0 && !self.pending_swapchain_resync {
                self.pending_swapchain_resync = true;
                return Some(SwapchainResyncAction {
                    size_type,
                    width: client_w,
                    height: client_h,
                });
            }
            return None;
        }
        if self.pending_swapchain_resync {
            self.pending_swapchain_resync = false;
        }
        None
    }

    /// 处理 `WM_SHOWWINDOW(wparam != 0)` / `WM_DPICHANGED` / `WM_DISPLAYCHANGE`：
    /// 若窗口非最小化且客户区尺寸有效，当刚从隐藏复显或客户区物理像素较最近一次 `WM_SIZE` 发生漂移时，
    /// 通过一次防重入异步 `WM_SIZE` 强制将 D3D11 SwapChain 与真实 Win32 客户区 1:1 对齐。
    pub fn on_surface_geometry_event(
        &mut self,
        is_show_reveal: bool,
        is_iconic: bool,
        is_zoomed: bool,
        client_w: i32,
        client_h: i32,
    ) -> Option<SwapchainResyncAction> {
        if is_iconic || client_w <= 0 || client_h <= 0 || self.pending_swapchain_resync {
            return None;
        }
        let size_drifted = client_w != self.last_client_w || client_h != self.last_client_h;
        if is_show_reveal || size_drifted {
            self.pending_swapchain_resync = true;
            let size_type = if is_zoomed {
                SIZE_MAXIMIZED as usize
            } else {
                SIZE_RESTORED as usize
            };
            return Some(SwapchainResyncAction {
                size_type,
                width: client_w,
                height: client_h,
            });
        }
        None
    }
}

struct GpuiGuardState {
    was_maximized: bool,
    was_full_monitor: bool,
    pending_maximize_heal: bool,
    resync: SwapchainResyncTracker,
}

thread_local! {
    static SUBCLASS_STATES: RefCell<HashMap<isize, SubclassState>> = RefCell::new(HashMap::new());
    static GPUI_GUARD_STATES: RefCell<HashMap<isize, GpuiGuardState>> = RefCell::new(HashMap::new());
    static GPUI_IME_OBSERVER_HWNDS: RefCell<HashMap<isize, ()>> = RefCell::new(HashMap::new());
}

/// 跨线程共享的每窗口 IME 组字态单一事实源（由受管 Win32 子类监听 WM_IME_* 实时驱动）：
/// 命中时 `is_ime_composing(hwnd)` 直接零 `ImmGetContext` 返回，彻底避免轮询或高频查询干扰 Win11 TSF！
static IME_TRACKED_BY_HWND: OnceLock<Mutex<HashMap<isize, bool>>> = OnceLock::new();

fn ime_tracked_map() -> &'static Mutex<HashMap<isize, bool>> {
    IME_TRACKED_BY_HWND.get_or_init(|| Mutex::new(HashMap::new()))
}

/// 纯函数：根据 `WM_IME_COMPOSITION` 的 `lparam` 标志位更新每窗口组字态。
/// - `lparam == 0`：IME 清空组字串 -> `false`；
/// - 含 `GCS_COMPSTR`：正在组字 -> `true`；
/// - 仅含 `GCS_RESULTSTR`（无 `GCS_COMPSTR`）：本次组字已上屏结束 -> `false`；
/// - 其余辅助更新（如仅 `GCS_CURSORPOS` / `GCS_COMPATTR`）：维持先前状态，严防误判为非组字态。
#[inline]
pub const fn resolve_ime_composing_from_composition_lparam(prev: bool, lparam: u32) -> bool {
    if lparam == 0 {
        false
    } else if (lparam & GCS_COMPSTR.0) != 0 {
        true
    } else if (lparam & GCS_RESULTSTR.0) != 0 {
        false
    } else {
        prev
    }
}

#[inline]
fn register_ime_tracked_hwnd(raw: isize) {
    if raw == 0 {
        return;
    }
    if let Ok(mut map) = ime_tracked_map().lock() {
        map.entry(raw).or_insert(false);
    }
}

#[inline]
fn set_ime_tracked_state(raw: isize, composing: bool) {
    if raw == 0 {
        return;
    }
    if let Ok(mut map) = ime_tracked_map().lock() {
        map.insert(raw, composing);
    }
}

#[inline]
fn update_ime_tracked_on_composition(raw: isize, lparam: u32) {
    if raw == 0 {
        return;
    }
    if let Ok(mut map) = ime_tracked_map().lock() {
        let prev = map.get(&raw).copied().unwrap_or(false);
        let next = resolve_ime_composing_from_composition_lparam(prev, lparam);
        map.insert(raw, next);
    }
}

#[inline]
fn unregister_ime_tracked_hwnd(raw: isize) {
    if raw == 0 {
        return;
    }
    if let Ok(mut map) = ime_tracked_map().lock() {
        map.remove(&raw);
    }
}

#[inline]
fn query_ime_tracked_state(raw: isize) -> Option<bool> {
    if raw == 0 {
        return None;
    }
    ime_tracked_map()
        .lock()
        .ok()
        .and_then(|map| map.get(&raw).copied())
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
            let _ = SetWindowRgn(hwnd, Some(rgn), false);
        }
    }
}

/// 跨 Win10 / Win11 / Server / RDP 通用无边框圆角与 8 向缩放双保险
pub fn apply_universal_chrome(hwnd: HWND, cfg: &UniversalWindowChromeConfig) {
    if hwnd.0.is_null() || !unsafe { IsWindow(Some(hwnd)).as_bool() } {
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
            && runtime_capabilities().is_win11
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
            Some(insert_after),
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
    unsafe {
    let raw = hwnd.0 as isize;
    match msg {
        WM_GETMINMAXINFO => {
            let res = DefSubclassProc(hwnd, msg, wparam, lparam);
            let is_popup = SUBCLASS_STATES.with(|cell| {
                cell.try_borrow()
                    .ok()
                    .and_then(|m| m.get(&raw).map(|s| s.cfg.is_popup_style))
                    .unwrap_or(false)
            });
            if !is_popup && lparam.0 != 0 {
                let hmon = MonitorFromWindow(hwnd, MONITOR_DEFAULTTONEAREST);
                let preserve_backdrop = has_active_translucent_backdrop(hwnd);
                if let Some((monitor, _work, target_client, _is_primary)) =
                    query_maximized_bounds_for_monitor(hmon, preserve_backdrop)
                {
                    let (px, py, sx, sy) =
                        compute_minmax_maximize_bounds(monitor, target_client, 0, 0);
                    let mmi = &mut *(lparam.0 as *mut MINMAXINFO);
                    mmi.ptMaxPosition.x = px;
                    mmi.ptMaxPosition.y = py;
                    mmi.ptMaxSize.x = sx;
                    mmi.ptMaxSize.y = sy;
                    if mmi.ptMaxTrackSize.x > 0 && mmi.ptMaxTrackSize.x < sx {
                        mmi.ptMaxTrackSize.x = sx;
                    }
                    if mmi.ptMaxTrackSize.y > 0 && mmi.ptMaxTrackSize.y < sy {
                        mmi.ptMaxTrackSize.y = sy;
                    }
                }
            }
            return res;
        }
        WM_WINDOWPOSCHANGING => {
            let is_popup = SUBCLASS_STATES.with(|cell| {
                cell.try_borrow()
                    .ok()
                    .and_then(|m| m.get(&raw).map(|s| s.cfg.is_popup_style))
                    .unwrap_or(false)
            });
            if !is_popup && lparam.0 != 0 && IsZoomed(hwnd).as_bool() && !IsIconic(hwnd).as_bool() {
                let wp = &mut *(lparam.0 as *mut WINDOWPOS);
                let ignore_geom = wp.flags.contains(SWP_NOMOVE) && wp.flags.contains(SWP_NOSIZE);
                if !ignore_geom && wp.cx > 0 && wp.cy > 0 {
                    let proposed = PhysicalRect::new(wp.x, wp.y, wp.x + wp.cx, wp.y + wp.cy);
                    let proposed_rc: RECT = proposed.into();
                    let hmon = MonitorFromRect(&proposed_rc, MONITOR_DEFAULTTONEAREST);
                    let preserve_backdrop = has_active_translucent_backdrop(hwnd);
                    if let Some((_mon, _work, target_client, _)) =
                        query_maximized_bounds_for_monitor(hmon, preserve_backdrop)
                    {
                        if let Some(clamped) =
                            clamp_maximized_windowpos_rect(proposed, target_client)
                        {
                            wp.x = clamped.left;
                            wp.y = clamped.top;
                            wp.cx = clamped.width();
                            wp.cy = clamped.height();
                        }
                    }
                }
            }
        }
        WM_NCCALCSIZE => {
            // 根治 Issue #444：最大化态必须将 rgrc[0] 精确收敛至显示器安全工作区（含自动隐藏任务栏避让），
            // 绝不无条件归零放任窗口溢出覆盖任务栏或触发 Win11 DWM 全屏撤销 Mica Backdrop！
            if wparam.0 != 0 && lparam.0 != 0 && IsZoomed(hwnd).as_bool() && !IsIconic(hwnd).as_bool() {
                let params = &mut *(lparam.0 as *mut NCCALCSIZE_PARAMS);
                let hmon = MonitorFromRect(&params.rgrc[0], MONITOR_DEFAULTTONEAREST);
                let eff_mon = if hmon.0.is_null() {
                    MonitorFromWindow(hwnd, MONITOR_DEFAULTTONEAREST)
                } else {
                    hmon
                };
                let preserve_backdrop = has_active_translucent_backdrop(hwnd);
                if let Some((_mon, _work, target_client, _)) =
                    query_maximized_bounds_for_monitor(eff_mon, preserve_backdrop)
                {
                    let incoming = PhysicalRect::from(params.rgrc[0]);
                    if let Some(clamped) = clamp_maximized_nccalcsize_rect(incoming, target_client)
                    {
                        params.rgrc[0] = clamped.into();
                    }
                }
            }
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
            let _ = reassert_dwm_surface_backdrop(hwnd, true);
        }
        WM_DISPLAYCHANGE => {
            let res = DefSubclassProc(hwnd, msg, wparam, lparam);
            notify_display_or_theme_changed();
            return res;
        }
        WM_SETTINGCHANGE => {
            let res = DefSubclassProc(hwnd, msg, wparam, lparam);
            notify_display_or_theme_changed();
            if is_immersive_color_set_lparam(lparam) {
                let _ = reassert_dwm_surface_backdrop(hwnd, false);
            }
            return res;
        }
        WM_THEMECHANGED => {
            let res = DefSubclassProc(hwnd, msg, wparam, lparam);
            notify_display_or_theme_changed();
            let _ = reassert_dwm_surface_backdrop(hwnd, false);
            return res;
        }
        WM_SIZE => {
            let (using_rgn, radius_dip, prev_maximized) = SUBCLASS_STATES.with(|cell| {
                cell.try_borrow()
                    .ok()
                    .and_then(|m| {
                        m.get(&raw)
                            .map(|s| (s.using_win10_rgn, s.cfg.radius_dip, s.was_maximized))
                    })
                    .unwrap_or((false, 12.0, false))
            });
            if wparam.0 != SIZE_MINIMIZED as usize {
                let now_maximized = IsZoomed(hwnd).as_bool();
                if now_maximized != prev_maximized {
                    SUBCLASS_STATES.with(|cell| {
                        if let Ok(mut map) = cell.try_borrow_mut() {
                            if let Some(st) = map.get_mut(&raw) {
                                st.was_maximized = now_maximized;
                            }
                        }
                    });
                    let dwm_enabled = DwmIsCompositionEnabled().map(|b| b.as_bool()).unwrap_or(false);
                    if dwm_enabled && runtime_capabilities().is_win11 {
                        let pref: DWM_WINDOW_CORNER_PREFERENCE = if now_maximized {
                            DWMWCP_DONOTROUND
                        } else {
                            DWMWCP_ROUND
                        };
                        let _ = DwmSetWindowAttribute(
                            hwnd,
                            DWMWA_WINDOW_CORNER_PREFERENCE,
                            (&pref as *const DWM_WINDOW_CORNER_PREFERENCE).cast(),
                            std::mem::size_of::<DWM_WINDOW_CORNER_PREFERENCE>() as u32,
                        );
                    }
                    if using_rgn {
                        if now_maximized {
                            let _ = SetWindowRgn(hwnd, None, false);
                        } else {
                            apply_win10_round_region(hwnd, radius_dip);
                        }
                    }
                    let _ = reassert_dwm_surface_backdrop(hwnd, false);
                } else if using_rgn && !now_maximized {
                    apply_win10_round_region(hwnd, radius_dip);
                }
                set_hwnd_full_monitor_covered(hwnd, is_window_covering_full_monitor(hwnd));
            }
        }
        WM_IME_STARTCOMPOSITION => {
            set_ime_tracked_state(raw, true);
            SUBCLASS_STATES.with(|cell| {
                if let Ok(mut map) = cell.try_borrow_mut() {
                    if let Some(s) = map.get_mut(&raw) {
                        s.ime_composing = true;
                    }
                }
            });
        }
        WM_IME_COMPOSITION => {
            update_ime_tracked_on_composition(raw, lparam.0 as u32);
            SUBCLASS_STATES.with(|cell| {
                if let Ok(mut map) = cell.try_borrow_mut() {
                    if let Some(s) = map.get_mut(&raw) {
                        s.ime_composing = resolve_ime_composing_from_composition_lparam(
                            s.ime_composing,
                            lparam.0 as u32,
                        );
                    }
                }
            });
        }
        WM_IME_ENDCOMPOSITION => {
            set_ime_tracked_state(raw, false);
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
            set_hwnd_full_monitor_covered(hwnd, false);
            unregister_ime_tracked_hwnd(raw);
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
}

unsafe extern "system" fn gpui_maximize_backdrop_guard_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
    _uid: usize,
    _ref_data: usize,
) -> LRESULT {
    unsafe {
    let raw = hwnd.0 as isize;
    match msg {
        WM_GETMINMAXINFO => {
            let res = DefSubclassProc(hwnd, msg, wparam, lparam);
            if lparam.0 != 0 {
                let style = GetWindowLongPtrW(hwnd, GWL_STYLE);
                let has_caption = (style & (WS_CAPTION.0 as isize)) == (WS_CAPTION.0 as isize);
                let preserve_backdrop = has_active_translucent_backdrop(hwnd);
                let hmon = MonitorFromWindow(hwnd, MONITOR_DEFAULTTONEAREST);
                if let Some((monitor, work, target_client, is_primary)) =
                    query_maximized_bounds_for_monitor(hmon, preserve_backdrop)
                {
                    // 仅当无 WS_CAPTION（OS 默认填 rcMonitor 会盖没任务栏），或主屏工作区需内缩避让
                    // 自动隐藏任务栏/DWM 全屏保护时改写 ptMaxPosition/ptMaxSize；
                    // 带 WS_CAPTION 的副屏交由 WM_WINDOWPOSCHANGING + WM_NCCALCSIZE 直接按物理坐标收敛，
                    // 彻底规避 Windows 内核对副屏 ptMaxSize 参照主屏做二次缩放的历史暗坑！
                    if !has_caption || (is_primary && target_client != work) {
                        let (fx, fy) = if has_caption {
                            window_resize_frame_thickness(hwnd)
                        } else {
                            (0, 0)
                        };
                        let (px, py, sx, sy) =
                            compute_minmax_maximize_bounds(monitor, target_client, fx, fy);
                        let mmi = &mut *(lparam.0 as *mut MINMAXINFO);
                        mmi.ptMaxPosition.x = px;
                        mmi.ptMaxPosition.y = py;
                        mmi.ptMaxSize.x = sx;
                        mmi.ptMaxSize.y = sy;
                        if mmi.ptMaxTrackSize.x > 0 && mmi.ptMaxTrackSize.x < sx {
                            mmi.ptMaxTrackSize.x = sx;
                        }
                        if mmi.ptMaxTrackSize.y > 0 && mmi.ptMaxTrackSize.y < sy {
                            mmi.ptMaxTrackSize.y = sy;
                        }
                    }
                }
            }
            return res;
        }
        WM_WINDOWPOSCHANGING => {
            if lparam.0 != 0 && IsZoomed(hwnd).as_bool() && !IsIconic(hwnd).as_bool() {
                let wp = &mut *(lparam.0 as *mut WINDOWPOS);
                let ignore_geom = wp.flags.contains(SWP_NOMOVE) && wp.flags.contains(SWP_NOSIZE);
                if !ignore_geom && wp.cx > 0 && wp.cy > 0 {
                    let proposed = PhysicalRect::new(wp.x, wp.y, wp.x + wp.cx, wp.y + wp.cy);
                    let proposed_rc: RECT = proposed.into();
                    let hmon = MonitorFromRect(&proposed_rc, MONITOR_DEFAULTTONEAREST);
                    if let Some(desired_outer) = query_desired_maximized_outer_rect(hwnd, hmon) {
                        if let Some(clamped) =
                            clamp_maximized_windowpos_rect(proposed, desired_outer)
                        {
                            wp.x = clamped.left;
                            wp.y = clamped.top;
                            wp.cx = clamped.width();
                            wp.cy = clamped.height();
                        }
                    }
                }
            }
        }
        WM_NCCALCSIZE => {
            // 仅在最大化非最小化态介入：通过 `clamp_maximized_nccalcsize_rect` 强守「只向内裁剪、绝不向外撑破外框」
            // 几何不变量（Issue #444 & #525）：
            // - 正常最大化外框（>= 85% 目标工作区尺度）：向内精确收敛至目标显示器安全工作区（含自动隐藏任务栏避让）；
            // - 异常缩框外框（例如 1950px 外框）：返回 None 透传，物理阻断“外框 1950px vs 客户区 2880px”撕裂与半截原生按钮外露；
            // 非最大化态 100% 透传给 GPUI 原生处理，零干扰窗口圆角、TitleBar 拖拽与 Snap Layouts。
            if wparam.0 != 0 && lparam.0 != 0 && IsZoomed(hwnd).as_bool() && !IsIconic(hwnd).as_bool() {
                let params = &mut *(lparam.0 as *mut NCCALCSIZE_PARAMS);
                let incoming = PhysicalRect::from(params.rgrc[0]);
                let hmon = MonitorFromRect(&params.rgrc[0], MONITOR_DEFAULTTONEAREST);
                let eff_mon = if hmon.0.is_null() {
                    MonitorFromWindow(hwnd, MONITOR_DEFAULTTONEAREST)
                } else {
                    hmon
                };
                let preserve_backdrop = has_active_translucent_backdrop(hwnd);
                if let Some((_mon, _work, target_client, _)) =
                    query_maximized_bounds_for_monitor(eff_mon, preserve_backdrop)
                {
                    if let Some(clamped) = clamp_maximized_nccalcsize_rect(incoming, target_client)
                    {
                        params.rgrc[0] = clamped.into();
                        return LRESULT(0);
                    }
                }
            }
        }
        WM_SIZE => {
            if wparam.0 != SIZE_MINIMIZED as usize {
                // 先更新全屏覆盖标志，确保后续 GPUI 同步重绘首帧即命中安全保底色板
                set_hwnd_full_monitor_covered(hwnd, is_window_covering_full_monitor(hwnd));
            }
            // 若当前正在消费异步补发的 WM_SIZE 且排队期间窗口又发生了新缩放，
            // 用当前实时 GetClientRect 尺寸就地校正，防止陈旧尺寸倒流覆盖新布局。
            let mut eff_wparam = wparam;
            let mut eff_lparam = lparam;
            if wparam.0 != SIZE_MINIMIZED as usize {
                let is_pending = GPUI_GUARD_STATES.with(|cell| {
                    cell.try_borrow()
                        .ok()
                        .and_then(|m| m.get(&raw).map(|s| s.resync.pending_swapchain_resync))
                        .unwrap_or(false)
                });
                if is_pending {
                    let (msg_w, msg_h) = unpack_wm_size_lparam(lparam);
                    let mut cr = RECT::default();
                    if GetClientRect(hwnd, &mut cr).is_ok() {
                        let real_w = cr.right - cr.left;
                        let real_h = cr.bottom - cr.top;
                        if real_w > 0 && real_h > 0 && (msg_w != real_w || msg_h != real_h) {
                            eff_wparam = WPARAM(if IsZoomed(hwnd).as_bool() {
                                SIZE_MAXIMIZED as usize
                            } else {
                                SIZE_RESTORED as usize
                            });
                            eff_lparam = pack_wm_size_lparam(real_w, real_h);
                        }
                    }
                }
            }
            let res = DefSubclassProc(hwnd, msg, eff_wparam, eff_lparam);
            let (cw, ch) = unpack_wm_size_lparam(eff_lparam);
            let resync_action = GPUI_GUARD_STATES.with(|cell| {
                if let Ok(mut map) = cell.try_borrow_mut() {
                    if let Some(st) = map.get_mut(&raw) {
                        return st.resync.on_wm_size(eff_wparam.0, cw, ch);
                    }
                }
                None
            });
            if eff_wparam.0 != SIZE_MINIMIZED as usize {
                let now_maximized = IsZoomed(hwnd).as_bool();
                let now_full_monitor = is_window_covering_full_monitor(hwnd);
                set_hwnd_full_monitor_covered(hwnd, now_full_monitor);
                let edge_changed = GPUI_GUARD_STATES.with(|cell| {
                    if let Ok(mut map) = cell.try_borrow_mut() {
                        if let Some(st) = map.get_mut(&raw) {
                            let changed = st.was_maximized != now_maximized
                                || st.was_full_monitor != now_full_monitor;
                            st.was_maximized = now_maximized;
                            st.was_full_monitor = now_full_monitor;
                            return changed;
                        }
                    }
                    false
                });
                if edge_changed {
                    let _ = reassert_dwm_surface_backdrop(hwnd, false);
                }
            }
            if let Some(action) = resync_action {
                let _ = PostMessageW(
                    Some(hwnd),
                    WM_SIZE,
                    WPARAM(action.size_type),
                    pack_wm_size_lparam(action.width, action.height),
                );
            }
            return res;
        }
        WM_SHOWWINDOW => {
            let res = DefSubclassProc(hwnd, msg, wparam, lparam);
            if wparam.0 != 0 {
                let is_iconic = IsIconic(hwnd).as_bool();
                let is_zoomed = IsZoomed(hwnd).as_bool();
                // Issue #525 显现自愈护城河：若隐藏复显时已处于 WS_MAXIMIZE 但真实外框显著小于目标最大化外框，
                // 投递一次性异步自愈消息（不在 WM_SHOWWINDOW 内同步重入 SetWindowPos），待显示收尾后自动铺满并重同步 SwapChain。
                if is_zoomed && !is_iconic {
                    let mut wr = RECT::default();
                    if GetWindowRect(hwnd, &mut wr).is_ok() {
                        let hmon = MonitorFromWindow(hwnd, MONITOR_DEFAULTTONEAREST);
                        if let Some(desired_outer) = query_desired_maximized_outer_rect(hwnd, hmon)
                        {
                            if should_heal_shrunken_maximized_window(
                                PhysicalRect::from(wr),
                                desired_outer,
                            ) {
                                let should_post = GPUI_GUARD_STATES.with(|cell| {
                                    if let Ok(mut map) = cell.try_borrow_mut() {
                                        if let Some(st) = map.get_mut(&raw) {
                                            if !st.pending_maximize_heal {
                                                st.pending_maximize_heal = true;
                                                return true;
                                            }
                                        }
                                    }
                                    false
                                });
                                if should_post {
                                    let _ = PostMessageW(
                                        Some(hwnd),
                                        WM_APP_HEAL_MAXIMIZED_GEOM,
                                        WPARAM(0),
                                        LPARAM(0),
                                    );
                                }
                            }
                        }
                    }
                }
                let mut cr = RECT::default();
                if GetClientRect(hwnd, &mut cr).is_ok() {
                    let cw = cr.right - cr.left;
                    let ch = cr.bottom - cr.top;
                    let action = GPUI_GUARD_STATES.with(|cell| {
                        if let Ok(mut map) = cell.try_borrow_mut() {
                            if let Some(st) = map.get_mut(&raw) {
                                return st
                                    .resync
                                    .on_surface_geometry_event(true, is_iconic, is_zoomed, cw, ch);
                            }
                        }
                        None
                    });
                    if let Some(act) = action {
                        let _ = PostMessageW(
                            Some(hwnd),
                            WM_SIZE,
                            WPARAM(act.size_type),
                            pack_wm_size_lparam(act.width, act.height),
                        );
                    }
                }
            } else {
                GPUI_GUARD_STATES.with(|cell| {
                    if let Ok(mut map) = cell.try_borrow_mut() {
                        if let Some(st) = map.get_mut(&raw) {
                            st.pending_maximize_heal = false;
                        }
                    }
                });
            }
            return res;
        }
        WM_APP_HEAL_MAXIMIZED_GEOM => {
            GPUI_GUARD_STATES.with(|cell| {
                if let Ok(mut map) = cell.try_borrow_mut() {
                    if let Some(st) = map.get_mut(&raw) {
                        st.pending_maximize_heal = false;
                    }
                }
            });
            if IsWindow(Some(hwnd)).as_bool() && IsZoomed(hwnd).as_bool() && !IsIconic(hwnd).as_bool() {
                let mut wr = RECT::default();
                if GetWindowRect(hwnd, &mut wr).is_ok() {
                    let hmon = MonitorFromWindow(hwnd, MONITOR_DEFAULTTONEAREST);
                    if let Some(desired_outer) = query_desired_maximized_outer_rect(hwnd, hmon) {
                        if should_heal_shrunken_maximized_window(
                            PhysicalRect::from(wr),
                            desired_outer,
                        ) {
                            let _ = SetWindowPos(
                                hwnd,
                                None,
                                desired_outer.left,
                                desired_outer.top,
                                desired_outer.width().max(1),
                                desired_outer.height().max(1),
                                SWP_NOZORDER
                                    | SWP_NOACTIVATE
                                    | SWP_FRAMECHANGED
                                    | SWP_ASYNCWINDOWPOS,
                            );
                            let mut cr = RECT::default();
                            if GetClientRect(hwnd, &mut cr).is_ok() {
                                let cw = cr.right - cr.left;
                                let ch = cr.bottom - cr.top;
                                let action = GPUI_GUARD_STATES.with(|cell| {
                                    if let Ok(mut map) = cell.try_borrow_mut() {
                                        if let Some(st) = map.get_mut(&raw) {
                                            return st.resync.on_surface_geometry_event(
                                                true,
                                                false,
                                                true,
                                                cw,
                                                ch,
                                            );
                                        }
                                    }
                                    None
                                });
                                if let Some(act) = action {
                                    let _ = PostMessageW(
                                        Some(hwnd),
                                        WM_SIZE,
                                        WPARAM(act.size_type),
                                        pack_wm_size_lparam(act.width, act.height),
                                    );
                                }
                            }
                        }
                    }
                }
            }
            return LRESULT(0);
        }
        WM_DPICHANGED | WM_DISPLAYCHANGE => {
            let res = DefSubclassProc(hwnd, msg, wparam, lparam);
            if msg == WM_DISPLAYCHANGE {
                notify_display_or_theme_changed();
            }
            let is_iconic = IsIconic(hwnd).as_bool();
            let is_zoomed = IsZoomed(hwnd).as_bool();
            let mut cr = RECT::default();
            if GetClientRect(hwnd, &mut cr).is_ok() {
                let cw = cr.right - cr.left;
                let ch = cr.bottom - cr.top;
                let action = GPUI_GUARD_STATES.with(|cell| {
                    if let Ok(mut map) = cell.try_borrow_mut() {
                        if let Some(st) = map.get_mut(&raw) {
                            return st
                                .resync
                                .on_surface_geometry_event(false, is_iconic, is_zoomed, cw, ch);
                        }
                    }
                    None
                });
                if let Some(act) = action {
                    let _ = PostMessageW(
                        Some(hwnd),
                        WM_SIZE,
                        WPARAM(act.size_type),
                        pack_wm_size_lparam(act.width, act.height),
                    );
                }
            }
            return res;
        }
        WM_DWMCOMPOSITIONCHANGED => {
            let res = DefSubclassProc(hwnd, msg, wparam, lparam);
            let _ = reassert_dwm_surface_backdrop(hwnd, true);
            return res;
        }
        WM_SETTINGCHANGE => {
            let res = DefSubclassProc(hwnd, msg, wparam, lparam);
            notify_display_or_theme_changed();
            // GPUI 在收到系统 ImmersiveColorSet 广播后会按系统明暗覆写 DWMWA_USE_IMMERSIVE_DARK_MODE；
            // 此处立即以 Tools3000 权威明暗态与材质重申 DWM 属性，杜绝锁浅/锁深模式被系统广播冲翻！
            if is_immersive_color_set_lparam(lparam) {
                let _ = reassert_dwm_surface_backdrop(hwnd, false);
            }
            return res;
        }
        WM_THEMECHANGED => {
            let res = DefSubclassProc(hwnd, msg, wparam, lparam);
            notify_display_or_theme_changed();
            let _ = reassert_dwm_surface_backdrop(hwnd, false);
            return res;
        }
        WM_IME_STARTCOMPOSITION => {
            // 纯观测追踪：100% 透传给 GPUI 原生 IME 处理链，绝不阻断或改写任何消息参数
            set_ime_tracked_state(raw, true);
        }
        WM_IME_COMPOSITION => {
            update_ime_tracked_on_composition(raw, lparam.0 as u32);
        }
        WM_IME_ENDCOMPOSITION => {
            set_ime_tracked_state(raw, false);
        }
        WM_NCDESTROY => {
            cleanup_dwm_backdrop_cache(hwnd);
            set_hwnd_full_monitor_covered(hwnd, false);
            unregister_ime_tracked_hwnd(raw);
            GPUI_GUARD_STATES.with(|cell| {
                if let Ok(mut map) = cell.try_borrow_mut() {
                    map.remove(&raw);
                }
            });
            let _ = RemoveWindowSubclass(
                hwnd,
                Some(gpui_maximize_backdrop_guard_proc),
                GPUI_MAXIMIZE_GUARD_SUBCLASS_ID,
            );
        }
        _ => {}
    }
    DefSubclassProc(hwnd, msg, wparam, lparam)
    }
}

/// 为 GPUI 无边框主应用窗幂等挂载「最大化安全工作区 + DWM 材质与明暗保活」零干扰守护子类：
/// - 绝不剥离 `WS_CAPTION`、绝不干扰正常窗口态的 GPUI `WM_NCHITTEST` / TitleBar / Snap Layouts / 圆角；
/// - 最大化时严格将外框与客户区收敛至目标显示器安全工作区（含自动隐藏任务栏 2px 避让与半透材质全屏 1px 防护），
///   彻底杜绝覆盖任务栏、4 边 8px 溢出裁切及 Win11 DWM 撤销 Mica/Acrylic 暴露 `(0,0,0,0)` 纯黑底色；
/// - 监听最大化/还原边沿、`WM_DWMCOMPOSITIONCHANGED` 与系统 `ImmersiveColorSet` 广播，实时重申权威明暗与材质。
pub fn install_gpui_maximize_backdrop_guard(hwnd: HWND) -> bool {
    if hwnd.0.is_null() || !unsafe { IsWindow(Some(hwnd)).as_bool() } {
        return false;
    }
    let raw = hwnd.0 as isize;
    let already_installed = GPUI_GUARD_STATES.with(|cell| {
        cell.try_borrow()
            .ok()
            .map(|map| map.contains_key(&raw))
            .unwrap_or(false)
    });
    if already_installed {
        return true;
    }
    let init_max = unsafe { IsZoomed(hwnd).as_bool() };
    let init_iconic = unsafe { IsIconic(hwnd).as_bool() };
    let init_full = is_window_covering_full_monitor(hwnd);
    let (init_cw, init_ch) = unsafe {
        let mut cr = RECT::default();
        if GetClientRect(hwnd, &mut cr).is_ok() {
            ((cr.right - cr.left).max(0), (cr.bottom - cr.top).max(0))
        } else {
            (0, 0)
        }
    };
    set_hwnd_full_monitor_covered(hwnd, init_full);
    let ok = unsafe {
        SetWindowSubclass(
            hwnd,
            Some(gpui_maximize_backdrop_guard_proc),
            GPUI_MAXIMIZE_GUARD_SUBCLASS_ID,
            0,
        )
        .as_bool()
    };
    if ok {
        register_ime_tracked_hwnd(raw);
        GPUI_GUARD_STATES.with(|cell| {
            if let Ok(mut map) = cell.try_borrow_mut() {
                map.insert(
                    raw,
                    GpuiGuardState {
                        was_maximized: init_max,
                        was_full_monitor: init_full,
                        pending_maximize_heal: false,
                        resync: SwapchainResyncTracker {
                            was_minimized: init_iconic,
                            pending_swapchain_resync: false,
                            last_client_w: init_cw,
                            last_client_h: init_ch,
                        },
                    },
                );
            }
        });
    }
    ok
}

unsafe extern "system" fn gpui_ime_observer_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
    _uid: usize,
    _ref_data: usize,
) -> LRESULT {
    unsafe {
    let raw = hwnd.0 as isize;
    match msg {
        WM_DISPLAYCHANGE | WM_SETTINGCHANGE | WM_THEMECHANGED => {
            let res = DefSubclassProc(hwnd, msg, wparam, lparam);
            notify_display_or_theme_changed();
            return res;
        }
        WM_IME_STARTCOMPOSITION => set_ime_tracked_state(raw, true),
        WM_IME_COMPOSITION => update_ime_tracked_on_composition(raw, lparam.0 as u32),
        WM_IME_ENDCOMPOSITION => set_ime_tracked_state(raw, false),
        WM_NCDESTROY => {
            unregister_ime_tracked_hwnd(raw);
            GPUI_IME_OBSERVER_HWNDS.with(|cell| {
                if let Ok(mut map) = cell.try_borrow_mut() {
                    map.remove(&raw);
                }
            });
            let _ = RemoveWindowSubclass(
                hwnd,
                Some(gpui_ime_observer_proc),
                GPUI_IME_OBSERVER_SUBCLASS_ID,
            );
        }
        _ => {}
    }
    DefSubclassProc(hwnd, msg, wparam, lparam)
    }
}

/// 为 GPUI 悬浮弹窗（极速添加待办 / 托盘菜单 / 超级面板）幂等挂载纯观测 IME 状态追踪子类：
/// - 仅监听 `WM_IME_STARTCOMPOSITION` / `WM_IME_COMPOSITION` / `WM_IME_ENDCOMPOSITION` 并 100% 透传；
/// - 使 `is_ime_composing(hwnd)` 零 `ImmGetContext` 开销即刻命中，绝不干扰 Win11 TSF 输入法！
pub fn install_gpui_ime_observer(hwnd: HWND) -> bool {
    if hwnd.0.is_null() || !unsafe { IsWindow(Some(hwnd)).as_bool() } {
        return false;
    }
    let raw = hwnd.0 as isize;
    // 若已挂载主窗守护或通用无边框子类，它们已内置同等 IME 观测，无需重复安装
    let already_covered = GPUI_GUARD_STATES.with(|cell| {
        cell.try_borrow()
            .ok()
            .map(|m| m.contains_key(&raw))
            .unwrap_or(false)
    }) || SUBCLASS_STATES.with(|cell| {
        cell.try_borrow()
            .ok()
            .map(|m| m.contains_key(&raw))
            .unwrap_or(false)
    }) || GPUI_IME_OBSERVER_HWNDS.with(|cell| {
        cell.try_borrow()
            .ok()
            .map(|m| m.contains_key(&raw))
            .unwrap_or(false)
    });
    if already_covered {
        register_ime_tracked_hwnd(raw);
        return true;
    }
    let ok = unsafe {
        SetWindowSubclass(
            hwnd,
            Some(gpui_ime_observer_proc),
            GPUI_IME_OBSERVER_SUBCLASS_ID,
            0,
        )
        .as_bool()
    };
    if ok {
        register_ime_tracked_hwnd(raw);
        GPUI_IME_OBSERVER_HWNDS.with(|cell| {
            if let Ok(mut map) = cell.try_borrow_mut() {
                map.insert(raw, ());
            }
        });
    }
    ok
}

/// 为任意无边框 HWND 挂载通用 Win32 8 向缩放/圆角/防闪框/IME 追踪 Subclass
pub fn install_universal_frameless_subclass(hwnd: HWND, cfg: UniversalWindowChromeConfig) -> bool {
    if hwnd.0.is_null() || !unsafe { IsWindow(Some(hwnd)).as_bool() } {
        return false;
    }
    let raw = hwnd.0 as isize;
    let init_max = unsafe { IsZoomed(hwnd).as_bool() };
    SUBCLASS_STATES.with(|cell| {
        if let Ok(mut map) = cell.try_borrow_mut() {
            map.insert(
                raw,
                SubclassState {
                    cfg: cfg.clone(),
                    using_win10_rgn: false,
                    ime_composing: false,
                    was_maximized: init_max,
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
    if ok {
        register_ime_tracked_hwnd(raw);
    }
    apply_universal_chrome(hwnd, &cfg);
    ok
}

pub fn uninstall_universal_frameless_subclass(hwnd: HWND) {
    if hwnd.0.is_null() {
        return;
    }
    let raw = hwnd.0 as isize;
    unregister_ime_tracked_hwnd(raw);
    SUBCLASS_STATES.with(|cell| {
        if let Ok(mut map) = cell.try_borrow_mut() {
            map.remove(&raw);
        }
    });
    unsafe {
        let _ = RemoveWindowSubclass(hwnd, Some(universal_frameless_subclass_proc), UNIVERSAL_SUBCLASS_ID);
    }
}

/// 单一事实源便捷查询：结合本 HWND 的半透 DWM 材质缓存，计算该窗口在目标显示器 `hmon` 上的期望最大化物理外框
pub fn query_desired_maximized_outer_rect(hwnd: HWND, hmon: HMONITOR) -> Option<PhysicalRect> {
    let preserve_backdrop = has_active_translucent_backdrop(hwnd);
    query_desired_maximized_outer_rect_for_monitor(hwnd, hmon, preserve_backdrop)
}

/// 静默更新窗口的 `WINDOWPLACEMENT::rcNormalPosition`（不改变隐藏窗口的可见性，且不对 `WS_MAXIMIZE` 窗口施加缩框）：
/// - 对标准顶层非 `WS_EX_TOOLWINDOW` 窗口自动执行「屏幕坐标 -> 主屏工作区坐标」换算，消除顶部/左侧任务栏偏移；
/// - 窗口当前隐藏时强制以 `SW_HIDE` 写回，确保绝不提前显现或触发同步激活闪屏。
pub fn update_window_normal_placement_silently(
    hwnd: HWND,
    normal_screen_rect: PhysicalRect,
) -> bool {
    if hwnd.0.is_null() || !normal_screen_rect.is_valid() || !unsafe { IsWindow(Some(hwnd)).as_bool() } {
        return false;
    }
    unsafe {
        let mut wp = WINDOWPLACEMENT {
            length: std::mem::size_of::<WINDOWPLACEMENT>() as u32,
            ..Default::default()
        };
        if GetWindowPlacement(hwnd, &mut wp).is_err() {
            return false;
        }
        let ex_style = GetWindowLongPtrW(hwnd, GWL_EXSTYLE);
        let is_tool_window = (ex_style & (WS_EX_TOOLWINDOW.0 as isize)) != 0;
        let ws_rect = if is_tool_window {
            normal_screen_rect
        } else {
            screen_rect_to_workspace_rect(normal_screen_rect, query_primary_monitor_work_origin())
        };
        wp.rcNormalPosition = ws_rect.into();
        if !IsWindowVisible(hwnd).as_bool() {
            wp.showCmd = SW_HIDE.0 as u32;
        }
        SetWindowPlacement(hwnd, &wp).is_ok()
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
    if hwnd.0.is_null() || !unsafe { IsWindow(Some(hwnd)).as_bool() } {
        return;
    }
    let set_once = || {
        // 叠加 SWP_ASYNCWINDOWPOS：同线程仍即时生效支持跨 DPI 二段落位，跨线程/队列隔离态永不阻塞主泵
        let mut flags = if topmost {
            SWP_ASYNCWINDOWPOS
        } else {
            SWP_NOZORDER | SWP_ASYNCWINDOWPOS
        };
        if no_activate {
            flags |= SWP_NOACTIVATE;
        }
        let insert = if topmost { HWND_TOPMOST } else { HWND_NOTOPMOST };
        unsafe {
            let _ = SetWindowPos(hwnd, Some(insert), x, y, w.max(1), h.max(1), flags);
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
    if hwnd.0.is_null() || !unsafe { IsWindow(Some(hwnd)).as_bool() } {
        return None;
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
    if is_window_maximized(hwnd) {
        // 严禁在异步 SW_RESTORE 生效前对 WS_MAXIMIZE 窗口同步 SetWindowPos 缩框
        let normal_rect =
            PhysicalRect::new(x, y, x.saturating_add(phys_w), y.saturating_add(phys_h));
        let _ = update_window_normal_placement_silently(hwnd, normal_rect);
        if topmost {
            set_window_topmost(hwnd, true);
        }
        unsafe {
            if IsWindowVisible(hwnd).as_bool() {
                let _ = ShowWindowAsync(hwnd, SW_RESTORE);
            }
        }
    } else {
        apply_window_rect_two_stage(hwnd, x, y, phys_w, phys_h, topmost, true);
    }
    Some((phys_w as u32, phys_h as u32))
}

pub fn set_window_topmost(hwnd: HWND, topmost: bool) {
    if hwnd.0.is_null() || !unsafe { IsWindow(Some(hwnd)).as_bool() } {
        return;
    }
    unsafe {
        let _ = SetWindowPos(
            hwnd,
            Some(if topmost { HWND_TOPMOST } else { HWND_NOTOPMOST }),
            0,
            0,
            0,
            0,
            SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE | SWP_ASYNCWINDOWPOS,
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
    // 统一使用 ShowWindowAsync 避免在 GPUI/Slint 主线程回调栈内同步重入 WndProc
    unsafe {
        let _ = ShowWindowAsync(hwnd, if maximized { SW_MAXIMIZE } else { SW_RESTORE });
    }
}

pub fn force_hide_hwnd(hwnd: HWND) {
    if hwnd.0.is_null() || !unsafe { IsWindow(Some(hwnd)).as_bool() } {
        return;
    }
    // 必须使用 ShowWindowAsync 而非同步 ShowWindow，防止在 GPUI/Slint 回调持有 AppCell/Entity
    // 可变借用期间同步重入 WndProc(WM_ACTIVATE/WM_SHOWWINDOW) 引发 BorrowMutError 静默吞键或卡死。
    unsafe {
        let _ = ShowWindowAsync(hwnd, SW_HIDE);
    }
}

/// 纯函数：识别外部截图/录屏覆盖层及易阻塞模态过渡窗口类名；
/// 此类窗口在销毁或收尾阶段常持有同步剪贴板/DWM 捕获/低级钩子，严禁对其执行 `AttachThreadInput`。
pub fn is_unsafe_attach_target_class(class_name: &str) -> bool {
    let trimmed = class_name.trim();
    if trimmed.is_empty() {
        return false;
    }
    let lower = trimmed.to_ascii_lowercase();
    lower.contains("screenshot")
        || lower.contains("snapshot")
        || lower.contains("snipping")
        || lower.contains("screenclipping")
        || lower.contains("screencapture")
        || lower.contains("screen_capture")
        || lower.contains("captureoverlay")
        || lower.contains("capture_overlay")
        || lower.contains("wxsnapshot")
        || lower.contains("wechatcapture")
        || lower.contains("txguifoundation")
        || lower == "qt51514qwindowtoolsavebits"
        || lower == "screenclippinghost"
        || lower == "microsoft.ui.content.desktopchildsitebridge"
}

/// 纯函数输入：前景窗口健康探活指标快照
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct AttachThreadProbeInput {
    pub fg_valid_window: bool,
    pub fg_tid: u32,
    pub cur_tid: u32,
    pub fg_is_hung: bool,
    pub wm_null_responsive: bool,
    pub unsafe_overlay_class: bool,
}

/// 纯函数：根据前景窗口探活结果裁决本次前台破锁是否允许调用 `AttachThreadInput`
#[inline]
pub const fn should_allow_attach_thread_input(input: AttachThreadProbeInput) -> bool {
    input.fg_valid_window
        && input.fg_tid != 0
        && input.fg_tid != input.cur_tid
        && !input.fg_is_hung
        && input.wm_null_responsive
        && !input.unsafe_overlay_class
}

/// 纯函数：根据目标最大化意愿与当前窗口最小化/最大化状态裁决 `ShowWindowAsync` 指令
#[inline]
pub const fn compute_foreground_show_cmd(
    want_maximized: bool,
    is_iconic: bool,
    is_zoomed: bool,
) -> SHOW_WINDOW_CMD {
    if want_maximized {
        SW_SHOWMAXIMIZED
    } else if is_iconic || is_zoomed {
        SW_RESTORE
    } else {
        SW_SHOW
    }
}

/// 实机探活守卫：确认前景窗口存活、未挂起、非已知截图覆盖层且 50ms 内响应 `WM_NULL`，
/// 仅全部通过时才返回可安全挂载的 `fg_tid`；任一不满足立即返回 `None` 走纯无阻塞激活路径。
unsafe fn probe_safe_attach_target_tid(fg: HWND, cur_tid: u32) -> Option<u32> {
    if fg.0.is_null() {
        return None;
    }
    unsafe {
    let fg_valid_window = IsWindow(Some(fg)).as_bool();
    if !fg_valid_window {
        return None;
    }
    let fg_tid = GetWindowThreadProcessId(fg, None);
    if fg_tid == 0 || fg_tid == cur_tid {
        return None;
    }
    let fg_is_hung = IsHungAppWindow(fg).as_bool();
    if fg_is_hung {
        return None;
    }

    let mut cls_buf = [0u16; 128];
    let cls_len = GetClassNameW(fg, &mut cls_buf);
    let unsafe_overlay_class = if cls_len > 0 {
        let cls = String::from_utf16_lossy(&cls_buf[..cls_len as usize]);
        is_unsafe_attach_target_class(&cls)
    } else {
        false
    };
    if unsafe_overlay_class {
        return None;
    }

    // 实测目标前景窗口消息循环是否在 50ms 内正常响应 WM_NULL；超时或 hung 立即放弃 AttachThreadInput
    let mut probe_result: usize = 0;
    let wm_null_responsive = SendMessageTimeoutW(
        fg,
        WM_NULL,
        WPARAM(0),
        LPARAM(0),
        SMTO_ABORTIFHUNG | SMTO_BLOCK,
        ATTACH_THREAD_PROBE_TIMEOUT_MS,
        Some(&mut probe_result),
    ) != LRESULT(0);

    let allowed = should_allow_attach_thread_input(AttachThreadProbeInput {
        fg_valid_window,
        fg_tid,
        cur_tid,
        fg_is_hung,
        wm_null_responsive,
        unsafe_overlay_class,
    });
    if allowed {
        Some(fg_tid)
    } else {
        None
    }
    }
}

/// 跨进程稳态前台激活与最小化还原（消除窗口卡在任务栏闪烁，且免疫外部截图覆盖层/挂起线程死锁）
pub fn force_foreground_window(hwnd: HWND, want_maximized: bool, keep_topmost: bool) -> bool {
    if hwnd.0.is_null() || !unsafe { IsWindow(Some(hwnd)).as_bool() } {
        return false;
    }
    // 跨虚拟桌面平滑呼出守卫：多桌面场景下先将停留在旧虚拟桌面的常驻窗无感迁入当前桌面，
    // 彻底杜绝 ShowWindowAsync / SetForegroundWindow 把用户强行拽回原桌面（单桌面 0 COM 零开销）。
    let _ = crate::virtual_desktop::ensure_window_on_current_virtual_desktop(hwnd);
    unsafe {
        let is_iconic = IsIconic(hwnd).as_bool();
        let is_zoomed = IsZoomed(hwnd).as_bool();
        let show_cmd = compute_foreground_show_cmd(want_maximized, is_iconic, is_zoomed);

        // 全程采用 ShowWindowAsync 避免同步重入 WndProc 或被外部钩子/挂起线程拖死主消息泵
        let _ = ShowWindowAsync(hwnd, show_cmd);
        let _ = BringWindowToTop(hwnd);
        let _ = SetForegroundWindow(hwnd);
        if GetForegroundWindow() == hwnd {
            let _ = SetFocus(Some(hwnd));
            return true;
        }

        let fg = GetForegroundWindow();
        let cur_tid = GetCurrentThreadId();
        let safe_fg_tid = probe_safe_attach_target_tid(fg, cur_tid);
        let swp_flags = SWP_NOMOVE | SWP_NOSIZE | SWP_ASYNCWINDOWPOS;

        if let Some(fg_tid) = safe_fg_tid {
            // 仅在目标线程实测 50ms 内健康响应且非外部截图覆盖层时才短时借道 AttachThreadInput
            let attached = AttachThreadInput(cur_tid, fg_tid, true).as_bool();
            if !keep_topmost {
                let _ = SetWindowPos(hwnd, Some(HWND_TOPMOST), 0, 0, 0, 0, swp_flags);
                let _ = SetWindowPos(hwnd, Some(HWND_NOTOPMOST), 0, 0, 0, 0, swp_flags);
            } else {
                let _ = SetWindowPos(hwnd, Some(HWND_TOPMOST), 0, 0, 0, 0, swp_flags);
            }
            let _ = BringWindowToTop(hwnd);
            let _ = SetForegroundWindow(hwnd);
            let _ = SetFocus(Some(hwnd));

            if attached {
                let _ = AttachThreadInput(cur_tid, fg_tid, false);
            }
            if GetForegroundWindow() != hwnd {
                SwitchToThisWindow(hwnd, true);
                let _ = SetForegroundWindow(hwnd);
            }
        } else {
            // 防挂死降级通道：前景窗无效 / 已挂起 / 超过 50ms 无响应 / 属外部截图覆盖层时
            // 严禁 AttachThreadInput 与同步 SwitchToThisWindow，仅走无阻塞激活序列
            let _ = ShowWindowAsync(hwnd, show_cmd);
            if !keep_topmost {
                let _ = SetWindowPos(hwnd, Some(HWND_TOPMOST), 0, 0, 0, 0, swp_flags);
                let _ = SetWindowPos(hwnd, Some(HWND_NOTOPMOST), 0, 0, 0, 0, swp_flags);
            } else {
                let _ = SetWindowPos(hwnd, Some(HWND_TOPMOST), 0, 0, 0, 0, swp_flags);
            }
            let _ = BringWindowToTop(hwnd);
            let _ = SetForegroundWindow(hwnd);
            if GetForegroundWindow() == hwnd {
                let _ = SetFocus(Some(hwnd));
            }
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
    if hwnd.0.is_null() || !unsafe { IsWindow(Some(hwnd)).as_bool() } {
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

/// 零抖动双保险判断指定窗口当前是否处于中文/东亚 IME 组字态：
/// - 受管 GPUI 主窗与悬浮窗（已挂载 `gpui_maximize_backdrop_guard` / `gpui_ime_observer` /
///   `universal_frameless_subclass`）直接读取内核 `WM_IME_*` 实时维护的每窗口状态，**0 次 `ImmGetContext`**，
///   彻底避免干扰 Win11 TSF 候选框；
/// - 未挂载子类的外部/裸窗口回退 `ImmGetContext` + `ImmGetCompositionStringW(GCS_COMPSTR)`。
pub fn is_ime_composing(hwnd: HWND) -> bool {
    if hwnd.0.is_null() {
        return false;
    }
    let raw = hwnd.0 as isize;
    if let Some(tracked) = query_ime_tracked_state(raw) {
        return tracked;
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
    crate::capabilities::query_os_build_and_server().0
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

/// 纯函数：由 `RuntimeCapabilities` 确定性推导 `BackdropCapabilityReport`（尊重 Win10 / 高对比度 / WARP 混沌仿真与透明开关）
pub fn backdrop_capability_report_from_runtime(
    caps: &RuntimeCapabilities,
) -> BackdropCapabilityReport {
    let supports_win11_backdrop = matches!(caps.backdrop_tier, BackdropTier::Win11MicaAndAcrylic);
    let is_software_or_remote = caps.is_remote_session
        || matches!(caps.render_tier, RenderTier::SoftwareWarp)
        || (matches!(caps.render_tier, RenderTier::HardwareReduced)
            && !caps.is_windows_server
            && caps.dwm_composition_enabled);

    let summary_zh = if caps.high_contrast {
        "系统已启用高对比度模式，半透材质自动切换为高对比纯色实底".to_string()
    } else if supports_win11_backdrop {
        format!(
            "Windows 11 原生 DWM 硬件材质已就绪 (Build {})",
            caps.os_build
        )
    } else if caps.is_windows_server {
        format!(
            "当前为 Windows Server 环境 (Build {})，半透材质自动平滑降级为纯净瓷纸",
            caps.os_build
        )
    } else if !caps.dwm_composition_enabled {
        "系统桌面窗口合成 (DWM) 未启用，材质自动平滑降级为纯净瓷纸".to_string()
    } else if !caps.transparency_enabled {
        "系统已关闭窗口透明效果，半透材质自动平滑降级为纯净瓷纸".to_string()
    } else if caps.os_build > 0 && caps.os_build < WIN11_BACKDROP_MIN_BUILD {
        format!(
            "当前系统 Build {} 低于 Win11 22H2，云母与亚克力自动平滑降级为纯净瓷纸",
            caps.os_build
        )
    } else {
        "当前为虚拟机 / 远程桌面或软渲染环境，半透材质自动平滑降级为纯净瓷纸".to_string()
    };

    BackdropCapabilityReport {
        windows_build: caps.os_build,
        dwm_composition_enabled: caps.dwm_composition_enabled,
        is_software_or_remote,
        supports_win11_backdrop,
        summary_zh,
    }
}

/// 探测本机是否支持 Windows 11 22H2+ 原生硬件 DWM 云母与亚克力合成（结果缓存，O(1) 零抖动；
/// 自动联动 `RuntimeCapabilities`，支持 `TOOLS3000_SIMULATE_WIN10=1` 与 `TOOLS3000_SIMULATE_HIGH_CONTRAST=1`）
pub fn probe_backdrop_capabilities() -> &'static BackdropCapabilityReport {
    static CAP: OnceLock<BackdropCapabilityReport> = OnceLock::new();
    CAP.get_or_init(|| {
        let caps = runtime_capabilities();
        backdrop_capability_report_from_runtime(&caps)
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
    set_hwnd_full_monitor_covered(hwnd, false);
}

/// 同步校准每 HWND DWM 缓存中的 `mode` 字段（不重置 `dark` / `zero_margins` 初始化态）：
/// 当外部框架（如 GPUI `set_background_appearance`）直接向 Win32 写入 `DWMWA_SYSTEMBACKDROP_TYPE` 时调用，
/// 既防止紧随其后的 `apply_dwm_surface_backdrop` 对相同材质重复写入（引发双写闪烁），
/// 也防止目标为亚克力 (`Acrylic`) 而 GPUI 写了云母 (`Mica`) 时缓存误判一致而漏写亚克力。
pub fn record_external_dwm_backdrop_mode(hwnd: HWND, mode: DwmBackdropMode) {
    if hwnd.0.is_null() {
        return;
    }
    if let Ok(mut map) = dwm_backdrop_cache().lock() {
        if let Some(state) = map.get_mut(&(hwnd.0 as isize)) {
            state.mode = mode;
        }
    }
}

/// 查询指定 HWND 当前是否处于有效的 Win11 硬件半透材质态 (`Mica` / `MicaAlt` / `Acrylic`)
pub fn has_active_translucent_backdrop(hwnd: HWND) -> bool {
    if hwnd.0.is_null() {
        return false;
    }
    dwm_backdrop_cache()
        .lock()
        .ok()
        .and_then(|map| map.get(&(hwnd.0 as isize)).copied())
        .map(|st| st.mode != DwmBackdropMode::None)
        .unwrap_or(false)
}

/// 从每 HWND 权威缓存重申 DWM 沉浸明暗、边框色与系统表面材质（零闪屏恢复，供最大化/还原边沿、
/// `WM_DWMCOMPOSITIONCHANGED` 与系统 `ImmersiveColorSet` 广播后即时纠偏）
pub fn reassert_dwm_surface_backdrop(hwnd: HWND, re_extend_margins: bool) -> bool {
    if hwnd.0.is_null() || !unsafe { IsWindow(Some(hwnd)).as_bool() } {
        return false;
    }
    let Some(state) = dwm_backdrop_cache()
        .lock()
        .ok()
        .and_then(|map| map.get(&(hwnd.0 as isize)).copied())
    else {
        return false;
    };
    let cap = probe_backdrop_capabilities();
    let effective = resolve_effective_dwm_backdrop(state.mode, cap.supports_win11_backdrop);
    unsafe {
        let dark_val: i32 = if state.dark { 1 } else { 0 };
        let _ = DwmSetWindowAttribute(
            hwnd,
            DWMWA_USE_IMMERSIVE_DARK_MODE,
            (&dark_val as *const i32).cast(),
            std::mem::size_of::<i32>() as u32,
        );

        let border_color: COLORREF = if state.dark {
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

        const DWMWA_SYSTEMBACKDROP_TYPE_ATTR: DWMWINDOWATTRIBUTE = DWMWINDOWATTRIBUTE(38);
        if cap.windows_build >= 22621 {
            if re_extend_margins {
                let zero_margins = MARGINS {
                    cxLeftWidth: 0,
                    cxRightWidth: 0,
                    cyTopHeight: 0,
                    cyBottomHeight: 0,
                };
                let _ = DwmExtendFrameIntoClientArea(hwnd, &zero_margins);
            }
            let val = effective.dwmsbt_value();
            let _ = DwmSetWindowAttribute(
                hwnd,
                DWMWA_SYSTEMBACKDROP_TYPE_ATTR,
                (&val as *const u32).cast(),
                std::mem::size_of::<u32>() as u32,
            );
        }
    }
    true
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
    if hwnd.0.is_null() || !unsafe { IsWindow(Some(hwnd)).as_bool() } {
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
            map.retain(|&k, _| unsafe { IsWindow(Some(HWND(k as *mut _))).as_bool() });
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
    if hwnd.0.is_null() || !unsafe { IsWindow(Some(hwnd)).as_bool() } {
        return false;
    }
    // 幂等为悬浮弹窗挂载纯观测 IME 状态追踪子类，使 is_ime_composing(hwnd) 零 ImmGetContext 命中
    let _ = install_gpui_ime_observer(hwnd);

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
#[path = "chrome_tests.rs"]
mod tests;

#[cfg(test)]
mod epoch_tests {
    use super::*;

    #[test]
    fn display_or_theme_change_epoch_is_monotonic() {
        use windows::core::w;
        use windows::Win32::Foundation::HINSTANCE;
        use windows::Win32::UI::WindowsAndMessaging::{
            CreateWindowExW, DefWindowProcW, DestroyWindow, RegisterClassW, SendMessageW,
            WINDOW_EX_STYLE, WNDCLASSW, WS_OVERLAPPEDWINDOW,
        };

        let e0 = display_or_theme_change_epoch();
        assert!(e0 >= 1);

        let e1 = bump_display_or_theme_change_epoch_for_test();
        assert!(e1 > e0);
        assert!(display_or_theme_change_epoch() >= e1);

        let e2 = bump_display_or_theme_change_epoch_for_test();
        assert!(e2 > e1);

        unsafe extern "system" fn dummy_epoch_proc(
            hwnd: HWND,
            msg: u32,
            wparam: WPARAM,
            lparam: LPARAM,
        ) -> LRESULT {
            unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) }
        }

        unsafe {
            let cls = w!("Tools3000_DisplayThemeEpoch_TestWnd");
            let wc = WNDCLASSW {
                lpfnWndProc: Some(dummy_epoch_proc),
                hInstance: HINSTANCE::default(),
                lpszClassName: cls,
                ..Default::default()
            };
            let _ = RegisterClassW(&wc);

            let hwnd = CreateWindowExW(
                WINDOW_EX_STYLE(0),
                cls,
                w!("EpochProbe"),
                WS_OVERLAPPEDWINDOW,
                0,
                0,
                320,
                200,
                None,
                None,
                None,
                None,
            )
            .expect("CreateWindowExW epoch probe");
            assert!(install_gpui_maximize_backdrop_guard(hwnd));

            let before_display = display_or_theme_change_epoch();
            let _ = SendMessageW(hwnd, WM_DISPLAYCHANGE, Some(WPARAM(32)), Some(LPARAM(0)));
            let after_display = display_or_theme_change_epoch();
            assert!(after_display > before_display);

            let _ = SendMessageW(hwnd, WM_SETTINGCHANGE, Some(WPARAM(0)), Some(LPARAM(0)));
            let after_setting = display_or_theme_change_epoch();
            assert!(after_setting > after_display);

            let _ = SendMessageW(hwnd, WM_THEMECHANGED, Some(WPARAM(0)), Some(LPARAM(0)));
            let after_theme = display_or_theme_change_epoch();
            assert!(after_theme > after_setting);

            let _ = DestroyWindow(hwnd);
        }
    }
}

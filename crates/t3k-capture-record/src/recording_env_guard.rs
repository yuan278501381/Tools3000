//! 录屏期间桌面图标与系统任务栏无损隐藏/自动恢复守卫 (`recording_env_guard.rs`)。
//!
//! 1:1 对齐 `main:src/capture/RecordingEnvironmentGuard.{h,cpp}`：
//! - 仅隐藏原本处于可见态的桌面图标层（`Progman` / `WorkerW` 下的 `SysListView32` 或 Win11 24H2 `SHELLDLL_DefView`）
//!   与主副屏系统任务栏（`Shell_TrayWnd` / `Shell_SecondaryTrayWnd` / `SecondaryTrayWnd`），
//!   绝不误显用户原本已隐藏的控件；
//! - 隐藏任务栏时配合 `SHAppBarMessage(ABM_SETSTATE, ABS_AUTOHIDE)` 释放 Windows 11 XAML 任务栏保留工作区；
//! - 独立窗口录制支持将目标窗口通过 `SetWindowPos(HWND_BOTTOM, SWP_NOMOVE|SWP_NOSIZE|SWP_NOACTIVATE)` 静默置底与恢复；
//! - 停录、取消倒计时及 `Drop` 析构均执行 100% 幂等还原；
//! - 严守依赖倒置 (`RecordingEnvOps` trait)：单测通过注入伪实现验证全路径，绝不触碰真实宿主桌面或任务栏。

use std::sync::{Arc, Mutex};

use t3k_logging::t3k_info;

/// Windows AppBar 自动隐藏标志 (`ABS_AUTOHIDE = 0x1`)。
pub const APPBAR_STATE_AUTOHIDE: u32 = 0x0000_0001;

/// 抽象的窗口显隐指令（与平台 `SW_*` 常量解耦）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EnvShowWindowCmd {
    Hide,
    ShowNoActivate,
    Restore,
}

/// 抽象的窗口 Z-Order 调整指令（与平台 `HWND_*` / `SWP_*` 常量解耦）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EnvWindowZOrder {
    BottomNoActivate,
    TopNoActivate,
    TopShow,
}

/// 平台窗口环境操作抽象（DIP：生产环境注入 `Win32RecordingEnvOps`，单元测试注入内存假实现）。
pub trait RecordingEnvOps: Send + Sync {
    fn is_window(&self, hwnd: isize) -> bool;
    fn is_window_visible(&self, hwnd: isize) -> bool;
    fn is_iconic(&self, hwnd: isize) -> bool;
    fn collect_desktop_icon_views(&self) -> Vec<isize>;
    fn collect_taskbar_windows(&self) -> Vec<isize>;
    fn find_primary_taskbar(&self) -> Option<isize>;
    fn get_taskbar_appbar_state(&self, primary_tray: isize) -> u32;
    fn set_taskbar_appbar_state(&self, primary_tray: isize, state: u32);
    fn show_window(&self, hwnd: isize, cmd: EnvShowWindowCmd);
    fn show_window_async(&self, hwnd: isize, cmd: EnvShowWindowCmd);
    fn set_window_zorder(&self, hwnd: isize, zorder: EnvWindowZOrder);
    fn set_foreground_window(&self, hwnd: isize);
    fn dwm_flush(&self);
}

#[derive(Debug, Default)]
struct GuardState {
    hidden_desktop_icon_views: Vec<isize>,
    hidden_taskbars: Vec<isize>,
    backgrounded_window: Option<isize>,
    active_hide_desktop: bool,
    active_hide_taskbar: bool,
    modified_appbar_state: bool,
    saved_appbar_state: u32,
}

/// 录屏环境守卫（线程安全，`Drop` 自动幂等还原全部改动）。
pub struct RecordingEnvironmentGuard {
    ops: Arc<dyn RecordingEnvOps>,
    state: Mutex<GuardState>,
}

impl Default for RecordingEnvironmentGuard {
    fn default() -> Self {
        Self::new()
    }
}

impl RecordingEnvironmentGuard {
    /// 构造生产环境守卫（Windows 下绑定真实 Win32 实现；非 Windows 下使用无副作用实现）。
    pub fn new() -> Self {
        #[cfg(windows)]
        {
            Self::with_ops(Arc::new(win_ops::Win32RecordingEnvOps))
        }
        #[cfg(not(windows))]
        {
            Self::with_ops(Arc::new(NoopRecordingEnvOps))
        }
    }

    /// 构造使用自定义 `RecordingEnvOps` 的守卫（推荐用于隔离单测，绝不触碰宿主桌面）。
    pub fn with_ops(ops: Arc<dyn RecordingEnvOps>) -> Self {
        Self {
            ops,
            state: Mutex::new(GuardState::default()),
        }
    }

    /// 在正式进入录制/倒计时前按需净化桌面环境（先幂等恢复旧会话，再按当前选项隐藏）。
    pub fn apply_for_session(&self, hide_desktop_icons: bool, hide_taskbar: bool) {
        self.restore_all();
        if !hide_desktop_icons && !hide_taskbar {
            return;
        }

        let mut st = self.state.lock().unwrap_or_else(|p| p.into_inner());
        st.active_hide_desktop = hide_desktop_icons;
        st.active_hide_taskbar = hide_taskbar;
        let mut changed_any = false;

        if hide_desktop_icons {
            for hwnd in self.ops.collect_desktop_icon_views() {
                if hwnd != 0
                    && self.ops.is_window(hwnd)
                    && self.ops.is_window_visible(hwnd)
                    && !st.hidden_desktop_icon_views.contains(&hwnd)
                {
                    self.ops.show_window(hwnd, EnvShowWindowCmd::Hide);
                    st.hidden_desktop_icon_views.push(hwnd);
                    changed_any = true;
                }
            }
        }

        if hide_taskbar {
            if let Some(primary_tray) = self.ops.find_primary_taskbar()
                && primary_tray != 0
                && self.ops.is_window(primary_tray)
            {
                let cur_state = self.ops.get_taskbar_appbar_state(primary_tray);
                if (cur_state & APPBAR_STATE_AUTOHIDE) == 0 {
                    st.saved_appbar_state = cur_state;
                    st.modified_appbar_state = true;
                    self.ops
                        .set_taskbar_appbar_state(primary_tray, cur_state | APPBAR_STATE_AUTOHIDE);
                }
            }

            for hwnd in self.ops.collect_taskbar_windows() {
                if hwnd != 0
                    && self.ops.is_window(hwnd)
                    && self.ops.is_window_visible(hwnd)
                    && !st.hidden_taskbars.contains(&hwnd)
                {
                    self.ops.show_window(hwnd, EnvShowWindowCmd::Hide);
                    st.hidden_taskbars.push(hwnd);
                    changed_any = true;
                }
            }
        }

        if changed_any {
            self.ops.dwm_flush();
            t3k_info!(
                "RecordingEnvironmentGuard: 已按需净化录屏环境 (desktop_views={}, taskbars={}, appbar_modified={})",
                st.hidden_desktop_icon_views.len(),
                st.hidden_taskbars.len(),
                st.modified_appbar_state
            );
        }
    }

    /// 录制期间轻量巡检，防止 Windows 11 Explorer 焦点切换时自动重刷常驻任务栏或图标层。
    pub fn keep_hidden_if_active(&self) {
        let st = self.state.lock().unwrap_or_else(|p| p.into_inner());
        if st.active_hide_desktop {
            for &hwnd in &st.hidden_desktop_icon_views {
                if hwnd != 0 && self.ops.is_window(hwnd) && self.ops.is_window_visible(hwnd) {
                    self.ops.show_window_async(hwnd, EnvShowWindowCmd::Hide);
                }
            }
        }
        if st.active_hide_taskbar {
            for &hwnd in &st.hidden_taskbars {
                if hwnd != 0 && self.ops.is_window(hwnd) && self.ops.is_window_visible(hwnd) {
                    self.ops.show_window_async(hwnd, EnvShowWindowCmd::Hide);
                }
            }
        }
    }

    /// 录制结束、取消或异常退出时 100% 幂等恢复全部被临时隐藏的系统窗口、AppBar 状态与置底目标窗。
    pub fn restore_all(&self) {
        let mut st = self.state.lock().unwrap_or_else(|p| p.into_inner());
        let had_any = st.active_hide_desktop
            || st.active_hide_taskbar
            || !st.hidden_desktop_icon_views.is_empty()
            || !st.hidden_taskbars.is_empty()
            || st.modified_appbar_state
            || st.backgrounded_window.is_some();

        st.active_hide_desktop = false;
        st.active_hide_taskbar = false;

        for hwnd in st.hidden_desktop_icon_views.drain(..) {
            if hwnd != 0 && self.ops.is_window(hwnd) {
                self.ops.show_window(hwnd, EnvShowWindowCmd::ShowNoActivate);
            }
        }

        if st.modified_appbar_state {
            if let Some(primary_tray) = self.ops.find_primary_taskbar()
                && primary_tray != 0
                && self.ops.is_window(primary_tray)
            {
                self.ops
                    .set_taskbar_appbar_state(primary_tray, st.saved_appbar_state);
            }
            st.modified_appbar_state = false;
            st.saved_appbar_state = 0;
        }

        for hwnd in st.hidden_taskbars.drain(..) {
            if hwnd != 0 && self.ops.is_window(hwnd) {
                self.ops.show_window(hwnd, EnvShowWindowCmd::ShowNoActivate);
            }
        }

        if let Some(bg_hwnd) = st.backgrounded_window.take()
            && bg_hwnd != 0
            && self.ops.is_window(bg_hwnd)
        {
            self.ops
                .set_window_zorder(bg_hwnd, EnvWindowZOrder::TopNoActivate);
        }

        if had_any {
            t3k_info!("RecordingEnvironmentGuard: 已幂等还原录屏桌面环境");
        }
    }

    /// 显式设置独立窗口录制目标的静默置底/恢复状态。
    /// 返回设置后是否处于静默后台置底态。
    pub fn set_window_background(&self, target_hwnd: isize, background: bool) -> bool {
        if target_hwnd == 0 || !self.ops.is_window(target_hwnd) {
            return false;
        }
        let mut st = self.state.lock().unwrap_or_else(|p| p.into_inner());
        if background {
            if self.ops.is_iconic(target_hwnd) {
                self.ops
                    .show_window_async(target_hwnd, EnvShowWindowCmd::ShowNoActivate);
            }
            self.ops
                .set_window_zorder(target_hwnd, EnvWindowZOrder::BottomNoActivate);
            st.backgrounded_window = Some(target_hwnd);
            true
        } else {
            if self.ops.is_iconic(target_hwnd) {
                self.ops
                    .show_window_async(target_hwnd, EnvShowWindowCmd::Restore);
            }
            self.ops
                .set_window_zorder(target_hwnd, EnvWindowZOrder::TopShow);
            self.ops.set_foreground_window(target_hwnd);
            if st.backgrounded_window == Some(target_hwnd) {
                st.backgrounded_window = None;
            }
            false
        }
    }

    /// 独立窗口录制：将目标窗口静默置底（`HWND_BOTTOM`）；再次调用恢复置顶/前台。
    /// 返回操作后是否处于静默后台态（`true` = 已置底，`false` = 已恢复）。
    pub fn toggle_background_window(&self, target_hwnd: isize) -> bool {
        if target_hwnd == 0 || !self.ops.is_window(target_hwnd) {
            return false;
        }
        let already_bg = {
            let st = self.state.lock().unwrap_or_else(|p| p.into_inner());
            st.backgrounded_window == Some(target_hwnd)
        };
        self.set_window_background(target_hwnd, !already_bg)
    }

    /// 查询当前是否有目标窗处于静默置底态。
    pub fn is_window_in_background(&self) -> bool {
        let st = self.state.lock().unwrap_or_else(|p| p.into_inner());
        st.backgrounded_window
            .is_some_and(|h| h != 0 && self.ops.is_window(h))
    }

    pub fn is_hide_desktop_active(&self) -> bool {
        self.state
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .active_hide_desktop
    }

    pub fn is_hide_taskbar_active(&self) -> bool {
        self.state
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .active_hide_taskbar
    }
}

impl Drop for RecordingEnvironmentGuard {
    fn drop(&mut self) {
        self.restore_all();
    }
}

/// 无副作用空实现（供测试或无桌面宿主环境复用）。
#[derive(Debug, Default, Clone, Copy)]
pub struct NoopRecordingEnvOps;

impl RecordingEnvOps for NoopRecordingEnvOps {
    fn is_window(&self, hwnd: isize) -> bool {
        hwnd != 0
    }
    fn is_window_visible(&self, _hwnd: isize) -> bool {
        false
    }
    fn is_iconic(&self, _hwnd: isize) -> bool {
        false
    }
    fn collect_desktop_icon_views(&self) -> Vec<isize> {
        Vec::new()
    }
    fn collect_taskbar_windows(&self) -> Vec<isize> {
        Vec::new()
    }
    fn find_primary_taskbar(&self) -> Option<isize> {
        None
    }
    fn get_taskbar_appbar_state(&self, _primary_tray: isize) -> u32 {
        0
    }
    fn set_taskbar_appbar_state(&self, _primary_tray: isize, _state: u32) {}
    fn show_window(&self, _hwnd: isize, _cmd: EnvShowWindowCmd) {}
    fn show_window_async(&self, _hwnd: isize, _cmd: EnvShowWindowCmd) {}
    fn set_window_zorder(&self, _hwnd: isize, _zorder: EnvWindowZOrder) {}
    fn set_foreground_window(&self, _hwnd: isize) {}
    fn dwm_flush(&self) {}
}

#[cfg(windows)]
mod win_ops {
    use std::ffi::c_void;

    use windows::Win32::Foundation::{HWND, LPARAM};
    use windows::Win32::System::LibraryLoader::{
        GetModuleHandleW, GetProcAddress, LOAD_LIBRARY_SEARCH_SYSTEM32, LoadLibraryExW,
    };
    use windows::Win32::UI::Shell::{ABM_GETSTATE, ABM_SETSTATE, APPBARDATA, SHAppBarMessage};
    use windows::Win32::UI::WindowsAndMessaging::{
        EnumWindows, FindWindowExW, FindWindowW, GetClassNameW, HWND_BOTTOM, HWND_TOP, IsIconic,
        IsWindow, IsWindowVisible, SW_HIDE, SW_RESTORE, SW_SHOWNA, SW_SHOWNOACTIVATE,
        SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOSIZE, SWP_SHOWWINDOW, SetForegroundWindow, SetWindowPos,
        ShowWindow, ShowWindowAsync,
    };
    use windows::core::{BOOL, HRESULT, PCSTR, PCWSTR};

    use super::{EnvShowWindowCmd, EnvWindowZOrder, RecordingEnvOps};

    pub(super) struct Win32RecordingEnvOps;

    fn to_hwnd(raw: isize) -> HWND {
        HWND(raw as *mut c_void)
    }

    fn push_unique(vec: &mut Vec<isize>, hwnd: HWND) {
        let raw = hwnd.0 as isize;
        if raw != 0 && unsafe { IsWindow(Some(hwnd)) }.as_bool() && !vec.contains(&raw) {
            vec.push(raw);
        }
    }

    fn wide_lit(s: &str) -> Vec<u16> {
        s.encode_utf16().chain(std::iter::once(0)).collect()
    }

    fn find_desktop_view_in_host(host: HWND) -> Option<HWND> {
        if host.0.is_null() {
            return None;
        }
        let def_cls = wide_lit("SHELLDLL_DefView");
        let def_view = unsafe { FindWindowExW(Some(host), None, PCWSTR(def_cls.as_ptr()), None) }
            .ok()
            .filter(|h| !h.0.is_null())?;
        let lv_cls = wide_lit("SysListView32");
        if let Ok(list_view) =
            unsafe { FindWindowExW(Some(def_view), None, PCWSTR(lv_cls.as_ptr()), None) }
            && !list_view.0.is_null()
            && unsafe { IsWindow(Some(list_view)) }.as_bool()
        {
            return Some(list_view);
        }
        // Windows 11 24H2 新桌面架构下若未挂载经典 SysListView32，直接作用于 SHELLDLL_DefView 图标承载层（保留底层壁纸）
        Some(def_view)
    }

    unsafe extern "system" fn enum_workerw_desktop_views(hwnd: HWND, lparam: LPARAM) -> BOOL {
        let mut cls = [0u16; 64];
        let len = unsafe { GetClassNameW(hwnd, &mut cls) } as usize;
        if len > 0 {
            let name = String::from_utf16_lossy(&cls[..len]);
            if name == "WorkerW"
                && let Some(target) = find_desktop_view_in_host(hwnd)
            {
                let out = unsafe { &mut *(lparam.0 as *mut Vec<isize>) };
                push_unique(out, target);
            }
        }
        BOOL(1)
    }

    unsafe extern "system" fn enum_secondary_taskbars(hwnd: HWND, lparam: LPARAM) -> BOOL {
        let mut cls = [0u16; 64];
        let len = unsafe { GetClassNameW(hwnd, &mut cls) } as usize;
        if len > 0 {
            let name = String::from_utf16_lossy(&cls[..len]);
            if name == "Shell_SecondaryTrayWnd" || name == "SecondaryTrayWnd" {
                let out = unsafe { &mut *(lparam.0 as *mut Vec<isize>) };
                push_unique(out, hwnd);
            }
        }
        BOOL(1)
    }

    impl RecordingEnvOps for Win32RecordingEnvOps {
        fn is_window(&self, hwnd: isize) -> bool {
            hwnd != 0 && unsafe { IsWindow(Some(to_hwnd(hwnd))) }.as_bool()
        }

        fn is_window_visible(&self, hwnd: isize) -> bool {
            hwnd != 0 && unsafe { IsWindowVisible(to_hwnd(hwnd)) }.as_bool()
        }

        fn is_iconic(&self, hwnd: isize) -> bool {
            hwnd != 0 && unsafe { IsIconic(to_hwnd(hwnd)) }.as_bool()
        }

        fn collect_desktop_icon_views(&self) -> Vec<isize> {
            let mut out = Vec::new();
            let progman_cls = wide_lit("Progman");
            if let Ok(progman) = unsafe { FindWindowW(PCWSTR(progman_cls.as_ptr()), None) }
                && let Some(target) = find_desktop_view_in_host(progman)
            {
                push_unique(&mut out, target);
            }
            let _ = unsafe {
                EnumWindows(
                    Some(enum_workerw_desktop_views),
                    LPARAM((&mut out as *mut Vec<isize>) as isize),
                )
            };
            out
        }

        fn collect_taskbar_windows(&self) -> Vec<isize> {
            let mut out = Vec::new();
            if let Some(primary) = self.find_primary_taskbar() {
                push_unique(&mut out, to_hwnd(primary));
            }
            let _ = unsafe {
                EnumWindows(
                    Some(enum_secondary_taskbars),
                    LPARAM((&mut out as *mut Vec<isize>) as isize),
                )
            };
            out
        }

        fn find_primary_taskbar(&self) -> Option<isize> {
            let tray_cls = wide_lit("Shell_TrayWnd");
            unsafe { FindWindowW(PCWSTR(tray_cls.as_ptr()), None) }
                .ok()
                .filter(|h| !h.0.is_null() && unsafe { IsWindow(Some(*h)) }.as_bool())
                .map(|h| h.0 as isize)
        }

        fn get_taskbar_appbar_state(&self, primary_tray: isize) -> u32 {
            let mut abd = APPBARDATA {
                cbSize: std::mem::size_of::<APPBARDATA>() as u32,
                hWnd: to_hwnd(primary_tray),
                ..Default::default()
            };
            unsafe { SHAppBarMessage(ABM_GETSTATE, &mut abd) as u32 }
        }

        fn set_taskbar_appbar_state(&self, primary_tray: isize, state: u32) {
            let mut abd = APPBARDATA {
                cbSize: std::mem::size_of::<APPBARDATA>() as u32,
                hWnd: to_hwnd(primary_tray),
                lParam: LPARAM(state as isize),
                ..Default::default()
            };
            let _ = unsafe { SHAppBarMessage(ABM_SETSTATE, &mut abd) };
        }

        fn show_window(&self, hwnd: isize, cmd: EnvShowWindowCmd) {
            let sw = match cmd {
                EnvShowWindowCmd::Hide => SW_HIDE,
                EnvShowWindowCmd::ShowNoActivate => SW_SHOWNA,
                EnvShowWindowCmd::Restore => SW_RESTORE,
            };
            let _ = unsafe { ShowWindow(to_hwnd(hwnd), sw) };
        }

        fn show_window_async(&self, hwnd: isize, cmd: EnvShowWindowCmd) {
            let sw = match cmd {
                EnvShowWindowCmd::Hide => SW_HIDE,
                EnvShowWindowCmd::ShowNoActivate => SW_SHOWNOACTIVATE,
                EnvShowWindowCmd::Restore => SW_RESTORE,
            };
            let _ = unsafe { ShowWindowAsync(to_hwnd(hwnd), sw) };
        }

        fn set_window_zorder(&self, hwnd: isize, zorder: EnvWindowZOrder) {
            let (insert_after, flags) = match zorder {
                EnvWindowZOrder::BottomNoActivate => {
                    (HWND_BOTTOM, SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE)
                }
                EnvWindowZOrder::TopNoActivate => {
                    (HWND_TOP, SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE)
                }
                EnvWindowZOrder::TopShow => (HWND_TOP, SWP_NOMOVE | SWP_NOSIZE | SWP_SHOWWINDOW),
            };
            let _ = unsafe { SetWindowPos(to_hwnd(hwnd), Some(insert_after), 0, 0, 0, 0, flags) };
        }

        fn set_foreground_window(&self, hwnd: isize) {
            let _ = unsafe { SetForegroundWindow(to_hwnd(hwnd)) };
        }

        fn dwm_flush(&self) {
            // 按需动态解析 dwmapi.dll!DwmFlush，严守冷启动 0 预载红线。
            type FnDwmFlush = unsafe extern "system" fn() -> HRESULT;
            let wide = wide_lit("dwmapi.dll");
            let hmod = unsafe { GetModuleHandleW(PCWSTR(wide.as_ptr())) }
                .or_else(|_| unsafe {
                    LoadLibraryExW(PCWSTR(wide.as_ptr()), None, LOAD_LIBRARY_SEARCH_SYSTEM32)
                })
                .ok();
            let Some(m) = hmod else {
                return;
            };
            if let Some(proc_addr) =
                unsafe { GetProcAddress(m, PCSTR(c"DwmFlush".as_ptr().cast())) }
            {
                let flush_fn = unsafe {
                    std::mem::transmute::<unsafe extern "system" fn() -> isize, FnDwmFlush>(
                        proc_addr,
                    )
                };
                let _ = unsafe { flush_fn() };
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use std::collections::HashMap;
    use std::sync::Mutex;

    use super::*;

    #[derive(Debug, Default)]
    struct MockEnvState {
        valid_windows: HashMap<isize, bool>,
        visible_windows: HashMap<isize, bool>,
        iconic_windows: HashMap<isize, bool>,
        desktop_views: Vec<isize>,
        taskbars: Vec<isize>,
        primary_taskbar: Option<isize>,
        appbar_state: u32,
        zorder_calls: Vec<(isize, EnvWindowZOrder)>,
        foreground_calls: Vec<isize>,
        show_calls: Vec<(isize, EnvShowWindowCmd, bool)>,
        dwm_flushes: u32,
    }

    struct MockRecordingEnvOps {
        inner: Mutex<MockEnvState>,
    }

    impl MockRecordingEnvOps {
        fn new(state: MockEnvState) -> Arc<Self> {
            Arc::new(Self {
                inner: Mutex::new(state),
            })
        }
    }

    impl RecordingEnvOps for MockRecordingEnvOps {
        fn is_window(&self, hwnd: isize) -> bool {
            self.inner
                .lock()
                .unwrap()
                .valid_windows
                .get(&hwnd)
                .copied()
                .unwrap_or(false)
        }

        fn is_window_visible(&self, hwnd: isize) -> bool {
            self.inner
                .lock()
                .unwrap()
                .visible_windows
                .get(&hwnd)
                .copied()
                .unwrap_or(false)
        }

        fn is_iconic(&self, hwnd: isize) -> bool {
            self.inner
                .lock()
                .unwrap()
                .iconic_windows
                .get(&hwnd)
                .copied()
                .unwrap_or(false)
        }

        fn collect_desktop_icon_views(&self) -> Vec<isize> {
            self.inner.lock().unwrap().desktop_views.clone()
        }

        fn collect_taskbar_windows(&self) -> Vec<isize> {
            self.inner.lock().unwrap().taskbars.clone()
        }

        fn find_primary_taskbar(&self) -> Option<isize> {
            self.inner.lock().unwrap().primary_taskbar
        }

        fn get_taskbar_appbar_state(&self, _primary_tray: isize) -> u32 {
            self.inner.lock().unwrap().appbar_state
        }

        fn set_taskbar_appbar_state(&self, _primary_tray: isize, state: u32) {
            self.inner.lock().unwrap().appbar_state = state;
        }

        fn show_window(&self, hwnd: isize, cmd: EnvShowWindowCmd) {
            let mut st = self.inner.lock().unwrap();
            st.show_calls.push((hwnd, cmd, false));
            match cmd {
                EnvShowWindowCmd::Hide => {
                    st.visible_windows.insert(hwnd, false);
                }
                EnvShowWindowCmd::ShowNoActivate | EnvShowWindowCmd::Restore => {
                    st.visible_windows.insert(hwnd, true);
                    st.iconic_windows.insert(hwnd, false);
                }
            }
        }

        fn show_window_async(&self, hwnd: isize, cmd: EnvShowWindowCmd) {
            let mut st = self.inner.lock().unwrap();
            st.show_calls.push((hwnd, cmd, true));
            match cmd {
                EnvShowWindowCmd::Hide => {
                    st.visible_windows.insert(hwnd, false);
                }
                EnvShowWindowCmd::ShowNoActivate | EnvShowWindowCmd::Restore => {
                    st.visible_windows.insert(hwnd, true);
                    st.iconic_windows.insert(hwnd, false);
                }
            }
        }

        fn set_window_zorder(&self, hwnd: isize, zorder: EnvWindowZOrder) {
            self.inner.lock().unwrap().zorder_calls.push((hwnd, zorder));
        }

        fn set_foreground_window(&self, hwnd: isize) {
            self.inner.lock().unwrap().foreground_calls.push(hwnd);
        }

        fn dwm_flush(&self) {
            self.inner.lock().unwrap().dwm_flushes += 1;
        }
    }

    #[test]
    fn hides_only_originally_visible_desktop_and_taskbars_and_restores_idempotently() {
        let mut st = MockEnvState::default();
        // 101: 可见桌面图标；102: 用户原本已隐藏的桌面视图（绝不可误显）
        // 201: 主任务栏可见；202: 副屏任务栏可见；203: 副屏已隐藏任务栏（绝不可误显）
        for (h, vis) in [
            (101, true),
            (102, false),
            (201, true),
            (202, true),
            (203, false),
        ] {
            st.valid_windows.insert(h, true);
            st.visible_windows.insert(h, vis);
        }
        st.desktop_views = vec![101, 102];
        st.taskbars = vec![201, 202, 203];
        st.primary_taskbar = Some(201);
        st.appbar_state = 0; // 原本未自动隐藏

        let ops = MockRecordingEnvOps::new(st);
        let guard = RecordingEnvironmentGuard::with_ops(ops.clone());

        guard.apply_for_session(true, true);
        {
            let cur = ops.inner.lock().unwrap();
            assert!(!cur.visible_windows[&101]);
            assert!(!cur.visible_windows[&102]);
            assert!(!cur.visible_windows[&201]);
            assert!(!cur.visible_windows[&202]);
            assert!(!cur.visible_windows[&203]);
            assert_eq!(cur.appbar_state, APPBAR_STATE_AUTOHIDE);
            assert_eq!(cur.dwm_flushes, 1);
        }

        // 模拟 Explorer 焦点切换重新把主任务栏刷成可见 -> keep_hidden_if_active 必须异步压回隐藏
        ops.inner.lock().unwrap().visible_windows.insert(201, true);
        guard.keep_hidden_if_active();
        assert!(!ops.inner.lock().unwrap().visible_windows[&201]);

        // 第一次还原
        guard.restore_all();
        let show_count_after_first = {
            let cur = ops.inner.lock().unwrap();
            assert!(cur.visible_windows[&101]);
            assert!(!cur.visible_windows[&102], "原本隐藏的视图绝不可被误显");
            assert!(cur.visible_windows[&201]);
            assert!(cur.visible_windows[&202]);
            assert!(!cur.visible_windows[&203], "原本隐藏的副屏任务栏绝不可被误显");
            assert_eq!(cur.appbar_state, 0, "AppBar 状态必须精准恢复原值");
            cur.show_calls.len()
        };

        // 第二次还原必须 100% 幂等（无多余 Win32 调用）
        guard.restore_all();
        assert_eq!(ops.inner.lock().unwrap().show_calls.len(), show_count_after_first);
    }

    #[test]
    fn drop_restores_hidden_desktop_and_backgrounded_window_automatically() {
        let mut st = MockEnvState::default();
        for h in [101, 201, 301] {
            st.valid_windows.insert(h, true);
            st.visible_windows.insert(h, true);
        }
        st.iconic_windows.insert(301, true);
        st.desktop_views = vec![101];
        st.taskbars = vec![201];
        st.primary_taskbar = Some(201);
        st.appbar_state = APPBAR_STATE_AUTOHIDE; // 用户原本已开启自动隐藏，不应改动

        let ops = MockRecordingEnvOps::new(st);
        {
            let guard = RecordingEnvironmentGuard::with_ops(ops.clone());
            guard.apply_for_session(true, true);
            assert!(guard.toggle_background_window(301));
            assert!(guard.is_window_in_background());
            {
                let cur = ops.inner.lock().unwrap();
                assert_eq!(
                    cur.zorder_calls.last(),
                    Some(&(301, EnvWindowZOrder::BottomNoActivate))
                );
                assert_eq!(cur.appbar_state, APPBAR_STATE_AUTOHIDE);
            }
        } // Drop 自动还原

        let cur = ops.inner.lock().unwrap();
        assert!(cur.visible_windows[&101]);
        assert!(cur.visible_windows[&201]);
        assert_eq!(cur.appbar_state, APPBAR_STATE_AUTOHIDE);
        assert_eq!(
            cur.zorder_calls.last(),
            Some(&(301, EnvWindowZOrder::TopNoActivate))
        );
    }
}

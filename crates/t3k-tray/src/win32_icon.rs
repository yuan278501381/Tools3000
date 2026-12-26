//! Win32 系统托盘 `Shell_NotifyIconW` 管理封装与 `TaskbarCreated` Explorer 重启自动重建。
//!
//! 遵循依赖倒置原则（DIP）：通过 `TrayShellBackend` 抽象 Win32 托盘系统调用，
//! 既在 Windows 运行期零损耗直连 `Shell_NotifyIconW` / `RegisterWindowMessageW("TaskbarCreated")`，
//! 又能用纯内存桩实现 100% 确定性测试 Explorer 重启自动重建、失败自愈与 Tooltip 更新。

use std::sync::{Arc, Mutex};
use std::time::Duration;

use serde::{Deserialize, Serialize};
use t3k_logging::{t3k_info, t3k_warn};

use crate::click_policy::{
    QuickFeatureDispatchPlan, TrayClickDispatcher, TrayClickOutcome, TrayLeftClickAction,
    TrayLeftClickFeature,
};
use crate::constants::{
    DEFAULT_NOTIFICATION_TIMEOUT_MS, DEFAULT_TRAY_ICON_THEME, TASKBAR_CREATED_MESSAGE_NAME,
    TRAY_ICON_UID, WM_TRAYICON,
};
use crate::placement::{ScreenPoint, ScreenRect};

/// 托盘模块持久化配置。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct TraySettings {
    pub left_click_action: TrayLeftClickAction,
    pub left_click_feature: TrayLeftClickFeature,
    pub icon_theme: String,
    pub tooltip_clear_delay_ms: u32,
}

impl Default for TraySettings {
    fn default() -> Self {
        Self {
            left_click_action: TrayLeftClickAction::DoubleClick,
            left_click_feature: TrayLeftClickFeature::Screenshot,
            icon_theme: DEFAULT_TRAY_ICON_THEME.to_string(),
            tooltip_clear_delay_ms: crate::constants::TRAY_TOOLTIP_CLEAR_DELAY_MS,
        }
    }
}

/// 气泡通知图标类型。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TrayNotificationIcon {
    None,
    #[default]
    Info,
    Warning,
    Error,
}

/// 托盘后端注册载荷（平台无关 DTO）。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TrayIconSpec {
    pub hwnd: usize,
    pub uid: u32,
    pub callback_message: u32,
    pub icon_handle: usize,
    pub tooltip: String,
}

/// 系统托盘 OS 后端抽象（依赖倒置接口，解耦业务逻辑与 `Shell_NotifyIconW`）。
pub trait TrayShellBackend: Send + Sync {
    /// 注册并获取 `TaskbarCreated` 系统广播消息 ID。
    fn register_taskbar_created_message(&self) -> u32;

    /// 添加托盘图标并切换至 `NOTIFYICON_VERSION_4`。
    fn add_icon(&self, spec: &TrayIconSpec) -> Result<(), u32>;

    /// 更新现有托盘图标句柄与提示文本。
    fn modify_icon(&self, spec: &TrayIconSpec) -> Result<(), u32>;

    /// 移除托盘图标（幂等）。
    fn delete_icon(&self, hwnd: usize, uid: u32) -> Result<(), u32>;

    /// 显示系统托盘气泡通知。
    fn show_balloon(
        &self,
        hwnd: usize,
        uid: u32,
        title: &str,
        message: &str,
        icon: TrayNotificationIcon,
        timeout_ms: u32,
    ) -> Result<(), u32>;

    /// 查询系统托盘图标在桌面坐标系下的物理包围矩形。
    fn query_icon_rect(&self, hwnd: usize, uid: u32) -> Option<ScreenRect>;
}

/// 生产环境 Win32 `Shell_NotifyIconW` 后端实现（基于 `windows 0.101.0`）。
#[cfg(windows)]
#[derive(Debug, Default, Clone, Copy)]
pub struct Win32TrayShellBackend;

#[cfg(windows)]
impl Win32TrayShellBackend {
    fn write_utf16_fixed<const N: usize>(dst: &mut [u16; N], text: &str) {
        dst.fill(0);
        if N == 0 {
            return;
        }
        for (slot, unit) in dst.iter_mut().take(N - 1).zip(text.encode_utf16()) {
            *slot = unit;
        }
    }

    fn resolve_icon_handle(raw_handle: usize) -> windows::Win32::UI::WindowsAndMessaging::HICON {
        use windows::Win32::UI::WindowsAndMessaging::{HICON, IDI_APPLICATION, LoadIconW};
        if raw_handle != 0 {
            return HICON(raw_handle as *mut core::ffi::c_void);
        }
        // SAFETY: 加载系统内置默认应用程序图标作为安全保底，无需释放。
        unsafe { LoadIconW(None, IDI_APPLICATION).unwrap_or_default() }
    }

    fn build_base_nid(spec: &TrayIconSpec) -> windows::Win32::UI::Shell::NOTIFYICONDATAW {
        use windows::Win32::Foundation::HWND;
        use windows::Win32::UI::Shell::{NIF_ICON, NIF_MESSAGE, NIF_TIP, NOTIFYICONDATAW};

        let mut nid = NOTIFYICONDATAW {
            cbSize: std::mem::size_of::<NOTIFYICONDATAW>() as u32,
            hWnd: HWND(spec.hwnd as *mut core::ffi::c_void),
            uID: spec.uid,
            uFlags: NIF_ICON | NIF_MESSAGE | NIF_TIP,
            uCallbackMessage: spec.callback_message,
            hIcon: Self::resolve_icon_handle(spec.icon_handle),
            ..Default::default()
        };
        Self::write_utf16_fixed(&mut nid.szTip, &spec.tooltip);
        nid
    }
}

#[cfg(windows)]
impl TrayShellBackend for Win32TrayShellBackend {
    fn register_taskbar_created_message(&self) -> u32 {
        use windows::Win32::UI::WindowsAndMessaging::RegisterWindowMessageW;
        use windows::core::PCWSTR;

        let wide: Vec<u16> = TASKBAR_CREATED_MESSAGE_NAME
            .encode_utf16()
            .chain(std::iter::once(0))
            .collect();
        // SAFETY: wide 为以 NUL 结尾的有效 UTF-16 字符串。
        unsafe { RegisterWindowMessageW(PCWSTR(wide.as_ptr())) }
    }

    fn add_icon(&self, spec: &TrayIconSpec) -> Result<(), u32> {
        use windows::Win32::Foundation::GetLastError;
        use windows::Win32::UI::Shell::{
            NIM_ADD, NIM_DELETE, NIM_MODIFY, NIM_SETVERSION, NOTIFYICON_VERSION_4,
            NOTIFYICONDATAW_0, Shell_NotifyIconW,
        };

        let mut nid = Self::build_base_nid(spec);
        // SAFETY: nid 经过完整零初始化并设置准确 cbSize。
        unsafe {
            let _ = Shell_NotifyIconW(NIM_DELETE, &nid);
            let mut added = Shell_NotifyIconW(NIM_ADD, &nid).as_bool();
            if !added {
                added = Shell_NotifyIconW(NIM_MODIFY, &nid).as_bool();
            }
            if !added {
                return Err(GetLastError().0);
            }
            nid.Anonymous = NOTIFYICONDATAW_0 {
                uVersion: NOTIFYICON_VERSION_4,
            };
            let _ = Shell_NotifyIconW(NIM_SETVERSION, &nid);
        }
        Ok(())
    }

    fn modify_icon(&self, spec: &TrayIconSpec) -> Result<(), u32> {
        use windows::Win32::Foundation::GetLastError;
        use windows::Win32::UI::Shell::{
            NIF_ICON, NIF_TIP, NIM_ADD, NIM_MODIFY, Shell_NotifyIconW,
        };

        let mut nid = Self::build_base_nid(spec);
        nid.uFlags = NIF_ICON | NIF_TIP;
        // SAFETY: nid 合法有效。
        unsafe {
            if Shell_NotifyIconW(NIM_MODIFY, &nid).as_bool() {
                return Ok(());
            }
            if Shell_NotifyIconW(NIM_ADD, &nid).as_bool() {
                return Ok(());
            }
            Err(GetLastError().0)
        }
    }

    fn delete_icon(&self, hwnd: usize, uid: u32) -> Result<(), u32> {
        use windows::Win32::Foundation::{GetLastError, HWND};
        use windows::Win32::UI::Shell::{NIM_DELETE, NOTIFYICONDATAW, Shell_NotifyIconW};

        let nid = NOTIFYICONDATAW {
            cbSize: std::mem::size_of::<NOTIFYICONDATAW>() as u32,
            hWnd: HWND(hwnd as *mut core::ffi::c_void),
            uID: uid,
            ..Default::default()
        };
        // SAFETY: 标准托盘移除调用。
        unsafe {
            if Shell_NotifyIconW(NIM_DELETE, &nid).as_bool() {
                Ok(())
            } else {
                Err(GetLastError().0)
            }
        }
    }

    fn show_balloon(
        &self,
        hwnd: usize,
        uid: u32,
        title: &str,
        message: &str,
        icon: TrayNotificationIcon,
        timeout_ms: u32,
    ) -> Result<(), u32> {
        use windows::Win32::Foundation::{GetLastError, HWND};
        use windows::Win32::UI::Shell::{
            NIF_INFO, NIIF_ERROR, NIIF_INFO, NIIF_NONE, NIIF_WARNING, NIM_MODIFY, NOTIFYICONDATAW,
            NOTIFYICONDATAW_0, Shell_NotifyIconW,
        };

        let info_flags = match icon {
            TrayNotificationIcon::None => NIIF_NONE,
            TrayNotificationIcon::Info => NIIF_INFO,
            TrayNotificationIcon::Warning => NIIF_WARNING,
            TrayNotificationIcon::Error => NIIF_ERROR,
        };
        let mut nid = NOTIFYICONDATAW {
            cbSize: std::mem::size_of::<NOTIFYICONDATAW>() as u32,
            hWnd: HWND(hwnd as *mut core::ffi::c_void),
            uID: uid,
            uFlags: NIF_INFO,
            dwInfoFlags: info_flags,
            Anonymous: NOTIFYICONDATAW_0 {
                uTimeout: if timeout_ms == 0 {
                    DEFAULT_NOTIFICATION_TIMEOUT_MS
                } else {
                    timeout_ms
                },
            },
            ..Default::default()
        };
        Self::write_utf16_fixed(&mut nid.szInfoTitle, title);
        Self::write_utf16_fixed(&mut nid.szInfo, message);

        // SAFETY: nid 合法有效。
        unsafe {
            if Shell_NotifyIconW(NIM_MODIFY, &nid).as_bool() {
                Ok(())
            } else {
                Err(GetLastError().0)
            }
        }
    }

    fn query_icon_rect(&self, hwnd: usize, uid: u32) -> Option<ScreenRect> {
        use windows::Win32::Foundation::HWND;
        use windows::Win32::UI::Shell::{NOTIFYICONIDENTIFIER, Shell_NotifyIconGetRect};

        let ident = NOTIFYICONIDENTIFIER {
            cbSize: std::mem::size_of::<NOTIFYICONIDENTIFIER>() as u32,
            hWnd: HWND(hwnd as *mut core::ffi::c_void),
            uID: uid,
            ..Default::default()
        };
        // SAFETY: 标准只读托盘矩形查询。
        unsafe {
            let rc = Shell_NotifyIconGetRect(&ident).ok()?;
            let rect = ScreenRect::new(rc.left, rc.top, rc.right, rc.bottom);
            rect.is_valid().then_some(rect)
        }
    }
}

/// 窗口过程处理输出事件（同时覆盖 `TaskbarCreated` 自动重建与 `WM_TRAYICON` 交互事件）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TrayWindowEvent {
    Ignored,
    TaskbarRecreated { success: bool, recreate_count: u64 },
    Click(TrayClickOutcome),
}

struct TrayControllerInner {
    hwnd: usize,
    icon_handle: usize,
    created: bool,
    taskbar_created_msg: u32,
    recreate_count: u64,
    gesture_paused: bool,
    update_available: bool,
    update_ready_to_install: bool,
    update_latest_version: String,
    custom_tooltip: Option<String>,
    settings: TraySettings,
    click_dispatcher: TrayClickDispatcher,
}

/// 线程安全系统托盘控制器（管理图标生命周期、`TaskbarCreated` 重建、状态 Tooltip 与 35ms 消散调度）。
pub struct TrayIconController {
    backend: Arc<dyn TrayShellBackend>,
    inner: Mutex<TrayControllerInner>,
}

impl TrayIconController {
    #[cfg(windows)]
    pub fn with_win32_backend() -> Self {
        Self::with_backend(Arc::new(Win32TrayShellBackend))
    }

    pub fn with_backend(backend: Arc<dyn TrayShellBackend>) -> Self {
        let taskbar_created_msg = backend.register_taskbar_created_message();
        Self {
            backend,
            inner: Mutex::new(TrayControllerInner {
                hwnd: 0,
                icon_handle: 0,
                created: false,
                taskbar_created_msg,
                recreate_count: 0,
                gesture_paused: false,
                update_available: false,
                update_ready_to_install: false,
                update_latest_version: String::new(),
                custom_tooltip: None,
                settings: TraySettings::default(),
                click_dispatcher: TrayClickDispatcher::new(),
            }),
        }
    }

    pub fn taskbar_created_message_id(&self) -> u32 {
        self.inner
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .taskbar_created_msg
    }

    pub fn is_created(&self) -> bool {
        self.inner
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .created
    }

    pub fn recreate_count(&self) -> u64 {
        self.inner
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .recreate_count
    }

    pub fn settings(&self) -> TraySettings {
        self.inner
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .settings
            .clone()
    }

    pub fn update_settings(&self, next: TraySettings) {
        let mut g = self.inner.lock().unwrap_or_else(|p| p.into_inner());
        g.settings = next;
    }

    fn resolve_tooltip_locked(g: &TrayControllerInner) -> String {
        if let Some(ref custom) = g.custom_tooltip {
            return custom.clone();
        }
        if g.update_available {
            if g.update_latest_version.is_empty() {
                if g.update_ready_to_install {
                    return "Tools3000 - 新版本已下载就绪，点击安装".to_string();
                }
                return "Tools3000 - 发现新版本可更新".to_string();
            }
            if g.update_ready_to_install {
                return format!("Tools3000 - 新版本 {} 已就绪，点击安装", g.update_latest_version);
            }
            return format!(
                "Tools3000 - 发现新版本 {}，右键查看更新",
                g.update_latest_version
            );
        }
        if g.gesture_paused {
            return "Tools3000 - 手势已暂停".to_string();
        }
        "Tools3000 - 桌面效率工具".to_string()
    }

    fn build_spec_locked(g: &TrayControllerInner) -> TrayIconSpec {
        TrayIconSpec {
            hwnd: g.hwnd,
            uid: TRAY_ICON_UID,
            callback_message: WM_TRAYICON,
            icon_handle: g.icon_handle,
            tooltip: Self::resolve_tooltip_locked(g),
        }
    }

    pub fn resolved_tooltip(&self) -> String {
        let g = self.inner.lock().unwrap_or_else(|p| p.into_inner());
        Self::resolve_tooltip_locked(&g)
    }

    /// 创建并挂载托盘图标。
    pub fn create(&self, hwnd: usize, icon_handle: usize) -> Result<(), u32> {
        let spec = {
            let mut g = self.inner.lock().unwrap_or_else(|p| p.into_inner());
            if hwnd != 0 {
                g.hwnd = hwnd;
            }
            if icon_handle != 0 {
                g.icon_handle = icon_handle;
            }
            g.created = false;
            Self::build_spec_locked(&g)
        };

        match self.backend.add_icon(&spec) {
            Ok(()) => {
                let mut g = self.inner.lock().unwrap_or_else(|p| p.into_inner());
                g.created = true;
                t3k_info!("[Tray] 系统托盘图标创建成功 (uid={})", spec.uid);
                Ok(())
            }
            Err(err) => {
                t3k_warn!("[Tray] 创建系统托盘图标失败，等待重试自愈, err={err}");
                Err(err)
            }
        }
    }

    /// 幂等确保托盘图标已挂载。
    pub fn ensure_created(&self, hwnd: usize) -> Result<(), u32> {
        let (already, cur_hwnd, cur_icon) = {
            let g = self.inner.lock().unwrap_or_else(|p| p.into_inner());
            (g.created, if hwnd != 0 { hwnd } else { g.hwnd }, g.icon_handle)
        };
        if already {
            return Ok(());
        }
        self.create(cur_hwnd, cur_icon)
    }

    /// 强制重建托盘图标（用于响应 Explorer 重启 `TaskbarCreated` 广播）。
    pub fn recreate(&self) -> Result<(), u32> {
        let (hwnd, icon) = {
            let mut g = self.inner.lock().unwrap_or_else(|p| p.into_inner());
            if g.hwnd == 0 {
                return Err(0);
            }
            g.created = false;
            (g.hwnd, g.icon_handle)
        };
        let res = self.create(hwnd, icon);
        if res.is_ok() {
            let mut g = self.inner.lock().unwrap_or_else(|p| p.into_inner());
            g.recreate_count = g.recreate_count.saturating_add(1);
            t3k_info!("[Tray] Explorer 重启后托盘图标重建成功 (count={})", g.recreate_count);
        }
        res
    }

    /// 销毁托盘图标并清理状态。
    pub fn destroy(&self) {
        let (hwnd, was_created) = {
            let mut g = self.inner.lock().unwrap_or_else(|p| p.into_inner());
            let was = g.created;
            g.created = false;
            (g.hwnd, was)
        };
        if was_created || hwnd != 0 {
            let _ = self.backend.delete_icon(hwnd, TRAY_ICON_UID);
            t3k_info!("[Tray] 系统托盘图标已销毁");
        }
    }

    /// OS 关机快车道极速移除托盘图标（零等待）。
    pub fn fast_destroy_for_os_shutdown(&self) {
        let hwnd = {
            let mut g = self.inner.lock().unwrap_or_else(|p| p.into_inner());
            g.created = false;
            g.hwnd
        };
        if hwnd != 0 {
            let _ = self.backend.delete_icon(hwnd, TRAY_ICON_UID);
        }
    }

    pub fn set_gesture_paused(&self, paused: bool) {
        let (created, spec) = {
            let mut g = self.inner.lock().unwrap_or_else(|p| p.into_inner());
            g.gesture_paused = paused;
            (g.created, Self::build_spec_locked(&g))
        };
        if created {
            let _ = self.backend.modify_icon(&spec);
        }
    }

    pub fn is_gesture_paused(&self) -> bool {
        self.inner
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .gesture_paused
    }

    pub fn set_update_badge(
        &self,
        badge_visible: bool,
        ready_to_install: bool,
        latest_version: impl Into<String>,
    ) {
        let (created, spec) = {
            let mut g = self.inner.lock().unwrap_or_else(|p| p.into_inner());
            g.update_available = badge_visible;
            g.update_ready_to_install = badge_visible && ready_to_install;
            g.update_latest_version = latest_version.into();
            (g.created, Self::build_spec_locked(&g))
        };
        if created {
            let _ = self.backend.modify_icon(&spec);
        }
    }

    pub fn set_custom_tooltip(&self, tooltip: Option<String>) {
        let (created, spec) = {
            let mut g = self.inner.lock().unwrap_or_else(|p| p.into_inner());
            g.custom_tooltip = tooltip;
            (g.created, Self::build_spec_locked(&g))
        };
        if created {
            let _ = self.backend.modify_icon(&spec);
        }
    }

    pub fn show_notification(
        &self,
        title: &str,
        message: &str,
        icon: TrayNotificationIcon,
        timeout_ms: u32,
    ) -> Result<(), u32> {
        let (created, hwnd) = {
            let g = self.inner.lock().unwrap_or_else(|p| p.into_inner());
            (g.created, g.hwnd)
        };
        if !created {
            return Err(0);
        }
        self.backend
            .show_balloon(hwnd, TRAY_ICON_UID, title, message, icon, timeout_ms)
    }

    pub fn query_icon_rect(&self) -> Option<ScreenRect> {
        let (created, hwnd) = {
            let g = self.inner.lock().unwrap_or_else(|p| p.into_inner());
            (g.created, g.hwnd)
        };
        if !created {
            return None;
        }
        self.backend.query_icon_rect(hwnd, TRAY_ICON_UID)
    }

    /// 统一处理顶层宿主窗口接收到的系统托盘与 `TaskbarCreated` 消息。
    pub fn handle_window_message(
        &self,
        msg: u32,
        wparam: usize,
        lparam: isize,
        now_ms: u64,
        system_double_click_ms: u32,
    ) -> TrayWindowEvent {
        let taskbar_msg = self.taskbar_created_message_id();
        if taskbar_msg != 0 && msg == taskbar_msg {
            if !self.is_created() {
                return TrayWindowEvent::Ignored;
            }
            let ok = self.recreate().is_ok();
            let count = self.recreate_count();
            return TrayWindowEvent::TaskbarRecreated {
                success: ok,
                recreate_count: count,
            };
        }

        if msg != WM_TRAYICON {
            return TrayWindowEvent::Ignored;
        }

        let sub_msg = (lparam as u32) & 0xFFFF;
        let x = (wparam & 0xFFFF) as i16 as i32;
        let y = ((wparam >> 16) & 0xFFFF) as i16 as i32;
        let coords = if x != 0 || y != 0 {
            Some(ScreenPoint::new(x, y))
        } else {
            None
        };

        let mut g = self.inner.lock().unwrap_or_else(|p| p.into_inner());
        let action = g.settings.left_click_action;
        let feature = g.settings.left_click_feature;
        let outcome = g.click_dispatcher.handle_tray_callback(
            sub_msg,
            coords,
            now_ms,
            action,
            feature,
            system_double_click_ms,
        );
        TrayWindowEvent::Click(outcome)
    }

    /// 计算左键快捷功能的派发计划（截图/录屏/OCR 强制携带 `35ms` Tooltip 消散延时）。
    pub fn plan_quick_feature_dispatch(&self, feature: TrayLeftClickFeature) -> QuickFeatureDispatchPlan {
        let mut plan = QuickFeatureDispatchPlan::for_feature(feature);
        if plan.dismiss_tooltip_before_capture {
            let configured_delay = self
                .inner
                .lock()
                .unwrap_or_else(|p| p.into_inner())
                .settings
                .tooltip_clear_delay_ms;
            if configured_delay > 0 {
                plan.delay_ms = configured_delay;
            }
        }
        plan
    }

    /// 按 35ms Tooltip 消散策略异步（或立即）触发托盘左键快捷功能回调。
    pub fn dispatch_quick_feature_async<F>(
        &self,
        feature: TrayLeftClickFeature,
        callback: F,
    ) -> QuickFeatureDispatchPlan
    where
        F: FnOnce(TrayLeftClickFeature) + Send + 'static,
    {
        let plan = self.plan_quick_feature_dispatch(feature);
        if plan.dismiss_tooltip_before_capture && plan.delay_ms > 0 {
            let delay = Duration::from_millis(u64::from(plan.delay_ms));
            std::thread::spawn(move || {
                std::thread::sleep(delay);
                callback(feature);
            });
        } else {
            callback(feature);
        }
        plan
    }
}

//! 主宿主隐藏消息窗与 Win32 消息泵 (`message_loop.rs`)。
//!
//! 核心职责：
//! 1. 遵循 `KeyboardPipeline` 键盘管线防抢焦铁律，拦截 `WM_SYSCOMMAND(SC_KEYMENU)`、
//!    `SC_CONTEXTHELP` 与 `WM_HELP`；
//! 2. `WM_POWERBROADCAST` 严格走 `t3k-system::power_policy`（1Hz 电池电量广播 0 误清修饰键）；
//! 3. `WM_WTSSESSION_CHANGE` 仅退场断开类刷清键鼠粘滞态；
//! 4. `WM_QUERYENDSESSION` / `WM_ENDSESSION` 接入 `0x280` 两阶段关机协议与 `<300ms` 快车道；
//! 5. `WM_TIMER(0x455C)` 驱动 `t3k-hooks::HotkeyManager` 3 轮有界退避自愈；
//! 6. `WM_SETTINGCHANGE` / `WM_DISPLAYCHANGE` / `WM_DPICHANGED` 热刷新 `RuntimeCapabilitiesHub`
//!    与触发 `ConfigDomainSyncBridge` 脏域同步；
//! 7. 命名空间隔离隐藏消息窗安全接收同会话第二实例转发的激活与退出指令。

use std::collections::{HashMap, VecDeque};
use std::ptr::null_mut;
use std::sync::atomic::{AtomicBool, AtomicIsize, Ordering};
use std::sync::{Arc, Condvar, Mutex, OnceLock, RwLock};
use std::time::{Duration, Instant};

use t3k_config::ConfigDomainSyncBridge;
use t3k_hooks::HotkeyManager;
use t3k_hooks::hotkey_manager::{HotkeyDispatchTask, HotkeyThreadDispatcher};
use t3k_isolation::RuntimeNamespace;
use t3k_logging::{t3k_debug, t3k_info, t3k_warn};
use t3k_system::{
    FastShutdownCallbacks, InputIsolationOutcome, PBT_POWER_SETTING_CHANGE,
    RuntimeCapabilitiesHub, console_display_state_clears_suspend,
    console_display_state_dismisses_transient_ui, handle_power_changed_isolation,
    handle_session_changed_isolation, power_suspended_transition, session_locked_transition,
};
use windows::Win32::Foundation::{HANDLE, HINSTANCE, HWND, LPARAM, LRESULT, WPARAM};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::Power::{
    HPOWERNOTIFY, POWERBROADCAST_SETTING, RegisterPowerSettingNotification,
    RegisterSuspendResumeNotification, UnregisterPowerSettingNotification,
    UnregisterSuspendResumeNotification,
};
use windows::Win32::System::RemoteDesktop::{
    NOTIFY_FOR_THIS_SESSION, WTSRegisterSessionNotification, WTSUnRegisterSessionNotification,
};
use windows::Win32::System::SystemServices::GUID_CONSOLE_DISPLAY_STATE;
use windows::Win32::System::Threading::GetCurrentThreadId;
use windows::Win32::UI::WindowsAndMessaging::{
    ChangeWindowMessageFilterEx, CreateWindowExW, DEVICE_NOTIFY_WINDOW_HANDLE, DefWindowProcW,
    DestroyWindow, DispatchMessageW, GWLP_USERDATA, GetMessageW, GetWindowLongPtrW, KillTimer, MSG,
    MSGFLT_ALLOW, PostMessageW, PostQuitMessage, REGISTER_NOTIFICATION_FLAGS, RegisterClassExW,
    RegisterWindowMessageW, SetTimer, SetWindowLongPtrW, TranslateMessage, UnregisterClassW,
    WINDOW_EX_STYLE, WINDOW_STYLE, WM_CLOSE, WM_COMMAND, WM_DESTROY, WM_DISPLAYCHANGE,
    WM_DPICHANGED, WM_ENDSESSION, WM_HELP, WM_HOTKEY, WM_POWERBROADCAST, WM_QUERYENDSESSION,
    WM_SETTINGCHANGE, WM_SYSCOMMAND, WM_TIMER, WM_WTSSESSION_CHANGE, WNDCLASSEXW, WS_OVERLAPPED,
};
use windows::core::PCWSTR;

use crate::cli::StartupLaunchIntent;
use crate::constants::{
    SC_CONTEXTHELP_CODE, SC_KEYMENU_CODE, SYSCOMMAND_MASK, TIMER_ID_HOTKEY_RECONCILE,
    WM_TOOLS3000_ACTIVATE, WM_TOOLS3000_HOTKEY_DISPATCH, WM_TOOLS3000_QUIT,
    WM_TOOLS3000_SYNC_CAPTURE_MODAL,
};
use crate::shutdown::HostShutdownController;
use crate::single_instance::encode_wide_nul;

/// 键盘管线防抢焦纯过滤器（与原 C++ `KeyboardPipeline::filterWindowMessage` 100% 对齐）。
pub struct KeyboardPipeline;

impl KeyboardPipeline {
    /// 拦截顶层宿主窗的 `SC_KEYMENU`、`SC_CONTEXTHELP` 与 `WM_HELP`，防止 Alt/F1 误触系统菜单抢焦。
    #[inline]
    pub const fn filter_window_message(msg: u32, wparam: usize) -> Option<isize> {
        if msg == WM_HELP {
            return Some(1);
        }
        if msg == WM_SYSCOMMAND {
            let cmd = wparam & SYSCOMMAND_MASK;
            if cmd == SC_KEYMENU_CODE || cmd == SC_CONTEXTHELP_CODE {
                return Some(0);
            }
        }
        None
    }
}

/// 纯逻辑消息处理回执（用于离线确定性单元测试与消息泵协同决策）。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum HostMessageDispatchResult {
    /// 交由 `DefWindowProcW` 默认处理。
    PassThrough,
    /// 已拦截处理并返回指定 `LRESULT`。
    Handled {
        lresult: isize,
        rearm_reconcile_timer_ms: Option<u32>,
        power_isolation: Option<InputIsolationOutcome>,
        capabilities_refreshed: bool,
        activate_intent: Option<StartupLaunchIntent>,
        should_quit_loop: bool,
    },
}

/// 隐藏消息窗运行时上下文（由 `composition.rs` 注入全部协作组件，避免全局可变单例耦合）。
pub struct HostMessageContext {
    pub shutdown: Arc<HostShutdownController>,
    pub capabilities: Arc<RuntimeCapabilitiesHub>,
    pub domain_sync: Arc<ConfigDomainSyncBridge>,
    pub hotkeys: Arc<HotkeyManager>,
    pub on_emergency_input_flush: Option<Arc<dyn Fn() + Send + Sync>>,
    pub on_soft_input_flush: Option<Arc<dyn Fn() + Send + Sync>>,
    pub on_cancel_transient_ui: Option<Arc<dyn Fn() + Send + Sync>>,
    /// 电源休眠/唤醒状态位跃迁回调（`true` = 进入休眠/睡眠，`false` = 唤醒/亮屏恢复）。
    pub on_power_suspended_changed: Option<Arc<dyn Fn(bool) + Send + Sync>>,
    /// 会话锁屏/断开与解锁/登录状态位跃迁回调（`true` = 锁屏/断开，`false` = 解锁/重连回归）。
    pub on_session_locked_changed: Option<Arc<dyn Fn(bool) + Send + Sync>>,
    /// 查询当前是否存在活跃手势/触发态残留（供 `PBT_APMRESUME*` 决定是否须应急刷清，避免硬编码 `true` 误刷）。
    pub has_active_input_state: Option<Arc<dyn Fn() -> bool + Send + Sync>>,
    pub on_activate_intent: Option<Arc<dyn Fn(StartupLaunchIntent) + Send + Sync>>,
    pub on_fast_shutdown_detach: Option<Arc<dyn Fn() + Send + Sync>>,
    pub on_fast_shutdown_flush: Option<Arc<dyn Fn() + Send + Sync>>,
    /// 单测注入拦截真实进程终结的钩子；生产为 `None`。
    pub fast_shutdown_terminate_override: Option<Arc<dyn Fn(u32) + Send + Sync>>,
}

impl HostMessageContext {
    /// 核心无状态消息分发器（100% 支持离线单元测试，同时被真实 `WndProc` 直接调用）。
    pub fn handle_message(&self, msg: u32, wparam: usize, lparam: isize) -> HostMessageDispatchResult {
        // 1. 键盘管线防抢焦最高优先过滤
        if let Some(res) = KeyboardPipeline::filter_window_message(msg, wparam) {
            return HostMessageDispatchResult::Handled {
                lresult: res,
                rearm_reconcile_timer_ms: None,
                power_isolation: None,
                capabilities_refreshed: false,
                activate_intent: None,
                should_quit_loop: false,
            };
        }

        match msg {
            WM_POWERBROADCAST => {
                let power_event = wparam as u32;
                // Win11 Modern Standby (S0ix) 息屏/亮屏通知：息屏仅撤瞬态浮层绝不锁死钩子，亮屏防御性清 POWER_SUSPENDED
                if power_event == PBT_POWER_SETTING_CHANGE && lparam != 0 {
                    let setting = unsafe { &*(lparam as *const POWERBROADCAST_SETTING) };
                    if setting.PowerSetting == GUID_CONSOLE_DISPLAY_STATE
                        && setting.DataLength >= 1
                    {
                        let display_state = u32::from(setting.Data[0]);
                        let _ = self.capabilities.refresh();
                        if console_display_state_dismisses_transient_ui(display_state) {
                            t3k_info!("检测到显示器息屏 (GUID_CONSOLE_DISPLAY_STATE=0)，清理瞬态浮层");
                            if let Some(ref f) = self.on_cancel_transient_ui {
                                f();
                            }
                            if let Some(ref f) = self.on_soft_input_flush {
                                f();
                            }
                        } else if console_display_state_clears_suspend(display_state) {
                            t3k_info!("检测到显示器亮屏 (GUID_CONSOLE_DISPLAY_STATE=1)，防御性恢复输入态");
                            if let Some(ref f) = self.on_power_suspended_changed {
                                f(false);
                            }
                        }
                        return HostMessageDispatchResult::Handled {
                            lresult: 1,
                            rearm_reconcile_timer_ms: None,
                            power_isolation: None,
                            capabilities_refreshed: true,
                            activate_intent: None,
                            should_quit_loop: false,
                        };
                    }
                    return HostMessageDispatchResult::Handled {
                        lresult: 1,
                        rearm_reconcile_timer_ms: None,
                        power_isolation: None,
                        capabilities_refreshed: false,
                        activate_intent: None,
                        should_quit_loop: false,
                    };
                }

                let mut caps_refreshed = false;
                if let Some(suspended) = power_suspended_transition(power_event) {
                    let _ = self.capabilities.refresh();
                    caps_refreshed = true;
                    if let Some(ref f) = self.on_power_suspended_changed {
                        f(suspended);
                    }
                }

                let outcome = handle_power_changed_isolation(
                    power_event,
                    || {
                        let had_active = self
                            .has_active_input_state
                            .as_ref()
                            .is_some_and(|probe| probe());
                        if let Some(ref f) = self.on_cancel_transient_ui {
                            f();
                        }
                        if let Some(ref f) = self.on_soft_input_flush {
                            f();
                        }
                        had_active
                    },
                    || {
                        if let Some(ref f) = self.on_emergency_input_flush {
                            f();
                        }
                    },
                );
                HostMessageDispatchResult::Handled {
                    lresult: 1,
                    rearm_reconcile_timer_ms: None,
                    power_isolation: Some(outcome),
                    capabilities_refreshed: caps_refreshed,
                    activate_intent: None,
                    should_quit_loop: false,
                }
            }
            WM_WTSSESSION_CHANGE => {
                let session_event = wparam as u32;
                let _ = self.capabilities.refresh();
                if let Some(locked) = session_locked_transition(session_event) {
                    if let Some(ref f) = self.on_session_locked_changed {
                        f(locked);
                    }
                    // 解锁/登录/重连回到活跃桌面时，同步防御性清除 POWER_SUSPENDED，杜绝 S0ix/锁屏交叉场景永久静默
                    if !locked
                        && let Some(ref f) = self.on_power_suspended_changed
                    {
                        f(false);
                    }
                }
                let outcome = handle_session_changed_isolation(
                    session_event,
                    || {
                        if let Some(ref f) = self.on_cancel_transient_ui {
                            f();
                        }
                        if let Some(ref f) = self.on_soft_input_flush {
                            f();
                        }
                        true
                    },
                    || {
                        if let Some(ref f) = self.on_emergency_input_flush {
                            f();
                        }
                    },
                );
                HostMessageDispatchResult::Handled {
                    lresult: 0,
                    rearm_reconcile_timer_ms: None,
                    power_isolation: Some(outcome),
                    capabilities_refreshed: true,
                    activate_intent: None,
                    should_quit_loop: false,
                }
            }
            WM_QUERYENDSESSION => {
                let allow = self.shutdown.on_query_end_session();
                HostMessageDispatchResult::Handled {
                    lresult: isize::from(allow),
                    rearm_reconcile_timer_ms: None,
                    power_isolation: None,
                    capabilities_refreshed: false,
                    activate_intent: None,
                    should_quit_loop: false,
                }
            }
            WM_ENDSESSION => {
                let ending = wparam != 0;
                let flags = lparam as u32;
                let detach_cb = self.on_fast_shutdown_detach.clone();
                let flush_cb = self.on_fast_shutdown_flush.clone();
                let cbs = FastShutdownCallbacks {
                    detach_hooks_and_shell: detach_cb.map(|f| {
                        Box::new(move || f()) as Box<dyn FnOnce() + Send>
                    }),
                    flush_local_state: flush_cb.map(|f| {
                        Box::new(move || f()) as Box<dyn FnOnce() + Send>
                    }),
                    finalize_clean_marker_and_logs: None,
                    terminate_fn: self.fast_shutdown_terminate_override.clone(),
                };
                let _ = self.shutdown.on_end_session(ending, flags, cbs);
                HostMessageDispatchResult::Handled {
                    lresult: 0,
                    rearm_reconcile_timer_ms: None,
                    power_isolation: None,
                    capabilities_refreshed: false,
                    activate_intent: None,
                    should_quit_loop: ending,
                }
            }
            WM_TIMER if wparam == TIMER_ID_HOTKEY_RECONCILE => {
                let summary = self.hotkeys.on_reconcile_timer();
                t3k_debug!(
                    "热键退避自愈定时器触发: attempted={}, recovered={}, failed={}, next_delay={}ms",
                    summary.attempted,
                    summary.recovered,
                    summary.failed,
                    summary.next_retry_delay_ms
                );
                let next_ms = if summary.retry_scheduled && summary.next_retry_delay_ms > 0 {
                    Some(summary.next_retry_delay_ms)
                } else {
                    None
                };
                HostMessageDispatchResult::Handled {
                    lresult: 0,
                    rearm_reconcile_timer_ms: next_ms,
                    power_isolation: None,
                    capabilities_refreshed: false,
                    activate_intent: None,
                    should_quit_loop: false,
                }
            }
            WM_HOTKEY => {
                invoke_wm_hotkey_health_probe(&self.hotkeys);
                let _ = self.hotkeys.handle_wm_hotkey(wparam as i32);
                HostMessageDispatchResult::Handled {
                    lresult: 0,
                    rearm_reconcile_timer_ms: None,
                    power_isolation: None,
                    capabilities_refreshed: false,
                    activate_intent: None,
                    should_quit_loop: false,
                }
            }
            WM_SETTINGCHANGE | WM_DISPLAYCHANGE | WM_DPICHANGED | WM_THEMECHANGED_MSG => {
                let _ = self.capabilities.refresh();
                self.domain_sync.flush_pending();
                HostMessageDispatchResult::Handled {
                    lresult: 0,
                    rearm_reconcile_timer_ms: None,
                    power_isolation: None,
                    capabilities_refreshed: true,
                    activate_intent: None,
                    should_quit_loop: false,
                }
            }
            WM_TIMECHANGE_MSG => {
                let _ = self.capabilities.refresh();
                HostMessageDispatchResult::Handled {
                    lresult: 0,
                    rearm_reconcile_timer_ms: None,
                    power_isolation: None,
                    capabilities_refreshed: true,
                    activate_intent: None,
                    should_quit_loop: false,
                }
            }
            WM_TOOLS3000_ACTIVATE => {
                let intent = StartupLaunchIntent::from_activate_wparam(wparam)
                    .unwrap_or(StartupLaunchIntent::Settings);
                if let Some(ref cb) = self.on_activate_intent {
                    cb(intent);
                }
                HostMessageDispatchResult::Handled {
                    lresult: 1,
                    rearm_reconcile_timer_ms: None,
                    power_isolation: None,
                    capabilities_refreshed: false,
                    activate_intent: Some(intent),
                    should_quit_loop: false,
                }
            }
            WM_TOOLS3000_QUIT | WM_CLOSE => {
                self.shutdown.request_manual_quit();
                HostMessageDispatchResult::Handled {
                    lresult: 1,
                    rearm_reconcile_timer_ms: None,
                    power_isolation: None,
                    capabilities_refreshed: false,
                    activate_intent: None,
                    should_quit_loop: true,
                }
            }
            WM_COMMAND if (wparam & 0xFFFF) == 1099 => {
                self.shutdown.request_manual_quit();
                HostMessageDispatchResult::Handled {
                    lresult: 0,
                    rearm_reconcile_timer_ms: None,
                    power_isolation: None,
                    capabilities_refreshed: false,
                    activate_intent: None,
                    should_quit_loop: true,
                }
            }
            _ => HostMessageDispatchResult::PassThrough,
        }
    }
}

/// 剪贴板格式监听器 Win32 消息号 (`WM_CLIPBOARDUPDATE`)。
pub const WM_CLIPBOARDUPDATE_MSG: u32 = 0x031D;
/// 系统主题变更 Win32 消息号 (`WM_THEMECHANGED`)。
pub const WM_THEMECHANGED_MSG: u32 = 0x031A;
/// 系统时间/时区变更 Win32 消息号 (`WM_TIMECHANGE`)。
pub const WM_TIMECHANGE_MSG: u32 = 0x001E;
/// Raw Input 后台设备输入消息号 (`WM_INPUT`)。
pub const WM_INPUT_MSG: u32 = 0x00FF;

/// 前景敏感密码区与共享协调块周期校验定时器 ID。
pub const TIMER_ID_FOREGROUND_GUARD: usize = 0x455D;
/// 剪贴板 85ms 后缘去抖补采一次性定时器 ID。
pub const TIMER_ID_CLIPBOARD_DEBOUNCE: usize = 0x455E;
/// 启动后 5500ms 首次静默冷态工作集紧缩一次性定时器 ID。
pub const TIMER_ID_QUIET_IDLE_TRIM: usize = 0x4560;
/// 30 分钟常规周期 / 休眠唤醒与解锁后 20s 更新补检定时器 ID。
pub const TIMER_ID_PERIODIC_UPDATE_CHECK: usize = 0x4561;
/// 常规更新检查周期（30 分钟）与唤醒解锁后补检延迟（20 秒）。
pub const PERIODIC_UPDATE_CHECK_MS: u32 = 30 * 60 * 1000;
pub const RESUME_UPDATE_CHECK_DELAY_MS: u32 = 20_000;
/// 启动后首次静默内存紧缩延迟（5500ms）。
pub const INITIAL_QUIET_IDLE_TRIM_DELAY_MS: u32 = 5_500;
/// 开机自启两段式错峰：首次后台更新探测延迟（20 秒，零抢占登录期磁盘与网络 I/O）。
pub const AUTOSTART_STARTUP_UPDATE_DELAY_MS: u32 = 20_000;
/// 开机自启两段式错峰：持久化贴图恢复错峰延迟（2 秒，避开登录期 DWM/多屏 DPI 竞态）。
pub const AUTOSTART_PIN_RESTORE_DELAY_MS: u32 = 2_000;
/// 开机自启两段式错峰：首次静默工作集紧缩延迟（25 秒，待错峰后台任务完成后统一收紧）。
pub const AUTOSTART_QUIET_IDLE_TRIM_DELAY_MS: u32 = 25_000;

/// 托盘消息扩展回调类型别名（消除 clippy::type_complexity）。
pub type TrayMessageCallback = Arc<dyn Fn(u32, usize, isize) -> bool + Send + Sync>;

/// 可选运行时扩展回调集合（挂载至 `HostMessageWindow`，保持 `HostMessageContext` 既有字面量构造 100% 兼容）。
#[derive(Default, Clone)]
pub struct HostMessageExtensions {
    pub on_clipboard_update: Option<Arc<dyn Fn() + Send + Sync>>,
    pub on_tray_message: Option<TrayMessageCallback>,
    pub on_capabilities_or_theme_changed: Option<Arc<dyn Fn() + Send + Sync>>,
    pub on_custom_timer: Option<Arc<dyn Fn(usize) + Send + Sync>>,
    pub on_fast_shutdown_extras: Option<Arc<dyn Fn(bool) + Send + Sync>>,
    pub on_wm_hotkey: Option<Arc<dyn Fn(i32) -> bool + Send + Sync>>,
    pub on_reconcile_timer: Option<Arc<dyn Fn() -> Option<u32> + Send + Sync>>,
    pub on_sync_capture_modal: Option<Arc<dyn Fn(bool) -> Option<u32> + Send + Sync>>,
    pub on_wm_input: Option<Arc<dyn Fn(isize) + Send + Sync>>,
    pub on_time_change: Option<Arc<dyn Fn() + Send + Sync>>,
}

const DEFAULT_HOTKEY_DISPATCH_TIMEOUT: Duration = Duration::from_millis(1_500);

#[derive(Clone, Copy, PartialEq, Eq)]
enum DispatchItemState {
    Pending,
    Completed,
    Cancelled,
}

struct PendingDispatchItem {
    task: Mutex<Option<HotkeyDispatchTask>>,
    state: Mutex<DispatchItemState>,
    cv: Condvar,
}

struct PendingDispatchGuard<'a> {
    item: &'a PendingDispatchItem,
    final_state: DispatchItemState,
}

impl Drop for PendingDispatchGuard<'_> {
    fn drop(&mut self) {
        let mut st = self.item.state.lock().unwrap_or_else(|p| p.into_inner());
        if *st == DispatchItemState::Pending {
            *st = self.final_state;
        }
        self.item.cv.notify_all();
    }
}

/// 隐藏宿主消息窗主线程同步任务派发器（同线程直通；跨线程 `PostMessageW` + 有限超时；关闭 `notify_all` 防挂死）。
pub struct MainThreadDispatcher {
    hwnd: AtomicIsize,
    owner_tid: u32,
    shutting_down: AtomicBool,
    timeout: Duration,
    queue: Mutex<VecDeque<Arc<PendingDispatchItem>>>,
}

impl MainThreadDispatcher {
    fn new(hwnd: HWND, owner_tid: u32, timeout: Duration) -> Self {
        Self {
            hwnd: AtomicIsize::new(hwnd.0 as isize),
            owner_tid,
            shutting_down: AtomicBool::new(false),
            timeout,
            queue: Mutex::new(VecDeque::new()),
        }
    }

    pub fn owner_tid(&self) -> u32 {
        self.owner_tid
    }

    pub fn is_shutting_down(&self) -> bool {
        self.shutting_down.load(Ordering::Acquire)
    }

    pub fn dispatch(&self, task: HotkeyDispatchTask) -> bool {
        if self.shutting_down.load(Ordering::Acquire) {
            return false;
        }
        let cur_tid = unsafe { GetCurrentThreadId() };
        if self.owner_tid != 0 && cur_tid == self.owner_tid {
            task();
            return true;
        }

        let item = Arc::new(PendingDispatchItem {
            task: Mutex::new(Some(task)),
            state: Mutex::new(DispatchItemState::Pending),
            cv: Condvar::new(),
        });
        let raw_hwnd = {
            let mut q = self.queue.lock().unwrap_or_else(|p| p.into_inner());
            if self.shutting_down.load(Ordering::Acquire) {
                return false;
            }
            let h = self.hwnd.load(Ordering::Acquire);
            if h == 0 {
                return false;
            }
            q.push_back(Arc::clone(&item));
            h
        };

        let posted = unsafe {
            PostMessageW(
                Some(HWND(raw_hwnd as *mut _)),
                WM_TOOLS3000_HOTKEY_DISPATCH,
                WPARAM(0),
                LPARAM(0),
            )
            .is_ok()
        };
        if !posted {
            let mut q = self.queue.lock().unwrap_or_else(|p| p.into_inner());
            q.retain(|entry| !Arc::ptr_eq(entry, &item));
            let _ = item.task.lock().unwrap_or_else(|p| p.into_inner()).take();
            let mut st = item.state.lock().unwrap_or_else(|p| p.into_inner());
            *st = DispatchItemState::Cancelled;
            item.cv.notify_all();
            return false;
        }

        let deadline = Instant::now() + self.timeout;
        let mut st = item.state.lock().unwrap_or_else(|p| p.into_inner());
        while *st == DispatchItemState::Pending {
            if self.shutting_down.load(Ordering::Acquire) {
                *st = DispatchItemState::Cancelled;
                let _ = item.task.lock().unwrap_or_else(|p| p.into_inner()).take();
                return false;
            }
            let now = Instant::now();
            if now >= deadline {
                *st = DispatchItemState::Cancelled;
                let _ = item.task.lock().unwrap_or_else(|p| p.into_inner()).take();
                return false;
            }
            let (guard, wait_res) = item
                .cv
                .wait_timeout(st, deadline.saturating_duration_since(now))
                .unwrap_or_else(|p| p.into_inner());
            st = guard;
            if wait_res.timed_out() && *st == DispatchItemState::Pending {
                *st = DispatchItemState::Cancelled;
                let _ = item.task.lock().unwrap_or_else(|p| p.into_inner()).take();
                return false;
            }
        }
        *st == DispatchItemState::Completed
    }

    pub fn drain_pending_tasks(&self) {
        loop {
            let next = {
                let mut q = self.queue.lock().unwrap_or_else(|p| p.into_inner());
                q.pop_front()
            };
            let Some(item) = next else {
                break;
            };
            if self.shutting_down.load(Ordering::Acquire) {
                let _ = item.task.lock().unwrap_or_else(|p| p.into_inner()).take();
                let mut st = item.state.lock().unwrap_or_else(|p| p.into_inner());
                if *st == DispatchItemState::Pending {
                    *st = DispatchItemState::Cancelled;
                }
                item.cv.notify_all();
                continue;
            }
            let task_opt = item.task.lock().unwrap_or_else(|p| p.into_inner()).take();
            if let Some(task) = task_opt {
                let mut guard = PendingDispatchGuard {
                    item: &item,
                    final_state: DispatchItemState::Cancelled,
                };
                task();
                guard.final_state = DispatchItemState::Completed;
            } else {
                let mut st = item.state.lock().unwrap_or_else(|p| p.into_inner());
                if *st == DispatchItemState::Pending {
                    *st = DispatchItemState::Cancelled;
                }
                item.cv.notify_all();
            }
        }
    }

    pub fn shutdown(&self) {
        self.shutting_down.store(true, Ordering::Release);
        self.hwnd.store(0, Ordering::Release);
        let drained: Vec<Arc<PendingDispatchItem>> = {
            let mut q = self.queue.lock().unwrap_or_else(|p| p.into_inner());
            q.drain(..).collect()
        };
        for item in drained {
            let _ = item.task.lock().unwrap_or_else(|p| p.into_inner()).take();
            let mut st = item.state.lock().unwrap_or_else(|p| p.into_inner());
            if *st == DispatchItemState::Pending {
                *st = DispatchItemState::Cancelled;
            }
            item.cv.notify_all();
        }
    }
}

static HOST_DISPATCHERS: OnceLock<Mutex<HashMap<isize, Arc<MainThreadDispatcher>>>> =
    OnceLock::new();

fn host_dispatchers_map() -> &'static Mutex<HashMap<isize, Arc<MainThreadDispatcher>>> {
    HOST_DISPATCHERS.get_or_init(|| Mutex::new(HashMap::new()))
}

fn register_host_dispatcher(hwnd: HWND, dispatcher: Arc<MainThreadDispatcher>) {
    if !hwnd.0.is_null()
        && let Ok(mut g) = host_dispatchers_map().lock()
    {
        g.insert(hwnd.0 as isize, dispatcher);
    }
}

fn unregister_host_dispatcher(hwnd: HWND) {
    if !hwnd.0.is_null()
        && let Ok(mut g) = host_dispatchers_map().lock()
        && let Some(d) = g.remove(&(hwnd.0 as isize))
    {
        d.shutdown();
    }
}

/// 获取指定 `HostMessageWindow` 句柄绑定的主线程同步派发器（供 `Win32HotkeyBackend::with_thread_dispatcher` 使用）。
pub fn hotkey_dispatcher_for_hwnd(hwnd: HWND) -> Option<HotkeyThreadDispatcher> {
    if hwnd.0.is_null() {
        return None;
    }
    let disp = host_dispatchers_map()
        .lock()
        .ok()
        .and_then(|g| g.get(&(hwnd.0 as isize)).cloned())?;
    Some(Arc::new(move |task| disp.dispatch(task)))
}

struct HostWindowInner {
    context: Arc<HostMessageContext>,
    extensions: RwLock<HostMessageExtensions>,
    dispatcher: Arc<MainThreadDispatcher>,
}

/// 为 High-IL 隐藏宿主消息窗配置 UIPI 消息白名单，确保 Medium-IL Explorer 与二次启动实例
/// 发送的托盘消息、任务栏重建广播、激活/退出转发不被 Windows UIPI 内核静默拦截。
pub fn install_host_uipi_message_filters(hwnd: HWND) -> usize {
    if hwnd.0.is_null() {
        return 0;
    }
    let taskbar_msg = *TASKBAR_CREATED_MSG.get_or_init(|| {
        let name = encode_wide_nul(t3k_tray::constants::TASKBAR_CREATED_MESSAGE_NAME);
        unsafe { RegisterWindowMessageW(PCWSTR(name.as_ptr())) }
    });
    let mut allowed = 0usize;
    let messages = [
        t3k_tray::constants::WM_TRAYICON,
        taskbar_msg,
        WM_COMMAND,
        WM_TOOLS3000_ACTIVATE,
        WM_TOOLS3000_QUIT,
    ];
    for msg in messages {
        if msg == 0 {
            continue;
        }
        if unsafe { ChangeWindowMessageFilterEx(hwnd, msg, MSGFLT_ALLOW, None) }.is_ok() {
            allowed += 1;
        }
    }
    allowed
}

/// 隐藏宿主消息窗句柄与生命周期封装（零可见顶层消息窗，可完整接收 `WM_POWERBROADCAST` /
/// `WM_WTSSESSION_CHANGE` / `WM_SETTINGCHANGE` / `WM_DISPLAYCHANGE` / `WM_QUERYENDSESSION` /
/// `WM_CLIPBOARDUPDATE` / `TaskbarCreated`）。
pub struct HostMessageWindow {
    hwnd: HWND,
    class_name: Vec<u16>,
    hinstance: HINSTANCE,
    wts_registered: bool,
    suspend_resume_notify: Option<HPOWERNOTIFY>,
    display_power_notify: Option<HPOWERNOTIFY>,
    inner_ptr: *const HostWindowInner,
}

impl HostMessageWindow {
    /// 创建命名空间隔离的隐藏宿主消息窗，并自动配置 `0x280` 关机层级与会话变更监听。
    pub fn create(
        ns: &RuntimeNamespace,
        role: &str,
        context: Arc<HostMessageContext>,
    ) -> Result<Self, String> {
        Self::create_with_extensions(ns, role, context, HostMessageExtensions::default())
    }

    /// 创建带运行期扩展回调（托盘 / `WM_CLIPBOARDUPDATE` / 视觉广播）的隐藏宿主消息窗。
    pub fn create_with_extensions(
        ns: &RuntimeNamespace,
        role: &str,
        context: Arc<HostMessageContext>,
        extensions: HostMessageExtensions,
    ) -> Result<Self, String> {
        let _ = context.shutdown.register_host_shutdown_priority();

        let hmodule = unsafe { GetModuleHandleW(PCWSTR::null()) }
            .map_err(|e| format!("GetModuleHandleW 失败: {e}"))?;
        let hinstance = HINSTANCE(hmodule.0);

        let class_text = ns.message_window_class(role);
        let class_name = encode_wide_nul(&class_text);
        let title_name = encode_wide_nul(&format!("{class_text}_Title"));

        let wc = WNDCLASSEXW {
            cbSize: std::mem::size_of::<WNDCLASSEXW>() as u32,
            lpfnWndProc: Some(host_message_wnd_proc),
            hInstance: hinstance,
            lpszClassName: PCWSTR(class_name.as_ptr()),
            ..Default::default()
        };

        // 同进程重复创建时 RegisterClassExW 可能返回 0（类已注册），继续尝试 CreateWindowExW。
        let _ = unsafe { RegisterClassExW(&wc) };

        let owner_tid = unsafe { GetCurrentThreadId() };
        let dispatcher = Arc::new(MainThreadDispatcher::new(
            HWND(null_mut()),
            owner_tid,
            DEFAULT_HOTKEY_DISPATCH_TIMEOUT,
        ));
        let inner_ptr = Arc::into_raw(Arc::new(HostWindowInner {
            context,
            extensions: RwLock::new(extensions),
            dispatcher: Arc::clone(&dispatcher),
        }));
        let hwnd = unsafe {
            CreateWindowExW(
                WINDOW_EX_STYLE(0),
                PCWSTR(class_name.as_ptr()),
                PCWSTR(title_name.as_ptr()),
                WINDOW_STYLE(WS_OVERLAPPED.0),
                0,
                0,
                0,
                0,
                None,
                None,
                Some(hinstance),
                None,
            )
        };

        let hwnd = match hwnd {
            Ok(h) if !h.0.is_null() => h,
            Ok(_) => {
                dispatcher.shutdown();
                unsafe { drop(Arc::from_raw(inner_ptr)) };
                return Err("CreateWindowExW 返回空句柄".to_string());
            }
            Err(e) => {
                dispatcher.shutdown();
                unsafe { drop(Arc::from_raw(inner_ptr)) };
                return Err(format!("CreateWindowExW 创建宿主消息窗失败: {e}"));
            }
        };

        dispatcher.hwnd.store(hwnd.0 as isize, Ordering::Release);
        register_host_dispatcher(hwnd, Arc::clone(&dispatcher));

        unsafe {
            SetWindowLongPtrW(hwnd, GWLP_USERDATA, inner_ptr as isize);
        }

        let uipi_allowed = install_host_uipi_message_filters(hwnd);

        let wts_registered =
            unsafe { WTSRegisterSessionNotification(hwnd, NOTIFY_FOR_THIS_SESSION).is_ok() };
        if !wts_registered {
            t3k_warn!("WTSRegisterSessionNotification 注册失败，会话断开事件将跳过");
        }

        let suspend_resume_notify = unsafe {
            RegisterSuspendResumeNotification(
                HANDLE(hwnd.0),
                REGISTER_NOTIFICATION_FLAGS(DEVICE_NOTIFY_WINDOW_HANDLE.0),
            )
            .ok()
        };
        if suspend_resume_notify.is_none() {
            t3k_warn!("RegisterSuspendResumeNotification 注册失败，Modern Standby 唤醒将仅依赖传统广播");
        }

        let display_power_notify = unsafe {
            RegisterPowerSettingNotification(
                HANDLE(hwnd.0),
                &GUID_CONSOLE_DISPLAY_STATE,
                REGISTER_NOTIFICATION_FLAGS(DEVICE_NOTIFY_WINDOW_HANDLE.0),
            )
            .ok()
        };
        if display_power_notify.is_none() {
            t3k_warn!("RegisterPowerSettingNotification(GUID_CONSOLE_DISPLAY_STATE) 注册失败");
        }

        t3k_info!(
            "域 1 隐藏宿主消息窗创建成功: class={class_text}, uipi_allowed={uipi_allowed}, wts={wts_registered}, s0ix_notify={}",
            suspend_resume_notify.is_some()
        );

        Ok(Self {
            hwnd,
            class_name,
            hinstance,
            wts_registered,
            suspend_resume_notify,
            display_power_notify,
            inner_ptr,
        })
    }

    pub fn hwnd(&self) -> HWND {
        self.hwnd
    }

    /// 返回绑定至本隐藏宿主消息窗所属线程的同步热键派发器。
    pub fn hotkey_dispatcher(&self) -> Option<HotkeyThreadDispatcher> {
        if self.inner_ptr.is_null() {
            return None;
        }
        let inner = unsafe { &*self.inner_ptr };
        let disp = Arc::clone(&inner.dispatcher);
        Some(Arc::new(move |task| disp.dispatch(task)))
    }

    /// 运行期动态更新隐藏消息窗扩展回调集合（供创建窗口后立即挂载托盘/剪贴板/热键/广播）。
    pub fn set_extensions(&self, extensions: HostMessageExtensions) {
        if !self.inner_ptr.is_null() {
            let inner = unsafe { &*self.inner_ptr };
            if let Ok(mut g) = inner.extensions.write() {
                *g = extensions;
            }
        }
    }

    /// 安排前景敏感密码区与共享协调块周期守护定时器。
    pub fn start_foreground_guard_timer(&self, interval_ms: u32) {
        if interval_ms > 0 && !self.hwnd.0.is_null() {
            unsafe {
                let _ = SetTimer(Some(self.hwnd), TIMER_ID_FOREGROUND_GUARD, interval_ms, None);
            }
        }
    }

    /// 安排热键自愈定时器 (`WM_TIMER(0x455C)`)。
    pub fn arm_hotkey_reconcile_timer(&self, delay_ms: u32) {
        if delay_ms > 0 && !self.hwnd.0.is_null() {
            unsafe {
                let _ = SetTimer(Some(self.hwnd), TIMER_ID_HOTKEY_RECONCILE, delay_ms, None);
            }
        }
    }

    /// 进入标准 Win32 消息循环，直至收到 `WM_QUIT` 退出。
    pub fn run_message_loop(&self) -> i32 {
        let mut msg = MSG::default();
        loop {
            let ret = unsafe { GetMessageW(&mut msg, None, 0, 0) };
            if ret.0 <= 0 {
                return msg.wParam.0 as i32;
            }
            unsafe {
                let _ = TranslateMessage(&msg);
                DispatchMessageW(&msg);
            }
        }
    }
}

impl Drop for HostMessageWindow {
    fn drop(&mut self) {
        if !self.inner_ptr.is_null() {
            let inner = unsafe { &*self.inner_ptr };
            inner.dispatcher.shutdown();
        }
        if !self.hwnd.0.is_null() {
            unregister_host_dispatcher(self.hwnd);
            unsafe {
                let _ = KillTimer(Some(self.hwnd), TIMER_ID_HOTKEY_RECONCILE);
                let _ = KillTimer(Some(self.hwnd), TIMER_ID_FOREGROUND_GUARD);
                let _ = KillTimer(Some(self.hwnd), TIMER_ID_CLIPBOARD_DEBOUNCE);
                let _ = KillTimer(Some(self.hwnd), TIMER_ID_QUIET_IDLE_TRIM);
                let _ = KillTimer(Some(self.hwnd), TIMER_ID_PERIODIC_UPDATE_CHECK);
                let _ = KillTimer(Some(self.hwnd), t3k_tray::constants::TIMER_ID_TRAY_RETRY);
                if let Some(h) = self.display_power_notify.take() {
                    let _ = UnregisterPowerSettingNotification(h);
                }
                if let Some(h) = self.suspend_resume_notify.take() {
                    let _ = UnregisterSuspendResumeNotification(h);
                }
                if self.wts_registered {
                    let _ = WTSUnRegisterSessionNotification(self.hwnd);
                }
                SetWindowLongPtrW(self.hwnd, GWLP_USERDATA, 0);
                let _ = DestroyWindow(self.hwnd);
            }
            self.hwnd = HWND(null_mut());
        }
        if !self.inner_ptr.is_null() {
            unsafe {
                drop(Arc::from_raw(self.inner_ptr));
            }
            self.inner_ptr = std::ptr::null();
        }
        let _ = unsafe { UnregisterClassW(PCWSTR(self.class_name.as_ptr()), Some(self.hinstance)) };
    }
}

unsafe extern "system" fn host_message_wnd_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    if msg == WM_DESTROY {
        let raw_inner = unsafe { GetWindowLongPtrW(hwnd, GWLP_USERDATA) } as *const HostWindowInner;
        if !raw_inner.is_null() {
            let inner = unsafe { &*raw_inner };
            inner.dispatcher.shutdown();
        }
        unregister_host_dispatcher(hwnd);
        unsafe { PostQuitMessage(0) };
        return LRESULT(0);
    }

    let raw_inner = unsafe { GetWindowLongPtrW(hwnd, GWLP_USERDATA) } as *const HostWindowInner;
    if raw_inner.is_null() {
        return unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) };
    }

    // SAFETY: `HostMessageWindow` 在 DestroyWindow 前将 GWLP_USERDATA 清零，保证指针有效。
    let inner = unsafe { &*raw_inner };
    if msg == WM_TOOLS3000_HOTKEY_DISPATCH {
        inner.dispatcher.drain_pending_tasks();
        return LRESULT(0);
    }
    let ext_snapshot = inner.extensions.read().ok().map(|g| g.clone());

    if let Some(ref ext) = ext_snapshot {
        if msg == WM_INPUT_MSG {
            if let Some(ref cb) = ext.on_wm_input {
                cb(lparam.0);
            }
            return unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) };
        }
        if msg == WM_TIMECHANGE_MSG
            && let Some(ref cb) = ext.on_time_change
        {
            cb();
        }
        if msg == WM_CLIPBOARDUPDATE_MSG {
            if let Some(ref cb) = ext.on_clipboard_update {
                cb();
            }
            return LRESULT(0);
        }
        if let Some(ref tray_cb) = ext.on_tray_message
            && tray_cb(msg, wparam.0, lparam.0)
        {
            return LRESULT(0);
        }
        if msg == WM_TIMER && wparam.0 != TIMER_ID_HOTKEY_RECONCILE {
            if let Some(ref timer_cb) = ext.on_custom_timer {
                timer_cb(wparam.0);
            }
            return LRESULT(0);
        }
        if msg == WM_HOTKEY
            && let Some(ref hk_cb) = ext.on_wm_hotkey
        {
            invoke_wm_hotkey_health_probe(&inner.context.hotkeys);
            let _ = hk_cb(wparam.0 as i32);
            return LRESULT(0);
        }
        if msg == WM_TOOLS3000_SYNC_CAPTURE_MODAL {
            if let Some(ref sync_cb) = ext.on_sync_capture_modal
                && let Some(delay) = sync_cb(wparam.0 != 0)
            {
                unsafe {
                    let _ = SetTimer(Some(hwnd), TIMER_ID_HOTKEY_RECONCILE, delay, None);
                }
            }
            return LRESULT(0);
        }
        if msg == WM_TIMER
            && wparam.0 == TIMER_ID_HOTKEY_RECONCILE
            && let Some(ref rec_cb) = ext.on_reconcile_timer
        {
            unsafe {
                let _ = KillTimer(Some(hwnd), TIMER_ID_HOTKEY_RECONCILE);
            }
            if let Some(delay) = rec_cb() {
                unsafe {
                    let _ = SetTimer(Some(hwnd), TIMER_ID_HOTKEY_RECONCILE, delay, None);
                }
            }
            return LRESULT(0);
        }
    }

    match inner.context.handle_message(msg, wparam.0, lparam.0) {
        HostMessageDispatchResult::PassThrough => {
            unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) }
        }
        HostMessageDispatchResult::Handled {
            lresult,
            rearm_reconcile_timer_ms,
            capabilities_refreshed,
            should_quit_loop,
            ..
        } => {
            if capabilities_refreshed
                && let Some(ref ext) = ext_snapshot
                && let Some(ref cb) = ext.on_capabilities_or_theme_changed
            {
                cb();
            }
            if msg == WM_ENDSESSION
                && wparam.0 != 0
                && let Some(ref ext) = ext_snapshot
                && let Some(ref cb) = ext.on_fast_shutdown_extras
            {
                cb(true);
            }
            if msg == WM_TIMER && wparam.0 == TIMER_ID_HOTKEY_RECONCILE {
                unsafe {
                    let _ = KillTimer(Some(hwnd), TIMER_ID_HOTKEY_RECONCILE);
                }
                if let Some(delay) = rearm_reconcile_timer_ms {
                    unsafe {
                        let _ = SetTimer(Some(hwnd), TIMER_ID_HOTKEY_RECONCILE, delay, None);
                    }
                }
            }
            if should_quit_loop {
                unsafe { PostQuitMessage(0) };
            }
            LRESULT(lresult)
        }
    }
}

/// 占位辅助，保留给未来需要惰性进程级全局原子消息编号扩展。
#[allow(dead_code)]
static TASKBAR_CREATED_MSG: OnceLock<u32> = OnceLock::new();

type WmHotkeyHealthProbeFn = Arc<dyn Fn() + Send + Sync>;
static WM_HOTKEY_HEALTH_PROBES: OnceLock<Mutex<HashMap<usize, WmHotkeyHealthProbeFn>>> =
    OnceLock::new();

/// 注册与指定 `HotkeyManager` 绑定的 `WM_HOTKEY` 外部触发钩子健康检测回调（按指针去重隔离，不破坏既有构造字面量）。
pub fn register_wm_hotkey_health_probe(
    hotkeys: &Arc<HotkeyManager>,
    cb: Arc<dyn Fn() + Send + Sync>,
) {
    let key = Arc::as_ptr(hotkeys) as usize;
    let map = WM_HOTKEY_HEALTH_PROBES.get_or_init(|| Mutex::new(HashMap::new()));
    if let Ok(mut g) = map.lock() {
        g.insert(key, cb);
    }
}

/// 注销指定 `HotkeyManager` 关联的 `WM_HOTKEY` 健康检测回调。
pub fn unregister_wm_hotkey_health_probe(hotkeys: &Arc<HotkeyManager>) {
    let key = Arc::as_ptr(hotkeys) as usize;
    if let Some(map) = WM_HOTKEY_HEALTH_PROBES.get()
        && let Ok(mut g) = map.lock()
    {
        g.remove(&key);
    }
}

#[inline]
fn invoke_wm_hotkey_health_probe(hotkeys: &Arc<HotkeyManager>) {
    let key = Arc::as_ptr(hotkeys) as usize;
    let cb_opt = WM_HOTKEY_HEALTH_PROBES
        .get()
        .and_then(|m| m.lock().ok().and_then(|g| g.get(&key).cloned()));
    if let Some(cb) = cb_opt {
        cb();
    }
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::{AtomicUsize, Ordering};

    use t3k_hooks::{HookHotkeyCallback, HotkeyDef, OsHotkeyBackend};
    use t3k_system::power_policy::{
        PBT_APM_POWER_STATUS_CHANGE, PBT_APM_RESUME_SUSPEND, PBT_APM_SUSPEND,
        WTS_CONSOLE_DISCONNECT, WTS_SESSION_LOGON,
    };
    use t3k_system::ShutdownState;

    use super::*;

    struct NoopHotkeyBackend;

    impl OsHotkeyBackend for NoopHotkeyBackend {
        fn register_os_hotkey(&self, _id: i32, _def: &HotkeyDef) -> bool {
            true
        }
        fn unregister_os_hotkey(&self, _id: i32) {}
        fn probe_external_occupied(&self, _def: &HotkeyDef) -> bool {
            false
        }
        fn register_hook_hotkey(
            &self,
            _id: i32,
            _def: HotkeyDef,
            _name: &str,
            _callback: HookHotkeyCallback,
            _high_priority: bool,
            _allow_during_fullscreen: bool,
        ) {
        }
        fn set_hook_allow_during_fullscreen(&self, _id: i32, _allow: bool) {}
        fn unregister_hook_hotkey(&self, _id: i32) {}
        fn set_hook_paused(&self, _paused: bool) {}
        fn set_hook_fullscreen_suspended(&self, _suspended: bool) {}
        fn set_hook_remote_suspended(&self, _suspended: bool) {}
    }

    fn build_test_ctx(
        emergency: Arc<AtomicUsize>,
        soft: Arc<AtomicUsize>,
        cancel_ui: Arc<AtomicUsize>,
        terminated: Arc<AtomicUsize>,
    ) -> HostMessageContext {
        HostMessageContext {
            shutdown: Arc::new(HostShutdownController::new()),
            capabilities: Arc::new(RuntimeCapabilitiesHub::new_from_host()),
            domain_sync: Arc::new(ConfigDomainSyncBridge::new()),
            hotkeys: Arc::new(HotkeyManager::new(Arc::new(NoopHotkeyBackend))),
            on_emergency_input_flush: Some(Arc::new(move || {
                emergency.fetch_add(1, Ordering::SeqCst);
            })),
            on_soft_input_flush: Some(Arc::new(move || {
                soft.fetch_add(1, Ordering::SeqCst);
            })),
            on_cancel_transient_ui: Some(Arc::new(move || {
                cancel_ui.fetch_add(1, Ordering::SeqCst);
            })),
            on_power_suspended_changed: None,
            on_session_locked_changed: None,
            has_active_input_state: None,
            on_activate_intent: None,
            on_fast_shutdown_detach: Some(Arc::new(|| {})),
            on_fast_shutdown_flush: Some(Arc::new(|| {})),
            fast_shutdown_terminate_override: Some(Arc::new(move |_| {
                terminated.fetch_add(1, Ordering::SeqCst);
            })),
        }
    }

    #[test]
    fn keyboard_pipeline_blocks_sc_keymenu_sc_contexthelp_and_wm_help() {
        assert_eq!(
            KeyboardPipeline::filter_window_message(WM_SYSCOMMAND, SC_KEYMENU_CODE),
            Some(0)
        );
        assert_eq!(
            KeyboardPipeline::filter_window_message(WM_SYSCOMMAND, SC_CONTEXTHELP_CODE),
            Some(0)
        );
        assert_eq!(KeyboardPipeline::filter_window_message(WM_HELP, 0), Some(1));
        assert_eq!(KeyboardPipeline::filter_window_message(WM_SYSCOMMAND, 0xF060), None);
    }

    #[test]
    fn power_and_wts_messages_respect_1hz_battery_zero_flush_and_departure_only() {
        let em = Arc::new(AtomicUsize::new(0));
        let soft = Arc::new(AtomicUsize::new(0));
        let cancel = Arc::new(AtomicUsize::new(0));
        let term = Arc::new(AtomicUsize::new(0));
        let ctx = build_test_ctx(
            Arc::clone(&em),
            Arc::clone(&soft),
            Arc::clone(&cancel),
            Arc::clone(&term),
        );

        // 1Hz 电池状态变更绝不误清修饰键
        let _ = ctx.handle_message(WM_POWERBROADCAST, PBT_APM_POWER_STATUS_CHANGE as usize, 0);
        assert_eq!(em.load(Ordering::SeqCst), 0);
        assert_eq!(soft.load(Ordering::SeqCst), 0);
        assert_eq!(cancel.load(Ordering::SeqCst), 0);

        // 休眠无条件应急刷清；唤醒时若无活跃手势残留则仅软复位不误触发应急刷清
        let _ = ctx.handle_message(WM_POWERBROADCAST, PBT_APM_SUSPEND as usize, 0);
        assert_eq!(em.load(Ordering::SeqCst), 1);
        assert_eq!(soft.load(Ordering::SeqCst), 1);
        assert_eq!(cancel.load(Ordering::SeqCst), 1);

        let _ = ctx.handle_message(WM_POWERBROADCAST, PBT_APM_RESUME_SUSPEND as usize, 0);
        assert_eq!(soft.load(Ordering::SeqCst), 2);
        assert_eq!(em.load(Ordering::SeqCst), 1);

        // WTS 仅退场断开类刷清，登录类不刷清
        let _ = ctx.handle_message(WM_WTSSESSION_CHANGE, WTS_SESSION_LOGON as usize, 0);
        assert_eq!(soft.load(Ordering::SeqCst), 2);

        let _ = ctx.handle_message(WM_WTSSESSION_CHANGE, WTS_CONSOLE_DISCONNECT as usize, 0);
        assert_eq!(soft.load(Ordering::SeqCst), 3);
        assert_eq!(em.load(Ordering::SeqCst), 2);
    }

    #[test]
    fn lock_unlock_and_suspend_resume_never_permanently_wedge_input_arbitrator() {
        use std::sync::atomic::AtomicBool;
        use t3k_hooks::{InputArbitrator, input_context_bits};
        use t3k_system::power_policy::{
            PBT_APM_RESUME_AUTOMATIC, WTS_SESSION_LOCK, WTS_SESSION_UNLOCK,
        };

        let arb = Arc::new(InputArbitrator::new(None));
        let active_gesture = Arc::new(AtomicBool::new(false));
        let arb_pow = Arc::clone(&arb);
        let arb_ses = Arc::clone(&arb);
        let active_probe = Arc::clone(&active_gesture);

        let ctx = HostMessageContext {
            shutdown: Arc::new(HostShutdownController::new()),
            capabilities: Arc::new(RuntimeCapabilitiesHub::new_from_host()),
            domain_sync: Arc::new(ConfigDomainSyncBridge::new()),
            hotkeys: Arc::new(HotkeyManager::new(Arc::new(NoopHotkeyBackend))),
            on_emergency_input_flush: Some(Arc::new(|| {})),
            on_soft_input_flush: Some(Arc::new(|| {})),
            on_cancel_transient_ui: Some(Arc::new(|| {})),
            on_power_suspended_changed: Some(Arc::new(move |suspended| {
                arb_pow.set_context_bit(input_context_bits::POWER_SUSPENDED, suspended);
            })),
            on_session_locked_changed: Some(Arc::new(move |locked| {
                arb_ses.set_context_bit(input_context_bits::SESSION_LOCKED, locked);
            })),
            has_active_input_state: Some(Arc::new(move || active_probe.load(Ordering::Acquire))),
            on_activate_intent: None,
            on_fast_shutdown_detach: None,
            on_fast_shutdown_flush: None,
            fast_shutdown_terminate_override: None,
        };

        // 1. 锁屏 -> 解锁：SESSION_LOCKED 必须先置位再归零，POWER_SUSPENDED 绝不被误置位
        let _ = ctx.handle_message(WM_WTSSESSION_CHANGE, WTS_SESSION_LOCK as usize, 0);
        assert!(arb.is_silenced(input_context_bits::SESSION_LOCKED));
        assert!(!arb.is_silenced(input_context_bits::POWER_SUSPENDED));

        let _ = ctx.handle_message(WM_WTSSESSION_CHANGE, WTS_SESSION_UNLOCK as usize, 0);
        assert!(!arb.is_silenced(input_context_bits::SESSION_LOCKED));
        assert!(!arb.is_silenced(input_context_bits::POWER_SUSPENDED));

        // 2. 休眠 -> 唤醒（即便唤醒瞬间有活跃手势触发应急刷清）：POWER_SUSPENDED 必须恢复为 false
        active_gesture.store(true, Ordering::Release);
        let _ = ctx.handle_message(WM_POWERBROADCAST, PBT_APM_SUSPEND as usize, 0);
        assert!(arb.is_silenced(input_context_bits::POWER_SUSPENDED));

        let _ = ctx.handle_message(WM_POWERBROADCAST, PBT_APM_RESUME_AUTOMATIC as usize, 0);
        assert!(!arb.is_silenced(input_context_bits::POWER_SUSPENDED));

        // 3. Modern Standby 息屏 (Data=0) 不锁死钩子，亮屏 (Data=1) 防御性清除 POWER_SUSPENDED
        let setting_off = POWERBROADCAST_SETTING {
            PowerSetting: GUID_CONSOLE_DISPLAY_STATE,
            DataLength: 1,
            Data: [0],
        };
        let _ = ctx.handle_message(
            WM_POWERBROADCAST,
            PBT_POWER_SETTING_CHANGE as usize,
            (&setting_off as *const POWERBROADCAST_SETTING) as isize,
        );
        assert!(!arb.is_silenced(input_context_bits::POWER_SUSPENDED));

        arb.set_context_bit(input_context_bits::POWER_SUSPENDED, true);
        let setting_on = POWERBROADCAST_SETTING {
            PowerSetting: GUID_CONSOLE_DISPLAY_STATE,
            DataLength: 1,
            Data: [1],
        };
        let _ = ctx.handle_message(
            WM_POWERBROADCAST,
            PBT_POWER_SETTING_CHANGE as usize,
            (&setting_on as *const POWERBROADCAST_SETTING) as isize,
        );
        assert!(!arb.is_silenced(input_context_bits::POWER_SUSPENDED));
    }

    #[test]
    fn handles_reconcile_timer_setting_change_and_two_phase_shutdown() {
        let em = Arc::new(AtomicUsize::new(0));
        let soft = Arc::new(AtomicUsize::new(0));
        let cancel = Arc::new(AtomicUsize::new(0));
        let term = Arc::new(AtomicUsize::new(0));
        let ctx = build_test_ctx(em, soft, cancel, Arc::clone(&term));

        let timer_res = ctx.handle_message(WM_TIMER, TIMER_ID_HOTKEY_RECONCILE, 0);
        assert!(matches!(timer_res, HostMessageDispatchResult::Handled { .. }));

        let dpi_res = ctx.handle_message(WM_DPICHANGED, 0, 0);
        assert!(matches!(
            dpi_res,
            HostMessageDispatchResult::Handled {
                capabilities_refreshed: true,
                ..
            }
        ));

        let act_res = ctx.handle_message(WM_TOOLS3000_ACTIVATE, 2, 0);
        assert!(matches!(
            act_res,
            HostMessageDispatchResult::Handled {
                activate_intent: Some(StartupLaunchIntent::Search),
                ..
            }
        ));

        // 两阶段关机
        let q = ctx.handle_message(WM_QUERYENDSESSION, 0, 0);
        assert!(matches!(
            q,
            HostMessageDispatchResult::Handled { lresult: 1, .. }
        ));
        assert_eq!(ctx.shutdown.state(), ShutdownState::QueryPending);

        let end = ctx.handle_message(WM_ENDSESSION, 1, 0);
        assert!(matches!(
            end,
            HostMessageDispatchResult::Handled {
                should_quit_loop: true,
                ..
            }
        ));
        assert_eq!(term.load(Ordering::SeqCst), 1);
    }

    #[test]
    fn sync_capture_modal_message_executes_on_host_window_thread() {
        use std::sync::Mutex;
        use windows::Win32::UI::WindowsAndMessaging::{
            PM_REMOVE, PeekMessageW, PostMessageW,
        };

        let ns = RuntimeNamespace::from_lookup(|_| None);
        let dir = std::env::temp_dir().join(format!("t3k_msg_modal_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();

        let hk = Arc::new(HotkeyManager::new(Arc::new(NoopHotkeyBackend)));
        let cap = Arc::new(RuntimeCapabilitiesHub::new_from_host());
        let ctx = Arc::new(HostMessageContext {
            shutdown: Arc::new(HostShutdownController::new()),
            capabilities: cap,
            domain_sync: Arc::new(ConfigDomainSyncBridge::new()),
            hotkeys: hk,
            on_emergency_input_flush: None,
            on_soft_input_flush: None,
            on_cancel_transient_ui: None,
            on_power_suspended_changed: None,
            on_session_locked_changed: None,
            has_active_input_state: None,
            on_activate_intent: None,
            on_fast_shutdown_detach: None,
            on_fast_shutdown_flush: None,
            fast_shutdown_terminate_override: None,
        });

        let observed: Arc<Mutex<Vec<(bool, std::thread::ThreadId)>>> =
            Arc::new(Mutex::new(Vec::new()));
        let obs_cb = Arc::clone(&observed);
        let win = HostMessageWindow::create_with_extensions(
            &ns,
            "ModalTest",
            ctx,
            HostMessageExtensions {
                on_sync_capture_modal: Some(Arc::new(move |suspended| {
                    obs_cb
                        .lock()
                        .unwrap()
                        .push((suspended, std::thread::current().id()));
                    None
                })),
                ..Default::default()
            },
        )
        .expect("create HostMessageWindow");

        let host_tid = std::thread::current().id();
        let raw_hwnd = win.hwnd().0 as isize;
        std::thread::spawn(move || unsafe {
            let _ = PostMessageW(
                Some(HWND(raw_hwnd as *mut _)),
                WM_TOOLS3000_SYNC_CAPTURE_MODAL,
                WPARAM(1),
                LPARAM(0),
            );
            let _ = PostMessageW(
                Some(HWND(raw_hwnd as *mut _)),
                WM_TOOLS3000_SYNC_CAPTURE_MODAL,
                WPARAM(0),
                LPARAM(0),
            );
        })
        .join()
        .unwrap();

        let mut msg = MSG::default();
        unsafe {
            while PeekMessageW(&mut msg, Some(win.hwnd()), 0, 0, PM_REMOVE).as_bool() {
                let _ = TranslateMessage(&msg);
                DispatchMessageW(&msg);
            }
        }

        let got = observed.lock().unwrap().clone();
        assert_eq!(got, vec![(true, host_tid), (false, host_tid)]);
        // 实机校验 High-IL UIPI 白名单放行（含 WM_TRAYICON / TaskbarCreated / WM_COMMAND / ACTIVATE / QUIT）
        assert_eq!(install_host_uipi_message_filters(win.hwnd()), 5);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn wm_hotkey_triggers_health_probe_check_for_bound_hotkey_manager() {
        let em = Arc::new(AtomicUsize::new(0));
        let soft = Arc::new(AtomicUsize::new(0));
        let cancel = Arc::new(AtomicUsize::new(0));
        let term = Arc::new(AtomicUsize::new(0));
        let ctx = build_test_ctx(em, soft, cancel, term);

        let probe_calls = Arc::new(AtomicUsize::new(0));
        let probe_cb = Arc::clone(&probe_calls);
        register_wm_hotkey_health_probe(
            &ctx.hotkeys,
            Arc::new(move || {
                probe_cb.fetch_add(1, Ordering::AcqRel);
            }),
        );

        let res = ctx.handle_message(WM_HOTKEY, 1, 0);
        assert!(matches!(res, HostMessageDispatchResult::Handled { .. }));
        assert_eq!(probe_calls.load(Ordering::Acquire), 1);

        unregister_wm_hotkey_health_probe(&ctx.hotkeys);
        let _ = ctx.handle_message(WM_HOTKEY, 1, 0);
        assert_eq!(probe_calls.load(Ordering::Acquire), 1);
    }

    #[test]
    fn main_thread_dispatcher_routes_cross_thread_calls_and_wakes_on_drop_and_timeout() {
        use std::sync::atomic::AtomicU32;
        use t3k_hooks::{
            InputArbitrator, KeyboardHookEngine, SharedInputCoherence, Win32HotkeyBackend,
        };
        use windows::Win32::UI::WindowsAndMessaging::{PM_REMOVE, PeekMessageW};

        let ns = RuntimeNamespace::from_lookup(|_| None);
        let ctx = Arc::new(HostMessageContext {
            shutdown: Arc::new(HostShutdownController::new()),
            capabilities: Arc::new(RuntimeCapabilitiesHub::new_from_host()),
            domain_sync: Arc::new(ConfigDomainSyncBridge::new()),
            hotkeys: Arc::new(HotkeyManager::new(Arc::new(NoopHotkeyBackend))),
            on_emergency_input_flush: None,
            on_soft_input_flush: None,
            on_cancel_transient_ui: None,
            on_power_suspended_changed: None,
            on_session_locked_changed: None,
            has_active_input_state: None,
            on_activate_intent: None,
            on_fast_shutdown_detach: None,
            on_fast_shutdown_flush: None,
            fast_shutdown_terminate_override: None,
        });

        let win = HostMessageWindow::create(&ns, "DispatchTest", Arc::clone(&ctx))
            .expect("create HostMessageWindow");
        let dispatcher = hotkey_dispatcher_for_hwnd(win.hwnd()).expect("registered dispatcher");
        let host_tid = unsafe { GetCurrentThreadId() };

        // 1. 同线程直通
        let ran_tid = Arc::new(AtomicU32::new(0));
        let ran_tid_c = Arc::clone(&ran_tid);
        assert!(dispatcher(Box::new(move || {
            ran_tid_c.store(unsafe { GetCurrentThreadId() }, Ordering::Release);
        })));
        assert_eq!(ran_tid.load(Ordering::Acquire), host_tid);

        // 2. 跨线程 Win32HotkeyBackend::with_thread_dispatcher 注册/探测/注销 0 ERROR_WINDOW_OF_OTHER_THREAD(1408)
        let coh = Arc::new(SharedInputCoherence::new());
        let kh = Arc::new(KeyboardHookEngine::with_arbitrator(
            Some(coh),
            Arc::new(InputArbitrator::default()),
        ));
        let backend = Arc::new(Win32HotkeyBackend::with_thread_dispatcher(
            win.hwnd(),
            kh,
            Arc::clone(&dispatcher),
        ));
        assert_eq!(backend.owner_tid(), host_tid);
        let bk_bg = Arc::clone(&backend);
        let jh = std::thread::spawn(move || {
            // 使用不易冲突的 Ctrl+Alt+Shift+F12，重点验证跨线程不触发 1408
            let def = HotkeyDef::from_str_def("Ctrl+Alt+Shift+F12").unwrap();
            let reg_ok = bk_bg.register_os_hotkey(9901, &def);
            let err = bk_bg.last_os_error();
            let _ = bk_bg.probe_external_occupied(&def);
            bk_bg.unregister_os_hotkey(9901);
            (reg_ok, err)
        });

        // 主线程泵消息直至后台线程完成
        let pump_deadline = Instant::now() + Duration::from_secs(2);
        let mut msg = MSG::default();
        while !jh.is_finished() && Instant::now() < pump_deadline {
            unsafe {
                while PeekMessageW(&mut msg, Some(win.hwnd()), 0, 0, PM_REMOVE).as_bool() {
                    let _ = TranslateMessage(&msg);
                    DispatchMessageW(&msg);
                }
            }
            std::thread::sleep(Duration::from_millis(5));
        }
        let (_reg_ok, err_code) = jh.join().expect("cross-thread hotkey join");
        assert_ne!(
            err_code, 1408,
            "cross-thread RegisterHotKey must never fail with ERROR_WINDOW_OF_OTHER_THREAD(1408)"
        );

        // 3. Drop 必须立即置位 shutting_down 并唤醒在途 Condvar 等待方（fail-closed 返回 false）
        let disp_drop = Arc::clone(&dispatcher);
        let executed_after_drop = Arc::new(AtomicBool::new(false));
        let exec_flag = Arc::clone(&executed_after_drop);
        let waiting_thread = std::thread::spawn(move || {
            disp_drop(Box::new(move || {
                exec_flag.store(true, Ordering::Release);
            }))
        });
        std::thread::sleep(Duration::from_millis(30));
        let t0 = Instant::now();
        drop(win);
        let res = waiting_thread.join().expect("waiting thread must wake up on Drop");
        assert!(!res, "dispatch during Drop must fail-closed");
        assert!(t0.elapsed() < Duration::from_millis(400), "Drop wakeup must not wait for full timeout");
        assert!(!executed_after_drop.load(Ordering::Acquire));
        assert!(hotkey_dispatcher_for_hwnd(HWND(null_mut())).is_none());

        // 4. 有限超时 fail-closed 验证（不泵消息，短暂超时立即返回 false）
        let disp_timeout = Arc::new(MainThreadDispatcher::new(
            HWND(std::ptr::dangling_mut()),
            host_tid.wrapping_add(999),
            Duration::from_millis(40),
        ));
        let t_to = Instant::now();
        let ok_to = disp_timeout.dispatch(Box::new(|| {}));
        assert!(!ok_to);
        assert!(t_to.elapsed() < Duration::from_millis(500));
    }

    #[test]
    fn concurrent_hotkey_manager_reconcile_rebind_pause_probe_and_drop_never_deadlocks() {
        use std::sync::atomic::AtomicBool;
        use t3k_hooks::{
            InputArbitrator, KeyboardHookEngine, SharedInputCoherence, ShortcutScope,
            Win32HotkeyBackend,
        };
        use windows::Win32::UI::WindowsAndMessaging::{PM_REMOVE, PeekMessageW};

        let ns = RuntimeNamespace::from_lookup(|_| None);
        let ctx = Arc::new(HostMessageContext {
            shutdown: Arc::new(HostShutdownController::new()),
            capabilities: Arc::new(RuntimeCapabilitiesHub::new_from_host()),
            domain_sync: Arc::new(ConfigDomainSyncBridge::new()),
            hotkeys: Arc::new(HotkeyManager::new(Arc::new(NoopHotkeyBackend))),
            on_emergency_input_flush: None,
            on_soft_input_flush: None,
            on_cancel_transient_ui: None,
            on_power_suspended_changed: None,
            on_session_locked_changed: None,
            has_active_input_state: None,
            on_activate_intent: None,
            on_fast_shutdown_detach: None,
            on_fast_shutdown_flush: None,
            fast_shutdown_terminate_override: None,
        });

        let win = HostMessageWindow::create(&ns, "ConcP0B1", Arc::clone(&ctx))
            .expect("create HostMessageWindow");
        let dispatcher = hotkey_dispatcher_for_hwnd(win.hwnd()).expect("registered dispatcher");
        let coh = Arc::new(SharedInputCoherence::new());
        let kh = Arc::new(KeyboardHookEngine::with_arbitrator(
            Some(coh),
            Arc::new(InputArbitrator::default()),
        ));
        let backend = Arc::new(Win32HotkeyBackend::with_thread_dispatcher(
            win.hwnd(),
            kh,
            Arc::clone(&dispatcher),
        ));
        let mgr = Arc::new(HotkeyManager::new(Arc::clone(&backend) as Arc<dyn OsHotkeyBackend>));
        let noop_cb: HookHotkeyCallback = Arc::new(|| {});
        let _ = mgr.register_hotkey(
            "Screenshot",
            HotkeyDef::from_str_def("Ctrl+Alt+Shift+F10").unwrap(),
            Arc::clone(&noop_cb),
            false,
            false,
        );
        let _ = mgr.register_hotkey(
            "Toggle Search",
            HotkeyDef::from_str_def("Ctrl+Alt+Shift+F11").unwrap(),
            noop_cb,
            false,
            false,
        );

        let stop = Arc::new(AtomicBool::new(false));
        let mut workers = Vec::new();
        for tid_idx in 0..3usize {
            let mgr_w = Arc::clone(&mgr);
            let bk_w = Arc::clone(&backend);
            let stop_w = Arc::clone(&stop);
            workers.push(std::thread::spawn(move || {
                let mut iter = 0usize;
                while !stop_w.load(Ordering::Acquire) && iter < 24 {
                    match (iter + tid_idx) % 4 {
                        0 => {
                            let _ = mgr_w.reconcile_all("p0_b1_probe", false);
                        }
                        1 => {
                            let _ = mgr_w.set_paused(iter.is_multiple_of(2));
                        }
                        2 => {
                            let chord = if iter.is_multiple_of(2) {
                                "Ctrl+Alt+Shift+F9"
                            } else {
                                "Ctrl+Alt+Shift+F10"
                            };
                            let _ = mgr_w.rebind_hotkey(
                                "Screenshot",
                                HotkeyDef::from_str_def(chord).unwrap(),
                                false,
                            );
                        }
                        _ => {
                            let probe_def = HotkeyDef::from_str_def("Ctrl+Alt+Shift+F12").unwrap();
                            let _ = bk_w.probe_external_occupied(&probe_def);
                            let _ = mgr_w.check_conflict(
                                &probe_def,
                                "Screenshot",
                                ShortcutScope::Global,
                                false,
                            );
                        }
                    }
                    assert_ne!(
                        bk_w.last_os_error(),
                        1408,
                        "concurrent cross-thread dispatch must never return ERROR_WINDOW_OF_OTHER_THREAD(1408)"
                    );
                    iter += 1;
                }
            }));
        }

        // 主线程在窗口存活期间高频泵消息并穿插 handle_wm_hotkey / snapshot_all 锁操作
        let mut msg = MSG::default();
        let pump_until = Instant::now() + Duration::from_millis(200);
        while Instant::now() < pump_until
            && workers.iter().any(|w| !w.is_finished())
        {
            unsafe {
                while PeekMessageW(&mut msg, Some(win.hwnd()), 0, 0, PM_REMOVE).as_bool() {
                    let _ = TranslateMessage(&msg);
                    DispatchMessageW(&msg);
                }
            }
            let _ = mgr.handle_wm_hotkey(1);
            let _ = mgr.snapshot_all();
            std::thread::sleep(Duration::from_millis(2));
        }

        // 在途 Drop 必须通过 shutting_down + Condvar::notify_all 立即 fail-closed 唤醒全部并发线程
        let drop_start = Instant::now();
        drop(win);
        stop.store(true, Ordering::Release);
        for w in workers {
            w.join().expect("worker thread must join without deadlock after Drop");
        }
        assert!(
            drop_start.elapsed() < Duration::from_millis(1_800),
            "concurrent workers took too long after HostMessageWindow::drop: {:?}",
            drop_start.elapsed()
        );
    }
}

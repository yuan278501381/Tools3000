//! Windows SCM 服务控制、WTS 会话注销裁决与 6000ms 硬关机熔断看门狗。
//!
//! 严格恪守 `DEMAND_START` 生命周期契约：
//! - 绝不主动修改注册表或注册开机自启；
//! - 仅接受 `SERVICE_ACCEPT_STOP | SERVICE_ACCEPT_SHUTDOWN | SERVICE_ACCEPT_SESSIONCHANGE`；
//! - 收到 `WTS_SESSION_LOGOFF` 时枚举剩余活跃交互会话，仅在归零时触发优雅落盘停服；
//! - 关机/注销链路自动挂载 6000ms 独立硬熔断看门狗（严防拖慢系统关机）。

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Condvar, Mutex, OnceLock};
use std::time::Duration;

use windows::Win32::Foundation::ERROR_CALL_NOT_IMPLEMENTED;
use windows::Win32::System::RemoteDesktop::{
    WTS_CONNECTSTATE_CLASS, WTS_CURRENT_SERVER_HANDLE, WTS_SESSION_INFOW, WTSActive,
    WTSConnectQuery, WTSConnected, WTSDisconnected, WTSDown, WTSEnumerateSessionsW, WTSFreeMemory,
    WTSIdle, WTSInit, WTSListen, WTSReset, WTSShadow,
};
use windows::Win32::System::Services::{
    SERVICE_ACCEPT_SESSIONCHANGE, SERVICE_ACCEPT_SHUTDOWN, SERVICE_ACCEPT_STOP,
    SERVICE_CONTROL_DEVICEEVENT, SERVICE_CONTROL_INTERROGATE, SERVICE_CONTROL_PRESHUTDOWN,
    SERVICE_CONTROL_SESSIONCHANGE, SERVICE_CONTROL_SHUTDOWN, SERVICE_CONTROL_STOP,
    SERVICE_RUNNING, SERVICE_START_PENDING, SERVICE_STATUS, SERVICE_STATUS_HANDLE, SERVICE_STOPPED,
    SERVICE_STOP_PENDING, SERVICE_WIN32_OWN_PROCESS, SetServiceStatus,
};
use windows::Win32::System::Threading::{GetCurrentProcess, TerminateProcess};
use windows::Win32::UI::WindowsAndMessaging::WTS_SESSION_LOGOFF;

use crate::lifecycle::runtime_support::{log_error, log_info, log_warn};

/// 官方生产 Windows SCM 服务名称（仅在 `prod-namespace` / SCM 宿主触发时被动承接）。
pub const SEARCH_SERVICE_NAME: &str = "Tools3000_SearchService";
/// 无效会话 ID 哨兵。
pub const INVALID_SESSION_ID: u32 = 0xFFFF_FFFF;
/// 优雅停服上报 SCM 的等待提示（8000ms）。
pub const GRACEFUL_STOP_WAIT_HINT_MS: u32 = 8_000;
/// 关机/注销硬熔断看门狗超时（严格小于 SCM 20s 死线）。
pub const SERVICE_SHUTDOWN_HARD_TIMEOUT_MS: u64 = 6_000;

/// 纯数据结构化的 WTS 会话描述符（支持 100% 离线确定性单测）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SessionDescriptor {
    pub session_id: u32,
    pub state: WTS_CONNECTSTATE_CLASS,
}

/// SCM 注册可接受控制码（绝不同时声明 SHUTDOWN 与 PRESHUTDOWN）。
pub const fn accepted_service_controls() -> u32 {
    SERVICE_ACCEPT_STOP | SERVICE_ACCEPT_SHUTDOWN | SERVICE_ACCEPT_SESSIONCHANGE
}

/// 判断 SCM 控制码是否属于 PnP 设备事件。
pub const fn is_device_event_control(ctrl_code: u32) -> bool {
    ctrl_code == SERVICE_CONTROL_DEVICEEVENT
}

/// 判断 SCM 控制码是否要求立即触发优雅落盘停服。
pub const fn should_stop_on_service_control(ctrl_code: u32) -> bool {
    ctrl_code == SERVICE_CONTROL_STOP
        || ctrl_code == SERVICE_CONTROL_SHUTDOWN
        || ctrl_code == SERVICE_CONTROL_PRESHUTDOWN
}

/// 判断单条 WTS 会话是否属于「仍在登录态的交互式用户会话」。
pub fn is_interactive_logged_in_session(
    session: SessionDescriptor,
    excluded_session_id: u32,
) -> bool {
    if session.session_id == 0 || session.session_id == excluded_session_id {
        return false;
    }
    session.state == WTSActive
        || session.state == WTSConnected
        || session.state == WTSConnectQuery
        || session.state == WTSShadow
        || session.state == WTSDisconnected
}

/// 统计排除刚注销会话后，本机剩余的已登录交互式用户会话数。
pub fn count_remaining_interactive_sessions(
    sessions: &[SessionDescriptor],
    excluded_session_id: u32,
) -> u32 {
    sessions
        .iter()
        .filter(|&&s| is_interactive_logged_in_session(s, excluded_session_id))
        .count() as u32
}

/// 裁决收到 `SERVICE_CONTROL_SESSIONCHANGE` 时是否应当落盘停服。
pub const fn should_stop_on_session_change(
    event_type: u32,
    remaining_interactive_sessions: u32,
) -> bool {
    event_type == WTS_SESSION_LOGOFF && remaining_interactive_sessions == 0
}

/// 通过 Win32 `WTSEnumerateSessionsW` 枚举当前主机剩余交互式登录会话数（查询失败保守返回 1）。
pub fn query_remaining_interactive_user_sessions(excluded_session_id: u32) -> u32 {
    let mut raw_ptr: *mut WTS_SESSION_INFOW = core::ptr::null_mut();
    let mut count: u32 = 0;
    // SAFETY: WTSEnumerateSessionsW 由 WTSFreeMemory 成对释放。
    let ok = unsafe {
        WTSEnumerateSessionsW(
            Some(WTS_CURRENT_SERVER_HANDLE),
            0,
            1,
            &mut raw_ptr,
            &mut count,
        )
    };
    if ok.is_err() || raw_ptr.is_null() {
        log_warn("WTSEnumerateSessionsW failed; keeping search service running conservatively");
        return 1;
    }

    // SAFETY: count 为内核写入的 WTS_SESSION_INFOW 数组长度。
    let slice = unsafe { std::slice::from_raw_parts(raw_ptr, count as usize) };
    let descriptors: Vec<SessionDescriptor> = slice
        .iter()
        .map(|s| SessionDescriptor {
            session_id: s.SessionId,
            state: s.State,
        })
        .collect();
    unsafe {
        WTSFreeMemory(raw_ptr.cast());
    }

    let _ = (WTSListen, WTSReset, WTSDown, WTSInit, WTSIdle);
    count_remaining_interactive_sessions(&descriptors, excluded_session_id)
}

/// 6000ms 硬关机熔断看门狗（支持显式撤防，防止主流程正常退出时误触发）。
pub struct ShutdownHardWatchdog {
    armed: AtomicBool,
    cancelled: Arc<(Mutex<bool>, Condvar)>,
}

static GLOBAL_SHUTDOWN_WATCHDOG: OnceLock<ShutdownHardWatchdog> = OnceLock::new();

impl ShutdownHardWatchdog {
    pub fn global() -> &'static Self {
        GLOBAL_SHUTDOWN_WATCHDOG.get_or_init(|| Self {
            armed: AtomicBool::new(false),
            cancelled: Arc::new((Mutex::new(false), Condvar::new())),
        })
    }

    pub fn arm(&self, trigger_reason: &'static str) {
        if self.armed.swap(true, Ordering::AcqRel) {
            return;
        }
        let pair = Arc::clone(&self.cancelled);
        let _ = std::thread::Builder::new()
            .name("t3k-shutdown-watchdog".to_string())
            .spawn(move || {
                let (lock, cv) = &*pair;
                let guard = lock.lock().unwrap_or_else(|e| e.into_inner());
                let (done, _) = cv
                    .wait_timeout_while(
                        guard,
                        Duration::from_millis(SERVICE_SHUTDOWN_HARD_TIMEOUT_MS),
                        |cancelled| !*cancelled,
                    )
                    .unwrap_or_else(|e| e.into_inner());
                if !*done {
                    log_error(&format!(
                        "Search service shutdown hard watchdog expired after {}ms (trigger={}); terminating process",
                        SERVICE_SHUTDOWN_HARD_TIMEOUT_MS, trigger_reason
                    ));
                    // SAFETY: 关机死线已至，立即终止本进程避免拖死 Windows 关机。
                    unsafe {
                        let _ = TerminateProcess(GetCurrentProcess(), 0);
                    }
                }
            });
    }

    pub fn disarm(&self) {
        let (lock, cv) = &*self.cancelled;
        let mut guard = lock.lock().unwrap_or_else(|e| e.into_inner());
        *guard = true;
        cv.notify_all();
    }
}

/// SCM 运行期状态机封装（线程安全更新 `SERVICE_STATUS` 并通过信号量通知主循环优雅退出）。
pub struct ScmStatusController {
    handle: Mutex<Option<usize>>,
    status: Mutex<SERVICE_STATUS>,
    stop_signal: Arc<(Mutex<bool>, Condvar)>,
    running_as_service: AtomicBool,
}

impl Default for ScmStatusController {
    fn default() -> Self {
        Self::new()
    }
}

impl ScmStatusController {
    pub fn new() -> Self {
        Self {
            handle: Mutex::new(None),
            status: Mutex::new(SERVICE_STATUS {
                dwServiceType: SERVICE_WIN32_OWN_PROCESS,
                dwCurrentState: SERVICE_START_PENDING,
                dwControlsAccepted: 0,
                dwWin32ExitCode: 0,
                dwServiceSpecificExitCode: 0,
                dwCheckPoint: 0,
                dwWaitHint: 0,
            }),
            stop_signal: Arc::new((Mutex::new(false), Condvar::new())),
            running_as_service: AtomicBool::new(false),
        }
    }

    pub fn bind_handle(&self, handle: SERVICE_STATUS_HANDLE) {
        self.running_as_service.store(true, Ordering::Release);
        *self.handle.lock().unwrap_or_else(|e| e.into_inner()) = Some(handle.0 as usize);
        self.report_state(SERVICE_START_PENDING, 0, 0, 0, 0);
    }

    pub fn is_running_as_service(&self) -> bool {
        self.running_as_service.load(Ordering::Acquire)
    }

    pub fn report_running(&self) {
        self.report_state(SERVICE_RUNNING, accepted_service_controls(), 0, 0, 0);
    }

    pub fn report_stopped(&self, exit_code: u32) {
        self.report_state(SERVICE_STOPPED, 0, exit_code, 3, 0);
    }

    pub fn begin_stop_pending(&self, checkpoint: u32) -> bool {
        let mut st = self.status.lock().unwrap_or_else(|e| e.into_inner());
        if st.dwCurrentState != SERVICE_RUNNING {
            return false;
        }
        st.dwControlsAccepted = 0;
        st.dwCurrentState = SERVICE_STOP_PENDING;
        st.dwWin32ExitCode = 0;
        st.dwCheckPoint = checkpoint;
        st.dwWaitHint = GRACEFUL_STOP_WAIT_HINT_MS;
        let snapshot = *st;
        drop(st);
        self.push_status(snapshot);
        true
    }

    pub fn signal_stop(&self) {
        let (lock, cv) = &*self.stop_signal;
        let mut stopped = lock.lock().unwrap_or_else(|e| e.into_inner());
        *stopped = true;
        cv.notify_all();
    }

    pub fn is_stop_signaled(&self) -> bool {
        *self.stop_signal.0.lock().unwrap_or_else(|e| e.into_inner())
    }

    pub fn wait_for_stop(&self) {
        let (lock, cv) = &*self.stop_signal;
        let mut stopped = lock.lock().unwrap_or_else(|e| e.into_inner());
        while !*stopped {
            stopped = cv.wait(stopped).unwrap_or_else(|e| e.into_inner());
        }
    }

    pub fn wait_for_stop_timeout(&self, timeout: Duration) -> bool {
        let (lock, cv) = &*self.stop_signal;
        let guard = lock.lock().unwrap_or_else(|e| e.into_inner());
        let (stopped, _) = cv
            .wait_timeout_while(guard, timeout, |flag| !*flag)
            .unwrap_or_else(|e| e.into_inner());
        *stopped
    }

    /// 处理 SCM `HandlerEx` 控制回调（供 `main.rs` 静态回调桥接）。
    pub fn handle_control_code(
        &self,
        control: u32,
        event_type: u32,
        logged_off_session_id: Option<u32>,
    ) -> u32 {
        if control == SERVICE_CONTROL_INTERROGATE {
            return 0;
        }
        if should_stop_on_service_control(control) {
            if control == SERVICE_CONTROL_SHUTDOWN || control == SERVICE_CONTROL_PRESHUTDOWN {
                ShutdownHardWatchdog::global().arm("SERVICE_CONTROL_SHUTDOWN");
            }
            log_info(&format!("SCM stop control received (ctrl={control})"));
            if self.begin_stop_pending(4) {
                self.signal_stop();
            }
            return 0;
        }
        if is_device_event_control(control) {
            return 0;
        }
        if control == SERVICE_CONTROL_SESSIONCHANGE {
            if event_type == WTS_SESSION_LOGOFF {
                let sid = logged_off_session_id.unwrap_or(INVALID_SESSION_ID);
                let remaining = query_remaining_interactive_user_sessions(sid);
                if should_stop_on_session_change(event_type, remaining) {
                    log_info(&format!(
                        "All interactive sessions logged off (session={sid}); stopping search service cleanly"
                    ));
                    if self.begin_stop_pending(5) {
                        self.signal_stop();
                    }
                } else {
                    log_info(&format!(
                        "Session {sid} logged off, {remaining} interactive session(s) remain; keeping service running"
                    ));
                }
            }
            return 0;
        }
        ERROR_CALL_NOT_IMPLEMENTED.0
    }

    fn report_state(
        &self,
        state: windows::Win32::System::Services::SERVICE_STATUS_CURRENT_STATE,
        accepted: u32,
        exit_code: u32,
        checkpoint: u32,
        wait_hint: u32,
    ) {
        let mut st = self.status.lock().unwrap_or_else(|e| e.into_inner());
        st.dwServiceType = SERVICE_WIN32_OWN_PROCESS;
        st.dwCurrentState = state;
        st.dwControlsAccepted = accepted;
        st.dwWin32ExitCode = exit_code;
        st.dwServiceSpecificExitCode = 0;
        st.dwCheckPoint = checkpoint;
        st.dwWaitHint = wait_hint;
        let snapshot = *st;
        drop(st);
        self.push_status(snapshot);
    }

    fn push_status(&self, snapshot: SERVICE_STATUS) {
        if let Some(raw) = *self.handle.lock().unwrap_or_else(|e| e.into_inner()) {
            let handle = SERVICE_STATUS_HANDLE(raw as *mut core::ffi::c_void);
            // SAFETY: handle 由 RegisterServiceCtrlHandlerExW 返回且在 ServiceMain 期间有效。
            unsafe {
                let _ = SetServiceStatus(handle, &snapshot);
            }
        }
    }
}

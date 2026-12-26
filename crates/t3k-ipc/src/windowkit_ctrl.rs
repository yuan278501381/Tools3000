//! `WindowKitController` 策略状态机与 Win32 Job Object (`KILL_ON_JOB_CLOSE`) 守卫。
//!
//! 核心工程铁律：
//! 1. 出厂默认全关 0 进程：主开关为 `false` 或 8 个子开关全 `false` 时绝不拉起子进程；
//! 2. 子进程纳入 Win32 Job Object (`JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE`)，宿主退出毫秒级回收；
//! 3. 崩溃退避熔断器：30 秒滚动窗口内意外退出 `> 2` 次立即熔断并停止自动重启，保护宿主稳定；
//! 4. 3 位正交静音标志 (`fullscreen` / `remote` / `recording`) 独立原子更新互不覆写。

use std::collections::VecDeque;
use std::sync::atomic::{AtomicU32, Ordering};
use std::time::Duration;

use serde::{Deserialize, Serialize};
use t3k_config::ConfigStore;
use t3k_system::ProcessShutdownCoordinator;
use windows::Win32::Foundation::{CloseHandle, HANDLE};
use windows::Win32::System::JobObjects::{
    AssignProcessToJobObject, CreateJobObjectW, JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE,
    JOBOBJECT_EXTENDED_LIMIT_INFORMATION, JobObjectExtendedLimitInformation,
    SetInformationJobObject,
};

use crate::constants::{
    WINDOW_KIT_CRASH_WINDOW_SECS, WINDOW_KIT_MAX_CRASHES_IN_WINDOW,
    WINDOW_KIT_MUTED_BIT_FULLSCREEN, WINDOW_KIT_MUTED_BIT_RECORDING, WINDOW_KIT_MUTED_BIT_REMOTE,
    WINDOW_KIT_RESTART_BACKOFF_FIRST_MS, WINDOW_KIT_RESTART_BACKOFF_SECOND_MS,
    WK_ACTION_APPLY_LAYOUT_BY_ID, WK_ACTION_APPLY_LAYOUT_HOTKEY_DIGIT,
    WK_ACTION_CAPTURE_WORKSPACE, WK_ACTION_IMPORT_POWERTOYS_ZONES, WK_ACTION_LAUNCH_WORKSPACE,
    WK_ACTION_LAUNCH_WORKSPACE_ITEM, WK_ACTION_MINIMIZE_TO_TRAY, WK_ACTION_MOVE_NEXT_MONITOR,
    WK_ACTION_MOVE_NEXT_ZONE, WK_ACTION_MOVE_PREV_ZONE, WK_ACTION_MOVE_ZONE_INDEX,
    WK_ACTION_OPACITY_DOWN, WK_ACTION_OPACITY_RESET, WK_ACTION_OPACITY_UP,
    WK_ACTION_OPEN_LAYOUT_EDITOR, WK_ACTION_OPEN_LAYOUT_EDITOR_DIRECT,
    WK_ACTION_OPEN_QUICK_SWITCH, WK_ACTION_OPEN_WORKSPACE_HUB, WK_ACTION_PREVIEW_BORDER_STYLE,
    WK_ACTION_QUERY_MONITORS, WK_ACTION_QUERY_RUNTIME_STATS, WK_ACTION_RESCUE_OFFSCREEN,
    WK_ACTION_RESTORE_ALL_TRAY, WK_ACTION_RESTORE_FROM_ZONE, WK_ACTION_SHOW_ZONES_PREVIEW,
    WK_ACTION_START_WORKSPACE_CAPTURE, WK_ACTION_TOGGLE_ALWAYS_ON_TOP,
};

/// WindowKit 8 个子功能开关（出厂默认全部 `false`，零进程零内存零热键）。
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WindowKitFeatures {
    pub snap_zones: bool,
    pub workspaces: bool,
    pub quick_switch: bool,
    pub always_on_top: bool,
    pub opacity: bool,
    pub alt_drag: bool,
    pub focus_border: bool,
    pub multi_monitor: bool,
}

impl WindowKitFeatures {
    #[inline]
    pub const fn any_enabled(&self) -> bool {
        self.snap_zones
            || self.workspaces
            || self.quick_switch
            || self.always_on_top
            || self.opacity
            || self.alt_drag
            || self.focus_border
            || self.multi_monitor
    }
}

/// 判断给定主开关与子功能集是否需要拉起 `Tools3000_WindowKit.exe`。
#[inline]
pub const fn has_any_active_feature(master_enabled: bool, features: &WindowKitFeatures) -> bool {
    master_enabled && features.any_enabled()
}

/// 将动作名（同时兼容 snake_case 与 camelCase）映射为 WindowKit 1..27 控制动作码。
pub fn resolve_action_code(action_name: &str) -> Option<usize> {
    let code = match action_name {
        "toggle_always_on_top" | "toggleAlwaysOnTop" => WK_ACTION_TOGGLE_ALWAYS_ON_TOP,
        "opacity_up" | "opacityUp" => WK_ACTION_OPACITY_UP,
        "opacity_down" | "opacityDown" => WK_ACTION_OPACITY_DOWN,
        "opacity_reset" | "opacityReset" => WK_ACTION_OPACITY_RESET,
        "move_next_zone" | "moveNextZone" => WK_ACTION_MOVE_NEXT_ZONE,
        "move_prev_zone" | "movePrevZone" => WK_ACTION_MOVE_PREV_ZONE,
        "move_zone_index" | "snapForegroundToZone" => WK_ACTION_MOVE_ZONE_INDEX,
        "restore_from_zone" | "restoreFromZone" => WK_ACTION_RESTORE_FROM_ZONE,
        "rescue_offscreen" | "gatherOffscreen" => WK_ACTION_RESCUE_OFFSCREEN,
        "move_next_monitor" | "moveNextMonitor" => WK_ACTION_MOVE_NEXT_MONITOR,
        "minimize_to_tray" | "minimizeToTray" => WK_ACTION_MINIMIZE_TO_TRAY,
        "restore_all_tray" | "restoreAllTray" => WK_ACTION_RESTORE_ALL_TRAY,
        "open_quick_switch" | "showQuickSwitch" | "openQuickSwitch" => WK_ACTION_OPEN_QUICK_SWITCH,
        "capture_workspace" | "captureWorkspace" => WK_ACTION_CAPTURE_WORKSPACE,
        "launch_workspace" | "launchWorkspace" => WK_ACTION_LAUNCH_WORKSPACE,
        "import_powertoys_zones" => WK_ACTION_IMPORT_POWERTOYS_ZONES,
        "query_monitors" => WK_ACTION_QUERY_MONITORS,
        "query_runtime_stats" => WK_ACTION_QUERY_RUNTIME_STATS,
        "show_zones_preview" | "showZoneOverlayPreview" => WK_ACTION_SHOW_ZONES_PREVIEW,
        "open_layout_editor" | "openLayoutEditor" | "open_layout_hub" | "openLayoutHub" => {
            WK_ACTION_OPEN_LAYOUT_EDITOR
        }
        "apply_layout_hotkey_digit" | "applyLayoutHotkeyDigit" => {
            WK_ACTION_APPLY_LAYOUT_HOTKEY_DIGIT
        }
        "start_workspace_capture" | "startWorkspaceCapture" => WK_ACTION_START_WORKSPACE_CAPTURE,
        "preview_border_style" | "previewBorderStyle" => WK_ACTION_PREVIEW_BORDER_STYLE,
        "open_layout_editor_direct" | "openLayoutEditorDirect" => {
            WK_ACTION_OPEN_LAYOUT_EDITOR_DIRECT
        }
        "apply_layout_by_id" | "applyLayoutById" => WK_ACTION_APPLY_LAYOUT_BY_ID,
        "open_workspace_hub" | "openWorkspaceHub" => WK_ACTION_OPEN_WORKSPACE_HUB,
        "launch_workspace_item" | "launchWorkspaceItem" => WK_ACTION_LAUNCH_WORKSPACE_ITEM,
        _ => return None,
    };
    Some(code)
}

/// 崩溃熔断裁决结果。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CrashRecoveryDecision {
    /// 允许在退避后重启。
    RestartAfterBackoff { attempt: u32, backoff_ms: u64 },
    /// 30s 滚动窗内意外退出 > 2 次，熔断器跳闸并保持降级停止自动重启。
    CircuitBreakerTripped { crashes_in_window: usize },
}

/// 30 秒滚动窗口崩溃熔断器（纯单调毫秒时间戳驱动，100% 离线确定性可测）。
#[derive(Debug, Clone)]
pub struct CrashCircuitBreaker {
    window_ms: u64,
    max_crashes: usize,
    recent_crashes_ms: VecDeque<u64>,
    tripped: bool,
    restart_count: u32,
}

impl Default for CrashCircuitBreaker {
    fn default() -> Self {
        Self::new(
            WINDOW_KIT_CRASH_WINDOW_SECS * 1000,
            WINDOW_KIT_MAX_CRASHES_IN_WINDOW,
        )
    }
}

impl CrashCircuitBreaker {
    pub fn new(window_ms: u64, max_crashes: usize) -> Self {
        Self {
            window_ms,
            max_crashes,
            recent_crashes_ms: VecDeque::new(),
            tripped: false,
            restart_count: 0,
        }
    }

    pub fn is_tripped(&self) -> bool {
        self.tripped
    }

    pub fn restart_count(&self) -> u32 {
        self.restart_count
    }

    pub fn reset(&mut self) {
        self.tripped = false;
        self.recent_crashes_ms.clear();
    }

    /// 记录一次子进程意外退出，并返回退避重启或熔断决策。
    pub fn record_unexpected_exit(&mut self, now_ms: u64) -> CrashRecoveryDecision {
        while let Some(&front) = self.recent_crashes_ms.front() {
            if now_ms.saturating_sub(front) > self.window_ms {
                self.recent_crashes_ms.pop_front();
            } else {
                break;
            }
        }
        self.recent_crashes_ms.push_back(now_ms);

        if self.recent_crashes_ms.len() > self.max_crashes {
            self.tripped = true;
            CrashRecoveryDecision::CircuitBreakerTripped {
                crashes_in_window: self.recent_crashes_ms.len(),
            }
        } else {
            self.restart_count += 1;
            let backoff_ms = if self.recent_crashes_ms.len() == 1 {
                WINDOW_KIT_RESTART_BACKOFF_FIRST_MS
            } else {
                WINDOW_KIT_RESTART_BACKOFF_SECOND_MS
            };
            CrashRecoveryDecision::RestartAfterBackoff {
                attempt: self.restart_count,
                backoff_ms,
            }
        }
    }
}

/// Win32 Job Object (`JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE`) 生命周期守卫。
/// 宿主进程退出或句柄关闭时，操作系统内核自动立即终止并回收关联子进程，杜绝孤儿进程。
pub struct JobObjectGuard {
    handle: HANDLE,
}

unsafe impl Send for JobObjectGuard {}
unsafe impl Sync for JobObjectGuard {}

impl JobObjectGuard {
    /// 创建匿名 Job Object 并强制启用 `JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE`。
    pub fn create_kill_on_close() -> Result<Self, String> {
        let handle = unsafe { CreateJobObjectW(None, None) }
            .map_err(|e| format!("CreateJobObjectW failed: {e}"))?;
        if handle.is_invalid() || handle.0.is_null() {
            return Err("CreateJobObjectW returned invalid handle".to_string());
        }

        let mut info = JOBOBJECT_EXTENDED_LIMIT_INFORMATION::default();
        info.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;

        let ok = unsafe {
            SetInformationJobObject(
                handle,
                JobObjectExtendedLimitInformation,
                &info as *const _ as *const core::ffi::c_void,
                std::mem::size_of::<JOBOBJECT_EXTENDED_LIMIT_INFORMATION>() as u32,
            )
            .is_ok()
        };
        if !ok {
            unsafe {
                let _ = CloseHandle(handle);
            }
            return Err("SetInformationJobObject(KILL_ON_JOB_CLOSE) failed".to_string());
        }
        Ok(Self { handle })
    }

    /// 将子进程句柄纳入当前 Job Object 管控。
    pub fn assign_process(&self, process_handle: HANDLE) -> Result<(), String> {
        unsafe { AssignProcessToJobObject(self.handle, process_handle) }
            .map_err(|e| format!("AssignProcessToJobObject failed: {e}"))
    }

    pub fn raw_handle(&self) -> HANDLE {
        self.handle
    }
}

impl Drop for JobObjectGuard {
    fn drop(&mut self) {
        if !self.handle.is_invalid() && !self.handle.0.is_null() {
            unsafe {
                let _ = CloseHandle(self.handle);
            }
            self.handle = HANDLE::default();
        }
    }
}

/// `WindowKitController` 对账后应执行的生命周期动作。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WindowKitDesiredAction {
    /// 保持零进程待机（默认关闭或全部子开关关闭）。
    StayStopped,
    /// 启动受管子进程并纳入 `KILL_ON_JOB_CLOSE` Job Object。
    LaunchManaged,
    /// 子进程已存活，热重载运行期配置。
    ReloadConfig,
    /// 优雅关闭子进程并回收。
    StopManaged,
    /// 熔断器已跳闸，保持降级不拉起。
    DegradedCircuitBreakerOpen,
}

/// WindowKit 控制器策略状态机（统筹默认全关、静音位、崩溃熔断与对账决策）。
pub struct WindowKitController {
    master_enabled: bool,
    features: WindowKitFeatures,
    process_alive: bool,
    muted_flags: AtomicU32,
    breaker: CrashCircuitBreaker,
}

impl Default for WindowKitController {
    fn default() -> Self {
        Self::new()
    }
}

impl WindowKitController {
    /// 出厂默认全关、0 进程零占用。
    pub fn new() -> Self {
        Self {
            master_enabled: false,
            features: WindowKitFeatures::default(),
            process_alive: false,
            muted_flags: AtomicU32::new(0),
            breaker: CrashCircuitBreaker::default(),
        }
    }

    #[inline]
    pub fn is_running_desired(&self) -> bool {
        has_any_active_feature(self.master_enabled, &self.features)
    }

    #[inline]
    pub fn is_circuit_breaker_tripped(&self) -> bool {
        self.breaker.is_tripped()
    }

    #[inline]
    pub fn muted_flags(&self) -> u32 {
        self.muted_flags.load(Ordering::Acquire)
    }

    /// 同步全屏/远控静音位（仅更新 bit 0/1，严格保留 bit 2 录制静音位）。
    pub fn sync_muted_flags(&self, fullscreen_muted: bool, remote_muted: bool) -> u32 {
        let mut set_mask = 0u32;
        if fullscreen_muted {
            set_mask |= WINDOW_KIT_MUTED_BIT_FULLSCREEN;
        }
        if remote_muted {
            set_mask |= WINDOW_KIT_MUTED_BIT_REMOTE;
        }
        self.update_muted_bits(
            WINDOW_KIT_MUTED_BIT_FULLSCREEN | WINDOW_KIT_MUTED_BIT_REMOTE,
            set_mask,
        )
    }

    /// 独立原子更新远控静音位（bit 1），保留全屏位与录制位。
    pub fn set_remote_muted(&self, remote_muted: bool) -> u32 {
        self.update_muted_bits(
            WINDOW_KIT_MUTED_BIT_REMOTE,
            if remote_muted {
                WINDOW_KIT_MUTED_BIT_REMOTE
            } else {
                0
            },
        )
    }

    /// 独立原子更新录制静音位（bit 2），防止录制 `Alt+左键` 时被 Alt-Drag 拖走窗口。
    pub fn set_recording_muted(&self, recording_muted: bool) -> u32 {
        self.update_muted_bits(
            WINDOW_KIT_MUTED_BIT_RECORDING,
            if recording_muted {
                WINDOW_KIT_MUTED_BIT_RECORDING
            } else {
                0
            },
        )
    }

    fn update_muted_bits(&self, clear_mask: u32, set_mask: u32) -> u32 {
        let mut cur = self.muted_flags.load(Ordering::Acquire);
        loop {
            let next = (cur & !clear_mask) | set_mask;
            match self
                .muted_flags
                .compare_exchange_weak(cur, next, Ordering::AcqRel, Ordering::Acquire)
            {
                Ok(_) => return next,
                Err(actual) => cur = actual,
            }
        }
    }

    /// 更新主开关与子功能配置并返回对账后的目标动作（用户显式更新允许复位熔断器）。
    pub fn update_policy(
        &mut self,
        master_enabled: bool,
        features: WindowKitFeatures,
        allow_reset_breaker: bool,
    ) -> WindowKitDesiredAction {
        self.master_enabled = master_enabled;
        self.features = features;
        if allow_reset_breaker {
            self.breaker.reset();
        }
        self.reconcile_desired_action()
    }

    /// 报告子进程当前存活状态。
    pub fn set_process_alive(&mut self, alive: bool) {
        self.process_alive = alive;
    }

    /// 根据期望运行态、存活态与熔断器计算下一步生命周期动作。
    pub fn reconcile_desired_action(&self) -> WindowKitDesiredAction {
        if !self.is_running_desired() {
            return if self.process_alive {
                WindowKitDesiredAction::StopManaged
            } else {
                WindowKitDesiredAction::StayStopped
            };
        }
        if self.breaker.is_tripped() {
            return WindowKitDesiredAction::DegradedCircuitBreakerOpen;
        }
        if self.process_alive {
            WindowKitDesiredAction::ReloadConfig
        } else {
            WindowKitDesiredAction::LaunchManaged
        }
    }

    /// 从 `t3k-config::ConfigStore` 同步 `/windowManager` 主开关与 8 个子开关状态并返回对账动作。
    pub fn sync_from_config(&mut self, store: &ConfigStore) -> WindowKitDesiredAction {
        let master = store
            .get_value("/plugins/window_manager/enabled")
            .and_then(|v| v.as_bool())
            .or_else(|| {
                store
                    .get_value("/windowManager/enabled")
                    .and_then(|v| v.as_bool())
            })
            .unwrap_or(false);

        let read_feat = |name: &str| -> bool {
            store
                .get_value(&format!("/windowManager/settings/features/{name}"))
                .or_else(|| store.get_value(&format!("/windowManager/features/{name}")))
                .and_then(|v| v.as_bool())
                .unwrap_or(false)
        };

        let features = WindowKitFeatures {
            snap_zones: read_feat("snapZones"),
            workspaces: read_feat("workspaces"),
            quick_switch: read_feat("quickSwitch"),
            always_on_top: read_feat("alwaysOnTop"),
            opacity: read_feat("opacity"),
            alt_drag: read_feat("altDrag"),
            focus_border: read_feat("focusBorder"),
            multi_monitor: read_feat("multiMonitor"),
        };

        self.update_policy(master, features, true)
    }

    /// 结合 `t3k-system::ProcessShutdownCoordinator` 处理受管子进程意外退出事件。
    pub fn on_unexpected_exit_with_coordinator(
        &mut self,
        now_ms: u64,
        shutdown_coord: &ProcessShutdownCoordinator,
    ) -> Option<CrashRecoveryDecision> {
        self.on_unexpected_process_exit(now_ms, shutdown_coord.is_os_shutdown_in_progress())
    }

    /// 处理受管子进程意外退出事件（OS 关机进行中时抑制崩溃恢复）。
    pub fn on_unexpected_process_exit(
        &mut self,
        now_ms: u64,
        os_shutdown_in_progress: bool,
    ) -> Option<CrashRecoveryDecision> {
        self.process_alive = false;
        if os_shutdown_in_progress || !self.is_running_desired() {
            return None;
        }
        Some(self.breaker.record_unexpected_exit(now_ms))
    }

    pub fn crash_window_duration() -> Duration {
        Duration::from_secs(WINDOW_KIT_CRASH_WINDOW_SECS)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn default_off_zero_process_and_crash_circuit_breaker_trips_after_more_than_two_exits_in_30s() {
        let mut ctrl = WindowKitController::new();
        assert!(!ctrl.is_running_desired());
        assert_eq!(ctrl.reconcile_desired_action(), WindowKitDesiredAction::StayStopped);

        // 仅打开主开关但 8 个子功能全关 -> 依然 0 进程
        assert_eq!(
            ctrl.update_policy(true, WindowKitFeatures::default(), true),
            WindowKitDesiredAction::StayStopped
        );

        // 开启任意 1 个子功能 -> 决定启动
        let feats = WindowKitFeatures {
            snap_zones: true,
            ..Default::default()
        };
        assert_eq!(
            ctrl.update_policy(true, feats, true),
            WindowKitDesiredAction::LaunchManaged
        );
        ctrl.set_process_alive(true);
        assert_eq!(
            ctrl.reconcile_desired_action(),
            WindowKitDesiredAction::ReloadConfig
        );

        // 30 秒内连续意外退出 3 次（> 2 次）触发熔断
        assert_eq!(
            ctrl.on_unexpected_process_exit(10_000, false),
            Some(CrashRecoveryDecision::RestartAfterBackoff {
                attempt: 1,
                backoff_ms: 1000
            })
        );
        assert_eq!(
            ctrl.on_unexpected_process_exit(20_000, false),
            Some(CrashRecoveryDecision::RestartAfterBackoff {
                attempt: 2,
                backoff_ms: 3000
            })
        );
        assert_eq!(
            ctrl.on_unexpected_process_exit(35_000, false),
            Some(CrashRecoveryDecision::CircuitBreakerTripped {
                crashes_in_window: 3
            })
        );
        assert!(ctrl.is_circuit_breaker_tripped());
        assert_eq!(
            ctrl.reconcile_desired_action(),
            WindowKitDesiredAction::DegradedCircuitBreakerOpen
        );

        // 显式关闭后立即 Stop/StayStopped；再次配置更新可重置熔断器
        assert_eq!(
            ctrl.update_policy(false, feats, true),
            WindowKitDesiredAction::StayStopped
        );
        assert!(!ctrl.is_circuit_breaker_tripped());
    }

    #[test]
    fn muted_flags_are_orthogonal_and_job_object_kill_on_close_succeeds() {
        let ctrl = WindowKitController::new();
        assert_eq!(ctrl.set_recording_muted(true), WINDOW_KIT_MUTED_BIT_RECORDING);
        // 更新全屏+远控不得覆写 bit 2 录制位
        let flags = ctrl.sync_muted_flags(true, false);
        assert_eq!(
            flags,
            WINDOW_KIT_MUTED_BIT_FULLSCREEN | WINDOW_KIT_MUTED_BIT_RECORDING
        );
        let flags2 = ctrl.set_remote_muted(true);
        assert_eq!(
            flags2,
            WINDOW_KIT_MUTED_BIT_FULLSCREEN
                | WINDOW_KIT_MUTED_BIT_REMOTE
                | WINDOW_KIT_MUTED_BIT_RECORDING
        );

        assert_eq!(
            resolve_action_code("toggle_always_on_top"),
            Some(WK_ACTION_TOGGLE_ALWAYS_ON_TOP)
        );
        assert_eq!(
            resolve_action_code("openWorkspaceHub"),
            Some(WK_ACTION_OPEN_WORKSPACE_HUB)
        );
        assert_eq!(resolve_action_code("unknown_action"), None);

        // 实机创建 Win32 Job Object 并验证 KILL_ON_JOB_CLOSE 设置成功
        let job = JobObjectGuard::create_kill_on_close().expect("Job Object creation must succeed");
        assert!(!job.raw_handle().is_invalid());
    }

    #[test]
    fn sync_from_config_and_os_shutdown_suppresses_crash_recovery() {
        let store = ConfigStore::new();
        let mut ctrl = WindowKitController::new();
        assert_eq!(ctrl.sync_from_config(&store), WindowKitDesiredAction::StayStopped);

        store
            .set_value("/windowManager/enabled", serde_json::json!(true))
            .unwrap();
        store
            .set_value(
                "/windowManager/settings/features/quickSwitch",
                serde_json::json!(true),
            )
            .unwrap();
        assert_eq!(
            ctrl.sync_from_config(&store),
            WindowKitDesiredAction::LaunchManaged
        );
        ctrl.set_process_alive(true);

        // OS 关机期间子进程退出绝不触发崩溃重启或熔断计数
        let coord = ProcessShutdownCoordinator::new();
        coord.on_query_end_session();
        assert_eq!(ctrl.on_unexpected_exit_with_coordinator(1000, &coord), None);
        assert!(!ctrl.is_circuit_breaker_tripped());
    }
}

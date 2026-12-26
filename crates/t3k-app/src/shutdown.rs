//! `0x280` 两阶段 OS 关机协议控制器 (`shutdown.rs`)。
//!
//! 严格封装 `t3k-system::ProcessShutdownCoordinator`：
//! 1. 启动即配置 `SetProcessShutdownParameters(0x280, SHUTDOWN_NORETRY)`，确保域 1 主宿主晚于
//!    域 2/3 子 UI 进程 (`0x300`) 退场，为子进程提供干净收尾窗口；
//! 2. `WM_QUERYENDSESSION` -> `QueryPending`；`WM_ENDSESSION(FALSE)` 无损恢复 `Running`；
//!    `WM_ENDSESSION(TRUE)` 触发幂等 `<300ms` 快车道；
//! 3. OS 关机态强制跳过网络云备份与 SCM 搜索服务停止轮询，绝不阻塞 Windows 关机画面。

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use t3k_logging::{flush_global_logger, t3k_info};
use t3k_system::{
    FastShutdownCallbacks, FastShutdownReport, ProcessShutdownCoordinator, ShutdownState,
};

use crate::constants::{
    FAST_SHUTDOWN_WATCHDOG_MS, SHUTDOWN_LEVEL_CHILD_UI, SHUTDOWN_LEVEL_HOST,
};

/// 宿主进程两阶段关机协议控制器（线程安全，供消息循环与组合根共享）。
pub struct HostShutdownController {
    coordinator: Arc<ProcessShutdownCoordinator>,
    priority_applied: AtomicBool,
    manual_quit_requested: AtomicBool,
}

impl Default for HostShutdownController {
    fn default() -> Self {
        Self::new()
    }
}

impl HostShutdownController {
    pub fn new() -> Self {
        Self {
            coordinator: Arc::new(ProcessShutdownCoordinator::new()),
            priority_applied: AtomicBool::new(false),
            manual_quit_requested: AtomicBool::new(false),
        }
    }

    /// 共享底层 `ProcessShutdownCoordinator`（供 `WindowKitController` 等组件感知 OS 关机态）。
    pub fn coordinator(&self) -> Arc<ProcessShutdownCoordinator> {
        Arc::clone(&self.coordinator)
    }

    /// 注册主宿主 `0x280` 关机层级优先级（幂等调用，始终严格晚于 UI 子进程 `0x300`）。
    pub fn register_host_shutdown_priority(&self) -> bool {
        const { assert!(SHUTDOWN_LEVEL_HOST < SHUTDOWN_LEVEL_CHILD_UI) };
        let ok = ProcessShutdownCoordinator::apply_process_shutdown_priority(SHUTDOWN_LEVEL_HOST);
        self.priority_applied.store(ok, Ordering::Release);
        ok
    }

    /// 返回是否已成功应用 `0x280` 关机优先级。
    pub fn is_priority_applied(&self) -> bool {
        self.priority_applied.load(Ordering::Acquire)
    }

    /// 登记模块或子系统的本地原子快速刷盘回调（供 `<300ms` 快车道自动调用）。
    pub fn register_fast_flush<F>(&self, name: impl Into<String>, callback: F)
    where
        F: Fn() + Send + Sync + 'static,
    {
        self.coordinator.register_fast_flush_callback(name, callback);
    }

    /// 阶段 1：`WM_QUERYENDSESSION` 立即放行（返回 `true` 对应 `TRUE`），切入 `QueryPending`。
    pub fn on_query_end_session(&self) -> bool {
        self.coordinator.on_query_end_session();
        t3k_info!("收到系统关机预查询 (WM_QUERYENDSESSION)，进入 QueryPending 阶段");
        true
    }

    /// 阶段 2：`WM_ENDSESSION(ending, flags)`。
    /// - `ending = false`：用户取消关机，从 `QueryPending` 恢复至 `Running`，返回 `None`；
    /// - `ending = true`：执行幂等 `<300ms` 快车道并返回执行报告。
    pub fn on_end_session(
        &self,
        ending: bool,
        flags: u32,
        callbacks: FastShutdownCallbacks,
    ) -> Option<FastShutdownReport> {
        self.coordinator.on_end_session(ending, flags);
        if !ending {
            t3k_info!("系统关机已取消 (WM_ENDSESSION=FALSE)，恢复 Running 状态");
            return None;
        }
        Some(self.execute_fast_shutdown(callbacks, FAST_SHUTDOWN_WATCHDOG_MS))
    }

    /// 执行幂等 `<300ms` 极速关机快车道（默认附加日志刷盘并严格跳过云备份与 SCM 停服）。
    pub fn execute_fast_shutdown(
        &self,
        mut callbacks: FastShutdownCallbacks,
        watchdog_ms: u32,
    ) -> FastShutdownReport {
        if callbacks.finalize_clean_marker_and_logs.is_none() {
            callbacks.finalize_clean_marker_and_logs = Some(Box::new(|| {
                flush_global_logger();
            }));
        }
        self.coordinator
            .execute_fast_shutdown(callbacks, watchdog_ms)
    }

    /// 标记手动退出请求（由托盘退出或 `--quit` 触发）。
    pub fn request_manual_quit(&self) {
        self.manual_quit_requested.store(true, Ordering::Release);
    }

    pub fn is_manual_quit_requested(&self) -> bool {
        self.manual_quit_requested.load(Ordering::Acquire)
    }

    pub fn state(&self) -> ShutdownState {
        self.coordinator.state()
    }

    pub fn is_os_shutdown_in_progress(&self) -> bool {
        self.coordinator.is_os_shutdown_in_progress()
    }

    /// 单一事实源策略：是否应跳过网络云备份。
    pub fn should_skip_cloud_backup(&self) -> bool {
        ProcessShutdownCoordinator::should_skip_cloud_backup_on_exit(
            self.is_os_shutdown_in_progress(),
        )
    }

    /// 单一事实源策略：是否应跳过 SCM 搜索服务停止轮询。
    pub fn should_skip_scm_service_stop(&self) -> bool {
        ProcessShutdownCoordinator::should_skip_scm_service_stop_on_exit(
            self.is_os_shutdown_in_progress(),
        )
    }
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::AtomicUsize;

    use super::*;

    #[test]
    fn two_phase_shutdown_supports_cancel_and_fast_lane_under_300ms() {
        let ctrl = HostShutdownController::new();
        assert_eq!(ctrl.state(), ShutdownState::Running);
        assert!(!ctrl.should_skip_cloud_backup());
        assert!(!ctrl.should_skip_scm_service_stop());

        // 阶段 1 -> 用户取消关机 -> 完整恢复 Running
        assert!(ctrl.on_query_end_session());
        assert_eq!(ctrl.state(), ShutdownState::QueryPending);
        assert!(ctrl.should_skip_cloud_backup());
        assert!(ctrl.should_skip_scm_service_stop());

        let cancelled = ctrl.on_end_session(false, 0, FastShutdownCallbacks::default());
        assert!(cancelled.is_none());
        assert_eq!(ctrl.state(), ShutdownState::Running);
        assert!(!ctrl.should_skip_cloud_backup());

        // 真正关机：登记快速刷盘槽并拦截 terminate_fn 做确定性验证
        let flush_hits = Arc::new(AtomicUsize::new(0));
        let terminate_hits = Arc::new(AtomicUsize::new(0));
        let flush_clone = Arc::clone(&flush_hits);
        ctrl.register_fast_flush("config_test", move || {
            flush_clone.fetch_add(1, Ordering::SeqCst);
        });

        let term_clone = Arc::clone(&terminate_hits);
        assert!(ctrl.on_query_end_session());
        let report = ctrl
            .on_end_session(
                true,
                0x0000_0001,
                FastShutdownCallbacks {
                    detach_hooks_and_shell: Some(Box::new(|| {})),
                    flush_local_state: Some(Box::new(|| {})),
                    finalize_clean_marker_and_logs: Some(Box::new(|| {})),
                    terminate_fn: Some(Arc::new(move |_code| {
                        term_clone.fetch_add(1, Ordering::SeqCst);
                    })),
                },
            )
            .expect("ending=true must run fast shutdown");

        assert!(report.executed);
        assert!(report.within_budget);
        assert!(!report.terminated_by_watchdog);
        assert_eq!(flush_hits.load(Ordering::SeqCst), 1);
        assert_eq!(terminate_hits.load(Ordering::SeqCst), 1);
        assert_eq!(ctrl.state(), ShutdownState::FastShutdownExecuting);

        // 幂等验证：二次调用不再重复执行
        let second = ctrl.execute_fast_shutdown(FastShutdownCallbacks::default(), 1500);
        assert!(!second.executed);
    }

    #[test]
    fn host_shutdown_priority_0x280_is_below_child_ui_0x300() {
        const { assert!(SHUTDOWN_LEVEL_HOST == 0x280) };
        const { assert!(SHUTDOWN_LEVEL_CHILD_UI == 0x300) };
        const { assert!(SHUTDOWN_LEVEL_HOST < SHUTDOWN_LEVEL_CHILD_UI) };
    }
}

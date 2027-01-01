//! 两阶段 OS 关机握手协调状态机与 `<300ms` 极速关机快车道。
//!
//! 严格对照原 C++ `src/core/utils/ProcessShutdownCoordinator.h/.cpp`：
//! 1. 关机分层次序：主控宿主 `0x280` 晚于子 UI 进程 `0x300` 退出，强制附带 `SHUTDOWN_NORETRY`；
//! 2. 两阶段无锁原子状态机：`Running -> QueryPending -> FastShutdownExecuting`，支持用户取消关机
//!    (`WM_ENDSESSION(FALSE)`) 完整恢复至 `Running`；
//! 3. 幂等 `<300ms` 快车道 + 1500ms 硬超时看门狗线程 + 依赖倒置插件快速刷盘注册槽 + panic 隔离；
//! 4. OS 关机策略单一事实源：系统关机/注销强制跳过网络云备份与 SCM 服务停止轮询。

use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU8, Ordering};
use std::sync::{Arc, Condvar, Mutex};
use std::thread;
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};

use crate::constants::{
    CHILD_UI_SHUTDOWN_LEVEL, DEFAULT_SHUTDOWN_WATCHDOG_MS, FAST_SHUTDOWN_TARGET_BUDGET_MS,
    HOST_SHUTDOWN_LEVEL,
};

/// 进程级 OS 关机握手状态机。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[repr(u8)]
pub enum ShutdownState {
    Running = 0,
    QueryPending = 1,
    FastShutdownExecuting = 2,
}

impl ShutdownState {
    #[inline]
    pub const fn from_u8(raw: u8) -> Self {
        match raw {
            1 => Self::QueryPending,
            2 => Self::FastShutdownExecuting,
            _ => Self::Running,
        }
    }
}

type VoidCallback = Box<dyn FnOnce() + Send>;
type TerminateCallback = Arc<dyn Fn(u32) + Send + Sync>;

/// 极速关机快车道分阶段回调集合（每段独立 panic 隔离，绝不因某段异常卡死关机）。
#[derive(Default)]
pub struct FastShutdownCallbacks {
    /// 阶段 1：原子摘除低级键鼠钩子、WinEventHook、热键、托盘图标与后台定时器。
    pub detach_hooks_and_shell: Option<VoidCallback>,
    /// 阶段 2：本地原子刷盘（配置与统计，随后自动执行全部已登记插件快速刷盘槽）。
    pub flush_local_state: Option<VoidCallback>,
    /// 阶段 3：写入干净关机哨兵并刷盘日志缓冲。
    pub finalize_clean_marker_and_logs: Option<VoidCallback>,
    /// 阶段 4：进程终结函数（为 `None` 时默认调用 `TerminateProcess`；单测可注入观察）。
    pub terminate_fn: Option<TerminateCallback>,
}

/// 极速关机快车道执行回执（供诊断观测与 `<300ms` 预算单测断言）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct FastShutdownReport {
    pub executed: bool,
    pub elapsed_ms: u64,
    pub within_budget: bool,
    pub terminated_by_watchdog: bool,
}

struct RegisteredFlushEntry {
    name: String,
    callback: Arc<dyn Fn() + Send + Sync>,
}

/// 两阶段 OS 关机协调器。
pub struct ProcessShutdownCoordinator {
    state: AtomicU8,
    fast_shutdown_gate: AtomicBool,
    fast_shutdown_completed: AtomicBool,
    last_end_session_flags: AtomicU32,
    flush_callbacks: Mutex<Vec<RegisteredFlushEntry>>,
}

impl Default for ProcessShutdownCoordinator {
    fn default() -> Self {
        Self::new()
    }
}

impl ProcessShutdownCoordinator {
    pub const HOST_LEVEL: u32 = HOST_SHUTDOWN_LEVEL;
    pub const CHILD_UI_LEVEL: u32 = CHILD_UI_SHUTDOWN_LEVEL;
    pub const DEFAULT_WATCHDOG_MS: u32 = DEFAULT_SHUTDOWN_WATCHDOG_MS;

    pub const fn new() -> Self {
        Self {
            state: AtomicU8::new(ShutdownState::Running as u8),
            fast_shutdown_gate: AtomicBool::new(false),
            fast_shutdown_completed: AtomicBool::new(false),
            last_end_session_flags: AtomicU32::new(0),
            flush_callbacks: Mutex::new(Vec::new()),
        }
    }

    /// 配置本进程 Windows 关机层级优先级（强制附带 `SHUTDOWN_NORETRY = 0x0000_0001`）。
    pub fn apply_process_shutdown_priority(level: u32) -> bool {
        #[cfg(windows)]
        {
            use windows::Win32::System::Threading::SetProcessShutdownParameters;
            const SHUTDOWN_NORETRY_FLAG: u32 = 0x0000_0001;
            // SAFETY: SetProcessShutdownParameters 为标准进程关机次序配置 API。
            unsafe { SetProcessShutdownParameters(level, SHUTDOWN_NORETRY_FLAG) }.is_ok()
        }
        #[cfg(not(windows))]
        {
            let _ = level;
            true
        }
    }

    /// 纯策略：OS 关机/注销时强制跳过网络云备份，手动退出保持完整备份语义。
    #[inline]
    pub const fn should_skip_cloud_backup_on_exit(os_shutdown: bool) -> bool {
        os_shutdown
    }

    /// 纯策略：OS 关机/注销时跳过主进程对 SCM 搜索服务的同步停止与轮询。
    #[inline]
    pub const fn should_skip_scm_service_stop_on_exit(os_shutdown: bool) -> bool {
        os_shutdown
    }

    /// 阶段一握手：收到 `WM_QUERYENDSESSION`，原子从 `Running` 切至 `QueryPending`。
    pub fn on_query_end_session(&self) {
        let _ = self.state.compare_exchange(
            ShutdownState::Running as u8,
            ShutdownState::QueryPending as u8,
            Ordering::AcqRel,
            Ordering::Acquire,
        );
    }

    /// 阶段二握手：收到 `WM_ENDSESSION(ending, flags)`。
    /// - `ending = true`：进入不可逆 `FastShutdownExecuting`；
    /// - `ending = false`：用户取消关机，仅当尚未进入不可逆停机态时安全恢复回 `Running`。
    pub fn on_end_session(&self, ending: bool, flags: u32) {
        self.last_end_session_flags.store(flags, Ordering::Release);
        if ending {
            self.state.store(
                ShutdownState::FastShutdownExecuting as u8,
                Ordering::Release,
            );
            return;
        }
        let _ = self.state.compare_exchange(
            ShutdownState::QueryPending as u8,
            ShutdownState::Running as u8,
            Ordering::AcqRel,
            Ordering::Acquire,
        );
    }

    #[inline]
    pub fn state(&self) -> ShutdownState {
        ShutdownState::from_u8(self.state.load(Ordering::Acquire))
    }

    #[inline]
    pub fn is_os_shutdown_in_progress(&self) -> bool {
        self.state() != ShutdownState::Running
    }

    #[inline]
    pub fn is_fast_shutdown_completed(&self) -> bool {
        self.fast_shutdown_completed.load(Ordering::Acquire)
    }

    #[inline]
    pub fn last_end_session_flags(&self) -> u32 {
        self.last_end_session_flags.load(Ordering::Acquire)
    }

    /// 依赖倒置注册槽：供业务模块挂载低风险本地原子刷盘回调（同名覆盖）。
    pub fn register_fast_flush_callback<F>(&self, name: impl Into<String>, callback: F)
    where
        F: Fn() + Send + Sync + 'static,
    {
        let name = name.into();
        if name.is_empty() {
            return;
        }
        let cb: Arc<dyn Fn() + Send + Sync> = Arc::new(callback);
        let mut list = match self.flush_callbacks.lock() {
            Ok(g) => g,
            Err(p) => p.into_inner(),
        };
        if let Some(existing) = list.iter_mut().find(|e| e.name == name) {
            existing.callback = cb;
        } else {
            list.push(RegisteredFlushEntry { name, callback: cb });
        }
    }

    /// 注销指定名称的快速刷盘回调。
    pub fn unregister_fast_flush_callback(&self, name: &str) {
        if name.is_empty() {
            return;
        }
        let mut list = match self.flush_callbacks.lock() {
            Ok(g) => g,
            Err(p) => p.into_inner(),
        };
        list.retain(|e| e.name != name);
    }

    /// 按注册顺序无 panic 调用全部已登记的本地快速刷盘回调。
    pub fn invoke_registered_fast_flush_callbacks(&self) {
        let snapshot: Vec<Arc<dyn Fn() + Send + Sync>> = {
            let list = match self.flush_callbacks.lock() {
                Ok(g) => g,
                Err(p) => p.into_inner(),
            };
            list.iter().map(|e| Arc::clone(&e.callback)).collect()
        };
        for cb in snapshot {
            let _ = catch_unwind(AssertUnwindSafe(|| cb()));
        }
    }

    /// 执行幂等 `<300ms` 极速关机快车道（附硬超时看门狗线程）。
    /// 并发或重复调用时仅放行首次触发，后续调用直接返回 `executed = false`。
    pub fn execute_fast_shutdown(
        &self,
        cbs: FastShutdownCallbacks,
        watchdog_ms: u32,
    ) -> FastShutdownReport {
        if self.fast_shutdown_gate.swap(true, Ordering::AcqRel) {
            return FastShutdownReport {
                executed: false,
                elapsed_ms: 0,
                within_budget: true,
                terminated_by_watchdog: false,
            };
        }

        let started = Instant::now();
        self.state.store(
            ShutdownState::FastShutdownExecuting as u8,
            Ordering::Release,
        );

        let has_custom_terminate = cbs.terminate_fn.is_some();
        let terminate_fn: TerminateCallback = cbs
            .terminate_fn
            .unwrap_or_else(|| Arc::new(default_terminate_current_process));

        let watchdog_state = Arc::new((
            Mutex::new(false),
            Condvar::new(),
            AtomicBool::new(false),
            AtomicBool::new(false),
        ));
        let effective_timeout_ms = u64::from(watchdog_ms.max(1));

        let wd_state = Arc::clone(&watchdog_state);
        let wd_term = Arc::clone(&terminate_fn);
        let watchdog_handle = thread::Builder::new()
            .name("t3k-shutdown-wd".to_string())
            .spawn(move || {
                let (m, cv, fired, by_wd) = &*wd_state;
                let guard = match m.lock() {
                    Ok(g) => g,
                    Err(p) => p.into_inner(),
                };
                let (guard, _) = cv
                    .wait_timeout_while(guard, Duration::from_millis(effective_timeout_ms), |c| {
                        !*c
                    })
                    .unwrap_or_else(|e| e.into_inner());
                let cancelled = *guard;
                drop(guard);
                if !cancelled && !fired.swap(true, Ordering::AcqRel) {
                    by_wd.store(true, Ordering::Release);
                    let _ = catch_unwind(AssertUnwindSafe(|| wd_term(0)));
                }
            })
            .ok();

        // 步骤 1：极速摘除底层钩子、热键与壳层组件
        if let Some(f) = cbs.detach_hooks_and_shell {
            let _ = catch_unwind(AssertUnwindSafe(f));
        }

        // 步骤 2：本地原子刷盘（核心 + 全部插件注册槽）
        if let Some(f) = cbs.flush_local_state {
            let _ = catch_unwind(AssertUnwindSafe(f));
        }
        self.invoke_registered_fast_flush_callbacks();

        // 步骤 3：标记干净关机哨兵并刷盘日志缓冲
        if let Some(f) = cbs.finalize_clean_marker_and_logs {
            let _ = catch_unwind(AssertUnwindSafe(f));
        }
        self.fast_shutdown_completed.store(true, Ordering::Release);

        // 取消看门狗并执行唯一一次终结调用
        {
            let mut cancelled = match watchdog_state.0.lock() {
                Ok(g) => g,
                Err(p) => p.into_inner(),
            };
            *cancelled = true;
            watchdog_state.1.notify_all();
        }
        if !watchdog_state.2.swap(true, Ordering::AcqRel) {
            let _ = catch_unwind(AssertUnwindSafe(|| terminate_fn(0)));
        }

        if has_custom_terminate && let Some(handle) = watchdog_handle {
            let _ = handle.join();
        }

        let elapsed_ms = started.elapsed().as_millis() as u64;
        FastShutdownReport {
            executed: true,
            elapsed_ms,
            within_budget: elapsed_ms < FAST_SHUTDOWN_TARGET_BUDGET_MS,
            terminated_by_watchdog: watchdog_state.3.load(Ordering::Acquire),
        }
    }

    /// 供测试复位状态机与幂等门控。
    pub fn reset_for_test(&self) {
        self.state
            .store(ShutdownState::Running as u8, Ordering::Release);
        self.fast_shutdown_gate.store(false, Ordering::Release);
        self.fast_shutdown_completed.store(false, Ordering::Release);
        self.last_end_session_flags.store(0, Ordering::Release);
    }
}

fn default_terminate_current_process(exit_code: u32) {
    #[cfg(windows)]
    {
        use windows::Win32::System::Threading::{GetCurrentProcess, TerminateProcess};
        // SAFETY: 仅在真实 OS 关机快车道收尾完成所有刷盘后终结当前进程。
        unsafe {
            let _ = TerminateProcess(GetCurrentProcess(), exit_code);
        }
    }
    #[cfg(not(windows))]
    {
        std::process::exit(exit_code as i32);
    }
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::{AtomicUsize, Ordering};

    use super::*;

    #[test]
    fn two_phase_handshake_supports_cancel_recovery_and_irreversible_fast_shutdown() {
        let coord = ProcessShutdownCoordinator::new();
        assert_eq!(coord.state(), ShutdownState::Running);
        assert!(!coord.is_os_shutdown_in_progress());

        // 阶段一：WM_QUERYENDSESSION
        coord.on_query_end_session();
        assert_eq!(coord.state(), ShutdownState::QueryPending);
        assert!(coord.is_os_shutdown_in_progress());

        // 用户取消关机：WM_ENDSESSION(FALSE) -> 恢复 Running
        coord.on_end_session(false, 0);
        assert_eq!(coord.state(), ShutdownState::Running);
        assert!(!coord.is_os_shutdown_in_progress());

        // 再次关机并确认：WM_ENDSESSION(TRUE) -> 不可逆 FastShutdownExecuting
        coord.on_query_end_session();
        coord.on_end_session(true, 0x8000_0000);
        assert_eq!(coord.state(), ShutdownState::FastShutdownExecuting);
        assert_eq!(coord.last_end_session_flags(), 0x8000_0000);

        // 进入不可逆态后即使再收到 FALSE 也不得回退 Running
        coord.on_end_session(false, 0);
        assert_eq!(coord.state(), ShutdownState::FastShutdownExecuting);
    }

    #[test]
    fn fast_shutdown_executes_ordered_stages_under_300ms_and_is_idempotent() {
        let coord = ProcessShutdownCoordinator::new();
        let order = Arc::new(Mutex::new(Vec::<&'static str>::new()));

        let o_plugin = Arc::clone(&order);
        coord.register_fast_flush_callback("pin_store", move || {
            o_plugin.lock().unwrap().push("plugin_flush");
        });

        let term_count = Arc::new(AtomicUsize::new(0));
        let o1 = Arc::clone(&order);
        let o2 = Arc::clone(&order);
        let o3 = Arc::clone(&order);
        let tc = Arc::clone(&term_count);

        let report = coord.execute_fast_shutdown(
            FastShutdownCallbacks {
                detach_hooks_and_shell: Some(Box::new(move || {
                    o1.lock().unwrap().push("detach");
                })),
                flush_local_state: Some(Box::new(move || {
                    o2.lock().unwrap().push("core_flush");
                })),
                finalize_clean_marker_and_logs: Some(Box::new(move || {
                    o3.lock().unwrap().push("clean_marker_logs");
                })),
                terminate_fn: Some(Arc::new(move |_| {
                    tc.fetch_add(1, Ordering::SeqCst);
                })),
            },
            ProcessShutdownCoordinator::DEFAULT_WATCHDOG_MS,
        );

        assert!(report.executed);
        assert!(report.within_budget, "elapsed_ms={}", report.elapsed_ms);
        assert!(!report.terminated_by_watchdog);
        assert!(coord.is_fast_shutdown_completed());
        assert_eq!(term_count.load(Ordering::SeqCst), 1);
        assert_eq!(
            *order.lock().unwrap(),
            vec!["detach", "core_flush", "plugin_flush", "clean_marker_logs"]
        );

        // 幂等二次触发必须被门控拦下
        let second = coord.execute_fast_shutdown(FastShutdownCallbacks::default(), 500);
        assert!(!second.executed);
    }

    #[test]
    fn watchdog_triggers_termination_when_stage_stalls() {
        let coord = ProcessShutdownCoordinator::new();
        let fired = Arc::new(AtomicUsize::new(0));
        let f_c = Arc::clone(&fired);

        let report = coord.execute_fast_shutdown(
            FastShutdownCallbacks {
                detach_hooks_and_shell: Some(Box::new(|| {
                    thread::sleep(Duration::from_millis(80));
                })),
                terminate_fn: Some(Arc::new(move |_| {
                    f_c.fetch_add(1, Ordering::SeqCst);
                })),
                ..FastShutdownCallbacks::default()
            },
            20,
        );

        assert!(report.executed);
        assert!(report.terminated_by_watchdog);
        assert_eq!(fired.load(Ordering::SeqCst), 1);
    }

    #[test]
    fn host_priority_constant_and_exit_skip_policies() {
        assert_eq!(ProcessShutdownCoordinator::HOST_LEVEL, 0x280);
        assert_eq!(ProcessShutdownCoordinator::CHILD_UI_LEVEL, 0x300);
        assert!(ProcessShutdownCoordinator::should_skip_cloud_backup_on_exit(true));
        assert!(!ProcessShutdownCoordinator::should_skip_cloud_backup_on_exit(false));
        assert!(ProcessShutdownCoordinator::should_skip_scm_service_stop_on_exit(true));
        assert!(!ProcessShutdownCoordinator::should_skip_scm_service_stop_on_exit(false));
    }
}

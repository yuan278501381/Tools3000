//! GPUI 独立宿主假死探活自愈纯策略与 Win32 两阶段无阻塞探活 (`HungHostRecoveryPolicy`)。
//!
//! 100% 移植 `src/ui/HungHostRecoveryPolicy.h`（Issue `#326` 补强 A）：
//! 1. 仅对交互式窗口显隐白名单指令 (`"show"` / `"toggle"` / `"focusSearch"`) 执行探活；
//! 2. 维护 3000ms 建连启动宽限期与 15000ms 自愈冷却节流防风暴；
//! 3. 两阶段零阻塞实锤探活：
//!    - 阶段 1：0ms 纯内核态 `IsHungAppWindow(hwnd)` 快检（避开子窗、拥有弹窗与 IME 隐形窗）；
//!    - 阶段 2：仅当阶段 1 返回 TRUE 时，追加 `SendMessageTimeoutW(WM_NULL, SMTO_ABORTIFHUNG | SMTO_BLOCK, 150ms)`
//!      二次实锤，杜绝误杀刚恢复响应或正在销毁的窗口。

use serde::{Deserialize, Serialize};
use windows::Win32::Foundation::{
    ERROR_SUCCESS, ERROR_TIMEOUT, GetLastError, HWND, LPARAM, SetLastError, WPARAM,
};
use windows::core::BOOL;
use windows::Win32::UI::WindowsAndMessaging::{
    EnumWindows, GW_OWNER, GWL_STYLE, GetClassNameW, GetParent, GetWindow, GetWindowLongPtrW,
    GetWindowThreadProcessId, IsHungAppWindow, IsWindow, SMTO_ABORTIFHUNG, SMTO_BLOCK,
    SendMessageTimeoutW, WM_NULL, WS_CHILD,
};

/// 建连后默认启动宽限期（毫秒）：防止冷启动阶段误判假死。
pub const STARTUP_GRACE_MS: u64 = 3_000;
/// 默认假死自愈冷却期（毫秒）：15 秒最多回收重启 1 次，杜绝崩溃风暴。
pub const RECOVERY_COOLDOWN_MS: u64 = 15_000;
/// 阶段 2 `SendMessageTimeoutW(WM_NULL)` 二次实锤超时上限（毫秒）。
pub const PROBE_TIMEOUT_MS: u32 = 150;

/// 交互式窗口显隐白名单（单一事实源）：常态非显隐命令 0 开销直接跳过探活。
#[inline]
pub fn is_interactive_window_reveal_command(method: &str) -> bool {
    matches!(method, "show" | "toggle" | "focusSearch")
}

/// 识别 Windows 自动挂载的系统 IME / Cicero 隐形辅助窗口类名，严禁纳入主窗假死判定。
pub fn is_system_auxiliary_window_class(class_name: &str) -> bool {
    matches!(
        class_name,
        "IME" | "MSCTFIME UI" | "Default IME" | "CiceroUIWndFrame"
    )
}

/// 顶层窗口探活候选快照（纯值结构体，供离线单元测试验证过滤与两阶段探活逻辑）。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TopWindowCandidate {
    pub pid: u32,
    pub has_parent: bool,
    pub is_ws_child: bool,
    pub has_owner: bool,
    pub class_name: String,
    pub is_valid_window: bool,
}

/// 纯策略：判定候选窗口是否属于应被探活的目标进程顶层主窗口（排除子窗、拥有窗与 IME 隐形窗）。
pub fn should_inspect_top_window_candidate(cand: &TopWindowCandidate, target_pid: u32) -> bool {
    cand.pid == target_pid
        && !cand.has_parent
        && !cand.is_ws_child
        && !cand.has_owner
        && !is_system_auxiliary_window_class(&cand.class_name)
        && cand.is_valid_window
}

/// 两阶段无阻塞探活纯策略执行器（支持依赖注入离线单测与真实 Win32 共用逻辑）。
pub fn evaluate_two_stage_hung_probe<F1, F2>(
    candidates: &[TopWindowCandidate],
    target_pid: u32,
    mut stage1_is_hung_fast: F1,
    mut stage2_send_wm_null_confirmed_hung: F2,
) -> bool
where
    F1: FnMut(&TopWindowCandidate) -> bool,
    F2: FnMut(&TopWindowCandidate) -> bool,
{
    if target_pid == 0 {
        return false;
    }
    for cand in candidates {
        if !should_inspect_top_window_candidate(cand, target_pid) {
            continue;
        }
        // 阶段 1：0ms 纯内核态快检；健康窗口 0 跨进程消息直接放行
        if !stage1_is_hung_fast(cand) {
            continue;
        }
        // 阶段 2：150ms SMTO_ABORTIFHUNG | SMTO_BLOCK 二次实锤
        if stage2_send_wm_null_confirmed_hung(cand) {
            return true;
        }
    }
    false
}

/// GPUI 宿主假死恢复纯策略状态机（零 Win32 句柄依赖，支持确定性离线单元测试）。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct HungHostRecoveryPolicy {
    startup_grace_ms: u64,
    recovery_cooldown_ms: u64,
    last_recovery_tick_ms: u64,
    has_recovered_once: bool,
}

impl Default for HungHostRecoveryPolicy {
    fn default() -> Self {
        Self::new()
    }
}

impl HungHostRecoveryPolicy {
    pub const fn new() -> Self {
        Self::with_timings(STARTUP_GRACE_MS, RECOVERY_COOLDOWN_MS)
    }

    pub const fn with_timings(startup_grace_ms: u64, recovery_cooldown_ms: u64) -> Self {
        Self {
            startup_grace_ms,
            recovery_cooldown_ms,
            last_recovery_tick_ms: 0,
            has_recovered_once: false,
        }
    }

    /// 判定当前是否满足探活前置条件：已建连、记录了有效建连时刻且已度过启动宽限期。
    #[inline]
    pub const fn can_probe_now(
        &self,
        connected: bool,
        connected_since_tick_ms: u64,
        now_ms: u64,
    ) -> bool {
        if !connected || connected_since_tick_ms == 0 || now_ms < connected_since_tick_ms {
            return false;
        }
        (now_ms - connected_since_tick_ms) >= self.startup_grace_ms
    }

    /// 判定当前是否通过冷却节流（默认 15000ms 内最多自愈 1 次）。
    #[inline]
    pub const fn should_attempt_recovery(&self, now_ms: u64) -> bool {
        if !self.has_recovered_once {
            return true;
        }
        if now_ms < self.last_recovery_tick_ms {
            return false;
        }
        (now_ms - self.last_recovery_tick_ms) >= self.recovery_cooldown_ms
    }

    /// 记录一次已触发的假死回收自愈时刻。
    #[inline]
    pub const fn record_recovery_attempt(&mut self, now_ms: u64) {
        self.last_recovery_tick_ms = now_ms;
        self.has_recovered_once = true;
    }

    /// 复位冷却状态（仅在宿主客户端彻底停机时调用；自愈回收期间严禁复位）。
    #[inline]
    pub const fn reset(&mut self) {
        self.last_recovery_tick_ms = 0;
        self.has_recovered_once = false;
    }

    #[inline]
    pub const fn startup_grace_ms(&self) -> u64 {
        self.startup_grace_ms
    }

    #[inline]
    pub const fn recovery_cooldown_ms(&self) -> u64 {
        self.recovery_cooldown_ms
    }

    #[inline]
    pub const fn has_recovered_once(&self) -> bool {
        self.has_recovered_once
    }

    #[inline]
    pub const fn last_recovery_tick_ms(&self) -> u64 {
        self.last_recovery_tick_ms
    }
}

struct HungWindowProbeContext {
    target_pid: u32,
    probe_timeout_ms: u32,
    found_hung: bool,
}

fn read_window_class_name_utf8(hwnd: HWND) -> String {
    let mut buf = [0u16; 64];
    // SAFETY: GetClassNameW 读取只读窗口类名至有效栈缓冲。
    let len = unsafe { GetClassNameW(hwnd, &mut buf) };
    if len <= 0 {
        return String::new();
    }
    String::from_utf16_lossy(&buf[..len as usize])
}

unsafe extern "system" fn enum_hung_top_window_proc(hwnd: HWND, lparam: LPARAM) -> BOOL {
    // SAFETY: lparam 由 `probe_process_has_hung_top_window` 在当前同步调用栈上构造并保证有效。
    let ctx = unsafe { &mut *(lparam.0 as *mut HungWindowProbeContext) };
    if ctx.found_hung {
        return BOOL(0);
    }

    let mut wnd_pid: u32 = 0;
    // SAFETY: 标准只读 Win32 窗口属性查询。
    unsafe {
        GetWindowThreadProcessId(hwnd, Some(&mut wnd_pid));
    }
    if wnd_pid != ctx.target_pid {
        return BOOL(1);
    }

    // SAFETY: GetParent / GetWindowLongPtrW / GetWindow / IsWindow 均为无副作用窗口元数据查询。
    let (has_parent, is_ws_child, has_owner, is_valid) = unsafe {
        let parent = GetParent(hwnd).unwrap_or_default();
        let style = GetWindowLongPtrW(hwnd, GWL_STYLE) as u32;
        let owner = GetWindow(hwnd, GW_OWNER).unwrap_or_default();
        (
            !parent.is_invalid(),
            (style & WS_CHILD.0) != 0,
            !owner.is_invalid(),
            IsWindow(Some(hwnd)).as_bool(),
        )
    };
    let class_name = read_window_class_name_utf8(hwnd);
    let candidate = TopWindowCandidate {
        pid: wnd_pid,
        has_parent,
        is_ws_child,
        has_owner,
        class_name,
        is_valid_window: is_valid,
    };
    if !should_inspect_top_window_candidate(&candidate, ctx.target_pid) {
        return BOOL(1);
    }

    // 阶段 1：0ms 纯内核态快检；健康窗口直接跳过，零跨进程消息开销
    // SAFETY: IsHungAppWindow 为内核只读查询。
    if unsafe { !IsHungAppWindow(hwnd).as_bool() } {
        return BOOL(1);
    }

    // 阶段 2：150ms SMTO_ABORTIFHUNG | SMTO_BLOCK 二次实锤
    let mut probe_result: usize = 0;
    // SAFETY: SendMessageTimeoutW 发送无副作用 WM_NULL 空探针并带严格超时。
    let responded = unsafe {
        SetLastError(ERROR_SUCCESS);
        SendMessageTimeoutW(
            hwnd,
            WM_NULL,
            WPARAM(0),
            LPARAM(0),
            SMTO_ABORTIFHUNG | SMTO_BLOCK,
            ctx.probe_timeout_ms,
            Some(&mut probe_result),
        )
    };
    if responded.0 == 0 {
        // SAFETY: 读取线程错误码与窗口存活状态。
        let err = unsafe { GetLastError() };
        let still_alive = unsafe { IsWindow(Some(hwnd)).as_bool() };
        if (err == ERROR_TIMEOUT || err == ERROR_SUCCESS) && still_alive {
            ctx.found_hung = true;
            return BOOL(0);
        }
    }
    BOOL(1)
}

/// 真实 Win32 两阶段非阻塞探测指定 PID 的顶层主窗口是否实锤假死。
/// 常态健康进程仅执行 0ms `IsHungAppWindow` 快检，绝不卡住主线程。
pub fn probe_process_has_hung_top_window(pid: u32, probe_timeout_ms: u32) -> bool {
    if pid == 0 {
        return false;
    }
    let mut ctx = HungWindowProbeContext {
        target_pid: pid,
        probe_timeout_ms: if probe_timeout_ms > 0 {
            probe_timeout_ms
        } else {
            PROBE_TIMEOUT_MS
        },
        found_hung: false,
    };
    // SAFETY: EnumWindows 同步回调，ctx 生命周期严格覆盖整个枚举调用。
    let _ = unsafe {
        EnumWindows(
            Some(enum_hung_top_window_proc),
            LPARAM(&mut ctx as *mut HungWindowProbeContext as isize),
        )
    };
    ctx.found_hung
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reveal_whitelist_and_grace_cooldown_state_machine() {
        assert!(is_interactive_window_reveal_command("show"));
        assert!(is_interactive_window_reveal_command("toggle"));
        assert!(is_interactive_window_reveal_command("focusSearch"));
        assert!(!is_interactive_window_reveal_command("ping"));
        assert!(!is_interactive_window_reveal_command("updateConfig"));

        let mut policy = HungHostRecoveryPolicy::new();
        assert_eq!(policy.startup_grace_ms(), 3_000);
        assert_eq!(policy.recovery_cooldown_ms(), 15_000);

        // 未建连或启动宽限期内绝不探活
        assert!(!policy.can_probe_now(false, 1_000, 10_000));
        assert!(!policy.can_probe_now(true, 1_000, 3_999));
        assert!(policy.can_probe_now(true, 1_000, 4_000));

        // 首次允许自愈，记录后 15000ms 内严格冷却防风暴
        assert!(policy.should_attempt_recovery(5_000));
        policy.record_recovery_attempt(5_000);
        assert!(!policy.should_attempt_recovery(19_999));
        assert!(policy.should_attempt_recovery(20_000));

        policy.reset();
        assert!(!policy.has_recovered_once());
        assert!(policy.should_attempt_recovery(6_000));
    }

    #[test]
    fn two_stage_probe_skips_ime_windows_and_zero_blocks_healthy_hosts() {
        let candidates = vec![
            TopWindowCandidate {
                pid: 42,
                has_parent: false,
                is_ws_child: false,
                has_owner: false,
                class_name: "IME".into(),
                is_valid_window: true,
            },
            TopWindowCandidate {
                pid: 42,
                has_parent: false,
                is_ws_child: false,
                has_owner: false,
                class_name: "MSCTFIME UI".into(),
                is_valid_window: true,
            },
            TopWindowCandidate {
                pid: 42,
                has_parent: false,
                is_ws_child: false,
                has_owner: true,
                class_name: "Popup".into(),
                is_valid_window: true,
            },
            TopWindowCandidate {
                pid: 42,
                has_parent: false,
                is_ws_child: false,
                has_owner: false,
                class_name: "Tools3000_GpuiWindow".into(),
                is_valid_window: true,
            },
        ];

        // 健康窗口阶段 1 返回 false -> 阶段 2 调用次数必须为 0
        let mut stage2_calls = 0usize;
        let hung = evaluate_two_stage_hung_probe(
            &candidates,
            42,
            |c| {
                assert_eq!(c.class_name, "Tools3000_GpuiWindow");
                false
            },
            |_| {
                stage2_calls += 1;
                true
            },
        );
        assert!(!hung);
        assert_eq!(stage2_calls, 0);

        // 阶段 1 命中假死且阶段 2 超时实锤 -> 返回 true
        let mut stage2_confirmed_calls = 0usize;
        let confirmed = evaluate_two_stage_hung_probe(
            &candidates,
            42,
            |_| true,
            |c| {
                stage2_confirmed_calls += 1;
                c.class_name == "Tools3000_GpuiWindow"
            },
        );
        assert!(confirmed);
        assert_eq!(stage2_confirmed_calls, 1);

        // 进程 PID 0 安全返回 false
        assert!(!probe_process_has_hung_top_window(0, PROBE_TIMEOUT_MS));
    }
}

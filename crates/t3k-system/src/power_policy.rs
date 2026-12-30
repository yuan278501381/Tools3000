//! 系统电源广播 (`WM_POWERBROADCAST`) 与会话变更 (`WM_WTSSESSION_CHANGE`) 输入隔离纯策略 SSOT。
//!
//! 100% 移植原 C++ `src/core/utils/SystemPowerPolicy.h` 与 Issue `#524` 防回退不变量：
//! - 高频 ~1Hz 电池/AC/USB-C PD 遥测广播 `PBT_APMPOWERSTATUSCHANGE` **绝不触发**修饰键/输入刷清；
//! - `PBT_APMSUSPEND` 进入休眠退场瞬间无条件刷清；
//! - `PBT_APMRESUME*` 唤醒瞬间**仅当存在活跃手势/录制或钩子残留触发态**时刷清，防止切断用户新按下的 Shift/Ctrl；
//! - `WM_WTSSESSION_CHANGE` 仅对锁屏/注销/控制台与远程断开四类退场事件清理，解锁/登录静默忽略。

/// Win32 `WM_POWERBROADCAST` wParam 常量（与 `winuser.h` 1:1 对齐）。
pub const PBT_APM_SUSPEND: u32 = 0x0004;
pub const PBT_APM_RESUME_CRITICAL: u32 = 0x0006;
pub const PBT_APM_RESUME_SUSPEND: u32 = 0x0007;
pub const PBT_APM_POWER_STATUS_CHANGE: u32 = 0x000A;
pub const PBT_APM_RESUME_AUTOMATIC: u32 = 0x0012;
pub const PBT_POWER_SETTING_CHANGE: u32 = 0x8013;

/// Win32 `WM_WTSSESSION_CHANGE` wParam 常量（与 `winuser.h` 1:1 对齐）。
pub const WTS_CONSOLE_CONNECT: u32 = 0x0001;
pub const WTS_CONSOLE_DISCONNECT: u32 = 0x0002;
pub const WTS_REMOTE_CONNECT: u32 = 0x0003;
pub const WTS_REMOTE_DISCONNECT: u32 = 0x0004;
pub const WTS_SESSION_LOGON: u32 = 0x0005;
pub const WTS_SESSION_LOGOFF: u32 = 0x0006;
pub const WTS_SESSION_LOCK: u32 = 0x0007;
pub const WTS_SESSION_UNLOCK: u32 = 0x0008;
pub const WTS_SESSION_REMOTE_CONTROL: u32 = 0x0009;
pub const WTS_SESSION_CREATE: u32 = 0x000A;
pub const WTS_SESSION_TERMINATE: u32 = 0x000B;

/// `GUID_CONSOLE_DISPLAY_STATE` 显示器电源状态常量（与 `winnt.h` 1:1 对齐）。
pub const CONSOLE_DISPLAY_STATE_OFF: u32 = 0;
pub const CONSOLE_DISPLAY_STATE_ON: u32 = 1;
pub const CONSOLE_DISPLAY_STATE_DIMMED: u32 = 2;

/// 判定 `WM_POWERBROADCAST` 是否为真实休眠/唤醒状态跃迁（严格白名单，拒绝 `PBT_APMPOWERSTATUSCHANGE` 等遥测）。
#[inline]
pub const fn is_power_state_transition_event(wparam: u32) -> bool {
    matches!(
        wparam,
        PBT_APM_SUSPEND
            | PBT_APM_RESUME_CRITICAL
            | PBT_APM_RESUME_SUSPEND
            | PBT_APM_RESUME_AUTOMATIC
    )
}

/// 判定是否为进入休眠/睡眠退场跃迁。
#[inline]
pub const fn is_power_suspend_event(wparam: u32) -> bool {
    wparam == PBT_APM_SUSPEND
}

/// 判定是否为系统从休眠/睡眠唤醒恢复跃迁。
#[inline]
pub const fn is_power_resume_event(wparam: u32) -> bool {
    matches!(
        wparam,
        PBT_APM_RESUME_CRITICAL | PBT_APM_RESUME_SUSPEND | PBT_APM_RESUME_AUTOMATIC
    )
}

/// 判定主消息泵是否应向事件总线广播电源中断与取消瞬态 UI。
#[inline]
pub const fn should_broadcast_power_interruption(wparam: u32) -> bool {
    is_power_state_transition_event(wparam)
}

/// 判定订阅者收到电源广播时是否允许执行输入隔离清理。
#[inline]
pub const fn should_flush_input_on_power_event(wparam: u32) -> bool {
    is_power_state_transition_event(wparam)
}

/// 判定电源跃迁中是否应调用系统级紧急修饰键/鼠标捕获刷清 (`SendInput KEYUP`)：
/// - `PBT_APMSUSPEND`：无条件刷清；
/// - `PBT_APMRESUME*`：仅存在活跃手势或残留触发态时刷清；
/// - 其余高频遥测：永不刷清。
#[inline]
pub const fn should_emergency_flush_input_on_power_event(
    wparam: u32,
    had_active_gesture_or_trigger_state: bool,
) -> bool {
    if is_power_suspend_event(wparam) {
        return true;
    }
    if is_power_resume_event(wparam) {
        return had_active_gesture_or_trigger_state;
    }
    false
}

/// 判定 `WM_WTSSESSION_CHANGE` 是否为必然丢失键鼠抬起事件的会话退场/断开跃迁。
#[inline]
pub const fn is_session_departure_event(wparam: u32) -> bool {
    matches!(
        wparam,
        WTS_SESSION_LOCK | WTS_SESSION_LOGOFF | WTS_CONSOLE_DISCONNECT | WTS_REMOTE_DISCONNECT
    )
}

/// 判定 `WM_WTSSESSION_CHANGE` 是否为用户回到活跃桌面的会话回归事件（解锁/登录/重连）。
#[inline]
pub const fn is_session_return_event(wparam: u32) -> bool {
    matches!(
        wparam,
        WTS_SESSION_UNLOCK | WTS_SESSION_LOGON | WTS_CONSOLE_CONNECT | WTS_REMOTE_CONNECT
    )
}

/// 计算 `WM_POWERBROADCAST` 对应的 `POWER_SUSPENDED` 位跃迁：
/// - `PBT_APMSUSPEND` -> `Some(true)`（进入休眠/睡眠）；
/// - `PBT_APMRESUME*` -> `Some(false)`（唤醒恢复，必须无条件解除静默）；
/// - 其余遥测事件 -> `None`（不改动）。
#[inline]
pub const fn power_suspended_transition(wparam: u32) -> Option<bool> {
    if is_power_suspend_event(wparam) {
        Some(true)
    } else if is_power_resume_event(wparam) {
        Some(false)
    } else {
        None
    }
}

/// 计算 `WM_WTSSESSION_CHANGE` 对应的 `SESSION_LOCKED` 位跃迁：
/// - 锁屏/注销/断开 -> `Some(true)`；
/// - 解锁/登录/重连 -> `Some(false)`（必须无条件解除静默）；
/// - 其余无关会话事件 -> `None`。
#[inline]
pub const fn session_locked_transition(wparam: u32) -> Option<bool> {
    if is_session_departure_event(wparam) {
        Some(true)
    } else if is_session_return_event(wparam) {
        Some(false)
    } else {
        None
    }
}

/// 判定 `GUID_CONSOLE_DISPLAY_STATE` 值是否应取消瞬态浮层（仅息屏 `0` 时取消，绝不锁死 `POWER_SUSPENDED`）。
#[inline]
pub const fn console_display_state_dismisses_transient_ui(display_state: u32) -> bool {
    display_state == CONSOLE_DISPLAY_STATE_OFF
}

/// 判定 `GUID_CONSOLE_DISPLAY_STATE` 值是否应防御性清除 `POWER_SUSPENDED`（亮屏 `1` 时必清）。
#[inline]
pub const fn console_display_state_clears_suspend(display_state: u32) -> bool {
    display_state == CONSOLE_DISPLAY_STATE_ON
}

/// 判定是否应向事件总线发布会话中断事件。
#[inline]
pub const fn should_broadcast_session_interruption(wparam: u32) -> bool {
    is_session_departure_event(wparam)
}

/// 判定是否应取消瞬态 UI（手势/浮层/轮盘）。
#[inline]
pub const fn should_cancel_transient_ui_on_session_change(wparam: u32) -> bool {
    is_session_departure_event(wparam)
}

/// 判定是否应重置输入态并执行紧急刷清。
#[inline]
pub const fn should_flush_input_on_session_change(wparam: u32) -> bool {
    is_session_departure_event(wparam)
}

/// 输入隔离调度执行结果快照。
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct InputIsolationOutcome {
    pub handled: bool,
    pub state_reset: bool,
    pub emergency_flushed: bool,
}

/// 电源跃迁输入隔离统一调度器（DIP：核心策略层仅裁决，清理动作由调用方注入）。
pub fn handle_power_changed_isolation<C, F>(
    power_event: u32,
    mut cancel_and_reset_state: C,
    mut emergency_flush: F,
) -> InputIsolationOutcome
where
    C: FnMut() -> bool,
    F: FnMut(),
{
    if !should_flush_input_on_power_event(power_event) {
        return InputIsolationOutcome::default();
    }
    let had_active = cancel_and_reset_state();
    let mut outcome = InputIsolationOutcome {
        handled: true,
        state_reset: true,
        emergency_flushed: false,
    };
    if should_emergency_flush_input_on_power_event(power_event, had_active) {
        emergency_flush();
        outcome.emergency_flushed = true;
    }
    outcome
}

/// 会话退场输入隔离统一调度器（锁屏/注销/断开瞬间无条件清干净，解锁/登录静默忽略）。
pub fn handle_session_changed_isolation<C, F>(
    session_event: u32,
    mut cancel_and_reset_state: C,
    mut emergency_flush: F,
) -> InputIsolationOutcome
where
    C: FnMut() -> bool,
    F: FnMut(),
{
    if !should_flush_input_on_session_change(session_event) {
        return InputIsolationOutcome::default();
    }
    let _ = cancel_and_reset_state();
    emergency_flush();
    InputIsolationOutcome {
        handled: true,
        state_reset: true,
        emergency_flushed: true,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn issue_524_battery_telemetry_never_cuts_modifiers_or_resets_state() {
        let mut reset_called = false;
        let mut flush_called = false;

        let out = handle_power_changed_isolation(
            PBT_APM_POWER_STATUS_CHANGE,
            || {
                reset_called = true;
                true
            },
            || {
                flush_called = true;
            },
        );
        assert_eq!(out, InputIsolationOutcome::default());
        assert!(!reset_called);
        assert!(!flush_called);
        assert!(!should_broadcast_power_interruption(
            PBT_APM_POWER_STATUS_CHANGE
        ));
        assert!(!should_broadcast_power_interruption(
            PBT_POWER_SETTING_CHANGE
        ));
    }

    #[test]
    fn suspend_flushes_unconditionally_while_resume_flushes_only_with_residual_state() {
        // 休眠：即便无残留态也必须紧急刷清
        let mut flush_count = 0usize;
        let suspend_out = handle_power_changed_isolation(
            PBT_APM_SUSPEND,
            || false,
            || flush_count += 1,
        );
        assert!(suspend_out.handled && suspend_out.state_reset && suspend_out.emergency_flushed);
        assert_eq!(flush_count, 1);

        // 唤醒 + 无残留态：不切断用户新按下的修饰键
        for resume_ev in [
            PBT_APM_RESUME_CRITICAL,
            PBT_APM_RESUME_SUSPEND,
            PBT_APM_RESUME_AUTOMATIC,
        ] {
            let mut flushed = false;
            let out_clean = handle_power_changed_isolation(resume_ev, || false, || flushed = true);
            assert!(out_clean.handled && out_clean.state_reset && !out_clean.emergency_flushed);
            assert!(!flushed);

            // 唤醒 + 存在残留触发态：必须刷清
            let out_dirty = handle_power_changed_isolation(resume_ev, || true, || flushed = true);
            assert!(out_dirty.handled && out_dirty.state_reset && out_dirty.emergency_flushed);
            assert!(flushed);
        }
    }

    #[test]
    fn session_change_whitelist_only_fires_on_departure_events() {
        for dep in [
            WTS_SESSION_LOCK,
            WTS_SESSION_LOGOFF,
            WTS_CONSOLE_DISCONNECT,
            WTS_REMOTE_DISCONNECT,
        ] {
            let mut flushed = false;
            let out = handle_session_changed_isolation(dep, || false, || flushed = true);
            assert!(out.handled && out.state_reset && out.emergency_flushed);
            assert!(flushed);
            assert!(should_broadcast_session_interruption(dep));
            assert!(should_cancel_transient_ui_on_session_change(dep));
        }

        for non_dep in [
            WTS_CONSOLE_CONNECT,
            WTS_REMOTE_CONNECT,
            WTS_SESSION_LOGON,
            WTS_SESSION_UNLOCK,
            WTS_SESSION_REMOTE_CONTROL,
            WTS_SESSION_CREATE,
            WTS_SESSION_TERMINATE,
        ] {
            let mut flushed = false;
            let out = handle_session_changed_isolation(non_dep, || true, || flushed = true);
            assert_eq!(out, InputIsolationOutcome::default());
            assert!(!flushed);
            assert!(!should_broadcast_session_interruption(non_dep));
        }
    }

    #[test]
    fn power_and_session_lock_transitions_are_strictly_paired_and_never_wedge() {
        assert_eq!(power_suspended_transition(PBT_APM_SUSPEND), Some(true));
        assert_eq!(
            power_suspended_transition(PBT_APM_RESUME_SUSPEND),
            Some(false)
        );
        assert_eq!(
            power_suspended_transition(PBT_APM_RESUME_AUTOMATIC),
            Some(false)
        );
        assert_eq!(
            power_suspended_transition(PBT_APM_RESUME_CRITICAL),
            Some(false)
        );
        assert_eq!(
            power_suspended_transition(PBT_APM_POWER_STATUS_CHANGE),
            None
        );

        for dep in [
            WTS_SESSION_LOCK,
            WTS_SESSION_LOGOFF,
            WTS_CONSOLE_DISCONNECT,
            WTS_REMOTE_DISCONNECT,
        ] {
            assert_eq!(session_locked_transition(dep), Some(true));
        }
        for ret in [
            WTS_SESSION_UNLOCK,
            WTS_SESSION_LOGON,
            WTS_CONSOLE_CONNECT,
            WTS_REMOTE_CONNECT,
        ] {
            assert!(is_session_return_event(ret));
            assert_eq!(session_locked_transition(ret), Some(false));
        }
        assert_eq!(session_locked_transition(WTS_SESSION_CREATE), None);

        assert!(console_display_state_dismisses_transient_ui(
            CONSOLE_DISPLAY_STATE_OFF
        ));
        assert!(!console_display_state_dismisses_transient_ui(
            CONSOLE_DISPLAY_STATE_ON
        ));
        assert!(console_display_state_clears_suspend(
            CONSOLE_DISPLAY_STATE_ON
        ));
        assert!(!console_display_state_clears_suspend(
            CONSOLE_DISPLAY_STATE_OFF
        ));
    }
}

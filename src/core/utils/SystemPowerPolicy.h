#pragma once
// ─────────────────────────────────────────────────────────────────────────────
// SystemPowerPolicy.h — 系统电源广播 (WM_POWERBROADCAST) 与会话变更
// (WM_WTSSESSION_CHANGE) 输入隔离纯策略单一事实源
//
// 架构特性:
//   1. 100% 零 Win32 副作用、纯 constexpr/noexcept 判定，原生兼容 x64 与 ARM64；
//   2. 严格区分「真实休眠/唤醒状态跃迁」与「高频遥测广播」（如笔记本 ACPI EC /
//      USB-C PD / UPS 驱动以 ~1Hz 广播的 PBT_APMPOWERSTATUSCHANGE），彻底根治
//      Issue #524 因电池遥测触发紧急输入刷清而周期性切断用户长按 Shift/Ctrl；
//   3. 严格区分「退场断开型会话变更」（锁屏/注销/控制台与远程断开，必然丢失键鼠
//      抬起事件）与「恢复/普通型会话通知」（解锁/登录/连接），绝不在解锁瞬间切断
//      用户新按下的修饰键；
//   4. 遵循依赖倒置原则 (DIP)，通过纯模板调度器向订阅者提供统一输入隔离裁决，
//      杜绝 core 层反向依赖业务插件。
// ─────────────────────────────────────────────────────────────────────────────

#ifndef TOOLS3000_CORE_UTILS_SYSTEMPOWERPOLICY_H
#define TOOLS3000_CORE_UTILS_SYSTEMPOWERPOLICY_H

#include <cstdint>

namespace tools3000::core::SystemPowerPolicy {

// ─── Win32 WM_POWERBROADCAST wParam 常量（与 winuser.h 1:1 对齐，零宏冲突） ───
inline constexpr uint32_t kPbtApmSuspend           = 0x0004u;  // PBT_APMSUSPEND
inline constexpr uint32_t kPbtApmResumeCritical    = 0x0006u;  // PBT_APMRESUMECRITICAL
inline constexpr uint32_t kPbtApmResumeSuspend     = 0x0007u;  // PBT_APMRESUMESUSPEND
inline constexpr uint32_t kPbtApmPowerStatusChange = 0x000Au;  // PBT_APMPOWERSTATUSCHANGE (电池/AC/PD 遥测)
inline constexpr uint32_t kPbtApmResumeAutomatic   = 0x0012u;  // PBT_APMRESUMEAUTOMATIC
inline constexpr uint32_t kPbtPowerSettingChange   = 0x8013u;  // PBT_POWERSETTINGCHANGE (按 GUID 单独处理)

// ─── Win32 WM_WTSSESSION_CHANGE wParam 常量（与 winuser.h 1:1 对齐，零宏冲突） ───
inline constexpr uint32_t kWtsConsoleConnect       = 0x0001u;  // WTS_CONSOLE_CONNECT
inline constexpr uint32_t kWtsConsoleDisconnect    = 0x0002u;  // WTS_CONSOLE_DISCONNECT
inline constexpr uint32_t kWtsRemoteConnect        = 0x0003u;  // WTS_REMOTE_CONNECT
inline constexpr uint32_t kWtsRemoteDisconnect     = 0x0004u;  // WTS_REMOTE_DISCONNECT
inline constexpr uint32_t kWtsSessionLogon         = 0x0005u;  // WTS_SESSION_LOGON
inline constexpr uint32_t kWtsSessionLogoff        = 0x0006u;  // WTS_SESSION_LOGOFF
inline constexpr uint32_t kWtsSessionLock          = 0x0007u;  // WTS_SESSION_LOCK
inline constexpr uint32_t kWtsSessionUnlock        = 0x0008u;  // WTS_SESSION_UNLOCK
inline constexpr uint32_t kWtsSessionRemoteControl = 0x0009u;  // WTS_SESSION_REMOTE_CONTROL
inline constexpr uint32_t kWtsSessionCreate        = 0x000Au;  // WTS_SESSION_CREATE
inline constexpr uint32_t kWtsSessionTerminate     = 0x000Bu;  // WTS_SESSION_TERMINATE

/// 判定 WM_POWERBROADCAST 的 wParam 是否为真实的系统休眠/唤醒状态跃迁。
/// 仅 PBT_APMSUSPEND / PBT_APMRESUMECRITICAL / PBT_APMRESUMESUSPEND / PBT_APMRESUMEAUTOMATIC 返回 true；
/// PBT_APMPOWERSTATUSCHANGE（高频电池/PD 遥测）、PBT_POWERSETTINGCHANGE（GUID 专项分支）及其他遥测值一律返回 false。
inline constexpr bool isPowerStateTransitionEvent(uint32_t wparam) noexcept {
    switch (wparam) {
        case kPbtApmSuspend:
        case kPbtApmResumeCritical:
        case kPbtApmResumeSuspend:
        case kPbtApmResumeAutomatic:
            return true;
        default:
            return false;
    }
}

/// 判定 WM_POWERBROADCAST 是否为进入休眠/睡眠退场跃迁（必然挂起输入栈，退场瞬间须无条件清干净）。
inline constexpr bool isPowerSuspendEvent(uint32_t wparam) noexcept {
    return wparam == kPbtApmSuspend;
}

/// 判定 WM_POWERBROADCAST 是否为系统唤醒恢复跃迁。
inline constexpr bool isPowerResumeEvent(uint32_t wparam) noexcept {
    switch (wparam) {
        case kPbtApmResumeCritical:
        case kPbtApmResumeSuspend:
        case kPbtApmResumeAutomatic:
            return true;
        default:
            return false;
    }
}

/// 判定主消息泵收到 WM_POWERBROADCAST（非 PBT_POWERSETTINGCHANGE 分支）时，
/// 是否应向 EventBus 广播 SystemPowerChangedEvent 与 CancelTransientUiEvent。
inline constexpr bool shouldBroadcastPowerInterruption(uint32_t wparam) noexcept {
    return isPowerStateTransitionEvent(wparam);
}

/// 判定订阅者（如 Gesture 插件）收到 SystemPowerChangedEvent 时，是否允许执行输入隔离清理。
/// 绝不对 PBT_APMPOWERSTATUSCHANGE / PBT_POWERSETTINGCHANGE 或未知遥测事件返回 true。
inline constexpr bool shouldFlushInputOnPowerEvent(uint32_t wparam) noexcept {
    return isPowerStateTransitionEvent(wparam);
}

/// 判定电源跃迁中是否应调用系统级 emergencyFlushInputState() (SendInput KEYUP)：
/// - PBT_APMSUSPEND：休眠退场瞬间无条件刷清，防止休眠丢失键鼠抬起事件造成粘滞；
/// - PBT_APMRESUME*：仅当存在活跃手势/录制或低级鼠标钩子残留触发态时才刷清，
///   避免唤醒后用户正按住 Shift/Ctrl 登录或操作时被平白无故切断修饰键；
/// - 其余遥测事件：永不刷清。
inline constexpr bool shouldEmergencyFlushInputOnPowerEvent(
    uint32_t wparam,
    bool hadActiveGestureOrTriggerState) noexcept {
    if (isPowerSuspendEvent(wparam)) {
        return true;
    }
    if (isPowerResumeEvent(wparam)) {
        return hadActiveGestureOrTriggerState;
    }
    return false;
}

/// 判定 WM_WTSSESSION_CHANGE 是否为必然丢失键鼠抬起事件的会话退场/断开跃迁。
/// 仅 WTS_SESSION_LOCK / WTS_SESSION_LOGOFF / WTS_CONSOLE_DISCONNECT / WTS_REMOTE_DISCONNECT 返回 true；
/// WTS_SESSION_UNLOCK / WTS_SESSION_LOGON / WTS_CONSOLE_CONNECT / WTS_REMOTE_CONNECT 等通知一律返回 false。
inline constexpr bool isSessionDepartureEvent(uint32_t wparam) noexcept {
    switch (wparam) {
        case kWtsSessionLock:
        case kWtsSessionLogoff:
        case kWtsConsoleDisconnect:
        case kWtsRemoteDisconnect:
            return true;
        default:
            return false;
    }
}

/// 判定收到 WM_WTSSESSION_CHANGE 时是否应向 EventBus 发布 SystemSessionChangedEvent。
inline constexpr bool shouldBroadcastSessionInterruption(uint32_t wparam) noexcept {
    return isSessionDepartureEvent(wparam);
}

/// 判定收到 WM_WTSSESSION_CHANGE 时是否应取消瞬态 UI（手势/浮层/轮盘等）。
inline constexpr bool shouldCancelTransientUiOnSessionChange(uint32_t wparam) noexcept {
    return isSessionDepartureEvent(wparam);
}

/// 判定订阅者收到 SystemSessionChangedEvent 时是否应重置输入态并执行紧急刷清。
inline constexpr bool shouldFlushInputOnSessionChange(uint32_t wparam) noexcept {
    return isSessionDepartureEvent(wparam);
}

/// 输入隔离调度执行结果（便于结构化日志观测与防回退单元测试断言）
struct InputIsolationOutcome {
    bool handled = false;
    bool stateReset = false;
    bool emergencyFlushed = false;
};

/// 电源跃迁输入隔离统一调度器（DIP：核心策略层仅负责裁决，具体清理回调由业务插件注入）。
/// - cancelAndResetStateFn(): 取消录制/手势并复位钩子触发态，返回是否存在活跃/残留触发态
/// - emergencyFlushFn():      执行系统级修饰键与鼠标捕获紧急刷清
template <typename CancelAndResetStateFn, typename EmergencyFlushFn>
inline InputIsolationOutcome handlePowerChangedIsolation(
    uint32_t powerEvent,
    CancelAndResetStateFn&& cancelAndResetStateFn,
    EmergencyFlushFn&& emergencyFlushFn) noexcept(
        noexcept(cancelAndResetStateFn()) && noexcept(emergencyFlushFn())) {
    if (!shouldFlushInputOnPowerEvent(powerEvent)) {
        return {};
    }
    const bool hadActiveState = static_cast<bool>(cancelAndResetStateFn());
    InputIsolationOutcome outcome{};
    outcome.handled = true;
    outcome.stateReset = true;
    if (shouldEmergencyFlushInputOnPowerEvent(powerEvent, hadActiveState)) {
        emergencyFlushFn();
        outcome.emergencyFlushed = true;
    }
    return outcome;
}

/// 会话退场输入隔离统一调度器（锁屏/注销/控制台与远程断开瞬间无条件清干净，解锁/登录静默忽略）。
template <typename CancelAndResetStateFn, typename EmergencyFlushFn>
inline InputIsolationOutcome handleSessionChangedIsolation(
    uint32_t sessionEvent,
    CancelAndResetStateFn&& cancelAndResetStateFn,
    EmergencyFlushFn&& emergencyFlushFn) noexcept(
        noexcept(cancelAndResetStateFn()) && noexcept(emergencyFlushFn())) {
    if (!shouldFlushInputOnSessionChange(sessionEvent)) {
        return {};
    }
    (void)cancelAndResetStateFn();
    emergencyFlushFn();
    return InputIsolationOutcome{true, true, true};
}

}  // namespace tools3000::core::SystemPowerPolicy

#endif  // TOOLS3000_CORE_UTILS_SYSTEMPOWERPOLICY_H

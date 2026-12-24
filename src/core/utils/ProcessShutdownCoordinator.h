#pragma once
// ─────────────────────────────────────────────────────────────────────────────
// ProcessShutdownCoordinator.h — 进程级关机分层次序、两阶段握手与极速关机快车道
//
// 核心工程职责（根治 Windows 关机/注销被托盘进程或低级钩子拖延阻塞问题）:
//   1. 关机分层次序：主控宿主 (0x280) 晚于子 UI 进程 (0x300) 退出，且带 SHUTDOWN_NORETRY；
//   2. 两阶段无锁原子状态机：Running -> QueryPending -> FastShutdownExecuting，
//      支持用户取消关机 (WM_ENDSESSION(FALSE)) 后完整恢复运行态；
//   3. <300ms Fast-Shutdown 快车道：std::atomic_flag 幂等防重入 + 1500ms 硬件级看门狗线程，
//      严按「极速脱钩 -> 本地原子刷盘（含插件注册槽）-> 干净关机哨兵与日志刷盘 -> 进程终结」执行；
//   4. 关机策略单一事实源：系统关机/注销时强制跳过网络云备份与 SCM 同步轮询，手动退出保持完整语义。
// ─────────────────────────────────────────────────────────────────────────────

#ifndef TOOLS3000_CORE_UTILS_PROCESSSHUTDOWNCOORDINATOR_H
#define TOOLS3000_CORE_UTILS_PROCESSSHUTDOWNCOORDINATOR_H

#include "core/utils/Export.h"

#include <windows.h>

#include <atomic>
#include <cstdint>
#include <functional>
#include <mutex>
#include <string>
#include <vector>

namespace tools3000::core {

/// 进程级 OS 关机握手状态机
enum class ShutdownState : uint8_t {
    Running = 0,
    QueryPending = 1,
    FastShutdownExecuting = 2,
};

/// 极速关机快车道分阶段回调集合（低风险顺序执行，每段内部捕获异常防中断）
struct FastShutdownCallbacks {
    /// 阶段 1：原子摘除 WH_KEYBOARD_LL / WH_MOUSE_LL、WinEventHook、热键、托盘图标与后台定时器
    std::function<void()> detachHooksAndShell;
    /// 阶段 2：本地原子刷盘（ConfigManager / StatsManager 等；额外已注册插件刷盘槽自动随后执行）
    std::function<void()> flushLocalState;
    /// 阶段 3：标记 CrashSessionTracker 干净关机哨兵并刷写 Logger 缓冲区
    std::function<void()> finalizeCleanMarkerAndLogs;
    /// 阶段 4：进程终结函数（为空时默认 TerminateProcess(GetCurrentProcess(), exitCode)；单测可注入）
    std::function<void(uint32_t exitCode)> terminateFn;
};

class TOOLS3000CORE_API ProcessShutdownCoordinator {
public:
    /// Windows 进程关机优先级常量（值越大越先收到 WM_QUERYENDSESSION / WM_ENDSESSION）
    static constexpr DWORD kHostShutdownLevel = 0x280;
    static constexpr DWORD kChildUiShutdownLevel = 0x300;
    /// 极速关机硬超时看门狗默认时长（毫秒）
    static constexpr uint32_t kDefaultWatchdogTimeoutMs = 1500;

    static ProcessShutdownCoordinator& instance();

    /// 调用 SetProcessShutdownParameters(level, SHUTDOWN_NORETRY) 配置本进程系统关机层级
    static bool applyProcessShutdownPriority(DWORD level) noexcept;

    /// 纯策略：退出时是否应跳过网络云端备份（OS 关机/注销强制跳过，手动退出保留）
    static bool shouldSkipCloudBackupOnExit(bool osShutdown) noexcept;

    /// 纯策略：退出时是否应跳过主进程对 SCM 搜索服务的同步停止与轮询（OS 关机交由 SCM 自行发控）
    static bool shouldSkipScmServiceStopOnExit(bool osShutdown) noexcept;

    /// 仅当用户手动退出且显式开启 /search/stopServiceOnExit 时平滑停止搜索服务（OS 关机态 0ms 跳过）
    static void stopSearchServiceOnExitIfConfigured(bool osShutdown = false) noexcept;

    /// 阶段一握手：收到 WM_QUERYENDSESSION，将状态由 Running 原子切至 QueryPending
    void onQueryEndSession() noexcept;

    /// 阶段二握手：收到 WM_ENDSESSION(ending, flags)；ending=false 取消关机复位回 Running
    void onEndSession(bool ending, DWORD flags) noexcept;

    /// 查询当前进程关机状态（无锁原子读）
    ShutdownState state() const noexcept;

    /// 当前是否处于 Windows 关机/注销握手或极速停机中（供子进程守护器与定时器零锁读取）
    bool isOsShutdownInProgress() const noexcept;

    /// 极速关机收尾逻辑是否已完成
    bool isFastShutdownCompleted() const noexcept;

    /// 显式标记极速关机核心步骤已完成
    void markFastShutdownCompleted() noexcept;

    /// 读取最近一次 WM_ENDSESSION 的 flags（如 ENDSESSION_CLOSEAPP / ENDSESSION_LOGOFF）
    DWORD lastEndSessionFlags() const noexcept;

    /// 依赖倒置注册槽：供插件（如 PinSessionStore）挂载低风险本地原子刷盘回调，DLL 卸载前必须注销
    void registerFastFlushCallback(const std::string& name, std::function<void()> cb);
    void unregisterFastFlushCallback(const std::string& name);

    /// 按注册顺序无抛出调用全部已登记的本地快速刷盘回调
    void invokeRegisteredFastFlushCallbacks() noexcept;

    /// 执行幂等极速关机快车道（带硬超时看门狗线程）；首次触发返回 true，重复调用立即返回 false
    bool executeFastShutdown(const FastShutdownCallbacks& cbs,
                             uint32_t watchdogMs = kDefaultWatchdogTimeoutMs);

    /// 仅供单元测试：复位原子状态机与幂等执行标记（不清除非测试注册项）
    void resetForTest() noexcept;

    /// 仅供单元测试：同时清空快速刷盘注册槽
    void clearFastFlushCallbacksForTest();

private:
    ProcessShutdownCoordinator();
    ~ProcessShutdownCoordinator();
    ProcessShutdownCoordinator(const ProcessShutdownCoordinator&) = delete;
    ProcessShutdownCoordinator& operator=(const ProcessShutdownCoordinator&) = delete;

    struct RegisteredFlushEntry {
        std::string name;
        std::function<void()> callback;
    };

    std::atomic<uint8_t> m_state{static_cast<uint8_t>(ShutdownState::Running)};
    std::atomic_flag m_fastShutdownGate = ATOMIC_FLAG_INIT;
    std::atomic<bool> m_fastShutdownCompleted{false};
    std::atomic<DWORD> m_lastEndSessionFlags{0};

    mutable std::mutex m_flushCallbacksMutex;
    std::vector<RegisteredFlushEntry> m_fastFlushCallbacks;
};

}  // namespace tools3000::core

#endif  // TOOLS3000_CORE_UTILS_PROCESSSHUTDOWNCOORDINATOR_H

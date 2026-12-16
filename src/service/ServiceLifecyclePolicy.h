#pragma once
// ─────────────────────────────────────────────────────────────────────────────
// ServiceLifecyclePolicy — 搜索服务 SCM 生命周期裁决纯策略（零 Win32 运行时副作用）
//
// 核心契约：
//   1. 搜索服务保持 DEMAND_START（按需启动），绝不开机自启；
//   2. 在当前 Windows 登录会话内跨 Tools3000 退出、锁屏、睡眠、远程断开保持常驻；
//   3. 当 Windows 关机（含 Win10/11 默认开启的「快速启动 / 混合关机」，内核会先注销
//      全部交互式用户会话再将 Session 0 休眠进 hiberfil.sys）或所有登录用户均注销时，
//      先落盘最新 USN 索引快照并优雅退出服务，确保下一次按电源键开机保持真正的 0 进程、0 MB。
// ─────────────────────────────────────────────────────────────────────────────

#ifndef TOOLS3000_SERVICE_SERVICELIFECYCLEPOLICY_H
#define TOOLS3000_SERVICE_SERVICELIFECYCLEPOLICY_H

#include <windows.h>
#include <wtsapi32.h>

#include <condition_variable>
#include <cstdint>
#include <mutex>
#include <span>

namespace tools3000::service::lifecycle {

inline constexpr uint32_t kInvalidSessionId = 0xFFFFFFFFu;
inline constexpr DWORD kGracefulStopWaitHintMs = 8000u;
inline constexpr size_t kMinMainPipeWorkers = 6u;
inline constexpr size_t kMaxMainPipeWorkers = 8u;
inline constexpr size_t kCompatPipeWorkerCount = 2u;
inline constexpr size_t kReservedControlPipeWorkers = 2u;
inline constexpr size_t kMaxConcurrentHeavyQueriesHdd = 2u;
inline constexpr size_t kMaxConcurrentHeavyQueriesSsd = 4u;

/// 计算常驻受限命名管道工作线程数：钳制在 [6, 8] 区间，
/// 既控制常驻内核栈极轻量，又在突发打字查询 + 取消/状态探测并发时永不耗尽实例导致 ERROR_PIPE_BUSY(231)。
[[nodiscard]] constexpr size_t computeMainPipeWorkerCount(unsigned int hardwareThreads) noexcept {
    const size_t scaled = static_cast<size_t>(hardwareThreads / 2u);
    return (scaled < kMinMainPipeWorkers)
        ? kMinMainPipeWorkers
        : ((scaled > kMaxMainPipeWorkers) ? kMaxMainPipeWorkers : scaled);
}

/// 计算允许同时执行重型全盘扫描的最大并发查询数（Issue #59 读写隔离）：
/// - 始终至少预留 kReservedControlPipeWorkers(2) 条主管道 worker 给 cancel/getIndexGeneration/getDbStats 等控制指令秒级通行；
/// - 机械硬盘 (HDD) 上进一步钳制为最多 2 路并发重型扫描，杜绝多条历史查询互相撕裂磁头。
[[nodiscard]] constexpr size_t computeMaxConcurrentHeavyQueries(
    size_t mainPipeWorkers,
    bool dbOnRotationalHdd) noexcept {
    const size_t availableAfterReserve =
        (mainPipeWorkers > kReservedControlPipeWorkers)
            ? (mainPipeWorkers - kReservedControlPipeWorkers)
            : 1u;
    const size_t mediaCap = dbOnRotationalHdd
        ? kMaxConcurrentHeavyQueriesHdd
        : kMaxConcurrentHeavyQueriesSsd;
    return (availableAfterReserve < mediaCap) ? availableAfterReserve : mediaCap;
}

/// 可被最新查询代次或 cancel 命令 0ms 抢占中断的重型查询并发门禁：
/// 防止连续输入产生的旧查询同时堵满所有管道 worker 或在机械盘上并发争抢磁头。
class QueryConcurrencyGate {
public:
    class ScopedLease {
    public:
        ScopedLease() noexcept = default;
        ScopedLease(QueryConcurrencyGate* gate, bool acquired) noexcept
            : m_gate(gate), m_acquired(acquired) {}
        ~ScopedLease() noexcept {
            release();
        }
        ScopedLease(const ScopedLease&) = delete;
        ScopedLease& operator=(const ScopedLease&) = delete;
        ScopedLease(ScopedLease&& other) noexcept
            : m_gate(other.m_gate), m_acquired(other.m_acquired) {
            other.m_gate = nullptr;
            other.m_acquired = false;
        }
        ScopedLease& operator=(ScopedLease&& other) noexcept {
            if (this != &other) {
                release();
                m_gate = other.m_gate;
                m_acquired = other.m_acquired;
                other.m_gate = nullptr;
                other.m_acquired = false;
            }
            return *this;
        }
        [[nodiscard]] bool acquired() const noexcept { return m_acquired; }
        void release() noexcept {
            if (m_gate && m_acquired) {
                m_gate->releaseOne();
                m_acquired = false;
            }
        }
    private:
        QueryConcurrencyGate* m_gate = nullptr;
        bool m_acquired = false;
    };

    template <typename CancelPred>
    [[nodiscard]] ScopedLease acquireOrCancel(size_t maxConcurrent, CancelPred&& shouldAbort) {
        const size_t effectiveCap = maxConcurrent > 0u ? maxConcurrent : 1u;
        std::unique_lock<std::mutex> lock(m_mutex);
        m_cv.wait(lock, [&]() {
            return shouldAbort() || m_active < effectiveCap;
        });
        if (shouldAbort()) {
            return ScopedLease{};
        }
        ++m_active;
        return ScopedLease(this, true);
    }

    void notifyAll() noexcept {
        {
            std::lock_guard<std::mutex> lock(m_mutex);
        }
        m_cv.notify_all();
    }

    [[nodiscard]] size_t activeCount() const noexcept {
        std::lock_guard<std::mutex> lock(m_mutex);
        return m_active;
    }

private:
    void releaseOne() noexcept {
        {
            std::lock_guard<std::mutex> lock(m_mutex);
            if (m_active > 0u) {
                --m_active;
            }
        }
        m_cv.notify_all();
    }

    mutable std::mutex m_mutex;
    std::condition_variable m_cv;
    size_t m_active = 0u;
};

struct SessionDescriptor {
    uint32_t sessionId = 0;
    WTS_CONNECTSTATE_CLASS state = WTSDown;
};

/// SCM 注册可接受控制码：
/// 注意依据 MSDN 规范，绝不同时声明 SERVICE_ACCEPT_SHUTDOWN 与 SERVICE_ACCEPT_PRESHUTDOWN；
/// SERVICE_CONTROL_DEVICEEVENT 经由 RegisterDeviceNotificationW(DEVICE_NOTIFY_SERVICE_HANDLE) 自动启用投递。
[[nodiscard]] constexpr DWORD acceptedServiceControls() noexcept {
    return SERVICE_ACCEPT_STOP | SERVICE_ACCEPT_SHUTDOWN | SERVICE_ACCEPT_SESSIONCHANGE;
}

/// 判断 SCM 控制码是否属于 PnP 设备通知事件（安全弹出 / 热插拔）
[[nodiscard]] constexpr bool isDeviceEventControl(DWORD ctrlCode) noexcept {
    return ctrlCode == SERVICE_CONTROL_DEVICEEVENT;
}

/// 判断 SCM 控制码是否要求立即触发优雅落盘停服
[[nodiscard]] constexpr bool shouldStopOnServiceControl(DWORD ctrlCode) noexcept {
    return ctrlCode == SERVICE_CONTROL_STOP ||
           ctrlCode == SERVICE_CONTROL_SHUTDOWN ||
           ctrlCode == SERVICE_CONTROL_PRESHUTDOWN;
}

/// 判断一条 WTS 会话记录是否属于「仍在登录态的交互式用户会话」
/// - 自动排除 Session 0（系统服务会话）
/// - 自动排除正在注销中的 excludedSessionId（避免 WTS_SESSION_LOGOFF 瞬间列表尚未摘除导致误判）
/// - 严格排除 WTSListen（如 RDP-Tcp 监听会话）、WTSIdle、WTSDown、WTSInit、WTSReset
[[nodiscard]] constexpr bool isInteractiveLoggedInSession(
    const SessionDescriptor& session,
    uint32_t excludedSessionId = kInvalidSessionId) noexcept {
    if (session.sessionId == 0 || session.sessionId == excludedSessionId) {
        return false;
    }
    switch (session.state) {
        case WTSActive:
        case WTSConnected:
        case WTSConnectQuery:
        case WTSShadow:
        case WTSDisconnected:
            return true;
        case WTSListen:
        case WTSReset:
        case WTSDown:
        case WTSInit:
        case WTSIdle:
        default:
            return false;
    }
}

/// 统计排除刚注销会话后，机器上剩余的已登录交互式用户会话数
[[nodiscard]] inline uint32_t countRemainingInteractiveSessions(
    std::span<const SessionDescriptor> sessions,
    uint32_t excludedSessionId = kInvalidSessionId) noexcept {
    uint32_t count = 0;
    for (const auto& s : sessions) {
        if (isInteractiveLoggedInSession(s, excludedSessionId)) {
            ++count;
        }
    }
    return count;
}

/// 裁决收到 SERVICE_CONTROL_SESSIONCHANGE 时是否应当落盘停服：
/// - 仅在 WTS_SESSION_LOGOFF 且已无任何剩余登录用户会话时停服（覆盖单用户注销与快速启动混合关机）；
/// - 锁屏、解锁、远程断连、切屏、多用户仍有他人在登录态时一律保持运行。
[[nodiscard]] constexpr bool shouldStopOnSessionChange(
    DWORD eventType,
    uint32_t remainingInteractiveSessions) noexcept {
    return eventType == WTS_SESSION_LOGOFF && remainingInteractiveSessions == 0;
}

}  // namespace tools3000::service::lifecycle

#endif  // TOOLS3000_SERVICE_SERVICELIFECYCLEPOLICY_H

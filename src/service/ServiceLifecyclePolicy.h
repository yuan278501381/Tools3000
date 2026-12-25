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

#include <atomic>
#include <condition_variable>
#include <cstdint>
#include <memory>
#include <mutex>
#include <span>
#include <thread>
#include <utility>
#include <vector>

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

/// 空闲内存修剪锁内二次重检与合作式让权中止原因（防 Watchdog TOCTOU 竞态撞死活跃查询）
enum class IdleTrimAbortReason : uint8_t {
    Allowed = 0,
    ServiceStopping = 1,
    IndexNotReady = 2,
    FullResidentMode = 3,
    ActiveUserQuery = 4,
    BackgroundJobActive = 5,
    NotIdleLongEnough = 6,
    ActivityEpochAdvanced = 7,
};

[[nodiscard]] constexpr const char* idleTrimAbortReasonToString(IdleTrimAbortReason reason) noexcept {
    switch (reason) {
        case IdleTrimAbortReason::Allowed: return "allowed";
        case IdleTrimAbortReason::ServiceStopping: return "service_stopping";
        case IdleTrimAbortReason::IndexNotReady: return "index_not_ready";
        case IdleTrimAbortReason::FullResidentMode: return "full_resident_mode";
        case IdleTrimAbortReason::ActiveUserQuery: return "active_user_query";
        case IdleTrimAbortReason::BackgroundJobActive: return "background_job_active";
        case IdleTrimAbortReason::NotIdleLongEnough: return "not_idle_long_enough";
        case IdleTrimAbortReason::ActivityEpochAdvanced: return "activity_epoch_advanced";
        default: return "unknown";
    }
}

/// 计算单调时钟下的真实用户闲置时长（毫秒），免疫回绕与未初始化时间戳
[[nodiscard]] constexpr uint64_t computeElapsedIdleMs(
    uint64_t nowTickMs,
    uint64_t lastUserActivityTickMs) noexcept {
    return (lastUserActivityTickMs > 0ULL && nowTickMs > lastUserActivityTickMs)
        ? (nowTickMs - lastUserActivityTickMs)
        : 0ULL;
}

struct IdleTrimEligibilityInput {
    bool isManualTrim = false;
    bool serviceRunning = true;
    bool searchIndexReady = true;
    bool isFullResidentMode = false;
    int inFlightUserQueries = 0;
    bool rebuildInProgress = false;
    bool snapshotInProgress = false;
    int initialIndexWorkers = 0;
    int dynamicIndexWorkers = 0;
    uint64_t nowTickMs = 0;
    uint64_t lastUserActivityTickMs = 0;
    uint64_t trimThresholdMs = 0;
};

/// 锁内权威二次原子重检（Watchdog TOCTOU 根治单一事实源）：
/// - 手动修剪（isManualTrim == true）：遵循用户显式意图，不受闲置阈值或 FullResident 限制（仅要求服务运行中）；
/// - 自动后台修剪（isManualTrim == false）：在持有 g_MemoryTrimMutex 后实时重采样全部原子状态与单调时钟，
///   只要存在在途查询、索引/快照后台任务或实时闲置时长不足阈值，立即中止返回（零清缓存、零抢写锁、零工作集驱逐）。
[[nodiscard]] constexpr IdleTrimAbortReason evaluateIdleTrimEligibility(
    const IdleTrimEligibilityInput& in) noexcept {
    if (!in.serviceRunning) {
        return IdleTrimAbortReason::ServiceStopping;
    }
    if (in.isManualTrim) {
        return IdleTrimAbortReason::Allowed;
    }
    if (!in.searchIndexReady) {
        return IdleTrimAbortReason::IndexNotReady;
    }
    if (in.isFullResidentMode) {
        return IdleTrimAbortReason::FullResidentMode;
    }
    if (in.inFlightUserQueries > 0) {
        return IdleTrimAbortReason::ActiveUserQuery;
    }
    if (in.rebuildInProgress || in.snapshotInProgress ||
        in.initialIndexWorkers > 0 || in.dynamicIndexWorkers > 0) {
        return IdleTrimAbortReason::BackgroundJobActive;
    }
    if (computeElapsedIdleMs(in.nowTickMs, in.lastUserActivityTickMs) < in.trimThresholdMs) {
        return IdleTrimAbortReason::NotIdleLongEnough;
    }
    return IdleTrimAbortReason::Allowed;
}

[[nodiscard]] constexpr bool shouldProceedWithMemoryTrim(
    const IdleTrimEligibilityInput& in) noexcept {
    return evaluateIdleTrimEligibility(in) == IdleTrimAbortReason::Allowed;
}

struct CooperativeTrimCheckpointInput {
    bool isManualTrim = false;
    bool serviceRunning = true;
    int inFlightUserQueries = 0;
    bool rebuildInProgress = false;
    bool snapshotInProgress = false;
    int initialIndexWorkers = 0;
    int dynamicIndexWorkers = 0;
    uint64_t startActivityEpoch = 0;
    uint64_t currentActivityEpoch = 0;
};

/// 后台自动修剪多阶段合作式让权检查点（Cooperative Abort）：
/// 在清缓存、逐卷 MftParser 写锁、HeapCompact、SetProcessWorkingSetSizeEx 驱逐热页及切换冷态前逐段校验；
/// 只要中途有任意用户查询进入（inFlight > 0）或活动代次推进（currentEpoch != startEpoch），
/// 立即合作式让权中止，绝不在用户刚换回热页后又抽干工作集。
[[nodiscard]] constexpr IdleTrimAbortReason evaluateCooperativeTrimYield(
    const CooperativeTrimCheckpointInput& in) noexcept {
    if (!in.serviceRunning) {
        return IdleTrimAbortReason::ServiceStopping;
    }
    if (in.isManualTrim) {
        return IdleTrimAbortReason::Allowed;
    }
    if (in.inFlightUserQueries > 0) {
        return IdleTrimAbortReason::ActiveUserQuery;
    }
    if (in.currentActivityEpoch != in.startActivityEpoch) {
        return IdleTrimAbortReason::ActivityEpochAdvanced;
    }
    if (in.rebuildInProgress || in.snapshotInProgress ||
        in.initialIndexWorkers > 0 || in.dynamicIndexWorkers > 0) {
        return IdleTrimAbortReason::BackgroundJobActive;
    }
    return IdleTrimAbortReason::Allowed;
}

[[nodiscard]] constexpr bool shouldContinueCooperativeTrim(
    const CooperativeTrimCheckpointInput& in) noexcept {
    return evaluateCooperativeTrimYield(in) == IdleTrimAbortReason::Allowed;
}

/// 线程安全收口原语：禁止任何 `joinable()` 的 `std::thread` 未 join/detach 即析构
/// 触发 `std::terminate()` -> `ucrtbase.dll 0xc0000409 (BEX64)`。
inline void safeJoinThread(std::thread& t) noexcept {
    if (!t.joinable()) {
        return;
    }
    try {
        if (t.get_id() == std::this_thread::get_id()) {
            t.detach();
        } else {
            t.join();
        }
    } catch (...) {
        try {
            if (t.joinable()) {
                t.detach();
            }
        } catch (...) {
        }
    }
}

/// 单线程 RAII 退场守卫：即使所在作用域发生早退或 C++ 异常栈展开，
/// 仍先执行可选的停止钩子再安全 join，彻底杜绝未 join 线程析构触发 `0xc0000409`。
class ScopedThreadGuard {
public:
    ScopedThreadGuard() noexcept = default;
    explicit ScopedThreadGuard(std::thread&& t) noexcept : m_thread(std::move(t)) {}

    template <typename Fn, typename... Args>
    explicit ScopedThreadGuard(Fn&& fn, Args&&... args)
        : m_thread(std::forward<Fn>(fn), std::forward<Args>(args)...) {}

    ~ScopedThreadGuard() noexcept {
        join();
    }

    ScopedThreadGuard(const ScopedThreadGuard&) = delete;
    ScopedThreadGuard& operator=(const ScopedThreadGuard&) = delete;
    ScopedThreadGuard(ScopedThreadGuard&& other) noexcept
        : m_thread(std::move(other.m_thread)) {}
    ScopedThreadGuard& operator=(ScopedThreadGuard&& other) noexcept {
        if (this != &other) {
            join();
            m_thread = std::move(other.m_thread);
        }
        return *this;
    }

    [[nodiscard]] bool joinable() const noexcept { return m_thread.joinable(); }

    void join() noexcept {
        safeJoinThread(m_thread);
    }

private:
    std::thread m_thread;
};

/// 线程数组 RAII 退场守卫：保护 `pipeWorkers` / `indexThreads` / `rebuild workers` 等动态集合，
/// 在部分创建失败、早退或异常栈展开时自动安全 join 全部已启动线程。
class ScopedThreadVectorGuard {
public:
    ScopedThreadVectorGuard() noexcept = default;
    explicit ScopedThreadVectorGuard(size_t reserveCount) {
        m_threads.reserve(reserveCount);
    }

    ~ScopedThreadVectorGuard() noexcept {
        joinAll();
    }

    ScopedThreadVectorGuard(const ScopedThreadVectorGuard&) = delete;
    ScopedThreadVectorGuard& operator=(const ScopedThreadVectorGuard&) = delete;

    void reserve(size_t n) { m_threads.reserve(n); }
    [[nodiscard]] size_t size() const noexcept { return m_threads.size(); }
    [[nodiscard]] bool empty() const noexcept { return m_threads.empty(); }

    template <typename Fn, typename... Args>
    void emplace_back(Fn&& fn, Args&&... args) {
        m_threads.reserve(m_threads.size() + 1u);
        m_threads.emplace_back(std::forward<Fn>(fn), std::forward<Args>(args)...);
    }

    void joinAll() noexcept {
        for (auto& t : m_threads) {
            safeJoinThread(t);
        }
        m_threads.clear();
    }

private:
    std::vector<std::thread> m_threads;
};

/// 动态后台任务安全注册表（替代裸全局 `std::vector<std::thread>`）：
/// 1. 每次提交新任务前先将已完成线程移出锁外安全回收（零内存泄漏、零持锁 join 死锁）；
/// 2. 所有任务线程体强制套入 `try/catch (...)` 屏障，彻底阻断异常逃逸触发 `std::terminate()`；
/// 3. `shutdownAndJoinAll()` 持锁原子关闭接单开关，杜绝关停期与静态析构期有新线程挤入；
/// 4. 析构期兜底 `shutdownAndJoinAll()`，100% 免疫进程退出时的 `0xc0000409`。
class SafeDynamicThreadRegistry {
public:
    SafeDynamicThreadRegistry() noexcept = default;

    ~SafeDynamicThreadRegistry() noexcept {
        shutdownAndJoinAll();
    }

    SafeDynamicThreadRegistry(const SafeDynamicThreadRegistry&) = delete;
    SafeDynamicThreadRegistry& operator=(const SafeDynamicThreadRegistry&) = delete;

    void setAccepting(bool accepting) noexcept {
        try {
            std::lock_guard<std::mutex> lock(m_mutex);
            m_accepting = accepting;
        } catch (...) {
        }
    }

    [[nodiscard]] bool isAccepting() const noexcept {
        try {
            std::lock_guard<std::mutex> lock(m_mutex);
            return m_accepting;
        } catch (...) {
            return false;
        }
    }

    template <typename Fn>
    [[nodiscard]] bool tryLaunch(Fn&& task) noexcept {
        std::vector<std::thread> finishedToJoin;
        bool launched = false;
        try {
            auto done = std::make_shared<std::atomic<bool>>(false);
            std::lock_guard<std::mutex> lock(m_mutex);
            collectFinishedLocked(finishedToJoin);
            if (m_accepting) {
                m_workers.reserve(m_workers.size() + 1u);
                std::thread worker([fn = std::forward<Fn>(task), done]() mutable noexcept {
                    try {
                        fn();
                    } catch (...) {
                    }
                    done->store(true, std::memory_order_release);
                });
                m_workers.push_back(WorkerSlot{std::move(done), std::move(worker)});
                launched = true;
            }
        } catch (...) {
            launched = false;
        }
        for (auto& t : finishedToJoin) {
            safeJoinThread(t);
        }
        return launched;
    }

    void reapFinished() noexcept {
        std::vector<std::thread> finishedToJoin;
        try {
            std::lock_guard<std::mutex> lock(m_mutex);
            collectFinishedLocked(finishedToJoin);
        } catch (...) {
        }
        for (auto& t : finishedToJoin) {
            safeJoinThread(t);
        }
    }

    void shutdownAndJoinAll() noexcept {
        std::vector<std::thread> allToJoin;
        try {
            std::lock_guard<std::mutex> lock(m_mutex);
            m_accepting = false;
            allToJoin.reserve(m_workers.size());
            for (auto& slot : m_workers) {
                if (slot.thread.joinable()) {
                    allToJoin.push_back(std::move(slot.thread));
                }
            }
            m_workers.clear();
        } catch (...) {
        }
        for (auto& t : allToJoin) {
            safeJoinThread(t);
        }
    }

    [[nodiscard]] size_t trackedCount() const noexcept {
        try {
            std::lock_guard<std::mutex> lock(m_mutex);
            return m_workers.size();
        } catch (...) {
            return 0;
        }
    }

private:
    struct WorkerSlot {
        std::shared_ptr<std::atomic<bool>> done;
        std::thread thread;
    };

    void collectFinishedLocked(std::vector<std::thread>& outFinished) {
        for (auto it = m_workers.begin(); it != m_workers.end();) {
            if (!it->done || it->done->load(std::memory_order_acquire)) {
                if (it->thread.joinable()) {
                    outFinished.push_back(std::move(it->thread));
                }
                it = m_workers.erase(it);
            } else {
                ++it;
            }
        }
    }

    mutable std::mutex m_mutex;
    bool m_accepting = true;
    std::vector<WorkerSlot> m_workers;
};

}  // namespace tools3000::service::lifecycle

#endif  // TOOLS3000_SERVICE_SERVICELIFECYCLEPOLICY_H

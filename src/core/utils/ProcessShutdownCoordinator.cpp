// ─────────────────────────────────────────────────────────────────────────────
// ProcessShutdownCoordinator.cpp — 进程级关机分层次序与极速关机快车道实现
// ─────────────────────────────────────────────────────────────────────────────

#include "core/utils/ProcessShutdownCoordinator.h"
#include "core/config/ConfigManager.h"
#include "core/logger/Logger.h"

#include <algorithm>
#include <chrono>
#include <condition_variable>
#include <memory>
#include <thread>
#include <utility>

namespace tools3000::core {

namespace {

constexpr const wchar_t* kSearchServiceName = L"Tools3000_SearchService";
constexpr DWORD kScmStopMaxWaitMs = 1500;
constexpr DWORD kScmStopPollStepMs = 75;

void invokeNoThrow(const std::function<void()>& fn) noexcept {
    if (!fn) return;
    try {
        fn();
    } catch (...) {
    }
}

void defaultTerminateCurrentProcess(uint32_t exitCode) noexcept {
    TerminateProcess(GetCurrentProcess(), static_cast<UINT>(exitCode));
}

struct WatchdogContext {
    std::mutex mutex;
    std::condition_variable cv;
    bool cancelled = false;
    std::atomic<bool> terminateFired{false};
    std::function<void(uint32_t)> terminateFn;
};

}  // namespace

ProcessShutdownCoordinator::ProcessShutdownCoordinator() = default;
ProcessShutdownCoordinator::~ProcessShutdownCoordinator() = default;

ProcessShutdownCoordinator& ProcessShutdownCoordinator::instance() {
    static ProcessShutdownCoordinator inst;
    return inst;
}

bool ProcessShutdownCoordinator::applyProcessShutdownPriority(DWORD level) noexcept {
    return SetProcessShutdownParameters(level, SHUTDOWN_NORETRY) != FALSE;
}

bool ProcessShutdownCoordinator::shouldSkipCloudBackupOnExit(bool osShutdown) noexcept {
    return osShutdown;
}

bool ProcessShutdownCoordinator::shouldSkipScmServiceStopOnExit(bool osShutdown) noexcept {
    return osShutdown;
}

void ProcessShutdownCoordinator::stopSearchServiceOnExitIfConfigured(bool osShutdown) noexcept {
    if (shouldSkipScmServiceStopOnExit(osShutdown)) {
        return;
    }
    try {
        if (!ConfigManager::instance().get<bool>("/search/stopServiceOnExit", false)) {
            return;
        }
    } catch (...) {
        return;
    }

    SC_HANDLE scm = OpenSCManagerW(nullptr, nullptr, SC_MANAGER_CONNECT);
    if (!scm) {
        return;
    }
    struct ScmCloser {
        SC_HANDLE h = nullptr;
        ~ScmCloser() {
            if (h) CloseServiceHandle(h);
        }
    } scmGuard{scm};

    SC_HANDLE svc = OpenServiceW(scm, kSearchServiceName, SERVICE_QUERY_STATUS | SERVICE_STOP);
    if (!svc) {
        return;
    }
    ScmCloser svcGuard{svc};

    SERVICE_STATUS_PROCESS ssp{};
    DWORD bytesNeeded = 0;
    if (!QueryServiceStatusEx(
            svc, SC_STATUS_PROCESS_INFO, reinterpret_cast<LPBYTE>(&ssp), sizeof(ssp), &bytesNeeded)) {
        return;
    }
    if (ssp.dwCurrentState != SERVICE_RUNNING && ssp.dwCurrentState != SERVICE_START_PENDING) {
        return;
    }

    SERVICE_STATUS stopStatus{};
    if (!ControlService(svc, SERVICE_CONTROL_STOP, &stopStatus)) {
        const DWORD err = GetLastError();
        if (err != ERROR_SERVICE_NOT_ACTIVE) {
            LOG_WARN("Main: failed to request stop for Tools3000_SearchService on exit (err={})", err);
        }
        return;
    }

    bool stopped = (stopStatus.dwCurrentState == SERVICE_STOPPED);
    for (DWORD waited = 0; !stopped && waited < kScmStopMaxWaitMs; waited += kScmStopPollStepMs) {
        Sleep(kScmStopPollStepMs);
        SERVICE_STATUS_PROCESS pollSsp{};
        DWORD pollBytes = 0;
        if (!QueryServiceStatusEx(
                svc, SC_STATUS_PROCESS_INFO, reinterpret_cast<LPBYTE>(&pollSsp), sizeof(pollSsp), &pollBytes)) {
            break;
        }
        if (pollSsp.dwCurrentState == SERVICE_STOPPED) {
            stopped = true;
            break;
        }
    }
    if (stopped) {
        LOG_INFO("Main: Tools3000_SearchService stopped gracefully on app exit");
    } else {
        LOG_WARN("Main: timed out waiting for Tools3000_SearchService to stop on exit, proceeding with shutdown");
    }
}

void ProcessShutdownCoordinator::onQueryEndSession() noexcept {
    uint8_t expected = static_cast<uint8_t>(ShutdownState::Running);
    (void)m_state.compare_exchange_strong(
        expected,
        static_cast<uint8_t>(ShutdownState::QueryPending),
        std::memory_order_acq_rel,
        std::memory_order_acquire);
}

void ProcessShutdownCoordinator::onEndSession(bool ending, DWORD flags) noexcept {
    m_lastEndSessionFlags.store(flags, std::memory_order_release);
    if (ending) {
        m_state.store(static_cast<uint8_t>(ShutdownState::FastShutdownExecuting),
                      std::memory_order_release);
        return;
    }
    // 用户取消关机：仅当尚未进入不可逆 FastShutdownExecuting 时安全复位回 Running
    uint8_t expected = static_cast<uint8_t>(ShutdownState::QueryPending);
    (void)m_state.compare_exchange_strong(
        expected,
        static_cast<uint8_t>(ShutdownState::Running),
        std::memory_order_acq_rel,
        std::memory_order_acquire);
}

ShutdownState ProcessShutdownCoordinator::state() const noexcept {
    return static_cast<ShutdownState>(m_state.load(std::memory_order_acquire));
}

bool ProcessShutdownCoordinator::isOsShutdownInProgress() const noexcept {
    return state() != ShutdownState::Running;
}

bool ProcessShutdownCoordinator::isFastShutdownCompleted() const noexcept {
    return m_fastShutdownCompleted.load(std::memory_order_acquire);
}

void ProcessShutdownCoordinator::markFastShutdownCompleted() noexcept {
    m_fastShutdownCompleted.store(true, std::memory_order_release);
}

DWORD ProcessShutdownCoordinator::lastEndSessionFlags() const noexcept {
    return m_lastEndSessionFlags.load(std::memory_order_acquire);
}

void ProcessShutdownCoordinator::registerFastFlushCallback(const std::string& name,
                                                           std::function<void()> cb) {
    if (name.empty() || !cb) return;
    std::lock_guard<std::mutex> lock(m_flushCallbacksMutex);
    for (auto& entry : m_fastFlushCallbacks) {
        if (entry.name == name) {
            entry.callback = std::move(cb);
            return;
        }
    }
    m_fastFlushCallbacks.push_back(RegisteredFlushEntry{name, std::move(cb)});
}

void ProcessShutdownCoordinator::unregisterFastFlushCallback(const std::string& name) {
    if (name.empty()) return;
    std::lock_guard<std::mutex> lock(m_flushCallbacksMutex);
    m_fastFlushCallbacks.erase(
        std::remove_if(m_fastFlushCallbacks.begin(), m_fastFlushCallbacks.end(),
                       [&name](const RegisteredFlushEntry& entry) { return entry.name == name; }),
        m_fastFlushCallbacks.end());
}

void ProcessShutdownCoordinator::invokeRegisteredFastFlushCallbacks() noexcept {
    std::vector<std::function<void()>> snapshot;
    try {
        std::lock_guard<std::mutex> lock(m_flushCallbacksMutex);
        snapshot.reserve(m_fastFlushCallbacks.size());
        for (const auto& entry : m_fastFlushCallbacks) {
            if (entry.callback) {
                snapshot.push_back(entry.callback);
            }
        }
    } catch (...) {
        return;
    }
    for (const auto& fn : snapshot) {
        invokeNoThrow(fn);
    }
}

bool ProcessShutdownCoordinator::executeFastShutdown(const FastShutdownCallbacks& cbs,
                                                     uint32_t watchdogMs) {
    // 严格幂等门控：多窗口或并发线程收到 WM_ENDSESSION(TRUE) 时仅放行首次执行
    if (m_fastShutdownGate.test_and_set(std::memory_order_acq_rel)) {
        return false;
    }
    m_state.store(static_cast<uint8_t>(ShutdownState::FastShutdownExecuting),
                  std::memory_order_release);

    const bool hasCustomTerminate = static_cast<bool>(cbs.terminateFn);
    auto watchdogCtx = std::make_shared<WatchdogContext>();
    watchdogCtx->terminateFn = hasCustomTerminate
        ? cbs.terminateFn
        : std::function<void(uint32_t)>(defaultTerminateCurrentProcess);

    const uint32_t effectiveTimeoutMs = (watchdogMs == 0) ? 1u : watchdogMs;

    std::thread watchdogThread;
    try {
        watchdogThread = std::thread([watchdogCtx, effectiveTimeoutMs]() {
            std::unique_lock<std::mutex> lock(watchdogCtx->mutex);
            const bool cancelled = watchdogCtx->cv.wait_for(
                lock,
                std::chrono::milliseconds(effectiveTimeoutMs),
                [&watchdogCtx]() { return watchdogCtx->cancelled; });
            if (!cancelled && !watchdogCtx->terminateFired.exchange(true, std::memory_order_acq_rel)) {
                lock.unlock();
                try {
                    watchdogCtx->terminateFn(0);
                } catch (...) {
                }
            }
        });
        if (!hasCustomTerminate) {
            // 生产态立即 detach，保证即使主路径阻塞或提前终结进程也不触发 std::thread 析构 abort
            watchdogThread.detach();
        }
    } catch (...) {
        // 极端内存紧张导致无法创建看门狗线程时，仍继续直通快速关机序列
    }

    // 步骤 1：极速原子摘除全局底层钩子、WinEventHook、热键、托盘图标与定时器
    invokeNoThrow(cbs.detachHooksAndShell);

    // 步骤 2：本地原子刷盘（主控核心 + 插件已注册的零阻塞快速刷盘槽），严禁云备份或 SCM 轮询
    invokeNoThrow(cbs.flushLocalState);
    invokeRegisteredFastFlushCallbacks();

    // 步骤 3：标记干净关机哨兵并刷写日志缓冲
    invokeNoThrow(cbs.finalizeCleanMarkerAndLogs);
    markFastShutdownCompleted();

    // 取消看门狗并执行唯一一次终结调用（若看门狗已先超时触发，则不再二次调用）
    {
        std::lock_guard<std::mutex> lock(watchdogCtx->mutex);
        watchdogCtx->cancelled = true;
    }
    watchdogCtx->cv.notify_all();

    if (!watchdogCtx->terminateFired.exchange(true, std::memory_order_acq_rel)) {
        try {
            watchdogCtx->terminateFn(0);
        } catch (...) {
        }
    }

    if (watchdogThread.joinable()) {
        watchdogThread.join();
    }
    return true;
}

void ProcessShutdownCoordinator::resetForTest() noexcept {
    m_state.store(static_cast<uint8_t>(ShutdownState::Running), std::memory_order_release);
    m_fastShutdownGate.clear(std::memory_order_release);
    m_fastShutdownCompleted.store(false, std::memory_order_release);
    m_lastEndSessionFlags.store(0, std::memory_order_release);
}

void ProcessShutdownCoordinator::clearFastFlushCallbacksForTest() {
    std::lock_guard<std::mutex> lock(m_flushCallbacksMutex);
    m_fastFlushCallbacks.clear();
}

}  // namespace tools3000::core

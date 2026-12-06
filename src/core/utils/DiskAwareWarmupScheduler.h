#pragma once
// ─────────────────────────────────────────────────────────────────────────────
// DiskAwareWarmupScheduler.h — 纯净通用磁盘感知错峰预热与低内存响应原语
//
// 架构定位 (DIP / SRP / 零业务反向依赖 / 零连坐):
//   1. 本头文件属于纯通用核心层，不感知剪贴板、搜索、OCR 等任何具体业务；
//   2. 每个需要读盘预热或长保活抗 OOM 的模块（如 SlintClipboardWindow、未来
//      SlintSearchWindow）各自持有一个独立实例，关闭对应功能开关直接调用
//      cancel() 即可彻底中止并释放，绝不互相连坐；
//   3. 基于 Win32 CreateThreadpoolTimer 与 RegisterWaitForSingleObject(WT_EXECUTEONLYONCE)，
//      待机期 0 常驻空转线程，预热执行期自动挂起 THREAD_MODE_BACKGROUND_BEGIN
//      内核级低 CPU / 低磁盘 I/O 优先级，绝不抢占开机或前台交互带宽。
// ─────────────────────────────────────────────────────────────────────────────

#ifndef TOOLS3000_CORE_UTILS_DISK_AWARE_WARMUP_SCHEDULER_H
#define TOOLS3000_CORE_UTILS_DISK_AWARE_WARMUP_SCHEDULER_H

#ifndef NOMINMAX
#define NOMINMAX
#endif

#include "core/utils/WinUtils.h"

#include <windows.h>

#include <atomic>
#include <chrono>
#include <cstdint>
#include <functional>
#include <memory>
#include <mutex>

namespace tools3000::core {

enum class WarmupTaskStatus : uint8_t {
    Idle = 0,
    Scheduled = 1,
    Running = 2,
    Completed = 3,
    SkippedByGuard = 4,
    Cancelled = 5
};

[[nodiscard]] inline constexpr const char* warmupStatusToString(WarmupTaskStatus st) noexcept {
    switch (st) {
        case WarmupTaskStatus::Idle:           return "idle";
        case WarmupTaskStatus::Scheduled:      return "scheduled";
        case WarmupTaskStatus::Running:        return "running";
        case WarmupTaskStatus::Completed:      return "completed";
        case WarmupTaskStatus::SkippedByGuard: return "skipped_by_guard";
        case WarmupTaskStatus::Cancelled:      return "cancelled";
        default:                               return "idle";
    }
}

/// 单模块独立的错峰后台预热控制器（0 常驻线程，支持任意时刻无死锁安全取消）
class DiskAwareWarmupController {
public:
    DiskAwareWarmupController() = default;
    ~DiskAwareWarmupController() { cancel(); }

    DiskAwareWarmupController(const DiskAwareWarmupController&) = delete;
    DiskAwareWarmupController& operator=(const DiskAwareWarmupController&) = delete;

    /// 预约一次错峰低优先级后台预热；若已有在途预约则先安全取消旧预约
    /// @param delayMs        延迟毫秒数（0 表示立即排入线程池）
    /// @param shouldProceed  到期执行前二次门控（如检查对应功能总开关是否仍启用），返回 false 则零触盘直接跳过
    /// @param work           实际后台预热逻辑，入参 cancelled 为原子取消信号（支持长步骤中途让出）
    /// @param useBackgroundIo 是否自动切入 THREAD_MODE_BACKGROUND_BEGIN 后台低 I/O 优先级
    void schedule(
        uint32_t delayMs,
        std::function<bool()> shouldProceed,
        std::function<void(const std::atomic<bool>& cancelled)> work,
        bool useBackgroundIo = true) {
        cancel();

        auto task = std::make_shared<TaskState>();
        task->shouldProceed = std::move(shouldProceed);
        task->work = std::move(work);
        task->useBackgroundIo = useBackgroundIo;
        task->status.store(WarmupTaskStatus::Scheduled, std::memory_order_release);

        auto* rawHolder = new std::shared_ptr<TaskState>(task);
        PTP_TIMER timer = CreateThreadpoolTimer(&DiskAwareWarmupController::timerCallback, rawHolder, nullptr);
        if (!timer) {
            delete rawHolder;
            task->status.store(WarmupTaskStatus::Cancelled, std::memory_order_release);
            return;
        }

        {
            std::lock_guard<std::mutex> lock(m_mutex);
            m_task = task;
            m_timer = timer;
            m_callbackHolder = rawHolder;
        }

        FILETIME ft{};
        const int64_t due100ns = (delayMs == 0)
            ? -1LL
            : -static_cast<int64_t>(delayMs) * 10'000LL;
        ft.dwLowDateTime = static_cast<DWORD>(due100ns & 0xFFFFFFFFULL);
        ft.dwHighDateTime = static_cast<DWORD>((due100ns >> 32) & 0xFFFFFFFFULL);
        // windowLength = min(delayMs / 5, 2000ms) 允许系统批处理唤醒节能
        const DWORD coalesceWindow = (delayMs >= 1000u) ? (std::min)(delayMs / 5u, 2000u) : 0u;
        SetThreadpoolTimer(timer, &ft, 0, coalesceWindow);
    }

    /// 取消当前待执行/执行中的预热预约并等待线程池回调彻底退出（注意：切勿在 work 回调自身内部调用）
    void cancel() noexcept {
        PTP_TIMER timer = nullptr;
        std::shared_ptr<TaskState>* holder = nullptr;
        std::shared_ptr<TaskState> task;
        {
            std::lock_guard<std::mutex> lock(m_mutex);
            timer = m_timer;
            m_timer = nullptr;
            holder = m_callbackHolder;
            m_callbackHolder = nullptr;
            task = m_task;
        }

        if (task) {
            task->cancelled.store(true, std::memory_order_release);
            WarmupTaskStatus expected = WarmupTaskStatus::Scheduled;
            (void)task->status.compare_exchange_strong(
                expected, WarmupTaskStatus::Cancelled, std::memory_order_acq_rel);
        }

        if (timer) {
            SetThreadpoolTimer(timer, nullptr, 0, 0);
            WaitForThreadpoolTimerCallbacks(timer, TRUE);
            CloseThreadpoolTimer(timer);
        }
        delete holder;
    }

    [[nodiscard]] WarmupTaskStatus status() const noexcept {
        std::lock_guard<std::mutex> lock(m_mutex);
        return m_task ? m_task->status.load(std::memory_order_acquire) : WarmupTaskStatus::Idle;
    }

    [[nodiscard]] uint64_t lastElapsedUs() const noexcept {
        std::lock_guard<std::mutex> lock(m_mutex);
        return m_task ? m_task->elapsedUs.load(std::memory_order_acquire) : 0ULL;
    }

private:
    struct TaskState {
        std::atomic<bool> cancelled{false};
        std::atomic<WarmupTaskStatus> status{WarmupTaskStatus::Idle};
        std::atomic<uint64_t> elapsedUs{0};
        bool useBackgroundIo = true;
        std::function<bool()> shouldProceed;
        std::function<void(const std::atomic<bool>&)> work;
    };

    static void CALLBACK timerCallback(PTP_CALLBACK_INSTANCE, PVOID ctx, PTP_TIMER) {
        auto* holder = static_cast<std::shared_ptr<TaskState>*>(ctx);
        if (!holder || !(*holder)) return;
        std::shared_ptr<TaskState> state = *holder;

        if (state->cancelled.load(std::memory_order_acquire)) {
            state->status.store(WarmupTaskStatus::Cancelled, std::memory_order_release);
            return;
        }
        if (state->shouldProceed && !state->shouldProceed()) {
            state->status.store(WarmupTaskStatus::SkippedByGuard, std::memory_order_release);
            return;
        }

        state->status.store(WarmupTaskStatus::Running, std::memory_order_release);
        const auto t0 = std::chrono::steady_clock::now();
        {
            ScopedBackgroundIoPriority bgIo(state->useBackgroundIo);
            if (!state->cancelled.load(std::memory_order_acquire) && state->work) {
                try {
                    state->work(state->cancelled);
                } catch (...) {
                }
            }
        }
        const auto elapsed = std::chrono::duration_cast<std::chrono::microseconds>(
            std::chrono::steady_clock::now() - t0).count();
        state->elapsedUs.store(elapsed > 0 ? static_cast<uint64_t>(elapsed) : 0ULL, std::memory_order_release);
        state->status.store(
            state->cancelled.load(std::memory_order_acquire)
                ? WarmupTaskStatus::Cancelled
                : WarmupTaskStatus::Completed,
            std::memory_order_release);
    }

    mutable std::mutex m_mutex;
    PTP_TIMER m_timer = nullptr;
    std::shared_ptr<TaskState>* m_callbackHolder = nullptr;
    std::shared_ptr<TaskState> m_task;
};

/// 单模块独立的系统低内存压力内核观察器（0 轮询线程；WT_EXECUTEONLYONCE + 冷却重武装防电平风暴）
class LowMemoryPressureObserver {
public:
    LowMemoryPressureObserver() = default;
    ~LowMemoryPressureObserver() { stop(); }

    LowMemoryPressureObserver(const LowMemoryPressureObserver&) = delete;
    LowMemoryPressureObserver& operator=(const LowMemoryPressureObserver&) = delete;

    /// 启动内核级低内存监听；触发后自动进入 cooldownMs 冷却期，避免电平信号持续高电平导致风暴
    bool start(std::function<void()> onLowMemory, uint32_t cooldownMs = 60'000u) {
        stop();
        if (!onLowMemory) return false;

        HANDLE hMem = WinUtils::createLowMemoryNotification();
        if (!hMem || hMem == INVALID_HANDLE_VALUE) {
            return false;
        }

        auto state = std::make_shared<WatchState>();
        state->memHandle = hMem;
        state->onLowMemory = std::move(onLowMemory);
        state->cooldownMs = (std::max)(cooldownMs, 5'000u);

        {
            std::lock_guard<std::mutex> lock(m_mutex);
            m_state = state;
        }

        if (!armWaitLocked(state)) {
            stop();
            return false;
        }
        return true;
    }

    /// 停止监听并同步等待全部在途回调退出（不可在 onLowMemory 回调内部同步调用）
    void stop() noexcept {
        std::shared_ptr<WatchState> state;
        {
            std::lock_guard<std::mutex> lock(m_mutex);
            state = std::move(m_state);
        }
        if (!state) return;

        state->stopped.store(true, std::memory_order_release);

        HANDLE waitHandle = nullptr;
        PTP_TIMER rearmTimer = nullptr;
        std::shared_ptr<WatchState>* waitHolder = nullptr;
        std::shared_ptr<WatchState>* timerHolder = nullptr;
        {
            std::lock_guard<std::mutex> lock(state->syncMutex);
            waitHandle = state->waitHandle;
            state->waitHandle = nullptr;
            waitHolder = state->waitHolder;
            state->waitHolder = nullptr;
            rearmTimer = state->rearmTimer;
            state->rearmTimer = nullptr;
            timerHolder = state->timerHolder;
            state->timerHolder = nullptr;
        }

        if (rearmTimer) {
            SetThreadpoolTimer(rearmTimer, nullptr, 0, 0);
            WaitForThreadpoolTimerCallbacks(rearmTimer, TRUE);
            CloseThreadpoolTimer(rearmTimer);
        }
        delete timerHolder;

        if (waitHandle) {
            (void)UnregisterWaitEx(waitHandle, INVALID_HANDLE_VALUE);
        }
        delete waitHolder;

        if (state->memHandle && state->memHandle != INVALID_HANDLE_VALUE) {
            CloseHandle(state->memHandle);
            state->memHandle = nullptr;
        }
    }

    [[nodiscard]] bool isActive() const noexcept {
        std::lock_guard<std::mutex> lock(m_mutex);
        return m_state && !m_state->stopped.load(std::memory_order_acquire);
    }

private:
    struct WatchState {
        std::atomic<bool> stopped{false};
        std::mutex syncMutex;
        HANDLE memHandle = nullptr;
        HANDLE waitHandle = nullptr;
        std::shared_ptr<WatchState>* waitHolder = nullptr;
        PTP_TIMER rearmTimer = nullptr;
        std::shared_ptr<WatchState>* timerHolder = nullptr;
        uint32_t cooldownMs = 60'000u;
        std::function<void()> onLowMemory;
    };

    static bool armWaitLocked(const std::shared_ptr<WatchState>& state) noexcept {
        HANDLE prevWait = nullptr;
        std::shared_ptr<WatchState>* prevHolder = nullptr;
        {
            std::lock_guard<std::mutex> lock(state->syncMutex);
            if (state->stopped.load(std::memory_order_acquire) || !state->memHandle) {
                return false;
            }
            prevWait = state->waitHandle;
            state->waitHandle = nullptr;
            prevHolder = state->waitHolder;
            state->waitHolder = nullptr;
        }

        // 在锁外安全等待上一轮一次性注册回调彻底结束后再释放其上下文（绝不触发竞态悬空指针）
        if (prevWait) {
            (void)UnregisterWaitEx(prevWait, INVALID_HANDLE_VALUE);
        }
        delete prevHolder;

        std::lock_guard<std::mutex> lock(state->syncMutex);
        if (state->stopped.load(std::memory_order_acquire) || !state->memHandle) {
            return false;
        }

        auto* holder = new std::shared_ptr<WatchState>(state);
        HANDLE newWait = nullptr;
        if (!RegisterWaitForSingleObject(
                &newWait,
                state->memHandle,
                &LowMemoryPressureObserver::waitCallback,
                holder,
                INFINITE,
                WT_EXECUTEONLYONCE | WT_EXECUTELONGFUNCTION)) {
            delete holder;
            return false;
        }
        state->waitHandle = newWait;
        state->waitHolder = holder;
        return true;
    }

    static void CALLBACK waitCallback(PVOID ctx, BOOLEAN timerOrWaitFired) {
        if (timerOrWaitFired) return;
        auto* holder = static_cast<std::shared_ptr<WatchState>*>(ctx);
        if (!holder || !(*holder)) return;
        std::shared_ptr<WatchState> state = *holder;
        if (state->stopped.load(std::memory_order_acquire)) return;

        if (state->onLowMemory) {
            try {
                state->onLowMemory();
            } catch (...) {
            }
        }

        if (state->stopped.load(std::memory_order_acquire)) return;

        // 冷却后重新武装监听（避免低内存持续高电平时自旋）
        std::lock_guard<std::mutex> lock(state->syncMutex);
        if (state->stopped.load(std::memory_order_acquire)) return;
        if (!state->rearmTimer) {
            auto* tHolder = new std::shared_ptr<WatchState>(state);
            PTP_TIMER t = CreateThreadpoolTimer(&LowMemoryPressureObserver::rearmTimerCallback, tHolder, nullptr);
            if (!t) {
                delete tHolder;
                return;
            }
            state->rearmTimer = t;
            state->timerHolder = tHolder;
        }
        FILETIME ft{};
        const int64_t due100ns = -static_cast<int64_t>(state->cooldownMs) * 10'000LL;
        ft.dwLowDateTime = static_cast<DWORD>(due100ns & 0xFFFFFFFFULL);
        ft.dwHighDateTime = static_cast<DWORD>((due100ns >> 32) & 0xFFFFFFFFULL);
        SetThreadpoolTimer(state->rearmTimer, &ft, 0, 5000);
    }

    static void CALLBACK rearmTimerCallback(PTP_CALLBACK_INSTANCE, PVOID ctx, PTP_TIMER) {
        auto* holder = static_cast<std::shared_ptr<WatchState>*>(ctx);
        if (!holder || !(*holder)) return;
        std::shared_ptr<WatchState> state = *holder;
        if (state->stopped.load(std::memory_order_acquire)) return;
        (void)armWaitLocked(state);
    }

    mutable std::mutex m_mutex;
    std::shared_ptr<WatchState> m_state;
};

}  // namespace tools3000::core

#endif  // TOOLS3000_CORE_UTILS_DISK_AWARE_WARMUP_SCHEDULER_H

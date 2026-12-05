#include "core/events/MainThreadDispatcher.h"
#include "core/logger/Logger.h"

#include <atomic>
#include <condition_variable>
#include <deque>
#include <exception>
#include <memory>
#include <mutex>
#include <utility>

namespace tools3000::core {

struct MainThreadDispatcher::Impl {
    std::atomic<HWND> window{nullptr};
    std::atomic<DWORD> ownerThread{0};
    std::mutex mutex;
    std::deque<Task> tasks;
};

MainThreadDispatcher& MainThreadDispatcher::instance() {
    static MainThreadDispatcher dispatcher;
    return dispatcher;
}

void MainThreadDispatcher::initialize(HWND messageWindow) {
    Impl* impl = m_impl.load(std::memory_order_acquire);
    if (!impl) {
        auto* candidate = new Impl();
        Impl* expected = nullptr;
        if (!m_impl.compare_exchange_strong(expected, candidate, std::memory_order_acq_rel)) {
            delete candidate;
            impl = expected;
        } else {
            impl = candidate;
        }
    }
    {
        std::lock_guard lock(impl->mutex);
        impl->tasks.clear();
        impl->ownerThread.store(GetCurrentThreadId(), std::memory_order_release);
        impl->window.store(messageWindow, std::memory_order_release);
    }
}

void MainThreadDispatcher::shutdown() {
    Impl* impl = m_impl.load(std::memory_order_acquire);
    if (!impl) return;
    std::lock_guard lock(impl->mutex);
    impl->window.store(nullptr, std::memory_order_release);
    impl->ownerThread.store(0, std::memory_order_release);
    impl->tasks.clear();
}

bool MainThreadDispatcher::isOwnerThread() const {
    Impl* impl = m_impl.load(std::memory_order_acquire);
    return impl && impl->ownerThread.load(std::memory_order_acquire) == GetCurrentThreadId();
}

bool MainThreadDispatcher::isInitialized() const {
    Impl* impl = m_impl.load(std::memory_order_acquire);
    return impl && impl->ownerThread.load(std::memory_order_acquire) != 0;
}

bool MainThreadDispatcher::post(Task task) {
    if (!task) return false;
    if (isOwnerThread()) {
        task();
        return true;
    }
    return postDeferred(std::move(task));
}

bool MainThreadDispatcher::postDeferred(Task task) {
    if (!task) return false;
    Impl* impl = m_impl.load(std::memory_order_acquire);
    if (!impl) return false;

    if (!impl->window.load(std::memory_order_acquire)) return false;
    {
        std::lock_guard lock(impl->mutex);
        const HWND lockedWindow = impl->window.load(std::memory_order_relaxed);
        if (!lockedWindow) return false;
        const bool needWakeup = impl->tasks.empty();
        impl->tasks.push_back(std::move(task));
        if (needWakeup && !PostMessageW(lockedWindow, MessageId, 0, 0)) {
            impl->tasks.pop_back();
            LOG_ERROR("MainThreadDispatcher: PostMessageW failed, error={}", GetLastError());
            return false;
        }
    }
    return true;
}

bool MainThreadDispatcher::invoke(Task task) {
    if (!task) return false;
    if (!isInitialized() || isOwnerThread()) {
        task();
        return true;
    }

    struct InvokeState {
        std::mutex mutex;
        std::condition_variable cv;
        bool finished = false;
        bool executed = false;
        std::exception_ptr exception;
    };
    struct CompletionGuard {
        std::shared_ptr<InvokeState> state;
        explicit CompletionGuard(std::shared_ptr<InvokeState> s) : state(std::move(s)) {}
        CompletionGuard(const CompletionGuard&) = delete;
        CompletionGuard& operator=(const CompletionGuard&) = delete;
        ~CompletionGuard() {
            if (!state) return;
            {
                std::lock_guard lock(state->mutex);
                state->finished = true;
            }
            state->cv.notify_all();
        }
    };

    auto state = std::make_shared<InvokeState>();
    auto guard = std::make_shared<CompletionGuard>(state);
    const bool posted = postDeferred([fn = std::move(task), state, guard = std::move(guard)]() mutable {
        try {
            fn();
        } catch (...) {
            std::lock_guard lock(state->mutex);
            state->exception = std::current_exception();
        }
        {
            std::lock_guard lock(state->mutex);
            state->executed = true;
            state->finished = true;
        }
        state->cv.notify_all();
    });
    if (!posted) {
        return false;
    }

    std::exception_ptr capturedException;
    bool executed = false;
    {
        std::unique_lock lock(state->mutex);
        state->cv.wait(lock, [&state]() { return state->finished; });
        executed = state->executed;
        capturedException = state->exception;
    }
    if (capturedException) {
        std::rethrow_exception(capturedException);
    }
    return executed;
}

void MainThreadDispatcher::drain() {
    Impl* impl = m_impl.load(std::memory_order_acquire);
    if (!impl || !isOwnerThread()) return;
    std::deque<Task> tasks;
    {
        std::lock_guard lock(impl->mutex);
        tasks.swap(impl->tasks);
    }
    for (auto& task : tasks) {
        try {
            task();
        } catch (const std::exception& e) {
            LOG_ERROR("MainThreadDispatcher task failed: {}", e.what());
        } catch (...) {
            LOG_ERROR("MainThreadDispatcher task failed with unknown exception");
        }
    }
}

}  // namespace tools3000::core

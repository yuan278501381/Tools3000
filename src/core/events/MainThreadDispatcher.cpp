#include "core/events/MainThreadDispatcher.h"
#include "core/logger/Logger.h"
#include "core/utils/ReapableThreadSlot.h"
#include "core/utils/UiThreadJoin.h"

#include <atomic>
#include <condition_variable>
#include <deque>
#include <exception>
#include <memory>
#include <mutex>
#include <thread>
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

// ─────────────────────────────────────────────────────────────────────────────
// ReapableThreadSlot — 跨 DLL 零 EXITED_ZOMBIE 句柄单槽后台线程托管实现
// （全部回收闭包驻留于常驻 Tools3000Core.dll，永不向主线程投递插件 DLL 代码指针）
// ─────────────────────────────────────────────────────────────────────────────

struct ReapableThreadSlot::State {
    std::mutex mutex;
    std::jthread thread;
    uint64_t generation = 0;
    bool finished = true;
    std::atomic<uint64_t> autoReapedCount{0};
};

ReapableThreadSlot::ReapableThreadSlot()
    : m_state(std::make_shared<State>()) {}

ReapableThreadSlot::~ReapableThreadSlot() {
    join();
}

ReapableThreadSlot::ReapableThreadSlot(ReapableThreadSlot&&) noexcept = default;
ReapableThreadSlot& ReapableThreadSlot::operator=(ReapableThreadSlot&&) noexcept = default;

void ReapableThreadSlot::scheduleCoreReap(std::weak_ptr<State> weakState, uint64_t generation) noexcept {
    auto& dispatcher = MainThreadDispatcher::instance();
    if (!dispatcher.isInitialized()) {
        return;
    }
    // 重要：该 lambda 的代码段完全驻留于 Tools3000Core.dll，且仅持有 weak_ptr<State>，
    // 绝不引用任何插件 DLL 代码或业务对象，彻底免疫插件卸载与宿主析构竞态。
    (void)dispatcher.postDeferred([weakState = std::move(weakState), generation]() noexcept {
        auto state = weakState.lock();
        if (!state) {
            return;
        }
        std::jthread toJoin;
        {
            std::lock_guard lock(state->mutex);
            if (state->generation == generation &&
                state->finished &&
                state->thread.joinable() &&
                state->thread.get_id() != std::this_thread::get_id()) {
                toJoin = std::move(state->thread);
            }
        }
        if (toJoin.joinable()) {
            try {
                toJoin.join();
                state->autoReapedCount.fetch_add(1, std::memory_order_acq_rel);
            } catch (...) {
            }
        }
    });
}

void ReapableThreadSlot::launchInternal(StoppableTask task, bool requestStopPrevious, bool chainPrevious) {
    if (!m_state) {
        m_state = std::make_shared<State>();
    }
    auto state = m_state;

    std::jthread chainedPrev;
    if (chainPrevious) {
        std::lock_guard lock(state->mutex);
        if (state->thread.joinable()) {
            if (requestStopPrevious) {
                state->thread.request_stop();
            }
            if (state->thread.get_id() != std::this_thread::get_id()) {
                chainedPrev = std::move(state->thread);
            }
        }
        const uint64_t gen = ++state->generation;
        state->finished = false;
        std::weak_ptr<State> weakState = state;
        state->thread = std::jthread(
            [stateRef = state, weakState, gen, prev = std::move(chainedPrev),
             fn = std::move(task)](std::stop_token st) mutable {
                if (prev.joinable() && prev.get_id() != std::this_thread::get_id()) {
                    try {
                        prev.join();
                    } catch (...) {
                    }
                }
                struct FinishGuard {
                    std::shared_ptr<State> st;
                    std::weak_ptr<State> weak;
                    StoppableTask* taskPtr;
                    uint64_t generation;
                    ~FinishGuard() noexcept {
                        if (taskPtr) {
                            *taskPtr = nullptr;
                        }
                        if (st) {
                            {
                                std::lock_guard guardLock(st->mutex);
                                if (st->generation == generation) {
                                    st->finished = true;
                                }
                            }
                            st.reset();
                        }
                        ReapableThreadSlot::scheduleCoreReap(std::move(weak), generation);
                    }
                } finishGuard{std::move(stateRef), weakState, &fn, gen};
                try {
                    if (fn) {
                        fn(st);
                    }
                } catch (...) {
                }
            });
        return;
    }

    // 非链式模式：始终在锁外同步回收旧线程，严防持有 state->mutex 期间 join 死锁
    for (;;) {
        std::jthread prevToJoin;
        {
            std::lock_guard lock(state->mutex);
            if (state->thread.joinable()) {
                if (requestStopPrevious) {
                    state->thread.request_stop();
                }
                if (state->thread.get_id() != std::this_thread::get_id()) {
                    prevToJoin = std::move(state->thread);
                }
            }
            if (!prevToJoin.joinable()) {
                const uint64_t gen = ++state->generation;
                state->finished = false;
                std::weak_ptr<State> weakState = state;
                state->thread = std::jthread(
                    [stateRef = state, weakState, gen, fn = std::move(task)](std::stop_token st) mutable {
                        struct FinishGuard {
                            std::shared_ptr<State> st;
                            std::weak_ptr<State> weak;
                            StoppableTask* taskPtr;
                            uint64_t generation;
                            ~FinishGuard() noexcept {
                                if (taskPtr) {
                                    *taskPtr = nullptr;
                                }
                                if (st) {
                                    {
                                        std::lock_guard guardLock(st->mutex);
                                        if (st->generation == generation) {
                                            st->finished = true;
                                        }
                                    }
                                    st.reset();
                                }
                                ReapableThreadSlot::scheduleCoreReap(std::move(weak), generation);
                            }
                        } finishGuard{std::move(stateRef), weakState, &fn, gen};
                        try {
                            if (fn) {
                                fn(st);
                            }
                        } catch (...) {
                        }
                    });
                return;
            }
        }
        try {
            prevToJoin.join();
        } catch (...) {
        }
    }
}

void ReapableThreadSlot::start(StoppableTask task, bool requestStopPrevious) {
    launchInternal(std::move(task), requestStopPrevious, /*chainPrevious=*/false);
}

void ReapableThreadSlot::start(SimpleTask task, bool requestStopPrevious) {
    launchInternal(
        [fn = std::move(task)](std::stop_token) mutable {
            if (fn) fn();
        },
        requestStopPrevious,
        /*chainPrevious=*/false);
}

void ReapableThreadSlot::startChained(StoppableTask task, bool requestStopPrevious) {
    launchInternal(std::move(task), requestStopPrevious, /*chainPrevious=*/true);
}

void ReapableThreadSlot::startChained(SimpleTask task, bool requestStopPrevious) {
    launchInternal(
        [fn = std::move(task)](std::stop_token) mutable {
            if (fn) fn();
        },
        requestStopPrevious,
        /*chainPrevious=*/true);
}

void ReapableThreadSlot::requestStop() noexcept {
    if (!m_state) return;
    std::lock_guard lock(m_state->mutex);
    if (m_state->thread.joinable()) {
        m_state->thread.request_stop();
    }
}

void ReapableThreadSlot::join() noexcept {
    if (!m_state) return;
    std::jthread toJoin;
    {
        std::lock_guard lock(m_state->mutex);
        if (m_state->thread.joinable() &&
            m_state->thread.get_id() != std::this_thread::get_id()) {
            toJoin = std::move(m_state->thread);
        }
    }
    if (toJoin.joinable()) {
        try {
            toJoin.join();
        } catch (...) {
        }
    }
}

bool ReapableThreadSlot::joinWhilePumpingSentMessages(DWORD timeoutMs) noexcept {
    if (!m_state) return true;
    std::jthread toJoin;
    {
        std::lock_guard lock(m_state->mutex);
        if (m_state->thread.joinable() &&
            m_state->thread.get_id() != std::this_thread::get_id()) {
            toJoin = std::move(m_state->thread);
        }
    }
    if (!toJoin.joinable()) {
        return true;
    }
    try {
        return tools3000::core::joinWorkerWhilePumpingSentMessages(toJoin, timeoutMs);
    } catch (...) {
        return false;
    }
}

bool ReapableThreadSlot::reapIfFinished() noexcept {
    if (!m_state) return false;
    std::jthread toJoin;
    {
        std::lock_guard lock(m_state->mutex);
        if (m_state->finished &&
            m_state->thread.joinable() &&
            m_state->thread.get_id() != std::this_thread::get_id()) {
            toJoin = std::move(m_state->thread);
        }
    }
    if (!toJoin.joinable()) {
        return false;
    }
    try {
        toJoin.join();
        return true;
    } catch (...) {
        return false;
    }
}

bool ReapableThreadSlot::joinable() const noexcept {
    if (!m_state) return false;
    std::lock_guard lock(m_state->mutex);
    return m_state->thread.joinable();
}

bool ReapableThreadSlot::isFinished() const noexcept {
    if (!m_state) return true;
    std::lock_guard lock(m_state->mutex);
    return m_state->finished;
}

bool ReapableThreadSlot::isCurrentThread() const noexcept {
    if (!m_state) return false;
    std::lock_guard lock(m_state->mutex);
    return m_state->thread.joinable() &&
           m_state->thread.get_id() == std::this_thread::get_id();
}

uint64_t ReapableThreadSlot::autoReapedCount() const noexcept {
    if (!m_state) return 0;
    return m_state->autoReapedCount.load(std::memory_order_acquire);
}

}  // namespace tools3000::core

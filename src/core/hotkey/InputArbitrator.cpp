// ─────────────────────────────────────────────────────────────────────────────
// InputArbitrator.cpp — 全局统一输入仲裁总线实现
// ─────────────────────────────────────────────────────────────────────────────

#include "core/hotkey/InputArbitrator.h"
#include "core/hotkey/SharedInputCoherence.h"
#include "core/logger/Logger.h"

namespace tools3000::core {

static_assert(std::atomic<uint64_t>::is_always_lock_free,
              "atomic<uint64_t> must be lock-free on x64 and ARM64");
static_assert(std::atomic<uint32_t>::is_always_lock_free,
              "atomic<uint32_t> must be lock-free on x64 and ARM64");

namespace {

constexpr uint32_t deriveHostFlagsFromContext(uint64_t ctx) noexcept {
    return ((ctx & InputContextBits::kAnyCaptureSharedCoherenceMask) != 0ULL)
               ? kHostCoherenceFlagCaptureActive
               : 0u;
}

} // namespace

InputArbitrator::InputArbitrator() {
    for (size_t i = 0; i < kKeyboardSlotCount; ++i) {
        m_keyboardSlots[i].bypassContextMask.store(
            defaultKeyboardBypassMask(static_cast<KeyboardSlotId>(i)),
            std::memory_order_relaxed);
    }
    for (size_t i = 0; i < kMouseSlotCount; ++i) {
        m_mouseSlots[i].bypassContextMask.store(
            defaultMouseBypassMask(static_cast<MouseSlotId>(i)),
            std::memory_order_relaxed);
    }
}

InputArbitrator::~InputArbitrator() {
    clearKeyboardSlots();
    clearMouseSlots();
}

InputArbitrator& InputArbitrator::instance() {
    static InputArbitrator inst;
    return inst;
}

uint64_t InputArbitrator::contextBits() const noexcept {
    return m_contextBits.load(std::memory_order_acquire);
}

bool InputArbitrator::hasContextBit(uint64_t mask) const noexcept {
    return (m_contextBits.load(std::memory_order_acquire) & mask) != 0ULL;
}

bool InputArbitrator::hasAllContextBits(uint64_t mask) const noexcept {
    return (m_contextBits.load(std::memory_order_acquire) & mask) == mask;
}

void InputArbitrator::setContextBit(uint64_t mask, bool enabled) {
    if (mask == 0ULL) {
        return;
    }
    if (enabled) {
        updateContextBits(mask, 0ULL);
    } else {
        updateContextBits(0ULL, mask);
    }
}

void InputArbitrator::updateContextBits(uint64_t setMask, uint64_t clearMask) {
    bool triggerKeyboardReset = false;
    bool triggerMouseStatsReset = false;
    {
        std::lock_guard lock(m_contextWriteMutex);
        const uint64_t prev = m_contextBits.load(std::memory_order_acquire);
        const uint64_t next = (prev & ~clearMask) | setMask;
        if (next == prev) {
            return;
        }
        m_contextBits.store(next, std::memory_order_seq_cst);
        SharedInputCoherence::instance().syncHostContextFlags(deriveHostFlagsFromContext(next));

        const uint64_t risingBits = next & ~prev;
        triggerKeyboardReset =
            (risingBits & InputContextBits::kKeyboardTransientResetRisingMask) != 0ULL;
        triggerMouseStatsReset =
            ((prev ^ next) & InputContextBits::kFullscreenGestures) != 0ULL;
    }

    if (triggerKeyboardReset) {
        if (auto fn = m_keyboardTransientResetFn.load(std::memory_order_acquire)) {
            fn();
        }
    }
    if (triggerMouseStatsReset) {
        if (auto fn = m_mouseStatsResetFn.load(std::memory_order_acquire)) {
            fn();
        }
    }
}

uint32_t InputArbitrator::deriveSharedHostFlags() const noexcept {
    return deriveHostFlagsFromContext(m_contextBits.load(std::memory_order_acquire));
}

void InputArbitrator::resyncSharedCoherence() {
    std::lock_guard lock(m_contextWriteMutex);
    const uint64_t ctx = m_contextBits.load(std::memory_order_acquire);
    SharedInputCoherence::instance().syncHostContextFlags(deriveHostFlagsFromContext(ctx));
}

void InputArbitrator::setKeyboardTransientResetHook(TransientResetFn keyboardResetFn) noexcept {
    m_keyboardTransientResetFn.store(keyboardResetFn, std::memory_order_release);
}

void InputArbitrator::setMouseStatsResetHook(TransientResetFn mouseStatsResetFn) noexcept {
    m_mouseStatsResetFn.store(mouseStatsResetFn, std::memory_order_release);
}

uint64_t InputArbitrator::defaultKeyboardBypassMask(KeyboardSlotId id) noexcept {
    using namespace InputContextBits;
    switch (id) {
        case KeyboardSlotId::ScrollCaptureNav:
            return kKeyboardPaused | kNativeCaptureActive | kWindowPickerModal | kSystemInterruptionMask;
        case KeyboardSlotId::ActivityNotify:
            return kKeyboardPaused | kLocalHotkeysSuspendedMask | kWindowPickerModal | kSystemInterruptionMask;
        case KeyboardSlotId::OverlayNav:
            return kKeyboardPaused | kWindowPickerModal | kSystemInterruptionMask;
        case KeyboardSlotId::LowLevelKey:
            return kKeyboardPaused | kNativeCaptureActive | kWindowPickerModal | kSystemInterruptionMask;
        case KeyboardSlotId::ContextPriority:
        case KeyboardSlotId::KeyInterceptor:
            return kKeyboardPaused | kLocalHotkeysSuspendedMask | kWindowPickerModal | kSystemInterruptionMask;
        case KeyboardSlotId::DirectType:
        case KeyboardSlotId::ExplorerDirectType:
            return kKeyboardPaused | kLocalHotkeysSuspendedMask | kAnyCaptureOverlayMask |
                   kWindowPickerModal | kSystemInterruptionMask;
        case KeyboardSlotId::TripleSpaceObserve:
            return kKeyboardPaused | kNativeCaptureActive | kWindowPickerModal | kSystemInterruptionMask;
        case KeyboardSlotId::TextExpanderObserve:
            return kKeyboardPaused | kWindowPickerModal | kSystemInterruptionMask;
        case KeyboardSlotId::Count:
        default:
            return kKeyboardPaused | kWindowPickerModal | kSystemInterruptionMask;
    }
}

uint64_t InputArbitrator::defaultMouseBypassMask(MouseSlotId id) noexcept {
    using namespace InputContextBits;
    switch (id) {
        case MouseSlotId::ScrollCaptureWheel:
        case MouseSlotId::OverlayWheel:
        case MouseSlotId::HotZone:
            return kWindowPickerModal | kSystemInterruptionMask;
        case MouseSlotId::SelectionTranslateMouse:
            return kMousePaused | kRemoteSuspended | kAnyCaptureOverlayMask |
                   kWindowPickerModal | kSystemInterruptionMask;
        case MouseSlotId::RegionDrag:
        case MouseSlotId::MouseRemap:
        case MouseSlotId::PreIntercept:
        case MouseSlotId::Gesture:
        case MouseSlotId::RawMove:
        case MouseSlotId::MouseActivity:
            return kMousePaused | kFullscreenGestures | kWindowPickerModal | kSystemInterruptionMask;
        case MouseSlotId::Count:
        default:
            return kMousePaused | kFullscreenGestures | kWindowPickerModal | kSystemInterruptionMask;
    }
}

void InputArbitrator::reclaimKeyboardSlotsLocked() noexcept {
    if (m_activeKeyboardCalls.load(std::memory_order_seq_cst) == 0u) {
        for (auto& slot : m_keyboardSlots) {
            slot.retired.clear();
        }
    }
}

void InputArbitrator::reclaimMouseSlotsLocked() noexcept {
    if (m_activeMouseCalls.load(std::memory_order_seq_cst) == 0u) {
        for (auto& slot : m_mouseSlots) {
            slot.retired.clear();
        }
    }
}

void InputArbitrator::setKeyboardSlot(KeyboardSlotId id, KeyboardSlotCallback cb) {
    setKeyboardSlot(id, std::move(cb), defaultKeyboardBypassMask(id));
}

void InputArbitrator::setKeyboardSlot(
    KeyboardSlotId id,
    KeyboardSlotCallback cb,
    uint64_t bypassContextMask) {
    const size_t idx = static_cast<size_t>(id);
    if (idx >= kKeyboardSlotCount) {
        return;
    }
    std::lock_guard lock(m_keyboardSlotMutex);
    auto& slot = m_keyboardSlots[idx];
    if (slot.holder) {
        slot.retired.push_back(std::move(slot.holder));
    }
    if (cb) {
        slot.bypassContextMask.store(bypassContextMask, std::memory_order_relaxed);
        slot.holder = std::make_unique<KeyboardSlotCallback>(std::move(cb));
        slot.ptr.store(slot.holder.get(), std::memory_order_seq_cst);
    } else {
        slot.ptr.store(nullptr, std::memory_order_seq_cst);
        slot.bypassContextMask.store(defaultKeyboardBypassMask(id), std::memory_order_relaxed);
    }
    reclaimKeyboardSlotsLocked();
}

void InputArbitrator::clearKeyboardSlot(KeyboardSlotId id) {
    setKeyboardSlot(id, nullptr);
}

bool InputArbitrator::hasKeyboardSlot(KeyboardSlotId id) const noexcept {
    const size_t idx = static_cast<size_t>(id);
    if (idx >= kKeyboardSlotCount) {
        return false;
    }
    return m_keyboardSlots[idx].ptr.load(std::memory_order_acquire) != nullptr;
}

uint64_t InputArbitrator::keyboardSlotBypassMask(KeyboardSlotId id) const noexcept {
    const size_t idx = static_cast<size_t>(id);
    if (idx >= kKeyboardSlotCount) {
        return 0ULL;
    }
    return m_keyboardSlots[idx].bypassContextMask.load(std::memory_order_acquire);
}

void InputArbitrator::clearKeyboardSlots() {
    std::lock_guard lock(m_keyboardSlotMutex);
    for (size_t i = 0; i < kKeyboardSlotCount; ++i) {
        auto& slot = m_keyboardSlots[i];
        slot.ptr.store(nullptr, std::memory_order_seq_cst);
        slot.bypassContextMask.store(
            defaultKeyboardBypassMask(static_cast<KeyboardSlotId>(i)),
            std::memory_order_relaxed);
        if (slot.holder) {
            slot.retired.push_back(std::move(slot.holder));
        }
    }
    reclaimKeyboardSlotsLocked();
}

void InputArbitrator::reclaimRetiredKeyboardSlots() {
    std::lock_guard lock(m_keyboardSlotMutex);
    reclaimKeyboardSlotsLocked();
}

bool InputArbitrator::dispatchKeyboardSlot(
    KeyboardSlotId id,
    uint64_t ctx,
    const KBDLLHOOKSTRUCT& data,
    WPARAM wParam,
    ModKey mods) noexcept {
    const size_t idx = static_cast<size_t>(id);
    if (idx >= kKeyboardSlotCount) {
        return false;
    }
    const auto& slot = m_keyboardSlots[idx];
    auto* cb = slot.ptr.load(std::memory_order_acquire);
    if (!cb || !(*cb)) {
        return false;
    }
    if ((ctx & slot.bypassContextMask.load(std::memory_order_relaxed)) != 0ULL) {
        return false;
    }
    try {
        return (*cb)(data, wParam, mods);
    } catch (const std::exception& e) {
        LOG_ERROR("[InputArbitrator] Keyboard slot {} exception: {}", idx, e.what());
    } catch (...) {
        LOG_ERROR("[InputArbitrator] Keyboard slot {} unknown exception", idx);
    }
    return false;
}

void InputArbitrator::setMouseSlot(MouseSlotId id, MouseSlotCallback cb) {
    setMouseSlot(id, std::move(cb), defaultMouseBypassMask(id));
}

void InputArbitrator::setMouseSlot(
    MouseSlotId id,
    MouseSlotCallback cb,
    uint64_t bypassContextMask) {
    const size_t idx = static_cast<size_t>(id);
    if (idx >= kMouseSlotCount) {
        return;
    }
    std::lock_guard lock(m_mouseSlotMutex);
    auto& slot = m_mouseSlots[idx];
    if (slot.holder) {
        slot.retired.push_back(std::move(slot.holder));
    }
    if (cb) {
        slot.bypassContextMask.store(bypassContextMask, std::memory_order_relaxed);
        slot.holder = std::make_unique<MouseSlotCallback>(std::move(cb));
        slot.ptr.store(slot.holder.get(), std::memory_order_seq_cst);
    } else {
        slot.ptr.store(nullptr, std::memory_order_seq_cst);
        slot.bypassContextMask.store(defaultMouseBypassMask(id), std::memory_order_relaxed);
    }
    reclaimMouseSlotsLocked();
}

void InputArbitrator::clearMouseSlot(MouseSlotId id) {
    setMouseSlot(id, nullptr);
}

bool InputArbitrator::hasMouseSlot(MouseSlotId id) const noexcept {
    const size_t idx = static_cast<size_t>(id);
    if (idx >= kMouseSlotCount) {
        return false;
    }
    return m_mouseSlots[idx].ptr.load(std::memory_order_acquire) != nullptr;
}

uint64_t InputArbitrator::mouseSlotBypassMask(MouseSlotId id) const noexcept {
    const size_t idx = static_cast<size_t>(id);
    if (idx >= kMouseSlotCount) {
        return 0ULL;
    }
    return m_mouseSlots[idx].bypassContextMask.load(std::memory_order_acquire);
}

void InputArbitrator::clearMouseSlots() {
    std::lock_guard lock(m_mouseSlotMutex);
    for (size_t i = 0; i < kMouseSlotCount; ++i) {
        auto& slot = m_mouseSlots[i];
        slot.ptr.store(nullptr, std::memory_order_seq_cst);
        slot.bypassContextMask.store(
            defaultMouseBypassMask(static_cast<MouseSlotId>(i)),
            std::memory_order_relaxed);
        if (slot.holder) {
            slot.retired.push_back(std::move(slot.holder));
        }
    }
    reclaimMouseSlotsLocked();
}

void InputArbitrator::reclaimRetiredMouseSlots() {
    std::lock_guard lock(m_mouseSlotMutex);
    reclaimMouseSlotsLocked();
}

bool InputArbitrator::dispatchMouseSlot(
    MouseSlotId id,
    uint64_t ctx,
    int nCode,
    WPARAM wParam,
    const MSLLHOOKSTRUCT& data) noexcept {
    const size_t idx = static_cast<size_t>(id);
    if (idx >= kMouseSlotCount) {
        return false;
    }
    const auto& slot = m_mouseSlots[idx];
    auto* cb = slot.ptr.load(std::memory_order_acquire);
    if (!cb || !(*cb)) {
        return false;
    }
    if ((ctx & slot.bypassContextMask.load(std::memory_order_relaxed)) != 0ULL) {
        return false;
    }
    try {
        return (*cb)(nCode, wParam, data);
    } catch (const std::exception& e) {
        LOG_ERROR("[InputArbitrator] Mouse slot {} exception: {}", idx, e.what());
    } catch (...) {
        LOG_ERROR("[InputArbitrator] Mouse slot {} unknown exception", idx);
    }
    return false;
}

void InputArbitrator::enterKeyboardHookCall() noexcept {
    m_activeKeyboardCalls.fetch_add(1u, std::memory_order_seq_cst);
}

void InputArbitrator::leaveKeyboardHookCall() noexcept {
    m_activeKeyboardCalls.fetch_sub(1u, std::memory_order_seq_cst);
}

uint32_t InputArbitrator::activeKeyboardHookCalls() const noexcept {
    return m_activeKeyboardCalls.load(std::memory_order_seq_cst);
}

void InputArbitrator::enterMouseHookCall() noexcept {
    m_activeMouseCalls.fetch_add(1u, std::memory_order_seq_cst);
}

void InputArbitrator::leaveMouseHookCall() noexcept {
    m_activeMouseCalls.fetch_sub(1u, std::memory_order_seq_cst);
}

uint32_t InputArbitrator::activeMouseHookCalls() const noexcept {
    return m_activeMouseCalls.load(std::memory_order_seq_cst);
}

void InputArbitrator::fastDetachForOsShutdown() noexcept {
    // 绝不获取任何互斥锁、绝不释放堆内存；仅通过原子操作立即阻断全部钩子热路径派发
    m_contextBits.fetch_or(
        InputContextBits::kKeyboardPaused |
            InputContextBits::kMousePaused |
            InputContextBits::kSystemPowerSuspended,
        std::memory_order_seq_cst);
}

ScopedInputContextBit::ScopedInputContextBit(uint64_t mask)
    : m_mask(mask), m_active(mask != 0ULL) {
    if (m_active) {
        InputArbitrator::instance().setContextBit(m_mask, true);
    }
}

ScopedInputContextBit::~ScopedInputContextBit() {
    release();
}

void ScopedInputContextBit::release() {
    if (m_active) {
        m_active = false;
        InputArbitrator::instance().setContextBit(m_mask, false);
    }
}

} // namespace tools3000::core

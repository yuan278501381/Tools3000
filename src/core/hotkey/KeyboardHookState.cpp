// ─────────────────────────────────────────────────────────────────────────────
// KeyboardHookState.cpp — 底层键盘钩子暂停、全屏/远程挂起与叠加层可见性状态控制
//
// 版权声明: Copyright (c) 2026 Yy1 (yuan278501381). All rights reserved.
// ─────────────────────────────────────────────────────────────────────────────

#include "core/hotkey/KeyboardHook.h"

namespace tools3000::core {

void KeyboardHook::setPaused(bool paused) {
    m_paused.store(paused, std::memory_order_relaxed);
    if (paused) {
        m_physicalModBits.store(0, std::memory_order_release);
        m_softReleasedModMask.store(0, std::memory_order_release);
        m_softReleasedTickMs.store(0, std::memory_order_release);
        m_pendingModifierVk.store(0, std::memory_order_relaxed);
        m_comboTriggered.store(false, std::memory_order_relaxed);
        m_doubleTapResetPending.store(true, std::memory_order_release);
        {
            std::lock_guard hookLock(m_hookHotkeyMutex);
            m_pressedHookVks.clear();
        }
        {
            std::lock_guard ctxLock(m_contextConsumeMutex);
            m_consumedContextVks.clear();
            m_hasConsumedContextVk.store(false, std::memory_order_release);
        }
        clearConsumedTextExpanderVks();
        m_statsRepeatFilter.resetAll();
    }
}

bool KeyboardHook::isPaused() const {
    return m_paused.load(std::memory_order_relaxed);
}

void KeyboardHook::setFullscreenSuspended(bool suspended) {
    const bool prev = m_fullscreenSuspended.exchange(suspended, std::memory_order_acq_rel);
    if (prev == suspended) {
        return;
    }
    if (suspended) {
        m_physicalModBits.store(0, std::memory_order_release);
        m_softReleasedModMask.store(0, std::memory_order_release);
        m_softReleasedTickMs.store(0, std::memory_order_release);
        m_pendingModifierVk.store(0, std::memory_order_relaxed);
        m_comboTriggered.store(false, std::memory_order_relaxed);
        m_doubleTapResetPending.store(true, std::memory_order_release);
        {
            std::lock_guard hookLock(m_hookHotkeyMutex);
            m_pressedHookVks.clear();
            m_pressedHookVkTickMs.clear();
        }
        {
            std::lock_guard ctxLock(m_contextConsumeMutex);
            m_consumedContextVks.clear();
            m_hasConsumedContextVk.store(false, std::memory_order_release);
        }
        clearConsumedTextExpanderVks();
        m_statsRepeatFilter.resetAll();
    }
}

bool KeyboardHook::isFullscreenSuspended() const {
    return m_fullscreenSuspended.load(std::memory_order_relaxed);
}

void KeyboardHook::setRemoteSuspended(bool suspended) {
    m_remoteSuspended.store(suspended, std::memory_order_relaxed);
    if (suspended) {
        m_physicalModBits.store(0, std::memory_order_release);
        m_softReleasedModMask.store(0, std::memory_order_release);
        m_softReleasedTickMs.store(0, std::memory_order_release);
        m_pendingModifierVk.store(0, std::memory_order_relaxed);
        m_comboTriggered.store(false, std::memory_order_relaxed);
        m_doubleTapResetPending.store(true, std::memory_order_release);
        {
            std::lock_guard hookLock(m_hookHotkeyMutex);
            m_pressedHookVks.clear();
        }
        {
            std::lock_guard ctxLock(m_contextConsumeMutex);
            m_consumedContextVks.clear();
            m_hasConsumedContextVk.store(false, std::memory_order_release);
        }
        clearConsumedTextExpanderVks();
        m_statsRepeatFilter.resetAll();
    }
}

bool KeyboardHook::isRemoteSuspended() const {
    return m_remoteSuspended.load(std::memory_order_relaxed);
}

void KeyboardHook::setCaptureOverlayVisible(bool visible) noexcept {
    m_captureOverlayVisible.store(visible, std::memory_order_release);
}

void KeyboardHook::setScrollCaptureOverlayVisible(bool visible) noexcept {
    m_scrollCaptureOverlayVisible.store(visible, std::memory_order_release);
}

bool KeyboardHook::isAnyCaptureOverlayVisible() const noexcept {
    return m_captureOverlayVisible.load(std::memory_order_acquire) ||
           m_scrollCaptureOverlayVisible.load(std::memory_order_acquire);
}

void KeyboardHook::setScreenAnnotatorDrawing(bool drawing) noexcept {
    m_screenAnnotatorDrawing.store(drawing, std::memory_order_release);
}

bool KeyboardHook::isScreenAnnotatorDrawing() const noexcept {
    return m_screenAnnotatorDrawing.load(std::memory_order_acquire);
}

void KeyboardHook::resetStatsRepeatFilter() noexcept {
    m_statsRepeatFilter.resetAll();
}

} // namespace tools3000::core

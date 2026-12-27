// ─────────────────────────────────────────────────────────────────────────────
// KeyboardHookState.cpp — 底层键盘钩子暂停、全屏/远程挂起与叠加层可见性状态控制
//
// 版权声明: Copyright (c) 2026 Yy1 (yuan278501381). All rights reserved.
// ─────────────────────────────────────────────────────────────────────────────

#include "core/hotkey/KeyboardHook.h"
#include "core/hotkey/InputArbitrator.h"
#include "core/hotkey/InputContextBits.h"
#include "core/hotkey/SharedInputCoherence.h"

namespace tools3000::core {

FixedVkTtlTable::FixedVkTtlTable() noexcept = default;

void FixedVkTtlTable::insert(DWORD vk, uint64_t nowMs) noexcept {
    if (vk >= kSlotCount) {
        return;
    }
    const uint32_t ep = m_epoch.load(std::memory_order_acquire) & kEpochMask;
    const uint32_t safeEp = (ep == 0u) ? 1u : ep;
    const uint64_t packed = (static_cast<uint64_t>(safeEp) << 44) | (nowMs & kTickMask);
    m_slots[vk].store(packed, std::memory_order_release);
}

bool FixedVkTtlTable::consumeIfAlive(DWORD vk, uint64_t nowMs, uint64_t ttlMs) noexcept {
    if (vk >= kSlotCount) {
        return false;
    }
    const uint32_t ep = m_epoch.load(std::memory_order_acquire) & kEpochMask;
    const uint64_t peek = m_slots[vk].load(std::memory_order_acquire);
    if (peek == 0ULL || static_cast<uint32_t>(peek >> 44) != ep) {
        return false;
    }
    const uint64_t raw = m_slots[vk].exchange(0ULL, std::memory_order_acq_rel);
    if (raw == 0ULL || static_cast<uint32_t>(raw >> 44) != ep) {
        return false;
    }
    const uint64_t storedTick = raw & kTickMask;
    const uint64_t maskedNow = nowMs & kTickMask;
    return maskedNow >= storedTick && (maskedNow - storedTick) <= ttlMs;
}

bool FixedVkTtlTable::consumeIfPresent(DWORD vk) noexcept {
    if (vk >= kSlotCount) {
        return false;
    }
    const uint32_t ep = m_epoch.load(std::memory_order_acquire) & kEpochMask;
    const uint64_t peek = m_slots[vk].load(std::memory_order_acquire);
    if (peek == 0ULL || static_cast<uint32_t>(peek >> 44) != ep) {
        return false;
    }
    const uint64_t raw = m_slots[vk].exchange(0ULL, std::memory_order_acq_rel);
    return raw != 0ULL && static_cast<uint32_t>(raw >> 44) == ep;
}

bool FixedVkTtlTable::isAlive(DWORD vk, uint64_t nowMs, uint64_t ttlMs) const noexcept {
    if (vk >= kSlotCount) {
        return false;
    }
    const uint32_t ep = m_epoch.load(std::memory_order_acquire) & kEpochMask;
    const uint64_t raw = m_slots[vk].load(std::memory_order_acquire);
    if (raw == 0ULL || static_cast<uint32_t>(raw >> 44) != ep) {
        return false;
    }
    const uint64_t storedTick = raw & kTickMask;
    const uint64_t maskedNow = nowMs & kTickMask;
    return maskedNow >= storedTick && (maskedNow - storedTick) <= ttlMs;
}

bool FixedVkTtlTable::peekTickIfPresent(DWORD vk, uint64_t& outTickMs) const noexcept {
    if (vk >= kSlotCount) {
        return false;
    }
    const uint32_t ep = m_epoch.load(std::memory_order_acquire) & kEpochMask;
    const uint64_t raw = m_slots[vk].load(std::memory_order_acquire);
    if (raw == 0ULL || static_cast<uint32_t>(raw >> 44) != ep) {
        return false;
    }
    outTickMs = raw & kTickMask;
    return true;
}

void FixedVkTtlTable::clearKey(DWORD vk) noexcept {
    if (vk < kSlotCount) {
        m_slots[vk].store(0ULL, std::memory_order_release);
    }
}

void FixedVkTtlTable::clear() noexcept {
    uint32_t cur = m_epoch.load(std::memory_order_acquire);
    uint32_t next = 1u;
    do {
        next = (cur + 1u) & kEpochMask;
        if (next == 0u) {
            next = 1u;
        }
    } while (!m_epoch.compare_exchange_weak(
        cur, next, std::memory_order_release, std::memory_order_acquire));
}

namespace {
constexpr ULONG_PTR kInternalRemapperInjectedTag = 0x54334B52u;     // "T3KR"
constexpr ULONG_PTR kInternalPasteQueueInjectedTag = 0x54335051u;   // "T3PQ"
constexpr ULONG_PTR kInternalTextExpanderInjectedTag = 0x54334B54u; // "T3KT"
constexpr ULONG_PTR kInternalWindowKitFgUnlockTag = 0x54334647u;    // "T3FG"
constexpr uint64_t kStaleInjectedHookVkHealMs = 1500;
} // namespace

bool KeyboardHook::isInternalSyntheticKeyboardExtraInfo(ULONG_PTR extraInfo) noexcept {
    return extraInfo == kInternalKeyboardExtraInfoTag ||
           extraInfo == kInternalRemapperInjectedTag ||
           extraInfo == kInternalPasteQueueInjectedTag ||
           extraInfo == kInternalTextExpanderInjectedTag ||
           extraInfo == kInternalWindowKitFgUnlockTag;
}

bool KeyboardHook::isRemapperOutputExtraInfo(ULONG_PTR extraInfo) noexcept {
    return extraInfo == kRemapperOutputExtraInfoTag;
}

void KeyboardHook::suppressWinStartMenu() noexcept {
    // PowerToys / AutoHotkey 行业标准：在 WH_KEYBOARD_LL 消费带 Win 键的组合键后，
    // 注入未分配无害虚拟键码 0xE8 的 KEYUP，通知 Windows Shell 本次 Win 按压已参与组合键，
    // 彻底杜绝松开 Win 键时误弹「开始菜单」。
    INPUT maskInput{};
    maskInput.type = INPUT_KEYBOARD;
    maskInput.ki.wVk = 0xE8;
    maskInput.ki.dwFlags = KEYEVENTF_KEYUP;
    maskInput.ki.dwExtraInfo = kInternalKeyboardExtraInfoTag;
    SendInput(1, &maskInput, sizeof(INPUT));
}

void KeyboardHook::suppressAltMenuActivation() noexcept {
    // Windows win32k 菜单激活中和标准：在 Double+Alt 第 2 击按下触发瞬间，
    // 注入带内部魔术签名的无副作用未分配虚键 0xFC (VK_NONAME) Down+Up 脉冲（100% 被我方钩子入口忽略），
    // 通知内核本次 Alt 已参与组合键，彻底阻断松开 Alt 时向前台/目标窗口派发 WM_SYSCOMMAND(SC_KEYMENU) 触发菜单栏焦点或系统菜单循环。
    constexpr WORD kVkNoName = 0xFC;
    INPUT maskInputs[2]{};
    maskInputs[0].type = INPUT_KEYBOARD;
    maskInputs[0].ki.wVk = kVkNoName;
    maskInputs[0].ki.dwFlags = 0;
    maskInputs[0].ki.dwExtraInfo = kInternalKeyboardExtraInfoTag;
    maskInputs[1].type = INPUT_KEYBOARD;
    maskInputs[1].ki.wVk = kVkNoName;
    maskInputs[1].ki.dwFlags = KEYEVENTF_KEYUP;
    maskInputs[1].ki.dwExtraInfo = kInternalKeyboardExtraInfoTag;
    SendInput(2, maskInputs, sizeof(INPUT));
}

bool KeyboardHook::shouldAutoHealStalePressedHookVk(
    bool alreadyPressed,
    bool asyncKeyCurrentlyDown,
    bool isInjectedEvent,
    uint64_t nowTickMs,
    uint64_t pressedTickMs) noexcept {
    if (!alreadyPressed || asyncKeyCurrentlyDown) {
        return false;
    }
    if (!isInjectedEvent) {
        return true;
    }
    // 外部跨机键鼠/远控注入按键（如 oink/Barrier/Synergy）：
    // 短窗内 (<1500ms) 持续吞噬长按连击并保持单测连发兼容；超过 1500ms 且逻辑态已弹起则自愈防跨屏丢 KeyUp 卡死。
    return pressedTickMs != 0 && nowTickMs >= pressedTickMs &&
           (nowTickMs - pressedTickMs) >= kStaleInjectedHookVkHealMs;
}

uint8_t KeyboardHook::collapsePhysicalModBits(uint8_t physicalModBits) noexcept {
    uint8_t mask = 0;
    if (physicalModBits & (kPhysBitLCtrl | kPhysBitRCtrl))   mask |= kModMaskCtrl;
    if (physicalModBits & (kPhysBitLAlt | kPhysBitRAlt))     mask |= kModMaskAlt;
    if (physicalModBits & (kPhysBitLShift | kPhysBitRShift)) mask |= kModMaskShift;
    if (physicalModBits & (kPhysBitLWin | kPhysBitRWin))     mask |= kModMaskWin;
    return mask;
}

bool KeyboardHook::isTools3000CaptureProcessName(std::wstring_view imagePathOrName) noexcept {
    if (imagePathOrName.empty()) {
        return false;
    }
    const size_t slashPos = imagePathOrName.find_last_of(L"\\/");
    const std::wstring_view base = (slashPos == std::wstring_view::npos)
        ? imagePathOrName
        : imagePathOrName.substr(slashPos + 1);
    auto equalsAsciiIgnoreCase = [](std::wstring_view a, std::wstring_view b) noexcept -> bool {
        if (a.size() != b.size()) return false;
        for (size_t i = 0; i < a.size(); ++i) {
            wchar_t ca = a[i];
            wchar_t cb = b[i];
            if (ca >= L'A' && ca <= L'Z') ca = static_cast<wchar_t>(ca - L'A' + L'a');
            if (cb >= L'A' && cb <= L'Z') cb = static_cast<wchar_t>(cb - L'A' + L'a');
            if (ca != cb) return false;
        }
        return true;
    };
    return equalsAsciiIgnoreCase(base, L"Tools3000.exe") ||
           equalsAsciiIgnoreCase(base, L"Tools3000_GpuiHost.exe");
}

bool KeyboardHook::isConsumedContextVkAlive(uint64_t consumedTickMs, uint64_t nowTickMs) noexcept {
    return consumedTickMs != 0 && nowTickMs >= consumedTickMs &&
           (nowTickMs - consumedTickMs) <= kConsumedContextVkTtlMs;
}

bool KeyboardHook::isConsumedTextExpanderVkAlive(uint64_t consumedTickMs, uint64_t nowTickMs) noexcept {
    return consumedTickMs != 0 && nowTickMs >= consumedTickMs &&
           (nowTickMs - consumedTickMs) <= kConsumedTextExpanderVkTtlMs;
}

void KeyboardHook::clearConsumedTextExpanderVks() noexcept {
    m_consumedTextExpanderTable.clear();
}

uint8_t KeyboardHook::computeStalePhysicalModBitsToHeal(
    uint8_t curPhysBits,
    uint8_t liveLogicalMask,
    uint8_t softReleasedMask,
    uint64_t nowTickMs,
    uint64_t softReleasedTickMs,
    uint64_t lastPhysicalModDownTickMs) noexcept {
    if (curPhysBits == 0) {
        return 0;
    }
    const bool softWithinWindow =
        (softReleasedMask != 0) && (softReleasedTickMs != 0) && (nowTickMs >= softReleasedTickMs) &&
        ((nowTickMs - softReleasedTickMs) <= kSoftReleaseWindowMs);
    const bool softBeyondQuickHeal =
        (softReleasedTickMs == 0) || (nowTickMs < softReleasedTickMs) ||
        ((nowTickMs - softReleasedTickMs) >= kPhysicalModStaleHealMs);
    const bool physDownBeyondQuickHeal =
        (lastPhysicalModDownTickMs == 0) || (nowTickMs < lastPhysicalModDownTickMs) ||
        ((nowTickMs - lastPhysicalModDownTickMs) >= kPhysicalModStaleHealMs);
    const uint8_t effectiveSoftProtection =
        (softWithinWindow && !(softBeyondQuickHeal && physDownBeyondQuickHeal))
            ? softReleasedMask
            : 0;

    uint8_t staleMask = 0;
    if (!(liveLogicalMask & kModMaskCtrl)  && !(effectiveSoftProtection & kModMaskCtrl))  staleMask |= (kPhysBitLCtrl | kPhysBitRCtrl);
    if (!(liveLogicalMask & kModMaskAlt)   && !(effectiveSoftProtection & kModMaskAlt))   staleMask |= (kPhysBitLAlt | kPhysBitRAlt);
    if (!(liveLogicalMask & kModMaskShift) && !(effectiveSoftProtection & kModMaskShift)) staleMask |= (kPhysBitLShift | kPhysBitRShift);
    if (!(liveLogicalMask & kModMaskWin)   && !(effectiveSoftProtection & kModMaskWin))   staleMask |= (kPhysBitLWin | kPhysBitRWin);
    return static_cast<uint8_t>(curPhysBits & staleMask);
}

uint8_t KeyboardHook::resolveEffectiveModifierMask(
    uint8_t logicalModMask,
    uint8_t physicalModBits,
    uint8_t softReleasedModMask,
    bool softReleaseWithinWindow) noexcept {
    uint8_t effective = logicalModMask & (kModMaskCtrl | kModMaskAlt | kModMaskShift | kModMaskWin);
    if (softReleaseWithinWindow && softReleasedModMask != 0) {
        const uint8_t physCollapsed = collapsePhysicalModBits(physicalModBits);
        effective |= (softReleasedModMask & physCollapsed);
    }
    return effective;
}

void KeyboardHook::notifyModifiersSoftReleased(uint8_t modMask) noexcept {
    const uint8_t physCollapsed = collapsePhysicalModBits(m_physicalModBits.load(std::memory_order_acquire));
    const uint8_t validMask = modMask & physCollapsed;
    if (validMask == 0) {
        return;
    }
    m_softReleasedTickMs.store(GetTickCount64(), std::memory_order_release);
    m_softReleasedModMask.fetch_or(validMask, std::memory_order_acq_rel);
}

uint8_t KeyboardHook::physicalModifierBits() const noexcept {
    return m_physicalModBits.load(std::memory_order_acquire);
}

uint8_t KeyboardHook::physicalModifierBitsForTesting() const noexcept {
    return physicalModifierBits();
}

uint8_t KeyboardHook::softReleasedModifierMaskForTesting() const noexcept {
    return m_softReleasedModMask.load(std::memory_order_acquire);
}

uint64_t KeyboardHook::winStartMenuSuppressCountForTesting() const noexcept {
    return m_winStartMenuSuppressCount.load(std::memory_order_acquire);
}

void KeyboardHook::resetPhysicalModifierStateForTesting() noexcept {
    m_physicalModBits.store(0, std::memory_order_release);
    m_softReleasedModMask.store(0, std::memory_order_release);
    m_softReleasedTickMs.store(0, std::memory_order_release);
    m_lastPhysicalModDownTickMs.store(0, std::memory_order_release);
    m_winStartMenuSuppressCount.store(0, std::memory_order_release);
    m_testModifierMask.store(0, std::memory_order_relaxed);
    m_syntheticAltGrCtrlDown.store(false, std::memory_order_relaxed);
    m_realLCtrlDown.store(false, std::memory_order_relaxed);
    m_realRCtrlDown.store(false, std::memory_order_relaxed);
    m_pressedHookVkTable.clear();
    m_lastSeenSidecarAltComboSeq.store(SharedInputCoherence::instance().altComboSeq(), std::memory_order_release);
    m_doubleTapResetPending.store(true, std::memory_order_release);
    m_statsRepeatFilter.resetAll();
}

void KeyboardHook::onContextTransientReset() noexcept {
    instance().resetTransientKeyState();
}

void KeyboardHook::resetTransientKeyState() noexcept {
    m_physicalModBits.store(0, std::memory_order_release);
    m_softReleasedModMask.store(0, std::memory_order_release);
    m_softReleasedTickMs.store(0, std::memory_order_release);
    m_pendingModifierVk.store(0, std::memory_order_relaxed);
    m_comboTriggered.store(false, std::memory_order_relaxed);
    m_doubleTapResetPending.store(true, std::memory_order_release);
    m_pressedHookVkTable.clear();
    m_consumedContextTable.clear();
    m_consumedTextExpanderTable.clear();
    m_statsRepeatFilter.resetAll();
}

void KeyboardHook::setPaused(bool paused) {
    InputArbitrator::instance().setContextBit(InputContextBits::kKeyboardPaused, paused);
}

bool KeyboardHook::isPaused() const {
    return InputArbitrator::instance().hasContextBit(InputContextBits::kKeyboardPaused);
}

void KeyboardHook::setFullscreenSuspended(bool suspended) {
    InputArbitrator::instance().setContextBit(InputContextBits::kFullscreenKeyboard, suspended);
}

bool KeyboardHook::isFullscreenSuspended() const {
    return InputArbitrator::instance().hasContextBit(InputContextBits::kFullscreenKeyboard);
}

void KeyboardHook::setRemoteSuspended(bool suspended) {
    InputArbitrator::instance().setContextBit(InputContextBits::kRemoteSuspended, suspended);
}

bool KeyboardHook::isRemoteSuspended() const {
    return InputArbitrator::instance().hasContextBit(InputContextBits::kRemoteSuspended);
}

void KeyboardHook::setCaptureOverlayVisible(bool visible) noexcept {
    InputArbitrator::instance().setContextBit(InputContextBits::kCaptureOverlayVisible, visible);
}

void KeyboardHook::setScrollCaptureOverlayVisible(bool visible) noexcept {
    InputArbitrator::instance().setContextBit(InputContextBits::kScrollCaptureOverlayVisible, visible);
}

bool KeyboardHook::isAnyCaptureOverlayVisible() const noexcept {
    return InputArbitrator::instance().hasContextBit(InputContextBits::kAnyCaptureOverlayMask);
}

void KeyboardHook::setScreenAnnotatorDrawing(bool drawing) noexcept {
    InputArbitrator::instance().setContextBit(InputContextBits::kScreenAnnotatorDrawing, drawing);
}

bool KeyboardHook::isScreenAnnotatorDrawing() const noexcept {
    return InputArbitrator::instance().hasContextBit(InputContextBits::kScreenAnnotatorDrawing);
}

void KeyboardHook::resetStatsRepeatFilter() noexcept {
    m_statsRepeatFilter.resetAll();
}

} // namespace tools3000::core

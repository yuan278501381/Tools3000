#include "core/hotkey/KeyboardHook.h"
#include "core/hotkey/ContextualShortcutPolicy.h"
#include "core/hotkey/HotkeyManager.h"
#include "core/hotkey/HotkeyPolicy.h"
#include "core/hotkey/SharedInputCoherence.h"
#include "core/events/MainThreadDispatcher.h"
#include "core/logger/Logger.h"
#include "core/stats/StatsManager.h"
#include "core/config/ConfigManager.h"
#include "core/utils/UiThreadJoin.h"
#include <vector>
#include <string>
#include <format>
#include <mutex>
#include <chrono>

namespace tools3000::core {

static_assert(KeyPressRepeatFilter::kMaxTrackedSlots == StatsManager::kTrackedKeySlotCount,
              "KeyPressRepeatFilter slot count must match StatsManager::kTrackedKeySlotCount");

namespace {
constexpr uint8_t kPhysBitLCtrl  = KeyboardHook::kPhysBitLCtrl;
constexpr uint8_t kPhysBitRCtrl  = KeyboardHook::kPhysBitRCtrl;
constexpr uint8_t kPhysBitLAlt   = KeyboardHook::kPhysBitLAlt;
constexpr uint8_t kPhysBitRAlt   = KeyboardHook::kPhysBitRAlt;
constexpr uint8_t kPhysBitLShift = KeyboardHook::kPhysBitLShift;
constexpr uint8_t kPhysBitRShift = KeyboardHook::kPhysBitRShift;
constexpr uint8_t kPhysBitLWin   = KeyboardHook::kPhysBitLWin;
constexpr uint8_t kPhysBitRWin   = KeyboardHook::kPhysBitRWin;
constexpr ULONG_PTR kInternalRemapperInjectedTag = 0x54334B52u;    // "T3KR"
constexpr ULONG_PTR kInternalPasteQueueInjectedTag = 0x54335051u;  // "T3PQ"
constexpr ULONG_PTR kInternalTextExpanderInjectedTag = 0x54334B54u; // "T3KT"
constexpr ULONG_PTR kInternalWindowKitFgUnlockTag = 0x54334647u;   // "T3FG"
constexpr ULONG_PTR kTestInjectedExtraInfoTag = 0x54455354u;       // "TEST"
// 仅在进程内 KeyboardHook::injectTestKeyEvent 同步直调 lowLevelKeyboardProc 期间为 true：
// 严格区分“纯单元测试合成事件（仅读 m_testModifierMask，免疫宿主机物理按键）”与“实机 E2E 通过 OS SendInput 注入的带 TEST 标签按键（需读取 OS GetAsyncKeyState）”。
thread_local bool g_inDirectUnitTestInject = false;
struct ScopedDirectUnitTestInject {
    bool prev;
    ScopedDirectUnitTestInject() noexcept : prev(g_inDirectUnitTestInject) { g_inDirectUnitTestInject = true; }
    ~ScopedDirectUnitTestInject() noexcept { g_inDirectUnitTestInject = prev; }
};
constexpr uint64_t kStaleInjectedHookVkHealMs = 1500;
constexpr uint64_t kNativeCaptureConsumedKeyUpTtlMs = 2000;
constexpr UINT kMsgKeyboardHookHealthProbe = WM_APP + 0x37;

inline int64_t queryQpcNow() noexcept {
    LARGE_INTEGER li{};
    QueryPerformanceCounter(&li);
    return li.QuadPart;
}

inline uint64_t qpcDeltaToMs(int64_t startQpc, int64_t endQpc) noexcept {
    if (endQpc <= startQpc) {
        return 0;
    }
    static const int64_t kFreq = []() noexcept {
        LARGE_INTEGER li{};
        QueryPerformanceFrequency(&li);
        return (li.QuadPart > 0) ? li.QuadPart : 10000000LL;
    }();
    return static_cast<uint64_t>(((endQpc - startQpc) * 1000LL) / kFreq);
}

const char* hookHealthStatusReasonName(KeyboardHook::HookHealthStatus status) noexcept {
    switch (status) {
        case KeyboardHook::HookHealthStatus::NotInstalled: return "not_installed";
        case KeyboardHook::HookHealthStatus::Healthy: return "healthy";
        case KeyboardHook::HookHealthStatus::HandleMissing: return "handle_missing";
        case KeyboardHook::HookHealthStatus::ThreadExited: return "thread_exited";
        case KeyboardHook::HookHealthStatus::ThreadUnresponsive: return "thread_unresponsive";
        case KeyboardHook::HookHealthStatus::StaleOnExternalKeyTrigger: return "stale_on_external_key_trigger";
    }
    return "unknown";
}

/// 亚毫秒零阻塞判断当前前台窗口是否属于 Tools3000 自身进程（Tools3000.exe / Tools3000_GpuiHost.exe）。
/// 使用无锁 1-entry 原子缓存 (pid << 1 | isOwn)，同一前台窗口期间仅 ~10ns 零系统调用。
bool isForegroundTools3000Process() noexcept {
    const HWND fg = GetForegroundWindow();
    if (!fg) {
        return false;
    }
    DWORD fgPid = 0;
    (void)GetWindowThreadProcessId(fg, &fgPid);
    if (fgPid == 0) {
        return false;
    }
    if (fgPid == GetCurrentProcessId()) {
        return true;
    }

    static std::atomic<uint64_t> s_cachedPidResult{0};
    const uint64_t cached = s_cachedPidResult.load(std::memory_order_acquire);
    if ((cached >> 1) == static_cast<uint64_t>(fgPid)) {
        return (cached & 1ULL) != 0;
    }

    bool isOwn = false;
    HANDLE proc = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, FALSE, fgPid);
    if (proc) {
        wchar_t pathBuf[MAX_PATH]{};
        DWORD len = static_cast<DWORD>(std::size(pathBuf));
        if (QueryFullProcessImageNameW(proc, 0, pathBuf, &len) != FALSE && len > 0) {
            isOwn = KeyboardHook::isTools3000CaptureProcessName(std::wstring_view(pathBuf, len));
        }
        CloseHandle(proc);
    }
    s_cachedPidResult.store((static_cast<uint64_t>(fgPid) << 1) | (isOwn ? 1ULL : 0ULL),
                            std::memory_order_release);
    return isOwn;
}

uint8_t queryLiveLogicalModMask(uint8_t testMods) noexcept {
    uint8_t logicalMask = 0;
    if (((GetAsyncKeyState(VK_CONTROL) & 0x8000) != 0) || ((testMods & KeyboardHook::kModMaskCtrl) != 0)) {
        logicalMask |= KeyboardHook::kModMaskCtrl;
    }
    if (((GetAsyncKeyState(VK_MENU) & 0x8000) != 0) || ((testMods & KeyboardHook::kModMaskAlt) != 0)) {
        logicalMask |= KeyboardHook::kModMaskAlt;
    }
    if (((GetAsyncKeyState(VK_SHIFT) & 0x8000) != 0) || ((testMods & KeyboardHook::kModMaskShift) != 0)) {
        logicalMask |= KeyboardHook::kModMaskShift;
    }
    if (((GetAsyncKeyState(VK_LWIN) & 0x8000) != 0) ||
        ((GetAsyncKeyState(VK_RWIN) & 0x8000) != 0) ||
        ((testMods & KeyboardHook::kModMaskWin) != 0)) {
        logicalMask |= KeyboardHook::kModMaskWin;
    }
    return logicalMask;
}

uint8_t physicalBitForVk(DWORD vk) noexcept {
    switch (vk) {
        case VK_LCONTROL: return kPhysBitLCtrl;
        case VK_RCONTROL: return kPhysBitRCtrl;
        case VK_LMENU:    return kPhysBitLAlt;
        case VK_RMENU:    return kPhysBitRAlt;
        case VK_LSHIFT:   return kPhysBitLShift;
        case VK_RSHIFT:   return kPhysBitRShift;
        case VK_LWIN:     return kPhysBitLWin;
        case VK_RWIN:     return kPhysBitRWin;
        default:          return 0;
    }
}

uint8_t modMaskForPhysicalBit(uint8_t physBit) noexcept {
    if (physBit & (kPhysBitLCtrl | kPhysBitRCtrl))   return KeyboardHook::kModMaskCtrl;
    if (physBit & (kPhysBitLAlt | kPhysBitRAlt))     return KeyboardHook::kModMaskAlt;
    if (physBit & (kPhysBitLShift | kPhysBitRShift)) return KeyboardHook::kModMaskShift;
    if (physBit & (kPhysBitLWin | kPhysBitRWin))     return KeyboardHook::kModMaskWin;
    return 0;
}

uint8_t doubleTapMaskFromModKey(ModKey mod) noexcept {
    if (mod == ModKey::Ctrl)  return DoubleTapConstants::kCtrlMask;
    if (mod == ModKey::Alt)   return DoubleTapConstants::kAltMask;
    if (mod == ModKey::Shift) return DoubleTapConstants::kShiftMask;
    return 0;
}

ModKey modKeyFromDoubleTap(DoubleTapModifier mod) noexcept {
    switch (mod) {
        case DoubleTapModifier::Ctrl:  return ModKey::Ctrl;
        case DoubleTapModifier::Alt:   return ModKey::Alt;
        case DoubleTapModifier::Shift: return ModKey::Shift;
        default:                       return ModKey::None;
    }
}
} // namespace

KeyboardHook::KeyboardHook() {
    if (const auto def = HotkeyDef::fromString(kDefaultSearchPreviewShortcut); def.has_value()) {
        m_packedSearchPreviewShortcut.store(packAtomicHotkey(*def), std::memory_order_relaxed);
    }
}

KeyboardHook::~KeyboardHook() {
    uninstall();
    clearCallbacks();
    if (m_healthProbeEvent) {
        CloseHandle(m_healthProbeEvent);
        m_healthProbeEvent = nullptr;
    }
}

KeyboardHook& KeyboardHook::instance() {
    static KeyboardHook inst;
    return inst;
}

bool KeyboardHook::isInstalled() const {
    return m_hookHandle.load(std::memory_order_acquire) != nullptr;
}

uint64_t KeyboardHook::lastHookEventTickMs() const noexcept {
    return m_lastHookEventTickMs.load(std::memory_order_acquire);
}

uint64_t KeyboardHook::slowCallbackCount() const noexcept {
    return m_slowCallbackCount.load(std::memory_order_acquire);
}

uint64_t KeyboardHook::downstreamSlowCallbackCount() const noexcept {
    return m_downstreamSlowCallbackCount.load(std::memory_order_acquire);
}

uint64_t KeyboardHook::reinstallCount() const noexcept {
    return m_reinstallCount.load(std::memory_order_acquire);
}

void KeyboardHook::setLastHookEventTickMsForTesting(uint64_t tickMs) noexcept {
    m_lastHookEventTickMs.store(tickMs, std::memory_order_release);
    m_lastInstallTickMs.store(tickMs, std::memory_order_release);
}

void KeyboardHook::resetHealthCheckStateForTesting() noexcept {
    m_lastAutoReinstallTickMs.store(0, std::memory_order_release);
    m_lastSlowLogTickMs.store(0, std::memory_order_release);
    m_lastDownstreamSlowLogTickMs.store(0, std::memory_order_release);
    m_slowCallbackCount.store(0, std::memory_order_release);
    m_downstreamSlowCallbackCount.store(0, std::memory_order_release);
    m_reinstallCount.store(0, std::memory_order_release);
}

KeyboardHook::HookHealthStatus KeyboardHook::evaluateExternalTriggerHealth(
    bool installed,
    uint64_t nowMs,
    uint64_t lastEventMs,
    uint64_t lastInstallMs,
    uint64_t staleThresholdMs) noexcept {
    if (!installed) {
        return HookHealthStatus::NotInstalled;
    }
    const uint64_t anchorMs = (lastEventMs >= lastInstallMs) ? lastEventMs : lastInstallMs;
    if (anchorMs == 0 || nowMs < anchorMs || (nowMs - anchorMs) < staleThresholdMs) {
        return HookHealthStatus::Healthy;
    }
    return HookHealthStatus::StaleOnExternalKeyTrigger;
}

KeyboardHook::HookHealthStatus KeyboardHook::evaluateFocusRestoreHealth(
    bool desiredInstalled,
    bool hasHookHandle,
    bool hasThreadId,
    bool threadAlive,
    bool probeResponded,
    bool callbackActiveOrRecentEvent) noexcept {
    if (!desiredInstalled && !hasHookHandle && !hasThreadId) {
        return HookHealthStatus::NotInstalled;
    }
    if (!hasHookHandle || !hasThreadId) {
        return HookHealthStatus::HandleMissing;
    }
    if (!threadAlive) {
        return HookHealthStatus::ThreadExited;
    }
    if (!probeResponded && !callbackActiveOrRecentEvent) {
        return HookHealthStatus::ThreadUnresponsive;
    }
    return HookHealthStatus::Healthy;
}

KeyboardHook::HookLatencySeverity KeyboardHook::classifyHookLatency(
    uint64_t selfElapsedMs,
    uint64_t downstreamElapsedMs,
    uint64_t selfWarnThresholdMs,
    uint64_t downstreamDebugThresholdMs) noexcept {
    if (selfElapsedMs >= selfWarnThresholdMs) {
        return HookLatencySeverity::SelfSlow;
    }
    if (downstreamElapsedMs >= downstreamDebugThresholdMs) {
        return HookLatencySeverity::DownstreamSlow;
    }
    return HookLatencySeverity::Normal;
}

KeyboardHook::HookLatencySeverity KeyboardHook::recordHookLatencySample(
    uint64_t selfElapsedMs,
    uint64_t downstreamElapsedMs,
    DWORD vk,
    WPARAM wParam,
    uint64_t nowTickMs) noexcept {
    const HookLatencySeverity severity = classifyHookLatency(selfElapsedMs, downstreamElapsedMs);
    if (severity == HookLatencySeverity::SelfSlow) {
        const uint64_t totalSlow = m_slowCallbackCount.fetch_add(1, std::memory_order_relaxed) + 1;
        uint64_t prevLogMs = m_lastSlowLogTickMs.load(std::memory_order_relaxed);
        if (prevLogMs == 0 || nowTickMs < prevLogMs ||
            (nowTickMs - prevLogMs) >= kHookSlowCallbackLogThrottleMs) {
            if (m_lastSlowLogTickMs.compare_exchange_strong(prevLogMs, nowTickMs, std::memory_order_acq_rel)) {
                LOG_WARN(
                    "KeyboardHook: WH_KEYBOARD_LL slow self callback selfMs={}ms >= {}ms, downstreamMs={}ms (vk=0x{:X}, wParam=0x{:X}, slowCount={})",
                    selfElapsedMs,
                    kHookSlowCallbackWarnMs,
                    downstreamElapsedMs,
                    vk,
                    static_cast<uintptr_t>(wParam),
                    totalSlow);
            }
        }
    } else if (severity == HookLatencySeverity::DownstreamSlow) {
        const uint64_t totalDownstreamSlow =
            m_downstreamSlowCallbackCount.fetch_add(1, std::memory_order_relaxed) + 1;
        uint64_t prevLogMs = m_lastDownstreamSlowLogTickMs.load(std::memory_order_relaxed);
        if (prevLogMs == 0 || nowTickMs < prevLogMs ||
            (nowTickMs - prevLogMs) >= kHookDownstreamSlowLogThrottleMs) {
            if (m_lastDownstreamSlowLogTickMs.compare_exchange_strong(prevLogMs, nowTickMs, std::memory_order_acq_rel)) {
                LOG_DEBUG(
                    "KeyboardHook: downstream WH_KEYBOARD_LL chain latency downstreamMs={}ms >= {}ms, selfMs={}ms (vk=0x{:X}, wParam=0x{:X}, downstreamSlowCount={})",
                    downstreamElapsedMs,
                    kHookDownstreamSlowDebugMs,
                    selfElapsedMs,
                    vk,
                    static_cast<uintptr_t>(wParam),
                    totalDownstreamSlow);
            }
        }
    }
    return severity;
}

KeyboardHook::HookLatencySeverity KeyboardHook::recordHookLatencySampleForTesting(
    uint64_t selfElapsedMs, uint64_t downstreamElapsedMs) noexcept {
    return recordHookLatencySample(selfElapsedMs, downstreamElapsedMs, VK_SPACE, WM_KEYDOWN, GetTickCount64());
}

bool KeyboardHook::tryAcquireAutoReinstallCooldown(uint64_t nowMs) noexcept {
    uint64_t prevAttemptMs = m_lastAutoReinstallTickMs.load(std::memory_order_acquire);
    if (prevAttemptMs != 0 && nowMs >= prevAttemptMs && (nowMs - prevAttemptMs) < kAutoReinstallCooldownMs) {
        return false;
    }
    return m_lastAutoReinstallTickMs.compare_exchange_strong(prevAttemptMs, nowMs, std::memory_order_acq_rel);
}

bool KeyboardHook::reinstall() {
    // 严禁在键盘输入线程自身内部重装（避免自我 join 死锁）
    if (GetCurrentThreadId() == m_threadId.load(std::memory_order_acquire)) {
        LOG_WARN("KeyboardHook: reinstall refused on input thread itself");
        return false;
    }
    if (m_reinstalling.exchange(true, std::memory_order_acq_rel)) {
        return isInstalled();
    }
    struct ReinstallGuard {
        std::atomic<bool>& flag;
        ~ReinstallGuard() noexcept { flag.store(false, std::memory_order_release); }
    } guard{m_reinstalling};

    // uninstallInternal(false) 仅释放 HHOOK 与输入线程，完整保留 m_desiredInstalled、m_hookHotkeys 与所有已注册回调/拦截器
    uninstallInternal(/*clearDesiredInstalled=*/false);
    const bool ok = install();
    if (ok) {
        m_reinstallCount.fetch_add(1, std::memory_order_acq_rel);
        LOG_INFO("KeyboardHook: WH_KEYBOARD_LL reinstalled cleanly with all callbacks and hook hotkeys preserved");
    } else {
        LOG_ERROR("KeyboardHook: WH_KEYBOARD_LL reinstall failed");
    }
    return ok;
}

bool KeyboardHook::ensureHealthyOnExternalTrigger(uint64_t staleThresholdMs) {
    const uint64_t nowMs = GetTickCount64();
    const uint64_t lastEventMs = m_lastHookEventTickMs.load(std::memory_order_acquire);
    const uint64_t lastInstallMs = m_lastInstallTickMs.load(std::memory_order_acquire);
    const HookHealthStatus status = evaluateExternalTriggerHealth(
        isInstalled(), nowMs, lastEventMs, lastInstallMs, staleThresholdMs);
    if (status == HookHealthStatus::NotInstalled) {
        return false;
    }
    if (status == HookHealthStatus::Healthy) {
        return true;
    }

    // 5 秒防抖冷却，杜绝高频触发 WM_HOTKEY 时重复重装风暴
    if (!tryAcquireAutoReinstallCooldown(nowMs)) {
        return false;
    }

    const uint64_t anchorMs = (lastEventMs >= lastInstallMs) ? lastEventMs : lastInstallMs;
    const uint64_t idleMs = (nowMs >= anchorMs) ? (nowMs - anchorMs) : 0;
    LOG_WARN(
        "KeyboardHook: stale WH_KEYBOARD_LL detected on external trigger (idleMs={}, thresholdMs={}), auto-reinstalling",
        idleMs,
        staleThresholdMs);
    return reinstall();
}

bool KeyboardHook::ensureHealthyOnFocusRestore() {
    const bool desired = m_desiredInstalled.load(std::memory_order_acquire);
    if (!desired && !isInstalled()) {
        return false;
    }
    if (m_reinstalling.load(std::memory_order_acquire)) {
        return isInstalled();
    }
    const DWORD currentTid = GetCurrentThreadId();
    if (currentTid != 0 && currentTid == m_threadId.load(std::memory_order_acquire)) {
        return true;
    }

    bool hasHookHandle = false;
    DWORD tid = 0;
    bool threadAlive = false;
    HANDLE probeEvent = nullptr;
    {
        std::lock_guard lifecycleLock(m_lifecycleMutex);
        hasHookHandle = (m_hookHandle.load(std::memory_order_acquire) != nullptr);
        tid = m_threadId.load(std::memory_order_acquire);
        if (m_inputThread.joinable()) {
            HANDLE rawThread = static_cast<HANDLE>(m_inputThread.native_handle());
            threadAlive = (rawThread != nullptr) && (WaitForSingleObject(rawThread, 0) == WAIT_TIMEOUT);
        }
        probeEvent = m_healthProbeEvent;
    }

    bool probeResponded = false;
    bool callbackActiveOrRecentEvent = (m_activeHookCalls.load(std::memory_order_acquire) > 0);
    if (hasHookHandle && tid != 0 && threadAlive && !callbackActiveOrRecentEvent) {
        std::lock_guard probeLock(m_healthProbeMutex);
        const uint64_t probeStartMs = GetTickCount64();
        if (probeEvent) {
            const uint64_t seq = m_healthProbeSeq.fetch_add(1, std::memory_order_acq_rel) + 1;
            ResetEvent(probeEvent);
            if (PostThreadMessageW(tid, kMsgKeyboardHookHealthProbe, static_cast<WPARAM>(seq), 0) != FALSE) {
                if (WaitForSingleObject(probeEvent, kFocusRestoreHealthProbeTimeoutMs) == WAIT_OBJECT_0) {
                    probeResponded = (m_healthProbeAckSeq.load(std::memory_order_acquire) >= seq);
                } else {
                    // 复核：若超时瞬间钩子线程正处于下游回调执行或刚刚收到新事件，证明线程存活，绝不误判卡死
                    callbackActiveOrRecentEvent =
                        (m_activeHookCalls.load(std::memory_order_acquire) > 0) ||
                        (m_lastHookEventTickMs.load(std::memory_order_acquire) >= probeStartMs) ||
                        (m_healthProbeAckSeq.load(std::memory_order_acquire) >= seq);
                }
            }
        } else {
            // 极端降级：事件创建失败时仅凭句柄+线程存活判定健康，绝不误重装
            probeResponded = true;
        }
    }

    const HookHealthStatus status = evaluateFocusRestoreHealth(
        desired, hasHookHandle, tid != 0, threadAlive, probeResponded, callbackActiveOrRecentEvent);
    if (status == HookHealthStatus::Healthy) {
        return true;
    }
    if (status == HookHealthStatus::NotInstalled) {
        return false;
    }

    const uint64_t nowMs = GetTickCount64();
    if (!tryAcquireAutoReinstallCooldown(nowMs)) {
        return false;
    }
    LOG_WARN(
        "KeyboardHook: unhealthy WH_KEYBOARD_LL detected on focus restore (reason={}), auto-reinstalling",
        hookHealthStatusReasonName(status));
    return reinstall();
}

void KeyboardHook::reclaimRetiredCallbacksLocked() noexcept {
    if (m_activeHookCalls.load(std::memory_order_seq_cst) == 0) {
        m_retiredKeycastCallbacks.clear();
        m_retiredKeycastKeyInfoCallbacks.clear();
        m_retiredKeyInterceptors.clear();
        m_retiredContextPriorityInterceptors.clear();
        m_retiredLowLevelKeyInterceptors.clear();
        m_retiredActivityCallbacks.clear();
        m_retiredTextExpanderObservers.clear();
        m_retiredNativeCaptureCallbacks.clear();
        m_retiredOverlayNavInterceptors.clear();
        m_retiredDirectTypeInterceptors.clear();
        m_retiredExplorerDirectTypeInterceptors.clear();
    }
}

bool KeyboardHook::isInternalSyntheticKeyboardExtraInfo(ULONG_PTR extraInfo) noexcept {
    return extraInfo == kInternalKeyboardExtraInfoTag ||
           extraInfo == kInternalRemapperInjectedTag ||
           extraInfo == kInternalPasteQueueInjectedTag ||
           extraInfo == kInternalTextExpanderInjectedTag ||
           extraInfo == kInternalWindowKitFgUnlockTag;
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
    std::lock_guard teLock(m_textExpanderConsumeMutex);
    m_consumedTextExpanderVks.clear();
    m_hasConsumedTextExpanderVk.store(false, std::memory_order_release);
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

uint8_t KeyboardHook::effectiveModifierMask() const noexcept {
    static const bool s_allowInjectedKeyboard =
        (GetEnvironmentVariableW(L"TOOLS3000_ALLOW_INJECTED_KEYBOARD", nullptr, 0) > 0);
    const bool allowInjectedKeyboard =
        s_allowInjectedKeyboard || m_allowInjectedKeyboardForTest.load(std::memory_order_relaxed);
    const uint8_t testMods = allowInjectedKeyboard
        ? m_testModifierMask.load(std::memory_order_relaxed)
        : 0;
    const uint8_t logicalMask = queryLiveLogicalModMask(testMods);

    const uint64_t nowTick = GetTickCount64();
    const uint64_t softTick = m_softReleasedTickMs.load(std::memory_order_acquire);
    const uint8_t softMask = m_softReleasedModMask.load(std::memory_order_acquire);
    const bool softWithinWindow =
        (softMask != 0) && (softTick != 0) && (nowTick >= softTick) &&
        ((nowTick - softTick) <= kSoftReleaseWindowMs);
    const uint8_t physBits = m_physicalModBits.load(std::memory_order_acquire);
    return resolveEffectiveModifierMask(logicalMask, physBits, softMask, softWithinWindow);
}

uint8_t KeyboardHook::physicalModifierBitsForTesting() const noexcept {
    return physicalModifierBits();
}

uint8_t KeyboardHook::softReleasedModifierMaskForTesting() const noexcept {
    return m_softReleasedModMask.load(std::memory_order_acquire);
}

void KeyboardHook::resetPhysicalModifierStateForTesting() noexcept {
    m_physicalModBits.store(0, std::memory_order_release);
    m_softReleasedModMask.store(0, std::memory_order_release);
    m_softReleasedTickMs.store(0, std::memory_order_release);
    m_lastPhysicalModDownTickMs.store(0, std::memory_order_release);
    m_syntheticAltGrCtrlDown.store(false, std::memory_order_relaxed);
    m_realLCtrlDown.store(false, std::memory_order_relaxed);
    m_realRCtrlDown.store(false, std::memory_order_relaxed);
    {
        std::lock_guard lock(m_hookHotkeyMutex);
        m_pressedHookVks.clear();
        m_pressedHookVkTickMs.clear();
    }
    m_lastSeenSidecarAltComboSeq.store(SharedInputCoherence::instance().altComboSeq(), std::memory_order_release);
    m_doubleTapResetPending.store(true, std::memory_order_release);
    m_statsRepeatFilter.resetAll();
}

bool KeyboardHook::install() {
    if (isInstalled()) {
        return true;
    }
    std::lock_guard lifecycleLock(m_lifecycleMutex);
    if (isInstalled()) {
        return true;
    }

    syncConfigCache();

    if (!m_healthProbeEvent) {
        m_healthProbeEvent = CreateEventW(nullptr, TRUE, FALSE, nullptr);
    }

    HANDLE readyEvent = CreateEventW(nullptr, TRUE, FALSE, nullptr);
    if (!readyEvent) {
        LOG_ERROR("KeyboardHook failed to create input thread ready event, error={}", GetLastError());
        return false;
    }

    m_inputThread = std::jthread([this, readyEvent]() {
        inputThreadWorker(readyEvent);
    });

    WaitForSingleObject(readyEvent, 3000);
    CloseHandle(readyEvent);

    if (!isInstalled()) {
        LOG_ERROR("Hook installation failed, error={}", GetLastError());
        const DWORD tid = m_threadId.exchange(0, std::memory_order_acq_rel);
        if (tid != 0) {
            PostThreadMessageW(tid, WM_QUIT, 0, 0);
        }
        if (m_inputThread.joinable()) {
            joinWorkerWhilePumpingSentMessages(m_inputThread, 3000);
        }
        return false;
    }

    m_desiredInstalled.store(true, std::memory_order_release);
    LOG_INFO("KeyboardHook installed on dedicated high-priority input thread");
    return true;
}

void KeyboardHook::inputThreadWorker(HANDLE readyEvent) {
    // 独立高优先级键盘输入线程：与主 UI 线程的截图/WebView2/设置窗彻底解耦，
    // 杜绝主线程短暂繁忙时阻塞系统 WH_KEYBOARD_LL 导致输入法按键迟滞或 Windows 自动脱钩。
    SetThreadPriority(GetCurrentThread(), THREAD_PRIORITY_HIGHEST);

    // 预初始化线程消息队列，确保 PostThreadMessageW(WM_QUIT) 绝不丢失
    MSG msg{};
    PeekMessageW(&msg, nullptr, WM_USER, WM_USER, PM_NOREMOVE);

    m_threadId.store(GetCurrentThreadId(), std::memory_order_release);

    HHOOK hook = SetWindowsHookExW(
        WH_KEYBOARD_LL,
        lowLevelKeyboardProc,
        GetModuleHandleW(nullptr),
        0  // 全局钩子
    );

    if (hook) {
        const uint64_t nowMs = GetTickCount64();
        m_lastInstallTickMs.store(nowMs, std::memory_order_release);
        m_lastHookEventTickMs.store(nowMs, std::memory_order_release);
        m_hookHandle.store(hook, std::memory_order_release);
    } else {
        LOG_ERROR("SetWindowsHookExW(WH_KEYBOARD_LL) failed, error={}", GetLastError());
    }

    SetEvent(readyEvent);

    if (!hook) {
        m_threadId.store(0, std::memory_order_release);
        return;
    }

    while (GetMessageW(&msg, nullptr, 0, 0) > 0) {
        if (msg.hwnd == nullptr && msg.message == kMsgKeyboardHookHealthProbe) {
            m_healthProbeAckSeq.store(static_cast<uint64_t>(msg.wParam), std::memory_order_release);
            if (m_healthProbeEvent) {
                SetEvent(m_healthProbeEvent);
            }
            continue;
        }
        TranslateMessage(&msg);
        DispatchMessageW(&msg);
    }

    if (HHOOK h = m_hookHandle.exchange(nullptr, std::memory_order_acq_rel)) {
        UnhookWindowsHookEx(h);
    }
    m_threadId.store(0, std::memory_order_release);
}

void KeyboardHook::uninstall() {
    uninstallInternal(/*clearDesiredInstalled=*/true);
}

void KeyboardHook::fastDetachForOsShutdown() noexcept {
    m_desiredInstalled.store(false, std::memory_order_release);
    m_paused.store(true, std::memory_order_release);
    if (HHOOK h = m_hookHandle.exchange(nullptr, std::memory_order_acq_rel)) {
        UnhookWindowsHookEx(h);
    }
    const DWORD tid = m_threadId.exchange(0, std::memory_order_acq_rel);
    if (tid != 0) {
        PostThreadMessageW(tid, WM_QUIT, 0, 0);
    }
}

void KeyboardHook::uninstallInternal(bool clearDesiredInstalled) {
    std::jthread workerToJoin;
    bool hadHook = false;
    {
        std::lock_guard lifecycleLock(m_lifecycleMutex);
        if (clearDesiredInstalled) {
            m_desiredInstalled.store(false, std::memory_order_release);
        }
        if (HHOOK h = m_hookHandle.exchange(nullptr, std::memory_order_acq_rel)) {
            UnhookWindowsHookEx(h);
            hadHook = true;
        }
        const DWORD tid = m_threadId.exchange(0, std::memory_order_acq_rel);
        if (tid != 0) {
            PostThreadMessageW(tid, WM_QUIT, 0, 0);
        }
        if (m_inputThread.joinable()) {
            workerToJoin = std::move(m_inputThread);
        }
    }

    if (workerToJoin.joinable() && workerToJoin.get_id() != std::this_thread::get_id()) {
        joinWorkerWhilePumpingSentMessages(workerToJoin, 3000);
    }

    m_testModifierMask.store(0, std::memory_order_relaxed);
    m_physicalModBits.store(0, std::memory_order_release);
    m_softReleasedModMask.store(0, std::memory_order_release);
    m_softReleasedTickMs.store(0, std::memory_order_release);
    m_lastPhysicalModDownTickMs.store(0, std::memory_order_release);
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
    {
        std::lock_guard lock(m_callbackMutex);
        reclaimRetiredCallbacksLocked();
    }

    if (hadHook) {
        LOG_INFO("Hook uninstalled");
    }
}

bool KeyboardHook::injectTestKeyEvent(DWORD vkCode, UINT scanCode, bool isKeyUp, DWORD flags) {
    if (GetEnvironmentVariableW(L"TOOLS3000_ALLOW_INJECTED_KEYBOARD", nullptr, 0) == 0) {
        return false;
    }
    m_allowInjectedKeyboardForTest.store(true, std::memory_order_release);

    uint8_t modBit = 0;
    if (vkCode == VK_CONTROL || vkCode == VK_LCONTROL || vkCode == VK_RCONTROL) modBit = 0x01;
    else if (vkCode == VK_MENU || vkCode == VK_LMENU || vkCode == VK_RMENU) modBit = 0x02;
    else if (vkCode == VK_SHIFT || vkCode == VK_LSHIFT || vkCode == VK_RSHIFT) modBit = 0x04;
    else if (vkCode == VK_LWIN || vkCode == VK_RWIN) modBit = 0x08;

    if (modBit != 0) {
        if (isKeyUp) {
            m_testModifierMask.fetch_and(static_cast<uint8_t>(~modBit), std::memory_order_relaxed);
        } else {
            m_testModifierMask.fetch_or(modBit, std::memory_order_relaxed);
        }
    }

    KBDLLHOOKSTRUCT kbd{};
    kbd.vkCode = vkCode;
    kbd.scanCode = (scanCode != 0) ? scanCode : MapVirtualKeyW(vkCode, MAPVK_VK_TO_VSC);
    kbd.flags = flags | (isKeyUp ? LLKHF_UP : 0);
    kbd.time = GetTickCount();
    kbd.dwExtraInfo = kTestInjectedExtraInfoTag;

    const WPARAM wParam = isKeyUp ? WM_KEYUP : WM_KEYDOWN;
    ScopedDirectUnitTestInject directInjectGuard;
    lowLevelKeyboardProc(HC_ACTION, wParam, reinterpret_cast<LPARAM>(&kbd));
    return true;
}

bool KeyboardHook::dispatchKeyEventForTesting(DWORD vkCode, UINT scanCode, bool isKeyUp, DWORD flags) {
    KBDLLHOOKSTRUCT kbd{};
    kbd.vkCode = vkCode;
    kbd.scanCode = (scanCode != 0) ? scanCode : MapVirtualKeyW(vkCode, MAPVK_VK_TO_VSC);
    kbd.flags = flags | (isKeyUp ? LLKHF_UP : 0);
    kbd.time = GetTickCount();
    kbd.dwExtraInfo = kTestInjectedExtraInfoTag;

    const WPARAM wParam = isKeyUp ? WM_KEYUP : WM_KEYDOWN;
    return lowLevelKeyboardProc(HC_ACTION, wParam, reinterpret_cast<LPARAM>(&kbd)) != 0;
}

bool KeyboardHook::dispatchRawKeyEventForTesting(DWORD vkCode, UINT scanCode, bool isKeyUp, DWORD flags, ULONG_PTR extraInfo) {
    KBDLLHOOKSTRUCT kbd{};
    kbd.vkCode = vkCode;
    kbd.scanCode = (scanCode != 0) ? scanCode : MapVirtualKeyW(vkCode, MAPVK_VK_TO_VSC);
    kbd.flags = flags | (isKeyUp ? LLKHF_UP : 0);
    kbd.time = GetTickCount();
    kbd.dwExtraInfo = extraInfo;

    const WPARAM wParam = isKeyUp ? WM_KEYUP : WM_KEYDOWN;
    ScopedDirectUnitTestInject directInjectGuard;
    return lowLevelKeyboardProc(HC_ACTION, wParam, reinterpret_cast<LPARAM>(&kbd)) != 0;
}

void KeyboardHook::rebuildHookHotkeyIndicesLocked() noexcept {
    m_registeredHookVks.clear();
    uint8_t nextDoubleMask = 0;
    uint8_t nextFsDoubleMask = 0;
    bool hasFsAllowedNonDouble = false;
    for (const auto& [_, entry] : m_hookHotkeys) {
        if (entry.def.isDoubleTap()) {
            const uint8_t bit = doubleTapMaskFromModKey(entry.def.modifiers);
            nextDoubleMask |= bit;
            if (entry.allowDuringFullscreen) {
                nextFsDoubleMask |= bit;
            }
        } else if (entry.def.virtualKey != 0) {
            m_registeredHookVks.insert(entry.def.virtualKey);
            if (entry.allowDuringFullscreen) {
                hasFsAllowedNonDouble = true;
            }
        }
    }
    m_doubleTapMask.store(nextDoubleMask, std::memory_order_release);
    m_fullscreenAllowedDoubleTapMask.store(nextFsDoubleMask, std::memory_order_release);
    m_hasHookHotkeys.store(!m_hookHotkeys.empty(), std::memory_order_release);
    m_hasFullscreenAllowedHookHotkeys.store(hasFsAllowedNonDouble, std::memory_order_release);
}

bool KeyboardHook::registerHookHotkey(int id, const HotkeyDef& def, const std::string& name, HotkeyCallback cb, bool highPriority, bool allowDuringFullscreen) {
    std::lock_guard lock(m_hookHotkeyMutex);
    m_hookHotkeys[id] = HookHotkeyEntry{id, def, name, std::move(cb), highPriority, allowDuringFullscreen};
    if (!def.isDoubleTap() && def.virtualKey != 0) {
        // 防模态退场连击回弹：若重新挂载热键瞬间物理按键仍处于按住态（如截图内刚用同名 F3/F1 触发交付尚未松手），
        // 预先标记为已按下，吞噬本次残留 auto-repeat，直到用户物理松手后的下一次全新按压才触发全局热键。
        if ((GetAsyncKeyState(static_cast<int>(def.virtualKey)) & 0x8000) != 0) {
            m_pressedHookVks.insert(def.virtualKey);
            m_pressedHookVkTickMs[def.virtualKey] = GetTickCount64();
        }
    }
    rebuildHookHotkeyIndicesLocked();
    return true;
}

void KeyboardHook::setHookHotkeyAllowDuringFullscreen(int id, bool allow) {
    std::lock_guard lock(m_hookHotkeyMutex);
    const auto it = m_hookHotkeys.find(id);
    if (it == m_hookHotkeys.end() || it->second.allowDuringFullscreen == allow) {
        return;
    }
    it->second.allowDuringFullscreen = allow;
    rebuildHookHotkeyIndicesLocked();
}

void KeyboardHook::unregisterHookHotkey(int id) {
    std::lock_guard lock(m_hookHotkeyMutex);
    m_hookHotkeys.erase(id);
    m_pressedHookVks.clear();
    m_pressedHookVkTickMs.clear();
    rebuildHookHotkeyIndicesLocked();
}

void KeyboardHook::clearHookHotkeys() {
    std::lock_guard lock(m_hookHotkeyMutex);
    m_hookHotkeys.clear();
    m_registeredHookVks.clear();
    m_pressedHookVks.clear();
    m_pressedHookVkTickMs.clear();
    m_doubleTapMask.store(0, std::memory_order_release);
    m_fullscreenAllowedDoubleTapMask.store(0, std::memory_order_release);
    m_doubleTapResetPending.store(true, std::memory_order_release);
    m_hasHookHotkeys.store(false, std::memory_order_release);
    m_hasFullscreenAllowedHookHotkeys.store(false, std::memory_order_release);
}

void KeyboardHook::clearCallbacks() {
    {
        std::lock_guard lock(m_callbackMutex);
        m_keycastCallbackPtr.store(nullptr, std::memory_order_seq_cst);
        if (m_keycastCallbackHolder) {
            m_retiredKeycastCallbacks.push_back(std::move(m_keycastCallbackHolder));
        }
        m_keycastKeyInfoCallbackPtr.store(nullptr, std::memory_order_seq_cst);
        if (m_keycastKeyInfoCallbackHolder) {
            m_retiredKeycastKeyInfoCallbacks.push_back(std::move(m_keycastKeyInfoCallbackHolder));
        }
        m_keyInterceptorPtr.store(nullptr, std::memory_order_seq_cst);
        if (m_keyInterceptorHolder) {
            m_retiredKeyInterceptors.push_back(std::move(m_keyInterceptorHolder));
        }
        m_contextPriorityInterceptorPtr.store(nullptr, std::memory_order_seq_cst);
        if (m_contextPriorityInterceptorHolder) {
            m_retiredContextPriorityInterceptors.push_back(std::move(m_contextPriorityInterceptorHolder));
        }
        m_lowLevelKeyInterceptorPtr.store(nullptr, std::memory_order_seq_cst);
        if (m_lowLevelKeyInterceptorHolder) {
            m_retiredLowLevelKeyInterceptors.push_back(std::move(m_lowLevelKeyInterceptorHolder));
        }
        m_activityCallbackPtr.store(nullptr, std::memory_order_seq_cst);
        if (m_activityCallbackHolder) {
            m_retiredActivityCallbacks.push_back(std::move(m_activityCallbackHolder));
        }
        m_textExpanderObserverPtr.store(nullptr, std::memory_order_seq_cst);
        if (m_textExpanderObserverHolder) {
            m_retiredTextExpanderObservers.push_back(std::move(m_textExpanderObserverHolder));
        }
        m_nativeCaptureCallbackPtr.store(nullptr, std::memory_order_seq_cst);
        if (m_nativeCaptureCallbackHolder) {
            m_retiredNativeCaptureCallbacks.push_back(std::move(m_nativeCaptureCallbackHolder));
        }
        m_overlayNavInterceptorPtr.store(nullptr, std::memory_order_seq_cst);
        if (m_overlayNavInterceptorHolder) {
            m_retiredOverlayNavInterceptors.push_back(std::move(m_overlayNavInterceptorHolder));
        }
        m_directTypeInterceptorPtr.store(nullptr, std::memory_order_seq_cst);
        if (m_directTypeInterceptorHolder) {
            m_retiredDirectTypeInterceptors.push_back(std::move(m_directTypeInterceptorHolder));
        }
        m_explorerDirectTypeInterceptorPtr.store(nullptr, std::memory_order_seq_cst);
        if (m_explorerDirectTypeInterceptorHolder) {
            m_retiredExplorerDirectTypeInterceptors.push_back(std::move(m_explorerDirectTypeInterceptorHolder));
        }
        reclaimRetiredCallbacksLocked();
    }
    m_nativeCaptureActive.store(false, std::memory_order_release);
    {
        std::lock_guard capLock(m_nativeCaptureMutex);
        m_nativeCaptureConsumedVks.clear();
        m_hasNativeCaptureConsumedVks.store(false, std::memory_order_release);
    }
    {
        std::lock_guard ctxLock(m_contextConsumeMutex);
        m_consumedContextVks.clear();
        m_hasConsumedContextVk.store(false, std::memory_order_release);
    }
    clearConsumedTextExpanderVks();
    clearHookHotkeys();
}

bool KeyboardHook::hasHookHotkeys() const {
    return m_hasHookHotkeys.load(std::memory_order_relaxed);
}

bool KeyboardHook::hasActiveDoubleTapModifier(ModKey mod) const noexcept {
    const uint8_t bit = doubleTapMaskFromModKey(mod);
    if (bit == 0) return false;
    return (m_doubleTapMask.load(std::memory_order_acquire) & bit) != 0;
}

void KeyboardHook::notifyMouseActivity() noexcept {
    if (m_doubleTapMask.load(std::memory_order_relaxed) != 0) {
        m_doubleTapMouseAbort.store(true, std::memory_order_release);
    }
}

void KeyboardHook::setRecordingMode(bool enabled) {
    m_recordingMode.store(enabled, std::memory_order_release);
    if (enabled) {
        LOG_INFO("KeyboardHook: 激活录屏智能按键回显模式");
    } else {
        LOG_INFO("KeyboardHook: 恢复日常按键过滤模式");
    }
}

bool KeyboardHook::isRecordingMode() const {
    return m_recordingMode.load(std::memory_order_acquire);
}

void KeyboardHook::syncConfigCache() {
    std::string filterMode = tools3000::core::ConfigManager::instance().get<std::string>("/keycast/filterMode", "");
    if (filterMode.empty()) {
        bool onlyShortcuts = tools3000::core::ConfigManager::instance().get<bool>("/general/keycastOnlyShortcuts", true);
        filterMode = onlyShortcuts ? "smart_shortcuts" : "all_keys";
    }
    uint8_t mode = 0;
    if (filterMode == "all_keys") mode = 1;
    else if (filterMode == "shortcuts_only") mode = 2;
    else if (filterMode == "with_single_modifiers") mode = 3;
    m_filterMode.store(mode, std::memory_order_relaxed);

    bool includeFunctionKeys = tools3000::core::ConfigManager::instance().get<bool>("/keycast/includeFunctionKeys", false);
    m_includeFunctionKeys.store(includeFunctionKeys, std::memory_order_relaxed);

    bool keycastAutoBypass = tools3000::core::ConfigManager::instance().get<bool>("/keycast/autoBypassFullscreen", true);
    m_keycastAutoBypassFullscreen.store(keycastAutoBypass, std::memory_order_relaxed);
}

void KeyboardHook::setKeycastCallback(std::function<void(const std::string&)> cb) {
    syncConfigCache();
    std::lock_guard lock(m_callbackMutex);
    if (m_keycastCallbackHolder) {
        m_retiredKeycastCallbacks.push_back(std::move(m_keycastCallbackHolder));
    }
    if (cb) {
        m_keycastCallbackHolder = std::make_unique<KeycastCallbackFn>(std::move(cb));
        m_keycastCallbackPtr.store(m_keycastCallbackHolder.get(), std::memory_order_seq_cst);
    } else {
        m_keycastCallbackPtr.store(nullptr, std::memory_order_seq_cst);
    }
    reclaimRetiredCallbacksLocked();
}

void KeyboardHook::setKeycastKeyInfoCallback(std::function<void(const KeycastKeyInfo&)> cb) {
    syncConfigCache();
    std::lock_guard lock(m_callbackMutex);
    if (m_keycastKeyInfoCallbackHolder) {
        m_retiredKeycastKeyInfoCallbacks.push_back(std::move(m_keycastKeyInfoCallbackHolder));
    }
    if (cb) {
        m_keycastKeyInfoCallbackHolder = std::make_unique<KeycastKeyInfoCallbackFn>(std::move(cb));
        m_keycastKeyInfoCallbackPtr.store(m_keycastKeyInfoCallbackHolder.get(), std::memory_order_seq_cst);
    } else {
        m_keycastKeyInfoCallbackPtr.store(nullptr, std::memory_order_seq_cst);
    }
    reclaimRetiredCallbacksLocked();
}

void KeyboardHook::setKeyInterceptor(std::function<bool(DWORD vkCode, WPARAM wParam)> interceptor) {
    std::lock_guard lock(m_callbackMutex);
    if (m_keyInterceptorHolder) {
        m_retiredKeyInterceptors.push_back(std::move(m_keyInterceptorHolder));
    }
    if (interceptor) {
        m_keyInterceptorHolder = std::make_unique<KeyInterceptorFn>(std::move(interceptor));
        m_keyInterceptorPtr.store(m_keyInterceptorHolder.get(), std::memory_order_seq_cst);
    } else {
        m_keyInterceptorPtr.store(nullptr, std::memory_order_seq_cst);
    }
    reclaimRetiredCallbacksLocked();
}

void KeyboardHook::setContextPriorityInterceptor(std::function<bool(DWORD vkCode, WPARAM wParam, ModKey mods)> interceptor) {
    std::lock_guard lock(m_callbackMutex);
    if (m_contextPriorityInterceptorHolder) {
        m_retiredContextPriorityInterceptors.push_back(std::move(m_contextPriorityInterceptorHolder));
    }
    if (interceptor) {
        m_contextPriorityInterceptorHolder = std::make_unique<ContextPriorityInterceptorFn>(std::move(interceptor));
        m_contextPriorityInterceptorPtr.store(m_contextPriorityInterceptorHolder.get(), std::memory_order_seq_cst);
    } else {
        m_contextPriorityInterceptorPtr.store(nullptr, std::memory_order_seq_cst);
    }
    {
        std::lock_guard ctxLock(m_contextConsumeMutex);
        m_consumedContextVks.clear();
        m_hasConsumedContextVk.store(false, std::memory_order_release);
    }
    reclaimRetiredCallbacksLocked();
}

void KeyboardHook::setSearchPreviewShortcut(const HotkeyDef& def) noexcept {
    m_packedSearchPreviewShortcut.store(packAtomicHotkey(def), std::memory_order_release);
}

HotkeyDef KeyboardHook::getSearchPreviewShortcut() const noexcept {
    return unpackAtomicHotkey(m_packedSearchPreviewShortcut.load(std::memory_order_acquire));
}

uint64_t KeyboardHook::packedSearchPreviewShortcut() const noexcept {
    return m_packedSearchPreviewShortcut.load(std::memory_order_acquire);
}

void KeyboardHook::setLowLevelKeyInterceptor(std::function<bool(const KBDLLHOOKSTRUCT& data, WPARAM wParam)> interceptor) {
    std::lock_guard lock(m_callbackMutex);
    if (m_lowLevelKeyInterceptorHolder) {
        m_retiredLowLevelKeyInterceptors.push_back(std::move(m_lowLevelKeyInterceptorHolder));
    }
    if (interceptor) {
        m_lowLevelKeyInterceptorHolder = std::make_unique<LowLevelKeyInterceptorFn>(std::move(interceptor));
        m_lowLevelKeyInterceptorPtr.store(m_lowLevelKeyInterceptorHolder.get(), std::memory_order_seq_cst);
    } else {
        m_lowLevelKeyInterceptorPtr.store(nullptr, std::memory_order_seq_cst);
    }
    reclaimRetiredCallbacksLocked();
}

void KeyboardHook::setKeyboardActivityCallback(std::function<void(DWORD vkCode, WPARAM wParam)> cb) {
    std::lock_guard lock(m_callbackMutex);
    if (m_activityCallbackHolder) {
        m_retiredActivityCallbacks.push_back(std::move(m_activityCallbackHolder));
    }
    if (cb) {
        m_activityCallbackHolder = std::make_unique<ActivityCallbackFn>(std::move(cb));
        m_activityCallbackPtr.store(m_activityCallbackHolder.get(), std::memory_order_seq_cst);
    } else {
        m_activityCallbackPtr.store(nullptr, std::memory_order_seq_cst);
    }
    reclaimRetiredCallbacksLocked();
}

void KeyboardHook::setTextExpanderObserver(std::function<bool(const KBDLLHOOKSTRUCT& data, WPARAM wParam)> observer) {
    {
        std::lock_guard lock(m_callbackMutex);
        if (m_textExpanderObserverHolder) {
            m_retiredTextExpanderObservers.push_back(std::move(m_textExpanderObserverHolder));
        }
        if (observer) {
            m_textExpanderObserverHolder = std::make_unique<TextExpanderObserverFn>(std::move(observer));
            m_textExpanderObserverPtr.store(m_textExpanderObserverHolder.get(), std::memory_order_seq_cst);
        } else {
            m_textExpanderObserverPtr.store(nullptr, std::memory_order_seq_cst);
        }
        reclaimRetiredCallbacksLocked();
    }
    clearConsumedTextExpanderVks();
}

void KeyboardHook::setNativeCaptureCallback(std::function<void(const std::string& hotkeyStr)> cb) {
    std::lock_guard lock(m_callbackMutex);
    if (m_nativeCaptureCallbackHolder) {
        m_retiredNativeCaptureCallbacks.push_back(std::move(m_nativeCaptureCallbackHolder));
    }
    if (cb) {
        m_nativeCaptureCallbackHolder = std::make_unique<NativeCaptureCallbackFn>(std::move(cb));
        m_nativeCaptureCallbackPtr.store(m_nativeCaptureCallbackHolder.get(), std::memory_order_seq_cst);
    } else {
        m_nativeCaptureCallbackPtr.store(nullptr, std::memory_order_seq_cst);
    }
    reclaimRetiredCallbacksLocked();
}

void KeyboardHook::setNativeCaptureActive(bool active, bool allowSystemActionCombos) {
    if (active) {
        install();
    }
    m_nativeCaptureSystemCombos.store(active && allowSystemActionCombos, std::memory_order_release);
    m_nativeCaptureActive.store(active, std::memory_order_release);
    if (!active || !allowSystemActionCombos) {
        m_nativeCapturePendingSoloWinVk.store(0, std::memory_order_release);
        m_nativeCaptureSawOtherKeyDuringWin.store(false, std::memory_order_release);
    }
    // 注意：退出录制态时不立即清空 m_nativeCaptureConsumedVks，保留 2000ms TTL 以拦截用户随后松手产生的配对 KEYUP，
    // 彻底杜绝录完 PrintScreen 后前端立刻退出录制态导致松手 KEYUP 唤醒 Windows 11 截图工具。
    if (!active) {
        const uint64_t nowMs = GetTickCount64();
        std::lock_guard lock(m_nativeCaptureMutex);
        for (auto it = m_nativeCaptureConsumedVks.begin(); it != m_nativeCaptureConsumedVks.end();) {
            if (nowMs < it->second || (nowMs - it->second) > kNativeCaptureConsumedKeyUpTtlMs) {
                it = m_nativeCaptureConsumedVks.erase(it);
            } else {
                ++it;
            }
        }
        m_hasNativeCaptureConsumedVks.store(!m_nativeCaptureConsumedVks.empty(), std::memory_order_release);
    }
}

bool KeyboardHook::isNativeCaptureActive() const noexcept {
    return m_nativeCaptureActive.load(std::memory_order_acquire);
}

bool KeyboardHook::isNativeCaptureSystemCombosActive() const noexcept {
    return m_nativeCaptureActive.load(std::memory_order_acquire) &&
           m_nativeCaptureSystemCombos.load(std::memory_order_acquire);
}

void KeyboardHook::setOverlayNavInterceptor(std::function<bool(DWORD vkCode, WPARAM wParam, ModKey mods)> interceptor) {
    if (interceptor) {
        install();
    }
    std::lock_guard lock(m_callbackMutex);
    if (m_overlayNavInterceptorHolder) {
        m_retiredOverlayNavInterceptors.push_back(std::move(m_overlayNavInterceptorHolder));
    }
    if (interceptor) {
        m_overlayNavInterceptorHolder = std::make_unique<OverlayNavInterceptorFn>(std::move(interceptor));
        m_overlayNavInterceptorPtr.store(m_overlayNavInterceptorHolder.get(), std::memory_order_seq_cst);
    } else {
        m_overlayNavInterceptorPtr.store(nullptr, std::memory_order_seq_cst);
    }
    reclaimRetiredCallbacksLocked();
}

void KeyboardHook::setDirectTypeInterceptor(std::function<bool(const KBDLLHOOKSTRUCT& data, WPARAM wParam)> interceptor) {
    if (interceptor) {
        install();
    }
    std::lock_guard lock(m_callbackMutex);
    if (m_directTypeInterceptorHolder) {
        m_retiredDirectTypeInterceptors.push_back(std::move(m_directTypeInterceptorHolder));
    }
    if (interceptor) {
        m_directTypeInterceptorHolder = std::make_unique<DirectTypeInterceptorFn>(std::move(interceptor));
        m_directTypeInterceptorPtr.store(m_directTypeInterceptorHolder.get(), std::memory_order_seq_cst);
    } else {
        m_directTypeInterceptorPtr.store(nullptr, std::memory_order_seq_cst);
    }
    reclaimRetiredCallbacksLocked();
}

void KeyboardHook::setExplorerDirectTypeInterceptor(std::function<bool(const KBDLLHOOKSTRUCT& data, WPARAM wParam)> interceptor) {
    if (interceptor) {
        install();
    }
    std::lock_guard lock(m_callbackMutex);
    if (m_explorerDirectTypeInterceptorHolder) {
        m_retiredExplorerDirectTypeInterceptors.push_back(std::move(m_explorerDirectTypeInterceptorHolder));
    }
    if (interceptor) {
        m_explorerDirectTypeInterceptorHolder = std::make_unique<DirectTypeInterceptorFn>(std::move(interceptor));
        m_explorerDirectTypeInterceptorPtr.store(m_explorerDirectTypeInterceptorHolder.get(), std::memory_order_seq_cst);
    } else {
        m_explorerDirectTypeInterceptorPtr.store(nullptr, std::memory_order_seq_cst);
    }
    reclaimRetiredCallbacksLocked();
}

LRESULT CALLBACK KeyboardHook::lowLevelKeyboardProc(int nCode, WPARAM wParam, LPARAM lParam) {
    auto& self = KeyboardHook::instance();
    const uint64_t entryTickMs = GetTickCount64();
    // 纯原子无锁刷新最后回调时间戳（~1ns），供 WM_HOTKEY 等外部触发检测 WH_KEYBOARD_LL 是否被内核静默摘除
    self.m_lastHookEventTickMs.store(entryTickMs, std::memory_order_release);

    struct HookLatencyGuard {
        KeyboardHook& owner;
        int64_t startQpc;
        WPARAM wp;
        LPARAM lp;
        int code;
        bool selfSettled = false;
        uint64_t selfElapsedMs = 0;
        uint64_t downstreamElapsedMs = 0;

        LRESULT callNextHook(HHOOK hhk) noexcept {
            const int64_t beforeNextQpc = queryQpcNow();
            selfElapsedMs = qpcDeltaToMs(startQpc, beforeNextQpc);
            selfSettled = true;
            const LRESULT res = CallNextHookEx(hhk, code, wp, lp);
            const int64_t afterNextQpc = queryQpcNow();
            downstreamElapsedMs = qpcDeltaToMs(beforeNextQpc, afterNextQpc);
            return res;
        }

        ~HookLatencyGuard() noexcept {
            if (!selfSettled) {
                selfElapsedMs = qpcDeltaToMs(startQpc, queryQpcNow());
                downstreamElapsedMs = 0;
            }
            if (selfElapsedMs < KeyboardHook::kHookSlowCallbackWarnMs &&
                downstreamElapsedMs < KeyboardHook::kHookDownstreamSlowDebugMs) {
                return;
            }
            DWORD vk = 0;
            if (code >= 0 && lp != 0) {
                vk = reinterpret_cast<const KBDLLHOOKSTRUCT*>(lp)->vkCode;
            }
            (void)owner.recordHookLatencySample(
                selfElapsedMs, downstreamElapsedMs, vk, wp, GetTickCount64());
        }
    } latencyGuard{self, queryQpcNow(), wParam, lParam, nCode};

    // ── Tools3000 自身合成注入防自回环硬门禁（O(1) 零锁最入口拦截，无条件透传 CallNextHookEx）──
    if (nCode >= 0 && lParam != 0) {
        const auto* earlyData = reinterpret_cast<const KBDLLHOOKSTRUCT*>(lParam);
        if (isInternalSyntheticKeyboardExtraInfo(earlyData->dwExtraInfo)) {
            return latencyGuard.callNextHook(self.m_hookHandle.load(std::memory_order_relaxed));
        }
    }

    // ── 残余配对 KeyUp 零漏拦截（单次原子读快路径；即使录制态已在 KeyDown 后立即结束，仍拦截松手 KeyUp 防止唤醒 Win11 截图工具）──
    if (nCode >= 0 &&
        (wParam == WM_KEYUP || wParam == WM_SYSKEYUP) &&
        self.m_hasNativeCaptureConsumedVks.load(std::memory_order_acquire) &&
        !self.m_nativeCaptureActive.load(std::memory_order_acquire)) {
        auto* data = reinterpret_cast<KBDLLHOOKSTRUCT*>(lParam);
        if (data) {
            const uint64_t nowMs = GetTickCount64();
            bool consumed = false;
            {
                std::lock_guard capLock(self.m_nativeCaptureMutex);
                auto it = self.m_nativeCaptureConsumedVks.find(data->vkCode);
                if (it != self.m_nativeCaptureConsumedVks.end()) {
                    consumed = (nowMs >= it->second) &&
                               ((nowMs - it->second) <= kNativeCaptureConsumedKeyUpTtlMs);
                    self.m_nativeCaptureConsumedVks.erase(it);
                }
                for (auto cleanIt = self.m_nativeCaptureConsumedVks.begin();
                     cleanIt != self.m_nativeCaptureConsumedVks.end();) {
                    if (nowMs < cleanIt->second ||
                        (nowMs - cleanIt->second) > kNativeCaptureConsumedKeyUpTtlMs) {
                        cleanIt = self.m_nativeCaptureConsumedVks.erase(cleanIt);
                    } else {
                        ++cleanIt;
                    }
                }
                self.m_hasNativeCaptureConsumedVks.store(
                    !self.m_nativeCaptureConsumedVks.empty(), std::memory_order_release);
            }
            if (consumed) {
                return 1;
            }
        }
    }

    // ── 原生钩子辅助录键通道（在 m_paused 期间主动工作，捕获 Win+V / PrintScreen / 系统单功能键等）──
    if (nCode >= 0 && self.m_nativeCaptureActive.load(std::memory_order_acquire)) {
        struct CaptureCallGuard {
            std::atomic<uint32_t>& counter;
            explicit CaptureCallGuard(std::atomic<uint32_t>& c) noexcept : counter(c) {
                counter.fetch_add(1, std::memory_order_seq_cst);
            }
            ~CaptureCallGuard() noexcept {
                counter.fetch_sub(1, std::memory_order_release);
            }
        } capGuard{self.m_activeHookCalls};

        auto* data = reinterpret_cast<KBDLLHOOKSTRUCT*>(lParam);
        static const bool s_allowInjectedCaptureEnv =
            (GetEnvironmentVariableW(L"TOOLS3000_ALLOW_INJECTED_KEYBOARD", nullptr, 0) > 0);
        const bool s_allowInjectedCapture =
            s_allowInjectedCaptureEnv || self.m_allowInjectedKeyboardForTest.load(std::memory_order_relaxed);
        if (data) {
            const bool isUnitTestSyntheticCapture = (data->dwExtraInfo == kTestInjectedExtraInfoTag);
            // 安全门禁：仅当前台窗口归属 Tools3000 自身进程（Tools3000.exe / Tools3000_GpuiHost.exe）时才拦截录键；
            // 一旦用户切到外部软件，立即自动放行绝不吞键。
            if (!isUnitTestSyntheticCapture && !isForegroundTools3000Process()) {
                self.m_nativeCapturePendingSoloWinVk.store(0, std::memory_order_release);
                self.m_nativeCaptureSawOtherKeyDuringWin.store(false, std::memory_order_release);
                return latencyGuard.callNextHook(self.m_hookHandle.load(std::memory_order_relaxed));
            }
            const DWORD vk = data->vkCode;
            // Issue #482 防污染硬门禁：严禁任何 Windows 保留/未分配掩码虚键（如 0xE8 / 0xFC / 0xFF / 0x00 / VK_PACKET）
            // 污染录制结果或破坏单按 Win 录制状态机，立即原样透传放行。
            if (isReservedOrUnassignedVirtualKey(static_cast<UINT>(vk))) {
                return latencyGuard.callNextHook(self.m_hookHandle.load(std::memory_order_relaxed));
            }
            const bool isKeyDown = (wParam == WM_KEYDOWN || wParam == WM_SYSKEYDOWN);
            const bool isKeyUp = (wParam == WM_KEYUP || wParam == WM_SYSKEYUP);
            const bool allowSystemCombos = self.m_nativeCaptureSystemCombos.load(std::memory_order_acquire);

            auto dispatchCapturedCombo = [&self](const std::string& comboStr) {
                if (comboStr.empty()) return;
                if (auto* cbPtr = self.m_nativeCaptureCallbackPtr.load(std::memory_order_acquire);
                    cbPtr && *cbPtr) {
                    auto cbCopy = *cbPtr;
                    auto& dispatcher = MainThreadDispatcher::instance();
                    if (dispatcher.isInitialized()) {
                        dispatcher.postDeferred([cbCopy = std::move(cbCopy), comboStr]() {
                            cbCopy(comboStr);
                        });
                    } else {
                        cbCopy(comboStr);
                    }
                }
            };

            const uint8_t testMods = s_allowInjectedCapture
                ? self.m_testModifierMask.load(std::memory_order_relaxed)
                : 0;
            const bool isolatedDirectTestMods = g_inDirectUnitTestInject;
            const bool hasCtrl  = isolatedDirectTestMods
                ? ((testMods & 0x01) != 0)
                : (((GetAsyncKeyState(VK_CONTROL) & 0x8000) != 0) || ((testMods & 0x01) != 0));
            const bool hasAlt   = isolatedDirectTestMods
                ? ((testMods & 0x02) != 0)
                : (((GetAsyncKeyState(VK_MENU) & 0x8000) != 0) || ((testMods & 0x02) != 0));
            const bool hasShift = isolatedDirectTestMods
                ? ((testMods & 0x04) != 0)
                : (((GetAsyncKeyState(VK_SHIFT) & 0x8000) != 0) || ((testMods & 0x04) != 0));

            // 系统动作快捷键录制模式（触发角 / 手势发送快捷键）：支持单按 Win 键与 Win+* 无弹窗直录
            if (allowSystemCombos && (vk == VK_LWIN || vk == VK_RWIN)) {
                if (isKeyDown) {
                    if (self.m_nativeCapturePendingSoloWinVk.load(std::memory_order_acquire) == 0) {
                        self.m_nativeCapturePendingSoloWinVk.store(vk, std::memory_order_release);
                        self.m_nativeCaptureSawOtherKeyDuringWin.store(hasCtrl || hasAlt || hasShift, std::memory_order_release);
                    }
                    {
                        std::lock_guard capLock(self.m_nativeCaptureMutex);
                        self.m_nativeCaptureConsumedVks[vk] = GetTickCount64();
                        self.m_hasNativeCaptureConsumedVks.store(true, std::memory_order_release);
                    }
                    return 1;
                }
                if (isKeyUp) {
                    const DWORD pendingWin = self.m_nativeCapturePendingSoloWinVk.exchange(0, std::memory_order_acq_rel);
                    const bool sawOther = self.m_nativeCaptureSawOtherKeyDuringWin.exchange(false, std::memory_order_acq_rel);
                    bool wasConsumed = false;
                    {
                        std::lock_guard capLock(self.m_nativeCaptureMutex);
                        wasConsumed = (self.m_nativeCaptureConsumedVks.erase(vk) > 0);
                        self.m_hasNativeCaptureConsumedVks.store(
                            !self.m_nativeCaptureConsumedVks.empty(), std::memory_order_release);
                    }
                    if (pendingWin != 0 && !sawOther) {
                        dispatchCapturedCombo("Win");
                        return 1;
                    }
                    if (wasConsumed) {
                        return 1;
                    }
                }
            }

            if (allowSystemCombos && isKeyDown && vk != VK_LWIN && vk != VK_RWIN &&
                self.m_nativeCapturePendingSoloWinVk.load(std::memory_order_acquire) != 0) {
                self.m_nativeCaptureSawOtherKeyDuringWin.store(true, std::memory_order_release);
            }

            if (isKeyUp) {
                bool wasConsumed = false;
                {
                    std::lock_guard capLock(self.m_nativeCaptureMutex);
                    wasConsumed = (self.m_nativeCaptureConsumedVks.erase(vk) > 0);
                    self.m_hasNativeCaptureConsumedVks.store(
                        !self.m_nativeCaptureConsumedVks.empty(), std::memory_order_release);
                }
                if (wasConsumed) {
                    return 1;
                }
            } else if (isKeyDown && !KeyTranslator::isModifierKey(vk) &&
                       isValidHotkeyMainVirtualKey(static_cast<UINT>(vk))) {
                // 录制态长按连击去重：若该主键刚刚已被录制态消费且尚未松手，直接吞噬 Auto-Repeat，
                // 绝不重复派发组合键或重复发射 suppressWinStartMenu() 掩码脉冲。
                if (self.m_hasNativeCaptureConsumedVks.load(std::memory_order_acquire)) {
                    const uint64_t nowMs = GetTickCount64();
                    bool alreadyConsumedDown = false;
                    {
                        std::lock_guard capLock(self.m_nativeCaptureMutex);
                        if (const auto it = self.m_nativeCaptureConsumedVks.find(vk);
                            it != self.m_nativeCaptureConsumedVks.end()) {
                            if (nowMs >= it->second && (nowMs - it->second) <= kNativeCaptureConsumedKeyUpTtlMs) {
                                alreadyConsumedDown = true;
                            } else {
                                self.m_nativeCaptureConsumedVks.erase(it);
                                self.m_hasNativeCaptureConsumedVks.store(
                                    !self.m_nativeCaptureConsumedVks.empty(), std::memory_order_release);
                            }
                        }
                    }
                    if (alreadyConsumedDown) {
                        return 1;
                    }
                }

                const bool hasWin = isolatedDirectTestMods
                    ? ((self.m_nativeCapturePendingSoloWinVk.load(std::memory_order_acquire) != 0) || ((testMods & 0x08) != 0))
                    : (((GetAsyncKeyState(VK_LWIN) & 0x8000) != 0) ||
                       ((GetAsyncKeyState(VK_RWIN) & 0x8000) != 0) ||
                       (self.m_nativeCapturePendingSoloWinVk.load(std::memory_order_acquire) != 0) ||
                       ((testMods & 0x08) != 0));

                const bool soloSafeWithoutMods =
                    HotkeyDef{ModKey::None, static_cast<UINT>(vk), false}.isSafe();

                // 精准截获带 Win 键组合、动作录制下的系统组合、PrintScreen 任意组合以及无修饰键安全独立功能键；
                // 严禁截胡锁屏 Win+L、SAS Ctrl+Alt+Del、Esc 取消与 Backspace 清除。
                if (shouldNativeCaptureHotkeyDown(
                        vk, hasCtrl, hasAlt, hasShift, hasWin, allowSystemCombos, soloSafeWithoutMods)) {
                    ModKey mods = ModKey::None;
                    if (hasCtrl)  mods = mods | ModKey::Ctrl;
                    if (hasAlt)   mods = mods | ModKey::Alt;
                    if (hasShift) mods = mods | ModKey::Shift;
                    if (hasWin)   mods = mods | ModKey::Win;

                    HotkeyDef captured{mods, static_cast<UINT>(vk), false};
                    const bool acceptable = allowSystemCombos
                        ? !captured.isEmpty()
                        : (!captured.isEmpty() && captured.isSafe(/*allowDangerousCommon=*/true));
                    const std::string capturedStr = acceptable ? captured.toString() : std::string{};
                    if (acceptable && !capturedStr.empty()) {
                        {
                            std::lock_guard capLock(self.m_nativeCaptureMutex);
                            self.m_nativeCaptureConsumedVks[vk] = GetTickCount64();
                            self.m_hasNativeCaptureConsumedVks.store(true, std::memory_order_release);
                        }
                        if (hasWin && !isUnitTestSyntheticCapture &&
                            self.m_nativeCapturePendingSoloWinVk.load(std::memory_order_acquire) == 0) {
                            suppressWinStartMenu();
                        }
                        if (hasAlt && !hasWin && !isUnitTestSyntheticCapture) {
                            suppressAltMenuActivation();
                        }
                        dispatchCapturedCombo(capturedStr);
                        return 1;
                    }
                }
            }
        }
    }

    if (nCode >= 0 && !self.m_paused.load(std::memory_order_relaxed)) {
        struct ActiveHookCallGuard {
            std::atomic<uint32_t>& counter;
            explicit ActiveHookCallGuard(std::atomic<uint32_t>& c) noexcept : counter(c) {
                counter.fetch_add(1, std::memory_order_seq_cst);
            }
            ~ActiveHookCallGuard() noexcept {
                counter.fetch_sub(1, std::memory_order_release);
            }
        } callGuard{self.m_activeHookCalls};

        try {
            auto* data = reinterpret_cast<KBDLLHOOKSTRUCT*>(lParam);

            // 分层放行外部非自身 LLKHF_INJECTED（兼容 oink / Barrier / Synergy / Deskflow / Mouse Without Borders / 向日葵 / ToDesk）：
            // - 热键层（双击修饰键、钩子热键、上下文优先快捷键、悬浮导航、录键）默认接受非自身外部注入；
            // - 打字/改键/统计观察层（TextExpander、DirectType、KeyboardRemapper、StatsManager、普通按键回显）保持保守过滤。
            static const bool s_allowInjectedKeyboardEnv =
                (GetEnvironmentVariableW(L"TOOLS3000_ALLOW_INJECTED_KEYBOARD", nullptr, 0) > 0);
            const bool s_allowInjectedKeyboard =
                s_allowInjectedKeyboardEnv || self.m_allowInjectedKeyboardForTest.load(std::memory_order_relaxed);
            if (data) {
                // 第三方软件/外设注入的未分配掩码虚键（如 0xE8 / 0xFC / 0xFF）不参与热键、双击状态机、统计与回显
                if (isReservedOrUnassignedVirtualKey(static_cast<UINT>(data->vkCode))) {
                    return latencyGuard.callNextHook(self.m_hookHandle.load(std::memory_order_relaxed));
                }
                const bool isExternalInjected = (data->flags & LLKHF_INJECTED) != 0;
                const bool allowConservativeInputLayer = !isExternalInjected || s_allowInjectedKeyboard;
                const bool isUnitTestSynthetic = (data->dwExtraInfo == kTestInjectedExtraInfoTag);
                const int statsVk = (data->vkCode == VK_RETURN && (data->flags & LLKHF_EXTENDED) != 0)
                    ? 0x10D
                    : static_cast<int>(data->vkCode);
                // 关键不变量：收到任何物理（非外部注入）WM_KEYUP / WM_SYSKEYUP 时，
                // 无论当前是否处于截图覆盖层、全屏避让态或后续是否被拦截器提前消费，
                // 必须最先清零该键在去连发位图中的按压位，杜绝卡键永久丢计数 (#533)。
                if (allowConservativeInputLayer &&
                    (wParam == WM_KEYUP || wParam == WM_SYSKEYUP)) {
                    self.m_statsRepeatFilter.onKeyUp(statsVk);
                }
                // 统一维护欧洲键盘布局 AltGr 合成 Left-Ctrl (scanCode 0x21D / 0x02xx) 与物理修饰键位图状态机，
                // 消除 Keycast 插件在主线程重复安装第二条 WH_KEYBOARD_LL 的系统钩子开销，并支撑粘贴队列按住 Alt 连敲 Q 无缝连射。
                {
                    const bool evDown = (wParam == WM_KEYDOWN || wParam == WM_SYSKEYDOWN);
                    const bool evUp = (wParam == WM_KEYUP || wParam == WM_SYSKEYUP);
                    const bool isSyntheticAltGr =
                        (data->vkCode == VK_LCONTROL) &&
                        ((data->scanCode == 0x21Du) || ((data->scanCode & 0xFF00u) == 0x0200u));
                    if (data->vkCode == VK_LCONTROL) {
                        if (isSyntheticAltGr) {
                            if (evDown) self.m_syntheticAltGrCtrlDown.store(true, std::memory_order_relaxed);
                            else if (evUp) self.m_syntheticAltGrCtrlDown.store(false, std::memory_order_relaxed);
                        } else {
                            if (evDown) {
                                self.m_realLCtrlDown.store(true, std::memory_order_relaxed);
                            } else if (evUp) {
                                self.m_realLCtrlDown.store(false, std::memory_order_relaxed);
                                self.m_syntheticAltGrCtrlDown.store(false, std::memory_order_relaxed);
                            }
                        }
                    } else if (data->vkCode == VK_RCONTROL) {
                        if (evDown) self.m_realRCtrlDown.store(true, std::memory_order_relaxed);
                        else if (evUp) self.m_realRCtrlDown.store(false, std::memory_order_relaxed);
                    } else if (data->vkCode == VK_RMENU && evUp) {
                        self.m_syntheticAltGrCtrlDown.store(false, std::memory_order_relaxed);
                    }

                    // 自身合成注入（含 Remapper / PasteQueue）已在入口短路，此处仅过滤欧洲键盘 AltGr 合成 LCtrl
                    if (!isSyntheticAltGr) {
                        const uint8_t physBit = physicalBitForVk(data->vkCode);
                        if (physBit != 0) {
                            const uint8_t groupMask = modMaskForPhysicalBit(physBit);
                            if (evDown) {
                                self.m_physicalModBits.fetch_or(physBit, std::memory_order_acq_rel);
                                self.m_lastPhysicalModDownTickMs.store(entryTickMs, std::memory_order_release);
                                // 用户重新物理按下修饰键时，逻辑态已恢复，清除历史软释放标记
                                if (groupMask != 0) {
                                    self.m_softReleasedModMask.fetch_and(static_cast<uint8_t>(~groupMask), std::memory_order_acq_rel);
                                }
                            } else if (evUp) {
                                const uint8_t remaining = static_cast<uint8_t>(
                                    self.m_physicalModBits.fetch_and(static_cast<uint8_t>(~physBit), std::memory_order_acq_rel) &
                                    static_cast<uint8_t>(~physBit));
                                if (groupMask != 0 && (collapsePhysicalModBits(remaining) & groupMask) == 0) {
                                    self.m_softReleasedModMask.fetch_and(static_cast<uint8_t>(~groupMask), std::memory_order_acq_rel);
                                }
                            }
                        } else if (evDown && !KeyTranslator::isModifierKey(data->vkCode)) {
                            // 跨 UAC / 锁屏陈旧物理位前置自愈（逻辑松开超过 150ms 即无条件清零，绝不被软释放掩码抑制）：
                            // 平时未按修饰键时单次原子读即跳过（~1ns）；仅当残留物理位非零时核查并清除过期陈旧位。
                            const uint8_t curPhysBits = self.m_physicalModBits.load(std::memory_order_acquire);
                            if (curPhysBits != 0) {
                                const uint8_t healTestMods = s_allowInjectedKeyboard
                                    ? self.m_testModifierMask.load(std::memory_order_relaxed)
                                    : 0;
                                const uint8_t liveLogicalMask = queryLiveLogicalModMask(healTestMods);
                                const uint64_t healSoftTick = self.m_softReleasedTickMs.load(std::memory_order_acquire);
                                uint8_t healSoftMask = self.m_softReleasedModMask.load(std::memory_order_acquire);
                                const uint64_t lastPhysDownTick = self.m_lastPhysicalModDownTickMs.load(std::memory_order_acquire);
                                const bool healSoftWithinWindow =
                                    (healSoftMask != 0) && (healSoftTick != 0) && (entryTickMs >= healSoftTick) &&
                                    ((entryTickMs - healSoftTick) <= kSoftReleaseWindowMs);
                                if (healSoftMask != 0 && !healSoftWithinWindow) {
                                    self.m_softReleasedModMask.store(0, std::memory_order_release);
                                    healSoftMask = 0;
                                }
                                const uint8_t staleToClear = computeStalePhysicalModBitsToHeal(
                                    curPhysBits, liveLogicalMask, healSoftMask, entryTickMs, healSoftTick, lastPhysDownTick);
                                if (staleToClear != 0) {
                                    self.m_physicalModBits.fetch_and(static_cast<uint8_t>(~staleToClear), std::memory_order_acq_rel);
                                    const uint8_t clearedGroupMask = collapsePhysicalModBits(staleToClear);
                                    if (clearedGroupMask != 0) {
                                        self.m_softReleasedModMask.fetch_and(static_cast<uint8_t>(~clearedGroupMask), std::memory_order_acq_rel);
                                    }
                                }
                            }
                        }
                    }
                }

                const bool fullscreenSuspended = self.m_fullscreenSuspended.load(std::memory_order_relaxed);
                const bool remoteSuspended = self.m_remoteSuspended.load(std::memory_order_relaxed);
                const bool localHotkeysSuspended = fullscreenSuspended || remoteSuspended;

                if (!localHotkeysSuspended) {
                    // 优先执行键盘活动监听器（例如鼠标聚光灯双击 Ctrl 与退场检测）— 0 锁原子读
                    if (auto* actCallback = self.m_activityCallbackPtr.load(std::memory_order_acquire);
                        actCallback && *actCallback) {
                        (*actCallback)(data->vkCode, wParam);
                    }
                }

                // 跨进程 64B 无锁共享输入协调区 (~3-5ns 原子读，零系统调用)：
                // 当 WindowKit 处于 QuickSwitch 活跃期（含 120ms 延迟显窗期）或刚消费 Alt+Tab / Alt+` 等组合键时，
                // 同步熔断 Double+Alt 双击状态机并礼让 Alt+Space / Space / 剪贴板导航，彻底免疫双 WH_KEYBOARD_LL 安装顺序。
                const auto& inputCoherence = SharedInputCoherence::instance();
                const bool quickSwitchActive = inputCoherence.isQuickSwitchActive();
                uint64_t lastSidecarSeq = self.m_lastSeenSidecarAltComboSeq.load(std::memory_order_relaxed);
                const bool sidecarAltComboObserved = inputCoherence.pollAltComboChanged(lastSidecarSeq);
                if (sidecarAltComboObserved) {
                    self.m_lastSeenSidecarAltComboSeq.store(lastSidecarSeq, std::memory_order_relaxed);
                }

                // 无焦点悬浮面板键盘导航拦截（如 WS_EX_NOACTIVATE 剪贴板窗体的 ↑↓/Enter/Esc/Ctrl+F）— 平时 1ns 跳过
                if (!quickSwitchActive) {
                    if (auto* overlayNav = self.m_overlayNavInterceptorPtr.load(std::memory_order_acquire);
                        overlayNav && *overlayNav) {
                        const uint8_t navTestMods = s_allowInjectedKeyboard
                            ? self.m_testModifierMask.load(std::memory_order_relaxed)
                            : 0;
                        ModKey navMods = ModKey::None;
                        if (((GetAsyncKeyState(VK_CONTROL) & 0x8000) != 0) || ((navTestMods & 0x01) != 0)) {
                            navMods = navMods | ModKey::Ctrl;
                        }
                        if (((GetAsyncKeyState(VK_MENU) & 0x8000) != 0) || ((navTestMods & 0x02) != 0)) {
                            navMods = navMods | ModKey::Alt;
                        }
                        if (((GetAsyncKeyState(VK_SHIFT) & 0x8000) != 0) || ((navTestMods & 0x04) != 0)) {
                            navMods = navMods | ModKey::Shift;
                        }
                        if (((GetAsyncKeyState(VK_LWIN) & 0x8000) != 0) ||
                            ((GetAsyncKeyState(VK_RWIN) & 0x8000) != 0) ||
                            ((navTestMods & 0x08) != 0)) {
                            navMods = navMods | ModKey::Win;
                        }
                        if ((*overlayNav)(data->vkCode, wParam, navMods)) {
                            return 1;
                        }
                    }
                }

                // 优先执行底层原始按键拦截器（RemoteMaster / PasteQueue / KeyboardRemapper）：
                // 保守层过滤普通外部注入防止误改键，但显式放行非自身标签的外部 F13~F24 扩展功能键，
                // 以便罗技 Logi Options+ / G HUB 等多键鼠标驱动映射的 F13~F24 100% 原生可用。
                const bool isExternalExtendedFunctionKey =
                    isExternalInjected && (data->vkCode >= VK_F13 && data->vkCode <= VK_F24);
                if (allowConservativeInputLayer || isExternalExtendedFunctionKey) {
                    if (auto* lowLevelInterceptor = self.m_lowLevelKeyInterceptorPtr.load(std::memory_order_acquire);
                        lowLevelInterceptor && *lowLevelInterceptor && (*lowLevelInterceptor)(*data, wParam)) {
                        return 1; // 消费并拦截按键
                    }
                }

                if (!localHotkeysSuspended) {
                    // --- 最高优先级功能内上下文快捷键仲裁层（严格早于 m_hookHotkeys 与 OS RegisterHotKey） ---
                    // 用于搜索窗内/QuickLook 预览快捷键等功能内快捷键：无论是否与全局热键 (Alt+Space / F3 / Alt+X) 同名，
                    // 在对应功能上下文激活时 100% 上下文优先，并自动处理长按连击防重、配对 KeyUp 消费与 Alt/Win 菜单抑制。
                    {
                        const DWORD ctxVk = data->vkCode;
                        const bool ctxKeyDown = (wParam == WM_KEYDOWN || wParam == WM_SYSKEYDOWN);
                        const bool ctxKeyUp = (wParam == WM_KEYUP || wParam == WM_SYSKEYUP);
                        if (self.m_hasConsumedContextVk.load(std::memory_order_acquire)) {
                            if (ctxKeyUp) {
                                bool wasConsumed = false;
                                {
                                    std::lock_guard ctxLock(self.m_contextConsumeMutex);
                                    if (const auto it = self.m_consumedContextVks.find(ctxVk);
                                        it != self.m_consumedContextVks.end()) {
                                        wasConsumed = isConsumedContextVkAlive(it->second, entryTickMs);
                                        self.m_consumedContextVks.erase(it);
                                    }
                                    for (auto cleanIt = self.m_consumedContextVks.begin();
                                         cleanIt != self.m_consumedContextVks.end();) {
                                        if (!isConsumedContextVkAlive(cleanIt->second, entryTickMs)) {
                                            cleanIt = self.m_consumedContextVks.erase(cleanIt);
                                        } else {
                                            ++cleanIt;
                                        }
                                    }
                                    if (self.m_consumedContextVks.empty()) {
                                        self.m_hasConsumedContextVk.store(false, std::memory_order_release);
                                    }
                                }
                                if (wasConsumed) {
                                    return 1;
                                }
                            } else if (ctxKeyDown) {
                                bool alreadyConsumed = false;
                                {
                                    std::lock_guard ctxLock(self.m_contextConsumeMutex);
                                    if (const auto it = self.m_consumedContextVks.find(ctxVk);
                                        it != self.m_consumedContextVks.end()) {
                                        if (isConsumedContextVkAlive(it->second, entryTickMs)) {
                                            alreadyConsumed = true;
                                        } else {
                                            // 超过 1500ms TTL 自动自愈，绝不永久吞掉后续普通打字字母
                                            self.m_consumedContextVks.erase(it);
                                        }
                                    }
                                    for (auto cleanIt = self.m_consumedContextVks.begin();
                                         cleanIt != self.m_consumedContextVks.end();) {
                                        if (!isConsumedContextVkAlive(cleanIt->second, entryTickMs)) {
                                            cleanIt = self.m_consumedContextVks.erase(cleanIt);
                                        } else {
                                            ++cleanIt;
                                        }
                                    }
                                    if (self.m_consumedContextVks.empty()) {
                                        self.m_hasConsumedContextVk.store(false, std::memory_order_release);
                                    }
                                }
                                if (alreadyConsumed) {
                                    return 1;
                                }
                            }
                        }

                        if (ctxKeyDown && !quickSwitchActive) {
                            if (auto* ctxInterceptor = self.m_contextPriorityInterceptorPtr.load(std::memory_order_acquire);
                                ctxInterceptor && *ctxInterceptor) {
                                const uint8_t ctxTestMods = s_allowInjectedKeyboard
                                    ? self.m_testModifierMask.load(std::memory_order_relaxed)
                                    : 0;
                                const bool ctxCtrl  = g_inDirectUnitTestInject
                                    ? ((ctxTestMods & kModMaskCtrl) != 0)
                                    : (((GetAsyncKeyState(VK_CONTROL) & 0x8000) != 0) || ((ctxTestMods & kModMaskCtrl) != 0));
                                const bool ctxAlt   = g_inDirectUnitTestInject
                                    ? ((ctxTestMods & kModMaskAlt) != 0)
                                    : (((GetAsyncKeyState(VK_MENU) & 0x8000) != 0) || ((ctxTestMods & kModMaskAlt) != 0));
                                const bool ctxShift = g_inDirectUnitTestInject
                                    ? ((ctxTestMods & kModMaskShift) != 0)
                                    : (((GetAsyncKeyState(VK_SHIFT) & 0x8000) != 0) || ((ctxTestMods & kModMaskShift) != 0));
                                const bool ctxWin   = g_inDirectUnitTestInject
                                    ? ((ctxTestMods & kModMaskWin) != 0)
                                    : (((GetAsyncKeyState(VK_LWIN) & 0x8000) != 0) ||
                                       ((GetAsyncKeyState(VK_RWIN) & 0x8000) != 0) ||
                                       ((ctxTestMods & kModMaskWin) != 0));
                                ModKey ctxMods = ModKey::None;
                                if (ctxCtrl)  ctxMods = ctxMods | ModKey::Ctrl;
                                if (ctxAlt)   ctxMods = ctxMods | ModKey::Alt;
                                if (ctxShift) ctxMods = ctxMods | ModKey::Shift;
                                if (ctxWin)   ctxMods = ctxMods | ModKey::Win;

                                if ((*ctxInterceptor)(ctxVk, wParam, ctxMods)) {
                                    {
                                        std::lock_guard ctxLock(self.m_contextConsumeMutex);
                                        self.m_consumedContextVks[ctxVk] = entryTickMs;
                                        self.m_hasConsumedContextVk.store(true, std::memory_order_release);
                                    }
                                    if (ctxWin && !isUnitTestSynthetic) {
                                        suppressWinStartMenu();
                                    }
                                    if (ctxAlt && !isUnitTestSynthetic) {
                                        suppressAltMenuActivation();
                                    }
                                    return 1;
                                }
                            }
                        }
                    }
                }

                // --- 零锁纳秒级通用修饰键双击状态机 & 底层钩子热键引擎（全屏时对已分级放行/豁免热键照常放行） ---
                if (!remoteSuspended) {
                    const uint8_t doubleTapMask = fullscreenSuspended
                        ? self.m_fullscreenAllowedDoubleTapMask.load(std::memory_order_acquire)
                        : self.m_doubleTapMask.load(std::memory_order_acquire);
                    if (doubleTapMask != 0) {
                        if (self.m_doubleTapResetPending.exchange(false, std::memory_order_acq_rel)) {
                            self.m_doubleTapDetector.reset();
                        }
                        if (self.m_doubleTapMouseAbort.exchange(false, std::memory_order_acq_rel) ||
                            sidecarAltComboObserved || quickSwitchActive) {
                            self.m_doubleTapDetector.onMouseActivity();
                        }
                        const bool isDownEv = (wParam == WM_KEYDOWN || wParam == WM_SYSKEYDOWN);
                        const bool isUpEv = (wParam == WM_KEYUP || wParam == WM_SYSKEYUP);
                        const bool isSyntheticAltGrLCtrl =
                            (data->vkCode == VK_LCONTROL) &&
                            ((data->scanCode == 0x21Du) || ((data->scanCode & 0xFF00u) == 0x0200u));
                        const int64_t nowMs = std::chrono::duration_cast<std::chrono::milliseconds>(
                            std::chrono::steady_clock::now().time_since_epoch()).count();
                        if (isDownEv) {
                            // 陈旧物理位图 60ms 自动自愈：杜绝跨 UAC/提权窗/菜单循环丢失 KEYUP 后整轮双击被吞成 Auto-Repeat
                            const uint8_t testMods = s_allowInjectedKeyboard
                                ? self.m_testModifierMask.load(std::memory_order_relaxed)
                                : 0;
                            uint8_t liveMask = 0;
                            if (g_inDirectUnitTestInject ? ((testMods & 0x01) != 0) : (((GetAsyncKeyState(VK_CONTROL) & 0x8000) != 0) || ((testMods & 0x01) != 0))) {
                                liveMask |= DoubleTapConstants::kCtrlMask;
                            }
                            if (g_inDirectUnitTestInject ? ((testMods & 0x02) != 0) : (((GetAsyncKeyState(VK_MENU) & 0x8000) != 0) || ((testMods & 0x02) != 0))) {
                                liveMask |= DoubleTapConstants::kAltMask;
                            }
                            if (g_inDirectUnitTestInject ? ((testMods & 0x04) != 0) : (((GetAsyncKeyState(VK_SHIFT) & 0x8000) != 0) || ((testMods & 0x04) != 0))) {
                                liveMask |= DoubleTapConstants::kShiftMask;
                            }
                            self.m_doubleTapDetector.syncPhysicalModifiers(liveMask, nowMs);
                        }
                        const DoubleTapModifier triggeredMod = self.m_doubleTapDetector.onKeyEvent(
                            data->vkCode, isDownEv, isUpEv, nowMs, doubleTapMask, isSyntheticAltGrLCtrl);
                        if (quickSwitchActive) {
                            // QuickSwitch 活跃期只同步 m_physDown，立即清空双击候选，绝不累积为下一轮误触发
                            self.m_doubleTapDetector.onMouseActivity();
                        } else if (triggeredMod != DoubleTapModifier::None && !self.isAnyCaptureOverlayVisible()) {
                            const ModKey matchedMod = modKeyFromDoubleTap(triggeredMod);
                            HotkeyCallback cbToFire;
                            std::string matchedName;
                            {
                                std::lock_guard lock(self.m_hookHotkeyMutex);
                                for (const auto& [id, entry] : self.m_hookHotkeys) {
                                    if (fullscreenSuspended && !entry.allowDuringFullscreen) {
                                        continue;
                                    }
                                    if (entry.def.isDoubleTap() && entry.def.modifiers == matchedMod) {
                                        if (entry.def.hasSideConstraint()) {
                                            const uint8_t trigBit = physicalBitForVk(data->vkCode);
                                            if (trigBit == 0 || (entry.def.normalizedModSideMask() & trigBit) != trigBit) {
                                                continue;
                                            }
                                        }
                                        cbToFire = entry.callback;
                                        matchedName = entry.name;
                                        break;
                                    }
                                }
                            }
                            if (cbToFire) {
                                if (triggeredMod == DoubleTapModifier::Alt && !isUnitTestSynthetic) {
                                    suppressAltMenuActivation();
                                }
                                LOG_DEBUG("[HotkeyDoubleTap] Triggered hook double-tap hotkey: name={}", matchedName);
                                MainThreadDispatcher::instance().postDeferred([cb = std::move(cbToFire), matchedName]() {
                                    TraceId::Scope scope;
                                    try {
                                        cb();
                                    } catch (const std::exception& e) {
                                        LOG_ERROR("[HotkeyDoubleTap] Callback exception: name={}, error={}", matchedName, e.what());
                                    } catch (...) {
                                        LOG_ERROR("[HotkeyDoubleTap] Unknown callback exception: name={}", matchedName);
                                    }
                                });
                                // 严禁吞噬修饰键本身，照常放行至 CallNextHookEx 杜绝系统修饰键卡死
                            }
                        }
                    }

                    // --- 工业级双引擎底层键盘钩子兜底按键状态机 ---
                    const bool checkHookHotkeysNow =
                        self.m_hasHookHotkeys.load(std::memory_order_relaxed) &&
                        (!fullscreenSuspended || self.m_hasFullscreenAllowedHookHotkeys.load(std::memory_order_acquire));
                    if (checkHookHotkeysNow) {
                        const DWORD vk = data->vkCode;
                        bool isCandidate = false;
                        bool alreadyPressed = false;
                        uint64_t pressedTickMs = 0;
                        {
                            std::lock_guard lock(self.m_hookHotkeyMutex);
                            alreadyPressed = self.m_pressedHookVks.contains(vk);
                            if (alreadyPressed) {
                                if (const auto it = self.m_pressedHookVkTickMs.find(vk);
                                    it != self.m_pressedHookVkTickMs.end()) {
                                    pressedTickMs = it->second;
                                }
                            }
                            isCandidate = alreadyPressed || (!quickSwitchActive && self.m_registeredHookVks.contains(vk));
                        }

                        if (isCandidate) {
                            const bool isKeyDown = (wParam == WM_KEYDOWN || wParam == WM_SYSKEYDOWN);
                            const bool isKeyUp = (wParam == WM_KEYUP || wParam == WM_SYSKEYUP);

                            if (isKeyDown) {
                                if (alreadyPressed) {
                                    const bool asyncDown = (GetAsyncKeyState(static_cast<int>(vk)) & 0x8000) != 0;
                                    const bool isInjected = (data->flags & LLKHF_INJECTED) != 0;
                                    const uint64_t nowHealTick = GetTickCount64();
                                    if (shouldAutoHealStalePressedHookVk(
                                            alreadyPressed, asyncDown, isInjected, nowHealTick, pressedTickMs)) {
                                        std::lock_guard lock(self.m_hookHotkeyMutex);
                                        self.m_pressedHookVks.erase(vk);
                                        self.m_pressedHookVkTickMs.erase(vk);
                                        alreadyPressed = false;
                                        LOG_DEBUG("KeyboardHook: auto-healed stale pressed hook vk=0x{:X}", vk);
                                    } else {
                                        // 真实物理长按连击：持续消费按键，彻底防止连击穿透至前台应用，同时绝不重复触发回调
                                        return 1;
                                    }
                                }

                                // 首次按下：计算当前逻辑修饰键 + 物理按住且被我方 SendInput 临时软释放的修饰键真态
                                const uint8_t testMods = s_allowInjectedKeyboard
                                    ? self.m_testModifierMask.load(std::memory_order_relaxed)
                                    : 0;
                                uint8_t logicalMask = 0;
                                if (g_inDirectUnitTestInject ? ((testMods & kModMaskCtrl) != 0) : (((GetAsyncKeyState(VK_CONTROL) & 0x8000) != 0) || ((testMods & kModMaskCtrl) != 0))) {
                                    logicalMask |= kModMaskCtrl;
                                }
                                if (g_inDirectUnitTestInject ? ((testMods & kModMaskAlt) != 0) : (((GetAsyncKeyState(VK_MENU) & 0x8000) != 0) || ((testMods & kModMaskAlt) != 0))) {
                                    logicalMask |= kModMaskAlt;
                                }
                                if (g_inDirectUnitTestInject ? ((testMods & kModMaskShift) != 0) : (((GetAsyncKeyState(VK_SHIFT) & 0x8000) != 0) || ((testMods & kModMaskShift) != 0))) {
                                    logicalMask |= kModMaskShift;
                                }
                                if (g_inDirectUnitTestInject
                                        ? ((testMods & kModMaskWin) != 0)
                                        : (((GetAsyncKeyState(VK_LWIN) & 0x8000) != 0) ||
                                           ((GetAsyncKeyState(VK_RWIN) & 0x8000) != 0) ||
                                           ((testMods & kModMaskWin) != 0))) {
                                    logicalMask |= kModMaskWin;
                                }

                                const uint64_t nowTick = GetTickCount64();
                                const uint64_t softTick = self.m_softReleasedTickMs.load(std::memory_order_acquire);
                                uint8_t softMask = self.m_softReleasedModMask.load(std::memory_order_acquire);
                                const bool softWithinWindow =
                                    (softMask != 0) && (softTick != 0) && (nowTick >= softTick) &&
                                    ((nowTick - softTick) <= kSoftReleaseWindowMs);
                                if (softMask != 0 && !softWithinWindow) {
                                    self.m_softReleasedModMask.store(0, std::memory_order_release);
                                    softMask = 0;
                                }

                                // 跨 UAC / 锁屏陈旧物理位自愈：逻辑松开超过 150ms 即无条件清零，绝不被软释放掩码长时抑制
                                uint8_t physBits = self.m_physicalModBits.load(std::memory_order_acquire);
                                const uint64_t lastPhysDownTick = self.m_lastPhysicalModDownTickMs.load(std::memory_order_acquire);
                                const uint8_t staleClearMask = computeStalePhysicalModBitsToHeal(
                                    physBits, logicalMask, softMask, nowTick, softTick, lastPhysDownTick);
                                if (staleClearMask != 0) {
                                    physBits = static_cast<uint8_t>(
                                        self.m_physicalModBits.fetch_and(static_cast<uint8_t>(~staleClearMask), std::memory_order_acq_rel) &
                                        static_cast<uint8_t>(~staleClearMask));
                                    const uint8_t clearedGroupMask = collapsePhysicalModBits(staleClearMask);
                                    if (clearedGroupMask != 0) {
                                        softMask = static_cast<uint8_t>(
                                            self.m_softReleasedModMask.fetch_and(static_cast<uint8_t>(~clearedGroupMask), std::memory_order_acq_rel) &
                                            static_cast<uint8_t>(~clearedGroupMask));
                                    }
                                }

                                const uint8_t effectiveMask = resolveEffectiveModifierMask(
                                    logicalMask, physBits, softMask, softWithinWindow);
                                const bool hasCtrl  = (effectiveMask & kModMaskCtrl) != 0;
                                const bool hasAlt   = (effectiveMask & kModMaskAlt) != 0;
                                const bool hasShift = (effectiveMask & kModMaskShift) != 0;
                                const bool hasWin   = (effectiveMask & kModMaskWin) != 0;

                                ModKey currentMods = ModKey::None;
                                if (hasCtrl)  currentMods = currentMods | ModKey::Ctrl;
                                if (hasAlt)   currentMods = currentMods | ModKey::Alt;
                                if (hasShift) currentMods = currentMods | ModKey::Shift;
                                if (hasWin)   currentMods = currentMods | ModKey::Win;

                                // 惰性构筑 8 位有效物理修饰键位图：仅在遇到带左右侧别约束的候选热键时计算，
                                // 优先保留真实 m_physicalModBits（兼容软释放窗口单侧连射），且隔离 AltGr 合成假 LCtrl。
                                bool hasComputedEffectivePhysBits = false;
                                uint8_t effectivePhysBits = 0;
                                auto getEffectivePhysBits = [&]() -> uint8_t {
                                    if (hasComputedEffectivePhysBits) {
                                        return effectivePhysBits;
                                    }
                                    hasComputedEffectivePhysBits = true;
                                    const bool altGrOnlyCtrl =
                                        self.m_syntheticAltGrCtrlDown.load(std::memory_order_relaxed) &&
                                        !self.m_realLCtrlDown.load(std::memory_order_relaxed) &&
                                        !self.m_realRCtrlDown.load(std::memory_order_relaxed);
                                    auto resolveGroupBits = [&](uint8_t groupMask, uint8_t lBit, uint8_t rBit,
                                                                int lVk, int rVk, bool blockAsyncFallback) {
                                        if ((effectiveMask & groupMask) == 0) {
                                            return;
                                        }
                                        const uint8_t physPair = static_cast<uint8_t>(physBits & (lBit | rBit));
                                        if (physPair != 0) {
                                            effectivePhysBits = static_cast<uint8_t>(effectivePhysBits | physPair);
                                            return;
                                        }
                                        if (blockAsyncFallback) {
                                            return;
                                        }
                                        if ((GetAsyncKeyState(lVk) & 0x8000) != 0) {
                                            effectivePhysBits = static_cast<uint8_t>(effectivePhysBits | lBit);
                                        }
                                        if ((GetAsyncKeyState(rVk) & 0x8000) != 0) {
                                            effectivePhysBits = static_cast<uint8_t>(effectivePhysBits | rBit);
                                        }
                                    };
                                    resolveGroupBits(kModMaskCtrl,  kPhysBitLCtrl,  kPhysBitRCtrl,  VK_LCONTROL, VK_RCONTROL, altGrOnlyCtrl);
                                    resolveGroupBits(kModMaskAlt,   kPhysBitLAlt,   kPhysBitRAlt,   VK_LMENU,    VK_RMENU,    false);
                                    resolveGroupBits(kModMaskShift, kPhysBitLShift, kPhysBitRShift, VK_LSHIFT,   VK_RSHIFT,   false);
                                    resolveGroupBits(kModMaskWin,   kPhysBitLWin,   kPhysBitRWin,   VK_LWIN,     VK_RWIN,     false);
                                    return effectivePhysBits;
                                };

                                HotkeyCallback cbToFire;
                                std::string matchedName;
                                {
                                    std::lock_guard lock(self.m_hookHotkeyMutex);
                                    // 瞬态高优上下文钩子热键（如长截图运行期热键）严格优先；其次精确侧别约束优先于任意侧别匹配
                                    const HookHotkeyEntry* bestMatch = nullptr;
                                    for (const auto& [id, entry] : self.m_hookHotkeys) {
                                        if (fullscreenSuspended && !entry.allowDuringFullscreen) {
                                            continue;
                                        }
                                        if (entry.def.isDoubleTap() || entry.def.virtualKey != vk) {
                                            continue;
                                        }
                                        const bool entryHasSide = entry.def.hasSideConstraint();
                                        const bool matched = entryHasSide
                                            ? entry.def.matchesPhysicalModBits(getEffectivePhysBits())
                                            : (entry.def.modifiers == currentMods);
                                        if (matched) {
                                            if (entry.highPriority) {
                                                bestMatch = &entry;
                                                break;
                                            }
                                            if (!bestMatch || (!bestMatch->def.hasSideConstraint() && entryHasSide)) {
                                                bestMatch = &entry;
                                            }
                                        }
                                    }
                                    if (bestMatch) {
                                        self.m_pressedHookVks.insert(vk);
                                        self.m_pressedHookVkTickMs[vk] = nowTick;
                                        cbToFire = bestMatch->callback;
                                        matchedName = bestMatch->name;
                                    }
                                }

                                if (cbToFire) {
                                    if (softMask != 0 && ((effectiveMask & ~logicalMask) != 0)) {
                                        // 连射期间自动续期软释放时间窗，支撑按住修饰键连续粘贴大批量队列
                                        self.m_softReleasedTickMs.store(nowTick, std::memory_order_release);
                                    }
                                    LOG_DEBUG("底层键盘钩子快捷键触发: name={}", matchedName);
                                    if (hasWin && !isUnitTestSynthetic) {
                                        suppressWinStartMenu();
                                    }
                                    if (((hasAlt && (logicalMask & kModMaskAlt) != 0) ||
                                         (hasShift && !hasCtrl && !hasAlt && !hasWin && (logicalMask & kModMaskShift) != 0)) &&
                                        !isUnitTestSynthetic) {
                                        // 注入无害未分配虚键 0xFC (VK_NONAME) Down+Up 中和脉冲：
                                        // - 含 Alt 时阻断前景菜单栏激活；
                                        // - 纯 Shift+单键（如 Shift+V）时阻断中文输入法把孤立 Shift 抬起误判为切换中英文，且绝不卡住 Shift 状态。
                                        suppressAltMenuActivation();
                                    }
                                    // 若开启了按键回显 (Keycast)，在消费钩子热键的同时准确回显完整组合键（如连续 Alt+Q）
                                    if (self.m_pendingModifierVk.load(std::memory_order_relaxed) != 0) {
                                        self.m_comboTriggered.store(true, std::memory_order_relaxed);
                                    }
                                    {
                                        const bool captureOverlayActiveNow = self.isAnyCaptureOverlayVisible();
                                        const bool isRecordingNow = self.m_recordingMode.load(std::memory_order_relaxed);
                                        const bool allowKeycast =
                                            (!captureOverlayActiveNow || isRecordingNow) &&
                                            (!fullscreenSuspended || isRecordingNow ||
                                             !self.m_keycastAutoBypassFullscreen.load(std::memory_order_relaxed));
                                        auto* kcInfoCb = allowKeycast
                                            ? self.m_keycastKeyInfoCallbackPtr.load(std::memory_order_acquire)
                                            : nullptr;
                                        auto* kcRawCb = allowKeycast
                                            ? self.m_keycastCallbackPtr.load(std::memory_order_acquire)
                                            : nullptr;
                                        if ((kcInfoCb && *kcInfoCb) || (kcRawCb && *kcRawCb)) {
                                            UINT scanCode = data->scanCode;
                                            if (data->flags & LLKHF_EXTENDED) {
                                                scanCode |= 0xE000;
                                            }
                                            const uint8_t mode = self.m_filterMode.load(std::memory_order_relaxed);
                                            const std::string filterMode = (mode == 1)
                                                ? "all_keys"
                                                : (mode == 2 ? "shortcuts_only"
                                                             : (mode == 3 ? "with_single_modifiers" : "smart_shortcuts"));
                                            const bool includeFn = isRecordingNow ? true : self.m_includeFunctionKeys.load(std::memory_order_relaxed);
                                            KeycastKeyInfo info = KeyTranslator::resolveKeycastEvent(
                                                vk, scanCode, hasCtrl, hasAlt, hasShift, hasWin, filterMode, includeFn);
                                            info.vkCode = vk;
                                            info.rawScanCode = data->scanCode;
                                            if (info.shouldDisplay) {
                                                if (kcInfoCb && *kcInfoCb) {
                                                    (*kcInfoCb)(info);
                                                } else if (kcRawCb && *kcRawCb) {
                                                    (*kcRawCb)(info.rawKey);
                                                }
                                            }
                                        }
                                    }
                                    MainThreadDispatcher::instance().postDeferred([cb = std::move(cbToFire), matchedName]() {
                                        TraceId::Scope scope;
                                        try {
                                            cb();
                                        } catch (const std::exception& e) {
                                            LOG_ERROR("底层键盘钩子快捷键回调异常: name={}, error={}", matchedName, e.what());
                                        } catch (...) {
                                            LOG_ERROR("底层键盘钩子快捷键未知异常: name={}", matchedName);
                                        }
                                    });
                                    return 1; // 消费按键，彻底阻断 Explorer / 原生系统帮助窗口响应
                                }
                            } else if (isKeyUp) {
                                bool wasPressed = false;
                                {
                                    std::lock_guard lock(self.m_hookHotkeyMutex);
                                    if (self.m_pressedHookVks.contains(vk)) {
                                        self.m_pressedHookVks.erase(vk);
                                        self.m_pressedHookVkTickMs.erase(vk);
                                        wasPressed = true;
                                    }
                                }
                                if (wasPressed) {
                                    // 连带消费 KeyUp，避免前台程序收到孤立 KeyUp 导致按键卡滞
                                    return 1;
                                }
                            }
                        }
                    }
                }

                if (!localHotkeysSuspended) {
                    // 优先执行自定义按键拦截器（例如 QuickLook 空格预览）— 0 锁原子读
                    if (auto* interceptor = self.m_keyInterceptorPtr.load(std::memory_order_acquire);
                        interceptor && *interceptor && (*interceptor)(data->vkCode, wParam)) {
                        return 1; // 消费并拦截按键
                    }

                    // 文件对话框 / 资源管理器直接打字唤起内嵌搜索拦截器（严格在 QuickLook 之后，且非注入/非切窗/非截图态）— 0 锁原子读
                    if (!quickSwitchActive && !self.isAnyCaptureOverlayVisible() &&
                        ((data->flags & LLKHF_INJECTED) == 0)) {
                        if (auto* directType = self.m_directTypeInterceptorPtr.load(std::memory_order_acquire);
                            directType && *directType && (*directType)(*data, wParam)) {
                            return 1;
                        }
                        if (auto* explorerDirectType = self.m_explorerDirectTypeInterceptorPtr.load(std::memory_order_acquire);
                            explorerDirectType && *explorerDirectType && (*explorerDirectType)(*data, wParam)) {
                            return 1;
                        }
                    }
                }

                // 共享单钩子文本扩展观察者：在未被拦截的非注入物理按键按下时直达 TextExpander（全进程仅 1 条 WH_KEYBOARD_LL）；
                // 当观察者返回 true 时同步吞掉该分隔键（如 Tab / Enter），并在 1500ms TTL 内连带吞掉配对 KeyUp，杜绝目标应用跳焦或提前提交。
                if ((data->flags & LLKHF_INJECTED) == 0) {
                    if ((wParam == WM_KEYUP || wParam == WM_SYSKEYUP) &&
                        self.m_hasConsumedTextExpanderVk.load(std::memory_order_acquire)) {
                        bool consumedUp = false;
                        {
                            std::lock_guard teLock(self.m_textExpanderConsumeMutex);
                            if (const auto it = self.m_consumedTextExpanderVks.find(data->vkCode);
                                it != self.m_consumedTextExpanderVks.end()) {
                                consumedUp = isConsumedTextExpanderVkAlive(it->second, entryTickMs);
                                self.m_consumedTextExpanderVks.erase(it);
                            }
                            for (auto cleanIt = self.m_consumedTextExpanderVks.begin();
                                 cleanIt != self.m_consumedTextExpanderVks.end();) {
                                if (!isConsumedTextExpanderVkAlive(cleanIt->second, entryTickMs)) {
                                    cleanIt = self.m_consumedTextExpanderVks.erase(cleanIt);
                                } else {
                                    ++cleanIt;
                                }
                            }
                            if (self.m_consumedTextExpanderVks.empty()) {
                                self.m_hasConsumedTextExpanderVk.store(false, std::memory_order_release);
                            }
                        }
                        if (consumedUp) {
                            return 1;
                        }
                    } else if (wParam == WM_KEYDOWN || wParam == WM_SYSKEYDOWN) {
                        if (auto* teObs = self.m_textExpanderObserverPtr.load(std::memory_order_acquire);
                            teObs && *teObs && (*teObs)(*data, wParam)) {
                            {
                                std::lock_guard teLock(self.m_textExpanderConsumeMutex);
                                self.m_consumedTextExpanderVks[data->vkCode] = entryTickMs;
                                self.m_hasConsumedTextExpanderVk.store(true, std::memory_order_release);
                            }
                            return 1;
                        }
                    }
                }

                const bool captureOverlayActive = self.isAnyCaptureOverlayVisible();

                // 截图/长截图选区微调期间（如 WASD/方向键）与外部注入按键不污染日常打字统计；
                // 默认经无锁 KeyPressRepeatFilter 过滤 OS HID 长按自动连发，仅计物理按压次数 (#533)。
                if (allowConservativeInputLayer && !captureOverlayActive &&
                    (wParam == WM_KEYDOWN || wParam == WM_SYSKEYDOWN)) {
                    auto& stats = StatsManager::instance();
                    if (stats.isCollectionEnabled() &&
                        self.m_statsRepeatFilter.onKeyDown(statsVk, stats.isCountKeyRepeat())) {
                        stats.recordKey(statsVk);
                    }
                }

                // --- 广义组合键回显与修饰键状态机 ---
                const bool isRecording = self.m_recordingMode.load(std::memory_order_relaxed);
                const bool allowKeycastNow = allowConservativeInputLayer &&
                                             (!captureOverlayActive || isRecording) &&
                                             (!fullscreenSuspended || isRecording ||
                                              !self.m_keycastAutoBypassFullscreen.load(std::memory_order_relaxed));
                if (captureOverlayActive && !isRecording) {
                    self.m_pendingModifierVk.store(0, std::memory_order_relaxed);
                    self.m_comboTriggered.store(false, std::memory_order_relaxed);
                }
                auto* keycastKeyInfoCallback = allowKeycastNow
                    ? self.m_keycastKeyInfoCallbackPtr.load(std::memory_order_acquire)
                    : nullptr;
                auto* keycastCallback = allowKeycastNow
                    ? self.m_keycastCallbackPtr.load(std::memory_order_acquire)
                    : nullptr;

                if ((keycastKeyInfoCallback && *keycastKeyInfoCallback) ||
                    (keycastCallback && *keycastCallback)) {
                    uint8_t mode = self.m_filterMode.load(std::memory_order_relaxed);
                    // 录屏模式严格尊重用户按键过滤策略（默认 smart_shortcuts 智能静默拼音/密码打字，杜绝全屏刷屏；
                    // 仅在用户显式配置 all_keys 时才回显普通打字）
                    std::string filterMode = (mode == 1)
                        ? "all_keys"
                        : (mode == 2 ? "shortcuts_only"
                                     : (mode == 3 ? "with_single_modifiers" : "smart_shortcuts"));
                    const bool includeFunctionKeys = isRecording ? true : self.m_includeFunctionKeys.load(std::memory_order_relaxed);

                    DWORD vk = data->vkCode;
                    bool isMod = KeyTranslator::isModifierKey(vk);

                    const uint8_t testMods = s_allowInjectedKeyboard
                        ? self.m_testModifierMask.load(std::memory_order_relaxed)
                        : 0;
                    bool hasCtrl  = g_inDirectUnitTestInject
                        ? ((testMods & 0x01) != 0)
                        : (((GetAsyncKeyState(VK_CONTROL) & 0x8000) != 0) || ((testMods & 0x01) != 0));
                    bool hasAlt   = g_inDirectUnitTestInject
                        ? ((testMods & 0x02) != 0)
                        : (((GetAsyncKeyState(VK_MENU) & 0x8000) != 0) || ((testMods & 0x02) != 0));
                    bool hasShift = g_inDirectUnitTestInject
                        ? ((testMods & 0x04) != 0)
                        : (((GetAsyncKeyState(VK_SHIFT) & 0x8000) != 0) || ((testMods & 0x04) != 0));
                    bool hasWin   = g_inDirectUnitTestInject
                        ? ((testMods & 0x08) != 0)
                        : (((GetAsyncKeyState(VK_LWIN) & 0x8000) != 0) ||
                           ((GetAsyncKeyState(VK_RWIN) & 0x8000) != 0) ||
                           ((testMods & 0x08) != 0));

                    // 1. 处理 KeyDown 事件
                    if (wParam == WM_KEYDOWN || wParam == WM_SYSKEYDOWN) {
                        if (isMod) {
                            // 修饰键单按时进入暂存态，不立即弹出回显（等待 KeyUp 或后续组合键触发）
                            self.m_pendingModifierVk.store(vk, std::memory_order_relaxed);
                            self.m_comboTriggered.store(false, std::memory_order_relaxed);
                        } else {
                            // 主键按下，如果此前有暂存的修饰键，标记组合键已触发（吞掉单修饰键）
                            if (self.m_pendingModifierVk.load(std::memory_order_relaxed) != 0) {
                                self.m_comboTriggered.store(true, std::memory_order_relaxed);
                            }

                            UINT scanCode = data->scanCode;
                            if (data->flags & LLKHF_EXTENDED) {
                                scanCode |= 0xE000;
                            }

                            if (!hasCtrl) {
                                self.m_syntheticAltGrCtrlDown.store(false, std::memory_order_relaxed);
                                self.m_realLCtrlDown.store(false, std::memory_order_relaxed);
                                self.m_realRCtrlDown.store(false, std::memory_order_relaxed);
                            }

                            // 权威按键意图裁决与 Shift 折叠
                            KeycastKeyInfo info = KeyTranslator::resolveKeycastEvent(
                                vk,
                                scanCode,
                                hasCtrl,
                                hasAlt,
                                hasShift,
                                hasWin,
                                filterMode,
                                includeFunctionKeys
                            );
                            info.vkCode = vk;
                            info.rawScanCode = data->scanCode;
                            info.isPureAltGr =
                                hasCtrl && hasAlt && !hasWin &&
                                self.m_syntheticAltGrCtrlDown.load(std::memory_order_relaxed) &&
                                !self.m_realLCtrlDown.load(std::memory_order_relaxed) &&
                                !self.m_realRCtrlDown.load(std::memory_order_relaxed);

                            if (info.shouldDisplay) {
                                if (keycastKeyInfoCallback && *keycastKeyInfoCallback) {
                                    (*keycastKeyInfoCallback)(info);
                                } else if (keycastCallback && *keycastCallback) {
                                    (*keycastCallback)(info.rawKey);
                                }
                            }
                        }
                    }
                    // 2. 处理 KeyUp 事件（用于单按修饰键判定）
                    else if (wParam == WM_KEYUP || wParam == WM_SYSKEYUP) {
                        if (isMod) {
                            bool shouldEmitSingleMod = false;
                            DWORD targetVk = 0;
                            if (self.m_pendingModifierVk.load(std::memory_order_relaxed) == vk &&
                                !self.m_comboTriggered.load(std::memory_order_relaxed)) {
                                if (filterMode == "with_single_modifiers" || filterMode == "all_keys") {
                                    shouldEmitSingleMod = true;
                                    targetVk = vk;
                                }
                            }
                            self.m_pendingModifierVk.store(0, std::memory_order_relaxed);
                            self.m_comboTriggered.store(false, std::memory_order_relaxed);

                            if (shouldEmitSingleMod) {
                                std::string modName = "Ctrl";
                                if (targetVk == VK_LMENU || targetVk == VK_RMENU || targetVk == VK_MENU) modName = "Alt";
                                else if (targetVk == VK_LSHIFT || targetVk == VK_RSHIFT || targetVk == VK_SHIFT) modName = "Shift";
                                else if (targetVk == VK_LWIN || targetVk == VK_RWIN) modName = "Win";

                                KeycastKeyInfo modInfo;
                                modInfo.tokens = {modName};
                                modInfo.rawKey = modName;
                                modInfo.isShortcut = false;
                                modInfo.shouldDisplay = true;

                                if (keycastKeyInfoCallback && *keycastKeyInfoCallback) {
                                    (*keycastKeyInfoCallback)(modInfo);
                                } else if (keycastCallback && *keycastCallback) {
                                    (*keycastCallback)(modName);
                                }
                            }
                        }
                    }
                }
            }
        } catch (const std::exception& e) {
            LOG_ERROR("KeyboardHook 发生未捕获异常 {}", e.what());
        } catch (...) {
            LOG_ERROR("KeyboardHook 发生未知异常");
        }
    }

    return latencyGuard.callNextHook(self.m_hookHandle.load(std::memory_order_relaxed));
}

} // namespace tools3000::core

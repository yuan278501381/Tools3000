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
#include <algorithm>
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
constexpr ULONG_PTR kTestInjectedExtraInfoTag = 0x54455354u;       // "TEST"
// 仅在进程内 KeyboardHook::injectTestKeyEvent / dispatchRawKeyEventForTesting 同步直调 lowLevelKeyboardProc 期间为 true：
// 严格区分“纯单元测试合成事件（仅读 m_testModifierMask，免疫宿主机物理按键）”与“实机 E2E 通过 OS SendInput 注入的带 TEST 标签按键（需读取 OS GetAsyncKeyState）”。
thread_local bool g_inDirectUnitTestInject = false;
struct ScopedDirectUnitTestInject {
    bool prev;
    ScopedDirectUnitTestInject() noexcept : prev(g_inDirectUnitTestInject) { g_inDirectUnitTestInject = true; }
    ~ScopedDirectUnitTestInject() noexcept { g_inDirectUnitTestInject = prev; }
};
// 键鼠映射输出 (T3RO) 同步重入深度守卫：允许外层正常进入热键层，严禁处理 T3RO 期间同步递归再触发 T3RO 形成死循环。
thread_local uint32_t g_remapperOutputDispatchDepth = 0;
struct ScopedRemapperOutputDispatchGuard {
    bool active = false;
    explicit ScopedRemapperOutputDispatchGuard(bool enable) noexcept : active(enable) {
        if (active) {
            ++g_remapperOutputDispatchDepth;
        }
    }
    ~ScopedRemapperOutputDispatchGuard() noexcept {
        if (active && g_remapperOutputDispatchDepth > 0) {
            --g_remapperOutputDispatchDepth;
        }
    }
};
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
    InputArbitrator::instance().setKeyboardTransientResetHook(&KeyboardHook::onContextTransientReset);
}

KeyboardHook::~KeyboardHook() {
    InputArbitrator::instance().setKeyboardTransientResetHook(nullptr);
    uninstall();
    clearCallbacks();
    {
        std::lock_guard lock(m_hookHotkeyWriteMutex);
        m_hotkeySnapshotPtr.store(nullptr, std::memory_order_seq_cst);
        m_hotkeySnapshotHolder.reset();
        m_retiredHotkeySnapshots.clear();
    }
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
    bool callbackActiveOrRecentEvent = (InputArbitrator::instance().activeKeyboardHookCalls() > 0u);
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
                        (InputArbitrator::instance().activeKeyboardHookCalls() > 0u) ||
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
    if (InputArbitrator::instance().activeKeyboardHookCalls() == 0u) {
        m_retiredKeycastCallbacks.clear();
        m_retiredKeycastKeyInfoCallbacks.clear();
        m_retiredNativeCaptureCallbacks.clear();
    }
}

void KeyboardHook::reclaimRetiredHotkeySnapshotsLocked() noexcept {
    if (InputArbitrator::instance().activeKeyboardHookCalls() == 0u) {
        m_retiredHotkeySnapshots.clear();
    }
}

// 签名判定、菜单中和脉冲、修饰键策略与状态复位实现见 KeyboardHookState.cpp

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
    InputArbitrator::instance().fastDetachForOsShutdown();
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
    m_lastPhysicalModDownTickMs.store(0, std::memory_order_release);
    resetTransientKeyState();
    {
        std::lock_guard lock(m_callbackMutex);
        reclaimRetiredCallbacksLocked();
    }
    {
        std::lock_guard lock(m_hookHotkeyWriteMutex);
        reclaimRetiredHotkeySnapshotsLocked();
    }
    InputArbitrator::instance().reclaimRetiredKeyboardSlots();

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
    const bool consumed = lowLevelKeyboardProc(HC_ACTION, wParam, reinterpret_cast<LPARAM>(&kbd)) != 0;
    // 模拟 Windows 内核在 CallNextHookEx 返回后更新逻辑修饰键态：
    // 当测试直接派发带 T3RO 的映射修饰键且未被钩子拦截时，同步 m_testModifierMask 以便后续组合热键单测精确复现真实 OS 行为。
    if (!consumed && isRemapperOutputExtraInfo(extraInfo)) {
        const uint8_t physBit = physicalBitForVk(vkCode);
        const uint8_t groupMask = modMaskForPhysicalBit(physBit);
        if (groupMask != 0) {
            m_allowInjectedKeyboardForTest.store(true, std::memory_order_release);
            if (isKeyUp) {
                const uint8_t remainingCollapsed = collapsePhysicalModBits(
                    m_physicalModBits.load(std::memory_order_acquire));
                if ((remainingCollapsed & groupMask) == 0) {
                    m_testModifierMask.fetch_and(static_cast<uint8_t>(~groupMask), std::memory_order_relaxed);
                }
            } else {
                m_testModifierMask.fetch_or(groupMask, std::memory_order_relaxed);
            }
        }
    }
    return consumed;
}

void KeyboardHook::rebuildHookHotkeySnapshotLocked() {
    auto next = std::make_unique<HookHotkeySnapshot>();
    next->entries.reserve(m_hookHotkeys.size());
    for (const auto& [_, entry] : m_hookHotkeys) {
        next->entries.push_back(entry);
        if (entry.def.isDoubleTap()) {
            const uint8_t bit = doubleTapMaskFromModKey(entry.def.modifiers);
            next->doubleTapMask |= bit;
            if (entry.allowDuringFullscreen) {
                next->fullscreenAllowedDoubleTapMask |= bit;
            }
        } else if (entry.def.virtualKey != 0) {
            next->hasNonDouble = true;
            if (entry.def.virtualKey < 256u) {
                next->vkBitmap[entry.def.virtualKey >> 6] |=
                    (1ULL << (entry.def.virtualKey & 63u));
            }
            if (entry.allowDuringFullscreen) {
                next->hasFullscreenAllowedNonDouble = true;
            }
        }
    }
    next->hasAny = !next->entries.empty();

    std::sort(next->entries.begin(), next->entries.end(),
              [](const HookHotkeyEntry& a, const HookHotkeyEntry& b) {
                  const int rankA = a.highPriority ? 0 : (a.def.hasSideConstraint() ? 1 : 2);
                  const int rankB = b.highPriority ? 0 : (b.def.hasSideConstraint() ? 1 : 2);
                  if (rankA != rankB) {
                      return rankA < rankB;
                  }
                  return a.id < b.id;
              });

    if (m_hotkeySnapshotHolder) {
        m_retiredHotkeySnapshots.push_back(std::move(m_hotkeySnapshotHolder));
    }
    m_hotkeySnapshotHolder = std::move(next);
    m_hotkeySnapshotPtr.store(m_hotkeySnapshotHolder.get(), std::memory_order_seq_cst);
    reclaimRetiredHotkeySnapshotsLocked();
}

bool KeyboardHook::registerHookHotkey(int id, const HotkeyDef& def, const std::string& name, HotkeyCallback cb, bool highPriority, bool allowDuringFullscreen) {
    std::lock_guard lock(m_hookHotkeyWriteMutex);
    m_hookHotkeys[id] = HookHotkeyEntry{id, def, name, std::move(cb), highPriority, allowDuringFullscreen};
    if (!def.isDoubleTap() && def.virtualKey != 0) {
        // 防模态退场连击回弹：若重新挂载热键瞬间物理按键仍处于按住态（如截图内刚用同名 F3/F1 触发交付尚未松手），
        // 预先标记为已按下，吞噬本次残留 auto-repeat，直到用户物理松手后的下一次全新按压才触发全局热键。
        if ((GetAsyncKeyState(static_cast<int>(def.virtualKey)) & 0x8000) != 0) {
            m_pressedHookVkTable.insert(def.virtualKey, GetTickCount64());
        }
    }
    rebuildHookHotkeySnapshotLocked();
    return true;
}

void KeyboardHook::setHookHotkeyAllowDuringFullscreen(int id, bool allow) {
    std::lock_guard lock(m_hookHotkeyWriteMutex);
    const auto it = m_hookHotkeys.find(id);
    if (it == m_hookHotkeys.end() || it->second.allowDuringFullscreen == allow) {
        return;
    }
    it->second.allowDuringFullscreen = allow;
    rebuildHookHotkeySnapshotLocked();
}

void KeyboardHook::unregisterHookHotkey(int id) {
    std::lock_guard lock(m_hookHotkeyWriteMutex);
    m_hookHotkeys.erase(id);
    m_pressedHookVkTable.clear();
    rebuildHookHotkeySnapshotLocked();
}

void KeyboardHook::clearHookHotkeys() {
    std::lock_guard lock(m_hookHotkeyWriteMutex);
    m_hookHotkeys.clear();
    m_pressedHookVkTable.clear();
    m_doubleTapResetPending.store(true, std::memory_order_release);
    m_hotkeySnapshotPtr.store(nullptr, std::memory_order_seq_cst);
    if (m_hotkeySnapshotHolder) {
        m_retiredHotkeySnapshots.push_back(std::move(m_hotkeySnapshotHolder));
    }
    reclaimRetiredHotkeySnapshotsLocked();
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
        m_nativeCaptureCallbackPtr.store(nullptr, std::memory_order_seq_cst);
        if (m_nativeCaptureCallbackHolder) {
            m_retiredNativeCaptureCallbacks.push_back(std::move(m_nativeCaptureCallbackHolder));
        }
        reclaimRetiredCallbacksLocked();
    }
    InputArbitrator::instance().clearKeyboardSlots();
    InputArbitrator::instance().setContextBit(InputContextBits::kNativeCaptureActive, false);
    m_nativeCaptureConsumedTable.clear();
    m_consumedContextTable.clear();
    clearConsumedTextExpanderVks();
    clearHookHotkeys();
}

bool KeyboardHook::hasHookHotkeys() const {
    const auto* snap = m_hotkeySnapshotPtr.load(std::memory_order_acquire);
    return snap != nullptr && snap->hasAny;
}

bool KeyboardHook::hasActiveDoubleTapModifier(ModKey mod) const noexcept {
    const uint8_t bit = doubleTapMaskFromModKey(mod);
    if (bit == 0) return false;
    const auto* snap = m_hotkeySnapshotPtr.load(std::memory_order_acquire);
    return snap != nullptr && (snap->doubleTapMask & bit) != 0;
}

void KeyboardHook::notifyMouseActivity() noexcept {
    const auto* snap = m_hotkeySnapshotPtr.load(std::memory_order_acquire);
    if (snap != nullptr && snap->doubleTapMask != 0) {
        m_doubleTapMouseAbort.store(true, std::memory_order_release);
    }
}

void KeyboardHook::setRecordingMode(bool enabled) {
    InputArbitrator::instance().setContextBit(InputContextBits::kRecordingMode, enabled);
    if (enabled) {
        LOG_INFO("KeyboardHook: 激活录屏智能按键回显模式");
    } else {
        LOG_INFO("KeyboardHook: 恢复日常按键过滤模式");
    }
}

bool KeyboardHook::isRecordingMode() const {
    return InputArbitrator::instance().hasContextBit(InputContextBits::kRecordingMode);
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
    auto& arb = InputArbitrator::instance();
    if (!interceptor) {
        arb.clearKeyboardSlot(KeyboardSlotId::KeyInterceptor);
        return;
    }
    arb.setKeyboardSlot(
        KeyboardSlotId::KeyInterceptor,
        [fn = std::move(interceptor)](const KBDLLHOOKSTRUCT& data, WPARAM wParam, ModKey) -> bool {
            return fn(data.vkCode, wParam);
        });
}

void KeyboardHook::setContextPriorityInterceptor(std::function<bool(DWORD vkCode, WPARAM wParam, ModKey mods)> interceptor) {
    auto& arb = InputArbitrator::instance();
    if (!interceptor) {
        arb.clearKeyboardSlot(KeyboardSlotId::ContextPriority);
    } else {
        arb.setKeyboardSlot(
            KeyboardSlotId::ContextPriority,
            [fn = std::move(interceptor)](const KBDLLHOOKSTRUCT& data, WPARAM wParam, ModKey mods) -> bool {
                return fn(data.vkCode, wParam, mods);
            });
    }
    m_consumedContextTable.clear();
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
    auto& arb = InputArbitrator::instance();
    if (!interceptor) {
        arb.clearKeyboardSlot(KeyboardSlotId::LowLevelKey);
        return;
    }
    arb.setKeyboardSlot(
        KeyboardSlotId::LowLevelKey,
        [fn = std::move(interceptor)](const KBDLLHOOKSTRUCT& data, WPARAM wParam, ModKey) -> bool {
            return fn(data, wParam);
        });
}

void KeyboardHook::setKeyboardActivityCallback(std::function<void(DWORD vkCode, WPARAM wParam)> cb) {
    auto& arb = InputArbitrator::instance();
    if (!cb) {
        arb.clearKeyboardSlot(KeyboardSlotId::ActivityNotify);
        return;
    }
    arb.setKeyboardSlot(
        KeyboardSlotId::ActivityNotify,
        [fn = std::move(cb)](const KBDLLHOOKSTRUCT& data, WPARAM wParam, ModKey) -> bool {
            fn(data.vkCode, wParam);
            return false;
        });
}

void KeyboardHook::setTextExpanderObserver(std::function<bool(const KBDLLHOOKSTRUCT& data, WPARAM wParam)> observer) {
    auto& arb = InputArbitrator::instance();
    if (!observer) {
        arb.clearKeyboardSlot(KeyboardSlotId::TextExpanderObserve);
    } else {
        arb.setKeyboardSlot(
            KeyboardSlotId::TextExpanderObserve,
            [fn = std::move(observer)](const KBDLLHOOKSTRUCT& data, WPARAM wParam, ModKey) -> bool {
                return fn(data, wParam);
            });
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
    InputArbitrator::instance().setContextBit(InputContextBits::kNativeCaptureActive, active);
    if (!active || !allowSystemActionCombos) {
        m_nativeCapturePendingSoloWinVk.store(0, std::memory_order_release);
        m_nativeCaptureSawOtherKeyDuringWin.store(false, std::memory_order_release);
    }
}

bool KeyboardHook::isNativeCaptureActive() const noexcept {
    return InputArbitrator::instance().hasContextBit(InputContextBits::kNativeCaptureActive);
}

bool KeyboardHook::isNativeCaptureSystemCombosActive() const noexcept {
    return InputArbitrator::instance().hasContextBit(InputContextBits::kNativeCaptureActive) &&
           m_nativeCaptureSystemCombos.load(std::memory_order_acquire);
}

void KeyboardHook::setOverlayNavInterceptor(std::function<bool(DWORD vkCode, WPARAM wParam, ModKey mods)> interceptor) {
    if (interceptor) {
        install();
    }
    auto& arb = InputArbitrator::instance();
    if (!interceptor) {
        arb.clearKeyboardSlot(KeyboardSlotId::OverlayNav);
        return;
    }
    arb.setKeyboardSlot(
        KeyboardSlotId::OverlayNav,
        [fn = std::move(interceptor)](const KBDLLHOOKSTRUCT& data, WPARAM wParam, ModKey mods) -> bool {
            return fn(data.vkCode, wParam, mods);
        });
}

void KeyboardHook::setDirectTypeInterceptor(std::function<bool(const KBDLLHOOKSTRUCT& data, WPARAM wParam)> interceptor) {
    if (interceptor) {
        install();
    }
    auto& arb = InputArbitrator::instance();
    if (!interceptor) {
        arb.clearKeyboardSlot(KeyboardSlotId::DirectType);
        return;
    }
    arb.setKeyboardSlot(
        KeyboardSlotId::DirectType,
        [fn = std::move(interceptor)](const KBDLLHOOKSTRUCT& data, WPARAM wParam, ModKey) -> bool {
            return fn(data, wParam);
        });
}

void KeyboardHook::setExplorerDirectTypeInterceptor(std::function<bool(const KBDLLHOOKSTRUCT& data, WPARAM wParam)> interceptor) {
    if (interceptor) {
        install();
    }
    auto& arb = InputArbitrator::instance();
    if (!interceptor) {
        arb.clearKeyboardSlot(KeyboardSlotId::ExplorerDirectType);
        return;
    }
    arb.setKeyboardSlot(
        KeyboardSlotId::ExplorerDirectType,
        [fn = std::move(interceptor)](const KBDLLHOOKSTRUCT& data, WPARAM wParam, ModKey) -> bool {
            return fn(data, wParam);
        });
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

    // ── Tools3000 自身纯内部控制/回放注入防自回环硬门禁（O(1) 零锁最入口拦截，无条件透传 CallNextHookEx）──
    // 键鼠映射产出的逻辑按键 ("T3RO") 不在此短路，进入分层修饰键与热键匹配层，并由深度守卫杜绝同步重入死循环。
    bool isEarlyRemapperOutput = false;
    if (nCode >= 0 && lParam != 0) {
        const auto* earlyData = reinterpret_cast<const KBDLLHOOKSTRUCT*>(lParam);
        if (isInternalSyntheticKeyboardExtraInfo(earlyData->dwExtraInfo)) {
            return latencyGuard.callNextHook(self.m_hookHandle.load(std::memory_order_relaxed));
        }
        isEarlyRemapperOutput = isRemapperOutputExtraInfo(earlyData->dwExtraInfo);
        if (isEarlyRemapperOutput && g_remapperOutputDispatchDepth > 0) {
            return latencyGuard.callNextHook(self.m_hookHandle.load(std::memory_order_relaxed));
        }
    }
    ScopedRemapperOutputDispatchGuard remapperOutputGuard{isEarlyRemapperOutput};

    auto& arb = InputArbitrator::instance();
    const uint64_t ctx = arb.contextBits();

    // ── 残余配对 KeyUp 零漏拦截（无锁 FixedVkTtlTable 单原子读；即使录制态已在 KeyDown 后立即结束，仍拦截松手 KeyUp 防止唤醒 Win11 截图工具）──
    if (nCode >= 0 &&
        (wParam == WM_KEYUP || wParam == WM_SYSKEYUP) &&
        (ctx & InputContextBits::kNativeCaptureActive) == 0ULL) {
        const auto* data = reinterpret_cast<const KBDLLHOOKSTRUCT*>(lParam);
        if (data && self.m_nativeCaptureConsumedTable.consumeIfAlive(
                        data->vkCode, entryTickMs, kNativeCaptureConsumedKeyUpTtlMs)) {
            return 1;
        }
    }

    // ── 原生钩子辅助录键通道（在 kKeyboardPaused 期间主动工作，捕获 Win+V / PrintScreen / 系统单功能键等）──
    if (nCode >= 0 && (ctx & InputContextBits::kNativeCaptureActive) != 0ULL) {
        struct CaptureCallGuard {
            InputArbitrator& arbitrator;
            explicit CaptureCallGuard(InputArbitrator& a) noexcept : arbitrator(a) {
                arbitrator.enterKeyboardHookCall();
            }
            ~CaptureCallGuard() noexcept {
                arbitrator.leaveKeyboardHookCall();
            }
        } capGuard{arb};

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
                    self.m_nativeCaptureConsumedTable.insert(vk, entryTickMs);
                    return 1;
                }
                if (isKeyUp) {
                    const DWORD pendingWin = self.m_nativeCapturePendingSoloWinVk.exchange(0, std::memory_order_acq_rel);
                    const bool sawOther = self.m_nativeCaptureSawOtherKeyDuringWin.exchange(false, std::memory_order_acq_rel);
                    const bool wasConsumed = self.m_nativeCaptureConsumedTable.consumeIfPresent(vk);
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
                if (self.m_nativeCaptureConsumedTable.consumeIfPresent(vk)) {
                    return 1;
                }
            } else if (isKeyDown && !KeyTranslator::isModifierKey(vk) &&
                       isValidHotkeyMainVirtualKey(static_cast<UINT>(vk))) {
                // 录制态长按连击去重：若该主键刚刚已被录制态消费且尚未松手，直接吞噬 Auto-Repeat，
                // 绝不重复派发组合键或重复发射 suppressWinStartMenu() 掩码脉冲。
                if (self.m_nativeCaptureConsumedTable.isAlive(vk, entryTickMs, kNativeCaptureConsumedKeyUpTtlMs)) {
                    return 1;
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
                        self.m_nativeCaptureConsumedTable.insert(vk, entryTickMs);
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

    constexpr uint64_t kOuterBypassMask =
        InputContextBits::kKeyboardPaused |
        InputContextBits::kWindowPickerModal |
        InputContextBits::kSystemInterruptionMask;
    if (nCode >= 0 && (ctx & kOuterBypassMask) == 0ULL) {
        struct ActiveHookCallGuard {
            InputArbitrator& arbitrator;
            explicit ActiveHookCallGuard(InputArbitrator& a) noexcept : arbitrator(a) {
                arbitrator.enterKeyboardHookCall();
            }
            ~ActiveHookCallGuard() noexcept {
                arbitrator.leaveKeyboardHookCall();
            }
        } callGuard{arb};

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
                const bool isRemapperOutput = isEarlyRemapperOutput;
                const bool isExternalInjected = (data->flags & LLKHF_INJECTED) != 0;
                // Remapper 映射产物 (T3RO) 严格跳过保守观察层（StatsManager / TextExpander / DirectType / Keycast / Remapper），
                // 即使在测试环境开启 TOOLS3000_ALLOW_INJECTED_KEYBOARD=1 也绝不污染统计或二次触发改键。
                const bool allowConservativeInputLayer =
                    !isRemapperOutput && (!isExternalInjected || s_allowInjectedKeyboard);
                const bool isUnitTestSynthetic =
                    g_inDirectUnitTestInject || (data->dwExtraInfo == kTestInjectedExtraInfoTag);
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

                const uint8_t testMods = s_allowInjectedKeyboard
                    ? self.m_testModifierMask.load(std::memory_order_relaxed)
                    : 0;
                bool hasCachedLogicalMask = false;
                uint8_t cachedLogicalMask = 0;
                ModKey cachedLogicalMods = ModKey::None;
                auto getLiveLogicalMask = [&]() noexcept -> uint8_t {
                    if (!hasCachedLogicalMask) {
                        hasCachedLogicalMask = true;
                        cachedLogicalMask = g_inDirectUnitTestInject
                            ? testMods
                            : queryLiveLogicalModMask(testMods);
                        ModKey m = ModKey::None;
                        if (cachedLogicalMask & kModMaskCtrl)  m = m | ModKey::Ctrl;
                        if (cachedLogicalMask & kModMaskAlt)   m = m | ModKey::Alt;
                        if (cachedLogicalMask & kModMaskShift) m = m | ModKey::Shift;
                        if (cachedLogicalMask & kModMaskWin)   m = m | ModKey::Win;
                        cachedLogicalMods = m;
                    }
                    return cachedLogicalMask;
                };
                auto getLogicalMods = [&]() noexcept -> ModKey {
                    (void)getLiveLogicalMask();
                    return cachedLogicalMods;
                };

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
                                const uint8_t liveLogicalMask = getLiveLogicalMask();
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

                const bool fullscreenSuspended = (ctx & InputContextBits::kFullscreenKeyboard) != 0ULL;
                const bool remoteSuspended = (ctx & InputContextBits::kRemoteSuspended) != 0ULL;
                const bool localHotkeysSuspended = fullscreenSuspended || remoteSuspended;
                const bool captureOverlayActive = (ctx & InputContextBits::kAnyCaptureOverlayMask) != 0ULL;
                const bool isRecording = (ctx & InputContextBits::kRecordingMode) != 0ULL;

                // Slot 0: 长截图方向键/翻页键瞬态钩子（0 锁原子槽位）
                if (arb.dispatchKeyboardSlot(
                        KeyboardSlotId::ScrollCaptureNav, ctx, *data, wParam, ModKey::None)) {
                    return 1;
                }

                // Slot 1: 键盘活动监听器（例如鼠标聚光灯双击 Ctrl 与退场检测）— 0 锁原子槽位
                (void)arb.dispatchKeyboardSlot(
                    KeyboardSlotId::ActivityNotify, ctx, *data, wParam, ModKey::None);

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

                // Slot 2: 无焦点悬浮面板键盘导航拦截（如 WS_EX_NOACTIVATE 剪贴板窗体的 ↑↓/Enter/Esc/Ctrl+F）— 平时 1ns 跳过
                if (!quickSwitchActive && arb.hasKeyboardSlot(KeyboardSlotId::OverlayNav)) {
                    if (arb.dispatchKeyboardSlot(
                            KeyboardSlotId::OverlayNav, ctx, *data, wParam, getLogicalMods())) {
                        return 1;
                    }
                }

                // 截图/长截图选区微调期间（如 WASD/方向键）、Remapper 逻辑产物 (T3RO) 与外部注入按键不污染日常打字统计；
                // 前置于 KeyboardRemapper / 热键 / QuickLook / TextExpander 消费拦截之前，确保添加了映射的物理源键
                // 也能如实计入按键统计与热力图，同时 T3RO 映射产物受 allowConservativeInputLayer 阻拦绝不双计 (#578)。
                // 默认经无锁 KeyPressRepeatFilter 过滤 OS HID 长按自动连发，仅计物理按压次数 (#533)。
                if (allowConservativeInputLayer && !captureOverlayActive &&
                    (wParam == WM_KEYDOWN || wParam == WM_SYSKEYDOWN)) {
                    auto& stats = StatsManager::instance();
                    if (stats.isCollectionEnabled() &&
                        self.m_statsRepeatFilter.onKeyDown(statsVk, stats.isCountKeyRepeat())) {
                        stats.recordKey(statsVk);
                    }
                }

                // Slot 3: 底层原始按键拦截器（RemoteMaster / PasteQueue / KeyboardRemapper）：
                // - Remapper 映射产物 (T3RO) 严禁再次进入，彻底杜绝 A->B->A / A->B->C 无限重映射死循环；
                // - 保守层过滤普通外部注入防止误改键，但显式放行非自身标签的外部 F13~F24 扩展功能键，
                //   以便罗技 Logi Options+ / G HUB 等多键鼠标驱动映射的 F13~F24 100% 原生可用。
                const bool isExternalExtendedFunctionKey =
                    !isRemapperOutput && isExternalInjected && (data->vkCode >= VK_F13 && data->vkCode <= VK_F24);
                if (!isRemapperOutput && (allowConservativeInputLayer || isExternalExtendedFunctionKey)) {
                    if (arb.dispatchKeyboardSlot(
                            KeyboardSlotId::LowLevelKey, ctx, *data, wParam, ModKey::None)) {
                        return 1; // 消费并拦截按键
                    }
                }

                if (!localHotkeysSuspended) {
                    // --- Slot 4: 最高优先级功能内上下文快捷键仲裁层（严格早于 HookHotkeys 与 OS RegisterHotKey） ---
                    // 使用无锁 256 槽 FixedVkTtlTable 跟踪已消费键码与 1500ms TTL 防长按连击重入。
                    const DWORD ctxVk = data->vkCode;
                    const bool ctxKeyDown = (wParam == WM_KEYDOWN || wParam == WM_SYSKEYDOWN);
                    const bool ctxKeyUp = (wParam == WM_KEYUP || wParam == WM_SYSKEYUP);
                    if (ctxKeyUp) {
                        if (self.m_consumedContextTable.consumeIfAlive(
                                ctxVk, entryTickMs, kConsumedContextVkTtlMs)) {
                            return 1;
                        }
                    } else if (ctxKeyDown) {
                        if (self.m_consumedContextTable.isAlive(
                                ctxVk, entryTickMs, kConsumedContextVkTtlMs)) {
                            return 1;
                        }
                        if (!quickSwitchActive && arb.hasKeyboardSlot(KeyboardSlotId::ContextPriority)) {
                            const uint8_t ctxLogicalMask = getLiveLogicalMask();
                            const ModKey ctxMods = getLogicalMods();
                            if (arb.dispatchKeyboardSlot(
                                    KeyboardSlotId::ContextPriority, ctx, *data, wParam, ctxMods)) {
                                self.m_consumedContextTable.insert(ctxVk, entryTickMs);
                                if ((ctxLogicalMask & kModMaskWin) != 0) {
                                    self.m_winStartMenuSuppressCount.fetch_add(1, std::memory_order_relaxed);
                                    if (!isUnitTestSynthetic) {
                                        suppressWinStartMenu();
                                    }
                                }
                                if ((ctxLogicalMask & kModMaskAlt) != 0 && !isUnitTestSynthetic) {
                                    suppressAltMenuActivation();
                                }
                                return 1;
                            }
                        }
                    }
                }

                // --- 零锁纳秒级通用修饰键双击状态机 & RCU 不可变快照底层钩子热键引擎 ---
                if (!remoteSuspended) {
                    const HookHotkeySnapshot* hotkeySnap =
                        self.m_hotkeySnapshotPtr.load(std::memory_order_acquire);
                    const uint8_t doubleTapMask = hotkeySnap
                        ? (fullscreenSuspended ? hotkeySnap->fullscreenAllowedDoubleTapMask : hotkeySnap->doubleTapMask)
                        : 0;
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
                            const uint8_t liveLogical = getLiveLogicalMask();
                            uint8_t liveMask = 0;
                            if ((liveLogical & kModMaskCtrl) != 0)  liveMask |= DoubleTapConstants::kCtrlMask;
                            if ((liveLogical & kModMaskAlt) != 0)   liveMask |= DoubleTapConstants::kAltMask;
                            if ((liveLogical & kModMaskShift) != 0) liveMask |= DoubleTapConstants::kShiftMask;
                            self.m_doubleTapDetector.syncPhysicalModifiers(liveMask, nowMs);
                        }
                        const DoubleTapModifier triggeredMod = self.m_doubleTapDetector.onKeyEvent(
                            data->vkCode, isDownEv, isUpEv, nowMs, doubleTapMask, isSyntheticAltGrLCtrl);
                        if (quickSwitchActive) {
                            // QuickSwitch 活跃期只同步 m_physDown，立即清空双击候选，绝不累积为下一轮误触发
                            self.m_doubleTapDetector.onMouseActivity();
                        } else if (triggeredMod != DoubleTapModifier::None && !captureOverlayActive) {
                            const ModKey matchedMod = modKeyFromDoubleTap(triggeredMod);
                            HotkeyCallback cbToFire;
                            std::string matchedName;
                            for (const auto& entry : hotkeySnap->entries) {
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

                    // --- 无锁 RCU 底层键盘钩子兜底按键状态机 ---
                    const bool checkHookHotkeysNow =
                        hotkeySnap && hotkeySnap->hasNonDouble &&
                        (!fullscreenSuspended || hotkeySnap->hasFullscreenAllowedNonDouble);
                    if (checkHookHotkeysNow) {
                        const DWORD vk = data->vkCode;
                        uint64_t pressedTickMs = 0;
                        bool alreadyPressed = self.m_pressedHookVkTable.peekTickIfPresent(vk, pressedTickMs);
                        const bool isCandidate = alreadyPressed || (!quickSwitchActive && hotkeySnap->hasVk(vk));

                        if (isCandidate) {
                            const bool isKeyDown = (wParam == WM_KEYDOWN || wParam == WM_SYSKEYDOWN);
                            const bool isKeyUp = (wParam == WM_KEYUP || wParam == WM_SYSKEYUP);

                            if (isKeyDown) {
                                if (alreadyPressed) {
                                    const bool asyncDown = (GetAsyncKeyState(static_cast<int>(vk)) & 0x8000) != 0;
                                    const bool isInjected = (data->flags & LLKHF_INJECTED) != 0;
                                    if (shouldAutoHealStalePressedHookVk(
                                            alreadyPressed, asyncDown, isInjected, entryTickMs, pressedTickMs)) {
                                        self.m_pressedHookVkTable.clearKey(vk);
                                        alreadyPressed = false;
                                        LOG_DEBUG("KeyboardHook: auto-healed stale pressed hook vk=0x{:X}", vk);
                                    } else {
                                        // 真实物理长按连击：持续消费按键，彻底防止连击穿透至前台应用，同时绝不重复触发回调
                                        return 1;
                                    }
                                }

                                const uint8_t logicalMask = getLiveLogicalMask();
                                const uint64_t nowTick = entryTickMs;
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

                                // Remapper 映射产物 (T3RO) 已由 Remapper 精确完成源修饰键剥离与目标修饰键合成，
                                // 仅采信实时逻辑修饰键态 logicalMask，杜绝将刚被剥离的 softMask 重新并回导致串键。
                                const uint8_t effectiveMask = isRemapperOutput
                                    ? static_cast<uint8_t>(logicalMask & (kModMaskCtrl | kModMaskAlt | kModMaskShift | kModMaskWin))
                                    : resolveEffectiveModifierMask(logicalMask, physBits, softMask, softWithinWindow);
                                const bool hasCtrl  = (effectiveMask & kModMaskCtrl) != 0;
                                const bool hasAlt   = (effectiveMask & kModMaskAlt) != 0;
                                const bool hasShift = (effectiveMask & kModMaskShift) != 0;
                                const bool hasWin   = (effectiveMask & kModMaskWin) != 0;

                                ModKey currentMods = ModKey::None;
                                if (hasCtrl)  currentMods = currentMods | ModKey::Ctrl;
                                if (hasAlt)   currentMods = currentMods | ModKey::Alt;
                                if (hasShift) currentMods = currentMods | ModKey::Shift;
                                if (hasWin)   currentMods = currentMods | ModKey::Win;

                                // 惰性构筑 8 位有效物理修饰键位图：仅在遇到带左右侧别约束的候选热键时计算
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

                                // 快照条目已按 highPriority -> 精确侧别约束 -> 任意侧别 预排序，首个命中即最佳匹配
                                HotkeyCallback cbToFire;
                                std::string matchedName;
                                for (const auto& entry : hotkeySnap->entries) {
                                    if (fullscreenSuspended && !entry.allowDuringFullscreen) {
                                        continue;
                                    }
                                    if (entry.def.isDoubleTap() || entry.def.virtualKey != vk) {
                                        continue;
                                    }
                                    const bool matched = entry.def.hasSideConstraint()
                                        ? entry.def.matchesPhysicalModBits(getEffectivePhysBits())
                                        : (entry.def.modifiers == currentMods);
                                    if (matched) {
                                        cbToFire = entry.callback;
                                        matchedName = entry.name;
                                        break;
                                    }
                                }

                                if (cbToFire) {
                                    self.m_pressedHookVkTable.insert(vk, nowTick);
                                    if (softMask != 0 && ((effectiveMask & ~logicalMask) != 0)) {
                                        // 连射期间自动续期软释放时间窗，支撑按住修饰键连续粘贴大批量队列
                                        self.m_softReleasedTickMs.store(nowTick, std::memory_order_release);
                                    }
                                    LOG_DEBUG("底层键盘钩子快捷键触发: name={}", matchedName);
                                    if (hasWin) {
                                        self.m_winStartMenuSuppressCount.fetch_add(1, std::memory_order_relaxed);
                                        if (!isUnitTestSynthetic) {
                                            suppressWinStartMenu();
                                        }
                                    }
                                    if (((hasAlt && (logicalMask & kModMaskAlt) != 0) ||
                                         (hasShift && !hasCtrl && !hasAlt && !hasWin && (logicalMask & kModMaskShift) != 0)) &&
                                        !isUnitTestSynthetic) {
                                        suppressAltMenuActivation();
                                    }
                                    // 若开启了按键回显 (Keycast)，先经 0 分配快滤判定再构造 KeycastKeyInfo
                                    if (self.m_pendingModifierVk.load(std::memory_order_relaxed) != 0) {
                                        self.m_comboTriggered.store(true, std::memory_order_relaxed);
                                    }
                                    {
                                        const bool allowKeycast =
                                            !isRemapperOutput &&
                                            (!captureOverlayActive || isRecording) &&
                                            (!fullscreenSuspended || isRecording ||
                                             !self.m_keycastAutoBypassFullscreen.load(std::memory_order_relaxed));
                                        auto* kcInfoCb = allowKeycast
                                            ? self.m_keycastKeyInfoCallbackPtr.load(std::memory_order_acquire)
                                            : nullptr;
                                        auto* kcRawCb = allowKeycast
                                            ? self.m_keycastCallbackPtr.load(std::memory_order_acquire)
                                            : nullptr;
                                        if ((kcInfoCb && *kcInfoCb) || (kcRawCb && *kcRawCb)) {
                                            const uint8_t mode = self.m_filterMode.load(std::memory_order_relaxed);
                                            const bool includeFn = isRecording ? true : self.m_includeFunctionKeys.load(std::memory_order_relaxed);
                                            if (KeyTranslator::shouldDisplayKeycastFast(
                                                    vk, hasCtrl, hasAlt, hasShift, hasWin, mode, includeFn)) {
                                                UINT scanCode = data->scanCode;
                                                if (data->flags & LLKHF_EXTENDED) {
                                                    scanCode |= 0xE000;
                                                }
                                                const std::string filterMode = (mode == 1)
                                                    ? "all_keys"
                                                    : (mode == 2 ? "shortcuts_only"
                                                                 : (mode == 3 ? "with_single_modifiers" : "smart_shortcuts"));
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
                                if (self.m_pressedHookVkTable.consumeIfPresent(vk)) {
                                    // 连带消费 KeyUp，避免前台程序收到孤立 KeyUp 导致按键卡滞
                                    return 1;
                                }
                            }
                        }
                    }
                }

                // Slot 5: 自定义按键拦截器（例如 QuickLook 空格预览）— 0 锁原子槽位
                if (arb.dispatchKeyboardSlot(
                        KeyboardSlotId::KeyInterceptor, ctx, *data, wParam, ModKey::None)) {
                    return 1;
                }

                // Slot 6 & Slot 7: 文件对话框 / 资源管理器直接打字唤起内嵌搜索拦截器（严格在 QuickLook 之后）
                if (!quickSwitchActive && !isRemapperOutput && ((data->flags & LLKHF_INJECTED) == 0)) {
                    if (arb.dispatchKeyboardSlot(
                            KeyboardSlotId::DirectType, ctx, *data, wParam, ModKey::None)) {
                        return 1;
                    }
                    if (arb.dispatchKeyboardSlot(
                            KeyboardSlotId::ExplorerDirectType, ctx, *data, wParam, ModKey::None)) {
                        return 1;
                    }
                }

                // Slot 8: 三连空格触发 & 隐藏划词浮标（纯观察，返回 false）
                if (arb.hasKeyboardSlot(KeyboardSlotId::TripleSpaceObserve)) {
                    (void)arb.dispatchKeyboardSlot(
                        KeyboardSlotId::TripleSpaceObserve, ctx, *data, wParam, getLogicalMods());
                }

                // Slot 9: 共享单钩子文本扩展观察者（无 kLocalHotkeysSuspendedMask，由 TextExpanderManager 内部判断全屏/远控状态；
                // 使用无锁 FixedVkTtlTable 消费 1500ms TTL 内配对 KeyUp）。
                if (!isRemapperOutput &&
                    ((data->flags & LLKHF_INJECTED) == 0) &&
                    ((ctx & arb.keyboardSlotBypassMask(KeyboardSlotId::TextExpanderObserve)) == 0ULL)) {
                    if (wParam == WM_KEYUP || wParam == WM_SYSKEYUP) {
                        if (self.m_consumedTextExpanderTable.consumeIfAlive(
                                data->vkCode, entryTickMs, kConsumedTextExpanderVkTtlMs)) {
                            return 1;
                        }
                    } else if (wParam == WM_KEYDOWN || wParam == WM_SYSKEYDOWN) {
                        if (arb.dispatchKeyboardSlot(
                                KeyboardSlotId::TextExpanderObserve, ctx, *data, wParam, ModKey::None)) {
                            self.m_consumedTextExpanderTable.insert(data->vkCode, entryTickMs);
                            return 1;
                        }
                    }
                }

                // --- 广义组合键回显与修饰键状态机（普通打字 0 堆分配快滤） ---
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
                    const uint8_t mode = self.m_filterMode.load(std::memory_order_relaxed);
                    const bool includeFunctionKeys = isRecording ? true : self.m_includeFunctionKeys.load(std::memory_order_relaxed);

                    const DWORD vk = data->vkCode;
                    const bool isMod = KeyTranslator::isModifierKey(vk);

                    if (wParam == WM_KEYDOWN || wParam == WM_SYSKEYDOWN) {
                        if (isMod) {
                            self.m_pendingModifierVk.store(vk, std::memory_order_relaxed);
                            self.m_comboTriggered.store(false, std::memory_order_relaxed);
                        } else {
                            if (self.m_pendingModifierVk.load(std::memory_order_relaxed) != 0) {
                                self.m_comboTriggered.store(true, std::memory_order_relaxed);
                            }

                            const uint8_t kcLogical = getLiveLogicalMask();
                            const bool hasCtrl  = (kcLogical & kModMaskCtrl) != 0;
                            const bool hasAlt   = (kcLogical & kModMaskAlt) != 0;
                            const bool hasShift = (kcLogical & kModMaskShift) != 0;
                            const bool hasWin   = (kcLogical & kModMaskWin) != 0;

                            if (!hasCtrl) {
                                self.m_syntheticAltGrCtrlDown.store(false, std::memory_order_relaxed);
                                self.m_realLCtrlDown.store(false, std::memory_order_relaxed);
                                self.m_realRCtrlDown.store(false, std::memory_order_relaxed);
                            }

                            // 0 堆分配快滤：普通打字直接返回 false，绝不构造 std::string filterMode 或 KeycastKeyInfo
                            if (KeyTranslator::shouldDisplayKeycastFast(
                                    vk, hasCtrl, hasAlt, hasShift, hasWin, mode, includeFunctionKeys)) {
                                UINT scanCode = data->scanCode;
                                if (data->flags & LLKHF_EXTENDED) {
                                    scanCode |= 0xE000;
                                }
                                const std::string filterMode = (mode == 1)
                                    ? "all_keys"
                                    : (mode == 2 ? "shortcuts_only"
                                                 : (mode == 3 ? "with_single_modifiers" : "smart_shortcuts"));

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
                    } else if (wParam == WM_KEYUP || wParam == WM_SYSKEYUP) {
                        if (isMod) {
                            const bool shouldEmitSingleMod =
                                (self.m_pendingModifierVk.load(std::memory_order_relaxed) == vk) &&
                                !self.m_comboTriggered.load(std::memory_order_relaxed) &&
                                (mode == 1u || mode == 3u);
                            self.m_pendingModifierVk.store(0, std::memory_order_relaxed);
                            self.m_comboTriggered.store(false, std::memory_order_relaxed);

                            if (shouldEmitSingleMod) {
                                const char* modLiteral = "Ctrl";
                                if (vk == VK_LMENU || vk == VK_RMENU || vk == VK_MENU) modLiteral = "Alt";
                                else if (vk == VK_LSHIFT || vk == VK_RSHIFT || vk == VK_SHIFT) modLiteral = "Shift";
                                else if (vk == VK_LWIN || vk == VK_RWIN) modLiteral = "Win";

                                std::string modName(modLiteral);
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

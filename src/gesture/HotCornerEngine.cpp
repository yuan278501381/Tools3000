#include "gesture/HotCornerEngine.h"

#include "core/hotkey/InputArbitrator.h"
#include "core/hotkey/MouseHook.h"
#include "core/ipc/MessageBridge.h"
#include "core/logger/Logger.h"
#include "core/stats/StatsManager.h"
#include "core/utils/UiThreadJoin.h"
#include "core/utils/WinUtils.h"
#include "gesture/BuiltinCommands.h"
#include "gesture/GestureAction.h"
#include "gesture/GestureInputPolicy.h"
#include "gesture/HotZoneIndicatorOverlay.h"
#include "gesture/MouseHook.h"

#include <algorithm>
#include <cctype>
#include <cmath>
#include <string_view>

namespace tools3000::gesture {

namespace {

constexpr uint8_t kSwallowLeftUpBit   = 1u << 0;
constexpr uint8_t kSwallowRightUpBit  = 1u << 1;
constexpr uint8_t kSwallowMiddleUpBit = 1u << 2;
constexpr int64_t kWheelDebounceMs = 30;
constexpr int kWorkerPollIntervalMs = 35;
constexpr int64_t kMonitorRefreshIntervalMs = 1500;

bool isVisibleWindowByClass(const wchar_t* className) noexcept {
    const HWND hwnd = FindWindowW(className, nullptr);
    return hwnd != nullptr && IsWindowVisible(hwnd) != FALSE;
}

bool isInteractiveAnnotatorCanvasVisible() noexcept {
    HWND hwnd = nullptr;
    while ((hwnd = FindWindowExW(nullptr, hwnd, L"Tools3000_ScreenAnnotatorCanvas", nullptr)) != nullptr) {
        if (IsWindowVisible(hwnd) && (GetWindowLongPtrW(hwnd, GWL_EXSTYLE) & WS_EX_TRANSPARENT) == 0) {
            return true;
        }
    }
    return false;
}

int64_t steadyNowMs() noexcept {
    return std::chrono::duration_cast<std::chrono::milliseconds>(
        std::chrono::steady_clock::now().time_since_epoch()).count();
}

std::string queryFriendlyMonitorName(const wchar_t* deviceName) {
    if (!deviceName || !deviceName[0]) {
        return {};
    }
    DISPLAY_DEVICEW dd{};
    dd.cb = sizeof(dd);
    if (EnumDisplayDevicesW(deviceName, 0, &dd, 0) && dd.DeviceString[0] != L'\0') {
        return tools3000::core::WinUtils::wstringToUtf8(dd.DeviceString);
    }
    DISPLAY_DEVICEW adapter{};
    adapter.cb = sizeof(adapter);
    for (DWORD i = 0; EnumDisplayDevicesW(nullptr, i, &adapter, 0); ++i) {
        if (_wcsicmp(adapter.DeviceName, deviceName) == 0 && adapter.DeviceString[0] != L'\0') {
            return tools3000::core::WinUtils::wstringToUtf8(adapter.DeviceString);
        }
    }
    return {};
}

std::string trimAsciiCopy(std::string_view sv) {
    size_t start = 0;
    size_t end = sv.size();
    while (start < end && std::isspace(static_cast<unsigned char>(sv[start]))) {
        ++start;
    }
    while (end > start && std::isspace(static_cast<unsigned char>(sv[end - 1]))) {
        --end;
    }
    return std::string(sv.substr(start, end - start));
}

bool startsWithPrefix(std::string_view text, std::string_view prefix) noexcept {
    return text.size() >= prefix.size() && text.compare(0, prefix.size(), prefix) == 0;
}

}  // namespace

HotCornerEngine& HotCornerEngine::instance() {
    static HotCornerEngine inst;
    return inst;
}

HotCornerEngine::~HotCornerEngine() {
    stop();
}

void HotCornerEngine::installHookInterceptorIfNeeded() {
    if (m_hookAttached.exchange(true, std::memory_order_acq_rel)) {
        return;
    }
    tools3000::core::InputArbitrator::instance().setMouseSlot(
        tools3000::core::MouseSlotId::HotZone,
        [this](int nCode, WPARAM wParam, const MSLLHOOKSTRUCT& data) -> bool {
            return handleRawMouseEvent(nCode, wParam, data);
        });
}

void HotCornerEngine::uninstallHookInterceptor() {
    if (!m_hookAttached.exchange(false, std::memory_order_acq_rel)) {
        return;
    }
    tools3000::core::InputArbitrator::instance().clearMouseSlot(
        tools3000::core::MouseSlotId::HotZone);
    m_swallowUpMask.store(0, std::memory_order_release);
}

void HotCornerEngine::start() {
    if (m_running.exchange(true)) {
        return;
    }
    {
        std::unique_lock lock(m_stateMutex);
        if (!m_hasMonitorsOverrideForTest) {
            m_cachedMonitors = enumerateMonitors();
        }
    }
    installHookInterceptorIfNeeded();
    m_thread = std::jthread([this](std::stop_token st) { workerThread(st); });
    LOG_INFO("HotCornerEngine: 屏幕触发角引擎已启动");
}

void HotCornerEngine::stop() {
    uninstallHookInterceptor();
    if (m_running.exchange(false)) {
        m_thread.request_stop();
        m_cv.notify_all();
        if (m_thread.joinable()) {
            tools3000::core::joinWorkerWhilePumpingSentMessages(m_thread, 3000);
        }
        {
            std::unique_lock lock(m_stateMutex);
            m_activeMonitorId.clear();
            m_activeZone = HotZone::None;
        }
        {
            std::lock_guard lock(m_dispatchMutex);
            m_dispatchQueue.clear();
        }
        HotZoneIndicatorOverlay::instance().shutdown();
        LOG_INFO("HotCornerEngine: 屏幕触发角引擎已停止");
    } else {
        HotZoneIndicatorOverlay::instance().shutdown();
    }
}

void HotCornerEngine::setCornerAction(HotCorner corner, const std::string& actionCmd, const std::string& commandParam) {
    const HotZone z = hotCornerToZone(corner);
    if (z == HotZone::None) return;
    setZoneTriggerConfig(z, HotZoneTrigger::Hover, HotCornerConfig{actionCmd, commandParam});
}

std::string HotCornerEngine::getCornerAction(HotCorner corner) const {
    const HotZone z = hotCornerToZone(corner);
    if (z == HotZone::None) return "";
    return getZoneTriggerConfig(z, HotZoneTrigger::Hover).action;
}

std::string HotCornerEngine::getCornerCommandParam(HotCorner corner) const {
    const HotZone z = hotCornerToZone(corner);
    if (z == HotZone::None) return "";
    return getZoneTriggerConfig(z, HotZoneTrigger::Hover).commandParam;
}

void HotCornerEngine::setCornerConfig(HotCorner corner, const HotCornerConfig& config) {
    const HotZone z = hotCornerToZone(corner);
    if (z == HotZone::None) return;
    setZoneTriggerConfig(z, HotZoneTrigger::Hover, config);
}

HotCornerConfig HotCornerEngine::getCornerConfig(HotCorner corner) const {
    const HotZone z = hotCornerToZone(corner);
    if (z == HotZone::None) return {};
    return getZoneTriggerConfig(z, HotZoneTrigger::Hover);
}

void HotCornerEngine::setZoneTriggerConfig(HotZone zone, HotZoneTrigger trigger, const HotCornerConfig& config) {
    if (zone == HotZone::None) return;
    std::unique_lock lock(m_stateMutex);
    m_sharedProfile.set(zone, trigger, config);
}

HotCornerConfig HotCornerEngine::getZoneTriggerConfig(HotZone zone, HotZoneTrigger trigger) const {
    if (zone == HotZone::None) return {};
    std::shared_lock lock(m_stateMutex);
    return m_sharedProfile.get(zone, trigger);
}

void HotCornerEngine::setSharedProfile(const HotZoneProfile& profile) {
    std::unique_lock lock(m_stateMutex);
    m_sharedProfile = profile;
}

HotZoneProfile HotCornerEngine::getSharedProfile() const {
    std::shared_lock lock(m_stateMutex);
    return m_sharedProfile;
}

void HotCornerEngine::setMonitorOverrides(const std::unordered_map<std::string, MonitorHotZoneOverride>& overrides) {
    std::unique_lock lock(m_stateMutex);
    m_monitorOverrides = overrides;
}

void HotCornerEngine::setMonitorOverride(const std::string& monitorId, const MonitorHotZoneOverride& ov) {
    if (monitorId.empty()) return;
    std::unique_lock lock(m_stateMutex);
    const std::string normId = normalizeMonitorDeviceKey(monitorId);
    if (ov.mode == MonitorScopeMode::Inherit && !ov.profile.hasAnyAction()) {
        m_monitorOverrides.erase(normId);
    } else {
        m_monitorOverrides[normId] = ov;
    }
}

void HotCornerEngine::removeMonitorOverride(const std::string& monitorId) {
    if (monitorId.empty()) return;
    std::unique_lock lock(m_stateMutex);
    m_monitorOverrides.erase(normalizeMonitorDeviceKey(monitorId));
}

std::unordered_map<std::string, MonitorHotZoneOverride> HotCornerEngine::getMonitorOverrides() const {
    std::shared_lock lock(m_stateMutex);
    return m_monitorOverrides;
}

void HotCornerEngine::setEnabled(bool enabled) {
    const bool prev = m_enabled.exchange(enabled, std::memory_order_acq_rel);
    if (!enabled) {
        m_swallowUpMask.store(0, std::memory_order_release);
        HotZoneIndicatorOverlay::instance().hide();
    }
    if (prev != enabled) {
        m_cv.notify_all();
    }
}

void HotCornerEngine::setShowZoneIndicator(bool show) {
    m_showZoneIndicator.store(show, std::memory_order_release);
    if (!show) {
        HotZoneIndicatorOverlay::instance().hide();
    }
}

std::vector<MonitorRectInfo> HotCornerEngine::enumerateMonitors() {
    std::vector<MonitorRectInfo> out;
    auto enumProc = [](HMONITOR hMon, HDC, LPRECT, LPARAM lParam) -> BOOL {
        auto* list = reinterpret_cast<std::vector<MonitorRectInfo>*>(lParam);
        MONITORINFOEXW mi{};
        mi.cbSize = sizeof(mi);
        if (!GetMonitorInfoW(hMon, &mi)) {
            return TRUE;
        }
        MonitorRectInfo info;
        info.hMonitor = hMon;
        info.rcMonitor = mi.rcMonitor;
        info.isPrimary = (mi.dwFlags & MONITORINFOF_PRIMARY) != 0;
        info.deviceName = tools3000::core::WinUtils::wstringToUtf8(mi.szDevice);
        info.id = normalizeMonitorDeviceKey(info.deviceName);
        info.displayName = queryFriendlyMonitorName(mi.szDevice);
        info.dpiScale = tools3000::core::WinUtils::getUiScaleForMonitor(hMon);
        if (info.dpiScale < 0.5 || info.dpiScale > 6.0) {
            info.dpiScale = 1.0;
        }
        list->push_back(std::move(info));
        return TRUE;
    };
    EnumDisplayMonitors(nullptr, nullptr, enumProc, reinterpret_cast<LPARAM>(&out));

    // 稳定排序：主屏优先排第 1，其余屏按物理空间左 -> 右、上 -> 下排列
    std::sort(out.begin(), out.end(), [](const MonitorRectInfo& a, const MonitorRectInfo& b) {
        if (a.isPrimary != b.isPrimary) return a.isPrimary > b.isPrimary;
        if (a.rcMonitor.left != b.rcMonitor.left) return a.rcMonitor.left < b.rcMonitor.left;
        if (a.rcMonitor.top != b.rcMonitor.top) return a.rcMonitor.top < b.rcMonitor.top;
        return a.id < b.id;
    });

    for (size_t i = 0; i < out.size(); ++i) {
        out[i].index = static_cast<int>(i + 1);
    }
    return out;
}

bool HotCornerEngine::isOverlayOrGestureBlockingInteractive() noexcept {
    const bool gestureTracking =
        MouseHook::instance().isTracking() || MouseHook::instance().isTriggerButtonDown();
    const bool overlayActive =
        isVisibleWindowByClass(L"Tools3000_CaptureOverlay") ||
        isVisibleWindowByClass(L"Tools3000_ScrollCaptureOverlay") ||
        isInteractiveAnnotatorCanvasVisible();
    return gestureTracking || overlayActive;
}

bool HotCornerEngine::isInteractionBlockingHotCorner() noexcept {
    const bool leftDown = (GetAsyncKeyState(VK_LBUTTON) & 0x8000) != 0;
    const bool rightDown = (GetAsyncKeyState(VK_RBUTTON) & 0x8000) != 0;
    const bool gestureTracking =
        MouseHook::instance().isTracking() || MouseHook::instance().isTriggerButtonDown();
    const bool overlayActive =
        isVisibleWindowByClass(L"Tools3000_CaptureOverlay") ||
        isVisibleWindowByClass(L"Tools3000_ScrollCaptureOverlay") ||
        isInteractiveAnnotatorCanvasVisible();
    return shouldSuppressTrigger(leftDown, rightDown, gestureTracking, overlayActive);
}

HotCorner HotCornerEngine::detectCorner(POINT pt) {
    const int vLeft = GetSystemMetrics(SM_XVIRTUALSCREEN);
    const int vTop = GetSystemMetrics(SM_YVIRTUALSCREEN);
    const int vWidth = GetSystemMetrics(SM_CXVIRTUALSCREEN);
    const int vHeight = GetSystemMetrics(SM_CYVIRTUALSCREEN);
    const int vRight = vLeft + vWidth - 1;
    const int vBottom = vTop + vHeight - 1;
    constexpr int kTolerance = 1;

    if (pt.x <= vLeft + kTolerance && pt.y <= vTop + kTolerance) return HotCorner::TopLeft;
    if (pt.x >= vRight - kTolerance && pt.y <= vTop + kTolerance) return HotCorner::TopRight;
    if (pt.x <= vLeft + kTolerance && pt.y >= vBottom - kTolerance) return HotCorner::BottomLeft;
    if (pt.x >= vRight - kTolerance && pt.y >= vBottom - kTolerance) return HotCorner::BottomRight;

    HMONITOR hMon = MonitorFromPoint(pt, MONITOR_DEFAULTTONULL);
    if (hMon) {
        MONITORINFO mi{};
        mi.cbSize = sizeof(mi);
        if (GetMonitorInfoW(hMon, &mi)) {
            const int mLeft = mi.rcMonitor.left;
            const int mTop = mi.rcMonitor.top;
            const int mRight = mi.rcMonitor.right - 1;
            const int mBottom = mi.rcMonitor.bottom - 1;
            if (pt.x <= mLeft + kTolerance && pt.y <= mTop + kTolerance) return HotCorner::TopLeft;
            if (pt.x >= mRight - kTolerance && pt.y <= mTop + kTolerance) return HotCorner::TopRight;
            if (pt.x <= mLeft + kTolerance && pt.y >= mBottom - kTolerance) return HotCorner::BottomLeft;
            if (pt.x >= mRight - kTolerance && pt.y >= mBottom - kTolerance) return HotCorner::BottomRight;
        }
    }
    return HotCorner::None;
}

bool HotCornerEngine::isPassThroughCorner(POINT pt, HotCorner corner) noexcept {
    if (corner == HotCorner::None) {
        return false;
    }
    const HMONITOR hMon = MonitorFromPoint(pt, MONITOR_DEFAULTTONULL);
    if (!hMon) {
        return false;
    }
    MONITORINFO mi{};
    mi.cbSize = sizeof(mi);
    if (!GetMonitorInfoW(hMon, &mi)) {
        return false;
    }

    POINT probes[3]{};
    switch (corner) {
        case HotCorner::TopLeft:
            probes[0] = {mi.rcMonitor.left - 4, mi.rcMonitor.top + 1};
            probes[1] = {mi.rcMonitor.left + 1, mi.rcMonitor.top - 4};
            probes[2] = {mi.rcMonitor.left - 4, mi.rcMonitor.top - 4};
            break;
        case HotCorner::TopRight:
            probes[0] = {mi.rcMonitor.right + 3, mi.rcMonitor.top + 1};
            probes[1] = {mi.rcMonitor.right - 2, mi.rcMonitor.top - 4};
            probes[2] = {mi.rcMonitor.right + 3, mi.rcMonitor.top - 4};
            break;
        case HotCorner::BottomLeft:
            probes[0] = {mi.rcMonitor.left - 4, mi.rcMonitor.bottom - 2};
            probes[1] = {mi.rcMonitor.left + 1, mi.rcMonitor.bottom + 3};
            probes[2] = {mi.rcMonitor.left - 4, mi.rcMonitor.bottom + 3};
            break;
        case HotCorner::BottomRight:
            probes[0] = {mi.rcMonitor.right + 3, mi.rcMonitor.bottom - 2};
            probes[1] = {mi.rcMonitor.right - 2, mi.rcMonitor.bottom + 3};
            probes[2] = {mi.rcMonitor.right + 3, mi.rcMonitor.bottom + 3};
            break;
        default:
            return false;
    }

    for (const POINT& probe : probes) {
        const HMONITOR neighbor = MonitorFromPoint(probe, MONITOR_DEFAULTTONULL);
        if (neighbor != nullptr && neighbor != hMon) {
            return true;
        }
    }
    return false;
}

bool HotCornerEngine::isFullscreenBypassActive(HWND fg) const noexcept {
    if (!m_autoBypassFullscreen.load(std::memory_order_acquire)) {
        return false;
    }
    if (!fg) {
        return false;
    }
    return tools3000::core::WinUtils::shouldBypassOverlaysForWindow(fg);
}

bool HotCornerEngine::handleRawMouseEvent(int /*nCode*/, WPARAM wParam, const MSLLHOOKSTRUCT& data) {
    // 1. 配对 UP 吞噬守卫：只要先前拦截了对应的 DOWN，无论此刻是否移出热区，必吞配对 UP 防泄漏
    auto trySwallowPairedUp = [this](uint8_t bit) noexcept -> bool {
        uint8_t cur = m_swallowUpMask.load(std::memory_order_acquire);
        while ((cur & bit) != 0) {
            if (m_swallowUpMask.compare_exchange_weak(
                    cur, static_cast<uint8_t>(cur & ~bit),
                    std::memory_order_acq_rel, std::memory_order_acquire)) {
                return true;
            }
        }
        return false;
    };

    if (wParam == WM_LBUTTONUP) return trySwallowPairedUp(kSwallowLeftUpBit);
    if (wParam == WM_RBUTTONUP) return trySwallowPairedUp(kSwallowRightUpBit);
    if (wParam == WM_MBUTTONUP) return trySwallowPairedUp(kSwallowMiddleUpBit);

    if (!m_enabled.load(std::memory_order_acquire)) {
        return false;
    }

    HotZoneTrigger trigger = HotZoneTrigger::Hover;
    uint8_t swallowBit = 0;
    if (wParam == WM_LBUTTONDOWN) {
        trigger = HotZoneTrigger::LeftClick;
        swallowBit = kSwallowLeftUpBit;
    } else if (wParam == WM_RBUTTONDOWN) {
        trigger = HotZoneTrigger::RightClick;
        swallowBit = kSwallowRightUpBit;
    } else if (wParam == WM_MBUTTONDOWN) {
        trigger = HotZoneTrigger::MiddleClick;
        swallowBit = kSwallowMiddleUpBit;
    } else if (wParam == WM_MOUSEWHEEL) {
        const short delta = static_cast<short>(HIWORD(data.mouseData));
        if (delta > 0) {
            trigger = HotZoneTrigger::WheelUp;
        } else if (delta < 0) {
            trigger = HotZoneTrigger::WheelDown;
        } else {
            return false;
        }
    } else {
        return false;
    }

    // 手势追踪或截图/画布浮层激活时不截胡
    if (isOverlayOrGestureBlockingInteractive()) {
        return false;
    }
    // 拖拽期间滚轮不误触发热区滚轮
    if (wParam == WM_MOUSEWHEEL && ((GetAsyncKeyState(VK_LBUTTON) & 0x8000) != 0)) {
        return false;
    }

    // 极速共享读锁解析当前光标所在显示器、热区与对应模态绑定
    DispatchRecord pending{};
    bool matched = false;
    {
        std::shared_lock lock(m_stateMutex);
        const MonitorRectInfo* mon = findMonitorForPoint(m_cachedMonitors, data.pt);
        if (mon) {
            const HotZone activeHint = (m_activeMonitorId == mon->id) ? m_activeZone : HotZone::None;
            const HotZone zone = detectHotZoneInMonitor(data.pt, *mon, activeHint);
            if (zone != HotZone::None) {
                const bool ignoreShared = m_ignoreSharedEdges.load(std::memory_order_acquire);
                if (!(ignoreShared && isSharedMonitorBoundary(data.pt, zone, *mon, m_cachedMonitors))) {
                    const HotCornerConfig cfg = resolveEffectiveSlot(
                        m_sharedProfile, m_monitorOverrides, mon->id, zone, trigger);
                    if (!cfg.empty()) {
                        pending.monitorId = mon->id;
                        pending.zone = zone;
                        pending.trigger = trigger;
                        pending.config = cfg;
                        matched = true;
                    }
                }
            }
        }
    }

    if (!matched) {
        return false;
    }

    // 捕获触发瞬间的真实前台窗口（因本事件被钩子直接返回 1 拦截，背后全屏窗口绝不会被 Windows 激活）
    const HWND fg = m_hasFgOverrideForTest.load(std::memory_order_acquire)
        ? reinterpret_cast<HWND>(m_fgOverrideForTest.load(std::memory_order_acquire))
        : GetForegroundWindow();
    if (isFullscreenBypassActive(fg)) {
        return false;
    }

    // 滚轮高频脉冲轻量节流（仍拦截返回 true，避免余波穿透到底层窗口误滚动）
    if (trigger == HotZoneTrigger::WheelUp || trigger == HotZoneTrigger::WheelDown) {
        const int64_t nowMs = steadyNowMs();
        const int64_t prevMs = m_lastWheelTriggerMs.load(std::memory_order_acquire);
        if (nowMs - prevMs < kWheelDebounceMs) {
            return true;
        }
        m_lastWheelTriggerMs.store(nowMs, std::memory_order_release);
    }

    if (swallowBit != 0) {
        m_swallowUpMask.fetch_or(swallowBit, std::memory_order_acq_rel);
    }

    pending.foregroundWindow = fg;
    {
        std::lock_guard lock(m_dispatchMutex);
        if (m_dispatchQueue.size() < 32) {
            m_dispatchQueue.push_back(std::move(pending));
        }
    }
    if (m_showZoneIndicator.load(std::memory_order_acquire)) {
        HotZoneIndicatorOverlay::instance().pulseTrigger();
    }
    m_cv.notify_all();
    return true;
}

bool HotCornerEngine::injectRawMouseEventForTesting(
    WPARAM wParam, const MSLLHOOKSTRUCT& data, bool dispatchSynchronously) {
    const bool intercepted = handleRawMouseEvent(HC_ACTION, wParam, data);
    if (dispatchSynchronously) {
        drainPendingDispatches();
    }
    return intercepted;
}

void HotCornerEngine::setMonitorsOverrideForTesting(std::vector<MonitorRectInfo> monitors) {
    std::unique_lock lock(m_stateMutex);
    if (monitors.empty()) {
        m_hasMonitorsOverrideForTest = false;
        m_cachedMonitors = enumerateMonitors();
    } else {
        m_hasMonitorsOverrideForTest = true;
        m_cachedMonitors = std::move(monitors);
    }
}

void HotCornerEngine::setActionExecutorForTesting(ActionExecutorFn executor) {
    std::lock_guard lock(m_dispatchMutex);
    m_actionExecutorForTest = std::move(executor);
}

void HotCornerEngine::setForegroundWindowOverrideForTesting(HWND hwnd, bool overrideActive) {
    m_fgOverrideForTest.store(reinterpret_cast<uintptr_t>(hwnd), std::memory_order_release);
    m_hasFgOverrideForTest.store(overrideActive, std::memory_order_release);
}

void HotCornerEngine::setActiveZoneForTesting(const std::string& monitorId, HotZone zone) {
    std::unique_lock lock(m_stateMutex);
    m_activeMonitorId = monitorId;
    m_activeZone = zone;
}

void HotCornerEngine::drainPendingDispatches() {
    std::deque<DispatchRecord> batch;
    {
        std::lock_guard lock(m_dispatchMutex);
        batch.swap(m_dispatchQueue);
    }
    for (const auto& rec : batch) {
        executeDispatch(rec);
    }
}

void HotCornerEngine::executeDispatch(const DispatchRecord& record) {
    ActionExecutorFn customExec;
    {
        std::lock_guard lock(m_dispatchMutex);
        customExec = m_actionExecutorForTest;
    }

    LOG_INFO("HotCornerEngine: zone={} trigger={} monitor={} action='{}'",
             hotZoneToKey(record.zone),
             hotZoneTriggerToKey(record.trigger),
             record.monitorId,
             record.config.action);

    if (customExec) {
        (void)customExec(record);
        return;
    }
    if (executeActionString(
            record.config.action,
            record.foregroundWindow,
            true,
            record.config.commandParam)) {
        tools3000::core::StatsManager::instance().recordFeatureUsage("use_hc");
    }
}

void HotCornerEngine::workerThread(std::stop_token stop) {
    std::string currentMonId;
    HotZone currentZone = HotZone::None;
    POINT lastPt{0, 0};
    POINT anchorPt{0, 0};
    bool hasLastPt = false;
    auto zoneEnterTime = std::chrono::steady_clock::now();
    bool hoverTriggered = false;
    int64_t lastMonitorRefreshMs = steadyNowMs();

    auto lastHoverTriggerTime = std::chrono::steady_clock::now() - std::chrono::hours(1);
    const auto hoverCooldown = std::chrono::milliseconds(1000);

    while (!stop.stop_requested() && m_running.load(std::memory_order_acquire)) {
        drainPendingDispatches();

        if (!m_enabled.load(std::memory_order_acquire)) {
            currentMonId.clear();
            currentZone = HotZone::None;
            hasLastPt = false;
            hoverTriggered = false;
            {
                std::unique_lock lock(m_stateMutex);
                m_activeMonitorId.clear();
                m_activeZone = HotZone::None;
            }
            HotZoneIndicatorOverlay::instance().hide();

            std::unique_lock<std::mutex> waitLock(m_waitMutex);
            m_cv.wait(waitLock, [&]() {
                return stop.stop_requested() || !m_running.load(std::memory_order_acquire) ||
                       m_enabled.load(std::memory_order_acquire);
            });
            continue;
        }

        {
            std::unique_lock<std::mutex> waitLock(m_waitMutex);
            m_cv.wait_for(waitLock, std::chrono::milliseconds(kWorkerPollIntervalMs), [&]() {
                if (stop.stop_requested() || !m_running.load(std::memory_order_acquire) ||
                    !m_enabled.load(std::memory_order_acquire)) {
                    return true;
                }
                std::lock_guard dlock(m_dispatchMutex);
                return !m_dispatchQueue.empty();
            });
        }
        if (stop.stop_requested() || !m_running.load(std::memory_order_acquire)) {
            break;
        }

        // 先消费来自钩子侧的点击/滚轮零延迟事件
        drainPendingDispatches();

        if (!m_enabled.load(std::memory_order_acquire)) {
            continue;
        }

        // 惰性刷新多显示器拓扑（自动适配显示器热插拔与 DPI 变更）
        const int64_t nowMs = steadyNowMs();
        if (nowMs - lastMonitorRefreshMs >= kMonitorRefreshIntervalMs) {
            lastMonitorRefreshMs = nowMs;
            std::unique_lock lock(m_stateMutex);
            if (!m_hasMonitorsOverrideForTest) {
                m_cachedMonitors = enumerateMonitors();
            }
        }

        POINT pt{};
        if (!GetCursorPos(&pt)) {
            continue;
        }

        // 读取显示器快照与当前热区命中状态
        MonitorRectInfo hitMon{};
        HotZone detected = HotZone::None;
        bool hasAnyBinding = false;
        HotCornerConfig hoverCfg{};
        bool isSharedBoundary = false;

        {
            std::shared_lock lock(m_stateMutex);
            const MonitorRectInfo* mon = findMonitorForPoint(m_cachedMonitors, pt);
            if (mon) {
                hitMon = *mon;
                const HotZone prevHint = (currentMonId == mon->id) ? currentZone : HotZone::None;
                detected = detectHotZoneInMonitor(pt, *mon, prevHint);
                if (detected != HotZone::None) {
                    isSharedBoundary = isSharedMonitorBoundary(pt, detected, *mon, m_cachedMonitors);
                    if (m_ignoreSharedEdges.load(std::memory_order_acquire) && isSharedBoundary) {
                        detected = HotZone::None;
                    } else {
                        hasAnyBinding = hasEffectiveZoneAction(
                            m_sharedProfile, m_monitorOverrides, mon->id, detected);
                        hoverCfg = resolveEffectiveSlot(
                            m_sharedProfile, m_monitorOverrides, mon->id, detected, HotZoneTrigger::Hover);
                    }
                }
            }
        }

        const bool blockingOverlay = isOverlayOrGestureBlockingInteractive();
        const HWND fgNow = GetForegroundWindow();
        const bool fullscreenSilenced = isFullscreenBypassActive(fgNow);

        if (detected == HotZone::None || !hasAnyBinding || blockingOverlay || fullscreenSilenced) {
            if (currentZone != HotZone::None || !currentMonId.empty()) {
                currentMonId.clear();
                currentZone = HotZone::None;
                hasLastPt = false;
                hoverTriggered = false;
                {
                    std::unique_lock lock(m_stateMutex);
                    m_activeMonitorId.clear();
                    m_activeZone = HotZone::None;
                }
                HotZoneIndicatorOverlay::instance().hide();
            }
            continue;
        }

        // 更新滞回活跃状态与无焦点微光指示条 (#359)
        const bool zoneChanged = (detected != currentZone || hitMon.id != currentMonId);
        if (zoneChanged) {
            currentZone = detected;
            currentMonId = hitMon.id;
            zoneEnterTime = std::chrono::steady_clock::now();
            anchorPt = pt;
            lastPt = pt;
            hasLastPt = true;
            hoverTriggered = false;
            {
                std::unique_lock lock(m_stateMutex);
                m_activeMonitorId = currentMonId;
                m_activeZone = currentZone;
            }
            if (m_showZoneIndicator.load(std::memory_order_acquire)) {
                const RECT indRc = computeZoneIndicatorRect(hitMon, currentZone);
                HotZoneIndicatorOverlay::instance().showAt(currentZone, indRc, hitMon.dpiScale);
            } else {
                HotZoneIndicatorOverlay::instance().hide();
            }
        }

        // 悬停动作判定（仅当当前热区绑定了 Hover 模态，且未处于鼠标拖拽/按键按住态）
        if (hoverCfg.empty() || hoverTriggered) {
            lastPt = pt;
            hasLastPt = true;
            continue;
        }

        if (isInteractionBlockingHotCorner()) {
            zoneEnterTime = std::chrono::steady_clock::now();
            anchorPt = pt;
            lastPt = pt;
            hasLastPt = true;
            continue;
        }

        const auto now = std::chrono::steady_clock::now();
        if (isSharedBoundary) {
            if ((hasLastPt && (pt.x != lastPt.x || pt.y != lastPt.y)) ||
                std::abs(pt.x - anchorPt.x) > 1 ||
                std::abs(pt.y - anchorPt.y) > 1) {
                zoneEnterTime = now;
                anchorPt = pt;
                lastPt = pt;
                hasLastPt = true;
                continue;
            }
        }
        lastPt = pt;
        hasLastPt = true;

        const int baseDelayMs = std::clamp(m_triggerDelayMs.load(std::memory_order_acquire), 100, 5000);
        const int requiredDelayMs = isSharedBoundary ? (std::max)(baseDelayMs, 350) : baseDelayMs;
        const auto elapsedMs = std::chrono::duration_cast<std::chrono::milliseconds>(now - zoneEnterTime).count();

        if (elapsedMs >= requiredDelayMs && (now - lastHoverTriggerTime >= hoverCooldown)) {
            if (isInteractionBlockingHotCorner()) {
                zoneEnterTime = now;
                continue;
            }
            const HWND lockedFg = GetForegroundWindow();
            if (isFullscreenBypassActive(lockedFg)) {
                hoverTriggered = true;
                continue;
            }

            if (m_showZoneIndicator.load(std::memory_order_acquire)) {
                HotZoneIndicatorOverlay::instance().pulseTrigger();
            }
            DispatchRecord rec;
            rec.monitorId = currentMonId;
            rec.zone = currentZone;
            rec.trigger = HotZoneTrigger::Hover;
            rec.config = hoverCfg;
            rec.foregroundWindow = lockedFg;
            executeDispatch(rec);
            hoverTriggered = true;
            lastHoverTriggerTime = std::chrono::steady_clock::now();
        }
    }

    HotZoneIndicatorOverlay::instance().hide();
}

std::optional<GestureAction> HotCornerEngine::parseActionString(const std::string& rawCmd,
                                                                const std::string& commandParam) {
    if (rawCmd.empty()) {
        return std::nullopt;
    }

    // 1. 自定义快捷键："keys:<shortcut>"
    if (startsWithPrefix(rawCmd, kHotkeyActionPrefix)) {
        const std::string shortcut = trimAsciiCopy(std::string_view(rawCmd).substr(std::char_traits<char>::length(kHotkeyActionPrefix)));
        if (shortcut.empty()) {
            return std::nullopt;
        }
        const KeyStroke ks = KeyStroke::fromString(shortcut);
        if (ks.virtualKey == 0) {
            LOG_WARN("HotCornerEngine: invalid custom hotkey '{}'", shortcut);
            return std::nullopt;
        }
        GestureAction act;
        act.type = ActionType::SendKeys;
        act.keyStroke = ks;
        return act;
    }

    // 2. 启动外部程序："run:<program>"
    if (startsWithPrefix(rawCmd, kRunProgramActionPrefix)) {
        const std::string program = trimAsciiCopy(std::string_view(rawCmd).substr(std::char_traits<char>::length(kRunProgramActionPrefix)));
        if (program.empty()) {
            LOG_WARN("HotCornerEngine: empty run program path");
            return std::nullopt;
        }
        GestureAction act;
        act.type = ActionType::RunProgram;
        act.programPath = program;
        act.programArgs = trimAsciiCopy(commandParam);
        act.runMode = "always_new";
        return act;
    }

    // 3. 执行终端命令："shell:<command>"
    if (startsWithPrefix(rawCmd, kShellCommandActionPrefix)) {
        const std::string shellCmd = trimAsciiCopy(std::string_view(rawCmd).substr(std::char_traits<char>::length(kShellCommandActionPrefix)));
        if (shellCmd.empty()) {
            LOG_WARN("HotCornerEngine: empty shell command");
            return std::nullopt;
        }
        GestureAction act;
        act.type = ActionType::ShellCommand;
        act.shellCommand = shellCmd;
        const std::string trimmedParam = trimAsciiCopy(commandParam);
        if (trimmedParam == "cmd" || trimmedParam == "powershell" || trimmedParam == "pwsh") {
            act.shellType = trimmedParam;
        } else if (!trimmedParam.empty()) {
            act.shellWorkingDirMode = "custom";
            act.shellWorkingDir = trimmedParam;
        }
        return act;
    }

    // 4. 执行 Lua 脚本："lua:<script>"
    if (startsWithPrefix(rawCmd, kLuaScriptActionPrefix)) {
        const std::string script = trimAsciiCopy(std::string_view(rawCmd).substr(std::char_traits<char>::length(kLuaScriptActionPrefix)));
        if (script.empty()) {
            LOG_WARN("HotCornerEngine: empty lua script");
            return std::nullopt;
        }
        GestureAction act;
        act.type = ActionType::LuaScript;
        act.luaScript = script;
        return act;
    }

    // 5. 内置命令：支持 "builtin:<id>"、旧别名 capture/search/translate 以及 "<index>" / "<index>:<param>"
    std::string cmd = rawCmd;
    if (startsWithPrefix(cmd, kBuiltinActionPrefix)) {
        cmd = cmd.substr(std::char_traits<char>::length(kBuiltinActionPrefix));
    }
    std::string effectiveParam = commandParam;
    if (const size_t colonPos = cmd.find(':'); colonPos != std::string::npos) {
        const std::string inlineParam = cmd.substr(colonPos + 1);
        cmd = cmd.substr(0, colonPos);
        if (effectiveParam.empty()) {
            effectiveParam = inlineParam;
        }
    }
    if (cmd == "capture") {
        cmd = std::to_string(static_cast<int>(BuiltinCommand::TakeScreenshot));
    } else if (cmd == "search") {
        cmd = std::to_string(static_cast<int>(BuiltinCommand::ToggleSearch));
    } else if (cmd == "translate" || cmd == "quick_translate") {
        cmd = std::to_string(static_cast<int>(BuiltinCommand::QuickTranslate));
    }

    try {
        size_t consumed = 0;
        const int index = std::stoi(cmd, &consumed);
        if (consumed == cmd.size() && isValidBuiltinCommandIndex(index)) {
            GestureAction act;
            act.type = ActionType::BuiltinCommand;
            act.builtinCmd = static_cast<BuiltinCommand>(index);
            act.builtinParam = effectiveParam;
            return act;
        }
    } catch (const std::exception& e) {
        LOG_WARN("HotCornerEngine: 忽略无效动作 '{}': {}", cmd, e.what());
    }
    return std::nullopt;
}

bool HotCornerEngine::executeActionString(const std::string& rawCmd,
                                          void* foregroundWindow,
                                          bool executeSideEffect,
                                          const std::string& commandParam) {
    const auto parsed = parseActionString(rawCmd, commandParam);
    if (!parsed || !parsed->isValid()) {
        return false;
    }
    if (!executeSideEffect) {
        return true;
    }
    return parsed->execute(foregroundWindow);
}

}  // namespace tools3000::gesture

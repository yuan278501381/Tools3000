// ─────────────────────────────────────────────────────────────────────────────
// EmptySpaceDoubleClick.cpp — 桌面与任务栏空白处双击探测与引擎集成实现
// ─────────────────────────────────────────────────────────────────────────────

#include "gesture/EmptySpaceDoubleClick.h"
#include "gesture/GestureEngine.h"
#include "gesture/GestureInputPolicy.h"
#include "gesture/MouseHook.h"
#include "core/logger/Logger.h"
#include "core/utils/TraceId.h"
#include "core/utils/WinUtils.h"

#include <UIAutomation.h>
#include <oleacc.h>
#include <objbase.h>

#include <algorithm>
#include <chrono>
#include <vector>

namespace tools3000::gesture {

namespace {

class ScopedComMta {
public:
    ScopedComMta() noexcept {
        const HRESULT hr = CoInitializeEx(nullptr, COINIT_MULTITHREADED);
        m_shouldUninit = (hr == S_OK || hr == S_FALSE);
        m_ready = m_shouldUninit || (hr == RPC_E_CHANGED_MODE);
    }
    ~ScopedComMta() noexcept {
        if (m_shouldUninit) {
            CoUninitialize();
        }
    }
    ScopedComMta(const ScopedComMta&) = delete;
    ScopedComMta& operator=(const ScopedComMta&) = delete;

    bool isReady() const noexcept { return m_ready; }

private:
    bool m_shouldUninit = false;
    bool m_ready = false;
};

struct RawUiaElementFields {
    CONTROLTYPEID controlType = 0;
    BSTR className = nullptr;
    BSTR automationId = nullptr;
    BSTR parentClassName = nullptr;
    BSTR parentAutomationId = nullptr;
};

/// 纯 SEH 保护函数（无任何需析构的 C++ 对象，彻底规避 MSVC C2712）
bool sehQueryUiaElementAtPoint(POINT pt, RawUiaElementFields* outFields) noexcept {
    if (!outFields) return false;
    IUIAutomation* uia = nullptr;
    IUIAutomation2* uia2 = nullptr;
    IUIAutomationElement* el = nullptr;
    IUIAutomationTreeWalker* walker = nullptr;
    IUIAutomationElement* parent = nullptr;
    bool ok = false;

    __try {
        HRESULT hr = CoCreateInstance(
            __uuidof(CUIAutomation8), nullptr, CLSCTX_INPROC_SERVER,
            __uuidof(IUIAutomation), reinterpret_cast<void**>(&uia));
        if (FAILED(hr) || !uia) {
            hr = CoCreateInstance(
                __uuidof(CUIAutomation), nullptr, CLSCTX_INPROC_SERVER,
                __uuidof(IUIAutomation), reinterpret_cast<void**>(&uia));
        }
        if (SUCCEEDED(hr) && uia) {
            if (SUCCEEDED(uia->QueryInterface(__uuidof(IUIAutomation2),
                                              reinterpret_cast<void**>(&uia2))) && uia2) {
                uia2->put_ConnectionTimeout(kUiaEmptySpaceTimeoutMs);
                uia2->put_TransactionTimeout(kUiaEmptySpaceTimeoutMs);
            }
            if (SUCCEEDED(uia->ElementFromPoint(pt, &el)) && el) {
                if (SUCCEEDED(el->get_CurrentControlType(&outFields->controlType))) {
                    (void)el->get_CurrentClassName(&outFields->className);
                    (void)el->get_CurrentAutomationId(&outFields->automationId);
                    if (SUCCEEDED(uia->get_ControlViewWalker(&walker)) && walker) {
                        if (SUCCEEDED(walker->GetParentElement(el, &parent)) && parent) {
                            (void)parent->get_CurrentClassName(&outFields->parentClassName);
                            (void)parent->get_CurrentAutomationId(&outFields->parentAutomationId);
                        }
                    }
                    ok = true;
                }
            }
        }
    } __except (EXCEPTION_EXECUTE_HANDLER) {
        ok = false;
    }

    if (parent) parent->Release();
    if (walker) walker->Release();
    if (el) el->Release();
    if (uia2) uia2->Release();
    if (uia) uia->Release();
    return ok;
}

UiaEmptySpaceSnapshot queryUiaAtPointSafe(POINT pt) noexcept {
    UiaEmptySpaceSnapshot snap{};
    ScopedComMta com;
    if (!com.isReady()) {
        return snap;
    }

    RawUiaElementFields raw{};
    const bool ok = sehQueryUiaElementAtPoint(pt, &raw);
    if (ok) {
        snap.querySucceeded = true;
        snap.controlType = static_cast<int>(raw.controlType);
        if (raw.className) snap.className.assign(raw.className, SysStringLen(raw.className));
        if (raw.automationId) snap.automationId.assign(raw.automationId, SysStringLen(raw.automationId));
        if (raw.parentClassName) snap.parentClassName.assign(raw.parentClassName, SysStringLen(raw.parentClassName));
        if (raw.parentAutomationId) snap.parentAutomationId.assign(raw.parentAutomationId, SysStringLen(raw.parentAutomationId));
    }
    if (raw.className) SysFreeString(raw.className);
    if (raw.automationId) SysFreeString(raw.automationId);
    if (raw.parentClassName) SysFreeString(raw.parentClassName);
    if (raw.parentAutomationId) SysFreeString(raw.parentAutomationId);
    return snap;
}

using AccessibleObjectFromPointFn = HRESULT(WINAPI*)(POINT, IAccessible**, VARIANT*);

bool sehQueryMsaaDesktopAtPoint(
    AccessibleObjectFromPointFn fn,
    POINT pt,
    bool* outChildSelf,
    long* outRole) noexcept {
    if (!fn || !outChildSelf || !outRole) return false;
    IAccessible* acc = nullptr;
    VARIANT varChild{};
    VariantInit(&varChild);
    VARIANT varRole{};
    VariantInit(&varRole);
    bool ok = false;

    __try {
        if (SUCCEEDED(fn(pt, &acc, &varChild)) && acc) {
            *outChildSelf = (varChild.vt == VT_I4 && varChild.lVal == CHILDID_SELF);
            if (SUCCEEDED(acc->get_accRole(varChild, &varRole)) && varRole.vt == VT_I4) {
                *outRole = varRole.lVal;
                ok = true;
            }
        }
    } __except (EXCEPTION_EXECUTE_HANDLER) {
        ok = false;
    }

    VariantClear(&varRole);
    VariantClear(&varChild);
    if (acc) acc->Release();
    return ok;
}

MsaaDesktopSnapshot queryMsaaDesktopAtPointSafe(POINT pt) noexcept {
    MsaaDesktopSnapshot snap{};
    ScopedComMta com;
    if (!com.isReady()) {
        return snap;
    }

    static AccessibleObjectFromPointFn s_fn = []() noexcept -> AccessibleObjectFromPointFn {
        HMODULE mod = GetModuleHandleW(L"oleacc.dll");
        if (!mod) {
            mod = LoadLibraryW(L"oleacc.dll");
        }
        if (!mod) return nullptr;
        return reinterpret_cast<AccessibleObjectFromPointFn>(
            GetProcAddress(mod, "AccessibleObjectFromPoint"));
    }();
    if (!s_fn) {
        return snap;
    }

    bool childSelf = false;
    long role = 0;
    if (sehQueryMsaaDesktopAtPoint(s_fn, pt, &childSelf, &role)) {
        snap.querySucceeded = true;
        snap.isChildSelf = childSelf;
        snap.role = role;
    }
    return snap;
}

HWND resolvePhysicalHitWindowAtPoint(POINT pt) noexcept {
    if (isGestureGlobalModalOverlayVisible()) {
        return nullptr;
    }
    HWND hit = WindowFromPoint(pt);
    if (!hit || !IsWindow(hit)) {
        return nullptr;
    }
    wchar_t cls[128]{};
    if (GetClassNameW(hit, cls, static_cast<int>(std::size(cls))) > 0 &&
        isGesturePassThroughClassName(cls)) {
        int guard = 0;
        for (HWND cur = GetTopWindow(nullptr); cur != nullptr && guard < 512;
             cur = GetWindow(cur, GW_HWNDNEXT), ++guard) {
            if (!IsWindowVisible(cur)) continue;
            RECT rc{};
            if (!GetWindowRect(cur, &rc) || !PtInRect(&rc, pt)) continue;
            wchar_t curCls[128]{};
            if (GetClassNameW(cur, curCls, static_cast<int>(std::size(curCls))) <= 0) continue;
            if (isGesturePassThroughClassName(curCls)) continue;
            hit = cur;
            break;
        }
    }
    return hit;
}

bool rootWindowHasDesktopDefView(HWND rootHwnd) noexcept {
    if (!rootHwnd || !IsWindow(rootHwnd)) return false;
    if (FindWindowExW(rootHwnd, nullptr, L"SHELLDLL_DefView", nullptr) != nullptr) {
        return true;
    }
    // 兼容 Win11 24H2 Progman -> WorkerW -> SHELLDLL_DefView 嵌套拓扑
    int childWorkers = 0;
    for (HWND childWorker = FindWindowExW(rootHwnd, nullptr, L"WorkerW", nullptr);
         childWorker != nullptr && childWorkers < 16;
         childWorker = FindWindowExW(rootHwnd, childWorker, L"WorkerW", nullptr), ++childWorkers) {
        if (FindWindowExW(childWorker, nullptr, L"SHELLDLL_DefView", nullptr) != nullptr) {
            return true;
        }
    }
    return false;
}

int64_t steadyTimePointToMs(std::chrono::steady_clock::time_point tp) noexcept {
    return std::chrono::duration_cast<std::chrono::milliseconds>(tp.time_since_epoch()).count();
}

}  // namespace

DoubleClickThreshold querySystemDoubleClickThreshold() noexcept {
    DoubleClickThreshold t{};
    const UINT rawTime = GetDoubleClickTime();
    t.maxIntervalMs = rawTime > 0
        ? std::clamp(static_cast<int64_t>(rawTime), kMinDoubleClickIntervalMs, kMaxDoubleClickIntervalMs)
        : kDefaultDoubleClickIntervalMs;
    const int sysCx = GetSystemMetrics(SM_CXDOUBLECLK);
    const int sysCy = GetSystemMetrics(SM_CYDOUBLECLK);
    t.maxDeltaX = (std::max)(kMinDoubleClickRadiusPx, sysCx);
    t.maxDeltaY = (std::max)(kMinDoubleClickRadiusPx, sysCy);
    return t;
}

EmptySpaceHitTarget probeEmptySpaceAtPoint(
    POINT pt,
    bool allowDesktop,
    bool allowTaskbar,
    HWND* outRootHwnd) noexcept {
    if (outRootHwnd) *outRootHwnd = nullptr;
    if (!allowDesktop && !allowTaskbar) {
        return EmptySpaceHitTarget::None;
    }

    HWND hit = resolvePhysicalHitWindowAtPoint(pt);
    if (!hit || !IsWindow(hit)) {
        return EmptySpaceHitTarget::None;
    }

    const std::wstring hitClass = tools3000::core::WinUtils::getWindowClassName(hit);
    if (hitClass.empty() ||
        isGestureExemptInteractiveClassName(hitClass) ||
        isSystemTransientShellMenuClassName(hitClass)) {
        return EmptySpaceHitTarget::None;
    }

    std::vector<std::wstring> ancestorClasses;
    ancestorClasses.reserve(8);
    HWND rootHwnd = hit;
    int depth = 0;
    for (HWND cur = GetParent(hit); cur != nullptr && IsWindow(cur) && depth < 24;
         cur = GetParent(cur), ++depth) {
        rootHwnd = cur;
        ancestorClasses.push_back(tools3000::core::WinUtils::getWindowClassName(cur));
    }
    if (HWND gaRoot = GetAncestor(hit, GA_ROOT); gaRoot && IsWindow(gaRoot) && gaRoot != rootHwnd) {
        rootHwnd = gaRoot;
        ancestorClasses.push_back(tools3000::core::WinUtils::getWindowClassName(gaRoot));
    }

    if (outRootHwnd) {
        *outRootHwnd = rootHwnd;
    }

    DWORD hitPid = 0;
    DWORD rootPid = 0;
    GetWindowThreadProcessId(hit, &hitPid);
    GetWindowThreadProcessId(rootHwnd, &rootPid);

    if (allowDesktop) {
        const bool hasDefView = rootWindowHasDesktopDefView(rootHwnd);
        if (isDesktopCandidateWindowChain(hitClass, ancestorClasses, hasDefView, hitPid, rootPid)) {
            const UiaEmptySpaceSnapshot uiaSnap = queryUiaAtPointSafe(pt);
            if (uiaSnap.querySucceeded) {
                return isDesktopEmptySpaceUiaHit(uiaSnap)
                    ? EmptySpaceHitTarget::Desktop
                    : EmptySpaceHitTarget::None;
            }
            const MsaaDesktopSnapshot msaaSnap = queryMsaaDesktopAtPointSafe(pt);
            return isDesktopEmptySpaceMsaaHit(msaaSnap)
                ? EmptySpaceHitTarget::Desktop
                : EmptySpaceHitTarget::None;
        }
    }

    if (allowTaskbar) {
        if (isTaskbarCandidateWindowChain(hitClass, ancestorClasses, hitPid, rootPid)) {
            const UiaEmptySpaceSnapshot uiaSnap = queryUiaAtPointSafe(pt);
            return isTaskbarEmptySpaceUiaHit(uiaSnap)
                ? EmptySpaceHitTarget::Taskbar
                : EmptySpaceHitTarget::None;
        }
    }

    return EmptySpaceHitTarget::None;
}

bool migrateEmptySpaceDoubleClickPresets(
    std::unordered_map<std::string, GestureProfile>& loadedProfiles) {
    bool injected = false;
    auto injectIntoProfile = [&](const char* profileName, GestureProfile (*factory)()) {
        auto it = loadedProfiles.find(profileName);
        if (it == loadedProfiles.end() || it->second.hasGesture(kEmptySpaceDoubleClickCode)) {
            return;
        }
        const GestureProfile fresh = factory();
        if (auto preset = fresh.findMapping(kEmptySpaceDoubleClickCode)) {
            preset->enabled = false;
            it->second.addMapping(*preset);
            injected = true;
        }
    };
    injectIntoProfile(kDesktopSpecialProfileName, &GestureProfile::createDesktopProfile);
    injectIntoProfile(kTaskbarSpecialProfileName, &GestureProfile::createTaskbarProfile);
    return injected;
}

// ── GestureEngine 空白处双击集成方法（物理拆分以守卫 GestureEngine.cpp 行数棘轮） ──

void GestureEngine::syncLeftDoubleClickHookState() {
    bool armed = false;
    {
        std::shared_lock lock(m_profileMutex);
        armed = hasAnyEnabledEmptySpaceDoubleClickPreset(m_profiles);
    }
    const bool prev = m_leftDoubleClickArmed.exchange(armed, std::memory_order_acq_rel);
    MouseHook::instance().setLeftDoubleClickArmed(armed);
    if (!armed) {
        std::lock_guard lock(m_emptySpaceMatcherMutex);
        m_emptySpaceDoubleClickMatcher.reset();
    }
    if (prev != armed) {
        LOG_DEBUG("Empty-space left double-click armed state changed: armed={}", armed);
    }
}

void GestureEngine::setEmptySpaceProbeForTesting(EmptySpaceProbeCallback probe) {
    std::lock_guard lock(m_emptySpaceProbeMutex);
    m_emptySpaceProbeOverride = std::move(probe);
}

void GestureEngine::setDoubleClickThresholdForTesting(std::optional<DoubleClickThreshold> threshold) {
    std::lock_guard lock(m_emptySpaceMatcherMutex);
    m_doubleClickThresholdOverride = threshold;
    m_emptySpaceDoubleClickMatcher.reset();
}

void GestureEngine::observeEmptySpaceDoubleClickIdleEvent(
    const MouseEvent& event,
    std::function<void()>& outDeferredDispatch) {
    if (!m_leftDoubleClickArmed.load(std::memory_order_relaxed)) {
        return;
    }

    bool matchedDoubleClick = false;
    {
        std::lock_guard lock(m_emptySpaceMatcherMutex);
        const DoubleClickThreshold threshold = m_doubleClickThresholdOverride.has_value()
            ? *m_doubleClickThresholdOverride
            : querySystemDoubleClickThreshold();

        switch (event.type) {
            case MouseEventType::Move:
                m_emptySpaceDoubleClickMatcher.onPointerMove(event.position, threshold);
                return;
            case MouseEventType::LeftUp:
                m_emptySpaceDoubleClickMatcher.onLeftUp(event.position, threshold);
                return;
            case MouseEventType::LeftDown:
                matchedDoubleClick = m_emptySpaceDoubleClickMatcher.onLeftDown(
                    event.position,
                    steadyTimePointToMs(event.timestamp),
                    event.modifiers,
                    threshold);
                break;
            default:
                // 任意非左键鼠标事件均打断前序首击
                m_emptySpaceDoubleClickMatcher.reset();
                return;
        }
    }

    if (!matchedDoubleClick) {
        return;
    }

    const POINT clickPt = event.position;
    outDeferredDispatch = [this, clickPt]() {
        const std::string traceId = tools3000::core::TraceId::begin();
        enqueueCustomAction(traceId, [this, clickPt]() {
            handleEmptySpaceDoubleClickAtPoint(clickPt);
        });
    };
}

void GestureEngine::resetEmptySpaceDoubleClickState() noexcept {
    std::lock_guard lock(m_emptySpaceMatcherMutex);
    m_emptySpaceDoubleClickMatcher.reset();
}

void GestureEngine::handleEmptySpaceDoubleClickAtPoint(POINT pt) {
    if (!m_enabled.load(std::memory_order_acquire) ||
        m_paused.load(std::memory_order_acquire) ||
        m_recordingMode.load(std::memory_order_acquire) ||
        m_screenRecordActive.load(std::memory_order_acquire) ||
        !m_leftDoubleClickArmed.load(std::memory_order_relaxed)) {
        return;
    }

    std::optional<GestureMapping> desktopMapping;
    std::optional<GestureMapping> taskbarMapping;
    {
        std::shared_lock lock(m_profileMutex);
        if (const auto it = m_profiles.find(kDesktopSpecialProfileName); it != m_profiles.end()) {
            if (const auto m = it->second.findMapping(kEmptySpaceDoubleClickCode);
                m.has_value() && m->enabled && m->action.type != ActionType::None) {
                desktopMapping = m;
            }
        }
        if (const auto it = m_profiles.find(kTaskbarSpecialProfileName); it != m_profiles.end()) {
            if (const auto m = it->second.findMapping(kEmptySpaceDoubleClickCode);
                m.has_value() && m->enabled && m->action.type != ActionType::None) {
                taskbarMapping = m;
            }
        }
    }

    const bool allowDesktop = desktopMapping.has_value();
    const bool allowTaskbar = taskbarMapping.has_value();
    if (!allowDesktop && !allowTaskbar) {
        return;
    }

    EmptySpaceProbeCallback testProbe;
    {
        std::lock_guard lock(m_emptySpaceProbeMutex);
        testProbe = m_emptySpaceProbeOverride;
    }

    HWND targetRootHwnd = nullptr;
    const EmptySpaceHitTarget hitTarget = testProbe
        ? testProbe(pt, allowDesktop, allowTaskbar)
        : probeEmptySpaceAtPoint(pt, allowDesktop, allowTaskbar, &targetRootHwnd);

    if (hitTarget == EmptySpaceHitTarget::None) {
        return;
    }

    // 尊重用户对桌面 / 任务栏 / explorer.exe 显式配置的 ScopeRule::Disable 禁用规则
    if (!testProbe && targetRootHwnd && IsWindow(targetRootHwnd)) {
        const auto scopeRes = m_scopeRules.evaluate(targetRootHwnd);
        if (!scopeRes.has_value()) {
            LOG_DEBUG("Empty-space double-click skipped by scope disable rule");
            return;
        }
    }

    const std::optional<GestureMapping>& chosen =
        (hitTarget == EmptySpaceHitTarget::Desktop) ? desktopMapping : taskbarMapping;
    if (!chosen.has_value()) {
        return;
    }

    LOG_DEBUG("Empty-space double-click matched: target={}, action={}",
              hitTarget == EmptySpaceHitTarget::Desktop ? "desktop" : "taskbar",
              chosen->action.name);
    (void)chosen->action.execute(targetRootHwnd);
}

}  // namespace tools3000::gesture

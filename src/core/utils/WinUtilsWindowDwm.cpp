// ─────────────────────────────────────────────────────────────────────────────
// WinUtilsWindowDwm.cpp — 窗口几何/DPI、DWM 圆角双保险、无边框非客户区保护与全屏场景分类
// ─────────────────────────────────────────────────────────────────────────────

#include "core/utils/WinUtils.h"
#include "core/utils/DpiUtils.h"
#include "core/utils/GameRuntimePolicy.h"
#include "core/utils/WinUtilsInternal.h"
#include "core/config/ConfigManager.h"
#include "core/hotkey/HotkeyManager.h"

#include <windows.h>
#include <tlhelp32.h>
#include <shellapi.h>
#include <shlobj.h>
#include <shobjidl.h>
#include <dwmapi.h>
#include <wrl/client.h>
#include <propsys.h>
#include <propkey.h>
#include <propvarutil.h>
#include <algorithm>
#include <atomic>
#include <mutex>
#include <string_view>
#include <unordered_set>
#include <vector>

namespace tools3000::core {

namespace winutils_detail {

std::wstring normalizeForMatch(std::wstring_view raw) {
    std::wstring out;
    out.reserve(raw.size());
    for (wchar_t ch : raw) {
        if (ch == L'"' || ch == L'\'') continue;
        if (ch == L'/') ch = L'\\';
        out.push_back(ch);
    }
    if (!out.empty()) {
        CharLowerBuffW(out.data(), static_cast<DWORD>(out.size()));
    }
    while (!out.empty() && (out.back() == L'\\' || out.back() == L' ')) {
        out.pop_back();
    }
    size_t start = 0;
    while (start < out.size() && out[start] == L' ') {
        ++start;
    }
    if (start > 0) {
        out.erase(0, start);
    }
    return out;
}

std::wstring extractExeBasenameLower(std::wstring_view exeOrPath) {
    std::wstring norm = normalizeForMatch(exeOrPath);
    const size_t slash = norm.find_last_of(L'\\');
    if (slash != std::wstring::npos && slash + 1 < norm.size()) {
        norm = norm.substr(slash + 1);
    }
    return norm;
}

bool isDwmCloakedWindow(HWND hwnd) noexcept {
    DWORD cloaked = 0;
    const HRESULT hr = DwmGetWindowAttribute(hwnd, DWMWA_CLOAKED, &cloaked, sizeof(cloaked));
    return SUCCEEDED(hr) && cloaked != 0;
}

bool isEligibleTopLevelAppWindow(HWND hwnd) noexcept {
    if (!hwnd || !IsWindow(hwnd)) return false;
    if (!IsWindowVisible(hwnd)) return false;
    if (GetWindow(hwnd, GW_OWNER) != nullptr) return false;
    const LONG_PTR exStyle = GetWindowLongPtrW(hwnd, GWL_EXSTYLE);
    if ((exStyle & WS_EX_TOOLWINDOW) != 0 && (exStyle & WS_EX_APPWINDOW) == 0) {
        return false;
    }
    if (isDwmCloakedWindow(hwnd)) return false;
    return true;
}

}  // namespace winutils_detail

using winutils_detail::normalizeForMatch;
using winutils_detail::extractExeBasenameLower;
using winutils_detail::isDwmCloakedWindow;
using winutils_detail::isEligibleTopLevelAppWindow;

namespace {

void pulseNeutralForegroundUnlock() noexcept {
    constexpr ULONG_PTR kInternalKeyboardTag = 0x54334B42u;
    INPUT inputs[2]{};
    inputs[0].type = INPUT_KEYBOARD;
    inputs[0].ki.wVk = VK_F24;
    inputs[0].ki.dwExtraInfo = kInternalKeyboardTag;
    inputs[1].type = INPUT_KEYBOARD;
    inputs[1].ki.wVk = VK_F24;
    inputs[1].ki.dwFlags = KEYEVENTF_KEYUP;
    inputs[1].ki.dwExtraInfo = kInternalKeyboardTag;
    SendInput(2, inputs, sizeof(INPUT));
}

}  // namespace

std::wstring WinUtils::getWindowClassName(HWND hwnd) {
    if (!hwnd || !IsWindow(hwnd)) return {};
    wchar_t className[256] = {};
    GetClassNameW(hwnd, className, 256);
    return className;
}

std::wstring WinUtils::getWindowTitle(HWND hwnd) {
    if (!hwnd || !IsWindow(hwnd)) return {};
    wchar_t buffer[512]{};
    DWORD_PTR copied = 0;
    if (SendMessageTimeoutW(hwnd, WM_GETTEXT, std::size(buffer),
                            reinterpret_cast<LPARAM>(buffer),
                            SMTO_ABORTIFHUNG, 50, &copied) != 0 &&
        copied > 0) {
        const size_t len = wcsnlen(buffer, std::min<size_t>(copied, std::size(buffer) - 1));
        return std::wstring(buffer, len);
    }
    const int fallbackLen = InternalGetWindowText(hwnd, buffer, static_cast<int>(std::size(buffer)));
    if (fallbackLen > 0) {
        return std::wstring(buffer, static_cast<size_t>(fallbackLen));
    }
    return {};
}

bool WinUtils::activateWindowForeground(HWND hwnd) {
    if (!hwnd || !IsWindow(hwnd)) return false;

    const bool keepTopmost = (GetWindowLongPtrW(hwnd, GWL_EXSTYLE) & WS_EX_TOPMOST) != 0;
    const auto isForegroundOwned = [hwnd]() noexcept -> bool {
        const HWND fgNow = GetForegroundWindow();
        return fgNow == hwnd || (fgNow != nullptr && IsChild(hwnd, fgNow) != FALSE);
    };
    const auto elevateZOrder = [hwnd, keepTopmost]() noexcept {
        SetWindowPos(hwnd, HWND_TOPMOST, 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_SHOWWINDOW);
        if (!keepTopmost) {
            SetWindowPos(hwnd, HWND_NOTOPMOST, 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_SHOWWINDOW);
        }
    };

    if (IsIconic(hwnd)) {
        ShowWindow(hwnd, SW_RESTORE);
    } else if (!IsWindowVisible(hwnd)) {
        ShowWindow(hwnd, SW_SHOW);
    }

    AllowSetForegroundWindow(ASFW_ANY);
    LockSetForegroundWindow(LSFW_UNLOCK);

    // 常规快速路径：拥有前台激活锁时（如 RegisterHotKey WM_HOTKEY）直接置前并校验真实获焦，
    // 若仍被 ForegroundLockTimeout 拦下（如 WH_KEYBOARD_LL 双击 Ctrl/Shift/Alt 呼出）则立即走多级破锁通道。
    if (SetForegroundWindow(hwnd) && isForegroundOwned()) {
        SetWindowPos(hwnd, keepTopmost ? HWND_TOPMOST : HWND_TOP, 0, 0, 0, 0,
                     SWP_NOMOVE | SWP_NOSIZE | SWP_SHOWWINDOW);
        BringWindowToTop(hwnd);
        return true;
    }

    const HWND fg = GetForegroundWindow();
    const DWORD fgThread = fg ? GetWindowThreadProcessId(fg, nullptr) : 0;
    const DWORD curThread = GetCurrentThreadId();
    const DWORD targetThread = GetWindowThreadProcessId(hwnd, nullptr);

    bool attachedFg = false;
    bool attachedTarget = false;
    if (fgThread != 0 && fgThread != curThread) {
        attachedFg = AttachThreadInput(curThread, fgThread, TRUE) != FALSE;
    }
    if (targetThread != 0 && targetThread != curThread && targetThread != fgThread) {
        attachedTarget = AttachThreadInput(curThread, targetThread, TRUE) != FALSE;
    }

    // 第一级破锁：先用 TOPMOST 脉冲确保物理 Z-order 冲出浏览器等前台窗上方，再配合线程输入附着夺回前台焦点
    elevateZOrder();
    BringWindowToTop(hwnd);
    if (IsIconic(hwnd)) {
        ShowWindow(hwnd, SW_RESTORE);
    }
    BOOL ok = SetForegroundWindow(hwnd);
    if (targetThread == curThread) {
        SetActiveWindow(hwnd);
    }

    // 第二级破锁：注入中性 VK_F24 键击重置 ForegroundLockTimeout 后再次激活
    if (!ok || !isForegroundOwned()) {
        pulseNeutralForegroundUnlock();
        elevateZOrder();
        BringWindowToTop(hwnd);
        ok = SetForegroundWindow(hwnd);
    }

    // 第三级破锁（兼容跨完整性/UIPI 拦截 AttachThreadInput 的场景）：借助 Shell 同款 SwitchToThisWindow 强置前
    if (!ok || !isForegroundOwned()) {
        SwitchToThisWindow(hwnd, TRUE);
        elevateZOrder();
        BringWindowToTop(hwnd);
        ok = SetForegroundWindow(hwnd);
    }

    if (attachedTarget) AttachThreadInput(curThread, targetThread, FALSE);
    if (attachedFg) AttachThreadInput(curThread, fgThread, FALSE);
    if (keepTopmost) {
        SetWindowPos(hwnd, HWND_TOPMOST, 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE);
    }
    return isForegroundOwned() || ok != FALSE;
}

HWND WinUtils::findTopLevelWindowByExe(const std::wstring& exeOrPath,
                                       const std::wstring& cmdLineFilter,
                                       const std::wstring& titleFilter) {
    const std::wstring normTargetFull = normalizeForMatch(exeOrPath);
    const std::wstring targetBase = extractExeBasenameLower(exeOrPath);
    if (targetBase.empty()) return nullptr;
    const bool hasFullPath = normTargetFull.find(L'\\') != std::wstring::npos;
    const std::wstring normCmdFilter = normalizeForMatch(cmdLineFilter);
    const std::wstring normTitleFilter = toLower(titleFilter);

    struct SearchCtx {
        std::wstring targetFull;
        std::wstring targetBase;
        bool hasFullPath = false;
        std::wstring cmdFilter;
        std::wstring titleFilter;
        std::unordered_map<DWORD, std::wstring> pidPathCache;
        std::unordered_map<DWORD, std::wstring> pidCmdCache;
        HWND bestExactPathMatch = nullptr;
        HWND bestBaseMatch = nullptr;
    } ctx;
    ctx.targetFull = normTargetFull;
    ctx.targetBase = targetBase;
    ctx.hasFullPath = hasFullPath;
    ctx.cmdFilter = normCmdFilter;
    ctx.titleFilter = normTitleFilter;

    EnumWindows(
        [](HWND hwnd, LPARAM lParam) -> BOOL {
            auto* c = reinterpret_cast<SearchCtx*>(lParam);
            if (!isEligibleTopLevelAppWindow(hwnd)) return TRUE;

            DWORD pid = 0;
            GetWindowThreadProcessId(hwnd, &pid);
            if (pid == 0) return TRUE;

            auto it = c->pidPathCache.find(pid);
            if (it == c->pidPathCache.end()) {
                it = c->pidPathCache.emplace(pid, normalizeForMatch(processPathFromPid(pid))).first;
            }
            const std::wstring& procFull = it->second;
            if (procFull.empty()) return TRUE;

            const std::wstring procBase = extractExeBasenameLower(procFull);
            if (procBase != c->targetBase) return TRUE;

            const bool exactPathMatched = c->hasFullPath && (procFull == c->targetFull);
            if (c->hasFullPath && !exactPathMatched && !c->cmdFilter.empty()) {
                // 指定了完整路径且同时指定命令行时，优先要求同 exe 路径
                return TRUE;
            }

            if (!c->cmdFilter.empty()) {
                auto cmdIt = c->pidCmdCache.find(pid);
                if (cmdIt == c->pidCmdCache.end()) {
                    cmdIt = c->pidCmdCache.emplace(pid, normalizeForMatch(queryProcessCommandLine(pid))).first;
                }
                if (cmdIt->second.find(c->cmdFilter) == std::wstring::npos) {
                    return TRUE;
                }
            }

            if (!c->titleFilter.empty()) {
                const std::wstring titleLow = toLower(getWindowTitle(hwnd));
                if (titleLow.find(c->titleFilter) == std::wstring::npos) {
                    return TRUE;
                }
            }

            if (exactPathMatched) {
                c->bestExactPathMatch = hwnd;
                return FALSE;  // Z-order 首个精确完整路径命中，立即短路结束
            }
            if (!c->bestBaseMatch) {
                c->bestBaseMatch = hwnd;
                if (!c->hasFullPath) {
                    return FALSE;  // 仅按 exe 名匹配时，首个 Z-order 命中即最优
                }
            }
            return TRUE;
        },
        reinterpret_cast<LPARAM>(&ctx));

    return ctx.bestExactPathMatch ? ctx.bestExactPathMatch : ctx.bestBaseMatch;
}

WinUtils::WindowActivateOutcome WinUtils::activateOrToggleWindowByExe(
    const std::wstring& exeOrPath,
    bool toggleIfForeground,
    const std::wstring& cmdLineFilter,
    const std::wstring& titleFilter) {
    HWND target = findTopLevelWindowByExe(exeOrPath, cmdLineFilter, titleFilter);
    if (!target) {
        return WindowActivateOutcome::NotFound;
    }
    if (toggleIfForeground && GetForegroundWindow() == target && !IsIconic(target)) {
        ShowWindow(target, SW_MINIMIZE);
        return WindowActivateOutcome::Minimized;
    }
    activateWindowForeground(target);
    return WindowActivateOutcome::Activated;
}

bool WinUtils::focusWindowByTitle(const std::wstring& titleSubstr,
                                  const std::wstring& optionalExeOrPath) {
    if (titleSubstr.empty()) return false;
    const std::wstring titleLow = toLower(titleSubstr);
    const std::wstring exeBaseLow = optionalExeOrPath.empty() ? L"" : extractExeBasenameLower(optionalExeOrPath);

    struct TitleCtx {
        std::wstring titleLow;
        std::wstring exeBaseLow;
        std::unordered_map<DWORD, std::wstring> pidBaseCache;
        HWND found = nullptr;
    } ctx{titleLow, exeBaseLow, {}, nullptr};

    EnumWindows(
        [](HWND hwnd, LPARAM lParam) -> BOOL {
            auto* c = reinterpret_cast<TitleCtx*>(lParam);
            if (!isEligibleTopLevelAppWindow(hwnd)) return TRUE;

            if (!c->exeBaseLow.empty()) {
                DWORD pid = 0;
                GetWindowThreadProcessId(hwnd, &pid);
                if (pid == 0) return TRUE;
                auto it = c->pidBaseCache.find(pid);
                if (it == c->pidBaseCache.end()) {
                    it = c->pidBaseCache.emplace(pid, extractExeBasenameLower(processPathFromPid(pid))).first;
                }
                if (it->second != c->exeBaseLow) return TRUE;
            }

            const std::wstring title = toLower(getWindowTitle(hwnd));
            if (title.find(c->titleLow) != std::wstring::npos) {
                c->found = hwnd;
                return FALSE;
            }
            return TRUE;
        },
        reinterpret_cast<LPARAM>(&ctx));

    if (!ctx.found) return false;
    return activateWindowForeground(ctx.found);
}

void WinUtils::enableHighDpiSupport() {
    SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
}

RECT WinUtils::getVirtualScreenPhysicalBounds() {
    struct MonitorAccum {
        RECT bounds{ 0, 0, 0, 0 };
        bool initialized = false;
    } accum;

    EnumDisplayMonitors(nullptr, nullptr, [](HMONITOR hMonitor, HDC, LPRECT, LPARAM dwData) -> BOOL {
        MONITORINFO info{};
        info.cbSize = sizeof(MONITORINFO);
        if (GetMonitorInfoW(hMonitor, &info)) {
            auto* state = reinterpret_cast<MonitorAccum*>(dwData);
            if (!state->initialized) {
                state->bounds = info.rcMonitor;
                state->initialized = true;
            } else {
                state->bounds.left = (std::min)(state->bounds.left, info.rcMonitor.left);
                state->bounds.top = (std::min)(state->bounds.top, info.rcMonitor.top);
                state->bounds.right = (std::max)(state->bounds.right, info.rcMonitor.right);
                state->bounds.bottom = (std::max)(state->bounds.bottom, info.rcMonitor.bottom);
            }
        }
        return TRUE;
    }, reinterpret_cast<LPARAM>(&accum));

    // 如果没有获取到，回退到 GetSystemMetrics
    if (!accum.initialized || accum.bounds.right <= accum.bounds.left ||
        accum.bounds.bottom <= accum.bounds.top) {
        accum.bounds.left = GetSystemMetrics(SM_XVIRTUALSCREEN);
        accum.bounds.top = GetSystemMetrics(SM_YVIRTUALSCREEN);
        accum.bounds.right = accum.bounds.left + GetSystemMetrics(SM_CXVIRTUALSCREEN);
        accum.bounds.bottom = accum.bounds.top + GetSystemMetrics(SM_CYVIRTUALSCREEN);
    }
    return accum.bounds;
}

namespace {
std::atomic<int> s_uiScaleModePct{-1}; // -1 = auto, 85..150 = explicit percentage
}

float WinUtils::getDpiScale(HWND hwnd) {
    UINT dpi = hwnd ? GetDpiForWindow(hwnd) : GetDpiForSystem();
    return dpi / 96.0f;
}

void WinUtils::setUiScalePreference(const std::string& pref) {
    bool isAuto = true;
    float fixedScale = dpi::DefaultUserUiScale;
    if (!dpi::parseUiScalePreference(pref, isAuto, fixedScale) || isAuto) {
        s_uiScaleModePct.store(-1, std::memory_order_release);
        return;
    }
    const int pct = std::clamp(static_cast<int>(std::lround(fixedScale * 100.0f)), 85, 150);
    s_uiScaleModePct.store(pct, std::memory_order_release);
}

std::string WinUtils::getUiScalePreference() {
    const int pct = s_uiScaleModePct.load(std::memory_order_acquire);
    if (pct < 0) return "auto";
    return std::to_string(std::clamp(pct, 85, 150));
}

float WinUtils::getUserUiScaleMultiplierForMonitor(HMONITOR monitor) {
    const int pct = s_uiScaleModePct.load(std::memory_order_acquire);
    if (pct >= 85 && pct <= 150) {
        return static_cast<float>(pct) / 100.0f;
    }
    HMONITOR effectiveMon = monitor ? monitor : dpi::activeMonitor();
    const UINT monDpi = dpi::effectiveDpiForMonitor(effectiveMon);
    int physW = 1920;
    int physH = 1080;
    dpi::queryMonitorPhysicalSize(effectiveMon, physW, physH);
    const UINT textScalePct = dpi::querySystemTextScalePercent();
    return dpi::autoUiScaleForMonitorMetrics(physW, physH, monDpi, textScalePct);
}

float WinUtils::getUserUiScaleMultiplier(HWND hwnd) {
    HMONITOR mon = (hwnd && IsWindow(hwnd))
        ? MonitorFromWindow(hwnd, MONITOR_DEFAULTTONEAREST)
        : dpi::activeMonitor();
    return getUserUiScaleMultiplierForMonitor(mon);
}

float WinUtils::getUiScaleForMonitor(HMONITOR monitor) {
    const float physScale = dpi::scaleForMonitor(monitor);
    const float userScale = getUserUiScaleMultiplierForMonitor(monitor);
    return std::clamp(physScale * userScale, dpi::MinUserUiScale, dpi::MaxEffectiveUiScale);
}

float WinUtils::getUiScaleForDpi(unsigned dpi, HMONITOR monitor) {
    const float physScale = dpi::scaleForDpi(dpi);
    const float userScale = getUserUiScaleMultiplierForMonitor(monitor);
    return std::clamp(physScale * userScale, dpi::MinUserUiScale, dpi::MaxEffectiveUiScale);
}

float WinUtils::getUiScale(HWND hwnd) {
    const float physScale = dpi::scaleForWindow(hwnd);
    const float userScale = getUserUiScaleMultiplier(hwnd);
    return std::clamp(physScale * userScale, dpi::MinUserUiScale, dpi::MaxEffectiveUiScale);
}

float WinUtils::getUiScaleAtPoint(POINT screenPt) {
    return getUiScaleForMonitor(dpi::monitorAtPoint(screenPt));
}

bool WinUtils::allowWindowCapture(HWND hwnd) {
    if (!hwnd || !IsWindow(hwnd)) return false;
    SetLastError(ERROR_SUCCESS);
    return SetWindowDisplayAffinity(hwnd, WDA_NONE) != FALSE;
}

bool WinUtils::canSafelyExcludeWindowFromCapture() {
    if (isRemoteDesktopSession()) {
        return false;
    }
    static const DWORD s_osBuildNumber = []() -> DWORD {
        HMODULE ntdll = GetModuleHandleW(L"ntdll.dll");
        if (!ntdll) return 0;
        using RtlGetVersionFn = LONG(WINAPI*)(PRTL_OSVERSIONINFOW);
        const auto fn = reinterpret_cast<RtlGetVersionFn>(GetProcAddress(ntdll, "RtlGetVersion"));
        if (!fn) return 0;
        RTL_OSVERSIONINFOW osvi{};
        osvi.dwOSVersionInfoSize = sizeof(osvi);
        if (fn(&osvi) == 0) {
            return osvi.dwBuildNumber;
        }
        return 0;
    }();
    return s_osBuildNumber >= 19041;
}

bool WinUtils::applyCaptureExclusionIfSafe(HWND hwnd, bool wantExclude) {
    if (!hwnd || !IsWindow(hwnd)) return false;
    if (wantExclude && canSafelyExcludeWindowFromCapture()) {
        if (SetWindowDisplayAffinity(hwnd, WDA_EXCLUDEFROMCAPTURE) != FALSE) {
            return true;
        }
    }
    SetWindowDisplayAffinity(hwnd, WDA_NONE);
    return false;
}

bool WinUtils::excludeWindowFromCapture(HWND hwnd) {
    // 零隐私防截底层策略 (Zero WDA_EXCLUDEFROMCAPTURE)：
    // 用户明确要求所有界面都支持被截图，绝不开启隐私防截，统一重定向至 allowWindowCapture (WDA_NONE)
    return allowWindowCapture(hwnd);
}

bool WinUtils::isDesktopWindow(HWND hwnd) {
    if (!hwnd || !IsWindow(hwnd)) return false;
    std::wstring cls = getWindowClassName(hwnd);
    if (cls == L"Progman" || cls == L"WorkerW") return true;
    HWND parent = GetParent(hwnd);
    if (parent) {
        std::wstring pCls = getWindowClassName(parent);
        if (pCls == L"Progman" || pCls == L"WorkerW") return true;
    }
    return false;
}

bool WinUtils::isTaskbarWindow(HWND hwnd) {
    if (!hwnd || !IsWindow(hwnd)) return false;
    HWND root = GetAncestor(hwnd, GA_ROOT);
    if (!root) root = hwnd;
    std::wstring cls = getWindowClassName(root);
    return (cls == L"Shell_TrayWnd" || cls == L"Shell_SecondaryTrayWnd");
}

bool WinUtils::isWindowVisibleOnCurrentDesktop(HWND hwnd) {
    if (!hwnd || !IsWindow(hwnd) || !IsWindowVisible(hwnd) || IsIconic(hwnd)) {
        return false;
    }

    HWND root = GetAncestor(hwnd, GA_ROOT);
    if (!root || !IsWindow(root)) {
        root = hwnd;
    }
    if (!IsWindowVisible(root) || IsIconic(root)) {
        return false;
    }

    // 第一防线：DWM Cloaked 校验（Windows 10/11 切换虚拟桌面时，非当前桌面的窗口会被标记 DWM_CLOAKED_SHELL；
    // 挂起的 UWP / Modern 应用窗口会被标记 DWM_CLOAKED_APP，IsWindowVisible 仍为 TRUE，必须用 DWMWA_CLOAKED 剔除）
    DWORD cloaked = 0;
    if (SUCCEEDED(DwmGetWindowAttribute(root, DWMWA_CLOAKED, &cloaked, sizeof(cloaked))) && cloaked != 0) {
        return false;
    }
    if (root != hwnd) {
        DWORD childCloaked = 0;
        if (SUCCEEDED(DwmGetWindowAttribute(hwnd, DWMWA_CLOAKED, &childCloaked, sizeof(childCloaked))) && childCloaked != 0) {
            return false;
        }
    }

    // 第二防线：过滤完全不可见的零透明度分层幽灵窗
    const LONG_PTR exStyle = GetWindowLongPtrW(root, GWL_EXSTYLE);
    if ((exStyle & WS_EX_LAYERED) != 0) {
        BYTE alpha = 255;
        DWORD flags = 0;
        if (GetLayeredWindowAttributes(root, nullptr, &alpha, &flags) &&
            (flags & LWA_ALPHA) != 0 && alpha == 0) {
            return false;
        }
    }

    // 第三防线：官方 COM IVirtualDesktopManager 跨虚拟桌面权威校验（线程局部复用，零每帧创建开销）
    struct ThreadLocalVdm {
        Microsoft::WRL::ComPtr<IVirtualDesktopManager> mgr;
        bool attempted = false;
        bool ownCom = false;
        ~ThreadLocalVdm() {
            mgr.Reset();
            if (ownCom) {
                CoUninitialize();
            }
        }
        IVirtualDesktopManager* get() noexcept {
            if (!attempted) {
                attempted = true;
                HRESULT coHr = CoInitializeEx(nullptr, COINIT_APARTMENTTHREADED | COINIT_DISABLE_OLE1DDE);
                if (coHr == S_OK || coHr == S_FALSE) {
                    ownCom = true;
                }
                if (SUCCEEDED(coHr) || coHr == RPC_E_CHANGED_MODE) {
                    CoCreateInstance(CLSID_VirtualDesktopManager, nullptr, CLSCTX_INPROC_SERVER,
                                     IID_PPV_ARGS(mgr.GetAddressOf()));
                }
            }
            return mgr.Get();
        }
    };
    thread_local ThreadLocalVdm tlsVdm;
    if (IVirtualDesktopManager* vdm = tlsVdm.get()) {
        BOOL onCurrent = TRUE;
        const HRESULT hr = vdm->IsWindowOnCurrentVirtualDesktop(root, &onCurrent);
        if (SUCCEEDED(hr) && !onCurrent) {
            return false;
        }
    }

    return true;
}

bool WinUtils::evaluateBorderlessFullscreenGeometry(
    const RECT& rcWindow,
    const RECT& rcMonitor,
    const RECT& rcWork,
    bool isZoomed,
    bool d3dExclusive,
    LONG tolerancePx) noexcept {
    // 判定无边框窗口是否覆盖整个物理显示器区域（兼容 125%/150% DPI 缩放舍入与 1px Focus Assist 避让缩进）
    const bool coversMonitor =
        (rcWindow.left <= rcMonitor.left + tolerancePx &&
         rcWindow.top <= rcMonitor.top + tolerancePx &&
         rcWindow.right >= rcMonitor.right - tolerancePx &&
         rcWindow.bottom >= rcMonitor.bottom - tolerancePx);
    if (!coversMonitor) {
        return false;
    }

    // 区分“可见任务栏（通常 30~72px）”与“自动隐藏任务栏（0~2px 触发边）”
    constexpr LONG kMinVisibleTaskbarPx = 16;
    const bool hasVisibleTaskbar =
        ((rcWork.left - rcMonitor.left) >= kMinVisibleTaskbarPx ||
         (rcWork.top - rcMonitor.top) >= kMinVisibleTaskbarPx ||
         (rcMonitor.right - rcWork.right) >= kMinVisibleTaskbarPx ||
         (rcMonitor.bottom - rcWork.bottom) >= kMinVisibleTaskbarPx);

    if (hasVisibleTaskbar && !d3dExclusive) {
        const bool withinWorkArea =
            (rcWindow.left >= rcWork.left - tolerancePx &&
             rcWindow.top >= rcWork.top - tolerancePx &&
             rcWindow.right <= rcWork.right + tolerancePx &&
             rcWindow.bottom <= rcWork.bottom + tolerancePx);
        if (withinWorkArea) {
            return false;
        }
        // 存在可见任务栏，且无边框窗口实际已覆盖整块物理显示器（压住任务栏）：
        // 即便带有 WS_MAXIMIZE (IsZoomed)（如 LOL/部分 DirectX 无边框全屏游戏），亦属真全屏。
        return true;
    }

    // 无可见任务栏（任务栏自动隐藏使 rcWork ≈ rcMonitor）时：
    // 无 WS_CAPTION 的常规桌面应用（PhotoCraft、Electron/WPF/Avalonia）最大化后也会铺满屏幕，
    // 非 D3D 独占态下保留判非全屏契约（已知游戏仍由 classifyWindowScene 的游戏识别兜底）。
    if (isZoomed && !d3dExclusive) {
        return false;
    }

    return true;
}

bool WinUtils::isWindowFullscreen(HWND hwnd) {
    if (!hwnd || !IsWindow(hwnd)) return false;
    HWND root = GetAncestor(hwnd, GA_ROOT);
    if (root) hwnd = root;

    // 排除桌面、Shell 窗口、隐藏窗口、最小化窗口与鼠标穿透层
    if (hwnd == GetDesktopWindow() || hwnd == GetShellWindow() ||
        !IsWindowVisible(hwnd) || IsIconic(hwnd)) {
        return false;
    }
    const LONG exStyle = GetWindowLongW(hwnd, GWL_EXSTYLE);
    if ((exStyle & (WS_EX_LAYERED | WS_EX_TRANSPARENT)) == (WS_EX_LAYERED | WS_EX_TRANSPARENT)) {
        return false;
    }

    std::wstring className = getWindowClassName(hwnd);
    if (className == L"Progman" || className == L"WorkerW" ||
        className == L"Shell_TrayWnd" || className == L"Shell_SecondaryTrayWnd") {
        return false;
    }

    // 获取窗口所在的显示器
    HMONITOR hMon = MonitorFromWindow(hwnd, MONITOR_DEFAULTTONULL);
    if (!hMon) return false;

    MONITORINFO mi{};
    mi.cbSize = sizeof(MONITORINFO);
    if (!GetMonitorInfoW(hMon, &mi)) return false;

    // 允许 4px 容差，兼容 125%/150%/175% DPI 缩放舍入误差与 1px Focus Assist 避让缩进
    constexpr LONG kFullscreenTolerancePx = 4;

    auto isRunningD3dExclusiveFullscreen = []() noexcept -> bool {
        QUERY_USER_NOTIFICATION_STATE quns = QUNS_NOT_PRESENT;
        return SUCCEEDED(SHQueryUserNotificationState(&quns)) &&
               quns == QUNS_RUNNING_D3D_FULL_SCREEN;
    };

    // 若具有标准标题栏（WS_CAPTION），常规最大化窗口 (IsZoomed) 非全屏；
    // 但部分 DXGI / SDL2 全屏游戏保留了 WS_CAPTION 样式位且未处于最大化状态，其客户区覆盖整个物理显示器
    LONG style = GetWindowLongW(hwnd, GWL_STYLE);
    if ((style & WS_CAPTION) == WS_CAPTION) {
        if (IsZoomed(hwnd)) {
            return false;
        }
        RECT rcClient{};
        if (!GetClientRect(hwnd, &rcClient)) return false;
        POINT ptTopLeft{rcClient.left, rcClient.top};
        POINT ptBottomRight{rcClient.right, rcClient.bottom};
        if (!ClientToScreen(hwnd, &ptTopLeft) || !ClientToScreen(hwnd, &ptBottomRight)) {
            return false;
        }
        return (ptTopLeft.x <= mi.rcMonitor.left + kFullscreenTolerancePx &&
                ptTopLeft.y <= mi.rcMonitor.top + kFullscreenTolerancePx &&
                ptBottomRight.x >= mi.rcMonitor.right - kFullscreenTolerancePx &&
                ptBottomRight.y >= mi.rcMonitor.bottom - kFullscreenTolerancePx);
    }

    RECT rcWindow{};
    if (!GetWindowRect(hwnd, &rcWindow)) return false;

    return evaluateBorderlessFullscreenGeometry(
        rcWindow,
        mi.rcMonitor,
        mi.rcWork,
        IsZoomed(hwnd) != FALSE,
        isRunningD3dExclusiveFullscreen(),
        kFullscreenTolerancePx);
}

namespace {

std::atomic<int> g_fullscreenPolicyMode{static_cast<int>(FullscreenPolicyMode::Smart)};

inline bool classNameStartsWith(std::wstring_view cls, std::wstring_view prefix) noexcept {
    return cls.size() >= prefix.size() && cls.substr(0, prefix.size()) == prefix;
}

inline bool isTabbedBrowserClassName(std::wstring_view cls) noexcept {
    return classNameStartsWith(cls, L"Chrome_WidgetWin") ||
           cls == L"MozillaWindowClass" ||
           cls == L"CabinetWClass";
}

inline bool isWebBrowserClassName(std::wstring_view cls) noexcept {
    return classNameStartsWith(cls, L"Chrome_WidgetWin") ||
           cls == L"MozillaWindowClass";
}

inline bool isTools3000UiClassName(std::wstring_view cls) noexcept {
    constexpr std::wstring_view kPrefix = L"Tools3000_";
    return cls.size() >= kPrefix.size() && cls.substr(0, kPrefix.size()) == kPrefix;
}

inline wchar_t asciiLowerWide(wchar_t ch) noexcept {
    if (ch >= L'A' && ch <= L'Z') return static_cast<wchar_t>(ch - L'A' + L'a');
    return ch;
}

inline char asciiLowerChar(char ch) noexcept {
    if (ch >= 'A' && ch <= 'Z') return static_cast<char>(ch - 'A' + 'a');
    return ch;
}

inline bool equalsIgnoreCaseAscii(std::wstring_view a, std::wstring_view b) noexcept {
    if (a.size() != b.size()) return false;
    for (size_t i = 0; i < a.size(); ++i) {
        if (asciiLowerWide(a[i]) != asciiLowerWide(b[i])) return false;
    }
    return true;
}

inline bool equalsIgnoreCaseAscii(std::string_view a, std::string_view b) noexcept {
    if (a.size() != b.size()) return false;
    for (size_t i = 0; i < a.size(); ++i) {
        if (asciiLowerChar(a[i]) != asciiLowerChar(b[i])) return false;
    }
    return true;
}

inline std::wstring_view extractFileNameView(std::wstring_view pathOrName) noexcept {
    size_t pos = pathOrName.find_last_of(L"\\/");
    return (pos == std::wstring_view::npos) ? pathOrName : pathOrName.substr(pos + 1);
}

inline bool isWebBrowserProcessName(std::wstring_view procFile) noexcept {
    static constexpr std::wstring_view kBrowsers[] = {
        L"chrome.exe", L"msedge.exe", L"firefox.exe", L"brave.exe",
        L"opera.exe", L"vivaldi.exe", L"arc.exe", L"waterfox.exe",
        L"librewolf.exe", L"zen.exe", L"thorium.exe", L"chromium.exe",
        L"qqbrowser.exe", L"360chrome.exe", L"360se.exe", L"sogouexplorer.exe",
        L"2345explorer.exe", L"liebao.exe", L"maxthon.exe", L"centbrowser.exe",
        L"whale.exe", L"yandex.exe"
    };
    for (const auto& b : kBrowsers) {
        if (equalsIgnoreCaseAscii(procFile, b)) return true;
    }
    return false;
}

inline bool isElectronOrIdeProductivityProcessName(std::wstring_view procFile) noexcept {
    static constexpr std::wstring_view kProductivityApps[] = {
        L"code.exe", L"cursor.exe", L"windsurf.exe", L"devenv.exe",
        L"idea64.exe", L"clion64.exe", L"pycharm64.exe", L"webstorm64.exe",
        L"goland64.exe", L"rider64.exe", L"rustrover64.exe", L"phpstorm64.exe",
        L"datagrip64.exe", L"studio64.exe", L"sublime_text.exe", L"notepad++.exe",
        L"obsidian.exe", L"notion.exe", L"logseq.exe", L"typora.exe",
        L"feishu.exe", L"lark.exe", L"dingtalk.exe", L"wxwork.exe",
        L"wechat.exe", L"weixin.exe", L"qq.exe", L"tim.exe",
        L"slack.exe", L"teams.exe", L"zoom.exe", L"wemeetapp.exe",
        L"winword.exe", L"excel.exe", L"onenote.exe", L"outlook.exe",
        L"wps.exe", L"et.exe", L"photoshop.exe", L"illustrator.exe",
        L"photocraft.exe", L"figma.exe", L"krita.exe", L"gimp-2.10.exe",
        L"affinityphoto2.exe", L"affinitydesigner2.exe", L"clipstudiopaint.exe",
        L"acad.exe", L"blender.exe", L"unity.exe", L"unrealeditor.exe",
        L"ue4editor.exe", L"godot.exe", L"scrcpy.exe", L"explorer.exe", L"tools3000.exe"
    };
    for (const auto& app : kProductivityApps) {
        if (equalsIgnoreCaseAscii(procFile, app)) return true;
    }
    return false;
}

inline constexpr std::wstring_view kCanonicalRemoteProcessesW[] = {
    L"ToDesk.exe",
    L"SunloginClient.exe",
    L"AnyDesk.exe",
    L"RustDesk.exe",
    L"mstsc.exe",
    L"msrdc.exe",
    L"msrdcw.exe",
    L"TeamViewer.exe",
    L"vncviewer.exe",
    L"tv_w32.exe",
    L"parsec.exe",
    L"parsecd.exe",
    L"Splashtop.exe",
    L"UltraViewer_Desktop.exe",
    L"vmware.exe",
    L"vmware-vmx.exe",
    L"vmware-remotemks.exe",
    L"VirtualBoxVM.exe",
    L"vmconnect.exe",
    L"uuremote.exe",
    L"GameViewer.exe",
    L"Moonlight.exe"
};

inline constexpr std::wstring_view kCanonicalRemoteClassesW[] = {
    L"TscShellContainerClass",
    L"TSSHELLWND",
    L"IHWindowClass",
    L"OPContainerClass",
    L"SunloginMain",
    L"SunloginRemote",
    L"ToDesk_Main",
    L"ToDesk_Remote",
    L"anydesk",
    L"RustDesk",
    L"TeamViewer"
};

inline bool isRemoteDesktopOrVmProcessOrClass(std::wstring_view processName,
                                              std::wstring_view className) noexcept {
    const std::wstring_view procFile = extractFileNameView(processName);
    if (!procFile.empty()) {
        for (const auto& rp : kCanonicalRemoteProcessesW) {
            if (equalsIgnoreCaseAscii(procFile, rp)) return true;
        }
    }
    if (!className.empty()) {
        for (const auto& rc : kCanonicalRemoteClassesW) {
            if (equalsIgnoreCaseAscii(className, rc)) return true;
        }
    }
    return false;
}

inline bool isNonGameLauncherOrUtilityProcessName(std::wstring_view procFile,
                                                  bool includeHelperSuffixes = true) noexcept {
    if (isWebBrowserProcessName(procFile) ||
        isElectronOrIdeProductivityProcessName(procFile) ||
        isRemoteDesktopOrVmProcessOrClass(procFile, L"")) {
        return true;
    }
    return game_policy::isNonGameLauncherOrUtilityProcessName(procFile, includeHelperSuffixes);
}

inline bool isKnownGameEngineWindowClass(std::wstring_view cls) noexcept {
    if (cls.empty()) return false;
    if (game_policy::isDedicatedWindowedGameClassName(cls)) {
        return true;
    }
    static constexpr std::wstring_view kGameClasses[] = {
        L"SDL_app", L"GLFW30", L"LWJGL"
    };
    for (const auto& gc : kGameClasses) {
        if (equalsIgnoreCaseAscii(cls, gc)) return true;
    }
    return false;
}

inline bool hasDedicatedGameRuntimeModulesForPid(DWORD pid) noexcept {
    if (pid == 0 || pid == GetCurrentProcessId()) return false;

    struct GameModuleCacheEntry {
        DWORD pid = 0;
        ULONGLONG tickMs = 0;
        bool matched = false;
    };
    static constexpr size_t kCacheCapacity = 32;
    static constexpr ULONGLONG kPositiveTtlMs = 30000;
    static constexpr ULONGLONG kNegativeTtlMs = 4000;

    static std::mutex s_cacheMutex;
    static GameModuleCacheEntry s_cache[kCacheCapacity]{};
    static size_t s_nextSlot = 0;

    const ULONGLONG now = GetTickCount64();
    {
        std::lock_guard<std::mutex> lock(s_cacheMutex);
        for (const auto& entry : s_cache) {
            if (entry.pid == pid && entry.tickMs != 0) {
                const ULONGLONG ttl = entry.matched ? kPositiveTtlMs : kNegativeTtlMs;
                if (now >= entry.tickMs && (now - entry.tickMs) < ttl) {
                    return entry.matched;
                }
                break;
            }
        }
    }

    // TH32CS_SNAPMODULE32 对 64 位宿主透视 32 位老游戏（如《英雄无敌3》/红警2/星际1）的 ddraw.dll/dinput.dll 至关重要
    bool found = false;
    HANDLE snap = CreateToolhelp32Snapshot(TH32CS_SNAPMODULE | TH32CS_SNAPMODULE32, pid);
    if (snap != INVALID_HANDLE_VALUE) {
        struct SnapshotGuard {
            HANDLE h;
            ~SnapshotGuard() { if (h != INVALID_HANDLE_VALUE) CloseHandle(h); }
        } guard{snap};

        MODULEENTRY32W me{};
        me.dwSize = sizeof(me);
        if (Module32FirstW(snap, &me)) {
            do {
                if (game_policy::isDedicatedGameRuntimeModuleName(me.szModule)) {
                    found = true;
                    break;
                }
            } while (Module32NextW(snap, &me));
        }
    }

    {
        std::lock_guard<std::mutex> lock(s_cacheMutex);
        for (auto& entry : s_cache) {
            if (entry.pid == pid) {
                entry.tickMs = now;
                entry.matched = found;
                return found;
            }
        }
        s_cache[s_nextSlot] = GameModuleCacheEntry{pid, now, found};
        s_nextSlot = (s_nextSlot + 1) % kCacheCapacity;
    }
    return found;
}

inline bool isForegroundWindowWithCursorClipped(HWND hwnd) noexcept {
    if (!hwnd || GetForegroundWindow() != hwnd) return false;
    RECT clipRc{};
    RECT winRc{};
    if (!GetClipCursor(&clipRc) || !GetWindowRect(hwnd, &winRc)) return false;
    RECT deskRc{};
    deskRc.left = GetSystemMetrics(SM_XVIRTUALSCREEN);
    deskRc.top = GetSystemMetrics(SM_YVIRTUALSCREEN);
    deskRc.right = deskRc.left + GetSystemMetrics(SM_CXVIRTUALSCREEN);
    deskRc.bottom = deskRc.top + GetSystemMetrics(SM_CYVIRTUALSCREEN);
    return game_policy::isCursorClippedInsideWindow(clipRc, deskRc, winRc);
}

struct GameMatchResult {
    bool isGame = false;
    const char* reason = "none";
};

struct SceneMatchResult {
    FullscreenScene scene = FullscreenScene::None;
    const char* reason = "none";
};

/// 静态已知游戏特征匹配 SSOT（返回布尔结果及纯 ASCII 诊断命中原因，绝不误判平台启动器/商城/CEF 辅助进程）
inline GameMatchResult matchKnownGameProcessOrClassWithReason(std::wstring_view processName,
                                                              std::wstring_view className,
                                                              std::wstring_view exePath) noexcept {
    if (isTools3000UiClassName(className) ||
        className == L"Progman" || className == L"WorkerW" ||
        className == L"Shell_TrayWnd" || className == L"Shell_SecondaryTrayWnd" ||
        className == L"CabinetWClass" || className == L"ExploreWClass") {
        return {false, "system_shell"};
    }

    if (WinUtils::isPresentationProcessOrClass(processName, className)) {
        return {false, "presentation"};
    }

    if (WinUtils::isMediaPlayerProcessOrClass(processName, className) ||
        isRemoteDesktopOrVmProcessOrClass(processName, className)) {
        return {false, "media_or_remote"};
    }

    const std::wstring_view procFile = extractFileNameView(
        !processName.empty() ? processName : exePath);

    if (!procFile.empty()) {
        // 先拦截显式枚举的非游戏进程（浏览器/IDE/远控/平台启动器/Overlay），避免 *-win64-shipping.exe 误命中
        if (isNonGameLauncherOrUtilityProcessName(procFile, /*includeHelperSuffixes=*/false)) {
            return {false, "launcher_or_utility"};
        }
        if (game_policy::isExplicitGameProcessName(procFile)) {
            return {true, "explicit_game_proc"};
        }
        if (game_policy::isLauncherOrHelperSuffixProcessName(procFile)) {
            return {false, "launcher_or_utility"};
        }
    }

    if (game_policy::isNonGameLauncherDirectoryPath(exePath)) {
        return {false, "launcher_directory"};
    }

    if (isKnownGameEngineWindowClass(className)) {
        return {true, "game_window_class"};
    }

    if (game_policy::isGameLibraryExecutablePath(exePath)) {
        return {true, "game_library_path"};
    }

    return {false, "none"};
}

/// 统一运行时游戏判定 SSOT（同时覆盖全屏兜底与窗口化游戏，严守非生产力/浏览器/播放器/远控/平台启动器护栏）
inline GameMatchResult detectRuntimeGameWindowWithReason(HWND hwnd,
                                                         std::wstring_view procFile,
                                                         std::wstring_view className,
                                                         std::wstring_view procPath,
                                                         DWORD pid,
                                                         bool isFullscreen) noexcept {
    if (isTools3000UiClassName(className) ||
        className == L"Progman" || className == L"WorkerW" ||
        className == L"Shell_TrayWnd" || className == L"Shell_SecondaryTrayWnd" ||
        className == L"CabinetWClass" || className == L"ExploreWClass") {
        return {false, "system_shell"};
    }
    if (WinUtils::isPresentationProcessOrClass(procFile, className)) {
        return {false, "presentation"};
    }
    if (WinUtils::isMediaPlayerProcessOrClass(procFile, className) ||
        isRemoteDesktopOrVmProcessOrClass(procFile, className)) {
        return {false, "media_or_remote"};
    }
    if (WinUtils::isProductivityToolkitClassName(className)) {
        return {false, "productivity_class"};
    }
    if (!procFile.empty() && isNonGameLauncherOrUtilityProcessName(procFile, /*includeHelperSuffixes=*/true)) {
        return {false, "launcher_or_utility"};
    }

    const bool isExplicitGame = !procFile.empty() && game_policy::isExplicitGameProcessName(procFile);
    if (!isExplicitGame && game_policy::isNonGameLauncherDirectoryPath(procPath)) {
        return {false, "launcher_directory"};
    }

    if (!isFullscreen) {
        RECT rcClient{};
        if (!GetClientRect(hwnd, &rcClient)) {
            return {false, "none"};
        }
        const int w = rcClient.right - rcClient.left;
        const int h = rcClient.bottom - rcClient.top;
        if (w < 640 || h < 480) {
            return {false, "window_too_small"};
        }
    }

    if (isExplicitGame) {
        return {true, "explicit_game_proc"};
    }
    if (game_policy::isGameLibraryExecutablePath(procPath)) {
        return {true, "game_library_path"};
    }
    if (game_policy::isDedicatedWindowedGameClassName(className)) {
        return {true, "game_window_class"};
    }
    if (hasDedicatedGameRuntimeModulesForPid(pid)) {
        return {true, "game_runtime_module"};
    }
    if (isForegroundWindowWithCursorClipped(hwnd)) {
        return {true, "cursor_clipped"};
    }
    return {false, "none"};
}

/// 纯函数全屏场景分类 SSOT（同时返回场景枚举与命中规则名）
inline SceneMatchResult classifyFullscreenSceneWithReason(bool isFullscreen,
                                                          std::wstring_view processName,
                                                          std::wstring_view className,
                                                          std::wstring_view exePath) noexcept {
    if (!isFullscreen) {
        return {FullscreenScene::None, "not_fullscreen"};
    }

    // 1. Tools3000 自身界面、桌面背景、任务栏与资源管理器全屏：归为生产力场景，绝不屏蔽热键与截图
    if (isTools3000UiClassName(className) ||
        className == L"Progman" || className == L"WorkerW" ||
        className == L"Shell_TrayWnd" || className == L"Shell_SecondaryTrayWnd" ||
        className == L"CabinetWClass" || className == L"ExploreWClass") {
        return {FullscreenScene::Productivity, "system_shell"};
    }

    const std::wstring_view procFile = extractFileNameView(
        !processName.empty() ? processName : exePath);

    // 1.5. 幻灯片 / PPT 全屏演示软件（PowerPoint / WPS 演示 / LibreOffice Impress 等）：
    //      按键回显、鼠标聚光灯、截图、录屏与全局快捷键在 PPT 演示时属于刚需，绝不可被全屏免打扰屏蔽，
    //      仅默认避让鼠标手势以保护 PPT 放映原生右键翻页/激光笔菜单。
    if (WinUtils::isPresentationProcessOrClass(procFile, className)) {
        return {FullscreenScene::Presentation, "presentation"};
    }

    // 2. 专用影音播放器与远程桌面/虚拟机全屏会话
    //    (PotPlayer / VLC / MPV / Bilibili / MSTSC / ToDesk / 向日葵 / VMware 等)
    if (WinUtils::isMediaPlayerProcessOrClass(procFile, className) ||
        isRemoteDesktopOrVmProcessOrClass(procFile, className)) {
        return {FullscreenScene::MediaOrBrowser, "media_or_remote"};
    }

    // 3. 已知游戏进程、游戏引擎窗口类名 (SDL_app / Valve001 / UnityWndClass / UnrealWindow) 或严格游戏库目录
    const GameMatchResult gameMatch = matchKnownGameProcessOrClassWithReason(procFile, className, exePath);
    if (gameMatch.isGame) {
        return {FullscreenScene::Game, gameMatch.reason};
    }

    // 4. 生产力 IDE / 办公协作客户端 (VS Code / Cursor / Visual Studio / JetBrains / 微信 / 飞书 / scrcpy 等)
    if (!procFile.empty() && isElectronOrIdeProductivityProcessName(procFile)) {
        return {FullscreenScene::Productivity, "productivity_app"};
    }

    // 5. 网页浏览器全屏 (Chrome / Edge / Firefox / Brave 等观看网页全屏电影或 F11 全屏浏览)
    if ((!procFile.empty() && isWebBrowserProcessName(procFile)) ||
        (procFile.empty() && isWebBrowserClassName(className))) {
        return {FullscreenScene::MediaOrBrowser, "web_browser"};
    }

    // 6. 明确的非游戏平台启动器 / 商城 / CEF 辅助进程或其专属安装目录
    if (!procFile.empty() && game_policy::isNonGameLauncherOrUtilityProcessName(procFile, /*includeHelperSuffixes=*/true)) {
        return {FullscreenScene::Productivity, "launcher_or_utility"};
    }
    if (game_policy::isNonGameLauncherDirectoryPath(exePath)) {
        return {FullscreenScene::Productivity, "launcher_directory"};
    }

    // 7. 其它生产力工具类框架窗口 (Qt / CEF / UWP ApplicationFrameWindow 等)
    if (WinUtils::isProductivityToolkitClassName(className)) {
        return {FullscreenScene::Productivity, "productivity_class"};
    }

    // 8. 精准收敛原则（对齐 shouldSuspendWindowKitForContext）：
    //    未知进程/未知类名的普通无边框最大化或全屏桌面软件（如 PhotoCraft、自绘设计/效率软件）
    //    不再一刀切兜底归类为 Game，避免粗暴卸载剪贴板与全部全局热键；
    //    仅在真实句柄态命中已知游戏、游戏引擎或内核 QUNS_RUNNING_D3D_FULL_SCREEN 时才归为 Game。
    return {FullscreenScene::Productivity, "unknown_fullscreen_app"};
}

struct LastWindowSceneCache {
    std::mutex mutex;
    HWND hwnd = nullptr;
    ULONGLONG tickMs = 0;
    FullscreenSceneDiagnostics diagnostics{};
};

LastWindowSceneCache& lastWindowSceneCache() {
    static LastWindowSceneCache s_cache;
    return s_cache;
}

FullscreenSceneDiagnostics diagnoseWindowSceneInternal(HWND hwnd, bool updateLastCache) {
    FullscreenSceneDiagnostics diag{};
    if (!hwnd || !IsWindow(hwnd)) {
        return diag;
    }
    HWND root = GetAncestor(hwnd, GA_ROOT);
    if (root) hwnd = root;

    if (hwnd == GetDesktopWindow() || hwnd == GetShellWindow() ||
        !IsWindowVisible(hwnd) || IsIconic(hwnd)) {
        return diag;
    }

    const std::wstring className = WinUtils::getWindowClassName(hwnd);
    diag.className = WinUtils::wstringToUtf8(className);
    if (className == L"Progman" || className == L"WorkerW" ||
        className == L"Shell_TrayWnd" || className == L"Shell_SecondaryTrayWnd" ||
        isTools3000UiClassName(className)) {
        diag.reason = "system_shell";
        return diag;
    }

    DWORD pid = 0;
    GetWindowThreadProcessId(hwnd, &pid);
    const std::wstring procPath = WinUtils::processPathFromPid(pid);
    const std::wstring procName = !procPath.empty()
        ? WinUtils::extractProcessFileNameFromPath(procPath)
        : WinUtils::processNameFromPid(pid);
    const std::wstring_view procFile = extractFileNameView(
        !procName.empty() ? std::wstring_view(procName) : std::wstring_view(procPath));
    diag.processName = WinUtils::wstringToUtf8(std::wstring(procFile));

    if (WinUtils::isWindowFullscreen(hwnd)) {
        diag.isFullscreen = true;
        const SceneMatchResult matched = classifyFullscreenSceneWithReason(true, procName, className, procPath);
        diag.scene = matched.scene;
        diag.reason = matched.reason;

        if (diag.scene == FullscreenScene::Productivity) {
            const bool isExplicitGame = !procFile.empty() && game_policy::isExplicitGameProcessName(procFile);
            const bool knownStrictNonGame =
                isTools3000UiClassName(className) ||
                WinUtils::isProductivityToolkitClassName(className) ||
                (!procFile.empty() && isNonGameLauncherOrUtilityProcessName(procFile, /*includeHelperSuffixes=*/false)) ||
                (!isExplicitGame && game_policy::isNonGameLauncherDirectoryPath(procPath));
            if (!knownStrictNonGame) {
                QUERY_USER_NOTIFICATION_STATE quns = QUNS_NOT_PRESENT;
                if (SUCCEEDED(SHQueryUserNotificationState(&quns)) &&
                    quns == QUNS_RUNNING_D3D_FULL_SCREEN) {
                    diag.scene = FullscreenScene::Game;
                    diag.reason = "d3d_exclusive_fullscreen";
                } else {
                    const GameMatchResult runtimeMatch =
                        detectRuntimeGameWindowWithReason(hwnd, procFile, className, procPath, pid, true);
                    if (runtimeMatch.isGame) {
                        diag.scene = FullscreenScene::Game;
                        diag.reason = runtimeMatch.reason;
                    }
                }
            }
        }
    } else {
        // 针对明确已知的大型/经典游戏进程、严格游戏库目录、专属游戏引擎窗口类、
        // 进程已加载游戏专属运行时模块（ddraw/dinput/xinput/mss32/bink/steam_api/unityplayer 等）或光标被窗口囚禁的窗口化游戏，
        // 只要客户区尺寸 >= 640x480 即识别为 Game 场景：自动 0ms 避让鼠标手势，并由 HotkeyManager 按 BareSingleKeysOnly
        // 仅挂起非豁免裸单键/双击修饰键（保留全部带修饰键组合热键及用户/策略豁免热键）。
        const GameMatchResult runtimeMatch =
            detectRuntimeGameWindowWithReason(hwnd, procFile, className, procPath, pid, false);
        if (runtimeMatch.isGame) {
            diag.scene = FullscreenScene::Game;
            diag.reason = runtimeMatch.reason;
        } else {
            diag.scene = FullscreenScene::None;
            diag.reason = runtimeMatch.reason;
        }
    }

    if (updateLastCache) {
        auto& cache = lastWindowSceneCache();
        std::lock_guard<std::mutex> lock(cache.mutex);
        cache.hwnd = hwnd;
        cache.tickMs = GetTickCount64();
        cache.diagnostics = diag;
    }
    return diag;
}

} // namespace

bool WinUtils::isProductivityToolkitClassName(std::wstring_view cls) noexcept {
    if (isTabbedBrowserClassName(cls) || isTools3000UiClassName(cls)) return true;
    if (cls == L"OrpheusBrowserHost" || cls == L"CefBrowserWindow" ||
        cls == L"ApplicationFrameWindow") {
        return true;
    }
    return classNameStartsWith(cls, L"Qt");
}

bool WinUtils::shouldBypassFullscreenInteractions(bool isFullscreen, const wchar_t* cls) noexcept {
    return isFullscreen && !isProductivityToolkitClassName(cls ? cls : L"");
}

bool WinUtils::shouldBypassFullscreenInteractions(bool isFullscreen, std::wstring_view cls) noexcept {
    return isFullscreen && !isProductivityToolkitClassName(cls);
}

bool WinUtils::shouldBypassFullscreenInteractions(bool isFullscreen, const std::wstring& cls) noexcept {
    return isFullscreen && !isProductivityToolkitClassName(cls);
}

bool WinUtils::shouldBypassFullscreenInteractions(bool isFullscreen, bool isProductivityClass) noexcept {
    return isFullscreen && !isProductivityClass;
}

bool WinUtils::shouldBypassFullscreenInteractions(HWND hwnd) {
    if (!hwnd || !isWindowFullscreen(hwnd)) {
        return false;
    }
    const std::wstring classWide = getWindowClassName(hwnd);
    return shouldBypassFullscreenInteractions(true, classWide);
}

FullscreenPolicyMode WinUtils::parseFullscreenPolicyMode(std::string_view modeStr) noexcept {
    if (equalsIgnoreCaseAscii(modeStr, "strict_all") ||
        equalsIgnoreCaseAscii(modeStr, "strict") ||
        equalsIgnoreCaseAscii(modeStr, "all")) {
        return FullscreenPolicyMode::StrictAll;
    }
    if (equalsIgnoreCaseAscii(modeStr, "gesture_only") ||
        equalsIgnoreCaseAscii(modeStr, "gesture")) {
        return FullscreenPolicyMode::GestureOnly;
    }
    if (equalsIgnoreCaseAscii(modeStr, "off") ||
        equalsIgnoreCaseAscii(modeStr, "disabled") ||
        equalsIgnoreCaseAscii(modeStr, "none") ||
        equalsIgnoreCaseAscii(modeStr, "false")) {
        return FullscreenPolicyMode::Off;
    }
    return FullscreenPolicyMode::Smart;
}

const char* WinUtils::fullscreenPolicyModeToString(FullscreenPolicyMode mode) noexcept {
    switch (mode) {
        case FullscreenPolicyMode::StrictAll:   return "strict_all";
        case FullscreenPolicyMode::GestureOnly: return "gesture_only";
        case FullscreenPolicyMode::Off:         return "off";
        case FullscreenPolicyMode::Smart:
        default:                                return "smart";
    }
}

void WinUtils::setFullscreenPolicyMode(FullscreenPolicyMode mode) noexcept {
    g_fullscreenPolicyMode.store(static_cast<int>(mode), std::memory_order_release);
}

FullscreenPolicyMode WinUtils::getFullscreenPolicyMode() noexcept {
    return static_cast<FullscreenPolicyMode>(g_fullscreenPolicyMode.load(std::memory_order_acquire));
}

std::vector<std::string> WinUtils::defaultRemoteTargetProcesses() {
    std::vector<std::string> out;
    out.reserve(std::size(kCanonicalRemoteProcessesW));
    for (const auto& w : kCanonicalRemoteProcessesW) {
        out.push_back(wstringToUtf8(std::wstring(w)));
    }
    return out;
}

std::vector<std::string> WinUtils::defaultRemoteTargetClasses() {
    std::vector<std::string> out;
    out.reserve(std::size(kCanonicalRemoteClassesW));
    for (const auto& w : kCanonicalRemoteClassesW) {
        out.push_back(wstringToUtf8(std::wstring(w)));
    }
    return out;
}

bool WinUtils::isDefaultRemoteDesktopOrVmProcessOrClass(std::wstring_view processName,
                                                        std::wstring_view className) noexcept {
    return isRemoteDesktopOrVmProcessOrClass(processName, className);
}

bool WinUtils::isMediaPlayerProcessOrClass(std::wstring_view processName,
                                           std::wstring_view className) noexcept {
    const std::wstring_view procFile = extractFileNameView(processName);
    if (!procFile.empty()) {
        static constexpr std::wstring_view kMediaProcesses[] = {
            L"potplayermini64.exe", L"potplayermini.exe", L"potplayer64.exe", L"potplayer.exe",
            L"vlc.exe", L"mpv.exe", L"mpvnet.exe", L"ffplay.exe",
            L"mpc-hc.exe", L"mpc-hc64.exe", L"mpc-be.exe", L"mpc-be64.exe",
            L"kmplayer.exe", L"kmplayer64.exe", L"smplayer.exe", L"gom.exe", L"gom64.exe",
            L"wmplayer.exe", L"microsoft.media.player.exe", L"video.ui.exe",
            L"bilibili.exe", L"qiyiclient.exe", L"qqlive.exe", L"youkudesktop.exe",
            L"douyin.exe", L"baofeng.exe", L"xmp.exe", L"qqplayer.exe",
            L"kodi.exe", L"plex.exe", L"plexhtpc.exe", L"jellyfinmediaplayer.exe", L"embytheater.exe",
            L"cloudmusic.exe", L"qqmusic.exe", L"kugou.exe", L"kuwomusic.exe",
            L"spotify.exe", L"foobar2000.exe", L"aimp.exe", L"musicbee.exe"
        };
        for (const auto& mp : kMediaProcesses) {
            if (equalsIgnoreCaseAscii(procFile, mp)) return true;
        }
    }

    if (!className.empty()) {
        static constexpr std::wstring_view kMediaClasses[] = {
            L"PotPlayer", L"PotPlayer64", L"MediaPlayerClassicW",
            L"mpv", L"VLC DirectX", L"WMPlayerApp"
        };
        for (const auto& mc : kMediaClasses) {
            if (equalsIgnoreCaseAscii(className, mc)) return true;
        }
    }
    return false;
}

bool WinUtils::isPresentationProcessOrClass(std::wstring_view processName,
                                            std::wstring_view className) noexcept {
    if (!className.empty()) {
        // PowerPoint 全屏放映窗口类名 (screenClass) 与演示者视图 / WPS 演示全屏放映窗
        static constexpr std::wstring_view kPresentationClasses[] = {
            L"screenClass",
            L"PPTFrameClass",
            L"PP10FrameClass",
            L"PP11FrameClass",
            L"PP12FrameClass",
            L"WppSlideShow",
            L"KWppSlideShowWindow",
            L"SALFRAME" // LibreOffice Impress 全屏放映
        };
        for (const auto& pc : kPresentationClasses) {
            if (equalsIgnoreCaseAscii(className, pc)) return true;
        }
    }

    const std::wstring_view procFile = extractFileNameView(processName);
    if (!procFile.empty()) {
        static constexpr std::wstring_view kPresentationProcesses[] = {
            L"powerpnt.exe",
            L"wpp.exe",
            L"soffice.bin",
            L"simpress.exe",
            L"focusky.exe",
            L"prezi.exe"
        };
        for (const auto& pp : kPresentationProcesses) {
            if (equalsIgnoreCaseAscii(procFile, pp)) return true;
        }
    }
    return false;
}

const char* WinUtils::fullscreenSceneToString(FullscreenScene scene) noexcept {
    switch (scene) {
        case FullscreenScene::Productivity:   return "Productivity";
        case FullscreenScene::MediaOrBrowser: return "MediaOrBrowser";
        case FullscreenScene::Game:           return "Game";
        case FullscreenScene::Presentation:   return "Presentation";
        case FullscreenScene::None:
        default:                              return "None";
    }
}

bool WinUtils::isKnownGameProcessOrClass(std::wstring_view processName,
                                         std::wstring_view className,
                                         std::wstring_view exePath) noexcept {
    return matchKnownGameProcessOrClassWithReason(processName, className, exePath).isGame;
}

FullscreenScene WinUtils::classifyFullscreenScene(bool isFullscreen,
                                                  std::wstring_view processName,
                                                  std::wstring_view className,
                                                  std::wstring_view exePath) noexcept {
    return classifyFullscreenSceneWithReason(isFullscreen, processName, className, exePath).scene;
}

FullscreenSceneDiagnostics WinUtils::diagnoseFullscreenScene(bool isFullscreen,
                                                             std::wstring_view processName,
                                                             std::wstring_view className,
                                                             std::wstring_view exePath) {
    const SceneMatchResult matched = classifyFullscreenSceneWithReason(isFullscreen, processName, className, exePath);
    const std::wstring_view procFile = extractFileNameView(
        !processName.empty() ? processName : exePath);

    FullscreenSceneDiagnostics diag{};
    diag.scene = matched.scene;
    diag.isFullscreen = isFullscreen;
    diag.reason = matched.reason;
    diag.processName = wstringToUtf8(std::wstring(procFile));
    diag.className = wstringToUtf8(std::wstring(className));
    return diag;
}

FullscreenScene WinUtils::classifyWindowScene(HWND hwnd) {
    return diagnoseWindowSceneInternal(hwnd, /*updateLastCache=*/true).scene;
}

FullscreenSceneDiagnostics WinUtils::diagnoseWindowScene(HWND hwnd) {
    return diagnoseWindowSceneInternal(hwnd, /*updateLastCache=*/true);
}

FullscreenSceneDiagnostics WinUtils::getLastWindowSceneDiagnostics(HWND expectedHwnd,
                                                                   uint64_t maxAgeMs) {
    auto& cache = lastWindowSceneCache();
    std::lock_guard<std::mutex> lock(cache.mutex);
    if (!cache.hwnd || cache.tickMs == 0) {
        return {};
    }
    if (expectedHwnd != nullptr) {
        HWND root = GetAncestor(expectedHwnd, GA_ROOT);
        if (root) expectedHwnd = root;
        if (cache.hwnd != expectedHwnd) {
            return {};
        }
    }
    const ULONGLONG now = GetTickCount64();
    if (now < cache.tickMs || (now - cache.tickMs) > maxAgeMs) {
        return {};
    }
    return cache.diagnostics;
}

bool WinUtils::shouldSuspendHotkeysForScene(FullscreenScene scene, FullscreenPolicyMode mode) noexcept {
    switch (mode) {
        case FullscreenPolicyMode::Off:
        case FullscreenPolicyMode::GestureOnly:
            return false;
        case FullscreenPolicyMode::StrictAll:
            return scene == FullscreenScene::Game || scene == FullscreenScene::MediaOrBrowser;
        case FullscreenPolicyMode::Smart:
        default:
            // 智能模式：游戏内卸下 F1 等全局快捷键；全屏看电影/视频时保留截图、录屏、OCR 等快捷键可用
            return scene == FullscreenScene::Game;
    }
}

bool WinUtils::shouldSuspendGesturesForScene(FullscreenScene scene,
                                             FullscreenPolicyMode mode,
                                             std::wstring_view className) noexcept {
    if (mode == FullscreenPolicyMode::Off) {
        return false;
    }
    if (scene == FullscreenScene::Game) {
        return true;
    }
    if (scene == FullscreenScene::Presentation) {
        // PPT/幻灯片全屏演示时默认避让鼠标手势，保护原生右键翻页/激光笔菜单（Off 模式下不避让）
        return true;
    }
    if (scene == FullscreenScene::MediaOrBrowser) {
        if (mode == FullscreenPolicyMode::StrictAll) {
            return true;
        }
        // Smart / GestureOnly 模式下：独立影音播放器全屏停用手势（保留原生右键菜单），浏览器全屏保留网页手势
        return !isTabbedBrowserClassName(className);
    }
    return false;
}

bool WinUtils::shouldBypassCaptureForScene(FullscreenScene scene, FullscreenPolicyMode mode) noexcept {
    switch (mode) {
        case FullscreenPolicyMode::Off:
        case FullscreenPolicyMode::GestureOnly:
            return false;
        case FullscreenPolicyMode::StrictAll:
            return scene == FullscreenScene::Game || scene == FullscreenScene::MediaOrBrowser;
        case FullscreenPolicyMode::Smart:
        default:
            // 智能模式：游戏全屏禁用截图防误触（F1 归还游戏），全屏看电影/视频时允许正常截图与录屏
            return scene == FullscreenScene::Game;
    }
}

bool WinUtils::shouldBypassOverlaysForScene(FullscreenScene scene, FullscreenPolicyMode mode) noexcept {
    if (mode == FullscreenPolicyMode::Off) {
        return false;
    }
    // 无论是打游戏还是全屏看电影，均自动静默屏幕四角触发角、按键回显与鼠标聚光灯水波纹
    return scene == FullscreenScene::Game || scene == FullscreenScene::MediaOrBrowser;
}

bool WinUtils::isWindowGloballyExcluded(HWND hwnd) {
    if (!hwnd || !IsWindow(hwnd)) return false;
    HWND root = GetAncestor(hwnd, GA_ROOT);
    if (root) hwnd = root;
    const auto globalExcluded = HotkeyManager::instance().getGlobalExcludedApps();
    if (globalExcluded.empty()) return false;
    const std::string procName = getProcessNameFromWindow(hwnd);
    if (procName.empty()) return false;
    return HotkeyManager::isProcessExcluded(procName, globalExcluded, {});
}

bool WinUtils::shouldSuspendHotkeysForWindow(HWND hwnd, FullscreenPolicyMode mode) {
    if (mode == FullscreenPolicyMode::Off) return false;
    return shouldSuspendHotkeysForScene(classifyWindowScene(hwnd), mode);
}

bool WinUtils::shouldSuspendWindowKitForContext(bool isFullscreen,
                                                std::wstring_view processName,
                                                std::wstring_view className,
                                                std::wstring_view exePath,
                                                FullscreenPolicyMode mode) noexcept {
    if (mode == FullscreenPolicyMode::Off || mode == FullscreenPolicyMode::GestureOnly) {
        return false;
    }
    if (mode == FullscreenPolicyMode::StrictAll) {
        const FullscreenScene scene = classifyFullscreenScene(isFullscreen, processName, className, exePath);
        return scene == FullscreenScene::Game || scene == FullscreenScene::MediaOrBrowser;
    }
    if (!isFullscreen) {
        return false;
    }
    if (isTools3000UiClassName(className) ||
        className == L"Progman" || className == L"WorkerW" ||
        className == L"Shell_TrayWnd" || className == L"Shell_SecondaryTrayWnd" ||
        className == L"CabinetWClass" || className == L"ExploreWClass") {
        return false;
    }
    const std::wstring_view procFile = extractFileNameView(
        !processName.empty() ? processName : exePath);
    if (isPresentationProcessOrClass(procFile, className) ||
        isMediaPlayerProcessOrClass(procFile, className) ||
        isRemoteDesktopOrVmProcessOrClass(procFile, className)) {
        return false;
    }
    // Smart 模式下仅明确识别的已知游戏进程、游戏引擎类名或游戏库目录触发 WindowKit 全屏静默，
    // 未知无边框全屏应用保留 Alt+Tab 窗口速切可用，避免无辜工具软件误被静音。
    return isKnownGameProcessOrClass(procFile, className, exePath);
}

bool WinUtils::shouldSuspendWindowKitForWindow(HWND hwnd, FullscreenPolicyMode mode) {
    if (isWindowGloballyExcluded(hwnd)) return true;
    if (mode == FullscreenPolicyMode::Off || mode == FullscreenPolicyMode::GestureOnly) {
        return false;
    }
    if (!hwnd || !IsWindow(hwnd)) return false;
    HWND root = GetAncestor(hwnd, GA_ROOT);
    if (root) hwnd = root;

    if (hwnd == GetDesktopWindow() || hwnd == GetShellWindow() ||
        !IsWindowVisible(hwnd) || IsIconic(hwnd)) {
        return false;
    }

    if (mode == FullscreenPolicyMode::StrictAll) {
        return shouldSuspendHotkeysForWindow(hwnd, mode);
    }

    const std::wstring className = getWindowClassName(hwnd);
    if (className == L"Progman" || className == L"WorkerW" ||
        className == L"Shell_TrayWnd" || className == L"Shell_SecondaryTrayWnd" ||
        isTools3000UiClassName(className)) {
        return false;
    }

    DWORD pid = 0;
    GetWindowThreadProcessId(hwnd, &pid);
    const std::wstring procPath = processPathFromPid(pid);
    const std::wstring procName = !procPath.empty()
        ? extractProcessFileNameFromPath(procPath)
        : processNameFromPid(pid);

    if (isWindowFullscreen(hwnd)) {
        if (shouldSuspendWindowKitForContext(true, procName, className, procPath, mode)) {
            return true;
        }
        const std::wstring_view procFileFs = extractFileNameView(
            !procName.empty() ? std::wstring_view(procName) : std::wstring_view(procPath));
        return detectRuntimeGameWindowWithReason(hwnd, procFileFs, className, procPath, pid, true).isGame;
    }

    // 窗口化运行的明确游戏（共享 detectRuntimeGameWindowWithReason 单一事实源，客户区 >= 640x480）同样静默 WindowKit
    const std::wstring_view procFile = extractFileNameView(
        !procName.empty() ? std::wstring_view(procName) : std::wstring_view(procPath));
    return detectRuntimeGameWindowWithReason(hwnd, procFile, className, procPath, pid, false).isGame;
}

bool WinUtils::shouldSuspendGesturesForWindow(HWND hwnd, FullscreenPolicyMode mode) {
    if (isWindowGloballyExcluded(hwnd)) return true;
    if (mode == FullscreenPolicyMode::Off || !hwnd || !IsWindow(hwnd)) return false;
    HWND root = GetAncestor(hwnd, GA_ROOT);
    if (root) hwnd = root;
    const FullscreenScene scene = classifyWindowScene(hwnd);
    const std::wstring className = getWindowClassName(hwnd);
    return shouldSuspendGesturesForScene(scene, mode, className);
}

bool WinUtils::shouldBypassCaptureForWindow(HWND hwnd, FullscreenPolicyMode mode) {
    if (isWindowGloballyExcluded(hwnd)) return true;
    if (mode == FullscreenPolicyMode::Off || mode == FullscreenPolicyMode::GestureOnly) return false;
    // 截图/录屏的「全屏免打扰」仅针对真正的全屏/无边框全屏窗口；
    // 带边框窗口化游戏 (isWindowFullscreen == false) 绝不应阻断截图、录屏或 OCR。
    if (!hwnd || !IsWindow(hwnd) || !isWindowFullscreen(hwnd)) {
        return false;
    }
    return shouldBypassCaptureForScene(classifyWindowScene(hwnd), mode);
}

bool WinUtils::shouldBypassOverlaysForWindow(HWND hwnd, FullscreenPolicyMode mode) {
    if (isWindowGloballyExcluded(hwnd)) return true;
    if (mode == FullscreenPolicyMode::Off) return false;
    return shouldBypassOverlaysForScene(classifyWindowScene(hwnd), mode);
}

bool WinUtils::isSystemTaskbarDark() {
    DWORD data = 0;
    DWORD dataSize = sizeof(data);
    // 读取 Windows 10 (1903+) / Windows 11 系统任务栏主题设置 (0: Dark, 1: Light)
    LONG res = RegGetValueW(
        HKEY_CURRENT_USER,
        L"Software\\Microsoft\\Windows\\CurrentVersion\\Themes\\Personalize",
        L"SystemUsesLightTheme",
        RRF_RT_REG_DWORD,
        nullptr,
        &data,
        &dataSize
    );
    if (res == ERROR_SUCCESS) {
        return (data == 0); // 0 为深色任务栏，1 为浅色任务栏
    }

    // 若不存在，尝试读取应用级主题 AppsUseLightTheme 回退
    res = RegGetValueW(
        HKEY_CURRENT_USER,
        L"Software\\Microsoft\\Windows\\CurrentVersion\\Themes\\Personalize",
        L"AppsUseLightTheme",
        RRF_RT_REG_DWORD,
        nullptr,
        &data,
        &dataSize
    );
    if (res == ERROR_SUCCESS) {
        return (data == 0);
    }

    // 默认回退深色
    return true;
}

bool WinUtils::isSystemDarkMode() {
    DWORD data = 0;
    DWORD dataSize = sizeof(data);
    LONG res = RegGetValueW(
        HKEY_CURRENT_USER,
        L"Software\\Microsoft\\Windows\\CurrentVersion\\Themes\\Personalize",
        L"AppsUseLightTheme",
        RRF_RT_REG_DWORD,
        nullptr,
        &data,
        &dataSize
    );
    if (res == ERROR_SUCCESS) {
        return (data == 0);
    }
    return isSystemTaskbarDark();
}

void WinUtils::applyNativeMenuTheme(std::string_view themeMode) {
    std::string resolvedMode(themeMode);
    if (resolvedMode.empty()) {
        resolvedMode = ConfigManager::instance().get<std::string>("/general/theme", "system");
    }

    // uxtheme.dll undocumented PreferredAppMode enum (Windows 10 1903+ / Windows 11):
    // Default = 0, AllowDark = 1, ForceDark = 2, ForceLight = 3
    int preferredAppMode = 1; // AllowDark
    if (resolvedMode == "dark") {
        preferredAppMode = 2; // ForceDark
    } else if (resolvedMode == "light") {
        preferredAppMode = 3; // ForceLight
    }

    using PFN_SetPreferredAppMode = int(WINAPI*)(int);
    using PFN_FlushMenuThemes = void(WINAPI*)();

    static PFN_SetPreferredAppMode s_setPreferredAppMode = nullptr;
    static PFN_FlushMenuThemes s_flushMenuThemes = nullptr;
    static std::once_flag s_uxthemeResolveOnce;
    std::call_once(s_uxthemeResolveOnce, []() {
        HMODULE hUxtheme = LoadLibraryExW(L"uxtheme.dll", nullptr, LOAD_LIBRARY_SEARCH_SYSTEM32);
        if (!hUxtheme) {
            hUxtheme = GetModuleHandleW(L"uxtheme.dll");
        }
        if (hUxtheme) {
            s_setPreferredAppMode = reinterpret_cast<PFN_SetPreferredAppMode>(
                GetProcAddress(hUxtheme, MAKEINTRESOURCEA(135)));
            s_flushMenuThemes = reinterpret_cast<PFN_FlushMenuThemes>(
                GetProcAddress(hUxtheme, MAKEINTRESOURCEA(136)));
        }
    });

    if (s_setPreferredAppMode) {
        s_setPreferredAppMode(preferredAppMode);
    }
    if (s_flushMenuThemes) {
        s_flushMenuThemes();
    }
}

HWND WinUtils::createOverlayHelperOwner(HINSTANCE hInstance, const wchar_t* name) {
    HWND hwnd = CreateWindowExW(
        WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE,
        L"STATIC",
        name ? name : L"Tools3000_OverlayHelperOwner",
        WS_POPUP,
        0, 0, 0, 0,
        nullptr, nullptr, hInstance, nullptr
    );
    if (hwnd) {
        SetPropW(hwnd, L"NonRudeHWND", reinterpret_cast<HANDLE>(TRUE));
    }
    return hwnd;
}

void WinUtils::applyTaskbarSafeOverlayStyle(HWND hwnd, bool excludeFromCapture) {
    if (!hwnd || !IsWindow(hwnd)) return;
    LONG_PTR exStyle = GetWindowLongPtrW(hwnd, GWL_EXSTYLE);
    // Windows 内核规定：WS_EX_TRANSPARENT 必须与 WS_EX_LAYERED 同时置位，才能在跨线程/跨进程命中测试中实现点击与触控穿透。
    // 即便窗口同时启用了 DirectComposition WS_EX_NOREDIRECTIONBITMAP，也必须保留 WS_EX_LAYERED（不调用 UpdateLayeredWindow 即不分配 GDI 重定向位图）。
    const LONG_PTR required =
        WS_EX_LAYERED | WS_EX_TRANSPARENT | WS_EX_TOPMOST | WS_EX_NOACTIVATE | WS_EX_TOOLWINDOW;
    exStyle = (exStyle | required) & ~static_cast<LONG_PTR>(WS_EX_APPWINDOW);
    SetWindowLongPtrW(hwnd, GWL_EXSTYLE, exStyle);

    // 显式标记 NonRudeHWND 属性，阻止 explorer.exe (CRudeAppManager) 将全屏覆盖层误判为全屏独占应用并压低任务栏 Z 序
    SetPropW(hwnd, L"NonRudeHWND", reinterpret_cast<HANDLE>(TRUE));

    const DWM_WINDOW_CORNER_PREFERENCE noCorners = DWMWCP_DONOTROUND;
    DwmSetWindowAttribute(hwnd, DWMWA_WINDOW_CORNER_PREFERENCE,
                          &noCorners, sizeof(noCorners));
    const BOOL disableTransitions = TRUE;
    DwmSetWindowAttribute(hwnd, DWMWA_TRANSITIONS_FORCEDISABLED,
                          &disableTransitions, sizeof(disableTransitions));
    (void)excludeFromCapture;
    allowWindowCapture(hwnd);
}

void WinUtils::applyImmersiveDarkMode(HWND hwnd, bool dark) noexcept {
    if (!hwnd || !IsWindow(hwnd)) return;
    constexpr DWORD kDwmwaUseImmersiveDarkMode = 20;
    constexpr DWORD kDwmwaUseImmersiveDarkModeBefore20H1 = 19;
    const BOOL flag = dark ? TRUE : FALSE;
    if (FAILED(DwmSetWindowAttribute(hwnd, kDwmwaUseImmersiveDarkMode, &flag, sizeof(flag)))) {
        (void)DwmSetWindowAttribute(hwnd, kDwmwaUseImmersiveDarkModeBefore20H1, &flag, sizeof(flag));
    }
}

void WinUtils::applyWin11SystemBackdrop(HWND hwnd, DWORD backdropType) noexcept {
    if (!hwnd || !IsWindow(hwnd) || !isWindows1122H2OrNewer()) return;
    constexpr DWORD kDwmwaSystemBackdropType = 38;
    (void)DwmSetWindowAttribute(hwnd, kDwmwaSystemBackdropType, &backdropType, sizeof(backdropType));
}

bool WinUtils::shouldUseRegionFallbackForRoundedCorners(
    DWORD windowStyle,
    bool isWin11,
    bool dwmCompositionEnabled,
    HRESULT dwmCornerHr) noexcept {
    const bool hasCaptionFrame = (windowStyle & WS_CAPTION) == WS_CAPTION;
    if (hasCaptionFrame && isWin11 && dwmCompositionEnabled && SUCCEEDED(dwmCornerHr)) {
        return false;
    }
    return true;
}

void WinUtils::clearWindowRegionIfSet(HWND hwnd, bool redraw) noexcept {
    if (!hwnd || !IsWindow(hwnd)) return;
    RECT rgnBox{};
    if (GetWindowRgnBox(hwnd, &rgnBox) != ERROR) {
        SetWindowRgn(hwnd, nullptr, redraw ? TRUE : FALSE);
    }
}

bool WinUtils::handleFramelessNonClientMessage(
    HWND hwnd,
    UINT msg,
    WPARAM wParam,
    LPARAM lParam,
    LRESULT& outResult) noexcept {
    (void)wParam;
    (void)lParam;
    if (!hwnd || !IsWindow(hwnd)) return false;

    switch (msg) {
        case WM_NCACTIVATE:
            // 最小化态交由系统默认维护；非最小化态直接返回 TRUE 允许激活/失焦，
            // 彻底阻断 DefWindowProcW 与 UxTheme 在非客户区绘制 Win7/Win98 旧式标题栏。
            if (IsIconic(hwnd)) {
                return false;
            }
            outResult = TRUE;
            return true;
        case WM_NCPAINT: {
            if (IsIconic(hwnd)) {
                return false;
            }
            // 关键 Windows DWM 铁律：当 DWMWA_NCRENDERING_ENABLED 为 TRUE 时（如 Win11 纯硬件圆角态），
            // 若截断 WM_NCPAINT 不交给 DefWindowProcW，内核会判定应用自绘非客户区并永久将 DWM 非客户区渲染
            // 降级关闭（从 1 -> 0），进而触发 uxtheme 强行附加 Win7 Basic 3px 顶角 RGN。
            // 此时 WM_NCCALCSIZE 已将非客户区归零，放行 DefWindowProcW 既零旧标题栏残留又完整保留原生 DWM 阴影；
            // 仅在非 DWM 合成或 Win10/Server RGN 降级态（ncEnabled == FALSE）时拦截返回 0 封死 GDI 旧框。
            BOOL ncEnabled = FALSE;
            if (SUCCEEDED(DwmGetWindowAttribute(
                    hwnd, DWMWA_NCRENDERING_ENABLED, &ncEnabled, sizeof(ncEnabled))) &&
                ncEnabled != FALSE) {
                return false;
            }
            outResult = 0;
            return true;
        }
        case WM_DWMCOMPOSITIONCHANGED: {
            MARGINS margins = {1, 1, 1, 1};
            DwmExtendFrameIntoClientArea(hwnd, &margins);
            outResult = 0;
            return true;
        }
        default:
            return false;
    }
}

void WinUtils::applyUniversalRoundedCorners(HWND hwnd, int width, int height, int radius) {
    if (!hwnd || !IsWindow(hwnd) || width <= 0 || height <= 0) return;

    // radius <= 0 表示显式要求直角态（例如最大化铺满屏幕）：必须主动切换 DWMWCP_DONOTROUND
    // 并清除此前普通态遗留的 SetWindowRgn 区域，防止全屏窗口被旧的小尺寸 HRGN 截断！
    if (radius <= 0) {
        const DWM_WINDOW_CORNER_PREFERENCE noCorners = DWMWCP_DONOTROUND;
        DwmSetWindowAttribute(hwnd, DWMWA_WINDOW_CORNER_PREFERENCE, &noCorners, sizeof(noCorners));
        clearWindowRegionIfSet(hwnd, true);
        return;
    }

    // 1. Windows 11 DWM 硬件级超平滑圆角首选
    const DWM_WINDOW_CORNER_PREFERENCE corner = DWMWCP_ROUND;
    const HRESULT dwmHr = DwmSetWindowAttribute(
        hwnd, DWMWA_WINDOW_CORNER_PREFERENCE, &corner, sizeof(corner));

    BOOL dwmEnabled = FALSE;
    const bool compositionEnabled =
        SUCCEEDED(DwmIsCompositionEnabled(&dwmEnabled)) && (dwmEnabled != FALSE);
    const DWORD style = static_cast<DWORD>(GetWindowLongW(hwnd, GWL_STYLE));

    if (!shouldUseRegionFallbackForRoundedCorners(
            style, isWindows11OrNewer(), compositionEnabled, dwmHr)) {
        // Win11 下带 WS_CAPTION 的标准无边框应用窗口由 DWM 硬件圆角与原生高斯阴影全权托管，
        // 严禁叠加 SetWindowRgn 触发系统降级绘制 Win7/Win98 旧式标题栏。
        clearWindowRegionIfSet(hwnd, false);
        return;
    }

    // 2. Win32 硬件级 RGN 裁剪兜底 (确保在 Win10、Windows Server 2019/2022/2025、RDP 与自定义大圆角浮层下 100% 绝对圆角)
    const HRGN hRgn = CreateRoundRectRgn(0, 0, width + 1, height + 1, radius * 2, radius * 2);
    if (hRgn) {
        const BOOL redraw = ((style & WS_CAPTION) == WS_CAPTION) ? FALSE : TRUE;
        SetWindowRgn(hwnd, hRgn, redraw);
        // SetWindowRgn 成功后系统接管 hRgn 句柄的所有权，无需手动 DeleteObject
    }
}

bool WinUtils::setWindowAppUserModelId(HWND hwnd, const std::wstring& aumid) {
    if (!hwnd || !IsWindow(hwnd) || aumid.empty()) return false;
    IPropertyStore* pps = nullptr;
    HRESULT hr = SHGetPropertyStoreForWindow(hwnd, IID_PPV_ARGS(&pps));
    if (SUCCEEDED(hr) && pps) {
        PROPVARIANT pv;
        InitPropVariantFromString(aumid.c_str(), &pv);
        hr = pps->SetValue(PKEY_AppUserModel_ID, pv);
        if (SUCCEEDED(hr)) {
            pps->Commit();
        }
        PropVariantClear(&pv);
        pps->Release();
        return SUCCEEDED(hr);
    }
    return false;
}

}  // namespace tools3000::core

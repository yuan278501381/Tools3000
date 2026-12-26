// ─────────────────────────────────────────────────────────────────────────────
// VirtualDesktopController.cpp — 多代 Windows 虚拟桌面原生 COM 直切与兜底引擎实现
// ─────────────────────────────────────────────────────────────────────────────

#include "core/utils/VirtualDesktopController.h"
#include "core/config/ConfigManager.h"
#include "core/logger/Logger.h"
#include "core/utils/ReapableThreadSlot.h"
#include "core/utils/WinUtils.h"

#include <dwmapi.h>
#include <objbase.h>
#include <objectarray.h>
#include <servprov.h>
#include <shobjidl.h>
#include <wrl/client.h>

#include <algorithm>
#include <array>
#include <atomic>
#include <chrono>
#include <cstring>
#include <mutex>
#include <string>
#include <string_view>
#include <thread>

using Microsoft::WRL::ComPtr;

namespace tools3000::core {

namespace {

// ── Windows Shell 内部虚拟桌面 COM 精确 GUID 家族表 ──────────────────────────────
// 每个 IID 均严格绑定唯一二进制 vtable 布局；调用路径仅使用跨代稳定的 Slot 3..9
// (GetCount / GetCurrentDesktop / GetDesktops / SwitchDesktop)，绝不触碰 24H2 移位的 Slot 10+。

constexpr CLSID kClsidImmersiveShell = {
    0xC2F03A33, 0x21F5, 0x47FA, {0xB4, 0xBB, 0x15, 0x63, 0x62, 0xA2, 0xF2, 0x39}
};
constexpr CLSID kClsidVirtualDesktopManagerInternal = {
    0xC5E0CDCA, 0x7B6E, 0x41B2, {0x9F, 0xC4, 0xD9, 0x39, 0x75, 0xCC, 0x46, 0x7B}
};

// IVirtualDesktop 接口最小公共前缀（Slot 3: IsViewVisible, Slot 4: GetId — 全代 Win10/Win11 一致）
struct IVirtualDesktopMinimal : public IUnknown {
    virtual HRESULT STDMETHODCALLTYPE IsViewVisible(IUnknown* pView, BOOL* pfVisible) = 0;
    virtual HRESULT STDMETHODCALLTYPE GetId(GUID* pGuid) = 0;
};

// Family A: 无 HMONITOR 参数的 IVirtualDesktopManagerInternal（Win10 1607~22H2 + Win11 22H2/23H2/24H2/25H2/26320+）
struct IVirtualDesktopManagerInternalNoMon : public IUnknown {
    virtual HRESULT STDMETHODCALLTYPE GetCount(UINT* pCount) = 0;
    virtual HRESULT STDMETHODCALLTYPE MoveViewToDesktop(IUnknown* pView, IVirtualDesktopMinimal* pDesktop) = 0;
    virtual HRESULT STDMETHODCALLTYPE CanViewMoveDesktops(IUnknown* pView, BOOL* pfCanMove) = 0;
    virtual HRESULT STDMETHODCALLTYPE GetCurrentDesktop(IVirtualDesktopMinimal** ppDesktop) = 0;
    virtual HRESULT STDMETHODCALLTYPE GetDesktops(IObjectArray** ppDesktops) = 0;
    virtual HRESULT STDMETHODCALLTYPE GetAdjacentDesktop(
        IVirtualDesktopMinimal* pDesktopReference, int uDirection, IVirtualDesktopMinimal** ppAdjacentDesktop) = 0;
    virtual HRESULT STDMETHODCALLTYPE SwitchDesktop(IVirtualDesktopMinimal* pDesktop) = 0;
};

// Family B: 带前导 HMONITOR 参数的 IVirtualDesktopManagerInternal（Win11 21H2 / 早期 22H2, Build 22000~22621.x）
struct IVirtualDesktopManagerInternalWithMon : public IUnknown {
    virtual HRESULT STDMETHODCALLTYPE GetCount(HMONITOR hMon, UINT* pCount) = 0;
    virtual HRESULT STDMETHODCALLTYPE MoveViewToDesktop(IUnknown* pView, IVirtualDesktopMinimal* pDesktop) = 0;
    virtual HRESULT STDMETHODCALLTYPE CanViewMoveDesktops(IUnknown* pView, BOOL* pfCanMove) = 0;
    virtual HRESULT STDMETHODCALLTYPE GetCurrentDesktop(HMONITOR hMon, IVirtualDesktopMinimal** ppDesktop) = 0;
    virtual HRESULT STDMETHODCALLTYPE GetDesktops(HMONITOR hMon, IObjectArray** ppDesktops) = 0;
    virtual HRESULT STDMETHODCALLTYPE GetAdjacentDesktop(
        IVirtualDesktopMinimal* pDesktopReference, int uDirection, IVirtualDesktopMinimal** ppAdjacentDesktop) = 0;
    virtual HRESULT STDMETHODCALLTYPE SwitchDesktop(HMONITOR hMon, IVirtualDesktopMinimal* pDesktop) = 0;
};

constexpr IID kIidDesktopWin11Modern = {
    0x3F07F4BE, 0xB107, 0x441A, {0xAF, 0x0F, 0x39, 0xD8, 0x25, 0x29, 0x07, 0x2C}
};
constexpr IID kIidDesktopWin11Early = {
    0x536D3495, 0xB208, 0x4CC9, {0xAE, 0x26, 0xDE, 0x81, 0x11, 0x27, 0x5B, 0xF8}
};
constexpr IID kIidDesktopWin10 = {
    0xFF72FFDD, 0xBE7E, 0x43FC, {0x9C, 0x03, 0xAD, 0x81, 0x68, 0x1E, 0x88, 0xE4}
};

struct VdmCandidate {
    IID mgrIid;
    IID desktopIid;
    bool takesMonitor;
    const char* tag;
};

constexpr std::array<VdmCandidate, 5> kVdmCandidates = {{
    // Win11 23H2 / 24H2 / 25H2 / Insider 26100~26320+
    {{0x53F5CA0B, 0x158F, 0x4124, {0x90, 0x0C, 0x05, 0x71, 0x58, 0x06, 0x0B, 0x27}},
     kIidDesktopWin11Modern, false, "win11_23h2_24h2"},
    // Win11 22H2 / 23H2 mid-cycle
    {{0xA3175A2D, 0x899C, 0x4A81, {0x97, 0xB9, 0x9F, 0x3E, 0x54, 0x90, 0x49, 0x70}},
     kIidDesktopWin11Modern, false, "win11_22h2_23h2"},
    // Win11 21H2 / early 22H2 (Build 22000~22621 early)
    {{0xB2F925B9, 0x5A0F, 0x4D2E, {0x9F, 0x4D, 0x2B, 0x15, 0x07, 0x59, 0x3C, 0x10}},
     kIidDesktopWin11Early, true, "win11_21h2_mon"},
    // Win10 1809~22H2
    {{0xF31574D6, 0xB682, 0x4CDC, {0xBD, 0x56, 0x18, 0x27, 0x86, 0x0A, 0xBE, 0xC6}},
     kIidDesktopWin10, false, "win10_1809_22h2"},
    // Win10 1607~1803
    {{0xAF8DA486, 0x95BB, 0x4460, {0xB3, 0xB7, 0x6E, 0x7A, 0x6B, 0x29, 0x62, 0xB5}},
     kIidDesktopWin10, false, "win10_legacy"},
}};

struct ComApartmentGuard {
    HRESULT hr = E_FAIL;
    bool owned = false;
    ComApartmentGuard() noexcept {
        hr = CoInitializeEx(nullptr, COINIT_APARTMENTTHREADED | COINIT_DISABLE_OLE1DDE);
        owned = (hr == S_OK || hr == S_FALSE);
    }
    ~ComApartmentGuard() {
        if (owned) {
            CoUninitialize();
        }
    }
    bool usable() const noexcept {
        return owned || hr == RPC_E_CHANGED_MODE;
    }
};

bool isTopLevelWindowHandle(HWND hwnd) noexcept {
    if (!hwnd || !IsWindow(hwnd)) {
        return false;
    }
    if ((GetWindowLongPtrW(hwnd, GWL_STYLE) & WS_CHILD) != 0) {
        return false;
    }
    return GetAncestor(hwnd, GA_ROOT) == hwnd;
}

bool guidEqual(const GUID& a, const GUID& b) noexcept {
    return std::memcmp(&a, &b, sizeof(GUID)) == 0;
}

bool readRegistryGuid16(HKEY root, const wchar_t* subKey, const wchar_t* valueName, GUID& outGuid) noexcept {
    HKEY hk = nullptr;
    if (RegOpenKeyExW(root, subKey, 0, KEY_READ, &hk) != ERROR_SUCCESS) {
        return false;
    }
    DWORD type = 0;
    uint8_t buf[16]{};
    DWORD cb = sizeof(buf);
    const LONG rc = RegQueryValueExW(hk, valueName, nullptr, &type, buf, &cb);
    RegCloseKey(hk);
    if (rc == ERROR_SUCCESS && type == REG_BINARY && cb == sizeof(GUID)) {
        std::memcpy(&outGuid, buf, sizeof(GUID));
        return true;
    }
    return false;
}

enum class ComSwitchOutcome {
    Switched,       ///< COM 直切成功
    BoundaryNoOp,   ///< 明确位于单桌面或非循环边界，合法跳过无需兜底
    Unavailable,    ///< 当前 OS Build 未命中已知 IID 或 COM 失败，需走增强兜底
};

ComSwitchOutcome tryExecuteComSwitchInternal(
    bool probeOnly,
    bool next,
    bool wrapAround,
    int* outDesktopCount = nullptr,
    int* outCurrentIndex = nullptr) noexcept {
    ComApartmentGuard comGuard;

    ComPtr<IServiceProvider> sp;
    HRESULT hr = CoCreateInstance(
        kClsidImmersiveShell, nullptr, CLSCTX_LOCAL_SERVER, IID_PPV_ARGS(sp.GetAddressOf()));
    if (FAILED(hr) || !sp) {
        return ComSwitchOutcome::Unavailable;
    }

    for (const auto& cand : kVdmCandidates) {
        ComPtr<IUnknown> rawMgr;
        hr = sp->QueryService(
            kClsidVirtualDesktopManagerInternal, cand.mgrIid,
            reinterpret_cast<void**>(rawMgr.GetAddressOf()));
        if (FAILED(hr) || !rawMgr) {
            continue;
        }

        ComPtr<IObjectArray> desktops;
        ComPtr<IVirtualDesktopMinimal> currentDesk;
        if (cand.takesMonitor) {
            auto* mgr = reinterpret_cast<IVirtualDesktopManagerInternalWithMon*>(rawMgr.Get());
            hr = mgr->GetDesktops(nullptr, desktops.GetAddressOf());
            if (FAILED(hr) || !desktops) continue;
            (void)mgr->GetCurrentDesktop(nullptr, currentDesk.GetAddressOf());
        } else {
            auto* mgr = reinterpret_cast<IVirtualDesktopManagerInternalNoMon*>(rawMgr.Get());
            hr = mgr->GetDesktops(desktops.GetAddressOf());
            if (FAILED(hr) || !desktops) continue;
            (void)mgr->GetCurrentDesktop(currentDesk.GetAddressOf());
        }

        UINT rawCount = 0;
        if (FAILED(desktops->GetCount(&rawCount))) {
            continue;
        }
        const int count = static_cast<int>(rawCount);

        GUID currentGuid{};
        bool hasCurrentGuid = false;
        if (currentDesk) {
            hasCurrentGuid = SUCCEEDED(currentDesk->GetId(&currentGuid));
        }

        int currentIndex = -1;
        if (hasCurrentGuid && count > 0) {
            for (UINT i = 0; i < rawCount; ++i) {
                ComPtr<IVirtualDesktopMinimal> item;
                if (SUCCEEDED(desktops->GetAt(i, cand.desktopIid, reinterpret_cast<void**>(item.GetAddressOf()))) && item) {
                    GUID id{};
                    if (SUCCEEDED(item->GetId(&id)) && guidEqual(id, currentGuid)) {
                        currentIndex = static_cast<int>(i);
                        break;
                    }
                }
            }
        }
        if (currentIndex < 0 && count > 0) {
            const auto regTopo = VirtualDesktopController::queryRegistryTopology();
            if (regTopo.currentIndex >= 0 && regTopo.currentIndex < count) {
                currentIndex = regTopo.currentIndex;
            }
        }

        if (outDesktopCount) *outDesktopCount = count;
        if (outCurrentIndex) *outCurrentIndex = currentIndex;

        if (probeOnly) {
            return ComSwitchOutcome::Switched;
        }

        if (count <= 1) {
            return ComSwitchOutcome::BoundaryNoOp;
        }
        if (currentIndex < 0) {
            continue;
        }

        const auto plan = VirtualDesktopController::computeSwitchPlan(currentIndex, count, next, wrapAround);
        if (!plan.shouldSwitch) {
            return ComSwitchOutcome::BoundaryNoOp;
        }

        ComPtr<IVirtualDesktopMinimal> targetDesk;
        hr = desktops->GetAt(
            static_cast<UINT>(plan.targetIndex), cand.desktopIid,
            reinterpret_cast<void**>(targetDesk.GetAddressOf()));
        if (FAILED(hr) || !targetDesk) {
            continue;
        }

        if (cand.takesMonitor) {
            auto* mgr = reinterpret_cast<IVirtualDesktopManagerInternalWithMon*>(rawMgr.Get());
            hr = mgr->SwitchDesktop(nullptr, targetDesk.Get());
        } else {
            auto* mgr = reinterpret_cast<IVirtualDesktopManagerInternalNoMon*>(rawMgr.Get());
            hr = mgr->SwitchDesktop(targetDesk.Get());
        }

        if (SUCCEEDED(hr)) {
            LOG_DEBUG("VirtualDesktopController: switched via COM ({}) {} -> {} (count={}, wrapped={})",
                      cand.tag, currentIndex, plan.targetIndex, count, plan.wrapped);
            return ComSwitchOutcome::Switched;
        }
    }

    return ComSwitchOutcome::Unavailable;
}

bool isForegroundRemoteOrVmClient() noexcept {
    HWND fg = GetForegroundWindow();
    if (!fg || !IsWindow(fg)) return false;
    HWND root = GetAncestor(fg, GA_ROOT);
    if (root && IsWindow(root)) fg = root;
    const std::string exeLower = WinUtils::toLower(WinUtils::getProcessNameFromWindow(fg));
    if (exeLower.empty()) return false;
    static constexpr std::array<std::string_view, 19> kVmOrRemoteExes = {
        "vmconnect.exe", "mstsc.exe", "msrdc.exe", "msrdcw.exe",
        "vmware.exe", "vmware-vmx.exe", "vmware-remotemks.exe", "vmware-view.exe",
        "virtualboxvm.exe", "virtualbox.exe", "parsec.exe", "moonlight.exe",
        "wfica32.exe", "cdviewer.exe", "qemu-system-x86_64.exe", "qemu-system-aarch64.exe",
        "anydesk.exe", "teamviewer.exe", "todesk.exe",
    };
    for (const auto name : kVmOrRemoteExes) {
        if (exeLower == name) return true;
    }
    return false;
}

void executeKeyboardFallbackSwitch(bool next, bool wrapAround) noexcept {
    const auto topo = VirtualDesktopController::queryRegistryTopology();
    int steps = next ? 1 : -1;
    if (!topo.desktopIds.empty() && topo.currentIndex >= 0) {
        const auto plan = VirtualDesktopController::computeSwitchPlan(
            topo.currentIndex, static_cast<int>(topo.desktopIds.size()), next, wrapAround);
        if (!plan.shouldSwitch) {
            return;
        }
        steps = plan.keySteps;
    }

    const int absSteps = std::clamp(std::abs(steps), 1, 8);
    const WORD arrowKey = (steps > 0) ? VK_RIGHT : VK_LEFT;

    // 兜底抗 VM 键盘劫持保护：若前台正聚焦 Hyper-V/RDP/VMware，短暂把焦点让渡给宿主机任务栏释放键盘捕获
    if (isForegroundRemoteOrVmClient()) {
        if (HWND taskbar = FindWindowW(L"Shell_TrayWnd", nullptr)) {
            AllowSetForegroundWindow(ASFW_ANY);
            SetForegroundWindow(taskbar);
            std::this_thread::sleep_for(std::chrono::milliseconds(18));
        }
    }

    auto sendKey = [](WORD vk, bool up, bool extended = false) {
        INPUT inp{};
        inp.type = INPUT_KEYBOARD;
        inp.ki.wVk = vk;
        inp.ki.wScan = static_cast<WORD>(MapVirtualKeyW(vk, MAPVK_VK_TO_VSC));
        inp.ki.dwFlags = (up ? KEYEVENTF_KEYUP : 0) | (extended ? KEYEVENTF_EXTENDEDKEY : 0);
        SendInput(1, &inp, sizeof(INPUT));
    };

    sendKey(VK_LWIN, false, true);
    sendKey(VK_CONTROL, false, false);
    for (int i = 0; i < absSteps; ++i) {
        sendKey(arrowKey, false, true);
        std::this_thread::sleep_for(std::chrono::milliseconds(25));
        sendKey(arrowKey, true, true);
        if (i + 1 < absSteps) {
            std::this_thread::sleep_for(std::chrono::milliseconds(30));
        }
    }
    std::this_thread::sleep_for(std::chrono::milliseconds(35));
    sendKey(VK_CONTROL, true, false);
    sendKey(VK_LWIN, true, true);
    std::this_thread::sleep_for(std::chrono::milliseconds(120));
    if ((GetAsyncKeyState(VK_LWIN) & 0x8000) || (GetAsyncKeyState(VK_RWIN) & 0x8000)) {
        sendKey(VK_LWIN, true, true);
        sendKey(VK_RWIN, true, true);
    }
    if (GetAsyncKeyState(VK_CONTROL) & 0x8000) {
        sendKey(VK_CONTROL, true, false);
    }
}

std::atomic<bool> g_loopVirtualDesktop{true};
ReapableThreadSlot g_switchWorker;

}  // namespace

VirtualDesktopController::VirtualDesktopController() {
    reloadLoopFromConfig();
}

VirtualDesktopController::~VirtualDesktopController() {
    g_switchWorker.join();
}

VirtualDesktopController& VirtualDesktopController::instance() {
    static VirtualDesktopController inst;
    return inst;
}

VirtualDesktopSwitchPlan VirtualDesktopController::computeSwitchPlan(
    int currentIndex,
    int desktopCount,
    bool next,
    bool wrapAround) noexcept {
    VirtualDesktopSwitchPlan plan{};
    if (desktopCount <= 1 || currentIndex < 0 || currentIndex >= desktopCount) {
        return plan;
    }

    if (next) {
        if (currentIndex + 1 < desktopCount) {
            plan.shouldSwitch = true;
            plan.targetIndex = currentIndex + 1;
            plan.keySteps = 1;
            plan.wrapped = false;
            return plan;
        }
        if (wrapAround) {
            plan.shouldSwitch = true;
            plan.targetIndex = 0;
            plan.keySteps = -(desktopCount - 1);
            plan.wrapped = true;
            return plan;
        }
        return plan;
    }

    if (currentIndex > 0) {
        plan.shouldSwitch = true;
        plan.targetIndex = currentIndex - 1;
        plan.keySteps = -1;
        plan.wrapped = false;
        return plan;
    }
    if (wrapAround) {
        plan.shouldSwitch = true;
        plan.targetIndex = desktopCount - 1;
        plan.keySteps = desktopCount - 1;
        plan.wrapped = true;
        return plan;
    }
    return plan;
}

VirtualDesktopTopologySnapshot VirtualDesktopController::queryRegistryTopology() noexcept {
    VirtualDesktopTopologySnapshot snap{};
    GUID currentGuid{};
    bool hasCurrent = readRegistryGuid16(
        HKEY_CURRENT_USER,
        L"Software\\Microsoft\\Windows\\CurrentVersion\\Explorer\\VirtualDesktops",
        L"CurrentVirtualDesktop",
        currentGuid);

    if (!hasCurrent) {
        DWORD sessionId = 0;
        if (ProcessIdToSessionId(GetCurrentProcessId(), &sessionId)) {
            const std::wstring sessionKey =
                L"Software\\Microsoft\\Windows\\CurrentVersion\\Explorer\\SessionInfo\\" +
                std::to_wstring(sessionId) + L"\\VirtualDesktops";
            hasCurrent = readRegistryGuid16(HKEY_CURRENT_USER, sessionKey.c_str(), L"CurrentVirtualDesktop", currentGuid);
        }
    }

    HKEY hKey = nullptr;
    if (RegOpenKeyExW(
            HKEY_CURRENT_USER,
            L"Software\\Microsoft\\Windows\\CurrentVersion\\Explorer\\VirtualDesktops",
            0, KEY_READ, &hKey) == ERROR_SUCCESS) {
        DWORD listType = 0;
        DWORD listSize = 0;
        if (RegQueryValueExW(hKey, L"VirtualDesktopIDs", nullptr, &listType, nullptr, &listSize) == ERROR_SUCCESS &&
            listType == REG_BINARY && listSize >= sizeof(GUID) && listSize <= sizeof(GUID) * 64u) {
            std::vector<uint8_t> raw(listSize);
            if (RegQueryValueExW(hKey, L"VirtualDesktopIDs", nullptr, &listType, raw.data(), &listSize) == ERROR_SUCCESS) {
                const size_t count = listSize / sizeof(GUID);
                snap.desktopIds.resize(count);
                for (size_t i = 0; i < count; ++i) {
                    std::memcpy(&snap.desktopIds[i], raw.data() + i * sizeof(GUID), sizeof(GUID));
                    if (hasCurrent && snap.currentIndex < 0 && guidEqual(snap.desktopIds[i], currentGuid)) {
                        snap.currentIndex = static_cast<int>(i);
                    }
                }
            }
        }
        RegCloseKey(hKey);
    }

    if (snap.desktopIds.empty() && hasCurrent) {
        snap.desktopIds.push_back(currentGuid);
        snap.currentIndex = 0;
    }
    return snap;
}

VirtualDesktopMigrationDecision VirtualDesktopController::decideWindowDesktopMigration(
    bool isTopLevelWindow,
    bool isOnCurrentDesktop,
    const VirtualDesktopTopologySnapshot& topology) noexcept {
    VirtualDesktopMigrationDecision decision{};
    if (!isTopLevelWindow || isOnCurrentDesktop) {
        return decision;
    }
    if (topology.desktopIds.size() < 2u ||
        topology.currentIndex < 0 ||
        static_cast<size_t>(topology.currentIndex) >= topology.desktopIds.size()) {
        return decision;
    }
    decision.shouldMigrate = true;
    decision.targetDesktopId = topology.desktopIds[static_cast<size_t>(topology.currentIndex)];
    return decision;
}

bool VirtualDesktopController::isWindowCloaked(HWND hwnd) noexcept {
    if (!hwnd || !IsWindow(hwnd)) {
        return false;
    }
    DWORD cloaked = 0;
    const HRESULT hr = DwmGetWindowAttribute(hwnd, DWMWA_CLOAKED, &cloaked, sizeof(cloaked));
    return SUCCEEDED(hr) && cloaked != 0;
}

bool VirtualDesktopController::isWindowOnCurrentVirtualDesktop(HWND hwnd) noexcept {
    if (!hwnd || !IsWindow(hwnd)) {
        return true;
    }
    try {
        ComApartmentGuard comGuard;
        if (!comGuard.usable()) {
            return true;
        }
        ComPtr<IVirtualDesktopManager> vdm;
        HRESULT hr = CoCreateInstance(
            CLSID_VirtualDesktopManager, nullptr, CLSCTX_INPROC_SERVER,
            IID_PPV_ARGS(vdm.GetAddressOf()));
        if (FAILED(hr) || !vdm) {
            return true;
        }
        BOOL onCurrent = TRUE;
        hr = vdm->IsWindowOnCurrentVirtualDesktop(hwnd, &onCurrent);
        if (FAILED(hr)) {
            return true;
        }
        return onCurrent != FALSE;
    } catch (...) {
        return true;
    }
}

bool VirtualDesktopController::ensureWindowOnCurrentVirtualDesktop(HWND hwnd) noexcept {
    if (!isTopLevelWindowHandle(hwnd)) {
        return false;
    }
    // 90% 单桌面场景零 COM 调用快路径：仅读取注册表拓扑，不足 2 个桌面直接返回 false
    const auto topology = queryRegistryTopology();
    if (topology.desktopIds.size() < 2u ||
        topology.currentIndex < 0 ||
        static_cast<size_t>(topology.currentIndex) >= topology.desktopIds.size()) {
        return false;
    }
    try {
        ComApartmentGuard comGuard;
        if (!comGuard.usable()) {
            return false;
        }
        ComPtr<IVirtualDesktopManager> vdm;
        HRESULT hr = CoCreateInstance(
            CLSID_VirtualDesktopManager, nullptr, CLSCTX_INPROC_SERVER,
            IID_PPV_ARGS(vdm.GetAddressOf()));
        if (FAILED(hr) || !vdm) {
            return false;
        }
        BOOL onCurrent = TRUE;
        hr = vdm->IsWindowOnCurrentVirtualDesktop(hwnd, &onCurrent);
        if (FAILED(hr)) {
            return false;
        }
        const auto decision = decideWindowDesktopMigration(true, onCurrent != FALSE, topology);
        if (!decision.shouldMigrate) {
            return false;
        }
        hr = vdm->MoveWindowToDesktop(hwnd, decision.targetDesktopId);
        if (SUCCEEDED(hr)) {
            LOG_DEBUG("VirtualDesktopController: migrated hwnd=0x{:X} to current desktop ({}/{})",
                      reinterpret_cast<uintptr_t>(hwnd),
                      topology.currentIndex,
                      topology.desktopIds.size());
            return true;
        }
        LOG_DEBUG("VirtualDesktopController: MoveWindowToDesktop failed for hwnd=0x{:X} (hr=0x{:08X})",
                  reinterpret_cast<uintptr_t>(hwnd),
                  static_cast<uint32_t>(hr));
        return false;
    } catch (...) {
        return false;
    }
}

void VirtualDesktopController::setLoopEnabled(bool enabled) noexcept {
    g_loopVirtualDesktop.store(enabled, std::memory_order_release);
}

bool VirtualDesktopController::isLoopEnabled() const noexcept {
    return g_loopVirtualDesktop.load(std::memory_order_acquire);
}

void VirtualDesktopController::reloadLoopFromConfig() noexcept {
    try {
        const bool enabled = ConfigManager::instance().get<bool>("/gesture/loopVirtualDesktop", true);
        setLoopEnabled(enabled);
    } catch (...) {
    }
}

bool VirtualDesktopController::probeComInterfaceAvailable(int* outDesktopCount, int* outCurrentIndex) noexcept {
    try {
        return tryExecuteComSwitchInternal(true, true, true, outDesktopCount, outCurrentIndex) ==
               ComSwitchOutcome::Switched;
    } catch (...) {
        return false;
    }
}

void VirtualDesktopController::switchDesktop(bool next) noexcept {
    try {
        const bool wrapAround = isLoopEnabled();
        g_switchWorker.startChained([next, wrapAround]() {
            try {
                const auto outcome = tryExecuteComSwitchInternal(false, next, wrapAround);
                if (outcome == ComSwitchOutcome::Unavailable) {
                    LOG_DEBUG("VirtualDesktopController: COM unavailable on current OS build, falling back to staged hotkey");
                    executeKeyboardFallbackSwitch(next, wrapAround);
                }
            } catch (...) {
            }
        });
    } catch (...) {
    }
}

}  // namespace tools3000::core

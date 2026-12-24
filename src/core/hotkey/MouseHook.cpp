#include "core/hotkey/MouseHook.h"
#include "core/mouse/MouseStreamCore.h"
#include "core/events/EventBus.h"
#include "core/logger/Logger.h"
#include "core/stats/StatsManager.h"
#include "core/utils/UiThreadJoin.h"
#include <algorithm>
#include <cmath>
#include <cwctype>
#include <string>

namespace tools3000::core {

namespace {

std::wstring readHklmBiosString(const wchar_t* valueName) noexcept {
    wchar_t buf[256]{};
    DWORD bytes = sizeof(buf) - sizeof(wchar_t);
    DWORD type = 0;
    const LONG rc = RegGetValueW(
        HKEY_LOCAL_MACHINE,
        L"HARDWARE\\DESCRIPTION\\System\\BIOS",
        valueName,
        RRF_RT_REG_SZ,
        &type,
        buf,
        &bytes);
    if (rc != ERROR_SUCCESS || bytes < sizeof(wchar_t)) {
        return {};
    }
    const size_t chars = bytes / sizeof(wchar_t);
    size_t len = chars;
    while (len > 0 && buf[len - 1] == L'\0') {
        --len;
    }
    return std::wstring(buf, len);
}

std::wstring toLowerCopy(std::wstring_view sv) {
    std::wstring out(sv);
    std::transform(out.begin(), out.end(), out.begin(),
                   [](wchar_t ch) { return static_cast<wchar_t>(std::towlower(ch)); });
    return out;
}

bool containsAny(const std::wstring& haystack, std::initializer_list<const wchar_t*> needles) noexcept {
    for (const wchar_t* n : needles) {
        if (haystack.find(n) != std::wstring::npos) {
            return true;
        }
    }
    return false;
}

bool probeVirtualMachineGuestOnce() noexcept {
    const std::wstring mfg = readHklmBiosString(L"SystemManufacturer");
    const std::wstring prod = readHklmBiosString(L"SystemProductName");
    const std::wstring bios = readHklmBiosString(L"BIOSVendor");
    return MouseHook::isVirtualMachineBiosStrings(mfg, prod, bios);
}

}  // namespace

void MouseHook::setInjectedMousePolicy(InjectedMousePolicy policy) noexcept {
    m_injectedMousePolicy.store(static_cast<uint8_t>(policy), std::memory_order_release);
}

InjectedMousePolicy MouseHook::injectedMousePolicy() const noexcept {
    const uint8_t raw = m_injectedMousePolicy.load(std::memory_order_acquire);
    if (raw <= static_cast<uint8_t>(InjectedMousePolicy::Off)) {
        return static_cast<InjectedMousePolicy>(raw);
    }
    return InjectedMousePolicy::Auto;
}

InjectedMousePolicy MouseHook::parseInjectedMousePolicy(std::string_view raw) noexcept {
    std::string lower;
    lower.reserve(raw.size());
    for (const char ch : raw) {
        if (ch == ' ' || ch == '\t') continue;
        lower.push_back((ch >= 'A' && ch <= 'Z') ? static_cast<char>(ch - 'A' + 'a') : ch);
    }
    if (lower == "always" || lower == "on" || lower == "true") {
        return InjectedMousePolicy::Always;
    }
    if (lower == "off" || lower == "never" || lower == "false") {
        return InjectedMousePolicy::Off;
    }
    return InjectedMousePolicy::Auto;
}

const char* MouseHook::injectedMousePolicyToString(InjectedMousePolicy policy) noexcept {
    switch (policy) {
        case InjectedMousePolicy::Always: return "always";
        case InjectedMousePolicy::Off:    return "off";
        case InjectedMousePolicy::Auto:
        default:                          return "auto";
    }
}

bool MouseHook::isInternalSyntheticMouseExtraInfo(ULONG_PTR extraInfo) noexcept {
    return extraInfo == kInternalMouseExtraInfoTag ||
           extraInfo == kScrollCaptureWheelExtraInfoTag;
}

bool MouseHook::isVirtualMachineBiosStrings(std::wstring_view manufacturer,
                                            std::wstring_view product,
                                            std::wstring_view biosVendor) noexcept {
    const std::wstring mfg = toLowerCopy(manufacturer);
    const std::wstring prod = toLowerCopy(product);
    const std::wstring bios = toLowerCopy(biosVendor);

    // 1. VMware / VirtualBox / QEMU / KVM / Parallels / Xen / 云主机经典特征（x64 与 ARM64 通用）
    if (containsAny(mfg, {L"vmware", L"innotek", L"qemu", L"parallels", L"xen", L"bochs", L"red hat", L"openstack", L"bhyve", L"nutanix"})) {
        return true;
    }
    if (containsAny(prod, {L"vmware", L"virtualbox", L"virtual machine", L"kvm", L"qemu", L"bochs", L"parallels", L"hvm domu", L"standard pc (q35", L"standard pc (i440fx", L"google compute engine", L"amazon ec2"})) {
        return true;
    }
    if (containsAny(bios, {L"vmware", L"innotek", L"virtualbox", L"qemu", L"seabios", L"bochs", L"parallels", L"xen", L"ovmf"})) {
        return true;
    }
    // 2. Microsoft Hyper-V 仅在产品名显式包含 "virtual" 时判定为客机，严防开启 WSL2/VBS 的 Surface 物理机误报
    if (mfg.find(L"microsoft") != std::wstring::npos && prod.find(L"virtual") != std::wstring::npos) {
        return true;
    }
    return false;
}

bool MouseHook::isVirtualOrRemoteEnvironment() const noexcept {
    const int overrideVal = m_vmOverrideForTest.load(std::memory_order_acquire);
    if (overrideVal >= 0) {
        return overrideVal != 0;
    }
    if (GetSystemMetrics(SM_REMOTESESSION) != 0) {
        return true;
    }
    if (m_vmProbed.load(std::memory_order_acquire)) {
        return m_vmDetected.load(std::memory_order_relaxed);
    }
    return probeVirtualMachineGuestOnce();
}

void MouseHook::setVirtualMachineOverrideForTesting(int overrideState) noexcept {
    m_vmOverrideForTest.store(overrideState, std::memory_order_release);
}

bool MouseHook::shouldAcceptInjectedMouseEvent(ULONG_PTR extraInfo) const noexcept {
    // 1. Tools3000 自身补发鼠标点击/拖放/长截图滚轮永远无条件排除，100% 杜绝钩子自环死锁
    if (isInternalSyntheticMouseExtraInfo(extraInfo)) {
        return false;
    }
    // 2. E2E 自动化沙箱显式环境变量直通
    static const bool s_envAllowInjected = []() {
        return GetEnvironmentVariableW(L"TOOLS3000_ALLOW_INJECTED_MOUSE", nullptr, 0) > 0;
    }();
    if (s_envAllowInjected) {
        return true;
    }
    // 3. 按用户配置的兼容策略裁决（默认 Auto：仅在虚拟机客机或远程桌面会话中自动放行）
    switch (injectedMousePolicy()) {
        case InjectedMousePolicy::Off:
            return false;
        case InjectedMousePolicy::Always:
            return true;
        case InjectedMousePolicy::Auto:
        default: {
            const int overrideVal = m_vmOverrideForTest.load(std::memory_order_acquire);
            if (overrideVal >= 0) {
                return overrideVal != 0;
            }
            if (m_vmDetected.load(std::memory_order_relaxed)) {
                return true;
            }
            return GetSystemMetrics(SM_REMOTESESSION) != 0;
        }
    }
}

MouseHook& MouseHook::instance() {
    static MouseHook inst;
    return inst;
}

MouseHook::~MouseHook() {
    uninstall();
}

bool MouseHook::isPaused() const {
    return m_paused.load(std::memory_order_acquire);
}

bool MouseHook::isInstalled() const {
    return m_hookHandle.load(std::memory_order_relaxed) != nullptr;
}

bool MouseHook::install() {
    if (isInstalled()) return true;

    if (!m_vmProbed.exchange(true, std::memory_order_acq_rel)) {
        const bool isVm = probeVirtualMachineGuestOnce();
        m_vmDetected.store(isVm, std::memory_order_release);
        if (isVm || GetSystemMetrics(SM_REMOTESESSION) != 0) {
            LOG_INFO("MouseHook: detected virtualized or remote session (vm={}, rdp={}, injectedPolicy={})",
                     isVm, GetSystemMetrics(SM_REMOTESESSION) != 0,
                     injectedMousePolicyToString(injectedMousePolicy()));
        }
    }

    HANDLE readyEvent = CreateEventW(nullptr, TRUE, FALSE, nullptr);
    if (!readyEvent) {
        LOG_ERROR("创建输入线程就绪事件失败, error={}", GetLastError());
        return false;
    }

    m_inputThread = std::jthread([this, readyEvent]() {
        inputThreadWorker(readyEvent);
    });

    WaitForSingleObject(readyEvent, 3000);
    CloseHandle(readyEvent);

    if (!isInstalled()) {
        LOG_ERROR("安装全局独立高优先级鼠标钩子失败");
        uninstall();
        return false;
    }

    LOG_INFO("全局独立高优先级输入线程已启动，鼠标钩子安装成功 (THREAD_PRIORITY_HIGHEST)");
    return true;
}

void MouseHook::inputThreadWorker(HANDLE readyEvent) {
    SetThreadPriority(GetCurrentThread(), THREAD_PRIORITY_TIME_CRITICAL);
    m_threadId.store(GetCurrentThreadId(), std::memory_order_release);

    HHOOK hook = SetWindowsHookExW(
        WH_MOUSE_LL,
        lowLevelMouseProc,
        GetModuleHandleW(nullptr),
        0
    );

    if (hook) {
        m_hookHandle.store(hook, std::memory_order_release);
    } else {
        LOG_ERROR("SetWindowsHookExW(WH_MOUSE_LL) 失败, error={}", GetLastError());
    }

    SetEvent(readyEvent);

    if (!hook) {
        m_threadId.store(0, std::memory_order_release);
        return;
    }

    MSG msg;
    while (GetMessageW(&msg, nullptr, 0, 0) > 0) {
        TranslateMessage(&msg);
        DispatchMessageW(&msg);
    }

    if (HHOOK h = m_hookHandle.exchange(nullptr, std::memory_order_acq_rel)) {
        UnhookWindowsHookEx(h);
    }
    m_threadId.store(0, std::memory_order_release);
}

void MouseHook::reclaimRetiredCallbacksLocked() noexcept {
    if (m_activeHookCalls.load(std::memory_order_seq_cst) == 0) {
        m_retiredActivityCallbacks.clear();
        m_retiredOverlayWheelInterceptors.clear();
        m_retiredHotZoneInterceptors.clear();
        m_retiredRegionDragInterceptors.clear();
        m_retiredMouseRemapInterceptors.clear();
        m_retiredPreInterceptors.clear();
        m_retiredInterceptors.clear();
        m_retiredRawMoveCallbacks.clear();
    }
}

void MouseHook::uninstall() {
    // 1. 优先原子摘除回调可见指针并注销全局 Windows 鼠标底层钩子，切断新事件进入
    {
        std::lock_guard lock(m_callbackMutex);
        m_hasActivityCallback.store(false, std::memory_order_release);
        m_activityCallback.store(nullptr, std::memory_order_seq_cst);
        m_hasOverlayWheelInterceptor.store(false, std::memory_order_release);
        m_overlayWheelInterceptor.store(nullptr, std::memory_order_seq_cst);
        m_hasHotZoneInterceptor.store(false, std::memory_order_release);
        m_hotZoneInterceptor.store(nullptr, std::memory_order_seq_cst);
        m_hasRegionDragInterceptor.store(false, std::memory_order_release);
        m_regionDragInterceptor.store(nullptr, std::memory_order_seq_cst);
        m_hasMouseRemapInterceptor.store(false, std::memory_order_release);
        m_mouseRemapInterceptor.store(nullptr, std::memory_order_seq_cst);
        m_hasPreInterceptor.store(false, std::memory_order_release);
        m_preInterceptor.store(nullptr, std::memory_order_seq_cst);
        m_hasInterceptor.store(false, std::memory_order_release);
        m_interceptor.store(nullptr, std::memory_order_seq_cst);
        m_hasRawMoveCallback.store(false, std::memory_order_release);
        m_rawMoveCallback.store(nullptr, std::memory_order_seq_cst);
    }

    if (HHOOK h = m_hookHandle.exchange(nullptr, std::memory_order_acq_rel)) {
        UnhookWindowsHookEx(h);
        LOG_INFO("全局独立输入线程鼠标钩子已卸载");
    }

    // 2. 通知并安全等待独立输入线程完全退出后再释放闭包，彻底杜绝钩子线程 UAF
    DWORD tid = m_threadId.exchange(0, std::memory_order_acq_rel);
    if (tid != 0) {
        PostThreadMessageW(tid, WM_QUIT, 0, 0);
    }
    if (m_inputThread.joinable()) {
        tools3000::core::joinWorkerWhilePumpingSentMessages(m_inputThread, 3000);
    }

    // 3. 输入线程已停摆（或仅剩测试注入栈帧），安全回收回调资源
    {
        std::lock_guard lock(m_callbackMutex);
        if (m_activityCallbackHolder) {
            m_retiredActivityCallbacks.push_back(std::move(m_activityCallbackHolder));
        }
        if (m_overlayWheelInterceptorHolder) {
            m_retiredOverlayWheelInterceptors.push_back(std::move(m_overlayWheelInterceptorHolder));
        }
        if (m_hotZoneInterceptorHolder) {
            m_retiredHotZoneInterceptors.push_back(std::move(m_hotZoneInterceptorHolder));
        }
        if (m_regionDragInterceptorHolder) {
            m_retiredRegionDragInterceptors.push_back(std::move(m_regionDragInterceptorHolder));
        }
        if (m_mouseRemapInterceptorHolder) {
            m_retiredMouseRemapInterceptors.push_back(std::move(m_mouseRemapInterceptorHolder));
        }
        if (m_preInterceptorHolder) {
            m_retiredPreInterceptors.push_back(std::move(m_preInterceptorHolder));
        }
        if (m_interceptorHolder) {
            m_retiredInterceptors.push_back(std::move(m_interceptorHolder));
        }
        if (m_rawMoveCallbackHolder) {
            m_retiredRawMoveCallbacks.push_back(std::move(m_rawMoveCallbackHolder));
        }
        reclaimRetiredCallbacksLocked();
    }
    m_lastRawMouseDevice.store(nullptr, std::memory_order_release);
    m_hasLastStatsPt.store(false, std::memory_order_release);
}

void MouseHook::fastDetachForOsShutdown() noexcept {
    m_paused.store(true, std::memory_order_release);
    m_hasActivityCallback.store(false, std::memory_order_release);
    m_activityCallback.store(nullptr, std::memory_order_release);
    m_hasOverlayWheelInterceptor.store(false, std::memory_order_release);
    m_overlayWheelInterceptor.store(nullptr, std::memory_order_release);
    m_hasHotZoneInterceptor.store(false, std::memory_order_release);
    m_hotZoneInterceptor.store(nullptr, std::memory_order_release);
    m_hasRegionDragInterceptor.store(false, std::memory_order_release);
    m_regionDragInterceptor.store(nullptr, std::memory_order_release);
    m_hasMouseRemapInterceptor.store(false, std::memory_order_release);
    m_mouseRemapInterceptor.store(nullptr, std::memory_order_release);
    m_hasPreInterceptor.store(false, std::memory_order_release);
    m_preInterceptor.store(nullptr, std::memory_order_release);
    m_hasInterceptor.store(false, std::memory_order_release);
    m_interceptor.store(nullptr, std::memory_order_release);
    m_hasRawMoveCallback.store(false, std::memory_order_release);
    m_rawMoveCallback.store(nullptr, std::memory_order_release);

    if (HHOOK h = m_hookHandle.exchange(nullptr, std::memory_order_acq_rel)) {
        UnhookWindowsHookEx(h);
    }
    const DWORD tid = m_threadId.exchange(0, std::memory_order_acq_rel);
    if (tid != 0) {
        PostThreadMessageW(tid, WM_QUIT, 0, 0);
    }
}

void MouseHook::setPaused(bool paused) {
    m_paused.store(paused, std::memory_order_release);
}

void MouseHook::setFullscreenSuspended(bool suspended) {
    const bool prev = m_fullscreenSuspended.exchange(suspended, std::memory_order_acq_rel);
    if (prev != suspended) {
        // 切入/切出全屏独占状态时复位坐标基准点，避免游戏回中或分辨率切换产生虚假跨屏位移
        m_hasLastStatsPt.store(false, std::memory_order_release);
    }
}

bool MouseHook::isFullscreenSuspended() const {
    return m_fullscreenSuspended.load(std::memory_order_relaxed);
}

void MouseHook::setMouseActivityCallback(std::function<void(int, long, long)> cb) {
    std::lock_guard lock(m_callbackMutex);
    if (m_activityCallbackHolder) {
        m_retiredActivityCallbacks.push_back(std::move(m_activityCallbackHolder));
    }
    if (cb) {
        m_activityCallbackHolder = std::make_unique<std::function<void(int, long, long)>>(std::move(cb));
        m_activityCallback.store(m_activityCallbackHolder.get(), std::memory_order_seq_cst);
        m_hasActivityCallback.store(true, std::memory_order_release);
    } else {
        m_hasActivityCallback.store(false, std::memory_order_release);
        m_activityCallback.store(nullptr, std::memory_order_seq_cst);
    }
    reclaimRetiredCallbacksLocked();
}

void MouseHook::setRawMoveCallback(MouseRawMoveCallback cb) {
    std::lock_guard lock(m_callbackMutex);
    if (m_rawMoveCallbackHolder) {
        m_retiredRawMoveCallbacks.push_back(std::move(m_rawMoveCallbackHolder));
    }
    if (cb) {
        m_rawMoveCallbackHolder = std::make_unique<MouseRawMoveCallback>(std::move(cb));
        m_rawMoveCallback.store(m_rawMoveCallbackHolder.get(), std::memory_order_seq_cst);
        m_hasRawMoveCallback.store(true, std::memory_order_release);
    } else {
        m_hasRawMoveCallback.store(false, std::memory_order_release);
        m_rawMoveCallback.store(nullptr, std::memory_order_seq_cst);
    }
    reclaimRetiredCallbacksLocked();
}

void MouseHook::setOverlayWheelInterceptor(MouseHookRawCallback interceptor) {
    std::lock_guard lock(m_callbackMutex);
    if (m_overlayWheelInterceptorHolder) {
        m_retiredOverlayWheelInterceptors.push_back(std::move(m_overlayWheelInterceptorHolder));
    }
    if (interceptor) {
        m_overlayWheelInterceptorHolder = std::make_unique<MouseHookRawCallback>(std::move(interceptor));
        m_overlayWheelInterceptor.store(m_overlayWheelInterceptorHolder.get(), std::memory_order_seq_cst);
        m_hasOverlayWheelInterceptor.store(true, std::memory_order_release);
    } else {
        m_hasOverlayWheelInterceptor.store(false, std::memory_order_release);
        m_overlayWheelInterceptor.store(nullptr, std::memory_order_seq_cst);
    }
    reclaimRetiredCallbacksLocked();
}

void MouseHook::setHotZoneInterceptor(MouseHookRawCallback interceptor) {
    std::lock_guard lock(m_callbackMutex);
    if (m_hotZoneInterceptorHolder) {
        m_retiredHotZoneInterceptors.push_back(std::move(m_hotZoneInterceptorHolder));
    }
    if (interceptor) {
        m_hotZoneInterceptorHolder = std::make_unique<MouseHookRawCallback>(std::move(interceptor));
        m_hotZoneInterceptor.store(m_hotZoneInterceptorHolder.get(), std::memory_order_seq_cst);
        m_hasHotZoneInterceptor.store(true, std::memory_order_release);
    } else {
        m_hasHotZoneInterceptor.store(false, std::memory_order_release);
        m_hotZoneInterceptor.store(nullptr, std::memory_order_seq_cst);
    }
    reclaimRetiredCallbacksLocked();
}

void MouseHook::setRegionDragInterceptor(MouseHookRawCallback interceptor) {
    std::lock_guard lock(m_callbackMutex);
    if (m_regionDragInterceptorHolder) {
        m_retiredRegionDragInterceptors.push_back(std::move(m_regionDragInterceptorHolder));
    }
    if (interceptor) {
        m_regionDragInterceptorHolder = std::make_unique<MouseHookRawCallback>(std::move(interceptor));
        m_regionDragInterceptor.store(m_regionDragInterceptorHolder.get(), std::memory_order_seq_cst);
        m_hasRegionDragInterceptor.store(true, std::memory_order_release);
    } else {
        m_hasRegionDragInterceptor.store(false, std::memory_order_release);
        m_regionDragInterceptor.store(nullptr, std::memory_order_seq_cst);
    }
    reclaimRetiredCallbacksLocked();
}

void MouseHook::setMouseRemapInterceptor(MouseHookRawCallback interceptor) {
    std::lock_guard lock(m_callbackMutex);
    if (m_mouseRemapInterceptorHolder) {
        m_retiredMouseRemapInterceptors.push_back(std::move(m_mouseRemapInterceptorHolder));
    }
    if (interceptor) {
        m_mouseRemapInterceptorHolder = std::make_unique<MouseHookRawCallback>(std::move(interceptor));
        m_mouseRemapInterceptor.store(m_mouseRemapInterceptorHolder.get(), std::memory_order_seq_cst);
        m_hasMouseRemapInterceptor.store(true, std::memory_order_release);
    } else {
        m_hasMouseRemapInterceptor.store(false, std::memory_order_release);
        m_mouseRemapInterceptor.store(nullptr, std::memory_order_seq_cst);
    }
    reclaimRetiredCallbacksLocked();
}

void MouseHook::setLastRawMouseDevice(HANDLE hDevice) noexcept {
    m_lastRawMouseDevice.store(hDevice, std::memory_order_release);
}

HANDLE MouseHook::lastRawMouseDevice() const noexcept {
    return m_lastRawMouseDevice.load(std::memory_order_acquire);
}

void MouseHook::setPreInterceptor(MouseHookRawCallback interceptor) {
    std::lock_guard lock(m_callbackMutex);
    if (m_preInterceptorHolder) {
        m_retiredPreInterceptors.push_back(std::move(m_preInterceptorHolder));
    }
    if (interceptor) {
        m_preInterceptorHolder = std::make_unique<MouseHookRawCallback>(std::move(interceptor));
        m_preInterceptor.store(m_preInterceptorHolder.get(), std::memory_order_seq_cst);
        m_hasPreInterceptor.store(true, std::memory_order_release);
    } else {
        m_hasPreInterceptor.store(false, std::memory_order_release);
        m_preInterceptor.store(nullptr, std::memory_order_seq_cst);
    }
    reclaimRetiredCallbacksLocked();
}

void MouseHook::setInterceptor(MouseHookRawCallback interceptor) {
    std::lock_guard lock(m_callbackMutex);
    if (m_interceptorHolder) {
        m_retiredInterceptors.push_back(std::move(m_interceptorHolder));
    }
    if (interceptor) {
        m_interceptorHolder = std::make_unique<MouseHookRawCallback>(std::move(interceptor));
        m_interceptor.store(m_interceptorHolder.get(), std::memory_order_seq_cst);
        m_hasInterceptor.store(true, std::memory_order_release);
    } else {
        m_hasInterceptor.store(false, std::memory_order_release);
        m_interceptor.store(nullptr, std::memory_order_seq_cst);
    }
    reclaimRetiredCallbacksLocked();
}

void MouseHook::recordHookMessageStats(WPARAM wParam, POINT pt) noexcept {
    auto& stats = StatsManager::instance();
    switch (wParam) {
        case WM_LBUTTONDOWN: stats.recordLeftClick(); return;
        case WM_RBUTTONDOWN: stats.recordRightClick(); return;
        case WM_MOUSEWHEEL: stats.recordScroll(); return;
        case WM_MOUSEMOVE: break;
        default: return;
    }

    // 单步物理位移合理上限（过滤 FPS 游戏 SetCursorPos 回中、RDP 切屏与锁屏唤醒产生的虚假跨屏瞬移）
    constexpr double kMaxSingleStepMouseDeltaPx = 2000.0;
    if (m_hasLastStatsPt.load(std::memory_order_acquire)) {
        const double dx = static_cast<double>(pt.x) - static_cast<double>(m_lastStatsPt.x);
        const double dy = static_cast<double>(pt.y) - static_cast<double>(m_lastStatsPt.y);
        if (std::abs(dx) <= kMaxSingleStepMouseDeltaPx &&
            std::abs(dy) <= kMaxSingleStepMouseDeltaPx) {
            const double dist = std::sqrt(dx * dx + dy * dy);
            if (dist > 0.0) {
                stats.recordMouseDistance(dist);
            }
        }
    }
    m_lastStatsPt = pt;
    m_hasLastStatsPt.store(true, std::memory_order_release);
}

LRESULT CALLBACK MouseHook::lowLevelMouseProc(int nCode, WPARAM wParam, LPARAM lParam) {
    auto& self = MouseHook::instance();
    HHOOK h = self.m_hookHandle.load(std::memory_order_relaxed);

    if (nCode != HC_ACTION) {
        return CallNextHookEx(h, nCode, wParam, lParam);
    }
    auto* data = reinterpret_cast<MSLLHOOKSTRUCT*>(lParam);
    if (!data) {
        return CallNextHookEx(h, nCode, wParam, lParam);
    }

    // 软件模拟注入脉冲 (LLMHF_INJECTED) 统一经策略裁决：
    // - 自身补发点击/拖放/长截图滚轮永远无条件放行防自环；
    // - 默认 Auto 模式在虚拟机 (VMware/VirtualBox/Hyper-V/QEMU) 或 RDP 会话自动兼容放行 (#141)，
    //   物理机保持零误触防线并支持用户在设置页显式切换 Always / Off。
    if (data->flags & LLMHF_INJECTED) {
        if (!self.shouldAcceptInjectedMouseEvent(data->dwExtraInfo)) {
            return CallNextHookEx(h, nCode, wParam, lParam);
        }
    }

    // 统计采集必须先于「暂停 / 全屏让位」判定与上层拦截器：鼠标点击数与移动距离属于核心统计，
    // 不得因为手势暂停、全屏让位、手势插件未加载或拦截器提前 return 而漏计。
    self.recordHookMessageStats(wParam, data->pt);

    // 仅在物理按键按下时向进程内广播极轻量 MouseActivityEvent（0 影响 1000Hz WM_MOUSEMOVE 热路径），
    // 独立于「手势暂停 / 全屏让位」门控，确保无焦点剪贴板窗外点击隐藏等订阅者绝不遭手势开关连坐。
    int pressedButton = -1;
    switch (wParam) {
        case WM_LBUTTONDOWN: pressedButton = 0; break;
        case WM_RBUTTONDOWN: pressedButton = 1; break;
        case WM_MBUTTONDOWN: pressedButton = 2; break;
        default: break;
    }
    if (pressedButton != -1) {
        EventBus::instance().publish(MouseActivityEvent{pressedButton, data->pt.x, data->pt.y});
    }

    // 无焦点悬浮窗专属悬停滚轮拦截槽（仅 WM_MOUSEWHEEL / WM_MOUSEHWHEEL 执行单次原子读短路，
    // 0 影响 1000Hz WM_MOUSEMOVE 热路径，且独立于手势暂停/全屏让位门控，杜绝无焦点浮窗悬停滚轮被连坐）。
    if ((wParam == WM_MOUSEWHEEL || wParam == WM_MOUSEHWHEEL) &&
        self.m_hasOverlayWheelInterceptor.load(std::memory_order_relaxed)) {
        struct ActiveOverlayWheelGuard {
            std::atomic<uint32_t>& counter;
            explicit ActiveOverlayWheelGuard(std::atomic<uint32_t>& c) noexcept : counter(c) {
                counter.fetch_add(1, std::memory_order_seq_cst);
            }
            ~ActiveOverlayWheelGuard() noexcept {
                counter.fetch_sub(1, std::memory_order_release);
            }
        } wheelGuard{self.m_activeHookCalls};

        auto* overlayWheel = self.m_overlayWheelInterceptor.load(std::memory_order_acquire);
        if (overlayWheel && *overlayWheel) {
            try {
                if ((*overlayWheel)(nCode, wParam, *data)) {
                    return 1;
                }
            } catch (const std::exception& e) {
                LOG_ERROR("MouseHook overlay-wheel interceptor exception: {}", e.what());
            } catch (...) {
                LOG_ERROR("MouseHook overlay-wheel interceptor unknown exception");
            }
        }
    }

    // 屏幕触发角/贴边多模态交互拦截槽：仅离散按键与滚轮消息进入（WM_MOUSEMOVE 0 开销跳过），
    // 独立于鼠标手势暂停门控，全屏避让由 HotCornerEngine 独立控制。
    const bool isHotZoneInteractiveMsg =
        wParam == WM_LBUTTONDOWN || wParam == WM_LBUTTONUP ||
        wParam == WM_RBUTTONDOWN || wParam == WM_RBUTTONUP ||
        wParam == WM_MBUTTONDOWN || wParam == WM_MBUTTONUP ||
        wParam == WM_MOUSEWHEEL;
    if (isHotZoneInteractiveMsg &&
        self.m_hasHotZoneInterceptor.load(std::memory_order_relaxed)) {
        struct ActiveHotZoneGuard {
            std::atomic<uint32_t>& counter;
            explicit ActiveHotZoneGuard(std::atomic<uint32_t>& c) noexcept : counter(c) {
                counter.fetch_add(1, std::memory_order_seq_cst);
            }
            ~ActiveHotZoneGuard() noexcept {
                counter.fetch_sub(1, std::memory_order_release);
            }
        } hotZoneGuard{self.m_activeHookCalls};

        auto* hotZone = self.m_hotZoneInterceptor.load(std::memory_order_acquire);
        if (hotZone && *hotZone) {
            try {
                if ((*hotZone)(nCode, wParam, *data)) {
                    return 1;
                }
            } catch (const std::exception& e) {
                LOG_ERROR("MouseHook hot-zone interceptor exception: {}", e.what());
            } catch (...) {
                LOG_ERROR("MouseHook hot-zone interceptor unknown exception");
            }
        }
    }

    if (!self.m_paused.load(std::memory_order_acquire) &&
        !self.m_fullscreenSuspended.load(std::memory_order_acquire)) {
        struct ActiveHookCallGuard {
            std::atomic<uint32_t>& counter;
            explicit ActiveHookCallGuard(std::atomic<uint32_t>& c) noexcept : counter(c) {
                counter.fetch_add(1, std::memory_order_seq_cst);
            }
            ~ActiveHookCallGuard() noexcept {
                counter.fetch_sub(1, std::memory_order_release);
            }
        } callGuard{self.m_activeHookCalls};

        // -1. 动作流轻量透明直框鼠标拖拽拦截器（无绑定规则时单次原子读短路，热路径 0 开销）
        if (self.m_hasRegionDragInterceptor.load(std::memory_order_relaxed)) {
            auto* regionDrag = self.m_regionDragInterceptor.load(std::memory_order_acquire);
            if (regionDrag && *regionDrag) {
                try {
                    if ((*regionDrag)(nCode, wParam, *data)) {
                        return 1;
                    }
                } catch (const std::exception& e) {
                    LOG_ERROR("MouseHook region-drag interceptor exception: {}", e.what());
                } catch (...) {
                    LOG_ERROR("MouseHook region-drag interceptor unknown exception");
                }
            }
        }

        // -0.5. 统一鼠标按键映射拦截器（位于 regionDrag 之后、preInterceptor 之前；跳过 1000Hz WM_MOUSEMOVE 保持零热路径损耗）
        if (wParam != WM_MOUSEMOVE && self.m_hasMouseRemapInterceptor.load(std::memory_order_relaxed)) {
            auto* mouseRemap = self.m_mouseRemapInterceptor.load(std::memory_order_acquire);
            if (mouseRemap && *mouseRemap) {
                try {
                    if ((*mouseRemap)(nCode, wParam, *data)) {
                        return 1;
                    }
                } catch (const std::exception& e) {
                    LOG_ERROR("MouseHook mouse-remap interceptor exception: {}", e.what());
                } catch (...) {
                    LOG_ERROR("MouseHook mouse-remap interceptor unknown exception");
                }
            }
        }

        // 0. 高优先级前置拦截器（如电影放大活跃期 Ctrl+滚轮 调倍，平时单次原子读短路）
        if (self.m_hasPreInterceptor.load(std::memory_order_relaxed)) {
            auto* pre = self.m_preInterceptor.load(std::memory_order_acquire);
            if (pre && *pre) {
                try {
                    if ((*pre)(nCode, wParam, *data)) {
                        return 1;
                    }
                } catch (const std::exception& e) {
                    LOG_ERROR("MouseHook pre-interceptor exception: {}", e.what());
                } catch (...) {
                    LOG_ERROR("MouseHook pre-interceptor unknown exception");
                }
            }
        }

        // 1. 优先调用上层拦截器 (如鼠标手势引擎识别管线) - 零锁争用原子派发 (<2ns)
        if (self.m_hasInterceptor.load(std::memory_order_relaxed)) {
            auto* interceptor = self.m_interceptor.load(std::memory_order_acquire);
            if (interceptor && *interceptor) {
                try {
                    if ((*interceptor)(nCode, wParam, *data)) {
                        return 1; // 彻底拦截，不传递给下层
                    }
                } catch (const std::exception& e) {
                    LOG_ERROR("MouseHook 拦截器异常: {}", e.what());
                } catch (...) {
                    LOG_ERROR("MouseHook 拦截器未知异常");
                }
            }
        }

        // 2. 高频鼠标移动极速零阻塞通知 (通用流核心纳秒级处理，0 内存分配，0 自旋锁)
        if (wParam == WM_MOUSEMOVE) {
            tools3000::core::MouseStreamCore::instance().pushRawMove(data->pt.x, data->pt.y);
            if (self.m_hasRawMoveCallback.load(std::memory_order_relaxed)) {
                auto* moveCb = self.m_rawMoveCallback.load(std::memory_order_acquire);
                if (moveCb && *moveCb) {
                    (*moveCb)(data->pt.x, data->pt.y);
                }
            }
        }

        // 3. 仅在按键按下时分发活动回调（保留 m_activityCallback 与暂停/全屏/拦截器原有门控语义）
        if (pressedButton != -1 && self.m_hasActivityCallback.load(std::memory_order_relaxed)) {
            auto* cb = self.m_activityCallback.load(std::memory_order_acquire);
            if (cb && *cb) {
                try {
                    (*cb)(pressedButton, data->pt.x, data->pt.y);
                } catch (const std::exception& e) {
                    LOG_ERROR("MouseHook 活动事件分发异常: {}", e.what());
                } catch (...) {
                    LOG_ERROR("MouseHook 活动事件分发未知异常");
                }
            }
        }
    }

    return CallNextHookEx(h, nCode, wParam, lParam);
}

bool MouseHook::injectRawEventForTesting(int nCode, WPARAM wParam, const MSLLHOOKSTRUCT& data) {
    return lowLevelMouseProc(nCode, wParam, reinterpret_cast<LPARAM>(&data)) != 0;
}

} // namespace tools3000::core

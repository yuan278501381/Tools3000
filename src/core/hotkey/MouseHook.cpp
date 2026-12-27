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

MouseHook::MouseHook() {
    InputArbitrator::instance().setMouseStatsResetHook(&MouseHook::onFullscreenGesturesChangedReset);
}

MouseHook& MouseHook::instance() {
    static MouseHook inst;
    return inst;
}

MouseHook::~MouseHook() {
    InputArbitrator::instance().setMouseStatsResetHook(nullptr);
    uninstall();
}

void MouseHook::onFullscreenGesturesChangedReset() noexcept {
    instance().m_hasLastStatsPt.store(false, std::memory_order_release);
}

bool MouseHook::isPaused() const {
    return InputArbitrator::instance().hasContextBit(InputContextBits::kMousePaused);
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

void MouseHook::clearCallbacks() {
    InputArbitrator::instance().clearMouseSlots();
}

void MouseHook::uninstall() {
    // 1. 优先原子摘除全部鼠标仲裁槽位并注销全局 Windows 鼠标底层钩子，切断新事件进入
    InputArbitrator::instance().clearMouseSlots();

    if (HHOOK h = m_hookHandle.exchange(nullptr, std::memory_order_acq_rel)) {
        UnhookWindowsHookEx(h);
        LOG_INFO("全局独立输入线程鼠标钩子已卸载");
    }

    // 2. 通知并安全等待独立输入线程完全退出后再二次排空回收闭包，彻底杜绝钩子线程 UAF
    DWORD tid = m_threadId.exchange(0, std::memory_order_acq_rel);
    if (tid != 0) {
        PostThreadMessageW(tid, WM_QUIT, 0, 0);
    }
    if (m_inputThread.joinable()) {
        tools3000::core::joinWorkerWhilePumpingSentMessages(m_inputThread, 3000);
    }

    // 3. 输入线程已停摆，安全回收全部退役回调闭包
    clearCallbacks();
    m_lastRawMouseDevice.store(nullptr, std::memory_order_release);
    m_hasLastStatsPt.store(false, std::memory_order_release);
}

void MouseHook::fastDetachForOsShutdown() noexcept {
    InputArbitrator::instance().fastDetachForOsShutdown();

    if (HHOOK h = m_hookHandle.exchange(nullptr, std::memory_order_acq_rel)) {
        UnhookWindowsHookEx(h);
    }
    const DWORD tid = m_threadId.exchange(0, std::memory_order_acq_rel);
    if (tid != 0) {
        PostThreadMessageW(tid, WM_QUIT, 0, 0);
    }
}

void MouseHook::setPaused(bool paused) {
    InputArbitrator::instance().setContextBit(InputContextBits::kMousePaused, paused);
}

void MouseHook::setFullscreenSuspended(bool suspended) {
    InputArbitrator::instance().setContextBit(InputContextBits::kFullscreenGestures, suspended);
}

bool MouseHook::isFullscreenSuspended() const {
    return InputArbitrator::instance().hasContextBit(InputContextBits::kFullscreenGestures);
}

void MouseHook::setMouseActivityCallback(std::function<void(int, long, long)> cb) {
    auto& arb = InputArbitrator::instance();
    if (!cb) {
        arb.clearMouseSlot(MouseSlotId::MouseActivity);
        return;
    }
    arb.setMouseSlot(
        MouseSlotId::MouseActivity,
        [fn = std::move(cb)](int, WPARAM wParam, const MSLLHOOKSTRUCT& data) -> bool {
            int btn = -1;
            switch (wParam) {
                case WM_LBUTTONDOWN: btn = 0; break;
                case WM_RBUTTONDOWN: btn = 1; break;
                case WM_MBUTTONDOWN: btn = 2; break;
                default: return false;
            }
            fn(btn, data.pt.x, data.pt.y);
            return false;
        });
}

void MouseHook::setRawMoveCallback(MouseRawMoveCallback cb) {
    auto& arb = InputArbitrator::instance();
    if (!cb) {
        arb.clearMouseSlot(MouseSlotId::RawMove);
        return;
    }
    arb.setMouseSlot(
        MouseSlotId::RawMove,
        [fn = std::move(cb)](int, WPARAM, const MSLLHOOKSTRUCT& data) -> bool {
            fn(data.pt.x, data.pt.y);
            return false;
        });
}

void MouseHook::setOverlayWheelInterceptor(MouseHookRawCallback interceptor) {
    InputArbitrator::instance().setMouseSlot(MouseSlotId::OverlayWheel, std::move(interceptor));
}

void MouseHook::setHotZoneInterceptor(MouseHookRawCallback interceptor) {
    InputArbitrator::instance().setMouseSlot(MouseSlotId::HotZone, std::move(interceptor));
}

void MouseHook::setRegionDragInterceptor(MouseHookRawCallback interceptor) {
    InputArbitrator::instance().setMouseSlot(MouseSlotId::RegionDrag, std::move(interceptor));
}

void MouseHook::setMouseRemapInterceptor(MouseHookRawCallback interceptor) {
    InputArbitrator::instance().setMouseSlot(MouseSlotId::MouseRemap, std::move(interceptor));
}

void MouseHook::setLastRawMouseDevice(HANDLE hDevice) noexcept {
    m_lastRawMouseDevice.store(hDevice, std::memory_order_release);
}

HANDLE MouseHook::lastRawMouseDevice() const noexcept {
    return m_lastRawMouseDevice.load(std::memory_order_acquire);
}

void MouseHook::setPreInterceptor(MouseHookRawCallback interceptor) {
    InputArbitrator::instance().setMouseSlot(MouseSlotId::PreIntercept, std::move(interceptor));
}

void MouseHook::setInterceptor(MouseHookRawCallback interceptor) {
    InputArbitrator::instance().setMouseSlot(MouseSlotId::Gesture, std::move(interceptor));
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
    const bool isInjected = (data->flags & LLMHF_INJECTED) != 0;
    if (isInjected) {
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

    auto& arb = InputArbitrator::instance();
    struct ActiveMouseHookCallGuard {
        InputArbitrator& arbitrator;
        explicit ActiveMouseHookCallGuard(InputArbitrator& a) noexcept : arbitrator(a) {
            arbitrator.enterMouseHookCall();
        }
        ~ActiveMouseHookCallGuard() noexcept {
            arbitrator.leaveMouseHookCall();
        }
    } callGuard{arb};

    const uint64_t ctx = arb.contextBits();

    // 0. 长截图滚轮/点击手动接管观察（Slot 0：过滤注入，仅滚轮与左/右键按下）
    if (!isInjected &&
        (wParam == WM_MOUSEWHEEL || wParam == WM_MOUSEHWHEEL ||
         wParam == WM_LBUTTONDOWN || wParam == WM_RBUTTONDOWN)) {
        if (arb.dispatchMouseSlot(MouseSlotId::ScrollCaptureWheel, ctx, nCode, wParam, *data)) {
            return 1;
        }
    }

    // 1. 划词双击/拖拽翻译触发观察（Slot 1：过滤注入）
    if (!isInjected) {
        if (arb.dispatchMouseSlot(MouseSlotId::SelectionTranslateMouse, ctx, nCode, wParam, *data)) {
            return 1;
        }
    }

    // 2. 无焦点悬浮窗专属悬停滚轮拦截槽（Slot 2：仅 WM_MOUSEWHEEL / WM_MOUSEHWHEEL）
    if (wParam == WM_MOUSEWHEEL || wParam == WM_MOUSEHWHEEL) {
        if (arb.dispatchMouseSlot(MouseSlotId::OverlayWheel, ctx, nCode, wParam, *data)) {
            return 1;
        }
    }

    // 3. 屏幕触发角/贴边多模态交互拦截槽（Slot 3：仅离散按键与滚轮消息进入，WM_MOUSEMOVE 0 开销跳过）
    const bool isHotZoneInteractiveMsg =
        wParam == WM_LBUTTONDOWN || wParam == WM_LBUTTONUP ||
        wParam == WM_RBUTTONDOWN || wParam == WM_RBUTTONUP ||
        wParam == WM_MBUTTONDOWN || wParam == WM_MBUTTONUP ||
        wParam == WM_MOUSEWHEEL;
    if (isHotZoneInteractiveMsg) {
        if (arb.dispatchMouseSlot(MouseSlotId::HotZone, ctx, nCode, wParam, *data)) {
            return 1;
        }
    }

    // 4. 动作流轻量透明直框鼠标拖拽拦截器（Slot 4）
    if (arb.dispatchMouseSlot(MouseSlotId::RegionDrag, ctx, nCode, wParam, *data)) {
        return 1;
    }

    // 5. 统一鼠标按键映射拦截器（Slot 5：跳过 1000Hz WM_MOUSEMOVE）
    if (wParam != WM_MOUSEMOVE) {
        if (arb.dispatchMouseSlot(MouseSlotId::MouseRemap, ctx, nCode, wParam, *data)) {
            return 1;
        }
    }

    // 6. 高优先级前置拦截器（Slot 6：如电影放大活跃期 Ctrl+滚轮 调倍）
    if (arb.dispatchMouseSlot(MouseSlotId::PreIntercept, ctx, nCode, wParam, *data)) {
        return 1;
    }

    // 7. 上层鼠标手势引擎主拦截管线（Slot 7）
    if (arb.dispatchMouseSlot(MouseSlotId::Gesture, ctx, nCode, wParam, *data)) {
        return 1;
    }

    // 8. 高频鼠标移动极速零阻塞通知（通用流核心 + Slot 8 RawMove）
    constexpr uint64_t kMouseMotionBypassMask =
        InputContextBits::kMousePaused |
        InputContextBits::kFullscreenGestures |
        InputContextBits::kWindowPickerModal |
        InputContextBits::kSystemInterruptionMask;
    if (wParam == WM_MOUSEMOVE && (ctx & kMouseMotionBypassMask) == 0ULL) {
        tools3000::core::MouseStreamCore::instance().pushRawMove(data->pt.x, data->pt.y);
        (void)arb.dispatchMouseSlot(MouseSlotId::RawMove, ctx, nCode, wParam, *data);
    }

    // 9. 按钮按下活动回调（Slot 9 MouseActivity）
    if (pressedButton != -1) {
        (void)arb.dispatchMouseSlot(MouseSlotId::MouseActivity, ctx, nCode, wParam, *data);
    }

    return CallNextHookEx(h, nCode, wParam, lParam);
}

bool MouseHook::injectRawEventForTesting(int nCode, WPARAM wParam, const MSLLHOOKSTRUCT& data) {
    return lowLevelMouseProc(nCode, wParam, reinterpret_cast<LPARAM>(&data)) != 0;
}

} // namespace tools3000::core

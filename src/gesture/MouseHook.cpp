// ─────────────────────────────────────────────────────────────────────────────
// MouseHook.cpp — 低级鼠标钩子实现 (接入核心独立输入线程与无锁 SPSC 环形队列)
// ─────────────────────────────────────────────────────────────────────────────

#include "gesture/MouseHook.h"
#include "gesture/GestureAction.h"
#include "gesture/GestureInputPolicy.h"
#include "core/hotkey/InputArbitrator.h"
#include "core/hotkey/MouseHook.h"
#include "core/logger/Logger.h"
#include "core/utils/DpiUtils.h"

namespace tools3000::gesture {

MouseHook& MouseHook::instance() {
    static MouseHook inst;
    return inst;
}

bool MouseHook::install() {
    if (m_installed.load(std::memory_order_relaxed)) {
        return true;
    }

    // 接入全局单一输入源：确保核心库的独立高优先级输入线程已启动并挂载拦截器
    auto& coreHook = tools3000::core::MouseHook::instance();
    if (!coreHook.install()) {
        LOG_ERROR("安装核心鼠标输入线程失败");
        return false;
    }

    tools3000::core::InputArbitrator::instance().setMouseSlot(
        tools3000::core::MouseSlotId::Gesture,
        [this](int nCode, WPARAM wParam, const MSLLHOOKSTRUCT& data) -> bool {
            return handleRawMouseEvent(nCode, wParam, data);
        });

    m_installed.store(true, std::memory_order_release);
    LOG_INFO("手势低级鼠标钩子已接入全局单一输入源 (线程隔离 + 无锁 SPSC 环形队列已就绪)");
    return true;
}

void MouseHook::uninstall() {
    if (m_installed.load(std::memory_order_relaxed)) {
        tools3000::core::InputArbitrator::instance().clearMouseSlot(
            tools3000::core::MouseSlotId::Gesture);
        m_installed.store(false, std::memory_order_release);
        LOG_INFO("手势低级鼠标钩子已卸载拦截器");
    }
    clearAllSwallowUpFlags();
    m_triggerButtonDown.store(false, std::memory_order_release);
    m_activeTriggerDown.store(MouseEventType::Move, std::memory_order_release);
    m_isTracking.store(false, std::memory_order_release);
    m_triggerMovedBeyondStroke.store(false, std::memory_order_release);
    m_hardwareButtonMask.store(0, std::memory_order_release);
    m_recentBypassedGameHwnd.store(0, std::memory_order_release);
}

bool MouseHook::isInstalled() const {
    return m_installed.load(std::memory_order_relaxed) &&
           tools3000::core::MouseHook::instance().isInstalled();
}

void MouseHook::setPaused(bool paused) {
    m_paused.store(paused, std::memory_order_release);
    if (paused) {
        clearAllSwallowUpFlags();
        m_triggerButtonDown.store(false, std::memory_order_release);
        m_activeTriggerDown.store(MouseEventType::Move, std::memory_order_release);
        m_isTracking.store(false, std::memory_order_release);
        m_triggerMovedBeyondStroke.store(false, std::memory_order_release);
    }
    LOG_INFO("手势鼠标钩子暂停状态: paused={}", paused);
}

void MouseHook::clearSwallowUpForTrigger(MouseEventType downEvent) noexcept {
    switch (downEvent) {
        case MouseEventType::LeftDown:
            m_rockerSwallowLeftUp.store(false, std::memory_order_release);
            break;
        case MouseEventType::RightDown:
            m_rockerSwallowRightUp.store(false, std::memory_order_release);
            break;
        case MouseEventType::MiddleDown:
            m_rockerSwallowMiddleUp.store(false, std::memory_order_release);
            break;
        case MouseEventType::X1Down:
            m_suffixSwallowX1Up.store(false, std::memory_order_release);
            break;
        case MouseEventType::X2Down:
            m_suffixSwallowX2Up.store(false, std::memory_order_release);
            break;
        default:
            break;
    }
}

void MouseHook::enqueueLeftUpSyncIfNeeded(const MSLLHOOKSTRUCT& data) noexcept {
    if (!m_leftDownEnqueued.exchange(false, std::memory_order_acq_rel)) {
        return;
    }
    LARGE_INTEGER qpc;
    QueryPerformanceCounter(&qpc);
    const RawInputPacket packet{
        static_cast<uint32_t>(WM_LBUTTONUP) | kRawPacketHasLeftTruthFlag,
        static_cast<int32_t>(data.pt.x),
        static_cast<int32_t>(data.pt.y),
        static_cast<uint32_t>(data.mouseData),
        static_cast<uint64_t>(qpc.QuadPart)
    };
    m_rawRingBuffer.push(packet);
    notifyWorker();
}

bool MouseHook::resolveAuthoritativeLeftHold(bool allowHardwareVerify) noexcept {
    bool leftHeld = m_leftHoldActive.load(std::memory_order_acquire);
    if (leftHeld && allowHardwareVerify && isAsyncWorkerActive()) {
        const int logicalLeftVk = (GetSystemMetrics(SM_SWAPBUTTON) != 0) ? VK_RBUTTON : VK_LBUTTON;
        if ((GetAsyncKeyState(logicalLeftVk) & 0x8000) == 0) {
            m_leftHoldActive.store(false, std::memory_order_release);
            m_leftHoldMovedBeyondLimit.store(false, std::memory_order_release);
            m_leftDownEnqueued.store(false, std::memory_order_release);
            leftHeld = false;
        }
    }
    return leftHeld;
}

void MouseHook::clearSwallowUpForDownEvent(UINT msg, const MSLLHOOKSTRUCT& data) noexcept {
    switch (msg) {
        case WM_LBUTTONDOWN:
            m_rockerSwallowLeftUp.store(false, std::memory_order_release);
            break;
        case WM_RBUTTONDOWN:
            m_rockerSwallowRightUp.store(false, std::memory_order_release);
            break;
        case WM_MBUTTONDOWN:
            m_rockerSwallowMiddleUp.store(false, std::memory_order_release);
            break;
        case WM_XBUTTONDOWN:
            if (HIWORD(data.mouseData) == XBUTTON2) {
                m_suffixSwallowX2Up.store(false, std::memory_order_release);
            } else {
                m_suffixSwallowX1Up.store(false, std::memory_order_release);
            }
            break;
        default:
            break;
    }
}

void MouseHook::clearAllSwallowUpFlags() noexcept {
    m_rockerSwallowLeftUp.store(false, std::memory_order_release);
    m_rockerSwallowRightUp.store(false, std::memory_order_release);
    m_rockerSwallowMiddleUp.store(false, std::memory_order_release);
    m_suffixSwallowX1Up.store(false, std::memory_order_release);
    m_suffixSwallowX2Up.store(false, std::memory_order_release);
    m_leftHoldActive.store(false, std::memory_order_release);
    m_leftHoldMovedBeyondLimit.store(false, std::memory_order_release);
    m_leftDownEnqueued.store(false, std::memory_order_release);
}

void MouseHook::setEventCallback(MouseEventCallback callback) {
    std::lock_guard lock(m_callbackMutex);
    m_callback = callback;
    if (callback) {
        m_callbackHolder = std::make_unique<MouseEventCallback>(std::move(callback));
        m_atomicCallback.store(m_callbackHolder.get(), std::memory_order_release);
        m_hasCallback.store(true, std::memory_order_release);
    } else {
        m_hasCallback.store(false, std::memory_order_release);
        m_atomicCallback.store(nullptr, std::memory_order_release);
        m_callbackHolder.reset();
    }
}

void MouseHook::setFaultCallback(MouseHookFaultCallback callback) {
    std::lock_guard lock(m_callbackMutex);
    m_faultCallback = std::move(callback);
}

void MouseHook::setTriggerMode(TriggerMode mode) {
    m_configuredTriggerMode.store(mode, std::memory_order_release);
    LOG_INFO("鼠标手势触发模式已更新: mode={}", static_cast<int>(mode));
}

void MouseHook::setTriggerButton(MouseEventType downEvent) {
    if (downEvent == MouseEventType::MiddleDown) {
        setTriggerMode(TriggerMode::MiddleOnly);
    } else {
        setTriggerMode(TriggerMode::RightOnly);
    }
    m_configuredTriggerDown.store(downEvent, std::memory_order_release);
}

void MouseHook::setBoundStrokeSuffixMask(uint32_t mask) noexcept {
    m_boundStrokeSuffixMask.store(mask, std::memory_order_release);
}

uint32_t MouseHook::boundStrokeSuffixMask() const noexcept {
    return m_boundStrokeSuffixMask.load(std::memory_order_acquire);
}

void MouseHook::resetTriggerState(bool preserveHeldAuxiliarySwallow) noexcept {
    const uint32_t prevHwMask = m_hardwareButtonMask.load(std::memory_order_acquire);
    m_triggerButtonDown.store(false, std::memory_order_release);
    m_activeTriggerDown.store(MouseEventType::Move, std::memory_order_release);
    m_isTracking.store(false, std::memory_order_release);
    m_triggerMovedBeyondStroke.store(false, std::memory_order_release);

    const bool pausedNow = m_paused.load(std::memory_order_acquire);
    auto shouldKeepSwallow = [&](uint32_t maskBit, int vk) noexcept -> bool {
        if (pausedNow || (prevHwMask & maskBit) == 0) {
            return false;
        }
        if (preserveHeldAuxiliarySwallow) {
            return true;
        }
        return (GetAsyncKeyState(vk) & 0x8000) != 0;
    };

    if (!shouldKeepSwallow(1u << 4, VK_LBUTTON)) {
        m_rockerSwallowLeftUp.store(false, std::memory_order_release);
        m_leftHoldActive.store(false, std::memory_order_release);
        m_leftHoldMovedBeyondLimit.store(false, std::memory_order_release);
        m_leftDownEnqueued.store(false, std::memory_order_release);
    }
    if (!shouldKeepSwallow(1u << 0, VK_RBUTTON)) {
        m_rockerSwallowRightUp.store(false, std::memory_order_release);
    }
    if (!shouldKeepSwallow(1u << 1, VK_MBUTTON)) {
        m_rockerSwallowMiddleUp.store(false, std::memory_order_release);
    }
    if (!shouldKeepSwallow(1u << 2, VK_XBUTTON1)) {
        m_suffixSwallowX1Up.store(false, std::memory_order_release);
    }
    if (!shouldKeepSwallow(1u << 3, VK_XBUTTON2)) {
        m_suffixSwallowX2Up.store(false, std::memory_order_release);
    }
    m_hardwareButtonMask.store(0, std::memory_order_release);
    m_cachedForegroundWindow = nullptr;
    m_cachedModifiers = 0;
    m_cachedEdgeZone = ScreenEdgeZone::None;
    m_cachedIsTopEdge = false;
}

std::vector<RawInputPacket> MouseHook::drainRawPackets(size_t maxCount) {
    std::vector<RawInputPacket> packets;
    packets.reserve(std::min(maxCount, m_rawRingBuffer.size()));
    RawInputPacket pkt;
    while (packets.size() < maxCount && m_rawRingBuffer.pop(pkt)) {
        packets.push_back(pkt);
    }
    return packets;
}

std::vector<MouseEvent> MouseHook::drainEvents(size_t maxCount) {
    std::vector<MouseEvent> events;
    events.reserve(std::min(maxCount, m_rawRingBuffer.size()));
    RawInputPacket pkt;
    while (events.size() < maxCount && m_rawRingBuffer.pop(pkt)) {
        MouseEvent ev{};
        ev.position = {pkt.x, pkt.y};
        ev.timestamp = std::chrono::steady_clock::now();
        ev.downWasSuppressed = (pkt.message & kRawPacketDownSuppressedFlag) != 0;
        ev.hasLeftHoldTruth = (pkt.message & kRawPacketHasLeftTruthFlag) != 0;
        ev.leftHoldTruth = (pkt.message & kRawPacketLeftHoldTruthFlag) != 0;
        switch (pkt.message & kRawPacketMessageMask) {
            case WM_MOUSEMOVE: ev.type = MouseEventType::Move; break;
            case WM_RBUTTONDOWN: ev.type = MouseEventType::RightDown; break;
            case WM_RBUTTONUP: ev.type = MouseEventType::RightUp; break;
            case WM_MBUTTONDOWN: ev.type = MouseEventType::MiddleDown; break;
            case WM_MBUTTONUP: ev.type = MouseEventType::MiddleUp; break;
            case WM_LBUTTONDOWN: ev.type = MouseEventType::LeftDown; break;
            case WM_LBUTTONUP: ev.type = MouseEventType::LeftUp; break;
            case WM_XBUTTONDOWN: ev.type = (HIWORD(pkt.mouseData) == XBUTTON2) ? MouseEventType::X2Down : MouseEventType::X1Down; break;
            case WM_XBUTTONUP: ev.type = (HIWORD(pkt.mouseData) == XBUTTON2) ? MouseEventType::X2Up : MouseEventType::X1Up; break;
            case WM_MOUSEWHEEL: ev.type = (static_cast<short>(HIWORD(pkt.mouseData)) > 0) ? MouseEventType::WheelUp : MouseEventType::WheelDown; break;
            default: continue;
        }
        events.push_back(ev);
    }
    return events;
}

static ScreenEdgeZone detectScreenEdgeZone(POINT pt, int toleranceDp = 4) {
    HMONITOR hMon = MonitorFromPoint(pt, MONITOR_DEFAULTTONEAREST);
    if (!hMon) return ScreenEdgeZone::None;
    MONITORINFO mi = { sizeof(mi) };
    if (!GetMonitorInfoW(hMon, &mi)) return ScreenEdgeZone::None;
    // dpi-ssot: physical-coord (screen edge tolerance in physical pixels)
    const float dpiScale = tools3000::core::dpi::scaleForMonitor(hMon);
    const int tolerance = tools3000::core::dpi::scaleMetric(toleranceDp, dpiScale);
    const RECT& rc = mi.rcMonitor;
    if (pt.y <= rc.top + tolerance) return ScreenEdgeZone::Top;
    if (pt.y >= rc.bottom - 1 - tolerance) return ScreenEdgeZone::Bottom;
    if (pt.x <= rc.left + tolerance) return ScreenEdgeZone::Left;
    if (pt.x >= rc.right - 1 - tolerance) return ScreenEdgeZone::Right;
    return ScreenEdgeZone::None;
}

ScreenEdgeZone MouseHook::getActiveScreenEdgeZone(POINT pt, MouseEventType type) const {
    const ScreenEdgeZone rawZone = detectScreenEdgeZone(pt);
    if (rawZone == ScreenEdgeZone::None) {
        return ScreenEdgeZone::None;
    }

    const uint32_t mask = m_activeTriggerMask.load(std::memory_order_relaxed);
    const bool isWheel = (type == MouseEventType::WheelUp || type == MouseEventType::WheelDown);

    switch (rawZone) {
        case ScreenEdgeZone::Top: {
            if (isWheel) {
                return (mask & GestureTriggerMask::EdgeTopWheel) ? ScreenEdgeZone::Top : ScreenEdgeZone::None;
            }
            if (type == MouseEventType::RightDown) {
                return ((mask & GestureTriggerMask::EdgeTopSlide) || (mask & GestureTriggerMask::EdgeTopRight))
                    ? ScreenEdgeZone::Top : ScreenEdgeZone::None;
            }
            if (type == MouseEventType::MiddleDown) {
                return ((mask & GestureTriggerMask::EdgeTopSlide) ||
                        (mask & GestureTriggerMask::EdgeTopMiddle) ||
                        (mask & GestureTriggerMask::EdgeTopMiddleClick))
                    ? ScreenEdgeZone::Top : ScreenEdgeZone::None;
            }
            if (type == MouseEventType::LeftDown) {
                return ((mask & GestureTriggerMask::EdgeTopSlide) || (mask & GestureTriggerMask::EdgeTopLeft) || (mask & GestureTriggerMask::Left))
                    ? ScreenEdgeZone::Top : ScreenEdgeZone::None;
            }
            const uint32_t topMask = GestureTriggerMask::EdgeTopSlide | GestureTriggerMask::EdgeTopWheel |
                                     GestureTriggerMask::EdgeTopRight | GestureTriggerMask::EdgeTopMiddle |
                                     GestureTriggerMask::EdgeTopLeft | GestureTriggerMask::EdgeTopMiddleClick;
            return (mask & topMask) ? ScreenEdgeZone::Top : ScreenEdgeZone::None;
        }
        case ScreenEdgeZone::Bottom: {
            if (isWheel) {
                return (mask & GestureTriggerMask::EdgeBottomWheel) ? ScreenEdgeZone::Bottom : ScreenEdgeZone::None;
            }
            if (type == MouseEventType::MiddleDown) {
                return (mask & (GestureTriggerMask::EdgeBottomSlide | GestureTriggerMask::EdgeBottomMiddleClick))
                    ? ScreenEdgeZone::Bottom : ScreenEdgeZone::None;
            }
            const uint32_t bottomMask = (type == MouseEventType::LeftDown)
                ? (GestureTriggerMask::EdgeBottomSlide | GestureTriggerMask::Left)
                : (type == MouseEventType::Move
                    ? (GestureTriggerMask::EdgeBottomSlide | GestureTriggerMask::EdgeBottomMiddleClick)
                    : GestureTriggerMask::EdgeBottomSlide);
            return (mask & bottomMask) ? ScreenEdgeZone::Bottom : ScreenEdgeZone::None;
        }
        case ScreenEdgeZone::Left: {
            if (isWheel) {
                return (mask & GestureTriggerMask::EdgeLeftWheel) ? ScreenEdgeZone::Left : ScreenEdgeZone::None;
            }
            if (type == MouseEventType::MiddleDown) {
                return (mask & (GestureTriggerMask::EdgeLeftSlide | GestureTriggerMask::EdgeLeftMiddleClick))
                    ? ScreenEdgeZone::Left : ScreenEdgeZone::None;
            }
            const uint32_t leftMask = (type == MouseEventType::LeftDown)
                ? (GestureTriggerMask::EdgeLeftSlide | GestureTriggerMask::Left)
                : (type == MouseEventType::Move
                    ? (GestureTriggerMask::EdgeLeftSlide | GestureTriggerMask::EdgeLeftWheel | GestureTriggerMask::EdgeLeftMiddleClick)
                    : GestureTriggerMask::EdgeLeftSlide);
            return (mask & leftMask) ? ScreenEdgeZone::Left : ScreenEdgeZone::None;
        }
        case ScreenEdgeZone::Right: {
            if (isWheel) {
                return (mask & GestureTriggerMask::EdgeRightWheel) ? ScreenEdgeZone::Right : ScreenEdgeZone::None;
            }
            if (type == MouseEventType::MiddleDown) {
                return (mask & (GestureTriggerMask::EdgeRightSlide | GestureTriggerMask::EdgeRightMiddleClick))
                    ? ScreenEdgeZone::Right : ScreenEdgeZone::None;
            }
            const uint32_t rightMask = (type == MouseEventType::LeftDown)
                ? (GestureTriggerMask::EdgeRightSlide | GestureTriggerMask::Left)
                : (type == MouseEventType::Move
                    ? (GestureTriggerMask::EdgeRightSlide | GestureTriggerMask::EdgeRightWheel | GestureTriggerMask::EdgeRightMiddleClick)
                    : GestureTriggerMask::EdgeRightSlide);
            return (mask & rightMask) ? ScreenEdgeZone::Right : ScreenEdgeZone::None;
        }
        default:
            return ScreenEdgeZone::None;
    }
}

bool MouseHook::handleRawMouseEvent(int nCode, WPARAM wParam, const MSLLHOOKSTRUCT& data) {
    if (nCode < 0) return false;
    if (data.flags & LLMHF_INJECTED) {
        // 统一委托核心 MouseHook 单一事实源裁决：永远拦截自身补发自环，按策略兼容虚拟机/远控或测试注入 (#141)
        if (!tools3000::core::MouseHook::instance().shouldAcceptInjectedMouseEvent(data.dwExtraInfo)) {
            return false;
        }
    }

    // 实时同步物理/触控板按键真实按下掩码（不受 cancelTracking/resetTriggerState 重置影响），
    // 确保 GestureEngine 异步补发 DOWN 时可精确校验物理按键是否已抬起，彻底根除孤立 RIGHTDOWN 导致触控板四指手势失效
    switch (wParam) {
        case WM_RBUTTONDOWN: m_hardwareButtonMask.fetch_or(1u << 0, std::memory_order_release); break;
        case WM_RBUTTONUP:   m_hardwareButtonMask.fetch_and(~(1u << 0), std::memory_order_release); break;
        case WM_MBUTTONDOWN: m_hardwareButtonMask.fetch_or(1u << 1, std::memory_order_release); break;
        case WM_MBUTTONUP:   m_hardwareButtonMask.fetch_and(~(1u << 1), std::memory_order_release); break;
        case WM_XBUTTONDOWN: m_hardwareButtonMask.fetch_or((HIWORD(data.mouseData) == XBUTTON2) ? (1u << 3) : (1u << 2), std::memory_order_release); break;
        case WM_XBUTTONUP:   m_hardwareButtonMask.fetch_and(~((HIWORD(data.mouseData) == XBUTTON2) ? (1u << 3) : (1u << 2)), std::memory_order_release); break;
        case WM_LBUTTONDOWN: m_hardwareButtonMask.fetch_or(1u << 4, std::memory_order_release); break;
        case WM_LBUTTONUP:   m_hardwareButtonMask.fetch_and(~(1u << 4), std::memory_order_release); break;
        default: break;
    }

    // 0a-guard. 暂停态绝对直通：清零任意残留配对抬起吞噬标志并 0ms 放行，绝不吞掉正常按键配对 UP
    if (m_paused.load(std::memory_order_acquire)) {
        clearSwallowUpForDownEvent(static_cast<UINT>(wParam), data);
        if (wParam == WM_LBUTTONDOWN || wParam == WM_LBUTTONUP) {
            m_leftHoldActive.store(false, std::memory_order_release);
            m_leftHoldMovedBeyondLimit.store(false, std::memory_order_release);
        }
        if (wParam == WM_LBUTTONUP) {
            enqueueLeftUpSyncIfNeeded(data);
        }
        if (wParam == WM_LBUTTONUP || wParam == WM_RBUTTONUP ||
            wParam == WM_MBUTTONUP || wParam == WM_XBUTTONUP) {
            clearAllSwallowUpFlags();
        }
        return false;
    }

    // 0a. 双键摇杆与轨迹末端后缀配对按键抬起优先消费：确保被消费的左键/中键/右键/侧键按下一定与配对抬起成对吞掉，绝不泄漏孤立 UP
    const bool swallowPairedXUp = (wParam == WM_XBUTTONUP) &&
        ((HIWORD(data.mouseData) == XBUTTON2)
            ? m_suffixSwallowX2Up.exchange(false, std::memory_order_acq_rel)
            : m_suffixSwallowX1Up.exchange(false, std::memory_order_acq_rel));
    if ((wParam == WM_LBUTTONUP && m_rockerSwallowLeftUp.exchange(false, std::memory_order_acq_rel)) ||
        (wParam == WM_RBUTTONUP && m_rockerSwallowRightUp.exchange(false, std::memory_order_acq_rel)) ||
        (wParam == WM_MBUTTONUP && m_rockerSwallowMiddleUp.exchange(false, std::memory_order_acq_rel)) ||
        swallowPairedXUp) {
        if (wParam == WM_LBUTTONUP) {
            m_leftHoldActive.store(false, std::memory_order_release);
            m_leftHoldMovedBeyondLimit.store(false, std::memory_order_release);
            m_leftDownEnqueued.store(false, std::memory_order_release);
        }
        const bool pairedLeftTruth = (wParam == WM_LBUTTONUP) ? false : resolveAuthoritativeLeftHold(true);
        LARGE_INTEGER qpc;
        QueryPerformanceCounter(&qpc);
        const RawInputPacket packet{
            (static_cast<uint32_t>(wParam) & kRawPacketMessageMask) |
                kRawPacketDownSuppressedFlag |
                kRawPacketHasLeftTruthFlag |
                (pairedLeftTruth ? kRawPacketLeftHoldTruthFlag : 0u),
            static_cast<int32_t>(data.pt.x),
            static_cast<int32_t>(data.pt.y),
            static_cast<uint32_t>(data.mouseData),
            static_cast<uint64_t>(qpc.QuadPart)
        };
        m_rawRingBuffer.push(packet);
        notifyWorker();
        return true;
    }

    const bool triggerDownBefore = m_triggerButtonDown.load(std::memory_order_relaxed);
    const bool trackingBefore = m_isTracking.load(std::memory_order_relaxed);
    const bool inScreenRecord = m_screenRecordMode.load(std::memory_order_acquire);

    // 0b-wheel. 滚轮热路径微秒直通：未处于手势按住/追踪态且未绑定屏幕边缘滚轮（或光标不在已绑定边缘）时，
    // 直接 O(1) 放行，跳过 classifyGestureHookPoint 全顶层窗口扫描与后台工作线程无效唤醒。
    if (wParam == WM_MOUSEWHEEL && !triggerDownBefore && !trackingBefore) {
        const uint32_t activeMask = m_activeTriggerMask.load(std::memory_order_relaxed);
        if ((activeMask & GestureTriggerMask::AnyEdgeWheel) == 0) {
            return false;
        }
        const short wheelDelta = static_cast<short>(HIWORD(data.mouseData));
        const MouseEventType wheelType = (wheelDelta > 0) ? MouseEventType::WheelUp : MouseEventType::WheelDown;
        if (getActiveScreenEdgeZone(data.pt, wheelType) == ScreenEdgeZone::None) {
            return false;
        }
    }

    // 0b. 实时维护双键摇杆与轨迹末端后缀位移护栏（O(1) 纯整数计算，零系统调用，零 1000Hz 入队开销）
    bool leftJustExceededRockerLimit = false;
    if (wParam == WM_LBUTTONUP) {
        m_leftHoldActive.store(false, std::memory_order_release);
        m_leftHoldMovedBeyondLimit.store(false, std::memory_order_release);
    } else if (wParam == WM_MOUSEMOVE) {
        if (triggerDownBefore && !m_triggerMovedBeyondStroke.load(std::memory_order_relaxed)) {
            const int64_t dx = static_cast<int64_t>(data.pt.x) - static_cast<int64_t>(m_triggerDownStartX.load(std::memory_order_relaxed));
            const int64_t dy = static_cast<int64_t>(data.pt.y) - static_cast<int64_t>(m_triggerDownStartY.load(std::memory_order_relaxed));
            const int64_t thresh = static_cast<int64_t>((std::max)(8, m_rockerDragThresholdPx.load(std::memory_order_relaxed)));
            if (dx * dx + dy * dy >= thresh * thresh) {
                m_triggerMovedBeyondStroke.store(true, std::memory_order_release);
            }
        }
        if (m_leftHoldActive.load(std::memory_order_relaxed) &&
            !m_leftHoldMovedBeyondLimit.load(std::memory_order_relaxed)) {
            const POINT startPt{
                m_leftHoldStartX.load(std::memory_order_relaxed),
                m_leftHoldStartY.load(std::memory_order_relaxed)
            };
            if (!isWithinRockerLeftMoveLimit(startPt, data.pt)) {
                m_leftHoldMovedBeyondLimit.store(true, std::memory_order_release);
                leftJustExceededRockerLimit = true;
            }
        }
    }

    // 0c. 按住修饰键临时放行 (bypassModifier)：最高优先级直通原生行为，优先于修饰键手势前缀与摇杆
    if (!inScreenRecord && !triggerDownBefore && !trackingBefore && wParam != WM_MOUSEMOVE) {
        const auto bypassMod = static_cast<GestureBypassModifier>(
            m_bypassModifierCode.load(std::memory_order_acquire));
        if (bypassMod != GestureBypassModifier::None && isBypassModifierPhysicallyPressed(bypassMod)) {
            clearSwallowUpForDownEvent(static_cast<UINT>(wParam), data);
            if (wParam == WM_LBUTTONDOWN) {
                m_leftHoldActive.store(false, std::memory_order_release);
                m_leftHoldMovedBeyondLimit.store(false, std::memory_order_release);
            } else if (wParam == WM_LBUTTONUP) {
                enqueueLeftUpSyncIfNeeded(data);
            }
            return false;
        }
    }

    // 0. 自身交互浮层豁免 + 任务栏/桌面/系统托盘溢出区/缩略图/弹出菜单 0ms 原生放行：
    // 仅在潜在手势触发键按下/滚轮瞬间执行单次轻量命中检查（1000Hz WM_MOUSEMOVE 零开销），
    // 确保 Windows 10/11 任务栏、禁用右键的桌面、托盘菜单与自身交互浮层 100% 物理原生直达。
    const bool isPotentialGestureTrigger =
        (wParam == WM_RBUTTONDOWN || wParam == WM_MBUTTONDOWN ||
         wParam == WM_XBUTTONDOWN || wParam == WM_MOUSEWHEEL ||
         (wParam == WM_LBUTTONDOWN &&
          (m_activeTriggerMask.load(std::memory_order_relaxed) &
           (GestureTriggerMask::Left | GestureTriggerMask::EdgeTopLeft | GestureTriggerMask::AnyEdge)) != 0));
    if (isPotentialGestureTrigger && !triggerDownBefore && !trackingBefore) {
        const auto ptClass = classifyGestureHookPoint(data.pt);
        const uintptr_t recentGame = m_recentBypassedGameHwnd.load(std::memory_order_acquire);
        const bool isRecentBypassedGame =
            (recentGame != 0 && ptClass.rootHwnd != nullptr &&
             reinterpret_cast<uintptr_t>(ptClass.rootHwnd) == recentGame);
        if (shouldBypassHookForTargetWindow(
                ptClass.isExemptOverlay,
                ptClass.isTransientShellMenu,
                ptClass.isTaskbarHost,
                wParam,
                m_bypassTaskbarRightClick.load(std::memory_order_acquire),
                m_bypassTaskbarMiddleClick.load(std::memory_order_acquire),
                m_bypassTaskbarAll.load(std::memory_order_acquire),
                ptClass.isDesktopHost,
                m_bypassDesktopRightClick.load(std::memory_order_acquire),
                m_bypassDesktopMiddleClick.load(std::memory_order_acquire),
                m_bypassDesktopAll.load(std::memory_order_acquire),
                isRecentBypassedGame)) {
            clearSwallowUpForDownEvent(static_cast<UINT>(wParam), data);
            if (wParam == WM_LBUTTONDOWN) {
                m_leftHoldActive.store(false, std::memory_order_release);
                m_leftHoldMovedBeyondLimit.store(false, std::memory_order_release);
            }
            return false;
        }
    }

    // 0d. HIGH-26 & #331: 当前前台窗口命中全屏独占游戏、远控/虚拟机客户端、ScopeRule::Disable 禁用名单，
    // 专业右键密集软件(CAD/UG/EDA/3D) / 自定义单应用禁用右键，或命中 SendInput 拦截熔断直通位时，
    // O(1) 读取无锁原子标志直接 CallNextHookEx 0ms 原生放行，绝不吞掉物理按下，也绝不入队绘制轨迹
    if (!triggerDownBefore && !trackingBefore && shouldBypassAtPoint(data.pt, wParam, data.mouseData)) {
        // 远控/虚拟机客户端免打扰豁免通道：普通右键继续 0ms 原生直通客户机，
        // 但若用户显式启用了屏幕边缘独立滚轮（如顶边滚轮切虚拟桌面）且光标在屏幕极边 4px，放行边缘滚轮切回宿主机。
        bool allowRemoteEdgeWheel = false;
        if (wParam == WM_MOUSEWHEEL && m_bypassAllowEdgeWheel.load(std::memory_order_acquire)) {
            const short delta = static_cast<short>(HIWORD(data.mouseData));
            const MouseEventType wheelType = (delta > 0) ? MouseEventType::WheelUp : MouseEventType::WheelDown;
            allowRemoteEdgeWheel = (getActiveScreenEdgeZone(data.pt, wheelType) != ScreenEdgeZone::None);
        }
        // 非全量绕行且未触发中键 SendInput 熔断时，
        // 只要当前光标落在已启用且未在当前前台禁用的屏幕极边中键单击区，依然放行边缘中键单击进入追踪。
        bool allowEdgeMiddleClick = false;
        if (!m_bypassHook.load(std::memory_order_acquire) &&
            wParam == WM_MBUTTONDOWN &&
            (m_reinjectBlockedButtonMask.load(std::memory_order_acquire) & GestureTriggerMask::Middle) == 0) {
            const uint32_t mask = m_activeTriggerMask.load(std::memory_order_relaxed);
            if ((mask & GestureTriggerMask::AnyEdgeMiddleClick) != 0) {
                const ScreenEdgeZone zone = getActiveScreenEdgeZone(data.pt, MouseEventType::MiddleDown);
                const uint32_t edgeBit = edgeMiddleClickMaskForZone(zone);
                if (edgeBit != GestureTriggerMask::None &&
                    (mask & edgeBit) != 0 &&
                    (m_bypassButtonMask.load(std::memory_order_acquire) & edgeBit) == 0) {
                    allowEdgeMiddleClick = true;
                }
            }
        }
        if (!allowRemoteEdgeWheel && !allowEdgeMiddleClick) {
            clearSwallowUpForDownEvent(static_cast<UINT>(wParam), data);
            if (wParam == WM_LBUTTONDOWN) {
                m_leftHoldActive.store(false, std::memory_order_release);
                m_leftHoldMovedBeyondLimit.store(false, std::memory_order_release);
            } else if (wParam == WM_LBUTTONUP) {
                enqueueLeftUpSyncIfNeeded(data);
            }
            return false;
        }
    }

    // 1. 纯原子无锁状态机判定拦截策略 (完全消除所有互斥锁与 Win32 同步系统调用)
    const bool gestureEnabled = !m_paused.load(std::memory_order_relaxed);
    const uint32_t boundSuffixMask = m_boundStrokeSuffixMask.load(std::memory_order_acquire);
    bool shouldCapture = false;
    bool wasTriggerDown = false;
    bool rockerRightLeftTriggered = false;
    auto checkTriggerMovedBeyond = [&](bool activeTracking) noexcept -> bool {
        bool movedBeyond = m_triggerMovedBeyondStroke.load(std::memory_order_acquire);
        if (activeTracking && !movedBeyond) {
            const int64_t rdx = static_cast<int64_t>(data.pt.x) -
                                static_cast<int64_t>(m_triggerDownStartX.load(std::memory_order_relaxed));
            const int64_t rdy = static_cast<int64_t>(data.pt.y) -
                                static_cast<int64_t>(m_triggerDownStartY.load(std::memory_order_relaxed));
            const int64_t thresh = static_cast<int64_t>(
                (std::max)(8, m_rockerDragThresholdPx.load(std::memory_order_relaxed)));
            if (rdx * rdx + rdy * rdy >= thresh * thresh) {
                movedBeyond = true;
                m_triggerMovedBeyondStroke.store(true, std::memory_order_release);
            }
        }
        return movedBeyond;
    };

    switch (wParam) {
        case WM_MOUSEMOVE: {
            shouldCapture = false; // 鼠标移动绝不拦截，保障原生指针 144Hz+ 极致跟手
            break;
        }
        case WM_RBUTTONDOWN: {
            wasTriggerDown = m_triggerButtonDown.load(std::memory_order_relaxed);
            const MouseEventType activeTrigger = m_activeTriggerDown.load(std::memory_order_relaxed);
            if (wasTriggerDown && activeTrigger != MouseEventType::RightDown) {
                const bool movedBeyond = checkTriggerMovedBeyond(true);
                if (gestureEnabled &&
                    canTriggerStrokeSuffix(
                        boundSuffixMask,
                        activeTrigger,
                        MouseEventType::RightDown,
                        movedBeyond,
                        inScreenRecord)) {
                    m_rockerSwallowRightUp.store(true, std::memory_order_release);
                    shouldCapture = true;
                    break;
                }
                m_rockerSwallowRightUp.store(false, std::memory_order_release);
                m_triggerButtonDown.store(false, std::memory_order_release);
                m_activeTriggerDown.store(MouseEventType::Move, std::memory_order_release);
                m_triggerMovedBeyondStroke.store(false, std::memory_order_release);
                shouldCapture = false;
                break;
            }

            const uint32_t mask = m_activeTriggerMask.load(std::memory_order_relaxed);
            // 双键摇杆路径 B (LButton+RClick)：按住左键且位移 < 6px 时按下右键；
            // 屏幕录制模式下无论全局开关是否已开启或是否已绑定，只要允许右键触发即支持实时录得 LButton+RClick
            const bool rockerReadyForLeftRight =
                inScreenRecord
                    ? ((mask & GestureTriggerMask::Right) != 0)
                    : m_rockerEnabled.load(std::memory_order_acquire);
            if (gestureEnabled &&
                !wasTriggerDown &&
                rockerReadyForLeftRight &&
                resolveAuthoritativeLeftHold(true)) {
                const POINT leftStart{
                    m_leftHoldStartX.load(std::memory_order_relaxed),
                    m_leftHoldStartY.load(std::memory_order_relaxed)
                };
                const bool withinLimit = !m_leftHoldMovedBeyondLimit.load(std::memory_order_acquire) &&
                                         isWithinRockerLeftMoveLimit(leftStart, data.pt);
                const bool leftRightAllowed =
                    inScreenRecord || m_rockerLeftRightBound.load(std::memory_order_acquire);
                if (canTriggerLeftRightRocker(
                        true,
                        leftRightAllowed,
                        true,
                        withinLimit,
                        false)) {
                    if (!inScreenRecord && consumeIgnoreNext()) {
                        clearSwallowUpForDownEvent(static_cast<UINT>(wParam), data);
                        return false;
                    }
                    m_rockerSwallowRightUp.store(true, std::memory_order_release);
                    shouldCapture = true;
                    break;
                }
                // 左键按住但未绑定 LButton+RClick 或移动已 >= 6px：100% 透传原右键行为，绝不误启普通右键手势
                m_rockerSwallowRightUp.store(false, std::memory_order_release);
                shouldCapture = false;
                break;
            }

            m_rockerSwallowRightUp.store(false, std::memory_order_release);
            const auto mode = m_configuredTriggerMode.load(std::memory_order_relaxed);
            const bool rightAllowed =
                ((mask & GestureTriggerMask::Right) != 0) ||
                (((mask & GestureTriggerMask::AnyEdge) != 0) &&
                 getActiveScreenEdgeZone(data.pt, MouseEventType::RightDown) != ScreenEdgeZone::None);
            const bool modeAllowed = (mode == TriggerMode::RightOnly || mode == TriggerMode::Both || mode == TriggerMode::All);
            if (gestureEnabled && !wasTriggerDown && rightAllowed && modeAllowed) {
                if (!inScreenRecord && consumeIgnoreNext()) {
                    return false;
                }
                m_triggerDownStartX.store(static_cast<int32_t>(data.pt.x), std::memory_order_relaxed);
                m_triggerDownStartY.store(static_cast<int32_t>(data.pt.y), std::memory_order_relaxed);
                m_triggerMovedBeyondStroke.store(false, std::memory_order_release);
                m_activeTriggerDown.store(MouseEventType::RightDown, std::memory_order_release);
                m_triggerButtonDown.store(true, std::memory_order_release);
                shouldCapture = true;
            }
            break;
        }
        case WM_RBUTTONUP: {
            if (m_triggerButtonDown.load(std::memory_order_acquire) &&
                m_activeTriggerDown.load(std::memory_order_acquire) == MouseEventType::RightDown) {
                shouldCapture = gestureEnabled;
                m_triggerButtonDown.store(false, std::memory_order_release);
                m_activeTriggerDown.store(MouseEventType::Move, std::memory_order_release);
                m_triggerMovedBeyondStroke.store(false, std::memory_order_release);
            } else {
                shouldCapture = false;
            }
            break;
        }
        case WM_MBUTTONDOWN: {
            wasTriggerDown = m_triggerButtonDown.load(std::memory_order_relaxed);
            const MouseEventType activeTrigger = m_activeTriggerDown.load(std::memory_order_relaxed);
            const bool rightTracking = wasTriggerDown && (activeTrigger == MouseEventType::RightDown);
            const bool movedBeyond = checkTriggerMovedBeyond(wasTriggerDown);
            // 双键摇杆路径 C (RButton+MClick)：按住右键且尚未划成有效拖拽手势前按下中键；
            // 屏幕录制模式下无论全局开关是否已开启或规则是否已绑定，均允许即时录得 RButton+MClick
            const bool rockerEnabledNow =
                gestureEnabled && (inScreenRecord || m_rockerEnabled.load(std::memory_order_acquire));
            const bool rightMiddleAllowed =
                inScreenRecord || m_rockerRightMiddleBound.load(std::memory_order_acquire);
            if (canTriggerRightMiddleRocker(
                    rockerEnabledNow,
                    rightMiddleAllowed,
                    rightTracking,
                    movedBeyond,
                    false)) {
                m_rockerSwallowMiddleUp.store(true, std::memory_order_release);
                shouldCapture = true;
                // 保持 m_triggerButtonDown / m_activeTriggerDown 为 RightDown，支持按住右键连点多下中键并在松开右键时吞掉右键菜单
                break;
            }
            // 轨迹末端后缀 (+MClick)：任意非中键主触发键已划过阈值时轻点中键
            if (gestureEnabled && wasTriggerDown && activeTrigger != MouseEventType::MiddleDown &&
                canTriggerStrokeSuffix(
                    boundSuffixMask,
                    activeTrigger,
                    MouseEventType::MiddleDown,
                    movedBeyond,
                    inScreenRecord)) {
                m_rockerSwallowMiddleUp.store(true, std::memory_order_release);
                shouldCapture = true;
                break;
            }

            m_rockerSwallowMiddleUp.store(false, std::memory_order_release);
            if (wasTriggerDown && activeTrigger != MouseEventType::MiddleDown) {
                // 按住其他主触发键期间未触发摇杆或轨迹后缀：取消原手势追踪并原样放行中键
                m_triggerButtonDown.store(false, std::memory_order_release);
                m_activeTriggerDown.store(MouseEventType::Move, std::memory_order_release);
                m_triggerMovedBeyondStroke.store(false, std::memory_order_release);
                shouldCapture = false;
                break;
            }

            const uint32_t mask = m_activeTriggerMask.load(std::memory_order_relaxed);
            // 双键摇杆路径 D (LButton+MClick)：按住左键且位移 < 6px 时按下中键；
            // 屏幕录制模式下只要允许右键或中键触发即支持实时录得 LButton+MClick，绝不误启动普通中键手势
            const bool rockerReadyForLeftMiddle =
                inScreenRecord
                    ? ((mask & (GestureTriggerMask::Right | GestureTriggerMask::Middle)) != 0)
                    : m_rockerEnabled.load(std::memory_order_acquire);
            if (gestureEnabled &&
                !wasTriggerDown &&
                rockerReadyForLeftMiddle &&
                resolveAuthoritativeLeftHold(true)) {
                const POINT leftStart{
                    m_leftHoldStartX.load(std::memory_order_relaxed),
                    m_leftHoldStartY.load(std::memory_order_relaxed)
                };
                const bool withinLimit = !m_leftHoldMovedBeyondLimit.load(std::memory_order_acquire) &&
                                         isWithinRockerLeftMoveLimit(leftStart, data.pt);
                const bool leftMiddleAllowed =
                    inScreenRecord || m_rockerLeftMiddleBound.load(std::memory_order_acquire);
                if (canTriggerLeftMiddleRocker(
                        true,
                        leftMiddleAllowed,
                        true,
                        withinLimit,
                        false)) {
                    if (!inScreenRecord && consumeIgnoreNext()) {
                        clearSwallowUpForDownEvent(static_cast<UINT>(wParam), data);
                        return false;
                    }
                    m_rockerSwallowMiddleUp.store(true, std::memory_order_release);
                    shouldCapture = true;
                    break;
                }
                // 左键按住但未绑定 LButton+MClick 或移动已 >= 6px：100% 透传原中键行为，绝不误启普通中键手势
                m_rockerSwallowMiddleUp.store(false, std::memory_order_release);
                shouldCapture = false;
                break;
            }

            const auto mode = m_configuredTriggerMode.load(std::memory_order_relaxed);
            const ScreenEdgeZone edgeZone =
                ((mask & GestureTriggerMask::AnyEdge) != 0)
                    ? getActiveScreenEdgeZone(data.pt, MouseEventType::MiddleDown)
                    : ScreenEdgeZone::None;
            const bool edgeMiddleAllowed =
                isEdgeMiddleClickAllowed(mask, edgeZone) ||
                isEdgeMiddleSlideAllowed(mask, edgeZone);
            const bool middleAllowed =
                ((mask & GestureTriggerMask::Middle) != 0) ||
                (edgeZone != ScreenEdgeZone::None);
            const bool modeAllowed =
                edgeMiddleAllowed ||
                (mode == TriggerMode::MiddleOnly || mode == TriggerMode::Both || mode == TriggerMode::All);
            if (gestureEnabled && !wasTriggerDown && middleAllowed && modeAllowed) {
                if (!inScreenRecord && consumeIgnoreNext()) {
                    return false;
                }
                m_triggerDownStartX.store(static_cast<int32_t>(data.pt.x), std::memory_order_relaxed);
                m_triggerDownStartY.store(static_cast<int32_t>(data.pt.y), std::memory_order_relaxed);
                m_triggerMovedBeyondStroke.store(false, std::memory_order_release);
                m_activeTriggerDown.store(MouseEventType::MiddleDown, std::memory_order_release);
                m_triggerButtonDown.store(true, std::memory_order_release);
                shouldCapture = true;
            }
            break;
        }
        case WM_MBUTTONUP: {
            if (m_triggerButtonDown.load(std::memory_order_acquire) &&
                m_activeTriggerDown.load(std::memory_order_acquire) == MouseEventType::MiddleDown) {
                shouldCapture = gestureEnabled;
                m_triggerButtonDown.store(false, std::memory_order_release);
                m_activeTriggerDown.store(MouseEventType::Move, std::memory_order_release);
                m_triggerMovedBeyondStroke.store(false, std::memory_order_release);
            } else {
                shouldCapture = false;
            }
            break;
        }
        case WM_XBUTTONDOWN: {
            const WORD xbtn = HIWORD(data.mouseData);
            const MouseEventType type = (xbtn == XBUTTON2) ? MouseEventType::X2Down : MouseEventType::X1Down;
            wasTriggerDown = m_triggerButtonDown.load(std::memory_order_relaxed);
            const MouseEventType activeTrigger = m_activeTriggerDown.load(std::memory_order_relaxed);
            if (wasTriggerDown && activeTrigger != type) {
                const bool movedBeyond = checkTriggerMovedBeyond(true);
                if (gestureEnabled &&
                    canTriggerStrokeSuffix(
                        boundSuffixMask,
                        activeTrigger,
                        type,
                        movedBeyond,
                        inScreenRecord)) {
                    if (type == MouseEventType::X2Down) {
                        m_suffixSwallowX2Up.store(true, std::memory_order_release);
                    } else {
                        m_suffixSwallowX1Up.store(true, std::memory_order_release);
                    }
                    shouldCapture = true;
                    break;
                }
                clearSwallowUpForDownEvent(static_cast<UINT>(wParam), data);
                m_triggerButtonDown.store(false, std::memory_order_release);
                m_activeTriggerDown.store(MouseEventType::Move, std::memory_order_release);
                m_triggerMovedBeyondStroke.store(false, std::memory_order_release);
                shouldCapture = false;
                break;
            }
            clearSwallowUpForDownEvent(static_cast<UINT>(wParam), data);
            const auto mode = m_configuredTriggerMode.load(std::memory_order_relaxed);
            const uint32_t mask = m_activeTriggerMask.load(std::memory_order_relaxed);
            const bool allowX = (mode == TriggerMode::Both || mode == TriggerMode::All ||
                                 (mode == TriggerMode::X1Only && xbtn == XBUTTON1) ||
                                 (mode == TriggerMode::X2Only && xbtn == XBUTTON2));
            const bool xAllowed = ((xbtn == XBUTTON1 && (mask & GestureTriggerMask::X1)) ||
                                   (xbtn == XBUTTON2 && (mask & GestureTriggerMask::X2))) ||
                                  (((mask & GestureTriggerMask::AnyEdge) != 0) &&
                                   getActiveScreenEdgeZone(data.pt, type) != ScreenEdgeZone::None);
            if (gestureEnabled && !wasTriggerDown && allowX && xAllowed) {
                if (!inScreenRecord && consumeIgnoreNext()) {
                    return false;
                }
                m_triggerDownStartX.store(static_cast<int32_t>(data.pt.x), std::memory_order_relaxed);
                m_triggerDownStartY.store(static_cast<int32_t>(data.pt.y), std::memory_order_relaxed);
                m_triggerMovedBeyondStroke.store(false, std::memory_order_release);
                m_activeTriggerDown.store(type, std::memory_order_release);
                m_triggerButtonDown.store(true, std::memory_order_release);
                shouldCapture = true;
            }
            break;
        }
        case WM_XBUTTONUP: {
            const WORD xbtn = HIWORD(data.mouseData);
            const bool triggerDown = m_triggerButtonDown.load(std::memory_order_acquire);
            const auto active = m_activeTriggerDown.load(std::memory_order_acquire);
            if (triggerDown &&
                ((active == MouseEventType::X1Down && xbtn == XBUTTON1) ||
                 (active == MouseEventType::X2Down && xbtn == XBUTTON2))) {
                shouldCapture = gestureEnabled;
                m_triggerButtonDown.store(false, std::memory_order_release);
                m_activeTriggerDown.store(MouseEventType::Move, std::memory_order_release);
                m_triggerMovedBeyondStroke.store(false, std::memory_order_release);
            } else {
                shouldCapture = false;
            }
            break;
        }
        case WM_LBUTTONDOWN: {
            wasTriggerDown = m_triggerButtonDown.load(std::memory_order_relaxed);
            const MouseEventType activeTrigger = m_activeTriggerDown.load(std::memory_order_relaxed);
            const bool rightTracking = wasTriggerDown && (activeTrigger == MouseEventType::RightDown);
            const bool movedBeyond = checkTriggerMovedBeyond(wasTriggerDown);
            // 双键摇杆路径 A (RButton+LClick)：按住右键且尚未划成有效拖拽手势前按下左键；
            // 屏幕录制模式下无论全局开关是否已开启或规则是否已绑定，均允许即时录得 RButton+LClick
            const bool rockerEnabledNow =
                gestureEnabled && (inScreenRecord || m_rockerEnabled.load(std::memory_order_acquire));
            const bool rightLeftAllowed =
                inScreenRecord || m_rockerRightLeftBound.load(std::memory_order_acquire);
            if (canTriggerRightLeftRocker(
                    rockerEnabledNow,
                    rightLeftAllowed,
                    rightTracking,
                    movedBeyond,
                    false)) {
                m_rockerSwallowLeftUp.store(true, std::memory_order_release);
                shouldCapture = true;
                rockerRightLeftTriggered = true;
                // 保持 m_triggerButtonDown / m_activeTriggerDown 为 RightDown，确保松开右键时同步吞掉右键菜单
                break;
            }
            // 轨迹末端后缀 (+LClick)：任意非左键主触发键已划过阈值时轻点左键
            if (gestureEnabled && wasTriggerDown && activeTrigger != MouseEventType::LeftDown &&
                canTriggerStrokeSuffix(
                    boundSuffixMask,
                    activeTrigger,
                    MouseEventType::LeftDown,
                    movedBeyond,
                    inScreenRecord)) {
                m_rockerSwallowLeftUp.store(true, std::memory_order_release);
                shouldCapture = true;
                rockerRightLeftTriggered = true;
                break;
            }

            m_rockerSwallowLeftUp.store(false, std::memory_order_release);
            m_triggerButtonDown.store(false, std::memory_order_release);
            m_activeTriggerDown.store(MouseEventType::Move, std::memory_order_release);
            m_triggerMovedBeyondStroke.store(false, std::memory_order_release);
            // 左键按下绝对 100% 穿透放行，保障人类日常点击、取消录制按钮与框选
            shouldCapture = false;
            if (gestureEnabled && !wasTriggerDown &&
                (inScreenRecord || m_rockerEnabled.load(std::memory_order_acquire))) {
                m_leftHoldStartX.store(static_cast<int32_t>(data.pt.x), std::memory_order_relaxed);
                m_leftHoldStartY.store(static_cast<int32_t>(data.pt.y), std::memory_order_relaxed);
                m_leftHoldMovedBeyondLimit.store(false, std::memory_order_release);
                m_leftHoldActive.store(true, std::memory_order_release);
            }
            break;
        }
        case WM_LBUTTONUP: {
            if (m_triggerButtonDown.load(std::memory_order_acquire) &&
                m_activeTriggerDown.load(std::memory_order_acquire) == MouseEventType::LeftDown) {
                m_triggerButtonDown.store(false, std::memory_order_release);
                m_activeTriggerDown.store(MouseEventType::Move, std::memory_order_release);
                m_triggerMovedBeyondStroke.store(false, std::memory_order_release);
            }
            shouldCapture = false;
            break;
        }
        case WM_MOUSEWHEEL: {
            if (gestureEnabled) {
                if (m_triggerButtonDown.load(std::memory_order_relaxed)) {
                    shouldCapture = true; // 按住手势触发键时的滚轮滚动进行拦截
                } else {
                    const short delta = static_cast<short>(HIWORD(data.mouseData));
                    const MouseEventType wheelType = (delta > 0) ? MouseEventType::WheelUp : MouseEventType::WheelDown;
                    if (getActiveScreenEdgeZone(data.pt, wheelType) != ScreenEdgeZone::None) {
                        if (!inScreenRecord && consumeIgnoreNext()) {
                            return false;
                        }
                        shouldCapture = true; // 屏幕边缘滚轮手势进行拦截
                    }
                }
            }
            break;
        }
        default:
            break;
    }

    // 铁律兜底：任何放行 DOWN 的路径必须同步确保该键配对 UP 吞噬标志为 false
    if (!shouldCapture) {
        clearSwallowUpForDownEvent(static_cast<UINT>(wParam), data);
    }

    // 2. 仅在非空转移动（或当前处于手势触发键按下/轨迹追踪期、或左键首次跨过 6px 摇杆防误伤阈值）时推入环形队列，
    // 并在高 3 位精确记录拦截吞没态 (bit 31) 与钩子侧权威左键按住快照 (bit 30/29)
    const bool leftHoldTruth =
        (wParam == WM_LBUTTONUP) ? false : resolveAuthoritativeLeftHold(wParam != WM_LBUTTONDOWN);
    const bool needEnqueue = (wParam != WM_MOUSEMOVE) ||
                             leftJustExceededRockerLimit ||
                             triggerDownBefore ||
                             trackingBefore ||
                             m_triggerButtonDown.load(std::memory_order_relaxed) ||
                             m_isTracking.load(std::memory_order_relaxed);
    if (needEnqueue) {
        if (wParam == WM_LBUTTONDOWN) {
            m_leftDownEnqueued.store(true, std::memory_order_release);
        } else if (wParam == WM_LBUTTONUP) {
            m_leftDownEnqueued.store(false, std::memory_order_release);
        }
        LARGE_INTEGER qpc;
        QueryPerformanceCounter(&qpc);
        const uint32_t encodedMsg = (static_cast<uint32_t>(wParam) & kRawPacketMessageMask) |
            (shouldCapture ? kRawPacketDownSuppressedFlag : 0u) |
            kRawPacketHasLeftTruthFlag |
            (leftHoldTruth ? kRawPacketLeftHoldTruthFlag : 0u);
        const RawInputPacket packet{
            encodedMsg,
            static_cast<int32_t>(data.pt.x),
            static_cast<int32_t>(data.pt.y),
            static_cast<uint32_t>(data.mouseData),
            static_cast<uint64_t>(qpc.QuadPart)
        };
        m_rawRingBuffer.push(packet);
        notifyWorker();
    }

    // 3. 同步测试回调支持：仅在异步工作线程未激活 (即独立单元测试环境) 且显式注册了测试 Mock 回调时，才执行同步测试派发
    if (!isAsyncWorkerActive() && m_hasCallback.load(std::memory_order_relaxed)) {
        auto* cb = m_atomicCallback.load(std::memory_order_acquire);
        if (cb && *cb) {
            MouseEvent ev{};
            ev.position = data.pt;
            ev.timestamp = std::chrono::steady_clock::now();
            ev.downWasSuppressed = shouldCapture;
            ev.hasLeftHoldTruth = true;
            ev.leftHoldTruth = leftHoldTruth;
            bool shouldDispatch = true;
            switch (wParam) {
                case WM_MOUSEMOVE: ev.type = MouseEventType::Move; break;
                case WM_RBUTTONDOWN: ev.type = MouseEventType::RightDown; break;
                case WM_RBUTTONUP: ev.type = MouseEventType::RightUp; break;
                case WM_MBUTTONDOWN: ev.type = MouseEventType::MiddleDown; break;
                case WM_MBUTTONUP: ev.type = MouseEventType::MiddleUp; break;
                case WM_LBUTTONDOWN: {
                    ev.type = MouseEventType::LeftDown;
                    // 仅当此前确有触发键处于按下状态（异常中断自愈或摇杆）或空白处左键双击已武装时，才投递 LeftDown 给测试回调
                    if (!wasTriggerDown && !rockerRightLeftTriggered &&
                        !m_leftDoubleClickArmed.load(std::memory_order_relaxed)) {
                        shouldDispatch = false;
                    }
                    break;
                }
                case WM_LBUTTONUP: {
                    // 左键抬起不派发给手势事件回调
                    shouldDispatch = false;
                    break;
                }
                case WM_XBUTTONDOWN: ev.type = (HIWORD(data.mouseData) == XBUTTON2) ? MouseEventType::X2Down : MouseEventType::X1Down; break;
                case WM_XBUTTONUP: ev.type = (HIWORD(data.mouseData) == XBUTTON2) ? MouseEventType::X2Up : MouseEventType::X1Up; break;
                case WM_MOUSEWHEEL: ev.type = (static_cast<short>(HIWORD(data.mouseData)) > 0) ? MouseEventType::WheelUp : MouseEventType::WheelDown; break;
                default: shouldDispatch = false; break;
            }
            if (shouldDispatch) {
                bool cbIntercept = (*cb)(ev);
                if (wParam == WM_MOUSEWHEEL || wParam == WM_RBUTTONUP || wParam == WM_MBUTTONUP || wParam == WM_XBUTTONUP) {
                    shouldCapture = cbIntercept;
                }
            }
        }
    }

    return shouldCapture;
}

bool MouseHook::processEvent(const MouseEvent& event) {
    if (m_hasCallback.load(std::memory_order_relaxed)) {
        auto* cb = m_atomicCallback.load(std::memory_order_acquire);
        if (cb && *cb) {
            return (*cb)(event);
        }
    }

    if (event.type == MouseEventType::RightDown ||
        event.type == MouseEventType::MiddleDown ||
        event.type == MouseEventType::X1Down ||
        event.type == MouseEventType::X2Down) {
        return false;
    }

    return false;
}

bool MouseHook::injectEventForTesting(const MouseEvent& event) {
    if (m_paused.load(std::memory_order_relaxed)) {
        return false;
    }
    RawInputPacket pkt{};
    pkt.x = event.position.x;
    pkt.y = event.position.y;
    switch (event.type) {
        case MouseEventType::Move: pkt.message = WM_MOUSEMOVE; break;
        case MouseEventType::RightDown: pkt.message = WM_RBUTTONDOWN; m_hardwareButtonMask.fetch_or(1u << 0, std::memory_order_release); break;
        case MouseEventType::RightUp: pkt.message = WM_RBUTTONUP; m_hardwareButtonMask.fetch_and(~(1u << 0), std::memory_order_release); break;
        case MouseEventType::MiddleDown: pkt.message = WM_MBUTTONDOWN; m_hardwareButtonMask.fetch_or(1u << 1, std::memory_order_release); break;
        case MouseEventType::MiddleUp: pkt.message = WM_MBUTTONUP; m_hardwareButtonMask.fetch_and(~(1u << 1), std::memory_order_release); break;
        case MouseEventType::LeftDown: pkt.message = WM_LBUTTONDOWN; m_hardwareButtonMask.fetch_or(1u << 4, std::memory_order_release); break;
        case MouseEventType::LeftUp: pkt.message = WM_LBUTTONUP; m_hardwareButtonMask.fetch_and(~(1u << 4), std::memory_order_release); break;
        case MouseEventType::X1Down: pkt.message = WM_XBUTTONDOWN; pkt.mouseData = static_cast<uint32_t>(MAKELONG(0, XBUTTON1)); m_hardwareButtonMask.fetch_or(1u << 2, std::memory_order_release); break;
        case MouseEventType::X1Up: pkt.message = WM_XBUTTONUP; pkt.mouseData = static_cast<uint32_t>(MAKELONG(0, XBUTTON1)); m_hardwareButtonMask.fetch_and(~(1u << 2), std::memory_order_release); break;
        case MouseEventType::X2Down: pkt.message = WM_XBUTTONDOWN; pkt.mouseData = static_cast<uint32_t>(MAKELONG(0, XBUTTON2)); m_hardwareButtonMask.fetch_or(1u << 3, std::memory_order_release); break;
        case MouseEventType::X2Up: pkt.message = WM_XBUTTONUP; pkt.mouseData = static_cast<uint32_t>(MAKELONG(0, XBUTTON2)); m_hardwareButtonMask.fetch_and(~(1u << 3), std::memory_order_release); break;
        case MouseEventType::WheelUp: pkt.message = WM_MOUSEWHEEL; pkt.mouseData = static_cast<uint32_t>(MAKELONG(0, 120)); break;
        case MouseEventType::WheelDown: pkt.message = WM_MOUSEWHEEL; pkt.mouseData = static_cast<uint32_t>(MAKELONG(0, static_cast<WORD>(-120))); break;
    }
    if (event.downWasSuppressed && event.type != MouseEventType::LeftDown) {
        pkt.message |= kRawPacketDownSuppressedFlag;
    }
    if (event.hasLeftHoldTruth) {
        pkt.message |= kRawPacketHasLeftTruthFlag;
        if (event.leftHoldTruth) {
            pkt.message |= kRawPacketLeftHoldTruthFlag;
        }
    }
    m_rawRingBuffer.push(pkt);
    notifyWorker();
    return processEvent(event);
}

}  // namespace tools3000::gesture

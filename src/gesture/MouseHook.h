#pragma once
// ─────────────────────────────────────────────────────────────────────────────
// MouseHook — 低级鼠标钩子 (接入核心独立输入线程与无锁 SPSC 环形队列)
//
// 职责:
//   1. 接入全局单一输入源 (tools3000::core::MouseHook)，彻底根除双重全局钩子冗余
//   2. 彻底铲除 3 秒假死与熔断陷阱，仅记录时间戳与坐标并极速返回
//   3. 接入无锁单写单读环形队列缓冲 (SpscRingBuffer)，零锁、零阻塞
//   4. 杜绝 1000Hz 鼠标移动高频广播竞争外部互斥锁
// ─────────────────────────────────────────────────────────────────────────────

#ifndef TOOLS3000_GESTURE_MOUSEHOOK_H
#define TOOLS3000_GESTURE_MOUSEHOOK_H

#include "core/utils/SpscRingBuffer.h"

#include <windows.h>
#include <functional>
#include <atomic>
#include <mutex>
#include <vector>
#include <chrono>

namespace tools3000::gesture {

/// 鼠标事件类型
enum class MouseEventType {
    Move,
    RightDown,
    RightUp,
    MiddleDown,
    MiddleUp,
    X1Down,
    X1Up,
    X2Down,
    X2Up,
    LeftDown,
    LeftUp,
    WheelUp,
    WheelDown
};

/// 修饰键位掩码
static constexpr uint8_t MOUSE_MOD_CTRL  = 0x01;
static constexpr uint8_t MOUSE_MOD_ALT   = 0x02;
static constexpr uint8_t MOUSE_MOD_SHIFT = 0x04;

/// 屏幕边缘区域
enum class ScreenEdgeZone : uint8_t {
    None = 0,     // 常规屏幕区域
    Top = 1,      // 屏幕上边缘
    Bottom = 2,   // 屏幕底边缘
    Left = 3,     // 屏幕左边缘
    Right = 4     // 屏幕右边缘
};

/// 手势全局原子触发掩码 (精准控制各按键与边缘滑动/滚轮触发权限)
namespace GestureTriggerMask {
    static constexpr uint32_t None            = 0;
    static constexpr uint32_t Right           = 1u << 0;
    static constexpr uint32_t Middle          = 1u << 1;
    static constexpr uint32_t Left            = 1u << 2;
    static constexpr uint32_t X1              = 1u << 3;
    static constexpr uint32_t X2              = 1u << 4;
    static constexpr uint32_t EdgeTopSlide    = 1u << 5;
    static constexpr uint32_t EdgeBottomSlide = 1u << 6;
    static constexpr uint32_t EdgeLeftSlide   = 1u << 7;
    static constexpr uint32_t EdgeRightSlide  = 1u << 8;
    static constexpr uint32_t EdgeTopWheel    = 1u << 9;
    static constexpr uint32_t EdgeBottomWheel = 1u << 10;
    static constexpr uint32_t EdgeTopRight    = 1u << 11;
    static constexpr uint32_t EdgeTopMiddle   = 1u << 12;
    static constexpr uint32_t EdgeTopLeft     = 1u << 13;
    static constexpr uint32_t EdgeLeftWheel   = 1u << 14;
    static constexpr uint32_t EdgeRightWheel  = 1u << 15;
    static constexpr uint32_t EdgeTopMiddleClick    = 1u << 16;
    static constexpr uint32_t EdgeBottomMiddleClick = 1u << 17;
    static constexpr uint32_t EdgeLeftMiddleClick   = 1u << 18;
    static constexpr uint32_t EdgeRightMiddleClick  = 1u << 19;

    static constexpr uint32_t AnyEdgeSlide = EdgeTopSlide | EdgeBottomSlide | EdgeLeftSlide | EdgeRightSlide;
    static constexpr uint32_t AnyEdgeWheel = EdgeTopWheel | EdgeBottomWheel | EdgeLeftWheel | EdgeRightWheel;
    static constexpr uint32_t AnyEdgeMiddleClick =
        EdgeTopMiddleClick | EdgeBottomMiddleClick | EdgeLeftMiddleClick | EdgeRightMiddleClick;
    static constexpr uint32_t AnyEdge =
        AnyEdgeSlide | AnyEdgeWheel | AnyEdgeMiddleClick | EdgeTopRight | EdgeTopMiddle | EdgeTopLeft;
    static constexpr uint32_t AllTriggers = 0xFFFFFFFFu;
}

/// 原始输入数据包高 3 位标志：
/// - bit 31: 标识该事件在低级钩子中是否被实际拦截吞没 (downWasSuppressed)
/// - bit 30: 标识本包携带钩子侧权威左键按住状态快照 (hasLeftHoldTruth)
/// - bit 29: 钩子侧权威左键按住态真值 (leftHoldTruth，仅 bit 30 置位时有效)
/// - 低 16 位: 完整 Win32 鼠标消息码 (WM_MOUSE* 均处于 0x0200..0x020E)
inline constexpr uint32_t kRawPacketDownSuppressedFlag = 0x80000000u;
inline constexpr uint32_t kRawPacketHasLeftTruthFlag   = 0x40000000u;
inline constexpr uint32_t kRawPacketLeftHoldTruthFlag  = 0x20000000u;
inline constexpr uint32_t kRawPacketMessageMask        = 0x0000FFFFu;

/// 原始输入数据包 (POD, 24 bytes, 0 heap allocations, trivially copyable)
struct RawInputPacket {
    uint32_t message = 0;    // WM_MOUSEMOVE, WM_RBUTTONDOWN, etc. (bits 31..29 = flags, bits 15..0 = WM_*)
    int32_t x = 0;           // 物理光标 X (绝对坐标)
    int32_t y = 0;           // 物理光标 Y (绝对坐标)
    uint32_t mouseData = 0;  // 滚轮 delta 或 X 键信息
    uint64_t qpcTime = 0;    // 采样时的 QPC 时间戳 (纳秒级或 QPC 原始计数)
};
static_assert(sizeof(RawInputPacket) == 24, "RawInputPacket must be exactly 24 bytes POD");
static_assert(std::is_trivially_copyable_v<RawInputPacket>, "RawInputPacket must be trivially copyable");
static_assert(std::is_standard_layout_v<RawInputPacket>, "RawInputPacket must be standard layout");

/// 鼠标事件数据（从钩子回调中采集）
struct MouseEvent {
    MouseEventType type;
    POINT position;                                               // 屏幕坐标
    std::chrono::steady_clock::time_point timestamp;              // 高精度时间戳
    HWND foregroundWindow = nullptr;                              // 事件发生时的前台窗口
    uint8_t modifiers = 0;                                        // 修饰键状态 (MOUSE_MOD_CTRL | MOUSE_MOD_ALT | MOUSE_MOD_SHIFT)
    ScreenEdgeZone edgeZone = ScreenEdgeZone::None;               // 屏幕边缘区域
    bool isTopEdge = false;                                       // 兼容保留字段
    bool downWasSuppressed = true;                                // 初始按下事件是否被低级钩子拦截吞没
    bool hasLeftHoldTruth = false;                                // 是否携带钩子侧权威左键按住快照 (#332)
    bool leftHoldTruth = false;                                   // 钩子侧权威左键按住态（仅 hasLeftHoldTruth 为真时有效）
};

/// 鼠标事件回调，返回 true 表示拦截此事件不传递给下层
using MouseEventCallback = std::function<bool(const MouseEvent&)>;

/// 故障重置通知 (保持 API 兼容)
using MouseHookFaultCallback = std::function<void()>;

/// 手势允许的触发按键模式
enum class TriggerMode : uint8_t {
    RightOnly = 0,        // 仅右键 (次要按键)
    MiddleOnly = 1,       // 仅滚轮中键
    Both = 2,             // 右键与中键 (兼容模式)
    All = 3,              // 全部支持 (右键、中键、侧键1、侧键2 自由组合)
    X1Only = 4,           // 仅侧键1
    X2Only = 5            // 仅侧键2
};

class MouseHook {
public:
    static MouseHook& instance();

    /// 安装鼠标钩子 (接入核心独立输入线程)
    bool install();

    /// 卸载鼠标钩子
    void uninstall();

    /// 暂停/恢复钩子处理（钩子仍安装，但不分发事件）
    void setPaused(bool paused);
    bool isPaused() const { return m_paused.load(std::memory_order_relaxed); }

    /// 前台全屏游戏 / 远控虚拟机 / ScopeRule::Disable / 专业软件与单应用按位按键 0ms 无锁原子原生放行控制
    void setBypassStateMask(bool bypassAll, uint32_t bypassButtonMask, bool restrictToRect, RECT bypassRect,
                            bool allowEdgeWheelDuringBypass = false) noexcept {
        if ((bypassAll || bypassButtonMask != 0) && restrictToRect) {
            m_bypassLeft.store(bypassRect.left, std::memory_order_relaxed);
            m_bypassTop.store(bypassRect.top, std::memory_order_relaxed);
            m_bypassRight.store(bypassRect.right, std::memory_order_relaxed);
            m_bypassBottom.store(bypassRect.bottom, std::memory_order_relaxed);
            m_bypassUseRect.store(true, std::memory_order_release);
        } else {
            m_bypassUseRect.store(false, std::memory_order_release);
        }
        m_bypassAllowEdgeWheel.store(allowEdgeWheelDuringBypass, std::memory_order_release);
        m_bypassButtonMask.store(bypassButtonMask, std::memory_order_release);
        m_bypassHook.store(bypassAll, std::memory_order_release);
    }
    bool allowsEdgeWheelDuringBypass() const noexcept {
        return m_bypassAllowEdgeWheel.load(std::memory_order_acquire);
    }
    void setBypassState(bool bypassAll, bool bypassRightOnly, bool restrictToRect, RECT bypassRect) noexcept {
        setBypassStateMask(bypassAll, bypassRightOnly ? GestureTriggerMask::Right : 0u, restrictToRect, bypassRect);
    }
    void setBypassState(bool bypass, bool restrictToRect = false, RECT bypassRect = {}) noexcept {
        setBypassStateMask(bypass, 0u, restrictToRect, bypassRect);
    }
    void setBypassHook(bool bypass) noexcept {
        setBypassStateMask(bypass, 0u, false, {});
    }
    /// 任务栏原生右键/中键/全量 0ms 无锁放行控制（默认放行任务栏原生右键，杜绝接管 Win10/11 任务栏程序控制菜单）
    void setTaskbarBypassState(bool bypassRightClick, bool bypassMiddleClick = false, bool bypassAll = false) noexcept {
        m_bypassTaskbarRightClick.store(bypassRightClick, std::memory_order_release);
        m_bypassTaskbarMiddleClick.store(bypassMiddleClick, std::memory_order_release);
        m_bypassTaskbarAll.store(bypassAll, std::memory_order_release);
    }
    bool isTaskbarRightClickBypassed() const noexcept {
        return m_bypassTaskbarRightClick.load(std::memory_order_acquire);
    }
    bool isTaskbarMiddleClickBypassed() const noexcept {
        return m_bypassTaskbarMiddleClick.load(std::memory_order_acquire);
    }
    bool isTaskbarAllBypassed() const noexcept {
        return m_bypassTaskbarAll.load(std::memory_order_acquire);
    }
    /// 桌面原生右键/中键/全量 0ms 无锁放行控制（与任务栏对称，禁用桌面触发时 0ms 直通原生桌面菜单）
    void setDesktopBypassState(bool bypassRightClick, bool bypassMiddleClick = false, bool bypassAll = false) noexcept {
        m_bypassDesktopRightClick.store(bypassRightClick, std::memory_order_release);
        m_bypassDesktopMiddleClick.store(bypassMiddleClick, std::memory_order_release);
        m_bypassDesktopAll.store(bypassAll, std::memory_order_release);
    }
    bool isDesktopRightClickBypassed() const noexcept {
        return m_bypassDesktopRightClick.load(std::memory_order_acquire);
    }
    bool isDesktopMiddleClickBypassed() const noexcept {
        return m_bypassDesktopMiddleClick.load(std::memory_order_acquire);
    }
    bool isDesktopAllBypassed() const noexcept {
        return m_bypassDesktopAll.load(std::memory_order_acquire);
    }
    /// #331 SendInput 遭安全软件/驱动拦截时自动熔断直通的按键位掩码（0ms 全局直通，不受窗口矩形限制）
    void setReinjectBlockedButtonMask(uint32_t mask) noexcept {
        m_reinjectBlockedButtonMask.store(mask, std::memory_order_release);
    }
    uint32_t reinjectBlockedButtonMask() const noexcept {
        return m_reinjectBlockedButtonMask.load(std::memory_order_acquire);
    }
    /// #337 最近识别到的游戏顶层根窗口句柄（无锁原子缓存，实现跨窗滑回窗口化游戏首击右键 0ms 原生放行）
    void setRecentBypassedGameWindow(HWND rootHwnd) noexcept {
        m_recentBypassedGameHwnd.store(reinterpret_cast<uintptr_t>(rootHwnd), std::memory_order_release);
    }
    HWND recentBypassedGameWindow() const noexcept {
        return reinterpret_cast<HWND>(m_recentBypassedGameHwnd.load(std::memory_order_acquire));
    }
    bool isBypassHook() const noexcept { return m_bypassHook.load(std::memory_order_acquire); }
    bool isForegroundRightClickBypassed() const noexcept {
        return m_bypassHook.load(std::memory_order_acquire) ||
               (m_bypassButtonMask.load(std::memory_order_acquire) & GestureTriggerMask::Right) != 0;
    }
    bool isForegroundMiddleClickBypassed() const noexcept {
        return m_bypassHook.load(std::memory_order_acquire) ||
               (m_bypassButtonMask.load(std::memory_order_acquire) & GestureTriggerMask::Middle) != 0;
    }
    uint32_t foregroundBypassButtonMask() const noexcept {
        return m_bypassButtonMask.load(std::memory_order_acquire);
    }
    bool shouldBypassAtPoint(POINT pt, WPARAM wParam, DWORD mouseData = 0) const noexcept {
        const uint32_t reinjectBlockedMask = m_reinjectBlockedButtonMask.load(std::memory_order_acquire);
        if (reinjectBlockedMask != 0) {
            const uint32_t msgBit = buttonMaskBitForWin32Message(wParam, mouseData);
            if (msgBit != GestureTriggerMask::None && (reinjectBlockedMask & msgBit) != 0) {
                return true;
            }
        }
        const bool bypassAll = m_bypassHook.load(std::memory_order_acquire);
        const uint32_t bypassMask = m_bypassButtonMask.load(std::memory_order_acquire);
        if (!bypassAll && bypassMask == 0) {
            return false;
        }
        if (!bypassAll) {
            const uint32_t msgBit = buttonMaskBitForWin32Message(wParam, mouseData);
            if (msgBit == GestureTriggerMask::None || (bypassMask & msgBit) == 0) {
                return false;
            }
        }
        if (!m_bypassUseRect.load(std::memory_order_acquire)) {
            return true;
        }
        const int left = m_bypassLeft.load(std::memory_order_relaxed);
        const int top = m_bypassTop.load(std::memory_order_relaxed);
        const int right = m_bypassRight.load(std::memory_order_relaxed);
        const int bottom = m_bypassBottom.load(std::memory_order_relaxed);
        return pt.x >= left && pt.x < right && pt.y >= top && pt.y < bottom;
    }
    bool shouldBypassAtPoint(POINT pt) const noexcept {
        if (!m_bypassHook.load(std::memory_order_acquire)) {
            return false;
        }
        if (!m_bypassUseRect.load(std::memory_order_acquire)) {
            return true;
        }
        const int left = m_bypassLeft.load(std::memory_order_relaxed);
        const int top = m_bypassTop.load(std::memory_order_relaxed);
        const int right = m_bypassRight.load(std::memory_order_relaxed);
        const int bottom = m_bypassBottom.load(std::memory_order_relaxed);
        return pt.x >= left && pt.x < right && pt.y >= top && pt.y < bottom;
    }

    /// 设置事件回调（由 GestureEngine 设置）
    void setEventCallback(MouseEventCallback callback);

    /// 保持向后兼容的故障回调
    void setFaultCallback(MouseHookFaultCallback callback);

    /// 设置触发键模式 (支持同时启用右键与中键)
    void setTriggerMode(TriggerMode mode);
    void setTriggerButton(MouseEventType downEvent);
    TriggerMode triggerMode() const { return m_configuredTriggerMode.load(std::memory_order_relaxed); }

    /// 设置并原子同步当前激活的手势触发掩码
    void setActiveTriggerMask(uint32_t mask) noexcept { m_activeTriggerMask.store(mask, std::memory_order_release); }
    uint32_t activeTriggerMask() const noexcept { return m_activeTriggerMask.load(std::memory_order_relaxed); }

    /// 获取经过当前掩码过滤校验的有效屏幕边缘区域（未开启的边缘一律返回 ScreenEdgeZone::None）
    ScreenEdgeZone getActiveScreenEdgeZone(POINT pt, MouseEventType type = MouseEventType::Move) const;

    /// 从无锁环形队列批量获取原始数据包
    std::vector<RawInputPacket> drainRawPackets(size_t maxCount = 64);
    /// 从无锁环形队列批量获取待处理事件
    std::vector<MouseEvent> drainEvents(size_t maxCount = 64);

    /// 钩子是否已安装
    bool isInstalled() const;

    /// 显式复位触发键状态（防止取消或异常时按键状态失步）
    /// 默认结合真实硬件键态自愈清零因 UAC/安全桌面丢失 UP 残留的配对吞噬标志；
    /// 仅在正常主触发键抬起收敛时传入 preserveHeldAuxiliarySwallow = true 以支持逆序松手配对吞噬。
    void resetTriggerState(bool preserveHeldAuxiliarySwallow = false) noexcept;

    /// 查询当前触发按键是否处于逻辑按下状态
    bool isTriggerButtonDown() const noexcept { return m_triggerButtonDown.load(std::memory_order_relaxed); }
    MouseEventType activeTriggerDown() const noexcept { return m_activeTriggerDown.load(std::memory_order_relaxed); }

    /// 查询低级鼠标钩子是否残留任意未收敛的触发/追踪/吞噬状态（用于系统唤醒后的精准输入隔离）
    bool hasPendingTriggerState() const noexcept {
        return m_triggerButtonDown.load(std::memory_order_acquire) ||
               m_isTracking.load(std::memory_order_acquire) ||
               m_activeTriggerDown.load(std::memory_order_acquire) != MouseEventType::Move ||
               m_hardwareButtonMask.load(std::memory_order_acquire) != 0 ||
               m_rockerSwallowLeftUp.load(std::memory_order_acquire) ||
               m_rockerSwallowRightUp.load(std::memory_order_acquire) ||
               m_rockerSwallowMiddleUp.load(std::memory_order_acquire) ||
               m_suffixSwallowX1Up.load(std::memory_order_acquire) ||
               m_suffixSwallowX2Up.load(std::memory_order_acquire) ||
               m_leftHoldActive.load(std::memory_order_acquire) ||
               m_leftDownEnqueued.load(std::memory_order_acquire);
    }

    /// 查询底层物理/触控板触发按键是否仍处于真实按下态（用于防孤立 DOWN 注入导致系统右键粘滞与四指手势失效）
    bool isHardwareButtonPressed(MouseEventType trigger) const noexcept {
        uint32_t bit = 0;
        switch (trigger) {
            case MouseEventType::RightDown:  bit = (1u << 0); break;
            case MouseEventType::MiddleDown: bit = (1u << 1); break;
            case MouseEventType::X1Down:     bit = (1u << 2); break;
            case MouseEventType::X2Down:     bit = (1u << 3); break;
            case MouseEventType::LeftDown:   bit = (1u << 4); break;
            default: return false;
        }
        return (m_hardwareButtonMask.load(std::memory_order_acquire) & bit) != 0;
    }

    /// 测试与模拟注入接口（直接注入事件，绕过 WH_MOUSE_LL，用于单元测试与自动化验证）
    bool injectEventForTesting(const MouseEvent& event);

    /// 核心输入总线原生底层分发入口 (由 core::MouseHook 调用)
    bool handleRawMouseEvent(int nCode, WPARAM wParam, const MSLLHOOKSTRUCT& data);

    /// 获取底层无锁 SPSC 环形队列缓冲
    tools3000::core::SpscRingBuffer<RawInputPacket, 4096>& rawRingBuffer() noexcept { return m_rawRingBuffer; }

    /// 注册与通知后台异步分发工作线程唤醒事件
    void setWorkerWakeEvent(HANDLE hEvent) noexcept { m_workerWakeEvent.store(hEvent, std::memory_order_release); }
    void setWorkerActive(bool active) noexcept { m_workerActive.store(active, std::memory_order_release); }
    void notifyWorker() noexcept {
        HANDLE h = m_workerWakeEvent.load(std::memory_order_acquire);
        if (h && !m_workerActive.load(std::memory_order_relaxed)) {
            SetEvent(h);
        }
    }

    /// 查询后台异步分发工作线程是否处于活跃就绪状态
    bool isAsyncWorkerActive() const noexcept {
        return m_workerWakeEvent.load(std::memory_order_relaxed) != nullptr;
    }

    /// 追踪状态原子标记
    void setIsTracking(bool tracking) noexcept {
        m_isTracking.store(tracking, std::memory_order_release);
    }
    bool isTracking() const noexcept {
        return m_isTracking.load(std::memory_order_relaxed);
    }

    /// 修饰键临时放行控制 (0=None, 1=Alt, 2=Shift, 3=Ctrl，优先于修饰键手势前缀)
    void setBypassModifierCode(uint8_t code) noexcept {
        m_bypassModifierCode.store(code, std::memory_order_release);
    }
    uint8_t bypassModifierCode() const noexcept {
        return m_bypassModifierCode.load(std::memory_order_acquire);
    }

    /// 单次忽略下一次手势触发控制（单一事实源，供低级钩子热路径与测试注入共用）
    void setIgnoreNext(bool ignore) noexcept {
        m_ignoreNext.store(ignore, std::memory_order_release);
    }
    bool isIgnoreNext() const noexcept {
        return m_ignoreNext.load(std::memory_order_acquire);
    }
    bool consumeIgnoreNext() noexcept {
        return m_ignoreNext.exchange(false, std::memory_order_acq_rel);
    }

    /// 双键摇杆手势 (RButton+LClick / LButton+RClick / RButton+MClick / LButton+MClick) 无锁原子配置同步
    void setRockerConfig(bool enabled, bool rightLeftBound, bool leftRightBound,
                         int dragThresholdPx = 24, bool rightMiddleBound = false,
                         bool leftMiddleBound = false) noexcept {
        m_rockerDragThresholdPx.store(dragThresholdPx > 0 ? dragThresholdPx : 24, std::memory_order_relaxed);
        m_rockerRightLeftBound.store(rightLeftBound, std::memory_order_release);
        m_rockerLeftRightBound.store(leftRightBound, std::memory_order_release);
        m_rockerRightMiddleBound.store(rightMiddleBound, std::memory_order_release);
        m_rockerLeftMiddleBound.store(leftMiddleBound, std::memory_order_release);
        m_rockerEnabled.store(enabled, std::memory_order_release);
        if (!enabled) {
            m_leftHoldActive.store(false, std::memory_order_release);
            m_leftHoldMovedBeyondLimit.store(false, std::memory_order_release);
        }
    }
    void setRockerDragThreshold(int dragThresholdPx) noexcept {
        m_rockerDragThresholdPx.store(dragThresholdPx > 0 ? dragThresholdPx : 24, std::memory_order_relaxed);
    }
    bool isRockerEnabled() const noexcept { return m_rockerEnabled.load(std::memory_order_acquire); }
    bool isRockerRightLeftBound() const noexcept { return m_rockerRightLeftBound.load(std::memory_order_acquire); }
    bool isRockerLeftRightBound() const noexcept { return m_rockerLeftRightBound.load(std::memory_order_acquire); }
    bool isRockerRightMiddleBound() const noexcept { return m_rockerRightMiddleBound.load(std::memory_order_acquire); }
    bool isRockerLeftMiddleBound() const noexcept { return m_rockerLeftMiddleBound.load(std::memory_order_acquire); }

    /// 轨迹末端修饰键后缀 (Issue #272: +LClick/+MClick/+RClick/+WheelUp/+WheelDown/+X1Click/+X2Click) 无锁原子绑定掩码
    void setBoundStrokeSuffixMask(uint32_t mask) noexcept;
    uint32_t boundStrokeSuffixMask() const noexcept;

    /// 桌面/任务栏空白处左键双击热路径原子武装标记（默认 false：未启用时 WM_LBUTTONDOWN 零额外开销）
    void setLeftDoubleClickArmed(bool armed) noexcept {
        m_leftDoubleClickArmed.store(armed, std::memory_order_release);
    }
    bool isLeftDoubleClickArmed() const noexcept {
        return m_leftDoubleClickArmed.load(std::memory_order_relaxed);
    }

    /// 屏幕录制模式同步（录制态屏蔽 bypassModifier / ignoreNext 干扰，并开放双键摇杆与轨迹后缀实时录制）
    void setScreenRecordActive(bool active) noexcept {
        m_screenRecordMode.store(active, std::memory_order_release);
        if (active) {
            m_leftHoldActive.store(false, std::memory_order_release);
            m_leftHoldMovedBeyondLimit.store(false, std::memory_order_release);
            m_triggerMovedBeyondStroke.store(false, std::memory_order_release);
        }
    }

    /// 引擎输入守恒兜底：清理指定触发按下键对应的配对抬起吞噬位（防止补发原生点击后物理松手被误吞）
    void clearSwallowUpForTrigger(MouseEventType downEvent) noexcept;

    /// 测试专用：完整复位摇杆/后缀配对抑制与左键锚点态
    void resetRockerStateForTesting() noexcept {
        clearAllSwallowUpFlags();
        m_triggerMovedBeyondStroke.store(false, std::memory_order_release);
    }

private:
    MouseHook() = default;
    MouseHook(const MouseHook&) = delete;
    MouseHook& operator=(const MouseHook&) = delete;

    static constexpr uint32_t buttonMaskBitForWin32Message(WPARAM wParam, DWORD mouseData) noexcept {
        if (wParam == WM_RBUTTONDOWN || wParam == WM_RBUTTONUP) return GestureTriggerMask::Right;
        if (wParam == WM_MBUTTONDOWN || wParam == WM_MBUTTONUP) return GestureTriggerMask::Middle;
        if (wParam == WM_XBUTTONDOWN || wParam == WM_XBUTTONUP) {
            const WORD xbtn = static_cast<WORD>((mouseData >> 16) & 0xFFFFu);
            return (xbtn == XBUTTON2) ? GestureTriggerMask::X2 : GestureTriggerMask::X1;
        }
        if (wParam == WM_LBUTTONDOWN || wParam == WM_LBUTTONUP) return GestureTriggerMask::Left;
        return GestureTriggerMask::None;
    }

    /// 若此前曾向环形队列推入 WM_LBUTTONDOWN，在任意早退路径释放左键前补推同步 WM_LBUTTONUP 包 (#332)
    void enqueueLeftUpSyncIfNeeded(const MSLLHOOKSTRUCT& data) noexcept;
    /// 读取并自愈钩子侧权威左键按住态（仅真实异步运行期且非 WM_LBUTTONDOWN 瞬间才与硬件键态交叉自愈）
    bool resolveAuthoritativeLeftHold(bool allowHardwareVerify) noexcept;

    /// 放行任意按键按下事件前立即清零该键残留的配对抬起吞噬标志（铁律：放行 DOWN 绝不吞配对 UP）
    void clearSwallowUpForDownEvent(UINT msg, const MSLLHOOKSTRUCT& data) noexcept;
    /// 同步清零全部 5 个配对抬起吞噬原子位与左键按住锚点态（用于暂停/停用/卸载复位）
    void clearAllSwallowUpFlags() noexcept;

    /// 将事件入队或同步回调处理。返回 true 表示需要拦截
    bool processEvent(const MouseEvent& event);

    std::atomic<bool> m_installed{false};
    std::atomic<bool> m_paused{false};
    std::atomic<bool> m_bypassHook{false};
    std::atomic<bool> m_bypassAllowEdgeWheel{false};
    std::atomic<uint32_t> m_bypassButtonMask{0};
    std::atomic<uint32_t> m_reinjectBlockedButtonMask{0};
    std::atomic<bool> m_bypassUseRect{false};
    std::atomic<int> m_bypassLeft{0};
    std::atomic<int> m_bypassTop{0};
    std::atomic<int> m_bypassRight{0};
    std::atomic<int> m_bypassBottom{0};
    std::atomic<bool> m_bypassTaskbarRightClick{true};
    std::atomic<bool> m_bypassTaskbarMiddleClick{false};
    std::atomic<bool> m_bypassTaskbarAll{false};
    std::atomic<bool> m_bypassDesktopRightClick{false};
    std::atomic<bool> m_bypassDesktopMiddleClick{false};
    std::atomic<bool> m_bypassDesktopAll{false};
    std::atomic<bool> m_triggerButtonDown{false};
    std::atomic<uint32_t> m_hardwareButtonMask{0};
    std::atomic<TriggerMode> m_configuredTriggerMode{TriggerMode::RightOnly};
    std::atomic<MouseEventType> m_configuredTriggerDown{MouseEventType::RightDown};
    std::atomic<MouseEventType> m_activeTriggerDown{MouseEventType::Move};
    std::atomic<uint32_t> m_activeTriggerMask{GestureTriggerMask::Right};

    HWND m_cachedForegroundWindow = nullptr;
    uint8_t m_cachedModifiers = 0;
    ScreenEdgeZone m_cachedEdgeZone = ScreenEdgeZone::None;
    bool m_cachedIsTopEdge = false;

    // 真正的无锁单写单读环形队列缓冲 (4096 槽位 POD 封装, 0 锁争用, 0 堆分配)
    tools3000::core::SpscRingBuffer<RawInputPacket, 4096> m_rawRingBuffer;

    // 工作线程唤醒事件与活跃状态 (节流合并唤醒，杜绝 1000Hz 内核模式切换风暴)
    std::atomic<HANDLE> m_workerWakeEvent{nullptr};
    std::atomic<bool> m_workerActive{false};
    std::atomic<bool> m_isTracking{false};

    // 战役 2：修饰键放行、单次忽略、双键摇杆无锁状态机
    std::atomic<uint8_t> m_bypassModifierCode{0};
    std::atomic<bool> m_ignoreNext{false};
    std::atomic<bool> m_screenRecordMode{false};
    std::atomic<bool> m_rockerEnabled{false};
    std::atomic<bool> m_rockerRightLeftBound{false};
    std::atomic<bool> m_rockerLeftRightBound{false};
    std::atomic<bool> m_rockerRightMiddleBound{false};
    std::atomic<bool> m_rockerLeftMiddleBound{false};
    std::atomic<int> m_rockerDragThresholdPx{24};
    std::atomic<bool> m_rockerSwallowLeftUp{false};
    std::atomic<bool> m_rockerSwallowRightUp{false};
    std::atomic<bool> m_rockerSwallowMiddleUp{false};
    std::atomic<bool> m_suffixSwallowX1Up{false};
    std::atomic<bool> m_suffixSwallowX2Up{false};
    std::atomic<uint32_t> m_boundStrokeSuffixMask{0};
    std::atomic<bool> m_leftDoubleClickArmed{false};
    std::atomic<bool> m_leftHoldActive{false};
    std::atomic<bool> m_leftHoldMovedBeyondLimit{false};
    std::atomic<bool> m_leftDownEnqueued{false};
    std::atomic<uintptr_t> m_recentBypassedGameHwnd{0};
    std::atomic<int32_t> m_leftHoldStartX{0};
    std::atomic<int32_t> m_leftHoldStartY{0};
    std::atomic<int32_t> m_triggerDownStartX{0};
    std::atomic<int32_t> m_triggerDownStartY{0};
    std::atomic<bool> m_triggerMovedBeyondStroke{false};

    // 直接回调模式 (支持无锁极速原子派发)
    MouseEventCallback m_callback;
    std::atomic<bool> m_hasCallback{false};
    std::atomic<MouseEventCallback*> m_atomicCallback{nullptr};
    std::unique_ptr<MouseEventCallback> m_callbackHolder;
    MouseHookFaultCallback m_faultCallback;
    std::mutex m_callbackMutex;
};

}  // namespace tools3000::gesture

#endif  // TOOLS3000_GESTURE_MOUSEHOOK_H

#ifndef TOOLS3000_CORE_HOTKEY_MOUSEHOOK_H
#define TOOLS3000_CORE_HOTKEY_MOUSEHOOK_H

#include "core/utils/Export.h"

#include <windows.h>
#include <atomic>
#include <cstdint>
#include <functional>
#include <memory>
#include <mutex>
#include <string_view>
#include <thread>
#include <vector>

namespace tools3000::core {

/// 鼠标底层拦截回调，返回 true 表示彻底拦截该事件，不向下层分发
using MouseHookRawCallback = std::function<bool(int nCode, WPARAM wParam, const MSLLHOOKSTRUCT& data)>;
using MouseRawMoveCallback = std::function<void(long x, long y)>;

/// 软件模拟注入鼠标事件 (LLMHF_INJECTED) 的兼容策略（#141 虚拟机/远控兼容）
enum class InjectedMousePolicy : uint8_t {
    Auto   = 0,  // 自动检测虚拟机 (VMware/VirtualBox/Hyper-V/QEMU/Parallels) 或远程桌面会话时放行
    Always = 1,  // 始终放行非本程序自发的注入鼠标事件（适用 ToDesk/向日葵/Parsec 物理机被控端等）
    Off    = 2,  // 严格仅响应物理硬件鼠标（完全拦截第三方软件模拟注入）
};

class TOOLS3000CORE_API MouseHook {
public:
    static constexpr ULONG_PTR kInternalMouseExtraInfoTag = 0x54334B52u;     // "T3KR" 内部补发点击/拖放标记
    static constexpr ULONG_PTR kScrollCaptureWheelExtraInfoTag = 0x54335343u; // "T3SC" 长截图自动滚轮标记

    static MouseHook& instance();

    bool install();
    void uninstall();
    /// OS 关机快车道专用：零锁、零 3000ms 线程 join 阻塞，原子清空全部回调标志、脱钩并投递 WM_QUIT
    void fastDetachForOsShutdown() noexcept;

    void setPaused(bool paused);
    bool isPaused() const;

    /// 全屏游戏/独立播放器智能静默：进入游戏或独立影音播放器时在底层钩子入口零开销直接放行
    void setFullscreenSuspended(bool suspended);
    bool isFullscreenSuspended() const;

    /// 虚拟机 / 远程桌面注入鼠标事件兼容策略（支持运行期热更新，0 锁原子读取）
    void setInjectedMousePolicy(InjectedMousePolicy policy) noexcept;
    InjectedMousePolicy injectedMousePolicy() const noexcept;
    static InjectedMousePolicy parseInjectedMousePolicy(std::string_view raw) noexcept;
    static const char* injectedMousePolicyToString(InjectedMousePolicy policy) noexcept;

    /// 单一事实源：判断 dwExtraInfo 是否为 Tools3000 自身注入的鼠标事件（任何策略下均无条件防自环放行）
    static bool isInternalSyntheticMouseExtraInfo(ULONG_PTR extraInfo) noexcept;

    /// 纯函数可测入口：根据系统 BIOS/主板标识判断当前是否运行在真实虚拟机客机中（避免把开启 WSL2/VBS 的物理机误判为 VM）
    static bool isVirtualMachineBiosStrings(std::wstring_view manufacturer,
                                            std::wstring_view product,
                                            std::wstring_view biosVendor) noexcept;

    /// 返回当前是否探测到处于虚拟机或远程桌面会话中
    bool isVirtualOrRemoteEnvironment() const noexcept;

    /// 统一判定当前是否应接受一条携带 LLMHF_INJECTED 标志的鼠标事件（Outer Hook 与 Gesture Hook 100% 共享）
    bool shouldAcceptInjectedMouseEvent(ULONG_PTR extraInfo) const noexcept;

    /// 仅供单元测试覆盖虚拟化环境探测结果（传入 -1 恢复真实系统探测）
    void setVirtualMachineOverrideForTesting(int overrideState) noexcept;

    void setMouseActivityCallback(std::function<void(int button, long x, long y)> cb);
    void setRawMoveCallback(MouseRawMoveCallback cb);
    /// 无焦点悬浮窗专属悬停滚轮拦截槽（仅 WM_MOUSEWHEEL / WM_MOUSEHWHEEL 触发，独立于手势暂停与全屏让位门控）
    void setOverlayWheelInterceptor(MouseHookRawCallback interceptor);
    /// 屏幕触发角/贴边多模态交互拦截槽（仅离散点击与滚轮消息触发，WM_MOUSEMOVE 0 开销跳过，独立于手势暂停门控）
    void setHotZoneInterceptor(MouseHookRawCallback interceptor);
    /// 动作流「修饰键 + 鼠标拖拽」轻量透明直框拦截槽（位于暂停/全屏让位门控之后、mouseRemap 之前，无绑定时单次原子读 0 开销跳过）
    void setRegionDragInterceptor(MouseHookRawCallback interceptor);
    /// 统一鼠标按键映射拦截槽（位于 regionDrag 之后、preInterceptor 之前，未启用时单次原子读 0 开销跳过）
    void setMouseRemapInterceptor(MouseHookRawCallback interceptor);
    void setPreInterceptor(MouseHookRawCallback interceptor);
    void setInterceptor(MouseHookRawCallback interceptor);

    /// 无锁原子记录/读取最近活动的 Raw Input 鼠标设备句柄（由被动 RIDEV_INPUTSINK 消息窗更新，0 拦截 0 延迟）
    void setLastRawMouseDevice(HANDLE hDevice) noexcept;
    HANDLE lastRawMouseDevice() const noexcept;

    bool isInstalled() const;

    /// 单元测试注入接口，用于验证底层拦截器和钩子回调管线
    bool injectRawEventForTesting(int nCode, WPARAM wParam, const MSLLHOOKSTRUCT& data);

private:
    MouseHook() = default;
    ~MouseHook();

    static LRESULT CALLBACK lowLevelMouseProc(int nCode, WPARAM wParam, LPARAM lParam);
    void recordHookMessageStats(WPARAM wParam, POINT pt) noexcept;
    void inputThreadWorker(HANDLE readyEvent);
    void reclaimRetiredCallbacksLocked() noexcept;

    std::atomic<HHOOK> m_hookHandle{nullptr};
    std::atomic<DWORD> m_threadId{0};
    std::jthread m_inputThread;
    std::atomic<bool> m_paused{false};
    std::atomic<bool> m_fullscreenSuspended{false};
    std::atomic<uint8_t> m_injectedMousePolicy{static_cast<uint8_t>(InjectedMousePolicy::Auto)};
    std::atomic<bool> m_vmDetected{false};
    std::atomic<bool> m_vmProbed{false};
    std::atomic<int> m_vmOverrideForTest{-1};
    std::atomic<uint32_t> m_activeHookCalls{0};
    std::atomic<bool> m_hasLastStatsPt{false};
    POINT m_lastStatsPt{0, 0};

    std::atomic<bool> m_hasRawMoveCallback{false};
    std::atomic<MouseRawMoveCallback*> m_rawMoveCallback{nullptr};
    std::unique_ptr<MouseRawMoveCallback> m_rawMoveCallbackHolder;
    std::vector<std::unique_ptr<MouseRawMoveCallback>> m_retiredRawMoveCallbacks;

    std::atomic<bool> m_hasOverlayWheelInterceptor{false};
    std::atomic<MouseHookRawCallback*> m_overlayWheelInterceptor{nullptr};
    std::unique_ptr<MouseHookRawCallback> m_overlayWheelInterceptorHolder;
    std::vector<std::unique_ptr<MouseHookRawCallback>> m_retiredOverlayWheelInterceptors;

    std::atomic<bool> m_hasHotZoneInterceptor{false};
    std::atomic<MouseHookRawCallback*> m_hotZoneInterceptor{nullptr};
    std::unique_ptr<MouseHookRawCallback> m_hotZoneInterceptorHolder;
    std::vector<std::unique_ptr<MouseHookRawCallback>> m_retiredHotZoneInterceptors;

    std::atomic<bool> m_hasRegionDragInterceptor{false};
    std::atomic<MouseHookRawCallback*> m_regionDragInterceptor{nullptr};
    std::unique_ptr<MouseHookRawCallback> m_regionDragInterceptorHolder;
    std::vector<std::unique_ptr<MouseHookRawCallback>> m_retiredRegionDragInterceptors;

    std::atomic<bool> m_hasMouseRemapInterceptor{false};
    std::atomic<MouseHookRawCallback*> m_mouseRemapInterceptor{nullptr};
    std::unique_ptr<MouseHookRawCallback> m_mouseRemapInterceptorHolder;
    std::vector<std::unique_ptr<MouseHookRawCallback>> m_retiredMouseRemapInterceptors;

    std::atomic<HANDLE> m_lastRawMouseDevice{nullptr};

    std::atomic<bool> m_hasPreInterceptor{false};
    std::atomic<MouseHookRawCallback*> m_preInterceptor{nullptr};
    std::unique_ptr<MouseHookRawCallback> m_preInterceptorHolder;
    std::vector<std::unique_ptr<MouseHookRawCallback>> m_retiredPreInterceptors;

    std::atomic<bool> m_hasInterceptor{false};
    std::atomic<MouseHookRawCallback*> m_interceptor{nullptr};
    std::unique_ptr<MouseHookRawCallback> m_interceptorHolder;
    std::vector<std::unique_ptr<MouseHookRawCallback>> m_retiredInterceptors;

    std::atomic<bool> m_hasActivityCallback{false};
    std::atomic<std::function<void(int, long, long)>*> m_activityCallback{nullptr};
    std::unique_ptr<std::function<void(int, long, long)>> m_activityCallbackHolder;
    std::vector<std::unique_ptr<std::function<void(int, long, long)>>> m_retiredActivityCallbacks;
    mutable std::mutex m_callbackMutex;
};

} // namespace tools3000::core

#endif // TOOLS3000_CORE_HOTKEY_MOUSEHOOK_H

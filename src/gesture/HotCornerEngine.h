#pragma once
// ─────────────────────────────────────────────────────────────────────────────
// HotCornerEngine — 屏幕触发角与贴边 8 热区 × 6 模态 × 多显示器引擎 (Issue #359 & #360)
//
// 职责：
//   1. 支持 4 个屏幕角落 + 4 条屏幕贴边（8 热区）与 6 种交互模态（悬停/左/右/中/滚轮上/下）
//   2. 支持全部显示器共用 + 按物理显示器独立覆写（Inherit / Custom / Disabled）
//   3. 自动屏蔽多显示器拼接共享内角与共享内边，杜绝跨屏误触
//   4. 接入 core::MouseHook 独立热区拦截槽 + 无焦点微光指示条，点击/滚轮 100% 不激活背后全屏窗口
//   5. 100% 向后兼容既有 HotCorner 四角接口与全部历史单测
// ─────────────────────────────────────────────────────────────────────────────

#ifndef TOOLS3000_GESTURE_HOTCORNER_ENGINE_H
#define TOOLS3000_GESTURE_HOTCORNER_ENGINE_H

#include "gesture/HotCornerTypes.h"
#include "gesture/HotCornerGeometry.h"

#include <windows.h>
#include <algorithm>
#include <atomic>
#include <chrono>
#include <condition_variable>
#include <cstdint>
#include <deque>
#include <functional>
#include <mutex>
#include <optional>
#include <shared_mutex>
#include <string>
#include <thread>
#include <unordered_map>
#include <vector>

namespace tools3000::gesture {

struct GestureAction;

class HotCornerEngine {
public:
    /// 测试或观测动作派发记录（供单元测试与 E2E 断言）
    struct DispatchRecord {
        std::string monitorId;
        HotZone zone = HotZone::None;
        HotZoneTrigger trigger = HotZoneTrigger::Hover;
        HotCornerConfig config{};
        HWND foregroundWindow = nullptr;
    };
    using ActionExecutorFn = std::function<bool(const DispatchRecord&)>;

    static HotCornerEngine& instance();

    /// 启动引擎后台线程并挂载低级鼠标热区交互拦截槽
    void start();

    /// 停止引擎后台线程、摘除钩子拦截槽并销毁微光指示浮层
    void stop();

    // ── 既有四角兼容接口（映射到 Shared Profile 的 Hover 模态，100% 源码兼容） ──

    void setCornerAction(HotCorner corner, const std::string& actionCmd, const std::string& commandParam = {});
    std::string getCornerAction(HotCorner corner) const;
    std::string getCornerCommandParam(HotCorner corner) const;
    void setCornerConfig(HotCorner corner, const HotCornerConfig& config);
    HotCornerConfig getCornerConfig(HotCorner corner) const;

    // ── 新版 8 热区 × 6 模态 × 多显示器接口 ─────────────────────────────────

    void setZoneTriggerConfig(HotZone zone, HotZoneTrigger trigger, const HotCornerConfig& config);
    HotCornerConfig getZoneTriggerConfig(HotZone zone, HotZoneTrigger trigger) const;

    void setSharedProfile(const HotZoneProfile& profile);
    HotZoneProfile getSharedProfile() const;

    void setMonitorOverrides(const std::unordered_map<std::string, MonitorHotZoneOverride>& overrides);
    void setMonitorOverride(const std::string& monitorId, const MonitorHotZoneOverride& ov);
    void removeMonitorOverride(const std::string& monitorId);
    std::unordered_map<std::string, MonitorHotZoneOverride> getMonitorOverrides() const;

    /// 全局启用/禁用
    void setEnabled(bool enabled);
    bool isEnabled() const { return m_enabled.load(std::memory_order_acquire); }

    /// 全屏免打扰
    void setAutoBypassFullscreen(bool enable) { m_autoBypassFullscreen.store(enable, std::memory_order_release); }
    bool autoBypassFullscreen() const { return m_autoBypassFullscreen.load(std::memory_order_acquire); }

    /// 设置悬停触发延迟（毫秒，上下界钳制 100~5000ms）
    void setTriggerDelay(int ms) { m_triggerDelayMs.store(std::clamp(ms, 100, 5000), std::memory_order_release); }
    int triggerDelay() const { return std::clamp(m_triggerDelayMs.load(std::memory_order_acquire), 100, 5000); }

    /// 贴边/贴角无焦点微光承接条开关（默认开启，#359）
    void setShowZoneIndicator(bool show);
    bool showZoneIndicator() const { return m_showZoneIndicator.load(std::memory_order_acquire); }

    /// 多显示器共享拼接内角与内边屏蔽开关（默认开启，防跨屏误触）
    void setIgnoreSharedEdges(bool ignore) { m_ignoreSharedEdges.store(ignore, std::memory_order_release); }
    bool ignoreSharedEdges() const { return m_ignoreSharedEdges.load(std::memory_order_acquire); }
    void setIgnoreSharedCorners(bool ignore) { setIgnoreSharedEdges(ignore); }
    bool ignoreSharedCorners() const { return ignoreSharedEdges(); }

    /// 实时枚举全部物理显示器拓扑信息（DPI 统一经 WinUtils::getMonitorDpiScale 单一事实源获取）
    static std::vector<MonitorRectInfo> enumerateMonitors();

    /// 检测指定点是否属于某个触发角（兼容旧接口）
    static HotCorner detectCorner(POINT pt);

    /// 检测指定角点是否紧邻另一块显示器的有效边界（多屏跨屏通道角）
    static bool isPassThroughCorner(POINT pt, HotCorner corner) noexcept;

    /// 纯策略判定：当鼠标左右键按住拖拽/画手势，或截图覆盖层处于激活态时，抑制悬停触发角误触
    static constexpr bool shouldSuppressTrigger(
        bool leftButtonDown,
        bool rightButtonDown,
        bool gestureTrackingActive,
        bool interactiveOverlayVisible) noexcept {
        return leftButtonDown || rightButtonDown || gestureTrackingActive || interactiveOverlayVisible;
    }

    /// 实时检测当前是否存在抑制悬停触发角的拖拽、手势追踪或交互式浮层
    static bool isInteractionBlockingHotCorner() noexcept;

    /// 实时检测当前是否存在抑制点击/滚轮热区的手势追踪或交互式浮层（不因本次点击键态自阻断）
    static bool isOverlayOrGestureBlockingInteractive() noexcept;

    /// 触发角动作前缀常量协议（完全向后兼容内置索引/旧别名与 keys:）
    static constexpr const char* kBuiltinActionPrefix = "builtin:";
    static constexpr const char* kHotkeyActionPrefix = "keys:";
    static constexpr const char* kRunProgramActionPrefix = "run:";
    static constexpr const char* kShellCommandActionPrefix = "shell:";
    static constexpr const char* kLuaScriptActionPrefix = "lua:";

    /// 将触发角动作字符串解析为标准 GestureAction（支持 builtin: / keys: / run: / shell: / lua: 及历史格式）
    static std::optional<GestureAction> parseActionString(const std::string& rawCmd,
                                                          const std::string& commandParam = {});

    /// 解析并执行单个触发角动作（复用 GestureAction 执行器，一步拉齐手势与触发角能力）
    static bool executeActionString(const std::string& rawCmd,
                                    void* foregroundWindow,
                                    bool executeSideEffect = true,
                                    const std::string& commandParam = {});

    // ── 低级钩子入口与离线单测注入接口 ──────────────────────────────────────

    /// 供 core::MouseHook::setHotZoneInterceptor 调用（返回 true 表示已消费拦截，绝不穿透至底层窗口）
    bool handleRawMouseEvent(int nCode, WPARAM wParam, const MSLLHOOKSTRUCT& data);

    /// 单元测试：同步注入鼠标点击/滚轮原始事件验证热区拦截、配对 UP 吞噬与多屏路由
    bool injectRawMouseEventForTesting(WPARAM wParam, const MSLLHOOKSTRUCT& data, bool dispatchSynchronously = true);

    /// 单元测试：覆写显示器拓扑快照（传空 vector 恢复真实系统枚举）
    void setMonitorsOverrideForTesting(std::vector<MonitorRectInfo> monitors);

    /// 单元测试：注入自定义动作执行器以观测触发细节（传空恢复真实 executeActionString）
    void setActionExecutorForTesting(ActionExecutorFn executor);

    /// 单元测试：覆写前台窗口句柄以验证不改变焦点与全屏避让（传 nullptr 且 overrideActive=false 恢复真实）
    void setForegroundWindowOverrideForTesting(HWND hwnd, bool overrideActive = true);

    /// 单元测试：显式设置当前活跃滞回热区（模拟光标先前已进入边缘/角落）
    void setActiveZoneForTesting(const std::string& monitorId, HotZone zone);

private:
    HotCornerEngine() = default;
    ~HotCornerEngine();
    HotCornerEngine(const HotCornerEngine&) = delete;
    HotCornerEngine& operator=(const HotCornerEngine&) = delete;

    void workerThread(std::stop_token stop);
    void refreshMonitorCacheLocked();
    void drainPendingDispatches();
    void executeDispatch(const DispatchRecord& record);
    bool isFullscreenBypassActive(HWND fg) const noexcept;
    void installHookInterceptorIfNeeded();
    void uninstallHookInterceptor();

    std::atomic<bool> m_running{false};
    std::atomic<bool> m_enabled{false};
    std::atomic<bool> m_autoBypassFullscreen{true};
    std::atomic<bool> m_ignoreSharedEdges{true};
    std::atomic<bool> m_showZoneIndicator{true};
    std::atomic<int> m_triggerDelayMs{300};
    std::atomic<uint8_t> m_swallowUpMask{0};       ///< bit0=LeftUp, bit1=RightUp, bit2=MiddleUp
    std::atomic<int64_t> m_lastWheelTriggerMs{0};  ///< 滚轮防抖时间戳（ms）
    std::atomic<bool> m_hookAttached{false};

    std::jthread m_thread;

    mutable std::shared_mutex m_stateMutex;
    HotZoneProfile m_sharedProfile{};
    std::unordered_map<std::string, MonitorHotZoneOverride> m_monitorOverrides;
    std::vector<MonitorRectInfo> m_cachedMonitors;
    bool m_hasMonitorsOverrideForTest = false;
    std::string m_activeMonitorId;
    HotZone m_activeZone = HotZone::None;

    std::mutex m_dispatchMutex;
    std::deque<DispatchRecord> m_dispatchQueue;
    ActionExecutorFn m_actionExecutorForTest;
    std::atomic<bool> m_hasFgOverrideForTest{false};
    std::atomic<uintptr_t> m_fgOverrideForTest{0};

    std::mutex m_waitMutex;
    std::condition_variable m_cv;
};

}  // namespace tools3000::gesture

#endif  // TOOLS3000_GESTURE_HOTCORNER_ENGINE_H

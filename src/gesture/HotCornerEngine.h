#pragma once
// ─────────────────────────────────────────────────────────────────────────────
// HotCornerEngine — 屏幕触发角引擎
//
// 职责:
//   1. 监控鼠标指针是否在屏幕的四个角落驻留
//   2. 在满足触发条件时执行相应的内置命令
// ─────────────────────────────────────────────────────────────────────────────

#ifndef TOOLS3000_GESTURE_HOTCORNER_ENGINE_H
#define TOOLS3000_GESTURE_HOTCORNER_ENGINE_H

#include <windows.h>
#include <algorithm>
#include <atomic>
#include <condition_variable>
#include <cstdlib>
#include <optional>
#include <thread>
#include <mutex>
#include <string>
#include <chrono>

namespace tools3000::gesture {

struct GestureAction;

/// 屏幕触发角位置
enum class HotCorner {
    None,
    TopLeft,
    TopRight,
    BottomLeft,
    BottomRight
};

/// 单个触发角的完整绑定配置（动作命令 + 可选内置命令参数，如 #39 布局 ID / #40 工作区 ID / #55 动作流 ID）
struct HotCornerConfig {
    std::string action;
    std::string commandParam;
};

class HotCornerEngine {
public:
    static HotCornerEngine& instance();

    /// 启动引擎后台线程
    void start();

    /// 停止引擎后台线程
    void stop();

    /// 设置某个角落的动作命令及可选参数 (空字符串代表禁用)
    void setCornerAction(HotCorner corner, const std::string& actionCmd, const std::string& commandParam = {});

    /// 获取角落动作
    std::string getCornerAction(HotCorner corner) const;

    /// 获取角落动作的附加参数
    std::string getCornerCommandParam(HotCorner corner) const;

    /// 设置/获取角落完整配置（动作 + 参数原子更新）
    void setCornerConfig(HotCorner corner, const HotCornerConfig& config);
    HotCornerConfig getCornerConfig(HotCorner corner) const;

    /// 全局启用/禁用
    void setEnabled(bool enabled);
    bool isEnabled() const { return m_enabled.load(); }

    /// 全屏免打扰
    void setAutoBypassFullscreen(bool enable) { m_autoBypassFullscreen.store(enable); }
    bool autoBypassFullscreen() const { return m_autoBypassFullscreen.load(); }

    /// 设置触发延迟（毫秒，上下界钳制 100~5000ms）
    void setTriggerDelay(int ms) { m_triggerDelayMs.store(std::clamp(ms, 100, 5000)); }
    int triggerDelay() const { return std::clamp(m_triggerDelayMs.load(), 100, 5000); }

    /// 多显示器共享拼接内角屏蔽开关（默认开启，防止跨屏横移光标在边缘接缝误触）
    void setIgnoreSharedCorners(bool ignore) { m_ignoreSharedCorners.store(ignore); }
    bool ignoreSharedCorners() const { return m_ignoreSharedCorners.load(); }

    /// 检测指定点是否属于某个触发角
    static HotCorner detectCorner(POINT pt);

    /// 检测指定角点是否紧邻另一块显示器的有效边界（多屏跨屏通道角）
    static bool isPassThroughCorner(POINT pt, HotCorner corner) noexcept;

    /// 纯策略判定：当鼠标左右键按住拖拽/画手势，或截图覆盖层处于激活态时，抑制触发角误触
    static constexpr bool shouldSuppressTrigger(
        bool leftButtonDown,
        bool rightButtonDown,
        bool gestureTrackingActive,
        bool interactiveOverlayVisible) noexcept {
        return leftButtonDown || rightButtonDown || gestureTrackingActive || interactiveOverlayVisible;
    }

    /// 实时检测当前是否存在抑制触发角的拖拽、手势追踪或交互式浮层
    static bool isInteractionBlockingHotCorner() noexcept;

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
    /// @param executeSideEffect false 时仅做纯解析校验（供单元测试验证，不真实触发副作用）
    static bool executeActionString(const std::string& rawCmd,
                                    void* foregroundWindow,
                                    bool executeSideEffect = true,
                                    const std::string& commandParam = {});

private:
    HotCornerEngine() = default;
    ~HotCornerEngine();
    HotCornerEngine(const HotCornerEngine&) = delete;
    HotCornerEngine& operator=(const HotCornerEngine&) = delete;

    void workerThread(std::stop_token stop);

    std::atomic<bool> m_running{false};
    std::atomic<bool> m_enabled{false};
    std::atomic<bool> m_autoBypassFullscreen{true}; // 默认开启全屏免打扰
    std::atomic<bool> m_ignoreSharedCorners{true};  // 默认屏蔽多屏拼接共享内角
    std::atomic<int> m_triggerDelayMs{300}; // 默认停留 300 毫秒触发

    std::jthread m_thread;

    static constexpr size_t CORNER_COUNT = 4;
    std::string m_actions[CORNER_COUNT];       // 对应 TopLeft, TopRight, BottomLeft, BottomRight
    std::string m_commandParams[CORNER_COUNT]; // 对应四个角的内置命令参数 (commandParam)
    mutable std::mutex m_mutex;
    std::mutex m_waitMutex;
    std::condition_variable m_cv;
};

} // namespace tools3000::gesture

#endif // TOOLS3000_GESTURE_HOTCORNER_ENGINE_H

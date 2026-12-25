#pragma once
// ─────────────────────────────────────────────────────────────────────────────
// MouseRemapper.h — 统一鼠标按键映射引擎（复用全局唯一 MouseHook + 被动 Raw Input 识别）
//
// 架构特性:
//   1. 严格复用全局唯一 MouseHook::setMouseRemapInterceptor，绝不新增第二条 WH_MOUSE_LL；
//   2. 默认关闭（enabled = false）：0 线程、0 窗口、0 挂钩、1 次 relaxed atomic 判空短路；
//   3. 支持中键 (middle) / 侧键 X1 (x1) / 侧键 X2 (x2) / 横向倾轮 (tilt_left, tilt_right)
//      + 修饰键 (ctrl/alt/shift) + 单击 / 双击 / 长按 + 分应用白/黑名单 + 多鼠标设备 VID/PID 过滤；
//   4. 支持屏蔽浏览器/系统默认中键滚动指示器（suppressMiddleAutoScroll，全局或指定应用）；
//   5. 轻量被动 WM_INPUT (RIDEV_INPUTSINK) 隐藏消息窗识别最近活动鼠标设备（0 拦截、0 延迟）；
//   6. 纯内存状态机 MouseRemapMatcher / MouseRemapStateMachine 零 Win32 副作用，100% 离线可测。
// ─────────────────────────────────────────────────────────────────────────────

#ifndef TOOLS3000_KEYBOARD_REMAPPER_MOUSEREMAPPER_H
#define TOOLS3000_KEYBOARD_REMAPPER_MOUSEREMAPPER_H

#include "core/commands/BuiltinCommandBus.h"

#include <windows.h>

#include <array>
#include <atomic>
#include <condition_variable>
#include <cstdint>
#include <deque>
#include <functional>
#include <mutex>
#include <optional>
#include <string>
#include <string_view>
#include <thread>
#include <unordered_map>
#include <vector>

#include <nlohmann/json.hpp>

namespace tools3000::keyboard_remapper {

/// 鼠标映射修饰键位掩码（禁止使用 MOD_CTRL 等 Windows 系统宏名，防止 C2059 冲突）
inline constexpr uint8_t MOUSE_MOD_CTRL = 0x01;
inline constexpr uint8_t MOUSE_MOD_ALT = 0x02;
inline constexpr uint8_t MOUSE_MOD_SHIFT = 0x04;

/// 计时边界与配置路径单一事实源常量
inline constexpr int kDefaultMouseLongPressMs = 380;
inline constexpr int kMinMouseLongPressMs = 180;
inline constexpr int kMaxMouseLongPressMs = 1500;
inline constexpr int kDefaultMouseDoubleClickMs = 280;
inline constexpr int kMinMouseDoubleClickMs = 150;
inline constexpr int kMaxMouseDoubleClickMs = 600;
inline constexpr const char* kMouseRemapperConfigPath = "/mouseRemapper";

enum class MouseRemapButton : uint8_t {
    None = 0,
    Middle = 1,
    X1 = 2,
    X2 = 3,
    TiltLeft = 4,
    TiltRight = 5,
};

enum class MouseTriggerMode : uint8_t {
    Click = 0,
    DoubleClick = 1,
    LongPress = 2,
};

enum class MouseAppScopeMode : uint8_t {
    All = 0,
    Whitelist = 1,
    Blacklist = 2,
};

enum class MouseTargetType : uint8_t {
    Disabled = 0,
    Combo = 1,
    Key = 2,
    Builtin = 3,
    Workflow = 4,
    Program = 5,
    Text = 6,
};

struct MouseRemapRule {
    std::string id;
    std::string name;
    bool enabled = true;
    MouseRemapButton button = MouseRemapButton::Middle;
    uint8_t modifiers = 0;  // MOUSE_MOD_CTRL | MOUSE_MOD_ALT | MOUSE_MOD_SHIFT
    MouseTriggerMode triggerMode = MouseTriggerMode::Click;
    int longPressMs = kDefaultMouseLongPressMs;
    int doubleClickMs = kDefaultMouseDoubleClickMs;
    MouseAppScopeMode appScopeMode = MouseAppScopeMode::All;
    std::vector<std::string> apps;  // 小写归一化进程名，如 "chrome.exe"
    std::string deviceFilter;       // 空=全部鼠标；否则匹配 VID_xxxx&PID_yyyy 或设备显示名
    MouseTargetType targetType = MouseTargetType::Disabled;
    std::string targetValue;
};

struct MouseRemapperSettings {
    bool enabled = false;
    bool suppressMiddleAutoScroll = false;
    std::vector<std::string> suppressMiddleAutoScrollApps;
    std::vector<MouseRemapRule> rules;
};

struct MouseDeviceInfo {
    HANDLE handle = nullptr;
    std::string rawPath;
    std::string deviceId;     // 稳定标识如 "VID_046D&PID_B023"
    std::string vendorName;   // 厂商名称如 "Logitech" / "Razer" / "Microsoft"
    std::string displayName;  // 人类可读摘要如 "Logitech Mouse (VID_046D&PID_B023)"
    bool isActive = false;
};

struct MouseRemapContext {
    uint8_t modifiers = 0;
    std::string foregroundProcess;
    std::string activeDeviceId;
    std::string activeDeviceName;
    uint64_t nowMs = 0;
    bool targetIsOwnProcess = false;  // 光标下目标顶层窗是否归属 Tools3000 自身进程/交互浮层（豁免拦截与中键屏蔽）
};

struct MouseTargetWindowInfo {
    HWND rootHwnd = nullptr;
    DWORD pid = 0;
    std::string processName;
    bool isOwnProcess = false;
};

enum class MouseRemapActionKind : uint8_t {
    None = 0,
    DispatchRule = 1,
    ReplayNativeClick = 2,
    SuppressOnly = 3,
};

struct MouseRemapDecision {
    bool consumeEvent = false;
    MouseRemapActionKind action = MouseRemapActionKind::None;
    MouseRemapButton replayButton = MouseRemapButton::None;
    uint8_t triggerModifiers = 0;
    MouseRemapRule matchedRule{};
    bool scheduleTimer = false;
    uint64_t nextTimerDeadlineMs = 0;
};

/// 纯函数解析/匹配器（无 Win32 副作用，供运行时与离线单元测试共享 SSOT）
class MouseRemapMatcher final {
public:
    static MouseRemapButton parseButton(std::string_view raw) noexcept;
    static const char* buttonToString(MouseRemapButton btn) noexcept;

    static MouseTriggerMode parseTriggerMode(std::string_view raw) noexcept;
    static const char* triggerModeToString(MouseTriggerMode mode) noexcept;

    static MouseAppScopeMode parseAppScopeMode(std::string_view raw) noexcept;
    static const char* appScopeModeToString(MouseAppScopeMode mode) noexcept;

    static MouseTargetType parseTargetType(std::string_view raw) noexcept;
    static const char* targetTypeToString(MouseTargetType type) noexcept;

    static uint8_t parseModifiersJson(const nlohmann::json& arr) noexcept;
    static nlohmann::json modifiersToJson(uint8_t mods);

    static int clampLongPressMs(int raw) noexcept;
    static int clampDoubleClickMs(int raw) noexcept;
    static std::string normalizeProcessName(std::string_view raw);

    /// 解析 Raw Input 设备路径 (RIDI_DEVICENAME) 提取稳定 VID/PID 与可读厂商摘要
    static MouseDeviceInfo parseDeviceInfoFromPath(std::string_view rawPath, HANDLE handle = nullptr);

    /// 解析内置命令值（同时支持枚举数字、snake_case 与 PascalCase 名称如 "OpenSuperPanel"）
    static std::optional<tools3000::core::BuiltinCommand> parseBuiltinCommandName(std::string_view raw) noexcept;

    static bool isOwnProcessName(std::string_view processName) noexcept;

    /// 判定目标窗口是否应豁免鼠标映射规则与中键滚动屏蔽（含同进程 PinWindow / 截图 / 录屏 / 菜单及 Tools3000 UI 进程）
    static bool shouldExemptTarget(bool isCurrentProcessWindow, std::string_view targetProcess) noexcept;

    /// 纯策略目标窗口归属解析：优先采信光标下顶层窗口 (WindowFromPoint -> GA_ROOT)，仅当光标未命中任何窗口时回退前台窗口；
    /// 命中当前进程 (currentPid) 时零进程查询立即短路豁免。
    static MouseTargetWindowInfo resolveTargetWindowPolicy(
        HWND cursorRootHwnd,
        DWORD cursorPid,
        HWND foregroundHwnd,
        DWORD foregroundPid,
        DWORD currentPid,
        std::string_view cachedForegroundProcess,
        const std::function<std::string(DWORD)>& pidProcessLookup);

    static bool matchesAppScope(
        MouseAppScopeMode mode,
        const std::vector<std::string>& apps,
        std::string_view foregroundProcess) noexcept;

    static bool matchesDeviceFilter(
        std::string_view filter,
        std::string_view deviceId,
        std::string_view deviceName) noexcept;

    static bool shouldSuppressMiddleAutoScroll(
        const MouseRemapperSettings& settings,
        std::string_view foregroundProcess) noexcept;

    struct MatchedButtonRules {
        const MouseRemapRule* clickRule = nullptr;
        const MouseRemapRule* doubleClickRule = nullptr;
        const MouseRemapRule* longPressRule = nullptr;

        bool hasAny() const noexcept {
            return clickRule != nullptr || doubleClickRule != nullptr || longPressRule != nullptr;
        }
    };

    /// 按优先级（设备+白名单 > 单维限定 > 全局）为指定按钮+修饰键挑选当前上下文最匹配的规则组
    static MatchedButtonRules matchRulesForButton(
        const MouseRemapperSettings& settings,
        MouseRemapButton button,
        uint8_t modifiers,
        std::string_view foregroundProcess,
        std::string_view activeDeviceId,
        std::string_view activeDeviceName) noexcept;

    /// 配置结构 <-> 标准化 JSON 双向序列化
    static MouseRemapperSettings settingsFromJson(const nlohmann::json& raw);
    static nlohmann::json settingsToJson(const MouseRemapperSettings& settings);
    static nlohmann::json buildDefaultSettingsJson();
};

/// 纯内存时间驱动鼠标映射状态机（无锁无 Win32 副作用，支持离线精确时间推进单测）
class MouseRemapStateMachine final {
public:
    void setSettings(const MouseRemapperSettings& settings);
    const MouseRemapperSettings& settings() const noexcept { return m_settings; }

    /// 重置全部按钮槽位与挂起计时器
    void reset() noexcept;

    /// 处理一条原始鼠标事件（支持 WM_MBUTTONDOWN/UP, WM_XBUTTONDOWN/UP, WM_MOUSEHWHEEL）
    MouseRemapDecision onMouseMessage(
        WPARAM wParam,
        DWORD mouseData,
        const MouseRemapContext& ctx);

    /// 推进单调时钟检查已到期的长按 / 双击定时器，返回所有到期决策
    std::vector<MouseRemapDecision> onTick(uint64_t nowMs);

    /// 查询最近一个待到期的定时器绝对时间戳（0 表示当前无挂起计时器）
    uint64_t nextDeadlineMs() const noexcept;

    /// 当前是否有按钮处于按压/等待双击状态
    bool hasPendingState() const noexcept;

private:
    enum class SlotPhase : uint8_t {
        Idle = 0,
        ConsumedClickDown = 1,
        HoldingForLongPress = 2,
        LongPressFired = 3,
        FirstClickDown = 4,
        WaitingSecondClick = 5,
        SecondClickDown = 6,
    };

    struct ButtonSlot {
        SlotPhase phase = SlotPhase::Idle;
        MouseRemapButton button = MouseRemapButton::None;
        uint8_t armedModifiers = 0;
        uint64_t deadlineMs = 0;
        bool hasClickRule = false;
        bool hasDoubleClickRule = false;
        bool hasLongPressRule = false;
        bool suppressMiddleFallback = false;
        MouseRemapRule clickRule{};
        MouseRemapRule doubleClickRule{};
        MouseRemapRule longPressRule{};

        void clear() noexcept {
            phase = SlotPhase::Idle;
            button = MouseRemapButton::None;
            armedModifiers = 0;
            deadlineMs = 0;
            hasClickRule = false;
            hasDoubleClickRule = false;
            hasLongPressRule = false;
            suppressMiddleFallback = false;
            clickRule = {};
            doubleClickRule = {};
            longPressRule = {};
        }
    };

    static size_t slotIndexForButton(MouseRemapButton btn) noexcept;
    static MouseRemapDecision makeDispatchDecision(
        const MouseRemapRule& rule,
        uint8_t modifiers,
        bool consumeEvent);
    static MouseRemapDecision makeFallbackOrSuppressDecision(
        MouseRemapButton btn,
        bool suppressMiddleFallback,
        uint8_t modifiers,
        bool consumeEvent) noexcept;

    MouseRemapDecision handleButtonDown(MouseRemapButton btn, const MouseRemapContext& ctx);
    MouseRemapDecision handleButtonUp(MouseRemapButton btn, const MouseRemapContext& ctx);
    MouseRemapDecision handleTilt(MouseRemapButton btn, const MouseRemapContext& ctx);

    MouseRemapperSettings m_settings{};
    // 槽位 0=Middle, 1=X1, 2=X2
    std::array<ButtonSlot, 3> m_slots{};
};

/// 运行时统一鼠标按键映射宿主引擎（复用全局唯一 MouseHook + 被动 Raw Input 监听）
class MouseRemapper final {
public:
    static MouseRemapper& instance();

    /// 初始化：从 ConfigManager 读取 /mouseRemapper，默认关闭态保持 0 线程 0 挂钩
    void initialize();

    /// 初始化并在全局 MessageBridge 上统一注册全部 mouseRemapper.* IPC 处理器
    void initializeAndRegisterIpc();

    /// 优雅停机：卸除 MouseHook 拦截槽、停止被动 Raw Input 消息窗与后台工作线程
    void shutdown();

    /// 零开销热路径开关判断
    bool isEnabled() const noexcept {
        return m_enabled.load(std::memory_order_acquire);
    }

    /// 启停开关（同步持久化至 /mouseRemapper）
    bool setEnabled(bool enabled);

    /// 更新当前前台进程名缓存（由宿主前台窗口变化回调调用，钩子热路径 0 OpenProcess）
    void updateForegroundProcess(const std::string& processName);

    /// 重置运行期状态机与待执行计时器（锁屏/休眠/切全屏游戏时调用）
    void resetRuntimeState();

    /// IPC: mouseRemapper.getSettings
    nlohmann::json getSettingsJson() const;

    /// IPC: mouseRemapper.updateSettings
    nlohmann::json updateSettings(const nlohmann::json& params);

    /// IPC: mouseRemapper.listDevices
    nlohmann::json listMouseDevicesJson() const;

    /// IPC: mouseRemapper.resetState
    nlohmann::json resetRuntimeStateJson();

    /// 枚举当前系统已连接的 Raw Input 鼠标设备（供前端下拉框挑选）
    std::vector<MouseDeviceInfo> enumerateMouseDevices() const;

private:
    MouseRemapper() = default;
    ~MouseRemapper();
    MouseRemapper(const MouseRemapper&) = delete;
    MouseRemapper& operator=(const MouseRemapper&) = delete;

    struct AsyncActionTask {
        MouseRemapActionKind kind = MouseRemapActionKind::None;
        MouseRemapButton replayButton = MouseRemapButton::None;
        uint8_t triggerModifiers = 0;
        uint64_t generation = 0;
        MouseRemapRule rule{};
        void* targetWindow = nullptr;
    };

    void loadFromConfigLocked();
    void saveToConfigLocked() const;
    void applyRuntimeAttachment(bool wantEnabled, bool hasDeviceFilteredRules);
    void attachMouseHook();
    void detachMouseHook();
    void startWorker();
    void stopWorker();
    void workerLoop();
    void startRawInputListener();
    void stopRawInputListener();
    void rawInputThreadMain(HANDLE readyEvent);
    void onRawMouseDeviceActivity(HANDLE hDevice) noexcept;

    bool handleRawMouseEvent(int nCode, WPARAM wParam, const MSLLHOOKSTRUCT& data) noexcept;
    MouseTargetWindowInfo resolveTargetWindowAtPoint(POINT pt) noexcept;
    std::string lookupProcessNameForPidCached(DWORD pid) noexcept;
    void enqueueTask(AsyncActionTask task);
    void executeActionTask(const AsyncActionTask& task) noexcept;
    static void replayNativeMouseClick(MouseRemapButton btn) noexcept;
    static void sendKeyOrCombo(uint8_t targetMods, uint32_t targetVk, uint8_t triggerMods) noexcept;
    static uint8_t queryLiveMouseModifiers() noexcept;
    static LRESULT CALLBACK rawInputWndProc(HWND hwnd, UINT msg, WPARAM wParam, LPARAM lParam);

    mutable std::mutex m_configMutex;
    MouseRemapperSettings m_settings{};
    bool m_initialized = false;

    mutable std::mutex m_machineMutex;
    MouseRemapStateMachine m_machine;
    std::array<HWND, 3> m_slotTargetWindows{};

    mutable std::mutex m_fgMutex;
    std::string m_cachedFgExeLower;
    DWORD m_cachedHoverPid = 0;
    std::string m_cachedHoverExeLower;

    mutable std::mutex m_deviceMutex;
    std::unordered_map<HANDLE, MouseDeviceInfo> m_deviceCache;
    std::string m_activeDeviceId;
    std::string m_activeDeviceName;
    HANDLE m_lastResolvedRawHandle = nullptr;

    std::atomic<bool> m_enabled{false};
    std::atomic<bool> m_hookAttached{false};
    std::atomic<uint64_t> m_resetGeneration{0};

    std::mutex m_workerLifecycleMutex;
    std::thread m_workerThread;
    std::mutex m_taskMutex;
    std::condition_variable m_taskCv;
    std::deque<AsyncActionTask> m_taskQueue;
    bool m_timerWakePending = false;
    std::atomic<bool> m_workerRunning{false};

    std::mutex m_rawInputLifecycleMutex;
    std::thread m_rawInputThread;
    std::atomic<HWND> m_rawInputHwnd{nullptr};
    std::atomic<bool> m_rawInputRunning{false};
};

}  // namespace tools3000::keyboard_remapper

#endif  // TOOLS3000_KEYBOARD_REMAPPER_MOUSEREMAPPER_H

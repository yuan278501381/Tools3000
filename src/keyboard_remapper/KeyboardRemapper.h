#pragma once
// ─────────────────────────────────────────────────────────────────────────────
// KeyboardRemapper.h — 统一键盘映射引擎与分应用改键管理器
//
// 架构特性:
//   1. 统一三层规则：单键映射 (Key -> Key/Combo/Program/Text/Disabled)、
//      快捷键映射 (Mods+Key -> Combo/Key/Program/Text/Disabled)、
//      CapsLock 引导层 (长按 CapsLock + Key -> Key/Combo/Program/Text/Disabled)。
//   2. 出厂默认关闭：关闭态下仅 1 次无锁 atomic 读取 (<1ns) 短路，0 线程、0 堆分配。
//   3. 256 位触发 VK 兴趣位图：开启态下日常打字无关按键仅 2 次无锁原子读 (<3ns) 直通，
//      0 互斥锁、0 字符串拷贝、0 Rust FFI。
//   4. 纯 Rust 零依赖状态机静态库 (tools3000_kbd_remap_rs.lib) 裁决滚键防卡键、
//      分应用覆写、长按防重触发程序护栏与 OS 级安全放行 (Ctrl+Alt+Del / Win+L)。
//   5. 差量修饰键无损注入 (Delta Modifier Injection) 与静默无黑框异步程序启动器
//      全部在按需拉起的后台工作线程执行，严禁阻塞 WH_KEYBOARD_LL；外层异常熔断零连坐。
// ─────────────────────────────────────────────────────────────────────────────

#ifndef TOOLS3000_KEYBOARD_REMAPPER_H
#define TOOLS3000_KEYBOARD_REMAPPER_H

#include "core/commands/BuiltinCommandBus.h"

#include <windows.h>

#include <array>
#include <atomic>
#include <condition_variable>
#include <cstdint>
#include <deque>
#include <mutex>
#include <optional>
#include <string>
#include <thread>
#include <unordered_map>
#include <vector>

#include <nlohmann/json.hpp>

struct RemapperEngine;

namespace tools3000::keyboard_remapper {

/// Remapper 内部维护/控制/文本回放注入防递归标记 ("T3KR") —— 在 KeyboardHook 入口硬短路
inline constexpr ULONG_PTR kRemapperInjectedTag = 0x54334B52u;

/// Remapper 映射按键产物专属标记 ("T3RO") —— 与 KeyboardHook::kRemapperOutputExtraInfoTag 对齐，
/// 严禁重入 Remapper 与保守观察层，允许参与修饰键跟踪与热键匹配层触发 Tools3000 自身快捷键
inline constexpr ULONG_PTR kRemapperOutputTag = 0x5433524Fu;

/// 修饰键位掩码（禁止使用 MOD_CTRL 等 Windows 系统宏名，防止 C2059 冲突）
inline constexpr uint8_t REMAP_MOD_CTRL = 0x01;
inline constexpr uint8_t REMAP_MOD_ALT = 0x02;
inline constexpr uint8_t REMAP_MOD_SHIFT = 0x04;
inline constexpr uint8_t REMAP_MOD_WIN = 0x08;

/// 输出动作标志位（与 Rust 引擎 REMAP_ACTION_FLAG_* 单一事实源对齐）
inline constexpr uint8_t REMAP_ACTION_FLAG_STRIP_SOURCE_MODS = 0x01;
inline constexpr uint8_t REMAP_ACTION_FLAG_IS_REPEAT = 0x02;

/// 多步键盘宏与模板直输安全上限常量
inline constexpr size_t kMaxMacroSteps = 32;
inline constexpr uint32_t kMinMacroDelayMs = 1;
inline constexpr uint32_t kMaxMacroStepDelayMs = 5000;
inline constexpr uint32_t kMaxMacroTotalDelayMs = 10000;
inline constexpr size_t kClipboardPasteThresholdChars = 32;

/// 外部程序启动规范
struct ProgramLaunchSpec {
    std::string path;
    std::string args;
    std::string workingDir;
    bool hideWindow = true;
    bool runAsAdmin = false;
    std::string runMode = "activate_or_run"; // "activate_or_run" | "toggle_or_run" | "always_new"
};

/// 外部程序启动结果（供测试按钮与单元测试断言）
struct ProgramLaunchResult {
    bool success = false;
    uint32_t pid = 0;
    uint32_t win32Error = 0;
    std::string error;
};

/// 键盘映射绑定的内置命令规范
struct BuiltinCommandSpec {
    tools3000::core::BuiltinCommand command = tools3000::core::BuiltinCommand::MinimizeWindow;
    std::string param;
};

/// 多步键序宏单步规范
struct MacroStepSpec {
    std::string kind = "combo";  // "combo" | "key" | "text" | "delay"
    std::string value;           // combo 如 "Ctrl+C", key 如 "Tab", text 文本内容
    uint32_t delayMs = 20;       // [1, 5000]（仅 delay 步生效，总延迟上限 10000ms）
};

/// 多步键序宏完整序列规范
struct MacroSequenceSpec {
    std::vector<MacroStepSpec> steps;
};

/// 零副作用真实 Rust 引擎单次按键探测结果（供单元测试与诊断精确断言优先级与目标）
struct RemapProbeResult {
    bool consumed = false;
    uint8_t actionKind = 0;
    uint8_t targetMods = 0;
    uint32_t targetVk = 0;
    uint32_t payloadIndex = 0;
    std::string text;
};

class KeyboardRemapper {
public:
    static KeyboardRemapper& instance();

    /// 初始化：从 ConfigManager 读取 /keyboardRemapper（含一次性无损旧配置迁移）
    void initialize();

    /// 安全停机：停止后台投递线程并释放 Rust 状态机实例
    void shutdown();

    /// 零开销热路径开关判断
    bool isEnabled() const noexcept {
        return m_enabled.load(std::memory_order_acquire) &&
               !m_circuitBreakerTripped.load(std::memory_order_acquire);
    }

    /// 启停开关（同步持久化至 /keyboardRemapper/enabled 与 /plugins/keyboard_remapper/enabled）
    bool setEnabled(bool enabled);

    /// 更新前台窗口进程名缓存（由宿主 EVENT_SYSTEM_FOREGROUND 调用，钩子热路径 0 OpenProcess）
    void updateForegroundProcess(const std::string& processName);

    /// 重置运行期按键状态机（锁屏/休眠/进入全屏游戏/进入远控时调用，防粘滞卡键）
    void resetRuntimeState();

    /// 同步全屏游戏自动避让挂起态（全屏下仅放行显式勾选 allowInFullscreen 的全局规则或分应用专属规则）
    void setFullscreenSuspended(bool suspended);

    /// 无锁查询当前是否存在允许在全屏应用中生效的映射规则（无此类规则时钩子热路径 1ns 短路跳过）
    bool hasFullscreenAllowedRules() const noexcept {
        return m_hasFullscreenAllowedRules.load(std::memory_order_acquire);
    }

    /// 底层键盘钩子入口：返回 true 表示吞掉原按键并已接管映射；外层自带异常熔断零连坐保护
    bool handleLowLevelKey(const KBDLLHOOKSTRUCT& data, WPARAM wParam) noexcept;

    /// 获取当前完整配置 JSON（供 IPC keyboardRemapper.getSettings）
    nlohmann::json getSettingsJson() const;

    /// 局部或全量更新配置（供 IPC keyboardRemapper.updateSettings）
    nlohmann::json updateSettings(const nlohmann::json& params);

    /// 一键套用 CapsLock 引导层经典布局预设 ("arrows_ijkl" | "arrows_vim" | "arrows_esdf")
    nlohmann::json applyPreset(const std::string& presetId);

    /// 测试运行外部程序规范（供前端“测试运行”按钮与自动化验证）
    nlohmann::json testLaunchProgram(const nlohmann::json& programJson) const;

    /// 弹出短命隔离文件对话框选择可执行程序（供 IPC keyboardRemapper.browseProgram）
    nlohmann::json browseProgram(HWND ownerHwnd = nullptr) const;

    /// 校验并在工作线程试跑多步宏序列（供测试与诊断验证）
    nlohmann::json testRunMacro(const nlohmann::json& macroStepsJson);

    /// 外部程序启动模式三态归一化 ("activate_or_run" | "toggle_or_run" | "always_new")
    static std::string normalizeProgramRunMode(const std::string& raw);
    /// 外部程序配置 JSON 归一化与结构体解析（供持久化序列化、反序列化与单元测试共享单一事实源）
    static nlohmann::json normalizeProgramSpecJson(const nlohmann::json& rawProg, const std::string& fallbackPath = {});
    static ProgramLaunchSpec parseProgramSpecJson(const nlohmann::json& rawProg, const std::string& fallbackPath = {});

    /// 应用/分组方案绑定进程名数组归一化（优先 processNames[]，空或缺失回退旧单字段 processName；小写去路径去重保序）
    static std::vector<std::string> normalizeProfileProcessNames(const nlohmann::json& profileJson);

    /// 零副作用探测真实 Rust 状态机在指定前台进程与修饰键下的裁决结果（不注入任何 OS 按键）
    RemapProbeResult probeKeyForTesting(
        uint32_t vk,
        uint8_t modsMask,
        const std::string& fgExe,
        bool viaCapsLayer = false);

    /// 多步键序宏纯函数解析、序列化与摘要格式化（供持久化与离线单元测试 100% 覆盖）
    static std::vector<MacroStepSpec> parseMacroStepsJson(const nlohmann::json& rawSteps);
    static nlohmann::json serializeMacroStepsJson(const std::vector<MacroStepSpec>& steps);
    static std::string formatMacroStepsSummary(const std::vector<MacroStepSpec>& steps);

    /// 展开多行文本模板动态变量 ({{date}} / {{time}} / {{datetime}})，支持注入固定时间离线单测
    static std::string expandTextTemplateVariables(
        std::string_view rawTemplate,
        std::optional<SYSTEMTIME> overrideLocalTime = std::nullopt);

    /// 判断文本直输是否应优先走无损剪贴板原子粘贴（含换行或超过 32 字符）
    static bool shouldUseClipboardPasteForText(std::wstring_view wtext) noexcept;

    /// 静默安全拉起外部程序核心实现（供后台工作线程与单元测试共用）
    static ProgramLaunchResult launchProgramSpec(const ProgramLaunchSpec& spec) noexcept;

    /// 物理修饰键软释放引用计数状态机（按 8 个左/右物理修饰键槽位与触发 VK 精确配对，纯内存零 OS 依赖）
    struct StrippedModifierTracker {
        std::array<uint16_t, 8> slotHoldCount{};
        std::unordered_map<uint32_t, uint8_t> heldBitsByTriggerVk;

        /// 首次按下需剥离源修饰键时登记，返回本次从 0->1 需要新发 KEYUP 的 8 位物理位图
        uint8_t acquireForKeyDown(uint32_t triggerVk, uint8_t strippedPhysBits) noexcept;
        /// 抬起释放时递减引用计数，返回本次从 1->0 计数归零（候选复原）的 8 位物理位图
        uint8_t releaseForKeyUp(uint32_t triggerVk) noexcept;
        /// 查询指定触发键当前已登记的剥离物理位图（供长按连发续期软释放窗）
        uint8_t heldBitsForTrigger(uint32_t triggerVk) const noexcept;
        /// 返回当前所有引用计数大于 0 的 8 位物理修饰键位图
        uint8_t activePhysBits() const noexcept;
        /// 清空全部计数与登记表
        void reset() noexcept;
    };

    /// 键名 <-> Windows 虚拟键码转换辅助（含 F13-F24 全量支持，供单元测试与配置校验复用）
    static uint32_t parseKeyNameToVk(const std::string& keyName);
    static std::string formatVkToKeyName(uint32_t vk);
    static bool isExtendedFunctionKeyVk(uint32_t vk) noexcept;
    static bool isInternalInjectedExtraInfo(ULONG_PTR extraInfo) noexcept;
    static bool shouldAcceptLowLevelKeyEvent(const KBDLLHOOKSTRUCT& data) noexcept;
    static bool parseComboString(const std::string& comboStr, uint8_t& outMods, uint32_t& outVk);
    static bool isOsProtectedCombo(uint8_t mods, uint32_t vk) noexcept;
    static std::optional<tools3000::core::BuiltinCommand> parseBuiltinCommandValue(const std::string& raw) noexcept;
    static bool isForegroundMenuActive() noexcept;
    static nlohmann::json buildDefaultSettingsJson();
    static nlohmann::json buildPresetCapsRules(const std::string& presetId);

    /// 纯策略：结合 4 位需释放修饰键掩码、钩子 8 位物理真态与异步逻辑键表，精确采集需软释放的左/右物理键位图
    static uint8_t resolvePhysicalModBitsToRelease(
        uint8_t modMask,
        uint8_t hookPhysBits,
        uint8_t asyncPhysBits) noexcept;

    /// 纯策略：结合已软释放位图、最新物理真态与当前仍被持续剥离的位图，决定需要补回 DOWN 的物理键位图
    static uint8_t resolvePhysicalModBitsToRestore(
        uint8_t releasedPhysBits,
        uint8_t hookPhysBitsNow,
        bool hookPhysicalTrackingActive,
        uint8_t activeStrippedPhysBits = 0) noexcept;

    /// 纯策略：在 SendInput 补回修饰键 DOWN 返回后复核最新物理真态，计算需立即补发 KEY_UP 解卡的竞态修饰键位图
    static uint8_t computeStuckRestoreBitsAfterSend(
        uint8_t restoredPhysBits,
        uint8_t hookPhysBitsPost,
        bool hookPhysicalTrackingActive) noexcept;

    /// 纯策略：将 8 位物理修饰键位图展开为确定性顺序的左/右虚拟键码列表 (VK_LCONTROL..VK_RWIN)
    static std::vector<uint32_t> expandPhysicalModBitsToVks(uint8_t physBits);

    /// 纯策略：判断内置命令是否会直接/间接合成按键或受源修饰键串键干扰
    static bool builtinCommandNeedsModifierStrip(tools3000::core::BuiltinCommand cmd) noexcept;

private:
    KeyboardRemapper() = default;
    ~KeyboardRemapper();

    KeyboardRemapper(const KeyboardRemapper&) = delete;
    KeyboardRemapper& operator=(const KeyboardRemapper&) = delete;

    struct AsyncInjectionTask {
        uint8_t kind = 0;  // 1=KeyDown(strip), 2=KeyUp(strip), 3=SendCombo, 4=SendText, 5=TapToggleCaps, 6=TapEscape, 7=LaunchProgram, 8=ExecCommand, 9=ExecMacro, 10=ExecWorkflow
        uint8_t targetMods = 0;
        uint8_t sourceMods = 0;
        uint8_t flags = 0;
        uint32_t vk = 0;
        uint32_t triggerVk = 0;
        uint64_t generation = 0;
        std::wstring textW;
        std::string textUtf8;
        ProgramLaunchSpec program;
        BuiltinCommandSpec builtinCommand;
        MacroSequenceSpec macro;
        std::string workflowId;
        void* targetWindow = nullptr;
    };

    void ensureEngineLocked();
    void loadFromConfigLocked();
    void saveToConfigLocked() const;
    void rebuildRustRulesLocked();
    void startInjectorWorkerLocked();
    void stopInjectorWorker();
    void injectorWorkerLoop();
    void enqueueAsyncTask(AsyncInjectionTask task);
    void pushStateChangedEvents(bool enabled) const;
    bool isTriggerVkWatchedFast(uint32_t vk) const noexcept;
    void executeAsyncTask(const AsyncInjectionTask& task) noexcept;
    void restoreReleasedModifiersIfPhysicallyHeld(uint8_t releasedPhysBits) noexcept;
    bool sleepInterruptible(uint32_t ms, uint64_t expectedGen) const noexcept;
    void sendExpandedTextNoThrow(const std::string& rawUtf8, uint64_t expectedGen) const noexcept;
    void executeMacroSequenceNoThrow(const MacroSequenceSpec& macro, uint64_t expectedGen) const noexcept;

    static bool isExtendedVirtualKey(uint32_t vk) noexcept;
    static INPUT makeKeyboardInput(uint32_t vk, bool isKeyUp, ULONG_PTR extraInfo = kRemapperInjectedTag) noexcept;
    static INPUT makeRemappedOutputInput(uint32_t vk, bool isKeyUp) noexcept;
    static INPUT makeInternalControlInput(uint32_t vk, bool isKeyUp) noexcept;
    static void sendSingleKeyImmediate(uint32_t vk, bool isKeyUp) noexcept;
    static uint8_t queryAsyncPhysicalModBits() noexcept;
    static uint8_t queryLiveLogicalModMask() noexcept;
    static void emitModifierSuppressionPulses(uint8_t modMask) noexcept;
    static void appendRestoreSuppressionPulses(std::vector<INPUT>& seq, uint8_t restoredModMask);

    mutable std::mutex m_stateMutex;
    nlohmann::json m_settings = nlohmann::json::object();
    bool m_initialized = false;

    mutable std::mutex m_engineMutex;
    RemapperEngine* m_engine = nullptr;
    std::vector<ProgramLaunchSpec> m_programTable;
    std::vector<BuiltinCommandSpec> m_commandTable;
    std::vector<MacroSequenceSpec> m_macroTable;
    std::vector<std::string> m_workflowTable;

    mutable std::mutex m_fgMutex;
    std::string m_cachedFgExeLower;

    std::atomic<bool> m_enabled{false};
    std::atomic<bool> m_fullscreenSuspended{false};
    std::atomic<bool> m_hasFullscreenAllowedRules{false};
    std::atomic<bool> m_hasActiveState{false};
    std::atomic<bool> m_hasPlainEscWindowCmd{false};
    std::atomic<bool> m_excludesSelfProcess{false};
    std::array<std::atomic<uint64_t>, 4> m_triggerVkBitmap{0, 0, 0, 0};
    std::atomic<bool> m_circuitBreakerTripped{false};
    std::atomic<uint32_t> m_consecutiveHookErrors{0};
    std::atomic<uint8_t> m_activeStrippedPhysBits{0};
    std::atomic<uint64_t> m_resetGeneration{0};

    std::mutex m_workerLifecycleMutex;
    std::thread m_injectorThread;
    std::mutex m_taskMutex;
    std::condition_variable m_taskCv;
    std::deque<AsyncInjectionTask> m_taskQueue;
    std::atomic<bool> m_workerRunning{false};
    StrippedModifierTracker m_strippedTracker;
};

}  // namespace tools3000::keyboard_remapper

#endif  // TOOLS3000_KEYBOARD_REMAPPER_H

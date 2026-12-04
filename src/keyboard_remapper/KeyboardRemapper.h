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
#include <vector>

#include <nlohmann/json.hpp>

struct RemapperEngine;

namespace tools3000::keyboard_remapper {

/// 注入事件防递归标记 ("T3KR")
inline constexpr ULONG_PTR kRemapperInjectedTag = 0x54334B52u;

/// 修饰键位掩码（禁止使用 MOD_CTRL 等 Windows 系统宏名，防止 C2059 冲突）
inline constexpr uint8_t REMAP_MOD_CTRL = 0x01;
inline constexpr uint8_t REMAP_MOD_ALT = 0x02;
inline constexpr uint8_t REMAP_MOD_SHIFT = 0x04;
inline constexpr uint8_t REMAP_MOD_WIN = 0x08;

/// 外部程序启动规范
struct ProgramLaunchSpec {
    std::string path;
    std::string args;
    std::string workingDir;
    bool hideWindow = true;
    bool runAsAdmin = false;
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

    /// 静默安全拉起外部程序核心实现（供后台工作线程与单元测试共用）
    static ProgramLaunchResult launchProgramSpec(const ProgramLaunchSpec& spec) noexcept;

    /// 键名 <-> Windows 虚拟键码转换辅助（供单元测试与配置校验复用）
    static uint32_t parseKeyNameToVk(const std::string& keyName);
    static bool parseComboString(const std::string& comboStr, uint8_t& outMods, uint32_t& outVk);
    static bool isOsProtectedCombo(uint8_t mods, uint32_t vk) noexcept;
    static std::optional<tools3000::core::BuiltinCommand> parseBuiltinCommandValue(const std::string& raw) noexcept;
    static bool isForegroundMenuActive() noexcept;
    static nlohmann::json buildDefaultSettingsJson();
    static nlohmann::json buildPresetCapsRules(const std::string& presetId);

private:
    KeyboardRemapper() = default;
    ~KeyboardRemapper();

    KeyboardRemapper(const KeyboardRemapper&) = delete;
    KeyboardRemapper& operator=(const KeyboardRemapper&) = delete;

    struct AsyncInjectionTask {
        uint8_t kind = 0;  // 3=SendCombo, 4=SendText, 5=TapToggleCaps, 6=TapEscape, 7=LaunchProgram, 8=ExecCommand
        uint8_t targetMods = 0;
        uint8_t sourceMods = 0;
        uint32_t vk = 0;
        std::wstring textW;
        ProgramLaunchSpec program;
        BuiltinCommandSpec builtinCommand;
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

    static bool isExtendedVirtualKey(uint32_t vk) noexcept;
    static INPUT makeKeyboardInput(uint32_t vk, bool isKeyUp) noexcept;
    static void sendSingleKeyImmediate(uint32_t vk, bool isKeyUp) noexcept;
    static void executeAsyncTask(const AsyncInjectionTask& task) noexcept;

    mutable std::mutex m_stateMutex;
    nlohmann::json m_settings = nlohmann::json::object();
    bool m_initialized = false;

    mutable std::mutex m_engineMutex;
    RemapperEngine* m_engine = nullptr;
    std::vector<ProgramLaunchSpec> m_programTable;
    std::vector<BuiltinCommandSpec> m_commandTable;

    mutable std::mutex m_fgMutex;
    std::string m_cachedFgExeLower;

    std::atomic<bool> m_enabled{false};
    std::atomic<bool> m_hasActiveState{false};
    std::atomic<bool> m_hasPlainEscWindowCmd{false};
    std::atomic<bool> m_excludesSelfProcess{false};
    std::array<std::atomic<uint64_t>, 4> m_triggerVkBitmap{0, 0, 0, 0};
    std::atomic<bool> m_circuitBreakerTripped{false};
    std::atomic<uint32_t> m_consecutiveHookErrors{0};

    std::mutex m_workerLifecycleMutex;
    std::thread m_injectorThread;
    std::mutex m_taskMutex;
    std::condition_variable m_taskCv;
    std::deque<AsyncInjectionTask> m_taskQueue;
    std::atomic<bool> m_workerRunning{false};
};

}  // namespace tools3000::keyboard_remapper

#endif  // TOOLS3000_KEYBOARD_REMAPPER_H

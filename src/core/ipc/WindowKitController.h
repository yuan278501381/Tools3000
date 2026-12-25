#pragma once
// ─────────────────────────────────────────────────────────────────────────────
// WindowKitController.h — 纯 Rust 独立窗口管理引擎 (Tools3000_WindowKit.exe) 宿主控制器
//
// 核心工程铁律:
//   1. 出厂默认全关零占用：enabled==false 或全部 8 个子开关为 false 时绝不启动子进程
//      (0 进程 / 0 MB / 0 线程 / 0 热键)。
//   2. 阻塞与崩溃零连坐：
//      - 宿主与 WindowKit 日常通信 100% 走异步 PostMessageW，严禁 SendMessageW 同步阻塞；
//      - 子进程纳入宿主 Job Object (JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE)，主进程退出毫秒回收；
//      - 崩溃退避自愈熔断器：30 秒内意外退出 > 2 次自动停止重启并降级，绝不死循环拖垮宿主；
//      - One-shot CLI 探测 (显示器/捕获工作区/导入 PowerToys) 严格带有限超时保护；
//      - 提权且已签名正式宿主下，强制校验 WindowKit 二进制 Authenticode 签名防篡改。
// ─────────────────────────────────────────────────────────────────────────────

#ifndef TOOLS3000_CORE_IPC_WINDOWKITCONTROLLER_H
#define TOOLS3000_CORE_IPC_WINDOWKITCONTROLLER_H

#include "core/utils/Export.h"
#include "core/utils/ReapableThreadSlot.h"

#include <windows.h>

#include <atomic>
#include <chrono>
#include <condition_variable>
#include <cstdint>
#include <deque>
#include <filesystem>
#include <map>
#include <mutex>
#include <string>
#include <thread>
#include <vector>

#include <nlohmann/json.hpp>

namespace tools3000::core {

/// 与 src/window_kit/src/core/constants.rs 1:1 精确对齐的控制窗口消息与动作码
inline constexpr wchar_t kWindowKitExeName[] = L"Tools3000_WindowKit.exe";
inline constexpr wchar_t kWindowKitControlClassName[] = L"Tools3000_WindowKit_Control";
inline constexpr wchar_t kWindowKitEditorResultMsgName[] = L"Tools3000_WindowKit_EditorResult";
inline constexpr wchar_t kWindowKitWorkspaceCaptureResultMsgName[] = L"Tools3000_WindowKit_WorkspaceCaptureResult";
inline constexpr wchar_t kWindowKitQuickSwitchBoundsMsgName[] = L"Tools3000_WindowKit_QuickSwitchBounds";
inline constexpr wchar_t kWindowKitWorkspaceDialogJumpMsgName[] = L"Tools3000_WindowKit_WorkspaceDialogJump";
inline constexpr wchar_t kWindowKitOpenWorkspaceManagerMsgName[] = L"Tools3000_WindowKit_OpenWorkspaceManager";
inline constexpr wchar_t kWindowKitAlwaysOnTopResultMsgName[] = L"Tools3000_WindowKit_AlwaysOnTopResult";
inline constexpr wchar_t kWindowKitHostMessageWindowClassName[] = L"Tools3000_MessageWindow";

/// AlwaysOnTop 切换结果回传状态码（与 Rust core/constants.rs AOT_RESULT_* 1:1 对齐）
inline constexpr int kWindowKitAlwaysOnTopResultPinned = 1;
inline constexpr int kWindowKitAlwaysOnTopResultUnpinned = 2;
inline constexpr int kWindowKitAlwaysOnTopResultFailedPermission = 3;

inline constexpr UINT kWindowKitMsgReloadConfig = WM_APP + 1;
inline constexpr UINT kWindowKitMsgExecAction = WM_APP + 2;
inline constexpr UINT kWindowKitMsgSetMutedFlags = WM_APP + 3;
inline constexpr UINT kWindowKitMsgGracefulShutdown = WM_APP + 4;

inline constexpr WPARAM kWindowKitActionToggleAlwaysOnTop = 1;
inline constexpr WPARAM kWindowKitActionOpacityUp = 2;
inline constexpr WPARAM kWindowKitActionOpacityDown = 3;
inline constexpr WPARAM kWindowKitActionOpacityReset = 4;
inline constexpr WPARAM kWindowKitActionMoveNextZone = 5;
inline constexpr WPARAM kWindowKitActionMovePrevZone = 6;
inline constexpr WPARAM kWindowKitActionMoveZoneIndex = 7;
inline constexpr WPARAM kWindowKitActionRestoreFromZone = 8;
inline constexpr WPARAM kWindowKitActionRescueOffscreen = 9;
inline constexpr WPARAM kWindowKitActionMoveNextMonitor = 10;
inline constexpr WPARAM kWindowKitActionMinimizeToTray = 11;
inline constexpr WPARAM kWindowKitActionRestoreAllTray = 12;
inline constexpr WPARAM kWindowKitActionOpenQuickSwitch = 13;
inline constexpr WPARAM kWindowKitActionCaptureWorkspace = 14;
inline constexpr WPARAM kWindowKitActionLaunchWorkspace = 15;
inline constexpr WPARAM kWindowKitActionImportPowerToysZones = 16;
inline constexpr WPARAM kWindowKitActionQueryMonitors = 17;
inline constexpr WPARAM kWindowKitActionQueryRuntimeStats = 18;
inline constexpr WPARAM kWindowKitActionShowZonesPreview = 19;
inline constexpr WPARAM kWindowKitActionOpenLayoutEditor = 20;
inline constexpr WPARAM kWindowKitActionApplyLayoutHotkeyDigit = 21;
inline constexpr WPARAM kWindowKitActionStartWorkspaceCapture = 22;
inline constexpr WPARAM kWindowKitActionPreviewBorderStyle = 23;
inline constexpr WPARAM kWindowKitActionOpenLayoutEditorDirect = 24;
inline constexpr WPARAM kWindowKitActionApplyLayoutById = 25;
inline constexpr WPARAM kWindowKitActionOpenWorkspaceHub = 26;
inline constexpr WPARAM kWindowKitActionLaunchWorkspaceItem = 27;

class TOOLS3000CORE_API WindowKitController {
public:
    static WindowKitController& instance();

    /// 初始化：读取 /windowManager 配置；默认全关时不拉起任何进程或线程
    void initialize();

    /// 安全停机：发送 WM_APP_GRACEFUL_SHUTDOWN 还原全部托盘/置顶/透明窗口并回收子进程
    void shutdown();

    /// 是否已启用且至少开启 1 个子功能
    bool isRunningDesired() const noexcept;

    /// 检查二进制文件是否存在、无重解析点劫持、且在提权签名宿主下具备有效数字签名
    bool isBinaryInstalled() const;

    /// 获取前端标准 WindowManagerResponse JSON（供 IPC windowManager.getSettings）
    nlohmann::json getSettingsJson() const;

    /// 更新配置并按需启动/热重载/优雅停止子进程（供 IPC windowManager.updateSettings）
    nlohmann::json updateSettings(const nlohmann::json& params);

    /// 总开关快捷设置（供 plugins.setEnabled("window_manager") 调用）
    bool setMasterEnabled(bool enabled, std::string& error);

    /// 异步派发控制动作（PostMessageW 零阻塞；供 IPC windowManager.execAction 及全局热键复用）
    nlohmann::json execAction(const std::string& actionName, const nlohmann::json& arg = nullptr);

    /// 同步全屏游戏免打扰 / 远程桌面沉浸直通状态位（仅更新 bit 0/1，保留 bit 2 录制静音位）
    void syncMutedFlags(bool fullscreenMuted, bool remoteMuted);

    /// 独立原子更新远程桌面沉浸直通静音位（仅修改 bit 1，保留 bit 0 全屏位与 bit 2 录制静音位）
    void setRemoteMuted(bool remoteMuted);

    /// 独立原子更新快捷键/拖框静默录制静音位（仅修改 bit 2，防止录制 Alt+左键/右键时被 Alt-Drag 拖走窗口）
    void setRecordingMuted(bool recordingMuted);

    /// 读取当前有效静音标志位掩码（bit 0=全屏静音, bit 1=远控静音, bit 2=录制静音；供诊断观测与单元测试核验）
    uint32_t getMutedFlags() const noexcept;

    /// 同步宿主外观主题、语言或日志级别变更
    void notifyHostEnvironmentChanged();

    /// 查询多显示器拓扑信息（有限超时 one-shot CLI，附带当前 Windows 虚拟桌面列表）
    nlohmann::json getMonitorsJson();

    /// 读取 Windows 注册表枚举全部虚拟桌面 GUID、用户自定义名称与当前活跃桌面
    nlohmann::json getVirtualDesktopsJson() const;

    /// 消费全屏布局编辑器 / 双层布局管理器保存回写文件并持久化到 ConfigManager、热重载 Rust 与推送前端刷新
    bool handleLayoutEditorResult(bool saved);

    /// 消费工作区正红细边摆拍捕获结果并推送给 React 工作台
    bool handleWorkspaceCaptureResult(bool captured);

    /// 消费 Quick Switch v2 自由拖缩位置记忆回写（静默落盘）
    bool handleQuickSwitchBoundsResult();

    /// 消费原生工作区快捷面板发回的文件对话框原地目录跳转请求
    bool handleWorkspaceDialogJumpResult();

    /// 检查 WindowKit 及其「窗口置顶 (AlwaysOnTop)」能力是否已启用
    bool isAlwaysOnTopActive() const noexcept;

    /// 当 WindowKit 及其置顶能力启用时，定向透传目标 HWND 交由 WindowKit 执行置顶切换（原生圆角微光边框 + 状态 Toast）。
    /// 返回 true 表示已成功路由给 WindowKit；返回 false 表示未启用或不可用，由调用方平滑回退本地置顶。
    bool tryToggleAlwaysOnTop(HWND targetHwnd);

    /// 消费 WindowKit 异步回告的置顶切换结果，发布 ShowToastEvent 弹出轻量不抢焦状态反馈
    bool handleAlwaysOnTopResult(int resultCode, HWND targetHwnd) const;

    /// 与「快捷键总览」双向镜像同步 WindowKit 全局快捷键（单一事实源）
    bool syncHotkeyFromOverview(const std::string& registeredName, const std::string& shortcutStr);

    /// 短命隔离进程选择文件夹，返回规范化工作区文件夹条目（0 CLR/壳扩展污染）
    nlohmann::json browseWorkspaceFolderJson() const;

    /// 短命隔离进程选择可执行程序 (.exe/.lnk)，返回规范化工作区应用条目
    nlohmann::json browseWorkspaceExecutableJson() const;

    /// 启动全多屏 4px 正红细边工作区摆拍捕获（可选传入 targetWorkspaceId / restoreSettingsHwnd）
    nlohmann::json startWorkspaceCapture(const nlohmann::json& params = nlohmann::json::object());

    /// 在当前用户桌面创建指向 Tools3000.exe --launch-workspace "<id>" 的原生 .lnk 快捷方式
    nlohmann::json createWorkspaceShortcutJson(const std::string& workspaceId, const std::string& name = "");

    /// 审计 SnapZones 绑定中的离线显示器与已删除虚拟桌面（只读报告，绝不自动破坏性删用户数据）
    nlohmann::json auditBindingsJson();

    /// 按用户显式确认清理离线显示器与/或已删除虚拟桌面绑定
    nlohmann::json cleanStaleBindingsJson(bool cleanOfflineMonitors, bool cleanRemovedDesktops);

    /// 在前台窗口外沿实时亮框预览边框样式（1.2s 自动收起，支持焦点边框与置顶边框）
    nlohmann::json previewBorderStyle(const nlohmann::json& params);

    /// 按工作区 ID 直接启动场景工作区（供 CLI --launch-workspace 桌面快捷方式与 IPC 复用）
    nlohmann::json launchWorkspaceById(const std::string& workspaceId);

    /// 捕获当前桌面所有应用窗口为工作区快照（有限超时 one-shot CLI）
    nlohmann::json captureWorkspaceJson(const std::string& name = "");

    /// 一键导入 PowerToys FancyZones 自定义布局（有限超时 one-shot CLI）
    nlohmann::json importPowerToysLayoutsJson(const std::string& sourcePath = "");

    /// 零阻塞查询运行期内存与句柄统计（直接通过进程句柄读取，绝不阻塞等待子进程响应）
    nlohmann::json getRuntimeStatsJson() const;

    /// 供 Alt+Space 搜索框枚举已启用的场景工作区
    nlohmann::json listSearchableWorkspacesJson() const;

    /// 构建出厂默认 WindowManagerSettings JSON（全开关默认 false + 6 大参数化模板）
    static nlohmann::json buildDefaultSettingsJson();

    /// 规范化加载/更新后的 snapZones 布局与绑定引用（供持久化加载、设置更新与单元测试复用）
    static void normalizeLoadedSnapZonesSettings(nlohmann::json& snapZones);

    /// 判断给定配置对象是否需要拉起子进程（enabled && 至少 1 个 features.* 为 true）
    static bool hasAnyActiveFeature(bool masterEnabled, const nlohmann::json& settings) noexcept;

    /// 将动作名（支持 snake_case 与 camelCase）映射为 WindowKit 1..24 控制消息码
    static WPARAM resolveActionCode(const std::string& actionName) noexcept;

private:
    WindowKitController() = default;
    ~WindowKitController();

    WindowKitController(const WindowKitController&) = delete;
    WindowKitController& operator=(const WindowKitController&) = delete;

    std::filesystem::path resolveBinaryPath() const;
    std::filesystem::path resolveRuntimeConfigPath() const;
    std::filesystem::path resolveActionPayloadPath() const;
    std::filesystem::path resolveEditorResultPath() const;
    std::filesystem::path resolveWorkspaceCaptureResultPath() const;
    std::filesystem::path resolveQuickSwitchBoundsPath() const;
    std::filesystem::path resolveWorkspaceDialogJumpPath() const;

    void loadFromConfigLocked();
    void saveToConfigLocked() const;
    nlohmann::json buildResponseJsonLocked() const;
    nlohmann::json buildRuntimeStatsLocked() const;
    nlohmann::json buildRustRuntimePayloadLocked(const std::string& traceId) const;
    bool writeRuntimeConfigAtomicLocked(const std::string& traceId) const;

    void reconcileProcessStateLocked(bool allowResetBreaker = false);
    bool launchManagedProcessLocked(const std::string& traceId);
    void stopManagedProcessLocked(DWORD gracefulTimeoutMs);
    bool isProcessAliveLocked() const noexcept;
    HWND findManagedControlWindowLocked() const noexcept;
    HWND waitForManagedControlWindowLocked(DWORD maxWaitMs) const noexcept;
    bool postControlMessageLocked(UINT msg, WPARAM wp, LPARAM lp, bool waitIfJustStarted = false) const noexcept;
    void updateMutedFlagBits(uint32_t clearMask, uint32_t setMask);

    void startWatchdogLocked();
    void stopWatchdog();
    void watchdogLoop();

    void syncHotkeysLocked();
    void unregisterAllHotkeys();
    void shutdownInternal(bool unregisterHotkeys);
    void pushStateChangedEvents() const;

    nlohmann::json runBoundedOneShotCli(
        const std::wstring& args,
        const std::filesystem::path& outputFile,
        DWORD timeoutMs = 4500) const;

    mutable std::mutex m_mutex;
    bool m_masterEnabled = false;
    nlohmann::json m_settings = nlohmann::json::object();
    bool m_initialized = false;

    HANDLE m_processHandle = nullptr;
    DWORD m_processId = 0;

    std::deque<std::chrono::steady_clock::time_point> m_recentCrashTimes;
    bool m_circuitBreakerTripped = false;
    uint32_t m_restartCount = 0;

    std::atomic<bool> m_shouldRun{false};
    std::atomic<uint32_t> m_mutedFlags{0};
    std::atomic<bool> m_shuttingDown{false};
    /// 记录是否已为当前工作区捕获/布局编辑会话隐藏宿主设置窗，子进程异常退出时由看门狗自动恢复设置窗并清理前端忙碌态
    std::atomic<bool> m_pendingCaptureRestoreSettings{false};
    std::atomic<bool> m_pendingEditorRestoreSettings{false};

    std::mutex m_watchdogLifecycleMutex;
    ReapableThreadSlot m_watchdogThread;
    std::mutex m_watchdogCvMutex;
    std::condition_variable m_watchdogCv;
    HANDLE m_watchdogWakeEvent = nullptr;
    std::atomic<bool> m_watchdogRunning{false};
    /// 上一次实际注册到 HotkeyManager 的热键快照，避免滑块/参数微调触发冗余注销重注册刷屏
    std::map<std::string, std::string> m_registeredHotkeys;

    struct BinaryVerifyCache {
        std::wstring path;
        uint64_t fileSize = 0;
        int64_t lastWriteTicks = 0;
        bool elevatedSignedGate = false;
        bool valid = false;
    };
    mutable std::mutex m_binaryVerifyCacheMutex;
    mutable BinaryVerifyCache m_binaryVerifyCache;
};

}  // namespace tools3000::core

#endif  // TOOLS3000_CORE_IPC_WINDOWKITCONTROLLER_H

#pragma once
// ─────────────────────────────────────────────────────────────────────────────
// HotkeyManager — 全局快捷键管理器
//
// 特性:
//   1. 统一注册/注销全局快捷键（RegisterHotKey）
//   2. 快捷键冲突检测（深度辨别内部插件冲突与外部系统/第三方应用冲突）
//   3. 快捷键 → 回调映射（支持 lambda / std::function）
//   4. 支持运行时动态修改快捷键绑定
//   5. 自动处理 WM_HOTKEY 消息分发
// ─────────────────────────────────────────────────────────────────────────────

#ifndef TOOLS3000_CORE_HOTKEY_HOTKEYMANAGER_H
#define TOOLS3000_CORE_HOTKEY_HOTKEYMANAGER_H

#include "core/utils/Export.h"
#include "core/hotkey/HotkeyPolicy.h"

#include <windows.h>
#include <string>
#include <string_view>
#include <unordered_map>
#include <unordered_set>
#include <functional>
#include <mutex>
#include <atomic>
#include <optional>
#include <vector>

namespace tools3000::core {

/// 修饰键枚举（可组合使用）
enum class ModKey : UINT {
    None  = 0,
    Alt   = MOD_ALT,
    Ctrl  = MOD_CONTROL,
    Shift = MOD_SHIFT,
    Win   = MOD_WIN
};

inline ModKey operator|(ModKey a, ModKey b) {
    return static_cast<ModKey>(static_cast<UINT>(a) | static_cast<UINT>(b));
}

/// 全屏/游戏场景下的全局热键挂起粒度（分级放行，对标 Snipaste / ShareX / Discord）
enum class FullscreenSuspendScope : int {
    None = 0,               ///< 未挂起，全部全局热键正常激活
    BareSingleKeysOnly = 1, ///< 带边框窗口化游戏 (Smart 模式)：仅挂起非豁免裸单键 (如 F1/F3) 与双击修饰键，保留全部带修饰键组合键
    SmartFullscreen = 2,    ///< 真全屏/无边框全屏游戏 (Smart 模式)：保留带修饰键的截图/录屏/贴图族热键与全部豁免热键；挂起裸单键与非截图类普通全局热键
    StrictAll = 3,          ///< 严格全屏挂起 (StrictAll 模式)：挂起全部非豁免全局热键（用户显式豁免热键仍放行）
};

/// 快捷键定义
struct TOOLS3000CORE_API HotkeyDef {
    ModKey modifiers    = ModKey::None;
    UINT virtualKey     = 0;            // VK_xxx 虚拟键码（双击修饰键时为 0）
    bool doubleTap      = false;        // true 表示双击单一修饰键 (Double+Ctrl / Double+Alt / Double+Shift)
    uint8_t modSideMask = 0;            // 可选左右修饰键侧别掩码（复用 kModSideBitLCtrl..kModSideBitRWin；某组两位全 0 表示任意侧）

    /// 是否为合法的修饰键双击热键
    bool isDoubleTap() const noexcept;

    /// 是否为空（未绑定）
    bool isEmpty() const noexcept;

    /// 返回归一化后的左右修饰键侧别掩码（未启用组清零、双位全 1 归一为 0=Any）
    uint8_t normalizedModSideMask() const noexcept;

    /// 是否携带有效的单侧修饰键约束（true 时必须走 WH_KEYBOARD_LL 钩子）
    bool hasSideConstraint() const noexcept;

    /// 校验 8 位有效物理修饰键位图是否精确匹配本热键的修饰组及左右侧别约束
    bool matchesPhysicalModBits(uint8_t effectivePhysBits) const noexcept;

    /// 人类可读的字符串表示 (如 "Ctrl+Shift+A"、"LAlt+Space" 或 "Double+Ctrl")
    std::string toString() const;

    /// 从字符串解析 (支持 "Ctrl+Shift+A" / "LAlt+Space" / "RCtrl+Shift+A" / "Double+LAlt" / "Ctrl+Ctrl")
    static std::optional<HotkeyDef> fromString(const std::string& str);

    /// 检查快捷键是否符合安全矩阵基线（allowDangerousCommon=true 时放行纯 Shift+单键，仍严拒裸单字母/数字/空格/标点）
    bool isSafe(bool allowDangerousCommon = false) const noexcept;

    /// 完整策略准入判定：同时校核基础安全性、非 HardBlocked 以及高危键二次确认授权
    bool isPermittedByPolicy(bool allowDangerousCommon = false) const noexcept;

    /// 评估快捷键安全分级（Safe / DangerousCommon / HardBlocked）
    HotkeySafetyLevel safetyLevel() const noexcept;

    bool operator==(const HotkeyDef& other) const noexcept;
};

using HotkeyCallback = std::function<void()>;

/// 快捷键冲突详情
struct HotkeyConflictInfo {
    bool hasConflict = false;
    std::string conflictType = "none";  // "none", "internal", "external", "unsafe"
    std::string conflictWith;           // 冲突的插件或提示说明
};

/// 期望状态对账（Reconciliation）执行摘要
struct HotkeyReconcileSummary {
    size_t attempted = 0;        // 本轮尝试向 OS 补绑的条目数
    size_t recovered = 0;        // 成功补绑恢复的条目数
    size_t failed = 0;           // 本轮绑定失败（仍被外部占用或系统错误）的条目数
    bool retryScheduled = false; // 是否已排程下一轮有界退避定时器
};

/// 已注册的快捷键信息
struct HotkeyEntry {
    int id = 0;                 // RegisterHotKey 的 ID
    HotkeyDef def;              // 快捷键定义
    std::string name;           // 人类可读名称 (如 "截图", "暂停手势")
    HotkeyCallback callback;    // 触发回调
    bool registered = false;    // false = 已禁用、会话外卸下，或当前组合键被占用
    bool armed = true;          // false = 会话外主动不占用系统热键
    bool featureEnabled = true; // false = 所属主功能/子功能已关闭：物理卸键、释放冲突并从快捷键一览表隐藏（保留自定义键位无损恢复）
    bool conflict = false;      // 是否存在冲突
    std::string conflictType = "none"; // "none" | "internal" | "external" | "unsafe"
    std::string conflictWith;   // 冲突关联说明
    bool useHook = false;       // 是否由底层键盘钩子接管
    bool preferHook = false;    // 是否强制优先走底层键盘钩子（用于支持物理修饰键连射，如粘贴队列 Alt+Q）
    bool forceHook = false;     // 是否由用户显式开启底层键盘钩子强制接管（持久化于 /hotkeys/forceHookHotkeys）
    bool suspendedByFullscreen = false; // 是否因全屏游戏防打扰临时挂起卸下
    bool suspendedByRemote = false;     // 是否因远控窗口前台激活临时挂起让位
    bool suspendedByPause = false;      // 是否因快捷键静默录制模式临时卸下
    bool suspendedByApp = false;        // 是否因当前前台应用命中避让规则临时卸下让位
    bool suspendedByCaptureModal = false; // 是否因截图模态遮罩激活临时挂起让位（保障截图内任意自定义键零劫持）
    bool pendingAutoRebind = false;     // 挂起恢复期遭遇瞬时 OS 占用，正处于有界退避自动重试窗口
    bool fullscreenExempt = false;      // 实时有效全屏豁免态（含插件/capture/autoBypassFullscreen 与用户单条豁免）
    bool userFullscreenExempt = false;  // 用户显式单条全屏豁免态（持久化于 /hotkeys/fullscreenExempt）
    std::string scope = "global";       // 作用域语义: "global" | "recording" | "dialog"
    std::vector<std::string> excludedApps; // 该热键专属避让进程名单（小写进程名，如 ssms.exe）
};

class TOOLS3000CORE_API HotkeyManager {
public:
    /// 复用主消息窗口的瞬时恢复冲突有界退避定时器 ID（零新增后台线程，稳态 0 定时唤醒）
    static constexpr UINT_PTR TIMER_ID_RECONCILE_RETRY = 0x455C;

    static HotkeyManager& instance();

    /// 判断快捷键是否可由底层键盘钩子接管
    static bool canFallbackToHook(const HotkeyDef& def, bool allowDangerousCommon = false);

    /// 判断是否为单功能键（F1~F24, PrintScreen, Pause, ScrollLock, Insert, NumLock 等）
    static bool isSingleFunctionKey(const HotkeyDef& def);

    /// 评估快捷键安全分级（Safe / DangerousCommon / HardBlocked）
    static HotkeySafetyLevel classifySafety(const HotkeyDef& def) noexcept;

    /// 同步持久化用户已二次确认的高危热键白名单 (/hotkeys/confirmedDangerousCommon)，
    /// 确保重启从配置重新加载 Shift+单键 等已确认高危热键时绝不被静默丢弃。
    static void syncConfirmedDangerousHotkeyConfig(const std::string& name, const HotkeyDef& def, bool confirmed);

    /// 初始化（需要传入消息窗口的 HWND）
    void initialize(HWND messageWindow);

    /// 关闭（注销所有快捷键）
    void shutdown();

    /// 注册快捷键
    /// @param preferHook 为 true 时优先由底层键盘钩子接管（支持按住修饰键连射且不受 SendInput 软弹起干扰）
    /// @param allowDangerousCommon 为 true 时允许已二次确认的纯 Shift+单键 高危热键注册生效
    /// @return true=注册成功, false=快捷键冲突或注册失败
    bool registerHotkey(const std::string& name, const HotkeyDef& def, HotkeyCallback callback,
                        bool preferHook = false, bool allowDangerousCommon = false);

    /// 注销快捷键
    void unregisterHotkey(const std::string& name);

    /// 修改已注册快捷键的绑定
    bool rebindHotkey(const std::string& name, const HotkeyDef& newDef, bool allowDangerousCommon = false);

    /// Disable a binding while retaining its name and callback so it can be
    /// re-enabled from settings without restarting the plugin.
    bool clearHotkey(const std::string& name);

    /// 会话外卸下/重新占用系统热键。卸下后设置页仍显示绑定，前台应用能收到该组合键。
    bool setHotkeyArmed(const std::string& name, bool armed);

    /// 主功能/子功能启停同步（SSOT）：
    /// - enabled == false：立即物理卸下 OS 热键/钩子、释放内部冲突并从 getAllHotkeys() 一览表隐藏，同时完整保留用户自定义键位；
    /// - enabled == true：无损恢复原键位与 OS 热键挂载，并立即重新呈现在快捷键一览表中。
    /// 支持先声明后注册（消除插件初始化时序竞态）。
    bool setHotkeyFeatureEnabled(const std::string& name, bool enabled);
    void setHotkeysFeatureEnabled(const std::vector<std::string>& names, bool enabled);
    bool isHotkeyFeatureEnabled(const std::string& name) const;

    /// 设置快捷键的作用域标签（"global" | "recording" | "dialog"），供总览页与单页徽章单一事实源展示
    bool setHotkeyScope(const std::string& name, const std::string& scope);

    /// 检查快捷键是否已被占用
    bool isConflict(const HotkeyDef& def) const;

    /// 探测快捷键是否与内部插件或外部系统/第三方软件冲突
    HotkeyConflictInfo checkConflict(const HotkeyDef& def, const std::string& currentName = "",
                                     bool allowDangerousCommon = false) const;

    /// 实机探测指定组合键当前是否被外部程序或系统通过 RegisterHotKey 占用（纯探测不修改已注册热键）
    bool probeExternalHotkeyOccupied(const HotkeyDef& def) const;

    /// 处理 WM_HOTKEY 消息（在消息循环中调用）
    void handleHotkeyMessage(WPARAM wParam);

    /// 处理 WM_TIMER (TIMER_ID_RECONCILE_RETRY) 有界退避自愈定时器回调（在消息循环中调用）
    HotkeyReconcileSummary handleReconcileTimer();

    /// 显式执行期望状态对账：对所有“理应绑定但尚未持有 OS 绑定”的热键重新尝试注册。
    /// 典型场景：用户点击设置页「重新检测冲突」，或在关闭冲突软件后主动夺回已释放的全局热键。
    HotkeyReconcileSummary reconcileHotkeys(const char* reason = "manual", bool scheduleRetryOnFailure = false);

    /// 获取所有已注册快捷键（用于 UI 显示，附带冲突分析）
    std::vector<HotkeyEntry> getAllHotkeys() const;

    /// 查询单条已注册快捷键的当前绑定定义（未注册返回 std::nullopt；已清空返回空 HotkeyDef）
    std::optional<HotkeyDef> getHotkeyDef(const std::string& name) const;

    /// 查询快捷键当前展示字符串（优先读取已注册状态，未注册时回退配置值，已清空则返回空字符串）
    std::string resolveHotkeyDisplayString(const std::string& name, const std::string& defaultFallback) const;

    /// 设置快捷键分发暂停状态（例如用户在 UI 中录制按键时临时物理卸载系统热键避免拦截）
    void setPaused(bool paused);
    bool isPaused() const;

    /// 全屏游戏智能静默：按粒度物理卸下需挂起的 RegisterHotKey 与钩子热键（如将 F1 归还给 Dota 2），保留分级放行与显式豁免热键
    void setFullscreenSuspended(bool suspended);
    bool isFullscreenSuspended() const;
    void setFullscreenSuspendScope(FullscreenSuspendScope scope);
    FullscreenSuspendScope fullscreenSuspendScope() const noexcept;
    static const char* fullscreenSuspendScopeToString(FullscreenSuspendScope scope) noexcept;

    /// 全屏免打扰豁免热键表管理（例如关闭 /capture/autoBypassFullscreen 时实时豁免全部截图/录屏/贴图热键）
    void setFullscreenExemptHotkeys(std::unordered_set<std::string> names);
    void setHotkeyFullscreenExempt(const std::string& name, bool exempt);
    bool isHotkeyFullscreenExempt(const std::string& name) const;
    std::unordered_set<std::string> getFullscreenExemptHotkeys() const;

    /// 用户显式单条全屏豁免表（持久化于 /hotkeys/fullscreenExempt，与插件级 autoBypassFullscreen 解耦互不覆盖）
    void setUserFullscreenExemptHotkeys(std::unordered_set<std::string> names);
    void setHotkeyUserFullscreenExempt(const std::string& name, bool exempt);
    bool isHotkeyUserFullscreenExempt(const std::string& name) const;
    std::unordered_set<std::string> getUserFullscreenExemptHotkeys() const;
    /// 从 ConfigManager 读取并同步 /hotkeys/fullscreenExempt
    void syncUserFullscreenExemptFromConfig();

    /// 用户显式单条「强制钩子接管」集合（持久化于 /hotkeys/forceHookHotkeys）：
    /// 开启后符合安全基线与非挂起条件的热键优先走底层 KeyboardHook(highPriority=true) 抢占，
    /// 绕过外部三方软件 RegisterHotKey 1409 冲突；仍 100% 遵守全屏避让、远控/录制暂停与应用黑名单。
    void setForceHookHotkeys(std::unordered_set<std::string> names);
    bool setForceHookHotkey(const std::string& name, bool enabled);
    bool isForceHookHotkey(const std::string& name) const;
    std::unordered_set<std::string> getForceHookHotkeys() const;
    /// 从 ConfigManager 读取并同步 /hotkeys/forceHookHotkeys
    void syncForceHookHotkeysFromConfig();

    /// 截图/录屏/贴图族热键名单单一事实源
    static const std::vector<std::string>& captureFamilyHotkeyNames();
    static bool isCaptureFamilyHotkeyName(std::string_view name) noexcept;

    /// 纯策略判定：指定热键在当前全屏挂起粒度与豁免标记下是否应当物理挂起（支持离线单测）
    static bool shouldSuspendEntryForFullscreen(
        std::string_view name,
        const HotkeyDef& def,
        FullscreenSuspendScope scope,
        bool isExempt) noexcept;

    /// 远控桌面智能让位：远控客户端获焦时物理卸下本地全局热键（如将 F1/Alt+Space 归还给远端主机），失焦后自动恢复
    void setRemoteSuspended(bool suspended);
    bool isRemoteSuspended() const;

    /// 截图模态遮罩上下文让位：截图选区/标注/精修界面激活时临时物理卸下非录屏全局热键，
    /// 确保用户在截图内自定义为 F3 / Ctrl+Shift+O / Alt+X / Alt+Space 等任意键均 100% 直达截图界面而不被 RegisterHotKey 截胡
    void setCaptureModalSuspended(bool suspended);
    bool isCaptureModalSuspended() const;

    /// 贴图/截图文字标注输入子模态：文字框处于编辑态时精细放行剪贴板历史快捷键，其余无关热键继续挂起
    void setCaptureTextEditingActive(bool active);
    bool isCaptureTextEditingActive() const;

    /// 依赖倒置跨模块契约：活跃截图/贴图标注文字框原地插入与归焦目标（由 CaptureOverlay 注册，SlintClipboardWindow 消费）
    struct CaptureTextInsertTarget {
        HWND overlayHwnd = nullptr;
        std::function<bool(const std::wstring&)> insertText;
        std::function<void()> restoreFocus;
    };
    void setActiveCaptureTextTarget(CaptureTextInsertTarget target);
    void clearActiveCaptureTextTarget(HWND overlayHwnd = nullptr);
    bool hasActiveCaptureTextTarget() const;
    HWND activeCaptureTextOverlayHwnd() const;
    bool tryInsertIntoActiveCaptureTextTarget(const std::wstring& text) const;
    void restoreActiveCaptureTextTargetFocus() const;

    /// 进程名规范化与热键按前台应用避让判定（纯静态逻辑，支持离线单测）
    static std::string normalizeProcessName(std::string_view raw);
    static bool isProcessExcluded(
        std::string_view activeProcessLower,
        const std::vector<std::string>& globalExclusions,
        const std::vector<std::string>& perHotkeyExclusions);

    /// 全局热键免打扰进程名单（命中时临时卸下所有全局热键并交还前台应用）
    void setGlobalExcludedApps(const std::vector<std::string>& apps);
    std::vector<std::string> getGlobalExcludedApps() const;
    /// 从 ConfigManager 读取并同步 /hotkeys/globalExcludedApps
    void syncGlobalExcludedAppsFromConfig();

    /// 单条热键专属避让进程名单（如 Translate Selection 避让 ssms.exe / emacs.exe）
    void setHotkeyExcludedApps(const std::string& name, const std::vector<std::string>& apps);
    std::vector<std::string> getHotkeyExcludedApps(const std::string& name) const;
    std::unordered_map<std::string, std::vector<std::string>> getAllPerHotkeyExcludedApps() const;
    /// 从 ConfigManager 读取并同步 /hotkeys/perHotkeyExcludedApps
    void syncPerHotkeyExcludedAppsFromConfig();

    /// 前台窗口切换通知（事件驱动，精准按单条热键增量卸下/重挂，不干扰无关热键）
    void updateForegroundProcess(const std::string& processName);

    /// 依赖倒置扩展点：由宿主注册外部模块（如鼠标聚光灯双击 Ctrl）的双击冲突探测与自动让位回调
    void setExternalDoubleTapConflictChecker(std::function<std::string(ModKey)> checker);
    void setExternalDoubleTapYieldHandler(std::function<bool(ModKey)> handler);
    bool yieldExternalDoubleTapIfNeeded(ModKey mod);

    /// 依赖倒置扩展点：宿主上下文贴图拦截（例如剪贴板悬浮窗可见且高亮选中历史图片时，
    /// 按下 Pin Paste 热键直接贴图所选历史图片，返回 true 表示已消费；否则回退常规贴图流程）
    void setContextualPinPasteHandler(std::function<bool()> handler);
    bool tryInvokeContextualPinPaste() const;

private:
    HotkeyManager() = default;
    HotkeyManager(const HotkeyManager&) = delete;
    HotkeyManager& operator=(const HotkeyManager&) = delete;

    int generateId();
    bool bindEntryOsHotkeyLocked(
        int id,
        const HotkeyDef& def,
        const std::string& name,
        const HotkeyCallback& callback,
        bool preferHook,
        bool forceHook,
        bool& outUseHook);
    bool shouldSuspendForAppLocked(const std::string& name) const;
    bool shouldSuspendForFullscreenLocked(const std::string& name, const HotkeyDef& def) const noexcept;
    bool shouldSuspendForCaptureModalLocked(const HotkeyEntry& entry) const noexcept;
    void syncFullscreenSuspensionLocked();
    void syncAppExclusionsLocked();
    void syncCaptureModalSuspensionLocked();
    void unbindEntryOsHotkeyLocked(HotkeyEntry& entry);
    void cancelReconcileTimerLocked();
    bool scheduleNextReconcileTimerLocked();
    HotkeyReconcileSummary reconcileAllEntriesLocked(
        const char* reason,
        bool scheduleRetryOnFailure,
        bool resetBackoff,
        bool logAllFailures);
    bool applyHotkeyFeatureEnabledLocked(const std::string& name, bool enabled);
    std::string checkExternalDoubleTapConflictLocked(const HotkeyDef& def) const;
    HotkeyConflictInfo checkInternalConflictLocked(const HotkeyDef& def, const std::string& currentName) const;
    bool isConfirmedDangerousHotkeyLocked(const std::string& name, const HotkeyDef& def) const;

    HWND m_hwnd = nullptr;
    std::atomic<DWORD> m_ownerThreadId{0};
    std::unordered_map<std::string, HotkeyEntry> m_hotkeys;  // name → entry
    std::unordered_map<int, std::string> m_idToName;         // id → name (反向查找)
    std::unordered_map<std::string, HotkeyDef> m_confirmedDangerousHotkeys; // 运行期已显式确认的纯 Shift+单键高危热键
    std::unordered_set<std::string> m_disabledFeatureHotkeys; // 主功能关闭态热键集合（先声明后注册亦生效）
    std::unordered_set<std::string> m_fullscreenExemptHotkeys; // 插件/策略级全屏免打扰豁免集合（如关闭 autoBypassFullscreen）
    std::unordered_set<std::string> m_userFullscreenExemptHotkeys; // 用户显式单条全屏豁免集合（/hotkeys/fullscreenExempt）
    std::unordered_set<std::string> m_forceHookHotkeys; // 用户显式单条强制钩子接管集合（/hotkeys/forceHookHotkeys）
    std::vector<std::string> m_globalExcludedApps;
    std::unordered_map<std::string, std::vector<std::string>> m_perHotkeyExcludedApps;
    std::string m_activeForegroundProcessLower;
    std::function<std::string(ModKey)> m_externalDoubleTapConflictChecker;
    std::function<bool(ModKey)> m_externalDoubleTapYieldHandler;
    std::function<bool()> m_contextualPinPasteHandler;
    CaptureTextInsertTarget m_activeCaptureTextTarget;
    mutable std::mutex m_captureTextTargetMutex;
    mutable std::mutex m_mutex;
    std::atomic<int> m_nextId{1};
    std::atomic<bool> m_paused{false};
    std::atomic<bool> m_fullscreenSuspended{false};
    std::atomic<int> m_fullscreenSuspendScope{static_cast<int>(FullscreenSuspendScope::None)};
    std::atomic<bool> m_remoteSuspended{false};
    std::atomic<bool> m_captureModalSuspended{false};
    std::atomic<bool> m_captureTextEditingActive{false};
    uint32_t m_reconcileRetryAttempt = 0;
    bool m_reconcileTimerArmed = false;
};

}  // namespace tools3000::core

#endif  // TOOLS3000_CORE_HOTKEY_HOTKEYMANAGER_H

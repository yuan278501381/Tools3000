#ifndef TOOLS3000_CORE_HOTKEY_KEYBOARDHOOK_H
#define TOOLS3000_CORE_HOTKEY_KEYBOARDHOOK_H

#include "core/utils/Export.h"
#include "core/hotkey/KeyTranslator.h"
#include "core/hotkey/HotkeyManager.h"
#include "core/hotkey/ModifierDoubleTapDetector.h"
#include "core/stats/KeyPressRepeatFilter.h"

#include <windows.h>
#include <atomic>
#include <cstdint>
#include <functional>
#include <memory>
#include <mutex>
#include <string>
#include <thread>
#include <unordered_map>
#include <unordered_set>
#include <vector>

namespace tools3000::core {

class TOOLS3000CORE_API KeyboardHook {
public:
    static KeyboardHook& instance();

    bool install();
    void uninstall();
    /// OS 关机快车道专用：零锁、零 3000ms 线程 join 阻塞，原子脱钩并投递 WM_QUIT
    void fastDetachForOsShutdown() noexcept;
    bool isInstalled() const;

    /// WH_KEYBOARD_LL 自愈判定结果（强证据 vs 结构健康分治 SSOT）
    enum class HookHealthStatus : uint8_t {
        NotInstalled = 0,
        Healthy = 1,
        HandleMissing = 2,
        ThreadExited = 3,
        ThreadUnresponsive = 4,
        StaleOnExternalKeyTrigger = 5,
    };

    /// WH_KEYBOARD_LL 回调延迟归因等级（自身耗时 vs 下游 CallNextHookEx 耗时彻底隔离）
    enum class HookLatencySeverity : uint8_t {
        Normal = 0,
        SelfSlow = 1,
        DownstreamSlow = 2,
    };

    /// 钩子健康校验与延迟归因常量（单一事实源，零硬编码魔术字面量）
    static constexpr uint64_t kDefaultExternalStaleThresholdMs = 3000;
    static constexpr uint64_t kAutoReinstallCooldownMs = 5000;
    static constexpr DWORD kFocusRestoreHealthProbeTimeoutMs = 250;
    static constexpr uint64_t kHookSlowCallbackWarnMs = 50;
    static constexpr uint64_t kHookDownstreamSlowDebugMs = 200;
    static constexpr uint64_t kHookSlowCallbackLogThrottleMs = 2000;
    static constexpr uint64_t kHookDownstreamSlowLogThrottleMs = 10000;

    /// 安全重装 WH_KEYBOARD_LL：卸载可能已被内核静默摘除的旧句柄并重建独立输入线程，
    /// 100% 保留所有已注册回调与 m_hookHotkeys / m_registeredHookVks / m_doubleTapMask。
    bool reinstall();

    /// 在 OS WM_HOTKEY 等外部真实物理按键强证据触发时自检 WH_KEYBOARD_LL 健康状态：
    /// 仅当外部物理按键刚刚触发但钩子距上次回调及上次安装已超过 staleThresholdMs 时，
    /// 判定为高置信度内核静默摘钩，带 5 秒冷却自动重装自愈。
    bool ensureHealthyOnExternalTrigger(uint64_t staleThresholdMs = kDefaultExternalStaleThresholdMs);

    /// 在离开远控/焦点切回本地等「非键盘触发事件」时校验 WH_KEYBOARD_LL 结构健康状态：
    /// 绝不以 idleMs >= 3000 误判正常闲置为死钩；仅在钩子句柄丢失、输入线程已退出或
    /// 轻量消息泵活性探针确认线程无响应时才带 5 秒冷却重装自愈。
    bool ensureHealthyOnFocusRestore();

    /// 纯策略函数：基于外部物理键盘强证据评估 WH_KEYBOARD_LL 健康状态
    static HookHealthStatus evaluateExternalTriggerHealth(
        bool installed,
        uint64_t nowMs,
        uint64_t lastEventMs,
        uint64_t lastInstallMs,
        uint64_t staleThresholdMs = kDefaultExternalStaleThresholdMs) noexcept;

    /// 纯策略函数：基于焦点恢复结构健康证据评估 WH_KEYBOARD_LL 健康状态（签名级免疫闲置误报）
    static HookHealthStatus evaluateFocusRestoreHealth(
        bool desiredInstalled,
        bool hasHookHandle,
        bool hasThreadId,
        bool threadAlive,
        bool probeResponded,
        bool callbackActiveOrRecentEvent) noexcept;

    /// 纯策略函数：拆分归因 WH_KEYBOARD_LL 自身耗时与下游 CallNextHookEx 耗时
    static HookLatencySeverity classifyHookLatency(
        uint64_t selfElapsedMs,
        uint64_t downstreamElapsedMs,
        uint64_t selfWarnThresholdMs = kHookSlowCallbackWarnMs,
        uint64_t downstreamDebugThresholdMs = kHookDownstreamSlowDebugMs) noexcept;

    /// 返回最近一次收到 WH_KEYBOARD_LL 回调的系统 Tick（毫秒，0 表示尚未收到）
    uint64_t lastHookEventTickMs() const noexcept;

    /// 返回累计自身回调耗时 >= 50ms 的慢回调观测次数（不受下游钩子卡顿污染）
    uint64_t slowCallbackCount() const noexcept;

    /// 返回自身快但下游 CallNextHookEx 链耗时 >= 200ms 的观测次数
    uint64_t downstreamSlowCallbackCount() const noexcept;

    /// 返回累计成功重装 WH_KEYBOARD_LL 的次数（供诊断与防回退单元测试验证）
    uint64_t reinstallCount() const noexcept;

    /// 仅供单元测试：设置上次回调时间并重置健康检查冷却与延迟计数
    void setLastHookEventTickMsForTesting(uint64_t tickMs) noexcept;
    void resetHealthCheckStateForTesting() noexcept;
    HookLatencySeverity recordHookLatencySampleForTesting(
        uint64_t selfElapsedMs, uint64_t downstreamElapsedMs) noexcept;

    void setKeycastCallback(std::function<void(const std::string&)> cb);
    void setKeycastKeyInfoCallback(std::function<void(const KeycastKeyInfo&)> cb);
    void setKeyInterceptor(std::function<bool(DWORD vkCode, WPARAM wParam)> interceptor);
    /// 上下文优先快捷键拦截器（执行顺序严格早于 m_hookHotkeys 与 OS RegisterHotKey，用于搜索窗内/QuickLook 等功能内上下文快捷键）：
    /// 返回 true 时自动消费该键及配对 KeyUp、防长按连击重入，并自动对 Alt/Win 注入菜单抑制脉冲。
    void setContextPriorityInterceptor(std::function<bool(DWORD vkCode, WPARAM wParam, ModKey mods)> interceptor);
    void setLowLevelKeyInterceptor(std::function<bool(const KBDLLHOOKSTRUCT& data, WPARAM wParam)> interceptor);

    /// 搜索窗口内「快速预览选中结果」快捷键的无锁原子缓存（供 WH_KEYBOARD_LL ~1ns 零锁读取，与 /search/previewShortcut 实时同步）
    void setSearchPreviewShortcut(const HotkeyDef& def) noexcept;
    HotkeyDef getSearchPreviewShortcut() const noexcept;
    uint64_t packedSearchPreviewShortcut() const noexcept;
    void setKeyboardActivityCallback(std::function<void(DWORD vkCode, WPARAM wParam)> cb);
    /// 注册共享底层键盘观察者（供 TextExpander 复用全局唯一 WH_KEYBOARD_LL，杜绝双钩子串行延迟）：
    /// 返回 true 表示触发分隔键已被同步消费，钩子将直接吞掉该 KeyDown 并在 TTL 内连带吞掉配对 KeyUp
    void setTextExpanderObserver(std::function<bool(const KBDLLHOOKSTRUCT& data, WPARAM wParam)> observer);

    /// 原生钩子辅助录键通道（仅在前端 HotkeyRecorder 录制态开启，截获被系统抢占的 Win+V / Win+E 等组合并抑制开始菜单）
    void setNativeCaptureCallback(std::function<void(const std::string& hotkeyStr)> cb);
    void setNativeCaptureActive(bool active, bool allowSystemActionCombos = false);
    bool isNativeCaptureActive() const noexcept;
    bool isNativeCaptureSystemCombosActive() const noexcept;

    /// 无焦点悬浮面板键盘导航拦截器（仅在剪贴板等 WS_EX_NOACTIVATE 悬浮窗可见期间挂载，隐藏即解绑，平时 1ns 原子读跳过）
    void setOverlayNavInterceptor(std::function<bool(DWORD vkCode, WPARAM wParam, ModKey mods)> interceptor);

    /// 文件对话框 / 资源管理器直接打字唤起内嵌搜索拦截器（按需挂载，位于 QuickLook 空格预览之后，平时 1ns 原子读跳过）
    void setDirectTypeInterceptor(std::function<bool(const KBDLLHOOKSTRUCT& data, WPARAM wParam)> interceptor);

    /// 资源管理器直接打字直唤完整全局搜索拦截器（独立于对话框助手内嵌小条，位于其后且 1ns 原子读跳过）
    void setExplorerDirectTypeInterceptor(std::function<bool(const KBDLLHOOKSTRUCT& data, WPARAM wParam)> interceptor);

    /// 注入无害虚拟键码 (0xE8) 抑制松开 Win 键时误弹 Windows 开始菜单（PowerToys / AutoHotkey 行业标准）
    static void suppressWinStartMenu() noexcept;

    /// 注入无害未分配虚键 (VK_NONAME 0xFC) 脉冲中和 Alt 键菜单栏激活（彻底阻断 SC_KEYMENU 菜单模态循环）
    static void suppressAltMenuActivation() noexcept;

    /// 内部纯控制/回放合成键盘事件的统一魔术签名 SSOT ("T3KB")，用于防 WH_KEYBOARD_LL 自回环
    static constexpr ULONG_PTR kInternalKeyboardExtraInfoTag = 0x54334B42u; // "T3KB"

    /// 键鼠映射产出的逻辑按键统一魔术签名 SSOT ("T3RO" = Tools3000 Remapper Output)：
    /// 与纯内部控制/回放事件严格分层——不走入口硬短路，严禁重入 KeyboardRemapper 且跳过保守观察层，
    /// 完整参与修饰键状态跟踪与热键匹配层，使键鼠映射产物可无缝触发 Tools3000 自身快捷键。
    static constexpr ULONG_PTR kRemapperOutputExtraInfoTag = 0x5433524Fu; // "T3RO"

    /// 单一事实源：判断 dwExtraInfo 是否为 Tools3000 纯内部控制/回放合成键盘事件
    /// （涵盖 Remapper 内部维护/文本回放 "T3KR"、PasteQueue "T3PQ"、TextExpander "T3KT"、WindowKit "T3FG" 及通用内部签名 "T3KB"）。
    /// 不含键鼠映射逻辑按键输出 "T3RO"（由 isRemapperOutputExtraInfo 单独识别并走分层热键管线）。
    static bool isInternalSyntheticKeyboardExtraInfo(ULONG_PTR extraInfo) noexcept;

    /// 单一事实源：判断 dwExtraInfo 是否为 Tools3000 键鼠映射产出的逻辑按键输出 ("T3RO")
    static bool isRemapperOutputExtraInfo(ULONG_PTR extraInfo) noexcept;

    /// 修饰键位掩码常量（用于物理按住态与软件临时软释放修饰键的精准协同，杜绝宏命名冲突）
    static constexpr uint8_t kModMaskCtrl  = 0x01;
    static constexpr uint8_t kModMaskAlt   = 0x02;
    static constexpr uint8_t kModMaskShift = 0x04;
    static constexpr uint8_t kModMaskWin   = 0x08;

    /// 物理修饰键 8 位位图常量（复用 HotkeyPolicy.h 单一事实源，与 HotkeyDef::modSideMask 及 m_physicalModBits 对齐）
    static constexpr uint8_t kPhysBitLCtrl  = kModSideBitLCtrl;
    static constexpr uint8_t kPhysBitRCtrl  = kModSideBitRCtrl;
    static constexpr uint8_t kPhysBitLAlt   = kModSideBitLAlt;
    static constexpr uint8_t kPhysBitRAlt   = kModSideBitRAlt;
    static constexpr uint8_t kPhysBitLShift = kModSideBitLShift;
    static constexpr uint8_t kPhysBitRShift = kModSideBitRShift;
    static constexpr uint8_t kPhysBitLWin   = kModSideBitLWin;
    static constexpr uint8_t kPhysBitRWin   = kModSideBitRWin;

    /// 安全自愈时间窗常量（单一事实源）
    static constexpr uint64_t kSoftReleaseWindowMs = 1500;
    static constexpr uint64_t kPhysicalModStaleHealMs = 150;
    static constexpr uint64_t kConsumedContextVkTtlMs = 1500;
    static constexpr uint64_t kConsumedTextExpanderVkTtlMs = 1500;

    /// 纯算法：判定进程可执行路径/文件名是否属于 Tools3000 自身录键宿主（Tools3000.exe / Tools3000_GpuiHost.exe）
    static bool isTools3000CaptureProcessName(std::wstring_view imagePathOrName) noexcept;

    /// 纯算法：判定上下文快捷键已消费键码记录是否仍在 TTL 有效期内（超时自动自愈防吞后续打字）
    static bool isConsumedContextVkAlive(uint64_t consumedTickMs, uint64_t nowTickMs) noexcept;

    /// 纯算法：判定 TextExpander 已同步消费的触发分隔键记录是否仍在 TTL 有效期内（超时自动自愈防卡滞）
    static bool isConsumedTextExpanderVkAlive(uint64_t consumedTickMs, uint64_t nowTickMs) noexcept;

    /// 纯算法：计算需无条件自愈清零的陈旧物理修饰键位图（逻辑松开超过 150ms 即自愈，绝不被软释放掩码抑制 30 秒）
    static uint8_t computeStalePhysicalModBitsToHeal(
        uint8_t curPhysBits,
        uint8_t liveLogicalMask,
        uint8_t softReleasedMask,
        uint64_t nowTickMs,
        uint64_t softReleasedTickMs,
        uint64_t lastPhysicalModDownTickMs) noexcept;

    /// 通知钩子引擎：以下修饰键因我方 SendInput 合成（如粘贴队列或键盘映射）被临时软弹起，
    /// 在用户物理松开前保持其物理真态参与钩子热键与改键连射判定（绝不漏出裸字母、绝不激活菜单栏）。
    void notifyModifiersSoftReleased(uint8_t modMask) noexcept;

    /// 返回底层 WH_KEYBOARD_LL 实时追踪的 8 位物理修饰键位图（不含我方软释放注入污染）
    uint8_t physicalModifierBits() const noexcept;

    /// 返回 4 位有效修饰键掩码（结合实时 GetAsyncKeyState 逻辑修饰键、物理修饰键位图与软释放时间窗；
    /// 与 resolveEffectiveModifierMask 保持单一事实源，钩子未安装或测试态物理位为 0 时自然退化为实时逻辑键表）
    uint8_t effectiveModifierMask() const noexcept;

    /// 纯算法：将 Windows 逻辑修饰键态、底层物理修饰键位图与我方软释放掩码合并为有效修饰键掩码
    static uint8_t resolveEffectiveModifierMask(
        uint8_t logicalModMask,
        uint8_t physicalModBits,
        uint8_t softReleasedModMask,
        bool softReleaseWithinWindow) noexcept;

    /// 纯算法：将 8 位左右物理修饰键位图折叠为 4 位统一修饰键掩码 (Ctrl/Alt/Shift/Win)
    static uint8_t collapsePhysicalModBits(uint8_t physicalModBits) noexcept;

    /// 纯算法：判定底层钩子已按下集合中的键码是否因丢失 KEYUP 产生陈旧卡滞需要自愈。
    /// WH_KEYBOARD_LL 在系统更新 GetAsyncKeyState 之前触发：物理长按 Auto-Repeat 时 asyncKeyCurrentlyDown 为 true；
    /// 用户松手后重新按下时 asyncKeyCurrentlyDown 为 false，应立即自愈清除陈旧状态允许新一次触发。
    static bool shouldAutoHealStalePressedHookVk(
        bool alreadyPressed,
        bool asyncKeyCurrentlyDown,
        bool isInjectedEvent,
        uint64_t nowTickMs,
        uint64_t pressedTickMs) noexcept;

    /// 供单元测试校验物理修饰键、软释放状态机与 Win 开始菜单抑制触发计数
    uint8_t physicalModifierBitsForTesting() const noexcept;
    uint8_t softReleasedModifierMaskForTesting() const noexcept;
    uint64_t winStartMenuSuppressCountForTesting() const noexcept;
    void resetPhysicalModifierStateForTesting() noexcept;

    void syncConfigCache();
    void setPaused(bool paused);
    bool isPaused() const;

    /// 全屏游戏智能静默：进入游戏时挂起钩子快捷键与按键拦截，确保 F1 等按键 100% 透传给游戏
    void setFullscreenSuspended(bool suspended);
    bool isFullscreenSuspended() const;

    /// 远程桌面主控智能让位：聚焦远控客户端时挂起本地钩子快捷键与普通按键拦截器（保留底层 RemoteMaster 急救与直通）
    void setRemoteSuspended(bool suspended);
    bool isRemoteSuspended() const;

    /// 注册由底层键盘钩子接管的快捷键 (针对 F1/F3 等系统抢占热键或单功能键)
    /// @param highPriority true 表示瞬态高优先上下文热键（如长截图运行期热键），同键撞车时严格优先于普通全局钩子热键
    /// @param allowDuringFullscreen true 表示该钩子热键已通过全屏分级放行/豁免，在全屏游戏免打扰期间仍允许触发
    bool registerHookHotkey(int id, const HotkeyDef& def, const std::string& name, HotkeyCallback cb, bool highPriority = false, bool allowDuringFullscreen = false);

    /// 动态更新已注册钩子热键在全屏挂起期间的放行标记
    void setHookHotkeyAllowDuringFullscreen(int id, bool allow);

    /// 注销底层键盘钩子接管的快捷键
    void unregisterHookHotkey(int id);

    /// 清空所有钩子快捷键
    void clearHookHotkeys();

    /// 清空所有跨模块回调闭包（供插件 DLL 卸载前安全释放）
    void clearCallbacks();

    /// 查询是否存在已注册的钩子快捷键
    bool hasHookHotkeys() const;

    /// 查询指定修饰键是否已被活跃全局热键注册为双击触发（供聚光灯等协同避让，零锁原子读）
    bool hasActiveDoubleTapModifier(ModKey mod) const noexcept;

    /// 鼠标点击或滚轮活动通知（仅 1 条无锁原子写，即时熔断修饰键双击候选态防 Ctrl+点击/滚轮误触）
    void notifyMouseActivity() noexcept;

    /// 录屏按键回显专属模式：开启后全量放行打字、单键与功能键，确保录屏教学与演示场景下 100% 可见
    void setRecordingMode(bool enabled);
    bool isRecordingMode() const;

    /// 截图/长截图浮层可见态原子标记：彻底消除每次按键在 WH_KEYBOARD_LL 中调用 FindWindowW 内核锁枚举
    void setCaptureOverlayVisible(bool visible) noexcept;
    void setScrollCaptureOverlayVisible(bool visible) noexcept;
    bool isAnyCaptureOverlayVisible() const noexcept;

    /// 屏幕实时画图绘画态原子标记：绘画期间供鼠标水波纹/流光/双击 Ctrl 聚光灯 1ns 零锁自动静默（穿透态复位放行）
    void setScreenAnnotatorDrawing(bool drawing) noexcept;
    bool isScreenAnnotatorDrawing() const noexcept;

    /// 重置按键统计去连发位图（用于关闭键鼠统计、锁屏/休眠或紧急状态复位，防卡键丢计数）
    void resetStatsRepeatFilter() noexcept;

    /// 受控自动化测试按键注入入口（严格仅在 TOOLS3000_ALLOW_INJECTED_KEYBOARD=1 时生效，供无活动输入桌面的后台 CI 会话驱动完整回显管线）
    bool injectTestKeyEvent(DWORD vkCode, UINT scanCode, bool isKeyUp, DWORD flags = LLKHF_INJECTED);

    /// 仅供单元测试：直接向底层钩子回调派发受控按键事件并返回是否被吞键消费（LRESULT != 0）
    bool dispatchKeyEventForTesting(DWORD vkCode, UINT scanCode, bool isKeyUp, DWORD flags = 0);

    /// 仅供单元测试：以指定 dwExtraInfo 直接派发按键事件（用于验证内部合成签名 T3KB/T3FG 与外部无标签保留虚键 0xE8/0xFF 过滤）
    bool dispatchRawKeyEventForTesting(DWORD vkCode, UINT scanCode, bool isKeyUp, DWORD flags, ULONG_PTR extraInfo);

private:
    KeyboardHook();
    ~KeyboardHook();

    static LRESULT CALLBACK lowLevelKeyboardProc(int nCode, WPARAM wParam, LPARAM lParam);
    void inputThreadWorker(HANDLE readyEvent);
    void uninstallInternal(bool clearDesiredInstalled);
    bool tryAcquireAutoReinstallCooldown(uint64_t nowMs) noexcept;
    HookLatencySeverity recordHookLatencySample(
        uint64_t selfElapsedMs,
        uint64_t downstreamElapsedMs,
        DWORD vk,
        WPARAM wParam,
        uint64_t nowTickMs) noexcept;
    void reclaimRetiredCallbacksLocked() noexcept;
    void rebuildHookHotkeyIndicesLocked() noexcept;
    void clearConsumedTextExpanderVks() noexcept;

    struct HookHotkeyEntry {
        int id = 0;
        HotkeyDef def;
        std::string name;
        HotkeyCallback callback;
        bool highPriority = false;
        bool allowDuringFullscreen = false;
    };

    using KeycastCallbackFn = std::function<void(const std::string&)>;
    using KeycastKeyInfoCallbackFn = std::function<void(const KeycastKeyInfo&)>;
    using KeyInterceptorFn = std::function<bool(DWORD, WPARAM)>;
    using ContextPriorityInterceptorFn = std::function<bool(DWORD, WPARAM, ModKey)>;
    using LowLevelKeyInterceptorFn = std::function<bool(const KBDLLHOOKSTRUCT&, WPARAM)>;
    using ActivityCallbackFn = std::function<void(DWORD, WPARAM)>;
    using TextExpanderObserverFn = std::function<bool(const KBDLLHOOKSTRUCT&, WPARAM)>;
    using NativeCaptureCallbackFn = std::function<void(const std::string&)>;
    using OverlayNavInterceptorFn = std::function<bool(DWORD, WPARAM, ModKey)>;
    using DirectTypeInterceptorFn = std::function<bool(const KBDLLHOOKSTRUCT&, WPARAM)>;

    std::atomic<HHOOK> m_hookHandle{nullptr};
    std::atomic<DWORD> m_threadId{0};
    std::jthread m_inputThread;
    std::atomic<bool> m_desiredInstalled{false};
    std::atomic<uint32_t> m_activeHookCalls{0};
    std::atomic<bool> m_reinstalling{false};
    std::atomic<uint64_t> m_reinstallCount{0};
    std::atomic<uint64_t> m_lastHookEventTickMs{0};
    std::atomic<uint64_t> m_lastInstallTickMs{0};
    std::atomic<uint64_t> m_lastAutoReinstallTickMs{0};
    std::atomic<uint64_t> m_lastSlowLogTickMs{0};
    std::atomic<uint64_t> m_lastDownstreamSlowLogTickMs{0};
    std::atomic<uint64_t> m_slowCallbackCount{0};
    std::atomic<uint64_t> m_downstreamSlowCallbackCount{0};
    HANDLE m_healthProbeEvent{nullptr};
    std::atomic<uint64_t> m_healthProbeSeq{0};
    std::atomic<uint64_t> m_healthProbeAckSeq{0};
    std::mutex m_healthProbeMutex;
    std::mutex m_lifecycleMutex;

    std::atomic<bool> m_paused{false};
    std::atomic<bool> m_nativeCaptureActive{false};
    std::atomic<bool> m_fullscreenSuspended{false};
    std::atomic<bool> m_remoteSuspended{false};
    std::atomic<bool> m_recordingMode{false};
    std::atomic<bool> m_captureOverlayVisible{false};
    std::atomic<bool> m_scrollCaptureOverlayVisible{false};
    std::atomic<bool> m_screenAnnotatorDrawing{false};
    std::atomic<bool> m_realLCtrlDown{false};
    std::atomic<bool> m_realRCtrlDown{false};
    std::atomic<bool> m_syntheticAltGrCtrlDown{false};
    // 物理修饰键 8 位位图: bit0=LCtrl, bit1=RCtrl, bit2=LAlt, bit3=RAlt, bit4=LShift, bit5=RShift, bit6=LWin, bit7=RWin
    std::atomic<uint8_t> m_physicalModBits{0};
    // 被我方 SendInput 临时软释放的修饰键掩码（仅在对应物理位仍为 1 且处于有效时间窗内时生效）
    std::atomic<uint8_t> m_softReleasedModMask{0};
    std::atomic<uint64_t> m_softReleasedTickMs{0};
    std::atomic<uint64_t> m_lastPhysicalModDownTickMs{0};
    std::atomic<uint64_t> m_winStartMenuSuppressCount{0};
    std::atomic<uint8_t> m_testModifierMask{0}; // 0x01:Ctrl, 0x02:Alt, 0x04:Shift, 0x08:Win
    std::atomic<uint8_t> m_filterMode{0}; // 0: smart_shortcuts, 1: all_keys, 2: shortcuts_only
    std::atomic<bool> m_includeFunctionKeys{false};
    std::atomic<bool> m_keycastAutoBypassFullscreen{true};

    // 零锁热路径原子回调指针 + RCU 延迟回收容器（避免高并发打字/输入法路径争抢互斥锁）
    std::atomic<KeycastCallbackFn*> m_keycastCallbackPtr{nullptr};
    std::unique_ptr<KeycastCallbackFn> m_keycastCallbackHolder;
    std::vector<std::unique_ptr<KeycastCallbackFn>> m_retiredKeycastCallbacks;

    std::atomic<KeycastKeyInfoCallbackFn*> m_keycastKeyInfoCallbackPtr{nullptr};
    std::unique_ptr<KeycastKeyInfoCallbackFn> m_keycastKeyInfoCallbackHolder;
    std::vector<std::unique_ptr<KeycastKeyInfoCallbackFn>> m_retiredKeycastKeyInfoCallbacks;

    std::atomic<KeyInterceptorFn*> m_keyInterceptorPtr{nullptr};
    std::unique_ptr<KeyInterceptorFn> m_keyInterceptorHolder;
    std::vector<std::unique_ptr<KeyInterceptorFn>> m_retiredKeyInterceptors;

    std::atomic<ContextPriorityInterceptorFn*> m_contextPriorityInterceptorPtr{nullptr};
    std::unique_ptr<ContextPriorityInterceptorFn> m_contextPriorityInterceptorHolder;
    std::vector<std::unique_ptr<ContextPriorityInterceptorFn>> m_retiredContextPriorityInterceptors;
    std::atomic<bool> m_hasConsumedContextVk{false};
    std::unordered_map<DWORD, uint64_t> m_consumedContextVks;
    std::mutex m_contextConsumeMutex;
    std::atomic<uint64_t> m_packedSearchPreviewShortcut{0};

    std::atomic<LowLevelKeyInterceptorFn*> m_lowLevelKeyInterceptorPtr{nullptr};
    std::unique_ptr<LowLevelKeyInterceptorFn> m_lowLevelKeyInterceptorHolder;
    std::vector<std::unique_ptr<LowLevelKeyInterceptorFn>> m_retiredLowLevelKeyInterceptors;

    std::atomic<ActivityCallbackFn*> m_activityCallbackPtr{nullptr};
    std::unique_ptr<ActivityCallbackFn> m_activityCallbackHolder;
    std::vector<std::unique_ptr<ActivityCallbackFn>> m_retiredActivityCallbacks;

    std::atomic<TextExpanderObserverFn*> m_textExpanderObserverPtr{nullptr};
    std::unique_ptr<TextExpanderObserverFn> m_textExpanderObserverHolder;
    std::vector<std::unique_ptr<TextExpanderObserverFn>> m_retiredTextExpanderObservers;
    std::atomic<bool> m_hasConsumedTextExpanderVk{false};
    std::unordered_map<DWORD, uint64_t> m_consumedTextExpanderVks;
    std::mutex m_textExpanderConsumeMutex;

    std::atomic<NativeCaptureCallbackFn*> m_nativeCaptureCallbackPtr{nullptr};
    std::unique_ptr<NativeCaptureCallbackFn> m_nativeCaptureCallbackHolder;
    std::vector<std::unique_ptr<NativeCaptureCallbackFn>> m_retiredNativeCaptureCallbacks;

    std::atomic<OverlayNavInterceptorFn*> m_overlayNavInterceptorPtr{nullptr};
    std::unique_ptr<OverlayNavInterceptorFn> m_overlayNavInterceptorHolder;
    std::vector<std::unique_ptr<OverlayNavInterceptorFn>> m_retiredOverlayNavInterceptors;

    std::atomic<DirectTypeInterceptorFn*> m_directTypeInterceptorPtr{nullptr};
    std::unique_ptr<DirectTypeInterceptorFn> m_directTypeInterceptorHolder;
    std::vector<std::unique_ptr<DirectTypeInterceptorFn>> m_retiredDirectTypeInterceptors;

    std::atomic<DirectTypeInterceptorFn*> m_explorerDirectTypeInterceptorPtr{nullptr};
    std::unique_ptr<DirectTypeInterceptorFn> m_explorerDirectTypeInterceptorHolder;
    std::vector<std::unique_ptr<DirectTypeInterceptorFn>> m_retiredExplorerDirectTypeInterceptors;

    mutable std::mutex m_callbackMutex;
    std::atomic<bool> m_hasNativeCaptureConsumedVks{false};
    std::unordered_map<DWORD, uint64_t> m_nativeCaptureConsumedVks;
    std::mutex m_nativeCaptureMutex;
    std::atomic<bool> m_nativeCaptureSystemCombos{false};
    std::atomic<DWORD> m_nativeCapturePendingSoloWinVk{0};
    std::atomic<bool> m_nativeCaptureSawOtherKeyDuringWin{false};
    std::atomic<bool> m_allowInjectedKeyboardForTest{false};
    std::atomic<DWORD> m_pendingModifierVk{0};
    std::atomic<bool> m_comboTriggered{false};

    std::atomic<bool> m_hasHookHotkeys{false};
    std::atomic<bool> m_hasFullscreenAllowedHookHotkeys{false};
    std::atomic<uint8_t> m_doubleTapMask{0};
    std::atomic<uint8_t> m_fullscreenAllowedDoubleTapMask{0};
    std::atomic<bool> m_doubleTapMouseAbort{false};
    std::atomic<bool> m_doubleTapResetPending{false};
    std::atomic<uint64_t> m_lastSeenSidecarAltComboSeq{0};
    ModifierDoubleTapDetector m_doubleTapDetector;
    std::unordered_map<int, HookHotkeyEntry> m_hookHotkeys;
    std::unordered_set<DWORD> m_registeredHookVks;
    std::unordered_set<DWORD> m_pressedHookVks;
    std::unordered_map<DWORD, uint64_t> m_pressedHookVkTickMs;
    mutable std::mutex m_hookHotkeyMutex;
    KeyPressRepeatFilter m_statsRepeatFilter;
};

} // namespace tools3000::core

#endif // TOOLS3000_CORE_HOTKEY_KEYBOARDHOOK_H

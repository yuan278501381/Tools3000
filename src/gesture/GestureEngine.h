#pragma once
// ─────────────────────────────────────────────────────────────────────────────
// GestureEngine — 手势引擎主入口
//
// 职责:
//   1. 协调 MouseHook → GestureRecognizer → ScopeRuleEngine → GestureProfile
//   2. 管理手势的完整生命周期: 开始 → 采集 → 识别 → 匹配 → 执行
//   3. 手势轨迹可视化控制
// ─────────────────────────────────────────────────────────────────────────────

#ifndef TOOLS3000_GESTURE_GESTUREENGINE_H
#define TOOLS3000_GESTURE_GESTUREENGINE_H

#include "gesture/MouseHook.h"
#include "gesture/GestureRecognizer.h"
#include "gesture/GestureAction.h"
#include "gesture/GestureProfile.h"
#include "gesture/GestureShapeLibrary.h"
#include "gesture/ScopeRule.h"
#include "gesture/GestureInputPolicy.h"
#include "gesture/GestureReinjectGuard.h"
#include "gesture/EmptySpaceDoubleClick.h"

#include <memory>
#include <unordered_map>
#include <atomic>
#include <functional>
#include <mutex>
#include <condition_variable>
#include <deque>
#include <optional>
#include <shared_mutex>
#include <string>
#include <thread>
#include <unordered_set>
#include <future>

namespace tools3000::gesture {

/// 手势状态
enum class GestureState {
    Idle,       // 空闲，等待触发
    Tracking,   // 正在追踪手势轨迹
    Executing   // 正在执行手势动作
};

/// 手势轨迹可视化回调（由 UI 层实现）
using TrailRenderCallback = std::function<void(const std::vector<TrackPoint>& points,
                                                const std::vector<Direction>& directions)>;
using PauseChangedCallback = std::function<bool(bool paused)>;

/// 全屏屏幕直接绘制手势录制结果（与 GestureProfile 存储编码契约 100% 一致）
struct ScreenRecordResult {
    std::string code;          // 完整规则码，如 "TopEdge+WheelUp" / "D-R" / "Ctrl+Middle+L"
    std::string bareCode;      // 纯动作码，如 "WheelUp" / "D-R" / "Click"
    std::string edge;          // "none" | "top" | "bottom" | "left" | "right"
    std::string triggerButton; // "right" | "middle" | "x1" | "x2" | "left"
    bool hasCtrl = false;
    bool hasAlt = false;
    bool hasShift = false;
    bool isWheel = false;
    bool isClick = false;
    std::string label;         // 人类可读本地化标签，如 "上边缘 · 滚轮上"
};

/// 全屏屏幕直接绘制手势录制选项
struct ScreenRecordOptions {
    static constexpr uint32_t kDefaultAllowedTriggerMask =
        GestureTriggerMask::Right |
        GestureTriggerMask::Middle |
        GestureTriggerMask::X1 |
        GestureTriggerMask::X2 |
        GestureTriggerMask::Left |
        GestureTriggerMask::AnyEdgeSlide |
        GestureTriggerMask::AnyEdgeWheel |
        GestureTriggerMask::AnyEdgeMiddleClick |
        GestureTriggerMask::EdgeTopRight |
        GestureTriggerMask::EdgeTopMiddle |
        GestureTriggerMask::EdgeTopLeft;

    uint32_t allowedTriggerMask = kDefaultAllowedTriggerMask;
    bool allowButtonWheel = true;       // 允许按住鼠标键 + 滚轮
    int timeoutMs = 30000;              // 无操作防挂死安全超时 (ms)，<=0 表示禁用（供单测）
    bool watchEscapeKey = true;         // 看门狗监听 Esc 键取消
    bool ownsTemporaryRuntime = false;  // 录制前引擎未运行，由本次录制临时拉起，结束后主线程自动回收
    std::string hintText;               // 可选自定义顶部录制横幅文案（留空则采用默认本地化文案）
};

using ScreenRecordCallback = std::function<void(const ScreenRecordResult& result)>;
using ScreenRecordCancelCallback = std::function<void(const std::string& reason)>;

/// 判断内置命令是否属于屏幕捕获/录屏/区域 OCR 类动作：
/// 命中时松手必须跳过轨迹淡出动画并执行同步清屏 + DwmFlush 屏障，确保零轨迹残影污染底图与 OCR。
inline constexpr bool isScreenCaptureBuiltinCommand(BuiltinCommand cmd) noexcept {
    return cmd == BuiltinCommand::TakeScreenshot ||
           cmd == BuiltinCommand::TakeScreenshotFromGestureBounds ||
           cmd == BuiltinCommand::StartRecording ||
           cmd == BuiltinCommand::CaptureRegionOcr ||
           cmd == BuiltinCommand::CaptureRegionOcrSilentCopy ||
           cmd == BuiltinCommand::CaptureRegionOcrSilentCopyFromGestureBounds ||
           cmd == BuiltinCommand::CaptureRegionTranslate;
}

/// 判断内置命令是否自带独立原生实时 OSD（命中时直接隐藏手势轨迹，避免双重弹窗重叠）
inline constexpr bool isLiveOsdBuiltinCommand(BuiltinCommand cmd) noexcept {
    return cmd == BuiltinCommand::BrightnessUp ||
           cmd == BuiltinCommand::BrightnessDown ||
           cmd == BuiltinCommand::AppVolumeUp ||
           cmd == BuiltinCommand::AppVolumeDown ||
           cmd == BuiltinCommand::AppVolumeMute ||
           cmd == BuiltinCommand::DisableGesturesForCurrentApp;
}

class GestureDispatchWorker;

class GestureEngine {
    friend class GestureDispatchWorker;
public:
    static GestureEngine& instance();

    /// 启动手势引擎
    bool start();

    /// 停止手势引擎
    void stop();

    /// 持久化主开关：启用/关闭鼠标手势（与运行期快捷键临时暂停严格解耦，跨重启/更新永久保留）。
    /// 当 manageRuntime 为 true 时，关闭会物理卸载低级鼠标钩子并回收工作线程，开启会自动恢复运行。
    bool setEnabled(bool enabled, bool manageRuntime = false);
    bool isEnabled() const { return m_enabled.load(std::memory_order_acquire); }
    bool isRunning() const { return m_running.load(std::memory_order_acquire); }

    /// 会话级临时暂停/恢复手势（不修改持久化 /gesture/enabled 主开关）。
    /// 返回 false 表示状态回调失败，运行时状态已自动回滚。
    bool setPaused(bool paused);
    bool isPaused() const { return m_paused.load(std::memory_order_acquire); }
    void setPauseChangedCallback(PauseChangedCallback callback);

    /// 手势录制/绘图模式：打开手势录制界面时临时放行所有鼠标手势，绝不触发任何动作
    void setRecordingMode(bool recording);
    bool isRecordingMode() const { return m_recordingMode.load(); }

    /// WGestures 2 风格全屏屏幕直接绘制手势录制态（复用真实识别管线，绝不执行动作、绝不弹出右键菜单）
    bool startScreenRecord(ScreenRecordCallback onCaptured,
                           ScreenRecordCancelCallback onCancelled = nullptr,
                           const ScreenRecordOptions& options = {});
    bool cancelScreenRecord(const std::string& reason = "cancelled");
    bool isScreenRecording() const noexcept {
        return m_screenRecordActive.load(std::memory_order_acquire);
    }

    /// 根据边缘、修饰键、触发键与裸动作码拼装标准化全屏录制结果与可读标签
    static ScreenRecordResult buildScreenRecordResult(
        ScreenEdgeZone edgeZone,
        uint8_t modifiers,
        MouseEventType triggerDown,
        std::string_view bareCode);

    /// 触发按钮配置
    void setTriggerButton(const std::string& button);
    std::string triggerButton() const;

    /// 轨迹可视化开关
    void setTrailVisible(bool visible);
    bool trailVisible() const { return m_trailVisible.load(); }

    /// 手势结束渐隐动画开关（关闭后松手 0ms 瞬消）
    void setTrailFadeEnabled(bool enabled);
    bool trailFadeEnabled() const { return m_trailFadeEnabled.load(); }

    /// 手势动作提示文字胶囊开关
    void setShowActionHint(bool show);
    bool showActionHint() const { return m_showActionHint.load(); }

    /// 是否存在任一视觉反馈（轨迹线或动作提示文字）
    bool hasOverlayVisuals() const { return m_trailVisible.load() || m_showActionHint.load(); }

    /// 全屏应用/游戏自动免打扰开关
    void setAutoBypassFullscreen(bool enable);
    bool autoBypassFullscreen() const { return m_autoBypassFullscreen.load(); }

    /// 虚拟桌面首尾循环切换开关（默认开启：最后一个桌面继续向下切回首个桌面，反之亦然）
    void setLoopVirtualDesktop(bool enable);
    bool loopVirtualDesktop() const { return m_loopVirtualDesktop.load(std::memory_order_acquire); }

    /// 专业 CAD / UG / EDA / 3D 右键密集软件自动避让开关（默认开启：0ms 原生直通右键，保留中键/侧键与副屏手势）
    void setAutoBypassProRightClickApps(bool enable);
    bool autoBypassProRightClickApps() const { return m_autoBypassProRightClickApps.load(std::memory_order_acquire); }

    /// 手势作用窗口：起点下方，或当前前台窗口。
    void setTargetMode(const std::string& mode);
    std::string targetMode() const;

    /// 手势起始超时时间 (毫秒, 默认 0 表示不超时)
    void setInitialTimeoutMs(int ms);
    int initialTimeoutMs() const { return m_initialTimeoutMs.load(); }

    /// 手势划动中途停顿自动取消开关 (默认 false)
    void setPauseCancelEnabled(bool enabled);
    bool pauseCancelEnabled() const { return m_pauseCancelEnabled.load(std::memory_order_acquire); }

    /// 手势划动中途停顿自动取消超时阈值 (毫秒, 默认 700, 范围 [400, 2000])
    void setPauseCancelMs(int ms);
    int pauseCancelMs() const { return m_pauseCancelMs.load(std::memory_order_acquire); }

    /// 手势最小识别距离 (像素, 默认 24px；同时控制轨迹覆盖层激活阈值)
    void setMinSegmentDistance(int px);
    int minSegmentDistance() const { return m_minSegmentDistance.load(); }

    /// 手势图形相似度匹配阈值 (百分比 50..100，默认 75；100 表示仅精确方向匹配)
    void setShapeMatchThreshold(int percent);
    int shapeMatchThreshold() const { return m_shapeMatchThreshold.load(); }

    /// 双键摇杆手势开关 (RButton+LClick / LButton+RClick / RButton+MClick；默认 false，新增或启用摇杆规则时自动激活，手动关闭后尊重用户选择)
    void setEnableRockerGestures(bool enable);
    bool enableRockerGestures() const { return m_enableRockerGestures.load(std::memory_order_acquire); }

    /// 按住指定修饰键临时放行鼠标手势 ("none" | "alt" | "shift" | "ctrl"，默认 "none")
    void setBypassModifier(const std::string& mod);
    std::string bypassModifier() const;

    /// 轨迹 HUD 提示框位置 ("bottom" | "center" | "cursor"，默认 "bottom")
    void setHudPosition(const std::string& position);
    std::string hudPosition() const;

    /// 关闭标签页手势/命令回退策略 ("passthrough" 默认 | "smart_close", Issue #435)
    void setCloseTabFallbackPolicy(const std::string& policy);
    std::string closeTabFallbackPolicy() const;
    CloseTabFallbackPolicy closeTabFallbackPolicyEnum() const noexcept {
        return m_closeTabFallbackPolicy.load(std::memory_order_acquire);
    }

    /// 定时暂停手势：minutes == 0 提前解除；>0 钳制至 [1, 180] 分钟并在到期后自动恢复
    bool pauseForMinutes(int minutes);
    /// 返回定时暂停剩余秒数（未定时暂停或已恢复时返回 0）
    int pauseRemainingSec() const;
    /// 检查定时暂停是否已到期；若到期则自动恢复并触发状态广播，返回 true
    bool checkTimedPauseExpiry();
    /// 测试辅助：显式指定定时暂停到期 steady_clock 毫秒时间戳（便于零延迟验证自动恢复）
    void setTimedPauseUntilForTesting(int64_t steadyEpochMs) noexcept;

    /// 单次忽略下一次触发键按下（透传后自动复位为 false）
    void setIgnoreNext(bool ignore = true);
    bool isIgnoreNext() const;

    /// 独立手势配置包导入结果
    struct ProfilePackageImportResult {
        bool success = false;
        int importedProfiles = 0;
        int importedMappings = 0;
        std::string error;
    };

    /// 手势练习与命中沙盒查表结果
    struct TestRecognizeResult {
        bool matched = false;
        std::string actionName;
        int actionType = -1;
        std::string profileName;
        bool isDisabled = false;
    };

    /// 纯 C++ 序列化：构造标准手势包导出 JSON (schemaVersion: 1, exportedAt, profiles, scopeRules)
    static nlohmann::json buildProfileExportPackage(
        const std::vector<GestureProfile>& profiles,
        const std::vector<ScopeRule>& scopeRules = {});

    /// 纯 C++ 校验与反序列化：安全解析手势包 JSON（严防非法结构、未知大版本与超量畸形输入）
    static bool validateProfileImportPackage(
        const nlohmann::json& pkg,
        std::vector<GestureProfile>& outProfiles,
        std::vector<ScopeRule>& outScopeRules,
        std::string& outError);

    /// 导出全部或指定单应用 Profile 的标准手势包 JSON（profileId 为空导出全量，"global" 等价 "default"）
    nlohmann::json exportProfilePackageJson(const std::string& profileId = "") const;

    /// 按 "merge" 或 "replace" 模式导入手势包 JSON，刷新引擎触发掩码并可选持久化
    ProfilePackageImportResult importProfilePackageJson(
        const nlohmann::json& pkg,
        std::string_view mode,
        bool persist = true);

    /// 实时调用真实 GestureProfile 查表逻辑测试给定手势编码命中情况（供设置页沙盒实时预览）
    TestRecognizeResult testRecognizeCode(
        const std::string& code,
        const std::string& profileId = "default") const;

    /// 当前状态
    GestureState state() const { return m_state.load(); }

    // ── Profile 管理 ─────────────────────────────────────────────────────

    /// 添加/更新 Profile
    void setProfile(const std::string& name, const GestureProfile& profile);

    /// 获取 Profile 快照。禁止向调用方暴露容器内指针，避免并发更新后悬空。
    std::optional<GestureProfile> getProfile(const std::string& name) const;

    /// 获取全部 Profile 的稳定快照，按名称排序。
    std::vector<GestureProfile> getProfiles() const;

    /// 删除 Profile（用于持久化失败后的回滚）。
    bool removeProfile(const std::string& name);

    // ── 自定义自由形状管理 (/gesture/customShapes) ────────────────────────

    /// 获取全部已保存的用户自定义自由形状快照
    std::vector<CustomGestureShape> getCustomShapes() const;

    /// 保存或更新用户自定义自由形状（自动归一化为 32 点并可选持久化）
    std::optional<CustomGestureShape> saveCustomShape(
        const std::string& name,
        const std::vector<ShapeSamplePoint>& rawPoints,
        const std::string& idOverride = "",
        bool persist = true);

    /// 删除指定用户自定义自由形状并可选持久化
    bool deleteCustomShape(const std::string& shapeId, bool persist = true);

    // ── 作用域规则 ───────────────────────────────────────────────────────

    ScopeRuleEngine& scopeRules() { return m_scopeRules; }

    // ── 识别器配置 ───────────────────────────────────────────────────────

    void setRecognizerConfig(const RecognizerConfig& config);
    RecognizerConfig recognizerConfig() const;

    // ── 轨迹可视化 ──────────────────────────────────────────────────────

    void setTrailCallback(TrailRenderCallback callback);

    /// 取消当前追踪（左键、Esc、钩子熔断时调用）
    /// 中止当前活跃手势追踪；仅当确实存在进行中的手势并完成取消时返回 true
    bool cancelActiveGesture();

    /// 供单元测试直接同步喂入鼠标事件（无需挂载系统级 WH_MOUSE_LL 钩子）
    bool handleMouseEventForTesting(const MouseEvent& event) { return onMouseEvent(event); }
    void setSuppressReinjectForTesting(bool suppress) noexcept {
        m_suppressReinjectForTesting.store(suppress, std::memory_order_relaxed);
    }
    /// 供单元测试显式指定识别器与阈值 DPI 缩放倍数（<=0 表示自动：测试注入默认 1.0，生产按显示器实测）
    void setDpiScaleForTesting(double scale) noexcept {
        m_dpiScaleOverrideForTesting.store(scale, std::memory_order_relaxed);
    }

    /// 从配置文件加载全部状态
    void loadFromConfig();

    /// 保存全部状态到配置文件
    bool saveToConfig();

    /// 同步全生命周期触发掩码到底层鼠标钩子
    void syncTriggerMask();

    /// 同步双键摇杆手势启用状态与当前前台作用域绑定标记到底层鼠标钩子
    void syncRockerHookState(const std::optional<GestureProfile>& resolvedProfile = std::nullopt,
                             bool blockedByBypass = false);

    /// 同步任务栏 0ms 原生放行状态到底层鼠标钩子（融合 special_taskbar 触发状态、ScopeRules 与黑名单）
    void syncTaskbarBypass();

    /// 同步桌面/任务栏空白处左键双击热路径原子武装标记（默认 false，零额外开销）
    void syncLeftDoubleClickHookState();
    bool isLeftDoubleClickArmed() const noexcept {
        return m_leftDoubleClickArmed.load(std::memory_order_relaxed);
    }

    using EmptySpaceProbeCallback = std::function<EmptySpaceHitTarget(POINT pt, bool allowDesktop, bool allowTaskbar)>;
    void setEmptySpaceProbeForTesting(EmptySpaceProbeCallback probe);
    void setDoubleClickThresholdForTesting(std::optional<DoubleClickThreshold> threshold);

    /// 刷新当前前台窗口的 0ms 无锁绕行标志 (全屏游戏 / 远控虚拟机 / ScopeRule::Disable)
    void refreshForegroundBypass(HWND fgHwnd = nullptr);

    /// 根据当前 Profile 状态表计算综合触发掩码
    uint32_t computeTriggerMask() const;

    /// 聚合所有 Profile 已启用映射中的轨迹末端后缀位掩码（供 MouseHook 原子同步）
    uint32_t computeBoundStrokeSuffixMask() const;

    /// 一键将当前窗口所属应用加入手势免打扰（黑名单）的结果
    struct QuickDisableAppResult {
        enum class Status {
            Added,
            Updated,
            AlreadyDisabled,
            ProtectedWindow,
            UnknownProcess,
            PersistFailed
        };
        Status status = Status::UnknownProcess;
        std::string processName;
        std::string displayName;
    };

    /// 纯策略函数：将指定进程名幂等合入作用域禁用规则列表（便于零窗口离线单测覆盖）
    static QuickDisableAppResult applyProcessDisableRule(
        std::vector<ScopeRule>& rules,
        std::string_view processName);

    /// 将目标窗口（无效时自动回退前台窗口）所属应用一键加入手势免打扰黑名单并持久化生效
    QuickDisableAppResult disableGesturesForWindowApp(HWND targetWindow);

private:
    GestureEngine();
    GestureEngine(const GestureEngine&) = delete;
    GestureEngine& operator=(const GestureEngine&) = delete;

    /// 处理从鼠标钩子传来的事件，返回 true 表示拦截该事件
    bool onMouseEvent(const MouseEvent& event);

    /// 开始手势追踪
    void beginTracking(const MouseEvent& event);
    /// 更新手势轨迹
    void updateTracking(const MouseEvent& event);
    /// 结束手势追踪
    void endTracking(const MouseEvent& event);
    /// 取消手势追踪
    void cancelTracking();

    /// 全屏屏幕录制专用内部辅助方法（调用方须持 m_mutex）
    void clearTrackingSessionFieldsLocked();
    void updateScreenRecordTrackingLocked(const MouseEvent& event);
    void endScreenRecordTrackingLocked(const MouseEvent& event, std::function<void()>& deferredCallback);
    void cancelScreenRecordStrokeLocked();
    void completeScreenRecordLocked(const ScreenRecordResult& result,
                                    bool keepSuppressRelease,
                                    std::function<void()>& deferredCallback);
    void restoreStateAfterScreenRecordLocked();

    /// 在首次跨过最小识别距离或需要显示覆盖层时延迟激活轨迹覆盖层并回填起笔点（调用方须持 m_mutex）
    void activateOverlayIfNeededLocked(bool includeRecognizerPoints = false);

    /// 计算本次手势追踪生效的显示器 DPI 缩放系数（调用方须持 m_mutex）
    double resolveTrackingDpiScaleLocked(POINT pt) const noexcept;

    /// 按当前 Profile 上下文同步识别器斜向感知提示并重建会话预编译形状模板缓存（调用方须持 m_mutex）
    void syncRecognizerHintsAndShapeCacheLocked(
        const std::optional<GestureProfile>& activeProfile,
        const std::optional<GestureProfile>& fallbackProfile,
        const std::string& requiredPrefix);

    /// 判定在当前配置与生效 Profile 上下文中，带前缀编码未命中时是否允许回退匹配无前缀裸编码
    bool shouldAllowBareRightFallback(
        const std::optional<GestureProfile>& activeProfile,
        const std::optional<GestureProfile>& fallbackProfile,
        std::string_view requiredPrefix) const noexcept;

    /// 处理按住触发键期间的滚轮手势 (RButton + WheelUp/Down)
    bool handleWheelGesture(const MouseEvent& event);

    /// 处理按住右键追踪期间的摇杆副键按下 (RButton+LClick / RButton+MClick，调用方须持 m_mutex)
    bool handleRightHoldRockerDownLocked(const MouseEvent& event,
                                         const char* rockerCode,
                                         bool& swallowUpFlag);
    /// 处理按住左键 (<6px) 期间的摇杆副键按下 (LButton+RClick / LButton+MClick，调用方须持 m_mutex)
    bool handleLeftHoldRockerDownLocked(const MouseEvent& event,
                                        const char* rockerCode,
                                        bool& swallowUpFlag);
    /// 统一清零双键摇杆/轨迹后缀配对抬起吞噬与左键按住锚点态（调用方须持 m_mutex）
    void clearRockerAndSuffixSessionLocked() noexcept;

    /// 桌面/任务栏空白处左键双击状态观测、复位与后台动作派发（实现位于 EmptySpaceDoubleClick.cpp）
    void observeEmptySpaceDoubleClickIdleEvent(const MouseEvent& event, std::function<void()>& outDeferredDispatch);
    void resetEmptySpaceDoubleClickState() noexcept;
    void handleEmptySpaceDoubleClickAtPoint(POINT pt);

    /// 处理已划出方向轨迹后的末端修饰键/滚轮后缀 (Issue #272，调用方须持 m_mutex)
    void ensureTrackingContextResolvedLocked();
    void presentActionFeedbackHudLocked(const GestureAction& action, bool silentToast);
    bool handleStrokeSuffixLocked(const MouseEvent& event);
    void setSuffixSwallowUpLocked(MouseEventType downType) noexcept;
    bool consumeSuffixSwallowUpLocked(MouseEventType upType) noexcept;

    /// 执行匹配到的手势动作
    void executeActionInternal(
        const GestureAction& action,
        HWND startWindow,
        HWND previousForeground,
        POINT startPt,
        POINT endPt,
        bool isEdgeTriggered = false,
        std::optional<GestureSpatialContext> spatialContext = std::nullopt);

    /// 把被吞掉的触发键点击补发出去 (无有效手势时还原右键/中键的正常点击)
    void reinjectTriggerClick(MouseEventType triggerOverride = MouseEventType::Move,
                              bool downWasSuppressed = true);
    /// 起始静止超时专用：仅补发触发键按下事件（后续物理松手由钩子原样放行）
    void reinjectTriggerDownOnly(MouseEventType trigger,
                                 bool downWasSuppressed = true,
                                 bool hardwareStillPressed = false);

    /// 清除 #331 SendInput 熔断计数与钩子侧直通掩码（仅在用户重新启用/恢复或显式修改触发开关时调用）
    void clearReinjectCircuitBreaker() noexcept {
        m_reinjectGuard.clearAll();
        MouseHook::instance().setReinjectBlockedButtonMask(0);
    }

    /// 检测跨 UIPI 高权限窗口或钩子盲区下的物理按键释放 (调用方须持有 m_mutex)
    bool checkMissedPhysicalReleaseLocked(std::chrono::steady_clock::time_point now,
                                          bool isFromMoveEvent);

    void enqueueAction(GestureAction action,
                       std::string traceId,
                       HWND targetWindow = nullptr,
                       std::optional<GestureSpatialContext> spatialContext = std::nullopt);
    void enqueueCustomAction(std::string traceId, std::function<void()> task);
    void actionWorkerLoop(std::stop_token stopToken);

    /// 根据当前前台窗口查找适用的 Profile
    std::optional<GestureProfile> resolveProfile(HWND hwnd) const;
    bool hasExplicitUserProfile(HWND hwnd) const;
    void syncBrowserFallbackRuleState();

    void installForegroundWatch();
    void uninstallForegroundWatch();
    void inspectForegroundIntegrity(HWND hwnd);
    static void CALLBACK foregroundWinEventProc(
        HWINEVENTHOOK hook, DWORD event, HWND hwnd,
        LONG idObject, LONG idChild, DWORD eventThread, DWORD eventTime);

    // 组件
    GestureRecognizer m_recognizer;
    ScopeRuleEngine m_scopeRules;
    std::unordered_map<std::string, GestureProfile> m_profiles;
    std::vector<CustomGestureShape> m_customShapes;
    mutable std::shared_mutex m_profileMutex;

    // 状态
    std::atomic<GestureState> m_state{GestureState::Idle};
    std::atomic<bool> m_enabled{true};
    std::atomic<bool> m_running{false};
    std::atomic<bool> m_paused{false};
    std::atomic<bool> m_recordingMode{false};
    std::atomic<bool> m_trailVisible{true};
    std::atomic<bool> m_trailFadeEnabled{true};
    std::atomic<bool> m_showActionHint{true};
    std::atomic<bool> m_autoBypassFullscreen{true};
    std::atomic<bool> m_loopVirtualDesktop{true};
    std::atomic<bool> m_autoBypassProRightClickApps{true};
    std::atomic<GestureTargetMode> m_targetMode{GestureTargetMode::UnderPointer};
    std::atomic<int> m_initialTimeoutMs{0};
    std::atomic<bool> m_pauseCancelEnabled{true};
    std::atomic<int> m_pauseCancelMs{kDefaultPauseCancelMs};
    std::atomic<int> m_minSegmentDistance{24};
    std::atomic<int> m_shapeMatchThreshold{75};
    std::atomic<bool> m_enableRockerGestures{true};
    std::atomic<GestureBypassModifier> m_bypassModifier{GestureBypassModifier::None};
    std::atomic<GestureHudPosition> m_hudPosition{GestureHudPosition::Bottom};
    std::atomic<CloseTabFallbackPolicy> m_closeTabFallbackPolicy{CloseTabFallbackPolicy::Passthrough};
    std::atomic<int64_t> m_timedPauseUntilMs{0};
    std::atomic<TriggerMode> m_configuredTriggerMode{TriggerMode::RightOnly}; // 持久化 /gesture/triggerButton 原始意图（单一事实源，不受 syncTriggerMask 临时升格污染）
    HWND m_gestureStartWindow = nullptr;  // 手势开始时光标下的顶层窗口（含设置窗）
    HWND m_previousForeground = nullptr;  // 手势开始时的前台窗口（跳过覆盖层）
    HWND m_lastExternalWindow = nullptr;  // 最近一次命中的目标窗口
    POINT m_gestureStartPt{};
    POINT m_gestureEndPt{};
    std::string m_gestureTraceId;         // 当前手势的 TraceId, 贯穿 按下→移动→抬起→执行
    uint8_t m_gestureModifiers = 0;       // 手势开始时的修饰键状态
    ScreenEdgeZone m_gestureEdgeZone = ScreenEdgeZone::None; // 手势开始时的屏幕边缘区域
    std::chrono::steady_clock::time_point m_trackingStartTime; // 手势开始追踪的时间点
    std::optional<GestureProfile> m_activeProfile;       // 本次手势激活的 Profile 缓存
    std::optional<GestureProfile> m_fallbackProfile;     // 本次手势 fallback 的默认 Profile 缓存
    std::vector<Direction> m_lastRecognizedDirections; // 缓存方向序列
    std::string m_lastLiveCode;
    std::string m_liveHeldLabel;
    bool m_liveHadMatch = false;
    DWORD m_liveMatchTick = 0;
    bool m_hasLiveEvalPt = false;
    POINT m_lastLiveEvalPt{0, 0};
    std::chrono::steady_clock::time_point m_lastLiveEvalTime{};
    LiveGestureEvaluation m_cachedLiveEval;
    bool m_cachedScribbleCanceled = false;
    double m_trackingDpiScale = 1.0;
    bool m_compiledShapeReady = false;
    std::string m_compiledShapePrefix;
    bool m_compiledHasBareFallback = false;
    std::vector<CompiledShapeTemplate> m_compiledPrimaryShapes;
    std::vector<CompiledShapeTemplate> m_compiledBareShapes;
    std::vector<CompiledNamedShapeTemplate> m_compiledPrimaryNamedShapes;
    std::vector<CompiledNamedShapeTemplate> m_compiledBareNamedShapes;
    bool m_profileResolvedLocally = false;
    bool m_wheelExecutedDuringTracking = false;    // 按住触发键期间是否执行过滚轮手势
    bool m_rockerExecutedDuringTracking = false;   // 按住右键期间是否执行过 RButton+LClick / RButton+MClick 摇杆手势
    bool m_suffixExecutedDuringTracking = false;   // 按住触发键划出轨迹后是否已执行过轨迹末端修饰后缀手势
    bool m_instantExecutedDuringTracking = false;  // 按住触发键划动期间是否已触发 instantExecute
    bool m_leftHoldActive = false;                 // 摇杆用：左键按住状态
    bool m_leftHoldMovedTooFar = false;            // 摇杆用：左键按住期间位移已 >= 6px（防误伤拖拽与框选）
    POINT m_leftHoldStartPt{0, 0};                 // 摇杆用：左键按下起点
    HWND m_leftHoldStartWindow = nullptr;          // 摇杆用：左键按下目标窗
    HWND m_leftHoldPrevFg = nullptr;               // 摇杆用：左键按下前台窗
    bool m_leftRockerSwallowRightUp = false;       // 摇杆用：LButton+RClick 消费右键后抑制配对右键抬起
    bool m_leftRockerSwallowMiddleUp = false;      // 摇杆用：LButton+MClick 消费中键后抑制配对中键抬起
    bool m_rightRockerSwallowLeftUp = false;       // 摇杆用：RButton+LClick 消费左键后抑制配对左键抬起
    bool m_rightRockerSwallowMiddleUp = false;     // 摇杆用：RButton+MClick 消费中键后抑制配对中键抬起
    uint8_t m_suffixSwallowUpMask = 0;             // 轨迹后缀用：已消费后缀按键的配对抬起吞噬位掩码 (bit0=R,1=M,2=X1,3=X2,4=L)
    bool m_pauseCanceledDuringTracking = false;    // 本次追踪是否已因划动中途停顿超时自动取消
    bool m_speechlessShownDuringTracking = false;  // 本次追踪是否已触发 10 秒乱画红底三白点无语彩蛋
    POINT m_pauseAnchorPt{0, 0};                   // 停顿检测抗抖锚点坐标 (位移平方 >= 36px^2 时刷新)
    std::chrono::steady_clock::time_point m_pauseAnchorTime{}; // 停顿检测锚点刷新时间戳
    bool m_hasMovedBeyondThreshold = false;        // 是否已移动跨过起始识别阈值
    bool m_trailOverlayActivated = false;          // 轨迹覆盖层是否已在跨过阈值后激活（未激活前 0 光点）
    std::vector<TrackPoint> m_pendingTrailPoints;  // 跨过最小识别距离前暂存的起笔与途经坐标
    bool m_gestureConsumed = false;                // 本次手势是否已消费(instantExecute/滚轮/超阈值涂抹取消)，禁止松手回放右键
    bool m_activeDownWasSuppressed = true;         // 本次触发按下是否实际被低级钩子吞没
    bool m_observedPhysicalTriggerDown = false;    // 追踪期间 GetAsyncKeyState 是否曾观测到物理按下位
    bool m_enteredHigherIntegrityDuringTracking = false; // 追踪期间是否曾踏入 UIPI 高完整性窗口盲区
    bool m_timerPeriodActive = false;              // timeBeginPeriod(1) 激活计数对称守卫
    std::chrono::steady_clock::time_point m_lastHookEventTime{};
    std::chrono::steady_clock::time_point m_trackingStartEventTimestamp{};
    std::atomic<bool> m_suppressReinjectForTesting{false};
    std::atomic<double> m_dpiScaleOverrideForTesting{0.0};
    std::chrono::steady_clock::time_point m_lastDesktopSwitchTime{}; // 虚拟桌面切换节流时间戳
    PauseChangedCallback m_pauseChangedCallback;

    // 异步上下文解析 (Lazy Context Resolution)
    struct AsyncContextResult {
        bool disabled = false;
        HWND targetWindow = nullptr;
        std::optional<GestureProfile> profile;
    };
    struct ContextJob {
        uint64_t epoch = 0;
        HWND initialFg = nullptr;
        POINT startPt = {0, 0};
    };
    std::atomic<uint64_t> m_contextEpoch{0};
    std::atomic<bool> m_contextResolved{false};
    AsyncContextResult m_latestContextResult;
    ContextJob m_pendingContextJob;
    std::mutex m_contextMutex;
    std::condition_variable m_contextCv;
    std::mutex m_contextResultMutex;
    std::condition_variable m_contextResultCv;
    std::jthread m_contextWorker;

    void contextWorkerLoop(std::stop_token stopToken);
    AsyncContextResult resolveContextInternal(HWND initialFg, POINT startPt);

    // 轨迹可视化
    TrailRenderCallback m_trailCallback;
    ScreenRecordCallback m_screenRecordCallback;
    ScreenRecordCancelCallback m_screenRecordCancelCallback;
    mutable std::mutex m_callbackMutex;

    // 全屏屏幕直接绘制手势录制状态
    std::atomic<bool> m_screenRecordActive{false};
    std::atomic<bool> m_screenRecordSuppressReleaseActive{false};
    bool m_screenRecordSuppressRelease = false;
    bool m_screenRecordOwnsRuntime = false;
    bool m_screenRecordEscWasDownOnStart = false;
    ScreenRecordOptions m_screenRecordOptions{};
    std::chrono::steady_clock::time_point m_screenRecordStartTime{};
    std::chrono::steady_clock::time_point m_screenRecordLastActivityTime{};
    std::chrono::steady_clock::time_point m_screenRecordSuppressSince{};

    // 触发按键 (默认右键)
    std::atomic<MouseEventType> m_triggerDown{MouseEventType::RightDown};
    std::atomic<MouseEventType> m_triggerUp{MouseEventType::RightUp};
    // 一次手势从按下到抬起必须使用同一触发键，即使用户此时在设置页切换配置。
    MouseEventType m_activeTriggerDown = MouseEventType::RightDown;
    MouseEventType m_activeTriggerUp = MouseEventType::RightUp;

    mutable std::mutex m_mutex;

    struct ActionJob {
        GestureAction action;
        std::string traceId;
        HWND targetWindow = nullptr;
        std::optional<GestureSpatialContext> spatialContext;
        std::function<void()> customTask;
    };
    std::mutex m_actionMutex;
    std::condition_variable_any m_actionCv;
    std::deque<ActionJob> m_actionQueue;
    std::jthread m_actionWorker;

    HWINEVENTHOOK m_foregroundHook = nullptr;
    std::mutex m_integrityWarnMutex;
    std::unordered_set<DWORD> m_warnedIntegrityPids;
    std::mutex m_bypassEvalMutex;
    HWND m_lastBypassEvalHwnd = nullptr;
    RECT m_lastBypassEvalRect{0, 0, 0, 0};
    size_t m_lastBypassEvalTitleHash = 0;
    std::atomic<uint8_t> m_lastTaskbarBypassState{0xFF};
    std::atomic<uint8_t> m_lastDesktopBypassState{0xFF};
    std::atomic<bool> m_leftDoubleClickArmed{false};
    std::mutex m_emptySpaceMatcherMutex;
    EmptySpaceDoubleClickMatcher m_emptySpaceDoubleClickMatcher;
    std::optional<DoubleClickThreshold> m_doubleClickThresholdOverride;
    std::mutex m_emptySpaceProbeMutex;
    EmptySpaceProbeCallback m_emptySpaceProbeOverride;
    ReinjectFailureGuard m_reinjectGuard;

    // 主动式防悬挂自愈看门狗
    std::mutex m_watchdogMutex;
    std::condition_variable m_watchdogCv;
    std::jthread m_watchdogWorker;
    void watchdogWorkerLoop(std::stop_token stopToken);
};

}  // namespace tools3000::gesture

#endif  // TOOLS3000_GESTURE_GESTUREENGINE_H

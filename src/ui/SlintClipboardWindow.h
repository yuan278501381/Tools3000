#pragma once
// ─────────────────────────────────────────────────────────────────────────────
// SlintClipboardWindow.h — 进程内原生 Rust/Slint 剪贴板悬浮面板宿主控制器
//
// 核心职责 (MECE / DIP):
//   1. 按需延迟 LoadLibraryW("Tools3000_ClipboardUi.dll")，启动 0 MB / 0 线程 / 0 WebView2；
//   2. 100% 复用 ClipboardWindow 的多屏混合 DPI 求解器、ClipboardManager 持久化内核、
//      ClipboardNativeDrag 双引擎拖拽、PasteQueueEngine 与 KeyboardHook 无焦点导航；
//   3. 隐藏后 25s 自动释放图片 RGBA 缓存，闲置超时释放窗口表面并按冷路径规范修剪工作集；
//   4. 全量异步化业务动作，彻底根治 UI 线程阻塞与隐藏态误唤醒。
// ─────────────────────────────────────────────────────────────────────────────

#ifndef TOOLS3000_UI_SLINTCLIPBOARDWINDOW_H
#define TOOLS3000_UI_SLINTCLIPBOARDWINDOW_H

#include "core/utils/DiskAwareWarmupScheduler.h"
#include "core/utils/ReapableThreadSlot.h"
#include "core/utils/SystemResourceProfile.h"
#include "ui/ClipboardUiFfi.h"
#include "ui/IClipboardPopupHost.h"

#include <windows.h>
#include <atomic>
#include <cstdint>
#include <filesystem>
#include <functional>
#include <mutex>
#include <string>
#include <thread>
#include <unordered_set>
#include <vector>

namespace tools3000::ui {

class SlintClipboardWindow final : public IClipboardPopupHost {
public:
    static SlintClipboardWindow& instance();

    /// 探测本机部署/构建目录下是否存在可用的 Tools3000_ClipboardUi.dll（不触发加载）
    static bool isDllAvailable();
    static std::filesystem::path resolveDllPath();

    /// 按硬件三维画像（内存 × 程序/数据盘介质 × OS）预约剪贴板开机错峰低优预热（剪贴板关闭时 0 触盘 0 加载）
    void scheduleStartupWarmupIfEnabled();

    /// 立即取消待执行/在途开机预热（关闭剪贴板功能开关或停机退出时调用，零残留、零连坐）
    void cancelStartupWarmup();

    void toggle(HINSTANCE hInstance = nullptr) override;
    void show(HINSTANCE hInstance = nullptr) override;
    void hide() override;
    void destroy() override;

    bool isVisible() const noexcept override;
    bool isForegroundActive() const noexcept override;
    bool isFocusActivated() const noexcept override { return m_focusActivated.load(std::memory_order_acquire); }
    bool isKeyboardNavArmed() const noexcept { return m_keyboardNavArmed.load(std::memory_order_acquire); }
    void setActiveSelectedImageId(uint64_t id) noexcept override { m_activeSelectedImageId.store(id, std::memory_order_release); }
    uint64_t activeSelectedImageId() const noexcept override { return m_activeSelectedImageId.load(std::memory_order_acquire); }
    bool isPinned() const noexcept override { return m_pinned; }
    bool isMaximized() const noexcept override { return m_maximized; }
    void setPinned(bool pinned) override;
    void toggleMaximize() override;
    void requestInteractiveFocus() override;

    HWND getHwnd() const noexcept override { return m_hwnd.load(std::memory_order_acquire); }
    HWND previousForegroundHwnd() const noexcept override { return m_previousForegroundHwnd; }
    HWND resolvePasteTargetHwnd() const noexcept override;

    bool captureCurrentBoundsAsFixed() override;
    bool toggleFixedPlacement() override;
    void resetPlacementToDefault() override;
    void applyPlacementSettingsNow() override;

    void armPasteKeepOpenGrace() noexcept override;
    void markPasteKeepOpenSession() override;

    void pushEventJson(const std::string& envelopeJson) override;
    void applyThemeChrome() override;

    /// 获取 Slint 运行时遥测快照 JSON（供 A/B 性能对比基准实测）
    std::string getDiagnosticsJson() const;

    /// 解耦回调：宿主由 main.cpp 接线至截图标注插件（零跨插件 include 依赖，严守架构边界）
    using EditImageCallback = std::function<void(
        const std::wstring& imagePath,
        const std::string& sourceApp,
        const std::string& windowTitle)>;
    using HasImageSidecarCallback = std::function<bool(const std::filesystem::path& imagePath)>;

    void setEditImageCallback(EditImageCallback cb) {
        std::lock_guard<std::mutex> lock(m_sidecarCbMutex);
        m_editImageCallback = std::move(cb);
    }
    void setHasImageSidecarCallback(HasImageSidecarCallback cb) {
        std::lock_guard<std::mutex> lock(m_sidecarCbMutex);
        m_hasImageSidecarCallback = std::move(cb);
    }

private:
    SlintClipboardWindow() = default;
    ~SlintClipboardWindow() override;
    SlintClipboardWindow(const SlintClipboardWindow&) = delete;
    SlintClipboardWindow& operator=(const SlintClipboardWindow&) = delete;

    enum class RuntimeLoadState : uint8_t {
        Unloaded = 0,
        Loading = 1,
        Ready = 2,
        Failed = 3
    };

    enum class IdleCleanupStage : uint8_t {
        PreviewOnly = 0,  ///< 第 1 阶段（15~45s）：仅清 4K 预览大图与详情文本，100% 保留列表缩略图
        TrimThumbs = 1,   ///< 第 2 阶段（3~30min）：按 HDD/RAM 分级收缩缩略图至热点配额 + 堆紧缩
        PurgeWindow = 2,  ///< 第 3 阶段（仅 SSD 长闲置或系统低内存触发）：释放轻窗口壳与软件帧缓冲
        LowMemory = 3     ///< 内核低内存告警兜底：隐藏态清全缓存并释放壳（HDD 绝不强刷 pagefile）
    };

    bool ensureRuntimeLoadedSync();
    void beginAsyncRuntimeLoad(bool lowPriorityIo);
    void adoptLoadedRuntimeOnMainThread(const ClipboardUiDllApi& loadedApi, const std::filesystem::path& dllPath);
    void completeShowOnMainThread();
    void joinAsyncLoadThread() noexcept;
    void prefetchRuntimeAssetsToOsCache(const std::atomic<bool>& cancelled) const noexcept;
    tools3000::core::DiskAwarePopupPolicy resolveActivePolicy() const noexcept;
    void registerEventPushers();
    void unregisterEventPushers();
    void pushAppearanceNow();
    void pushSettingsNow();
    void pushGroupsNow();
    void pushQueueStateNow();
    void pushWindowStateNow();
    void pushQueryAsync(const std::string& query, const std::string& kind,
                        const std::string& groupId, bool excludePinned, uint64_t reqSeq);
    void pushTrashQueryAsync(const std::string& query, uint64_t reqSeq);
    void pushUndoToastIfTrashed(const std::vector<uint64_t>& trashedIds);
    void pushIncrementalAppMeta(const std::vector<std::string>& rawSourceApps, size_t maxMissingExtractPerCall = 0);
    void probeImageSidecarAsync(uint64_t itemId);

    void installForegroundTracker();
    void uninstallForegroundTracker();
    void installOverlayWheelInterceptor();
    void uninstallOverlayWheelInterceptor();
    void enterFocusPreservingMode();
    void clearKeyboardNavInterceptor();
    void leaveFocusPreservingMode();
    void scheduleIdleTimers();
    void cancelIdleTimers();
    void cancelPasteTopmostTimer();
    void cleanupIdleWindowResources(IdleCleanupStage stage);

    static void onUiActionTrampoline(void* userData, const char* actionJsonUtf8);
    static int32_t onNativeDragExecTrampoline(
        void* userData,
        uint64_t itemId,
        intptr_t sourceHwnd,
        intptr_t* outTargetRootHwnd);
    static int32_t onPinDragExecTrampoline(
        void* userData,
        uint64_t itemId,
        intptr_t sourceHwnd,
        uint32_t triggerKind,
        int32_t* outDropX,
        int32_t* outDropY);
    void pinItemToScreenAt(uint64_t id, bool autoOcr, bool autoTranslate, const POINT* dropCenter);
    void handleUiActionOnMainThread(const std::string& actionJson, uint64_t actionHoverGen = 0);

    static void CALLBACK foregroundWinEventProc(
        HWINEVENTHOOK hWinEventHook,
        DWORD event,
        HWND hwnd,
        LONG idObject,
        LONG idChild,
        DWORD idEventThread,
        DWORD dwmsEventTime);
    static void CALLBACK previewTrimTimerCallback(PTP_CALLBACK_INSTANCE, PVOID ctx, PTP_TIMER);
    static void CALLBACK thumbTrimTimerCallback(PTP_CALLBACK_INSTANCE, PVOID ctx, PTP_TIMER);
    static void CALLBACK idlePurgeTimerCallback(PTP_CALLBACK_INSTANCE, PVOID ctx, PTP_TIMER);
    static void CALLBACK pasteTopmostReleaseCallback(PTP_CALLBACK_INSTANCE, PVOID ctx, PTP_TIMER);

    ClipboardUiDllApi m_api;
    bool m_runtimeInitialized = false;
    bool m_eventPusherRegistered = false;
    std::atomic<RuntimeLoadState> m_loadState{RuntimeLoadState::Unloaded};
    std::atomic<bool> m_pendingShowAfterLoad{false};
    std::mutex m_loadThreadMutex;
    tools3000::core::ReapableThreadSlot m_loadThread;

    // 独立于搜索/其他模块的纯通用预热与低内存守护实例（功能开关关闭立即 cancel，零连坐）
    tools3000::core::DiskAwareWarmupController m_warmupController;
    tools3000::core::LowMemoryPressureObserver m_lowMemoryObserver;

    std::atomic<HWND> m_hwnd{nullptr};
    HWND m_previousForegroundHwnd = nullptr;
    HWINEVENTHOOK m_fgEventHook = nullptr;

    std::atomic<bool> m_visible{false};
    std::atomic<bool> m_focusActivated{false};
    std::atomic<bool> m_keyboardNavArmed{false};
    std::atomic<uint64_t> m_activeSelectedImageId{0};
    std::atomic<uint64_t> m_generation{0};
    std::atomic<uint64_t> m_showEpoch{0};
    std::atomic<uint64_t> m_queryDispatchEpoch{0};
    std::atomic<uint64_t> m_hoverPreviewGeneration{0};
    std::atomic<bool> m_inNativeDrag{false};
    std::atomic<bool> m_dirtyWhileHidden{true};
    std::atomic<uint64_t> m_lastPasteKeepOpenTick{0};
    std::atomic<uint64_t> m_lastNativeDragEndTick{0};

    bool m_pinned = false;
    bool m_maximized = false;
    std::atomic<bool> m_inSizeMove{false};
    bool m_dragSessionHold = false;
    bool m_pasteTopmostHold = false;
    uint64_t m_showTimeTick = 0;

    // 保留当前过滤上下文以便收到 clipboard:updated 时原地刷新当前视图
    std::string m_lastQuery;
    std::string m_lastKind = "all";
    std::string m_lastGroupId;
    bool m_lastExcludePinned = false;
    uint64_t m_lastQuerySeq = 0;
    bool m_trashMode = false;
    std::string m_lastTrashQuery;
    std::atomic<uint64_t> m_undoToastDeadlineTick{0};

    size_t m_outsideClickSubId = 0;
    std::unordered_set<DWORD> m_consumedNavVks;
    std::mutex m_navMutex;

    std::mutex m_sentAppsMutex;
    std::unordered_set<std::string> m_sentAppKeys;

    PTP_TIMER m_previewTrimTimer = nullptr;
    PTP_TIMER m_thumbTrimTimer = nullptr;
    PTP_TIMER m_purgeTimer = nullptr;
    PTP_TIMER m_pasteTopmostTimer = nullptr;

    mutable std::mutex m_sidecarCbMutex;
    EditImageCallback m_editImageCallback;
    HasImageSidecarCallback m_hasImageSidecarCallback;
    std::atomic<uint64_t> m_sidecarProbeEpoch{0};
    tools3000::core::ReapableThreadSlot m_sidecarProbeThread;
};

}  // namespace tools3000::ui

#endif  // TOOLS3000_UI_SLINTCLIPBOARDWINDOW_H

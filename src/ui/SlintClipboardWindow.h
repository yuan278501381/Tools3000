#pragma once
// ─────────────────────────────────────────────────────────────────────────────
// SlintClipboardWindow.h — 纯原生 GPUI Multi-Call 剪贴板悬浮面板宿主控制器
//
// 核心职责 (MECE / DIP):
//   1. 过渡期保留 `SlintClipboardWindow` 类名与冻结的 `IClipboardPopupHost` 接口（`main.cpp` 0 改动）；
//   2. 底层彻底切换至 `NativeUiHostClient::clipboardInstance()`（独立进程
//      `Tools3000_GpuiHost.exe --role clipboard` + 独立双单向受保护命名管道），0 Slint / 0 DLL；
//   3. 100% 复用多屏混合 DPI 求解器、`ClipboardManager` 持久化内核、`ClipboardNativeDrag`
//      落点智能直贴、`PasteQueueEngine` 与 `KeyboardHook` 无焦点导航；
//   4. 隐藏后三级分级瘦身（4K 预览图 -> 热点缩略图配额 -> 轻窗口壳销毁），
//      `getHwnd()` / `isVisible()` / `getDiagnosticsJson()` 全部零 IPC 阻塞。
// ─────────────────────────────────────────────────────────────────────────────

#ifndef TOOLS3000_UI_SLINTCLIPBOARDWINDOW_H
#define TOOLS3000_UI_SLINTCLIPBOARDWINDOW_H

#include "core/utils/DiskAwareWarmupScheduler.h"
#include "core/utils/ReapableThreadSlot.h"
#include "core/utils/SystemResourceProfile.h"
#include "ui/IClipboardPopupHost.h"

#include <nlohmann/json.hpp>
#include <windows.h>
#include <atomic>
#include <cstdint>
#include <filesystem>
#include <functional>
#include <mutex>
#include <string>
#include <unordered_set>
#include <vector>

namespace tools3000::ui {

class SlintClipboardWindow final : public IClipboardPopupHost {
public:
    static SlintClipboardWindow& instance();

    /// 过渡兼容探测：检查 `Tools3000_GpuiHost.exe` 是否可用（不触发进程启动）
    static bool isDllAvailable();
    static std::filesystem::path resolveDllPath();

    /// 按硬件三维画像（内存 × 磁盘介质 × OS）预约剪贴板开机错峰低优预热（剪贴板关闭时 0 触盘 0 拉起）
    void scheduleStartupWarmupIfEnabled();

    /// 立即取消待执行/在途开机预热（关闭剪贴板功能开关或停机退出时调用）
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

    /// 获取 GPUI 剪贴板角色遥测快照 JSON（读取缓存，零 IPC 阻塞）
    std::string getDiagnosticsJson() const;

    /// 解耦回调：宿主由 main.cpp 接线至截图标注插件（零跨插件 include 依赖）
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
        PreviewOnly = 0,  ///< 第 1 阶段（15~45s）：仅清 4K 预览大图与详情，保留列表缩略图
        TrimThumbs = 1,   ///< 第 2 阶段（3~30min）：按 HDD/RAM 分级收缩缩略图至热点配额
        PurgeWindow = 2,  ///< 第 3 阶段（仅 SSD 长闲置或低内存触发）：释放轻窗口壳与 GPU 表面
        LowMemory = 3     ///< 内核低内存告警兜底：隐藏态清全缓存并释放壳
    };

    bool sendHostCmd(const std::string& method, const nlohmann::json& payload = nlohmann::json::object()) const;
    bool ensureRuntimeLoadedSync();
    void beginAsyncRuntimeLoad(bool lowPriorityIo);
    void onHostReadyOnMainThread();
    void completeShowOnMainThread();
    void joinAsyncLoadThread() noexcept;
    void prefetchRuntimeAssetsToOsCache(const std::atomic<bool>& cancelled) const noexcept;
    tools3000::core::DiskAwarePopupPolicy resolveActivePolicy() const noexcept;
    void registerHostListeners();
    void unregisterHostListeners();
    void registerEventPushers();
    void unregisterEventPushers();
    void pushBootstrapConfigNow();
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

    void pinItemToScreenAt(uint64_t id, bool autoOcr, bool autoTranslate, const POINT* dropCenter);
    void handleHostEventOnMainThread(
        const std::string& action,
        const nlohmann::json& msg,
        uint64_t actionHoverGen = 0);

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

    bool m_runtimeInitialized = false;
    bool m_hostListenersRegistered = false;
    bool m_eventPusherRegistered = false;
    std::atomic<RuntimeLoadState> m_loadState{RuntimeLoadState::Unloaded};
    std::atomic<bool> m_pendingShowAfterLoad{false};
    tools3000::core::ReapableThreadSlot m_loadThread;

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

    mutable std::mutex m_diagMutex;
    std::string m_lastDiagnosticsJson = "{}";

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

#pragma once
#include <windows.h>
#include <wrl/client.h>
#include <string>
#include <atomic>
#include <condition_variable>
#include <cstdint>
#include <filesystem>
#include <mutex>
#include <thread>
#include <vector>
#include "ui/WebViewEnvironmentManager.h"
#include "ui/WebViewSuspend.h"
#include "ui/QuickLookPreviewHost.h"

struct ICoreWebView2;
struct ICoreWebView2Controller;
struct ICoreWebView2Environment;
struct ICoreWebView2WebResourceRequestedEventArgs;

namespace tools3000::ui {

class QuickLookWindow {
public:
    static QuickLookWindow& instance();

    void show(const std::wstring& filePath, HINSTANCE hInstance = nullptr);
    void previewFile(const std::wstring& filePath);
    void notifyFrontendReady();
    void requestFallbackMediaAsync(const std::wstring& filePath, const std::string& mediaKind);
    void stepSiblingAsync(int delta);
    void fitWindowForContent(const std::string& fileType, int contentPixelW, int contentPixelH, bool isFallbackCard = false);
    bool toggleMaximize();
    bool togglePin();
    void setOfficeNativeViewMode(bool enabled);
    void updateNativePreviewViewport(int clientLeft, int clientTop, int clientRight, int clientBottom);
    void hide();
    bool isVisible() const;
    bool isForegroundActive() const noexcept;
    void destroy();

    std::wstring currentFilePath() const { return m_currentFilePath; }
    HWND getHwnd() const { return m_hwnd; }
    bool isWebViewReady() const noexcept { return m_webViewReady.load(std::memory_order_acquire); }
    bool isPdfPreviewActive() const noexcept { return m_currentIsPdfPreview.load(std::memory_order_acquire); }
    bool isPinned() const noexcept { return m_pinned.load(std::memory_order_acquire); }

private:
    QuickLookWindow() = default;
    ~QuickLookWindow();

    bool createWindow(HINSTANCE hInstance);
    void initializeWebView2();
    void updatePlacement();
    void updatePlacementForType(std::string_view fileType, int contentPixelW = 0, int contentPixelH = 0, bool isFallbackCard = false, bool keepCenter = false);
    void notifyWindowStateToFrontend(bool nativePreviewFailed = false);
    void syncNativePreviewHostGeometry();
    void stopNativePreviewHost(bool notifyFallback = false);
    void startNativePreviewHostForCurrentFile();
    std::string bindActiveMediaUrl(const std::wstring& filePath, uintmax_t sizeBytes, int faceIndex = -1);
    std::string bindActiveHtmlUrl(const std::wstring& filePath);
    void clearActiveMediaBinding();
    void handleMediaResourceRequested(ICoreWebView2WebResourceRequestedEventArgs* args);
    void ensureAsyncWorkerStarted();
    void shutdownAsyncWorker();
    void asyncWorkerLoop(std::stop_token st);
    void ensureEnvironmentLostListener();
    void unregisterEnvironmentLostListener();
    void resetZombieWebView(bool invalidateSharedEnv, bool reinitIfVisible, const char* reason);
    bool tryResumeWebViewOrRecover(const char* trigger);
    void requestSuspendWebViewOrRecover(const char* trigger);

    static LRESULT CALLBACK windowProc(HWND hwnd, UINT uMsg, WPARAM wParam, LPARAM lParam);

    // 三段式内存生命周期：
    // - 隐藏后 15s 热保活宽限期（连续按空格快速翻阅多个文件 0ms 瞬开零缺页，不立刻 TrySuspend/trimWorkingSet）；
    // - 15s 软冻结（put_IsVisible(FALSE) + TrySuspend + 延迟静默工作集修剪）；
    // - 90s 冷销毁（彻底释放 QuickLook WebView2 渲染进程与后台异步线程）。
    static constexpr UINT_PTR IDT_IDLE_DESTROY = 1002;
    static constexpr UINT_PTR IDT_DEFERRED_SUSPEND = 1003;
    static constexpr UINT_PTR IDT_PREVIEW_HOST_POLL = 1004;
    static constexpr UINT DEFERRED_SUSPEND_DELAY_MS = 15000;
    static constexpr UINT IDLE_DESTROY_TIMEOUT_MS = 90000;
    static constexpr UINT PREVIEW_HOST_POLL_INTERVAL_MS = 250;

    HWND m_hwnd = nullptr;
    Microsoft::WRL::ComPtr<ICoreWebView2Environment> m_environment;
    Microsoft::WRL::ComPtr<ICoreWebView2Controller> m_controller;
    Microsoft::WRL::ComPtr<ICoreWebView2> m_webView;
    WebViewEnvironmentManager::SurfaceLease m_envLease;
    WebViewSuspendController m_suspendController;

    static constexpr uint64_t AutoRebuildWindowMs = 30000;
    static constexpr uint32_t MaxAutoRebuildsPerWindow = 2;

    std::atomic<bool> m_visible{false};
    std::atomic<bool> m_pinned{false};
    std::atomic<bool> m_currentIsPdfPreview{false};
    std::atomic<bool> m_webViewReady{false};
    bool m_webViewInitializing = false;
    bool m_frontendReady = false;
    bool m_resettingWebView = false;
    bool m_userResizedInSession = false;
    bool m_nativeOfficeModeEnabled = false;
    bool m_nativeOfficeAvailableForCurrent = false;
    std::wstring m_currentNativePreviewClsid;
    RECT m_nativeViewportClientRect{0, 60, 860, 580};
    bool m_hasNativeViewportRect = false;
    QuickLookPreviewHostClient m_nativePreviewHost;
    uint64_t m_envLostListenerId = 0;
    uint64_t m_autoRebuildWindowStartTick = 0;
    uint32_t m_autoRebuildCount = 0;
    uint64_t m_showTimeTick{0};
    uint64_t m_mediaUrlRevision{0};
    std::atomic<uint64_t> m_generation{0};
    std::atomic<uint64_t> m_previewRequestId{0};
    std::wstring m_currentFilePath;
    std::wstring m_pendingFilePath;
    std::wstring m_lastDispatchedPath;
    uint64_t m_lastDispatchedGen = 0;

    std::mutex m_mediaBindingMutex;
    std::wstring m_activeMediaPath;
    std::string m_activeMediaToken;
    std::wstring m_activeHtmlRootPath;
    std::string m_activeHtmlToken;

    std::mutex m_explorerOrderMutex;
    HWND m_sourceExplorerHwnd = nullptr;
    HWND m_cachedExplorerHwnd = nullptr;
    uint64_t m_cachedExplorerGen = 0;
    uint64_t m_cachedExplorerTick = 0;
    std::vector<std::wstring> m_cachedExplorerOrderedPaths;

    std::mutex m_asyncMutex;
    std::condition_variable_any m_asyncCv;
    std::wstring m_asyncPreviewPath;
    uint64_t m_asyncPreviewReqId = 0;
    uint64_t m_asyncPreviewGen = 0;
    bool m_asyncDeepDecode = false;
    bool m_hasAsyncPreviewTask = false;
    std::wstring m_asyncFallbackPath;
    std::string m_asyncFallbackKind;
    uint64_t m_asyncFallbackReqId = 0;
    uint64_t m_asyncFallbackGen = 0;
    bool m_hasAsyncFallbackTask = false;
    std::wstring m_asyncStepBase;
    int m_asyncStepDelta = 0;
    uint64_t m_asyncStepGen = 0;
    bool m_hasAsyncStepTask = false;
    std::jthread m_asyncWorker;
};

} // namespace tools3000::ui

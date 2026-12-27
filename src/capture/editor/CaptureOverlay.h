#pragma once
#ifndef TOOLS3000_CAPTURE_CAPTUREOVERLAY_H
#define TOOLS3000_CAPTURE_CAPTUREOVERLAY_H

#include "capture/core/ScreenCapture.h"
#include "capture/editor/ScrollCapture.h"
#include "capture/core/CaptureState.h"
#include "capture/core/CaptureMultiMonitorPolicy.h"
#include "capture/editor/CaptureRenderer.h"
#include "capture/editor/CaptureInput.h"
#include <windows.h>
#include <atomic>
#include <memory>
#include <vector>

namespace tools3000::capture {

class CaptureOverlay {
public:
    static CaptureOverlay& instance();

    using EditPinnedMarkupCallback = std::function<void(
        bool accepted,
        const cv::Mat& newCleanBaseImage,
        const cv::Mat& compositedImage,
        std::vector<MarkupElement> updatedElements)>;

    bool initialize(HINSTANCE hInstance);
    void shutdown();
    void startSelection(
        const CaptureOptions& options,
        OverlayMode mode = OverlayMode::Screenshot,
        RecordScopeMode initialRecordScope = RecordScopeMode::Region);
    /// 启动已有贴图的二次标注编辑
    void startEditPinned(const cv::Mat& image, const CaptureRegion& region,
                         std::function<void(const cv::Mat& newImage)> onFinished);
    /// 启动已有贴图的 1:1 原始像素空间无损矢量二次标注编辑
    void startEditPinnedMarkup(const cv::Mat& cleanBaseImage,
                               const std::vector<MarkupElement>& existingElements,
                               const CaptureRegion& pinScreenRect,
                               EditPinnedMarkupCallback onFinished);
    bool isEditingPinned() const noexcept {
        return static_cast<bool>(m_editPinnedCallback) ||
               static_cast<bool>(m_editPinnedMarkupCallback) ||
               m_editSidecarStandalone;
    }
    /// 获取最近一次贴图二次标注确认时的最终屏幕几何（含 Alt+拖移与局部裁切）
    CaptureRegion lastEditPinnedScreenRect() const noexcept { return m_lastEditPinnedScreenRect; }
    /// 启动长截图首尾无损裁切与全功能后置精修工作台（单一事实源 SSOT 复用标准截图全量工具链）
    bool startEditLongImage(
        const cv::Mat& stitchedImage,
        int frameCount,
        std::function<void(const cv::Mat& finalImage, ScrollFinishAction action, int frameCount)> onFinished);
    /// 从截图历史一键再次拉起全功能标注编辑器（支持标注后正常复制、保存、快速保存或贴图）
    bool startEditHistoryImage(
        const cv::Mat& image,
        const CaptureRegion& region,
        const std::string& sourceApp = "",
        const std::string& windowTitle = "");
    /// 统一非破坏性 Sidecar 再编辑入口（自动探测矢量图层，普通尺寸走透明非模态编辑器，超单屏自动切长画布）
    bool startEditImageWithSidecar(
        const cv::Mat& image,
        const std::string& sourceApp = "",
        const std::string& windowTitle = "");
    bool startEditImageFileWithSidecar(
        const std::wstring& imagePath,
        const std::string& sourceApp = "",
        const std::string& windowTitle = "");
    bool isLongImageEditing() const noexcept { return m_state.isLongImageMode(); }
    void cancel();
    void reloadThemeColors() { m_renderer.applyThemeColors(); m_renderer.invalidate(); }

    void setCallback(SelectionCallback callback) { m_state.callback = std::move(callback); }
    void setClosedCallback(std::function<void()> callback) { m_closedCallback = std::move(callback); }
    void setRecordCallback(RecordSelectionCallback callback) { m_state.recordCallback = std::move(callback); }
    void setOcrCallback(std::function<void(const CaptureRegion& region, const cv::Mat& cropped)> callback) { m_state.ocrCallback = std::move(callback); }
    void setTranslateCallback(std::function<void(const CaptureRegion& region, const cv::Mat& cropped)> callback) { m_state.translateCallback = std::move(callback); }

    OverlayState state() const { return m_state.state.load(); }
    OverlayMode mode() const { return m_state.overlayMode(); }
    bool isOverlayVisible() const { return m_hwnd && IsWindow(m_hwnd) && IsWindowVisible(m_hwnd); }
    void setShortcutHintsEnabled(bool enabled);
    void confirmCurrentSelection(CaptureCompletion completion = {CaptureCompletionAction::Default}) {
        confirmSelection(std::move(completion));
    }

private:
    CaptureOverlay() = default;
    ~CaptureOverlay() = default;
    CaptureOverlay(const CaptureOverlay&) = delete;
    CaptureOverlay& operator=(const CaptureOverlay&) = delete;

    bool createOverlayWindow(HINSTANCE hInstance, const RECT* customBounds = nullptr, bool layeredPerPixelAlpha = false);
    void destroyAllOverlayWindows() noexcept;
    void showOrHideSecondaryWindows(bool show) noexcept;
    void syncSecondaryWindowsTopmost() noexcept;
    const CaptureMonitorViewportSpec* findViewportSpecByHwnd(HWND hwnd) const noexcept;
    bool isOwnedOverlayHwnd(HWND hwnd) const noexcept;
    void resetTransientOverlayState(OverlayMode targetMode = OverlayMode::Screenshot);
    void refreshMonitorCanvasRects();
    void loadUserMarkupPreferences(bool preserveSavedOutputFrame);
    static LRESULT CALLBACK staticWndProc(HWND hwnd, UINT msg, WPARAM wParam, LPARAM lParam);
    static bool isWindowedFullscreenForeground(HWND fgHwnd, HWND selfHwnd) noexcept;
    void syncNonRudeWindowProp() noexcept;
    void restoreFullscreenForeground(HWND prevFg, bool wasFullscreen) noexcept;
    bool claimOverlayForeground(bool allowShellDismissBoost) noexcept;
    void presentAndActivateOverlay(const RECT& bounds, bool refreshMonitors, const std::function<void()>& updateHints);
    void stopFocusRetryTimer() noexcept;

    HWND m_hwnd = nullptr;
    std::vector<HWND> m_secondaryHwnds;
    std::vector<std::pair<HWND, CaptureMonitorViewportSpec>> m_viewportBindings;
    CaptureMultiMonitorPlan m_monitorPlan;
    HWND m_prevForegroundHwnd = nullptr;
    bool m_prevForegroundWasFullscreen = false;
    int m_focusRetryCount = 0;
    bool m_shellDismissEscapeSent = false;
    uint64_t m_suppressSyntheticEscUntilTick = 0;
    HINSTANCE m_hInstance = nullptr;

    CaptureState m_state;
    CaptureRenderer m_renderer;
    CaptureInput m_input;
    std::function<void()> m_closedCallback;
    std::function<void(const cv::Mat& newImage)> m_editPinnedCallback;
    EditPinnedMarkupCallback m_editPinnedMarkupCallback;
    bool m_editSidecarStandalone = false;
    cv::Mat m_editPinnedOriginalCleanBase;
    cv::Rect m_editPinnedInitialRect{};
    CaptureRegion m_lastEditPinnedScreenRect{};
    std::function<void(const cv::Mat& finalImage, ScrollFinishAction action, int frameCount)> m_editLongImageCallback;
    std::shared_ptr<FrozenSurfaceLease> m_frozenSurface;
    std::shared_ptr<std::atomic<bool>> m_overlayAlive = std::make_shared<std::atomic<bool>>(true);
    bool m_inputIsolationActive = false;

    void setOverlayInputIsolation(bool active);
    void syncCaptureTextEditingBridge(bool active);
    void restoreFocusToActiveTextEditor();
    void realCancel();
    void cleanupAfterDelivery(bool trimMemory = true);
    void confirmSelection(CaptureCompletion completion = {});
    bool freezeScreen();
    void releaseFrozenSurface();
};

} // namespace tools3000::capture
#endif // TOOLS3000_CAPTURE_CAPTUREOVERLAY_H

#pragma once
#ifndef TOOLS3000_CAPTURE_CAPTUREINPUT_H
#define TOOLS3000_CAPTURE_CAPTUREINPUT_H

#include "capture/core/CaptureState.h"
#include "capture/editor/CaptureRenderer.h"
#include "capture/core/WindowElementDetector.h"
#include "capture/core/CaptureDetectionMotion.h"
#include "core/utils/WindowImeGuard.h"
#include <windows.h>
#include <atomic>
#include <condition_variable>
#include <cstdint>
#include <functional>
#include <mutex>
#include <optional>
#include <thread>

namespace tools3000::capture {

enum class ScrollMode;

/// 单一惰性复用串行工作线程：收敛选区自动 QR 扫描与文字批注 OCR 至唯一后台线程，
/// 支持按原子代号实时取消在途任务、最新任务覆盖旧挂起任务，彻底杜绝并发撞击 OpenCV 扩张 ConcRT 代理池。
class SelectionAsyncSerialWorker final {
public:
    using CancelPredicate = std::function<bool()>;
    using QrTaskFn = std::function<void(const CancelPredicate&)>;
    using OcrTaskFn = std::function<void(const CancelPredicate&)>;

    SelectionAsyncSerialWorker() = default;
    ~SelectionAsyncSerialWorker() { shutdown(); }

    SelectionAsyncSerialWorker(const SelectionAsyncSerialWorker&) = delete;
    SelectionAsyncSerialWorker& operator=(const SelectionAsyncSerialWorker&) = delete;

    bool hasStartedWorker() const noexcept {
        return m_workerStarted.load(std::memory_order_acquire);
    }

    uint64_t qrGeneration() const noexcept {
        return m_qrGen.load(std::memory_order_acquire);
    }

    uint64_t ocrGeneration() const noexcept {
        return m_ocrGen.load(std::memory_order_acquire);
    }

    uint64_t cancelQr() noexcept {
        std::lock_guard<std::mutex> lock(m_mutex);
        m_pendingQr.reset();
        return m_qrGen.fetch_add(1, std::memory_order_acq_rel) + 1;
    }

    uint64_t cancelOcr() noexcept {
        std::lock_guard<std::mutex> lock(m_mutex);
        m_pendingOcr.reset();
        return m_ocrGen.fetch_add(1, std::memory_order_acq_rel) + 1;
    }

    uint64_t submitQr(QrTaskFn task) {
        if (!task) return cancelQr();
        uint64_t gen = 0;
        {
            std::lock_guard<std::mutex> lock(m_mutex);
            if (m_stopping.load(std::memory_order_acquire)) {
                return m_qrGen.load(std::memory_order_acquire);
            }
            gen = m_qrGen.fetch_add(1, std::memory_order_acq_rel) + 1;
            m_pendingQr = PendingQr{gen, std::move(task)};
            ensureWorkerStartedLocked();
        }
        m_cv.notify_one();
        return gen;
    }

    uint64_t submitOcr(OcrTaskFn task) {
        if (!task) return cancelOcr();
        uint64_t gen = 0;
        {
            std::lock_guard<std::mutex> lock(m_mutex);
            if (m_stopping.load(std::memory_order_acquire)) {
                return m_ocrGen.load(std::memory_order_acquire);
            }
            gen = m_ocrGen.fetch_add(1, std::memory_order_acq_rel) + 1;
            m_pendingOcr = PendingOcr{gen, std::move(task)};
            ensureWorkerStartedLocked();
        }
        m_cv.notify_one();
        return gen;
    }

    void shutdown() noexcept {
        std::thread workerToJoin;
        {
            std::lock_guard<std::mutex> lock(m_mutex);
            m_stopping.store(true, std::memory_order_release);
            m_qrGen.fetch_add(1, std::memory_order_acq_rel);
            m_ocrGen.fetch_add(1, std::memory_order_acq_rel);
            m_pendingQr.reset();
            m_pendingOcr.reset();
            if (m_workerThread.joinable()) {
                workerToJoin = std::move(m_workerThread);
            }
        }
        m_cv.notify_all();
        if (workerToJoin.joinable()) {
            try {
                workerToJoin.join();
            } catch (...) {
            }
        }
        m_workerStarted.store(false, std::memory_order_release);
    }

private:
    struct PendingQr {
        uint64_t gen = 0;
        QrTaskFn fn;
    };
    struct PendingOcr {
        uint64_t gen = 0;
        OcrTaskFn fn;
    };

    void ensureWorkerStartedLocked() {
        if (m_workerThread.joinable()) return;
        m_workerThread = std::thread(&SelectionAsyncSerialWorker::workerLoop, this);
        m_workerStarted.store(true, std::memory_order_release);
    }

    void workerLoop() {
        for (;;) {
            std::optional<PendingOcr> ocrTask;
            std::optional<PendingQr> qrTask;
            {
                std::unique_lock<std::mutex> lock(m_mutex);
                m_cv.wait(lock, [this]() {
                    return m_stopping.load(std::memory_order_acquire) ||
                           m_pendingOcr.has_value() ||
                           m_pendingQr.has_value();
                });
                if (m_stopping.load(std::memory_order_acquire)) {
                    break;
                }
                if (m_pendingOcr.has_value()) {
                    ocrTask = std::move(m_pendingOcr);
                    m_pendingOcr.reset();
                } else if (m_pendingQr.has_value()) {
                    qrTask = std::move(m_pendingQr);
                    m_pendingQr.reset();
                }
            }

            if (ocrTask && ocrTask->fn) {
                const uint64_t expectedGen = ocrTask->gen;
                CancelPredicate isCancelled = [this, expectedGen]() noexcept {
                    return m_stopping.load(std::memory_order_acquire) ||
                           m_ocrGen.load(std::memory_order_acquire) != expectedGen;
                };
                if (!isCancelled()) {
                    try {
                        ocrTask->fn(isCancelled);
                    } catch (...) {
                    }
                }
            } else if (qrTask && qrTask->fn) {
                const uint64_t expectedGen = qrTask->gen;
                CancelPredicate isCancelled = [this, expectedGen]() noexcept {
                    return m_stopping.load(std::memory_order_acquire) ||
                           m_qrGen.load(std::memory_order_acquire) != expectedGen;
                };
                if (!isCancelled()) {
                    try {
                        qrTask->fn(isCancelled);
                    } catch (...) {
                    }
                }
            }
        }
    }

    mutable std::mutex m_mutex;
    std::condition_variable m_cv;
    std::thread m_workerThread;
    std::atomic<bool> m_workerStarted{false};
    std::atomic<bool> m_stopping{false};
    std::atomic<uint64_t> m_qrGen{0};
    std::atomic<uint64_t> m_ocrGen{0};
    std::optional<PendingQr> m_pendingQr;
    std::optional<PendingOcr> m_pendingOcr;
};

class CaptureInput {
public:
    static constexpr UINT kSelectionQrDebounceMs = 200u;

    /// 纯策略函数：判定防抖定时器到期后是否仍允许派发选区自动 QR 扫描
    static constexpr bool shouldDispatchSelectionQrAfterDebounce(
        bool hasPending,
        bool overlayActive,
        bool isRecordRegion,
        bool dragging,
        bool adjustingSelection) noexcept {
        return hasPending && overlayActive && !isRecordRegion && !dragging && !adjustingSelection;
    }

    CaptureInput() = default;
    ~CaptureInput();
    void initialize(HWND hwnd, CaptureState& state, CaptureRenderer& renderer,
                    std::function<void()> cancelCb,
                    std::function<void(CaptureCompletion)> confirmCb);
    void beginDetectionSession(int originX, int originY, int width, int height, const cv::Mat* frozenScreen,
                               const std::vector<HWND>& extraExcludeOverlayHwnds = {});
    void endDetectionSession();
    void updateWindowDetectionAtCursor(HWND hwnd, POINT screenPt, bool allowAsyncRefine);
    LRESULT handleMessage(HWND hwnd, UINT msg, WPARAM wParam, LPARAM lParam);

    /// Invokes the current toolbar item on the overlay UI thread. UI Automation
    /// providers only post this request; they never touch CaptureState directly.
    bool invokeToolbarButton(std::size_t index);

    void openDropdownMenu(DropdownType type, const D2D1_RECT_F& anchorRect);
    void commitDropdownSelection(DropdownType type, int id);
    void executeToolbarCommand(const ToolbarButton& button, bool pointerClick = false);
    void launchScrollCaptureWithMode(ScrollMode mode, std::optional<bool> startAutoScrollOverride = std::nullopt);
    void updateHoverCursor(POINT point);
    bool applyHistoryRegionSelection(HWND hwnd, bool stepNewer);
    bool applyExplicitRegionSelection(HWND hwnd, const RECT& rawScreenRect, const std::string& labelUtf8 = {});
    void showNoHistoryRegionToast(HWND hwnd);
    bool isTextInputActive() const noexcept;
    void syncImeState(HWND hwnd, bool force = false) noexcept;
    void resetImeState() noexcept;
    bool insertTextIntoActiveTextEditor(HWND hwnd, const std::wstring& rawText);
    void setTextEditingStateChangedCallback(std::function<void(bool)> cb) { m_textEditingChangedCb = std::move(cb); }
    void reapplyDetectionGranularity(HWND hwnd);
    static void ensureCursorVisible();
    static HCURSOR getBeautifulCrosshairCursor(float dpiScale = 1.0f);
    static HCURSOR getCornerRadiusLiveCursor(int cornerIndex = 0, float dpiScale = 1.0f, bool isDragging = false);

private:
    HitArea hitTestSelectionBox(POINT point, int* outCornerIndex = nullptr) const;
    void adjustSelection(HitArea handle, int dx, int dy);
    void adjustSelectionFromSnapshot(const RECT& startRect, HitArea handle, int totalDx, int totalDy);
    void enforceAspectRatioOnCurrentSelection();
    
    ToolbarButton* hitTestToolbar(POINT point);
    void rebuildToolbarButtons(const D2D1_RECT_F& selectionRect);
    void beginToolbarButtonPress(HWND hwnd, const ToolbarButton& button, int buttonIndex,
                                 bool isSubmenu, bool openShapeModeDropdown);
    void completeToolbarButtonPress(HWND hwnd, POINT releasePt);
    void cancelToolbarButtonPress();
    bool applyToolbarInPlaceToggle(bool restoreAll, std::string_view hideCustomId = {});
    void handleToolbarMiddleClick(POINT mpt);
    bool handleToolbarPanelClick(POINT point, bool release);
    void handleToolbarRightClick(HWND hwnd, POINT rpt);
    void pickCustomColor();
    
    void setCurrentTool(MarkupTool tool);
    void toggleOrSetTool(MarkupTool tool);
    void syncShortcutHintContext();
    void stepDetectedWindowHierarchy(HWND hwnd, int delta);
    bool isPointInSelection(POINT point) const;
    cv::Point toMarkupPoint(POINT point) const;
    cv::Point toMarkupPointFromDoc(POINT docPoint) const;
    
    void beginMarkup(POINT point);
    void updateMarkup(POINT point);
    void finishMarkup(POINT point);
    void applyEraserStrokeStep(POINT screenPt);
    void applyExactSelectionDimensions(HWND hwnd, int targetW, int targetH);
    void enterOrStepHistoryRecall(HWND hwnd, int delta);
    void exitHistoryRecallToLive(HWND hwnd);
    void beginSizeInlineEdit(HWND hwnd);
    void commitSizeInlineEdit(HWND hwnd);
    void cancelSizeInlineEdit();
    void finalizeMultiPointLine(bool commit);
    void commitPendingMarkupForDelivery();
    void triggerQuickSave();
    void triggerSaveSelectionAs(HWND hwnd);
    
    void prepareMarkupBase();
    void rebuildMarkupBase();
    void cancelPendingQrScan(HWND hwnd) noexcept;
    void clearSelectionQrState() noexcept;
    void scheduleSelectionQrScan();
    void handleSelectionQrDebounceTimer(HWND hwnd);
    void triggerExplicitQrScan();
    void ensureSelectionOcrForTextMarkup();
    float syncTextElementWrapWidth(MarkupElement& elem) const;
    void ensureActiveTextBoundsAfterEdit(MarkupElement& elem);
    void syncImeCompositionWindow(HWND hwnd) const;
    
    RECT detectWindowUnderCursor(POINT cursorPos);
    std::vector<RECT> detectWindowHierarchy(POINT cursorPos);
    void applyDetectedCandidates(const std::vector<DetectedElementCandidate>& candidates,
                                 bool animate,
                                 HWND hwnd,
                                 bool fastExpansionAnim = false);
    void handleAsyncElementRefined(HWND hwnd);
    void cancelPendingCoarseDetection(HWND hwnd) noexcept;
    void cancelPendingExpansionDwell(HWND hwnd) noexcept;
    void cancelPendingFastSweepProbe(HWND hwnd) noexcept;
    void cancelPendingHoverDebounce(HWND hwnd) noexcept;
    void cancelAllDetectionStabilizers(HWND hwnd) noexcept;
    void scheduleDeferredExpansion(HWND hwnd, const std::vector<DetectedElementCandidate>& candidates,
                                   UINT dwellDelayMs = kExpansionDwellMs);
    void flushPendingCoarseDetection(HWND hwnd, bool requirePointMatch, POINT clientPt);
    void handleCoarseDetectDeferTimer(HWND hwnd);
    void handleExpansionDwellTimer(HWND hwnd);
    void handleFastSweepSettleTimer(HWND hwnd);
    void handleHoverDebounceTimer(HWND hwnd);
    bool shouldHoldForAntiOscillation(HWND topHwnd, POINT screenPt,
                                      const std::vector<DetectedElementCandidate>& candidates,
                                      double nowMs) const noexcept;
    bool isWindowFrameEdgeSnapActiveFor(HWND topHwnd) const noexcept;
    void applyAspectRatioPreset(HWND hwnd, AspectRatioPreset preset, bool showToast = true);
    void swapSelectionOrientation(HWND hwnd);
    void openOrToggleAspectRatioPopup(const D2D1_RECT_F& anchorRect);
    bool handleAspectRatioPopupClick(HWND hwnd, POINT point);
    bool updateAspectRatioPopupHover(POINT point);
    static double steadyClockNowMs() noexcept;
    void triggerHoverExpandableButton(const ToolbarButton& btn, bool openedByHover);
    void updateHoverMenuStateOnMouseMove(HWND hwnd, POINT pt, bool isAnyDragActive);
    void handleHoverMenuTimer(HWND hwnd);
    void cancelHoverMenuTimers(HWND hwnd) noexcept;
    void syncDpiToCurrentSelectionMonitor(HWND hwnd, bool resetToolbarAnchor);
    D2D1_RECT_F currentSelectionRect() const;

    LRESULT handleMouseMessage(HWND hwnd, UINT msg, WPARAM wParam, LPARAM lParam);
    bool handleCollageMessage(HWND hwnd, UINT msg, WPARAM key, LPARAM pos);
    bool updateCollageHoverCursor(POINT point);
    void handleCollageKeyTransition(UINT msg, WPARAM wParam);
    bool collageCtrlPressed(WPARAM flags) const;
    bool tryStartCollageFromPointer(POINT point, WPARAM wParam);
    void startCollage(const POINT* dragOrigin);
    LRESULT handleKeyAndWheelMessage(HWND hwnd, UINT msg, WPARAM wParam, LPARAM lParam);

    HWND m_hwnd = nullptr;
    CaptureState* m_state = nullptr;
    CaptureRenderer* m_renderer = nullptr;
    std::function<void()> m_cancelCb;
    std::function<void(CaptureCompletion)> m_confirmCb;
    WindowElementDetector m_elementDetector;
    HWND m_lastDetectedTopHwnd = nullptr;
    HMONITOR m_lastDpiMonitor = nullptr;
    HMONITOR m_collageCursorMonitor = nullptr;
    HCURSOR m_collageCrosshair = nullptr; // borrowed from the F1 cursor cache
    POINT m_lastDetectScreenPt{INT_MIN, INT_MIN};
    bool m_hasAsyncRefinedActive = false;
    bool m_awaitingCrossWindowFirstAsync = false;
    uint64_t m_pendingAsyncRefineGen = 0;
    std::vector<DetectedElementCandidate> m_pendingCoarseCandidates;
    bool m_hasPendingCoarseCandidates = false;
    std::vector<DetectedElementCandidate> m_pendingExpansionCandidates;
    bool m_hasPendingExpansionCandidates = false;
    double m_expansionDwellStartMs = 0.0;
    UINT m_expansionDwellRequiredMs = kExpansionDwellMs;
    CursorVelocityTracker m_cursorVelocity{};
    DetectionOscillationFilter m_oscillationFilter{};
    bool m_hasPendingFastSweepProbe = false;
    POINT m_pendingFastSweepScreenPt{0, 0};
    bool m_hasPendingHoverDebounce = false;
    POINT m_pendingHoverDebounceScreenPt{0, 0};
    double m_lastHoverProbeMs = 0.0;
    int64_t m_lastHierarchyAnimQpc = 0;

    tools3000::core::WindowImeGuard m_imeGuard;
    std::function<void(bool)> m_textEditingChangedCb;
    bool m_lastNotifiedTextEditing = false;
    bool m_lastTextCaretVisible = true;
    uint32_t m_lastEditedElementId = 0;

    bool m_hasPendingQrScan = false;
    cv::Rect m_pendingQrScanRect{};
    SelectionAsyncSerialWorker m_selectionSerialWorker;
};

} // namespace tools3000::capture
#endif // TOOLS3000_CAPTURE_CAPTUREINPUT_H

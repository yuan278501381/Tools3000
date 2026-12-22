#pragma once
#ifndef TOOLS3000_CAPTURE_CAPTUREINPUT_H
#define TOOLS3000_CAPTURE_CAPTUREINPUT_H

#include "capture/CaptureState.h"
#include "capture/CaptureRenderer.h"
#include "capture/WindowElementDetector.h"
#include "capture/CaptureDetectionMotion.h"
#include "core/utils/WindowImeGuard.h"
#include <windows.h>
#include <functional>
#include <optional>

namespace tools3000::capture {

enum class ScrollMode;

class CaptureInput {
public:
    void initialize(HWND hwnd, CaptureState& state, CaptureRenderer& renderer,
                    std::function<void()> cancelCb,
                    std::function<void(CaptureCompletion)> confirmCb);
    void beginDetectionSession(int originX, int originY, int width, int height, const cv::Mat* frozenScreen);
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
    void clearSelectionQrState() noexcept;
    void scheduleSelectionQrScan();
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
    std::vector<DetectedElementCandidate> m_pendingCoarseCandidates;
    bool m_hasPendingCoarseCandidates = false;
    std::vector<DetectedElementCandidate> m_pendingExpansionCandidates;
    bool m_hasPendingExpansionCandidates = false;
    double m_expansionDwellStartMs = 0.0;
    CursorVelocityTracker m_cursorVelocity{};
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
};

} // namespace tools3000::capture
#endif // TOOLS3000_CAPTURE_CAPTUREINPUT_H

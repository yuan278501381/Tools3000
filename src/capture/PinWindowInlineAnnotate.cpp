// ─────────────────────────────────────────────────────────────────────────────
// PinWindowInlineAnnotate.cpp — 贴图原地非模态二次标注生命周期与输入路由 (Issue #155)
//
// 职责：
//   - 管理贴图进入/退出原地非模态标注模式，支持移出贴图自由操作其他窗口；
//   - 统一承载原地标注模式下的光标解析、鼠标作画/Alt 拖移、键盘快捷键与字符输入路由；
//   - 承接「完整标注」扩展入口（裁剪/聚光灯/放大镜等全屏编辑）。
//
// 版权声明: Copyright (c) 2026 Yy1 (yuan278501381). All rights reserved.
// ─────────────────────────────────────────────────────────────────────────────

#include "capture/PinWindow.h"
#include "capture/CaptureOverlay.h"
#include "capture/PinSessionStore.h"
#include "core/i18n/UiI18n.h"

#include <algorithm>

namespace tools3000::capture {

void PinWindow::enterInlineAnnotation() {
    if (!m_hwnd || !IsWindow(m_hwnd)) return;
    if (m_inlineAnnotator.isActive()) {
        exitInlineAnnotation(/*commit=*/true);
        return;
    }
    if (!m_pinnedSourceText.empty()) {
        editMarkupFullOverlay();
        return;
    }
    ensureImagesMaterialized();
    if (m_sourceImage.empty()) return;
    if (m_folded) {
        toggleFold();
    }
    if (m_cropMode) {
        cancelCropMode();
    }
    if (m_editingTextReplaceIdx >= 0) {
        commitInPlaceTextReplace(true);
    }
    if (!m_selectedBlockIndices.empty()) {
        clearTextSelection();
    }
    m_textSelectionMode = false;
    stopZoomAnimation(true);
    releaseZoomStage();
    if (m_cleanBaseImage.empty() ||
        m_cleanBaseImage.cols != m_origWidth ||
        m_cleanBaseImage.rows != m_origHeight) {
        m_cleanBaseImage = m_sourceImage.clone();
    }
    m_inlineAnnotator.begin(m_markupElements);
    focusWindow();
    syncImeState(true);
    render();
    const bool isZh = tools3000::core::isUiLanguageChinese();
    showTransientHudBadge(
        tools3000::core::trWCstrFor(
            isZh,
            L"原地标注模式 · 鼠标移出可照常操作其他窗口 · Alt+拖移贴图",
            L"Inline Annotate · Work freely outside pin · Alt+Drag to move pin"),
        2400);
}

void PinWindow::exitInlineAnnotation(bool commit) {
    if (!m_inlineAnnotator.isActive()) return;
    if (commit) {
        m_inlineAnnotator.finishCommit(m_markupElements);
        recompositeMarkupPreservingOcr();
        ++m_sessionContentRevision;
        PinSessionStore::instance().scheduleSave();
    } else {
        m_markupElements = m_inlineAnnotator.cancelAndRestoreSnapshot();
        recompositeMarkupPreservingOcr();
    }
    syncImeState(true);
    render();
}

void PinWindow::applyInlineAnnotatorOutcome(const PinInlineMouseOutcome& out, bool wantUndo, bool wantRedo) {
    if (out.openFullOverlay) {
        exitInlineAnnotation(/*commit=*/true);
        editMarkupFullOverlay();
        return;
    }
    if (out.finishAndCommit) {
        exitInlineAnnotation(/*commit=*/true);
        return;
    }
    if (out.finishAndCancel) {
        exitInlineAnnotation(/*commit=*/false);
        return;
    }
    if (wantUndo) {
        (void)undoPinMarkup();
        m_inlineAnnotator.clampSelectionAfterExternalChange(m_markupElements.size());
    } else if (wantRedo) {
        (void)redoPinMarkup();
        m_inlineAnnotator.clampSelectionAfterExternalChange(m_markupElements.size());
    }
    if (out.startCapture && m_hwnd && IsWindow(m_hwnd)) {
        SetCapture(m_hwnd);
    }
    if (out.releaseCapture && m_hwnd && GetCapture() == m_hwnd) {
        ReleaseCapture();
    }
    if (out.syncIme) {
        syncImeState(true);
    }
    if (out.elementsChanged) {
        recompositeMarkupPreservingOcr();
        ++m_sessionContentRevision;
        PinSessionStore::instance().scheduleSave();
    } else if (out.needRedraw) {
        render();
    }
}

void PinWindow::editMarkupFullOverlay() {
    if (!m_hwnd) return;
    ensureImagesMaterialized();
    if (m_sourceImage.empty()) return;
    stopZoomAnimation(true);
    releaseZoomStage();

    RECT rc{};
    GetWindowRect(m_hwnd, &rc);
    CaptureRegion reg{rc.left, rc.top, rc.right - rc.left, rc.bottom - rc.top};

    const cv::Mat baseForEdit = (!m_cleanBaseImage.empty() &&
                                 m_cleanBaseImage.cols == m_origWidth &&
                                 m_cleanBaseImage.rows == m_origHeight)
        ? m_cleanBaseImage
        : m_sourceImage;

    ShowWindow(m_hwnd, SW_HIDE);
    std::weak_ptr<PinWindow> weakSelf = shared_from_this();
    CaptureOverlay::instance().startEditPinnedMarkup(
        baseForEdit,
        m_markupElements,
        reg,
        [weakSelf](bool accepted,
                   const cv::Mat& newCleanBase,
                   const cv::Mat& compositedImage,
                   std::vector<MarkupElement> updatedElements) {
            if (auto self = weakSelf.lock()) {
                if (accepted && !newCleanBase.empty()) {
                    self->applyEditedMarkup(newCleanBase, updatedElements, compositedImage);
                    ++self->m_sessionContentRevision;
                    PinSessionStore::instance().scheduleSave();
                }
                if (self->m_hwnd && IsWindow(self->m_hwnd)) {
                    ShowWindow(self->m_hwnd, SW_SHOW);
                    self->focusWindow();
                }
            }
        });
}

void PinWindow::pushInlineUndoSnapshot(std::vector<MarkupElement>&& beforeCopy) {
    m_pinUndoStack.push_back(std::move(beforeCopy));
    if (m_pinUndoStack.size() > MarkupEngine::kMaxUndoSteps) {
        m_pinUndoStack.pop_front();
    }
    m_pinRedoStack.clear();
}

bool PinWindow::handleInlineAnnotateToolbarCommand(int btnId) {
    if (!m_inlineAnnotator.isActive() || btnId < PinInlineCmd::kBase) {
        return false;
    }
    std::vector<MarkupElement> beforeCopy = m_markupElements;
    bool wantUndo = false;
    bool wantRedo = false;
    const auto out = m_inlineAnnotator.executeToolbarCommand(btnId, m_markupElements, wantUndo, wantRedo);
    if (out.pushUndoBeforeChange) {
        pushInlineUndoSnapshot(std::move(beforeCopy));
    }
    applyInlineAnnotatorOutcome(out, wantUndo, wantRedo);
    return true;
}

bool PinWindow::handleInlineAnnotateSetCursor(bool hoverAnyBtn) {
    if (!m_inlineAnnotator.isActive() || hoverAnyBtn) {
        return false;
    }
    const bool altDown = (GetKeyState(VK_MENU) & 0x8000) != 0;
    if (altDown || m_isDragging || m_inlineAnnotator.currentTool() == PinInlineTool::SelectMove) {
        SetCursor(LoadCursor(nullptr, IDC_SIZEALL));
    } else if (m_inlineAnnotator.currentTool() == PinInlineTool::Text) {
        SetCursor(LoadCursor(nullptr, IDC_IBEAM));
    } else {
        SetCursor(LoadCursor(nullptr, IDC_CROSS));
    }
    return true;
}

bool PinWindow::handleInlineAnnotateMouseDown(HWND hwnd, int clickX, int clickY) {
    if (!m_inlineAnnotator.isActive() || m_folded) {
        return false;
    }
    RECT cr{};
    GetClientRect(hwnd, &cr);
    const int cw = (std::max)(1, static_cast<int>(cr.right - cr.left));
    const int ch = (std::max)(1, static_cast<int>(cr.bottom - cr.top));
    const bool altHeld = (GetKeyState(VK_MENU) & 0x8000) != 0;
    const bool shiftHeld = (GetKeyState(VK_SHIFT) & 0x8000) != 0;
    std::vector<MarkupElement> beforeCopy = m_markupElements;
    const auto out = m_inlineAnnotator.handleMouseDown(
        {clickX, clickY}, cw, ch, m_origWidth, m_origHeight,
        altHeld, shiftHeld, m_markupElements);
    if (out.pushUndoBeforeChange) {
        pushInlineUndoSnapshot(std::move(beforeCopy));
    }
    if (out.allowPinWindowDrag) {
        m_isDragging = true;
        m_dragThresholdExceeded = true;
        SetCapture(hwnd);
        if (out.elementsChanged || out.needRedraw) {
            applyInlineAnnotatorOutcome(out, false, false);
        }
        return true;
    }
    if (out.handled) {
        applyInlineAnnotatorOutcome(out, false, false);
        return true;
    }
    return false;
}

bool PinWindow::handleInlineAnnotateChar(wchar_t ch) {
    if (!m_inlineAnnotator.isEditingText()) {
        return false;
    }
    const auto out = m_inlineAnnotator.handleChar(ch, m_markupElements);
    if (!out.handled) {
        return false;
    }
    applyInlineAnnotatorOutcome(out, false, false);
    return true;
}

bool PinWindow::handleInlineAnnotateKeyDown(WPARAM vk, bool ctrl, bool shift, bool alt, bool& passThroughDefProc) {
    passThroughDefProc = false;
    if (!m_inlineAnnotator.isActive()) {
        return false;
    }
    std::vector<MarkupElement> beforeCopy = m_markupElements;
    bool wantUndo = false;
    bool wantRedo = false;
    const auto out = m_inlineAnnotator.handleKeyDown(
        vk, ctrl, shift, alt, m_markupElements, wantUndo, wantRedo);
    if (out.pushUndoBeforeChange) {
        pushInlineUndoSnapshot(std::move(beforeCopy));
    }
    if (out.handled) {
        applyInlineAnnotatorOutcome(out, wantUndo, wantRedo);
        return true;
    }
    if (m_inlineAnnotator.isEditingText()) {
        passThroughDefProc = true;
        return true;
    }
    return false;
}

bool PinWindow::handleInlineAnnotateMouseMove(HWND hwnd, WPARAM wParam, int x, int y) {
    if (!m_inlineAnnotator.isActive() || !m_inlineAnnotator.isDrawingOrDragging()) {
        return false;
    }
    RECT cr{};
    GetClientRect(hwnd, &cr);
    const int cw = (std::max)(1, static_cast<int>(cr.right - cr.left));
    const int ch = (std::max)(1, static_cast<int>(cr.bottom - cr.top));
    const bool leftDown = (wParam & MK_LBUTTON) != 0;
    const bool shiftHeld = (GetKeyState(VK_SHIFT) & 0x8000) != 0;
    std::vector<MarkupElement> beforeCopy = m_markupElements;
    const auto out = m_inlineAnnotator.handleMouseMove(
        {x, y}, cw, ch, m_origWidth, m_origHeight, leftDown, shiftHeld, m_markupElements);
    if (out.pushUndoBeforeChange) {
        pushInlineUndoSnapshot(std::move(beforeCopy));
    }
    if (!out.handled) {
        return false;
    }
    applyInlineAnnotatorOutcome(out, false, false);
    return true;
}

bool PinWindow::handleInlineAnnotateMouseUp(HWND hwnd, int upX, int upY) {
    if (!m_inlineAnnotator.isActive() || !m_inlineAnnotator.isDrawingOrDragging()) {
        return false;
    }
    RECT cr{};
    GetClientRect(hwnd, &cr);
    const int cw = (std::max)(1, static_cast<int>(cr.right - cr.left));
    const int ch = (std::max)(1, static_cast<int>(cr.bottom - cr.top));
    std::vector<MarkupElement> beforeCopy = m_markupElements;
    const auto out = m_inlineAnnotator.handleMouseUp(
        {upX, upY}, cw, ch, m_origWidth, m_origHeight, m_markupElements);
    if (out.pushUndoBeforeChange) {
        pushInlineUndoSnapshot(std::move(beforeCopy));
    }
    if (!out.handled) {
        return false;
    }
    applyInlineAnnotatorOutcome(out, false, false);
    return true;
}

} // namespace tools3000::capture

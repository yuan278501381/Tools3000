// ─────────────────────────────────────────────────────────────────────────────
// PinWindowInlineAnnotate.cpp — 贴图非模态二次标注入口 (Issue #155)
//
// 职责：
//   - 统一由贴图「编辑标注」入口直通 CaptureOverlay::startEditPinnedMarkup 的透明非模态分层模式；
//   - 100% 复用 F1 截屏全量 24 工具栏、样式微面板、字体下拉、自定义面板与 MarkupEngine（零再造轮子）；
//   - 零全屏暗幕、不冻结桌面、透明区域操作系统原生穿透，Alt+拖移/裁切后自动回写贴图最新位置与矢量标注。
//
// 版权声明: Copyright (c) 2026 Yy1 (yuan278501381). All rights reserved.
// ─────────────────────────────────────────────────────────────────────────────

#include "capture/pin/PinWindow.h"
#include "capture/core/PinEditorBridge.h"
#include "capture/pin/PinBorderChromeWindow.h"
#include "capture/pin/PinFloatingBarWindow.h"
#include "capture/pin/PinNoteCaptionWindow.h"
#include "capture/pin/PinNotePopup.h"
#include "capture/pin/PinSessionStore.h"

namespace tools3000::capture {

void PinWindow::editMarkup() {
    if (!m_hwnd || !IsWindow(m_hwnd)) return;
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

    RECT rc{};
    GetWindowRect(m_hwnd, &rc);
    CaptureRegion reg{rc.left, rc.top, rc.right - rc.left, rc.bottom - rc.top};

    const cv::Mat baseForEdit = (!m_cleanBaseImage.empty() &&
                                 m_cleanBaseImage.cols == m_origWidth &&
                                 m_cleanBaseImage.rows == m_origHeight)
        ? m_cleanBaseImage
        : m_sourceImage;

    if (PinNotePopup::instance().isOwnedBy(m_hwnd)) {
        PinNotePopup::instance().close(false);
    }
    PinFloatingBarWindow::instance().hideIfOwnedBy(m_hwnd);
    PinNoteCaptionWindow::instance().hideIfOwnedBy(m_hwnd);
    PinBorderChromeWindow::instance().hideIfOwnedBy(m_hwnd);
    ShowWindow(m_hwnd, SW_HIDE);

    std::weak_ptr<PinWindow> weakSelf = shared_from_this();
    PinEditorBridge::startEditPinnedMarkup(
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
                    const CaptureRegion finalReg = PinEditorBridge::lastEditPinnedScreenRect();
                    if (finalReg.width > 0 && finalReg.height > 0 &&
                        self->m_hwnd && IsWindow(self->m_hwnd)) {
                        RECT curRc{};
                        GetWindowRect(self->m_hwnd, &curRc);
                        const int curW = (std::max)(16, static_cast<int>(curRc.right - curRc.left));
                        const int curH = (std::max)(16, static_cast<int>(curRc.bottom - curRc.top));
                        SetWindowPos(
                            self->m_hwnd, HWND_TOPMOST,
                            finalReg.x, finalReg.y, curW, curH,
                            SWP_NOACTIVATE);
                    }
                    ++self->m_sessionContentRevision;
                    PinSessionStore::instance().scheduleSave();
                }
                if (self->m_hwnd && IsWindow(self->m_hwnd)) {
                    ShowWindow(self->m_hwnd, SW_SHOW);
                    self->focusWindow();
                    self->render();
                }
            }
        });
}

} // namespace tools3000::capture

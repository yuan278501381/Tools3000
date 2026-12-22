#pragma once
// ─────────────────────────────────────────────────────────────────────────────
// CaptureHistoryRecallHelper.h — 截图覆盖层「, / . / /」历史回溯活画布引擎 (Issue #437 SSOT)
//
// 职责：
//   1. 将历史截图条目挂载为真实可编辑选区（OverlayState::Selected），100% 复用 F1 工具栏、
//      全套标注工具、8 控点二次裁剪、OCR、原位翻译、扫码、美化外壳、贴图、另存与复制；
//   2. 首次进入自动快照当前冻结桌面，切图无缝清空残影，按 '/'、Esc、右键或点「返回实时截屏」
//      零重捕还原实时桌面；
//   3. 超屏历史大图（如超长滚动截图）自动保持宽高比居中适配预览，未裁未标确认时自动直出
//      100% 无损原始全分辨率图像；
//   4. 选区调整严格夹取在历史图物理边界内，杜绝拖拽出周边无关桌面像素。
//
// 版权声明: Copyright (c) 2026 Yy1 (yuan278501381). All rights reserved.
// ─────────────────────────────────────────────────────────────────────────────

#ifndef TOOLS3000_CAPTURE_CAPTUREHISTORYRECALLHELPER_H
#define TOOLS3000_CAPTURE_CAPTUREHISTORYRECALLHELPER_H

#include "capture/CaptureHistory.h"
#include "capture/CaptureSelectionGeometry.h"
#include "capture/CaptureState.h"
#include "capture/MarkupBaseHelper.h"

#include <opencv2/imgproc.hpp>

#include <algorithm>
#include <cmath>

namespace tools3000::capture::capture_history_recall {

struct HistoryDisplayPlacement {
    cv::Rect roi{0, 0, 0, 0};
    bool isDownscaled = false;
};

/// 纯几何计算：将历史截图条目落位到当前覆盖层画布坐标系中（原位复现优先 -> 工作区 1:1 居中 -> 等比缩放适配）
inline HistoryDisplayPlacement computeHistoryDisplayPlacement(
    int imgW,
    int imgH,
    const CaptureRegion& entryRegion,
    int virtualOriginX,
    int virtualOriginY,
    int canvasW,
    int canvasH,
    const RECT& monitorWorkInCanvas,
    float dpiScale) noexcept {
    HistoryDisplayPlacement out{};
    if (imgW <= 0 || imgH <= 0 || canvasW <= 0 || canvasH <= 0) {
        return out;
    }

    const float scale = std::clamp(dpiScale > 0.0f ? dpiScale : 1.0f, 1.0f, 5.0f);
    const int topBarClearance = static_cast<int>(std::lround(56.0f * scale));
    const int workLeft = std::clamp<int>(monitorWorkInCanvas.left, 0, (std::max)(0, canvasW - 1));
    const int workTop = std::clamp<int>(monitorWorkInCanvas.top, 0, (std::max)(0, canvasH - 1));
    const int workRight = std::clamp<int>(monitorWorkInCanvas.right, workLeft + 1, canvasW);
    const int workBottom = std::clamp<int>(monitorWorkInCanvas.bottom, workTop + 1, canvasH);
    const int workW = (std::max)(1, workRight - workLeft);
    const int workH = (std::max)(1, workBottom - workTop);

    // 1. 若原历史选区完整位于当前虚拟屏画布内且尺寸一致，原位 1:1 无损复现
    const int origCanvasX = entryRegion.x - virtualOriginX;
    const int origCanvasY = entryRegion.y - virtualOriginY;
    const bool fitsInPlace =
        entryRegion.isValid() &&
        entryRegion.width == imgW &&
        entryRegion.height == imgH &&
        origCanvasX >= 0 &&
        origCanvasY >= 0 &&
        origCanvasX + imgW <= canvasW &&
        origCanvasY + imgH <= canvasH;
    if (fitsInPlace) {
        out.roi = cv::Rect(origCanvasX, origCanvasY, imgW, imgH);
        out.isDownscaled = false;
        return out;
    }

    // 2. 若整图尺寸能完整放进当前显示器工作区，居中 1:1 无损展开
    if (imgW <= workW && imgH <= workH) {
        const int availTop = (std::min)(workBottom - imgH, workTop + (imgH + topBarClearance <= workH ? topBarClearance : 0));
        const int cx = std::clamp(workLeft + (workW - imgW) / 2, 0, (std::max)(0, canvasW - imgW));
        const int cy = std::clamp(
            availTop + ((workBottom - availTop) - imgH) / 2,
            0, (std::max)(0, canvasH - imgH));
        out.roi = cv::Rect(cx, cy, imgW, imgH);
        out.isDownscaled = false;
        return out;
    }

    // 3. 超屏大图（如长截图或高分副屏大截图）：保持精确宽高比居中适配预览
    const int availTop = (std::min)(workBottom - 16, workTop + topBarClearance);
    const int availH = (std::max)(32, workBottom - availTop);
    const double maxDispW = (std::max)(32.0, static_cast<double>(workW) * 0.90);
    const double maxDispH = (std::max)(32.0, static_cast<double>(availH) * 0.86);
    const double fitScale = (std::min)(maxDispW / static_cast<double>(imgW),
                                       maxDispH / static_cast<double>(imgH));
    const int dispW = std::clamp(static_cast<int>(std::lround(imgW * fitScale)), 16, canvasW);
    const int dispH = std::clamp(static_cast<int>(std::lround(imgH * fitScale)), 16, canvasH);
    const int cx = std::clamp(workLeft + (workW - dispW) / 2, 0, (std::max)(0, canvasW - dispW));
    const int cy = std::clamp(availTop + (availH - dispH) / 2, 0, (std::max)(0, canvasH - dispH));
    out.roi = cv::Rect(cx, cy, dispW, dispH);
    out.isDownscaled = (dispW != imgW || dispH != imgH);
    return out;
}

/// 将源图像按通道与尺寸安全贴合到目标冻结画布 ROI
inline bool blitHistoryImageOntoCanvas(const cv::Mat& srcImage, cv::Mat& dstCanvas, const cv::Rect& roi) {
    if (srcImage.empty() || dstCanvas.empty()) return false;
    const cv::Rect clipped = roi & cv::Rect(0, 0, dstCanvas.cols, dstCanvas.rows);
    if (clipped.width <= 0 || clipped.height <= 0) return false;
    try {
        cv::Mat prepared = srcImage;
        if (prepared.cols != clipped.width || prepared.rows != clipped.height) {
            cv::resize(prepared, prepared, clipped.size(), 0, 0, cv::INTER_AREA);
        }
        const int targetChannels = dstCanvas.channels();
        if (targetChannels == 4 && prepared.channels() == 3) {
            cv::cvtColor(prepared, prepared, cv::COLOR_BGR2BGRA);
        } else if (targetChannels == 3 && prepared.channels() == 4) {
            cv::cvtColor(prepared, prepared, cv::COLOR_BGRA2BGR);
        } else if (targetChannels == 1 && prepared.channels() != 1) {
            cv::cvtColor(prepared, prepared, cv::COLOR_BGR2GRAY);
        } else if (targetChannels == 4 && prepared.channels() == 1) {
            cv::cvtColor(prepared, prepared, cv::COLOR_GRAY2BGRA);
        } else if (targetChannels == 3 && prepared.channels() == 1) {
            cv::cvtColor(prepared, prepared, cv::COLOR_GRAY2BGR);
        }
        if (prepared.type() != dstCanvas.type()) {
            prepared.convertTo(prepared, dstCanvas.type());
        }
        prepared.copyTo(dstCanvas(clipped));
        return true;
    } catch (const std::exception&) {
        return false;
    }
}

/// 历史回溯模式下的 8 向二次裁剪与框内平移：严格夹取在当前历史图物理边界内，杜绝露底桌面像素
inline RECT clampSelectionAdjustToHistoryBounds(
    const CaptureState& state,
    const RECT& startRect,
    HitArea handle,
    int totalDx,
    int totalDy) noexcept {
    const RECT& b = state.historyRecall.imageBounds;
    const int bw = static_cast<int>(b.right - b.left);
    const int bh = static_cast<int>(b.bottom - b.top);
    if (bw <= 8 || bh <= 8) {
        return startRect;
    }
    const RECT localStart{
        startRect.left - b.left,
        startRect.top - b.top,
        startRect.right - b.left,
        startRect.bottom - b.top
    };
    const RECT localAdj = resolveAdjustedSelectionRect(
        localStart, handle, totalDx, totalDy, state.aspectRatio,
        static_cast<float>(bw), static_cast<float>(bh), 8.0f);
    return RECT{
        localAdj.left + b.left,
        localAdj.top + b.top,
        localAdj.right + b.left,
        localAdj.bottom + b.top
    };
}

/// 超屏等比预览态下，若用户未裁切且未添加标注，直接交付 100% 无损全分辨率历史原图
inline void resolveFullResIfUnedited(
    const CaptureState& state,
    const cv::Rect& targetRect,
    cv::Mat& inOutCropped) {
    if (!state.historyMode || !state.historyRecall.isDownscaled ||
        state.historyRecall.originalImage.empty() || state.markup.elementCount() > 0) {
        return;
    }
    const RECT& b = state.historyRecall.imageBounds;
    const bool unchangedBounds =
        std::abs(targetRect.x - static_cast<int>(b.left)) <= 1 &&
        std::abs(targetRect.y - static_cast<int>(b.top)) <= 1 &&
        std::abs(targetRect.width - static_cast<int>(b.right - b.left)) <= 1 &&
        std::abs(targetRect.height - static_cast<int>(b.bottom - b.top)) <= 1;
    if (unchangedBounds) {
        inOutCropped = state.historyRecall.originalImage.clone();
    }
}

/// 命中测试顶部交互式历史回溯条（-1=未命中按钮, 0=上一张, 1=下一张, 2=返回实时截屏）
inline int hitTestHistoryRecallBarButton(const CaptureState& state, POINT pt) noexcept {
    if (!state.historyMode) return -1;
    const float px = static_cast<float>(pt.x);
    const float py = static_cast<float>(pt.y);
    auto inside = [&](const D2D1_RECT_F& r) noexcept {
        return r.right > r.left && r.bottom > r.top &&
               px >= r.left && px <= r.right && py >= r.top && py <= r.bottom;
    };
    if (inside(state.historyRecall.prevBtnRect)) return 0;
    if (inside(state.historyRecall.nextBtnRect)) return 1;
    if (inside(state.historyRecall.exitBtnRect)) return 2;
    return -1;
}

inline bool isPointInHistoryRecallBar(const CaptureState& state, POINT pt) noexcept {
    if (!state.historyMode) return false;
    const auto& r = state.historyRecall.panelRect;
    const float px = static_cast<float>(pt.x);
    const float py = static_cast<float>(pt.y);
    return r.right > r.left && r.bottom > r.top &&
           px >= r.left && px <= r.right && py >= r.top && py <= r.bottom;
}

/// 将指定索引的历史截图载入当前覆盖层为活画布（OverlayState::Selected）；返回 false 表示无历史可载入
inline bool mountHistoryEntryAsLiveCanvas(
    CaptureState& state,
    HWND hwnd,
    int requestedIndex) {
    const int total = CaptureHistory::instance().count();
    if (total <= 0) {
        return false;
    }
    const int clampedIdx = std::clamp(requestedIndex, 0, total - 1);
    auto entryOpt = CaptureHistory::instance().get(clampedIdx);
    if (!entryOpt || entryOpt->image.empty()) {
        return false;
    }

    int vx = GetSystemMetrics(SM_XVIRTUALSCREEN);
    int vy = GetSystemMetrics(SM_YVIRTUALSCREEN);
    if (hwnd && IsWindow(hwnd)) {
        RECT winRc{};
        if (GetWindowRect(hwnd, &winRc) && winRc.right > winRc.left && winRc.bottom > winRc.top) {
            vx = winRc.left;
            vy = winRc.top;
        }
    }

    // 首次进入历史回溯时快照原始冻结桌面与上下文（保证退出时零重捕瞬间还原）
    if (!state.historyMode) {
        state.historyRecall.savedFrozenScreen = state.frozenScreen.empty()
            ? cv::Mat()
            : state.frozenScreen.clone();
        state.historyRecall.savedOverlayState = state.state.load();
        state.historyRecall.savedDragStart = state.dragStart;
        state.historyRecall.savedDragEnd = state.dragEnd;
        state.historyRecall.savedSourceApp = state.sourceApp;
        state.historyRecall.savedSourceWindowTitle = state.sourceWindowTitle;
    }

    // 每次切换历史条目都先从干净冻结桌面拷贝底布，杜绝上一张历史图残影
    if (!state.historyRecall.savedFrozenScreen.empty()) {
        state.frozenScreen = state.historyRecall.savedFrozenScreen.clone();
    } else if (state.frozenScreen.empty()) {
        const int fallbackW = (std::max)(800, entryOpt->image.cols + 160);
        const int fallbackH = (std::max)(600, entryOpt->image.rows + 160);
        state.frozenScreen = cv::Mat(fallbackH, fallbackW, CV_8UC4, cv::Scalar(24, 26, 32, 255));
    }

    const int canvasW = state.frozenScreen.cols;
    const int canvasH = state.frozenScreen.rows;
    RECT monitorWorkInCanvas{0, 0, canvasW, canvasH};
    POINT cursorScreen{vx + state.currentCursor.x, vy + state.currentCursor.y};
    if (HMONITOR hMon = MonitorFromPoint(cursorScreen, MONITOR_DEFAULTTONEAREST)) {
        MONITORINFO mi{};
        mi.cbSize = sizeof(mi);
        if (GetMonitorInfoW(hMon, &mi)) {
            monitorWorkInCanvas = RECT{
                mi.rcWork.left - vx,
                mi.rcWork.top - vy,
                mi.rcWork.right - vx,
                mi.rcWork.bottom - vy
            };
        }
    }

    const auto placement = computeHistoryDisplayPlacement(
        entryOpt->image.cols, entryOpt->image.rows, entryOpt->region,
        vx, vy, canvasW, canvasH, monitorWorkInCanvas, state.dpiScale);
    if (placement.roi.width <= 0 || placement.roi.height <= 0) {
        return false;
    }
    if (!blitHistoryImageOntoCanvas(entryOpt->image, state.frozenScreen, placement.roi)) {
        return false;
    }

    // 清理局部瞬态状态，确保新载入的历史图拥有干净完整的工具栏、控点与标注栈
    if (state.activeElement) {
        state.activeElement->isActive = false;
        state.activeElement->isEditing = false;
        state.activeElement = nullptr;
    }
    state.markup.resetSession();
    state.markupBaseReady = false;
    state.markupBaseRect = {0, 0, 0, 0};
    state.dragging = false;
    state.isMarking = false;
    state.isManipulating = false;
    state.isAdjustingSelection = false;
    state.isAdjustingCornerRadius = false;
    state.isDraggingToolbar = false;
    state.isSelectingText = false;
    state.isMarkupToolActive = false;
    state.openSubmenu = SubmenuType::None;
    state.stylePopover.type = StylePopoverType::None;
    state.sliderPopup.type = SliderPopupType::None;
    state.dropdownMenu.type = DropdownType::None;
    state.toolbarCustomizer.resetAll();
    state.qrResultPopup.reset();
    state.selectionOcrBlocks.clear();
    state.selectionOcrReady = false;
    state.selectionOcrInFlight = false;
    state.selectionOcrCachedRect = {};
    state.selectionQrCachedRect = {};
    ++state.selectionOcrRequestSeq;
    ++state.selectionQrRequestSeq;
    state.hasLockedToolbarAnchor = false;
    state.toolbarLayoutValid = false;

    state.historyMode = true;
    state.historyIndex = clampedIdx;
    state.historyRecall.totalCount = total;
    state.historyRecall.imageBounds = RECT{
        placement.roi.x,
        placement.roi.y,
        placement.roi.x + placement.roi.width,
        placement.roi.y + placement.roi.height
    };
    state.historyRecall.originalImage = placement.isDownscaled ? entryOpt->image.clone() : cv::Mat();
    state.historyRecall.isDownscaled = placement.isDownscaled;
    state.historyRecall.hoveredBtn = -1;

    state.sourceApp = entryOpt->sourceApp;
    state.sourceWindowTitle = entryOpt->windowTitle;
    state.cornerRadius = 0.0f;
    state.dragStart = {placement.roi.x, placement.roi.y};
    state.dragEnd = {placement.roi.x + placement.roi.width, placement.roi.y + placement.roi.height};
    state.state = OverlayState::Selected;

    syncMarkupBase(
        state.frozenScreen,
        placement.roi,
        state.markupBaseReady,
        state.markupBaseRect,
        state.markup);
    return true;
}

/// 退出历史回溯并零重捕还原实时冻结桌面（恢复 Selecting 态以便立即框选新区域）
inline bool restoreLiveScreenFromHistoryRecall(CaptureState& state) {
    if (!state.historyMode) return false;
    if (!state.historyRecall.savedFrozenScreen.empty()) {
        state.frozenScreen = std::move(state.historyRecall.savedFrozenScreen);
    }
    state.sourceApp = std::move(state.historyRecall.savedSourceApp);
    state.sourceWindowTitle = std::move(state.historyRecall.savedSourceWindowTitle);

    if (state.activeElement) {
        state.activeElement->isActive = false;
        state.activeElement->isEditing = false;
        state.activeElement = nullptr;
    }
    state.markup.resetSession();
    state.markupBaseReady = false;
    state.markupBaseRect = {0, 0, 0, 0};
    state.dragging = false;
    state.isMarking = false;
    state.isManipulating = false;
    state.isAdjustingSelection = false;
    state.isAdjustingCornerRadius = false;
    state.isDraggingToolbar = false;
    state.isSelectingText = false;
    state.isMarkupToolActive = false;
    state.openSubmenu = SubmenuType::None;
    state.stylePopover.type = StylePopoverType::None;
    state.sliderPopup.type = SliderPopupType::None;
    state.dropdownMenu.type = DropdownType::None;
    state.toolbarCustomizer.resetAll();
    state.qrResultPopup.reset();
    state.hasLockedToolbarAnchor = false;
    state.toolbarLayoutValid = false;
    state.primaryToolbarRect = {};
    state.secondaryToolbarRect = {};
    state.selectionSideRect = {};

    state.historyMode = false;
    state.historyRecall.reset();
    state.dragStart = {0, 0};
    state.dragEnd = {0, 0};
    state.state = OverlayState::Selecting;
    return true;
}

} // namespace tools3000::capture::capture_history_recall

#endif // TOOLS3000_CAPTURE_CAPTUREHISTORYRECALLHELPER_H

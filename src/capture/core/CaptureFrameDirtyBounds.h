#pragma once
// ─────────────────────────────────────────────────────────────────────────────
// CaptureFrameDirtyBounds.h — 截图覆盖层动态视觉脏区包络与拖拽缓存指纹 SSOT
//
// 职责:
//   1. 将 CaptureState::forEachActiveOverlayRect 与 DXGI FLIP_SEQUENTIAL
//      Present1 局部脏矩形采集逻辑收敛为单一事实源，从架构上杜绝展开「更多工具」
//      / 自定义工具栏 / 下拉菜单 / 样式微面板 / Tooltip 等浮层时被局部脏区截断；
//   2. 提供纯函数化的 ToolbarDragSceneCacheKey 构建与启用判定，供渲染器与单元测试共用。
//
// 版权声明: Copyright (c) 2026 Yy1 (yuan278501381). All rights reserved.
// ─────────────────────────────────────────────────────────────────────────────

#ifndef TOOLS3000_CAPTURE_CAPTUREFRAMEDIRTYBOUNDS_H
#define TOOLS3000_CAPTURE_CAPTUREFRAMEDIRTYBOUNDS_H

#include "capture/core/CaptureMultiMonitorPolicy.h"
#include "capture/core/CaptureState.h"
#include "capture/core/HudAvoidanceEngine.h"

#include <algorithm>
#include <cmath>
#include <cstdint>

namespace tools3000::capture {

/// 纯静态几何算法：收集单帧截图覆盖层的全部动态视觉包络（逻辑画布坐标系 [0..vw, 0..vh]），
/// 供 CaptureRenderer::collectFrameVisualBounds 与离线防回退单元测试共用。
inline CaptureFrameVisualBounds collectDynamicHudBounds(
    const CaptureState& state,
    D2D1_SIZE_F canvasSize,
    const D2D1_RECT_F& cursorMonitorRect,
    const D2D1_RECT_F& cursorWorkRect,
    const D2D1_RECT_F* floatingToastRect = nullptr) {
    CaptureFrameVisualBounds bounds{};
    if (state.isLongImageMode() || state.collage.active() || state.isModelessPinEditMode() || state.isHistoryMode()) {
        bounds.fullRedrawAllMonitors = true;
        return bounds;
    }

    const auto st = state.state.load();
    const float scale = std::clamp(state.dpiScale > 0.0f ? state.dpiScale : 1.0f, 1.0f, 5.0f);

    auto pushIfValid = [&](const D2D1_RECT_F& r, float inflate = 0.0f) {
        if (r.right > r.left + 0.1f && r.bottom > r.top + 0.1f) {
            bounds.activeRects.push_back(D2D1::RectF(
                r.left - inflate, r.top - inflate, r.right + inflate, r.bottom + inflate));
        }
    };
    auto pushGlassOverlay = [&](const D2D1_RECT_F& r) {
        if (r.right > r.left + 0.1f && r.bottom > r.top + 0.1f) {
            bounds.activeRects.push_back(multi_monitor_policy::expandRectForGlassShadow(r, scale));
        }
    };

    const float curFx = static_cast<float>(state.currentCursor.x);
    const float curFy = static_cast<float>(state.currentCursor.y);
    const D2D1_RECT_F curMon =
        (cursorMonitorRect.right > cursorMonitorRect.left && cursorMonitorRect.bottom > cursorMonitorRect.top)
        ? cursorMonitorRect
        : D2D1::RectF(0.0f, 0.0f, canvasSize.width, canvasSize.height);
    const D2D1_RECT_F curWork =
        (cursorWorkRect.right > cursorWorkRect.left && cursorWorkRect.bottom > cursorWorkRect.top)
        ? cursorWorkRect
        : curMon;

    if (st == OverlayState::Selecting && !state.dragging) {
        if (state.options.showCrosshair) {
            // 十字准星限定在当前光标所在物理屏，因此仅标脏光标所在屏，其余副屏 0 绘制 0 Present
            pushIfValid(D2D1::RectF(curFx - 3.0f, curMon.top, curFx + 3.0f, curMon.bottom));
            pushIfValid(D2D1::RectF(curMon.left, curFy - 3.0f, curMon.right, curFy + 3.0f));
            pushIfValid(D2D1::RectF(curFx - 180.0f * scale, curFy - 42.0f * scale,
                                    curFx + 180.0f * scale, curFy + 42.0f * scale));
        }
        pushIfValid(state.loupeHudRect, 14.0f * scale);
        // 预测本帧放大镜矩形（即使尚未渲染也能精确标脏光标所在物理屏）
        const float loupeW = 216.0f * scale;
        const float loupeH = 186.0f * scale;
        const D2D1_RECT_F hostRect =
            (curWork.right - curWork.left >= loupeW + 16.0f * scale &&
             curWork.bottom - curWork.top >= loupeH + 16.0f * scale)
            ? curWork
            : curMon;
        const D2D1_RECT_F localLoupe = HudAvoidanceEngine::computeSelectionLoupeRect(
            curFx - hostRect.left, curFy - hostRect.top,
            D2D1::SizeF((std::max)(loupeW, hostRect.right - hostRect.left),
                        (std::max)(loupeH, hostRect.bottom - hostRect.top)),
            scale);
        pushIfValid(D2D1::RectF(
            localLoupe.left + hostRect.left, localLoupe.top + hostRect.top,
            localLoupe.right + hostRect.left, localLoupe.bottom + hostRect.top), 14.0f * scale);

        if (state.animDetectedWindowRect.right > state.animDetectedWindowRect.left) {
            pushIfValid(state.animDetectedWindowRect, 12.0f * scale);
        } else if (state.detectedWindow.right > state.detectedWindow.left) {
            pushIfValid(D2D1::RectF(
                static_cast<float>(state.detectedWindow.left),
                static_cast<float>(state.detectedWindow.top),
                static_cast<float>(state.detectedWindow.right),
                static_cast<float>(state.detectedWindow.bottom)), 12.0f * scale);
        }
        pushGlassOverlay(state.sizeHudRect);
        state.forEachActiveOverlayRect(pushGlassOverlay);
        if (floatingToastRect) {
            pushGlassOverlay(*floatingToastRect);
        }
        return bounds;
    }

    // 拖拽框选 / 已选区 / 标注态：收集选区、美化外壳、主/副/侧工具栏、全部活跃浮层与光标跟随器
    const float x1 = static_cast<float>((std::min)(state.dragStart.x, state.dragEnd.x));
    const float y1 = static_cast<float>((std::min)(state.dragStart.y, state.dragEnd.y));
    const float x2 = static_cast<float>((std::max)(state.dragStart.x, state.dragEnd.x));
    const float y2 = static_cast<float>((std::max)(state.dragStart.y, state.dragEnd.y));
    const float selPad = state.beautyShell.enabled
        ? ((std::max)(160.0f, static_cast<float>((std::max)(state.beautyShell.padding, 96)) + 64.0f) * scale)
        : (24.0f * scale);
    pushIfValid(D2D1::RectF(x1, y1, x2, y2), selPad);

    pushGlassOverlay(state.primaryToolbarRect);
    pushGlassOverlay(state.secondaryToolbarRect);
    pushGlassOverlay(state.selectionSideRect);
    pushGlassOverlay(state.sizeHudRect);
    pushIfValid(state.loupeHudRect, 16.0f * scale);

    // 拖动工具栏期间：若尚未重建布局（customToolbarOrigin 已更新），同步预测新位置包络，确保跨屏即时标脏
    if (state.isDraggingToolbar && state.hasCustomToolbarPos &&
        state.primaryToolbarRect.right > state.primaryToolbarRect.left &&
        state.primaryToolbarRect.bottom > state.primaryToolbarRect.top) {
        const float barW = state.primaryToolbarRect.right - state.primaryToolbarRect.left;
        const float barH = state.primaryToolbarRect.bottom - state.primaryToolbarRect.top;
        pushGlassOverlay(D2D1::RectF(
            state.customToolbarOrigin.x,
            state.customToolbarOrigin.y,
            state.customToolbarOrigin.x + barW,
            state.customToolbarOrigin.y + barH));
    }

    // 统一消费 CaptureState::forEachActiveOverlayRect 单一事实源（涵盖 toolbarCustomizer.panelRect、
    // stylePopover、dropdownMenu/childMenu、sliderPopup、openSubmenu、sizeMenu、aspectRatioPopup、
    // qrResultPopup、firstRunGuide、historyRecall、recordModeDock、qrChip、hierarchyBadge、lastTooltipRect 等）
    state.forEachActiveOverlayRect(pushGlassOverlay);
    if (floatingToastRect) {
        pushGlassOverlay(*floatingToastRect);
    }

    if (state.dragging) {
        // 拖拽框选过程中包含对齐中线与放大镜覆盖
        pushIfValid(curMon);
    } else if (state.isMarkupToolActive) {
        const float brushR = static_cast<float>((std::max)(state.eraserRadius, state.effectBrushWidth)) * scale + 24.0f * scale;
        const float magR = static_cast<float>(state.dynamicMagnifierRadius) * scale + 28.0f * scale;
        const float cursorPad = (std::max)(96.0f * scale, (std::max)(magR, brushR));
        pushIfValid(D2D1::RectF(curFx - cursorPad, curFy - cursorPad, curFx + cursorPad, curFy + cursorPad));
    }
    return bounds;
}

/// 判定当前 CaptureState 是否满足拖拽工具栏静态场景缓存快路径条件
inline bool canUseToolbarDragSceneCache(const CaptureState& state) noexcept {
    const auto ovState = state.state.load();
    const bool isSelectedOrMarking =
        (ovState == OverlayState::Selected || ovState == OverlayState::Marking);
    const bool hasCanvasMutation =
        state.dragging || state.isMarking || state.isManipulating ||
        state.isAdjustingSelection || state.isAdjustingCornerRadius ||
        state.isErasingStroke || state.isSelectingText;
    const bool isEditingText =
        (state.activeElement != nullptr && state.activeElement->isEditing);
    return multi_monitor_policy::canUseToolbarDragSceneCache(
        state.isDraggingToolbar,
        isSelectedOrMarking,
        state.isLongImageMode(),
        state.collage.active(),
        state.isModelessPinEditMode(),
        hasCanvasMutation,
        isEditingText);
}

/// 构建当前帧拖拽工具栏静态场景缓存指纹键（SSOT）
inline multi_monitor_policy::ToolbarDragSceneCacheKey buildToolbarDragSceneCacheKey(
    const CaptureState& state,
    int viewportW,
    int viewportH,
    int logicalOffsetX,
    int logicalOffsetY,
    uint64_t markupRevision) noexcept {
    multi_monitor_policy::ToolbarDragSceneCacheKey key{};
    key.viewportW = viewportW;
    key.viewportH = viewportH;
    key.logicalOffsetX = logicalOffsetX;
    key.logicalOffsetY = logicalOffsetY;
    key.selLeft = (std::min)(state.dragStart.x, state.dragEnd.x);
    key.selTop = (std::min)(state.dragStart.y, state.dragEnd.y);
    key.selRight = (std::max)(state.dragStart.x, state.dragEnd.x);
    key.selBottom = (std::max)(state.dragStart.y, state.dragEnd.y);
    key.cornerRadiusDeciPx = static_cast<int>(std::lround(state.cornerRadius * 10.0f));
    key.dpiScaleMilli = static_cast<int>(std::lround((state.dpiScale > 0.0f ? state.dpiScale : 1.0f) * 1000.0f));
    key.beautyEnabled = state.beautyShell.enabled;
    key.beautyStyle = static_cast<int>(state.beautyShell.style);
    key.beautyMacTheme = static_cast<int>(state.beautyShell.macTheme);
    key.beautyBg = static_cast<int>(state.beautyShell.bgType);
    key.beautyPadding = state.beautyShell.padding;
    key.beautyRadiusDeciPx = static_cast<int>(std::lround(state.beautyShell.cornerRadius * 10.0f));
    key.beautyTornMask = state.beautyShell.tornEdgesMask;
    key.beautyMinBorder = state.beautyShell.minimalFrameBorder;
    key.beautyMinShadow = state.beautyShell.minimalFrameShowShadow;
    key.markupElementCount = state.markup.elementCount();
    key.markupRevision = markupRevision;
    key.activeElementId = (state.activeElement != nullptr) ? state.activeElement->id : 0u;
    key.historyMode = state.isHistoryMode();
    const auto* hr = state.historyRecallState();
    key.historyIndex = hr ? hr->historyIndex : 0;
    key.overlayMode = static_cast<int>(state.overlayMode());
    return key;
}

} // namespace tools3000::capture

#endif // TOOLS3000_CAPTURE_CAPTUREFRAMEDIRTYBOUNDS_H

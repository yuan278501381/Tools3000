#pragma once
// ─────────────────────────────────────────────────────────────────────────────
// CaptureModelessPinHelper.h — 贴图非模态二次标注几何、底图裁剪与交互辅助 (SSOT)
//
// 职责：
//   - 统一收敛常规截屏与非模态贴图编辑（带 pinEditOrigin 偏移）的选区底图提取逻辑，
//     消除 CaptureInput / CaptureOverlay / CaptureInputMouse 之间的重复裁剪代码；
//   - 提供非模态贴图平移 (Alt+拖动 / Body 拖动) 与 8 向裁切（严格夹取在原贴图物理像素边界内）
//     的纯几何函数，支持单元测试直接验证。
//
// 版权声明: Copyright (c) 2026 Yy1 (yuan278501381). All rights reserved.
// ─────────────────────────────────────────────────────────────────────────────

#ifndef TOOLS3000_CAPTURE_CAPTUREMODELESSPINHELPER_H
#define TOOLS3000_CAPTURE_CAPTUREMODELESSPINHELPER_H

#include "capture/CaptureState.h"
#include "capture/CaptureInteractionPolicy.h"
#include "capture/CaptureSelectionGeometry.h"
#include "capture/MarkupBaseHelper.h"

#include <algorithm>
#include <cmath>
#include <vector>

namespace tools3000::capture::modeless_pin_helper {

/// 从当前激活底图（常规 frozenScreen 或非模态 pinEditBaseImage）按选区裁出有效 ROI 及克隆图像
inline bool extractActiveSelectionCrop(
    const CaptureState& state,
    const D2D1_RECT_F& sel,
    int minW,
    int minH,
    cv::Rect& outClipped,
    cv::Mat& outCrop) {
    const cv::Mat& baseImg = state.activeBaseImage();
    if (baseImg.empty()) return false;
    const POINT org = state.activeBaseOrigin();
    const int rx = static_cast<int>(std::round(sel.left)) - org.x;
    const int ry = static_cast<int>(std::round(sel.top)) - org.y;
    const int rw = static_cast<int>(std::round(sel.right - sel.left));
    const int rh = static_cast<int>(std::round(sel.bottom - sel.top));
    if (rw < minW || rh < minH) return false;
    const cv::Rect bounds(0, 0, baseImg.cols, baseImg.rows);
    outClipped = cv::Rect(rx, ry, rw, rh) & bounds;
    if (outClipped.width < minW || outClipped.height < minH) return false;
    outCrop = baseImg(outClipped).clone();
    return !outCrop.empty();
}

/// 非模态贴图编辑态下的选区调整：
/// - HitArea::Body：整体平移贴图、选区与标注基准（零重裁 144FPS 跟手）；
/// - 其余 8 向手柄：严格夹取在原贴图物理像素边界内局部裁切（绝不拉出透明黑边）。
/// 返回 true 表示需要调用方重建标注底图（即发生了非平移裁切）。
inline bool adjustModelessSelection(
    CaptureState& state,
    const RECT& startRect,
    HitArea handle,
    int totalDx,
    int totalDy,
    float surfW,
    float surfH) {
    if (handle == HitArea::Body) {
        const int curW = (std::max)(1, static_cast<int>(startRect.right - startRect.left));
        const int curH = (std::max)(1, static_cast<int>(startRect.bottom - startRect.top));
        const int nextLeft = std::clamp<int>(
            static_cast<int>(startRect.left) + totalDx, 0, (std::max)(0, static_cast<int>(surfW) - curW));
        const int nextTop = std::clamp<int>(
            static_cast<int>(startRect.top) + totalDy, 0, (std::max)(0, static_cast<int>(surfH) - curH));
        const int stepDx = nextLeft - (std::min)(state.dragStart.x, state.dragEnd.x);
        const int stepDy = nextTop - (std::min)(state.dragStart.y, state.dragEnd.y);
        state.dragStart = {nextLeft, nextTop};
        state.dragEnd = {nextLeft + curW, nextTop + curH};
        state.pinEditOrigin.x += stepDx;
        state.pinEditOrigin.y += stepDy;
        if (state.markupBaseReady) {
            state.markupBaseRect.x += stepDx;
            state.markupBaseRect.y += stepDy;
        }
        state.hasLockedToolbarAnchor = false;
        state.toolbarLayoutValid = false;
        return false;
    }

    const RECT localStart{
        startRect.left - state.pinEditOrigin.x,
        startRect.top - state.pinEditOrigin.y,
        startRect.right - state.pinEditOrigin.x,
        startRect.bottom - state.pinEditOrigin.y
    };
    const RECT localAdjusted = resolveAdjustedSelectionRect(
        localStart, handle, totalDx, totalDy, state.aspectRatio,
        static_cast<float>(state.pinEditBaseImage.cols),
        static_cast<float>(state.pinEditBaseImage.rows),
        8.0f);
    state.dragStart = {
        localAdjusted.left + state.pinEditOrigin.x,
        localAdjusted.top + state.pinEditOrigin.y
    };
    state.dragEnd = {
        localAdjusted.right + state.pinEditOrigin.x,
        localAdjusted.bottom + state.pinEditOrigin.y
    };
    state.toolbarLayoutValid = false;
    return true;
}

/// 启动选区平移/拉伸调整快照（消除 CaptureInputMouse 中多处重复初始化）
inline void beginSelectionAdjust(CaptureState& state, HitArea handle, POINT point) noexcept {
    state.isAdjustingSelection = true;
    state.selAdjustHandle = handle;
    state.selAdjustLast = point;
    state.selAdjustStartRect = {
        (std::min)(state.dragStart.x, state.dragEnd.x),
        (std::min)(state.dragStart.y, state.dragEnd.y),
        (std::max)(state.dragStart.x, state.dragEnd.x),
        (std::max)(state.dragStart.y, state.dragEnd.y)
    };
    state.selAdjustStartDocPt = state.screenToDoc(static_cast<float>(point.x), static_cast<float>(point.y));
    state.hasSelAdjustStart = true;
    state.longCanvas.lastSelAdjustDocPt = state.selAdjustStartDocPt;
}

/// 尝试在非模态贴图编辑态下开启 Alt+左键贴图平移
inline bool tryBeginAltDragModelessPin(
    CaptureState& state,
    POINT point,
    bool inSelection) noexcept {
    if (!state.modelessPinEdit || !inSelection || ((GetKeyState(VK_MENU) & 0x8000) == 0)) {
        return false;
    }
    beginSelectionAdjust(state, HitArea::Body, point);
    return true;
}

/// 纯静态几何算法：计算非模态贴图编辑分层透明窗本帧可见内容包围盒与需要提交的脏矩形（SSOT，供运行期与单元测试共用）
inline RECT computeLayeredDirtyRect(
    const CaptureState& state,
    int surfaceW,
    int surfaceH,
    const RECT& prevDirtyRect,
    bool hasPrevDirty,
    const D2D1_RECT_F* toastRect = nullptr,
    RECT* outCurrentBounds = nullptr) noexcept {
    RECT cur{surfaceW, surfaceH, 0, 0};
    bool hasCur = false;
    const float scale = std::clamp(state.dpiScale > 0.0f ? state.dpiScale : 1.0f, 1.0f, 5.0f);

    auto includeRectF = [&](const D2D1_RECT_F& r, float padPx) noexcept {
        if (r.right <= r.left || r.bottom <= r.top) return;
        const LONG l = std::clamp<LONG>(static_cast<LONG>(std::floor(r.left - padPx)), 0, surfaceW);
        const LONG t = std::clamp<LONG>(static_cast<LONG>(std::floor(r.top - padPx)), 0, surfaceH);
        const LONG ri = std::clamp<LONG>(static_cast<LONG>(std::ceil(r.right + padPx)), 0, surfaceW);
        const LONG b = std::clamp<LONG>(static_cast<LONG>(std::ceil(r.bottom + padPx)), 0, surfaceH);
        if (ri <= l || b <= t) return;
        if (!hasCur) {
            cur = RECT{l, t, ri, b};
            hasCur = true;
        } else {
            cur.left = (std::min)(cur.left, l);
            cur.top = (std::min)(cur.top, t);
            cur.right = (std::max)(cur.right, ri);
            cur.bottom = (std::max)(cur.bottom, b);
        }
    };

    const float x1 = static_cast<float>((std::min)(state.dragStart.x, state.dragEnd.x));
    const float y1 = static_cast<float>((std::min)(state.dragStart.y, state.dragEnd.y));
    const float x2 = static_cast<float>((std::max)(state.dragStart.x, state.dragEnd.x));
    const float y2 = static_cast<float>((std::max)(state.dragStart.y, state.dragEnd.y));
    if (x2 > x1 && y2 > y1) {
        float selPad = 38.0f * scale;
        if (state.beautyShell.enabled) {
            selPad += static_cast<float>((std::max)(state.beautyShell.padding, 64)) * scale + 36.0f * scale;
        }
        includeRectF(D2D1::RectF(x1, y1, x2, y2), selPad);
    }

    const float uiPad = 24.0f * scale;
    includeRectF(state.sizeHudRect, uiPad);
    if (state.isSizeMenuOpen) includeRectF(state.sizeMenuRect, uiPad);
    if (state.aspectRatioPopup.visible) includeRectF(state.aspectRatioPopup.panelRect, uiPad);
    includeRectF(state.primaryToolbarRect, uiPad);
    if (!state.secondaryToolbarButtons.empty()) includeRectF(state.secondaryToolbarRect, uiPad);
    if (!state.selectionSideButtons.empty()) includeRectF(state.selectionSideRect, uiPad);
    if (state.openSubmenu != SubmenuType::None) includeRectF(state.openSubmenuRect, uiPad);
    if (state.sliderPopup.type != SliderPopupType::None) includeRectF(state.sliderPopup.popupRect, uiPad);
    if (state.stylePopover.type != StylePopoverType::None) includeRectF(state.stylePopover.popupRect, uiPad);
    if (state.dropdownMenu.type != DropdownType::None) {
        includeRectF(state.dropdownMenu.menuRect, uiPad);
        includeRectF(state.dropdownMenu.childMenuRect, uiPad);
    }
    if (state.toolbarCustomizer.visible) includeRectF(state.toolbarCustomizer.panelRect, uiPad);
    if (!state.detectedQrText.empty()) includeRectF(state.qrChipRect, uiPad);
    if (state.qrResultPopup.visible) includeRectF(state.qrResultPopup.panelRect, uiPad);
    includeRectF(state.hierarchyBadgeRect, uiPad);
    if (toastRect) includeRectF(*toastRect, uiPad);

    if (state.isMarkupToolActive &&
        (state.currentTool == MarkupTool::Magnifier ||
         state.currentTool == MarkupTool::Eraser ||
         ((state.currentTool == MarkupTool::Mosaic ||
           state.currentTool == MarkupTool::Blur ||
           state.currentTool == MarkupTool::Inpaint) && state.effectFreehandMode))) {
        const float r = (state.currentTool == MarkupTool::Magnifier)
            ? (static_cast<float>(state.dynamicMagnifierRadius) + 28.0f) * scale
            : (static_cast<float>((std::max)(state.eraserRadius, state.effectBrushWidth)) + 16.0f) * scale;
        const float cx = static_cast<float>(state.currentCursor.x);
        const float cy = static_cast<float>(state.currentCursor.y);
        includeRectF(D2D1::RectF(cx - r, cy - r, cx + r, cy + r), 4.0f * scale);
    }

    if (!hasCur) {
        cur = RECT{0, 0, 0, 0};
    }
    if (outCurrentBounds) {
        *outCurrentBounds = cur;
    }

    RECT dirty = cur;
    if (hasPrevDirty && prevDirtyRect.right > prevDirtyRect.left && prevDirtyRect.bottom > prevDirtyRect.top) {
        const LONG pl = std::clamp<LONG>(prevDirtyRect.left, 0, surfaceW);
        const LONG pt = std::clamp<LONG>(prevDirtyRect.top, 0, surfaceH);
        const LONG pr = std::clamp<LONG>(prevDirtyRect.right, 0, surfaceW);
        const LONG pb = std::clamp<LONG>(prevDirtyRect.bottom, 0, surfaceH);
        if (pr > pl && pb > pt) {
            if (!hasCur) {
                dirty = RECT{pl, pt, pr, pb};
            } else {
                dirty.left = (std::min)(dirty.left, pl);
                dirty.top = (std::min)(dirty.top, pt);
                dirty.right = (std::max)(dirty.right, pr);
                dirty.bottom = (std::max)(dirty.bottom, pb);
            }
        }
    }
    return dirty;
}

/// 解析当前模式下的合法选区画布边界（长图 / 非模态贴图编辑 / 全屏截屏）
inline RECT resolveSelectionCanvasBounds(const CaptureState& state) noexcept {
    if (state.isLongImageMode()) {
        return RECT{0, 0, state.longCanvas.docWidth, state.longCanvas.docHeight};
    }
    if (state.modelessPinEdit && !state.pinEditBaseImage.empty()) {
        return RECT{
            state.pinEditOrigin.x,
            state.pinEditOrigin.y,
            state.pinEditOrigin.x + state.pinEditBaseImage.cols,
            state.pinEditOrigin.y + state.pinEditBaseImage.rows
        };
    }
    if (!state.frozenScreen.empty()) {
        return RECT{0, 0, state.frozenScreen.cols, state.frozenScreen.rows};
    }
    return RECT{0, 0, GetSystemMetrics(SM_CXVIRTUALSCREEN), GetSystemMetrics(SM_CYVIRTUALSCREEN)};
}

/// 计算单屏非模态透明覆盖层宿主的边界（高度主动缩减 1px，避免触发 Windows 专注助手全屏独占判定）
inline RECT computeModelessOverlayBounds(const CaptureRegion& pinScreenRect, HMONITOR& outMon) noexcept {
    const POINT anchorPt{pinScreenRect.x + pinScreenRect.width / 2, pinScreenRect.y + pinScreenRect.height / 2};
    outMon = MonitorFromPoint(anchorPt, MONITOR_DEFAULTTONEAREST);
    MONITORINFO mi{};
    mi.cbSize = sizeof(mi);
    RECT monRect{0, 0, GetSystemMetrics(SM_CXSCREEN), GetSystemMetrics(SM_CYSCREEN)};
    if (outMon && GetMonitorInfoW(outMon, &mi)) {
        monRect = mi.rcMonitor;
    }
    const int monW = (std::max)(320, static_cast<int>(monRect.right - monRect.left));
    const int monH = (std::max)(240, static_cast<int>(monRect.bottom - monRect.top) - 1);
    return RECT{monRect.left, monRect.top, monRect.left + monW, monRect.top + monH};
}

/// 纯策略：判定非模态 GPU DirectComposition 透明覆盖层当前是否处于连续交互态
/// - 连续交互期间（拖拽选区/扩画布、画标注、移标注、调圆角、拖工具栏、拖滑块、鼠标捕获按压等），
///   窗口已由 SetCapture 持有鼠标，直接解除 SetWindowRgn（0 次内核区域重建、0 阴影裁切、纯 GPU 120-240FPS 跟手）；
/// - 回归静止态后立即应用精确矩形并集 HRGN，外部空白桌面 100% 跨进程真鼠标穿透。
inline bool shouldRelaxModelessHitRegion(const CaptureState& state) noexcept {
    return state.dragging ||
           state.isAdjustingSelection ||
           state.isMarking ||
           state.isManipulating ||
           state.isAdjustingCornerRadius ||
           state.isDraggingToolbar ||
           state.isErasingStroke ||
           state.isSelectingText ||
           state.isDraggingModelessPin ||
           state.pressedToolbarButton.active ||
           state.toolbarCustomizer.inlineDragActive ||
           state.stylePopover.isDraggingSlider ||
           state.sliderPopup.isDragging;
}

/// 纯静态几何算法：枚举非模态 GPU DirectComposition 透明覆盖层静止态下的精确可见交互矩形并集（SSOT）
/// 仅包含用户可见与可交互元素（带柔和阴影、8 向句柄与工具栏 Tooltip 安全边距），确保：
/// 1. 元素与投影 100% 完整无裁切且可正常悬停/点击；
/// 2. 外部空白区域在 Win32 内核命中层直接跨进程穿透至底层桌面或其他应用程序。
inline std::vector<RECT> collectModelessInteractiveRects(
    const CaptureState& state,
    int surfaceW,
    int surfaceH,
    const D2D1_RECT_F* toastRect = nullptr) {
    std::vector<RECT> rects;
    if (surfaceW <= 0 || surfaceH <= 0) return rects;
    rects.reserve(16);

    const float scale = std::clamp(state.dpiScale > 0.0f ? state.dpiScale : 1.0f, 1.0f, 5.0f);
    auto pushRectF = [&](const D2D1_RECT_F& r, float padLeft, float padTop, float padRight, float padBottom) {
        if (r.right <= r.left || r.bottom <= r.top) return;
        const LONG l = std::clamp<LONG>(static_cast<LONG>(std::floor(r.left - padLeft)), 0, surfaceW);
        const LONG t = std::clamp<LONG>(static_cast<LONG>(std::floor(r.top - padTop)), 0, surfaceH);
        const LONG ri = std::clamp<LONG>(static_cast<LONG>(std::ceil(r.right + padRight)), 0, surfaceW);
        const LONG b = std::clamp<LONG>(static_cast<LONG>(std::ceil(r.bottom + padBottom)), 0, surfaceH);
        if (ri > l && b > t) {
            rects.push_back(RECT{l, t, ri, b});
        }
    };
    auto pushUniform = [&](const D2D1_RECT_F& r, float padPx) {
        pushRectF(r, padPx, padPx, padPx, padPx);
    };

    // 1. 选区本体（含 360° 悬浮投影、8 向锚点与美化外壳边距）
    const float x1 = static_cast<float>((std::min)(state.dragStart.x, state.dragEnd.x));
    const float y1 = static_cast<float>((std::min)(state.dragStart.y, state.dragEnd.y));
    const float x2 = static_cast<float>((std::max)(state.dragStart.x, state.dragEnd.x));
    const float y2 = static_cast<float>((std::max)(state.dragStart.y, state.dragEnd.y));
    if (x2 > x1 && y2 > y1) {
        float selPad = 42.0f * scale;
        if (state.beautyShell.enabled) {
            selPad += static_cast<float>((std::max)(state.beautyShell.padding, 64)) * scale + 36.0f * scale;
        }
        pushUniform(D2D1::RectF(x1, y1, x2, y2), selPad);
    }

    // 2. 主工具栏 / 二级属性栏 / 侧边栏（上下预留柔和阴影 + 按钮 Tooltip 安全裕度，杜绝 Tooltip 被裁边）
    const float barPadX = 28.0f * scale;
    const float barPadY = 44.0f * scale;
    pushRectF(state.primaryToolbarRect, barPadX, barPadY, barPadX, barPadY);
    if (!state.secondaryToolbarButtons.empty()) {
        pushRectF(state.secondaryToolbarRect, barPadX, barPadY, barPadX, barPadY);
    }
    if (!state.selectionSideButtons.empty()) {
        pushRectF(state.selectionSideRect, barPadY, barPadX, barPadY, barPadX);
    }

    // 3. 尺寸 HUD、弹出菜单、色板、滑块、工具栏定制、二维码与浮动提示
    const float uiPad = 26.0f * scale;
    pushUniform(state.sizeHudRect, uiPad);
    if (state.isSizeMenuOpen) pushUniform(state.sizeMenuRect, uiPad);
    if (state.aspectRatioPopup.visible) pushUniform(state.aspectRatioPopup.panelRect, uiPad);
    if (state.openSubmenu != SubmenuType::None) pushUniform(state.openSubmenuRect, uiPad);
    if (state.sliderPopup.type != SliderPopupType::None) pushUniform(state.sliderPopup.popupRect, uiPad);
    if (state.stylePopover.type != StylePopoverType::None) pushUniform(state.stylePopover.popupRect, uiPad);
    if (state.dropdownMenu.type != DropdownType::None) {
        pushUniform(state.dropdownMenu.menuRect, uiPad);
        pushUniform(state.dropdownMenu.childMenuRect, uiPad);
    }
    if (state.toolbarCustomizer.visible) pushUniform(state.toolbarCustomizer.panelRect, uiPad);
    if (!state.detectedQrText.empty()) pushUniform(state.qrChipRect, uiPad);
    if (state.qrResultPopup.visible) pushUniform(state.qrResultPopup.panelRect, uiPad);
    pushUniform(state.hierarchyBadgeRect, uiPad);
    if (toastRect) pushUniform(*toastRect, uiPad);

    return rects;
}

inline bool areInteractiveRectListsEqual(
    const std::vector<RECT>& a,
    const std::vector<RECT>& b) noexcept {
    if (a.size() != b.size()) return false;
    for (size_t i = 0; i < a.size(); ++i) {
        if (a[i].left != b[i].left || a[i].top != b[i].top ||
            a[i].right != b[i].right || a[i].bottom != b[i].bottom) {
            return false;
        }
    }
    return true;
}

} // namespace tools3000::capture::modeless_pin_helper

#endif // TOOLS3000_CAPTURE_CAPTUREMODELESSPINHELPER_H

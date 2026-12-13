#pragma once
// ─────────────────────────────────────────────────────────────────────────────
// ScrollFilmstripDockPolicy.h — 锤子手机式长截图实时全景胶片舱纯几何与交互契约
//
// 架构职责 (SRP / SSOT / 零窗口依赖):
//   1. 计算侧边实时预览胶片舱的智能停靠位置（选区外右 -> 外左 -> 全屏右内缘安全停靠，
//      且永不遮挡悬浮控制栏）；
//   2. 统一计算顶栏、全景缩略视口、顶/底可拖拽裁切柄热区、2x2 快捷交付按钮区布局；
//   3. 严格复用 ScrollCaptureEditorOverlay::clampScrollCropRange 夹取原位首尾裁切，
//      100% 支持离线单元测试，杜绝全屏/高 DPI/多屏错位回归。
// ─────────────────────────────────────────────────────────────────────────────

#ifndef TOOLS3000_CAPTURE_SCROLLFILMSTRIPDOCKPOLICY_H
#define TOOLS3000_CAPTURE_SCROLLFILMSTRIPDOCKPOLICY_H

#ifndef NOMINMAX
#define NOMINMAX
#endif

#include "capture/ScrollCaptureEditorOverlay.h"

#include <windows.h>
#include <d2d1.h>

#include <algorithm>
#include <array>
#include <cmath>
#include <cstdint>

namespace tools3000::capture {

enum class ScrollDockHitTarget : std::uint8_t {
    None = 0,
    CropTopHandle = 1,
    CropBottomHandle = 2,
    Viewport = 3,
    ResetCrop = 4,
    ActionCopy = 5,
    ActionPin = 6,
    ActionSave = 7,
    ActionAnnotate = 8,
};

struct ScrollDockLayout {
    float panelW = 0.0f;
    float panelH = 0.0f;
    D2D1_RECT_F headerRect{};
    D2D1_RECT_F resetBtnRect{};
    bool showResetBtn = false;

    D2D1_RECT_F viewportRect{};
    D2D1_RECT_F imageContentRect{}; // 未裁剪前整张缩略图在内容空间的映射矩形（已应用 scrollOffsetPx）
    float contentHeightPx = 0.0f;
    float maxScrollPx = 0.0f;
    float clampedScrollPx = 0.0f;

    float topCropLineY = 0.0f;
    float bottomCropLineY = 0.0f;
    D2D1_RECT_F topHandleRect{};
    D2D1_RECT_F bottomHandleRect{};

    D2D1_RECT_F footerRect{};
    std::array<D2D1_RECT_F, 4> actionRects{}; // [0]=Copy, [1]=Pin, [2]=Save, [3]=Annotate
};

struct ScrollDockPlacement {
    RECT dockRect{};
    bool dockedInsideCapture = false;
};

inline bool scrollDockRectsOverlap(const RECT& a, const RECT& b, int pad = 0) noexcept {
    return (a.left - pad < b.right) && (a.right + pad > b.left) &&
           (a.top - pad < b.bottom) && (a.bottom + pad > b.top);
}

/// 根据当前拼接图宽高计算侧边胶片舱的目标逻辑物理尺寸
inline SIZE computeScrollDockTargetSize(
    int fullImgW,
    int fullImgH,
    const RECT& workArea,
    float dpiScale) noexcept {
    const float s = (std::max)(1.0f, dpiScale);
    const int workH = (std::max)(240, static_cast<int>(workArea.bottom - workArea.top));
    const int workW = (std::max)(320, static_cast<int>(workArea.right - workArea.left));

    const int dockW = std::clamp(
        static_cast<int>(std::lround(236.0f * s)),
        static_cast<int>(std::lround(208.0f * s)),
        (std::max)(static_cast<int>(std::lround(208.0f * s)), workW / 3));

    const float chromeH = (38.0f + 16.0f + 78.0f + 12.0f) * s; // 顶栏 + 视口上下留白 + 2x2底栏
    const float minViewportH = 148.0f * s;
    const float maxDockH = (std::min)(static_cast<float>(workH) * 0.74f, 660.0f * s);
    const float maxViewportH = (std::max)(minViewportH, maxDockH - chromeH);

    float desiredViewportH = minViewportH;
    if (fullImgW > 0 && fullImgH > 0) {
        const float imgDrawW = (std::max)(40.0f, static_cast<float>(dockW) - 22.0f * s);
        const float scaledH = static_cast<float>(fullImgH) * (imgDrawW / static_cast<float>(fullImgW));
        desiredViewportH = std::clamp(scaledH + 16.0f * s, minViewportH, maxViewportH);
    }

    const int dockH = std::clamp(
        static_cast<int>(std::lround(chromeH + desiredViewportH)),
        static_cast<int>(std::lround(chromeH + minViewportH)),
        (std::max)(static_cast<int>(std::lround(chromeH + minViewportH)),
                   static_cast<int>(std::lround(maxDockH))));
    return SIZE{dockW, dockH};
}

/// 智能选择侧边胶片舱屏幕位置：外右侧 -> 外左侧 -> 全屏右内缘安全停靠，严防遮挡悬浮控制栏
inline ScrollDockPlacement computeScrollDockPlacement(
    const RECT& captureRect,
    const RECT& workArea,
    const RECT& controlBarRect,
    int dockW,
    int dockH,
    float dpiScale) noexcept {
    const float s = (std::max)(1.0f, dpiScale);
    const int gap = static_cast<int>(std::lround(14.0f * s));
    const int margin = static_cast<int>(std::lround(12.0f * s));
    const int ctrlPad = static_cast<int>(std::lround(8.0f * s));
    const bool hasCtrl = (controlBarRect.right > controlBarRect.left && controlBarRect.bottom > controlBarRect.top);

    auto clampY = [&](int y) -> int {
        const int minY = static_cast<int>(workArea.top) + margin;
        const int maxY = (std::max)(minY, static_cast<int>(workArea.bottom) - dockH - margin);
        int cy = std::clamp(y, minY, maxY);
        if (hasCtrl) {
            RECT probe{0, cy, 10, cy + dockH};
            RECT ctrlY{0, controlBarRect.top, 10, controlBarRect.bottom};
            if (scrollDockRectsOverlap(probe, ctrlY, ctrlPad)) {
                const int aboveCtrl = static_cast<int>(controlBarRect.top) - dockH - ctrlPad;
                const int belowCtrl = static_cast<int>(controlBarRect.bottom) + ctrlPad;
                if (aboveCtrl >= minY) {
                    cy = aboveCtrl;
                } else if (belowCtrl + dockH <= static_cast<int>(workArea.bottom) - margin) {
                    cy = belowCtrl;
                }
            }
        }
        return cy;
    };

    const int preferredY = clampY(static_cast<int>(captureRect.top));

    // 1. 选区外右侧
    const int rightX = static_cast<int>(captureRect.right) + gap;
    if (rightX + dockW + margin <= static_cast<int>(workArea.right)) {
        RECT cand{rightX, preferredY, rightX + dockW, preferredY + dockH};
        if (!hasCtrl || !scrollDockRectsOverlap(cand, controlBarRect, ctrlPad)) {
            return {cand, false};
        }
    }

    // 2. 选区外左侧
    const int leftX = static_cast<int>(captureRect.left) - gap - dockW;
    if (leftX >= static_cast<int>(workArea.left) + margin) {
        RECT cand{leftX, preferredY, leftX + dockW, preferredY + dockH};
        if (!hasCtrl || !scrollDockRectsOverlap(cand, controlBarRect, ctrlPad)) {
            return {cand, false};
        }
    }

    // 3. 全屏/超宽选区兜底：右内缘安全停靠（因窗口启用 WDA_EXCLUDEFROMCAPTURE，0 像素自污染！）
    const int insideRightX = std::clamp(
        static_cast<int>(workArea.right) - dockW - margin,
        static_cast<int>(workArea.left) + margin,
        (std::max)(static_cast<int>(workArea.left) + margin, static_cast<int>(workArea.right) - dockW - margin));
    int insideY = clampY(static_cast<int>(workArea.top) + margin);
    RECT fallback{insideRightX, insideY, insideRightX + dockW, insideY + dockH};
    if (hasCtrl && scrollDockRectsOverlap(fallback, controlBarRect, ctrlPad)) {
        const int aboveY = (std::max)(static_cast<int>(workArea.top) + margin,
                                      static_cast<int>(controlBarRect.top) - dockH - ctrlPad);
        fallback = RECT{insideRightX, aboveY, insideRightX + dockW, aboveY + dockH};
    }
    return {fallback, true};
}

/// 计算胶片舱内部各区域几何与顶/底裁切线坐标
inline ScrollDockLayout computeScrollDockLayout(
    float panelW,
    float panelH,
    int fullImgW,
    int fullImgH,
    int cropTopRow,
    int cropBottomRow,
    float scrollOffsetPx,
    bool cropModified,
    float dpiScale) noexcept {
    ScrollDockLayout out{};
    const float s = (std::max)(1.0f, dpiScale);
    out.panelW = (std::max)(1.0f, panelW);
    out.panelH = (std::max)(1.0f, panelH);

    const float padX = 10.0f * s;
    const float headerH = 36.0f * s;
    const float footerH = 74.0f * s;
    const float footerBottomPad = 10.0f * s;
    const float viewportTop = headerH + 4.0f * s;
    const float viewportBottom = (std::max)(viewportTop + 48.0f * s, out.panelH - footerH - footerBottomPad - 8.0f * s);

    out.headerRect = D2D1::RectF(padX, 4.0f * s, out.panelW - padX, headerH);
    out.showResetBtn = cropModified;
    const float resetW = 46.0f * s;
    const float resetH = 22.0f * s;
    const float resetMidY = (out.headerRect.top + out.headerRect.bottom) * 0.5f;
    out.resetBtnRect = D2D1::RectF(
        out.headerRect.right - resetW,
        resetMidY - resetH * 0.5f,
        out.headerRect.right,
        resetMidY + resetH * 0.5f);

    out.viewportRect = D2D1::RectF(padX, viewportTop, out.panelW - padX, viewportBottom);
    const float vpW = (std::max)(1.0f, out.viewportRect.right - out.viewportRect.left);
    const float vpH = (std::max)(1.0f, out.viewportRect.bottom - out.viewportRect.top);
    const float innerPad = 6.0f * s;
    const float usableW = (std::max)(16.0f, vpW - innerPad * 2.0f);
    const float usableH = (std::max)(16.0f, vpH - innerPad * 2.0f);

    float drawW = usableW;
    float contentH = usableH;
    if (fullImgW > 0 && fullImgH > 0) {
        const float aspect = static_cast<float>(fullImgH) / static_cast<float>(fullImgW);
        contentH = (std::max)(24.0f * s, drawW * aspect);
        // 限制极长图卷轴最大滚动高度，避免滚轮翻几十圈；同时保证清晰度足够拉裁切线
        const float maxScrollableContentH = (std::max)(usableH * 4.5f, 1800.0f * s);
        if (contentH > maxScrollableContentH) {
            contentH = maxScrollableContentH;
        }
    }

    out.contentHeightPx = contentH;
    out.maxScrollPx = (std::max)(0.0f, contentH - usableH);
    out.clampedScrollPx = std::clamp(scrollOffsetPx, 0.0f, out.maxScrollPx);

    const float imgLeft = out.viewportRect.left + innerPad;
    const float imgTop = out.viewportRect.top + innerPad - out.clampedScrollPx;
    out.imageContentRect = D2D1::RectF(imgLeft, imgTop, imgLeft + drawW, imgTop + contentH);

    const int safeFullH = (std::max)(1, fullImgH);
    const int effTop = std::clamp(cropTopRow, 0, safeFullH);
    const int effBottom = (cropBottomRow > 0 && cropBottomRow <= safeFullH)
        ? std::clamp(cropBottomRow, effTop, safeFullH)
        : safeFullH;

    const float topFrac = static_cast<float>(effTop) / static_cast<float>(safeFullH);
    const float bottomFrac = static_cast<float>(effBottom) / static_cast<float>(safeFullH);
    out.topCropLineY = out.imageContentRect.top + topFrac * contentH;
    out.bottomCropLineY = out.imageContentRect.top + bottomFrac * contentH;

    const float handleW = (std::min)(54.0f * s, drawW * 0.45f);
    const float handleH = 14.0f * s;
    const float midX = (out.imageContentRect.left + out.imageContentRect.right) * 0.5f;
    out.topHandleRect = D2D1::RectF(
        midX - handleW * 0.5f,
        out.topCropLineY - handleH * 0.5f,
        midX + handleW * 0.5f,
        out.topCropLineY + handleH * 0.5f);
    out.bottomHandleRect = D2D1::RectF(
        midX - handleW * 0.5f,
        out.bottomCropLineY - handleH * 0.5f,
        midX + handleW * 0.5f,
        out.bottomCropLineY + handleH * 0.5f);

    // 底部 2x2 Bento 按钮网格: [0]=Copy(主色), [1]=Pin, [2]=Save, [3]=Annotate
    const float footerTop = viewportBottom + 8.0f * s;
    out.footerRect = D2D1::RectF(padX, footerTop, out.panelW - padX, footerTop + footerH);
    const float btnGap = 6.0f * s;
    const float btnW = ((out.footerRect.right - out.footerRect.left) - btnGap) * 0.5f;
    const float btnH = ((out.footerRect.bottom - out.footerRect.top) - btnGap) * 0.5f;
    for (int row = 0; row < 2; ++row) {
        for (int col = 0; col < 2; ++col) {
            const int idx = row * 2 + col;
            const float x0 = out.footerRect.left + static_cast<float>(col) * (btnW + btnGap);
            const float y0 = out.footerRect.top + static_cast<float>(row) * (btnH + btnGap);
            out.actionRects[static_cast<std::size_t>(idx)] = D2D1::RectF(x0, y0, x0 + btnW, y0 + btnH);
        }
    }
    return out;
}

inline int mapDockViewportYToImageRow(
    float y,
    const ScrollDockLayout& layout,
    int fullImgH) noexcept {
    if (fullImgH <= 0) return 0;
    const float h = layout.imageContentRect.bottom - layout.imageContentRect.top;
    if (h <= 0.5f) return 0;
    const float norm = std::clamp((y - layout.imageContentRect.top) / h, 0.0f, 1.0f);
    return std::clamp(static_cast<int>(std::lround(norm * static_cast<float>(fullImgH))), 0, fullImgH);
}

inline ScrollCropRange applyDockCropDrag(
    int activeHandle, // 1=top, 2=bottom
    float pointerY,
    const ScrollDockLayout& layout,
    int fullImgW,
    int fullImgH,
    int curTopRow,
    int curBottomRow) noexcept {
    const int safeW = (std::max)(1, fullImgW);
    const int safeH = (std::max)(1, fullImgH);
    const int effBottom = (curBottomRow > 0 && curBottomRow <= safeH) ? curBottomRow : safeH;
    ScrollCropRange cand{curTopRow, effBottom, 0, safeW};
    const int mappedRow = mapDockViewportYToImageRow(pointerY, layout, safeH);
    if (activeHandle == 1) {
        cand.topRow = mappedRow;
    } else if (activeHandle == 2) {
        cand.bottomRow = mappedRow;
    }
    return ScrollCaptureEditorOverlay::clampScrollCropRange(
        cand, safeW, safeH, ScrollCaptureEditorOverlay::kMinCropDimensionPx, activeHandle);
}

inline ScrollDockHitTarget hitTestScrollDock(
    const ScrollDockLayout& layout,
    float x,
    float y,
    bool cropHandlesInteractive,
    float dpiScale) noexcept {
    auto ptIn = [](const D2D1_RECT_F& r, float px, float py, float pad = 0.0f) noexcept {
        return px >= r.left - pad && px <= r.right + pad &&
               py >= r.top - pad && py <= r.bottom + pad;
    };

    if (layout.showResetBtn && ptIn(layout.resetBtnRect, x, y, 2.0f * dpiScale)) {
        return ScrollDockHitTarget::ResetCrop;
    }

    constexpr std::array<ScrollDockHitTarget, 4> kActionTargets = {
        ScrollDockHitTarget::ActionCopy,
        ScrollDockHitTarget::ActionPin,
        ScrollDockHitTarget::ActionSave,
        ScrollDockHitTarget::ActionAnnotate,
    };
    for (std::size_t i = 0; i < 4; ++i) {
        if (ptIn(layout.actionRects[i], x, y, 0.0f)) {
            return kActionTargets[i];
        }
    }

    if (cropHandlesInteractive && ptIn(layout.viewportRect, x, y, 6.0f * dpiScale)) {
        const float lineHitHalfH = 10.0f * (std::max)(1.0f, dpiScale);
        const bool inX = (x >= layout.viewportRect.left && x <= layout.viewportRect.right);
        const bool nearTop = inX && (std::fabs(y - layout.topCropLineY) <= lineHitHalfH ||
                                     ptIn(layout.topHandleRect, x, y, 4.0f * dpiScale));
        const bool nearBottom = inX && (std::fabs(y - layout.bottomCropLineY) <= lineHitHalfH ||
                                        ptIn(layout.bottomHandleRect, x, y, 4.0f * dpiScale));
        if (nearTop && nearBottom) {
            return (std::fabs(y - layout.topCropLineY) <= std::fabs(y - layout.bottomCropLineY))
                ? ScrollDockHitTarget::CropTopHandle
                : ScrollDockHitTarget::CropBottomHandle;
        }
        if (nearTop) return ScrollDockHitTarget::CropTopHandle;
        if (nearBottom) return ScrollDockHitTarget::CropBottomHandle;
    }

    if (ptIn(layout.viewportRect, x, y, 0.0f)) {
        return ScrollDockHitTarget::Viewport;
    }
    return ScrollDockHitTarget::None;
}

}  // namespace tools3000::capture

#endif  // TOOLS3000_CAPTURE_SCROLLFILMSTRIPDOCKPOLICY_H

#pragma once
// ─────────────────────────────────────────────────────────────────────────────
// ScrollFilmstripDockPolicy.h — 锤子手机 / Picsew / CleanShot X 级长截图胶片舱纯几何契约
//
// 架构职责 (SRP / SSOT / 零窗口依赖):
//   1. 计算侧边实时预览胶片舱的智能停靠位置与清晰宽幅尺寸（默认 276px 高屏自适应），
//      外右 -> 外左 -> 全屏右内缘安全停靠，且永不遮挡悬浮控制栏；
//   2. 统一计算顶栏（实时尺寸 + 重置 + 撤回上帧 + 速度三档切换）、视口（innerPadY = 16*s
//      确保外凸顶/底裁切柄 100% 零截断且绝不遮挡保留区首尾行文字）、全宽裁切线热区、
//      超长图滚出视口时的吸顶/吸底回跳微胶囊及底部 2x2 快捷交付网格布局；
//   3. 提供 60fps 边缘自动滚卷阻尼速率、一键滚回裁切线位置、1:1 高清裁切放大带取样切片
//      边界与智能防出屏坐标计算纯函数，100% 支持离线单元测试，彻底杜绝回归。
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
    JumpToTopCrop = 9,
    JumpToBottomCrop = 10,
    CycleSpeed = 11,
    UndoSegment = 12,
};

struct ScrollDockLayout {
    float panelW = 0.0f;
    float panelH = 0.0f;
    D2D1_RECT_F headerRect{};
    D2D1_RECT_F resetBtnRect{};
    bool showResetBtn = false;
    D2D1_RECT_F undoBtnRect{};
    bool showUndoBtn = false;
    D2D1_RECT_F speedBtnRect{};

    D2D1_RECT_F viewportRect{};
    float innerPadX = 0.0f;
    float innerPadY = 0.0f;
    D2D1_RECT_F imageContentRect{}; // 未裁剪前整张缩略图在内容空间的映射矩形（已应用 scrollOffsetPx）
    float contentHeightPx = 0.0f;
    float maxScrollPx = 0.0f;
    float clampedScrollPx = 0.0f;

    float topCropLineY = 0.0f;
    float bottomCropLineY = 0.0f;
    D2D1_RECT_F topHandleRect{};    // 贴于顶部裁切线上侧（不挡保留区首行文字，且永不被视口裁切）
    D2D1_RECT_F bottomHandleRect{}; // 贴于底部裁切线下侧（不挡保留区末行文字，且永不被视口裁切）

    bool topCropOutOfView = false;
    bool bottomCropOutOfView = false;
    D2D1_RECT_F jumpToTopRect{};
    D2D1_RECT_F jumpToBottomRect{};

    D2D1_RECT_F footerRect{};
    std::array<D2D1_RECT_F, 4> actionRects{}; // [0]=Copy, [1]=Pin, [2]=Save, [3]=Annotate
};

struct ScrollDockPlacement {
    RECT dockRect{};
    bool dockedInsideCapture = false;
};

/// 1:1 高清裁切放大带的逻辑对称切片窗口与原图有效行范围
struct CutLoupeSliceRange {
    int windowTopRow = 0;      // 对称逻辑窗口顶行（可能 < 0，对应图片顶部以外的暗底留白）
    int windowRows = 0;        // 对称逻辑窗口总行数（= halfBandRows * 2，裁切线恒居中于 halfBandRows）
    int srcTopRow = 0;         // 需从拼接原图读取的起始行（含）
    int srcBottomRow = 0;      // 需从拼接原图读取的结束行（不含）
    int dstOffsetRows = 0;     // 实际原图切片贴入逻辑窗口时的顶部行偏移（= srcTopRow - windowTopRow）
    int cutLineInWindow = 0;   // 裁切线在逻辑窗口中的行号（恒等于 halfBandRows）
};

inline bool scrollDockRectsOverlap(const RECT& a, const RECT& b, int pad = 0) noexcept {
    return (a.left - pad < b.right) && (a.right + pad > b.left) &&
           (a.top - pad < b.bottom) && (a.bottom + pad > b.top);
}

/// 根据当前拼接图宽高计算侧边胶片舱的目标逻辑物理尺寸（默认舒展至 276px，高屏宽自适应更清晰）
inline SIZE computeScrollDockTargetSize(
    int fullImgW,
    int fullImgH,
    const RECT& workArea,
    float dpiScale) noexcept {
    const float s = (std::max)(1.0f, dpiScale);
    const int workH = (std::max)(240, static_cast<int>(workArea.bottom - workArea.top));
    const int workW = (std::max)(320, static_cast<int>(workArea.right - workArea.left));

    const int minW = static_cast<int>(std::lround(236.0f * s));
    const int prefW = static_cast<int>(std::lround((workW >= static_cast<int>(std::lround(2200.0f * s))) ? 300.0f * s : 276.0f * s));
    const int maxW = (std::max)(minW, (std::min)(static_cast<int>(std::lround(336.0f * s)), workW / 3));
    const int dockW = std::clamp(prefW, minW, maxW);

    const float chromeH = (38.0f + 16.0f + 78.0f + 12.0f) * s; // 顶栏 + 视口上下留白 + 2x2底栏
    const float minViewportH = 160.0f * s;
    const float maxDockH = (std::min)(static_cast<float>(workH) * 0.76f, 680.0f * s);
    const float maxViewportH = (std::max)(minViewportH, maxDockH - chromeH);

    float desiredViewportH = minViewportH;
    if (fullImgW > 0 && fullImgH > 0) {
        const float imgDrawW = (std::max)(40.0f, static_cast<float>(dockW) - 38.0f * s);
        const float scaledH = static_cast<float>(fullImgH) * (imgDrawW / static_cast<float>(fullImgW));
        desiredViewportH = std::clamp(scaledH + 32.0f * s, minViewportH, maxViewportH);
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

/// 计算胶片舱内部各区域几何、外凸不挡字顶/底裁切柄坐标及越界吸顶/吸底回跳胶囊
inline ScrollDockLayout computeScrollDockLayout(
    float panelW,
    float panelH,
    int fullImgW,
    int fullImgH,
    int cropTopRow,
    int cropBottomRow,
    float scrollOffsetPx,
    bool cropModified,
    float dpiScale,
    bool canUndoSegment = false) noexcept {
    ScrollDockLayout out{};
    const float s = (std::max)(1.0f, dpiScale);
    out.panelW = (std::max)(1.0f, panelW);
    out.panelH = (std::max)(1.0f, panelH);

    const float padX = 10.0f * s;
    const float headerH = 36.0f * s;
    const float footerH = 74.0f * s;
    const float footerBottomPad = 10.0f * s;
    const float viewportTop = headerH + 4.0f * s;
    const float viewportBottom = (std::max)(viewportTop + 56.0f * s, out.panelH - footerH - footerBottomPad - 8.0f * s);

    out.headerRect = D2D1::RectF(padX, 4.0f * s, out.panelW - padX, headerH);
    const float btnH = 22.0f * s;
    const float btnGap = 4.0f * s;
    const float headerMidY = (out.headerRect.top + out.headerRect.bottom) * 0.5f;
    float rightCursor = out.headerRect.right;

    // 顶栏右侧 1：三档调速微胶囊（慢速 / 标准 / 快速）
    const float speedW = 42.0f * s;
    out.speedBtnRect = D2D1::RectF(
        rightCursor - speedW, headerMidY - btnH * 0.5f,
        rightCursor, headerMidY + btnH * 0.5f);
    rightCursor = out.speedBtnRect.left - btnGap;

    // 顶栏右侧 2：撤回末帧精工图标微钮（仅 frameCount >= 2 时启用）
    out.showUndoBtn = canUndoSegment;
    if (out.showUndoBtn) {
        const float undoW = 24.0f * s;
        out.undoBtnRect = D2D1::RectF(
            rightCursor - undoW, headerMidY - btnH * 0.5f,
            rightCursor, headerMidY + btnH * 0.5f);
        rightCursor = out.undoBtnRect.left - btnGap;
    }

    // 顶栏右侧 3：重置首尾裁切按钮（仅裁切被修改后展示）
    out.showResetBtn = cropModified;
    const float resetW = 42.0f * s;
    out.resetBtnRect = D2D1::RectF(
        rightCursor - resetW, headerMidY - btnH * 0.5f,
        rightCursor, headerMidY + btnH * 0.5f);

    // 视口与上下 16*s 安全留白：确保顶/底外凸抓手在 0% / 100% 位置 100% 完整展示，绝不被 PushAxisAlignedClip 切边！
    out.viewportRect = D2D1::RectF(padX, viewportTop, out.panelW - padX, viewportBottom);
    const float vpW = (std::max)(1.0f, out.viewportRect.right - out.viewportRect.left);
    const float vpH = (std::max)(1.0f, out.viewportRect.bottom - out.viewportRect.top);
    out.innerPadX = 8.0f * s;
    const float innerPadRight = 10.0f * s; // 为右侧 3.5px 圆角滚动条预留呼吸空间
    out.innerPadY = 16.0f * s;
    const float usableW = (std::max)(16.0f, vpW - out.innerPadX - innerPadRight);
    const float usableH = (std::max)(16.0f, vpH - out.innerPadY * 2.0f);

    float drawW = usableW;
    float contentH = usableH;
    if (fullImgW > 0 && fullImgH > 0) {
        const float aspect = static_cast<float>(fullImgH) / static_cast<float>(fullImgW);
        contentH = (std::max)(24.0f * s, drawW * aspect);
        // 限制极长图卷轴最大滚动高度，同时提供充裕精度方便拖裁切线
        const float maxScrollableContentH = (std::max)(usableH * 5.0f, 2200.0f * s);
        if (contentH > maxScrollableContentH) {
            contentH = maxScrollableContentH;
        }
    }

    out.contentHeightPx = contentH;
    out.maxScrollPx = (std::max)(0.0f, contentH - usableH);
    out.clampedScrollPx = std::clamp(scrollOffsetPx, 0.0f, out.maxScrollPx);

    const float imgLeft = out.viewportRect.left + out.innerPadX;
    const float imgTop = out.viewportRect.top + out.innerPadY - out.clampedScrollPx;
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

    // 外凸不挡字双耳抓手：
    //   - 顶部裁切柄贴于 topCropLineY 上侧（向被裁/上留白外凸，绝不遮挡保留区首行文字）
    //   - 底部裁切柄贴于 bottomCropLineY 下侧（向被裁/下留白外凸，绝不遮挡保留区末行文字）
    //   - handleH = 14.5*s < innerPadY = 16*s，保证在 0 / fullImgH 极限位置仍 100% 完整落在 viewportRect 内！
    const float handleW = (std::min)(64.0f * s, drawW * 0.48f);
    const float handleH = 14.5f * s;
    const float midX = (out.imageContentRect.left + out.imageContentRect.right) * 0.5f;
    out.topHandleRect = D2D1::RectF(
        midX - handleW * 0.5f,
        out.topCropLineY - handleH,
        midX + handleW * 0.5f,
        out.topCropLineY);
    out.bottomHandleRect = D2D1::RectF(
        midX - handleW * 0.5f,
        out.bottomCropLineY,
        midX + handleW * 0.5f,
        out.bottomCropLineY + handleH);

    // 越界吸顶/吸底一键回跳微胶囊：彻底解决超长图“滚下去摸不到顶柄 / 滚上去摸不到底柄”
    out.topCropOutOfView = (out.topCropLineY < out.viewportRect.top + 4.0f * s);
    out.bottomCropOutOfView = (out.bottomCropLineY > out.viewportRect.bottom - 4.0f * s);
    const float jumpW = (std::min)(vpW - 18.0f * s, 214.0f * s);
    const float jumpH = 24.0f * s;
    const float vpMidX = (out.viewportRect.left + out.viewportRect.right) * 0.5f;
    out.jumpToTopRect = D2D1::RectF(
        vpMidX - jumpW * 0.5f,
        out.viewportRect.top + 6.0f * s,
        vpMidX + jumpW * 0.5f,
        out.viewportRect.top + 6.0f * s + jumpH);
    out.jumpToBottomRect = D2D1::RectF(
        vpMidX - jumpW * 0.5f,
        out.viewportRect.bottom - 6.0f * s - jumpH,
        vpMidX + jumpW * 0.5f,
        out.viewportRect.bottom - 6.0f * s);

    // 底部 2x2 Bento 按钮网格: [0]=Copy(主色), [1]=Pin, [2]=Save, [3]=Annotate
    const float footerTop = viewportBottom + 8.0f * s;
    out.footerRect = D2D1::RectF(padX, footerTop, out.panelW - padX, footerTop + footerH);
    const float actGap = 6.0f * s;
    const float actW = ((out.footerRect.right - out.footerRect.left) - actGap) * 0.5f;
    const float actH = ((out.footerRect.bottom - out.footerRect.top) - actGap) * 0.5f;
    for (int row = 0; row < 2; ++row) {
        for (int col = 0; col < 2; ++col) {
            const int idx = row * 2 + col;
            const float x0 = out.footerRect.left + static_cast<float>(col) * (actW + actGap);
            const float y0 = out.footerRect.top + static_cast<float>(row) * (actH + actGap);
            out.actionRects[static_cast<std::size_t>(idx)] = D2D1::RectF(x0, y0, x0 + actW, y0 + actH);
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

/// 计算拖拽裁切线期间，光标位于视口顶/底 26px 边缘区或拖出视口外时的单帧 (16ms) 平滑阻尼自动滚动步长（px）。
/// 向上滚动返回负值，向下滚动返回正值；位于中间安全区返回 0.0f。
inline float computeDockAutoScrollStepPx(
    float pointerY,
    const D2D1_RECT_F& viewportRect,
    float dpiScale) noexcept {
    const float s = (std::max)(1.0f, dpiScale);
    const float vpH = viewportRect.bottom - viewportRect.top;
    if (vpH <= 4.0f) return 0.0f;

    const float edgeZone = (std::min)(26.0f * s, vpH * 0.25f);
    const float topThreshold = viewportRect.top + edgeZone;
    const float bottomThreshold = viewportRect.bottom - edgeZone;

    auto dampenedSpeed = [&](float depthPx) noexcept -> float {
        // 距边缘越近/拖出越远越快：平滑二次缓动，兼顾慢速精确对行与高速穿梭超长图
        const float norm = std::clamp(depthPx / (edgeZone * 2.2f), 0.0f, 1.0f);
        return (2.8f + 22.0f * norm * norm) * s;
    };

    if (pointerY < topThreshold) {
        return -dampenedSpeed(topThreshold - pointerY);
    }
    if (pointerY > bottomThreshold) {
        return +dampenedSpeed(pointerY - bottomThreshold);
    }
    return 0.0f;
}

/// 计算一键跳转至目标裁切线所在位置的目标 scrollOffsetPx（使目标裁切线居中或置顶/置底可见）
inline float computeDockScrollToRevealRow(
    int targetRow,
    int fullImgH,
    const ScrollDockLayout& layout,
    bool alignToHead = false,
    bool alignToTail = false) noexcept {
    if (layout.maxScrollPx <= 0.5f || fullImgH <= 0 || layout.contentHeightPx <= 0.5f) {
        return 0.0f;
    }
    if (alignToHead && targetRow <= 0) {
        return 0.0f;
    }
    if (alignToTail && targetRow >= fullImgH) {
        return layout.maxScrollPx;
    }
    const float frac = std::clamp(static_cast<float>(targetRow) / static_cast<float>(fullImgH), 0.0f, 1.0f);
    const float rowPosInContent = frac * layout.contentHeightPx;
    const float usableH = (std::max)(16.0f, (layout.viewportRect.bottom - layout.viewportRect.top) - layout.innerPadY * 2.0f);
    const float anchorFrac = alignToHead ? 0.28f : (alignToTail ? 0.72f : 0.50f);
    return std::clamp(rowPosInContent - usableH * anchorFrac, 0.0f, layout.maxScrollPx);
}

/// 计算 1:1 高清裁切放大带的对称逻辑窗口与需从拼接原图读取的有效行边界
inline CutLoupeSliceRange computeCutLoupeSliceRange(
    int cutRow,
    int fullImgH,
    int halfBandRows) noexcept {
    CutLoupeSliceRange out{};
    const int safeHalf = (std::max)(1, halfBandRows);
    const int safeFullH = (std::max)(0, fullImgH);
    const int clampedCut = std::clamp(cutRow, 0, safeFullH);

    out.windowTopRow = clampedCut - safeHalf;
    out.windowRows = safeHalf * 2;
    out.cutLineInWindow = safeHalf;
    out.srcTopRow = std::clamp(out.windowTopRow, 0, safeFullH);
    out.srcBottomRow = std::clamp(clampedCut + safeHalf, out.srcTopRow, safeFullH);
    out.dstOffsetRows = out.srcTopRow - out.windowTopRow;
    return out;
}

/// 计算 1:1 高清裁切放大带的智能防出屏屏幕矩形：
/// 胶片舱靠右（或左侧空间充裕）时紧贴胶片舱左侧弹出，否则紧贴右侧弹出；垂直居中对齐被拖裁切线并严防出屏。
inline RECT computeCutLoupePlacement(
    const RECT& dockScreenRect,
    float cutLineClientY,
    const RECT& workArea,
    int loupeW,
    int loupeH,
    float dpiScale) noexcept {
    const float s = (std::max)(1.0f, dpiScale);
    const int gap = static_cast<int>(std::lround(12.0f * s));
    const int margin = static_cast<int>(std::lround(10.0f * s));
    const int w = (std::max)(60, loupeW);
    const int h = (std::max)(40, loupeH);

    const int dockMidX = (dockScreenRect.left + dockScreenRect.right) / 2;
    const int workMidX = (workArea.left + workArea.right) / 2;
    const bool preferLeft = (dockMidX >= workMidX);

    const int leftCandX = static_cast<int>(dockScreenRect.left) - gap - w;
    const int rightCandX = static_cast<int>(dockScreenRect.right) + gap;
    const bool leftFits = (leftCandX >= static_cast<int>(workArea.left) + margin);
    const bool rightFits = (rightCandX + w <= static_cast<int>(workArea.right) - margin);

    int chosenX = 0;
    if (preferLeft) {
        if (leftFits) {
            chosenX = leftCandX;
        } else if (rightFits) {
            chosenX = rightCandX;
        } else {
            chosenX = std::clamp(leftCandX, static_cast<int>(workArea.left) + margin,
                                 (std::max)(static_cast<int>(workArea.left) + margin,
                                            static_cast<int>(workArea.right) - w - margin));
        }
    } else {
        if (rightFits) {
            chosenX = rightCandX;
        } else if (leftFits) {
            chosenX = leftCandX;
        } else {
            chosenX = std::clamp(rightCandX, static_cast<int>(workArea.left) + margin,
                                 (std::max)(static_cast<int>(workArea.left) + margin,
                                            static_cast<int>(workArea.right) - w - margin));
        }
    }

    const int cutScreenY = static_cast<int>(dockScreenRect.top) + static_cast<int>(std::lround(cutLineClientY));
    const int minY = static_cast<int>(workArea.top) + margin;
    const int maxY = (std::max)(minY, static_cast<int>(workArea.bottom) - h - margin);
    const int chosenY = std::clamp(cutScreenY - h / 2, minY, maxY);
    return RECT{chosenX, chosenY, chosenX + w, chosenY + h};
}

inline ScrollDockHitTarget hitTestScrollDock(
    const ScrollDockLayout& layout,
    float x,
    float y,
    bool cropHandlesInteractive,
    float dpiScale) noexcept {
    const float s = (std::max)(1.0f, dpiScale);
    auto ptIn = [](const D2D1_RECT_F& r, float px, float py, float pad = 0.0f) noexcept {
        return px >= r.left - pad && px <= r.right + pad &&
               py >= r.top - pad && py <= r.bottom + pad;
    };

    if (ptIn(layout.speedBtnRect, x, y, 2.0f * s)) {
        return ScrollDockHitTarget::CycleSpeed;
    }
    if (layout.showUndoBtn && ptIn(layout.undoBtnRect, x, y, 2.0f * s)) {
        return ScrollDockHitTarget::UndoSegment;
    }
    if (layout.showResetBtn && ptIn(layout.resetBtnRect, x, y, 2.0f * s)) {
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

    if (cropHandlesInteractive && ptIn(layout.viewportRect, x, y, 6.0f * s)) {
        // 1. 优先命中越界吸顶/吸底一键回跳微胶囊
        if (layout.topCropOutOfView && ptIn(layout.jumpToTopRect, x, y, 2.0f * s)) {
            return ScrollDockHitTarget::JumpToTopCrop;
        }
        if (layout.bottomCropOutOfView && ptIn(layout.jumpToBottomRect, x, y, 2.0f * s)) {
            return ScrollDockHitTarget::JumpToBottomCrop;
        }

        // 2. 全宽裁切线（imageContentRect.left..right，上下 10px 容差）+ 外凸双耳抓手命中
        const float lineHitHalfH = 10.0f * s;
        const bool inLineX = (x >= layout.imageContentRect.left - 4.0f * s &&
                              x <= layout.imageContentRect.right + 4.0f * s);
        const bool topVisible = !layout.topCropOutOfView &&
                                (layout.topCropLineY <= layout.viewportRect.bottom + lineHitHalfH);
        const bool bottomVisible = !layout.bottomCropOutOfView &&
                                   (layout.bottomCropLineY >= layout.viewportRect.top - lineHitHalfH);

        const bool nearTop = topVisible && (
            (inLineX && std::fabs(y - layout.topCropLineY) <= lineHitHalfH) ||
            ptIn(layout.topHandleRect, x, y, 4.0f * s));
        const bool nearBottom = bottomVisible && (
            (inLineX && std::fabs(y - layout.bottomCropLineY) <= lineHitHalfH) ||
            ptIn(layout.bottomHandleRect, x, y, 4.0f * s));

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

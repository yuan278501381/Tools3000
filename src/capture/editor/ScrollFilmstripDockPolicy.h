#pragma once
// ─────────────────────────────────────────────────────────────────────────────
// ScrollFilmstripDockPolicy.h — 极简无冗余 4 边全景长截图胶片舱纯几何契约
//
// 架构职责 (SRP / SSOT / 零窗口依赖):
//   1. 单一行动中心原则：彻底移除底部冗余 2x2 交付按钮区与顶栏调速按钮，将完整空间
//      归还全景预览画布；顶栏仅保留极简标题、撤销上段图标钮与裁切后才出现的重置微钮；
//   2. 全面支持纵向 (Vertical)、横向 (Horizontal) 与全向 (Omni) 三态自适应形态：
//      - 纵向：右侧/左侧纤长卷轴舱 + 顶/底精工外凸裁切柄 + 越界回跳胶囊；
//      - 横向：底部/顶部宽幅全景舱 + 水平卷轴 + 左/右精工外凸裁切柄 + 左右越界回跳胶囊；
//      - 全向：平衡 2D 全景舱 + 四边全向精工外凸裁切柄（零截断、零压正文）；
//   3. 提供 60fps 边缘自动滚卷阻尼速率、1:1 高清裁切放大带（横向与纵向）取样边界及
//      智能防出屏停靠坐标纯函数，100% 支持离线单元测试。
// ─────────────────────────────────────────────────────────────────────────────

#ifndef TOOLS3000_CAPTURE_SCROLLFILMSTRIPDOCKPOLICY_H
#define TOOLS3000_CAPTURE_SCROLLFILMSTRIPDOCKPOLICY_H

#ifndef NOMINMAX
#define NOMINMAX
#endif

#include "capture/editor/ScrollCaptureEditorOverlay.h"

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
    CropLeftHandle = 13,
    CropRightHandle = 14,
    JumpToLeftCrop = 15,
    JumpToRightCrop = 16,
};

struct ScrollDockLayout {
    float panelW = 0.0f;
    float panelH = 0.0f;
    int dockOrientation = 0; // 0=Vertical, 1=Horizontal, 2=Omni
    bool enableVerticalCrop = true;
    bool enableHorizontalCrop = false;

    D2D1_RECT_F headerRect{};
    D2D1_RECT_F resetBtnRect{};
    bool showResetBtn = false;
    D2D1_RECT_F undoBtnRect{};
    bool showUndoBtn = false;
    bool undoEnabled = false;
    D2D1_RECT_F speedBtnRect{}; // 保留字段兼容旧结构，主速控已收口至主悬浮控制栏

    D2D1_RECT_F viewportRect{};
    float innerPadX = 0.0f;
    float innerPadY = 0.0f;
    D2D1_RECT_F imageContentRect{}; // 未裁剪前整张缩略图在内容空间的映射矩形（已应用 scrollOffsetX/Y）
    float contentWidthPx = 0.0f;
    float contentHeightPx = 0.0f;
    float maxScrollXPx = 0.0f;
    float clampedScrollXPx = 0.0f;
    float maxScrollPx = 0.0f;
    float clampedScrollPx = 0.0f;

    float topCropLineY = 0.0f;
    float bottomCropLineY = 0.0f;
    float leftCropLineX = 0.0f;
    float rightCropLineX = 0.0f;
    D2D1_RECT_F topHandleRect{};
    D2D1_RECT_F bottomHandleRect{};
    D2D1_RECT_F leftHandleRect{};
    D2D1_RECT_F rightHandleRect{};

    bool topCropOutOfView = false;
    bool bottomCropOutOfView = false;
    bool leftCropOutOfView = false;
    bool rightCropOutOfView = false;
    D2D1_RECT_F jumpToTopRect{};
    D2D1_RECT_F jumpToBottomRect{};
    D2D1_RECT_F jumpToLeftRect{};
    D2D1_RECT_F jumpToRightRect{};

    D2D1_RECT_F footerRect{}; // 单一行动中心设计下恒为空，空间 100% 归还画布
    std::array<D2D1_RECT_F, 4> actionRects{};
};

struct ScrollDockPlacement {
    RECT dockRect{};
    bool dockedInsideCapture = false;
};

/// 实时视口雷达在胶片舱客户端坐标中的映射结果（纯几何契约，支持离线单测）
struct ScrollRadarOverlayRect {
    D2D1_RECT_F rect{};
    bool visible = false;
    bool extendedEdgeFlash = false;
};

/// 1:1 高清裁切放大带的逻辑对称切片窗口与原图有效行/列范围
struct CutLoupeSliceRange {
    int windowTopRow = 0;      // 对称逻辑窗口起始坐标（可能 < 0，对应图片边缘以外的留白）
    int windowRows = 0;        // 对称逻辑窗口总跨度（= halfBand * 2，裁切线恒居中）
    int srcTopRow = 0;         // 需从拼接原图读取的起始索引（含）
    int srcBottomRow = 0;      // 需从拼接原图读取的结束索引（不含）
    int dstOffsetRows = 0;     // 实际原图切片贴入逻辑窗口时的偏移（= srcTopRow - windowTopRow）
    int cutLineInWindow = 0;   // 裁切线在逻辑窗口中的位置（恒等于 halfBand）
};

inline bool scrollDockRectsOverlap(const RECT& a, const RECT& b, int pad = 0) noexcept {
    return (a.left - pad < b.right) && (a.right + pad > b.left) &&
           (a.top - pad < b.bottom) && (a.bottom + pad > b.top);
}

inline int scrollModeToDockOrientation(ScrollMode mode) noexcept {
    if (mode == ScrollMode::Horizontal) return 1;
    if (mode == ScrollMode::FreePan) return 2;
    return 0;
}

/// 根据当前拼接图宽高与方向模式计算胶片预览舱的目标物理尺寸（无底栏，画布空间最大化）
inline SIZE computeScrollDockTargetSize(
    int fullImgW,
    int fullImgH,
    const RECT& workArea,
    float dpiScale,
    int dockOrientation = 0) noexcept {
    const float s = (std::max)(1.0f, dpiScale);
    const int workH = (std::max)(240, static_cast<int>(workArea.bottom - workArea.top));
    const int workW = (std::max)(320, static_cast<int>(workArea.right - workArea.left));
    const float headerChromeH = (32.0f + 16.0f) * s; // 精简顶栏 + 底部圆角边距

    if (dockOrientation == 1) {
        // 横向宽幅胶片舱：宽舒展示宽表/横幅，上下克制不挡正文
        const int minW = static_cast<int>(std::lround(300.0f * s));
        const int maxW = (std::max)(minW, (std::min)(static_cast<int>(std::lround(560.0f * s)), (workW * 56) / 100));
        const float minVpH = 128.0f * s;
        const float maxVpH = (std::min)(static_cast<float>(workH) * 0.30f, 240.0f * s);
        float desiredVpH = 164.0f * s;
        float desiredW = static_cast<float>(maxW);
        if (fullImgW > 0 && fullImgH > 0) {
            const float aspect = static_cast<float>(fullImgW) / static_cast<float>(fullImgH);
            desiredVpH = std::clamp(176.0f * s, minVpH, (std::max)(minVpH, maxVpH));
            const float idealContentW = (desiredVpH - 24.0f * s) * aspect + 52.0f * s;
            desiredW = std::clamp(idealContentW, static_cast<float>(minW), static_cast<float>(maxW));
        }
        return SIZE{
            std::clamp(static_cast<int>(std::lround(desiredW)), minW, maxW),
            static_cast<int>(std::lround(headerChromeH + desiredVpH))
        };
    }

    if (dockOrientation == 2) {
        // 全向 2D 全景胶片舱：方正均衡，方便观察四边扩展与四边裁切
        const int minW = static_cast<int>(std::lround(268.0f * s));
        const int maxW = (std::max)(minW, (std::min)(static_cast<int>(std::lround(420.0f * s)), (workW * 38) / 100));
        const float minVpH = 190.0f * s;
        const float maxDockH = (std::min)(static_cast<float>(workH) * 0.64f, 480.0f * s);
        const float maxVpH = (std::max)(minVpH, maxDockH - headerChromeH);
        int dockW = std::clamp(static_cast<int>(std::lround(340.0f * s)), minW, maxW);
        float desiredVpH = 260.0f * s;
        if (fullImgW > 0 && fullImgH > 0) {
            const float aspect = static_cast<float>(fullImgH) / static_cast<float>(fullImgW);
            const float drawW = (std::max)(60.0f, static_cast<float>(dockW) - 52.0f * s);
            desiredVpH = std::clamp(drawW * aspect + 34.0f * s, minVpH, maxVpH);
        }
        return SIZE{
            dockW,
            static_cast<int>(std::lround(headerChromeH + desiredVpH))
        };
    }

    // 默认纵向纤长胶片舱
    const int minW = static_cast<int>(std::lround(236.0f * s));
    const int prefW = static_cast<int>(std::lround((workW >= static_cast<int>(std::lround(2200.0f * s))) ? 296.0f * s : 268.0f * s));
    const int maxW = (std::max)(minW, (std::min)(static_cast<int>(std::lround(332.0f * s)), workW / 3));
    const int dockW = std::clamp(prefW, minW, maxW);

    const float minViewportH = 176.0f * s;
    const float maxDockH = (std::min)(static_cast<float>(workH) * 0.78f, 700.0f * s);
    const float maxViewportH = (std::max)(minViewportH, maxDockH - headerChromeH);

    float desiredViewportH = minViewportH;
    if (fullImgW > 0 && fullImgH > 0) {
        const float imgDrawW = (std::max)(40.0f, static_cast<float>(dockW) - 36.0f * s);
        const float scaledH = static_cast<float>(fullImgH) * (imgDrawW / static_cast<float>(fullImgW));
        desiredViewportH = std::clamp(scaledH + 34.0f * s, minViewportH, maxViewportH);
    }

    const int dockH = std::clamp(
        static_cast<int>(std::lround(headerChromeH + desiredViewportH)),
        static_cast<int>(std::lround(headerChromeH + minViewportH)),
        (std::max)(static_cast<int>(std::lround(headerChromeH + minViewportH)),
                   static_cast<int>(std::lround(maxDockH))));
    return SIZE{dockW, dockH};
}

/// 智能选择胶片舱屏幕位置：纵向优先外右->外左->右内缘；横向优先外下->外上->外右->底内缘；严防遮挡悬浮控制栏
inline ScrollDockPlacement computeScrollDockPlacement(
    const RECT& captureRect,
    const RECT& workArea,
    const RECT& controlBarRect,
    int dockW,
    int dockH,
    float dpiScale,
    int dockOrientation = 0) noexcept {
    const float s = (std::max)(1.0f, dpiScale);
    const int gap = static_cast<int>(std::lround(14.0f * s));
    const int margin = static_cast<int>(std::lround(12.0f * s));
    const int ctrlPad = static_cast<int>(std::lround(8.0f * s));
    const bool hasCtrl = (controlBarRect.right > controlBarRect.left && controlBarRect.bottom > controlBarRect.top);

    auto clampX = [&](int x) -> int {
        const int minX = static_cast<int>(workArea.left) + margin;
        const int maxX = (std::max)(minX, static_cast<int>(workArea.right) - dockW - margin);
        return std::clamp(x, minX, maxX);
    };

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

    if (dockOrientation == 1) {
        // 横向宽幅模式优先停靠在选区外下方或外上方（避开悬浮控制栏）
        const int prefX = clampX(static_cast<int>(captureRect.left));
        const int belowY = static_cast<int>(captureRect.bottom) + gap;
        if (belowY + dockH + margin <= static_cast<int>(workArea.bottom)) {
            RECT cand{prefX, belowY, prefX + dockW, belowY + dockH};
            if (!hasCtrl || !scrollDockRectsOverlap(cand, controlBarRect, ctrlPad)) {
                return {cand, false};
            }
            // 若下方紧邻控制栏，尝试放在控制栏正下方
            const int belowCtrlY = static_cast<int>(controlBarRect.bottom) + ctrlPad;
            if (belowCtrlY + dockH + margin <= static_cast<int>(workArea.bottom)) {
                RECT cand2{prefX, belowCtrlY, prefX + dockW, belowCtrlY + dockH};
                if (!scrollDockRectsOverlap(cand2, captureRect, 2) &&
                    !scrollDockRectsOverlap(cand2, controlBarRect, ctrlPad)) {
                    return {cand2, false};
                }
            }
        }
        const int aboveY = static_cast<int>(captureRect.top) - gap - dockH;
        if (aboveY >= static_cast<int>(workArea.top) + margin) {
            RECT cand{prefX, aboveY, prefX + dockW, aboveY + dockH};
            if (!hasCtrl || !scrollDockRectsOverlap(cand, controlBarRect, ctrlPad)) {
                return {cand, false};
            }
        }
    }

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

    // 3. 全屏/超宽选区兜底：右内缘安全停靠（启用 WDA_EXCLUDEFROMCAPTURE，0 像素自污染）
    const int insideRightX = clampX(static_cast<int>(workArea.right) - dockW - margin);
    int insideY = clampY(static_cast<int>(workArea.top) + margin);
    RECT fallback{insideRightX, insideY, insideRightX + dockW, insideY + dockH};
    if (hasCtrl && scrollDockRectsOverlap(fallback, controlBarRect, ctrlPad)) {
        const int aboveY = (std::max)(static_cast<int>(workArea.top) + margin,
                                      static_cast<int>(controlBarRect.top) - dockH - ctrlPad);
        fallback = RECT{insideRightX, aboveY, insideRightX + dockW, aboveY + dockH};
    }
    return {fallback, true};
}

/// 计算极简胶片舱内部区域、4 边精工外凸裁切柄及越界回跳微胶囊布局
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
    bool canUndoSegment = false,
    int cropLeftCol = 0,
    int cropRightCol = 0,
    float scrollOffsetXPx = 0.0f,
    int dockOrientation = 0) noexcept {
    ScrollDockLayout out{};
    const float s = (std::max)(1.0f, dpiScale);
    out.panelW = (std::max)(1.0f, panelW);
    out.panelH = (std::max)(1.0f, panelH);
    out.dockOrientation = dockOrientation;
    out.enableVerticalCrop = (dockOrientation != 1);
    out.enableHorizontalCrop = (dockOrientation == 1 || dockOrientation == 2);

    const float padX = 8.0f * s;
    const float headerH = 32.0f * s;
    const float bottomPad = 8.0f * s;
    const float viewportTop = headerH + 2.0f * s;
    const float viewportBottom = (std::max)(viewportTop + 56.0f * s, out.panelH - bottomPad);

    out.headerRect = D2D1::RectF(padX, 3.0f * s, out.panelW - padX, headerH);
    const float btnH = 22.0f * s;
    const float btnGap = 4.0f * s;
    const float headerMidY = (out.headerRect.top + out.headerRect.bottom) * 0.5f;
    float rightCursor = out.headerRect.right;

    // 顶栏右侧 1：精工撤销上段微钮（常驻可见；可撤销时高亮，不可撤销时柔和置灰）
    out.showUndoBtn = true;
    out.undoEnabled = canUndoSegment;
    {
        const float undoW = 24.0f * s;
        out.undoBtnRect = D2D1::RectF(
            rightCursor - undoW, headerMidY - btnH * 0.5f,
            rightCursor, headerMidY + btnH * 0.5f);
        rightCursor = out.undoBtnRect.left - btnGap;
    }

    // 顶栏右侧 2：重置裁切微钮（仅当四边任意裁切 > 0 时按需浮现）
    out.showResetBtn = cropModified;
    if (out.showResetBtn) {
        const float resetW = 24.0f * s;
        out.resetBtnRect = D2D1::RectF(
            rightCursor - resetW, headerMidY - btnH * 0.5f,
            rightCursor, headerMidY + btnH * 0.5f);
    }

    // 中央全视野胶片视口（底栏已移除，空间 100% 归还全景预览）
    out.viewportRect = D2D1::RectF(padX, viewportTop, out.panelW - padX, viewportBottom);
    const float vpW = (std::max)(1.0f, out.viewportRect.right - out.viewportRect.left);
    const float vpH = (std::max)(1.0f, out.viewportRect.bottom - out.viewportRect.top);

    out.innerPadX = out.enableHorizontalCrop ? (15.0f * s) : (8.0f * s);
    const float innerPadRight = out.enableHorizontalCrop ? (15.0f * s) : (10.0f * s);
    out.innerPadY = out.enableVerticalCrop ? (15.0f * s) : (10.0f * s);
    const float innerPadBottom = out.enableVerticalCrop ? (15.0f * s) : (12.0f * s);

    const float usableW = (std::max)(16.0f, vpW - out.innerPadX - innerPadRight);
    const float usableH = (std::max)(16.0f, vpH - out.innerPadY - innerPadBottom);

    float drawW = usableW;
    float drawH = usableH;
    if (fullImgW > 0 && fullImgH > 0) {
        if (dockOrientation == 1) {
            // 横向模式：按视口高度等比映射，宽度自由延伸支持水平卷轴
            const float aspectW = static_cast<float>(fullImgW) / static_cast<float>(fullImgH);
            drawH = usableH;
            drawW = (std::max)(24.0f * s, drawH * aspectW);
            const float maxScrollableW = (std::max)(usableW * 5.0f, 2200.0f * s);
            if (drawW > maxScrollableW) drawW = maxScrollableW;
        } else if (dockOrientation == 2) {
            // 全向 2D 模式：优先完整适配视口；若长宽比悬殊则保底可读尺度并允许双向滚动
            const float scaleFit = (std::min)(usableW / static_cast<float>(fullImgW),
                                              usableH / static_cast<float>(fullImgH));
            const float minReadableScale = (std::max)(scaleFit,
                (std::min)(usableW, usableH) / (std::max)(1.0f, (std::min)(static_cast<float>(fullImgW), static_cast<float>(fullImgH))) * 0.42f);
            const float effScale = (std::max)(scaleFit, (std::min)(minReadableScale, 1.0f));
            drawW = (std::max)(24.0f * s, static_cast<float>(fullImgW) * effScale);
            drawH = (std::max)(24.0f * s, static_cast<float>(fullImgH) * effScale);
            const float maxDim = (std::max)((std::max)(usableW, usableH) * 4.0f, 1800.0f * s);
            if (drawW > maxDim) {
                drawH *= maxDim / drawW;
                drawW = maxDim;
            }
            if (drawH > maxDim) {
                drawW *= maxDim / drawH;
                drawH = maxDim;
            }
        } else {
            // 纵向模式：按视口宽度等比映射，高度自由延伸支持垂直卷轴
            const float aspectH = static_cast<float>(fullImgH) / static_cast<float>(fullImgW);
            drawW = usableW;
            drawH = (std::max)(24.0f * s, drawW * aspectH);
            const float maxScrollableH = (std::max)(usableH * 5.0f, 2200.0f * s);
            if (drawH > maxScrollableH) drawH = maxScrollableH;
        }
    }

    out.contentWidthPx = drawW;
    out.contentHeightPx = drawH;
    out.maxScrollXPx = (std::max)(0.0f, drawW - usableW);
    out.clampedScrollXPx = std::clamp(scrollOffsetXPx, 0.0f, out.maxScrollXPx);
    out.maxScrollPx = (std::max)(0.0f, drawH - usableH);
    out.clampedScrollPx = std::clamp(scrollOffsetPx, 0.0f, out.maxScrollPx);

    const float centerPadX = (drawW < usableW) ? ((usableW - drawW) * 0.5f) : 0.0f;
    const float centerPadY = (drawH < usableH && dockOrientation != 0) ? ((usableH - drawH) * 0.5f) : 0.0f;
    const float imgLeft = out.viewportRect.left + out.innerPadX + centerPadX - out.clampedScrollXPx;
    const float imgTop = out.viewportRect.top + out.innerPadY + centerPadY - out.clampedScrollPx;
    out.imageContentRect = D2D1::RectF(imgLeft, imgTop, imgLeft + drawW, imgTop + drawH);

    const int safeFullW = (std::max)(1, fullImgW);
    const int safeFullH = (std::max)(1, fullImgH);
    const int effTop = std::clamp(cropTopRow, 0, safeFullH);
    const int effBottom = (cropBottomRow > 0 && cropBottomRow <= safeFullH)
        ? std::clamp(cropBottomRow, effTop, safeFullH) : safeFullH;
    const int effLeft = std::clamp(cropLeftCol, 0, safeFullW);
    const int effRight = (cropRightCol > 0 && cropRightCol <= safeFullW)
        ? std::clamp(cropRightCol, effLeft, safeFullW) : safeFullW;

    out.topCropLineY = out.imageContentRect.top + (static_cast<float>(effTop) / static_cast<float>(safeFullH)) * drawH;
    out.bottomCropLineY = out.imageContentRect.top + (static_cast<float>(effBottom) / static_cast<float>(safeFullH)) * drawH;
    out.leftCropLineX = out.imageContentRect.left + (static_cast<float>(effLeft) / static_cast<float>(safeFullW)) * drawW;
    out.rightCropLineX = out.imageContentRect.left + (static_cast<float>(effRight) / static_cast<float>(safeFullW)) * drawW;

    // 精工低矮外凸裁切柄：厚度 11.5*s < innerPad (15*s)，0% / 100% 边界零截断且绝不遮挡保留区正文
    const float hTabW = (std::min)(48.0f * s, drawW * 0.42f);
    const float hTabH = 11.5f * s;
    const float midX = std::clamp((out.leftCropLineX + out.rightCropLineX) * 0.5f,
                                  out.viewportRect.left + hTabW * 0.5f + 4.0f * s,
                                  (std::max)(out.viewportRect.left + hTabW * 0.5f + 4.0f * s,
                                             out.viewportRect.right - hTabW * 0.5f - 4.0f * s));
    out.topHandleRect = D2D1::RectF(midX - hTabW * 0.5f, out.topCropLineY - hTabH,
                                    midX + hTabW * 0.5f, out.topCropLineY);
    out.bottomHandleRect = D2D1::RectF(midX - hTabW * 0.5f, out.bottomCropLineY,
                                       midX + hTabW * 0.5f, out.bottomCropLineY + hTabH);

    const float vTabW = 11.5f * s;
    const float vTabH = (std::min)(48.0f * s, drawH * 0.42f);
    const float midY = std::clamp((out.topCropLineY + out.bottomCropLineY) * 0.5f,
                                  out.viewportRect.top + vTabH * 0.5f + 4.0f * s,
                                  (std::max)(out.viewportRect.top + vTabH * 0.5f + 4.0f * s,
                                             out.viewportRect.bottom - vTabH * 0.5f - 4.0f * s));
    out.leftHandleRect = D2D1::RectF(out.leftCropLineX - vTabW, midY - vTabH * 0.5f,
                                     out.leftCropLineX, midY + vTabH * 0.5f);
    out.rightHandleRect = D2D1::RectF(out.rightCropLineX, midY - vTabH * 0.5f,
                                      out.rightCropLineX + vTabW, midY + vTabH * 0.5f);

    // 越界回跳微胶囊（纵向顶/底 + 横向左/右）
    out.topCropOutOfView = out.enableVerticalCrop && (out.topCropLineY < out.viewportRect.top + 4.0f * s);
    out.bottomCropOutOfView = out.enableVerticalCrop && (out.bottomCropLineY > out.viewportRect.bottom - 4.0f * s);
    out.leftCropOutOfView = out.enableHorizontalCrop && (out.leftCropLineX < out.viewportRect.left + 4.0f * s);
    out.rightCropOutOfView = out.enableHorizontalCrop && (out.rightCropLineX > out.viewportRect.right - 4.0f * s);

    const float jumpW = (std::min)(vpW - 18.0f * s, 196.0f * s);
    const float jumpH = 22.0f * s;
    const float vpMidX = (out.viewportRect.left + out.viewportRect.right) * 0.5f;
    const float vpMidY = (out.viewportRect.top + out.viewportRect.bottom) * 0.5f;
    out.jumpToTopRect = D2D1::RectF(vpMidX - jumpW * 0.5f, out.viewportRect.top + 6.0f * s,
                                    vpMidX + jumpW * 0.5f, out.viewportRect.top + 6.0f * s + jumpH);
    out.jumpToBottomRect = D2D1::RectF(vpMidX - jumpW * 0.5f, out.viewportRect.bottom - 6.0f * s - jumpH,
                                       vpMidX + jumpW * 0.5f, out.viewportRect.bottom - 6.0f * s);

    const float hJumpW = 24.0f * s;
    const float hJumpH = (std::min)(vpH - 20.0f * s, 68.0f * s);
    out.jumpToLeftRect = D2D1::RectF(out.viewportRect.left + 5.0f * s, vpMidY - hJumpH * 0.5f,
                                     out.viewportRect.left + 5.0f * s + hJumpW, vpMidY + hJumpH * 0.5f);
    out.jumpToRightRect = D2D1::RectF(out.viewportRect.right - 5.0f * s - hJumpW, vpMidY - hJumpH * 0.5f,
                                      out.viewportRect.right - 5.0f * s, vpMidY + hJumpH * 0.5f);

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

inline int mapDockViewportXToImageCol(
    float x,
    const ScrollDockLayout& layout,
    int fullImgW) noexcept {
    if (fullImgW <= 0) return 0;
    const float w = layout.imageContentRect.right - layout.imageContentRect.left;
    if (w <= 0.5f) return 0;
    const float norm = std::clamp((x - layout.imageContentRect.left) / w, 0.0f, 1.0f);
    return std::clamp(static_cast<int>(std::lround(norm * static_cast<float>(fullImgW))), 0, fullImgW);
}

/// 将引擎实时视口雷达像素坐标精确映射到胶片舱内容空间（供迷你地图追踪框绘制与离线单测）
inline ScrollRadarOverlayRect computeDockViewportRadarRect(
    const ScrollDockLayout& layout,
    const ScrollViewportRadar& radar) noexcept {
    ScrollRadarOverlayRect out{};
    if (!radar.valid || radar.canvasWidth <= 0 || radar.canvasHeight <= 0 ||
        radar.viewWidth <= 0 || radar.viewHeight <= 0) {
        return out;
    }
    const float contentW = layout.imageContentRect.right - layout.imageContentRect.left;
    const float contentH = layout.imageContentRect.bottom - layout.imageContentRect.top;
    if (contentW <= 1.0f || contentH <= 1.0f) {
        return out;
    }

    const float scaleX = contentW / static_cast<float>(radar.canvasWidth);
    const float scaleY = contentH / static_cast<float>(radar.canvasHeight);
    constexpr float kMinRadarDimPx = 6.0f;

    float rx0 = layout.imageContentRect.left + static_cast<float>(radar.viewX) * scaleX;
    float ry0 = layout.imageContentRect.top + static_cast<float>(radar.viewY) * scaleY;
    float rw = (std::max)(kMinRadarDimPx, static_cast<float>(radar.viewWidth) * scaleX);
    float rh = (std::max)(kMinRadarDimPx, static_cast<float>(radar.viewHeight) * scaleY);
    if (rw > contentW) rw = contentW;
    if (rh > contentH) rh = contentH;

    rx0 = std::clamp(rx0, layout.imageContentRect.left,
                     (std::max)(layout.imageContentRect.left, layout.imageContentRect.right - rw));
    ry0 = std::clamp(ry0, layout.imageContentRect.top,
                     (std::max)(layout.imageContentRect.top, layout.imageContentRect.bottom - rh));

    out.rect = D2D1::RectF(rx0, ry0, rx0 + rw, ry0 + rh);
    out.visible = true;
    out.extendedEdgeFlash = radar.extendedEdgeFlash;
    return out;
}

/// 胶片舱自动跟随视口偏移计算结果（纯几何契约，供 renderDock 与离线单测共用）
struct ScrollDockAutoFollowResult {
    float scrollOffsetXPx = 0.0f;
    float scrollOffsetYPx = 0.0f;
};

/// 纯函数状态机：判断视口雷达是否发生真实视口平移或画布扩边（排除纯脉冲动画 extendedEdgeFlash 熄灭）
inline bool hasDockRadarViewportMoved(
    const ScrollViewportRadar& prev,
    const ScrollViewportRadar& curr) noexcept {
    return curr.valid && prev.valid &&
           (curr.viewX != prev.viewX ||
            curr.viewY != prev.viewY ||
            curr.canvasWidth != prev.canvasWidth ||
            curr.canvasHeight != prev.canvasHeight);
}

/// 纯函数裁切同步策略：当顶部/左侧前插导致画布增长且引擎已同步平移 pendingCropRect 时，
/// 仅当更新前底/右裁切线原本就贴在旧边缘时才随画布扩展，绝不抹除用户已手动裁切的底/右边
inline ScrollCropRange syncDockCropAfterEngineUpdate(
    ScrollCropRange currentDockCrop,
    int prevFullW,
    int prevFullH,
    int nextFullW,
    int nextFullH,
    const ScrollCropRect& engineCrop,
    bool isDraggingHandle) noexcept {
    const bool wasBottomAtEdge = (prevFullH > 0 && currentDockCrop.bottomRow >= prevFullH);
    const bool wasRightAtEdge = (prevFullW > 0 && currentDockCrop.rightCol >= prevFullW);

    ScrollCropRange next = currentDockCrop;
    if (!isDraggingHandle &&
        (engineCrop.topRow > 0 || engineCrop.bottomRow > 0 ||
         engineCrop.leftCol > 0 || engineCrop.rightCol > 0)) {
        next.topRow = engineCrop.topRow;
        if (engineCrop.bottomRow > 0) next.bottomRow = engineCrop.bottomRow;
        next.leftCol = engineCrop.leftCol;
        if (engineCrop.rightCol > 0) next.rightCol = engineCrop.rightCol;
    }
    if (wasBottomAtEdge) {
        next.bottomRow = nextFullH;
    }
    if (wasRightAtEdge) {
        next.rightCol = nextFullW;
    }
    return ScrollCaptureEditorOverlay::clampScrollCropRange(
        next, (std::max)(1, nextFullW), (std::max)(1, nextFullH));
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

inline ScrollCropRange applyDockCropDrag4Edge(
    int activeHandle, // 1=top, 2=bottom, 3=left, 4=right
    float pointerX,
    float pointerY,
    const ScrollDockLayout& layout,
    int fullImgW,
    int fullImgH,
    ScrollCropRange cur) noexcept {
    const int safeW = (std::max)(1, fullImgW);
    const int safeH = (std::max)(1, fullImgH);
    if (cur.bottomRow <= 0 || cur.bottomRow > safeH) cur.bottomRow = safeH;
    if (cur.rightCol <= 0 || cur.rightCol > safeW) cur.rightCol = safeW;
    if (activeHandle == 1) {
        cur.topRow = mapDockViewportYToImageRow(pointerY, layout, safeH);
    } else if (activeHandle == 2) {
        cur.bottomRow = mapDockViewportYToImageRow(pointerY, layout, safeH);
    } else if (activeHandle == 3) {
        cur.leftCol = mapDockViewportXToImageCol(pointerX, layout, safeW);
    } else if (activeHandle == 4) {
        cur.rightCol = mapDockViewportXToImageCol(pointerX, layout, safeW);
    }
    return ScrollCaptureEditorOverlay::clampScrollCropRange(
        cur, safeW, safeH, ScrollCaptureEditorOverlay::kMinCropDimensionPx, activeHandle);
}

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
        const float norm = std::clamp(depthPx / (edgeZone * 2.2f), 0.0f, 1.0f);
        return (2.8f + 22.0f * norm * norm) * s;
    };

    if (pointerY < topThreshold) return -dampenedSpeed(topThreshold - pointerY);
    if (pointerY > bottomThreshold) return +dampenedSpeed(pointerY - bottomThreshold);
    return 0.0f;
}

inline float computeDockAutoScrollStepXPx(
    float pointerX,
    const D2D1_RECT_F& viewportRect,
    float dpiScale) noexcept {
    const float s = (std::max)(1.0f, dpiScale);
    const float vpW = viewportRect.right - viewportRect.left;
    if (vpW <= 4.0f) return 0.0f;

    const float edgeZone = (std::min)(28.0f * s, vpW * 0.25f);
    const float leftThreshold = viewportRect.left + edgeZone;
    const float rightThreshold = viewportRect.right - edgeZone;

    auto dampenedSpeed = [&](float depthPx) noexcept -> float {
        const float norm = std::clamp(depthPx / (edgeZone * 2.2f), 0.0f, 1.0f);
        return (2.8f + 22.0f * norm * norm) * s;
    };

    if (pointerX < leftThreshold) return -dampenedSpeed(leftThreshold - pointerX);
    if (pointerX > rightThreshold) return +dampenedSpeed(pointerX - rightThreshold);
    return 0.0f;
}

inline float computeDockScrollToRevealRow(
    int targetRow,
    int fullImgH,
    const ScrollDockLayout& layout,
    bool alignToHead = false,
    bool alignToTail = false) noexcept {
    if (layout.maxScrollPx <= 0.5f || fullImgH <= 0 || layout.contentHeightPx <= 0.5f) {
        return 0.0f;
    }
    if (alignToHead && targetRow <= 0) return 0.0f;
    if (alignToTail && targetRow >= fullImgH) return layout.maxScrollPx;
    const float frac = std::clamp(static_cast<float>(targetRow) / static_cast<float>(fullImgH), 0.0f, 1.0f);
    const float rowPosInContent = frac * layout.contentHeightPx;
    const float usableH = (std::max)(16.0f, (layout.viewportRect.bottom - layout.viewportRect.top) - layout.innerPadY * 2.0f);
    const float anchorFrac = alignToHead ? 0.28f : (alignToTail ? 0.72f : 0.50f);
    return std::clamp(rowPosInContent - usableH * anchorFrac, 0.0f, layout.maxScrollPx);
}

inline float computeDockScrollToRevealCol(
    int targetCol,
    int fullImgW,
    const ScrollDockLayout& layout,
    bool alignToHead = false,
    bool alignToTail = false) noexcept {
    if (layout.maxScrollXPx <= 0.5f || fullImgW <= 0 || layout.contentWidthPx <= 0.5f) {
        return 0.0f;
    }
    if (alignToHead && targetCol <= 0) return 0.0f;
    if (alignToTail && targetCol >= fullImgW) return layout.maxScrollXPx;
    const float frac = std::clamp(static_cast<float>(targetCol) / static_cast<float>(fullImgW), 0.0f, 1.0f);
    const float colPosInContent = frac * layout.contentWidthPx;
    const float usableW = (std::max)(16.0f, (layout.viewportRect.right - layout.viewportRect.left) - layout.innerPadX * 2.0f);
    const float anchorFrac = alignToHead ? 0.28f : (alignToTail ? 0.72f : 0.50f);
    return std::clamp(colPosInContent - usableW * anchorFrac, 0.0f, layout.maxScrollXPx);
}

/// 根据最新视口雷达与初步布局计算自动跟随滚动偏移：
/// - 雷达位于顶部/左侧边缘（<= 8px）时贴边显示，便于观察反向越顶/越左补帧；
/// - 雷达位于底部/右侧边缘（距边 <= 8px）时贴底/贴右；
/// - 雷达位于画布中部回看时平滑居中揭示雷达所在区；
/// - 无有效雷达时回退贴底/贴右。
inline ScrollDockAutoFollowResult computeDockAutoFollowScrollOffsets(
    const ScrollDockLayout& prelim,
    const ScrollViewportRadar& radar) noexcept {
    ScrollDockAutoFollowResult out{};
    if (radar.valid && radar.canvasHeight > radar.viewHeight + 2 && prelim.maxScrollPx > 1.0f) {
        const int radarCenterY = radar.viewY + radar.viewHeight / 2;
        if (radar.viewY <= 8) {
            out.scrollOffsetYPx = 0.0f;
        } else if (radar.viewY + radar.viewHeight >= radar.canvasHeight - 8) {
            out.scrollOffsetYPx = prelim.maxScrollPx;
        } else {
            out.scrollOffsetYPx = computeDockScrollToRevealRow(
                radarCenterY, radar.canvasHeight, prelim, false, false);
        }
    } else {
        out.scrollOffsetYPx = prelim.maxScrollPx;
    }

    if (radar.valid && radar.canvasWidth > radar.viewWidth + 2 && prelim.maxScrollXPx > 1.0f) {
        const int radarCenterX = radar.viewX + radar.viewWidth / 2;
        if (radar.viewX <= 8) {
            out.scrollOffsetXPx = 0.0f;
        } else if (radar.viewX + radar.viewWidth >= radar.canvasWidth - 8) {
            out.scrollOffsetXPx = prelim.maxScrollXPx;
        } else {
            out.scrollOffsetXPx = computeDockScrollToRevealCol(
                radarCenterX, radar.canvasWidth, prelim, false, false);
        }
    } else {
        out.scrollOffsetXPx = prelim.maxScrollXPx;
    }
    return out;
}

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

/// 横向 1:1 高清裁切放大带（顶/底裁切线）：紧贴胶片舱左侧或右侧弹出，垂直对齐裁切线防出屏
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
        if (leftFits) chosenX = leftCandX;
        else if (rightFits) chosenX = rightCandX;
        else chosenX = std::clamp(leftCandX, static_cast<int>(workArea.left) + margin,
                                  (std::max)(static_cast<int>(workArea.left) + margin,
                                             static_cast<int>(workArea.right) - w - margin));
    } else {
        if (rightFits) chosenX = rightCandX;
        else if (leftFits) chosenX = leftCandX;
        else chosenX = std::clamp(rightCandX, static_cast<int>(workArea.left) + margin,
                                  (std::max)(static_cast<int>(workArea.left) + margin,
                                             static_cast<int>(workArea.right) - w - margin));
    }

    const int cutScreenY = static_cast<int>(dockScreenRect.top) + static_cast<int>(std::lround(cutLineClientY));
    const int minY = static_cast<int>(workArea.top) + margin;
    const int maxY = (std::max)(minY, static_cast<int>(workArea.bottom) - h - margin);
    const int chosenY = std::clamp(cutScreenY - h / 2, minY, maxY);
    return RECT{chosenX, chosenY, chosenX + w, chosenY + h};
}

/// 纵向 1:1 高清裁切放大带（左/右裁切线）：优先贴于胶片舱正上方或正下方，水平居中对齐裁切线防出屏
inline RECT computeCutLoupePlacementVerticalEdge(
    const RECT& dockScreenRect,
    float cutLineClientX,
    const RECT& workArea,
    int loupeW,
    int loupeH,
    float dpiScale) noexcept {
    const float s = (std::max)(1.0f, dpiScale);
    const int gap = static_cast<int>(std::lround(12.0f * s));
    const int margin = static_cast<int>(std::lround(10.0f * s));
    const int w = (std::max)(80, loupeW);
    const int h = (std::max)(120, loupeH);

    const int cutScreenX = static_cast<int>(dockScreenRect.left) + static_cast<int>(std::lround(cutLineClientX));
    const int minX = static_cast<int>(workArea.left) + margin;
    const int maxX = (std::max)(minX, static_cast<int>(workArea.right) - w - margin);
    const int chosenX = std::clamp(cutScreenX - w / 2, minX, maxX);

    const int aboveY = static_cast<int>(dockScreenRect.top) - gap - h;
    const int belowY = static_cast<int>(dockScreenRect.bottom) + gap;
    const bool aboveFits = (aboveY >= static_cast<int>(workArea.top) + margin);
    const bool belowFits = (belowY + h <= static_cast<int>(workArea.bottom) - margin);

    if (aboveFits) {
        return RECT{chosenX, aboveY, chosenX + w, aboveY + h};
    }
    if (belowFits) {
        return RECT{chosenX, belowY, chosenX + w, belowY + h};
    }
    // 垂直空间不足时退回侧边停靠
    const float dockMidClientY = static_cast<float>(dockScreenRect.bottom - dockScreenRect.top) * 0.5f;
    return computeCutLoupePlacement(dockScreenRect, dockMidClientY, workArea, w, h, dpiScale);
}

inline ScrollDockHitTarget hitTestScrollDock(
    const ScrollDockLayout& layout,
    float x,
    float y,
    bool cropHandlesInteractive,
    float dpiScale) noexcept {
    const float s = (std::max)(1.0f, dpiScale);
    auto ptIn = [](const D2D1_RECT_F& r, float px, float py, float pad = 0.0f) noexcept {
        return r.right > r.left && r.bottom > r.top &&
               px >= r.left - pad && px <= r.right + pad &&
               py >= r.top - pad && py <= r.bottom + pad;
    };

    if (layout.showUndoBtn && layout.undoEnabled && ptIn(layout.undoBtnRect, x, y, 2.0f * s)) {
        return ScrollDockHitTarget::UndoSegment;
    }
    if (layout.showResetBtn && ptIn(layout.resetBtnRect, x, y, 2.0f * s)) {
        return ScrollDockHitTarget::ResetCrop;
    }

    if (cropHandlesInteractive && ptIn(layout.viewportRect, x, y, 6.0f * s)) {
        if (layout.topCropOutOfView && ptIn(layout.jumpToTopRect, x, y, 2.0f * s)) {
            return ScrollDockHitTarget::JumpToTopCrop;
        }
        if (layout.bottomCropOutOfView && ptIn(layout.jumpToBottomRect, x, y, 2.0f * s)) {
            return ScrollDockHitTarget::JumpToBottomCrop;
        }
        if (layout.leftCropOutOfView && ptIn(layout.jumpToLeftRect, x, y, 2.0f * s)) {
            return ScrollDockHitTarget::JumpToLeftCrop;
        }
        if (layout.rightCropOutOfView && ptIn(layout.jumpToRightRect, x, y, 2.0f * s)) {
            return ScrollDockHitTarget::JumpToRightCrop;
        }

        const float lineHitHalf = 10.0f * s;
        ScrollDockHitTarget bestHit = ScrollDockHitTarget::None;
        float bestDist = 1e9f;

        if (layout.enableVerticalCrop) {
            const bool inLineX = (x >= layout.imageContentRect.left - 4.0f * s &&
                                  x <= layout.imageContentRect.right + 4.0f * s);
            const bool topVis = !layout.topCropOutOfView &&
                                (layout.topCropLineY <= layout.viewportRect.bottom + lineHitHalf);
            const bool botVis = !layout.bottomCropOutOfView &&
                                (layout.bottomCropLineY >= layout.viewportRect.top - lineHitHalf);
            if (topVis && ((inLineX && std::fabs(y - layout.topCropLineY) <= lineHitHalf) ||
                           ptIn(layout.topHandleRect, x, y, 4.0f * s))) {
                const float d = std::fabs(y - layout.topCropLineY);
                if (d < bestDist) {
                    bestDist = d;
                    bestHit = ScrollDockHitTarget::CropTopHandle;
                }
            }
            if (botVis && ((inLineX && std::fabs(y - layout.bottomCropLineY) <= lineHitHalf) ||
                           ptIn(layout.bottomHandleRect, x, y, 4.0f * s))) {
                const float d = std::fabs(y - layout.bottomCropLineY);
                if (d < bestDist) {
                    bestDist = d;
                    bestHit = ScrollDockHitTarget::CropBottomHandle;
                }
            }
        }

        if (layout.enableHorizontalCrop) {
            const bool inLineY = (y >= layout.imageContentRect.top - 4.0f * s &&
                                  y <= layout.imageContentRect.bottom + 4.0f * s);
            const bool leftVis = !layout.leftCropOutOfView &&
                                 (layout.leftCropLineX <= layout.viewportRect.right + lineHitHalf);
            const bool rightVis = !layout.rightCropOutOfView &&
                                  (layout.rightCropLineX >= layout.viewportRect.left - lineHitHalf);
            if (leftVis && ((inLineY && std::fabs(x - layout.leftCropLineX) <= lineHitHalf) ||
                            ptIn(layout.leftHandleRect, x, y, 4.0f * s))) {
                const float d = std::fabs(x - layout.leftCropLineX);
                if (d < bestDist) {
                    bestDist = d;
                    bestHit = ScrollDockHitTarget::CropLeftHandle;
                }
            }
            if (rightVis && ((inLineY && std::fabs(x - layout.rightCropLineX) <= lineHitHalf) ||
                             ptIn(layout.rightHandleRect, x, y, 4.0f * s))) {
                const float d = std::fabs(x - layout.rightCropLineX);
                if (d < bestDist) {
                    bestDist = d;
                    bestHit = ScrollDockHitTarget::CropRightHandle;
                }
            }
        }

        if (bestHit != ScrollDockHitTarget::None) {
            return bestHit;
        }
    }

    if (ptIn(layout.viewportRect, x, y, 0.0f)) {
        return ScrollDockHitTarget::Viewport;
    }
    return ScrollDockHitTarget::None;
}

}  // namespace tools3000::capture

#endif  // TOOLS3000_CAPTURE_SCROLLFILMSTRIPDOCKPOLICY_H

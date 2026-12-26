#pragma once
// ─────────────────────────────────────────────────────────────────────────────
// OcrResultViewMath.h — OCR 工作台窗口最大化/还原几何、原图缩放/平移纯数学与
// Direct2D 矢量顶栏三连控 / 悬浮微晶缩放胶囊绘制辅助 (SSOT)
//
// 职责:
//   - 全部窗口工作区最大化/还原/拖拽还原、缩放步进夹紧、平移边界夹紧与光标中心
//     缩放偏移计算均保持零 HWND 依赖，供 OcrResultWindow 与单元测试共享单一事实源；
//   - 提供高 DPI (100%~200%+) 自适应的顶栏原生矢量窗口三连控（最小化/最大化-还原/关闭）
//     与画布底部居中微晶玻璃缩放控制条（[-][100%][+]|[适配]）纯 Direct2D 矢量绘制。
//
// 版权声明: Copyright (c) 2026 Yy1 (yuan278501381). All rights reserved.
// ─────────────────────────────────────────────────────────────────────────────

#ifndef TOOLS3000_OCR_OCRRESULTVIEWMATH_H
#define TOOLS3000_OCR_OCRRESULTVIEWMATH_H

#include "core/utils/DWriteLayoutUtils.h"
#include <windows.h>
#include <d2d1.h>
#include <dwrite.h>
#include <wrl/client.h>

#include <algorithm>
#include <cmath>
#include <cstdint>
#include <string>
#include <vector>

namespace tools3000::ocr {

/// 原图底部微晶悬浮缩放控制条按钮标识
enum class OcrZoomBarButton : int {
    None = -1,
    ZoomOut = 0,
    Reset = 1,
    ZoomIn = 2,
    Fit = 3,
};

/// 原图底部微晶悬浮缩放控制条布局几何（渲染与命中单一事实源）
struct OcrCanvasZoomBarLayout {
    bool visible = false;
    D2D1_RECT_F barRect{};
    D2D1_RECT_F zoomOutRect{};
    D2D1_RECT_F resetRect{};
    D2D1_RECT_F zoomInRect{};
    D2D1_RECT_F dividerRect{};
    D2D1_RECT_F fitRect{};

    static bool rectContains(const D2D1_RECT_F& rc, POINT pt) noexcept {
        return rc.right > rc.left && rc.bottom > rc.top &&
               static_cast<float>(pt.x) >= rc.left && static_cast<float>(pt.x) <= rc.right &&
               static_cast<float>(pt.y) >= rc.top && static_cast<float>(pt.y) <= rc.bottom;
    }

    OcrZoomBarButton hitTest(POINT pt) const noexcept {
        if (!visible || !rectContains(barRect, pt)) return OcrZoomBarButton::None;
        if (rectContains(zoomOutRect, pt)) return OcrZoomBarButton::ZoomOut;
        if (rectContains(resetRect, pt)) return OcrZoomBarButton::Reset;
        if (rectContains(zoomInRect, pt)) return OcrZoomBarButton::ZoomIn;
        if (rectContains(fitRect, pt)) return OcrZoomBarButton::Fit;
        return OcrZoomBarButton::None;
    }

    bool containsBar(POINT pt) const noexcept {
        return visible && rectContains(barRect, pt);
    }

    D2D1_RECT_F rectFor(OcrZoomBarButton btn) const noexcept {
        switch (btn) {
            case OcrZoomBarButton::ZoomOut: return zoomOutRect;
            case OcrZoomBarButton::Reset: return resetRect;
            case OcrZoomBarButton::ZoomIn: return zoomInRect;
            case OcrZoomBarButton::Fit: return fitRect;
            case OcrZoomBarButton::None:
            default: return {};
        }
    }
};

/// 原图平移合法边界（防止拖飞出画布视野）
struct OcrPanBounds {
    float minX = 0.0f;
    float maxX = 0.0f;
    float minY = 0.0f;
    float maxY = 0.0f;

    bool canPan() const noexcept {
        return (maxX - minX) > 1.0f || (maxY - minY) > 1.0f;
    }
};

/// 原图在画布窗格中的完整渲染度量（绘制、选字命中与中心缩放共用）
struct OcrCanvasImageMetrics {
    bool valid = false;
    float baseScale = 1.0f;
    float effectiveScale = 1.0f;
    float drawWidth = 0.0f;
    float drawHeight = 0.0f;
    OcrPanBounds panBounds{};
    float clampedPanX = 0.0f;
    float clampedPanY = 0.0f;
    D2D1_RECT_F imageRect{};
};

/// OCR 工作台窗口与画布缩放平移纯数学算法集合（零 HWND 依赖）
struct OcrResultViewMath {
    static constexpr float kMinCanvasZoom = 0.5f;
    static constexpr float kMaxCanvasZoom = 5.0f;
    static constexpr float kDefaultCanvasZoom = 1.0f;
    static constexpr float kZoomButtonStepFactor = 1.25f;
    static constexpr float kZoomWheelStepFactor = 1.15f;
    static constexpr float kDoubleClickZoomInTarget = 2.0f;
    static constexpr float kPanEnableZoomEpsilon = 1.01f;
    static constexpr float kCanvasImageInsetBase = 8.0f;
    static constexpr float kZoomBarHeightBase = 30.0f;
    static constexpr float kZoomBarBottomMarginBase = 10.0f;
    static constexpr float kZoomBarMinPaneWidthBase = 186.0f;
    static constexpr float kZoomBarMinPaneHeightBase = 84.0f;
    static constexpr float kZoomBarBottomPanClearanceBase = 38.0f;
    static constexpr int kMinDragUnmaximizeDistPx = 6;

    static float safeScale(float scale) noexcept {
        return (std::isfinite(scale) && scale > 0.25f) ? std::clamp(scale, 0.5f, 5.0f) : 1.0f;
    }

    /// 窗口最大化态消除阴影外留白与外圆角，让内容区完整贴合工作区四边
    static float effectiveShadowInset(float baseShadowInset, float scale, bool isMaximized) noexcept {
        return isMaximized ? 0.0f : (baseShadowInset * safeScale(scale));
    }

    static float effectiveCornerRadius(float baseCornerRadius, float scale, bool isMaximized) noexcept {
        return isMaximized ? 0.0f : (baseCornerRadius * safeScale(scale));
    }

    static float effectiveWindowPadding(float basePadding, float baseShadowInset,
                                        float scale, bool isMaximized) noexcept {
        const float s = safeScale(scale);
        const float logical = isMaximized ? (std::max)(8.0f, basePadding - baseShadowInset) : basePadding;
        return logical * s;
    }

    static float effectiveHeaderHeight(float baseHeaderHeight, float baseShadowInset,
                                       float scale, bool isMaximized) noexcept {
        const float s = safeScale(scale);
        const float logical = isMaximized ? (std::max)(36.0f, baseHeaderHeight - baseShadowInset) : baseHeaderHeight;
        return logical * s;
    }

    static float effectiveFooterHeight(float baseFooterHeight, float baseShadowInset,
                                       float scale, bool isMaximized) noexcept {
        const float s = safeScale(scale);
        const float logical = isMaximized ? (std::max)(46.0f, baseFooterHeight - baseShadowInset) : baseFooterHeight;
        return logical * s;
    }

    /// 多屏工作区安全最大化矩形计算：严格贴齐 monitorWorkArea（绝不遮挡任务栏，支持负坐标副屏）
    static RECT computeMaximizedWorkAreaRect(const RECT& monitorWorkArea,
                                             int minWidthPx,
                                             int minHeightPx) noexcept {
        const int workW = static_cast<int>(monitorWorkArea.right - monitorWorkArea.left);
        const int workH = static_cast<int>(monitorWorkArea.bottom - monitorWorkArea.top);
        if (workW <= 0 || workH <= 0) {
            const int w = (std::max)(1, minWidthPx);
            const int h = (std::max)(1, minHeightPx);
            return RECT{monitorWorkArea.left, monitorWorkArea.top,
                        monitorWorkArea.left + w, monitorWorkArea.top + h};
        }
        return monitorWorkArea;
    }

    /// 还原窗口矩形计算：恢复保存的 m_restoreRect 并安全钳制到当前显示器工作区内（防拔屏/换小屏越界）
    static RECT computeRestoredWindowRect(const RECT& savedRestoreRect,
                                          const RECT& currentWorkArea,
                                          int minWidthPx,
                                          int minHeightPx,
                                          int fallbackWidthPx,
                                          int fallbackHeightPx) noexcept {
        const int workW = (std::max)(1, static_cast<int>(currentWorkArea.right - currentWorkArea.left));
        const int workH = (std::max)(1, static_cast<int>(currentWorkArea.bottom - currentWorkArea.top));
        const int effMinW = (std::min)(workW, (std::max)(1, minWidthPx));
        const int effMinH = (std::min)(workH, (std::max)(1, minHeightPx));

        const int savedW = static_cast<int>(savedRestoreRect.right - savedRestoreRect.left);
        const int savedH = static_cast<int>(savedRestoreRect.bottom - savedRestoreRect.top);
        const bool hasSaved = (savedW > 0 && savedH > 0);

        const int w = std::clamp(hasSaved ? savedW : fallbackWidthPx, effMinW, workW);
        const int h = std::clamp(hasSaved ? savedH : fallbackHeightPx, effMinH, workH);

        const int minX = static_cast<int>(currentWorkArea.left);
        const int maxX = (std::max)(minX, static_cast<int>(currentWorkArea.right) - w);
        const int minY = static_cast<int>(currentWorkArea.top);
        const int maxY = (std::max)(minY, static_cast<int>(currentWorkArea.bottom) - h);

        int x = hasSaved
            ? static_cast<int>(savedRestoreRect.left)
            : (static_cast<int>(currentWorkArea.left) + (workW - w) / 2);
        int y = hasSaved
            ? static_cast<int>(savedRestoreRect.top)
            : (static_cast<int>(currentWorkArea.top) + (workH - h) / 2);

        x = std::clamp(x, minX, maxX);
        y = std::clamp(y, minY, maxY);
        return RECT{x, y, x + w, y + h};
    }

    /// 最大化态拖拽顶栏平滑还原：按鼠标在顶栏水平比例重新锚定还原窗位置，杜绝跳屏与脱离指针
    static RECT computeDragRestoreWindowRect(POINT cursorScreenPt,
                                             const RECT& maximizedRect,
                                             const RECT& savedRestoreRect,
                                             const RECT& currentWorkArea,
                                             int minWidthPx,
                                             int minHeightPx,
                                             int fallbackWidthPx,
                                             int fallbackHeightPx,
                                             float headerHeightPx) noexcept {
        const RECT baseRestored = computeRestoredWindowRect(
            savedRestoreRect, currentWorkArea, minWidthPx, minHeightPx, fallbackWidthPx, fallbackHeightPx);
        const int restoredW = (std::max)(1, static_cast<int>(baseRestored.right - baseRestored.left));
        const int restoredH = (std::max)(1, static_cast<int>(baseRestored.bottom - baseRestored.top));
        const int maxW = (std::max)(1, static_cast<int>(maximizedRect.right - maximizedRect.left));

        const float rawRatioX = static_cast<float>(cursorScreenPt.x - maximizedRect.left) / static_cast<float>(maxW);
        const float ratioX = std::clamp(rawRatioX, 0.12f, 0.88f);
        const int anchorOffsetX = static_cast<int>(std::lround(static_cast<float>(restoredW) * ratioX));
        const int safeHeader = (std::max)(16, static_cast<int>(std::lround(headerHeightPx)));
        const int anchorOffsetY = std::clamp(
            static_cast<int>(cursorScreenPt.y - maximizedRect.top),
            8,
            (std::max)(8, safeHeader - 6));

        const int newLeft = static_cast<int>(cursorScreenPt.x) - anchorOffsetX;
        const int minTop = static_cast<int>(currentWorkArea.top);
        const int maxTop = (std::max)(minTop, static_cast<int>(currentWorkArea.bottom) - safeHeader);
        const int newTop = std::clamp(static_cast<int>(cursorScreenPt.y) - anchorOffsetY, minTop, maxTop);
        return RECT{newLeft, newTop, newLeft + restoredW, newTop + restoredH};
    }

    /// 缩放倍率安全夹紧：[0.50f, 5.00f]（50% ~ 500%）
    static float clampZoom(float zoom) noexcept {
        if (!std::isfinite(zoom)) return kDefaultCanvasZoom;
        return std::clamp(zoom, kMinCanvasZoom, kMaxCanvasZoom);
    }

    static float stepZoom(float currentZoom, float factor) noexcept {
        const float safeCur = clampZoom(currentZoom);
        if (!std::isfinite(factor) || factor <= 0.0f) return safeCur;
        return clampZoom(safeCur * factor);
    }

    static float stepZoomIn(float currentZoom) noexcept {
        return stepZoom(currentZoom, kZoomButtonStepFactor);
    }

    static float stepZoomOut(float currentZoom) noexcept {
        return stepZoom(currentZoom, 1.0f / kZoomButtonStepFactor);
    }

    static float stepWheelZoom(float currentZoom, int wheelDelta) noexcept {
        if (wheelDelta == 0) return clampZoom(currentZoom);
        const float notches = std::clamp(static_cast<float>(wheelDelta) / 120.0f, -8.0f, 8.0f);
        const float factor = std::pow(kZoomWheelStepFactor, notches);
        return stepZoom(currentZoom, factor);
    }

    static int zoomPercent(float zoom) noexcept {
        return static_cast<int>(std::lround(clampZoom(zoom) * 100.0f));
    }

    /// 双击原图空白区在 100% 与 200% 间快捷切换
    static float computeDoubleClickZoomTarget(float currentZoom) noexcept {
        const float cur = clampZoom(currentZoom);
        return (std::abs(cur - kDefaultCanvasZoom) < 0.05f)
            ? kDoubleClickZoomInTarget
            : kDefaultCanvasZoom;
    }

    /// 计算放大原图的合法平移区间，确保图片四边可完整滚入视野且绝不拖飞出画布
    static OcrPanBounds computePanBounds(const D2D1_RECT_F& canvasPane,
                                         float drawWidth,
                                         float drawHeight,
                                         float scale,
                                         float bottomClearance = 0.0f) noexcept {
        OcrPanBounds b{};
        const float paneW = canvasPane.right - canvasPane.left;
        const float paneH = canvasPane.bottom - canvasPane.top;
        if (paneW <= 1.0f || paneH <= 1.0f) return b;

        const float s = safeScale(scale);
        const float inset = kCanvasImageInsetBase * s;
        const float availW = (std::max)(1.0f, paneW - inset * 2.0f);
        const float availH = (std::max)(1.0f, paneH - inset * 2.0f);

        if (std::isfinite(drawWidth) && drawWidth > availW + 0.5f) {
            const float halfOverX = (drawWidth - availW) * 0.5f;
            b.minX = -halfOverX;
            b.maxX = halfOverX;
        }
        if (std::isfinite(drawHeight) && drawHeight > availH + 0.5f) {
            const float halfOverY = (drawHeight - availH) * 0.5f;
            const float extraBottom = (std::isfinite(bottomClearance) && bottomClearance > 0.0f)
                ? (std::min)(bottomClearance, availH * 0.30f)
                : 0.0f;
            b.maxY = halfOverY;
            b.minY = -(halfOverY + extraBottom);
        }
        return b;
    }

    static D2D1_POINT_2F clampPan(float panX,
                                  float panY,
                                  const D2D1_RECT_F& canvasPane,
                                  float drawWidth,
                                  float drawHeight,
                                  float scale,
                                  float bottomClearance = 0.0f) noexcept {
        const OcrPanBounds b = computePanBounds(canvasPane, drawWidth, drawHeight, scale, bottomClearance);
        const float safeX = std::isfinite(panX) ? panX : 0.0f;
        const float safeY = std::isfinite(panY) ? panY : 0.0f;
        return D2D1::Point2F(
            std::clamp(safeX, b.minX, b.maxX),
            std::clamp(safeY, b.minY, b.maxY));
    }

    /// 单一事实源原图目标矩形、有效缩放比与夹紧平移量计算
    static OcrCanvasImageMetrics computeCanvasImageMetrics(const D2D1_RECT_F& canvasPane,
                                                           int imgCols,
                                                           int imgRows,
                                                           float zoom,
                                                           float panX,
                                                           float panY,
                                                           float scale,
                                                           float bottomClearance = 0.0f) noexcept {
        OcrCanvasImageMetrics m{};
        if (imgCols <= 0 || imgRows <= 0 ||
            canvasPane.right <= canvasPane.left || canvasPane.bottom <= canvasPane.top) {
            return m;
        }
        const float s = safeScale(scale);
        const float inset = kCanvasImageInsetBase * s;
        const float availW = (std::max)(1.0f, (canvasPane.right - canvasPane.left) - inset * 2.0f);
        const float availH = (std::max)(1.0f, (canvasPane.bottom - canvasPane.top) - inset * 2.0f);
        const float fitScale = (std::min)(
            availW / static_cast<float>(imgCols),
            availH / static_cast<float>(imgRows));
        m.baseScale = (std::min)(fitScale, 1.5f * s);
        m.effectiveScale = (std::max)(0.05f, m.baseScale * clampZoom(zoom));
        m.drawWidth = static_cast<float>(imgCols) * m.effectiveScale;
        m.drawHeight = static_cast<float>(imgRows) * m.effectiveScale;
        m.panBounds = computePanBounds(canvasPane, m.drawWidth, m.drawHeight, s, bottomClearance);
        const D2D1_POINT_2F clamped = clampPan(
            panX, panY, canvasPane, m.drawWidth, m.drawHeight, s, bottomClearance);
        m.clampedPanX = clamped.x;
        m.clampedPanY = clamped.y;
        const float cx = (canvasPane.left + canvasPane.right) * 0.5f + m.clampedPanX;
        const float cy = (canvasPane.top + canvasPane.bottom) * 0.5f + m.clampedPanY;
        m.imageRect = D2D1::RectF(
            cx - m.drawWidth * 0.5f, cy - m.drawHeight * 0.5f,
            cx + m.drawWidth * 0.5f, cy + m.drawHeight * 0.5f);
        m.valid = true;
        return m;
    }

    /// 光标中心缩放平移偏移求解：缩放前后保持锚点 (anchorX, anchorY) 下的原图像素精准不动
    static D2D1_POINT_2F computeCenteredZoomPan(const D2D1_RECT_F& canvasPane,
                                                int imgCols,
                                                int imgRows,
                                                float oldZoom,
                                                float newZoom,
                                                float oldPanX,
                                                float oldPanY,
                                                float anchorX,
                                                float anchorY,
                                                float scale,
                                                float bottomClearance = 0.0f) noexcept {
        const float clampedNew = clampZoom(newZoom);
        const OcrCanvasImageMetrics oldM = computeCanvasImageMetrics(
            canvasPane, imgCols, imgRows, oldZoom, oldPanX, oldPanY, scale, bottomClearance);
        const OcrCanvasImageMetrics newBaseM = computeCanvasImageMetrics(
            canvasPane, imgCols, imgRows, clampedNew, 0.0f, 0.0f, scale, bottomClearance);
        if (!oldM.valid || !newBaseM.valid || oldM.effectiveScale <= 1e-5f) {
            return D2D1::Point2F(0.0f, 0.0f);
        }
        const float ratio = newBaseM.effectiveScale / oldM.effectiveScale;
        const float paneCx = (canvasPane.left + canvasPane.right) * 0.5f;
        const float paneCy = (canvasPane.top + canvasPane.bottom) * 0.5f;
        const float safeAnchorX = std::isfinite(anchorX) ? anchorX : paneCx;
        const float safeAnchorY = std::isfinite(anchorY) ? anchorY : paneCy;
        const float rawPanX = oldM.clampedPanX * ratio + (safeAnchorX - paneCx) * (1.0f - ratio);
        const float rawPanY = oldM.clampedPanY * ratio + (safeAnchorY - paneCy) * (1.0f - ratio);
        return clampPan(rawPanX, rawPanY, canvasPane, newBaseM.drawWidth, newBaseM.drawHeight, scale, bottomClearance);
    }

    /// 判定当前原图缩放状态下是否可平移（放大于 1.01 且图像溢出可见画布）
    static bool canPanCanvas(const D2D1_RECT_F& canvasPane,
                             int imgCols,
                             int imgRows,
                             float zoom,
                             float scale,
                             float bottomClearance = 0.0f) noexcept {
        if (clampZoom(zoom) <= kPanEnableZoomEpsilon) return false;
        const OcrCanvasImageMetrics m = computeCanvasImageMetrics(
            canvasPane, imgCols, imgRows, zoom, 0.0f, 0.0f, scale, bottomClearance);
        return m.valid && m.panBounds.canPan();
    }

    /// 计算左侧画布底部居中的微晶悬浮缩放胶囊布局
    static OcrCanvasZoomBarLayout computeCanvasZoomBarLayout(const D2D1_RECT_F& canvasPane,
                                                             float scale,
                                                             bool shouldShow) noexcept {
        OcrCanvasZoomBarLayout out{};
        if (!shouldShow) return out;
        const float s = safeScale(scale);
        const float paneW = canvasPane.right - canvasPane.left;
        const float paneH = canvasPane.bottom - canvasPane.top;
        if (paneW < kZoomBarMinPaneWidthBase * s || paneH < kZoomBarMinPaneHeightBase * s) {
            return out;
        }

        const float padX = 4.0f * s;
        const float padY = 3.0f * s;
        const float btnH = (kZoomBarHeightBase - 6.0f) * s;
        const float stepBtnW = 26.0f * s;
        const float pctBtnW = 54.0f * s;
        const float fitBtnW = 28.0f * s;
        const float itemGap = 2.0f * s;
        const float divGap = 4.0f * s;
        const float divW = 1.0f * s;

        const float totalW = padX * 2.0f + stepBtnW + itemGap + pctBtnW + itemGap +
                             stepBtnW + divGap + divW + divGap + fitBtnW;
        const float barH = kZoomBarHeightBase * s;
        const float cx = (canvasPane.left + canvasPane.right) * 0.5f;
        const float bottomY = canvasPane.bottom - kZoomBarBottomMarginBase * s;
        const float topY = bottomY - barH;
        if (topY <= canvasPane.top + 8.0f * s) return out;

        out.visible = true;
        out.barRect = D2D1::RectF(cx - totalW * 0.5f, topY, cx + totalW * 0.5f, bottomY);

        float x = out.barRect.left + padX;
        const float btnTop = topY + padY;
        const float btnBot = btnTop + btnH;

        out.zoomOutRect = D2D1::RectF(x, btnTop, x + stepBtnW, btnBot);
        x = out.zoomOutRect.right + itemGap;

        out.resetRect = D2D1::RectF(x, btnTop, x + pctBtnW, btnBot);
        x = out.resetRect.right + itemGap;

        out.zoomInRect = D2D1::RectF(x, btnTop, x + stepBtnW, btnBot);
        x = out.zoomInRect.right + divGap;

        out.dividerRect = D2D1::RectF(x, btnTop + 4.0f * s, x + divW, btnBot - 4.0f * s);
        x = out.dividerRect.right + divGap;

        out.fitRect = D2D1::RectF(x, btnTop, x + fitBtnW, btnBot);
        return out;
    }
};

namespace detail {

/// 绘制常规非最大化态的分层柔和投影（Dual-Layer Ambient & Key Soft Drop Shadow）
inline void renderSoftCardShadow(
    ID2D1RenderTarget* rt,
    const D2D1_RECT_F& cardRect,
    float radius,
    float scale,
    bool isDarkTheme) noexcept {
    if (!rt) return;
    struct ShadowLayer { float dy; float expand; float alpha; };
    const float shadowScale = isDarkTheme ? 1.35f : 1.0f;
    static constexpr ShadowLayer kLayers[] = {
        {2.0f, 5.2f, 0.032f},
        {1.6f, 3.6f, 0.052f},
        {1.0f, 2.1f, 0.075f},
        {0.5f, 0.9f, 0.095f},
    };
    Microsoft::WRL::ComPtr<ID2D1SolidColorBrush> shadowBrush;
    if (FAILED(rt->CreateSolidColorBrush(D2D1::ColorF(0.0f, 0.0f, 0.0f, 1.0f), &shadowBrush)) || !shadowBrush) return;
    for (const auto& sl : kLayers) {
        const float exp = sl.expand * scale;
        const float dy = sl.dy * scale;
        const D2D1_RECT_F sr = D2D1::RectF(
            cardRect.left - exp, cardRect.top - exp + dy,
            cardRect.right + exp, cardRect.bottom + exp + dy);
        shadowBrush->SetOpacity(std::clamp(sl.alpha * shadowScale, 0.0f, 0.35f));
        rt->FillRoundedRectangle(D2D1::RoundedRect(sr, radius + exp, radius + exp), shadowBrush.Get());
    }
}

/// 绘制统一自适应测量的轻浮微晶提示气泡（自动避让窗界）
inline void renderFloatingTooltipBubble(
    ID2D1RenderTarget* rt,
    IDWriteFactory* dwriteFactory,
    IDWriteTextFormat* hintFormat,
    const std::wstring& text,
    const tools3000::core::FloatingTooltipLayoutSpec& spec,
    float cornerRadius,
    float borderWidth,
    ID2D1SolidColorBrush* brushBg,
    ID2D1SolidColorBrush* brushBtn,
    ID2D1SolidColorBrush* brushBorder,
    ID2D1SolidColorBrush* brushText) noexcept {
    if (!rt || !dwriteFactory || !hintFormat || text.empty() || !brushBg || !brushBorder || !brushText) return;
    Microsoft::WRL::ComPtr<IDWriteTextLayout> tipLayout;
    tools3000::core::FloatingTooltipGeometry geom{};
    if (!tools3000::core::prepareMeasuredTooltipLayout(dwriteFactory, hintFormat, text, spec, tipLayout, geom)) return;
    const auto tipRounded = D2D1::RoundedRect(geom.bubbleRect, cornerRadius, cornerRadius);
    rt->FillRoundedRectangle(&tipRounded, brushBg);
    if (brushBtn) rt->FillRoundedRectangle(&tipRounded, brushBtn);
    rt->DrawRoundedRectangle(&tipRounded, brushBorder, borderWidth);
    tools3000::core::drawMeasuredTooltipText(rt, tipLayout.Get(), geom, brushText);
}

/// 绘制顶栏通用微晶药丸按钮（支持激活态描边、悬停提亮与可选左侧对勾矢量图标）
inline void renderTopPillButton(
    ID2D1RenderTarget* rt,
    const D2D1_RECT_F& rect,
    float scale,
    bool isDarkTheme,
    bool active,
    bool hovered,
    bool drawCheckmark,
    const wchar_t* label,
    IDWriteTextFormat* textFormat,
    ID2D1SolidColorBrush* brushBtn,
    ID2D1SolidColorBrush* brushBtnHover,
    ID2D1SolidColorBrush* brushAccent,
    ID2D1SolidColorBrush* brushAccentSubtle,
    ID2D1SolidColorBrush* brushText,
    ID2D1SolidColorBrush* brushMuted) noexcept {
    if (!rt || rect.right <= rect.left) return;
    const float pillR = (rect.bottom - rect.top) * 0.5f;
    const auto rr = D2D1::RoundedRect(rect, pillR, pillR);
    ID2D1SolidColorBrush* bg = active ? brushAccentSubtle : (hovered ? brushBtnHover : brushBtn);
    if (bg) rt->FillRoundedRectangle(&rr, bg);
    if (active && brushAccent) rt->DrawRoundedRectangle(&rr, brushAccent, 1.1f * scale);
    D2D1_RECT_F textBox = rect;
    if (drawCheckmark && active && brushAccent) {
        const float ckX = rect.left + 11.5f * scale;
        const float ckY = (rect.top + rect.bottom) * 0.5f;
        rt->DrawLine(D2D1::Point2F(ckX - 3.2f * scale, ckY + 0.2f * scale),
                     D2D1::Point2F(ckX - 0.8f * scale, ckY + 2.8f * scale), brushAccent, 1.6f * scale);
        rt->DrawLine(D2D1::Point2F(ckX - 0.8f * scale, ckY + 2.8f * scale),
                     D2D1::Point2F(ckX + 4.0f * scale, ckY - 2.6f * scale), brushAccent, 1.6f * scale);
        textBox.left += 16.0f * scale;
        textBox.right -= 4.0f * scale;
    }
    ID2D1SolidColorBrush* fg = active
        ? (isDarkTheme ? brushText : brushAccent)
        : (hovered ? brushText : brushMuted);
    if (textFormat && fg && label) {
        rt->DrawTextW(label, static_cast<UINT32>(wcslen(label)), textFormat, textBox, fg, D2D1_DRAW_TEXT_OPTIONS_CLIP);
    }
}

/// 绘制顶栏三态分段视图胶囊 ([原位] | [对照] | [文本])
inline void renderSegmentedViewTabs(
    ID2D1RenderTarget* rt,
    const D2D1_RECT_F (&tabRects)[3],
    const wchar_t* const (&labels)[3],
    int activeIdx,
    int hoverIdx,
    float pillTop,
    float pillH,
    float scale,
    bool isDarkTheme,
    IDWriteTextFormat* buttonFormat,
    ID2D1SolidColorBrush* brushBtn,
    ID2D1SolidColorBrush* brushBtnHover,
    ID2D1SolidColorBrush* brushAccent,
    ID2D1SolidColorBrush* brushAccentSubtle,
    ID2D1SolidColorBrush* brushText,
    ID2D1SolidColorBrush* brushMuted) noexcept {
    if (!rt) return;
    const D2D1_RECT_F segTrack = D2D1::RectF(
        tabRects[0].left - 2.5f * scale, pillTop,
        tabRects[2].right + 2.5f * scale, pillTop + pillH);
    const auto trackRr = D2D1::RoundedRect(segTrack, pillH * 0.5f, pillH * 0.5f);
    if (brushBtn) rt->FillRoundedRectangle(&trackRr, brushBtn);
    const float tabR = (pillH - 4.0f * scale) * 0.5f;
    for (int i = 0; i < 3; ++i) {
        const bool active = (activeIdx == i);
        const bool hov = (hoverIdx == i);
        const auto tabRr = D2D1::RoundedRect(tabRects[i], tabR, tabR);
        if (active && brushAccentSubtle) {
            rt->FillRoundedRectangle(&tabRr, brushAccentSubtle);
            if (brushAccent) rt->DrawRoundedRectangle(&tabRr, brushAccent, 1.0f * scale);
        } else if (hov && brushBtnHover) {
            rt->FillRoundedRectangle(&tabRr, brushBtnHover);
        }
        ID2D1SolidColorBrush* fg = active
            ? (isDarkTheme ? brushText : brushAccent)
            : (hov ? brushText : brushMuted);
        if (buttonFormat && fg && labels[i]) {
            rt->DrawTextW(labels[i], static_cast<UINT32>(wcslen(labels[i])),
                          buttonFormat, tabRects[i], fg, D2D1_DRAW_TEXT_OPTIONS_CLIP);
        }
    }
}

/// 绘制纯文本加载态居中双环矢量旋转指示器与实时阶段提示
inline void renderLoadingCenterSpinner(
    ID2D1RenderTarget* rt,
    ID2D1Factory* d2dFactory,
    IDWriteFactory* dwriteFactory,
    const D2D1_RECT_F& viewport,
    float scale,
    float spinAngle,
    const std::wstring& stageMain,
    const std::wstring& subHint,
    IDWriteTextFormat* textFormat,
    IDWriteTextFormat* hintFormat,
    ID2D1SolidColorBrush* brushBtn,
    ID2D1SolidColorBrush* brushAccent,
    ID2D1SolidColorBrush* brushText,
    ID2D1SolidColorBrush* brushMuted) noexcept {
    if (!rt) return;
    rt->PushAxisAlignedClip(viewport, D2D1_ANTIALIAS_MODE_PER_PRIMITIVE);
    const float centerX = (viewport.left + viewport.right) * 0.5f;
    const float centerY = (viewport.top + viewport.bottom) * 0.5f - 10.0f * scale;
    const float spinR = 13.0f * scale;
    const float spinStroke = 2.4f * scale;
    const float scy = centerY - 18.0f * scale;
    if (brushBtn) {
        rt->DrawEllipse(D2D1::Ellipse(D2D1::Point2F(centerX, scy), spinR, spinR), brushBtn, spinStroke);
    }
    if (d2dFactory && brushAccent) {
        constexpr float kPi = 3.14159265f;
        const float a0 = spinAngle;
        const float a1 = a0 + 1.45f * kPi;
        Microsoft::WRL::ComPtr<ID2D1PathGeometry> arcGeo;
        if (SUCCEEDED(d2dFactory->CreatePathGeometry(&arcGeo)) && arcGeo) {
            Microsoft::WRL::ComPtr<ID2D1GeometrySink> sink;
            if (SUCCEEDED(arcGeo->Open(&sink)) && sink) {
                sink->BeginFigure(D2D1::Point2F(centerX + spinR * std::cos(a0), scy + spinR * std::sin(a0)),
                                  D2D1_FIGURE_BEGIN_HOLLOW);
                sink->AddArc(D2D1::ArcSegment(
                    D2D1::Point2F(centerX + spinR * std::cos(a1), scy + spinR * std::sin(a1)),
                    D2D1::SizeF(spinR, spinR), 0.0f, D2D1_SWEEP_DIRECTION_CLOCKWISE, D2D1_ARC_SIZE_LARGE));
                sink->EndFigure(D2D1_FIGURE_END_OPEN);
                if (SUCCEEDED(sink->Close())) rt->DrawGeometry(arcGeo.Get(), brushAccent, spinStroke);
            }
        }
    }
    const float maxTextW = (std::max)(120.0f * scale, (viewport.right - viewport.left) - 24.0f * scale);
    auto drawCenteredBlock = [&](const std::wstring& txt, IDWriteTextFormat* fmt, float maxH, float topY, ID2D1SolidColorBrush* br) {
        if (!dwriteFactory || !fmt || !br || txt.empty()) return;
        Microsoft::WRL::ComPtr<IDWriteTextLayout> layout;
        if (SUCCEEDED(dwriteFactory->CreateTextLayout(txt.c_str(), static_cast<UINT32>(txt.size()), fmt, maxTextW, maxH, &layout)) && layout) {
            tools3000::core::normalizeTextLayoutAlignment(
                layout.Get(), DWRITE_TEXT_ALIGNMENT_CENTER, DWRITE_PARAGRAPH_ALIGNMENT_NEAR, DWRITE_WORD_WRAPPING_WRAP);
            rt->DrawTextLayout(D2D1::Point2F(viewport.left + 12.0f * scale, topY), layout.Get(), br, D2D1_DRAW_TEXT_OPTIONS_CLIP);
        }
    };
    drawCenteredBlock(stageMain, textFormat, 64.0f * scale, centerY + 6.0f * scale, brushText);
    drawCenteredBlock(subHint, hintFormat, 32.0f * scale, centerY + 34.0f * scale, brushMuted);
    rt->PopAxisAlignedClip();
}

/// 绘制文本行字符级选区高亮、编辑插入符与悬停双页矢量复制图标
inline void renderTextRowDecorations(
    ID2D1RenderTarget* rt,
    IDWriteTextLayout* layout,
    UINT32 textLen,
    float textOriginX,
    float textOriginY,
    float bodyFontScaled,
    float scale,
    bool hasSelOnLine,
    UINT32 subStart,
    UINT32 subEnd,
    bool hasCaretOnLine,
    UINT32 caretOffset,
    bool showCopyIcon,
    bool hoverCopyIcon,
    const D2D1_RECT_F& copyIconBtnRect,
    ID2D1SolidColorBrush* brushSelection,
    ID2D1SolidColorBrush* brushText,
    ID2D1SolidColorBrush* brushMuted,
    ID2D1SolidColorBrush* brushAccent,
    ID2D1SolidColorBrush* brushBg,
    ID2D1SolidColorBrush* brushBtnHover) noexcept {
    if (!rt) return;
    if (hasSelOnLine && layout && brushSelection && subEnd > subStart) {
        UINT32 actualCount = 0;
        layout->HitTestTextRange(subStart, subEnd - subStart, textOriginX, textOriginY, nullptr, 0, &actualCount);
        if (actualCount > 0) {
            std::vector<DWRITE_HIT_TEST_METRICS> hitRanges(actualCount);
            if (SUCCEEDED(layout->HitTestTextRange(subStart, subEnd - subStart, textOriginX, textOriginY,
                                                   hitRanges.data(), actualCount, &actualCount))) {
                for (UINT32 rIdx = 0; rIdx < actualCount; ++rIdx) {
                    const auto& hm = hitRanges[rIdx];
                    if (hm.width <= 0.0f || hm.height <= 0.0f) continue;
                    const auto selBox = D2D1::RoundedRect(
                        D2D1::RectF(hm.left, hm.top, hm.left + hm.width, hm.top + hm.height),
                        3.0f * scale, 3.0f * scale);
                    rt->FillRoundedRectangle(&selBox, brushSelection);
                }
            }
        }
    }
    if (layout && brushText) {
        rt->DrawTextLayout(D2D1::Point2F(textOriginX, textOriginY), layout, brushText, D2D1_DRAW_TEXT_OPTIONS_CLIP);
    }
    if (hasCaretOnLine && layout && brushAccent) {
        FLOAT cx = 0.0f, cy = 0.0f;
        DWRITE_HIT_TEST_METRICS cm{};
        const UINT32 safeOff = (std::min)(caretOffset, textLen);
        if (SUCCEEDED(layout->HitTestTextPosition(safeOff, FALSE, &cx, &cy, &cm))) {
            const float lineX = textOriginX + cx;
            const float lineTop = textOriginY + cy + 1.0f * scale;
            const float lineH = (cm.height > 2.0f) ? cm.height : (bodyFontScaled * 1.35f);
            rt->DrawLine(D2D1::Point2F(lineX, lineTop), D2D1::Point2F(lineX, lineTop + lineH - 2.0f * scale),
                         brushAccent, 1.8f * scale);
        }
    }
    if (showCopyIcon) {
        if (hoverCopyIcon && brushBtnHover) {
            const auto btnBg = D2D1::RoundedRect(copyIconBtnRect, 4.5f * scale, 4.5f * scale);
            rt->FillRoundedRectangle(&btnBg, brushBtnHover);
        }
        const float cx = (copyIconBtnRect.left + copyIconBtnRect.right) * 0.5f;
        const float cy = (copyIconBtnRect.top + copyIconBtnRect.bottom) * 0.5f;
        const float boxW = 8.0f * scale, boxH = 9.5f * scale;
        ID2D1SolidColorBrush* iconStroke = hoverCopyIcon ? brushText : brushMuted;
        if (iconStroke && brushBg) {
            const auto backPage = D2D1::RoundedRect(
                D2D1::RectF(cx - boxW * 0.55f, cy - boxH * 0.55f, cx + boxW * 0.35f, cy + boxH * 0.35f),
                1.5f * scale, 1.5f * scale);
            const auto frontPage = D2D1::RoundedRect(
                D2D1::RectF(cx - boxW * 0.25f, cy - boxH * 0.25f, cx + boxW * 0.65f, cy + boxH * 0.65f),
                1.5f * scale, 1.5f * scale);
            rt->DrawRoundedRectangle(&backPage, iconStroke, 1.2f * scale);
            rt->FillRoundedRectangle(&frontPage, brushBg);
            rt->DrawRoundedRectangle(&frontPage, iconStroke, 1.2f * scale);
        }
    }
}

/// 绘制顶栏原生三连控矢量按钮（最小化 — / 最大化 □ 或还原重叠双框 / 关闭 ×）
inline void renderWindowChromeButtons(
    ID2D1RenderTarget* rt,
    ID2D1Factory* d2dFactory,
    float scale,
    bool isDarkTheme,
    bool isMaximized,
    const D2D1_RECT_F& minRect,
    const D2D1_RECT_F& maxRect,
    const D2D1_RECT_F& closeRect,
    bool hoverMin,
    bool hoverMax,
    bool hoverClose,
    ID2D1SolidColorBrush* brushBtn,
    ID2D1SolidColorBrush* brushBtnHover,
    ID2D1SolidColorBrush* brushText,
    ID2D1SolidColorBrush* brushMuted) noexcept {
    if (!rt) return;
    const float btnR = 7.0f * scale;

    // 1. 最小化按钮 (—)
    if (minRect.right > minRect.left) {
        const auto pill = D2D1::RoundedRect(minRect, btnR, btnR);
        ID2D1SolidColorBrush* bg = hoverMin ? brushBtnHover : brushBtn;
        if (bg) rt->FillRoundedRectangle(&pill, bg);
        ID2D1SolidColorBrush* fg = hoverMin ? brushText : brushMuted;
        if (fg) {
            const float cx = (minRect.left + minRect.right) * 0.5f;
            const float cy = (minRect.top + minRect.bottom) * 0.5f + 0.5f * scale;
            const float halfW = 4.8f * scale;
            rt->DrawLine(D2D1::Point2F(cx - halfW, cy), D2D1::Point2F(cx + halfW, cy), fg, 1.6f * scale);
        }
    }

    // 2. 最大化 / 还原按钮（未最大化：精简圆角方框 □；已最大化：重叠双框还原矢量图标）
    if (maxRect.right > maxRect.left) {
        const auto pill = D2D1::RoundedRect(maxRect, btnR, btnR);
        ID2D1SolidColorBrush* bg = hoverMax ? brushBtnHover : brushBtn;
        if (bg) rt->FillRoundedRectangle(&pill, bg);
        ID2D1SolidColorBrush* fg = hoverMax ? brushText : brushMuted;
        if (fg) {
            const float cx = (maxRect.left + maxRect.right) * 0.5f;
            const float cy = (maxRect.top + maxRect.bottom) * 0.5f;
            const float sw = 1.45f * scale;
            if (!isMaximized) {
                const float half = 4.4f * scale;
                const auto box = D2D1::RoundedRect(
                    D2D1::RectF(cx - half, cy - half, cx + half, cy + half),
                    1.6f * scale, 1.6f * scale);
                rt->DrawRoundedRectangle(&box, fg, sw);
            } else {
                // 前框（左下）
                const D2D1_RECT_F front = D2D1::RectF(
                    cx - 4.5f * scale, cy - 2.3f * scale,
                    cx + 2.3f * scale, cy + 4.5f * scale);
                const auto frontRr = D2D1::RoundedRect(front, 1.25f * scale, 1.25f * scale);
                rt->DrawRoundedRectangle(&frontRr, fg, sw);

                // 后框露出的右上双边（使用开放折线几何，杜绝半透明底色叠绘重影）
                const float bLeft = cx - 2.3f * scale;
                const float bTop = cy - 4.5f * scale;
                const float bRight = cx + 4.5f * scale;
                const float bBottom = cy + 2.3f * scale;
                if (d2dFactory) {
                    Microsoft::WRL::ComPtr<ID2D1PathGeometry> geo;
                    Microsoft::WRL::ComPtr<ID2D1StrokeStyle> roundStyle;
                    const D2D1_STROKE_STYLE_PROPERTIES props = D2D1::StrokeStyleProperties(
                        D2D1_CAP_STYLE_ROUND, D2D1_CAP_STYLE_ROUND, D2D1_CAP_STYLE_ROUND,
                        D2D1_LINE_JOIN_ROUND, 4.0f, D2D1_DASH_STYLE_SOLID, 0.0f);
                    d2dFactory->CreateStrokeStyle(props, nullptr, 0, &roundStyle);
                    if (SUCCEEDED(d2dFactory->CreatePathGeometry(&geo)) && geo) {
                        Microsoft::WRL::ComPtr<ID2D1GeometrySink> sink;
                        if (SUCCEEDED(geo->Open(&sink)) && sink) {
                            sink->BeginFigure(D2D1::Point2F(bLeft, front.top - 0.5f * scale), D2D1_FIGURE_BEGIN_HOLLOW);
                            sink->AddLine(D2D1::Point2F(bLeft, bTop));
                            sink->AddLine(D2D1::Point2F(bRight, bTop));
                            sink->AddLine(D2D1::Point2F(bRight, bBottom));
                            sink->AddLine(D2D1::Point2F(front.right + 0.5f * scale, bBottom));
                            sink->EndFigure(D2D1_FIGURE_END_OPEN);
                            if (SUCCEEDED(sink->Close())) {
                                rt->DrawGeometry(geo.Get(), fg, sw, roundStyle.Get());
                            }
                        }
                    }
                } else {
                    rt->DrawLine(D2D1::Point2F(bLeft, front.top - 0.5f * scale), D2D1::Point2F(bLeft, bTop), fg, sw);
                    rt->DrawLine(D2D1::Point2F(bLeft, bTop), D2D1::Point2F(bRight, bTop), fg, sw);
                    rt->DrawLine(D2D1::Point2F(bRight, bTop), D2D1::Point2F(bRight, bBottom), fg, sw);
                    rt->DrawLine(D2D1::Point2F(bRight, bBottom), D2D1::Point2F(front.right + 0.5f * scale, bBottom), fg, sw);
                }
            }
        }
    }

    // 3. 关闭按钮 (×)
    if (closeRect.right > closeRect.left) {
        const auto closePill = D2D1::RoundedRect(closeRect, btnR, btnR);
        Microsoft::WRL::ComPtr<ID2D1SolidColorBrush> closeHoverBg;
        Microsoft::WRL::ComPtr<ID2D1SolidColorBrush> closeHoverFg;
        if (hoverClose) {
            rt->CreateSolidColorBrush(
                isDarkTheme ? D2D1::ColorF(239.0f / 255.0f, 68.0f / 255.0f, 68.0f / 255.0f, 0.26f)
                            : D2D1::ColorF(239.0f / 255.0f, 68.0f / 255.0f, 68.0f / 255.0f, 0.14f),
                &closeHoverBg);
            rt->CreateSolidColorBrush(
                isDarkTheme ? D2D1::ColorF(254.0f / 255.0f, 202.0f / 255.0f, 202.0f / 255.0f, 0.98f)
                            : D2D1::ColorF(220.0f / 255.0f, 38.0f / 255.0f, 38.0f / 255.0f, 0.98f),
                &closeHoverFg);
            if (closeHoverBg) rt->FillRoundedRectangle(&closePill, closeHoverBg.Get());
        } else if (brushBtn) {
            rt->FillRoundedRectangle(&closePill, brushBtn);
        }
        ID2D1SolidColorBrush* xStroke = (hoverClose && closeHoverFg) ? closeHoverFg.Get() : brushMuted;
        if (xStroke) {
            const float cx = (closeRect.left + closeRect.right) * 0.5f;
            const float cy = (closeRect.top + closeRect.bottom) * 0.5f;
            const float half = 4.6f * scale;
            const float sw = 1.65f * scale;
            rt->DrawLine(D2D1::Point2F(cx - half, cy - half), D2D1::Point2F(cx + half, cy + half), xStroke, sw);
            rt->DrawLine(D2D1::Point2F(cx + half, cy - half), D2D1::Point2F(cx - half, cy + half), xStroke, sw);
        }
    }
}

/// 绘制左侧原图底部居中的半透明微晶玻璃悬浮缩放控制条：[-] [100%] [+] | [适配]
inline void renderCanvasZoomBar(
    ID2D1RenderTarget* rt,
    const OcrCanvasZoomBarLayout& layout,
    float scale,
    bool isDarkTheme,
    float currentZoom,
    bool isPanned,
    OcrZoomBarButton hoveredBtn,
    IDWriteTextFormat* monoFormat,
    ID2D1SolidColorBrush* brushBtnHover,
    ID2D1SolidColorBrush* brushText,
    ID2D1SolidColorBrush* brushMuted,
    ID2D1SolidColorBrush* brushAccent) noexcept {
    if (!rt || !layout.visible) return;

    const float barR = (layout.barRect.bottom - layout.barRect.top) * 0.5f;
    const auto barRr = D2D1::RoundedRect(layout.barRect, barR, barR);

    Microsoft::WRL::ComPtr<ID2D1SolidColorBrush> glassBg;
    Microsoft::WRL::ComPtr<ID2D1SolidColorBrush> glassBorder;
    Microsoft::WRL::ComPtr<ID2D1SolidColorBrush> glassShadow;
    Microsoft::WRL::ComPtr<ID2D1SolidColorBrush> dividerBrush;

    rt->CreateSolidColorBrush(
        isDarkTheme ? D2D1::ColorF(17.0f / 255.0f, 21.0f / 255.0f, 31.0f / 255.0f, 0.88f)
                    : D2D1::ColorF(252.0f / 255.0f, 253.0f / 255.0f, 255.0f / 255.0f, 0.92f),
        &glassBg);
    rt->CreateSolidColorBrush(
        isDarkTheme ? D2D1::ColorF(1.0f, 1.0f, 1.0f, 0.16f)
                    : D2D1::ColorF(15.0f / 255.0f, 23.0f / 255.0f, 42.0f / 255.0f, 0.15f),
        &glassBorder);
    rt->CreateSolidColorBrush(
        D2D1::ColorF(0.0f, 0.0f, 0.0f, isDarkTheme ? 0.30f : 0.09f),
        &glassShadow);
    rt->CreateSolidColorBrush(
        isDarkTheme ? D2D1::ColorF(1.0f, 1.0f, 1.0f, 0.14f)
                    : D2D1::ColorF(15.0f / 255.0f, 23.0f / 255.0f, 42.0f / 255.0f, 0.14f),
        &dividerBrush);

    // 柔和底座投影
    if (glassShadow) {
        const auto shadowRr = D2D1::RoundedRect(
            D2D1::RectF(layout.barRect.left - 1.5f * scale, layout.barRect.top + 1.0f * scale,
                        layout.barRect.right + 1.5f * scale, layout.barRect.bottom + 3.0f * scale),
            barR + 1.5f * scale, barR + 1.5f * scale);
        rt->FillRoundedRectangle(&shadowRr, glassShadow.Get());
    }
    if (glassBg) rt->FillRoundedRectangle(&barRr, glassBg.Get());
    if (glassBorder) rt->DrawRoundedRectangle(&barRr, glassBorder.Get(), 1.0f * scale);

    const float clamped = OcrResultViewMath::clampZoom(currentZoom);
    const bool canZoomOut = clamped > OcrResultViewMath::kMinCanvasZoom + 0.005f;
    const bool canZoomIn = clamped < OcrResultViewMath::kMaxCanvasZoom - 0.005f;
    const bool isModifiedView = (std::abs(clamped - 1.0f) >= 0.005f) || isPanned;
    const float btnR = (layout.zoomOutRect.bottom - layout.zoomOutRect.top) * 0.5f;

    auto drawHoverPill = [&](const D2D1_RECT_F& rc, bool activeHover, bool enabled) {
        if (activeHover && enabled && brushBtnHover) {
            const auto rr = D2D1::RoundedRect(rc, btnR, btnR);
            rt->FillRoundedRectangle(&rr, brushBtnHover);
        }
    };

    // 1. [-] 缩小按钮
    drawHoverPill(layout.zoomOutRect, hoveredBtn == OcrZoomBarButton::ZoomOut, canZoomOut);
    if (ID2D1SolidColorBrush* fg = (hoveredBtn == OcrZoomBarButton::ZoomOut && canZoomOut) ? brushText : brushMuted) {
        const float prevOp = fg->GetOpacity();
        if (!canZoomOut) fg->SetOpacity(prevOp * 0.36f);
        const float cx = (layout.zoomOutRect.left + layout.zoomOutRect.right) * 0.5f;
        const float cy = (layout.zoomOutRect.top + layout.zoomOutRect.bottom) * 0.5f;
        const float half = 4.4f * scale;
        rt->DrawLine(D2D1::Point2F(cx - half, cy), D2D1::Point2F(cx + half, cy), fg, 1.6f * scale);
        if (!canZoomOut) fg->SetOpacity(prevOp);
    }

    // 2. [100%] 实时等宽缩放百分比按钮（点击复位 1.0f + 归零平移）
    drawHoverPill(layout.resetRect, hoveredBtn == OcrZoomBarButton::Reset, true);
    if (monoFormat) {
        const std::wstring pctLabel = std::to_wstring(OcrResultViewMath::zoomPercent(clamped)) + L"%";
        ID2D1SolidColorBrush* pctFg = (hoveredBtn == OcrZoomBarButton::Reset)
            ? brushText
            : (isModifiedView && brushAccent
                   ? (isDarkTheme ? brushText : brushAccent)
                   : brushText);
        if (pctFg) {
            rt->DrawTextW(pctLabel.c_str(), static_cast<UINT32>(pctLabel.size()),
                          monoFormat, layout.resetRect, pctFg, D2D1_DRAW_TEXT_OPTIONS_CLIP);
        }
    }

    // 3. [+] 放大按钮
    drawHoverPill(layout.zoomInRect, hoveredBtn == OcrZoomBarButton::ZoomIn, canZoomIn);
    if (ID2D1SolidColorBrush* fg = (hoveredBtn == OcrZoomBarButton::ZoomIn && canZoomIn) ? brushText : brushMuted) {
        const float prevOp = fg->GetOpacity();
        if (!canZoomIn) fg->SetOpacity(prevOp * 0.36f);
        const float cx = (layout.zoomInRect.left + layout.zoomInRect.right) * 0.5f;
        const float cy = (layout.zoomInRect.top + layout.zoomInRect.bottom) * 0.5f;
        const float half = 4.4f * scale;
        const float sw = 1.6f * scale;
        rt->DrawLine(D2D1::Point2F(cx - half, cy), D2D1::Point2F(cx + half, cy), fg, sw);
        rt->DrawLine(D2D1::Point2F(cx, cy - half), D2D1::Point2F(cx, cy + half), fg, sw);
        if (!canZoomIn) fg->SetOpacity(prevOp);
    }

    // 4. 纤细垂直分隔线
    if (dividerBrush) {
        rt->FillRectangle(layout.dividerRect, dividerBrush.Get());
    }

    // 5. [适配] 极简四角适配视图矢量图标
    drawHoverPill(layout.fitRect, hoveredBtn == OcrZoomBarButton::Fit, true);
    if (ID2D1SolidColorBrush* fg = (hoveredBtn == OcrZoomBarButton::Fit)
                                       ? brushText
                                       : (isModifiedView && brushAccent ? brushAccent : brushMuted)) {
        const float cx = (layout.fitRect.left + layout.fitRect.right) * 0.5f;
        const float cy = (layout.fitRect.top + layout.fitRect.bottom) * 0.5f;
        const float hx = 5.0f * scale;
        const float hy = 4.2f * scale;
        const float arm = 2.8f * scale;
        const float sw = 1.45f * scale;
        // 左上角
        rt->DrawLine(D2D1::Point2F(cx - hx, cy - hy + arm), D2D1::Point2F(cx - hx, cy - hy), fg, sw);
        rt->DrawLine(D2D1::Point2F(cx - hx, cy - hy), D2D1::Point2F(cx - hx + arm, cy - hy), fg, sw);
        // 右上角
        rt->DrawLine(D2D1::Point2F(cx + hx - arm, cy - hy), D2D1::Point2F(cx + hx, cy - hy), fg, sw);
        rt->DrawLine(D2D1::Point2F(cx + hx, cy - hy), D2D1::Point2F(cx + hx, cy - hy + arm), fg, sw);
        // 左下角
        rt->DrawLine(D2D1::Point2F(cx - hx, cy + hy - arm), D2D1::Point2F(cx - hx, cy + hy), fg, sw);
        rt->DrawLine(D2D1::Point2F(cx - hx, cy + hy), D2D1::Point2F(cx - hx + arm, cy + hy), fg, sw);
        // 右下角
        rt->DrawLine(D2D1::Point2F(cx + hx - arm, cy + hy), D2D1::Point2F(cx + hx, cy + hy), fg, sw);
        rt->DrawLine(D2D1::Point2F(cx + hx, cy + hy), D2D1::Point2F(cx + hx, cy + hy - arm), fg, sw);
        // 中心定位小方点
        const float dot = 1.35f * scale;
        rt->FillRectangle(D2D1::RectF(cx - dot, cy - dot, cx + dot, cy + dot), fg);
    }
}

}  // namespace detail
}  // namespace tools3000::ocr

#endif  // TOOLS3000_OCR_OCRRESULTVIEWMATH_H

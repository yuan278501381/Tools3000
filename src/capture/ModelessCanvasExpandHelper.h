#pragma once
// ─────────────────────────────────────────────────────────────────────────────
// ModelessCanvasExpandHelper.h — 非模态透明标注编辑器外扩画布几何、预览棋盘格与
//                                透明 BGRA 无损标注合成管线 (SSOT / Issue #464)
//
// 核心职责:
//   1. 放开 modelessPinEdit 选区 8 向拖拽手柄：允许往原图边界外任意扩展（受显示器工作区合理夹紧）；
//   2. 在外扩区域与透明底图区域渲染世界坐标对齐的精致浅/深透明棋盘格底纹，保证拖动零闪烁；
//   3. 确认导出时将外扩区保持纯净透明 (Alpha=0)，并通过黑/白双底差值精确反解外扩透明区域内
//      所有矢量标注（箭头/文字/矩形/序号/画笔/椭圆等）的真实抗锯齿 Alpha 通道，输出真 BGRA 成品图。
//
// Copyright (c) 2026 Yy1 (yuan278501381). All rights reserved.
// ─────────────────────────────────────────────────────────────────────────────

#ifndef TOOLS3000_CAPTURE_MODELESSCANVASEXPANDHELPER_H
#define TOOLS3000_CAPTURE_MODELESSCANVASEXPANDHELPER_H

#ifndef NOMINMAX
#define NOMINMAX
#endif

#include "capture/CaptureSelectionGeometry.h"
#include "capture/CaptureState.h"
#include "capture/MarkupBaseHelper.h"
#include "capture/MarkupEngine.h"

#include <d2d1.h>
#include <windows.h>
#include <wrl/client.h>
#ifdef small
#undef small
#endif
#include <opencv2/core.hpp>
#include <opencv2/imgproc.hpp>

#include <algorithm>
#include <cmath>
#include <cstdint>
#include <vector>

namespace tools3000::capture::modeless_canvas_expand {

constexpr int kCheckerCellPx = 10;

/// 外扩/裁切画布与原图之间的相对几何关系（纯值对象，供渲染、导出与单测共用）
struct ExpandedCanvasPlacement {
    int offsetX = 0;         ///< 原图左上角在新画布坐标系中的 X 偏移（外扩左侧时 > 0，裁切左侧时 < 0）
    int offsetY = 0;         ///< 原图左上角在新画布坐标系中的 Y 偏移
    int canvasWidth = 0;     ///< 目标选区画布宽度
    int canvasHeight = 0;    ///< 目标选区画布高度
    bool isExpanded = false; ///< 目标选区是否至少有一边超出原图物理边界
    cv::Rect srcRoi{};       ///< 原图内部有效交集区域
    cv::Rect dstRoi{};       ///< 新画布内部放置原图交集的目标区域
};

/// 计算目标选区 targetRect 相对原图 (baseOrigin, baseW x baseH) 的精确放置几何
inline ExpandedCanvasPlacement computeExpandedCanvasPlacement(
    POINT baseOrigin,
    int baseW,
    int baseH,
    const cv::Rect& targetRect) noexcept {
    ExpandedCanvasPlacement p{};
    if (baseW <= 0 || baseH <= 0 || targetRect.width <= 0 || targetRect.height <= 0) {
        return p;
    }
    p.canvasWidth = targetRect.width;
    p.canvasHeight = targetRect.height;
    p.offsetX = baseOrigin.x - targetRect.x;
    p.offsetY = baseOrigin.y - targetRect.y;

    const cv::Rect localTarget(
        targetRect.x - baseOrigin.x,
        targetRect.y - baseOrigin.y,
        targetRect.width,
        targetRect.height);
    const cv::Rect baseBounds(0, 0, baseW, baseH);
    p.srcRoi = localTarget & baseBounds;
    if (p.srcRoi.width > 0 && p.srcRoi.height > 0) {
        p.dstRoi = cv::Rect(
            p.srcRoi.x - localTarget.x,
            p.srcRoi.y - localTarget.y,
            p.srcRoi.width,
            p.srcRoi.height);
    }
    p.isExpanded =
        (targetRect.x < baseOrigin.x) ||
        (targetRect.y < baseOrigin.y) ||
        (targetRect.x + targetRect.width > baseOrigin.x + baseW) ||
        (targetRect.y + targetRect.height > baseOrigin.y + baseH);
    return p;
}

/// 检测 4 通道 BGRA 图像是否包含任意非全不透明像素 (alpha < 255)
inline bool imageHasTransparency(const cv::Mat& img) noexcept {
    if (img.empty() || img.channels() != 4) {
        return false;
    }
    for (int y = 0; y < img.rows; ++y) {
        const auto* row = img.ptr<cv::Vec4b>(y);
        for (int x = 0; x < img.cols; ++x) {
            if (row[x][3] < 255) {
                return true;
            }
        }
    }
    return false;
}

/// O(1) 缓存查询 CaptureState::pinEditBaseImage 是否含透明像素（仅在底图内容变更时扫描一次，彻底消灭热路径逐像素扫描）
inline bool cachedPinEditBaseHasAlpha(CaptureState& state) noexcept {
    const cv::Mat& img = state.pinEditBaseImage;
    if (img.empty()) {
        state.invalidatePinEditBaseAlphaCache();
        return false;
    }
    if (state.pinEditBaseAlphaValid &&
        state.pinEditBaseAlphaDataPtr == img.data &&
        state.pinEditBaseAlphaRows == img.rows &&
        state.pinEditBaseAlphaCols == img.cols &&
        state.pinEditBaseAlphaChannels == img.channels()) {
        return state.pinEditBaseHasAlpha;
    }
    state.pinEditBaseHasAlpha = imageHasTransparency(img);
    state.pinEditBaseAlphaValid = true;
    state.pinEditBaseAlphaDataPtr = img.data;
    state.pinEditBaseAlphaRows = img.rows;
    state.pinEditBaseAlphaCols = img.cols;
    state.pinEditBaseAlphaChannels = img.channels();
    return state.pinEditBaseHasAlpha;
}

/// 构造按当前显示器工作区夹紧的合法覆盖层内扩画布边界（留出 8px 握持余量，防手柄飞出屏外）
inline RECT computeWorkAreaClampInCanvas(HWND hwnd, float surfW, float surfH) noexcept {
    const int sw = (std::max)(32, static_cast<int>(std::floor(surfW)));
    const int sh = (std::max)(32, static_cast<int>(std::floor(surfH)));
    RECT fallback{8, 8, (std::max)(16, sw - 8), (std::max)(16, sh - 8)};
    if (!hwnd || !IsWindow(hwnd)) {
        return fallback;
    }
    RECT winRc{};
    if (!GetWindowRect(hwnd, &winRc)) {
        return fallback;
    }
    HMONITOR hMon = MonitorFromWindow(hwnd, MONITOR_DEFAULTTONEAREST);
    MONITORINFO mi{};
    mi.cbSize = sizeof(mi);
    if (!hMon || !GetMonitorInfoW(hMon, &mi)) {
        return fallback;
    }
    const LONG pad = 8;
    const LONG l = std::clamp<LONG>(mi.rcWork.left - winRc.left + pad, 0, sw - 16);
    const LONG t = std::clamp<LONG>(mi.rcWork.top - winRc.top + pad, 0, sh - 16);
    const LONG r = std::clamp<LONG>(mi.rcWork.right - winRc.left - pad, l + 16, sw);
    const LONG b = std::clamp<LONG>(mi.rcWork.bottom - winRc.top - pad, t + 16, sh);
    return RECT{l, t, r, b};
}

/// 非模态贴图/Sidecar 编辑器的放开式 8 向选区调整（支持向外扩画布与向内裁切，受 clampBounds 合理夹紧）。
/// 返回 true 表示选区几何发生非平移变化，需刷新标注底图。
inline bool adjustModelessSelectionExpandable(
    CaptureState& state,
    const RECT& startRect,
    HitArea handle,
    int totalDx,
    int totalDy,
    const RECT& clampBounds) {
    const LONG minL = clampBounds.left;
    const LONG minT = clampBounds.top;
    const LONG maxR = (std::max)(minL + 16L, clampBounds.right);
    const LONG maxB = (std::max)(minT + 16L, clampBounds.bottom);

    if (handle == HitArea::Body) {
        const int curW = (std::max)(1, static_cast<int>(startRect.right - startRect.left));
        const int curH = (std::max)(1, static_cast<int>(startRect.bottom - startRect.top));
        const int nextLeft = std::clamp<int>(
            static_cast<int>(startRect.left) + totalDx,
            static_cast<int>(minL),
            (std::max)(static_cast<int>(minL), static_cast<int>(maxR) - curW));
        const int nextTop = std::clamp<int>(
            static_cast<int>(startRect.top) + totalDy,
            static_cast<int>(minT),
            (std::max)(static_cast<int>(minT), static_cast<int>(maxB) - curH));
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

    // 放开至显示器工作区范围：将 startRect 平移到 [0, clampW] x [0, clampH] 后调用通用 8 向求解器
    const RECT relStart{
        startRect.left - minL,
        startRect.top - minT,
        startRect.right - minL,
        startRect.bottom - minT};
    const float clampW = static_cast<float>(maxR - minL);
    const float clampH = static_cast<float>(maxB - minT);
    const RECT relAdjusted = resolveAdjustedSelectionRect(
        relStart, handle, totalDx, totalDy, state.aspectRatio, clampW, clampH, 8.0f);
    state.dragStart = {relAdjusted.left + minL, relAdjusted.top + minT};
    state.dragEnd = {relAdjusted.right + minL, relAdjusted.bottom + minT};
    state.toolbarLayoutValid = false;
    return true;
}

/// 棋盘格明/暗主题配色（BGR 字节顺序，供预览底图与 D2D 绘制保持 100% 视觉同构）
struct CheckerPalette {
    cv::Vec3b lightBgr;
    cv::Vec3b darkBgr;
};

inline CheckerPalette resolveCheckerPalette(bool darkTheme) noexcept {
    if (darkTheme) {
        // 深色主题温和石板棋盘格：#2D3440 / #222832
        return {cv::Vec3b(64, 52, 45), cv::Vec3b(50, 40, 34)};
    }
    // 浅色主题极简清透棋盘格：#F8FAFC / #E2E8F0
    return {cv::Vec3b(252, 250, 248), cv::Vec3b(240, 232, 226)};
}

/// 构建带世界坐标对齐透明棋盘格底纹的 CV_8UC3 预览底图（专供 MarkupEngine 实时交互预览使用，绝不进入导出成品）
inline cv::Mat buildCheckerboardPreviewBase(
    const cv::Mat& baseImage,
    POINT baseOrigin,
    const cv::Rect& targetRect,
    bool darkTheme,
    int cellPx = kCheckerCellPx) {
    if (targetRect.width <= 0 || targetRect.height <= 0) {
        return {};
    }
    const int cell = (std::max)(4, cellPx);
    const CheckerPalette pal = resolveCheckerPalette(darkTheme);
    cv::Mat preview(targetRect.height, targetRect.width, CV_8UC3);

    for (int y = 0; y < targetRect.height; ++y) {
        auto* row = preview.ptr<cv::Vec3b>(y);
        const int gy = (targetRect.y + y) >= 0
            ? ((targetRect.y + y) / cell)
            : (((targetRect.y + y) - cell + 1) / cell);
        for (int x = 0; x < targetRect.width; ++x) {
            const int gx = (targetRect.x + x) >= 0
                ? ((targetRect.x + x) / cell)
                : (((targetRect.x + x) - cell + 1) / cell);
            row[x] = (((gx + gy) & 1) == 0) ? pal.lightBgr : pal.darkBgr;
        }
    }

    if (baseImage.empty()) {
        return preview;
    }

    const auto pl = computeExpandedCanvasPlacement(baseOrigin, baseImage.cols, baseImage.rows, targetRect);
    if (pl.srcRoi.width <= 0 || pl.srcRoi.height <= 0) {
        return preview;
    }

    cv::Mat srcPart = baseImage(pl.srcRoi);
    cv::Mat dstPart = preview(pl.dstRoi);
    if (srcPart.channels() == 3) {
        srcPart.copyTo(dstPart);
    } else if (srcPart.channels() == 1) {
        cv::cvtColor(srcPart, dstPart, cv::COLOR_GRAY2BGR);
    } else if (srcPart.channels() == 4) {
        for (int y = 0; y < srcPart.rows; ++y) {
            const auto* sp = srcPart.ptr<cv::Vec4b>(y);
            auto* dp = dstPart.ptr<cv::Vec3b>(y);
            for (int x = 0; x < srcPart.cols; ++x) {
                const uint32_t a = sp[x][3];
                if (a == 255u) {
                    dp[x] = cv::Vec3b(sp[x][0], sp[x][1], sp[x][2]);
                } else if (a > 0u) {
                    const uint32_t inv = 255u - a;
                    dp[x][0] = static_cast<uint8_t>((static_cast<uint32_t>(sp[x][0]) * a + static_cast<uint32_t>(dp[x][0]) * inv + 127u) / 255u);
                    dp[x][1] = static_cast<uint8_t>((static_cast<uint32_t>(sp[x][1]) * a + static_cast<uint32_t>(dp[x][1]) * inv + 127u) / 255u);
                    dp[x][2] = static_cast<uint8_t>((static_cast<uint32_t>(sp[x][2]) * a + static_cast<uint32_t>(dp[x][2]) * inv + 127u) / 255u);
                }
            }
        }
    }
    return preview;
}

/// 创建 2*cellPx × 2*cellPx (默认 20×20) 世界坐标对齐的平铺棋盘格位图与 WRAP 画刷（1 次 Draw Call 替代 7000 次 FillRectangle）
inline bool createCheckerboardBrush(
    ID2D1RenderTarget* rt,
    bool darkTheme,
    Microsoft::WRL::ComPtr<ID2D1Bitmap>& outBitmap,
    Microsoft::WRL::ComPtr<ID2D1BitmapBrush>& outBrush,
    int cellPx = kCheckerCellPx) {
    outBitmap.Reset();
    outBrush.Reset();
    if (!rt) return false;

    const int cell = (std::max)(4, cellPx);
    const int tileDim = cell * 2;
    const CheckerPalette pal = resolveCheckerPalette(darkTheme);
    std::vector<uint8_t> pixels(static_cast<size_t>(tileDim) * static_cast<size_t>(tileDim) * 4u, 255u);
    for (int y = 0; y < tileDim; ++y) {
        const int gy = y / cell;
        uint8_t* row = pixels.data() + static_cast<size_t>(y) * static_cast<size_t>(tileDim) * 4u;
        for (int x = 0; x < tileDim; ++x) {
            const int gx = x / cell;
            const cv::Vec3b& c = (((gx + gy) & 1) == 0) ? pal.lightBgr : pal.darkBgr;
            row[x * 4 + 0] = c[0];
            row[x * 4 + 1] = c[1];
            row[x * 4 + 2] = c[2];
            row[x * 4 + 3] = 255u;
        }
    }

    const D2D1_BITMAP_PROPERTIES bmpProps = D2D1::BitmapProperties(
        D2D1::PixelFormat(DXGI_FORMAT_B8G8R8A8_UNORM, D2D1_ALPHA_MODE_PREMULTIPLIED));
    if (FAILED(rt->CreateBitmap(
            D2D1::SizeU(static_cast<UINT32>(tileDim), static_cast<UINT32>(tileDim)),
            pixels.data(),
            static_cast<UINT32>(tileDim * 4),
            bmpProps,
            outBitmap.GetAddressOf())) || !outBitmap) {
        outBitmap.Reset();
        return false;
    }

    const D2D1_BITMAP_BRUSH_PROPERTIES brushProps = D2D1::BitmapBrushProperties(
        D2D1_EXTEND_MODE_WRAP,
        D2D1_EXTEND_MODE_WRAP,
        D2D1_BITMAP_INTERPOLATION_MODE_NEAREST_NEIGHBOR);
    if (FAILED(rt->CreateBitmapBrush(outBitmap.Get(), brushProps, outBrush.GetAddressOf())) || !outBrush) {
        outBitmap.Reset();
        outBrush.Reset();
        return false;
    }
    outBrush->SetTransform(D2D1::Matrix3x2F::Identity());
    return true;
}

/// 使用预缓存平铺棋盘格画刷以 1 次 Draw Call 绘制世界坐标绝对静止的棋盘格底纹（零漂移、零几何裁剪层开销）
inline void drawD2DCheckerboardBackdropWithBrush(
    ID2D1RenderTarget* rt,
    ID2D1BitmapBrush* checkerBrush,
    const D2D1_RECT_F& selRect,
    float cornerRadiusPx) noexcept {
    if (!rt || !checkerBrush || selRect.right <= selRect.left || selRect.bottom <= selRect.top) {
        return;
    }
    checkerBrush->SetTransform(D2D1::Matrix3x2F::Identity());
    if (cornerRadiusPx > 0.5f) {
        rt->FillRoundedRectangle(
            D2D1::RoundedRect(selRect, cornerRadiusPx, cornerRadiusPx),
            checkerBrush);
    } else {
        rt->FillRectangle(selRect, checkerBrush);
    }
}

/// 在 Direct2D 层绘制与 buildCheckerboardPreviewBase 100% 同格同色对齐的透明棋盘格底纹
inline void drawD2DCheckerboardBackdrop(
    ID2D1RenderTarget* rt,
    ID2D1Factory* factory,
    const D2D1_RECT_F& selRect,
    float cornerRadiusPx,
    bool darkTheme,
    int cellPx = kCheckerCellPx) {
    if (!rt || selRect.right <= selRect.left || selRect.bottom <= selRect.top) {
        return;
    }
    // 优先使用 20×20 平铺位图画刷 1 次 Draw Call 完成绘制
    Microsoft::WRL::ComPtr<ID2D1Bitmap> tileBmp;
    Microsoft::WRL::ComPtr<ID2D1BitmapBrush> tileBrush;
    if (createCheckerboardBrush(rt, darkTheme, tileBmp, tileBrush, cellPx)) {
        drawD2DCheckerboardBackdropWithBrush(rt, tileBrush.Get(), selRect, cornerRadiusPx);
        return;
    }

    const int cell = (std::max)(4, cellPx);
    const CheckerPalette pal = resolveCheckerPalette(darkTheme);
    Microsoft::WRL::ComPtr<ID2D1SolidColorBrush> lightBrush;
    Microsoft::WRL::ComPtr<ID2D1SolidColorBrush> darkBrush;
    rt->CreateSolidColorBrush(
        D2D1::ColorF(pal.lightBgr[2] / 255.0f, pal.lightBgr[1] / 255.0f, pal.lightBgr[0] / 255.0f, 1.0f),
        lightBrush.GetAddressOf());
    rt->CreateSolidColorBrush(
        D2D1::ColorF(pal.darkBgr[2] / 255.0f, pal.darkBgr[1] / 255.0f, pal.darkBgr[0] / 255.0f, 1.0f),
        darkBrush.GetAddressOf());
    if (!lightBrush || !darkBrush) return;

    Microsoft::WRL::ComPtr<ID2D1Layer> clipLayer;
    bool pushedRoundedClip = false;
    if (cornerRadiusPx > 0.5f && factory) {
        Microsoft::WRL::ComPtr<ID2D1RoundedRectangleGeometry> geo;
        if (SUCCEEDED(factory->CreateRoundedRectangleGeometry(
                D2D1::RoundedRect(selRect, cornerRadiusPx, cornerRadiusPx), geo.GetAddressOf())) && geo) {
            if (SUCCEEDED(rt->CreateLayer(clipLayer.GetAddressOf())) && clipLayer) {
                rt->PushLayer(D2D1::LayerParameters(selRect, geo.Get(), D2D1_ANTIALIAS_MODE_PER_PRIMITIVE), clipLayer.Get());
                pushedRoundedClip = true;
            }
        }
    }
    if (!pushedRoundedClip) {
        rt->PushAxisAlignedClip(selRect, D2D1_ANTIALIAS_MODE_ALIASED);
    }

    rt->FillRectangle(selRect, lightBrush.Get());
    const int x0 = static_cast<int>(std::floor(selRect.left));
    const int y0 = static_cast<int>(std::floor(selRect.top));
    const int x1 = static_cast<int>(std::ceil(selRect.right));
    const int y1 = static_cast<int>(std::ceil(selRect.bottom));
    const int startCol = (x0 >= 0) ? (x0 / cell) : ((x0 - cell + 1) / cell);
    const int startRow = (y0 >= 0) ? (y0 / cell) : ((y0 - cell + 1) / cell);
    const int endCol = (x1 >= 0) ? ((x1 + cell - 1) / cell) : (x1 / cell);
    const int endRow = (y1 >= 0) ? ((y1 + cell - 1) / cell) : (y1 / cell);

    for (int r = startRow; r < endRow; ++r) {
        const float ty = static_cast<float>(r * cell);
        const float by = static_cast<float>((r + 1) * cell);
        for (int c = startCol; c < endCol; ++c) {
            if (((r + c) & 1) == 0) continue;
            const float lx = static_cast<float>(c * cell);
            const float rx = static_cast<float>((c + 1) * cell);
            rt->FillRectangle(D2D1::RectF(lx, ty, rx, by), darkBrush.Get());
        }
    }

    if (pushedRoundedClip) {
        rt->PopLayer();
    } else {
        rt->PopAxisAlignedClip();
    }
}

/// 同步非模态编辑态的标注引擎预览底图：
/// - 选区超出原图范围或原图含透明通道 -> 使用棋盘格预览底图（外扩区不盖黑，标注清晰可见）并平移标注；
/// - 选区完全在全不透明原图内部 -> 走标准零开销 syncOffsetMarkupBase。
inline bool syncModelessPreviewMarkupBase(
    CaptureState& state,
    const cv::Rect& targetRect,
    bool darkTheme,
    bool forceRebuild = false) {
    if (!state.modelessPinEdit || state.pinEditBaseImage.empty() ||
        targetRect.width <= 0 || targetRect.height <= 0) {
        return false;
    }

    const auto pl = computeExpandedCanvasPlacement(
        state.pinEditOrigin, state.pinEditBaseImage.cols, state.pinEditBaseImage.rows, targetRect);
    const bool needsTransparencyBackdrop = pl.isExpanded || cachedPinEditBaseHasAlpha(state);

    if (!needsTransparencyBackdrop) {
        if (!forceRebuild && state.markupBaseReady && state.markupBaseRect == targetRect &&
            state.markup.hasBaseImage() &&
            state.markup.baseWidth() == targetRect.width &&
            state.markup.baseHeight() == targetRect.height) {
            return false;
        }
        syncOffsetMarkupBase(
            state.pinEditBaseImage, state.pinEditOrigin, targetRect,
            state.markupBaseReady, state.markupBaseRect, state.markup);
        return true;
    }

    if (!forceRebuild && state.markupBaseReady && state.markupBaseRect == targetRect &&
        state.markup.hasBaseImage() &&
        state.markup.baseWidth() == targetRect.width &&
        state.markup.baseHeight() == targetRect.height) {
        return false;
    }

    cv::Mat previewCanvas = buildCheckerboardPreviewBase(
        state.pinEditBaseImage, state.pinEditOrigin, targetRect, darkTheme);
    if (previewCanvas.empty()) {
        return false;
    }

    if (state.markupBaseReady && state.markup.hasAnyMarkup()) {
        const int dx = state.markupBaseRect.x - targetRect.x;
        const int dy = state.markupBaseRect.y - targetRect.y;
        if (dx != 0 || dy != 0) {
            state.markup.translateAll(dx, dy);
        }
        state.markup.updateBaseImage(previewCanvas);
    } else {
        state.markup.setBaseImage(previewCanvas);
    }
    state.markupBaseRect = targetRect;
    state.markupBaseReady = true;
    return true;
}

/// 构建外扩/裁切后的纯净干净底图 (CV_8UC4，外扩区 Alpha=0 全透明，原图区 1:1 保留原 RGB 与 Alpha)
inline cv::Mat buildExpandedCleanBaseBgra(
    const cv::Mat& cleanBase,
    POINT baseOrigin,
    const cv::Rect& targetRect) {
    if (cleanBase.empty() || targetRect.width <= 0 || targetRect.height <= 0) {
        return {};
    }
    cv::Mat out = cv::Mat::zeros(targetRect.height, targetRect.width, CV_8UC4);
    const auto pl = computeExpandedCanvasPlacement(baseOrigin, cleanBase.cols, cleanBase.rows, targetRect);
    if (pl.srcRoi.width <= 0 || pl.srcRoi.height <= 0) {
        return out;
    }

    cv::Mat srcPart = cleanBase(pl.srcRoi);
    cv::Mat dstPart = out(pl.dstRoi);
    if (srcPart.channels() == 4) {
        srcPart.copyTo(dstPart);
    } else if (srcPart.channels() == 3) {
        cv::cvtColor(srcPart, dstPart, cv::COLOR_BGR2BGRA);
    } else if (srcPart.channels() == 1) {
        cv::cvtColor(srcPart, dstPart, cv::COLOR_GRAY2BGRA);
    }
    return out;
}

/// 外扩透明画布与矢量标注的真 Alpha 高质量导出合成器 (SSOT)：
///   - outCleanBase：外扩/裁切后的干净底图（若含透明区或外扩则为 CV_8UC4，否则为紧凑原格式）；
///   - outComposited：最终交付成品图（透明外扩区内所有标注精确反解直通 BGRA Alpha 通道）。
inline bool composeExpandedOutput(
    const cv::Mat& cleanBase,
    POINT baseOrigin,
    const cv::Rect& targetRect,
    const std::vector<MarkupElement>& elements,
    cv::Mat& outCleanBase,
    cv::Mat& outComposited) {
    outCleanBase.release();
    outComposited.release();
    if (cleanBase.empty() || targetRect.width <= 0 || targetRect.height <= 0) {
        return false;
    }

    const auto pl = computeExpandedCanvasPlacement(baseOrigin, cleanBase.cols, cleanBase.rows, targetRect);
    const bool hasAlpha = pl.isExpanded || imageHasTransparency(cleanBase);

    if (!hasAlpha) {
        // 全不透明且未外扩：走零损耗常规路径
        outCleanBase = cropOffsetMarkupBase(cleanBase, baseOrigin, targetRect);
        if (outCleanBase.empty()) return false;
        if (elements.empty()) {
            outComposited = outCleanBase.clone();
            return true;
        }
        MarkupEngine engine;
        engine.setBaseImage(outCleanBase);
        engine.importElements(elements);
        outComposited = engine.getCompositeImage(false, false);
        return !outComposited.empty();
    }

    // 外扩透明画布或透明原图路径
    cv::Mat cleanBgra = buildExpandedCleanBaseBgra(cleanBase, baseOrigin, targetRect);
    if (cleanBgra.empty()) return false;
    outCleanBase = cleanBgra;

    if (elements.empty()) {
        outComposited = cleanBgra.clone();
        return true;
    }

    // 构造黑底与白底两张 CV_8UC3 合成垫片，保留原图不透明区域 100% 原始像素
    cv::Mat matteBlack(targetRect.height, targetRect.width, CV_8UC3);
    cv::Mat matteWhite(targetRect.height, targetRect.width, CV_8UC3);
    for (int y = 0; y < cleanBgra.rows; ++y) {
        const auto* sp = cleanBgra.ptr<cv::Vec4b>(y);
        auto* bp = matteBlack.ptr<cv::Vec3b>(y);
        auto* wp = matteWhite.ptr<cv::Vec3b>(y);
        for (int x = 0; x < cleanBgra.cols; ++x) {
            const uint32_t a = sp[x][3];
            if (a == 255u) {
                const cv::Vec3b bgr(sp[x][0], sp[x][1], sp[x][2]);
                bp[x] = bgr;
                wp[x] = bgr;
            } else if (a == 0u) {
                bp[x] = cv::Vec3b(0, 0, 0);
                wp[x] = cv::Vec3b(255, 255, 255);
            } else {
                const uint32_t inv = 255u - a;
                for (int c = 0; c < 3; ++c) {
                    bp[x][c] = static_cast<uint8_t>((static_cast<uint32_t>(sp[x][c]) * a + 127u) / 255u);
                    wp[x][c] = static_cast<uint8_t>((static_cast<uint32_t>(sp[x][c]) * a + 255u * inv + 127u) / 255u);
                }
            }
        }
    }

    // 固定 Text 元素的 Auto 描边色，确保黑/白双底绘制出的描边完全一致，杜绝反解 Alpha 偏差
    std::vector<MarkupElement> stabilized = elements;
    for (auto& elem : stabilized) {
        elem.isActive = false;
        elem.isEditing = false;
        if (elem.tool == MarkupTool::Text && elem.textOutline && elem.textOutlineColor.isAuto()) {
            const cv::Rect box = elem.getBoundingBox();
            elem.textOutlineColor = resolveTextOutlineColor(
                elem.color, elem.textOutlineColor, matteWhite, box,
                elem.fill, elem.textBoxFill, elem.textBoxFillColor);
        }
    }

    MarkupEngine engineBlack;
    engineBlack.setBaseImage(matteBlack);
    engineBlack.importElements(stabilized);
    const cv::Mat outBlack = engineBlack.getCompositeImage(false, false);

    MarkupEngine engineWhite;
    engineWhite.setBaseImage(matteWhite);
    engineWhite.importElements(stabilized);
    const cv::Mat outWhite = engineWhite.getCompositeImage(false, false);

    if (outBlack.empty() || outWhite.empty() ||
        outBlack.size() != cleanBgra.size() || outWhite.size() != cleanBgra.size()) {
        return false;
    }

    cv::Mat result(cleanBgra.rows, cleanBgra.cols, CV_8UC4);
    for (int y = 0; y < cleanBgra.rows; ++y) {
        const auto* baseRow = cleanBgra.ptr<cv::Vec4b>(y);
        const auto* rowB = outBlack.ptr<cv::Vec3b>(y);
        const auto* rowW = outWhite.ptr<cv::Vec3b>(y);
        auto* outRow = result.ptr<cv::Vec4b>(y);
        for (int x = 0; x < cleanBgra.cols; ++x) {
            if (baseRow[x][3] == 255u) {
                outRow[x] = cv::Vec4b(rowB[x][0], rowB[x][1], rowB[x][2], 255u);
                continue;
            }
            const int db = static_cast<int>(rowW[x][0]) - static_cast<int>(rowB[x][0]);
            const int dg = static_cast<int>(rowW[x][1]) - static_cast<int>(rowB[x][1]);
            const int dr = static_cast<int>(rowW[x][2]) - static_cast<int>(rowB[x][2]);
            const int aB = std::clamp(255 - db, 0, 255);
            const int aG = std::clamp(255 - dg, 0, 255);
            const int aR = std::clamp(255 - dr, 0, 255);
            const int alpha = (aB + aG + aR + 1) / 3;
            if (alpha <= 0) {
                outRow[x] = cv::Vec4b(0, 0, 0, 0);
            } else if (alpha >= 255) {
                outRow[x] = cv::Vec4b(rowB[x][0], rowB[x][1], rowB[x][2], 255u);
            } else {
                const uint8_t bOut = static_cast<uint8_t>(std::clamp((static_cast<int>(rowB[x][0]) * 255 + alpha / 2) / alpha, 0, 255));
                const uint8_t gOut = static_cast<uint8_t>(std::clamp((static_cast<int>(rowB[x][1]) * 255 + alpha / 2) / alpha, 0, 255));
                const uint8_t rOut = static_cast<uint8_t>(std::clamp((static_cast<int>(rowB[x][2]) * 255 + alpha / 2) / alpha, 0, 255));
                outRow[x] = cv::Vec4b(bOut, gOut, rOut, static_cast<uint8_t>(alpha));
            }
        }
    }

    outComposited = std::move(result);
    return true;
}

}  // namespace tools3000::capture::modeless_canvas_expand

#endif  // TOOLS3000_CAPTURE_MODELESSCANVASEXPANDHELPER_H

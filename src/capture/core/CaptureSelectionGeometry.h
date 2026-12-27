#pragma once
// ─────────────────────────────────────────────────────────────────────────────
// CaptureSelectionGeometry.h — 截图选区比例锁定与几何解算单一事实源 (SSOT)
//
// 职责:
//   1. 统一定义宽高比预设的目标浮点比例值，杜绝跨文件重复 switch；
//   2. 为 WM_MOUSEMOVE 拖拽框选与 WM_LBUTTONUP 松手提交提供 100% 同源的
//      「光标内切包围 (Cursor-Bounded Inscribed)」终点解算，根治拉大框松手瞬缩、
//      光标下方凭空多出高亮与选区冲出画布边界等缺陷；
//   3. 为 8 方向控制点等比缩放提供边界安全夹取，防止碰壁后比例被单边压扁破坏。
// ─────────────────────────────────────────────────────────────────────────────

#ifndef TOOLS3000_CAPTURE_CAPTURESELECTIONGEOMETRY_H
#define TOOLS3000_CAPTURE_CAPTURESELECTIONGEOMETRY_H

#include "capture/core/CaptureToolbarModel.h"
#include <windows.h>
#include <algorithm>
#include <array>
#include <cmath>
#include <cstdint>
#include <cstdlib>
#include <string_view>

namespace tools3000::capture {

/// 返回预设比例的目标宽高比 (width / height)；自由模式返回 0.0f。
[[nodiscard]] inline float resolveAspectRatioValue(AspectRatioPreset preset) noexcept {
    switch (preset) {
        case AspectRatioPreset::Ratio_16_9:   return 16.0f / 9.0f;
        case AspectRatioPreset::Ratio_4_3:    return 4.0f / 3.0f;
        case AspectRatioPreset::Ratio_1_1:    return 1.0f;
        case AspectRatioPreset::Ratio_Golden: return 1.61803398875f;
        case AspectRatioPreset::Ratio_3_2:    return 3.0f / 2.0f;
        case AspectRatioPreset::Ratio_16_10:  return 16.0f / 10.0f;
        case AspectRatioPreset::Ratio_21_9:   return 21.0f / 9.0f;
        case AspectRatioPreset::Ratio_9_16:   return 9.0f / 16.0f;
        case AspectRatioPreset::Ratio_3_4:    return 3.0f / 4.0f;
        case AspectRatioPreset::Ratio_2_3:    return 2.0f / 3.0f;
        default:                              return 0.0f;
    }
}

/// 选区比例弹窗展示顺序（3 列 × 4 行，第 0 项自由跨 2 列，11 项零空洞对称排布）(#478)
inline constexpr std::array<AspectRatioPreset, static_cast<std::size_t>(AspectRatioPreset::COUNT)>
kAspectRatioPopupDisplayOrder = {
    AspectRatioPreset::Free,
    AspectRatioPreset::Ratio_1_1,
    AspectRatioPreset::Ratio_4_3,
    AspectRatioPreset::Ratio_3_2,
    AspectRatioPreset::Ratio_16_9,
    AspectRatioPreset::Ratio_16_10,
    AspectRatioPreset::Ratio_21_9,
    AspectRatioPreset::Ratio_Golden,
    AspectRatioPreset::Ratio_9_16,
    AspectRatioPreset::Ratio_3_4,
    AspectRatioPreset::Ratio_2_3,
};

/// 预设比例简短标签（用于尺寸胶囊微标与气泡网格单元格）
[[nodiscard]] inline const wchar_t* aspectRatioShortLabel(AspectRatioPreset preset, bool chinese) noexcept {
    switch (preset) {
        case AspectRatioPreset::Ratio_16_9:   return L"16:9";
        case AspectRatioPreset::Ratio_4_3:    return L"4:3";
        case AspectRatioPreset::Ratio_1_1:    return L"1:1";
        case AspectRatioPreset::Ratio_Golden: return L"1.618:1";
        case AspectRatioPreset::Ratio_3_2:    return L"3:2";
        case AspectRatioPreset::Ratio_16_10:  return L"16:10";
        case AspectRatioPreset::Ratio_21_9:   return L"21:9";
        case AspectRatioPreset::Ratio_9_16:   return L"9:16";
        case AspectRatioPreset::Ratio_3_4:    return L"3:4";
        case AspectRatioPreset::Ratio_2_3:    return L"2:3";
        case AspectRatioPreset::Free:
        default:
            return chinese ? L"自由比例" : L"Free";
    }
}

/// 互换横竖比例预设（16:9 <-> 9:16, 4:3 <-> 3:4, 3:2 <-> 2:3；无配对项保持不变）(#478)
[[nodiscard]] inline AspectRatioPreset swapAspectRatioPreset(AspectRatioPreset preset) noexcept {
    switch (preset) {
        case AspectRatioPreset::Ratio_16_9: return AspectRatioPreset::Ratio_9_16;
        case AspectRatioPreset::Ratio_9_16: return AspectRatioPreset::Ratio_16_9;
        case AspectRatioPreset::Ratio_4_3:  return AspectRatioPreset::Ratio_3_4;
        case AspectRatioPreset::Ratio_3_4:  return AspectRatioPreset::Ratio_4_3;
        case AspectRatioPreset::Ratio_3_2:  return AspectRatioPreset::Ratio_2_3;
        case AspectRatioPreset::Ratio_2_3:  return AspectRatioPreset::Ratio_3_2;
        default:                            return preset;
    }
}

/// 选中指定比例预设后按中心锚定重算选区，并严格钳制于画布 [0, maxW] x [0, maxH] 内同时严守比例不压扁 (#478)
[[nodiscard]] inline RECT computeSelectionRectForAspectRatio(
    const RECT& currentRect,
    AspectRatioPreset preset,
    float maxW,
    float maxH,
    float minSize = 8.0f) noexcept {
    float l = static_cast<float>((std::min)(currentRect.left, currentRect.right));
    float t = static_cast<float>((std::min)(currentRect.top, currentRect.bottom));
    float r = static_cast<float>((std::max)(currentRect.left, currentRect.right));
    float b = static_cast<float>((std::max)(currentRect.top, currentRect.bottom));
    const float w = r - l;
    const float h = b - t;
    const float targetRatio = resolveAspectRatioValue(preset);
    if (targetRatio <= 0.0f || w < 1.0f || h < 1.0f) {
        return RECT{
            static_cast<LONG>(std::lround(l)), static_cast<LONG>(std::lround(t)),
            static_cast<LONG>(std::lround(r)), static_cast<LONG>(std::lround(b))
        };
    }

    const float safeMin = (std::max)(1.0f, minSize);
    const float boundW = (maxW > 0.0f) ? maxW : 1.0e6f;
    const float boundH = (maxH > 0.0f) ? maxH : 1.0e6f;
    const float cx = (l + r) * 0.5f;
    const float cy = (t + b) * 0.5f;

    float newW = w;
    float newH = h;
    if (w / h > targetRatio) {
        newW = h * targetRatio;
    } else {
        newH = w / targetRatio;
    }

    const float minW = (std::max)(safeMin, safeMin * targetRatio);
    const float minH = (std::max)(safeMin, safeMin / targetRatio);
    if (newW < minW) {
        newW = minW;
        newH = newW / targetRatio;
    }
    if (newH < minH) {
        newH = minH;
        newW = newH * targetRatio;
    }

    if (newW > boundW) {
        newW = boundW;
        newH = newW / targetRatio;
    }
    if (newH > boundH) {
        newH = boundH;
        newW = newH * targetRatio;
    }

    l = cx - newW * 0.5f;
    r = cx + newW * 0.5f;
    if (l < 0.0f) { r -= l; l = 0.0f; }
    if (r > boundW) { l -= (r - boundW); r = boundW; if (l < 0.0f) l = 0.0f; }

    t = cy - newH * 0.5f;
    b = cy + newH * 0.5f;
    if (t < 0.0f) { b -= t; t = 0.0f; }
    if (b > boundH) { t -= (b - boundH); b = boundH; if (t < 0.0f) t = 0.0f; }

    return RECT{
        static_cast<LONG>(std::lround(l)),
        static_cast<LONG>(std::lround(t)),
        static_cast<LONG>(std::lround(r)),
        static_cast<LONG>(std::lround(b))
    };
}

/// 一键互换当前选区宽高方向（中心锚定 + 边界等比钳制）(#478)
[[nodiscard]] inline RECT computeSwappedOrientationSelectionRect(
    const RECT& currentRect,
    float maxW,
    float maxH,
    float minSize = 8.0f) noexcept {
    const float l0 = static_cast<float>((std::min)(currentRect.left, currentRect.right));
    const float t0 = static_cast<float>((std::min)(currentRect.top, currentRect.bottom));
    const float r0 = static_cast<float>((std::max)(currentRect.left, currentRect.right));
    const float b0 = static_cast<float>((std::max)(currentRect.top, currentRect.bottom));
    const float w0 = r0 - l0;
    const float h0 = b0 - t0;
    if (w0 < 1.0f || h0 < 1.0f) {
        return currentRect;
    }
    const float boundW = (maxW > 0.0f) ? maxW : 1.0e6f;
    const float boundH = (maxH > 0.0f) ? maxH : 1.0e6f;
    const float cx = (l0 + r0) * 0.5f;
    const float cy = (t0 + b0) * 0.5f;

    float newW = (std::max)(minSize, h0);
    float newH = (std::max)(minSize, w0);
    const float swappedRatio = newW / newH;
    if (newW > boundW) {
        newW = boundW;
        newH = newW / swappedRatio;
    }
    if (newH > boundH) {
        newH = boundH;
        newW = newH * swappedRatio;
    }

    float l = cx - newW * 0.5f;
    float r = cx + newW * 0.5f;
    if (l < 0.0f) { r -= l; l = 0.0f; }
    if (r > boundW) { l -= (r - boundW); r = boundW; if (l < 0.0f) l = 0.0f; }

    float t = cy - newH * 0.5f;
    float b = cy + newH * 0.5f;
    if (t < 0.0f) { b -= t; t = 0.0f; }
    if (b > boundH) { t -= (b - boundH); b = boundH; if (t < 0.0f) t = 0.0f; }

    return RECT{
        static_cast<LONG>(std::lround(l)),
        static_cast<LONG>(std::lround(t)),
        static_cast<LONG>(std::lround(r)),
        static_cast<LONG>(std::lround(b))
    };
}

/// 将坐标点夹取到合法画布范围内；当 maxW/maxH <= 0 时不做边界裁剪。
[[nodiscard]] inline POINT clampPointToCanvas(POINT pt, float maxW, float maxH) noexcept {
    if (maxW > 0.0f) {
        pt.x = static_cast<LONG>(std::clamp(static_cast<float>(pt.x), 0.0f, maxW));
    }
    if (maxH > 0.0f) {
        pt.y = static_cast<LONG>(std::clamp(static_cast<float>(pt.y), 0.0f, maxH));
    }
    return pt;
}

/// 拖拽拉框终点解算单一事实源（WM_MOUSEMOVE 与 WM_LBUTTONUP 必须 100% 共用）：
/// - 自由模式：返回画布夹取后的原始光标坐标；
/// - 固定比例模式：采用「光标内切包围」算法，确保选区严格落在起点与光标构成的矩形内，
///   绝不越过鼠标向外多吐出一截高亮，也不会突破画布边界，实现拖拽所见与松手所得像素级一致。
[[nodiscard]] inline POINT resolveConstrainedDragEnd(
    POINT dragStart,
    POINT rawCursor,
    AspectRatioPreset preset,
    float maxW,
    float maxH) noexcept {
    const POINT clampedStart = clampPointToCanvas(dragStart, maxW, maxH);
    const POINT clampedCursor = clampPointToCanvas(rawCursor, maxW, maxH);

    const float targetRatio = resolveAspectRatioValue(preset);
    if (targetRatio <= 0.0f) {
        return clampedCursor;
    }

    const float dx = static_cast<float>(clampedCursor.x - clampedStart.x);
    const float dy = static_cast<float>(clampedCursor.y - clampedStart.y);
    const float absW = std::abs(dx);
    const float absH = std::abs(dy);
    if (absW < 0.5f || absH < 0.5f) {
        return clampedStart;
    }

    const float signX = (dx >= 0.0f) ? 1.0f : -1.0f;
    const float signY = (dy >= 0.0f) ? 1.0f : -1.0f;

    float fitW = absW;
    float fitH = absH;
    if (absW / targetRatio <= absH) {
        // 宽度先触及光标包围盒边界 -> 以宽度为准向内收敛高度
        fitH = absW / targetRatio;
    } else {
        // 高度先触及光标包围盒边界 -> 以高度为准向内收敛宽度
        fitW = absH * targetRatio;
    }

    POINT out{
        static_cast<LONG>(std::lround(static_cast<float>(clampedStart.x) + signX * fitW)),
        static_cast<LONG>(std::lround(static_cast<float>(clampedStart.y) + signY * fitH))
    };
    return clampPointToCanvas(out, maxW, maxH);
}

/// 拖拽框选期间 Space 空格平移门禁单一事实源 (WM_MOUSEMOVE / WM_LBUTTONUP / 键盘微调 100% 共用，#580)：
/// - 仅当实时物理空格键处于按下态，且「已经进入平移态」或「当前选区跨度 > 3px」时才允许平移；
/// - 严禁在初始 0x0（或 <= 3px）空选区状态下切入 Space 平移，彻底杜绝陈旧/误触空格键态导致
///   拖拽全程同步平移 0x0 空选区、松手后 w=0/h=0 框选失败的问题。
[[nodiscard]] inline bool shouldPanSelectionDuringDrag(
    bool liveSpaceDown,
    POINT dragStart,
    POINT dragEnd,
    bool alreadyPanning) noexcept {
    if (!liveSpaceDown) {
        return false;
    }
    return alreadyPanning ||
           std::abs(dragEnd.x - dragStart.x) > 3 ||
           std::abs(dragEnd.y - dragStart.y) > 3;
}

/// 拖拽期间按住 Space 平移选区：整体移动并严格夹取到画布内，保持选区宽高 100% 不变。
inline void panSelectionEndpointsClamped(
    POINT& dragStart,
    POINT& dragEnd,
    int dx,
    int dy,
    float maxW,
    float maxH) noexcept {
    LONG minX = (std::min)(dragStart.x, dragEnd.x) + dx;
    LONG maxX = (std::max)(dragStart.x, dragEnd.x) + dx;
    LONG minY = (std::min)(dragStart.y, dragEnd.y) + dy;
    LONG maxY = (std::max)(dragStart.y, dragEnd.y) + dy;

    const LONG width = maxX - minX;
    const LONG height = maxY - minY;
    const LONG boundW = (maxW > 0.0f) ? static_cast<LONG>(std::lround(maxW)) : 0;
    const LONG boundH = (maxH > 0.0f) ? static_cast<LONG>(std::lround(maxH)) : 0;

    LONG shiftX = dx;
    LONG shiftY = dy;
    if (boundW > 0 && width <= boundW) {
        if (minX < 0) {
            shiftX -= minX;
        } else if (maxX > boundW) {
            shiftX -= (maxX - boundW);
        }
    }
    if (boundH > 0 && height <= boundH) {
        if (minY < 0) {
            shiftY -= minY;
        } else if (maxY > boundH) {
            shiftY -= (maxY - boundH);
        }
    }

    dragStart.x += shiftX;
    dragStart.y += shiftY;
    dragEnd.x += shiftX;
    dragEnd.y += shiftY;
}

/// 选区 8 方向把手调整 / 整体移动的几何解算（含等比缩放防碰壁压扁保护）。
[[nodiscard]] inline RECT resolveAdjustedSelectionRect(
    const RECT& startRect,
    HitArea handle,
    int totalDx,
    int totalDy,
    AspectRatioPreset preset,
    float maxW,
    float maxH,
    float minSize) noexcept {
    const float safeMin = (std::max)(1.0f, minSize);
    float l = static_cast<float>((std::min)(startRect.left, startRect.right));
    float t = static_cast<float>((std::min)(startRect.top, startRect.bottom));
    float r = static_cast<float>((std::max)(startRect.left, startRect.right));
    float b = static_cast<float>((std::max)(startRect.top, startRect.bottom));

    if (handle == HitArea::Body) {
        l += static_cast<float>(totalDx);
        r += static_cast<float>(totalDx);
        t += static_cast<float>(totalDy);
        b += static_cast<float>(totalDy);
        const float w = r - l;
        const float h = b - t;
        if (l < 0.0f) { l = 0.0f; r = w; }
        if (t < 0.0f) { t = 0.0f; b = h; }
        if (r > maxW) { r = maxW; l = maxW - w; }
        if (b > maxH) { b = maxH; t = maxH - h; }
        return RECT{
            static_cast<LONG>(std::lround(l)),
            static_cast<LONG>(std::lround(t)),
            static_cast<LONG>(std::lround(r)),
            static_cast<LONG>(std::lround(b))
        };
    }

    const float origL = l;
    const float origT = t;
    const float origR = r;
    const float origB = b;

    switch (handle) {
        case HitArea::LT: l += totalDx; t += totalDy; break;
        case HitArea::T:  t += totalDy; break;
        case HitArea::RT: r += totalDx; t += totalDy; break;
        case HitArea::R:  r += totalDx; break;
        case HitArea::RB: r += totalDx; b += totalDy; break;
        case HitArea::B:  b += totalDy; break;
        case HitArea::LB: l += totalDx; b += totalDy; break;
        case HitArea::L:  l += totalDx; break;
        default: break;
    }

    const float targetRatio = resolveAspectRatioValue(preset);
    if (targetRatio > 0.0f) {
        const bool widthDriven = (handle == HitArea::L || handle == HitArea::R);
        const bool heightDriven = (handle == HitArea::T || handle == HitArea::B);

        const float minW = (std::max)(safeMin, safeMin * targetRatio);
        const float minH = (std::max)(safeMin, safeMin / targetRatio);

        if (widthDriven) {
            // 左右边中点拖动：锚定对边 + 纵轴中心，并按上下边界计算最大允许宽高防止碰壁压扁
            const bool dragLeft = (handle == HitArea::L);
            const float anchorX = dragLeft ? origR : origL;
            const float centerY = (origT + origB) * 0.5f;
            const float maxAllowedWByX = dragLeft ? anchorX : (maxW - anchorX);
            const float maxAllowedHalfH = (std::min)(centerY, maxH - centerY);
            const float maxAllowedWByY = (std::max)(0.0f, maxAllowedHalfH * 2.0f * targetRatio);
            const float maxAllowedW = (std::min)(maxAllowedWByX, (std::min)(maxW, maxH * targetRatio));

            float rawW = dragLeft ? (anchorX - l) : (r - anchorX);
            float w = std::clamp(rawW, (std::min)(minW, maxAllowedW), maxAllowedW);
            float h = w / targetRatio;
            if (h > maxH) {
                h = maxH;
                w = h * targetRatio;
            }

            if (dragLeft) {
                r = anchorX;
                l = anchorX - w;
            } else {
                l = anchorX;
                r = anchorX + w;
            }
            // 若上下对称溢出单侧，整体在画布内平顺贴边而不压扁比例
            t = centerY - h * 0.5f;
            b = centerY + h * 0.5f;
            if (maxAllowedWByY < w) {
                if (t < 0.0f) { b -= t; t = 0.0f; }
                if (b > maxH) { t -= (b - maxH); b = maxH; }
            }
            t = std::clamp(t, 0.0f, maxH);
            b = std::clamp(b, 0.0f, maxH);
        } else if (heightDriven) {
            // 上下边中点拖动：锚定对边 + 横轴中心，碰壁时贴边保持比例
            const bool dragTop = (handle == HitArea::T);
            const float anchorY = dragTop ? origB : origT;
            const float centerX = (origL + origR) * 0.5f;
            const float maxAllowedHByY = dragTop ? anchorY : (maxH - anchorY);
            const float maxAllowedHalfW = (std::min)(centerX, maxW - centerX);
            const float maxAllowedHByX = (std::max)(0.0f, (maxAllowedHalfW * 2.0f) / targetRatio);
            const float maxAllowedH = (std::min)(maxAllowedHByY, (std::min)(maxH, maxW / targetRatio));

            float rawH = dragTop ? (anchorY - t) : (b - anchorY);
            float h = std::clamp(rawH, (std::min)(minH, maxAllowedH), maxAllowedH);
            float w = h * targetRatio;
            if (w > maxW) {
                w = maxW;
                h = w / targetRatio;
            }

            if (dragTop) {
                b = anchorY;
                t = anchorY - h;
            } else {
                t = anchorY;
                b = anchorY + h;
            }
            l = centerX - w * 0.5f;
            r = centerX + w * 0.5f;
            if (maxAllowedHByX < h) {
                if (l < 0.0f) { r -= l; l = 0.0f; }
                if (r > maxW) { l -= (r - maxW); r = maxW; }
            }
            l = std::clamp(l, 0.0f, maxW);
            r = std::clamp(r, 0.0f, maxW);
        } else {
            // 四角拖动：锚定对角点，使用「光标内切包围」并自动受画布可用象限边界约束
            const bool dragLeft = (handle == HitArea::LT || handle == HitArea::LB);
            const bool dragTop = (handle == HitArea::LT || handle == HitArea::RT);
            const float anchorX = dragLeft ? origR : origL;
            const float anchorY = dragTop ? origB : origT;
            const float clampedX = std::clamp(dragLeft ? l : r, 0.0f, maxW);
            const float clampedY = std::clamp(dragTop ? t : b, 0.0f, maxH);

            const float availW = dragLeft ? anchorX : (maxW - anchorX);
            const float availH = dragTop ? anchorY : (maxH - anchorY);
            const float maxAllowedW = (std::min)(availW, availH * targetRatio);

            const float rawW = dragLeft ? (anchorX - clampedX) : (clampedX - anchorX);
            const float rawH = dragTop ? (anchorY - clampedY) : (clampedY - anchorY);
            float fitW = (rawW / targetRatio <= rawH) ? rawW : (rawH * targetRatio);
            fitW = std::clamp(fitW, (std::min)(minW, maxAllowedW), maxAllowedW);
            const float fitH = fitW / targetRatio;

            if (dragLeft) { r = anchorX; l = anchorX - fitW; }
            else          { l = anchorX; r = anchorX + fitW; }
            if (dragTop)  { b = anchorY; t = anchorY - fitH; }
            else          { t = anchorY; b = anchorY + fitH; }
        }

        return RECT{
            static_cast<LONG>(std::lround(l)),
            static_cast<LONG>(std::lround(t)),
            static_cast<LONG>(std::lround(r)),
            static_cast<LONG>(std::lround(b))
        };
    }

    // 自由模式缩放：夹取边界并保证最小尺寸
    l = std::clamp(l, 0.0f, maxW);
    r = std::clamp(r, 0.0f, maxW);
    t = std::clamp(t, 0.0f, maxH);
    b = std::clamp(b, 0.0f, maxH);
    if (r - l < safeMin) {
        if (handle == HitArea::L || handle == HitArea::LT || handle == HitArea::LB) l = r - safeMin;
        else r = l + safeMin;
    }
    if (b - t < safeMin) {
        if (handle == HitArea::T || handle == HitArea::LT || handle == HitArea::RT) t = b - safeMin;
        else b = t + safeMin;
    }
    return RECT{
        static_cast<LONG>(std::lround(l)),
        static_cast<LONG>(std::lround(t)),
        static_cast<LONG>(std::lround(r)),
        static_cast<LONG>(std::lround(b))
    };
}

/// 截图选区精确尺寸校验与固定像素预设单一事实源 (纯头文件函数，可直接单测)
namespace CaptureSelectionGeometry {

struct SizePreset {
    int width = 0;
    int height = 0;
    const wchar_t* label = L"";
};

inline constexpr std::array<SizePreset, 5> kCommonSizePresets = {{
    {1920, 1080, L"1920\u00D71080"},
    {1280,  720, L"1280\u00D7720"},
    {1080, 1080, L"1080\u00D71080"},
    { 800,  600, L"800\u00D7600"},
    { 640,  480, L"640\u00D7480"},
}};

/// 以当前选区左上角（无效时以画布中心）为锚点精确调整选区像素尺寸，并自动夹紧在 canvasBounds 内。
/// 若目标尺寸超出画布可用范围则缩减至画布最大宽高；若从左上角溢出右/底边则自动回移保住精确宽高。
[[nodiscard]] inline RECT applyExactSelectionSize(
    RECT currentSel,
    int targetW,
    int targetH,
    RECT canvasBounds) noexcept {
    const LONG boundL = (std::min)(canvasBounds.left, canvasBounds.right);
    const LONG boundT = (std::min)(canvasBounds.top, canvasBounds.bottom);
    const LONG boundR = (std::max)(canvasBounds.left, canvasBounds.right);
    const LONG boundB = (std::max)(canvasBounds.top, canvasBounds.bottom);
    const LONG maxW = (std::max)(1L, boundR - boundL);
    const LONG maxH = (std::max)(1L, boundB - boundT);

    const LONG clampedW = std::clamp<LONG>(static_cast<LONG>(targetW), 1L, maxW);
    const LONG clampedH = std::clamp<LONG>(static_cast<LONG>(targetH), 1L, maxH);

    const LONG curL = (std::min)(currentSel.left, currentSel.right);
    const LONG curT = (std::min)(currentSel.top, currentSel.bottom);
    const LONG curR = (std::max)(currentSel.left, currentSel.right);
    const LONG curB = (std::max)(currentSel.top, currentSel.bottom);
    const bool hasValidCurrent = (curR > curL && curB > curT);

    LONG left = hasValidCurrent ? curL : (boundL + (maxW - clampedW) / 2);
    LONG top  = hasValidCurrent ? curT : (boundT + (maxH - clampedH) / 2);

    if (left + clampedW > boundR) {
        left = boundR - clampedW;
    }
    if (top + clampedH > boundB) {
        top = boundB - clampedH;
    }
    if (left < boundL) left = boundL;
    if (top < boundT)  top = boundT;

    return RECT{left, top, left + clampedW, top + clampedH};
}

/// 解析精确尺寸输入表达式（支持 "1200x800" / "1200X800" / "1200*800" / "1200×800" / "1200 800" / "1200,800"）
[[nodiscard]] inline bool parseExactSizeExpression(std::wstring_view raw, int& outW, int& outH) noexcept {
    auto isDigit = [](wchar_t ch) noexcept { return ch >= L'0' && ch <= L'9'; };
    auto isSep = [](wchar_t ch) noexcept {
        return ch == L'x' || ch == L'X' || ch == L'*' || ch == L'\u00D7' ||
               ch == L' ' || ch == L',' || ch == L'\t';
    };

    size_t i = 0;
    const size_t n = raw.size();
    while (i < n && (raw[i] == L' ' || raw[i] == L'\t')) ++i;
    if (i >= n || !isDigit(raw[i])) return false;

    int64_t wVal = 0;
    while (i < n && isDigit(raw[i])) {
        wVal = wVal * 10 + (raw[i] - L'0');
        if (wVal > 65536) wVal = 65536;
        ++i;
    }

    size_t sepCount = 0;
    while (i < n && isSep(raw[i])) {
        ++sepCount;
        ++i;
    }
    if (sepCount == 0 || i >= n || !isDigit(raw[i])) return false;

    int64_t hVal = 0;
    while (i < n && isDigit(raw[i])) {
        hVal = hVal * 10 + (raw[i] - L'0');
        if (hVal > 65536) hVal = 65536;
        ++i;
    }

    while (i < n && (raw[i] == L' ' || raw[i] == L'\t')) ++i;
    if (i != n || wVal <= 0 || hVal <= 0) return false;

    outW = static_cast<int>(wVal);
    outH = static_cast<int>(hVal);
    return true;
}

}  // namespace CaptureSelectionGeometry

} // namespace tools3000::capture

#endif // TOOLS3000_CAPTURE_CAPTURESELECTIONGEOMETRY_H

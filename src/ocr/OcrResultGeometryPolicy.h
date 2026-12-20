#pragma once
// ─────────────────────────────────────────────────────────────────────────────
// OcrResultGeometryPolicy.h — 翻译/OCR 结果窗口几何稳定与跨屏尺寸记忆策略 (SSOT)
//
// 世界级 4 支柱契约（彻底根治切 Tab 跳位、点文本飘右上角、每次打开回默认小窗）：
//   1. 切 Tab 原地锁定：窗内切换「原位 / 对照 / 文本」绝对不重算窗口坐标与缩小宽高；
//      仅在切入「对照」双栏且当前窗宽过窄 (< 680 DIP) 时就地温和微扩以防双栏挤压；
//   2. 跨屏 DIP 尺寸记忆：监听 WM_EXITSIZEMOVE，仅在用户真实调整宽高后按 DPI 归一化为
//      逻辑 DIP 持久化至 `/ocr/resultWindowWidthDip` & `/ocr/resultWindowHeightDip`，
//      受 `/ocr/rememberResultWindowSize`（默认 true）统一控制；
//   3. 统一就地展开：首次弹出不再按视图模式分叉把「文本」踹飞到屏幕右上角，统一以当前
//      选区中心就地展开并受工作区安全边界钳制；
//   4. 一键复位自适应：双击标题栏空白处清空已记忆尺寸，恢复按内容自适应尺寸。
//
// 版权声明: Copyright (c) 2026 Yy1 (yuan278501381). All rights reserved.
// ─────────────────────────────────────────────────────────────────────────────

#ifndef TOOLS3000_OCR_OCRRESULTGEOMETRYPOLICY_H
#define TOOLS3000_OCR_OCRRESULTGEOMETRYPOLICY_H

#include <windows.h>

#include <algorithm>
#include <cmath>
#include <cstdlib>

namespace tools3000::ocr {

struct OcrResultGeometryPolicy {
    static constexpr const char* kRememberSizeKey = "/ocr/rememberResultWindowSize";
    static constexpr const char* kSavedWidthDipKey = "/ocr/resultWindowWidthDip";
    static constexpr const char* kSavedHeightDipKey = "/ocr/resultWindowHeightDip";

    static constexpr int kMinSavedDipW = 420;
    static constexpr int kMinSavedDipH = 300;
    static constexpr int kMaxSavedDipW = 2800;
    static constexpr int kMaxSavedDipH = 2000;
    static constexpr int kSplitMinComfortableDipW = 680;
    static constexpr int kResizePersistDeltaPx = 4;

    static constexpr bool hasValidSavedDipSize(int widthDip, int heightDip) noexcept {
        return widthDip >= kMinSavedDipW && heightDip >= kMinSavedDipH &&
               widthDip <= kMaxSavedDipW && heightDip <= kMaxSavedDipH;
    }

    static constexpr SIZE clampSavedDipSize(int widthDip, int heightDip) noexcept {
        return SIZE{
            std::clamp(widthDip, kMinSavedDipW, kMaxSavedDipW),
            std::clamp(heightDip, kMinSavedDipH, kMaxSavedDipH),
        };
    }

    /// 首次弹出窗口矩形：记忆 DIP 尺寸优先（可关闭）；
    /// - 有图工作台 (dockBesideAnchor=false)：统一以选区中心就地展开并受工作区钳制；
    /// - 无图侧边对照面板 (dockBesideAnchor=true，如贴图右侧文本窗)：优先贴靠锚点右侧/左侧避让原图。
    static RECT resolveInitialWindowRect(
        const RECT& workArea,
        float scale,
        int marginPx,
        bool hasAnchorRect,
        const RECT& anchorRect,
        bool rememberSize,
        int savedWidthDip,
        int savedHeightDip,
        SIZE adaptiveSizePx,
        bool dockBesideAnchor = false) noexcept {
        const float safeScale = (scale > 0.25f) ? scale : 1.0f;
        const int safeMargin = (std::max)(0, marginPx);
        const int workW = (std::max)(1, static_cast<int>(workArea.right - workArea.left));
        const int workH = (std::max)(1, static_cast<int>(workArea.bottom - workArea.top));
        const int availW = (std::max)(1, workW - safeMargin * 2);
        const int availH = (std::max)(1, workH - safeMargin * 2);

        int w = static_cast<int>(adaptiveSizePx.cx);
        int h = static_cast<int>(adaptiveSizePx.cy);
        if (rememberSize && hasValidSavedDipSize(savedWidthDip, savedHeightDip)) {
            w = static_cast<int>(std::lround(static_cast<float>(savedWidthDip) * safeScale));
            h = static_cast<int>(std::lround(static_cast<float>(savedHeightDip) * safeScale));
        }

        const int minW = (std::min)(availW, static_cast<int>(std::lround(kMinSavedDipW * safeScale)));
        const int minH = (std::min)(availH, static_cast<int>(std::lround(kMinSavedDipH * safeScale)));
        w = std::clamp(w, (std::max)(1, minW), availW);
        h = std::clamp(h, (std::max)(1, minH), availH);

        int x = static_cast<int>(workArea.left) + (workW - w) / 2;
        int y = static_cast<int>(workArea.top) + (workH - h) / 2;

        if (hasAnchorRect && anchorRect.right > anchorRect.left && anchorRect.bottom > anchorRect.top) {
            const int minX = static_cast<int>(workArea.left) + safeMargin;
            const int maxX = (std::max)(minX, static_cast<int>(workArea.right) - safeMargin - w);
            const int minY = static_cast<int>(workArea.top) + safeMargin;
            const int maxY = (std::max)(minY, static_cast<int>(workArea.bottom) - safeMargin - h);
            if (dockBesideAnchor) {
                const int gap = (std::max)(1, static_cast<int>(std::lround(14.0f * safeScale)));
                const int rightSpace = static_cast<int>(workArea.right) - safeMargin - static_cast<int>(anchorRect.right);
                const int leftSpace = static_cast<int>(anchorRect.left) - minX;
                if (rightSpace >= w + gap) {
                    x = static_cast<int>(anchorRect.right) + gap;
                    y = std::clamp(static_cast<int>(anchorRect.top), minY, maxY);
                } else if (leftSpace >= w + gap) {
                    x = static_cast<int>(anchorRect.left) - gap - w;
                    y = std::clamp(static_cast<int>(anchorRect.top), minY, maxY);
                } else {
                    x = maxX;
                    y = std::clamp(static_cast<int>(anchorRect.top) + gap, minY, maxY);
                }
            } else {
                const int anchorCx = static_cast<int>((static_cast<int64_t>(anchorRect.left) + anchorRect.right) / 2);
                const int anchorCy = static_cast<int>((static_cast<int64_t>(anchorRect.top) + anchorRect.bottom) / 2);
                x = std::clamp(anchorCx - w / 2, minX, maxX);
                y = std::clamp(anchorCy - h / 2, minY, maxY);
            }
        }

        return RECT{x, y, x + w, y + h};
    }

    /// 窗内切换「原位 / 对照 / 文本」Tab：严格原地锁位，绝不跳动/缩窗/飘向右上角；
    /// 仅当切入「对照」双栏且当前窗宽窄于 680 DIP 时就地温和微扩防止左右栏挤压。
    static RECT resolveTabSwitchRect(
        const RECT& currentWindowRect,
        const RECT& workArea,
        float scale,
        int marginPx,
        bool isSplitTarget) noexcept {
        RECT out = currentWindowRect;
        const int curW = static_cast<int>(currentWindowRect.right - currentWindowRect.left);
        const int curH = static_cast<int>(currentWindowRect.bottom - currentWindowRect.top);
        if (curW <= 0 || curH <= 0) {
            return out;
        }
        if (!isSplitTarget) {
            return out;
        }

        const float safeScale = (scale > 0.25f) ? scale : 1.0f;
        const int safeMargin = (std::max)(0, marginPx);
        const int availW = (std::max)(
            1, static_cast<int>(workArea.right - workArea.left) - safeMargin * 2);
        const int minSplitW = (std::min)(
            availW, static_cast<int>(std::lround(kSplitMinComfortableDipW * safeScale)));
        if (curW >= minSplitW) {
            return out;
        }

        const int newW = minSplitW;
        int newX = static_cast<int>(currentWindowRect.left);
        const int minX = static_cast<int>(workArea.left) + safeMargin;
        const int maxX = (std::max)(minX, static_cast<int>(workArea.right) - safeMargin - newW);
        if (newX > maxX) {
            newX = maxX;
        } else if (newX < minX) {
            newX = minX;
        }
        out.left = newX;
        out.right = newX + newW;
        // top 与 height 100% 保持原地不变
        return out;
    }

    /// 仅当用户在 WM_EXITSIZEMOVE 中真实调整了尺寸（而非纯移动窗口位置）时返回归一化 DIP
    static bool computeUserResizedDipSize(
        int prevW,
        int prevH,
        int curW,
        int curH,
        float scale,
        int& outWidthDip,
        int& outHeightDip) noexcept {
        if (curW <= 0 || curH <= 0 || scale <= 0.25f) {
            return false;
        }
        if (std::abs(curW - prevW) < kResizePersistDeltaPx &&
            std::abs(curH - prevH) < kResizePersistDeltaPx) {
            return false;
        }
        const SIZE clamped = clampSavedDipSize(
            static_cast<int>(std::lround(static_cast<float>(curW) / scale)),
            static_cast<int>(std::lround(static_cast<float>(curH) / scale)));
        outWidthDip = static_cast<int>(clamped.cx);
        outHeightDip = static_cast<int>(clamped.cy);
        return true;
    }
};

}  // namespace tools3000::ocr

#endif  // TOOLS3000_OCR_OCRRESULTGEOMETRYPOLICY_H

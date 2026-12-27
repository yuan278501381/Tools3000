#pragma once
// ─────────────────────────────────────────────────────────────────────────────
// FrozenFrameEdgeSnap.h — 浏览器/Electron 冻屏视觉边缘精准吸附器 (SSOT)
//
// 职责 (零 Win32 UI 依赖，纯确定性算法，耗时 < 0.1ms，可直接离线单测):
//   在 F1 冻屏时刻 (T0) 与后台 UIA/MSAA 查询 Chromium AXTree 时刻 (T1) 之间，
//   网页悬浮动效、平滑滚动惯性或合成层变换常导致 UIA 上报的卡片矩形相对冻屏位图
//   产生 4~16px 偏移。本模块沿四条边各自中段 76%（避开圆角）检测跨边亮度阶跃：
//   - 若当前 UIA 边已位于真实视觉边缘上，绝不触碰；
//   - 仅当当前边视觉微弱时，在法向 [-16px, +16px] 内寻找最近的一致性高对比度真实边缘；
//   - 施加严格安全护栏（不越顶层窗边界、必含光标、宽高 >= 24px、单轴形变 <= 25%）。
// ─────────────────────────────────────────────────────────────────────────────

#ifndef TOOLS3000_CAPTURE_FROZENFRAMEEDGESNAP_H
#define TOOLS3000_CAPTURE_FROZENFRAMEEDGESNAP_H

#include <windows.h>
#include <opencv2/core.hpp>

#include <algorithm>
#include <cmath>
#include <cstdint>

namespace tools3000::capture {

inline constexpr int kEdgeSnapMinRectWidthPx = 48;
inline constexpr int kEdgeSnapMinRectHeightPx = 36;
inline constexpr int kEdgeSnapMaxTopAreaPercent = 70;
inline constexpr int kEdgeSnapMaxSearchRadiusPx = 16;
inline constexpr int kEdgeSnapSampleCount = 16;
inline constexpr double kEdgeSnapEdgeTrimRatio = 0.12; // 两端各避开 12% 圆角区，保留中段 76%
inline constexpr int kEdgeSnapCurrentWeakContrastThreshold = 16;
inline constexpr int kEdgeSnapCurrentWeakMaxHitPercent = 25;
inline constexpr int kEdgeSnapStrongEdgeContrastThreshold = 18;
inline constexpr int kEdgeSnapStrongEdgeMinHitPercent = 55;
inline constexpr int kEdgeSnapStrongEdgeMinConsistentPercent = 75;
inline constexpr int kEdgeSnapMinResultSidePx = 24;
inline constexpr int kEdgeSnapMaxAxisChangePercent = 25;

namespace edge_snap_detail {

[[nodiscard]] inline int sampleLuma8U(const cv::Mat& img, int x, int y) noexcept {
    x = std::clamp(x, 0, img.cols - 1);
    y = std::clamp(y, 0, img.rows - 1);
    const int ch = img.channels();
    const uint8_t* p = img.ptr<uint8_t>(y) + static_cast<std::ptrdiff_t>(x) * ch;
    if (ch >= 3) {
        // BT.601 整数亮度，兼顾高对比红/粉/蓝网页卡片边界且零浮点开销
        return (29 * static_cast<int>(p[0]) +
                150 * static_cast<int>(p[1]) +
                77 * static_cast<int>(p[2])) >> 8;
    }
    return static_cast<int>(p[0]);
}

struct EdgeContrastStats {
    int samples = 0;
    int weakOrStrongHits = 0;
    int posHits = 0;
    int negHits = 0;
    int totalAbsDiff = 0;

    [[nodiscard]] int strongHits() const noexcept { return posHits + negHits; }
    [[nodiscard]] int dominantHits() const noexcept { return (std::max)(posHits, negHits); }
    [[nodiscard]] bool isVisuallyWeak() const noexcept {
        return samples > 0 && (weakOrStrongHits * 100 < samples * kEdgeSnapCurrentWeakMaxHitPercent);
    }
    [[nodiscard]] bool isStrongConsistentEdge() const noexcept {
        if (samples <= 0) return false;
        const int totalStrong = strongHits();
        if (totalStrong * 100 < samples * kEdgeSnapStrongEdgeMinHitPercent) {
            return false;
        }
        return dominantHits() * 100 >= totalStrong * kEdgeSnapStrongEdgeMinConsistentPercent;
    }
};

/// 评估单条垂直边 x（outX = 外侧紧邻像素列, inX = 内侧紧邻像素列）沿 [spanStart, spanEnd) 中段 76% 的对比度
[[nodiscard]] inline EdgeContrastStats measureVerticalEdge(
    const cv::Mat& img,
    int outX,
    int inX,
    int spanStart,
    int spanEnd) noexcept {
    EdgeContrastStats st{};
    const int spanLen = spanEnd - spanStart;
    if (spanLen < 4 || outX < 0 || outX >= img.cols || inX < 0 || inX >= img.cols) {
        return st;
    }
    const int trim = (std::max)(1, static_cast<int>(std::lround(static_cast<double>(spanLen) * kEdgeSnapEdgeTrimRatio)));
    const int y0 = std::clamp(spanStart + trim, 0, img.rows - 1);
    const int y1 = std::clamp(spanEnd - 1 - trim, y0, img.rows - 1);
    const int effLen = y1 - y0;
    const int count = (std::min)(kEdgeSnapSampleCount, effLen + 1);
    if (count < 4) return st;

    for (int i = 0; i < count; ++i) {
        const int y = (count > 1) ? (y0 + (i * effLen) / (count - 1)) : y0;
        const int diff = sampleLuma8U(img, outX, y) - sampleLuma8U(img, inX, y);
        const int ad = std::abs(diff);
        ++st.samples;
        st.totalAbsDiff += ad;
        if (ad >= kEdgeSnapCurrentWeakContrastThreshold) {
            ++st.weakOrStrongHits;
        }
        if (diff >= kEdgeSnapStrongEdgeContrastThreshold) {
            ++st.posHits;
        } else if (-diff >= kEdgeSnapStrongEdgeContrastThreshold) {
            ++st.negHits;
        }
    }
    return st;
}

/// 评估单条水平边 y（outY = 外侧紧邻像素行, inY = 内侧紧邻像素行）沿 [spanStart, spanEnd) 中段 76% 的对比度
[[nodiscard]] inline EdgeContrastStats measureHorizontalEdge(
    const cv::Mat& img,
    int outY,
    int inY,
    int spanStart,
    int spanEnd) noexcept {
    EdgeContrastStats st{};
    const int spanLen = spanEnd - spanStart;
    if (spanLen < 4 || outY < 0 || outY >= img.rows || inY < 0 || inY >= img.rows) {
        return st;
    }
    const int trim = (std::max)(1, static_cast<int>(std::lround(static_cast<double>(spanLen) * kEdgeSnapEdgeTrimRatio)));
    const int x0 = std::clamp(spanStart + trim, 0, img.cols - 1);
    const int x1 = std::clamp(spanEnd - 1 - trim, x0, img.cols - 1);
    const int effLen = x1 - x0;
    const int count = (std::min)(kEdgeSnapSampleCount, effLen + 1);
    if (count < 4) return st;

    for (int i = 0; i < count; ++i) {
        const int x = (count > 1) ? (x0 + (i * effLen) / (count - 1)) : x0;
        const int diff = sampleLuma8U(img, x, outY) - sampleLuma8U(img, x, inY);
        const int ad = std::abs(diff);
        ++st.samples;
        st.totalAbsDiff += ad;
        if (ad >= kEdgeSnapCurrentWeakContrastThreshold) {
            ++st.weakOrStrongHits;
        }
        if (diff >= kEdgeSnapStrongEdgeContrastThreshold) {
            ++st.posHits;
        } else if (-diff >= kEdgeSnapStrongEdgeContrastThreshold) {
            ++st.negHits;
        }
    }
    return st;
}

/// 在法向 [-radius, +radius] 内搜索距离最近的高对比度一致边缘；若当前边已对齐则保持原坐标
template <typename MeasureFn>
[[nodiscard]] inline int searchNearestStrongEdge(
    int origCoord,
    int minCoord,
    int maxCoord,
    MeasureFn&& measureAt) noexcept {
    if (origCoord < minCoord || origCoord > maxCoord) {
        return origCoord;
    }
    const EdgeContrastStats curStats = measureAt(origCoord);
    if (!curStats.isVisuallyWeak()) {
        return origCoord;
    }

    for (int d = 1; d <= kEdgeSnapMaxSearchRadiusPx; ++d) {
        bool hitNeg = false;
        bool hitPos = false;
        EdgeContrastStats negSt{};
        EdgeContrastStats posSt{};

        const int negCoord = origCoord - d;
        if (negCoord >= minCoord && negCoord <= maxCoord) {
            negSt = measureAt(negCoord);
            hitNeg = negSt.isStrongConsistentEdge();
        }
        const int posCoord = origCoord + d;
        if (posCoord >= minCoord && posCoord <= maxCoord) {
            posSt = measureAt(posCoord);
            hitPos = posSt.isStrongConsistentEdge();
        }

        if (hitNeg && hitPos) {
            if (negSt.dominantHits() != posSt.dominantHits()) {
                return (negSt.dominantHits() > posSt.dominantHits()) ? negCoord : posCoord;
            }
            return (negSt.totalAbsDiff >= posSt.totalAbsDiff) ? negCoord : posCoord;
        }
        if (hitNeg) {
            return negCoord;
        }
        if (hitPos) {
            return posCoord;
        }
    }
    return origCoord;
}

[[nodiscard]] inline bool isAxisChangeWithinGuard(int origLen, int nextLen) noexcept {
    if (origLen <= 0 || nextLen < kEdgeSnapMinResultSidePx) {
        return false;
    }
    return std::abs(nextLen - origLen) * 100 <= origLen * kEdgeSnapMaxAxisChangePercent;
}

} // namespace edge_snap_detail

/// 纯函数：将浏览器/Electron 上报的局部 UIA 候选矩形吸附至冻屏位图的真实视觉边缘。
/// 返回 true 表示至少有一条边成功吸附且全部安全护栏通过，outSnappedRect 为新矩形；
/// 返回 false 表示未触发/已对齐/无可靠视觉边/触发护栏回退，outSnappedRect 保持 uiaLocalRect。
[[nodiscard]] inline bool snapBrowserUiaRectToFrozenEdges(
    const cv::Mat& frozenScreen,
    const RECT& uiaLocalRect,
    const RECT& topLocalBounds,
    POINT localCursorPt,
    RECT& outSnappedRect) noexcept {
    outSnappedRect = uiaLocalRect;
    if (frozenScreen.empty() || frozenScreen.depth() != CV_8U || frozenScreen.channels() < 1) {
        return false;
    }
    if (frozenScreen.cols < kEdgeSnapMinRectWidthPx || frozenScreen.rows < kEdgeSnapMinRectHeightPx) {
        return false;
    }

    const int origW = static_cast<int>(uiaLocalRect.right - uiaLocalRect.left);
    const int origH = static_cast<int>(uiaLocalRect.bottom - uiaLocalRect.top);
    if (origW < kEdgeSnapMinRectWidthPx || origH < kEdgeSnapMinRectHeightPx) {
        return false;
    }

    const RECT clampedTop{
        std::clamp<LONG>(topLocalBounds.left, 0, frozenScreen.cols),
        std::clamp<LONG>(topLocalBounds.top, 0, frozenScreen.rows),
        std::clamp<LONG>(topLocalBounds.right, 0, frozenScreen.cols),
        std::clamp<LONG>(topLocalBounds.bottom, 0, frozenScreen.rows)
    };
    const int topW = static_cast<int>(clampedTop.right - clampedTop.left);
    const int topH = static_cast<int>(clampedTop.bottom - clampedTop.top);
    if (topW <= 0 || topH <= 0) {
        return false;
    }

    const int64_t origArea = static_cast<int64_t>(origW) * static_cast<int64_t>(origH);
    const int64_t topArea = static_cast<int64_t>(topW) * static_cast<int64_t>(topH);
    if (origArea * 100 >= topArea * kEdgeSnapMaxTopAreaPercent) {
        return false;
    }

    // 1. 水平方向 (Left / Right) 独立吸附：Left 跨边为 (x-1, x)，Right 跨边为 (x, x-1)
    const int minLeft = (std::max)(1, static_cast<int>(clampedTop.left));
    const int maxLeft = (std::min)(frozenScreen.cols - 1, static_cast<int>(clampedTop.right) - 1);
    const int candLeft = edge_snap_detail::searchNearestStrongEdge(
        static_cast<int>(uiaLocalRect.left),
        minLeft,
        maxLeft,
        [&](int x) noexcept {
            return edge_snap_detail::measureVerticalEdge(
                frozenScreen, x - 1, x,
                static_cast<int>(uiaLocalRect.top), static_cast<int>(uiaLocalRect.bottom));
        });

    const int minRight = (std::max)(1, static_cast<int>(clampedTop.left) + 1);
    const int maxRight = (std::min)(frozenScreen.cols - 1, static_cast<int>(clampedTop.right));
    const int candRight = edge_snap_detail::searchNearestStrongEdge(
        static_cast<int>(uiaLocalRect.right),
        minRight,
        maxRight,
        [&](int x) noexcept {
            return edge_snap_detail::measureVerticalEdge(
                frozenScreen, x, x - 1,
                static_cast<int>(uiaLocalRect.top), static_cast<int>(uiaLocalRect.bottom));
        });

    int finalLeft = static_cast<int>(uiaLocalRect.left);
    int finalRight = static_cast<int>(uiaLocalRect.right);
    if (candLeft < candRight &&
        edge_snap_detail::isAxisChangeWithinGuard(origW, candRight - candLeft) &&
        localCursorPt.x >= candLeft && localCursorPt.x < candRight) {
        finalLeft = candLeft;
        finalRight = candRight;
    } else {
        // 若双边同时变化导致轴向超限，单独评估各边以保住单边可靠吸附
        if (candLeft != finalLeft && candLeft < finalRight &&
            edge_snap_detail::isAxisChangeWithinGuard(origW, finalRight - candLeft) &&
            localCursorPt.x >= candLeft && localCursorPt.x < finalRight) {
            finalLeft = candLeft;
        }
        if (candRight != finalRight && finalLeft < candRight &&
            edge_snap_detail::isAxisChangeWithinGuard(origW, candRight - finalLeft) &&
            localCursorPt.x >= finalLeft && localCursorPt.x < candRight) {
            finalRight = candRight;
        }
    }

    // 2. 垂直方向 (Top / Bottom) 独立吸附：沿已对齐的 [finalLeft, finalRight) 中段 76% 采样
    const int minTop = (std::max)(1, static_cast<int>(clampedTop.top));
    const int maxTop = (std::min)(frozenScreen.rows - 1, static_cast<int>(clampedTop.bottom) - 1);
    const int candTop = edge_snap_detail::searchNearestStrongEdge(
        static_cast<int>(uiaLocalRect.top),
        minTop,
        maxTop,
        [&](int y) noexcept {
            return edge_snap_detail::measureHorizontalEdge(
                frozenScreen, y - 1, y, finalLeft, finalRight);
        });

    const int minBottom = (std::max)(1, static_cast<int>(clampedTop.top) + 1);
    const int maxBottom = (std::min)(frozenScreen.rows - 1, static_cast<int>(clampedTop.bottom));
    const int candBottom = edge_snap_detail::searchNearestStrongEdge(
        static_cast<int>(uiaLocalRect.bottom),
        minBottom,
        maxBottom,
        [&](int y) noexcept {
            return edge_snap_detail::measureHorizontalEdge(
                frozenScreen, y, y - 1, finalLeft, finalRight);
        });

    int finalTop = static_cast<int>(uiaLocalRect.top);
    int finalBottom = static_cast<int>(uiaLocalRect.bottom);
    if (candTop < candBottom &&
        edge_snap_detail::isAxisChangeWithinGuard(origH, candBottom - candTop) &&
        localCursorPt.y >= candTop && localCursorPt.y < candBottom) {
        finalTop = candTop;
        finalBottom = candBottom;
    } else {
        if (candTop != finalTop && candTop < finalBottom &&
            edge_snap_detail::isAxisChangeWithinGuard(origH, finalBottom - candTop) &&
            localCursorPt.y >= candTop && localCursorPt.y < finalBottom) {
            finalTop = candTop;
        }
        if (candBottom != finalBottom && finalTop < candBottom &&
            edge_snap_detail::isAxisChangeWithinGuard(origH, candBottom - finalTop) &&
            localCursorPt.y >= finalTop && localCursorPt.y < candBottom) {
            finalBottom = candBottom;
        }
    }

    const RECT snapped{finalLeft, finalTop, finalRight, finalBottom};
    const bool changed =
        snapped.left != uiaLocalRect.left ||
        snapped.top != uiaLocalRect.top ||
        snapped.right != uiaLocalRect.right ||
        snapped.bottom != uiaLocalRect.bottom;
    if (!changed) {
        return false;
    }

    // 终极安全护栏复核：严格不越界、必含光标、宽高 >= 24px、双轴变化 <= 25%
    if (snapped.left < clampedTop.left || snapped.top < clampedTop.top ||
        snapped.right > clampedTop.right || snapped.bottom > clampedTop.bottom) {
        return false;
    }
    if (localCursorPt.x < snapped.left || localCursorPt.x >= snapped.right ||
        localCursorPt.y < snapped.top || localCursorPt.y >= snapped.bottom) {
        return false;
    }
    if (!edge_snap_detail::isAxisChangeWithinGuard(origW, finalRight - finalLeft) ||
        !edge_snap_detail::isAxisChangeWithinGuard(origH, finalBottom - finalTop)) {
        return false;
    }

    outSnappedRect = snapped;
    return true;
}

} // namespace tools3000::capture

#endif // TOOLS3000_CAPTURE_FROZENFRAMEEDGESNAP_H

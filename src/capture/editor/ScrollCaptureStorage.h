#pragma once

// Exact, checked raw-pixel I/O used by scroll-capture disk staging. Stream
// operators may accept fewer bytes than requested on an I/O failure; callers
// must never publish a segment record unless the complete payload was written.

#include <opencv2/core.hpp>

#include <algorithm>
#include <cmath>
#include <cstdint>
#include <istream>
#include <limits>
#include <ostream>
#include <vector>

namespace tools3000::capture::scroll_storage {

inline bool writeMat(std::ostream& output, const cv::Mat& segment) {
    if (!output || segment.empty() || !segment.isContinuous()) return false;
    const std::size_t bytes = segment.total() * segment.elemSize();
    if (bytes == 0 || bytes > static_cast<std::size_t>((std::numeric_limits<std::streamsize>::max)())) {
        return false;
    }
    output.write(reinterpret_cast<const char*>(segment.data), static_cast<std::streamsize>(bytes));
    return static_cast<bool>(output);
}

inline bool readExact(std::istream& input, void* destination, std::size_t bytes) {
    if (!input || !destination || bytes == 0 ||
        bytes > static_cast<std::size_t>((std::numeric_limits<std::streamsize>::max)())) {
        return false;
    }
    input.read(static_cast<char*>(destination), static_cast<std::streamsize>(bytes));
    return input.good() && input.gcount() == static_cast<std::streamsize>(bytes);
}

// 纵向静态左右侧栏检测、无痕抑制与接缝微羽化共享常量与纯函数（SSOT）
inline constexpr int kStaticSidebarMinRows = 28;
inline constexpr int kStaticSidebarMinFrameWidth = 160;
inline constexpr int kStaticLeftMinCols = 6;
inline constexpr int kStaticLeftMaxPct = 32;          // 覆盖 30% 左侧会话/导航栏并留 1-2px 边沿余量
inline constexpr int kStaticRightMinCols = 4;
inline constexpr int kStaticRightMaxPct = 25;
inline constexpr double kStaticColMinMotionMad = 2.2; // 主内容区最低滚动变化均值
inline constexpr double kStaticColMaxMad = 1.8;       // 静态列最大帧间平滑 MAD
inline constexpr double kStaticColMinStaticFrac = 0.90;
inline constexpr int kStaticColPixelMaxL1 = 9;        // 单像素静止 L1 上限（平均每通道 <= 3）
inline constexpr int kStaticSidebarBgDiffL1 = 18;     // 独立侧栏背景色相对正文背景色的显著色差门槛
inline constexpr int kStaticDividerEdgeL1 = 12;       // 垂直分隔线相对侧栏底色的边界突跳门槛
inline constexpr int kSidebarBlendRows = 10;          // 首帧与续接静态栏交界处柔顺渐变行数 (8~12px)

inline int vec3L1(const cv::Vec3b& a, const cv::Vec3b& b) noexcept {
    return std::abs(static_cast<int>(a[0]) - static_cast<int>(b[0])) +
           std::abs(static_cast<int>(a[1]) - static_cast<int>(b[1])) +
           std::abs(static_cast<int>(a[2]) - static_cast<int>(b[2]));
}

inline void featherSegmentBoundary(cv::Mat& prevSegment, const cv::Mat& fullCurrFrame, int currOffset) {
    constexpr int kFeatherRows = 3;
    if (prevSegment.empty() || fullCurrFrame.empty() ||
        prevSegment.type() != CV_8UC3 || fullCurrFrame.type() != CV_8UC3 ||
        prevSegment.cols != fullCurrFrame.cols ||
        prevSegment.rows < kFeatherRows || currOffset < kFeatherRows ||
        currOffset > fullCurrFrame.rows) {
        return;
    }

    for (int i = 0; i < kFeatherRows; ++i) {
        const int prevY = prevSegment.rows - kFeatherRows + i;
        const int currY = currOffset - kFeatherRows + i;
        auto* pRow = prevSegment.ptr<cv::Vec3b>(prevY);
        const auto* cRow = fullCurrFrame.ptr<cv::Vec3b>(currY);
        const float wCurr = static_cast<float>(i + 1) / static_cast<float>(kFeatherRows + 1);
        const float wPrev = 1.0f - wCurr;

        for (int x = 0; x < prevSegment.cols; ++x) {
            if (vec3L1(pRow[x], cRow[x]) <= 36) {
                pRow[x][0] = static_cast<uint8_t>(std::lround(pRow[x][0] * wPrev + cRow[x][0] * wCurr));
                pRow[x][1] = static_cast<uint8_t>(std::lround(pRow[x][1] * wPrev + cRow[x][1] * wCurr));
                pRow[x][2] = static_cast<uint8_t>(std::lround(pRow[x][2] * wPrev + cRow[x][2] * wCurr));
            }
        }
    }
}

// 稳健采样指定区域主背景色（16x16x16 色彩直方图众数桶均值，免疫文字/图标/头像污染）
inline bool sampleDominantRegionColor(const cv::Mat& img, const cv::Rect& roi, cv::Vec3b& outColor) {
    if (img.empty() || img.type() != CV_8UC3) return false;
    const cv::Rect clipped = roi & cv::Rect(0, 0, img.cols, img.rows);
    if (clipped.width <= 0 || clipped.height <= 0) return false;

    constexpr int kBins = 16 * 16 * 16;
    std::vector<std::uint32_t> counts(kBins, 0u);
    std::vector<std::uint64_t> sumB(kBins, 0u), sumG(kBins, 0u), sumR(kBins, 0u);

    const int stepY = (std::max)(1, clipped.height / 180);
    const int stepX = (std::max)(1, clipped.width / 80);
    std::uint32_t bestCount = 0;
    int bestBin = 0;

    for (int y = clipped.y; y < clipped.y + clipped.height; y += stepY) {
        const auto* rowPtr = img.ptr<cv::Vec3b>(y);
        for (int x = clipped.x; x < clipped.x + clipped.width; x += stepX) {
            const cv::Vec3b& p = rowPtr[x];
            const int bin = ((static_cast<int>(p[0]) >> 4) << 8) |
                            ((static_cast<int>(p[1]) >> 4) << 4) |
                            (static_cast<int>(p[2]) >> 4);
            const std::size_t idx = static_cast<std::size_t>(bin);
            const std::uint32_t c = ++counts[idx];
            sumB[idx] += p[0];
            sumG[idx] += p[1];
            sumR[idx] += p[2];
            if (c > bestCount) {
                bestCount = c;
                bestBin = bin;
            }
        }
    }
    if (bestCount == 0) return false;
    const std::size_t idx = static_cast<std::size_t>(bestBin);
    outColor = cv::Vec3b(
        static_cast<uint8_t>(sumB[idx] / bestCount),
        static_cast<uint8_t>(sumG[idx] / bestCount),
        static_cast<uint8_t>(sumR[idx] / bestCount));
    return true;
}

// 识别紧贴正文边界的 1~2px 竖直分隔线（连续纵向颜色极均一且颜色异于侧栏主底色）
inline int detectVerticalDividerCols(const cv::Mat& img, int dynTop, int dynBottom,
                                     int edgeCols, bool isLeft, const cv::Vec3b& sidebarBg) {
    if (img.empty() || img.type() != CV_8UC3 || edgeCols < 4 || dynBottom - dynTop < 16) {
        return 0;
    }
    const int stepY = (std::max)(1, (dynBottom - dynTop) / 120);
    int divCols = 0;
    for (int k = 0; k < (std::min)(2, edgeCols - 2); ++k) {
        const int x = isLeft ? (edgeCols - 1 - k) : (img.cols - edgeCols + k);
        if (x < 0 || x >= img.cols) break;
        double sumB = 0.0, sumG = 0.0, sumR = 0.0;
        int cnt = 0;
        for (int y = dynTop; y < dynBottom; y += stepY) {
            const cv::Vec3b& p = img.at<cv::Vec3b>(y, x);
            sumB += p[0];
            sumG += p[1];
            sumR += p[2];
            ++cnt;
        }
        if (cnt <= 0) break;
        const cv::Vec3b meanCol(
            static_cast<uint8_t>(std::lround(sumB / cnt)),
            static_cast<uint8_t>(std::lround(sumG / cnt)),
            static_cast<uint8_t>(std::lround(sumR / cnt)));
        double devSum = 0.0;
        for (int y = dynTop; y < dynBottom; y += stepY) {
            devSum += static_cast<double>(vec3L1(img.at<cv::Vec3b>(y, x), meanCol)) / 3.0;
        }
        const double colUniformMad = devSum / cnt;
        const int diffFromSidebar = vec3L1(meanCol, sidebarBg);
        if (colUniformMad <= 4.5 && diffFromSidebar >= kStaticDividerEdgeL1) {
            ++divCols;
        } else {
            break;
        }
    }
    return divCols;
}

// 无痕侧栏抑制：保留紧贴正文边界的 1~2px 竖分隔线，将静栏内部以稳健主背景色无缝延续，
// 并在首帧交界处执行 kSidebarBlendRows (10px) 柔顺垂直过渡，消灭重复平铺的脏侧栏文字。
inline void suppressSidebarsInPatch(cv::Mat& segment,
                                    int leftCols, int leftDivider, const cv::Vec3b& leftBg, bool hasLeftBg,
                                    int rightCols, int rightDivider, const cv::Vec3b& rightBg, bool hasRightBg,
                                    const cv::Mat* topBoundaryRow, const cv::Mat* bottomBoundaryRow) {
    if (segment.empty() || segment.type() != CV_8UC3) return;
    const int cols = segment.cols;
    const int rows = segment.rows;
    const int blendRows = (std::min)(kSidebarBlendRows, rows);

    auto suppressRange = [&](int x0, int x1, const cv::Vec3b& bgCol) {
        x0 = std::clamp(x0, 0, cols);
        x1 = std::clamp(x1, x0, cols);
        if (x1 <= x0) return;

        for (int y = 0; y < rows; ++y) {
            auto* dstRow = segment.ptr<cv::Vec3b>(y);
            for (int x = x0; x < x1; ++x) {
                dstRow[x] = bgCol;
            }
        }

        if (topBoundaryRow && !topBoundaryRow->empty() &&
            topBoundaryRow->type() == CV_8UC3 && topBoundaryRow->cols == cols) {
            const auto* seedRow = topBoundaryRow->ptr<cv::Vec3b>(0);
            for (int y = 0; y < blendRows; ++y) {
                const float t = static_cast<float>(y + 1) / static_cast<float>(blendRows + 1);
                const float invT = 1.0f - t;
                auto* dstRow = segment.ptr<cv::Vec3b>(y);
                for (int x = x0; x < x1; ++x) {
                    dstRow[x][0] = static_cast<uint8_t>(std::lround(seedRow[x][0] * invT + bgCol[0] * t));
                    dstRow[x][1] = static_cast<uint8_t>(std::lround(seedRow[x][1] * invT + bgCol[1] * t));
                    dstRow[x][2] = static_cast<uint8_t>(std::lround(seedRow[x][2] * invT + bgCol[2] * t));
                }
            }
        }
        if (bottomBoundaryRow && !bottomBoundaryRow->empty() &&
            bottomBoundaryRow->type() == CV_8UC3 && bottomBoundaryRow->cols == cols) {
            const auto* seedRow = bottomBoundaryRow->ptr<cv::Vec3b>(0);
            for (int i = 0; i < blendRows; ++i) {
                const int y = rows - blendRows + i;
                const float t = static_cast<float>(i + 1) / static_cast<float>(blendRows + 1);
                const float invT = 1.0f - t;
                auto* dstRow = segment.ptr<cv::Vec3b>(y);
                for (int x = x0; x < x1; ++x) {
                    dstRow[x][0] = static_cast<uint8_t>(std::lround(bgCol[0] * invT + seedRow[x][0] * t));
                    dstRow[x][1] = static_cast<uint8_t>(std::lround(bgCol[1] * invT + seedRow[x][1] * t));
                    dstRow[x][2] = static_cast<uint8_t>(std::lround(bgCol[2] * invT + seedRow[x][2] * t));
                }
            }
        }
    };

    if (leftCols >= kStaticLeftMinCols && hasLeftBg) {
        const int keepDiv = std::clamp(leftDivider, 0, (std::min)(2, leftCols - 1));
        suppressRange(0, leftCols - keepDiv, leftBg);
    }
    if (rightCols >= kStaticRightMinCols && hasRightBg) {
        const int keepDiv = std::clamp(rightDivider, 0, (std::min)(2, rightCols - 1));
        suppressRange(cols - rightCols + keepDiv, cols, rightBg);
    }
}

}  // namespace tools3000::capture::scroll_storage

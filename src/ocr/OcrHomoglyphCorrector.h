#pragma once
// ─────────────────────────────────────────────────────────────────────────────
// OcrHomoglyphCorrector — 原图墨迹基线物理实证 + ASCII 编码串同形符号纠偏器
//
// 职责:
//   1. 为 Windows.Media.Ocr 提供自适应内部底色静默留白 (padImageForWindowsOcr)，
//      防止 BORDER_REPLICATE 将 Excel 单元格 1px 顶/底边框线拉伸为 12px 粗黑杠
//   2. 在严格 [A-Za-z0-9] 紧邻夹击锚点下，将系统 OCR 误识的水平横线同形字
//      （一 / — / ― / – / － / ー）基于原图像素墨迹垂直质心物理实证精准还原为 '-' 或 '_'
//   3. 自动适配白底深字与黑底浅字，并自动剔除贯穿单元格的顶/底表格网格边框线
//   4. 在纯 ASCII 数字 [0-9] 夹击下将全角标点（。/ ：/ ，）纠偏为半角（. / : / ,），
//      同时保证中文语境 0 误杀与 line.charBoxes 1:1 码点坐标严格对齐
//
// 版权声明: Copyright (c) 2026 Yy1 (yuan278501381). All rights reserved.
// ─────────────────────────────────────────────────────────────────────────────

#ifndef TOOLS3000_OCR_OCRHOMOGLYPHCORRECTOR_H
#define TOOLS3000_OCR_OCRHOMOGLYPHCORRECTOR_H

#include "ocr/OcrEngine.h"

#include <opencv2/core.hpp>

#include <algorithm>
#include <array>
#include <cmath>
#include <cstddef>
#include <cstdint>
#include <string>
#include <string_view>
#include <utility>
#include <vector>

namespace tools3000::ocr {

struct HomoglyphCorrectionStats {
    size_t dashToHyphenCount = 0;
    size_t dashToUnderscoreCount = 0;
    size_t punctNormalizedCount = 0;

    size_t totalCorrected() const noexcept {
        return dashToHyphenCount + dashToUnderscoreCount + punctNormalizedCount;
    }

    void accumulate(const HomoglyphCorrectionStats& other) noexcept {
        dashToHyphenCount += other.dashToHyphenCount;
        dashToUnderscoreCount += other.dashToUnderscoreCount;
        punctNormalizedCount += other.punctNormalizedCount;
    }
};

namespace detail {

constexpr float kUnderscoreCentroidThreshold = 0.72f;
constexpr int kMinInkContrastDelta = 18;
constexpr int kEdgeBorderDiffThreshold = 12;

inline bool isAsciiDigitCp(uint32_t cp) noexcept {
    return cp >= '0' && cp <= '9';
}

inline bool isAsciiAlphaCp(uint32_t cp) noexcept {
    return (cp >= 'A' && cp <= 'Z') || (cp >= 'a' && cp <= 'z');
}

inline bool isAsciiUpperOrDigitCp(uint32_t cp) noexcept {
    return (cp >= '0' && cp <= '9') || (cp >= 'A' && cp <= 'Z');
}

inline bool isAsciiAlphaNumCp(uint32_t cp) noexcept {
    return isAsciiDigitCp(cp) || isAsciiAlphaCp(cp);
}

inline bool isHorizontalDashHomoglyphCp(uint32_t cp) noexcept {
    switch (cp) {
        case 0x4E00u: // 一 (CJK Ideograph)
        case 0x2014u: // — (Em Dash)
        case 0x2015u: // ― (Horizontal Bar)
        case 0x2013u: // – (En Dash)
        case 0xFF0Du: // － (Fullwidth Hyphen-Minus)
        case 0x30FCu: // ー (Katakana-Hiragana Prolonged Sound Mark)
            return true;
        default:
            return false;
    }
}

inline bool isCodeSegmentMemberCp(uint32_t cp) noexcept {
    return isAsciiAlphaNumCp(cp) ||
           isHorizontalDashHomoglyphCp(cp) ||
           cp == '-' || cp == '_' || cp == '.' || cp == '/' || cp == ':';
}

inline char normalizeDigitFlankedPunctCp(uint32_t cp) noexcept {
    switch (cp) {
        case 0x3002u: return '.'; // 。 -> .
        case 0xFF1Au: return ':'; // ： -> :
        case 0xFF0Cu: return ','; // ， -> ,
        default: return '\0';
    }
}

struct Utf8CodepointSpan {
    uint32_t cp = 0;
    size_t byteOffset = 0;
    size_t byteLength = 0;
};

inline std::vector<Utf8CodepointSpan> decodeUtf8Spans(std::string_view sv) {
    std::vector<Utf8CodepointSpan> out;
    out.reserve(sv.size());
    size_t cursor = 0;
    while (cursor < sv.size()) {
        const size_t start = cursor;
        const uint8_t b0 = static_cast<uint8_t>(sv[cursor]);
        uint32_t cp = b0;
        if (b0 < 0x80u) {
            ++cursor;
        } else if ((b0 & 0xE0u) == 0xC0u && cursor + 1 < sv.size() &&
                   (static_cast<uint8_t>(sv[cursor + 1]) & 0xC0u) == 0x80u) {
            const uint8_t b1 = static_cast<uint8_t>(sv[cursor + 1]);
            cp = ((static_cast<uint32_t>(b0 & 0x1Fu) << 6) | static_cast<uint32_t>(b1 & 0x3Fu));
            cursor += 2;
        } else if ((b0 & 0xF0u) == 0xE0u && cursor + 2 < sv.size() &&
                   (static_cast<uint8_t>(sv[cursor + 1]) & 0xC0u) == 0x80u &&
                   (static_cast<uint8_t>(sv[cursor + 2]) & 0xC0u) == 0x80u) {
            const uint8_t b1 = static_cast<uint8_t>(sv[cursor + 1]);
            const uint8_t b2 = static_cast<uint8_t>(sv[cursor + 2]);
            cp = ((static_cast<uint32_t>(b0 & 0x0Fu) << 12) |
                  (static_cast<uint32_t>(b1 & 0x3Fu) << 6) |
                  static_cast<uint32_t>(b2 & 0x3Fu));
            cursor += 3;
        } else if ((b0 & 0xF8u) == 0xF0u && cursor + 3 < sv.size() &&
                   (static_cast<uint8_t>(sv[cursor + 1]) & 0xC0u) == 0x80u &&
                   (static_cast<uint8_t>(sv[cursor + 2]) & 0xC0u) == 0x80u &&
                   (static_cast<uint8_t>(sv[cursor + 3]) & 0xC0u) == 0x80u) {
            const uint8_t b1 = static_cast<uint8_t>(sv[cursor + 1]);
            const uint8_t b2 = static_cast<uint8_t>(sv[cursor + 2]);
            const uint8_t b3 = static_cast<uint8_t>(sv[cursor + 3]);
            cp = ((static_cast<uint32_t>(b0 & 0x07u) << 18) |
                  (static_cast<uint32_t>(b1 & 0x3Fu) << 12) |
                  (static_cast<uint32_t>(b2 & 0x3Fu) << 6) |
                  static_cast<uint32_t>(b3 & 0x3Fu));
            cursor += 4;
        } else {
            ++cursor;
        }
        out.push_back(Utf8CodepointSpan{cp, start, cursor - start});
    }
    return out;
}

inline int pixelLuma8(const uint8_t* px, int channels) noexcept {
    if (channels == 1) return static_cast<int>(px[0]);
    return (29 * static_cast<int>(px[0]) +
            150 * static_cast<int>(px[1]) +
            77 * static_cast<int>(px[2])) >> 8;
}

inline int maxChannelDiff8(const uint8_t* px, const std::array<int, 4>& bg, int channels) noexcept {
    const int cmpChannels = (channels >= 3) ? 3 : 1;
    int maxDiff = 0;
    for (int c = 0; c < cmpChannels; ++c) {
        const int d = std::abs(static_cast<int>(px[c]) - bg[static_cast<size_t>(c)]);
        if (d > maxDiff) maxDiff = d;
    }
    return maxDiff;
}

inline int medianOfSmallVec(std::vector<int>& vals) noexcept {
    if (vals.empty()) return 0;
    const size_t mid = vals.size() / 2u;
    std::nth_element(vals.begin(), vals.begin() + static_cast<std::ptrdiff_t>(mid), vals.end());
    return vals[mid];
}

struct SampledBackground {
    std::array<int, 4> color{255, 255, 255, 255};
    float dominance = 0.0f;
    bool valid = false;
};

/// 对矩形区域内部采样，通过 32-bin 滑动众数窗口与逐通道中位数提取纯正画布背景色（抗文字与边框污染）
inline SampledBackground estimateRegionBackgroundColor(
    const cv::Mat& img,
    const cv::Rect& roi,
    int maxSamplesX = 64,
    int maxSamplesY = 32) {
    SampledBackground out{};
    if (img.empty() || img.depth() != CV_8U) return out;
    const int ch = img.channels();
    if (ch != 1 && ch != 3 && ch != 4) return out;

    const cv::Rect clamped = roi & cv::Rect(0, 0, img.cols, img.rows);
    if (clamped.width <= 0 || clamped.height <= 0) return out;

    const int stepX = (std::max)(1, clamped.width / (std::max)(1, maxSamplesX));
    const int stepY = (std::max)(1, clamped.height / (std::max)(1, maxSamplesY));

    struct SamplePx {
        int luma = 0;
        std::array<uint8_t, 4> val{0, 0, 0, 255};
    };
    std::vector<SamplePx> samples;
    samples.reserve(static_cast<size_t>((clamped.width / stepX + 1) * (clamped.height / stepY + 1)));

    std::array<uint32_t, 32> hist{};
    for (int y = clamped.y; y < clamped.y + clamped.height; y += stepY) {
        const uint8_t* row = img.ptr<uint8_t>(y);
        for (int x = clamped.x; x < clamped.x + clamped.width; x += stepX) {
            const uint8_t* px = row + static_cast<size_t>(x) * static_cast<size_t>(ch);
            SamplePx sp{};
            sp.luma = pixelLuma8(px, ch);
            for (int c = 0; c < ch; ++c) sp.val[static_cast<size_t>(c)] = px[c];
            samples.push_back(sp);
            const size_t bin = static_cast<size_t>(std::clamp(sp.luma >> 3, 0, 31));
            ++hist[bin];
        }
    }
    if (samples.empty()) return out;

    int bestBin = 0;
    uint32_t bestWinCount = 0;
    for (int b = 0; b < 32; ++b) {
        uint32_t win = hist[static_cast<size_t>(b)];
        if (b > 0) win += hist[static_cast<size_t>(b - 1)];
        if (b + 1 < 32) win += hist[static_cast<size_t>(b + 1)];
        if (win > bestWinCount) {
            bestWinCount = win;
            bestBin = b;
        }
    }

    const int centerLuma = bestBin * 8 + 4;
    std::array<std::vector<int>, 4> chanVals;
    for (int c = 0; c < ch; ++c) chanVals[static_cast<size_t>(c)].reserve(bestWinCount + 4);

    for (const auto& sp : samples) {
        if (std::abs(sp.luma - centerLuma) <= 14) {
            for (int c = 0; c < ch; ++c) {
                chanVals[static_cast<size_t>(c)].push_back(static_cast<int>(sp.val[static_cast<size_t>(c)]));
            }
        }
    }

    if (chanVals[0].empty()) {
        for (const auto& sp : samples) {
            for (int c = 0; c < ch; ++c) {
                chanVals[static_cast<size_t>(c)].push_back(static_cast<int>(sp.val[static_cast<size_t>(c)]));
            }
        }
    }

    for (int c = 0; c < ch; ++c) {
        out.color[static_cast<size_t>(c)] = medianOfSmallVec(chanVals[static_cast<size_t>(c)]);
    }
    out.dominance = static_cast<float>(bestWinCount) / static_cast<float>(samples.size());
    out.valid = true;
    return out;
}

inline bool measureInkBoundsInRect(
    const cv::Mat& srcImage,
    const cv::Rect& box,
    const std::array<int, 4>& bgColor,
    int inkThresh,
    int scanTopY,
    const std::vector<uint8_t>& isGridLineRow,
    int& outMinY,
    int& outMaxY) noexcept {
    const cv::Rect r = box & cv::Rect(0, 0, srcImage.cols, srcImage.rows);
    if (r.width <= 0 || r.height <= 0) return false;

    const int ch = srcImage.channels();
    int minY = r.y + r.height;
    int maxY = r.y - 1;
    int hitPixels = 0;

    for (int y = r.y; y < r.y + r.height; ++y) {
        const int relY = y - scanTopY;
        if (relY >= 0 && static_cast<size_t>(relY) < isGridLineRow.size() &&
            isGridLineRow[static_cast<size_t>(relY)] != 0) {
            continue;
        }
        const uint8_t* row = srcImage.ptr<uint8_t>(y);
        for (int x = r.x; x < r.x + r.width; ++x) {
            const uint8_t* px = row + static_cast<size_t>(x) * static_cast<size_t>(ch);
            if (maxChannelDiff8(px, bgColor, ch) >= inkThresh) {
                if (y < minY) minY = y;
                if (y > maxY) maxY = y;
                ++hitPixels;
            }
        }
    }

    if (hitPixels < 2 || maxY < minY) return false;
    outMinY = minY;
    outMaxY = maxY;
    return true;
}

/// 在原图像素上测量待测横线字符在参考文本区间 [refTop, refBottom] 内的归一化垂直质心 yNorm ∈ [0, 1+]
/// 自动适配亮底深字/暗底浅字，并自动剥离贯通单元格的顶/底表格边框线与抗相邻字符侵入
inline bool measureGlyphVerticalCentroidNormImpl(
    const cv::Mat& srcImage,
    const cv::Rect& charBox,
    int refTop,
    int refBottom,
    const cv::Rect* leftNeighborBox,
    const cv::Rect* rightNeighborBox,
    float& outYNorm) noexcept {
    outYNorm = 0.5f;
    if (srcImage.empty() || srcImage.depth() != CV_8U) return false;
    const int ch = srcImage.channels();
    if (ch != 1 && ch != 3 && ch != 4) return false;
    if (charBox.width <= 0 || charBox.height <= 0 || refBottom <= refTop) return false;

    const int imgW = srcImage.cols;
    const int imgH = srcImage.rows;
    const int refH = (std::max)(4, refBottom - refTop);

    // 向下适度扩展搜索纵带以完整覆盖略低于大写基线的下划线 '_'（如宋体/Consolas）
    const int extraDown = std::clamp(static_cast<int>(std::round(static_cast<float>(refH) * 0.24f)), 2, 6);
    const int extraUp = std::clamp(static_cast<int>(std::round(static_cast<float>(refH) * 0.12f)), 1, 3);
    const int bandTop = std::clamp((std::min)(refTop, charBox.y) - extraUp, 0, imgH - 1);
    const int bandBottom = std::clamp((std::max)(refBottom, charBox.y + charBox.height) + extraDown, bandTop + 1, imgH);
    const int bandH = bandBottom - bandTop;
    if (bandH <= 1) return false;

    const int charX0 = std::clamp(charBox.x, 0, imgW - 1);
    const int charX1 = std::clamp(charBox.x + charBox.width, charX0 + 1, imgW);
    const int charW = charX1 - charX0;

    // 局部水平上下文窗口：用于背景色估计、前景动态对比阈值计算与表格贯通横线剥离
    const int contextMarginX = (std::max)(24, (std::max)(refH * 2, charW * 3));
    const int spanX0 = std::clamp(charX0 - contextMarginX, 0, imgW - 1);
    const int spanX1 = std::clamp(charX1 + contextMarginX, spanX0 + 1, imgW);
    const int spanW = spanX1 - spanX0;

    const SampledBackground bg = estimateRegionBackgroundColor(
        srcImage, cv::Rect(spanX0, bandTop, spanW, bandH), 80, 32);
    if (!bg.valid) return false;

    // 统计局部窗口的色差直方图以自适应确定前景墨迹阈值 inkThresh
    std::array<uint32_t, 256> diffHist{};
    uint32_t diffTotal = 0;
    for (int y = bandTop; y < bandBottom; ++y) {
        const uint8_t* row = srcImage.ptr<uint8_t>(y);
        for (int x = spanX0; x < spanX1; ++x) {
            const int d = maxChannelDiff8(row + static_cast<size_t>(x) * static_cast<size_t>(ch), bg.color, ch);
            ++diffHist[static_cast<size_t>(std::clamp(d, 0, 255))];
            ++diffTotal;
        }
    }
    if (diffTotal == 0) return false;

    auto diffPercentile = [&](double q) -> int {
        const uint32_t target = static_cast<uint32_t>(std::round(static_cast<double>(diffTotal) * q));
        uint32_t acc = 0;
        for (int d = 0; d < 256; ++d) {
            acc += diffHist[static_cast<size_t>(d)];
            if (acc >= target) return d;
        }
        return 255;
    };
    const int p50 = diffPercentile(0.50);
    const int p98 = diffPercentile(0.98);
    if (p98 < kMinInkContrastDelta) return false;

    const int inkThresh = (std::max)(
        kMinInkContrastDelta,
        static_cast<int>(std::round(static_cast<double>(p50) + static_cast<double>(p98 - p50) * 0.30)));

    // Step 1: 识别并屏蔽横向贯通单元格的 Excel 顶/底边框线（在 charBox 左右外延均连续覆盖 >= 72% 且全窗 >= 80%）
    std::vector<uint8_t> isGridLineRow(static_cast<size_t>(bandH), 0);
    if (spanW >= (std::max)(24, charW * 3)) {
        const int gridThresh = (std::max)(14, (inkThresh * 3) / 4);
        const int leftExtX0 = spanX0;
        const int leftExtX1 = (std::max)(leftExtX0, charX0 - 1);
        const int rightExtX0 = (std::min)(spanX1, charX1 + 1);
        const int rightExtX1 = spanX1;
        const int leftExtW = leftExtX1 - leftExtX0;
        const int rightExtW = rightExtX1 - rightExtX0;

        for (int y = bandTop; y < bandBottom; ++y) {
            const uint8_t* row = srcImage.ptr<uint8_t>(y);
            int totalHits = 0;
            int leftHits = 0;
            int rightHits = 0;
            for (int x = spanX0; x < spanX1; ++x) {
                const int d = maxChannelDiff8(row + static_cast<size_t>(x) * static_cast<size_t>(ch), bg.color, ch);
                if (d >= gridThresh) {
                    ++totalHits;
                    if (x < leftExtX1) ++leftHits;
                    if (x >= rightExtX0) ++rightHits;
                }
            }
            const float totalRatio = static_cast<float>(totalHits) / static_cast<float>(spanW);
            const bool leftDense = (leftExtW >= 6) ? (static_cast<float>(leftHits) / static_cast<float>(leftExtW) >= 0.72f) : true;
            const bool rightDense = (rightExtW >= 6) ? (static_cast<float>(rightHits) / static_cast<float>(rightExtW) >= 0.72f) : true;
            if (totalRatio >= 0.80f && leftDense && rightDense && (leftExtW >= 6 || rightExtW >= 6)) {
                isGridLineRow[static_cast<size_t>(y - bandTop)] = 1;
            }
        }
    }

    // Step 2: 用左右相邻正常 ASCII 字母/数字在原图中的真实墨迹上下边界校准垂直坐标系 [effTop, effBottom]
    float effTop = static_cast<float>(refTop);
    float effBottom = static_cast<float>((std::max)(refTop + 1, refBottom - 1));
    {
        int inkMinY = imgH;
        int inkMaxY = -1;
        int validNeighbors = 0;
        auto probeNeighbor = [&](const cv::Rect* nb) {
            if (!nb || nb->width <= 0 || nb->height <= 0) return;
            const cv::Rect probeBox(nb->x, bandTop, nb->width, bandH);
            int ny0 = 0, ny1 = 0;
            if (measureInkBoundsInRect(srcImage, probeBox, bg.color, inkThresh, bandTop, isGridLineRow, ny0, ny1)) {
                if ((ny1 - ny0 + 1) >= (std::max)(4, static_cast<int>(std::round(static_cast<float>(refH) * 0.42f)))) {
                    inkMinY = (std::min)(inkMinY, ny0);
                    inkMaxY = (std::max)(inkMaxY, ny1);
                    ++validNeighbors;
                }
            }
        };
        probeNeighbor(leftNeighborBox);
        probeNeighbor(rightNeighborBox);
        if (validNeighbors > 0 && inkMaxY > inkMinY &&
            (inkMaxY - inkMinY + 1) >= (std::max)(4, static_cast<int>(std::round(static_cast<float>(refH) * 0.45f)))) {
            effTop = static_cast<float>(inkMinY);
            effBottom = static_cast<float>(inkMaxY);
        }
    }
    const float effH = (std::max)(1.0f, effBottom - effTop);

    // Step 3: 薄横线连续水平游程提取（精准聚焦纯横线笔画，免疫比例估算微偏与邻字高笔画侵入）
    const int maxThinSpan = (std::max)(3, static_cast<int>(std::round(effH * 0.40f)));
    const float minThinCy = effTop + effH * 0.22f;
    const float maxAdjDy = (std::max)(2.0f, effH * 0.15f);
    const float targetCenterX = static_cast<float>(charX0 + charX1 - 1) * 0.5f;

    auto findBestThinHorizontalRun = [&](int sx0, int sx1, int minRunLen, float& outCy) -> bool {
        sx0 = std::clamp(sx0, 0, imgW - 1);
        sx1 = std::clamp(sx1, sx0 + 1, imgW);
        const int sw = sx1 - sx0;
        if (sw < minRunLen) return false;

        struct ColStat {
            bool isThin = false;
            float cy = 0.0f;
            double weightSum = 0.0;
            double weightedY = 0.0;
        };
        std::vector<ColStat> cols(static_cast<size_t>(sw));

        for (int i = 0; i < sw; ++i) {
            const int x = sx0 + i;
            int minY = bandBottom;
            int maxY = bandTop - 1;
            double wSum = 0.0;
            double wY = 0.0;
            for (int y = bandTop; y < bandBottom; ++y) {
                if (isGridLineRow[static_cast<size_t>(y - bandTop)] != 0) continue;
                const uint8_t* px = srcImage.ptr<uint8_t>(y) + static_cast<size_t>(x) * static_cast<size_t>(ch);
                const int d = maxChannelDiff8(px, bg.color, ch);
                if (d >= inkThresh) {
                    if (y < minY) minY = y;
                    if (y > maxY) maxY = y;
                    wSum += static_cast<double>(d);
                    wY += static_cast<double>(d) * static_cast<double>(y);
                }
            }
            if (wSum > 0.0 && maxY >= minY) {
                const int spanY = maxY - minY + 1;
                const float cy = static_cast<float>(wY / wSum);
                if (spanY <= maxThinSpan && cy >= minThinCy) {
                    cols[static_cast<size_t>(i)] = ColStat{true, cy, wSum, wY};
                }
            }
        }

        bool found = false;
        float bestScore = -1e9f;
        float bestCy = 0.0f;

        int i = 0;
        while (i < sw) {
            if (!cols[static_cast<size_t>(i)].isThin) {
                ++i;
                continue;
            }
            int j = i + 1;
            double runW = cols[static_cast<size_t>(i)].weightSum;
            double runWY = cols[static_cast<size_t>(i)].weightedY;
            while (j < sw && cols[static_cast<size_t>(j)].isThin &&
                   std::abs(cols[static_cast<size_t>(j)].cy - cols[static_cast<size_t>(j - 1)].cy) <= maxAdjDy) {
                runW += cols[static_cast<size_t>(j)].weightSum;
                runWY += cols[static_cast<size_t>(j)].weightedY;
                ++j;
            }
            const int runLen = j - i;
            if (runLen >= minRunLen && runW > 0.0) {
                const float runCenterX = static_cast<float>(sx0 + i + sx0 + j - 1) * 0.5f;
                const float distFromCenter = std::abs(runCenterX - targetCenterX);
                const float score = static_cast<float>(runLen) * 2.0f - distFromCenter * 0.65f;
                if (!found || score > bestScore) {
                    found = true;
                    bestScore = score;
                    bestCy = static_cast<float>(runWY / runW);
                }
            }
            i = j;
        }
        if (found) outCy = bestCy;
        return found;
    };

    float measuredCy = 0.0f;
    const int minCoreRun = (charW <= 3) ? 1 : 2;
    bool hasMeasurement = findBestThinHorizontalRun(charX0, charX1, minCoreRun, measuredCy);

    if (!hasMeasurement) {
        const int padX = std::clamp(charW / 2, 2, (std::max)(4, static_cast<int>(std::round(effH * 0.5f))));
        hasMeasurement = findBestThinHorizontalRun(charX0 - padX, charX1 + padX, 2, measuredCy);
    }

    if (!hasMeasurement) {
        // 回退：在核心内缩槽（无墨迹则全 charBox）内计算前景墨迹对比加权纵坐标
        const int inset = (charW >= 5) ? std::clamp(charW / 5, 1, 2) : 0;
        auto computeWeightedCentroid = [&](int rx0, int rx1, float& outCy) -> bool {
            double wSum = 0.0;
            double wY = 0.0;
            int hits = 0;
            for (int y = bandTop; y < bandBottom; ++y) {
                if (isGridLineRow[static_cast<size_t>(y - bandTop)] != 0) continue;
                const uint8_t* row = srcImage.ptr<uint8_t>(y);
                for (int x = rx0; x < rx1; ++x) {
                    const int d = maxChannelDiff8(row + static_cast<size_t>(x) * static_cast<size_t>(ch), bg.color, ch);
                    if (d >= inkThresh) {
                        wSum += static_cast<double>(d);
                        wY += static_cast<double>(d) * static_cast<double>(y);
                        ++hits;
                    }
                }
            }
            if (hits == 0 || wSum <= 0.0) return false;
            outCy = static_cast<float>(wY / wSum);
            return true;
        };

        if (inset > 0 && charX0 + inset < charX1 - inset) {
            hasMeasurement = computeWeightedCentroid(charX0 + inset, charX1 - inset, measuredCy);
        }
        if (!hasMeasurement) {
            hasMeasurement = computeWeightedCentroid(charX0, charX1, measuredCy);
        }
    }

    if (!hasMeasurement) return false;

    outYNorm = (measuredCy - effTop) / effH;
    return true;
}

} // namespace detail

/// 针对 Windows.Media.Ocr 的自适应底色静默留白：
/// 采样原图内部底色，在检测到边缘存在单元格边框线/贴边笔画、或图像为超矮窄条、或背景均匀时，
/// 改用 cv::BORDER_CONSTANT(bgColor) 留白，彻底杜绝 BORDER_REPLICATE 将 1px Excel 表格线拉成 12px 粗杠。
inline cv::Mat padImageForWindowsOcr(
    const cv::Mat& srcImg,
    int borderPad,
    bool* outUsedConstantBorder = nullptr) {
    if (outUsedConstantBorder) *outUsedConstantBorder = false;
    if (srcImg.empty() || borderPad <= 0) {
        return srcImg;
    }

    const int ch = srcImg.channels();
    if (srcImg.depth() != CV_8U || (ch != 1 && ch != 3 && ch != 4)) {
        cv::Mat fallback;
        cv::copyMakeBorder(srcImg, fallback, borderPad, borderPad, borderPad, borderPad, cv::BORDER_REPLICATE);
        return fallback;
    }

    const int insetX = (srcImg.cols >= 12) ? 3 : ((srcImg.cols >= 6) ? 1 : 0);
    const int insetY = (srcImg.rows >= 12) ? 3 : ((srcImg.rows >= 6) ? 1 : 0);
    const cv::Rect innerRect(
        insetX, insetY,
        (std::max)(1, srcImg.cols - insetX * 2),
        (std::max)(1, srcImg.rows - insetY * 2));

    const detail::SampledBackground bg = detail::estimateRegionBackgroundColor(srcImg, innerRect, 64, 32);

    bool edgeHasBorderOrStroke = false;
    if (bg.valid) {
        auto checkHorizontalEdge = [&](int y) -> bool {
            const uint8_t* row = srcImg.ptr<uint8_t>(y);
            const int step = (std::max)(1, srcImg.cols / 64);
            int total = 0;
            int deviated = 0;
            for (int x = 0; x < srcImg.cols; x += step) {
                ++total;
                if (detail::maxChannelDiff8(row + static_cast<size_t>(x) * static_cast<size_t>(ch), bg.color, ch) >=
                    detail::kEdgeBorderDiffThreshold) {
                    ++deviated;
                }
            }
            return total > 0 && (static_cast<float>(deviated) / static_cast<float>(total) >= 0.35f);
        };
        auto checkVerticalEdge = [&](int x) -> bool {
            const int step = (std::max)(1, srcImg.rows / 64);
            int total = 0;
            int deviated = 0;
            for (int y = 0; y < srcImg.rows; y += step) {
                ++total;
                const uint8_t* px = srcImg.ptr<uint8_t>(y) + static_cast<size_t>(x) * static_cast<size_t>(ch);
                if (detail::maxChannelDiff8(px, bg.color, ch) >= detail::kEdgeBorderDiffThreshold) {
                    ++deviated;
                }
            }
            return total > 0 && (static_cast<float>(deviated) / static_cast<float>(total) >= 0.35f);
        };

        edgeHasBorderOrStroke =
            checkHorizontalEdge(0) ||
            checkHorizontalEdge(srcImg.rows - 1) ||
            checkVerticalEdge(0) ||
            checkVerticalEdge(srcImg.cols - 1);
    }

    const bool isNarrowStrip =
        (srcImg.rows <= 64 && srcImg.cols >= 48) ||
        (srcImg.cols <= 64 && srcImg.rows >= 48);

    cv::Mat padded;
    if (bg.valid && (edgeHasBorderOrStroke || isNarrowStrip || bg.dominance >= 0.45f)) {
        cv::Scalar borderScalar;
        if (ch == 1) {
            borderScalar = cv::Scalar(bg.color[0]);
        } else if (ch == 3) {
            borderScalar = cv::Scalar(bg.color[0], bg.color[1], bg.color[2]);
        } else {
            borderScalar = cv::Scalar(bg.color[0], bg.color[1], bg.color[2], bg.color[3]);
        }
        cv::copyMakeBorder(
            srcImg, padded,
            borderPad, borderPad, borderPad, borderPad,
            cv::BORDER_CONSTANT, borderScalar);
        if (outUsedConstantBorder) *outUsedConstantBorder = true;
    } else {
        cv::copyMakeBorder(
            srcImg, padded,
            borderPad, borderPad, borderPad, borderPad,
            cv::BORDER_REPLICATE);
    }
    return padded;
}

/// 公开单字符物理墨迹垂直质心测量接口（供诊断与单元测试直接调用）
inline bool measureGlyphVerticalCentroidNorm(
    const cv::Mat& srcImage,
    const cv::Rect& charBox,
    int refTop,
    int refBottom,
    float& outYNorm) noexcept {
    return detail::measureGlyphVerticalCentroidNormImpl(
        srcImage, charBox, refTop, refBottom, nullptr, nullptr, outYNorm);
}

/// 对单行 OcrResult 执行原图墨迹基线实证 + ASCII 编码串同形符号纠偏。
/// 保证 1:1 码点替换，绝不改变码点总数与 line.charBoxes 的精确对应关系。
inline HomoglyphCorrectionStats correctLineAsciiHomoglyphs(
    OcrResult& line,
    const cv::Mat& srcImage = {}) {
    HomoglyphCorrectionStats stats{};
    if (line.text.size() < 3u) return stats;

    // 快速无分配预筛：若文本不含任何可疑非 ASCII UTF-8 多字节同形字符则直接零开销返回
    bool hasCandidate = false;
    for (unsigned char b : line.text) {
        if (b >= 0x80u) {
            hasCandidate = true;
            break;
        }
    }
    if (!hasCandidate) return stats;

    const auto spans = detail::decodeUtf8Spans(line.text);
    const size_t n = spans.size();
    if (n < 3u) return stats;

    // 检查是否存在任何被 ASCII 紧邻夹击的可疑同形字符
    bool hasActionableSite = false;
    for (size_t i = 1; i + 1 < n; ++i) {
        const uint32_t cp = spans[i].cp;
        if (detail::isHorizontalDashHomoglyphCp(cp) &&
            detail::isAsciiAlphaNumCp(spans[i - 1].cp) &&
            detail::isAsciiAlphaNumCp(spans[i + 1].cp)) {
            hasActionableSite = true;
            break;
        }
        if (detail::normalizeDigitFlankedPunctCp(cp) != '\0' &&
            detail::isAsciiDigitCp(spans[i - 1].cp) &&
            detail::isAsciiDigitCp(spans[i + 1].cp)) {
            hasActionableSite = true;
            break;
        }
    }
    if (!hasActionableSite) return stats;

    // 准备只读工作 charBoxes（若 line.charBoxes 已 1:1 对齐则直接引用，否则仅作临时比例估算而不改写 line.charBoxes）
    std::vector<cv::Rect> fallbackBoxes;
    const std::vector<cv::Rect>* boxesPtr = nullptr;
    if (line.charBoxes.size() == n) {
        boxesPtr = &line.charBoxes;
    } else if (line.box.width > 0 && line.box.height > 0) {
        fallbackBoxes = OcrEngine::buildProportionalCharBoxes(line.text, line.box);
        if (fallbackBoxes.size() == n) {
            boxesPtr = &fallbackBoxes;
        }
    }

    auto resolveSegmentRefVerticalBounds = [&](size_t idx, int& outRefTop, int& outRefBottom) -> bool {
        if (!boxesPtr) return false;
        const auto& boxes = *boxesPtr;

        // 扫描包含 idx 的局部连续编码段（左右各最多 6 个字符）
        size_t segL = idx;
        while (segL > 0 && (idx - segL) < 6u && detail::isCodeSegmentMemberCp(spans[segL - 1].cp)) {
            --segL;
        }
        size_t segR = idx;
        while (segR + 1 < n && (segR - idx) < 6u && detail::isCodeSegmentMemberCp(spans[segR + 1].cp)) {
            ++segR;
        }

        std::vector<int> upperTops;
        std::vector<int> upperBottoms;
        std::vector<int> anyTops;
        std::vector<int> anyBottoms;
        for (size_t k = segL; k <= segR; ++k) {
            if (k == idx) continue;
            const uint32_t kcp = spans[k].cp;
            if (!detail::isAsciiAlphaNumCp(kcp)) continue;
            const cv::Rect& rb = boxes[k];
            if (rb.width <= 0 || rb.height <= 0) continue;
            anyTops.push_back(rb.y);
            anyBottoms.push_back(rb.y + rb.height);
            if (detail::isAsciiUpperOrDigitCp(kcp)) {
                upperTops.push_back(rb.y);
                upperBottoms.push_back(rb.y + rb.height);
            }
        }

        auto& useTops = !upperTops.empty() ? upperTops : anyTops;
        auto& useBottoms = !upperBottoms.empty() ? upperBottoms : anyBottoms;
        if (useTops.empty() || useBottoms.empty()) {
            if (line.box.height > 0) {
                outRefTop = line.box.y;
                outRefBottom = line.box.y + line.box.height;
                return true;
            }
            return false;
        }

        outRefTop = detail::medianOfSmallVec(useTops);
        outRefBottom = detail::medianOfSmallVec(useBottoms);
        if (outRefBottom <= outRefTop) {
            outRefBottom = outRefTop + (std::max)(1, boxes[idx].height);
        }
        return true;
    };

    std::vector<char> replacements(n, '\0');
    bool modified = false;

    for (size_t i = 1; i + 1 < n; ++i) {
        const uint32_t cp = spans[i].cp;
        const uint32_t leftCp = spans[i - 1].cp;
        const uint32_t rightCp = spans[i + 1].cp;

        if (detail::isHorizontalDashHomoglyphCp(cp) &&
            detail::isAsciiAlphaNumCp(leftCp) &&
            detail::isAsciiAlphaNumCp(rightCp)) {
            char resolved = '-';
            bool decidedByGeometry = false;

            int refTop = 0;
            int refBottom = 0;
            if (boxesPtr && resolveSegmentRefVerticalBounds(i, refTop, refBottom)) {
                const auto& boxes = *boxesPtr;
                const cv::Rect& curBox = boxes[i];

                if (!srcImage.empty()) {
                    float yNorm = 0.5f;
                    if (detail::measureGlyphVerticalCentroidNormImpl(
                            srcImage, curBox, refTop, refBottom,
                            &boxes[i - 1], &boxes[i + 1], yNorm)) {
                        resolved = (yNorm >= detail::kUnderscoreCentroidThreshold) ? '_' : '-';
                        decidedByGeometry = true;
                    }
                }

                // 无原图或局部无墨迹时，若引擎本身返回了高度显著矮于行高的独立紧致框，亦可按框中心实证区分 '-' 与 '_'
                if (!decidedByGeometry && curBox.height > 0 && refBottom > refTop) {
                    const float refH = static_cast<float>(refBottom - refTop);
                    if (static_cast<float>(curBox.height) <= refH * 0.55f) {
                        const float boxCy = static_cast<float>(curBox.y) +
                                            static_cast<float>((std::max)(0, curBox.height - 1)) * 0.5f;
                        const float yNorm = (boxCy - static_cast<float>(refTop)) /
                                            (std::max)(1.0f, refH - 1.0f);
                        resolved = (yNorm >= detail::kUnderscoreCentroidThreshold) ? '_' : '-';
                    }
                }
            }

            replacements[i] = resolved;
            modified = true;
            if (resolved == '_') {
                ++stats.dashToUnderscoreCount;
            } else {
                ++stats.dashToHyphenCount;
            }
            continue;
        }

        const char normPunct = detail::normalizeDigitFlankedPunctCp(cp);
        if (normPunct != '\0' &&
            detail::isAsciiDigitCp(leftCp) &&
            detail::isAsciiDigitCp(rightCp)) {
            replacements[i] = normPunct;
            modified = true;
            ++stats.punctNormalizedCount;
        }
    }

    if (!modified) return stats;

    std::string rebuilt;
    rebuilt.reserve(line.text.size());
    for (size_t i = 0; i < n; ++i) {
        if (replacements[i] != '\0') {
            rebuilt.push_back(replacements[i]);
        } else {
            rebuilt.append(line.text.data() + spans[i].byteOffset, spans[i].byteLength);
        }
    }
    line.text = std::move(rebuilt);
    return stats;
}

/// 批量对多行 OcrResult 应用原图墨迹基线实证 + ASCII 编码串同形符号纠偏
inline HomoglyphCorrectionStats correctLinesAsciiHomoglyphs(
    std::vector<OcrResult>& lines,
    const cv::Mat& srcImage = {}) {
    HomoglyphCorrectionStats total{};
    for (auto& line : lines) {
        total.accumulate(correctLineAsciiHomoglyphs(line, srcImage));
    }
    return total;
}

} // namespace tools3000::ocr

#endif // TOOLS3000_OCR_OCRHOMOGLYPHCORRECTOR_H

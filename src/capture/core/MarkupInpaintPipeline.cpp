#include "capture/core/MarkupInpaintPipeline.h"

#include "capture/core/TextReplaceEngine.h"
#include "core/logger/Logger.h"
#include "core/utils/SystemResourceProfile.h"

#include <opencv2/imgproc.hpp>
#include <opencv2/photo.hpp>

#include <windows.h>

#include <algorithm>
#include <array>
#include <chrono>
#include <cmath>
#include <cstring>
#include <vector>

namespace tools3000::capture {

namespace {

constexpr int kPreviewMaxSide = 128;
constexpr int kPreviewMaxMaskPixels = 12000;
constexpr int kRefineMaxSide = 280;
constexpr int kRefineMaxMaskPixels = 40000;
constexpr size_t kMaxPendingQueueDepth = 4;
constexpr size_t kMaxRejectedKeys = 128;
constexpr uint64_t kModelStatusCacheTtlMs = 2000ULL;

bool solveLinear3x3Local(double A[3][3], double b[3], double x[3]) noexcept {
    double M[3][4];
    for (int r = 0; r < 3; ++r) {
        for (int c = 0; c < 3; ++c) M[r][c] = A[r][c];
        M[r][3] = b[r];
    }
    for (int col = 0; col < 3; ++col) {
        int pivot = col;
        for (int r = col + 1; r < 3; ++r) {
            if (std::abs(M[r][col]) > std::abs(M[pivot][col])) pivot = r;
        }
        if (std::abs(M[pivot][col]) < 1e-8) return false;
        if (pivot != col) {
            for (int c = col; c < 4; ++c) std::swap(M[col][c], M[pivot][c]);
        }
        const double invP = 1.0 / M[col][col];
        for (int c = col; c < 4; ++c) M[col][c] *= invP;
        for (int r = 0; r < 3; ++r) {
            if (r == col) continue;
            const double f = M[r][col];
            for (int c = col; c < 4; ++c) M[r][c] -= f * M[col][c];
        }
    }
    for (int r = 0; r < 3; ++r) x[r] = M[r][3];
    return true;
}

inline uint32_t quantizeBgrBucket16(const cv::Vec3b& c) noexcept {
    return (static_cast<uint32_t>(c[0] >> 4) << 8) |
           (static_cast<uint32_t>(c[1] >> 4) << 4) |
           static_cast<uint32_t>(c[2] >> 4);
}

inline int chebyshevDist3(const cv::Vec3b& a, int b, int g, int r) noexcept {
    return (std::max)({
        std::abs(static_cast<int>(a[0]) - b),
        std::abs(static_cast<int>(a[1]) - g),
        std::abs(static_cast<int>(a[2]) - r)
    });
}

inline int computeGray3x3Range(const cv::Mat& gray, int x, int y) noexcept {
    const int y0 = (std::max)(0, y - 1);
    const int y1 = (std::min)(gray.rows - 1, y + 1);
    const int x0 = (std::max)(0, x - 1);
    const int x1 = (std::min)(gray.cols - 1, x + 1);
    int mn = 255;
    int mx = 0;
    for (int yy = y0; yy <= y1; ++yy) {
        const uint8_t* row = gray.ptr<uint8_t>(yy);
        for (int xx = x0; xx <= x1; ++xx) {
            const int v = static_cast<int>(row[xx]);
            if (v < mn) mn = v;
            if (v > mx) mx = v;
        }
    }
    return mx - mn;
}

inline uint64_t fnv1aMix(uint64_t h, uint64_t v) noexcept {
    h ^= v;
    h *= 1099511628211ULL;
    return h;
}

uint64_t hashMatSampled(const cv::Mat& img) noexcept {
    if (img.empty()) return 0;
    uint64_t h = 14695981039346656037ULL;
    h = fnv1aMix(h, static_cast<uint64_t>(img.cols));
    h = fnv1aMix(h, static_cast<uint64_t>(img.rows));
    h = fnv1aMix(h, static_cast<uint64_t>(img.type()));

    const int stepY = (std::max)(1, img.rows / 24);
    const int stepX = (std::max)(1, img.cols / 24);
    const int ch = img.channels();
    for (int y = 0; y < img.rows; y += stepY) {
        const uint8_t* row = img.ptr<uint8_t>(y);
        for (int x = 0; x < img.cols; x += stepX) {
            const uint8_t* px = row + static_cast<size_t>(x) * static_cast<size_t>(ch);
            uint64_t packed = 0;
            for (int c = 0; c < ch && c < 4; ++c) {
                packed = (packed << 8) | static_cast<uint64_t>(px[c]);
            }
            h = fnv1aMix(h, packed);
        }
    }
    // 补采四角与中心防边缘微小差异漏检
    const int ys[3] = {0, img.rows / 2, img.rows - 1};
    const int xs[3] = {0, img.cols / 2, img.cols - 1};
    for (int y : ys) {
        const uint8_t* row = img.ptr<uint8_t>(y);
        for (int x : xs) {
            const uint8_t* px = row + static_cast<size_t>(x) * static_cast<size_t>(ch);
            uint64_t packed = 0;
            for (int c = 0; c < ch && c < 4; ++c) {
                packed = (packed << 8) | static_cast<uint64_t>(px[c]);
            }
            h = fnv1aMix(h, packed);
        }
    }
    return h;
}

}  // namespace

int computeInpaintContextPadding(int roiW, int roiH, int userStrength, bool forAiModel) noexcept {
    const int safeStrength = std::clamp(userStrength, 1, 32);
    if (forAiModel) {
        const int minSide = (std::max)(1, (std::min)(roiW, roiH));
        const int proportional = static_cast<int>(std::lround(static_cast<double>(minSide) * 0.55));
        const int strengthBoost = safeStrength * 3;
        return std::clamp((std::max)({48, proportional, strengthBoost}), 48, 160);
    }
    return std::clamp((std::max)(24, safeStrength * 3), 24, 64);
}

InpaintCacheKey computeInpaintCacheKey(const cv::Mat& contextBgr,
                                       const cv::Mat& mask255,
                                       int userStrength) noexcept {
    InpaintCacheKey key{};
    key.contentHash = hashMatSampled(contextBgr);
    key.maskHash = hashMatSampled(mask255);
    key.width = contextBgr.cols;
    key.height = contextBgr.rows;
    key.strength = std::clamp(userStrength, 1, 32);
    return key;
}

void blendInpaintResultFeathered(const cv::Mat& originalBgr,
                                 const cv::Mat& repairedBgr,
                                 const cv::Mat& mask255,
                                 int featherRadiusPx,
                                 cv::Mat& outBgr) {
    if (originalBgr.empty() || repairedBgr.empty() || mask255.empty() ||
        originalBgr.size() != repairedBgr.size() || originalBgr.size() != mask255.size() ||
        originalBgr.type() != CV_8UC3 || repairedBgr.type() != CV_8UC3) {
        outBgr = repairedBgr.clone();
        return;
    }

    const int minDim = (std::min)(originalBgr.cols, originalBgr.rows);
    const int clampedFeather = std::clamp(featherRadiusPx, 0, 6);
    if (clampedFeather <= 0 || minDim < 12) {
        outBgr = originalBgr.clone();
        repairedBgr.copyTo(outBgr, mask255);
        return;
    }

    // 仅向 mask 内部做极窄 2~3px 软边平滑：保证 mask 外部像素 100% 保持原图零污染，内部接缝自然过渡
    cv::Mat softMask;
    const int ksize = clampedFeather * 2 + 1;
    cv::GaussianBlur(mask255, softMask, cv::Size(ksize, ksize), 0.0);

    outBgr.create(originalBgr.size(), CV_8UC3);
    for (int y = 0; y < originalBgr.rows; ++y) {
        const auto* origRow = originalBgr.ptr<cv::Vec3b>(y);
        const auto* repRow = repairedBgr.ptr<cv::Vec3b>(y);
        const uint8_t* hardRow = mask255.ptr<uint8_t>(y);
        const uint8_t* softRow = softMask.ptr<uint8_t>(y);
        auto* dstRow = outBgr.ptr<cv::Vec3b>(y);

        for (int x = 0; x < originalBgr.cols; ++x) {
            if (hardRow[x] == 0) {
                dstRow[x] = origRow[x];
                continue;
            }
            const int a = static_cast<int>(softRow[x]);
            if (a >= 252) {
                dstRow[x] = repRow[x];
            } else {
                // 边界平滑爬升权重（最低 50% 防外圈生硬阶跃，向内迅速升至 100% 杜绝原污点残影）
                const int effA = 128 + ((a * 127) >> 8);
                const int invA = 255 - effA;
                dstRow[x][0] = static_cast<uint8_t>((static_cast<int>(repRow[x][0]) * effA + static_cast<int>(origRow[x][0]) * invA + 127) / 255);
                dstRow[x][1] = static_cast<uint8_t>((static_cast<int>(repRow[x][1]) * effA + static_cast<int>(origRow[x][1]) * invA + 127) / 255);
                dstRow[x][2] = static_cast<uint8_t>((static_cast<int>(repRow[x][2]) * effA + static_cast<int>(origRow[x][2]) * invA + 127) / 255);
            }
        }
    }
}

InpaintBackgroundAnalysis analyzeInpaintBackground(const cv::Mat& subBgr,
                                                   const cv::Mat& mask255) noexcept {
    InpaintBackgroundAnalysis out{};
    if (subBgr.empty() || mask255.empty() || subBgr.size() != mask255.size() ||
        subBgr.type() != CV_8UC3 || mask255.type() != CV_8UC1) {
        return out;
    }

    try {
        const cv::Rect maskBounds = cv::boundingRect(mask255);
        if (maskBounds.width <= 0 || maskBounds.height <= 0) {
            return out;
        }
        out.originX = static_cast<float>(maskBounds.x) + static_cast<float>(maskBounds.width) * 0.5f;
        out.originY = static_cast<float>(maskBounds.y) + static_cast<float>(maskBounds.height) * 0.5f;

        // 构造待消除区外围 2..10px 采样环形带（跳过紧贴 1px 抗锯齿溢色边缘，严格位于 mask 外部）
        cv::Mat outerDilated;
        cv::Mat innerDilated;
        const cv::Mat outerKernel = cv::getStructuringElement(cv::MORPH_RECT, cv::Size(21, 21));
        const cv::Mat innerKernel = cv::getStructuringElement(cv::MORPH_RECT, cv::Size(3, 3));
        cv::dilate(mask255, outerDilated, outerKernel);
        cv::dilate(mask255, innerDilated, innerKernel);

        cv::Mat ringMask;
        cv::bitwise_not(innerDilated, ringMask);
        cv::bitwise_and(outerDilated, ringMask, ringMask);
        int ringCount = cv::countNonZero(ringMask);
        if (ringCount < 24) {
            cv::bitwise_not(mask255, ringMask);
            cv::bitwise_and(outerDilated, ringMask, ringMask);
            ringCount = cv::countNonZero(ringMask);
        }
        if (ringCount < 12) {
            return out;
        }

        cv::Mat gray;
        cv::cvtColor(subBgr, gray, cv::COLOR_BGR2GRAY);

        struct RingSample {
            int x = 0;
            int y = 0;
            int side = -1; // 0=Top, 1=Bottom, 2=Left, 3=Right, -1=Corner
            cv::Vec3b px{};
            int localRange = 0;
        };

        const int stride = (std::max)(1, static_cast<int>(std::sqrt(static_cast<double>(ringCount) / 900.0)));
        std::vector<RingSample> samples;
        samples.reserve(static_cast<size_t>((std::min)(ringCount, 1200)));

        const int bx0 = maskBounds.x;
        const int by0 = maskBounds.y;
        const int bx1 = maskBounds.x + maskBounds.width;
        const int by1 = maskBounds.y + maskBounds.height;

        for (int y = 0; y < subBgr.rows; y += stride) {
            const uint8_t* rRow = ringMask.ptr<uint8_t>(y);
            const auto* bgrRow = subBgr.ptr<cv::Vec3b>(y);
            for (int x = 0; x < subBgr.cols; x += stride) {
                if (rRow[x] == 0) continue;
                int side = -1;
                if (y < by0 && x >= bx0 && x < bx1) side = 0;
                else if (y >= by1 && x >= bx0 && x < bx1) side = 1;
                else if (x < bx0 && y >= by0 && y < by1) side = 2;
                else if (x >= bx1 && y >= by0 && y < by1) side = 3;
                samples.push_back(RingSample{x, y, side, bgrRow[x], computeGray3x3Range(gray, x, y)});
            }
        }
        if (samples.size() < 12) {
            return out;
        }

        // 1. 量化颜色主峰众数锚定（完全免疫同行左右紧邻文字的高对比度离群像素干扰）
        std::unordered_map<uint32_t, int> bucketCounts;
        bucketCounts.reserve(64);
        for (const auto& s : samples) {
            ++bucketCounts[quantizeBgrBucket16(s.px)];
        }
        uint32_t bestKey = 0;
        int bestBucketCnt = 0;
        for (const auto& kv : bucketCounts) {
            if (kv.second > bestBucketCnt) {
                bestBucketCnt = kv.second;
                bestKey = kv.first;
            }
        }
        const int peakB0 = static_cast<int>((bestKey >> 8) & 0xFu) * 16 + 8;
        const int peakG0 = static_cast<int>((bestKey >> 4) & 0xFu) * 16 + 8;
        const int peakR0 = static_cast<int>(bestKey & 0xFu) * 16 + 8;

        std::vector<uint8_t> bv, gv, rv;
        bv.reserve(samples.size());
        gv.reserve(samples.size());
        rv.reserve(samples.size());
        for (const auto& s : samples) {
            if (chebyshevDist3(s.px, peakB0, peakG0, peakR0) <= 22) {
                bv.push_back(s.px[0]);
                gv.push_back(s.px[1]);
                rv.push_back(s.px[2]);
            }
        }
        if (bv.size() < 6) {
            bv.clear(); gv.clear(); rv.clear();
            for (const auto& s : samples) {
                bv.push_back(s.px[0]);
                gv.push_back(s.px[1]);
                rv.push_back(s.px[2]);
            }
        }
        const size_t mid = bv.size() / 2;
        std::nth_element(bv.begin(), bv.begin() + static_cast<ptrdiff_t>(mid), bv.end());
        std::nth_element(gv.begin(), gv.begin() + static_cast<ptrdiff_t>(mid), gv.end());
        std::nth_element(rv.begin(), rv.begin() + static_cast<ptrdiff_t>(mid), rv.end());
        const int medB = bv[mid];
        const int medG = gv[mid];
        const int medR = rv[mid];

        // 统计远离精确主峰 >= 28 色阶的最强次峰（识别双色块/棋盘格/条纹）
        std::unordered_map<uint32_t, int> farBuckets;
        for (const auto& s : samples) {
            if (chebyshevDist3(s.px, medB, medG, medR) >= 28) {
                ++farBuckets[quantizeBgrBucket16(s.px)];
            }
        }
        int secondPeakCnt = 0;
        for (const auto& kv : farBuckets) {
            if (kv.second > secondPeakCnt) secondPeakCnt = kv.second;
        }
        out.secondPeakRatio = static_cast<float>(secondPeakCnt) / static_cast<float>(samples.size());

        // 2. MAD 鲁棒内点筛选 + 岭回归二维线性渐变平面拟合
        std::vector<int> dists;
        std::vector<int> ranges;
        dists.reserve(samples.size());
        ranges.reserve(samples.size());
        int texturedCnt = 0;
        for (const auto& s : samples) {
            dists.push_back(chebyshevDist3(s.px, medB, medG, medR));
            ranges.push_back(s.localRange);
            if (s.localRange >= 10) {
                ++texturedCnt;
            }
        }
        std::vector<int> sortedDists = dists;
        std::nth_element(sortedDists.begin(), sortedDists.begin() + static_cast<ptrdiff_t>(sortedDists.size() / 2), sortedDists.end());
        const int inlierThresh = std::clamp(sortedDists[sortedDists.size() / 2] * 2 + 6, 12, 22);

        std::nth_element(ranges.begin(), ranges.begin() + static_cast<ptrdiff_t>(ranges.size() / 2), ranges.end());
        out.medianRingGrad = static_cast<float>(ranges[ranges.size() / 2]);
        out.texturedPixelRatio = static_cast<float>(texturedCnt) / static_cast<float>(samples.size());

        std::vector<const RingSample*> inliers;
        inliers.reserve(samples.size());
        for (size_t i = 0; i < samples.size(); ++i) {
            if (dists[i] <= inlierThresh) {
                inliers.push_back(&samples[i]);
            }
        }
        if (inliers.size() < 6) {
            inliers.clear();
            for (const auto& s : samples) inliers.push_back(&s);
        }

        double A[3][3]{};
        double rhs[3][3]{};
        for (const RingSample* s : inliers) {
            const double dx = static_cast<double>(s->x) - static_cast<double>(out.originX);
            const double dy = static_cast<double>(s->y) - static_cast<double>(out.originY);
            const double v[3] = {1.0, dx, dy};
            for (int r = 0; r < 3; ++r) {
                for (int c = 0; c < 3; ++c) A[r][c] += v[r] * v[c];
                for (int ch = 0; ch < 3; ++ch) rhs[ch][r] += v[r] * static_cast<double>(s->px[ch]);
            }
        }
        A[1][1] += 1e-2;
        A[2][2] += 1e-2;

        for (int ch = 0; ch < 3; ++ch) {
            double ACopy[3][3];
            double bCopy[3];
            double sol[3]{};
            std::memcpy(ACopy, A, sizeof(A));
            std::memcpy(bCopy, rhs[ch], sizeof(bCopy));
            if (solveLinear3x3Local(ACopy, bCopy, sol)) {
                out.c0[ch] = std::clamp(static_cast<float>(sol[0]), 0.0f, 255.0f);
                out.cx[ch] = std::clamp(static_cast<float>(sol[1]), -1.0f, 1.0f);
                out.cy[ch] = std::clamp(static_cast<float>(sol[2]), -1.0f, 1.0f);
            } else {
                out.c0[ch] = static_cast<float>(ch == 0 ? medB : (ch == 1 ? medG : medR));
                out.cx[ch] = 0.0f;
                out.cy[ch] = 0.0f;
            }
        }

        double sqSum = 0.0;
        for (const RingSample* s : inliers) {
            const cv::Vec3b pred = out.evalPlaneAt(static_cast<float>(s->x), static_cast<float>(s->y));
            const double db = static_cast<double>(s->px[0]) - static_cast<double>(pred[0]);
            const double dg = static_cast<double>(s->px[1]) - static_cast<double>(pred[1]);
            const double dr = static_cast<double>(s->px[2]) - static_cast<double>(pred[2]);
            sqSum += (db * db + dg * dg + dr * dr) / 3.0;
        }
        out.inlierStd = static_cast<float>(std::sqrt(sqSum / static_cast<double>((std::max<size_t>)(1, inliers.size()))));
        out.inlierRatio = static_cast<float>(inliers.size()) / static_cast<float>(samples.size());

        // 3. 四边背景一致性守卫：拦截横跨双色 UI 区块交界的选区，同时确认上下纯净背景锚定
        std::array<std::vector<const RingSample*>, 4> sideSamples;
        for (const auto& s : samples) {
            if (s.side >= 0 && s.side < 4) {
                sideSamples[static_cast<size_t>(s.side)].push_back(&s);
            }
        }
        bool hasCleanVerticalSideAnchor = false;
        for (int side = 0; side < 4; ++side) {
            const auto& vec = sideSamples[static_cast<size_t>(side)];
            if (vec.size() < 10) continue;

            std::unordered_map<uint32_t, int> sBuckets;
            for (const RingSample* s : vec) {
                ++sBuckets[quantizeBgrBucket16(s->px)];
            }
            uint32_t sBestKey = 0;
            int sBestCnt = 0;
            for (const auto& kv : sBuckets) {
                if (kv.second > sBestCnt) {
                    sBestCnt = kv.second;
                    sBestKey = kv.first;
                }
            }
            const int sPeakB = static_cast<int>((sBestKey >> 8) & 0xFu) * 16 + 8;
            const int sPeakG = static_cast<int>((sBestKey >> 4) & 0xFu) * 16 + 8;
            const int sPeakR = static_cast<int>(sBestKey & 0xFu) * 16 + 8;

            std::vector<uint8_t> sb, sg, sr;
            double sxSum = 0.0;
            double sySum = 0.0;
            for (const RingSample* s : vec) {
                if (chebyshevDist3(s->px, sPeakB, sPeakG, sPeakR) <= 22) {
                    sb.push_back(s->px[0]);
                    sg.push_back(s->px[1]);
                    sr.push_back(s->px[2]);
                    sxSum += static_cast<double>(s->x);
                    sySum += static_cast<double>(s->y);
                }
            }
            if (sb.size() < 6) continue;
            const size_t smid = sb.size() / 2;
            std::nth_element(sb.begin(), sb.begin() + static_cast<ptrdiff_t>(smid), sb.end());
            std::nth_element(sg.begin(), sg.begin() + static_cast<ptrdiff_t>(smid), sg.end());
            std::nth_element(sr.begin(), sr.begin() + static_cast<ptrdiff_t>(smid), sr.end());
            const float sidePurity = static_cast<float>(sb.size()) / static_cast<float>(vec.size());
            const cv::Vec3b sidePred = out.evalPlaneAt(
                static_cast<float>(sxSum / static_cast<double>(sb.size())),
                static_cast<float>(sySum / static_cast<double>(sb.size())));
            const int sideDelta = chebyshevDist3(sidePred, sb[smid], sg[smid], sr[smid]);
            if (sidePurity >= 0.52f && sideDelta > 16) {
                out.crossesDistinctRegionBoundary = true;
            }
            if ((side == 0 || side == 1) && sidePurity >= 0.60f && sideDelta <= 10) {
                hasCleanVerticalSideAnchor = true;
            }
        }

        // 4. MECE 场景路由判定：
        //    - CleanSolidOrGradient: 纯色或平滑线性渐变背景（含文档/聊天/IDE 单行文字中间消除）-> 精准平面填充，0 AI 鬼影；
        //    - SmoothOrStructuredUi: 跨双色 UI 边界或矢量纯块界面 -> 金字塔 Telea 保直边，0 AI 鬼影；
        //    - ComplexTexture: 真实自然照片/高频连续纹理 -> 0ms 金字塔 Telea + 后台 MI-GAN 精修与质量门禁。
        const bool isCleanPlane =
            !out.crossesDistinctRegionBoundary &&
            out.secondPeakRatio < 0.22f &&
            out.inlierStd <= 7.5f &&
            out.medianRingGrad <= 8.0f &&
            (out.inlierRatio >= 0.56f ||
             (out.inlierRatio >= 0.36f && out.inlierStd <= 4.5f && hasCleanVerticalSideAnchor));

        if (isCleanPlane) {
            out.sceneKind = InpaintSceneKind::CleanSolidOrGradient;
        } else if (out.medianRingGrad <= 4.0f && out.texturedPixelRatio < 0.32f) {
            out.sceneKind = InpaintSceneKind::SmoothOrStructuredUi;
        } else {
            out.sceneKind = InpaintSceneKind::ComplexTexture;
        }
    } catch (...) {
        out.sceneKind = InpaintSceneKind::ComplexTexture;
    }

    return out;
}

bool renderCleanPlaneInpaint(const cv::Mat& subBgr,
                             const cv::Mat& mask255,
                             const InpaintBackgroundAnalysis& analysis,
                             cv::Mat& outBgr) {
    if (subBgr.empty() || mask255.empty() || subBgr.size() != mask255.size() ||
        subBgr.type() != CV_8UC3 || mask255.type() != CV_8UC1) {
        return false;
    }

    outBgr = subBgr.clone();
    const int rows = subBgr.rows;
    const int cols = subBgr.cols;

    for (int y = 0; y < rows; ++y) {
        const uint8_t* mRow = mask255.ptr<uint8_t>(y);
        const uint8_t* mPrev = (y > 0) ? mask255.ptr<uint8_t>(y - 1) : nullptr;
        const uint8_t* mNext = (y + 1 < rows) ? mask255.ptr<uint8_t>(y + 1) : nullptr;
        const auto* origRow = subBgr.ptr<cv::Vec3b>(y);
        auto* dstRow = outBgr.ptr<cv::Vec3b>(y);

        for (int x = 0; x < cols; ++x) {
            if (mRow[x] == 0) continue;
            const cv::Vec3b planeColor = analysis.evalPlaneAt(static_cast<float>(x), static_cast<float>(y));
            const bool isOuterEdge =
                (x == 0 || mRow[x - 1] == 0) ||
                (x + 1 >= cols || mRow[x + 1] == 0) ||
                (!mPrev || mPrev[x] == 0) ||
                (!mNext || mNext[x] == 0);

            if (isOuterEdge && chebyshevDist3(origRow[x], planeColor[0], planeColor[1], planeColor[2]) <= 16) {
                dstRow[x][0] = static_cast<uint8_t>((static_cast<int>(planeColor[0]) + static_cast<int>(origRow[x][0]) + 1) >> 1);
                dstRow[x][1] = static_cast<uint8_t>((static_cast<int>(planeColor[1]) + static_cast<int>(origRow[x][1]) + 1) >> 1);
                dstRow[x][2] = static_cast<uint8_t>((static_cast<int>(planeColor[2]) + static_cast<int>(origRow[x][2]) + 1) >> 1);
            } else {
                dstRow[x] = planeColor;
            }
        }
    }
    return true;
}

void calibrateAiColorShift(const cv::Mat& originalBgr,
                           const cv::Mat& mask255,
                           cv::Mat& inOutRepairedBgr) noexcept {
    if (originalBgr.empty() || inOutRepairedBgr.empty() || mask255.empty() ||
        originalBgr.size() != inOutRepairedBgr.size() || originalBgr.size() != mask255.size() ||
        originalBgr.type() != CV_8UC3 || inOutRepairedBgr.type() != CV_8UC3 || mask255.type() != CV_8UC1) {
        return;
    }

    try {
        cv::Mat outerDilated;
        cv::Mat innerDilated;
        cv::dilate(mask255, outerDilated, cv::getStructuringElement(cv::MORPH_RECT, cv::Size(13, 13)));
        cv::dilate(mask255, innerDilated, cv::getStructuringElement(cv::MORPH_RECT, cv::Size(3, 3)));
        cv::Mat ringMask;
        cv::bitwise_not(innerDilated, ringMask);
        cv::bitwise_and(outerDilated, ringMask, ringMask);

        std::vector<int> dB, dG, dR;
        dB.reserve(512);
        dG.reserve(512);
        dR.reserve(512);
        const int step = (std::max)(1, static_cast<int>(std::sqrt(static_cast<double>((std::max)(1, cv::countNonZero(ringMask))) / 512.0)));
        for (int y = 0; y < originalBgr.rows; y += step) {
            const uint8_t* rRow = ringMask.ptr<uint8_t>(y);
            const auto* oRow = originalBgr.ptr<cv::Vec3b>(y);
            const auto* aRow = inOutRepairedBgr.ptr<cv::Vec3b>(y);
            for (int x = 0; x < originalBgr.cols; x += step) {
                if (rRow[x] == 0) continue;
                dB.push_back(static_cast<int>(oRow[x][0]) - static_cast<int>(aRow[x][0]));
                dG.push_back(static_cast<int>(oRow[x][1]) - static_cast<int>(aRow[x][1]));
                dR.push_back(static_cast<int>(oRow[x][2]) - static_cast<int>(aRow[x][2]));
            }
        }
        if (dB.size() < 16) return;

        const size_t mid = dB.size() / 2;
        std::nth_element(dB.begin(), dB.begin() + static_cast<ptrdiff_t>(mid), dB.end());
        std::nth_element(dG.begin(), dG.begin() + static_cast<ptrdiff_t>(mid), dG.end());
        std::nth_element(dR.begin(), dR.begin() + static_cast<ptrdiff_t>(mid), dR.end());
        const int shiftB = dB[mid];
        const int shiftG = dG[mid];
        const int shiftR = dR[mid];
        if (shiftB == 0 && shiftG == 0 && shiftR == 0) return;
        if (std::abs(shiftB) > 20 || std::abs(shiftG) > 20 || std::abs(shiftR) > 20) return;

        for (int y = 0; y < inOutRepairedBgr.rows; ++y) {
            const uint8_t* mRow = mask255.ptr<uint8_t>(y);
            auto* dstRow = inOutRepairedBgr.ptr<cv::Vec3b>(y);
            for (int x = 0; x < inOutRepairedBgr.cols; ++x) {
                if (mRow[x] == 0) continue;
                dstRow[x][0] = static_cast<uint8_t>(std::clamp(static_cast<int>(dstRow[x][0]) + shiftB, 0, 255));
                dstRow[x][1] = static_cast<uint8_t>(std::clamp(static_cast<int>(dstRow[x][1]) + shiftG, 0, 255));
                dstRow[x][2] = static_cast<uint8_t>(std::clamp(static_cast<int>(dstRow[x][2]) + shiftR, 0, 255));
            }
        }
    } catch (...) {
        // 色彩对齐为无害增益，异常时保持原样
    }
}

bool validateAiInpaintQuality(const cv::Mat& originalBgr,
                              const cv::Mat& aiRepairedBgr,
                              const cv::Mat& mask255) noexcept {
    if (originalBgr.empty() || aiRepairedBgr.empty() || mask255.empty() ||
        originalBgr.size() != aiRepairedBgr.size() || originalBgr.size() != mask255.size() ||
        originalBgr.type() != CV_8UC3 || aiRepairedBgr.type() != CV_8UC3 || mask255.type() != CV_8UC1) {
        return false;
    }

    try {
        cv::Mat origGray;
        cv::Mat aiGray;
        cv::cvtColor(originalBgr, origGray, cv::COLOR_BGR2GRAY);
        cv::cvtColor(aiRepairedBgr, aiGray, cv::COLOR_BGR2GRAY);

        // 1. 采集外围参考背景带（自动剔除顶部 15% 孤立高对比度文字边缘尖峰，还原真实背景纹理水平）
        cv::Mat outerDilated;
        cv::Mat innerDilated;
        cv::dilate(mask255, outerDilated, cv::getStructuringElement(cv::MORPH_RECT, cv::Size(21, 21)));
        cv::dilate(mask255, innerDilated, cv::getStructuringElement(cv::MORPH_RECT, cv::Size(3, 3)));
        cv::Mat ringMask;
        cv::bitwise_not(innerDilated, ringMask);
        cv::bitwise_and(outerDilated, ringMask, ringMask);

        const int ringPixels = cv::countNonZero(ringMask);
        if (ringPixels < 16) return true;

        std::vector<int> bgRanges;
        std::vector<uint8_t> bgB, bgG, bgR;
        bgRanges.reserve(512);
        bgB.reserve(512);
        bgG.reserve(512);
        bgR.reserve(512);

        const int ringStep = (std::max)(1, static_cast<int>(std::sqrt(static_cast<double>(ringPixels) / 512.0)));
        for (int y = 0; y < originalBgr.rows; y += ringStep) {
            const uint8_t* rRow = ringMask.ptr<uint8_t>(y);
            const auto* oRow = originalBgr.ptr<cv::Vec3b>(y);
            for (int x = 0; x < originalBgr.cols; x += ringStep) {
                if (rRow[x] == 0) continue;
                bgRanges.push_back(computeGray3x3Range(origGray, x, y));
                bgB.push_back(oRow[x][0]);
                bgG.push_back(oRow[x][1]);
                bgR.push_back(oRow[x][2]);
            }
        }
        if (bgRanges.size() < 16) return true;

        std::sort(bgRanges.begin(), bgRanges.end());
        const size_t trimCount = (std::max<size_t>)(1, (bgRanges.size() * 85) / 100);
        double bgRangeSum = 0.0;
        for (size_t i = 0; i < trimCount; ++i) {
            bgRangeSum += static_cast<double>(bgRanges[i]);
        }
        const double bgMeanRange = bgRangeSum / static_cast<double>(trimCount);

        // 2. 采集 AI 输出在 mask 核心区内部的高频纹理能量与色彩中心（收缩 2px 避免边缘衔接干扰）
        cv::Mat coreMask;
        cv::erode(mask255, coreMask, cv::getStructuringElement(cv::MORPH_RECT, cv::Size(5, 5)));
        if (cv::countNonZero(coreMask) < 16) {
            coreMask = mask255;
        }
        const int corePixels = cv::countNonZero(coreMask);
        if (corePixels < 8) return true;

        const int coreStep = (std::max)(1, static_cast<int>(std::sqrt(static_cast<double>(corePixels) / 512.0)));
        double aiRangeSum = 0.0;
        double aiBSum = 0.0, aiGSum = 0.0, aiRSum = 0.0;
        int aiCount = 0;
        int aiStrongEdgeCount = 0;
        for (int y = 0; y < aiRepairedBgr.rows; y += coreStep) {
            const uint8_t* cRow = coreMask.ptr<uint8_t>(y);
            const auto* aRow = aiRepairedBgr.ptr<cv::Vec3b>(y);
            for (int x = 0; x < aiRepairedBgr.cols; x += coreStep) {
                if (cRow[x] == 0) continue;
                const int lr = computeGray3x3Range(aiGray, x, y);
                aiRangeSum += static_cast<double>(lr);
                if (lr >= 48) {
                    ++aiStrongEdgeCount;
                }
                aiBSum += static_cast<double>(aRow[x][0]);
                aiGSum += static_cast<double>(aRow[x][1]);
                aiRSum += static_cast<double>(aRow[x][2]);
                ++aiCount;
            }
        }
        if (aiCount < 8) return true;

        const double aiMeanRange = aiRangeSum / static_cast<double>(aiCount);
        const double aiStrongEdgeRatio = static_cast<double>(aiStrongEdgeCount) / static_cast<double>(aiCount);

        // 拦截规则 1：平滑/低纹背景下 AI 凭空制造鬼影线条、网格或乱码假字
        if (bgMeanRange < 14.0 &&
            aiMeanRange > (bgMeanRange * 2.6 + 14.0) &&
            aiStrongEdgeRatio > 0.14) {
            LOG_DEBUG("InpaintQualityGate: rejected hallucinated high-freq artifacts (bgRange={:.1f}, aiRange={:.1f}, strongEdge={:.2f})",
                      bgMeanRange, aiMeanRange, aiStrongEdgeRatio);
            return false;
        }

        // 拦截规则 2：周边色彩分布收敛但 AI 输出发生剧烈全黑/全白/离谱色块崩溃
        const size_t bgMid = bgB.size() / 2;
        std::nth_element(bgB.begin(), bgB.begin() + static_cast<ptrdiff_t>(bgMid), bgB.end());
        std::nth_element(bgG.begin(), bgG.begin() + static_cast<ptrdiff_t>(bgMid), bgG.end());
        std::nth_element(bgR.begin(), bgR.begin() + static_cast<ptrdiff_t>(bgMid), bgR.end());
        const double medB = static_cast<double>(bgB[bgMid]);
        const double medG = static_cast<double>(bgG[bgMid]);
        const double medR = static_cast<double>(bgR[bgMid]);

        double varSum = 0.0;
        for (size_t i = 0; i < bgB.size(); ++i) {
            const double db = static_cast<double>(bgB[i]) - medB;
            const double dg = static_cast<double>(bgG[i]) - medG;
            const double dr = static_cast<double>(bgR[i]) - medR;
            varSum += (db * db + dg * dg + dr * dr) / 3.0;
        }
        const double bgColorStd = std::sqrt(varSum / static_cast<double>(bgB.size()));
        const double aiAvgB = aiBSum / static_cast<double>(aiCount);
        const double aiAvgG = aiGSum / static_cast<double>(aiCount);
        const double aiAvgR = aiRSum / static_cast<double>(aiCount);
        const double maxMeanShift = (std::max)({
            std::abs(aiAvgB - medB),
            std::abs(aiAvgG - medG),
            std::abs(aiAvgR - medR)
        });
        if (bgColorStd < 22.0 && maxMeanShift > 60.0) {
            LOG_DEBUG("InpaintQualityGate: rejected color collapse (bgStd={:.1f}, meanShift={:.1f})",
                      bgColorStd, maxMeanShift);
            return false;
        }

        return true;
    } catch (...) {
        return true;
    }
}

bool renderFastPyramidTelea(const cv::Mat& subBgr,
                            const cv::Mat& mask255,
                            int userStrength,
                            bool interactivePreview,
                            cv::Mat& outBgr) {
    if (subBgr.empty() || mask255.empty() || subBgr.size() != mask255.size() ||
        subBgr.type() != CV_8UC3 || mask255.type() != CV_8UC1) {
        return false;
    }

    const int safeStrength = std::clamp(userStrength, 1, 32);
    const int maxSideLimit = interactivePreview ? kPreviewMaxSide : kRefineMaxSide;
    const int maxMaskBudget = interactivePreview ? kPreviewMaxMaskPixels : kRefineMaxMaskPixels;

    // 将用户强度 (1..32) 映射到 OpenCV TELEA 数学最优半径区间 [2.5, 4.5]，彻底消除 O(R^2) 爆炸
    const double normStrength = std::clamp(static_cast<double>(safeStrength - 2) / 14.0, 0.0, 1.0);
    const double teleaRadius = interactivePreview
        ? 2.5
        : (2.5 + normStrength * 2.0);

    const int maxSide = (std::max)(subBgr.cols, subBgr.rows);
    double scale = 1.0;
    if (maxSide > maxSideLimit) {
        scale = static_cast<double>(maxSideLimit) / static_cast<double>(maxSide);
    }

    const int maskPixels = cv::countNonZero(mask255);
    if (maskPixels <= 0) {
        outBgr = subBgr.clone();
        return true;
    }
    if (maskPixels > maxMaskBudget) {
        const double areaScale = std::sqrt(static_cast<double>(maxMaskBudget) / static_cast<double>(maskPixels));
        scale = (std::min)(scale, areaScale);
    }
    scale = std::clamp(scale, 0.12, 1.0);

    cv::Mat rawRepaired;
    if (scale < 0.995) {
        const int workW = (std::max)(8, static_cast<int>(std::lround(subBgr.cols * scale)));
        const int workH = (std::max)(8, static_cast<int>(std::lround(subBgr.rows * scale)));
        cv::Mat smallBgr;
        cv::Mat smallMask;
        cv::resize(subBgr, smallBgr, cv::Size(workW, workH), 0.0, 0.0, cv::INTER_AREA);
        cv::resize(mask255, smallMask, cv::Size(workW, workH), 0.0, 0.0, cv::INTER_NEAREST);
        cv::threshold(smallMask, smallMask, 127, 255, cv::THRESH_BINARY);

        // 下采样后确保掩码非空并做 1px 轻度膨胀，避免上采样边界把被擦物体边缘颜色吸进来
        if (cv::countNonZero(smallMask) > 0) {
            cv::Mat kernel = cv::getStructuringElement(cv::MORPH_ELLIPSE, cv::Size(3, 3));
            cv::Mat dilatedMask;
            cv::dilate(smallMask, dilatedMask, kernel);
            // 仅在膨胀后仍保留四周已知上下文像素时采用膨胀掩码
            if (cv::countNonZero(dilatedMask) < workW * workH - (std::max)(4, (workW + workH) / 4)) {
                smallMask = std::move(dilatedMask);
            }
            cv::Mat smallOut;
            cv::inpaint(smallBgr, smallMask, smallOut, teleaRadius, cv::INPAINT_TELEA);
            cv::resize(smallOut, rawRepaired, subBgr.size(), 0.0, 0.0,
                       interactivePreview ? cv::INTER_LINEAR : cv::INTER_CUBIC);
        } else {
            rawRepaired = subBgr.clone();
        }
    } else {
        cv::inpaint(subBgr, mask255, rawRepaired, teleaRadius, cv::INPAINT_TELEA);
    }

    if (rawRepaired.empty()) {
        return false;
    }

    const int featherPx = interactivePreview ? 0 : std::clamp(2 + (safeStrength >= 10 ? 1 : 0), 2, 3);
    blendInpaintResultFeathered(subBgr, rawRepaired, mask255, featherPx, outBgr);
    return !outBgr.empty();
}

// ─────────────────────────────────────────────────────────────────────────────
// InpaintAsyncRefiner 实现
// ─────────────────────────────────────────────────────────────────────────────

InpaintAsyncRefiner& InpaintAsyncRefiner::instance() {
    static InpaintAsyncRefiner inst;
    static std::once_flag s_initBudgetOnce;
    std::call_once(s_initBudgetOnce, [&]() {
        const auto& budgets = tools3000::core::currentAdaptiveResourceBudgets();
        inst.configureMemoryBudget(budgets.inpaintCacheMaxBytes, budgets.inpaintCacheMaxEntries);
    });
    return inst;
}

InpaintAsyncRefiner::~InpaintAsyncRefiner() {
    {
        std::lock_guard<std::mutex> lock(m_mutex);
        m_stop = true;
        m_queue.clear();
        m_queuedOrRunningKeys.clear();
        m_warmupQueued = false;
    }
    m_cv.notify_all();
    m_doneCv.notify_all();
    if (m_worker.joinable()) {
        m_worker.join();
    }
}

void InpaintAsyncRefiner::configureMemoryBudget(size_t maxBytes, size_t maxEntries) noexcept {
    std::lock_guard<std::mutex> lock(m_mutex);
    m_maxCacheBytes = (std::max)(static_cast<size_t>(2ULL * 1024ULL * 1024ULL), maxBytes);
    m_maxCacheEntries = (std::max)(static_cast<size_t>(4), maxEntries);
    evictCacheLocked();
}

bool InpaintAsyncRefiner::isAiRefinementAvailable() const noexcept {
    {
        std::lock_guard<std::mutex> lock(m_mutex);
        if (m_testInferenceFn) {
            return m_testForceAvailable;
        }
    }

    const uint64_t now = GetTickCount64();
    const uint64_t last = m_modelCheckTickMs.load(std::memory_order_acquire);
    if (last != 0 && (now - last) < kModelStatusCacheTtlMs) {
        return m_cachedModelInstalled.load(std::memory_order_acquire);
    }

    const bool installed = AiInpaintEngine::instance().isModelInstalled();
    m_cachedModelInstalled.store(installed, std::memory_order_release);
    m_modelCheckTickMs.store(now == 0 ? 1ULL : now, std::memory_order_release);
    return installed;
}

void InpaintAsyncRefiner::invalidateModelStatusCache() noexcept {
    m_modelCheckTickMs.store(0, std::memory_order_release);
}

void InpaintAsyncRefiner::warmupModelAsync() {
    if (!isAiRefinementAvailable()) {
        return;
    }
    if (AiInpaintEngine::instance().isSessionLoaded()) {
        return;
    }

    std::lock_guard<std::mutex> lock(m_mutex);
    if (m_stop || m_warmupQueued || m_testInferenceFn) {
        return;
    }
    ensureWorkerStartedLocked();
    m_warmupQueued = true;
    PendingTask task;
    task.epoch = m_sessionEpoch;
    task.isWarmupOnly = true;
    m_queue.push_front(std::move(task));
    m_cv.notify_one();
}

bool InpaintAsyncRefiner::tryGetAiRefinedPatch(const InpaintCacheKey& key, cv::Mat& outContextBgr) {
    std::lock_guard<std::mutex> lock(m_mutex);
    auto it = m_lruMap.find(key);
    if (it == m_lruMap.end()) {
        return false;
    }
    m_lruList.splice(m_lruList.begin(), m_lruList, it->second);
    outContextBgr = it->second->repairedContextBgr;
    return !outContextBgr.empty();
}

bool InpaintAsyncRefiner::requestAsyncAiRefine(const InpaintCacheKey& key,
                                               const cv::Mat& contextBgr,
                                               const cv::Mat& eraseMask255,
                                               std::function<void()> onReady) {
    if (contextBgr.empty() || eraseMask255.empty() || contextBgr.size() != eraseMask255.size() ||
        contextBgr.type() != CV_8UC3 || eraseMask255.type() != CV_8UC1) {
        return false;
    }
    if (!isAiRefinementAvailable()) {
        return false;
    }

    std::lock_guard<std::mutex> lock(m_mutex);
    if (m_stop) {
        return false;
    }
    if (m_lruMap.find(key) != m_lruMap.end()) {
        return true;
    }
    if (m_rejectedKeys.find(key) != m_rejectedKeys.end()) {
        return false;
    }
    if (m_queuedOrRunningKeys.find(key) != m_queuedOrRunningKeys.end()) {
        return true;
    }

    ensureWorkerStartedLocked();

    // 队列封顶保护：保留最新 kMaxPendingQueueDepth 项，防连续画框时积压过期任务占用内存
    while (m_queue.size() >= kMaxPendingQueueDepth) {
        auto it = m_queue.begin();
        while (it != m_queue.end() && it->isWarmupOnly) {
            ++it;
        }
        if (it == m_queue.end()) break;
        m_queuedOrRunningKeys.erase(it->key);
        m_queue.erase(it);
    }

    PendingTask task;
    task.epoch = m_sessionEpoch;
    task.key = key;
    task.contextBgr = contextBgr.clone();
    task.eraseMask255 = eraseMask255.clone();
    task.onReady = std::move(onReady);
    task.isWarmupOnly = false;

    m_queuedOrRunningKeys.insert(key);
    m_queue.push_back(std::move(task));
    m_cv.notify_one();
    return true;
}

bool InpaintAsyncRefiner::waitForPendingAi(uint32_t timeoutMs) {
    std::unique_lock<std::mutex> lock(m_mutex);
    if (m_queue.empty() && m_inFlightCount == 0) {
        return false;
    }
    const uint64_t beforeCompleted = m_completedCount;
    const auto deadline = std::chrono::steady_clock::now() + std::chrono::milliseconds(timeoutMs);
    m_doneCv.wait_until(lock, deadline, [this]() {
        return m_stop || (m_queue.empty() && m_inFlightCount == 0);
    });
    return m_completedCount > beforeCompleted;
}

bool InpaintAsyncRefiner::hasPendingTasks() const noexcept {
    std::lock_guard<std::mutex> lock(m_mutex);
    return !m_queue.empty() || m_inFlightCount > 0;
}

void InpaintAsyncRefiner::invalidateSessionAndClearCache() {
    std::lock_guard<std::mutex> lock(m_mutex);
    ++m_sessionEpoch;
    m_queue.clear();
    m_queuedOrRunningKeys.clear();
    m_rejectedKeys.clear();
    m_warmupQueued = false;
    m_lruMap.clear();
    m_lruList.clear();
    m_currentCacheBytes = 0;
}

void InpaintAsyncRefiner::clearCache() {
    std::lock_guard<std::mutex> lock(m_mutex);
    m_rejectedKeys.clear();
    m_lruMap.clear();
    m_lruList.clear();
    m_currentCacheBytes = 0;
}

size_t InpaintAsyncRefiner::cachedBytes() const noexcept {
    std::lock_guard<std::mutex> lock(m_mutex);
    return m_currentCacheBytes;
}

size_t InpaintAsyncRefiner::cachedEntries() const noexcept {
    std::lock_guard<std::mutex> lock(m_mutex);
    return m_lruList.size();
}

void InpaintAsyncRefiner::setTestBackendOverride(InferenceFn fn, bool forceAvailable) {
    std::lock_guard<std::mutex> lock(m_mutex);
    m_testInferenceFn = std::move(fn);
    m_testForceAvailable = forceAvailable;
    ++m_sessionEpoch;
    m_queue.clear();
    m_queuedOrRunningKeys.clear();
    m_rejectedKeys.clear();
    m_warmupQueued = false;
    m_lruMap.clear();
    m_lruList.clear();
    m_currentCacheBytes = 0;
}

void InpaintAsyncRefiner::ensureWorkerStartedLocked() {
    if (m_workerStarted) return;
    m_workerStarted = true;
    m_worker = std::thread([this]() { workerLoop(); });
}

void InpaintAsyncRefiner::workerLoop() {
    while (true) {
        PendingTask task;
        InferenceFn customFn;
        {
            std::unique_lock<std::mutex> lock(m_mutex);
            m_cv.wait(lock, [this]() { return m_stop || !m_queue.empty(); });
            if (m_stop) {
                return;
            }
            task = std::move(m_queue.front());
            m_queue.pop_front();
            if (task.isWarmupOnly) {
                m_warmupQueued = false;
            }
            customFn = m_testInferenceFn;
            ++m_inFlightCount;
        }

        bool producedNewResult = false;
        std::function<void()> readyCallback;

        if (task.isWarmupOnly) {
            if (!customFn) {
                AiInpaintEngine::instance().warmupSession();
            }
        } else {
            const auto t0 = std::chrono::steady_clock::now();
            cv::Mat repairedRaw;
            bool ok = false;
            if (customFn) {
                ok = customFn(task.contextBgr, task.eraseMask255, repairedRaw);
            } else {
                const cv::Rect fullCtx(0, 0, task.contextBgr.cols, task.contextBgr.rows);
                ok = AiInpaintEngine::instance().inpaintRegion(
                    task.contextBgr, fullCtx, task.eraseMask255, repairedRaw);
            }

            if (ok && !repairedRaw.empty() && repairedRaw.size() == task.contextBgr.size()) {
                calibrateAiColorShift(task.contextBgr, task.eraseMask255, repairedRaw);
                const bool qualityOk = validateAiInpaintQuality(
                    task.contextBgr, repairedRaw, task.eraseMask255);
                const double elapsedMs = std::chrono::duration<double, std::milli>(
                    std::chrono::steady_clock::now() - t0).count();
                if (qualityOk) {
                    cv::Mat feathered;
                    blendInpaintResultFeathered(task.contextBgr, repairedRaw, task.eraseMask255, 3, feathered);
                    LOG_DEBUG("InpaintAsyncRefiner: AI refinement completed {}x{} in {:.1f}ms",
                              task.contextBgr.cols, task.contextBgr.rows, elapsedMs);

                    std::lock_guard<std::mutex> lock(m_mutex);
                    if (!m_stop && task.epoch == m_sessionEpoch) {
                        putCacheLocked(task.key, std::move(feathered));
                        ++m_completedCount;
                        producedNewResult = true;
                        readyCallback = std::move(task.onReady);
                    }
                } else {
                    LOG_DEBUG("InpaintAsyncRefiner: AI output rejected by anti-hallucination gate ({}x{}, {:.1f}ms), keeping tier-1 clean result",
                              task.contextBgr.cols, task.contextBgr.rows, elapsedMs);
                    std::lock_guard<std::mutex> lock(m_mutex);
                    if (!m_stop && task.epoch == m_sessionEpoch) {
                        if (m_rejectedKeys.size() >= kMaxRejectedKeys) {
                            m_rejectedKeys.clear();
                        }
                        m_rejectedKeys.insert(task.key);
                    }
                }
            }
        }

        if (!task.isWarmupOnly) {
            std::lock_guard<std::mutex> lock(m_mutex);
            m_queuedOrRunningKeys.erase(task.key);
        }

        if (producedNewResult && readyCallback) {
            try {
                readyCallback();
            } catch (...) {
                // 吞掉异步回调异常，避免影响后台工作线程稳定性
            }
        }

        {
            std::lock_guard<std::mutex> lock(m_mutex);
            if (m_inFlightCount > 0) {
                --m_inFlightCount;
            }
            if (m_queue.empty() && m_inFlightCount == 0) {
                m_doneCv.notify_all();
            }
        }
    }
}

void InpaintAsyncRefiner::putCacheLocked(const InpaintCacheKey& key, cv::Mat repairedBgr) {
    if (repairedBgr.empty()) return;
    const size_t bytes = repairedBgr.total() * repairedBgr.elemSize();
    auto it = m_lruMap.find(key);
    if (it != m_lruMap.end()) {
        m_currentCacheBytes -= it->second->bytes;
        it->second->repairedContextBgr = std::move(repairedBgr);
        it->second->bytes = bytes;
        m_currentCacheBytes += bytes;
        m_lruList.splice(m_lruList.begin(), m_lruList, it->second);
    } else {
        m_lruList.push_front(CacheNode{key, std::move(repairedBgr), bytes});
        m_lruMap[key] = m_lruList.begin();
        m_currentCacheBytes += bytes;
    }
    evictCacheLocked();
}

void InpaintAsyncRefiner::evictCacheLocked() {
    while (m_lruList.size() > 1 &&
           (m_lruList.size() > m_maxCacheEntries || m_currentCacheBytes > m_maxCacheBytes)) {
        const auto& tail = m_lruList.back();
        m_currentCacheBytes -= tail.bytes;
        m_lruMap.erase(tail.key);
        m_lruList.pop_back();
    }
}

}  // namespace tools3000::capture

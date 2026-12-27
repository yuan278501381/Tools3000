#pragma once
// ─────────────────────────────────────────────────────────────────────────────
// PinFoldSaliency.h — 贴图折叠内容感知智能显著性取景算法（零额外 AI 模型，< 1ms）
//
// 解决 Issue #471：
//   1. 模式 "full"：始终取 100% 完整原图（零裁切），搭配等比自适应卡片展示；
//   2. 模式 "corner"：100% 透传 #368 经典的 56x56 局部一角取景；
//   3. 模式 "smart"（默认）：
//      - 文本卡片：跳过外圈留白内边距，突出顶部标题/首行正文；
//      - 常规纵横比（aspect <= 2.2 且 1/aspect <= 2.2）：
//        * 仅当四周为大片纯色/透明留白且有效前景面积 < 52% 时，柔和收紧至前景包围盒 + 15% 呼吸边距；
//        * 常规照片/窗口界面直接 100% 展示完整原图（反过度裁切护栏，零裁边！）；
//      - 极端长图（imgH/imgW > 2.2）或极端宽条（imgW/imgH > 2.2）：
//        * 锁死完整短边，在 <= 96px 降采样图上融合四边中位色差 + Sobel 梯度能量 + 饱和度/暖肤色权重
//          （长图附温和上三分线肖像先验），借助 O(1) cv::integral 滑窗秒定位最显著内容带。
// ─────────────────────────────────────────────────────────────────────────────

#include "capture/pin/PinFoldThumbnailPolicy.h"

#include <opencv2/core.hpp>
#include <opencv2/imgproc.hpp>

#include <algorithm>
#include <cmath>
#include <cstdint>
#include <vector>

namespace tools3000::capture {

struct PinFoldSaliencyOptions {
    PinFoldThumbnailMode mode = PinFoldThumbnailMode::Smart;
    float displayScale = 1.0f;
    int thumbPx = 56;
    const POINT* triggerClientPt = nullptr;
    bool isTextCard = false;
    const PinFoldRectI* nonTransparentBounds = nullptr;
};

struct PinFoldSaliencyResult {
    PinFoldCropPlan plan{};
    bool usedSaliencyBand = false;
    bool tightenedUniformMargins = false;
};

namespace pin_fold_saliency_detail {

inline uint8_t medianChannelValue(std::vector<uint8_t>& values) noexcept {
    if (values.empty()) return 0;
    const size_t mid = values.size() / 2;
    std::nth_element(values.begin(), values.begin() + static_cast<std::ptrdiff_t>(mid), values.end());
    return values[mid];
}

struct BorderBackgroundModel {
    uint8_t b = 0;
    uint8_t g = 0;
    uint8_t r = 0;
    bool mostlyTransparent = false;
    float uniformBorderRatio = 0.0f;
};

inline BorderBackgroundModel analyzeFourEdgeBackground(
    const cv::Mat& smallBgr,
    const cv::Mat& smallAlpha) {
    BorderBackgroundModel model{};
    const int rows = smallBgr.rows;
    const int cols = smallBgr.cols;
    if (rows <= 0 || cols <= 0) return model;

    const bool hasAlpha = !smallAlpha.empty();
    std::vector<uint8_t> bs;
    std::vector<uint8_t> gs;
    std::vector<uint8_t> rs;
    const size_t approxBorder = static_cast<size_t>(2 * (rows + cols));
    bs.reserve(approxBorder);
    gs.reserve(approxBorder);
    rs.reserve(approxBorder);

    int totalBorder = 0;
    int transparentBorder = 0;

    auto samplePixel = [&](int r, int c) {
        ++totalBorder;
        if (hasAlpha && smallAlpha.at<uint8_t>(r, c) < 16) {
            ++transparentBorder;
            return;
        }
        const cv::Vec3b& px = smallBgr.at<cv::Vec3b>(r, c);
        bs.push_back(px[0]);
        gs.push_back(px[1]);
        rs.push_back(px[2]);
    };

    for (int c = 0; c < cols; ++c) {
        samplePixel(0, c);
        if (rows > 1) samplePixel(rows - 1, c);
    }
    for (int r = 1; r < rows - 1; ++r) {
        samplePixel(r, 0);
        if (cols > 1) samplePixel(r, cols - 1);
    }

    if (totalBorder <= 0) return model;
    if (hasAlpha && transparentBorder * 100 >= totalBorder * 65) {
        model.mostlyTransparent = true;
        model.uniformBorderRatio = static_cast<float>(transparentBorder) / static_cast<float>(totalBorder);
    }
    if (!bs.empty()) {
        model.b = medianChannelValue(bs);
        model.g = medianChannelValue(gs);
        model.r = medianChannelValue(rs);
    }

    if (!model.mostlyTransparent) {
        int uniformCount = 0;
        auto checkUniform = [&](int r, int c) {
            if (hasAlpha && smallAlpha.at<uint8_t>(r, c) < 16) {
                ++uniformCount;
                return;
            }
            const cv::Vec3b& px = smallBgr.at<cv::Vec3b>(r, c);
            const int l1 = std::abs(static_cast<int>(px[0]) - static_cast<int>(model.b))
                         + std::abs(static_cast<int>(px[1]) - static_cast<int>(model.g))
                         + std::abs(static_cast<int>(px[2]) - static_cast<int>(model.r));
            if (l1 <= 36) {
                ++uniformCount;
            }
        };
        for (int c = 0; c < cols; ++c) {
            checkUniform(0, c);
            if (rows > 1) checkUniform(rows - 1, c);
        }
        for (int r = 1; r < rows - 1; ++r) {
            checkUniform(r, 0);
            if (cols > 1) checkUniform(r, cols - 1);
        }
        model.uniformBorderRatio = static_cast<float>(uniformCount) / static_cast<float>(totalBorder);
    }

    return model;
}

inline void buildSmallBgrAndAlpha(
    const cv::Mat& src,
    int smallW,
    int smallH,
    cv::Mat& outBgr,
    cv::Mat& outAlpha) {
    cv::Mat resized;
    if (src.cols != smallW || src.rows != smallH) {
        cv::resize(src, resized, cv::Size(smallW, smallH), 0.0, 0.0, cv::INTER_AREA);
    } else {
        resized = src;
    }

    if (resized.channels() == 4) {
        std::vector<cv::Mat> ch(4);
        cv::split(resized, ch);
        cv::merge(std::vector<cv::Mat>{ch[0], ch[1], ch[2]}, outBgr);
        outAlpha = ch[3];
    } else if (resized.channels() == 3) {
        outBgr = resized;
        outAlpha.release();
    } else if (resized.channels() == 1) {
        cv::cvtColor(resized, outBgr, cv::COLOR_GRAY2BGR);
        outAlpha.release();
    }
}

inline void computeSaliencyAndGradient(
    const cv::Mat& smallBgr,
    const cv::Mat& smallAlpha,
    const BorderBackgroundModel& bg,
    cv::Mat& outSal32f,
    cv::Mat& outGradMag32f) {
    const int rows = smallBgr.rows;
    const int cols = smallBgr.cols;
    const bool hasAlpha = !smallAlpha.empty();

    cv::Mat gray8u;
    cv::cvtColor(smallBgr, gray8u, cv::COLOR_BGR2GRAY);
    if (hasAlpha && bg.mostlyTransparent) {
        // 透明底图叠加 alpha 亮度，确保半透明前景边缘在梯度图上同样清晰可见
        for (int r = 0; r < rows; ++r) {
            uint8_t* gRow = gray8u.ptr<uint8_t>(r);
            const uint8_t* aRow = smallAlpha.ptr<uint8_t>(r);
            for (int c = 0; c < cols; ++c) {
                gRow[c] = static_cast<uint8_t>((static_cast<int>(gRow[c]) * static_cast<int>(aRow[c])) / 255);
            }
        }
    }

    cv::Mat gx, gy;
    cv::Sobel(gray8u, gx, CV_32F, 1, 0, 3);
    cv::Sobel(gray8u, gy, CV_32F, 0, 1, 3);
    cv::magnitude(gx, gy, outGradMag32f);

    outSal32f.create(rows, cols, CV_32FC1);
    for (int r = 0; r < rows; ++r) {
        const auto* bgrRow = smallBgr.ptr<cv::Vec3b>(r);
        const uint8_t* aRow = hasAlpha ? smallAlpha.ptr<uint8_t>(r) : nullptr;
        const float* gradRow = outGradMag32f.ptr<float>(r);
        float* salRow = outSal32f.ptr<float>(r);

        for (int c = 0; c < cols; ++c) {
            const uint8_t alpha = aRow ? aRow[c] : 255u;
            if (hasAlpha && alpha < 16u) {
                salRow[c] = 0.0f;
                continue;
            }
            const int b = bgrRow[c][0];
            const int g = bgrRow[c][1];
            const int rCh = bgrRow[c][2];

            // (a) 四边中位背景色差
            float colorDist = static_cast<float>(
                std::abs(b - static_cast<int>(bg.b)) +
                std::abs(g - static_cast<int>(bg.g)) +
                std::abs(rCh - static_cast<int>(bg.r))) / (3.0f * 255.0f);
            if (bg.mostlyTransparent) {
                colorDist = (std::max)(colorDist, static_cast<float>(alpha) / 255.0f);
            }

            // (b) Sobel 梯度能量（固定物理归一化尺度，避免在纯色微噪图上误放大底噪）
            const float gradEnergy = (std::min)(1.0f, gradRow[c] / 180.0f);

            // (c) 饱和度与温和暖肤色权重
            const int cMax = (std::max)({rCh, g, b});
            const int cMin = (std::min)({rCh, g, b});
            const float sat = (cMax > 0) ? (static_cast<float>(cMax - cMin) / static_cast<float>(cMax)) : 0.0f;
            const bool warmSkin =
                (rCh > 95 && g > 40 && b > 20 &&
                 (cMax - cMin) > 15 && std::abs(rCh - g) > 15 &&
                 rCh > g && rCh > b);
            const float satSkin = (std::min)(1.0f, sat * 0.65f + (warmSkin ? 0.35f : 0.0f));

            salRow[c] = 0.45f * colorDist + 0.40f * gradEnergy + 0.15f * satSkin;
        }
    }
}

}  // namespace pin_fold_saliency_detail

/// 内容感知贴图折叠缩略图取景主入口（< 1ms，纯 CPU 轻量 OpenCV 运算，零外部模型依赖）
inline PinFoldSaliencyResult computeSmartFoldCropPlan(
    const cv::Mat& src,
    const PinFoldSaliencyOptions& opts) {
    PinFoldSaliencyResult out{};
    if (src.empty() || src.cols <= 0 || src.rows <= 0) {
        return out;
    }

    const int imgW = src.cols;
    const int imgH = src.rows;
    const int safeThumbPx = (std::max)(36, opts.thumbPx);

    // 1. Corner 模式：100% 透传 #368 局部一角纯策略
    if (opts.mode == PinFoldThumbnailMode::Corner) {
        out.plan = PinFoldThumbnailPolicy::computeSourceCropPlan(
            imgW, imgH, opts.displayScale, safeThumbPx,
            opts.triggerClientPt, opts.isTextCard, opts.nonTransparentBounds);
        return out;
    }

    // 2. Full 模式：始终完整原图（零裁切）
    if (opts.mode == PinFoldThumbnailMode::Full) {
        out.plan.srcRect = PinFoldRectI{0, 0, imgW, imgH};
        out.plan.containFit = true;
        out.plan.centeredFit = (imgW <= safeThumbPx && imgH <= safeThumbPx);
        return out;
    }

    // 3. Smart 模式（默认）
    if (imgW <= 48 && imgH <= 48) {
        out.plan.srcRect = PinFoldRectI{0, 0, imgW, imgH};
        out.plan.containFit = true;
        out.plan.centeredFit = true;
        return out;
    }

    const float aspect = static_cast<float>(imgW) / static_cast<float>(imgH);
    const float invAspect = static_cast<float>(imgH) / static_cast<float>(imgW);

    // 3a. 文本微晶卡片：跳过四周卡片留白内边距，清晰呈现顶部标题与首屏正文
    if (opts.isTextCard) {
        const int padX = (imgW > 64) ? (std::min)(14, imgW / 12) : 0;
        const int padY = (imgH > 64) ? (std::min)(10, imgH / 12) : 0;
        const int innerW = (std::max)(1, imgW - padX * 2);
        const int innerH = (std::max)(1, imgH - padY * 2);
        if (invAspect > PinFoldThumbnailPolicy::kExtremeAspectRatioThreshold) {
            const int cropH = std::clamp(
                static_cast<int>(std::lround(static_cast<double>(innerW) * PinFoldThumbnailPolicy::kExtremeBandAspectFactor)),
                1, innerH);
            out.plan.srcRect = PinFoldRectI{padX, padY, innerW, cropH};
        } else {
            out.plan.srcRect = PinFoldRectI{padX, padY, innerW, innerH};
        }
        out.plan.containFit = true;
        out.plan.centeredFit = false;
        return out;
    }

    // 构造 <= 96px 轻量分析缓冲
    const int maxDim = (std::max)(imgW, imgH);
    const double dsRatio = (maxDim > PinFoldThumbnailPolicy::kSaliencyAnalysisMaxDimPx)
        ? (static_cast<double>(PinFoldThumbnailPolicy::kSaliencyAnalysisMaxDimPx) / static_cast<double>(maxDim))
        : 1.0;
    const int smallW = std::clamp(static_cast<int>(std::lround(static_cast<double>(imgW) * dsRatio)), 4, PinFoldThumbnailPolicy::kSaliencyAnalysisMaxDimPx);
    const int smallH = std::clamp(static_cast<int>(std::lround(static_cast<double>(imgH) * dsRatio)), 4, PinFoldThumbnailPolicy::kSaliencyAnalysisMaxDimPx);

    cv::Mat smallBgr;
    cv::Mat smallAlpha;
    pin_fold_saliency_detail::buildSmallBgrAndAlpha(src, smallW, smallH, smallBgr, smallAlpha);
    if (smallBgr.empty()) {
        out.plan.srcRect = PinFoldRectI{0, 0, imgW, imgH};
        out.plan.containFit = true;
        return out;
    }

    const auto bg = pin_fold_saliency_detail::analyzeFourEdgeBackground(smallBgr, smallAlpha);
    cv::Mat sal32f;
    cv::Mat gradMag32f;
    pin_fold_saliency_detail::computeSaliencyAndGradient(smallBgr, smallAlpha, bg, sal32f, gradMag32f);

    // 3b. 极端纵长图（如滚动长截图 / 竖版海报，imgH / imgW > 2.2）
    if (invAspect > PinFoldThumbnailPolicy::kExtremeAspectRatioThreshold) {
        const int cropW = imgW;
        const int cropH = std::clamp(
            static_cast<int>(std::lround(static_cast<double>(imgW) * PinFoldThumbnailPolicy::kExtremeBandAspectFactor)),
            1, imgH);

        // 施加温和上三分线肖像先验（乘法加权：空白纯色区保持 0，绝不伪造假显著性）
        cv::Mat weightedSal(smallH, smallW, CV_32FC1);
        for (int r = 0; r < smallH; ++r) {
            const float yNorm = (static_cast<float>(r) + 0.5f) / static_cast<float>(smallH);
            const float dy = (yNorm - 0.30f) / 0.25f;
            const float prior = 1.0f + 0.14f * std::exp(-dy * dy);
            const float* srcRow = sal32f.ptr<float>(r);
            float* dstRow = weightedSal.ptr<float>(r);
            for (int c = 0; c < smallW; ++c) {
                dstRow[c] = srcRow[c] * prior;
            }
        }

        cv::Mat integralSal;
        cv::integral(weightedSal, integralSal, CV_64F);
        const int winH = std::clamp(
            static_cast<int>(std::lround(static_cast<double>(cropH) * static_cast<double>(smallH) / static_cast<double>(imgH))),
            1, smallH);

        int bestR0 = 0;
        double bestScore = -1.0;
        for (int r0 = 0; r0 <= smallH - winH; ++r0) {
            const double bandSum =
                integralSal.at<double>(r0 + winH, smallW) - integralSal.at<double>(r0, smallW);
            if (bandSum > bestScore) {
                bestScore = bandSum;
                bestR0 = r0;
            }
        }
        if (bestScore <= 1e-6) {
            bestR0 = 0;
        }

        const int srcY = std::clamp(
            static_cast<int>(std::lround(static_cast<double>(bestR0) * static_cast<double>(imgH) / static_cast<double>(smallH))),
            0, (std::max)(0, imgH - cropH));
        out.plan.srcRect = PinFoldRectI{0, srcY, cropW, cropH};
        out.plan.containFit = true;
        out.usedSaliencyBand = true;
        return out;
    }

    // 3c. 极端宽条图（如横向工具栏 / 横幅，imgW / imgH > 2.2）
    if (aspect > PinFoldThumbnailPolicy::kExtremeAspectRatioThreshold) {
        const int cropH = imgH;
        const int cropW = std::clamp(
            static_cast<int>(std::lround(static_cast<double>(imgH) * PinFoldThumbnailPolicy::kExtremeBandAspectFactor)),
            1, imgW);

        cv::Mat integralSal;
        cv::integral(sal32f, integralSal, CV_64F);
        const int winW = std::clamp(
            static_cast<int>(std::lround(static_cast<double>(cropW) * static_cast<double>(smallW) / static_cast<double>(imgW))),
            1, smallW);

        int bestC0 = 0;
        double bestScore = -1.0;
        for (int c0 = 0; c0 <= smallW - winW; ++c0) {
            const double bandSum =
                integralSal.at<double>(smallH, c0 + winW) - integralSal.at<double>(smallH, c0);
            if (bandSum > bestScore) {
                bestScore = bandSum;
                bestC0 = c0;
            }
        }
        if (bestScore <= 1e-6) {
            bestC0 = 0;
        }

        const int srcX = std::clamp(
            static_cast<int>(std::lround(static_cast<double>(bestC0) * static_cast<double>(imgW) / static_cast<double>(smallW))),
            0, (std::max)(0, imgW - cropW));
        out.plan.srcRect = PinFoldRectI{srcX, 0, cropW, cropH};
        out.plan.containFit = true;
        out.usedSaliencyBand = true;
        return out;
    }

    // 3d. 常规纵横比（<= 2.2）：反过度裁切护栏
    //     仅当四边存在大片均匀纯色/透明留白且有效前景面积 < 52% 时才平滑收紧（+15% 呼吸边距）；
    //     其余常规照片或界面截图 100% 完整展示零裁切！
    const bool hasAlpha = !smallAlpha.empty();
    if (bg.mostlyTransparent || bg.uniformBorderRatio >= 0.80f) {
        cv::Mat fgMask(smallH, smallW, CV_8UC1, cv::Scalar(0));
        for (int r = 0; r < smallH; ++r) {
            const auto* bgrRow = smallBgr.ptr<cv::Vec3b>(r);
            const uint8_t* aRow = hasAlpha ? smallAlpha.ptr<uint8_t>(r) : nullptr;
            const float* gradRow = gradMag32f.ptr<float>(r);
            uint8_t* maskRow = fgMask.ptr<uint8_t>(r);
            for (int c = 0; c < smallW; ++c) {
                if (bg.mostlyTransparent) {
                    if (aRow && aRow[c] >= 16u) {
                        maskRow[c] = 1u;
                    }
                } else {
                    if (aRow && aRow[c] < 16u) continue;
                    const int l1 = std::abs(static_cast<int>(bgrRow[c][0]) - static_cast<int>(bg.b))
                                 + std::abs(static_cast<int>(bgrRow[c][1]) - static_cast<int>(bg.g))
                                 + std::abs(static_cast<int>(bgrRow[c][2]) - static_cast<int>(bg.r));
                    if (l1 > 42 || gradRow[c] > 36.0f) {
                        maskRow[c] = 1u;
                    }
                }
            }
        }

        // 过滤孤立 1px 噪点：保留拥有至少 1 个 8 邻域前景邻居的像素
        int minC = smallW;
        int minR = smallH;
        int maxC = -1;
        int maxR = -1;
        for (int r = 0; r < smallH; ++r) {
            const uint8_t* mRow = fgMask.ptr<uint8_t>(r);
            for (int c = 0; c < smallW; ++c) {
                if (!mRow[c]) continue;
                int neighbors = 0;
                for (int dr = -1; dr <= 1; ++dr) {
                    const int nr = r + dr;
                    if (nr < 0 || nr >= smallH) continue;
                    const uint8_t* nRow = fgMask.ptr<uint8_t>(nr);
                    for (int dc = -1; dc <= 1; ++dc) {
                        if (dr == 0 && dc == 0) continue;
                        const int nc = c + dc;
                        if (nc >= 0 && nc < smallW && nRow[nc]) {
                            ++neighbors;
                        }
                    }
                }
                if (neighbors >= 1) {
                    if (c < minC) minC = c;
                    if (c > maxC) maxC = c;
                    if (r < minR) minR = r;
                    if (r > maxR) maxR = r;
                }
            }
        }

        if (maxC >= minC && maxR >= minR) {
            const double fgAreaRatio =
                static_cast<double>((maxC - minC + 1) * (maxR - minR + 1)) /
                static_cast<double>(smallW * smallH);
            if (fgAreaRatio >= PinFoldThumbnailPolicy::kUniformMarginMinForegroundAreaRatio &&
                fgAreaRatio < PinFoldThumbnailPolicy::kUniformMarginForegroundAreaRatio) {
                int fx0 = static_cast<int>(std::floor(static_cast<double>(minC) * imgW / static_cast<double>(smallW)));
                int fy0 = static_cast<int>(std::floor(static_cast<double>(minR) * imgH / static_cast<double>(smallH)));
                int fx1 = static_cast<int>(std::ceil(static_cast<double>(maxC + 1) * imgW / static_cast<double>(smallW)));
                int fy1 = static_cast<int>(std::ceil(static_cast<double>(maxR + 1) * imgH / static_cast<double>(smallH)));

                // 若调用方传入了精确的非透明像素包围盒，并集兜底确保绝不误裁前景边缘
                if (bg.mostlyTransparent && opts.nonTransparentBounds != nullptr && opts.nonTransparentBounds->valid()) {
                    fx0 = (std::min)(fx0, opts.nonTransparentBounds->x);
                    fy0 = (std::min)(fy0, opts.nonTransparentBounds->y);
                    fx1 = (std::max)(fx1, opts.nonTransparentBounds->x + opts.nonTransparentBounds->width);
                    fy1 = (std::max)(fy1, opts.nonTransparentBounds->y + opts.nonTransparentBounds->height);
                }

                fx0 = std::clamp(fx0, 0, imgW - 1);
                fy0 = std::clamp(fy0, 0, imgH - 1);
                fx1 = std::clamp(fx1, fx0 + 1, imgW);
                fy1 = std::clamp(fy1, fy0 + 1, imgH);

                const int fw = fx1 - fx0;
                const int fh = fy1 - fy0;
                const int padX = (std::max)(4, static_cast<int>(std::lround(static_cast<double>(fw) * PinFoldThumbnailPolicy::kTightenBreathingMarginRatio)));
                const int padY = (std::max)(4, static_cast<int>(std::lround(static_cast<double>(fh) * PinFoldThumbnailPolicy::kTightenBreathingMarginRatio)));

                const int cx0 = std::clamp(fx0 - padX, 0, fx0);
                const int cy0 = std::clamp(fy0 - padY, 0, fy0);
                const int cx1 = std::clamp(fx1 + padX, fx1, imgW);
                const int cy1 = std::clamp(fy1 + padY, fy1, imgH);

                const int cropW = cx1 - cx0;
                const int cropH = cy1 - cy0;
                if (cropW > 0 && cropH > 0 && (cropW < imgW || cropH < imgH)) {
                    out.plan.srcRect = PinFoldRectI{cx0, cy0, cropW, cropH};
                    out.plan.containFit = true;
                    out.tightenedUniformMargins = true;
                    return out;
                }
            }
        }
    }

    // 反过度裁切护栏默认回落：100% 完整原图，零裁切！
    out.plan.srcRect = PinFoldRectI{0, 0, imgW, imgH};
    out.plan.containFit = true;
    return out;
}

}  // namespace tools3000::capture

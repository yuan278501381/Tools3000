#pragma once
// ─────────────────────────────────────────────────────────────────────────────
// ScrollStitchGuards.h — 长截图计算机视觉守卫与滚动状态机加固原语 (SSOT)
//
// 职责（零外部业务依赖，纯算法头文件，供 ScrollCapture 与单元测试共用）：
//   1. 底层像素特征原语：非对称内容水平 ROI、帧纹理标准差、逐行有效纹理活性、双轨全重叠评估
//   2. 加固 1：手动模式失配恢复门禁（ManualResyncGuard）与重锚前宽松局部重叠复核
//   3. 加固 2：固定底栏 trimPrevRows 裁剪「双帧原地静止实证锁」（杜绝动态正文腰斩截断）
//   4. 加固 3：24~55px 短段紧邻尾部防重核验（拦截 2~3 行文字重叠，豁免周期重复表格与空白）
//   5. 加固 4：自动滚动「真正触底静止/懒加载」与「超调失配恢复」双轨解耦状态机
// ─────────────────────────────────────────────────────────────────────────────

#ifndef TOOLS3000_CAPTURE_SCROLLSTITCHGUARDS_H
#define TOOLS3000_CAPTURE_SCROLLSTITCHGUARDS_H

#include <opencv2/core.hpp>
#include <opencv2/imgproc.hpp>

#include <algorithm>
#include <cmath>
#include <cstddef>
#include <cstdint>
#include <vector>

namespace tools3000::capture::scroll_guards {

inline constexpr int kMinShortDupSegmentRows = 24;
inline constexpr int kLongDupSegmentRows = 56;

struct OverlapVerification {
    int refinedDelta = 0;
    int overlapRows = 0;
    int activeRows = 0;
    double inlierRatio = 0.0;
    double trimmedMad = 999.0;
    double meanMad = 999.0;
    double activeInlierRatio = 0.0;
    double activeTrimmedMad = 999.0;
    double activeNcc = -1.0;
    bool valid = false;
};

// 计算非对称水平内缩区域：右侧额外剥离垂直滚动条轨道（滚动条滑块向下移动，与向上滚动的正文方向相反）
inline void computeContentHorizROI(int totalCols, int& outX, int& outW) noexcept {
    if (totalCols <= 80) {
        outX = 0;
        outW = (std::max)(1, totalCols);
        return;
    }
    const int leftMargin = (std::min)(totalCols / 14, 20);
    const int rightMargin = (std::min)(totalCols / 6, 32);
    outX = leftMargin;
    outW = (std::max)(8, totalCols - leftMargin - rightMargin);
}

// 计算整帧或子区域纹理标准差之和（区分真实富纹理界面与无纹理纯色单测合成帧）
inline double computeFrameTextureStd(const cv::Mat& img) {
    if (img.empty()) return 0.0;
    cv::Scalar mean, stddev;
    cv::meanStdDev(img, mean, stddev);
    return stddev[0] + stddev[1] + stddev[2];
}

// 逐行计算有效纹理标记：精准识别包含文字/边框/图像的有效行，剔除大面积深灰/纯白背景空行对匹配评分的稀释
inline std::vector<std::uint8_t> computeRowActivity(const cv::Mat& img) {
    const int rows = img.rows;
    const int cols = img.cols;
    std::vector<std::uint8_t> active(static_cast<std::size_t>((std::max)(0, rows)), 0);
    if (rows <= 0 || cols <= 2 || img.type() != CV_8UC3) return active;

    const int stepX = (std::max)(1, cols / 360);
    for (int y = 0; y < rows; ++y) {
        const auto* cur = img.ptr<cv::Vec3b>(y);
        const auto* prev = img.ptr<cv::Vec3b>((std::max)(0, y - 1));
        double sumGx = 0.0;
        double sumGy = 0.0;
        double sumLuma = 0.0;
        int samples = 0;

        for (int x = stepX; x < cols; x += stepX) {
            const cv::Vec3b& c = cur[x];
            const cv::Vec3b& l = cur[x - stepX];
            const cv::Vec3b& p = prev[x];
            sumGx += (std::abs(static_cast<int>(c[0]) - static_cast<int>(l[0])) +
                      std::abs(static_cast<int>(c[1]) - static_cast<int>(l[1])) +
                      std::abs(static_cast<int>(c[2]) - static_cast<int>(l[2]))) / 3.0;
            sumGy += (std::abs(static_cast<int>(c[0]) - static_cast<int>(p[0])) +
                      std::abs(static_cast<int>(c[1]) - static_cast<int>(p[1])) +
                      std::abs(static_cast<int>(c[2]) - static_cast<int>(p[2]))) / 3.0;
            sumLuma += (static_cast<int>(c[0]) * 29 + static_cast<int>(c[1]) * 150 + static_cast<int>(c[2]) * 77) / 256.0;
            ++samples;
        }
        if (samples <= 0) continue;

        const double avgGx = sumGx / samples;
        const double avgGy = sumGy / samples;
        if (avgGx >= 1.35 || avgGy >= 2.2) {
            active[static_cast<std::size_t>(y)] = 1;
            continue;
        }

        const double meanLuma = sumLuma / samples;
        double madLuma = 0.0;
        for (int x = stepX; x < cols; x += stepX) {
            const cv::Vec3b& c = cur[x];
            const double luma = (static_cast<int>(c[0]) * 29 + static_cast<int>(c[1]) * 150 + static_cast<int>(c[2]) * 77) / 256.0;
            madLuma += std::abs(luma - meanLuma);
        }
        if (madLuma / samples >= 4.8) {
            active[static_cast<std::size_t>(y)] = 1;
        }
    }
    return active;
}

// 在指定垂直位移 d >= 0 下计算全重叠区双轨一致性指标（全行 + 有效纹理行 ZNCC/前景 MAD）
inline OverlapVerification evaluateOverlapAtDelta(const cv::Mat& uInner, const cv::Mat& lInner,
                                                  const std::vector<std::uint8_t>& uAct,
                                                  const std::vector<std::uint8_t>& lAct,
                                                  int dynTop, int dynBottom, int d) {
    OverlapVerification out;
    const int dynH = dynBottom - dynTop;
    const int cols = uInner.cols;
    const int overlapRows = dynH - d;
    if (d < 0 || overlapRows <= 0 || cols <= 0) return out;
    if (dynTop + d + overlapRows > uInner.rows || dynTop + overlapRows > lInner.rows) return out;

    const int stepX = (std::max)(1, cols / 360);
    std::vector<double> rowErrs;
    rowErrs.reserve(static_cast<std::size_t>(overlapRows));
    std::vector<double> activeRowErrs;
    activeRowErrs.reserve(static_cast<std::size_t>(overlapRows));

    int inlierRows = 0;
    double totalMean = 0.0;
    int activeRows = 0;
    int activeInlierRows = 0;

    double gSumU = 0.0, gSumL = 0.0;
    double gSumUU = 0.0, gSumLL = 0.0, gSumUL = 0.0;
    int gSamples = 0;

    for (int r = 0; r < overlapRows; ++r) {
        const int uY = dynTop + d + r;
        const int lY = dynTop + r;
        const auto* uPtr = uInner.ptr<cv::Vec3b>(uY);
        const auto* lPtr = lInner.ptr<cv::Vec3b>(lY);
        const bool isActiveRow =
            (static_cast<std::size_t>(uY) < uAct.size() && uAct[static_cast<std::size_t>(uY)] != 0) ||
            (static_cast<std::size_t>(lY) < lAct.size() && lAct[static_cast<std::size_t>(lY)] != 0);

        double rSum = 0.0;
        int samples = 0;
        if (!isActiveRow) {
            for (int x = 0; x < cols; x += stepX) {
                const cv::Vec3b& up = uPtr[x];
                const cv::Vec3b& lp = lPtr[x];
                rSum += (std::abs(static_cast<int>(up[0]) - static_cast<int>(lp[0])) +
                         std::abs(static_cast<int>(up[1]) - static_cast<int>(lp[1])) +
                         std::abs(static_cast<int>(up[2]) - static_cast<int>(lp[2]))) / 3.0;
                ++samples;
            }
            const double rErr = (samples > 0) ? (rSum / samples) : 0.0;
            rowErrs.push_back(rErr);
            totalMean += rErr;
            if (rErr < 6.2) ++inlierRows;
            continue;
        }

        const bool checkStaticOverlay = (d > 0 && lY < uInner.rows && uY < lInner.rows);
        const auto* uSamePtr = checkStaticOverlay ? uInner.ptr<cv::Vec3b>(lY) : nullptr;
        const auto* lSameAtUPtr = checkStaticOverlay ? lInner.ptr<cv::Vec3b>(uY) : nullptr;
        auto calcLuma = [](const cv::Vec3b& p) noexcept -> double {
            return (static_cast<int>(p[0]) * 29 + static_cast<int>(p[1]) * 150 + static_cast<int>(p[2]) * 77) / 256.0;
        };
        double rowBgLumaU = 0.0, rowBgLumaL = 0.0;
        if (checkStaticOverlay) {
            int histU[32]{}, histL[32]{};
            for (int x = 0; x < cols; x += stepX) {
                ++histU[static_cast<int>(calcLuma(uPtr[x])) >> 3];
                ++histL[static_cast<int>(calcLuma(lPtr[x])) >> 3];
            }
            int bestU = 0, bestL = 0;
            for (int b = 1; b < 32; ++b) {
                if (histU[b] > histU[bestU]) bestU = b;
                if (histL[b] > histL[bestL]) bestL = b;
            }
            rowBgLumaU = bestU * 8.0 + 4.0;
            rowBgLumaL = bestL * 8.0 + 4.0;
        }
        auto isStaticWatermarkMismatch = [&](int x, const cv::Vec3b& up, const cv::Vec3b& lp, double ul, double ll) noexcept {
            const cv::Vec3b& us = uSamePtr[x];
            const cv::Vec3b& ls = lSameAtUPtr[x];
            const int sameL = std::abs(static_cast<int>(us[0]) - static_cast<int>(lp[0])) +
                              std::abs(static_cast<int>(us[1]) - static_cast<int>(lp[1])) +
                              std::abs(static_cast<int>(us[2]) - static_cast<int>(lp[2]));
            if (sameL <= 18 && std::abs(ll - rowBgLumaL) >= 6.0 && std::abs(calcLuma(us) - rowBgLumaL) >= 6.0) {
                return true;
            }
            const int sameU = std::abs(static_cast<int>(up[0]) - static_cast<int>(ls[0])) +
                              std::abs(static_cast<int>(up[1]) - static_cast<int>(ls[1])) +
                              std::abs(static_cast<int>(up[2]) - static_cast<int>(ls[2]));
            return sameU <= 18 && std::abs(ul - rowBgLumaU) >= 6.0 && std::abs(calcLuma(ls) - rowBgLumaU) >= 6.0;
        };

        double rowSumU = 0.0, rowSumL = 0.0;
        double rowSumUU = 0.0, rowSumLL = 0.0, rowSumUL = 0.0;
        int maskedWatermarkPx = 0;
        const int maxMaskInRow = (cols / stepX) * 48 / 100;
        for (int x = 0; x < cols; x += stepX) {
            const cv::Vec3b& up = uPtr[x];
            const cv::Vec3b& lp = lPtr[x];
            const double ul = calcLuma(up);
            const double ll = calcLuma(lp);
            const double pErr = (std::abs(static_cast<int>(up[0]) - static_cast<int>(lp[0])) +
                                 std::abs(static_cast<int>(up[1]) - static_cast<int>(lp[1])) +
                                 std::abs(static_cast<int>(up[2]) - static_cast<int>(lp[2]))) / 3.0;
            if (checkStaticOverlay && pErr > 9.0 && maskedWatermarkPx < maxMaskInRow &&
                isStaticWatermarkMismatch(x, up, lp, ul, ll)) {
                ++maskedWatermarkPx;
                continue;
            }
            rSum += pErr;
            rowSumU += ul;
            rowSumL += ll;
            rowSumUU += ul * ul;
            rowSumLL += ll * ll;
            rowSumUL += ul * ll;
            ++samples;
        }
        if (samples <= 0) continue;

        const double rErr = rSum / samples;
        rowErrs.push_back(rErr);
        totalMean += rErr;
        if (rErr < 6.2) ++inlierRows;

        gSumU += rowSumU;
        gSumL += rowSumL;
        gSumUU += rowSumUU;
        gSumLL += rowSumLL;
        gSumUL += rowSumUL;
        gSamples += samples;

        const double meanU = rowSumU / samples;
        const double meanL = rowSumL / samples;
        const double varU = (std::max)(0.0, rowSumUU - samples * meanU * meanU);
        const double varL = (std::max)(0.0, rowSumLL - samples * meanL * meanL);
        const double cov = rowSumUL - samples * meanU * meanL;
        const double rowNcc = (varU > 25.0 && varL > 25.0)
            ? (cov / std::sqrt(varU * varL))
            : ((rErr < 3.5) ? 1.0 : 0.0);

        double fgErrSum = 0.0;
        int fgCount = 0;
        int maskedFgPx = 0;
        for (int x = 0; x < cols; x += stepX) {
            const cv::Vec3b& up = uPtr[x];
            const cv::Vec3b& lp = lPtr[x];
            const double ul = calcLuma(up);
            const double ll = calcLuma(lp);
            if (std::abs(ul - meanU) >= 10.0 || std::abs(ll - meanL) >= 10.0) {
                const double pErr = (std::abs(static_cast<int>(up[0]) - static_cast<int>(lp[0])) +
                                     std::abs(static_cast<int>(up[1]) - static_cast<int>(lp[1])) +
                                     std::abs(static_cast<int>(up[2]) - static_cast<int>(lp[2]))) / 3.0;
                if (checkStaticOverlay && pErr > 9.0 && maskedFgPx < maxMaskInRow &&
                    isStaticWatermarkMismatch(x, up, lp, ul, ll)) {
                    ++maskedFgPx;
                    continue;
                }
                fgErrSum += pErr;
                ++fgCount;
            }
        }
        const double fgMad = (fgCount >= 2) ? (fgErrSum / fgCount) : rErr;
        activeRowErrs.push_back(fgMad);
        ++activeRows;
        if ((fgMad < 15.5 && rowNcc >= 0.60) || (rErr < 3.4 && rowNcc >= 0.78)) {
            ++activeInlierRows;
        }
    }

    out.refinedDelta = d;
    out.overlapRows = overlapRows;
    out.activeRows = activeRows;
    out.inlierRatio = static_cast<double>(inlierRows) / (std::max)(1, overlapRows);
    out.meanMad = totalMean / (std::max)(1, overlapRows);

    if (!rowErrs.empty()) {
        std::sort(rowErrs.begin(), rowErrs.end());
        const std::size_t keepCount = (std::max)(static_cast<std::size_t>(1), (rowErrs.size() * 85) / 100);
        double trimSum = 0.0;
        for (std::size_t i = 0; i < keepCount; ++i) trimSum += rowErrs[i];
        out.trimmedMad = trimSum / static_cast<double>(keepCount);
    }

    if (activeRows > 0 && gSamples > 0) {
        out.activeInlierRatio = static_cast<double>(activeInlierRows) / activeRows;
        std::sort(activeRowErrs.begin(), activeRowErrs.end());
        const std::size_t keepAct = (std::max)(static_cast<std::size_t>(1), (activeRowErrs.size() * 85) / 100);
        double actTrimSum = 0.0;
        for (std::size_t i = 0; i < keepAct; ++i) actTrimSum += activeRowErrs[i];
        out.activeTrimmedMad = actTrimSum / static_cast<double>(keepAct);

        const double gMeanU = gSumU / gSamples;
        const double gMeanL = gSumL / gSamples;
        const double gVarU = (std::max)(0.0, gSumUU - gSamples * gMeanU * gMeanU);
        const double gVarL = (std::max)(0.0, gSumLL - gSamples * gMeanL * gMeanL);
        const double gCov = gSumUL - gSamples * gMeanU * gMeanL;
        if (gVarU > 100.0 && gVarL > 100.0) {
            out.activeNcc = gCov / std::sqrt(gVarU * gVarL);
        } else {
            out.activeNcc = (out.activeTrimmedMad < 4.5) ? 0.95 : 0.0;
        }
    }

    return out;
}

// ─────────────────────────────────────────────────────────────────────────────
// 加固 1：手动模式失配恢复门禁 (ManualResyncGuard) 与重锚前宽松局部重叠复核
// ─────────────────────────────────────────────────────────────────────────────

struct ManualResyncPolicy {
    int requiredForwardHits = 3;
    int minForwardDistanceFloorPx = 80;
    double minForwardDistanceDynFrac = 1.0 / 3.0;
    std::uint64_t minBacktrackGraceMs = 1200ULL;
    bool allowSettleOnlyResync = false; // 永久禁止仅凭静止样本数触发无条件断档重锚
    int maxChainFrames = 8;

    static constexpr ManualResyncPolicy production() noexcept {
        return ManualResyncPolicy{3, 80, 1.0 / 3.0, 1200ULL, false, 8};
    }

    // 内存合成单测加速策略（保留禁止静止误重锚铁律，仅收敛命中步数与宽限时长以兼容快跑单测）
    static constexpr ManualResyncPolicy memoryTest() noexcept {
        return ManualResyncPolicy{2, 80, 0.25, 0ULL, false, 8};
    }

    int requiredDistancePx(int dynHeight) const noexcept {
        const int scaled = static_cast<int>(std::lround((std::max)(0, dynHeight) * minForwardDistanceDynFrac));
        return (std::max)(minForwardDistanceFloorPx, scaled);
    }
};

enum class ManualResyncDecision {
    TrackContinue,
    ResetChainToCurrent,
    ReadyToResync,
};

class ManualResyncGuard {
public:
    explicit ManualResyncGuard(ManualResyncPolicy policy = ManualResyncPolicy::production()) noexcept
        : m_policy(policy) {}

    void reset() noexcept {
        m_active = false;
        m_lossStartTickMs = 0;
        m_forwardHits = 0;
        m_accumulatedForwardPx = 0;
        m_stableSamples = 0;
    }

    void beginTracking(std::uint64_t nowMs) noexcept {
        m_active = true;
        m_lossStartTickMs = nowMs;
        m_forwardHits = 0;
        m_accumulatedForwardPx = 0;
        m_stableSamples = 0;
    }

    ManualResyncDecision onStep(bool isUnchanged,
                                bool isBackwardScroll,
                                bool forwardMatched,
                                int forwardDeltaPx,
                                int dynHeightPx,
                                int minDeltaPx,
                                std::uint64_t nowMs) noexcept {
        if (!m_active) {
            beginTracking(nowMs);
            return ManualResyncDecision::ResetChainToCurrent;
        }
        if (isUnchanged) {
            // 禁止仅靠静止样本数触发无条件断档重锚！
            ++m_stableSamples;
            return ManualResyncDecision::TrackContinue;
        }
        if (isBackwardScroll) {
            // 用户正在向上回滚寻找旧锚点：重置新区域链条并刷新回滚宽限起点
            m_lossStartTickMs = nowMs;
            m_forwardHits = 0;
            m_accumulatedForwardPx = 0;
            m_stableSamples = 0;
            return ManualResyncDecision::ResetChainToCurrent;
        }
        if (forwardMatched && forwardDeltaPx >= minDeltaPx) {
            ++m_forwardHits;
            m_accumulatedForwardPx += forwardDeltaPx;
            m_stableSamples = 0;

            const int needDist = m_policy.requiredDistancePx(dynHeightPx);
            const std::uint64_t elapsedMs = (nowMs >= m_lossStartTickMs) ? (nowMs - m_lossStartTickMs) : 0ULL;
            if (m_forwardHits >= m_policy.requiredForwardHits &&
                m_accumulatedForwardPx >= needDist &&
                elapsedMs >= m_policy.minBacktrackGraceMs) {
                return ManualResyncDecision::ReadyToResync;
            }
            return ManualResyncDecision::TrackContinue;
        }

        // 仍在高速跨屏，丢弃旧链条并等待用户放慢速度
        m_forwardHits = 0;
        m_accumulatedForwardPx = 0;
        m_stableSamples = 0;
        return ManualResyncDecision::ResetChainToCurrent;
    }

    bool active() const noexcept { return m_active; }
    int forwardHits() const noexcept { return m_forwardHits; }
    int accumulatedForwardPx() const noexcept { return m_accumulatedForwardPx; }
    int stableSamples() const noexcept { return m_stableSamples; }
    const ManualResyncPolicy& policy() const noexcept { return m_policy; }

private:
    ManualResyncPolicy m_policy;
    bool m_active = false;
    std::uint64_t m_lossStartTickMs = 0;
    int m_forwardHits = 0;
    int m_accumulatedForwardPx = 0;
    int m_stableSamples = 0;
};

struct RelaxedOverlapResult {
    bool found = false;
    int delta = 0;
    int overlapRows = 0;
    double confidence = 0.0;
};

// 重锚前最后一道宽松局部重叠复核：专抓常规大模板带漏掉的窄重叠（20~68px）或边缘局部锚点重叠，
// 若证实与 lastRef 存在高置信正向局部重叠，直接走精准重叠位移拼接而非整屏硬拼！
inline RelaxedOverlapResult tryRelaxedLocalOverlapRecovery(const cv::Mat& lastRef,
                                                           const cv::Mat& candidateAnchor,
                                                           int stickyTopHint = 0,
                                                           int stickyBottomHint = 0) {
    RelaxedOverlapResult best;
    if (lastRef.empty() || candidateAnchor.empty() ||
        lastRef.cols != candidateAnchor.cols ||
        lastRef.type() != CV_8UC3 || candidateAnchor.type() != CV_8UC3) {
        return best;
    }

    const int refH = (std::min)(lastRef.rows, candidateAnchor.rows);
    if (refH < 48) return best;

    int roiX = 0, roiW = lastRef.cols;
    computeContentHorizROI(lastRef.cols, roiX, roiW);
    if (roiW < 48) return best;

    const int dynTop = std::clamp(stickyTopHint, 0, refH / 3);
    const int dynBottom = std::clamp(refH - (std::max)(0, stickyBottomHint), dynTop + 32, refH);
    const int dynH = dynBottom - dynTop;
    if (dynH < 40) return best;

    const cv::Mat uRoi = lastRef(cv::Rect(roiX, lastRef.rows - refH, roiW, refH));
    const cv::Mat lRoi = candidateAnchor(cv::Rect(roiX, 0, roiW, refH));
    const auto uAct = computeRowActivity(uRoi);
    const auto lAct = computeRowActivity(lRoi);

    const OverlapVerification zeroEval = evaluateOverlapAtDelta(uRoi, lRoi, uAct, lAct, dynTop, dynBottom, 0);

    constexpr int kProbeHeights[3] = {48, 32, 24};
    double bestQuality = -1e9;

    for (int probeH : kProbeHeights) {
        if (dynH < probeH + 16) continue;

        // 在 lastRef 动态区底部取紧贴底边及略微上移 2 个探针，防止底边恰为空白行
        const int probeOffsets[2] = {0, 12};
        for (int backOff : probeOffsets) {
            const int tplY = dynBottom - probeH - backOff;
            if (tplY < dynTop + 6) continue;

            const cv::Mat tpl = uRoi.rowRange(tplY, tplY + probeH);
            if (computeFrameTextureStd(tpl) < 3.2) continue;

            int tplActive = 0;
            for (int y = tplY; y < tplY + probeH; ++y) {
                if (uAct[static_cast<std::size_t>(y)]) ++tplActive;
            }
            if (tplActive < 6) continue;

            const int searchTop = dynTop;
            const int searchBot = (std::min)(dynBottom, tplY + probeH - 2);
            if (searchBot - searchTop < probeH) continue;

            cv::Mat res;
            cv::matchTemplate(lRoi.rowRange(searchTop, searchBot), tpl, res, cv::TM_CCOEFF_NORMED);
            double maxVal = -1.0;
            cv::Point maxLoc{};
            cv::minMaxLoc(res, nullptr, &maxVal, nullptr, &maxLoc);
            if (maxVal < 0.88) continue;

            // 检查次高峰区分度，避免在纯重复周期纹理中误锁定随机相位
            cv::Mat sup = res.clone();
            const int supTop = (std::max)(0, maxLoc.y - (std::max)(8, probeH / 2));
            const int supBot = (std::min)(sup.rows, maxLoc.y + (std::max)(9, probeH / 2 + 1));
            sup.rowRange(supTop, supBot).setTo(-1.0f);
            double secondVal = -1.0;
            cv::minMaxLoc(sup, nullptr, &secondVal);
            if (secondVal >= maxVal - 0.045 && secondVal >= 0.88) {
                continue;
            }

            const int matchY = searchTop + maxLoc.y;
            const int rawDelta = tplY - matchY;
            if (rawDelta < 4) continue;

            // 在 rawDelta ± 1px 精校全重叠区双轨一致性
            for (int d = (std::max)(4, rawDelta - 1); d <= rawDelta + 1; ++d) {
                const int overlapRows = dynH - d;
                if (overlapRows < 20) continue;

                const OverlapVerification ver = evaluateOverlapAtDelta(uRoi, lRoi, uAct, lAct, dynTop, dynBottom, d);
                const bool narrowOverlap = (overlapRows < 48);
                const int minAct = narrowOverlap ? 8 : 10;
                const double minNcc = narrowOverlap ? 0.92 : 0.88;
                const double minInlier = narrowOverlap ? 0.90 : 0.82;
                const double maxMad = narrowOverlap ? 5.5 : 8.0;

                if (ver.activeRows < minAct ||
                    ver.activeNcc < minNcc ||
                    ver.activeInlierRatio < minInlier ||
                    ver.activeTrimmedMad > maxMad) {
                    continue;
                }

                // 若零位移基准也很高，必须显著击败零位移
                if (zeroEval.activeRows >= 6 && zeroEval.activeNcc >= 0.78 &&
                    !(ver.activeNcc > zeroEval.activeNcc + 0.04 &&
                      ver.activeTrimmedMad < zeroEval.activeTrimmedMad * 0.78)) {
                    continue;
                }

                const double quality = ver.activeNcc * 65.0 + ver.activeInlierRatio * 55.0 -
                                       ver.activeTrimmedMad * 1.6 + (std::min)(overlapRows, 120) * 0.15;
                if (!best.found || quality > bestQuality) {
                    best.found = true;
                    best.delta = d;
                    best.overlapRows = overlapRows;
                    best.confidence = ver.activeNcc;
                    bestQuality = quality;
                }
            }
        }
    }

    return best;
}

// ─────────────────────────────────────────────────────────────────────────────
// 加固 2：固定底栏 trimPrevRows 裁剪「双帧原地静止实证锁」
// ─────────────────────────────────────────────────────────────────────────────

struct StickyBottomVerifyResult {
    int verifiedTrimRows = 0;
    double staticRowRatio = 0.0;
    double overallZeroMad = 999.0;
    int activeRows = 0;
    int shiftedMatchedActiveRows = 0;
    bool rejectedAsMovingContent = false;
};

// 在执行固定底栏裁剪前，对双帧底部候选区域做逐行原地静止 + 反动态正文上移双重实证核验：
//   - 排除右侧滚动条后逐行核验静止比例 >= 85% 且整体均差 <= 4.0
//   - 若候选底部行在 prevFrame 中包含有效纹理且在 currFrame[y - scrollDelta] 处高度吻合（随滚动上移的正文），
//     自动向下收缩跳过这些动态正文行，或直接归零，杜绝普通无底栏页面正文腰斩截断！
inline StickyBottomVerifyResult verifyAndClampStickyBottomTrim(const cv::Mat& prevFrame,
                                                               const cv::Mat& currFrame,
                                                               int proposedTrimRows,
                                                               int scrollDelta,
                                                               int knownStickyBottomHits) {
    StickyBottomVerifyResult out;
    if (proposedTrimRows <= 0 ||
        prevFrame.empty() || currFrame.empty() ||
        prevFrame.size() != currFrame.size() ||
        prevFrame.type() != CV_8UC3 || currFrame.type() != CV_8UC3) {
        return out;
    }

    const int rows = currFrame.rows;
    const int cols = currFrame.cols;
    const int candMax = std::clamp(proposedTrimRows, 0, (std::max)(0, rows - 1));
    if (candMax <= 0) return out;

    int roiX = 0, roiW = cols;
    computeContentHorizROI(cols, roiX, roiW);
    if (roiW <= 0) return out;

    const cv::Mat prevRoi = prevFrame(cv::Rect(roiX, 0, roiW, rows));
    const cv::Mat currRoi = currFrame(cv::Rect(roiX, 0, roiW, rows));
    const int startY = rows - candMax;
    const int numBlocks = std::clamp(roiW / 32, 1, 8);
    const int stepX = (std::max)(1, roiW / 240);

    // 仅计算底部候选区域的逐行有效纹理标记（低开销）
    const auto prevBotAct = computeRowActivity(prevRoi.rowRange(startY, rows));

    std::vector<double> zeroMad(static_cast<std::size_t>(candMax), 999.0);
    std::vector<std::uint8_t> rowStatic(static_cast<std::size_t>(candMax), 0);
    std::vector<double> shiftedMad(static_cast<std::size_t>(candMax), 999.0);
    std::vector<std::uint8_t> rowShiftedMatch(static_cast<std::size_t>(candMax), 0);

    for (int i = 0; i < candMax; ++i) {
        const int y = startY + i;
        const auto* pPtr = prevRoi.ptr<cv::Vec3b>(y);
        const auto* cPtr = currRoi.ptr<cv::Vec3b>(y);

        double rowSum = 0.0;
        int staticBlocks = 0;
        for (int b = 0; b < numBlocks; ++b) {
            const int x0 = (b * roiW) / numBlocks;
            const int x1 = ((b + 1) * roiW) / numBlocks;
            const int bw = (std::max)(1, x1 - x0);
            double bSum = 0.0;
            for (int x = x0; x < x1; ++x) {
                bSum += (std::abs(static_cast<int>(pPtr[x][0]) - static_cast<int>(cPtr[x][0])) +
                         std::abs(static_cast<int>(pPtr[x][1]) - static_cast<int>(cPtr[x][1])) +
                         std::abs(static_cast<int>(pPtr[x][2]) - static_cast<int>(cPtr[x][2]))) / 3.0;
            }
            rowSum += bSum;
            if (bSum / bw < 2.8) ++staticBlocks;
        }

        const double zMad = rowSum / roiW;
        zeroMad[static_cast<std::size_t>(i)] = zMad;
        if (zMad <= 3.6 || (staticBlocks * 4 >= numBlocks * 3 && zMad <= 5.5)) {
            rowStatic[static_cast<std::size_t>(i)] = 1;
        }

        // 若该行在上一帧含真实纹理，检查其是否在当前帧向上平移了 scrollDelta（正文上移实证）
        if (prevBotAct[static_cast<std::size_t>(i)] != 0 && scrollDelta >= 3 && y - scrollDelta >= 0) {
            const auto* cShiftPtr = currRoi.ptr<cv::Vec3b>(y - scrollDelta);
            double sSum = 0.0;
            int sCnt = 0;
            for (int x = 0; x < roiW; x += stepX) {
                sSum += (std::abs(static_cast<int>(pPtr[x][0]) - static_cast<int>(cShiftPtr[x][0])) +
                         std::abs(static_cast<int>(pPtr[x][1]) - static_cast<int>(cShiftPtr[x][1])) +
                         std::abs(static_cast<int>(pPtr[x][2]) - static_cast<int>(cShiftPtr[x][2]))) / 3.0;
                ++sCnt;
            }
            const double sMad = (sCnt > 0) ? (sSum / sCnt) : 999.0;
            shiftedMad[static_cast<std::size_t>(i)] = sMad;
            if (sMad <= 4.5) {
                rowShiftedMatch[static_cast<std::size_t>(i)] = 1;
            }
        }
    }

    // 1. 从候选取域顶边向下收缩：剥离任何非静止行或已实证随滚动上移的动态纹理正文行
    int keepStartIdx = 0;
    while (keepStartIdx < candMax) {
        const std::size_t idx = static_cast<std::size_t>(keepStartIdx);
        const bool isMovingTextTop =
            (prevBotAct[idx] != 0 && rowShiftedMatch[idx] != 0 &&
             (knownStickyBottomHits == 0 || shiftedMad[idx] + 0.5 < zeroMad[idx]));
        if (!rowStatic[idx] || isMovingTextTop) {
            ++keepStartIdx;
            continue;
        }
        break;
    }

    // 若尚未确认固定底栏历史（从 0 突然跳高），检查上方是否存在一小段纯色间隙后紧接上移正文行
    if (knownStickyBottomHits == 0 && keepStartIdx < candMax) {
        int lastMovingIdx = -1;
        int movingCount = 0;
        for (int i = keepStartIdx; i < candMax; ++i) {
            const std::size_t idx = static_cast<std::size_t>(i);
            if (prevBotAct[idx] != 0 && rowShiftedMatch[idx] != 0) {
                ++movingCount;
                lastMovingIdx = i;
            }
        }
        // 仅当底部存在 >= 2 条随滚动正常上移的正文行时，收缩越过这些上移正文行
        if (movingCount >= 2 && lastMovingIdx >= keepStartIdx) {
            keepStartIdx = lastMovingIdx + 1;
            while (keepStartIdx < candMax && !rowStatic[static_cast<std::size_t>(keepStartIdx)]) {
                ++keepStartIdx;
            }
        }
    }

    const int finalH = candMax - keepStartIdx;
    if (finalH <= 0) {
        out.rejectedAsMovingContent = true;
        return out;
    }

    int staticCount = 0;
    double zeroMadSum = 0.0;
    int activeCount = 0;
    int shiftedMatchCount = 0;
    for (int i = keepStartIdx; i < candMax; ++i) {
        const std::size_t idx = static_cast<std::size_t>(i);
        if (rowStatic[idx]) ++staticCount;
        zeroMadSum += zeroMad[idx];
        if (prevBotAct[idx] != 0) {
            ++activeCount;
            if (rowShiftedMatch[idx] != 0) ++shiftedMatchCount;
        }
    }

    out.staticRowRatio = static_cast<double>(staticCount) / static_cast<double>(finalH);
    out.overallZeroMad = zeroMadSum / static_cast<double>(finalH);
    out.activeRows = activeCount;
    out.shiftedMatchedActiveRows = shiftedMatchCount;

    // 2. 全局双帧原地静止实证锁：静止比例 >= 85% 且整体均差 <= 4.0
    if (out.staticRowRatio < 0.85 || out.overallZeroMad > 4.0) {
        out.rejectedAsMovingContent = true;
        return out;
    }

    // 3. 反动态正文移动校验：若超过半数纹理行实际随滚动上移了 scrollDelta，绝非固定底栏
    if (activeCount >= 3 && shiftedMatchCount * 100 >= activeCount * 50) {
        out.rejectedAsMovingContent = true;
        return out;
    }

    // 4. 首次“从 0 突然跳高”防护：普通无底栏页面某帧滚出大段纯色/弱纹理底边（0 有效纹理行）时，
    //    绝不允许将其误判为固定底栏从而腰斩上一帧底部的真实正文！
    if (knownStickyBottomHits == 0 && activeCount == 0) {
        out.rejectedAsMovingContent = true;
        return out;
    }

    out.verifiedTrimRows = finalH;
    return out;
}

// ─────────────────────────────────────────────────────────────────────────────
// 加固 3：24~55px 短段紧邻尾部防重核验（根治 2~3 行文字级别的小段重叠）
// ─────────────────────────────────────────────────────────────────────────────

inline bool isShortDuplicateSegmentInTail(const cv::Mat& tailWindow,
                                          const cv::Mat& newDynamic,
                                          double* outBestScore = nullptr) {
    if (outBestScore) *outBestScore = 0.0;
    if (tailWindow.empty() || newDynamic.empty() ||
        tailWindow.cols != newDynamic.cols ||
        tailWindow.type() != CV_8UC3 || newDynamic.type() != CV_8UC3) {
        return false;
    }

    const int newH = newDynamic.rows;
    const int tailH = tailWindow.rows;
    if (newH < kMinShortDupSegmentRows || newH >= kLongDupSegmentRows || tailH < newH + 6) {
        return false;
    }

    int roiX = 0, roiW = newDynamic.cols;
    computeContentHorizROI(newDynamic.cols, roiX, roiW);
    if (roiW < 48) return false;

    const cv::Mat dynRoi = newDynamic(cv::Rect(roiX, 0, roiW, newH));
    if (computeFrameTextureStd(dynRoi) < 3.5) return false;

    const auto dynAct = computeRowActivity(dynRoi);
    int dynActiveCount = 0;
    for (std::uint8_t f : dynAct) {
        if (f) ++dynActiveCount;
    }
    if (dynActiveCount < 8) return false;

    // 1. 段内自相似周期表格豁免（适配行高极密的重复数据行）
    if (newH >= 32) {
        const int probeH = std::clamp(newH / 2, 14, 24);
        const int searchStart = (std::min)(newH - probeH, (std::max)(10, probeH / 2));
        if (newH - searchStart >= probeH) {
            const cv::Mat selfTpl = dynRoi.rowRange(0, probeH);
            if (computeFrameTextureStd(selfTpl) >= 3.0) {
                cv::Mat selfRes;
                cv::matchTemplate(dynRoi.rowRange(searchStart, newH), selfTpl, selfRes, cv::TM_CCOEFF_NORMED);
                double selfMax = -1.0;
                cv::minMaxLoc(selfRes, nullptr, &selfMax);
                if (selfMax >= 0.90) {
                    return false;
                }
            }
        }
    }

    // 2. 仅搜索已拼接长图最末尾 min(tailH, max(newH * 4, 240)) 像素的紧邻局部窗口（极低 CPU 开销）
    const int localWinH = (std::min)(tailH, (std::max)(newH * 4, 240));
    if (localWinH < newH) return false;
    const cv::Mat localTail = tailWindow(cv::Rect(roiX, tailH - localWinH, roiW, localWinH));

    cv::Mat res;
    cv::matchTemplate(localTail, dynRoi, res, cv::TM_CCOEFF_NORMED);

    double bestScore = -1.0;
    cv::Point bestLoc{};
    cv::minMaxLoc(res, nullptr, &bestScore, nullptr, &bestLoc);
    if (outBestScore) *outBestScore = bestScore;
    if (bestScore < 0.94) return false;

    // 3. 局部尾部多峰周期表格豁免：若同一模板在短短 <=240px 尾部出现 >= 2 个独立高相关峰 (>=0.90)，
    //    说明这是周期性等高重复表格/列表行，绝不误拦截！
    {
        cv::Mat work = res.clone();
        const int supRadius = (std::max)(12, (std::min)(newH / 2, 24));
        int highPeakCount = 0;
        for (int p = 0; p < 4; ++p) {
            double pkVal = -1.0;
            cv::Point pkLoc{};
            cv::minMaxLoc(work, nullptr, &pkVal, nullptr, &pkLoc);
            if (pkVal < 0.90) break;
            ++highPeakCount;
            const int sTop = (std::max)(0, pkLoc.y - supRadius);
            const int sBot = (std::min)(work.rows, pkLoc.y + supRadius + 1);
            work.rowRange(sTop, sBot).setTo(-1.0f);
        }
        if (highPeakCount >= 2) {
            return false;
        }
    }

    // 4. 原分辨率严苛逐像素双轨核验
    const int matchY = bestLoc.y;
    const cv::Mat matchedPatch = localTail.rowRange(matchY, matchY + newH);
    const auto patchAct = computeRowActivity(matchedPatch);
    const OverlapVerification dupVer = evaluateOverlapAtDelta(
        matchedPatch, dynRoi, patchAct, dynAct, 0, newH, 0);

    if (dupVer.activeRows < 8 ||
        dupVer.activeNcc < 0.97 ||
        dupVer.activeInlierRatio < 0.97 ||
        dupVer.activeTrimmedMad > 3.5) {
        return false;
    }

    // 5. 全纹理行严检：误匹配率 <= 2%，杜绝放过 1 行不同文字的近似卡片
    cv::Mat exactDiff;
    cv::absdiff(matchedPatch, dynRoi, exactDiff);
    int mismatchedActiveRows = 0;
    for (int r = 0; r < newH; ++r) {
        if (!patchAct[static_cast<std::size_t>(r)] && !dynAct[static_cast<std::size_t>(r)]) continue;
        const cv::Scalar rm = cv::mean(exactDiff.row(r));
        if ((rm[0] + rm[1] + rm[2]) / 3.0 > 3.5) {
            ++mismatchedActiveRows;
        }
    }
    return mismatchedActiveRows * 100 <= dupVer.activeRows * 2;
}

// ─────────────────────────────────────────────────────────────────────────────
// 加固 4：自动滚动分离「真正触底静止/懒加载」与「超调失配恢复」双轨状态机
// ─────────────────────────────────────────────────────────────────────────────

struct AutoScrollRecoveryPolicy {
    int requiredStagnantProbes = 3;
    int lazyLoadProbeIndex = 2;      // 第 2 次连续静止时触发额外懒加载沉降探测
    int lazyLoadWaitMs = 260;
    int maxOvershootBacktracks = 3;  // 单轮超调最多反向回滚尝试次数
    int maxOvershootRounds = 3;      // 连续超调无法找回重叠轮次上限（到达后安全转 HoldAtBottom）
    double overshootStepScale = 0.45; // 超调后阶梯降步长比例（45%）

    static constexpr AutoScrollRecoveryPolicy production() noexcept {
        return AutoScrollRecoveryPolicy{3, 2, 260, 3, 3, 0.45};
    }

    static constexpr AutoScrollRecoveryPolicy memoryTest() noexcept {
        return AutoScrollRecoveryPolicy{1, 0, 0, 3, 3, 0.45};
    }
};

enum class AutoScrollNonMatchAction {
    Continue,               // 继续下一轮自动滚动（可选已降低步长）
    WaitLazyLoadAndRecheck, // 第 2 次连续静止：等待 260ms 懒加载沉降后重抓帧核验
    StopAtBottom,           // 已确认真正触底静止
    HoldForManualOvershoot, // 连续超调恢复耗尽：安全驻留等待用户手动接管
};

class AutoScrollRecoveryStateMachine {
public:
    explicit AutoScrollRecoveryStateMachine(
        AutoScrollRecoveryPolicy policy = AutoScrollRecoveryPolicy::production()) noexcept
        : m_policy(policy) {}

    void reset() noexcept {
        m_stagnantProbes = 0;
        m_overshootFailures = 0;
    }

    void onForwardSuccess() noexcept {
        m_stagnantProbes = 0;
        m_overshootFailures = 0;
    }

    // 分支 1：真正静止（或触底弹性回弹）—— 独立累积 stagnantProbes，清除超调计数
    AutoScrollNonMatchAction onUnchangedOrRebound(bool isStrictlyUnchanged, bool isMemoryTestBackend) noexcept {
        m_overshootFailures = 0;
        ++m_stagnantProbes;
        if (!isMemoryTestBackend &&
            isStrictlyUnchanged &&
            m_policy.lazyLoadProbeIndex > 0 &&
            m_stagnantProbes == m_policy.lazyLoadProbeIndex) {
            return AutoScrollNonMatchAction::WaitLazyLoadAndRecheck;
        }
        if (m_stagnantProbes >= m_policy.requiredStagnantProbes) {
            return AutoScrollNonMatchAction::StopAtBottom;
        }
        return AutoScrollNonMatchAction::Continue;
    }

    // 分支 2：超调失配（!matched && !isUnchanged && !isBackwardScroll）—— 绝不计入 stagnantProbes！
    AutoScrollNonMatchAction onOvershootMismatch(int& inOutWheelUnits, int minWheelUnits) noexcept {
        m_stagnantProbes = 0;
        ++m_overshootFailures;
        inOutWheelUnits = (std::max)(
            minWheelUnits,
            static_cast<int>(std::lround(static_cast<double>(inOutWheelUnits) * m_policy.overshootStepScale)));
        if (m_overshootFailures >= m_policy.maxOvershootRounds) {
            return AutoScrollNonMatchAction::HoldForManualOvershoot;
        }
        return AutoScrollNonMatchAction::Continue;
    }

    int stagnantProbes() const noexcept { return m_stagnantProbes; }
    int overshootFailures() const noexcept { return m_overshootFailures; }
    const AutoScrollRecoveryPolicy& policy() const noexcept { return m_policy; }

private:
    AutoScrollRecoveryPolicy m_policy;
    int m_stagnantProbes = 0;
    int m_overshootFailures = 0;
};

}  // namespace tools3000::capture::scroll_guards

#endif  // TOOLS3000_CAPTURE_SCROLLSTITCHGUARDS_H

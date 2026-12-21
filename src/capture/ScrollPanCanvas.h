#pragma once
// ─────────────────────────────────────────────────────────────────────────────
// ScrollPanCanvas.h — 横向 / 全向 2D 平移长截图多块鲁棒配准与无损拼接画布
//
// 算法管线（抗固定吸顶栏 / 悬浮按钮 / 鼠标光标 / 滚动条 / ClearType 微差）：
//   1. 2D Hann 加窗 + 非加窗双路相位相关粗估 + 降采样多尺度中心块兜底搜索；
//   2. 3x3 网格多高纹理 Patch 模板精修 + 2px 邻域一致性中位数投票（天然免疫固定前景遮挡）；
//   3. 双重内点比例验收（全局重叠区内点率 + 前景纹理像素内点率），兼顾抗遮挡与防周期表格错位；
//   4. 偶发滑快失配后支持对已拼画布邻域高置信度重锚续接，避免一丢永死。
//
// 版权声明: Copyright (c) 2026 Yy1 (yuan278501381). All rights reserved.
// ─────────────────────────────────────────────────────────────────────────────

#include <opencv2/imgproc.hpp>
#include <algorithm>
#include <cmath>
#include <cstdint>
#include <mutex>
#include <optional>
#include <vector>

namespace tools3000::capture {

// One capture worker owns this canvas. Coordinates refer to the content under
// the viewport, so moving back over a previously seen area never appends it.
class ScrollPanCanvas {
public:
    enum class Result { Updated, Unchanged, Lost, Limit };

    const cv::Mat& image() const { return canvas_; }
    cv::Point currentPosition() const noexcept { return position_; }

    Result add(const cv::Mat& frame, bool horizontal, size_t budget,
               std::recursive_mutex* publishedImageMutex = nullptr) {
        if (frame.empty() || frame.type() != CV_8UC3 ||
            (!previous_.empty() && frame.size() != previous_.size())) {
            return Result::Lost;
        }
        if (!fits(frame.size(), budget)) return Result::Limit;

        cv::Point origin{};
        if (!previous_.empty()) {
            if (cv::norm(previous_, frame, cv::NORM_INF) == 0) return Result::Unchanged;
            auto shift = displacement(previous_, frame, horizontal);
            if (shift) {
                if (*shift == cv::Point{}) return Result::Unchanged;
                origin = position_ + *shift;
            } else {
                // 失配自愈：偶发滑快离开上一帧重叠区时，尝试向已拼画布最近已知邻域重锚
                auto reanchored = tryReanchorOnCanvas(frame, horizontal);
                if (!reanchored) return Result::Lost;
                if (*reanchored == position_) return Result::Unchanged;
                origin = *reanchored;
            }
        }

        const cv::Rect bounds = cv::Rect({}, canvas_.size()) | cv::Rect(origin, frame.size());
        if (!fits(bounds.size(), budget)) return Result::Limit;
        if (bounds.size() != canvas_.size()) {
            cv::Mat expanded(bounds.size(), frame.type(), cv::Scalar::all(255));
            cv::Mat expandedMask(bounds.size(), CV_8UC1, cv::Scalar(0));
            if (!canvas_.empty()) {
                const cv::Rect prevDst(-bounds.tl(), canvas_.size());
                canvas_.copyTo(expanded(prevDst));
                if (!validMask_.empty()) {
                    validMask_.copyTo(expandedMask(prevDst));
                }
            }
            canvas_ = std::move(expanded);
            validMask_ = std::move(expandedMask);
        }
        position_ = origin - bounds.tl();
        {
            // The filmstrip magnifier may read an already published canvas.
            std::unique_lock<std::recursive_mutex> guard;
            if (publishedImageMutex) guard = std::unique_lock(*publishedImageMutex);
            frame.copyTo(canvas_(cv::Rect(position_, frame.size())));
        }
        if (!validMask_.empty()) {
            validMask_(cv::Rect(position_, frame.size())).setTo(255);
        }
        previous_ = frame.clone();
        return Result::Updated;
    }

private:
    struct VerifiedMatch {
        cv::Point delta{};
        double score = 0.0;
        double inlierRatio = 0.0;
        double fgInlierRatio = 0.0;
        double meanInlierL1 = 255.0;
        int votes = 0;
    };

    static bool fits(cv::Size s, size_t budget) {
        return s.width <= 32767 && s.height <= 32767 &&
               size_t(s.width) * s.height <= budget / 3;
    }

    static bool hasUsableTexture(const cv::Mat& img) {
        cv::Scalar mean, sd;
        cv::meanStdDev(img, mean, sd);
        return sd.dot(sd) >= 10.0;
    }

    static void pushUniqueCandidate(std::vector<cv::Point>& list, cv::Point p, int mergeRadius = 4) {
        for (const auto& e : list) {
            if (std::abs(e.x - p.x) <= mergeRadius && std::abs(e.y - p.y) <= mergeRadius) return;
        }
        list.push_back(p);
    }

    // 评估单个精确位移 delta 在重叠区上的全局内点率 + 前景纹理像素内点率（免疫固定 UI/光标，同时拒绝周期网格错位）
    static bool verifyOverlap(const cv::Mat& a, const cv::Mat& b, cv::Point delta,
                              bool strictMode, VerifiedMatch& out) {
        const cv::Rect full(cv::Point{}, a.size());
        const cv::Rect common = full & (full - delta);
        if (common.area() < full.area() / 4 || common.width < 16 || common.height < 16) return false;

        // 略微收缩 2% 边缘以避开外框/滚动条微变（小图保持 0 收缩）
        const int mx = (common.width >= 160) ? (std::min)(6, common.width / 50) : 0;
        const int my = (common.height >= 160) ? (std::min)(6, common.height / 50) : 0;
        const cv::Rect evalRect(common.x + mx, common.y + my,
                                (std::max)(12, common.width - 2 * mx),
                                (std::max)(12, common.height - 2 * my));

        const cv::Mat roiA = a(evalRect + delta);
        const cv::Mat roiB = b(evalRect);
        // 跨帧同屏坐标视图：用于精准识别固定吸顶栏 / 侧栏 / 悬浮按钮等「在屏幕上静止的高对比前景 UI」
        const cv::Mat samePosA = a(evalRect);

        // 统计每像素背景基色（均值），用于区分白底表格上的前景文字/线条与空白背景
        const cv::Scalar meanB = cv::mean(roiB);
        const int bg0 = cvRound(meanB[0]);
        const int bg1 = cvRound(meanB[1]);
        const int bg2 = cvRound(meanB[2]);

        // 超过 250k 像素时采用 2x 步进采样保持每帧 < 4ms
        const int step = (evalRect.area() > 260000) ? 2 : 1;
        std::uint64_t rawTotalPx = 0;
        std::uint64_t staticUiMaskedPx = 0;
        std::uint64_t totalPx = 0;
        std::uint64_t inlierPx = 0;
        std::uint64_t inlierL1Sum = 0;
        std::uint64_t fgPx = 0;
        std::uint64_t fgInlierPx = 0;

        constexpr int kPixelInlierThreshSum = 42; // 3 通道平均每通道 <= 14
        constexpr int kFgDiffThreshSum = 45;      // 偏离底色平均每通道 >= 15 视为前景纹理像素
        constexpr int kStaticUiSamePosMaxSum = 18; // 同屏幕坐标跨帧几乎无变化，视为静止区域

        for (int y = 0; y < evalRect.height; y += step) {
            const uchar* pa = roiA.ptr<uchar>(y);
            const uchar* pb = roiB.ptr<uchar>(y);
            const uchar* ps = samePosA.ptr<uchar>(y);
            for (int x = 0; x < evalRect.width; x += step) {
                const int idx = x * 3;
                ++rawTotalPx;
                const int d0 = std::abs(int(pa[idx]) - int(pb[idx]));
                const int d1 = std::abs(int(pa[idx + 1]) - int(pb[idx + 1]));
                const int d2 = std::abs(int(pa[idx + 2]) - int(pb[idx + 2]));
                const int diffSum = d0 + d1 + d2;
                const bool isInlier = (diffSum <= kPixelInlierThreshSum);

                const int fgDist = std::abs(int(pb[idx]) - bg0) +
                                   std::abs(int(pb[idx + 1]) - bg1) +
                                   std::abs(int(pb[idx + 2]) - bg2);
                const bool isFg = (fgDist >= kFgDiffThreshSum);

                // Static-Foreground Self-Masking：若某像素在位移对齐后失配，但在同屏幕坐标 (a vs b)
                // 跨帧纹丝不动且属于高对比前景（典型如深色吸顶栏、悬浮按钮、固定侧边栏），
                // 则该像素属于固定 UI 遮挡而非滚动正文错位，不计入失配惩罚。
                if (!isInlier && isFg) {
                    const int samePosDiff = std::abs(int(ps[idx]) - int(pb[idx])) +
                                            std::abs(int(ps[idx + 1]) - int(pb[idx + 1])) +
                                            std::abs(int(ps[idx + 2]) - int(pb[idx + 2]));
                    if (samePosDiff <= kStaticUiSamePosMaxSum) {
                        ++staticUiMaskedPx;
                        continue;
                    }
                }

                ++totalPx;
                if (isInlier) {
                    ++inlierPx;
                    inlierL1Sum += static_cast<std::uint64_t>(diffSum);
                }
                if (isFg) {
                    ++fgPx;
                    if (isInlier) ++fgInlierPx;
                }
            }
        }
        // 安全防线：若静止 UI 遮蔽超过 45% 评估面积（如几乎全屏未滚），拒绝通过防退化误匹配
        if (rawTotalPx == 0 || totalPx == 0 || inlierPx == 0) return false;
        if (double(staticUiMaskedPx) > double(rawTotalPx) * 0.45) return false;

        const double inlierRatio = double(inlierPx) / double(totalPx);
        const double meanInlierL1 = double(inlierL1Sum) / double(inlierPx * 3);
        const double fgInlierRatio = (fgPx >= 48) ? (double(fgInlierPx) / double(fgPx)) : inlierRatio;

        const double minInlier = strictMode ? 0.74 : 0.65;
        const double minFgInlier = strictMode ? 0.70 : 0.62;
        const double maxMeanL1 = strictMode ? 5.0 : 6.5;

        if (inlierRatio < minInlier) return false;
        if (fgPx >= 48 && fgInlierRatio < minFgInlier) return false;
        if (meanInlierL1 > maxMeanL1) return false;

        out.delta = delta;
        out.inlierRatio = inlierRatio;
        out.fgInlierRatio = fgInlierRatio;
        out.meanInlierL1 = meanInlierL1;
        out.score = inlierRatio * 0.45 + fgInlierRatio * 0.45 +
                    std::max(0.0, 1.0 - meanInlierL1 / 12.0) * 0.10;
        return true;
    }

    // 在给定粗位移附近通过 3x3 多网格高纹理块投票精修位移，天然免疫落在固定导航栏/缩放按钮/光标上的离群块
    static std::optional<VerifiedMatch> refineWithMultiPatchConsensus(
        const cv::Mat& a, const cv::Mat& b, cv::Point coarse, int radius, bool horizontal) {
        const cv::Rect full(cv::Point{}, a.size());
        if (horizontal) {
            if (std::abs(coarse.y) > std::max(radius, 18)) return {};
            coarse.y = 0;
        }
        const cv::Rect common = full & (full - coarse);
        if (common.area() < full.area() / 4 || common.width < 24 || common.height < 24) return {};

        const int marginX = (common.width >= 160) ? (std::min)(12, common.width / 25) : 0;
        const int marginY = (common.height >= 160) ? (std::min)(12, common.height / 25) : 0;
        const cv::Rect inner(common.x + marginX, common.y + marginY,
                             (std::max)(20, common.width - 2 * marginX),
                             (std::max)(20, common.height - 2 * marginY));

        const cv::Size patchSz(std::clamp(inner.width / 4, 24, 96),
                               std::clamp(inner.height / 4, 24, 80));
        if (patchSz.width >= inner.width || patchSz.height >= inner.height) {
            // 极小重叠区退化为单中心块
            VerifiedMatch direct{};
            if (verifyOverlap(a, b, coarse, false, direct)) {
                direct.votes = 1;
                return direct;
            }
            return {};
        }

        struct PatchVote {
            cv::Point delta{};
            double peak = 0.0;
        };
        std::vector<PatchVote> votes;
        votes.reserve(9);
        int texturedPatches = 0;

        for (int gy = 0; gy < 3; ++gy) {
            for (int gx = 0; gx < 3; ++gx) {
                const int px = inner.x + (inner.width - patchSz.width) * gx / 2;
                const int py = inner.y + (inner.height - patchSz.height) * gy / 2;
                const cv::Rect patchRect(px, py, patchSz.width, patchSz.height);
                cv::Scalar mean, sd;
                cv::meanStdDev(b(patchRect), mean, sd);
                if (sd.dot(sd) < 12.0) continue;
                ++texturedPatches;

                cv::Rect search = patchRect + coarse;
                search.x -= radius;
                search.width += 2 * radius;
                if (!horizontal) {
                    search.y -= radius;
                    search.height += 2 * radius;
                }
                search &= full;
                if (search.width < patchRect.width || search.height < patchRect.height) continue;

                cv::Mat scores;
                cv::matchTemplate(a(search), b(patchRect), scores, cv::TM_CCOEFF_NORMED);
                double peak = 0.0;
                cv::Point where{};
                cv::minMaxLoc(scores, nullptr, &peak, nullptr, &where);
                if (!std::isfinite(peak) || peak < 0.78) continue;

                cv::Point d = search.tl() + where - patchRect.tl();
                if (horizontal) d.y = 0;
                votes.push_back({d, peak});
            }
        }
        if (votes.empty()) return {};

        // 2px 邻域聚类投票：取票数最多的集群，其次按峰值总和择优
        size_t bestIdx = 0;
        int bestCount = 0;
        double bestPeakSum = -1.0;
        for (size_t i = 0; i < votes.size(); ++i) {
            int cnt = 0;
            double psum = 0.0;
            for (const auto& v : votes) {
                if (std::abs(v.delta.x - votes[i].delta.x) <= 2 &&
                    std::abs(v.delta.y - votes[i].delta.y) <= 2) {
                    ++cnt;
                    psum += v.peak;
                }
            }
            if (cnt > bestCount || (cnt == bestCount && psum > bestPeakSum)) {
                bestCount = cnt;
                bestPeakSum = psum;
                bestIdx = i;
            }
        }

        // 收集胜出聚类中的所有位移取中位数
        std::vector<int> xs, ys;
        xs.reserve(bestCount);
        ys.reserve(bestCount);
        double maxClusterPeak = 0.0;
        for (const auto& v : votes) {
            if (std::abs(v.delta.x - votes[bestIdx].delta.x) <= 2 &&
                std::abs(v.delta.y - votes[bestIdx].delta.y) <= 2) {
                xs.push_back(v.delta.x);
                ys.push_back(v.delta.y);
                maxClusterPeak = (std::max)(maxClusterPeak, v.peak);
            }
        }
        std::sort(xs.begin(), xs.end());
        std::sort(ys.begin(), ys.end());
        cv::Point refined(xs[xs.size() / 2], horizontal ? 0 : ys[ys.size() / 2]);

        // 若场景有 >=3 个纹理块但仅 1 块命中，要求极高相关度与严格全图内点验收
        const bool needStrict = (texturedPatches >= 3 && bestCount < 2);
        if (needStrict && maxClusterPeak < 0.90) return {};

        VerifiedMatch vm{};
        if (!verifyOverlap(a, b, refined, needStrict, vm)) return {};
        vm.votes = bestCount;
        return vm;
    }

    // Estimate translation on a bounded grayscale image. Combines windowed & unwindowed
    // FFT phase correlation plus downscaled template fallback, verified by multi-patch consensus.
    static std::optional<cv::Point> displacement(const cv::Mat& a, const cv::Mat& b, bool horizontal) {
        if (a.cols < 24 || a.rows < 24) return {};
        if (!hasUsableTexture(a) || !hasUsableTexture(b)) return {};

        const double scale = std::min(1.0, 512.0 / double(std::max(a.cols, a.rows)));
        const cv::Size small(std::max(16, cvRound(a.cols * scale)),
                             std::max(16, cvRound(a.rows * scale)));
        auto prepareGrayF32 = [&](const cv::Mat& src) {
            cv::Mat gray, reduced;
            cv::cvtColor(src, gray, cv::COLOR_BGR2GRAY);
            cv::resize(gray, reduced, small, 0, 0, cv::INTER_AREA);
            reduced.convertTo(reduced, CV_32F);
            reduced -= cv::mean(reduced)[0];
            return reduced;
        };

        cv::Mat before = prepareGrayF32(a);
        cv::Mat after = prepareGrayF32(b);
        const double sx = double(a.cols) / double(small.width);
        const double sy = double(a.rows) / double(small.height);
        const int radius = std::clamp(cvCeil(2.5 * std::max(sx, sy)), 4, 48);
        const int dftW = cv::getOptimalDFTSize(small.width);
        const int dftH = cv::getOptimalDFTSize(small.height);

        std::vector<cv::Point> coarseCandidates;
        coarseCandidates.reserve(16);

        auto addPhaseCandidates = [&](const cv::Point2d& raw, double conf, double minConf) {
            if (!std::isfinite(raw.x) || !std::isfinite(raw.y) || !(conf > minConf)) return;
            for (int ix : {0, raw.x > 0 ? -1 : 1}) {
                for (int iy : {0, raw.y > 0 ? -1 : 1}) {
                    cv::Point d(cvRound((raw.x + ix * dftW) * sx),
                                cvRound((raw.y + iy * dftH) * sy));
                    if (horizontal && std::abs(d.y) > std::max(radius, 18)) continue;
                    if (horizontal) d.y = 0;
                    pushUniqueCandidate(coarseCandidates, d);
                }
            }
        };

        // 1a. 加 2D Hann 窗相位相关（显著抑制窗口边缘突变导致的频谱泄露，提升真实网页/地图鲁棒性）
        cv::Mat hannWin;
        cv::createHanningWindow(hannWin, small, CV_32F);
        double confWin = 0.0;
        const auto rawWin = cv::phaseCorrelate(after, before, hannWin, &confWin);
        addPhaseCandidates(rawWin, confWin, 0.04);

        // 1b. 非加窗相位相关（兼容边界丰富纹理的大位移缠绕）
        double confRaw = 0.0;
        const auto rawUnwin = cv::phaseCorrelate(after, before, cv::noArray(), &confRaw);
        addPhaseCandidates(rawUnwin, confRaw, 0.055);

        // 1c. 降采样中心多块模板粗搜兜底（在固定栏+大留白导致 FFT 峰值被吸引至 (0,0) 时直接破局）
        {
            const double tinyScale = std::min(1.0, 220.0 / double(std::max(a.cols, a.rows)));
            const cv::Size tinySz(std::max(24, cvRound(a.cols * tinyScale)),
                                  std::max(24, cvRound(a.rows * tinyScale)));
            cv::Mat gA, gB, tA, tB;
            cv::cvtColor(a, gA, cv::COLOR_BGR2GRAY);
            cv::cvtColor(b, gB, cv::COLOR_BGR2GRAY);
            cv::resize(gA, tA, tinySz, 0, 0, cv::INTER_AREA);
            cv::resize(gB, tB, tinySz, 0, 0, cv::INTER_AREA);

            const double tsx = double(a.cols) / double(tinySz.width);
            const double tsy = double(a.rows) / double(tinySz.height);
            const int tw = std::max(12, tinySz.width / 2);
            const int th = std::max(12, tinySz.height / 2);
            const cv::Rect subRects[3] = {
                cv::Rect((tinySz.width - tw) / 2, (tinySz.height - th) / 2, tw, th),
                cv::Rect(tinySz.width / 8, (tinySz.height - th) / 2, tw, th),
                cv::Rect(std::max(0, tinySz.width - tw - tinySz.width / 8), (tinySz.height - th) / 2, tw, th),
            };
            for (const auto& sr : subRects) {
                const cv::Rect clipped = sr & cv::Rect(0, 0, tinySz.width, tinySz.height);
                if (clipped.width < 12 || clipped.height < 12) continue;
                cv::Scalar m, sd;
                cv::meanStdDev(tB(clipped), m, sd);
                if (sd[0] < 3.0) continue;
                cv::Rect searchArea(0, horizontal ? std::max(0, clipped.y - 2) : 0,
                                    tinySz.width,
                                    horizontal ? std::min(tinySz.height - std::max(0, clipped.y - 2), clipped.height + 4) : tinySz.height);
                if (searchArea.width < clipped.width || searchArea.height < clipped.height) continue;
                cv::Mat res;
                cv::matchTemplate(tA(searchArea), tB(clipped), res, cv::TM_CCOEFF_NORMED);
                double pk = 0.0;
                cv::Point loc{};
                cv::minMaxLoc(res, nullptr, &pk, nullptr, &loc);
                if (std::isfinite(pk) && pk >= 0.72) {
                    const int dx = cvRound((searchArea.x + loc.x - clipped.x) * tsx);
                    const int dy = horizontal ? 0 : cvRound((searchArea.y + loc.y - clipped.y) * tsy);
                    pushUniqueCandidate(coarseCandidates, cv::Point(dx, dy));
                }
            }
        }

        // 始终加入 (0, 0) 对照候选，避免画面未平移仅有光标移动/局部动画时被误判为 Lost
        pushUniqueCandidate(coarseCandidates, cv::Point(0, 0), 2);

        std::vector<VerifiedMatch> verified;
        verified.reserve(coarseCandidates.size());
        for (const auto& cand : coarseCandidates) {
            auto m = refineWithMultiPatchConsensus(a, b, cand, radius, horizontal);
            if (!m) continue;
            bool dup = false;
            for (auto& existing : verified) {
                if (existing.delta == m->delta) {
                    if (m->score > existing.score) existing = *m;
                    dup = true;
                    break;
                }
            }
            if (!dup) verified.push_back(*m);
        }
        if (verified.empty()) return {};

        std::sort(verified.begin(), verified.end(), [](const VerifiedMatch& lhs, const VerifiedMatch& rhs) {
            if (std::abs(lhs.score - rhs.score) > 0.015) return lhs.score > rhs.score;
            if (lhs.votes != rhs.votes) return lhs.votes > rhs.votes;
            return lhs.meanInlierL1 < rhs.meanInlierL1;
        });

        // 若存在两个完全不同且得分难分伯仲的非零周期错位解，判定歧义拒绝以保护零错拼
        if (verified.size() >= 2 &&
            verified[0].delta != cv::Point{} &&
            verified[1].delta != cv::Point{} &&
            (std::abs(verified[0].delta.x - verified[1].delta.x) > 3 ||
             std::abs(verified[0].delta.y - verified[1].delta.y) > 3) &&
            std::abs(verified[0].score - verified[1].score) < 0.025 &&
            verified[0].meanInlierL1 > 1.5) {
            return {};
        }

        // 水平模式特防：如果 (0,0) 未胜出而用户实际做的是纯纵向滚动，前面 refine 已按 horizontal 过滤；
        // 但若仅有局部动态导致 (0,0) 勉强过关而真实无位移，返回 (0,0) 供上层判 Unchanged。
        return verified.front().delta;
    }

    // 当偶发滑快导致相对 previous_ 失配时，在已拼画布 canvas_ 中以 position_ 为中心做一次局部重锚
    std::optional<cv::Point> tryReanchorOnCanvas(const cv::Mat& frame, bool horizontal) const {
        if (canvas_.empty() || validMask_.empty()) return {};
        if (canvas_.cols == frame.cols && canvas_.rows == frame.rows) return {};
        if (!hasUsableTexture(frame)) return {};

        const int padX = frame.cols;
        const int padY = horizontal ? 0 : frame.rows;
        const cv::Rect searchCanvas =
            cv::Rect(position_.x - padX, position_.y - padY,
                     frame.cols + 2 * padX, frame.rows + 2 * padY) &
            cv::Rect(0, 0, canvas_.cols, canvas_.rows);
        if (searchCanvas.width < frame.cols || searchCanvas.height < frame.rows) return {};

        const double s = std::min(1.0, 240.0 / double(std::max(frame.cols, frame.rows)));
        const cv::Size fSmall(std::max(20, cvRound(frame.cols * s)),
                              std::max(20, cvRound(frame.rows * s)));
        const cv::Size cSmall(std::max(fSmall.width, cvRound(searchCanvas.width * s)),
                              std::max(fSmall.height, cvRound(searchCanvas.height * s)));

        cv::Mat gC, gF, sC, sF;
        cv::cvtColor(canvas_(searchCanvas), gC, cv::COLOR_BGR2GRAY);
        cv::cvtColor(frame, gF, cv::COLOR_BGR2GRAY);
        cv::resize(gC, sC, cSmall, 0, 0, cv::INTER_AREA);
        cv::resize(gF, sF, fSmall, 0, 0, cv::INTER_AREA);

        // 用中心 50% 子块在局部画布上寻找粗位置
        const cv::Rect innerS(fSmall.width / 4, fSmall.height / 4,
                              std::max(10, fSmall.width / 2), std::max(10, fSmall.height / 2));
        if (sC.cols < innerS.width || sC.rows < innerS.height) return {};
        cv::Mat res;
        cv::matchTemplate(sC, sF(innerS), res, cv::TM_CCOEFF_NORMED);
        double pk = 0.0;
        cv::Point loc{};
        cv::minMaxLoc(res, nullptr, &pk, nullptr, &loc);
        if (!std::isfinite(pk) || pk < 0.80) return {};

        const double invX = double(searchCanvas.width) / double(cSmall.width);
        const double invY = double(searchCanvas.height) / double(cSmall.height);
        int candX = searchCanvas.x + cvRound((loc.x - innerS.x) * invX);
        int candY = horizontal ? position_.y : (searchCanvas.y + cvRound((loc.y - innerS.y) * invY));
        candX = std::clamp(candX, 0, std::max(0, canvas_.cols - frame.cols));
        candY = std::clamp(candY, 0, std::max(0, canvas_.rows - frame.rows));

        // 仅允许锚定到已真实填充像素 >= 85% 的画布区域，避免落到白色未填洞
        const cv::Rect roi(candX, candY, frame.cols, frame.rows);
        const double filledRatio = cv::mean(validMask_(roi))[0] / 255.0;
        if (filledRatio < 0.85) return {};

        // 复用严格多块配准验证相对 roi 的精细偏移
        auto fine = displacement(canvas_(roi), frame, horizontal);
        if (!fine) return {};
        cv::Point finalPos = roi.tl() + *fine;
        if (horizontal) finalPos.y = position_.y;
        return finalPos;
    }

    cv::Mat canvas_, validMask_, previous_;
    cv::Point position_{};
};

} // namespace tools3000::capture

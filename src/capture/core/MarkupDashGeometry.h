#pragma once
#ifndef TOOLS3000_CAPTURE_MARKUPDASHGEOMETRY_H
#define TOOLS3000_CAPTURE_MARKUPDASHGEOMETRY_H

#include "capture/core/MarkupCurveGeometry.h"
#include "capture/core/MarkupEngine.h"

#include <algorithm>
#include <cmath>
#include <vector>

namespace tools3000::capture::dash_geom {

/// 自适应相位锁定虚线/点线/点划线求解结果（100% renderer-agnostic SSOT，Direct2D 与 OpenCV/GDI+ 共用）
struct AdaptiveDashResult {
    /// 实线子折线集合（Dashed / DashDot 的长线段，或极短路径兜底线段；使用圆帽绘制）
    std::vector<std::vector<FloatPoint2D>> segments;
    /// 独立正圆点圆心集合（Dotted 的全部点，以及 DashDot 的中间圆点；直接按线宽直径实心绘圆）
    std::vector<FloatPoint2D> dots;
    /// 求解后的实际周期缩放系数（用于单元测试断言与诊断）
    float scaleFactor = 1.0f;
    /// 实际生成的实线段数量
    size_t dashCount = 0;
};

/// 端帽几何退让度量（SSOT：确保实线无缝插入、虚线/点线在端帽真实外缘前留出等宽呼吸间隙不粘连）
struct CapTrimMetrics {
    /// 实线模式下连杆末端回缩距离（从路径端点沿内侧弧长回退）
    float solidTrim = 0.0f;
    /// 虚线/点线模式下端帽朝向连杆侧的真实外边缘弧长距离
    float dashedVisualEdge = 0.0f;
    /// 虚线/点线在该端点前是否应留出一段标准呼吸间隙（避免首尾虚线粘在圆点/箭头底边上）
    bool dashedCleanGap = false;
};

/// 基准虚线/点线/点划线度量（以中心线弧长表示，已显式计入圆帽两端各 +0.5*thick 的墨水延伸）
struct DashBaseMetrics {
    float dashLen = 10.0f;
    float gapLen = 8.0f;
    float dotStep = 8.0f;
    float dashDotGap = 7.0f;
};

inline DashBaseMetrics computeBaseDashMetrics(float thickness) noexcept {
    const float w = (std::max)(1.0f, thickness);
    DashBaseMetrics m;
    // 圆帽会在每段 dash 两端各多出 0.5*w，因此 center-to-center 间隙必须额外 +w 才能维持清晰视觉净空
    m.dashLen = (std::max)(9.0f, 2.35f * w);
    m.gapLen = (std::max)(6.5f, 1.85f * w) + w;
    m.dotStep = (std::max)(6.0f, 2.35f * w);
    m.dashDotGap = (std::max)(5.5f, 1.65f * w) + w;
    return m;
}

inline CapTrimMetrics computeCapTrimMetrics(LineCapStyle cap, float thickness, double maxHeadLen = 0.0) noexcept {
    CapTrimMetrics m{};
    if (cap == LineCapStyle::None) return m;

    const double t = static_cast<double>((std::max)(1.0f, thickness));
    double headLen = (std::max)(12.0, t * 3.5);
    if (maxHeadLen > 4.0 && headLen > maxHeadLen) {
        headLen = maxHeadLen;
    }
    const double outlineW = (std::max)(1.0, t * 0.85);

    switch (cap) {
        case LineCapStyle::None:
            break;
        case LineCapStyle::OpenArrow:
            // OpenArrow 两条斜翼从尖端张开，实线连到尖端内侧；虚线在尖端内侧保留极短干净呼吸间距防止顶穿尖角
            m.solidTrim = 0.0f;
            m.dashedVisualEdge = static_cast<float>(t * 0.65);
            m.dashedCleanGap = true;
            break;
        case LineCapStyle::SolidTriangle:
            m.solidTrim = static_cast<float>(headLen * 0.88);
            m.dashedVisualEdge = static_cast<float>(headLen);
            m.dashedCleanGap = true;
            break;
        case LineCapStyle::HollowTriangle: {
            double triLen = (std::max)(15.0, t * 3.8);
            if (maxHeadLen > 4.0 && triLen > maxHeadLen) triLen = maxHeadLen;
            m.solidTrim = static_cast<float>(triLen + t * 0.45);
            m.dashedVisualEdge = static_cast<float>(triLen + outlineW * 0.5);
            m.dashedCleanGap = true;
            break;
        }
        case LineCapStyle::StealthArrow:
            m.solidTrim = static_cast<float>(headLen * 0.65);
            m.dashedVisualEdge = static_cast<float>(headLen * 0.72);
            m.dashedCleanGap = true;
            break;
        case LineCapStyle::SolidCircle: {
            double rad = (std::max)(4.5, t * 1.45);
            if (maxHeadLen > 4.0 && rad * 1.6 > maxHeadLen) {
                rad = (std::max)(2.5, maxHeadLen / 1.6);
            }
            // 圆心在 tip - 0.6*rad 处，朝连杆方向的外边缘位于 tip - 1.6*rad
            m.solidTrim = static_cast<float>(rad * 0.6);
            m.dashedVisualEdge = static_cast<float>(rad * 1.6);
            m.dashedCleanGap = true;
            break;
        }
        case LineCapStyle::HollowCircle: {
            double rad = (std::max)(5.5, t * 1.65);
            if (maxHeadLen > 4.0 && rad * 2.0 > maxHeadLen) {
                rad = (std::max)(2.5, maxHeadLen * 0.5);
            }
            m.solidTrim = static_cast<float>(rad * 2.0 + t * 0.35);
            m.dashedVisualEdge = static_cast<float>(rad * 2.0 + outlineW * 0.5);
            m.dashedCleanGap = true;
            break;
        }
        case LineCapStyle::SolidDiamond: {
            double dLen = headLen * 0.96;
            if (maxHeadLen > 4.0 && dLen > maxHeadLen) dLen = maxHeadLen;
            m.solidTrim = static_cast<float>(dLen * 0.85);
            m.dashedVisualEdge = static_cast<float>(dLen);
            m.dashedCleanGap = true;
            break;
        }
        case LineCapStyle::HollowDiamond: {
            double dLen = headLen * 1.05;
            if (maxHeadLen > 4.0 && dLen > maxHeadLen) dLen = maxHeadLen;
            m.solidTrim = static_cast<float>(dLen + t * 0.35);
            m.dashedVisualEdge = static_cast<float>(dLen + outlineW * 0.5);
            m.dashedCleanGap = true;
            break;
        }
        case LineCapStyle::BarStop:
            m.solidTrim = 0.0f;
            m.dashedVisualEdge = static_cast<float>(t * 0.55);
            m.dashedCleanGap = true;
            break;
    }
    return m;
}

namespace detail {

inline void buildCumulativeLengths(const std::vector<FloatPoint2D>& pts,
                                   bool closed,
                                   std::vector<FloatPoint2D>& outRing,
                                   std::vector<float>& outCum) {
    outRing.clear();
    outCum.clear();
    if (pts.size() < 2) return;

    outRing.reserve(pts.size() + (closed ? 1 : 0));
    for (const auto& p : pts) {
        if (outRing.empty() || std::hypot(p.x - outRing.back().x, p.y - outRing.back().y) > 1e-4f) {
            outRing.push_back(p);
        }
    }
    if (outRing.size() < 2) return;

    if (closed) {
        const float closeGap = std::hypot(outRing.front().x - outRing.back().x,
                                          outRing.front().y - outRing.back().y);
        if (closeGap > 1e-4f) {
            outRing.push_back(outRing.front());
        }
    }

    outCum.resize(outRing.size(), 0.0f);
    for (size_t i = 1; i < outRing.size(); ++i) {
        outCum[i] = outCum[i - 1] + std::hypot(outRing[i].x - outRing[i - 1].x,
                                               outRing[i].y - outRing[i - 1].y);
    }
}

inline FloatPoint2D sampleAlongArc(const std::vector<FloatPoint2D>& ring,
                                   const std::vector<float>& cum,
                                   float dist) noexcept {
    if (ring.empty()) return {0.0f, 0.0f};
    if (ring.size() == 1 || cum.empty()) return ring.front();
    const float total = cum.back();
    if (total <= 1e-5f) return ring.front();
    const float d = std::clamp(dist, 0.0f, total);
    auto it = std::lower_bound(cum.begin(), cum.end(), d);
    if (it == cum.begin()) return ring.front();
    if (it == cum.end()) return ring.back();
    const size_t idx = static_cast<size_t>(it - cum.begin());
    const float s0 = cum[idx - 1];
    const float s1 = cum[idx];
    const float seg = s1 - s0;
    const float r = (seg > 1e-5f) ? std::clamp((d - s0) / seg, 0.0f, 1.0f) : 0.0f;
    return {
        ring[idx - 1].x + (ring[idx].x - ring[idx - 1].x) * r,
        ring[idx - 1].y + (ring[idx].y - ring[idx - 1].y) * r
    };
}

inline std::vector<FloatPoint2D> extractArcSlice(const std::vector<FloatPoint2D>& ring,
                                                 const std::vector<float>& cum,
                                                 float s0,
                                                 float s1) {
    std::vector<FloatPoint2D> out;
    if (ring.size() < 2 || cum.size() != ring.size()) return out;
    const float total = cum.back();
    if (total <= 1e-5f) return out;
    s0 = std::clamp(s0, 0.0f, total);
    s1 = std::clamp(s1, 0.0f, total);
    if (s1 <= s0 + 1e-4f) return out;

    out.push_back(sampleAlongArc(ring, cum, s0));
    auto it = std::upper_bound(cum.begin(), cum.end(), s0 + 1e-4f);
    for (; it != cum.end() && *it < s1 - 1e-4f; ++it) {
        const size_t idx = static_cast<size_t>(it - cum.begin());
        const FloatPoint2D& p = ring[idx];
        if (std::hypot(p.x - out.back().x, p.y - out.back().y) > 1e-3f) {
            out.push_back(p);
        }
    }
    const FloatPoint2D endP = sampleAlongArc(ring, cum, s1);
    if (std::hypot(endP.x - out.back().x, endP.y - out.back().y) > 1e-4f) {
        out.push_back(endP);
    }
    return out;
}

inline std::vector<FloatPoint2D> extractWrappedClosedArcSlice(const std::vector<FloatPoint2D>& ring,
                                                              const std::vector<float>& cum,
                                                              float s0,
                                                              float s1) {
    const float total = cum.empty() ? 0.0f : cum.back();
    if (total <= 1e-5f) return {};
    float a = std::fmod(s0, total);
    if (a < 0.0f) a += total;
    const float len = s1 - s0;
    if (len <= 1e-4f) return {};
    if (a + len <= total + 1e-4f) {
        return extractArcSlice(ring, cum, a, (std::min)(total, a + len));
    }
    // 跨过闭合起点 [a, total] + [0, a + len - total] 拼成一条连续无缝子折线
    auto part1 = extractArcSlice(ring, cum, a, total);
    auto part2 = extractArcSlice(ring, cum, 0.0f, a + len - total);
    if (part1.empty()) return part2;
    for (size_t i = 0; i < part2.size(); ++i) {
        if (std::hypot(part2[i].x - part1.back().x, part2[i].y - part1.back().y) > 1e-3f) {
            part1.push_back(part2[i]);
        }
    }
    return part1;
}

inline FloatPoint2D sampleWrappedClosedPoint(const std::vector<FloatPoint2D>& ring,
                                             const std::vector<float>& cum,
                                             float s) noexcept {
    const float total = cum.empty() ? 0.0f : cum.back();
    if (total <= 1e-5f) return ring.empty() ? FloatPoint2D{0.0f, 0.0f} : ring.front();
    float a = std::fmod(s, total);
    if (a < 0.0f) a += total;
    return sampleAlongArc(ring, cum, a);
}

inline FloatPoint2D computeUnitTangent(const std::vector<FloatPoint2D>& ring,
                                       const std::vector<float>& cum,
                                       bool closed,
                                       float s,
                                       float probe = 2.0f) noexcept {
    const float total = cum.empty() ? 0.0f : cum.back();
    if (total <= 1e-5f) return {1.0f, 0.0f};
    const float eps = (std::min)(probe, total * 0.25f);
    FloatPoint2D pBefore{};
    FloatPoint2D pAfter{};
    if (closed) {
        pBefore = sampleWrappedClosedPoint(ring, cum, s - eps);
        pAfter = sampleWrappedClosedPoint(ring, cum, s + eps);
    } else {
        pBefore = sampleAlongArc(ring, cum, (std::max)(0.0f, s - eps));
        pAfter = sampleAlongArc(ring, cum, (std::min)(total, s + eps));
    }
    const float dx = pAfter.x - pBefore.x;
    const float dy = pAfter.y - pBefore.y;
    const float len = std::hypot(dx, dy);
    if (len <= 1e-5f) return {1.0f, 0.0f};
    return {dx / len, dy / len};
}

} // namespace detail

/// 模式 A：开放路径自适应相位锁定求解
/// - startInset / endInset：从起/终点向内退让的弧长（如端帽真实外缘距离）
/// - startHasGap / endHasGap：是否在起/终点端帽与第一/最后一根虚线（或点）之间保留等宽呼吸间隙
///   * 无端帽（false, false）：首尾顶格为完整对称实线段 / 端点圆点
///   * 双端帽（true, true，如图二圆点+箭头）：起止均为标准呼吸间隙，中间全部虚线 100% 完整且等长对称，彻底杜绝粘尾与半截碎点！
inline AdaptiveDashResult solveOpenAdaptiveDash(const std::vector<FloatPoint2D>& polyline,
                                                float thickness,
                                                LineStyle style,
                                                float startInset = 0.0f,
                                                float endInset = 0.0f,
                                                bool startHasGap = false,
                                                bool endHasGap = false) {
    AdaptiveDashResult res;
    if (polyline.size() < 2) return res;

    std::vector<FloatPoint2D> ring;
    std::vector<float> cum;
    detail::buildCumulativeLengths(polyline, false, ring, cum);
    if (ring.size() < 2 || cum.empty()) return res;

    const float totalLen = cum.back();
    const float sStart = std::clamp(startInset, 0.0f, totalLen);
    const float sEnd = std::clamp(totalLen - endInset, sStart, totalLen);
    const float effLen = sEnd - sStart;
    if (effLen <= 0.5f) return res;

    if (style == LineStyle::Solid) {
        auto seg = detail::extractArcSlice(ring, cum, sStart, sEnd);
        if (seg.size() >= 2) {
            res.segments.push_back(std::move(seg));
            res.dashCount = 1;
        }
        return res;
    }

    const auto bm = computeBaseDashMetrics(thickness);
    const int leadGap = startHasGap ? 1 : 0;
    const int trailGap = endHasGap ? 1 : 0;

    if (style == LineStyle::Dotted) {
        // 放置 N 颗正圆点：若无端帽则首尾各一颗，若有端帽则两端各让出 1 份等宽间隔
        const float rawIntervals = effLen / bm.dotStep;
        int intervals = (std::max)(1, static_cast<int>(std::lround(rawIntervals)));
        int minIntervals = 1 + leadGap + trailGap;
        if (leadGap + trailGap > 0) {
            // 至少放 1 颗居中点（两端有帽时需 >= 2 段间隔；单端有帽时 >= 1 段间隔）
            minIntervals = (std::max)(leadGap + trailGap, 1);
            if (intervals < minIntervals) {
                if (effLen < bm.dotStep * 0.65f) {
                    return res; // 端帽几乎顶在一起，不再硬塞粘连点
                }
                intervals = minIntervals;
            }
        }
        const int numDots = intervals + 1 - leadGap - trailGap;
        if (numDots <= 0) return res;
        const float step = effLen / static_cast<float>(intervals);
        res.scaleFactor = step / bm.dotStep;
        res.dots.reserve(static_cast<size_t>(numDots));
        for (int k = 0; k < numDots; ++k) {
            const float s = sStart + static_cast<float>(k + leadGap) * step;
            res.dots.push_back(detail::sampleAlongArc(ring, cum, s));
        }
        res.dashCount = res.dots.size();
        return res;
    }

    if (style == LineStyle::DashDot) {
        // 对称构型：[leadGap?] + Dash + K*(gap + Dot + gap + Dash) + [trailGap?]
        // 永远以完整 Dash 开头、完整 Dash 收尾，绝不以半截虚线或悬空孤点收尾
        const float d0 = bm.dashLen;
        const float g0 = bm.dashDotGap;
        const float unit0 = d0 + 2.0f * g0;
        const float extraGaps0 = static_cast<float>(leadGap + trailGap) * g0;

        if (effLen < d0 * 0.55f + extraGaps0 * 0.5f) {
            if (leadGap + trailGap == 0) {
                auto seg = detail::extractArcSlice(ring, cum, sStart, sEnd);
                if (seg.size() >= 2) {
                    res.segments.push_back(std::move(seg));
                    res.dashCount = 1;
                }
            }
            return res;
        }

        // 选择使缩放因子 alpha = effLen / ((K+1)*d0 + (2K + lead + trail)*g0) 最接近 1 的整数 K >= 0
        int bestK = 0;
        float bestErr = 1e9f;
        const int maxK = (std::max)(1, static_cast<int>(std::ceil(effLen / (unit0 * 0.45f))) + 2);
        for (int k = 0; k <= maxK; ++k) {
            const float nomLen = static_cast<float>(k + 1) * d0 + static_cast<float>(2 * k + leadGap + trailGap) * g0;
            if (nomLen <= 1e-3f) continue;
            const float alpha = effLen / nomLen;
            const float err = std::abs(std::log((std::max)(0.05f, alpha)));
            if (err < bestErr) {
                bestErr = err;
                bestK = k;
            }
        }

        // 若 K==0 且还有空间，在唯一一根 dash 时也保持干净对称；K >= 1 时交替输出 Dash 与 Dot
        const float nomTotal = static_cast<float>(bestK + 1) * d0 +
                               static_cast<float>(2 * bestK + leadGap + trailGap) * g0;
        const float capVisualComp = 0.5f * (std::max)(1.0f, thickness);
        float alpha = effLen / (std::max)(1e-3f, nomTotal);
        float d = d0 * alpha;
        float g = g0 * alpha;
        float leadOffset = (leadGap > 0) ? g : 0.0f;
        if ((leadGap > 0 || trailGap > 0) && g > thickness + 2.5f && effLen > d + g) {
            const float adjustedEff = effLen + static_cast<float>(leadGap + trailGap) * capVisualComp;
            const float adjAlpha = adjustedEff / (std::max)(1e-3f, nomTotal);
            const float adjG = g0 * adjAlpha;
            const float adjLead = (leadGap > 0) ? (adjG - capVisualComp) : 0.0f;
            if (adjLead >= capVisualComp + 1.5f || leadGap == 0) {
                alpha = adjAlpha;
                d = d0 * adjAlpha;
                g = adjG;
                leadOffset = adjLead;
            }
        }
        res.scaleFactor = alpha;

        float cursor = sStart + leadOffset;
        res.segments.reserve(static_cast<size_t>(bestK + 1));
        res.dots.reserve(static_cast<size_t>(bestK));
        for (int i = 0; i <= bestK; ++i) {
            auto seg = detail::extractArcSlice(ring, cum, cursor, cursor + d);
            if (seg.size() >= 2) {
                res.segments.push_back(std::move(seg));
            }
            cursor += d;
            if (i < bestK) {
                cursor += g;
                res.dots.push_back(detail::sampleAlongArc(ring, cum, cursor));
                cursor += g;
            }
        }
        res.dashCount = res.segments.size();
        return res;
    }

    // LineStyle::Dashed（长虚线）：N 根等长完整 Dash + (N - 1 + leadGap + trailGap) 个等宽 Gap
    const float d0 = bm.dashLen;
    const float g0 = bm.gapLen;
    const float extraGaps0 = static_cast<float>(leadGap + trailGap) * g0;

    if (effLen < d0 * 0.55f + extraGaps0 * 0.45f) {
        if (leadGap + trailGap == 0) {
            auto seg = detail::extractArcSlice(ring, cum, sStart, sEnd);
            if (seg.size() >= 2) {
                res.segments.push_back(std::move(seg));
                res.dashCount = 1;
            }
        } else if (effLen > (std::max)(4.0f, thickness * 1.4f)) {
            // 极短带端帽虚线：在正中央放 1 根留出干净呼吸间隙的短 dash，绝不粘住两端帽
            const float margin = effLen * 0.28f;
            auto seg = detail::extractArcSlice(ring, cum, sStart + margin, sEnd - margin);
            if (seg.size() >= 2) {
                res.segments.push_back(std::move(seg));
                res.dashCount = 1;
            }
        }
        return res;
    }

    const int gapBias = leadGap + trailGap - 1; // -1 (无帽), 0 (单帽), +1 (双帽)
    // 寻优整数 N >= 1，使缩放比 alpha 最贴近 1.0
    int bestN = 1;
    float bestErr = 1e9f;
    const float rawN = (effLen - static_cast<float>(gapBias) * g0) / (d0 + g0);
    const int candLo = (std::max)(1, static_cast<int>(std::floor(rawN)) - 1);
    const int candHi = (std::max)(candLo + 2, static_cast<int>(std::ceil(rawN)) + 1);
    for (int n = candLo; n <= candHi; ++n) {
        const int numGaps = n + gapBias;
        if (numGaps < 0) continue;
        const float nomLen = static_cast<float>(n) * d0 + static_cast<float>(numGaps) * g0;
        if (nomLen <= 1e-3f) continue;
        const float alpha = effLen / nomLen;
        const float err = std::abs(std::log((std::max)(0.05f, alpha)));
        if (err < bestErr) {
            bestErr = err;
            bestN = n;
        }
    }

    const int finalGaps = bestN + gapBias;
    const float nomTotal = static_cast<float>(bestN) * d0 + static_cast<float>(finalGaps) * g0;
    const float alpha = effLen / (std::max)(1e-3f, nomTotal);
    res.scaleFactor = alpha;
    const float d = d0 * alpha;
    const float g = g0 * alpha;

    // 关键细节：对于圆帽绘制，如果端点有实心端帽且要求留白，gap 已计入 +w，所以首尾视觉留白 = g - w/2 - (0 或 0.5w)
    // 通过将首尾 gap 略微补偿 +0.5*w（若存在端帽，端帽边到虚线圆帽圆心需额外 +0.5*w 才是净空），彻底消除图二左下角贴近感！
    float leadOffset = 0.0f;
    float trailOffset = 0.0f;
    if (leadGap > 0) leadOffset = g;
    if (trailGap > 0) trailOffset = g;
    // 实际上中心线起点 sStart 位于端帽视觉外边缘，而第一根虚线圆帽会向回伸出 0.5*thickness；
    // 中间两根虚线之间两端圆帽共伸出 1.0*thickness，因此：
    //   中间视觉净空 = g - thickness
    //   端帽视觉净空 = leadOffset - 0.5*thickness
    // 为使端帽视觉净空与中间视觉净空 100% 绝对一致，令 leadOffset = g - 0.5*thickness（前提是 > 0.5*thickness + 2px）
    const float capVisualComp = 0.5f * (std::max)(1.0f, thickness);
    if ((leadGap > 0 || trailGap > 0) && g > thickness + 2.5f && effLen > d + g) {
        const float adjustedEff = effLen + static_cast<float>(leadGap + trailGap) * capVisualComp;
        const float adjAlpha = adjustedEff / (std::max)(1e-3f, nomTotal);
        const float adjD = d0 * adjAlpha;
        const float adjG = g0 * adjAlpha;
        const float adjLead = (leadGap > 0) ? (adjG - capVisualComp) : 0.0f;
        if (adjLead >= capVisualComp + 1.5f) {
            res.scaleFactor = adjAlpha;
            float cursor = sStart + adjLead;
            res.segments.reserve(static_cast<size_t>(bestN));
            for (int i = 0; i < bestN; ++i) {
                auto seg = detail::extractArcSlice(ring, cum, cursor, cursor + adjD);
                if (seg.size() >= 2) {
                    res.segments.push_back(std::move(seg));
                }
                cursor += adjD + adjG;
            }
            res.dashCount = res.segments.size();
            return res;
        }
    }

    float cursor = sStart + leadOffset;
    res.segments.reserve(static_cast<size_t>(bestN));
    for (int i = 0; i < bestN; ++i) {
        auto seg = detail::extractArcSlice(ring, cum, cursor, cursor + d);
        if (seg.size() >= 2) {
            res.segments.push_back(std::move(seg));
        }
        cursor += d + g;
    }
    (void)trailOffset;
    res.dashCount = res.segments.size();
    return res;
}

/// 模式 B：闭合平滑环自适应相位锁定（椭圆 / 圆形 / 闭合曲线 —— 360° 全周严丝合缝，零接缝断裂与粘连）
/// - startPhaseShift：可选起始弧长相位偏移（如圆角矩形将 dash 居中对齐到对称轴）
/// - enforceMultipleOf：可选强制周期数量为 2 或 4 的倍数（用于上下左右四向绝对对称）
inline AdaptiveDashResult solveClosedSmoothAdaptiveDash(const std::vector<FloatPoint2D>& closedPolyline,
                                                        float thickness,
                                                        LineStyle style,
                                                        float startPhaseShift = 0.0f,
                                                        int enforceMultipleOf = 1) {
    AdaptiveDashResult res;
    if (closedPolyline.size() < 3) return res;

    std::vector<FloatPoint2D> ring;
    std::vector<float> cum;
    detail::buildCumulativeLengths(closedPolyline, true, ring, cum);
    if (ring.size() < 3 || cum.empty()) return res;

    const float perimeter = cum.back();
    if (perimeter <= 1.0f) return res;

    if (style == LineStyle::Solid) {
        res.segments.push_back(ring);
        res.dashCount = 1;
        return res;
    }

    const auto bm = computeBaseDashMetrics(thickness);
    const int mult = (std::max)(1, enforceMultipleOf);
    auto snapCount = [&](float raw, int minCount) -> int {
        int n = static_cast<int>(std::lround(raw / static_cast<float>(mult))) * mult;
        const int minSnapped = ((minCount + mult - 1) / mult) * mult;
        return (std::max)(minSnapped, n);
    };

    if (style == LineStyle::Dotted) {
        const int n = snapCount(perimeter / bm.dotStep, (std::max)(4, mult));
        const float step = perimeter / static_cast<float>(n);
        res.scaleFactor = step / bm.dotStep;
        res.dots.reserve(static_cast<size_t>(n));
        for (int i = 0; i < n; ++i) {
            res.dots.push_back(detail::sampleWrappedClosedPoint(ring, cum, startPhaseShift + static_cast<float>(i) * step));
        }
        res.dashCount = res.dots.size();
        return res;
    }

    if (style == LineStyle::DashDot) {
        const float period0 = bm.dashLen + 2.0f * bm.dashDotGap;
        const int n = snapCount(perimeter / period0, (std::max)(2, mult));
        const float alpha = perimeter / (static_cast<float>(n) * period0);
        res.scaleFactor = alpha;
        const float d = bm.dashLen * alpha;
        const float g = bm.dashDotGap * alpha;
        const float period = d + 2.0f * g;
        // 将每组 Dash 居中对齐到相位锚点，保持完美左右/上下镜像对称
        const float baseOffset = startPhaseShift - d * 0.5f;
        res.segments.reserve(static_cast<size_t>(n));
        res.dots.reserve(static_cast<size_t>(n));
        for (int i = 0; i < n; ++i) {
            const float s0 = baseOffset + static_cast<float>(i) * period;
            auto seg = detail::extractWrappedClosedArcSlice(ring, cum, s0, s0 + d);
            if (seg.size() >= 2) {
                res.segments.push_back(std::move(seg));
            }
            res.dots.push_back(detail::sampleWrappedClosedPoint(ring, cum, s0 + d + g));
        }
        res.dashCount = res.segments.size();
        return res;
    }

    // LineStyle::Dashed
    const float period0 = bm.dashLen + bm.gapLen;
    const int n = snapCount(perimeter / period0, (std::max)(4, mult));
    const float alpha = perimeter / (static_cast<float>(n) * period0);
    res.scaleFactor = alpha;
    const float d = bm.dashLen * alpha;
    const float g = bm.gapLen * alpha;
    const float period = d + g;
    const float baseOffset = startPhaseShift - d * 0.5f;
    res.segments.reserve(static_cast<size_t>(n));
    for (int i = 0; i < n; ++i) {
        const float s0 = baseOffset + static_cast<float>(i) * period;
        auto seg = detail::extractWrappedClosedArcSlice(ring, cum, s0, s0 + d);
        if (seg.size() >= 2) {
            res.segments.push_back(std::move(seg));
        }
    }
    res.dashCount = res.segments.size();
    return res;
}

/// 生成高精度圆角矩形闭合轮廓（起点位于顶边正中，便于实现水平/垂直对称锁相）
inline std::vector<FloatPoint2D> buildRoundedRectFloatContour(float x, float y, float w, float h,
                                                              float cornerRadius,
                                                              int arcStepsPerCorner = 10) {
    std::vector<FloatPoint2D> pts;
    if (w <= 0.1f || h <= 0.1f) return pts;
    const float r = std::clamp(cornerRadius, 0.0f, (std::min)(w, h) * 0.5f);
    if (r <= 0.5f) {
        return {
            {x, y}, {x + w, y}, {x + w, y + h}, {x, y + h}
        };
    }

    const int steps = (std::max)(4, arcStepsPerCorner);
    constexpr float kPi = 3.14159265358979323846f;
    auto pushUnique = [&](float px, float py) {
        if (pts.empty() || std::hypot(px - pts.back().x, py - pts.back().y) > 1e-3f) {
            pts.push_back({px, py});
        }
    };
    auto addArc = [&](float cx, float cy, float a0, float a1) {
        for (int i = 0; i <= steps; ++i) {
            const float t = static_cast<float>(i) / static_cast<float>(steps);
            const float a = a0 + (a1 - a0) * t;
            pushUnique(cx + r * std::cos(a), cy + r * std::sin(a));
        }
    };

    // 从顶边中点出发顺时针一周，确保闭合周长左右与上下几何完全对称
    pushUnique(x + w * 0.5f, y);
    addArc(x + w - r, y + r, -0.5f * kPi, 0.0f);
    addArc(x + w - r, y + h - r, 0.0f, 0.5f * kPi);
    addArc(x + r, y + h - r, 0.5f * kPi, kPi);
    addArc(x + r, y + r, kPi, 1.5f * kPi);
    return pts;
}

/// 生成高精度椭圆闭合轮廓（用于相位锁定椭圆虚线/点线/波浪线）
inline std::vector<FloatPoint2D> buildEllipseFloatContour(float cx, float cy, float rx, float ry,
                                                          float rotationDeg = 0.0f) {
    std::vector<FloatPoint2D> pts;
    if (rx <= 0.2f || ry <= 0.2f) return pts;
    // 根据周长 Ramanujan 近似自适应采样密度，保障大椭圆平滑无折角、小椭圆不过采样
    const float h = ((rx - ry) * (rx - ry)) / ((rx + ry) * (rx + ry) + 1e-6f);
    const float approxPerim = 3.14159265358979323846f * (rx + ry) * (1.0f + (3.0f * h) / (10.0f + std::sqrt((std::max)(0.0f, 4.0f - 3.0f * h))));
    const int numPts = std::clamp(static_cast<int>(std::ceil(approxPerim / 3.0f)), 48, 288);
    const float radRot = rotationDeg * (3.14159265358979323846f / 180.0f);
    const float cosR = std::cos(radRot);
    const float sinR = std::sin(radRot);
    pts.reserve(static_cast<size_t>(numPts));
    for (int i = 0; i < numPts; ++i) {
        const float theta = (2.0f * 3.14159265358979323846f * static_cast<float>(i)) / static_cast<float>(numPts);
        const float lx = rx * std::cos(theta);
        const float ly = ry * std::sin(theta);
        pts.push_back({
            cx + lx * cosR - ly * sinR,
            cy + lx * sinR + ly * cosR
        });
    }
    return pts;
}

/// 模式 C：矩形 / 圆角矩形自适应锁角虚线求解（四角饱满对称，支持任意角度旋转）
inline AdaptiveDashResult solveRectAdaptiveDash(float x, float y, float w, float h,
                                                float cornerRadius,
                                                float thickness,
                                                LineStyle style,
                                                float rotationDeg = 0.0f) {
    AdaptiveDashResult res;
    if (w <= 0.5f || h <= 0.5f) return res;

    const float r = std::clamp(cornerRadius, 0.0f, (std::min)(w, h) * 0.5f);
    const float cx = x + w * 0.5f;
    const float cy = y + h * 0.5f;
    const bool rotated = std::abs(rotationDeg) > 1e-3f;
    const float rad = rotationDeg * (3.14159265358979323846f / 180.0f);
    const float cosA = std::cos(rad);
    const float sinA = std::sin(rad);
    auto xform = [&](FloatPoint2D p) -> FloatPoint2D {
        if (!rotated) return p;
        const float dx = p.x - cx;
        const float dy = p.y - cy;
        return {cx + dx * cosA - dy * sinA, cy + dx * sinA + dy * cosA};
    };

    if (r <= 0.5f) {
        // 直角矩形：四条边各自独立对称锁角（两端顶格完整 Dash，在四个直角精准汇合成对称 L 形拐角！）
        const FloatPoint2D c0 = xform({x, y});
        const FloatPoint2D c1 = xform({x + w, y});
        const FloatPoint2D c2 = xform({x + w, y + h});
        const FloatPoint2D c3 = xform({x, y + h});

        if (style == LineStyle::Solid) {
            res.segments.push_back({c0, c1, c2, c3, c0});
            res.dashCount = 1;
            return res;
        }

        const FloatPoint2D edges[4][2] = {
            {c0, c1}, {c1, c2}, {c2, c3}, {c3, c0}
        };
        float scaleSum = 0.0f;
        for (int e = 0; e < 4; ++e) {
            auto edgeRes = solveOpenAdaptiveDash({edges[e][0], edges[e][1]}, thickness, style, 0.0f, 0.0f, false, false);
            scaleSum += edgeRes.scaleFactor;
            for (auto& seg : edgeRes.segments) {
                res.segments.push_back(std::move(seg));
            }
            if (style == LineStyle::Dotted) {
                // 跳过每条边的最后一个点（它是下一条边的起点角点，避免四角重复叠画 2 次）
                for (size_t i = 0; i + 1 < edgeRes.dots.size(); ++i) {
                    res.dots.push_back(edgeRes.dots[i]);
                }
            } else {
                for (const auto& d : edgeRes.dots) {
                    res.dots.push_back(d);
                }
            }
        }
        res.scaleFactor = scaleSum * 0.25f;
        res.dashCount = (style == LineStyle::Dotted) ? res.dots.size() : res.segments.size();
        return res;
    }

    // 圆角矩形：沿顶边中点出发的高精度浮点轮廓按偶数周期对称锁相，确保左右/上下镜像对称与零接缝
    auto contour = buildRoundedRectFloatContour(x, y, w, h, r, 10);
    if (rotated) {
        for (auto& p : contour) p = xform(p);
    }
    return solveClosedSmoothAdaptiveDash(contour, thickness, style, 0.0f, 2);
}

/// 模式 D：相位锁定波浪线生成器（起点与终点 100% 精确过零收尾，闭合路径偶数半波 C1 无缝衔接）
inline std::vector<FloatPoint2D> solvePhaseLockedWavyPolyline(const std::vector<FloatPoint2D>& polyline,
                                                              bool closed,
                                                              float thickness,
                                                              float amplitude = 0.0f,
                                                              float targetHalfWave = 0.0f) {
    if (polyline.size() < 2) return polyline;

    std::vector<FloatPoint2D> ring;
    std::vector<float> cum;
    detail::buildCumulativeLengths(polyline, closed, ring, cum);
    if (ring.size() < 2 || cum.empty()) return polyline;

    const float totalLen = cum.back();
    if (totalLen <= 2.0f) return ring;

    const float sw = (std::max)(2.4f, thickness * 1.08f);
    const float amp = (amplitude > 0.1f) ? amplitude : std::clamp(sw * 1.15f + 1.4f, 2.8f, 9.5f);
    const float hwTarget = (targetHalfWave > 0.5f) ? targetHalfWave : std::clamp(sw * 3.8f + 7.5f, 13.5f, 32.0f);

    int halfWaves = (std::max)(2, static_cast<int>(std::lround(totalLen / hwTarget)));
    if (closed && (halfWaves % 2 != 0)) {
        // 闭合环强制偶数半波（整数个完整正弦周期），保证首尾位置与导数连续零折断
        ++halfWaves;
    }
    const float actualHalfWave = totalLen / static_cast<float>(halfWaves);
    const float effAmp = (std::min)(amp, actualHalfWave * 0.48f);

    // 每个半波采样 10 个点，兼顾极致正弦顺滑度与低顶点内存开销
    const int totalSteps = std::clamp(halfWaves * 10, 16, 1600);
    std::vector<FloatPoint2D> out;
    out.reserve(static_cast<size_t>(totalSteps) + 1);

    constexpr float kPi = 3.14159265358979323846f;
    for (int i = 0; i <= totalSteps; ++i) {
        const float u = static_cast<float>(i) / static_cast<float>(totalSteps);
        const float s = u * totalLen;
        const FloatPoint2D basePt = detail::sampleAlongArc(ring, cum, s);
        const FloatPoint2D tanV = detail::computeUnitTangent(ring, cum, closed, s, (std::min)(3.5f, actualHalfWave * 0.25f));
        const FloatPoint2D normV{-tanV.y, tanV.x};
        const float phase = kPi * static_cast<float>(halfWaves) * u;
        const float offset = effAmp * std::sin(phase);
        out.push_back({basePt.x + normV.x * offset, basePt.y + normV.y * offset});
    }
    if (closed && !out.empty()) {
        out.back() = out.front();
    }
    return out;
}

} // namespace tools3000::capture::dash_geom

#endif // TOOLS3000_CAPTURE_MARKUPDASHGEOMETRY_H

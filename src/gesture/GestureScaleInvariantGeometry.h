#pragma once
// ─────────────────────────────────────────────────────────────────────────────
// GestureScaleInvariantGeometry — 尺度与纵横比双重不变的轨迹拓扑与方框几何引擎
//
// 职责：
//   1. 提供零 Win32 耦合的纯 C++20 几何原语（TrackPoint / ShapeSamplePoint / DPI 阈值归一化）；
//   2. 提供迭代式 Ramer-Douglas-Peucker 折线骨架化与双尺度拓扑度量（全局尺度不变 RDP + 尾段局部圈选降噪），
//      彻底消除 >500x500 大画框因 1px 整数阶梯量化与手腕微抖导致的假性涂抹误杀；
//   3. 提供单位方框 [0,1]x[0,1] 尺度/纵横比双重不变的矩形几何判别器（analyzeScaleInvariantBox），
//      供 4 边方向手势 (R-D-L-U 等) 与自由形状库 (SHAPE:square) 单一事实源共用。
// ─────────────────────────────────────────────────────────────────────────────

#ifndef TOOLS3000_GESTURE_GESTURESCALEINVARIANTGEOMETRY_H
#define TOOLS3000_GESTURE_GESTURESCALEINVARIANTGEOMETRY_H

#include <algorithm>
#include <array>
#include <cmath>
#include <cstdint>
#include <numbers>
#include <utility>
#include <vector>

namespace tools3000::gesture {

/// 轨迹点
struct TrackPoint {
    int x;
    int y;
};

/// 形状相似度重采样点数（定长栈上数组，保障热路径零堆分配）
inline constexpr size_t kGestureShapeSampleCount = 32;

/// 归一化二维形状采样点
struct ShapeSamplePoint {
    double x = 0.0;
    double y = 0.0;
};

/// 尺度与纵横比双重不变的单位方框 [0,1]x[0,1] 几何分析结果（零堆分配，SSOT 供方向与自由形状引擎共用）
struct ScaleInvariantBoxMetrics {
    bool isValidBox = false;
    std::array<ShapeSamplePoint, kGestureShapeSampleCount> unitNorm{}; // 单位框 [0,1]x[0,1] 32 点零均值单位 RMS 规范化坐标
    double unitPerimeter = 0.0;        // 单位框空间总弧长（理想方框 = 4.0，圆/椭圆 = pi ≈ 3.14）
    double unitClosureDist = 1.414;    // 单位框空间首尾距离（理想闭合 = 0.0，25% 缺口 ≈ 0.25，U 形 = 1.0）
    double meanBorderDist = 1.0;       // 32 点到单位框四边的平均距离
    double minEdgeCoverage = 0.0;      // 上/下/左/右四条边中最小定向边覆盖长度（缺任一边即趋近 0）
    double avgCornerDist = 1.0;        // 轨迹到单位框 4 个顶点的平均最近距离（圆 ≈ 0.21，方框 ≈ 0.00..0.11）
    double bestThreeCornerDist = 1.0;  // 最近的 3 个顶点平均距离（容忍起止角单角微缺口）
    double signedAreaAbs = 0.0;        // 单位框鞋带公式有向面积绝对值（方框 ≈ 0.80..1.00，三角 ≈ 0.50，Z/8 字 ≈ 0）
    double axisAlignedFraction = 0.0;  // 沿水平/垂直轴向（约 ±29° 内）的采样段占比
    double aspectRatio = 0.0;          // min(bboxW, bboxH) / max(bboxW, bboxH)
};

/// 双尺度路径拓扑度量（全局尺度不变 RDP 骨架 + 尾段局部圈选降噪窗口）
struct PathTopologyMetrics {
    double totalAbsTurnDeg = 0.0;
    size_t significantTurns = 0;
    double tailAbsTurnDeg = 0.0;
    double tailPathLen = 0.0;
    double tailBboxDiag = 0.0;
    size_t coarseCount = 0;
};

inline double clampGestureDpiScale(double dpiScale) noexcept {
    if (!std::isfinite(dpiScale)) return 1.0;
    return (std::clamp)(dpiScale, 1.0, 4.0);
}

inline double computeScaledGestureMinSegmentPx(int minSegDp, double dpiScale) noexcept {
    const double s = clampGestureDpiScale(dpiScale);
    const double base = static_cast<double>((std::max)(minSegDp, 1));
    if (s <= 1.01) return base;
    // 默认逻辑像素 (<= 32dp) 随 150%/175%/200% 缩放等比放大；
    // 对历史上 4K 用户曾手动拉大 (> 32dp) 的阈值采用平滑衰减，严防二次放大过难触发。
    if (base <= 32.0) {
        return base * s;
    }
    return (std::min)(base * s, (std::max)(base, 32.0 * s + (base - 32.0) * 0.5));
}

namespace scale_geom_detail {

// ── 尺度不变 RDP 拓扑与局部尾段涂抹度量常量 ──
inline constexpr double kTopoRdpBboxDiagFraction = 0.024;
inline constexpr double kTopoRdpMinEpsDp = 6.0;
inline constexpr double kTopoSignificantTurnDeg = 55.0;
inline constexpr double kTopoTailLocalRdpEpsDp = 6.0;
inline constexpr double kTopoTailMaxWindowDp = 420.0;

// ── 尺度与纵横比双重不变的单位框 [0,1]x[0,1] 矩形几何判别常量 ──
inline constexpr double kBoxMinAspectRatio = 0.14;
inline constexpr double kBoxMinUnitPerimeter = 3.25;
inline constexpr double kBoxMaxUnitPerimeter = 5.20;
inline constexpr double kBoxMaxUnitClosureDist = 0.48;
inline constexpr double kBoxMaxMeanBorderDist = 0.14;
inline constexpr double kBoxEdgeBandWidth = 0.26;
inline constexpr double kBoxMinEdgeCoverage = 0.42;
inline constexpr double kBoxMaxAvgCornerDist = 0.165;
inline constexpr double kBoxMaxBestThreeCornerDist = 0.145;
inline constexpr double kBoxMinSignedArea = 0.62;
inline constexpr double kBoxAxisAlignMinCos = 0.87;
inline constexpr double kBoxMinAxisAlignedFraction = 0.65;

inline double shapeDist(const ShapeSamplePoint& a, const ShapeSamplePoint& b) noexcept {
    return std::hypot(b.x - a.x, b.y - a.y);
}

inline double vectorAngleDegScreen(double dx, double dy) noexcept {
    double rad = std::atan2(-dy, dx);
    if (rad < 0.0) rad += 2.0 * std::numbers::pi;
    return rad * 180.0 / std::numbers::pi;
}

inline double unsignedAngleDeltaDeg(double a, double b) noexcept {
    double d = std::fabs(a - b);
    d = std::fmod(d, 360.0);
    if (d > 180.0) d = 360.0 - d;
    return d;
}

inline double signedAngleDeltaDeg(double prevDeg, double nextDeg) noexcept {
    double diff = std::fmod(nextDeg - prevDeg + 180.0, 360.0);
    if (diff < 0.0) diff += 360.0;
    return diff - 180.0;
}

inline double pointToSegmentDistance(double px, double py,
                                     double ax, double ay,
                                     double bx, double by) noexcept {
    const double abx = bx - ax;
    const double aby = by - ay;
    const double ab2 = abx * abx + aby * aby;
    if (ab2 <= 1e-12) {
        return std::hypot(px - ax, py - ay);
    }
    const double t = (std::clamp)(((px - ax) * abx + (py - ay) * aby) / ab2, 0.0, 1.0);
    return std::hypot(px - (ax + t * abx), py - (ay + t * aby));
}

}  // namespace scale_geom_detail

/// 迭代式 Ramer-Douglas-Peucker 折线骨架化（使用精确点到线段距离，100% 兼容首尾重合闭合框与负坐标）
inline std::vector<TrackPoint> simplifyPolylineRdp(const std::vector<TrackPoint>& pts,
                                                   size_t startRange,
                                                   size_t endRangeInclusive,
                                                   double eps) {
    std::vector<TrackPoint> verts;
    if (pts.empty() || startRange >= pts.size()) return verts;
    const size_t endIdx = (std::min)(endRangeInclusive, pts.size() - 1);
    if (endIdx <= startRange) {
        verts.push_back(pts[startRange]);
        return verts;
    }
    const size_t count = endIdx - startRange + 1;
    if (count <= 2) {
        verts.push_back(pts[startRange]);
        verts.push_back(pts[endIdx]);
        return verts;
    }

    std::vector<uint8_t> keep(count, 0);
    keep.front() = 1;
    keep.back() = 1;

    std::vector<std::pair<size_t, size_t>> stack;
    stack.reserve(32);
    stack.emplace_back(0, count - 1);

    while (!stack.empty()) {
        const auto [lo, hi] = stack.back();
        stack.pop_back();
        if (hi <= lo + 1) continue;

        const double ax = static_cast<double>(pts[startRange + lo].x);
        const double ay = static_cast<double>(pts[startRange + lo].y);
        const double bx = static_cast<double>(pts[startRange + hi].x);
        const double by = static_cast<double>(pts[startRange + hi].y);

        double maxDist = -1.0;
        size_t splitIdx = lo;
        for (size_t i = lo + 1; i < hi; ++i) {
            const double d = scale_geom_detail::pointToSegmentDistance(
                static_cast<double>(pts[startRange + i].x),
                static_cast<double>(pts[startRange + i].y),
                ax, ay, bx, by);
            if (d > maxDist) {
                maxDist = d;
                splitIdx = i;
            }
        }
        if (maxDist > eps && splitIdx > lo && splitIdx < hi) {
            keep[splitIdx] = 1;
            stack.emplace_back(lo, splitIdx);
            stack.emplace_back(splitIdx, hi);
        }
    }

    verts.reserve(24);
    for (size_t i = 0; i < count; ++i) {
        if (keep[i]) {
            verts.push_back(pts[startRange + i]);
        }
    }
    return verts;
}

/// 计算双尺度路径拓扑度量（全局尺度不变 RDP 骨架 + 尾段 420dp 局部降噪窗口）
inline PathTopologyMetrics computeScaleInvariantPathTopology(
    const std::vector<TrackPoint>& rawPoints,
    double stepMinPx = 10.0,
    double dpiScale = 1.0) noexcept {
    PathTopologyMetrics m{};
    if (rawPoints.size() < 3) return m;
    const double s = clampGestureDpiScale(dpiScale);

    int allMinX = rawPoints[0].x, allMaxX = rawPoints[0].x;
    int allMinY = rawPoints[0].y, allMaxY = rawPoints[0].y;
    for (size_t i = 1; i < rawPoints.size(); ++i) {
        allMinX = (std::min)(allMinX, rawPoints[i].x);
        allMaxX = (std::max)(allMaxX, rawPoints[i].x);
        allMinY = (std::min)(allMinY, rawPoints[i].y);
        allMaxY = (std::max)(allMaxY, rawPoints[i].y);
    }
    const double bboxDiag = std::hypot(
        static_cast<double>(allMaxX - allMinX),
        static_cast<double>(allMaxY - allMinY));

    // 1. 全局尺度不变 RDP 骨架：消除 >500x500 大尺寸长边上 1px 整数阶梯量化与手腕微抖的线性角度放大，
    //    同时完整保留紧致多圈涂抹与剧烈折返反悔特征。
    const double globalRdpEps = (std::max)(
        scale_geom_detail::kTopoRdpMinEpsDp * s,
        bboxDiag * scale_geom_detail::kTopoRdpBboxDiagFraction);
    const std::vector<TrackPoint> globalVerts =
        simplifyPolylineRdp(rawPoints, 0, rawPoints.size() - 1, globalRdpEps);
    m.coarseCount = globalVerts.size();

    if (globalVerts.size() >= 3) {
        std::vector<double> globalAngles;
        globalAngles.reserve(globalVerts.size() - 1);
        for (size_t i = 1; i < globalVerts.size(); ++i) {
            const double dx = static_cast<double>(globalVerts[i].x - globalVerts[i - 1].x);
            const double dy = static_cast<double>(globalVerts[i].y - globalVerts[i - 1].y);
            if (std::hypot(dx, dy) < 1.0) continue;
            globalAngles.push_back(scale_geom_detail::vectorAngleDegScreen(dx, dy));
        }

        double signedTurnAccum = 0.0;
        for (size_t i = 1; i < globalAngles.size(); ++i) {
            const double signedDiff = scale_geom_detail::signedAngleDeltaDeg(globalAngles[i - 1], globalAngles[i]);
            m.totalAbsTurnDeg += std::fabs(signedDiff);
            if (signedTurnAccum * signedDiff < 0.0) {
                signedTurnAccum = signedDiff;
            } else {
                signedTurnAccum += signedDiff;
            }
            if (std::fabs(signedTurnAccum) >= scale_geom_detail::kTopoSignificantTurnDeg) {
                ++m.significantTurns;
                signedTurnAccum = 0.0;
            }
        }
    }

    // 2. 尾部局部滑动窗口（取末尾最多 420dp 弧长 + 6dp 局部 RDP 降噪）：
    //    专捕“前段正常画、尾段原地画小圈/涂抹反悔”，同时杜绝微斜直边因像素量化触发伪尾转角。
    const double effStep = (std::max)(stepMinPx * s, 4.0);
    std::vector<TrackPoint> tailCoarse;
    tailCoarse.reserve((std::min<size_t>)(rawPoints.size(), 256));
    tailCoarse.push_back(rawPoints.back());
    double tailWindowAccum = 0.0;
    const double maxTailWindowPx = scale_geom_detail::kTopoTailMaxWindowDp * s;
    for (size_t i = rawPoints.size() - 1; i > 0; --i) {
        const TrackPoint& cand = rawPoints[i - 1];
        const double d = std::hypot(
            static_cast<double>(cand.x - tailCoarse.back().x),
            static_cast<double>(cand.y - tailCoarse.back().y));
        if (d >= effStep || i == 1) {
            if (d >= 1.0) {
                tailCoarse.push_back(cand);
                tailWindowAccum += d;
                if (tailWindowAccum >= maxTailWindowPx) {
                    break;
                }
            }
        }
    }
    if (tailCoarse.size() >= 3) {
        std::reverse(tailCoarse.begin(), tailCoarse.end());
        int tMinX = tailCoarse[0].x, tMaxX = tailCoarse[0].x;
        int tMinY = tailCoarse[0].y, tMaxY = tailCoarse[0].y;
        double tailLen = 0.0;
        for (size_t i = 1; i < tailCoarse.size(); ++i) {
            tailLen += std::hypot(
                static_cast<double>(tailCoarse[i].x - tailCoarse[i - 1].x),
                static_cast<double>(tailCoarse[i].y - tailCoarse[i - 1].y));
            tMinX = (std::min)(tMinX, tailCoarse[i].x);
            tMaxX = (std::max)(tMaxX, tailCoarse[i].x);
            tMinY = (std::min)(tMinY, tailCoarse[i].y);
            tMaxY = (std::max)(tMaxY, tailCoarse[i].y);
        }
        const std::vector<TrackPoint> tailVerts = simplifyPolylineRdp(
            tailCoarse, 0, tailCoarse.size() - 1, scale_geom_detail::kTopoTailLocalRdpEpsDp * s);
        double tailTurn = 0.0;
        bool hasPrevTailAng = false;
        double prevTailAng = 0.0;
        for (size_t i = 1; i < tailVerts.size(); ++i) {
            const double dx = static_cast<double>(tailVerts[i].x - tailVerts[i - 1].x);
            const double dy = static_cast<double>(tailVerts[i].y - tailVerts[i - 1].y);
            if (std::hypot(dx, dy) < 1.0) continue;
            const double ang = scale_geom_detail::vectorAngleDegScreen(dx, dy);
            if (hasPrevTailAng) {
                tailTurn += scale_geom_detail::unsignedAngleDeltaDeg(prevTailAng, ang);
            }
            prevTailAng = ang;
            hasPrevTailAng = true;
        }
        m.tailAbsTurnDeg = tailTurn;
        m.tailPathLen = tailLen;
        m.tailBboxDiag = std::hypot(
            static_cast<double>(tMaxX - tMinX),
            static_cast<double>(tMaxY - tMinY));
    }
    return m;
}

/// 对任意物理尺寸与纵横比的原始轨迹执行尺度/纵横比不变的单位框 [0,1]x[0,1] 矩形几何分析（热路径零堆分配）
inline ScaleInvariantBoxMetrics analyzeScaleInvariantBox(
    const std::vector<TrackPoint>& rawPoints,
    int minSegmentDistance = 24,
    double dpiScale = 1.0) noexcept {
    ScaleInvariantBoxMetrics out{};
    if (rawPoints.size() < 4) {
        return out;
    }

    const double s = clampGestureDpiScale(dpiScale);
    int minX = rawPoints[0].x, maxX = rawPoints[0].x;
    int minY = rawPoints[0].y, maxY = rawPoints[0].y;
    for (size_t i = 1; i < rawPoints.size(); ++i) {
        minX = (std::min)(minX, rawPoints[i].x);
        maxX = (std::max)(maxX, rawPoints[i].x);
        minY = (std::min)(minY, rawPoints[i].y);
        maxY = (std::max)(maxY, rawPoints[i].y);
    }

    const double bboxW = static_cast<double>(maxX - minX);
    const double bboxH = static_cast<double>(maxY - minY);
    const double minDim = (std::min)(bboxW, bboxH);
    const double maxDim = (std::max)(bboxW, bboxH);
    const double minRequiredEdge = (std::max)(
        computeScaledGestureMinSegmentPx(minSegmentDistance, s) * 1.1, 28.0 * s);
    if (maxDim < 1.0 || minDim < minRequiredEdge) {
        return out;
    }
    out.aspectRatio = minDim / maxDim;
    if (out.aspectRatio < scale_geom_detail::kBoxMinAspectRatio) {
        return out;
    }

    // 1. 线性映射至单位方框 [0,1]x[0,1] 并计算单位弧长（零堆分配）
    auto toUnit = [&](const TrackPoint& pt) noexcept -> ShapeSamplePoint {
        return {
            (static_cast<double>(pt.x) - static_cast<double>(minX)) / bboxW,
            (static_cast<double>(pt.y) - static_cast<double>(minY)) / bboxH
        };
    };

    double unitTotalLen = 0.0;
    ShapeSamplePoint prevU = toUnit(rawPoints[0]);
    for (size_t i = 1; i < rawPoints.size(); ++i) {
        const ShapeSamplePoint currU = toUnit(rawPoints[i]);
        unitTotalLen += scale_geom_detail::shapeDist(prevU, currU);
        prevU = currU;
    }
    if (!std::isfinite(unitTotalLen) || unitTotalLen < 1e-4) {
        return out;
    }
    out.unitPerimeter = unitTotalLen;

    // 2. 在单位方框空间等弧长重采样为 32 点（保障任意纵横比矩形四边均分采样点）
    std::array<ShapeSamplePoint, kGestureShapeSampleCount> u32{};
    const double step = unitTotalLen / static_cast<double>(kGestureShapeSampleCount - 1);
    u32[0] = toUnit(rawPoints.front());
    size_t outIdx = 1;
    double accum = 0.0;
    ShapeSamplePoint prev = u32[0];

    for (size_t i = 1; i < rawPoints.size() && outIdx < kGestureShapeSampleCount; ++i) {
        const ShapeSamplePoint curr = toUnit(rawPoints[i]);
        double segLen = scale_geom_detail::shapeDist(prev, curr);
        while (segLen > 1e-9 && accum + segLen >= step && outIdx < kGestureShapeSampleCount) {
            const double remain = step - accum;
            const double t = remain / segLen;
            const ShapeSamplePoint interp{
                prev.x + (curr.x - prev.x) * t,
                prev.y + (curr.y - prev.y) * t
            };
            u32[outIdx++] = interp;
            prev = interp;
            segLen = scale_geom_detail::shapeDist(prev, curr);
            accum = 0.0;
        }
        accum += segLen;
        prev = curr;
    }
    const ShapeSamplePoint lastU = toUnit(rawPoints.back());
    while (outIdx < kGestureShapeSampleCount) {
        u32[outIdx++] = lastU;
    }

    // 3. 计算尺度/纵横比不变的 6 项矩形几何特征
    out.unitClosureDist = scale_geom_detail::shapeDist(u32.front(), u32.back());

    double borderDistSum = 0.0;
    for (const auto& p : u32) {
        const double dLeft = p.x;
        const double dRight = 1.0 - p.x;
        const double dTop = p.y;
        const double dBot = 1.0 - p.y;
        borderDistSum += (std::min)((std::min)(dLeft, dRight), (std::min)(dTop, dBot));
    }
    out.meanBorderDist = borderDistSum / static_cast<double>(kGestureShapeSampleCount);

    double edgeTop = 0.0;
    double edgeBot = 0.0;
    double edgeLeft = 0.0;
    double edgeRight = 0.0;
    int alignedSegs = 0;
    int validSegs = 0;
    double areaTwice = 0.0;
    for (size_t i = 0; i + 1 < kGestureShapeSampleCount; ++i) {
        const double dx = u32[i + 1].x - u32[i].x;
        const double dy = u32[i + 1].y - u32[i].y;
        areaTwice += u32[i].x * u32[i + 1].y - u32[i + 1].x * u32[i].y;
        const double len = std::hypot(dx, dy);
        if (len <= 1e-6) continue;
        ++validSegs;
        const double adx = std::fabs(dx);
        const double ady = std::fabs(dy);
        if ((std::max)(adx, ady) / len >= scale_geom_detail::kBoxAxisAlignMinCos) {
            ++alignedSegs;
        }
        const double mx = 0.5 * (u32[i].x + u32[i + 1].x);
        const double my = 0.5 * (u32[i].y + u32[i + 1].y);
        if (adx >= ady) {
            if (my <= scale_geom_detail::kBoxEdgeBandWidth) edgeTop += len;
            else if (my >= 1.0 - scale_geom_detail::kBoxEdgeBandWidth) edgeBot += len;
        } else {
            if (mx <= scale_geom_detail::kBoxEdgeBandWidth) edgeLeft += len;
            else if (mx >= 1.0 - scale_geom_detail::kBoxEdgeBandWidth) edgeRight += len;
        }
    }
    areaTwice += u32.back().x * u32.front().y - u32.front().x * u32.back().y;
    out.signedAreaAbs = std::fabs(areaTwice) * 0.5;
    out.minEdgeCoverage = (std::min)((std::min)(edgeTop, edgeBot), (std::min)(edgeLeft, edgeRight));
    out.axisAlignedFraction = (validSegs > 0)
        ? (static_cast<double>(alignedSegs) / static_cast<double>(validSegs))
        : 0.0;

    constexpr std::array<ShapeSamplePoint, 4> kUnitCorners = {{
        {0.0, 0.0}, {1.0, 0.0}, {1.0, 1.0}, {0.0, 1.0}
    }};
    std::array<double, 4> cornerDists{2.0, 2.0, 2.0, 2.0};
    for (size_t c = 0; c < 4; ++c) {
        double best = 2.0;
        for (const auto& p : u32) {
            const double d = scale_geom_detail::shapeDist(p, kUnitCorners[c]);
            if (d < best) best = d;
        }
        cornerDists[c] = best;
    }
    std::sort(cornerDists.begin(), cornerDists.end());
    out.avgCornerDist = 0.25 * (cornerDists[0] + cornerDists[1] + cornerDists[2] + cornerDists[3]);
    out.bestThreeCornerDist = (cornerDists[0] + cornerDists[1] + cornerDists[2]) / 3.0;

    // 4. 将 32 点单位框零均值单位 RMS 归一化，直接与所有 $1 模板共享零堆分配评分函数
    double cx = 0.0;
    double cy = 0.0;
    for (const auto& p : u32) {
        cx += p.x;
        cy += p.y;
    }
    cx /= static_cast<double>(kGestureShapeSampleCount);
    cy /= static_cast<double>(kGestureShapeSampleCount);
    double sqSum = 0.0;
    for (size_t i = 0; i < kGestureShapeSampleCount; ++i) {
        out.unitNorm[i].x = u32[i].x - cx;
        out.unitNorm[i].y = u32[i].y - cy;
        sqSum += out.unitNorm[i].x * out.unitNorm[i].x + out.unitNorm[i].y * out.unitNorm[i].y;
    }
    const double rms = std::sqrt(sqSum / static_cast<double>(kGestureShapeSampleCount));
    if (!std::isfinite(rms) || rms < 1e-4) {
        return out;
    }
    for (auto& p : out.unitNorm) {
        p.x /= rms;
        p.y /= rms;
    }

    out.isValidBox =
        (out.unitPerimeter >= scale_geom_detail::kBoxMinUnitPerimeter &&
         out.unitPerimeter <= scale_geom_detail::kBoxMaxUnitPerimeter) &&
        (out.unitClosureDist <= scale_geom_detail::kBoxMaxUnitClosureDist) &&
        (out.meanBorderDist <= scale_geom_detail::kBoxMaxMeanBorderDist) &&
        (out.minEdgeCoverage >= scale_geom_detail::kBoxMinEdgeCoverage) &&
        (out.avgCornerDist <= scale_geom_detail::kBoxMaxAvgCornerDist) &&
        (out.bestThreeCornerDist <= scale_geom_detail::kBoxMaxBestThreeCornerDist) &&
        (out.signedAreaAbs >= scale_geom_detail::kBoxMinSignedArea) &&
        (out.axisAlignedFraction >= scale_geom_detail::kBoxMinAxisAlignedFraction);
    return out;
}

}  // namespace tools3000::gesture

#endif  // TOOLS3000_GESTURE_GESTURESCALEINVARIANTGEOMETRY_H

// ─────────────────────────────────────────────────────────────────────────────
// GestureRecognizer.cpp — 手势识别算法实现
// ─────────────────────────────────────────────────────────────────────────────

#include "gesture/GestureRecognizer.h"
#include "core/logger/Logger.h"

#include <algorithm>
#include <array>
#include <cmath>
#include <numbers>
#include <optional>

namespace tools3000::gesture {

namespace {

inline bool isDiagonalDirection(Direction d) noexcept {
    return d == Direction::UpLeft || d == Direction::UpRight ||
           d == Direction::DownLeft || d == Direction::DownRight;
}

inline Direction oppositeCardinal(Direction d) noexcept {
    switch (d) {
        case Direction::Up:    return Direction::Down;
        case Direction::Down:  return Direction::Up;
        case Direction::Left:  return Direction::Right;
        case Direction::Right: return Direction::Left;
        default:               return Direction::None;
    }
}

inline Direction oppositeDirection(Direction d) noexcept {
    switch (d) {
        case Direction::Up:        return Direction::Down;
        case Direction::Down:      return Direction::Up;
        case Direction::Left:      return Direction::Right;
        case Direction::Right:     return Direction::Left;
        case Direction::UpLeft:    return Direction::DownRight;
        case Direction::DownRight: return Direction::UpLeft;
        case Direction::UpRight:   return Direction::DownLeft;
        case Direction::DownLeft:  return Direction::UpRight;
        default:                   return Direction::None;
    }
}

inline double clampDpiScale(double dpiScale) noexcept {
    return clampGestureDpiScale(dpiScale);
}

inline double computeScaledMinSegmentPx(int minSegDp, double dpiScale) noexcept {
    return computeScaledGestureMinSegmentPx(minSegDp, dpiScale);
}

inline Direction sharedCardinalBetweenDiagonals(Direction d1, Direction d2) noexcept {
    if ((d1 == Direction::DownRight && d2 == Direction::DownLeft) ||
        (d1 == Direction::DownLeft  && d2 == Direction::DownRight)) {
        return Direction::Down;
    }
    if ((d1 == Direction::UpRight && d2 == Direction::UpLeft) ||
        (d1 == Direction::UpLeft  && d2 == Direction::UpRight)) {
        return Direction::Up;
    }
    if ((d1 == Direction::DownRight && d2 == Direction::UpRight) ||
        (d1 == Direction::UpRight   && d2 == Direction::DownRight)) {
        return Direction::Right;
    }
    if ((d1 == Direction::DownLeft && d2 == Direction::UpLeft) ||
        (d1 == Direction::UpLeft   && d2 == Direction::DownLeft)) {
        return Direction::Left;
    }
    return Direction::None;
}

inline bool isDiagonalCornerFillet(Direction a, Direction b, Direction c) noexcept {
    if (!isDiagonalDirection(a) || !isDiagonalDirection(c) || a == c) return false;
    const Direction shared = sharedCardinalBetweenDiagonals(a, c);
    return shared != Direction::None && b == shared;
}

inline bool isCornerFillet(Direction a, Direction b, Direction c) noexcept {
    // b 是在直角转弯 (a -> c) 过程中由手腕/手指产生的自然圆角对角过渡
    if ((a == Direction::Down && c == Direction::Right && b == Direction::DownRight) ||
        (a == Direction::Right && c == Direction::Down && b == Direction::DownRight) ||
        (a == Direction::Down && c == Direction::Left  && b == Direction::DownLeft)  ||
        (a == Direction::Left  && c == Direction::Down && b == Direction::DownLeft)  ||
        (a == Direction::Up    && c == Direction::Right && b == Direction::UpRight)   ||
        (a == Direction::Right && c == Direction::Up    && b == Direction::UpRight)   ||
        (a == Direction::Up    && c == Direction::Left  && b == Direction::UpLeft)    ||
        (a == Direction::Left  && c == Direction::Up    && b == Direction::UpLeft)) {
        return true;
    }
    return false;
}

constexpr double kPi = std::numbers::pi;

double circularDeltaDeg(double a, double b) noexcept {
    double d = std::fabs(a - b);
    d = std::fmod(d, 360.0);
    if (d > 180.0) d = 360.0 - d;
    return d;
}

double directionCenterDeg(Direction dir) noexcept {
    switch (dir) {
        case Direction::Right:     return 0.0;
        case Direction::UpRight:   return 45.0;
        case Direction::Up:        return 90.0;
        case Direction::UpLeft:    return 135.0;
        case Direction::Left:      return 180.0;
        case Direction::DownLeft:  return 225.0;
        case Direction::Down:      return 270.0;
        case Direction::DownRight: return 315.0;
        default:                   return 0.0;
    }
}

struct DirectionSegment {
    Direction dir = Direction::None;
    double length = 1.0;
    double dx = 0.0;
    double dy = 0.0;
};

inline bool segmentHasGeometry(const DirectionSegment& seg) noexcept {
    return std::hypot(seg.dx, seg.dy) >= 1.0;
}

inline Direction angleDegToDirectionWithHints(double angleDeg,
                                              double angleToleranceDeg,
                                              ProfileRecognitionHints hints) noexcept {
    double normalized = std::fmod(angleDeg, 360.0);
    if (normalized < 0.0) normalized += 360.0;

    // 启用任意斜向手势时采用近均衡 8 方向扇区（默认正交 ±23.5° / 对角 ±21.5°），
    // 消除旧版 ±28° vs ±17° 严重失衡导致的斜线被切碎或 335° 被误吸成 R；
    // 未启用任何斜向手势时保留正交友好磁吸（默认 ±28°），确保 4 方向老用户体感零退化。
    const double cardinalTolerance = hints.hasAnyDiagonal()
        ? (std::clamp)(angleToleranceDeg + 1.0, 18.0, 25.0)
        : (std::clamp)(angleToleranceDeg + 5.5, 22.5, 32.0);
    if (circularDeltaDeg(normalized, 0.0)   <= cardinalTolerance) return Direction::Right;
    if (circularDeltaDeg(normalized, 90.0)  <= cardinalTolerance) return Direction::Up;
    if (circularDeltaDeg(normalized, 180.0) <= cardinalTolerance) return Direction::Left;
    if (circularDeltaDeg(normalized, 270.0) <= cardinalTolerance) return Direction::Down;

    if (normalized < 90.0)  return Direction::UpRight;
    if (normalized < 180.0) return Direction::UpLeft;
    if (normalized < 270.0) return Direction::DownLeft;
    return Direction::DownRight;
}

inline bool isJitterRebound(const DirectionSegment& segA,
                            const DirectionSegment& segB,
                            const DirectionSegment& segC,
                            double dpiScale = 1.0) noexcept {
    const Direction a = segA.dir;
    const Direction b = segB.dir;
    const Direction c = segC.dir;
    if (a != c || a == Direction::None) return false;

    const double s = clampDpiScale(dpiScale);
    const bool hasGeom = segmentHasGeometry(segA) || segmentHasGeometry(segB) || segmentHasGeometry(segC);

    // 1. 180度反向回弹抖动（覆盖全部 8 方向，含 4 正交与 4 对角）：
    //    仅当中间段 b 确为极短手抖毛刺（<=20dp 且不足前后两臂最短值的 25%）时才折叠，
    //    绝不误杀正常有意绘制的 U-D-U (强制刷新) / D-U-D (任务管理器) 等三段折返手势。
    if (oppositeDirection(a) == b) {
        const double minArm = (std::min)(segA.length, segC.length);
        return hasGeom &&
               segB.length > 1.5 &&
               segB.length <= 20.0 * s &&
               minArm >= 36.0 * s &&
               segB.length < minArm * 0.25;
    }
    // 2. 45度微小对角抖动 (正交 -> 邻近对角 -> 正交)：
    //    带几何信息时同时支持小手势固定容差与大画框长边比例容差（<=16% 邻臂总长），
    //    严禁把 382px 主斜臂 (如 D:29->DL:382->D:25) 吞进短正交段。
    if ((a == Direction::Down && (b == Direction::DownRight || b == Direction::DownLeft)) ||
        (a == Direction::Up   && (b == Direction::UpRight   || b == Direction::UpLeft))   ||
        (a == Direction::Left && (b == Direction::UpLeft    || b == Direction::DownLeft)) ||
        (a == Direction::Right&& (b == Direction::UpRight   || b == Direction::DownRight))) {
        if (!hasGeom) return true;
        const double maxArm = (std::max)(segA.length, segC.length);
        const double maxJitterPx = (std::max)(44.0 * s, (segA.length + segC.length) * 0.16);
        return segB.length <= maxJitterPx && segB.length < maxArm * 0.55;
    }
    // 3. 45度对角邻近正交抖动 (对角 -> 邻近正交 -> 对角，如 DR-D-DR, UR-R-UR；严防误伤 DR-UR-DR)：
    //    带几何信息时同样采用比例容差校验中间正交段确为短毛刺，严禁抹杀长达数百像素的正交主段。
    if ((a == Direction::DownRight && (b == Direction::Down || b == Direction::Right)) ||
        (a == Direction::DownLeft  && (b == Direction::Down || b == Direction::Left))  ||
        (a == Direction::UpRight   && (b == Direction::Up   || b == Direction::Right)) ||
        (a == Direction::UpLeft    && (b == Direction::Up   || b == Direction::Left))) {
        if (!hasGeom) return true;
        const double maxArm = (std::max)(segA.length, segC.length);
        const double maxJitterPx = (std::max)(44.0 * s, (segA.length + segC.length) * 0.16);
        return segB.length <= maxJitterPx && segB.length < maxArm * 0.55;
    }
    return false;
}

inline std::optional<Direction> completeIncompleteFillet(Direction known, Direction diagonal) noexcept {
    if (diagonal == Direction::DownRight) {
        if (known == Direction::Down) return Direction::Right;
        if (known == Direction::Right) return Direction::Down;
    } else if (diagonal == Direction::DownLeft) {
        if (known == Direction::Down) return Direction::Left;
        if (known == Direction::Left) return Direction::Down;
    } else if (diagonal == Direction::UpRight) {
        if (known == Direction::Up) return Direction::Right;
        if (known == Direction::Right) return Direction::Up;
    } else if (diagonal == Direction::UpLeft) {
        if (known == Direction::Up) return Direction::Left;
        if (known == Direction::Left) return Direction::Up;
    }
    return std::nullopt;
}

constexpr double kSharpDiagonalPairMinTiltDeg = 10.0;
constexpr double kArcArmDiagonalMergeMinTiltDeg = 12.0;
constexpr double kArcArmShortBendMergeMinTiltDeg = 8.0;
constexpr double kArcArmShortBendMaxRatio = 0.45;
constexpr double kNarrowChevronEachMinTiltDeg = 15.0;
constexpr double kNarrowChevronTotalSpreadDeg = 36.0;
constexpr double kNarrowChevronMinArmRatio = 0.30;
constexpr int kMaxTurnSegmentDistancePx = 16;

// 相邻 45° 两段单笔微弧 vs 真实折角分界常量（根治 Issue #78 D / DR / D-R 混淆）
constexpr double kAdjacentTwoSegCollinearMaxDeltaDeg = 34.0;
constexpr double kStrictDiagonalOrthoMinTurnDeltaDeg = 38.0;
constexpr double kStrictDiagonalOrthoMaxTargetErrDeg = 36.0;
constexpr double kStrictDiagonalOrthoMinEndTurnDeg = 52.0;
constexpr double kShortTailSkewMaxDeltaDeg = 28.0;
constexpr double kShortTailSkewMaxRatio = 0.30;
constexpr double kShortHeadSkewMaxRatio = 0.22;

// 单斜向弧线几何保护常量：严格区分“自然微弧单斜线”与“有明显拐点的两段正交折线/圆角”
constexpr double kSingleDiagMaxNetAngleErrDeg = 18.0;
constexpr double kSingleDiagTwoSegDominantRatio = 1.15;
constexpr double kSingleDiagTwoSegMinStraightness = 0.92;
constexpr double kSingleDiagTwoSegHighStraightness = 0.955;
constexpr double kSingleDiagMinDiagShare = 0.42;
constexpr double kSingleDiagTripletMinStraightness = 0.925;
constexpr double kSingleDiagTripletDominantArmRatio = 0.85;
constexpr double kSingleDiagPathMinStraightness = 0.93;
constexpr double kSingleDiagPathMaxSagittaRatio = 0.145;
constexpr double kSingleDiagPathMaxEndTurnDeg = 46.0;

// 全点集浅斜弧复核常量（兜底捕获未切出中间对角段的平缓斜弧，同时严格保护 1/4 圆弧与直角 L）
constexpr double kShallowArcMaxNetAngleErrDeg = 16.0;
constexpr double kShallowArcMinStraightness = 0.945;
constexpr double kShallowArcMaxSagittaRatio = 0.135;
constexpr double kShallowArcMaxEndTurnDeg = 42.0;
constexpr double kShallowArcEndWindowFraction = 0.35;

inline double segmentVectorAngleDeg(double dx, double dy) noexcept {
    double rad = std::atan2(-dy, dx);
    if (rad < 0.0) rad += 2.0 * kPi;
    return rad * 180.0 / kPi;
}

struct PolylineCornerMetrics {
    size_t vertexCount = 0;
    size_t significantCornerCount = 0;
    double maxCornerTurnDeg = 0.0;
};

/// 迭代式 Ramer-Douglas-Peucker 折线骨架提取与真实拐点分析（零递归风险，支持 4096 点亚毫秒级计算）
PolylineCornerMetrics analyzePolylineCorners(const std::vector<TrackPoint>& pts, double dpiScale) noexcept {
    PolylineCornerMetrics out{};
    if (pts.size() < 3) return out;

    const double s = clampDpiScale(dpiScale);
    const double netDx = static_cast<double>(pts.back().x - pts.front().x);
    const double netDy = static_cast<double>(pts.back().y - pts.front().y);
    const double chord = std::hypot(netDx, netDy);
    double totalLen = 0.0;
    for (size_t i = 1; i < pts.size(); ++i) {
        totalLen += std::hypot(static_cast<double>(pts[i].x - pts[i - 1].x),
                               static_cast<double>(pts[i].y - pts[i - 1].y));
    }
    if (totalLen < 12.0 * s) return out;

    const double eps = (std::clamp)((std::max)(chord, totalLen * 0.5) * 0.085, 10.0 * s, 26.0 * s);
    std::vector<uint8_t> keep(pts.size(), 0);
    keep.front() = 1;
    keep.back() = 1;

    std::vector<std::pair<size_t, size_t>> stack;
    stack.reserve(32);
    stack.emplace_back(0, pts.size() - 1);

    while (!stack.empty()) {
        const auto [start, end] = stack.back();
        stack.pop_back();
        if (end <= start + 1) continue;

        const double ax = static_cast<double>(pts[start].x);
        const double ay = static_cast<double>(pts[start].y);
        const double bx = static_cast<double>(pts[end].x);
        const double by = static_cast<double>(pts[end].y);
        const double abx = bx - ax;
        const double aby = by - ay;
        const double abLen = std::hypot(abx, aby);

        double maxDist = -1.0;
        size_t splitIdx = start;
        for (size_t i = start + 1; i < end; ++i) {
            const double px = static_cast<double>(pts[i].x) - ax;
            const double py = static_cast<double>(pts[i].y) - ay;
            const double dist = (abLen > 1e-6)
                ? (std::fabs(px * aby - py * abx) / abLen)
                : std::hypot(px, py);
            if (dist > maxDist) {
                maxDist = dist;
                splitIdx = i;
            }
        }
        if (maxDist > eps && splitIdx > start && splitIdx < end) {
            keep[splitIdx] = 1;
            stack.emplace_back(start, splitIdx);
            stack.emplace_back(splitIdx, end);
        }
    }

    std::vector<TrackPoint> verts;
    verts.reserve(16);
    for (size_t i = 0; i < pts.size(); ++i) {
        if (keep[i]) verts.push_back(pts[i]);
    }
    out.vertexCount = verts.size();
    if (verts.size() < 3) return out;

    const double minArmLen = (std::max)(16.0 * s, totalLen * 0.12);
    for (size_t i = 1; i + 1 < verts.size(); ++i) {
        const double dx1 = static_cast<double>(verts[i].x - verts[i - 1].x);
        const double dy1 = static_cast<double>(verts[i].y - verts[i - 1].y);
        const double dx2 = static_cast<double>(verts[i + 1].x - verts[i].x);
        const double dy2 = static_cast<double>(verts[i + 1].y - verts[i].y);
        const double l1 = std::hypot(dx1, dy1);
        const double l2 = std::hypot(dx2, dy2);
        if (l1 < 4.0 * s || l2 < 4.0 * s) continue;
        const double turn = circularDeltaDeg(segmentVectorAngleDeg(dx1, dy1),
                                             segmentVectorAngleDeg(dx2, dy2));
        if (turn > out.maxCornerTurnDeg) out.maxCornerTurnDeg = turn;
        if (turn >= 36.0 && l1 >= minArmLen && l2 >= minArmLen) {
            ++out.significantCornerCount;
        }
    }
    return out;
}

struct PathDiagonalMetrics {
    bool valid = false;
    double chord = 0.0;
    double totalLen = 0.0;
    double straightness = 0.0;
    double sagittaRatio = 1.0;
    double netAngleDeg = 0.0;
    double endTurnDeg = 180.0;
};

PathDiagonalMetrics computePathDiagonalMetrics(const std::vector<TrackPoint>& pts) noexcept {
    PathDiagonalMetrics m;
    if (pts.size() < 4) return m;

    const double netDx = static_cast<double>(pts.back().x - pts.front().x);
    const double netDy = static_cast<double>(pts.back().y - pts.front().y);
    const double chord = std::hypot(netDx, netDy);
    if (chord < 1.0) return m;

    std::vector<double> cumLen;
    cumLen.reserve(pts.size());
    cumLen.push_back(0.0);
    double totalLen = 0.0;
    double maxPerpDist = 0.0;
    for (size_t i = 1; i < pts.size(); ++i) {
        const double segDx = static_cast<double>(pts[i].x - pts[i - 1].x);
        const double segDy = static_cast<double>(pts[i].y - pts[i - 1].y);
        totalLen += std::hypot(segDx, segDy);
        cumLen.push_back(totalLen);

        const double px = static_cast<double>(pts[i].x - pts.front().x);
        const double py = static_cast<double>(pts[i].y - pts.front().y);
        const double perpDist = std::fabs(px * netDy - py * netDx) / chord;
        if (perpDist > maxPerpDist) {
            maxPerpDist = perpDist;
        }
    }
    if (totalLen < 1.0) return m;

    const double startTarget = totalLen * kShallowArcEndWindowFraction;
    const double endTarget = totalLen * (1.0 - kShallowArcEndWindowFraction);
    size_t startIdx = 1;
    while (startIdx + 1 < pts.size() && cumLen[startIdx] < startTarget) {
        ++startIdx;
    }
    size_t endIdx = pts.size() - 2;
    while (endIdx > 0 && cumLen[endIdx] > endTarget) {
        --endIdx;
    }

    const double headDx = static_cast<double>(pts[startIdx].x - pts.front().x);
    const double headDy = static_cast<double>(pts[startIdx].y - pts.front().y);
    const double tailDx = static_cast<double>(pts.back().x - pts[endIdx].x);
    const double tailDy = static_cast<double>(pts.back().y - pts[endIdx].y);
    if (std::hypot(headDx, headDy) < 4.0 || std::hypot(tailDx, tailDy) < 4.0) {
        return m;
    }

    m.valid = true;
    m.chord = chord;
    m.totalLen = totalLen;
    m.straightness = chord / totalLen;
    m.sagittaRatio = maxPerpDist / chord;
    m.netAngleDeg = segmentVectorAngleDeg(netDx, netDy);
    m.endTurnDeg = circularDeltaDeg(segmentVectorAngleDeg(headDx, headDy),
                                    segmentVectorAngleDeg(tailDx, tailDy));
    return m;
}

inline bool pathAllowsSingleDiagonal(const std::vector<TrackPoint>* pts, Direction targetDiag) noexcept {
    if (!pts || pts->size() < 4) return true;
    const auto m = computePathDiagonalMetrics(*pts);
    if (!m.valid) return true;
    return circularDeltaDeg(m.netAngleDeg, directionCenterDeg(targetDiag)) <= kSingleDiagMaxNetAngleErrDeg &&
           m.straightness >= kSingleDiagPathMinStraightness &&
           m.sagittaRatio <= kSingleDiagPathMaxSagittaRatio &&
           m.endTurnDeg <= kSingleDiagPathMaxEndTurnDeg;
}

inline bool isAdjacent45Deg(Direction a, Direction b) noexcept {
    if (a == Direction::None || b == Direction::None || a == b) return false;
    return circularDeltaDeg(directionCenterDeg(a), directionCenterDeg(b)) <= 46.0;
}

inline Direction orthogonalPairToDiagonal(const std::string& code) noexcept {
    if (code == "U-R" || code == "R-U") return Direction::UpRight;
    if (code == "U-L" || code == "L-U") return Direction::UpLeft;
    if (code == "D-R" || code == "R-D") return Direction::DownRight;
    if (code == "D-L" || code == "L-D") return Direction::DownLeft;
    return Direction::None;
}

inline bool shouldPreserveTwoSegDiagonal(const DirectionSegment& diagSeg,
                                         const DirectionSegment& cardSeg) noexcept {
    if (!segmentHasGeometry(diagSeg) || !segmentHasGeometry(cardSeg)) {
        return false;
    }
    const double netDx = diagSeg.dx + cardSeg.dx;
    const double netDy = diagSeg.dy + cardSeg.dy;
    const double chord = std::hypot(netDx, netDy);
    const double pathLen = diagSeg.length + cardSeg.length;
    if (chord < 1.0 || pathLen < 1.0) {
        return false;
    }
    const double diagAngleErr =
        circularDeltaDeg(segmentVectorAngleDeg(netDx, netDy), directionCenterDeg(diagSeg.dir));
    if (diagAngleErr > kSingleDiagMaxNetAngleErrDeg) {
        return false;
    }
    const double straightness = chord / pathLen;
    const double diagShare = diagSeg.length / pathLen;
    if (diagSeg.length >= cardSeg.length * kSingleDiagTwoSegDominantRatio &&
        straightness >= kSingleDiagTwoSegMinStraightness) {
        return true;
    }
    return straightness >= kSingleDiagTwoSegHighStraightness &&
           diagShare >= kSingleDiagMinDiagShare;
}

inline bool shouldPreserveTripletDiagonal(const DirectionSegment& firstCard,
                                          const DirectionSegment& midDiag,
                                          const DirectionSegment& lastCard) noexcept {
    if (!segmentHasGeometry(firstCard) || !segmentHasGeometry(midDiag) || !segmentHasGeometry(lastCard)) {
        return false;
    }
    const double netDx = firstCard.dx + midDiag.dx + lastCard.dx;
    const double netDy = firstCard.dy + midDiag.dy + lastCard.dy;
    const double chord = std::hypot(netDx, netDy);
    const double pathLen = firstCard.length + midDiag.length + lastCard.length;
    if (chord < 1.0 || pathLen < 1.0) {
        return false;
    }
    const double diagAngleErr =
        circularDeltaDeg(segmentVectorAngleDeg(netDx, netDy), directionCenterDeg(midDiag.dir));
    if (diagAngleErr > kSingleDiagMaxNetAngleErrDeg) {
        return false;
    }
    const double straightness = chord / pathLen;
    const double diagShare = midDiag.length / pathLen;
    const double maxArm = (std::max)(firstCard.length, lastCard.length);
    return straightness >= kSingleDiagTripletMinStraightness &&
           diagShare >= kSingleDiagMinDiagShare &&
           midDiag.length >= maxArm * kSingleDiagTripletDominantArmRatio;
}

inline DirectionSegment mergeDiagonalSegments(Direction targetDir,
                                              const DirectionSegment& a,
                                              const DirectionSegment& b) noexcept {
    return DirectionSegment{
        targetDir,
        a.length + b.length,
        a.dx + b.dx,
        a.dy + b.dy,
    };
}

inline DirectionSegment mergeDiagonalTriplet(Direction targetDir,
                                             const DirectionSegment& a,
                                             const DirectionSegment& b,
                                             const DirectionSegment& c) noexcept {
    return DirectionSegment{
        targetDir,
        a.length + b.length + c.length,
        a.dx + b.dx + c.dx,
        a.dy + b.dy + c.dy,
    };
}

inline Direction sharpDiagonalPartner(Direction cardinal, Direction diagonal) noexcept {
    // 仅针对夹角严格等于 135° 的「正交 + 跨象限对角」尖角对（如 V: D+UR -> DR+UR）
    switch (cardinal) {
        case Direction::Down:
            if (diagonal == Direction::UpRight) return Direction::DownRight;
            if (diagonal == Direction::UpLeft)  return Direction::DownLeft;
            return Direction::None;
        case Direction::Up:
            if (diagonal == Direction::DownRight) return Direction::UpRight;
            if (diagonal == Direction::DownLeft)  return Direction::UpLeft;
            return Direction::None;
        case Direction::Right:
            if (diagonal == Direction::DownLeft) return Direction::DownRight;
            if (diagonal == Direction::UpLeft)   return Direction::UpRight;
            return Direction::None;
        case Direction::Left:
            if (diagonal == Direction::DownRight) return Direction::DownLeft;
            if (diagonal == Direction::UpRight)   return Direction::UpLeft;
            return Direction::None;
        default:
            return Direction::None;
    }
}

inline double tiltTowardDiagonalDeg(const DirectionSegment& seg,
                                    Direction cardinal,
                                    Direction targetDiag) noexcept {
    if (std::hypot(seg.dx, seg.dy) < 1.0) return 0.0;
    double primary = 0.0;
    double side = 0.0;
    switch (cardinal) {
        case Direction::Down:
            primary = seg.dy;
            side = (targetDiag == Direction::DownRight) ? seg.dx
                 : (targetDiag == Direction::DownLeft ? -seg.dx : 0.0);
            break;
        case Direction::Up:
            primary = -seg.dy;
            side = (targetDiag == Direction::UpRight) ? seg.dx
                 : (targetDiag == Direction::UpLeft ? -seg.dx : 0.0);
            break;
        case Direction::Right:
            primary = seg.dx;
            side = (targetDiag == Direction::DownRight) ? seg.dy
                 : (targetDiag == Direction::UpRight ? -seg.dy : 0.0);
            break;
        case Direction::Left:
            primary = -seg.dx;
            side = (targetDiag == Direction::DownLeft) ? seg.dy
                 : (targetDiag == Direction::UpLeft ? -seg.dy : 0.0);
            break;
        default:
            return 0.0;
    }
    if (primary <= 1e-6 || side <= 0.0) return 0.0;
    return std::atan2(side, primary) * 180.0 / kPi;
}

void compressSegments(std::vector<DirectionSegment>& segs) {
    std::vector<DirectionSegment> out;
    for (auto& s : segs) {
        if (s.dir == Direction::None || s.length <= 0.0) continue;
        if (!out.empty() && out.back().dir == s.dir) {
            out.back().length += s.length;
            out.back().dx += s.dx;
            out.back().dy += s.dy;
        } else {
            out.push_back(s);
        }
    }
    segs = std::move(out);
}

void resolveSharpDiagonalSegments(std::vector<DirectionSegment>& current) {
    if (current.size() < 2) return;

    // 1. 正交 + 135° 反向跨象限对角（如手写 V 左笔稍陡初判为 D-UR，或右笔稍陡初判为 DR-U）：
    //    若正交段自身已向对应尖角侧倾斜 >= 6°，直接还原为双对角尖角（DR-UR 等），支持 V/∧/</>/W/M。
    bool changed = true;
    while (changed) {
        changed = false;
        for (size_t i = 0; i + 1 < current.size(); ++i) {
            auto& a = current[i];
            auto& b = current[i + 1];
            if (!isDiagonalDirection(a.dir) && isDiagonalDirection(b.dir)) {
                const Direction partner = sharpDiagonalPartner(a.dir, b.dir);
                if (partner != Direction::None &&
                    tiltTowardDiagonalDeg(a, a.dir, partner) >= kSharpDiagonalPairMinTiltDeg) {
                    a.dir = partner;
                    changed = true;
                }
            } else if (isDiagonalDirection(a.dir) && !isDiagonalDirection(b.dir)) {
                const Direction partner = sharpDiagonalPartner(b.dir, a.dir);
                if (partner != Direction::None &&
                    tiltTowardDiagonalDeg(b, b.dir, partner) >= kSharpDiagonalPairMinTiltDeg) {
                    b.dir = partner;
                    changed = true;
                }
            }
        }
    }

    // 2. 两段 180° 反向正交且向同一侧大幅张开的对称窄尖角（如窄印刷体 V：两边各偏 >= 15°、总张角 >= 36°）：
    //    追加两臂最小长度比护栏（>= 30%），严防 D(200px)+U(25px) 这类不对称回钩误升格为 V 形。
    if (current.size() == 2 && oppositeCardinal(current[0].dir) == current[1].dir) {
        const double maxArm = (std::max)(current[0].length, current[1].length);
        const double minArm = (std::min)(current[0].length, current[1].length);
        const bool armsBalanced = (!segmentHasGeometry(current[0]) && !segmentHasGeometry(current[1])) ||
                                  (maxArm > 1e-6 && minArm >= maxArm * kNarrowChevronMinArmRatio);
        auto tryPromoteNarrowChevron = [&](Direction diag0, Direction diag1) -> bool {
            if (!armsBalanced) return false;
            const double t0 = tiltTowardDiagonalDeg(current[0], current[0].dir, diag0);
            const double t1 = tiltTowardDiagonalDeg(current[1], current[1].dir, diag1);
            if (t0 >= kNarrowChevronEachMinTiltDeg &&
                t1 >= kNarrowChevronEachMinTiltDeg &&
                (t0 + t1) >= kNarrowChevronTotalSpreadDeg) {
                current[0].dir = diag0;
                current[1].dir = diag1;
                return true;
            }
            return false;
        };

        const Direction d0 = current[0].dir;
        if (d0 == Direction::Down) {
            if (!tryPromoteNarrowChevron(Direction::DownRight, Direction::UpRight)) {
                tryPromoteNarrowChevron(Direction::DownLeft, Direction::UpLeft);
            }
        } else if (d0 == Direction::Up) {
            if (!tryPromoteNarrowChevron(Direction::UpRight, Direction::DownRight)) {
                tryPromoteNarrowChevron(Direction::UpLeft, Direction::DownLeft);
            }
        } else if (d0 == Direction::Right) {
            if (!tryPromoteNarrowChevron(Direction::DownRight, Direction::DownLeft)) {
                tryPromoteNarrowChevron(Direction::UpRight, Direction::UpLeft);
            }
        } else if (d0 == Direction::Left) {
            if (!tryPromoteNarrowChevron(Direction::DownLeft, Direction::DownRight)) {
                tryPromoteNarrowChevron(Direction::UpLeft, Direction::UpRight);
            }
        }
    }
}

std::vector<Direction> dirsFromSegments(const std::vector<DirectionSegment>& segs) {
    std::vector<Direction> out;
    out.reserve(segs.size());
    for (const auto& s : segs) out.push_back(s.dir);
    return out;
}

inline double segmentAngleOrCenterDeg(const DirectionSegment& seg) noexcept {
    if (segmentHasGeometry(seg)) {
        return segmentVectorAngleDeg(seg.dx, seg.dy);
    }
    return directionCenterDeg(seg.dir);
}

std::vector<DirectionSegment> simplifySegmentsDetailed(
    std::vector<DirectionSegment> current,
    const std::vector<TrackPoint>* rawPts = nullptr,
    double dpiScale = 1.0,
    double angleToleranceDeg = 22.5,
    ProfileRecognitionHints hints = {}) {
    const double s = clampDpiScale(dpiScale);
    compressSegments(current);

    // 预清洗（仅在带真实几何坐标且多段时执行）：
    // 1. 起笔极短相邻 45° 偏斜吸收进紧邻主斜臂（如 D:29px(254°) -> DL:382px(211°) -> ...）；
    // 2. 收笔极短且夹角 < 28° 的相邻 45° 拉平惯性吸收进前导主斜臂（如 DL:423 -> DR:416(332°) -> R:52(347°)）。
    // 严格保护 90° 正交短拐角 (D-R) 与 180° 折返 T 形末笔 (L-R-DR)。
    if (current.size() >= 3 && segmentHasGeometry(current.front()) && segmentHasGeometry(current.back())) {
        if (isAdjacent45Deg(current[0].dir, current[1].dir) &&
            !isDiagonalDirection(current[0].dir) && isDiagonalDirection(current[1].dir)) {
            const double delta = circularDeltaDeg(segmentAngleOrCenterDeg(current[0]),
                                                  segmentAngleOrCenterDeg(current[1]));
            if (current[0].length <= (std::max)(36.0 * s, current[1].length * kShortHeadSkewMaxRatio) &&
                current[1].length >= 80.0 * s &&
                delta <= 48.0) {
                current[1] = mergeDiagonalSegments(current[1].dir, current[0], current[1]);
                current.erase(current.begin());
            }
        }
    }

    bool modified = true;
    while (modified && current.size() >= 3) {
        modified = false;
        std::vector<DirectionSegment> next;
        for (size_t i = 0; i < current.size(); ) {
            // 1. 四段平滑半圆弧还原：R-DR-DL-L -> R-D-L（覆盖全部 8 种对称圆弧，带巨型双对角保护）
            if (i + 3 < current.size()) {
                const Direction a = current[i].dir;
                const Direction d1 = current[i + 1].dir;
                const Direction d2 = current[i + 2].dir;
                const Direction c = current[i + 3].dir;
                const Direction shared = sharedCardinalBetweenDiagonals(d1, d2);
                const bool hasGeom4 = segmentHasGeometry(current[i]) && segmentHasGeometry(current[i + 3]);
                const bool midNotHugeChevron = !hasGeom4 ||
                    ((current[i + 1].length + current[i + 2].length) <=
                     (std::max)(260.0 * s, (current[i].length + current[i + 3].length) * 2.2));
                if (shared != Direction::None &&
                    midNotHugeChevron &&
                    isCornerFillet(a, d1, shared) &&
                    isCornerFillet(shared, d2, c)) {
                    next.push_back(current[i]);
                    next.push_back({shared,
                                    current[i + 1].length + current[i + 2].length,
                                    current[i + 1].dx + current[i + 2].dx,
                                    current[i + 1].dy + current[i + 2].dy});
                    next.push_back(current[i + 3]);
                    i += 4;
                    modified = true;
                    continue;
                }
            }
            // 1b. 180° 急折发卡弯吸收（专治 L-R-D / R-L-D 等折返接正交第三笔的微弯毛刺，已按 dpiScale 归一化）
            if (i + 3 < current.size()) {
                const Direction a = current[i].dir;
                const Direction b = current[i + 1].dir;
                const Direction c = current[i + 2].dir;
                const Direction d = current[i + 3].dir;
                const Direction oppA = oppositeCardinal(a);
                if (oppA != Direction::None && c == oppA && d != a && d != c) {
                    const bool bIsMinorBend =
                        (isDiagonalDirection(b) &&
                         (completeIncompleteFillet(a, b).has_value() ||
                          completeIncompleteFillet(c, b).has_value())) ||
                        (!isDiagonalDirection(b) && b != a && b != c);
                    const double armMin = (std::min)(current[i].length, current[i + 2].length);
                    const double dLen = current[i + 3].length;
                    const bool dIsSubstantialOrtho =
                        (!isDiagonalDirection(d)) ||
                        (completeIncompleteFillet(c, d).has_value() && dLen >= 22.0 * s);
                    if (bIsMinorBend && dIsSubstantialOrtho &&
                        current[i + 1].length <= 36.0 * s &&
                        current[i + 1].length < armMin * 0.42 &&
                        current[i + 1].length < dLen * 0.50) {
                        next.push_back(current[i]);
                        next.push_back(current[i + 2]);
                        next.push_back(current[i + 3]);
                        i += 4;
                        modified = true;
                        continue;
                    }
                }
            }
            if (i + 2 < current.size()) {
                const Direction a = current[i].dir;
                const Direction b = current[i + 1].dir;
                const Direction c = current[i + 2].dir;
                const bool hasGeom3 = segmentHasGeometry(current[i]) ||
                                      segmentHasGeometry(current[i + 1]) ||
                                      segmentHasGeometry(current[i + 2]);
                if (isJitterRebound(current[i], current[i + 1], current[i + 2], s)) {
                    next.push_back({a,
                                    current[i].length + current[i + 1].length + current[i + 2].length,
                                    current[i].dx + current[i + 1].dx + current[i + 2].dx,
                                    current[i].dy + current[i + 1].dy + current[i + 2].dy});
                    i += 3;
                    modified = true;
                    continue;
                }
                if (isCornerFillet(a, b, c)) {
                    const bool allowSingleDiag = (current.size() != 3) || pathAllowsSingleDiagonal(rawPts, b);
                    if (allowSingleDiag && shouldPreserveTripletDiagonal(current[i], current[i + 1], current[i + 2])) {
                        next.push_back(mergeDiagonalTriplet(b, current[i], current[i + 1], current[i + 2]));
                        i += 3;
                        modified = true;
                        continue;
                    }
                    // 有界圆角保护：若中间对角段长达数百像素且明显压倒两侧极短过渡段（如 D:27->DR:274->R:75），
                    // 严禁把 274px 主斜臂当圆角扔掉；仅丢弃占主段极小比例的过渡正交段。
                    if (hasGeom3 && current[i + 1].length > (std::max)(110.0 * s, (current[i].length + current[i + 2].length) * 0.68)) {
                        const double minSide = (std::min)(current[i].length, current[i + 2].length);
                        if (minSide <= 45.0 * s && minSide < current[i + 1].length * 0.25) {
                            if (current[i].length <= current[i + 2].length) {
                                next.push_back(mergeDiagonalSegments(b, current[i], current[i + 1]));
                                next.push_back(current[i + 2]);
                            } else {
                                next.push_back(current[i]);
                                next.push_back(mergeDiagonalSegments(b, current[i + 1], current[i + 2]));
                            }
                            i += 3;
                            modified = true;
                            continue;
                        }
                        // 三段均为巨幅有效段时完整保留，不强行抹杀长斜臂
                        next.push_back(current[i]);
                        ++i;
                        continue;
                    }
                    next.push_back(current[i]);
                    next.push_back(current[i + 2]);
                    i += 3;
                    modified = true;
                    continue;
                }
                if (isDiagonalCornerFillet(a, b, c)) {
                    const double minDiag = (std::min)(current[i].length, current[i + 2].length);
                    const bool bIsShortCornerArc = !hasGeom3 ||
                        (current[i + 1].length <= (std::max)(60.0 * s, minDiag * 0.50));
                    if (bIsShortCornerArc) {
                        next.push_back(current[i]);
                        next.push_back(current[i + 2]);
                        i += 3;
                        modified = true;
                        continue;
                    }
                }
                // 回中点锐角对角过渡吸收（实机 T 形 L-R-D 典型轨迹 L-R-DL-D，带长度比例保护）
                {
                    const Direction oppA = oppositeCardinal(a);
                    const bool bNotHugeMainArm = !hasGeom3 ||
                        (current[i + 1].length <= (std::max)(120.0 * s, (current[i].length + current[i + 2].length) * 0.90));
                    if (oppA != Direction::None &&
                        bNotHugeMainArm &&
                        !isDiagonalDirection(c) && c != a && c != oppA &&
                        isDiagonalDirection(b) &&
                        isCornerFillet(oppA, b, c)) {
                        next.push_back(current[i]);
                        next.push_back({c,
                                        current[i + 1].length + current[i + 2].length,
                                        current[i + 1].dx + current[i + 2].dx,
                                        current[i + 1].dy + current[i + 2].dy});
                        i += 3;
                        modified = true;
                        continue;
                    }
                }
                // 反向夹心单对角圆弧：同时支持进弯与出弯对角（如 R-DR-L 与 R-DL-L 均对称归约为 R-D-L）
                const Direction oppA = oppositeCardinal(a);
                if (oppA != Direction::None && c == oppA) {
                    auto mid = completeIncompleteFillet(a, b);
                    if (!mid) mid = completeIncompleteFillet(c, b);
                    if (mid) {
                        next.push_back(current[i]);
                        next.push_back({*mid, current[i + 1].length, current[i + 1].dx, current[i + 1].dy});
                        next.push_back(current[i + 2]);
                        i += 3;
                        modified = true;
                        continue;
                    }
                }
                // 三段未拉平圆弧双对角：如 R-DR-DL -> R-D-DL（随后由收尾回折规则补全为 R-D-L）；
                // 若首段正交已经明显朝 b 对角倾斜（弧臂 V），合并为 b；若 b/c 为巨幅双斜臂则保持不误吞。
                const Direction sharedTail = sharedCardinalBetweenDiagonals(b, c);
                if (sharedTail != Direction::None && isCornerFillet(a, b, sharedTail)) {
                    const double tiltA = tiltTowardDiagonalDeg(current[i], a, b);
                    const bool isArcArmBend =
                        tiltA >= kArcArmDiagonalMergeMinTiltDeg ||
                        (tiltA >= kArcArmShortBendMergeMinTiltDeg &&
                         current[i + 1].length < current[i + 2].length * kArcArmShortBendMaxRatio);
                    if (isArcArmBend) {
                        next.push_back({b,
                                        current[i].length + current[i + 1].length,
                                        current[i].dx + current[i + 1].dx,
                                        current[i].dy + current[i + 1].dy});
                        next.push_back(current[i + 2]);
                        i += 3;
                        modified = true;
                        continue;
                    }
                    const bool bNotHugeDiag = !hasGeom3 ||
                        (current[i + 1].length <= (std::max)(150.0 * s, current[i].length * 1.6));
                    if (bNotHugeDiag) {
                        next.push_back(current[i]);
                        next.push_back({sharedTail, current[i + 1].length, current[i + 1].dx, current[i + 1].dy});
                        next.push_back(current[i + 2]);
                        i += 3;
                        modified = true;
                        continue;
                    }
                }
            }
            next.push_back(current[i]);
            ++i;
        }
        current = std::move(next);
        compressSegments(current);
    }

    // 尾段短微平惯性吸收（多段斜臂手势收尾如 DL:423 -> DR:416(332°) -> R:52(347°)）：
    // 若最后两段呈「长主斜臂 + 极短相邻 45° 同向小夹角尾段（夹角 < 28° 且占比 <= 30%）」，吸收进主斜臂。
    if (current.size() >= 3) {
        const auto& prev = current[current.size() - 2];
        const auto& tail = current.back();
        if (segmentHasGeometry(prev) && segmentHasGeometry(tail) &&
            isDiagonalDirection(prev.dir) && !isDiagonalDirection(tail.dir) &&
            isAdjacent45Deg(prev.dir, tail.dir)) {
            const double delta = circularDeltaDeg(segmentAngleOrCenterDeg(prev),
                                                  segmentAngleOrCenterDeg(tail));
            if (delta < kShortTailSkewMaxDeltaDeg &&
                tail.length <= (std::max)(85.0 * s, prev.length * kShortTailSkewMaxRatio)) {
                current[current.size() - 2] = mergeDiagonalSegments(prev.dir, prev, tail);
                current.pop_back();
            }
        }
    }

    // 三路几何判别助手：处理 2 段相邻 45° 序列（如 D+DR 或 DR+R），彻底根治“非 DR 即强改 D-R”的悬崖误杀。
    auto resolveTwoSegmentAdjacent45 = [&](bool diagIsSecond) -> bool {
        const DirectionSegment& seg0 = current[0];
        const DirectionSegment& seg1 = current[1];
        const DirectionSegment& cardSeg = diagIsSecond ? seg0 : seg1;
        const DirectionSegment& diagSeg = diagIsSecond ? seg1 : seg0;
        const auto completed = completeIncompleteFillet(cardSeg.dir, diagSeg.dir);
        if (!completed) return false;

        // 纯离散无坐标静态 API 兼容（GestureRecognizer::simplifyDirections({Down, DownRight}) -> D-R）
        const bool hasGeom = segmentHasGeometry(seg0) && segmentHasGeometry(seg1);
        if (!hasGeom) {
            if (diagIsSecond) {
                current[1].dir = *completed;
            } else {
                current[0].dir = *completed;
            }
            return true;
        }

        const double netDx = seg0.dx + seg1.dx;
        const double netDy = seg0.dy + seg1.dy;
        const double netAngleDeg = segmentVectorAngleDeg(netDx, netDy);
        const double segAngleDelta = circularDeltaDeg(segmentAngleOrCenterDeg(seg0),
                                                      segmentAngleOrCenterDeg(seg1));
        const PathDiagonalMetrics pathMetrics = rawPts ? computePathDiagonalMetrics(*rawPts) : PathDiagonalMetrics{};
        const PolylineCornerMetrics cornerMetrics = rawPts ? analyzePolylineCorners(*rawPts, s) : PolylineCornerMetrics{};

        // 情况 A：明确满足单斜线微弧保护（Issue #56） -> 直接合并为目标对角方向
        if (pathAllowsSingleDiagonal(rawPts, diagSeg.dir) &&
            shouldPreserveTwoSegDiagonal(diagSeg, cardSeg)) {
            current[0] = mergeDiagonalSegments(diagSeg.dir, seg0, seg1);
            current.pop_back();
            return true;
        }

        // 情况 B：单笔微弧/共线防误升格（Issue #78 头号元凶根治！）
        // 当两段真实夹角 < 34°（如 11°/13° 的 D:87(297°)+DR:106(308°)），或短尾微偏且无真实拐角时，
        // 整笔本质为单条直线或手腕自然微弧，绝不强行篡改成两段正交 D-R，而是按整笔净方向稳稳归类为 D 或 DR。
        const bool tinyBendSingleStroke = (segAngleDelta < kAdjacentTwoSegCollinearMaxDeltaDeg);
        const bool shortTailDrift = diagIsSecond &&
            (seg1.length < (std::max)(24.0 * s, seg0.length * 0.18)) &&
            (segAngleDelta < 40.0);
        const bool strictDiagCompetition = hints.hasDiagonal(diagSeg.dir);
        bool blockedByStrictCornerGate = false;
        if (strictDiagCompetition && diagIsSecond) {
            // 用户同时启用了该斜向（如 D + DR + D-R 共存）：要升格为 D-R 必须具备真实折角与充分转向
            const double tailErrToTarget =
                circularDeltaDeg(segmentAngleOrCenterDeg(seg1), directionCenterDeg(*completed));
            const bool hasRealCorner =
                (segAngleDelta >= kStrictDiagonalOrthoMinTurnDeltaDeg) &&
                (tailErrToTarget <= kStrictDiagonalOrthoMaxTargetErrDeg ||
                 (pathMetrics.valid && pathMetrics.endTurnDeg >= kStrictDiagonalOrthoMinEndTurnDeg) ||
                 cornerMetrics.significantCornerCount > 0);
            if (!hasRealCorner) {
                blockedByStrictCornerGate = true;
            }
        }

        if (tinyBendSingleStroke || shortTailDrift || blockedByStrictCornerGate) {
            const Direction singleDir = angleDegToDirectionWithHints(netAngleDeg, angleToleranceDeg, hints);
            // 仅归类为涉及的两方向之一（单笔 D 或 DR），杜绝越界跳变
            const Direction resolvedDir = (singleDir == cardSeg.dir || singleDir == diagSeg.dir)
                ? singleDir
                : ((circularDeltaDeg(netAngleDeg, directionCenterDeg(diagSeg.dir)) <
                    circularDeltaDeg(netAngleDeg, directionCenterDeg(cardSeg.dir)))
                       ? diagSeg.dir
                       : cardSeg.dir);
            current[0] = mergeDiagonalSegments(resolvedDir, seg0, seg1);
            current.pop_back();
            return true;
        }

        // 情况 C：确认存在真实折角，按原有圆角补全语义处理
        if (diagIsSecond) {
            current[1].dir = *completed;
        } else {
            if (current[0].length < current[1].length * 0.40) {
                current.erase(current.begin());
            } else {
                current[0].dir = *completed;
            }
        }
        return true;
    };

    bool filletModified = true;
    while (filletModified && current.size() >= 2) {
        filletModified = false;
        if (current.size() == 2) {
            if (completeIncompleteFillet(current[0].dir, current[1].dir).has_value()) {
                filletModified = resolveTwoSegmentAdjacent45(true);
            } else if (completeIncompleteFillet(current[1].dir, current[0].dir).has_value()) {
                filletModified = resolveTwoSegmentAdjacent45(false);
            }
        } else if (auto completed = completeIncompleteFillet(
                       current[current.size() - 2].dir, current.back().dir)) {
            const Direction prevPrev = current[current.size() - 3].dir;
            const Direction oppPrevPrev = oppositeCardinal(prevPrev);
            const bool hasGeomBack = segmentHasGeometry(current.back());
            if (oppPrevPrev != Direction::None && *completed == oppPrevPrev) {
                // 反向回折第三笔（如反 C: R-D-DL -> R-D-L、U 形: D-R-UR -> D-R-U），补齐最小长度护栏防微抖；
                // 对已完成 4 边的大画框，末尾 <14% 邻边长度的微小收口斜钩直接裁除，严防把闭合框错升为 5 段。
                const double minReverseLen = (current.size() >= 5)
                    ? (std::max)(16.0 * s, current[current.size() - 2].length * 0.14)
                    : (16.0 * s);
                if (!hasGeomBack || current.back().length >= minReverseLen) {
                    current.back().dir = *completed;
                } else {
                    current.pop_back();
                }
                filletModified = true;
            } else if (*completed == prevPrev) {
                // 同象限收笔惯性微垂（如 D-R-DR -> D-R），带长度上限防误删 250px 有意长斜段
                const bool isShortDroop = !hasGeomBack ||
                    (current.back().length <= (std::max)(95.0 * s, current[current.size() - 2].length * 0.75));
                if (isShortDroop) {
                    current.pop_back();
                    filletModified = true;
                }
            } else if (oppPrevPrev != Direction::None &&
                       current[current.size() - 2].dir == oppPrevPrev &&
                       current.back().length >= 22.0 * s &&
                       current.back().length >= current[current.size() - 2].length * 0.25) {
                // 180° 折返后拐出的明确第三笔（如 L-R-DR -> L-R-D）
                current.back().dir = *completed;
                filletModified = true;
            } else if (current.back().length >= 24.0 * s &&
                       current.back().length >= current[current.size() - 2].length * 0.45) {
                current.back().dir = *completed;
                filletModified = true;
            } else {
                current.pop_back();
                filletModified = true;
            }
        }
        if (current.size() >= 3) {
            if (auto invented = completeIncompleteFillet(current[1].dir, current[0].dir)) {
                const bool isReversingThreeSeg =
                    oppositeCardinal(current[2].dir) != Direction::None &&
                    *invented == oppositeCardinal(current[2].dir);
                const double dropRatio = isReversingThreeSeg ? 0.22 : 0.40;
                if (current[0].length < current[1].length * dropRatio) {
                    current.erase(current.begin());
                } else {
                    current[0].dir = *invented;
                }
                filletModified = true;
            } else if (current.size() == 3 &&
                       isDiagonalDirection(current[0].dir) &&
                       !isDiagonalDirection(current[1].dir) &&
                       !isDiagonalDirection(current[2].dir)) {
                // 首段微斜折返归一（实机轨迹 DL-R-D -> L-R-D），加角度/比例防误伤大幅纯 45° 对角首段
                const Direction oppSecond = oppositeCardinal(current[1].dir);
                const double errToOpp = circularDeltaDeg(segmentAngleOrCenterDeg(current[0]),
                                                         directionCenterDeg(oppSecond));
                const bool allowFirstDiagNormalize = !segmentHasGeometry(current[0]) ||
                    errToOpp <= 38.0 ||
                    current[0].length <= current[1].length * 1.4;
                if (oppSecond != Direction::None &&
                    allowFirstDiagNormalize &&
                    isCornerFillet(oppSecond, current[0].dir, current[2].dir)) {
                    current[0].dir = oppSecond;
                    filletModified = true;
                }
            }
        }
        compressSegments(current);
    }

    resolveSharpDiagonalSegments(current);
    compressSegments(current);

    // 比例闭合过冲裁剪（Issue #499）：大尺寸画框收笔时哪怕仅越过起笔角 5%~20%，绝对像素也会超过 24px 形成第 5 段；
    // 仅当第 0..3 段严格构成 8 种正交闭合矩形循环、第 4 段沿第 0 段方向延续且长度不超过对应平行边 25%、
    // 且第 3 边已走完对边 >=60% 时，安全裁除闭合过冲尾段（绝不影响 R-D-R-D-R 等非闭合 5 段手势）。
    if (current.size() == 5 &&
        segmentHasGeometry(current[0]) &&
        segmentHasGeometry(current[4]) &&
        isClosedOrthoBoxDirections(current[0].dir, current[1].dir, current[2].dir, current[3].dir) &&
        current[4].dir == current[0].dir) {
        const double maxOvershootLen = (std::min)(current[0].length, current[2].length) * 0.25;
        if (current[4].length <= maxOvershootLen &&
            current[3].length >= current[1].length * 0.60) {
            current.pop_back();
        }
    }

    return current;
}

std::vector<Direction> simplifySegments(
    std::vector<DirectionSegment> current,
    const std::vector<TrackPoint>* rawPts = nullptr,
    double dpiScale = 1.0,
    double angleToleranceDeg = 22.5,
    ProfileRecognitionHints hints = {}) {
    return dirsFromSegments(simplifySegmentsDetailed(
        std::move(current), rawPts, dpiScale, angleToleranceDeg, hints));
}

// ── 连续几何形状相似度匹配器（方向敏感，支持预编译零堆分配折线 + 圆弧多原型） ────

using ShapePt = ShapeSamplePoint;
constexpr size_t kShapeSampleCount = kGestureShapeSampleCount;

double shapePtDist(const ShapePt& a, const ShapePt& b) noexcept {
    return std::hypot(b.x - a.x, b.y - a.y);
}

double polylineLength(const std::vector<ShapePt>& pts) noexcept {
    double total = 0.0;
    for (size_t i = 1; i < pts.size(); ++i) {
        total += shapePtDist(pts[i - 1], pts[i]);
    }
    return total;
}

bool resampleTrackPointsAndNormalize(const std::vector<TrackPoint>& raw,
                                     std::array<ShapePt, kShapeSampleCount>& out,
                                     double& outTotalLen,
                                     double& outStraightness) noexcept {
    outTotalLen = 0.0;
    outStraightness = 1.0;
    if (raw.size() < 2) return false;

    for (size_t i = 1; i < raw.size(); ++i) {
        outTotalLen += std::hypot(static_cast<double>(raw[i].x - raw[i - 1].x),
                                  static_cast<double>(raw[i].y - raw[i - 1].y));
    }
    if (outTotalLen < 1e-4) return false;

    const double chord = std::hypot(static_cast<double>(raw.back().x - raw.front().x),
                                    static_cast<double>(raw.back().y - raw.front().y));
    outStraightness = chord / outTotalLen;

    const double step = outTotalLen / static_cast<double>(kShapeSampleCount - 1);
    out[0] = {static_cast<double>(raw.front().x), static_cast<double>(raw.front().y)};
    size_t outIdx = 1;
    double accum = 0.0;
    ShapePt prev = out[0];

    for (size_t i = 1; i < raw.size() && outIdx < kShapeSampleCount; ++i) {
        ShapePt curr{static_cast<double>(raw[i].x), static_cast<double>(raw[i].y)};
        double segLen = shapePtDist(prev, curr);
        while (segLen > 1e-9 && accum + segLen >= step && outIdx < kShapeSampleCount) {
            const double remain = step - accum;
            const double t = remain / segLen;
            ShapePt interp{
                prev.x + (curr.x - prev.x) * t,
                prev.y + (curr.y - prev.y) * t
            };
            out[outIdx++] = interp;
            prev = interp;
            segLen = shapePtDist(prev, curr);
            accum = 0.0;
        }
        accum += segLen;
        prev = curr;
    }
    while (outIdx < kShapeSampleCount) {
        out[outIdx++] = {static_cast<double>(raw.back().x), static_cast<double>(raw.back().y)};
    }

    double cx = 0.0;
    double cy = 0.0;
    for (const auto& p : out) {
        cx += p.x;
        cy += p.y;
    }
    cx /= static_cast<double>(kShapeSampleCount);
    cy /= static_cast<double>(kShapeSampleCount);

    double sqSum = 0.0;
    for (auto& p : out) {
        p.x -= cx;
        p.y -= cy;
        sqSum += p.x * p.x + p.y * p.y;
    }
    const double rms = std::sqrt(sqSum / static_cast<double>(kShapeSampleCount));
    if (rms < 1e-4) return false;

    for (auto& p : out) {
        p.x /= rms;
        p.y /= rms;
    }
    return true;
}

bool resampleAndNormalize(const std::vector<ShapePt>& raw,
                          std::array<ShapePt, kShapeSampleCount>& out) noexcept {
    if (raw.size() < 2) return false;
    const double totalLen = polylineLength(raw);
    if (totalLen < 1e-4) return false;

    const double step = totalLen / static_cast<double>(kShapeSampleCount - 1);
    out[0] = raw.front();
    size_t outIdx = 1;
    double accum = 0.0;
    ShapePt prev = raw[0];

    for (size_t i = 1; i < raw.size() && outIdx < kShapeSampleCount; ++i) {
        ShapePt curr = raw[i];
        double segLen = shapePtDist(prev, curr);
        while (segLen > 1e-9 && accum + segLen >= step && outIdx < kShapeSampleCount) {
            const double remain = step - accum;
            const double t = remain / segLen;
            ShapePt interp{
                prev.x + (curr.x - prev.x) * t,
                prev.y + (curr.y - prev.y) * t
            };
            out[outIdx++] = interp;
            prev = interp;
            segLen = shapePtDist(prev, curr);
            accum = 0.0;
        }
        accum += segLen;
        prev = curr;
    }
    while (outIdx < kShapeSampleCount) {
        out[outIdx++] = raw.back();
    }

    double cx = 0.0;
    double cy = 0.0;
    for (const auto& p : out) {
        cx += p.x;
        cy += p.y;
    }
    cx /= static_cast<double>(kShapeSampleCount);
    cy /= static_cast<double>(kShapeSampleCount);

    double sqSum = 0.0;
    for (auto& p : out) {
        p.x -= cx;
        p.y -= cy;
        sqSum += p.x * p.x + p.y * p.y;
    }
    const double rms = std::sqrt(sqSum / static_cast<double>(kShapeSampleCount));
    if (rms < 1e-4) return false;

    for (auto& p : out) {
        p.x /= rms;
        p.y /= rms;
    }
    return true;
}

ShapePt directionUnitVectorScreen(Direction d) noexcept {
    constexpr double kInvSqrt2 = 0.7071067811865475244;
    switch (d) {
        case Direction::Right:     return { 1.0,  0.0};
        case Direction::Left:      return {-1.0,  0.0};
        case Direction::Up:        return { 0.0, -1.0};
        case Direction::Down:      return { 0.0,  1.0};
        case Direction::UpRight:   return { kInvSqrt2, -kInvSqrt2};
        case Direction::UpLeft:    return {-kInvSqrt2, -kInvSqrt2};
        case Direction::DownRight: return { kInvSqrt2,  kInvSqrt2};
        case Direction::DownLeft:  return {-kInvSqrt2,  kInvSqrt2};
        default:                   return { 0.0,  0.0};
    }
}

std::vector<ShapePt> chaikinSmooth(std::vector<ShapePt> pts, int iterations) {
    for (int iter = 0; iter < iterations && pts.size() >= 3; ++iter) {
        std::vector<ShapePt> next;
        next.reserve(pts.size() * 2);
        next.push_back(pts.front());
        for (size_t i = 0; i + 1 < pts.size(); ++i) {
            const auto& p0 = pts[i];
            const auto& p1 = pts[i + 1];
            next.push_back({0.75 * p0.x + 0.25 * p1.x, 0.75 * p0.y + 0.25 * p1.y});
            next.push_back({0.25 * p0.x + 0.75 * p1.x, 0.25 * p0.y + 0.75 * p1.y});
        }
        next.push_back(pts.back());
        pts = std::move(next);
    }
    return pts;
}

double scoreNormalizedShapes(const std::array<ShapePt, kShapeSampleCount>& u,
                             const std::array<ShapePt, kShapeSampleCount>& t) noexcept {
    double distSum = 0.0;
    double maxDist = 0.0;
    for (size_t i = 0; i < kShapeSampleCount; ++i) {
        const double d = shapePtDist(u[i], t[i]);
        distSum += d;
        if (d > maxDist) maxDist = d;
    }
    const double meanDist = distSum / static_cast<double>(kShapeSampleCount);
    const double posScore = (std::clamp)(1.0 - meanDist / 1.45, 0.0, 1.0);

    double cosSum = 0.0;
    int validTangents = 0;
    double tailCosSum = 0.0;
    int tailTangents = 0;
    const size_t tailStart = (kShapeSampleCount * 2) / 3;
    for (size_t i = 0; i + 1 < kShapeSampleCount; ++i) {
        const double ux = u[i + 1].x - u[i].x;
        const double uy = u[i + 1].y - u[i].y;
        const double tx = t[i + 1].x - t[i].x;
        const double ty = t[i + 1].y - t[i].y;
        const double uLen = std::hypot(ux, uy);
        const double tLen = std::hypot(tx, ty);
        if (uLen > 1e-6 && tLen > 1e-6) {
            const double c = (ux * tx + uy * ty) / (uLen * tLen);
            cosSum += c;
            ++validTangents;
            if (i >= tailStart) {
                tailCosSum += c;
                ++tailTangents;
            }
        }
    }
    const double avgCos = validTangents > 0 ? (cosSum / static_cast<double>(validTangents)) : 0.0;
    const double dirScore = (std::clamp)(avgCos, 0.0, 1.0);

    // 端头方向一致性（前 1/6 起笔矢量 + 后 1/6 收笔矢量）：防止 180° 反 C 圆弧误匹配 90° L 形 R-D
    auto endpointCos = [&](size_t a, size_t b) noexcept -> double {
        const double ux = u[b].x - u[a].x;
        const double uy = u[b].y - u[a].y;
        const double tx = t[b].x - t[a].x;
        const double ty = t[b].y - t[a].y;
        const double uLen = std::hypot(ux, uy);
        const double tLen = std::hypot(tx, ty);
        if (uLen <= 1e-6 || tLen <= 1e-6) return 0.0;
        return (std::clamp)((ux * tx + uy * ty) / (uLen * tLen), 0.0, 1.0);
    };
    const size_t span = 3;
    const double startCos = endpointCos(0, span);
    const double endCos = endpointCos(kShapeSampleCount - 1 - span, kShapeSampleCount - 1);
    const double endpointScore = 0.5 * (startCos + endCos);

    double score = (0.44 * posScore + 0.36 * dirScore + 0.20 * endpointScore) * 100.0;

    // 局部最差偏差与尾段方向一致性护栏：防止前半段贴合 + 后半段大幅偏离/乱画被全轨迹均值掩盖
    if (maxDist > 1.25) {
        const double penalty = (std::clamp)(1.0 - (maxDist - 1.25) * 0.28, 0.55, 1.0);
        score *= penalty;
    }
    if (tailTangents >= 3) {
        const double tailAvgCos = tailCosSum / static_cast<double>(tailTangents);
        if (tailAvgCos < 0.15) {
            const double tailPenalty = (std::clamp)(0.68 + tailAvgCos * 0.80, 0.50, 0.88);
            score *= tailPenalty;
        }
    }
    return score;
}

inline PathTopologyMetrics computePathTopologyMetrics(const std::vector<TrackPoint>& rawPoints,
                                                      double stepMinPx = 10.0,
                                                      double dpiScale = 1.0) noexcept {
    return computeScaleInvariantPathTopology(rawPoints, stepMinPx, dpiScale);
}

double computeTemplateAbsTurnDeg(const std::vector<Direction>& dirs) noexcept {
    if (dirs.size() < 2) return 0.0;
    double total = 0.0;
    for (size_t i = 1; i < dirs.size(); ++i) {
        total += circularDeltaDeg(directionCenterDeg(dirs[i - 1]), directionCenterDeg(dirs[i]));
    }
    return total;
}

bool buildCompiledPrototype(const std::vector<Direction>& dirs,
                            const std::vector<double>& weights,
                            bool allowArcSmooth,
                            CompiledShapePrototype& outProto) noexcept {
    outProto = CompiledShapePrototype{};
    if (dirs.empty()) return false;

    std::vector<ShapePt> poly;
    poly.reserve(dirs.size() + 1);
    poly.push_back({0.0, 0.0});
    for (size_t i = 0; i < dirs.size(); ++i) {
        const double w = (i < weights.size()) ? weights[i] : 1.0;
        const ShapePt v = directionUnitVectorScreen(dirs[i]);
        poly.push_back({poly.back().x + v.x * w, poly.back().y + v.y * w});
    }
    const double templateLen = polylineLength(poly);
    outProto.templateStraightness =
        templateLen > 1e-4 ? (shapePtDist(poly.front(), poly.back()) / templateLen) : 1.0;

    if (!resampleAndNormalize(poly, outProto.normPoly)) return false;
    outProto.hasPoly = true;

    if (allowArcSmooth && dirs.size() >= 2) {
        if (resampleAndNormalize(chaikinSmooth(poly, 3), outProto.normArc)) {
            outProto.hasArc = true;
        }
    }
    return true;
}

CompiledShapeTemplate compileSingleShapeTemplate(const std::string& code,
                                                 const std::string& bareDirection) {
    CompiledShapeTemplate tpl{};
    tpl.code = code;
    tpl.bareDirection = bareDirection;
    const auto dirs = codeToDirections(bareDirection);
    tpl.segmentCount = dirs.size();
    if (dirs.empty()) return tpl;
    tpl.templateAbsTurnDeg = computeTemplateAbsTurnDeg(dirs);

    auto pushProto = [&](const std::vector<double>& weights, bool allowArcSmooth) {
        if (tpl.prototypeCount >= tpl.prototypes.size()) return;
        CompiledShapePrototype proto{};
        if (buildCompiledPrototype(dirs, weights, allowArcSmooth, proto)) {
            tpl.prototypes[tpl.prototypeCount++] = proto;
        }
    };

    std::vector<double> equalWeights(dirs.size(), 1.0);
    pushProto(equalWeights, true);

    // 针对 2 段折线手势：对称覆盖「长起笔+短收笔」与「短起笔+长收笔」折线原型
    if (dirs.size() == 2) {
        pushProto({1.0, 0.45}, false);
        pushProto({0.45, 1.0}, false);
    }
    // 针对 3 段 180° 折返象形手势（如 T 形 L-R-D / R-L-D），追加半回折原型
    if (dirs.size() == 3 &&
        oppositeCardinal(dirs[0]) != Direction::None &&
        dirs[1] == oppositeCardinal(dirs[0]) &&
        dirs[2] != dirs[0] && dirs[2] != dirs[1]) {
        pushProto({1.0, 0.5, 1.0}, false);
    }
    // 针对 4 段正交闭合矩形手势（8 种 CW/CCW 起笔角），追加宽扁/窄高/比例缺口多原型并标记单位框通道
    if (dirs.size() == 4 && isClosedOrthoBoxDirections(dirs[0], dirs[1], dirs[2], dirs[3])) {
        tpl.isClosedOrthoBox = true;
        pushProto({2.4, 1.0, 2.4, 1.0}, false);
        pushProto({1.0, 2.4, 1.0, 2.4}, false);
        pushProto({1.0, 1.0, 1.0, 0.72}, false);
    }
    return tpl;
}

int scoreCompiledTemplate(const std::array<ShapePt, kShapeSampleCount>& normUser,
                          double userStraightness,
                          const CompiledShapeTemplate& tpl,
                          const ScaleInvariantBoxMetrics* unitBox = nullptr) noexcept {
    if (tpl.prototypeCount == 0 || tpl.segmentCount == 0) return 0;
    double bestScore = 0.0;
    for (size_t i = 0; i < tpl.prototypeCount; ++i) {
        const auto& proto = tpl.prototypes[i];
        if (!proto.hasPoly) continue;
        double score = scoreNormalizedShapes(normUser, proto.normPoly);
        if (proto.hasArc) {
            score = (std::max)(score, scoreNormalizedShapes(normUser, proto.normArc));
        }
        // 直线/折弯形态防混淆护栏：禁止弯折弧线误配单段直线，亦禁止笔直单线误配明显拐弯的多段模板
        if (tpl.segmentCount == 1 && userStraightness < 0.72) {
            score *= 0.72;
        } else if (tpl.segmentCount >= 2 && proto.templateStraightness < 0.88 && userStraightness > 0.95) {
            score *= 0.72;
        }
        if (score > bestScore) bestScore = score;
    }

    // 4 边正交闭合方框专用：在确认几何上属于合法二维矩形后，于单位框 [0,1]x[0,1] 空间按该模板自身起笔角与绕向打分，
    // 彻底消除 2:1~5:1 宽扁/窄高矩形的各向异性失分，同时严格区分 CW (R-D-L-U) 与 CCW (D-R-U-L)。
    if (tpl.isClosedOrthoBox && unitBox && unitBox->isValidBox && tpl.prototypeCount > 0) {
        const auto& unitProto = tpl.prototypes[0];
        if (unitProto.hasPoly) {
            double unitScore = scoreNormalizedShapes(unitBox->unitNorm, unitProto.normPoly);
            if (unitProto.hasArc) {
                unitScore = (std::max)(unitScore, scoreNormalizedShapes(unitBox->unitNorm, unitProto.normArc));
            }
            if (unitScore > bestScore) bestScore = unitScore;
        }
    }

    return static_cast<int>((std::clamp)(std::lround(bestScore), 0L, 100L));
}

} // namespace

std::vector<CompiledShapeTemplate> compileGestureShapeTemplates(
    const std::vector<ShapeMatchCandidate>& candidates) {
    std::vector<CompiledShapeTemplate> out;
    out.reserve(candidates.size());
    for (const auto& cand : candidates) {
        if (cand.code.empty() || cand.bareDirection.empty()) continue;
        auto tpl = compileSingleShapeTemplate(cand.code, cand.bareDirection);
        if (tpl.segmentCount >= 2 && tpl.prototypeCount > 0) {
            out.push_back(std::move(tpl));
        }
    }
    return out;
}

int computeGestureShapeSimilarity(const std::vector<TrackPoint>& rawPoints,
                                  const std::string& bareDirectionCode) noexcept {
    if (rawPoints.size() < 2 || bareDirectionCode.empty()) return 0;
    std::array<ShapePt, kShapeSampleCount> normUser{};
    double totalLen = 0.0;
    double userStraightness = 1.0;
    if (!resampleTrackPointsAndNormalize(rawPoints, normUser, totalLen, userStraightness)) return 0;
    if (totalLen < 12.0) return 0;

    const auto tpl = compileSingleShapeTemplate(bareDirectionCode, bareDirectionCode);
    if (tpl.isClosedOrthoBox) {
        const ScaleInvariantBoxMetrics unitBox = analyzeScaleInvariantBox(rawPoints, 14, 1.0);
        return scoreCompiledTemplate(normUser, userStraightness, tpl, &unitBox);
    }
    return scoreCompiledTemplate(normUser, userStraightness, tpl);
}

std::optional<ShapeMatchResult> matchBestCompiledGestureShape(
    const std::vector<TrackPoint>& rawPoints,
    const std::vector<CompiledShapeTemplate>& compiledTemplates,
    int thresholdPercent,
    int minSegmentDistance,
    ShapeMatchDiagnostics* outDiagnostics,
    double dpiScale) noexcept {
    if (outDiagnostics) {
        *outDiagnostics = ShapeMatchDiagnostics{};
    }
    const int threshold = (std::clamp)(thresholdPercent, 50, 100);
    if (threshold >= 100 || rawPoints.size() < 2 || compiledTemplates.empty()) {
        return std::nullopt;
    }

    const double s = clampDpiScale(dpiScale);
    std::array<ShapePt, kShapeSampleCount> normUser{};
    double totalLen = 0.0;
    double userStraightness = 1.0;
    if (!resampleTrackPointsAndNormalize(rawPoints, normUser, totalLen, userStraightness)) {
        return std::nullopt;
    }
    const double minRequiredLen = (std::max)(computeScaledMinSegmentPx(minSegmentDistance, s), 12.0 * s);
    if (totalLen < minRequiredLen) {
        return std::nullopt;
    }

    const PathTopologyMetrics userTopo = computePathTopologyMetrics(rawPoints, 12.0, s);

    bool hasClosedBoxTemplate = false;
    for (const auto& tpl : compiledTemplates) {
        if (tpl.isClosedOrthoBox) {
            hasClosedBoxTemplate = true;
            break;
        }
    }
    const ScaleInvariantBoxMetrics unitBox = hasClosedBoxTemplate
        ? analyzeScaleInvariantBox(rawPoints, minSegmentDistance, s)
        : ScaleInvariantBoxMetrics{};

    int bestScore = -1;
    int secondBestScore = -1;
    const CompiledShapeTemplate* bestTpl = nullptr;
    const CompiledShapeTemplate* secondBestTpl = nullptr;

    for (const auto& tpl : compiledTemplates) {
        // 拓扑保护铁律 1：绝不允许未命中的多段/圆弧轨迹通过形状相似度降维误触单段手势
        if (tpl.segmentCount <= 1 || tpl.prototypeCount == 0) continue;

        // 拓扑保护铁律 2：绝不允许高复杂度/多环乱画轨迹借形状兜底降维错配 2~3 段简单手势
        if (userTopo.totalAbsTurnDeg > tpl.templateAbsTurnDeg + 210.0) {
            continue;
        }
        if (userTopo.significantTurns > tpl.segmentCount + 2) {
            continue;
        }

        const int score = scoreCompiledTemplate(
            normUser, userStraightness, tpl,
            (tpl.isClosedOrthoBox && unitBox.isValidBox) ? &unitBox : nullptr);
        if (score > bestScore) {
            if (bestTpl && tpl.bareDirection != bestTpl->bareDirection) {
                secondBestScore = bestScore;
                secondBestTpl = bestTpl;
            }
            bestScore = score;
            bestTpl = &tpl;
        } else if ((!bestTpl || tpl.bareDirection != bestTpl->bareDirection) && score > secondBestScore) {
            secondBestScore = score;
            secondBestTpl = &tpl;
        }
    }

    if (outDiagnostics) {
        outDiagnostics->top1Code = bestTpl ? bestTpl->code : std::string{};
        outDiagnostics->top1Percent = (std::max)(bestScore, 0);
        outDiagnostics->top2Code = secondBestTpl ? secondBestTpl->code : std::string{};
        outDiagnostics->top2Percent = (std::max)(secondBestScore, 0);
    }

    if (!bestTpl || bestScore < threshold) {
        return std::nullopt;
    }
    // 防擦边歧义：两个不同手势同时紧贴阈值且分差 < 2% 时宁缺毋滥，避免误触
    if (secondBestScore >= threshold &&
        (bestScore - secondBestScore) < 2 &&
        bestScore < threshold + 4) {
        if (outDiagnostics) {
            outDiagnostics->rejectedByAmbiguity = true;
        }
        return std::nullopt;
    }

    return ShapeMatchResult{
        bestTpl->code,
        bestScore,
        secondBestTpl ? secondBestTpl->code : std::string{},
        (std::max)(secondBestScore, 0),
    };
}

std::optional<ShapeMatchResult> matchBestGestureShape(
    const std::vector<TrackPoint>& rawPoints,
    const std::vector<ShapeMatchCandidate>& candidates,
    int thresholdPercent,
    int minSegmentDistance,
    ShapeMatchDiagnostics* outDiagnostics,
    double dpiScale) noexcept {
    if (outDiagnostics) {
        *outDiagnostics = ShapeMatchDiagnostics{};
    }
    const int threshold = (std::clamp)(thresholdPercent, 50, 100);
    if (threshold >= 100 || rawPoints.size() < 2 || candidates.empty()) {
        return std::nullopt;
    }
    const auto compiled = compileGestureShapeTemplates(candidates);
    return matchBestCompiledGestureShape(
        rawPoints, compiled, thresholdPercent, minSegmentDistance, outDiagnostics, dpiScale);
}

std::string collapseShallowDiagonalArc(const std::string& code,
                                       const std::vector<TrackPoint>& pts,
                                       int minSegmentDistance,
                                       double dpiScale = 1.0,
                                       ProfileRecognitionHints hints = {}) noexcept {
    const Direction targetDiag = orthogonalPairToDiagonal(code);
    if (targetDiag == Direction::None || pts.size() < 4) {
        return code;
    }

    const double s = clampDpiScale(dpiScale);
    const auto m = computePathDiagonalMetrics(pts);
    const double minRequiredLen = (std::max)(computeScaledMinSegmentPx(minSegmentDistance, s), 24.0 * s);
    if (!m.valid || m.chord < minRequiredLen || m.totalLen < minRequiredLen) {
        return code;
    }

    // 当用户显式启用了对应斜向（如 DR）时，略放宽浅弧复核容差（仍严格保护 1/4 圆弧 58.5° 与直角 L）
    const double maxErr = hints.hasDiagonal(targetDiag) ? 19.0 : kShallowArcMaxNetAngleErrDeg;
    const double minStraight = hints.hasDiagonal(targetDiag) ? 0.935 : kShallowArcMinStraightness;
    const double maxSagitta = hints.hasDiagonal(targetDiag) ? 0.145 : kShallowArcMaxSagittaRatio;
    const double maxEndTurn = hints.hasDiagonal(targetDiag) ? 45.0 : kShallowArcMaxEndTurnDeg;

    const double netAngleErr = circularDeltaDeg(m.netAngleDeg, directionCenterDeg(targetDiag));
    if (netAngleErr > maxErr ||
        m.straightness < minStraight ||
        m.sagittaRatio > maxSagitta ||
        m.endTurnDeg > maxEndTurn) {
        return code;
    }

    return directionToCode(targetDiag);
}

std::string refineCodeWithPath(const std::string& code,
                               const std::vector<TrackPoint>& pts,
                               int minSegmentDistance,
                               double dpiScale,
                               ProfileRecognitionHints hints) noexcept {
    if (code.empty() || pts.size() < 3) {
        return code;
    }
    if (orthogonalPairToDiagonal(code) != Direction::None) {
        return collapseShallowDiagonalArc(code, pts, minSegmentDistance, dpiScale, hints);
    }
    if (code.find('-') != std::string::npos) {
        return code;
    }
    if (code != "U" && code != "D" && code != "L" && code != "R") {
        return code;
    }

    const double s = clampDpiScale(dpiScale);
    const int minSeg = static_cast<int>(std::lround(computeScaledMinSegmentPx(minSegmentDistance, s)));
    const int turnSeg = (std::min)(minSeg, static_cast<int>(std::lround(kMaxTurnSegmentDistancePx * s)));
    // 兼顾高速短拐角灵敏度与用户显式拉大 minSegmentDistance 防误触的意图
    const int userTurnFloor = (minSegmentDistance > 32)
        ? static_cast<int>(std::lround(minSeg * 0.55))
        : (turnSeg + static_cast<int>(std::lround(4.0 * s)));
    const int n = static_cast<int>(pts.size());
    const int sx = pts.front().x;
    const int sy = pts.front().y;
    const int ex = pts.back().x;
    const int ey = pts.back().y;

    struct TurnCandidate {
        int score = -1;
        int secondOrtho = 0;
    };
    TurnCandidate best;

    // 单纯倾斜的直线不应被“补全”为组合手势。真正的 L 形必须同时满足：
    // 1. 第一段已经走够；2. 第二段清晰达到拐弯阈值；3. 第二段由正交轴主导。
    // 当活跃 Profile 启用斜向手势时，收紧第二段正交纯度至 ~21.8°（与均衡 8 方向扇区对齐）且要求跨过 minSeg，
    // 彻底杜绝 D:186(284°)+斜尾:41(335°) 被安全网误升格为 D-R。
    const bool strictDiag = hints.hasAnyDiagonal();
    auto considerTurn = [minSeg, turnSeg, userTurnFloor, strictDiag, &best](
                            int firstPrimary, int firstOrtho,
                            int secondPrimary, int secondOrtho) noexcept {
        if (firstPrimary < (std::max)(turnSeg * 2, minSeg)) return;
        const int secondLength = std::abs(secondOrtho);
        const int baseFloor = strictDiag ? (std::max)(userTurnFloor, minSeg) : userTurnFloor;
        const int requiredLength = (std::max)(baseFloor, firstPrimary * 16 / 100);
        if (secondLength < requiredLength) return;

        // 第一段可以自然倾斜，但不能本来就是一条明显对角线。
        if (std::abs(firstOrtho) * 2 > firstPrimary) return;
        // 第二段必须真正转向正交轴，而不是沿原斜率或 25°+ 对角尾漂移。
        if (strictDiag) {
            if (secondLength * 2 < std::abs(secondPrimary) * 5) return;
        } else {
            if (secondLength * 4 < std::abs(secondPrimary) * 5) return;
        }

        const int score = firstPrimary + secondLength -
            std::abs(firstOrtho) - std::abs(secondPrimary);
        if (score > best.score) best = {score, secondOrtho};
    };

    if (code == "D" || code == "U") {
        for (int i = 1; i < n - 1; ++i) {
            const int firstPrimary = (code == "D") ? (pts[i].y - sy) : (sy - pts[i].y);
            const int firstOrtho = pts[i].x - sx;
            const int secondPrimary = (code == "D") ? (ey - pts[i].y) : (pts[i].y - ey);
            const int secondOrtho = ex - pts[i].x;
            considerTurn(firstPrimary, firstOrtho, secondPrimary, secondOrtho);
        }
        if (best.score >= 0) {
            return (best.secondOrtho >= 0) ? (code + std::string("-R"))
                                           : (code + std::string("-L"));
        }
    } else {
        for (int i = 1; i < n - 1; ++i) {
            const int firstPrimary = (code == "R") ? (pts[i].x - sx) : (sx - pts[i].x);
            const int firstOrtho = pts[i].y - sy;
            const int secondPrimary = (code == "R") ? (ex - pts[i].x) : (pts[i].x - ex);
            const int secondOrtho = ey - pts[i].y;
            considerTurn(firstPrimary, firstOrtho, secondPrimary, secondOrtho);
        }
        if (best.score >= 0) {
            return (best.secondOrtho >= 0) ? (code + std::string("-D"))
                                           : (code + std::string("-U"));
        }
    }
    return code;
}

double GestureRecognizer::effectiveDpiScale() const noexcept {
    return clampDpiScale(m_config.dpiScale);
}

double GestureRecognizer::scaledMinSegmentDistancePx() const noexcept {
    return computeScaledMinSegmentPx(m_config.minSegmentDistance, m_config.dpiScale);
}

bool GestureRecognizer::isAdvancing(Direction dir, const TrackPoint& peak, const TrackPoint& current) const noexcept {
    const double dist = calculateDistance(peak.x, peak.y, current.x, current.y);
    if (dist <= 0.5) return true;
    double angle = calculateAngle(peak.x, peak.y, current.x, current.y);
    if (angle < 0.0) angle += 2.0 * kPi;
    const double deg = angle * 180.0 / kPi;
    // 启用斜向手势时收缩推进锥（正交 ~29.25° / 对角 ~28.8°），防止正交段无限吞噬 33°~34° 对角线；
    // 未启用斜向时保持原有宽容推进锥（34.875° / 31.5°），保障纯 4 方向用户零退化。
    double cone = 31.5;
    if (m_config.profileHints.hasAnyDiagonal()) {
        cone = isDiagonalDirection(dir)
            ? (std::clamp)(m_config.angleToleranceDeg * 1.28, 25.0, 30.0)
            : (std::clamp)(m_config.angleToleranceDeg * 1.30, 26.0, 31.0);
    } else {
        cone = isDiagonalDirection(dir)
            ? (std::clamp)(m_config.angleToleranceDeg * 1.40, 27.0, 33.0)
            : (std::clamp)(m_config.angleToleranceDeg * 1.55, 30.0, 36.0);
    }
    return circularDeltaDeg(deg, directionCenterDeg(dir)) <= cone;
}

GestureRecognizer::GestureRecognizer(const RecognizerConfig& config)
    : m_config(config) {
    m_points.reserve(kMaxPoints);
    m_directions.reserve(16);
    m_segmentLengths.reserve(16);
    m_segmentDeltas.reserve(16);
    m_cachedEval.directions.reserve(16);
    m_cachedEval.simplifiedSegments.reserve(16);
}

void GestureRecognizer::reset() {
    m_points.clear();
    m_directions.clear();
    m_segmentLengths.clear();
    m_segmentDeltas.clear();
    m_currentDirection = Direction::None;
    m_hasSegmentStart = false;
    m_exceededMaxComplexity = false;
    m_dynamicSampleScale = 1.0;
    m_hasBounds = false;
    m_boundsMinX = 0;
    m_boundsMaxX = 0;
    m_boundsMinY = 0;
    m_boundsMaxY = 0;
    m_segmentStart = {0, 0};
    m_peakPoint = {0, 0};
    m_dirsDirty = true;
    m_hasCachedEval = false;
    m_cachedEval.code.clear();
    m_cachedEval.directions.clear();
    m_cachedEval.simplifiedSegments.clear();
    m_cachedEval.refinedByPath = false;
    m_cachedPackedDirections = 0;
    m_lastPeakPoint = {0, 0};
    m_lastEndPoint = {0, 0};
}

void GestureRecognizer::updateProfileHints(ProfileRecognitionHints hints) {
    if (m_config.profileHints == hints) {
        return;
    }
    m_config.profileHints = hints;
    if (m_points.empty()) {
        m_dirsDirty = true;
        m_hasCachedEval = false;
        return;
    }
    const bool wasExceeded = m_exceededMaxComplexity;
    const bool hadBounds = m_hasBounds;
    const int savedMinX = m_boundsMinX;
    const int savedMaxX = m_boundsMaxX;
    const int savedMinY = m_boundsMinY;
    const int savedMaxY = m_boundsMaxY;
    std::vector<TrackPoint> savedPoints;
    savedPoints.swap(m_points);
    m_points.reserve(kMaxPoints);
    reset();
    for (const auto& pt : savedPoints) {
        addPoint(pt.x, pt.y);
    }
    if (hadBounds) {
        if (!m_hasBounds) {
            m_hasBounds = true;
            m_boundsMinX = savedMinX;
            m_boundsMaxX = savedMaxX;
            m_boundsMinY = savedMinY;
            m_boundsMaxY = savedMaxY;
        } else {
            m_boundsMinX = (std::min)(m_boundsMinX, savedMinX);
            m_boundsMaxX = (std::max)(m_boundsMaxX, savedMaxX);
            m_boundsMinY = (std::min)(m_boundsMinY, savedMinY);
            m_boundsMaxY = (std::max)(m_boundsMaxY, savedMaxY);
        }
    }
    if (wasExceeded) {
        m_exceededMaxComplexity = true;
    }
}

void GestureRecognizer::compactPointsInPlace() noexcept {
    if (m_points.size() < 4) return;
    size_t idxMinX = 0;
    size_t idxMaxX = 0;
    size_t idxMinY = 0;
    size_t idxMaxY = 0;
    for (size_t i = 1; i < m_points.size(); ++i) {
        if (m_points[i].x < m_points[idxMinX].x) idxMinX = i;
        if (m_points[i].x > m_points[idxMaxX].x) idxMaxX = i;
        if (m_points[i].y < m_points[idxMinY].y) idxMinY = i;
        if (m_points[i].y > m_points[idxMaxY].y) idxMaxY = i;
    }
    const size_t lastIdx = m_points.size() - 1;
    size_t write = 0;
    for (size_t i = 0; i < m_points.size(); ++i) {
        if ((i & 1u) == 0u || i == lastIdx ||
            i == idxMinX || i == idxMaxX || i == idxMinY || i == idxMaxY) {
            m_points[write++] = m_points[i];
        }
    }
    m_points.resize(write);
    m_dynamicSampleScale = (std::min)(m_dynamicSampleScale * 2.0, 8.0);
}

void GestureRecognizer::addPoint(int x, int y) {
    // 无论是否被采样过滤或在线降采样，始终更新精确物理屏幕包围盒（保证画框即截图 1px 精度）
    if (!m_hasBounds) {
        m_hasBounds = true;
        m_boundsMinX = m_boundsMaxX = x;
        m_boundsMinY = m_boundsMaxY = y;
    } else {
        m_boundsMinX = (std::min)(m_boundsMinX, x);
        m_boundsMaxX = (std::max)(m_boundsMaxX, x);
        m_boundsMinY = (std::min)(m_boundsMinY, y);
        m_boundsMaxY = (std::max)(m_boundsMaxY, y);
    }

    const double s = effectiveDpiScale();
    const double baseSampleDist = (std::max)(static_cast<double>(m_config.samplingInterval) * s, 1.0);
    const double minSampleDist = baseSampleDist * m_dynamicSampleScale;

    // 采样过滤: 与上一个点距离太近则跳过 (96DPI 下默认 2px，高分屏按 DPI 归一化，超长高回报率流自适应步进)
    if (!m_points.empty()) {
        const double dist = calculateDistance(m_points.back().x, m_points.back().y, x, y);
        if (dist < minSampleDist) {
            return;
        }
    }

    if (m_points.size() >= kMaxPoints) {
        // 原地保极值 2x 降采样：严禁因 1000Hz 高回报率或跨屏大画框触及 4096 点而截断尾边或错判复杂度超限
        compactPointsInPlace();
    }
    m_points.push_back({x, y});

    // 初始化段起点
    if (!m_hasSegmentStart) {
        m_segmentStart = {x, y};
        m_peakPoint = {x, y};
        m_hasSegmentStart = true;
        m_dirsDirty = true;
        return;
    }

    // 实时处理方向段
    processPoints();
}

void GestureRecognizer::processPoints() {
    if (m_points.size() < 2 || !m_hasSegmentStart) return;

    const double s = effectiveDpiScale();
    const double minSegPx = scaledMinSegmentDistancePx();
    const double maxTurnPx = static_cast<double>(kMaxTurnSegmentDistancePx) * s;

    const auto& current = m_points.back();
    const double distFromPeak = calculateDistance(
        m_peakPoint.x, m_peakPoint.y, current.x, current.y);
    const double deadzone =
        (std::max)(static_cast<double>((std::max)(m_config.samplingInterval, 2)) * 2.0 * s, 4.0);

    // 阶段 1: 尚未确定初始方向段
    if (m_currentDirection == Direction::None) {
        const double dist = calculateDistance(m_segmentStart.x, m_segmentStart.y, current.x, current.y);
        if (dist < minSegPx) return;

        const double angle = calculateAngle(m_segmentStart.x, m_segmentStart.y, current.x, current.y);
        const Direction dir = angleToDirection(angle);
        if (dir != Direction::None) {
            m_currentDirection = dir;
            m_peakPoint = current;
            m_dirsDirty = true;
        }
        return;
    }

    // 微步不更新拐点：否则 2dp 采样会把峰值顺着圆角爬进第二段，L 形被锁成单段。
    if (distFromPeak < deadzone) {
        return;
    }

    // 阶段 2: 已有当前方向，判断是否沿当前方向继续推进
    if (isAdvancing(m_currentDirection, m_peakPoint, current)) {
        m_peakPoint = current;
        return;
    }

    // 阶段 3: 偏折拐弯检测 (从最远拐点计算偏折矢量，按 DPI 归一化)
    const double baseTurnMinDist = (std::min)(minSegPx, maxTurnPx);
    if (distFromPeak >= baseTurnMinDist) {
        const double turnAngle = calculateAngle(m_peakPoint.x, m_peakPoint.y, current.x, current.y);
        const Direction turnDir = angleToDirection(turnAngle);

        if (turnDir != Direction::None && turnDir != m_currentDirection) {
            const double requiredTurnDist = isAdjacent45Deg(m_currentDirection, turnDir)
                ? (std::max)(minSegPx, maxTurnPx)
                : baseTurnMinDist;
            if (distFromPeak < requiredTurnDist) {
                return;
            }
            const size_t maxDirs = static_cast<size_t>((std::max)(m_config.maxDirections, 1));
            // 原始段缓冲放宽至 4x（最低 48 段），避免大尺寸手绘方框因 4 个圆角过渡与长边微抖提前触及 maxDirections 被误杀；
            // 真正的 maxDirections 上限契约在 isScribbleCanceled() 中基于化简后的有效方向段数严格裁决。
            const size_t rawDirCap = (std::max)(maxDirs * 4, size_t(48));
            if (m_directions.size() + 1 < rawDirCap) {
                const double len = calculateDistance(
                    m_segmentStart.x, m_segmentStart.y, m_peakPoint.x, m_peakPoint.y);
                m_directions.push_back(m_currentDirection);
                m_segmentLengths.push_back((std::max)(len, 1.0));
                m_segmentDeltas.push_back({m_peakPoint.x - m_segmentStart.x, m_peakPoint.y - m_segmentStart.y});
                m_segmentStart = m_peakPoint;
                m_currentDirection = turnDir;
                m_peakPoint = current;
                m_dirsDirty = true;
            } else {
                // 极端原始段溢出立即标记为超限无效，杜绝恶意/失控无限堆叠
                m_exceededMaxComplexity = true;
            }
        }
    }
}

std::vector<Direction> GestureRecognizer::simplifyDirections(const std::vector<Direction>& raw) {
    std::vector<DirectionSegment> segs;
    segs.reserve(raw.size());
    for (auto d : raw) segs.push_back({d, 1.0});
    return simplifySegments(std::move(segs));
}

namespace {

std::vector<DirectionSegment> segmentsFrom(const std::vector<Direction>& dirs,
                                           const std::vector<double>& lengths,
                                           const std::vector<TrackPoint>& deltas,
                                           Direction currentDir,
                                           double currentLen,
                                           TrackPoint currentDelta) {
    std::vector<DirectionSegment> segs;
    segs.reserve(dirs.size() + 1);
    for (size_t i = 0; i < dirs.size(); ++i) {
        const TrackPoint delta = (i < deltas.size()) ? deltas[i] : TrackPoint{0, 0};
        segs.push_back({
            dirs[i],
            i < lengths.size() ? lengths[i] : 1.0,
            static_cast<double>(delta.x),
            static_cast<double>(delta.y),
        });
    }
    if (currentDir != Direction::None && (segs.empty() || segs.back().dir != currentDir)) {
        segs.push_back({
            currentDir,
            (std::max)(currentLen, 1.0),
            static_cast<double>(currentDelta.x),
            static_cast<double>(currentDelta.y),
        });
    }
    return segs;
}

std::vector<RecognizedSegmentInfo> toSegmentDiagnostics(const std::vector<DirectionSegment>& segs) {
    std::vector<RecognizedSegmentInfo> out;
    out.reserve(segs.size());
    for (const auto& s : segs) {
        double angleDeg = directionCenterDeg(s.dir);
        if (std::hypot(s.dx, s.dy) >= 1.0) {
            double rad = std::atan2(-s.dy, s.dx);
            if (rad < 0.0) rad += 2.0 * kPi;
            angleDeg = rad * 180.0 / kPi;
        }
        out.push_back(RecognizedSegmentInfo{s.dir, s.length, angleDeg});
    }
    return out;
}

/// 当 refineCodeWithPath 对路径做了升级/收敛后，同步重建简化段元数据以消除诊断与下游裁噪脱节
std::vector<RecognizedSegmentInfo> rebuildDiagnosticsForRefinedCode(
    const std::vector<Direction>& refinedDirs,
    const std::vector<TrackPoint>& pts,
    const std::vector<DirectionSegment>& originalSimplified) {
    if (refinedDirs.size() == 1) {
        double totalLen = 0.0;
        for (const auto& seg : originalSimplified) totalLen += seg.length;
        double angleDeg = directionCenterDeg(refinedDirs[0]);
        if (pts.size() >= 2) {
            const double dx = static_cast<double>(pts.back().x - pts.front().x);
            const double dy = static_cast<double>(pts.back().y - pts.front().y);
            if (std::hypot(dx, dy) >= 1.0) {
                angleDeg = segmentVectorAngleDeg(dx, dy);
                if (totalLen < 1.0) totalLen = std::hypot(dx, dy);
            }
        }
        return {RecognizedSegmentInfo{refinedDirs[0], (std::max)(totalLen, 1.0), angleDeg}};
    }
    if (refinedDirs.size() == 2 && pts.size() >= 3) {
        // 按到起止弦最大投影估算拐点，为两段分别填充真实段长与方向角
        const double sx = static_cast<double>(pts.front().x);
        const double sy = static_cast<double>(pts.front().y);
        const double ex = static_cast<double>(pts.back().x);
        const double ey = static_cast<double>(pts.back().y);
        const double abx = ex - sx;
        const double aby = ey - sy;
        const double abLen = std::hypot(abx, aby);
        size_t cornerIdx = pts.size() / 2;
        double bestDist = -1.0;
        for (size_t i = 1; i + 1 < pts.size(); ++i) {
            const double px = static_cast<double>(pts[i].x) - sx;
            const double py = static_cast<double>(pts[i].y) - sy;
            const double d = (abLen > 1e-6) ? (std::fabs(px * aby - py * abx) / abLen) : std::hypot(px, py);
            if (d > bestDist) {
                bestDist = d;
                cornerIdx = i;
            }
        }
        const double dx1 = static_cast<double>(pts[cornerIdx].x - pts.front().x);
        const double dy1 = static_cast<double>(pts[cornerIdx].y - pts.front().y);
        const double dx2 = static_cast<double>(pts.back().x - pts[cornerIdx].x);
        const double dy2 = static_cast<double>(pts.back().y - pts[cornerIdx].y);
        const double l1 = (std::max)(std::hypot(dx1, dy1), 1.0);
        const double l2 = (std::max)(std::hypot(dx2, dy2), 1.0);
        return {
            RecognizedSegmentInfo{refinedDirs[0], l1, l1 > 1.0 ? segmentVectorAngleDeg(dx1, dy1) : directionCenterDeg(refinedDirs[0])},
            RecognizedSegmentInfo{refinedDirs[1], l2, l2 > 1.0 ? segmentVectorAngleDeg(dx2, dy2) : directionCenterDeg(refinedDirs[1])},
        };
    }
    std::vector<RecognizedSegmentInfo> fallback;
    fallback.reserve(refinedDirs.size());
    for (Direction d : refinedDirs) {
        fallback.push_back(RecognizedSegmentInfo{d, 1.0, directionCenterDeg(d)});
    }
    return fallback;
}

std::string formatSegmentDiagnosticList(const std::vector<RecognizedSegmentInfo>& segs, bool withAngle) {
    std::string out = "[";
    for (size_t i = 0; i < segs.size(); ++i) {
        if (i > 0) out += ",";
        out += directionToCode(segs[i].dir);
        out += ":";
        out += std::to_string(static_cast<int>(std::lround(segs[i].length)));
        out += "px";
        if (withAngle) {
            out += "(";
            out += std::to_string(static_cast<int>(std::lround(segs[i].angleDeg)));
            out += "deg)";
        }
    }
    out += "]";
    return out;
}

}  // namespace

std::string GestureResult::formatDiagnosticSummary() const {
    std::string summary;
    summary.reserve(160);
    summary += "raw=";
    summary += formatSegmentDiagnosticList(rawSegments, true);
    summary += ", simp=";
    summary += formatSegmentDiagnosticList(simplifiedSegments, false);
    summary += ", bbox=";
    summary += std::to_string(bboxWidth);
    summary += "x";
    summary += std::to_string(bboxHeight);
    summary += ", pathRefined=";
    summary += refinedByPath ? "true" : "false";
    return summary;
}

std::optional<GestureResult> GestureRecognizer::finalize() {
    if (isScribbleCanceled()) {
        const double s = effectiveDpiScale();
        double totalDist = 0.0;
        double bboxDiag = 0.0;
        if (m_points.size() >= 2) {
            int minX = m_points[0].x, maxX = m_points[0].x;
            int minY = m_points[0].y, maxY = m_points[0].y;
            for (size_t i = 1; i < m_points.size(); ++i) {
                totalDist += calculateDistance(m_points[i - 1].x, m_points[i - 1].y, m_points[i].x, m_points[i].y);
                minX = (std::min)(minX, m_points[i].x);
                maxX = (std::max)(maxX, m_points[i].x);
                minY = (std::min)(minY, m_points[i].y);
                maxY = (std::max)(maxY, m_points[i].y);
            }
            bboxDiag = calculateDistance(minX, minY, maxX, maxY);
        }
        const PathTopologyMetrics topo = computePathTopologyMetrics(m_points, 10.0, s);
        LOG_INFO("手势识别: 检测到乱晃/原地反悔操作，已自动取消手势执行");
        LOG_DEBUG("Gesture scribble cancel diag: exceeded={}, enable={}, pts={}, dirs={}, maxDirs={}, dpi={:.2f}, totalDist={:.1f}, bboxDiag={:.1f}, coarse={}, totalTurn={:.1f}, tailLen={:.1f}, tailTurn={:.1f}, tailDiag={:.1f}",
                  m_exceededMaxComplexity, m_config.enableScribbleCancel, m_points.size(),
                  m_directions.size() + (m_currentDirection != Direction::None ? 1u : 0u),
                  m_config.maxDirections, s, totalDist, bboxDiag,
                  topo.coarseCount, topo.totalAbsTurnDeg,
                  topo.tailPathLen, topo.tailAbsTurnDeg, topo.tailBboxDiag);
        return std::nullopt;
    }

    const double s = effectiveDpiScale();
    const double currentLen = calculateDistance(
        m_segmentStart.x, m_segmentStart.y, m_peakPoint.x, m_peakPoint.y);
    const TrackPoint currentDelta{m_peakPoint.x - m_segmentStart.x, m_peakPoint.y - m_segmentStart.y};
    auto rawSegs = segmentsFrom(
        m_directions, m_segmentLengths, m_segmentDeltas, m_currentDirection, currentLen, currentDelta);
    auto simplifiedSegs = simplifySegmentsDetailed(
        rawSegs, &m_points, s, m_config.angleToleranceDeg, m_config.profileHints);
    auto simplified = dirsFromSegments(simplifiedSegs);

    if (simplified.empty()) {
        LOG_TRACE("手势识别: 轨迹太短或无有效方向段, 点数={}", m_points.size());
        return std::nullopt;
    }

    GestureResult result;
    result.rawPoints = m_points;
    result.rawSegments = toSegmentDiagnostics(rawSegs);

    int minX = m_points[0].x, maxX = m_points[0].x;
    int minY = m_points[0].y, maxY = m_points[0].y;
    for (size_t i = 1; i < m_points.size(); ++i) {
        result.totalDistance += calculateDistance(
            m_points[i - 1].x, m_points[i - 1].y,
            m_points[i].x, m_points[i].y
        );
        minX = (std::min)(minX, m_points[i].x);
        maxX = (std::max)(maxX, m_points[i].x);
        minY = (std::min)(minY, m_points[i].y);
        maxY = (std::max)(maxY, m_points[i].y);
    }
    if (m_hasBounds) {
        minX = (std::min)(minX, m_boundsMinX);
        maxX = (std::max)(maxX, m_boundsMaxX);
        minY = (std::min)(minY, m_boundsMinY);
        maxY = (std::max)(maxY, m_boundsMaxY);
    }
    result.screenBounds = RECT{minX, minY, maxX, maxY};
    result.dpiScale = s;
    result.bboxWidth = maxX - minX;
    result.bboxHeight = maxY - minY;

    const std::string rawCode = directionsToCode(simplified);
    result.code = refineCodeWithPath(
        rawCode, m_points, m_config.minSegmentDistance, s, m_config.profileHints);
    result.refinedByPath = (result.code != rawCode);
    if (!result.refinedByPath) {
        result.directions = std::move(simplified);
        result.simplifiedSegments = toSegmentDiagnostics(simplifiedSegs);
    } else {
        result.directions = codeToDirections(result.code);
        result.simplifiedSegments = rebuildDiagnosticsForRefinedCode(
            result.directions, m_points, simplifiedSegs);
    }

    LOG_DEBUG("手势识别完成: code={}, arrows={}, 点数={}, 总距离={:.1f}px",
              result.code, result.toArrowString(), m_points.size(), result.totalDistance);

    return result;
}

const LiveGestureEvaluation& GestureRecognizer::currentEvaluation() const {
    const double s = effectiveDpiScale();
    const double cacheJitterThreshold = 4.0 * s;
    const bool hasPts = !m_points.empty();
    const TrackPoint endPt = hasPts ? m_points.back() : TrackPoint{0, 0};

    // 显式 m_hasCachedEval 取代 -1 哨兵（100% 兼容左/上副屏负坐标），且不再按 m_points.size() 造成 100% 缓存穿透
    if (!m_dirsDirty && m_hasCachedEval) {
        const double peakDelta = calculateDistance(m_lastPeakPoint.x, m_lastPeakPoint.y, m_peakPoint.x, m_peakPoint.y);
        const double endDelta = hasPts
            ? calculateDistance(m_lastEndPoint.x, m_lastEndPoint.y, endPt.x, endPt.y)
            : 0.0;
        if (peakDelta < cacheJitterThreshold && endDelta < cacheJitterThreshold) {
            return m_cachedEval;
        }
    }

    const double currentLen = calculateDistance(
        m_segmentStart.x, m_segmentStart.y, m_peakPoint.x, m_peakPoint.y);
    const TrackPoint currentDelta{m_peakPoint.x - m_segmentStart.x, m_peakPoint.y - m_segmentStart.y};
    auto rawSegs = segmentsFrom(
        m_directions, m_segmentLengths, m_segmentDeltas, m_currentDirection, currentLen, currentDelta);
    auto simplifiedSegs = simplifySegmentsDetailed(
        rawSegs, &m_points, s, m_config.angleToleranceDeg, m_config.profileHints);
    auto simplified = dirsFromSegments(simplifiedSegs);

    std::string rawCode = directionsToCode(simplified);
    std::string finalCode = rawCode;
    bool refined = false;
    if ((simplified.size() == 1 || simplified.size() == 2) && m_points.size() >= 3) {
        finalCode = refineCodeWithPath(
            rawCode, m_points, m_config.minSegmentDistance, s, m_config.profileHints);
        if (finalCode != rawCode) {
            refined = true;
            simplified = codeToDirections(finalCode);
        }
    }

    const DirectionCodeBits newPacked = packDirections(simplified);
    m_cachedPackedDirections = newPacked;
    m_cachedEval.code = std::move(finalCode);
    m_cachedEval.refinedByPath = refined;
    m_cachedEval.simplifiedSegments = refined
        ? rebuildDiagnosticsForRefinedCode(simplified, m_points, simplifiedSegs)
        : toSegmentDiagnostics(simplifiedSegs);
    m_cachedEval.directions = std::move(simplified);

    m_lastPeakPoint = m_peakPoint;
    m_lastEndPoint = endPt;
    m_hasCachedEval = true;
    m_dirsDirty = false;
    return m_cachedEval;
}

const std::vector<Direction>& GestureRecognizer::currentDirections() const {
    return currentEvaluation().directions;
}

DirectionCodeBits GestureRecognizer::currentPackedDirections() const noexcept {
    currentEvaluation();
    return m_cachedPackedDirections;
}

bool GestureRecognizer::isScribbleCanceled() const {
    // 1. 原始段数触及极端保护上限永远强制判无效（无论 enableScribbleCancel 开关与否）
    if (m_exceededMaxComplexity) return true;

    const double s = effectiveDpiScale();
    const size_t maxDirs = static_cast<size_t>((std::max)(m_config.maxDirections, 1));
    const size_t totalDirCount = m_directions.size() +
        ((m_currentDirection != Direction::None &&
          (m_directions.empty() || m_directions.back() != m_currentDirection)) ? 1u : 0u);

    // 2. 严格兑现 maxDirections 契约（无论 enableScribbleCancel 开关与否）：
    //    仅当原始段数已超 maxDirs 时计算化简后段数；大画框圆角/微抖化简后仍 <= maxDirs 则安全放行，
    //    真正超过 maxDirections 的复杂折线立即作废，杜绝静默截断假装合法。
    if (totalDirCount > maxDirs) {
        const double currentLen = calculateDistance(
            m_segmentStart.x, m_segmentStart.y, m_peakPoint.x, m_peakPoint.y);
        const TrackPoint currentDelta{m_peakPoint.x - m_segmentStart.x, m_peakPoint.y - m_segmentStart.y};
        auto rawSegs = segmentsFrom(
            m_directions, m_segmentLengths, m_segmentDeltas, m_currentDirection, currentLen, currentDelta);
        auto simplifiedSegs = simplifySegmentsDetailed(
            std::move(rawSegs), &m_points, s, m_config.angleToleranceDeg, m_config.profileHints);
        if (simplifiedSegs.size() > maxDirs) {
            return true;
        }
    }

    if (!m_config.enableScribbleCancel) return false;
    if (m_points.size() < 6) return false;

    // 3. 计算总移动路程与包围盒大小
    double totalDist = 0.0;
    int minX = m_points[0].x, maxX = m_points[0].x;
    int minY = m_points[0].y, maxY = m_points[0].y;

    for (size_t i = 1; i < m_points.size(); ++i) {
        totalDist += calculateDistance(m_points[i - 1].x, m_points[i - 1].y, m_points[i].x, m_points[i].y);
        minX = (std::min)(minX, m_points[i].x);
        maxX = (std::max)(maxX, m_points[i].x);
        minY = (std::min)(minY, m_points[i].y);
        maxY = (std::max)(maxY, m_points[i].y);
    }

    const double bboxDiag = calculateDistance(minX, minY, maxX, maxY);

    // 4. 检测真实 180° 近似往复反转次数（纳入当前未封口段 m_currentDirection；
    //    仅当中间段与前后段夹角 >= 135° 且对大尺寸轨迹达到 >=3% 对角线幅度时计为有效反向振荡，
    //    彻底停止误杀合法阶梯/W 形手势及大画框长边微抖）
    int reversals = 0;
    const double currentSegLen = calculateDistance(
        m_segmentStart.x, m_segmentStart.y, m_peakPoint.x, m_peakPoint.y);
    auto dirAt = [&](size_t idx) noexcept -> Direction {
        return (idx < m_directions.size()) ? m_directions[idx] : m_currentDirection;
    };
    auto segLenAt = [&](size_t idx) noexcept -> double {
        return (idx < m_segmentLengths.size()) ? m_segmentLengths[idx] : currentSegLen;
    };
    const double minLargeReversalLen = (bboxDiag > 500.0 * s) ? (bboxDiag * 0.03) : 0.0;
    for (size_t i = 2; i < totalDirCount; ++i) {
        const Direction prev = dirAt(i - 2);
        const Direction curr = dirAt(i - 1);
        const Direction next = dirAt(i);
        if (prev == next && prev != curr &&
            segLenAt(i - 1) >= minLargeReversalLen &&
            circularDeltaDeg(directionCenterDeg(prev), directionCenterDeg(curr)) >= 135.0) {
            reversals++;
        }
    }

    // 5. 尺度不变 RDP 螺旋打圈与局部尾段涂抹反悔检测（全距离阈值按 dpiScale / bboxDiag 归一化）
    const PathTopologyMetrics topo = computePathTopologyMetrics(m_points, 10.0, s);

    if (reversals >= 3) return true;
    if (totalDist > 100.0 * s && bboxDiag < 50.0 * s && reversals >= 2) return true;
    if (topo.coarseCount >= 5 && topo.totalAbsTurnDeg >= 600.0) return true;
    if (topo.tailPathLen >= 160.0 * s && topo.tailAbsTurnDeg >= 420.0 &&
        (topo.tailBboxDiag < 1.0 || (topo.tailPathLen / topo.tailBboxDiag) >= 2.8)) {
        return true;
    }

    return false;
}

double GestureRecognizer::calculateAngle(int x1, int y1, int x2, int y2) {
    // atan2 返回 [-π, π]，以正右方为 0，逆时针为正
    // 注意: 屏幕坐标 Y 轴向下，所以 y 取反
    return std::atan2(-(y2 - y1), x2 - x1);
}

Direction GestureRecognizer::angleToDirection(double angleRad) const {
    if (angleRad < 0.0) angleRad += 2.0 * std::numbers::pi;
    const double angleDeg = angleRad * 180.0 / std::numbers::pi;
    return angleDegToDirectionWithHints(angleDeg, m_config.angleToleranceDeg, m_config.profileHints);
}

double GestureRecognizer::calculateDistance(int x1, int y1, int x2, int y2) {
    double dx = static_cast<double>(x2 - x1);
    double dy = static_cast<double>(y2 - y1);
    return std::sqrt(dx * dx + dy * dy);
}

}  // namespace tools3000::gesture

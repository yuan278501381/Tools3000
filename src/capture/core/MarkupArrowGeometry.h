#pragma once
#ifndef TOOLS3000_CAPTURE_MARKUPARROWGEOMETRY_H
#define TOOLS3000_CAPTURE_MARKUPARROWGEOMETRY_H

#include "capture/core/MarkupCurveGeometry.h"

#include <algorithm>
#include <array>
#include <cmath>
#include <vector>

namespace tools3000::capture::arrow_geom {

struct SweepFadeArrowMesh {
    /// 完整闭合多边形轮廓（宽尾平滑收窄至飞翼后掠箭头）
    std::vector<FloatPoint2D> outline;
    /// 中心弧线采样点（供命中检测与包围盒计算）
    std::vector<FloatPoint2D> spine;
    /// 轴向线性透明渐隐起点（尾部 0% alpha）与终点（头部 100% alpha）
    FloatPoint2D fadeStart{0.0f, 0.0f};
    FloatPoint2D fadeEnd{0.0f, 0.0f};
    /// 渐隐达到 100% 不透明的位置比例（[0, 1]）
    float opaqueStopPos = 0.68f;
    bool valid = false;
};

struct CubicRibbonArrowMesh {
    /// 经曲率钳制防自交构造的闭合多边形轮廓（深 V 燕尾尾部 + 饱满 S 弯丝带 + 锐利后掠箭头）
    std::vector<FloatPoint2D> outline;
    /// 三次贝塞尔中轴线采样点（供命中检测与包围盒计算）
    std::vector<FloatPoint2D> spine;
    bool valid = false;
};

struct HollowTaperedArrowMesh {
    /// PixPin / Snipaste 同款空心渐变锥形尖尾箭头 6 顶点闭合轮廓：
    ///   [0] tail      — 起点尾部尖点（宽度为 0）
    ///   [1] leftNeck  — 左侧箭头颈部拐点
    ///   [2] leftWing  — 左侧略微后掠的倒钩翼尖
    ///   [3] tip       — 终点箭头尖端
    ///   [4] rightWing — 右侧略微后掠的倒钩翼尖
    ///   [5] rightNeck — 右侧箭头颈部拐点
    std::array<FloatPoint2D, 6> vertices{};
    float strokeWidth = 2.0f;
    float headLength = 0.0f;
    float wingHalfWidth = 0.0f;
    float neckHalfWidth = 0.0f;
    bool valid = false;
};

/// 构造「空心渐变锥形尖尾箭头 (HollowTapered)」精确 6 顶点闭合轮廓（SSOT，供 Direct2D 预览、离屏导出与单测共用）
/// 视觉规格：
///   - 起点尖尾 (宽度 0) 沿轴线线性渐宽至箭头颈部，再向两侧略微后掠展开锐利倒钩翼交汇于终点尖端；
///   - 随 strokeWidth 比例自适应缩放颈宽与翼展，保证细/中/粗三档均挺拔优雅且内部清晰镂空不塌陷；
///   - 严格防退化：超短拖动/零长度/非有限输入时安全返回 valid = false 且所有顶点均为有限坐标（0 NaN）。
inline HollowTaperedArrowMesh buildHollowTaperedArrowGeometry(FloatPoint2D tail,
                                                              FloatPoint2D tip,
                                                              float strokeWidth) noexcept {
    HollowTaperedArrowMesh mesh{};
    const bool finiteInput =
        std::isfinite(tail.x) && std::isfinite(tail.y) &&
        std::isfinite(tip.x) && std::isfinite(tip.y);
    if (!finiteInput) {
        mesh.vertices.fill(FloatPoint2D{0.0f, 0.0f});
        mesh.valid = false;
        return mesh;
    }

    mesh.vertices.fill(tail);
    const float sw = std::clamp(std::isfinite(strokeWidth) ? strokeWidth : 2.0f, 1.0f, 128.0f);
    mesh.strokeWidth = sw;

    const float dx = tip.x - tail.x;
    const float dy = tip.y - tail.y;
    const float dist = std::hypot(dx, dy);
    if (!std::isfinite(dist) || dist < 1.5f) {
        mesh.valid = false;
        return mesh;
    }

    const float ux = dx / dist;
    const float uy = dy / dist;
    const float nx = -uy;
    const float ny = ux;

    // 随描边粗细比例缩放头部长度、翼展半宽与颈部半宽，确保细(2px)/中(4px)/粗(8px+)三档均内部镂空饱满不塌陷
    const float rawHeadLen = (std::max)(24.0f, sw * 4.8f + 14.0f);
    const float minHeadLen = (std::min)(dist * 0.48f, 10.0f);
    const float maxHeadLen = dist * 0.56f;
    const float headLen = (maxHeadLen > minHeadLen)
        ? std::clamp(rawHeadLen, minHeadLen, maxHeadLen)
        : (dist * 0.52f);

    const float rawWingHalfW = (std::max)(headLen * 0.56f, sw * 2.5f + 6.0f);
    const float wingHalfW = (std::min)(rawWingHalfW, (std::max)(headLen * 0.58f, dist * 0.42f));

    // 颈部半宽留出充裕通透中空（叠加外描边与柔和投影依然清亮镂空），同时显著窄于翼展形成利落倒钩
    const float minNeckHalfW = (std::min)(wingHalfW * 0.46f, sw * 0.85f + 2.0f);
    const float maxNeckHalfW = wingHalfW * 0.52f;
    const float rawNeckHalfW = (std::max)(wingHalfW * 0.44f, sw * 1.35f + 3.2f);
    const float neckHalfW = (maxNeckHalfW > minNeckHalfW)
        ? std::clamp(rawNeckHalfW, minNeckHalfW, maxNeckHalfW)
        : (wingHalfW * 0.44f);

    // 翼尖相对颈部略微后掠（wingBack = headLen, neckBack = 0.78 * headLen），还原 PixPin 经典锐利倒钩轮廓
    const float wingBack = (std::min)(headLen, dist * 0.88f);
    const float neckBack = wingBack * 0.78f;

    const FloatPoint2D neckBase{ tip.x - ux * neckBack, tip.y - uy * neckBack };
    const FloatPoint2D wingBase{ tip.x - ux * wingBack, tip.y - uy * wingBack };

    mesh.vertices[0] = tail;
    mesh.vertices[1] = { neckBase.x + nx * neckHalfW, neckBase.y + ny * neckHalfW };
    mesh.vertices[2] = { wingBase.x + nx * wingHalfW, wingBase.y + ny * wingHalfW };
    mesh.vertices[3] = tip;
    mesh.vertices[4] = { wingBase.x - nx * wingHalfW, wingBase.y - ny * wingHalfW };
    mesh.vertices[5] = { neckBase.x - nx * neckHalfW, neckBase.y - ny * neckHalfW };
    mesh.headLength = headLen;
    mesh.wingHalfWidth = wingHalfW;
    mesh.neckHalfWidth = neckHalfW;
    mesh.valid = true;
    return mesh;
}

/// 锥形尖尾闭合轮廓箭头统一别名（空心锥形 HollowTapered 与实心锥形 SolidTapered 共享 6 顶点 SSOT 轮廓）
using TaperedArrowMesh = HollowTaperedArrowMesh;

/// 构造「实心渐变锥形尖尾箭头 (SolidTapered)」精确 6 顶点闭合轮廓（直接复用 buildHollowTaperedArrowGeometry SSOT）
inline TaperedArrowMesh buildSolidTaperedArrowGeometry(FloatPoint2D tail,
                                                       FloatPoint2D tip,
                                                       float strokeWidth) noexcept {
    return buildHollowTaperedArrowGeometry(tail, tip, strokeWidth);
}

/// 评估点 pt 到 6 顶点闭合轮廓各边的最小距离，并判定 pt 是否位于闭合多边形包络内部
inline float distanceToHollowTaperedOutline(FloatPoint2D pt,
                                            const std::array<FloatPoint2D, 6>& verts,
                                            bool& outInside) noexcept {
    outInside = false;
    float minDistSq = 1e30f;
    bool inside = false;
    for (size_t i = 0; i < verts.size(); ++i) {
        const FloatPoint2D a = verts[i];
        const FloatPoint2D b = verts[(i + 1) % verts.size()];

        // 射线法奇偶判定内部包络
        const bool straddlesY = ((a.y > pt.y) != (b.y > pt.y));
        if (straddlesY) {
            const float denom = b.y - a.y;
            if (std::fabs(denom) > 1e-6f) {
                const float xCross = a.x + (pt.y - a.y) * (b.x - a.x) / denom;
                if (pt.x < xCross) {
                    inside = !inside;
                }
            }
        }

        // 点到线段最短距离平方
        const float vx = b.x - a.x;
        const float vy = b.y - a.y;
        const float lenSq = vx * vx + vy * vy;
        float px = a.x;
        float py = a.y;
        if (lenSq > 1e-6f) {
            const float t = std::clamp(((pt.x - a.x) * vx + (pt.y - a.y) * vy) / lenSq, 0.0f, 1.0f);
            px = a.x + t * vx;
            py = a.y + t * vy;
        }
        const float dx = pt.x - px;
        const float dy = pt.y - py;
        const float dSq = dx * dx + dy * dy;
        if (dSq < minDistSq) {
            minDistSq = dSq;
        }
    }
    outInside = inside;
    return std::sqrt(minDistSq);
}

/// 计算二次贝塞尔弧形渐隐箭头的默认 3 控制点 [P0, Ctrl, P2]（优雅黄金弓弧）
inline std::array<FloatPoint2D, 3> buildDefaultSweepFadeControlPoints(FloatPoint2D p0, FloatPoint2D p2) noexcept {
    const float dx = p2.x - p0.x;
    const float dy = p2.y - p0.y;
    const float dist = std::hypot(dx, dy);
    if (dist < 4.0f) {
        return { p0, {(p0.x + p2.x) * 0.5f, (p0.y + p2.y) * 0.5f}, p2 };
    }
    // 选择向左/向上拱起的优雅法向（屏幕坐标 Y 向下，优先向外侧/左上展开扫掠弧）
    float nx = -dy / dist;
    float ny = dx / dist;
    if (dx >= 0.0f && ny > 0.0f) {
        nx = -nx;
        ny = -ny;
    } else if (dx < 0.0f && ny > 0.0f) {
        nx = -nx;
        ny = -ny;
    }
    const float arch = std::clamp(dist * 0.24f, 12.0f, 76.0f);
    // 曲线在 t=0.5 处的顶点 M 偏离弦中点 arch，因此二次贝塞尔控制点 Ctrl = Mid + 2 * arch * N
    const float midX = (p0.x + p2.x) * 0.5f;
    const float midY = (p0.y + p2.y) * 0.5f;
    const FloatPoint2D ctrl{ midX + nx * (arch * 2.0f), midY + ny * (arch * 2.0f) };
    return { p0, ctrl, p2 };
}

/// 计算三次贝塞尔 S 形丝带燕尾箭头的默认 4 控制点 [P0, C1, C2, P3]（黄金比例 S 弯）
inline std::array<FloatPoint2D, 4> buildDefaultCubicRibbonControlPoints(FloatPoint2D p0, FloatPoint2D p3) noexcept {
    const float dx = p3.x - p0.x;
    const float dy = p3.y - p0.y;
    const float dist = std::hypot(dx, dy);
    if (dist < 4.0f) {
        return {
            p0,
            {p0.x + dx * 0.33f, p0.y + dy * 0.33f},
            {p0.x + dx * 0.67f, p0.y + dy * 0.67f},
            p3
        };
    }
    const float ux = dx / dist;
    const float uy = dy / dist;
    const float nx = -uy;
    const float ny = ux;
    // 黄金 S 弯振幅：与图一第 4 种双柄箭头视觉曲率一致，松手即呈现舒展张力
    const float sway = std::clamp(dist * 0.32f, 18.0f, 96.0f);
    const FloatPoint2D c1{
        p0.x + dx * 0.36f + nx * sway,
        p0.y + dy * 0.36f + ny * sway
    };
    const FloatPoint2D c2{
        p0.x + dx * 0.64f - nx * sway,
        p0.y + dy * 0.64f - ny * sway
    };
    return { p0, c1, c2, p3 };
}

inline FloatPoint2D evalQuadraticBezier(FloatPoint2D p0, FloatPoint2D c, FloatPoint2D p2, float t) noexcept {
    const float u = 1.0f - t;
    return {
        u * u * p0.x + 2.0f * u * t * c.x + t * t * p2.x,
        u * u * p0.y + 2.0f * u * t * c.y + t * t * p2.y
    };
}

inline FloatPoint2D evalCubicBezier(FloatPoint2D p0, FloatPoint2D c1, FloatPoint2D c2, FloatPoint2D p3, float t) noexcept {
    const float u = 1.0f - t;
    const float u2 = u * u;
    const float t2 = t * t;
    return {
        u2 * u * p0.x + 3.0f * u2 * t * c1.x + 3.0f * u * t2 * c2.x + t2 * t * p3.x,
        u2 * u * p0.y + 3.0f * u2 * t * c1.y + 3.0f * u * t2 * c2.y + t2 * t * p3.y
    };
}

inline std::vector<FloatPoint2D> sampleQuadraticBezier(FloatPoint2D p0, FloatPoint2D c, FloatPoint2D p2, int steps = 40) {
    const int n = (std::max)(8, steps);
    std::vector<FloatPoint2D> pts;
    pts.reserve(static_cast<size_t>(n) + 1);
    for (int i = 0; i <= n; ++i) {
        const float t = static_cast<float>(i) / static_cast<float>(n);
        pts.push_back(evalQuadraticBezier(p0, c, p2, t));
    }
    return pts;
}

inline std::vector<FloatPoint2D> sampleCubicBezier(FloatPoint2D p0, FloatPoint2D c1, FloatPoint2D c2, FloatPoint2D p3, int steps = 48) {
    const int n = (std::max)(12, steps);
    std::vector<FloatPoint2D> pts;
    pts.reserve(static_cast<size_t>(n) + 1);
    for (int i = 0; i <= n; ++i) {
        const float t = static_cast<float>(i) / static_cast<float>(n);
        pts.push_back(evalCubicBezier(p0, c1, c2, p3, t));
    }
    return pts;
}

namespace detail {

struct ArcSample {
    FloatPoint2D pos{0.0f, 0.0f};
    FloatPoint2D tan{1.0f, 0.0f};
    FloatPoint2D norm{0.0f, 1.0f};
    float signedCurvature = 0.0f; // 有符号曲率 kappa = d(theta)/ds；正值表示向 norm(+1) 侧弯曲
};

inline void computeArcLengths(const std::vector<FloatPoint2D>& pts, std::vector<float>& cum) {
    cum.assign(pts.size(), 0.0f);
    for (size_t i = 1; i < pts.size(); ++i) {
        cum[i] = cum[i - 1] + std::hypot(pts[i].x - pts[i - 1].x, pts[i].y - pts[i - 1].y);
    }
}

inline FloatPoint2D interpSpine(const std::vector<FloatPoint2D>& pts, const std::vector<float>& cum, float dist) noexcept {
    if (pts.empty()) return {0.0f, 0.0f};
    const float total = cum.empty() ? 0.0f : cum.back();
    if (total <= 1e-5f) return pts.front();
    const float d = std::clamp(dist, 0.0f, total);
    auto it = std::lower_bound(cum.begin(), cum.end(), d);
    if (it == cum.begin()) return pts.front();
    if (it == cum.end()) return pts.back();
    const size_t idx = static_cast<size_t>(it - cum.begin());
    const float seg = cum[idx] - cum[idx - 1];
    const float r = (seg > 1e-5f) ? std::clamp((d - cum[idx - 1]) / seg, 0.0f, 1.0f) : 0.0f;
    return {
        pts[idx - 1].x + (pts[idx].x - pts[idx - 1].x) * r,
        pts[idx - 1].y + (pts[idx].y - pts[idx - 1].y) * r
    };
}

inline ArcSample sampleSpineFrame(const std::vector<FloatPoint2D>& pts, const std::vector<float>& cum, float s) noexcept {
    ArcSample out{};
    const float total = cum.empty() ? 0.0f : cum.back();
    if (pts.size() < 2 || total <= 1e-4f) return out;

    const float ds = (std::min)(3.5f, total * 0.06f);
    const float sc = std::clamp(s, 0.0f, total);
    const float sPrev = (std::max)(0.0f, sc - ds);
    const float sNext = (std::min)(total, sc + ds);
    const FloatPoint2D pPrev = interpSpine(pts, cum, sPrev);
    const FloatPoint2D pCur = interpSpine(pts, cum, sc);
    const FloatPoint2D pNext = interpSpine(pts, cum, sNext);
    out.pos = pCur;

    float tx = pNext.x - pPrev.x;
    float ty = pNext.y - pPrev.y;
    const float tn = std::hypot(tx, ty);
    if (tn > 1e-5f) {
        tx /= tn;
        ty /= tn;
    } else {
        tx = 1.0f;
        ty = 0.0f;
    }
    out.tan = {tx, ty};
    out.norm = {-ty, tx};

    // 通过中心差分估计离散有符号曲率 kappa = cross(t1, t2) / span
    if (sc > ds * 0.5f && sc < total - ds * 0.5f) {
        const float v1x = pCur.x - pPrev.x;
        const float v1y = pCur.y - pPrev.y;
        const float v2x = pNext.x - pCur.x;
        const float v2y = pNext.y - pCur.y;
        const float l1 = std::hypot(v1x, v1y);
        const float l2 = std::hypot(v2x, v2y);
        if (l1 > 1e-4f && l2 > 1e-4f) {
            const float u1x = v1x / l1, u1y = v1y / l1;
            const float u2x = v2x / l2, u2y = v2y / l2;
            const float cross = u1x * u2y - u1y * u2x;
            const float dot = std::clamp(u1x * u2x + u1y * u2y, -1.0f, 1.0f);
            const float dTheta = std::atan2(cross, dot);
            out.signedCurvature = dTheta / (0.5f * (l1 + l2));
        }
    }
    return out;
}

/// 对单侧偏移轨道应用轻量防折返清理（消除急弯内侧偶发微小交叉环）
inline void sanitizeOffsetTrack(std::vector<FloatPoint2D>& track) {
    if (track.size() < 4) return;
    // 若相邻 3 点产生超过 145° 的尖锐倒折（自交特征），将折返点拉向相邻两点的平滑中点
    for (int pass = 0; pass < 2; ++pass) {
        for (size_t i = 1; i + 1 < track.size(); ++i) {
            const float ax = track[i].x - track[i - 1].x;
            const float ay = track[i].y - track[i - 1].y;
            const float bx = track[i + 1].x - track[i].x;
            const float by = track[i + 1].y - track[i].y;
            const float la = std::hypot(ax, ay);
            const float lb = std::hypot(bx, by);
            if (la > 1e-4f && lb > 1e-4f) {
                const float cosAng = (ax * bx + ay * by) / (la * lb);
                if (cosAng < -0.55f) {
                    track[i].x = 0.5f * (track[i - 1].x + track[i + 1].x);
                    track[i].y = 0.5f * (track[i - 1].y + track[i + 1].y);
                }
            }
        }
    }
}

} // namespace detail

/// 构造「弧形渐隐扫掠箭头 (SweepFade)」精确几何轮廓
/// 视觉特征（1:1 对齐图一第 2 种箭头）：
///   - 底部起笔宽阔扇形平滑收束至纤细流线颈部（宽尾 -> 细颈 -> 锐利飞翼箭头）
///   - 沿轴向平滑线性透明渐隐（尾 0% -> 中 65% -> 头部 100%）
inline SweepFadeArrowMesh buildSweepFadeArrowGeometry(FloatPoint2D p0,
                                                      FloatPoint2D ctrl,
                                                      FloatPoint2D p2,
                                                      float thickness) {
    SweepFadeArrowMesh mesh;
    mesh.spine = sampleQuadraticBezier(p0, ctrl, p2, 44);
    std::vector<float> cum;
    detail::computeArcLengths(mesh.spine, cum);
    const float totalLen = cum.empty() ? 0.0f : cum.back();
    if (totalLen < 6.0f) return mesh;

    const float t = (std::max)(2.0f, thickness);
    // 头部尺寸与宽尾扫掠比例
    const float headLen = std::clamp((std::max)(22.0f, t * 5.2f), 14.0f, totalLen * 0.44f);
    const float headWingHalfW = headLen * 0.56f;
    const float neckBackDist = headLen * 0.64f;
    const float shaftEndDist = (std::max)(2.0f, totalLen - neckBackDist);

    // 宽尾渐窄曲线：尾部最宽，顺弧平滑收窄至优雅纤细颈部，形成图一第 2 种的飘逸扫掠剪影
    const float tailHalfW = std::clamp((std::max)(11.0f, t * 2.75f), 8.0f, totalLen * 0.20f);
    const float neckHalfW = std::clamp((std::max)(2.2f, t * 0.62f), 1.8f, headWingHalfW * 0.34f);

    const int steps = 32;
    std::vector<FloatPoint2D> leftTrack;
    std::vector<FloatPoint2D> rightTrack;
    leftTrack.reserve(static_cast<size_t>(steps) + 1);
    rightTrack.reserve(static_cast<size_t>(steps) + 1);

    for (int i = 0; i <= steps; ++i) {
        const float u = static_cast<float>(i) / static_cast<float>(steps);
        const float s = u * shaftEndDist;
        const auto fr = detail::sampleSpineFrame(mesh.spine, cum, s);
        // 缓动收窄函数：前段保持饱满扫掠面，中后段优雅收细汇入箭头颈部
        const float ease = std::pow(u, 0.72f);
        const float baseHalfW = tailHalfW * (1.0f - ease) + neckHalfW * ease;

        // 曲率钳制防自交：向内弯侧的半宽严格受局部曲率半径约束
        float leftW = baseHalfW;
        float rightW = baseHalfW;
        const float kAbs = std::abs(fr.signedCurvature);
        if (kAbs > 1e-4f) {
            const float maxInnerW = 0.82f / kAbs;
            if (fr.signedCurvature > 0.0f) {
                leftW = (std::min)(leftW, maxInnerW);
            } else {
                rightW = (std::min)(rightW, maxInnerW);
            }
        }
        leftTrack.push_back({fr.pos.x + fr.norm.x * leftW, fr.pos.y + fr.norm.y * leftW});
        rightTrack.push_back({fr.pos.x - fr.norm.x * rightW, fr.pos.y - fr.norm.y * rightW});
    }
    detail::sanitizeOffsetTrack(leftTrack);
    detail::sanitizeOffsetTrack(rightTrack);

    // 箭头终点朝向（平滑回看防短段抖动）
    const FloatPoint2D tipPt = mesh.spine.back();
    const auto endRef = detail::sampleSpineFrame(
        mesh.spine, cum, (std::max)(0.0f, totalLen - (std::min)(headLen * 0.55f, totalLen * 0.26f)));
    float endTx = tipPt.x - endRef.pos.x;
    float endTy = tipPt.y - endRef.pos.y;
    const float endTn = std::hypot(endTx, endTy);
    if (endTn > 1e-4f) {
        endTx /= endTn;
        endTy /= endTn;
    } else {
        endTx = endRef.tan.x;
        endTy = endRef.tan.y;
    }
    const FloatPoint2D endNorm{-endTy, endTx};
    const FloatPoint2D wingBase{tipPt.x - endTx * headLen, tipPt.y - endTy * headLen};
    const FloatPoint2D leftWing{wingBase.x + endNorm.x * headWingHalfW, wingBase.y + endNorm.y * headWingHalfW};
    const FloatPoint2D rightWing{wingBase.x - endNorm.x * headWingHalfW, wingBase.y - endNorm.y * headWingHalfW};

    mesh.outline.reserve(leftTrack.size() + rightTrack.size() + 3);
    for (const auto& p : leftTrack) mesh.outline.push_back(p);
    mesh.outline.push_back(leftWing);
    mesh.outline.push_back(tipPt);
    mesh.outline.push_back(rightWing);
    for (size_t i = rightTrack.size(); i-- > 0;) {
        mesh.outline.push_back(rightTrack[i]);
    }

    mesh.fadeStart = mesh.spine.front();
    mesh.fadeEnd = tipPt;
    mesh.opaqueStopPos = 0.66f;
    mesh.valid = (mesh.outline.size() >= 6);
    return mesh;
}

/// 构造「S 形双柄三次贝塞尔丝带燕尾箭头 (CubicRibbon)」精确几何轮廓
/// 视觉特征（1:1 对齐图一第 4 种箭头）：
///   - 深 V 燕尾切口尾部 + 饱满灵动丝带主体（中段略丰满、近颈部微收）+ 锐利后掠刀锋大箭头
///   - 全程曲率钳制防自交，任意急弯回环零尖刺炸裂
inline CubicRibbonArrowMesh buildCubicRibbonArrowGeometry(FloatPoint2D p0,
                                                          FloatPoint2D c1,
                                                          FloatPoint2D c2,
                                                          FloatPoint2D p3,
                                                          float thickness) {
    CubicRibbonArrowMesh mesh;
    mesh.spine = sampleCubicBezier(p0, c1, c2, p3, 56);
    std::vector<float> cum;
    detail::computeArcLengths(mesh.spine, cum);
    const float totalLen = cum.empty() ? 0.0f : cum.back();
    if (totalLen < 6.0f) return mesh;

    const float t = (std::max)(2.0f, thickness);
    const float headLen = std::clamp((std::max)(24.0f, t * 5.6f), 14.0f, totalLen * 0.42f);
    const float headWingHalfW = headLen * 0.56f;
    const float neckBackDist = headLen * 0.66f;
    const float shaftEndDist = (std::max)(2.0f, totalLen - neckBackDist);

    // 丝带宽度分布：尾部宽阔饱满（支持深 V 燕尾）、中段丰润、颈部收束蓄势托出大箭头
    const float tailHalfW = std::clamp((std::max)(10.0f, t * 2.55f), 6.5f, totalLen * 0.16f);
    const float neckHalfW = std::clamp((std::max)(3.6f, t * 1.05f), 2.6f, headWingHalfW * 0.42f);

    const int steps = 40;
    std::vector<FloatPoint2D> leftTrack;
    std::vector<FloatPoint2D> rightTrack;
    leftTrack.reserve(static_cast<size_t>(steps) + 1);
    rightTrack.reserve(static_cast<size_t>(steps) + 1);

    for (int i = 0; i <= steps; ++i) {
        const float u = static_cast<float>(i) / static_cast<float>(steps);
        const float s = u * shaftEndDist;
        const auto fr = detail::sampleSpineFrame(mesh.spine, cum, s);
        // 柔和丝带轮廓：前 40% 维持舒展带身，后 60% 平滑收束至箭头颈部
        const float smoothU = u * u * (3.0f - 2.0f * u);
        const float baseHalfW = tailHalfW * (1.0f - smoothU) + neckHalfW * smoothU;

        float leftW = baseHalfW;
        float rightW = baseHalfW;
        const float kAbs = std::abs(fr.signedCurvature);
        if (kAbs > 1e-4f) {
            const float maxInnerW = 0.80f / kAbs;
            if (fr.signedCurvature > 0.0f) {
                leftW = (std::min)(leftW, maxInnerW);
            } else {
                rightW = (std::min)(rightW, maxInnerW);
            }
        }
        leftTrack.push_back({fr.pos.x + fr.norm.x * leftW, fr.pos.y + fr.norm.y * leftW});
        rightTrack.push_back({fr.pos.x - fr.norm.x * rightW, fr.pos.y - fr.norm.y * rightW});
    }
    detail::sanitizeOffsetTrack(leftTrack);
    detail::sanitizeOffsetTrack(rightTrack);

    // 起点深 V 燕尾切口（紧贴图一第 4 种箭头的标志性燕尾底端）
    const auto startFr = detail::sampleSpineFrame(mesh.spine, cum, 0.0f);
    const float notchDepth = (std::min)(shaftEndDist * 0.24f, (std::max)(6.5f, tailHalfW * 1.25f));
    const FloatPoint2D tailNotchPt{
        startFr.pos.x + startFr.tan.x * notchDepth,
        startFr.pos.y + startFr.tan.y * notchDepth
    };
    // 尾部两角略微向后延展，使燕尾翼尖更舒展挺拔
    const float tailFlare = notchDepth * 0.35f;
    if (!leftTrack.empty() && !rightTrack.empty()) {
        leftTrack.front().x -= startFr.tan.x * tailFlare;
        leftTrack.front().y -= startFr.tan.y * tailFlare;
        rightTrack.front().x -= startFr.tan.x * tailFlare;
        rightTrack.front().y -= startFr.tan.y * tailFlare;
    }

    // 终点锐利刀锋箭头
    const FloatPoint2D tipPt = mesh.spine.back();
    const auto endRef = detail::sampleSpineFrame(
        mesh.spine, cum, (std::max)(0.0f, totalLen - (std::min)(headLen * 0.50f, totalLen * 0.24f)));
    float endTx = tipPt.x - endRef.pos.x;
    float endTy = tipPt.y - endRef.pos.y;
    const float endTn = std::hypot(endTx, endTy);
    if (endTn > 1e-4f) {
        endTx /= endTn;
        endTy /= endTn;
    } else {
        endTx = endRef.tan.x;
        endTy = endRef.tan.y;
    }
    const FloatPoint2D endNorm{-endTy, endTx};
    const FloatPoint2D wingBase{tipPt.x - endTx * headLen, tipPt.y - endTy * headLen};
    const FloatPoint2D leftWing{wingBase.x + endNorm.x * headWingHalfW, wingBase.y + endNorm.y * headWingHalfW};
    const FloatPoint2D rightWing{wingBase.x - endNorm.x * headWingHalfW, wingBase.y - endNorm.y * headWingHalfW};

    mesh.outline.reserve(leftTrack.size() + rightTrack.size() + 4);
    for (const auto& p : leftTrack) mesh.outline.push_back(p);
    mesh.outline.push_back(leftWing);
    mesh.outline.push_back(tipPt);
    mesh.outline.push_back(rightWing);
    for (size_t i = rightTrack.size(); i-- > 0;) {
        mesh.outline.push_back(rightTrack[i]);
    }
    mesh.outline.push_back(tailNotchPt);

    mesh.valid = (mesh.outline.size() >= 7);
    return mesh;
}

} // namespace tools3000::capture::arrow_geom

#endif // TOOLS3000_CAPTURE_MARKUPARROWGEOMETRY_H

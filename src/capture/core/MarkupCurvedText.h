#pragma once
#ifndef TOOLS3000_CAPTURE_MARKUPCURVEDTEXT_H
#define TOOLS3000_CAPTURE_MARKUPCURVEDTEXT_H

#include "capture/core/MarkupDashGeometry.h"

#include <algorithm>
#include <array>
#include <cmath>
#include <vector>

namespace tools3000::capture::curved_text {

using FloatPt = tools3000::capture::FloatPoint2D;

/// 曲线文字等距弧长采样点
struct CurvedPathSample {
    float x = 0.0f;
    float y = 0.0f;
    float tx = 1.0f;        // 单位阅读方向切线 X
    float ty = 0.0f;        // 单位阅读方向切线 Y
    float nx = 0.0f;        // 单位向上法线 X（始终指向文字顶部方向）
    float ny = -1.0f;       // 单位向上法线 Y
    float curvature = 0.0f; // 带符号曲率（向文字顶部内凹时为负值，用于急弯防字顶挤压补偿）
    float s = 0.0f;         // 距起点的弧长（像素）
};

/// 单个字簇沿曲线排布后的几何定位
struct CurvedGlyphPlacement {
    float cx = 0.0f;        // 字簇视觉中心 X（已含法向抬升）
    float cy = 0.0f;        // 字簇视觉中心 Y（已含法向抬升）
    float angleDeg = 0.0f;  // 顺时针旋转角（度，符合 GDI+ RotateTransform）
    float advance = 0.0f;   // 该字簇前进宽（像素）
    float sCenter = 0.0f;   // 对应的弧长中心位置
};

/// 曲线文字等距弧长查找表（SSOT：渲染、命中、预览与单测 100% 共享）
struct CurvedPathLUT {
    std::array<FloatPt, 4> cp{};
    std::vector<FloatPt> points;
    std::vector<float> arcLengths;
    std::vector<FloatPt> tangents;
    std::vector<float> curvatures;
    float totalLength = 0.0f;
    bool reversedForReadability = false; // 若 P3.x < P0.x，文字按反向弧长自左向右排布以防倒立

    bool empty() const noexcept { return points.size() < 2 || totalLength < 1e-3f; }

    /// 按阅读方向弧长 s 采样位置、单位切线、向上法线与带符号曲率（超出 [0, totalLength] 时沿端切线平滑外推）
    CurvedPathSample sample(float s) const noexcept {
        CurvedPathSample out{};
        if (points.empty()) return out;
        if (points.size() == 1 || totalLength < 1e-3f) {
            out.x = points[0].x;
            out.y = points[0].y;
            return out;
        }

        const float effS = reversedForReadability ? (totalLength - s) : s;
        auto finalizeSample = [&](float px, float py, float rawTx, float rawTy, float rawK) {
            float tx = reversedForReadability ? -rawTx : rawTx;
            float ty = reversedForReadability ? -rawTy : rawTy;
            const float tLen = std::hypot(tx, ty);
            if (tLen > 1e-5f) {
                tx /= tLen;
                ty /= tLen;
            } else {
                tx = 1.0f;
                ty = 0.0f;
            }
            out.x = px;
            out.y = py;
            out.tx = tx;
            out.ty = ty;
            // 屏幕坐标系 Y 向下：沿阅读切线 (tx, ty) 左侧（屏幕上方）法向为 (ty, -tx)
            out.nx = ty;
            out.ny = -tx;
            out.curvature = reversedForReadability ? -rawK : rawK;
            out.s = s;
        };

        if (effS <= 0.0f) {
            const float delta = effS; // <= 0
            const float px = points.front().x + tangents.front().x * delta;
            const float py = points.front().y + tangents.front().y * delta;
            finalizeSample(px, py, tangents.front().x, tangents.front().y, curvatures.front());
            return out;
        }
        if (effS >= totalLength) {
            const float delta = effS - totalLength; // >= 0
            const float px = points.back().x + tangents.back().x * delta;
            const float py = points.back().y + tangents.back().y * delta;
            finalizeSample(px, py, tangents.back().x, tangents.back().y, curvatures.back());
            return out;
        }

        auto it = std::lower_bound(arcLengths.begin(), arcLengths.end(), effS);
        size_t idx = static_cast<size_t>(std::distance(arcLengths.begin(), it));
        if (idx == 0) idx = 1;
        if (idx >= arcLengths.size()) idx = arcLengths.size() - 1;

        const float s0 = arcLengths[idx - 1];
        const float s1 = arcLengths[idx];
        const float frac = (s1 > s0 + 1e-5f) ? std::clamp((effS - s0) / (s1 - s0), 0.0f, 1.0f) : 0.0f;

        const float px = points[idx - 1].x + (points[idx].x - points[idx - 1].x) * frac;
        const float py = points[idx - 1].y + (points[idx].y - points[idx - 1].y) * frac;
        const float rawTx = tangents[idx - 1].x + (tangents[idx].x - tangents[idx - 1].x) * frac;
        const float rawTy = tangents[idx - 1].y + (tangents[idx].y - tangents[idx - 1].y) * frac;
        const float rawK = curvatures[idx - 1] + (curvatures[idx] - curvatures[idx - 1]) * frac;
        finalizeSample(px, py, rawTx, rawTy, rawK);
        return out;
    }

    /// 计算点 (qx, qy) 到曲线的最小欧氏距离（用于精准拾取曲线文字与底线）
    float distanceToPoint(float qx, float qy) const noexcept {
        if (points.empty()) return 1e9f;
        if (points.size() == 1) return std::hypot(qx - points[0].x, qy - points[0].y);
        float minDistSq = 1e18f;
        for (size_t i = 1; i < points.size(); ++i) {
            const float ax = points[i - 1].x;
            const float ay = points[i - 1].y;
            const float bx = points[i].x;
            const float by = points[i].y;
            const float abx = bx - ax;
            const float aby = by - ay;
            const float lenSq = abx * abx + aby * aby;
            float t = 0.0f;
            if (lenSq > 1e-6f) {
                t = std::clamp(((qx - ax) * abx + (qy - ay) * aby) / lenSq, 0.0f, 1.0f);
            }
            const float dx = qx - (ax + abx * t);
            const float dy = qy - (ay + aby * t);
            minDistSq = (std::min)(minDistSq, dx * dx + dy * dy);
        }
        return std::sqrt(minDistSq);
    }
};

/// 构造默认 4 点三次贝塞尔曲线文字控制点 [P0, C1, C2, P3]
/// 拖拽起终点较长时生成优美上拱弧线；轻点时以点击点为中心生成 260px 拱形曲线
inline std::array<FloatPt, 4> buildDefaultCurvedTextPoints(FloatPt p0, FloatPt p3, float defaultSpan = 260.0f) noexcept {
    float dx = p3.x - p0.x;
    float dy = p3.y - p0.y;
    float dist = std::hypot(dx, dy);
    if (dist < 28.0f) {
        const float halfW = (std::max)(80.0f, defaultSpan * 0.5f);
        p0 = {p0.x - halfW, p0.y + 18.0f};
        p3 = {p0.x + halfW * 2.0f, p0.y};
        dx = p3.x - p0.x;
        dy = p3.y - p0.y;
        dist = std::hypot(dx, dy);
    }

    // 选定始终指向上方（screen -Y）的单位法向，保证默认拱起方向自然美观
    const float ux = dx / dist;
    const float uy = dy / dist;
    float nx = uy;
    float ny = -ux;
    if (ny > 0.0f || (std::abs(ny) < 1e-3f && nx > 0.0f)) {
        nx = -nx;
        ny = -ny;
    }

    const float arch = std::clamp(dist * 0.24f, 18.0f, 140.0f);
    const FloatPt c1{
        p0.x + dx * 0.30f + nx * arch,
        p0.y + dy * 0.30f + ny * arch
    };
    const FloatPt c2{
        p0.x + dx * 0.70f + nx * arch,
        p0.y + dy * 0.70f + ny * arch
    };
    return {p0, c1, c2, p3};
}

/// 从 4 控制点构建等距弧长查找表（三次贝塞尔高频采样 + 自动防倒立方向判定）
inline CurvedPathLUT buildCurvedPathLUT(const std::array<FloatPt, 4>& cp, int segments = 128) {
    CurvedPathLUT lut;
    lut.cp = cp;
    const int segs = std::clamp(segments, 24, 256);
    lut.points.reserve(static_cast<size_t>(segs) + 1);
    lut.arcLengths.reserve(static_cast<size_t>(segs) + 1);
    lut.tangents.reserve(static_cast<size_t>(segs) + 1);
    lut.curvatures.reserve(static_cast<size_t>(segs) + 1);

    const FloatPt& p0 = cp[0];
    const FloatPt& p1 = cp[1];
    const FloatPt& p2 = cp[2];
    const FloatPt& p3 = cp[3];

    float accS = 0.0f;
    for (int i = 0; i <= segs; ++i) {
        const float t = static_cast<float>(i) / static_cast<float>(segs);
        const float mt = 1.0f - t;
        const float mt2 = mt * mt;
        const float t2 = t * t;

        // B(t)
        const float bx = mt2 * mt * p0.x + 3.0f * mt2 * t * p1.x + 3.0f * mt * t2 * p2.x + t2 * t * p3.x;
        const float by = mt2 * mt * p0.y + 3.0f * mt2 * t * p1.y + 3.0f * mt * t2 * p2.y + t2 * t * p3.y;

        // B'(t)
        const float d1x = 3.0f * mt2 * (p1.x - p0.x) + 6.0f * mt * t * (p2.x - p1.x) + 3.0f * t2 * (p3.x - p2.x);
        const float d1y = 3.0f * mt2 * (p1.y - p0.y) + 6.0f * mt * t * (p2.y - p1.y) + 3.0f * t2 * (p3.y - p2.y);

        // B''(t)
        const float d2x = 6.0f * mt * (p2.x - 2.0f * p1.x + p0.x) + 6.0f * t * (p3.x - 2.0f * p2.x + p1.x);
        const float d2y = 6.0f * mt * (p2.y - 2.0f * p1.y + p0.y) + 6.0f * t * (p3.y - 2.0f * p2.y + p1.y);

        const float speed = std::hypot(d1x, d1y);
        FloatPt tan{1.0f, 0.0f};
        float kappa = 0.0f;
        if (speed > 1e-4f) {
            tan = {d1x / speed, d1y / speed};
            kappa = (d1x * d2y - d1y * d2x) / (speed * speed * speed);
        } else {
            const float chordX = p3.x - p0.x;
            const float chordY = p3.y - p0.y;
            const float chordLen = std::hypot(chordX, chordY);
            if (chordLen > 1e-4f) {
                tan = {chordX / chordLen, chordY / chordLen};
            }
        }

        if (i > 0) {
            accS += std::hypot(bx - lut.points.back().x, by - lut.points.back().y);
        }
        lut.points.push_back({bx, by});
        lut.arcLengths.push_back(accS);
        lut.tangents.push_back(tan);
        lut.curvatures.push_back(kappa);
    }

    lut.totalLength = accS;
    // 防文字倒立：当终点在起点左侧（且横向跨度主导）时，自动反序沿曲线从左向右排布文字
    const float chordDx = p3.x - p0.x;
    const float chordDy = p3.y - p0.y;
    lut.reversedForReadability = (chordDx < -4.0f) && (std::abs(chordDx) >= std::abs(chordDy) * 0.25f);
    return lut;
}

/// 计算每个字簇沿曲线的精确中心位置与旋转角度（支持左/中/右对齐、底线法向抬升与凹弯曲率防重叠补偿）
inline std::vector<CurvedGlyphPlacement> layoutCurvedGlyphs(
    const CurvedPathLUT& lut,
    const std::vector<float>& advances,
    int align,
    float fontSize,
    bool showPath,
    float pathThickness = 3.0f,
    float outlinePad = 2.0f) {
    std::vector<CurvedGlyphPlacement> out;
    if (lut.empty() || advances.empty()) return out;

    const float safeFont = (std::max)(12.0f, fontSize);
    const float normalLift = showPath
        ? (safeFont * 0.56f + (std::max)(1.0f, pathThickness) * 0.65f + (std::max)(0.0f, outlinePad) + 4.0f)
        : 0.0f;

    // 第一遍估算总弧长（含少量凹弯曲率防挤字补偿）
    const float endMargin = showPath ? (std::max)(12.0f, pathThickness * 3.0f) : 4.0f;
    float totalTextAdvance = 0.0f;
    for (float adv : advances) totalTextAdvance += (std::max)(0.0f, adv);

    float startS = endMargin;
    if (align == 1) { // Center（曲线文字最经典排版）
        startS = (lut.totalLength - totalTextAdvance) * 0.5f;
    } else if (align == 2) { // Right
        startS = lut.totalLength - endMargin - totalTextAdvance;
    } else { // Left
        startS = endMargin;
    }

    // 二遍带曲率补偿精排，居中态自动再微居中以防曲率拉宽导致重心右偏
    auto runPass = [&](float baseS, float& outActualWidth) {
        out.clear();
        out.reserve(advances.size());
        float cursor = baseS;
        constexpr float kRadToDeg = 57.29577951308232f;
        for (size_t i = 0; i < advances.size(); ++i) {
            const float adv = (std::max)(0.0f, advances[i]);
            const float sMid = cursor + adv * 0.5f;
            const CurvedPathSample sp = lut.sample(sMid);

            // 若向文字顶部方向凹弯（屏幕坐标系下，切线顺时针转向下对应 curvature > 0；逆时针转向文字顶部对应 curvature < 0）
            // 无论凹凸，只要曲率较大且带法向抬升或大字号，均给相邻字微幅正字距补偿避免字肩相撞
            float extraKerning = 0.0f;
            const float absK = std::abs(sp.curvature);
            if (absK > 1e-4f) {
                const float bendScale = (sp.curvature < 0.0f) ? 0.52f : 0.22f;
                extraKerning = std::clamp(absK * safeFont * safeFont * bendScale * 0.35f, 0.0f, safeFont * 0.32f);
            }

            CurvedGlyphPlacement gp{};
            gp.cx = sp.x + sp.nx * normalLift;
            gp.cy = sp.y + sp.ny * normalLift;
            gp.angleDeg = std::atan2(sp.ty, sp.tx) * kRadToDeg;
            gp.advance = adv;
            gp.sCenter = sMid;
            out.push_back(gp);

            cursor += adv + (i + 1 < advances.size() ? extraKerning : 0.0f);
        }
        outActualWidth = cursor - baseS;
    };

    float actualWidth = 0.0f;
    runPass(startS, actualWidth);
    if (align == 1 && std::abs(actualWidth - totalTextAdvance) > 1.0f) {
        const float centeredStart = (lut.totalLength - actualWidth) * 0.5f;
        runPass(centeredStart, actualWidth);
    } else if (align == 2 && std::abs(actualWidth - totalTextAdvance) > 1.0f) {
        const float rightStart = lut.totalLength - endMargin - actualWidth;
        runPass(rightStart, actualWidth);
    }

    return out;
}

/// 曲线文字精确外包围盒（同时覆盖曲线本身、两端圆点与所有抬升后的字形）
inline void computeCurvedTextBounds(
    const CurvedPathLUT& lut,
    float fontSize,
    bool showPath,
    float pathThickness,
    float outlinePad,
    float& outMinX,
    float& outMinY,
    float& outMaxX,
    float& outMaxY) noexcept {
    if (lut.empty()) {
        outMinX = outMinY = outMaxX = outMaxY = 0.0f;
        return;
    }
    const float safeFont = (std::max)(12.0f, fontSize);
    const float normalLift = showPath
        ? (safeFont * 0.56f + (std::max)(1.0f, pathThickness) * 0.65f + (std::max)(0.0f, outlinePad) + 4.0f)
        : 0.0f;
    const float pad = safeFont * 0.95f + (std::max)(2.0f, pathThickness * 2.2f) + (std::max)(0.0f, outlinePad) + 12.0f;

    float minX = 1e9f, minY = 1e9f, maxX = -1e9f, maxY = -1e9f;
    auto expand = [&](float x, float y) {
        minX = (std::min)(minX, x);
        minY = (std::min)(minY, y);
        maxX = (std::max)(maxX, x);
        maxY = (std::max)(maxY, y);
    };

    for (size_t i = 0; i < lut.points.size(); ++i) {
        const auto& pt = lut.points[i];
        expand(pt.x, pt.y);
        if (normalLift > 0.5f) {
            const float rawTx = lut.tangents[i].x;
            const float rawTy = lut.tangents[i].y;
            const float tx = lut.reversedForReadability ? -rawTx : rawTx;
            const float ty = lut.reversedForReadability ? -rawTy : rawTy;
            const float nx = ty;
            const float ny = -tx;
            expand(pt.x + nx * normalLift, pt.y + ny * normalLift);
        }
    }
    outMinX = minX - pad;
    outMinY = minY - pad;
    outMaxX = maxX + pad;
    outMaxY = maxY + pad;
}

} // namespace tools3000::capture::curved_text

#endif // TOOLS3000_CAPTURE_MARKUPCURVEDTEXT_H

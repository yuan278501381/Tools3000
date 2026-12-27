#pragma once
// ─────────────────────────────────────────────────────────────────────────────
// MarkupPathGeometry.h — 标注椭圆/自由路径贴合选中手柄与折线命中缩放纯几何引擎
//
// 版权声明: Copyright (c) 2026 Yy1 (yuan278501381). All rights reserved.
// ─────────────────────────────────────────────────────────────────────────────

#ifndef TOOLS3000_CAPTURE_MARKUPPATHGEOMETRY_H
#define TOOLS3000_CAPTURE_MARKUPPATHGEOMETRY_H

#include "capture/core/MarkupEngine.h"
#include "capture/core/MarkupTransform2D.h"

#include <opencv2/imgproc.hpp>

#include <algorithm>
#include <array>
#include <cmath>
#include <vector>

namespace tools3000::capture::path_geom {

inline void renderEllipseHandles(cv::Mat& canvas, const cv::Rect& localBox, float rotationDeg,
                                 const cv::Scalar& activeColor,
                                 int handleHalfSize, float dpiScale,
                                 bool enableRotateHandle) {
    if (canvas.empty() || localBox.width <= 1 || localBox.height <= 1) return;
    const float dpi = std::clamp(dpiScale > 0.0f ? dpiScale : 1.0f, 1.0f, 5.0f);
    const float sqrtDpi = std::sqrt(dpi);
    const cv::Point2f center = transform2d::rectCenter(localBox);
    const float rx = static_cast<float>(localBox.width) * 0.5f;
    const float ry = static_cast<float>(localBox.height) * 0.5f;
    const double rad = static_cast<double>(rotationDeg) * (3.14159265358979323846 / 180.0);
    const double cosA = std::cos(rad);
    const double sinA = std::sin(rad);

    constexpr int kSegs = 48;
    for (int i = 0; i < kSegs; i += 2) {
        const double t0 = (2.0 * 3.14159265358979323846 * i) / kSegs;
        const double t1 = (2.0 * 3.14159265358979323846 * (i + 1)) / kSegs;
        auto evalPt = [&](double t) -> cv::Point {
            const double lx = rx * std::cos(t);
            const double ly = ry * std::sin(t);
            return cv::Point(
                static_cast<int>(std::lround(center.x + lx * cosA - ly * sinA)),
                static_cast<int>(std::lround(center.y + lx * sinA + ly * cosA)));
        };
        const cv::Point p0 = evalPt(t0);
        const cv::Point p1 = evalPt(t1);
        cv::line(canvas, p0, p1, cv::Scalar(255, 255, 255), 2, cv::LINE_AA);
        cv::line(canvas, p0, p1, activeColor, 1, cv::LINE_AA);
    }

    const int r = (std::max)(4, handleHalfSize);
    const std::array<cv::Point2f, 4> cardinalLocal = {{
        {center.x, static_cast<float>(localBox.y)},
        {center.x, static_cast<float>(localBox.y + localBox.height)},
        {static_cast<float>(localBox.x), center.y},
        {static_cast<float>(localBox.x + localBox.width), center.y},
    }};
    for (const auto& lp : cardinalLocal) {
        const cv::Point2f wp = transform2d::isRotated(rotationDeg)
            ? transform2d::localToWorld(lp, center, rotationDeg)
            : lp;
        const cv::Point pt(static_cast<int>(std::lround(wp.x)), static_cast<int>(std::lround(wp.y)));
        cv::circle(canvas, pt, r, cv::Scalar(255, 255, 255), cv::FILLED, cv::LINE_AA);
        cv::circle(canvas, pt, r, activeColor, 1, cv::LINE_AA);
    }

    if (enableRotateHandle) {
        const auto rh = transform2d::computeRotateHandleGeometry(localBox, rotationDeg, dpi, canvas.rows);
        const cv::Point pTop(static_cast<int>(std::lround(rh.stemStartWorld.x)),
                             static_cast<int>(std::lround(rh.stemStartWorld.y)));
        const cv::Point pRot(static_cast<int>(std::lround(rh.knobCenterWorld.x)),
                             static_cast<int>(std::lround(rh.knobCenterWorld.y)));
        const int rotR = (std::max)(6, static_cast<int>(std::lround(6.5f * sqrtDpi)));
        cv::line(canvas, pTop, pRot, cv::Scalar(255, 255, 255), 3, cv::LINE_AA);
        cv::line(canvas, pTop, pRot, activeColor, 1, cv::LINE_AA);
        cv::circle(canvas, pRot, rotR, cv::Scalar(255, 255, 255), cv::FILLED, cv::LINE_AA);
        cv::circle(canvas, pRot, rotR, activeColor, 2, cv::LINE_AA);
    }
}

inline void renderFreehandPathHandles(cv::Mat& canvas, const std::vector<cv::Point>& pts,
                                      const cv::Scalar& activeColor,
                                      int handleHalfSize, float dpiScale) {
    if (canvas.empty() || pts.empty()) return;
    const float dpi = std::clamp(dpiScale > 0.0f ? dpiScale : 1.0f, 1.0f, 5.0f);
    const int r = (std::max)(4, static_cast<int>(std::lround(static_cast<float>(handleHalfSize) * std::sqrt(dpi) * 0.85f)));

    const double dashLen = 6.0 * dpi;
    const double gapLen = 5.0 * dpi;
    double accum = 0.0;
    bool drawDash = true;
    for (size_t i = 1; i < pts.size(); ++i) {
        const cv::Point2f a(static_cast<float>(pts[i - 1].x), static_cast<float>(pts[i - 1].y));
        const cv::Point2f b(static_cast<float>(pts[i].x), static_cast<float>(pts[i].y));
        const double segLen = std::hypot(b.x - a.x, b.y - a.y);
        if (segLen < 0.5) continue;
        double walked = 0.0;
        while (walked < segLen) {
            const double limit = drawDash ? dashLen : gapLen;
            const double step = (std::min)(segLen - walked, limit - accum);
            if (drawDash && step > 0.25) {
                const float t0 = static_cast<float>(walked / segLen);
                const float t1 = static_cast<float>((walked + step) / segLen);
                const cv::Point p0(static_cast<int>(std::lround(a.x + (b.x - a.x) * t0)),
                                   static_cast<int>(std::lround(a.y + (b.y - a.y) * t0)));
                const cv::Point p1(static_cast<int>(std::lround(a.x + (b.x - a.x) * t1)),
                                   static_cast<int>(std::lround(a.y + (b.y - a.y) * t1)));
                cv::line(canvas, p0, p1, cv::Scalar(255, 255, 255), 2, cv::LINE_AA);
                cv::line(canvas, p0, p1, activeColor, 1, cv::LINE_AA);
            }
            walked += step;
            accum += step;
            if (accum >= limit - 1e-3) {
                accum = 0.0;
                drawDash = !drawDash;
            }
        }
    }

    cv::circle(canvas, pts.front(), r, cv::Scalar(255, 255, 255), cv::FILLED, cv::LINE_AA);
    cv::circle(canvas, pts.front(), r, activeColor, 1, cv::LINE_AA);
    if (pts.size() >= 2 && std::hypot(pts.back().x - pts.front().x, pts.back().y - pts.front().y) > r * 2.0) {
        cv::circle(canvas, pts.back(), r, cv::Scalar(255, 255, 255), cv::FILLED, cv::LINE_AA);
        cv::circle(canvas, pts.back(), r, activeColor, 1, cv::LINE_AA);
    }
}

inline HitArea hitTestPolyline(const std::vector<cv::Point>& pts, cv::Point pt, int hitRadius) noexcept {
    if (pts.empty()) return HitArea::None;
    const double pSq = static_cast<double>(hitRadius * hitRadius);
    if (pts.size() == 1) {
        const double dx = pt.x - pts[0].x;
        const double dy = pt.y - pts[0].y;
        return (dx * dx + dy * dy <= pSq) ? HitArea::Body : HitArea::None;
    }
    for (size_t i = 1; i < pts.size(); ++i) {
        const auto& p1 = pts[i - 1];
        const auto& p2 = pts[i];
        const double dx = p2.x - p1.x;
        const double dy = p2.y - p1.y;
        const double lenSq = dx * dx + dy * dy;
        const double t = (lenSq > 1e-6)
            ? std::clamp(((pt.x - p1.x) * dx + (pt.y - p1.y) * dy) / lenSq, 0.0, 1.0)
            : 0.0;
        const double px = p1.x + t * dx;
        const double py = p1.y + t * dy;
        const double distSq = (pt.x - px) * (pt.x - px) + (pt.y - py) * (pt.y - py);
        if (distSq <= pSq) return HitArea::Body;
    }
    return HitArea::None;
}

inline void resizePolylineElement(MarkupElement& element, int dx, int dy, HitArea handle) {
    if (element.penPoints.empty()) return;
    if (handle == HitArea::Body) {
        for (auto& pt : element.penPoints) {
            pt.x += dx;
            pt.y += dy;
        }
        element.startPt.x += dx;
        element.startPt.y += dy;
        element.endPt.x += dx;
        element.endPt.y += dy;
        return;
    }
    int minX = element.penPoints.front().x, minY = element.penPoints.front().y;
    int maxX = minX, maxY = minY;
    for (const auto& pt : element.penPoints) {
        minX = (std::min)(minX, pt.x);
        minY = (std::min)(minY, pt.y);
        maxX = (std::max)(maxX, pt.x);
        maxY = (std::max)(maxY, pt.y);
    }
    const int spanX = maxX - minX;
    const int spanY = maxY - minY;
    const cv::Rect rawBox(minX, minY, (std::max)(1, spanX), (std::max)(1, spanY));
    const cv::Rect newBox = HandleGeometry::computeResizedRect(rawBox, dx, dy, handle, 8, 8);
    const float sx = (spanX > 0) ? (static_cast<float>(newBox.width) / static_cast<float>(spanX)) : 1.0f;
    const float sy = (spanY > 0) ? (static_cast<float>(newBox.height) / static_cast<float>(spanY)) : 1.0f;
    for (auto& pt : element.penPoints) {
        pt.x = (spanX > 0) ? (newBox.x + static_cast<int>(std::round((pt.x - minX) * sx))) : (newBox.x + newBox.width / 2);
        pt.y = (spanY > 0) ? (newBox.y + static_cast<int>(std::round((pt.y - minY) * sy))) : (newBox.y + newBox.height / 2);
    }
    element.startPt = element.penPoints.front();
    element.endPt = element.penPoints.back();
}

inline void appendFreehandSamplePoint(std::vector<cv::Point>& pts, cv::Point local,
                                      bool snapHorizontalVertical, int minStepSq) {
    if (pts.empty()) {
        pts.push_back(local);
        return;
    }
    if (snapHorizontalVertical) {
        const cv::Point origin = pts.front();
        const cv::Point snapped = (std::abs(local.x - origin.x) >= std::abs(local.y - origin.y))
            ? cv::Point(local.x, origin.y)
            : cv::Point(origin.x, local.y);
        if (pts.size() == 1) pts.push_back(snapped);
        else { pts.resize(2); pts[1] = snapped; }
        return;
    }
    const int ddx = local.x - pts.back().x;
    const int ddy = local.y - pts.back().y;
    if (ddx * ddx + ddy * ddy >= minStepSq) {
        pts.push_back(local);
    }
}

}  // namespace tools3000::capture::path_geom

#endif  // TOOLS3000_CAPTURE_MARKUPPATHGEOMETRY_H

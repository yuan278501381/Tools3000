// ─────────────────────────────────────────────────────────────────────────────
// MarkupEngineArrows.cpp — 锥形尖尾箭头与高级贝塞尔曲线箭头亚像素矢量渲染子模块
// ─────────────────────────────────────────────────────────────────────────────

#ifndef NOMINMAX
#define NOMINMAX
#endif

#include "capture/core/MarkupEngineInternal.h"
#include "capture/core/MarkupArrowGeometry.h"

#include <algorithm>
#include <array>
#include <cmath>
#include <vector>
#include <windows.h>
#include <objidl.h>
#include <gdiplus.h>

namespace tools3000::capture::markup_detail {

std::array<FloatPoint2D, 3> resolveSweepFadePoints(const MarkupElement& element) noexcept {
    const FloatPoint2D p0{static_cast<float>(element.startPt.x), static_cast<float>(element.startPt.y)};
    const FloatPoint2D p2{static_cast<float>(element.endPt.x), static_cast<float>(element.endPt.y)};
    if (element.penPoints.size() == 3) {
        return {
            p0,
            FloatPoint2D{static_cast<float>(element.penPoints[1].x), static_cast<float>(element.penPoints[1].y)},
            p2
        };
    }
    return arrow_geom::buildDefaultSweepFadeControlPoints(p0, p2);
}

std::array<FloatPoint2D, 4> resolveCubicRibbonPoints(const MarkupElement& element) noexcept {
    const FloatPoint2D p0{static_cast<float>(element.startPt.x), static_cast<float>(element.startPt.y)};
    const FloatPoint2D p3{static_cast<float>(element.endPt.x), static_cast<float>(element.endPt.y)};
    if (element.penPoints.size() == 4) {
        return {
            p0,
            FloatPoint2D{static_cast<float>(element.penPoints[1].x), static_cast<float>(element.penPoints[1].y)},
            FloatPoint2D{static_cast<float>(element.penPoints[2].x), static_cast<float>(element.penPoints[2].y)},
            p3
        };
    }
    return arrow_geom::buildDefaultCubicRibbonControlPoints(p0, p3);
}

/// 渲染两种世界级现代高级曲线箭头（100% 共享 MarkupArrowGeometry.h SSOT 轮廓，GDI+ 局部 ROI 亚像素真矢量零内存膨胀）：
///   1. ArrowStyle::SweepFade:   「渐隐弧箭」宽尾扫掠平滑收窄至飞翼箭头 + 轴向线性透明渐隐 (0% -> 55% -> 100%) + 同步渐隐微阴影与可选白边
///   2. ArrowStyle::CubicRibbon: 「丝带曲线」三次贝塞尔双绿柄 S 弯丝带 + 深 V 燕尾尾部 + 刀锋大箭头 + 曲率钳制防自交 + 柔和投影与可选细白边
void renderAdvancedCurvedArrow(cv::Mat& canvas, const MarkupElement& element) {
    if (canvas.empty()) return;
    ensureGdiplusStartup();

    const float effDpi = resolveElementDpiScale(element.dpiScale);
    const float thick = (std::max)(2.0f * effDpi, resolvePhysicalStrokeWidth(element.thickness, element.dpiScale, 2.0f));
    const BYTE baseR = element.color.r;
    const BYTE baseG = element.color.g;
    const BYTE baseB = element.color.b;
    const BYTE baseA = (element.color.a > 0) ? element.color.a : 255;
    const float lum = (0.299f * baseR + 0.587f * baseG + 0.114f * baseB) / 255.0f;

    const MarkupColor borderMc = !element.textOutlineColor.isAuto()
        ? element.textOutlineColor
        : (lum > 0.78f ? MarkupColor(30, 41, 59, 255) : MarkupColor(255, 255, 255, 255));
    // 默认 0px 无多余白边/黑边；仅用户主动设置箭头描边时按物理 DPI 等比缩放渲染
    const float borderW = element.hasCustomOutline
        ? std::clamp(element.outlineThickness, 0.0f, 12.0f) * effDpi
        : 0.0f;

    std::vector<FloatPoint2D> outline;
    FloatPoint2D fadeStart{0.0f, 0.0f};
    FloatPoint2D fadeEnd{0.0f, 0.0f};
    float opaqueStopPos = 0.66f;
    const bool isSweep = (element.arrowStyle == ArrowStyle::SweepFade);

    if (isSweep) {
        const auto pts = resolveSweepFadePoints(element);
        const auto mesh = arrow_geom::buildSweepFadeArrowGeometry(pts[0], pts[1], pts[2], thick);
        if (!mesh.valid) return;
        outline = mesh.outline;
        fadeStart = mesh.fadeStart;
        fadeEnd = mesh.fadeEnd;
        opaqueStopPos = mesh.opaqueStopPos;
    } else {
        const auto pts = resolveCubicRibbonPoints(element);
        const auto mesh = arrow_geom::buildCubicRibbonArrowGeometry(pts[0], pts[1], pts[2], pts[3], thick);
        if (!mesh.valid) return;
        outline = mesh.outline;
    }

    float minX = outline[0].x, maxX = outline[0].x;
    float minY = outline[0].y, maxY = outline[0].y;
    for (const auto& p : outline) {
        minX = (std::min)(minX, p.x);
        maxX = (std::max)(maxX, p.x);
        minY = (std::min)(minY, p.y);
        maxY = (std::max)(maxY, p.y);
    }

    const int pad = (std::max)(static_cast<int>(std::ceil(14.0f * effDpi)),
                               static_cast<int>(std::ceil(borderW * 2.5f + 12.0f * effDpi)));
    const cv::Rect rawRoi(
        static_cast<int>(std::floor(minX)) - pad,
        static_cast<int>(std::floor(minY)) - pad,
        static_cast<int>(std::ceil(maxX - minX)) + pad * 2,
        static_cast<int>(std::ceil(maxY - minY)) + pad * 2);
    const cv::Rect roi = rawRoi & cv::Rect(0, 0, canvas.cols, canvas.rows);
    if (roi.width <= 0 || roi.height <= 0) return;

    cv::Mat overlay(roi.height, roi.width, CV_8UC4, cv::Scalar(0, 0, 0, 0));
    {
        Gdiplus::Bitmap bmp(roi.width, roi.height, static_cast<INT>(overlay.step), PixelFormat32bppARGB, overlay.data);
        Gdiplus::Graphics g(&bmp);
        g.SetSmoothingMode(Gdiplus::SmoothingModeHighQuality);
        g.SetPixelOffsetMode(Gdiplus::PixelOffsetModeHighQuality);

        std::vector<Gdiplus::PointF> gPts;
        gPts.reserve(outline.size());
        for (const auto& p : outline) {
            gPts.emplace_back(p.x - static_cast<float>(roi.x), p.y - static_cast<float>(roi.y));
        }

        Gdiplus::GraphicsPath path(Gdiplus::FillModeWinding);
        path.AddPolygon(gPts.data(), static_cast<INT>(gPts.size()));

        if (isSweep) {
            Gdiplus::PointF gStart(fadeStart.x - static_cast<float>(roi.x), fadeStart.y - static_cast<float>(roi.y));
            Gdiplus::PointF gEnd(fadeEnd.x - static_cast<float>(roi.x), fadeEnd.y - static_cast<float>(roi.y));
            if (std::hypot(gEnd.X - gStart.X, gEnd.Y - gStart.Y) < 1.0f) {
                gEnd.X += 1.0f;
            }

            // 1. 柔和轴向渐隐投影（默认关闭，仅用户显式开启箭头投影开关时绘制，尾部透明度严格为 0 绝不露黑印）
            if (element.textShadow) {
                const BYTE shMid = static_cast<BYTE>(std::lround(42.0f * (baseA / 255.0f)));
                const BYTE shEnd = static_cast<BYTE>(std::lround(74.0f * (baseA / 255.0f)));
                Gdiplus::LinearGradientBrush shBrush(
                    gStart, gEnd,
                    Gdiplus::Color(0, 12, 18, 30),
                    Gdiplus::Color(shEnd, 12, 18, 30));
                Gdiplus::Color shCols[4] = {
                    Gdiplus::Color(0, 12, 18, 30),
                    Gdiplus::Color(shMid, 12, 18, 30),
                    Gdiplus::Color(shEnd, 12, 18, 30),
                    Gdiplus::Color(shEnd, 12, 18, 30)
                };
                Gdiplus::REAL shPos[4] = { 0.0f, 0.36f, opaqueStopPos, 1.0f };
                shBrush.SetInterpolationColors(shCols, shPos, 4);
                shBrush.SetWrapMode(Gdiplus::WrapModeTileFlipXY);
                g.TranslateTransform(2.0f * effDpi, 2.8f * effDpi);
                g.FillPath(&shBrush, &path);
                g.ResetTransform();
            }

            // 2. 可选渐隐外描边（同样沿轴向透明衰减，与本体 100% 同步融入背景）
            if (borderW > 0.05f) {
                const BYTE bMaxA = static_cast<BYTE>(std::lround(static_cast<float>(borderMc.a > 0 ? borderMc.a : 255) * (baseA / 255.0f)));
                const BYTE bMidA = static_cast<BYTE>(std::lround(bMaxA * 0.55f));
                Gdiplus::LinearGradientBrush bGrad(
                    gStart, gEnd,
                    Gdiplus::Color(0, borderMc.r, borderMc.g, borderMc.b),
                    Gdiplus::Color(bMaxA, borderMc.r, borderMc.g, borderMc.b));
                Gdiplus::Color bCols[4] = {
                    Gdiplus::Color(0, borderMc.r, borderMc.g, borderMc.b),
                    Gdiplus::Color(bMidA, borderMc.r, borderMc.g, borderMc.b),
                    Gdiplus::Color(bMaxA, borderMc.r, borderMc.g, borderMc.b),
                    Gdiplus::Color(bMaxA, borderMc.r, borderMc.g, borderMc.b)
                };
                Gdiplus::REAL bPos[4] = { 0.0f, 0.38f, opaqueStopPos, 1.0f };
                bGrad.SetInterpolationColors(bCols, bPos, 4);
                bGrad.SetWrapMode(Gdiplus::WrapModeTileFlipXY);
                Gdiplus::Pen bPen(&bGrad, borderW * 1.85f);
                bPen.SetLineJoin(Gdiplus::LineJoinMiter);
                bPen.SetMiterLimit(2.8f);
                g.DrawPath(&bPen, &path);
            }

            // 3. 弧形扫掠主体线性渐隐填充（尾 0% -> 中 55% -> 头部 100%）
            {
                const BYTE midA = static_cast<BYTE>(std::lround(baseA * 0.56f));
                Gdiplus::LinearGradientBrush fillGrad(
                    gStart, gEnd,
                    Gdiplus::Color(0, baseR, baseG, baseB),
                    Gdiplus::Color(baseA, baseR, baseG, baseB));
                Gdiplus::Color fCols[4] = {
                    Gdiplus::Color(0, baseR, baseG, baseB),
                    Gdiplus::Color(midA, baseR, baseG, baseB),
                    Gdiplus::Color(baseA, baseR, baseG, baseB),
                    Gdiplus::Color(baseA, baseR, baseG, baseB)
                };
                Gdiplus::REAL fPos[4] = { 0.0f, 0.34f, opaqueStopPos, 1.0f };
                fillGrad.SetInterpolationColors(fCols, fPos, 4);
                fillGrad.SetWrapMode(Gdiplus::WrapModeTileFlipXY);
                g.FillPath(&fillGrad, &path);
            }
        } else {
            // CubicRibbon: 可选柔和双层悬浮投影（默认关闭）+ 可选锐利描边（默认关闭）+ 饱满主色丝带填充
            const float opScale = static_cast<float>(baseA) / 255.0f;
            if (element.textShadow) {
                Gdiplus::SolidBrush shSoft(Gdiplus::Color(static_cast<BYTE>(std::lround(36.0f * opScale)), 10, 15, 28));
                Gdiplus::SolidBrush shCore(Gdiplus::Color(static_cast<BYTE>(std::lround(62.0f * opScale)), 10, 15, 28));
                g.TranslateTransform(3.2f * effDpi, 4.4f * effDpi);
                g.FillPath(&shSoft, &path);
                g.ResetTransform();
                g.TranslateTransform(1.8f * effDpi, 2.6f * effDpi);
                g.FillPath(&shCore, &path);
                g.ResetTransform();
            }
            if (borderW > 0.05f) {
                const BYTE bA = static_cast<BYTE>(std::lround(static_cast<float>(borderMc.a > 0 ? borderMc.a : 255) * opScale));
                Gdiplus::Pen borderPen(Gdiplus::Color(bA, borderMc.r, borderMc.g, borderMc.b), borderW * 1.9f);
                borderPen.SetLineJoin(Gdiplus::LineJoinMiter);
                borderPen.SetMiterLimit(3.0f);
                g.DrawPath(&borderPen, &path);
            }
            Gdiplus::SolidBrush mainBrush(Gdiplus::Color(baseA, baseR, baseG, baseB));
            g.FillPath(&mainBrush, &path);
        }
    }

    blendGdiPlusOverlayOntoCanvas(canvas, roi, overlay);
}

/// 渲染「空心渐变锥形 (ArrowStyle::HollowTapered)」与「实心渐变锥形 (ArrowStyle::SolidTapered)」尖尾箭头：
/// 100% 共享 MarkupArrowGeometry.h 6 顶点 SSOT 轮廓，GDI+ 亚像素抗锯齿渲染，按 element.dpiScale 等比饱满缩放，
/// 完美支持柔和投影 (textShadow) 与独立外描边 (hasCustomOutline)。
void renderTaperedArrow(cv::Mat& canvas, const MarkupElement& element, bool solidFill) {
    if (canvas.empty()) return;
    ensureGdiplusStartup();

    const float effDpi = resolveElementDpiScale(element.dpiScale);
    const float strokeW = std::clamp(resolvePhysicalStrokeWidth(element.thickness, element.dpiScale, 1.0f), 1.0f, 128.0f);
    const FloatPoint2D tail{static_cast<float>(element.startPt.x), static_cast<float>(element.startPt.y)};
    const FloatPoint2D tip{static_cast<float>(element.endPt.x), static_cast<float>(element.endPt.y)};
    const auto mesh = solidFill
        ? arrow_geom::buildSolidTaperedArrowGeometry(tail, tip, strokeW)
        : arrow_geom::buildHollowTaperedArrowGeometry(tail, tip, strokeW);
    if (!mesh.valid) return;

    const BYTE baseR = element.color.r;
    const BYTE baseG = element.color.g;
    const BYTE baseB = element.color.b;
    const BYTE baseA = (element.color.a > 0) ? element.color.a : 255;
    const float lum = (0.299f * baseR + 0.587f * baseG + 0.114f * baseB) / 255.0f;

    const MarkupColor borderMc = !element.textOutlineColor.isAuto()
        ? element.textOutlineColor
        : (lum > 0.78f ? MarkupColor(30, 41, 59, 255) : MarkupColor(255, 255, 255, 255));
    const float borderW = (element.hasCustomOutline && element.outlineThickness > 0.05f)
        ? std::clamp(element.outlineThickness, 0.0f, 12.0f) * effDpi
        : 0.0f;

    float minX = mesh.vertices[0].x, maxX = mesh.vertices[0].x;
    float minY = mesh.vertices[0].y, maxY = mesh.vertices[0].y;
    for (const auto& p : mesh.vertices) {
        minX = (std::min)(minX, p.x);
        maxX = (std::max)(maxX, p.x);
        minY = (std::min)(minY, p.y);
        maxY = (std::max)(maxY, p.y);
    }

    const int pad = (std::max)(static_cast<int>(std::ceil(12.0f * effDpi)),
                               static_cast<int>(std::ceil(strokeW + borderW * 2.2f + 10.0f * effDpi)));
    const cv::Rect rawRoi(
        static_cast<int>(std::floor(minX)) - pad,
        static_cast<int>(std::floor(minY)) - pad,
        static_cast<int>(std::ceil(maxX - minX)) + pad * 2,
        static_cast<int>(std::ceil(maxY - minY)) + pad * 2);
    const cv::Rect roi = rawRoi & cv::Rect(0, 0, canvas.cols, canvas.rows);
    if (roi.width <= 0 || roi.height <= 0) return;

    cv::Mat overlay(roi.height, roi.width, CV_8UC4, cv::Scalar(0, 0, 0, 0));
    {
        Gdiplus::Bitmap bmp(roi.width, roi.height, static_cast<INT>(overlay.step), PixelFormat32bppARGB, overlay.data);
        Gdiplus::Graphics g(&bmp);
        g.SetSmoothingMode(Gdiplus::SmoothingModeHighQuality);
        g.SetPixelOffsetMode(Gdiplus::PixelOffsetModeHighQuality);

        Gdiplus::PointF gPts[6];
        for (size_t i = 0; i < 6; ++i) {
            gPts[i] = Gdiplus::PointF(
                mesh.vertices[i].x - static_cast<float>(roi.x),
                mesh.vertices[i].y - static_cast<float>(roi.y));
        }

        Gdiplus::GraphicsPath path(Gdiplus::FillModeWinding);
        path.AddPolygon(gPts, 6);

        const float opScale = static_cast<float>(baseA) / 255.0f;
        if (solidFill) {
            // 1. 实心锥形柔和投影（双层清透落影，含外描边宽度补偿）
            if (element.textShadow) {
                const BYTE shSoftA = static_cast<BYTE>(std::clamp(static_cast<int>(std::lround(36.0f * opScale)), 8, 56));
                const BYTE shCoreA = static_cast<BYTE>(std::clamp(static_cast<int>(std::lround(66.0f * opScale)), 12, 92));
                Gdiplus::SolidBrush shSoftBr(Gdiplus::Color(shSoftA, 12, 18, 30));
                Gdiplus::SolidBrush shCoreBr(Gdiplus::Color(shCoreA, 12, 18, 30));
                g.TranslateTransform(2.8f * effDpi, 4.0f * effDpi);
                g.FillPath(&shSoftBr, &path);
                g.ResetTransform();
                g.TranslateTransform(1.6f * effDpi, 2.5f * effDpi);
                if (borderW > 0.05f) {
                    Gdiplus::Pen shPen(Gdiplus::Color(shCoreA, 12, 18, 30), borderW * 2.0f);
                    shPen.SetLineJoin(Gdiplus::LineJoinRound);
                    g.DrawPath(&shPen, &path);
                }
                g.FillPath(&shCoreBr, &path);
                g.ResetTransform();
            }

            // 2. 可选锐利外描边（先按 2x 线宽描边，再由 100% 实心填充覆写内部，外缘精准呈现 borderW 清晰描边）
            if (borderW > 0.05f) {
                const BYTE bA = static_cast<BYTE>(std::lround(static_cast<float>(borderMc.a > 0 ? borderMc.a : 255) * opScale));
                Gdiplus::Pen borderPen(Gdiplus::Color(bA, borderMc.r, borderMc.g, borderMc.b), borderW * 2.0f);
                borderPen.SetLineJoin(Gdiplus::LineJoinRound);
                borderPen.SetStartCap(Gdiplus::LineCapRound);
                borderPen.SetEndCap(Gdiplus::LineCapRound);
                g.DrawPath(&borderPen, &path);
            }

            // 3. 主色 100% 实心锥形填充（抗锯齿饱满锐利）
            Gdiplus::SolidBrush mainBrush(Gdiplus::Color(baseA, baseR, baseG, baseB));
            g.FillPath(&mainBrush, &path);
        } else {
            // 1. 可选柔和投影（仅描边轮廓投影，绝不填充内部，保持 100% 内部镂空通透）
            if (element.textShadow) {
                const float shW = strokeW + (borderW > 0.05f ? borderW * 2.0f : 0.0f);
                const BYTE shA = static_cast<BYTE>(std::clamp(static_cast<int>(std::lround(72.0f * opScale)), 12, 96));
                Gdiplus::Pen shPen(Gdiplus::Color(shA, 12, 18, 30), shW);
                shPen.SetLineJoin(Gdiplus::LineJoinRound);
                shPen.SetStartCap(Gdiplus::LineCapRound);
                shPen.SetEndCap(Gdiplus::LineCapRound);
                g.TranslateTransform(2.0f * effDpi, 3.0f * effDpi);
                g.DrawPath(&shPen, &path);
                g.ResetTransform();
            }

            // 2. 可选外描边（同样仅闭合描边，绝不填死内部透明区）
            if (borderW > 0.05f) {
                const BYTE bA = static_cast<BYTE>(std::lround(static_cast<float>(borderMc.a > 0 ? borderMc.a : 255) * opScale));
                Gdiplus::Pen borderPen(Gdiplus::Color(bA, borderMc.r, borderMc.g, borderMc.b), strokeW + borderW * 2.0f);
                borderPen.SetLineJoin(Gdiplus::LineJoinRound);
                borderPen.SetStartCap(Gdiplus::LineCapRound);
                borderPen.SetEndCap(Gdiplus::LineCapRound);
                g.DrawPath(&borderPen, &path);
            }

            // 3. 主色 6 顶点闭合空心轮廓描边（100% 内部镂空透明）
            Gdiplus::Pen mainPen(Gdiplus::Color(baseA, baseR, baseG, baseB), strokeW);
            mainPen.SetLineJoin(Gdiplus::LineJoinRound);
            mainPen.SetStartCap(Gdiplus::LineCapRound);
            mainPen.SetEndCap(Gdiplus::LineCapRound);
            g.DrawPath(&mainPen, &path);
        }
    }

    blendGdiPlusOverlayOntoCanvas(canvas, roi, overlay);
}

} // namespace tools3000::capture::markup_detail

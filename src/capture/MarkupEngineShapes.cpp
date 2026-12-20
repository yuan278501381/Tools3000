// ─────────────────────────────────────────────────────────────────────────────
// MarkupEngineShapes.cpp — 几何/线条/箭头/画笔/手绘高亮与下划线标注处理器子模块
// ─────────────────────────────────────────────────────────────────────────────

#ifndef NOMINMAX
#define NOMINMAX
#endif

#include "capture/MarkupEngineInternal.h"
#include "capture/MarkupTransform2D.h"
#include "capture/TextAnnotationHelper.h"
#include "capture/TextReplaceEngine.h"
#include "capture/MarkupCurveGeometry.h"
#include "capture/MarkupPathGeometry.h"
#include "capture/MarkupDashGeometry.h"
#include "capture/MarkupArrowGeometry.h"
#include "capture/CaptureInteractionPolicy.h"
#include "capture/CaptureTextEditor.h"
#include "capture/CornerRadiusHelper.h"
#include "core/logger/Logger.h"
#include "core/utils/DWriteFontUtils.h"
#include "core/utils/TraceId.h"

#include <algorithm>
#include <atomic>
#include <chrono>
#include <cmath>
#include <limits>
#include <mutex>
#include <windows.h>
#include <objidl.h>
#include <gdiplus.h>
#pragma comment(lib, "gdiplus.lib")
#include <opencv2/imgproc.hpp>
#include <opencv2/photo.hpp>

namespace tools3000::capture {

using namespace markup_detail;

namespace {

void blendGdiPlusOverlayOntoCanvas(cv::Mat& canvas, const cv::Rect& roiRect, const cv::Mat& overlayBgra) {
    if (canvas.empty() || overlayBgra.empty() || overlayBgra.channels() != 4) return;
    if (roiRect.x < 0 || roiRect.y < 0 ||
        roiRect.x + roiRect.width > canvas.cols ||
        roiRect.y + roiRect.height > canvas.rows ||
        overlayBgra.cols != roiRect.width ||
        overlayBgra.rows != roiRect.height) {
        return;
    }

    cv::Mat dst = canvas(roiRect);
    const int ch = dst.channels();
    for (int r = 0; r < roiRect.height; ++r) {
        const cv::Vec4b* srcRow = overlayBgra.ptr<cv::Vec4b>(r);
        if (ch == 3) {
            cv::Vec3b* dstRow = dst.ptr<cv::Vec3b>(r);
            for (int c = 0; c < roiRect.width; ++c) {
                const uint32_t a = srcRow[c][3];
                if (a == 0) continue;
                if (a == 255) {
                    dstRow[c][0] = srcRow[c][0];
                    dstRow[c][1] = srcRow[c][1];
                    dstRow[c][2] = srcRow[c][2];
                } else {
                    const uint32_t inv = 255u - a;
                    dstRow[c][0] = static_cast<uchar>((dstRow[c][0] * inv + srcRow[c][0] * a + 127u) / 255u);
                    dstRow[c][1] = static_cast<uchar>((dstRow[c][1] * inv + srcRow[c][1] * a + 127u) / 255u);
                    dstRow[c][2] = static_cast<uchar>((dstRow[c][2] * inv + srcRow[c][2] * a + 127u) / 255u);
                }
            }
        } else if (ch == 4) {
            cv::Vec4b* dstRow = dst.ptr<cv::Vec4b>(r);
            for (int c = 0; c < roiRect.width; ++c) {
                const uint32_t a = srcRow[c][3];
                if (a == 0) continue;
                const uint32_t inv = 255u - a;
                dstRow[c][0] = static_cast<uchar>((dstRow[c][0] * inv + srcRow[c][0] * a + 127u) / 255u);
                dstRow[c][1] = static_cast<uchar>((dstRow[c][1] * inv + srcRow[c][1] * a + 127u) / 255u);
                dstRow[c][2] = static_cast<uchar>((dstRow[c][2] * inv + srcRow[c][2] * a + 127u) / 255u);
                dstRow[c][3] = static_cast<uchar>((std::max<uint32_t>)(dstRow[c][3], a));
            }
        }
    }
}

cv::Vec3b estimateLocalBgBgrFromCanvas(const cv::Mat& canvas, const cv::Rect& refRect) {
    if (canvas.empty() || (canvas.channels() != 3 && canvas.channels() != 4)) {
        return cv::Vec3b(255, 255, 255);
    }

    std::vector<uint8_t> bVals, gVals, rVals;
    bVals.reserve(256);
    gVals.reserve(256);
    rVals.reserve(256);

    const int ch = canvas.channels();
    auto samplePixel = [&](int x, int y) {
        if (x < 0 || x >= canvas.cols || y < 0 || y >= canvas.rows) return;
        if (ch == 3) {
            const auto& px = canvas.at<cv::Vec3b>(y, x);
            bVals.push_back(px[0]);
            gVals.push_back(px[1]);
            rVals.push_back(px[2]);
        } else {
            const auto& px = canvas.at<cv::Vec4b>(y, x);
            bVals.push_back(px[0]);
            gVals.push_back(px[1]);
            rVals.push_back(px[2]);
        }
    };

    // 1. 优先采样 refRect 外围 2~8px 纯净环带（左右端空隙与上下外缘），彻底免疫超粗体/高覆盖文字误当背景
    const int lx1 = (std::max)(0, refRect.x - 8);
    const int lx2 = (std::max)(0, refRect.x - 1);
    const int rx1 = (std::min)(canvas.cols - 1, refRect.x + refRect.width + 1);
    const int rx2 = (std::min)(canvas.cols - 1, refRect.x + refRect.width + 8);
    const int ty1 = (std::max)(0, refRect.y - 6);
    const int ty2 = (std::max)(0, refRect.y - 1);
    const int by1 = (std::min)(canvas.rows - 1, refRect.y + refRect.height);
    const int by2 = (std::min)(canvas.rows - 1, refRect.y + refRect.height + 2);

    const int spanStepX = (std::max)(1, refRect.width / 32);
    const int spanStepY = (std::max)(1, refRect.height / 6);
    for (int y = (std::max)(0, refRect.y); y < (std::min)(canvas.rows, refRect.y + refRect.height); y += spanStepY) {
        for (int x = lx1; x <= lx2; x += 2) samplePixel(x, y);
        for (int x = rx1; x <= rx2; x += 2) samplePixel(x, y);
    }
    for (int x = (std::max)(0, refRect.x); x < (std::min)(canvas.cols, refRect.x + refRect.width); x += spanStepX) {
        for (int y = ty1; y <= ty2; y += 2) samplePixel(x, y);
        for (int y = by1; y <= by2; ++y) samplePixel(x, y);
    }

    // 2. 若 refRect 紧贴画布四边导致外环样本极少，再回退全区域采样
    if (bVals.size() < 16) {
        const int x1 = std::clamp(refRect.x - 4, 0, canvas.cols - 1);
        const int x2 = std::clamp(refRect.x + refRect.width + 4, x1 + 1, canvas.cols);
        const int y1 = std::clamp(refRect.y - 3, 0, canvas.rows - 1);
        const int y2 = std::clamp(refRect.y + refRect.height + 6, y1 + 1, canvas.rows);
        const int stepX = (std::max)(1, (x2 - x1) / 36);
        const int stepY = (std::max)(1, (y2 - y1) / 10);
        for (int y = y1; y < y2; y += stepY) {
            for (int x = x1; x < x2; x += stepX) {
                samplePixel(x, y);
            }
        }
    }

    if (bVals.empty()) return cv::Vec3b(255, 255, 255);
    const size_t mid = bVals.size() / 2;
    std::nth_element(bVals.begin(), bVals.begin() + static_cast<ptrdiff_t>(mid), bVals.end());
    std::nth_element(gVals.begin(), gVals.begin() + static_cast<ptrdiff_t>(mid), gVals.end());
    std::nth_element(rVals.begin(), rVals.begin() + static_cast<ptrdiff_t>(mid), rVals.end());
    return cv::Vec3b(bVals[mid], gVals[mid], rVals[mid]);
}

/// 像素级真实行间安全走廊探测：
/// 1) 紧致校准当前行真实字墨底边（剔除 OCR 框底部多包的 1~3px 空白，直接释放宝贵行间走廊）；
/// 2) 融合同图元 peerSpans 与下方像素扫描，精准探测下一行文字顶边，自适应 0px~24px 任意行距
void probeTextRowCorridorFromCanvas(const cv::Mat& canvas,
                                    const cv::Rect& span,
                                    const std::vector<cv::Rect>& peerSpans,
                                    const cv::Vec3b& bgBgr,
                                    float& outAnchorBottomY,
                                    float& outAvailableGapPx,
                                    bool& outHasBelowLine) {
    outAnchorBottomY = static_cast<float>(span.y + span.height);
    outAvailableGapPx = 18.0f;
    outHasBelowLine = false;

    float peerGap = 0.0f;
    if (HandDrawnStrokeGenerator::findNearestBelowSpanGap(span, peerSpans, peerGap)) {
        outHasBelowLine = true;
        outAvailableGapPx = peerGap;
    }

    if (canvas.empty() || span.width < 4 || span.height < 6 ||
        (canvas.channels() != 3 && canvas.channels() != 4)) {
        return;
    }

    const int x1 = std::clamp(span.x, 0, canvas.cols - 1);
    const int x2 = std::clamp(span.x + span.width, x1 + 1, canvas.cols);
    const int sampleW = x2 - x1;
    const int stepX = (sampleW > 240) ? 2 : 1;
    const int totalSamples = (sampleW + stepX - 1) / stepX;
    if (totalSamples <= 0) return;

    const int ch = canvas.channels();
    auto rowInkRatio = [&](int y) -> float {
        if (y < 0 || y >= canvas.rows) return 0.0f;
        int fgCount = 0;
        if (ch == 3) {
            const auto* row = canvas.ptr<cv::Vec3b>(y);
            for (int x = x1; x < x2; x += stepX) {
                const int d = (std::max)({
                    std::abs(static_cast<int>(row[x][0]) - static_cast<int>(bgBgr[0])),
                    std::abs(static_cast<int>(row[x][1]) - static_cast<int>(bgBgr[1])),
                    std::abs(static_cast<int>(row[x][2]) - static_cast<int>(bgBgr[2]))
                });
                if (d >= 34) ++fgCount;
            }
        } else {
            const auto* row = canvas.ptr<cv::Vec4b>(y);
            for (int x = x1; x < x2; x += stepX) {
                const int d = (std::max)({
                    std::abs(static_cast<int>(row[x][0]) - static_cast<int>(bgBgr[0])),
                    std::abs(static_cast<int>(row[x][1]) - static_cast<int>(bgBgr[1])),
                    std::abs(static_cast<int>(row[x][2]) - static_cast<int>(bgBgr[2]))
                });
                if (d >= 34) ++fgCount;
            }
        }
        return static_cast<float>(fgCount) / static_cast<float>(totalSamples);
    };

    // 1. 紧致校准本行真实正文底边（仅允许向上收紧最多 3px 去除 OCR 框底部留白，绝不误切正文）
    int tightBot = std::clamp(span.y + span.height - 1, 0, canvas.rows - 1);
    const int minTightBot = (std::max)(span.y + (std::max)(4, span.height * 2 / 3), tightBot - 3);
    while (tightBot > minTightBot && rowInkRatio(tightBot) < 0.032f) {
        --tightBot;
    }
    const float calibratedBotY = static_cast<float>(tightBot + 1);
    if (outHasBelowLine) {
        outAvailableGapPx += (outAnchorBottomY - calibratedBotY);
    }
    outAnchorBottomY = calibratedBotY;

    // 2. 向下探测相邻下一行真实字墨顶边（跳过单行零散降部，捕获连续正文顶部或高密度横笔）
    const int maxProbe = std::clamp(static_cast<int>(std::ceil(span.height * 0.95f)), 10, 24);
    const int scanStart = tightBot + 1;
    const int scanEnd = (std::min)(canvas.rows - 1, scanStart + maxProbe);

    bool seenGap = false;
    int consecInk = 0;
    int nextTopY = -1;
    for (int y = scanStart; y <= scanEnd; ++y) {
        const float ratio = rowInkRatio(y);
        if (!seenGap) {
            if (ratio < 0.045f) {
                seenGap = true;
            } else if (y - scanStart >= 2) {
                // 极零行距下（直接紧贴下一行），2px 后仍高密度直接按紧邻处理
                seenGap = true;
            }
            continue;
        }
        if (ratio >= 0.055f) {
            ++consecInk;
            if (consecInk >= 2 || ratio >= 0.11f) {
                nextTopY = y - consecInk + 1;
                break;
            }
        } else {
            consecInk = 0;
        }
    }

    if (nextTopY >= scanStart) {
        const float pixelGap = static_cast<float>(nextTopY) - outAnchorBottomY;
        if (!outHasBelowLine || pixelGap < outAvailableGapPx) {
            outAvailableGapPx = pixelGap;
            outHasBelowLine = true;
        }
    }
}

/// 文字保护穿底混合（Contrast-Adaptive Ink-Behind-Text Compositing）：
/// - 空白背景像素：100% 满额保留波浪线/直线色彩与不透明度，醒目高级；
/// - 底层文字核心笔画像素（无论深底亮字还是浅底黑字）：平滑将笔迹 Alpha 保护性衰减至 14%，
///   让文字如处于顶层图层般 100% 刀锋清晰，彻底杜绝任何行距下的「盖住字」问题
void blendHandDrawnInkBehindTextOntoCanvas(cv::Mat& canvas,
                                           const cv::Rect& roiRect,
                                           const cv::Mat& bgraOverlay,
                                           const cv::Vec3b& bgBgr) {
    if (canvas.empty() || bgraOverlay.empty()) return;
    cv::Mat dst = canvas(roiRect);
    const int ch = dst.channels();
    if (ch != 3 && ch != 4) return;

    auto computeStrokeAlphaFactor = [&](uint8_t b, uint8_t g, uint8_t r) noexcept -> float {
        const int delta = (std::max)({
            std::abs(static_cast<int>(b) - static_cast<int>(bgBgr[0])),
            std::abs(static_cast<int>(g) - static_cast<int>(bgBgr[1])),
            std::abs(static_cast<int>(r) - static_cast<int>(bgBgr[2]))
        });
        if (delta <= 22) return 1.0f;
        if (delta >= 54) return 0.14f;
        const float t = static_cast<float>(delta - 22) / 32.0f;
        const float smooth = t * t * (3.0f - 2.0f * t);
        return 1.0f - 0.86f * smooth;
    };

    for (int r = 0; r < roiRect.height; ++r) {
        const cv::Vec4b* sRow = bgraOverlay.ptr<cv::Vec4b>(r);
        if (ch == 3) {
            cv::Vec3b* dRow = dst.ptr<cv::Vec3b>(r);
            for (int c = 0; c < roiRect.width; ++c) {
                const uint32_t rawA = sRow[c][3];
                if (rawA == 0) continue;
                cv::Vec3b& px = dRow[c];
                const float keep = computeStrokeAlphaFactor(px[0], px[1], px[2]);
                const uint32_t effA = static_cast<uint32_t>(std::lround(static_cast<float>(rawA) * keep));
                if (effA == 0) continue;
                const uint32_t inv = 255u - effA;
                px[0] = static_cast<uchar>((sRow[c][0] * effA + px[0] * inv + 127u) / 255u);
                px[1] = static_cast<uchar>((sRow[c][1] * effA + px[1] * inv + 127u) / 255u);
                px[2] = static_cast<uchar>((sRow[c][2] * effA + px[2] * inv + 127u) / 255u);
            }
        } else {
            cv::Vec4b* dRow = dst.ptr<cv::Vec4b>(r);
            for (int c = 0; c < roiRect.width; ++c) {
                const uint32_t rawA = sRow[c][3];
                if (rawA == 0) continue;
                cv::Vec4b& px = dRow[c];
                const float keep = computeStrokeAlphaFactor(px[0], px[1], px[2]);
                const uint32_t effA = static_cast<uint32_t>(std::lround(static_cast<float>(rawA) * keep));
                if (effA == 0) continue;
                const uint32_t inv = 255u - effA;
                px[0] = static_cast<uchar>((sRow[c][0] * effA + px[0] * inv + 127u) / 255u);
                px[1] = static_cast<uchar>((sRow[c][1] * effA + px[1] * inv + 127u) / 255u);
                px[2] = static_cast<uchar>((sRow[c][2] * effA + px[2] * inv + 127u) / 255u);
                px[3] = static_cast<uchar>((std::min)(255u, px[3] + (effA * (255u - px[3]) + 127u) / 255u));
            }
        }
    }
}

void renderHandDrawnRibbonGdiPlus(cv::Mat& canvas,
                                  const HandDrawnRibbon& ribbon,
                                  const cv::Scalar& bgrColor,
                                  float baseWidth,
                                  bool inkBehindText = false,
                                  const cv::Vec3b* localBgBgr = nullptr) {
    if (canvas.empty() || ribbon.outline.size() < 3 || ribbon.spine.size() < 2) return;
    ensureGdiplusStartup();

    float minXf = ribbon.outline[0].x;
    float minYf = ribbon.outline[0].y;
    float maxXf = minXf;
    float maxYf = minYf;
    for (const auto& pt : ribbon.outline) {
        if (pt.x < minXf) minXf = pt.x;
        if (pt.y < minYf) minYf = pt.y;
        if (pt.x > maxXf) maxXf = pt.x;
        if (pt.y > maxYf) maxYf = pt.y;
    }

    const int margin = static_cast<int>(std::ceil((std::max)(2.0f, baseWidth * 0.85f))) + 5;
    const int x1 = (std::max)(0, static_cast<int>(std::floor(minXf)) - margin);
    const int y1 = (std::max)(0, static_cast<int>(std::floor(minYf)) - margin);
    const int x2 = (std::min)(canvas.cols, static_cast<int>(std::ceil(maxXf)) + margin);
    const int y2 = (std::min)(canvas.rows, static_cast<int>(std::ceil(maxYf)) + margin);
    if (x2 <= x1 || y2 <= y1) return;

    const cv::Rect roiRect(x1, y1, x2 - x1, y2 - y1);
    cv::Mat overlay(roiRect.height, roiRect.width, CV_8UC4, cv::Scalar(0, 0, 0, 0));

    std::vector<Gdiplus::PointF> polyPts;
    polyPts.reserve(ribbon.outline.size());
    for (const auto& pt : ribbon.outline) {
        polyPts.emplace_back(pt.x - static_cast<float>(roiRect.x),
                             pt.y - static_cast<float>(roiRect.y));
    }

    std::vector<Gdiplus::PointF> spinePts;
    spinePts.reserve(ribbon.spine.size());
    for (const auto& sp : ribbon.spine) {
        spinePts.emplace_back(sp.x - static_cast<float>(roiRect.x),
                              sp.y - static_cast<float>(roiRect.y));
    }

    {
        Gdiplus::Bitmap bmp(roiRect.width, roiRect.height, static_cast<INT>(overlay.step),
                            PixelFormat32bppARGB, overlay.data);
        Gdiplus::Graphics g(&bmp);
        g.SetSmoothingMode(Gdiplus::SmoothingModeHighQuality);
        g.SetPixelOffsetMode(Gdiplus::PixelOffsetModeHighQuality);

        // 感知背景亮度：深色界面柔和提亮 12% 呈现清透琉璃感，浅色文档保留高定醇厚油墨质感
        const float bgLum = sampleCanvasRegionLuminance(canvas, roiRect);
        const bool darkBg = (bgLum < 0.36f);
        auto liftCh = [&](double ch) -> BYTE {
            const double v = std::clamp(ch, 0.0, 255.0);
            const double boosted = darkBg ? (v + (255.0 - v) * 0.13) : v;
            return static_cast<BYTE>(std::clamp(std::round(boosted), 0.0, 255.0));
        };
        const BYTE cr = liftCh(bgrColor[2]);
        const BYTE cg = liftCh(bgrColor[1]);
        const BYTE cb = liftCh(bgrColor[0]);
        const BYTE baseAlpha = (bgrColor[3] > 0.5)
            ? static_cast<BYTE>(std::clamp(bgrColor[3], 1.0, 255.0))
            : static_cast<BYTE>(240);

        // 1. 细腻克制的微光墨晕底座（深底轻盈琉璃光晕 15%，浅底柔和水彩边缘 13%，绝不臃肿发糊）
        const BYTE haloAlpha = static_cast<BYTE>(std::clamp(static_cast<int>(baseAlpha) * (darkBg ? 15 : 13) / 100, 12, 38));
        Gdiplus::Pen haloPen(Gdiplus::Color(haloAlpha, cr, cg, cb), (std::max)(2.2f, baseWidth * 1.24f));
        haloPen.SetStartCap(Gdiplus::LineCapRound);
        haloPen.SetEndCap(Gdiplus::LineCapRound);
        haloPen.SetLineJoin(Gdiplus::LineJoinRound);
        g.DrawLines(&haloPen, spinePts.data(), static_cast<INT>(spinePts.size()));

        // 2. 沿笔迹流向的微妙油墨光泽线性渐变（起笔醇厚 -> 中段清亮饱满 -> 收笔轻盈淡雅）
        const Gdiplus::PointF gStart = spinePts.front();
        Gdiplus::PointF gEnd = spinePts.back();
        if (std::hypot(gEnd.X - gStart.X, gEnd.Y - gStart.Y) < 2.0f) {
            gEnd.X += 4.0f;
        }
        auto tintLight = [](BYTE c, float amt) -> BYTE {
            return static_cast<BYTE>(std::clamp(std::round(c + (255.0f - c) * amt), 0.0f, 255.0f));
        };
        const Gdiplus::Color cHead(static_cast<BYTE>(std::clamp(static_cast<int>(baseAlpha) * 95 / 100, 1, 255)), cr, cg, cb);
        const Gdiplus::Color cMid(baseAlpha, tintLight(cr, 0.08f), tintLight(cg, 0.08f), tintLight(cb, 0.08f));
        const Gdiplus::Color cTail(static_cast<BYTE>(std::clamp(static_cast<int>(baseAlpha) * 86 / 100, 1, 255)),
                                   tintLight(cr, 0.14f), tintLight(cg, 0.14f), tintLight(cb, 0.14f));
        Gdiplus::LinearGradientBrush inkGrad(gStart, gEnd, cHead, cTail);
        Gdiplus::Color gradColors[3] = { cHead, cMid, cTail };
        Gdiplus::REAL gradPos[3] = { 0.0f, 0.52f, 1.0f };
        inkGrad.SetInterpolationColors(gradColors, gradPos, 3);
        g.FillPolygon(&inkGrad, polyPts.data(), static_cast<INT>(polyPts.size()), Gdiplus::FillModeWinding);
    }

    if (inkBehindText) {
        const cv::Vec3b resolvedBg = localBgBgr ? *localBgBgr : estimateLocalBgBgrFromCanvas(canvas, roiRect);
        blendHandDrawnInkBehindTextOntoCanvas(canvas, roiRect, overlay, resolvedBg);
    } else {
        blendGdiPlusOverlayOntoCanvas(canvas, roiRect, overlay);
    }
}

void drawSmoothWavySegmentGdiPlus(cv::Mat& canvas,
                                  cv::Point2f p1,
                                  cv::Point2f p2,
                                  const cv::Scalar& bgrColor,
                                  float strokeWidth,
                                  float amplitude,
                                  float halfWavelength,
                                  bool extendEnds = true,
                                  bool inkBehindText = false,
                                  const cv::Vec3b* localBgBgr = nullptr) {
    if (canvas.empty()) return;
    const float dist = std::hypot(p2.x - p1.x, p2.y - p1.y);
    const float sw = (std::max)(1.25f, strokeWidth);
    if (dist < 1.5f) {
        cv::circle(canvas, cv::Point(static_cast<int>(std::round(p1.x)), static_cast<int>(std::round(p1.y))),
                   (std::max)(1, static_cast<int>(std::round(sw * 0.5f))), bgrColor, cv::FILLED, cv::LINE_AA);
        return;
    }

    const auto ribbon = HandDrawnStrokeGenerator::buildWavyStroke(
        p1.x, p1.y, p2.x, p2.y, sw, amplitude, halfWavelength, extendEnds);
    renderHandDrawnRibbonGdiPlus(canvas, ribbon, bgrColor, sw, inkBehindText, localBgBgr);
}

void drawSmoothStraightSegmentGdiPlus(cv::Mat& canvas,
                                      cv::Point2f p1,
                                      cv::Point2f p2,
                                      const cv::Scalar& bgrColor,
                                      float strokeWidth,
                                      bool extendEnds = true,
                                      bool inkBehindText = false,
                                      const cv::Vec3b* localBgBgr = nullptr,
                                      float maxBowAmp = 2.05f) {
    if (canvas.empty()) return;
    const float dist = std::hypot(p2.x - p1.x, p2.y - p1.y);
    const float sw = (std::max)(1.25f, strokeWidth);
    if (dist < 1.5f) {
        cv::circle(canvas, cv::Point(static_cast<int>(std::round(p1.x)), static_cast<int>(std::round(p1.y))),
                   (std::max)(1, static_cast<int>(std::round(sw * 0.5f))), bgrColor, cv::FILLED, cv::LINE_AA);
        return;
    }

    const auto ribbon = HandDrawnStrokeGenerator::buildStraightStroke(
        p1.x, p1.y, p2.x, p2.y, sw, extendEnds, maxBowAmp);
    renderHandDrawnRibbonGdiPlus(canvas, ribbon, bgrColor, sw, inkBehindText, localBgBgr);
}

void addGdiPlusRoundedRectPath(Gdiplus::GraphicsPath& path, float x, float y, float w, float h, float r) {
    const float rad = std::clamp(r, 0.0f, (std::min)(w, h) * 0.5f);
    if (rad <= 0.5f) {
        path.AddRectangle(Gdiplus::RectF(x, y, w, h));
        return;
    }
    const float d = rad * 2.0f;
    path.StartFigure();
    path.AddArc(x, y, d, d, 180.0f, 90.0f);
    path.AddArc(x + w - d, y, d, d, 270.0f, 90.0f);
    path.AddArc(x + w - d, y + h - d, d, d, 0.0f, 90.0f);
    path.AddArc(x, y + h - d, d, d, 90.0f, 90.0f);
    path.CloseFigure();
}

} // namespace

namespace markup_detail {
void renderTextSpansHighlightImpl(cv::Mat& canvas,
                                  const std::vector<cv::Rect>& spans,
                                  const MarkupColor& color) {
    if (canvas.empty() || spans.empty() || (canvas.channels() != 3 && canvas.channels() != 4)) return;
    ensureGdiplusStartup();

    struct PaddedSpan {
        float x, y, w, h, radius;
    };
    std::vector<PaddedSpan> padded;
    padded.reserve(spans.size());

    int minX = INT_MAX, minY = INT_MAX, maxX = INT_MIN, maxY = INT_MIN;
    for (const auto& sp : spans) {
        if (sp.width <= 0 || sp.height <= 0) continue;
        const float padX = std::clamp(sp.height * 0.08f, 1.5f, 3.0f);
        const float padTop = std::clamp(sp.height * 0.05f, 1.0f, 2.2f);
        const float padBot = std::clamp(sp.height * 0.08f, 1.5f, 2.8f);
        const float rx = static_cast<float>(sp.x) - padX;
        const float ry = static_cast<float>(sp.y) - padTop;
        const float rw = static_cast<float>(sp.width) + padX * 2.0f;
        const float rh = static_cast<float>(sp.height) + padTop + padBot;
        const float rad = std::clamp(rh * 0.16f, 2.2f, 4.4f);
        padded.push_back({rx, ry, rw, rh, rad});

        minX = (std::min)(minX, static_cast<int>(std::floor(rx)) - 2);
        minY = (std::min)(minY, static_cast<int>(std::floor(ry)) - 2);
        maxX = (std::max)(maxX, static_cast<int>(std::ceil(rx + rw)) + 2);
        maxY = (std::max)(maxY, static_cast<int>(std::ceil(ry + rh)) + 2);
    }
    if (padded.empty()) return;

    minX = (std::max)(0, minX);
    minY = (std::max)(0, minY);
    maxX = (std::min)(canvas.cols, maxX);
    maxY = (std::min)(canvas.rows, maxY);
    if (maxX <= minX || maxY <= minY) return;

    const cv::Rect unionRoi(minX, minY, maxX - minX, maxY - minY);
    cv::Mat maskBgra(unionRoi.height, unionRoi.width, CV_8UC4, cv::Scalar(0, 0, 0, 0));
    {
        Gdiplus::Bitmap bmp(unionRoi.width, unionRoi.height, static_cast<INT>(maskBgra.step),
                            PixelFormat32bppARGB, maskBgra.data);
        Gdiplus::Graphics g(&bmp);
        g.SetSmoothingMode(Gdiplus::SmoothingModeHighQuality);
        g.SetPixelOffsetMode(Gdiplus::PixelOffsetModeHighQuality);
        // CompositingModeSourceCopy 确保多行微重叠圆角带 Alpha 封顶 255，100% 根除行间双倍深色重影横线
        Gdiplus::SolidBrush maskBrush(Gdiplus::Color(255, 255, 255, 255));
        for (const auto& ps : padded) {
            Gdiplus::GraphicsPath path;
            addGdiPlusRoundedRectPath(
                path,
                ps.x - static_cast<float>(unionRoi.x),
                ps.y - static_cast<float>(unionRoi.y),
                ps.w, ps.h, ps.radius);
            g.FillPath(&maskBrush, &path);
        }
    }

    const float bgLum = sampleCanvasRegionLuminance(canvas, unionRoi);
    const bool lightBackground = (bgLum >= 0.36f);
    // 浅底采用正片叠底（Multiply 0.43）保持黑字 100% 浓黑锐利与灰底代码胶囊自然层次；深底自适应清透微光
    const float userScale = (color.a > 0 && color.a < 180) ? (color.a / 220.0f) : 1.0f;
    const float strength = (lightBackground ? 0.43f : 0.34f) * std::clamp(userScale, 0.25f, 1.25f);
    const uint32_t hr = color.r;
    const uint32_t hg = color.g;
    const uint32_t hb = color.b;

    cv::Mat dst = canvas(unionRoi);
    const int ch = dst.channels();
    for (int r = 0; r < unionRoi.height; ++r) {
        const cv::Vec4b* mRow = maskBgra.ptr<cv::Vec4b>(r);
        if (ch == 3) {
            cv::Vec3b* dRow = dst.ptr<cv::Vec3b>(r);
            for (int c = 0; c < unionRoi.width; ++c) {
                const uint32_t cov = mRow[c][3];
                if (cov == 0) continue;
                const uint32_t a256 = static_cast<uint32_t>(std::round(cov * strength));
                if (a256 == 0) continue;
                const uint32_t inv = 255u - a256;
                cv::Vec3b& px = dRow[c];
                if (lightBackground) {
                    const uint32_t mb = (px[0] * hb + 127u) / 255u;
                    const uint32_t mg = (px[1] * hg + 127u) / 255u;
                    const uint32_t mr = (px[2] * hr + 127u) / 255u;
                    px[0] = static_cast<uchar>((px[0] * inv + mb * a256 + 127u) / 255u);
                    px[1] = static_cast<uchar>((px[1] * inv + mg * a256 + 127u) / 255u);
                    px[2] = static_cast<uchar>((px[2] * inv + mr * a256 + 127u) / 255u);
                } else {
                    const uint32_t sb = 255u - ((255u - px[0]) * (255u - hb) + 127u) / 255u;
                    const uint32_t sg = 255u - ((255u - px[1]) * (255u - hg) + 127u) / 255u;
                    const uint32_t sr = 255u - ((255u - px[2]) * (255u - hr) + 127u) / 255u;
                    px[0] = static_cast<uchar>((px[0] * inv + sb * a256 + 127u) / 255u);
                    px[1] = static_cast<uchar>((px[1] * inv + sg * a256 + 127u) / 255u);
                    px[2] = static_cast<uchar>((px[2] * inv + sr * a256 + 127u) / 255u);
                }
            }
        } else {
            cv::Vec4b* dRow = dst.ptr<cv::Vec4b>(r);
            for (int c = 0; c < unionRoi.width; ++c) {
                const uint32_t cov = mRow[c][3];
                if (cov == 0) continue;
                const uint32_t a256 = static_cast<uint32_t>(std::round(cov * strength));
                if (a256 == 0) continue;
                const uint32_t inv = 255u - a256;
                cv::Vec4b& px = dRow[c];
                if (lightBackground) {
                    const uint32_t mb = (px[0] * hb + 127u) / 255u;
                    const uint32_t mg = (px[1] * hg + 127u) / 255u;
                    const uint32_t mr = (px[2] * hr + 127u) / 255u;
                    px[0] = static_cast<uchar>((px[0] * inv + mb * a256 + 127u) / 255u);
                    px[1] = static_cast<uchar>((px[1] * inv + mg * a256 + 127u) / 255u);
                    px[2] = static_cast<uchar>((px[2] * inv + mr * a256 + 127u) / 255u);
                } else {
                    const uint32_t sb = 255u - ((255u - px[0]) * (255u - hb) + 127u) / 255u;
                    const uint32_t sg = 255u - ((255u - px[1]) * (255u - hg) + 127u) / 255u;
                    const uint32_t sr = 255u - ((255u - px[2]) * (255u - hr) + 127u) / 255u;
                    px[0] = static_cast<uchar>((px[0] * inv + sb * a256 + 127u) / 255u);
                    px[1] = static_cast<uchar>((px[1] * inv + sg * a256 + 127u) / 255u);
                    px[2] = static_cast<uchar>((px[2] * inv + sr * a256 + 127u) / 255u);
                }
            }
        }
    }
}

void renderTextSpansUnderlineImpl(cv::Mat& canvas,
                                  const std::vector<cv::Rect>& spans,
                                  const MarkupColor& color,
                                  LineStyle style,
                                  float explicitThickness) {
    if (canvas.empty() || spans.empty()) return;
    const cv::Scalar bgr = color.toCvScalar();
    for (const auto& sp : spans) {
        if (sp.width <= 0 || sp.height <= 0) continue;
        const float x0 = static_cast<float>(sp.x);
        const float x1 = static_cast<float>(sp.x + sp.width);
        const cv::Vec3b localBg = estimateLocalBgBgrFromCanvas(canvas, sp);
        float anchorBotY = static_cast<float>(sp.y + sp.height);
        float availGap = 18.0f;
        bool hasBelowLine = false;
        probeTextRowCorridorFromCanvas(canvas, sp, spans, localBg, anchorBotY, availGap, hasBelowLine);

        if (style == LineStyle::Wavy) {
            const auto pl = HandDrawnStrokeGenerator::resolveAdaptiveWavyPlacement(
                anchorBotY, static_cast<float>(sp.height), availGap, hasBelowLine, explicitThickness);
            drawSmoothWavySegmentGdiPlus(canvas, cv::Point2f(x0, pl.baselineY), cv::Point2f(x1, pl.baselineY),
                                         bgr, pl.strokeWidth, pl.amplitude, pl.halfWavelength,
                                         true, true, &localBg);
        } else if (style == LineStyle::Solid) {
            const auto pl = HandDrawnStrokeGenerator::resolveAdaptiveStraightPlacement(
                anchorBotY, static_cast<float>(sp.height), availGap, hasBelowLine, explicitThickness);
            drawSmoothStraightSegmentGdiPlus(canvas, cv::Point2f(x0, pl.baselineY), cv::Point2f(x1, pl.baselineY),
                                             bgr, pl.strokeWidth, true, true, &localBg, pl.straightBowMax);
        } else {
            const auto pl = HandDrawnStrokeGenerator::resolveAdaptiveStraightPlacement(
                anchorBotY, static_cast<float>(sp.height), availGap, hasBelowLine, explicitThickness);
            const int iy = static_cast<int>(std::round(pl.baselineY));
            cv::line(canvas, cv::Point(sp.x, iy), cv::Point(sp.x + sp.width, iy),
                     bgr, (std::max)(1, static_cast<int>(std::round(pl.strokeWidth))), cv::LINE_AA);
        }
    }
}

} // namespace markup_detail

namespace {

void drawAdaptiveDashOnCanvas(cv::Mat& canvas,
                              const dash_geom::AdaptiveDashResult& dashRes,
                              const cv::Scalar& color,
                              int thick) {
    if (canvas.empty()) return;
    const int effThick = (std::max)(1, thick);
    constexpr int kSubShift = 4;
    constexpr float kSubScale = static_cast<float>(1 << kSubShift);
    auto toSubPt = [](const FloatPoint2D& fp) noexcept {
        return cv::Point(static_cast<int>(std::lround(fp.x * kSubScale)),
                         static_cast<int>(std::lround(fp.y * kSubScale)));
    };

    for (const auto& seg : dashRes.segments) {
        if (seg.empty()) continue;
        if (seg.size() == 1) {
            const int rSub = (std::max)(10, static_cast<int>(std::lround(static_cast<float>(effThick) * 0.52f * kSubScale)));
            cv::circle(canvas, toSubPt(seg[0]), rSub, color, cv::FILLED, cv::LINE_AA, kSubShift);
            continue;
        }
        std::vector<cv::Point> subPts;
        subPts.reserve(seg.size());
        for (const auto& fp : seg) {
            subPts.push_back(toSubPt(fp));
        }
        if (subPts.size() == 2) {
            cv::line(canvas, subPts[0], subPts[1], color, effThick, cv::LINE_AA, kSubShift);
        } else {
            cv::polylines(canvas, std::vector<std::vector<cv::Point>>{subPts}, false, color, effThick, cv::LINE_AA, kSubShift);
        }
    }

    if (!dashRes.dots.empty()) {
        // 独立正圆点：半径略大于 0.5*thick 以与圆帽虚线在光学视觉厚度上 1:1 匹配
        const int dotRadiusSub = (std::max)(10, static_cast<int>(std::lround(static_cast<float>(effThick) * 0.54f * kSubScale)));
        for (const auto& dp : dashRes.dots) {
            cv::circle(canvas, toSubPt(dp), dotRadiusSub, color, cv::FILLED, cv::LINE_AA, kSubShift);
        }
    }
}

void drawPhaseLockedWavyOnCanvas(cv::Mat& canvas,
                                 const std::vector<FloatPoint2D>& fpts,
                                 bool closed,
                                 const cv::Scalar& color,
                                 int thick) {
    if (canvas.empty() || fpts.size() < 2) return;
    const auto wavyPts = dash_geom::solvePhaseLockedWavyPolyline(fpts, closed, static_cast<float>((std::max)(1, thick)));
    if (wavyPts.size() < 2) return;

    constexpr int kSubShift = 4;
    constexpr float kSubScale = static_cast<float>(1 << kSubShift);
    std::vector<cv::Point> subPts;
    subPts.reserve(wavyPts.size());
    for (const auto& fp : wavyPts) {
        subPts.emplace_back(static_cast<int>(std::lround(fp.x * kSubScale)),
                            static_cast<int>(std::lround(fp.y * kSubScale)));
    }
    const int effThick = (std::max)(2, static_cast<int>(std::lround(static_cast<float>((std::max)(1, thick)) * 1.04f)));
    cv::polylines(canvas, std::vector<std::vector<cv::Point>>{subPts}, closed, color, effThick, cv::LINE_AA, kSubShift);
}

void drawAdaptiveDashGdiPlus(Gdiplus::Graphics& g,
                             const dash_geom::AdaptiveDashResult& dashRes,
                             const Gdiplus::Color& col,
                             float strokeWidth) {
    const float sw = (std::max)(1.0f, strokeWidth);
    if (!dashRes.segments.empty()) {
        Gdiplus::Pen solidPen(col, sw);
        solidPen.SetStartCap(Gdiplus::LineCapRound);
        solidPen.SetEndCap(Gdiplus::LineCapRound);
        solidPen.SetLineJoin(Gdiplus::LineJoinRound);
        std::vector<Gdiplus::PointF> gPts;
        for (const auto& seg : dashRes.segments) {
            if (seg.size() < 2) continue;
            gPts.clear();
            gPts.reserve(seg.size());
            for (const auto& fp : seg) {
                gPts.emplace_back(fp.x, fp.y);
            }
            g.DrawLines(&solidPen, gPts.data(), static_cast<INT>(gPts.size()));
        }
    }
    if (!dashRes.dots.empty()) {
        Gdiplus::SolidBrush dotBr(col);
        const float r = (std::max)(0.65f, sw * 0.54f);
        const float d = r * 2.0f;
        for (const auto& dp : dashRes.dots) {
            g.FillEllipse(&dotBr, dp.x - r, dp.y - r, d, d);
        }
    }
}

void drawPatternedPolyline(cv::Mat& canvas, const std::vector<cv::Point>& points, bool closed, const cv::Scalar& color, int thick, LineStyle style) {
    if (points.size() < 2) return;
    if (style == LineStyle::Solid) {
        cv::polylines(canvas, points, closed, color, thick, cv::LINE_AA);
        return;
    }

    std::vector<FloatPoint2D> fpts;
    fpts.reserve(points.size());
    for (const auto& p : points) {
        fpts.push_back({static_cast<float>(p.x), static_cast<float>(p.y)});
    }
    if (style == LineStyle::Wavy) {
        drawPhaseLockedWavyOnCanvas(canvas, fpts, closed, color, thick);
        return;
    }

    const auto dashRes = closed
        ? dash_geom::solveClosedSmoothAdaptiveDash(fpts, static_cast<float>((std::max)(1, thick)), style)
        : dash_geom::solveOpenAdaptiveDash(fpts, static_cast<float>((std::max)(1, thick)), style, 0.0f, 0.0f, false, false);
    if (dashRes.segments.empty() && dashRes.dots.empty()) {
        cv::line(canvas, points.front(), points.front(), color, (std::max)(1, thick), cv::LINE_AA);
        return;
    }
    drawAdaptiveDashOnCanvas(canvas, dashRes, color, thick);
}

} // namespace

namespace markup_detail {
void drawPatternedLine(cv::Mat& canvas, cv::Point p1, cv::Point p2, const cv::Scalar& color, int thick, LineStyle style) {
    if (style == LineStyle::Solid) {
        cv::line(canvas, p1, p2, color, thick, cv::LINE_AA);
    } else if (style == LineStyle::Wavy) {
        drawPhaseLockedWavyOnCanvas(
            canvas,
            { FloatPoint2D{static_cast<float>(p1.x), static_cast<float>(p1.y)},
              FloatPoint2D{static_cast<float>(p2.x), static_cast<float>(p2.y)} },
            false, color, thick);
    } else {
        drawPatternedPolyline(canvas, { p1, p2 }, false, color, thick, style);
    }
}

} // namespace markup_detail

namespace {
// 通用 10 种端点绘制与主线回缩截断计算 (PixPin 标杆：空心端点自动截断主线不穿心)
void drawEndpointCap(cv::Mat& canvas, cv::Point tip, double tangentAngle, LineCapStyle capStyle,
                     const cv::Scalar& color, int thick, double maxHeadLen, float& outShaftTrimLength) {
    outShaftTrimLength = 0.0f;
    if (capStyle == LineCapStyle::None) return;

    const double cA = std::cos(tangentAngle);
    const double sA = std::sin(tangentAngle);
    const double nX = -sA;
    const double nY = cA;
    double headLen = (std::max)(12.0, static_cast<double>(thick) * 3.5);
    if (maxHeadLen > 4.0 && headLen > maxHeadLen) {
        headLen = maxHeadLen;
    }
    const int outlineThick = (std::max)(1, static_cast<int>(std::round(static_cast<double>(thick) * 0.85)));

    switch (capStyle) {
        case LineCapStyle::OpenArrow: {
            const double wingAngle = CV_PI / 6.0;
            cv::Point w1(static_cast<int>(std::round(tip.x - headLen * std::cos(tangentAngle - wingAngle))),
                         static_cast<int>(std::round(tip.y - headLen * std::sin(tangentAngle - wingAngle))));
            cv::Point w2(static_cast<int>(std::round(tip.x - headLen * std::cos(tangentAngle + wingAngle))),
                         static_cast<int>(std::round(tip.y - headLen * std::sin(tangentAngle + wingAngle))));
            cv::line(canvas, tip, w1, color, thick, cv::LINE_AA);
            cv::line(canvas, tip, w2, color, thick, cv::LINE_AA);
            outShaftTrimLength = 0.0f;
            break;
        }
        case LineCapStyle::SolidTriangle: {
            const double halfW = headLen * 0.45;
            cv::Point basePt(static_cast<int>(std::round(tip.x - headLen * cA)),
                             static_cast<int>(std::round(tip.y - headLen * sA)));
            cv::Point w1(static_cast<int>(std::round(basePt.x + halfW * nX)),
                         static_cast<int>(std::round(basePt.y + halfW * nY)));
            cv::Point w2(static_cast<int>(std::round(basePt.x - halfW * nX)),
                         static_cast<int>(std::round(basePt.y - halfW * nY)));
            std::vector<std::vector<cv::Point>> headPoly = { { tip, w1, w2 } };
            cv::fillPoly(canvas, headPoly, color, cv::LINE_AA);
            outShaftTrimLength = static_cast<float>(headLen);
            break;
        }
        case LineCapStyle::HollowTriangle: {
            double triLen = (std::max)(15.0, static_cast<double>(thick) * 3.8);
            if (maxHeadLen > 4.0 && triLen > maxHeadLen) triLen = maxHeadLen;
            const double halfW = triLen * 0.54;
            cv::Point basePt(static_cast<int>(std::round(tip.x - triLen * cA)),
                             static_cast<int>(std::round(tip.y - triLen * sA)));
            cv::Point w1(static_cast<int>(std::round(basePt.x + halfW * nX)),
                         static_cast<int>(std::round(basePt.y + halfW * nY)));
            cv::Point w2(static_cast<int>(std::round(basePt.x - halfW * nX)),
                         static_cast<int>(std::round(basePt.y - halfW * nY)));
            std::vector<cv::Point> tri = { tip, w1, w2 };
            cv::polylines(canvas, tri, true, color, outlineThick, cv::LINE_AA);
            outShaftTrimLength = static_cast<float>(triLen + static_cast<double>(thick) * 0.45);
            break;
        }
        case LineCapStyle::StealthArrow: {
            const double halfW = headLen * 0.55;
            cv::Point w1(static_cast<int>(std::round(tip.x - headLen * cA + halfW * nX)),
                         static_cast<int>(std::round(tip.y - headLen * sA + halfW * nY)));
            cv::Point w2(static_cast<int>(std::round(tip.x - headLen * cA - halfW * nX)),
                         static_cast<int>(std::round(tip.y - headLen * sA - halfW * nY)));
            cv::Point notch(static_cast<int>(std::round(tip.x - headLen * 0.65 * cA)),
                            static_cast<int>(std::round(tip.y - headLen * 0.65 * sA)));
            std::vector<std::vector<cv::Point>> headPoly = { { tip, w1, notch, w2 } };
            cv::fillPoly(canvas, headPoly, color, cv::LINE_AA);
            outShaftTrimLength = static_cast<float>(headLen * 0.65);
            break;
        }
        case LineCapStyle::SolidCircle: {
            double radius = (std::max)(4.5, static_cast<double>(thick) * 1.45);
            if (maxHeadLen > 4.0 && radius * 1.6 > maxHeadLen) {
                radius = (std::max)(2.5, maxHeadLen / 1.6);
            }
            cv::Point center(static_cast<int>(std::round(tip.x - radius * 0.6 * cA)),
                             static_cast<int>(std::round(tip.y - radius * 0.6 * sA)));
            cv::circle(canvas, center, static_cast<int>(std::round(radius)), color, cv::FILLED, cv::LINE_AA);
            outShaftTrimLength = static_cast<float>(radius * 0.6);
            break;
        }
        case LineCapStyle::HollowCircle: {
            double radius = (std::max)(5.5, static_cast<double>(thick) * 1.65);
            if (maxHeadLen > 4.0 && radius * 2.0 > maxHeadLen) {
                radius = (std::max)(2.5, maxHeadLen * 0.5);
            }
            cv::Point center(static_cast<int>(std::round(tip.x - radius * cA)),
                             static_cast<int>(std::round(tip.y - radius * sA)));
            cv::circle(canvas, center, static_cast<int>(std::round(radius)), color, outlineThick, cv::LINE_AA);
            outShaftTrimLength = static_cast<float>(radius * 2.0 + static_cast<double>(thick) * 0.35);
            break;
        }
        case LineCapStyle::SolidDiamond: {
            const double dLen = headLen * 0.96;
            const double halfW = dLen * 0.48;
            cv::Point backPt(static_cast<int>(std::round(tip.x - dLen * cA)),
                             static_cast<int>(std::round(tip.y - dLen * sA)));
            cv::Point midPt(static_cast<int>(std::round(tip.x - dLen * 0.5 * cA)),
                            static_cast<int>(std::round(tip.y - dLen * 0.5 * sA)));
            cv::Point w1(static_cast<int>(std::round(midPt.x + halfW * nX)),
                         static_cast<int>(std::round(midPt.y + halfW * nY)));
            cv::Point w2(static_cast<int>(std::round(midPt.x - halfW * nX)),
                         static_cast<int>(std::round(midPt.y - halfW * nY)));
            std::vector<std::vector<cv::Point>> poly = { { tip, w1, backPt, w2 } };
            cv::fillPoly(canvas, poly, color, cv::LINE_AA);
            outShaftTrimLength = static_cast<float>(dLen * 0.85);
            break;
        }
        case LineCapStyle::HollowDiamond: {
            double dLen = headLen * 1.05;
            if (maxHeadLen > 4.0 && dLen > maxHeadLen) {
                dLen = maxHeadLen;
            }
            const double halfW = dLen * 0.50;
            cv::Point backPt(static_cast<int>(std::round(tip.x - dLen * cA)),
                             static_cast<int>(std::round(tip.y - dLen * sA)));
            cv::Point midPt(static_cast<int>(std::round(tip.x - dLen * 0.5 * cA)),
                            static_cast<int>(std::round(tip.y - dLen * 0.5 * sA)));
            cv::Point w1(static_cast<int>(std::round(midPt.x + halfW * nX)),
                         static_cast<int>(std::round(midPt.y + halfW * nY)));
            cv::Point w2(static_cast<int>(std::round(midPt.x - halfW * nX)),
                         static_cast<int>(std::round(midPt.y - halfW * nY)));
            std::vector<cv::Point> poly = { tip, w1, backPt, w2 };
            cv::polylines(canvas, poly, true, color, outlineThick, cv::LINE_AA);
            outShaftTrimLength = static_cast<float>(dLen + static_cast<double>(thick) * 0.35);
            break;
        }
        case LineCapStyle::BarStop: {
            const double halfW = (std::max)(6.0, static_cast<double>(thick) * 2.1);
            cv::Point w1(static_cast<int>(std::round(tip.x + halfW * nX)),
                         static_cast<int>(std::round(tip.y + halfW * nY)));
            cv::Point w2(static_cast<int>(std::round(tip.x - halfW * nX)),
                         static_cast<int>(std::round(tip.y - halfW * nY)));
            cv::line(canvas, w1, w2, color, thick, cv::LINE_AA);
            outShaftTrimLength = 0.0f;
            break;
        }
        default:
            break;
    }
}

std::vector<cv::Point> sampleQuadraticBezier(cv::Point p0, cv::Point p1, cv::Point p2, int steps = 28) {
    std::vector<cv::Point> out;
    out.reserve(static_cast<size_t>(steps) + 1);
    for (int i = 0; i <= steps; ++i) {
        const float t = static_cast<float>(i) / static_cast<float>(steps);
        const float u = 1.0f - t;
        const float x = u * u * static_cast<float>(p0.x) +
                        2.0f * u * t * static_cast<float>(p1.x) +
                        t * t * static_cast<float>(p2.x);
        const float y = u * u * static_cast<float>(p0.y) +
                        2.0f * u * t * static_cast<float>(p1.y) +
                        t * t * static_cast<float>(p2.y);
        cv::Point pt(static_cast<int>(std::lround(x)), static_cast<int>(std::lround(y)));
        if (out.empty() || out.back() != pt) {
            out.push_back(pt);
        }
    }
    if (out.size() == 1) {
        out.push_back(p2);
    }
    return out;
}

cv::Point computeDefaultArchMidPoint(cv::Point p1, cv::Point p2) {
    const float dx = static_cast<float>(p2.x - p1.x);
    const float dy = static_cast<float>(p2.y - p1.y);
    const float dist = std::hypot(dx, dy);
    if (dist < 6.0f) {
        return cv::Point((p1.x + p2.x) / 2, (p1.y + p2.y) / 2);
    }
    // 确保无论从左往右还是从右往左画，默认单拱弧线始终自然向上拱起 (ny <= 0)
    float nx = -dy / dist;
    float ny = dx / dist;
    if (ny > 0.0f) {
        nx = -nx;
        ny = -ny;
    }
    const float arch = std::clamp(dist * 0.18f, 8.0f, 48.0f);
    return cv::Point(
        static_cast<int>(std::lround((p1.x + p2.x) * 0.5f + nx * arch)),
        static_cast<int>(std::lround((p1.y + p2.y) * 0.5f + ny * arch)));
}

cv::Point getArrowOrLineCurveHandle(const MarkupElement& element) {
    if (element.penPoints.size() == 3) {
        // penPoints[1] 存储二次贝塞尔控制点 C，曲线在 t=0.5 处的真实顶点 M = 0.25*P0 + 0.5*C + 0.25*P2
        const cv::Point p0 = element.startPt;
        const cv::Point c = element.penPoints[1];
        const cv::Point p2 = element.endPt;
        return cv::Point(
            static_cast<int>(std::lround(0.25f * p0.x + 0.5f * c.x + 0.25f * p2.x)),
            static_cast<int>(std::lround(0.25f * p0.y + 0.5f * c.y + 0.25f * p2.y)));
    }
    if (element.smoothCurve) {
        return computeDefaultArchMidPoint(element.startPt, element.endPt);
    }
    return cv::Point((element.startPt.x + element.endPt.x) / 2,
                     (element.startPt.y + element.endPt.y) / 2);
}

std::vector<cv::Point> buildLineOrCurvePath(const MarkupElement& element) {
    if (element.isMultiPoint && element.penPoints.size() >= 2) {
        if (!element.smoothCurve) {
            return element.penPoints;
        }
        std::vector<tools3000::capture::FloatPoint2D> fpts;
        fpts.reserve(element.penPoints.size());
        for (const auto& p : element.penPoints) {
            fpts.push_back({static_cast<float>(p.x), static_cast<float>(p.y)});
        }
        const auto sampled = tools3000::capture::sampleCentripetalCatmullRom(fpts, 3.5f);
        std::vector<cv::Point> out;
        out.reserve(sampled.size());
        for (const auto& fp : sampled) {
            cv::Point pt(static_cast<int>(std::lround(fp.x)), static_cast<int>(std::lround(fp.y)));
            if (out.empty() || out.back() != pt) {
                out.push_back(pt);
            }
        }
        if (out.size() == 1) {
            out.push_back(element.penPoints.back());
        }
        return out;
    }
    if (element.penPoints.size() == 3 &&
        (element.tool == MarkupTool::Arrow || element.tool == MarkupTool::Line)) {
        if (!element.smoothCurve) {
            return { element.startPt, element.endPt };
        }
        return sampleQuadraticBezier(element.startPt, element.penPoints[1], element.endPt, 28);
    }
    if (element.penPoints.size() >= 3) {
        return element.smoothCurve ? generateSmoothSpline(element.penPoints, 10) : element.penPoints;
    }
    if (element.penPoints.size() == 2) {
        if (!element.smoothCurve) return element.penPoints;
    }
    const cv::Point p1 = (element.penPoints.size() == 2) ? element.penPoints[0] : element.startPt;
    const cv::Point p2 = (element.penPoints.size() == 2) ? element.penPoints[1] : element.endPt;
    if (!element.smoothCurve) {
        return { p1, p2 };
    }
    const float dx = static_cast<float>(p2.x - p1.x);
    const float dy = static_cast<float>(p2.y - p1.y);
    const float dist = std::hypot(dx, dy);
    if (dist < 6.0f) {
        return { p1, p2 };
    }
    // 箭头工具 (MarkupTool::Arrow) 开启平滑曲线时：采用优雅的单拱 C 形圆弧（杜绝怪异 S 形扭曲）
    if (element.tool == MarkupTool::Arrow) {
        const cv::Point midArch = computeDefaultArchMidPoint(p1, p2);
        const cv::Point bezierCtrl(
            static_cast<int>(std::lround(2.0f * midArch.x - 0.5f * (p1.x + p2.x))),
            static_cast<int>(std::lround(2.0f * midArch.y - 0.5f * (p1.y + p2.y))));
        return sampleQuadraticBezier(p1, bezierCtrl, p2, 28);
    }
    const float nx = -dy / dist;
    const float ny = dx / dist;
    const float arch = std::clamp(dist * 0.14f, 4.0f, 32.0f);
    cv::Point c1(static_cast<int>(std::round(p1.x + dx * 0.33f + nx * arch)),
                 static_cast<int>(std::round(p1.y + dy * 0.33f + ny * arch)));
    cv::Point c2(static_cast<int>(std::round(p1.x + dx * 0.67f - nx * arch)),
                 static_cast<int>(std::round(p1.y + dy * 0.67f - ny * arch)));
    return generateSmoothSpline({ p1, c1, c2, p2 }, 10);
}

std::vector<cv::Point> trimPolylineEnds(const std::vector<cv::Point>& pts, float startTrim, float endTrim) {
    if (pts.size() < 2) return pts;
    std::vector<float> cumLen(pts.size(), 0.0f);
    for (size_t i = 1; i < pts.size(); ++i) {
        cumLen[i] = cumLen[i - 1] + static_cast<float>(std::hypot(pts[i].x - pts[i - 1].x, pts[i].y - pts[i - 1].y));
    }
    const float totalLen = cumLen.back();
    if (totalLen <= 1.0f || startTrim + endTrim >= totalLen - 1.0f) {
        return {};
    }

    const float tStart = std::clamp(startTrim, 0.0f, totalLen);
    const float tEnd = std::clamp(totalLen - endTrim, tStart, totalLen);

    auto sampleAt = [&](float targetDist) -> cv::Point {
        for (size_t i = 1; i < pts.size(); ++i) {
            if (cumLen[i] >= targetDist || i == pts.size() - 1) {
                const float segLen = cumLen[i] - cumLen[i - 1];
                const float ratio = (segLen > 1e-4f) ? std::clamp((targetDist - cumLen[i - 1]) / segLen, 0.0f, 1.0f) : 0.0f;
                return cv::Point(
                    static_cast<int>(std::round(pts[i - 1].x + (pts[i].x - pts[i - 1].x) * ratio)),
                    static_cast<int>(std::round(pts[i - 1].y + (pts[i].y - pts[i - 1].y) * ratio)));
            }
        }
        return pts.back();
    };

    std::vector<cv::Point> out;
    out.push_back(sampleAt(tStart));
    for (size_t i = 1; i + 1 < pts.size(); ++i) {
        if (cumLen[i] > tStart + 0.5f && cumLen[i] < tEnd - 0.5f) {
            out.push_back(pts[i]);
        }
    }
    out.push_back(sampleAt(tEnd));
    return out;
}

void renderLineWithEndpointCaps(cv::Mat& canvas, const MarkupElement& element,
                                LineCapStyle startCap, LineCapStyle endCap) {
    auto pts = buildLineOrCurvePath(element);
    if (pts.size() < 2) return;

    auto color = element.color.toCvScalar();
    int thick = (std::max)(1, static_cast<int>(element.thickness));

    double totalLen = 0.0;
    for (size_t i = 1; i < pts.size(); ++i) {
        totalLen += std::hypot(pts[i].x - pts[i - 1].x, pts[i].y - pts[i - 1].y);
    }
    if (totalLen < 2.0) {
        if (startCap == LineCapStyle::None && endCap == LineCapStyle::None) {
            drawPatternedPolyline(canvas, pts, false, color, thick, element.lineStyle);
        }
        return;
    }

    const bool dualCaps = (startCap != LineCapStyle::None && endCap != LineCapStyle::None);
    const double maxHeadLen = dualCaps
        ? (std::max)(4.0, (totalLen - static_cast<double>(thick) * 1.2) * 0.42)
        : (totalLen * 0.45);
    const double lookbackDist = (std::min)(maxHeadLen, (std::max)(10.0, static_cast<double>(thick) * 3.0));

    // 计算起点外指切线方向 (从内部指向 pts.front())
    cv::Point startRef = pts[1];
    double acc = 0.0;
    for (size_t i = 1; i < pts.size(); ++i) {
        acc += std::hypot(pts[i].x - pts[i - 1].x, pts[i].y - pts[i - 1].y);
        startRef = pts[i];
        if (acc >= lookbackDist) break;
    }
    const double startAngle = std::atan2(static_cast<double>(pts.front().y - startRef.y),
                                         static_cast<double>(pts.front().x - startRef.x));

    // 计算终点外指切线方向 (从内部指向 pts.back())
    cv::Point endRef = pts[pts.size() - 2];
    acc = 0.0;
    for (size_t i = pts.size() - 1; i > 0; --i) {
        acc += std::hypot(pts[i].x - pts[i - 1].x, pts[i].y - pts[i - 1].y);
        endRef = pts[i - 1];
        if (acc >= lookbackDist) break;
    }
    const double endAngle = std::atan2(static_cast<double>(pts.back().y - endRef.y),
                                       static_cast<double>(pts.back().x - endRef.x));

    float startTrim = 0.0f;
    float endTrim = 0.0f;
    drawEndpointCap(canvas, pts.front(), startAngle, startCap, color, thick, maxHeadLen, startTrim);
    drawEndpointCap(canvas, pts.back(), endAngle, endCap, color, thick, maxHeadLen, endTrim);

    // 构建高精度浮点中心线路径（消除整数舍入阶梯，确保平滑曲线的虚线/点线/波浪线弧长 100% 精准）
    std::vector<tools3000::capture::FloatPoint2D> fpts;
    if (element.isMultiPoint && element.smoothCurve && element.penPoints.size() >= 2) {
        std::vector<tools3000::capture::FloatPoint2D> anchors;
        anchors.reserve(element.penPoints.size());
        for (const auto& p : element.penPoints) {
            anchors.push_back({static_cast<float>(p.x), static_cast<float>(p.y)});
        }
        fpts = tools3000::capture::sampleCentripetalCatmullRom(anchors, 2.5f);
    } else if (element.penPoints.size() == 3 &&
               (element.tool == MarkupTool::Arrow || element.tool == MarkupTool::Line) &&
               element.smoothCurve) {
        constexpr int kSteps = 40;
        fpts.reserve(kSteps + 1);
        for (int i = 0; i <= kSteps; ++i) {
            const float t = static_cast<float>(i) / static_cast<float>(kSteps);
            const float u = 1.0f - t;
            fpts.push_back({
                u * u * static_cast<float>(element.startPt.x) +
                    2.0f * u * t * static_cast<float>(element.penPoints[1].x) +
                    t * t * static_cast<float>(element.endPt.x),
                u * u * static_cast<float>(element.startPt.y) +
                    2.0f * u * t * static_cast<float>(element.penPoints[1].y) +
                    t * t * static_cast<float>(element.endPt.y)
            });
        }
    } else {
        fpts.reserve(pts.size());
        for (const auto& p : pts) {
            fpts.push_back({static_cast<float>(p.x), static_cast<float>(p.y)});
        }
    }

    if (element.lineStyle == LineStyle::Dashed ||
        element.lineStyle == LineStyle::Dotted ||
        element.lineStyle == LineStyle::DashDot) {
        const auto sMet = dash_geom::computeCapTrimMetrics(startCap, static_cast<float>(thick), maxHeadLen);
        const auto eMet = dash_geom::computeCapTrimMetrics(endCap, static_cast<float>(thick), maxHeadLen);
        const auto dashRes = dash_geom::solveOpenAdaptiveDash(
            fpts,
            static_cast<float>(thick),
            element.lineStyle,
            sMet.dashedVisualEdge,
            eMet.dashedVisualEdge,
            sMet.dashedCleanGap,
            eMet.dashedCleanGap);
        drawAdaptiveDashOnCanvas(canvas, dashRes, color, thick);
        return;
    }

    if (element.lineStyle == LineStyle::Wavy) {
        auto shaftPts = trimPolylineEnds(pts, startTrim, endTrim);
        if (shaftPts.size() >= 2) {
            std::vector<FloatPoint2D> wFpts;
            wFpts.reserve(shaftPts.size());
            for (const auto& p : shaftPts) {
                wFpts.push_back({static_cast<float>(p.x), static_cast<float>(p.y)});
            }
            drawPhaseLockedWavyOnCanvas(canvas, wFpts, false, color, thick);
        }
        return;
    }

    if (fpts.size() >= 2 && (element.smoothCurve || element.isMultiPoint)) {
        std::vector<float> cumF(fpts.size(), 0.0f);
        for (size_t i = 1; i < fpts.size(); ++i) {
            cumF[i] = cumF[i - 1] + std::hypot(fpts[i].x - fpts[i - 1].x, fpts[i].y - fpts[i - 1].y);
        }
        const float totF = cumF.back();
        if (totF > 1.0f && startTrim + endTrim < totF - 1.0f) {
            const float tS = std::clamp(startTrim, 0.0f, totF);
            const float tE = std::clamp(totF - endTrim, tS, totF);
            auto interpF = [&](float d) -> tools3000::capture::FloatPoint2D {
                for (size_t i = 1; i < fpts.size(); ++i) {
                    if (cumF[i] >= d || i == fpts.size() - 1) {
                        const float sl = cumF[i] - cumF[i - 1];
                        const float r = (sl > 1e-4f) ? std::clamp((d - cumF[i - 1]) / sl, 0.0f, 1.0f) : 0.0f;
                        return {fpts[i - 1].x + (fpts[i].x - fpts[i - 1].x) * r,
                                fpts[i - 1].y + (fpts[i].y - fpts[i - 1].y) * r};
                    }
                }
                return fpts.back();
            };
            constexpr int kShift = 4;
            constexpr float kScale = static_cast<float>(1 << kShift);
            auto toSubPt = [&](const tools3000::capture::FloatPoint2D& fp) {
                return cv::Point(static_cast<int>(std::lround(fp.x * kScale)),
                                 static_cast<int>(std::lround(fp.y * kScale)));
            };
            std::vector<cv::Point> subPts;
            subPts.reserve(fpts.size() + 2);
            subPts.push_back(toSubPt(interpF(tS)));
            for (size_t i = 1; i + 1 < fpts.size(); ++i) {
                if (cumF[i] > tS + 0.3f && cumF[i] < tE - 0.3f) {
                    subPts.push_back(toSubPt(fpts[i]));
                }
            }
            subPts.push_back(toSubPt(interpF(tE)));
            if (subPts.size() >= 2) {
                cv::polylines(canvas, std::vector<std::vector<cv::Point>>{subPts}, false, color, thick, cv::LINE_AA, kShift);
            }
        }
        return;
    }

    auto shaftPts = trimPolylineEnds(pts, startTrim, endTrim);
    if (shaftPts.size() >= 2) {
        drawPatternedPolyline(canvas, shaftPts, false, color, thick, element.lineStyle);
    }
}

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

    const float thick = (std::max)(2.0f, element.thickness);
    const BYTE baseR = element.color.r;
    const BYTE baseG = element.color.g;
    const BYTE baseB = element.color.b;
    const BYTE baseA = (element.color.a > 0) ? element.color.a : 255;
    const float lum = (0.299f * baseR + 0.587f * baseG + 0.114f * baseB) / 255.0f;

    const MarkupColor borderMc = !element.textOutlineColor.isAuto()
        ? element.textOutlineColor
        : (lum > 0.78f ? MarkupColor(30, 41, 59, 255) : MarkupColor(255, 255, 255, 255));
    // 默认 0px 无多余白边/黑边；仅用户主动设置箭头描边时按真实粗细渲染
    const float borderW = element.hasCustomOutline
        ? std::clamp(element.outlineThickness, 0.0f, 12.0f)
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

    const int pad = (std::max)(14, static_cast<int>(std::ceil(borderW * 2.5f)) + 12);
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
                g.TranslateTransform(2.0f, 2.8f);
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
                g.TranslateTransform(3.2f, 4.4f);
                g.FillPath(&shSoft, &path);
                g.ResetTransform();
                g.TranslateTransform(1.8f, 2.6f);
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

/// 渲染 PixPin / Snipaste 同款「空心渐变锥形尖尾箭头 (ArrowStyle::HollowTapered)」：
/// 100% 共享 MarkupArrowGeometry.h 6 顶点 SSOT 轮廓，GDI+ 亚像素抗锯齿闭合圆角描边，内部 100% 镂空透明，
/// 完美支持柔和投影 (textShadow) 与独立外描边 (hasCustomOutline)。
void renderHollowTaperedArrow(cv::Mat& canvas, const MarkupElement& element) {
    if (canvas.empty()) return;
    ensureGdiplusStartup();

    const float strokeW = std::clamp(element.thickness, 1.0f, 32.0f);
    const FloatPoint2D tail{static_cast<float>(element.startPt.x), static_cast<float>(element.startPt.y)};
    const FloatPoint2D tip{static_cast<float>(element.endPt.x), static_cast<float>(element.endPt.y)};
    const auto mesh = arrow_geom::buildHollowTaperedArrowGeometry(tail, tip, strokeW);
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
        ? std::clamp(element.outlineThickness, 0.0f, 12.0f)
        : 0.0f;

    float minX = mesh.vertices[0].x, maxX = mesh.vertices[0].x;
    float minY = mesh.vertices[0].y, maxY = mesh.vertices[0].y;
    for (const auto& p : mesh.vertices) {
        minX = (std::min)(minX, p.x);
        maxX = (std::max)(maxX, p.x);
        minY = (std::min)(minY, p.y);
        maxY = (std::max)(maxY, p.y);
    }

    const int pad = (std::max)(12, static_cast<int>(std::ceil(strokeW + borderW * 2.0f)) + 10);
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
        // 1. 可选柔和投影（仅描边轮廓投影，绝不填充内部，保持 100% 内部镂空通透）
        if (element.textShadow) {
            const float shW = strokeW + (borderW > 0.05f ? borderW * 2.0f : 0.0f);
            const BYTE shA = static_cast<BYTE>(std::clamp(static_cast<int>(std::lround(72.0f * opScale)), 12, 96));
            Gdiplus::Pen shPen(Gdiplus::Color(shA, 12, 18, 30), shW);
            shPen.SetLineJoin(Gdiplus::LineJoinRound);
            shPen.SetStartCap(Gdiplus::LineCapRound);
            shPen.SetEndCap(Gdiplus::LineCapRound);
            g.TranslateTransform(2.0f, 3.0f);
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

    blendGdiPlusOverlayOntoCanvas(canvas, roi, overlay);
}

std::vector<cv::Point> generateRoundedRectContour(int x1, int y1, int x2, int y2, float radius) {
    int left = (std::min)(x1, x2);
    int top = (std::min)(y1, y2);
    int right = (std::max)(x1, x2);
    int bottom = (std::max)(y1, y2);
    int w = right - left;
    int h = bottom - top;

    float r = std::clamp(radius, 0.0f, static_cast<float>((std::min)(w, h)) * 0.5f);
    if (r <= 0.5f) {
        return { cv::Point(left, top), cv::Point(right, top), cv::Point(right, bottom), cv::Point(left, bottom) };
    }

    std::vector<cv::Point> pts;
    const int arcSegments = 8;

    auto addArc = [&](float cx, float cy, float startAngle, float endAngle) {
        for (int i = 0; i <= arcSegments; ++i) {
            float t = static_cast<float>(i) / arcSegments;
            float angle = startAngle + t * (endAngle - startAngle);
            pts.emplace_back(static_cast<int>(std::round(cx + r * std::cos(angle))),
                             static_cast<int>(std::round(cy + r * std::sin(angle))));
        }
    };

    addArc(right - r, top + r, -static_cast<float>(CV_PI) * 0.5f, 0.0f);
    addArc(right - r, bottom - r, 0.0f, static_cast<float>(CV_PI) * 0.5f);
    addArc(left + r, bottom - r, static_cast<float>(CV_PI) * 0.5f, static_cast<float>(CV_PI));
    addArc(left + r, top + r, static_cast<float>(CV_PI), static_cast<float>(CV_PI) * 1.5f);

    return pts;
}

void drawPatternedRect(cv::Mat& canvas, cv::Point p1, cv::Point p2, const cv::Scalar& color, int thick, LineStyle style, bool fill, float cornerRadius = 0.0f) {
    int x1 = (std::min)(p1.x, p2.x);
    int y1 = (std::min)(p1.y, p2.y);
    int x2 = (std::max)(p1.x, p2.x);
    int y2 = (std::max)(p1.y, p2.y);

    if (x2 <= x1 || y2 <= y1) return;

    const float fx = static_cast<float>(x1);
    const float fy = static_cast<float>(y1);
    const float fw = static_cast<float>(x2 - x1);
    const float fh = static_cast<float>(y2 - y1);

    if (cornerRadius <= 0.5f) {
        if (fill) {
            cv::rectangle(canvas, cv::Point(x1, y1), cv::Point(x2, y2), color, cv::FILLED);
        }
        if (style == LineStyle::Solid) {
            if (!fill || thick > 1) {
                cv::rectangle(canvas, cv::Point(x1, y1), cv::Point(x2, y2), color, thick, cv::LINE_AA);
            }
        } else if (style == LineStyle::Wavy) {
            if (!fill || thick > 1) {
                const auto fContour = dash_geom::buildRoundedRectFloatContour(fx, fy, fw, fh, 0.0f);
                drawPhaseLockedWavyOnCanvas(canvas, fContour, true, color, thick);
            }
        } else {
            if (!fill || thick > 1) {
                const auto dashRes = dash_geom::solveRectAdaptiveDash(
                    fx, fy, fw, fh, 0.0f, static_cast<float>((std::max)(1, thick)), style, 0.0f);
                drawAdaptiveDashOnCanvas(canvas, dashRes, color, thick);
            }
        }
    } else {
        auto contour = generateRoundedRectContour(x1, y1, x2, y2, cornerRadius);
        if (fill) {
            std::vector<std::vector<cv::Point>> polys = { contour };
            cv::fillPoly(canvas, polys, color, cv::LINE_AA);
        }
        if (!fill || thick > 1) {
            if (style == LineStyle::Solid) {
                cv::polylines(canvas, contour, true, color, thick, cv::LINE_AA);
            } else if (style == LineStyle::Wavy) {
                const auto fContour = dash_geom::buildRoundedRectFloatContour(fx, fy, fw, fh, cornerRadius, 10);
                drawPhaseLockedWavyOnCanvas(canvas, fContour, true, color, thick);
            } else {
                const auto dashRes = dash_geom::solveRectAdaptiveDash(
                    fx, fy, fw, fh, cornerRadius, static_cast<float>((std::max)(1, thick)), style, 0.0f);
                drawAdaptiveDashOnCanvas(canvas, dashRes, color, thick);
            }
        }
    }
}

void renderRotatedRectVector(cv::Mat& canvas,
                             const MarkupElement& element,
                             const cv::Rect& localBox,
                             bool doFill,
                             const cv::Scalar& fillCol,
                             bool doStroke,
                             const cv::Scalar& strokeCol,
                             float strokeWidth) {
    if (canvas.empty() || localBox.width <= 0 || localBox.height <= 0) return;

    const cv::Point2f worldCenter = transform2d::rectCenter(localBox);
    const float w = static_cast<float>(localBox.width);
    const float h = static_cast<float>(localBox.height);
    const float r = std::clamp(element.cornerRadius, 0.0f, (std::min)(w, h) * 0.5f);

    // 1. 实心填充与非波浪线型边框统一走 GDI+ 亚像素真矢量旋转路径（零锯齿、零位图二次模糊）
    const bool drawBorderByGdi = doStroke && (element.lineStyle != LineStyle::Wavy);
    if (doFill || drawBorderByGdi) {
        ensureGdiplusStartup();
        const int pad = (std::max)(8, static_cast<int>(std::ceil(strokeWidth * 2.0f)) + 6);
        const cv::Rect aabb = transform2d::computeWorldAabb(localBox, element.rotationDeg, pad) &
                              cv::Rect(0, 0, canvas.cols, canvas.rows);
        if (aabb.width > 0 && aabb.height > 0) {
            cv::Mat overlay(aabb.height, aabb.width, CV_8UC4, cv::Scalar(0, 0, 0, 0));
            {
                Gdiplus::Bitmap bmp(aabb.width, aabb.height, static_cast<INT>(overlay.step),
                                    PixelFormat32bppARGB, overlay.data);
                Gdiplus::Graphics g(&bmp);
                g.SetSmoothingMode(Gdiplus::SmoothingModeHighQuality);
                g.SetPixelOffsetMode(Gdiplus::PixelOffsetModeHighQuality);

                g.TranslateTransform(worldCenter.x - static_cast<float>(aabb.x),
                                     worldCenter.y - static_cast<float>(aabb.y));
                g.RotateTransform(element.rotationDeg);
                g.TranslateTransform(-w * 0.5f, -h * 0.5f);

                Gdiplus::GraphicsPath path;
                addGdiPlusRoundedRectPath(path, 0.0f, 0.0f, w, h, r);

                if (doFill) {
                    const BYTE fa = (fillCol[3] > 0.5) ? static_cast<BYTE>(std::clamp(fillCol[3], 1.0, 255.0)) : 255;
                    Gdiplus::SolidBrush fillBr(Gdiplus::Color(
                        fa,
                        static_cast<BYTE>(std::clamp(fillCol[2], 0.0, 255.0)),
                        static_cast<BYTE>(std::clamp(fillCol[1], 0.0, 255.0)),
                        static_cast<BYTE>(std::clamp(fillCol[0], 0.0, 255.0))));
                    g.FillPath(&fillBr, &path);
                }

                if (drawBorderByGdi && strokeWidth > 0.05f) {
                    const BYTE sa = (strokeCol[3] > 0.5) ? static_cast<BYTE>(std::clamp(strokeCol[3], 1.0, 255.0)) : 255;
                    const Gdiplus::Color gCol(
                        sa,
                        static_cast<BYTE>(std::clamp(strokeCol[2], 0.0, 255.0)),
                        static_cast<BYTE>(std::clamp(strokeCol[1], 0.0, 255.0)),
                        static_cast<BYTE>(std::clamp(strokeCol[0], 0.0, 255.0)));
                    const float sw = (std::max)(1.0f, strokeWidth);
                    if (element.lineStyle == LineStyle::Solid) {
                        Gdiplus::Pen pen(gCol, sw);
                        pen.SetLineJoin(Gdiplus::LineJoinRound);
                        pen.SetStartCap(Gdiplus::LineCapRound);
                        pen.SetEndCap(Gdiplus::LineCapRound);
                        g.DrawPath(&pen, &path);
                    } else {
                        const auto dashRes = dash_geom::solveRectAdaptiveDash(
                            0.0f, 0.0f, w, h, r, sw, element.lineStyle, 0.0f);
                        drawAdaptiveDashGdiPlus(g, dashRes, gCol, sw);
                    }
                }
            }
            blendGdiPlusOverlayOntoCanvas(canvas, aabb, overlay);
        }
    }

    // 2. 波浪线型旋转边框：将局部直角/圆角轮廓顶点精确旋入世界坐标，交由手绘波浪笔直绘
    if (doStroke && element.lineStyle == LineStyle::Wavy && strokeWidth > 0.05f) {
        const auto localContour = generateRoundedRectContour(
            localBox.x, localBox.y, localBox.x + localBox.width, localBox.y + localBox.height, r);
        std::vector<cv::Point> rotContour;
        rotContour.reserve(localContour.size());
        for (const auto& pt : localContour) {
            rotContour.push_back(transform2d::localToWorldInt(pt, worldCenter, element.rotationDeg));
        }
        drawPatternedPolyline(canvas, rotContour, true, strokeCol,
                              (std::max)(1, static_cast<int>(std::lround(strokeWidth))), LineStyle::Wavy);
    }
}

class RectangleHandler : public DefaultBoxHandler {
public:
    void render(cv::Mat& canvas, const MarkupElement& element) const override {
        auto color = element.color.toCvScalar();
        int thick = (std::max)(1, static_cast<int>(element.thickness));

        if (transform2d::isRotated(element.rotationDeg)) {
            const cv::Rect localBox = getBoundingBox(element);
            if (localBox.width <= 0 || localBox.height <= 0) return;
            const bool customBorder = element.fill && (element.hasCustomOutline || !element.textOutlineColor.isAuto());
            if (customBorder) {
                const float outW = element.hasCustomOutline ? element.outlineThickness : element.thickness;
                const cv::Scalar borderCol = !element.textOutlineColor.isAuto()
                    ? element.textOutlineColor.toCvScalar()
                    : color;
                renderRotatedRectVector(canvas, element, localBox, true, color, outW > 0.05f, borderCol, outW);
            } else {
                const bool doStroke = !element.fill || thick > 1 || element.lineStyle != LineStyle::Solid;
                renderRotatedRectVector(canvas, element, localBox, element.fill, color, doStroke, color, static_cast<float>(thick));
            }
            return;
        }

        if (element.fill && (element.hasCustomOutline || !element.textOutlineColor.isAuto())) {
            // 1. 先绘制实心填充底面 (thick=1 且 Solid 仅做内部填充)
            int x1 = (std::min)(element.startPt.x, element.endPt.x);
            int y1 = (std::min)(element.startPt.y, element.endPt.y);
            int x2 = (std::max)(element.startPt.x, element.endPt.x);
            int y2 = (std::max)(element.startPt.y, element.endPt.y);
            if (x2 <= x1 || y2 <= y1) return;
            if (element.cornerRadius <= 0.5f) {
                cv::rectangle(canvas, cv::Point(x1, y1), cv::Point(x2, y2), color, cv::FILLED);
            } else {
                auto contour = generateRoundedRectContour(x1, y1, x2, y2, element.cornerRadius);
                std::vector<std::vector<cv::Point>> polys = { contour };
                cv::fillPoly(canvas, polys, color, cv::LINE_AA);
            }
            // 2. 再按独立边框粗细与边框颜色绘制外框（outlineThickness <= 0.05f 时为纯色无边框块）
            const float outW = element.hasCustomOutline ? element.outlineThickness : element.thickness;
            if (outW > 0.05f) {
                const int borderThick = (std::max)(1, static_cast<int>(std::lround(outW)));
                const cv::Scalar borderCol = !element.textOutlineColor.isAuto()
                    ? element.textOutlineColor.toCvScalar()
                    : color;
                drawPatternedRect(canvas, element.startPt, element.endPt, borderCol, borderThick, element.lineStyle, false, element.cornerRadius);
            }
            return;
        }
        drawPatternedRect(canvas, element.startPt, element.endPt, color, thick, element.lineStyle, element.fill, element.cornerRadius);
    }

    HitArea hitTest(const MarkupElement& element, cv::Point pt, int padding) const override {
        const float fallbackScale = (element.dpiScale > 0.0f) ? element.dpiScale : 1.0f;
        return hitTest(element, pt, padding, fallbackScale);
    }

    HitArea hitTest(const MarkupElement& element, cv::Point pt, int padding, float handleScale) const override {
        const cv::Rect bbox = getBoundingBox(element);
        const cv::Point2f center = transform2d::rectCenter(bbox);
        const cv::Point2f localPtF = transform2d::isRotated(element.rotationDeg)
            ? transform2d::worldToLocal(cv::Point2f(static_cast<float>(pt.x), static_cast<float>(pt.y)), center, element.rotationDeg)
            : cv::Point2f(static_cast<float>(pt.x), static_cast<float>(pt.y));
        const cv::Point localPt(static_cast<int>(std::lround(localPtF.x)), static_cast<int>(std::lround(localPtF.y)));

        if (element.isActive) {
            // 1. 优先检测激活态棒棒糖旋转柄 + 8 方向拉伸手柄 + 隐形外角旋转环带
            HitArea handleHit = hitTestHandles(element, pt, padding);
            if (handleHit != HitArea::None) return handleHit;

            // 2. 检测内角圆角调节手柄（与 Direct2D 渲染共享像素圆角 + handleScale 单一事实源）
            const float effectiveHandleScale = (handleScale > 0.0f)
                ? handleScale
                : (element.dpiScale > 0.0f ? element.dpiScale : 1.0f);
            const float w = static_cast<float>(bbox.width);
            const float h = static_cast<float>(bbox.height);
            if (CornerRadiusHelper::canShowHandles(w, h, effectiveHandleScale, 40.0f)) {
                const int hitIdx = CornerRadiusHelper::hitTestHandlesForPixelRadius(
                    static_cast<float>(bbox.x), static_cast<float>(bbox.y),
                    static_cast<float>(bbox.x + bbox.width), static_cast<float>(bbox.y + bbox.height),
                    element.cornerRadius,
                    localPtF.x, localPtF.y,
                    effectiveHandleScale,
                    CornerRadiusHelper::kDirectHoverRadiusLogical * effectiveHandleScale,
                    false);
                if (hitIdx >= 0) {
                    return HitArea::CornerRadius;
                }
            }
        }

        int p = (std::max)(padding, 6);
        if (!element.fill) {
            cv::Rect outer(bbox.x - p, bbox.y - p, bbox.width + p * 2, bbox.height + p * 2);
            cv::Rect inner(bbox.x + p, bbox.y + p, (std::max)(0, bbox.width - p * 2), (std::max)(0, bbox.height - p * 2));
            if (outer.contains(localPt) && !inner.contains(localPt)) {
                return HitArea::Body;
            }
            return HitArea::None;
        }
        cv::Rect filledBox(bbox.x - p, bbox.y - p, bbox.width + p * 2, bbox.height + p * 2);
        if (filledBox.contains(localPt)) return HitArea::Body;
        return HitArea::None;
    }

    void resize(MarkupElement& element, int dx, int dy, HitArea handle) const override {
        if (handle == HitArea::CornerRadius) {
            int x1 = (std::min)(element.startPt.x, element.endPt.x);
            int y1 = (std::min)(element.startPt.y, element.endPt.y);
            int x2 = (std::max)(element.startPt.x, element.endPt.x);
            int y2 = (std::max)(element.startPt.y, element.endPt.y);
            float w = static_cast<float>(x2 - x1);
            float h = static_cast<float>(y2 - y1);
            float maxR = (std::min)(w, h) * 0.5f;
            element.cornerRadius = CornerRadiusHelper::applyIncrementalDrag(
                element.cornerRadius, static_cast<float>(dx), static_cast<float>(dy), 1.0f, 1.0f, maxR);
        } else {
            DefaultBoxHandler::resize(element, dx, dy, handle);
            int w = element.endPt.x - element.startPt.x;
            int h = element.endPt.y - element.startPt.y;
            float maxR = (std::min)(w, h) * 0.5f;
            if (element.cornerRadius > maxR) {
                element.cornerRadius = maxR;
            }
        }
        LOG_DEBUG("MarkupEngine: RectangleHandler::resize handle={}, dx={}, dy={}, radius={:.1f}",
                  static_cast<int>(handle), dx, dy, element.cornerRadius);
    }

    void renderActiveHandles(cv::Mat& canvas, const MarkupElement& element) const override {
        // 仅绘制外围 8 个标准缩放控制点；内角圆角微晶手柄统一交由 CaptureRenderer 在 Direct2D 层按近场感应渐显绘制
        DefaultBoxHandler::renderActiveHandles(canvas, element);
    }
};

double pointToPolylineMinDistance(const std::vector<cv::Point>& pts, cv::Point pt) {
    if (pts.empty()) return 1e9;
    if (pts.size() == 1) {
        return std::hypot(pt.x - pts[0].x, pt.y - pts[0].y);
    }
    double minDist = 1e9;
    for (size_t i = 1; i < pts.size(); ++i) {
        const double dx = pts[i].x - pts[i - 1].x;
        const double dy = pts[i].y - pts[i - 1].y;
        const double lenSq = dx * dx + dy * dy;
        double d = 0.0;
        if (lenSq < 1e-6) {
            d = std::hypot(pt.x - pts[i - 1].x, pt.y - pts[i - 1].y);
        } else {
            const double t = std::clamp(((pt.x - pts[i - 1].x) * dx + (pt.y - pts[i - 1].y) * dy) / lenSq, 0.0, 1.0);
            const double px = pts[i - 1].x + t * dx;
            const double py = pts[i - 1].y + t * dy;
            d = std::hypot(pt.x - px, pt.y - py);
        }
        if (d < minDist) {
            minDist = d;
        }
    }
    return minDist;
}

class LineHandler : public IMarkupToolHandler {
public:
    cv::Rect getBoundingBox(const MarkupElement& element) const override {
        if (!element.textSpans.empty()) {
            int minX = INT_MAX, minY = INT_MAX, maxX = INT_MIN, maxY = INT_MIN;
            for (const auto& sp : element.textSpans) {
                if (sp.width <= 0 || sp.height <= 0) continue;
                minX = (std::min)(minX, sp.x - 2);
                minY = (std::min)(minY, sp.y);
                maxX = (std::max)(maxX, sp.x + sp.width + 2);
                maxY = (std::max)(maxY, sp.y + sp.height + 6);
            }
            if (minX < maxX && minY < maxY) {
                return cv::Rect(minX, minY, maxX - minX, maxY - minY);
            }
        }
        int x1 = (std::min)(element.startPt.x, element.endPt.x);
        int y1 = (std::min)(element.startPt.y, element.endPt.y);
        int x2 = (std::max)(element.startPt.x, element.endPt.x);
        int y2 = (std::max)(element.startPt.y, element.endPt.y);
        const auto pathPts = (element.isMultiPoint || element.smoothCurve || element.penPoints.size() >= 3)
            ? buildLineOrCurvePath(element)
            : element.penPoints;
        for (const auto& pt : pathPts) {
            x1 = (std::min)(x1, pt.x);
            y1 = (std::min)(y1, pt.y);
            x2 = (std::max)(x2, pt.x);
            y2 = (std::max)(y2, pt.y);
        }
        int pad = (std::max)(1, static_cast<int>(std::ceil(element.thickness / 2.0f)));
        if (element.lineStyle == LineStyle::Wavy) {
            pad = (std::max)(pad, static_cast<int>(std::ceil(element.thickness * 1.4f + 3.0f)));
        }
        if (element.hasCustomCaps && (element.startCap != LineCapStyle::None || element.endCap != LineCapStyle::None)) {
            pad = (std::max)(pad, static_cast<int>(std::ceil(element.thickness * 2.5f)));
        }
        x1 -= pad; y1 -= pad;
        x2 += pad; y2 += pad;
        return cv::Rect(x1, y1, x2 - x1, y2 - y1);
    }

    HitArea hitTest(const MarkupElement& element, cv::Point pt, int padding) const override {
        if (!element.textSpans.empty()) {
            if (element.isActive) {
                const int hw = HandleGeometry::scaledHandleHitHalfSize(element.dpiScale, padding);
                const HitArea h = HandleGeometry::hitTestHandles(getBoundingBox(element), pt, hw);
                if (h != HitArea::None) return h;
            }
            const int pad = (std::max)(4, padding);
            for (const auto& sp : element.textSpans) {
                if (sp.width <= 0 || sp.height <= 0) continue;
                const cv::Rect band(sp.x - pad, sp.y + sp.height / 2 - pad,
                                    sp.width + pad * 2, sp.height / 2 + pad * 2 + 6);
                if (band.contains(pt)) return HitArea::Body;
            }
            return HitArea::None;
        }
        if (element.isActive) {
            const int hw = HandleGeometry::scaledHandleHitHalfSize(element.dpiScale, (std::max)(8, padding));
            if (element.isMultiPoint && element.penPoints.size() >= 2) {
                for (size_t i = element.penPoints.size(); i-- > 0;) {
                    const auto& v = element.penPoints[i];
                    cv::Rect hv(v.x - hw, v.y - hw, hw * 2, hw * 2);
                    if (hv.contains(pt)) {
                        return makeVertexHitArea(i);
                    }
                }
            } else {
                cv::Rect h1(element.startPt.x - hw, element.startPt.y - hw, hw * 2, hw * 2);
                if (h1.contains(pt)) return HitArea::LT;
                cv::Rect h2(element.endPt.x - hw, element.endPt.y - hw, hw * 2, hw * 2);
                if (h2.contains(pt)) return HitArea::RB;
                if (std::hypot(element.endPt.x - element.startPt.x, element.endPt.y - element.startPt.y) >= 28.0) {
                    const cv::Point midH = getArrowOrLineCurveHandle(element);
                    cv::Rect hm(midH.x - hw, midH.y - hw, hw * 2, hw * 2);
                    if (hm.contains(pt)) return HitArea::T;
                }
            }
        }
        double dist = 0.0;
        if (element.isMultiPoint || element.smoothCurve || element.penPoints.size() >= 3) {
            dist = pointToPolylineMinDistance(buildLineOrCurvePath(element), pt);
        } else {
            double dx = element.endPt.x - element.startPt.x;
            double dy = element.endPt.y - element.startPt.y;
            double lenSq = dx * dx + dy * dy;
            if (lenSq < 1e-6) {
                dist = std::hypot(pt.x - element.startPt.x, pt.y - element.startPt.y);
            } else {
                double t = std::clamp(((pt.x - element.startPt.x) * dx + (pt.y - element.startPt.y) * dy) / lenSq, 0.0, 1.0);
                double px = element.startPt.x + t * dx;
                double py = element.startPt.y + t * dy;
                dist = std::hypot(pt.x - px, pt.y - py);
            }
        }
        double tol = (std::max)(static_cast<double>(padding), static_cast<double>(element.thickness) * 0.5 + 6.0);
        if (dist <= tol) return HitArea::Body;
        return HitArea::None;
    }

    void resize(MarkupElement& element, int dx, int dy, HitArea handle) const override {
        if (!element.textSpans.empty()) {
            const cv::Rect oldBox = getBoundingBox(element);
            const cv::Rect newBox = HandleGeometry::computeResizedRect(oldBox, dx, dy, handle, 12, 8);
            const double sx = (oldBox.width > 1) ? (static_cast<double>(newBox.width) / oldBox.width) : 1.0;
            const double sy = (oldBox.height > 1) ? (static_cast<double>(newBox.height) / oldBox.height) : 1.0;
            for (auto& sp : element.textSpans) {
                const int nx = newBox.x + static_cast<int>(std::round((sp.x - oldBox.x) * sx));
                const int ny = newBox.y + static_cast<int>(std::round((sp.y - oldBox.y) * sy));
                const int nw = (std::max)(4, static_cast<int>(std::round(sp.width * sx)));
                const int nh = (std::max)(4, static_cast<int>(std::round(sp.height * sy)));
                sp = cv::Rect(nx, ny, nw, nh);
            }
            element.startPt = cv::Point(newBox.x, newBox.y);
            element.endPt = cv::Point(newBox.x + newBox.width, newBox.y + newBox.height);
            return;
        }
        if (element.isMultiPoint && isVertexHitArea(handle)) {
            const size_t idx = vertexIndexFromHitArea(handle);
            if (idx < element.penPoints.size()) {
                element.penPoints[idx].x += dx;
                element.penPoints[idx].y += dy;
                element.startPt = element.penPoints.front();
                element.endPt = element.penPoints.back();
            }
            return;
        }
        if (handle == HitArea::T) {
            const cv::Point curMid = getArrowOrLineCurveHandle(element);
            const cv::Point newMid(curMid.x + dx, curMid.y + dy);
            const cv::Point ctrlPt(
                static_cast<int>(std::lround(2.0f * newMid.x - 0.5f * (element.startPt.x + element.endPt.x))),
                static_cast<int>(std::lround(2.0f * newMid.y - 0.5f * (element.startPt.y + element.endPt.y))));
            element.smoothCurve = true;
            element.penPoints = { element.startPt, ctrlPt, element.endPt };
            return;
        }
        switch (handle) {
            case HitArea::LT:
            case HitArea::L:
            case HitArea::LB:
                element.startPt.x += dx;
                element.startPt.y += dy;
                if (element.penPoints.size() == 3) {
                    element.penPoints[0] = element.startPt;
                    element.penPoints[1].x += static_cast<int>(std::lround(static_cast<double>(dx) * 0.5));
                    element.penPoints[1].y += static_cast<int>(std::lround(static_cast<double>(dy) * 0.5));
                }
                break;
            case HitArea::RB:
            case HitArea::B:
            case HitArea::R:
            case HitArea::RT:
                element.endPt.x += dx;
                element.endPt.y += dy;
                if (element.penPoints.size() == 3) {
                    element.penPoints[2] = element.endPt;
                    element.penPoints[1].x += static_cast<int>(std::lround(static_cast<double>(dx) * 0.5));
                    element.penPoints[1].y += static_cast<int>(std::lround(static_cast<double>(dy) * 0.5));
                }
                break;
            default: break;
        }
    }

    void render(cv::Mat& canvas, const MarkupElement& element) const override {
        if (!element.textSpans.empty()) {
            renderTextSpansUnderlineImpl(canvas, element.textSpans, element.color,
                                         element.lineStyle, element.thickness);
            return;
        }
        if (element.isMultiPoint || element.hasCustomCaps || element.smoothCurve || element.penPoints.size() >= 3) {
            const LineCapStyle sCap = element.hasCustomCaps ? element.startCap : LineCapStyle::None;
            const LineCapStyle eCap = element.hasCustomCaps ? element.endCap : LineCapStyle::None;
            renderLineWithEndpointCaps(canvas, element, sCap, eCap);
            return;
        }
        auto color = element.color.toCvScalar();
        int thick = (std::max)(1, static_cast<int>(element.thickness));
        drawPatternedLine(canvas, element.startPt, element.endPt, color, thick, element.lineStyle);
    }

    void renderActiveHandles(cv::Mat& canvas, const MarkupElement& element) const override {
        if (!element.textSpans.empty()) {
            const int hw = HandleGeometry::scaledHandleVisualHalfSize(element.dpiScale, 5);
            HandleGeometry::renderBoxHandles(canvas, getBoundingBox(element), cv::Scalar(255, 140, 0), hw);
            return;
        }
        cv::Scalar activeColor(255, 140, 0); // Azure/Blue
        if (element.isMultiPoint || element.smoothCurve || element.penPoints.size() >= 3) {
            drawPatternedPolyline(canvas, buildLineOrCurvePath(element), false, activeColor, 1, LineStyle::Dashed);
        } else {
            drawPatternedLine(canvas, element.startPt, element.endPt, activeColor, 1, LineStyle::Dashed);
        }
        const int r = HandleGeometry::scaledHandleVisualHalfSize(element.dpiScale, 5);
        if (element.isMultiPoint && element.penPoints.size() >= 2) {
            for (size_t i = 0; i < element.penPoints.size(); ++i) {
                const auto& pt = element.penPoints[i];
                cv::circle(canvas, pt, r + 1, cv::Scalar(255, 255, 255), cv::FILLED, cv::LINE_AA);
                if (i > 0 && i + 1 < element.penPoints.size()) {
                    cv::circle(canvas, pt, r - 2, cv::Scalar(246, 130, 59), cv::FILLED, cv::LINE_AA);
                }
                cv::circle(canvas, pt, r + 1, activeColor, 1, cv::LINE_AA);
            }
            return;
        }
        cv::Point handles[2] = { element.startPt, element.endPt };
        for (const auto& pt : handles) {
            cv::circle(canvas, pt, r + 1, cv::Scalar(255, 255, 255), cv::FILLED, cv::LINE_AA);
            cv::circle(canvas, pt, r + 1, activeColor, 1, cv::LINE_AA);
        }
        if (std::hypot(element.endPt.x - element.startPt.x, element.endPt.y - element.startPt.y) >= 28.0) {
            const cv::Point midH = getArrowOrLineCurveHandle(element);
            cv::circle(canvas, midH, r + 1, cv::Scalar(255, 255, 255), cv::FILLED, cv::LINE_AA);
            cv::circle(canvas, midH, r - 1, cv::Scalar(36, 190, 251), cv::FILLED, cv::LINE_AA);
            cv::circle(canvas, midH, r + 1, activeColor, 1, cv::LINE_AA);
        }
    }
};

class ArrowHandler : public IMarkupToolHandler {
public:
    static std::vector<cv::Point> sampleArrowSpineCv(const MarkupElement& element) {
        if (element.arrowStyle == ArrowStyle::SweepFade) {
            const auto pts = resolveSweepFadePoints(element);
            const auto sp = arrow_geom::sampleQuadraticBezier(pts[0], pts[1], pts[2], 32);
            std::vector<cv::Point> out;
            out.reserve(sp.size());
            for (const auto& p : sp) out.emplace_back(static_cast<int>(std::lround(p.x)), static_cast<int>(std::lround(p.y)));
            return out;
        }
        if (element.arrowStyle == ArrowStyle::CubicRibbon) {
            const auto pts = resolveCubicRibbonPoints(element);
            const auto sp = arrow_geom::sampleCubicBezier(pts[0], pts[1], pts[2], pts[3], 36);
            std::vector<cv::Point> out;
            out.reserve(sp.size());
            for (const auto& p : sp) out.emplace_back(static_cast<int>(std::lround(p.x)), static_cast<int>(std::lround(p.y)));
            return out;
        }
        return (element.smoothCurve || element.penPoints.size() >= 3)
            ? buildLineOrCurvePath(element)
            : std::vector<cv::Point>{ element.startPt, element.endPt };
    }

    cv::Rect getBoundingBox(const MarkupElement& element) const override {
        if (element.arrowStyle == ArrowStyle::HollowTapered) {
            const auto mesh = arrow_geom::buildHollowTaperedArrowGeometry(
                {static_cast<float>(element.startPt.x), static_cast<float>(element.startPt.y)},
                {static_cast<float>(element.endPt.x), static_cast<float>(element.endPt.y)},
                element.thickness);
            if (mesh.valid) {
                float minX = mesh.vertices[0].x, maxX = mesh.vertices[0].x;
                float minY = mesh.vertices[0].y, maxY = mesh.vertices[0].y;
                for (const auto& v : mesh.vertices) {
                    minX = (std::min)(minX, v.x);
                    maxX = (std::max)(maxX, v.x);
                    minY = (std::min)(minY, v.y);
                    maxY = (std::max)(maxY, v.y);
                }
                const float outlinePad = (element.hasCustomOutline && element.outlineThickness > 0.05f)
                    ? element.outlineThickness : 0.0f;
                const int pad = (std::max)(8, static_cast<int>(std::ceil(mesh.strokeWidth * 0.6f + outlinePad)) + 6);
                const int ix1 = static_cast<int>(std::floor(minX)) - pad;
                const int iy1 = static_cast<int>(std::floor(minY)) - pad;
                const int ix2 = static_cast<int>(std::ceil(maxX)) + pad;
                const int iy2 = static_cast<int>(std::ceil(maxY)) + pad;
                return cv::Rect(ix1, iy1, (std::max)(1, ix2 - ix1), (std::max)(1, iy2 - iy1));
            }
        }
        int x1 = (std::min)(element.startPt.x, element.endPt.x);
        int y1 = (std::min)(element.startPt.y, element.endPt.y);
        int x2 = (std::max)(element.startPt.x, element.endPt.x);
        int y2 = (std::max)(element.startPt.y, element.endPt.y);
        const auto pathPts = sampleArrowSpineCv(element);
        for (const auto& pt : pathPts) {
            x1 = (std::min)(x1, pt.x);
            y1 = (std::min)(y1, pt.y);
            x2 = (std::max)(x2, pt.x);
            y2 = (std::max)(y2, pt.y);
        }
        for (const auto& pt : element.penPoints) {
            x1 = (std::min)(x1, pt.x);
            y1 = (std::min)(y1, pt.y);
            x2 = (std::max)(x2, pt.x);
            y2 = (std::max)(y2, pt.y);
        }
        const bool isStyledCurved = (element.arrowStyle == ArrowStyle::SweepFade ||
                                     element.arrowStyle == ArrowStyle::CubicRibbon);
        int pad = (std::max)(isStyledCurved ? 26 : 18,
                             static_cast<int>(std::ceil(element.thickness * (isStyledCurved ? 4.2f : 3.2f))));
        x1 -= pad; y1 -= pad;
        x2 += pad; y2 += pad;
        return cv::Rect(x1, y1, x2 - x1, y2 - y1);
    }

    HitArea hitTest(const MarkupElement& element, cv::Point pt, int padding) const override {
        if (element.isActive) {
            const int hw = HandleGeometry::scaledHandleHitHalfSize(element.dpiScale, (std::max)(8, padding));
            if (element.arrowStyle == ArrowStyle::CubicRibbon) {
                const auto pts = resolveCubicRibbonPoints(element);
                // 优先命中两颗绿色三次贝塞尔切线控制柄 C1 / C2，再命中起终点白底锚点 P0 / P3
                for (int idx : {1, 2}) {
                    const cv::Point cp(static_cast<int>(std::lround(pts[idx].x)), static_cast<int>(std::lround(pts[idx].y)));
                    if (std::hypot(pt.x - cp.x, pt.y - cp.y) <= static_cast<double>(hw + 2)) {
                        return makeVertexHitArea(static_cast<size_t>(idx));
                    }
                }
                if (std::hypot(pt.x - element.startPt.x, pt.y - element.startPt.y) <= static_cast<double>(hw + 1)) {
                    return HitArea::LT;
                }
                if (std::hypot(pt.x - element.endPt.x, pt.y - element.endPt.y) <= static_cast<double>(hw + 1)) {
                    return HitArea::RB;
                }
            } else if (element.arrowStyle == ArrowStyle::SweepFade) {
                const auto pts = resolveSweepFadePoints(element);
                const FloatPoint2D midF = arrow_geom::evalQuadraticBezier(pts[0], pts[1], pts[2], 0.5f);
                const cv::Point midH(static_cast<int>(std::lround(midF.x)), static_cast<int>(std::lround(midF.y)));
                if (std::hypot(pt.x - midH.x, pt.y - midH.y) <= static_cast<double>(hw + 2)) {
                    return HitArea::T;
                }
                if (std::hypot(pt.x - element.startPt.x, pt.y - element.startPt.y) <= static_cast<double>(hw + 1)) {
                    return HitArea::LT;
                }
                if (std::hypot(pt.x - element.endPt.x, pt.y - element.endPt.y) <= static_cast<double>(hw + 1)) {
                    return HitArea::RB;
                }
            } else if (element.arrowStyle == ArrowStyle::HollowTapered) {
                cv::Rect h1(element.startPt.x - hw, element.startPt.y - hw, hw * 2, hw * 2);
                if (h1.contains(pt)) return HitArea::LT; // Tail handle
                cv::Rect h2(element.endPt.x - hw, element.endPt.y - hw, hw * 2, hw * 2);
                if (h2.contains(pt)) return HitArea::RB; // Tip handle
            } else {
                cv::Rect h1(element.startPt.x - hw, element.startPt.y - hw, hw * 2, hw * 2);
                if (h1.contains(pt)) return HitArea::LT; // Tail handle
                cv::Rect h2(element.endPt.x - hw, element.endPt.y - hw, hw * 2, hw * 2);
                if (h2.contains(pt)) return HitArea::RB; // Tip handle
                if (std::hypot(element.endPt.x - element.startPt.x, element.endPt.y - element.startPt.y) >= 28.0) {
                    const cv::Point midH = getArrowOrLineCurveHandle(element);
                    cv::Rect hm(midH.x - hw, midH.y - hw, hw * 2, hw * 2);
                    if (hm.contains(pt)) return HitArea::T; // Curve bend handle
                }
            }
        }

        if (element.arrowStyle == ArrowStyle::HollowTapered) {
            const auto mesh = arrow_geom::buildHollowTaperedArrowGeometry(
                {static_cast<float>(element.startPt.x), static_cast<float>(element.startPt.y)},
                {static_cast<float>(element.endPt.x), static_cast<float>(element.endPt.y)},
                element.thickness);
            const double tol = (std::max)(static_cast<double>(padding),
                                          static_cast<double>(element.thickness) * 0.5 + 6.0);
            if (mesh.valid) {
                bool inside = false;
                const float edgeDist = arrow_geom::distanceToHollowTaperedOutline(
                    {static_cast<float>(pt.x), static_cast<float>(pt.y)}, mesh.vertices, inside);
                if (inside || static_cast<double>(edgeDist) <= tol) {
                    return HitArea::Body;
                }
                return HitArea::None;
            }
            const double dist = std::hypot(pt.x - element.startPt.x, pt.y - element.startPt.y);
            return (dist <= tol) ? HitArea::Body : HitArea::None;
        }

        const bool isStyledCurved = (element.arrowStyle == ArrowStyle::SweepFade ||
                                     element.arrowStyle == ArrowStyle::CubicRibbon);
        double dist = 0.0;
        if (isStyledCurved || element.smoothCurve || element.penPoints.size() >= 3) {
            dist = pointToPolylineMinDistance(sampleArrowSpineCv(element), pt);
        } else {
            double dx = element.endPt.x - element.startPt.x;
            double dy = element.endPt.y - element.startPt.y;
            double lenSq = dx * dx + dy * dy;
            if (lenSq < 1e-6) {
                dist = std::hypot(pt.x - element.startPt.x, pt.y - element.startPt.y);
            } else {
                double t = std::clamp(((pt.x - element.startPt.x) * dx + (pt.y - element.startPt.y) * dy) / lenSq, 0.0, 1.0);
                double px = element.startPt.x + t * dx;
                double py = element.startPt.y + t * dy;
                dist = std::hypot(pt.x - px, pt.y - py);
            }
        }

        double headLen = (std::max)(isStyledCurved ? 22.0 : 14.0,
                                    static_cast<double>(element.thickness) * (isStyledCurved ? 5.0 : 3.5));
        double distTip = std::hypot(pt.x - element.endPt.x, pt.y - element.endPt.y);
        if (distTip <= headLen) {
            return HitArea::Body;
        }
        if (!isStyledCurved &&
            (element.arrowStyle == ArrowStyle::DoubleEnded ||
             (element.hasCustomCaps && element.startCap != LineCapStyle::None))) {
            double distStart = std::hypot(pt.x - element.startPt.x, pt.y - element.startPt.y);
            if (distStart <= headLen) {
                return HitArea::Body;
            }
        }

        double tol = (std::max)(static_cast<double>(padding),
                                static_cast<double>(element.thickness) * (isStyledCurved ? 2.4 : 0.5) + (isStyledCurved ? 10.0 : 8.0));
        if (dist <= tol) return HitArea::Body;
        return HitArea::None;
    }

    void resize(MarkupElement& element, int dx, int dy, HitArea handle) const override {
        if (element.arrowStyle == ArrowStyle::CubicRibbon) {
            const auto resolved = resolveCubicRibbonPoints(element);
            if (element.penPoints.size() != 4) {
                element.penPoints = {
                    cv::Point(static_cast<int>(std::lround(resolved[0].x)), static_cast<int>(std::lround(resolved[0].y))),
                    cv::Point(static_cast<int>(std::lround(resolved[1].x)), static_cast<int>(std::lround(resolved[1].y))),
                    cv::Point(static_cast<int>(std::lround(resolved[2].x)), static_cast<int>(std::lround(resolved[2].y))),
                    cv::Point(static_cast<int>(std::lround(resolved[3].x)), static_cast<int>(std::lround(resolved[3].y)))
                };
            }
            if (isVertexHitArea(handle)) {
                const size_t idx = vertexIndexFromHitArea(handle);
                if (idx == 1 || idx == 2) {
                    cv::Point nextPt(element.penPoints[idx].x + dx, element.penPoints[idx].y + dy);
                    // 按住 Shift 磁吸水平/垂直切线方向，轻松拉出精准 90°/0° 工程 S 弯
                    if ((GetKeyState(VK_SHIFT) & 0x8000) != 0) {
                        const cv::Point anchor = (idx == 1) ? element.startPt : element.endPt;
                        if (std::abs(nextPt.x - anchor.x) >= std::abs(nextPt.y - anchor.y)) {
                            nextPt.y = anchor.y;
                        } else {
                            nextPt.x = anchor.x;
                        }
                    }
                    element.penPoints[idx] = nextPt;
                    element.smoothCurve = true;
                }
                return;
            }
            if (handle == HitArea::LT || handle == HitArea::L || handle == HitArea::LB) {
                element.startPt.x += dx;
                element.startPt.y += dy;
                element.penPoints[0] = element.startPt;
                element.penPoints[1].x += dx;
                element.penPoints[1].y += dy;
                return;
            }
            if (handle == HitArea::RB || handle == HitArea::B || handle == HitArea::R || handle == HitArea::RT) {
                element.endPt.x += dx;
                element.endPt.y += dy;
                element.penPoints[3] = element.endPt;
                element.penPoints[2].x += dx;
                element.penPoints[2].y += dy;
                return;
            }
            return;
        }

        if (handle == HitArea::T) {
            cv::Point curMid;
            if (element.arrowStyle == ArrowStyle::SweepFade) {
                const auto pts = resolveSweepFadePoints(element);
                const FloatPoint2D midF = arrow_geom::evalQuadraticBezier(pts[0], pts[1], pts[2], 0.5f);
                curMid = cv::Point(static_cast<int>(std::lround(midF.x)), static_cast<int>(std::lround(midF.y)));
            } else {
                curMid = getArrowOrLineCurveHandle(element);
            }
            const cv::Point newMid(curMid.x + dx, curMid.y + dy);
            const cv::Point ctrlPt(
                static_cast<int>(std::lround(2.0f * newMid.x - 0.5f * (element.startPt.x + element.endPt.x))),
                static_cast<int>(std::lround(2.0f * newMid.y - 0.5f * (element.startPt.y + element.endPt.y))));
            element.smoothCurve = true;
            element.penPoints = { element.startPt, ctrlPt, element.endPt };
            return;
        }
        switch (handle) {
            case HitArea::LT:
            case HitArea::L:
            case HitArea::LB:
                element.startPt.x += dx;
                element.startPt.y += dy;
                if (element.penPoints.size() == 3) {
                    element.penPoints[0] = element.startPt;
                    element.penPoints[1].x += static_cast<int>(std::lround(static_cast<double>(dx) * 0.5));
                    element.penPoints[1].y += static_cast<int>(std::lround(static_cast<double>(dy) * 0.5));
                }
                break;
            case HitArea::RB:
            case HitArea::B:
            case HitArea::R:
            case HitArea::RT:
                element.endPt.x += dx;
                element.endPt.y += dy;
                if (element.penPoints.size() == 3) {
                    element.penPoints[2] = element.endPt;
                    element.penPoints[1].x += static_cast<int>(std::lround(static_cast<double>(dx) * 0.5));
                    element.penPoints[1].y += static_cast<int>(std::lround(static_cast<double>(dy) * 0.5));
                }
                break;
            default: break;
        }
    }

    void renderActiveHandles(cv::Mat& canvas, const MarkupElement& element) const override {
        const int r = HandleGeometry::scaledHandleVisualHalfSize(element.dpiScale, 5);

        if (element.arrowStyle == ArrowStyle::CubicRibbon) {
            // 1:1 复刻图一第 4 种箭头专业控制手柄：轻灰细虚线切线拉杆 + 白底锚点 + 两颗醒目翡翠绿控制柄
            const auto pts = resolveCubicRibbonPoints(element);
            const cv::Point p0(static_cast<int>(std::lround(pts[0].x)), static_cast<int>(std::lround(pts[0].y)));
            const cv::Point c1(static_cast<int>(std::lround(pts[1].x)), static_cast<int>(std::lround(pts[1].y)));
            const cv::Point c2(static_cast<int>(std::lround(pts[2].x)), static_cast<int>(std::lround(pts[2].y)));
            const cv::Point p3(static_cast<int>(std::lround(pts[3].x)), static_cast<int>(std::lround(pts[3].y)));

            const cv::Scalar leverGray(138, 128, 118); // BGR 中性灰虚线拉杆
            drawPatternedLine(canvas, p0, c1, leverGray, 1, LineStyle::Dashed);
            drawPatternedLine(canvas, p3, c2, leverGray, 1, LineStyle::Dashed);

            // 起终点白底深边空心圆锚点
            for (const cv::Point& ep : { p0, p3 }) {
                cv::circle(canvas, ep, r + 1, cv::Scalar(255, 255, 255), cv::FILLED, cv::LINE_AA);
                cv::circle(canvas, ep, r + 1, cv::Scalar(48, 52, 62), 1, cv::LINE_AA);
            }
            // 两颗醒目翡翠绿控制柄 C1 / C2
            const cv::Scalar greenFill(68, 214, 116);   // BGR #74D644 亮翠绿
            const cv::Scalar greenRim(34, 118, 52);     // BGR 深绿精细外环
            for (const cv::Point& cp : { c1, c2 }) {
                cv::circle(canvas, cp, r + 1, cv::Scalar(255, 255, 255), cv::FILLED, cv::LINE_AA);
                cv::circle(canvas, cp, r, greenFill, cv::FILLED, cv::LINE_AA);
                cv::circle(canvas, cp, r + 1, greenRim, 1, cv::LINE_AA);
            }
            return;
        }

        if (element.arrowStyle == ArrowStyle::SweepFade) {
            const auto pts = resolveSweepFadePoints(element);
            const FloatPoint2D midF = arrow_geom::evalQuadraticBezier(pts[0], pts[1], pts[2], 0.5f);
            const cv::Point p0 = element.startPt;
            const cv::Point p2 = element.endPt;
            const cv::Point midH(static_cast<int>(std::lround(midF.x)), static_cast<int>(std::lround(midF.y)));
            const cv::Scalar leverGray(138, 128, 118);
            drawPatternedLine(canvas, p0, midH, leverGray, 1, LineStyle::Dashed);
            drawPatternedLine(canvas, midH, p2, leverGray, 1, LineStyle::Dashed);
            for (const cv::Point& ep : { p0, p2 }) {
                cv::circle(canvas, ep, r + 1, cv::Scalar(255, 255, 255), cv::FILLED, cv::LINE_AA);
                cv::circle(canvas, ep, r + 1, cv::Scalar(48, 52, 62), 1, cv::LINE_AA);
            }
            const cv::Scalar greenFill(68, 214, 116);
            const cv::Scalar greenRim(34, 118, 52);
            cv::circle(canvas, midH, r + 1, cv::Scalar(255, 255, 255), cv::FILLED, cv::LINE_AA);
            cv::circle(canvas, midH, r, greenFill, cv::FILLED, cv::LINE_AA);
            cv::circle(canvas, midH, r + 1, greenRim, 1, cv::LINE_AA);
            return;
        }

        if (element.arrowStyle == ArrowStyle::HollowTapered) {
            cv::Scalar activeColor(255, 140, 0);
            drawPatternedLine(canvas, element.startPt, element.endPt, activeColor, 1, LineStyle::Dashed);
            cv::Point handles[2] = { element.startPt, element.endPt };
            for (const auto& pt : handles) {
                cv::circle(canvas, pt, r + 1, cv::Scalar(255, 255, 255), cv::FILLED, cv::LINE_AA);
                cv::circle(canvas, pt, r + 1, activeColor, 1, cv::LINE_AA);
            }
            return;
        }

        cv::Scalar activeColor(255, 140, 0); // Azure/Blue
        if (element.smoothCurve || element.penPoints.size() >= 3) {
            drawPatternedPolyline(canvas, buildLineOrCurvePath(element), false, activeColor, 1, LineStyle::Dashed);
        } else {
            drawPatternedLine(canvas, element.startPt, element.endPt, activeColor, 1, LineStyle::Dashed);
        }
        cv::Point handles[2] = { element.startPt, element.endPt };
        for (const auto& pt : handles) {
            cv::circle(canvas, pt, r + 1, cv::Scalar(255, 255, 255), cv::FILLED, cv::LINE_AA);
            cv::circle(canvas, pt, r + 1, activeColor, 1, cv::LINE_AA);
        }
        if (std::hypot(element.endPt.x - element.startPt.x, element.endPt.y - element.startPt.y) >= 28.0) {
            const cv::Point midH = getArrowOrLineCurveHandle(element);
            cv::circle(canvas, midH, r + 1, cv::Scalar(255, 255, 255), cv::FILLED, cv::LINE_AA);
            cv::circle(canvas, midH, r - 1, cv::Scalar(36, 190, 251), cv::FILLED, cv::LINE_AA);
            cv::circle(canvas, midH, r + 1, activeColor, 1, cv::LINE_AA);
        }
    }

    void render(cv::Mat& canvas, const MarkupElement& element) const override {
        if (element.arrowStyle == ArrowStyle::HollowTapered) {
            renderHollowTaperedArrow(canvas, element);
            return;
        }
        if (element.arrowStyle == ArrowStyle::SweepFade ||
            element.arrowStyle == ArrowStyle::CubicRibbon) {
            renderAdvancedCurvedArrow(canvas, element);
            return;
        }
        LineCapStyle sCap = LineCapStyle::None;
        LineCapStyle eCap = LineCapStyle::SolidTriangle;
        if (element.hasCustomCaps) {
            sCap = element.startCap;
            eCap = element.endCap;
        } else {
            switch (element.arrowStyle) {
                case ArrowStyle::Thin:
                    sCap = LineCapStyle::None;
                    eCap = LineCapStyle::OpenArrow;
                    break;
                case ArrowStyle::Tech:
                    sCap = LineCapStyle::None;
                    eCap = LineCapStyle::StealthArrow;
                    break;
                case ArrowStyle::DoubleEnded:
                    sCap = LineCapStyle::SolidTriangle;
                    eCap = LineCapStyle::SolidTriangle;
                    break;
                case ArrowStyle::Standard:
                default:
                    sCap = LineCapStyle::None;
                    eCap = LineCapStyle::SolidTriangle;
                    break;
            }
        }
        // 1. 可选箭头柔和投影（默认关闭，仅用户显式开启箭头投影开关时渲染）
        if (element.textShadow) {
            MarkupElement shadowElem = element;
            const uint8_t baseAlpha = (element.color.a > 0) ? element.color.a : 255;
            const uint8_t shAlpha = static_cast<uint8_t>(std::clamp(static_cast<int>(std::lround(72.0f * (baseAlpha / 255.0f))), 12, 96));
            shadowElem.color = MarkupColor(12, 18, 30, shAlpha);
            shadowElem.startPt.x += 2;
            shadowElem.startPt.y += 3;
            shadowElem.endPt.x += 2;
            shadowElem.endPt.y += 3;
            for (auto& pt : shadowElem.penPoints) {
                pt.x += 2;
                pt.y += 3;
            }
            shadowElem.thickness = element.thickness + (element.hasCustomOutline ? element.outlineThickness * 2.0f : 0.0f);
            renderLineWithEndpointCaps(canvas, shadowElem, sCap, eCap);
        }
        // 2. 可选箭头独立外描边（严格仅在 hasCustomOutline && outlineThickness > 0.05f 时绘制，彻底杜绝默认黑边串台）
        if (element.hasCustomOutline && element.outlineThickness > 0.05f) {
            MarkupElement borderElem = element;
            borderElem.color = !element.textOutlineColor.isAuto()
                ? element.textOutlineColor
                : MarkupColor::White();
            borderElem.thickness = element.thickness + element.outlineThickness * 2.0f;
            borderElem.lineStyle = LineStyle::Solid;
            renderLineWithEndpointCaps(canvas, borderElem, sCap, eCap);
        }
        renderLineWithEndpointCaps(canvas, element, sCap, eCap);
    }
};

class EllipseHandler : public DefaultBoxHandler {
public:
    void renderActiveHandles(cv::Mat& canvas, const MarkupElement& element) const override {
        const cv::Rect bbox = getBoundingBox(element);
        const int hw = HandleGeometry::scaledHandleVisualHalfSize(element.dpiScale, 4);
        HandleGeometry::renderEllipseHandles(
            canvas, bbox, element.rotationDeg, cv::Scalar(246, 130, 59), hw,
            element.dpiScale, element.supportsRotation());
    }

    void render(cv::Mat& canvas, const MarkupElement& element) const override {
        auto color = element.color.toCvScalar();
        int thick = (std::max)(1, static_cast<int>(element.thickness));
        cv::Point center((element.startPt.x + element.endPt.x) / 2,
                         (element.startPt.y + element.endPt.y) / 2);
        cv::Size axes(std::abs(element.endPt.x - element.startPt.x) / 2,
                      std::abs(element.endPt.y - element.startPt.y) / 2);
        const double rotDeg = static_cast<double>(element.rotationDeg);
        if (axes.width > 0 && axes.height > 0) {
            if (element.fill) {
                cv::ellipse(canvas, center, axes, rotDeg, 0, 360, color, cv::FILLED, cv::LINE_AA);
            }
            const bool customBorder = element.fill && (element.hasCustomOutline || !element.textOutlineColor.isAuto());
            const float outW = customBorder
                ? (element.hasCustomOutline ? element.outlineThickness : element.thickness)
                : static_cast<float>(thick);
            if (!element.fill || outW > 0.05f) {
                const int borderThick = (std::max)(1, static_cast<int>(std::lround(outW)));
                const cv::Scalar borderCol = (customBorder && !element.textOutlineColor.isAuto())
                    ? element.textOutlineColor.toCvScalar()
                    : color;
                if (element.lineStyle == LineStyle::Solid) {
                    cv::ellipse(canvas, center, axes, rotDeg, 0, 360, borderCol, borderThick, cv::LINE_AA);
                } else if (element.lineStyle == LineStyle::Wavy) {
                    const auto ellContour = dash_geom::buildEllipseFloatContour(
                        static_cast<float>(center.x), static_cast<float>(center.y),
                        static_cast<float>(axes.width), static_cast<float>(axes.height),
                        element.rotationDeg);
                    drawPhaseLockedWavyOnCanvas(canvas, ellContour, true, borderCol, borderThick);
                } else {
                    const auto ellContour = dash_geom::buildEllipseFloatContour(
                        static_cast<float>(center.x), static_cast<float>(center.y),
                        static_cast<float>(axes.width), static_cast<float>(axes.height),
                        element.rotationDeg);
                    const auto dashRes = dash_geom::solveClosedSmoothAdaptiveDash(
                        ellContour, static_cast<float>(borderThick), element.lineStyle, 0.0f, 4);
                    drawAdaptiveDashOnCanvas(canvas, dashRes, borderCol, borderThick);
                }
            }
        }
    }

    HitArea hitTest(const MarkupElement& element, cv::Point pt, int padding) const override {
        if (element.isActive) {
            HitArea handleHit = hitTestHandles(element, pt, padding);
            if (handleHit != HitArea::None) return handleHit;
        }
        cv::Rect bbox = getBoundingBox(element);
        double rx = bbox.width * 0.5;
        double ry = bbox.height * 0.5;
        if (rx < 1e-4 || ry < 1e-4) return HitArea::None;
        double cx = bbox.x + rx;
        double cy = bbox.y + ry;
        const cv::Point2f localPt = transform2d::isRotated(element.rotationDeg)
            ? transform2d::worldToLocal(
                  cv::Point2f(static_cast<float>(pt.x), static_cast<float>(pt.y)),
                  cv::Point2f(static_cast<float>(cx), static_cast<float>(cy)),
                  element.rotationDeg)
            : cv::Point2f(static_cast<float>(pt.x), static_cast<float>(pt.y));
        double nx = (static_cast<double>(localPt.x) - cx) / rx;
        double ny = (static_cast<double>(localPt.y) - cy) / ry;
        double distNorm = std::sqrt(nx * nx + ny * ny);

        int p = (std::max)(padding, 6);
        double minR = (std::min)(rx, ry);
        double tol = p / minR;

        if (element.fill) {
            if (distNorm <= 1.0 + tol) return HitArea::Body;
            return HitArea::None;
        } else {
            if (std::abs(distNorm - 1.0) <= tol) return HitArea::Body;
            return HitArea::None;
        }
    }
};

class PenHandler : public DefaultBoxHandler {
public:
    void renderActiveHandles(cv::Mat& canvas, const MarkupElement& element) const override {
        if (!element.penPoints.empty()) {
            const int hw = HandleGeometry::scaledHandleVisualHalfSize(element.dpiScale, 4);
            HandleGeometry::renderFreehandPathHandles(
                canvas, element.penPoints, cv::Scalar(246, 130, 59), hw, element.dpiScale);
            return;
        }
        DefaultBoxHandler::renderActiveHandles(canvas, element);
    }

    cv::Rect getBoundingBox(const MarkupElement& element) const override {
        if (element.penPoints.empty()) return cv::Rect();
        int minX = element.penPoints[0].x, minY = element.penPoints[0].y;
        int maxX = minX, maxY = minY;
        for (const auto& pt : element.penPoints) {
            minX = (std::min)(minX, pt.x); minY = (std::min)(minY, pt.y);
            maxX = (std::max)(maxX, pt.x); maxY = (std::max)(maxY, pt.y);
        }
        int w = (std::max)(HandleGeometry::kDefaultMinBoxSize, maxX - minX);
        int h = (std::max)(HandleGeometry::kDefaultMinBoxSize, maxY - minY);
        return cv::Rect(minX, minY, w, h);
    }

    void render(cv::Mat& canvas, const MarkupElement& element) const override {
        auto color = element.color.toCvScalar();
        int thick = (std::max)(1, static_cast<int>(element.thickness));
        if (element.penPoints.size() >= 2) {
            bool needsSpline = false;
            if (element.smoothCurve && element.penPoints.size() >= 3) {
                double totalSegLen = 0.0;
                for (size_t i = 1; i < element.penPoints.size(); ++i) {
                    totalSegLen += std::hypot(element.penPoints[i].x - element.penPoints[i - 1].x,
                                              element.penPoints[i].y - element.penPoints[i - 1].y);
                }
                const double avgSegLen = totalSegLen / static_cast<double>(element.penPoints.size() - 1);
                needsSpline = (avgSegLen > 4.5);
            }
            const auto pts = needsSpline
                ? generateSmoothSpline(element.penPoints, 8)
                : element.penPoints;
            drawPatternedPolyline(canvas, pts, false, color, thick, element.lineStyle);
        }
    }

    HitArea hitTest(const MarkupElement& element, cv::Point pt, int padding) const override {
        if (element.penPoints.empty()) return HitArea::None;
        if (element.isActive) {
            HitArea handleHit = hitTestHandles(element, pt, padding);
            if (handleHit != HitArea::None) return handleHit;
        }
        int p = (std::max)(padding, static_cast<int>(element.thickness * 0.5f) + 6);
        double pSq = static_cast<double>(p * p);
        if (element.penPoints.size() == 1) {
            double dSq = static_cast<double>((pt.x - element.penPoints[0].x) * (pt.x - element.penPoints[0].x) +
                                             (pt.y - element.penPoints[0].y) * (pt.y - element.penPoints[0].y));
            return (dSq <= pSq) ? HitArea::Body : HitArea::None;
        }
        for (size_t i = 1; i < element.penPoints.size(); ++i) {
            const auto& p1 = element.penPoints[i - 1];
            const auto& p2 = element.penPoints[i];
            double dx = p2.x - p1.x;
            double dy = p2.y - p1.y;
            double lenSq = dx * dx + dy * dy;
            if (lenSq > 1e-6) {
                double t = std::clamp(((pt.x - p1.x) * dx + (pt.y - p1.y) * dy) / lenSq, 0.0, 1.0);
                double px = p1.x + t * dx;
                double py = p1.y + t * dy;
                double distSq = (pt.x - px) * (pt.x - px) + (pt.y - py) * (pt.y - py);
                if (distSq <= pSq) return HitArea::Body;
            }
        }
        return HitArea::None;
    }

    void resize(MarkupElement& element, int dx, int dy, HitArea handle) const override {
        if (element.penPoints.empty()) return;
        cv::Rect bbox = getBoundingBox(element);
        if (bbox.width <= 0 || bbox.height <= 0) return;

        cv::Rect newBox = HandleGeometry::computeResizedRect(bbox, dx, dy, handle, 4, 4);

        int minX = element.penPoints[0].x, minY = element.penPoints[0].y;
        int maxX = minX, maxY = minY;
        for (const auto& pt : element.penPoints) {
            minX = (std::min)(minX, pt.x); minY = (std::min)(minY, pt.y);
            maxX = (std::max)(maxX, pt.x); maxY = (std::max)(maxY, pt.y);
        }
        int origSpanX = maxX - minX;
        int origSpanY = maxY - minY;

        float scaleX = (origSpanX > 0) ? (static_cast<float>(newBox.width) / static_cast<float>(origSpanX)) : 1.0f;
        float scaleY = (origSpanY > 0) ? (static_cast<float>(newBox.height) / static_cast<float>(origSpanY)) : 1.0f;

        for (auto& pt : element.penPoints) {
            if (origSpanX > 0) {
                pt.x = newBox.x + static_cast<int>(std::round((pt.x - minX) * scaleX));
            } else {
                pt.x = newBox.x + newBox.width / 2;
            }
            if (origSpanY > 0) {
                pt.y = newBox.y + static_cast<int>(std::round((pt.y - minY) * scaleY));
            } else {
                pt.y = newBox.y + newBox.height / 2;
            }
        }
    }
};

class HighlightHandler : public DefaultBoxHandler {
public:
    void renderActiveHandles(cv::Mat& canvas, const MarkupElement& element) const override {
        const int hw = HandleGeometry::scaledHandleVisualHalfSize(element.dpiScale, 4);
        if (!element.penPoints.empty()) {
            HandleGeometry::renderFreehandPathHandles(
                canvas, element.penPoints, cv::Scalar(246, 130, 59), hw, element.dpiScale);
            return;
        }
        if (!element.textSpans.empty()) {
            // 仅沿各段文字跨度绘出轻柔圆角微框，告别整段外接大蓝框
            for (const auto& sp : element.textSpans) {
                if (sp.width <= 0 || sp.height <= 0) continue;
                const cv::Rect r(sp.x - 2, sp.y - 2, sp.width + 4, sp.height + 4);
                cv::rectangle(canvas, r, cv::Scalar(255, 255, 255), 2, cv::LINE_AA);
                cv::rectangle(canvas, r, cv::Scalar(246, 130, 59), 1, cv::LINE_AA);
            }
            return;
        }
        DefaultBoxHandler::renderActiveHandles(canvas, element);
    }

    cv::Rect getBoundingBox(const MarkupElement& element) const override {
        if (!element.textSpans.empty()) {
            int minX = INT_MAX, minY = INT_MAX, maxX = INT_MIN, maxY = INT_MIN;
            for (const auto& sp : element.textSpans) {
                if (sp.width <= 0 || sp.height <= 0) continue;
                minX = (std::min)(minX, sp.x - 2);
                minY = (std::min)(minY, sp.y - 2);
                maxX = (std::max)(maxX, sp.x + sp.width + 2);
                maxY = (std::max)(maxY, sp.y + sp.height + 3);
            }
            if (minX < maxX && minY < maxY) {
                return cv::Rect(minX, minY, maxX - minX, maxY - minY);
            }
        }
        if (!element.penPoints.empty()) {
            int minX = element.penPoints.front().x;
            int minY = element.penPoints.front().y;
            int maxX = minX;
            int maxY = minY;
            for (const auto& p : element.penPoints) {
                minX = (std::min)(minX, p.x);
                minY = (std::min)(minY, p.y);
                maxX = (std::max)(maxX, p.x);
                maxY = (std::max)(maxY, p.y);
            }
            const int halfR = static_cast<int>(std::ceil((std::max)(8.0f, element.thickness) * 0.5f)) + 2;
            return cv::Rect(minX - halfR, minY - halfR,
                            (std::max)(1, (maxX - minX) + halfR * 2),
                            (std::max)(1, (maxY - minY) + halfR * 2));
        }
        return DefaultBoxHandler::getBoundingBox(element);
    }

    HitArea hitTest(const MarkupElement& element, cv::Point pt, int padding) const override {
        if (!element.textSpans.empty()) {
            if (element.isActive) {
                const HitArea h = hitTestHandles(element, pt, padding);
                if (h != HitArea::None) return h;
            }
            const int pad = (std::max)(3, padding);
            for (const auto& sp : element.textSpans) {
                if (sp.width <= 0 || sp.height <= 0) continue;
                const cv::Rect expanded(sp.x - pad, sp.y - pad, sp.width + pad * 2, sp.height + pad * 2);
                if (expanded.contains(pt)) return HitArea::Body;
            }
            return HitArea::None;
        }
        if (!element.penPoints.empty()) {
            const int p = (std::max)(padding, static_cast<int>(std::ceil(element.thickness * 0.5f)) + 5);
            return path_geom::hitTestPolyline(element.penPoints, pt, p);
        }
        return DefaultBoxHandler::hitTest(element, pt, padding);
    }

    void resize(MarkupElement& element, int dx, int dy, HitArea handle) const override {
        if (!element.penPoints.empty()) {
            path_geom::resizePolylineElement(element, dx, dy, handle);
            return;
        }
        if (!element.textSpans.empty()) {
            const cv::Rect oldBox = getBoundingBox(element);
            const cv::Rect newBox = HandleGeometry::computeResizedRect(oldBox, dx, dy, handle, 12, 8);
            const double sx = (oldBox.width > 1) ? (static_cast<double>(newBox.width) / oldBox.width) : 1.0;
            const double sy = (oldBox.height > 1) ? (static_cast<double>(newBox.height) / oldBox.height) : 1.0;
            for (auto& sp : element.textSpans) {
                const int nx = newBox.x + static_cast<int>(std::round((sp.x - oldBox.x) * sx));
                const int ny = newBox.y + static_cast<int>(std::round((sp.y - oldBox.y) * sy));
                const int nw = (std::max)(4, static_cast<int>(std::round(sp.width * sx)));
                const int nh = (std::max)(4, static_cast<int>(std::round(sp.height * sy)));
                sp = cv::Rect(nx, ny, nw, nh);
            }
            element.startPt = cv::Point(newBox.x, newBox.y);
            element.endPt = cv::Point(newBox.x + newBox.width, newBox.y + newBox.height);
            return;
        }
        DefaultBoxHandler::resize(element, dx, dy, handle);
    }

    void render(cv::Mat& canvas, const MarkupElement& element) const override {
        if (!element.textSpans.empty()) {
            renderTextSpansHighlightImpl(canvas, element.textSpans, element.color);
            return;
        }
        if (!element.penPoints.empty()) {
            const cv::Rect canvasBounds(0, 0, canvas.cols, canvas.rows);
            const cv::Rect aabb = getBoundingBox(element) & canvasBounds;
            if (aabb.width <= 0 || aabb.height <= 0) return;

            const uchar hr = element.color.r;
            const uchar hg = element.color.g;
            const uchar hb = element.color.b;
            const float alpha = (element.color.a > 0) ? (element.color.a / 255.0f) : 0.85f;
            const int strokePx = (std::max)(8, static_cast<int>(std::lround(element.thickness)));
            const int radiusPx = (std::max)(4, strokePx / 2);

            cv::Mat mask = cv::Mat::zeros(aabb.size(), CV_8UC1);
            if (element.penPoints.size() == 1) {
                cv::circle(mask, cv::Point(element.penPoints[0].x - aabb.x, element.penPoints[0].y - aabb.y),
                           radiusPx, cv::Scalar(255), cv::FILLED, cv::LINE_AA);
            } else {
                std::vector<cv::Point> localPts;
                localPts.reserve(element.penPoints.size());
                for (const auto& p : element.penPoints) {
                    localPts.emplace_back(p.x - aabb.x, p.y - aabb.y);
                }
                cv::polylines(mask, localPts, false, cv::Scalar(255), strokePx, cv::LINE_AA);
                cv::circle(mask, localPts.front(), radiusPx, cv::Scalar(255), cv::FILLED, cv::LINE_AA);
                cv::circle(mask, localPts.back(), radiusPx, cv::Scalar(255), cv::FILLED, cv::LINE_AA);
            }

            cv::Mat roi = canvas(aabb);
            for (int r = 0; r < roi.rows; ++r) {
                const uchar* mRow = mask.ptr<uchar>(r);
                if (roi.channels() == 3) {
                    cv::Vec3b* ptr = roi.ptr<cv::Vec3b>(r);
                    for (int c = 0; c < roi.cols; ++c) {
                        if (mRow[c] == 0) continue;
                        const float effA = alpha * (static_cast<float>(mRow[c]) / 255.0f);
                        cv::Vec3b& px = ptr[c];
                        const int mb = (px[0] * hb) / 255;
                        const int mg = (px[1] * hg) / 255;
                        const int mr = (px[2] * hr) / 255;
                        px[0] = static_cast<uchar>(px[0] * (1.0f - effA) + mb * effA);
                        px[1] = static_cast<uchar>(px[1] * (1.0f - effA) + mg * effA);
                        px[2] = static_cast<uchar>(px[2] * (1.0f - effA) + mr * effA);
                    }
                } else if (roi.channels() == 4) {
                    cv::Vec4b* ptr = roi.ptr<cv::Vec4b>(r);
                    for (int c = 0; c < roi.cols; ++c) {
                        if (mRow[c] == 0) continue;
                        const float effA = alpha * (static_cast<float>(mRow[c]) / 255.0f);
                        cv::Vec4b& px = ptr[c];
                        const int mb = (px[0] * hb) / 255;
                        const int mg = (px[1] * hg) / 255;
                        const int mr = (px[2] * hr) / 255;
                        px[0] = static_cast<uchar>(px[0] * (1.0f - effA) + mb * effA);
                        px[1] = static_cast<uchar>(px[1] * (1.0f - effA) + mg * effA);
                        px[2] = static_cast<uchar>(px[2] * (1.0f - effA) + mr * effA);
                    }
                }
            }
            return;
        }
        const int rawX1 = (std::min)(element.startPt.x, element.endPt.x);
        const int rawY1 = (std::min)(element.startPt.y, element.endPt.y);
        const int rawX2 = (std::max)(element.startPt.x, element.endPt.x);
        const int rawY2 = (std::max)(element.startPt.y, element.endPt.y);
        if (rawX2 <= rawX1 || rawY2 <= rawY1) return;

        const uchar hr = element.color.r;
        const uchar hg = element.color.g;
        const uchar hb = element.color.b;
        const float alpha = (element.color.a > 0) ? (element.color.a / 255.0f) : 0.85f;

        if (transform2d::isRotated(element.rotationDeg)) {
            const cv::Rect localBox(rawX1, rawY1, rawX2 - rawX1, rawY2 - rawY1);
            const cv::Rect aabb = transform2d::computeWorldAabb(localBox, element.rotationDeg, 2) &
                                  cv::Rect(0, 0, canvas.cols, canvas.rows);
            if (aabb.width <= 0 || aabb.height <= 0) return;

            ensureGdiplusStartup();
            cv::Mat maskBgra(aabb.height, aabb.width, CV_8UC4, cv::Scalar(0, 0, 0, 0));
            {
                Gdiplus::Bitmap bmp(aabb.width, aabb.height, static_cast<INT>(maskBgra.step),
                                    PixelFormat32bppARGB, maskBgra.data);
                Gdiplus::Graphics g(&bmp);
                g.SetSmoothingMode(Gdiplus::SmoothingModeHighQuality);
                g.SetPixelOffsetMode(Gdiplus::PixelOffsetModeHighQuality);

                const cv::Point2f worldCenter = transform2d::rectCenter(localBox);
                g.TranslateTransform(worldCenter.x - static_cast<float>(aabb.x),
                                     worldCenter.y - static_cast<float>(aabb.y));
                g.RotateTransform(element.rotationDeg);
                g.TranslateTransform(-static_cast<float>(localBox.width) * 0.5f,
                                     -static_cast<float>(localBox.height) * 0.5f);

                Gdiplus::SolidBrush whiteBr(Gdiplus::Color(255, 255, 255, 255));
                g.FillRectangle(&whiteBr, 0.0f, 0.0f,
                                static_cast<float>(localBox.width),
                                static_cast<float>(localBox.height));
            }

            cv::Mat roi = canvas(aabb);
            for (int r = 0; r < roi.rows; ++r) {
                const cv::Vec4b* mRow = maskBgra.ptr<cv::Vec4b>(r);
                if (roi.channels() == 3) {
                    cv::Vec3b* ptr = roi.ptr<cv::Vec3b>(r);
                    for (int c = 0; c < roi.cols; ++c) {
                        const uint8_t cov = mRow[c][3];
                        if (cov == 0) continue;
                        const float effA = alpha * (static_cast<float>(cov) / 255.0f);
                        cv::Vec3b& px = ptr[c];
                        const int mb = (px[0] * hb) / 255;
                        const int mg = (px[1] * hg) / 255;
                        const int mr = (px[2] * hr) / 255;
                        px[0] = static_cast<uchar>(px[0] * (1.0f - effA) + mb * effA);
                        px[1] = static_cast<uchar>(px[1] * (1.0f - effA) + mg * effA);
                        px[2] = static_cast<uchar>(px[2] * (1.0f - effA) + mr * effA);
                    }
                } else if (roi.channels() == 4) {
                    cv::Vec4b* ptr = roi.ptr<cv::Vec4b>(r);
                    for (int c = 0; c < roi.cols; ++c) {
                        const uint8_t cov = mRow[c][3];
                        if (cov == 0) continue;
                        const float effA = alpha * (static_cast<float>(cov) / 255.0f);
                        cv::Vec4b& px = ptr[c];
                        const int mb = (px[0] * hb) / 255;
                        const int mg = (px[1] * hg) / 255;
                        const int mr = (px[2] * hr) / 255;
                        px[0] = static_cast<uchar>(px[0] * (1.0f - effA) + mb * effA);
                        px[1] = static_cast<uchar>(px[1] * (1.0f - effA) + mg * effA);
                        px[2] = static_cast<uchar>(px[2] * (1.0f - effA) + mr * effA);
                    }
                }
            }
            return;
        }

        int x1 = (std::max)(0, rawX1); int y1 = (std::max)(0, rawY1);
        int x2 = (std::min)(canvas.cols, rawX2); int y2 = (std::min)(canvas.rows, rawY2);

        if (x2 > x1 && y2 > y1) {
            cv::Rect roiRect(x1, y1, x2 - x1, y2 - y1);
            cv::Mat roi = canvas(roiRect);

            for (int r = 0; r < roi.rows; ++r) {
                if (roi.channels() == 3) {
                    cv::Vec3b* ptr = roi.ptr<cv::Vec3b>(r);
                    for (int c = 0; c < roi.cols; ++c) {
                        cv::Vec3b& px = ptr[c];
                        int mb = (px[0] * hb) / 255;
                        int mg = (px[1] * hg) / 255;
                        int mr = (px[2] * hr) / 255;
                        px[0] = static_cast<uchar>(px[0] * (1.0f - alpha) + mb * alpha);
                        px[1] = static_cast<uchar>(px[1] * (1.0f - alpha) + mg * alpha);
                        px[2] = static_cast<uchar>(px[2] * (1.0f - alpha) + mr * alpha);
                    }
                } else if (roi.channels() == 4) {
                    cv::Vec4b* ptr = roi.ptr<cv::Vec4b>(r);
                    for (int c = 0; c < roi.cols; ++c) {
                        cv::Vec4b& px = ptr[c];
                        int mb = (px[0] * hb) / 255;
                        int mg = (px[1] * hg) / 255;
                        int mr = (px[2] * hr) / 255;
                        px[0] = static_cast<uchar>(px[0] * (1.0f - alpha) + mb * alpha);
                        px[1] = static_cast<uchar>(px[1] * (1.0f - alpha) + mg * alpha);
                        px[2] = static_cast<uchar>(px[2] * (1.0f - alpha) + mr * alpha);
                    }
                }
            }
        }
    }
};

} // namespace

namespace markup_detail {
void registerShapeMarkupHandlers(MarkupToolRegistry& registry) {
    registry.registerHandler(MarkupTool::Rectangle, std::make_shared<RectangleHandler>());
    registry.registerHandler(MarkupTool::Line, std::make_shared<LineHandler>());
    registry.registerHandler(MarkupTool::Arrow, std::make_shared<ArrowHandler>());
    registry.registerHandler(MarkupTool::Ellipse, std::make_shared<EllipseHandler>());
    registry.registerHandler(MarkupTool::Pen, std::make_shared<PenHandler>());
    registry.registerHandler(MarkupTool::Highlight, std::make_shared<HighlightHandler>());
}
} // namespace markup_detail

} // namespace tools3000::capture

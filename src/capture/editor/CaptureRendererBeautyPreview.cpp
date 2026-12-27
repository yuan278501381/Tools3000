// ─────────────────────────────────────────────────────────────────────────────
// CaptureRendererBeautyPreview.cpp — 美化外壳实时预览（画布/macOS 窗口/极简边影/撕裂边缘）
// ─────────────────────────────────────────────────────────────────────────────

#include "capture/editor/CaptureRendererInternal.h"
#include "capture/core/BeautyShell.h"
#include "capture/core/CaptureHudPalette.h"
#include "capture/core/CornerRadiusHelper.h"
#include "capture/core/FloatingGlassBar.h"
#include "capture/core/CaptureDisplayPalette.h"
#include <d2d1_1.h>
#include <algorithm>
#include <cmath>
#include <opencv2/imgproc.hpp>

using namespace Microsoft::WRL;

namespace tools3000::capture {

using namespace renderer_detail;

namespace renderer_detail {
void getBeautyColors(BeautyBackgroundType type, D2D1_COLOR_F& c1, D2D1_COLOR_F& c2, D2D1_COLOR_F& c3) {
    const auto pal = resolveBeautyPaletteRgb(type);
    c1 = D2D1::ColorF(pal.c1.r / 255.0f, pal.c1.g / 255.0f, pal.c1.b / 255.0f, 1.0f);
    c2 = D2D1::ColorF(pal.c2.r / 255.0f, pal.c2.g / 255.0f, pal.c2.b / 255.0f, 1.0f);
    c3 = D2D1::ColorF(pal.c3.r / 255.0f, pal.c3.g / 255.0f, pal.c3.b / 255.0f, 1.0f);
}

bool samplePreviewTopEdgeDark(const CaptureState& state, const D2D1_RECT_F& rect, D2D1_COLOR_F& outEdgeRgb) {
    outEdgeRgb = D2D1::ColorF(242.0f / 255.0f, 244.0f / 255.0f, 246.0f / 255.0f, 1.0f);
    const cv::Mat& base = state.activeBaseImage();
    if (base.empty() || base.channels() < 3) {
        return false;
    }
    const POINT org = state.activeBaseOrigin();
    const int x0 = std::clamp<int>(static_cast<int>(std::floor(rect.left)) - static_cast<int>(org.x), 0, base.cols - 1);
    const int x1 = std::clamp<int>(static_cast<int>(std::ceil(rect.right)) - static_cast<int>(org.x), x0 + 1, base.cols);
    const int y0 = std::clamp<int>(static_cast<int>(std::floor(rect.top)) - static_cast<int>(org.y), 0, base.rows - 1);
    const int y1 = std::clamp<int>(y0 + 6, y0 + 1, base.rows);
    const int stepX = (std::max)(1, (x1 - x0) / 48);
    double sumB = 0.0, sumG = 0.0, sumR = 0.0;
    size_t count = 0;
    const int ch = base.channels();
    for (int y = y0; y < y1; ++y) {
        const uint8_t* row = base.ptr<uint8_t>(y);
        for (int x = x0; x < x1; x += stepX) {
            sumB += row[x * ch + 0];
            sumG += row[x * ch + 1];
            sumR += row[x * ch + 2];
            ++count;
        }
    }
    if (count == 0) return false;
    const float inv = 1.0f / static_cast<float>(count);
    const float avgB = static_cast<float>(sumB) * inv;
    const float avgG = static_cast<float>(sumG) * inv;
    const float avgR = static_cast<float>(sumR) * inv;
    outEdgeRgb = D2D1::ColorF(avgR / 255.0f, avgG / 255.0f, avgB / 255.0f, 1.0f);
    const float luma = 0.114f * avgB + 0.587f * avgG + 0.299f * avgR;
    return luma < 132.0f;
}

bool samplePreviewPerimeterLight(const CaptureState& state, const D2D1_RECT_F& rect) {
    const cv::Mat& base = state.activeBaseImage();
    if (base.empty() || base.channels() < 3) {
        return true;
    }
    const POINT org = state.activeBaseOrigin();
    const int x0 = std::clamp<int>(static_cast<int>(std::floor(rect.left)) - static_cast<int>(org.x), 0, base.cols - 1);
    const int x1 = std::clamp<int>(static_cast<int>(std::ceil(rect.right)) - static_cast<int>(org.x), x0 + 1, base.cols);
    const int y0 = std::clamp<int>(static_cast<int>(std::floor(rect.top)) - static_cast<int>(org.y), 0, base.rows - 1);
    const int y1 = std::clamp<int>(static_cast<int>(std::ceil(rect.bottom)) - static_cast<int>(org.y), y0 + 1, base.rows);
    const int w = x1 - x0;
    const int h = y1 - y0;
    const int bandX = (std::min)(4, w);
    const int bandY = (std::min)(4, h);
    const int stepX = (std::max)(1, w / 48);
    const int stepY = (std::max)(1, h / 48);
    const int ch = base.channels();
    double sumLuma = 0.0;
    size_t count = 0;

    auto accumAt = [&](int y, int x) {
        const uint8_t* p = base.ptr<uint8_t>(y) + x * ch;
        sumLuma += 0.114 * p[0] + 0.587 * p[1] + 0.299 * p[2];
        ++count;
    };

    for (int dy = 0; dy < bandY; ++dy) {
        for (int x = x0; x < x1; x += stepX) {
            accumAt(y0 + dy, x);
            accumAt(y1 - 1 - dy, x);
        }
    }
    for (int y = y0 + bandY; y < y1 - bandY; y += stepY) {
        for (int dx = 0; dx < bandX; ++dx) {
            accumAt(y, x0 + dx);
            accumAt(y, x1 - 1 - dx);
        }
    }
    if (count == 0) return true;
    return (sumLuma / static_cast<double>(count)) >= 145.0;
}

Microsoft::WRL::ComPtr<ID2D1PathGeometry> buildTornEdgePreviewGeometry(
    ID2D1Factory* factory,
    const D2D1_RECT_F& rect,
    const BeautyTornGeometrySpec& spec,
    float cornerRadiusPx,
    float geomScale) {
    Microsoft::WRL::ComPtr<ID2D1PathGeometry> geo;
    if (!factory || rect.right <= rect.left + 2.0f || rect.bottom <= rect.top + 2.0f) {
        return geo;
    }
    const float w = rect.right - rect.left;
    const float h = rect.bottom - rect.top;
    const float invScale = (geomScale > 0.01f) ? (1.0f / geomScale) : 1.0f;
    const float wLog = (std::max)(1.0f, w * invScale);
    const float hLog = (std::max)(1.0f, h * invScale);
    const bool tornT = (spec.mask & kBeautyTornTop) != 0;
    const bool tornB = (spec.mask & kBeautyTornBottom) != 0;
    const bool tornL = (spec.mask & kBeautyTornLeft) != 0;
    const bool tornR = (spec.mask & kBeautyTornRight) != 0;

    const float rStraight = std::clamp(cornerRadiusPx * geomScale, 0.0f, (std::min)(w, h) * 0.35f);
    const float rLT = (!tornT && !tornL) ? rStraight : 0.0f;
    const float rRT = (!tornT && !tornR) ? rStraight : 0.0f;
    const float rRB = (!tornB && !tornR) ? rStraight : 0.0f;
    const float rLB = (!tornB && !tornL) ? rStraight : 0.0f;

    if (FAILED(factory->CreatePathGeometry(geo.GetAddressOf())) || !geo) {
        return nullptr;
    }
    Microsoft::WRL::ComPtr<ID2D1GeometrySink> sink;
    if (FAILED(geo->Open(sink.GetAddressOf())) || !sink) {
        return nullptr;
    }

    const float sampleStep = (std::max)(1.5f, 2.0f * geomScale);
    auto depthTop = [&](float localX) -> float {
        return tornT ? evaluateBeautyTornDepth(localX * invScale, wLog, spec.amplitude, spec.pitch, 101u) * geomScale : 0.0f;
    };
    auto depthBot = [&](float localX) -> float {
        return tornB ? evaluateBeautyTornDepth(localX * invScale, wLog, spec.amplitude, spec.pitch, 202u) * geomScale : 0.0f;
    };
    auto depthLeft = [&](float localY) -> float {
        return tornL ? evaluateBeautyTornDepth(localY * invScale, hLog, spec.amplitude, spec.pitch, 303u) * geomScale : 0.0f;
    };
    auto depthRight = [&](float localY) -> float {
        return tornR ? evaluateBeautyTornDepth(localY * invScale, hLog, spec.amplitude, spec.pitch, 404u) * geomScale : 0.0f;
    };

    const float startX = tornL ? (rect.left + depthLeft(0.0f)) : (rect.left + rLT);
    const float startY = tornT ? (rect.top + depthTop(startX - rect.left)) : rect.top;
    sink->BeginFigure(D2D1::Point2F(startX, startY), D2D1_FIGURE_BEGIN_FILLED);

    // 1. 顶边 (左 -> 右)
    const float topEndX = tornR ? (rect.right - depthRight(0.0f)) : (rect.right - rRT);
    if (tornT) {
        const int steps = (std::max)(2, static_cast<int>(std::ceil((topEndX - startX) / sampleStep)));
        for (int i = 1; i <= steps; ++i) {
            const float x = startX + (topEndX - startX) * (static_cast<float>(i) / static_cast<float>(steps));
            sink->AddLine(D2D1::Point2F(x, rect.top + depthTop(x - rect.left)));
        }
    } else {
        sink->AddLine(D2D1::Point2F(topEndX, rect.top));
        if (rRT > 0.5f) {
            sink->AddArc(D2D1::ArcSegment(
                D2D1::Point2F(rect.right, rect.top + rRT),
                D2D1::SizeF(rRT, rRT), 0.0f, D2D1_SWEEP_DIRECTION_CLOCKWISE, D2D1_ARC_SIZE_SMALL));
        }
    }

    // 2. 右边 (上 -> 下)
    const float rightStartY = tornT ? (rect.top + depthTop(w)) : (rect.top + rRT);
    const float rightEndY = tornB ? (rect.bottom - depthBot(w)) : (rect.bottom - rRB);
    if (tornR) {
        const int steps = (std::max)(2, static_cast<int>(std::ceil((rightEndY - rightStartY) / sampleStep)));
        for (int i = 1; i <= steps; ++i) {
            const float y = rightStartY + (rightEndY - rightStartY) * (static_cast<float>(i) / static_cast<float>(steps));
            sink->AddLine(D2D1::Point2F(rect.right - depthRight(y - rect.top), y));
        }
    } else {
        sink->AddLine(D2D1::Point2F(rect.right, rightEndY));
        if (rRB > 0.5f) {
            sink->AddArc(D2D1::ArcSegment(
                D2D1::Point2F(rect.right - rRB, rect.bottom),
                D2D1::SizeF(rRB, rRB), 0.0f, D2D1_SWEEP_DIRECTION_CLOCKWISE, D2D1_ARC_SIZE_SMALL));
        }
    }

    // 3. 底边 (右 -> 左)
    const float botStartX = tornR ? (rect.right - depthRight(h)) : (rect.right - rRB);
    const float botEndX = tornL ? (rect.left + depthLeft(h)) : (rect.left + rLB);
    if (tornB) {
        const int steps = (std::max)(2, static_cast<int>(std::ceil((botStartX - botEndX) / sampleStep)));
        for (int i = 1; i <= steps; ++i) {
            const float x = botStartX - (botStartX - botEndX) * (static_cast<float>(i) / static_cast<float>(steps));
            sink->AddLine(D2D1::Point2F(x, rect.bottom - depthBot(x - rect.left)));
        }
    } else {
        sink->AddLine(D2D1::Point2F(botEndX, rect.bottom));
        if (rLB > 0.5f) {
            sink->AddArc(D2D1::ArcSegment(
                D2D1::Point2F(rect.left, rect.bottom - rLB),
                D2D1::SizeF(rLB, rLB), 0.0f, D2D1_SWEEP_DIRECTION_CLOCKWISE, D2D1_ARC_SIZE_SMALL));
        }
    }

    // 4. 左边 (下 -> 上)
    const float leftStartY = tornB ? (rect.bottom - depthBot(0.0f)) : (rect.bottom - rLB);
    const float leftEndY = tornT ? (rect.top + depthTop(0.0f)) : (rect.top + rLT);
    if (tornL) {
        const int steps = (std::max)(2, static_cast<int>(std::ceil((leftStartY - leftEndY) / sampleStep)));
        for (int i = 1; i <= steps; ++i) {
            const float y = leftStartY - (leftStartY - leftEndY) * (static_cast<float>(i) / static_cast<float>(steps));
            sink->AddLine(D2D1::Point2F(rect.left + depthLeft(y - rect.top), y));
        }
    } else {
        sink->AddLine(D2D1::Point2F(rect.left, leftEndY));
        if (rLT > 0.5f) {
            sink->AddArc(D2D1::ArcSegment(
                D2D1::Point2F(rect.left + rLT, rect.top),
                D2D1::SizeF(rLT, rLT), 0.0f, D2D1_SWEEP_DIRECTION_CLOCKWISE, D2D1_ARC_SIZE_SMALL));
        }
    }

    sink->EndFigure(D2D1_FIGURE_END_CLOSED);
    sink->Close();
    return geo;
}

} // namespace renderer_detail

void CaptureRenderer::drawBeautyShellPreview(const D2D1_RECT_F& rect, CaptureState& state) {
    if (!state.beautyShell.enabled || !m_renderTarget) return;
    const float scale = std::clamp(state.dpiScale > 0.0f ? state.dpiScale : 1.0f, 1.0f, 5.0f);
    const float geomScale = state.isLongImageMode() ? 1.0f : scale;
    const BeautyShellStyle shellStyle = state.beautyShell.style;
    const bool isMacWindow = (shellStyle == BeautyShellStyle::MacOsWindow);

    auto drawCapturedBitmapContent = [&]() {
        const auto* pin = state.modelessPinState();
        const bool isModelessPin = (pin != nullptr);
        if (!isModelessPin && !state.isLongImageMode() && !m_viewports.empty()) {
            drawScreenSubRegion(rect, rect, D2D1_BITMAP_INTERPOLATION_MODE_NEAREST_NEIGHBOR, false);
            return;
        }
        const float ox = pin ? static_cast<float>(pin->origin.x) : 0.0f;
        const float oy = pin ? static_cast<float>(pin->origin.y) : 0.0f;
        if (m_screenBitmap) {
            const auto bmpSz = m_screenBitmap->GetSize();
            const auto rtSz = logicalCanvasSize();
            const D2D1_RECT_F dstR = isModelessPin
                ? D2D1::RectF(ox, oy, ox + bmpSz.width, oy + bmpSz.height)
                : (state.isLongImageMode()
                    ? D2D1::RectF(0.0f, 0.0f, bmpSz.width, bmpSz.height)
                    : D2D1::RectF(0.0f, 0.0f, rtSz.width, rtSz.height));
            m_renderTarget->DrawBitmap(m_screenBitmap.Get(), dstR);
        } else if (!m_screenTiles.empty() && m_screenTilesW > 0 && m_screenTilesH > 0) {
            const D2D1_RECT_F fullSrcRect = D2D1::RectF(
                0.0f, 0.0f, static_cast<float>(m_screenTilesW), static_cast<float>(m_screenTilesH));
            const auto rtSz = logicalCanvasSize();
            const D2D1_RECT_F fullDstRect = isModelessPin
                ? D2D1::RectF(ox, oy, ox + static_cast<float>(m_screenTilesW), oy + static_cast<float>(m_screenTilesH))
                : (state.isLongImageMode()
                    ? fullSrcRect
                    : D2D1::RectF(0.0f, 0.0f, rtSz.width, rtSz.height));
            drawTiledRegion(m_screenTiles, m_screenTilesW, m_screenTilesH,
                            fullDstRect, fullSrcRect, D2D1_BITMAP_INTERPOLATION_MODE_LINEAR);
        }
    };

    if (isMacWindow) {
        // 模式 B：macOS 独立窗口预览（零彩色大画布，仅透明悬浮投影 + 28px 顶栏 + 统一圆角 + 1px 微晶边）
        const float titleBarH = static_cast<float>(kBeautyMacTitleBarHeight) * geomScale;
        const D2D1_RECT_F windowRect = D2D1::RectF(rect.left, rect.top - titleBarH, rect.right, rect.bottom);
        const float r = std::clamp(
            state.beautyShell.cornerRadius * geomScale,
            0.0f,
            (std::min)(windowRect.right - windowRect.left, windowRect.bottom - windowRect.top) * 0.5f);

        Microsoft::WRL::ComPtr<ID2D1SolidColorBrush> shadowBrush;
        m_renderTarget->CreateSolidColorBrush(D2D1::ColorF(0.03f, 0.05f, 0.09f, 1.0f), shadowBrush.GetAddressOf());
        if (shadowBrush) {
            const float maxSpread = 16.0f * geomScale;
            const float maxDropY = 9.0f * geomScale;
            constexpr int kShadowSteps = 10;
            for (int i = kShadowSteps; i >= 1; --i) {
                const float t = static_cast<float>(i) / static_cast<float>(kShadowSteps);
                const float spread = maxSpread * (t * t);
                const float dropY = maxDropY * std::pow(t, 1.35f);
                const float layerAlpha = (1.0f - t * 0.72f) * 0.046f;
                shadowBrush->SetOpacity(layerAlpha);
                auto sRect = D2D1::RoundedRect(
                    D2D1::RectF(windowRect.left - spread, windowRect.top + dropY - spread * 0.45f,
                                windowRect.right + spread, windowRect.bottom + dropY + spread),
                    r + spread, r + spread);
                m_renderTarget->FillRoundedRectangle(sRect, shadowBrush.Get());
            }
        }

        if (hasScreenContent() && m_d2dFactory) {
            D2D1_COLOR_F edgeRgb = D2D1::ColorF(242.0f / 255.0f, 244.0f / 255.0f, 246.0f / 255.0f, 1.0f);
            bool isDarkBar = false;
            if (state.beautyShell.macTheme == BeautyMacTheme::Auto) {
                isDarkBar = renderer_detail::samplePreviewTopEdgeDark(state, rect, edgeRgb);
            } else {
                isDarkBar = (state.beautyShell.macTheme == BeautyMacTheme::Dark);
            }

            auto roundedClip = D2D1::RoundedRect(windowRect, r, r);
            Microsoft::WRL::ComPtr<ID2D1RoundedRectangleGeometry> clipGeo;
            if (SUCCEEDED(m_d2dFactory->CreateRoundedRectangleGeometry(roundedClip, clipGeo.GetAddressOf())) && clipGeo) {
                Microsoft::WRL::ComPtr<ID2D1Layer> layer;
                if (SUCCEEDED(m_renderTarget->CreateLayer(layer.GetAddressOf())) && layer) {
                    m_renderTarget->PushLayer(D2D1::LayerParameters(D2D1::InfiniteRect(), clipGeo.Get()), layer.Get());
                    drawCapturedBitmapContent();

                    // 28px macOS 原生风格顶栏
                    const D2D1_RECT_F barRect = D2D1::RectF(windowRect.left, windowRect.top, windowRect.right, rect.top);
                    D2D1_COLOR_F topCol = isDarkBar
                        ? D2D1::ColorF(47.0f / 255.0f, 50.0f / 255.0f, 55.0f / 255.0f, 1.0f)
                        : D2D1::ColorF(245.0f / 255.0f, 246.0f / 255.0f, 248.0f / 255.0f, 1.0f);
                    D2D1_COLOR_F botCol = isDarkBar
                        ? D2D1::ColorF(36.0f / 255.0f, 39.0f / 255.0f, 43.0f / 255.0f, 1.0f)
                        : D2D1::ColorF(233.0f / 255.0f, 235.0f / 255.0f, 238.0f / 255.0f, 1.0f);
                    if (state.beautyShell.macTheme == BeautyMacTheme::Auto) {
                        auto mix = [](D2D1_COLOR_F a, D2D1_COLOR_F b, float w) -> D2D1_COLOR_F {
                            return D2D1::ColorF(a.r * (1.0f - w) + b.r * w,
                                                a.g * (1.0f - w) + b.g * w,
                                                a.b * (1.0f - w) + b.b * w, 1.0f);
                        };
                        topCol = mix(topCol, edgeRgb, 0.15f);
                        botCol = mix(botCol, edgeRgb, 0.15f);
                    }
                    D2D1_GRADIENT_STOP barStops[2] = {{0.0f, topCol}, {1.0f, botCol}};
                    Microsoft::WRL::ComPtr<ID2D1GradientStopCollection> barStopCol;
                    if (SUCCEEDED(m_renderTarget->CreateGradientStopCollection(barStops, 2, barStopCol.GetAddressOf())) && barStopCol) {
                        Microsoft::WRL::ComPtr<ID2D1LinearGradientBrush> barBrush;
                        auto barGradProps = D2D1::LinearGradientBrushProperties(
                            D2D1::Point2F(barRect.left, barRect.top),
                            D2D1::Point2F(barRect.left, barRect.bottom));
                        if (SUCCEEDED(m_renderTarget->CreateLinearGradientBrush(barGradProps, barStopCol.Get(), barBrush.GetAddressOf())) && barBrush) {
                            m_renderTarget->FillRectangle(barRect, barBrush.Get());
                        }
                    }

                    Microsoft::WRL::ComPtr<ID2D1SolidColorBrush> divBrush;
                    m_renderTarget->CreateSolidColorBrush(
                        isDarkBar ? D2D1::ColorF(1.0f, 1.0f, 1.0f, 0.08f) : D2D1::ColorF(0.0f, 0.0f, 0.0f, 0.09f),
                        divBrush.GetAddressOf());
                    if (divBrush) {
                        m_renderTarget->DrawLine(
                            D2D1::Point2F(barRect.left, barRect.bottom - 0.5f * geomScale),
                            D2D1::Point2F(barRect.right, barRect.bottom - 0.5f * geomScale),
                            divBrush.Get(), 1.0f * geomScale);
                    }

                    const float winW = barRect.right - barRect.left;
                    if (winW >= 44.0f * geomScale) {
                        const float cy = (barRect.top + barRect.bottom) * 0.5f;
                        const bool compactDots = (winW < 76.0f * geomScale);
                        const float dotR = (compactDots ? 4.2f : 5.6f) * geomScale;
                        const float startX = barRect.left + (compactDots ? 11.0f : 16.0f) * geomScale;
                        const float gapX = (compactDots ? 13.0f : 19.0f) * geomScale;
                        const std::array<std::pair<D2D1_COLOR_F, D2D1_COLOR_F>, 3> dots = {{
                            {D2D1::ColorF(255.0f/255.0f, 95.0f/255.0f, 86.0f/255.0f, 1.0f),
                             D2D1::ColorF(224.0f/255.0f, 68.0f/255.0f, 62.0f/255.0f, 0.85f)},
                            {D2D1::ColorF(255.0f/255.0f, 189.0f/255.0f, 46.0f/255.0f, 1.0f),
                             D2D1::ColorF(222.0f/255.0f, 161.0f/255.0f, 35.0f/255.0f, 0.85f)},
                            {D2D1::ColorF(39.0f/255.0f, 201.0f/255.0f, 63.0f/255.0f, 1.0f),
                             D2D1::ColorF(26.0f/255.0f, 171.0f/255.0f, 41.0f/255.0f, 0.85f)},
                        }};
                        for (size_t di = 0; di < dots.size(); ++di) {
                            const float cx = startX + gapX * static_cast<float>(di);
                            if (cx + dotR + 2.0f * geomScale > barRect.right) continue;
                            Microsoft::WRL::ComPtr<ID2D1SolidColorBrush> fillB, strokeB;
                            m_renderTarget->CreateSolidColorBrush(dots[di].first, fillB.GetAddressOf());
                            m_renderTarget->CreateSolidColorBrush(dots[di].second, strokeB.GetAddressOf());
                            const auto ell = D2D1::Ellipse(D2D1::Point2F(cx, cy), dotR, dotR);
                            if (fillB) m_renderTarget->FillEllipse(ell, fillB.Get());
                            if (strokeB) m_renderTarget->DrawEllipse(ell, strokeB.Get(), 0.9f * geomScale);
                        }
                    }

                    m_renderTarget->PopLayer();
                }
            }

            Microsoft::WRL::ComPtr<ID2D1SolidColorBrush> outerRimBrush, innerSpecBrush;
            m_renderTarget->CreateSolidColorBrush(D2D1::ColorF(0.0f, 0.0f, 0.0f, 0.20f), outerRimBrush.GetAddressOf());
            m_renderTarget->CreateSolidColorBrush(
                D2D1::ColorF(1.0f, 1.0f, 1.0f, isDarkBar ? 0.22f : 0.42f),
                innerSpecBrush.GetAddressOf());
            if (outerRimBrush) {
                auto outerRing = D2D1::RoundedRect(
                    D2D1::RectF(windowRect.left - 0.5f * geomScale, windowRect.top - 0.5f * geomScale,
                                windowRect.right + 0.5f * geomScale, windowRect.bottom + 0.5f * geomScale),
                    r + 0.5f * geomScale, r + 0.5f * geomScale);
                m_renderTarget->DrawRoundedRectangle(outerRing, outerRimBrush.Get(), 1.0f * geomScale);
            }
            if (innerSpecBrush) {
                auto innerRing = D2D1::RoundedRect(
                    D2D1::RectF(windowRect.left + 0.6f * geomScale, windowRect.top + 0.6f * geomScale,
                                windowRect.right - 0.6f * geomScale, windowRect.bottom - 0.6f * geomScale),
                    (std::max)(0.0f, r - 0.6f * geomScale), (std::max)(0.0f, r - 0.6f * geomScale));
                m_renderTarget->DrawRoundedRectangle(innerRing, innerSpecBrush.Get(), 1.0f * geomScale);
            }
        }
        return;
    }

    if (shellStyle == BeautyShellStyle::MinimalFrame) {
        // 模式 C：极简白底防粘连预览（零大画布零顶栏，1px 中性冷灰发丝描边 + 克制双层悬浮投影）
        const float r = std::clamp(
            state.beautyShell.cornerRadius * geomScale,
            0.0f,
            (std::min)(rect.right - rect.left, rect.bottom - rect.top) * 0.5f);

        if (state.beautyShell.minimalFrameShowShadow) {
            Microsoft::WRL::ComPtr<ID2D1SolidColorBrush> shadowBrush;
            m_renderTarget->CreateSolidColorBrush(D2D1::ColorF(0.04f, 0.07f, 0.12f, 1.0f), shadowBrush.GetAddressOf());
            if (shadowBrush) {
                const float maxSpread = 12.0f * geomScale;
                const float maxDropY = 6.5f * geomScale;
                constexpr int kShadowSteps = 8;
                for (int i = kShadowSteps; i >= 1; --i) {
                    const float t = static_cast<float>(i) / static_cast<float>(kShadowSteps);
                    const float spread = maxSpread * (t * t);
                    const float dropY = maxDropY * std::pow(t, 1.3f);
                    shadowBrush->SetOpacity((1.0f - t * 0.72f) * 0.036f);
                    auto sRect = D2D1::RoundedRect(
                        D2D1::RectF(rect.left - spread, rect.top + dropY - spread * 0.42f,
                                    rect.right + spread, rect.bottom + dropY + spread),
                        r + spread, r + spread);
                    m_renderTarget->FillRoundedRectangle(sRect, shadowBrush.Get());
                }
            }
        }

        if (hasScreenContent() && m_d2dFactory) {
            if (r > 0.5f) {
                auto roundedClip = D2D1::RoundedRect(rect, r, r);
                Microsoft::WRL::ComPtr<ID2D1RoundedRectangleGeometry> clipGeo;
                if (SUCCEEDED(m_d2dFactory->CreateRoundedRectangleGeometry(roundedClip, clipGeo.GetAddressOf())) && clipGeo) {
                    Microsoft::WRL::ComPtr<ID2D1Layer> layer;
                    if (SUCCEEDED(m_renderTarget->CreateLayer(layer.GetAddressOf())) && layer) {
                        m_renderTarget->PushLayer(D2D1::LayerParameters(D2D1::InfiniteRect(), clipGeo.Get()), layer.Get());
                        drawCapturedBitmapContent();
                        m_renderTarget->PopLayer();
                    }
                }
            } else {
                m_renderTarget->PushAxisAlignedClip(rect, D2D1_ANTIALIAS_MODE_PER_PRIMITIVE);
                drawCapturedBitmapContent();
                m_renderTarget->PopAxisAlignedClip();
            }
        }

        if (state.beautyShell.minimalFrameBorder) {
            const bool isLightContent = renderer_detail::samplePreviewPerimeterLight(state, rect);
            Microsoft::WRL::ComPtr<ID2D1SolidColorBrush> hairlineBrush, innerSpecBrush, subtleContrastBrush;
            m_renderTarget->CreateSolidColorBrush(
                D2D1::ColorF(15.0f / 255.0f, 23.0f / 255.0f, 42.0f / 255.0f, isLightContent ? 0.24f : 0.30f),
                hairlineBrush.GetAddressOf());
            m_renderTarget->CreateSolidColorBrush(
                D2D1::ColorF(1.0f, 1.0f, 1.0f, isLightContent ? 0.28f : 0.24f),
                innerSpecBrush.GetAddressOf());
            m_renderTarget->CreateSolidColorBrush(
                D2D1::ColorF(203.0f / 255.0f, 213.0f / 255.0f, 225.0f / 255.0f, 0.36f),
                subtleContrastBrush.GetAddressOf());

            const D2D1_RECT_F outerRc = D2D1::RectF(
                rect.left - 0.5f * geomScale, rect.top - 0.5f * geomScale,
                rect.right + 0.5f * geomScale, rect.bottom + 0.5f * geomScale);
            if (r > 0.5f) {
                auto outerRr = D2D1::RoundedRect(outerRc, r + 0.5f * geomScale, r + 0.5f * geomScale);
                if (subtleContrastBrush) {
                    m_renderTarget->DrawRoundedRectangle(outerRr, subtleContrastBrush.Get(), 1.5f * geomScale);
                }
                if (hairlineBrush) {
                    m_renderTarget->DrawRoundedRectangle(outerRr, hairlineBrush.Get(), 1.0f * geomScale);
                }
                if (!isLightContent && innerSpecBrush) {
                    auto innerRr = D2D1::RoundedRect(
                        D2D1::RectF(rect.left + 0.6f * geomScale, rect.top + 0.6f * geomScale,
                                    rect.right - 0.6f * geomScale, rect.bottom - 0.6f * geomScale),
                        (std::max)(0.0f, r - 0.6f * geomScale), (std::max)(0.0f, r - 0.6f * geomScale));
                    m_renderTarget->DrawRoundedRectangle(innerRr, innerSpecBrush.Get(), 1.0f * geomScale);
                }
            } else {
                if (subtleContrastBrush) {
                    m_renderTarget->DrawRectangle(outerRc, subtleContrastBrush.Get(), 1.5f * geomScale);
                }
                if (hairlineBrush) {
                    m_renderTarget->DrawRectangle(outerRc, hairlineBrush.Get(), 1.0f * geomScale);
                }
                if (!isLightContent && innerSpecBrush) {
                    m_renderTarget->DrawRectangle(
                        D2D1::RectF(rect.left + 0.6f * geomScale, rect.top + 0.6f * geomScale,
                                    rect.right - 0.6f * geomScale, rect.bottom - 0.6f * geomScale),
                        innerSpecBrush.Get(), 1.0f * geomScale);
                }
            }
        }
        return;
    }

    if (shellStyle == BeautyShellStyle::TornEdge) {
        // 模式 D：FastStone 现代撕裂边缘预览（与导出 100% 同源确定性撕裂波形 + 随齿投影 + 1px 切口描边）
        const int selPxW = (std::max)(1, static_cast<int>(std::lround((rect.right - rect.left) / geomScale)));
        const int selPxH = (std::max)(1, static_cast<int>(std::lround((rect.bottom - rect.top) / geomScale)));
        const BeautyTornGeometrySpec spec = resolveTornEdgeSpec(selPxW, selPxH, state.beautyShell.tornEdgesMask);

        // 先用暗幕回填整个选区外框，确保撕裂凹槽透出暗幕，直观可见真实锯齿裁切效果
        if (!state.isModelessPinEditMode() && m_dimBrush) {
            m_renderTarget->FillRectangle(rect, m_dimBrush.Get());
        }

        auto tornGeo = renderer_detail::buildTornEdgePreviewGeometry(
            m_d2dFactory.Get(), rect, spec, state.beautyShell.cornerRadius, geomScale);
        if (!tornGeo) {
            return;
        }

        // 沿撕裂轮廓绘制多层随齿透明下坠投影
        Microsoft::WRL::ComPtr<ID2D1SolidColorBrush> shadowBrush;
        m_renderTarget->CreateSolidColorBrush(D2D1::ColorF(0.03f, 0.05f, 0.09f, 1.0f), shadowBrush.GetAddressOf());
        if (shadowBrush) {
            D2D1_MATRIX_3X2_F savedXf{};
            m_renderTarget->GetTransform(&savedXf);
            constexpr int kSteps = 7;
            const float maxDrop = 7.0f * geomScale;
            for (int i = kSteps; i >= 1; --i) {
                const float t = static_cast<float>(i) / static_cast<float>(kSteps);
                const float dy = maxDrop * (t * t);
                const float dx = 0.8f * geomScale * t;
                shadowBrush->SetOpacity((1.0f - t * 0.65f) * 0.075f);
                m_renderTarget->SetTransform(D2D1::Matrix3x2F::Translation(dx, dy) * savedXf);
                m_renderTarget->FillGeometry(tornGeo.Get(), shadowBrush.Get());
            }
            m_renderTarget->SetTransform(savedXf);
        }

        // 用撕裂轮廓几何蒙版裁切绘制原图内容
        if (hasScreenContent()) {
            Microsoft::WRL::ComPtr<ID2D1Layer> layer;
            if (SUCCEEDED(m_renderTarget->CreateLayer(layer.GetAddressOf())) && layer) {
                m_renderTarget->PushLayer(D2D1::LayerParameters(D2D1::InfiniteRect(), tornGeo.Get()), layer.Get());
                drawCapturedBitmapContent();
                m_renderTarget->PopLayer();
            }
        }

        // 1px 外沿纸张冷灰切口描边 + 纸纤维切口微光
        Microsoft::WRL::ComPtr<ID2D1SolidColorBrush> rimBrush, fiberBrush;
        m_renderTarget->CreateSolidColorBrush(
            D2D1::ColorF(15.0f / 255.0f, 23.0f / 255.0f, 42.0f / 255.0f, 0.24f), rimBrush.GetAddressOf());
        m_renderTarget->CreateSolidColorBrush(
            D2D1::ColorF(248.0f / 255.0f, 250.0f / 255.0f, 252.0f / 255.0f, 0.42f), fiberBrush.GetAddressOf());
        if (fiberBrush) {
            m_renderTarget->DrawGeometry(tornGeo.Get(), fiberBrush.Get(), 1.6f * geomScale);
        }
        if (rimBrush) {
            m_renderTarget->DrawGeometry(tornGeo.Get(), rimBrush.Get(), 1.0f * geomScale);
        }
        return;
    }

    // 模式 A：画布衬底预览（与导出 100% 同源：低饱和色盘 + 智能/细线/手动留白 + 同心圆角，无假标题栏）
    const int selPxW = (std::max)(1, static_cast<int>(std::lround((rect.right - rect.left) / geomScale)));
    const int selPxH = (std::max)(1, static_cast<int>(std::lround((rect.bottom - rect.top) / geomScale)));
    const int effPadPx = resolveEffectiveBeautyPadding(state.beautyShell.padding, selPxW, selPxH);
    const float pad = static_cast<float>(effPadPx) * geomScale;
    const float r = resolveEffectiveInnerCornerRadius(state.beautyShell.cornerRadius, effPadPx, selPxW, selPxH) * geomScale;
    if (effPadPx <= 0) {
        if (r > 0.5f && hasScreenContent() && m_d2dFactory) {
            auto roundedClip = D2D1::RoundedRect(rect, r, r);
            Microsoft::WRL::ComPtr<ID2D1RoundedRectangleGeometry> clipGeo;
            if (SUCCEEDED(m_d2dFactory->CreateRoundedRectangleGeometry(roundedClip, clipGeo.GetAddressOf())) && clipGeo) {
                Microsoft::WRL::ComPtr<ID2D1Layer> layer;
                if (SUCCEEDED(m_renderTarget->CreateLayer(layer.GetAddressOf())) && layer) {
                    m_renderTarget->PushLayer(D2D1::LayerParameters(D2D1::InfiniteRect(), clipGeo.Get()), layer.Get());
                    drawCapturedBitmapContent();
                    m_renderTarget->PopLayer();
                }
            }
        }
        return;
    }

    const bool isThinLineMode = (effPadPx >= 1 && effPadPx <= kBeautyThinLinePaddingMax);
    const D2D1_RECT_F shellRect = D2D1::RectF(rect.left - pad, rect.top - pad, rect.right + pad, rect.bottom + pad);
    const float shellCornerR = resolveOuterShellCornerRadius(state.beautyShell.cornerRadius, effPadPx) * geomScale;
    auto roundedShell = D2D1::RoundedRect(shellRect, shellCornerR, shellCornerR);

    D2D1_COLOR_F c1, c2, c3;
    renderer_detail::getBeautyColors(state.beautyShell.bgType, c1, c2, c3);

    D2D1_GRADIENT_STOP stops[3];
    stops[0].position = 0.0f; stops[0].color = c1;
    stops[1].position = 0.5f; stops[1].color = c2;
    stops[2].position = 1.0f; stops[2].color = c3;

    Microsoft::WRL::ComPtr<ID2D1GradientStopCollection> stopCol;
    if (SUCCEEDED(m_renderTarget->CreateGradientStopCollection(stops, 3, stopCol.GetAddressOf())) && stopCol) {
        Microsoft::WRL::ComPtr<ID2D1LinearGradientBrush> gradBrush;
        auto gradProps = D2D1::LinearGradientBrushProperties(
            D2D1::Point2F(shellRect.left, shellRect.top),
            D2D1::Point2F(shellRect.right, shellRect.bottom));
        if (SUCCEEDED(m_renderTarget->CreateLinearGradientBrush(gradProps, stopCol.Get(), gradBrush.GetAddressOf())) && gradBrush) {
            m_renderTarget->FillRoundedRectangle(roundedShell, gradBrush.Get());
        }
    }

    D2D1_GRADIENT_STOP bloomStops[2];
    const float bloomAlpha = (state.beautyShell.bgType == BeautyBackgroundType::MidnightGraphite) ? 0.08f : 0.14f;
    bloomStops[0].position = 0.0f; bloomStops[0].color = D2D1::ColorF(1.0f, 1.0f, 1.0f, bloomAlpha);
    bloomStops[1].position = 1.0f; bloomStops[1].color = D2D1::ColorF(1.0f, 1.0f, 1.0f, 0.0f);
    Microsoft::WRL::ComPtr<ID2D1GradientStopCollection> bloomStopCol;
    if (SUCCEEDED(m_renderTarget->CreateGradientStopCollection(bloomStops, 2, bloomStopCol.GetAddressOf())) && bloomStopCol) {
        const float shellW = shellRect.right - shellRect.left;
        const float shellH = shellRect.bottom - shellRect.top;
        Microsoft::WRL::ComPtr<ID2D1RadialGradientBrush> bloomBrush;
        auto radialProps = D2D1::RadialGradientBrushProperties(
            D2D1::Point2F(shellRect.left + shellW * 0.18f, shellRect.top + shellH * 0.15f),
            D2D1::Point2F(0.0f, 0.0f),
            shellW * 0.65f, shellH * 0.65f);
        if (SUCCEEDED(m_renderTarget->CreateRadialGradientBrush(radialProps, bloomStopCol.Get(), bloomBrush.GetAddressOf())) && bloomBrush) {
            m_renderTarget->FillRoundedRectangle(roundedShell, bloomBrush.Get());
        }
    }

    // 2. 双层指数衰减悬浮阴影（细线留白 1~8px 自动省略大黑影以保彩色细线通透干净）
    if (!isThinLineMode) {
        Microsoft::WRL::ComPtr<ID2D1SolidColorBrush> shadowBrush;
        m_renderTarget->CreateSolidColorBrush(D2D1::ColorF(0.02f, 0.04f, 0.09f, 1.0f), shadowBrush.GetAddressOf());
        if (shadowBrush) {
            const float maxSpread = (std::min)(pad * 0.72f, 22.0f * geomScale);
            const float maxDropY = (std::min)(pad * 0.38f, 10.0f * geomScale);
            constexpr int kShadowSteps = 10;
            for (int i = kShadowSteps; i >= 1; --i) {
                const float t = static_cast<float>(i) / static_cast<float>(kShadowSteps);
                const float spread = maxSpread * (t * t);
                const float dropY = maxDropY * std::pow(t, 1.35f);
                const float layerAlpha = (1.0f - t * 0.72f) * 0.046f;
                shadowBrush->SetOpacity(layerAlpha);
                auto sRect = D2D1::RoundedRect(
                    D2D1::RectF(rect.left - spread, rect.top + dropY - spread * 0.45f,
                                rect.right + spread, rect.bottom + dropY + spread),
                    r + spread, r + spread);
                m_renderTarget->FillRoundedRectangle(sRect, shadowBrush.Get());
            }
        }
    }

    // 3. 截图圆角裁切 + 克制 1px 双层玻璃内/外边
    if (hasScreenContent() && m_d2dFactory) {
        auto roundedClip = D2D1::RoundedRect(rect, r, r);
        Microsoft::WRL::ComPtr<ID2D1RoundedRectangleGeometry> clipGeo;
        if (SUCCEEDED(m_d2dFactory->CreateRoundedRectangleGeometry(roundedClip, clipGeo.GetAddressOf())) && clipGeo) {
            Microsoft::WRL::ComPtr<ID2D1Layer> layer;
            if (SUCCEEDED(m_renderTarget->CreateLayer(layer.GetAddressOf())) && layer) {
                m_renderTarget->PushLayer(D2D1::LayerParameters(D2D1::InfiniteRect(), clipGeo.Get()), layer.Get());
                drawCapturedBitmapContent();
                m_renderTarget->PopLayer();
            }
        }

        Microsoft::WRL::ComPtr<ID2D1SolidColorBrush> outerRimBrush, innerSpecBrush;
        m_renderTarget->CreateSolidColorBrush(
            D2D1::ColorF(0.0f, 0.0f, 0.0f, isThinLineMode ? 0.10f : 0.16f), outerRimBrush.GetAddressOf());
        m_renderTarget->CreateSolidColorBrush(
            D2D1::ColorF(1.0f, 1.0f, 1.0f, isThinLineMode ? 0.24f : 0.36f), innerSpecBrush.GetAddressOf());
        if (outerRimBrush) {
            auto outerRing = D2D1::RoundedRect(
                D2D1::RectF(rect.left - 0.5f * geomScale, rect.top - 0.5f * geomScale,
                            rect.right + 0.5f * geomScale, rect.bottom + 0.5f * geomScale),
                r + 0.5f * geomScale, r + 0.5f * geomScale);
            m_renderTarget->DrawRoundedRectangle(outerRing, outerRimBrush.Get(), 1.0f * geomScale);
        }
        if (innerSpecBrush) {
            auto innerRing = D2D1::RoundedRect(
                D2D1::RectF(rect.left + 0.5f * geomScale, rect.top + 0.5f * geomScale,
                            rect.right - 0.5f * geomScale, rect.bottom - 0.5f * geomScale),
                (std::max)(0.0f, r - 0.5f * geomScale), (std::max)(0.0f, r - 0.5f * geomScale));
            m_renderTarget->DrawRoundedRectangle(innerRing, innerSpecBrush.Get(), 1.0f * geomScale);
        }
    }
}

} // namespace tools3000::capture

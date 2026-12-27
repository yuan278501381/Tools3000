// ─────────────────────────────────────────────────────────────────────────────
// SeasonalToolbarDecorator.cpp — 截图主工具栏 Direct2D 微晶材质节日氛围层实现
//
// 方案 B（Apple / Linear / Raycast / Antigravity Frost Vignette）：
//   - 严格圆角内嵌裁剪（PushLayer + ID2D1RoundedRectangleGeometry），0 像素外溢；
//   - 层 1：零硬描边柔光顶棱（多层双向羽化渐变丝光，绝无波浪锯齿与灰黑硬边）；
//   - 层 2：精致角落玻璃霜花 / 香槟星芒 / 现代单线祥云 / 银月细线水印（视觉权重 <= 4%）。
// ─────────────────────────────────────────────────────────────────────────────

#include "capture/core/SeasonalToolbarDecorator.h"

#include <wrl/client.h>

#include <algorithm>
#include <array>
#include <cmath>

using Microsoft::WRL::ComPtr;
using tools3000::core::SeasonalTheme;

namespace tools3000::capture {

namespace {

constexpr float kPi = 3.14159265358979323846f;

D2D1_COLOR_F makeColor(uint32_t rgbHex, float alpha) noexcept {
    return D2D1::ColorF(
        static_cast<float>((rgbHex >> 16) & 0xFF) / 255.0f,
        static_cast<float>((rgbHex >> 8) & 0xFF) / 255.0f,
        static_cast<float>(rgbHex & 0xFF) / 255.0f,
        std::clamp(alpha, 0.0f, 1.0f));
}

D2D1_COLOR_F scaleAlpha(const D2D1_COLOR_F& c, float mul) noexcept {
    return D2D1::ColorF(c.r, c.g, c.b, std::clamp(c.a * mul, 0.0f, 1.0f));
}

struct AmbientGlassPalette {
    D2D1_COLOR_F rimCore;       ///< 顶棱最细核心折射丝光
    D2D1_COLOR_F rimEdge;       ///< 顶棱两侧过渡丝光（春节用于朱砂暖金双韵）
    D2D1_COLOR_F rimFeather;    ///< 顶棱向下 2.5~4px 柔羽化光晕
    D2D1_COLOR_F cornerMistA;   ///< 角落主径向柔雾角晕
    D2D1_COLOR_F cornerMistB;   ///< 角落次层内透柔和辉光
    D2D1_COLOR_F motifPrimary;  ///< 主微纹线条/霜丝核心色
    D2D1_COLOR_F motifDust;     ///< 微霜尘 / 微金尘 / 星点色
    D2D1_COLOR_F glintA;        ///< 微光散景光点 A（圣诞暖绯红 / 冬雪冰蓝等）
    D2D1_COLOR_F glintB;        ///< 微光散景光点 B（圣诞松林绿 / 冬雪浅冰青等）
    D2D1_COLOR_F glintC;        ///< 微光散景光点 C（圣诞香槟暖金等）
};

AmbientGlassPalette resolveAmbientPalette(SeasonalTheme theme, bool isDark) noexcept {
    switch (theme) {
        case SeasonalTheme::Christmas:
            return isDark
                ? AmbientGlassPalette{
                      makeColor(0xF0F9FF, 0.56f),  // 剔透冰晶微白顶棱
                      makeColor(0xBAE6FD, 0.34f),  // 两侧柔和冷冰过渡
                      makeColor(0xBAE6FD, 0.22f),  // 竖向 3.6px 冰雾羽化
                      makeColor(0xBAE6FD, 0.14f),  // 右角冷雾径向角晕
                      makeColor(0xF8FAFC, 0.08f),  // 极角白霜内核
                      makeColor(0xE0F2FE, 0.34f),  // 纤细微冰晶霜丝
                      makeColor(0xF8FAFC, 0.42f),  // 微霜尘颗粒
                      makeColor(0xF87171, 0.46f),  // 克制圣诞暖绯红散景微光
                      makeColor(0x34D399, 0.42f),  // 克制松林绿散景微光
                      makeColor(0xFDE68A, 0.44f),  // 克制香槟金散景微光
                  }
                : AmbientGlassPalette{
                      makeColor(0x38BDF8, 0.44f),  // 清冽天青冰光顶棱（亮底清晰不脏）
                      makeColor(0x7DD3FC, 0.30f),
                      makeColor(0x38BDF8, 0.19f),
                      makeColor(0x38BDF8, 0.13f),
                      makeColor(0xBAE6FD, 0.12f),
                      makeColor(0x0284C7, 0.29f),  // 清雅冰青微霜丝
                      makeColor(0x0EA5E9, 0.34f),
                      makeColor(0xEF4444, 0.40f),
                      makeColor(0x10B981, 0.36f),
                      makeColor(0xD97706, 0.38f),
                  };

        case SeasonalTheme::WinterSnow:
            return isDark
                ? AmbientGlassPalette{
                      makeColor(0xE0F2FE, 0.58f),  // 纯粹冷冽冰晶顶棱
                      makeColor(0x7DD3FC, 0.36f),
                      makeColor(0x7DD3FC, 0.24f),
                      makeColor(0x7DD3FC, 0.15f),
                      makeColor(0xE0F2FE, 0.09f),
                      makeColor(0xBAE6FD, 0.36f),
                      makeColor(0xF0F9FF, 0.44f),
                      makeColor(0x7DD3FC, 0.46f),  // 纯冷冰蓝微晶高光
                      makeColor(0xE0F2FE, 0.40f),  // 冰白微晶折射点
                      makeColor(0x38BDF8, 0.34f),
                  }
                : AmbientGlassPalette{
                      makeColor(0x0EA5E9, 0.46f),
                      makeColor(0x38BDF8, 0.32f),
                      makeColor(0x38BDF8, 0.20f),
                      makeColor(0x0EA5E9, 0.13f),
                      makeColor(0xBAE6FD, 0.12f),
                      makeColor(0x0369A1, 0.30f),
                      makeColor(0x0284C7, 0.35f),
                      makeColor(0x0284C7, 0.40f),
                      makeColor(0x38BDF8, 0.38f),
                      makeColor(0x0EA5E9, 0.32f),
                  };

        case SeasonalTheme::NewYear:
            return isDark
                ? AmbientGlassPalette{
                      makeColor(0xFEF3C7, 0.56f),  // 香槟暖金丝光顶棱
                      makeColor(0xF59E0B, 0.34f),
                      makeColor(0xFBBF24, 0.21f),
                      makeColor(0xFBBF24, 0.14f),
                      makeColor(0xFEF3C7, 0.08f),
                      makeColor(0xFDE68A, 0.36f),  // 精密四角星芒细线
                      makeColor(0xFEF9C3, 0.44f),  // 香槟微金尘
                      makeColor(0xFEF9C3, 0.50f),
                      makeColor(0xFBBF24, 0.40f),
                      makeColor(0xFDE68A, 0.36f),
                  }
                : AmbientGlassPalette{
                      makeColor(0xD97706, 0.42f),
                      makeColor(0xF59E0B, 0.28f),
                      makeColor(0xF59E0B, 0.18f),
                      makeColor(0xF59E0B, 0.12f),
                      makeColor(0xFDE68A, 0.10f),
                      makeColor(0xB45309, 0.31f),
                      makeColor(0xD97706, 0.36f),
                      makeColor(0xD97706, 0.42f),
                      makeColor(0xF59E0B, 0.36f),
                      makeColor(0xB45309, 0.32f),
                  };

        case SeasonalTheme::SpringFestival:
            return isDark
                ? AmbientGlassPalette{
                      makeColor(0xFDE68A, 0.54f),  // 东方暖金中段丝光
                      makeColor(0xEF4444, 0.32f),  // 克制朱砂双侧柔融
                      makeColor(0xF59E0B, 0.18f),
                      makeColor(0xEF4444, 0.11f),  // 极淡朱砂外角晕
                      makeColor(0xFDE68A, 0.10f),  // 温润暖金内辉
                      makeColor(0xFDE68A, 0.32f),  // 现代单线祥云细纹
                      makeColor(0xFEF08A, 0.40f),  // 暖金微尘
                      makeColor(0xF87171, 0.36f),
                      makeColor(0xFDE68A, 0.44f),
                      makeColor(0xF59E0B, 0.34f),
                  }
                : AmbientGlassPalette{
                      makeColor(0xD97706, 0.42f),
                      makeColor(0xDC2626, 0.28f),
                      makeColor(0xEF4444, 0.15f),
                      makeColor(0xDC2626, 0.09f),
                      makeColor(0xF59E0B, 0.10f),
                      makeColor(0xB45309, 0.28f),
                      makeColor(0xD97706, 0.34f),
                      makeColor(0xDC2626, 0.32f),
                      makeColor(0xD97706, 0.38f),
                      makeColor(0xB45309, 0.30f),
                  };

        case SeasonalTheme::MidAutumn:
            return isDark
                ? AmbientGlassPalette{
                      makeColor(0xFEF9C3, 0.50f),  // 温润月白淡金丝光
                      makeColor(0xCBD5E1, 0.30f),  // 清辉银白柔渡
                      makeColor(0xE2E8F0, 0.18f),
                      makeColor(0xCBD5E1, 0.12f),  // 银月光晕
                      makeColor(0xFEF08A, 0.09f),  // 淡金月辉内核
                      makeColor(0xFEF08A, 0.27f),  // 现代几何弦月细线水印（低透明压印感）
                      makeColor(0xF8FAFC, 0.38f),  // 银白微星光点
                      makeColor(0xFEF9C3, 0.42f),
                      makeColor(0xE2E8F0, 0.34f),
                      makeColor(0xCBD5E1, 0.28f),
                  }
                : AmbientGlassPalette{
                      makeColor(0xB45309, 0.36f),
                      makeColor(0x64748B, 0.24f),
                      makeColor(0x94A3B8, 0.16f),
                      makeColor(0x94A3B8, 0.11f),
                      makeColor(0xF59E0B, 0.08f),
                      makeColor(0x92400E, 0.24f),
                      makeColor(0x475569, 0.30f),
                      makeColor(0xB45309, 0.34f),
                      makeColor(0x64748B, 0.28f),
                      makeColor(0x94A3B8, 0.24f),
                  };

        case SeasonalTheme::None:
        default:
            return {};
    }
}

ComPtr<ID2D1StrokeStyle> createRoundStrokeStyle(ID2D1Factory* factory) {
    ComPtr<ID2D1StrokeStyle> style;
    const D2D1_STROKE_STYLE_PROPERTIES props = D2D1::StrokeStyleProperties(
        D2D1_CAP_STYLE_ROUND,
        D2D1_CAP_STYLE_ROUND,
        D2D1_CAP_STYLE_ROUND,
        D2D1_LINE_JOIN_ROUND,
        4.0f,
        D2D1_DASH_STYLE_SOLID,
        0.0f);
    factory->CreateStrokeStyle(&props, nullptr, 0, style.GetAddressOf());
    return style;
}

/// 沿水平方向两端平滑渐隐至 alpha=0 的纯柔光带（零硬描边）
void fillHorizontalFadeBand(
    ID2D1RenderTarget* rt,
    float x0,
    float x1,
    float y0,
    float height,
    const D2D1_COLOR_F& edgeTint,
    const D2D1_COLOR_F& centerTint) {
    if (x1 - x0 < 8.0f || height <= 0.1f) {
        return;
    }
    const D2D1_COLOR_F edgeClear = scaleAlpha(edgeTint, 0.0f);
    const std::array<D2D1_GRADIENT_STOP, 5> stops = {{
        {0.00f, edgeClear},
        {0.18f, edgeTint},
        {0.50f, centerTint},
        {0.82f, edgeTint},
        {1.00f, edgeClear},
    }};
    ComPtr<ID2D1GradientStopCollection> stopColl;
    ComPtr<ID2D1LinearGradientBrush> brush;
    if (SUCCEEDED(rt->CreateGradientStopCollection(
            stops.data(), static_cast<UINT32>(stops.size()), stopColl.GetAddressOf())) &&
        stopColl) {
        rt->CreateLinearGradientBrush(
            D2D1::LinearGradientBrushProperties(D2D1::Point2F(x0, y0), D2D1::Point2F(x1, y0)),
            stopColl.Get(),
            brush.GetAddressOf());
    }
    if (brush) {
        rt->FillRectangle(D2D1::RectF(x0, y0, x1, y0 + height), brush.Get());
    }
}

/// 绘制径向柔雾角晕（4 段平方衰减，完全无边缘阶梯）
void fillRadialCornerGlow(
    ID2D1RenderTarget* rt,
    D2D1_POINT_2F center,
    float rx,
    float ry,
    const D2D1_COLOR_F& peakColor) {
    if (rx <= 1.0f || ry <= 1.0f || peakColor.a <= 0.002f) {
        return;
    }
    const std::array<D2D1_GRADIENT_STOP, 4> stops = {{
        {0.00f, peakColor},
        {0.34f, scaleAlpha(peakColor, 0.50f)},
        {0.70f, scaleAlpha(peakColor, 0.16f)},
        {1.00f, scaleAlpha(peakColor, 0.00f)},
    }};
    ComPtr<ID2D1GradientStopCollection> stopColl;
    ComPtr<ID2D1RadialGradientBrush> brush;
    if (SUCCEEDED(rt->CreateGradientStopCollection(
            stops.data(), static_cast<UINT32>(stops.size()), stopColl.GetAddressOf())) &&
        stopColl) {
        rt->CreateRadialGradientBrush(
            D2D1::RadialGradientBrushProperties(center, D2D1::Point2F(0.0f, 0.0f), rx, ry),
            stopColl.Get(),
            brush.GetAddressOf());
    }
    if (brush) {
        rt->FillEllipse(D2D1::Ellipse(center, rx, ry), brush.Get());
    }
}

/// 绘制极克制的双层散景微光点（外柔光晕 + 内微亮核）
void drawBokehMicroGlint(
    ID2D1RenderTarget* rt,
    D2D1_POINT_2F center,
    float haloRadius,
    float coreRadius,
    const D2D1_COLOR_F& color,
    float opacityMul) {
    fillRadialCornerGlow(rt, center, haloRadius, haloRadius, scaleAlpha(color, 0.36f * opacityMul));
    ComPtr<ID2D1SolidColorBrush> coreBrush;
    rt->CreateSolidColorBrush(scaleAlpha(color, opacityMul), coreBrush.GetAddressOf());
    if (coreBrush) {
        rt->FillEllipse(D2D1::Ellipse(center, coreRadius, coreRadius), coreBrush.Get());
    }
}

/// 层 1：零硬描边柔光顶棱 / 柔雾雪韵（水平两端与竖向双向平滑羽化渐隐）
void drawSoftLuminousTopEdge(
    ID2D1RenderTarget* rt,
    const D2D1_RECT_F& panelRect,
    float cornerRadius,
    float scale,
    SeasonalTheme theme,
    const AmbientGlassPalette& pal,
    float opacityMul) {
    const float w = panelRect.right - panelRect.left;
    const float insetX = (std::min)(cornerRadius * 0.42f, w * 0.08f);
    const float x0 = panelRect.left + insetX;
    const float x1 = panelRect.right - insetX;
    const float span = x1 - x0;
    if (span < 24.0f * scale) {
        return;
    }

    const float yTop = panelRect.top;
    const bool isWinterFrost =
        (theme == SeasonalTheme::Christmas || theme == SeasonalTheme::WinterSnow);

    // 竖向 3 层递减透明度柔雾叠加：从顶缘向下平滑羽化 2.4~4.0px，彻底零硬描边
    const float featherH = (isWinterFrost ? 3.8f : (theme == SeasonalTheme::NewYear ? 2.6f : 3.0f)) * scale;
    fillHorizontalFadeBand(
        rt, x0, x1, yTop, featherH,
        scaleAlpha(pal.rimFeather, 0.34f * opacityMul),
        scaleAlpha(pal.rimFeather, 0.56f * opacityMul));
    fillHorizontalFadeBand(
        rt, x0 + span * 0.04f, x1 - span * 0.04f, yTop, featherH * 0.56f,
        scaleAlpha(pal.rimEdge, 0.58f * opacityMul),
        scaleAlpha(pal.rimCore, 0.48f * opacityMul));

    // 核心极细玻璃顶棱折射高光线（1.1~1.4px，丝滑融入毛玻璃上缘）
    const float coreH = (theme == SeasonalTheme::NewYear ? 1.45f : 1.15f) * scale;
    fillHorizontalFadeBand(
        rt, x0 + span * 0.06f, x1 - span * 0.06f, yTop + 0.15f * scale, coreH,
        scaleAlpha(pal.rimEdge, 0.72f * opacityMul),
        scaleAlpha(pal.rimCore, 0.92f * opacityMul));

    // 元旦跨年：顶棱轻盈香槟金芒微高光点
    if (theme == SeasonalTheme::NewYear) {
        for (float frac : {0.26f, 0.72f}) {
            const D2D1_POINT_2F pt = D2D1::Point2F(x0 + span * frac, yTop + 0.95f * scale);
            fillRadialCornerGlow(
                rt, pt, 13.0f * scale, 2.2f * scale, scaleAlpha(pal.glintA, 0.42f * opacityMul));
            ComPtr<ID2D1SolidColorBrush> sparkBrush;
            rt->CreateSolidColorBrush(scaleAlpha(pal.glintA, 0.68f * opacityMul), sparkBrush.GetAddressOf());
            if (sparkBrush) {
                rt->FillEllipse(D2D1::Ellipse(pt, 1.05f * scale, 1.05f * scale), sparkBrush.Get());
            }
        }
    }
}

/// 坐标映射：以面板角点为原点，沿 dirX 向内延展、向下延展
D2D1_POINT_2F cornerPt(D2D1_POINT_2F origin, float dirX, float dx, float dy, float unit) noexcept {
    return D2D1::Point2F(origin.x + dirX * dx * unit, origin.y + dy * unit);
}

/// 层 2A：圣诞 & 冬日初雪 — Antigravity 同款玻璃边缘精细霜花 (Corner Frost Vignette)
void drawWinterFrostCornerVignette(
    ID2D1RenderTarget* rt,
    ID2D1StrokeStyle* roundStroke,
    const D2D1_RECT_F& panelRect,
    const SeasonalToolbarPlacement& placement,
    float scale,
    bool isChristmas,
    const AmbientGlassPalette& pal) {
    const float panelW = panelRect.right - panelRect.left;
    const float panelH = panelRect.bottom - panelRect.top;
    const float unit = (std::min)(panelH * 0.88f, 44.0f * scale) / 42.0f;
    const float op = placement.ambientOpacity;

    const float primaryDirX = placement.mirroredRtl ? 1.0f : -1.0f;
    const D2D1_POINT_2F origin = placement.primaryCornerOrigin;

    // 1. 角落双层柔雾径向角晕（外阔极淡冷雾 + 极角霜白轻核）
    fillRadialCornerGlow(
        rt,
        cornerPt(origin, primaryDirX, 2.0f, 2.0f, unit),
        (std::min)(panelW * 0.25f, 84.0f * unit),
        (std::min)(panelH * 0.98f, 44.0f * unit),
        scaleAlpha(pal.cornerMistA, op));
    fillRadialCornerGlow(
        rt,
        cornerPt(origin, primaryDirX, 3.0f, 3.0f, unit),
        (std::min)(panelW * 0.11f, 32.0f * unit),
        (std::min)(panelH * 0.65f, 22.0f * unit),
        scaleAlpha(pal.cornerMistB, op));

    // 2. 15 根纤细枝状微冰晶霜丝（0.60~0.85px，越靠角落越清亮、向内迅速衰减透明）
    struct Filament {
        float x0, y0, x1, y1, alphaMul, strokeW;
    };
    static constexpr std::array<Filament, 15> kFilaments = {{
        // 脉络 A：沿顶缘内侧轻盈伸展
        {2.8f, 2.2f, 18.2f, 4.4f, 1.00f, 0.84f},
        {18.2f, 4.4f, 35.6f, 7.4f, 0.64f, 0.72f},
        {35.6f, 7.4f, 53.0f, 5.2f, 0.30f, 0.62f},
        {11.6f, 3.5f, 19.4f, 1.5f, 0.78f, 0.68f},
        {18.2f, 4.4f, 25.4f, 11.0f, 0.64f, 0.68f},
        {29.0f, 6.3f, 37.5f, 12.2f, 0.42f, 0.64f},
        {41.8f, 6.8f, 48.2f, 10.6f, 0.26f, 0.60f},
        // 脉络 B：35° 斜向内角核心结晶枝
        {2.5f, 3.0f, 14.4f, 12.0f, 0.94f, 0.82f},
        {14.4f, 12.0f, 26.2f, 20.0f, 0.56f, 0.70f},
        {26.2f, 20.0f, 34.8f, 23.2f, 0.26f, 0.60f},
        {14.4f, 12.0f, 22.8f, 13.6f, 0.62f, 0.66f},
        {14.4f, 12.0f, 16.0f, 20.2f, 0.56f, 0.66f},
        // 脉络 C：沿侧缘向下自然延展的短霜枝
        {3.2f, 5.0f, 7.2f, 19.2f, 0.84f, 0.78f},
        {7.2f, 19.2f, 5.0f, 30.8f, 0.44f, 0.64f},
        {7.2f, 19.2f, 13.6f, 24.8f, 0.46f, 0.64f},
    }};

    for (const auto& f : kFilaments) {
        ComPtr<ID2D1SolidColorBrush> br;
        rt->CreateSolidColorBrush(scaleAlpha(pal.motifPrimary, f.alphaMul * op), br.GetAddressOf());
        if (!br) {
            continue;
        }
        rt->DrawLine(
            cornerPt(origin, primaryDirX, f.x0, f.y0, unit),
            cornerPt(origin, primaryDirX, f.x1, f.y1, unit),
            br.Get(),
            (std::max)(0.58f, f.strokeW * scale),
            roundStroke);
    }

    // 霜脉核心交汇处极微缩六角线框冰晶核（半径仅 3.1u，与霜丝自然融为一体）
    {
        ComPtr<ID2D1SolidColorBrush> nodeBr;
        rt->CreateSolidColorBrush(scaleAlpha(pal.motifPrimary, 0.58f * op), nodeBr.GetAddressOf());
        if (nodeBr) {
            const D2D1_POINT_2F nc = cornerPt(origin, primaryDirX, 14.4f, 12.0f, unit);
            const float nr = 3.1f * unit;
            for (int k = 0; k < 3; ++k) {
                const float ang = static_cast<float>(k) * (kPi / 3.0f);
                const float dx = std::cos(ang) * nr;
                const float dy = std::sin(ang) * nr;
                rt->DrawLine(
                    D2D1::Point2F(nc.x - dx, nc.y - dy),
                    D2D1::Point2F(nc.x + dx, nc.y + dy),
                    nodeBr.Get(),
                    (std::max)(0.58f, 0.64f * scale),
                    roundStroke);
            }
        }
    }

    // 3. 16 颗极细微霜尘颗粒（0.58~1.05px，越靠外角越密越亮、向内衰减）
    struct DustSpeck {
        float x, y, r, alphaMul;
    };
    static constexpr std::array<DustSpeck, 16> kDust = {{
        {5.2f, 6.8f, 1.05f, 0.94f},  {9.8f, 2.8f, 0.85f, 0.88f},
        {11.4f, 8.6f, 0.72f, 0.80f}, {4.2f, 13.5f, 0.94f, 0.82f},
        {16.8f, 7.2f, 0.76f, 0.72f}, {22.0f, 3.6f, 0.88f, 0.68f},
        {19.4f, 15.6f, 0.68f, 0.62f}, {10.6f, 17.4f, 0.82f, 0.66f},
        {27.4f, 9.4f, 0.76f, 0.54f}, {33.0f, 4.2f, 0.66f, 0.50f},
        {24.6f, 22.8f, 0.64f, 0.42f}, {8.2f, 26.6f, 0.74f, 0.48f},
        {39.2f, 8.5f, 0.70f, 0.36f}, {46.4f, 4.8f, 0.62f, 0.28f},
        {31.4f, 17.0f, 0.60f, 0.32f}, {55.5f, 7.0f, 0.58f, 0.22f},
    }};
    for (const auto& d : kDust) {
        ComPtr<ID2D1SolidColorBrush> br;
        rt->CreateSolidColorBrush(scaleAlpha(pal.motifDust, d.alphaMul * op), br.GetAddressOf());
        if (br) {
            const float rad = d.r * scale;
            rt->FillEllipse(
                D2D1::Ellipse(cornerPt(origin, primaryDirX, d.x, d.y, unit), rad, rad), br.Get());
        }
    }

    // 4. Christmas vs WinterSnow 精致气质分化：
    //    Christmas 嵌入 3 枚极克制暖红/松绿/香槟散景微光；WinterSnow 保持纯粹冷冽冰蓝微晶高光
    if (isChristmas) {
        drawBokehMicroGlint(
            rt, cornerPt(origin, primaryDirX, 10.6f, 9.2f, unit), 2.8f * unit, 1.10f * unit, pal.glintA, op);
        drawBokehMicroGlint(
            rt, cornerPt(origin, primaryDirX, 21.8f, 6.2f, unit), 2.5f * unit, 1.00f * unit, pal.glintB, op);
        drawBokehMicroGlint(
            rt, cornerPt(origin, primaryDirX, 16.0f, 17.4f, unit), 2.3f * unit, 0.92f * unit, pal.glintC, op);
    } else {
        drawBokehMicroGlint(
            rt, cornerPt(origin, primaryDirX, 11.2f, 9.0f, unit), 2.6f * unit, 1.02f * unit, pal.glintA, op);
        drawBokehMicroGlint(
            rt, cornerPt(origin, primaryDirX, 22.4f, 7.4f, unit), 2.2f * unit, 0.88f * unit, pal.glintB, op);
    }

    // 5. 远端左肩角极淡呼应冷雾 + 3 根超短微霜丝（严格约束在最外角 <= 11u，绝不碰触按钮）
    if (placement.drawSecondaryShoulder) {
        const float secDirX = -primaryDirX;
        const D2D1_POINT_2F secOrigin = placement.secondaryCornerOrigin;
        fillRadialCornerGlow(
            rt,
            cornerPt(secOrigin, secDirX, 2.0f, 2.0f, unit),
            (std::min)(panelW * 0.08f, 30.0f * unit),
            (std::min)(panelH * 0.56f, 20.0f * unit),
            scaleAlpha(pal.cornerMistA, 0.44f * op));

        static constexpr std::array<Filament, 3> kShoulderFilaments = {{
            {2.2f, 2.2f, 9.6f, 4.0f, 0.46f, 0.66f},
            {2.0f, 3.4f, 7.0f, 8.6f, 0.38f, 0.62f},
            {5.8f, 3.2f, 10.4f, 7.4f, 0.26f, 0.58f},
        }};
        for (const auto& f : kShoulderFilaments) {
            ComPtr<ID2D1SolidColorBrush> br;
            rt->CreateSolidColorBrush(scaleAlpha(pal.motifPrimary, f.alphaMul * op), br.GetAddressOf());
            if (br) {
                rt->DrawLine(
                    cornerPt(secOrigin, secDirX, f.x0, f.y0, unit),
                    cornerPt(secOrigin, secDirX, f.x1, f.y1, unit),
                    br.Get(),
                    (std::max)(0.55f, f.strokeW * scale),
                    roundStroke);
            }
        }
    }
}

/// 精密几何四角星芒微印记（极细线条轮廓 + 内部十字微芒，彻底告别笨重实心贴纸）
void drawFineFourPointStarMotif(
    ID2D1RenderTarget* rt,
    ID2D1Factory* factory,
    ID2D1StrokeStyle* roundStroke,
    D2D1_POINT_2F center,
    float outerR,
    float innerR,
    float strokeW,
    const D2D1_COLOR_F& lineColor) {
    ComPtr<ID2D1PathGeometry> geo;
    if (FAILED(factory->CreatePathGeometry(geo.GetAddressOf())) || !geo) {
        return;
    }
    ComPtr<ID2D1GeometrySink> sink;
    if (FAILED(geo->Open(sink.GetAddressOf())) || !sink) {
        return;
    }
    sink->BeginFigure(D2D1::Point2F(center.x, center.y - outerR), D2D1_FIGURE_BEGIN_FILLED);
    sink->AddQuadraticBezier(D2D1::QuadraticBezierSegment(
        D2D1::Point2F(center.x + innerR, center.y - innerR),
        D2D1::Point2F(center.x + outerR, center.y)));
    sink->AddQuadraticBezier(D2D1::QuadraticBezierSegment(
        D2D1::Point2F(center.x + innerR, center.y + innerR),
        D2D1::Point2F(center.x, center.y + outerR)));
    sink->AddQuadraticBezier(D2D1::QuadraticBezierSegment(
        D2D1::Point2F(center.x - innerR, center.y + innerR),
        D2D1::Point2F(center.x - outerR, center.y)));
    sink->AddQuadraticBezier(D2D1::QuadraticBezierSegment(
        D2D1::Point2F(center.x - innerR, center.y - innerR),
        D2D1::Point2F(center.x, center.y - outerR)));
    sink->EndFigure(D2D1_FIGURE_END_CLOSED);
    if (FAILED(sink->Close())) {
        return;
    }

    // 极轻玻璃压印内透填充（仅线条透明度的 22%）+ 极细星芒轮廓
    ComPtr<ID2D1SolidColorBrush> fillBr, lineBr;
    rt->CreateSolidColorBrush(scaleAlpha(lineColor, 0.22f), fillBr.GetAddressOf());
    rt->CreateSolidColorBrush(lineColor, lineBr.GetAddressOf());
    if (fillBr) {
        rt->FillGeometry(geo.Get(), fillBr.Get());
    }
    if (lineBr) {
        rt->DrawGeometry(geo.Get(), lineBr.Get(), strokeW, roundStroke);
        const float axisR = outerR * 0.72f;
        rt->DrawLine(
            D2D1::Point2F(center.x - axisR, center.y),
            D2D1::Point2F(center.x + axisR, center.y),
            lineBr.Get(),
            strokeW * 0.72f,
            roundStroke);
        rt->DrawLine(
            D2D1::Point2F(center.x, center.y - axisR),
            D2D1::Point2F(center.x, center.y + axisR),
            lineBr.Get(),
            strokeW * 0.72f,
            roundStroke);
    }
}

/// 层 2B：元旦跨年 — 香槟微光角晕 + 精密四角星芒微印记 + 稀疏微金尘
void drawNewYearCornerVignette(
    ID2D1RenderTarget* rt,
    ID2D1Factory* factory,
    ID2D1StrokeStyle* roundStroke,
    const D2D1_RECT_F& panelRect,
    const SeasonalToolbarPlacement& placement,
    float scale,
    const AmbientGlassPalette& pal) {
    const float panelW = panelRect.right - panelRect.left;
    const float panelH = panelRect.bottom - panelRect.top;
    const float unit = (std::min)(panelH * 0.88f, 44.0f * scale) / 42.0f;
    const float op = placement.ambientOpacity;
    const float dirX = placement.mirroredRtl ? 1.0f : -1.0f;
    const D2D1_POINT_2F origin = placement.primaryCornerOrigin;

    fillRadialCornerGlow(
        rt,
        cornerPt(origin, dirX, 4.0f, 3.0f, unit),
        (std::min)(panelW * 0.24f, 78.0f * unit),
        (std::min)(panelH * 0.95f, 42.0f * unit),
        scaleAlpha(pal.cornerMistA, op));
    fillRadialCornerGlow(
        rt,
        cornerPt(origin, dirX, 12.0f, 10.0f, unit),
        (std::min)(panelW * 0.12f, 34.0f * unit),
        (std::min)(panelH * 0.65f, 22.0f * unit),
        scaleAlpha(pal.cornerMistB, op));

    // 3 枚大小错落、向内渐隐的精密几何四角星芒
    const float sw = (std::max)(0.62f, 0.72f * scale);
    drawFineFourPointStarMotif(
        rt, factory, roundStroke,
        cornerPt(origin, dirX, 15.5f, 12.0f, unit), 6.0f * unit, 1.35f * unit, sw,
        scaleAlpha(pal.motifPrimary, 0.92f * op));
    drawFineFourPointStarMotif(
        rt, factory, roundStroke,
        cornerPt(origin, dirX, 30.2f, 7.2f, unit), 3.7f * unit, 0.85f * unit, sw * 0.92f,
        scaleAlpha(pal.motifPrimary, 0.64f * op));
    drawFineFourPointStarMotif(
        rt, factory, roundStroke,
        cornerPt(origin, dirX, 24.4f, 21.4f, unit), 2.5f * unit, 0.60f * unit, sw * 0.85f,
        scaleAlpha(pal.motifPrimary, 0.46f * op));

    // 12 颗大小错落微金尘，向内渐隐
    static constexpr std::array<std::array<float, 4>, 12> kGoldDust = {{
        {6.2f, 5.4f, 1.10f, 0.90f},  {9.0f, 16.2f, 0.82f, 0.76f},
        {21.2f, 4.4f, 0.92f, 0.74f}, {19.5f, 17.5f, 0.72f, 0.64f},
        {27.6f, 14.2f, 0.84f, 0.56f}, {36.8f, 5.6f, 0.78f, 0.48f},
        {35.2f, 15.8f, 0.66f, 0.42f}, {12.4f, 24.8f, 0.70f, 0.46f},
        {43.5f, 9.4f, 0.72f, 0.36f}, {49.0f, 5.2f, 0.62f, 0.28f},
        {30.5f, 25.0f, 0.60f, 0.30f}, {55.5f, 8.2f, 0.58f, 0.22f},
    }};
    for (const auto& d : kGoldDust) {
        ComPtr<ID2D1SolidColorBrush> br;
        rt->CreateSolidColorBrush(scaleAlpha(pal.motifDust, d[3] * op), br.GetAddressOf());
        if (br) {
            const float r = d[2] * scale;
            rt->FillEllipse(D2D1::Ellipse(cornerPt(origin, dirX, d[0], d[1], unit), r, r), br.Get());
        }
    }

    if (placement.drawSecondaryShoulder) {
        fillRadialCornerGlow(
            rt,
            cornerPt(placement.secondaryCornerOrigin, -dirX, 2.0f, 2.0f, unit),
            (std::min)(panelW * 0.08f, 28.0f * unit),
            (std::min)(panelH * 0.55f, 18.0f * unit),
            scaleAlpha(pal.cornerMistA, 0.40f * op));
    }
}

/// 层 2C：农历春节 — 温润朱砂暖金角晕 + 2 缕极简现代单线祥云几何细纹 + 微金点
void drawSpringFestivalCornerVignette(
    ID2D1RenderTarget* rt,
    ID2D1Factory* factory,
    ID2D1StrokeStyle* roundStroke,
    const D2D1_RECT_F& panelRect,
    const SeasonalToolbarPlacement& placement,
    float scale,
    const AmbientGlassPalette& pal) {
    const float panelW = panelRect.right - panelRect.left;
    const float panelH = panelRect.bottom - panelRect.top;
    const float unit = (std::min)(panelH * 0.88f, 44.0f * scale) / 42.0f;
    const float op = placement.ambientOpacity;
    const float dirX = placement.mirroredRtl ? 1.0f : -1.0f;
    const D2D1_POINT_2F origin = placement.primaryCornerOrigin;

    // 克制朱砂外晕 + 温润暖金内透
    fillRadialCornerGlow(
        rt,
        cornerPt(origin, dirX, 4.0f, 4.0f, unit),
        (std::min)(panelW * 0.24f, 80.0f * unit),
        (std::min)(panelH * 0.96f, 44.0f * unit),
        scaleAlpha(pal.cornerMistA, op));
    fillRadialCornerGlow(
        rt,
        cornerPt(origin, dirX, 14.0f, 9.0f, unit),
        (std::min)(panelW * 0.14f, 42.0f * unit),
        (std::min)(panelH * 0.68f, 24.0f * unit),
        scaleAlpha(pal.cornerMistB, op));

    // 主单线现代祥云细纹（连绵回卷，流畅克制）
    auto drawCloudRibbon = [&](const std::array<D2D1_POINT_2F, 7>& pts, float strokeW, const D2D1_COLOR_F& col) {
        ComPtr<ID2D1PathGeometry> geo;
        if (FAILED(factory->CreatePathGeometry(geo.GetAddressOf())) || !geo) {
            return;
        }
        ComPtr<ID2D1GeometrySink> sink;
        if (FAILED(geo->Open(sink.GetAddressOf())) || !sink) {
            return;
        }
        sink->BeginFigure(pts[0], D2D1_FIGURE_BEGIN_HOLLOW);
        sink->AddBezier(D2D1::BezierSegment(pts[1], pts[2], pts[3]));
        sink->AddBezier(D2D1::BezierSegment(pts[4], pts[5], pts[6]));
        sink->EndFigure(D2D1_FIGURE_END_OPEN);
        if (SUCCEEDED(sink->Close())) {
            ComPtr<ID2D1SolidColorBrush> br;
            rt->CreateSolidColorBrush(col, br.GetAddressOf());
            if (br) {
                rt->DrawGeometry(geo.Get(), br.Get(), strokeW, roundStroke);
            }
        }
    };

    const std::array<D2D1_POINT_2F, 7> cloud1 = {{
        cornerPt(origin, dirX, 3.5f, 11.2f, unit),
        cornerPt(origin, dirX, 9.5f, 3.2f, unit),
        cornerPt(origin, dirX, 18.5f, 15.8f, unit),
        cornerPt(origin, dirX, 25.5f, 8.8f, unit),
        cornerPt(origin, dirX, 30.8f, 3.8f, unit),
        cornerPt(origin, dirX, 37.5f, 11.8f, unit),
        cornerPt(origin, dirX, 44.5f, 7.6f, unit),
    }};
    drawCloudRibbon(cloud1, (std::max)(0.74f, 0.88f * scale), scaleAlpha(pal.motifPrimary, 0.88f * op));

    const std::array<D2D1_POINT_2F, 7> cloud2 = {{
        cornerPt(origin, dirX, 6.8f, 22.0f, unit),
        cornerPt(origin, dirX, 13.5f, 15.6f, unit),
        cornerPt(origin, dirX, 21.0f, 25.8f, unit),
        cornerPt(origin, dirX, 28.5f, 19.6f, unit),
        cornerPt(origin, dirX, 33.2f, 15.8f, unit),
        cornerPt(origin, dirX, 38.8f, 20.4f, unit),
        cornerPt(origin, dirX, 43.0f, 18.2f, unit),
    }};
    drawCloudRibbon(cloud2, (std::max)(0.64f, 0.74f * scale), scaleAlpha(pal.glintA, 0.56f * op));

    // 10 颗温润微金尘点
    static constexpr std::array<std::array<float, 4>, 10> kGoldPoints = {{
        {7.8f, 5.2f, 0.96f, 0.84f},  {15.4f, 13.6f, 0.80f, 0.72f},
        {21.0f, 5.8f, 0.86f, 0.68f}, {11.2f, 24.4f, 0.76f, 0.62f},
        {29.6f, 12.2f, 0.82f, 0.54f}, {35.8f, 6.2f, 0.70f, 0.44f},
        {24.6f, 24.8f, 0.68f, 0.42f}, {41.2f, 13.4f, 0.66f, 0.34f},
        {48.0f, 7.2f, 0.62f, 0.28f}, {18.2f, 28.0f, 0.60f, 0.30f},
    }};
    for (const auto& d : kGoldPoints) {
        ComPtr<ID2D1SolidColorBrush> br;
        rt->CreateSolidColorBrush(scaleAlpha(pal.motifDust, d[3] * op), br.GetAddressOf());
        if (br) {
            const float r = d[2] * scale;
            rt->FillEllipse(D2D1::Ellipse(cornerPt(origin, dirX, d[0], d[1], unit), r, r), br.Get());
        }
    }

    if (placement.drawSecondaryShoulder) {
        fillRadialCornerGlow(
            rt,
            cornerPt(placement.secondaryCornerOrigin, -dirX, 2.0f, 2.0f, unit),
            (std::min)(panelW * 0.08f, 28.0f * unit),
            (std::min)(panelH * 0.55f, 18.0f * unit),
            scaleAlpha(pal.cornerMistB, 0.42f * op));
    }
}

/// 层 2D：中秋月华 — 柔和银月光晕 + 极淡现代几何弦月细线水印 + 微星光点
void drawMidAutumnCornerVignette(
    ID2D1RenderTarget* rt,
    ID2D1Factory* factory,
    ID2D1StrokeStyle* roundStroke,
    const D2D1_RECT_F& panelRect,
    const SeasonalToolbarPlacement& placement,
    float scale,
    const AmbientGlassPalette& pal) {
    const float panelW = panelRect.right - panelRect.left;
    const float panelH = panelRect.bottom - panelRect.top;
    const float unit = (std::min)(panelH * 0.88f, 44.0f * scale) / 42.0f;
    const float op = placement.ambientOpacity;
    const float dirX = placement.mirroredRtl ? 1.0f : -1.0f;
    const D2D1_POINT_2F origin = placement.primaryCornerOrigin;

    fillRadialCornerGlow(
        rt,
        cornerPt(origin, dirX, 14.0f, 12.0f, unit),
        (std::min)(panelW * 0.24f, 76.0f * unit),
        (std::min)(panelH * 0.96f, 42.0f * unit),
        scaleAlpha(pal.cornerMistA, op));
    fillRadialCornerGlow(
        rt,
        cornerPt(origin, dirX, 17.0f, 14.0f, unit),
        (std::min)(panelW * 0.11f, 26.0f * unit),
        (std::min)(panelH * 0.65f, 22.0f * unit),
        scaleAlpha(pal.cornerMistB, op));

    // 极淡现代几何弦月细线水印（单线压印在玻璃内部，绝非实心黄块）
    auto mp = [&](float lx, float ly) {
        return cornerPt(origin, dirX, 16.8f + lx, 14.6f + ly, unit);
    };
    ComPtr<ID2D1PathGeometry> moonGeo;
    if (SUCCEEDED(factory->CreatePathGeometry(moonGeo.GetAddressOf())) && moonGeo) {
        ComPtr<ID2D1GeometrySink> sink;
        if (SUCCEEDED(moonGeo->Open(sink.GetAddressOf())) && sink) {
            sink->BeginFigure(mp(-2.8f, -7.2f), D2D1_FIGURE_BEGIN_FILLED);
            sink->AddBezier(D2D1::BezierSegment(mp(5.8f, -7.4f), mp(7.8f, 5.4f), mp(-2.4f, 6.8f)));
            sink->AddBezier(D2D1::BezierSegment(mp(2.6f, 3.6f), mp(1.9f, -4.0f), mp(-2.8f, -7.2f)));
            sink->EndFigure(D2D1_FIGURE_END_CLOSED);
            if (SUCCEEDED(sink->Close())) {
                ComPtr<ID2D1SolidColorBrush> fillBr, lineBr;
                rt->CreateSolidColorBrush(scaleAlpha(pal.motifPrimary, 0.22f * op), fillBr.GetAddressOf());
                rt->CreateSolidColorBrush(scaleAlpha(pal.motifPrimary, 0.96f * op), lineBr.GetAddressOf());
                if (fillBr) {
                    rt->FillGeometry(moonGeo.Get(), fillBr.Get());
                }
                if (lineBr) {
                    rt->DrawGeometry(moonGeo.Get(), lineBr.Get(), (std::max)(0.74f, 0.86f * scale), roundStroke);
                }
            }
        }
    }

    // 月下极淡轻云单丝
    ComPtr<ID2D1PathGeometry> mistGeo;
    if (SUCCEEDED(factory->CreatePathGeometry(mistGeo.GetAddressOf())) && mistGeo) {
        ComPtr<ID2D1GeometrySink> sink;
        if (SUCCEEDED(mistGeo->Open(sink.GetAddressOf())) && sink) {
            sink->BeginFigure(cornerPt(origin, dirX, 7.5f, 24.4f, unit), D2D1_FIGURE_BEGIN_HOLLOW);
            sink->AddBezier(D2D1::BezierSegment(
                cornerPt(origin, dirX, 16.5f, 21.4f, unit),
                cornerPt(origin, dirX, 25.0f, 27.0f, unit),
                cornerPt(origin, dirX, 36.5f, 23.0f, unit)));
            sink->EndFigure(D2D1_FIGURE_END_OPEN);
            if (SUCCEEDED(sink->Close())) {
                ComPtr<ID2D1SolidColorBrush> mistBr;
                rt->CreateSolidColorBrush(scaleAlpha(pal.motifDust, 0.42f * op), mistBr.GetAddressOf());
                if (mistBr) {
                    rt->DrawGeometry(mistGeo.Get(), mistBr.Get(), (std::max)(0.64f, 0.72f * scale), roundStroke);
                }
            }
        }
    }

    // 4 颗月畔微星光点（其中 1 枚带极细十字微芒）
    const D2D1_POINT_2F mainStar = cornerPt(origin, dirX, 28.6f, 8.6f, unit);
    drawFineFourPointStarMotif(
        rt, factory, roundStroke, mainStar, 2.8f * unit, 0.65f * unit,
        (std::max)(0.58f, 0.64f * scale), scaleAlpha(pal.glintA, 0.76f * op));

    static constexpr std::array<std::array<float, 4>, 4> kStars = {{
        {9.4f, 7.8f, 0.88f, 0.78f},
        {34.5f, 15.2f, 0.72f, 0.56f},
        {42.0f, 7.4f, 0.64f, 0.40f},
        {24.2f, 19.2f, 0.66f, 0.48f},
    }};
    for (const auto& st : kStars) {
        ComPtr<ID2D1SolidColorBrush> br;
        rt->CreateSolidColorBrush(scaleAlpha(pal.motifDust, st[3] * op), br.GetAddressOf());
        if (br) {
            const float r = st[2] * scale;
            rt->FillEllipse(D2D1::Ellipse(cornerPt(origin, dirX, st[0], st[1], unit), r, r), br.Get());
        }
    }

    if (placement.drawSecondaryShoulder) {
        fillRadialCornerGlow(
            rt,
            cornerPt(placement.secondaryCornerOrigin, -dirX, 2.0f, 2.0f, unit),
            (std::min)(panelW * 0.08f, 28.0f * unit),
            (std::min)(panelH * 0.55f, 18.0f * unit),
            scaleAlpha(pal.cornerMistA, 0.40f * op));
    }
}

}  // namespace

void SeasonalToolbarDecorator::drawPrimaryToolbarAccent(
    ID2D1RenderTarget* rt,
    ID2D1Factory* factory,
    const D2D1_RECT_F& primaryToolbarRect,
    const D2D1_RECT_F& selectionRect,
    const D2D1_SIZE_F& canvasSize,
    bool isDark,
    float scale,
    float cornerRadius) {
    const SeasonalTheme theme = tools3000::core::resolveCurrentSeasonalTheme();
    if (theme == SeasonalTheme::None) {
        return;
    }
    drawPrimaryToolbarAccentForTheme(
        rt, factory, theme, primaryToolbarRect, selectionRect, canvasSize, isDark, scale, cornerRadius);
}

void SeasonalToolbarDecorator::drawPrimaryToolbarAccentForTheme(
    ID2D1RenderTarget* rt,
    ID2D1Factory* factory,
    SeasonalTheme theme,
    const D2D1_RECT_F& primaryToolbarRect,
    const D2D1_RECT_F& selectionRect,
    const D2D1_SIZE_F& canvasSize,
    bool isDark,
    float scale,
    float cornerRadius) {
    if (!rt || !factory || theme == SeasonalTheme::None) {
        return;
    }

    const float s = (std::max)(scale, 0.5f);
    const SeasonalToolbarPlacement placement =
        computeSeasonalToolbarPlacement(primaryToolbarRect, selectionRect, canvasSize, s);
    if (placement.mode == SeasonalAmbientMode::Disabled) {
        return;
    }

    const AmbientGlassPalette pal = resolveAmbientPalette(theme, isDark);
    const ComPtr<ID2D1StrokeStyle> roundStroke = createRoundStrokeStyle(factory);

    // 全局严格裁剪在主工具栏圆角几何内部，物理确保 0 像素外溢、0 遮挡选区、0 裁半
    ComPtr<ID2D1RoundedRectangleGeometry> clipGeo;
    const bool hasClip =
        SUCCEEDED(factory->CreateRoundedRectangleGeometry(
            D2D1::RoundedRect(placement.clipBounds, cornerRadius, cornerRadius),
            clipGeo.GetAddressOf())) &&
        clipGeo;
    ComPtr<ID2D1Layer> clipLayer;
    bool pushedClip = false;
    if (hasClip && SUCCEEDED(rt->CreateLayer(nullptr, clipLayer.GetAddressOf())) && clipLayer) {
        rt->PushLayer(D2D1::LayerParameters(placement.clipBounds, clipGeo.Get()), clipLayer.Get());
        pushedClip = true;
    }

    // 层 2（先于顶棱铺底）：边缘霜花 / 氛围微纹理
    if (placement.drawPrimaryCorner) {
        switch (theme) {
            case SeasonalTheme::Christmas:
                drawWinterFrostCornerVignette(
                    rt, roundStroke.Get(), primaryToolbarRect, placement, s, true, pal);
                break;
            case SeasonalTheme::WinterSnow:
                drawWinterFrostCornerVignette(
                    rt, roundStroke.Get(), primaryToolbarRect, placement, s, false, pal);
                break;
            case SeasonalTheme::NewYear:
                drawNewYearCornerVignette(
                    rt, factory, roundStroke.Get(), primaryToolbarRect, placement, s, pal);
                break;
            case SeasonalTheme::SpringFestival:
                drawSpringFestivalCornerVignette(
                    rt, factory, roundStroke.Get(), primaryToolbarRect, placement, s, pal);
                break;
            case SeasonalTheme::MidAutumn:
                drawMidAutumnCornerVignette(
                    rt, factory, roundStroke.Get(), primaryToolbarRect, placement, s, pal);
                break;
            case SeasonalTheme::None:
            default:
                break;
        }
    }

    // 层 1：零硬描边柔光顶棱 / 柔雾雪韵（丝滑收口于毛玻璃上缘）
    if (placement.drawTopLuminousEdge) {
        drawSoftLuminousTopEdge(
            rt, primaryToolbarRect, cornerRadius, s, theme, pal, placement.ambientOpacity);
    }

    if (pushedClip) {
        rt->PopLayer();
    }
}

}  // namespace tools3000::capture

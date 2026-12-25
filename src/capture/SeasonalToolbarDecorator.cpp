// ─────────────────────────────────────────────────────────────────────────────
// SeasonalToolbarDecorator.cpp — 截图主工具栏 Direct2D 纯静态高精矢量节日点缀实现
// ─────────────────────────────────────────────────────────────────────────────

#include "capture/SeasonalToolbarDecorator.h"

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

struct SeasonalD2DPalette {
    D2D1_COLOR_F trimFillTop;
    D2D1_COLOR_F trimFillBottom;
    D2D1_COLOR_F trimStroke;
    D2D1_COLOR_F textureColor;
    D2D1_COLOR_F accentPrimary;
    D2D1_COLOR_F accentSecondary;
    D2D1_COLOR_F highlight;
    D2D1_COLOR_F softShadow;
};

SeasonalD2DPalette resolvePalette(SeasonalTheme theme, bool isDark) noexcept {
    switch (theme) {
        case SeasonalTheme::Christmas:
            return isDark
                ? SeasonalD2DPalette{
                      makeColor(0xF8FAFC, 0.90f),
                      makeColor(0xBAE6FD, 0.72f),
                      makeColor(0xE2E8F0, 0.42f),
                      makeColor(0xBAE6FD, 0.18f),
                      makeColor(0xDC2626, 0.96f),
                      makeColor(0x991B1B, 0.96f),
                      makeColor(0xF8FAFC, 0.96f),
                      makeColor(0x020617, 0.34f),
                  }
                : SeasonalD2DPalette{
                      // 浅色模式使用淡冰蓝 + 细腻冷灰描边，在亮白瓷纸底板上绝不隐身
                      makeColor(0xE0F2FE, 0.94f),
                      makeColor(0xBAE6FD, 0.78f),
                      makeColor(0x64748B, 0.46f),
                      makeColor(0x0284C7, 0.16f),
                      makeColor(0xDC2626, 0.95f),
                      makeColor(0xB91C1C, 0.95f),
                      makeColor(0xF8FAFC, 0.98f),
                      makeColor(0x0F172A, 0.18f),
                  };

        case SeasonalTheme::WinterSnow:
            return isDark
                ? SeasonalD2DPalette{
                      makeColor(0xF0F9FF, 0.90f),
                      makeColor(0x7DD3FC, 0.72f),
                      makeColor(0xE0F2FE, 0.44f),
                      makeColor(0x7DD3FC, 0.20f),
                      makeColor(0x38BDF8, 0.94f),
                      makeColor(0x0EA5E9, 0.88f),
                      makeColor(0xF0F9FF, 0.96f),
                      makeColor(0x020617, 0.30f),
                  }
                : SeasonalD2DPalette{
                      makeColor(0xE0F2FE, 0.94f),
                      makeColor(0xBAE6FD, 0.80f),
                      makeColor(0x64748B, 0.48f),
                      makeColor(0x0284C7, 0.18f),
                      makeColor(0x0284C7, 0.92f),
                      makeColor(0x0369A1, 0.92f),
                      makeColor(0xF0F9FF, 0.98f),
                      makeColor(0x0F172A, 0.16f),
                  };

        case SeasonalTheme::NewYear:
            return isDark
                ? SeasonalD2DPalette{
                      makeColor(0xFDE68A, 0.86f),
                      makeColor(0xF59E0B, 0.56f),
                      makeColor(0xFEF3C7, 0.40f),
                      makeColor(0xFBBF24, 0.22f),
                      makeColor(0xFBBF24, 0.95f),
                      makeColor(0xF59E0B, 0.92f),
                      makeColor(0xFEF9C3, 0.96f),
                      makeColor(0x020617, 0.32f),
                  }
                : SeasonalD2DPalette{
                      makeColor(0xF59E0B, 0.78f),
                      makeColor(0xD97706, 0.50f),
                      makeColor(0xB45309, 0.42f),
                      makeColor(0xB45309, 0.18f),
                      makeColor(0xD97706, 0.94f),
                      makeColor(0xB45309, 0.92f),
                      makeColor(0xFEF3C7, 0.96f),
                      makeColor(0x0F172A, 0.16f),
                  };

        case SeasonalTheme::SpringFestival:
            return isDark
                ? SeasonalD2DPalette{
                      makeColor(0xFDE68A, 0.84f),
                      makeColor(0xEF4444, 0.54f),
                      makeColor(0xFBBF24, 0.46f),
                      makeColor(0xFBBF24, 0.18f),
                      makeColor(0xDC2626, 0.96f),
                      makeColor(0xF59E0B, 0.95f),
                      makeColor(0xFEF08A, 0.95f),
                      makeColor(0x020617, 0.34f),
                  }
                : SeasonalD2DPalette{
                      makeColor(0xF59E0B, 0.80f),
                      makeColor(0xDC2626, 0.48f),
                      makeColor(0xB45309, 0.46f),
                      makeColor(0xDC2626, 0.15f),
                      makeColor(0xDC2626, 0.95f),
                      makeColor(0xD97706, 0.95f),
                      makeColor(0xFEF3C7, 0.96f),
                      makeColor(0x0F172A, 0.18f),
                  };

        case SeasonalTheme::MidAutumn:
            return isDark
                ? SeasonalD2DPalette{
                      makeColor(0xFEF08A, 0.78f),
                      makeColor(0xCBD5E1, 0.44f),
                      makeColor(0xFDE68A, 0.36f),
                      makeColor(0xFDE68A, 0.16f),
                      makeColor(0xFCD34D, 0.94f),
                      makeColor(0xF59E0B, 0.86f),
                      makeColor(0xFEFCE8, 0.94f),
                      makeColor(0x020617, 0.30f),
                  }
                : SeasonalD2DPalette{
                      makeColor(0xD97706, 0.68f),
                      makeColor(0x94A3B8, 0.42f),
                      makeColor(0xB45309, 0.38f),
                      makeColor(0x92400E, 0.15f),
                      makeColor(0xD97706, 0.92f),
                      makeColor(0xB45309, 0.88f),
                      makeColor(0xFEF3C7, 0.95f),
                      makeColor(0x0F172A, 0.15f),
                  };

        case SeasonalTheme::None:
        default:
            return {};
    }
}

/// 绘制顶边 2~3px 自然起伏积雪线（圣诞 & 冬日初雪共用）
void drawSnowDriftTopTrim(
    ID2D1RenderTarget* rt,
    ID2D1Factory* factory,
    const D2D1_RECT_F& panelRect,
    float cornerRadius,
    float scale,
    bool insetOnly,
    const SeasonalD2DPalette& pal) {
    const float w = panelRect.right - panelRect.left;
    const float insetX = (std::min)(cornerRadius * 0.82f, w * 0.12f);
    const float x0 = panelRect.left + insetX;
    const float x1 = panelRect.right - insetX;
    const float span = x1 - x0;
    if (span < 28.0f * scale) {
        return;
    }

    const float baseY = insetOnly ? (panelRect.top + 0.5f * scale) : (panelRect.top - 0.8f * scale);
    const float ridgeH = (insetOnly ? 2.1f : 2.9f) * scale;

    ComPtr<ID2D1PathGeometry> geo;
    if (FAILED(factory->CreatePathGeometry(geo.GetAddressOf())) || !geo) {
        return;
    }
    ComPtr<ID2D1GeometrySink> sink;
    if (FAILED(geo->Open(sink.GetAddressOf())) || !sink) {
        return;
    }

    // 上缘自然平滑微起伏（3 个缓坡雪丘），下缘轻柔收拢紧贴工具栏顶边
    const int waves = (std::max)(3, (std::min)(7, static_cast<int>(span / (58.0f * scale))));
    sink->BeginFigure(D2D1::Point2F(x0, baseY + 0.7f * scale), D2D1_FIGURE_BEGIN_FILLED);
    for (int i = 0; i < waves; ++i) {
        const float t0 = static_cast<float>(i) / static_cast<float>(waves);
        const float t1 = static_cast<float>(i + 1) / static_cast<float>(waves);
        const float segX0 = x0 + span * t0;
        const float segX1 = x0 + span * t1;
        const float midX = (segX0 + segX1) * 0.5f;
        const float ampScale = (i % 2 == 0) ? 1.0f : 0.72f;
        const float peakY = baseY - (insetOnly ? 0.1f * scale : 0.85f * scale) * ampScale;
        const float endY = baseY + ((i + 1 == waves) ? 0.7f * scale : 0.35f * scale);
        sink->AddBezier(D2D1::BezierSegment(
            D2D1::Point2F(segX0 + (midX - segX0) * 0.55f, peakY),
            D2D1::Point2F(midX + (segX1 - midX) * 0.45f, peakY),
            D2D1::Point2F(segX1, endY)));
    }
    // 沿下缘缓缓起伏回到起点，形成 2~3px 厚度自然积雪带
    for (int i = waves - 1; i >= 0; --i) {
        const float t0 = static_cast<float>(i) / static_cast<float>(waves);
        const float t1 = static_cast<float>(i + 1) / static_cast<float>(waves);
        const float segX0 = x0 + span * t0;
        const float segX1 = x0 + span * t1;
        const float midX = (segX0 + segX1) * 0.5f;
        const float dipScale = (i % 2 == 0) ? 1.0f : 0.68f;
        const float bottomY = baseY + ridgeH * dipScale;
        const float prevY = (i == 0) ? (baseY + 0.7f * scale) : (baseY + ridgeH * 0.52f);
        sink->AddBezier(D2D1::BezierSegment(
            D2D1::Point2F(segX1 - (segX1 - midX) * 0.45f, bottomY),
            D2D1::Point2F(midX - (midX - segX0) * 0.45f, bottomY),
            D2D1::Point2F(segX0, prevY)));
    }
    sink->EndFigure(D2D1_FIGURE_END_CLOSED);
    if (FAILED(sink->Close())) {
        return;
    }

    D2D1_GRADIENT_STOP stops[2] = {
        {0.0f, pal.trimFillTop},
        {1.0f, pal.trimFillBottom},
    };
    ComPtr<ID2D1GradientStopCollection> stopColl;
    ComPtr<ID2D1LinearGradientBrush> fillBrush;
    if (SUCCEEDED(rt->CreateGradientStopCollection(stops, 2, stopColl.GetAddressOf())) && stopColl) {
        rt->CreateLinearGradientBrush(
            D2D1::LinearGradientBrushProperties(
                D2D1::Point2F(x0, baseY - 1.0f * scale),
                D2D1::Point2F(x0, baseY + ridgeH + 0.5f * scale)),
            stopColl.Get(),
            fillBrush.GetAddressOf());
    }
    if (fillBrush) {
        rt->FillGeometry(geo.Get(), fillBrush.Get());
    }

    ComPtr<ID2D1SolidColorBrush> strokeBrush;
    rt->CreateSolidColorBrush(pal.trimStroke, strokeBrush.GetAddressOf());
    if (strokeBrush) {
        rt->DrawGeometry(geo.Get(), strokeBrush.Get(), (std::max)(0.75f, 0.85f * scale));
    }
}

/// 绘制顶边极细柔光带（跨年香槟金 / 春节祥云金红 / 中秋月华银金）
void drawLuminousTopTrim(
    ID2D1RenderTarget* rt,
    const D2D1_RECT_F& panelRect,
    float cornerRadius,
    float scale,
    SeasonalTheme theme,
    const SeasonalD2DPalette& pal) {
    const float w = panelRect.right - panelRect.left;
    const float insetX = (std::min)(cornerRadius * 0.9f, w * 0.14f);
    const float x0 = panelRect.left + insetX;
    const float x1 = panelRect.right - insetX;
    if (x1 - x0 < 24.0f * scale) {
        return;
    }

    const float yTop = panelRect.top + 0.6f * scale;
    const float bandH = (theme == SeasonalTheme::SpringFestival ? 2.2f : 1.9f) * scale;

    D2D1_COLOR_F edgeZero = pal.trimFillTop;
    edgeZero.a = 0.0f;
    D2D1_GRADIENT_STOP stops[5] = {
        {0.00f, edgeZero},
        {0.18f, pal.trimFillBottom},
        {0.50f, pal.trimFillTop},
        {0.82f, pal.trimFillBottom},
        {1.00f, edgeZero},
    };
    ComPtr<ID2D1GradientStopCollection> stopColl;
    ComPtr<ID2D1LinearGradientBrush> bandBrush;
    if (SUCCEEDED(rt->CreateGradientStopCollection(stops, 5, stopColl.GetAddressOf())) && stopColl) {
        rt->CreateLinearGradientBrush(
            D2D1::LinearGradientBrushProperties(D2D1::Point2F(x0, yTop), D2D1::Point2F(x1, yTop)),
            stopColl.Get(),
            bandBrush.GetAddressOf());
    }
    if (bandBrush) {
        const D2D1_RECT_F bandRc = D2D1::RectF(x0, yTop, x1, yTop + bandH);
        rt->FillRoundedRectangle(D2D1::RoundedRect(bandRc, bandH * 0.5f, bandH * 0.5f), bandBrush.Get());
    }
}

/// 绘制角落极淡纹理（冰霜雪丝 / 稀疏金箔 / 祥云微晕 / 月华淡云）
void drawCornerMicroTexture(
    ID2D1RenderTarget* rt,
    ID2D1Factory* factory,
    const D2D1_RECT_F& panelRect,
    float cornerRadius,
    float scale,
    bool badgeMirroredX,
    SeasonalTheme theme,
    const SeasonalD2DPalette& pal) {
    ComPtr<ID2D1SolidColorBrush> texBrush;
    rt->CreateSolidColorBrush(pal.textureColor, texBrush.GetAddressOf());
    if (!texBrush) {
        return;
    }

    // 将极淡纹理置于与主挂件对角或远端角落，平衡视觉呼吸感且绝不干扰按钮
    const float panelW = panelRect.right - panelRect.left;
    const float panelH = panelRect.bottom - panelRect.top;
    const float rx = badgeMirroredX ? (panelRect.left + 12.0f * scale) : (panelRect.right - 12.0f * scale);
    const float ry = panelRect.top + (std::min)(panelH * 0.42f, 14.0f * scale);
    const float dirX = badgeMirroredX ? 1.0f : -1.0f;

    // 限制在主工具栏圆角内部安全裁剪，绝不溢出面板
    ComPtr<ID2D1RoundedRectangleGeometry> clipGeo;
    const bool hasClip =
        SUCCEEDED(factory->CreateRoundedRectangleGeometry(
            D2D1::RoundedRect(panelRect, cornerRadius, cornerRadius), clipGeo.GetAddressOf())) &&
        clipGeo;
    ComPtr<ID2D1Layer> clipLayer;
    bool pushedClip = false;
    if (hasClip && SUCCEEDED(rt->CreateLayer(nullptr, clipLayer.GetAddressOf())) && clipLayer) {
        rt->PushLayer(D2D1::LayerParameters(panelRect, clipGeo.Get()), clipLayer.Get());
        pushedClip = true;
    }

    const float strokeW = (std::max)(0.75f, 0.85f * scale);
    if (theme == SeasonalTheme::Christmas || theme == SeasonalTheme::WinterSnow) {
        // 角落 2 枚极淡六角冰霜雪晶丝
        const std::array<std::pair<D2D1_POINT_2F, float>, 2> flakes = {{
            {D2D1::Point2F(rx, ry), 5.2f * scale},
            {D2D1::Point2F(rx + dirX * 14.0f * scale, ry - 4.0f * scale), 3.4f * scale},
        }};
        for (const auto& [center, r] : flakes) {
            for (int k = 0; k < 3; ++k) {
                const float ang = static_cast<float>(k) * (kPi / 3.0f);
                const float dx = std::cos(ang) * r;
                const float dy = std::sin(ang) * r;
                rt->DrawLine(
                    D2D1::Point2F(center.x - dx, center.y - dy),
                    D2D1::Point2F(center.x + dx, center.y + dy),
                    texBrush.Get(),
                    strokeW);
            }
        }
    } else if (theme == SeasonalTheme::NewYear) {
        // 角落 5 枚极淡稀疏金箔微粒
        const std::array<std::array<float, 3>, 5> specks = {{
            {0.0f, -2.5f, 1.4f},
            {9.5f, 3.0f, 1.1f},
            {17.0f, -4.5f, 1.5f},
            {25.5f, 2.0f, 1.0f},
            {5.0f, 7.5f, 0.95f},
        }};
        for (const auto& sp : specks) {
            const float px = rx + dirX * sp[0] * scale;
            const float py = ry + sp[1] * scale;
            const float r = sp[2] * scale;
            rt->FillEllipse(D2D1::Ellipse(D2D1::Point2F(px, py), r, r), texBrush.Get());
        }
    } else if (theme == SeasonalTheme::SpringFestival || theme == SeasonalTheme::MidAutumn) {
        // 角落 2 缕极淡流云/祥云细丝
        if (panelW >= 90.0f * scale) {
            ComPtr<ID2D1PathGeometry> cloudGeo;
            if (SUCCEEDED(factory->CreatePathGeometry(cloudGeo.GetAddressOf())) && cloudGeo) {
                ComPtr<ID2D1GeometrySink> sink;
                if (SUCCEEDED(cloudGeo->Open(sink.GetAddressOf())) && sink) {
                    const float c0x = rx + dirX * 2.0f * scale;
                    const float c0y = ry + 1.5f * scale;
                    sink->BeginFigure(D2D1::Point2F(c0x, c0y), D2D1_FIGURE_BEGIN_HOLLOW);
                    sink->AddBezier(D2D1::BezierSegment(
                        D2D1::Point2F(c0x + dirX * 7.0f * scale, c0y - 3.8f * scale),
                        D2D1::Point2F(c0x + dirX * 14.0f * scale, c0y + 3.2f * scale),
                        D2D1::Point2F(c0x + dirX * 22.0f * scale, c0y - 1.2f * scale)));
                    sink->EndFigure(D2D1_FIGURE_END_OPEN);
                    if (SUCCEEDED(sink->Close())) {
                        rt->DrawGeometry(cloudGeo.Get(), texBrush.Get(), (std::max)(0.9f, 1.05f * scale));
                    }
                }
            }
        }
    }

    if (pushedClip) {
        rt->PopLayer();
    }
}

/// 坐标变换辅助：按锚点、缩放与水平镜像将局部坐标映射至画布坐标
D2D1_POINT_2F xformPt(
    const D2D1_POINT_2F& anchor,
    float localX,
    float localY,
    float unit,
    bool mirrorX) noexcept {
    const float mx = mirrorX ? -localX : localX;
    return D2D1::Point2F(anchor.x + mx * unit, anchor.y + localY * unit);
}

/// 挂件 1：精致绒面圣诞帽（斜戴肩角，绒面暗红 + 蓬松白毛边 + 小绒球）
void drawChristmasHatBadge(
    ID2D1RenderTarget* rt,
    ID2D1Factory* factory,
    const D2D1_POINT_2F& anchor,
    float unit,
    bool mirrorX,
    const SeasonalD2DPalette& pal) {
    auto pt = [&](float lx, float ly) { return xformPt(anchor, lx, ly, unit, mirrorX); };

    ComPtr<ID2D1SolidColorBrush> shadowBrush, hatDarkBrush, hatMainBrush, furBrush, rimStrokeBrush;
    rt->CreateSolidColorBrush(pal.softShadow, shadowBrush.GetAddressOf());
    rt->CreateSolidColorBrush(pal.accentSecondary, hatDarkBrush.GetAddressOf());
    rt->CreateSolidColorBrush(pal.accentPrimary, hatMainBrush.GetAddressOf());
    rt->CreateSolidColorBrush(pal.highlight, furBrush.GetAddressOf());
    rt->CreateSolidColorBrush(pal.trimStroke, rimStrokeBrush.GetAddressOf());

    // 1. 柔和底影（微偏下 1.1u）
    if (shadowBrush) {
        rt->FillEllipse(D2D1::Ellipse(pt(0.6f, 3.6f), 7.8f * unit, 2.3f * unit), shadowBrush.Get());
    }

    // 2. 绒面红帽身（柔和弯垂圆锥轮廓）
    ComPtr<ID2D1PathGeometry> hatGeo;
    if (SUCCEEDED(factory->CreatePathGeometry(hatGeo.GetAddressOf())) && hatGeo) {
        ComPtr<ID2D1GeometrySink> sink;
        if (SUCCEEDED(hatGeo->Open(sink.GetAddressOf())) && sink) {
            sink->BeginFigure(pt(-6.2f, 2.6f), D2D1_FIGURE_BEGIN_FILLED);
            sink->AddBezier(D2D1::BezierSegment(pt(-4.8f, -5.8f), pt(1.5f, -9.2f), pt(7.8f, -4.6f)));
            sink->AddBezier(D2D1::BezierSegment(pt(6.2f, -3.2f), pt(4.6f, -1.5f), pt(6.0f, 2.4f)));
            sink->AddLine(pt(-6.2f, 2.6f));
            sink->EndFigure(D2D1_FIGURE_END_CLOSED);
            if (SUCCEEDED(sink->Close())) {
                if (hatMainBrush) {
                    rt->FillGeometry(hatGeo.Get(), hatMainBrush.Get());
                }
                if (hatDarkBrush) {
                    rt->DrawGeometry(hatGeo.Get(), hatDarkBrush.Get(), (std::max)(0.75f, 0.85f * unit));
                }
            }
        }
    }

    // 3. 蓬松毛绒卷边（三段柔软白毛团）
    if (furBrush) {
        const std::array<std::array<float, 4>, 3> puffs = {{
            {-4.2f, 2.6f, 3.1f, 2.0f},
            {0.1f, 2.3f, 3.6f, 2.15f},
            {4.3f, 2.5f, 2.9f, 1.95f},
        }};
        for (const auto& pf : puffs) {
            const auto ell = D2D1::Ellipse(pt(pf[0], pf[1]), pf[2] * unit, pf[3] * unit);
            rt->FillEllipse(ell, furBrush.Get());
            if (rimStrokeBrush) {
                rt->DrawEllipse(ell, rimStrokeBrush.Get(), (std::max)(0.65f, 0.7f * unit));
            }
        }

        // 4. 帽尖垂落小绒球
        const auto pom = D2D1::Ellipse(pt(8.1f, -3.8f), 2.25f * unit, 2.25f * unit);
        rt->FillEllipse(pom, furBrush.Get());
        if (rimStrokeBrush) {
            rt->DrawEllipse(pom, rimStrokeBrush.Get(), (std::max)(0.65f, 0.72f * unit));
        }
    }
}

/// 挂件 2：无宗教符号六棱冰晶雪花（冬日初雪）
void drawWinterSnowflakeBadge(
    ID2D1RenderTarget* rt,
    const D2D1_POINT_2F& anchor,
    float unit,
    const SeasonalD2DPalette& pal) {
    ComPtr<ID2D1SolidColorBrush> shadowBrush, armBrush, coreBrush;
    rt->CreateSolidColorBrush(pal.softShadow, shadowBrush.GetAddressOf());
    rt->CreateSolidColorBrush(pal.accentPrimary, armBrush.GetAddressOf());
    rt->CreateSolidColorBrush(pal.highlight, coreBrush.GetAddressOf());

    const float r = 7.4f * unit;
    const float strokeW = (std::max)(1.15f, 1.45f * unit);
    const float branchW = (std::max)(0.85f, 1.05f * unit);

    if (shadowBrush) {
        rt->FillEllipse(
            D2D1::Ellipse(D2D1::Point2F(anchor.x, anchor.y + 0.9f * unit), r * 0.85f, r * 0.85f),
            shadowBrush.Get());
    }
    if (!armBrush) {
        return;
    }

    for (int i = 0; i < 6; ++i) {
        const float ang = static_cast<float>(i) * (kPi / 3.0f) - kPi * 0.5f;
        const float ca = std::cos(ang);
        const float sa = std::sin(ang);
        const D2D1_POINT_2F tip = D2D1::Point2F(anchor.x + ca * r, anchor.y + sa * r);
        rt->DrawLine(anchor, tip, armBrush.Get(), strokeW);

        // 对称冰晶羽枝
        const D2D1_POINT_2F mid = D2D1::Point2F(anchor.x + ca * (r * 0.56f), anchor.y + sa * (r * 0.56f));
        const float brLen = r * 0.34f;
        for (float side : {-0.58f, 0.58f}) {
            const float bang = ang + side;
            rt->DrawLine(
                mid,
                D2D1::Point2F(mid.x + std::cos(bang) * brLen, mid.y + std::sin(bang) * brLen),
                armBrush.Get(),
                branchW);
        }
    }

    if (coreBrush) {
        rt->FillEllipse(D2D1::Ellipse(anchor, 2.2f * unit, 2.2f * unit), coreBrush.Get());
        rt->DrawEllipse(D2D1::Ellipse(anchor, 2.2f * unit, 2.2f * unit), armBrush.Get(), branchW);
    }
}

/// 挂件 3：四角香槟金星芒双徽（元旦跨年）
void drawNewYearSparkleBadge(
    ID2D1RenderTarget* rt,
    ID2D1Factory* factory,
    const D2D1_POINT_2F& anchor,
    float unit,
    bool mirrorX,
    const SeasonalD2DPalette& pal) {
    auto drawStar4 = [&](D2D1_POINT_2F center, float outerR, float innerR, ID2D1Brush* fill, ID2D1Brush* rim) {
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
        if (SUCCEEDED(sink->Close())) {
            if (fill) rt->FillGeometry(geo.Get(), fill);
            if (rim) rt->DrawGeometry(geo.Get(), rim, (std::max)(0.65f, 0.72f * unit));
        }
    };

    ComPtr<ID2D1SolidColorBrush> mainBrush, subBrush, rimBrush;
    rt->CreateSolidColorBrush(pal.accentPrimary, mainBrush.GetAddressOf());
    rt->CreateSolidColorBrush(pal.highlight, subBrush.GetAddressOf());
    rt->CreateSolidColorBrush(pal.accentSecondary, rimBrush.GetAddressOf());

    const D2D1_POINT_2F mainC = xformPt(anchor, -0.8f, -0.5f, unit, mirrorX);
    const D2D1_POINT_2F subC = xformPt(anchor, 5.4f, -4.6f, unit, mirrorX);
    drawStar4(mainC, 7.2f * unit, 1.8f * unit, mainBrush.Get(), rimBrush.Get());
    drawStar4(subC, 3.6f * unit, 0.9f * unit, subBrush.Get(), rimBrush.Get());
}

/// 挂件 4：精致微缩红金小灯笼（农历春节）
void drawSpringLanternBadge(
    ID2D1RenderTarget* rt,
    const D2D1_POINT_2F& anchor,
    float unit,
    const SeasonalD2DPalette& pal) {
    ComPtr<ID2D1SolidColorBrush> shadowBrush, redBrush, goldBrush, highlightBrush;
    rt->CreateSolidColorBrush(pal.softShadow, shadowBrush.GetAddressOf());
    rt->CreateSolidColorBrush(pal.accentPrimary, redBrush.GetAddressOf());
    rt->CreateSolidColorBrush(pal.accentSecondary, goldBrush.GetAddressOf());
    rt->CreateSolidColorBrush(pal.highlight, highlightBrush.GetAddressOf());

    const float cx = anchor.x;
    const float cy = anchor.y + 0.8f * unit;
    if (shadowBrush) {
        rt->FillEllipse(D2D1::Ellipse(D2D1::Point2F(cx, cy + 1.0f * unit), 6.4f * unit, 5.4f * unit), shadowBrush.Get());
    }
    // 顶部提绳与金扣
    if (goldBrush) {
        rt->DrawLine(
            D2D1::Point2F(cx, cy - 7.8f * unit),
            D2D1::Point2F(cx, cy - 5.2f * unit),
            goldBrush.Get(),
            (std::max)(0.9f, 1.1f * unit));
        rt->FillRoundedRectangle(
            D2D1::RoundedRect(
                D2D1::RectF(cx - 2.6f * unit, cy - 5.8f * unit, cx + 2.6f * unit, cy - 4.0f * unit),
                0.9f * unit,
                0.9f * unit),
            goldBrush.Get());
    }
    // 灯笼圆润朱红主体
    if (redBrush) {
        const auto body = D2D1::Ellipse(D2D1::Point2F(cx, cy), 6.0f * unit, 4.9f * unit);
        rt->FillEllipse(body, redBrush.Get());
        if (goldBrush) {
            rt->DrawEllipse(body, goldBrush.Get(), (std::max)(0.7f, 0.8f * unit));
            // 两条微弧金筋
            rt->DrawEllipse(D2D1::Ellipse(D2D1::Point2F(cx, cy), 2.7f * unit, 4.8f * unit), goldBrush.Get(), (std::max)(0.65f, 0.72f * unit));
        }
    }
    // 底部金座与纤细垂穗
    if (goldBrush) {
        rt->FillRoundedRectangle(
            D2D1::RoundedRect(
                D2D1::RectF(cx - 2.2f * unit, cy + 4.1f * unit, cx + 2.2f * unit, cy + 5.7f * unit),
                0.8f * unit,
                0.8f * unit),
            goldBrush.Get());
        rt->DrawLine(
            D2D1::Point2F(cx, cy + 5.7f * unit),
            D2D1::Point2F(cx, cy + 9.0f * unit),
            goldBrush.Get(),
            (std::max)(0.9f, 1.05f * unit));
    }
    if (highlightBrush) {
        rt->FillEllipse(D2D1::Ellipse(D2D1::Point2F(cx - 1.8f * unit, cy - 1.6f * unit), 1.1f * unit, 0.8f * unit), highlightBrush.Get());
    }
}

/// 挂件 5：淡金弯月桂影（中秋月华）
void drawMidAutumnMoonBadge(
    ID2D1RenderTarget* rt,
    ID2D1Factory* factory,
    const D2D1_POINT_2F& anchor,
    float unit,
    bool mirrorX,
    const SeasonalD2DPalette& pal) {
    auto pt = [&](float lx, float ly) { return xformPt(anchor, lx, ly, unit, mirrorX); };

    ComPtr<ID2D1SolidColorBrush> moonBrush, rimBrush, starBrush;
    rt->CreateSolidColorBrush(pal.accentPrimary, moonBrush.GetAddressOf());
    rt->CreateSolidColorBrush(pal.accentSecondary, rimBrush.GetAddressOf());
    rt->CreateSolidColorBrush(pal.highlight, starBrush.GetAddressOf());

    // 精致弯月牙（外圆弧 + 内切弧构成柔润弦月）
    ComPtr<ID2D1PathGeometry> moonGeo;
    if (SUCCEEDED(factory->CreatePathGeometry(moonGeo.GetAddressOf())) && moonGeo) {
        ComPtr<ID2D1GeometrySink> sink;
        if (SUCCEEDED(moonGeo->Open(sink.GetAddressOf())) && sink) {
            sink->BeginFigure(pt(2.6f, -6.2f), D2D1_FIGURE_BEGIN_FILLED);
            sink->AddBezier(D2D1::BezierSegment(pt(-4.8f, -6.4f), pt(-6.6f, 4.6f), pt(2.2f, 5.8f)));
            sink->AddBezier(D2D1::BezierSegment(pt(-2.2f, 3.0f), pt(-1.6f, -3.4f), pt(2.6f, -6.2f)));
            sink->EndFigure(D2D1_FIGURE_END_CLOSED);
            if (SUCCEEDED(sink->Close())) {
                if (moonBrush) rt->FillGeometry(moonGeo.Get(), moonBrush.Get());
                if (rimBrush) rt->DrawGeometry(moonGeo.Get(), rimBrush.Get(), (std::max)(0.65f, 0.72f * unit));
            }
        }
    }

    // 月畔极微桂影小星点
    if (starBrush) {
        rt->FillEllipse(D2D1::Ellipse(pt(3.8f, -1.6f), 1.35f * unit, 1.35f * unit), starBrush.Get());
        rt->FillEllipse(D2D1::Ellipse(pt(5.8f, 1.6f), 0.95f * unit, 0.95f * unit), starBrush.Get());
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
    const SeasonalD2DPalette pal = resolvePalette(theme, isDark);

    // 1. 角落极淡纹理（裁剪在圆角底板内部，视觉权重极低）
    if (placement.drawCornerTexture) {
        drawCornerMicroTexture(
            rt, factory, primaryToolbarRect, cornerRadius, s, placement.badgeMirroredX, theme, pal);
    }

    // 2. 顶边 2~3px 自然起伏微积雪线 / 微光棱带
    if (placement.drawTopEdgeTrim) {
        if (theme == SeasonalTheme::Christmas || theme == SeasonalTheme::WinterSnow) {
            drawSnowDriftTopTrim(
                rt, factory, primaryToolbarRect, cornerRadius, s, placement.topEdgeInsetOnly, pal);
        } else {
            drawLuminousTopTrim(rt, primaryToolbarRect, cornerRadius, s, theme, pal);
        }
    }

    // 3. 安全角精致挂件（CompactInset 自动收敛不绘制外探挂件）
    if (!placement.drawBadge) {
        return;
    }

    const float unit = s * placement.badgeScale;
    switch (theme) {
        case SeasonalTheme::Christmas:
            drawChristmasHatBadge(rt, factory, placement.badgeAnchor, unit, placement.badgeMirroredX, pal);
            break;
        case SeasonalTheme::WinterSnow:
            drawWinterSnowflakeBadge(rt, placement.badgeAnchor, unit, pal);
            break;
        case SeasonalTheme::NewYear:
            drawNewYearSparkleBadge(rt, factory, placement.badgeAnchor, unit, placement.badgeMirroredX, pal);
            break;
        case SeasonalTheme::SpringFestival:
            drawSpringLanternBadge(rt, placement.badgeAnchor, unit, pal);
            break;
        case SeasonalTheme::MidAutumn:
            drawMidAutumnMoonBadge(rt, factory, placement.badgeAnchor, unit, placement.badgeMirroredX, pal);
            break;
        case SeasonalTheme::None:
        default:
            break;
    }
}

}  // namespace tools3000::capture

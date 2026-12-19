#include "capture/FloatingGlassBar.h"
#include "capture/CaptureHudPalette.h"
#include "core/utils/ThemeUtils.h"
#include <algorithm>
#include <cmath>
#include <string>

extern "C" uint32_t tools3000_ui_accent(const char* id, size_t length, uint8_t dark);

namespace tools3000::capture {

using namespace Microsoft::WRL;
namespace {
thread_local const FloatingGlassBar::ThemePalette* displayPalette = nullptr;

core::AccentColorRGB sourceAccent(bool dark) {
    const auto id = core::ConfigManager::instance().get<std::string>("/general/accentColor", "blue");
    if (core::isValidHexColor(id)) return core::parseHexColor(id);
    const auto color = D2D1::ColorF(tools3000_ui_accent(id.data(), id.size(), dark ? 1 : 0));
    return {color.r, color.g, color.b};
}
}

const FloatingGlassBar::ThemePalette* FloatingGlassBar::exchangeDisplayPalette(
        const ThemePalette* palette) noexcept {
    const auto* previous = displayPalette;
    displayPalette = palette;
    return previous;
}

bool FloatingGlassBar::isEffectiveDarkMode() noexcept {
    return displayPalette ? displayPalette->isDark : core::NativeThemePalette::isEffectiveDarkMode();
}

tools3000::core::AccentColorRGB FloatingGlassBar::effectiveAccentRGB() noexcept {
    if (displayPalette) {
        const auto& color = displayPalette->accent;
        return {color.r, color.g, color.b};
    }
    return sourceAccent(isEffectiveDarkMode());
}

D2D1_COLOR_F FloatingGlassBar::effectiveAccentColor(float alpha) noexcept {
    if (displayPalette) {
        auto color = displayPalette->accent;
        color.a = alpha;
        return color;
    }
    const auto rgb = effectiveAccentRGB();
    return D2D1::ColorF(rgb.r, rgb.g, rgb.b, alpha);
}

D2D1_COLOR_F FloatingGlassBar::surfaceTint(bool dark, std::string_view material) noexcept {
    if (material == "solid") return D2D1::ColorF(dark ? 0x222326u : 0xFFFFFFu);
    if (material == "warm") return D2D1::ColorF(dark ? 0x2C2724u : 0xFFF8EBu);
    if (material == "mica_alt") return D2D1::ColorF(dark ? 0x1E2029u : 0xE9EDF6u, 0.985f);
    if (material == "acrylic") return D2D1::ColorF(dark ? 0x182028u : 0xF8FBFFu, 0.925f);
    return D2D1::ColorF(dark ? 0x22252Du : 0xF7F9FEu, 0.975f);
}

D2D1_COLOR_F FloatingGlassBar::contrastingInk(D2D1_COLOR_F bg) noexcept {
    const auto linear = [](float v) {
        return v <= 0.04045f ? v / 12.92f : std::pow((v + 0.055f) / 1.055f, 2.4f);
    };
    const float y = 0.2126f * linear(bg.r) + 0.7152f * linear(bg.g) + 0.0722f * linear(bg.b);
    return D2D1::ColorF(y > 0.179f ? 0x000000u : 0xFFFFFFu);
}

FloatingGlassBar::ThemePalette FloatingGlassBar::resolveThemePalette() noexcept {
    if (displayPalette) return *displayPalette;
    return resolveThemePalette(isEffectiveDarkMode());
}

FloatingGlassBar::ThemePalette FloatingGlassBar::resolveHudPalette() noexcept {
    // Legacy dark surface for standalone pinned windows.
    return resolveThemePalette(true);
}

FloatingGlassBar::ThemePalette FloatingGlassBar::resolveThemePalette(bool isDark) noexcept {
    const auto rgb = sourceAccent(isDark);
    ThemePalette p{};
    p.isDark = isDark;
    p.accent = D2D1::ColorF(rgb.r, rgb.g, rgb.b, 1.0f);

    if (isDark) {
        p.accentSoftBg = D2D1::ColorF(rgb.r, rgb.g, rgb.b, 0.20f);
        p.accentHoverBg = D2D1::ColorF(rgb.r, rgb.g, rgb.b, 0.30f);
        p.accentBorder = D2D1::ColorF(rgb.r, rgb.g, rgb.b, 0.56f);
        // 暗房炭黑底上混入 38% 纯白，保障任意品牌色（含深蓝/深紫）在黑曜石面板上高对比且克制优雅
        p.accentText = D2D1::ColorF(
            std::min(1.0f, rgb.r * 0.62f + 0.38f),
            std::min(1.0f, rgb.g * 0.62f + 0.38f),
            std::min(1.0f, rgb.b * 0.62f + 0.38f),
            0.98f);

        p.panelBg = D2D1::ColorF(20.0f / 255.0f, 22.0f / 255.0f, 28.0f / 255.0f, 0.96f);
        p.panelHoverBg = D2D1::ColorF(31.0f / 255.0f, 34.0f / 255.0f, 44.0f / 255.0f, 0.98f);
        p.panelBorder = D2D1::ColorF(1.0f, 1.0f, 1.0f, 0.11f);
        p.panelHoverBorder = D2D1::ColorF(1.0f, 1.0f, 1.0f, 0.22f);
        p.panelInnerHighlight = D2D1::ColorF(1.0f, 1.0f, 1.0f, 0.18f);

        p.primaryText = D2D1::ColorF(248.0f / 255.0f, 250.0f / 255.0f, 252.0f / 255.0f, 0.98f);
        p.secondaryText = D2D1::ColorF(196.0f / 255.0f, 204.0f / 255.0f, 218.0f / 255.0f, 0.90f);
        p.mutedText = D2D1::ColorF(142.0f / 255.0f, 152.0f / 255.0f, 170.0f / 255.0f, 0.85f);
        p.divider = D2D1::ColorF(1.0f, 1.0f, 1.0f, 0.10f);
        p.hoverBg = D2D1::ColorF(1.0f, 1.0f, 1.0f, 0.09f);

        p.chipBg = D2D1::ColorF(1.0f, 1.0f, 1.0f, 0.075f);
        p.chipHoverBg = D2D1::ColorF(1.0f, 1.0f, 1.0f, 0.135f);
        p.chipBorder = D2D1::ColorF(1.0f, 1.0f, 1.0f, 0.14f);
        p.chipHoverBorder = D2D1::ColorF(1.0f, 1.0f, 1.0f, 0.26f);
        p.chipText = D2D1::ColorF(241.0f / 255.0f, 245.0f / 255.0f, 249.0f / 255.0f, 0.96f);

        p.gripDotIdle = D2D1::ColorF(160.0f / 255.0f, 170.0f / 255.0f, 188.0f / 255.0f, 0.44f);
        p.gripDotHover = D2D1::ColorF(248.0f / 255.0f, 250.0f / 255.0f, 252.0f / 255.0f, 0.90f);
        p.toggleOnBg = D2D1::ColorF(rgb.r, rgb.g, rgb.b, 0.95f);
        p.toggleOffBg = D2D1::ColorF(66.0f / 255.0f, 74.0f / 255.0f, 90.0f / 255.0f, 0.90f);
        p.pressBg = D2D1::ColorF(1.0f, 1.0f, 1.0f, 0.16f);
        p.dangerSoftBg = D2D1::ColorF(244.0f / 255.0f, 63.0f / 255.0f, 94.0f / 255.0f, 0.22f);
        p.dangerText = D2D1::ColorF(254.0f / 255.0f, 180.0f / 255.0f, 190.0f / 255.0f, 0.98f);
    } else {
        p.accentSoftBg = D2D1::ColorF(rgb.r, rgb.g, rgb.b, 0.13f);
        p.accentHoverBg = D2D1::ColorF(rgb.r, rgb.g, rgb.b, 0.20f);
        p.accentBorder = D2D1::ColorF(rgb.r, rgb.g, rgb.b, 0.44f);
        // 亮色雪瓷白底上适度收敛明度，保障琥珀金/极光青文字清晰锐利
        p.accentText = D2D1::ColorF(
            rgb.r * 0.78f,
            rgb.g * 0.78f,
            rgb.b * 0.78f,
            0.98f);

        p.panelBg = CaptureHudPalette::kPanelBg;
        p.panelHoverBg = CaptureHudPalette::kSizeHudHoverBg;
        p.panelBorder = CaptureHudPalette::kPanelOuterBorder;
        p.panelHoverBorder = CaptureHudPalette::kSizeHudHoverBorder;
        p.panelInnerHighlight = CaptureHudPalette::kPanelInnerHighlight;

        p.primaryText = CaptureHudPalette::kPrimaryText;
        p.secondaryText = CaptureHudPalette::kSecondaryText;
        p.mutedText = CaptureHudPalette::kMutedText;
        p.divider = CaptureHudPalette::kSizeHudDivider;
        p.hoverBg = D2D1::ColorF(15.0f / 255.0f, 23.0f / 255.0f, 42.0f / 255.0f, 0.06f);
        p.pressBg = D2D1::ColorF(15.0f / 255.0f, 23.0f / 255.0f, 42.0f / 255.0f, 0.12f);
        p.dangerSoftBg = D2D1::ColorF(239.0f / 255.0f, 68.0f / 255.0f, 68.0f / 255.0f, 0.12f);
        p.dangerText = D2D1::ColorF(185.0f / 255.0f, 28.0f / 255.0f, 28.0f / 255.0f, 0.98f);

        p.chipBg = CaptureHudPalette::kChipAccentBg;
        p.chipHoverBg = CaptureHudPalette::kChipHoverBg;
        p.chipBorder = CaptureHudPalette::kChipAccentBorder;
        p.chipHoverBorder = CaptureHudPalette::kChipHoverBorder;
        p.chipText = CaptureHudPalette::kChipAccentText;

        p.gripDotIdle = CaptureHudPalette::kGripDotIdle;
        p.gripDotHover = CaptureHudPalette::kGripDotHover;
        p.toggleOnBg = D2D1::ColorF(rgb.r, rgb.g, rgb.b, 0.95f);
        p.toggleOffBg = CaptureHudPalette::kToggleOffBg;
    }
    p.panelBg = surfaceTint(isDark, tools3000::core::ConfigManager::instance()
        .get<std::string>("/general/surfaceMaterial", "mica"));
    p.onAccent = contrastingInk(p.accent);
    // Custom accents near the surface luminance need a readable icon.
    if (contrastingInk(p.accentText).r == contrastingInk(p.panelBg).r)
        p.accentText = p.primaryText;
    p.accentSubtle = p.accentSoftBg;
    p.panelOuterBorder = p.panelBorder;
    p.textPrimary = p.primaryText;
    p.textSecondary = p.secondaryText;
    p.textMuted = p.mutedText;
    return p;
}

void FloatingGlassBar::drawGlassPanel(
    ID2D1RenderTarget* rt,
    const D2D1_RECT_F& rect,
    float radius,
    bool isDark,
    float shadowScale) {
    if (!rt) return;

    const float ss = std::clamp(shadowScale > 0.0f ? shadowScale : 1.0f, 1.0f, 4.0f);
    const bool fullSurfaceWindowMode = (rect.left <= 0.5f && rect.top <= 0.5f);

    if (fullSurfaceWindowMode) {
        // 独立无边框浮窗模式（如录制状态悬浮条）：先清空四角透明像素，外阴影与圆角交由系统 DWM/Rgn 双保险承接
        rt->Clear(D2D1::ColorF(0.0f, 0.0f, 0.0f, 0.0f));
    } else {
        // 1. 画布内浮岛模式：多级物理深度高斯微阴影 (Multi-Step Optical Depth & Key Shadows)
        struct ShadowStep {
            float dx;
            float dy;
            float expand;
            float alpha;
        };

        static const ShadowStep keySteps[] = {
            { 0.0f, 1.0f, 0.5f, 0.045f },
            { 0.0f, 2.0f, 1.5f, 0.032f },
            { 0.0f, 3.2f, 2.8f, 0.020f },
        };

        static const ShadowStep ambientSteps[] = {
            { 0.0f, 4.0f, 4.0f,  0.022f },
            { 0.0f, 6.5f, 7.5f,  0.017f },
            { 0.0f, 9.0f, 12.0f, 0.012f },
            { 0.0f, 12.0f, 17.5f, 0.007f },
        };

        const float shadowMul = isDark ? 1.20f : 0.68f;

        auto renderShadow = [&](const ShadowStep* steps, size_t count) {
            for (size_t i = 0; i < count; ++i) {
                ComPtr<ID2D1SolidColorBrush> b;
                rt->CreateSolidColorBrush(
                    D2D1::ColorF(0.0f, 0.0f, 0.0f, std::min(0.65f, steps[i].alpha * shadowMul)),
                    b.GetAddressOf());
                if (b) {
                    const float exp = steps[i].expand * ss;
                    const float dx  = steps[i].dx * ss;
                    const float dy  = steps[i].dy * ss;
                    const auto sRect = D2D1::RectF(
                        rect.left - exp + dx,
                        rect.top - exp + dy,
                        rect.right + exp + dx,
                        rect.bottom + exp + dy
                    );
                    rt->FillRoundedRectangle(
                        D2D1::RoundedRect(sRect, radius + exp, radius + exp),
                        b.Get());
                }
            }
        };

        renderShadow(ambientSteps, sizeof(ambientSteps) / sizeof(ambientSteps[0]));
        renderShadow(keySteps, sizeof(keySteps) / sizeof(keySteps[0]));

        // 2. 画布内浮岛外围 1px 极细防融边微轮廓 (Crisp Swiss Separation Contour)
        const auto outerContourRect = D2D1::RectF(rect.left - 0.5f, rect.top - 0.5f, rect.right + 0.5f, rect.bottom + 0.5f);
        ComPtr<ID2D1SolidColorBrush> outerContourBrush;
        rt->CreateSolidColorBrush(
            isDark ? D2D1::ColorF(0.0f, 0.0f, 0.0f, 0.56f)
                   : D2D1::ColorF(15.0f / 255.0f, 23.0f / 255.0f, 42.0f / 255.0f, 0.095f),
            outerContourBrush.GetAddressOf());
        if (outerContourBrush) {
            rt->DrawRoundedRectangle(D2D1::RoundedRect(outerContourRect, radius + 0.5f, radius + 0.5f),
                                     outerContourBrush.Get(), 1.0f);
        }
    }

    auto rr = D2D1::RoundedRect(rect, radius, radius);

    // 3. 建筑雪瓷磨砂 / 丝绒黑曜石微晶渐变主体 (Swiss Porcelain & Obsidian Glass Surface)
    const auto tint = displayPalette && displayPalette->isDark == isDark
        ? displayPalette->panelBg : surfaceTint(isDark, tools3000::core::ConfigManager::instance()
        .get<std::string>("/general/surfaceMaterial", "mica"));
    ComPtr<ID2D1SolidColorBrush> body;
    if (SUCCEEDED(rt->CreateSolidColorBrush(tint, body.GetAddressOf()))) {
        rt->FillRoundedRectangle(rr, body.Get());
    }

    if (fullSurfaceWindowMode) {
        // 独立窗口内侧 1px 分离轮廓环，防止被窗口物理边缘裁切一半线宽
        const auto safeOuterRect = D2D1::RectF(rect.left + 0.5f, rect.top + 0.5f, rect.right - 0.5f, rect.bottom - 0.5f);
        ComPtr<ID2D1SolidColorBrush> safeOuterBrush;
        rt->CreateSolidColorBrush(
            isDark ? D2D1::ColorF(1.0f, 1.0f, 1.0f, 0.14f)
                   : D2D1::ColorF(15.0f / 255.0f, 23.0f / 255.0f, 42.0f / 255.0f, 0.14f),
            safeOuterBrush.GetAddressOf());
        if (safeOuterBrush) {
            const float safeR = std::max(1.0f, radius - 0.5f);
            rt->DrawRoundedRectangle(D2D1::RoundedRect(safeOuterRect, safeR, safeR), safeOuterBrush.Get(), 1.0f);
        }
    }

}

void FloatingGlassBar::drawButtonPill(
    ID2D1RenderTarget* rt,
    const D2D1_RECT_F& rect,
    float radius,
    bool isHovered,
    bool isActive,
    bool isDanger,
    bool isConfirm,
    float alpha,
    bool isDark) {
    if (!rt || alpha <= 0.01f) return;

    auto rr = D2D1::RoundedRect(rect, radius, radius);

    if (isConfirm) {
        auto fill = effectiveAccentColor(alpha);
        if (isHovered) {
            fill.r *= 0.94f;
            fill.g *= 0.94f;
            fill.b *= 0.94f;
        }
        ComPtr<ID2D1SolidColorBrush> brush;
        if (SUCCEEDED(rt->CreateSolidColorBrush(fill, brush.GetAddressOf()))) {
            const float unit = (rr.rect.bottom-rr.rect.top)/32.f;
            auto shade = rr;
            shade.rect.top += 1.5f*unit;
            shade.rect.bottom += 1.5f*unit;
            brush->SetColor(D2D1::ColorF(0.f,0.f,0.f,alpha*(isDark ? .23f : .13f)));
            rt->FillRoundedRectangle(shade,brush.Get());
            brush->SetColor(fill);
            rt->FillRoundedRectangle(rr,brush.Get());
            brush->SetColor(D2D1::ColorF(fill.r*.72f,fill.g*.72f,fill.b*.82f,.68f*alpha));
            rt->DrawRoundedRectangle(rr,brush.Get(),.8f*unit);
        }
        return;
    }

    if (isDanger) {
        if (!isHovered && !isActive) return;
        ComPtr<ID2D1SolidColorBrush> dangerBrush, dangerBorder;
        const float a = (isHovered ? (isDark ? 0.26f : 0.16f) : (isDark ? 0.16f : 0.08f)) * alpha;
        rt->CreateSolidColorBrush(D2D1::ColorF(0.96f, 0.25f, 0.37f, a), dangerBrush.GetAddressOf());
        rt->CreateSolidColorBrush(D2D1::ColorF(0.96f, 0.32f, 0.42f, (isHovered ? 0.42f : 0.24f) * alpha), dangerBorder.GetAddressOf());
        if (dangerBrush) rt->FillRoundedRectangle(rr, dangerBrush.Get());
        if (dangerBorder) rt->DrawRoundedRectangle(rr, dangerBorder.Get(), 0.9f);
        return;
    }

    if (isActive) {
        const tools3000::core::AccentColorRGB themeRgb = effectiveAccentRGB();
        ComPtr<ID2D1SolidColorBrush> activeBg, activeBorder;
        if (isDark) {
            rt->CreateSolidColorBrush(D2D1::ColorF(themeRgb.r, themeRgb.g, themeRgb.b, 0.24f * alpha), activeBg.GetAddressOf());
            rt->CreateSolidColorBrush(
                D2D1::ColorF(
                    std::min(1.0f, themeRgb.r * 0.72f + 0.28f),
                    std::min(1.0f, themeRgb.g * 0.72f + 0.28f),
                    std::min(1.0f, themeRgb.b * 0.72f + 0.28f),
                    0.42f * alpha),
                activeBorder.GetAddressOf());
        } else {
            rt->CreateSolidColorBrush(D2D1::ColorF(themeRgb.r, themeRgb.g, themeRgb.b, 0.13f * alpha), activeBg.GetAddressOf());
            rt->CreateSolidColorBrush(D2D1::ColorF(themeRgb.r, themeRgb.g, themeRgb.b, 0.30f * alpha), activeBorder.GetAddressOf());
        }
        if (activeBg) rt->FillRoundedRectangle(rr, activeBg.Get());
        if (activeBorder) rt->DrawRoundedRectangle(rr, activeBorder.Get(), 0.9f);
        return;
    }

    if (isHovered) {
        ComPtr<ID2D1SolidColorBrush> hoverBrush;
        const float hAlpha = (isDark ? 0.095f : 0.062f) * alpha;
        rt->CreateSolidColorBrush(isDark ? D2D1::ColorF(1.0f, 1.0f, 1.0f, hAlpha)
                                         : D2D1::ColorF(15.0f / 255.0f, 23.0f / 255.0f, 42.0f / 255.0f, hAlpha),
                                  hoverBrush.GetAddressOf());
        if (hoverBrush) rt->FillRoundedRectangle(rr, hoverBrush.Get());
    }
}

void FloatingGlassBar::drawStopActionPill(
    ID2D1RenderTarget* rt,
    const D2D1_RECT_F& rect,
    float radius,
    bool isHovered,
    float alpha) {
    if (!rt || alpha <= 0.01f) return;

    const auto rr = D2D1::RoundedRect(rect, radius, radius);
    D2D1_GRADIENT_STOP stops[2] = {
        { 0.0f, isHovered ? D2D1::ColorF(251.0f / 255.0f, 75.0f / 255.0f, 102.0f / 255.0f, 1.0f * alpha)
                          : D2D1::ColorF(244.0f / 255.0f, 63.0f / 255.0f, 94.0f / 255.0f, 0.96f * alpha) },
        { 1.0f, isHovered ? D2D1::ColorF(216.0f / 255.0f, 24.0f / 255.0f, 66.0f / 255.0f, 1.0f * alpha)
                          : D2D1::ColorF(225.0f / 255.0f, 29.0f / 255.0f, 72.0f / 255.0f, 0.96f * alpha) }
    };
    ComPtr<ID2D1GradientStopCollection> col;
    ComPtr<ID2D1LinearGradientBrush> grad;
    if (SUCCEEDED(rt->CreateGradientStopCollection(stops, 2, col.GetAddressOf())) &&
        SUCCEEDED(rt->CreateLinearGradientBrush(
            D2D1::LinearGradientBrushProperties(D2D1::Point2F(rect.left, rect.top), D2D1::Point2F(rect.left, rect.bottom)),
            col.Get(), grad.GetAddressOf())) && grad) {
        rt->FillRoundedRectangle(rr, grad.Get());
    } else {
        ComPtr<ID2D1SolidColorBrush> fallback;
        rt->CreateSolidColorBrush(D2D1::ColorF(235.0f / 255.0f, 45.0f / 255.0f, 82.0f / 255.0f, 0.96f * alpha), fallback.GetAddressOf());
        if (fallback) rt->FillRoundedRectangle(rr, fallback.Get());
    }

    ComPtr<ID2D1SolidColorBrush> sheen;
    rt->CreateSolidColorBrush(D2D1::ColorF(1.0f, 1.0f, 1.0f, 0.28f * alpha), sheen.GetAddressOf());
    if (sheen) {
        const float innerR = std::max(1.0f, radius - 0.6f);
        const auto innerRect = D2D1::RectF(rect.left + 0.6f, rect.top + 0.6f, rect.right - 0.6f, rect.bottom - 0.6f);
        rt->DrawRoundedRectangle(D2D1::RoundedRect(innerRect, innerR, innerR), sheen.Get(), 0.9f);
    }
}

void FloatingGlassBar::drawSeparator(
    ID2D1RenderTarget* rt,
    float x,
    float top,
    float bottom,
    float alpha,
    bool isDark) {
    if (!rt || alpha <= 0.01f) return;

    // 纵向渐隐发丝级微晶分隔线 (Tapered Hairline Divider)
    D2D1_GRADIENT_STOP stops[3];
    const D2D1_COLOR_F base = isDark
        ? D2D1::ColorF(1.0f, 1.0f, 1.0f, 0.15f * alpha)
        : D2D1::ColorF(15.0f / 255.0f, 23.0f / 255.0f, 42.0f / 255.0f, 0.11f * alpha);
    const D2D1_COLOR_F edge = D2D1::ColorF(base.r, base.g, base.b, 0.01f * alpha);
    stops[0] = { 0.0f, edge };
    stops[1] = { 0.5f, base };
    stops[2] = { 1.0f, edge };

    ComPtr<ID2D1GradientStopCollection> col;
    ComPtr<ID2D1LinearGradientBrush> grad;
    if (SUCCEEDED(rt->CreateGradientStopCollection(stops, 3, D2D1_GAMMA_2_2, D2D1_EXTEND_MODE_CLAMP, col.GetAddressOf())) &&
        SUCCEEDED(rt->CreateLinearGradientBrush(
            D2D1::LinearGradientBrushProperties(D2D1::Point2F(x, top), D2D1::Point2F(x, bottom)),
            col.Get(), grad.GetAddressOf())) && grad) {
        rt->DrawLine(D2D1::Point2F(x, top), D2D1::Point2F(x, bottom), grad.Get(), 1.0f);
    } else {
        ComPtr<ID2D1SolidColorBrush> lineBrush;
        rt->CreateSolidColorBrush(base, lineBrush.GetAddressOf());
        if (lineBrush) {
            rt->DrawLine(D2D1::Point2F(x, top), D2D1::Point2F(x, bottom), lineBrush.Get(), 1.0f);
        }
    }
}

} // namespace tools3000::capture

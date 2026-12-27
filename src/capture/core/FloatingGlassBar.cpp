#include "capture/core/FloatingGlassBar.h"
#include "capture/core/CaptureHudPalette.h"
#include "core/utils/RuntimeCapabilities.h"
#include "core/utils/ThemeUtils.h"
#include <opencv2/imgproc.hpp>
#include <algorithm>
#include <cmath>
#include <cstring>
#include <string>

extern "C" uint32_t tools3000_ui_accent(const char* id, size_t length, uint8_t dark);

namespace tools3000::capture {

using namespace Microsoft::WRL;
namespace {
thread_local const FloatingGlassBar::ThemePalette* displayPalette = nullptr;
thread_local const FloatingGlassBar::GlassBackdropContext* glassBackdrop = nullptr;
thread_local bool fastInteractiveGlassMode = false;

inline float clamp01(float v) noexcept {
    return std::clamp(v, 0.0f, 1.0f);
}

inline D2D1_COLOR_F shiftLuminance(D2D1_COLOR_F c, float delta, float alpha) noexcept {
    return D2D1::ColorF(clamp01(c.r + delta), clamp01(c.g + delta), clamp01(c.b + delta), clamp01(alpha));
}

inline bool asciiEqualsIgnoreCase(std::string_view a, std::string_view b) noexcept {
    while (!a.empty() && static_cast<unsigned char>(a.front()) <= 0x20u) a.remove_prefix(1);
    while (!a.empty() && static_cast<unsigned char>(a.back()) <= 0x20u) a.remove_suffix(1);
    if (a.size() != b.size()) return false;
    for (size_t i = 0; i < a.size(); ++i) {
        unsigned char ca = static_cast<unsigned char>(a[i]);
        unsigned char cb = static_cast<unsigned char>(b[i]);
        if (ca >= 'A' && ca <= 'Z') ca = static_cast<unsigned char>(ca - 'A' + 'a');
        if (cb >= 'A' && cb <= 'Z') cb = static_cast<unsigned char>(cb - 'A' + 'a');
        if (ca != cb) return false;
    }
    return true;
}

inline float srgbChannelToLinear(float c) noexcept {
    c = clamp01(c);
    return (c <= 0.04045f) ? (c / 12.92f) : std::pow((c + 0.055f) / 1.055f, 2.4f);
}

inline float srgbRelativeLuminance(D2D1_COLOR_F c) noexcept {
    return 0.2126f * srgbChannelToLinear(c.r)
         + 0.7152f * srgbChannelToLinear(c.g)
         + 0.0722f * srgbChannelToLinear(c.b);
}

inline float wcagContrastRatio(D2D1_COLOR_F a, D2D1_COLOR_F b) noexcept {
    const float la = srgbRelativeLuminance(a);
    const float lb = srgbRelativeLuminance(b);
    const float hi = (std::max)(la, lb);
    const float lo = (std::min)(la, lb);
    return (hi + 0.05f) / (lo + 0.05f);
}

core::AccentColorRGB resolveAccentRgbForId(bool dark, std::string_view accentId) {
    const std::string id = accentId.empty()
        ? core::ConfigManager::instance().get<std::string>("/general/accentColor", "blue")
        : std::string(accentId);
    if (core::isValidHexColor(id)) return core::parseHexColor(id);
    const auto color = D2D1::ColorF(tools3000_ui_accent(id.data(), id.size(), dark ? 1 : 0));
    return {color.r, color.g, color.b};
}

core::AccentColorRGB sourceAccent(bool dark) {
    return resolveAccentRgbForId(dark, {});
}
}

const FloatingGlassBar::ThemePalette* FloatingGlassBar::exchangeDisplayPalette(
        const ThemePalette* palette) noexcept {
    const auto* previous = displayPalette;
    displayPalette = palette;
    return previous;
}

const FloatingGlassBar::GlassBackdropContext* FloatingGlassBar::exchangeGlassBackdrop(
        const GlassBackdropContext* context) noexcept {
    const auto* previous = glassBackdrop;
    glassBackdrop = context;
    return previous;
}

bool FloatingGlassBar::exchangeFastInteractiveMode(bool enabled) noexcept {
    const bool previous = fastInteractiveGlassMode;
    fastInteractiveGlassMode = enabled;
    return previous;
}

bool FloatingGlassBar::isFastInteractiveModeActive() noexcept {
    return fastInteractiveGlassMode;
}

FloatingGlassBar::GlassPanelRenderPlan FloatingGlassBar::resolveGlassPanelRenderPlan(
        bool fullSurfaceWindowMode,
        bool hasLiveBackdrop,
        bool fastInteractiveMode) noexcept {
    GlassPanelRenderPlan plan{};
    plan.shadowLayerCount = fullSurfaceWindowMode ? 0u : (fastInteractiveMode ? 2u : 7u);
    plan.useLiveBackdropLayer = hasLiveBackdrop;
    plan.useBodyGradient = !fastInteractiveMode;
    plan.useRimGradient = !fastInteractiveMode;
    return plan;
}

D2D1_MATRIX_3X2_F FloatingGlassBar::computeBackdropBrushTransform(
        D2D1_POINT_2F canvasOrigin,
        D2D1_SIZE_F canvasSize,
        D2D1_SIZE_F bitmapSize) noexcept {
    if (bitmapSize.width <= 0.0f || bitmapSize.height <= 0.0f ||
        canvasSize.width <= 0.0f || canvasSize.height <= 0.0f) {
        return D2D1::Matrix3x2F::Identity();
    }
    const float scaleX = canvasSize.width / bitmapSize.width;
    const float scaleY = canvasSize.height / bitmapSize.height;
    return D2D1::Matrix3x2F::Scale(scaleX, scaleY) *
           D2D1::Matrix3x2F::Translation(canvasOrigin.x, canvasOrigin.y);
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

cv::Mat FloatingGlassBar::captureScreenRectBgra(const RECT& screenRect) {
    const int width = static_cast<int>(screenRect.right - screenRect.left);
    const int height = static_cast<int>(screenRect.bottom - screenRect.top);
    constexpr int kMaxCaptureDim = 16384;
    if (width <= 0 || height <= 0 || width > kMaxCaptureDim || height > kMaxCaptureDim) {
        return {};
    }

    HDC screenDc = GetDC(nullptr);
    if (!screenDc) {
        return {};
    }
    HDC memDc = CreateCompatibleDC(screenDc);
    if (!memDc) {
        ReleaseDC(nullptr, screenDc);
        return {};
    }

    BITMAPINFO bmi{};
    bmi.bmiHeader.biSize = sizeof(BITMAPINFOHEADER);
    bmi.bmiHeader.biWidth = width;
    bmi.bmiHeader.biHeight = -height; // Top-Down 32bpp BGRA
    bmi.bmiHeader.biPlanes = 1;
    bmi.bmiHeader.biBitCount = 32;
    bmi.bmiHeader.biCompression = BI_RGB;

    void* bits = nullptr;
    HBITMAP dib = CreateDIBSection(screenDc, &bmi, DIB_RGB_COLORS, &bits, nullptr, 0);
    if (!dib || !bits) {
        if (dib) DeleteObject(dib);
        DeleteDC(memDc);
        ReleaseDC(nullptr, screenDc);
        return {};
    }

    HGDIOBJ oldBmp = SelectObject(memDc, dib);
    cv::Mat out;
    if (BitBlt(memDc, 0, 0, width, height, screenDc, screenRect.left, screenRect.top, SRCCOPY)) {
        GdiFlush();
        out.create(height, width, CV_8UC4);
        const size_t totalBytes = static_cast<size_t>(width) * static_cast<size_t>(height) * 4u;
        std::memcpy(out.data, bits, totalBytes);
        for (int y = 0; y < out.rows; ++y) {
            uint8_t* p = out.ptr<uint8_t>(y);
            for (int x = 0; x < out.cols; ++x, p += 4) {
                p[3] = 255;
            }
        }
    }

    SelectObject(memDc, oldBmp);
    DeleteObject(dib);
    DeleteDC(memDc);
    ReleaseDC(nullptr, screenDc);
    return out;
}

FloatingOverlayStyle FloatingGlassBar::parseFloatingOverlayStyle(std::string_view value) noexcept {
    if (asciiEqualsIgnoreCase(value, "frosted")) {
        return FloatingOverlayStyle::Frosted;
    }
    return FloatingOverlayStyle::Solid;
}

FloatingOverlayStyle FloatingGlassBar::currentFloatingOverlayStyle() noexcept {
    const std::string raw = tools3000::core::ConfigManager::instance()
        .get<std::string>("/capture/floatingOverlayStyle", "solid");
    return parseFloatingOverlayStyle(raw);
}

bool FloatingGlassBar::shouldUseFrostedBackdrop(
    std::string_view overlayStyle,
    std::string_view surfaceMaterial,
    bool highContrast,
    bool transparencyEnabled) noexcept {
    if (highContrast || !transparencyEnabled) {
        return false;
    }
    if (parseFloatingOverlayStyle(overlayStyle) != FloatingOverlayStyle::Frosted) {
        return false;
    }
    return !asciiEqualsIgnoreCase(surfaceMaterial, "solid");
}

cv::Vec4b FloatingGlassBar::remapPixelToLuminosityCorridor(const cv::Vec4b& bgra, bool isDark) noexcept {
    const float b = static_cast<float>(bgra[0]);
    const float g = static_cast<float>(bgra[1]);
    const float r = static_cast<float>(bgra[2]);
    const float luma = 0.2126f * r + 0.7152f * g + 0.0722f * b;

    // Fluent 2 / Apple Vibrancy Luminosity 安全亮度走廊：
    //   - 浅色 (!isDark)：[216, 252]，保留 0.55x 柔和色度，纯黑底图折射后仍洁净雪雾白且对比度 > 15:1
    //   - 深色 (isDark)：[16, 58]，保留 0.62x 柔和色度，纯白网页上依然深邃曜石黑且对比度 > 12:1
    const float mappedLuma = isDark
        ? (16.0f + (luma / 255.0f) * 42.0f)
        : (216.0f + (luma / 255.0f) * 36.0f);
    const float chromaScale = isDark ? 0.62f : 0.55f;

    const auto clampByte = [](float v) noexcept -> uint8_t {
        return static_cast<uint8_t>(std::clamp(static_cast<int>(std::lround(v)), 0, 255));
    };
    return cv::Vec4b(
        clampByte(mappedLuma + (b - luma) * chromaScale),
        clampByte(mappedLuma + (g - luma) * chromaScale),
        clampByte(mappedLuma + (r - luma) * chromaScale),
        255u);
}

cv::Mat FloatingGlassBar::buildBlurredVibrancyBackdrop(const cv::Mat& bgra, int maxLongEdge) {
    return buildBlurredVibrancyBackdrop(bgra, isEffectiveDarkMode(), maxLongEdge);
}

cv::Mat FloatingGlassBar::buildBlurredVibrancyBackdrop(const cv::Mat& bgra, bool isDark, int maxLongEdge) {
    if (bgra.empty() || bgra.cols < 2 || bgra.rows < 2) {
        return {};
    }

    cv::Mat srcBgra;
    if (bgra.channels() == 4) {
        srcBgra = bgra;
    } else if (bgra.channels() == 3) {
        cv::cvtColor(bgra, srcBgra, cv::COLOR_BGR2BGRA);
    } else if (bgra.channels() == 1) {
        cv::cvtColor(bgra, srcBgra, cv::COLOR_GRAY2BGRA);
    } else {
        return {};
    }

    const int safeMaxLongEdge = (std::max)(64, maxLongEdge);
    const int longEdge = (std::max)(srcBgra.cols, srcBgra.rows);
    const double ratio = (longEdge > safeMaxLongEdge)
        ? (static_cast<double>(safeMaxLongEdge) / static_cast<double>(longEdge))
        : 1.0;
    const int dstW = (std::max)(2, static_cast<int>(std::lround(static_cast<double>(srcBgra.cols) * ratio)));
    const int dstH = (std::max)(2, static_cast<int>(std::lround(static_cast<double>(srcBgra.rows) * ratio)));

    // 深度柔焦光学配方（物理等效 ~22px 高斯半径，自适应降采样宽核模糊仅需数毫秒）：
    //   彻底消融窗口硬边、文字轮廓与桌面图标脏块，根治跨黑白边界菜单竖直硬切线。
    constexpr double kTargetPhysicalSigma = 22.0;
    const double dstSigma = (std::max)(2.2, kTargetPhysicalSigma * ratio);
    const double pyramidScale = (dstSigma > 4.5) ? std::clamp(dstSigma / 4.5, 1.0, 4.0) : 1.0;
    const int blurW = (std::max)(2, static_cast<int>(std::lround(static_cast<double>(dstW) / pyramidScale)));
    const int blurH = (std::max)(2, static_cast<int>(std::lround(static_cast<double>(dstH) / pyramidScale)));
    const double sigmaX = (std::max)(1.0, dstSigma * (static_cast<double>(blurW) / static_cast<double>(dstW)));
    const double sigmaY = (std::max)(1.0, dstSigma * (static_cast<double>(blurH) / static_cast<double>(dstH)));

    cv::Mat working;
    if (blurW != srcBgra.cols || blurH != srcBgra.rows) {
        cv::resize(srcBgra, working, cv::Size(blurW, blurH), 0, 0, cv::INTER_AREA);
    } else {
        working = srcBgra;
    }

    cv::Mat blurredSmall;
    cv::GaussianBlur(working, blurredSmall, cv::Size(0, 0), sigmaX, sigmaY, cv::BORDER_REPLICATE);
    if (!blurredSmall.isContinuous()) {
        blurredSmall = blurredSmall.clone();
    }

    // 在低分辨率模糊缓冲上执行 Luminosity 亮度走廊重映射（INTER_LINEAR 凸组合保区间不变，提速 ~10x）
    for (int y = 0; y < blurredSmall.rows; ++y) {
        auto* row = blurredSmall.ptr<cv::Vec4b>(y);
        for (int x = 0; x < blurredSmall.cols; ++x) {
            row[x] = remapPixelToLuminosityCorridor(row[x], isDark);
        }
    }

    cv::Mat out;
    if (blurW != dstW || blurH != dstH) {
        cv::resize(blurredSmall, out, cv::Size(dstW, dstH), 0, 0, cv::INTER_LINEAR);
    } else {
        out = std::move(blurredSmall);
    }
    if (!out.isContinuous()) {
        out = out.clone();
    }
    for (int y = 0; y < out.rows; ++y) {
        uint8_t* p = out.ptr<uint8_t>(y);
        for (int x = 0; x < out.cols; ++x, p += 4) {
            p[3] = 255u;
        }
    }
    return out;
}

bool FloatingGlassBar::createBackdropBitmap(
    ID2D1RenderTarget* rt,
    const cv::Mat& blurredBgra,
    ID2D1Bitmap** outBitmap) {
    if (outBitmap) {
        *outBitmap = nullptr;
    }
    if (!rt || !outBitmap || blurredBgra.empty() ||
        blurredBgra.cols < 2 || blurredBgra.rows < 2 || blurredBgra.channels() != 4) {
        return false;
    }
    cv::Mat contiguous = blurredBgra.isContinuous() ? blurredBgra : blurredBgra.clone();
    const auto props = D2D1::BitmapProperties(
        D2D1::PixelFormat(DXGI_FORMAT_B8G8R8A8_UNORM, D2D1_ALPHA_MODE_IGNORE),
        96.0f, 96.0f);
    const HRESULT hr = rt->CreateBitmap(
        D2D1::SizeU(static_cast<UINT32>(contiguous.cols), static_cast<UINT32>(contiguous.rows)),
        contiguous.data,
        static_cast<UINT32>(contiguous.step[0]),
        props,
        outBitmap);
    return SUCCEEDED(hr) && (*outBitmap != nullptr);
}

void FloatingGlassBar::BackdropCache::reset() noexcept {
    bitmap.Reset();
    ownerTarget = nullptr;
    capturedScreenRect = {};
    capturedIsDark = false;
    valid = false;
}

bool FloatingGlassBar::BackdropCache::ensureForScreenRect(
    ID2D1RenderTarget* rt,
    const RECT& targetScreenRect,
    bool windowVisible,
    const RECT* currentVisibleWindowRect,
    bool isDragging,
    int maxLongEdge) {
    if (!rt || targetScreenRect.right <= targetScreenRect.left ||
        targetScreenRect.bottom <= targetScreenRect.top) {
        reset();
        return false;
    }

    const auto caps = tools3000::core::RuntimeCapabilities::instance().snapshot();
    const auto& cfg = tools3000::core::ConfigManager::instance();
    const std::string overlayStyle = cfg.get<std::string>("/capture/floatingOverlayStyle", "solid");
    const std::string material = cfg.get<std::string>("/general/surfaceMaterial", "mica");
    if (!FloatingGlassBar::shouldUseFrostedBackdrop(
            overlayStyle, material, caps.highContrast, caps.transparencyEnabled)) {
        reset();
        return false;
    }

    const bool isDark = FloatingGlassBar::isEffectiveDarkMode();
    if (valid && (ownerTarget != rt || capturedIsDark != isDark)) {
        reset();
    }

    const auto rectsEqual = [](const RECT& a, const RECT& b) noexcept {
        return a.left == b.left && a.top == b.top && a.right == b.right && a.bottom == b.bottom;
    };
    const auto rectContains = [](const RECT& outer, const RECT& inner) noexcept {
        return inner.left >= outer.left && inner.top >= outer.top &&
               inner.right <= outer.right && inner.bottom <= outer.bottom;
    };
    const auto rectsOverlap = [](const RECT& a, const RECT& b) noexcept {
        return a.left < b.right && a.right > b.left && a.top < b.bottom && a.bottom > b.top;
    };

    if (valid && bitmap &&
        (rectsEqual(capturedScreenRect, targetScreenRect) || rectContains(capturedScreenRect, targetScreenRect))) {
        return true;
    }

    if (isDragging) {
        return valid && bitmap != nullptr;
    }

    bool canCaptureSafely = !windowVisible;
    if (!canCaptureSafely && currentVisibleWindowRect != nullptr &&
        currentVisibleWindowRect->right > currentVisibleWindowRect->left &&
        currentVisibleWindowRect->bottom > currentVisibleWindowRect->top) {
        canCaptureSafely = !rectsOverlap(targetScreenRect, *currentVisibleWindowRect);
    }

    if (!canCaptureSafely) {
        if (valid && bitmap) {
            const int dx = std::abs(targetScreenRect.left - capturedScreenRect.left);
            const int dy = std::abs(targetScreenRect.top - capturedScreenRect.top);
            const int dw = std::abs((targetScreenRect.right - targetScreenRect.left) -
                                    (capturedScreenRect.right - capturedScreenRect.left));
            const int dh = std::abs((targetScreenRect.bottom - targetScreenRect.top) -
                                    (capturedScreenRect.bottom - capturedScreenRect.top));
            if (dx <= 16 && dy <= 16 && dw <= 32 && dh <= 16) {
                return true;
            }
        }
        reset();
        return false;
    }

    const cv::Mat captured = captureScreenRectBgra(targetScreenRect);
    if (captured.empty()) {
        reset();
        return false;
    }
    const cv::Mat blurred = buildBlurredVibrancyBackdrop(captured, isDark, maxLongEdge);
    if (blurred.empty()) {
        reset();
        return false;
    }
    ComPtr<ID2D1Bitmap> nextBitmap;
    if (!createBackdropBitmap(rt, blurred, nextBitmap.GetAddressOf()) || !nextBitmap) {
        reset();
        return false;
    }
    bitmap = std::move(nextBitmap);
    ownerTarget = rt;
    capturedScreenRect = targetScreenRect;
    capturedIsDark = isDark;
    valid = true;
    return true;
}

FloatingGlassBar::GlassBackdropContext FloatingGlassBar::BackdropCache::makeContext(
    ID2D1Factory* factory,
    D2D1_POINT_2F canvasOrigin,
    D2D1_SIZE_F canvasSize) const noexcept {
    return GlassBackdropContext{
        factory,
        valid ? bitmap.Get() : nullptr,
        canvasSize,
        canvasOrigin,
    };
}

D2D1_COLOR_F FloatingGlassBar::surfaceTint(bool dark, std::string_view material) noexcept {
    if (material == "solid") return D2D1::ColorF(dark ? 0x181A20u : 0xFFFFFFu, 1.0f);
    if (material == "warm") return D2D1::ColorF(dark ? 0x26211Fu : 0xFFFDF8u, 1.0f);
    if (material == "mica_alt") return D2D1::ColorF(dark ? 0x161921u : 0xF4F7FCu, 0.955f);
    if (material == "acrylic") return D2D1::ColorF(dark ? 0x151820u : 0xFAFCFFu, 0.905f);
    return D2D1::ColorF(dark ? 0x181A20u : 0xFCFDFFu, 0.945f);
}

D2D1_COLOR_F FloatingGlassBar::contrastingInk(D2D1_COLOR_F bg) noexcept {
    const float y = srgbRelativeLuminance(bg);
    return D2D1::ColorF(y > 0.32f ? 0x000000u : 0xFFFFFFu);
}

D2D1_COLOR_F FloatingGlassBar::ensureAccessibleAccentText(
    D2D1_COLOR_F accent,
    D2D1_COLOR_F surfaceBg,
    bool isDark,
    float minContrast) noexcept {
    const float targetContrast = std::clamp(minContrast, 1.0f, 21.0f);
    const float alpha = clamp01(accent.a > 0.0f ? accent.a : 0.98f);
    const D2D1_COLOR_F bg = D2D1::ColorF(clamp01(surfaceBg.r), clamp01(surfaceBg.g), clamp01(surfaceBg.b), 1.0f);
    const D2D1_COLOR_F base = D2D1::ColorF(clamp01(accent.r), clamp01(accent.g), clamp01(accent.b), alpha);

    if (wcagContrastRatio(base, bg) >= targetContrast) {
        return base;
    }

    auto blendAt = [&](float t) noexcept -> D2D1_COLOR_F {
        if (isDark) {
            return D2D1::ColorF(
                clamp01(base.r + (1.0f - base.r) * t),
                clamp01(base.g + (1.0f - base.g) * t),
                clamp01(base.b + (1.0f - base.b) * t),
                alpha);
        }
        const float keep = 1.0f - t;
        return D2D1::ColorF(
            clamp01(base.r * keep),
            clamp01(base.g * keep),
            clamp01(base.b * keep),
            alpha);
    };

    const D2D1_COLOR_F extreme = blendAt(1.0f);
    if (wcagContrastRatio(extreme, bg) < targetContrast) {
        D2D1_COLOR_F fallback = contrastingInk(bg);
        fallback.a = alpha;
        return fallback;
    }

    float lo = 0.0f;
    float hi = 1.0f;
    for (int iter = 0; iter < 16; ++iter) {
        const float mid = 0.5f * (lo + hi);
        if (wcagContrastRatio(blendAt(mid), bg) >= targetContrast) {
            hi = mid;
        } else {
            lo = mid;
        }
    }
    return blendAt(hi);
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
    const bool highContrast =
        tools3000::core::RuntimeCapabilities::instance().snapshot().highContrast;
    return resolveThemePaletteForState(isDark, highContrast);
}

FloatingGlassBar::ThemePalette FloatingGlassBar::resolveThemePaletteForState(
    bool isDark,
    bool highContrast,
    const std::string& surfaceMaterial,
    const std::string& accentColor) noexcept {
    ThemePalette p{};
    p.isDark = isDark;
    p.isHighContrast = highContrast;

    if (highContrast) {
        if (isDark) {
            p.accent = D2D1::ColorF(1.0f, 0.90f, 0.0f, 1.0f);
            p.onAccent = D2D1::ColorF(0.0f, 0.0f, 0.0f, 1.0f);
            p.accentSoftBg = D2D1::ColorF(0.22f, 0.20f, 0.0f, 1.0f);
            p.accentHoverBg = D2D1::ColorF(0.32f, 0.28f, 0.0f, 1.0f);
            p.accentBorder = D2D1::ColorF(1.0f, 0.90f, 0.0f, 1.0f);
            p.accentText = D2D1::ColorF(1.0f, 0.90f, 0.0f, 1.0f);

            p.panelBg = D2D1::ColorF(0.0f, 0.0f, 0.0f, 1.0f);
            p.panelHoverBg = D2D1::ColorF(0.14f, 0.14f, 0.14f, 1.0f);
            p.panelBorder = D2D1::ColorF(1.0f, 1.0f, 1.0f, 1.0f);
            p.panelHoverBorder = D2D1::ColorF(1.0f, 0.90f, 0.0f, 1.0f);
            p.panelInnerHighlight = D2D1::ColorF(1.0f, 1.0f, 1.0f, 1.0f);

            p.primaryText = D2D1::ColorF(1.0f, 1.0f, 1.0f, 1.0f);
            p.secondaryText = D2D1::ColorF(0.90f, 0.90f, 0.90f, 1.0f);
            p.mutedText = D2D1::ColorF(0.80f, 0.80f, 0.80f, 1.0f);
            p.iconDefault = D2D1::ColorF(1.0f, 1.0f, 1.0f, 1.0f);
            p.iconHover = D2D1::ColorF(1.0f, 0.90f, 0.0f, 1.0f);
            p.divider = D2D1::ColorF(1.0f, 1.0f, 1.0f, 1.0f);
            p.hoverBg = D2D1::ColorF(0.18f, 0.18f, 0.18f, 1.0f);
            p.pressBg = D2D1::ColorF(0.26f, 0.26f, 0.26f, 1.0f);
            p.dangerSoftBg = D2D1::ColorF(0.30f, 0.0f, 0.0f, 1.0f);
            p.dangerText = D2D1::ColorF(1.0f, 0.45f, 0.45f, 1.0f);

            p.chipBg = D2D1::ColorF(0.0f, 0.0f, 0.0f, 1.0f);
            p.chipHoverBg = D2D1::ColorF(0.18f, 0.18f, 0.18f, 1.0f);
            p.chipBorder = D2D1::ColorF(1.0f, 1.0f, 1.0f, 1.0f);
            p.chipHoverBorder = D2D1::ColorF(1.0f, 0.90f, 0.0f, 1.0f);
            p.chipText = D2D1::ColorF(1.0f, 1.0f, 1.0f, 1.0f);

            p.gripDotIdle = D2D1::ColorF(0.85f, 0.85f, 0.85f, 1.0f);
            p.gripDotHover = D2D1::ColorF(1.0f, 0.90f, 0.0f, 1.0f);
            p.toggleOnBg = D2D1::ColorF(1.0f, 0.90f, 0.0f, 1.0f);
            p.toggleOffBg = D2D1::ColorF(0.25f, 0.25f, 0.25f, 1.0f);
        } else {
            p.accent = D2D1::ColorF(0.0f, 0.20f, 0.60f, 1.0f);
            p.onAccent = D2D1::ColorF(1.0f, 1.0f, 1.0f, 1.0f);
            p.accentSoftBg = D2D1::ColorF(0.88f, 0.92f, 1.0f, 1.0f);
            p.accentHoverBg = D2D1::ColorF(0.80f, 0.87f, 1.0f, 1.0f);
            p.accentBorder = D2D1::ColorF(0.0f, 0.20f, 0.60f, 1.0f);
            p.accentText = D2D1::ColorF(0.0f, 0.20f, 0.60f, 1.0f);

            p.panelBg = D2D1::ColorF(1.0f, 1.0f, 1.0f, 1.0f);
            p.panelHoverBg = D2D1::ColorF(0.90f, 0.90f, 0.90f, 1.0f);
            p.panelBorder = D2D1::ColorF(0.0f, 0.0f, 0.0f, 1.0f);
            p.panelHoverBorder = D2D1::ColorF(0.0f, 0.20f, 0.60f, 1.0f);
            p.panelInnerHighlight = D2D1::ColorF(0.0f, 0.0f, 0.0f, 1.0f);

            p.primaryText = D2D1::ColorF(0.0f, 0.0f, 0.0f, 1.0f);
            p.secondaryText = D2D1::ColorF(0.12f, 0.12f, 0.12f, 1.0f);
            p.mutedText = D2D1::ColorF(0.20f, 0.20f, 0.20f, 1.0f);
            p.iconDefault = D2D1::ColorF(0.0f, 0.0f, 0.0f, 1.0f);
            p.iconHover = D2D1::ColorF(0.0f, 0.20f, 0.60f, 1.0f);
            p.divider = D2D1::ColorF(0.0f, 0.0f, 0.0f, 1.0f);
            p.hoverBg = D2D1::ColorF(0.88f, 0.88f, 0.88f, 1.0f);
            p.pressBg = D2D1::ColorF(0.80f, 0.80f, 0.80f, 1.0f);
            p.dangerSoftBg = D2D1::ColorF(1.0f, 0.88f, 0.88f, 1.0f);
            p.dangerText = D2D1::ColorF(0.60f, 0.0f, 0.0f, 1.0f);

            p.chipBg = D2D1::ColorF(1.0f, 1.0f, 1.0f, 1.0f);
            p.chipHoverBg = D2D1::ColorF(0.88f, 0.88f, 0.88f, 1.0f);
            p.chipBorder = D2D1::ColorF(0.0f, 0.0f, 0.0f, 1.0f);
            p.chipHoverBorder = D2D1::ColorF(0.0f, 0.20f, 0.60f, 1.0f);
            p.chipText = D2D1::ColorF(0.0f, 0.0f, 0.0f, 1.0f);

            p.gripDotIdle = D2D1::ColorF(0.20f, 0.20f, 0.20f, 1.0f);
            p.gripDotHover = D2D1::ColorF(0.0f, 0.20f, 0.60f, 1.0f);
            p.toggleOnBg = D2D1::ColorF(0.0f, 0.20f, 0.60f, 1.0f);
            p.toggleOffBg = D2D1::ColorF(0.75f, 0.75f, 0.75f, 1.0f);
        }

        p.accentSubtle = p.accentSoftBg;
        p.panelOuterBorder = p.panelBorder;
        p.textPrimary = p.primaryText;
        p.textSecondary = p.secondaryText;
        p.textMuted = p.mutedText;
        return p;
    }

    const auto rgb = resolveAccentRgbForId(isDark, accentColor);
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
        p.secondaryText = D2D1::ColorF(203.0f / 255.0f, 213.0f / 255.0f, 225.0f / 255.0f, 0.92f);
        p.mutedText = D2D1::ColorF(166.0f / 255.0f, 180.0f / 255.0f, 200.0f / 255.0f, 0.92f);
        p.iconDefault = D2D1::ColorF(228.0f / 255.0f, 232.0f / 255.0f, 240.0f / 255.0f, 0.92f);
        p.iconHover = D2D1::ColorF(1.0f, 1.0f, 1.0f, 1.0f);
        p.divider = D2D1::ColorF(1.0f, 1.0f, 1.0f, 0.14f);
        p.hoverBg = D2D1::ColorF(1.0f, 1.0f, 1.0f, 0.095f);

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
        p.iconDefault = D2D1::ColorF(24.0f / 255.0f, 24.0f / 255.0f, 27.0f / 255.0f, 0.95f);
        p.iconHover = D2D1::ColorF(9.0f / 255.0f, 9.0f / 255.0f, 11.0f / 255.0f, 1.00f);
        p.divider = D2D1::ColorF(15.0f / 255.0f, 23.0f / 255.0f, 42.0f / 255.0f, 0.145f);
        p.hoverBg = D2D1::ColorF(15.0f / 255.0f, 23.0f / 255.0f, 42.0f / 255.0f, 0.068f);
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
    const std::string resolvedMaterial = surfaceMaterial.empty()
        ? tools3000::core::ConfigManager::instance().get<std::string>("/general/surfaceMaterial", "mica")
        : surfaceMaterial;
    p.panelBg = surfaceTint(isDark, resolvedMaterial);
    p.onAccent = contrastingInk(p.accent);
    // 全档位强调文字 WCAG 对比度双向最差走廊底色保底：
    // 深色按压纯白网页毛玻璃最亮上界 #282B33、浅色按压纯黑幕布毛玻璃最暗下界 #E6E9EE 与实底取最不利者校验，
    // 确保无论纯黑/纯白背景与实底/毛玻璃均恒定 >= 5.5:1
    const D2D1_COLOR_F corridorWorstBg = isDark
        ? D2D1::ColorF(0x282B33u, 1.0f)
        : D2D1::ColorF(0xE6E9EEu, 1.0f);
    const D2D1_COLOR_F accentRefBg =
        (isDark ? (srgbRelativeLuminance(corridorWorstBg) > srgbRelativeLuminance(p.panelBg))
                : (srgbRelativeLuminance(corridorWorstBg) < srgbRelativeLuminance(p.panelBg)))
            ? corridorWorstBg
            : p.panelBg;
    p.accentText = ensureAccessibleAccentText(
        isDark ? p.accentText : D2D1::ColorF(rgb.r, rgb.g, rgb.b, 0.98f),
        accentRefBg,
        isDark,
        5.5f);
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
    StyleOptions opts{};
    opts.isDark = isDark;
    opts.shadowScale = shadowScale;
    opts.fastInteractiveMode = false;
    drawGlassPanel(rt, rect, radius, opts);
}

void FloatingGlassBar::drawGlassPanel(
    ID2D1RenderTarget* rt,
    const D2D1_RECT_F& rect,
    float radius,
    const StyleOptions& options) {
    if (!rt) return;

    const bool isDark = options.isDark;
    const float ss = std::clamp(options.shadowScale > 0.0f ? options.shadowScale : 1.0f, 1.0f, 4.0f);
    const bool fullSurfaceWindowMode = (rect.left <= 0.5f && rect.top <= 0.5f);
    const bool effectiveFast = options.fastInteractiveMode || fastInteractiveGlassMode;

    const auto rr = D2D1::RoundedRect(rect, radius, radius);

    // 高对比度实底保护：跳过模糊背板采样与柔光阴影，直接绘制不透明高对比圆角底板与 1.75px 醒目边框
    const bool isHighContrast = (displayPalette && displayPalette->isDark == isDark)
        ? displayPalette->isHighContrast
        : tools3000::core::RuntimeCapabilities::instance().snapshot().highContrast;
    if (isHighContrast) {
        if (fullSurfaceWindowMode) {
            rt->Clear(D2D1::ColorF(0.0f, 0.0f, 0.0f, 0.0f));
        }
        const ThemePalette pal = (displayPalette && displayPalette->isDark == isDark && displayPalette->isHighContrast)
            ? *displayPalette
            : resolveThemePaletteForState(isDark, true);
        ComPtr<ID2D1SolidColorBrush> hcBrush;
        if (SUCCEEDED(rt->CreateSolidColorBrush(pal.panelBg, hcBrush.GetAddressOf())) && hcBrush) {
            rt->FillRoundedRectangle(rr, hcBrush.Get());
            const float borderWidth = 1.75f * ss;
            const float inset = borderWidth * 0.5f;
            const D2D1_RECT_F borderRect = D2D1::RectF(
                rect.left + inset, rect.top + inset,
                rect.right - inset, rect.bottom - inset);
            if (borderRect.right > borderRect.left && borderRect.bottom > borderRect.top) {
                const float borderRadius = (std::max)(1.0f, radius - inset);
                hcBrush->SetColor(pal.panelOuterBorder);
                rt->DrawRoundedRectangle(
                    D2D1::RoundedRect(borderRect, borderRadius, borderRadius),
                    hcBrush.Get(),
                    borderWidth);
            }
        }
        return;
    }

    const auto caps = tools3000::core::RuntimeCapabilities::instance().snapshot();
    const auto& cfg = tools3000::core::ConfigManager::instance();
    const std::string overlayStyle = cfg.get<std::string>("/capture/floatingOverlayStyle", "solid");
    const std::string material = cfg.get<std::string>("/general/surfaceMaterial", "mica");

    const bool hasLiveBackdrop =
        shouldUseFrostedBackdrop(overlayStyle, material, isHighContrast, caps.transparencyEnabled) &&
        glassBackdrop != nullptr &&
        glassBackdrop->blurredBitmap != nullptr &&
        glassBackdrop->canvasSize.width > 1.0f &&
        glassBackdrop->canvasSize.height > 1.0f &&
        (rect.right - rect.left) > 1.0f &&
        (rect.bottom - rect.top) > 1.0f;

    const GlassPanelRenderPlan renderPlan =
        resolveGlassPanelRenderPlan(fullSurfaceWindowMode, hasLiveBackdrop, effectiveFast);

    if (fullSurfaceWindowMode) {
        // 独立无边框浮窗模式（如录制状态悬浮条）：先清空四角透明像素，外阴影与圆角交由系统 DWM/Rgn 双保险承接
        rt->Clear(D2D1::ColorF(0.0f, 0.0f, 0.0f, 0.0f));
    } else {
        // 1. 画布内浮岛模式：单画刷 SetColor 复用渲染光学扩散微阴影（彻底消除每层新建 SolidColorBrush 开销）
        struct ShadowStep {
            float dx;
            float dy;
            float expand;
            float alpha;
        };

        static constexpr ShadowStep keySteps[] = {
            { 0.0f, 1.0f, 0.4f, 0.050f },
            { 0.0f, 2.2f, 1.4f, 0.036f },
            { 0.0f, 3.6f, 2.8f, 0.022f },
        };

        static constexpr ShadowStep ambientSteps[] = {
            { 0.0f, 4.5f, 4.2f,  0.026f },
            { 0.0f, 7.5f, 8.2f,  0.018f },
            { 0.0f, 11.0f, 13.5f, 0.012f },
            { 0.0f, 15.0f, 20.0f, 0.006f },
        };

        // 拖拽热路径 / WARP 软光栅化轻量 2 层平滑外投影（保留立体悬浮层次，削减 70%+ 阴影圆角光栅开销）
        static constexpr ShadowStep fastSteps[] = {
            { 0.0f, 8.0f, 10.0f, 0.036f },
            { 0.0f, 2.2f,  1.8f, 0.072f },
        };

        const float shadowMul = isDark ? 1.28f : 0.96f;
        const float sr = isDark ? 0.0f : (10.0f / 255.0f);
        const float sg = isDark ? 0.0f : (18.0f / 255.0f);
        const float sb = isDark ? 0.0f : (34.0f / 255.0f);

        ComPtr<ID2D1SolidColorBrush> shadowBrush;
        if (SUCCEEDED(rt->CreateSolidColorBrush(D2D1::ColorF(sr, sg, sb, 0.0f), shadowBrush.GetAddressOf())) &&
            shadowBrush) {
            auto renderShadow = [&](const ShadowStep* steps, size_t count) {
                for (size_t i = 0; i < count; ++i) {
                    shadowBrush->SetColor(
                        D2D1::ColorF(sr, sg, sb, (std::min)(0.65f, steps[i].alpha * shadowMul)));
                    const float exp = steps[i].expand * ss;
                    const float dx  = steps[i].dx * ss;
                    const float dy  = steps[i].dy * ss;
                    const auto sRect = D2D1::RectF(
                        rect.left - exp + dx,
                        rect.top - exp + dy,
                        rect.right + exp + dx,
                        rect.bottom + exp + dy);
                    rt->FillRoundedRectangle(
                        D2D1::RoundedRect(sRect, radius + exp, radius + exp),
                        shadowBrush.Get());
                }
            };

            if (renderPlan.shadowLayerCount <= 2u) {
                renderShadow(fastSteps, sizeof(fastSteps) / sizeof(fastSteps[0]));
            } else {
                renderShadow(ambientSteps, sizeof(ambientSteps) / sizeof(ambientSteps[0]));
                renderShadow(keySteps, sizeof(keySteps) / sizeof(keySteps[0]));
            }
        }
    }

    // 2. 真实背景毛玻璃折射层：ID2D1BitmapBrush 单 Pass 零离屏层圆角直绘
    //    - 彻底取代 CreateRoundedRectangleGeometry + CreateLayer + PushLayer + DrawBitmap + PopLayer 离屏合成；
    //    - 通过仿射矩阵将位图 DIP 空间 [0..bmpW, 0..bmpH] 映射至逻辑画布 [canvasOrigin, canvasOrigin + canvasSize]，
    //      自动叠乘 rt 当前多屏视口平移/缩放矩阵，像素级 1:1 对齐底图并原生支持负坐标副屏；
    //    - 配合 D2D1_EXTEND_MODE_CLAMP，工具栏拖至屏幕边缘轻微越界时平滑夹紧边缘色，绝不突然断电闪白。
    bool backdropDrawn = false;
    if (renderPlan.useLiveBackdropLayer) {
        const D2D1_SIZE_F bmpSize = glassBackdrop->blurredBitmap->GetSize();
        if (bmpSize.width > 1.0f && bmpSize.height > 1.0f) {
            const float invW = 1.0f / glassBackdrop->canvasSize.width;
            const float invH = 1.0f / glassBackdrop->canvasSize.height;
            const float relL = (rect.left - glassBackdrop->canvasOrigin.x) * invW;
            const float relT = (rect.top - glassBackdrop->canvasOrigin.y) * invH;
            const float relR = (rect.right - glassBackdrop->canvasOrigin.x) * invW;
            const float relB = (rect.bottom - glassBackdrop->canvasOrigin.y) * invH;
            const bool intersectsBackdrop =
                relR > 0.0f && relL < 1.0f && relB > 0.0f && relT < 1.0f;
            if (intersectsBackdrop) {
                const D2D1_MATRIX_3X2_F brushTransform = computeBackdropBrushTransform(
                    glassBackdrop->canvasOrigin, glassBackdrop->canvasSize, bmpSize);
                const D2D1_BITMAP_BRUSH_PROPERTIES bmpProps = D2D1::BitmapBrushProperties(
                    D2D1_EXTEND_MODE_CLAMP,
                    D2D1_EXTEND_MODE_CLAMP,
                    D2D1_BITMAP_INTERPOLATION_MODE_LINEAR);
                const D2D1_BRUSH_PROPERTIES brushProps = D2D1::BrushProperties(1.0f, brushTransform);
                ComPtr<ID2D1BitmapBrush> bitmapBrush;
                if (SUCCEEDED(rt->CreateBitmapBrush(
                        glassBackdrop->blurredBitmap,
                        &bmpProps,
                        &brushProps,
                        bitmapBrush.GetAddressOf())) &&
                    bitmapBrush) {
                    rt->FillRoundedRectangle(rr, bitmapBrush.Get());
                    backdropDrawn = true;
                }
            }
        }
    }

    // 3. 主体填充 + 内描边高光 + 外分离轮廓丝
    const auto baseTint = (displayPalette && displayPalette->isDark == isDark)
        ? displayPalette->panelBg
        : surfaceTint(isDark, material);

    if (!renderPlan.useBodyGradient) {
        // WARP 软渲染轻量快速路径：保留前序 ID2D1BitmapBrush 真毛玻璃折射层，单画刷 SetColor 复用完成表面填充
        // + 内高光 + 外收边（0 渐变停止点集合、0 线性渐变画刷、0 离屏 Layer）。
        D2D1_COLOR_F fastBody{};
        if (backdropDrawn) {
            float fastAlpha = 0.65f;
            if (material == "acrylic") {
                fastAlpha = isDark ? 0.61f : 0.53f;
            } else if (material == "warm") {
                fastAlpha = isDark ? 0.725f : 0.65f;
            } else {
                fastAlpha = isDark ? 0.68f : 0.59f;
            }
            fastBody = isDark
                ? shiftLuminance(baseTint, +0.008f, fastAlpha)
                : (material == "warm"
                    ? D2D1::ColorF(0xFFFDF8u, fastAlpha)
                    : D2D1::ColorF(252.0f / 255.0f, 253.0f / 255.0f, 255.0f / 255.0f, fastAlpha));
        } else if (material == "warm") {
            fastBody = isDark
                ? D2D1::ColorF(0x26211Fu, 1.0f)
                : D2D1::ColorF(0xFFFDF8u, 1.0f);
        } else {
            // 默认纯净实底 & 无背板退化态：浅色 100% 不透明纯白 #FFFFFF，深色 100% 不透明深曜石 #181A20
            fastBody = isDark
                ? D2D1::ColorF(0x181A20u, 1.0f)
                : D2D1::ColorF(1.0f, 1.0f, 1.0f, 1.0f);
        }

        ComPtr<ID2D1SolidColorBrush> surfaceBrush;
        if (SUCCEEDED(rt->CreateSolidColorBrush(fastBody, surfaceBrush.GetAddressOf())) && surfaceBrush) {
            rt->FillRoundedRectangle(rr, surfaceBrush.Get());

            const float rimInset = 0.55f;
            const D2D1_RECT_F innerRimRect = D2D1::RectF(
                rect.left + rimInset, rect.top + rimInset,
                rect.right - rimInset, rect.bottom - rimInset);
            if (innerRimRect.right > innerRimRect.left && innerRimRect.bottom > innerRimRect.top) {
                const float innerRimR = (std::max)(1.0f, radius - rimInset);
                surfaceBrush->SetColor(
                    isDark ? D2D1::ColorF(1.0f, 1.0f, 1.0f, 0.16f)
                           : D2D1::ColorF(1.0f, 1.0f, 1.0f, 0.80f));
                rt->DrawRoundedRectangle(
                    D2D1::RoundedRect(innerRimRect, innerRimR, innerRimR), surfaceBrush.Get(), 1.0f);
            }

            if (fullSurfaceWindowMode) {
                const auto safeOuterRect = D2D1::RectF(
                    rect.left + 0.5f, rect.top + 0.5f, rect.right - 0.5f, rect.bottom - 0.5f);
                const float safeR = (std::max)(1.0f, radius - 0.5f);
                if (isDark) {
                    // 深色独立浮窗双环收边：内缩 1.4px 微白高光托起黑底 + 最外 0.5px 暗收边在纯白网页上干脆利落
                    const auto innerHiRect = D2D1::RectF(
                        rect.left + 1.4f, rect.top + 1.4f, rect.right - 1.4f, rect.bottom - 1.4f);
                    if (innerHiRect.right > innerHiRect.left && innerHiRect.bottom > innerHiRect.top) {
                        const float innerHiR = (std::max)(1.0f, radius - 1.4f);
                        surfaceBrush->SetColor(D2D1::ColorF(1.0f, 1.0f, 1.0f, 0.14f));
                        rt->DrawRoundedRectangle(D2D1::RoundedRect(innerHiRect, innerHiR, innerHiR), surfaceBrush.Get(), 1.0f);
                    }
                    surfaceBrush->SetColor(D2D1::ColorF(0.0f, 0.0f, 0.0f, 0.42f));
                    rt->DrawRoundedRectangle(D2D1::RoundedRect(safeOuterRect, safeR, safeR), surfaceBrush.Get(), 1.0f);
                } else {
                    surfaceBrush->SetColor(D2D1::ColorF(15.0f / 255.0f, 23.0f / 255.0f, 42.0f / 255.0f, 0.13f));
                    rt->DrawRoundedRectangle(D2D1::RoundedRect(safeOuterRect, safeR, safeR), surfaceBrush.Get(), 1.0f);
                }
            } else {
                const auto outerContourRect = D2D1::RectF(
                    rect.left - 0.45f, rect.top - 0.45f, rect.right + 0.45f, rect.bottom + 0.45f);
                surfaceBrush->SetColor(
                    isDark ? D2D1::ColorF(0.0f, 0.0f, 0.0f, 0.50f)
                           : D2D1::ColorF(15.0f / 255.0f, 23.0f / 255.0f, 42.0f / 255.0f, 0.12f));
                rt->DrawRoundedRectangle(
                    D2D1::RoundedRect(outerContourRect, radius + 0.45f, radius + 0.45f),
                    surfaceBrush.Get(), 0.9f);
            }
        }
        return;
    }

    D2D1_COLOR_F bodyTop{};
    D2D1_COLOR_F bodyBottom{};
    if (backdropDrawn) {
        float topAlpha = 0.62f;
        float bottomAlpha = 0.56f;
        if (material == "acrylic") {
            // Fluent 2 / Apple Vibrancy 透光微晶 Tint（配合 ~22px 深度柔焦 + Luminosity 安全走廊）
            topAlpha = isDark ? 0.58f : 0.56f;
            bottomAlpha = isDark ? 0.64f : 0.50f;
        } else if (material == "warm") {
            topAlpha = isDark ? 0.70f : 0.68f;
            bottomAlpha = isDark ? 0.75f : 0.62f;
        } else {
            // Mica / Mica Alt 透光微晶 Tint
            topAlpha = isDark ? 0.66f : 0.62f;
            bottomAlpha = isDark ? 0.70f : 0.56f;
        }
        bodyTop = isDark
            ? shiftLuminance(baseTint, +0.020f, topAlpha)
            : (material == "warm"
                ? D2D1::ColorF(0xFFFDF8u, topAlpha)
                : D2D1::ColorF(1.0f, 1.0f, 1.0f, topAlpha));
        bodyBottom = isDark
            ? shiftLuminance(baseTint, -0.012f, bottomAlpha)
            : (material == "warm"
                ? D2D1::ColorF(0xFBF7ECu, bottomAlpha)
                : D2D1::ColorF(248.0f / 255.0f, 250.0f / 255.0f, 253.0f / 255.0f, bottomAlpha));
    } else if (material == "warm") {
        // 护眼暖纸实底：100% 不透明温润宣纸 / 暖炭咖啡，零漏黑
        bodyTop = isDark ? D2D1::ColorF(0x2B2523u, 1.0f) : D2D1::ColorF(0xFFFDF8u, 1.0f);
        bodyBottom = isDark ? D2D1::ColorF(0x231E1Cu, 1.0f) : D2D1::ColorF(0xFBF8F0u, 1.0f);
    } else if (isDark) {
        // 深色极净曜石实底：100% 不透明 #1E2129 -> #16181E 极克制微光感，零发灰
        bodyTop = D2D1::ColorF(0x1E2129u, 1.0f);
        bodyBottom = D2D1::ColorF(0x16181Eu, 1.0f);
    } else {
        // 浅色极净瓷白实底：顶到底 100% 不透明纯白 #FFFFFF，彻底消灭冷蓝灰发暗渐变与漏黑
        bodyTop = D2D1::ColorF(1.0f, 1.0f, 1.0f, 1.0f);
        bodyBottom = D2D1::ColorF(1.0f, 1.0f, 1.0f, 1.0f);
    }

    D2D1_GRADIENT_STOP bodyStops[2] = {
        { 0.0f, bodyTop },
        { 1.0f, bodyBottom },
    };
    ComPtr<ID2D1GradientStopCollection> bodyStopCol;
    ComPtr<ID2D1LinearGradientBrush> bodyGrad;
    if (SUCCEEDED(rt->CreateGradientStopCollection(
            bodyStops, 2, D2D1_GAMMA_2_2, D2D1_EXTEND_MODE_CLAMP, bodyStopCol.GetAddressOf())) &&
        SUCCEEDED(rt->CreateLinearGradientBrush(
            D2D1::LinearGradientBrushProperties(
                D2D1::Point2F(rect.left, rect.top),
                D2D1::Point2F(rect.left, rect.bottom)),
            bodyStopCol.Get(), bodyGrad.GetAddressOf())) && bodyGrad) {
        rt->FillRoundedRectangle(rr, bodyGrad.Get());
    } else {
        ComPtr<ID2D1SolidColorBrush> body;
        if (SUCCEEDED(rt->CreateSolidColorBrush(bodyTop, body.GetAddressOf()))) {
            rt->FillRoundedRectangle(rr, body.Get());
        }
    }

    // 4. 顶部 1px 微晶玻璃高光内环（赋予玻璃实体边缘折射光泽）
    const float rimInset = 0.55f;
    const D2D1_RECT_F innerRimRect = D2D1::RectF(
        rect.left + rimInset, rect.top + rimInset,
        rect.right - rimInset, rect.bottom - rimInset);
    if (innerRimRect.right > innerRimRect.left && innerRimRect.bottom > innerRimRect.top) {
        const float innerRimR = (std::max)(1.0f, radius - rimInset);
        D2D1_GRADIENT_STOP rimStops[3] = {
            { 0.0f, isDark ? D2D1::ColorF(1.0f, 1.0f, 1.0f, 0.22f)
                           : D2D1::ColorF(1.0f, 1.0f, 1.0f, 0.92f) },
            { 0.42f, isDark ? D2D1::ColorF(1.0f, 1.0f, 1.0f, 0.08f)
                            : D2D1::ColorF(1.0f, 1.0f, 1.0f, 0.45f) },
            { 1.0f, isDark ? D2D1::ColorF(1.0f, 1.0f, 1.0f, 0.04f)
                           : D2D1::ColorF(226.0f / 255.0f, 232.0f / 255.0f, 240.0f / 255.0f, 0.34f) },
        };
        ComPtr<ID2D1GradientStopCollection> rimStopCol;
        ComPtr<ID2D1LinearGradientBrush> rimGrad;
        if (SUCCEEDED(rt->CreateGradientStopCollection(
                rimStops, 3, D2D1_GAMMA_2_2, D2D1_EXTEND_MODE_CLAMP, rimStopCol.GetAddressOf())) &&
            SUCCEEDED(rt->CreateLinearGradientBrush(
                D2D1::LinearGradientBrushProperties(
                    D2D1::Point2F(innerRimRect.left, innerRimRect.top),
                    D2D1::Point2F(innerRimRect.left, innerRimRect.bottom)),
                rimStopCol.Get(), rimGrad.GetAddressOf())) && rimGrad) {
            rt->DrawRoundedRectangle(D2D1::RoundedRect(innerRimRect, innerRimR, innerRimR), rimGrad.Get(), 1.0f);
        }
    }

    // 5. 极细防融边外分离轮廓丝（亮屏/暗幕全天候利落收边，单画刷复用）
    if (fullSurfaceWindowMode) {
        const auto safeOuterRect = D2D1::RectF(rect.left + 0.5f, rect.top + 0.5f, rect.right - 0.5f, rect.bottom - 0.5f);
        ComPtr<ID2D1SolidColorBrush> safeOuterBrush;
        rt->CreateSolidColorBrush(
            isDark ? D2D1::ColorF(0.0f, 0.0f, 0.0f, 0.42f)
                   : D2D1::ColorF(15.0f / 255.0f, 23.0f / 255.0f, 42.0f / 255.0f, 0.13f),
            safeOuterBrush.GetAddressOf());
        if (safeOuterBrush) {
            if (isDark) {
                const auto innerHiRect = D2D1::RectF(rect.left + 1.4f, rect.top + 1.4f, rect.right - 1.4f, rect.bottom - 1.4f);
                if (innerHiRect.right > innerHiRect.left && innerHiRect.bottom > innerHiRect.top) {
                    const float innerHiR = (std::max)(1.0f, radius - 1.4f);
                    safeOuterBrush->SetColor(D2D1::ColorF(1.0f, 1.0f, 1.0f, 0.14f));
                    rt->DrawRoundedRectangle(D2D1::RoundedRect(innerHiRect, innerHiR, innerHiR), safeOuterBrush.Get(), 1.0f);
                }
                safeOuterBrush->SetColor(D2D1::ColorF(0.0f, 0.0f, 0.0f, 0.42f));
            }
            const float safeR = (std::max)(1.0f, radius - 0.5f);
            rt->DrawRoundedRectangle(D2D1::RoundedRect(safeOuterRect, safeR, safeR), safeOuterBrush.Get(), 1.0f);
        }
    } else {
        const auto outerContourRect = D2D1::RectF(rect.left - 0.45f, rect.top - 0.45f, rect.right + 0.45f, rect.bottom + 0.45f);
        ComPtr<ID2D1SolidColorBrush> outerBrush;
        rt->CreateSolidColorBrush(
            isDark ? D2D1::ColorF(0.0f, 0.0f, 0.0f, 0.50f)
                   : D2D1::ColorF(15.0f / 255.0f, 23.0f / 255.0f, 42.0f / 255.0f, 0.12f),
            outerBrush.GetAddressOf());
        if (outerBrush) {
            rt->DrawRoundedRectangle(D2D1::RoundedRect(outerContourRect, radius + 0.45f, radius + 0.45f),
                                     outerBrush.Get(), 0.95f);
        }
    }
}

void FloatingGlassBar::drawOpaqueGlassSurface(
    ID2D1RenderTarget* rt,
    const D2D1_RECT_F& rect,
    float radius,
    bool isDark) {
    if (!rt) return;

    const bool isHighContrast = (displayPalette && displayPalette->isDark == isDark)
        ? displayPalette->isHighContrast
        : tools3000::core::RuntimeCapabilities::instance().snapshot().highContrast;
    if (isHighContrast) {
        const ThemePalette pal = (displayPalette && displayPalette->isDark == isDark && displayPalette->isHighContrast)
            ? *displayPalette
            : resolveThemePaletteForState(isDark, true);
        rt->Clear(D2D1::ColorF(pal.panelBg.r, pal.panelBg.g, pal.panelBg.b, 1.0f));
        ComPtr<ID2D1SolidColorBrush> borderBrush;
        if (SUCCEEDED(rt->CreateSolidColorBrush(pal.panelOuterBorder, borderBrush.GetAddressOf())) && borderBrush) {
            constexpr float borderWidth = 1.75f;
            const float inset = borderWidth * 0.5f;
            const D2D1_RECT_F borderRect = D2D1::RectF(
                rect.left + inset, rect.top + inset,
                rect.right - inset, rect.bottom - inset);
            if (borderRect.right > borderRect.left && borderRect.bottom > borderRect.top) {
                const float borderRadius = (std::max)(1.0f, radius - inset);
                rt->DrawRoundedRectangle(
                    D2D1::RoundedRect(borderRect, borderRadius, borderRadius),
                    borderBrush.Get(),
                    borderWidth);
            }
        }
        return;
    }

    const auto caps = tools3000::core::RuntimeCapabilities::instance().snapshot();
    const auto& cfg = tools3000::core::ConfigManager::instance();
    const std::string overlayStyle = cfg.get<std::string>("/capture/floatingOverlayStyle", "solid");
    const std::string material = cfg.get<std::string>("/general/surfaceMaterial", "mica");
    const auto baseTint = (displayPalette && displayPalette->isDark == isDark)
        ? displayPalette->panelBg
        : surfaceTint(isDark, material);

    // 1. 先用不透明基色填满物理画布四角（防止被 SetWindowRgn 裁切时出现黑角）
    const D2D1_COLOR_F opaqueBase = (material == "warm")
        ? D2D1::ColorF(isDark ? 0x26211Fu : 0xFFFDF8u, 1.0f)
        : D2D1::ColorF(isDark ? 0x181A20u : 0xFFFFFFu, 1.0f);
    rt->Clear(opaqueBase);

    // 1b. 仅在光学毛玻璃启用且挂载有效局部模糊背板时绘制模糊底图，否则保持 100% 极净实底
    bool backdropDrawn = false;
    if (shouldUseFrostedBackdrop(overlayStyle, material, isHighContrast, caps.transparencyEnabled) &&
        glassBackdrop != nullptr &&
        glassBackdrop->blurredBitmap != nullptr &&
        glassBackdrop->canvasSize.width > 1.0f &&
        glassBackdrop->canvasSize.height > 1.0f &&
        (rect.right - rect.left) > 1.0f &&
        (rect.bottom - rect.top) > 1.0f) {
        const D2D1_SIZE_F bmpSize = glassBackdrop->blurredBitmap->GetSize();
        if (bmpSize.width > 1.0f && bmpSize.height > 1.0f) {
            const float invW = 1.0f / glassBackdrop->canvasSize.width;
            const float invH = 1.0f / glassBackdrop->canvasSize.height;
            const float relL = (rect.left - glassBackdrop->canvasOrigin.x) * invW;
            const float relT = (rect.top - glassBackdrop->canvasOrigin.y) * invH;
            const float relR = (rect.right - glassBackdrop->canvasOrigin.x) * invW;
            const float relB = (rect.bottom - glassBackdrop->canvasOrigin.y) * invH;
            if (relL >= -0.05f && relT >= -0.05f && relR <= 1.05f && relB <= 1.05f) {
                const D2D1_RECT_F srcRect = D2D1::RectF(
                    clamp01(relL) * bmpSize.width,
                    clamp01(relT) * bmpSize.height,
                    clamp01(relR) * bmpSize.width,
                    clamp01(relB) * bmpSize.height);
                if (srcRect.right > srcRect.left + 0.05f && srcRect.bottom > srcRect.top + 0.05f) {
                    rt->DrawBitmap(
                        glassBackdrop->blurredBitmap,
                        rect,
                        1.0f,
                        D2D1_BITMAP_INTERPOLATION_MODE_LINEAR,
                        srcRect);
                    backdropDrawn = true;
                }
            }
        }
    }

    D2D1_COLOR_F bodyTop{};
    D2D1_COLOR_F bodyBottom{};
    if (backdropDrawn) {
        float topAlpha = 0.62f;
        float bottomAlpha = 0.56f;
        if (material == "acrylic") {
            topAlpha = isDark ? 0.58f : 0.56f;
            bottomAlpha = isDark ? 0.64f : 0.50f;
        } else if (material == "warm") {
            topAlpha = isDark ? 0.70f : 0.68f;
            bottomAlpha = isDark ? 0.75f : 0.62f;
        } else {
            topAlpha = isDark ? 0.66f : 0.62f;
            bottomAlpha = isDark ? 0.70f : 0.56f;
        }
        bodyTop = isDark
            ? shiftLuminance(baseTint, +0.020f, topAlpha)
            : (material == "warm"
                ? D2D1::ColorF(0xFFFDF8u, topAlpha)
                : D2D1::ColorF(1.0f, 1.0f, 1.0f, topAlpha));
        bodyBottom = isDark
            ? shiftLuminance(baseTint, -0.012f, bottomAlpha)
            : (material == "warm"
                ? D2D1::ColorF(0xFBF7ECu, bottomAlpha)
                : D2D1::ColorF(248.0f / 255.0f, 250.0f / 255.0f, 253.0f / 255.0f, bottomAlpha));
    } else if (material == "warm") {
        bodyTop = isDark ? D2D1::ColorF(0x2B2523u, 1.0f) : D2D1::ColorF(0xFFFDF8u, 1.0f);
        bodyBottom = isDark ? D2D1::ColorF(0x231E1Cu, 1.0f) : D2D1::ColorF(0xFBF8F0u, 1.0f);
    } else if (isDark) {
        bodyTop = D2D1::ColorF(0x1E2129u, 1.0f);
        bodyBottom = D2D1::ColorF(0x16181Eu, 1.0f);
    } else {
        bodyTop = D2D1::ColorF(1.0f, 1.0f, 1.0f, 1.0f);
        bodyBottom = D2D1::ColorF(1.0f, 1.0f, 1.0f, 1.0f);
    }

    D2D1_GRADIENT_STOP bodyStops[2] = { { 0.0f, bodyTop }, { 1.0f, bodyBottom } };
    ComPtr<ID2D1GradientStopCollection> bodyStopCol;
    ComPtr<ID2D1LinearGradientBrush> bodyGrad;
    if (SUCCEEDED(rt->CreateGradientStopCollection(
            bodyStops, 2, D2D1_GAMMA_2_2, D2D1_EXTEND_MODE_CLAMP, bodyStopCol.GetAddressOf())) &&
        SUCCEEDED(rt->CreateLinearGradientBrush(
            D2D1::LinearGradientBrushProperties(
                D2D1::Point2F(rect.left, rect.top),
                D2D1::Point2F(rect.left, rect.bottom)),
            bodyStopCol.Get(), bodyGrad.GetAddressOf())) && bodyGrad) {
        rt->FillRectangle(rect, bodyGrad.Get());
    }

    // 3. 顶部 1px 微晶玻璃高光内环（内缩避开 RGN 边缘）
    const float rimInset = 1.1f;
    const D2D1_RECT_F innerRimRect = D2D1::RectF(
        rect.left + rimInset, rect.top + rimInset,
        rect.right - rimInset, rect.bottom - rimInset);
    if (innerRimRect.right > innerRimRect.left && innerRimRect.bottom > innerRimRect.top) {
        const float innerRimR = (std::max)(1.0f, radius - rimInset);
        D2D1_GRADIENT_STOP rimStops[3] = {
            { 0.0f, isDark ? D2D1::ColorF(1.0f, 1.0f, 1.0f, 0.22f)
                           : D2D1::ColorF(1.0f, 1.0f, 1.0f, 0.90f) },
            { 0.45f, isDark ? D2D1::ColorF(1.0f, 1.0f, 1.0f, 0.08f)
                            : D2D1::ColorF(1.0f, 1.0f, 1.0f, 0.42f) },
            { 1.0f, isDark ? D2D1::ColorF(1.0f, 1.0f, 1.0f, 0.04f)
                           : D2D1::ColorF(226.0f / 255.0f, 232.0f / 255.0f, 240.0f / 255.0f, 0.30f) },
        };
        ComPtr<ID2D1GradientStopCollection> rimStopCol;
        ComPtr<ID2D1LinearGradientBrush> rimGrad;
        if (SUCCEEDED(rt->CreateGradientStopCollection(
                rimStops, 3, D2D1_GAMMA_2_2, D2D1_EXTEND_MODE_CLAMP, rimStopCol.GetAddressOf())) &&
            SUCCEEDED(rt->CreateLinearGradientBrush(
                D2D1::LinearGradientBrushProperties(
                    D2D1::Point2F(innerRimRect.left, innerRimRect.top),
                    D2D1::Point2F(innerRimRect.left, innerRimRect.bottom)),
                rimStopCol.Get(), rimGrad.GetAddressOf())) && rimGrad) {
            rt->DrawRoundedRectangle(D2D1::RoundedRect(innerRimRect, innerRimR, innerRimR), rimGrad.Get(), 1.0f);
        }
    }

    // 4. 细腻双环分离外框丝（深色最外 0.5px 暗收边 + 内缩 1.4px 微白高光，确保纯白网页与深暗壁纸均干脆利落）
    const D2D1_RECT_F safeOuterRect = D2D1::RectF(
        rect.left + 0.5f, rect.top + 0.5f,
        rect.right - 0.5f, rect.bottom - 0.5f);
    ComPtr<ID2D1SolidColorBrush> safeOuterBrush;
    rt->CreateSolidColorBrush(
        isDark ? D2D1::ColorF(0.0f, 0.0f, 0.0f, 0.42f)
               : D2D1::ColorF(15.0f / 255.0f, 23.0f / 255.0f, 42.0f / 255.0f, 0.13f),
        safeOuterBrush.GetAddressOf());
    if (safeOuterBrush) {
        if (isDark) {
            const D2D1_RECT_F innerHiRect = D2D1::RectF(
                rect.left + 1.4f, rect.top + 1.4f,
                rect.right - 1.4f, rect.bottom - 1.4f);
            if (innerHiRect.right > innerHiRect.left && innerHiRect.bottom > innerHiRect.top) {
                const float innerHiR = (std::max)(1.0f, radius - 1.4f);
                safeOuterBrush->SetColor(D2D1::ColorF(1.0f, 1.0f, 1.0f, 0.14f));
                rt->DrawRoundedRectangle(D2D1::RoundedRect(innerHiRect, innerHiR, innerHiR), safeOuterBrush.Get(), 1.0f);
            }
            safeOuterBrush->SetColor(D2D1::ColorF(0.0f, 0.0f, 0.0f, 0.42f));
        }
        const float safeR = (std::max)(1.0f, radius - 0.5f);
        rt->DrawRoundedRectangle(D2D1::RoundedRect(safeOuterRect, safeR, safeR), safeOuterBrush.Get(), 1.0f);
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
        // 保留品牌强调色清脆明快质感，杜绝灰化冲淡发闷
        const D2D1_COLOR_F base = effectiveAccentColor(alpha);
        const float hoverBoost = isHovered ? 0.06f : 0.0f;
        const D2D1_COLOR_F topCol = D2D1::ColorF(
            clamp01(base.r + (1.0f - base.r) * (0.06f + hoverBoost)),
            clamp01(base.g + (1.0f - base.g) * (0.06f + hoverBoost)),
            clamp01(base.b + (1.0f - base.b) * (0.06f + hoverBoost)),
            alpha);
        const D2D1_COLOR_F botCol = D2D1::ColorF(
            clamp01(base.r * (0.94f + hoverBoost * 0.45f)),
            clamp01(base.g * (0.94f + hoverBoost * 0.45f)),
            clamp01(base.b * (0.94f + hoverBoost * 0.45f)),
            alpha);

        // 克制贴边同色微辉光（轻盈通透不厚重）
        const float unit = (std::max)(0.5f, (rect.bottom - rect.top) / 32.0f);
        ComPtr<ID2D1SolidColorBrush> glowBrush;
        rt->CreateSolidColorBrush(
            D2D1::ColorF(base.r, base.g, base.b, alpha * (isHovered ? 0.22f : 0.13f)),
            glowBrush.GetAddressOf());
        if (glowBrush) {
            auto glowRect = D2D1::RectF(
                rect.left - 0.3f * unit, rect.top + 0.7f * unit,
                rect.right + 0.3f * unit, rect.bottom + 1.4f * unit);
            rt->FillRoundedRectangle(D2D1::RoundedRect(glowRect, radius + 0.3f * unit, radius + 0.3f * unit), glowBrush.Get());
        }

        D2D1_GRADIENT_STOP stops[2] = { { 0.0f, topCol }, { 1.0f, botCol } };
        ComPtr<ID2D1GradientStopCollection> col;
        ComPtr<ID2D1LinearGradientBrush> grad;
        if (SUCCEEDED(rt->CreateGradientStopCollection(stops, 2, col.GetAddressOf())) &&
            SUCCEEDED(rt->CreateLinearGradientBrush(
                D2D1::LinearGradientBrushProperties(D2D1::Point2F(rect.left, rect.top), D2D1::Point2F(rect.left, rect.bottom)),
                col.Get(), grad.GetAddressOf())) && grad) {
            rt->FillRoundedRectangle(rr, grad.Get());
        } else {
            ComPtr<ID2D1SolidColorBrush> fallback;
            if (SUCCEEDED(rt->CreateSolidColorBrush(base, fallback.GetAddressOf())) && fallback) {
                rt->FillRoundedRectangle(rr, fallback.Get());
            }
        }

        // 顶部柔和亮白微晶内高光棱
        const float inset = 0.55f * unit;
        const D2D1_RECT_F innerRc = D2D1::RectF(
            rect.left + inset, rect.top + inset,
            rect.right - inset, rect.bottom - inset);
        if (innerRc.right > innerRc.left && innerRc.bottom > innerRc.top) {
            D2D1_GRADIENT_STOP sheenStops[2] = {
                { 0.0f, D2D1::ColorF(1.0f, 1.0f, 1.0f, 0.30f * alpha) },
                { 1.0f, D2D1::ColorF(1.0f, 1.0f, 1.0f, 0.05f * alpha) },
            };
            ComPtr<ID2D1GradientStopCollection> sCol;
            ComPtr<ID2D1LinearGradientBrush> sGrad;
            if (SUCCEEDED(rt->CreateGradientStopCollection(sheenStops, 2, sCol.GetAddressOf())) &&
                SUCCEEDED(rt->CreateLinearGradientBrush(
                    D2D1::LinearGradientBrushProperties(D2D1::Point2F(innerRc.left, innerRc.top), D2D1::Point2F(innerRc.left, innerRc.bottom)),
                    sCol.Get(), sGrad.GetAddressOf())) && sGrad) {
                rt->DrawRoundedRectangle(
                    D2D1::RoundedRect(innerRc, (std::max)(1.0f, radius - inset), (std::max)(1.0f, radius - inset)),
                    sGrad.Get(), 0.85f * unit);
            }
        }
        return;
    }

    if (isDanger) {
        if (!isHovered && !isActive) return;
        ComPtr<ID2D1SolidColorBrush> dangerBrush, dangerBorder;
        const float a = (isHovered ? (isDark ? 0.24f : 0.14f) : (isDark ? 0.14f : 0.08f)) * alpha;
        rt->CreateSolidColorBrush(D2D1::ColorF(0.95f, 0.25f, 0.36f, a), dangerBrush.GetAddressOf());
        rt->CreateSolidColorBrush(D2D1::ColorF(0.95f, 0.30f, 0.40f, (isHovered ? 0.34f : 0.20f) * alpha), dangerBorder.GetAddressOf());
        if (dangerBrush) rt->FillRoundedRectangle(rr, dangerBrush.Get());
        if (dangerBorder) rt->DrawRoundedRectangle(rr, dangerBorder.Get(), 0.85f);
        return;
    }

    if (isActive) {
        // 高级克制微晶胶囊选中态（CleanShot / Apple 级轻凸纯白卡片微晕，告别生硬淡蓝紫块与厚重边框）
        const tools3000::core::AccentColorRGB themeRgb = effectiveAccentRGB();
        const float unit = (std::max)(0.5f, (rect.bottom - rect.top) / 32.0f);
        ComPtr<ID2D1SolidColorBrush> liftShadow, activeBg, activeTint, activeBorder, topSheen;
        if (isDark) {
            rt->CreateSolidColorBrush(D2D1::ColorF(1.0f, 1.0f, 1.0f, 0.11f * alpha), activeBg.GetAddressOf());
            rt->CreateSolidColorBrush(D2D1::ColorF(themeRgb.r, themeRgb.g, themeRgb.b, 0.14f * alpha), activeTint.GetAddressOf());
            rt->CreateSolidColorBrush(D2D1::ColorF(1.0f, 1.0f, 1.0f, 0.18f * alpha), activeBorder.GetAddressOf());
        } else {
            rt->CreateSolidColorBrush(D2D1::ColorF(15.0f / 255.0f, 23.0f / 255.0f, 42.0f / 255.0f, 0.055f * alpha), liftShadow.GetAddressOf());
            rt->CreateSolidColorBrush(D2D1::ColorF(1.0f, 1.0f, 1.0f, 0.88f * alpha), activeBg.GetAddressOf());
            rt->CreateSolidColorBrush(D2D1::ColorF(themeRgb.r, themeRgb.g, themeRgb.b, 0.075f * alpha), activeTint.GetAddressOf());
            rt->CreateSolidColorBrush(D2D1::ColorF(themeRgb.r * 0.55f + 0.45f * (15.0f / 255.0f),
                                                   themeRgb.g * 0.55f + 0.45f * (23.0f / 255.0f),
                                                   themeRgb.b * 0.55f + 0.45f * (42.0f / 255.0f),
                                                   0.18f * alpha), activeBorder.GetAddressOf());
            rt->CreateSolidColorBrush(D2D1::ColorF(1.0f, 1.0f, 1.0f, 0.82f * alpha), topSheen.GetAddressOf());
        }
        if (liftShadow) {
            const auto shRc = D2D1::RectF(rect.left, rect.top + 0.7f * unit, rect.right, rect.bottom + 1.0f * unit);
            rt->FillRoundedRectangle(D2D1::RoundedRect(shRc, radius, radius), liftShadow.Get());
        }
        if (activeBg) rt->FillRoundedRectangle(rr, activeBg.Get());
        if (activeTint) rt->FillRoundedRectangle(rr, activeTint.Get());
        if (activeBorder) rt->DrawRoundedRectangle(rr, activeBorder.Get(), 0.85f * unit);
        if (topSheen && (rect.right - rect.left) > radius * 1.4f) {
            const float yLine = rect.top + 0.85f * unit;
            rt->DrawLine(D2D1::Point2F(rect.left + radius * 0.65f, yLine),
                         D2D1::Point2F(rect.right - radius * 0.65f, yLine),
                         topSheen.Get(), 0.75f * unit);
        }
        return;
    }

    if (isHovered) {
        ComPtr<ID2D1SolidColorBrush> hoverBrush;
        const float hAlpha = (isDark ? 0.105f : 0.068f) * alpha;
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
        ? D2D1::ColorF(1.0f, 1.0f, 1.0f, 0.165f * alpha)
        : D2D1::ColorF(15.0f / 255.0f, 23.0f / 255.0f, 42.0f / 255.0f, 0.165f * alpha);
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

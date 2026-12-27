// ─────────────────────────────────────────────────────────────────────────────
// test_color_a11y_compat.inc — 色彩管线 HDR 能力闭环与 C++ 原生浮层高对比度保护单元测试
// ─────────────────────────────────────────────────────────────────────────────

#include "capture/core/FloatingGlassBar.h"
#include "core/utils/RuntimeCapabilities.h"
#include "core/utils/SharedGpuContext.h"
#include "ui/ToastStyle.h"

#include <algorithm>
#include <cmath>
#include <cstdint>
#include <string>

namespace color_a11y_compat_test {

inline double srgbChannelToLinear(float c) noexcept {
    const double v = std::clamp(static_cast<double>(c), 0.0, 1.0);
    if (v <= 0.04045) {
        return v / 12.92;
    }
    return std::pow((v + 0.055) / 1.055, 2.4);
}

inline double srgbRelativeLuminance(const D2D1_COLOR_F& color) noexcept {
    return 0.2126 * srgbChannelToLinear(color.r) +
           0.7152 * srgbChannelToLinear(color.g) +
           0.0722 * srgbChannelToLinear(color.b);
}

inline double wcagContrastRatio(const D2D1_COLOR_F& a, const D2D1_COLOR_F& b) noexcept {
    const double la = srgbRelativeLuminance(a);
    const double lb = srgbRelativeLuminance(b);
    const double lighter = (std::max)(la, lb);
    const double darker = (std::min)(la, lb);
    return (lighter + 0.05) / (darker + 0.05);
}

inline void expectColorNear(const D2D1_COLOR_F& actual, const D2D1_COLOR_F& expected, float eps = 1e-4f) {
    EXPECT_NEAR(actual.r, expected.r, eps);
    EXPECT_NEAR(actual.g, expected.g, eps);
    EXPECT_NEAR(actual.b, expected.b, eps);
    EXPECT_NEAR(actual.a, expected.a, eps);
}

}  // namespace color_a11y_compat_test

TEST(ColorA11yCompatTest, FloatingGlassBarHighContrastEnforcesOpaqueSurfaceAndWcgAaaContrast) {
    using tools3000::capture::FloatingGlassBar;
    using namespace color_a11y_compat_test;

    // 1. 深色高对比度：纯黑不透明实底 + 纯白外框/主文字/图标 + 亮黄强调色（全项满足 WCAG AAA >= 7:1）
    const auto hcDark = FloatingGlassBar::resolveThemePaletteForState(
        /*isDark=*/true, /*highContrast=*/true, "acrylic", "#222222");
    EXPECT_TRUE(hcDark.isDark);
    EXPECT_TRUE(hcDark.isHighContrast);
    expectColorNear(hcDark.panelBg, D2D1::ColorF(0.0f, 0.0f, 0.0f, 1.0f));
    expectColorNear(hcDark.panelOuterBorder, D2D1::ColorF(1.0f, 1.0f, 1.0f, 1.0f));
    expectColorNear(hcDark.panelBorder, hcDark.panelOuterBorder);
    expectColorNear(hcDark.primaryText, D2D1::ColorF(1.0f, 1.0f, 1.0f, 1.0f));
    expectColorNear(hcDark.textPrimary, hcDark.primaryText);
    expectColorNear(hcDark.iconDefault, D2D1::ColorF(1.0f, 1.0f, 1.0f, 1.0f));
    EXPECT_FLOAT_EQ(hcDark.panelBg.a, 1.0f);
    EXPECT_FLOAT_EQ(hcDark.panelOuterBorder.a, 1.0f);
    EXPECT_FLOAT_EQ(hcDark.primaryText.a, 1.0f);
    EXPECT_FLOAT_EQ(hcDark.secondaryText.a, 1.0f);
    EXPECT_FLOAT_EQ(hcDark.accent.a, 1.0f);

    EXPECT_GE(wcagContrastRatio(hcDark.primaryText, hcDark.panelBg), 7.0);
    EXPECT_GE(wcagContrastRatio(hcDark.secondaryText, hcDark.panelBg), 7.0);
    EXPECT_GE(wcagContrastRatio(hcDark.panelOuterBorder, hcDark.panelBg), 7.0);
    EXPECT_GE(wcagContrastRatio(hcDark.iconDefault, hcDark.panelBg), 7.0);
    EXPECT_GE(wcagContrastRatio(hcDark.accent, hcDark.panelBg), 7.0);
    EXPECT_GE(wcagContrastRatio(hcDark.onAccent, hcDark.accent), 7.0);

    // 2. 浅色高对比度：纯白不透明实底 + 纯黑外框/主文字/图标 + 深蓝强调色（全项满足 WCAG AAA >= 7:1）
    const auto hcLight = FloatingGlassBar::resolveThemePaletteForState(
        /*isDark=*/false, /*highContrast=*/true, "mica", "#EEEEEE");
    EXPECT_FALSE(hcLight.isDark);
    EXPECT_TRUE(hcLight.isHighContrast);
    expectColorNear(hcLight.panelBg, D2D1::ColorF(1.0f, 1.0f, 1.0f, 1.0f));
    expectColorNear(hcLight.panelOuterBorder, D2D1::ColorF(0.0f, 0.0f, 0.0f, 1.0f));
    expectColorNear(hcLight.panelBorder, hcLight.panelOuterBorder);
    expectColorNear(hcLight.primaryText, D2D1::ColorF(0.0f, 0.0f, 0.0f, 1.0f));
    expectColorNear(hcLight.textPrimary, hcLight.primaryText);
    expectColorNear(hcLight.iconDefault, D2D1::ColorF(0.0f, 0.0f, 0.0f, 1.0f));
    EXPECT_FLOAT_EQ(hcLight.panelBg.a, 1.0f);
    EXPECT_FLOAT_EQ(hcLight.panelOuterBorder.a, 1.0f);
    EXPECT_FLOAT_EQ(hcLight.primaryText.a, 1.0f);
    EXPECT_FLOAT_EQ(hcLight.secondaryText.a, 1.0f);
    EXPECT_FLOAT_EQ(hcLight.accent.a, 1.0f);

    EXPECT_GE(wcagContrastRatio(hcLight.primaryText, hcLight.panelBg), 7.0);
    EXPECT_GE(wcagContrastRatio(hcLight.secondaryText, hcLight.panelBg), 7.0);
    EXPECT_GE(wcagContrastRatio(hcLight.panelOuterBorder, hcLight.panelBg), 7.0);
    EXPECT_GE(wcagContrastRatio(hcLight.iconDefault, hcLight.panelBg), 7.0);
    EXPECT_GE(wcagContrastRatio(hcLight.accent, hcLight.panelBg), 7.0);
    EXPECT_GE(wcagContrastRatio(hcLight.onAccent, hcLight.accent), 7.0);

    // 3. 离屏 D2D 软件渲染验证：drawGlassPanel 在高对比度下跳过阴影并真实绘出不透明实底 + 高对比边框
    Microsoft::WRL::ComPtr<ID2D1Factory1> d2dFac;
    if (SUCCEEDED(tools3000::core::gpu::acquireSharedD2DFactory(d2dFac.GetAddressOf())) && d2dFac) {
        constexpr int kW = 160;
        constexpr int kH = 64;
        HDC memDc = CreateCompatibleDC(nullptr);
        if (memDc) {
            BITMAPINFO bmi{};
            bmi.bmiHeader.biSize = sizeof(BITMAPINFOHEADER);
            bmi.bmiHeader.biWidth = kW;
            bmi.bmiHeader.biHeight = -kH;
            bmi.bmiHeader.biPlanes = 1;
            bmi.bmiHeader.biBitCount = 32;
            bmi.bmiHeader.biCompression = BI_RGB;
            void* bits = nullptr;
            HBITMAP dib = CreateDIBSection(memDc, &bmi, DIB_RGB_COLORS, &bits, nullptr, 0);
            if (dib && bits) {
                HGDIOBJ oldBmp = SelectObject(memDc, dib);
                Microsoft::WRL::ComPtr<ID2D1DCRenderTarget> dcRt;
                const auto props = D2D1::RenderTargetProperties(
                    D2D1_RENDER_TARGET_TYPE_SOFTWARE,
                    D2D1::PixelFormat(DXGI_FORMAT_B8G8R8A8_UNORM, D2D1_ALPHA_MODE_PREMULTIPLIED));
                if (SUCCEEDED(d2dFac->CreateDCRenderTarget(&props, dcRt.GetAddressOf())) && dcRt) {
                    dcRt->SetDpi(96.0f, 96.0f);
                    RECT bindRc{0, 0, kW, kH};
                    if (SUCCEEDED(dcRt->BindDC(memDc, &bindRc))) {
                        const D2D1_RECT_F panelRc = D2D1::RectF(16.0f, 12.0f, 144.0f, 52.0f);
                        const auto* pixels = static_cast<const std::uint8_t*>(bits);
                        auto pixelAt = [&](int x, int y) {
                            return pixels + (static_cast<std::size_t>(y) * static_cast<std::size_t>(kW) +
                                             static_cast<std::size_t>(x)) * 4u;
                        };

                        // 深色高对比：以鲜明品红清屏验证面板完全不透明覆盖且外部无柔光阴影污染
                        {
                            FloatingGlassBar::ScopedDisplayPalette scope(&hcDark);
                            dcRt->BeginDraw();
                            dcRt->Clear(D2D1::ColorF(1.0f, 0.0f, 1.0f, 1.0f));
                            FloatingGlassBar::drawGlassPanel(
                                dcRt.Get(), panelRc, 8.0f, FloatingGlassBar::StyleOptions{true, 1.0f, false});
                            EXPECT_HRESULT_SUCCEEDED(dcRt->EndDraw());
                            GdiFlush();

                            // 面板中心必须为纯黑 (0, 0, 0)
                            const auto* center = pixelAt(80, 32);
                            EXPECT_LE(center[0], 2u);
                            EXPECT_LE(center[1], 2u);
                            EXPECT_LE(center[2], 2u);
                            // 顶边中点 (80, 12) 应命中纯白高对比边框
                            const auto* borderPx = pixelAt(80, 12);
                            EXPECT_GE(borderPx[0], 200u);
                            EXPECT_GE(borderPx[1], 200u);
                            EXPECT_GE(borderPx[2], 200u);
                            // 面板外部 (80, 4) 应保留原始品红底色（无柔光阴影绘制）
                            const auto* outside = pixelAt(80, 4);
                            EXPECT_GE(outside[0], 250u);
                            EXPECT_LE(outside[1], 5u);
                            EXPECT_GE(outside[2], 250u);
                        }

                        // 浅色高对比：以纯绿清屏验证纯白不透明覆盖与纯黑边框
                        {
                            FloatingGlassBar::ScopedDisplayPalette scope(&hcLight);
                            dcRt->BeginDraw();
                            dcRt->Clear(D2D1::ColorF(0.0f, 1.0f, 0.0f, 1.0f));
                            FloatingGlassBar::drawGlassPanel(
                                dcRt.Get(), panelRc, 8.0f, FloatingGlassBar::StyleOptions{false, 1.0f, false});
                            EXPECT_HRESULT_SUCCEEDED(dcRt->EndDraw());
                            GdiFlush();

                            const auto* center = pixelAt(80, 32);
                            EXPECT_GE(center[0], 253u);
                            EXPECT_GE(center[1], 253u);
                            EXPECT_GE(center[2], 253u);
                            const auto* borderPx = pixelAt(80, 12);
                            EXPECT_LE(borderPx[0], 40u);
                            EXPECT_LE(borderPx[1], 40u);
                            EXPECT_LE(borderPx[2], 40u);
                        }
                    }
                }
                SelectObject(memDc, oldBmp);
                DeleteObject(dib);
            }
            DeleteDC(memDc);
        }
    }
}

TEST(ColorA11yCompatTest, FloatingGlassBarNormalModePreservesStandardPaletteUnchanged) {
    using tools3000::capture::FloatingGlassBar;
    using namespace color_a11y_compat_test;

    for (bool isDark : {false, true}) {
        for (const char* mat : {"mica", "mica_alt", "acrylic", "solid", "warm"}) {
            const auto pal = FloatingGlassBar::resolveThemePaletteForState(
                isDark, /*highContrast=*/false, mat, "#10B981");
            EXPECT_EQ(pal.isDark, isDark);
            EXPECT_FALSE(pal.isHighContrast);

            const D2D1_COLOR_F expectedTint = FloatingGlassBar::surfaceTint(isDark, mat);
            expectColorNear(pal.panelBg, expectedTint);

            // 强调色精确解析自 hex，且 onAccent / 别名字段严格同步
            expectColorNear(pal.accent, D2D1::ColorF(16.0f / 255.0f, 185.0f / 255.0f, 129.0f / 255.0f, 1.0f));
            expectColorNear(pal.onAccent, FloatingGlassBar::contrastingInk(pal.accent));
            expectColorNear(pal.panelOuterBorder, pal.panelBorder);
            expectColorNear(pal.textPrimary, pal.primaryText);
            expectColorNear(pal.textSecondary, pal.secondaryText);
            expectColorNear(pal.textMuted, pal.mutedText);
            expectColorNear(pal.accentSubtle, pal.accentSoftBg);
        }

        // 常规半透材质（mica / acrylic）保留通透 alpha < 1.0，未退化为高对比实底
        const auto micaPal = FloatingGlassBar::resolveThemePaletteForState(isDark, false, "mica", "blue");
        EXPECT_LT(micaPal.panelBg.a, 0.99f);
        const auto acrylicPal = FloatingGlassBar::resolveThemePaletteForState(isDark, false, "acrylic", "blue");
        EXPECT_LT(acrylicPal.panelBg.a, micaPal.panelBg.a);
    }
}

TEST(ColorA11yCompatTest, ToastPaletteHighContrastEnforcesOpaqueHighContrast) {
    using tools3000::ui::ToastGlassPalette;
    using namespace color_a11y_compat_test;

    // 1. 深色高对比度 Toast：纯黑不透明实底 + 纯白外框与文字 + 零阴影
    const ToastGlassPalette hcDark = ToastGlassPalette::forTheme(/*isDark=*/true, /*highContrast=*/true);
    EXPECT_TRUE(hcDark.isHighContrast);
    expectColorNear(hcDark.bgTop, D2D1::ColorF(0.0f, 0.0f, 0.0f, 1.0f));
    expectColorNear(hcDark.bgBottom, D2D1::ColorF(0.0f, 0.0f, 0.0f, 1.0f));
    expectColorNear(hcDark.outerContour, D2D1::ColorF(1.0f, 1.0f, 1.0f, 1.0f));
    expectColorNear(hcDark.text, D2D1::ColorF(1.0f, 1.0f, 1.0f, 1.0f));
    EXPECT_FLOAT_EQ(hcDark.shadowNear.a, 0.0f);
    EXPECT_FLOAT_EQ(hcDark.shadowFar.a, 0.0f);
    EXPECT_GE(wcagContrastRatio(hcDark.text, hcDark.bgTop), 7.0);
    EXPECT_GE(wcagContrastRatio(hcDark.outerContour, hcDark.bgTop), 7.0);

    // 2. 浅色高对比度 Toast：纯白不透明实底 + 纯黑外框与文字 + 零阴影
    const ToastGlassPalette hcLight = ToastGlassPalette::forTheme(/*isDark=*/false, /*highContrast=*/true);
    EXPECT_TRUE(hcLight.isHighContrast);
    expectColorNear(hcLight.bgTop, D2D1::ColorF(1.0f, 1.0f, 1.0f, 1.0f));
    expectColorNear(hcLight.bgBottom, D2D1::ColorF(1.0f, 1.0f, 1.0f, 1.0f));
    expectColorNear(hcLight.outerContour, D2D1::ColorF(0.0f, 0.0f, 0.0f, 1.0f));
    expectColorNear(hcLight.text, D2D1::ColorF(0.0f, 0.0f, 0.0f, 1.0f));
    EXPECT_FLOAT_EQ(hcLight.shadowNear.a, 0.0f);
    EXPECT_FLOAT_EQ(hcLight.shadowFar.a, 0.0f);
    EXPECT_GE(wcagContrastRatio(hcLight.text, hcLight.bgTop), 7.0);
    EXPECT_GE(wcagContrastRatio(hcLight.outerContour, hcLight.bgTop), 7.0);

    // 3. 常规模式默认保持清透冰晶（完全向后兼容既有 forTheme(bool)）
    const ToastGlassPalette stdLight = ToastGlassPalette::forTheme(false);
    const ToastGlassPalette stdDark = ToastGlassPalette::forTheme(true);
    EXPECT_FALSE(stdLight.isHighContrast);
    EXPECT_FALSE(stdDark.isHighContrast);
    EXPECT_LT(stdLight.bgTop.a, 0.80f);
    EXPECT_LT(stdDark.bgTop.a, 0.70f);

    // 4. resolveForRuntime() 动态联动 TOOLS3000_SIMULATE_HIGH_CONTRAST=1 与 RuntimeCapabilities::refresh()
    auto& caps = tools3000::core::RuntimeCapabilities::instance();
    wchar_t prevHc[64]{};
    const DWORD prevLen = GetEnvironmentVariableW(
        L"TOOLS3000_SIMULATE_HIGH_CONTRAST", prevHc, static_cast<DWORD>(std::size(prevHc)));
    const bool hadPrev = (prevLen > 0 && prevLen < std::size(prevHc));
    const std::wstring savedVal = hadPrev ? std::wstring(prevHc, prevLen) : std::wstring();
    struct ScopedHcGuard {
        tools3000::core::RuntimeCapabilities& ref;
        bool had;
        std::wstring orig;
        ~ScopedHcGuard() {
            SetEnvironmentVariableW(
                L"TOOLS3000_SIMULATE_HIGH_CONTRAST", had ? orig.c_str() : nullptr);
            (void)ref.refresh();
        }
    } hcGuard{caps, hadPrev, savedVal};

    ASSERT_TRUE(SetEnvironmentVariableW(L"TOOLS3000_SIMULATE_HIGH_CONTRAST", L"1") != FALSE);
    (void)caps.refresh();
    const ToastGlassPalette rtDark = ToastGlassPalette::resolveForRuntime(true);
    const ToastGlassPalette rtLight = ToastGlassPalette::resolveForRuntime(false);
    EXPECT_TRUE(rtDark.isHighContrast);
    EXPECT_TRUE(rtLight.isHighContrast);
    EXPECT_FLOAT_EQ(rtDark.bgTop.a, 1.0f);
    EXPECT_FLOAT_EQ(rtLight.bgTop.a, 1.0f);
    EXPECT_GE(wcagContrastRatio(rtDark.text, rtDark.bgTop), 7.0);
    EXPECT_GE(wcagContrastRatio(rtLight.text, rtLight.bgTop), 7.0);
}

TEST(ColorA11yCompatTest, RuntimeCapabilitiesHdrStateRoundTripUpdatesSnapshotAndJson) {
    using tools3000::core::ColorTier;
    using tools3000::core::RawRuntimeEnvironment;
    using tools3000::core::RuntimeCapabilities;
    using tools3000::core::RuntimeChaosOverrides;

    // 1. 纯函数推导 HDR / SDR 色彩分级
    RawRuntimeEnvironment raw{};
    raw.osBuild = 26100u;
    raw.dwmCompositionEnabled = true;
    raw.isHdrActive = false;
    EXPECT_EQ(tools3000::core::resolveRuntimeCapabilities(raw, RuntimeChaosOverrides{}).colorTier,
              ColorTier::Sdr8Bit);
    raw.isHdrActive = true;
    EXPECT_EQ(tools3000::core::resolveRuntimeCapabilities(raw, RuntimeChaosOverrides{}).colorTier,
              ColorTier::HdrActive);

    // 2. 单例回填往返验证（RAII 守卫确保退出时无损恢复原状，避免污染后续用例）
    auto& caps = RuntimeCapabilities::instance();
    const bool initialHdr = (caps.snapshot().colorTier == ColorTier::HdrActive);
    struct ScopedHdrRestore {
        RuntimeCapabilities& ref;
        bool origHdr;
        ~ScopedHdrRestore() { ref.updateDetectedHdrActive(origHdr); }
    } restoreGuard{caps, initialHdr};

    caps.updateDetectedHdrActive(false);
    const auto sdrSnap = caps.snapshot();
    EXPECT_EQ(sdrSnap.colorTier, ColorTier::Sdr8Bit);
    EXPECT_EQ(sdrSnap.toJson().at("colorTier").get<std::string>(), "sdr_8bit");

    // 重复写入相同状态不应无意义递增 revision
    caps.updateDetectedHdrActive(false);
    EXPECT_EQ(caps.snapshot().revision, sdrSnap.revision);

    // 切为 HDR 活跃态：snapshot 与诊断 JSON 同步更新，revision 严格递增
    caps.updateDetectedHdrActive(true);
    const auto hdrSnap = caps.snapshot();
    EXPECT_EQ(hdrSnap.colorTier, ColorTier::HdrActive);
    EXPECT_GT(hdrSnap.revision, sdrSnap.revision);
    EXPECT_EQ(hdrSnap.toJson().at("colorTier").get<std::string>(), "hdr_active");
    EXPECT_EQ(hdrSnap.toJson().at("revision").get<std::uint64_t>(), hdrSnap.revision);

    // 切回 SDR：snapshot 与诊断 JSON 同步回到 sdr_8bit，revision 再次严格递增
    caps.updateDetectedHdrActive(false);
    const auto backSdrSnap = caps.snapshot();
    EXPECT_EQ(backSdrSnap.colorTier, ColorTier::Sdr8Bit);
    EXPECT_GT(backSdrSnap.revision, hdrSnap.revision);
    EXPECT_EQ(backSdrSnap.toJson().at("colorTier").get<std::string>(), "sdr_8bit");
}

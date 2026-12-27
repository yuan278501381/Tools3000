#pragma once
// ─────────────────────────────────────────────────────────────────────────────
// CaptureFirstRunGuide.h — F1 首次截图顶部中央微晶引导胶囊 (SSOT)
//
// 职责:
//   1. 纯策略门控 shouldShowCaptureFirstRunGuide(...)：仅普通首次截图展示，0 阻断、0 抢焦点；
//   2. 纯几何布局引擎 computeFirstRunGuideLayout(...)：单行优先 + 窄屏自动双行折行，
//      100% 支持 100%~200%+ 高 DPI 与多屏，离线单测可直接断言 8 按钮热区零重叠；
//   3. 精确点击命中测试 hitTestFirstRunGuide(...)：拦截胶囊内点选，绝不误触发框选拖拽；
//   4. 自适应深浅主题与动态强调色的 Direct2D 微晶毛玻璃绘制（纯矢量零 Emoji）。
// ─────────────────────────────────────────────────────────────────────────────

#ifndef TOOLS3000_CAPTURE_CAPTUREFIRSTRUNGUIDE_H
#define TOOLS3000_CAPTURE_CAPTUREFIRSTRUNGUIDE_H

#include "capture/core/ElementHierarchyPolicy.h"
#include "capture/core/ScreenCapture.h"
#include "core/config/MicroGuideState.h"
#include "core/i18n/UiI18n.h"
#include "core/utils/ThemeUtils.h"

#include <d2d1.h>
#include <dwrite.h>
#include <wrl/client.h>

#include <algorithm>
#include <array>
#include <cmath>
#include <functional>
#include <string>

namespace tools3000::capture {

inline constexpr const char* kCaptureFirstRunGuideTipId = "capture_first_run";
inline constexpr std::size_t kFirstRunGuideButtonCount = 8;

enum class FirstRunGuideHit : int {
    None = -1,
    GranularityStandard = 0,
    GranularityFine = 1,
    AfterToolbar = 2,
    AfterCopy = 3,
    AfterPin = 4,
    AfterOcr = 5,
    AfterTranslate = 6,
    Dismiss = 7,
    PanelBody = 8,
};

struct CaptureFirstRunGuideState {
    bool activeInSession = false;
    bool twoRowLayout = false;
    D2D1_RECT_F panelRect{};
    D2D1_RECT_F group1LabelRect{};
    D2D1_RECT_F group2LabelRect{};
    float dividerX = 0.0f;
    float dividerTop = 0.0f;
    float dividerBottom = 0.0f;
    std::array<D2D1_RECT_F, kFirstRunGuideButtonCount> btnRects{};
    FirstRunGuideHit hovered = FirstRunGuideHit::None;

    void clearLayout() noexcept {
        twoRowLayout = false;
        panelRect = {};
        group1LabelRect = {};
        group2LabelRect = {};
        dividerX = 0.0f;
        dividerTop = 0.0f;
        dividerBottom = 0.0f;
        btnRects.fill({});
    }

    void reset() noexcept {
        activeInSession = false;
        hovered = FirstRunGuideHit::None;
        clearLayout();
    }
};

struct FirstRunGuideLabels {
    std::wstring groupSnap;
    std::wstring groupAfter;
    std::array<std::wstring, kFirstRunGuideButtonCount> buttons;
};

struct FirstRunGuideTextWidths {
    float groupSnapW = 54.0f;
    float groupAfterW = 66.0f;
    std::array<float, kFirstRunGuideButtonCount> buttonTextW{
        52.0f, 52.0f, 52.0f, 64.0f, 52.0f, 54.0f, 52.0f, 40.0f
    };
};

[[nodiscard]] inline FirstRunGuideLabels resolveFirstRunGuideLabels(bool preferZh) {
    struct BilingualPair {
        const wchar_t* zh;
        const wchar_t* en;
    };
    auto tr = [preferZh](const BilingualPair& p) -> std::wstring {
        const wchar_t* resolved = tools3000::core::UiI18n::trWCstrFor(preferZh, p.zh, p.en);
        return resolved ? std::wstring(resolved) : std::wstring(preferZh ? p.zh : p.en);
    };
    constexpr BilingualPair kGroupSnap{L"元素吸附", L"Element Snap"};
    constexpr BilingualPair kGroupAfter{L"框选松手后", L"After Select"};
    constexpr std::array<BilingualPair, kFirstRunGuideButtonCount> kBtns{{
        {L"标准区块", L"Standard"},
        {L"精细控件", L"Fine"},
        {L"截图标注", L"Annotate"},
        {L"截图并复制", L"Copy"},
        {L"屏幕贴图", L"Pin to Screen"},
        {L"直接 OCR", L"Direct OCR"},
        {L"直接翻译", L"Direct Translate"},
        {L"知道了", L"Got it"},
    }};
    FirstRunGuideLabels out{};
    out.groupSnap = tr(kGroupSnap);
    out.groupAfter = tr(kGroupAfter);
    for (std::size_t i = 0; i < kFirstRunGuideButtonCount; ++i) {
        out.buttons[i] = tr(kBtns[i]);
    }
    return out;
}

/// 纯门控：仅在普通 F1 截图首次触发（非录屏、非二次编辑、非长图、非历史回溯、非静默/直达快捷模式）
/// 且 MicroGuideState 仍处于待展示状态时显示。
[[nodiscard]] inline bool shouldShowCaptureFirstRunGuide(
    bool isScreenshotMode,
    bool isEditingPinned,
    bool isLongImageMode,
    bool historyMode,
    bool modelessPinEdit,
    const CaptureOptions& options,
    bool microGuideShouldShow) noexcept {
    if (!isScreenshotMode || !microGuideShouldShow) {
        return false;
    }
    if (isEditingPinned || isLongImageMode || historyMode || modelessPinEdit) {
        return false;
    }
    if (static_cast<bool>(options.onImageCaptured) ||
        options.hasInitialRegion ||
        options.autoApplyLastRegion ||
        options.suppressFirstRunGuide) {
        return false;
    }
    return true;
}

[[nodiscard]] inline bool isPointInGuideRectF(const D2D1_RECT_F& r, float x, float y) noexcept {
    return r.right > r.left && r.bottom > r.top &&
           x >= r.left && x <= r.right && y >= r.top && y <= r.bottom;
}

/// 纯算法布局计算：优先在主屏/光标所在屏顶部中央单行展开，空间紧凑时自动切换两行排布，
/// 保证全部 8 个交互按钮热区零重叠、零溢出、高 DPI 像素对齐。
inline void computeFirstRunGuideLayout(
    const D2D1_RECT_F& hostRect,
    float dpiScale,
    const FirstRunGuideTextWidths& widths,
    CaptureFirstRunGuideState& out) noexcept {
    out.clearLayout();
    const float hostW = hostRect.right - hostRect.left;
    const float hostH = hostRect.bottom - hostRect.top;
    if (hostW <= 80.0f || hostH <= 60.0f) {
        return;
    }

    const float s = std::clamp(dpiScale > 0.0f ? dpiScale : 1.0f, 1.0f, 5.0f);
    const float padX = std::round(12.0f * s);
    const float padY = std::round(6.0f * s);
    const float btnPadX = std::round(9.0f * s);
    const float btnH = std::round(26.0f * s);
    const float btnGap = std::round(4.0f * s);
    const float lblGap = std::round(7.0f * s);
    const float groupGap = std::round(14.0f * s);
    const float rowGap = std::round(6.0f * s);
    const float topMargin = std::round(16.0f * s);
    const float sideMargin = std::round(12.0f * s);

    std::array<float, kFirstRunGuideButtonCount> btnW{};
    for (std::size_t i = 0; i < kFirstRunGuideButtonCount; ++i) {
        const float minW = (i == 7) ? (48.0f * s) : (56.0f * s);
        btnW[i] = std::ceil((std::max)(minW, widths.buttonTextW[i] + btnPadX * 2.0f));
    }
    const float lbl1W = std::ceil((std::max)(36.0f * s, widths.groupSnapW));
    const float lbl2W = std::ceil((std::max)(44.0f * s, widths.groupAfterW));

    const float group1W = lbl1W + lblGap + btnW[0] + btnGap + btnW[1];
    const float group2W = lbl2W + lblGap + btnW[2] + btnGap + btnW[3] + btnGap + btnW[4] + btnGap + btnW[5] + btnGap + btnW[6];
    const float dismissW = btnW[7];

    const float singleRowW = padX * 2.0f + group1W + groupGap + group2W + groupGap + dismissW;
    const float maxAllowedW = (std::max)(260.0f * s, hostW - sideMargin * 2.0f);

    if (singleRowW <= maxAllowedW) {
        out.twoRowLayout = false;
        const float panelW = singleRowW;
        const float panelH = padY * 2.0f + btnH;
        const float left = std::round(std::clamp(
            hostRect.left + (hostW - panelW) * 0.5f,
            hostRect.left + sideMargin,
            (std::max)(hostRect.left + sideMargin, hostRect.right - panelW - sideMargin)));
        const float top = std::round(hostRect.top + topMargin);
        out.panelRect = D2D1::RectF(left, top, left + panelW, top + panelH);

        const float y0 = top + padY;
        const float y1 = y0 + btnH;
        float x = left + padX;

        out.group1LabelRect = D2D1::RectF(x, y0, x + lbl1W, y1);
        x += lbl1W + lblGap;
        out.btnRects[0] = D2D1::RectF(x, y0, x + btnW[0], y1);
        x += btnW[0] + btnGap;
        out.btnRects[1] = D2D1::RectF(x, y0, x + btnW[1], y1);
        x += btnW[1];

        out.dividerX = std::round(x + groupGap * 0.5f);
        out.dividerTop = y0 + 4.0f * s;
        out.dividerBottom = y1 - 4.0f * s;
        x += groupGap;

        out.group2LabelRect = D2D1::RectF(x, y0, x + lbl2W, y1);
        x += lbl2W + lblGap;
        for (std::size_t i = 2; i <= 6; ++i) {
            out.btnRects[i] = D2D1::RectF(x, y0, x + btnW[i], y1);
            x += btnW[i] + btnGap;
        }
        x = x - btnGap + groupGap;
        out.btnRects[7] = D2D1::RectF(x, y0, x + btnW[7], y1);
    } else {
        out.twoRowLayout = true;
        const float row1ContentW = group1W + groupGap + dismissW;
        const float row2ContentW = group2W;
        const float innerW = (std::max)(row1ContentW, row2ContentW);
        const float panelW = (std::min)(maxAllowedW, padX * 2.0f + innerW);
        const float panelH = padY * 2.0f + btnH * 2.0f + rowGap;
        const float left = std::round(std::clamp(
            hostRect.left + (hostW - panelW) * 0.5f,
            hostRect.left + sideMargin,
            (std::max)(hostRect.left + sideMargin, hostRect.right - panelW - sideMargin)));
        const float top = std::round(hostRect.top + topMargin);
        out.panelRect = D2D1::RectF(left, top, left + panelW, top + panelH);
        const float availInnerW = (std::max)(1.0f, panelW - padX * 2.0f);

        // 第 1 行：元素吸附 + 右侧「知道了」
        const float r1y0 = top + padY;
        const float r1y1 = r1y0 + btnH;
        const float r1Scale = (row1ContentW > availInnerW && row1ContentW > 0.0f)
            ? (availInnerW / row1ContentW) : 1.0f;
        const float r1LblW = std::floor(lbl1W * r1Scale);
        const float r1LblGap = std::floor(lblGap * r1Scale);
        const float r1BtnGap = (std::max)(1.0f, std::floor(btnGap * r1Scale));
        const float r1Btn0W = std::floor(btnW[0] * r1Scale);
        const float r1Btn1W = std::floor(btnW[1] * r1Scale);
        const float r1DismissW = std::floor(dismissW * r1Scale);

        float x1 = left + padX;
        out.group1LabelRect = D2D1::RectF(x1, r1y0, x1 + r1LblW, r1y1);
        x1 += r1LblW + r1LblGap;
        out.btnRects[0] = D2D1::RectF(x1, r1y0, x1 + r1Btn0W, r1y1);
        x1 += r1Btn0W + r1BtnGap;
        out.btnRects[1] = D2D1::RectF(x1, r1y0, x1 + r1Btn1W, r1y1);
        const float dismissMaxRight = out.panelRect.right - padX;
        const float dismissLeft = (std::max)(x1 + r1Btn1W + r1BtnGap, dismissMaxRight - r1DismissW);
        out.btnRects[7] = D2D1::RectF(dismissLeft, r1y0, (std::min)(dismissMaxRight, dismissLeft + r1DismissW), r1y1);

        // 第 2 行：框选松手后 5 项动作（超窄屏自动等比防溢出）
        const float r2y0 = r1y1 + rowGap;
        const float r2y1 = r2y0 + btnH;
        const float r2Scale = (row2ContentW > availInnerW && row2ContentW > 0.0f)
            ? (availInnerW / row2ContentW) : 1.0f;
        const float r2LblW = std::floor(lbl2W * r2Scale);
        const float r2LblGap = std::floor(lblGap * r2Scale);
        const float r2BtnGap = (std::max)(1.0f, std::floor(btnGap * r2Scale));
        float x2 = left + padX;
        out.group2LabelRect = D2D1::RectF(x2, r2y0, x2 + r2LblW, r2y1);
        x2 += r2LblW + r2LblGap;
        for (std::size_t i = 2; i <= 6; ++i) {
            const float w = (r2Scale < 1.0f) ? std::floor(btnW[i] * r2Scale) : btnW[i];
            const float rightEdge = (std::min)(out.panelRect.right - padX, x2 + w);
            out.btnRects[i] = D2D1::RectF(x2, r2y0, rightEdge, r2y1);
            x2 = rightEdge + r2BtnGap;
        }
    }
}

[[nodiscard]] inline FirstRunGuideHit hitTestFirstRunGuide(
    const CaptureFirstRunGuideState& st,
    float x,
    float y) noexcept {
    if (!st.activeInSession || !isPointInGuideRectF(st.panelRect, x, y)) {
        return FirstRunGuideHit::None;
    }
    for (std::size_t i = 0; i < kFirstRunGuideButtonCount; ++i) {
        if (isPointInGuideRectF(st.btnRects[i], x, y)) {
            return static_cast<FirstRunGuideHit>(static_cast<int>(i));
        }
    }
    return FirstRunGuideHit::PanelBody;
}

/// 点击胶囊按钮后需要执行的状态写盘与实时同步结果
struct FirstRunGuideClickOutcome {
    bool consumed = false;
    bool granularityChanged = false;
    bool afterActionChanged = false;
    bool dismissed = false;
    std::string newGranularity;
    std::string newAfterAction;
    std::wstring toastMessage;
};

[[nodiscard]] inline FirstRunGuideClickOutcome applyFirstRunGuideClick(
    FirstRunGuideHit hit,
    CaptureOptions& options,
    CaptureFirstRunGuideState& guideState,
    bool preferZh) {
    FirstRunGuideClickOutcome out{};
    if (hit == FirstRunGuideHit::None) {
        return out;
    }
    out.consumed = true;
    auto tr = [preferZh](const wchar_t* zh, const wchar_t* en) -> std::wstring {
        const wchar_t* resolved = tools3000::core::UiI18n::trWCstrFor(preferZh, zh, en);
        return resolved ? std::wstring(resolved) : std::wstring(preferZh ? zh : en);
    };

    switch (hit) {
        case FirstRunGuideHit::GranularityStandard:
            options.elementDetectGranularity = "standard";
            out.granularityChanged = true;
            out.newGranularity = "standard";
            out.toastMessage = tr(L"元素吸附已切换：标准区块（滚轮可下钻小控件）", L"Element Snap: Standard Block (scroll to drill down)");
            break;
        case FirstRunGuideHit::GranularityFine:
            options.elementDetectGranularity = "fine";
            out.granularityChanged = true;
            out.newGranularity = "fine";
            out.toastMessage = tr(L"元素吸附已切换：精细控件", L"Element Snap: Fine Control");
            break;
        case FirstRunGuideHit::AfterToolbar:
            options.afterSelectionAction = "toolbar";
            out.afterActionChanged = true;
            out.newAfterAction = "toolbar";
            out.toastMessage = tr(L"框选松手后：进入截图标注", L"After Select: Annotate");
            break;
        case FirstRunGuideHit::AfterCopy:
            options.afterSelectionAction = "copy";
            out.afterActionChanged = true;
            out.newAfterAction = "copy";
            out.toastMessage = tr(L"框选松手后：截图并复制", L"After Select: Copy");
            break;
        case FirstRunGuideHit::AfterPin:
            options.afterSelectionAction = "pin";
            out.afterActionChanged = true;
            out.newAfterAction = "pin";
            out.toastMessage = tr(L"框选松手后：屏幕贴图", L"After Select: Pin to Screen");
            break;
        case FirstRunGuideHit::AfterOcr:
            options.afterSelectionAction = "ocr";
            out.afterActionChanged = true;
            out.newAfterAction = "ocr";
            out.toastMessage = tr(L"框选松手后：直接 OCR", L"After Select: Direct OCR");
            break;
        case FirstRunGuideHit::AfterTranslate:
            options.afterSelectionAction = "translate";
            out.afterActionChanged = true;
            out.newAfterAction = "translate";
            out.toastMessage = tr(L"框选松手后：直接翻译", L"After Select: Direct Translate");
            break;
        case FirstRunGuideHit::Dismiss:
            guideState.activeInSession = false;
            guideState.hovered = FirstRunGuideHit::None;
            guideState.clearLayout();
            out.dismissed = true;
            break;
        case FirstRunGuideHit::PanelBody:
        default:
            break;
    }
    return out;
}

/// #489 纯数学 WCAG 2.1 相对亮度与对比度计算（防任何浅色/纯白强调色导致「白底白字」隐身）
struct FirstRunGuideActiveColors {
    D2D1_COLOR_F fill{};
    D2D1_COLOR_F text{};
};

[[nodiscard]] inline float srgbChannelToLinear(float c) noexcept {
    const float v = std::clamp(c, 0.0f, 1.0f);
    return (v <= 0.03928f) ? (v / 12.92f) : std::pow((v + 0.055f) / 1.055f, 2.4f);
}

[[nodiscard]] inline float computeWcagRelativeLuminance(const D2D1_COLOR_F& c) noexcept {
    return 0.2126f * srgbChannelToLinear(c.r)
         + 0.7152f * srgbChannelToLinear(c.g)
         + 0.0722f * srgbChannelToLinear(c.b);
}

[[nodiscard]] inline float computeWcagContrastRatio(const D2D1_COLOR_F& a, const D2D1_COLOR_F& b) noexcept {
    const float la = computeWcagRelativeLuminance(a);
    const float lb = computeWcagRelativeLuminance(b);
    const float hi = (std::max)(la, lb);
    const float lo = (std::min)(la, lb);
    return (hi + 0.05f) / (lo + 0.05f);
}

/// 解析顶部微引导胶囊激活态按钮的安全填充色与高对比度前景色：
///   1. 若传入强调色缺失、接近纯白/纯灰低饱和度导致在浅色胶囊底板上失去区分度，回退至深海蓝主题色；
///   2. 按 WCAG 2.1 对比度在纯白与深墨色间自动择优，保障浅黄/薄荷/极光青等亮强调色同样清晰锐利。
[[nodiscard]] inline FirstRunGuideActiveColors resolveFirstRunGuideActiveButtonColors(
    bool isDark,
    D2D1_COLOR_F rawAccent) noexcept {
    const D2D1_COLOR_F kFallbackAccent = D2D1::ColorF(0.231f, 0.510f, 0.965f, 0.96f);
    const D2D1_COLOR_F kLightText = D2D1::ColorF(1.0f, 1.0f, 1.0f, 0.99f);
    const D2D1_COLOR_F kDarkText  = D2D1::ColorF(0.06f, 0.09f, 0.16f, 0.98f);

    D2D1_COLOR_F fill = rawAccent;
    const float maxCh = (std::max)({fill.r, fill.g, fill.b});
    const float minCh = (std::min)({fill.r, fill.g, fill.b});
    const float chroma = maxCh - minCh;
    const float lum = computeWcagRelativeLuminance(fill);

    const bool invalidAlpha = (fill.a <= 0.05f);
    const bool invisibleOnLightPanel = (!isDark && lum > 0.85f && chroma < 0.10f);
    const bool invisibleOnDarkPanel  = (isDark && lum < 0.04f && chroma < 0.06f);
    if (invalidAlpha || invisibleOnLightPanel || invisibleOnDarkPanel) {
        fill = kFallbackAccent;
    }
    fill.a = 0.94f;

    const float fillLum = computeWcagRelativeLuminance(fill);
    // 遵循现代 Fluent / Material 强调色按钮排版准则：饱和度正常的深中色品牌强调色（含默认 #3B82F6 深海蓝、
    // 薄荷绿、经典魅紫、暮霞珊瑚）使用锐利纯白字；高亮度浅色自定义强调色（相对亮度 > 0.48，如亮黄/极浅青）
    // 自动切换深墨文字，彻底消灭任何主题下的「浅底白字」隐身。
    const D2D1_COLOR_F text = (fillLum <= 0.48f) ? kLightText : kDarkText;
    return FirstRunGuideActiveColors{fill, text};
}

/// Direct2D 渲染顶部中央微晶毛玻璃引导胶囊（纯矢量零 Emoji，自适应深浅主题与动态强调色）
inline void drawCaptureFirstRunGuideD2D(
    ID2D1RenderTarget* rt,
    IDWriteTextFormat* textFormat,
    const std::function<float(const std::wstring&)>& measureTextWidth,
    const D2D1_RECT_F& hostRect,
    float dpiScale,
    bool isDark,
    D2D1_COLOR_F accentColor,
    const CaptureOptions& options,
    CaptureFirstRunGuideState& state) {
    if (!state.activeInSession || !rt || !textFormat || !measureTextWidth) {
        state.clearLayout();
        return;
    }

    const bool zh = tools3000::core::isUiLanguageChinese();
    const FirstRunGuideLabels labels = resolveFirstRunGuideLabels(zh);
    FirstRunGuideTextWidths widths{};
    widths.groupSnapW = measureTextWidth(labels.groupSnap);
    widths.groupAfterW = measureTextWidth(labels.groupAfter);
    for (std::size_t i = 0; i < kFirstRunGuideButtonCount; ++i) {
        widths.buttonTextW[i] = measureTextWidth(labels.buttons[i]);
    }
    computeFirstRunGuideLayout(hostRect, dpiScale, widths, state);
    if (state.panelRect.right <= state.panelRect.left) {
        return;
    }

    const float s = std::clamp(dpiScale > 0.0f ? dpiScale : 1.0f, 1.0f, 5.0f);
    const float panelR = 11.0f * s;
    const float btnR = 7.0f * s;

    Microsoft::WRL::ComPtr<ID2D1SolidColorBrush> shadowBrush, bgBrush, borderBrush, dividerBrush;
    Microsoft::WRL::ComPtr<ID2D1SolidColorBrush> activeBg, hoverBg, dismissBg, labelBrush, textNorm, textActive;

    const FirstRunGuideActiveColors activeColors = resolveFirstRunGuideActiveButtonColors(isDark, accentColor);

    rt->CreateSolidColorBrush(D2D1::ColorF(0.02f, 0.04f, 0.09f, isDark ? 0.38f : 0.16f), shadowBrush.ReleaseAndGetAddressOf());
    rt->CreateSolidColorBrush(
        isDark ? D2D1::ColorF(0.09f, 0.11f, 0.16f, 0.92f) : D2D1::ColorF(0.99f, 0.99f, 1.0f, 0.95f),
        bgBrush.ReleaseAndGetAddressOf());
    rt->CreateSolidColorBrush(
        isDark ? D2D1::ColorF(1.0f, 1.0f, 1.0f, 0.15f) : D2D1::ColorF(0.06f, 0.09f, 0.16f, 0.13f),
        borderBrush.ReleaseAndGetAddressOf());
    rt->CreateSolidColorBrush(
        isDark ? D2D1::ColorF(1.0f, 1.0f, 1.0f, 0.14f) : D2D1::ColorF(0.06f, 0.09f, 0.16f, 0.12f),
        dividerBrush.ReleaseAndGetAddressOf());
    rt->CreateSolidColorBrush(activeColors.fill, activeBg.ReleaseAndGetAddressOf());
    rt->CreateSolidColorBrush(
        isDark ? D2D1::ColorF(1.0f, 1.0f, 1.0f, 0.11f) : D2D1::ColorF(0.06f, 0.09f, 0.16f, 0.07f),
        hoverBg.ReleaseAndGetAddressOf());
    rt->CreateSolidColorBrush(
        isDark ? D2D1::ColorF(1.0f, 1.0f, 1.0f, 0.08f) : D2D1::ColorF(0.06f, 0.09f, 0.16f, 0.05f),
        dismissBg.ReleaseAndGetAddressOf());
    rt->CreateSolidColorBrush(
        isDark ? D2D1::ColorF(0.68f, 0.74f, 0.84f, 0.92f) : D2D1::ColorF(0.35f, 0.41f, 0.51f, 0.92f),
        labelBrush.ReleaseAndGetAddressOf());
    rt->CreateSolidColorBrush(
        isDark ? D2D1::ColorF(0.91f, 0.94f, 0.98f, 0.96f) : D2D1::ColorF(0.09f, 0.13f, 0.21f, 0.96f),
        textNorm.ReleaseAndGetAddressOf());
    rt->CreateSolidColorBrush(activeColors.text, textActive.ReleaseAndGetAddressOf());

    if (shadowBrush) {
        D2D1_RECT_F sh = state.panelRect;
        sh.left -= 2.0f * s;
        sh.right += 2.0f * s;
        sh.top += 3.0f * s;
        sh.bottom += 6.0f * s;
        rt->FillRoundedRectangle(D2D1::RoundedRect(sh, panelR + 2.0f * s, panelR + 2.0f * s), shadowBrush.Get());
    }
    if (bgBrush) {
        rt->FillRoundedRectangle(D2D1::RoundedRect(state.panelRect, panelR, panelR), bgBrush.Get());
    }
    if (borderBrush) {
        rt->DrawRoundedRectangle(D2D1::RoundedRect(state.panelRect, panelR, panelR), borderBrush.Get(), 1.0f * s);
    }
    if (!state.twoRowLayout && dividerBrush && state.dividerX > state.panelRect.left) {
        rt->DrawLine(
            D2D1::Point2F(state.dividerX, state.dividerTop),
            D2D1::Point2F(state.dividerX, state.dividerBottom),
            dividerBrush.Get(), 1.0f * s);
    }

    const auto prevTextAlign = textFormat->GetTextAlignment();
    const auto prevParaAlign = textFormat->GetParagraphAlignment();
    const auto prevWrap = textFormat->GetWordWrapping();
    textFormat->SetParagraphAlignment(DWRITE_PARAGRAPH_ALIGNMENT_CENTER);
    textFormat->SetWordWrapping(DWRITE_WORD_WRAPPING_NO_WRAP);

    if (labelBrush) {
        textFormat->SetTextAlignment(DWRITE_TEXT_ALIGNMENT_LEADING);
        rt->DrawTextW(labels.groupSnap.c_str(), static_cast<UINT32>(labels.groupSnap.size()),
                      textFormat, state.group1LabelRect, labelBrush.Get(), D2D1_DRAW_TEXT_OPTIONS_CLIP);
        rt->DrawTextW(labels.groupAfter.c_str(), static_cast<UINT32>(labels.groupAfter.size()),
                      textFormat, state.group2LabelRect, labelBrush.Get(), D2D1_DRAW_TEXT_OPTIONS_CLIP);
    }

    const ElementDetectGranularity curGran = parseElementDetectGranularity(options.elementDetectGranularity);
    const std::string& curAfter = options.afterSelectionAction;
    const std::array<bool, kFirstRunGuideButtonCount> activeFlags{{
        curGran == ElementDetectGranularity::Standard,
        curGran == ElementDetectGranularity::Fine,
        curAfter == "toolbar" || (curAfter != "copy" && curAfter != "pin" && curAfter != "ocr" && curAfter != "translate"),
        curAfter == "copy",
        curAfter == "pin",
        curAfter == "ocr",
        curAfter == "translate",
        false,
    }};

    textFormat->SetTextAlignment(DWRITE_TEXT_ALIGNMENT_CENTER);
    for (std::size_t i = 0; i < kFirstRunGuideButtonCount; ++i) {
        const D2D1_RECT_F& r = state.btnRects[i];
        const bool active = activeFlags[i];
        const bool hovered = (static_cast<int>(state.hovered) == static_cast<int>(i));
        const bool isDismiss = (i == 7);

        if (active && activeBg) {
            rt->FillRoundedRectangle(D2D1::RoundedRect(r, btnR, btnR), activeBg.Get());
        } else if (hovered && hoverBg) {
            rt->FillRoundedRectangle(D2D1::RoundedRect(r, btnR, btnR), hoverBg.Get());
        } else if (isDismiss && dismissBg) {
            rt->FillRoundedRectangle(D2D1::RoundedRect(r, btnR, btnR), dismissBg.Get());
        }
        if (isDismiss && borderBrush) {
            rt->DrawRoundedRectangle(D2D1::RoundedRect(r, btnR, btnR), borderBrush.Get(), 1.0f * s);
        }

        ID2D1Brush* fg = active
            ? static_cast<ID2D1Brush*>(textActive.Get())
            : static_cast<ID2D1Brush*>(textNorm.Get());
        if (fg) {
            rt->DrawTextW(labels.buttons[i].c_str(), static_cast<UINT32>(labels.buttons[i].size()),
                          textFormat, r, fg, D2D1_DRAW_TEXT_OPTIONS_CLIP);
        }
    }

    textFormat->SetTextAlignment(prevTextAlign);
    textFormat->SetParagraphAlignment(prevParaAlign);
    textFormat->SetWordWrapping(prevWrap);
}

}  // namespace tools3000::capture

#endif  // TOOLS3000_CAPTURE_CAPTUREFIRSTRUNGUIDE_H

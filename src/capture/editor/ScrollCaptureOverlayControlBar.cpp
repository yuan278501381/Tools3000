// ─────────────────────────────────────────────────────────────────────────────
// ScrollCaptureOverlayControlBar.cpp — 世界级紧凑纯图标悬浮控制栏、玻璃 Popover 与 Tooltip
//
// 布局从左至右 (~448px × 40px @ 1.0x, 0 Emoji, 纯 Direct2D 矢量):
//   [Grip] [Dot 1495 x 1264 tabular] | [Dir] [AutoScroll] | [Annotate] [OCR] [Pin] [Save] [Cancel] [Confirm] [More]
//   所有快捷键均收纳于悬停玻璃 Tooltip 与最右侧 ··· 菜单，彻底消除表面冗余键帽胶囊与双行大文案。
// ─────────────────────────────────────────────────────────────────────────────

#include "capture/editor/ScrollCaptureOverlay.h"
#include "capture/core/FloatingGlassBar.h"
#include "core/utils/DpiUtils.h"
#include "core/utils/WinUtils.h"

#include <dwmapi.h>
#include <windowsx.h>
#include <algorithm>
#include <cmath>

namespace tools3000::capture {

namespace {

constexpr const wchar_t* kPopoverClassName = L"Tools3000_ScrollPopover";
constexpr const wchar_t* kTooltipClassName = L"Tools3000_ScrollTooltip";
constexpr UINT kMsgDismissPopover          = WM_APP + 0x51;
constexpr UINT kMsgQueryButtonCenter       = WM_APP + 0x52;

bool rectOverlapsCtrl(const RECT& a, const RECT& b, int pad = 0) noexcept {
    return (a.left - pad < b.right) && (a.right + pad > b.left) &&
           (a.top - pad < b.bottom) && (a.bottom + pad > b.top);
}

std::wstring formatShortcutSuffix(const std::wstring& key) {
    return key.empty() ? std::wstring{} : (L" (" + key + L")");
}

std::wstring shortDirectionLabel(ScrollMode mode, bool isZh) {
    if (mode == ScrollMode::Horizontal) {
        return tools3000::core::trWCstrFor(isZh, L"横向", L"Horiz");
    }
    if (mode == ScrollMode::FreePan) {
        return tools3000::core::trWCstrFor(isZh, L"全向", L"Omni");
    }
    return tools3000::core::trWCstrFor(isZh, L"纵向", L"Vert");
}

// 绘制方向图标：1=纵向(↕), 2=横向(↔), 3=全向(四向十字箭头)
void drawDirectionVectorIcon(ID2D1RenderTarget* rt, ID2D1StrokeStyle* roundStroke,
                             int dirKind, const D2D1_RECT_F& box, ID2D1Brush* brush, float s) {
    const float cx = (box.left + box.right) * 0.5f;
    const float cy = (box.top + box.bottom) * 0.5f;
    const float r = (std::min)(box.right - box.left, box.bottom - box.top) * 0.42f;
    const float sw = (std::max)(1.35f, 1.45f * s);
    const float head = r * 0.42f;

    if (dirKind == 1) { // Vertical ↕
        rt->DrawLine({cx, cy - r}, {cx, cy + r}, brush, sw, roundStroke);
        rt->DrawLine({cx - head, cy - r + head}, {cx, cy - r}, brush, sw, roundStroke);
        rt->DrawLine({cx + head, cy - r + head}, {cx, cy - r}, brush, sw, roundStroke);
        rt->DrawLine({cx - head, cy + r - head}, {cx, cy + r}, brush, sw, roundStroke);
        rt->DrawLine({cx + head, cy + r - head}, {cx, cy + r}, brush, sw, roundStroke);
    } else if (dirKind == 2) { // Horizontal ↔
        rt->DrawLine({cx - r, cy}, {cx + r, cy}, brush, sw, roundStroke);
        rt->DrawLine({cx - r + head, cy - head}, {cx - r, cy}, brush, sw, roundStroke);
        rt->DrawLine({cx - r + head, cy + head}, {cx - r, cy}, brush, sw, roundStroke);
        rt->DrawLine({cx + r - head, cy - head}, {cx + r, cy}, brush, sw, roundStroke);
        rt->DrawLine({cx + r - head, cy + head}, {cx + r, cy}, brush, sw, roundStroke);
    } else { // Omni 4-way
        const float h4 = r * 0.34f;
        rt->DrawLine({cx, cy - r}, {cx, cy + r}, brush, sw, roundStroke);
        rt->DrawLine({cx - r, cy}, {cx + r, cy}, brush, sw, roundStroke);
        rt->DrawLine({cx - h4, cy - r + h4}, {cx, cy - r}, brush, sw, roundStroke);
        rt->DrawLine({cx + h4, cy - r + h4}, {cx, cy - r}, brush, sw, roundStroke);
        rt->DrawLine({cx - h4, cy + r - h4}, {cx, cy + r}, brush, sw, roundStroke);
        rt->DrawLine({cx + h4, cy + r - h4}, {cx, cy + r}, brush, sw, roundStroke);
        rt->DrawLine({cx - r + h4, cy - h4}, {cx - r, cy}, brush, sw, roundStroke);
        rt->DrawLine({cx - r + h4, cy + h4}, {cx - r, cy}, brush, sw, roundStroke);
        rt->DrawLine({cx + r - h4, cy - h4}, {cx + r, cy}, brush, sw, roundStroke);
        rt->DrawLine({cx + r - h4, cy + h4}, {cx + r, cy}, brush, sw, roundStroke);
    }
}

// 原创精工矢量图标：鼠标轮廓 + 滚轮刻度 + 方向箭头（纵向 ↓ / 横向 →；激活态叠加清晰暂停双竖线）
void drawAutoScrollMouseArrowIcon(ID2D1RenderTarget* rt, ID2D1StrokeStyle* roundStroke,
                                  ScrollMode mode, bool activeAutoScroll,
                                  const D2D1_RECT_F& box, ID2D1Brush* brush, float s) {
    const float cy = (box.top + box.bottom) * 0.5f;
    const float w = box.right - box.left;
    const float h = box.bottom - box.top;
    const float sw = (std::max)(1.3f, 1.4f * s);

    if (activeAutoScroll) {
        // 运行态：左侧精工鼠标胶囊 + 右侧鲜明双竖线暂停符号，让“点击即暂停”一目了然
        const float mw = w * 0.44f;
        const float mh = h * 0.78f;
        const D2D1_RECT_F mouseRc = D2D1::RectF(
            box.left + w * 0.04f, cy - mh * 0.5f,
            box.left + w * 0.04f + mw, cy + mh * 0.5f);
        rt->DrawRoundedRectangle(D2D1::RoundedRect(mouseRc, mw * 0.48f, mw * 0.48f), brush, sw);
        const float mx = (mouseRc.left + mouseRc.right) * 0.5f;
        rt->DrawLine({mx, mouseRc.top + mh * 0.22f}, {mx, mouseRc.top + mh * 0.44f}, brush, sw, roundStroke);

        const float px = box.right - w * 0.22f;
        const float barW = (std::max)(1.8f, 2.0f * s);
        const float barH = h * 0.54f;
        const float gap = 2.0f * s;
        rt->FillRoundedRectangle(D2D1::RoundedRect(
            {px - gap * 0.5f - barW, cy - barH * 0.5f, px - gap * 0.5f, cy + barH * 0.5f}, 0.9f * s, 0.9f * s), brush);
        rt->FillRoundedRectangle(D2D1::RoundedRect(
            {px + gap * 0.5f, cy - barH * 0.5f, px + gap * 0.5f + barW, cy + barH * 0.5f}, 0.9f * s, 0.9f * s), brush);
        return;
    }

    // 待机态：左侧精工圆角鼠标（带滚轮微刻度）+ 右侧方向箭头（纵向 ↓ / 横向 →）
    const float mw = w * 0.44f;
    const float mh = h * 0.78f;
    const D2D1_RECT_F mouseRc = D2D1::RectF(
        box.left + w * 0.04f, cy - mh * 0.5f,
        box.left + w * 0.04f + mw, cy + mh * 0.5f);
    rt->DrawRoundedRectangle(D2D1::RoundedRect(mouseRc, mw * 0.48f, mw * 0.48f), brush, sw);
    const float mx = (mouseRc.left + mouseRc.right) * 0.5f;
    rt->DrawLine({mx, mouseRc.top + mh * 0.22f}, {mx, mouseRc.top + mh * 0.44f}, brush, sw, roundStroke);

    if (mode == ScrollMode::Horizontal) {
        // 向右箭头 →
        const float ax0 = mouseRc.right + 2.4f * s;
        const float ax1 = box.right - 0.5f * s;
        const float wing = (std::min)(3.2f * s, (ax1 - ax0) * 0.48f);
        rt->DrawLine({ax0, cy}, {ax1, cy}, brush, sw, roundStroke);
        rt->DrawLine({ax1 - wing, cy - wing}, {ax1, cy}, brush, sw, roundStroke);
        rt->DrawLine({ax1 - wing, cy + wing}, {ax1, cy}, brush, sw, roundStroke);
    } else {
        // 向下箭头 ↓（纵向与全向置灰态统一保留稳定轮廓）
        const float ax = mouseRc.right + (box.right - mouseRc.right) * 0.56f;
        const float ay0 = cy - mh * 0.36f;
        const float ay1 = cy + mh * 0.38f;
        const float wing = 2.8f * s;
        rt->DrawLine({ax, ay0}, {ax, ay1}, brush, sw, roundStroke);
        rt->DrawLine({ax - wing, ay1 - wing}, {ax, ay1}, brush, sw, roundStroke);
        rt->DrawLine({ax + wing, ay1 - wing}, {ax, ay1}, brush, sw, roundStroke);
    }
}

// 绘制交付区纯矢量图标（0 Emoji）
void drawDeliveryVectorIcon(ID2D1RenderTarget* rt, ID2D1StrokeStyle* roundStroke,
                            int btnIndex, const D2D1_RECT_F& box, ID2D1Brush* brush, float s) {
    const float cx = (box.left + box.right) * 0.5f;
    const float cy = (box.top + box.bottom) * 0.5f;
    const float r = (std::min)(box.right - box.left, box.bottom - box.top) * 0.42f;
    const float sw = (std::max)(1.4f, 1.5f * s);

    switch (btnIndex) {
        case 2: { // Annotate: 斜向精工钢笔
            rt->DrawLine({cx - r * 0.78f, cy + r * 0.78f}, {cx + r * 0.58f, cy - r * 0.58f}, brush, sw, roundStroke);
            rt->DrawLine({cx + r * 0.24f, cy - r * 0.78f}, {cx + r * 0.78f, cy - r * 0.24f}, brush, sw, roundStroke);
            rt->DrawLine({cx - r * 0.78f, cy + r * 0.78f}, {cx - r * 0.22f, cy + r * 0.78f}, brush, sw, roundStroke);
            rt->DrawLine({cx - r * 0.78f, cy + r * 0.78f}, {cx - r * 0.78f, cy + r * 0.22f}, brush, sw, roundStroke);
            break;
        }
        case 3: { // OCR: 四角扫描框 + 居中文字行线
            const float b = r * 0.85f;
            const float c = r * 0.42f;
            // 四角括弧
            rt->DrawLine({cx - b, cy - b + c}, {cx - b, cy - b}, brush, sw, roundStroke);
            rt->DrawLine({cx - b, cy - b}, {cx - b + c, cy - b}, brush, sw, roundStroke);
            rt->DrawLine({cx + b - c, cy - b}, {cx + b, cy - b}, brush, sw, roundStroke);
            rt->DrawLine({cx + b, cy - b}, {cx + b, cy - b + c}, brush, sw, roundStroke);
            rt->DrawLine({cx - b, cy + b - c}, {cx - b, cy + b}, brush, sw, roundStroke);
            rt->DrawLine({cx - b, cy + b}, {cx - b + c, cy + b}, brush, sw, roundStroke);
            rt->DrawLine({cx + b - c, cy + b}, {cx + b, cy + b}, brush, sw, roundStroke);
            rt->DrawLine({cx + b, cy + b}, {cx + b, cy + b - c}, brush, sw, roundStroke);
            // 内部文字扫描线
            rt->DrawLine({cx - r * 0.42f, cy - r * 0.26f}, {cx + r * 0.42f, cy - r * 0.26f}, brush, sw * 0.92f, roundStroke);
            rt->DrawLine({cx - r * 0.42f, cy + r * 0.04f}, {cx + r * 0.42f, cy + r * 0.04f}, brush, sw * 0.92f, roundStroke);
            rt->DrawLine({cx - r * 0.42f, cy + r * 0.34f}, {cx + r * 0.16f, cy + r * 0.34f}, brush, sw * 0.92f, roundStroke);
            break;
        }
        case 4: { // Pin: 图钉
            rt->DrawLine({cx - r * 0.62f, cy - r * 0.72f}, {cx + r * 0.62f, cy - r * 0.72f}, brush, sw, roundStroke);
            rt->DrawLine({cx - r * 0.40f, cy - r * 0.72f}, {cx - r * 0.56f, cy + r * 0.12f}, brush, sw, roundStroke);
            rt->DrawLine({cx + r * 0.40f, cy - r * 0.72f}, {cx + r * 0.56f, cy + r * 0.12f}, brush, sw, roundStroke);
            rt->DrawLine({cx - r * 0.78f, cy + r * 0.12f}, {cx + r * 0.78f, cy + r * 0.12f}, brush, sw, roundStroke);
            rt->DrawLine({cx, cy + r * 0.12f}, {cx, cy + r * 0.90f}, brush, sw, roundStroke);
            break;
        }
        case 5: { // SaveAs: 下载托盘
            rt->DrawLine({cx, cy - r * 0.80f}, {cx, cy + r * 0.28f}, brush, sw, roundStroke);
            rt->DrawLine({cx - r * 0.46f, cy - r * 0.14f}, {cx, cy + r * 0.32f}, brush, sw, roundStroke);
            rt->DrawLine({cx + r * 0.46f, cy - r * 0.14f}, {cx, cy + r * 0.32f}, brush, sw, roundStroke);
            rt->DrawLine({cx - r * 0.78f, cy + r * 0.50f}, {cx - r * 0.78f, cy + r * 0.80f}, brush, sw, roundStroke);
            rt->DrawLine({cx - r * 0.78f, cy + r * 0.80f}, {cx + r * 0.78f, cy + r * 0.80f}, brush, sw, roundStroke);
            rt->DrawLine({cx + r * 0.78f, cy + r * 0.50f}, {cx + r * 0.78f, cy + r * 0.80f}, brush, sw, roundStroke);
            break;
        }
        case 6: { // Cancel: 关闭 X
            const float d = r * 0.62f;
            rt->DrawLine({cx - d, cy - d}, {cx + d, cy + d}, brush, sw, roundStroke);
            rt->DrawLine({cx + d, cy - d}, {cx - d, cy + d}, brush, sw, roundStroke);
            break;
        }
        case 7: { // Confirm: 完成对勾
            rt->DrawLine({cx - r * 0.68f, cy + r * 0.04f}, {cx - r * 0.16f, cy + r * 0.58f}, brush, sw * 1.15f, roundStroke);
            rt->DrawLine({cx - r * 0.16f, cy + r * 0.58f}, {cx + r * 0.76f, cy - r * 0.54f}, brush, sw * 1.15f, roundStroke);
            break;
        }
        case 8: { // More ···
            for (int k = -1; k <= 1; ++k) {
                rt->FillEllipse(D2D1::Ellipse({cx + static_cast<float>(k) * 4.4f * s, cy}, 1.3f * s, 1.3f * s), brush);
            }
            break;
        }
        default:
            break;
    }
}

void drawChevronDown(ID2D1RenderTarget* rt, ID2D1StrokeStyle* roundStroke,
                     float cx, float cy, float size, ID2D1Brush* brush, float s) {
    const float sw = (std::max)(1.2f, 1.3f * s);
    const float halfW = size * 0.42f;
    const float halfH = size * 0.24f;
    rt->DrawLine({cx - halfW, cy - halfH}, {cx, cy + halfH}, brush, sw, roundStroke);
    rt->DrawLine({cx, cy + halfH}, {cx + halfW, cy - halfH}, brush, sw, roundStroke);
}

void drawSmallCheckmark(ID2D1RenderTarget* rt, ID2D1StrokeStyle* roundStroke,
                        float cx, float cy, float r, ID2D1Brush* brush, float s) {
    const float sw = (std::max)(1.4f, 1.55f * s);
    rt->DrawLine({cx - r * 0.65f, cy + r * 0.05f}, {cx - r * 0.15f, cy + r * 0.55f}, brush, sw, roundStroke);
    rt->DrawLine({cx - r * 0.15f, cy + r * 0.55f}, {cx + r * 0.70f, cy - r * 0.50f}, brush, sw, roundStroke);
}

void drawMiniPopoverUndoIcon(ID2D1RenderTarget* rt, ID2D1StrokeStyle* roundStroke,
                             const D2D1_RECT_F& box, ID2D1Brush* brush, float s) {
    const float cx = (box.left + box.right) * 0.5f;
    const float cy = (box.top + box.bottom) * 0.5f;
    const float r = (std::min)(box.right - box.left, box.bottom - box.top) * 0.34f;
    const float sw = (std::max)(1.25f, 1.35f * s);
    const D2D1_POINT_2F tip{cx - r * 0.95f, cy - r * 0.22f};
    rt->DrawLine(tip, {tip.x + r * 0.55f, tip.y - r * 0.52f}, brush, sw, roundStroke);
    rt->DrawLine(tip, {tip.x + r * 0.55f, tip.y + r * 0.48f}, brush, sw, roundStroke);
    rt->DrawLine(tip, {cx + r * 0.42f, tip.y}, brush, sw, roundStroke);
    rt->DrawLine({cx + r * 0.42f, tip.y}, {cx + r * 0.85f, cy + r * 0.28f}, brush, sw, roundStroke);
    rt->DrawLine({cx + r * 0.85f, cy + r * 0.28f}, {cx + r * 0.35f, cy + r * 0.78f}, brush, sw, roundStroke);
    rt->DrawLine({cx + r * 0.35f, cy + r * 0.78f}, {cx - r * 0.32f, cy + r * 0.78f}, brush, sw, roundStroke);
}

void drawMiniKeyboardIcon(ID2D1RenderTarget* rt, const D2D1_RECT_F& box, ID2D1Brush* brush, float s) {
    const float cx = (box.left + box.right) * 0.5f;
    const float cy = (box.top + box.bottom) * 0.5f;
    const float w = (box.right - box.left) * 0.78f;
    const float h = (box.bottom - box.top) * 0.54f;
    const float sw = (std::max)(1.2f, 1.3f * s);
    rt->DrawRoundedRectangle(D2D1::RoundedRect(
        {cx - w * 0.5f, cy - h * 0.5f, cx + w * 0.5f, cy + h * 0.5f}, 1.8f * s, 1.8f * s), brush, sw);
    rt->DrawLine({cx - w * 0.24f, cy + h * 0.16f}, {cx + w * 0.24f, cy + h * 0.16f}, brush, sw);
    for (int k = -1; k <= 1; ++k) {
        rt->FillEllipse(D2D1::Ellipse({cx + static_cast<float>(k) * w * 0.24f, cy - h * 0.14f}, 0.9f * s, 0.9f * s), brush);
    }
}

}  // namespace

ScrollControlBarLayoutSnapshot ScrollCaptureOverlay::buildControlBarLayout(
    float dpiScale,
    bool isChinese,
    bool isPausedOrHold,
    int workWidth,
    IDWriteFactory* externalFactory,
    IDWriteTextFormat* externalStatusFmt,
    IDWriteTextFormat* externalMetricsFmt,
    IDWriteTextFormat* externalBtnLabelFmt,
    IDWriteTextFormat* /*externalKeycapFmt*/,
    const std::wstring& /*liveStatusText*/,
    const std::wstring& liveMetricsText,
    ScrollMode mode) {
    const float s = (dpiScale > 0.0f) ? dpiScale : 1.0f;

    Microsoft::WRL::ComPtr<IDWriteFactory> localFactory;
    IDWriteFactory* dw = externalFactory;
    if (!dw) {
        if (SUCCEEDED(DWriteCreateFactory(
                DWRITE_FACTORY_TYPE_SHARED, __uuidof(IDWriteFactory),
                reinterpret_cast<IUnknown**>(localFactory.GetAddressOf())))) {
            dw = localFactory.Get();
        }
    }

    Microsoft::WRL::ComPtr<IDWriteTextFormat> localMetricsFmt;
    Microsoft::WRL::ComPtr<IDWriteTextFormat> localBtnLabelFmt;
    const wchar_t* uiFont = tools3000::core::resolveInstalledUiFontFamily(dw);
    const wchar_t* localeName = tools3000::core::resolveInstalledUiLocaleNameW();

    auto ensureFmt = [&](IDWriteTextFormat* ext, Microsoft::WRL::ComPtr<IDWriteTextFormat>& slot,
                         float px) -> IDWriteTextFormat* {
        if (ext) return ext;
        if (dw && SUCCEEDED(dw->CreateTextFormat(
                uiFont, nullptr, DWRITE_FONT_WEIGHT_SEMI_BOLD, DWRITE_FONT_STYLE_NORMAL,
                DWRITE_FONT_STRETCH_NORMAL, px, localeName, slot.GetAddressOf())) && slot) {
            slot->SetWordWrapping(DWRITE_WORD_WRAPPING_NO_WRAP);
            tools3000::core::applyUiReadingDirection(slot.Get());
            return slot.Get();
        }
        return nullptr;
    };

    IDWriteTextFormat* metricsFmt = ensureFmt(externalMetricsFmt ? externalMetricsFmt : externalStatusFmt, localMetricsFmt, (std::max)(12.0f, 12.0f * s));
    IDWriteTextFormat* btnLabelFmt = ensureFmt(externalBtnLabelFmt, localBtnLabelFmt, (std::max)(12.0f, 12.2f * s));

    auto measureW = [&](const std::wstring& text, IDWriteTextFormat* fmt) -> float {
        if (text.empty()) return 0.0f;
        if (dw && fmt) {
            Microsoft::WRL::ComPtr<IDWriteTextLayout> layout;
            if (SUCCEEDED(dw->CreateTextLayout(
                    text.c_str(), static_cast<UINT32>(text.size()), fmt,
                    4096.0f * (std::max)(1.0f, s), 256.0f * (std::max)(1.0f, s), &layout)) && layout) {
                DWRITE_TEXT_METRICS tm{};
                if (SUCCEEDED(layout->GetMetrics(&tm))) {
                    return std::ceil(tm.widthIncludingTrailingWhitespace);
                }
            }
        }
        return static_cast<float>(text.size()) * 9.0f * s;
    };

    const int barH = static_cast<int>(std::lround(40.0f * s));
    const float padOuter = 6.0f * s;
    const float gripW = 10.0f * s;
    const float gripGap = 4.0f * s;
    const float dotR = 3.5f * s;
    const float dotGap = 5.0f * s;

    const std::wstring sampleMetrics = L"9999 \u00D7 9999";
    float metricsW = (std::max)(measureW(sampleMetrics, metricsFmt), measureW(liveMetricsText, metricsFmt));
    metricsW = std::clamp(metricsW + 2.0f * s, 68.0f * s, 102.0f * s);

    const std::wstring dirLabel = shortDirectionLabel(mode, isChinese);
    const float dirTextW = measureW(dirLabel, btnLabelFmt);
    float sepGap = 6.0f * s;
    float btnGap = 3.0f * s;
    float iconBtnW = 26.0f * s;
    float autoBtnW = 28.0f * s;
    float confirmBtnW = 32.0f * s;
    bool showDirLabel = true;
    int compactLevel = 0;

    auto computeWidth = [&](float& outDiv1, float& outDiv2, float& outDirW) -> int {
        const float statusLeft = padOuter + gripW + gripGap;
        const float statusRight = statusLeft + dotR * 2.0f + dotGap + metricsW;
        outDiv1 = statusRight + sepGap;
        outDirW = showDirLabel
            ? std::ceil(7.0f * s + 13.0f * s + 4.0f * s + dirTextW + 3.0f * s + 8.0f * s + 6.0f * s)
            : std::ceil(6.0f * s + 13.0f * s + 2.0f * s + 7.0f * s + 5.0f * s);
        const float midEnd = outDiv1 + 1.0f + sepGap + outDirW + btnGap + autoBtnW;
        outDiv2 = midEnd + sepGap;
        const float deliveryW = iconBtnW * 6.0f + confirmBtnW + btnGap * 6.0f;
        return static_cast<int>(std::ceil(outDiv2 + 1.0f + sepGap + deliveryW + padOuter));
    };

    float div1X = 0.0f, div2X = 0.0f, dirBtnW = 0.0f;
    int totalBarW = computeWidth(div1X, div2X, dirBtnW);

    if (workWidth > 0) {
        const int edge = static_cast<int>(std::lround(10.0f * s));
        const int maxBarWidth = (std::max)(static_cast<int>(std::lround(240.0f * s)), workWidth - edge * 2);
        if (totalBarW > maxBarWidth) {
            compactLevel = 1;
            showDirLabel = false;
            sepGap = 4.0f * s;
            btnGap = 2.0f * s;
            totalBarW = computeWidth(div1X, div2X, dirBtnW);
        }
        if (totalBarW > maxBarWidth) {
            compactLevel = 2;
            iconBtnW = 22.0f * s;
            autoBtnW = 24.0f * s;
            confirmBtnW = 26.0f * s;
            metricsW = (std::max)(48.0f * s, metricsW - static_cast<float>(totalBarW - maxBarWidth));
            totalBarW = computeWidth(div1X, div2X, dirBtnW);
        }
    }

    ScrollControlBarLayoutSnapshot snap{};
    snap.barWidth = totalBarW;
    snap.barHeight = barH;
    snap.dividerX = div1X;
    snap.divider2X = div2X;
    snap.compactLevel = compactLevel;

    const float btnTop = 6.0f * s;
    const float btnBot = static_cast<float>(barH) - 6.0f * s;
    snap.gripRect = D2D1::RectF(padOuter, btnTop, padOuter + gripW, btnBot);
    snap.statusRect = D2D1::RectF(padOuter + gripW + gripGap, btnTop, div1X - sepGap, btnBot);

    // [0] Direction Pill & [1] Auto-Scroll Toggle
    float curX = div1X + 1.0f + sepGap;
    snap.buttonRects[0] = D2D1::RectF(curX, btnTop, curX + dirBtnW, btnBot);
    snap.labels[0] = showDirLabel ? dirLabel : L"";
    snap.labelMeasuredWidths[0] = showDirLabel ? dirTextW : 0.0f;
    curX += dirBtnW + btnGap;

    snap.buttonRects[1] = D2D1::RectF(curX, btnTop, curX + autoBtnW, btnBot);

    // [2..8] Pure-Icon Delivery Cluster
    curX = div2X + 1.0f + sepGap;
    const std::array<float, 7> delivWidths = {
        iconBtnW, iconBtnW, iconBtnW, iconBtnW, iconBtnW, confirmBtnW, iconBtnW
    };
    for (std::size_t i = 0; i < 7; ++i) {
        snap.buttonRects[2 + i] = D2D1::RectF(curX, btnTop, curX + delivWidths[i], btnBot);
        curX += delivWidths[i] + btnGap;
    }

    // 悬停玻璃 Tooltip 文案（动态跟随用户自定义快捷键，表面 0 键帽污染）
    const std::wstring pauseKey = bindings::label("long.pause", isChinese);
    const std::wstring pinKey = bindings::label("long.pin", isChinese);
    const std::wstring saveKey = bindings::label("long.save", isChinese);
    const std::wstring doneKey = bindings::label("long.done", isChinese);
    const bool activeAuto = !isPausedOrHold && mode != ScrollMode::FreePan;

    snap.tooltips[0] = tools3000::core::trWCstrFor(isChinese, L"切换滚动方向（纵向 / 横向 / 全向）", L"Switch direction (Vertical / Horizontal / Omni)");
    if (mode == ScrollMode::FreePan) {
        snap.tooltips[1] = tools3000::core::trWCstrFor(
            isChinese,
            L"全向模式请直接拖拽或滚轮自由平移，自动滚动适用于纵向 / 横向",
            L"Pan freely with drag or wheel in Omni mode; Auto-Scroll supports Vertical / Horizontal");
    } else if (activeAuto) {
        snap.tooltips[1] = std::wstring(tools3000::core::trWCstrFor(isChinese, L"暂停自动滚动", L"Pause auto-scroll")) +
                           formatShortcutSuffix(pauseKey);
    } else if (mode == ScrollMode::Horizontal) {
        snap.tooltips[1] = tools3000::core::trWCstrFor(
            isChinese, L"开启自动向右滚动（右键调速）", L"Start auto-scroll right (Right-click for speed)");
    } else {
        snap.tooltips[1] = tools3000::core::trWCstrFor(
            isChinese, L"开启自动向下滚动（右键调速）", L"Start auto-scroll down (Right-click for speed)");
    }
    snap.tooltips[2] = tools3000::core::trWCstrFor(isChinese, L"标注与精修", L"Annotate & Edit");
    snap.tooltips[3] = tools3000::core::trWCstrFor(isChinese, L"提取文本", L"Extract Text (OCR)");
    snap.tooltips[4] = std::wstring(tools3000::core::trWCstrFor(isChinese, L"屏幕贴图", L"Pin to Screen")) + formatShortcutSuffix(pinKey);
    snap.tooltips[5] = std::wstring(tools3000::core::trWCstrFor(isChinese, L"保存图片", L"Save Long Image")) + formatShortcutSuffix(saveKey);
    snap.tooltips[6] = std::wstring(tools3000::core::trWCstrFor(isChinese, L"取消", L"Cancel")) + L" (Esc)";
    snap.tooltips[7] = std::wstring(tools3000::core::trWCstrFor(isChinese, L"完成并复制", L"Done & Copy")) + formatShortcutSuffix(doneKey);
    snap.tooltips[8] = tools3000::core::trWCstrFor(isChinese, L"滚动速度与快捷键设置", L"Scroll speed & shortcuts");

    return snap;
}

ScrollControlBarLayoutSnapshot ScrollCaptureOverlay::computeControlBarLayoutForTest(
    float dpiScale, bool isChinese, bool isPaused, int workWidth, ScrollMode mode) {
    const float prevScale = m_dpiScale;
    const bool prevZh = m_isChinese;
    m_dpiScale = (dpiScale > 0.0f) ? dpiScale : 1.0f;
    m_isChinese = isChinese;
    createResources();

    const auto snap = buildControlBarLayout(
        m_dpiScale, m_isChinese, isPaused, workWidth,
        m_dwriteFactory.Get(), m_statusFormat.Get(), m_metricsFormat.Get(),
        m_btnLabelFormat.Get(), m_keycapFormat.Get(), L"", L"", mode);

    m_dpiScale = prevScale;
    m_isChinese = prevZh;
    if (m_hwnd || m_controlHwnd) {
        createResources();
    }
    return snap;
}

ScrollControlBarLayoutSnapshot ScrollCaptureOverlay::rebuildLayout(
    int workWidth, const std::wstring& metricsStr, bool isPausedOrHold, ScrollMode mode) {
    if (m_layoutCacheValid &&
        m_cachedLayoutWorkWidth == workWidth &&
        std::abs(m_cachedLayoutScale - m_dpiScale) <= 0.001f &&
        m_cachedLayoutChinese == m_isChinese &&
        m_cachedLayoutPausedOrHold == isPausedOrHold &&
        m_cachedLayoutMode == mode &&
        m_cachedLayoutMetrics == metricsStr) {
        return m_cachedLayoutSnap;
    }

    const auto snap = buildControlBarLayout(
        m_dpiScale, m_isChinese, isPausedOrHold, workWidth,
        m_dwriteFactory.Get(), m_statusFormat.Get(), m_metricsFormat.Get(),
        m_btnLabelFormat.Get(), m_keycapFormat.Get(), L"", metricsStr, mode);

    static constexpr std::array<ControlButtonId, ScrollControlBarLayoutSnapshot::kButtonCount> kButtonIds = {
        ControlButtonId::Direction,
        ControlButtonId::ToggleAutoScroll,
        ControlButtonId::Annotate,
        ControlButtonId::Ocr,
        ControlButtonId::Pin,
        ControlButtonId::SaveAs,
        ControlButtonId::Cancel,
        ControlButtonId::Confirm,
        ControlButtonId::Shortcuts
    };
    const float offX = static_cast<float>(controlShadowPadX());
    const float offY = static_cast<float>(controlShadowPadTop());
    for (std::size_t i = 0; i < kButtonIds.size(); ++i) {
        const auto& br = snap.buttonRects[i];
        m_buttonRects[i] = {
            kButtonIds[i],
            D2D1::RectF(br.left + offX, br.top + offY, br.right + offX, br.bottom + offY)
        };
    }
    m_cachedLayoutSnap = snap;
    m_cachedLayoutWorkWidth = workWidth;
    m_cachedLayoutScale = m_dpiScale;
    m_cachedLayoutChinese = m_isChinese;
    m_cachedLayoutPausedOrHold = isPausedOrHold;
    m_cachedLayoutMode = mode;
    m_cachedLayoutMetrics = metricsStr;
    m_layoutCacheValid = true;
    return snap;
}

void ScrollCaptureOverlay::updateControlPlacement(const RECT* thumbScreenRect) {
    if (!m_controlHwnd) return;
    if (m_pressedBtn != ControlButtonId::None || m_draggingControlBar) return;

    const int barW = m_desiredBarWidth > 0 ? m_desiredBarWidth : static_cast<int>(std::lround(448.0f * m_dpiScale));
    const int barH = m_desiredBarHeight > 0 ? m_desiredBarHeight : static_cast<int>(std::lround(40.0f * m_dpiScale));

    RECT chosen{};
    if (m_userDraggedControlBar) {
        const int vx = GetSystemMetrics(SM_XVIRTUALSCREEN);
        const int vy = GetSystemMetrics(SM_YVIRTUALSCREEN);
        const int vw = (std::max)(1, GetSystemMetrics(SM_CXVIRTUALSCREEN));
        const int vh = (std::max)(1, GetSystemMetrics(SM_CYVIRTUALSCREEN));
        const int x = std::clamp(static_cast<int>(m_customControlBarPos.x), vx + 4, (std::max)(vx + 4, vx + vw - barW - 4));
        const int y = std::clamp(static_cast<int>(m_customControlBarPos.y), vy + 4, (std::max)(vy + 4, vy + vh - barH - 4));
        chosen = RECT{x, y, x + barW, y + barH};
    } else {
        const POINT center{(m_captureRect.left + m_captureRect.right) / 2,
                           (m_captureRect.top + m_captureRect.bottom) / 2};
        const HMONITOR mon = MonitorFromPoint(center, MONITOR_DEFAULTTONEAREST);
        const RECT work = tools3000::core::dpi::workArea(mon);
        MONITORINFO mi{sizeof(MONITORINFO)};
        RECT monRect = work;
        if (mon && GetMonitorInfoW(mon, &mi)) monRect = mi.rcMonitor;

        const RECT virtRect{
            GetSystemMetrics(SM_XVIRTUALSCREEN),
            GetSystemMetrics(SM_YVIRTUALSCREEN),
            GetSystemMetrics(SM_XVIRTUALSCREEN) + GetSystemMetrics(SM_CXVIRTUALSCREEN),
            GetSystemMetrics(SM_YVIRTUALSCREEN) + GetSystemMetrics(SM_CYVIRTUALSCREEN)
        };

        const int gap = static_cast<int>(std::lround(12.0f * m_dpiScale));
        const int edge = static_cast<int>(std::lround(10.0f * m_dpiScale));
        const int tightEdge = static_cast<int>(std::lround(4.0f * m_dpiScale));

        auto clampToBounds = [&](const RECT& bounds, int inset, int x, int y) -> RECT {
            const int cx = std::clamp(x, static_cast<int>(bounds.left) + inset,
                                      (std::max)(static_cast<int>(bounds.left) + inset, static_cast<int>(bounds.right) - barW - inset));
            const int cy = std::clamp(y, static_cast<int>(bounds.top) + inset,
                                      (std::max)(static_cast<int>(bounds.top) + inset, static_cast<int>(bounds.bottom) - barH - inset));
            return RECT{cx, cy, cx + barW, cy + barH};
        };

        const int centerAlignedX = ((m_captureRect.left + m_captureRect.right) - barW) / 2;
        const std::array<RECT, 10> candidates = {
            clampToBounds(work, edge, centerAlignedX, m_captureRect.bottom + gap),
            clampToBounds(work, edge, m_captureRect.right - barW, m_captureRect.bottom + gap),
            clampToBounds(work, edge, centerAlignedX, m_captureRect.top - barH - gap),
            clampToBounds(work, edge, m_captureRect.right + gap, m_captureRect.bottom - barH),
            clampToBounds(work, edge, m_captureRect.left - barW - gap, m_captureRect.bottom - barH),
            clampToBounds(monRect, tightEdge, centerAlignedX, m_captureRect.bottom + tightEdge),
            clampToBounds(monRect, tightEdge, centerAlignedX, m_captureRect.top - barH - tightEdge),
            clampToBounds(virtRect, edge, m_captureRect.right + gap, m_captureRect.bottom - barH),
            clampToBounds(virtRect, edge, m_captureRect.left - barW - gap, m_captureRect.bottom - barH),
            clampToBounds(work, edge, work.right - barW - edge, work.bottom - barH - edge)
        };

        chosen = candidates.back();
        const int pad = static_cast<int>(std::lround(3.0f * m_dpiScale));
        for (const RECT& c : candidates) {
            const bool hitsCapture = rectOverlapsCtrl(c, m_captureRect, pad);
            const bool hitsThumb = (thumbScreenRect != nullptr) && rectOverlapsCtrl(c, *thumbScreenRect, pad);
            if (!hitsCapture && !hitsThumb) {
                chosen = c;
                break;
            }
        }
    }

    const RECT current = m_controlScreenRect.load();
    m_controlScreenRect.store(chosen);

    if (current.left != chosen.left || current.top != chosen.top ||
        current.right != chosen.right || current.bottom != chosen.bottom) {
        const int padX = controlShadowPadX();
        const int padTop = controlShadowPadTop();
        const int padBot = controlShadowPadBottom();
        const int winX = chosen.left - padX;
        const int winY = chosen.top - padTop;
        const int winW = (chosen.right - chosen.left) + padX * 2;
        const int winH = (chosen.bottom - chosen.top) + padTop + padBot;
        SetWindowPos(m_controlHwnd, HWND_TOPMOST, winX, winY, winW, winH,
                     SWP_NOACTIVATE | SWP_NOOWNERZORDER);
        m_controlBarDirty = true;
    }
}

void ScrollCaptureOverlay::renderControlBar(bool forceRedraw) {
    if (!m_controlHwnd) return;
    if (!m_controlRenderTarget && !createResources()) return;

    const float s = m_dpiScale;
    const auto state = ScrollCapture::instance().runtimeState();
    const auto mode = ScrollCapture::instance().mode();
    const bool isAutoScrolling = (state == ScrollRuntimeState::AutoScrolling && mode != ScrollMode::FreePan);
    const bool isPausedOrHold = !isAutoScrolling;

    const uint64_t nowBarTick = GetTickCount64();
    const uint64_t tooFastTick = ScrollCapture::instance().lastScrollTooFastTickMs();
    const bool isScrollTooFast =
        ScrollCapture::instance().isOverlapLost() ||
        (tooFastTick > 0 && nowBarTick >= tooFastTick && (nowBarTick - tooFastTick) < 1800);

    // 紧凑状态点色：绿(自动滚动脉动) / 琥珀(过快或触底驻留) / 蓝(手动就绪)
    D2D1_COLOR_F dotColor = D2D1::ColorF(0.22f, 0.74f, 0.97f, 1.0f);
    int pulseStep = 12;
    if (m_finishRequested) {
        dotColor = D2D1::ColorF(0.22f, 0.74f, 0.97f, 1.0f);
    } else if (isScrollTooFast || state == ScrollRuntimeState::HoldAtBottom) {
        dotColor = D2D1::ColorF(0.96f, 0.62f, 0.04f, 1.0f);
    } else if (isAutoScrolling) {
        const float pulse = 0.72f + 0.28f * std::sin(static_cast<float>(nowBarTick % 1200) / 1200.0f * 6.28318f);
        pulseStep = static_cast<int>(std::lround(pulse * 4.0f));
        dotColor = D2D1::ColorF(0.13f, 0.80f, 0.44f, 0.72f + 0.07f * static_cast<float>(pulseStep));
    }

    const SIZE dims = effectiveCroppedOutputDimensions();
    std::wstring metricsStr;
    if (dims.cx > 0 && dims.cy > 0) {
        metricsStr = std::to_wstring(dims.cx) + L" \u00D7 " + std::to_wstring(dims.cy);
    } else {
        const int capW = (std::max)(1, static_cast<int>(m_captureRect.right - m_captureRect.left));
        const int capH = (std::max)(1, static_cast<int>(m_captureRect.bottom - m_captureRect.top));
        metricsStr = std::to_wstring(capW) + L" \u00D7 " + std::to_wstring(capH);
    }

    const POINT capCenter{(m_captureRect.left + m_captureRect.right) / 2,
                          (m_captureRect.top + m_captureRect.bottom) / 2};
    const HMONITOR mon = MonitorFromPoint(capCenter, MONITOR_DEFAULTTONEAREST);
    const RECT work = tools3000::core::dpi::workArea(mon);
    const int workWidth = static_cast<int>(work.right - work.left);

    const auto snap = (m_pressedBtn != ControlButtonId::None && m_layoutCacheValid)
        ? m_cachedLayoutSnap
        : rebuildLayout(workWidth, metricsStr, isPausedOrHold, mode);

    if (m_pressedBtn == ControlButtonId::None && !m_draggingControlBar &&
        (m_desiredBarWidth != snap.barWidth || m_desiredBarHeight != snap.barHeight)) {
        m_desiredBarWidth = snap.barWidth;
        m_desiredBarHeight = snap.barHeight;
        updateControlPlacement(m_hasThumbRect ? &m_lastThumbScreenRect : nullptr);
        m_controlBarDirty = true;
    }

    if (!forceRedraw && !m_controlBarDirty &&
        m_lastRenderedState == state &&
        m_lastRenderedMode == mode &&
        m_lastRenderedWorkWidth == workWidth &&
        m_lastRenderedPulseStep == pulseStep &&
        m_lastRenderedHoveredBtn == m_hoveredBtn &&
        m_lastRenderedPressedBtn == m_pressedBtn &&
        m_lastRenderedHoveredGrip == m_hoveredGrip &&
        m_lastRenderedOverlapLost == isScrollTooFast &&
        m_lastRenderedPopoverKind == m_popoverKind &&
        m_lastRenderedMetrics == metricsStr) {
        return;
    }

    const int width = snap.barWidth;
    const int height = snap.barHeight;
    if (width <= 0 || height <= 0) return;

    const int padX = controlShadowPadX();
    const int padTop = controlShadowPadTop();
    const int padBot = controlShadowPadBottom();
    const int winW = width + padX * 2;
    const int winH = height + padTop + padBot;

    HDC hdcScreen = GetDC(nullptr);
    if (!hdcScreen) return;
    if (!ensureLayeredDib(hdcScreen, winW, winH, m_controlDibCache)) {
        ReleaseDC(nullptr, hdcScreen);
        return;
    }

    const RECT bindRc{0, 0, winW, winH};
    if (FAILED(m_controlRenderTarget->BindDC(m_controlDibCache.memDc, &bindRc))) {
        handleControlTargetDeviceLost();
        ReleaseDC(nullptr, hdcScreen);
        return;
    }

    const float w = static_cast<float>(width);
    const float h = static_cast<float>(height);
    const float padXF = static_cast<float>(padX);
    const float padTopF = static_cast<float>(padTop);
    const float radius = 12.0f * s;
    const auto pal = FloatingGlassBar::resolveThemePalette();
    const bool isDark = pal.isDark;

    const RECT panelScreen = m_controlScreenRect.load();
    const bool ctrlVisible = (IsWindowVisible(m_controlHwnd) != FALSE);
    RECT curCtrlWinRc{};
    if (ctrlVisible) {
        GetWindowRect(m_controlHwnd, &curCtrlWinRc);
    }
    (void)m_controlBackdropCache.ensureForScreenRect(
        m_controlRenderTarget.Get(),
        panelScreen,
        ctrlVisible,
        ctrlVisible ? &curCtrlWinRc : nullptr,
        m_draggingControlBar);

    m_controlRenderTarget->BeginDraw();
    m_controlRenderTarget->SetTransform(D2D1::Matrix3x2F::Identity());
    m_controlRenderTarget->Clear(D2D1::ColorF(0.0f, 0.0f, 0.0f, 0.0f));
    const D2D1_RECT_F panelRect = D2D1::RectF(padXF, padTopF, padXF + w, padTopF + h);
    {
        const auto backdropCtx = m_controlBackdropCache.makeContext(
            m_d2dFactory.Get(), D2D1::Point2F(padXF, padTopF), D2D1::SizeF(w, h));
        const FloatingGlassBar::ScopedGlassBackdrop backdropScope(
            backdropCtx.blurredBitmap ? &backdropCtx : nullptr);
        FloatingGlassBar::drawGlassPanel(
            m_controlRenderTarget.Get(), panelRect, radius, isDark, s);
    }
    m_controlRenderTarget->SetTransform(D2D1::Matrix3x2F::Translation(padXF, padTopF));

    if (m_ctrlTextPrimary) m_ctrlTextPrimary->SetColor(pal.textPrimary);
    if (m_ctrlTextSecondary) m_ctrlTextSecondary->SetColor(pal.textSecondary);
    if (m_ctrlTextOnPrimary) m_ctrlTextOnPrimary->SetColor(pal.onAccent);
    if (m_ctrlDangerIconBrush) m_ctrlDangerIconBrush->SetColor(pal.dangerText);
    if (m_ctrlIconDefault) m_ctrlIconDefault->SetColor(pal.iconDefault);
    if (m_ctrlIconHover) m_ctrlIconHover->SetColor(pal.iconHover);

    // 1. 左侧 6 点精工拖拽把手 (⋮⋮)
    {
        const float gx = (snap.gripRect.left + snap.gripRect.right) * 0.5f;
        const float gy = h * 0.5f;
        const float dx = 2.0f * s;
        const float dy = 4.2f * s;
        const float dr = 1.15f * s;
        if (m_ctrlDotBrush) {
            m_ctrlDotBrush->SetColor((m_hoveredGrip || m_draggingControlBar) ? pal.gripDotHover : pal.gripDotIdle);
            for (int rIdx = -1; rIdx <= 1; ++rIdx) {
                for (int cIdx = 0; cIdx < 2; ++cIdx) {
                    const float px = gx + (cIdx == 0 ? -dx : +dx);
                    const float py = gy + static_cast<float>(rIdx) * dy;
                    m_controlRenderTarget->FillEllipse(D2D1::Ellipse({px, py}, dr, dr), m_ctrlDotBrush.Get());
                }
            }
        }
    }

    // 2. 紧凑实时指示器 (● 1495 × 1264 等宽数字防抖)
    {
        const float dotR = 3.5f * s;
        const float dotCx = snap.statusRect.left + dotR;
        const float dotCy = h * 0.5f;
        if (m_ctrlDotBrush) {
            D2D1_COLOR_F aura = dotColor;
            aura.a *= 0.24f;
            m_ctrlDotBrush->SetColor(aura);
            m_controlRenderTarget->FillEllipse(D2D1::Ellipse({dotCx, dotCy}, dotR * 1.9f, dotR * 1.9f), m_ctrlDotBrush.Get());
            m_ctrlDotBrush->SetColor(dotColor);
            m_controlRenderTarget->FillEllipse(D2D1::Ellipse({dotCx, dotCy}, dotR, dotR), m_ctrlDotBrush.Get());
        }
        const float txtLeft = dotCx + dotR + 5.0f * s;
        const float txtMaxW = (std::max)(16.0f, snap.statusRect.right - txtLeft);
        if (m_dwriteFactory && m_metricsFormat && m_ctrlTextPrimary) {
            Microsoft::WRL::ComPtr<IDWriteTextLayout> layout;
            if (SUCCEEDED(m_dwriteFactory->CreateTextLayout(
                    metricsStr.c_str(), static_cast<UINT32>(metricsStr.size()),
                    m_metricsFormat.Get(), txtMaxW, h, &layout)) && layout) {
                if (m_tabularTypography) {
                    layout->SetTypography(m_tabularTypography.Get(), DWRITE_TEXT_RANGE{0, static_cast<UINT32>(metricsStr.size())});
                }
                m_controlRenderTarget->DrawTextLayout(
                    D2D1::Point2F(txtLeft, 0.0f), layout.Get(),
                    m_ctrlTextPrimary.Get(), D2D1_DRAW_TEXT_OPTIONS_CLIP);
            }
        }
    }

    // 分隔线 1 & 分隔线 2
    FloatingGlassBar::drawSeparator(m_controlRenderTarget.Get(), snap.dividerX, 9.0f * s, h - 9.0f * s, 1.0f, isDark);
    FloatingGlassBar::drawSeparator(m_controlRenderTarget.Get(), snap.divider2X, 9.0f * s, h - 9.0f * s, 1.0f, isDark);

    const float btnRadius = 7.5f * s;
    const float iconSize = 14.5f * s;

    // 3. 方向切换胶囊 [↕ 纵向 ⌄]
    {
        const D2D1_RECT_F& bRect = snap.buttonRects[0];
        const bool hovered = (m_hoveredBtn == ControlButtonId::Direction);
        const bool active = (m_popoverVisible && m_popoverKind == PopoverKind::Direction) ||
                            (m_pressedBtn == ControlButtonId::Direction);
        FloatingGlassBar::drawButtonPill(
            m_controlRenderTarget.Get(), bRect, btnRadius, hovered, active, false, false, 1.0f, isDark);
        ID2D1Brush* fg = active ? m_ctrlAccentBg.Get()
            : (hovered ? m_ctrlIconHover.Get() : m_ctrlTextPrimary.Get());
        const float midY = (bRect.top + bRect.bottom) * 0.5f;
        const float iconSz = 13.0f * s;
        const float padL = snap.labels[0].empty() ? (6.0f * s) : (7.0f * s);
        const D2D1_RECT_F iconBox = D2D1::RectF(
            bRect.left + padL, midY - iconSz * 0.5f, bRect.left + padL + iconSz, midY + iconSz * 0.5f);
        const int dirKind = (mode == ScrollMode::Horizontal) ? 2 : ((mode == ScrollMode::FreePan) ? 3 : 1);
        if (fg) {
            drawDirectionVectorIcon(m_controlRenderTarget.Get(), m_roundStrokeStyle.Get(), dirKind, iconBox, fg, s);
            float chevCx = bRect.right - 8.5f * s;
            if (!snap.labels[0].empty() && m_btnLabelFormat) {
                const float lblL = iconBox.right + 4.0f * s;
                const D2D1_RECT_F lblRc = D2D1::RectF(lblL, bRect.top, (std::max)(lblL + 8.0f, chevCx - 4.0f * s), bRect.bottom);
                m_controlRenderTarget->DrawTextW(
                    snap.labels[0].c_str(), static_cast<UINT32>(snap.labels[0].size()),
                    m_btnLabelFormat.Get(), lblRc, fg, D2D1_DRAW_TEXT_OPTIONS_CLIP);
            }
            drawChevronDown(m_controlRenderTarget.Get(), m_roundStrokeStyle.Get(),
                            chevCx, midY + 0.5f * s, 7.5f * s, fg, s);
        }
    }

    // 4. 独立自动滚动矢量开关 [AutoDown] / [AutoRight]（全向态原地柔和置灰，零宽度跳动）
    {
        const D2D1_RECT_F& bRect = snap.buttonRects[1];
        const bool disabled = (mode == ScrollMode::FreePan);
        const bool hovered = !disabled && (m_hoveredBtn == ControlButtonId::ToggleAutoScroll);
        const bool pressed = !disabled && (m_pressedBtn == ControlButtonId::ToggleAutoScroll);
        const bool active = !disabled && isAutoScrolling;
        if (!disabled) {
            FloatingGlassBar::drawButtonPill(
                m_controlRenderTarget.Get(), bRect, btnRadius, hovered || pressed, active, false, false, 1.0f, isDark);
        }
        ID2D1Brush* fg = disabled
            ? m_ctrlDisabledBrush.Get()
            : (active ? m_ctrlAccentBg.Get() : (hovered ? m_ctrlIconHover.Get() : m_ctrlIconDefault.Get()));
        const float midX = (bRect.left + bRect.right) * 0.5f;
        const float midY = (bRect.top + bRect.bottom) * 0.5f;
        const float mw = 17.5f * s;
        const float mh = 15.0f * s;
        const D2D1_RECT_F iconBox = D2D1::RectF(midX - mw * 0.5f, midY - mh * 0.5f, midX + mw * 0.5f, midY + mh * 0.5f);
        if (fg) {
            drawAutoScrollMouseArrowIcon(
                m_controlRenderTarget.Get(), m_roundStrokeStyle.Get(), mode, active, iconBox, fg, s);
        }
    }

    // 5. 右侧 7 枚纯图标交付集群：[Annotate] [OCR] [Pin] [Save] [Cancel] [Confirm] [More]
    static constexpr std::array<ControlButtonId, 7> kDelivIds = {
        ControlButtonId::Annotate,
        ControlButtonId::Ocr,
        ControlButtonId::Pin,
        ControlButtonId::SaveAs,
        ControlButtonId::Cancel,
        ControlButtonId::Confirm,
        ControlButtonId::Shortcuts
    };
    for (std::size_t i = 0; i < kDelivIds.size(); ++i) {
        const std::size_t slot = 2 + i;
        const ControlButtonId btnId = kDelivIds[i];
        const D2D1_RECT_F& bRect = snap.buttonRects[slot];
        const bool isPrimary = (btnId == ControlButtonId::Confirm);
        const bool isDanger = (btnId == ControlButtonId::Cancel);
        const bool hovered = (m_hoveredBtn == btnId);
        const bool pressed = (m_pressedBtn == btnId) ||
                             (btnId == ControlButtonId::Shortcuts && m_popoverVisible && m_popoverKind == PopoverKind::More);

        FloatingGlassBar::drawButtonPill(
            m_controlRenderTarget.Get(), bRect, btnRadius,
            hovered || pressed, pressed && !isPrimary && !isDanger,
            isDanger, isPrimary, 1.0f, isDark);

        ID2D1Brush* fg = isPrimary
            ? m_ctrlTextOnPrimary.Get()
            : ((isDanger && hovered) ? m_ctrlDangerIconBrush.Get()
                : ((hovered || pressed) ? m_ctrlIconHover.Get() : m_ctrlIconDefault.Get()));

        const float midX = (bRect.left + bRect.right) * 0.5f;
        const float midY = (bRect.top + bRect.bottom) * 0.5f;
        const D2D1_RECT_F iconBox = D2D1::RectF(
            midX - iconSize * 0.5f, midY - iconSize * 0.5f, midX + iconSize * 0.5f, midY + iconSize * 0.5f);
        if (fg) {
            drawDeliveryVectorIcon(m_controlRenderTarget.Get(), m_roundStrokeStyle.Get(),
                                   static_cast<int>(slot), iconBox, fg, s);
        }
    }

    m_controlRenderTarget->SetTransform(D2D1::Matrix3x2F::Identity());
    const HRESULT endHr = m_controlRenderTarget->EndDraw();
    if (endHr == D2DERR_RECREATE_TARGET || endHr == DXGI_ERROR_DEVICE_REMOVED || endHr == DXGI_ERROR_DEVICE_RESET) {
        handleControlTargetDeviceLost();
    } else if (SUCCEEDED(endHr)) {
        const RECT panelScreen = m_controlScreenRect.load();
        POINT ptDst{panelScreen.left - padX, panelScreen.top - padTop};
        SIZE sizeWnd{winW, winH};
        POINT ptSrc{0, 0};
        BLENDFUNCTION blend{AC_SRC_OVER, 0, 255, AC_SRC_ALPHA};
        UpdateLayeredWindow(m_controlHwnd, hdcScreen, &ptDst, &sizeWnd, m_controlDibCache.memDc, &ptSrc, 0, &blend, ULW_ALPHA);

        m_controlBarDirty = false;
        m_lastRenderedState = state;
        m_lastRenderedMode = mode;
        m_lastRenderedWorkWidth = workWidth;
        m_lastRenderedPulseStep = pulseStep;
        m_lastRenderedHoveredBtn = m_hoveredBtn;
        m_lastRenderedPressedBtn = m_pressedBtn;
        m_lastRenderedHoveredGrip = m_hoveredGrip;
        m_lastRenderedOverlapLost = isScrollTooFast;
        m_lastRenderedPopoverKind = m_popoverKind;
        m_lastRenderedMetrics = metricsStr;
    }
    ReleaseDC(nullptr, hdcScreen);
}

ScrollCaptureOverlay::ControlButtonId ScrollCaptureOverlay::hitTestControlButton(POINT clientPt, float padPx) const {
    const float x = static_cast<float>(clientPt.x);
    const float y = static_cast<float>(clientPt.y);
    for (const auto& item : m_buttonRects) {
        if (item.id != ControlButtonId::None &&
            x >= item.rect.left - padPx && x <= item.rect.right + padPx &&
            y >= item.rect.top - padPx && y <= item.rect.bottom + padPx) {
            return item.id;
        }
    }
    return ControlButtonId::None;
}

bool ScrollCaptureOverlay::isPointInGripOrDragBg(POINT clientPt) const noexcept {
    if (!m_layoutCacheValid) return false;
    const float x = static_cast<float>(clientPt.x - controlShadowPadX());
    const float y = static_cast<float>(clientPt.y - controlShadowPadTop());
    const float barW = static_cast<float>(m_cachedLayoutSnap.barWidth);
    const float barH = static_cast<float>(m_cachedLayoutSnap.barHeight);
    if (x < -2.0f || x > barW + 2.0f || y < -2.0f || y > barH + 2.0f) {
        return false;
    }
    const auto& gr = m_cachedLayoutSnap.gripRect;
    if (x >= gr.left - 4.0f && x <= gr.right + 4.0f && y >= 0.0f && y <= barH) {
        return true;
    }
    return hitTestControlButton(clientPt, 0.0f) == ControlButtonId::None;
}

bool ScrollCaptureOverlay::isPointInStatusIndicator(POINT clientPt) const noexcept {
    if (!m_layoutCacheValid) return false;
    const float x = static_cast<float>(clientPt.x - controlShadowPadX());
    const float y = static_cast<float>(clientPt.y - controlShadowPadTop());
    const auto& sr = m_cachedLayoutSnap.statusRect;
    return x >= sr.left && x <= sr.right && y >= sr.top && y <= sr.bottom;
}

void ScrollCaptureOverlay::executeControlAction(ControlButtonId id) {
    if (m_finishRequested && id != ControlButtonId::None) return;
    hideTooltip();
    switch (id) {
        case ControlButtonId::Direction: {
            if (m_popoverVisible && m_popoverKind == PopoverKind::Direction) {
                closePopover();
            } else {
                openPopover(PopoverKind::Direction, m_cachedLayoutSnap.buttonRects[0]);
            }
            break;
        }
        case ControlButtonId::ToggleAutoScroll: {
            if (ScrollCapture::instance().mode() == ScrollMode::FreePan) break;
            closePopover();
            ScrollCapture::instance().toggleAutoScroll();
            if (ScrollCapture::instance().isAutoScrolling()) {
                m_dockAutoFollowBottom = true;
            }
            syncPauseHotkeyWithRuntimeState();
            renderControlBar(true);
            m_dockDirty = true;
            renderDock(true);
            break;
        }
        case ControlButtonId::Annotate:
            closePopover();
            m_finishRequested = true;
            renderControlBar(true);
            ScrollCapture::instance().requestFinish(ScrollFinishAction::Annotate);
            break;
        case ControlButtonId::Ocr:
            closePopover();
            m_finishRequested = true;
            renderControlBar(true);
            ScrollCapture::instance().requestFinish(ScrollFinishAction::Ocr);
            break;
        case ControlButtonId::Pin:
            closePopover();
            m_finishRequested = true;
            renderControlBar(true);
            ScrollCapture::instance().requestFinish(ScrollFinishAction::Pin);
            break;
        case ControlButtonId::SaveAs:
            closePopover();
            m_finishRequested = true;
            renderControlBar(true);
            ScrollCapture::instance().requestFinish(ScrollFinishAction::SaveAs);
            break;
        case ControlButtonId::Cancel:
            closePopover();
            m_finishRequested = true;
            renderControlBar(true);
            ScrollCapture::instance().requestCancel();
            break;
        case ControlButtonId::Confirm:
            closePopover();
            m_finishRequested = true;
            renderControlBar(true);
            ScrollCapture::instance().requestFinish(ScrollFinishAction::Confirm);
            break;
        case ControlButtonId::Shortcuts: {
            if (m_popoverVisible && m_popoverKind == PopoverKind::More) {
                closePopover();
            } else {
                openPopover(PopoverKind::More, m_cachedLayoutSnap.buttonRects[8]);
            }
            break;
        }
        default:
            break;
    }
}

// ── 玻璃 Popover 菜单（方向 3 选 1 / 右键调速 / ··· 速度+撤回+快捷键） ────────

bool ScrollCaptureOverlay::ensurePopoverWindow() {
    if (m_popoverHwnd) return true;
    HINSTANCE hInst = GetModuleHandleW(nullptr);
    WNDCLASSEXW wcex{sizeof(WNDCLASSEXW)};
    wcex.style = CS_HREDRAW | CS_VREDRAW;
    wcex.lpfnWndProc = popoverWndProc;
    wcex.hInstance = hInst;
    wcex.hCursor = LoadCursorW(nullptr, IDC_ARROW);
    wcex.lpszClassName = kPopoverClassName;
    RegisterClassExW(&wcex);

    m_popoverHwnd = CreateWindowExW(
        WS_EX_LAYERED | WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE,
        kPopoverClassName,
        L"Scroll Popover Menu",
        WS_POPUP,
        0, 0, 1, 1,
        nullptr, nullptr, hInst, nullptr);
    if (!m_popoverHwnd) return false;

    SetPropW(m_popoverHwnd, L"NonRudeHWND", reinterpret_cast<HANDLE>(TRUE));
    const BOOL disableTransitions = TRUE;
    DwmSetWindowAttribute(m_popoverHwnd, DWMWA_TRANSITIONS_FORCEDISABLED,
                          &disableTransitions, sizeof(disableTransitions));
    SetLayeredWindowAttributes(m_popoverHwnd, 0, 250, LWA_ALPHA);
    tools3000::core::WinUtils::applyCaptureExclusionIfSafe(m_popoverHwnd, true);
    return true;
}

void ScrollCaptureOverlay::openPopover(PopoverKind kind, const D2D1_RECT_F& anchorClientRect) {
    if (!m_controlHwnd || !ensurePopoverWindow() || (!m_d2dFactory && !createResources())) return;
    hideTooltip();

    m_popoverKind = kind;
    m_popoverItems.clear();
    m_popoverHoveredIdx = -1;
    m_popoverPressedIdx = -1;

    const auto curMode = ScrollCapture::instance().mode();
    const auto curSpeed = ScrollCapture::instance().scrollSpeedPreset();

    if (kind == PopoverKind::Direction) {
        const bool isVert = (curMode != ScrollMode::Horizontal && curMode != ScrollMode::FreePan);
        m_popoverItems.push_back({10, tools3000::core::trWCstrFor(m_isChinese, L"纵向", L"Vertical"),
                                  tools3000::core::trWCstrFor(m_isChinese, L"滚轮 / 自动向下", L"Vertical scroll"),
                                  isVert, true, false, 1});
        m_popoverItems.push_back({11, tools3000::core::trWCstrFor(m_isChinese, L"横向", L"Horizontal"),
                                  tools3000::core::trWCstrFor(m_isChinese, L"宽表 / 自动向右", L"Wide tables"),
                                  curMode == ScrollMode::Horizontal, true, false, 2});
        m_popoverItems.push_back({12, tools3000::core::trWCstrFor(m_isChinese, L"全向", L"Omni"),
                                  tools3000::core::trWCstrFor(m_isChinese, L"自由二维平移", L"2D free pan"),
                                  curMode == ScrollMode::FreePan, true, false, 3});
    } else if (kind == PopoverKind::Speed) {
        m_popoverItems.push_back({20, tools3000::core::trWCstrFor(m_isChinese, L"慢速滚动", L"Slow Speed"),
                                  tools3000::core::trWCstrFor(m_isChinese, L"懒加载网页", L"Lazy-load"),
                                  curSpeed == ScrollSpeedPreset::Slow, true, false, 0});
        m_popoverItems.push_back({21, tools3000::core::trWCstrFor(m_isChinese, L"标准滚动", L"Normal Speed"),
                                  tools3000::core::trWCstrFor(m_isChinese, L"推荐", L"Recommended"),
                                  curSpeed == ScrollSpeedPreset::Normal, true, false, 0});
        m_popoverItems.push_back({22, tools3000::core::trWCstrFor(m_isChinese, L"快速滚动", L"Fast Speed"),
                                  tools3000::core::trWCstrFor(m_isChinese, L"纯文档扫屏", L"Fast scan"),
                                  curSpeed == ScrollSpeedPreset::Fast, true, false, 0});
    } else if (kind == PopoverKind::More) {
        m_popoverItems.push_back({20, tools3000::core::trWCstrFor(m_isChinese, L"慢速滚动", L"Slow Speed"),
                                  L"", curSpeed == ScrollSpeedPreset::Slow, true, false, 0});
        m_popoverItems.push_back({21, tools3000::core::trWCstrFor(m_isChinese, L"标准滚动", L"Normal Speed"),
                                  L"", curSpeed == ScrollSpeedPreset::Normal, true, false, 0});
        m_popoverItems.push_back({22, tools3000::core::trWCstrFor(m_isChinese, L"快速滚动", L"Fast Speed"),
                                  L"", curSpeed == ScrollSpeedPreset::Fast, true, false, 0});
        PopoverItem sep{};
        sep.isSeparator = true;
        m_popoverItems.push_back(sep);
        const bool canUndo = ScrollCapture::instance().canUndoLastSegment();
        m_popoverItems.push_back({30, tools3000::core::trWCstrFor(m_isChinese, L"撤回上一段", L"Undo Last Segment"),
                                  bindings::label("long.undo", m_isChinese), false, canUndo, false, 4});
        m_popoverItems.push_back({31, tools3000::core::trWCstrFor(m_isChinese, L"编辑快捷键...", L"Edit Shortcuts..."),
                                  L"", false, true, false, 5});
    }

    const float s = m_dpiScale;
    const float padX = 6.0f * s;
    const float padY = 6.0f * s;
    const float rowH = 30.0f * s;
    const float sepH = 9.0f * s;
    float maxW = 168.0f * s;
    float totalH = padY * 2.0f;

    for (const auto& item : m_popoverItems) {
        if (item.isSeparator) {
            totalH += sepH;
            continue;
        }
        totalH += rowH;
        const float iconSlot = (item.iconKind > 0) ? (22.0f * s) : (4.0f * s);
        const float lblW = measureTextWidth(item.label, m_btnLabelFormat.Get());
        const float hintW = item.hint.empty() ? 0.0f : (measureTextWidth(item.hint, m_metricsFormat.Get()) + 12.0f * s);
        const float checkSlot = 20.0f * s;
        maxW = (std::max)(maxW, padX * 2.0f + iconSlot + lblW + hintW + checkSlot + 16.0f * s);
    }

    const int popW = static_cast<int>(std::ceil(maxW));
    const int popH = static_cast<int>(std::ceil(totalH));

    m_popoverItemRects.resize(m_popoverItems.size());
    float cy = padY;
    for (std::size_t i = 0; i < m_popoverItems.size(); ++i) {
        if (m_popoverItems[i].isSeparator) {
            m_popoverItemRects[i] = D2D1::RectF(padX + 6.0f * s, cy, static_cast<float>(popW) - padX - 6.0f * s, cy + sepH);
            cy += sepH;
        } else {
            m_popoverItemRects[i] = D2D1::RectF(padX, cy, static_cast<float>(popW) - padX, cy + rowH);
            cy += rowH;
        }
    }

    const RECT ctrlScreen = m_controlScreenRect.load();
    const int anchorScreenL = ctrlScreen.left + static_cast<int>(std::lround(anchorClientRect.left));
    const int anchorScreenR = ctrlScreen.left + static_cast<int>(std::lround(anchorClientRect.right));
    const POINT anchorMid{(anchorScreenL + anchorScreenR) / 2, (ctrlScreen.top + ctrlScreen.bottom) / 2};
    const HMONITOR mon = MonitorFromPoint(anchorMid, MONITOR_DEFAULTTONEAREST);
    const RECT work = tools3000::core::dpi::workArea(mon);
    const int margin = static_cast<int>(std::lround(8.0f * s));
    const int gap = static_cast<int>(std::lround(6.0f * s));

    int px = (kind == PopoverKind::More) ? (anchorScreenR - popW) : anchorScreenL;
    px = std::clamp(px, static_cast<int>(work.left) + margin,
                    (std::max)(static_cast<int>(work.left) + margin, static_cast<int>(work.right) - popW - margin));
    int py = static_cast<int>(ctrlScreen.top) - gap - popH;
    if (py < static_cast<int>(work.top) + margin) {
        py = static_cast<int>(ctrlScreen.bottom) + gap;
    }
    py = std::clamp(py, static_cast<int>(work.top) + margin,
                    (std::max)(static_cast<int>(work.top) + margin, static_cast<int>(work.bottom) - popH - margin));

    m_popoverScreenRect.store(RECT{px, py, px + popW, py + popH});

    SetWindowPos(m_popoverHwnd, HWND_TOPMOST, px, py, popW, popH, SWP_NOACTIVATE | SWP_NOOWNERZORDER);
    tools3000::core::WinUtils::applyUniversalRoundedCorners(
        m_popoverHwnd, popW, popH, static_cast<int>(std::lround(10.0f * s)));
    const bool needShow = !m_popoverVisible;
    m_popoverVisible = true;
    renderPopover();
    if (needShow) {
        ShowWindow(m_popoverHwnd, SW_SHOWNA);
    }
    renderControlBar(true);
}

void ScrollCaptureOverlay::closePopover() noexcept {
    if (m_popoverHwnd && m_popoverVisible) {
        ShowWindow(m_popoverHwnd, SW_HIDE);
    }
    m_popoverBackdropCache.reset();
    const bool wasOpen = m_popoverVisible || m_popoverKind != PopoverKind::None;
    m_popoverVisible = false;
    m_popoverKind = PopoverKind::None;
    m_popoverHoveredIdx = -1;
    m_popoverPressedIdx = -1;
    m_popoverScreenRect.store(RECT{});
    if (wasOpen) {
        m_controlBarDirty = true;
        renderControlBar(true);
    }
}

void ScrollCaptureOverlay::destroyPopover() noexcept {
    closePopover();
    handlePopoverTargetDeviceLost();
    if (m_popoverHwnd) {
        if (GetCapture() == m_popoverHwnd) ReleaseCapture();
        DestroyWindow(m_popoverHwnd);
        m_popoverHwnd = nullptr;
    }
}

void ScrollCaptureOverlay::renderPopover() {
    if (!m_popoverHwnd || !m_popoverVisible) return;
    RECT rc{};
    GetClientRect(m_popoverHwnd, &rc);
    const int w = rc.right - rc.left;
    const int h = rc.bottom - rc.top;
    if (w <= 0 || h <= 0) return;

    if (!m_popoverRenderTarget) {
        D2D1_RENDER_TARGET_PROPERTIES rtProps = D2D1::RenderTargetProperties(
            D2D1_RENDER_TARGET_TYPE_DEFAULT,
            D2D1::PixelFormat(DXGI_FORMAT_B8G8R8A8_UNORM, D2D1_ALPHA_MODE_IGNORE),
            96.0f, 96.0f);
        D2D1_HWND_RENDER_TARGET_PROPERTIES hwndProps = D2D1::HwndRenderTargetProperties(
            m_popoverHwnd, D2D1::SizeU(static_cast<UINT32>(w), static_cast<UINT32>(h)));
        if (FAILED(m_d2dFactory->CreateHwndRenderTarget(rtProps, hwndProps, &m_popoverRenderTarget))) return;
        m_popoverRenderTarget->SetTextAntialiasMode(D2D1_TEXT_ANTIALIAS_MODE_CLEARTYPE);
    } else {
        const auto cur = m_popoverRenderTarget->GetPixelSize();
        if (cur.width != static_cast<UINT32>(w) || cur.height != static_cast<UINT32>(h)) {
            m_popoverRenderTarget->Resize(D2D1::SizeU(static_cast<UINT32>(w), static_cast<UINT32>(h)));
        }
    }

    const float s = m_dpiScale;
    const auto pal = FloatingGlassBar::resolveThemePalette();
    Microsoft::WRL::ComPtr<ID2D1SolidColorBrush> textBr, subBr, accentBr, hovBr, divBr, disBr;
    m_popoverRenderTarget->CreateSolidColorBrush(pal.textPrimary, &textBr);
    m_popoverRenderTarget->CreateSolidColorBrush(pal.textSecondary, &subBr);
    m_popoverRenderTarget->CreateSolidColorBrush(pal.accent, &accentBr);
    m_popoverRenderTarget->CreateSolidColorBrush(pal.hoverBg, &hovBr);
    m_popoverRenderTarget->CreateSolidColorBrush(pal.divider, &divBr);
    D2D1_COLOR_F disCol = pal.textSecondary;
    disCol.a = 0.42f;
    m_popoverRenderTarget->CreateSolidColorBrush(disCol, &disBr);

    const RECT popScreen = m_popoverScreenRect.load();
    const bool popWinVisible = (IsWindowVisible(m_popoverHwnd) != FALSE);
    (void)m_popoverBackdropCache.ensureForScreenRect(
        m_popoverRenderTarget.Get(), popScreen, popWinVisible, nullptr);
    const auto popBackdropCtx = m_popoverBackdropCache.makeContext(
        m_d2dFactory.Get(), D2D1::Point2F(0.0f, 0.0f), D2D1::SizeF(static_cast<float>(w), static_cast<float>(h)));
    const FloatingGlassBar::ScopedGlassBackdrop popBackdropScope(
        popBackdropCtx.blurredBitmap ? &popBackdropCtx : nullptr);

    m_popoverRenderTarget->BeginDraw();
    FloatingGlassBar::drawOpaqueGlassSurface(
        m_popoverRenderTarget.Get(), D2D1::RectF(0.0f, 0.0f, static_cast<float>(w), static_cast<float>(h)),
        10.0f * s, pal.isDark);

    for (std::size_t i = 0; i < m_popoverItems.size() && i < m_popoverItemRects.size(); ++i) {
        const auto& item = m_popoverItems[i];
        const auto& r = m_popoverItemRects[i];
        if (item.isSeparator) {
            const float sy = (r.top + r.bottom) * 0.5f;
            if (divBr) m_popoverRenderTarget->DrawLine({r.left, sy}, {r.right, sy}, divBr.Get(), 1.0f);
            continue;
        }
        const bool hov = item.enabled && (static_cast<int>(i) == m_popoverHoveredIdx);
        if (hov && hovBr) {
            m_popoverRenderTarget->FillRoundedRectangle(D2D1::RoundedRect(r, 6.5f * s, 6.5f * s), hovBr.Get());
        }
        ID2D1Brush* fg = !item.enabled ? disBr.Get() : (item.checked ? accentBr.Get() : textBr.Get());
        const float midY = (r.top + r.bottom) * 0.5f;
        float curX = r.left + 8.0f * s;
        if (item.iconKind > 0 && fg) {
            const float isz = 13.0f * s;
            const D2D1_RECT_F ib{curX, midY - isz * 0.5f, curX + isz, midY + isz * 0.5f};
            if (item.iconKind <= 3) {
                drawDirectionVectorIcon(m_popoverRenderTarget.Get(), m_roundStrokeStyle.Get(), item.iconKind, ib, fg, s);
            } else if (item.iconKind == 4) {
                drawMiniPopoverUndoIcon(m_popoverRenderTarget.Get(), m_roundStrokeStyle.Get(), ib, fg, s);
            } else if (item.iconKind == 5) {
                drawMiniKeyboardIcon(m_popoverRenderTarget.Get(), ib, fg, s);
            }
            curX += isz + 7.0f * s;
        }

        const float checkRight = r.right - 8.0f * s;
        if (item.checked && accentBr) {
            drawSmallCheckmark(m_popoverRenderTarget.Get(), m_roundStrokeStyle.Get(),
                               checkRight - 5.0f * s, midY, 5.2f * s, accentBr.Get(), s);
        }

        float hintLeft = checkRight - 16.0f * s;
        if (!item.hint.empty() && subBr && m_metricsFormat) {
            const float hw = measureTextWidth(item.hint, m_metricsFormat.Get()) + 4.0f * s;
            hintLeft = checkRight - (item.checked ? 18.0f * s : 2.0f * s) - hw;
            m_popoverRenderTarget->DrawTextW(
                item.hint.c_str(), static_cast<UINT32>(item.hint.size()),
                m_metricsFormat.Get(), D2D1::RectF(hintLeft, r.top, hintLeft + hw, r.bottom),
                item.enabled ? subBr.Get() : disBr.Get(), D2D1_DRAW_TEXT_OPTIONS_CLIP);
        }
        if (fg && m_btnLabelFormat) {
            const D2D1_RECT_F lblRc{curX, r.top, (std::max)(curX + 20.0f, hintLeft - 6.0f * s), r.bottom};
            m_popoverRenderTarget->DrawTextW(
                item.label.c_str(), static_cast<UINT32>(item.label.size()),
                m_btnLabelFormat.Get(), lblRc, fg, D2D1_DRAW_TEXT_OPTIONS_CLIP);
        }
    }

    const HRESULT hr = m_popoverRenderTarget->EndDraw();
    if (hr == D2DERR_RECREATE_TARGET || hr == DXGI_ERROR_DEVICE_REMOVED || hr == DXGI_ERROR_DEVICE_RESET) {
        handlePopoverTargetDeviceLost();
    }
}

int ScrollCaptureOverlay::hitTestPopoverItem(POINT clientPt) const noexcept {
    const float x = static_cast<float>(clientPt.x);
    const float y = static_cast<float>(clientPt.y);
    for (std::size_t i = 0; i < m_popoverItems.size() && i < m_popoverItemRects.size(); ++i) {
        if (m_popoverItems[i].isSeparator || !m_popoverItems[i].enabled) continue;
        const auto& r = m_popoverItemRects[i];
        if (x >= r.left && x <= r.right && y >= r.top && y <= r.bottom) {
            return static_cast<int>(i);
        }
    }
    return -1;
}

void ScrollCaptureOverlay::executePopoverItem(int itemId) {
    closePopover();
    if (itemId == 10 || itemId == 11 || itemId == 12) {
        const ScrollMode target = (itemId == 11) ? ScrollMode::Horizontal
                                : (itemId == 12) ? ScrollMode::FreePan : ScrollMode::Auto;
        bool canvasReset = false;
        if (ScrollCapture::instance().switchDirection(target, &canvasReset)) {
            resetDockStateForDirectionSwitch();
            syncPauseHotkeyWithRuntimeState();
            m_layoutCacheValid = false;
            m_controlBarDirty = true;
            renderControlBar(true);
            if (canvasReset) {
                const std::wstring msg = (target == ScrollMode::Horizontal)
                    ? tools3000::core::trWCstrFor(m_isChinese, L"已切换至横向模式，画布已重置", L"Switched to Horizontal \u2014 canvas reset")
                    : (target == ScrollMode::FreePan)
                        ? tools3000::core::trWCstrFor(m_isChinese, L"已切换至全向模式，画布已重置", L"Switched to Omni \u2014 canvas reset")
                        : tools3000::core::trWCstrFor(m_isChinese, L"已切换至纵向模式，画布已重置", L"Switched to Vertical \u2014 canvas reset");
                showBriefFeedbackBanner(msg, 3, 1700);
            }
        }
        return;
    }
    if (itemId == 20 || itemId == 21 || itemId == 22) {
        const ScrollSpeedPreset preset = (itemId == 20) ? ScrollSpeedPreset::Slow
                                       : (itemId == 22) ? ScrollSpeedPreset::Fast : ScrollSpeedPreset::Normal;
        ScrollCapture::instance().setScrollSpeedPreset(preset);
        return;
    }
    if (itemId == 30) {
        if (ScrollCapture::instance().undoLastSegment()) {
            syncPauseHotkeyWithRuntimeState();
            syncFilmstripFromEngine();
            renderControlBar(true);
            m_dockDirty = true;
            renderDock(true);
        }
        return;
    }
    if (itemId == 31) {
        const RECT anchor = m_controlScreenRect.load();
        if (ScrollCapture::instance().isAutoScrolling()) ScrollCapture::instance().pause();
        unregisterTransientHotkeys();
        auto restore = [this] {
            if (!ScrollCapture::instance().isRunning()) return;
            m_layoutCacheValid = false;
            registerTransientHotkeys();
            syncPauseHotkeyWithRuntimeState();
            renderControlBar(true);
        };
        bindings::open(m_controlHwnd, bindings::Scope::Scroll, anchor, restore);
        if (!bindings::editing()) restore();
    }
}

LRESULT CALLBACK ScrollCaptureOverlay::popoverWndProc(HWND hwnd, UINT msg, WPARAM wParam, LPARAM lParam) {
    auto& self = instance();
    switch (msg) {
        case WM_ERASEBKGND:
            return 1;
        case WM_PAINT: {
            PAINTSTRUCT ps{};
            BeginPaint(hwnd, &ps);
            EndPaint(hwnd, &ps);
            self.renderPopover();
            return 0;
        }
        case WM_MOUSEACTIVATE:
            return MA_NOACTIVATE;
        case WM_SETCURSOR: {
            POINT pt{};
            if (GetCursorPos(&pt) && ScreenToClient(hwnd, &pt)) {
                const int idx = self.hitTestPopoverItem(pt);
                SetCursor(LoadCursorW(nullptr, idx >= 0 ? IDC_HAND : IDC_ARROW));
                return TRUE;
            }
            break;
        }
        case WM_MOUSEMOVE: {
            if (!self.m_popoverTrackingLeave) {
                TRACKMOUSEEVENT tme{sizeof(TRACKMOUSEEVENT), TME_LEAVE, hwnd, 0};
                if (TrackMouseEvent(&tme)) self.m_popoverTrackingLeave = true;
            }
            const POINT pt{GET_X_LPARAM(lParam), GET_Y_LPARAM(lParam)};
            const int idx = self.hitTestPopoverItem(pt);
            if (idx != self.m_popoverHoveredIdx) {
                self.m_popoverHoveredIdx = idx;
                self.renderPopover();
            }
            return 0;
        }
        case WM_MOUSELEAVE:
            self.m_popoverTrackingLeave = false;
            if (self.m_popoverHoveredIdx != -1) {
                self.m_popoverHoveredIdx = -1;
                self.renderPopover();
            }
            return 0;
        case WM_LBUTTONDOWN: {
            const POINT pt{GET_X_LPARAM(lParam), GET_Y_LPARAM(lParam)};
            self.m_popoverPressedIdx = self.hitTestPopoverItem(pt);
            if (self.m_popoverPressedIdx >= 0) SetCapture(hwnd);
            return 0;
        }
        case WM_LBUTTONUP: {
            const POINT pt{GET_X_LPARAM(lParam), GET_Y_LPARAM(lParam)};
            const int pressed = self.m_popoverPressedIdx;
            self.m_popoverPressedIdx = -1;
            if (GetCapture() == hwnd) ReleaseCapture();
            const int released = self.hitTestPopoverItem(pt);
            if (pressed >= 0 && pressed == released &&
                static_cast<std::size_t>(released) < self.m_popoverItems.size()) {
                const int itemId = self.m_popoverItems[static_cast<std::size_t>(released)].id;
                self.executePopoverItem(itemId);
            }
            return 0;
        }
    }
    return DefWindowProcW(hwnd, msg, wParam, lParam);
}

// ── 悬停玻璃 Tooltip（展示清晰中文/英文标签与动态快捷键） ─────────────────────

bool ScrollCaptureOverlay::ensureTooltipWindow() {
    if (m_tooltipHwnd) return true;
    HINSTANCE hInst = GetModuleHandleW(nullptr);
    WNDCLASSEXW wcex{sizeof(WNDCLASSEXW)};
    wcex.style = CS_HREDRAW | CS_VREDRAW;
    wcex.lpfnWndProc = tooltipWndProc;
    wcex.hInstance = hInst;
    wcex.hCursor = LoadCursorW(nullptr, IDC_ARROW);
    wcex.lpszClassName = kTooltipClassName;
    RegisterClassExW(&wcex);

    m_tooltipHwnd = CreateWindowExW(
        WS_EX_LAYERED | WS_EX_TRANSPARENT | WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE,
        kTooltipClassName,
        L"Scroll Control Tooltip",
        WS_POPUP,
        0, 0, 1, 1,
        nullptr, nullptr, hInst, nullptr);
    if (!m_tooltipHwnd) return false;

    SetPropW(m_tooltipHwnd, L"NonRudeHWND", reinterpret_cast<HANDLE>(TRUE));
    const BOOL disableTransitions = TRUE;
    DwmSetWindowAttribute(m_tooltipHwnd, DWMWA_TRANSITIONS_FORCEDISABLED,
                          &disableTransitions, sizeof(disableTransitions));
    SetLayeredWindowAttributes(m_tooltipHwnd, 0, 246, LWA_ALPHA);
    tools3000::core::WinUtils::applyCaptureExclusionIfSafe(m_tooltipHwnd, true);
    return true;
}

void ScrollCaptureOverlay::hideTooltip() noexcept {
    if (m_tooltipHwnd && m_tooltipVisible) {
        ShowWindow(m_tooltipHwnd, SW_HIDE);
    }
    m_tooltipBackdropCache.reset();
    m_tooltipVisible = false;
    m_tooltipText.clear();
    m_lastTooltipText.clear();
    m_lastTooltipPlaced = {};
}

void ScrollCaptureOverlay::destroyTooltip() noexcept {
    hideTooltip();
    handleTooltipTargetDeviceLost();
    if (m_tooltipHwnd) {
        DestroyWindow(m_tooltipHwnd);
        m_tooltipHwnd = nullptr;
    }
}

void ScrollCaptureOverlay::updateControlTooltip() {
    if (!m_controlHwnd || m_popoverVisible || m_draggingControlBar || m_pressedBtn != ControlButtonId::None) {
        hideTooltip();
        return;
    }
    if (!m_layoutCacheValid) {
        hideTooltip();
        return;
    }

    std::wstring text;
    D2D1_RECT_F anchorLocal{};
    if (m_hoveredBtn != ControlButtonId::None) {
        const std::size_t idx = static_cast<std::size_t>(m_hoveredBtn);
        if (idx < m_cachedLayoutSnap.tooltips.size()) {
            text = m_cachedLayoutSnap.tooltips[idx];
            anchorLocal = m_cachedLayoutSnap.buttonRects[idx];
        }
    } else if (m_hoveredGrip) {
        text = tools3000::core::trWCstrFor(m_isChinese, L"拖拽移动控制栏", L"Drag to move toolbar");
        anchorLocal = m_cachedLayoutSnap.gripRect;
    } else if (m_hoveredStatus) {
        const auto st = ScrollCapture::instance().runtimeState();
        const int frames = ScrollCapture::instance().currentFrameCount();
        const SIZE dims = effectiveCroppedOutputDimensions();
        const std::wstring stTxt = (st == ScrollRuntimeState::AutoScrolling)
            ? tools3000::core::trWCstrFor(m_isChinese, L"正在自动滚动", L"Auto-scrolling")
            : ((st == ScrollRuntimeState::HoldAtBottom)
                ? tools3000::core::trWCstrFor(m_isChinese, L"已触底驻留 · 可手滚补截", L"Reached end \u00B7 Wheel ready")
                : tools3000::core::trWCstrFor(m_isChinese, L"手动就绪 · 滚轮或方向键平移", L"Manual ready \u00B7 Scroll or pan freely"));
        text = stTxt + L" \u00B7 " +
               tools3000::core::trFmtW(L"{0} 帧", L"{0} f", {std::to_wstring(frames)}) +
               L" \u00B7 " + std::to_wstring(dims.cx) + L" \u00D7 " + std::to_wstring(dims.cy) + L" px";
        anchorLocal = m_cachedLayoutSnap.statusRect;
    }

    if (text.empty()) {
        hideTooltip();
        return;
    }

    const RECT ctrlScreen = m_controlScreenRect.load();
    m_tooltipText = text;
    m_tooltipAnchorScreen = RECT{
        ctrlScreen.left + static_cast<int>(std::lround(anchorLocal.left)),
        ctrlScreen.top + static_cast<int>(std::lround(anchorLocal.top)),
        ctrlScreen.left + static_cast<int>(std::lround(anchorLocal.right)),
        ctrlScreen.top + static_cast<int>(std::lround(anchorLocal.bottom))
    };
    renderTooltip();
}

void ScrollCaptureOverlay::renderTooltip() {
    if (m_tooltipText.empty() || !ensureTooltipWindow() || (!m_d2dFactory && !createResources())) return;

    const float s = m_dpiScale;
    const float txtW = measureTextWidth(m_tooltipText, m_metricsFormat.Get());
    const int w = (std::max)(60, static_cast<int>(std::ceil(txtW + 20.0f * s)));
    const int h = (std::max)(24, static_cast<int>(std::lround(26.0f * s)));

    const POINT mid{(m_tooltipAnchorScreen.left + m_tooltipAnchorScreen.right) / 2,
                    (m_tooltipAnchorScreen.top + m_tooltipAnchorScreen.bottom) / 2};
    const HMONITOR mon = MonitorFromPoint(mid, MONITOR_DEFAULTTONEAREST);
    const RECT work = tools3000::core::dpi::workArea(mon);
    const int margin = static_cast<int>(std::lround(6.0f * s));
    const int gap = static_cast<int>(std::lround(7.0f * s));

    const int px = std::clamp(static_cast<int>(mid.x) - w / 2,
                              static_cast<int>(work.left) + margin,
                              (std::max)(static_cast<int>(work.left) + margin, static_cast<int>(work.right) - w - margin));
    const RECT ctrlScreen = m_controlScreenRect.load();
    int py = static_cast<int>(ctrlScreen.top) - gap - h;
    if (py < static_cast<int>(work.top) + margin) {
        py = static_cast<int>(ctrlScreen.bottom) + gap;
    }
    const RECT placed{px, py, px + w, py + h};

    if (m_tooltipVisible && m_tooltipText == m_lastTooltipText &&
        placed.left == m_lastTooltipPlaced.left && placed.top == m_lastTooltipPlaced.top &&
        placed.right == m_lastTooltipPlaced.right && placed.bottom == m_lastTooltipPlaced.bottom) {
        return;
    }

    const bool sizeChanged = (w != (m_lastTooltipPlaced.right - m_lastTooltipPlaced.left) ||
                              h != (m_lastTooltipPlaced.bottom - m_lastTooltipPlaced.top));
    const bool needShow = !m_tooltipVisible;
    const RECT prevTipRect = m_lastTooltipPlaced;
    SetWindowPos(m_tooltipHwnd, HWND_TOPMOST, placed.left, placed.top, w, h, SWP_NOACTIVATE | SWP_NOOWNERZORDER);
    if (needShow || sizeChanged) {
        tools3000::core::WinUtils::applyUniversalRoundedCorners(
            m_tooltipHwnd, w, h, static_cast<int>(std::lround(7.0f * s)));
    }
    m_lastTooltipText = m_tooltipText;
    m_lastTooltipPlaced = placed;

    if (!m_tooltipRenderTarget) {
        D2D1_RENDER_TARGET_PROPERTIES rtProps = D2D1::RenderTargetProperties(
            D2D1_RENDER_TARGET_TYPE_DEFAULT,
            D2D1::PixelFormat(DXGI_FORMAT_B8G8R8A8_UNORM, D2D1_ALPHA_MODE_IGNORE),
            96.0f, 96.0f);
        D2D1_HWND_RENDER_TARGET_PROPERTIES hwndProps = D2D1::HwndRenderTargetProperties(
            m_tooltipHwnd, D2D1::SizeU(static_cast<UINT32>(w), static_cast<UINT32>(h)));
        if (FAILED(m_d2dFactory->CreateHwndRenderTarget(rtProps, hwndProps, &m_tooltipRenderTarget))) return;
        m_tooltipRenderTarget->SetTextAntialiasMode(D2D1_TEXT_ANTIALIAS_MODE_CLEARTYPE);
    } else if (sizeChanged) {
        m_tooltipRenderTarget->Resize(D2D1::SizeU(static_cast<UINT32>(w), static_cast<UINT32>(h)));
    }

    const bool tipWinVisible = (IsWindowVisible(m_tooltipHwnd) != FALSE);
    (void)m_tooltipBackdropCache.ensureForScreenRect(
        m_tooltipRenderTarget.Get(), placed, tipWinVisible, tipWinVisible ? &prevTipRect : nullptr);
    const auto tipBackdropCtx = m_tooltipBackdropCache.makeContext(
        m_d2dFactory.Get(), D2D1::Point2F(0.0f, 0.0f), D2D1::SizeF(static_cast<float>(w), static_cast<float>(h)));
    const FloatingGlassBar::ScopedGlassBackdrop tipBackdropScope(
        tipBackdropCtx.blurredBitmap ? &tipBackdropCtx : nullptr);

    const auto pal = FloatingGlassBar::resolveThemePalette();
    Microsoft::WRL::ComPtr<ID2D1SolidColorBrush> txtBr;
    m_tooltipRenderTarget->CreateSolidColorBrush(pal.textPrimary, &txtBr);

    m_tooltipRenderTarget->BeginDraw();
    FloatingGlassBar::drawOpaqueGlassSurface(
        m_tooltipRenderTarget.Get(), D2D1::RectF(0.0f, 0.0f, static_cast<float>(w), static_cast<float>(h)),
        7.0f * s, pal.isDark);
    if (txtBr && m_badgeFormat) {
        m_tooltipRenderTarget->DrawTextW(
            m_tooltipText.c_str(), static_cast<UINT32>(m_tooltipText.size()),
            m_badgeFormat.Get(), D2D1::RectF(6.0f * s, 0.0f, static_cast<float>(w) - 6.0f * s, static_cast<float>(h)),
            txtBr.Get(), D2D1_DRAW_TEXT_OPTIONS_CLIP);
    }
    const HRESULT hr = m_tooltipRenderTarget->EndDraw();
    if (hr == D2DERR_RECREATE_TARGET || hr == DXGI_ERROR_DEVICE_REMOVED || hr == DXGI_ERROR_DEVICE_RESET) {
        handleTooltipTargetDeviceLost();
    } else if (needShow) {
        ShowWindow(m_tooltipHwnd, SW_SHOWNA);
        m_tooltipVisible = true;
    }
}

LRESULT CALLBACK ScrollCaptureOverlay::tooltipWndProc(HWND hwnd, UINT msg, WPARAM wParam, LPARAM lParam) {
    if (msg == WM_ERASEBKGND) return 1;
    if (msg == WM_PAINT) {
        ValidateRect(hwnd, nullptr);
        return 0;
    }
    if (msg == WM_MOUSEACTIVATE) return MA_NOACTIVATE;
    return DefWindowProcW(hwnd, msg, wParam, lParam);
}

// ── 悬浮控制栏消息循环（支持拖拽移动、左键点击、右键调速、实时 Tooltip） ─────

LRESULT CALLBACK ScrollCaptureOverlay::controlWndProc(HWND hwnd, UINT msg, WPARAM wParam, LPARAM lParam) {
    auto& self = instance();
    switch (msg) {
        case WM_ERASEBKGND:
            return 1;

        case WM_PAINT: {
            PAINTSTRUCT ps{};
            BeginPaint(hwnd, &ps);
            EndPaint(hwnd, &ps);
            self.renderControlBar(true);
            return 0;
        }

        case WM_MOUSEACTIVATE:
            return MA_NOACTIVATE;

        case WM_NCHITTEST: {
            if (!self.m_layoutCacheValid) return HTTRANSPARENT;
            POINT screenPt{GET_X_LPARAM(lParam), GET_Y_LPARAM(lParam)};
            POINT clientPt = screenPt;
            if (!ScreenToClient(hwnd, &clientPt)) break;
            const int px = clientPt.x - self.controlShadowPadX();
            const int py = clientPt.y - self.controlShadowPadTop();
            if (px >= -2 && px <= self.m_cachedLayoutSnap.barWidth + 2 &&
                py >= -2 && py <= self.m_cachedLayoutSnap.barHeight + 2) {
                return HTCLIENT;
            }
            return HTTRANSPARENT;
        }

        case kMsgDismissPopover:
            self.closePopover();
            return 0;

        case kMsgQueryButtonCenter: {
            const std::size_t idx = static_cast<std::size_t>(wParam);
            if (!self.m_layoutCacheValid || idx >= ScrollControlBarLayoutSnapshot::kButtonCount) {
                return 0;
            }
            const auto& r = self.m_buttonRects[idx].rect;
            const int cx = static_cast<int>(std::lround((r.left + r.right) * 0.5f));
            const int cy = static_cast<int>(std::lround((r.top + r.bottom) * 0.5f));
            return static_cast<LRESULT>(MAKELPARAM(cx, cy));
        }

        case WM_SETCURSOR: {
            POINT pt{};
            if (GetCursorPos(&pt) && ScreenToClient(hwnd, &pt)) {
                const auto hit = self.hitTestControlButton(pt);
                if (self.m_draggingControlBar || (hit == ControlButtonId::None && self.isPointInGripOrDragBg(pt))) {
                    SetCursor(LoadCursorW(nullptr, IDC_SIZEALL));
                } else if (hit == ControlButtonId::ToggleAutoScroll &&
                           ScrollCapture::instance().mode() == ScrollMode::FreePan) {
                    SetCursor(LoadCursorW(nullptr, IDC_ARROW));
                } else if (hit != ControlButtonId::None) {
                    SetCursor(LoadCursorW(nullptr, IDC_HAND));
                } else {
                    SetCursor(LoadCursorW(nullptr, IDC_ARROW));
                }
                return TRUE;
            }
            break;
        }

        case WM_MOUSEMOVE: {
            if (!self.m_trackingMouseLeave) {
                TRACKMOUSEEVENT tme{sizeof(TRACKMOUSEEVENT), TME_LEAVE, hwnd, 0};
                if (TrackMouseEvent(&tme)) self.m_trackingMouseLeave = true;
            }
            if (self.m_draggingControlBar) {
                POINT curScreen{};
                if (GetCursorPos(&curScreen)) {
                    const int nx = self.m_controlBarDragOriginPos.x + (curScreen.x - self.m_controlBarDragStartScreen.x);
                    const int ny = self.m_controlBarDragOriginPos.y + (curScreen.y - self.m_controlBarDragStartScreen.y);
                    self.m_customControlBarPos = {nx, ny};
                    self.m_userDraggedControlBar = true;
                    const RECT prevPanel = self.m_controlScreenRect.load();
                    const int barW = (std::max)(1, static_cast<int>(prevPanel.right - prevPanel.left));
                    const int barH = (std::max)(1, static_cast<int>(prevPanel.bottom - prevPanel.top));
                    const int padX = self.controlShadowPadX();
                    const int padTop = self.controlShadowPadTop();
                    SetWindowPos(hwnd, HWND_TOPMOST, nx - padX, ny - padTop, 0, 0, SWP_NOSIZE | SWP_NOACTIVATE | SWP_NOOWNERZORDER);
                    self.m_controlScreenRect.store(RECT{nx, ny, nx + barW, ny + barH});
                }
                return 0;
            }
            const POINT pt{GET_X_LPARAM(lParam), GET_Y_LPARAM(lParam)};
            const float tol = (self.m_pressedBtn != ControlButtonId::None) ? (4.0f * self.m_dpiScale) : 0.0f;
            const auto hit = self.hitTestControlButton(pt, tol);
            const float localX = static_cast<float>(pt.x - self.controlShadowPadX());
            const float localY = static_cast<float>(pt.y - self.controlShadowPadTop());
            const bool hovGrip = (hit == ControlButtonId::None) && self.m_layoutCacheValid &&
                                 localY >= 0.0f && localY <= static_cast<float>(self.m_cachedLayoutSnap.barHeight) &&
                                 localX >= self.m_cachedLayoutSnap.gripRect.left - 4.0f &&
                                 localX <= self.m_cachedLayoutSnap.gripRect.right + 4.0f;
            const bool hovStatus = (hit == ControlButtonId::None) && self.isPointInStatusIndicator(pt);
            const bool changed = (hit != self.m_hoveredBtn) || (hovGrip != self.m_hoveredGrip) || (hovStatus != self.m_hoveredStatus);
            self.m_hoveredBtn = hit;
            self.m_hoveredGrip = hovGrip;
            self.m_hoveredStatus = hovStatus;
            if (changed) {
                self.renderControlBar();
                self.updateControlTooltip();
            }
            return 0;
        }

        case WM_MOUSELEAVE: {
            self.m_trackingMouseLeave = false;
            if (!self.m_draggingControlBar && self.m_pressedBtn == ControlButtonId::None) {
                const bool changed = (self.m_hoveredBtn != ControlButtonId::None) || self.m_hoveredGrip || self.m_hoveredStatus;
                self.m_hoveredBtn = ControlButtonId::None;
                self.m_hoveredGrip = false;
                self.m_hoveredStatus = false;
                self.hideTooltip();
                if (changed) self.renderControlBar();
            }
            return 0;
        }

        case WM_CAPTURECHANGED: {
            self.m_draggingControlBar = false;
            if (self.m_pressedBtn != ControlButtonId::None) {
                self.m_pressedBtn = ControlButtonId::None;
                self.renderControlBar();
            }
            return 0;
        }

        case WM_RBUTTONUP: {
            if (self.m_finishRequested) return 0;
            const POINT pt{GET_X_LPARAM(lParam), GET_Y_LPARAM(lParam)};
            const auto hit = self.hitTestControlButton(pt);
            if (hit == ControlButtonId::ToggleAutoScroll) {
                if (self.m_popoverVisible && self.m_popoverKind == PopoverKind::Speed) {
                    self.closePopover();
                } else {
                    self.openPopover(PopoverKind::Speed, self.m_cachedLayoutSnap.buttonRects[1]);
                }
            }
            return 0;
        }

        case WM_LBUTTONDOWN: {
            if (self.m_finishRequested) return 0;
            self.hideTooltip();
            const POINT pt{GET_X_LPARAM(lParam), GET_Y_LPARAM(lParam)};
            const auto hit = self.hitTestControlButton(pt);
            if (hit == ControlButtonId::None && self.isPointInGripOrDragBg(pt)) {
                self.closePopover();
                POINT curScreen{};
                const RECT panelRc = self.m_controlScreenRect.load();
                if (GetCursorPos(&curScreen) && panelRc.right > panelRc.left) {
                    self.m_draggingControlBar = true;
                    self.m_controlBarDragStartScreen = curScreen;
                    self.m_controlBarDragOriginPos = {panelRc.left, panelRc.top};
                    SetCapture(hwnd);
                    self.renderControlBar(true);
                }
                return 0;
            }
            if (hit == ControlButtonId::ToggleAutoScroll && ScrollCapture::instance().mode() == ScrollMode::FreePan) {
                return 0;
            }
            self.m_pressedBtn = hit;
            self.m_hoveredBtn = hit;
            if (hit != ControlButtonId::None) SetCapture(hwnd);
            self.renderControlBar();
            return 0;
        }

        case WM_LBUTTONUP: {
            if (self.m_draggingControlBar) {
                self.m_draggingControlBar = false;
                if (GetCapture() == hwnd) ReleaseCapture();
                self.m_controlBackdropCache.reset();
                self.renderControlBar(true);
                return 0;
            }
            const POINT pt{GET_X_LPARAM(lParam), GET_Y_LPARAM(lParam)};
            const auto pressed = self.m_pressedBtn;
            self.m_pressedBtn = ControlButtonId::None;
            if (GetCapture() == hwnd) ReleaseCapture();
            auto releasedOn = self.hitTestControlButton(pt, 0.0f);
            if (releasedOn != pressed && pressed != ControlButtonId::None) {
                const float releaseTol = 4.0f * self.m_dpiScale;
                if (self.hitTestControlButton(pt, releaseTol) == pressed) {
                    releasedOn = pressed;
                }
            }
            self.m_hoveredBtn = self.hitTestControlButton(pt, 0.0f);
            self.renderControlBar();
            if (pressed != ControlButtonId::None && pressed == releasedOn) {
                self.executeControlAction(releasedOn);
            }
            return 0;
        }
    }
    return DefWindowProcW(hwnd, msg, wParam, lParam);
}

}  // namespace tools3000::capture

// ─────────────────────────────────────────────────────────────────────────────
// CaptureRenderer.cpp — 截图渲染器核心生命周期、D2D/DWrite 资源、DPI、选区与尺寸信息 HUD
// ─────────────────────────────────────────────────────────────────────────────

#include "capture/CaptureRendererInternal.h"
#include "capture/CaptureModelessPinHelper.h"
#include "capture/ModelessCanvasExpandHelper.h"
#include "core/i18n/UiI18n.h"
#include "capture/TextAnnotationHelper.h"
#include "capture/MarkupCurveGeometry.h"
#include "capture/CaptureHudRimStyle.h"
#include "capture/CaptureHudPalette.h"
#include "capture/CaptureInteractionPolicy.h"
#include "capture/CaptureVectorIcons.h"
#include "capture/FloatingGlassBar.h"
#include "capture/CornerRadiusHelper.h"
#include "core/logger/Logger.h"
#include "core/utils/DWriteFontUtils.h"
#include "core/utils/DxgiMemoryTrim.h"
#include "core/utils/RuntimeCapabilities.h"
#include "core/utils/SharedGpuContext.h"
#include "core/utils/WinUtils.h"
#include "core/config/ConfigManager.h"
#include "core/utils/ThemeUtils.h"
#include "capture/CaptureHistory.h"
#include "capture/CaptureDropdownMenu.h"
#include "capture/CaptureToolbarLayout.h"
#include "capture/HudAvoidanceEngine.h"
#include "capture/ShortcutHintOverlay.h"
#include "capture/ScrollCaptureEditorOverlay.h"
#include "capture/MarkupBaseHelper.h"
#include "capture/MarkupTransform2D.h"
#include "capture/NumberBadgeFormatter.h"
#include "capture/NumberBadgeMetrics.h"
#include "ui/ToastStyle.h"
#include <d2d1_1.h>
#include <format>
#include <algorithm>
#include <cmath>
#include <utility>
#include <opencv2/imgproc.hpp>
#include <dxgi.h>

using namespace Microsoft::WRL;

namespace tools3000::capture {

using namespace renderer_detail;

#pragma comment(lib, "d2d1.lib")
#pragma comment(lib, "dxgi.lib")
#pragma comment(lib, "dwrite.lib")
#pragma comment(lib, "windowscodecs.lib")

namespace renderer_detail {

bool isCaptureUiChinese() {
    return tools3000::core::isUiLanguageChinese();
}

void rgbToHsl(int r, int g, int b, int& h, int& s, int& l) {
    float rf = r / 255.0f, gf = g / 255.0f, bf = b / 255.0f;
    float maxVal = std::max({rf, gf, bf}), minVal = std::min({rf, gf, bf});
    float delta = maxVal - minVal;
    float lf = (maxVal + minVal) * 0.5f;
    float sf = 0.0f, hf = 0.0f;
    if (delta > 1e-5f) {
        sf = lf > 0.5f ? delta / (2.0f - maxVal - minVal) : delta / (maxVal + minVal);
        if (maxVal == rf) {
            hf = (gf - bf) / delta + (gf < bf ? 6.0f : 0.0f);
        } else if (maxVal == gf) {
            hf = (bf - rf) / delta + 2.0f;
        } else {
            hf = (rf - gf) / delta + 4.0f;
        }
        hf /= 6.0f;
    }
    h = static_cast<int>(std::round(hf * 360.0f)) % 360;
    s = static_cast<int>(std::round(sf * 100.0f));
    l = static_cast<int>(std::round(lf * 100.0f));
}

void rgbToHsv(int r, int g, int b, int& h, int& s, int& v) {
    float rf = r / 255.0f, gf = g / 255.0f, bf = b / 255.0f;
    float maxVal = std::max({rf, gf, bf}), minVal = std::min({rf, gf, bf});
    float delta = maxVal - minVal;
    float vf = maxVal;
    float sf = maxVal > 1e-5f ? delta / maxVal : 0.0f;
    float hf = 0.0f;
    if (delta > 1e-5f) {
        if (maxVal == rf) {
            hf = (gf - bf) / delta + (gf < bf ? 6.0f : 0.0f);
        } else if (maxVal == gf) {
            hf = (bf - rf) / delta + 2.0f;
        } else {
            hf = (rf - gf) / delta + 4.0f;
        }
        hf /= 6.0f;
    }
    h = static_cast<int>(std::round(hf * 360.0f)) % 360;
    s = static_cast<int>(std::round(sf * 100.0f));
    v = static_cast<int>(std::round(vf * 100.0f));
}

void rgbToCmyk(int r, int g, int b, int& c, int& m, int& y, int& k) {
    float rf = r / 255.0f, gf = g / 255.0f, bf = b / 255.0f;
    float kf = 1.0f - std::max({rf, gf, bf});
    if (kf < 1.0f - 1e-5f) {
        c = static_cast<int>(std::round((1.0f - rf - kf) / (1.0f - kf) * 100.0f));
        m = static_cast<int>(std::round((1.0f - gf - kf) / (1.0f - kf) * 100.0f));
        y = static_cast<int>(std::round((1.0f - bf - kf) / (1.0f - kf) * 100.0f));
    } else {
        c = m = y = 0;
    }
    k = static_cast<int>(std::round(kf * 100.0f));
}


std::vector<ColorFormatEntry> getAllColorFormats(int r, int g, int b) {
    int hslH, hslS, hslL;
    rgbToHsl(r, g, b, hslH, hslS, hslL);

    int hsvH, hsvS, hsvV;
    rgbToHsv(r, g, b, hsvH, hsvS, hsvV);

    int cmykC, cmykM, cmykY, cmykK;
    rgbToCmyk(r, g, b, cmykC, cmykM, cmykY, cmykK);

    uint32_t decVal = ((r & 0xFF) << 16) | ((g & 0xFF) << 8) | (b & 0xFF);

    std::vector<ColorFormatEntry> list;
    list.push_back({
        ColorFormatType::HEX, L"HEX",
        std::format(L"#{:02X}{:02X}{:02X}", r, g, b),
        std::format("#{:02X}{:02X}{:02X}", r, g, b)
    });
    list.push_back({
        ColorFormatType::RGB, L"RGB",
        std::format(L"rgb({}, {}, {})", r, g, b),
        std::format("rgb({}, {}, {})", r, g, b)
    });
    list.push_back({
        ColorFormatType::RGBA, L"RGBA",
        std::format(L"rgba({}, {}, {}, 1.0)", r, g, b),
        std::format("rgba({}, {}, {}, 1.0)", r, g, b)
    });
    list.push_back({
        ColorFormatType::HEX_0x, L"0xHEX",
        std::format(L"0x{:02X}{:02X}{:02X}", r, g, b),
        std::format("0x{:02X}{:02X}{:02X}", r, g, b)
    });
    list.push_back({
        ColorFormatType::HSL, L"HSL",
        std::format(L"hsl({}, {}%, {}%)", hslH, hslS, hslL),
        std::format("hsl({}, {}%, {}%)", hslH, hslS, hslL)
    });
    list.push_back({
        ColorFormatType::HSV, L"HSV",
        std::format(L"hsv({}, {}%, {}%)", hsvH, hsvS, hsvV),
        std::format("hsv({}, {}%, {}%)", hsvH, hsvS, hsvV)
    });
    list.push_back({
        ColorFormatType::CMYK, L"CMYK",
        std::format(L"{}%, {}%, {}%, {}%", cmykC, cmykM, cmykY, cmykK),
        std::format("cmyk({}%, {}%, {}%, {}%)", cmykC, cmykM, cmykY, cmykK)
    });
    list.push_back({
        ColorFormatType::DEC, L"DEC",
        std::format(L"{}", decVal),
        std::format("{}", decVal)
    });

    return list;
}

ColorFormatEntry formatSingleColorFormat(ColorFormatType type, int r, int g, int b) {
    switch (type) {
        case ColorFormatType::RGB:
            return {ColorFormatType::RGB, L"RGB",
                    std::format(L"rgb({}, {}, {})", r, g, b),
                    std::format("rgb({}, {}, {})", r, g, b)};
        case ColorFormatType::RGBA:
            return {ColorFormatType::RGBA, L"RGBA",
                    std::format(L"rgba({}, {}, {}, 1.0)", r, g, b),
                    std::format("rgba({}, {}, {}, 1.0)", r, g, b)};
        case ColorFormatType::HEX_0x:
            return {ColorFormatType::HEX_0x, L"0xHEX",
                    std::format(L"0x{:02X}{:02X}{:02X}", r, g, b),
                    std::format("0x{:02X}{:02X}{:02X}", r, g, b)};
        case ColorFormatType::HSL: {
            int h = 0, s = 0, l = 0;
            rgbToHsl(r, g, b, h, s, l);
            return {ColorFormatType::HSL, L"HSL",
                    std::format(L"hsl({}, {}%, {}%)", h, s, l),
                    std::format("hsl({}, {}%, {}%)", h, s, l)};
        }
        case ColorFormatType::HSV: {
            int h = 0, s = 0, v = 0;
            rgbToHsv(r, g, b, h, s, v);
            return {ColorFormatType::HSV, L"HSV",
                    std::format(L"hsv({}, {}%, {}%)", h, s, v),
                    std::format("hsv({}, {}%, {}%)", h, s, v)};
        }
        case ColorFormatType::CMYK: {
            int c = 0, m = 0, y = 0, k = 0;
            rgbToCmyk(r, g, b, c, m, y, k);
            return {ColorFormatType::CMYK, L"CMYK",
                    std::format(L"{}%, {}%, {}%, {}%", c, m, y, k),
                    std::format("cmyk({}%, {}%, {}%, {}%)", c, m, y, k)};
        }
        case ColorFormatType::DEC: {
            const uint32_t decVal = ((r & 0xFF) << 16) | ((g & 0xFF) << 8) | (b & 0xFF);
            return {ColorFormatType::DEC, L"DEC",
                    std::format(L"{}", decVal),
                    std::format("{}", decVal)};
        }
        case ColorFormatType::HEX:
        default:
            return {ColorFormatType::HEX, L"HEX",
                    std::format(L"#{:02X}{:02X}{:02X}", r, g, b),
                    std::format("#{:02X}{:02X}{:02X}", r, g, b)};
    }
}

void drawNumberBadgePreviewD2D(
    ID2D1RenderTarget* rt, ID2D1Factory* d2dFactory, ID2D1Brush* fallbackBrush,
    IDWriteTextFormat* largeFmt, IDWriteTextFormat* mediumFmt,
    IDWriteTextFormat* smallFmt, IDWriteTextFormat* infoFmt,
    const CaptureState& state, float x1, float y1, float x2, float y2,
    bool drawLeaderArrow, float alphaMultiplier) {
    if (!rt) return;
    const float baseDpi = (state.dpiScale > 0.0f) ? state.dpiScale : 1.0f;
    const float sizeFactor = resolveNumberSizeScale(static_cast<float>(state.currentStrokeWidth), state.currentNumberSizeScale);
    const float scale = baseDpi * sizeFactor;
    const float radius = kNumberBadgeBaseRadiusPx * scale;
    const float dist = drawLeaderArrow ? std::hypot(x2 - x1, y2 - y1) : 0.0f;
    const float effAlpha = std::clamp(((state.currentColor.a > 0) ? (state.currentColor.a / 255.0f) : 1.0f) * alphaMultiplier, 0.0f, 1.0f);
    if (effAlpha <= 0.001f) return;

    const float lum = (0.299f * state.currentColor.r + 0.587f * state.currentColor.g + 0.114f * state.currentColor.b) / 255.0f;
    const bool isBright = lum > 0.72f;
    const bool hideLabel = state.currentNumberHideLabel;
    const bool numberFillOn = (state.currentTool == MarkupTool::Number)
        ? state.currentFillMode
        : state.fillModeForTool(MarkupTool::Number);
    const NumberBadgeRenderStyle style = resolveNumberBadgeRenderStyle(numberFillOn, hideLabel);

    ComPtr<ID2D1SolidColorBrush> accentBrush, ringBrush, badgeTextBrush;
    rt->CreateSolidColorBrush(
        D2D1::ColorF(state.currentColor.r / 255.0f, state.currentColor.g / 255.0f, state.currentColor.b / 255.0f, effAlpha),
        accentBrush.GetAddressOf());
    if (style.fillInterior) {
        if (style.drawSolidInnerRing) {
            rt->CreateSolidColorBrush(
                isBright ? D2D1::ColorF(15.0f / 255.0f, 23.0f / 255.0f, 42.0f / 255.0f, 0.30f * effAlpha)
                         : D2D1::ColorF(1.0f, 1.0f, 1.0f, 0.86f * effAlpha),
                ringBrush.GetAddressOf());
        }
        rt->CreateSolidColorBrush(
            isBright ? D2D1::ColorF(15.0f / 255.0f, 23.0f / 255.0f, 42.0f / 255.0f, effAlpha)
                     : D2D1::ColorF(1.0f, 1.0f, 1.0f, effAlpha),
            badgeTextBrush.GetAddressOf());
    } else {
        // 空心模式 100% 透明中空：严禁创建或填充内部白底/深底画刷，居中数字与外环同色
        badgeTextBrush = accentBrush;
    }

    const int curNum = state.markup.currentNumber(state.currentNumberFormat);
    const std::wstring numStr = hideLabel ? std::wstring() : formatNumberBadgeLabel(curNum, state.currentNumberFormat);
    float halfW = radius;
    if (!hideLabel && state.currentNumberShape == NumberBadgeShape::RoundedSquare && numStr.size() > 1) {
        halfW = radius + static_cast<float>(numStr.size() - 1) * 4.8f * scale;
    }

    if (drawLeaderArrow && dist >= 10.0f * baseDpi) {
        ID2D1Brush* arrowBrush = accentBrush ? static_cast<ID2D1Brush*>(accentBrush.Get()) : fallbackBrush;
        if (arrowBrush) {
            const double angle = std::atan2(y2 - y1, x2 - x1);
            const float numStrokeW = (std::max)(2.0f, 2.2f * scale);
            double headLen = (std::min)(dist * 0.45, (std::max)(11.0 * static_cast<double>(scale), 4.2 * numStrokeW));
            const double cA = std::cos(angle), sA = std::sin(angle), nX = -sA, nY = cA, arrowHalfW = headLen * 0.45;
            const D2D1_POINT_2F basePt = D2D1::Point2F(static_cast<float>(x2 - headLen * cA), static_cast<float>(y2 - headLen * sA));
            const double startReach = (state.currentNumberShape == NumberBadgeShape::RoundedSquare)
                ? std::hypot(halfW * cA, radius * sA) : static_cast<double>(radius);
            rt->DrawLine(D2D1::Point2F(static_cast<float>(x1 + startReach * cA), static_cast<float>(y1 + startReach * sA)),
                         basePt, arrowBrush, numStrokeW);
            ComPtr<ID2D1PathGeometry> headGeo;
            if (d2dFactory && SUCCEEDED(d2dFactory->CreatePathGeometry(headGeo.GetAddressOf())) && headGeo) {
                ComPtr<ID2D1GeometrySink> sink;
                if (SUCCEEDED(headGeo->Open(sink.GetAddressOf())) && sink) {
                    sink->BeginFigure(D2D1::Point2F(x2, y2), D2D1_FIGURE_BEGIN_FILLED);
                    sink->AddLine(D2D1::Point2F(static_cast<float>(basePt.x + arrowHalfW * nX), static_cast<float>(basePt.y + arrowHalfW * nY)));
                    sink->AddLine(D2D1::Point2F(static_cast<float>(basePt.x - arrowHalfW * nX), static_cast<float>(basePt.y - arrowHalfW * nY)));
                    sink->EndFigure(D2D1_FIGURE_END_CLOSED);
                    sink->Close();
                    rt->FillGeometry(headGeo.Get(), arrowBrush);
                }
            }
        }
    }

    if (accentBrush) {
        const float hollowStrokeW = resolveNumberHollowStrokeWidth(scale, hideLabel);
        if (state.currentNumberShape == NumberBadgeShape::RoundedSquare) {
            const float boxRad = (std::max)(5.5f * scale, radius * 0.42f);
            if (style.fillInterior) {
                const auto sq = D2D1::RoundedRect(D2D1::RectF(x1 - halfW, y1 - radius, x1 + halfW, y1 + radius), boxRad, boxRad);
                rt->FillRoundedRectangle(sq, accentBrush.Get());
                if (style.drawSolidInnerRing && ringBrush) rt->DrawRoundedRectangle(sq, ringBrush.Get(), 1.2f * scale);
            } else if (style.drawHollowOutline) {
                const float inset = hollowStrokeW * 0.5f;
                const float shw = (std::max)(0.5f, halfW - inset), sr = (std::max)(0.5f, radius - inset);
                const float srad = (std::max)(1.0f, boxRad - inset);
                rt->DrawRoundedRectangle(D2D1::RoundedRect(D2D1::RectF(x1 - shw, y1 - sr, x1 + shw, y1 + sr), srad, srad),
                                         accentBrush.Get(), hollowStrokeW);
            }
        } else if (style.fillInterior) {
            rt->FillEllipse(D2D1::Ellipse(D2D1::Point2F(x1, y1), radius, radius), accentBrush.Get());
            if (style.drawSolidInnerRing && ringBrush) {
                const float innerR = (std::max)(0.5f, radius - 1.0f * scale);
                rt->DrawEllipse(D2D1::Ellipse(D2D1::Point2F(x1, y1), innerR, innerR), ringBrush.Get(), 1.5f * scale);
            }
        } else if (style.drawHollowOutline) {
            const float drawR = (std::max)(0.5f, radius - hollowStrokeW * 0.5f);
            rt->DrawEllipse(D2D1::Ellipse(D2D1::Point2F(x1, y1), drawR, drawR), accentBrush.Get(), hollowStrokeW);
        }
    }

    if (!hideLabel && badgeTextBrush && !numStr.empty()) {
        IDWriteTextFormat* badgeFmt = (numStr.size() >= 3) ? smallFmt : (numStr.size() == 2 ? mediumFmt : largeFmt);
        if (!badgeFmt) badgeFmt = infoFmt;
        if (badgeFmt) {
            const float safeSize = (std::max)(kNumberBadgeMinScale, sizeFactor);
            const float baseR = kNumberBadgeBaseRadiusPx * baseDpi;
            const float baseHalfW = halfW / safeSize;
            D2D1_MATRIX_3X2_F savedTx{};
            rt->GetTransform(&savedTx);
            if (std::abs(safeSize - 1.0f) > 0.005f) {
                rt->SetTransform(D2D1::Matrix3x2F::Scale(safeSize, safeSize, D2D1::Point2F(x1, y1)) * savedTx);
            }
            TextFormatScope badgeScope(badgeFmt, DWRITE_TEXT_ALIGNMENT_CENTER, DWRITE_PARAGRAPH_ALIGNMENT_CENTER, DWRITE_WORD_WRAPPING_NO_WRAP);
            rt->DrawTextW(numStr.c_str(), static_cast<UINT32>(numStr.size()), badgeFmt,
                          D2D1::RectF(x1 - baseHalfW, y1 - baseR - 0.5f * baseDpi, x1 + baseHalfW, y1 + baseR - 0.5f * baseDpi),
                          badgeTextBrush.Get());
            if (std::abs(safeSize - 1.0f) > 0.005f) rt->SetTransform(savedTx);
        }
    }
}

void drawNumberGhostCursorPreviewD2D(
    ID2D1RenderTarget* rt, ID2D1Factory* d2dFactory, ID2D1Brush* fallbackBrush,
    IDWriteTextFormat* largeFmt, IDWriteTextFormat* mediumFmt,
    IDWriteTextFormat* smallFmt, IDWriteTextFormat* infoFmt,
    const D2D1_RECT_F& selectionRect, const CaptureState& state) {
    if (!rt || !state.isMarkupToolActive || state.currentTool != MarkupTool::Number) return;

    const auto ovState = state.state.load();
    NumberGhostCursorContext ctx{};
    ctx.isNumberToolActive = true;
    ctx.isSelectionReady =
        (ovState == OverlayState::Selected || ovState == OverlayState::Marking) &&
        state.mode != OverlayMode::RecordRegion &&
        (selectionRect.right - selectionRect.left >= 4.0f) && (selectionRect.bottom - selectionRect.top >= 4.0f);
    ctx.isBusyInteracting =
        state.dragging || state.isMarking || state.isManipulating ||
        state.isAdjustingSelection || state.isAdjustingCornerRadius ||
        state.isDraggingToolbar || state.isErasingStroke || state.isSelectingText ||
        state.sizeInlineEdit.active || state.isDraggingModelessPin ||
        state.pressedToolbarButton.active || state.collage.active() ||
        (state.activeElement && state.activeElement->isEditing) ||
        (state.isLongImageMode() && state.longCanvas.dragMode != CaptureState::LongCanvasDragMode::None);
    ctx.hasOpenPopupOrMenu =
        state.isSizeMenuOpen || state.aspectRatioPopup.visible || state.dropdownMenu.type != DropdownType::None ||
        state.stylePopover.type != StylePopoverType::None || state.sliderPopup.type != SliderPopupType::None ||
        state.openSubmenu != SubmenuType::None || state.toolbarCustomizer.visible;
    if (!ctx.isSelectionReady || ctx.isBusyInteracting || ctx.hasOpenPopupOrMenu) return;

    const float scrX = static_cast<float>(state.currentCursor.x);
    const float scrY = static_cast<float>(state.currentCursor.y);
    const D2D1_POINT_2F docPt = state.screenToDoc(scrX, scrY);
    const auto inScreenRect = [&](const D2D1_RECT_F& rc) noexcept {
        return rc.right > rc.left && rc.bottom > rc.top &&
               scrX >= rc.left && scrX <= rc.right && scrY >= rc.top && scrY <= rc.bottom;
    };

    ctx.isCursorInSelection =
        docPt.x >= selectionRect.left && docPt.x <= selectionRect.right &&
        docPt.y >= selectionRect.top && docPt.y <= selectionRect.bottom &&
        (!state.isLongImageMode() || inScreenRect(state.longCanvas.stageRect));
    ctx.isCursorOverUiChrome =
        inScreenRect(state.primaryToolbarRect) || inScreenRect(state.secondaryToolbarRect) ||
        inScreenRect(state.selectionSideRect) || inScreenRect(state.sizeHudRect) ||
        (!state.detectedQrText.empty() && inScreenRect(state.qrChipRect)) ||
        (state.qrResultPopup.visible && inScreenRect(state.qrResultPopup.panelRect)) ||
        (state.historyMode && inScreenRect(state.historyRecall.panelRect)) ||
        (state.isLongImageMode() && (inScreenRect(state.longCanvas.topHeaderRect) || inScreenRect(state.longCanvas.minimapPanelRect)));
    if (!ctx.isCursorInSelection || ctx.isCursorOverUiChrome) return;

    const D2D1_RECT_F scrSel = state.docRectToScreen(selectionRect);
    const float dpiScale = std::clamp(state.dpiScale > 0.0f ? state.dpiScale : 1.0f, 1.0f, 5.0f);
    const float hw = 9.0f * dpiScale;
    const float selW = scrSel.right - scrSel.left, selH = scrSel.bottom - scrSel.top;
    bool overSelHandle = false;
    if (state.isLongImageMode()) {
        const float zoom = (std::max)(0.05f, state.longCanvas.zoom);
        overSelHandle =
            (CornerRadiusHelper::canShowHandles(selW, selH, dpiScale, 64.0f) &&
             CornerRadiusHelper::hitTestHandlesForPixelRadius(
                 scrSel.left, scrSel.top, scrSel.right, scrSel.bottom,
                 state.effectiveCornerRadius() * zoom, scrX, scrY, dpiScale, 11.0f * dpiScale, false) >= 0) ||
            (scrX >= scrSel.left - hw && scrX <= scrSel.right + hw &&
             (std::abs(scrY - scrSel.top) <= 10.5f * dpiScale || std::abs(scrY - scrSel.bottom) <= 10.5f * dpiScale)) ||
            (scrY >= scrSel.top - hw && scrY <= scrSel.bottom + hw &&
             (std::abs(scrX - scrSel.left) <= 7.5f * dpiScale || std::abs(scrX - scrSel.right) <= 7.5f * dpiScale));
    } else {
        overSelHandle =
            (CornerRadiusHelper::canShowHandles(selW, selH, dpiScale, 64.0f) &&
             CornerRadiusHelper::hitTestHandles(
                 scrSel.left, scrSel.top, scrSel.right, scrSel.bottom,
                 state.effectiveCornerRadius(), scrX, scrY, dpiScale, 11.0f * dpiScale, false) >= 0) ||
            isPointOnSelectionEightHandles(scrX, scrY, scrSel.left, scrSel.top, scrSel.right, scrSel.bottom, hw);
    }
    ctx.isCursorOverSelectionHandle = overSelHandle;
    if (ctx.isCursorOverSelectionHandle) return;

    const cv::Point localPt(static_cast<int>(std::lround(docPt.x - selectionRect.left)),
                            static_cast<int>(std::lround(docPt.y - selectionRect.top)));
    const float handleScale = state.resolveMarkupHandleScale();
    ctx.isCursorOverMarkupElement =
        (state.activeElement && state.activeElement->isActive &&
         state.activeElement->hitTestEx(localPt, 5, handleScale) != HitArea::None) ||
        (state.markup.elementCount() > 0 && state.markup.getElementAtEx(localPt, 5, handleScale).element != nullptr);
    if (!shouldShowNumberGhostCursor(ctx)) return;

    rt->PushAxisAlignedClip(selectionRect, D2D1_ANTIALIAS_MODE_PER_PRIMITIVE);
    drawNumberBadgePreviewD2D(
        rt, d2dFactory, fallbackBrush, largeFmt, mediumFmt, smallFmt, infoFmt,
        state, docPt.x, docPt.y, docPt.x, docPt.y, false, kNumberGhostCursorOpacity);
    rt->PopAxisAlignedClip();
}


} // namespace renderer_detail

D2D1_SIZE_F CaptureRenderer::measureText(const std::wstring& text, IDWriteTextFormat* format, float maxWidth, float maxHeight) const {
    if (!m_dwriteFactory || text.empty()) return D2D1::SizeF(0.0f, 0.0f);
    IDWriteTextFormat* fmt = format ? format : m_infoTextFormat.Get();
    if (!fmt) return D2D1::SizeF(0.0f, 0.0f);

    Microsoft::WRL::ComPtr<IDWriteTextLayout> layout;
    if (SUCCEEDED(m_dwriteFactory->CreateTextLayout(
            text.c_str(), static_cast<UINT32>(text.size()), fmt,
            maxWidth, maxHeight, layout.GetAddressOf())) && layout) {
        DWRITE_TEXT_METRICS m{};
        if (SUCCEEDED(layout->GetMetrics(&m))) {
            return D2D1::SizeF(m.widthIncludingTrailingWhitespace, m.height);
        }
    }
    return D2D1::SizeF(static_cast<float>(text.size()) * 12.0f, 18.0f);
}

bool CaptureRenderer::initialize(
    HWND hwnd,
    CaptureState& state,
    bool useLayeredPerPixelAlpha,
    bool useTransparentComposition) {
    releaseWindowResources();
    m_hwnd = hwnd;
    m_useLayeredDcTarget = useLayeredPerPixelAlpha;
    m_transparentComposition = (!useLayeredPerPixelAlpha && useTransparentComposition);
    m_displayRefreshHz = renderer_detail::queryMonitorRefreshHz(hwnd);
    if (createRenderResources(state)) {
        createSharedHotBrushes();
        return true;
    }
    releaseWindowResources();
    return false;
}

void CaptureRenderer::shutdown() {
    releaseWindowResources();
    m_dwriteFactory.Reset();
    m_d2dFactory.Reset();
}

void CaptureRenderer::applyThemeColors() {
    if (!m_renderTarget) return;

    if (m_themeColorsInitialized &&
        m_infoBgBrush && m_infoTextBrush &&
        m_borderBrush && m_crosshairBrush && m_windowHighlightBrush) {
        return;
    }

    const auto pal = FloatingGlassBar::resolveThemePalette();
    const bool prevDark = m_cachedHudDark;
    m_cachedThemePalette = pal;

    // 明暗切换或浮层风格/材质切换为实底时立即清理旧走廊背板，杜绝跨明暗误用背板
    if (m_blurredBackdropBitmap) {
        const auto caps = tools3000::core::RuntimeCapabilities::instance().snapshot();
        const auto& cfg = tools3000::core::ConfigManager::instance();
        const bool frostedAllowed = FloatingGlassBar::shouldUseFrostedBackdrop(
            cfg.get<std::string>("/capture/floatingOverlayStyle", "solid"),
            cfg.get<std::string>("/general/surfaceMaterial", "mica"),
            caps.highContrast,
            caps.transparencyEnabled);
        if (!frostedAllowed || pal.isDark != prevDark) {
            m_blurredBackdropBitmap.Reset();
        }
    }

    m_renderTarget->CreateSolidColorBrush(pal.panelBg, m_infoBgBrush.ReleaseAndGetAddressOf());
    m_renderTarget->CreateSolidColorBrush(pal.primaryText, m_infoTextBrush.ReleaseAndGetAddressOf());

    m_renderTarget->CreateSolidColorBrush(
        D2D1::ColorF(1.0f, 1.0f, 1.0f, 0.96f),
        m_borderBrush.ReleaseAndGetAddressOf()
    );
    m_renderTarget->CreateSolidColorBrush(
        D2D1::ColorF(1.0f, 1.0f, 1.0f, 0.62f),
        m_crosshairBrush.ReleaseAndGetAddressOf()
    );
    m_renderTarget->CreateSolidColorBrush(
        D2D1::ColorF(1.0f, 1.0f, 1.0f, 0.22f),
        m_windowHighlightBrush.ReleaseAndGetAddressOf()
    );
    m_cachedHudDark = pal.isDark;
    m_themeColorsInitialized = true;
}

bool CaptureRenderer::createRenderResources(CaptureState& state) {
    HRESULT hr = S_OK;

    if (!m_d2dFactory) {
        hr = tools3000::core::gpu::acquireSharedD2DFactory(m_d2dFactory.GetAddressOf());
        if (FAILED(hr) || !m_d2dFactory) return false;
    }

    if (!m_dwriteFactory) {
        hr = DWriteCreateFactory(
            DWRITE_FACTORY_TYPE_SHARED, __uuidof(IDWriteFactory),
            reinterpret_cast<IUnknown**>(m_dwriteFactory.GetAddressOf()));
        if (FAILED(hr)) return false;
    }

    if (!updateDpiScale(state.dpiScale)) return false;

    RECT rc{};
    GetClientRect(m_hwnd, &rc);
    const int clientW = (std::max)(1L, rc.right - rc.left);
    const int clientH = (std::max)(1L, rc.bottom - rc.top);

    if (m_d2dDeviceContext) {
        m_d2dDeviceContext->SetTarget(nullptr);
    }
    if (m_singleDcompVisual) {
        (void)m_singleDcompVisual->SetContent(nullptr);
    }
    if (m_singleDcompTarget) {
        (void)m_singleDcompTarget->SetRoot(nullptr);
    }
    if ((m_singleDcompVisual || m_singleDcompTarget) && m_dcompDevice) {
        (void)m_dcompDevice->Commit();
    }
    m_singleDcompVisual.Reset();
    m_singleDcompTarget.Reset();
    m_dcompDevice.Reset();
    m_swapChainTarget.Reset();
    m_d2dDeviceContext.Reset();
    m_swapChain.Reset();
    m_renderTarget.Reset();
    m_hwndRenderTarget.Reset();
    m_dcRenderTarget.Reset();
    m_checkerTileBrush.Reset();
    m_checkerTileBitmap.Reset();
    m_checkerTileValid = false;
    m_debugDirtyStrokeBrush.Reset();
    m_debugDirtyFillBrush.Reset();
    m_activeBackendName.clear();
    m_firstPresentLogged = false;
    m_isSoftwareAdapter = false;
    invalidateToolbarDragSceneCache();

    if (m_useLayeredDcTarget) {
        const auto dcProps = D2D1::RenderTargetProperties(
            D2D1_RENDER_TARGET_TYPE_DEFAULT,
            D2D1::PixelFormat(DXGI_FORMAT_B8G8R8A8_UNORM, D2D1_ALPHA_MODE_PREMULTIPLIED),
            0.0f, 0.0f,
            D2D1_RENDER_TARGET_USAGE_NONE,
            D2D1_FEATURE_LEVEL_DEFAULT);
        hr = m_d2dFactory->CreateDCRenderTarget(&dcProps, m_dcRenderTarget.GetAddressOf());
        if (FAILED(hr) || !m_dcRenderTarget) {
            LOG_ERROR("CaptureRenderer: CreateDCRenderTarget failed (hr=0x{:08X})", static_cast<unsigned>(hr));
            return false;
        }
        m_renderTarget = m_dcRenderTarget;
        m_renderTarget->SetDpi(96.0f, 96.0f);
        // 透明预乘表面强制灰度抗锯齿，杜绝 ClearType 次像素写入 0-alpha 破洞
        m_renderTarget->SetTextAntialiasMode(D2D1_TEXT_ANTIALIAS_MODE_GRAYSCALE);
        m_activeBackendName = "layered_dc";
        m_isSoftwareAdapter = true;
        if (!ensureLayeredSurface(clientW, clientH)) {
            return false;
        }
    } else {
        // 现代 Direct2D 1.1 + DirectComposition 合成管线（与 Win11 Snipping Tool 同源）：
        // 1. 彻底淘汰裸全屏 CreateSwapChainForHwnd(FLIP_DISCARD)，100% 免疫 Win11 26H2 + NVIDIA DirectFlip/MPO 黑屏；
        // 2. 进程级复用共享 ID2D1Factory1 / ID3D11Device / IDCompositionDevice，0 内核 Event 句柄泄漏、0 驱动内存膨胀；
        // 3. 硬件/DirectComposition 不可用或用户显式选择 Software 模式时，由标准无 WS_EX_NOREDIRECTIONBITMAP 窗口
        //    直走软件 ID2D1HwndRenderTarget，100% 兜底可见。
        const bool hasNoRedir =
            m_hwnd && ((GetWindowLongPtrW(m_hwnd, GWL_EXSTYLE) & WS_EX_NOREDIRECTIONBITMAP) != 0);
        const bool allowDcomp =
            hasNoRedir && (m_rendererPreference != CaptureOverlayRendererPreference::Software);

        bool swapChainReady = false;
        if (allowDcomp) {
            ComPtr<ID3D11Device> d3dDev;
            ComPtr<ID3D11DeviceContext> d3dCtx;
            ComPtr<ID2D1Device> d2dDev;
            ComPtr<IDXGIFactory2> dxgiFac;
            ComPtr<IDCompositionDevice> dcompDev;
            if (SUCCEEDED(tools3000::core::gpu::acquireSharedD2DDevice(
                    d3dDev.GetAddressOf(), d3dCtx.GetAddressOf(),
                    d2dDev.GetAddressOf(), dxgiFac.GetAddressOf())) &&
                d3dDev && d2dDev && dxgiFac &&
                SUCCEEDED(tools3000::core::gpu::acquireSharedDCompositionDevice(dcompDev.GetAddressOf())) &&
                dcompDev) {
                struct Attempt {
                    DXGI_SWAP_EFFECT swapEffect;
                    DXGI_ALPHA_MODE alphaMode;
                };
                constexpr Attempt kOpaqueAttempts[] = {
                    {DXGI_SWAP_EFFECT_FLIP_SEQUENTIAL, DXGI_ALPHA_MODE_IGNORE},
                    {DXGI_SWAP_EFFECT_FLIP_SEQUENTIAL, DXGI_ALPHA_MODE_PREMULTIPLIED},
                    {DXGI_SWAP_EFFECT_FLIP_DISCARD,    DXGI_ALPHA_MODE_PREMULTIPLIED},
                };
                constexpr Attempt kTransparentAttempts[] = {
                    {DXGI_SWAP_EFFECT_FLIP_SEQUENTIAL, DXGI_ALPHA_MODE_PREMULTIPLIED},
                    {DXGI_SWAP_EFFECT_FLIP_DISCARD,    DXGI_ALPHA_MODE_PREMULTIPLIED},
                };
                const Attempt* attempts = m_transparentComposition ? kTransparentAttempts : kOpaqueAttempts;
                const size_t attemptCount = m_transparentComposition
                    ? (sizeof(kTransparentAttempts) / sizeof(kTransparentAttempts[0]))
                    : (sizeof(kOpaqueAttempts) / sizeof(kOpaqueAttempts[0]));

                ComPtr<IDXGISwapChain1> sc;
                DXGI_SWAP_CHAIN_DESC1 chosenDesc{};
                hr = E_FAIL;
                for (size_t idx = 0; idx < attemptCount; ++idx) {
                    const auto& attempt = attempts[idx];
                    DXGI_SWAP_CHAIN_DESC1 scd{};
                    scd.Width = static_cast<UINT>(clientW);
                    scd.Height = static_cast<UINT>(clientH);
                    scd.Format = DXGI_FORMAT_B8G8R8A8_UNORM;
                    scd.Stereo = FALSE;
                    scd.SampleDesc.Count = 1;
                    scd.SampleDesc.Quality = 0;
                    scd.BufferUsage = DXGI_USAGE_RENDER_TARGET_OUTPUT;
                    scd.BufferCount = 2;
                    scd.Scaling = DXGI_SCALING_STRETCH;
                    scd.SwapEffect = attempt.swapEffect;
                    scd.AlphaMode = attempt.alphaMode;
                    hr = dxgiFac->CreateSwapChainForComposition(
                        d3dDev.Get(), &scd, nullptr, sc.ReleaseAndGetAddressOf());
                    if (SUCCEEDED(hr) && sc) {
                        chosenDesc = scd;
                        break;
                    }
                }

                if (SUCCEEDED(hr) && sc) {
                    ComPtr<IDCompositionTarget> target;
                    ComPtr<IDCompositionVisual> visual;
                    ComPtr<ID2D1DeviceContext> dc;
                    ComPtr<IDXGISurface> backBuffer;
                    ComPtr<ID2D1Bitmap1> targetBmp;
                    const D2D1_ALPHA_MODE d2dAlpha =
                        multi_monitor_policy::resolveD2DAlphaModeForSwapChain(chosenDesc.AlphaMode);
                    if (SUCCEEDED(hr = dcompDev->CreateTargetForHwnd(m_hwnd, TRUE, target.GetAddressOf())) && target &&
                        SUCCEEDED(hr = dcompDev->CreateVisual(visual.GetAddressOf())) && visual &&
                        SUCCEEDED(hr = visual->SetContent(sc.Get())) &&
                        SUCCEEDED(hr = target->SetRoot(visual.Get())) &&
                        SUCCEEDED(hr = dcompDev->Commit()) &&
                        SUCCEEDED(hr = d2dDev->CreateDeviceContext(D2D1_DEVICE_CONTEXT_OPTIONS_NONE, dc.GetAddressOf())) && dc &&
                        SUCCEEDED(hr = sc->GetBuffer(0, IID_PPV_ARGS(backBuffer.GetAddressOf()))) && backBuffer &&
                        SUCCEEDED(hr = dc->CreateBitmapFromDxgiSurface(
                            backBuffer.Get(),
                            D2D1::BitmapProperties1(
                                D2D1_BITMAP_OPTIONS_TARGET | D2D1_BITMAP_OPTIONS_CANNOT_DRAW,
                                D2D1::PixelFormat(DXGI_FORMAT_B8G8R8A8_UNORM, d2dAlpha),
                                96.0f, 96.0f),
                            targetBmp.GetAddressOf())) && targetBmp) {
                        dc->SetTarget(targetBmp.Get());
                        dc->SetDpi(96.0f, 96.0f);
                        dc->SetTextAntialiasMode(
                            d2dAlpha == D2D1_ALPHA_MODE_PREMULTIPLIED
                                ? D2D1_TEXT_ANTIALIAS_MODE_GRAYSCALE
                                : D2D1_TEXT_ANTIALIAS_MODE_DEFAULT);
                        m_dcompDevice = std::move(dcompDev);
                        m_singleDcompTarget = std::move(target);
                        m_singleDcompVisual = std::move(visual);
                        m_singleSwapEffect = chosenDesc.SwapEffect;
                        m_swapChain = std::move(sc);
                        m_d2dDeviceContext = std::move(dc);
                        m_swapChainTarget = std::move(targetBmp);
                        m_renderTarget = m_d2dDeviceContext;
                        const bool hwIsSoftware = renderer_detail::detectSoftwareAdapterFromD3D11Device(d3dDev.Get());
                        tools3000::core::RuntimeCapabilities::instance().updateDetectedSoftwareAdapter(hwIsSoftware);
                        m_isSoftwareAdapter = hwIsSoftware ||
                            (tools3000::core::RuntimeCapabilities::instance().snapshot().renderTier ==
                             tools3000::core::RenderTier::SoftwareWarp);
                        if (m_transparentComposition) {
                            m_activeBackendName = (chosenDesc.SwapEffect == DXGI_SWAP_EFFECT_FLIP_SEQUENTIAL)
                                ? "dcomp_transparent_flip_seq"
                                : "dcomp_transparent_flip_discard";
                        } else {
                            m_activeBackendName = (chosenDesc.SwapEffect == DXGI_SWAP_EFFECT_FLIP_SEQUENTIAL)
                                ? "dcomp_flip_seq"
                                : "dcomp_flip_discard";
                        }
                        swapChainReady = true;
                    } else {
                        if (visual) (void)visual->SetContent(nullptr);
                        if (target) (void)target->SetRoot(nullptr);
                        (void)dcompDev->Commit();
                    }
                }
            }
        }

        if (!swapChainReady) {
            if (hasNoRedir) {
                // 带 WS_EX_NOREDIRECTIONBITMAP 的窗口不支持 ID2D1HwndRenderTarget；返回 false 让宿主摘除该标志重建窗口
                LOG_WARN("CaptureRenderer: DirectComposition unavailable on WS_EX_NOREDIRECTIONBITMAP window (hr=0x{:08X}), requesting software window rebuild",
                         static_cast<unsigned>(hr));
                return false;
            }
            auto hwndProps = D2D1::HwndRenderTargetProperties(
                m_hwnd, D2D1::SizeU(static_cast<UINT32>(clientW), static_cast<UINT32>(clientH)),
                D2D1_PRESENT_OPTIONS_IMMEDIATELY
            );
            if (m_rendererPreference != CaptureOverlayRendererPreference::Software) {
                LOG_WARN("CaptureRenderer: DirectComposition unavailable (hr=0x{:08X}), falling back to software D2D",
                         static_cast<unsigned>(hr));
            }
            auto swProps = D2D1::RenderTargetProperties(
                D2D1_RENDER_TARGET_TYPE_SOFTWARE,
                D2D1::PixelFormat(DXGI_FORMAT_B8G8R8A8_UNORM, D2D1_ALPHA_MODE_PREMULTIPLIED)
            );
            hr = m_d2dFactory->CreateHwndRenderTarget(swProps, hwndProps, m_hwndRenderTarget.GetAddressOf());
            if (FAILED(hr)) return false;
            m_renderTarget = m_hwndRenderTarget;
            m_renderTarget->SetDpi(96.0f, 96.0f);
            m_activeBackendName = "software_d2d";
            m_isSoftwareAdapter = true;
        }
    }

    // 画笔（信息浮层文本统一对齐雪瓷白底高对比曜石黑令牌）
    m_renderTarget->CreateSolidColorBrush(D2D1::ColorF(0, 0, 0, 0.5f), m_dimBrush.GetAddressOf());
    m_renderTarget->CreateSolidColorBrush(CaptureHudPalette::kSizeHudBg, m_infoBgBrush.GetAddressOf());
    m_renderTarget->CreateSolidColorBrush(CaptureHudPalette::kPrimaryText, m_infoTextBrush.GetAddressOf());
    applyThemeColors();

    return true;
}

void CaptureRenderer::releaseWindowResources() {
    if (m_hwnd && IsWindow(m_hwnd)) {
        KillTimer(m_hwnd, kFramePacingTimerId);
    }
    endElementDragSprite();
    invalidateToolbarDragSceneCache();
    m_isSoftwareAdapter = false;
    m_whiteBrush.Reset();
    m_blackBrush.Reset();
    m_selSoftHaloBrush.Reset();
    m_selOuterEdgeBrush.Reset();
    m_selInnerCrystalBrush.Reset();
    m_selHandleShadowBrush.Reset();
    m_selHandleFillBrush.Reset();
    m_selHandleRingBrush.Reset();
    m_selHandleRingHoverBrush.Reset();
    m_lastShortcutAvoidQpc = 0;
    m_loupeInfoBgBrush.Reset();
    m_loupePrimaryTextBrush.Reset();
    m_loupeSecondaryTextBrush.Reset();
    m_loupeCrosshairBrush.Reset();
    m_loupeSeamBrush.Reset();
    m_loupeKeycapBgBrush.Reset();
    m_loupeKeycapTextBrush.Reset();
    m_loupeShadowOuterBrush.Reset();
    m_loupeShadowInnerBrush.Reset();
    m_crossShadowBrush.Reset();
    m_winOutlineShadowBrush.Reset();
    m_loupeTagBgBrush.Reset();
    m_loupeTagBorderBrush.Reset();
    m_debugDirtyStrokeBrush.Reset();
    m_debugDirtyFillBrush.Reset();
    m_loupeSwatchBorderBrush.Reset();
    m_windowHighlightBrush.Reset();
    m_crosshairBrush.Reset();
    m_infoTextBrush.Reset();
    m_infoBgBrush.Reset();
    m_borderBrush.Reset();
    m_dimBrush.Reset();
    m_screenBitmap.Reset();
    m_blurredBackdropBitmap.Reset();
    m_checkerTileBrush.Reset();
    m_checkerTileBitmap.Reset();
    m_checkerTileValid = false;
    m_screenTiles.clear();
    m_screenTilesW = 0;
    m_screenTilesH = 0;
    m_markupCacheBitmap.Reset();
    m_markupCacheTiles.clear();
    m_markupTilesW = 0;
    m_markupTilesH = 0;
    m_minimapBitmap.Reset();
    m_minimapSrcW = 0;
    m_minimapSrcH = 0;
    m_historyBitmap.Reset();
    m_historyTiles.clear();
    m_historyTilesW = 0;
    m_historyTilesH = 0;
    m_markupClipLayer.Reset();
    m_loupeClipLayer.Reset();
    m_loupeGridBitmap.Reset();
    m_loupeGridScale = 0.0f;
    m_numberBadgeSmallFormat.Reset();
    m_numberBadgeMediumFormat.Reset();
    m_numberBadgeLargeFormat.Reset();
    m_textInputFormat.Reset();
    m_hudBadgeFormat.Reset();
    m_hudPrimaryFormat.Reset();
    m_infoTextFormat.Reset();
    m_fontPreviewFormatCache.clear();
    m_textScale = 0.0f;
    m_themeColorsInitialized = false;

    const bool hadSwapChain = (m_swapChain != nullptr) || !m_viewports.empty();
    releaseViewportSurfaces();
    if (m_singleDcompVisual) {
        (void)m_singleDcompVisual->SetContent(nullptr);
    }
    if (m_singleDcompTarget) {
        (void)m_singleDcompTarget->SetRoot(nullptr);
    }
    if ((m_singleDcompVisual || m_singleDcompTarget) && m_dcompDevice) {
        (void)m_dcompDevice->Commit();
    }
    m_singleDcompVisual.Reset();
    m_singleDcompTarget.Reset();
    m_dcompDevice.Reset();
    if (m_d2dDeviceContext) {
        m_d2dDeviceContext->SetTarget(nullptr);
    }
    if (m_hwndRenderTarget) {
        tools3000::core::gpu::trimD2DRenderTargetResources(m_hwndRenderTarget.Get());
    }
    m_swapChainTarget.Reset();
    m_d2dDeviceContext.Reset();
    m_swapChain.Reset();
    m_renderTarget.Reset();
    m_hwndRenderTarget.Reset();
    m_dcRenderTarget.Reset();
    m_checkerTileBrush.Reset();
    m_checkerTileBitmap.Reset();
    m_checkerTileValid = false;
    m_activeBackendName.clear();
    m_firstPresentLogged = false;
    releaseLayeredSurface();
    if (m_transparentHitRegionApplied && m_hwnd && IsWindow(m_hwnd)) {
        SetWindowRgn(m_hwnd, nullptr, FALSE);
    }
    m_useLayeredDcTarget = false;
    m_transparentComposition = false;
    m_transparentHitRegionApplied = false;
    m_lastTransparentHitRects.clear();
    m_layeredPresentPosted = false;
    m_layeredHasPresentedOnce = false;
    m_lastFloatingToastRect = {};
    // 仅释放本地 ComPtr 引用；底层的进程级共享 ID2D1Factory1 持续复用，零 WDDM Event 泄漏
    m_d2dFactory.Reset();
    m_hwnd = nullptr;

    if (hadSwapChain) {
        // 立即清退一次 D2D/D3D11/DXGI 表面池，并借主消息循环静默防抖定时器在异步帧退役后补做二次清退
        tools3000::core::gpu::trimSharedGpuDevice();
        tools3000::core::WinUtils::scheduleQuietIdleTrim(250);
    }
}

bool CaptureRenderer::ensureLayeredSurface(int width, int height) noexcept {
    if (width <= 0 || height <= 0) return false;
    if (m_layeredDc && m_layeredDib && m_layeredBits && m_layeredW == width && m_layeredH == height) {
        return true;
    }
    releaseLayeredSurface();

    HDC screenDc = GetDC(nullptr);
    m_layeredDc = CreateCompatibleDC(screenDc);
    if (screenDc) ReleaseDC(nullptr, screenDc);
    if (!m_layeredDc) return false;

    BITMAPINFO bmi{};
    bmi.bmiHeader.biSize = sizeof(BITMAPINFOHEADER);
    bmi.bmiHeader.biWidth = width;
    bmi.bmiHeader.biHeight = -height; // Top-Down 32bpp 预乘 DIB
    bmi.bmiHeader.biPlanes = 1;
    bmi.bmiHeader.biBitCount = 32;
    bmi.bmiHeader.biCompression = BI_RGB;

    void* bits = nullptr;
    m_layeredDib = CreateDIBSection(m_layeredDc, &bmi, DIB_RGB_COLORS, &bits, nullptr, 0);
    if (!m_layeredDib || !bits) {
        releaseLayeredSurface();
        return false;
    }
    m_layeredOldBmp = SelectObject(m_layeredDc, m_layeredDib);
    m_layeredBits = static_cast<uint8_t*>(bits);
    m_layeredW = width;
    m_layeredH = height;
    m_hasLastLayeredDirty = false;
    m_lastLayeredDirtyRect = {};
    m_layeredHasPresentedOnce = false;
    if (m_dcRenderTarget) {
        RECT initBindRc{0, 0, width, height};
        (void)m_dcRenderTarget->BindDC(m_layeredDc, &initBindRc);
    }
    return true;
}

void CaptureRenderer::releaseLayeredSurface() noexcept {
    if (m_layeredDc) {
        if (m_layeredOldBmp) {
            SelectObject(m_layeredDc, m_layeredOldBmp);
            m_layeredOldBmp = nullptr;
        }
        DeleteDC(m_layeredDc);
        m_layeredDc = nullptr;
    }
    if (m_layeredDib) {
        DeleteObject(m_layeredDib);
        m_layeredDib = nullptr;
    }
    m_layeredBits = nullptr;
    m_layeredW = 0;
    m_layeredH = 0;
    m_hasLastLayeredDirty = false;
    m_lastLayeredDirtyRect = {};
}

RECT CaptureRenderer::computeLayeredDirtyRect(
    const CaptureState& state,
    int surfaceW,
    int surfaceH,
    const RECT& prevDirtyRect,
    bool hasPrevDirty,
    const D2D1_RECT_F* toastRect,
    RECT* outCurrentBounds) noexcept {
    return modeless_pin_helper::computeLayeredDirtyRect(
        state, surfaceW, surfaceH, prevDirtyRect, hasPrevDirty, toastRect, outCurrentBounds);
}

bool CaptureRenderer::beginLayeredFrame(CaptureState& state) noexcept {
    if (!m_hwnd || !m_dcRenderTarget) return false;
    RECT rc{};
    if (!GetClientRect(m_hwnd, &rc)) return false;
    const int w = (std::max)(1L, rc.right - rc.left);
    const int h = (std::max)(1L, rc.bottom - rc.top);
    if (!ensureLayeredSurface(w, h)) return false;

    // 仅清零上一帧实际绘制的脏矩形（避免 4K 全屏每帧 33MB memset），保持零残影与 >120FPS 性能
    if (m_hasLastLayeredDirty && m_layeredBits) {
        const int x0 = std::clamp<int>(m_lastLayeredDirtyRect.left, 0, m_layeredW);
        const int y0 = std::clamp<int>(m_lastLayeredDirtyRect.top, 0, m_layeredH);
        const int x1 = std::clamp<int>(m_lastLayeredDirtyRect.right, 0, m_layeredW);
        const int y1 = std::clamp<int>(m_lastLayeredDirtyRect.bottom, 0, m_layeredH);
        if (x1 > x0 && y1 > y0) {
            const size_t rowBytes = static_cast<size_t>(x1 - x0) * 4u;
            const size_t stride = static_cast<size_t>(m_layeredW) * 4u;
            for (int y = y0; y < y1; ++y) {
                std::memset(m_layeredBits + static_cast<size_t>(y) * stride + static_cast<size_t>(x0) * 4u, 0, rowBytes);
            }
        }
    }

    RECT bindRc{0, 0, m_layeredW, m_layeredH};
    if (FAILED(m_dcRenderTarget->BindDC(m_layeredDc, &bindRc))) {
        return false;
    }
    m_lastFloatingToastRect = {};
    m_renderTarget->BeginDraw();
    (void)state;
    return true;
}

HRESULT CaptureRenderer::commitLayeredFrame(const CaptureState& state) noexcept {
    if (!m_renderTarget) return E_FAIL;
    const HRESULT hr = m_renderTarget->EndDraw();
    if (FAILED(hr) || !m_hwnd || !m_layeredDc || m_layeredW <= 0 || m_layeredH <= 0) {
        return hr;
    }

    RECT curBounds{};
    RECT dirtyRc = computeLayeredDirtyRect(
        state, m_layeredW, m_layeredH,
        m_lastLayeredDirtyRect, m_hasLastLayeredDirty,
        &m_lastFloatingToastRect, &curBounds);
    m_lastLayeredDirtyRect = curBounds;
    m_hasLastLayeredDirty = (curBounds.right > curBounds.left && curBounds.bottom > curBounds.top);

    RECT winRc{};
    if (!GetWindowRect(m_hwnd, &winRc)) {
        return hr;
    }
    POINT ptDst{winRc.left, winRc.top};
    POINT ptSrc{0, 0};
    SIZE sz{m_layeredW, m_layeredH};
    BLENDFUNCTION bf{};
    bf.BlendOp = AC_SRC_OVER;
    bf.SourceConstantAlpha = 255;
    bf.AlphaFormat = AC_SRC_ALPHA;

    UPDATELAYEREDWINDOWINFO ulwi{};
    ulwi.cbSize = sizeof(ulwi);
    ulwi.hdcDst = nullptr;
    ulwi.pptDst = &ptDst;
    ulwi.psize = &sz;
    ulwi.hdcSrc = m_layeredDc;
    ulwi.pptSrc = &ptSrc;
    ulwi.crKey = 0;
    ulwi.pblend = &bf;
    ulwi.dwFlags = ULW_ALPHA;
    // 首帧必须整面提交以完成 DWM 表面绑定，后续帧仅提交 Union(prev, cur) 脏矩形实现极速刷新
    if (m_layeredHasPresentedOnce && dirtyRc.right > dirtyRc.left && dirtyRc.bottom > dirtyRc.top) {
        ulwi.prcDirty = &dirtyRc;
    } else {
        ulwi.prcDirty = nullptr;
    }

    if (UpdateLayeredWindowIndirect(m_hwnd, &ulwi)) {
        m_layeredHasPresentedOnce = true;
        m_lastPresentQpc = renderer_detail::queryQpcNow();
        m_needsRender = false;
    } else {
        // 兜底回退标准 UpdateLayeredWindow（兼容精简虚拟显示驱动）
        if (UpdateLayeredWindow(m_hwnd, nullptr, &ptDst, &sz, m_layeredDc, &ptSrc, 0, &bf, ULW_ALPHA)) {
            m_layeredHasPresentedOnce = true;
            m_lastPresentQpc = renderer_detail::queryQpcNow();
            m_needsRender = false;
        }
    }
    return hr;
}

void CaptureRenderer::syncTransparentHitRegion(const CaptureState& state) noexcept {
    if (!m_transparentComposition || !m_hwnd || !IsWindow(m_hwnd)) return;

    // 连续交互期（拖选区扩画布、画/移标注、调圆角、拖工具栏等）：解除区域裁剪，0 次 SetWindowRgn、0 阴影裁切
    if (modeless_pin_helper::shouldRelaxModelessHitRegion(state)) {
        if (m_transparentHitRegionApplied) {
            SetWindowRgn(m_hwnd, nullptr, FALSE);
            m_transparentHitRegionApplied = false;
            m_lastTransparentHitRects.clear();
        }
        return;
    }

    RECT clientRc{};
    if (!GetClientRect(m_hwnd, &clientRc)) return;
    const int w = static_cast<int>(clientRc.right - clientRc.left);
    const int h = static_cast<int>(clientRc.bottom - clientRc.top);
    if (w <= 0 || h <= 0) return;

    const auto rects = modeless_pin_helper::collectModelessInteractiveRects(
        state, w, h, &m_lastFloatingToastRect);
    if (rects.empty()) {
        if (m_transparentHitRegionApplied) {
            SetWindowRgn(m_hwnd, nullptr, FALSE);
            m_transparentHitRegionApplied = false;
            m_lastTransparentHitRects.clear();
        }
        return;
    }
    if (m_transparentHitRegionApplied &&
        modeless_pin_helper::areInteractiveRectListsEqual(m_lastTransparentHitRects, rects)) {
        return;
    }

    HRGN combined = CreateRectRgn(rects[0].left, rects[0].top, rects[0].right, rects[0].bottom);
    if (!combined) return;
    for (size_t i = 1; i < rects.size(); ++i) {
        HRGN part = CreateRectRgn(rects[i].left, rects[i].top, rects[i].right, rects[i].bottom);
        if (part) {
            CombineRgn(combined, combined, part, RGN_OR);
            DeleteObject(part);
        }
    }
    if (SetWindowRgn(m_hwnd, combined, FALSE) != 0) {
        // SetWindowRgn 成功后由系统接管 HRGN 所有权，严禁再 DeleteObject(combined)
        m_transparentHitRegionApplied = true;
        m_lastTransparentHitRects = rects;
    } else {
        DeleteObject(combined);
    }
}

HRESULT CaptureRenderer::endAndPresentFrame(const CaptureState& state) noexcept {
    if (!m_renderTarget) return E_FAIL;
    if (m_useLayeredDcTarget) {
        return commitLayeredFrame(state);
    }
    HRESULT hr = m_renderTarget->EndDraw();
    if (SUCCEEDED(hr) && m_swapChain) {
        hr = m_swapChain->Present(0, 0);
        if (hr == DXGI_STATUS_OCCLUDED) {
            hr = S_OK;
        }
        if (SUCCEEDED(hr) && m_dcompDevice) {
            (void)m_dcompDevice->Commit();
        }
    }
    if (SUCCEEDED(hr)) {
        if (m_transparentComposition) {
            syncTransparentHitRegion(state);
        }
        m_lastPresentQpc = renderer_detail::queryQpcNow();
        m_needsRender = false;
    }
    if (!m_firstPresentLogged) {
        m_firstPresentLogged = true;
        const char* swapLabel = m_swapChain
            ? multi_monitor_policy::swapEffectToString(m_singleSwapEffect)
            : "hwnd_software";
        if (SUCCEEDED(hr)) {
            LOG_INFO(
                "CaptureOverlay first frame presented: backend={}, pref={}, adapter={}, swapEffect={}, viewports=1, hr=0x{:08X}",
                m_activeBackendName.empty() ? "unknown" : m_activeBackendName,
                multi_monitor_policy::overlayRendererPreferenceToString(m_rendererPreference),
                m_swapChain ? tools3000::core::gpu::describeSharedGpuAdapter() : "software",
                swapLabel,
                static_cast<uint32_t>(hr));
        } else {
            LOG_WARN(
                "CaptureOverlay first frame present failed: backend={}, pref={}, adapter={}, swapEffect={}, viewports=1, hr=0x{:08X}",
                m_activeBackendName.empty() ? "unknown" : m_activeBackendName,
                multi_monitor_policy::overlayRendererPreferenceToString(m_rendererPreference),
                m_swapChain ? tools3000::core::gpu::describeSharedGpuAdapter() : "software",
                swapLabel,
                static_cast<uint32_t>(hr));
        }
    }
    if (hr == DXGI_ERROR_DEVICE_REMOVED || hr == DXGI_ERROR_DEVICE_RESET || hr == D2DERR_RECREATE_TARGET) {
        tools3000::core::gpu::invalidateSharedD2DDevice();
    }
    return hr;
}

ID2D1BitmapBrush* CaptureRenderer::ensureCheckerboardBrush(bool darkTheme) {
    if (!m_renderTarget) return nullptr;
    if (m_checkerTileValid && m_checkerTileBrush && m_checkerTileDark == darkTheme) {
        return m_checkerTileBrush.Get();
    }
    if (modeless_canvas_expand::createCheckerboardBrush(
            m_renderTarget.Get(), darkTheme, m_checkerTileBitmap, m_checkerTileBrush)) {
        m_checkerTileDark = darkTheme;
        m_checkerTileValid = true;
        return m_checkerTileBrush.Get();
    }
    m_checkerTileValid = false;
    return nullptr;
}

void CaptureRenderer::drawModelessPinBackdrop(const D2D1_RECT_F& selRect, CaptureState& state) {
    if (!m_renderTarget) return;
    const float scale = std::clamp(state.dpiScale > 0.0f ? state.dpiScale : 1.0f, 1.0f, 5.0f);

    // 1. 轻柔 360° 悬浮投影，让非模态编辑中的贴图在明/暗桌面背景上都具备精致层次感
    //    拖拽调整选区期间自动收敛为 2 层轻柔投影，大幅削减软件 DCRenderTarget 填充像素，松手瞬间还原 7 层高定投影
    if (!state.beautyShell.enabled) {
        ComPtr<ID2D1SolidColorBrush> shBrush;
        m_renderTarget->CreateSolidColorBrush(D2D1::ColorF(0.02f, 0.04f, 0.09f, 1.0f), shBrush.GetAddressOf());
        if (shBrush) {
            const float r = state.cornerRadius * scale;
            if (state.isAdjustingSelection) {
                struct FastShadowLayer {
                    float spread;
                    float dropY;
                    float opacity;
                };
                const FastShadowLayer fastLayers[2] = {
                    {10.0f * scale, 4.5f * scale, 0.055f},
                    {3.5f * scale,  1.8f * scale, 0.105f},
                };
                for (const auto& fl : fastLayers) {
                    shBrush->SetOpacity(fl.opacity);
                    const D2D1_ROUNDED_RECT sr = D2D1::RoundedRect(
                        D2D1::RectF(
                            selRect.left - fl.spread,
                            selRect.top + fl.dropY - fl.spread * 0.4f,
                            selRect.right + fl.spread,
                            selRect.bottom + fl.dropY + fl.spread),
                        r + fl.spread,
                        r + fl.spread);
                    m_renderTarget->FillRoundedRectangle(sr, shBrush.Get());
                }
            } else {
                const float maxSpread = 14.0f * scale;
                const float maxDropY = 6.0f * scale;
                constexpr int kSteps = 7;
                for (int i = kSteps; i >= 1; --i) {
                    const float t = static_cast<float>(i) / static_cast<float>(kSteps);
                    const float spread = maxSpread * (t * t);
                    const float dropY = maxDropY * std::pow(t, 1.3f);
                    shBrush->SetOpacity((1.0f - t * 0.72f) * 0.055f);
                    const D2D1_ROUNDED_RECT sr = D2D1::RoundedRect(
                        D2D1::RectF(
                            selRect.left - spread,
                            selRect.top + dropY - spread * 0.4f,
                            selRect.right + spread,
                            selRect.bottom + dropY + spread),
                        r + spread,
                        r + spread);
                    m_renderTarget->FillRoundedRectangle(sr, shBrush.Get());
                }
            }
        }
    }

    // 2. 外扩透明区域或透明原图：1 次 Draw Call 平铺 20×20 世界坐标对齐棋盘格底纹，再 1:1 绘制原图
    if (!state.beautyShell.enabled && hasScreenContent()) {
        const cv::Rect selCv(
            static_cast<int>(std::round(selRect.left)),
            static_cast<int>(std::round(selRect.top)),
            (std::max)(1, static_cast<int>(std::round(selRect.right - selRect.left))),
            (std::max)(1, static_cast<int>(std::round(selRect.bottom - selRect.top))));
        const auto pl = modeless_canvas_expand::computeExpandedCanvasPlacement(
            state.pinEditOrigin, state.pinEditBaseImage.cols, state.pinEditBaseImage.rows, selCv);
        const bool needsChecker =
            pl.isExpanded || modeless_canvas_expand::cachedPinEditBaseHasAlpha(state);
        if (needsChecker) {
            if (auto* checkerBrush = ensureCheckerboardBrush(m_cachedHudDark)) {
                modeless_canvas_expand::drawD2DCheckerboardBackdropWithBrush(
                    m_renderTarget.Get(), checkerBrush, selRect, state.cornerRadius * scale);
            } else {
                modeless_canvas_expand::drawD2DCheckerboardBackdrop(
                    m_renderTarget.Get(), m_d2dFactory.Get(), selRect, state.cornerRadius * scale, m_cachedHudDark);
            }
            // O(1) 探针守卫（拖拽调整选区期间严格跳过，杜绝把拖拽热路径打回 CPU 全图棋盘格重建！）
            if (!state.isAdjustingSelection &&
                state.markup.elementCount() > 0 && state.markup.hasBaseImage() &&
                state.markup.baseWidth() == selCv.width && state.markup.baseHeight() == selCv.height) {
                bool baseMismatch = (state.markupBaseRect != selCv);
                if (!baseMismatch && pl.isExpanded && state.markup.getBaseImage().type() == CV_8UC3) {
                    int px = -1, py = -1;
                    if (pl.dstRoi.x > 0) { px = 0; py = 0; }
                    else if (pl.dstRoi.y > 0) { px = 0; py = 0; }
                    else if (pl.dstRoi.x + pl.dstRoi.width < selCv.width) { px = selCv.width - 1; py = 0; }
                    else if (pl.dstRoi.y + pl.dstRoi.height < selCv.height) { px = 0; py = selCv.height - 1; }
                    if (px >= 0 && py >= 0) {
                        const auto pal = modeless_canvas_expand::resolveCheckerPalette(m_cachedHudDark);
                        const int cell = modeless_canvas_expand::kCheckerCellPx;
                        const int gx = ((selCv.x + px) >= 0) ? ((selCv.x + px) / cell) : (((selCv.x + px) - cell + 1) / cell);
                        const int gy = ((selCv.y + py) >= 0) ? ((selCv.y + py) / cell) : (((selCv.y + py) - cell + 1) / cell);
                        const cv::Vec3b expected = (((gx + gy) & 1) == 0) ? pal.lightBgr : pal.darkBgr;
                        if (state.markup.getBaseImage().at<cv::Vec3b>(py, px) != expected) {
                            baseMismatch = true;
                        }
                    }
                }
                if (baseMismatch) {
                    modeless_canvas_expand::syncModelessPreviewMarkupBase(state, selCv, m_cachedHudDark, /*forceRebuild=*/true);
                    m_markupCacheDirty = true;
                }
            }
        }

        const float srcW = m_screenBitmap ? m_screenBitmap->GetSize().width : static_cast<float>(m_screenTilesW);
        const float srcH = m_screenBitmap ? m_screenBitmap->GetSize().height : static_cast<float>(m_screenTilesH);
        const float ox = static_cast<float>(state.pinEditOrigin.x);
        const float oy = static_cast<float>(state.pinEditOrigin.y);
        const float sL = std::clamp(selRect.left - ox, 0.0f, srcW);
        const float sT = std::clamp(selRect.top - oy, 0.0f, srcH);
        const float sR = std::clamp(selRect.right - ox, sL, srcW);
        const float sB = std::clamp(selRect.bottom - oy, sT, srcH);
        if (sR > sL && sB > sT) {
            const D2D1_RECT_F srcR = D2D1::RectF(sL, sT, sR, sB);
            const D2D1_RECT_F dstR = D2D1::RectF(ox + sL, oy + sT, ox + sR, oy + sB);
            const float r = state.cornerRadius * scale;
            bool pushedClip = false;
            if (r > 0.5f && m_d2dFactory) {
                ComPtr<ID2D1RoundedRectangleGeometry> geo;
                if (SUCCEEDED(m_d2dFactory->CreateRoundedRectangleGeometry(
                        D2D1::RoundedRect(selRect, r, r), geo.GetAddressOf())) && geo) {
                    if (!m_markupClipLayer) {
                        m_renderTarget->CreateLayer(m_markupClipLayer.GetAddressOf());
                    }
                    if (m_markupClipLayer) {
                        m_renderTarget->PushLayer(
                            D2D1::LayerParameters(selRect, geo.Get(), D2D1_ANTIALIAS_MODE_PER_PRIMITIVE),
                            m_markupClipLayer.Get());
                        pushedClip = true;
                    }
                }
            }
            if (m_screenBitmap) {
                m_renderTarget->DrawBitmap(
                    m_screenBitmap.Get(), dstR, 1.0f, D2D1_BITMAP_INTERPOLATION_MODE_NEAREST_NEIGHBOR, srcR);
            } else if (!m_screenTiles.empty()) {
                drawTiledRegion(
                    m_screenTiles, m_screenTilesW, m_screenTilesH,
                    dstR, srcR, D2D1_BITMAP_INTERPOLATION_MODE_NEAREST_NEIGHBOR);
            }
            if (pushedClip) {
                m_renderTarget->PopLayer();
            }
        }
    }
}

bool CaptureRenderer::beginElementDragSprite(CaptureState& state, uint32_t elementId) {
    endElementDragSprite();
    if (!m_renderTarget || !state.markupBaseReady || elementId == 0) {
        return false;
    }
    const MarkupElement* elem = state.markup.getElementById(elementId);
    if (!elem || !MarkupEngine::isElementSpriteDraggable(*elem)) {
        return false;
    }

    cv::Rect patchBounds{};
    cv::Mat patchBgra = state.markup.renderElementToTransparentPatch(*elem, true, patchBounds);
    if (patchBgra.empty() || patchBgra.type() != CV_8UC4 ||
        patchBounds.width <= 0 || patchBounds.height <= 0) {
        return false;
    }
    if (!patchBgra.isContinuous()) {
        patchBgra = patchBgra.clone();
    }

    Microsoft::WRL::ComPtr<ID2D1Bitmap> spriteBmp;
    const D2D1_BITMAP_PROPERTIES bmpProps = D2D1::BitmapProperties(
        D2D1::PixelFormat(DXGI_FORMAT_B8G8R8A8_UNORM, D2D1_ALPHA_MODE_PREMULTIPLIED));
    HRESULT hr = m_renderTarget->CreateBitmap(
        D2D1::SizeU(static_cast<UINT32>(patchBgra.cols), static_cast<UINT32>(patchBgra.rows)),
        patchBgra.data,
        static_cast<UINT32>(patchBgra.step[0]),
        bmpProps,
        spriteBmp.GetAddressOf());
    if (FAILED(hr) || !spriteBmp) {
        return false;
    }

    // 同步烘焙不含当前被拖元素的静态背景纹理（仅此一次，后续整个拖拽过程 0 次底图克隆/上传）
    cv::Mat bgComposite = state.markup.getCompositeImageExcluding(elementId, true, true);
    if (bgComposite.empty()) {
        return false;
    }
    cv::Mat bgBgra;
    if (bgComposite.channels() == 3) {
        cv::cvtColor(bgComposite, bgBgra, cv::COLOR_BGR2BGRA);
    } else if (bgComposite.channels() == 4) {
        bgBgra = bgComposite;
    } else {
        return false;
    }

    bool bgReady = false;
    if (!m_markupCacheTiles.empty() &&
        m_markupTilesW == bgBgra.cols &&
        m_markupTilesH == bgBgra.rows) {
        bgReady = true;
        for (auto& tile : m_markupCacheTiles) {
            if (!tile.bitmap ||
                tile.xOffset < 0 || tile.yOffset < 0 ||
                tile.xOffset + tile.width > bgBgra.cols ||
                tile.yOffset + tile.height > bgBgra.rows) {
                bgReady = false;
                break;
            }
            cv::Mat slice = bgBgra(cv::Rect(tile.xOffset, tile.yOffset, tile.width, tile.height));
            if (!slice.isContinuous()) slice = slice.clone();
            if (FAILED(tile.bitmap->CopyFromMemory(nullptr, slice.data, static_cast<UINT32>(slice.step[0])))) {
                bgReady = false;
                break;
            }
        }
        if (!bgReady) {
            m_markupCacheTiles.clear();
        }
    } else {
        m_markupCacheTiles.clear();
    }
    if (!bgReady) {
        if (!rebuildBitmapTiles(bgBgra, D2D1_ALPHA_MODE_PREMULTIPLIED,
                                m_markupCacheTiles, m_markupTilesW, m_markupTilesH)) {
            return false;
        }
    }

    m_markupCacheDirty = false;
    m_dragSpriteBitmap = std::move(spriteBmp);
    m_dragSpriteElementId = elementId;
    m_dragSpriteBaseBounds = patchBounds;
    m_dragSpriteOffsetX = 0.0f;
    m_dragSpriteOffsetY = 0.0f;
    m_dragSpriteActive = true;
    m_needsRender = true;
    return true;
}

void CaptureRenderer::updateElementDragSpriteOffset(float dxDoc, float dyDoc) noexcept {
    if (!m_dragSpriteActive) return;
    m_dragSpriteOffsetX = dxDoc;
    m_dragSpriteOffsetY = dyDoc;
    m_needsRender = true;
}

void CaptureRenderer::endElementDragSprite() noexcept {
    m_dragSpriteActive = false;
    m_dragSpriteElementId = 0;
    m_dragSpriteBitmap.Reset();
    m_dragSpriteBaseBounds = {};
    m_dragSpriteOffsetX = 0.0f;
    m_dragSpriteOffsetY = 0.0f;
}

bool CaptureRenderer::isElementDragSpriteActive(uint32_t elementId) const noexcept {
    if (!m_dragSpriteActive || !m_dragSpriteBitmap) return false;
    return (elementId == 0) || (m_dragSpriteElementId == elementId);
}

void CaptureRenderer::resolveMonitorBoundsInCanvas(float canvasX,
                                                   float canvasY,
                                                   D2D1_SIZE_F surfaceSize,
                                                   D2D1_RECT_F& outMonitorRect,
                                                   D2D1_RECT_F& outWorkRect) const {
    outMonitorRect = D2D1::RectF(0.0f, 0.0f, surfaceSize.width, surfaceSize.height);
    outWorkRect = outMonitorRect;
    if (!m_hwnd || !IsWindow(m_hwnd) || surfaceSize.width <= 0.0f || surfaceSize.height <= 0.0f) {
        return;
    }

    int vx = GetSystemMetrics(SM_XVIRTUALSCREEN);
    int vy = GetSystemMetrics(SM_YVIRTUALSCREEN);
    if (!m_viewports.empty()) {
        vx = m_logicalOrigin.x;
        vy = m_logicalOrigin.y;
    } else {
        RECT winRc{};
        if (GetWindowRect(m_hwnd, &winRc)) {
            vx = winRc.left;
            vy = winRc.top;
        }
    }

    const POINT ptScreen{
        vx + static_cast<LONG>(std::lround(canvasX)),
        vy + static_cast<LONG>(std::lround(canvasY))
    };
    const HMONITOR hMon = MonitorFromPoint(ptScreen, MONITOR_DEFAULTTONEAREST);
    MONITORINFO mi{};
    mi.cbSize = sizeof(mi);
    if (!hMon || !GetMonitorInfoW(hMon, &mi)) {
        return;
    }

    const D2D1_RECT_F monInCanvas = D2D1::RectF(
        (std::max)(0.0f, static_cast<float>(mi.rcMonitor.left - vx)),
        (std::max)(0.0f, static_cast<float>(mi.rcMonitor.top - vy)),
        (std::min)(surfaceSize.width, static_cast<float>(mi.rcMonitor.right - vx)),
        (std::min)(surfaceSize.height, static_cast<float>(mi.rcMonitor.bottom - vy)));
    if (monInCanvas.right > monInCanvas.left + 32.0f && monInCanvas.bottom > monInCanvas.top + 32.0f) {
        outMonitorRect = monInCanvas;
    }

    const D2D1_RECT_F workInCanvas = D2D1::RectF(
        (std::max)(0.0f, static_cast<float>(mi.rcWork.left - vx)),
        (std::max)(0.0f, static_cast<float>(mi.rcWork.top - vy)),
        (std::min)(surfaceSize.width, static_cast<float>(mi.rcWork.right - vx)),
        (std::min)(surfaceSize.height, static_cast<float>(mi.rcWork.bottom - vy)));
    if (workInCanvas.right > workInCanvas.left + 32.0f && workInCanvas.bottom > workInCanvas.top + 32.0f) {
        outWorkRect = workInCanvas;
    } else {
        outWorkRect = outMonitorRect;
    }
}

bool CaptureRenderer::createTextFormatsForScale(float scale) {
    if (!m_dwriteFactory) return false;

    const wchar_t* uiFontFamily = tools3000::core::resolveInstalledUiFontFamily(m_dwriteFactory.Get());
    const wchar_t* localeName = tools3000::core::resolveInstalledUiLocaleNameW();

    // 1. 通用工具栏胶囊按钮 / 弹出菜单 / 滑块控件字体：黄金 13.0px + 强制不折行，彻底消除文字撑破内框与折行重叠
    ComPtr<IDWriteTextFormat> infoFormat;
    HRESULT hr = m_dwriteFactory->CreateTextFormat(
        uiFontFamily, nullptr,
        DWRITE_FONT_WEIGHT_REGULAR, DWRITE_FONT_STYLE_NORMAL,
        DWRITE_FONT_STRETCH_NORMAL, 13.0f * scale, localeName,
        infoFormat.GetAddressOf());
    if (FAILED(hr) || !infoFormat) return false;
    infoFormat->SetTextAlignment(DWRITE_TEXT_ALIGNMENT_CENTER);
    infoFormat->SetParagraphAlignment(DWRITE_PARAGRAPH_ALIGNMENT_CENTER);
    infoFormat->SetWordWrapping(DWRITE_WORD_WRAPPING_NO_WRAP);
    tools3000::core::applyUiReadingDirection(infoFormat.Get());

    // 2. 尺寸仪表主读数字体 (W × H) 与顶部主提示：14.0px 醒目高对比
    ComPtr<IDWriteTextFormat> hudPrimaryFormat;
    hr = m_dwriteFactory->CreateTextFormat(
        uiFontFamily, nullptr,
        DWRITE_FONT_WEIGHT_SEMI_BOLD, DWRITE_FONT_STYLE_NORMAL,
        DWRITE_FONT_STRETCH_NORMAL, 14.0f * scale, localeName,
        hudPrimaryFormat.GetAddressOf());
    if (FAILED(hr) || !hudPrimaryFormat) return false;
    hudPrimaryFormat->SetTextAlignment(DWRITE_TEXT_ALIGNMENT_LEADING);
    hudPrimaryFormat->SetParagraphAlignment(DWRITE_PARAGRAPH_ALIGNMENT_CENTER);
    hudPrimaryFormat->SetWordWrapping(DWRITE_WORD_WRAPPING_NO_WRAP);
    tools3000::core::applyUiReadingDirection(hudPrimaryFormat.Get());

    // 3. 尺寸单位后缀 (px / dp)、坐标、微晶徽章与辅助说明字体：12.0px 精致次级层级
    ComPtr<IDWriteTextFormat> hudBadgeFormat;
    hr = m_dwriteFactory->CreateTextFormat(
        uiFontFamily, nullptr,
        DWRITE_FONT_WEIGHT_REGULAR, DWRITE_FONT_STYLE_NORMAL,
        DWRITE_FONT_STRETCH_NORMAL, 12.0f * scale, localeName,
        hudBadgeFormat.GetAddressOf());
    if (FAILED(hr) || !hudBadgeFormat) return false;
    hudBadgeFormat->SetTextAlignment(DWRITE_TEXT_ALIGNMENT_CENTER);
    hudBadgeFormat->SetParagraphAlignment(DWRITE_PARAGRAPH_ALIGNMENT_CENTER);
    hudBadgeFormat->SetWordWrapping(DWRITE_WORD_WRAPPING_NO_WRAP);
    tools3000::core::applyUiReadingDirection(hudBadgeFormat.Get());

    // 4. 画布文本标注输入基准字体
    ComPtr<IDWriteTextFormat> textInputFormat;
    hr = m_dwriteFactory->CreateTextFormat(
        uiFontFamily, nullptr,
        DWRITE_FONT_WEIGHT_SEMI_BOLD, DWRITE_FONT_STYLE_NORMAL,
        DWRITE_FONT_STRETCH_NORMAL, 18.0f * scale, localeName,
        textInputFormat.GetAddressOf());
    if (FAILED(hr) || !textInputFormat) return false;
    textInputFormat->SetTextAlignment(DWRITE_TEXT_ALIGNMENT_LEADING);
    textInputFormat->SetParagraphAlignment(DWRITE_PARAGRAPH_ALIGNMENT_NEAR);
    tools3000::core::applyUiReadingDirection(textInputFormat.Get());

    // 5. 序号标注实时拖拽徽章三档缓存字体（字号底线 >= 12px，杜绝渲染热路径每帧 CreateTextFormat）
    auto makeNumberBadgeFormat = [&](float basePx, ComPtr<IDWriteTextFormat>& outFmt) -> bool {
        if (FAILED(m_dwriteFactory->CreateTextFormat(
                uiFontFamily, nullptr,
                DWRITE_FONT_WEIGHT_BOLD, DWRITE_FONT_STYLE_NORMAL,
                DWRITE_FONT_STRETCH_NORMAL, (std::max)(12.0f, basePx) * scale, localeName,
                outFmt.GetAddressOf())) || !outFmt) {
            return false;
        }
        outFmt->SetTextAlignment(DWRITE_TEXT_ALIGNMENT_CENTER);
        outFmt->SetParagraphAlignment(DWRITE_PARAGRAPH_ALIGNMENT_CENTER);
        outFmt->SetWordWrapping(DWRITE_WORD_WRAPPING_NO_WRAP);
        return true;
    };

    ComPtr<IDWriteTextFormat> numLargeFmt, numMediumFmt, numSmallFmt;
    if (!makeNumberBadgeFormat(15.0f, numLargeFmt) ||
        !makeNumberBadgeFormat(13.5f, numMediumFmt) ||
        !makeNumberBadgeFormat(12.0f, numSmallFmt)) {
        return false;
    }

    m_infoTextFormat = std::move(infoFormat);
    m_hudPrimaryFormat = std::move(hudPrimaryFormat);
    m_hudBadgeFormat = std::move(hudBadgeFormat);
    m_textInputFormat = std::move(textInputFormat);
    m_numberBadgeLargeFormat = std::move(numLargeFmt);
    m_numberBadgeMediumFormat = std::move(numMediumFmt);
    m_numberBadgeSmallFormat = std::move(numSmallFmt);
    m_fontPreviewFormatCache.clear();
    m_textScale = scale;
    return true;
}

bool CaptureRenderer::updateDpiScale(float scale) {
    scale = std::clamp(scale > 0.0f ? scale : 1.0f, 1.0f, 5.0f);
    if (m_infoTextFormat && m_hudPrimaryFormat && m_hudBadgeFormat && m_textInputFormat &&
        m_numberBadgeLargeFormat && m_numberBadgeMediumFormat && m_numberBadgeSmallFormat &&
        std::abs(scale - m_textScale) < 0.01f) {
        return true;
    }
    invalidateToolbarDragSceneCache();
    return createTextFormatsForScale(scale);
}

bool CaptureRenderer::rebuildBitmapTiles(const cv::Mat& bgra,
                                         D2D1_ALPHA_MODE alphaMode,
                                         std::vector<BitmapTile>& tiles,
                                         int& outW,
                                         int& outH) {
    tiles.clear();
    outW = 0;
    outH = 0;
    if (!m_renderTarget || bgra.empty() || bgra.channels() != 4) {
        return false;
    }

    const UINT32 hwMaxSize = m_renderTarget->GetMaximumBitmapSize();
    const int maxTileDim = static_cast<int>((std::max)(256u, (std::min)(hwMaxSize > 0 ? hwMaxSize : 4096u, 4096u)));
    const auto props = D2D1::BitmapProperties(
        D2D1::PixelFormat(DXGI_FORMAT_B8G8R8A8_UNORM, alphaMode));

    for (int y = 0; y < bgra.rows; y += maxTileDim) {
        const int sliceH = (std::min)(maxTileDim, bgra.rows - y);
        for (int x = 0; x < bgra.cols; x += maxTileDim) {
            const int sliceW = (std::min)(maxTileDim, bgra.cols - x);
            const cv::Mat slice = bgra(cv::Rect(x, y, sliceW, sliceH));
            BitmapTile tile;
            tile.xOffset = x;
            tile.yOffset = y;
            tile.width = sliceW;
            tile.height = sliceH;
            const HRESULT hr = m_renderTarget->CreateBitmap(
                D2D1::SizeU(static_cast<UINT32>(sliceW), static_cast<UINT32>(sliceH)),
                slice.data,
                static_cast<UINT32>(slice.step[0]),
                props,
                tile.bitmap.GetAddressOf());
            if (FAILED(hr) || !tile.bitmap) {
                tiles.clear();
                return false;
            }
            tiles.push_back(std::move(tile));
        }
    }

    outW = bgra.cols;
    outH = bgra.rows;
    return !tiles.empty();
}

void CaptureRenderer::drawTiledRegion(const std::vector<BitmapTile>& tiles,
                                      int totalW,
                                      int totalH,
                                      const D2D1_RECT_F& dstRect,
                                      const D2D1_RECT_F& srcRect,
                                      D2D1_BITMAP_INTERPOLATION_MODE interp,
                                      bool highQualityCubic) {
    if (!m_renderTarget || tiles.empty() || totalW <= 0 || totalH <= 0) return;
    const float srcW = srcRect.right - srcRect.left;
    const float srcH = srcRect.bottom - srcRect.top;
    const float dstW = dstRect.right - dstRect.left;
    const float dstH = dstRect.bottom - dstRect.top;
    if (srcW <= 0.001f || srcH <= 0.001f || dstW <= 0.001f || dstH <= 0.001f) return;

    const float scaleX = dstW / srcW;
    const float scaleY = dstH / srcH;
    const float clampedSx0 = std::clamp(srcRect.left, 0.0f, static_cast<float>(totalW));
    const float clampedSx1 = std::clamp(srcRect.right, 0.0f, static_cast<float>(totalW));
    const float clampedSy0 = std::clamp(srcRect.top, 0.0f, static_cast<float>(totalH));
    const float clampedSy1 = std::clamp(srcRect.bottom, 0.0f, static_cast<float>(totalH));
    if (clampedSx1 <= clampedSx0 || clampedSy1 <= clampedSy0) return;

    ComPtr<ID2D1DeviceContext> dc;
    if (highQualityCubic) {
        m_renderTarget.As(&dc);
    }

    for (const auto& tile : tiles) {
        if (!tile.bitmap || tile.width <= 0 || tile.height <= 0) continue;
        const float tx0 = static_cast<float>(tile.xOffset);
        const float tx1 = static_cast<float>(tile.xOffset + tile.width);
        const float ty0 = static_cast<float>(tile.yOffset);
        const float ty1 = static_cast<float>(tile.yOffset + tile.height);
        const float ix0 = (std::max)(clampedSx0, tx0);
        const float ix1 = (std::min)(clampedSx1, tx1);
        const float iy0 = (std::max)(clampedSy0, ty0);
        const float iy1 = (std::min)(clampedSy1, ty1);
        if (ix1 <= ix0 || iy1 <= iy0) continue;

        const D2D1_RECT_F tileSrc = D2D1::RectF(ix0 - tx0, iy0 - ty0, ix1 - tx0, iy1 - ty0);
        const D2D1_RECT_F tileDst = D2D1::RectF(
            dstRect.left + (ix0 - srcRect.left) * scaleX,
            dstRect.top + (iy0 - srcRect.top) * scaleY,
            dstRect.left + (ix1 - srcRect.left) * scaleX,
            dstRect.top + (iy1 - srcRect.top) * scaleY);

        if (dc) {
            dc->DrawBitmap(tile.bitmap.Get(), &tileDst, 1.0f,
                           D2D1_INTERPOLATION_MODE_HIGH_QUALITY_CUBIC, &tileSrc, nullptr);
        } else {
            m_renderTarget->DrawBitmap(tile.bitmap.Get(), tileDst, 1.0f, interp, tileSrc);
        }
    }
}

void CaptureRenderer::rebuildBlurredBackdropBitmap(const cv::Mat& bgra) {
    m_blurredBackdropBitmap.Reset();
    if (!m_renderTarget) {
        return;
    }
    const auto caps = tools3000::core::RuntimeCapabilities::instance().snapshot();
    const auto& cfg = tools3000::core::ConfigManager::instance();
    const std::string overlayStyle = cfg.get<std::string>("/capture/floatingOverlayStyle", "solid");
    const std::string material = cfg.get<std::string>("/general/surfaceMaterial", "mica");
    if (!FloatingGlassBar::shouldUseFrostedBackdrop(
            overlayStyle, material, caps.highContrast, caps.transparencyEnabled)) {
        return;
    }
    const bool isDark = FloatingGlassBar::isEffectiveDarkMode();
    const cv::Mat blurred = FloatingGlassBar::buildBlurredVibrancyBackdrop(bgra, isDark);
    if (blurred.empty()) {
        return;
    }
    (void)FloatingGlassBar::createBackdropBitmap(
        m_renderTarget.Get(), blurred, m_blurredBackdropBitmap.ReleaseAndGetAddressOf());
}

void CaptureRenderer::updateBlurredBackdropForScreenRect(const RECT& screenRect) {
    m_blurredBackdropBitmap.Reset();
    if (!m_renderTarget) {
        return;
    }
    const auto caps = tools3000::core::RuntimeCapabilities::instance().snapshot();
    const auto& cfg = tools3000::core::ConfigManager::instance();
    const std::string overlayStyle = cfg.get<std::string>("/capture/floatingOverlayStyle", "solid");
    const std::string material = cfg.get<std::string>("/general/surfaceMaterial", "mica");
    if (!FloatingGlassBar::shouldUseFrostedBackdrop(
            overlayStyle, material, caps.highContrast, caps.transparencyEnabled)) {
        invalidate(false);
        return;
    }
    const cv::Mat captured = FloatingGlassBar::captureScreenRectBgra(screenRect);
    if (captured.empty()) {
        return;
    }
    rebuildBlurredBackdropBitmap(captured);
    invalidate(false);
}

bool CaptureRenderer::updateScreenBitmap(const cv::Mat& image) {
    invalidateToolbarDragSceneCache();
    m_screenBitmap.Reset();
    if (!m_useLayeredDcTarget && !m_transparentComposition) {
        m_blurredBackdropBitmap.Reset();
    }
    m_checkerTileBrush.Reset();
    m_checkerTileBitmap.Reset();
    m_checkerTileValid = false;
    m_screenTiles.clear();
    m_screenTilesW = 0;
    m_screenTilesH = 0;
    m_minimapBitmap.Reset();
    m_minimapSrcW = 0;
    m_minimapSrcH = 0;
    if (!m_renderTarget || image.empty()) {
        LOG_ERROR("截图底图上传失败: 渲染目标或图像为空");
        return false;
    }

    cv::Mat bgra;
    D2D1_ALPHA_MODE alphaMode = D2D1_ALPHA_MODE_PREMULTIPLIED;
    if (image.channels() == 4) {
        if (m_useLayeredDcTarget || m_transparentComposition) {
            // 非模态贴图编辑：保留真实预乘透明通道（支持带圆角/透明底 PNG 贴图无黑角）
            bgra = image.clone();
            for (int y = 0; y < bgra.rows; ++y) {
                uint8_t* p = bgra.ptr<uint8_t>(y);
                for (int x = 0; x < bgra.cols; ++x, p += 4) {
                    const uint32_t a = p[3];
                    if (a < 255u) {
                        p[0] = static_cast<uint8_t>((static_cast<uint32_t>(p[0]) * a + 127u) / 255u);
                        p[1] = static_cast<uint8_t>((static_cast<uint32_t>(p[1]) * a + 127u) / 255u);
                        p[2] = static_cast<uint8_t>((static_cast<uint32_t>(p[2]) * a + 127u) / 255u);
                    }
                }
            }
            alphaMode = D2D1_ALPHA_MODE_PREMULTIPLIED;
        } else {
            bgra = image;
            alphaMode = D2D1_ALPHA_MODE_IGNORE;
        }
    } else if (image.channels() == 3) {
        cv::cvtColor(image, bgra, cv::COLOR_BGR2BGRA);
    } else if (image.channels() == 1) {
        cv::cvtColor(image, bgra, cv::COLOR_GRAY2BGRA);
    } else {
        LOG_ERROR("截图底图上传失败: 不支持的通道数={}", image.channels());
        return false;
    }

    if (!bgra.isContinuous()) bgra = bgra.clone();

    // Per-Monitor 多视口与单视口 DXGI 管线：仅裁剪上传每块真实物理屏子区域并 GPU 烘焙静态暗底，
    // 彻底避免 5280x2560 巨型 54MB 单纹理与每帧全屏 Alpha 混合；
    // 但对于超出显示器视口范围的超长/超宽文档图（如长截图精修工作台 #512），严禁按视口矩形裁切截断下半截像素，
    // 必须跳过视口切片并上传完整文档至 m_screenBitmap / m_screenTiles 供滚动缩放舞台全高度渲染。
    const bool uploadFullDocument =
        !m_viewports.empty() && !m_useLayeredDcTarget &&
        multi_monitor_policy::shouldUploadFullDocumentBitmap(bgra.cols, bgra.rows, m_viewportSpecsCache);
    if (!m_viewports.empty() && !m_useLayeredDcTarget && !uploadFullDocument) {
        if (uploadMultiViewportBitmaps(bgra, alphaMode)) {
            return true;
        }
    }
    if (uploadFullDocument) {
        for (auto& vp : m_viewports) {
            vp.screenBitmap.Reset();
            vp.dimmedScreenBitmap.Reset();
            vp.screenTiles.clear();
            vp.screenTilesW = 0;
            vp.screenTilesH = 0;
            vp.dirty = true;
        }
    }

    auto rebuildBackdropForUploaded = [&]() {
        if (m_useLayeredDcTarget || m_transparentComposition) return;
        if (!uploadFullDocument) {
            rebuildBlurredBackdropBitmap(bgra);
            return;
        }
        // 长图精修工作台：用视口可见顶区域快速生成一张轻量毛玻璃底图，让长图顶栏/缩略图舱/工具栏同样享有柔和玻璃质感
        const auto canvasSz = logicalCanvasSize();
        const int cropW = (std::min)(bgra.cols, (std::max)(1920, static_cast<int>(std::ceil(canvasSz.width))));
        const int cropH = (std::min)(bgra.rows, (std::max)(1080, static_cast<int>(std::ceil(canvasSz.height))));
        if (cropW >= 4 && cropH >= 4) {
            rebuildBlurredBackdropBitmap(bgra(cv::Rect(0, 0, cropW, cropH)));
        }
    };

    // 单纹理快路径优先：屏幕宽高 <= safeMaxBmp（如双 2K/4K <= 16384）时直接单纹理创建 m_screenBitmap，
    // 跳过 rebuildBitmapTiles，彻底消灭首帧双倍上传与常驻冗余 GPU 瓦片纹理；仅超限巨幕或失败时才启用瓦片流。
    const UINT32 hwMaxSize = m_renderTarget->GetMaximumBitmapSize();
    const UINT32 safeMaxBmp = (hwMaxSize > 0) ? (std::min)(hwMaxSize, 16384u) : 4096u;
    if (static_cast<UINT32>(bgra.cols) <= safeMaxBmp &&
        static_cast<UINT32>(bgra.rows) <= safeMaxBmp) {
        const auto props = D2D1::BitmapProperties(
            D2D1::PixelFormat(DXGI_FORMAT_B8G8R8A8_UNORM, alphaMode));
        const HRESULT hr = m_renderTarget->CreateBitmap(
            D2D1::SizeU(static_cast<UINT32>(bgra.cols), static_cast<UINT32>(bgra.rows)),
            bgra.data, static_cast<UINT32>(bgra.step[0]), props, m_screenBitmap.GetAddressOf());
        if (SUCCEEDED(hr) && m_screenBitmap) {
            m_screenTiles.clear();
            m_screenTilesW = bgra.cols;
            m_screenTilesH = bgra.rows;
            rebuildBackdropForUploaded();
            if (!m_viewports.empty()) {
                markAllViewportsDirty();
            }
            invalidate(true);
            return true;
        }
        m_screenBitmap.Reset();
    }

    if (!rebuildBitmapTiles(bgra, alphaMode, m_screenTiles, m_screenTilesW, m_screenTilesH)) {
        LOG_ERROR("截图底图上传 Direct2D 失败, hr=0x{:08X}", static_cast<unsigned>(E_FAIL));
        return false;
    }

    rebuildBackdropForUploaded();
    if (!m_viewports.empty()) {
        markAllViewportsDirty();
    }
    invalidate(true);
    return true;
}

void CaptureRenderer::drawDimOverlay(const D2D1_RECT_F& selRect, CaptureState& state) {
    auto size = logicalCanvasSize();
    const float scale = (state.dpiScale > 0.0f ? state.dpiScale : 1.0f);
    
    // 如果启用了美化外壳，遮罩打洞区域需按二选一形态（画布衬底 vs macOS 窗口）精确同步外壳边界
    D2D1_RECT_F holeRect = selRect;
    float holeRadius = state.cornerRadius * scale;
    const int selPxW = (std::max)(1, static_cast<int>(std::lround((selRect.right - selRect.left) / scale)));
    const int selPxH = (std::max)(1, static_cast<int>(std::lround((selRect.bottom - selRect.top) / scale)));
    const int effBeautyPad = (state.beautyShell.style == BeautyShellStyle::Canvas)
        ? resolveEffectiveBeautyPadding(state.beautyShell.padding, selPxW, selPxH)
        : 0;
    if (state.beautyShell.enabled && state.mode != OverlayMode::RecordRegion) {
        if (state.beautyShell.style == BeautyShellStyle::MacOsWindow) {
            const float titleH = static_cast<float>(kBeautyMacTitleBarHeight) * scale;
            holeRect = D2D1::RectF(selRect.left, selRect.top - titleH, selRect.right, selRect.bottom);
            holeRadius = state.beautyShell.cornerRadius * scale;
        } else if (state.beautyShell.style == BeautyShellStyle::MinimalFrame) {
            holeRect = selRect;
            holeRadius = state.beautyShell.cornerRadius * scale;
        } else if (state.beautyShell.style == BeautyShellStyle::TornEdge) {
            holeRect = selRect;
            holeRadius = 0.0f;
        } else if (effBeautyPad > 0) {
            const float pad = static_cast<float>(effBeautyPad) * scale;
            holeRect = D2D1::RectF(selRect.left - pad, selRect.top - pad, selRect.right + pad, selRect.bottom + pad);
            holeRadius = resolveOuterShellCornerRadius(state.beautyShell.cornerRadius, effBeautyPad) * scale;
        } else {
            holeRadius = state.beautyShell.cornerRadius * scale;
        }
    }

    if (holeRadius > 0.5f && m_d2dFactory) {
        // 圆角遮罩打洞：排除选区圆角矩形
        auto rounded = D2D1::RoundedRect(holeRect, holeRadius, holeRadius);
        ComPtr<ID2D1RoundedRectangleGeometry> geo;
        if (SUCCEEDED(m_d2dFactory->CreateRoundedRectangleGeometry(rounded, geo.GetAddressOf())) && geo) {
            ComPtr<ID2D1RectangleGeometry> fullGeo;
            if (SUCCEEDED(m_d2dFactory->CreateRectangleGeometry(D2D1::RectF(0, 0, size.width, size.height), fullGeo.GetAddressOf())) && fullGeo) {
                ComPtr<ID2D1PathGeometry> path;
                if (SUCCEEDED(m_d2dFactory->CreatePathGeometry(path.GetAddressOf())) && path) {
                    ComPtr<ID2D1GeometrySink> sink;
                    if (SUCCEEDED(path->Open(sink.GetAddressOf())) && sink) {
                        fullGeo->CombineWithGeometry(geo.Get(), D2D1_COMBINE_MODE_EXCLUDE, nullptr, sink.Get());
                        sink->Close();
                        m_renderTarget->FillGeometry(path.Get(), m_dimBrush.Get());
                        return;
                    }
                }
            }
        }
    }

    // 上
    m_renderTarget->FillRectangle(D2D1::RectF(0, 0, size.width, holeRect.top), m_dimBrush.Get());
    // 下
    m_renderTarget->FillRectangle(D2D1::RectF(0, holeRect.bottom, size.width, size.height), m_dimBrush.Get());
    // 左
    m_renderTarget->FillRectangle(D2D1::RectF(0, holeRect.top, holeRect.left, holeRect.bottom), m_dimBrush.Get());
    // 右
    m_renderTarget->FillRectangle(D2D1::RectF(holeRect.right, holeRect.top, size.width, holeRect.bottom), m_dimBrush.Get());
}

ID2D1SolidColorBrush* CaptureRenderer::selectionBorderBrush(const CaptureState& state, float opacity) {
    const auto frame = state.selectionColorWithOpacity(opacity);
    if (m_selInnerCrystalBrush) {
        m_selInnerCrystalBrush->SetColor(frame);
    } else {
        m_renderTarget->CreateSolidColorBrush(frame, m_selInnerCrystalBrush.GetAddressOf());
    }
    return m_selInnerCrystalBrush ? m_selInnerCrystalBrush.Get() : m_borderBrush.Get();
}

void CaptureRenderer::drawSelection(const D2D1_RECT_F& rect, CaptureState& state) {
    const float scale = std::clamp(
        state.dpiScale > 0.0f ? state.dpiScale : 1.0f, 1.0f, 5.0f);
    float effectiveRadius = state.effectiveCornerRadius();
    float radius = effectiveRadius * scale;

    if (!m_selSoftHaloBrush) {
        m_renderTarget->CreateSolidColorBrush(CaptureHudPalette::kSelectionSoftHalo, m_selSoftHaloBrush.GetAddressOf());
    }
    if (!m_selOuterEdgeBrush) {
        m_renderTarget->CreateSolidColorBrush(CaptureHudPalette::kSelectionOuterFrame, m_selOuterEdgeBrush.GetAddressOf());
    }
    if (!m_selHandleShadowBrush) {
        m_renderTarget->CreateSolidColorBrush(CaptureHudPalette::kHandleShadow, m_selHandleShadowBrush.GetAddressOf());
    }
    if (!m_selHandleFillBrush) {
        m_renderTarget->CreateSolidColorBrush(CaptureHudPalette::kHandleFill, m_selHandleFillBrush.GetAddressOf());
    }
    if (!m_selHandleRingBrush) {
        m_renderTarget->CreateSolidColorBrush(CaptureHudPalette::kHandleBorder, m_selHandleRingBrush.GetAddressOf());
    }
    if (!m_selHandleRingHoverBrush) {
        m_renderTarget->CreateSolidColorBrush(CaptureHudPalette::kHandleBorderHover, m_selHandleRingHoverBrush.GetAddressOf());
    }
    ID2D1SolidColorBrush* softHaloBrush = m_selSoftHaloBrush.Get();
    ID2D1SolidColorBrush* outerEdgeBrush = m_selOuterEdgeBrush.Get();
    auto* crystalBrush = selectionBorderBrush(state, CaptureHudPalette::kSelectionInnerFrame.a);
    ID2D1SolidColorBrush* handleShadowBrush = m_selHandleShadowBrush.Get();
    auto* handleFillBrush = m_selHandleFillBrush.Get();
    ID2D1SolidColorBrush* handleRingBrush = m_selHandleRingBrush.Get();
    ID2D1SolidColorBrush* handleRingHoverBrush = m_selHandleRingHoverBrush.Get();
    if (handleRingBrush) handleRingBrush->SetColor(state.selectionHandleRingColor(CaptureHudPalette::kHandleBorder));
    if (handleRingHoverBrush) handleRingHoverBrush->SetColor(state.selectionHandleRingColor(CaptureHudPalette::kHandleBorderHover));

    const bool beautyVisualActive = state.beautyShell.enabled &&
        state.mode != OverlayMode::RecordRegion &&
        (state.beautyShell.style == BeautyShellStyle::MacOsWindow ||
         state.beautyShell.style == BeautyShellStyle::MinimalFrame ||
         state.beautyShell.style == BeautyShellStyle::TornEdge ||
         state.beautyShell.padding == kBeautyPaddingAuto ||
         state.beautyShell.padding > 0);
    if (!beautyVisualActive) {
        if (radius > 0.5f) {
            auto rrect = D2D1::RoundedRect(rect, radius, radius);
            if (softHaloBrush) {
                m_renderTarget->DrawRoundedRectangle(rrect, softHaloBrush, 2.55f * scale);
            }
            if (outerEdgeBrush) {
                m_renderTarget->DrawRoundedRectangle(rrect, outerEdgeBrush, 1.80f * scale);
            }
            if (crystalBrush) {
                m_renderTarget->DrawRoundedRectangle(rrect, crystalBrush, 1.15f * scale);
            }
        } else {
            if (softHaloBrush) {
                m_renderTarget->DrawRectangle(rect, softHaloBrush, 2.55f * scale);
            }
            if (outerEdgeBrush) {
                m_renderTarget->DrawRectangle(rect, outerEdgeBrush, 1.80f * scale);
            }
            if (crystalBrush) {
                m_renderTarget->DrawRectangle(rect, crystalBrush, 1.15f * scale);
            }
        }
    }

    float cx = (rect.left + rect.right) / 2.0f;
    float cy = (rect.top + rect.bottom) / 2.0f;

    const D2D1_POINT_2F controls[8] = {
        {rect.left, rect.top}, {cx, rect.top}, {rect.right, rect.top},
        {rect.left, cy}, {rect.right, cy},
        {rect.left, rect.bottom}, {cx, rect.bottom}, {rect.right, rect.bottom}
    };
    const HitArea controlHandles[8] = {
        HitArea::LT, HitArea::T, HitArea::RT,
        HitArea::L, HitArea::R,
        HitArea::LB, HitArea::B, HitArea::RB
    };

    const bool hideCornerDots = (effectiveRadius > 2.0f * scale);
    const float baseDotRadius = 3.5f * scale;
    const float hoverDotRadius = 4.3f * scale;
    const float hoverHitRadius = 9.0f * scale;
    const bool allowHandleHover = !state.isMarkupToolActive && !state.isMarking && !state.isManipulating &&
                                  !state.isDraggingToolbar && !state.isAdjustingCornerRadius;
    for (size_t idx = 0; idx < 8; ++idx) {
        if (hideCornerDots && (idx == 0 || idx == 2 || idx == 5 || idx == 7)) {
            continue;
        }
        const auto& pt = controls[idx];
        const bool isActiveHandle = (state.selAdjustHandle == controlHandles[idx]);
        bool isHoveredHandle = isActiveHandle;
        if (!isHoveredHandle && allowHandleHover) {
            const float dx = static_cast<float>(state.currentCursor.x) - pt.x;
            const float dy = static_cast<float>(state.currentCursor.y) - pt.y;
            if (dx * dx + dy * dy <= hoverHitRadius * hoverHitRadius) {
                isHoveredHandle = true;
            }
        }
        const float dotRadius = isHoveredHandle ? hoverDotRadius : baseDotRadius;
        if (handleShadowBrush) {
            m_renderTarget->FillEllipse(
                D2D1::Ellipse(D2D1::Point2F(pt.x, pt.y + 0.6f * scale), dotRadius + 0.65f * scale, dotRadius + 0.65f * scale),
                handleShadowBrush);
        }
        const auto ellipse = D2D1::Ellipse(pt, dotRadius, dotRadius);
        if (handleFillBrush) {
            m_renderTarget->FillEllipse(ellipse, handleFillBrush);
        }
        ID2D1Brush* ringBr = (isHoveredHandle && handleRingHoverBrush)
            ? static_cast<ID2D1Brush*>(handleRingHoverBrush)
            : static_cast<ID2D1Brush*>(handleRingBrush);
        if (ringBr) {
            m_renderTarget->DrawEllipse(ellipse, ringBr, (isHoveredHandle ? 1.15f : 0.95f) * scale);
        }
    }

    // 3. Figma / PixPin 级内侧圆角调节手柄（小选区内部彻底隐藏手柄，避免遮挡微型内容，改由外部工具栏调节）
    // 当光标正悬停在当前激活矩形标注的内角圆角手柄上时，静默退避选区圆角手柄，避免同角双圆环视觉冲突
    POINT selectionCornerCursor = state.currentCursor;
    if (state.isDraggingToolbar) {
        selectionCornerCursor = {-100000, -100000};
    } else if (!state.isAdjustingCornerRadius &&
        state.activeElement && state.activeElement->isActive &&
        state.activeElement->supportsCornerRadiusHandles()) {
        const cv::Point localPt(
            static_cast<int>(std::lround(static_cast<float>(state.currentCursor.x) - std::round(rect.left))),
            static_cast<int>(std::lround(static_cast<float>(state.currentCursor.y) - std::round(rect.top))));
        if (state.activeElement->hitTestEx(localPt, 5, state.resolveMarkupHandleScale()) == HitArea::CornerRadius) {
            selectionCornerCursor = {-100000, -100000};
        }
    }
    drawCornerRadiusHandleVisual(
        rect, radius, effectiveRadius, scale, state.isAdjustingCornerRadius,
        state.cornerDragStartPos, selectionCornerCursor, 64.0f, state.cornerDragIndex);
}

void CaptureRenderer::drawCornerRadiusHandleVisual(
    const D2D1_RECT_F& rect,
    float actualRadiusPx,
    float displayRadiusValue,
    float uiScale,
    bool isDragging,
    POINT dragStartPos,
    POINT currentCursor,
    float minDimension,
    int cornerIndex)
{
    const float selW = rect.right - rect.left;
    const float selH = rect.bottom - rect.top;
    if (!CornerRadiusHelper::canShowHandles(selW, selH, uiScale, minDimension)) {
        return;
    }

    auto handles = CornerRadiusHelper::getCornerHandlesForPixelRadius(
        rect.left, rect.top, rect.right, rect.bottom,
        actualRadiusPx, uiScale, false);
    if (handles.empty()) return;

    // Figma 纯净隐形流：平时选区内部 100% 干净零圆点，仅在鼠标移近内角或拖拽时轻盈浮现当前单角
    const CornerProximityState proximity = CornerRadiusHelper::evaluateProximity(
        handles,
        static_cast<float>(currentCursor.x),
        static_cast<float>(currentCursor.y),
        uiScale,
        isDragging,
        cornerIndex,
        static_cast<float>(dragStartPos.x),
        static_cast<float>(dragStartPos.y));

    if (proximity.activeCornerIndex < 0 ||
        proximity.activeCornerIndex >= static_cast<int>(handles.size()) ||
        proximity.visibilityAlpha <= 0.01f) {
        return;
    }

    const float s = (std::max)(0.5f, uiScale);
    const float vis = std::clamp(proximity.visibilityAlpha, 0.0f, 1.0f);
    const bool activeFocus = proximity.isDirectHover || isDragging;
    const auto& cpt = handles[proximity.activeCornerIndex];

    const auto withAlpha = [](D2D1_COLOR_F c, float a) noexcept {
        c.a = std::clamp(c.a * a, 0.0f, 1.0f);
        return c;
    };

    ComPtr<ID2D1StrokeStyle> roundStroke;
    if (m_d2dFactory) {
        D2D1_STROKE_STYLE_PROPERTIES sp = D2D1::StrokeStyleProperties(
            D2D1_CAP_STYLE_ROUND, D2D1_CAP_STYLE_ROUND, D2D1_CAP_STYLE_ROUND,
            D2D1_LINE_JOIN_ROUND);
        m_d2dFactory->CreateStrokeStyle(sp, nullptr, 0, roundStroke.GetAddressOf());
    }

    // 1. 贴合选区真实圆角的 90 度丝滑曲率高光导弧 (Osculating Corner Curvature Arc)
    if (m_d2dFactory) {
        const bool hasRealRadius = (actualRadiusPx > 0.5f);
        const float inset = hasRealRadius ? 0.0f : (3.2f * s);
        const float maxArcR = (std::max)(4.0f * s, (std::min)(selW, selH) * 0.5f - inset);
        const float arcR = hasRealRadius
            ? std::clamp(actualRadiusPx, 4.0f * s, maxArcR)
            : (std::min)(9.5f * s, maxArcR);

        D2D1_POINT_2F arcStart{};
        D2D1_POINT_2F arcEnd{};
        switch (cpt.cornerIndex) {
            case 0: // LT: 左切点 -> 上切点 (顺时针)
                arcStart = D2D1::Point2F(rect.left + inset, rect.top + inset + arcR);
                arcEnd   = D2D1::Point2F(rect.left + inset + arcR, rect.top + inset);
                break;
            case 1: // RT: 上切点 -> 右切点 (顺时针)
                arcStart = D2D1::Point2F(rect.right - inset - arcR, rect.top + inset);
                arcEnd   = D2D1::Point2F(rect.right - inset, rect.top + inset + arcR);
                break;
            case 2: // RB: 右切点 -> 下切点 (顺时针)
                arcStart = D2D1::Point2F(rect.right - inset, rect.bottom - inset - arcR);
                arcEnd   = D2D1::Point2F(rect.right - inset - arcR, rect.bottom - inset);
                break;
            default: // LB: 下切点 -> 左切点 (顺时针)
                arcStart = D2D1::Point2F(rect.left + inset + arcR, rect.bottom - inset);
                arcEnd   = D2D1::Point2F(rect.left + inset, rect.bottom - inset - arcR);
                break;
        }

        ComPtr<ID2D1PathGeometry> arcGeo;
        if (SUCCEEDED(m_d2dFactory->CreatePathGeometry(arcGeo.GetAddressOf())) && arcGeo) {
            ComPtr<ID2D1GeometrySink> sink;
            if (SUCCEEDED(arcGeo->Open(sink.GetAddressOf())) && sink) {
                sink->BeginFigure(arcStart, D2D1_FIGURE_BEGIN_HOLLOW);
                sink->AddArc(D2D1::ArcSegment(
                    arcEnd,
                    D2D1::SizeF(arcR, arcR),
                    0.0f,
                    D2D1_SWEEP_DIRECTION_CLOCKWISE,
                    D2D1_ARC_SIZE_SMALL));
                sink->EndFigure(D2D1_FIGURE_END_OPEN);
                sink->Close();
            }

            const float arcAlpha = activeFocus ? (hasRealRadius ? 0.96f : 0.72f) : (0.55f * vis);
            ComPtr<ID2D1SolidColorBrush> arcHaloBrush, arcIrisBrush;
            m_renderTarget->CreateSolidColorBrush(
                D2D1::ColorF(1.0f, 1.0f, 1.0f, 0.52f * arcAlpha), arcHaloBrush.GetAddressOf());
            m_renderTarget->CreateSolidColorBrush(
                withAlpha(CaptureHudPalette::kCornerGuideArrow, arcAlpha), arcIrisBrush.GetAddressOf());

            if (arcHaloBrush) {
                m_renderTarget->DrawGeometry(
                    arcGeo.Get(), arcHaloBrush.Get(), (activeFocus ? 3.4f : 2.8f) * s, roundStroke.Get());
            }
            if (arcIrisBrush) {
                m_renderTarget->DrawGeometry(
                    arcGeo.Get(), arcIrisBrush.Get(), (activeFocus ? 2.1f : 1.6f) * s, roundStroke.Get());
            }
        }
    }

    // 2. 温润珍珠微晶圆环锚点 (Pearl & Graphite Ring Handle — 零杂色偏，明暗底皆清透立体)
    const float ringR = (isDragging ? 5.6f : (proximity.isDirectHover ? 5.0f : 4.3f)) * s;
    const D2D1_POINT_2F centerPt = D2D1::Point2F(cpt.x, cpt.y);

    // 2a. 悬停/拖拽纯净白晶呼吸柔光晕
    if (activeFocus) {
        ComPtr<ID2D1SolidColorBrush> haloBrush;
        m_renderTarget->CreateSolidColorBrush(
            D2D1::ColorF(1.0f, 1.0f, 1.0f, isDragging ? 0.34f : 0.24f),
            haloBrush.GetAddressOf());
        if (haloBrush) {
            m_renderTarget->FillEllipse(
                D2D1::Ellipse(centerPt, ringR + 3.2f * s, ringR + 3.2f * s), haloBrush.Get());
        }
    }

    // 2b. 极轻向下水滴悬浮微影 + 纯白珠体 + 深石墨精致内环
    ComPtr<ID2D1SolidColorBrush> shadowBrush, silverRimBrush, pearlWhiteBrush, irisRingBrush;
    m_renderTarget->CreateSolidColorBrush(
        D2D1::ColorF(15.0f / 255.0f, 23.0f / 255.0f, 42.0f / 255.0f, 0.22f * vis), shadowBrush.GetAddressOf());
    m_renderTarget->CreateSolidColorBrush(
        D2D1::ColorF(71.0f / 255.0f, 85.0f / 255.0f, 105.0f / 255.0f, 0.32f * vis), silverRimBrush.GetAddressOf());
    m_renderTarget->CreateSolidColorBrush(
        D2D1::ColorF(1.0f, 1.0f, 1.0f, 0.99f * vis), pearlWhiteBrush.GetAddressOf());
    m_renderTarget->CreateSolidColorBrush(
        D2D1::ColorF(30.0f / 255.0f, 41.0f / 255.0f, 59.0f / 255.0f, (activeFocus ? 0.94f : 0.80f) * vis),
        irisRingBrush.GetAddressOf());

    if (shadowBrush) {
        m_renderTarget->FillEllipse(
            D2D1::Ellipse(D2D1::Point2F(cpt.x, cpt.y + 1.0f * s), ringR + 1.1f * s, ringR + 1.1f * s),
            shadowBrush.Get());
    }
    if (pearlWhiteBrush) {
        m_renderTarget->FillEllipse(D2D1::Ellipse(centerPt, ringR, ringR), pearlWhiteBrush.Get());
    }
    if (silverRimBrush) {
        m_renderTarget->DrawEllipse(
            D2D1::Ellipse(centerPt, ringR + 0.35f * s, ringR + 0.35f * s), silverRimBrush.Get(), 0.7f * s);
    }
    if (irisRingBrush) {
        if (isDragging) {
            // 拖拽态点亮深石墨实心微芯
            m_renderTarget->FillEllipse(
                D2D1::Ellipse(centerPt, 2.3f * s, 2.3f * s), irisRingBrush.Get());
        } else {
            // 悬停/近场态呈现通透空心石墨内环
            const float innerRingR = (std::max)(1.6f * s, ringR - 1.65f * s);
            m_renderTarget->DrawEllipse(
                D2D1::Ellipse(centerPt, innerRingR, innerRingR), irisRingBrush.Get(), 1.35f * s);
        }
    }

    // 3. 温润雪瓷白药丸胶囊读数 [ R 12 ]（仅在直接悬停锚点或拖拽推拉中轻盈浮现，松手即隐）
    if (activeFocus && selW >= 120.0f * s && selH >= 120.0f * s && m_infoTextFormat && m_dwriteFactory) {
        const int radVal = static_cast<int>(std::round(displayRadiusValue));
        const std::wstring prefixStr = L"R ";
        const std::wstring numStr = std::format(L"{}", radVal);

        auto measureWidth = [&](const std::wstring& wstr) -> float {
            ComPtr<IDWriteTextLayout> layout;
            if (SUCCEEDED(m_dwriteFactory->CreateTextLayout(
                    wstr.c_str(), static_cast<UINT32>(wstr.size()),
                    m_infoTextFormat.Get(), 240.0f * s, 40.0f * s, layout.GetAddressOf())) && layout) {
                DWRITE_TEXT_METRICS m{};
                if (SUCCEEDED(layout->GetMetrics(&m))) {
                    return (std::max)(m.width, m.widthIncludingTrailingWhitespace);
                }
            }
            return static_cast<float>(wstr.size()) * 7.5f * s;
        };

        const float prefixW = measureWidth(prefixStr);
        const float numW = measureWidth(numStr);
        const float padX = 8.5f * s;
        const float badgeW = std::ceil(prefixW + numW + padX * 2.0f);
        const float badgeH = 21.0f * s;
        const float pillRadius = badgeH * 0.5f;

        const float badgeHalfDiag = std::hypot(badgeW * 0.5f, badgeH * 0.5f);
        const float badgeDist = ringR + badgeHalfDiag + 8.5f * s;
        float bx = cpt.x + cpt.inDirX * badgeDist - badgeW * 0.5f;
        float by = cpt.y + cpt.inDirY * badgeDist - badgeH * 0.5f;

        const float minBx = rect.left + 6.0f * s;
        const float maxBx = rect.right - badgeW - 6.0f * s;
        const float minBy = rect.top + 6.0f * s;
        const float maxBy = rect.bottom - badgeH - 6.0f * s;
        if (minBx <= maxBx) bx = std::clamp(bx, minBx, maxBx);
        if (minBy <= maxBy) by = std::clamp(by, minBy, maxBy);

        const D2D1_RECT_F badgeRect = D2D1::RectF(bx, by, bx + badgeW, by + badgeH);
        const D2D1_ROUNDED_RECT badgePill = D2D1::RoundedRect(badgeRect, pillRadius, pillRadius);

        ComPtr<ID2D1SolidColorBrush> badgeShadow, badgeBg, badgeBorder, prefixBrush, numBrush;
        m_renderTarget->CreateSolidColorBrush(D2D1::ColorF(15.0f / 255.0f, 23.0f / 255.0f, 42.0f / 255.0f, 0.16f), badgeShadow.GetAddressOf());
        m_renderTarget->CreateSolidColorBrush(CaptureHudPalette::kSizeHudBg, badgeBg.GetAddressOf());
        m_renderTarget->CreateSolidColorBrush(CaptureHudPalette::kSizeHudBorder, badgeBorder.GetAddressOf());
        m_renderTarget->CreateSolidColorBrush(CaptureHudPalette::kSecondaryText, prefixBrush.GetAddressOf());
        m_renderTarget->CreateSolidColorBrush(CaptureHudPalette::kPrimaryText, numBrush.GetAddressOf());

        if (badgeShadow) {
            D2D1_RECT_F sRect = D2D1::RectF(badgeRect.left, badgeRect.top + 1.5f * s, badgeRect.right, badgeRect.bottom + 2.5f * s);
            m_renderTarget->FillRoundedRectangle(D2D1::RoundedRect(sRect, pillRadius, pillRadius), badgeShadow.Get());
        }
        if (badgeBg) m_renderTarget->FillRoundedRectangle(badgePill, badgeBg.Get());
        if (badgeBorder) m_renderTarget->DrawRoundedRectangle(badgePill, badgeBorder.Get(), 0.95f * s);

        auto drawCenteredSegment = [&](const std::wstring& seg, float segLeft, float segW, ID2D1Brush* brush) {
            if (!brush) return;
            ComPtr<IDWriteTextLayout> layout;
            if (SUCCEEDED(m_dwriteFactory->CreateTextLayout(
                    seg.c_str(), static_cast<UINT32>(seg.size()),
                    m_infoTextFormat.Get(), segW + 8.0f * s, badgeH, layout.GetAddressOf())) && layout) {
                tools3000::core::normalizeTextLayoutAlignment(
                    layout.Get(),
                    DWRITE_TEXT_ALIGNMENT_LEADING,
                    DWRITE_PARAGRAPH_ALIGNMENT_CENTER,
                    DWRITE_WORD_WRAPPING_NO_WRAP);
                m_renderTarget->DrawTextLayout(D2D1::Point2F(segLeft, by), layout.Get(), brush);
            }
        };

        drawCenteredSegment(prefixStr, bx + padX, prefixW, prefixBrush.Get());
        drawCenteredSegment(numStr, bx + padX + prefixW, numW, numBrush.Get());
    }
}

} // namespace tools3000::capture

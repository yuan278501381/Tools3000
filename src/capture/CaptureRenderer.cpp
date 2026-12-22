// ─────────────────────────────────────────────────────────────────────────────
// CaptureRenderer.cpp — 截图渲染器核心生命周期、D2D/DWrite 资源、DPI、选区与尺寸信息 HUD
// ─────────────────────────────────────────────────────────────────────────────

#include "capture/CaptureRendererInternal.h"
#include "capture/CaptureModelessPinHelper.h"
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
    const NumberBadgeRenderStyle style = resolveNumberBadgeRenderStyle(state.currentFillMode, hideLabel);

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
        state.isSizeMenuOpen || state.dropdownMenu.type != DropdownType::None ||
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

bool CaptureRenderer::initialize(HWND hwnd, CaptureState& state, bool useLayeredPerPixelAlpha) {
    releaseWindowResources();
    m_displayPalette.invalidate();
    m_hwnd = hwnd;
    m_useLayeredDcTarget = useLayeredPerPixelAlpha;
    if (createRenderResources(state)) return true;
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

    const auto pal = FloatingGlassBar::resolveThemePalette();
    if (m_themeColorsInitialized &&
        m_cachedHudDark == pal.isDark &&
        m_infoBgBrush && m_infoTextBrush &&
        m_borderBrush && m_crosshairBrush && m_windowHighlightBrush) {
        return;
    }

    m_renderTarget->CreateSolidColorBrush(pal.panelBg, m_infoBgBrush.ReleaseAndGetAddressOf());
    m_renderTarget->CreateSolidColorBrush(pal.primaryText, m_infoTextBrush.ReleaseAndGetAddressOf());

    // 截图与录屏选区采用纯净零色偏白晶主线，杜绝彩色边框干扰被截画面原色判断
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
    HRESULT hr;

    if (!m_d2dFactory) {
        hr = D2D1CreateFactory(
            D2D1_FACTORY_TYPE_SINGLE_THREADED, m_d2dFactory.GetAddressOf());
        if (FAILED(hr)) return false;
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

    m_renderTarget.Reset();
    m_hwndRenderTarget.Reset();
    m_dcRenderTarget.Reset();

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
        if (!ensureLayeredSurface(clientW, clientH)) {
            return false;
        }
    } else {
        auto rtProps = D2D1::RenderTargetProperties(
            D2D1_RENDER_TARGET_TYPE_DEFAULT,
            D2D1::PixelFormat(DXGI_FORMAT_B8G8R8A8_UNORM, D2D1_ALPHA_MODE_PREMULTIPLIED)
        );
        auto hwndProps = D2D1::HwndRenderTargetProperties(
            m_hwnd, D2D1::SizeU(static_cast<UINT32>(clientW), static_cast<UINT32>(clientH)),
            D2D1_PRESENT_OPTIONS_IMMEDIATELY
        );

        hr = m_d2dFactory->CreateHwndRenderTarget(rtProps, hwndProps, m_hwndRenderTarget.GetAddressOf());
        if (FAILED(hr)) {
            // 虚拟机 SVGA / RDP / 超宽三联屏 (>8192px) 硬件纹理受限时自动降级为软件 Direct2D 渲染目标，保障截图 100% 可用
            LOG_WARN("CaptureRenderer: hardware CreateHwndRenderTarget failed (hr=0x{:08X}), falling back to software D2D",
                     static_cast<unsigned>(hr));
            auto swProps = D2D1::RenderTargetProperties(
                D2D1_RENDER_TARGET_TYPE_SOFTWARE,
                D2D1::PixelFormat(DXGI_FORMAT_B8G8R8A8_UNORM, D2D1_ALPHA_MODE_PREMULTIPLIED)
            );
            hr = m_d2dFactory->CreateHwndRenderTarget(swProps, hwndProps, m_hwndRenderTarget.GetAddressOf());
            if (FAILED(hr)) return false;
        }
        m_renderTarget = m_hwndRenderTarget;
        // 禁用 D2D 的自动 DPI 缩放
        m_renderTarget->SetDpi(96.0f, 96.0f);
    }

    // 画笔（信息浮层文本统一对齐雪瓷白底高对比曜石黑令牌）
    m_renderTarget->CreateSolidColorBrush(D2D1::ColorF(0, 0, 0, 0.5f), m_dimBrush.GetAddressOf());
    m_renderTarget->CreateSolidColorBrush(CaptureHudPalette::kSizeHudBg, m_infoBgBrush.GetAddressOf());
    m_renderTarget->CreateSolidColorBrush(CaptureHudPalette::kPrimaryText, m_infoTextBrush.GetAddressOf());
    applyThemeColors();

    return true;
}

void CaptureRenderer::releaseWindowResources() {
    endElementDragSprite();
    m_windowHighlightBrush.Reset();
    m_crosshairBrush.Reset();
    m_infoTextBrush.Reset();
    m_infoBgBrush.Reset();
    m_borderBrush.Reset();
    m_dimBrush.Reset();
    m_screenBitmap.Reset();
    m_blurredBackdropBitmap.Reset();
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
    // 冷路径退场：在释放全屏 HwndRenderTarget 前主动清退 D2D 缓存并调用底层 IDXGIDevice3::Trim()，
    // 随后释放 m_d2dFactory 解绑隐式显卡驱动池，根治 4K 截图/长截图编辑后数百 MB 驱动表面池滞留
    tools3000::core::gpu::trimD2DRenderTargetResources(m_renderTarget.Get());
    m_renderTarget.Reset();
    m_hwndRenderTarget.Reset();
    m_dcRenderTarget.Reset();
    releaseLayeredSurface();
    m_useLayeredDcTarget = false;
    m_layeredPresentPosted = false;
    m_layeredHasPresentedOnce = false;
    m_lastFloatingToastRect = {};
    m_d2dFactory.Reset();
    m_hwnd = nullptr;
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
    } else {
        // 兜底回退标准 UpdateLayeredWindow（兼容精简虚拟显示驱动）
        if (UpdateLayeredWindow(m_hwnd, nullptr, &ptDst, &sz, m_layeredDc, &ptSrc, 0, &bf, ULW_ALPHA)) {
            m_layeredHasPresentedOnce = true;
        }
    }
    return hr;
}

void CaptureRenderer::drawModelessPinBackdrop(const D2D1_RECT_F& selRect, CaptureState& state) {
    if (!m_renderTarget) return;
    const float scale = std::clamp(state.dpiScale > 0.0f ? state.dpiScale : 1.0f, 1.0f, 5.0f);

    // 1. 轻柔 360° 悬浮投影，让非模态编辑中的贴图在明/暗桌面背景上都具备精致层次感
    if (!state.beautyShell.enabled) {
        ComPtr<ID2D1SolidColorBrush> shBrush;
        m_renderTarget->CreateSolidColorBrush(D2D1::ColorF(0.02f, 0.04f, 0.09f, 1.0f), shBrush.GetAddressOf());
        if (shBrush) {
            const float r = state.cornerRadius * scale;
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

    // 2. 1:1 原始像素绘制贴图底图（按 pinEditOrigin 偏移裁剪，确保裁剪与整体平移绝对无损）
    if (!state.beautyShell.enabled && hasScreenContent()) {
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
    RECT winRc{};
    if (GetWindowRect(m_hwnd, &winRc)) {
        vx = winRc.left;
        vy = winRc.top;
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
    if (!m_renderTarget || bgra.empty() || bgra.cols < 4 || bgra.rows < 4 || bgra.channels() != 4) {
        return;
    }

    // 降采样至长边 <= 960px（4K 仅 ~2MB 显存）再做分离高斯模糊（等效原图 ~36px 丝滑毛玻璃），
    // 单次耗时约 1.5ms，换取全截屏浮层 60FPS 零延迟真实背景玻璃折射。
    constexpr int kMaxBackdropDim = 960;
    const int longEdge = (std::max)(bgra.cols, bgra.rows);
    const double ratio = (longEdge > kMaxBackdropDim)
        ? (static_cast<double>(kMaxBackdropDim) / static_cast<double>(longEdge))
        : 1.0;
    const int dstW = (std::max)(32, static_cast<int>(std::lround(bgra.cols * ratio)));
    const int dstH = (std::max)(32, static_cast<int>(std::lround(bgra.rows * ratio)));

    cv::Mat small;
    if (dstW != bgra.cols || dstH != bgra.rows) {
        cv::resize(bgra, small, cv::Size(dstW, dstH), 0, 0, cv::INTER_AREA);
    } else {
        small = bgra;
    }

    cv::Mat blurred;
    const double sigma = std::clamp(static_cast<double>((std::max)(dstW, dstH)) * 0.010, 6.0, 10.5);
    cv::GaussianBlur(small, blurred, cv::Size(0, 0), sigma, sigma, cv::BORDER_REPLICATE);
    if (!blurred.isContinuous()) {
        blurred = blurred.clone();
    }

    const auto props = D2D1::BitmapProperties(
        D2D1::PixelFormat(DXGI_FORMAT_B8G8R8A8_UNORM, D2D1_ALPHA_MODE_IGNORE));
    m_renderTarget->CreateBitmap(
        D2D1::SizeU(static_cast<UINT32>(blurred.cols), static_cast<UINT32>(blurred.rows)),
        blurred.data,
        static_cast<UINT32>(blurred.step[0]),
        props,
        m_blurredBackdropBitmap.GetAddressOf());
}

bool CaptureRenderer::updateScreenBitmap(const cv::Mat& image) {
    m_screenBitmap.Reset();
    m_blurredBackdropBitmap.Reset();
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
        if (m_useLayeredDcTarget) {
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
            if (!m_useLayeredDcTarget) {
                rebuildBlurredBackdropBitmap(bgra);
            }
            invalidate();
            return true;
        }
        m_screenBitmap.Reset();
    }

    if (!rebuildBitmapTiles(bgra, alphaMode, m_screenTiles, m_screenTilesW, m_screenTilesH)) {
        LOG_ERROR("截图底图上传 Direct2D 失败, hr=0x{:08X}", static_cast<unsigned>(E_FAIL));
        return false;
    }

    if (!m_useLayeredDcTarget) {
        rebuildBlurredBackdropBitmap(bgra);
    }
    invalidate();
    return true;
}

void CaptureRenderer::drawDimOverlay(const D2D1_RECT_F& selRect, CaptureState& state) {
    auto size = m_renderTarget->GetSize();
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

void CaptureRenderer::drawSelection(const D2D1_RECT_F& rect, CaptureState& state) {
    const float scale = std::clamp(
        state.dpiScale > 0.0f ? state.dpiScale : 1.0f, 1.0f, 5.0f);
    float effectiveRadius = state.effectiveCornerRadius();
    float radius = effectiveRadius * scale;

    ComPtr<ID2D1SolidColorBrush> slateShadowBrush, slateRingBrush, handleWhiteBrush;
    m_renderTarget->CreateSolidColorBrush(
        D2D1::ColorF(15.0f / 255.0f, 23.0f / 255.0f, 42.0f / 255.0f, 0.34f),
        slateShadowBrush.GetAddressOf());
    m_renderTarget->CreateSolidColorBrush(
        D2D1::ColorF(30.0f / 255.0f, 41.0f / 255.0f, 59.0f / 255.0f, 0.86f),
        slateRingBrush.GetAddressOf());
    m_renderTarget->CreateSolidColorBrush(
        D2D1::ColorF(1.0f, 1.0f, 1.0f, 1.0f),
        handleWhiteBrush.GetAddressOf());

    // 1. 选区边框：全天候无色偏双层白晶框（外衬细腻石板微影防纯白网页融边，内叠清脆白晶主线零色偏）
    const bool beautyVisualActive = state.beautyShell.enabled &&
        state.mode != OverlayMode::RecordRegion &&
        (state.beautyShell.style == BeautyShellStyle::MacOsWindow ||
         state.beautyShell.padding == kBeautyPaddingAuto ||
         state.beautyShell.padding > 0);
    if (!beautyVisualActive) {
        if (radius > 0.5f) {
            auto rrect = D2D1::RoundedRect(rect, radius, radius);
            if (slateShadowBrush) {
                m_renderTarget->DrawRoundedRectangle(rrect, slateShadowBrush.Get(), 2.6f * scale);
            }
            m_renderTarget->DrawRoundedRectangle(rrect, m_borderBrush.Get(), 1.6f * scale);
        } else {
            if (slateShadowBrush) {
                m_renderTarget->DrawRectangle(rect, slateShadowBrush.Get(), 2.6f * scale);
            }
            m_renderTarget->DrawRectangle(rect, m_borderBrush.Get(), 1.6f * scale);
        }
    }

    // 2. 控制点：直角选区展示八个锚点；开启圆角 (effectiveRadius > 2px) 时隐藏四角悬空圆点，仅展示紧贴四条直边的四个中点锚点
    float cx = (rect.left + rect.right) / 2;
    float cy = (rect.top + rect.bottom) / 2;

    D2D1_POINT_2F controls[] = {
        {rect.left, rect.top}, {cx, rect.top}, {rect.right, rect.top},
        {rect.left, cy}, {rect.right, cy},
        {rect.left, rect.bottom}, {cx, rect.bottom}, {rect.right, rect.bottom}
    };

    const bool hideCornerDots = (effectiveRadius > 2.0f * scale);
    const float dotRadius = 4.5f * scale;
    for (size_t idx = 0; idx < 8; ++idx) {
        if (hideCornerDots && (idx == 0 || idx == 2 || idx == 5 || idx == 7)) {
            continue;
        }
        const auto& pt = controls[idx];
        if (slateShadowBrush) {
            m_renderTarget->FillEllipse(
                D2D1::Ellipse(D2D1::Point2F(pt.x, pt.y + 0.8f * scale), dotRadius + 0.8f * scale, dotRadius + 0.8f * scale),
                slateShadowBrush.Get());
        }
        auto ellipse = D2D1::Ellipse(pt, dotRadius, dotRadius);
        if (handleWhiteBrush) {
            m_renderTarget->FillEllipse(ellipse, handleWhiteBrush.Get());
        }
        if (slateRingBrush) {
            m_renderTarget->DrawEllipse(ellipse, slateRingBrush.Get(), 1.35f * scale);
        }
    }

    // 3. Figma / PixPin 级内侧圆角调节手柄（小选区内部彻底隐藏手柄，避免遮挡微型内容，改由外部工具栏调节）
    // 当光标正悬停在当前激活矩形标注的内角圆角手柄上时，静默退避选区圆角手柄，避免同角双圆环视觉冲突
    POINT selectionCornerCursor = state.currentCursor;
    if (!state.isAdjustingCornerRadius &&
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

void CaptureRenderer::drawSizeInfo(const D2D1_RECT_F& rect, CaptureState& state) {
    const float scale = resolveCaptureToolbarUiScale(state, resolveCaptureViewportBounds(state, rect, m_renderTarget->GetSize()));
    const bool zh = isCaptureUiChinese();
    const auto overlayState = state.state.load();
    const bool hasLockedSelection =
        ((int)overlayState == (int)OverlayState::Selected ||
         (int)overlayState == (int)OverlayState::Marking);

    int rawW = static_cast<int>(std::round(rect.right - rect.left));
    int rawH = static_cast<int>(std::round(rect.bottom - rect.top));
    int posX = hasLockedSelection
        ? static_cast<int>(std::round(rect.left))
        : static_cast<int>(state.currentCursor.x >= 0 ? state.currentCursor.x : rect.left);
    int posY = hasLockedSelection
        ? static_cast<int>(std::round(rect.top))
        : static_cast<int>(state.currentCursor.y >= 0 ? state.currentCursor.y : rect.top);

    // 根据 px / dp 单位换算，将主数字与单位后缀拆分为独立排印层级
    const bool isDpMode = (state.sizeUnit == CaptureState::SizeUnit::DeviceIndependentPixel);
    int displayW = isDpMode
        ? static_cast<int>(std::round(rawW / (state.dpiScale > 0.0f ? state.dpiScale : 1.0f))) : rawW;
    int displayH = isDpMode
        ? static_cast<int>(std::round(rawH / (state.dpiScale > 0.0f ? state.dpiScale : 1.0f))) : rawH;
    const std::wstring unitTagStr = state.showUnitInHud ? (isDpMode ? L"dp" : L"px") : L"";

    const std::wstring posStr = state.showPositionInHud
        ? std::format(L"{}, {}", posX, posY) : L"";
    const std::wstring mainSizeStr = std::format(L"{} \u00D7 {}", displayW, displayH);

    // 原地行内精确尺寸编辑态：计算固定清爽双输入框尺寸，保证与普通尺寸胶囊平稳过渡不跳动
    const bool isInlineEditing = hasLockedSelection && state.sizeInlineEdit.active;
    const float editBoxW = 54.0f * scale;
    const float editBoxH = 24.0f * scale;
    const float editCrossW = 16.0f * scale;
    const float editHintW = 24.0f * scale;

    std::vector<std::wstring> badges;
    if (state.aspectRatio != AspectRatioPreset::Free) {
        switch (state.aspectRatio) {
            case AspectRatioPreset::Ratio_16_9:   badges.push_back(L"16:9"); break;
            case AspectRatioPreset::Ratio_4_3:    badges.push_back(L"4:3"); break;
            case AspectRatioPreset::Ratio_1_1:    badges.push_back(L"1:1"); break;
            case AspectRatioPreset::Ratio_Golden: badges.push_back(L"1.618:1"); break;
            default: break;
        }
    }
    const float effectiveRadius = state.effectiveCornerRadius();
    if (effectiveRadius > 0.5f) {
        badges.push_back(std::format(L"R{}px", static_cast<int>(effectiveRadius)));
    }
    if (state.beautyShell.enabled) {
        badges.push_back(tools3000::core::trWCstrFor(zh, L"外壳", L"Shell"));
    }

    auto measureSpanWidth = [&](const std::wstring& txt, IDWriteTextFormat* fmt, float fallbackPerChar) -> float {
        if (txt.empty()) return 0.0f;
        float w = static_cast<float>(txt.size()) * fallbackPerChar * scale;
        if (m_dwriteFactory && fmt) {
            ComPtr<IDWriteTextLayout> layout;
            if (SUCCEEDED(m_dwriteFactory->CreateTextLayout(
                    txt.c_str(), static_cast<UINT32>(txt.size()),
                    fmt, 2000.0f * scale, 60.0f * scale, layout.GetAddressOf())) && layout) {
                DWRITE_TEXT_METRICS tm{};
                if (SUCCEEDED(layout->GetMetrics(&tm)) && tm.width > 0.0f) {
                    w = tm.widthIncludingTrailingWhitespace > tm.width
                        ? tm.widthIncludingTrailingWhitespace : tm.width;
                }
            }
        }
        return std::ceil(w);
    };

    IDWriteTextFormat* primaryFmt = m_hudPrimaryFormat ? m_hudPrimaryFormat.Get() : m_infoTextFormat.Get();
    IDWriteTextFormat* badgeFmt = m_hudBadgeFormat ? m_hudBadgeFormat.Get() : m_infoTextFormat.Get();

    const float padX = 13.0f * scale;
    const float iconSz = 14.0f * scale;
    const float iconGap = 8.0f * scale;
    const float dividerZone = 13.0f * scale;
    const float badgePadX = 7.0f * scale;
    const float badgeGap = 6.0f * scale;
    const float chevronZone = 18.0f * scale;

    const float posW = posStr.empty() ? 0.0f : measureSpanWidth(posStr, badgeFmt, 7.6f);
    const float mainW = measureSpanWidth(mainSizeStr, primaryFmt, 9.6f);
    const float unitGap = unitTagStr.empty() ? 0.0f : (5.0f * scale);
    const float rawUnitW = unitTagStr.empty() ? 0.0f : measureSpanWidth(unitTagStr, badgeFmt, 7.4f);
    const float unitW = unitTagStr.empty()
        ? 0.0f
        : (isDpMode ? (rawUnitW + 10.0f * scale) : (rawUnitW + 2.0f * scale));

    std::vector<float> badgeWidths;
    badgeWidths.reserve(badges.size());
    float totalBadgesW = 0.0f;
    for (const auto& b : badges) {
        float bw = measureSpanWidth(b, badgeFmt, 8.0f) + badgePadX * 2.0f;
        badgeWidths.push_back(bw);
        totalBadgesW += badgeGap + bw;
    }

    const float labelW = isInlineEditing
        ? (padX + iconSz + iconGap + editBoxW + editCrossW + editBoxW + 6.0f * scale + editHintW + padX)
        : (padX + iconSz + iconGap +
           (posW > 0.0f ? (posW + dividerZone) : 0.0f) +
           mainW + unitGap + unitW + totalBadgesW + chevronZone + padX);
    const float labelH = 36.0f * scale;

    const auto surfaceSize = m_renderTarget->GetSize();

    // 仅在选区已锁定（Selected/Marking）时构建工具栏几何布局并提供工具栏障碍物矩形；
    // 在初始未选区（Selecting）悬停探测窗口预览阶段不构建工具栏，也不驱赶左下角快捷键 HUD。
    if (hasLockedSelection) {
        rebuildCaptureToolbar(state, rect, surfaceSize);
    }

    std::vector<HudObstacle> obstacles;
    if (hasLockedSelection) {
        if (state.primaryToolbarRect.right > state.primaryToolbarRect.left &&
            state.primaryToolbarRect.bottom > state.primaryToolbarRect.top) {
            obstacles.push_back({state.primaryToolbarRect, HudObstacleType::PrimaryToolbar, 2.5f});
        }
        if (!state.secondaryToolbarButtons.empty() &&
            state.secondaryToolbarRect.right > state.secondaryToolbarRect.left &&
            state.secondaryToolbarRect.bottom > state.secondaryToolbarRect.top) {
            obstacles.push_back({state.secondaryToolbarRect, HudObstacleType::SecondaryToolbar, 2.0f});
        }
        if (!state.selectionSideButtons.empty() &&
            state.selectionSideRect.right > state.selectionSideRect.left &&
            state.selectionSideRect.bottom > state.selectionSideRect.top) {
            obstacles.push_back({state.selectionSideRect, HudObstacleType::SecondaryToolbar, 2.0f});
        }
        if (state.openSubmenu != SubmenuType::None &&
            state.openSubmenuRect.right > state.openSubmenuRect.left &&
            state.openSubmenuRect.bottom > state.openSubmenuRect.top) {
            obstacles.push_back({state.openSubmenuRect, HudObstacleType::SecondaryToolbar, 2.2f});
        }
        if (state.sliderPopup.type != SliderPopupType::None &&
            state.sliderPopup.popupRect.right > state.sliderPopup.popupRect.left &&
            state.sliderPopup.popupRect.bottom > state.sliderPopup.popupRect.top) {
            obstacles.push_back({state.sliderPopup.popupRect, HudObstacleType::SecondaryToolbar, 2.2f});
        }
        if (state.dropdownMenu.type != DropdownType::None && !state.dropdownMenu.items.empty()) {
            D2D1_RECT_F dmRect = state.dropdownMenu.items.front().rect;
            for (const auto& item : state.dropdownMenu.items) {
                dmRect.left = (std::min)(dmRect.left, item.rect.left);
                dmRect.top = (std::min)(dmRect.top, item.rect.top);
                dmRect.right = (std::max)(dmRect.right, item.rect.right);
                dmRect.bottom = (std::max)(dmRect.bottom, item.rect.bottom);
            }
            obstacles.push_back({dmRect, HudObstacleType::SecondaryToolbar, 2.2f});
            if (state.dropdownMenu.childMenuRect.right > state.dropdownMenu.childMenuRect.left &&
                state.dropdownMenu.childMenuRect.bottom > state.dropdownMenu.childMenuRect.top) {
                obstacles.push_back({state.dropdownMenu.childMenuRect, HudObstacleType::SecondaryToolbar, 2.2f});
            }
        }
        if (!state.detectedQrText.empty() &&
            state.qrChipRect.right > state.qrChipRect.left &&
            state.qrChipRect.bottom > state.qrChipRect.top) {
            obstacles.push_back({state.qrChipRect, HudObstacleType::SecondaryToolbar, 2.0f});
        }
    }
    if (ShortcutHintOverlay::instance().isVisible()) {
        RECT hintRect = ShortcutHintOverlay::instance().getBounds();
        if (hintRect.right > hintRect.left && hintRect.bottom > hintRect.top) {
            int vx = GetSystemMetrics(SM_XVIRTUALSCREEN);
            int vy = GetSystemMetrics(SM_YVIRTUALSCREEN);
            RECT winRc{};
            if (m_hwnd && IsWindow(m_hwnd) && GetWindowRect(m_hwnd, &winRc)) {
                vx = winRc.left;
                vy = winRc.top;
            }
            obstacles.push_back({
                D2D1::RectF(static_cast<float>(hintRect.left - vx), static_cast<float>(hintRect.top - vy),
                            static_cast<float>(hintRect.right - vx), static_cast<float>(hintRect.bottom - vy)),
                HudObstacleType::ActiveAnnotation,
                2.0f
            });
        }
    }

    // 1. 注册 8 个调节手柄热区为障碍物，杜绝尺寸胶囊遮挡把手与圆角指示点
    const float handleBoxR = 12.0f * scale;
    const float cx = (rect.left + rect.right) * 0.5f;
    const float cy = (rect.top + rect.bottom) * 0.5f;
    const D2D1_POINT_2F handlePoints[8] = {
        {rect.left, rect.top}, {cx, rect.top}, {rect.right, rect.top},
        {rect.left, cy},                       {rect.right, cy},
        {rect.left, rect.bottom}, {cx, rect.bottom}, {rect.right, rect.bottom}
    };
    for (const auto& hp : handlePoints) {
        obstacles.push_back({
            D2D1::RectF(hp.x - handleBoxR, hp.y - handleBoxR, hp.x + handleBoxR, hp.y + handleBoxR),
            HudObstacleType::SelectionHandle,
            1.5f
        });
    }

    // 2. 注册所有截图标注框（文本框、矩形、箭头、序列号等）为障碍物，彻底杜绝挡住标注
    for (const auto& elem : state.markup.elements()) {
        if (!elem) continue;
        cv::Rect bbox = elem->getBoundingBox();
        if (bbox.width <= 0 || bbox.height <= 0) continue;
        if (elem->supportsRotation() && transform2d::isRotated(elem->rotationDeg)) {
            bbox = transform2d::computeWorldAabb(bbox, elem->rotationDeg);
        }
        float bLeft = rect.left + static_cast<float>(bbox.x);
        float bTop = rect.top + static_cast<float>(bbox.y);
        float bRight = bLeft + static_cast<float>(bbox.width);
        float bBottom = bTop + static_cast<float>(bbox.height);
        obstacles.push_back({D2D1::RectF(bLeft, bTop, bRight, bBottom), HudObstacleType::ActiveAnnotation, 2.0f});
    }

    // 3. 正在绘制图元（isMarking）时的动态拉框预览避让
    if (state.isMarking) {
        float mx1 = (std::min)(static_cast<float>(state.markupStart.x), static_cast<float>(state.markupEnd.x));
        float my1 = (std::min)(static_cast<float>(state.markupStart.y), static_cast<float>(state.markupEnd.y));
        float mx2 = (std::max)(static_cast<float>(state.markupStart.x), static_cast<float>(state.markupEnd.x));
        float my2 = (std::max)(static_cast<float>(state.markupStart.y), static_cast<float>(state.markupEnd.y));
        const float pad = 8.0f * scale;
        obstacles.push_back({D2D1::RectF(mx1 - pad, my1 - pad, mx2 + pad, my2 + pad), HudObstacleType::ActiveAnnotation, 2.2f});
    }

    D2D1_RECT_F curMonRect{}, curWorkRect{};
    resolveMonitorBoundsInCanvas(
        static_cast<float>(state.currentCursor.x),
        static_cast<float>(state.currentCursor.y),
        surfaceSize, curMonRect, curWorkRect);
    const D2D1_SIZE_F localWorkSize = D2D1::SizeF(
        (std::max)(64.0f, curWorkRect.right - curWorkRect.left),
        (std::max)(64.0f, curWorkRect.bottom - curWorkRect.top));

    // 3.5. 预选/拖拽阶段像素取色放大镜（Loupe）与动态放大镜（Magnifier）几何避让
    if (!hasLockedSelection || state.dragging) {
        const D2D1_RECT_F localLoupe = computeSelectionLoupeRect(
            static_cast<float>(state.currentCursor.x) - curWorkRect.left,
            static_cast<float>(state.currentCursor.y) - curWorkRect.top,
            localWorkSize, scale);
        state.loupeHudRect = D2D1::RectF(
            localLoupe.left + curWorkRect.left,
            localLoupe.top + curWorkRect.top,
            localLoupe.right + curWorkRect.left,
            localLoupe.bottom + curWorkRect.top);
        obstacles.push_back({state.loupeHudRect, HudObstacleType::Cursor, 4.0f});
    } else if (state.currentTool == MarkupTool::Magnifier && !state.isMarking && !state.isManipulating) {
        const float magR = (static_cast<float>(state.dynamicMagnifierRadius) + 12.0f) * scale;
        const float curFx = static_cast<float>(state.currentCursor.x);
        const float curFy = static_cast<float>(state.currentCursor.y);
        obstacles.push_back({
            D2D1::RectF(curFx - magR, curFy - magR, curFx + magR, curFy + magR),
            HudObstacleType::Cursor,
            3.5f
        });
    }

    // 4. 光标避让策略：
    // 展开尺寸菜单时用户正在点击菜单选项，不主动躲避光标；
    // 处于预选探测(!hasLockedSelection)、拖拽、调整选区、手柄操作、图元绘制或光标进入选区内部/靠近把手时，强力避让光标
    const bool isInteracting = state.dragging || state.isMarking || state.isManipulating ||
                               state.isAdjustingSelection || state.isAdjustingCornerRadius;
    const float handleSafeR = 26.0f * scale;
    bool nearAnyHandle = false;
    for (const auto& hp : handlePoints) {
        if (std::hypot(static_cast<float>(state.currentCursor.x) - hp.x,
                       static_cast<float>(state.currentCursor.y) - hp.y) <= handleSafeR) {
            nearAnyHandle = true;
            break;
        }
    }
    const bool cursorInsideSelection = (state.currentCursor.x >= rect.left && state.currentCursor.x <= rect.right &&
                                        state.currentCursor.y >= rect.top && state.currentCursor.y <= rect.bottom);

    if (!state.isSizeMenuOpen) {
        float curSafeR = 28.0f * scale;
        D2D1_RECT_F cursorObstacle = D2D1::RectF(
            static_cast<float>(state.currentCursor.x) - curSafeR,
            static_cast<float>(state.currentCursor.y) - curSafeR,
            static_cast<float>(state.currentCursor.x) + curSafeR,
            static_cast<float>(state.currentCursor.y) + curSafeR);
        if (!hasLockedSelection || isInteracting || nearAnyHandle || cursorInsideSelection) {
            obstacles.push_back({cursorObstacle, HudObstacleType::Cursor, 3.0f});
        }
    }

    HudPlacementConfig hudCfg;
    hudCfg.edgeGap = 16.0f;
    hudCfg.screenMargin = 8.0f;
    hudCfg.cursorSafeRadius = 28.0f;
    hudCfg.stabilityBonus = 45.0f;
    hudCfg.allowInsideCandidates = true;
    hudCfg.avoidCursor = true;

    const D2D1_RECT_F localAnchorRect = D2D1::RectF(
        rect.left - curWorkRect.left,
        rect.top - curWorkRect.top,
        rect.right - curWorkRect.left,
        rect.bottom - curWorkRect.top);
    std::vector<HudObstacle> localObstacles;
    localObstacles.reserve(obstacles.size());
    for (const auto& obs : obstacles) {
        localObstacles.push_back({
            D2D1::RectF(obs.rect.left - curWorkRect.left,
                        obs.rect.top - curWorkRect.top,
                        obs.rect.right - curWorkRect.left,
                        obs.rect.bottom - curWorkRect.top),
            obs.type,
            obs.weight
        });
    }

    auto placement = HudAvoidanceEngine::solvePlacement(
        localAnchorRect, labelW, labelH, localWorkSize, localObstacles, hudCfg, scale, state.lastSizeHudEdge);

    state.lastSizeHudEdge = static_cast<int>(placement.edge);
    auto pillRect = D2D1::RectF(
        placement.rect.left + curWorkRect.left,
        placement.rect.top + curWorkRect.top,
        placement.rect.right + curWorkRect.left,
        placement.rect.bottom + curWorkRect.top);
    state.sizeHudRect = pillRect;

    float labelX = pillRect.left;
    float labelY = pillRect.top;

    // 判定鼠标悬停状态
    bool isHovered = (state.currentCursor.x >= pillRect.left && state.currentCursor.x <= pillRect.right &&
                      state.currentCursor.y >= pillRect.top && state.currentCursor.y <= pillRect.bottom);
    state.isSizeHudHovered = isHovered;

    const float pillRadius = 11.0f * scale;
    auto pillRounded = D2D1::RoundedRect(pillRect, pillRadius, pillRadius);

    // 1. 统一复用动态明暗主题微晶浮岛底板（雪瓷白 / 黑曜石微晶玻璃 + 动态强调色）
    CapturePaletteScope paletteScope(m_displayPalette.forRect(m_hwnd, pillRect));
    const auto pal = FloatingGlassBar::resolveThemePalette();
    const bool activeState = isHovered || state.isSizeMenuOpen || isInlineEditing;
    FloatingGlassBar::drawGlassPanel(m_renderTarget.Get(), pillRect, pillRadius, pal.isDark);

    ComPtr<ID2D1SolidColorBrush> pillBorder, pillText, posTextBrush, accentBrush, dividerBrush, subPillBg, subPillBorder;
    m_renderTarget->CreateSolidColorBrush(
        activeState ? pal.accentBorder : pal.panelBorder,
        pillBorder.GetAddressOf());
    m_renderTarget->CreateSolidColorBrush(pal.primaryText, pillText.GetAddressOf());
    m_renderTarget->CreateSolidColorBrush(pal.secondaryText, posTextBrush.GetAddressOf());
    m_renderTarget->CreateSolidColorBrush(pal.accentText, accentBrush.GetAddressOf());
    m_renderTarget->CreateSolidColorBrush(pal.divider, dividerBrush.GetAddressOf());
    m_renderTarget->CreateSolidColorBrush(
        activeState ? pal.hoverBg : pal.accentSoftBg,
        subPillBg.GetAddressOf());
    m_renderTarget->CreateSolidColorBrush(
        pal.accentBorder,
        subPillBorder.GetAddressOf());

    if (activeState && pillBorder) {
        m_renderTarget->DrawRoundedRectangle(pillRounded, pillBorder.Get(), 1.0f * scale);
    }

    // 3. 多段式结构化仪表渲染
    float cursorX = labelX + padX;
    const float midY = labelY + labelH * 0.5f;

    // 3.1 左侧四角取景框矢量图标
    if (accentBrush) {
        const float ix1 = cursorX + 1.0f * scale;
        const float iy1 = midY - iconSz * 0.5f + 1.0f * scale;
        const float ix2 = cursorX + iconSz - 1.0f * scale;
        const float iy2 = midY + iconSz * 0.5f - 1.0f * scale;
        const float arm = 4.2f * scale;
        const float sw = 1.6f * scale;
        m_renderTarget->DrawLine(D2D1::Point2F(ix1, iy1 + arm), D2D1::Point2F(ix1, iy1), accentBrush.Get(), sw);
        m_renderTarget->DrawLine(D2D1::Point2F(ix1, iy1), D2D1::Point2F(ix1 + arm, iy1), accentBrush.Get(), sw);
        m_renderTarget->DrawLine(D2D1::Point2F(ix2 - arm, iy1), D2D1::Point2F(ix2, iy1), accentBrush.Get(), sw);
        m_renderTarget->DrawLine(D2D1::Point2F(ix2, iy1), D2D1::Point2F(ix2, iy1 + arm), accentBrush.Get(), sw);
        m_renderTarget->DrawLine(D2D1::Point2F(ix1, iy2 - arm), D2D1::Point2F(ix1, iy2), accentBrush.Get(), sw);
        m_renderTarget->DrawLine(D2D1::Point2F(ix1, iy2), D2D1::Point2F(ix1 + arm, iy2), accentBrush.Get(), sw);
        m_renderTarget->DrawLine(D2D1::Point2F(ix2 - arm, iy2), D2D1::Point2F(ix2, iy2), accentBrush.Get(), sw);
        m_renderTarget->DrawLine(D2D1::Point2F(ix2, iy2), D2D1::Point2F(ix2, iy2 - arm), accentBrush.Get(), sw);
    }
    cursorX += iconSz + iconGap;

    // 3.1b 原地精确尺寸输入模式：[ W ] × [ H ] px
    if (isInlineEditing) {
        const float boxTop = midY - editBoxH * 0.5f;
        const D2D1_RECT_F wBox = D2D1::RectF(cursorX, boxTop, cursorX + editBoxW, boxTop + editBoxH);
        cursorX += editBoxW;
        const D2D1_RECT_F xBox = D2D1::RectF(cursorX, labelY, cursorX + editCrossW, labelY + labelH);
        cursorX += editCrossW;
        const D2D1_RECT_F hBox = D2D1::RectF(cursorX, boxTop, cursorX + editBoxW, boxTop + editBoxH);
        cursorX += editBoxW + 6.0f * scale;
        const D2D1_RECT_F unitBox = D2D1::RectF(cursorX, labelY, pillRect.right - padX * 0.6f, labelY + labelH);

        state.sizeInlineEdit.widthBoxRect = wBox;
        state.sizeInlineEdit.heightBoxRect = hBox;
        state.sizeHudAspectBadgeRect = D2D1::RectF(0.0f, 0.0f, 0.0f, 0.0f);

        ComPtr<ID2D1SolidColorBrush> inputBg, inputInactiveBorder, inputActiveBorder, caretBrush;
        m_renderTarget->CreateSolidColorBrush(
            pal.isDark ? D2D1::ColorF(1.0f, 1.0f, 1.0f, 0.08f) : D2D1::ColorF(1.0f, 1.0f, 1.0f, 0.96f),
            inputBg.GetAddressOf());
        m_renderTarget->CreateSolidColorBrush(pal.panelBorder, inputInactiveBorder.GetAddressOf());
        m_renderTarget->CreateSolidColorBrush(pal.accent, inputActiveBorder.GetAddressOf());
        m_renderTarget->CreateSolidColorBrush(pal.accent, caretBrush.GetAddressOf());

        const bool showCaret = ((GetTickCount() - state.sizeInlineEdit.lastInputTick) < 500u) ||
                               ((GetTickCount() / 500u) % 2u == 0u);
        auto drawEditField = [&](const D2D1_RECT_F& box, const std::wstring& txt, bool focused) {
            const auto rr = D2D1::RoundedRect(box, 5.5f * scale, 5.5f * scale);
            if (inputBg) m_renderTarget->FillRoundedRectangle(rr, inputBg.Get());
            ID2D1Brush* bBr = focused ? inputActiveBorder.Get() : inputInactiveBorder.Get();
            if (bBr) m_renderTarget->DrawRoundedRectangle(rr, bBr, (focused ? 1.5f : 0.9f) * scale);
            if (primaryFmt && pillText) {
                TextFormatScope sc(primaryFmt, DWRITE_TEXT_ALIGNMENT_CENTER,
                                   DWRITE_PARAGRAPH_ALIGNMENT_CENTER, DWRITE_WORD_WRAPPING_NO_WRAP);
                m_renderTarget->DrawTextW(txt.c_str(), static_cast<UINT32>(txt.size()),
                                          primaryFmt, box, pillText.Get(), D2D1_DRAW_TEXT_OPTIONS_CLIP);
            }
            if (focused && showCaret && caretBrush) {
                const float tw = txt.empty() ? 0.0f : measureSpanWidth(txt, primaryFmt, 8.2f);
                const float cxCaret = (std::min)(box.right - 4.0f * scale, (box.left + box.right) * 0.5f + tw * 0.5f + 1.5f * scale);
                m_renderTarget->DrawLine(
                    D2D1::Point2F(cxCaret, box.top + 4.5f * scale),
                    D2D1::Point2F(cxCaret, box.bottom - 4.5f * scale),
                    caretBrush.Get(), 1.5f * scale);
            }
        };

        drawEditField(wBox, state.sizeInlineEdit.widthBuf, !state.sizeInlineEdit.editingHeight);
        if (badgeFmt && posTextBrush) {
            TextFormatScope sc(badgeFmt, DWRITE_TEXT_ALIGNMENT_CENTER,
                               DWRITE_PARAGRAPH_ALIGNMENT_CENTER, DWRITE_WORD_WRAPPING_NO_WRAP);
            m_renderTarget->DrawTextW(L"\u00D7", 1, badgeFmt, xBox, posTextBrush.Get());
        }
        drawEditField(hBox, state.sizeInlineEdit.heightBuf, state.sizeInlineEdit.editingHeight);
        if (badgeFmt && accentBrush) {
            TextFormatScope sc(badgeFmt, DWRITE_TEXT_ALIGNMENT_LEADING,
                               DWRITE_PARAGRAPH_ALIGNMENT_CENTER, DWRITE_WORD_WRAPPING_NO_WRAP);
            m_renderTarget->DrawTextW(L"px", 2, badgeFmt, unitBox, accentBrush.Get());
        }
        return;
    }

    // 3.2 可选光标/选区坐标段 + 竖向微晶刻痕
    if (!posStr.empty() && badgeFmt && posTextBrush) {
        TextFormatScope scope(badgeFmt, DWRITE_TEXT_ALIGNMENT_LEADING, DWRITE_PARAGRAPH_ALIGNMENT_CENTER);
        m_renderTarget->DrawTextW(
            posStr.c_str(), static_cast<UINT32>(posStr.size()), badgeFmt,
            D2D1::RectF(cursorX, labelY, cursorX + posW + 4.0f * scale, labelY + labelH),
            posTextBrush.Get());
        cursorX += posW;
        if (dividerBrush) {
            const float divX = cursorX + dividerZone * 0.5f;
            m_renderTarget->DrawLine(
                D2D1::Point2F(divX, labelY + 9.5f * scale),
                D2D1::Point2F(divX, labelY + labelH - 9.5f * scale),
                dividerBrush.Get(), 1.0f * scale);
        }
        cursorX += dividerZone;
    }

    // 3.3 主尺寸数字段 (W × H) + 独立排印的单位后缀 (px / dp)
    if (primaryFmt && pillText) {
        TextFormatScope scope(primaryFmt, DWRITE_TEXT_ALIGNMENT_LEADING, DWRITE_PARAGRAPH_ALIGNMENT_CENTER, DWRITE_WORD_WRAPPING_NO_WRAP);
        m_renderTarget->DrawTextW(
            mainSizeStr.c_str(), static_cast<UINT32>(mainSizeStr.size()), primaryFmt,
            D2D1::RectF(cursorX, labelY, cursorX + mainW + 6.0f * scale, labelY + labelH),
            pillText.Get());
        cursorX += mainW;
    }

    if (!unitTagStr.empty() && badgeFmt) {
        cursorX += unitGap;
        if (isDpMode) {
            // dp 逻辑像素换算态：以精致温润晨雾紫晶微晶胶囊凸显，一眼区分物理与逻辑尺寸
            const float unitChipH = 20.0f * scale;
            const float unitTop = midY - unitChipH * 0.5f;
            D2D1_RECT_F uRect = D2D1::RectF(cursorX, unitTop, cursorX + unitW, unitTop + unitChipH);
            auto uRound = D2D1::RoundedRect(uRect, 5.0f * scale, 5.0f * scale);
            if (subPillBg) m_renderTarget->FillRoundedRectangle(uRound, subPillBg.Get());
            if (subPillBorder) m_renderTarget->DrawRoundedRectangle(uRound, subPillBorder.Get(), 0.9f * scale);
            if (accentBrush) {
                TextFormatScope uScope(badgeFmt, DWRITE_TEXT_ALIGNMENT_CENTER, DWRITE_PARAGRAPH_ALIGNMENT_CENTER, DWRITE_WORD_WRAPPING_NO_WRAP);
                m_renderTarget->DrawTextW(unitTagStr.c_str(), static_cast<UINT32>(unitTagStr.size()), badgeFmt, uRect, accentBrush.Get());
            }
        } else if (posTextBrush) {
            // px 物理像素默认态：采用暖月银次级字号并自然微沉 0.8px 对齐大数字视觉基线，清爽不抢戏
            TextFormatScope uScope(badgeFmt, DWRITE_TEXT_ALIGNMENT_LEADING, DWRITE_PARAGRAPH_ALIGNMENT_CENTER, DWRITE_WORD_WRAPPING_NO_WRAP);
            m_renderTarget->DrawTextW(
                unitTagStr.c_str(), static_cast<UINT32>(unitTagStr.size()), badgeFmt,
                D2D1::RectF(cursorX, labelY + 0.8f * scale, cursorX + unitW + 4.0f * scale, labelY + labelH),
                posTextBrush.Get());
        }
        cursorX += unitW;
    }

    // 3.4 内嵌圆角微晶状态徽章 (比例锁定 / 圆角半径 / 美化外壳)
    state.sizeHudAspectBadgeRect = D2D1::RectF(0.0f, 0.0f, 0.0f, 0.0f);
    if (badgeFmt && accentBrush) {
        const float subH = 22.0f * scale;
        const float subTop = midY - subH * 0.5f;
        const float subRadius = 5.5f * scale;
        TextFormatScope scope(badgeFmt, DWRITE_TEXT_ALIGNMENT_CENTER, DWRITE_PARAGRAPH_ALIGNMENT_CENTER, DWRITE_WORD_WRAPPING_NO_WRAP);
        for (size_t i = 0; i < badges.size(); ++i) {
            cursorX += badgeGap;
            const float bw = badgeWidths[i];
            D2D1_RECT_F bRect = D2D1::RectF(cursorX, subTop, cursorX + bw, subTop + subH);
            if (i == 0 && state.aspectRatio != AspectRatioPreset::Free) {
                state.sizeHudAspectBadgeRect = bRect;
            }
            auto bRounded = D2D1::RoundedRect(bRect, subRadius, subRadius);
            if (subPillBg) m_renderTarget->FillRoundedRectangle(bRounded, subPillBg.Get());
            if (subPillBorder) m_renderTarget->DrawRoundedRectangle(bRounded, subPillBorder.Get(), 1.0f * scale);
            m_renderTarget->DrawTextW(
                badges[i].c_str(), static_cast<UINT32>(badges[i].size()), badgeFmt,
                bRect, accentBrush.Get());
            cursorX += bw;
        }
    }

    // 3.5 右侧下拉菜单指示微箭头（悬停或展开时点亮晨雾紫晶微光）
    ID2D1Brush* chevBrush = activeState && accentBrush ? accentBrush.Get() : posTextBrush.Get();
    if (chevBrush) {
        const float chevCx = pillRect.right - padX - 3.5f * scale;
        const float chevHalfW = 3.4f * scale;
        const float chevHalfH = 2.0f * scale;
        const float dir = state.isSizeMenuOpen ? -1.0f : 1.0f;
        m_renderTarget->DrawLine(
            D2D1::Point2F(chevCx - chevHalfW, midY - chevHalfH * dir),
            D2D1::Point2F(chevCx, midY + chevHalfH * dir),
            chevBrush, 1.5f * scale);
        m_renderTarget->DrawLine(
            D2D1::Point2F(chevCx, midY + chevHalfH * dir),
            D2D1::Point2F(chevCx + chevHalfW, midY - chevHalfH * dir),
            chevBrush, 1.5f * scale);
    }
}

void CaptureRenderer::drawSizeMenu(const D2D1_RECT_F& hudRect, CaptureState& state) {
    if (!state.isSizeMenuOpen || !m_renderTarget) return;

    const float scale = resolveCaptureToolbarUiScale(state, resolveCaptureViewportBounds(state, hudRect, m_renderTarget->GetSize()));
    const auto sz = m_renderTarget->GetSize();
    const D2D1_RECT_F vp = resolveCaptureViewportBounds(state, hudRect, sz);
    const auto lay = computeSizeMenuLayout(hudRect, sz, scale, &vp);
    const auto& menuRect = lay.menuRect;
    state.sizeMenuRect = menuRect;

    const float menuRadius = 11.0f * scale;
    const auto pal = FloatingGlassBar::resolveThemePalette();
    FloatingGlassBar::drawGlassPanel(m_renderTarget.Get(), menuRect, menuRadius, pal.isDark);

    ComPtr<ID2D1SolidColorBrush> dividerBrush;
    m_renderTarget->CreateSolidColorBrush(pal.divider, dividerBrush.GetAddressOf());

    ComPtr<ID2D1SolidColorBrush> segTrackBg, segTrackBorder, segActiveShadow, segActiveBg, segActiveBorder;
    ComPtr<ID2D1SolidColorBrush> primaryTextBrush, secondaryTextBrush, formulaTextBrush;
    ComPtr<ID2D1SolidColorBrush> rowHoverBg, switchOnBg, switchOffBg, knobShadowBrush, knobBrush;
    m_renderTarget->CreateSolidColorBrush(
        pal.isDark ? D2D1::ColorF(1.0f, 1.0f, 1.0f, 0.06f)
                   : D2D1::ColorF(241.0f / 255.0f, 245.0f / 255.0f, 249.0f / 255.0f, 0.98f),
        segTrackBg.GetAddressOf());
    m_renderTarget->CreateSolidColorBrush(pal.panelBorder, segTrackBorder.GetAddressOf());
    m_renderTarget->CreateSolidColorBrush(
        pal.isDark ? D2D1::ColorF(0.0f, 0.0f, 0.0f, 0.28f)
                   : D2D1::ColorF(15.0f / 255.0f, 23.0f / 255.0f, 42.0f / 255.0f, 0.07f),
        segActiveShadow.GetAddressOf());
    m_renderTarget->CreateSolidColorBrush(
        pal.isDark ? D2D1::ColorF(0.18f, 0.22f, 0.30f, 0.96f)
                   : D2D1::ColorF(1.0f, 1.0f, 1.0f, 1.0f),
        segActiveBg.GetAddressOf());
    m_renderTarget->CreateSolidColorBrush(pal.accentBorder, segActiveBorder.GetAddressOf());
    m_renderTarget->CreateSolidColorBrush(pal.primaryText, primaryTextBrush.GetAddressOf());
    m_renderTarget->CreateSolidColorBrush(pal.secondaryText, secondaryTextBrush.GetAddressOf());
    m_renderTarget->CreateSolidColorBrush(pal.mutedText, formulaTextBrush.GetAddressOf());
    m_renderTarget->CreateSolidColorBrush(pal.hoverBg, rowHoverBg.GetAddressOf());
    m_renderTarget->CreateSolidColorBrush(pal.accent, switchOnBg.GetAddressOf());
    m_renderTarget->CreateSolidColorBrush(
        pal.isDark ? D2D1::ColorF(1.0f, 1.0f, 1.0f, 0.16f)
                   : D2D1::ColorF(203.0f / 255.0f, 213.0f / 255.0f, 225.0f / 255.0f, 0.95f),
        switchOffBg.GetAddressOf());
    m_renderTarget->CreateSolidColorBrush(
        D2D1::ColorF(0.0f, 0.0f, 0.0f, pal.isDark ? 0.32f : 0.14f),
        knobShadowBrush.GetAddressOf());
    m_renderTarget->CreateSolidColorBrush(D2D1::ColorF(1.0f, 1.0f, 1.0f, 1.0f), knobBrush.GetAddressOf());

    const float curX = static_cast<float>(state.currentCursor.x);
    const float curY = static_cast<float>(state.currentCursor.y);
    const auto isCursorIn = [&](const D2D1_RECT_F& r) {
        return curX >= r.left && curX <= r.right && curY >= r.top && curY <= r.bottom;
    };

    // 2. 第 1 区：Apple Studio 级纯白立体浮起双联分段滑块 (px | dp Segmented Control)
    const auto trackRound = D2D1::RoundedRect(lay.segmentTrackRect, 7.5f * scale, 7.5f * scale);
    if (segTrackBg) m_renderTarget->FillRoundedRectangle(trackRound, segTrackBg.Get());
    if (segTrackBorder) m_renderTarget->DrawRoundedRectangle(trackRound, segTrackBorder.Get(), 0.9f * scale);

    const bool isPx = (state.sizeUnit == CaptureState::SizeUnit::Pixel);
    const D2D1_RECT_F& activeSeg = isPx ? lay.pxSegmentRect : lay.dpSegmentRect;
    const D2D1_RECT_F& inactiveSeg = isPx ? lay.dpSegmentRect : lay.pxSegmentRect;
    if (isCursorIn(inactiveSeg) && rowHoverBg) {
        m_renderTarget->FillRoundedRectangle(D2D1::RoundedRect(inactiveSeg, 5.5f * scale, 5.5f * scale), rowHoverBg.Get());
    }
    if (segActiveShadow) {
        const D2D1_RECT_F sRect = D2D1::RectF(activeSeg.left, activeSeg.top + 1.0f * scale, activeSeg.right, activeSeg.bottom + 1.5f * scale);
        m_renderTarget->FillRoundedRectangle(D2D1::RoundedRect(sRect, 5.5f * scale, 5.5f * scale), segActiveShadow.Get());
    }
    const auto activeSegRound = D2D1::RoundedRect(activeSeg, 5.5f * scale, 5.5f * scale);
    if (segActiveBg) m_renderTarget->FillRoundedRectangle(activeSegRound, segActiveBg.Get());
    if (segActiveBorder) m_renderTarget->DrawRoundedRectangle(activeSegRound, segActiveBorder.Get(), 0.9f * scale);

    IDWriteTextFormat* ctrlFmt = m_infoTextFormat ? m_infoTextFormat.Get() : m_hudBadgeFormat.Get();
    IDWriteTextFormat* badgeFmt = m_hudBadgeFormat ? m_hudBadgeFormat.Get() : ctrlFmt;
    if (ctrlFmt && primaryTextBrush && secondaryTextBrush) {
        TextFormatScope segScope(ctrlFmt, DWRITE_TEXT_ALIGNMENT_CENTER, DWRITE_PARAGRAPH_ALIGNMENT_CENTER, DWRITE_WORD_WRAPPING_NO_WRAP);
        const std::wstring pxLabel = state.toolbarLayoutChinese ? L"px 物理" : L"px";
        const std::wstring dpLabel = state.toolbarLayoutChinese ? L"dp 逻辑" : L"dp";
        m_renderTarget->DrawTextW(pxLabel.c_str(), static_cast<UINT32>(pxLabel.size()), ctrlFmt,
            lay.pxSegmentRect, isPx ? primaryTextBrush.Get() : secondaryTextBrush.Get());
        m_renderTarget->DrawTextW(dpLabel.c_str(), static_cast<UINT32>(dpLabel.size()), ctrlFmt,
            lay.dpSegmentRect, !isPx ? primaryTextBrush.Get() : secondaryTextBrush.Get());
    }

    // 3. 第 2 区：单行换算说明条（动态呈现当前显示器真实缩放比，零折行零重叠）
    const int scalePct = static_cast<int>(std::round(scale * 100.0f));
    const std::wstring formulaText = state.toolbarLayoutChinese
        ? std::format(L"dp = px \u00F7 {:.2g} ({}% \u7F29\u653E)", scale, scalePct)
        : std::format(L"dp = px \u00F7 {:.2g} ({}% scale)", scale, scalePct);
    if (badgeFmt && formulaTextBrush) {
        TextFormatScope fScope(badgeFmt, DWRITE_TEXT_ALIGNMENT_LEADING, DWRITE_PARAGRAPH_ALIGNMENT_CENTER, DWRITE_WORD_WRAPPING_NO_WRAP);
        m_renderTarget->DrawTextW(formulaText.c_str(), static_cast<UINT32>(formulaText.size()), badgeFmt,
            lay.formulaRect, formulaTextBrush.Get());
    }

    if (dividerBrush) {
        m_renderTarget->DrawLine(
            D2D1::Point2F(menuRect.left + 14.0f * scale, lay.dividerY),
            D2D1::Point2F(menuRect.right - 14.0f * scale, lay.dividerY),
            dividerBrush.Get(), 1.0f * scale);
    }

    // 4. 第 3 & 第 4 区：整行同轴对齐的开关项（深石墨开启态 + 浅银灰关闭态）
    auto drawToggleRow = [&](const D2D1_RECT_F& rowRect, const D2D1_RECT_F& swRect, const std::wstring& label, bool checked) {
        if (isCursorIn(rowRect) && rowHoverBg) {
            m_renderTarget->FillRoundedRectangle(D2D1::RoundedRect(rowRect, 6.0f * scale, 6.0f * scale), rowHoverBg.Get());
        }
        if (ctrlFmt && primaryTextBrush) {
            TextFormatScope rScope(ctrlFmt, DWRITE_TEXT_ALIGNMENT_LEADING, DWRITE_PARAGRAPH_ALIGNMENT_CENTER, DWRITE_WORD_WRAPPING_NO_WRAP);
            const D2D1_RECT_F labelRect = D2D1::RectF(
                menuRect.left + 14.0f * scale, rowRect.top,
                swRect.left - 8.0f * scale, rowRect.bottom);
            m_renderTarget->DrawTextW(label.c_str(), static_cast<UINT32>(label.size()), ctrlFmt,
                labelRect, primaryTextBrush.Get());
        }
        const float swH = swRect.bottom - swRect.top;
        const auto swRound = D2D1::RoundedRect(swRect, swH * 0.5f, swH * 0.5f);
        ID2D1Brush* trackBrush = checked ? switchOnBg.Get() : switchOffBg.Get();
        if (trackBrush) m_renderTarget->FillRoundedRectangle(swRound, trackBrush);
        if (knobBrush) {
            const float knobR = (swH - 4.0f * scale) * 0.5f;
            const float knobCx = checked ? (swRect.right - swH * 0.5f) : (swRect.left + swH * 0.5f);
            const float knobCy = (swRect.top + swRect.bottom) * 0.5f;
            if (knobShadowBrush) {
                m_renderTarget->FillEllipse(D2D1::Ellipse(D2D1::Point2F(knobCx, knobCy + 0.8f * scale), knobR, knobR), knobShadowBrush.Get());
            }
            m_renderTarget->FillEllipse(D2D1::Ellipse(D2D1::Point2F(knobCx, knobCy), knobR, knobR), knobBrush.Get());
        }
    };

    drawToggleRow(lay.positionRowRect, lay.positionSwitchRect,
                  state.toolbarLayoutChinese ? L"显示坐标" : L"Position",
                  state.showPositionInHud);
    drawToggleRow(lay.unitRowRect, lay.unitSwitchRect,
                  state.toolbarLayoutChinese ? L"显示单位" : L"Unit Suffix",
                  state.showUnitInHud);

    // 5. 第 5 区：常用固定像素预设芯片 + 自定义精确尺寸 (W × H)
    if (dividerBrush) {
        m_renderTarget->DrawLine(
            D2D1::Point2F(menuRect.left + 14.0f * scale, lay.presetsDividerY),
            D2D1::Point2F(menuRect.right - 14.0f * scale, lay.presetsDividerY),
            dividerBrush.Get(), 1.0f * scale);
    }

    if (badgeFmt && formulaTextBrush) {
        TextFormatScope hdrScope(badgeFmt, DWRITE_TEXT_ALIGNMENT_LEADING,
                                 DWRITE_PARAGRAPH_ALIGNMENT_CENTER, DWRITE_WORD_WRAPPING_NO_WRAP);
        const std::wstring hdrText = tools3000::core::trWCstrFor(
            state.toolbarLayoutChinese, L"常用像素尺寸", L"Common Sizes");
        m_renderTarget->DrawTextW(hdrText.c_str(), static_cast<UINT32>(hdrText.size()),
                                  badgeFmt, lay.presetsHeaderRect, formulaTextBrush.Get());
    }

    const int curSelW = std::abs(state.dragEnd.x - state.dragStart.x);
    const int curSelH = std::abs(state.dragEnd.y - state.dragStart.y);

    ComPtr<ID2D1SolidColorBrush> chipBg, chipBorder, chipActiveBg, chipActiveText;
    m_renderTarget->CreateSolidColorBrush(
        pal.isDark ? D2D1::ColorF(1.0f, 1.0f, 1.0f, 0.06f)
                   : D2D1::ColorF(15.0f / 255.0f, 23.0f / 255.0f, 42.0f / 255.0f, 0.045f),
        chipBg.GetAddressOf());
    m_renderTarget->CreateSolidColorBrush(pal.panelBorder, chipBorder.GetAddressOf());
    m_renderTarget->CreateSolidColorBrush(pal.accentSoftBg, chipActiveBg.GetAddressOf());
    m_renderTarget->CreateSolidColorBrush(pal.accentText, chipActiveText.GetAddressOf());

    if (badgeFmt) {
        TextFormatScope chipScope(badgeFmt, DWRITE_TEXT_ALIGNMENT_CENTER,
                                  DWRITE_PARAGRAPH_ALIGNMENT_CENTER, DWRITE_WORD_WRAPPING_NO_WRAP);
        for (size_t i = 0; i < CaptureSelectionGeometry::kCommonSizePresets.size(); ++i) {
            const auto& preset = CaptureSelectionGeometry::kCommonSizePresets[i];
            const auto& chipRc = lay.presetChipRects[i];
            const bool matched = (curSelW == preset.width && curSelH == preset.height);
            const bool hovered = isCursorIn(chipRc);
            const auto rr = D2D1::RoundedRect(chipRc, 6.0f * scale, 6.0f * scale);
            if (matched && chipActiveBg) {
                m_renderTarget->FillRoundedRectangle(rr, chipActiveBg.Get());
                if (segActiveBorder) m_renderTarget->DrawRoundedRectangle(rr, segActiveBorder.Get(), 1.0f * scale);
            } else {
                if (hovered && rowHoverBg) {
                    m_renderTarget->FillRoundedRectangle(rr, rowHoverBg.Get());
                } else if (chipBg) {
                    m_renderTarget->FillRoundedRectangle(rr, chipBg.Get());
                }
                if (chipBorder) m_renderTarget->DrawRoundedRectangle(rr, chipBorder.Get(), 0.85f * scale);
            }
            ID2D1Brush* txtBr = matched
                ? static_cast<ID2D1Brush*>(chipActiveText.Get())
                : static_cast<ID2D1Brush*>(primaryTextBrush.Get());
            if (txtBr && preset.label) {
                m_renderTarget->DrawTextW(preset.label, static_cast<UINT32>(wcslen(preset.label)),
                                          badgeFmt, chipRc, txtBr, D2D1_DRAW_TEXT_OPTIONS_CLIP);
            }
        }
    }

    // 底部全宽自定义精确尺寸行（点击原地激活 W×H 输入）
    const auto customRR = D2D1::RoundedRect(lay.customSizeRowRect, 6.5f * scale, 6.5f * scale);
    if (isCursorIn(lay.customSizeRowRect) && rowHoverBg) {
        m_renderTarget->FillRoundedRectangle(customRR, rowHoverBg.Get());
    } else if (chipBg) {
        m_renderTarget->FillRoundedRectangle(customRR, chipBg.Get());
    }
    if (chipBorder) {
        m_renderTarget->DrawRoundedRectangle(customRR, chipBorder.Get(), 0.85f * scale);
    }
    if (ctrlFmt && primaryTextBrush) {
        TextFormatScope cScope(ctrlFmt, DWRITE_TEXT_ALIGNMENT_LEADING,
                               DWRITE_PARAGRAPH_ALIGNMENT_CENTER, DWRITE_WORD_WRAPPING_NO_WRAP);
        const std::wstring customLabel = tools3000::core::trWCstrFor(
            state.toolbarLayoutChinese, L"自定义尺寸 (W \u00D7 H)", L"Custom Size (W x H)");
        const D2D1_RECT_F lblRc = D2D1::RectF(
            lay.customSizeRowRect.left + 8.0f * scale, lay.customSizeRowRect.top,
            lay.customSizeRowRect.right - 34.0f * scale, lay.customSizeRowRect.bottom);
        m_renderTarget->DrawTextW(customLabel.c_str(), static_cast<UINT32>(customLabel.size()),
                                  ctrlFmt, lblRc, primaryTextBrush.Get(), D2D1_DRAW_TEXT_OPTIONS_CLIP);
    }
    if (badgeFmt && chipActiveText) {
        TextFormatScope kScope(badgeFmt, DWRITE_TEXT_ALIGNMENT_TRAILING,
                               DWRITE_PARAGRAPH_ALIGNMENT_CENTER, DWRITE_WORD_WRAPPING_NO_WRAP);
        const D2D1_RECT_F hintRc = D2D1::RectF(
            lay.customSizeRowRect.right - 36.0f * scale, lay.customSizeRowRect.top,
            lay.customSizeRowRect.right - 8.0f * scale, lay.customSizeRowRect.bottom);
        m_renderTarget->DrawTextW(L"2x", 2, badgeFmt, hintRc, chipActiveText.Get());
    }
}

} // namespace tools3000::capture

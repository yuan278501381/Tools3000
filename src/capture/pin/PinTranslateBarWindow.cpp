// ─────────────────────────────────────────────────────────────────────────────
// PinTranslateBarWindow.cpp — 已翻译贴图独立外置无焦点微晶翻译对照与切语浮条实现
//
// 版权声明: Copyright (c) 2026 Yy1 (yuan278501381) & Tools3000 contributors.
// ─────────────────────────────────────────────────────────────────────────────

#include "capture/pin/PinTranslateBarWindow.h"
#include "capture/core/FloatingGlassBar.h"
#include "capture/pin/PinBorderChromeWindow.h"
#include "capture/pin/PinContextMenu.h"
#include "capture/pin/PinFloatingBarWindow.h"
#include "capture/pin/PinNoteCaptionWindow.h"
#include "capture/pin/PinNotePopup.h"
#include "core/config/ConfigManager.h"
#include "core/i18n/UiI18n.h"
#include "core/utils/DpiUtils.h"
#include "core/utils/DWriteFontUtils.h"
#include "core/utils/SharedGpuContext.h"
#include "core/utils/WinUtils.h"

#include <algorithm>
#include <cmath>
#include <utility>
#include <windowsx.h>

namespace tools3000::capture {

using Microsoft::WRL::ComPtr;

namespace {
constexpr const wchar_t* kTranslateBarWndClass = L"Tools3000_PinTranslateBarWindow";

HINSTANCE currentModuleInstance() noexcept {
    HMODULE hMod = nullptr;
    if (GetModuleHandleExW(
            GET_MODULE_HANDLE_EX_FLAG_FROM_ADDRESS | GET_MODULE_HANDLE_EX_FLAG_UNCHANGED_REFCOUNT,
            reinterpret_cast<LPCWSTR>(&currentModuleInstance),
            &hMod) && hMod) {
        return static_cast<HINSTANCE>(hMod);
    }
    return GetModuleHandleW(nullptr);
}

inline bool isValidRect(const RECT* r) noexcept {
    return r != nullptr && r->right > r->left && r->bottom > r->top;
}

inline bool rectsOverlapF(float l, float t, float r, float b, const RECT& o) noexcept {
    return l < static_cast<float>(o.right) && r > static_cast<float>(o.left) &&
           t < static_cast<float>(o.bottom) && b > static_cast<float>(o.top);
}

inline bool rectEquals(const RECT& a, const RECT& b) noexcept {
    return a.left == b.left && a.top == b.top && a.right == b.right && a.bottom == b.bottom;
}
} // namespace

bool PinTranslateBarWindow::s_classRegistered = false;

PinTranslateBarWindow& PinTranslateBarWindow::instance() {
    static PinTranslateBarWindow inst;
    return inst;
}

PinTranslateBarWindow::~PinTranslateBarWindow() {
    shutdown();
}

void PinTranslateBarWindow::releaseSurface() noexcept {
    m_backdropCache.reset();
    if (m_memDc) {
        if (m_oldBmp) {
            SelectObject(m_memDc, m_oldBmp);
            m_oldBmp = nullptr;
        }
        DeleteDC(m_memDc);
        m_memDc = nullptr;
    }
    if (m_dib) {
        DeleteObject(m_dib);
        m_dib = nullptr;
    }
    m_dibW = 0;
    m_dibH = 0;
}

void PinTranslateBarWindow::shutdown() noexcept {
    hide();
    if (m_hwnd && IsWindow(m_hwnd)) {
        KillTimer(m_hwnd, kTimerIdHoverBridge);
        DestroyWindow(m_hwnd);
    }
    m_hwnd = nullptr;
    if (s_classRegistered) {
        UnregisterClassW(kTranslateBarWndClass, currentModuleInstance());
        s_classRegistered = false;
    }
    m_textFmt.Reset();
    m_dcTarget.Reset();
    m_dwriteFactory.Reset();
    m_d2dFactory.Reset();
    m_cachedFontScale = 0.0f;
    m_cachedLangId = -1;
}

PinTranslateBarPlacement PinTranslateBarWindow::computeExternalPlacement(
    const RECT& pinScreenRect,
    float panelWidthPx,
    float panelHeightPx,
    float dpiScale,
    const RECT& workArea,
    const RECT* noteCaptionAvoidRect,
    const RECT* floatingBarAvoidRect) noexcept {
    PinTranslateBarPlacement out{};
    const float s = std::clamp(dpiScale > 0.0f ? dpiScale : 1.0f,
                               tools3000::core::dpi::MinUserUiScale,
                               tools3000::core::dpi::MaxEffectiveUiScale);
    const float shadow = std::ceil(kShadowMarginDip * s);
    const float gap = std::ceil(kDockGapDip * s);
    const float edgePad = std::ceil(4.0f * s);

    const float pW = (std::max)(36.0f * s, std::ceil(panelWidthPx));
    const float pH = (std::max)(24.0f * s, std::ceil(panelHeightPx));

    const float pinLeft = static_cast<float>(pinScreenRect.left);
    const float pinTop = static_cast<float>(pinScreenRect.top);
    const float pinRight = static_cast<float>(pinScreenRect.right);
    const float pinBottom = static_cast<float>(pinScreenRect.bottom);
    const float pinCx = (pinLeft + pinRight) * 0.5f;

    const bool hasWorkArea = (workArea.right > workArea.left && workArea.bottom > workArea.top);
    const float waLeft = hasWorkArea ? (static_cast<float>(workArea.left) + edgePad) : -1e6f;
    const float waRight = hasWorkArea ? (static_cast<float>(workArea.right) - edgePad) : 1e6f;
    const float waTop = hasWorkArea ? (static_cast<float>(workArea.top) + edgePad) : -1e6f;
    const float waBot = hasWorkArea ? (static_cast<float>(workArea.bottom) - edgePad) : 1e6f;

    auto clampHorizontal = [&](float rawX) noexcept {
        if (!hasWorkArea) return std::round(rawX);
        const float maxX = (std::max)(waLeft, waRight - pW);
        return std::round(std::clamp(rawX, waLeft, maxX));
    };
    auto clampVertical = [&](float rawY) noexcept {
        if (!hasWorkArea) return std::round(rawY);
        const float maxY = (std::max)(waTop, waBot - pH);
        return std::round(std::clamp(rawY, waTop, maxY));
    };

    const bool hasNote = isValidRect(noteCaptionAvoidRect);
    const bool hasBar = isValidRect(floatingBarAvoidRect);

    const float centeredX = clampHorizontal(pinCx - pW * 0.5f);

    // 1. 首选紧贴贴图正下方外侧（若存在备注胶囊或下方工具栏，自动下移避让 0 重叠）
    float belowY = std::round(pinBottom + gap);
    for (int pass = 0; pass < 4; ++pass) {
        bool shifted = false;
        if (hasNote && rectsOverlapF(centeredX, belowY, centeredX + pW, belowY + pH, *noteCaptionAvoidRect)) {
            belowY = std::round(static_cast<float>(noteCaptionAvoidRect->bottom) + gap);
            shifted = true;
        }
        if (hasBar && rectsOverlapF(centeredX, belowY, centeredX + pW, belowY + pH, *floatingBarAvoidRect)) {
            belowY = std::round(static_cast<float>(floatingBarAvoidRect->bottom) + gap);
            shifted = true;
        }
        if (!shifted) break;
    }
    const bool canBelow = !hasWorkArea || (belowY + pH <= waBot);

    // 2. 次选紧贴贴图正上方外侧（若上方已有顶部悬停工具栏或备注胶囊，自动上移避让 0 重叠）
    float aboveY = std::round(pinTop - gap - pH);
    for (int pass = 0; pass < 4; ++pass) {
        bool shifted = false;
        if (hasBar && rectsOverlapF(centeredX, aboveY, centeredX + pW, aboveY + pH, *floatingBarAvoidRect)) {
            aboveY = std::round(static_cast<float>(floatingBarAvoidRect->top) - gap - pH);
            shifted = true;
        }
        if (hasNote && rectsOverlapF(centeredX, aboveY, centeredX + pW, aboveY + pH, *noteCaptionAvoidRect)) {
            aboveY = std::round(static_cast<float>(noteCaptionAvoidRect->top) - gap - pH);
            shifted = true;
        }
        if (!shifted) break;
    }
    const bool canAbove = !hasWorkArea || (aboveY >= waTop);

    auto resolveSideY = [&](float sideX) noexcept -> float {
        float y = clampVertical(pinBottom - pH);
        for (int pass = 0; pass < 4; ++pass) {
            bool shifted = false;
            auto dodge = [&](const RECT& obs) {
                if (!rectsOverlapF(sideX, y, sideX + pW, y + pH, obs)) return;
                const float tryUp = std::round(static_cast<float>(obs.top) - gap - pH);
                const float tryDown = std::round(static_cast<float>(obs.bottom) + gap);
                if (!hasWorkArea || tryUp >= waTop) {
                    y = tryUp;
                    shifted = true;
                } else if (tryDown + pH <= waBot) {
                    y = tryDown;
                    shifted = true;
                }
            };
            if (hasBar) dodge(*floatingBarAvoidRect);
            if (hasNote) dodge(*noteCaptionAvoidRect);
            if (!shifted) break;
        }
        return clampVertical(y);
    };

    const float rightOutX = std::round(pinRight + gap);
    const float leftOutX = std::round(pinLeft - gap - pW);
    const bool canRightOut = hasWorkArea && (rightOutX + pW <= waRight);
    const bool canLeftOut = hasWorkArea && (leftOutX >= waLeft);

    float panelX = centeredX;
    float panelY = belowY;
    PinTranslateBarDockSide side = PinTranslateBarDockSide::Below;

    if (canBelow) {
        panelX = centeredX;
        panelY = belowY;
        side = PinTranslateBarDockSide::Below;
    } else if (canAbove) {
        panelX = centeredX;
        panelY = aboveY;
        side = PinTranslateBarDockSide::Above;
    } else if (canRightOut) {
        // 超长竖图上下均顶满工作区：外靠右侧底沿，0 像素遮挡贴图
        panelX = rightOutX;
        panelY = resolveSideY(rightOutX);
        side = PinTranslateBarDockSide::RightOutside;
    } else if (canLeftOut) {
        panelX = leftOutX;
        panelY = resolveSideY(leftOutX);
        side = PinTranslateBarDockSide::LeftOutside;
    } else {
        // 仅当贴图四面占满整屏无任何外侧空间时，贴工作区底沿内侧居中兜底
        panelX = centeredX;
        panelY = clampVertical(waBot - pH);
        side = PinTranslateBarDockSide::InsideBottom;
    }

    out.windowPos.x = static_cast<LONG>(std::lround(panelX - shadow));
    out.windowPos.y = static_cast<LONG>(std::lround(panelY - shadow));
    out.windowSize.cx = static_cast<LONG>(std::ceil(pW + shadow * 2.0f));
    out.windowSize.cy = static_cast<LONG>(std::ceil(pH + shadow * 2.0f));
    out.panelRect = D2D1::RectF(shadow, shadow, shadow + pW, shadow + pH);
    out.panelScreenRect = RECT{
        static_cast<LONG>(std::lround(panelX)),
        static_cast<LONG>(std::lround(panelY)),
        static_cast<LONG>(std::lround(panelX + pW)),
        static_cast<LONG>(std::lround(panelY + pH))
    };
    out.dockSide = side;
    return out;
}

bool PinTranslateBarWindow::isPointInSafeHoverCorridor(
    const RECT& pinScreenRect,
    const RECT& panelScreenRect,
    PinTranslateBarDockSide dockSide,
    float dpiScale,
    POINT screenPt) noexcept {
    if (panelScreenRect.right <= panelScreenRect.left ||
        panelScreenRect.bottom <= panelScreenRect.top) {
        return false;
    }
    const float s = std::clamp(dpiScale > 0.0f ? dpiScale : 1.0f,
                               tools3000::core::dpi::MinUserUiScale,
                               tools3000::core::dpi::MaxEffectiveUiScale);
    const int margin = static_cast<int>(std::lround(kBridgeSafeMarginDip * s));
    const int overlapPx = static_cast<int>(std::lround(4.0f * s));

    // 1. 翻译条面板外扩安全盒（覆盖阴影外缘，防止鼠标微颤出圆角即误断连）
    const RECT expandedPanel{
        panelScreenRect.left - margin,
        panelScreenRect.top - margin,
        panelScreenRect.right + margin,
        panelScreenRect.bottom + margin
    };
    if (PtInRect(&expandedPanel, screenPt) != FALSE) {
        return true;
    }

    if (pinScreenRect.right <= pinScreenRect.left ||
        pinScreenRect.bottom <= pinScreenRect.top) {
        return false;
    }

    // 2. 四向全边到翻译条外缘的安全梯形凸包走廊（天然覆盖备注胶囊间隙，鼠标平滑滑入绝不闪烁）
    auto lerpF = [](float a, float b, float t) noexcept {
        return a + (b - a) * t;
    };
    const float px = static_cast<float>(screenPt.x);
    const float py = static_cast<float>(screenPt.y);

    switch (dockSide) {
        case PinTranslateBarDockSide::Below: {
            const float topY = static_cast<float>(pinScreenRect.bottom - overlapPx);
            const float botY = static_cast<float>(panelScreenRect.bottom + margin);
            if (py < topY || py > botY) return false;
            const float span = (std::max)(1.0f, botY - topY);
            const float t = std::clamp((py - topY) / span, 0.0f, 1.0f);
            const float baseL = static_cast<float>((std::min)(pinScreenRect.left, panelScreenRect.left) - margin);
            const float baseR = static_cast<float>((std::max)(pinScreenRect.right, panelScreenRect.right) + margin);
            const float farL = static_cast<float>(panelScreenRect.left - margin);
            const float farR = static_cast<float>(panelScreenRect.right + margin);
            return px >= lerpF(baseL, farL, t) && px <= lerpF(baseR, farR, t);
        }
        case PinTranslateBarDockSide::Above: {
            const float topY = static_cast<float>(panelScreenRect.top - margin);
            const float botY = static_cast<float>(pinScreenRect.top + overlapPx);
            if (py < topY || py > botY) return false;
            const float span = (std::max)(1.0f, botY - topY);
            const float t = std::clamp((botY - py) / span, 0.0f, 1.0f);
            const float baseL = static_cast<float>((std::min)(pinScreenRect.left, panelScreenRect.left) - margin);
            const float baseR = static_cast<float>((std::max)(pinScreenRect.right, panelScreenRect.right) + margin);
            const float topL = static_cast<float>(panelScreenRect.left - margin);
            const float topR = static_cast<float>(panelScreenRect.right + margin);
            return px >= lerpF(baseL, topL, t) && px <= lerpF(baseR, topR, t);
        }
        case PinTranslateBarDockSide::RightOutside: {
            const float leftX = static_cast<float>(pinScreenRect.right - overlapPx);
            const float rightX = static_cast<float>(panelScreenRect.right + margin);
            if (px < leftX || px > rightX) return false;
            const float span = (std::max)(1.0f, rightX - leftX);
            const float t = std::clamp((px - leftX) / span, 0.0f, 1.0f);
            const float baseT = static_cast<float>((std::min)(pinScreenRect.top, panelScreenRect.top) - margin);
            const float baseB = static_cast<float>((std::max)(pinScreenRect.bottom, panelScreenRect.bottom) + margin);
            const float farT = static_cast<float>(panelScreenRect.top - margin);
            const float farB = static_cast<float>(panelScreenRect.bottom + margin);
            return py >= lerpF(baseT, farT, t) && py <= lerpF(baseB, farB, t);
        }
        case PinTranslateBarDockSide::LeftOutside: {
            const float leftX = static_cast<float>(panelScreenRect.left - margin);
            const float rightX = static_cast<float>(pinScreenRect.left + overlapPx);
            if (px < leftX || px > rightX) return false;
            const float span = (std::max)(1.0f, rightX - leftX);
            const float t = std::clamp((rightX - px) / span, 0.0f, 1.0f);
            const float baseT = static_cast<float>((std::min)(pinScreenRect.top, panelScreenRect.top) - margin);
            const float baseB = static_cast<float>((std::max)(pinScreenRect.bottom, panelScreenRect.bottom) + margin);
            const float farT = static_cast<float>(panelScreenRect.top - margin);
            const float farB = static_cast<float>(panelScreenRect.bottom + margin);
            return py >= lerpF(baseT, farT, t) && py <= lerpF(baseB, farB, t);
        }
        case PinTranslateBarDockSide::InsideBottom:
        default:
            return false;
    }
}

bool PinTranslateBarWindow::isPointInsideOrBridging(HWND ownerHwnd, POINT screenPt) const noexcept {
    if (!m_visible || !ownerHwnd || m_ownerHwnd != ownerHwnd) {
        return false;
    }
    RECT pinRc = m_pinScreenRect;
    if (IsWindow(ownerHwnd)) {
        GetWindowRect(ownerHwnd, &pinRc);
    }
    return isPointInSafeHoverCorridor(pinRc, m_panelScreenRect, m_dockSide, m_dpiScale, screenPt);
}

bool PinTranslateBarWindow::isCursorInsideOrBridging(HWND ownerHwnd) const noexcept {
    POINT pt{};
    if (!GetCursorPos(&pt)) return false;
    return isPointInsideOrBridging(ownerHwnd, pt);
}

bool PinTranslateBarWindow::shouldDeferHoverTakeover(HWND candidatePinHwnd, POINT screenPt) const noexcept {
    if (!m_visible || !m_ownerHwnd || !candidatePinHwnd || m_ownerHwnd == candidatePinHwnd) {
        return false;
    }
    if (!IsWindow(m_ownerHwnd) || !IsWindowVisible(m_ownerHwnd)) {
        return false;
    }
    if (!isPointInsideOrBridging(m_ownerHwnd, screenPt)) {
        return false;
    }
    if (m_pointerInsideBar) {
        return true;
    }
    RECT ownerRc{}, candRc{}, interRc{};
    if (GetWindowRect(m_ownerHwnd, &ownerRc) && GetWindowRect(candidatePinHwnd, &candRc) &&
        IntersectRect(&interRc, &ownerRc, &candRc) && PtInRect(&candRc, screenPt) &&
        !PtInRect(&m_panelScreenRect, screenPt)) {
        return false;
    }
    const uint64_t now = GetTickCount64();
    const uint64_t anchorTick = (m_lastOnOwnerOrBarTick != 0) ? m_lastOnOwnerOrBarTick : m_lastInsideSafeZoneTick;
    return (anchorTick != 0 && now >= anchorTick &&
            (now - anchorTick) <= kBridgeLockGraceMs);
}

void PinTranslateBarWindow::setCursorRestRescueCallback(std::function<void(HWND)> cb) {
    m_onCursorRestRescue = std::move(cb);
}

bool PinTranslateBarWindow::ensureWindow() {
    if (m_hwnd && IsWindow(m_hwnd)) {
        return true;
    }
    HINSTANCE hInst = currentModuleInstance();
    if (!s_classRegistered) {
        WNDCLASSEXW wc{};
        wc.cbSize = sizeof(wc);
        wc.style = CS_HREDRAW | CS_VREDRAW;
        wc.lpfnWndProc = wndProc;
        wc.hInstance = hInst;
        wc.hCursor = LoadCursor(nullptr, IDC_ARROW);
        wc.lpszClassName = kTranslateBarWndClass;
        if (!RegisterClassExW(&wc) && GetLastError() == ERROR_CLASS_ALREADY_EXISTS) {
            UnregisterClassW(kTranslateBarWndClass, hInst);
            RegisterClassExW(&wc);
        }
        s_classRegistered = true;
    }

    m_hwnd = CreateWindowExW(
        WS_EX_LAYERED | WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE,
        kTranslateBarWndClass,
        L"",
        WS_POPUP,
        0, 0, 16, 16,
        nullptr, nullptr, hInst, this);
    if (!m_hwnd) {
        return false;
    }
    SetWindowLongPtrW(m_hwnd, GWLP_USERDATA, reinterpret_cast<LONG_PTR>(this));
    SetPropW(m_hwnd, L"NonRudeHWND", reinterpret_cast<HANDLE>(TRUE));
    return true;
}

bool PinTranslateBarWindow::ensureGraphicsResources(float dpiScale) {
    const float s = std::clamp(dpiScale > 0.0f ? dpiScale : 1.0f,
                               tools3000::core::dpi::MinUserUiScale,
                               tools3000::core::dpi::MaxEffectiveUiScale);
    if (!m_d2dFactory) {
        if (FAILED(tools3000::core::gpu::acquireSharedD2DFactory(m_d2dFactory.ReleaseAndGetAddressOf()))) {
            return false;
        }
    }
    if (!m_dcTarget) {
        const auto props = D2D1::RenderTargetProperties(
            D2D1_RENDER_TARGET_TYPE_DEFAULT,
            D2D1::PixelFormat(DXGI_FORMAT_B8G8R8A8_UNORM, D2D1_ALPHA_MODE_PREMULTIPLIED),
            96.0f, 96.0f);
        if (FAILED(m_d2dFactory->CreateDCRenderTarget(&props, m_dcTarget.ReleaseAndGetAddressOf()))) {
            return false;
        }
        m_dcTarget->SetTextAntialiasMode(D2D1_TEXT_ANTIALIAS_MODE_GRAYSCALE);
    }
    if (!m_dwriteFactory) {
        if (FAILED(DWriteCreateFactory(
                DWRITE_FACTORY_TYPE_SHARED, __uuidof(IDWriteFactory),
                reinterpret_cast<IUnknown**>(m_dwriteFactory.ReleaseAndGetAddressOf())))) {
            return false;
        }
    }

    const int curLangId = static_cast<int>(tools3000::core::UiI18n::getEffectiveLanguage());
    if (m_textFmt &&
        std::abs(m_cachedFontScale - s) <= 0.005f &&
        m_cachedLangId == curLangId) {
        return true;
    }

    m_textFmt.Reset();
    const wchar_t* uiFont = tools3000::core::resolveInstalledUiFontFamily(m_dwriteFactory.Get());
    const wchar_t* locale = tools3000::core::resolveInstalledUiLocaleNameW();
    const float fontPx = (std::max)(
        PinContextMenuMetrics::kMinUiFontPx,
        PinContextMenuMetrics::kTranslateBarFontDip * s);

    if (FAILED(m_dwriteFactory->CreateTextFormat(
            uiFont, nullptr, DWRITE_FONT_WEIGHT_MEDIUM, DWRITE_FONT_STYLE_NORMAL,
            DWRITE_FONT_STRETCH_NORMAL, fontPx, locale, m_textFmt.ReleaseAndGetAddressOf())) || !m_textFmt) {
        return false;
    }
    m_textFmt->SetTextAlignment(DWRITE_TEXT_ALIGNMENT_CENTER);
    m_textFmt->SetParagraphAlignment(DWRITE_PARAGRAPH_ALIGNMENT_CENTER);
    m_textFmt->SetWordWrapping(DWRITE_WORD_WRAPPING_NO_WRAP);
    tools3000::core::applyUiReadingDirection(m_textFmt.Get());

    m_cachedFontScale = s;
    m_cachedLangId = curLangId;
    return true;
}

float PinTranslateBarWindow::measureTextWidth(const std::wstring& text) const {
    if (text.empty() || !m_dwriteFactory || !m_textFmt) return 0.0f;
    ComPtr<IDWriteTextLayout> layout;
    if (SUCCEEDED(m_dwriteFactory->CreateTextLayout(
            text.c_str(), static_cast<UINT32>(text.size()),
            m_textFmt.Get(), 2000.0f, 64.0f, layout.ReleaseAndGetAddressOf())) && layout) {
        DWRITE_TEXT_METRICS tm{};
        if (SUCCEEDED(layout->GetMetrics(&tm))) {
            return std::ceil(tm.widthIncludingTrailingWhitespace);
        }
    }
    return std::ceil(static_cast<float>(text.size()) * 12.0f * (std::max)(1.0f, m_dpiScale));
}

bool PinTranslateBarWindow::isRequestVisuallyEquivalent(const PinTranslateBarShowRequest& req) const noexcept {
    if (!m_visible || !m_hwnd || !IsWindow(m_hwnd)) return false;
    if (m_ownerHwnd != req.ownerHwnd ||
        m_isRtl != req.isRtl ||
        m_isShowingTranslation != req.isShowingTranslation ||
        m_hasNoteCaptionAvoid != req.hasNoteCaptionAvoid ||
        m_hasFloatingBarAvoid != req.hasFloatingBarAvoid) {
        return false;
    }
    const float reqDpi = std::clamp(req.dpiScale > 0.0f ? req.dpiScale : 1.0f,
                                    tools3000::core::dpi::MinUserUiScale,
                                    tools3000::core::dpi::MaxEffectiveUiScale);
    if (std::abs(m_dpiScale - reqDpi) > 0.005f) return false;
    if (!rectEquals(m_pinScreenRect, req.pinScreenRect)) return false;
    if (m_hasNoteCaptionAvoid && !rectEquals(m_noteCaptionAvoidRect, req.noteCaptionScreenRect)) return false;
    if (m_hasFloatingBarAvoid && !rectEquals(m_floatingBarAvoidRect, req.floatingBarScreenRect)) return false;
    if (m_sourceLangLabel != req.sourceLangLabel ||
        m_targetLangLabel != req.targetLangLabel ||
        m_toggleLabel != req.toggleLabel ||
        m_copyLabel != req.copyLabel ||
        m_retranslateLabel != req.retranslateLabel) {
        return false;
    }
    const auto pal = FloatingGlassBar::resolveThemePalette();
    if (pal.isDark != m_lastRenderedIsDark) return false;
    const auto acc = FloatingGlassBar::effectiveAccentRGB();
    if (std::abs(acc.r - m_lastAccentR) > 0.004f ||
        std::abs(acc.g - m_lastAccentG) > 0.004f ||
        std::abs(acc.b - m_lastAccentB) > 0.004f) {
        return false;
    }
    const std::string curMaterial = tools3000::core::ConfigManager::instance()
        .get<std::string>("/general/surfaceMaterial", "mica");
    return curMaterial == m_lastSurfaceMaterial;
}

void PinTranslateBarWindow::showOrUpdate(const PinTranslateBarShowRequest& req) {
    if (!req.ownerHwnd || !IsWindow(req.ownerHwnd) || req.toggleLabel.empty() ||
        PinNotePopup::instance().isOwnedBy(req.ownerHwnd)) {
        hideIfOwnedBy(req.ownerHwnd);
        return;
    }
    if (!ensureWindow()) return;

    if (isRequestVisuallyEquivalent(req)) {
        m_onButtonClick = req.onButtonClick;
        m_onHoverEnter = req.onHoverEnter;
        m_onHoverLeave = req.onHoverLeave;
        m_onOwnershipLost = req.onOwnershipLost;
        m_shouldPauseAutoHide = req.shouldPauseAutoHide;
        return;
    }

    const HWND prevOwner = m_ownerHwnd;
    const bool ownerChanged = (prevOwner != nullptr && prevOwner != req.ownerHwnd);
    const bool wasVisible = m_visible;
    std::function<void()> prevOwnerCleanup;
    if (ownerChanged) {
        prevOwnerCleanup = m_onOwnershipLost ? std::move(m_onOwnershipLost) : std::move(m_onHoverLeave);
    }

    const uint64_t nowTick = GetTickCount64();
    m_ownerHwnd = req.ownerHwnd;
    m_pinScreenRect = req.pinScreenRect;
    m_dpiScale = std::clamp(req.dpiScale > 0.0f ? req.dpiScale : 1.0f,
                            tools3000::core::dpi::MinUserUiScale,
                            tools3000::core::dpi::MaxEffectiveUiScale);
    m_isRtl = req.isRtl;
    m_isShowingTranslation = req.isShowingTranslation;
    m_sourceLangLabel = req.sourceLangLabel;
    m_targetLangLabel = req.targetLangLabel;
    m_toggleLabel = req.toggleLabel;
    m_copyLabel = req.copyLabel;
    m_retranslateLabel = req.retranslateLabel;
    m_hasNoteCaptionAvoid = req.hasNoteCaptionAvoid;
    m_noteCaptionAvoidRect = req.noteCaptionScreenRect;
    m_hasFloatingBarAvoid = req.hasFloatingBarAvoid;
    m_floatingBarAvoidRect = req.floatingBarScreenRect;
    m_onButtonClick = req.onButtonClick;
    m_onHoverEnter = req.onHoverEnter;
    m_onHoverLeave = req.onHoverLeave;
    m_onOwnershipLost = req.onOwnershipLost;
    m_shouldPauseAutoHide = req.shouldPauseAutoHide;

    if (ownerChanged) {
        m_hoveredBtn = PinTranslateBarButton::None;
        m_pressedBtn = PinTranslateBarButton::None;
        m_pointerInsideBar = false;
        m_outsideSinceTick = 0;
        m_lastInsideSafeZoneTick = nowTick;
        m_lastOnOwnerOrBarTick = nowTick;
    }

    if (!ensureGraphicsResources(m_dpiScale)) {
        if (prevOwnerCleanup) {
            prevOwnerCleanup();
        }
        return;
    }

    m_visible = true;
    if (!wasVisible) {
        m_outsideSinceTick = 0;
    }
    rebuildLayoutAndRender();
    if (!wasVisible || ownerChanged) {
        const uint64_t presentedTick = GetTickCount64();
        m_lastInsideSafeZoneTick = presentedTick;
        m_lastOnOwnerOrBarTick = presentedTick;
    }

    if (m_hwnd && IsWindow(m_hwnd)) {
        SetTimer(m_hwnd, kTimerIdHoverBridge, kHoverPollIntervalMs, nullptr);
    }

    if (prevOwnerCleanup) {
        prevOwnerCleanup();
    }
}

void PinTranslateBarWindow::syncOwnerPosition(HWND ownerHwnd, const RECT& pinScreenRect) {
    if (!m_visible || !ownerHwnd || m_ownerHwnd != ownerHwnd || !m_hwnd || !IsWindow(m_hwnd)) {
        return;
    }
    m_pinScreenRect = pinScreenRect;
    const float panelW = m_layout.barRect.right - m_layout.barRect.left;
    const float panelH = m_layout.barRect.bottom - m_layout.barRect.top;
    if (panelW <= 4.0f || panelH <= 4.0f) return;

    m_hasNoteCaptionAvoid = PinNoteCaptionWindow::instance().isVisibleFor(ownerHwnd);
    m_noteCaptionAvoidRect = m_hasNoteCaptionAvoid
        ? PinNoteCaptionWindow::instance().panelScreenRectFor(ownerHwnd)
        : RECT{};
    m_hasFloatingBarAvoid = PinFloatingBarWindow::instance().isVisibleFor(ownerHwnd);
    m_floatingBarAvoidRect = m_hasFloatingBarAvoid
        ? PinFloatingBarWindow::instance().panelScreenRect()
        : RECT{};

    const HMONITOR mon = MonitorFromRect(&m_pinScreenRect, MONITOR_DEFAULTTONEAREST);
    const RECT workArea = tools3000::core::dpi::workArea(mon);
    const auto placement = computeExternalPlacement(
        m_pinScreenRect, panelW, panelH, m_dpiScale, workArea,
        m_hasNoteCaptionAvoid ? &m_noteCaptionAvoidRect : nullptr,
        m_hasFloatingBarAvoid ? &m_floatingBarAvoidRect : nullptr);

    m_dockSide = placement.dockSide;
    m_panelScreenRect = placement.panelScreenRect;
    m_windowScreenRect = RECT{
        placement.windowPos.x,
        placement.windowPos.y,
        placement.windowPos.x + placement.windowSize.cx,
        placement.windowPos.y + placement.windowSize.cy
    };

    const bool ownerTopmost = m_ownerHwnd && IsWindow(m_ownerHwnd) &&
        ((GetWindowLongPtrW(m_ownerHwnd, GWL_EXSTYLE) & WS_EX_TOPMOST) != 0);
    const bool barTopmost = (GetWindowLongPtrW(m_hwnd, GWL_EXSTYLE) & WS_EX_TOPMOST) != 0;
    if (m_ownerHwnd && IsWindow(m_ownerHwnd) && ownerTopmost != barTopmost) {
        SetWindowPos(m_hwnd, ownerTopmost ? HWND_TOPMOST : HWND_NOTOPMOST,
                     0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE);
    }
    SetWindowPos(m_hwnd,
                 PinFloatingBarWindow::resolveInsertAfter(
                     m_hwnd, m_ownerHwnd, PinContextMenu::instance().activeRootHwnd()),
                 placement.windowPos.x, placement.windowPos.y,
                 0, 0,
                 SWP_NOSIZE | SWP_NOACTIVATE | SWP_SHOWWINDOW);
}

void PinTranslateBarWindow::hideIfOwnedBy(HWND ownerHwnd) noexcept {
    if (m_ownerHwnd == ownerHwnd) {
        hide();
    }
}

void PinTranslateBarWindow::hide() noexcept {
    m_visible = false;
    m_ownerHwnd = nullptr;
    m_dockSide = PinTranslateBarDockSide::Below;
    m_trackingMouse = false;
    m_pointerInsideBar = false;
    m_hoveredBtn = PinTranslateBarButton::None;
    m_pressedBtn = PinTranslateBarButton::None;
    m_outsideSinceTick = 0;
    m_lastInsideSafeZoneTick = 0;
    m_lastOnOwnerOrBarTick = 0;
    m_layout = {};
    m_panelScreenRect = {};
    m_windowScreenRect = {};
    m_hasNoteCaptionAvoid = false;
    m_noteCaptionAvoidRect = {};
    m_hasFloatingBarAvoid = false;
    m_floatingBarAvoidRect = {};
    m_onButtonClick = nullptr;
    m_onHoverEnter = nullptr;
    m_onHoverLeave = nullptr;
    m_onOwnershipLost = nullptr;
    m_shouldPauseAutoHide = nullptr;
    if (m_hwnd && IsWindow(m_hwnd)) {
        KillTimer(m_hwnd, kTimerIdHoverBridge);
        if (GetCapture() == m_hwnd) {
            ReleaseCapture();
        }
        ShowWindow(m_hwnd, SW_HIDE);
    }
    releaseSurface();
}

void PinTranslateBarWindow::rebuildLayoutAndRender() {
    if (!m_visible || !m_hwnd || !IsWindow(m_hwnd) || !m_dcTarget) return;

    const bool winWasVisible = (IsWindowVisible(m_hwnd) != FALSE);
    const RECT prevWinScreenRect = m_windowScreenRect;

    const float s = m_dpiScale;
    const float barH = std::round(PinContextMenuMetrics::kTranslateBarHeightDip * s);
    const float innerPadX = std::round(PinContextMenuMetrics::kTranslateBarInnerPadXDip * s);
    const float innerPadY = std::round(PinContextMenuMetrics::kTranslateBarInnerPadYDip * s);
    const float btnPadX = std::round(PinContextMenuMetrics::kTranslateBarBtnPadXDip * s);
    const float gap = std::round(PinContextMenuMetrics::kTranslateBarBtnGapDip * s);
    const float arrowW = std::round(PinContextMenuMetrics::kTranslateBarArrowWidthDip * s);
    const float divW = std::round(PinContextMenuMetrics::kTranslateBarDividerSlotDip * s);
    const float minBtnW = std::round(36.0f * s);

    auto measureBtnW = [&](const std::wstring& txt) -> float {
        if (txt.empty()) return 0.0f;
        return (std::max)(minBtnW, std::ceil(measureTextWidth(txt) + btnPadX * 2.0f));
    };

    const float wSrc = measureBtnW(m_sourceLangLabel);
    const float wDst = measureBtnW(m_targetLangLabel);
    const float wToggle = (std::max)(minBtnW, measureBtnW(m_toggleLabel));
    const float wCopy = measureBtnW(m_copyLabel);
    const float wRetry = measureBtnW(m_retranslateLabel);

    const HMONITOR mon = MonitorFromRect(&m_pinScreenRect, MONITOR_DEFAULTTONEAREST);
    const RECT workArea = tools3000::core::dpi::workArea(mon);
    const bool hasWorkArea = (workArea.right > workArea.left && workArea.bottom > workArea.top);
    const float maxWorkBarW = hasWorkArea
        ? (std::max)(120.0f * s, static_cast<float>(workArea.right - workArea.left) - 24.0f * s)
        : 1200.0f * s;

    const bool hasLangPair = (wSrc > 0.0f && wDst > 0.0f);
    const float w3 = hasLangPair
        ? (innerPadX * 2.0f + wSrc + arrowW + wDst + divW + wToggle)
        : (maxWorkBarW + 1.0f);
    const float w4 = (hasLangPair && wCopy > 0.0f) ? (w3 + gap + wCopy) : (maxWorkBarW + 1.0f);
    const float w5 = (hasLangPair && wCopy > 0.0f && wRetry > 0.0f) ? (w4 + gap + wRetry) : (maxWorkBarW + 1.0f);

    bool compactToggleOnly = false;
    bool showLangPair = false;
    bool showCopy = false;
    bool showRetry = false;
    float panelW = 0.0f;

    if (!hasLangPair || w3 > maxWorkBarW) {
        compactToggleOnly = true;
        panelW = (std::min)(maxWorkBarW, innerPadX * 2.0f + wToggle);
    } else if (w5 <= maxWorkBarW) {
        showLangPair = true;
        showCopy = true;
        showRetry = true;
        panelW = w5;
    } else if (w4 <= maxWorkBarW) {
        showLangPair = true;
        showCopy = true;
        panelW = w4;
    } else {
        showLangPair = true;
        panelW = w3;
    }
    panelW = std::ceil(std::clamp(panelW, 36.0f * s, maxWorkBarW));

    const auto placement = computeExternalPlacement(
        m_pinScreenRect, panelW, barH, s, workArea,
        m_hasNoteCaptionAvoid ? &m_noteCaptionAvoidRect : nullptr,
        m_hasFloatingBarAvoid ? &m_floatingBarAvoidRect : nullptr);

    m_dockSide = placement.dockSide;
    m_panelScreenRect = placement.panelScreenRect;
    m_windowSize = placement.windowSize;
    m_windowScreenRect = RECT{
        placement.windowPos.x,
        placement.windowPos.y,
        placement.windowPos.x + placement.windowSize.cx,
        placement.windowPos.y + placement.windowSize.cy
    };

    // 构建分层窗口局部坐标系内的分段按钮布局
    PinTranslateBarLayout lay{};
    lay.visible = true;
    lay.isRtl = m_isRtl;
    lay.compactToggleOnly = compactToggleOnly;
    lay.barRect = placement.panelRect;

    const float btnTop = lay.barRect.top + innerPadY;
    const float btnBot = lay.barRect.bottom - innerPadY;
    if (compactToggleOnly) {
        lay.toggleBtnRect = D2D1::RectF(lay.barRect.left + innerPadX, btnTop, lay.barRect.right - innerPadX, btnBot);
    } else {
        float cursorX = m_isRtl ? (lay.barRect.right - innerPadX) : (lay.barRect.left + innerPadX);
        auto placeSlot = [&](float w) noexcept -> D2D1_RECT_F {
            if (m_isRtl) {
                const float right = cursorX;
                const float left = right - w;
                cursorX = left;
                return D2D1::RectF(left, btnTop, right, btnBot);
            }
            const float left = cursorX;
            const float right = left + w;
            cursorX = right;
            return D2D1::RectF(left, btnTop, right, btnBot);
        };
        auto advanceGap = [&](float g) noexcept {
            cursorX += m_isRtl ? (-g) : g;
        };

        if (showLangPair) {
            lay.sourceBtnRect = placeSlot(wSrc);
            lay.arrowRect = placeSlot(arrowW);
            lay.targetBtnRect = placeSlot(wDst);
            lay.dividerX = m_isRtl ? (cursorX - divW * 0.5f) : (cursorX + divW * 0.5f);
            advanceGap(divW);
        }
        lay.toggleBtnRect = placeSlot(wToggle);
        if (showCopy) {
            advanceGap(gap);
            lay.copyBtnRect = placeSlot(wCopy);
        }
        if (showRetry) {
            advanceGap(gap);
            lay.retranslateBtnRect = placeSlot(wRetry);
        }
    }
    m_layout = lay;

    const int W = (std::max)(1, static_cast<int>(m_windowSize.cx));
    const int H = (std::max)(1, static_cast<int>(m_windowSize.cy));

    if (!m_memDc || !m_dib || m_dibW != W || m_dibH != H) {
        releaseSurface();
        HDC screenDc = GetDC(nullptr);
        m_memDc = CreateCompatibleDC(screenDc);
        BITMAPINFO bmi{};
        bmi.bmiHeader.biSize = sizeof(BITMAPINFOHEADER);
        bmi.bmiHeader.biWidth = W;
        bmi.bmiHeader.biHeight = -H;
        bmi.bmiHeader.biPlanes = 1;
        bmi.bmiHeader.biBitCount = 32;
        bmi.bmiHeader.biCompression = BI_RGB;
        void* bits = nullptr;
        m_dib = CreateDIBSection(screenDc, &bmi, DIB_RGB_COLORS, &bits, nullptr, 0);
        ReleaseDC(nullptr, screenDc);
        if (!m_memDc || !m_dib) {
            releaseSurface();
            return;
        }
        m_oldBmp = SelectObject(m_memDc, m_dib);
        m_dibW = W;
        m_dibH = H;
    }

    RECT bindRc{0, 0, W, H};
    if (FAILED(m_dcTarget->BindDC(m_memDc, &bindRc))) {
        return;
    }

    const auto pal = FloatingGlassBar::resolveThemePalette();
    m_lastRenderedIsDark = pal.isDark;
    const auto accentRgb = FloatingGlassBar::effectiveAccentRGB();
    m_lastAccentR = accentRgb.r;
    m_lastAccentG = accentRgb.g;
    m_lastAccentB = accentRgb.b;
    m_lastSurfaceMaterial = tools3000::core::ConfigManager::instance()
        .get<std::string>("/general/surfaceMaterial", "mica");

    (void)m_backdropCache.ensureForScreenRect(
        m_dcTarget.Get(),
        m_panelScreenRect,
        winWasVisible,
        winWasVisible ? &prevWinScreenRect : nullptr);

    m_dcTarget->BeginDraw();
    m_dcTarget->Clear(D2D1::ColorF(0.0f, 0.0f, 0.0f, 0.0f));

    const float panelR = PinContextMenuMetrics::kTranslateBarCornerRadiusDip * s;
    const float btnR = PinContextMenuMetrics::kTranslateBarBtnRadiusDip * s;
    {
        const auto backdropCtx = m_backdropCache.makeContext(
            m_d2dFactory.Get(),
            D2D1::Point2F(m_layout.barRect.left, m_layout.barRect.top),
            D2D1::SizeF(m_layout.barRect.right - m_layout.barRect.left,
                        m_layout.barRect.bottom - m_layout.barRect.top));
        const FloatingGlassBar::ScopedGlassBackdrop backdropScope(
            backdropCtx.blurredBitmap ? &backdropCtx : nullptr);
        FloatingGlassBar::drawGlassPanel(m_dcTarget.Get(), m_layout.barRect, panelR, pal.isDark, s);
    }

    ComPtr<ID2D1SolidColorBrush> barTextBr, barMutedBr, barAccentTxtBr;
    m_dcTarget->CreateSolidColorBrush(pal.textPrimary, barTextBr.ReleaseAndGetAddressOf());
    m_dcTarget->CreateSolidColorBrush(pal.textMuted, barMutedBr.ReleaseAndGetAddressOf());
    m_dcTarget->CreateSolidColorBrush(pal.accentText, barAccentTxtBr.ReleaseAndGetAddressOf());

    auto drawSegBtn = [&](const D2D1_RECT_F& rc,
                          const std::wstring& lbl,
                          PinTranslateBarButton btnKind,
                          bool activeAccent) {
        if (rc.right <= rc.left || rc.bottom <= rc.top || lbl.empty()) return;
        const bool hovered = (m_hoveredBtn == btnKind);
        if (hovered || activeAccent) {
            FloatingGlassBar::drawButtonPill(
                m_dcTarget.Get(), rc, btnR,
                hovered, activeAccent, false, false, 1.0f, pal.isDark);
        }
        ID2D1Brush* txtBr = (activeAccent && barAccentTxtBr)
            ? static_cast<ID2D1Brush*>(barAccentTxtBr.Get())
            : static_cast<ID2D1Brush*>(barTextBr.Get());
        if (txtBr && m_textFmt) {
            m_dcTarget->DrawTextW(
                lbl.c_str(), static_cast<UINT32>(lbl.size()),
                m_textFmt.Get(), rc, txtBr, D2D1_DRAW_TEXT_OPTIONS_CLIP);
        }
    };

    if (m_layout.hasSourceBtn()) {
        drawSegBtn(m_layout.sourceBtnRect, m_sourceLangLabel, PinTranslateBarButton::SourceLang, false);
    }
    if (m_layout.arrowRect.right > m_layout.arrowRect.left && barMutedBr && m_textFmt) {
        const wchar_t* arrowGlyph = m_isRtl ? L"\u2190" : L"\u2192";
        m_dcTarget->DrawTextW(
            arrowGlyph, 1u, m_textFmt.Get(), m_layout.arrowRect, barMutedBr.Get(),
            D2D1_DRAW_TEXT_OPTIONS_CLIP);
    }
    if (m_layout.hasTargetBtn()) {
        drawSegBtn(m_layout.targetBtnRect, m_targetLangLabel, PinTranslateBarButton::TargetLang, false);
    }
    if (m_layout.dividerX > 0.5f) {
        FloatingGlassBar::drawSeparator(
            m_dcTarget.Get(), m_layout.dividerX,
            m_layout.barRect.top + 6.0f * s,
            m_layout.barRect.bottom - 6.0f * s,
            1.0f, pal.isDark);
    }
    if (m_layout.hasToggleBtn()) {
        drawSegBtn(m_layout.toggleBtnRect, m_toggleLabel, PinTranslateBarButton::ToggleOriginal, !m_isShowingTranslation);
    }
    if (m_layout.hasCopyBtn()) {
        drawSegBtn(m_layout.copyBtnRect, m_copyLabel, PinTranslateBarButton::CopyTranslated, false);
    }
    if (m_layout.hasRetranslateBtn()) {
        drawSegBtn(m_layout.retranslateBtnRect, m_retranslateLabel, PinTranslateBarButton::Retranslate, false);
    }

    const HRESULT hr = m_dcTarget->EndDraw();
    if (FAILED(hr)) {
        m_backdropCache.reset();
        m_dcTarget.Reset();
        return;
    }

    POINT ptSrc{0, 0};
    POINT ptDst{placement.windowPos.x, placement.windowPos.y};
    SIZE wndSz{W, H};
    BLENDFUNCTION bf{};
    bf.BlendOp = AC_SRC_OVER;
    bf.SourceConstantAlpha = 255;
    bf.AlphaFormat = AC_SRC_ALPHA;

    UpdateLayeredWindow(m_hwnd, nullptr, &ptDst, &wndSz, m_memDc, &ptSrc, 0, &bf, ULW_ALPHA);

    const bool ownerTopmost = m_ownerHwnd && IsWindow(m_ownerHwnd) &&
        ((GetWindowLongPtrW(m_ownerHwnd, GWL_EXSTYLE) & WS_EX_TOPMOST) != 0);
    const bool barTopmost = (GetWindowLongPtrW(m_hwnd, GWL_EXSTYLE) & WS_EX_TOPMOST) != 0;
    if (m_ownerHwnd && IsWindow(m_ownerHwnd) && ownerTopmost != barTopmost) {
        SetWindowPos(m_hwnd, ownerTopmost ? HWND_TOPMOST : HWND_NOTOPMOST,
                     0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE);
    }
    SetWindowPos(m_hwnd,
                 PinFloatingBarWindow::resolveInsertAfter(
                     m_hwnd, m_ownerHwnd, PinContextMenu::instance().activeRootHwnd()),
                 placement.windowPos.x, placement.windowPos.y, W, H,
                 SWP_NOACTIVATE | SWP_SHOWWINDOW);
}

bool PinTranslateBarWindow::isButtonHitWithSlop(
    PinTranslateBarButton btn, float localX, float localY, float slopPx) const noexcept {
    if (btn == PinTranslateBarButton::None || !m_layout.visible) return false;
    const PinTranslateBarButton strict = PinContextMenuLayoutEngine::hitTestTranslateBar(m_layout, localX, localY);
    if (strict == btn) return true;
    if (strict != PinTranslateBarButton::None) return false;

    D2D1_RECT_F rc{};
    switch (btn) {
        case PinTranslateBarButton::SourceLang:     rc = m_layout.sourceBtnRect; break;
        case PinTranslateBarButton::TargetLang:     rc = m_layout.targetBtnRect; break;
        case PinTranslateBarButton::ToggleOriginal: rc = m_layout.toggleBtnRect; break;
        case PinTranslateBarButton::CopyTranslated: rc = m_layout.copyBtnRect; break;
        case PinTranslateBarButton::Retranslate:    rc = m_layout.retranslateBtnRect; break;
        default: return false;
    }
    const float pad = (std::max)(0.0f, slopPx);
    return rc.right > rc.left && rc.bottom > rc.top &&
           localX >= rc.left - pad && localX <= rc.right + pad &&
           localY >= rc.top - pad && localY <= rc.bottom + pad;
}

POINT PinTranslateBarWindow::computeButtonMenuAnchorScreen(PinTranslateBarButton btn) const noexcept {
    D2D1_RECT_F rc = m_layout.barRect;
    switch (btn) {
        case PinTranslateBarButton::SourceLang:     rc = m_layout.sourceBtnRect; break;
        case PinTranslateBarButton::TargetLang:     rc = m_layout.targetBtnRect; break;
        case PinTranslateBarButton::ToggleOriginal: rc = m_layout.toggleBtnRect; break;
        case PinTranslateBarButton::CopyTranslated: rc = m_layout.copyBtnRect; break;
        case PinTranslateBarButton::Retranslate:    rc = m_layout.retranslateBtnRect; break;
        default: break;
    }
    const float safeScale = (m_dpiScale > 0.0f) ? m_dpiScale : 1.0f;
    return POINT{
        m_windowScreenRect.left + static_cast<LONG>(std::lround(rc.left)),
        m_windowScreenRect.top + static_cast<LONG>(std::lround(rc.bottom + 4.0f * safeScale))
    };
}

LRESULT CALLBACK PinTranslateBarWindow::wndProc(HWND hwnd, UINT msg, WPARAM wParam, LPARAM lParam) {
    auto* self = reinterpret_cast<PinTranslateBarWindow*>(GetWindowLongPtrW(hwnd, GWLP_USERDATA));
    if (!self) {
        return DefWindowProcW(hwnd, msg, wParam, lParam);
    }

    switch (msg) {
        case WM_MOUSEACTIVATE:
            return MA_NOACTIVATE;

        case WM_SETCURSOR: {
            if (LOWORD(lParam) == HTCLIENT) {
                POINT pt{};
                if (GetCursorPos(&pt) && ScreenToClient(hwnd, &pt)) {
                    const auto hit = PinContextMenuLayoutEngine::hitTestTranslateBar(
                        self->m_layout, static_cast<float>(pt.x), static_cast<float>(pt.y));
                    SetCursor(LoadCursor(nullptr, hit != PinTranslateBarButton::None ? IDC_HAND : IDC_ARROW));
                    return TRUE;
                }
            }
            break;
        }

        case WM_MOUSEMOVE: {
            if (!self->m_trackingMouse) {
                TRACKMOUSEEVENT tme{sizeof(tme), TME_LEAVE, hwnd, 0};
                if (TrackMouseEvent(&tme)) {
                    self->m_trackingMouse = true;
                }
            }
            self->m_outsideSinceTick = 0;
            const uint64_t moveTick = GetTickCount64();
            self->m_lastInsideSafeZoneTick = moveTick;
            self->m_lastOnOwnerOrBarTick = moveTick;
            if (!self->m_pointerInsideBar) {
                self->m_pointerInsideBar = true;
                auto onEnter = self->m_onHoverEnter;
                if (onEnter) {
                    onEnter();
                }
            }
            const float x = static_cast<float>(GET_X_LPARAM(lParam));
            const float y = static_cast<float>(GET_Y_LPARAM(lParam));
            const PinTranslateBarButton hit = PinContextMenuLayoutEngine::hitTestTranslateBar(self->m_layout, x, y);
            if (hit != self->m_hoveredBtn) {
                self->m_hoveredBtn = hit;
                self->rebuildLayoutAndRender();
            }
            return 0;
        }

        case WM_MOUSELEAVE: {
            self->m_trackingMouse = false;
            self->m_pointerInsideBar = false;
            if (self->m_hoveredBtn != PinTranslateBarButton::None) {
                self->m_hoveredBtn = PinTranslateBarButton::None;
                if (self->m_visible) {
                    self->rebuildLayoutAndRender();
                }
            }
            if (self->m_visible) {
                SetTimer(hwnd, kTimerIdHoverBridge, kHoverPollIntervalMs, nullptr);
            }
            return 0;
        }

        case WM_TIMER: {
            if (wParam == kTimerIdHoverBridge) {
                if (!self->m_visible) {
                    KillTimer(hwnd, kTimerIdHoverBridge);
                    return 0;
                }
                if (!self->m_ownerHwnd || !IsWindow(self->m_ownerHwnd) || !IsWindowVisible(self->m_ownerHwnd) ||
                    PinNotePopup::instance().isOwnedBy(self->m_ownerHwnd)) {
                    self->hide();
                    return 0;
                }
                if (self->m_shouldPauseAutoHide && self->m_shouldPauseAutoHide()) {
                    const uint64_t pauseTick = GetTickCount64();
                    self->m_outsideSinceTick = 0;
                    self->m_lastInsideSafeZoneTick = pauseTick;
                    self->m_lastOnOwnerOrBarTick = pauseTick;
                    return 0;
                }
                POINT pt{};
                if (!GetCursorPos(&pt)) {
                    return 0;
                }
                const uint64_t now = GetTickCount64();
                const HWND ownerHwnd = self->m_ownerHwnd;
                const bool onPin = PinFloatingBarWindow::isCursorActuallyOverWindow(ownerHwnd, pt);
                HWND topHit = WindowFromPoint(pt);
                HWND topRoot = topHit ? GetAncestor(topHit, GA_ROOT) : nullptr;
                const bool onBarDirect = self->m_pointerInsideBar || (topHit == hwnd) || (topRoot == hwnd);
                const bool onBarOrBridge = onBarDirect || self->isPointInsideOrBridging(ownerHwnd, pt);

                if (onPin || onBarDirect) {
                    self->m_outsideSinceTick = 0;
                    self->m_lastInsideSafeZoneTick = now;
                    self->m_lastOnOwnerOrBarTick = now;
                    if (onBarDirect && self->m_onHoverEnter) {
                        auto onEnter = self->m_onHoverEnter;
                        onEnter();
                    }
                    return 0;
                }

                if (onBarOrBridge) {
                    const RECT ownNoteRc = PinNoteCaptionWindow::instance().isVisibleFor(ownerHwnd)
                        ? PinNoteCaptionWindow::instance().panelScreenRectFor(ownerHwnd)
                        : RECT{};
                    const bool onOwnNoteCaption =
                        (ownNoteRc.right > ownNoteRc.left && ownNoteRc.bottom > ownNoteRc.top &&
                         PtInRect(&ownNoteRc, pt) != FALSE);
                    const bool cursorOnOtherWindow =
                        !onOwnNoteCaption &&
                        (topRoot != nullptr && topRoot != ownerHwnd && topRoot != hwnd &&
                         !PinBorderChromeWindow::instance().isChromeWindow(topHit));
                    if (cursorOnOtherWindow && self->m_lastOnOwnerOrBarTick != 0 &&
                        now >= self->m_lastOnOwnerOrBarTick &&
                        (now - self->m_lastOnOwnerOrBarTick) > kBridgeLockGraceMs) {
                        KillTimer(hwnd, kTimerIdHoverBridge);
                        auto onLeave = self->m_onHoverLeave;
                        auto rescueCb = self->m_onCursorRestRescue;
                        self->hide();
                        if (onLeave) {
                            onLeave();
                        }
                        if (rescueCb) {
                            rescueCb(topRoot);
                        }
                        return 0;
                    }
                    self->m_outsideSinceTick = 0;
                    self->m_lastInsideSafeZoneTick = now;
                    if (self->m_onHoverEnter) {
                        auto onEnter = self->m_onHoverEnter;
                        onEnter();
                    }
                    return 0;
                }

                if (self->m_outsideSinceTick == 0) {
                    self->m_outsideSinceTick = now;
                    return 0;
                }
                if (now >= self->m_outsideSinceTick &&
                    (now - self->m_outsideSinceTick) >= kHoverLeaveGraceMs) {
                    KillTimer(hwnd, kTimerIdHoverBridge);
                    auto onLeave = self->m_onHoverLeave;
                    auto rescueCb = self->m_onCursorRestRescue;
                    self->hide();
                    if (onLeave) {
                        onLeave();
                    }
                    if (rescueCb && topRoot && topRoot != ownerHwnd && topRoot != hwnd) {
                        rescueCb(topRoot);
                    }
                }
                return 0;
            }
            break;
        }

        case WM_LBUTTONDOWN: {
            const float x = static_cast<float>(GET_X_LPARAM(lParam));
            const float y = static_cast<float>(GET_Y_LPARAM(lParam));
            const auto hit = PinContextMenuLayoutEngine::hitTestTranslateBar(self->m_layout, x, y);
            self->m_pressedBtn = hit;
            if (hit != PinTranslateBarButton::None) {
                self->m_hoveredBtn = hit;
                SetCapture(hwnd);
                self->rebuildLayoutAndRender();
            }
            return 0;
        }

        case WM_LBUTTONUP: {
            const PinTranslateBarButton pressed = std::exchange(self->m_pressedBtn, PinTranslateBarButton::None);
            if (GetCapture() == hwnd) {
                ReleaseCapture();
            }
            if (pressed != PinTranslateBarButton::None) {
                const float x = static_cast<float>(GET_X_LPARAM(lParam));
                const float y = static_cast<float>(GET_Y_LPARAM(lParam));
                const float slopPx = 4.0f * ((self->m_dpiScale > 0.0f) ? self->m_dpiScale : 1.0f);
                if (self->isButtonHitWithSlop(pressed, x, y, slopPx)) {
                    const POINT anchor = self->computeButtonMenuAnchorScreen(pressed);
                    auto cb = self->m_onButtonClick;
                    if (cb) {
                        cb(pressed, anchor);
                    }
                } else if (self->m_visible) {
                    self->rebuildLayoutAndRender();
                }
            }
            return 0;
        }

        case WM_CANCELMODE:
        case WM_CAPTURECHANGED: {
            self->m_pressedBtn = PinTranslateBarButton::None;
            return 0;
        }

        default:
            break;
    }

    return DefWindowProcW(hwnd, msg, wParam, lParam);
}

} // namespace tools3000::capture

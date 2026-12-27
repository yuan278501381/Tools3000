// ─────────────────────────────────────────────────────────────────────────────
// PinFloatingBarWindow.cpp — 贴图全尺寸统一外置无焦点微晶浮条宿主窗口实现
//
// 版权声明: Copyright (c) 2026 Yy1 (yuan278501381). All rights reserved.
// ─────────────────────────────────────────────────────────────────────────────

#include "capture/pin/PinFloatingBarWindow.h"
#include "core/utils/SharedGpuContext.h"
#include "capture/core/FloatingGlassBar.h"
#include "capture/pin/PinBorderChromeWindow.h"
#include "capture/pin/PinContextMenu.h"
#include "capture/pin/PinNotePopup.h"
#include "core/i18n/UiI18n.h"
#include "core/utils/DpiUtils.h"
#include "core/utils/DWriteFontUtils.h"
#include "core/utils/WinUtils.h"

#include <algorithm>
#include <cmath>
#include <cstring>
#include <utility>
#include <windowsx.h>

namespace tools3000::capture {

using Microsoft::WRL::ComPtr;

namespace {
constexpr const wchar_t* kFloatingBarWndClass = L"Tools3000_PinFloatingBarWindow";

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

inline bool ptInRectF(const D2D1_RECT_F& r, float x, float y) noexcept {
    return r.right > r.left && r.bottom > r.top &&
           x >= r.left && x <= r.right && y >= r.top && y <= r.bottom;
}
} // namespace

bool PinFloatingBarWindow::s_classRegistered = false;

PinFloatingBarWindow& PinFloatingBarWindow::instance() {
    static PinFloatingBarWindow inst;
    return inst;
}

PinFloatingBarWindow::~PinFloatingBarWindow() {
    shutdown();
}

void PinFloatingBarWindow::releaseSurface() noexcept {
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

void PinFloatingBarWindow::shutdown() noexcept {
    hide();
    if (m_hwnd && IsWindow(m_hwnd)) {
        KillTimer(m_hwnd, kTimerIdHoverBridge);
        DestroyWindow(m_hwnd);
    }
    m_hwnd = nullptr;
    if (s_classRegistered) {
        UnregisterClassW(kFloatingBarWndClass, currentModuleInstance());
        s_classRegistered = false;
    }
    m_tooltipFmt.Reset();
    m_labelFmt.Reset();
    m_centerFmt.Reset();
    m_dcTarget.Reset();
    m_dwriteFactory.Reset();
    m_d2dFactory.Reset();
    m_cachedFontScale = 0.0f;
    m_cachedLangId = -1;
}

PinFloatingBarPlacement PinFloatingBarWindow::computeDockedPlacement(
    const RECT& pinScreenRect,
    float panelWidthPx,
    float panelHeightPx,
    float dpiScale,
    const RECT& workArea,
    bool preferAbove) noexcept {
    PinFloatingBarPlacement out{};
    const float s = std::clamp(dpiScale > 0.0f ? dpiScale : 1.0f,
                               tools3000::core::dpi::MinUserUiScale,
                               tools3000::core::dpi::MaxEffectiveUiScale);
    const float shadow = std::ceil(kShadowMarginDip * s);
    const float gap = std::ceil(kDockGapDip * s);
    const float edgePad = std::ceil(4.0f * s);

    const float pW = (std::max)(24.0f * s, std::ceil(panelWidthPx));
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

    const float centeredX = clampHorizontal(pinCx - pW * 0.5f);
    const float aboveY = pinTop - gap - pH;
    const float belowY = pinBottom + gap;
    const float rightOutX = pinRight + gap;
    const float leftOutX = pinLeft - gap - pW;

    const bool canAbove = !hasWorkArea || (aboveY >= waTop);
    const bool canBelow = !hasWorkArea || (belowY + pH <= waBot);
    const bool canRightOut = hasWorkArea && (rightOutX + pW <= waRight);
    const bool canLeftOut = hasWorkArea && (leftOutX >= waLeft);

    float panelX = centeredX;
    float panelY = preferAbove ? aboveY : belowY;
    PinFloatingBarDockSide side = preferAbove ? PinFloatingBarDockSide::Above : PinFloatingBarDockSide::Below;

    if (preferAbove) {
        if (canAbove) {
            panelX = centeredX;
            panelY = aboveY;
            side = PinFloatingBarDockSide::Above;
        } else if (canBelow) {
            panelX = centeredX;
            panelY = belowY;
            side = PinFloatingBarDockSide::Below;
        } else if (canRightOut) {
            // 超长竖图上下均顶满工作区：优先外靠右侧顶沿，保持 0 像素压图
            panelX = std::round(rightOutX);
            panelY = clampVertical(pinTop);
            side = PinFloatingBarDockSide::RightOutside;
        } else if (canLeftOut) {
            panelX = std::round(leftOutX);
            panelY = clampVertical(pinTop);
            side = PinFloatingBarDockSide::LeftOutside;
        } else {
            // 仅当贴图四面占满整屏时才贴靠工作区顶沿内侧
            panelX = centeredX;
            panelY = waTop;
            side = PinFloatingBarDockSide::InsideTop;
        }
    } else {
        if (canBelow) {
            panelX = centeredX;
            panelY = belowY;
            side = PinFloatingBarDockSide::Below;
        } else if (canAbove) {
            panelX = centeredX;
            panelY = aboveY;
            side = PinFloatingBarDockSide::Above;
        } else if (canRightOut) {
            panelX = std::round(rightOutX);
            panelY = clampVertical(pinBottom - pH);
            side = PinFloatingBarDockSide::RightOutside;
        } else if (canLeftOut) {
            panelX = std::round(leftOutX);
            panelY = clampVertical(pinBottom - pH);
            side = PinFloatingBarDockSide::LeftOutside;
        } else {
            panelX = centeredX;
            panelY = clampVertical(belowY);
            side = PinFloatingBarDockSide::InsideTop;
        }
    }

    out.windowPos.x = static_cast<LONG>(std::lround(panelX - shadow));
    out.windowPos.y = static_cast<LONG>(std::lround(panelY - shadow));
    out.windowSize.cx = static_cast<LONG>(std::ceil(pW + shadow * 2.0f));
    out.windowSize.cy = static_cast<LONG>(std::ceil(pH + shadow * 2.0f));
    out.panelRect = D2D1::RectF(shadow, shadow, shadow + pW, shadow + pH);
    out.placedBelow = (side == PinFloatingBarDockSide::Below);
    out.dockSide = side;
    return out;
}

bool PinFloatingBarWindow::isPointInSafeHoverCorridor(
    const RECT& pinScreenRect,
    const RECT& panelScreenRect,
    const RECT& tooltipScreenRect,
    PinFloatingBarDockSide dockSide,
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

    // 1. 主工具栏面板外扩安全盒（覆盖阴影外缘，防止鼠标微颤出圆角即误断连）
    const RECT expandedPanel{
        panelScreenRect.left - margin,
        panelScreenRect.top - margin,
        panelScreenRect.right + margin,
        panelScreenRect.bottom + margin
    };
    if (PtInRect(&expandedPanel, screenPt) != FALSE) {
        return true;
    }

    // 2. 悬停微晶 Tooltip 气泡安全盒及其与主面板之间的过渡小桥
    if (tooltipScreenRect.right > tooltipScreenRect.left &&
        tooltipScreenRect.bottom > tooltipScreenRect.top) {
        const int tipPad = static_cast<int>(std::lround(8.0f * s));
        const RECT tipSafe{
            tooltipScreenRect.left - tipPad,
            tooltipScreenRect.top - tipPad,
            tooltipScreenRect.right + tipPad,
            tooltipScreenRect.bottom + tipPad
        };
        if (PtInRect(&tipSafe, screenPt) != FALSE) {
            return true;
        }
        const RECT tipBridge{
            (std::min)(panelScreenRect.left, tooltipScreenRect.left) - tipPad,
            (std::min)(panelScreenRect.top, tooltipScreenRect.top) - tipPad,
            (std::max)(panelScreenRect.right, tooltipScreenRect.right) + tipPad,
            (std::max)(panelScreenRect.bottom, tooltipScreenRect.bottom) + tipPad
        };
        if (screenPt.x >= tooltipScreenRect.left - tipPad &&
            screenPt.x <= tooltipScreenRect.right + tipPad &&
            PtInRect(&tipBridge, screenPt) != FALSE) {
            return true;
        }
    }

    if (pinScreenRect.right <= pinScreenRect.left ||
        pinScreenRect.bottom <= pinScreenRect.top) {
        return false;
    }

    // 3. 四向全边到浮条外缘的「安全梯形凸包走廊 (Safe Trapezoid Corridor)」：
    //    从大宽图最左上角/最右上角斜着直奔居中工具栏时，整条轨迹 100% 落入梯形内零盲区；
    //    同时朝远离工具栏的外侧方向移动时沿梯形斜边迅速脱出，绝不粘滞。
    auto lerpF = [](float a, float b, float t) noexcept {
        return a + (b - a) * t;
    };
    const float px = static_cast<float>(screenPt.x);
    const float py = static_cast<float>(screenPt.y);

    switch (dockSide) {
        case PinFloatingBarDockSide::Above: {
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
        case PinFloatingBarDockSide::Below: {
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
        case PinFloatingBarDockSide::RightOutside: {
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
        case PinFloatingBarDockSide::LeftOutside: {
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
        case PinFloatingBarDockSide::InsideTop:
        default:
            return false;
    }
}

bool PinFloatingBarWindow::isPointInsideOrBridging(HWND ownerHwnd, POINT screenPt) const noexcept {
    if (!m_visible || !ownerHwnd || m_ownerHwnd != ownerHwnd) {
        return false;
    }
    RECT pinRc = m_pinScreenRect;
    if (IsWindow(ownerHwnd)) {
        GetWindowRect(ownerHwnd, &pinRc);
    }
    return isPointInSafeHoverCorridor(
        pinRc, m_panelScreenRect, m_tooltipScreenRect, m_dockSide, m_dpiScale, screenPt);
}

bool PinFloatingBarWindow::isCursorInsideOrBridging(HWND ownerHwnd) const noexcept {
    POINT pt{};
    if (!GetCursorPos(&pt)) return false;
    return isPointInsideOrBridging(ownerHwnd, pt);
}

void PinFloatingBarWindow::setCursorRestRescueCallback(std::function<void(HWND)> cb) {
    m_onCursorRestRescue = std::move(cb);
}

bool PinFloatingBarWindow::isCursorActuallyOverWindow(HWND targetHwnd, POINT screenPt) noexcept {
    if (!targetHwnd || !IsWindow(targetHwnd) || !IsWindowVisible(targetHwnd)) {
        return false;
    }
    RECT rc{};
    if (!GetWindowRect(targetHwnd, &rc) || !PtInRect(&rc, screenPt)) {
        return false;
    }
    HWND topHit = WindowFromPoint(screenPt);
    if (!topHit) {
        return true;
    }
    if (topHit == targetHwnd || GetAncestor(topHit, GA_ROOT) == targetHwnd) {
        return true;
    }
    if (PinBorderChromeWindow::instance().isChromeWindow(topHit)) {
        return true;
    }
    return false;
}

bool PinFloatingBarWindow::shouldDeferHoverTakeover(HWND candidatePinHwnd, POINT screenPt) const noexcept {
    if (!m_visible || !m_ownerHwnd || !candidatePinHwnd || m_ownerHwnd == candidatePinHwnd) {
        return false;
    }
    if (!IsWindow(m_ownerHwnd) || !IsWindowVisible(m_ownerHwnd)) {
        return false;
    }
    // 仅当光标正穿行于原宿主贴图到其外置工具栏的安全走廊且处于短时桥接保护窗内，阻止紧邻贴图被动路过抢夺工具栏
    if (!isPointInsideOrBridging(m_ownerHwnd, screenPt)) {
        return false;
    }
    if (m_pointerInsideBar || m_sticky) {
        return true;
    }
    // 叠放贴图直通裁决：若候选贴图与原宿主矩形重叠且光标落在候选贴图表面（但不在浮条本体内），
    // 说明用户正主动移入叠在上方的另一张贴图，绝不允许底层贴图走廊误拦接管。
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

RECT PinFloatingBarWindow::panelScreenRect() const noexcept {
    if (!m_visible) return RECT{0, 0, 0, 0};
    return m_panelScreenRect;
}

bool PinFloatingBarWindow::itemScreenRectByCommand(int commandId, RECT& outRect) const noexcept {
    if (!m_visible) return false;
    for (const auto& entry : m_laidOut) {
        if (entry.item.commandId == commandId) {
            outRect = RECT{
                m_windowScreenRect.left + static_cast<LONG>(std::lround(entry.rect.left)),
                m_windowScreenRect.top + static_cast<LONG>(std::lround(entry.rect.top)),
                m_windowScreenRect.left + static_cast<LONG>(std::lround(entry.rect.right)),
                m_windowScreenRect.top + static_cast<LONG>(std::lround(entry.rect.bottom))
            };
            return true;
        }
    }
    return false;
}

bool PinFloatingBarWindow::ensureWindow() {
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
        wc.lpszClassName = kFloatingBarWndClass;
        if (!RegisterClassExW(&wc) && GetLastError() == ERROR_CLASS_ALREADY_EXISTS) {
            UnregisterClassW(kFloatingBarWndClass, hInst);
            RegisterClassExW(&wc);
        }
        s_classRegistered = true;
    }

    // 明确不设置 WDA_EXCLUDEFROMCAPTURE：
    // 工具栏位于贴图外侧，日常框选贴图本体天然 0 控件污染；
    // 当需要截取工具栏用于演示或问题反馈时，拉大框选即可完整截入。
    m_hwnd = CreateWindowExW(
        WS_EX_LAYERED | WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE,
        kFloatingBarWndClass,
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

bool PinFloatingBarWindow::ensureGraphicsResources(float dpiScale) {
    const float s = std::clamp(dpiScale > 0.0f ? dpiScale : 1.0f,
                               tools3000::core::dpi::MinUserUiScale,
                               tools3000::core::dpi::MaxEffectiveUiScale);
    if (!m_d2dFactory) {
        if (FAILED(tools3000::core::gpu::acquireSharedD2DFactory(m_d2dFactory.GetAddressOf()))) {
            return false;
        }
    }
    if (!m_dcTarget) {
        const auto props = D2D1::RenderTargetProperties(
            D2D1_RENDER_TARGET_TYPE_DEFAULT,
            D2D1::PixelFormat(DXGI_FORMAT_B8G8R8A8_UNORM, D2D1_ALPHA_MODE_PREMULTIPLIED),
            96.0f, 96.0f);
        if (FAILED(m_d2dFactory->CreateDCRenderTarget(&props, m_dcTarget.GetAddressOf()))) {
            return false;
        }
        m_dcTarget->SetTextAntialiasMode(D2D1_TEXT_ANTIALIAS_MODE_GRAYSCALE);
    }
    if (!m_dwriteFactory) {
        if (FAILED(DWriteCreateFactory(
                DWRITE_FACTORY_TYPE_SHARED, __uuidof(IDWriteFactory),
                reinterpret_cast<IUnknown**>(m_dwriteFactory.GetAddressOf())))) {
            return false;
        }
    }

    const int curLangId = static_cast<int>(tools3000::core::UiI18n::getEffectiveLanguage());
    if (m_labelFmt && m_centerFmt && m_tooltipFmt &&
        std::abs(m_cachedFontScale - s) <= 0.005f &&
        m_cachedLangId == curLangId) {
        return true;
    }

    m_labelFmt.Reset();
    m_centerFmt.Reset();
    m_tooltipFmt.Reset();
    const wchar_t* uiFont = tools3000::core::resolveInstalledUiFontFamily(m_dwriteFactory.Get());
    const wchar_t* locale = tools3000::core::resolveInstalledUiLocaleNameW();
    const float fontPx = (std::max)(12.0f, 12.0f * s);

    if (FAILED(m_dwriteFactory->CreateTextFormat(
            uiFont, nullptr, DWRITE_FONT_WEIGHT_MEDIUM, DWRITE_FONT_STYLE_NORMAL,
            DWRITE_FONT_STRETCH_NORMAL, fontPx, locale, m_labelFmt.GetAddressOf())) || !m_labelFmt) {
        return false;
    }
    m_labelFmt->SetTextAlignment(DWRITE_TEXT_ALIGNMENT_LEADING);
    m_labelFmt->SetParagraphAlignment(DWRITE_PARAGRAPH_ALIGNMENT_CENTER);
    m_labelFmt->SetWordWrapping(DWRITE_WORD_WRAPPING_NO_WRAP);
    tools3000::core::applyUiReadingDirection(m_labelFmt.Get());

    if (FAILED(m_dwriteFactory->CreateTextFormat(
            uiFont, nullptr, DWRITE_FONT_WEIGHT_MEDIUM, DWRITE_FONT_STYLE_NORMAL,
            DWRITE_FONT_STRETCH_NORMAL, fontPx, locale, m_centerFmt.GetAddressOf())) || !m_centerFmt) {
        return false;
    }
    m_centerFmt->SetTextAlignment(DWRITE_TEXT_ALIGNMENT_CENTER);
    m_centerFmt->SetParagraphAlignment(DWRITE_PARAGRAPH_ALIGNMENT_CENTER);
    m_centerFmt->SetWordWrapping(DWRITE_WORD_WRAPPING_NO_WRAP);
    tools3000::core::applyUiReadingDirection(m_centerFmt.Get());

    if (FAILED(m_dwriteFactory->CreateTextFormat(
            uiFont, nullptr, DWRITE_FONT_WEIGHT_SEMI_BOLD, DWRITE_FONT_STYLE_NORMAL,
            DWRITE_FONT_STRETCH_NORMAL, fontPx, locale, m_tooltipFmt.GetAddressOf())) || !m_tooltipFmt) {
        return false;
    }
    m_tooltipFmt->SetTextAlignment(DWRITE_TEXT_ALIGNMENT_CENTER);
    m_tooltipFmt->SetParagraphAlignment(DWRITE_PARAGRAPH_ALIGNMENT_CENTER);
    m_tooltipFmt->SetWordWrapping(DWRITE_WORD_WRAPPING_NO_WRAP);
    tools3000::core::applyUiReadingDirection(m_tooltipFmt.Get());

    m_cachedFontScale = s;
    m_cachedLangId = curLangId;
    return true;
}

float PinFloatingBarWindow::measureTextWidth(const std::wstring& text) const {
    if (text.empty() || !m_dwriteFactory || !m_labelFmt) return 0.0f;
    ComPtr<IDWriteTextLayout> layout;
    if (SUCCEEDED(m_dwriteFactory->CreateTextLayout(
            text.c_str(), static_cast<UINT32>(text.size()),
            m_labelFmt.Get(), 2000.0f, 64.0f, layout.GetAddressOf())) && layout) {
        DWRITE_TEXT_METRICS tm{};
        if (SUCCEEDED(layout->GetMetrics(&tm))) {
            return std::ceil(tm.widthIncludingTrailingWhitespace);
        }
    }
    return std::ceil(static_cast<float>(text.size()) * 12.0f * (std::max)(1.0f, m_dpiScale));
}

float PinFloatingBarWindow::measureTooltipWidth(const std::wstring& text) const {
    if (text.empty() || !m_dwriteFactory || !m_tooltipFmt) return 0.0f;
    ComPtr<IDWriteTextLayout> layout;
    if (SUCCEEDED(m_dwriteFactory->CreateTextLayout(
            text.c_str(), static_cast<UINT32>(text.size()),
            m_tooltipFmt.Get(), 2000.0f, 64.0f, layout.GetAddressOf())) && layout) {
        DWRITE_TEXT_METRICS tm{};
        if (SUCCEEDED(layout->GetMetrics(&tm))) {
            return std::ceil(tm.widthIncludingTrailingWhitespace);
        }
    }
    return std::ceil(static_cast<float>(text.size()) * 12.0f * (std::max)(1.0f, m_dpiScale));
}

bool PinFloatingBarWindow::isRequestVisuallyEquivalent(const PinFloatingBarShowRequest& req) const noexcept {
    if (!m_visible || !m_hwnd || !IsWindow(m_hwnd)) return false;
    if (m_ownerHwnd != req.ownerHwnd ||
        m_kind != req.kind ||
        m_sticky != req.sticky ||
        m_preferAbove != req.preferAbove) {
        return false;
    }
    const float reqDpi = std::clamp(req.dpiScale > 0.0f ? req.dpiScale : 1.0f,
                                    tools3000::core::dpi::MinUserUiScale,
                                    tools3000::core::dpi::MaxEffectiveUiScale);
    if (std::abs(m_dpiScale - reqDpi) > 0.005f) return false;
    if (m_pinScreenRect.left != req.pinScreenRect.left ||
        m_pinScreenRect.top != req.pinScreenRect.top ||
        m_pinScreenRect.right != req.pinScreenRect.right ||
        m_pinScreenRect.bottom != req.pinScreenRect.bottom) {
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
    if (curMaterial != m_lastSurfaceMaterial) {
        return false;
    }
    if (m_items.size() != req.items.size()) return false;
    auto colorEq = [](const D2D1_COLOR_F& a, const D2D1_COLOR_F& b) noexcept {
        return std::abs(a.r - b.r) <= 0.004f && std::abs(a.g - b.g) <= 0.004f &&
               std::abs(a.b - b.b) <= 0.004f && std::abs(a.a - b.a) <= 0.004f;
    };
    for (size_t i = 0; i < m_items.size(); ++i) {
        const auto& a = m_items[i];
        const auto& b = req.items[i];
        if (a.commandId != b.commandId ||
            a.icon != b.icon ||
            a.label != b.label ||
            a.tooltip != b.tooltip ||
            a.hasIcon != b.hasIcon ||
            a.isDivider != b.isDivider ||
            a.isActive != b.isActive ||
            a.isDanger != b.isDanger ||
            a.isPrimary != b.isPrimary ||
            a.isColorDot != b.isColorDot ||
            a.isStaticLabel != b.isStaticLabel ||
            a.hasLeadingDot != b.hasLeadingDot ||
            a.hasCustomAccent != b.hasCustomAccent ||
            a.isDragTrigger != b.isDragTrigger ||
            std::abs(a.fixedWidthDip - b.fixedWidthDip) > 0.01f) {
            return false;
        }
        if (a.isColorDot && !colorEq(a.dotColor, b.dotColor)) return false;
        if (a.hasLeadingDot && !colorEq(a.leadingDotColor, b.leadingDotColor)) return false;
        if (a.hasCustomAccent && !colorEq(a.customAccent, b.customAccent)) return false;
    }
    return true;
}

void PinFloatingBarWindow::showOrUpdate(const PinFloatingBarShowRequest& req) {
    if (!req.ownerHwnd || !IsWindow(req.ownerHwnd) || req.kind == PinFloatingBarKind::Hidden || req.items.empty() ||
        PinNotePopup::instance().isOwnedBy(req.ownerHwnd)) {
        hideIfOwnedBy(req.ownerHwnd);
        return;
    }
    if (!ensureWindow()) return;

    // 幂等快路径：OCR 完成/悬停文字块重绘/动画帧期间若浮条内容与几何零变化，跳过整窗重绘与定时器重置
    if (isRequestVisuallyEquivalent(req)) {
        m_onCommand = req.onCommand;
        m_onDragStart = req.onDragStart;
        m_onHoverEnter = req.onHoverEnter;
        m_onHoverLeave = req.onHoverLeave;
        m_onOwnershipLost = req.onOwnershipLost;
        m_shouldPauseAutoHide = req.shouldPauseAutoHide;
        return;
    }

    const HWND prevOwner = m_ownerHwnd;
    const bool ownerChanged = (prevOwner != nullptr && prevOwner != req.ownerHwnd);
    const bool ownerOrKindChanged = (m_ownerHwnd != req.ownerHwnd || m_kind != req.kind);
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
    m_kind = req.kind;
    m_sticky = req.sticky;
    m_preferAbove = req.preferAbove;
    m_items = req.items;
    m_onCommand = req.onCommand;
    m_onDragStart = req.onDragStart;
    m_onHoverEnter = req.onHoverEnter;
    m_onHoverLeave = req.onHoverLeave;
    m_onOwnershipLost = req.onOwnershipLost;
    m_shouldPauseAutoHide = req.shouldPauseAutoHide;
    if (ownerOrKindChanged) {
        m_hoveredIndex = -1;
        m_pressedIndex = -1;
        m_dragStarted = false;
        m_pointerInsideBar = false;
        m_outsideSinceTick = 0;
        m_lastInsideSafeZoneTick = nowTick;
        m_lastOnOwnerOrBarTick = nowTick;
    } else if (m_hoveredIndex >= static_cast<int>(m_items.size())) {
        m_hoveredIndex = -1;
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
    // 桥接保护窗起点必须锚定在首帧/切宿主实际呈现在屏幕之后，避免冷启初始化 Direct2D/DWrite 耗时吃掉 180ms 保护窗
    if (!wasVisible || ownerOrKindChanged) {
        const uint64_t presentedTick = GetTickCount64();
        m_lastInsideSafeZoneTick = presentedTick;
        m_lastOnOwnerOrBarTick = presentedTick;
    }

    if (!m_sticky && m_hwnd && IsWindow(m_hwnd)) {
        SetTimer(m_hwnd, kTimerIdHoverBridge, kHoverPollIntervalMs, nullptr);
    } else if (m_hwnd && IsWindow(m_hwnd)) {
        KillTimer(m_hwnd, kTimerIdHoverBridge);
    }

    // 锁 1：所有权移交通知。新宿主已完成接管后，原子通知旧宿主清理 m_isHovering 与高亮边框，
    // 彻底杜绝旧宿主 m_isHovering 永久卡死在 true 导致鼠标回移时两张贴图工具栏全部消失。
    if (prevOwnerCleanup) {
        prevOwnerCleanup();
    }
}

void PinFloatingBarWindow::syncOwnerPosition(HWND ownerHwnd, const RECT& pinScreenRect) {
    if (!m_visible || !ownerHwnd || m_ownerHwnd != ownerHwnd || !m_hwnd || !IsWindow(m_hwnd)) {
        return;
    }
    m_pinScreenRect = pinScreenRect;
    // 若存在 Tooltip 或停靠象限发生变化，直接平滑重算并原子更新，避免越界或偏移
    const float panelW = m_panelRect.right - m_panelRect.left;
    const float panelH = m_panelRect.bottom - m_panelRect.top;
    if (panelW <= 4.0f || panelH <= 4.0f) return;

    if (m_hoveredIndex >= 0) {
        rebuildLayoutAndRender();
        return;
    }

    const HMONITOR mon = MonitorFromRect(&m_pinScreenRect, MONITOR_DEFAULTTONEAREST);
    const RECT workArea = tools3000::core::dpi::workArea(mon);
    const auto placement = computeDockedPlacement(
        m_pinScreenRect, panelW, panelH, m_dpiScale, workArea, m_preferAbove);
    m_placedBelow = placement.placedBelow;
    m_dockSide = placement.dockSide;
    m_tooltipScreenRect = {};
    m_windowScreenRect = {
        placement.windowPos.x,
        placement.windowPos.y,
        placement.windowPos.x + placement.windowSize.cx,
        placement.windowPos.y + placement.windowSize.cy
    };
    m_panelScreenRect = {
        placement.windowPos.x + static_cast<LONG>(std::lround(placement.panelRect.left)),
        placement.windowPos.y + static_cast<LONG>(std::lround(placement.panelRect.top)),
        placement.windowPos.x + static_cast<LONG>(std::lround(placement.panelRect.right)),
        placement.windowPos.y + static_cast<LONG>(std::lround(placement.panelRect.bottom))
    };
    const bool ownerTopmost = m_ownerHwnd && IsWindow(m_ownerHwnd) &&
        ((GetWindowLongPtrW(m_ownerHwnd, GWL_EXSTYLE) & WS_EX_TOPMOST) != 0);
    const bool barTopmost = (GetWindowLongPtrW(m_hwnd, GWL_EXSTYLE) & WS_EX_TOPMOST) != 0;
    if (m_ownerHwnd && IsWindow(m_ownerHwnd) && ownerTopmost != barTopmost) {
        SetWindowPos(m_hwnd, ownerTopmost ? HWND_TOPMOST : HWND_NOTOPMOST,
                     0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE);
    }
    SetWindowPos(m_hwnd,
                 resolveInsertAfter(m_hwnd, m_ownerHwnd, PinContextMenu::instance().activeRootHwnd()),
                 placement.windowPos.x, placement.windowPos.y,
                 0, 0,
                 SWP_NOSIZE | SWP_NOACTIVATE | SWP_SHOWWINDOW);
}

void PinFloatingBarWindow::hideIfOwnedBy(HWND ownerHwnd) noexcept {
    if (m_ownerHwnd == ownerHwnd) {
        hide();
    }
}

void PinFloatingBarWindow::hide() noexcept {
    m_visible = false;
    m_ownerHwnd = nullptr;
    m_kind = PinFloatingBarKind::Hidden;
    m_dockSide = PinFloatingBarDockSide::Above;
    m_sticky = false;
    m_trackingMouse = false;
    m_pointerInsideBar = false;
    m_hoveredIndex = -1;
    m_pressedIndex = -1;
    m_dragStarted = false;
    m_outsideSinceTick = 0;
    m_lastInsideSafeZoneTick = 0;
    m_lastOnOwnerOrBarTick = 0;
    m_panelScreenRect = {};
    m_tooltipScreenRect = {};
    m_windowScreenRect = {};
    m_items.clear();
    m_laidOut.clear();
    m_onCommand = nullptr;
    m_onDragStart = nullptr;
    m_onHoverEnter = nullptr;
    m_onHoverLeave = nullptr;
    m_onOwnershipLost = nullptr;
    m_shouldPauseAutoHide = nullptr;
    if (m_hwnd && IsWindow(m_hwnd)) {
        KillTimer(m_hwnd, kTimerIdHoverBridge);
        ShowWindow(m_hwnd, SW_HIDE);
    }
    releaseSurface();
}

void PinFloatingBarWindow::rebuildLayoutAndRender() {
    if (!m_visible || !m_hwnd || !IsWindow(m_hwnd) || !m_dcTarget) return;

    const bool winWasVisible = (IsWindowVisible(m_hwnd) != FALSE);
    const RECT prevWinScreenRect = m_windowScreenRect;

    const float s = m_dpiScale;
    const float shadow = std::ceil(kShadowMarginDip * s);
    const float padX = 5.0f * s;
    const float padY = 4.0f * s;
    const float gap = 3.0f * s;
    const float btnH = 24.0f * s;
    const float panelH = btnH + padY * 2.0f;

    // 1. 测量每个槽位宽度
    std::vector<float> itemWidths(m_items.size(), 0.0f);
    float contentW = 0.0f;
    for (size_t i = 0; i < m_items.size(); ++i) {
        const auto& it = m_items[i];
        float w = 0.0f;
        if (it.isDivider) {
            w = 7.0f * s;
        } else if (it.isColorDot) {
            w = 18.0f * s;
        } else if (it.fixedWidthDip > 0.0f) {
            w = it.fixedWidthDip * s;
        } else if (!it.label.empty()) {
            const float tw = measureTextWidth(it.label);
            const float leadReserve = it.hasLeadingDot
                ? (16.0f * s)
                : (it.hasIcon ? (18.0f * s) : 0.0f);
            w = (std::max)(26.0f * s, std::ceil(leadReserve + tw + 12.0f * s));
        } else {
            w = 26.0f * s;
        }
        itemWidths[i] = w;
        contentW += w;
        if (i + 1 < m_items.size() && !it.isColorDot) {
            contentW += gap;
        }
    }
    const float panelW = contentW + padX * 2.0f;

    // 2. 计算主面板绝对屏幕坐标（悬停弹出 Tooltip 时主面板像素位置 100% 锁定不动）
    const HMONITOR mon = MonitorFromRect(&m_pinScreenRect, MONITOR_DEFAULTTONEAREST);
    const RECT workArea = tools3000::core::dpi::workArea(mon);
    const auto placement = computeDockedPlacement(
        m_pinScreenRect, panelW, panelH, s, workArea, m_preferAbove);
    m_placedBelow = placement.placedBelow;
    m_dockSide = placement.dockSide;
    m_tooltipScreenRect = {};

    const float panelScrL = static_cast<float>(placement.windowPos.x) + placement.panelRect.left;
    const float panelScrT = static_cast<float>(placement.windowPos.y) + placement.panelRect.top;
    const float panelScrR = static_cast<float>(placement.windowPos.x) + placement.panelRect.right;
    const float panelScrB = static_cast<float>(placement.windowPos.y) + placement.panelRect.bottom;
    m_panelScreenRect = {
        static_cast<LONG>(std::lround(panelScrL)),
        static_cast<LONG>(std::lround(panelScrT)),
        static_cast<LONG>(std::lround(panelScrR)),
        static_cast<LONG>(std::lround(panelScrB))
    };

    // 3. 计算悬停微晶 Tooltip 屏幕矩形（朝远离贴图方向展开，零裁切、零挡图）
    bool hasTooltip = false;
    std::wstring tooltipText;
    D2D1_RECT_F tipScrRect{};
    if (m_hoveredIndex >= 0 && static_cast<size_t>(m_hoveredIndex) < m_items.size()) {
        const auto& hovItem = m_items[static_cast<size_t>(m_hoveredIndex)];
        if (!hovItem.tooltip.empty()) {
            tooltipText = hovItem.tooltip;
            float itemOffset = padX;
            for (int i = 0; i < m_hoveredIndex; ++i) {
                itemOffset += itemWidths[static_cast<size_t>(i)];
                if (!m_items[static_cast<size_t>(i)].isColorDot) {
                    itemOffset += gap;
                }
            }
            const float anchorScrX = panelScrL + itemOffset + itemWidths[static_cast<size_t>(m_hoveredIndex)] * 0.5f;
            const float tipW = (std::max)(44.0f * s, measureTooltipWidth(tooltipText) + 16.0f * s);
            const float tipH = 24.0f * s;
            const float tipGap = 5.0f * s;
            const float edgePad = 4.0f * s;

            const float waL = static_cast<float>(workArea.left) + edgePad;
            const float waR = static_cast<float>(workArea.right) - edgePad;
            const float waT = static_cast<float>(workArea.top) + edgePad;
            const float waB = static_cast<float>(workArea.bottom) - edgePad;

            const float tipL = std::round(std::clamp(anchorScrX - tipW * 0.5f, waL, (std::max)(waL, waR - tipW)));
            const bool preferTipAbove = (m_dockSide == PinFloatingBarDockSide::Above);
            float tipT = preferTipAbove ? (panelScrT - tipGap - tipH) : (panelScrB + tipGap);
            if (preferTipAbove && tipT < waT) {
                tipT = panelScrB + tipGap;
            } else if (!preferTipAbove && tipT + tipH > waB && panelScrT - tipGap - tipH >= waT) {
                tipT = panelScrT - tipGap - tipH;
            }
            tipT = std::round(std::clamp(tipT, waT, (std::max)(waT, waB - tipH)));
            tipScrRect = D2D1::RectF(tipL, tipT, tipL + tipW, tipT + tipH);
            hasTooltip = true;
        }
    }
    if (hasTooltip) {
        m_tooltipScreenRect = {
            static_cast<LONG>(std::floor(tipScrRect.left)),
            static_cast<LONG>(std::floor(tipScrRect.top)),
            static_cast<LONG>(std::ceil(tipScrRect.right)),
            static_cast<LONG>(std::ceil(tipScrRect.bottom))
        };
    } else {
        m_tooltipScreenRect = {};
    }

    // 4. 合并主面板与 Tooltip 包围盒作为最终分层窗口几何，反算局部坐标
    const float unionL = hasTooltip ? (std::min)(panelScrL, tipScrRect.left) : panelScrL;
    const float unionT = hasTooltip ? (std::min)(panelScrT, tipScrRect.top) : panelScrT;
    const float unionR = hasTooltip ? (std::max)(panelScrR, tipScrRect.right) : panelScrR;
    const float unionB = hasTooltip ? (std::max)(panelScrB, tipScrRect.bottom) : panelScrB;

    const LONG winX = static_cast<LONG>(std::floor(unionL - shadow));
    const LONG winY = static_cast<LONG>(std::floor(unionT - shadow));
    const int W = (std::max)(1, static_cast<int>(std::ceil(unionR + shadow)) - static_cast<int>(winX));
    const int H = (std::max)(1, static_cast<int>(std::ceil(unionB + shadow)) - static_cast<int>(winY));

    m_windowSize = SIZE{W, H};
    m_windowScreenRect = {winX, winY, winX + W, winY + H};
    m_panelRect = D2D1::RectF(
        panelScrL - static_cast<float>(winX),
        panelScrT - static_cast<float>(winY),
        panelScrR - static_cast<float>(winX),
        panelScrB - static_cast<float>(winY));
    const D2D1_RECT_F tipLocalRect = hasTooltip
        ? D2D1::RectF(
              tipScrRect.left - static_cast<float>(winX),
              tipScrRect.top - static_cast<float>(winY),
              tipScrRect.right - static_cast<float>(winX),
              tipScrRect.bottom - static_cast<float>(winY))
        : D2D1_RECT_F{};

    // 5. 构建项命中矩形（相对分层窗口局部坐标）
    m_laidOut.clear();
    m_laidOut.reserve(m_items.size());
    float curX = m_panelRect.left + padX;
    const float itemTop = m_panelRect.top + padY;
    const float itemBot = itemTop + btnH;
    for (size_t i = 0; i < m_items.size(); ++i) {
        const float w = itemWidths[i];
        m_laidOut.push_back({m_items[i], D2D1::RectF(curX, itemTop, curX + w, itemBot)});
        curX += w;
        if (i + 1 < m_items.size() && !m_items[i].isColorDot) {
            curX += gap;
        }
    }

    // 6. 准备 32-bit 预乘 Alpha DIB 表面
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
    ++m_renderCount;
    const float cornerR = (m_kind == PinFloatingBarKind::HoverToolbar ? 10.5f : 11.5f) * s;

    // 防自拍：仅在窗口隐藏显现前或新位置与旧可见窗口无重叠时抓拍局部模糊背板；悬停高亮/Tooltip 伸缩直接复用缓存
    (void)m_backdropCache.ensureForScreenRect(
        m_dcTarget.Get(),
        m_panelScreenRect,
        winWasVisible,
        winWasVisible ? &prevWinScreenRect : nullptr);

    m_dcTarget->BeginDraw();
    m_dcTarget->Clear(D2D1::ColorF(0.0f, 0.0f, 0.0f, 0.0f));

    {
        const auto backdropCtx = m_backdropCache.makeContext(
            m_d2dFactory.Get(),
            D2D1::Point2F(m_panelRect.left, m_panelRect.top),
            D2D1::SizeF(m_panelRect.right - m_panelRect.left, m_panelRect.bottom - m_panelRect.top));
        const FloatingGlassBar::ScopedGlassBackdrop backdropScope(
            backdropCtx.blurredBitmap ? &backdropCtx : nullptr);
        FloatingGlassBar::drawGlassPanel(m_dcTarget.Get(), m_panelRect, cornerR, pal.isDark, s);
    }

    ComPtr<ID2D1SolidColorBrush> txtBr, iconDefBr, iconHovBr, subBr, accentBr, accentTextBr, accentSoftBr, onAccentBr, ringWhiteBr, dotShadowBr;
    m_dcTarget->CreateSolidColorBrush(pal.textPrimary, txtBr.GetAddressOf());
    m_dcTarget->CreateSolidColorBrush(pal.iconDefault, iconDefBr.GetAddressOf());
    m_dcTarget->CreateSolidColorBrush(pal.iconHover, iconHovBr.GetAddressOf());
    m_dcTarget->CreateSolidColorBrush(pal.textSecondary, subBr.GetAddressOf());
    m_dcTarget->CreateSolidColorBrush(D2D1::ColorF(accentRgb.r, accentRgb.g, accentRgb.b, 0.96f), accentBr.GetAddressOf());
    m_dcTarget->CreateSolidColorBrush(pal.accentText, accentTextBr.GetAddressOf());
    m_dcTarget->CreateSolidColorBrush(D2D1::ColorF(accentRgb.r, accentRgb.g, accentRgb.b, pal.isDark ? 0.24f : 0.14f), accentSoftBr.GetAddressOf());
    m_dcTarget->CreateSolidColorBrush(pal.onAccent, onAccentBr.GetAddressOf());
    m_dcTarget->CreateSolidColorBrush(D2D1::ColorF(1.0f, 1.0f, 1.0f, 0.95f), ringWhiteBr.GetAddressOf());
    m_dcTarget->CreateSolidColorBrush(D2D1::ColorF(0.0f, 0.0f, 0.0f, pal.isDark ? 0.36f : 0.14f), dotShadowBr.GetAddressOf());

    for (size_t i = 0; i < m_laidOut.size(); ++i) {
        const auto& entry = m_laidOut[i];
        const auto& it = entry.item;
        const D2D1_RECT_F& rc = entry.rect;
        const bool hov = (static_cast<int>(i) == m_hoveredIndex);

        if (it.isDivider) {
            const float xPos = std::floor((rc.left + rc.right) * 0.5f) + 0.5f;
            FloatingGlassBar::drawSeparator(
                m_dcTarget.Get(), xPos, rc.top + 3.0f * s, rc.bottom - 3.0f * s, 1.0f, pal.isDark);
            continue;
        }

        if (it.isColorDot) {
            const float dotCx = (rc.left + rc.right) * 0.5f;
            const float dotCy = (rc.top + rc.bottom) * 0.5f;
            const float rDot = (it.isActive ? 6.0f : (hov ? 5.6f : 4.9f)) * s;
            ComPtr<ID2D1SolidColorBrush> dotBr, glowBr;
            m_dcTarget->CreateSolidColorBrush(it.dotColor, dotBr.GetAddressOf());
            if (it.isActive || hov) {
                D2D1_COLOR_F gc = it.dotColor;
                gc.a = it.isActive ? 0.32f : 0.18f;
                m_dcTarget->CreateSolidColorBrush(gc, glowBr.GetAddressOf());
                if (glowBr) {
                    m_dcTarget->FillEllipse(D2D1::Ellipse({dotCx, dotCy}, rDot + 2.2f * s, rDot + 2.2f * s), glowBr.Get());
                }
            }
            if (dotShadowBr) {
                m_dcTarget->FillEllipse(D2D1::Ellipse({dotCx, dotCy + 0.8f * s}, rDot, rDot), dotShadowBr.Get());
            }
            if (dotBr) {
                m_dcTarget->FillEllipse(D2D1::Ellipse({dotCx, dotCy}, rDot, rDot), dotBr.Get());
            }
            if (it.isActive && ringWhiteBr) {
                m_dcTarget->DrawEllipse(D2D1::Ellipse({dotCx, dotCy}, rDot - 1.1f * s, rDot - 1.1f * s), ringWhiteBr.Get(), 1.3f * s);
            }
            continue;
        }

        if (it.isStaticLabel) {
            if (subBr && m_centerFmt && !it.label.empty()) {
                m_dcTarget->DrawTextW(
                    it.label.c_str(), static_cast<UINT32>(it.label.size()),
                    m_centerFmt.Get(), rc, subBr.Get(), D2D1_DRAW_TEXT_OPTIONS_CLIP);
            }
            continue;
        }

        const float pillR = 7.0f * s;
        if (it.isPrimary) {
            FloatingGlassBar::drawButtonPill(
                m_dcTarget.Get(), rc, pillR, hov, false, false, true, 1.0f, pal.isDark);
            if (onAccentBr && m_centerFmt && !it.label.empty()) {
                m_dcTarget->DrawTextW(
                    it.label.c_str(), static_cast<UINT32>(it.label.size()),
                    m_centerFmt.Get(), rc, onAccentBr.Get(), D2D1_DRAW_TEXT_OPTIONS_CLIP);
            }
            continue;
        }

        FloatingGlassBar::drawButtonPill(
            m_dcTarget.Get(), rc, pillR, hov, it.isActive, it.isDanger, false, 1.0f, pal.isDark);

        ComPtr<ID2D1SolidColorBrush> customAccBr;
        if (it.hasCustomAccent) {
            m_dcTarget->CreateSolidColorBrush(it.customAccent, customAccBr.GetAddressOf());
        }

        ID2D1SolidColorBrush* activeGlyphBr =
            (it.isActive && !it.isDanger && accentTextBr) ? accentTextBr.Get()
            : (hov && iconHovBr) ? iconHovBr.Get()
            : (iconDefBr ? iconDefBr.Get() : txtBr.Get());

        if (it.hasLeadingDot) {
            ComPtr<ID2D1SolidColorBrush> leadDotBr;
            m_dcTarget->CreateSolidColorBrush(it.leadingDotColor, leadDotBr.GetAddressOf());
            if (leadDotBr) {
                const float rDot = 3.8f * s;
                const float dotCx = rc.left + 7.5f * s + rDot;
                const float dotCy = (rc.top + rc.bottom) * 0.5f;
                m_dcTarget->FillEllipse(D2D1::Ellipse({dotCx, dotCy}, rDot, rDot), leadDotBr.Get());
            }
        } else if (it.hasIcon && it.icon != CaptureIconId::None && activeGlyphBr) {
            const bool iconOnly = it.label.empty();
            const D2D1_RECT_F icRc = iconOnly
                ? D2D1::RectF(rc.left + 2.5f * s, rc.top + 2.0f * s, rc.right - 2.5f * s, rc.bottom - 2.0f * s)
                : D2D1::RectF(rc.left + 4.5f * s, rc.top + 2.5f * s, rc.left + 20.5f * s, rc.bottom - 2.5f * s);
            if (customAccBr) {
                CaptureVectorIcons::renderIconWithAccent(
                    m_dcTarget.Get(), m_d2dFactory.Get(), it.icon, icRc,
                    activeGlyphBr, customAccBr.Get(), s);
            } else {
                CaptureVectorIcons::renderIcon(
                    m_dcTarget.Get(), m_d2dFactory.Get(), it.icon, icRc, activeGlyphBr, s);
            }
        }

        if (!it.label.empty()) {
            ID2D1SolidColorBrush* useTxt = (it.isActive && accentBr && !pal.isDark) ? accentBr.Get() : txtBr.Get();
            if (useTxt) {
                if (it.hasLeadingDot && m_labelFmt) {
                    const D2D1_RECT_F lblRc = D2D1::RectF(
                        rc.left + 18.0f * s, rc.top,
                        (std::max)(rc.left + 18.0f * s, rc.right - 5.0f * s), rc.bottom);
                    m_dcTarget->DrawTextW(
                        it.label.c_str(), static_cast<UINT32>(it.label.size()),
                        m_labelFmt.Get(), lblRc, useTxt, D2D1_DRAW_TEXT_OPTIONS_CLIP);
                } else if (it.hasIcon && it.icon != CaptureIconId::None && m_labelFmt) {
                    const D2D1_RECT_F lblRc = D2D1::RectF(
                        rc.left + 21.5f * s, rc.top,
                        (std::max)(rc.left + 21.5f * s, rc.right - 4.0f * s), rc.bottom);
                    m_dcTarget->DrawTextW(
                        it.label.c_str(), static_cast<UINT32>(it.label.size()),
                        m_labelFmt.Get(), lblRc, useTxt, D2D1_DRAW_TEXT_OPTIONS_CLIP);
                } else if (m_centerFmt) {
                    m_dcTarget->DrawTextW(
                        it.label.c_str(), static_cast<UINT32>(it.label.size()),
                        m_centerFmt.Get(), rc, useTxt, D2D1_DRAW_TEXT_OPTIONS_CLIP);
                }
            }
        }
    }

    // 7. 绘制悬停微晶 Tooltip 胶囊（采用高级深色 HUD 材质，清透醒目）
    if (hasTooltip && m_tooltipFmt) {
        const auto hudPal = FloatingGlassBar::resolveHudPalette();
        FloatingGlassBar::drawGlassPanel(m_dcTarget.Get(), tipLocalRect, 6.0f * s, hudPal.isDark, s);
        ComPtr<ID2D1SolidColorBrush> tipTxtBr;
        m_dcTarget->CreateSolidColorBrush(hudPal.textPrimary, tipTxtBr.GetAddressOf());
        if (tipTxtBr) {
            m_dcTarget->DrawTextW(
                tooltipText.c_str(), static_cast<UINT32>(tooltipText.size()),
                m_tooltipFmt.Get(), tipLocalRect, tipTxtBr.Get(), D2D1_DRAW_TEXT_OPTIONS_CLIP);
        }
    }

    const HRESULT hr = m_dcTarget->EndDraw();
    if (FAILED(hr)) {
        m_backdropCache.reset();
        m_dcTarget.Reset();
        return;
    }

    POINT ptSrc{0, 0};
    POINT ptDst{winX, winY};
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
                 resolveInsertAfter(m_hwnd, m_ownerHwnd, PinContextMenu::instance().activeRootHwnd()),
                 winX, winY, W, H,
                 SWP_NOACTIVATE | SWP_SHOWWINDOW);
}

HWND PinFloatingBarWindow::resolveInsertAfter(
    HWND barHwnd,
    HWND ownerHwnd,
    HWND activeMenuRootHwnd) noexcept {
    auto isTopmost = [](HWND h) noexcept -> bool {
        return h && IsWindow(h) && ((GetWindowLongPtrW(h, GWL_EXSTYLE) & WS_EX_TOPMOST) != 0);
    };

    const bool ownerValid = ownerHwnd && IsWindow(ownerHwnd);
    const bool ownerTopmost = ownerValid && isTopmost(ownerHwnd);

    // 1. 置顶宿主最高优先级护栏：只要右键/分组复合菜单正在打开，外置工具栏严格让位在菜单根窗紧下方
    if ((!ownerValid || ownerTopmost) &&
        activeMenuRootHwnd && activeMenuRootHwnd != barHwnd && isTopmost(activeMenuRootHwnd)) {
        return activeMenuRootHwnd;
    }

    // 2. 置顶宿主常规态：沿 GW_HWNDPREV 寻找 ownerHwnd 上方紧邻的其它可见 TOPMOST 窗口，
    //    将外置工具栏精准插入 ownerHwnd 正上方、同时绝不越过更高的置顶贴图/菜单。
    if (ownerTopmost) {
        HWND cur = GetWindow(ownerHwnd, GW_HWNDPREV);
        int guard = 0;
        while (cur && guard++ < 128) {
            if (cur != barHwnd &&
                !PinBorderChromeWindow::instance().isChromeWindow(cur) &&
                IsWindowVisible(cur) &&
                isTopmost(cur)) {
                return cur;
            }
            cur = GetWindow(cur, GW_HWNDPREV);
        }
        return HWND_TOPMOST;
    }

    // 3. 非置顶普通帯宿主（#204 电子相框）：严格锚定于普通帯中 ownerHwnd 正上方，绝不越过更高的普通应用窗或升回置顶帯
    if (ownerValid) {
        HWND cur = GetWindow(ownerHwnd, GW_HWNDPREV);
        int guard = 0;
        while (cur && guard++ < 128) {
            if (cur != barHwnd &&
                !PinBorderChromeWindow::instance().isChromeWindow(cur) &&
                IsWindowVisible(cur) &&
                !isTopmost(cur)) {
                return cur;
            }
            cur = GetWindow(cur, GW_HWNDPREV);
        }
        return HWND_NOTOPMOST;
    }

    return HWND_TOPMOST;
}

int PinFloatingBarWindow::hitTestItem(float localX, float localY) const noexcept {
    for (size_t i = 0; i < m_laidOut.size(); ++i) {
        const auto& it = m_laidOut[i].item;
        if (it.isDivider || it.isStaticLabel || it.commandId < 0) continue;
        if (ptInRectF(m_laidOut[i].rect, localX, localY)) {
            return static_cast<int>(i);
        }
    }
    return -1;
}

LRESULT CALLBACK PinFloatingBarWindow::wndProc(HWND hwnd, UINT msg, WPARAM wParam, LPARAM lParam) {
    auto* self = reinterpret_cast<PinFloatingBarWindow*>(GetWindowLongPtrW(hwnd, GWLP_USERDATA));
    if (!self) {
        return DefWindowProcW(hwnd, msg, wParam, lParam);
    }

    switch (msg) {
        case WM_MOUSEACTIVATE:
            // 严禁抢夺宿主贴图焦点，保障贴图改字/键盘快捷键零中断
            return MA_NOACTIVATE;

        case WM_SETCURSOR: {
            if (LOWORD(lParam) == HTCLIENT) {
                POINT pt{};
                if (GetCursorPos(&pt) && ScreenToClient(hwnd, &pt)) {
                    const int hit = self->hitTestItem(static_cast<float>(pt.x), static_cast<float>(pt.y));
                    SetCursor(LoadCursor(nullptr, hit >= 0 ? IDC_HAND : IDC_ARROW));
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
                // 双向悬停保活：仅非粘滞悬停浮条需通知宿主取消淡出倒计时；
                // Click 粘滞工具栏独立保活，避免在鼠标离开浮条后残留宿主 m_isHovering 高亮态
                auto onEnter = self->m_onHoverEnter;
                if (!self->m_sticky && onEnter) {
                    onEnter();
                }
            }
            const float x = static_cast<float>(GET_X_LPARAM(lParam));
            const float y = static_cast<float>(GET_Y_LPARAM(lParam));

            // 拖出文件手柄：按下并拖动超过 4px 阈值即立刻启动原生 OLE DoDragDrop
            if (self->m_pressedIndex >= 0 && !self->m_dragStarted &&
                static_cast<size_t>(self->m_pressedIndex) < self->m_laidOut.size() &&
                self->m_laidOut[static_cast<size_t>(self->m_pressedIndex)].item.isDragTrigger &&
                (wParam & MK_LBUTTON) != 0) {
                const float dx = x - static_cast<float>(self->m_pressLocalPt.x);
                const float dy = y - static_cast<float>(self->m_pressLocalPt.y);
                const float threshold = (std::max)(4.0f, 4.0f * self->m_dpiScale);
                if (dx * dx + dy * dy >= threshold * threshold) {
                    const int cmdId = self->m_laidOut[static_cast<size_t>(self->m_pressedIndex)].item.commandId;
                    self->m_dragStarted = true;
                    self->m_pressedIndex = -1;
                    if (GetCapture() == hwnd) {
                        ReleaseCapture();
                    }
                    auto dragCb = self->m_onDragStart;
                    if (dragCb) {
                        dragCb(cmdId);
                    }
                    return 0;
                }
            }

            const int hit = self->hitTestItem(x, y);
            if (hit != self->m_hoveredIndex) {
                self->m_hoveredIndex = hit;
                self->rebuildLayoutAndRender();
            }
            return 0;
        }

        case WM_MOUSELEAVE: {
            self->m_trackingMouse = false;
            self->m_pointerInsideBar = false;
            if (self->m_hoveredIndex != -1) {
                self->m_hoveredIndex = -1;
                if (self->m_visible) {
                    self->rebuildLayoutAndRender();
                }
            }
            if (!self->m_sticky && self->m_visible) {
                SetTimer(hwnd, kTimerIdHoverBridge, kHoverPollIntervalMs, nullptr);
            }
            return 0;
        }

        case WM_TIMER: {
            if (wParam == kTimerIdHoverBridge) {
                if (!self->m_visible || self->m_sticky) {
                    KillTimer(hwnd, kTimerIdHoverBridge);
                    return 0;
                }
                if (!self->m_ownerHwnd || !IsWindow(self->m_ownerHwnd) || !IsWindowVisible(self->m_ownerHwnd)) {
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
                // 锁 2：真实 Z-Order 顶层命中裁决，避免被更高贴图遮挡的底层矩形虚报 onPin 永久续期
                const bool onPin = isCursorActuallyOverWindow(ownerHwnd, pt);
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

                // 若光标已移至另一窗口（例如另一张贴图）之上、仅仅恰好落入原宿主安全走廊投影带内：
                // 仅给予短时跨缝保护窗 kBridgeLockGraceMs；一旦超时仍停在目标贴图上，直接主动交接唤醒目标贴图！
                if (onBarOrBridge) {
                    const bool cursorOnOtherWindow =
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
                    // 锁 3：隐藏接力唤醒。若此时光标正静止停在另一张贴图表面（不再产生 WM_MOUSEMOVE），
                    // 立即唤醒该贴图呈现外置工具栏，根治多贴图切换后双双消失。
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
            self->m_pressedIndex = self->hitTestItem(x, y);
            self->m_pressLocalPt = POINT{static_cast<LONG>(x), static_cast<LONG>(y)};
            self->m_dragStarted = false;
            if (self->m_pressedIndex >= 0) {
                SetCapture(hwnd);
            }
            return 0;
        }

        case WM_LBUTTONUP: {
            const int pressed = std::exchange(self->m_pressedIndex, -1);
            const bool wasDragging = std::exchange(self->m_dragStarted, false);
            if (GetCapture() == hwnd) {
                ReleaseCapture();
            }
            if (!wasDragging && pressed >= 0 && static_cast<size_t>(pressed) < self->m_laidOut.size()) {
                const float x = static_cast<float>(GET_X_LPARAM(lParam));
                const float y = static_cast<float>(GET_Y_LPARAM(lParam));
                if (self->hitTestItem(x, y) == pressed) {
                    const auto& entry = self->m_laidOut[static_cast<size_t>(pressed)];
                    const int cmdId = entry.item.commandId;
                    const bool shift = (GetKeyState(VK_SHIFT) & 0x8000) != 0;
                    const POINT anchorScreen{
                        self->m_windowScreenRect.left + static_cast<LONG>(std::lround((entry.rect.left + entry.rect.right) * 0.5f)),
                        self->m_windowScreenRect.top + static_cast<LONG>(std::lround(entry.rect.bottom))
                    };
                    auto cb = self->m_onCommand;
                    if (cb) {
                        cb(cmdId, shift, anchorScreen);
                    }
                }
            }
            return 0;
        }

        case WM_CANCELMODE:
        case WM_CAPTURECHANGED: {
            self->m_pressedIndex = -1;
            self->m_dragStarted = false;
            return 0;
        }

        default:
            break;
    }

    return DefWindowProcW(hwnd, msg, wParam, lParam);
}

} // namespace tools3000::capture

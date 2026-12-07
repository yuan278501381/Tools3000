// ─────────────────────────────────────────────────────────────────────────────
// PinFloatingBarWindow.cpp — 小尺寸贴图外置无焦点微晶浮条宿主窗口实现
//
// 版权声明: Copyright (c) 2026 Yy1 (yuan278501381). All rights reserved.
// ─────────────────────────────────────────────────────────────────────────────

#include "capture/PinFloatingBarWindow.h"
#include "capture/FloatingGlassBar.h"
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
    const float s = std::clamp(dpiScale > 0.0f ? dpiScale : 1.0f, 1.0f, 4.0f);
    const float shadow = std::ceil(kShadowMarginDip * s);
    const float gap = std::ceil(kDockGapDip * s);
    const float edgePad = std::ceil(4.0f * s);

    const float pW = (std::max)(24.0f * s, std::ceil(panelWidthPx));
    const float pH = (std::max)(24.0f * s, std::ceil(panelHeightPx));

    const float pinCx = (static_cast<float>(pinScreenRect.left) + static_cast<float>(pinScreenRect.right)) * 0.5f;
    float panelX = std::round(pinCx - pW * 0.5f);

    const bool hasWorkArea = (workArea.right > workArea.left && workArea.bottom > workArea.top);
    if (hasWorkArea) {
        const float minX = static_cast<float>(workArea.left) + edgePad;
        const float maxX = (std::max)(minX, static_cast<float>(workArea.right) - pW - edgePad);
        panelX = std::clamp(panelX, minX, maxX);
    }

    const float aboveY = static_cast<float>(pinScreenRect.top) - gap - pH;
    const float belowY = static_cast<float>(pinScreenRect.bottom) + gap;
    float panelY = preferAbove ? aboveY : belowY;
    bool placedBelow = !preferAbove;

    if (hasWorkArea) {
        const float waTop = static_cast<float>(workArea.top) + edgePad;
        const float waBot = static_cast<float>(workArea.bottom) - edgePad;
        if (preferAbove) {
            if (aboveY < waTop && belowY + pH <= waBot) {
                panelY = belowY;
                placedBelow = true;
            } else if (aboveY < waTop) {
                const float roomAbove = static_cast<float>(pinScreenRect.top) - waTop;
                const float roomBelow = waBot - static_cast<float>(pinScreenRect.bottom);
                if (roomBelow > roomAbove) {
                    panelY = std::clamp(belowY, waTop, (std::max)(waTop, waBot - pH));
                    placedBelow = true;
                } else {
                    panelY = waTop;
                    placedBelow = false;
                }
            }
        } else {
            if (belowY + pH > waBot && aboveY >= waTop) {
                panelY = aboveY;
                placedBelow = false;
            } else {
                panelY = std::clamp(belowY, waTop, (std::max)(waTop, waBot - pH));
                placedBelow = true;
            }
        }
    }

    out.windowPos.x = static_cast<LONG>(std::lround(panelX - shadow));
    out.windowPos.y = static_cast<LONG>(std::lround(panelY - shadow));
    out.windowSize.cx = static_cast<LONG>(std::ceil(pW + shadow * 2.0f));
    out.windowSize.cy = static_cast<LONG>(std::ceil(pH + shadow * 2.0f));
    out.panelRect = D2D1::RectF(shadow, shadow, shadow + pW, shadow + pH);
    out.placedBelow = placedBelow;
    return out;
}

bool PinFloatingBarWindow::isPointInsideOrBridging(HWND ownerHwnd, POINT screenPt) const noexcept {
    if (!m_visible || !ownerHwnd || m_ownerHwnd != ownerHwnd) {
        return false;
    }
    const int margin = static_cast<int>(std::lround(6.0f * (std::max)(1.0f, m_dpiScale)));
    // 1. 直接落在浮条主面板区域（放宽 4px 防边缘抖动）
    RECT panelScreen{
        m_windowScreenRect.left + static_cast<LONG>(std::floor(m_panelRect.left)) - margin,
        m_windowScreenRect.top + static_cast<LONG>(std::floor(m_panelRect.top)) - margin,
        m_windowScreenRect.left + static_cast<LONG>(std::ceil(m_panelRect.right)) + margin,
        m_windowScreenRect.top + static_cast<LONG>(std::ceil(m_panelRect.bottom)) + margin
    };
    if (PtInRect(&panelScreen, screenPt) != FALSE) {
        return true;
    }
    // 2. 落在贴图与浮条之间的狭小过渡走廊内
    RECT pinRc = m_pinScreenRect;
    if (IsWindow(ownerHwnd)) {
        GetWindowRect(ownerHwnd, &pinRc);
    }
    RECT bridge{};
    bridge.left = (std::min)(pinRc.left, panelScreen.left) - margin;
    bridge.right = (std::max)(pinRc.right, panelScreen.right) + margin;
    if (m_placedBelow) {
        bridge.top = pinRc.bottom - 2;
        bridge.bottom = panelScreen.top + 2;
    } else {
        bridge.top = panelScreen.bottom - 2;
        bridge.bottom = pinRc.top + 2;
    }
    return (bridge.bottom >= bridge.top) && (PtInRect(&bridge, screenPt) != FALSE);
}

bool PinFloatingBarWindow::isCursorInsideOrBridging(HWND ownerHwnd) const noexcept {
    POINT pt{};
    if (!GetCursorPos(&pt)) return false;
    return isPointInsideOrBridging(ownerHwnd, pt);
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
    const float s = std::clamp(dpiScale > 0.0f ? dpiScale : 1.0f, 1.0f, 4.0f);
    if (!m_d2dFactory) {
        if (FAILED(D2D1CreateFactory(D2D1_FACTORY_TYPE_SINGLE_THREADED, m_d2dFactory.GetAddressOf()))) {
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
    if (m_labelFmt && m_centerFmt &&
        std::abs(m_cachedFontScale - s) <= 0.005f &&
        m_cachedLangId == curLangId) {
        return true;
    }

    m_labelFmt.Reset();
    m_centerFmt.Reset();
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

void PinFloatingBarWindow::showOrUpdate(const PinFloatingBarShowRequest& req) {
    if (!req.ownerHwnd || !IsWindow(req.ownerHwnd) || req.kind == PinFloatingBarKind::Hidden || req.items.empty()) {
        hideIfOwnedBy(req.ownerHwnd);
        return;
    }
    if (!ensureWindow()) return;

    const bool ownerOrKindChanged = (m_ownerHwnd != req.ownerHwnd || m_kind != req.kind);
    m_ownerHwnd = req.ownerHwnd;
    m_pinScreenRect = req.pinScreenRect;
    m_dpiScale = std::clamp(req.dpiScale > 0.0f ? req.dpiScale : 1.0f, 1.0f, 4.0f);
    m_kind = req.kind;
    m_sticky = req.sticky;
    m_preferAbove = req.preferAbove;
    m_items = req.items;
    m_onCommand = req.onCommand;
    m_onHoverLeave = req.onHoverLeave;
    if (ownerOrKindChanged) {
        m_hoveredIndex = -1;
        m_pressedIndex = -1;
    } else if (m_hoveredIndex >= static_cast<int>(m_items.size())) {
        m_hoveredIndex = -1;
    }

    if (!ensureGraphicsResources(m_dpiScale)) {
        return;
    }

    m_visible = true;
    rebuildLayoutAndRender();

    if (!m_sticky && m_hwnd && IsWindow(m_hwnd)) {
        SetTimer(m_hwnd, kTimerIdHoverBridge, 90, nullptr);
    } else if (m_hwnd && IsWindow(m_hwnd)) {
        KillTimer(m_hwnd, kTimerIdHoverBridge);
    }
}

void PinFloatingBarWindow::syncOwnerPosition(HWND ownerHwnd, const RECT& pinScreenRect) {
    if (!m_visible || !ownerHwnd || m_ownerHwnd != ownerHwnd || !m_hwnd || !IsWindow(m_hwnd)) {
        return;
    }
    m_pinScreenRect = pinScreenRect;
    const float panelW = m_panelRect.right - m_panelRect.left;
    const float panelH = m_panelRect.bottom - m_panelRect.top;
    if (panelW <= 4.0f || panelH <= 4.0f) return;

    const HMONITOR mon = MonitorFromRect(&m_pinScreenRect, MONITOR_DEFAULTTONEAREST);
    const RECT workArea = tools3000::core::dpi::workArea(mon);
    const auto placement = computeDockedPlacement(
        m_pinScreenRect, panelW, panelH, m_dpiScale, workArea, m_preferAbove);
    m_placedBelow = placement.placedBelow;
    m_windowScreenRect = {
        placement.windowPos.x,
        placement.windowPos.y,
        placement.windowPos.x + placement.windowSize.cx,
        placement.windowPos.y + placement.windowSize.cy
    };
    SetWindowPos(m_hwnd, HWND_TOPMOST,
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
    m_sticky = false;
    m_trackingMouse = false;
    m_hoveredIndex = -1;
    m_pressedIndex = -1;
    m_items.clear();
    m_laidOut.clear();
    m_onCommand = nullptr;
    m_onHoverLeave = nullptr;
    if (m_hwnd && IsWindow(m_hwnd)) {
        KillTimer(m_hwnd, kTimerIdHoverBridge);
        ShowWindow(m_hwnd, SW_HIDE);
    }
    releaseSurface();
}

void PinFloatingBarWindow::rebuildLayoutAndRender() {
    if (!m_visible || !m_hwnd || !IsWindow(m_hwnd) || !m_dcTarget) return;

    const float s = m_dpiScale;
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
            const float iconReserve = it.hasIcon ? (18.0f * s) : 0.0f;
            w = (std::max)(26.0f * s, std::ceil(iconReserve + tw + 12.0f * s));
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

    // 2. 计算屏幕外置停靠位姿（自动避让屏幕边缘与任务栏）
    const HMONITOR mon = MonitorFromRect(&m_pinScreenRect, MONITOR_DEFAULTTONEAREST);
    const RECT workArea = tools3000::core::dpi::workArea(mon);
    const auto placement = computeDockedPlacement(
        m_pinScreenRect, panelW, panelH, s, workArea, m_preferAbove);
    m_panelRect = placement.panelRect;
    m_windowSize = placement.windowSize;
    m_placedBelow = placement.placedBelow;
    m_windowScreenRect = {
        placement.windowPos.x,
        placement.windowPos.y,
        placement.windowPos.x + placement.windowSize.cx,
        placement.windowPos.y + placement.windowSize.cy
    };

    // 3. 构建项命中矩形（相对分层窗口局部坐标）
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

    // 4. 准备 32-bit 预乘 Alpha DIB 表面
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
    const auto accentRgb = FloatingGlassBar::effectiveAccentRGB();
    const float cornerR = (m_kind == PinFloatingBarKind::HoverToolbar ? 7.0f : 9.0f) * s;

    m_dcTarget->BeginDraw();
    m_dcTarget->Clear(D2D1::ColorF(0.0f, 0.0f, 0.0f, 0.0f));

    FloatingGlassBar::drawGlassPanel(m_dcTarget.Get(), m_panelRect, cornerR, pal.isDark, s);

    ComPtr<ID2D1SolidColorBrush> txtBr, subBr, accentBr, accentSoftBr, whiteBr, ringWhiteBr, dotShadowBr;
    m_dcTarget->CreateSolidColorBrush(pal.textPrimary, txtBr.GetAddressOf());
    m_dcTarget->CreateSolidColorBrush(pal.textSecondary, subBr.GetAddressOf());
    m_dcTarget->CreateSolidColorBrush(D2D1::ColorF(accentRgb.r, accentRgb.g, accentRgb.b, 0.96f), accentBr.GetAddressOf());
    m_dcTarget->CreateSolidColorBrush(D2D1::ColorF(accentRgb.r, accentRgb.g, accentRgb.b, pal.isDark ? 0.28f : 0.16f), accentSoftBr.GetAddressOf());
    m_dcTarget->CreateSolidColorBrush(D2D1::ColorF(1.0f, 1.0f, 1.0f, 0.98f), whiteBr.GetAddressOf());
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

        const float pillR = 5.5f * s;
        if (it.isPrimary && accentBr) {
            m_dcTarget->FillRoundedRectangle(D2D1::RoundedRect(rc, pillR, pillR), accentBr.Get());
            if (whiteBr && m_centerFmt && !it.label.empty()) {
                m_dcTarget->DrawTextW(
                    it.label.c_str(), static_cast<UINT32>(it.label.size()),
                    m_centerFmt.Get(), rc, whiteBr.Get(), D2D1_DRAW_TEXT_OPTIONS_CLIP);
            }
            continue;
        }

        if (it.isActive && accentSoftBr && !it.isDanger) {
            m_dcTarget->FillRoundedRectangle(D2D1::RoundedRect(rc, pillR, pillR), accentSoftBr.Get());
        }
        FloatingGlassBar::drawButtonPill(
            m_dcTarget.Get(), rc, pillR, hov, it.isActive, it.isDanger, false, 0.98f, pal.isDark);

        ComPtr<ID2D1SolidColorBrush> customAccBr;
        if (it.hasCustomAccent) {
            m_dcTarget->CreateSolidColorBrush(it.customAccent, customAccBr.GetAddressOf());
        }

        if (it.hasIcon && it.icon != CaptureIconId::None && txtBr) {
            const bool iconOnly = it.label.empty();
            const D2D1_RECT_F icRc = iconOnly
                ? D2D1::RectF(rc.left + 2.5f * s, rc.top + 2.0f * s, rc.right - 2.5f * s, rc.bottom - 2.0f * s)
                : D2D1::RectF(rc.left + 4.5f * s, rc.top + 2.5f * s, rc.left + 20.5f * s, rc.bottom - 2.5f * s);
            if (customAccBr) {
                CaptureVectorIcons::renderIconWithAccent(
                    m_dcTarget.Get(), m_d2dFactory.Get(), it.icon, icRc,
                    txtBr.Get(), customAccBr.Get(), s);
            } else {
                CaptureVectorIcons::renderIcon(
                    m_dcTarget.Get(), m_d2dFactory.Get(), it.icon, icRc, txtBr.Get(), s);
            }
        }

        if (!it.label.empty()) {
            ID2D1SolidColorBrush* useTxt = (it.isActive && accentBr && !pal.isDark) ? accentBr.Get() : txtBr.Get();
            if (useTxt) {
                if (it.hasIcon && it.icon != CaptureIconId::None && m_labelFmt) {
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

    const HRESULT hr = m_dcTarget->EndDraw();
    if (FAILED(hr)) {
        m_dcTarget.Reset();
        return;
    }

    POINT ptSrc{0, 0};
    POINT ptDst = placement.windowPos;
    SIZE wndSz{W, H};
    BLENDFUNCTION bf{};
    bf.BlendOp = AC_SRC_OVER;
    bf.SourceConstantAlpha = 255;
    bf.AlphaFormat = AC_SRC_ALPHA;

    UpdateLayeredWindow(m_hwnd, nullptr, &ptDst, &wndSz, m_memDc, &ptSrc, 0, &bf, ULW_ALPHA);
    SetWindowPos(m_hwnd, HWND_TOPMOST,
                 placement.windowPos.x, placement.windowPos.y, W, H,
                 SWP_NOACTIVATE | SWP_SHOWWINDOW);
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
            // 严禁抢夺宿主贴图焦点，保障小贴图改字/键盘快捷键零中断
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
            const float x = static_cast<float>(GET_X_LPARAM(lParam));
            const float y = static_cast<float>(GET_Y_LPARAM(lParam));
            const int hit = self->hitTestItem(x, y);
            if (hit != self->m_hoveredIndex) {
                self->m_hoveredIndex = hit;
                self->rebuildLayoutAndRender();
            }
            return 0;
        }

        case WM_MOUSELEAVE: {
            self->m_trackingMouse = false;
            if (self->m_hoveredIndex != -1) {
                self->m_hoveredIndex = -1;
                if (self->m_visible) {
                    self->rebuildLayoutAndRender();
                }
            }
            if (!self->m_sticky && self->m_visible) {
                SetTimer(hwnd, kTimerIdHoverBridge, 70, nullptr);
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
                POINT pt{};
                if (!GetCursorPos(&pt)) {
                    return 0;
                }
                RECT pinRc{};
                const bool onPin = GetWindowRect(self->m_ownerHwnd, &pinRc) && (PtInRect(&pinRc, pt) != FALSE);
                const bool onBarOrBridge = self->isPointInsideOrBridging(self->m_ownerHwnd, pt);
                if (!onPin && !onBarOrBridge) {
                    KillTimer(hwnd, kTimerIdHoverBridge);
                    auto onLeave = self->m_onHoverLeave;
                    self->hide();
                    if (onLeave) {
                        onLeave();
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
            if (self->m_pressedIndex >= 0) {
                SetCapture(hwnd);
            }
            return 0;
        }

        case WM_LBUTTONUP: {
            const int pressed = std::exchange(self->m_pressedIndex, -1);
            if (GetCapture() == hwnd) {
                ReleaseCapture();
            }
            if (pressed >= 0 && static_cast<size_t>(pressed) < self->m_laidOut.size()) {
                const float x = static_cast<float>(GET_X_LPARAM(lParam));
                const float y = static_cast<float>(GET_Y_LPARAM(lParam));
                if (self->hitTestItem(x, y) == pressed) {
                    const int cmdId = self->m_laidOut[static_cast<size_t>(pressed)].item.commandId;
                    const bool shift = (GetKeyState(VK_SHIFT) & 0x8000) != 0;
                    auto cb = self->m_onCommand;
                    if (cb) {
                        cb(cmdId, shift);
                    }
                }
            }
            return 0;
        }

        case WM_CANCELMODE:
        case WM_CAPTURECHANGED: {
            self->m_pressedIndex = -1;
            return 0;
        }

        default:
            break;
    }

    return DefWindowProcW(hwnd, msg, wParam, lParam);
}

} // namespace tools3000::capture

// ─────────────────────────────────────────────────────────────────────────────
// PinFloatingBarWindow.cpp — 贴图全尺寸统一外置无焦点微晶浮条宿主窗口实现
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
    const float s = std::clamp(dpiScale > 0.0f ? dpiScale : 1.0f, 1.0f, 4.0f);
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

bool PinFloatingBarWindow::isPointInsideOrBridging(HWND ownerHwnd, POINT screenPt) const noexcept {
    if (!m_visible || !ownerHwnd || m_ownerHwnd != ownerHwnd) {
        return false;
    }
    const int margin = static_cast<int>(std::lround(6.0f * (std::max)(1.0f, m_dpiScale)));
    const RECT panelScreen{
        m_panelScreenRect.left - margin,
        m_panelScreenRect.top - margin,
        m_panelScreenRect.right + margin,
        m_panelScreenRect.bottom + margin
    };
    if (PtInRect(&panelScreen, screenPt) != FALSE) {
        return true;
    }

    RECT pinRc = m_pinScreenRect;
    if (IsWindow(ownerHwnd)) {
        GetWindowRect(ownerHwnd, &pinRc);
    }

    RECT bridge{};
    switch (m_dockSide) {
        case PinFloatingBarDockSide::Below:
            bridge.left = (std::min)(pinRc.left, panelScreen.left) - margin;
            bridge.right = (std::max)(pinRc.right, panelScreen.right) + margin;
            bridge.top = pinRc.bottom - 2;
            bridge.bottom = panelScreen.top + 2;
            break;
        case PinFloatingBarDockSide::RightOutside:
            bridge.left = pinRc.right - 2;
            bridge.right = panelScreen.left + 2;
            bridge.top = (std::min)(pinRc.top, panelScreen.top) - margin;
            bridge.bottom = (std::max)(pinRc.bottom, panelScreen.bottom) + margin;
            break;
        case PinFloatingBarDockSide::LeftOutside:
            bridge.left = panelScreen.right - 2;
            bridge.right = pinRc.left + 2;
            bridge.top = (std::min)(pinRc.top, panelScreen.top) - margin;
            bridge.bottom = (std::max)(pinRc.bottom, panelScreen.bottom) + margin;
            break;
        case PinFloatingBarDockSide::InsideTop:
            return false;
        case PinFloatingBarDockSide::Above:
        default:
            bridge.left = (std::min)(pinRc.left, panelScreen.left) - margin;
            bridge.right = (std::max)(pinRc.right, panelScreen.right) + margin;
            bridge.top = panelScreen.bottom - 2;
            bridge.bottom = pinRc.top + 2;
            break;
    }
    return (bridge.right >= bridge.left) && (bridge.bottom >= bridge.top) &&
           (PtInRect(&bridge, screenPt) != FALSE);
}

bool PinFloatingBarWindow::isCursorInsideOrBridging(HWND ownerHwnd) const noexcept {
    POINT pt{};
    if (!GetCursorPos(&pt)) return false;
    return isPointInsideOrBridging(ownerHwnd, pt);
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
    m_dockSide = PinFloatingBarDockSide::Above;
    m_sticky = false;
    m_trackingMouse = false;
    m_hoveredIndex = -1;
    m_pressedIndex = -1;
    m_panelScreenRect = {};
    m_windowScreenRect = {};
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

        if (it.hasLeadingDot) {
            ComPtr<ID2D1SolidColorBrush> leadDotBr;
            m_dcTarget->CreateSolidColorBrush(it.leadingDotColor, leadDotBr.GetAddressOf());
            if (leadDotBr) {
                const float rDot = 3.8f * s;
                const float dotCx = rc.left + 7.5f * s + rDot;
                const float dotCy = (rc.top + rc.bottom) * 0.5f;
                m_dcTarget->FillEllipse(D2D1::Ellipse({dotCx, dotCy}, rDot, rDot), leadDotBr.Get());
            }
        } else if (it.hasIcon && it.icon != CaptureIconId::None && txtBr) {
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
    SetWindowPos(m_hwnd, HWND_TOPMOST,
                 winX, winY, W, H,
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
            return 0;
        }

        default:
            break;
    }

    return DefWindowProcW(hwnd, msg, wParam, lParam);
}

} // namespace tools3000::capture

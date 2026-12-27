#include "capture/pin/PinNoteCaptionWindow.h"
#include "core/utils/SharedGpuContext.h"
#include "capture/core/CaptureVectorIcons.h"
#include "capture/core/FloatingGlassBar.h"
#include "capture/pin/PinContextMenu.h"
#include "capture/pin/PinNotePopup.h"
#include "core/i18n/UiI18n.h"
#include "core/utils/DpiUtils.h"
#include "core/utils/DWriteFontUtils.h"
#include "core/utils/WinUtils.h"

#include <algorithm>
#include <cmath>
#include <cstring>

using Microsoft::WRL::ComPtr;

namespace tools3000::capture {

namespace {
constexpr const wchar_t* kPinNoteCaptionClass = L"Tools3000_PinNoteCaptionWindow";
constexpr DWORD kDisplayAffinityExcludeFromCapture = 0x00000011;
constexpr float kCaptionGapDip = 6.0f;
constexpr float kCaptionHeightDip = 26.0f;
constexpr float kCaptionMinWidthDip = 88.0f;
constexpr float kCaptionMaxWidthDip = 420.0f;
constexpr float kCaptionShadowPadDip = 10.0f;

bool rectsOverlap(const RECT& a, const RECT& b) noexcept {
    return a.left < b.right && a.right > b.left && a.top < b.bottom && a.bottom > b.top;
}

HWND resolveCaptionInsertAfter(HWND captionHwnd, HWND ownerHwnd) noexcept {
    const bool ownerTopmost = ownerHwnd && IsWindow(ownerHwnd) &&
        ((GetWindowLongPtrW(ownerHwnd, GWL_EXSTYLE) & WS_EX_TOPMOST) != 0);
    HWND menuRoot = PinContextMenu::instance().activeRootHwnd();
    if (menuRoot && menuRoot != captionHwnd && IsWindow(menuRoot)) {
        return menuRoot;
    }
    return ownerTopmost ? HWND_TOPMOST : HWND_NOTOPMOST;
}
} // namespace

bool PinNoteCaptionWindow::s_classRegistered = false;

PinNoteCaptionWindow& PinNoteCaptionWindow::instance() {
    static PinNoteCaptionWindow s_inst;
    return s_inst;
}

PinNoteCaptionWindow::~PinNoteCaptionWindow() {
    shutdown();
}

PinNoteCaptionPlacement PinNoteCaptionWindow::computeCaptionPlacement(
    const RECT& pinScreenRect,
    const RECT& workArea,
    const RECT* floatingBarAvoidRect,
    int panelW,
    int panelH,
    float dpiScale) noexcept {
    const float s = (dpiScale > 0.0f) ? dpiScale : 1.0f;
    const int safeW = (std::max)(48, panelW);
    const int safeH = (std::max)(20, panelH);
    const int gap = (std::max)(4, static_cast<int>(std::lround(kCaptionGapDip * s)));
    const int edgePad = 6;

    const int waL = workArea.left + edgePad;
    const int waT = workArea.top + edgePad;
    const int waR = (std::max)(waL + safeW, static_cast<int>(workArea.right) - edgePad);
    const int waB = (std::max)(waT + safeH, static_cast<int>(workArea.bottom) - edgePad);

    const int pinCx = (pinScreenRect.left + pinScreenRect.right) / 2;
    const int x = std::clamp(pinCx - safeW / 2, waL, (std::max)(waL, waR - safeW));

    const bool hasAvoid = (floatingBarAvoidRect != nullptr &&
                           floatingBarAvoidRect->right > floatingBarAvoidRect->left &&
                           floatingBarAvoidRect->bottom > floatingBarAvoidRect->top);

    auto makeRc = [&](int top) noexcept -> RECT {
        return RECT{x, top, x + safeW, top + safeH};
    };
    auto inVertBounds = [&](const RECT& rc) noexcept -> bool {
        return rc.top >= waT && rc.bottom <= waB;
    };

    // 1. 首选贴图正下方紧贴外侧
    RECT below = makeRc(pinScreenRect.bottom + gap);
    if (hasAvoid && rectsOverlap(below, *floatingBarAvoidRect)) {
        // 若工具条被迫停靠下方，则顺移至工具条正下方
        RECT underBar = makeRc(floatingBarAvoidRect->bottom + gap);
        if (inVertBounds(underBar)) {
            return {underBar, true};
        }
    } else if (inVertBounds(below)) {
        return {below, true};
    }

    // 2. 贴图触底放不下时，自动翻转至贴图正上方
    RECT above = makeRc(pinScreenRect.top - safeH - gap);
    if (hasAvoid && rectsOverlap(above, *floatingBarAvoidRect)) {
        RECT overBar = makeRc(floatingBarAvoidRect->top - safeH - gap);
        if (inVertBounds(overBar)) {
            return {overBar, false};
        }
    } else if (inVertBounds(above)) {
        return {above, false};
    }

    // 3. 满屏贴图兜底：贴底边工作区内居中
    const int clampedY = std::clamp<int>(static_cast<int>(pinScreenRect.bottom) - safeH - gap, waT, (std::max)(waT, waB - safeH));
    return {makeRc(clampedY), true};
}

void PinNoteCaptionWindow::applyCaptureExclusion(HWND hwnd) noexcept {
    if (!hwnd || !IsWindow(hwnd)) return;
    if (!SetWindowDisplayAffinity(hwnd, kDisplayAffinityExcludeFromCapture)) {
        SetWindowDisplayAffinity(hwnd, WDA_NONE);
    }
}

bool PinNoteCaptionWindow::ensureSharedD2D(float dpiScale) {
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
    if (m_textFmt && std::abs(m_cachedFontScale - s) <= 0.005f && m_cachedLangId == curLangId) {
        return true;
    }

    m_textFmt.Reset();
    const wchar_t* uiFont = tools3000::core::resolveInstalledUiFontFamily(m_dwriteFactory.Get());
    const wchar_t* locale = tools3000::core::resolveInstalledUiLocaleNameW();
    const float fontPx = (std::max)(12.0f, 12.5f * s);
    if (FAILED(m_dwriteFactory->CreateTextFormat(
            uiFont, nullptr, DWRITE_FONT_WEIGHT_MEDIUM, DWRITE_FONT_STYLE_NORMAL,
            DWRITE_FONT_STRETCH_NORMAL, fontPx, locale, m_textFmt.GetAddressOf())) ||
        !m_textFmt) {
        return false;
    }
    m_textFmt->SetTextAlignment(DWRITE_TEXT_ALIGNMENT_LEADING);
    m_textFmt->SetParagraphAlignment(DWRITE_PARAGRAPH_ALIGNMENT_CENTER);
    m_textFmt->SetWordWrapping(DWRITE_WORD_WRAPPING_NO_WRAP);
    tools3000::core::applyUiReadingDirection(m_textFmt.Get());

    ComPtr<IDWriteInlineObject> ellipsis;
    if (SUCCEEDED(m_dwriteFactory->CreateEllipsisTrimmingSign(m_textFmt.Get(), ellipsis.GetAddressOf())) && ellipsis) {
        DWRITE_TRIMMING trimming{DWRITE_TRIMMING_GRANULARITY_CHARACTER, 0, 0};
        m_textFmt->SetTrimming(&trimming, ellipsis.Get());
    }
    m_cachedFontScale = s;
    m_cachedLangId = curLangId;
    return true;
}

bool PinNoteCaptionWindow::ensureEntryWindow(Entry& entry) {
    if (entry.hwnd && IsWindow(entry.hwnd)) {
        return true;
    }
    HINSTANCE hInst = GetModuleHandleW(nullptr);
    if (!s_classRegistered) {
        WNDCLASSEXW wc{};
        wc.cbSize = sizeof(wc);
        wc.style = CS_HREDRAW | CS_VREDRAW;
        wc.lpfnWndProc = wndProc;
        wc.hInstance = hInst;
        wc.hCursor = LoadCursorW(nullptr, IDC_HAND);
        wc.lpszClassName = kPinNoteCaptionClass;
        if (!RegisterClassExW(&wc)) {
            if (GetLastError() == ERROR_CLASS_ALREADY_EXISTS) {
                UnregisterClassW(kPinNoteCaptionClass, hInst);
                if (!RegisterClassExW(&wc) && GetLastError() != ERROR_CLASS_ALREADY_EXISTS) {
                    return false;
                }
            } else {
                return false;
            }
        }
        s_classRegistered = true;
    }

    entry.hwnd = CreateWindowExW(
        WS_EX_LAYERED | WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE,
        kPinNoteCaptionClass,
        L"",
        WS_POPUP,
        0, 0, 16, 16,
        nullptr, nullptr, hInst, this);
    if (!entry.hwnd) {
        return false;
    }
    SetWindowLongPtrW(entry.hwnd, GWLP_USERDATA, reinterpret_cast<LONG_PTR>(this));
    SetPropW(entry.hwnd, L"NonRudeHWND", reinterpret_cast<HANDLE>(TRUE));
    applyCaptureExclusion(entry.hwnd);
    m_hwndToOwner[entry.hwnd] = entry.ownerHwnd;
    return true;
}

void PinNoteCaptionWindow::renderEntry(Entry& entry, const RECT* floatingBarAvoidRect) {
    if (!entry.hwnd || !IsWindow(entry.hwnd) || entry.noteUtf8.empty()) return;
    if (!ensureSharedD2D(entry.dpiScale) || !m_dcTarget || !m_textFmt) return;

    const float s = entry.dpiScale;
    const std::wstring noteW = tools3000::core::WinUtils::utf8ToWstring(entry.noteUtf8);
    if (noteW.empty()) return;

    const int pinW = (std::max)(1, static_cast<int>(entry.pinScreenRect.right - entry.pinScreenRect.left));
    const float maxByPin = std::clamp(
        static_cast<float>(pinW),
        220.0f * s,
        kCaptionMaxWidthDip * s);
    const float padLeft = 10.0f * s;
    const float padRight = 11.0f * s;
    const float iconSz = 12.5f * s;
    const float iconGap = 6.0f * s;
    const float maxTextW = (std::max)(48.0f * s, maxByPin - padLeft - iconSz - iconGap - padRight);

    float measuredTextW = maxTextW;
    ComPtr<IDWriteTextLayout> layout;
    if (SUCCEEDED(m_dwriteFactory->CreateTextLayout(
            noteW.c_str(), static_cast<UINT32>(noteW.size()),
            m_textFmt.Get(), maxTextW, kCaptionHeightDip * s, layout.GetAddressOf())) &&
        layout) {
        DWRITE_TEXT_METRICS tm{};
        if (SUCCEEDED(layout->GetMetrics(&tm)) && tm.width > 0.0f) {
            measuredTextW = (std::min)(maxTextW, std::ceil((std::max)(tm.width, tm.widthIncludingTrailingWhitespace)));
        }
    }

    const int panelW = static_cast<int>(std::ceil(
        std::clamp(padLeft + iconSz + iconGap + measuredTextW + padRight,
                   kCaptionMinWidthDip * s,
                   maxByPin)));
    const int panelH = static_cast<int>(std::ceil(kCaptionHeightDip * s));
    const int shadowPad = (std::max)(8, static_cast<int>(std::ceil(kCaptionShadowPadDip * s)));

    HMONITOR mon = MonitorFromRect(&entry.pinScreenRect, MONITOR_DEFAULTTONEAREST);
    const RECT workArea = tools3000::core::dpi::workArea(mon);
    const auto placed = computeCaptionPlacement(
        entry.pinScreenRect, workArea, floatingBarAvoidRect, panelW, panelH, s);

    entry.panelScreenRect = placed.panelScreenRect;
    entry.shadowPadPx = shadowPad;
    const bool winWasVisible = (IsWindowVisible(entry.hwnd) != FALSE);
    const RECT prevWinScreenRect = entry.windowScreenRect;
    const int winW = panelW + shadowPad * 2;
    const int winH = panelH + shadowPad * 2;
    const int winX = placed.panelScreenRect.left - shadowPad;
    const int winY = placed.panelScreenRect.top - shadowPad;
    entry.windowScreenRect = RECT{winX, winY, winX + winW, winY + winH};

    BITMAPINFO bmi{};
    bmi.bmiHeader.biSize = sizeof(BITMAPINFOHEADER);
    bmi.bmiHeader.biWidth = winW;
    bmi.bmiHeader.biHeight = -winH;
    bmi.bmiHeader.biPlanes = 1;
    bmi.bmiHeader.biBitCount = 32;
    bmi.bmiHeader.biCompression = BI_RGB;

    HDC screenDc = GetDC(nullptr);
    HDC memDc = CreateCompatibleDC(screenDc);
    void* bits = nullptr;
    HBITMAP dib = CreateDIBSection(memDc, &bmi, DIB_RGB_COLORS, &bits, nullptr, 0);
    if (!memDc || !dib || !bits) {
        if (dib) DeleteObject(dib);
        if (memDc) DeleteDC(memDc);
        if (screenDc) ReleaseDC(nullptr, screenDc);
        return;
    }
    std::memset(bits, 0, static_cast<size_t>(winW) * static_cast<size_t>(winH) * 4u);
    HGDIOBJ oldBmp = SelectObject(memDc, dib);

    const RECT bindRc{0, 0, winW, winH};
    if (SUCCEEDED(m_dcTarget->BindDC(memDc, &bindRc))) {
        const auto pal = FloatingGlassBar::resolveThemePalette(entry.isDark);
        entry.surfaceMaterial = tools3000::core::ConfigManager::instance()
            .get<std::string>("/general/surfaceMaterial", "mica");
        const D2D1_RECT_F panelRc = D2D1::RectF(
            static_cast<float>(shadowPad),
            static_cast<float>(shadowPad),
            static_cast<float>(shadowPad + panelW),
            static_cast<float>(shadowPad + panelH));
        const float radius = static_cast<float>(panelH) * 0.5f;

        (void)entry.backdropCache.ensureForScreenRect(
            m_dcTarget.Get(),
            entry.panelScreenRect,
            winWasVisible,
            winWasVisible ? &prevWinScreenRect : nullptr);
        const auto backdropCtx = entry.backdropCache.makeContext(
            m_d2dFactory.Get(),
            D2D1::Point2F(panelRc.left, panelRc.top),
            D2D1::SizeF(static_cast<float>(panelW), static_cast<float>(panelH)));
        const FloatingGlassBar::ScopedGlassBackdrop backdropScope(
            backdropCtx.blurredBitmap ? &backdropCtx : nullptr);

        m_dcTarget->BeginDraw();
        m_dcTarget->Clear(D2D1::ColorF(0.0f, 0.0f, 0.0f, 0.0f));
        FloatingGlassBar::drawGlassPanel(m_dcTarget.Get(), panelRc, radius, pal.isDark, s * 0.65f);

        if (entry.hovered) {
            ComPtr<ID2D1SolidColorBrush> hovBrush;
            m_dcTarget->CreateSolidColorBrush(pal.hoverBg, hovBrush.GetAddressOf());
            if (hovBrush) {
                m_dcTarget->FillRoundedRectangle(D2D1::RoundedRect(panelRc, radius, radius), hovBrush.Get());
            }
        }

        ComPtr<ID2D1SolidColorBrush> iconBrush, textBrush;
        m_dcTarget->CreateSolidColorBrush(pal.accentText, iconBrush.GetAddressOf());
        m_dcTarget->CreateSolidColorBrush(pal.primaryText, textBrush.GetAddressOf());

        const float midY = (panelRc.top + panelRc.bottom) * 0.5f;
        const D2D1_RECT_F iconRc = D2D1::RectF(
            panelRc.left + padLeft,
            midY - iconSz * 0.5f,
            panelRc.left + padLeft + iconSz,
            midY + iconSz * 0.5f);
        if (iconBrush) {
            CaptureVectorIcons::renderIcon(
                m_dcTarget.Get(), m_d2dFactory.Get(),
                CaptureIconId::ToolPen, iconRc, iconBrush.Get(), s);
        }

        const D2D1_RECT_F textRc = D2D1::RectF(
            iconRc.right + iconGap,
            panelRc.top,
            panelRc.right - padRight,
            panelRc.bottom);
        if (textBrush) {
            m_dcTarget->DrawTextW(
                noteW.c_str(), static_cast<UINT32>(noteW.size()),
                m_textFmt.Get(), textRc, textBrush.Get(), D2D1_DRAW_TEXT_OPTIONS_CLIP);
        }
        (void)m_dcTarget->EndDraw();

        POINT ptDst{winX, winY};
        SIZE szWnd{winW, winH};
        POINT ptSrc{0, 0};
        BLENDFUNCTION blend{AC_SRC_OVER, 0, 255, AC_SRC_ALPHA};
        UpdateLayeredWindow(entry.hwnd, screenDc, &ptDst, &szWnd, memDc, &ptSrc, 0, &blend, ULW_ALPHA);

        const bool ownerTopmost = entry.ownerHwnd && IsWindow(entry.ownerHwnd) &&
            ((GetWindowLongPtrW(entry.ownerHwnd, GWL_EXSTYLE) & WS_EX_TOPMOST) != 0);
        const bool capTopmost = (GetWindowLongPtrW(entry.hwnd, GWL_EXSTYLE) & WS_EX_TOPMOST) != 0;
        if (ownerTopmost != capTopmost) {
            SetWindowPos(entry.hwnd, ownerTopmost ? HWND_TOPMOST : HWND_NOTOPMOST,
                         0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE);
        }
        SetWindowPos(
            entry.hwnd,
            resolveCaptionInsertAfter(entry.hwnd, entry.ownerHwnd),
            winX, winY, winW, winH,
            SWP_NOACTIVATE | SWP_SHOWWINDOW);
        entry.visible = true;
    }

    SelectObject(memDc, oldBmp);
    DeleteObject(dib);
    DeleteDC(memDc);
    if (screenDc) ReleaseDC(nullptr, screenDc);
}

void PinNoteCaptionWindow::showOrUpdate(const PinNoteCaptionRequest& req) {
    if (!req.ownerHwnd || !IsWindow(req.ownerHwnd) || req.noteUtf8.empty() ||
        PinNotePopup::instance().isOwnedBy(req.ownerHwnd)) {
        hideIfOwnedBy(req.ownerHwnd);
        return;
    }

    auto& entry = m_entries[req.ownerHwnd];
    entry.ownerHwnd = req.ownerHwnd;
    if (!ensureEntryWindow(entry)) {
        return;
    }

    const float clampedScale = std::clamp(req.dpiScale > 0.0f ? req.dpiScale : 1.0f,
                                          tools3000::core::dpi::MinUserUiScale,
                                          tools3000::core::dpi::MaxEffectiveUiScale);
    const bool sameRect =
        entry.pinScreenRect.left == req.pinScreenRect.left &&
        entry.pinScreenRect.top == req.pinScreenRect.top &&
        entry.pinScreenRect.right == req.pinScreenRect.right &&
        entry.pinScreenRect.bottom == req.pinScreenRect.bottom;
    const std::string curMaterial = tools3000::core::ConfigManager::instance()
        .get<std::string>("/general/surfaceMaterial", "mica");
    const bool sameVisual =
        entry.visible &&
        sameRect &&
        entry.noteUtf8 == req.noteUtf8 &&
        entry.isDark == req.isDarkTheme &&
        entry.surfaceMaterial == curMaterial &&
        std::abs(entry.dpiScale - clampedScale) <= 0.005f;

    entry.onClickEdit = req.onClickEdit;
    if (sameVisual && !req.hasFloatingBarAvoid) {
        return;
    }

    entry.pinScreenRect = req.pinScreenRect;
    entry.noteUtf8 = req.noteUtf8;
    entry.dpiScale = clampedScale;
    entry.isDark = req.isDarkTheme;
    renderEntry(entry, req.hasFloatingBarAvoid ? &req.floatingBarScreenRect : nullptr);
}

void PinNoteCaptionWindow::syncOwnerPosition(HWND ownerHwnd, const RECT& pinScreenRect) {
    auto it = m_entries.find(ownerHwnd);
    if (it == m_entries.end()) return;
    auto& entry = it->second;
    if (!entry.visible || !entry.hwnd || !IsWindow(entry.hwnd)) return;

    const int oldW = entry.pinScreenRect.right - entry.pinScreenRect.left;
    const int newW = pinScreenRect.right - pinScreenRect.left;
    entry.pinScreenRect = pinScreenRect;
    if (oldW != newW) {
        renderEntry(entry, nullptr);
        return;
    }

    const int panelW = entry.panelScreenRect.right - entry.panelScreenRect.left;
    const int panelH = entry.panelScreenRect.bottom - entry.panelScreenRect.top;
    if (panelW <= 0 || panelH <= 0) return;

    HMONITOR mon = MonitorFromRect(&pinScreenRect, MONITOR_DEFAULTTONEAREST);
    const RECT workArea = tools3000::core::dpi::workArea(mon);
    const auto placed = computeCaptionPlacement(pinScreenRect, workArea, nullptr, panelW, panelH, entry.dpiScale);
    entry.panelScreenRect = placed.panelScreenRect;
    const int winX = placed.panelScreenRect.left - entry.shadowPadPx;
    const int winY = placed.panelScreenRect.top - entry.shadowPadPx;
    const int winW = entry.windowScreenRect.right - entry.windowScreenRect.left;
    const int winH = entry.windowScreenRect.bottom - entry.windowScreenRect.top;
    entry.windowScreenRect = RECT{winX, winY, winX + winW, winY + winH};

    SetWindowPos(
        entry.hwnd,
        resolveCaptionInsertAfter(entry.hwnd, ownerHwnd),
        winX, winY, 0, 0,
        SWP_NOSIZE | SWP_NOACTIVATE | SWP_SHOWWINDOW);
}

void PinNoteCaptionWindow::hideIfOwnedBy(HWND ownerHwnd) noexcept {
    auto it = m_entries.find(ownerHwnd);
    if (it == m_entries.end()) return;
    auto& entry = it->second;
    entry.visible = false;
    entry.hovered = false;
    entry.trackingMouse = false;
    entry.backdropCache.reset();
    if (entry.hwnd && IsWindow(entry.hwnd)) {
        ShowWindow(entry.hwnd, SW_HIDE);
    }
}

void PinNoteCaptionWindow::removeOwner(HWND ownerHwnd) noexcept {
    auto it = m_entries.find(ownerHwnd);
    if (it == m_entries.end()) return;
    it->second.backdropCache.reset();
    if (it->second.hwnd) {
        m_hwndToOwner.erase(it->second.hwnd);
        if (IsWindow(it->second.hwnd)) {
            DestroyWindow(it->second.hwnd);
        }
    }
    m_entries.erase(it);
}

void PinNoteCaptionWindow::hideAll() noexcept {
    for (auto& [owner, entry] : m_entries) {
        entry.visible = false;
        entry.hovered = false;
        entry.trackingMouse = false;
        entry.backdropCache.reset();
        if (entry.hwnd && IsWindow(entry.hwnd)) {
            ShowWindow(entry.hwnd, SW_HIDE);
        }
    }
}

void PinNoteCaptionWindow::shutdown() noexcept {
    for (auto& [owner, entry] : m_entries) {
        entry.backdropCache.reset();
        if (entry.hwnd && IsWindow(entry.hwnd)) {
            DestroyWindow(entry.hwnd);
        }
    }
    m_entries.clear();
    m_hwndToOwner.clear();
    m_textFmt.Reset();
    m_dcTarget.Reset();
    m_dwriteFactory.Reset();
    m_d2dFactory.Reset();
    m_cachedFontScale = 0.0f;
    m_cachedLangId = -1;
    if (s_classRegistered) {
        UnregisterClassW(kPinNoteCaptionClass, GetModuleHandleW(nullptr));
        s_classRegistered = false;
    }
}

bool PinNoteCaptionWindow::isVisibleFor(HWND ownerHwnd) const noexcept {
    auto it = m_entries.find(ownerHwnd);
    return it != m_entries.end() && it->second.visible &&
           it->second.hwnd && IsWindow(it->second.hwnd) && IsWindowVisible(it->second.hwnd);
}

RECT PinNoteCaptionWindow::panelScreenRectFor(HWND ownerHwnd) const noexcept {
    auto it = m_entries.find(ownerHwnd);
    if (it == m_entries.end() || !it->second.visible) {
        return RECT{0, 0, 0, 0};
    }
    return it->second.panelScreenRect;
}

LRESULT CALLBACK PinNoteCaptionWindow::wndProc(HWND hwnd, UINT msg, WPARAM wParam, LPARAM lParam) {
    auto* self = reinterpret_cast<PinNoteCaptionWindow*>(GetWindowLongPtrW(hwnd, GWLP_USERDATA));
    if (msg == WM_NCCREATE) {
        auto* cs = reinterpret_cast<CREATESTRUCTW*>(lParam);
        self = static_cast<PinNoteCaptionWindow*>(cs->lpCreateParams);
        SetWindowLongPtrW(hwnd, GWLP_USERDATA, reinterpret_cast<LONG_PTR>(self));
        return TRUE;
    }
    if (!self) {
        return DefWindowProcW(hwnd, msg, wParam, lParam);
    }

    auto findEntry = [&]() -> Entry* {
        auto itOwner = self->m_hwndToOwner.find(hwnd);
        if (itOwner == self->m_hwndToOwner.end()) return nullptr;
        auto itEntry = self->m_entries.find(itOwner->second);
        return (itEntry != self->m_entries.end()) ? &itEntry->second : nullptr;
    };

    switch (msg) {
        case WM_MOUSEACTIVATE:
            return MA_NOACTIVATE;

        case WM_MOUSEMOVE: {
            if (Entry* entry = findEntry()) {
                if (!entry->trackingMouse) {
                    TRACKMOUSEEVENT tme{sizeof(tme), TME_LEAVE, hwnd, 0};
                    TrackMouseEvent(&tme);
                    entry->trackingMouse = true;
                }
                if (!entry->hovered) {
                    entry->hovered = true;
                    self->renderEntry(*entry, nullptr);
                }
            }
            return 0;
        }

        case WM_MOUSELEAVE: {
            if (Entry* entry = findEntry()) {
                entry->trackingMouse = false;
                if (entry->hovered) {
                    entry->hovered = false;
                    self->renderEntry(*entry, nullptr);
                }
            }
            return 0;
        }

        case WM_LBUTTONUP: {
            if (Entry* entry = findEntry()) {
                auto cb = entry->onClickEdit;
                if (cb) cb();
            }
            return 0;
        }

        default:
            break;
    }
    return DefWindowProcW(hwnd, msg, wParam, lParam);
}

} // namespace tools3000::capture

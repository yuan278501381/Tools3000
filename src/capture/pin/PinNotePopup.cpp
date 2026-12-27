#include "capture/pin/PinNotePopup.h"
#include "core/utils/SharedGpuContext.h"
#include "capture/core/CaptureVectorIcons.h"
#include "capture/core/FloatingGlassBar.h"
#include "capture/pin/PinFileNamingPolicy.h"
#include "core/i18n/UiI18n.h"
#include "core/utils/DpiUtils.h"
#include "core/utils/DWriteFontUtils.h"
#include "core/utils/ThemeUtils.h"
#include "core/utils/WinUtils.h"

#include <dwmapi.h>
#include <windowsx.h>
#include <algorithm>
#include <cmath>

using Microsoft::WRL::ComPtr;

namespace tools3000::capture {

namespace {
constexpr const wchar_t* kPinNotePopupClass = L"Tools3000_PinNotePopup";
constexpr int kEditCtrlId = 4101;
constexpr int kPopupLogicalW = 408;
constexpr int kPopupLogicalH = 112;
constexpr int kPopupGapDip = 10;
constexpr float kPopupPadDip = 14.0f;
constexpr float kHeaderHeightDip = 22.0f;
constexpr float kInputHeightDip = 38.0f;
constexpr float kConfirmBtnSizeDip = 38.0f;
constexpr float kClearBtnSizeDip = 22.0f;
constexpr float kCornerRadiusDip = 12.0f;

bool pointInRectF(POINT pt, const D2D1_RECT_F& rc) noexcept {
    const float x = static_cast<float>(pt.x);
    const float y = static_cast<float>(pt.y);
    return x >= rc.left && x <= rc.right && y >= rc.top && y <= rc.bottom;
}

float measureTextWidth(IDWriteFactory* dw, IDWriteTextFormat* fmt, const std::wstring& text, float maxW) {
    if (!dw || !fmt || text.empty()) return 0.0f;
    ComPtr<IDWriteTextLayout> layout;
    if (FAILED(dw->CreateTextLayout(
            text.c_str(), static_cast<UINT32>(text.size()), fmt, maxW, 64.0f, layout.GetAddressOf())) ||
        !layout) {
        return 0.0f;
    }
    DWRITE_TEXT_METRICS tm{};
    if (FAILED(layout->GetMetrics(&tm))) return 0.0f;
    return std::ceil((std::max)(tm.width, tm.widthIncludingTrailingWhitespace));
}
} // namespace

RECT PinNotePopup::computeSmartPlacement(const RECT& anchorRect,
                                         const RECT& workArea,
                                         const RECT* avoidRect,
                                         int popW,
                                         int popH,
                                         int gap) noexcept {
    const int safeW = (std::max)(120, popW);
    const int safeH = (std::max)(48, popH);
    const int safeGap = (std::max)(4, gap);
    const int edgePad = 8;

    const int waL = workArea.left + edgePad;
    const int waT = workArea.top + edgePad;
    const int waR = (std::max)(waL + safeW, static_cast<int>(workArea.right) - edgePad);
    const int waB = (std::max)(waT + safeH, static_cast<int>(workArea.bottom) - edgePad);

    auto clampX = [&](int rawX) noexcept {
        return std::clamp(rawX, waL, (std::max)(waL, waR - safeW));
    };
    auto clampY = [&](int rawY) noexcept {
        return std::clamp(rawY, waT, (std::max)(waT, waB - safeH));
    };
    auto makeRect = [&](int x, int y) noexcept -> RECT {
        return RECT{x, y, x + safeW, y + safeH};
    };
    auto fitsInWorkArea = [&](const RECT& r) noexcept {
        return r.left >= waL && r.top >= waT && r.right <= waR && r.bottom <= waB;
    };
    auto overlaps = [](const RECT& a, const RECT& b) noexcept {
        return a.left < b.right && a.right > b.left && a.top < b.bottom && a.bottom > b.top;
    };
    const bool hasAvoid = (avoidRect != nullptr && avoidRect->right > avoidRect->left &&
                           avoidRect->bottom > avoidRect->top);

    const int anchorCx = (anchorRect.left + anchorRect.right) / 2;
    const int centeredX = clampX(anchorCx - safeW / 2);

    // 5 级智能避让候选：正上方 -> 正下方 -> 右外侧 -> 左外侧 -> 满屏贴图才贴顶内嵌
    const RECT candidates[5] = {
        makeRect(centeredX, anchorRect.top - safeH - safeGap),
        makeRect(centeredX, anchorRect.bottom + safeGap),
        makeRect(anchorRect.right + safeGap, clampY(anchorRect.top)),
        makeRect(anchorRect.left - safeW - safeGap, clampY(anchorRect.top)),
        makeRect(centeredX, clampY(anchorRect.top + safeGap)),
    };

    // 第 1 轮：同时满足落在工作区内 + 0 像素遮挡贴图 + 0 像素碰撞障碍物（如浮条/顶栏）
    for (int i = 0; i < 4; ++i) {
        const RECT& c = candidates[i];
        if (!fitsInWorkArea(c)) continue;
        if (overlaps(c, anchorRect)) continue;
        if (hasAvoid && overlaps(c, *avoidRect)) continue;
        return c;
    }

    // 第 2 轮：若存在障碍物但能无遮挡地放在任意一侧（避开贴图本体）
    for (int i = 0; i < 4; ++i) {
        const RECT& c = candidates[i];
        if (!fitsInWorkArea(c)) continue;
        if (overlaps(c, anchorRect)) continue;
        return c;
    }

    // 第 3 轮：贴图几乎铺满整个屏幕时的兜底（尽量避开障碍矩形）
    RECT fallback = candidates[4];
    if (hasAvoid && overlaps(fallback, *avoidRect)) {
        const RECT belowAvoid = makeRect(centeredX, clampY(avoidRect->bottom + safeGap));
        if (!overlaps(belowAvoid, *avoidRect)) {
            return belowAvoid;
        }
        const RECT aboveAvoid = makeRect(centeredX, clampY(avoidRect->top - safeH - safeGap));
        if (!overlaps(aboveAvoid, *avoidRect)) {
            return aboveAvoid;
        }
    }
    return fallback;
}

bool PinNotePopup::s_classRegistered = false;

PinNotePopup& PinNotePopup::instance() {
    static PinNotePopup s_inst;
    return s_inst;
}

PinNotePopup::~PinNotePopup() {
    shutdown();
}

bool PinNotePopup::isOpen() const noexcept {
    return m_hwnd != nullptr && IsWindow(m_hwnd) && IsWindowVisible(m_hwnd);
}

bool PinNotePopup::isOwnedBy(HWND ownerPinHwnd) const noexcept {
    return isOpen() && ownerPinHwnd != nullptr && m_ownerPinHwnd == ownerPinHwnd;
}

void PinNotePopup::applyThemeResources(float dpiScale) {
    if (m_font) { DeleteObject(m_font); m_font = nullptr; }
    if (m_editBgBrush) { DeleteObject(m_editBgBrush); m_editBgBrush = nullptr; }

    m_isDark = FloatingGlassBar::isEffectiveDarkMode();
    m_editBgColor = m_isDark ? RGB(20, 23, 32) : RGB(255, 255, 255);
    m_editTextColor = m_isDark ? RGB(241, 245, 252) : RGB(24, 30, 42);
    m_editBgBrush = CreateSolidBrush(m_editBgColor);

    const int bodyH = -(std::max)(13, static_cast<int>(std::lround(14.0f * dpiScale)));
    m_font = CreateFontW(bodyH, 0, 0, 0, FW_MEDIUM, FALSE, FALSE, FALSE,
                         DEFAULT_CHARSET, OUT_DEFAULT_PRECIS, CLIP_DEFAULT_PRECIS,
                         CLEARTYPE_QUALITY, DEFAULT_PITCH | FF_SWISS, L"Microsoft YaHei UI");
}

bool PinNotePopup::ensureD2DResources() {
    if (!m_hwnd || !IsWindow(m_hwnd)) return false;
    if (!m_d2dFactory) {
        if (FAILED(tools3000::core::gpu::acquireSharedD2DFactory(m_d2dFactory.GetAddressOf()))) {
            return false;
        }
    }
    if (!m_dwriteFactory) {
        if (FAILED(DWriteCreateFactory(
                DWRITE_FACTORY_TYPE_SHARED, __uuidof(IDWriteFactory),
                reinterpret_cast<IUnknown**>(m_dwriteFactory.GetAddressOf())))) {
            return false;
        }
    }
    RECT rc{};
    GetClientRect(m_hwnd, &rc);
    const UINT32 w = static_cast<UINT32>((std::max)(1L, rc.right - rc.left));
    const UINT32 h = static_cast<UINT32>((std::max)(1L, rc.bottom - rc.top));
    if (!m_renderTarget) {
        const auto rtProps = D2D1::RenderTargetProperties(
            D2D1_RENDER_TARGET_TYPE_DEFAULT,
            D2D1::PixelFormat(DXGI_FORMAT_B8G8R8A8_UNORM, D2D1_ALPHA_MODE_PREMULTIPLIED));
        const auto hwndProps = D2D1::HwndRenderTargetProperties(
            m_hwnd, D2D1::SizeU(w, h), D2D1_PRESENT_OPTIONS_IMMEDIATELY);
        if (FAILED(m_d2dFactory->CreateHwndRenderTarget(rtProps, hwndProps, m_renderTarget.GetAddressOf()))) {
            const auto swProps = D2D1::RenderTargetProperties(
                D2D1_RENDER_TARGET_TYPE_SOFTWARE,
                D2D1::PixelFormat(DXGI_FORMAT_B8G8R8A8_UNORM, D2D1_ALPHA_MODE_PREMULTIPLIED));
            if (FAILED(m_d2dFactory->CreateHwndRenderTarget(swProps, hwndProps, m_renderTarget.GetAddressOf()))) {
                return false;
            }
        }
        m_renderTarget->SetDpi(96.0f, 96.0f);
        m_renderTarget->SetTextAntialiasMode(D2D1_TEXT_ANTIALIAS_MODE_CLEARTYPE);
    } else {
        const auto cur = m_renderTarget->GetPixelSize();
        if (cur.width != w || cur.height != h) {
            m_renderTarget->Resize(D2D1::SizeU(w, h));
        }
    }

    const float s = m_dpiScale;
    const wchar_t* uiFont = tools3000::core::resolveInstalledUiFontFamily(m_dwriteFactory.Get());
    const wchar_t* locale = tools3000::core::resolveInstalledUiLocaleNameW();

    m_titleFmt.Reset();
    m_hintFmt.Reset();
    m_keycapFmt.Reset();

    const float titlePx = (std::max)(12.5f, 13.5f * s);
    const float hintPx = (std::max)(12.0f, 12.0f * s);
    const float keycapPx = (std::max)(12.0f, 12.0f * s);

    if (SUCCEEDED(m_dwriteFactory->CreateTextFormat(
            uiFont, nullptr, DWRITE_FONT_WEIGHT_SEMI_BOLD, DWRITE_FONT_STYLE_NORMAL,
            DWRITE_FONT_STRETCH_NORMAL, titlePx, locale, m_titleFmt.GetAddressOf())) && m_titleFmt) {
        m_titleFmt->SetTextAlignment(DWRITE_TEXT_ALIGNMENT_LEADING);
        m_titleFmt->SetParagraphAlignment(DWRITE_PARAGRAPH_ALIGNMENT_CENTER);
        m_titleFmt->SetWordWrapping(DWRITE_WORD_WRAPPING_NO_WRAP);
        tools3000::core::applyUiReadingDirection(m_titleFmt.Get());
    }
    if (SUCCEEDED(m_dwriteFactory->CreateTextFormat(
            uiFont, nullptr, DWRITE_FONT_WEIGHT_MEDIUM, DWRITE_FONT_STYLE_NORMAL,
            DWRITE_FONT_STRETCH_NORMAL, hintPx, locale, m_hintFmt.GetAddressOf())) && m_hintFmt) {
        m_hintFmt->SetTextAlignment(DWRITE_TEXT_ALIGNMENT_LEADING);
        m_hintFmt->SetParagraphAlignment(DWRITE_PARAGRAPH_ALIGNMENT_CENTER);
        m_hintFmt->SetWordWrapping(DWRITE_WORD_WRAPPING_NO_WRAP);
        tools3000::core::applyUiReadingDirection(m_hintFmt.Get());
    }
    if (SUCCEEDED(m_dwriteFactory->CreateTextFormat(
            uiFont, nullptr, DWRITE_FONT_WEIGHT_MEDIUM, DWRITE_FONT_STYLE_NORMAL,
            DWRITE_FONT_STRETCH_NORMAL, keycapPx, locale, m_keycapFmt.GetAddressOf())) && m_keycapFmt) {
        m_keycapFmt->SetTextAlignment(DWRITE_TEXT_ALIGNMENT_CENTER);
        m_keycapFmt->SetParagraphAlignment(DWRITE_PARAGRAPH_ALIGNMENT_CENTER);
        m_keycapFmt->SetWordWrapping(DWRITE_WORD_WRAPPING_NO_WRAP);
    }
    return true;
}

void PinNotePopup::releaseD2DResources() noexcept {
    m_titleFmt.Reset();
    m_hintFmt.Reset();
    m_keycapFmt.Reset();
    m_renderTarget.Reset();
}

void PinNotePopup::computeLayout(int popW, int popH) {
    const float s = m_dpiScale;
    const float pad = kPopupPadDip * s;
    const float headerH = kHeaderHeightDip * s;
    const float inputH = kInputHeightDip * s;
    const float confirmW = kConfirmBtnSizeDip * s;
    const float gap = 8.0f * s;
    const float W = static_cast<float>(popW);
    const float H = static_cast<float>(popH);

    const float iconSz = 16.0f * s;
    const float headerTop = 12.0f * s;
    m_headerIconRect = D2D1::RectF(
        pad,
        headerTop + (headerH - iconSz) * 0.5f,
        pad + iconSz,
        headerTop + (headerH + iconSz) * 0.5f);
    m_titleRect = D2D1::RectF(
        m_headerIconRect.right + 6.0f * s,
        headerTop,
        W - pad - 150.0f * s,
        headerTop + headerH);

    const float inputTop = headerTop + headerH + 8.0f * s;
    m_confirmBtnRect = D2D1::RectF(
        W - pad - confirmW,
        inputTop,
        W - pad,
        inputTop + inputH);
    m_inputBoxRect = D2D1::RectF(
        pad,
        inputTop,
        m_confirmBtnRect.left - gap,
        inputTop + inputH);

    const float clearSz = kClearBtnSizeDip * s;
    const float clearRight = m_inputBoxRect.right - 7.0f * s;
    const float clearTop = inputTop + (inputH - clearSz) * 0.5f;
    m_clearBtnRect = D2D1::RectF(clearRight - clearSz, clearTop, clearRight, clearTop + clearSz);

    const float footerTop = inputTop + inputH + 7.0f * s;
    m_footerRect = D2D1::RectF(pad, footerTop, W - pad, (std::max)(footerTop + 16.0f * s, H - 8.0f * s));
}

void PinNotePopup::updateEditGeometry() noexcept {
    if (!m_editHwnd || !IsWindow(m_editHwnd)) return;
    const float s = m_dpiScale;
    int textLineH = static_cast<int>(std::lround(18.0f * s));
    if (HDC hdc = GetDC(m_editHwnd)) {
        HGDIOBJ oldF = m_font ? SelectObject(hdc, m_font) : nullptr;
        TEXTMETRICW tm{};
        if (GetTextMetricsW(hdc, &tm) && tm.tmHeight > 0) {
            textLineH = tm.tmHeight + 2;
        }
        if (oldF) SelectObject(hdc, oldF);
        ReleaseDC(m_editHwnd, hdc);
    }

    const int boxL = static_cast<int>(std::lround(m_inputBoxRect.left));
    const int boxT = static_cast<int>(std::lround(m_inputBoxRect.top));
    const int boxR = static_cast<int>(std::lround(m_inputBoxRect.right));
    const int boxB = static_cast<int>(std::lround(m_inputBoxRect.bottom));
    const int padL = static_cast<int>(std::lround(12.0f * s));
    const int padR = static_cast<int>(std::lround((kClearBtnSizeDip + 12.0f) * s));
    const int editW = (std::max)(64, (boxR - boxL) - padL - padR);
    const int editH = (std::min)((std::max)(16, textLineH), (std::max)(16, boxB - boxT - 6));
    const int editX = boxL + padL;
    const int editY = boxT + ((boxB - boxT) - editH) / 2;

    SetWindowPos(m_editHwnd, nullptr, editX, editY, editW, editH, SWP_NOZORDER | SWP_NOACTIVATE);
}

bool PinNotePopup::hasEditText() const noexcept {
    return m_editHwnd && IsWindow(m_editHwnd) && GetWindowTextLengthW(m_editHwnd) > 0;
}

PinNotePopup::HitTarget PinNotePopup::hitTest(POINT pt) const noexcept {
    if (pointInRectF(pt, m_confirmBtnRect)) return HitTarget::ConfirmBtn;
    if (hasEditText() && pointInRectF(pt, m_clearBtnRect)) return HitTarget::ClearBtn;
    if (pointInRectF(pt, m_inputBoxRect)) return HitTarget::InputBox;
    return HitTarget::None;
}

void PinNotePopup::render() {
    if (!m_hwnd || !IsWindow(m_hwnd)) return;
    if (!ensureD2DResources() || !m_renderTarget) return;

    const auto sz = m_renderTarget->GetSize();
    const float s = m_dpiScale;
    const auto pal = FloatingGlassBar::resolveThemePalette(m_isDark);

    m_renderTarget->BeginDraw();

    // 1. 同源微晶玻璃主底板（Porcelain Frost / Obsidian Frost 垂直渐变 + 顶部 1px 高光 + 细腻边界）
    FloatingGlassBar::drawOpaqueGlassSurface(
        m_renderTarget.Get(),
        D2D1::RectF(0.0f, 0.0f, sz.width, sz.height),
        kCornerRadiusDip * s,
        pal.isDark);

    ComPtr<ID2D1SolidColorBrush> primaryBrush, secondaryBrush, mutedBrush, accentBrush, onAccentBrush;
    ComPtr<ID2D1SolidColorBrush> inputBgBrush, inputBorderBrush, inputGlowBrush, keycapBgBrush, keycapBorderBrush;
    m_renderTarget->CreateSolidColorBrush(pal.primaryText, primaryBrush.GetAddressOf());
    m_renderTarget->CreateSolidColorBrush(pal.secondaryText, secondaryBrush.GetAddressOf());
    m_renderTarget->CreateSolidColorBrush(pal.mutedText, mutedBrush.GetAddressOf());
    m_renderTarget->CreateSolidColorBrush(pal.accent, accentBrush.GetAddressOf());
    m_renderTarget->CreateSolidColorBrush(pal.onAccent, onAccentBrush.GetAddressOf());

    const D2D1_COLOR_F slotBg = pal.isDark
        ? D2D1::ColorF(20.0f / 255.0f, 23.0f / 255.0f, 32.0f / 255.0f, 1.0f)
        : D2D1::ColorF(1.0f, 1.0f, 1.0f, 1.0f);
    const D2D1_COLOR_F slotGlow = D2D1::ColorF(pal.accent.r, pal.accent.g, pal.accent.b, pal.isDark ? 0.24f : 0.16f);
    const D2D1_COLOR_F slotBorder = D2D1::ColorF(pal.accent.r, pal.accent.g, pal.accent.b, pal.isDark ? 0.78f : 0.72f);
    m_renderTarget->CreateSolidColorBrush(slotBg, inputBgBrush.GetAddressOf());
    m_renderTarget->CreateSolidColorBrush(slotBorder, inputBorderBrush.GetAddressOf());
    m_renderTarget->CreateSolidColorBrush(slotGlow, inputGlowBrush.GetAddressOf());
    m_renderTarget->CreateSolidColorBrush(pal.chipBg, keycapBgBrush.GetAddressOf());
    m_renderTarget->CreateSolidColorBrush(pal.chipBorder, keycapBorderBrush.GetAddressOf());

    // 2. 顶栏：左侧矢量图标 + 标题，右侧精致微晶实体键帽 [Enter] / [Esc]
    if (accentBrush) {
        CaptureVectorIcons::renderIcon(
            m_renderTarget.Get(), m_d2dFactory.Get(),
            CaptureIconId::ToolPen, m_headerIconRect, accentBrush.Get(), s);
    }
    if (m_titleFmt && primaryBrush) {
        const wchar_t* title = tools3000::core::trWCstrFor(m_isChinese, L"贴图备注", L"Pin Note");
        m_renderTarget->DrawTextW(
            title, static_cast<UINT32>(wcslen(title)),
            m_titleFmt.Get(), m_titleRect, primaryBrush.Get(), D2D1_DRAW_TEXT_OPTIONS_CLIP);
    }

    // 右侧微晶实体键帽胶囊（Esc 取消 · Enter 保存，从右向左紧密排布）
    if (m_keycapFmt && m_hintFmt && mutedBrush && secondaryBrush) {
        const float pad = kPopupPadDip * s;
        const float headerMidY = (m_titleRect.top + m_titleRect.bottom) * 0.5f;
        const float capH = 19.0f * s;
        const float capTop = headerMidY - capH * 0.5f;
        const float capPadX = 6.0f * s;
        float cursorR = sz.width - pad;

        auto drawKeyPair = [&](const std::wstring& keyText, const std::wstring& actionText) {
            const float actW = measureTextWidth(m_dwriteFactory.Get(), m_hintFmt.Get(), actionText, 120.0f * s);
            const D2D1_RECT_F actRc = D2D1::RectF(cursorR - actW, capTop, cursorR, capTop + capH);
            m_renderTarget->DrawTextW(
                actionText.c_str(), static_cast<UINT32>(actionText.size()),
                m_hintFmt.Get(), actRc, mutedBrush.Get());
            cursorR = actRc.left - 4.0f * s;

            const float keyW = measureTextWidth(m_dwriteFactory.Get(), m_keycapFmt.Get(), keyText, 80.0f * s) + capPadX * 2.0f;
            const D2D1_RECT_F capRc = D2D1::RectF(cursorR - keyW, capTop, cursorR, capTop + capH);
            const auto rr = D2D1::RoundedRect(capRc, 4.5f * s, 4.5f * s);
            if (keycapBgBrush) m_renderTarget->FillRoundedRectangle(rr, keycapBgBrush.Get());
            if (keycapBorderBrush) m_renderTarget->DrawRoundedRectangle(rr, keycapBorderBrush.Get(), 0.85f * s);
            m_renderTarget->DrawTextW(
                keyText.c_str(), static_cast<UINT32>(keyText.size()),
                m_keycapFmt.Get(), capRc, secondaryBrush.Get());
            cursorR = capRc.left - 10.0f * s;
        };

        drawKeyPair(L"Esc", tools3000::core::trWCstrFor(m_isChinese, L"取消", L"Cancel"));
        drawKeyPair(L"Enter", tools3000::core::trWCstrFor(m_isChinese, L"保存", L"Save"));
    }

    // 3. 现代圆角凹槽输入框（双环柔和主题色光晕 + 无尖角 + 内部无边框 EDIT 完美融合）
    const float inputR = 9.0f * s;
    if (inputGlowBrush) {
        const float glowOut = 2.2f * s;
        const D2D1_RECT_F glowRc = D2D1::RectF(
            m_inputBoxRect.left - glowOut, m_inputBoxRect.top - glowOut,
            m_inputBoxRect.right + glowOut, m_inputBoxRect.bottom + glowOut);
        m_renderTarget->FillRoundedRectangle(
            D2D1::RoundedRect(glowRc, inputR + glowOut * 0.7f, inputR + glowOut * 0.7f),
            inputGlowBrush.Get());
    }
    const auto inputRR = D2D1::RoundedRect(m_inputBoxRect, inputR, inputR);
    if (inputBgBrush) m_renderTarget->FillRoundedRectangle(inputRR, inputBgBrush.Get());
    if (inputBorderBrush) m_renderTarget->DrawRoundedRectangle(inputRR, inputBorderBrush.Get(), 1.25f * s);

    // 输入槽内右侧「一键清空」微按钮（仅在有文字时浮现）
    if (hasEditText()) {
        const bool clearHov = (m_hoveredTarget == HitTarget::ClearBtn);
        const bool clearPrs = (m_pressedTarget == HitTarget::ClearBtn);
        if (clearHov || clearPrs) {
            ComPtr<ID2D1SolidColorBrush> clearBg;
            m_renderTarget->CreateSolidColorBrush(clearPrs ? pal.pressBg : pal.hoverBg, clearBg.GetAddressOf());
            if (clearBg) {
                const float r = (m_clearBtnRect.right - m_clearBtnRect.left) * 0.5f;
                m_renderTarget->FillRoundedRectangle(D2D1::RoundedRect(m_clearBtnRect, r, r), clearBg.Get());
            }
        }
        ID2D1Brush* clearIconBr = (clearHov && primaryBrush) ? primaryBrush.Get() : mutedBrush.Get();
        if (clearIconBr) {
            const float inset = 4.5f * s;
            const D2D1_RECT_F iconRc = D2D1::RectF(
                m_clearBtnRect.left + inset, m_clearBtnRect.top + inset,
                m_clearBtnRect.right - inset, m_clearBtnRect.bottom - inset);
            CaptureVectorIcons::renderIcon(
                m_renderTarget.Get(), m_d2dFactory.Get(),
                CaptureIconId::ActionCancel, iconRc, clearIconBr, s);
        }
    }

    // 4. 右侧品牌主色微晶「确认保存」圆角胶囊按钮
    FloatingGlassBar::drawButtonPill(
        m_renderTarget.Get(),
        m_confirmBtnRect,
        9.0f * s,
        m_hoveredTarget == HitTarget::ConfirmBtn,
        false,
        false,
        true,
        pal.isDark,
        m_pressedTarget == HitTarget::ConfirmBtn);
    if (onAccentBrush) {
        const float inset = 9.0f * s;
        const D2D1_RECT_F checkRc = D2D1::RectF(
            m_confirmBtnRect.left + inset, m_confirmBtnRect.top + inset,
            m_confirmBtnRect.right - inset, m_confirmBtnRect.bottom - inset);
        CaptureVectorIcons::renderIcon(
            m_renderTarget.Get(), m_d2dFactory.Get(),
            CaptureIconId::ActionConfirm, checkRc, onAccentBrush.Get(), s);
    }

    // 5. 底部轻量提示行（>= 12px Medium）
    if (m_hintFmt && mutedBrush) {
        const wchar_t* foot = tools3000::core::trWCstrFor(
            m_isChinese,
            L"另存为与拖出文件将自动采用此备注命名",
            L"Used automatically as export and drag filename");
        m_renderTarget->DrawTextW(
            foot, static_cast<UINT32>(wcslen(foot)),
            m_hintFmt.Get(), m_footerRect, mutedBrush.Get(), D2D1_DRAW_TEXT_OPTIONS_CLIP);
    }

    const HRESULT hr = m_renderTarget->EndDraw();
    if (hr == D2DERR_RECREATE_TARGET) {
        releaseD2DResources();
    }
}

void PinNotePopup::show(HWND ownerPinHwnd,
                        const RECT& anchorRect,
                        const std::string& initialNoteUtf8,
                        std::function<void(const std::string&)> onCommit) {
    if (m_hwnd && IsWindow(m_hwnd)) {
        close(false);
    }

    HINSTANCE hInst = GetModuleHandleW(nullptr);
    if (!s_classRegistered) {
        WNDCLASSEXW wc{};
        wc.cbSize = sizeof(wc);
        wc.style = CS_HREDRAW | CS_VREDRAW;
        wc.lpfnWndProc = hostWndProc;
        wc.hInstance = hInst;
        wc.hCursor = LoadCursorW(nullptr, IDC_ARROW);
        wc.lpszClassName = kPinNotePopupClass;
        if (!RegisterClassExW(&wc)) {
            if (GetLastError() == ERROR_CLASS_ALREADY_EXISTS) {
                UnregisterClassW(kPinNotePopupClass, hInst);
                if (!RegisterClassExW(&wc) && GetLastError() != ERROR_CLASS_ALREADY_EXISTS) {
                    return;
                }
            } else {
                return;
            }
        }
        s_classRegistered = true;
    }

    m_ownerPinHwnd = ownerPinHwnd;
    m_onCommit = std::move(onCommit);
    m_closing = false;
    m_hoveredTarget = HitTarget::None;
    m_pressedTarget = HitTarget::None;
    m_trackingMouse = false;
    m_isChinese = tools3000::core::isUiLanguageChinese();
    m_dpiScale = ownerPinHwnd ? tools3000::core::WinUtils::getUiScale(ownerPinHwnd) : 1.0f;
    if (m_dpiScale < 0.75f) m_dpiScale = 1.0f;
    applyThemeResources(m_dpiScale);

    const int popW = static_cast<int>(std::lround(kPopupLogicalW * m_dpiScale));
    const int popH = static_cast<int>(std::lround(kPopupLogicalH * m_dpiScale));
    const int gap = static_cast<int>(std::lround(kPopupGapDip * m_dpiScale));

    RECT workArea{0, 0, GetSystemMetrics(SM_CXSCREEN), GetSystemMetrics(SM_CYSCREEN)};
    HMONITOR hMon = MonitorFromRect(&anchorRect, MONITOR_DEFAULTTONEAREST);
    if (hMon) {
        MONITORINFO mi{};
        mi.cbSize = sizeof(mi);
        if (GetMonitorInfoW(hMon, &mi)) {
            workArea = mi.rcWork;
        }
    }

    RECT avoidRc{};
    bool hasAvoid = false;
    if (HWND barHwnd = FindWindowW(L"Tools3000_PinFloatingBarWindow", nullptr);
        barHwnd && IsWindowVisible(barHwnd) && GetWindowRect(barHwnd, &avoidRc)) {
        hasAvoid = true;
    } else if (HWND grpHwnd = FindWindowW(L"Tools3000_PinGroupBarOverlay", nullptr);
               grpHwnd && IsWindowVisible(grpHwnd) && GetWindowRect(grpHwnd, &avoidRc)) {
        hasAvoid = true;
    }

    const RECT placed = computeSmartPlacement(
        anchorRect, workArea, hasAvoid ? &avoidRc : nullptr, popW, popH, gap);
    const int posX = placed.left;
    const int posY = placed.top;

    m_hwnd = CreateWindowExW(
        WS_EX_TOPMOST | WS_EX_TOOLWINDOW,
        kPinNotePopupClass,
        L"",
        WS_POPUP | WS_CLIPCHILDREN,
        posX, posY, popW, popH,
        ownerPinHwnd, nullptr, hInst, this);
    if (!m_hwnd) {
        m_ownerPinHwnd = nullptr;
        m_onCommit = nullptr;
        return;
    }

    const int radiusPx = (std::max)(8, static_cast<int>(std::lround(kCornerRadiusDip * m_dpiScale)));
    tools3000::core::WinUtils::applyUniversalRoundedCorners(m_hwnd, popW, popH, radiusPx);
    computeLayout(popW, popH);

    const std::wstring initialW = tools3000::core::WinUtils::utf8ToWstring(initialNoteUtf8);
    m_editHwnd = CreateWindowExW(
        0,
        L"EDIT",
        initialW.c_str(),
        WS_CHILD | WS_VISIBLE | WS_TABSTOP | ES_AUTOHSCROLL | ES_LEFT,
        0, 0, 120, 20,
        m_hwnd, reinterpret_cast<HMENU>(static_cast<INT_PTR>(kEditCtrlId)), hInst, nullptr);
    if (m_editHwnd) {
        SendMessageW(m_editHwnd, WM_SETFONT, reinterpret_cast<WPARAM>(m_font), TRUE);
        SendMessageW(m_editHwnd, EM_SETLIMITTEXT, static_cast<WPARAM>(PinFileNamingPolicy::kMaxNoteCodepoints), 0);
        const wchar_t* cue = tools3000::core::trWCstrFor(
            m_isChinese,
            L"输入备注，回车保存（留空清除）",
            L"Enter note, press Enter to save (empty to clear)");
        SendMessageW(m_editHwnd, 0x1501 /*EM_SETCUEBANNER*/, TRUE, reinterpret_cast<LPARAM>(cue));
        SetWindowLongPtrW(m_editHwnd, GWLP_USERDATA, reinterpret_cast<LONG_PTR>(this));
        m_origEditProc = reinterpret_cast<WNDPROC>(
            SetWindowLongPtrW(m_editHwnd, GWLP_WNDPROC, reinterpret_cast<LONG_PTR>(editSubclassProc)));
        updateEditGeometry();
    }

    ensureD2DResources();
    m_openedTickMs = GetTickCount64();
    SetWindowPos(m_hwnd, HWND_TOPMOST, posX, posY, popW, popH, SWP_SHOWWINDOW);
    render();
    forceActivateAndFocusEdit();
}

void PinNotePopup::forceActivateAndFocusEdit() noexcept {
    if (!m_hwnd || !IsWindow(m_hwnd)) return;
    // 贴图窗本身为 WS_EX_NOACTIVATE，呼出备注框时前景线程可能属于外部应用；
    // 通过短瞬 AttachThreadInput 突破 Windows 前台锁，确保 100% 拿到键盘与中文 IME 输入焦点。
    HWND fgWnd = GetForegroundWindow();
    const DWORD curTid = GetCurrentThreadId();
    const DWORD fgTid = fgWnd ? GetWindowThreadProcessId(fgWnd, nullptr) : 0;
    bool attached = false;
    if (fgTid != 0 && fgTid != curTid) {
        attached = (AttachThreadInput(fgTid, curTid, TRUE) != FALSE);
    }
    BringWindowToTop(m_hwnd);
    SetForegroundWindow(m_hwnd);
    SetActiveWindow(m_hwnd);
    if (m_editHwnd && IsWindow(m_editHwnd)) {
        SetFocus(m_editHwnd);
        SendMessageW(m_editHwnd, EM_SETSEL, 0, -1);
    } else {
        SetFocus(m_hwnd);
    }
    if (attached) {
        AttachThreadInput(fgTid, curTid, FALSE);
    }
}

void PinNotePopup::close(bool commitChanges) {
    if (m_closing) return;
    m_closing = true;

    std::string committedUtf8;
    if (commitChanges && m_editHwnd && IsWindow(m_editHwnd)) {
        const int len = GetWindowTextLengthW(m_editHwnd);
        std::wstring text(static_cast<size_t>((std::max)(0, len)) + 1u, L'\0');
        const int copied = GetWindowTextW(m_editHwnd, text.data(), static_cast<int>(text.size()));
        text.resize(static_cast<size_t>((std::max)(0, copied)));
        committedUtf8 = PinFileNamingPolicy::normalizePinNote(
            tools3000::core::WinUtils::wstringToUtf8(text));
    }

    auto cb = std::move(m_onCommit);
    m_onCommit = nullptr;
    HWND owner = m_ownerPinHwnd;
    m_ownerPinHwnd = nullptr;
    destroyWindowOnly();
    m_closing = false;

    if (commitChanges && cb) {
        cb(committedUtf8);
    }
    if (owner && IsWindow(owner)) {
        InvalidateRect(owner, nullptr, FALSE);
    }
}

void PinNotePopup::destroyWindowOnly() noexcept {
    releaseD2DResources();
    if (m_editHwnd && IsWindow(m_editHwnd) && m_origEditProc) {
        SetWindowLongPtrW(m_editHwnd, GWLP_WNDPROC, reinterpret_cast<LONG_PTR>(m_origEditProc));
        SetWindowLongPtrW(m_editHwnd, GWLP_USERDATA, 0);
    }
    m_origEditProc = nullptr;
    m_editHwnd = nullptr;
    if (m_hwnd && IsWindow(m_hwnd)) {
        DestroyWindow(m_hwnd);
    }
    m_hwnd = nullptr;
}

void PinNotePopup::shutdown() noexcept {
    m_onCommit = nullptr;
    m_ownerPinHwnd = nullptr;
    destroyWindowOnly();
    m_dwriteFactory.Reset();
    m_d2dFactory.Reset();
    if (m_font) { DeleteObject(m_font); m_font = nullptr; }
    if (m_editBgBrush) { DeleteObject(m_editBgBrush); m_editBgBrush = nullptr; }
    if (s_classRegistered) {
        UnregisterClassW(kPinNotePopupClass, GetModuleHandleW(nullptr));
        s_classRegistered = false;
    }
}

LRESULT CALLBACK PinNotePopup::hostWndProc(HWND hwnd, UINT msg, WPARAM wParam, LPARAM lParam) {
    PinNotePopup* self = reinterpret_cast<PinNotePopup*>(GetWindowLongPtrW(hwnd, GWLP_USERDATA));
    if (msg == WM_NCCREATE) {
        auto* cs = reinterpret_cast<CREATESTRUCTW*>(lParam);
        self = static_cast<PinNotePopup*>(cs->lpCreateParams);
        SetWindowLongPtrW(hwnd, GWLP_USERDATA, reinterpret_cast<LONG_PTR>(self));
        return TRUE;
    }
    if (!self) {
        return DefWindowProcW(hwnd, msg, wParam, lParam);
    }

    switch (msg) {
        case WM_ERASEBKGND:
            return 1;

        case WM_PAINT: {
            PAINTSTRUCT ps{};
            BeginPaint(hwnd, &ps);
            EndPaint(hwnd, &ps);
            self->render();
            return 0;
        }

        case WM_CTLCOLOREDIT: {
            HDC hdc = reinterpret_cast<HDC>(wParam);
            SetTextColor(hdc, self->m_editTextColor);
            SetBkColor(hdc, self->m_editBgColor);
            return reinterpret_cast<LRESULT>(self->m_editBgBrush);
        }

        case WM_COMMAND: {
            if (LOWORD(wParam) == kEditCtrlId && HIWORD(wParam) == EN_CHANGE) {
                InvalidateRect(hwnd, nullptr, FALSE);
                return 0;
            }
            break;
        }

        case WM_SETCURSOR: {
            if (LOWORD(lParam) == HTCLIENT) {
                POINT pt{};
                if (GetCursorPos(&pt) && ScreenToClient(hwnd, &pt)) {
                    const auto hit = self->hitTest(pt);
                    if (hit == HitTarget::ConfirmBtn || hit == HitTarget::ClearBtn) {
                        SetCursor(LoadCursorW(nullptr, IDC_HAND));
                        return TRUE;
                    }
                    if (hit == HitTarget::InputBox) {
                        SetCursor(LoadCursorW(nullptr, IDC_IBEAM));
                        return TRUE;
                    }
                }
            }
            break;
        }

        case WM_MOUSEMOVE: {
            if (!self->m_trackingMouse) {
                TRACKMOUSEEVENT tme{sizeof(tme), TME_LEAVE, hwnd, 0};
                TrackMouseEvent(&tme);
                self->m_trackingMouse = true;
            }
            const POINT pt{GET_X_LPARAM(lParam), GET_Y_LPARAM(lParam)};
            const auto hit = self->hitTest(pt);
            if (hit != self->m_hoveredTarget) {
                self->m_hoveredTarget = hit;
                self->render();
            }
            return 0;
        }

        case WM_MOUSELEAVE: {
            self->m_trackingMouse = false;
            if (self->m_hoveredTarget != HitTarget::None || self->m_pressedTarget != HitTarget::None) {
                self->m_hoveredTarget = HitTarget::None;
                self->m_pressedTarget = HitTarget::None;
                self->render();
            }
            return 0;
        }

        case WM_SETFOCUS: {
            if (self->m_editHwnd && IsWindow(self->m_editHwnd)) {
                SetFocus(self->m_editHwnd);
            }
            return 0;
        }

        case WM_LBUTTONDOWN: {
            const POINT pt{GET_X_LPARAM(lParam), GET_Y_LPARAM(lParam)};
            const auto hit = self->hitTest(pt);
            if (hit == HitTarget::ConfirmBtn || hit == HitTarget::ClearBtn) {
                self->m_pressedTarget = hit;
                SetCapture(hwnd);
                self->render();
                return 0;
            }
            self->forceActivateAndFocusEdit();
            return 0;
        }

        case WM_LBUTTONUP: {
            const POINT pt{GET_X_LPARAM(lParam), GET_Y_LPARAM(lParam)};
            const auto pressed = self->m_pressedTarget;
            self->m_pressedTarget = HitTarget::None;
            if (GetCapture() == hwnd) {
                ReleaseCapture();
            }
            if (pressed != HitTarget::None) {
                const auto hit = self->hitTest(pt);
                if (hit == pressed) {
                    if (pressed == HitTarget::ConfirmBtn) {
                        self->close(true);
                        return 0;
                    }
                    if (pressed == HitTarget::ClearBtn && self->m_editHwnd && IsWindow(self->m_editHwnd)) {
                        SetWindowTextW(self->m_editHwnd, L"");
                        SetFocus(self->m_editHwnd);
                        self->render();
                        return 0;
                    }
                }
                self->render();
            }
            return 0;
        }

        case WM_ACTIVATE: {
            if (LOWORD(wParam) == WA_INACTIVE && !self->m_closing) {
                HWND nextActive = reinterpret_cast<HWND>(lParam);
                if (nextActive == self->m_editHwnd) {
                    return 0;
                }
                // 刚弹出 140ms 宽限内抵御右键菜单/浮条收起导致的残余失焦消息，自动重新夺回输入框焦点
                const ULONGLONG elapsed = GetTickCount64() - self->m_openedTickMs;
                if (elapsed < 140) {
                    self->forceActivateAndFocusEdit();
                    return 0;
                }
                self->close(true);
            } else if (LOWORD(wParam) != WA_INACTIVE && self->m_editHwnd && IsWindow(self->m_editHwnd)) {
                SetFocus(self->m_editHwnd);
            }
            return 0;
        }

        case WM_KEYDOWN: {
            if (wParam == VK_ESCAPE) {
                self->close(false);
                return 0;
            }
            if (wParam == VK_RETURN) {
                self->close(true);
                return 0;
            }
            break;
        }

        default:
            break;
    }
    return DefWindowProcW(hwnd, msg, wParam, lParam);
}

LRESULT CALLBACK PinNotePopup::editSubclassProc(HWND hwnd, UINT msg, WPARAM wParam, LPARAM lParam) {
    auto* self = reinterpret_cast<PinNotePopup*>(GetWindowLongPtrW(hwnd, GWLP_USERDATA));
    WNDPROC origProc = self ? self->m_origEditProc : nullptr;
    if (self && msg == WM_KEYDOWN) {
        if (wParam == VK_RETURN) {
            self->close(true);
            return 0;
        }
        if (wParam == VK_ESCAPE) {
            self->close(false);
            return 0;
        }
        if (wParam == 'A' && (GetKeyState(VK_CONTROL) & 0x8000) != 0) {
            SendMessageW(hwnd, EM_SETSEL, 0, -1);
            return 0;
        }
    }
    if (self && msg == WM_CHAR) {
        if (wParam == VK_RETURN || wParam == VK_ESCAPE || wParam == 1 /* Ctrl+A */) {
            return 0; // 吞掉单行 EDIT 默认的叮咚提示音
        }
    }
    return origProc ? CallWindowProcW(origProc, hwnd, msg, wParam, lParam)
                    : DefWindowProcW(hwnd, msg, wParam, lParam);
}

} // namespace tools3000::capture

// ─────────────────────────────────────────────────────────────────────────────
// PinFoldPeekWindow.cpp — 折叠贴图悬停轻预览独立无焦点浮窗实现 (Issue #471)
// ─────────────────────────────────────────────────────────────────────────────

#include "capture/pin/PinFoldPeekWindow.h"
#include "capture/pin/PinFoldThumbnailPolicy.h"
#include "capture/core/FloatingGlassBar.h"
#include "core/utils/DpiUtils.h"
#include "core/utils/WinUtils.h"

#include <algorithm>
#include <cmath>

using Microsoft::WRL::ComPtr;

namespace tools3000::capture {

namespace {

constexpr const wchar_t* kPinFoldPeekClass = L"Tools3000_PinFoldPeekWindow";
constexpr DWORD kDisplayAffinityExcludeFromCapture = 0x00000011;
constexpr float kPeekGapDip = 10.0f;
constexpr float kPeekEdgePadDip = 8.0f;
constexpr float kPeekFramePadDip = 6.0f;
constexpr float kPeekCornerRadiusDip = 12.0f;
constexpr float kPeekImageCornerRadiusDip = 7.0f;

bool rectsOverlapStrict(const RECT& a, const RECT& b) noexcept {
    return a.left < b.right && a.right > b.left && a.top < b.bottom && a.bottom > b.top;
}

}  // namespace

bool PinFoldPeekWindow::s_classRegistered = false;

PinFoldPeekWindow& PinFoldPeekWindow::instance() {
    static PinFoldPeekWindow s_inst;
    return s_inst;
}

PinFoldPeekWindow::~PinFoldPeekWindow() {
    shutdown();
}

PinFoldPeekPlacement PinFoldPeekWindow::computePeekPlacement(
    const RECT& thumbScreenRect,
    const RECT& workArea,
    int imgW,
    int imgH,
    float dpiScale) noexcept {
    PinFoldPeekPlacement out{};
    const float s = (dpiScale > 0.0f) ? dpiScale : 1.0f;
    const int safeImgW = (std::max)(1, imgW);
    const int safeImgH = (std::max)(1, imgH);

    const int gap = (std::max)(6, static_cast<int>(std::lround(kPeekGapDip * s)));
    const int edgePad = (std::max)(4, static_cast<int>(std::lround(kPeekEdgePadDip * s)));
    const int framePad = (std::max)(5, static_cast<int>(std::lround(kPeekFramePadDip * s)));

    const int waL = static_cast<int>(workArea.left) + edgePad;
    const int waT = static_cast<int>(workArea.top) + edgePad;
    const int waR = (std::max)(waL + 32, static_cast<int>(workArea.right) - edgePad);
    const int waB = (std::max)(waT + 32, static_cast<int>(workArea.bottom) - edgePad);
    const int availW = waR - waL;
    const int availH = waB - waT;

    // 按 DPI 缩放最大长边 (~280 DIP)，并限制小图最多放大至 clamp(dpiScale, 1.0, 2.0)，杜绝小图标发糊
    const int maxLongPx = (std::max)(80, static_cast<int>(std::lround(
        PinFoldThumbnailPolicy::kHoverPeekMaxLongSideDip * s)));
    const int rawLong = (std::max)(safeImgW, safeImgH);
    const float maxUpscale = std::clamp(s, 1.0f, 2.0f);
    float drawScale = (std::min)(static_cast<float>(maxLongPx) / static_cast<float>(rawLong), maxUpscale);

    // 若显示器工作区异常狭小，则按比例收缩图像尺寸以完整容身
    const int maxImgWInWork = (std::max)(16, availW - framePad * 2);
    const int maxImgHInWork = (std::max)(16, availH - framePad * 2);
    if (static_cast<float>(safeImgW) * drawScale > static_cast<float>(maxImgWInWork)) {
        drawScale = (std::min)(drawScale, static_cast<float>(maxImgWInWork) / static_cast<float>(safeImgW));
    }
    if (static_cast<float>(safeImgH) * drawScale > static_cast<float>(maxImgHInWork)) {
        drawScale = (std::min)(drawScale, static_cast<float>(maxImgHInWork) / static_cast<float>(safeImgH));
    }

    int drawW = std::clamp(static_cast<int>(std::lround(static_cast<float>(safeImgW) * drawScale)), 16, maxImgWInWork);
    int drawH = std::clamp(static_cast<int>(std::lround(static_cast<float>(safeImgH) * drawScale)), 16, maxImgHInWork);
    int cardW = drawW + framePad * 2;
    int cardH = drawH + framePad * 2;

    const int thumbCx = (static_cast<int>(thumbScreenRect.left) + static_cast<int>(thumbScreenRect.right)) / 2;
    const int thumbCy = (static_cast<int>(thumbScreenRect.top) + static_cast<int>(thumbScreenRect.bottom)) / 2;

    auto makeCandidate = [&](PinFoldPeekSide side, int w, int h, RECT& rcOut) noexcept -> bool {
        int x = waL;
        int y = waT;
        switch (side) {
            case PinFoldPeekSide::Right:
                x = static_cast<int>(thumbScreenRect.right) + gap;
                y = std::clamp(thumbCy - h / 2, waT, (std::max)(waT, waB - h));
                break;
            case PinFoldPeekSide::Left:
                x = static_cast<int>(thumbScreenRect.left) - gap - w;
                y = std::clamp(thumbCy - h / 2, waT, (std::max)(waT, waB - h));
                break;
            case PinFoldPeekSide::Bottom:
                x = std::clamp(thumbCx - w / 2, waL, (std::max)(waL, waR - w));
                y = static_cast<int>(thumbScreenRect.bottom) + gap;
                break;
            case PinFoldPeekSide::Top:
                x = std::clamp(thumbCx - w / 2, waL, (std::max)(waL, waR - w));
                y = static_cast<int>(thumbScreenRect.top) - gap - h;
                break;
        }
        rcOut = RECT{x, y, x + w, y + h};
        const bool insideWork = (rcOut.left >= waL && rcOut.top >= waT && rcOut.right <= waR && rcOut.bottom <= waB);
        return insideWork && !rectsOverlapStrict(rcOut, thumbScreenRect);
    };

    // 首选顺序：右 -> 左 -> 下 -> 上（均保证与缩略图 0 重叠且完全落在工作区内）
    constexpr PinFoldPeekSide kOrder[4] = {
        PinFoldPeekSide::Right,
        PinFoldPeekSide::Left,
        PinFoldPeekSide::Bottom,
        PinFoldPeekSide::Top,
    };
    for (PinFoldPeekSide side : kOrder) {
        RECT cand{};
        if (makeCandidate(side, cardW, cardH, cand)) {
            out.cardScreenRect = cand;
            out.imageDrawW = drawW;
            out.imageDrawH = drawH;
            out.framePadPx = framePad;
            out.side = side;
            return out;
        }
    }

    // 极端小屏兜底：挑选四侧可用净空最大的方位，按比例收缩至净空内部，仍确保 0 重叠与零越界
    const int spaceRight = waR - (static_cast<int>(thumbScreenRect.right) + gap);
    const int spaceLeft = (static_cast<int>(thumbScreenRect.left) - gap) - waL;
    const int spaceBottom = waB - (static_cast<int>(thumbScreenRect.bottom) + gap);
    const int spaceTop = (static_cast<int>(thumbScreenRect.top) - gap) - waT;

    struct SideSpace {
        PinFoldPeekSide side;
        int availPrimary;
        bool horizontal;
    };
    const SideSpace spaces[4] = {
        {PinFoldPeekSide::Right, spaceRight, true},
        {PinFoldPeekSide::Left, spaceLeft, true},
        {PinFoldPeekSide::Bottom, spaceBottom, false},
        {PinFoldPeekSide::Top, spaceTop, false},
    };
    const SideSpace* best = &spaces[0];
    for (int i = 1; i < 4; ++i) {
        if (spaces[i].availPrimary > best->availPrimary) {
            best = &spaces[i];
        }
    }

    if (best->availPrimary >= framePad * 2 + 16) {
        const int limitW = best->horizontal ? (std::min)(availW, best->availPrimary) : availW;
        const int limitH = best->horizontal ? availH : (std::min)(availH, best->availPrimary);
        const int maxInnerW = (std::max)(16, limitW - framePad * 2);
        const int maxInnerH = (std::max)(16, limitH - framePad * 2);
        const float fitScale = (std::min)(
            static_cast<float>(maxInnerW) / static_cast<float>(safeImgW),
            static_cast<float>(maxInnerH) / static_cast<float>(safeImgH));
        drawW = std::clamp(static_cast<int>(std::lround(static_cast<float>(safeImgW) * fitScale)), 16, maxInnerW);
        drawH = std::clamp(static_cast<int>(std::lround(static_cast<float>(safeImgH) * fitScale)), 16, maxInnerH);
        cardW = drawW + framePad * 2;
        cardH = drawH + framePad * 2;

        RECT cand{};
        if (makeCandidate(best->side, cardW, cardH, cand)) {
            out.cardScreenRect = cand;
            out.imageDrawW = drawW;
            out.imageDrawH = drawH;
            out.framePadPx = framePad;
            out.side = best->side;
            return out;
        }
    }

    // 最终安全钳制兜底
    const int clampedX = std::clamp(waL, waL, (std::max)(waL, waR - cardW));
    const int clampedY = std::clamp(waT, waT, (std::max)(waT, waB - cardH));
    out.cardScreenRect = RECT{clampedX, clampedY, clampedX + cardW, clampedY + cardH};
    out.imageDrawW = drawW;
    out.imageDrawH = drawH;
    out.framePadPx = framePad;
    out.side = best->side;
    return out;
}

void PinFoldPeekWindow::applyCaptureExclusion(HWND hwnd) noexcept {
    if (!hwnd || !IsWindow(hwnd)) return;
    if (!SetWindowDisplayAffinity(hwnd, kDisplayAffinityExcludeFromCapture)) {
        SetWindowDisplayAffinity(hwnd, WDA_NONE);
    }
}

bool PinFoldPeekWindow::ensureWindow() {
    if (m_hwnd && IsWindow(m_hwnd)) {
        return true;
    }
    HINSTANCE hInst = GetModuleHandleW(nullptr);
    if (!s_classRegistered) {
        WNDCLASSEXW wc{};
        wc.cbSize = sizeof(wc);
        wc.style = CS_HREDRAW | CS_VREDRAW;
        wc.lpfnWndProc = wndProc;
        wc.hInstance = hInst;
        wc.hCursor = LoadCursorW(nullptr, IDC_ARROW);
        wc.lpszClassName = kPinFoldPeekClass;
        if (!RegisterClassExW(&wc)) {
            if (GetLastError() == ERROR_CLASS_ALREADY_EXISTS) {
                UnregisterClassW(kPinFoldPeekClass, hInst);
                if (!RegisterClassExW(&wc) && GetLastError() != ERROR_CLASS_ALREADY_EXISTS) {
                    return false;
                }
            } else {
                return false;
            }
        }
        s_classRegistered = true;
    }

    m_hwnd = CreateWindowExW(
        WS_EX_LAYERED | WS_EX_TRANSPARENT | WS_EX_NOACTIVATE | WS_EX_TOPMOST | WS_EX_TOOLWINDOW,
        kPinFoldPeekClass,
        L"",
        WS_POPUP,
        0, 0, 32, 32,
        nullptr, nullptr, hInst, this);
    if (!m_hwnd) {
        return false;
    }
    SetWindowLongPtrW(m_hwnd, GWLP_USERDATA, reinterpret_cast<LONG_PTR>(this));
    SetLayeredWindowAttributes(m_hwnd, 0, 250, LWA_ALPHA);
    SetPropW(m_hwnd, L"NonRudeHWND", reinterpret_cast<HANDLE>(TRUE));
    applyCaptureExclusion(m_hwnd);
    return true;
}

bool PinFoldPeekWindow::ensureRenderTarget(UINT width, UINT height) {
    if (!m_hwnd || !IsWindow(m_hwnd) || width == 0 || height == 0) {
        return false;
    }
    if (!m_d2dFactory) {
        if (FAILED(D2D1CreateFactory(D2D1_FACTORY_TYPE_SINGLE_THREADED, m_d2dFactory.GetAddressOf()))) {
            return false;
        }
    }
    if (!m_renderTarget) {
        const auto rtProps = D2D1::RenderTargetProperties(
            D2D1_RENDER_TARGET_TYPE_DEFAULT,
            D2D1::PixelFormat(DXGI_FORMAT_B8G8R8A8_UNORM, D2D1_ALPHA_MODE_PREMULTIPLIED),
            96.0f, 96.0f);
        const auto hwndProps = D2D1::HwndRenderTargetProperties(
            m_hwnd, D2D1::SizeU(width, height), D2D1_PRESENT_OPTIONS_IMMEDIATELY);
        if (FAILED(m_d2dFactory->CreateHwndRenderTarget(rtProps, hwndProps, m_renderTarget.GetAddressOf()))) {
            return false;
        }
        m_renderTarget->SetAntialiasMode(D2D1_ANTIALIAS_MODE_PER_PRIMITIVE);
    } else {
        const D2D1_SIZE_U cur = m_renderTarget->GetPixelSize();
        if (cur.width != width || cur.height != height) {
            if (FAILED(m_renderTarget->Resize(D2D1::SizeU(width, height)))) {
                m_bitmap.Reset();
                m_renderTarget.Reset();
                return ensureRenderTarget(width, height);
            }
        }
    }
    return m_renderTarget != nullptr;
}

void PinFoldPeekWindow::releaseGpuResources() noexcept {
    m_bitmap.Reset();
    m_renderTarget.Reset();
    m_d2dFactory.Reset();
}

void PinFoldPeekWindow::showForPin(const PinFoldPeekRequest& req) {
    if (!req.ownerHwnd || !IsWindow(req.ownerHwnd) ||
        req.fullPreviewBgra.empty() || req.fullPreviewBgra.cols <= 0 || req.fullPreviewBgra.rows <= 0) {
        hide();
        return;
    }
    if (!ensureWindow()) {
        return;
    }

    const float s = std::clamp(
        req.dpiScale > 0.0f ? req.dpiScale : tools3000::core::WinUtils::getUiScale(req.ownerHwnd),
        tools3000::core::dpi::MinUserUiScale,
        tools3000::core::dpi::MaxEffectiveUiScale);
    const int origW = (req.origImageWidth > 0) ? req.origImageWidth : req.fullPreviewBgra.cols;
    const int origH = (req.origImageHeight > 0) ? req.origImageHeight : req.fullPreviewBgra.rows;

    HMONITOR mon = MonitorFromRect(&req.thumbScreenRect, MONITOR_DEFAULTTONEAREST);
    const RECT workArea = tools3000::core::dpi::workArea(mon);
    const PinFoldPeekPlacement placed = computePeekPlacement(
        req.thumbScreenRect, workArea, origW, origH, s);

    const int cardW = (std::max)(16, static_cast<int>(placed.cardScreenRect.right - placed.cardScreenRect.left));
    const int cardH = (std::max)(16, static_cast<int>(placed.cardScreenRect.bottom - placed.cardScreenRect.top));

    m_ownerHwnd = req.ownerHwnd;
    m_hasAlpha = req.hasAlpha;
    m_isDark = req.isDarkTheme;
    m_dpiScale = s;
    m_placement = placed;
    m_peekBgra = req.fullPreviewBgra.clone();
    m_bitmap.Reset();

    SetWindowPos(
        m_hwnd,
        HWND_TOPMOST,
        placed.cardScreenRect.left,
        placed.cardScreenRect.top,
        cardW,
        cardH,
        SWP_NOACTIVATE | SWP_SHOWWINDOW);

    const int cornerR = (std::max)(6, static_cast<int>(std::lround(kPeekCornerRadiusDip * s)));
    tools3000::core::WinUtils::applyUniversalRoundedCorners(m_hwnd, cardW, cardH, cornerR);

    m_visible = true;
    render();
}

void PinFoldPeekWindow::render() {
    if (!m_visible || !m_hwnd || !IsWindow(m_hwnd) || m_peekBgra.empty()) {
        return;
    }

    RECT rc{};
    GetClientRect(m_hwnd, &rc);
    const UINT w = static_cast<UINT>((std::max)(1L, rc.right - rc.left));
    const UINT h = static_cast<UINT>((std::max)(1L, rc.bottom - rc.top));
    if (!ensureRenderTarget(w, h)) {
        return;
    }

    if (!m_bitmap) {
        const D2D1_BITMAP_PROPERTIES bmpProps = D2D1::BitmapProperties(
            D2D1::PixelFormat(DXGI_FORMAT_B8G8R8A8_UNORM, D2D1_ALPHA_MODE_PREMULTIPLIED));
        const HRESULT hrBmp = m_renderTarget->CreateBitmap(
            D2D1::SizeU(static_cast<UINT32>(m_peekBgra.cols), static_cast<UINT32>(m_peekBgra.rows)),
            m_peekBgra.data,
            static_cast<UINT32>(m_peekBgra.step[0]),
            bmpProps,
            m_bitmap.GetAddressOf());
        if (FAILED(hrBmp) || !m_bitmap) {
            return;
        }
    }

    const float s = (m_dpiScale > 0.0f) ? m_dpiScale : 1.0f;
    const float fw = static_cast<float>(w);
    const float fh = static_cast<float>(h);
    const float cardR = kPeekCornerRadiusDip * s;
    const float pad = static_cast<float>((std::max)(4, m_placement.framePadPx));
    const float imgR = (std::min)(kPeekImageCornerRadiusDip * s, (std::min)(fw, fh) * 0.25f);

    const D2D1_COLOR_F bgCol = m_isDark
        ? D2D1::ColorF(0.11f, 0.13f, 0.17f, 0.98f)
        : D2D1::ColorF(0.97f, 0.98f, 0.99f, 0.99f);
    const D2D1_COLOR_F borderCol = m_isDark
        ? D2D1::ColorF(1.0f, 1.0f, 1.0f, 0.20f)
        : D2D1::ColorF(0.08f, 0.11f, 0.16f, 0.16f);
    const D2D1_COLOR_F innerHighlightCol = m_isDark
        ? D2D1::ColorF(1.0f, 1.0f, 1.0f, 0.09f)
        : D2D1::ColorF(1.0f, 1.0f, 1.0f, 0.72f);

    ComPtr<ID2D1SolidColorBrush> bgBrush, borderBrush, innerBrush;
    m_renderTarget->CreateSolidColorBrush(bgCol, bgBrush.GetAddressOf());
    m_renderTarget->CreateSolidColorBrush(borderCol, borderBrush.GetAddressOf());
    m_renderTarget->CreateSolidColorBrush(innerHighlightCol, innerBrush.GetAddressOf());

    m_renderTarget->BeginDraw();
    m_renderTarget->Clear(bgCol);

    const D2D1_RECT_F cardRc = D2D1::RectF(0.5f, 0.5f, (std::max)(1.5f, fw - 0.5f), (std::max)(1.5f, fh - 0.5f));
    const D2D1_ROUNDED_RECT cardRr = D2D1::RoundedRect(cardRc, cardR, cardR);
    if (bgBrush) {
        m_renderTarget->FillRoundedRectangle(&cardRr, bgBrush.Get());
    }

    const D2D1_RECT_F imgBox = D2D1::RectF(
        pad, pad,
        (std::max)(pad + 1.0f, fw - pad),
        (std::max)(pad + 1.0f, fh - pad));
    const D2D1_ROUNDED_RECT imgRr = D2D1::RoundedRect(imgBox, imgR, imgR);

    ComPtr<ID2D1RoundedRectangleGeometry> imgClip;
    bool pushed = false;
    if (m_d2dFactory &&
        SUCCEEDED(m_d2dFactory->CreateRoundedRectangleGeometry(&imgRr, imgClip.GetAddressOf())) &&
        imgClip) {
        m_renderTarget->PushLayer(
            D2D1::LayerParameters(imgBox, imgClip.Get(), D2D1_ANTIALIAS_MODE_PER_PRIMITIVE),
            nullptr);
        pushed = true;
    }

    if (m_hasAlpha) {
        ComPtr<ID2D1SolidColorBrush> checkerLight, checkerDark;
        m_renderTarget->CreateSolidColorBrush(
            m_isDark ? D2D1::ColorF(0.21f, 0.23f, 0.28f, 1.0f) : D2D1::ColorF(0.98f, 0.98f, 0.99f, 1.0f),
            checkerLight.GetAddressOf());
        m_renderTarget->CreateSolidColorBrush(
            m_isDark ? D2D1::ColorF(0.15f, 0.17f, 0.22f, 1.0f) : D2D1::ColorF(0.89f, 0.91f, 0.94f, 1.0f),
            checkerDark.GetAddressOf());
        const float cell = (std::max)(6.0f, std::round(7.0f * s));
        if (checkerLight && checkerDark) {
            for (float y = imgBox.top; y < imgBox.bottom; y += cell) {
                const int ri = static_cast<int>((y - imgBox.top) / cell);
                for (float x = imgBox.left; x < imgBox.right; x += cell) {
                    const int ci = static_cast<int>((x - imgBox.left) / cell);
                    const D2D1_RECT_F cRc = D2D1::RectF(
                        x, y,
                        (std::min)(imgBox.right, x + cell),
                        (std::min)(imgBox.bottom, y + cell));
                    m_renderTarget->FillRectangle(cRc, ((ri + ci) & 1) ? checkerDark.Get() : checkerLight.Get());
                }
            }
        }
    }

    // 完整无裁切高质量绘制原图
    const D2D1_SIZE_F bmpSz = m_bitmap->GetSize();
    const float boxW = (std::max)(1.0f, imgBox.right - imgBox.left);
    const float boxH = (std::max)(1.0f, imgBox.bottom - imgBox.top);
    D2D1_RECT_F dstRc = imgBox;
    if (bmpSz.width > 0.0f && bmpSz.height > 0.0f) {
        const float scaleFit = (std::min)(boxW / bmpSz.width, boxH / bmpSz.height);
        const float drawW = bmpSz.width * scaleFit;
        const float drawH = bmpSz.height * scaleFit;
        const float dx = imgBox.left + (boxW - drawW) * 0.5f;
        const float dy = imgBox.top + (boxH - drawH) * 0.5f;
        dstRc = D2D1::RectF(dx, dy, dx + drawW, dy + drawH);
    }

    ComPtr<ID2D1DeviceContext> dc;
    m_renderTarget.As(&dc);
    if (dc) {
        dc->DrawBitmap(
            m_bitmap.Get(),
            &dstRc,
            1.0f,
            D2D1_INTERPOLATION_MODE_HIGH_QUALITY_CUBIC,
            nullptr,
            nullptr);
    } else {
        m_renderTarget->DrawBitmap(
            m_bitmap.Get(),
            dstRc,
            1.0f,
            D2D1_BITMAP_INTERPOLATION_MODE_LINEAR);
    }

    if (pushed) {
        m_renderTarget->PopLayer();
    }

    if (innerBrush) {
        const float inOff = 1.5f * s;
        const D2D1_ROUNDED_RECT innerRr = D2D1::RoundedRect(
            D2D1::RectF(inOff, inOff, (std::max)(inOff + 1.0f, fw - inOff), (std::max)(inOff + 1.0f, fh - inOff)),
            (std::max)(2.0f, cardR - inOff),
            (std::max)(2.0f, cardR - inOff));
        m_renderTarget->DrawRoundedRectangle(&innerRr, innerBrush.Get(), 0.75f * s);
    }
    if (borderBrush) {
        m_renderTarget->DrawRoundedRectangle(&cardRr, borderBrush.Get(), 1.0f * s);
    }

    const HRESULT endHr = m_renderTarget->EndDraw();
    if (endHr == D2DERR_RECREATE_TARGET) {
        releaseGpuResources();
    }
}

void PinFoldPeekWindow::hideIfOwnedBy(HWND ownerHwnd) noexcept {
    if (ownerHwnd != nullptr && m_ownerHwnd == ownerHwnd) {
        hide();
    }
}

void PinFoldPeekWindow::hide() noexcept {
    m_visible = false;
    m_ownerHwnd = nullptr;
    m_peekBgra.release();
    if (m_hwnd && IsWindow(m_hwnd)) {
        ShowWindow(m_hwnd, SW_HIDE);
    }
    // 立即归还 D2D GPU 资源，严禁在悬停关闭热路径调用 trimWorkingSet()
    releaseGpuResources();
}

void PinFoldPeekWindow::shutdown() noexcept {
    hide();
    if (m_hwnd) {
        if (IsWindow(m_hwnd)) {
            DestroyWindow(m_hwnd);
        }
        m_hwnd = nullptr;
    }
    if (s_classRegistered) {
        UnregisterClassW(kPinFoldPeekClass, GetModuleHandleW(nullptr));
        s_classRegistered = false;
    }
}

bool PinFoldPeekWindow::isVisible() const noexcept {
    return m_visible && m_hwnd && IsWindow(m_hwnd) && IsWindowVisible(m_hwnd);
}

bool PinFoldPeekWindow::isVisibleFor(HWND ownerHwnd) const noexcept {
    return ownerHwnd != nullptr && m_ownerHwnd == ownerHwnd && isVisible();
}

LRESULT CALLBACK PinFoldPeekWindow::wndProc(HWND hwnd, UINT msg, WPARAM wParam, LPARAM lParam) {
    auto* self = reinterpret_cast<PinFoldPeekWindow*>(GetWindowLongPtrW(hwnd, GWLP_USERDATA));
    if (msg == WM_NCCREATE) {
        auto* cs = reinterpret_cast<CREATESTRUCTW*>(lParam);
        self = static_cast<PinFoldPeekWindow*>(cs->lpCreateParams);
        SetWindowLongPtrW(hwnd, GWLP_USERDATA, reinterpret_cast<LONG_PTR>(self));
        return TRUE;
    }
    switch (msg) {
        case WM_MOUSEACTIVATE:
            return MA_NOACTIVATE;
        case WM_NCHITTEST:
            return HTTRANSPARENT;
        case WM_ERASEBKGND:
            return 1;
        case WM_PAINT: {
            PAINTSTRUCT ps{};
            BeginPaint(hwnd, &ps);
            if (self && self->m_visible) {
                self->render();
            }
            EndPaint(hwnd, &ps);
            return 0;
        }
        default:
            break;
    }
    return DefWindowProcW(hwnd, msg, wParam, lParam);
}

}  // namespace tools3000::capture

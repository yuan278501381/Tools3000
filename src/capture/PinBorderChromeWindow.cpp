// ─────────────────────────────────────────────────────────────────────────────
// PinBorderChromeWindow.cpp — 贴图单例外扩幽灵聚焦边框窗口实现
//
// 版权声明: Copyright (c) 2026 Yy1 (yuan278501381). All rights reserved.
// ─────────────────────────────────────────────────────────────────────────────

#include "capture/PinBorderChromeWindow.h"

#include <algorithm>
#include <cmath>
#include <cstring>

namespace tools3000::capture {

namespace {
constexpr const wchar_t* kBorderChromeWndClass = L"Tools3000_PinBorderChromeWindow";
constexpr DWORD kWdaExcludeFromCapture = 0x00000011u;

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

inline uint8_t toByte(float v) noexcept {
    return static_cast<uint8_t>(std::lround(std::clamp(v, 0.0f, 1.0f) * 255.0f));
}

inline bool sameColor(const D2D1_COLOR_F& a, const D2D1_COLOR_F& b) noexcept {
    return std::abs(a.r - b.r) <= 0.004f &&
           std::abs(a.g - b.g) <= 0.004f &&
           std::abs(a.b - b.b) <= 0.004f &&
           std::abs(a.a - b.a) <= 0.004f;
}

inline float evalOuterRingAlpha(float distPx, float strokeWidthPx, float glowPx) noexcept {
    if (distPx <= 0.0f) return 0.0f;
    // 核心锐利外描边（外沿 0.85px 柔滑抗锯齿）
    const float core = std::clamp((strokeWidthPx + 0.35f - distPx) / 0.85f, 0.0f, 1.0f);
    // 克制柔和微光晕，增强在深/浅桌面上的悬浮立体辨识度
    float glow = 0.0f;
    if (glowPx > 0.5f && distPx > strokeWidthPx * 0.7f && distPx < strokeWidthPx + glowPx) {
        const float t = std::clamp((distPx - strokeWidthPx * 0.7f) / (glowPx + strokeWidthPx * 0.3f), 0.0f, 1.0f);
        const float inv = 1.0f - t;
        glow = 0.24f * inv * inv;
    }
    return (std::max)(core, glow);
}
} // namespace

bool PinBorderChromeWindow::s_classRegistered = false;

PinBorderChromeWindow& PinBorderChromeWindow::instance() {
    static PinBorderChromeWindow inst;
    return inst;
}

PinBorderChromeWindow::~PinBorderChromeWindow() {
    shutdown();
}

PinBorderStripGeometry PinBorderChromeWindow::computeStripGeometry(
    const RECT& pinScreenRect,
    float strokeWidthPx,
    float dpiScale) noexcept {
    PinBorderStripGeometry out{};
    const float safeScale = std::clamp(dpiScale > 0.0f ? dpiScale : 1.0f, 1.0f, 4.0f);
    const float safeStroke = std::clamp(strokeWidthPx, 1.0f, 6.0f);
    const float glowPx = std::clamp(3.0f * safeScale, 2.0f, 10.0f);
    const int band = (std::max)(2, static_cast<int>(std::ceil(safeStroke + glowPx)));
    out.bandPx = band;

    // 4 条边严格位于 pinScreenRect 外部，且彼此 0 像素重叠：
    //   0 = Top    (横跨含左右角)
    //   1 = Bottom (横跨含左右角)
    //   2 = Left   (夹在 pin.top..pin.bottom)
    //   3 = Right  (夹在 pin.top..pin.bottom)
    out.strips[0] = RECT{
        pinScreenRect.left - band,
        pinScreenRect.top - band,
        pinScreenRect.right + band,
        pinScreenRect.top
    };
    out.strips[1] = RECT{
        pinScreenRect.left - band,
        pinScreenRect.bottom,
        pinScreenRect.right + band,
        pinScreenRect.bottom + band
    };
    out.strips[2] = RECT{
        pinScreenRect.left - band,
        pinScreenRect.top,
        pinScreenRect.left,
        pinScreenRect.bottom
    };
    out.strips[3] = RECT{
        pinScreenRect.right,
        pinScreenRect.top,
        pinScreenRect.right + band,
        pinScreenRect.bottom
    };
    return out;
}

bool PinBorderChromeWindow::ensureClassRegistered() noexcept {
    if (s_classRegistered) return true;
    HINSTANCE hInst = currentModuleInstance();
    WNDCLASSEXW wc{};
    wc.cbSize = sizeof(wc);
    wc.lpfnWndProc = wndProc;
    wc.hInstance = hInst;
    wc.lpszClassName = kBorderChromeWndClass;
    if (!RegisterClassExW(&wc) && GetLastError() == ERROR_CLASS_ALREADY_EXISTS) {
        UnregisterClassW(kBorderChromeWndClass, hInst);
        RegisterClassExW(&wc);
    }
    s_classRegistered = true;
    return true;
}

void PinBorderChromeWindow::applyCaptureExclusion(HWND hwnd) noexcept {
    if (!hwnd || !IsWindow(hwnd)) return;
    if (SetWindowDisplayAffinity(hwnd, kWdaExcludeFromCapture) != FALSE) {
        m_captureExcluded = true;
    }
}

bool PinBorderChromeWindow::ensureLayerWindow(LayerSlot& slot) noexcept {
    if (slot.hwnd && IsWindow(slot.hwnd)) {
        return true;
    }
    if (!ensureClassRegistered()) return false;
    HINSTANCE hInst = currentModuleInstance();
    slot.hwnd = CreateWindowExW(
        WS_EX_LAYERED | WS_EX_TRANSPARENT | WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE,
        kBorderChromeWndClass,
        L"",
        WS_POPUP,
        0, 0, 1, 1,
        nullptr, nullptr, hInst, nullptr);
    if (!slot.hwnd) {
        return false;
    }
    SetPropW(slot.hwnd, L"NonRudeHWND", reinterpret_cast<HANDLE>(TRUE));
    applyCaptureExclusion(slot.hwnd);
    return true;
}

bool PinBorderChromeWindow::ensureLayerSurface(LayerSlot& slot, int w, int h) noexcept {
    const int safeW = (std::max)(1, w);
    const int safeH = (std::max)(1, h);
    if (slot.memDc && slot.dib && slot.bits && slot.w == safeW && slot.h == safeH) {
        return true;
    }
    releaseLayerSurface(slot);
    HDC screenDc = GetDC(nullptr);
    slot.memDc = CreateCompatibleDC(screenDc);
    BITMAPINFO bmi{};
    bmi.bmiHeader.biSize = sizeof(BITMAPINFOHEADER);
    bmi.bmiHeader.biWidth = safeW;
    bmi.bmiHeader.biHeight = -safeH;
    bmi.bmiHeader.biPlanes = 1;
    bmi.bmiHeader.biBitCount = 32;
    bmi.bmiHeader.biCompression = BI_RGB;
    void* bits = nullptr;
    slot.dib = CreateDIBSection(screenDc, &bmi, DIB_RGB_COLORS, &bits, nullptr, 0);
    ReleaseDC(nullptr, screenDc);
    if (!slot.memDc || !slot.dib || !bits) {
        releaseLayerSurface(slot);
        return false;
    }
    slot.oldBmp = SelectObject(slot.memDc, slot.dib);
    slot.bits = bits;
    slot.w = safeW;
    slot.h = safeH;
    return true;
}

void PinBorderChromeWindow::releaseLayerSurface(LayerSlot& slot) noexcept {
    if (slot.memDc) {
        if (slot.oldBmp) {
            SelectObject(slot.memDc, slot.oldBmp);
            slot.oldBmp = nullptr;
        }
        DeleteDC(slot.memDc);
        slot.memDc = nullptr;
    }
    if (slot.dib) {
        DeleteObject(slot.dib);
        slot.dib = nullptr;
    }
    slot.bits = nullptr;
    slot.w = 0;
    slot.h = 0;
}

void PinBorderChromeWindow::hideSlot(LayerSlot& slot) noexcept {
    if (slot.hwnd && IsWindow(slot.hwnd)) {
        ShowWindow(slot.hwnd, SW_HIDE);
    }
    slot.screenRect = {};
    releaseLayerSurface(slot);
}

void PinBorderChromeWindow::destroySlot(LayerSlot& slot) noexcept {
    hideSlot(slot);
    if (slot.hwnd && IsWindow(slot.hwnd)) {
        DestroyWindow(slot.hwnd);
    }
    slot.hwnd = nullptr;
}

void PinBorderChromeWindow::paintEdgePixelBand(
    LayerSlot& slot,
    const RECT& stripRect,
    const RECT& pinRect,
    float strokeWidthPx,
    float glowPx,
    const D2D1_COLOR_F& col) noexcept {
    const int W = stripRect.right - stripRect.left;
    const int H = stripRect.bottom - stripRect.top;
    if (W <= 0 || H <= 0 || !ensureLayerSurface(slot, W, H)) return;

    auto* dst = static_cast<uint8_t*>(slot.bits);
    const float pinL = static_cast<float>(pinRect.left);
    const float pinT = static_cast<float>(pinRect.top);
    const float pinR = static_cast<float>(pinRect.right);
    const float pinB = static_cast<float>(pinRect.bottom);
    const float baseL = static_cast<float>(stripRect.left);
    const float baseT = static_cast<float>(stripRect.top);

    for (int y = 0; y < H; ++y) {
        const float sy = baseT + static_cast<float>(y) + 0.5f;
        const float dy = (std::max)(0.0f, (std::max)(pinT - sy, sy - pinB));
        uint8_t* row = dst + static_cast<size_t>(y) * static_cast<size_t>(W) * 4u;
        for (int x = 0; x < W; ++x) {
            const float sx = baseL + static_cast<float>(x) + 0.5f;
            const float dx = (std::max)(0.0f, (std::max)(pinL - sx, sx - pinR));
            const float dist = (dx > 0.0f && dy > 0.0f) ? std::hypot(dx, dy) : (dx + dy);
            const float alpha = col.a * evalOuterRingAlpha(dist, strokeWidthPx, glowPx);
            uint8_t* px = row + static_cast<size_t>(x) * 4u;
            if (alpha <= 0.002f) {
                px[0] = 0;
                px[1] = 0;
                px[2] = 0;
                px[3] = 0;
            } else {
                px[0] = toByte(col.b * alpha);
                px[1] = toByte(col.g * alpha);
                px[2] = toByte(col.r * alpha);
                px[3] = toByte(alpha);
            }
        }
    }
}

void PinBorderChromeWindow::paintRoundedRing(
    LayerSlot& slot,
    const RECT& ringRect,
    const RECT& pinRect,
    float cornerRadiusPx,
    float strokeWidthPx,
    float glowPx,
    const D2D1_COLOR_F& col) noexcept {
    const int W = ringRect.right - ringRect.left;
    const int H = ringRect.bottom - ringRect.top;
    if (W <= 0 || H <= 0 || !ensureLayerSurface(slot, W, H)) return;

    auto* dst = static_cast<uint8_t*>(slot.bits);
    std::memset(dst, 0, static_cast<size_t>(W) * static_cast<size_t>(H) * 4u);

    const float pinW = static_cast<float>(pinRect.right - pinRect.left);
    const float pinH = static_cast<float>(pinRect.bottom - pinRect.top);
    const float hw = pinW * 0.5f;
    const float hh = pinH * 0.5f;
    const float cx = static_cast<float>(pinRect.left) + hw;
    const float cy = static_cast<float>(pinRect.top) + hh;
    const float r = std::clamp(cornerRadiusPx, 1.0f, (std::min)(hw, hh));
    const float innerHw = (std::max)(0.0f, hw - r);
    const float innerHh = (std::max)(0.0f, hh - r);
    const float baseL = static_cast<float>(ringRect.left);
    const float baseT = static_cast<float>(ringRect.top);

    for (int y = 0; y < H; ++y) {
        const float sy = baseT + static_cast<float>(y) + 0.5f;
        const float qy = std::abs(sy - cy) - innerHh;
        uint8_t* row = dst + static_cast<size_t>(y) * static_cast<size_t>(W) * 4u;
        for (int x = 0; x < W; ++x) {
            const float sx = baseL + static_cast<float>(x) + 0.5f;
            const float qx = std::abs(sx - cx) - innerHw;
            const float outX = (std::max)(qx, 0.0f);
            const float outY = (std::max)(qy, 0.0f);
            const float sd = std::hypot(outX, outY) + (std::min)((std::max)(qx, qy), 0.0f) - r;
            if (sd <= 0.0f) continue;
            const float alpha = col.a * evalOuterRingAlpha(sd, strokeWidthPx, glowPx);
            if (alpha <= 0.002f) continue;
            uint8_t* px = row + static_cast<size_t>(x) * 4u;
            px[0] = toByte(col.b * alpha);
            px[1] = toByte(col.g * alpha);
            px[2] = toByte(col.r * alpha);
            px[3] = toByte(alpha);
        }
    }
}

void PinBorderChromeWindow::presentSlot(LayerSlot& slot, const RECT& screenRect) noexcept {
    if (!slot.hwnd || !IsWindow(slot.hwnd) || !slot.memDc || !slot.dib) return;
    slot.screenRect = screenRect;
    POINT ptSrc{0, 0};
    POINT ptDst{screenRect.left, screenRect.top};
    SIZE wndSz{slot.w, slot.h};
    BLENDFUNCTION bf{};
    bf.BlendOp = AC_SRC_OVER;
    bf.SourceConstantAlpha = 255;
    bf.AlphaFormat = AC_SRC_ALPHA;
    UpdateLayeredWindow(slot.hwnd, nullptr, &ptDst, &wndSz, slot.memDc, &ptSrc, 0, &bf, ULW_ALPHA);
    if (!m_suspendedForCapture) {
        SetWindowPos(slot.hwnd, HWND_TOPMOST,
                     screenRect.left, screenRect.top, slot.w, slot.h,
                     SWP_NOACTIVATE | SWP_SHOWWINDOW);
    }
}

void PinBorderChromeWindow::renderStripMode(const PinBorderChromeRequest& req) {
    hideSlot(m_roundedRing);
    m_usingRoundedRing = false;

    const float safeScale = std::clamp(req.dpiScale > 0.0f ? req.dpiScale : 1.0f, 1.0f, 4.0f);
    const float safeStroke = std::clamp(req.strokeWidthPx, 1.0f, 6.0f);
    const float glowPx = std::clamp(3.0f * safeScale, 2.0f, 10.0f);
    const auto geom = computeStripGeometry(req.pinScreenRect, safeStroke, safeScale);
    m_bandPx = geom.bandPx;

    D2D1_COLOR_F effCol = req.color;
    effCol.a = std::clamp(effCol.a * std::clamp(req.opacityScale, 0.1f, 1.0f), 0.0f, 1.0f);

    for (size_t i = 0; i < m_strips.size(); ++i) {
        if (!ensureLayerWindow(m_strips[i])) continue;
        paintEdgePixelBand(m_strips[i], geom.strips[i], req.pinScreenRect, safeStroke, glowPx, effCol);
        presentSlot(m_strips[i], geom.strips[i]);
    }
}

void PinBorderChromeWindow::renderRoundedRingMode(const PinBorderChromeRequest& req) {
    for (auto& slot : m_strips) {
        hideSlot(slot);
    }
    m_usingRoundedRing = true;

    const float safeScale = std::clamp(req.dpiScale > 0.0f ? req.dpiScale : 1.0f, 1.0f, 4.0f);
    const float safeStroke = std::clamp(req.strokeWidthPx, 1.0f, 6.0f);
    const float glowPx = std::clamp(3.0f * safeScale, 2.0f, 10.0f);
    const int band = (std::max)(2, static_cast<int>(std::ceil(safeStroke + glowPx)));
    m_bandPx = band;

    const RECT ringRect{
        req.pinScreenRect.left - band,
        req.pinScreenRect.top - band,
        req.pinScreenRect.right + band,
        req.pinScreenRect.bottom + band
    };
    D2D1_COLOR_F effCol = req.color;
    effCol.a = std::clamp(effCol.a * std::clamp(req.opacityScale, 0.1f, 1.0f), 0.0f, 1.0f);

    if (ensureLayerWindow(m_roundedRing)) {
        paintRoundedRing(m_roundedRing, ringRect, req.pinScreenRect,
                         req.cornerRadiusPx, safeStroke, glowPx, effCol);
        presentSlot(m_roundedRing, ringRect);
    }
}

void PinBorderChromeWindow::showOrUpdate(const PinBorderChromeRequest& req) {
    if (!req.ownerHwnd || !IsWindow(req.ownerHwnd) || !IsWindowVisible(req.ownerHwnd) ||
        req.pinScreenRect.right <= req.pinScreenRect.left ||
        req.pinScreenRect.bottom <= req.pinScreenRect.top) {
        hideIfOwnedBy(req.ownerHwnd);
        return;
    }

    const int newW = req.pinScreenRect.right - req.pinScreenRect.left;
    const int newH = req.pinScreenRect.bottom - req.pinScreenRect.top;
    const int oldW = m_pinScreenRect.right - m_pinScreenRect.left;
    const int oldH = m_pinScreenRect.bottom - m_pinScreenRect.top;
    const bool wantRounded = (req.cornerRadiusPx > 0.5f && newW <= 1024 && newH <= 1024);

    // 零重绘快路径：同宿主、同尺寸、同样式仅平移时，直接原子挪动窗口，144Hz 0 分配跟手
    if (m_visible &&
        m_ownerHwnd == req.ownerHwnd &&
        m_usingRoundedRing == wantRounded &&
        newW == oldW && newH == oldH &&
        std::abs(m_dpiScale - req.dpiScale) <= 0.005f &&
        std::abs(m_strokeWidthPx - req.strokeWidthPx) <= 0.05f &&
        std::abs(m_cornerRadiusPx - req.cornerRadiusPx) <= 0.25f &&
        std::abs(m_opacityScale - req.opacityScale) <= 0.01f &&
        sameColor(m_color, req.color)) {
        syncOwnerPosition(req.ownerHwnd, req.pinScreenRect);
        return;
    }

    m_ownerHwnd = req.ownerHwnd;
    m_pinScreenRect = req.pinScreenRect;
    m_dpiScale = req.dpiScale;
    m_strokeWidthPx = req.strokeWidthPx;
    m_cornerRadiusPx = req.cornerRadiusPx;
    m_opacityScale = req.opacityScale;
    m_color = req.color;
    m_visible = true;

    if (wantRounded) {
        renderRoundedRingMode(req);
    } else {
        renderStripMode(req);
    }
}

void PinBorderChromeWindow::syncOwnerPosition(HWND ownerHwnd, const RECT& pinScreenRect) {
    if (!m_visible || !ownerHwnd || m_ownerHwnd != ownerHwnd) {
        return;
    }
    const int newW = pinScreenRect.right - pinScreenRect.left;
    const int newH = pinScreenRect.bottom - pinScreenRect.top;
    const int oldW = m_pinScreenRect.right - m_pinScreenRect.left;
    const int oldH = m_pinScreenRect.bottom - m_pinScreenRect.top;

    if (newW <= 0 || newH <= 0) {
        hide();
        return;
    }
    if (newW != oldW || newH != oldH) {
        PinBorderChromeRequest req{};
        req.ownerHwnd = ownerHwnd;
        req.pinScreenRect = pinScreenRect;
        req.dpiScale = m_dpiScale;
        req.strokeWidthPx = m_strokeWidthPx;
        req.cornerRadiusPx = m_cornerRadiusPx;
        req.opacityScale = m_opacityScale;
        req.color = m_color;
        showOrUpdate(req);
        return;
    }

    m_pinScreenRect = pinScreenRect;
    const UINT swpFlags = SWP_NOSIZE | SWP_NOACTIVATE | (m_suspendedForCapture ? 0u : SWP_SHOWWINDOW);
    if (m_usingRoundedRing) {
        if (m_roundedRing.hwnd && IsWindow(m_roundedRing.hwnd)) {
            const RECT ringRect{
                pinScreenRect.left - m_bandPx,
                pinScreenRect.top - m_bandPx,
                pinScreenRect.right + m_bandPx,
                pinScreenRect.bottom + m_bandPx
            };
            m_roundedRing.screenRect = ringRect;
            SetWindowPos(m_roundedRing.hwnd, HWND_TOPMOST,
                         ringRect.left, ringRect.top, 0, 0, swpFlags);
        }
        return;
    }

    const auto geom = computeStripGeometry(pinScreenRect, m_strokeWidthPx, m_dpiScale);
    HDWP hdwp = BeginDeferWindowPos(4);
    for (size_t i = 0; i < m_strips.size(); ++i) {
        m_strips[i].screenRect = geom.strips[i];
        if (!m_strips[i].hwnd || !IsWindow(m_strips[i].hwnd)) continue;
        if (hdwp) {
            hdwp = DeferWindowPos(
                hdwp, m_strips[i].hwnd, HWND_TOPMOST,
                geom.strips[i].left, geom.strips[i].top, 0, 0, swpFlags);
        } else {
            SetWindowPos(
                m_strips[i].hwnd, HWND_TOPMOST,
                geom.strips[i].left, geom.strips[i].top, 0, 0, swpFlags);
        }
    }
    if (hdwp) {
        EndDeferWindowPos(hdwp);
    }
}

void PinBorderChromeWindow::hideIfOwnedBy(HWND ownerHwnd) noexcept {
    if (m_ownerHwnd == ownerHwnd) {
        hide();
    }
}

void PinBorderChromeWindow::hide() noexcept {
    m_visible = false;
    m_ownerHwnd = nullptr;
    m_pinScreenRect = {};
    m_suspendedForCapture = false;
    for (auto& slot : m_strips) {
        hideSlot(slot);
    }
    hideSlot(m_roundedRing);
}

void PinBorderChromeWindow::shutdown() noexcept {
    m_visible = false;
    m_ownerHwnd = nullptr;
    m_suspendedForCapture = false;
    for (auto& slot : m_strips) {
        destroySlot(slot);
    }
    destroySlot(m_roundedRing);
    if (s_classRegistered) {
        UnregisterClassW(kBorderChromeWndClass, currentModuleInstance());
        s_classRegistered = false;
    }
}

void PinBorderChromeWindow::suspendForCapture() noexcept {
    if (!m_visible || m_captureExcluded || m_suspendedForCapture) {
        return;
    }
    m_suspendedForCapture = true;
    if (m_usingRoundedRing) {
        if (m_roundedRing.hwnd && IsWindow(m_roundedRing.hwnd)) {
            ShowWindow(m_roundedRing.hwnd, SW_HIDE);
        }
    } else {
        for (auto& slot : m_strips) {
            if (slot.hwnd && IsWindow(slot.hwnd)) {
                ShowWindow(slot.hwnd, SW_HIDE);
            }
        }
    }
}

void PinBorderChromeWindow::resumeAfterCapture() noexcept {
    if (!m_suspendedForCapture) return;
    m_suspendedForCapture = false;
    if (!m_visible) return;
    if (m_usingRoundedRing) {
        if (m_roundedRing.hwnd && IsWindow(m_roundedRing.hwnd)) {
            ShowWindow(m_roundedRing.hwnd, SW_SHOWNOACTIVATE);
        }
    } else {
        for (auto& slot : m_strips) {
            if (slot.hwnd && IsWindow(slot.hwnd)) {
                ShowWindow(slot.hwnd, SW_SHOWNOACTIVATE);
            }
        }
    }
}

HWND PinBorderChromeWindow::activeWindowForTest(int stripIndex) const noexcept {
    if (!m_visible) return nullptr;
    if (m_usingRoundedRing) return m_roundedRing.hwnd;
    if (stripIndex < 0 || stripIndex >= static_cast<int>(m_strips.size())) return nullptr;
    return m_strips[static_cast<size_t>(stripIndex)].hwnd;
}

RECT PinBorderChromeWindow::activeStripRectForTest(int stripIndex) const noexcept {
    if (!m_visible) return RECT{};
    if (m_usingRoundedRing) return m_roundedRing.screenRect;
    if (stripIndex < 0 || stripIndex >= static_cast<int>(m_strips.size())) return RECT{};
    return m_strips[static_cast<size_t>(stripIndex)].screenRect;
}

LRESULT CALLBACK PinBorderChromeWindow::wndProc(HWND hwnd, UINT msg, WPARAM wParam, LPARAM lParam) {
    switch (msg) {
        case WM_MOUSEACTIVATE:
            return MA_NOACTIVATE;
        case WM_NCHITTEST:
            return HTTRANSPARENT;
        default:
            return DefWindowProcW(hwnd, msg, wParam, lParam);
    }
}

} // namespace tools3000::capture

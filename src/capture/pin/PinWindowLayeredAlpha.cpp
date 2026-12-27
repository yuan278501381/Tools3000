// ─────────────────────────────────────────────────────────────────────────────
// PinWindowLayeredAlpha.cpp — 透明 PNG 贴图 Per-Pixel Alpha 分层表面与双模渲染管理
//
// 职责:
//   1. 检测源图是否包含真实透明像素（4 通道且存在 alpha < 255）；
//   2. 为透明贴图管理 32 位 top-down DIBSection + 内存 DC 离屏表面；
//   3. 非穿透态对全透明像素施加 (0,0,0,1) 可命中保底并通过 UpdateLayeredWindow 提交；
//   4. 统一调度双模（ID2D1HwndRenderTarget / ID2D1DCRenderTarget）的缩放、透明与资源释放。
//
// 版权声明: Copyright (c) 2026 Yy1 (yuan278501381). All rights reserved.
// ─────────────────────────────────────────────────────────────────────────────

#include "capture/pin/PinWindow.h"
#include "core/utils/SharedGpuContext.h"
#include "capture/pin/PinAlphaUtils.h"

#include <algorithm>
#include <cmath>
#include <cstring>

namespace tools3000::capture {

bool PinWindow::imageHasRealTransparency(const cv::Mat& image) noexcept {
    return PinAlphaUtils::imageHasRealTransparency(image);
}

void PinWindow::applyTransparentHitTestAlphaFloor(uint32_t* bgraPixels, size_t pixelCount) noexcept {
    PinAlphaUtils::applyTransparentHitTestAlphaFloor(bgraPixels, pixelCount);
}

void PinWindow::releaseLayeredSurface() noexcept {
    if (m_layeredMemDc) {
        if (m_layeredOldBmp) {
            SelectObject(m_layeredMemDc, m_layeredOldBmp);
            m_layeredOldBmp = nullptr;
        }
        DeleteDC(m_layeredMemDc);
        m_layeredMemDc = nullptr;
    }
    if (m_layeredDib) {
        DeleteObject(m_layeredDib);
        m_layeredDib = nullptr;
    }
    m_layeredBits = nullptr;
    m_layeredWidth = 0;
    m_layeredHeight = 0;
    m_layeredSurfaceReady = false;
}

bool PinWindow::ensureLayeredSurface(UINT width, UINT height) {
    const UINT safeW = (std::max)(1u, width);
    const UINT safeH = (std::max)(1u, height);
    if (m_layeredMemDc && m_layeredDib && m_layeredBits &&
        m_layeredWidth == safeW && m_layeredHeight == safeH) {
        return true;
    }
    releaseLayeredSurface();

    HDC screenDc = GetDC(nullptr);
    if (!screenDc) return false;
    HDC memDc = CreateCompatibleDC(screenDc);
    ReleaseDC(nullptr, screenDc);
    if (!memDc) return false;

    BITMAPINFO bmi{};
    bmi.bmiHeader.biSize = sizeof(BITMAPINFOHEADER);
    bmi.bmiHeader.biWidth = static_cast<LONG>(safeW);
    bmi.bmiHeader.biHeight = -static_cast<LONG>(safeH); // top-down 32bpp BGRA
    bmi.bmiHeader.biPlanes = 1;
    bmi.bmiHeader.biBitCount = 32;
    bmi.bmiHeader.biCompression = BI_RGB;

    void* bits = nullptr;
    HBITMAP dib = CreateDIBSection(memDc, &bmi, DIB_RGB_COLORS, &bits, nullptr, 0);
    if (!dib || !bits) {
        if (dib) DeleteObject(dib);
        DeleteDC(memDc);
        return false;
    }
    HGDIOBJ oldBmp = SelectObject(memDc, dib);
    m_layeredMemDc = memDc;
    m_layeredDib = dib;
    m_layeredOldBmp = oldBmp;
    m_layeredBits = bits;
    m_layeredWidth = safeW;
    m_layeredHeight = safeH;
    m_layeredSurfaceReady = false;
    return true;
}

bool PinWindow::presentLayeredSurface() {
    if (!m_usePerPixelAlpha || !m_hwnd || !IsWindow(m_hwnd) || !m_layeredMemDc || !m_layeredSurfaceReady) {
        return false;
    }
    SIZE wndSz{static_cast<LONG>(m_layeredWidth), static_cast<LONG>(m_layeredHeight)};
    POINT ptSrc{0, 0};
    BLENDFUNCTION bf{};
    bf.BlendOp = AC_SRC_OVER;
    bf.BlendFlags = 0;
    bf.SourceConstantAlpha = m_zoomStageActive
        ? 0
        : static_cast<BYTE>(std::clamp(m_opacity * 255.0f, 10.0f, 255.0f));
    bf.AlphaFormat = AC_SRC_ALPHA;
    return UpdateLayeredWindow(m_hwnd, nullptr, nullptr, &wndSz, m_layeredMemDc, &ptSrc, 0, &bf, ULW_ALPHA) != FALSE;
}

void PinWindow::applyLayeredOpacity() {
    if (!m_hwnd) return;
    if (m_usePerPixelAlpha) {
        if (!presentLayeredSurface()) {
            InvalidateRect(m_hwnd, nullptr, FALSE);
        }
        return;
    }
    if (m_zoomStageActive) {
        SetLayeredWindowAttributes(m_hwnd, 0, 0, LWA_ALPHA);
        return;
    }
    BYTE alpha = static_cast<BYTE>(std::clamp(m_opacity * 255.0f, 10.0f, 255.0f));
    SetLayeredWindowAttributes(m_hwnd, 0, alpha, LWA_ALPHA);
}

void PinWindow::resizeRenderTarget(UINT width, UINT height) {
    const UINT safeW = (std::max)(1u, width);
    const UINT safeH = (std::max)(1u, height);
    if (m_usePerPixelAlpha) {
        if (m_layeredWidth != safeW || m_layeredHeight != safeH) {
            m_layeredSurfaceReady = false;
        }
        return;
    }
    if (m_hwndRenderTarget) {
        const UINT32 maxRt = (std::max)(256u, m_hwndRenderTarget->GetMaximumBitmapSize());
        m_hwndRenderTarget->Resize(D2D1::SizeU((std::min)(safeW, maxRt), (std::min)(safeH, maxRt)));
    }
}

void PinWindow::resetRenderTargets() noexcept {
    if (m_hwndRenderTarget) {
        (void)m_hwndRenderTarget->Resize(D2D1::SizeU(1, 1));
    }
    m_renderTarget.Reset();
    m_hwndRenderTarget.Reset();
    m_dcRenderTarget.Reset();
    releaseLayeredSurface();
}

bool PinWindow::ensurePrimaryRenderTarget(UINT targetW, UINT targetH) {
    if (!m_d2dFactory) {
        if (FAILED(tools3000::core::gpu::acquireSharedD2DFactory(m_d2dFactory.GetAddressOf()))) {
            return false;
        }
    }
    if (!m_renderTarget) {
        auto rtProps = D2D1::RenderTargetProperties(
            D2D1_RENDER_TARGET_TYPE_DEFAULT,
            D2D1::PixelFormat(DXGI_FORMAT_B8G8R8A8_UNORM, D2D1_ALPHA_MODE_PREMULTIPLIED),
            96.0f, 96.0f
        );
        if (m_usePerPixelAlpha) {
            HRESULT hr = m_d2dFactory->CreateDCRenderTarget(&rtProps, m_dcRenderTarget.GetAddressOf());
            if (FAILED(hr) || !m_dcRenderTarget) {
                auto swProps = D2D1::RenderTargetProperties(
                    D2D1_RENDER_TARGET_TYPE_SOFTWARE,
                    D2D1::PixelFormat(DXGI_FORMAT_B8G8R8A8_UNORM, D2D1_ALPHA_MODE_PREMULTIPLIED),
                    96.0f, 96.0f
                );
                hr = m_d2dFactory->CreateDCRenderTarget(&swProps, m_dcRenderTarget.GetAddressOf());
                if (FAILED(hr) || !m_dcRenderTarget) return false;
            }
            m_renderTarget = m_dcRenderTarget;
            m_renderTarget->SetDpi(96.0f, 96.0f);
            return true;
        }
        // DXGI 硬件交换链单边上限为 16384；若超长贴图窗口超过硬件交换链上限则钳制后备缓冲或回退软件渲染目标
        constexpr UINT kSafeInitMaxRtDim = 16384u;
        auto hwndProps = D2D1::HwndRenderTargetProperties(
            m_hwnd,
            D2D1::SizeU((std::min)(targetW, kSafeInitMaxRtDim), (std::min)(targetH, kSafeInitMaxRtDim)),
            D2D1_PRESENT_OPTIONS_IMMEDIATELY
        );
        HRESULT hr = m_d2dFactory->CreateHwndRenderTarget(rtProps, hwndProps, m_hwndRenderTarget.GetAddressOf());
        if (FAILED(hr)) {
            auto swProps = D2D1::RenderTargetProperties(
                D2D1_RENDER_TARGET_TYPE_SOFTWARE,
                D2D1::PixelFormat(DXGI_FORMAT_B8G8R8A8_UNORM, D2D1_ALPHA_MODE_PREMULTIPLIED),
                96.0f, 96.0f
            );
            hr = m_d2dFactory->CreateHwndRenderTarget(swProps, hwndProps, m_hwndRenderTarget.GetAddressOf());
            if (FAILED(hr)) return false;
        }
        m_renderTarget = m_hwndRenderTarget;
        m_renderTarget->SetDpi(96.0f, 96.0f);
        return true;
    }
    m_renderTarget->SetDpi(96.0f, 96.0f);
    resizeRenderTarget(targetW, targetH);
    return true;
}

}  // namespace tools3000::capture

// ─────────────────────────────────────────────────────────────────────────────
// DragCursorUtils.cpp — 高分屏自适应现代抓取手形光标 (grab / grabbing) 实现
// ─────────────────────────────────────────────────────────────────────────────

#include "core/utils/DragCursorUtils.h"
#include "core/utils/DpiUtils.h"

#include <d2d1.h>
#include "core/utils/SharedGpuContext.h"
#include <wrl/client.h>

#include <algorithm>
#include <cmath>
#include <cstdint>
#include <cstring>
#include <mutex>
#include <unordered_map>

using Microsoft::WRL::ComPtr;

namespace tools3000::core {

namespace {

constexpr float kLogicalGrid = 24.0f;

std::mutex g_cursorCacheMutex;
std::unordered_map<uint32_t, HCURSOR> g_cursorCache;

uint32_t makeCacheKey(bool grabbing, int pixelSize) noexcept {
    return (static_cast<uint32_t>(pixelSize) << 1) | (grabbing ? 1u : 0u);
}

ComPtr<ID2D1PathGeometry> buildOpenHandGeometry(ID2D1Factory* factory, float scale) {
    ComPtr<ID2D1PathGeometry> geo;
    if (!factory || FAILED(factory->CreatePathGeometry(&geo)) || !geo) {
        return nullptr;
    }
    ComPtr<ID2D1GeometrySink> sink;
    if (FAILED(geo->Open(&sink)) || !sink) {
        return nullptr;
    }

    auto pt = [scale](float x, float y) noexcept -> D2D1_POINT_2F {
        return D2D1::Point2F(x * scale, y * scale);
    };

    // 24x24 经典现代桌面张开手 (grab) 矢量轮廓：
    // 拇指自然斜伸 + 食/中/无名/小指错落圆润挺立 + 饱满手掌，视觉对齐 Slint/Chromium grab 光标
    sink->BeginFigure(pt(7.8f, 19.6f), D2D1_FIGURE_BEGIN_FILLED);
    // 左手腕外缘上行至拇指根部
    sink->AddBezier(D2D1::BezierSegment(pt(6.6f, 18.4f), pt(5.8f, 16.9f), pt(5.0f, 15.3f)));
    // 拇指外缘与圆润指尖
    sink->AddBezier(D2D1::BezierSegment(pt(3.7f, 13.4f), pt(3.5f, 12.1f), pt(4.5f, 11.4f)));
    sink->AddBezier(D2D1::BezierSegment(pt(5.5f, 10.8f), pt(6.5f, 11.6f), pt(7.2f, 12.6f)));
    // 食指外缘与圆润指顶
    sink->AddLine(pt(7.2f, 6.4f));
    sink->AddBezier(D2D1::BezierSegment(pt(7.2f, 5.1f), pt(9.5f, 5.1f), pt(9.5f, 6.4f)));
    // 食指与中指指缝
    sink->AddLine(pt(9.5f, 10.2f));
    sink->AddLine(pt(9.7f, 10.2f));
    // 中指（最高）
    sink->AddLine(pt(9.7f, 5.2f));
    sink->AddBezier(D2D1::BezierSegment(pt(9.7f, 3.8f), pt(12.2f, 3.8f), pt(12.2f, 5.2f)));
    // 中指与无名指指缝
    sink->AddLine(pt(12.2f, 10.1f));
    sink->AddLine(pt(12.4f, 10.1f));
    // 无名指
    sink->AddLine(pt(12.4f, 5.8f));
    sink->AddBezier(D2D1::BezierSegment(pt(12.4f, 4.5f), pt(14.8f, 4.5f), pt(14.8f, 5.8f)));
    // 无名指与小指指缝
    sink->AddLine(pt(14.8f, 10.6f));
    sink->AddLine(pt(15.0f, 10.6f));
    // 小指
    sink->AddLine(pt(15.0f, 7.5f));
    sink->AddBezier(D2D1::BezierSegment(pt(15.0f, 6.3f), pt(17.3f, 6.3f), pt(17.3f, 7.6f)));
    // 右手掌外缘平滑下弧收拢至手腕底部
    sink->AddLine(pt(17.3f, 13.7f));
    sink->AddBezier(D2D1::BezierSegment(pt(17.3f, 16.6f), pt(16.2f, 18.6f), pt(14.7f, 19.6f)));
    sink->AddBezier(D2D1::BezierSegment(pt(12.8f, 20.1f), pt(9.7f, 20.1f), pt(7.8f, 19.6f)));
    sink->EndFigure(D2D1_FIGURE_END_CLOSED);

    if (FAILED(sink->Close())) {
        return nullptr;
    }
    return geo;
}

ComPtr<ID2D1PathGeometry> buildClosedHandGeometry(ID2D1Factory* factory, float scale) {
    ComPtr<ID2D1PathGeometry> geo;
    if (!factory || FAILED(factory->CreatePathGeometry(&geo)) || !geo) {
        return nullptr;
    }
    ComPtr<ID2D1GeometrySink> sink;
    if (FAILED(geo->Open(&sink)) || !sink) {
        return nullptr;
    }

    auto pt = [scale](float x, float y) noexcept -> D2D1_POINT_2F {
        return D2D1::Point2F(x * scale, y * scale);
    };

    // 24x24 经典现代桌面握紧抓手 (grabbing) 矢量轮廓：
    // 拇指轻扣 + 四指弯曲紧凑并拢，重心沉稳，一眼传达「正在抓取移动」
    sink->BeginFigure(pt(8.0f, 19.0f), D2D1_FIGURE_BEGIN_FILLED);
    // 左手掌外缘与收拢的拇指
    sink->AddBezier(D2D1::BezierSegment(pt(6.6f, 17.8f), pt(5.7f, 16.0f), pt(5.3f, 13.9f)));
    sink->AddBezier(D2D1::BezierSegment(pt(4.8f, 12.1f), pt(5.3f, 10.6f), pt(6.5f, 10.6f)));
    sink->AddBezier(D2D1::BezierSegment(pt(7.2f, 10.6f), pt(7.6f, 11.2f), pt(7.8f, 12.0f)));
    // 弯曲食指指节
    sink->AddLine(pt(7.8f, 9.2f));
    sink->AddBezier(D2D1::BezierSegment(pt(7.8f, 7.6f), pt(10.2f, 7.6f), pt(10.2f, 9.2f)));
    // 弯曲中指指节
    sink->AddBezier(D2D1::BezierSegment(pt(10.2f, 7.1f), pt(12.7f, 7.1f), pt(12.7f, 8.9f)));
    // 弯曲无名指指节
    sink->AddBezier(D2D1::BezierSegment(pt(12.7f, 7.5f), pt(15.1f, 7.5f), pt(15.1f, 9.3f)));
    // 弯曲小指指节
    sink->AddBezier(D2D1::BezierSegment(pt(15.1f, 8.3f), pt(17.4f, 8.4f), pt(17.4f, 10.2f)));
    // 右手掌饱满下弧至手腕底部
    sink->AddLine(pt(17.4f, 13.9f));
    sink->AddBezier(D2D1::BezierSegment(pt(17.4f, 16.5f), pt(16.2f, 18.2f), pt(14.7f, 19.0f)));
    sink->AddBezier(D2D1::BezierSegment(pt(12.8f, 19.5f), pt(9.8f, 19.5f), pt(8.0f, 19.0f)));
    sink->EndFigure(D2D1_FIGURE_END_CLOSED);

    if (FAILED(sink->Close())) {
        return nullptr;
    }
    return geo;
}

HCURSOR createGrabCursorBitmap(bool grabbing, int pixelSize) noexcept {
    if (pixelSize < 16 || pixelSize > 128) {
        return nullptr;
    }

    ComPtr<ID2D1Factory> d2dFactory;
    if (FAILED(tools3000::core::gpu::acquireSharedD2DFactory(d2dFactory.GetAddressOf())) || !d2dFactory) {
        return nullptr;
    }

    HDC screenDc = GetDC(nullptr);
    if (!screenDc) {
        return nullptr;
    }

    HDC memDc = CreateCompatibleDC(screenDc);
    BITMAPV5HEADER bi{};
    bi.bV5Size = sizeof(BITMAPV5HEADER);
    bi.bV5Width = pixelSize;
    bi.bV5Height = -pixelSize;  // Top-down 32-bit BGRA
    bi.bV5Planes = 1;
    bi.bV5BitCount = 32;
    bi.bV5Compression = BI_BITFIELDS;
    bi.bV5RedMask = 0x00FF0000;
    bi.bV5GreenMask = 0x0000FF00;
    bi.bV5BlueMask = 0x000000FF;
    bi.bV5AlphaMask = 0xFF000000;

    void* bits = nullptr;
    HBITMAP colorBmp = CreateDIBSection(
        screenDc,
        reinterpret_cast<const BITMAPINFO*>(&bi),
        DIB_RGB_COLORS,
        &bits,
        nullptr,
        0);
    ReleaseDC(nullptr, screenDc);

    if (!memDc || !colorBmp || !bits) {
        if (colorBmp) DeleteObject(colorBmp);
        if (memDc) DeleteDC(memDc);
        return nullptr;
    }

    std::memset(bits, 0, static_cast<size_t>(pixelSize) * static_cast<size_t>(pixelSize) * 4u);
    HGDIOBJ oldBmp = SelectObject(memDc, colorBmp);

    bool drawOk = false;
    {
        const D2D1_RENDER_TARGET_PROPERTIES rtProps = D2D1::RenderTargetProperties(
            D2D1_RENDER_TARGET_TYPE_SOFTWARE,
            D2D1::PixelFormat(DXGI_FORMAT_B8G8R8A8_UNORM, D2D1_ALPHA_MODE_PREMULTIPLIED));
        ComPtr<ID2D1DCRenderTarget> rt;
        RECT bindRc{0, 0, pixelSize, pixelSize};
        if (SUCCEEDED(d2dFactory->CreateDCRenderTarget(&rtProps, rt.GetAddressOf())) &&
            rt && SUCCEEDED(rt->BindDC(memDc, &bindRc))) {
            rt->SetDpi(96.0f, 96.0f);
            rt->SetAntialiasMode(D2D1_ANTIALIAS_MODE_PER_PRIMITIVE);

            const float scale = static_cast<float>(pixelSize) / kLogicalGrid;
            ComPtr<ID2D1PathGeometry> handGeo = grabbing
                ? buildClosedHandGeometry(d2dFactory.Get(), scale)
                : buildOpenHandGeometry(d2dFactory.Get(), scale);

            ComPtr<ID2D1SolidColorBrush> shadowBrush;
            ComPtr<ID2D1SolidColorBrush> fillBrush;
            ComPtr<ID2D1SolidColorBrush> strokeBrush;
            ComPtr<ID2D1StrokeStyle> roundStroke;
            const D2D1_STROKE_STYLE_PROPERTIES strokeProps = D2D1::StrokeStyleProperties(
                D2D1_CAP_STYLE_ROUND,
                D2D1_CAP_STYLE_ROUND,
                D2D1_CAP_STYLE_ROUND,
                D2D1_LINE_JOIN_ROUND);
            d2dFactory->CreateStrokeStyle(strokeProps, nullptr, 0, roundStroke.GetAddressOf());
            rt->CreateSolidColorBrush(D2D1::ColorF(0.0f, 0.0f, 0.0f, 0.24f), shadowBrush.GetAddressOf());
            rt->CreateSolidColorBrush(D2D1::ColorF(1.0f, 1.0f, 1.0f, 1.0f), fillBrush.GetAddressOf());
            rt->CreateSolidColorBrush(D2D1::ColorF(17.0f / 255.0f, 24.0f / 255.0f, 39.0f / 255.0f, 1.0f), strokeBrush.GetAddressOf());

            if (handGeo && shadowBrush && fillBrush && strokeBrush) {
                const float outlineW = (std::max)(1.05f, 1.15f * scale);
                const float seamW = (std::max)(0.9f, 0.98f * scale);

                rt->BeginDraw();
                rt->Clear(D2D1::ColorF(0, 0, 0, 0));

                // 1. 柔和外投影（浅/深色背景双适配，保持边缘纤细锐利）
                rt->SetTransform(D2D1::Matrix3x2F::Translation(0.0f, 0.75f * scale));
                rt->FillGeometry(handGeo.Get(), shadowBrush.Get());
                rt->DrawGeometry(handGeo.Get(), shadowBrush.Get(), outlineW + 0.35f * scale, roundStroke.Get());

                // 2. 纯白手掌主体 + 炭黑锐利描边
                rt->SetTransform(D2D1::Matrix3x2F::Identity());
                rt->FillGeometry(handGeo.Get(), fillBrush.Get());
                rt->DrawGeometry(handGeo.Get(), strokeBrush.Get(), outlineW, roundStroke.Get());

                // 3. 精致指缝短刻痕（提升辨识度与立体层次）
                if (grabbing) {
                    rt->DrawLine(D2D1::Point2F(10.2f * scale, 9.4f * scale), D2D1::Point2F(10.2f * scale, 12.2f * scale), strokeBrush.Get(), seamW, roundStroke.Get());
                    rt->DrawLine(D2D1::Point2F(12.7f * scale, 9.2f * scale), D2D1::Point2F(12.7f * scale, 12.1f * scale), strokeBrush.Get(), seamW, roundStroke.Get());
                    rt->DrawLine(D2D1::Point2F(15.1f * scale, 9.6f * scale), D2D1::Point2F(15.1f * scale, 12.2f * scale), strokeBrush.Get(), seamW, roundStroke.Get());
                } else {
                    rt->DrawLine(D2D1::Point2F(9.6f * scale, 10.0f * scale), D2D1::Point2F(9.6f * scale, 12.4f * scale), strokeBrush.Get(), seamW, roundStroke.Get());
                    rt->DrawLine(D2D1::Point2F(12.3f * scale, 9.9f * scale), D2D1::Point2F(12.3f * scale, 12.4f * scale), strokeBrush.Get(), seamW, roundStroke.Get());
                    rt->DrawLine(D2D1::Point2F(14.9f * scale, 10.4f * scale), D2D1::Point2F(14.9f * scale, 12.6f * scale), strokeBrush.Get(), seamW, roundStroke.Get());
                }

                drawOk = SUCCEEDED(rt->EndDraw());
            }
        }
    }

    SelectObject(memDc, oldBmp);
    DeleteDC(memDc);

    HCURSOR result = nullptr;
    if (drawOk) {
        // 将 Direct2D 预乘 BGRA 反预乘为 Win32 CreateIconIndirect 标准的 Straight BGRA
        auto* px = static_cast<uint8_t*>(bits);
        const size_t pixelCount = static_cast<size_t>(pixelSize) * static_cast<size_t>(pixelSize);
        for (size_t i = 0; i < pixelCount; ++i) {
            const uint8_t a = px[i * 4 + 3];
            if (a > 0 && a < 255) {
                for (size_t ch = 0; ch < 3; ++ch) {
                    const uint32_t unpre = (static_cast<uint32_t>(px[i * 4 + ch]) * 255u + (a / 2u)) / a;
                    px[i * 4 + ch] = static_cast<uint8_t>((std::min)(255u, unpre));
                }
            }
        }

        // 全零 1-bit Mask：让 Windows 完全依据 32-bit Alpha 通道做平滑半透明合成
        HBITMAP maskBmp = CreateBitmap(pixelSize, pixelSize, 1, 1, nullptr);
        if (maskBmp) {
            ICONINFO ii{};
            ii.fIcon = FALSE;  // FALSE = Cursor
            ii.xHotspot = static_cast<DWORD>(std::lround(pixelSize * 0.48f));
            ii.yHotspot = static_cast<DWORD>(std::lround(pixelSize * (grabbing ? 0.50f : 0.46f)));
            ii.hbmMask = maskBmp;
            ii.hbmColor = colorBmp;
            result = reinterpret_cast<HCURSOR>(CreateIconIndirect(&ii));
            DeleteObject(maskBmp);
        }
    }

    DeleteObject(colorBmp);
    return result;
}

}  // namespace

int DragCursorUtils::resolveCursorPixelSize(float dpiScale) noexcept {
    const float clampedScale = std::clamp(dpiScale, 0.75f, 3.0f);
    int px = static_cast<int>(std::lround(28.0f * clampedScale));
    if (px % 2 != 0) {
        ++px;
    }
    return std::clamp(px, 24, 64);
}

HCURSOR DragCursorUtils::getGrabCursor(bool grabbing, float dpiScale) noexcept {
    const int pixelSize = resolveCursorPixelSize(dpiScale);
    const uint32_t key = makeCacheKey(grabbing, pixelSize);
    {
        std::lock_guard lock(g_cursorCacheMutex);
        if (const auto it = g_cursorCache.find(key); it != g_cursorCache.end() && it->second != nullptr) {
            return it->second;
        }
    }

    HCURSOR created = createGrabCursorBitmap(grabbing, pixelSize);
    if (!created) {
        return LoadCursorW(nullptr, IDC_SIZEALL);
    }

    std::lock_guard lock(g_cursorCacheMutex);
    auto [it, inserted] = g_cursorCache.emplace(key, created);
    if (!inserted) {
        DestroyCursor(created);
        return it->second;
    }
    return created;
}

HCURSOR DragCursorUtils::getGrabCursorForWindow(HWND hwnd, bool grabbing) noexcept {
    const float scale = (hwnd && IsWindow(hwnd))
        ? tools3000::core::dpi::scaleForWindow(hwnd)
        : 1.0f;
    return getGrabCursor(grabbing, scale);
}

void DragCursorUtils::clearCache() noexcept {
    std::lock_guard lock(g_cursorCacheMutex);
    for (auto& [key, cursor] : g_cursorCache) {
        if (cursor) {
            DestroyCursor(cursor);
        }
    }
    g_cursorCache.clear();
}

}  // namespace tools3000::core

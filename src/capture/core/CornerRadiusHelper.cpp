// ─────────────────────────────────────────────────────────────────────────────
// CornerRadiusHelper.cpp — 跨选区/美化外壳/矩形标注通用圆角手柄交互框架实现
// ─────────────────────────────────────────────────────────────────────────────

#include "capture/core/CornerRadiusHelper.h"
#include "core/i18n/UiI18n.h"
#include <d2d1.h>
#include "core/utils/SharedGpuContext.h"
#include <wrl/client.h>
#include <cstdint>
#include <cstring>
#include <format>
#include <unordered_map>

namespace tools3000::capture {

bool CornerRadiusHelper::canShowHandles(float width, float height, float scale, float minDimension) {
    const float threshold = minDimension * (scale > 0.0f ? scale : 1.0f);
    return width >= threshold && height >= threshold;
}

float CornerRadiusHelper::calculateOffsetForPixelRadius(
    float actualRadiusPx, float width, float height, float uiScale,
    float minOffsetLogical, float baseMinLogical) {
    const float s = (uiScale > 0.0f ? uiScale : 1.0f);
    const float clampedRadiusPx = (std::max)(0.0f, actualRadiusPx);
    const float minDimension = (std::min)(width, height);
    const float maxOffset = minDimension * 0.40f;
    const float minOffset = minOffsetLogical * s;
    const float baseOffset = (std::max)(baseMinLogical * s, clampedRadiusPx + 8.0f * s);

    if (maxOffset < minOffset) {
        return (std::max)(1.0f, maxOffset);
    }
    return std::clamp(baseOffset, minOffset, maxOffset);
}

float CornerRadiusHelper::calculateOffset(float cornerRadius, float width, float height, float scale,
                                         float minOffsetLogical, float baseMinLogical) {
    const float s = (scale > 0.0f ? scale : 1.0f);
    return calculateOffsetForPixelRadius(cornerRadius * s, width, height, s, minOffsetLogical, baseMinLogical);
}

std::vector<CornerHandle> CornerRadiusHelper::getCornerHandlesForPixelRadius(
    float left, float top, float right, float bottom,
    float actualRadiusPx, float uiScale, bool singlePrimaryCorner)
{
    const float w = right - left;
    const float h = bottom - top;
    const float offset = calculateOffsetForPixelRadius(actualRadiusPx, w, h, uiScale);

    std::vector<CornerHandle> handles;
    handles.reserve(singlePrimaryCorner ? 1 : 4);

    // 0: 左上角 LT (主控制手柄)
    handles.push_back({
        left + offset,
        top + offset,
        0.70710678f,
        0.70710678f,
        0
    });

    if (singlePrimaryCorner) {
        return handles;
    }

    // 1: 右上角 RT
    handles.push_back({
        right - offset,
        top + offset,
        -0.70710678f,
        0.70710678f,
        1
    });

    // 2: 右下角 RB
    handles.push_back({
        right - offset,
        bottom - offset,
        -0.70710678f,
        -0.70710678f,
        2
    });

    // 3: 左下角 LB
    handles.push_back({
        left + offset,
        bottom - offset,
        0.70710678f,
        -0.70710678f,
        3
    });

    return handles;
}

std::vector<CornerHandle> CornerRadiusHelper::getCornerHandles(
    float left, float top, float right, float bottom,
    float cornerRadius, float scale, bool singlePrimaryCorner)
{
    const float s = (scale > 0.0f ? scale : 1.0f);
    return getCornerHandlesForPixelRadius(left, top, right, bottom, cornerRadius * s, s, singlePrimaryCorner);
}

CornerProximityState CornerRadiusHelper::evaluateProximity(
    const std::vector<CornerHandle>& handles,
    float cursorX, float cursorY,
    float scale,
    bool isDragging,
    int dragCornerIndex,
    float dragStartX,
    float dragStartY) noexcept
{
    CornerProximityState result{};
    if (handles.empty()) {
        return result;
    }

    const float s = (scale > 0.0f ? scale : 1.0f);
    const int count = static_cast<int>(handles.size());

    if (isDragging) {
        if (dragCornerIndex >= 0 && dragCornerIndex < count) {
            result.activeCornerIndex = dragCornerIndex;
        } else {
            float minD = 1e9f;
            for (int i = 0; i < count; ++i) {
                const float d = std::hypot(dragStartX - handles[i].x, dragStartY - handles[i].y);
                if (d < minD) {
                    minD = d;
                    result.activeCornerIndex = i;
                }
            }
        }
        result.visibilityAlpha = 1.0f;
        result.isDirectHover = true;
        return result;
    }

    const float revealR = kProximityRevealRadiusLogical * s;
    const float directR = kDirectHoverRadiusLogical * s;

    float minD = 1e9f;
    int nearestIdx = -1;
    for (int i = 0; i < count; ++i) {
        const float d = std::hypot(cursorX - handles[i].x, cursorY - handles[i].y);
        if (d <= revealR && d < minD) {
            minD = d;
            nearestIdx = i;
        }
    }

    if (nearestIdx < 0) {
        return result; // 远离角部：100% 隐形零噪点
    }

    result.activeCornerIndex = nearestIdx;
    if (minD <= directR) {
        result.visibilityAlpha = 1.0f;
        result.isDirectHover = true;
    } else {
        // 平滑三次 Hermite (smoothstep) 近场渐显曲线，越靠近角部越清晰温润
        const float t = std::clamp((revealR - minD) / (std::max)(1.0f, revealR - directR), 0.0f, 1.0f);
        const float smooth = t * t * (3.0f - 2.0f * t);
        result.visibilityAlpha = 0.22f + 0.78f * smooth;
        result.isDirectHover = false;
    }
    return result;
}

int CornerRadiusHelper::hitTestHandlesForPixelRadius(
    float left, float top, float right, float bottom,
    float actualRadiusPx, float px, float py,
    float uiScale, float hitRadius, bool /*singlePrimaryCorner*/)
{
    // 精准收敛命中热区至四角珍珠微晶锚点本身，彻底消除导轨与胶囊占用选区腹地引发的误触
    const auto handles = getCornerHandlesForPixelRadius(left, top, right, bottom, actualRadiusPx, uiScale, false);
    const float s = (uiScale > 0.0f ? uiScale : 1.0f);
    const float effectiveHitR = (std::max)(kDirectHoverRadiusLogical * s, hitRadius);

    int bestIdx = -1;
    float bestDist = effectiveHitR;
    for (const auto& hnd : handles) {
        const float dist = std::hypot(px - hnd.x, py - hnd.y);
        if (dist <= bestDist) {
            bestDist = dist;
            bestIdx = hnd.cornerIndex;
        }
    }
    return bestIdx;
}

int CornerRadiusHelper::hitTestHandles(
    float left, float top, float right, float bottom,
    float cornerRadius, float px, float py,
    float scale, float hitRadius, bool singlePrimaryCorner)
{
    const float s = (scale > 0.0f ? scale : 1.0f);
    return hitTestHandlesForPixelRadius(left, top, right, bottom, cornerRadius * s, px, py, s, hitRadius, singlePrimaryCorner);
}

float CornerRadiusHelper::calculateDraggedRadius(
    float left, float top, float right, float bottom,
    float dragStartX, float dragStartY,
    float startRadius,
    float currentCursorX, float currentCursorY,
    float maxRadiusLimit,
    int cornerIndex,
    float scale)
{
    const float s = (scale > 0.0f ? scale : 1.0f);
    const float w = right - left;
    const float h = bottom - top;
    const float cx = (left + right) * 0.5f;
    const float cy = (top + bottom) * 0.5f;

    float maxR = ((std::min)(w, h) * 0.5f) / s;
    if (maxRadiusLimit > 0.0f && maxRadiusLimit < maxR) {
        maxR = maxRadiusLimit;
    }

    float signX = 1.0f;
    float signY = 1.0f;
    if (cornerIndex == 0) {
        signX = 1.0f;
        signY = 1.0f;
    } else if (cornerIndex == 1) {
        signX = -1.0f;
        signY = 1.0f;
    } else if (cornerIndex == 2) {
        signX = -1.0f;
        signY = -1.0f;
    } else if (cornerIndex == 3) {
        signX = 1.0f;
        signY = -1.0f;
    } else {
        signX = (dragStartX < cx) ? 1.0f : -1.0f;
        signY = (dragStartY < cy) ? 1.0f : -1.0f;
    }

    const float dx = (currentCursorX - dragStartX) * signX;
    const float dy = (currentCursorY - dragStartY) * signY;
    const float delta = ((dx + dy) * 0.5f) / s;

    return std::clamp(startRadius + delta, 0.0f, maxR);
}

float CornerRadiusHelper::applyIncrementalDrag(
    float currentRadius,
    float dx, float dy,
    float signX, float signY,
    float maxRadius)
{
    const float delta = (dx * signX + dy * signY) * 0.5f;
    return std::clamp(currentRadius + delta, 0.0f, maxRadius);
}

std::wstring CornerRadiusHelper::getToastMessage(CornerRadiusTarget target, float radius, bool isZh) {
    const int rVal = static_cast<int>(std::round(radius));
    const auto lang = tools3000::core::UiI18n::getEffectiveLanguage();
    const bool useDirect = (lang == tools3000::core::UiLanguage::ZhCN || lang == tools3000::core::UiLanguage::EnUS);
    const std::wstring rStr = std::to_wstring(rVal);
    switch (target) {
        case CornerRadiusTarget::Selection:
            return useDirect
                ? (isZh ? std::format(L"选区圆角: {} px", rVal) : std::format(L"Selection Radius: {} px", rVal))
                : tools3000::core::trFmtW(L"选区圆角: {0} px", L"Selection Radius: {0} px", {rStr});
        case CornerRadiusTarget::BeautifyShell:
            return useDirect
                ? (isZh ? std::format(L"美化外壳圆角: {} px", rVal) : std::format(L"Beauty Shell Radius: {} px", rVal))
                : tools3000::core::trFmtW(L"美化外壳圆角: {0} px", L"Beauty Shell Radius: {0} px", {rStr});
        case CornerRadiusTarget::RectangleMarkup:
            return useDirect
                ? (isZh ? std::format(L"矩形圆角: {} px", rVal) : std::format(L"Corner Radius: {} px", rVal))
                : tools3000::core::trFmtW(L"矩形圆角: {0} px", L"Corner Radius: {0} px", {rStr});
        default:
            return useDirect
                ? (isZh ? std::format(L"圆角半径: {} px", rVal) : std::format(L"Radius: {} px", rVal))
                : tools3000::core::trFmtW(L"圆角半径: {0} px", L"Radius: {0} px", {rStr});
    }
}

float CornerRadiusHelper::resolveEffectiveCursorScale(float dpiScale) noexcept {
    const float monScale = std::clamp(dpiScale > 0.0f ? dpiScale : 1.0f, 1.0f, 4.0f);

    // 同步感知 Windows 11/10 两套鼠标指针大小注册表：
    // 1) HKCU\Control Panel\Cursors\CursorBaseSize（Win11「鼠标指针大小」主滑块，默认 32，档位 1..15 -> 32..256）
    // 2) HKCU\Software\Microsoft\Accessibility\CursorSize（辅助功能旧/同步键，1..15）
    float userCursorMult = 1.0f;
    DWORD baseSize = 32;
    DWORD baseCb = sizeof(baseSize);
    if (RegGetValueW(HKEY_CURRENT_USER, L"Control Panel\\Cursors", L"CursorBaseSize",
                     RRF_RT_REG_DWORD, nullptr, &baseSize, &baseCb) == ERROR_SUCCESS &&
        baseSize > 32) {
        userCursorMult = (std::max)(userCursorMult, std::clamp(static_cast<float>(baseSize) / 32.0f, 1.0f, 3.0f));
    }

    DWORD regCursorSize = 1;
    DWORD regCb = sizeof(regCursorSize);
    if (RegGetValueW(HKEY_CURRENT_USER, L"Software\\Microsoft\\Accessibility", L"CursorSize",
                     RRF_RT_REG_DWORD, nullptr, &regCursorSize, &regCb) == ERROR_SUCCESS &&
        regCursorSize > 1) {
        userCursorMult = (std::max)(
            userCursorMult,
            std::clamp(1.0f + static_cast<float>(regCursorSize - 1) * 0.25f, 1.0f, 3.0f));
    }

    return std::clamp(monScale * userCursorMult, 1.0f, 4.5f);
}

HCURSOR CornerRadiusHelper::getLiveCursor(int cornerIndex, float dpiScale, bool isDragging) {
    const int normCorner = (cornerIndex >= 0 && cornerIndex <= 3) ? cornerIndex : 0;
    const bool isNesw = (normCorner == 1 || normCorner == 3);
    const float effScale = resolveEffectiveCursorScale(dpiScale);
    const int scaleBucket = static_cast<int>(std::round(effScale * 100.0f));
    const int cacheKey = scaleBucket * 8 + normCorner * 2 + (isDragging ? 1 : 0);

    static std::unordered_map<int, HCURSOR> s_liveCornerCursors;
    if (auto it = s_liveCornerCursors.find(cacheKey); it != s_liveCornerCursors.end()) {
        return it->second;
    }

    int sz = std::clamp(static_cast<int>(std::round(48.0f * effScale)), 48, 160);
    if (sz % 2 != 0) ++sz;
    const int mid = sz / 2;

    BITMAPINFO bi = {};
    bi.bmiHeader.biSize = sizeof(BITMAPINFOHEADER);
    bi.bmiHeader.biWidth = sz;
    bi.bmiHeader.biHeight = -sz; // Top-down 32-bit Premultiplied ARGB DIB
    bi.bmiHeader.biPlanes = 1;
    bi.bmiHeader.biBitCount = 32;
    bi.bmiHeader.biCompression = BI_RGB;

    uint32_t* pixels = nullptr;
    HDC hdcScreen = GetDC(nullptr);
    HDC memDC = CreateCompatibleDC(hdcScreen);
    HBITMAP hbmColor = CreateDIBSection(hdcScreen, &bi, DIB_RGB_COLORS, reinterpret_cast<void**>(&pixels), nullptr, 0);
    ReleaseDC(nullptr, hdcScreen);

    if (!memDC || !hbmColor || !pixels) {
        if (hbmColor) DeleteObject(hbmColor);
        if (memDC) DeleteDC(memDC);
        HCURSOR fallback = LoadCursor(nullptr, isNesw ? IDC_SIZENESW : IDC_SIZENWSE);
        s_liveCornerCursors[cacheKey] = fallback;
        return fallback;
    }

    std::memset(pixels, 0, static_cast<size_t>(sz) * sz * sizeof(uint32_t));
    HGDIOBJ oldBmp = SelectObject(memDC, hbmColor);

    bool renderedByD2D = false;
    Microsoft::WRL::ComPtr<ID2D1Factory> d2dFactory;
    if (SUCCEEDED(tools3000::core::gpu::acquireSharedD2DFactory(d2dFactory.GetAddressOf())) && d2dFactory) {
        D2D1_RENDER_TARGET_PROPERTIES rtProps = D2D1::RenderTargetProperties(
            D2D1_RENDER_TARGET_TYPE_DEFAULT,
            D2D1::PixelFormat(DXGI_FORMAT_B8G8R8A8_UNORM, D2D1_ALPHA_MODE_PREMULTIPLIED));
        Microsoft::WRL::ComPtr<ID2D1DCRenderTarget> rt;
        RECT bindRect{ 0, 0, sz, sz };
        if (SUCCEEDED(d2dFactory->CreateDCRenderTarget(&rtProps, rt.GetAddressOf())) &&
            rt && SUCCEEDED(rt->BindDC(memDC, &bindRect))) {
            rt->SetDpi(96.0f, 96.0f);
            rt->SetAntialiasMode(D2D1_ANTIALIAS_MODE_PER_PRIMITIVE);

            Microsoft::WRL::ComPtr<ID2D1StrokeStyle> roundStroke;
            D2D1_STROKE_STYLE_PROPERTIES sp = D2D1::StrokeStyleProperties(
                D2D1_CAP_STYLE_ROUND, D2D1_CAP_STYLE_ROUND, D2D1_CAP_STYLE_ROUND,
                D2D1_LINE_JOIN_ROUND);
            d2dFactory->CreateStrokeStyle(sp, nullptr, 0, roundStroke.GetAddressOf());

            Microsoft::WRL::ComPtr<ID2D1SolidColorBrush> shadowBrush, whiteBrush, darkBrush, irisBrush;
            rt->CreateSolidColorBrush(D2D1::ColorF(15.0f / 255.0f, 23.0f / 255.0f, 42.0f / 255.0f, 0.28f), shadowBrush.GetAddressOf());
            rt->CreateSolidColorBrush(D2D1::ColorF(1.0f, 1.0f, 1.0f, 0.99f), whiteBrush.GetAddressOf());
            rt->CreateSolidColorBrush(D2D1::ColorF(15.0f / 255.0f, 23.0f / 255.0f, 42.0f / 255.0f, 0.96f), darkBrush.GetAddressOf());
            rt->CreateSolidColorBrush(
                isDragging
                    ? D2D1::ColorF(139.0f / 255.0f, 92.0f / 255.0f, 246.0f / 255.0f, 0.99f)
                    : D2D1::ColorF(124.0f / 255.0f, 58.0f / 255.0f, 237.0f / 255.0f, 0.97f),
                irisBrush.GetAddressOf());

            const float cx = static_cast<float>(mid) + 0.5f;
            const float cy = static_cast<float>(mid) + 0.5f;
            const float s = effScale;

            rt->BeginDraw();
            rt->Clear(D2D1::ColorF(0.0f, 0.0f, 0.0f, 0.0f));

            // 悬停态与拖拽态共享 22px 黄金视觉体量（与 Windows 原生 IDC_SIZENWSE 1:1 比例协调，拖拽时不缩水跳变）
            float inX = 0.70710678f;
            float inY = 0.70710678f;
            float outDeg = 225.0f;
            switch (normCorner) {
                case 0: inX =  0.70710678f; inY =  0.70710678f; outDeg = 225.0f; break; // LT
                case 1: inX = -0.70710678f; inY =  0.70710678f; outDeg = 315.0f; break; // RT
                case 2: inX = -0.70710678f; inY = -0.70710678f; outDeg =  45.0f; break; // RB
                default:inX =  0.70710678f; inY = -0.70710678f; outDeg = 135.0f; break; // LB
            }
            const float perpX = -inY;
            const float perpY =  inX;

            // A. 构造舒展饱满的 45 度圆头双向缩放箭头（总轴长 ~16.8px * s，翼展饱满清晰）
            const float arrowShift = (isDragging ? 2.2f : 2.6f) * s;
            const float arrowCx = cx + inX * arrowShift;
            const float arrowCy = cy + inY * arrowShift;
            const float halfSpan = (isDragging ? 7.8f : 8.4f) * s;
            const float wingLen = 4.4f * s;
            const float wingSpread = 3.6f * s;
            const D2D1_POINT_2F pOut = D2D1::Point2F(arrowCx - inX * halfSpan, arrowCy - inY * halfSpan);
            const D2D1_POINT_2F pIn  = D2D1::Point2F(arrowCx + inX * halfSpan, arrowCy + inY * halfSpan);

            Microsoft::WRL::ComPtr<ID2D1PathGeometry> arrowGeo;
            if (SUCCEEDED(d2dFactory->CreatePathGeometry(arrowGeo.GetAddressOf())) && arrowGeo) {
                Microsoft::WRL::ComPtr<ID2D1GeometrySink> sink;
                if (SUCCEEDED(arrowGeo->Open(sink.GetAddressOf())) && sink) {
                    sink->BeginFigure(pOut, D2D1_FIGURE_BEGIN_HOLLOW);
                    sink->AddLine(pIn);
                    sink->EndFigure(D2D1_FIGURE_END_OPEN);

                    sink->BeginFigure(
                        D2D1::Point2F(pOut.x + inX * wingLen + perpX * wingSpread,
                                      pOut.y + inY * wingLen + perpY * wingSpread),
                        D2D1_FIGURE_BEGIN_HOLLOW);
                    sink->AddLine(pOut);
                    sink->AddLine(
                        D2D1::Point2F(pOut.x + inX * wingLen - perpX * wingSpread,
                                      pOut.y + inY * wingLen - perpY * wingSpread));
                    sink->EndFigure(D2D1_FIGURE_END_OPEN);

                    sink->BeginFigure(
                        D2D1::Point2F(pIn.x - inX * wingLen + perpX * wingSpread,
                                      pIn.y - inY * wingLen + perpY * wingSpread),
                        D2D1_FIGURE_BEGIN_HOLLOW);
                    sink->AddLine(pIn);
                    sink->AddLine(
                        D2D1::Point2F(pIn.x - inX * wingLen - perpX * wingSpread,
                                      pIn.y - inY * wingLen - perpY * wingSpread));
                    sink->EndFigure(D2D1_FIGURE_END_OPEN);
                    sink->Close();
                }
            }

            // B. 构造外角侧 78 度平滑圆角曲率导弧路径（与箭头外端留出 ~4.6px 清透呼吸间隙）
            const float arcCenterX = cx + inX * 1.4f * s;
            const float arcCenterY = cy + inY * 1.4f * s;
            const float arcR = (isDragging ? 11.4f : 11.8f) * s;
            constexpr float kDegToRad = 3.1415926535f / 180.0f;
            const float radStart = (outDeg - 39.0f) * kDegToRad;
            const float radEnd   = (outDeg + 39.0f) * kDegToRad;
            const D2D1_POINT_2F arcStart = D2D1::Point2F(
                arcCenterX + arcR * std::cos(radStart),
                arcCenterY + arcR * std::sin(radStart));
            const D2D1_POINT_2F arcEnd = D2D1::Point2F(
                arcCenterX + arcR * std::cos(radEnd),
                arcCenterY + arcR * std::sin(radEnd));

            Microsoft::WRL::ComPtr<ID2D1PathGeometry> arcGeo;
            if (SUCCEEDED(d2dFactory->CreatePathGeometry(arcGeo.GetAddressOf())) && arcGeo) {
                Microsoft::WRL::ComPtr<ID2D1GeometrySink> sink;
                if (SUCCEEDED(arcGeo->Open(sink.GetAddressOf())) && sink) {
                    sink->BeginFigure(arcStart, D2D1_FIGURE_BEGIN_HOLLOW);
                    sink->AddArc(D2D1::ArcSegment(
                        arcEnd, D2D1::SizeF(arcR, arcR), 0.0f,
                        D2D1_SWEEP_DIRECTION_CLOCKWISE, D2D1_ARC_SIZE_SMALL));
                    sink->EndFigure(D2D1_FIGURE_END_OPEN);
                    sink->Close();
                }
            }

            // 1) 柔和向下微阴影层
            if (shadowBrush) {
                rt->SetTransform(D2D1::Matrix3x2F::Translation(0.0f, 1.0f * s));
                if (arrowGeo) rt->DrawGeometry(arrowGeo.Get(), shadowBrush.Get(), 4.5f * s, roundStroke.Get());
                if (arcGeo)   rt->DrawGeometry(arcGeo.Get(), shadowBrush.Get(), 4.7f * s, roundStroke.Get());
                rt->SetTransform(D2D1::Matrix3x2F::Identity());
            }
            // 2) 高反差纯白瓷感外护边
            if (whiteBrush) {
                if (arrowGeo) rt->DrawGeometry(arrowGeo.Get(), whiteBrush.Get(), 3.8f * s, roundStroke.Get());
                if (arcGeo)   rt->DrawGeometry(arcGeo.Get(), whiteBrush.Get(), 4.0f * s, roundStroke.Get());
            }
            // 3) 内芯线：悬停态深曜岩箭头 + 紫晶弧；拖拽激活态整枚指针联动泛起紫晶微光
            ID2D1SolidColorBrush* arrowCore = isDragging ? irisBrush.Get() : darkBrush.Get();
            if (arrowCore && arrowGeo) {
                rt->DrawGeometry(arrowGeo.Get(), arrowCore, 1.85f * s, roundStroke.Get());
            }
            if (irisBrush && arcGeo) {
                rt->DrawGeometry(arcGeo.Get(), irisBrush.Get(), 2.15f * s, roundStroke.Get());
            }

            renderedByD2D = SUCCEEDED(rt->EndDraw());
        }
    }

    SelectObject(memDC, oldBmp);
    DeleteDC(memDC);

    if (!renderedByD2D) {
        DeleteObject(hbmColor);
        HCURSOR fallback = LoadCursor(nullptr, isNesw ? IDC_SIZENESW : IDC_SIZENWSE);
        s_liveCornerCursors[cacheKey] = fallback;
        return fallback;
    }

    // 32-bit 预乘 Alpha 硬件光标：AND 掩码全 0 由 DWM 直接按逐像素 Alpha 通道丝滑合成抗锯齿边缘
    const int maskStride = ((sz + 15) / 16) * 2;
    std::vector<uint8_t> maskBits(static_cast<size_t>(maskStride) * sz, 0x00);
    HBITMAP hbmMask = CreateBitmap(sz, sz, 1, 1, maskBits.data());

    ICONINFO ii = {};
    ii.fIcon = FALSE;
    ii.xHotspot = static_cast<DWORD>(mid);
    ii.yHotspot = static_cast<DWORD>(mid);
    ii.hbmMask = hbmMask;
    ii.hbmColor = hbmColor;

    HCURSOR cur = CreateIconIndirect(&ii);
    if (hbmMask) DeleteObject(hbmMask);
    DeleteObject(hbmColor);

    if (!cur) cur = LoadCursor(nullptr, isNesw ? IDC_SIZENESW : IDC_SIZENWSE);
    s_liveCornerCursors[cacheKey] = cur;
    return cur;
}

namespace {

namespace cursor_style {
constexpr float kCanvasBaseSizeDip = 48.0f;
constexpr int kCanvasMinPx = 48;
constexpr int kCanvasMaxPx = 160;

// Figma / macOS 实心几何矢量统一光学参数（贴地柔影 + 紧贴锐角纯白描边 + 深曜石黑填充）
constexpr float kWhiteBorderStrokeWidthDip = 2.36f; // 外沿单侧纯白描边 ~1.18 DIP
constexpr float kWhiteBorderMiterLimit = 1.90f;     // 尖端全锐角(1.51<1.90)，翼尖温和收束零毛刺
constexpr float kSoftShadowSpreadAddDip = 0.90f;    // 柔影外晕窄扩散不脏边
constexpr float kShadowCoreOffsetYDip = 0.85f;
constexpr float kShadowAmbientOffsetYDip = 1.05f;
constexpr float kShadowCoreAlpha = 0.16f;
constexpr float kShadowAmbientAlpha = 0.08f;
constexpr float kFlattenTolerance = 0.08f;

// 深曜石黑 (#0F172A) 与旋转拖拽态湛蓝 (#3B82F6)
constexpr float kObsidianR = 15.0f / 255.0f;
constexpr float kObsidianG = 23.0f / 255.0f;
constexpr float kObsidianB = 42.0f / 255.0f;
constexpr float kObsidianAlpha = 0.985f;

constexpr float kActiveBlueR = 59.0f / 255.0f;
constexpr float kActiveBlueG = 130.0f / 255.0f;
constexpr float kActiveBlueB = 246.0f / 255.0f;
constexpr float kActiveBlueAlpha = 0.99f;

// 8 向缩放双向实心箭头骨架（含白边沿轴总跨度 ~19.5 DIP，四轴视觉权重完全一致）
constexpr float kResizeTipHalfDip = 7.95f;
constexpr float kResizeWingAxisDip = 3.95f;
constexpr float kResizeWingHalfDip = 3.55f;
constexpr float kResizeNeckAxisDip = 4.10f;
constexpr float kResizeShaftHalfDip = 0.95f;

// 旋转弧形双向实心箭头骨架（与缩放光标共享 0.95 DIP 杆半宽与 ~19 DIP 黄金体量）
constexpr float kRotateArcRadiusDip = 6.90f;
constexpr float kRotateShaftHalfDip = 0.95f;
constexpr float kRotateCenterOffsetXDip = -0.85f;
constexpr float kRotateCenterOffsetYDip = 0.85f;
constexpr float kRotateBodyStartDeg = -112.0f;
constexpr float kRotateBodyEndDeg = 22.0f;
constexpr float kRotateHeadLenDip = 3.95f;
constexpr float kRotateWingHalfDip = 2.95f;
constexpr float kRotateShoulderInsetDip = 0.08f;
constexpr float kRotateHeadInwardBendDeg = 10.0f;
constexpr float kDegToRad = 3.14159265358979323846f / 180.0f;
} // namespace cursor_style

Microsoft::WRL::ComPtr<ID2D1PathGeometry> buildExpandedHaloGeometry(
    ID2D1Factory* factory,
    ID2D1Geometry* baseGeo,
    float strokeWidth,
    ID2D1StrokeStyle* strokeStyle)
{
    if (!factory || !baseGeo || strokeWidth <= 0.0f) {
        return nullptr;
    }

    Microsoft::WRL::ComPtr<ID2D1PathGeometry> widened;
    if (FAILED(factory->CreatePathGeometry(widened.GetAddressOf())) || !widened) {
        return nullptr;
    }
    {
        Microsoft::WRL::ComPtr<ID2D1GeometrySink> widenSink;
        if (FAILED(widened->Open(widenSink.GetAddressOf())) || !widenSink) {
            return nullptr;
        }
        if (FAILED(baseGeo->Widen(strokeWidth, strokeStyle, nullptr, cursor_style::kFlattenTolerance, widenSink.Get()))) {
            return nullptr;
        }
        if (FAILED(widenSink->Close())) {
            return nullptr;
        }
    }

    Microsoft::WRL::ComPtr<ID2D1PathGeometry> merged;
    if (FAILED(factory->CreatePathGeometry(merged.GetAddressOf())) || !merged) {
        return nullptr;
    }
    {
        Microsoft::WRL::ComPtr<ID2D1GeometrySink> mergeSink;
        if (FAILED(merged->Open(mergeSink.GetAddressOf())) || !mergeSink) {
            return nullptr;
        }
        if (FAILED(baseGeo->CombineWithGeometry(
                widened.Get(),
                D2D1_COMBINE_MODE_UNION,
                nullptr,
                cursor_style::kFlattenTolerance,
                mergeSink.Get()))) {
            return nullptr;
        }
        if (FAILED(mergeSink->Close())) {
            return nullptr;
        }
    }
    return merged;
}

template <typename GeometryBuilder>
HCURSOR createSolidVectorHardwareCursor(
    float effScale,
    const D2D1_COLOR_F& coreColor,
    GeometryBuilder&& buildCoreGeometry)
{
    int sz = std::clamp(
        static_cast<int>(std::round(cursor_style::kCanvasBaseSizeDip * effScale)),
        cursor_style::kCanvasMinPx,
        cursor_style::kCanvasMaxPx);
    if (sz % 2 != 0) ++sz;
    const int mid = sz / 2;

    BITMAPINFO bi = {};
    bi.bmiHeader.biSize = sizeof(BITMAPINFOHEADER);
    bi.bmiHeader.biWidth = sz;
    bi.bmiHeader.biHeight = -sz; // Top-down 32-bit Premultiplied ARGB DIB
    bi.bmiHeader.biPlanes = 1;
    bi.bmiHeader.biBitCount = 32;
    bi.bmiHeader.biCompression = BI_RGB;

    uint32_t* pixels = nullptr;
    HDC hdcScreen = GetDC(nullptr);
    HDC memDC = CreateCompatibleDC(hdcScreen);
    HBITMAP hbmColor = CreateDIBSection(
        hdcScreen, &bi, DIB_RGB_COLORS, reinterpret_cast<void**>(&pixels), nullptr, 0);
    ReleaseDC(nullptr, hdcScreen);

    if (!memDC || !hbmColor || !pixels) {
        if (hbmColor) DeleteObject(hbmColor);
        if (memDC) DeleteDC(memDC);
        return nullptr;
    }

    std::memset(pixels, 0, static_cast<size_t>(sz) * sz * sizeof(uint32_t));
    HGDIOBJ oldBmp = SelectObject(memDC, hbmColor);

    bool renderedByD2D = false;
    Microsoft::WRL::ComPtr<ID2D1Factory> d2dFactory;
    if (SUCCEEDED(tools3000::core::gpu::acquireSharedD2DFactory(d2dFactory.GetAddressOf())) && d2dFactory) {
        D2D1_RENDER_TARGET_PROPERTIES rtProps = D2D1::RenderTargetProperties(
            D2D1_RENDER_TARGET_TYPE_DEFAULT,
            D2D1::PixelFormat(DXGI_FORMAT_B8G8R8A8_UNORM, D2D1_ALPHA_MODE_PREMULTIPLIED));
        Microsoft::WRL::ComPtr<ID2D1DCRenderTarget> rt;
        RECT bindRect{ 0, 0, sz, sz };
        if (SUCCEEDED(d2dFactory->CreateDCRenderTarget(&rtProps, rt.GetAddressOf())) &&
            rt && SUCCEEDED(rt->BindDC(memDC, &bindRect))) {
            rt->SetDpi(96.0f, 96.0f);
            rt->SetAntialiasMode(D2D1_ANTIALIAS_MODE_PER_PRIMITIVE);

            Microsoft::WRL::ComPtr<ID2D1StrokeStyle> miterStroke;
            const D2D1_STROKE_STYLE_PROPERTIES miterProps = D2D1::StrokeStyleProperties(
                D2D1_CAP_STYLE_FLAT, D2D1_CAP_STYLE_FLAT, D2D1_CAP_STYLE_FLAT,
                D2D1_LINE_JOIN_MITER, cursor_style::kWhiteBorderMiterLimit);
            d2dFactory->CreateStrokeStyle(miterProps, nullptr, 0, miterStroke.GetAddressOf());

            Microsoft::WRL::ComPtr<ID2D1StrokeStyle> softShadowStroke;
            const D2D1_STROKE_STYLE_PROPERTIES shadowProps = D2D1::StrokeStyleProperties(
                D2D1_CAP_STYLE_ROUND, D2D1_CAP_STYLE_ROUND, D2D1_CAP_STYLE_ROUND,
                D2D1_LINE_JOIN_ROUND);
            d2dFactory->CreateStrokeStyle(shadowProps, nullptr, 0, softShadowStroke.GetAddressOf());

            Microsoft::WRL::ComPtr<ID2D1SolidColorBrush> shadowAmbientBrush;
            Microsoft::WRL::ComPtr<ID2D1SolidColorBrush> shadowCoreBrush;
            Microsoft::WRL::ComPtr<ID2D1SolidColorBrush> whiteBrush;
            Microsoft::WRL::ComPtr<ID2D1SolidColorBrush> coreBrush;

            rt->CreateSolidColorBrush(
                D2D1::ColorF(cursor_style::kObsidianR, cursor_style::kObsidianG, cursor_style::kObsidianB,
                             cursor_style::kShadowAmbientAlpha),
                shadowAmbientBrush.GetAddressOf());
            rt->CreateSolidColorBrush(
                D2D1::ColorF(cursor_style::kObsidianR, cursor_style::kObsidianG, cursor_style::kObsidianB,
                             cursor_style::kShadowCoreAlpha),
                shadowCoreBrush.GetAddressOf());
            rt->CreateSolidColorBrush(D2D1::ColorF(1.0f, 1.0f, 1.0f, 0.99f), whiteBrush.GetAddressOf());
            rt->CreateSolidColorBrush(coreColor, coreBrush.GetAddressOf());

            const float cx = static_cast<float>(mid) + 0.5f;
            const float cy = static_cast<float>(mid) + 0.5f;
            const float s = effScale;
            const float whiteStrokeW = cursor_style::kWhiteBorderStrokeWidthDip * s;

            Microsoft::WRL::ComPtr<ID2D1PathGeometry> coreGeo = buildCoreGeometry(d2dFactory.Get(), cx, cy, s);
            Microsoft::WRL::ComPtr<ID2D1PathGeometry> whiteHaloGeo;
            Microsoft::WRL::ComPtr<ID2D1PathGeometry> softShadowGeo;
            if (coreGeo) {
                whiteHaloGeo = buildExpandedHaloGeometry(
                    d2dFactory.Get(), coreGeo.Get(), whiteStrokeW, miterStroke.Get());
                softShadowGeo = buildExpandedHaloGeometry(
                    d2dFactory.Get(), coreGeo.Get(),
                    whiteStrokeW + cursor_style::kSoftShadowSpreadAddDip * s,
                    softShadowStroke.Get());
            }

            rt->BeginDraw();
            rt->Clear(D2D1::ColorF(0.0f, 0.0f, 0.0f, 0.0f));
            if (coreGeo) {
                // 1) 极轻双层贴地柔影（单路径填充杜绝半透明自重叠发黑，窄扩散零脏边）
                if (shadowAmbientBrush && softShadowGeo) {
                    rt->SetTransform(D2D1::Matrix3x2F::Translation(0.0f, cursor_style::kShadowAmbientOffsetYDip * s));
                    rt->FillGeometry(softShadowGeo.Get(), shadowAmbientBrush.Get());
                    rt->SetTransform(D2D1::Matrix3x2F::Identity());
                }
                if (shadowCoreBrush) {
                    rt->SetTransform(D2D1::Matrix3x2F::Translation(0.0f, cursor_style::kShadowCoreOffsetYDip * s));
                    if (whiteHaloGeo) {
                        rt->FillGeometry(whiteHaloGeo.Get(), shadowCoreBrush.Get());
                    } else {
                        rt->DrawGeometry(coreGeo.Get(), shadowCoreBrush.Get(), whiteStrokeW, miterStroke.Get());
                        rt->FillGeometry(coreGeo.Get(), shadowCoreBrush.Get());
                    }
                    rt->SetTransform(D2D1::Matrix3x2F::Identity());
                }

                // 2) 锐角紧贴纯白外描边（外扩 ~1.18 DIP，深浅背景皆高反差清晰利落）
                if (whiteBrush) {
                    if (whiteHaloGeo) {
                        rt->FillGeometry(whiteHaloGeo.Get(), whiteBrush.Get());
                    } else {
                        rt->DrawGeometry(coreGeo.Get(), whiteBrush.Get(), whiteStrokeW, miterStroke.Get());
                        rt->FillGeometry(coreGeo.Get(), whiteBrush.Get());
                    }
                }

                // 3) 纯净深曜石黑（或激活色）实心几何填充
                if (coreBrush) {
                    rt->FillGeometry(coreGeo.Get(), coreBrush.Get());
                }
            }
            renderedByD2D = SUCCEEDED(rt->EndDraw()) && (coreGeo != nullptr);
        }
    }

    SelectObject(memDC, oldBmp);
    DeleteDC(memDC);

    if (!renderedByD2D) {
        DeleteObject(hbmColor);
        return nullptr;
    }

    const int maskStride = ((sz + 15) / 16) * 2;
    std::vector<uint8_t> maskBits(static_cast<size_t>(maskStride) * sz, 0x00);
    HBITMAP hbmMask = CreateBitmap(sz, sz, 1, 1, maskBits.data());

    ICONINFO ii = {};
    ii.fIcon = FALSE;
    ii.xHotspot = static_cast<DWORD>(mid);
    ii.yHotspot = static_cast<DWORD>(mid);
    ii.hbmMask = hbmMask;
    ii.hbmColor = hbmColor;

    HCURSOR cur = CreateIconIndirect(&ii);
    if (hbmMask) DeleteObject(hbmMask);
    DeleteObject(hbmColor);
    return cur;
}

} // namespace

HCURSOR CornerRadiusHelper::getResizeCursor(int axisMode, float dpiScale) {
    const int normAxis = std::clamp(axisMode, 0, 3); // 0=NWSE, 1=NESW, 2=WE, 3=NS
    auto fallbackSystemCursor = [normAxis]() -> HCURSOR {
        switch (normAxis) {
            case 0: return LoadCursor(nullptr, IDC_SIZENWSE);
            case 1: return LoadCursor(nullptr, IDC_SIZENESW);
            case 2: return LoadCursor(nullptr, IDC_SIZEWE);
            case 3:
            default: return LoadCursor(nullptr, IDC_SIZENS);
        }
    };

    const float effScale = resolveEffectiveCursorScale(dpiScale);
    const int scaleBucket = static_cast<int>(std::round(effScale * 100.0f));
    const int cacheKey = scaleBucket * 4 + normAxis;

    static std::unordered_map<int, HCURSOR> s_resizeCursors;
    if (auto it = s_resizeCursors.find(cacheKey); it != s_resizeCursors.end() && it->second) {
        return it->second;
    }

    float ux = 1.0f;
    float uy = 0.0f;
    switch (normAxis) {
        case 0: ux = 0.70710678f;  uy = 0.70710678f; break; // NWSE
        case 1: ux = -0.70710678f; uy = 0.70710678f; break; // NESW
        case 2: ux = 1.0f;         uy = 0.0f;        break; // WE
        case 3:
        default: ux = 0.0f;        uy = 1.0f;        break; // NS
    }
    const float px = -uy;
    const float py =  ux;

    const D2D1_COLOR_F obsidian = D2D1::ColorF(
        cursor_style::kObsidianR, cursor_style::kObsidianG,
        cursor_style::kObsidianB, cursor_style::kObsidianAlpha);

    HCURSOR cur = createSolidVectorHardwareCursor(
        effScale,
        obsidian,
        [ux, uy, px, py](ID2D1Factory* factory, float cx, float cy, float s) -> Microsoft::WRL::ComPtr<ID2D1PathGeometry> {
            auto localPt = [&](float along, float perp) -> D2D1_POINT_2F {
                return D2D1::Point2F(cx + ux * along + px * perp, cy + uy * along + py * perp);
            };

            const float tipX = cursor_style::kResizeTipHalfDip * s;
            const float wingX = cursor_style::kResizeWingAxisDip * s;
            const float wingY = cursor_style::kResizeWingHalfDip * s;
            const float neckX = cursor_style::kResizeNeckAxisDip * s;
            const float shaftY = cursor_style::kResizeShaftHalfDip * s;

            // 10 顶点精确闭合对称多边形：纤细锐利杆身 + 两端锋利实心等腰三角箭头 + 精致微内缩肩部
            Microsoft::WRL::ComPtr<ID2D1PathGeometry> geo;
            if (FAILED(factory->CreatePathGeometry(geo.GetAddressOf())) || !geo) {
                return nullptr;
            }
            Microsoft::WRL::ComPtr<ID2D1GeometrySink> sink;
            if (FAILED(geo->Open(sink.GetAddressOf())) || !sink) {
                return nullptr;
            }

            sink->BeginFigure(localPt(tipX, 0.0f), D2D1_FIGURE_BEGIN_FILLED);
            sink->AddLine(localPt(wingX, wingY));
            sink->AddLine(localPt(neckX, shaftY));
            sink->AddLine(localPt(-neckX, shaftY));
            sink->AddLine(localPt(-wingX, wingY));
            sink->AddLine(localPt(-tipX, 0.0f));
            sink->AddLine(localPt(-wingX, -wingY));
            sink->AddLine(localPt(-neckX, -shaftY));
            sink->AddLine(localPt(neckX, -shaftY));
            sink->AddLine(localPt(wingX, -wingY));
            sink->EndFigure(D2D1_FIGURE_END_CLOSED);

            if (FAILED(sink->Close())) {
                return nullptr;
            }
            return geo;
        });

    if (!cur) cur = fallbackSystemCursor();
    s_resizeCursors[cacheKey] = cur;
    return cur;
}

HCURSOR CornerRadiusHelper::getRotateCursor(float dpiScale, bool isDragging) {
    const float effScale = resolveEffectiveCursorScale(dpiScale);
    const int scaleBucket = static_cast<int>(std::round(effScale * 100.0f));
    const int cacheKey = scaleBucket * 2 + (isDragging ? 1 : 0);

    static std::unordered_map<int, HCURSOR> s_rotateCursors;
    if (auto it = s_rotateCursors.find(cacheKey); it != s_rotateCursors.end() && it->second) {
        return it->second;
    }

    const D2D1_COLOR_F coreColor = isDragging
        ? D2D1::ColorF(cursor_style::kActiveBlueR, cursor_style::kActiveBlueG,
                       cursor_style::kActiveBlueB, cursor_style::kActiveBlueAlpha)
        : D2D1::ColorF(cursor_style::kObsidianR, cursor_style::kObsidianG,
                       cursor_style::kObsidianB, cursor_style::kObsidianAlpha);

    HCURSOR cur = createSolidVectorHardwareCursor(
        effScale,
        coreColor,
        [](ID2D1Factory* factory, float cx, float cy, float s) -> Microsoft::WRL::ComPtr<ID2D1PathGeometry> {
            const float arcCx = cx + cursor_style::kRotateCenterOffsetXDip * s;
            const float arcCy = cy + cursor_style::kRotateCenterOffsetYDip * s;
            const float r = cursor_style::kRotateArcRadiusDip * s;
            const float shaftHalf = cursor_style::kRotateShaftHalfDip * s;
            const float rOut = r + shaftHalf;
            const float rIn = r - shaftHalf;
            const float headLen = cursor_style::kRotateHeadLenDip * s;
            const float wingHalf = cursor_style::kRotateWingHalfDip * s;
            const float shoulderInset = cursor_style::kRotateShoulderInsetDip * s;

            const float a0 = cursor_style::kRotateBodyStartDeg * cursor_style::kDegToRad;
            const float a1 = cursor_style::kRotateBodyEndDeg * cursor_style::kDegToRad;
            const float bend = cursor_style::kRotateHeadInwardBendDeg * cursor_style::kDegToRad;
            const float cosB = std::cos(bend);
            const float sinB = std::sin(bend);

            auto polarPt = [&](float rad, float radius) -> D2D1_POINT_2F {
                return D2D1::Point2F(arcCx + radius * std::cos(rad), arcCy + radius * std::sin(rad));
            };

            // 起始端 (-112 deg) 逆时针实心三角箭头几何（略向圆心内倾贴合弧势）
            const float rx0 = std::cos(a0);
            const float ry0 = std::sin(a0);
            const float tx0 = std::sin(a0);
            const float ty0 = -std::cos(a0);
            const float dirX0 = tx0 * cosB - rx0 * sinB;
            const float dirY0 = ty0 * cosB - ry0 * sinB;
            const D2D1_POINT_2F base0 = polarPt(a0, r);
            const D2D1_POINT_2F outerStart = polarPt(a0, rOut);
            const D2D1_POINT_2F innerStart = polarPt(a0, rIn);
            const D2D1_POINT_2F wingOut0 = D2D1::Point2F(
                arcCx + (r + wingHalf) * rx0 - tx0 * shoulderInset,
                arcCy + (r + wingHalf) * ry0 - ty0 * shoulderInset);
            const D2D1_POINT_2F wingIn0 = D2D1::Point2F(
                arcCx + (r - wingHalf) * rx0 - tx0 * shoulderInset,
                arcCy + (r - wingHalf) * ry0 - ty0 * shoulderInset);
            const D2D1_POINT_2F tip0 = D2D1::Point2F(
                base0.x + dirX0 * headLen,
                base0.y + dirY0 * headLen);

            // 终止端 (+22 deg) 顺时针实心三角箭头几何
            const float rx1 = std::cos(a1);
            const float ry1 = std::sin(a1);
            const float tx1 = -std::sin(a1);
            const float ty1 = std::cos(a1);
            const float dirX1 = tx1 * cosB - rx1 * sinB;
            const float dirY1 = ty1 * cosB - ry1 * sinB;
            const D2D1_POINT_2F base1 = polarPt(a1, r);
            const D2D1_POINT_2F outerEnd = polarPt(a1, rOut);
            const D2D1_POINT_2F innerEnd = polarPt(a1, rIn);
            const D2D1_POINT_2F wingOut1 = D2D1::Point2F(
                arcCx + (r + wingHalf) * rx1 - tx1 * shoulderInset,
                arcCy + (r + wingHalf) * ry1 - ty1 * shoulderInset);
            const D2D1_POINT_2F wingIn1 = D2D1::Point2F(
                arcCx + (r - wingHalf) * rx1 - tx1 * shoulderInset,
                arcCy + (r - wingHalf) * ry1 - ty1 * shoulderInset);
            const D2D1_POINT_2F tip1 = D2D1::Point2F(
                base1.x + dirX1 * headLen,
                base1.y + dirY1 * headLen);

            Microsoft::WRL::ComPtr<ID2D1PathGeometry> geo;
            if (FAILED(factory->CreatePathGeometry(geo.GetAddressOf())) || !geo) {
                return nullptr;
            }
            Microsoft::WRL::ComPtr<ID2D1GeometrySink> sink;
            if (FAILED(geo->Open(sink.GetAddressOf())) || !sink) {
                return nullptr;
            }

            sink->BeginFigure(outerStart, D2D1_FIGURE_BEGIN_FILLED);
            sink->AddArc(D2D1::ArcSegment(
                outerEnd, D2D1::SizeF(rOut, rOut), 0.0f,
                D2D1_SWEEP_DIRECTION_CLOCKWISE, D2D1_ARC_SIZE_SMALL));
            sink->AddLine(wingOut1);
            sink->AddLine(tip1);
            sink->AddLine(wingIn1);
            sink->AddLine(innerEnd);
            sink->AddArc(D2D1::ArcSegment(
                innerStart, D2D1::SizeF(rIn, rIn), 0.0f,
                D2D1_SWEEP_DIRECTION_COUNTER_CLOCKWISE, D2D1_ARC_SIZE_SMALL));
            sink->AddLine(wingIn0);
            sink->AddLine(tip0);
            sink->AddLine(wingOut0);
            sink->EndFigure(D2D1_FIGURE_END_CLOSED);

            if (FAILED(sink->Close())) {
                return nullptr;
            }
            return geo;
        });

    if (!cur) cur = LoadCursor(nullptr, IDC_HAND);
    s_rotateCursors[cacheKey] = cur;
    return cur;
}

} // namespace tools3000::capture

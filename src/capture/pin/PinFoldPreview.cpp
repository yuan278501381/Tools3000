// ─────────────────────────────────────────────────────────────────────────────
// PinFoldPreview.cpp — 贴图折叠智能缩略图（显著性取景、轻量缓存、悬停轻预览与 D2D 渲染）
// ─────────────────────────────────────────────────────────────────────────────

#include "capture/pin/PinWindowInternal.h"
#include "capture/pin/PinFoldThumbnailPolicy.h"
#include "capture/pin/PinFoldSaliency.h"
#include "capture/pin/PinFoldPeekWindow.h"
#include "capture/pin/PinContextMenu.h"
#include "capture/pin/PinFloatingBarWindow.h"
#include "capture/pin/PinNotePopup.h"
#include "capture/pin/PinNoteCaptionWindow.h"
#include "capture/pin/PinBorderChromeWindow.h"
#include "capture/pin/PinGroupManager.h"
#include "capture/pin/PinSessionStore.h"
#include "capture/core/FloatingGlassBar.h"
#include "capture/core/CaptureVectorIcons.h"
#include "core/config/ConfigManager.h"
#include "core/utils/DpiUtils.h"
#include "core/utils/WinUtils.h"

#include <d2d1_1.h>
#include <opencv2/imgproc.hpp>
#include <algorithm>
#include <cmath>

using Microsoft::WRL::ComPtr;

namespace tools3000::capture {

namespace {

bool convertMatToPremultipliedBgra(const cv::Mat& resized, cv::Mat& outBgra, bool& hasTransparentPixels) {
    if (resized.empty() || resized.cols <= 0 || resized.rows <= 0) {
        return false;
    }
    cv::Mat bgra;
    if (resized.channels() == 3) {
        cv::cvtColor(resized, bgra, cv::COLOR_BGR2BGRA);
    } else if (resized.channels() == 1) {
        cv::cvtColor(resized, bgra, cv::COLOR_GRAY2BGRA);
    } else if (resized.channels() == 4) {
        bgra = resized.clone();
        for (int r = 0; r < bgra.rows; ++r) {
            auto* p = reinterpret_cast<cv::Vec4b*>(bgra.data + static_cast<size_t>(r) * bgra.step[0]);
            for (int c = 0; c < bgra.cols; ++c) {
                const uchar a = p[c][3];
                if (a < 250) {
                    hasTransparentPixels = true;
                }
                if (a == 0) {
                    p[c][0] = 0; p[c][1] = 0; p[c][2] = 0;
                } else if (a < 255) {
                    p[c][0] = static_cast<uchar>((p[c][0] * a) / 255);
                    p[c][1] = static_cast<uchar>((p[c][1] * a) / 255);
                    p[c][2] = static_cast<uchar>((p[c][2] * a) / 255);
                }
            }
        }
    } else {
        return false;
    }
    if (!bgra.isContinuous()) {
        bgra = bgra.clone();
    }
    outBgra = std::move(bgra);
    return !outBgra.empty();
}

}  // namespace

PinFoldThumbnailMode PinWindow::configuredFoldThumbnailMode() noexcept {
    return PinFoldThumbnailPolicy::parseMode(
        tools3000::core::ConfigManager::instance().get<std::string>(
            "/capture/pinFoldThumbnailMode", "smart"));
}

bool PinWindow::isFoldHoverPeekEnabled() noexcept {
    return tools3000::core::ConfigManager::instance().get<bool>(
        "/capture/pinFoldHoverPeek", true);
}

SIZE PinWindow::computeFoldCapsuleSize(float dpiScale) {
    const PinFoldThumbnailMode mode = configuredFoldThumbnailMode();
    return PinFoldThumbnailPolicy::computeThumbWindowSize(
        dpiScale, m_origWidth, m_origHeight, mode);
}

void PinWindow::clearFoldPreviewCache() noexcept {
    cancelFoldHoverPeek();
    m_foldPreviewBitmap.Reset();
    m_foldPreviewBgra.release();
    m_foldPeekBgra.release();
    m_foldPreviewHasAlpha = false;
    m_foldPreviewCenteredFit = false;
    m_foldPreviewContainFit = false;
}

void PinWindow::cancelFoldHoverPeek() noexcept {
    if (m_foldPeekTimerArmed && m_hwnd && IsWindow(m_hwnd)) {
        KillTimer(m_hwnd, kTimerIdFoldHoverPeek);
    }
    m_foldPeekTimerArmed = false;
    if (m_hwnd) {
        PinFoldPeekWindow::instance().hideIfOwnedBy(m_hwnd);
    }
}

void PinWindow::prepareFoldPeekCacheFromSource(const cv::Mat& src, bool& hasTransparentPixels) {
    m_foldPeekBgra.release();
    if (src.empty() || src.cols <= 0 || src.rows <= 0) {
        return;
    }
    cv::Mat resized;
    const int maxDim = (std::max)(src.cols, src.rows);
    if (maxDim > PinFoldThumbnailPolicy::kHoverPeekCacheMaxPx) {
        const double ratio = static_cast<double>(PinFoldThumbnailPolicy::kHoverPeekCacheMaxPx) / static_cast<double>(maxDim);
        const int dstW = (std::max)(1, static_cast<int>(std::lround(src.cols * ratio)));
        const int dstH = (std::max)(1, static_cast<int>(std::lround(src.rows * ratio)));
        cv::resize(src, resized, cv::Size(dstW, dstH), 0.0, 0.0, cv::INTER_AREA);
    } else {
        resized = src.clone();
    }
    (void)convertMatToPremultipliedBgra(resized, m_foldPeekBgra, hasTransparentPixels);
}

bool PinWindow::prepareFoldPreviewCache(const POINT* triggerClientPt) {
    m_foldPreviewBitmap.Reset();
    m_foldPreviewBgra.release();
    m_foldPeekBgra.release();
    m_foldPreviewHasAlpha = false;
    m_foldPreviewCenteredFit = false;
    m_foldPreviewContainFit = false;

    const cv::Mat& src = activeDisplayImage();
    if (src.empty() || src.cols <= 0 || src.rows <= 0) {
        return false;
    }

    const PinFoldThumbnailMode mode = configuredFoldThumbnailMode();
    m_foldCachedMode = mode;

    const float dpiScale = m_hwnd ? tools3000::core::WinUtils::getUiScale(m_hwnd) : m_dpiScale;
    const SIZE thumbSz = PinFoldThumbnailPolicy::computeThumbWindowSize(
        dpiScale, src.cols, src.rows, mode);
    const int thumbPx = (std::max)(static_cast<int>(thumbSz.cx), static_cast<int>(thumbSz.cy));

    bool hasTransparentPixels = false;
    PinFoldRectI nonTransBounds{};
    if (src.channels() == 4) {
        const int step = (std::max)(1, (std::min)(src.cols, src.rows) / 256);
        int minX = src.cols;
        int minY = src.rows;
        int maxX = -1;
        int maxY = -1;
        for (int r = 0; r < src.rows; r += step) {
            const auto* rowPtr = reinterpret_cast<const cv::Vec4b*>(src.data + static_cast<size_t>(r) * src.step[0]);
            for (int c = 0; c < src.cols; c += step) {
                const uchar a = rowPtr[c][3];
                if (a < 250) {
                    hasTransparentPixels = true;
                }
                if (a >= 16) {
                    if (c < minX) minX = c;
                    if (c > maxX) maxX = c;
                    if (r < minY) minY = r;
                    if (r > maxY) maxY = r;
                }
            }
        }
        if (maxX >= minX && maxY >= minY) {
            nonTransBounds = PinFoldRectI{
                minX,
                minY,
                (std::min)(src.cols - minX, maxX - minX + step),
                (std::min)(src.rows - minY, maxY - minY + step)};
        }
    }

    PinFoldSaliencyOptions salOpts{};
    salOpts.mode = mode;
    salOpts.displayScale = m_scale;
    salOpts.thumbPx = thumbPx;
    salOpts.triggerClientPt = triggerClientPt;
    salOpts.isTextCard = !m_pinnedSourceText.empty();
    salOpts.nonTransparentBounds = (hasTransparentPixels && nonTransBounds.valid()) ? &nonTransBounds : nullptr;

    const PinFoldSaliencyResult salRes = computeSmartFoldCropPlan(src, salOpts);
    const PinFoldCropPlan& plan = salRes.plan;
    if (!plan.srcRect.valid()) {
        return false;
    }

    const cv::Rect roi(plan.srcRect.x, plan.srcRect.y, plan.srcRect.width, plan.srcRect.height);
    const cv::Rect safeRoi = roi & cv::Rect(0, 0, src.cols, src.rows);
    if (safeRoi.width <= 0 || safeRoi.height <= 0) {
        return false;
    }

    cv::Mat cropped = src(safeRoi);
    cv::Mat resized;
    const int maxDim = (std::max)(cropped.cols, cropped.rows);
    if (maxDim > PinFoldThumbnailPolicy::kPreviewCacheMaxPx) {
        const double ratio = static_cast<double>(PinFoldThumbnailPolicy::kPreviewCacheMaxPx) / static_cast<double>(maxDim);
        const int dstW = (std::max)(1, static_cast<int>(std::lround(cropped.cols * ratio)));
        const int dstH = (std::max)(1, static_cast<int>(std::lround(cropped.rows * ratio)));
        cv::resize(cropped, resized, cv::Size(dstW, dstH), 0.0, 0.0, cv::INTER_AREA);
    } else {
        resized = cropped.clone();
    }

    if (!convertMatToPremultipliedBgra(resized, m_foldPreviewBgra, hasTransparentPixels)) {
        return false;
    }

    if (isFoldHoverPeekEnabled()) {
        prepareFoldPeekCacheFromSource(src, hasTransparentPixels);
    }

    m_foldPreviewHasAlpha = hasTransparentPixels || m_usePerPixelAlpha;
    m_foldPreviewCenteredFit = plan.centeredFit;
    m_foldPreviewContainFit = plan.containFit;
    return !m_foldPreviewBgra.empty();
}

bool PinWindow::rebuildFoldPreviewForCurrentMode() {
    if (!m_folded) return false;
    cancelFoldHoverPeek();
    const bool wasCold = isCpuImageColdCompressed();
    const bool ok = prepareFoldPreviewCache(nullptr);
    if (wasCold) {
        (void)compressCpuImagesToCold();
    }
    return ok;
}

void PinWindow::onFoldedMouseMove() {
    if (!m_folded || !m_hwnd || !IsWindow(m_hwnd) || m_isDragging || m_clickThrough) {
        return;
    }
    if (!isFoldHoverPeekEnabled()) {
        cancelFoldHoverPeek();
        return;
    }
    if (PinContextMenu::instance().isOpen() || PinNotePopup::instance().isOpen()) {
        cancelFoldHoverPeek();
        return;
    }
    if (PinFoldPeekWindow::instance().isVisibleFor(m_hwnd)) {
        return;
    }
    if (!m_foldPeekTimerArmed) {
        m_foldPeekTimerArmed = true;
        SetTimer(m_hwnd, kTimerIdFoldHoverPeek, PinFoldThumbnailPolicy::kHoverPeekDelayMs, nullptr);
    }
}

void PinWindow::onFoldHoverPeekTimer() {
    if (m_hwnd && IsWindow(m_hwnd)) {
        KillTimer(m_hwnd, kTimerIdFoldHoverPeek);
    }
    m_foldPeekTimerArmed = false;

    if (!m_folded || !m_hwnd || !IsWindow(m_hwnd) || !IsWindowVisible(m_hwnd) ||
        m_isDragging || m_clickThrough || !isFoldHoverPeekEnabled()) {
        return;
    }
    if (PinContextMenu::instance().isOpen() || PinNotePopup::instance().isOpen()) {
        return;
    }

    POINT cursorPt{};
    RECT thumbRc{};
    if (!GetCursorPos(&cursorPt) || !GetWindowRect(m_hwnd, &thumbRc) || !PtInRect(&thumbRc, cursorPt)) {
        return;
    }

    // 若用户折叠后才在设置中打开「悬停缩略图轻预览」，惰性解一次轻量 <= 320px 缓冲并立即冷回压
    if (m_foldPeekBgra.empty()) {
        const bool wasCold = isCpuImageColdCompressed();
        const cv::Mat& src = activeDisplayImage();
        bool hasAlpha = m_foldPreviewHasAlpha;
        prepareFoldPeekCacheFromSource(src, hasAlpha);
        m_foldPreviewHasAlpha = hasAlpha || m_usePerPixelAlpha;
        if (wasCold) {
            (void)compressCpuImagesToCold();
        }
    }
    if (m_foldPeekBgra.empty()) {
        return;
    }

    const float dpiScale = tools3000::core::WinUtils::getUiScale(m_hwnd);
    const auto pal = FloatingGlassBar::resolveThemePalette();

    PinFoldPeekRequest req{};
    req.ownerHwnd = m_hwnd;
    req.thumbScreenRect = thumbRc;
    req.fullPreviewBgra = m_foldPeekBgra;
    req.origImageWidth = (m_origWidth > 0) ? m_origWidth : m_foldPeekBgra.cols;
    req.origImageHeight = (m_origHeight > 0) ? m_origHeight : m_foldPeekBgra.rows;
    req.hasAlpha = m_foldPreviewHasAlpha;
    req.isDarkTheme = pal.isDark;
    req.dpiScale = dpiScale;
    PinFoldPeekWindow::instance().showForPin(req);
}

bool PinWindow::ensureFoldPreviewBitmap() {
    if (m_foldPreviewBitmap) {
        return true;
    }
    if (!m_renderTarget || m_foldPreviewBgra.empty() ||
        m_foldPreviewBgra.cols <= 0 || m_foldPreviewBgra.rows <= 0) {
        return false;
    }
    D2D1_BITMAP_PROPERTIES bitmapProps = D2D1::BitmapProperties(
        D2D1::PixelFormat(DXGI_FORMAT_B8G8R8A8_UNORM, D2D1_ALPHA_MODE_PREMULTIPLIED));
    const HRESULT hr = m_renderTarget->CreateBitmap(
        D2D1::SizeU(static_cast<UINT32>(m_foldPreviewBgra.cols), static_cast<UINT32>(m_foldPreviewBgra.rows)),
        m_foldPreviewBgra.data,
        static_cast<UINT32>(m_foldPreviewBgra.step[0]),
        bitmapProps,
        m_foldPreviewBitmap.GetAddressOf());
    return SUCCEEDED(hr) && m_foldPreviewBitmap != nullptr;
}

void PinWindow::toggleFold(const POINT* triggerClientPt) {
    if (!m_hwnd) return;
    cancelFoldHoverPeek();
    endResizeDrag();
    stopZoomAnimation(false);
    const float dpiScale = m_hwnd ? tools3000::core::WinUtils::getUiScale(m_hwnd) : m_dpiScale;
    m_dpiScale = dpiScale;
    if (!m_folded) {
        if (m_cropMode) {
            cancelCropMode();
        }
        stopGifAnimTimer();
        PinFloatingBarWindow::instance().hideIfOwnedBy(m_hwnd);
        PinNoteCaptionWindow::instance().hideIfOwnedBy(m_hwnd);
        PinBorderChromeWindow::instance().hideIfOwnedBy(m_hwnd);
        GetWindowRect(m_hwnd, &m_unfoldedRect);
        const PinZoomAnchorMode anchorMode = configuredZoomAnchorMode();
        POINT synthesizedCursorClientPt{};
        const POINT* effectiveTriggerPt = triggerClientPt;
        if (anchorMode == PinZoomAnchorMode::Cursor &&
            effectiveTriggerPt == nullptr &&
            IsWindowVisible(m_hwnd)) {
            POINT screenPt{};
            if (GetCursorPos(&screenPt) && PtInRect(&m_unfoldedRect, screenPt)) {
                synthesizedCursorClientPt.x = screenPt.x - m_unfoldedRect.left;
                synthesizedCursorClientPt.y = screenPt.y - m_unfoldedRect.top;
                effectiveTriggerPt = &synthesizedCursorClientPt;
            }
        }
        (void)prepareFoldPreviewCache(effectiveTriggerPt);
        m_folded = true;
        m_foldedMoved = false;
        m_dragDidMoveWindow = false;
        clearTranslateBarState();
        m_bitmap.Reset();
        m_bitmapTiles.clear();
        m_uploadedBitmapWidth = 0;
        m_uploadedBitmapHeight = 0;
        (void)compressCpuImagesToCold();
        const SIZE foldSz = computeFoldCapsuleSize(dpiScale);
        const int foldW = foldSz.cx;
        const int foldH = foldSz.cy;
        HMONITOR mon = MonitorFromWindow(m_hwnd, MONITOR_DEFAULTTONEAREST);
        const RECT workArea = tools3000::core::dpi::workArea(mon);
        const POINT foldOrigin = PinFoldThumbnailPolicy::computeFoldWindowOrigin(
            m_unfoldedRect, foldSz, effectiveTriggerPt, workArea, anchorMode);
        SetWindowPos(m_hwnd, nullptr, foldOrigin.x, foldOrigin.y, foldW, foldH, SWP_NOZORDER | SWP_NOACTIVATE);
        resizeRenderTarget(static_cast<UINT>(foldW), static_cast<UINT>(foldH));
        if (!m_usePerPixelAlpha) {
            tools3000::core::WinUtils::applyUniversalRoundedCorners(
                m_hwnd, foldW, foldH, PinFoldThumbnailPolicy::computeThumbCornerRadiusPx(dpiScale));
        }
        render();
    } else {
        m_folded = false;
        const bool wasFoldedMoved = std::exchange(m_foldedMoved, false);
        m_dragDidMoveWindow = false;
        clearFoldPreviewCache();
        ensureImagesMaterialized();
        enforceGlobalPinMemoryBudget(this);
        RECT curRc{};
        GetWindowRect(m_hwnd, &curRc);
        const int w = (std::max)(1, static_cast<int>(m_origWidth * m_scale));
        const int h = (std::max)(1, static_cast<int>(m_origHeight * m_scale));
        const bool hasSavedUnfolded =
            (m_unfoldedRect.right > m_unfoldedRect.left) &&
            (m_unfoldedRect.bottom > m_unfoldedRect.top);
        HMONITOR mon = (!wasFoldedMoved && hasSavedUnfolded)
            ? MonitorFromRect(&m_unfoldedRect, MONITOR_DEFAULTTONEAREST)
            : MonitorFromWindow(m_hwnd, MONITOR_DEFAULTTONEAREST);
        const RECT workArea = tools3000::core::dpi::workArea(mon);
        const RECT unfoldRc = PinFoldThumbnailPolicy::computeUnfoldWindowRect(
            curRc, m_unfoldedRect, wasFoldedMoved, SIZE{w, h}, workArea);
        const float targetDpiScale = tools3000::core::WinUtils::getUiScaleForMonitor(mon);
        if (targetDpiScale > 0.0f && std::abs(targetDpiScale - m_dpiScale) > 0.001f) {
            m_dpiScale = targetDpiScale;
            m_cachedTextScale = 0.0f;
            m_uiLeadTextFormat.Reset();
            m_uiCenterTextFormat.Reset();
        }
        m_unfoldedRect = unfoldRc;
        SetWindowPos(m_hwnd, nullptr, unfoldRc.left, unfoldRc.top, w, h, SWP_NOZORDER | SWP_NOACTIVATE);
        const float finalDpiScale = tools3000::core::WinUtils::getUiScale(m_hwnd);
        if (finalDpiScale > 0.0f && std::abs(finalDpiScale - m_dpiScale) > 0.001f) {
            m_dpiScale = finalDpiScale;
            m_cachedTextScale = 0.0f;
            m_uiLeadTextFormat.Reset();
            m_uiCenterTextFormat.Reset();
        }
        updateWindowCornerRegion();
        resizeRenderTarget(static_cast<UINT>(w), static_cast<UINT>(h));
        syncUploadedTextureResolutionIfNeeded(w, h);
        render();
        if (isGifPlaying()) {
            scheduleNextGifFrameTimer();
        }
    }
    PinSessionStore::instance().scheduleSave();
}

void PinWindow::renderFoldedThumbnail(D2D1_SIZE_F size, bool isDark, const D2D1_COLOR_F& textPrimary) {
    const float dpiScale = m_hwnd ? tools3000::core::WinUtils::getUiScale(m_hwnd) : m_dpiScale;
    m_dpiScale = dpiScale;
    const tools3000::core::AccentColorRGB themeRgb = FloatingGlassBar::effectiveAccentRGB();
    const bool hasThumbBmp = ensureFoldPreviewBitmap();
    const bool hasGroup = (m_groupId >= PinGroupConstants::kMinGroupId);

    ComPtr<ID2D1SolidColorBrush> bgBrush, textBrush, borderBrush, innerHighlightBrush;
    const D2D1_COLOR_F opaqueBg = isDark
        ? D2D1::ColorF(0.11f, 0.13f, 0.17f, 0.96f)
        : D2D1::ColorF(0.95f, 0.96f, 0.98f, 0.98f);
    m_renderTarget->CreateSolidColorBrush(opaqueBg, bgBrush.GetAddressOf());
    m_renderTarget->CreateSolidColorBrush(textPrimary, textBrush.GetAddressOf());

    // 静置态保持 100% 干净轻量 1px 微晶边框（有分组或点击穿透时保留柔和色相标识），悬停态再轻亮强调边
    D2D1_COLOR_F foldBorderColor{};
    float foldStroke = 1.0f * dpiScale;
    if (m_clickThrough) {
        foldBorderColor = D2D1::ColorF(0.06f, 0.72f, 0.88f, m_isHovering ? 0.98f : 0.90f);
        foldStroke = (m_isHovering ? 1.8f : 1.4f) * dpiScale;
    } else if (hasGroup) {
        foldBorderColor = PinGroupPalette::accentColor(m_groupId, m_isHovering ? 1.0f : 0.86f);
        foldStroke = (m_isHovering ? 1.9f : 1.35f) * dpiScale;
    } else if (m_isHovering) {
        foldBorderColor = D2D1::ColorF(themeRgb.r, themeRgb.g, themeRgb.b, 0.96f);
        foldStroke = 1.8f * dpiScale;
    } else {
        foldBorderColor = isDark
            ? D2D1::ColorF(1.0f, 1.0f, 1.0f, 0.20f)
            : D2D1::ColorF(0.08f, 0.11f, 0.16f, 0.16f);
        foldStroke = 1.0f * dpiScale;
    }
    m_renderTarget->CreateSolidColorBrush(foldBorderColor, borderBrush.GetAddressOf());
    m_renderTarget->CreateSolidColorBrush(
        isDark ? D2D1::ColorF(1.0f, 1.0f, 1.0f, 0.16f) : D2D1::ColorF(1.0f, 1.0f, 1.0f, 0.62f),
        innerHighlightBrush.GetAddressOf());

    const float foldInset = foldStroke * 0.5f;
    const float cornerR = static_cast<float>(PinFoldThumbnailPolicy::computeThumbCornerRadiusPx(dpiScale));
    const float capsuleR = (std::max)(2.0f, cornerR - foldInset);
    const D2D1_RECT_F cardRect = D2D1::RectF(
        foldInset,
        foldInset,
        (std::max)(foldInset + 1.0f, size.width - foldInset),
        (std::max)(foldInset + 1.0f, size.height - foldInset));
    const D2D1_ROUNDED_RECT capsule = D2D1::RoundedRect(cardRect, capsuleR, capsuleR);

    ComPtr<ID2D1RoundedRectangleGeometry> clipGeom;
    bool layerPushed = false;
    if (m_d2dFactory &&
        SUCCEEDED(m_d2dFactory->CreateRoundedRectangleGeometry(&capsule, clipGeom.GetAddressOf())) &&
        clipGeom) {
        m_renderTarget->PushLayer(
            D2D1::LayerParameters(cardRect, clipGeom.Get(), D2D1_ANTIALIAS_MODE_PER_PRIMITIVE),
            nullptr);
        layerPushed = true;
    }

    if (bgBrush) {
        m_renderTarget->FillRoundedRectangle(&capsule, bgBrush.Get());
    }

    if (hasThumbBmp && m_foldPreviewHasAlpha) {
        ComPtr<ID2D1SolidColorBrush> checkerLight, checkerDark;
        m_renderTarget->CreateSolidColorBrush(
            isDark ? D2D1::ColorF(0.20f, 0.22f, 0.27f, 0.96f) : D2D1::ColorF(0.98f, 0.98f, 0.99f, 0.98f),
            checkerLight.GetAddressOf());
        m_renderTarget->CreateSolidColorBrush(
            isDark ? D2D1::ColorF(0.14f, 0.16f, 0.20f, 0.96f) : D2D1::ColorF(0.89f, 0.91f, 0.94f, 0.98f),
            checkerDark.GetAddressOf());
        const float cell = (std::max)(5.0f, std::round(6.0f * dpiScale));
        if (checkerLight && checkerDark) {
            for (float y = cardRect.top; y < cardRect.bottom; y += cell) {
                const int rowIdx = static_cast<int>((y - cardRect.top) / cell);
                for (float x = cardRect.left; x < cardRect.right; x += cell) {
                    const int colIdx = static_cast<int>((x - cardRect.left) / cell);
                    const D2D1_RECT_F cellRc = D2D1::RectF(
                        x, y,
                        (std::min)(cardRect.right, x + cell),
                        (std::min)(cardRect.bottom, y + cell));
                    m_renderTarget->FillRectangle(cellRc, ((rowIdx + colIdx) & 1) ? checkerDark.Get() : checkerLight.Get());
                }
            }
        }
    }

    if (hasThumbBmp) {
        const D2D1_SIZE_F bmpSz = m_foldPreviewBitmap->GetSize();
        const float innerW = (std::max)(1.0f, cardRect.right - cardRect.left);
        const float innerH = (std::max)(1.0f, cardRect.bottom - cardRect.top);
        D2D1_RECT_F dstRect = cardRect;
        if (m_foldPreviewCenteredFit && bmpSz.width > 0.0f && bmpSz.height > 0.0f) {
            const float availW = (std::max)(8.0f, innerW - 6.0f * dpiScale);
            const float availH = (std::max)(8.0f, innerH - 6.0f * dpiScale);
            const float scaleFit = (std::min)({1.0f, availW / bmpSz.width, availH / bmpSz.height});
            const float drawW = bmpSz.width * scaleFit;
            const float drawH = bmpSz.height * scaleFit;
            const float dx = cardRect.left + (innerW - drawW) * 0.5f;
            const float dy = cardRect.top + (innerH - drawH) * 0.5f;
            dstRect = D2D1::RectF(dx, dy, dx + drawW, dy + drawH);
        } else if (m_foldPreviewContainFit && bmpSz.width > 0.0f && bmpSz.height > 0.0f) {
            // Smart / Full 模式保持零额外裁边：按等比 contain 清晰铺入自适应比例卡片
            const float scaleFit = (std::min)(innerW / bmpSz.width, innerH / bmpSz.height);
            const float drawW = bmpSz.width * scaleFit;
            const float drawH = bmpSz.height * scaleFit;
            const float dx = cardRect.left + (innerW - drawW) * 0.5f;
            const float dy = cardRect.top + (innerH - drawH) * 0.5f;
            dstRect = D2D1::RectF(dx, dy, dx + drawW, dy + drawH);
        } else if (bmpSz.width > 0.0f && bmpSz.height > 0.0f) {
            // Corner 模式沿用 #368 满铺方砖效果
            const float scaleCover = (std::max)(innerW / bmpSz.width, innerH / bmpSz.height);
            const float drawW = bmpSz.width * scaleCover;
            const float drawH = bmpSz.height * scaleCover;
            const float dx = cardRect.left + (innerW - drawW) * 0.5f;
            const float dy = cardRect.top + (innerH - drawH) * 0.5f;
            dstRect = D2D1::RectF(dx, dy, dx + drawW, dy + drawH);
        }

        ComPtr<ID2D1DeviceContext> dc;
        m_renderTarget.As(&dc);
        if (dc) {
            dc->DrawBitmap(
                m_foldPreviewBitmap.Get(),
                &dstRect,
                1.0f,
                D2D1_INTERPOLATION_MODE_HIGH_QUALITY_CUBIC,
                nullptr,
                nullptr);
        } else {
            m_renderTarget->DrawBitmap(
                m_foldPreviewBitmap.Get(),
                dstRect,
                1.0f,
                D2D1_BITMAP_INTERPOLATION_MODE_LINEAR);
        }
    } else {
        const float pad = 12.0f * dpiScale;
        const D2D1_RECT_F fallbackIcon = D2D1::RectF(
            cardRect.left + pad,
            cardRect.top + pad,
            (std::max)(cardRect.left + pad + 1.0f, cardRect.right - pad),
            (std::max)(cardRect.top + pad + 1.0f, cardRect.bottom - pad));
        CaptureVectorIcons::renderIcon(
            m_renderTarget.Get(), m_d2dFactory.Get(),
            CaptureIconId::ActionFold, fallbackIcon, textBrush.Get(), dpiScale);
    }

    // Issue #471：静置态彻底移除右下角常驻深色展开角标（0 遮挡）；仅在鼠标悬停时轻柔浮现展开提示角标
    if (m_isHovering) {
        const float hoverStrength = std::clamp(m_hoverAlpha > 0.01f ? m_hoverAlpha : 0.85f, 0.25f, 1.0f);
        const float badgeSide = 16.0f * dpiScale;
        const float badgeMargin = 3.5f * dpiScale;
        const D2D1_RECT_F badgeRc = D2D1::RectF(
            (std::max)(cardRect.left + 2.0f, cardRect.right - badgeMargin - badgeSide),
            (std::max)(cardRect.top + 2.0f, cardRect.bottom - badgeMargin - badgeSide),
            cardRect.right - badgeMargin,
            cardRect.bottom - badgeMargin);
        const D2D1_ROUNDED_RECT badgeRr = D2D1::RoundedRect(badgeRc, 4.5f * dpiScale, 4.5f * dpiScale);
        ComPtr<ID2D1SolidColorBrush> badgeBg, badgeIcon;
        m_renderTarget->CreateSolidColorBrush(
            D2D1::ColorF(0.08f, 0.10f, 0.14f, 0.78f * hoverStrength),
            badgeBg.GetAddressOf());
        m_renderTarget->CreateSolidColorBrush(
            D2D1::ColorF(1.0f, 1.0f, 1.0f, 0.96f * hoverStrength),
            badgeIcon.GetAddressOf());
        if (badgeBg) m_renderTarget->FillRoundedRectangle(&badgeRr, badgeBg.Get());
        if (badgeIcon) {
            const float inset = 2.5f * dpiScale;
            const D2D1_RECT_F iconRc = D2D1::RectF(
                badgeRc.left + inset, badgeRc.top + inset,
                badgeRc.right - inset, badgeRc.bottom - inset);
            CaptureVectorIcons::renderIcon(
                m_renderTarget.Get(), m_d2dFactory.Get(),
                CaptureIconId::ActionFold, iconRc, badgeIcon.Get(), dpiScale);
        }
    }

    if (layerPushed) {
        m_renderTarget->PopLayer();
    }

    if (innerHighlightBrush) {
        const float innerOffset = foldInset + 1.0f * dpiScale;
        const D2D1_ROUNDED_RECT innerRr = D2D1::RoundedRect(
            D2D1::RectF(
                innerOffset, innerOffset,
                (std::max)(innerOffset + 1.0f, size.width - innerOffset),
                (std::max)(innerOffset + 1.0f, size.height - innerOffset)),
            (std::max)(1.0f, capsuleR - 1.0f * dpiScale),
            (std::max)(1.0f, capsuleR - 1.0f * dpiScale));
        m_renderTarget->DrawRoundedRectangle(&innerRr, innerHighlightBrush.Get(), 0.75f * dpiScale);
    }
    if (borderBrush) {
        m_renderTarget->DrawRoundedRectangle(&capsule, borderBrush.Get(), foldStroke);
    }
}

}  // namespace tools3000::capture

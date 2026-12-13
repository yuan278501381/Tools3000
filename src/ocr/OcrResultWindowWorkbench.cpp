// ─────────────────────────────────────────────────────────────────────────────
// OcrResultWindowWorkbench.cpp — 独立原位 OCR 工作台（原位划字 / 纯净版面还原 /
// 左右对照 / 窗内原位翻译 / 0ms 升格贴图 / 表格重建复制）
//
// 职责:
//   - 与 OcrResultWindow.cpp 共享同一窗口实例，严格保持 DIP（绝不反向依赖 PinWindow）
//   - 提供原图底图与纯净坐标版面双原位渲染模式，彻底满足 #139 与 #118 诉求
//   - 提供离屏 Direct2D 渲染导出接口供防回退单测与视觉验图复核
//
// 版权声明: Copyright (c) 2026 Yy1 (yuan278501381). All rights reserved.
// ─────────────────────────────────────────────────────────────────────────────

#include "OcrResultWindow.h"
#include "OcrResultStyle.h"
#include "ocr/DeepOcrEngine.h"
#include "ocr/OcrModelGuidePolicy.h"
#include "core/config/ConfigManager.h"
#include "core/events/MainThreadDispatcher.h"
#include "core/i18n/UiI18n.h"
#include "core/logger/Logger.h"
#include "core/utils/DWriteFontUtils.h"
#include "core/utils/WinUtils.h"

#include <opencv2/imgproc.hpp>
#include <algorithm>
#include <cmath>
#include <cstring>

namespace tools3000::ocr {
namespace {

constexpr UINT CopyStateTimerIdWb = 2;
constexpr UINT LoadingAnimTimerIdWb = 3;
constexpr UINT DeepOcrPollTimerIdWb = 4;
constexpr UINT FadeTimerIdWb = 1;
constexpr UINT FadeIntervalMsWb = 16;
constexpr UINT LoadingAnimIntervalMsWb = 33;
constexpr UINT CopyStateDurationMsWb = 2000;
constexpr float BaseSplitGap = 12.0f;

cv::Mat ensurePremultipliedBgra(const cv::Mat& src) {
    if (src.empty()) return {};
    cv::Mat bgra;
    if (src.type() == CV_8UC4) {
        bgra = src.clone();
    } else if (src.type() == CV_8UC3) {
        cv::cvtColor(src, bgra, cv::COLOR_BGR2BGRA);
    } else if (src.type() == CV_8UC1) {
        cv::cvtColor(src, bgra, cv::COLOR_GRAY2BGRA);
    } else {
        cv::Mat converted;
        src.convertTo(converted, CV_8U);
        if (converted.channels() == 3) {
            cv::cvtColor(converted, bgra, cv::COLOR_BGR2BGRA);
        } else if (converted.channels() == 4) {
            bgra = std::move(converted);
        } else {
            cv::cvtColor(converted, bgra, cv::COLOR_GRAY2BGRA);
        }
    }
    // 统一预乘 Alpha 并确保不透明截图像素 alpha=255
    for (int y = 0; y < bgra.rows; ++y) {
        auto* row = bgra.ptr<cv::Vec4b>(y);
        for (int x = 0; x < bgra.cols; ++x) {
            const uint8_t a = row[x][3];
            if (a < 255) {
                row[x][0] = static_cast<uint8_t>((static_cast<uint32_t>(row[x][0]) * a + 127u) / 255u);
                row[x][1] = static_cast<uint8_t>((static_cast<uint32_t>(row[x][1]) * a + 127u) / 255u);
                row[x][2] = static_cast<uint8_t>((static_cast<uint32_t>(row[x][2]) * a + 127u) / 255u);
            }
        }
    }
    return bgra;
}

bool rectIntersects(const D2D1_RECT_F& a, const D2D1_RECT_F& b) noexcept {
    return a.left <= b.right && a.right >= b.left && a.top <= b.bottom && a.bottom >= b.top;
}

} // namespace

void OcrResultWindow::releaseWorkbenchBitmaps() {
    m_sourceBitmap.Reset();
    m_translatedBitmap.Reset();
}

void OcrResultWindow::uploadWorkbenchBitmaps() {
    releaseWorkbenchBitmaps();
    if (!m_renderTarget) return;

    const D2D1_BITMAP_PROPERTIES props = D2D1::BitmapProperties(
        D2D1::PixelFormat(DXGI_FORMAT_B8G8R8A8_UNORM, D2D1_ALPHA_MODE_PREMULTIPLIED),
        96.0f, 96.0f);

    if (!m_sourceImageBgra.empty() && m_sourceImageBgra.type() == CV_8UC4) {
        m_renderTarget->CreateBitmap(
            D2D1::SizeU(static_cast<UINT32>(m_sourceImageBgra.cols),
                        static_cast<UINT32>(m_sourceImageBgra.rows)),
            m_sourceImageBgra.data,
            static_cast<UINT32>(m_sourceImageBgra.step),
            props,
            &m_sourceBitmap);
    }
    if (!m_translatedImageBgra.empty() && m_translatedImageBgra.type() == CV_8UC4) {
        m_renderTarget->CreateBitmap(
            D2D1::SizeU(static_cast<UINT32>(m_translatedImageBgra.cols),
                        static_cast<UINT32>(m_translatedImageBgra.rows)),
            m_translatedImageBgra.data,
            static_cast<UINT32>(m_translatedImageBgra.step),
            props,
            &m_translatedBitmap);
    }
}

void OcrResultWindow::computePaneRects(int clientW, int clientH,
                                       D2D1_RECT_F& outCanvasPane,
                                       D2D1_RECT_F& outTextPane) const noexcept {
    const float padding = OcrResultStyle::BasePadding * m_scale;
    const float header = OcrResultStyle::BaseHeaderHeight * m_scale;
    const float footer = OcrResultStyle::BaseFooterHeight * m_scale;
    const float vpLeft = padding;
    const float vpTop = header;
    const float vpRight = (std::max)(vpLeft + 1.0f, static_cast<float>(clientW) - padding);
    const float vpBottom = (std::max)(vpTop + 1.0f, static_cast<float>(clientH) - footer);

    const OcrViewMode mode = effectiveViewMode();
    if (mode == OcrViewMode::InPlace) {
        outCanvasPane = D2D1::RectF(vpLeft, vpTop, vpRight, vpBottom);
        outTextPane = {};
    } else if (mode == OcrViewMode::Split) {
        const float gap = BaseSplitGap * m_scale;
        const float totalW = (std::max)(2.0f, vpRight - vpLeft - gap);
        const float leftW = std::floor(totalW * 0.52f);
        outCanvasPane = D2D1::RectF(vpLeft, vpTop, vpLeft + leftW, vpBottom);
        outTextPane = D2D1::RectF(vpLeft + leftW + gap, vpTop, vpRight, vpBottom);
    } else {
        outCanvasPane = {};
        outTextPane = D2D1::RectF(vpLeft, vpTop, vpRight, vpBottom);
    }
}

bool OcrResultWindow::computeImageDestRect(const D2D1_RECT_F& canvasPane,
                                           D2D1_RECT_F& outImageRect,
                                           float& outImgScale) const noexcept {
    const cv::Mat& activeImg = (m_showingTranslated && !m_translatedImageBgra.empty())
        ? m_translatedImageBgra
        : m_sourceImageBgra;
    if (activeImg.empty() || activeImg.cols <= 0 || activeImg.rows <= 0) {
        outImageRect = {};
        outImgScale = 1.0f;
        return false;
    }
    const float inset = 8.0f * m_scale;
    const float availW = (std::max)(1.0f, (canvasPane.right - canvasPane.left) - inset * 2.0f);
    const float availH = (std::max)(1.0f, (canvasPane.bottom - canvasPane.top) - inset * 2.0f);
    const float fitScale = (std::min)(
        availW / static_cast<float>(activeImg.cols),
        availH / static_cast<float>(activeImg.rows));
    const float baseScale = (std::min)(fitScale, 1.5f * m_scale);
    const float effectiveScale = (std::max)(0.05f, baseScale * std::clamp(m_canvasZoom, 0.5f, 4.0f));
    const float drawW = static_cast<float>(activeImg.cols) * effectiveScale;
    const float drawH = static_cast<float>(activeImg.rows) * effectiveScale;
    const float cx = (canvasPane.left + canvasPane.right) * 0.5f + m_canvasPanX;
    const float cy = (canvasPane.top + canvasPane.bottom) * 0.5f + m_canvasPanY;
    outImageRect = D2D1::RectF(cx - drawW * 0.5f, cy - drawH * 0.5f,
                               cx + drawW * 0.5f, cy + drawH * 0.5f);
    outImgScale = effectiveScale;
    return true;
}

D2D1_RECT_F OcrResultWindow::mapImageRectToCanvas(const cv::Rect& box,
                                                  const D2D1_RECT_F& imgDestRect,
                                                  float imgScale) const noexcept {
    return D2D1::RectF(
        imgDestRect.left + static_cast<float>(box.x) * imgScale,
        imgDestRect.top + static_cast<float>(box.y) * imgScale,
        imgDestRect.left + static_cast<float>(box.x + box.width) * imgScale,
        imgDestRect.top + static_cast<float>(box.y + box.height) * imgScale);
}

int OcrResultWindow::hitTestCanvasOcrLine(POINT clientPt, const D2D1_RECT_F& canvasPane) const noexcept {
    if (m_ocrLines.empty() || m_showingTranslated) return -1;
    if (clientPt.x < canvasPane.left || clientPt.x > canvasPane.right ||
        clientPt.y < canvasPane.top || clientPt.y > canvasPane.bottom) {
        return -1;
    }
    D2D1_RECT_F imgRect{};
    float imgScale = 1.0f;
    if (!computeImageDestRect(canvasPane, imgRect, imgScale)) return -1;
    const float pad = 3.0f * m_scale;
    for (int i = 0; i < static_cast<int>(m_ocrLines.size()); ++i) {
        const auto& box = m_ocrLines[i].box;
        if (box.width <= 0 || box.height <= 0) continue;
        const D2D1_RECT_F rc = mapImageRectToCanvas(box, imgRect, imgScale);
        if (clientPt.x >= rc.left - pad && clientPt.x <= rc.right + pad &&
            clientPt.y >= rc.top - pad && clientPt.y <= rc.bottom + pad) {
            return i;
        }
    }
    return -1;
}

int OcrResultWindow::hitTestCanvasQrCode(POINT clientPt, const D2D1_RECT_F& canvasPane) const noexcept {
    if (m_ocrQrCodes.empty() || m_showingTranslated) return -1;
    if (clientPt.x < canvasPane.left || clientPt.x > canvasPane.right ||
        clientPt.y < canvasPane.top || clientPt.y > canvasPane.bottom) {
        return -1;
    }
    D2D1_RECT_F imgRect{};
    float imgScale = 1.0f;
    if (!computeImageDestRect(canvasPane, imgRect, imgScale)) return -1;
    for (int i = 0; i < static_cast<int>(m_ocrQrCodes.size()); ++i) {
        const auto& box = m_ocrQrCodes[i].boundingBox;
        if (box.width <= 0 || box.height <= 0) continue;
        const D2D1_RECT_F rc = mapImageRectToCanvas(box, imgRect, imgScale);
        if (clientPt.x >= rc.left && clientPt.x <= rc.right &&
            clientPt.y >= rc.top && clientPt.y <= rc.bottom) {
            return i;
        }
    }
    return -1;
}

void OcrResultWindow::updateMarqueeCanvasSelection(const D2D1_RECT_F& canvasPane) {
    m_selectedCanvasLines.clear();
    if (m_ocrLines.empty()) return;
    D2D1_RECT_F imgRect{};
    float imgScale = 1.0f;
    if (!computeImageDestRect(canvasPane, imgRect, imgScale)) return;

    const D2D1_RECT_F marquee = D2D1::RectF(
        static_cast<float>((std::min)(m_marqueeStartPt.x, m_marqueeCurPt.x)),
        static_cast<float>((std::min)(m_marqueeStartPt.y, m_marqueeCurPt.y)),
        static_cast<float>((std::max)(m_marqueeStartPt.x, m_marqueeCurPt.x)),
        static_cast<float>((std::max)(m_marqueeStartPt.y, m_marqueeCurPt.y)));

    for (int i = 0; i < static_cast<int>(m_ocrLines.size()); ++i) {
        const auto& box = m_ocrLines[i].box;
        if (box.width <= 0 || box.height <= 0) continue;
        const D2D1_RECT_F rc = mapImageRectToCanvas(box, imgRect, imgScale);
        if (rectIntersects(marquee, rc)) {
            m_selectedCanvasLines.push_back(i);
        }
    }
}

void OcrResultWindow::selectInPlaceLine(int index, bool append) {
    if (index < 0 || index >= static_cast<int>(m_ocrLines.size())) {
        if (!append) m_selectedCanvasLines.clear();
        return;
    }
    if (!append) {
        m_selectedCanvasLines.clear();
        m_selectedCanvasLines.push_back(index);
    } else if (std::find(m_selectedCanvasLines.begin(), m_selectedCanvasLines.end(), index) == m_selectedCanvasLines.end()) {
        m_selectedCanvasLines.push_back(index);
        std::sort(m_selectedCanvasLines.begin(), m_selectedCanvasLines.end());
    }
    if (effectiveViewMode() == OcrViewMode::Split && index < static_cast<int>(m_lines.size())) {
        scrollTextLineIntoView(index);
    }
    if (m_hwnd && IsWindowVisible(m_hwnd)) render();
}

std::string OcrResultWindow::selectedInPlaceTextUtf8() const {
    if (m_selectedCanvasLines.empty()) return {};
    std::string out;
    for (size_t k = 0; k < m_selectedCanvasLines.size(); ++k) {
        const int idx = m_selectedCanvasLines[k];
        if (idx < 0 || idx >= static_cast<int>(m_ocrLines.size())) continue;
        if (!out.empty()) out += "\r\n";
        out += m_ocrLines[idx].text;
    }
    return out;
}

void OcrResultWindow::scrollTextLineIntoView(int lineIdx) {
    if (lineIdx < 0 || lineIdx >= static_cast<int>(m_lines.size()) || !m_hwnd) return;
    RECT client{};
    GetClientRect(m_hwnd, &client);
    const float header = OcrResultStyle::BaseHeaderHeight * m_scale;
    const float footer = OcrResultStyle::BaseFooterHeight * m_scale;
    const float vpH = (std::max)(1.0f, static_cast<float>(client.bottom - client.top) - header - footer);
    const auto& item = m_lines[lineIdx];
    if (item.topY < m_scrollY) {
        m_scrollY = std::clamp(item.topY - 8.0f * m_scale, 0.0f, m_maxScroll);
    } else if (item.topY + item.height > m_scrollY + vpH) {
        m_scrollY = std::clamp(item.topY + item.height - vpH + 8.0f * m_scale, 0.0f, m_maxScroll);
    }
}

void OcrResultWindow::showWorkbenchLoading(const cv::Mat& previewImage,
                                           const RECT* anchorRect,
                                           const std::wstring& statusBadge) {
    const bool hasAnchor = (anchorRect != nullptr && anchorRect->right > anchorRect->left &&
                            anchorRect->bottom > anchorRect->top);
    const RECT capturedAnchor = hasAnchor ? *anchorRect : RECT{};
    cv::Mat previewCopy = previewImage.empty() ? cv::Mat{} : previewImage.clone();

    auto& dispatcher = tools3000::core::MainThreadDispatcher::instance();
    if (m_hwnd && GetWindowThreadProcessId(m_hwnd, nullptr) != GetCurrentThreadId()) {
        dispatcher.post([this, img = std::move(previewCopy), hasAnchor, capturedAnchor, statusBadge]() {
            showWorkbenchLoading(img, hasAnchor ? &capturedAnchor : nullptr, statusBadge);
        });
        return;
    }
    if (!m_hwnd && dispatcher.isInitialized() && !dispatcher.isOwnerThread()) {
        dispatcher.post([this, img = std::move(previewCopy), hasAnchor, capturedAnchor, statusBadge]() {
            showWorkbenchLoading(img, hasAnchor ? &capturedAnchor : nullptr, statusBadge);
        });
        return;
    }

    if ((!m_hwnd || !IsWindow(m_hwnd)) && !initialize()) return;

    auto& cfg = tools3000::core::ConfigManager::instance();
    m_viewMode = parseViewMode(cfg.get<std::string>("/ocr/resultViewMode", "inplace"));
    m_inPlaceStyle = parseInPlaceStyle(cfg.get<std::string>("/ocr/inPlaceCanvasStyle", "overlay"));

    const bool alreadyVisible = IsWindowVisible(m_hwnd) != FALSE;
    if (hasAnchor) {
        m_hasAnchorRect = true;
        m_anchorRect = capturedAnchor;
    } else if (!alreadyVisible) {
        m_hasAnchorRect = false;
        m_anchorRect = {};
    }

    m_sourceImageBgra = ensurePremultipliedBgra(previewCopy);
    m_translatedImageBgra.release();
    m_ocrLines.clear();
    m_ocrQrCodes.clear();
    m_detectedTable = {};
    m_translation = {};
    m_showingTranslated = false;
    m_translatingInFlight = false;
    m_canvasZoom = 1.0f;
    m_canvasPanX = 0.0f;
    m_canvasPanY = 0.0f;
    m_selectedCanvasLines.clear();
    m_hoverCanvasLine = -1;
    m_hoverCanvasQr = -1;
    m_onPinToDesktop = {};
    m_onRequestTranslate = {};
    m_onRequestReRecognize = {};
    m_engineSources.clear();
    m_btnDeepGuideRect = {};
    m_btnDeepGuideDismissRect = {};
    m_hoverDeepGuide = false;
    m_hoverDeepGuideDismiss = false;
    m_pressedDeepGuide = false;
    m_pressedDeepGuideDismiss = false;
    m_waitingDeepOcrUpgrade = false;
    m_deepOcrRerunInFlight = false;
    ++m_deepOcrRerunGeneration;
    if (m_hwnd) KillTimer(m_hwnd, DeepOcrPollTimerIdWb);

    const bool isZh = tools3000::core::isUiLanguageChinese();
    const std::string loadingLabel = tools3000::core::trUtf8CstrFor(isZh, "正在识别...", "Recognizing...");
    m_rawUnmergedText = loadingLabel;
    m_rawUnmergedWide = tools3000::core::WinUtils::utf8ToWstring(loadingLabel);
    m_text = m_rawUnmergedText;
    m_wideText = m_rawUnmergedWide;
    m_statusBadge = statusBadge;
    m_statusDetail.clear();
    m_isLoadingState = true;
    m_loadingSpinAngle = 0.0f;
    m_loadingStartTick = GetTickCount64();
    m_copiedTime = 0;
    m_transientNotice.clear();
    m_transientNoticeUntil = 0;
    resetColorBrushes();
    clearSelection();
    uploadWorkbenchBitmaps();
    SetTimer(m_hwnd, LoadingAnimTimerIdWb, LoadingAnimIntervalMsWb, nullptr);

    if (!alreadyVisible || hasAnchor) {
        updatePlacement();
    } else {
        rebuildTextLayout();
    }
    if (!alreadyVisible) {
        m_showTime = GetTickCount64();
        m_currentAlpha = 0.0f;
        ShowWindow(m_hwnd, SW_SHOW);
        SetTimer(m_hwnd, FadeTimerIdWb, FadeIntervalMsWb, nullptr);
    } else {
        KillTimer(m_hwnd, FadeTimerIdWb);
        m_currentAlpha = 255.0f;
    }
    SetForegroundWindow(m_hwnd);
    SetFocus(m_hwnd);
    render();
}

void OcrResultWindow::showWorkbenchResult(const OcrWorkbenchPayload& payload, const RECT* anchorRect) {
    const bool hasAnchor = (anchorRect != nullptr && anchorRect->right > anchorRect->left &&
                            anchorRect->bottom > anchorRect->top);
    const RECT capturedAnchor = hasAnchor ? *anchorRect : RECT{};

    auto& dispatcher = tools3000::core::MainThreadDispatcher::instance();
    if (m_hwnd && GetWindowThreadProcessId(m_hwnd, nullptr) != GetCurrentThreadId()) {
        dispatcher.post([this, payload, hasAnchor, capturedAnchor]() {
            showWorkbenchResult(payload, hasAnchor ? &capturedAnchor : nullptr);
        });
        return;
    }
    if (!m_hwnd && dispatcher.isInitialized() && !dispatcher.isOwnerThread()) {
        dispatcher.post([this, payload, hasAnchor, capturedAnchor]() {
            showWorkbenchResult(payload, hasAnchor ? &capturedAnchor : nullptr);
        });
        return;
    }

    if ((!m_hwnd || !IsWindow(m_hwnd)) && !initialize()) return;

    auto& cfg = tools3000::core::ConfigManager::instance();
    m_viewMode = parseViewMode(cfg.get<std::string>("/ocr/resultViewMode", "inplace"));
    m_inPlaceStyle = parseInPlaceStyle(cfg.get<std::string>("/ocr/inPlaceCanvasStyle", "overlay"));

    const bool alreadyVisible = IsWindowVisible(m_hwnd) != FALSE;
    if (hasAnchor) {
        m_hasAnchorRect = true;
        m_anchorRect = capturedAnchor;
    } else if (!alreadyVisible) {
        m_hasAnchorRect = false;
        m_anchorRect = {};
    }

    m_sourceImageBgra = ensurePremultipliedBgra(payload.sourceImage);
    m_ocrLines = payload.lines;
    m_ocrQrCodes = payload.qrCodes;
    m_detectedTable = OcrTableReconstructor::reconstruct(m_ocrLines);
    m_translation = payload.initialTranslation;
    m_translatedImageBgra = ensurePremultipliedBgra(m_translation.translatedImage);
    m_showingTranslated = payload.autoOpenTranslated && m_translation.valid();
    if (m_showingTranslated && m_viewMode == OcrViewMode::Text && !m_sourceImageBgra.empty()) {
        m_viewMode = OcrViewMode::InPlace;
    }
    m_translatingInFlight = false;
    m_translateRequestId = 0;
    m_onPinToDesktop = payload.onPinToDesktop;
    m_onRequestTranslate = payload.onRequestTranslate;
    m_onRequestReRecognize = payload.onRequestReRecognize;
    m_engineSources = payload.engineSources;
    m_btnDeepGuideRect = {};
    m_btnDeepGuideDismissRect = {};
    m_hoverDeepGuide = false;
    m_hoverDeepGuideDismiss = false;
    m_pressedDeepGuide = false;
    m_pressedDeepGuideDismiss = false;
    const bool wasAutoRerun = m_deepOcrRerunInFlight;
    m_deepOcrRerunInFlight = false;
    if (!wasAutoRerun) {
        ++m_deepOcrRerunGeneration;
        m_waitingDeepOcrUpgrade = false;
    }
    m_canvasZoom = 1.0f;
    m_canvasPanX = 0.0f;
    m_canvasPanY = 0.0f;
    m_selectedCanvasLines.clear();
    m_hoverCanvasLine = -1;
    m_hoverCanvasQr = -1;
    m_isMarqueeSelecting = false;

    std::string textToShow = payload.fullText;
    if (textToShow.empty()) {
        for (const auto& r : m_ocrLines) {
            if (!textToShow.empty()) textToShow += "\r\n";
            textToShow += r.text;
        }
        if (textToShow.empty()) {
            for (const auto& q : m_ocrQrCodes) {
                if (!textToShow.empty()) textToShow += "\r\n";
                textToShow += q.text;
            }
        }
    }
    if (textToShow.empty()) {
        const bool zh = tools3000::core::isUiLanguageChinese();
        textToShow = tools3000::core::trUtf8CstrFor(zh, "未识别到文字", "No text recognized");
    }

    m_rawUnmergedText = textToShow;
    m_rawUnmergedWide = tools3000::core::WinUtils::utf8ToWstring(textToShow);
    m_statusBadge = payload.statusBadge;
    m_statusDetail = payload.statusDetail;
    m_statusBadgeRect = {};
    m_hoverStatusBadge = false;
    m_isLoadingState = false;
    KillTimer(m_hwnd, LoadingAnimTimerIdWb);
    m_loadingStartTick = 0;
    m_mergeParagraphs = false;
    m_editedSinceModeSwitch = false;
    m_editUndoStack.clear();
    m_text = m_rawUnmergedText;
    m_wideText = m_rawUnmergedWide;
    m_scrollY = 0.0f;
    m_maxScroll = 0.0f;
    m_totalContentHeight = 0.0f;
    m_copiedTime = 0;
    m_copySucceeded = false;
    m_copiedSelection = false;
    m_copiedWord = false;
    m_transientNotice.clear();
    m_transientNoticeUntil = 0;
    if (wasAutoRerun && !OcrModelGuidePolicy::usedWindowsOcrFallback(m_engineSources)) {
        m_transientNotice = tools3000::core::trW(
            L"高精度离线引擎已就绪并已重新识别",
            L"Offline HD OCR ready & re-recognized");
        m_transientNoticeUntil = GetTickCount64() + 3200;
        SetTimer(m_hwnd, CopyStateTimerIdWb, 3200, nullptr);
    }
    resetColorBrushes();
    clearSelection();
    if (m_transientNotice.empty()) {
        KillTimer(m_hwnd, CopyStateTimerIdWb);
    }
    if (DeepOcrEngine::instance().getModelStatus().downloading) {
        m_waitingDeepOcrUpgrade = true;
        SetTimer(m_hwnd, DeepOcrPollTimerIdWb, OcrModelGuidePolicy::kProgressPollIntervalMs, nullptr);
    } else {
        KillTimer(m_hwnd, DeepOcrPollTimerIdWb);
    }
    uploadWorkbenchBitmaps();

    updatePlacement();
    if (!alreadyVisible) {
        m_showTime = GetTickCount64();
        m_currentAlpha = 0.0f;
        ShowWindow(m_hwnd, SW_SHOW);
        SetTimer(m_hwnd, FadeTimerIdWb, FadeIntervalMsWb, nullptr);
    } else {
        KillTimer(m_hwnd, FadeTimerIdWb);
        m_currentAlpha = 255.0f;
    }
    SetForegroundWindow(m_hwnd);
    SetFocus(m_hwnd);
    render();
}

void OcrResultWindow::setViewMode(OcrViewMode mode, bool persist) {
    if (!hasWorkbenchImage() && mode != OcrViewMode::Text) {
        mode = OcrViewMode::Text;
    }
    if (m_viewMode == mode) return;
    m_viewMode = mode;
    if (persist) {
        tools3000::core::ConfigManager::instance().set("/ocr/resultViewMode", std::string(viewModeToString(mode)));
    }
    m_canvasZoom = 1.0f;
    m_canvasPanX = 0.0f;
    m_canvasPanY = 0.0f;
    if (m_hwnd && IsWindow(m_hwnd)) {
        updatePlacement();
        if (IsWindowVisible(m_hwnd)) render();
    }
}

void OcrResultWindow::setInPlaceStyle(OcrInPlaceStyle style, bool persist) {
    if (m_inPlaceStyle == style) return;
    m_inPlaceStyle = style;
    if (persist) {
        tools3000::core::ConfigManager::instance().set(
            "/ocr/inPlaceCanvasStyle", std::string(inPlaceStyleToString(style)));
    }
    if (m_hwnd && IsWindowVisible(m_hwnd)) render();
}

bool OcrResultWindow::triggerInWindowTranslate(const std::string& targetLangCode) {
    if (!hasWorkbenchImage()) return false;
    if (m_translatingInFlight) return true;
    if (m_translation.valid() && targetLangCode.empty()) {
        return toggleShowTranslated();
    }
    if (!m_onRequestTranslate) return false;

    const uint64_t reqId = ++m_translateRequestId;
    m_translatingInFlight = true;
    const bool zh = tools3000::core::isUiLanguageChinese();
    m_transientNotice = zh ? L"正在翻译..." : L"Translating...";
    m_transientNoticeUntil = GetTickCount64() + 30000ULL;
    if (m_hwnd) {
        SetTimer(m_hwnd, LoadingAnimTimerIdWb, LoadingAnimIntervalMsWb, nullptr);
        if (IsWindowVisible(m_hwnd)) render();
    }

    auto cb = m_onRequestTranslate;
    cb(reqId, targetLangCode, [this, reqId](bool ok, OcrWorkbenchTranslation result, std::wstring errorMsg) {
        auto applyResult = [this, reqId, ok, res = std::move(result), err = std::move(errorMsg)]() mutable {
            if (m_translateRequestId != reqId) return;
            m_translatingInFlight = false;
            if (m_hwnd && !m_isLoadingState) {
                KillTimer(m_hwnd, LoadingAnimTimerIdWb);
            }
            const bool chinese = tools3000::core::isUiLanguageChinese();
            if (ok && res.valid()) {
                m_translation = std::move(res);
                m_translatedImageBgra = ensurePremultipliedBgra(m_translation.translatedImage);
                uploadWorkbenchBitmaps();
                m_showingTranslated = true;
                if (m_viewMode == OcrViewMode::Text && hasWorkbenchImage()) {
                    m_viewMode = OcrViewMode::InPlace;
                    updatePlacement();
                }
                m_transientNotice = chinese ? L"原位翻译完成 (Tab 切原文)" : L"Translated (Tab: Original)";
                m_transientNoticeUntil = GetTickCount64() + 2600ULL;
            } else {
                m_transientNotice = !err.empty()
                    ? err
                    : (chinese ? L"翻译失败，请稍后重试" : L"Translation failed");
                m_transientNoticeUntil = GetTickCount64() + 3000ULL;
            }
            if (m_hwnd && IsWindowVisible(m_hwnd)) {
                SetTimer(m_hwnd, CopyStateTimerIdWb, CopyStateDurationMsWb, nullptr);
                render();
            }
        };
        auto& dispatcher = tools3000::core::MainThreadDispatcher::instance();
        if (dispatcher.isInitialized()) {
            dispatcher.post(std::move(applyResult));
        } else {
            applyResult();
        }
    });
    return true;
}

bool OcrResultWindow::toggleShowTranslated() {
    if (!m_translation.valid()) return false;
    m_showingTranslated = !m_showingTranslated;
    if (m_showingTranslated && m_viewMode == OcrViewMode::Text && hasWorkbenchImage()) {
        m_viewMode = OcrViewMode::InPlace;
        updatePlacement();
    }
    const bool zh = tools3000::core::isUiLanguageChinese();
    m_transientNotice = m_showingTranslated
        ? (zh ? L"译图模式 (Tab 切原文)" : L"Translated (Tab: Original)")
        : (zh ? L"原图识别模式 (Tab 切译图)" : L"Original (Tab: Translated)");
    m_transientNoticeUntil = GetTickCount64() + 1800ULL;
    if (m_hwnd && IsWindowVisible(m_hwnd)) {
        SetTimer(m_hwnd, CopyStateTimerIdWb, CopyStateDurationMsWb, nullptr);
        render();
    }
    return true;
}

bool OcrResultWindow::triggerPinToDesktop() {
    if (!m_onPinToDesktop || !hasWorkbenchImage()) return false;
    RECT wr{};
    if (m_hwnd && IsWindow(m_hwnd)) {
        GetWindowRect(m_hwnd, &wr);
    } else if (m_hasAnchorRect) {
        wr = m_anchorRect;
    }
    const OcrWorkbenchTranslation* transPtr = m_translation.valid() ? &m_translation : nullptr;
    auto pinCb = m_onPinToDesktop;
    if (pinCb(wr, transPtr)) {
        hide();
        return true;
    }
    return false;
}

bool OcrResultWindow::copyTableIfAvailable() {
    if (!m_detectedTable.isTable) return false;
    const bool ok = OcrTableReconstructor::copyTableToClipboard(m_detectedTable, m_hwnd);
    m_copySucceeded = ok;
    m_copiedLineIndex = -1;
    m_copiedSelection = false;
    m_copiedWord = false;
    m_copiedTime = GetTickCount64();
    const bool zh = tools3000::core::isUiLanguageChinese();
    m_transientNotice = ok
        ? (zh ? L"已复制表格 (可直接粘贴到 Excel)" : L"Table copied (Excel-ready)")
        : (zh ? L"表格复制失败" : L"Table copy failed");
    m_transientNoticeUntil = GetTickCount64() + CopyStateDurationMsWb;
    if (m_hwnd) {
        SetTimer(m_hwnd, CopyStateTimerIdWb, CopyStateDurationMsWb, nullptr);
        if (IsWindowVisible(m_hwnd)) render();
    }
    return ok;
}

bool OcrResultWindow::copyTranslatedText() {
    if (m_translation.translatedText.empty()) return false;
    const bool ok = tools3000::core::WinUtils::copyToClipboard(m_translation.translatedText);
    m_copySucceeded = ok;
    m_copiedLineIndex = -1;
    m_copiedSelection = false;
    m_copiedWord = false;
    m_copiedTime = GetTickCount64();
    const bool zh = tools3000::core::isUiLanguageChinese();
    m_transientNotice = ok
        ? (zh ? L"已复制译文" : L"Translated text copied")
        : (zh ? L"复制失败" : L"Copy failed");
    m_transientNoticeUntil = GetTickCount64() + CopyStateDurationMsWb;
    if (m_hwnd) {
        SetTimer(m_hwnd, CopyStateTimerIdWb, CopyStateDurationMsWb, nullptr);
        if (IsWindowVisible(m_hwnd)) render();
    }
    return ok;
}

void OcrResultWindow::copyQrCode(int qrIndex) {
    if (qrIndex < 0 || qrIndex >= static_cast<int>(m_ocrQrCodes.size())) return;
    const std::string& qrText = m_ocrQrCodes[qrIndex].text;
    if (qrText.empty()) return;
    const bool ok = tools3000::core::WinUtils::copyToClipboard(qrText);
    m_copySucceeded = ok;
    m_copiedTime = GetTickCount64();
    const bool zh = tools3000::core::isUiLanguageChinese();
    m_transientNotice = ok
        ? (zh ? L"已复制二维码内容" : L"QR content copied")
        : (zh ? L"复制失败" : L"Copy failed");
    m_transientNoticeUntil = GetTickCount64() + CopyStateDurationMsWb;
    if (m_hwnd) {
        SetTimer(m_hwnd, CopyStateTimerIdWb, CopyStateDurationMsWb, nullptr);
        if (IsWindowVisible(m_hwnd)) render();
    }
}

bool OcrResultWindow::isDeepOcrGuideVisible() const {
    if (m_isLoadingState || !hasWorkbenchImage() || isShowingTranslated()) return false;
    if (m_deepOcrRerunInFlight) return true;
    const auto status = DeepOcrEngine::instance().getModelStatus();
    const bool dismissed = tools3000::core::ConfigManager::instance().get<bool>(
        OcrModelGuidePolicy::kDismissConfigKey, false);
    return OcrModelGuidePolicy::shouldOfferDeepOcrUpgrade(
        status.installed, status.downloading, dismissed, m_engineSources);
}

bool OcrResultWindow::triggerDeepOcrUpgrade() {
    if (m_deepOcrRerunInFlight) return false;
    auto& engine = DeepOcrEngine::instance();
    const auto st = engine.getModelStatus();
    if (st.installed) {
        if (m_onRequestReRecognize) {
            m_waitingDeepOcrUpgrade = true;
            pollDeepOcrDownload();
            return true;
        }
        return false;
    }
    if (!st.downloading) {
        if (!engine.startModelDownload(OcrModelGuidePolicy::kDefaultDownloadTier)) {
            LOG_WARN("OcrResultWindow: failed to start DeepOCR model download");
            return false;
        }
        LOG_INFO("OcrResultWindow: started one-click DeepOCR model download");
    }
    m_waitingDeepOcrUpgrade = true;
    m_transientNotice = tools3000::core::trW(
        L"已启动高精度离线 OCR 下载",
        L"Started Offline HD OCR download");
    m_transientNoticeUntil = GetTickCount64() + CopyStateDurationMsWb;
    if (m_hwnd) {
        SetTimer(m_hwnd, CopyStateTimerIdWb, CopyStateDurationMsWb, nullptr);
        SetTimer(m_hwnd, DeepOcrPollTimerIdWb, OcrModelGuidePolicy::kProgressPollIntervalMs, nullptr);
        if (IsWindowVisible(m_hwnd)) render();
    }
    return true;
}

void OcrResultWindow::dismissDeepOcrGuide() {
    tools3000::core::ConfigManager::instance().set<bool>(
        OcrModelGuidePolicy::kDismissConfigKey, true);
    m_waitingDeepOcrUpgrade = false;
    m_btnDeepGuideRect = {};
    m_btnDeepGuideDismissRect = {};
    m_hoverDeepGuide = false;
    m_hoverDeepGuideDismiss = false;
    if (m_hwnd) {
        KillTimer(m_hwnd, DeepOcrPollTimerIdWb);
        if (IsWindowVisible(m_hwnd)) render();
    }
}

void OcrResultWindow::pollDeepOcrDownload() {
    if (!m_hwnd || !IsWindowVisible(m_hwnd)) {
        if (m_hwnd) KillTimer(m_hwnd, DeepOcrPollTimerIdWb);
        return;
    }
    const auto st = DeepOcrEngine::instance().getModelStatus();
    if (OcrModelGuidePolicy::shouldAutoRerunAfterDeepOcrReady(
            m_waitingDeepOcrUpgrade, st.installed, static_cast<bool>(m_onRequestReRecognize))) {
        KillTimer(m_hwnd, DeepOcrPollTimerIdWb);
        m_waitingDeepOcrUpgrade = false;
        m_deepOcrRerunInFlight = true;
        const uint64_t expectedGen = ++m_deepOcrRerunGeneration;
        auto rerunCb = m_onRequestReRecognize;
        LOG_INFO("OcrResultWindow: DeepOCR model ready, auto re-recognizing current capture");
        render();
        rerunCb([this, expectedGen](OcrWorkbenchPayload refreshed) {
            tools3000::core::MainThreadDispatcher::instance().post(
                [this, expectedGen, refreshed = std::move(refreshed)]() mutable {
                    if (expectedGen != m_deepOcrRerunGeneration || !m_hwnd || !IsWindowVisible(m_hwnd)) {
                        return;
                    }
                    showWorkbenchResult(refreshed, nullptr);
                });
        });
        return;
    }
    if (!st.downloading) {
        KillTimer(m_hwnd, DeepOcrPollTimerIdWb);
        if (st.installed) {
            m_waitingDeepOcrUpgrade = false;
        }
    }
    render();
}

void OcrResultWindow::renderDeepOcrGuide(
    float left, float top, float maxRight, float height, bool /*chinese*/) {
    m_btnDeepGuideRect = {};
    m_btnDeepGuideDismissRect = {};
    if (!m_renderTarget || !m_dwriteFactory || !m_hintFormat || !isDeepOcrGuideVisible()) {
        return;
    }
    const float availW = maxRight - left;
    if (availW < 116.0f * m_scale) return;

    const float scale = m_scale;
    const auto st = DeepOcrEngine::instance().getModelStatus();
    const bool isDownloading = st.downloading && !m_deepOcrRerunInFlight;
    const bool isError = (!st.installed && !st.downloading && st.state == "error" && !m_deepOcrRerunInFlight);
    const int pct = OcrModelGuidePolicy::clampDownloadProgressPercent(st.progressPercent);

    std::wstring label;
    if (m_deepOcrRerunInFlight) {
        label = tools3000::core::trW(L"高精度重识中...", L"Re-recognizing...");
    } else if (isDownloading) {
        label = tools3000::core::trW(L"下载中", L"Downloading") + L" " + std::to_wstring(pct) + L"%";
    } else if (isError) {
        label = tools3000::core::trW(L"下载失败 · 重试", L"Download Failed · Retry");
    } else if (availW >= 240.0f * scale) {
        label = tools3000::core::trW(L"启用高精度离线 OCR (~30MB)", L"Enable Offline HD OCR (~30MB)");
    } else {
        label = tools3000::core::trW(L"高精度 OCR (~30MB)", L"HD OCR (~30MB)");
    }

    const bool showDismiss = !isDownloading && !m_deepOcrRerunInFlight;
    const float dismissW = showDismiss ? (22.0f * scale) : 0.0f;
    const float padLeft = 10.0f * scale;
    const float padRight = showDismiss ? (4.0f * scale) : (10.0f * scale);

    float textW = 120.0f * scale;
    Microsoft::WRL::ComPtr<IDWriteTextLayout> layout;
    if (SUCCEEDED(m_dwriteFactory->CreateTextLayout(
            label.c_str(), static_cast<UINT32>(label.size()),
            m_hintFormat.Get(), (std::max)(40.0f, availW - padLeft - padRight - dismissW), height,
            &layout)) && layout) {
        DWRITE_TEXT_METRICS tm{};
        if (SUCCEEDED(layout->GetMetrics(&tm))) {
            textW = std::ceil(tm.widthIncludingTrailingWhitespace);
        }
    }

    const float pillW = (std::min)(availW, padLeft + textW + padRight + dismissW);
    const float pillH = (std::min)(height, 26.0f * scale);
    const float pillTop = top + (height - pillH) * 0.5f;
    const D2D1_RECT_F fullRc = D2D1::RectF(left, pillTop, left + pillW, pillTop + pillH);
    const float pillR = pillH * 0.5f;
    const auto pillRr = D2D1::RoundedRect(fullRc, pillR, pillR);

    m_btnDeepGuideRect = showDismiss
        ? D2D1::RectF(fullRc.left, fullRc.top, fullRc.right - dismissW, fullRc.bottom)
        : fullRc;
    if (showDismiss) {
        m_btnDeepGuideDismissRect = D2D1::RectF(
            fullRc.right - dismissW, fullRc.top, fullRc.right, fullRc.bottom);
    }

    ID2D1SolidColorBrush* bgBrush = isError
        ? m_brushBtn.Get()
        : (m_hoverDeepGuide ? m_brushBtnHover.Get() : m_brushAccentSubtle.Get());
    if (bgBrush) {
        m_renderTarget->FillRoundedRectangle(&pillRr, bgBrush);
    }

    // 下载中在胶囊内部渲染平滑进度填充条
    if (isDownloading && pct > 0 && m_brushAccent) {
        const float fillW = (fullRc.right - fullRc.left) * (static_cast<float>(pct) / 100.0f);
        const D2D1_RECT_F fillRc = D2D1::RectF(fullRc.left, fullRc.top, fullRc.left + fillW, fullRc.bottom);
        m_renderTarget->PushAxisAlignedClip(fillRc, D2D1_ANTIALIAS_MODE_PER_PRIMITIVE);
        const float prevOp = m_brushAccent->GetOpacity();
        m_brushAccent->SetOpacity(m_isDarkTheme ? 0.30f : 0.22f);
        m_renderTarget->FillRoundedRectangle(&pillRr, m_brushAccent.Get());
        m_brushAccent->SetOpacity(prevOp);
        m_renderTarget->PopAxisAlignedClip();
    }

    ID2D1SolidColorBrush* borderBrush = isError ? m_brushError.Get() : m_brushAccent.Get();
    if (borderBrush) {
        const float prevOp = borderBrush->GetOpacity();
        borderBrush->SetOpacity(m_hoverDeepGuide ? 0.90f : 0.58f);
        m_renderTarget->DrawRoundedRectangle(&pillRr, borderBrush, 1.0f * scale);
        borderBrush->SetOpacity(prevOp);
    }

    const D2D1_RECT_F textRc = D2D1::RectF(
        fullRc.left + padLeft, fullRc.top,
        (std::max)(fullRc.left + padLeft + 1.0f, fullRc.right - padRight - dismissW), fullRc.bottom);
    ID2D1SolidColorBrush* textBrush = isError
        ? m_brushError.Get()
        : (m_isDarkTheme ? m_brushText.Get() : m_brushAccent.Get());
    if (textBrush) {
        m_renderTarget->DrawTextW(
            label.c_str(), static_cast<UINT32>(label.size()),
            m_hintFormat.Get(), textRc, textBrush, D2D1_DRAW_TEXT_OPTIONS_CLIP);
    }

    if (showDismiss && m_brushMuted) {
        const float cx = (m_btnDeepGuideDismissRect.left + m_btnDeepGuideDismissRect.right) * 0.5f - 1.5f * scale;
        const float cy = (m_btnDeepGuideDismissRect.top + m_btnDeepGuideDismissRect.bottom) * 0.5f;
        const float half = 3.2f * scale;
        ID2D1SolidColorBrush* xBrush = m_hoverDeepGuideDismiss && m_brushText
            ? m_brushText.Get() : m_brushMuted.Get();
        m_renderTarget->DrawLine(
            D2D1::Point2F(cx - half, cy - half), D2D1::Point2F(cx + half, cy + half),
            xBrush, 1.25f * scale);
        m_renderTarget->DrawLine(
            D2D1::Point2F(cx + half, cy - half), D2D1::Point2F(cx - half, cy + half),
            xBrush, 1.25f * scale);
    }
}

void OcrResultWindow::renderCanvasPane(const D2D1_RECT_F& canvasPane, bool chinese) {
    if (!m_renderTarget || canvasPane.right <= canvasPane.left || canvasPane.bottom <= canvasPane.top) {
        return;
    }

    const float scale = m_scale;
    const float paneR = 9.0f * scale;
    const auto paneRounded = D2D1::RoundedRect(canvasPane, paneR, paneR);

    Microsoft::WRL::ComPtr<ID2D1SolidColorBrush> canvasBgBrush;
    Microsoft::WRL::ComPtr<ID2D1SolidColorBrush> sheetBgBrush;
    Microsoft::WRL::ComPtr<ID2D1SolidColorBrush> boxIdleStrokeBrush;
    Microsoft::WRL::ComPtr<ID2D1SolidColorBrush> qrBrush;
    Microsoft::WRL::ComPtr<ID2D1SolidColorBrush> qrFillBrush;
    Microsoft::WRL::ComPtr<ID2D1SolidColorBrush> dimBrush;

    m_renderTarget->CreateSolidColorBrush(
        m_isDarkTheme ? D2D1::ColorF(9.0f / 255.0f, 11.0f / 255.0f, 17.0f / 255.0f, 0.90f)
                      : D2D1::ColorF(241.0f / 255.0f, 245.0f / 255.0f, 249.0f / 255.0f, 0.95f),
        &canvasBgBrush);
    m_renderTarget->CreateSolidColorBrush(
        m_isDarkTheme ? D2D1::ColorF(22.0f / 255.0f, 26.0f / 255.0f, 36.0f / 255.0f, 0.98f)
                      : D2D1::ColorF(1.0f, 1.0f, 1.0f, 0.99f),
        &sheetBgBrush);
    m_renderTarget->CreateSolidColorBrush(
        m_isDarkTheme ? D2D1::ColorF(1.0f, 1.0f, 1.0f, 0.16f)
                      : D2D1::ColorF(15.0f / 255.0f, 23.0f / 255.0f, 42.0f / 255.0f, 0.14f),
        &boxIdleStrokeBrush);
    m_renderTarget->CreateSolidColorBrush(
        D2D1::ColorF(16.0f / 255.0f, 185.0f / 255.0f, 129.0f / 255.0f, 0.92f), &qrBrush);
    m_renderTarget->CreateSolidColorBrush(
        D2D1::ColorF(16.0f / 255.0f, 185.0f / 255.0f, 129.0f / 255.0f, 0.18f), &qrFillBrush);
    m_renderTarget->CreateSolidColorBrush(
        m_isDarkTheme ? D2D1::ColorF(10.0f / 255.0f, 12.0f / 255.0f, 18.0f / 255.0f, 0.48f)
                      : D2D1::ColorF(255.0f / 255.0f, 255.0f / 255.0f, 255.0f / 255.0f, 0.56f),
        &dimBrush);

    if (canvasBgBrush) {
        m_renderTarget->FillRoundedRectangle(&paneRounded, canvasBgBrush.Get());
    }
    if (m_brushBorder) {
        const float prevOp = m_brushBorder->GetOpacity();
        m_brushBorder->SetOpacity(0.45f);
        m_renderTarget->DrawRoundedRectangle(&paneRounded, m_brushBorder.Get(), 1.0f * scale);
        m_brushBorder->SetOpacity(prevOp);
    }

    m_renderTarget->PushAxisAlignedClip(canvasPane, D2D1_ANTIALIAS_MODE_PER_PRIMITIVE);

    D2D1_RECT_F imgRect{};
    float imgScale = 1.0f;
    if (computeImageDestRect(canvasPane, imgRect, imgScale)) {
        const bool drawTranslated = m_showingTranslated && m_translatedBitmap;
        const bool drawCleanSheet = !drawTranslated && !m_isLoadingState &&
                                    m_inPlaceStyle == OcrInPlaceStyle::CleanLayout;

        if (drawCleanSheet) {
            // 纯净版面坐标还原模式 (#139)：洁净纸感底板 + 按原图真实几何坐标精确渲染文本
            const auto sheetR = D2D1::RoundedRect(imgRect, 6.0f * scale, 6.0f * scale);
            if (sheetBgBrush) m_renderTarget->FillRoundedRectangle(&sheetR, sheetBgBrush.Get());
            if (m_brushBorder) {
                const float prevOp = m_brushBorder->GetOpacity();
                m_brushBorder->SetOpacity(0.40f);
                m_renderTarget->DrawRoundedRectangle(&sheetR, m_brushBorder.Get(), 1.0f * scale);
                m_brushBorder->SetOpacity(prevOp);
            }
        } else {
            ID2D1Bitmap* bmp = drawTranslated ? m_translatedBitmap.Get() : m_sourceBitmap.Get();
            if (!bmp) {
                uploadWorkbenchBitmaps();
                bmp = drawTranslated ? m_translatedBitmap.Get() : m_sourceBitmap.Get();
            }
            if (bmp) {
                m_renderTarget->DrawBitmap(bmp, imgRect, 1.0f, D2D1_BITMAP_INTERPOLATION_MODE_LINEAR);
            }
        }

        // 绘制原位文本块交互热区（非译图、非加载态）
        if (!drawTranslated && !m_isLoadingState) {
            const wchar_t* uiFont = tools3000::core::resolveInstalledUiFontFamily(m_dwriteFactory.Get());
            const wchar_t* localeName = tools3000::core::resolveInstalledUiLocaleNameW();

            for (int i = 0; i < static_cast<int>(m_ocrLines.size()); ++i) {
                const auto& line = m_ocrLines[i];
                if (line.box.width <= 0 || line.box.height <= 0) continue;
                const D2D1_RECT_F boxRc = mapImageRectToCanvas(line.box, imgRect, imgScale);
                const bool isSelected =
                    std::find(m_selectedCanvasLines.begin(), m_selectedCanvasLines.end(), i) != m_selectedCanvasLines.end();
                const bool isHovered = (m_hoverCanvasLine == i) ||
                                       (effectiveViewMode() == OcrViewMode::Split && m_hoverLineIndex == i);

                const D2D1_RECT_F padRc = D2D1::RectF(
                    boxRc.left - 2.0f * scale, boxRc.top - 1.5f * scale,
                    boxRc.right + 2.0f * scale, boxRc.bottom + 1.5f * scale);
                const auto rr = D2D1::RoundedRect(padRc, 3.5f * scale, 3.5f * scale);

                if (isSelected && m_brushSelection) {
                    m_renderTarget->FillRoundedRectangle(&rr, m_brushSelection.Get());
                    if (m_brushAccent) {
                        m_renderTarget->DrawRoundedRectangle(&rr, m_brushAccent.Get(), 1.35f * scale);
                    }
                } else if (isHovered && m_brushAccentSubtle) {
                    m_renderTarget->FillRoundedRectangle(&rr, m_brushAccentSubtle.Get());
                    if (m_brushAccent) {
                        m_renderTarget->DrawRoundedRectangle(&rr, m_brushAccent.Get(), 1.2f * scale);
                    }
                } else if (!drawCleanSheet && boxIdleStrokeBrush) {
                    m_renderTarget->DrawRoundedRectangle(&rr, boxIdleStrokeBrush.Get(), 0.85f * scale);
                }

                if (drawCleanSheet && m_dwriteFactory && m_brushText) {
                    const std::wstring lineW = tools3000::core::WinUtils::utf8ToWstring(line.text);
                    if (!lineW.empty()) {
                        const float boxW = (std::max)(12.0f * scale, boxRc.right - boxRc.left);
                        const float boxH = (std::max)(12.0f * scale, boxRc.bottom - boxRc.top);
                        const float fontSize = std::clamp(boxH * 0.78f, 10.5f * scale, 44.0f * scale);
                        Microsoft::WRL::ComPtr<IDWriteTextFormat> fmt;
                        if (SUCCEEDED(m_dwriteFactory->CreateTextFormat(
                                uiFont, nullptr, DWRITE_FONT_WEIGHT_MEDIUM,
                                DWRITE_FONT_STYLE_NORMAL, DWRITE_FONT_STRETCH_NORMAL,
                                fontSize, localeName, &fmt)) && fmt) {
                            fmt->SetWordWrapping(DWRITE_WORD_WRAPPING_NO_WRAP);
                            fmt->SetParagraphAlignment(DWRITE_PARAGRAPH_ALIGNMENT_CENTER);
                            // 若文本自然宽度超出原框，轻微缩放字号确保绝不重叠右侧分栏
                            Microsoft::WRL::ComPtr<IDWriteTextLayout> layout;
                            if (SUCCEEDED(m_dwriteFactory->CreateTextLayout(
                                    lineW.c_str(), static_cast<UINT32>(lineW.size()),
                                    fmt.Get(), 4000.0f, boxH + 4.0f * scale, &layout)) && layout) {
                                DWRITE_TEXT_METRICS tm{};
                                if (SUCCEEDED(layout->GetMetrics(&tm)) && tm.width > boxW * 1.04f && tm.width > 1.0f) {
                                    const float shrink = (std::max)(0.62f, boxW / tm.width);
                                    DWRITE_TEXT_RANGE fullRange{0u, static_cast<UINT32>(lineW.size())};
                                    layout->SetFontSize((std::max)(9.5f * scale, fontSize * shrink), fullRange);
                                }
                                m_renderTarget->DrawTextLayout(
                                    D2D1::Point2F(boxRc.left, boxRc.top - 1.0f * scale),
                                    layout.Get(), m_brushText.Get(), D2D1_DRAW_TEXT_OPTIONS_CLIP);
                            }
                        }
                    }
                }
            }

            // 绘制二维码可点击热区框
            for (int q = 0; q < static_cast<int>(m_ocrQrCodes.size()); ++q) {
                const auto& qr = m_ocrQrCodes[q];
                if (qr.boundingBox.width <= 0 || qr.boundingBox.height <= 0) continue;
                const D2D1_RECT_F qRc = mapImageRectToCanvas(qr.boundingBox, imgRect, imgScale);
                const auto qRr = D2D1::RoundedRect(qRc, 5.0f * scale, 5.0f * scale);
                if (m_hoverCanvasQr == q && qrFillBrush) {
                    m_renderTarget->FillRoundedRectangle(&qRr, qrFillBrush.Get());
                }
                if (qrBrush) {
                    m_renderTarget->DrawRoundedRectangle(
                        &qRr, qrBrush.Get(), (m_hoverCanvasQr == q ? 2.0f : 1.3f) * scale);
                }
            }

            // 框选拖拽矩形
            if (m_isMarqueeSelecting && m_brushAccent && m_brushAccentSubtle) {
                const D2D1_RECT_F marq = D2D1::RectF(
                    static_cast<float>((std::min)(m_marqueeStartPt.x, m_marqueeCurPt.x)),
                    static_cast<float>((std::min)(m_marqueeStartPt.y, m_marqueeCurPt.y)),
                    static_cast<float>((std::max)(m_marqueeStartPt.x, m_marqueeCurPt.x)),
                    static_cast<float>((std::max)(m_marqueeStartPt.y, m_marqueeCurPt.y)));
                const auto mRr = D2D1::RoundedRect(marq, 3.0f * scale, 3.0f * scale);
                m_renderTarget->FillRoundedRectangle(&mRr, m_brushAccentSubtle.Get());
                m_renderTarget->DrawRoundedRectangle(&mRr, m_brushAccent.Get(), 1.2f * scale);
            }
        }

        // 加载态或翻译中：半透明柔和遮罩 + 居中微晶胶囊旋转器（保留原图上下文）
        if ((m_isLoadingState || m_translatingInFlight) && dimBrush && m_brushBg) {
            m_renderTarget->FillRoundedRectangle(&paneRounded, dimBrush.Get());
            const float pillW = 210.0f * scale;
            const float pillH = 42.0f * scale;
            const float cx = (canvasPane.left + canvasPane.right) * 0.5f;
            const float cy = (canvasPane.top + canvasPane.bottom) * 0.5f;
            const D2D1_RECT_F pillRc = D2D1::RectF(
                cx - pillW * 0.5f, cy - pillH * 0.5f, cx + pillW * 0.5f, cy + pillH * 0.5f);
            const auto pillRr = D2D1::RoundedRect(pillRc, pillH * 0.5f, pillH * 0.5f);
            m_renderTarget->FillRoundedRectangle(&pillRr, m_brushBg.Get());
            if (m_brushBorder) m_renderTarget->DrawRoundedRectangle(&pillRr, m_brushBorder.Get(), 1.0f * scale);

            const float spinX = pillRc.left + 22.0f * scale;
            const float spinR = 8.0f * scale;
            if (m_brushBtn) {
                m_renderTarget->DrawEllipse(
                    D2D1::Ellipse(D2D1::Point2F(spinX, cy), spinR, spinR),
                    m_brushBtn.Get(), 2.0f * scale);
            }
            if (m_d2dFactory && m_brushAccent) {
                constexpr float kPi = 3.14159265f;
                const float a0 = m_loadingSpinAngle;
                const float a1 = a0 + 1.4f * kPi;
                Microsoft::WRL::ComPtr<ID2D1PathGeometry> arcGeo;
                if (SUCCEEDED(m_d2dFactory->CreatePathGeometry(&arcGeo)) && arcGeo) {
                    Microsoft::WRL::ComPtr<ID2D1GeometrySink> sink;
                    if (SUCCEEDED(arcGeo->Open(&sink)) && sink) {
                        sink->BeginFigure(
                            D2D1::Point2F(spinX + spinR * std::cos(a0), cy + spinR * std::sin(a0)),
                            D2D1_FIGURE_BEGIN_HOLLOW);
                        sink->AddArc(D2D1::ArcSegment(
                            D2D1::Point2F(spinX + spinR * std::cos(a1), cy + spinR * std::sin(a1)),
                            D2D1::SizeF(spinR, spinR), 0.0f,
                            D2D1_SWEEP_DIRECTION_CLOCKWISE, D2D1_ARC_SIZE_LARGE));
                        sink->EndFigure(D2D1_FIGURE_END_OPEN);
                        if (SUCCEEDED(sink->Close())) {
                            m_renderTarget->DrawGeometry(arcGeo.Get(), m_brushAccent.Get(), 2.0f * scale);
                        }
                    }
                }
            }
            const std::wstring msg = m_translatingInFlight
                ? (chinese ? L"正在原位翻译..." : L"Translating...")
                : (m_wideText.empty() ? (chinese ? L"正在识别文字..." : L"Recognizing...") : m_wideText);
            if (m_hintFormat && m_brushText) {
                m_renderTarget->DrawTextW(
                    msg.c_str(), static_cast<UINT32>(msg.size()), m_hintFormat.Get(),
                    D2D1::RectF(spinX + 16.0f * scale, pillRc.top, pillRc.right - 12.0f * scale, pillRc.bottom),
                    m_brushText.Get(), D2D1_DRAW_TEXT_OPTIONS_CLIP);
            }
        }
    }

    m_renderTarget->PopAxisAlignedClip();
}

cv::Mat OcrResultWindow::renderToBgraForTest(int width, int height) {
    if (width <= 0 || height <= 0) return {};
    if ((!m_hwnd || !IsWindow(m_hwnd)) && !initialize()) return {};
    if (!m_renderTarget && !createResources()) return {};
    m_updatingPlacement = true;
    SetWindowPos(m_hwnd, nullptr, 0, 0, width, height,
                 SWP_NOMOVE | SWP_NOZORDER | SWP_NOACTIVATE | SWP_NOOWNERZORDER);
    m_updatingPlacement = false;
    rebuildTextLayout();
    if (!ensureSurface(width, height)) return {};
    std::memset(m_pixels, 0, static_cast<size_t>(width) * height * 4);
    RECT bindRect{0, 0, width, height};
    if (FAILED(m_renderTarget->BindDC(m_memoryDc, &bindRect))) return {};
    renderToBoundTarget(width, height);
    if (FAILED(m_renderTarget->EndDraw())) return {};
    cv::Mat out(height, width, CV_8UC4);
    std::memcpy(out.data, m_pixels, static_cast<size_t>(width) * height * 4);
    return out;
}

} // namespace tools3000::ocr

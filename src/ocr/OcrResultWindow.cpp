#include "OcrResultWindow.h"
#include "resource.h"
#include "core/utils/SharedGpuContext.h"
#include "OcrResultWindowHelpers.h"
#include "core/i18n/UiI18n.h"

#include "OcrEngine.h"
#include "OcrResultGeometryPolicy.h"
#include "OcrResultStyle.h"
#include "core/config/ConfigManager.h"
#include "core/events/MainThreadDispatcher.h"
#include "core/logger/Logger.h"
#include "core/utils/DpiUtils.h"
#include "core/utils/DWriteFontUtils.h"
#include "core/utils/DWriteLayoutUtils.h"
#include "core/utils/ThemeUtils.h"
#include "core/utils/VirtualDesktopController.h"
#include "core/utils/WinCallbackGuard.h"
#include "core/utils/WinUtils.h"

#include <algorithm>
#include <cmath>
#include <cstring>
#include <cwctype>
#include <iostream>
#include <utility>

#include <shellapi.h>
#include <windowsx.h>

#pragma comment(lib, "d2d1.lib")
#pragma comment(lib, "dwrite.lib")
#pragma comment(lib, "msimg32.lib")

namespace tools3000::ocr {
namespace {

constexpr wchar_t WindowClass[] = L"Tools3000_OcrResult";
constexpr UINT FadeTimerId = 1;
constexpr UINT CopyStateTimerId = 2;
constexpr UINT LoadingAnimTimerId = 3;
constexpr UINT DeepOcrPollTimerId = 4;
constexpr UINT FadeIntervalMs = 16;
constexpr UINT FadeDurationMs = 150;
constexpr UINT LoadingAnimIntervalMs = 33;
constexpr UINT CopyStateDurationMs = 2000;
constexpr float BaseShadowInset = 6.0f;
constexpr float BaseIndexColWidth = 30.0f;
constexpr float BaseRowPadX = 10.0f;
constexpr float BaseRowPadY = 5.0f;
constexpr float BaseRowGap = 4.0f;
constexpr float BaseCopyIconAreaWidth = 26.0f;
constexpr float BaseScrollbarReserveWidth = 12.0f;

using detail::OcrThemePalette;
using detail::resolveOcrThemePalette;
using detail::classifyWordChar;
using detail::readClipboardWideText;
using detail::contains;
using detail::containsExpanded;
using detail::footerHintText;

}  // namespace

bool OcrResultWindow::initialize() {
    if (m_hwnd && IsWindow(m_hwnd)) return true;

    HMODULE moduleInstance = nullptr;
    if (!GetModuleHandleExW(
            GET_MODULE_HANDLE_EX_FLAG_FROM_ADDRESS | GET_MODULE_HANDLE_EX_FLAG_UNCHANGED_REFCOUNT,
            reinterpret_cast<LPCWSTR>(&OcrResultWindow::wndProc),
            &moduleInstance) || !moduleInstance) {
        moduleInstance = GetModuleHandleW(nullptr);
    }
    m_instance = moduleInstance;

    HINSTANCE appInst = GetModuleHandleW(nullptr);
    HICON appIcon = appInst ? LoadIconW(appInst, MAKEINTRESOURCEW(IDI_APP_ICON)) : nullptr;

    WNDCLASSEXW windowClass{sizeof(windowClass)};
    windowClass.style = CS_HREDRAW | CS_VREDRAW | CS_DBLCLKS;
    windowClass.lpfnWndProc = wndProc;
    windowClass.hInstance = m_instance;
    windowClass.hIcon = appIcon;
    windowClass.hIconSm = appIcon;
    windowClass.hCursor = LoadCursorW(nullptr, IDC_ARROW);
    windowClass.lpszClassName = WindowClass;
    if (!RegisterClassExW(&windowClass) && GetLastError() != ERROR_CLASS_ALREADY_EXISTS) {
        LOG_ERROR("OCR result window class registration failed, error={}", GetLastError());
        return false;
    }

    m_hwnd = CreateWindowExW(
        WS_EX_LAYERED | WS_EX_TOPMOST | WS_EX_APPWINDOW,
        WindowClass, L"OCR Result", WS_POPUP | WS_MINIMIZEBOX,
        0, 0, 1, 1, nullptr, nullptr, m_instance, this);
    if (!m_hwnd) {
        LOG_ERROR("OCR result window creation failed, error={}", GetLastError());
        return false;
    }
    if (appIcon) {
        SendMessageW(m_hwnd, WM_SETICON, ICON_BIG, reinterpret_cast<LPARAM>(appIcon));
        SendMessageW(m_hwnd, WM_SETICON, ICON_SMALL, reinterpret_cast<LPARAM>(appIcon));
    }
    tools3000::core::WinUtils::setWindowAppUserModelId(m_hwnd, L"Yy1.Tools3000");

    // 首次展示/获焦前立即卸载窗口级 IME，浏览/复制/关闭全程 0 第三方 IME 注入；进入文本编辑态按需瞬间恢复
    m_imeGuard.reset();
    m_imeGuard.sync(m_hwnd, false, true);

    // 零隐私防截策略 (Zero WDA_EXCLUDEFROMCAPTURE)：全库所有界面均支持被截图正常抓取
    SetWindowDisplayAffinity(m_hwnd, WDA_NONE);
    DragAcceptFiles(m_hwnd, TRUE);
    if (!createResources()) {
        m_imeGuard.reset();
        DestroyWindow(m_hwnd);
        m_hwnd = nullptr;
        return false;
    }
    return true;
}

void OcrResultWindow::syncImeState(bool force) noexcept {
    m_imeGuard.sync(m_hwnd, isTextInputActive(), force);
}

void OcrResultWindow::cleanup() {
    m_loadingSessionGeneration.fetch_add(1, std::memory_order_acq_rel);
    if (m_hwnd) {
        KillTimer(m_hwnd, FadeTimerId);
        KillTimer(m_hwnd, CopyStateTimerId);
        if (GetCapture() == m_hwnd) ReleaseCapture();
        ShowWindow(m_hwnd, SW_HIDE);
        SetFocus(nullptr);
    }
    m_imeGuard.reset();
    discardDeviceResources();
    if (m_hwnd) {
        const HWND window = m_hwnd;
        m_hwnd = nullptr;
        DestroyWindow(window);
    }
    if (m_instance) {
        UnregisterClassW(WindowClass, m_instance);
        m_instance = nullptr;
    }
    m_dwriteFactory.Reset();
    m_d2dFactory.Reset();
    m_document.clear();
    m_lines.clear();
    m_isMaximized = m_hasRestoreRect = m_spacePanKeyHeld = false;
    m_restoreRect = {};
    m_canvasZoomBar = {};
    resetWorkbenchRuntimeState(/*clearCallbacks=*/true);
    m_findReplaceVisible = false;
    m_findPatternWide.clear();
    m_replaceTextWide.clear();
    clearHistory();
    clearSelection();
}

void OcrResultWindow::resetTextPaneTranslationState() noexcept {
    m_textPaneTrans.reset();
    m_textPaneOriginalDocument.clear();
    m_textPaneTranslatedDocument.clear();
}

void OcrResultWindow::resetWorkbenchRuntimeState(bool clearCallbacks) {
    m_showingTranslated = m_peekingOriginal = m_translatingInFlight = false;
    ++m_translateRequestId;
    resetTextPaneTranslationState();
    m_roiSelectMode = m_isDrawingRoi = m_roiRecognizeInFlight = m_vlmInFlight = false;
    ++m_roiRequestId;
    ++m_vlmRequestId;
    cancelEditTranslatedBlock();
    m_canvasZoom = 1.0f;
    m_canvasPanX = m_canvasPanY = 0.0f;
    m_selectedCanvasLines.clear();
    clearCanvasCharSelection();
    m_hoverCanvasLine = m_hoverTranslatedBlock = m_hoverCanvasQr = -1;
    m_isMarqueeSelecting = false;
    m_actionPills.clear();
    m_hoverActionPill = m_pressedActionPill = -1;
    m_btnDeepGuideRect = {};
    m_btnDeepGuideDismissRect = {};
    m_hoverDeepGuide = m_hoverDeepGuideDismiss = m_pressedDeepGuide = m_pressedDeepGuideDismiss = false;
    if (!clearCallbacks) return;
    releaseWorkbenchBitmaps();
    m_sourceImageRaw.release();
    m_translatedImageRaw.release();
    m_sourceImageBgra.release();
    m_translatedImageBgra.release();
    m_ocrLines.clear();
    m_ocrQrCodes.clear();
    m_translation = {};
    m_engineSources.clear();
    m_onPinToDesktop = {};
    m_onRequestTranslate = {};
    m_onRequestTranslateText = {};
    m_onRequestReRecognize = {};
    m_onRequestSpeakTts = {};
    m_onRequestLookupOrSearch = {};
    m_onRequestRoiReRecognize = {};
    m_onRequestVlmOcr = {};
    m_onDroppedImageFile = {};
    m_onEditTranslatedBlock = {};
}

void OcrResultWindow::clearPressedInteractionState() noexcept {
    m_draggingWindow = m_dragPendingUnmaximize = m_draggingScrollbar = m_isDrawingRoi = false;
    m_isPanningCanvas = m_panningWithMiddleBtn = m_panDragMoved = false;
    m_isCanvasCharSelecting = m_canvasDragMoved = m_isMarqueeSelecting = m_isSelectingText = false;
    m_canvasMouseDownLine = m_pressedActionPill = m_pressedViewTab = m_pressedLineCopyBtn = -1;
    m_pressedZoomBarBtn = OcrZoomBarButton::None;
    m_pressedCanvasStyleBtn = m_pressedTranslateBtn = m_pressedPinBtn = m_pressedCopyTableBtn = false;
    m_pressedTopMinBtn = m_pressedTopMaxBtn = m_pressedTopCloseBtn = false;
    m_pressedMergeBtn = m_pressedCopyBtn = m_pressedCloseBtn = false;
    m_pressedDeepGuide = m_pressedDeepGuideDismiss = false;
}

void OcrResultWindow::clampCurrentCanvasPan() noexcept {
    if (!m_hwnd) return;
    const cv::Mat& activeImg = (m_showingTranslated && !m_peekingOriginal && !m_translatedImageBgra.empty())
        ? m_translatedImageBgra : m_sourceImageBgra;
    if (activeImg.empty()) { m_canvasPanX = m_canvasPanY = 0.0f; return; }
    RECT client{};
    if (!GetClientRect(m_hwnd, &client)) return;
    D2D1_RECT_F canvasPane{}, textPane{};
    computePaneRects(client.right - client.left, client.bottom - client.top, canvasPane, textPane);
    const OcrCanvasImageMetrics m = OcrResultViewMath::computeCanvasImageMetrics(
        canvasPane, activeImg.cols, activeImg.rows,
        m_canvasZoom, m_canvasPanX, m_canvasPanY, m_scale, canvasBottomPanClearance());
    m_canvasPanX = m.valid ? m.clampedPanX : 0.0f;
    m_canvasPanY = m.valid ? m.clampedPanY : 0.0f;
}

void OcrResultWindow::setCanvasZoomAndPan(float newZoom, const POINT* anchorClientPt) {
    const float oldZoom = m_canvasZoom;
    const float clampedNew = OcrResultViewMath::clampZoom(newZoom);
    const cv::Mat& activeImg = (m_showingTranslated && !m_peekingOriginal && !m_translatedImageBgra.empty())
        ? m_translatedImageBgra : m_sourceImageBgra;
    if (m_hwnd && !activeImg.empty()) {
        RECT client{};
        if (GetClientRect(m_hwnd, &client)) {
            D2D1_RECT_F canvasPane{}, textPane{};
            computePaneRects(client.right - client.left, client.bottom - client.top, canvasPane, textPane);
            const float ax = anchorClientPt ? static_cast<float>(anchorClientPt->x)
                                            : (canvasPane.left + canvasPane.right) * 0.5f;
            const float ay = anchorClientPt ? static_cast<float>(anchorClientPt->y)
                                            : (canvasPane.top + canvasPane.bottom) * 0.5f;
            const D2D1_POINT_2F nextPan = OcrResultViewMath::computeCenteredZoomPan(
                canvasPane, activeImg.cols, activeImg.rows,
                oldZoom, clampedNew, m_canvasPanX, m_canvasPanY,
                ax, ay, m_scale, canvasBottomPanClearance());
            m_canvasPanX = nextPan.x;
            m_canvasPanY = nextPan.y;
        }
    } else {
        m_canvasPanX = m_canvasPanY = 0.0f;
    }
    m_canvasZoom = clampedNew;
    if (m_hwnd && IsWindowVisible(m_hwnd)) render();
}

void OcrResultWindow::resetCanvasView() {
    m_canvasZoom = OcrResultViewMath::kDefaultCanvasZoom;
    m_canvasPanX = m_canvasPanY = 0.0f;
    if (m_hwnd && IsWindowVisible(m_hwnd)) render();
}

void OcrResultWindow::executeCanvasZoomBarButton(OcrZoomBarButton btn) {
    if (!hasWorkbenchImage() || effectiveViewMode() == OcrViewMode::Text) return;
    if (btn == OcrZoomBarButton::ZoomOut) setCanvasZoomAndPan(OcrResultViewMath::stepZoomOut(m_canvasZoom), nullptr);
    else if (btn == OcrZoomBarButton::ZoomIn) setCanvasZoomAndPan(OcrResultViewMath::stepZoomIn(m_canvasZoom), nullptr);
    else if (btn == OcrZoomBarButton::Reset || btn == OcrZoomBarButton::Fit) resetCanvasView();
}

void OcrResultWindow::setMaximized(bool maximized) {
    if (!m_hwnd || !IsWindow(m_hwnd) || m_isMaximized == maximized) return;
    if (IsIconic(m_hwnd)) ShowWindow(m_hwnd, SW_RESTORE);
    HMONITOR mon = MonitorFromWindow(m_hwnd, MONITOR_DEFAULTTONEAREST);
    if (!mon) mon = tools3000::core::dpi::activeMonitor();
    MONITORINFO mi{sizeof(mi)};
    RECT workArea = (mon && GetMonitorInfoW(mon, &mi)) ? mi.rcWork : tools3000::core::dpi::workArea(mon);
    RECT target{};
    if (maximized) {
        RECT curRc{};
        if (GetWindowRect(m_hwnd, &curRc) && curRc.right > curRc.left && curRc.bottom > curRc.top) {
            m_restoreRect = curRc;
            m_hasRestoreRect = true;
        }
        const float cs = tools3000::core::WinUtils::getUiScaleForMonitor(mon);
        target = OcrResultViewMath::computeMaximizedWorkAreaRect(
            workArea, tools3000::core::dpi::scaleMetric(OcrResultStyle::BaseMinWidth, cs),
            tools3000::core::dpi::scaleMetric(OcrResultStyle::BaseMinHeight, cs));
        m_isMaximized = true;
        tools3000::core::WinUtils::clearWindowRegionIfSet(m_hwnd, false);
    } else {
        m_isMaximized = false;
        if (!m_hasRestoreRect) {
            updatePlacement(/*isModeSwitch=*/false);
            if (IsWindowVisible(m_hwnd)) render();
            return;
        }
        if (HMONITOR restoreMon = MonitorFromRect(&m_restoreRect, MONITOR_DEFAULTTONEAREST)) {
            if (GetMonitorInfoW(restoreMon, &mi)) { workArea = mi.rcWork; mon = restoreMon; }
        }
        const float rs = tools3000::core::WinUtils::getUiScaleForMonitor(mon);
        target = OcrResultViewMath::computeRestoredWindowRect(
            m_restoreRect, workArea,
            tools3000::core::dpi::scaleMetric(OcrResultStyle::BaseMinWidth, rs),
            tools3000::core::dpi::scaleMetric(OcrResultStyle::BaseMinHeight, rs),
            tools3000::core::dpi::scaleMetric(OcrResultStyle::BaseWidth, rs),
            tools3000::core::dpi::scaleMetric(OcrResultStyle::BaseHeight, rs));
    }
    const float nextScale = tools3000::core::WinUtils::getUiScaleForMonitor(mon);
    const bool dpiChanged = std::abs(m_scale - nextScale) > 0.001f;
    m_scale = nextScale;
    if (dpiChanged) createTextResources(m_scale);
    {
        tools3000::core::ScopedFlagGuard placementGuard(m_updatingPlacement);
        SetWindowPos(m_hwnd, HWND_TOPMOST, target.left, target.top,
                     target.right - target.left, target.bottom - target.top,
                     SWP_NOACTIVATE | SWP_NOOWNERZORDER);
    }
    clampCurrentCanvasPan();
    rebuildTextLayout();
    if (IsWindowVisible(m_hwnd)) render();
}

void OcrResultWindow::minimizeWindow() {
    if (!m_hwnd || !IsWindow(m_hwnd)) return;
    clearPressedInteractionState();
    m_hoverTopMin = m_hoverTopMax = m_hoverTopClose = false;
    m_hoverZoomBarBtn = OcrZoomBarButton::None;
    ShowWindow(m_hwnd, SW_MINIMIZE);
}

void OcrResultWindow::refreshTextPaneAfterSwap() {
    m_hoverLineIndex = m_hoverLineCopyBtn = m_pressedLineCopyBtn = m_copiedLineIndex = -1;
    m_scrollY = 0.0f;
    clearSelection();
    rebuildTextLayout();
}

void OcrResultWindow::enterTextPaneTranslatedDocument(bool reuseCachedDoc) {
    if (!m_textPaneTrans.showingTranslated) {
        m_textPaneOriginalDocument = m_document;
    }
    if (reuseCachedDoc && !m_textPaneTranslatedDocument.textUtf8().empty()) {
        m_document = m_textPaneTranslatedDocument;
    } else {
        m_document.load({}, m_textPaneTrans.translatedText, OcrTextSource::Body,
                        OcrEngine::kLineBreakModePreserve, false);
        m_textPaneTranslatedDocument = m_document;
    }
    m_textPaneTrans.showingTranslated = true;
    refreshTextPaneAfterSwap();
}

bool OcrResultWindow::exitTextPaneTranslationToOriginal(bool showNotice) {
    if (!m_textPaneTrans.showingTranslated) return false;
    m_textPaneTranslatedDocument = m_document;
    m_textPaneTrans.translatedText = m_document.textUtf8();
    m_document = m_textPaneOriginalDocument;
    m_textPaneTrans.showingTranslated = false;
    refreshTextPaneAfterSwap();
    if (showNotice) {
        const bool zh = tools3000::core::isUiLanguageChinese();
        setTransientNotice(tools3000::core::trWCstrFor(zh, L"已切回原文", L"Switched to original"), 1600ULL);
    } else if (m_hwnd && IsWindowVisible(m_hwnd)) {
        render();
    }
    return true;
}

void OcrResultWindow::applyTextPaneTranslateResult(uint64_t reqId,
                                                   bool ok,
                                                   std::string translatedText,
                                                   std::wstring targetLangLabel,
                                                   std::wstring errorMsg) {
    if (!m_textPaneTrans.isCurrentRequest(reqId)) return;
    const bool zh = tools3000::core::isUiLanguageChinese();
    if (ok && !translatedText.empty()) {
        if (!m_textPaneTrans.showingTranslated) m_textPaneOriginalDocument = m_document;
        if (!m_textPaneTrans.completeRequest(reqId, std::move(translatedText), std::move(targetLangLabel))) {
            rebuildTextLayout();
            if (m_hwnd && IsWindowVisible(m_hwnd)) render();
            return;
        }
        enterTextPaneTranslatedDocument(/*reuseCachedDoc=*/false);
        std::wstring notice = tools3000::core::trWCstrFor(zh, L"已切至译文", L"Showing translation");
        if (!m_textPaneTrans.targetLangLabel.empty()) {
            notice += L" (" + m_textPaneTrans.targetLangLabel + L")";
        }
        setTransientNotice(std::move(notice), 2200ULL);
        return;
    }
    m_textPaneTrans.failRequest(reqId);
    rebuildTextLayout();
    setTransientNotice(
        !errorMsg.empty() ? std::move(errorMsg)
                          : std::wstring(tools3000::core::trWCstrFor(zh, L"翻译失败，请稍后重试", L"Translation failed")),
        3000ULL);
}

bool OcrResultWindow::toggleTextPaneTranslation(const std::string& targetLangCode) {
    if (m_isLoadingState) return false;
    if (m_textPaneTrans.inFlight) return true;
    if (m_textPaneTrans.showingTranslated) return exitTextPaneTranslationToOriginal(/*showNotice=*/true);

    const bool zh = tools3000::core::isUiLanguageChinese();
    const std::string currentOrig = m_document.textUtf8();
    if (currentOrig.find_first_not_of(" \t\r\n") == std::string::npos) {
        setTransientNotice(tools3000::core::trWCstrFor(zh, L"无可翻译文本", L"No text to translate"), 1800ULL);
        return false;
    }
    if (targetLangCode.empty() && m_textPaneTrans.hasFreshCacheFor(currentOrig)) {
        enterTextPaneTranslatedDocument(/*reuseCachedDoc=*/true);
        setTransientNotice(tools3000::core::trWCstrFor(zh, L"已切至译文", L"Showing translation"), 1600ULL);
        return true;
    }
    if (targetLangCode.empty() &&
        OcrTextPaneTranslationState::canReuseWorkbenchTranslation(
            currentOrig, m_document.originalRawTextUtf8(),
            m_document.isModifiedFromOriginal(), m_translation.translatedText)) {
        m_textPaneTrans.originalSnapshot = currentOrig;
        m_textPaneTrans.translatedText = m_translation.translatedText;
        m_textPaneTrans.targetLangLabel = m_translation.targetLangLabel;
        enterTextPaneTranslatedDocument(/*reuseCachedDoc=*/false);
        setTransientNotice(tools3000::core::trWCstrFor(zh, L"已切至译文", L"Showing translation"), 1800ULL);
        return true;
    }
    if (!m_onRequestTranslateText && !m_onRequestTranslate) return false;

    const uint64_t reqId = m_textPaneTrans.beginRequest(currentOrig);
    m_textPaneTranslatedDocument.clear();
    rebuildTextLayout();
    setTransientNotice(tools3000::core::trWCstrFor(zh, L"正在翻译文本...", L"Translating text..."), 30000ULL);
    auto postUi = [](std::function<void()> fn) {
        auto& dispatcher = tools3000::core::MainThreadDispatcher::instance();
        if (dispatcher.isInitialized()) dispatcher.post(std::move(fn));
        else fn();
    };
    if (m_onRequestTranslateText) {
        auto cb = m_onRequestTranslateText;
        cb(reqId, currentOrig, targetLangCode,
           [this, reqId, postUi](bool ok, std::string translated, std::wstring langLabel, std::wstring errMsg) {
               postUi([this, reqId, ok, trans = std::move(translated),
                       lbl = std::move(langLabel), err = std::move(errMsg)]() mutable {
                   applyTextPaneTranslateResult(reqId, ok, std::move(trans), std::move(lbl), std::move(err));
               });
           });
    } else {
        auto cb = m_onRequestTranslate;
        cb(reqId, targetLangCode,
           [this, reqId, postUi](bool ok, OcrWorkbenchTranslation res, std::wstring errMsg) {
               postUi([this, reqId, ok, transRes = std::move(res), err = std::move(errMsg)]() mutable {
                   if (!m_textPaneTrans.isCurrentRequest(reqId)) return;
                   if (ok && transRes.valid() && !m_translation.valid()) m_translation = transRes;
                   const bool hasText = ok && !transRes.translatedText.empty();
                   applyTextPaneTranslateResult(reqId, hasText, std::move(transRes.translatedText),
                                                std::move(transRes.targetLangLabel), std::move(err));
               });
           });
    }
    return true;
}

bool OcrResultWindow::createResources() {
    if (!m_d2dFactory && FAILED(tools3000::core::gpu::acquireSharedD2DFactory(m_d2dFactory.GetAddressOf()))) {
        return false;
    }
    if (!m_dwriteFactory && FAILED(DWriteCreateFactory(
            DWRITE_FACTORY_TYPE_SHARED, __uuidof(IDWriteFactory), &m_dwriteFactory))) {
        return false;
    }
    if (!m_renderTarget) {
        const auto properties = D2D1::RenderTargetProperties(
            D2D1_RENDER_TARGET_TYPE_DEFAULT,
            D2D1::PixelFormat(DXGI_FORMAT_B8G8R8A8_UNORM,
                              D2D1_ALPHA_MODE_PREMULTIPLIED),
            96.0f, 96.0f, D2D1_RENDER_TARGET_USAGE_GDI_COMPATIBLE,
            D2D1_FEATURE_LEVEL_DEFAULT);
        if (FAILED(m_d2dFactory->CreateDCRenderTarget(
                &properties, &m_renderTarget))) {
            return false;
        }
    }
    return createTextResources(m_scale);
}

bool OcrResultWindow::createTextResources(float scale) {
    if (!m_dwriteFactory) return false;

    Microsoft::WRL::ComPtr<IDWriteTextFormat> textFormat;
    Microsoft::WRL::ComPtr<IDWriteTextFormat> titleFormat;
    Microsoft::WRL::ComPtr<IDWriteTextFormat> buttonFormat;
    Microsoft::WRL::ComPtr<IDWriteTextFormat> hintFormat;
    Microsoft::WRL::ComPtr<IDWriteTextFormat> monoFormat;
    const wchar_t* uiFont = tools3000::core::resolveInstalledUiFontFamily(m_dwriteFactory.Get());
    const wchar_t* monoFont = tools3000::core::resolveInstalledMonoFontFamily(m_dwriteFactory.Get());
    const wchar_t* localeName = tools3000::core::resolveInstalledUiLocaleNameW();
    const auto createFormat = [&](float size, DWRITE_FONT_WEIGHT weight,
                                  IDWriteTextFormat** output) {
        return m_dwriteFactory->CreateTextFormat(
            uiFont, nullptr, weight, DWRITE_FONT_STYLE_NORMAL,
            DWRITE_FONT_STRETCH_NORMAL, size * scale,
            localeName,
            output);
    };
    if (FAILED(createFormat(OcrResultStyle::BaseBodyFont,
                            DWRITE_FONT_WEIGHT_MEDIUM, &textFormat)) ||
        FAILED(createFormat(OcrResultStyle::BaseTitleFont,
                            DWRITE_FONT_WEIGHT_SEMI_BOLD, &titleFormat)) ||
        FAILED(createFormat(OcrResultStyle::BaseButtonFont,
                            DWRITE_FONT_WEIGHT_SEMI_BOLD, &buttonFormat)) ||
        FAILED(createFormat(OcrResultStyle::BaseHintFont,
                            DWRITE_FONT_WEIGHT_MEDIUM, &hintFormat)) ||
        FAILED(m_dwriteFactory->CreateTextFormat(
            monoFont, nullptr, DWRITE_FONT_WEIGHT_SEMI_BOLD, DWRITE_FONT_STYLE_NORMAL,
            DWRITE_FONT_STRETCH_NORMAL, OcrResultStyle::BaseHintFont * scale,
            localeName, &monoFormat))) {
        return false;
    }
    textFormat->SetWordWrapping(DWRITE_WORD_WRAPPING_WRAP);
    textFormat->SetLineSpacing(DWRITE_LINE_SPACING_METHOD_UNIFORM,
                               OcrResultStyle::BaseBodyFont * scale * 1.50f,
                               OcrResultStyle::BaseBodyFont * scale * 1.20f);

    // 标题栏严格单行垂直居中，配合省略号裁剪防止窄窗口下复制反馈长文案折行腰斩
    titleFormat->SetWordWrapping(DWRITE_WORD_WRAPPING_NO_WRAP);
    titleFormat->SetParagraphAlignment(DWRITE_PARAGRAPH_ALIGNMENT_CENTER);
    tools3000::core::applyUiReadingDirection(titleFormat.Get());
    Microsoft::WRL::ComPtr<IDWriteInlineObject> titleEllipsisSign;
    if (SUCCEEDED(m_dwriteFactory->CreateEllipsisTrimmingSign(titleFormat.Get(), &titleEllipsisSign))) {
        DWRITE_TRIMMING titleTrimming{DWRITE_TRIMMING_GRANULARITY_CHARACTER, 0, 0};
        titleFormat->SetTrimming(&titleTrimming, titleEllipsisSign.Get());
    }

    buttonFormat->SetTextAlignment(DWRITE_TEXT_ALIGNMENT_CENTER);
    buttonFormat->SetParagraphAlignment(DWRITE_PARAGRAPH_ALIGNMENT_CENTER);
    buttonFormat->SetWordWrapping(DWRITE_WORD_WRAPPING_NO_WRAP);
    tools3000::core::applyUiReadingDirection(buttonFormat.Get());

    // 底部提示栏严格禁止多行折行，配合省略裁剪双保险确保 100% 单行显示
    hintFormat->SetWordWrapping(DWRITE_WORD_WRAPPING_NO_WRAP);
    hintFormat->SetParagraphAlignment(DWRITE_PARAGRAPH_ALIGNMENT_CENTER);
    tools3000::core::applyUiReadingDirection(hintFormat.Get());
    Microsoft::WRL::ComPtr<IDWriteInlineObject> ellipsisSign;
    if (SUCCEEDED(m_dwriteFactory->CreateEllipsisTrimmingSign(hintFormat.Get(), &ellipsisSign))) {
        DWRITE_TRIMMING trimming{DWRITE_TRIMMING_GRANULARITY_CHARACTER, 0, 0};
        hintFormat->SetTrimming(&trimming, ellipsisSign.Get());
    }

    monoFormat->SetTextAlignment(DWRITE_TEXT_ALIGNMENT_CENTER);
    monoFormat->SetParagraphAlignment(DWRITE_PARAGRAPH_ALIGNMENT_CENTER);
    monoFormat->SetWordWrapping(DWRITE_WORD_WRAPPING_NO_WRAP);

    m_textLayout.Reset();
    m_textFormat = std::move(textFormat);
    m_titleFormat = std::move(titleFormat);
    m_buttonFormat = std::move(buttonFormat);
    m_hintFormat = std::move(hintFormat);
    m_monoFormat = std::move(monoFormat);
    return true;
}

void OcrResultWindow::resetColorBrushes() {
    m_brushBg.Reset();
    m_brushInnerHighlight.Reset();
    m_brushText.Reset();
    m_brushMuted.Reset();
    m_brushBorder.Reset();
    m_brushBtn.Reset();
    m_brushBtnHover.Reset();
    m_brushAccent.Reset();
    m_brushAccentSubtle.Reset();
    m_brushSuccess.Reset();
    m_brushError.Reset();
    m_brushSelection.Reset();
}

void OcrResultWindow::reloadTheme() {
    resetColorBrushes();
    createTextResources(m_scale);
    rebuildTextLayout();
    if (m_hwnd && IsWindowVisible(m_hwnd)) {
        render();
    }
}

void OcrResultWindow::discardDeviceResources() {
    resetColorBrushes();
    releaseWorkbenchBitmaps();
    for (auto& item : m_lines) item.layout.Reset();
    m_textLayout.Reset();
    m_textFormat.Reset();
    m_titleFormat.Reset();
    m_buttonFormat.Reset();
    m_hintFormat.Reset();
    m_monoFormat.Reset();
    m_renderTarget.Reset();
    releaseSurface();
}

void OcrResultWindow::releaseSurface() {
    if (m_renderTarget) {
        RECT emptyRect{0, 0, 0, 0};
        m_renderTarget->BindDC(nullptr, &emptyRect);
    }
    if (m_memoryDc && m_previousBitmap) {
        SelectObject(m_memoryDc, m_previousBitmap);
    }
    m_previousBitmap = nullptr;
    if (m_bitmap) DeleteObject(m_bitmap);
    if (m_memoryDc) DeleteDC(m_memoryDc);
    if (m_screenDc) ReleaseDC(nullptr, m_screenDc);
    m_bitmap = nullptr;
    m_memoryDc = nullptr;
    m_screenDc = nullptr;
    m_pixels = nullptr;
    m_surfaceWidth = 0;
    m_surfaceHeight = 0;
}

bool OcrResultWindow::ensureSurface(int width, int height) {
    if (width <= 0 || height <= 0) return false;
    if (m_bitmap && m_surfaceWidth == width && m_surfaceHeight == height) return true;

    releaseSurface();
    m_screenDc = GetDC(nullptr);
    m_memoryDc = m_screenDc ? CreateCompatibleDC(m_screenDc) : nullptr;
    if (!m_screenDc || !m_memoryDc) {
        releaseSurface();
        return false;
    }

    BITMAPINFO bitmapInfo{};
    bitmapInfo.bmiHeader.biSize = sizeof(BITMAPINFOHEADER);
    bitmapInfo.bmiHeader.biWidth = width;
    bitmapInfo.bmiHeader.biHeight = -height;
    bitmapInfo.bmiHeader.biPlanes = 1;
    bitmapInfo.bmiHeader.biBitCount = 32;
    bitmapInfo.bmiHeader.biCompression = BI_RGB;
    m_bitmap = CreateDIBSection(m_screenDc, &bitmapInfo, DIB_RGB_COLORS,
                                &m_pixels, nullptr, 0);
    if (!m_bitmap || !m_pixels) {
        releaseSurface();
        return false;
    }
    m_previousBitmap = SelectObject(m_memoryDc, m_bitmap);
    if (!m_previousBitmap || m_previousBitmap == HGDI_ERROR) {
        m_previousBitmap = nullptr;
        releaseSurface();
        return false;
    }
    m_surfaceWidth = width;
    m_surfaceHeight = height;
    return true;
}

void OcrResultWindow::updatePlacement(bool isModeSwitch) {
    if (!m_hwnd || m_updatingPlacement) return;
    if (!isModeSwitch) {
        tools3000::core::VirtualDesktopController::ensureWindowOnCurrentVirtualDesktop(m_hwnd);
    }
    tools3000::core::ScopedFlagGuard placementGuard(m_updatingPlacement);

    const bool visibleNow = (IsWindowVisible(m_hwnd) != FALSE);
    if (m_isMaximized && visibleNow) {
        HMONITOR mon = MonitorFromWindow(m_hwnd, MONITOR_DEFAULTTONEAREST);
        if (!mon) mon = tools3000::core::dpi::activeMonitor();
        MONITORINFO mi{sizeof(mi)};
        const RECT workArea = (mon && GetMonitorInfoW(mon, &mi)) ? mi.rcWork : tools3000::core::dpi::workArea(mon);
        const float scale = tools3000::core::WinUtils::getUiScaleForMonitor(mon);
        const RECT maxRc = OcrResultViewMath::computeMaximizedWorkAreaRect(
            workArea,
            tools3000::core::dpi::scaleMetric(OcrResultStyle::BaseMinWidth, scale),
            tools3000::core::dpi::scaleMetric(OcrResultStyle::BaseMinHeight, scale));
        const bool dpiChanged = std::abs(m_scale - scale) > 0.001f;
        m_scale = scale;
        SetWindowPos(m_hwnd, HWND_TOPMOST, maxRc.left, maxRc.top,
                     maxRc.right - maxRc.left, maxRc.bottom - maxRc.top,
                     SWP_NOACTIVATE | SWP_NOOWNERZORDER);
        if (dpiChanged) createTextResources(scale);
        clampCurrentCanvasPan();
        rebuildTextLayout();
        return;
    }
    if (!visibleNow) {
        m_isMaximized = false;
        m_hasRestoreRect = false;
    }
    if (isModeSwitch && visibleNow) {
        HMONITOR mon = MonitorFromWindow(m_hwnd, MONITOR_DEFAULTTONEAREST);
        if (!mon) mon = tools3000::core::dpi::activeMonitor();
        const float scale = tools3000::core::WinUtils::getUiScaleForMonitor(mon);
        OcrResultGeometryPolicy::applyTabSwitchWindowRectIfNeeded(
            m_hwnd,
            tools3000::core::dpi::workArea(mon),
            scale,
            tools3000::core::dpi::scaleMetric(OcrResultStyle::BaseScreenMargin, scale),
            effectiveViewMode() == OcrViewMode::Split);
        rebuildTextLayout();
        return;
    }

    auto& cfg = tools3000::core::ConfigManager::instance();
    const OcrResultPlacementMode placementMode = OcrResultGeometryPolicy::parsePlacementMode(
        cfg.get<std::string>(OcrResultGeometryPolicy::kPlacementModeKey, "remember"));
    const bool savedPosValid = cfg.get<bool>(OcrResultGeometryPolicy::kSavedPosValidKey, false);
    const double savedPosXRatio = cfg.get<double>(OcrResultGeometryPolicy::kSavedPosXRatioKey, 0.5);
    const double savedPosYRatio = cfg.get<double>(OcrResultGeometryPolicy::kSavedPosYRatioKey, 0.5);
    const std::string savedMonitor = cfg.get<std::string>(OcrResultGeometryPolicy::kSavedMonitorKey, "");

    HMONITOR monitor = OcrResultGeometryPolicy::resolveTargetMonitor(
        placementMode, savedPosValid, savedMonitor,
        m_hasAnchorRect, m_anchorRect, tools3000::core::dpi::activeMonitor());
    const RECT workArea = tools3000::core::dpi::workArea(monitor);
    if (workArea.right <= workArea.left || workArea.bottom <= workArea.top) {
        return;
    }
    const float scale = tools3000::core::WinUtils::getUiScaleForMonitor(monitor);
    const unsigned effectiveScaledDpi = static_cast<unsigned>(std::lround(scale * 96.0f));
    const int margin = tools3000::core::dpi::scaleMetric(OcrResultStyle::BaseScreenMargin, scale);
    const int availableWidth = (std::max)(1, static_cast<int>(workArea.right - workArea.left) - margin * 2);
    const int availableHeight = (std::max)(1, static_cast<int>(workArea.bottom - workArea.top) - margin * 2);

    const OcrViewMode effMode = effectiveViewMode();
    const SIZE adaptiveSize = OcrResultGeometryPolicy::computeAdaptiveWindowSize(
        hasWorkbenchImage(), effMode == OcrViewMode::InPlace, effMode == OcrViewMode::Split,
        m_sourceImageBgra.cols, m_sourceImageBgra.rows, scale,
        OcrResultStyle::BasePadding, OcrResultStyle::BaseHeaderHeight, OcrResultStyle::BaseFooterHeight,
        availableWidth, availableHeight, OcrResultStyle::windowSizeForDpi(effectiveScaledDpi));

    const bool rememberSize = cfg.get<bool>(OcrResultGeometryPolicy::kRememberSizeKey, true);
    const int savedW = cfg.get<int>(OcrResultGeometryPolicy::kSavedWidthDipKey, 0);
    const int savedH = cfg.get<int>(OcrResultGeometryPolicy::kSavedHeightDipKey, 0);

    const RECT targetRc = OcrResultGeometryPolicy::resolveInitialWindowRect(
        workArea, scale, margin, m_hasAnchorRect, m_anchorRect,
        rememberSize, savedW, savedH, adaptiveSize, !hasWorkbenchImage(),
        placementMode, savedPosValid, savedPosXRatio, savedPosYRatio);

    const bool dpiChanged = std::abs(m_scale - scale) > 0.001f;
    m_scale = scale;
    SetWindowPos(m_hwnd, HWND_TOPMOST,
                 targetRc.left, targetRc.top,
                 targetRc.right - targetRc.left, targetRc.bottom - targetRc.top,
                 SWP_NOACTIVATE | SWP_NOOWNERZORDER);
    if (dpiChanged) createTextResources(scale);
    rebuildTextLayout();
}

void OcrResultWindow::rebuildTextLayout() {
    m_textLayout.Reset();
    m_lines.clear();
    m_maxScroll = 0.0f;
    m_totalContentHeight = 0.0f;
    const auto& docRows = m_document.rows();
    if (!m_textFormat || !m_dwriteFactory || docRows.empty() || !m_hwnd) return;

    RECT client{};
    GetClientRect(m_hwnd, &client);
    const int clientW = client.right - client.left;
    const int clientH = client.bottom - client.top;
    D2D1_RECT_F canvasPane{};
    D2D1_RECT_F textPane{};
    computePaneRects(clientW, clientH, canvasPane, textPane);
    const float paneW = (textPane.right > textPane.left)
        ? (textPane.right - textPane.left)
        : (std::max)(1.0f, static_cast<float>(clientW) - OcrResultStyle::BasePadding * m_scale * 2.0f);
    const float paneH = (textPane.bottom > textPane.top)
        ? (textPane.bottom - textPane.top)
        : (std::max)(1.0f, static_cast<float>(clientH) -
                           (OcrResultStyle::BaseHeaderHeight + OcrResultStyle::BaseFooterHeight) * m_scale);
    const float indexColWidth = BaseIndexColWidth * m_scale;
    const float rowPadX = BaseRowPadX * m_scale;
    const float rowPadY = BaseRowPadY * m_scale;
    const float rowGap = BaseRowGap * m_scale;
    const float paragraphExtraGap = 6.0f * m_scale;
    const float rightReserved = (BaseCopyIconAreaWidth + BaseScrollbarReserveWidth) * m_scale;
    const float contentWidth = (std::max)(
        1.0f, paneW - indexColWidth - rowPadX - rightReserved);
    const float viewportHeight = (std::max)(1.0f, paneH);

    // 1:1 渲染 OcrWorkbenchDocument 真实 DocumentRow，彻底消灭幽灵空行
    m_lines.reserve(docRows.size());
    float curY = 0.0f;
    for (size_t i = 0; i < docRows.size(); ++i) {
        if (i > 0 && docRows[i].paragraphBreakBefore) {
            curY += paragraphExtraGap;
        }
        LineItem item;
        item.text = docRows[i].text;
        if (SUCCEEDED(m_dwriteFactory->CreateTextLayout(
                item.text.c_str(), static_cast<UINT32>(item.text.size()),
                m_textFormat.Get(), contentWidth, 10000.0f, &item.layout)) && item.layout) {
            DWRITE_TEXT_METRICS metrics{};
            float textH = OcrResultStyle::BaseBodyFont * m_scale * 1.5f;
            if (SUCCEEDED(item.layout->GetMetrics(&metrics))) {
                textH = (std::max)(textH, metrics.height);
            }
            item.topY = curY;
            item.height = textH + rowPadY * 2.0f;
            curY += item.height + rowGap;
            m_lines.push_back(std::move(item));
        }
    }

    m_totalContentHeight = (std::max)(0.0f, curY - rowGap);
    m_maxScroll = (std::max)(0.0f, m_totalContentHeight - viewportHeight);
    m_scrollY = std::clamp(m_scrollY, 0.0f, m_maxScroll);

    auto clampPos = [&](TextPosition& pos) {
        if (!pos.isValid() || m_lines.empty()) {
            pos = {};
            return;
        }
        pos.line = std::clamp(pos.line, 0, static_cast<int>(m_lines.size()) - 1);
        pos.offset = (std::min)(pos.offset, static_cast<UINT32>(m_lines[pos.line].text.size()));
    };
    clampPos(m_selAnchor);
    clampPos(m_selCaret);
}

bool OcrResultWindow::undoEdit() {
    if (m_isLoadingState || !m_document.undo()) return false;
    rebuildTextLayout();
    if (!m_lines.empty() && m_selCaret.isValid()) {
        m_selCaret.line = std::clamp(m_selCaret.line, 0, static_cast<int>(m_lines.size()) - 1);
        m_selCaret.offset = (std::min)(m_selCaret.offset, static_cast<UINT32>(m_lines[m_selCaret.line].text.size()));
        m_selAnchor = m_selCaret;
    } else {
        clearSelection();
    }
    const bool zh = tools3000::core::isUiLanguageChinese();
    setTransientNotice(tools3000::core::trWCstrFor(zh, L"已撤销", L"Undone"), 1400ULL);
    return true;
}

bool OcrResultWindow::redoEdit() {
    if (m_isLoadingState || !m_document.redo()) return false;
    rebuildTextLayout();
    if (!m_lines.empty() && m_selCaret.isValid()) {
        m_selCaret.line = std::clamp(m_selCaret.line, 0, static_cast<int>(m_lines.size()) - 1);
        m_selCaret.offset = (std::min)(m_selCaret.offset, static_cast<UINT32>(m_lines[m_selCaret.line].text.size()));
        m_selAnchor = m_selCaret;
    } else {
        clearSelection();
    }
    const bool zh = tools3000::core::isUiLanguageChinese();
    setTransientNotice(tools3000::core::trWCstrFor(zh, L"已重做", L"Redone"), 1400ULL);
    return true;
}

bool OcrResultWindow::restoreOriginalText() {
    if (m_isLoadingState) return false;
    const bool zh = tools3000::core::isUiLanguageChinese();
    if (!m_document.restoreOriginal()) {
        setTransientNotice(tools3000::core::trWCstrFor(zh, L"当前已是原始识别文本", L"Already original text"), 1600ULL);
        return false;
    }
    clearSelection();
    rebuildTextLayout();
    setTransientNotice(tools3000::core::trWCstrFor(zh, L"已还原原文", L"Restored original"), 1800ULL);
    return true;
}

std::string OcrResultWindow::formatActiveMergedModeForSelection(const std::string& rawUtf8) const {
    if (!m_document.isMergeParagraphsEnabled() || rawUtf8.empty() || rawUtf8.find('\n') == std::string::npos) {
        return rawUtf8;
    }
    const std::string_view effectiveMode =
        (m_document.defaultLineBreakMode() == OcrEngine::kLineBreakModeSingleLine)
            ? std::string_view(OcrEngine::kLineBreakModeSingleLine)
            : std::string_view(OcrEngine::kLineBreakModeSmartMerge);
    return OcrEngine::formatTextForLineBreakModeUtf8(rawUtf8, effectiveMode);
}

void OcrResultWindow::setMergeParagraphs(bool enabled) {
    if (m_isLoadingState || m_document.isMergeParagraphsEnabled() == enabled) return;
    if (!m_document.setMergeParagraphs(enabled)) return;
    m_hoverLineIndex = m_hoverLineCopyBtn = m_pressedLineCopyBtn = m_copiedLineIndex = -1;
    m_scrollY = 0.0f;
    clearSelection();
    rebuildTextLayout();
    if (m_hwnd && IsWindowVisible(m_hwnd)) {
        render();
    }
}

void OcrResultWindow::moveCaretVertical(int lineDelta, bool extendSelection) {
    if (m_lines.empty() || (!m_hasCaret && !hasSelection())) return;
    TextPosition basePos = m_selCaret;
    if (!extendSelection && hasSelection()) {
        basePos = (lineDelta < 0)
            ? ((m_selAnchor < m_selCaret) ? m_selAnchor : m_selCaret)
            : ((m_selAnchor < m_selCaret) ? m_selCaret : m_selAnchor);
    }
    const int maxLine = static_cast<int>(m_lines.size()) - 1;
    const int curLine = std::clamp(basePos.line, 0, maxLine);
    const int targetLine = std::clamp(curLine + lineDelta, 0, maxLine);
    UINT32 curOff = (std::min)(basePos.offset, static_cast<UINT32>(m_lines[curLine].text.size()));

    UINT32 targetOff = (std::min)(curOff, static_cast<UINT32>(m_lines[targetLine].text.size()));
    if (targetLine != curLine && m_lines[curLine].layout && m_lines[targetLine].layout) {
        FLOAT cx = 0.0f;
        FLOAT cy = 0.0f;
        DWRITE_HIT_TEST_METRICS cm{};
        if (SUCCEEDED(m_lines[curLine].layout->HitTestTextPosition(curOff, FALSE, &cx, &cy, &cm))) {
            BOOL isTrailing = FALSE;
            BOOL isInside = FALSE;
            DWRITE_HIT_TEST_METRICS tm{};
            const float probeY = (lineDelta < 0) ? (std::max)(0.0f, m_lines[targetLine].height - 8.0f * m_scale) : 2.0f;
            if (SUCCEEDED(m_lines[targetLine].layout->HitTestPoint(cx, probeY, &isTrailing, &isInside, &tm))) {
                targetOff = (std::min)(
                    tm.textPosition + (isTrailing ? tm.length : 0u),
                    static_cast<UINT32>(m_lines[targetLine].text.size()));
            }
        }
    }

    m_selCaret = {targetLine, targetOff};
    if (!extendSelection) m_selAnchor = m_selCaret;
    m_hasCaret = true;
    syncImeState(false);
    scrollTextLineIntoView(targetLine);
    render();
}

void OcrResultWindow::moveCaretLineEdge(bool toEnd, bool extendSelection) {
    if (m_lines.empty() || (!m_hasCaret && !hasSelection())) return;
    const int curLine = std::clamp(m_selCaret.line, 0, static_cast<int>(m_lines.size()) - 1);
    const UINT32 edgeOff = toEnd ? static_cast<UINT32>(m_lines[curLine].text.size()) : 0u;
    m_selCaret = {curLine, edgeOff};
    if (!extendSelection) m_selAnchor = m_selCaret;
    m_hasCaret = true;
    syncImeState(false);
    scrollTextLineIntoView(curLine);
    render();
}

std::string OcrResultWindow::selectAndCopyWordAt(TextPosition pos) {
    if (m_lines.empty() || !pos.isValid()) return {};
    const int lineIdx = std::clamp(pos.line, 0, static_cast<int>(m_lines.size()) - 1);
    const std::wstring& lineStr = m_lines[lineIdx].text;
    if (lineStr.empty()) return {};

    size_t pivot = (std::min)(static_cast<size_t>(pos.offset), lineStr.size() - 1);
    if (classifyWordChar(lineStr[pivot]) == 0 && pivot > 0 && classifyWordChar(lineStr[pivot - 1]) != 0) {
        --pivot;
    }
    const int cls = classifyWordChar(lineStr[pivot]);
    if (cls == 0) return {};

    size_t wStart = pivot;
    while (wStart > 0 && classifyWordChar(lineStr[wStart - 1]) == cls) {
        --wStart;
    }
    size_t wEnd = pivot + 1;
    while (wEnd < lineStr.size() && classifyWordChar(lineStr[wEnd]) == cls) {
        ++wEnd;
    }
    // 剔除西文词块首尾多余句点
    if (cls == 1) {
        while (wStart < wEnd && lineStr[wStart] == L'.') ++wStart;
        while (wEnd > wStart && lineStr[wEnd - 1] == L'.') --wEnd;
        if (wStart >= wEnd) {
            wStart = pivot;
            wEnd = pivot + 1;
        }
    }

    m_selAnchor = {lineIdx, static_cast<UINT32>(wStart)};
    m_selCaret = {lineIdx, static_cast<UINT32>(wEnd)};
    m_hasCaret = true;
    m_isSelectingText = false;
    syncImeState(false);

    const std::string wordUtf8 = selectedTextUtf8();
    if (!wordUtf8.empty()) {
        m_copySucceeded = tools3000::core::WinUtils::copyToClipboard(wordUtf8);
        m_copiedLineIndex = -1;
        m_copiedSelection = false;
        m_copiedWord = true;
        m_copiedTime = GetTickCount64();
        if (m_hwnd) SetTimer(m_hwnd, CopyStateTimerId, CopyStateDurationMs, nullptr);
    }
    if (m_hwnd && IsWindowVisible(m_hwnd)) {
        render();
    }
    return wordUtf8;
}

void OcrResultWindow::insertTextAtCaret(const std::wstring& text) {
    if (m_isLoadingState || text.empty()) return;
    const auto outcome = m_document.insertText(
        {m_selAnchor.line, m_selAnchor.offset},
        {m_selCaret.line, m_selCaret.offset},
        text);
    if (!outcome.changed) return;
    m_selAnchor = {outcome.newAnchor.line, outcome.newAnchor.offset};
    m_selCaret = {outcome.newCaret.line, outcome.newCaret.offset};
    m_hasCaret = true;
    syncImeState(false);
    rebuildTextLayout();
    scrollTextLineIntoView(m_selCaret.line);
    if (m_hwnd && IsWindowVisible(m_hwnd)) render();
}

void OcrResultWindow::deleteBackwardAtCaret() {
    if (m_isLoadingState || !m_selCaret.isValid()) return;
    const auto outcome = m_document.deleteBackward(
        {m_selAnchor.line, m_selAnchor.offset},
        {m_selCaret.line, m_selCaret.offset});
    if (!outcome.changed) return;
    m_selAnchor = {outcome.newAnchor.line, outcome.newAnchor.offset};
    m_selCaret = {outcome.newCaret.line, outcome.newCaret.offset};
    m_hasCaret = true;
    syncImeState(false);
    rebuildTextLayout();
    scrollTextLineIntoView(m_selCaret.line);
    if (m_hwnd && IsWindowVisible(m_hwnd)) render();
}

void OcrResultWindow::deleteForwardAtCaret() {
    if (m_isLoadingState || !m_selCaret.isValid()) return;
    const auto outcome = m_document.deleteForward(
        {m_selAnchor.line, m_selAnchor.offset},
        {m_selCaret.line, m_selCaret.offset});
    if (!outcome.changed) return;
    m_selAnchor = {outcome.newAnchor.line, outcome.newAnchor.offset};
    m_selCaret = {outcome.newCaret.line, outcome.newCaret.offset};
    m_hasCaret = true;
    syncImeState(false);
    rebuildTextLayout();
    scrollTextLineIntoView(m_selCaret.line);
    if (m_hwnd && IsWindowVisible(m_hwnd)) render();
}

bool OcrResultWindow::hasSelection() const noexcept {
    return m_selAnchor.isValid() && m_selCaret.isValid() && m_selAnchor != m_selCaret && !m_lines.empty();
}

std::string OcrResultWindow::selectedTextUtf8() const {
    if (!hasSelection()) return {};
    TextPosition start = (m_selAnchor < m_selCaret) ? m_selAnchor : m_selCaret;
    TextPosition end = (m_selAnchor < m_selCaret) ? m_selCaret : m_selAnchor;

    const int maxLine = static_cast<int>(m_lines.size()) - 1;
    start.line = std::clamp(start.line, 0, maxLine);
    end.line = std::clamp(end.line, 0, maxLine);
    start.offset = (std::min)(start.offset, static_cast<UINT32>(m_lines[start.line].text.size()));
    end.offset = (std::min)(end.offset, static_cast<UINT32>(m_lines[end.line].text.size()));

    std::wstring selectedWide;
    if (start.line == end.line) {
        if (end.offset > start.offset) {
            selectedWide = m_lines[start.line].text.substr(start.offset, end.offset - start.offset);
        }
    } else {
        for (int i = start.line; i <= end.line; ++i) {
            if (i > start.line) selectedWide += L"\r\n";
            const auto& lineText = m_lines[i].text;
            if (i == start.line) {
                selectedWide += lineText.substr(start.offset);
            } else if (i == end.line) {
                selectedWide += lineText.substr(0, end.offset);
            } else {
                selectedWide += lineText;
            }
        }
    }
    return tools3000::core::WinUtils::wstringToUtf8(selectedWide);
}

void OcrResultWindow::setSelectionRange(TextPosition anchor, TextPosition caret) {
    if (m_lines.empty()) {
        clearSelection();
        return;
    }
    const int maxLine = static_cast<int>(m_lines.size()) - 1;
    anchor.line = std::clamp(anchor.line, 0, maxLine);
    caret.line = std::clamp(caret.line, 0, maxLine);
    anchor.offset = (std::min)(anchor.offset, static_cast<UINT32>(m_lines[anchor.line].text.size()));
    caret.offset = (std::min)(caret.offset, static_cast<UINT32>(m_lines[caret.line].text.size()));
    m_selAnchor = anchor;
    m_selCaret = caret;
    if (m_hwnd && IsWindowVisible(m_hwnd)) render();
}

void OcrResultWindow::selectAll() {
    if (m_lines.empty()) return;
    m_selAnchor = {0, 0};
    const int lastLine = static_cast<int>(m_lines.size()) - 1;
    m_selCaret = {lastLine, static_cast<UINT32>(m_lines[lastLine].text.size())};
    if (m_hwnd && IsWindowVisible(m_hwnd)) render();
}

void OcrResultWindow::clearSelection() {
    m_selAnchor = {};
    m_selCaret = {};
    m_hasCaret = false;
    m_isSelectingText = false;
    syncImeState(false);
}

std::string OcrResultWindow::effectiveCopyTextUtf8() const {
    const OcrViewMode effMode = effectiveViewMode();
    const bool hasCanvasSel = !isShowingTranslated() &&
                              (hasCanvasCharSelection() || !m_selectedCanvasLines.empty());
    if (effMode == OcrViewMode::InPlace) {
        if (isShowingTranslated() && !m_translation.translatedText.empty()) {
            return m_translation.translatedText;
        }
        if (hasCanvasSel) {
            return formatActiveMergedModeForSelection(selectedInPlaceTextUtf8());
        }
        return isTextPaneShowingTranslated() ? m_textPaneOriginalDocument.textUtf8() : m_document.textUtf8();
    }
    if (hasSelection()) {
        return selectedTextUtf8();
    }
    if (effMode == OcrViewMode::Split && hasCanvasSel) {
        return formatActiveMergedModeForSelection(selectedInPlaceTextUtf8());
    }
    return m_document.textUtf8();
}

void OcrResultWindow::copySelectionOrAll() {
    const OcrViewMode effMode = effectiveViewMode();
    if (effMode == OcrViewMode::InPlace && isShowingTranslated() && !m_translation.translatedText.empty()) {
        copyTranslatedText();
        return;
    }
    const bool hasCanvasSel = !isShowingTranslated() &&
                              (hasCanvasCharSelection() || !m_selectedCanvasLines.empty());
    const bool copyingSelection =
        (effMode == OcrViewMode::InPlace && hasCanvasSel) ||
        hasSelection() ||
        (effMode == OcrViewMode::Split && hasCanvasSel);
    if (copyingSelection) {
        const std::string selUtf8 = effectiveCopyTextUtf8();
        if (selUtf8.empty()) return;
        m_copySucceeded = tools3000::core::WinUtils::copyToClipboard(selUtf8);
        m_copiedLineIndex = -1;
        m_copiedSelection = true;
        m_copiedWord = false;
        m_copiedTime = GetTickCount64();
        if (m_hwnd) SetTimer(m_hwnd, CopyStateTimerId, CopyStateDurationMs, nullptr);
        render();
        return;
    }
    copyAll();
}

bool OcrResultWindow::isFooterHintSingleLine(float clientWidth) const {
    if (!m_dwriteFactory || !m_hintFormat) return false;
    const float padding = OcrResultStyle::BasePadding * m_scale;
    const float copyWidth = OcrResultStyle::BaseButtonWidth * m_scale;
    const float closeWidth = OcrResultStyle::BaseCloseButtonWidth * m_scale;
    const float buttonGap = OcrResultStyle::BaseButtonGap * m_scale;
    const float buttonHeight = OcrResultStyle::BaseButtonHeight * m_scale;
    const float availWidth = (std::max)(
        1.0f, clientWidth - padding * 2.0f - copyWidth - closeWidth - buttonGap * 2.0f);

    for (bool chinese : {true, false}) {
        const wchar_t* text = footerHintText(chinese, false);
        Microsoft::WRL::ComPtr<IDWriteTextLayout> layout;
        if (FAILED(m_dwriteFactory->CreateTextLayout(
                text, static_cast<UINT32>(wcslen(text)),
                m_hintFormat.Get(), availWidth, buttonHeight, &layout)) || !layout) {
            return false;
        }
        DWRITE_TEXT_METRICS metrics{};
        if (FAILED(layout->GetMetrics(&metrics)) || metrics.lineCount > 1) {
            return false;
        }
    }
    return true;
}

bool OcrResultWindow::computeScrollbarMetrics(
    int clientWidth, int clientHeight,
    D2D1_RECT_F& outTrackRect, D2D1_RECT_F& outThumbRect) const {
    if (effectiveViewMode() == OcrViewMode::InPlace) return false;
    if (m_maxScroll <= 0.5f || m_totalContentHeight <= 1.0f) return false;
    D2D1_RECT_F canvasPane{};
    D2D1_RECT_F textPane{};
    computePaneRects(clientWidth, clientHeight, canvasPane, textPane);
    const float vpTop = textPane.top;
    const float vpBottom = textPane.bottom;
    const float vpH = vpBottom - vpTop;
    if (vpH <= 8.0f || textPane.right <= textPane.left) return false;

    const float rightEdge = textPane.right;
    outTrackRect = D2D1::RectF(rightEdge - 10.0f * m_scale, vpTop, rightEdge + 4.0f * m_scale, vpBottom);
    const float thumbH = std::clamp(vpH * (vpH / m_totalContentHeight), 24.0f * m_scale, vpH);
    const float ratio = std::clamp(m_scrollY / m_maxScroll, 0.0f, 1.0f);
    const float thumbY = vpTop + (vpH - thumbH) * ratio;
    const float visualW = (m_hoverScrollbar || m_draggingScrollbar) ? 6.0f * m_scale : 4.5f * m_scale;
    outThumbRect = D2D1::RectF(rightEdge - visualW, thumbY, rightEdge, thumbY + thumbH);
    return true;
}

D2D1_RECT_F OcrResultWindow::computeLineCopyButtonRect(int lineIndex, int clientWidth) const {
    if (lineIndex < 0 || lineIndex >= static_cast<int>(m_lines.size())) return {};
    RECT client{};
    if (m_hwnd) GetClientRect(m_hwnd, &client);
    D2D1_RECT_F canvasPane{};
    D2D1_RECT_F textPane{};
    computePaneRects(clientWidth, (std::max)(1, static_cast<int>(client.bottom - client.top)), canvasPane, textPane);
    const float header = textPane.top;
    const float rowRight = textPane.right -
                           (m_maxScroll > 0.5f ? BaseScrollbarReserveWidth * m_scale : 0.0f);
    const float btnSize = 22.0f * m_scale;
    const float rowTop = header + m_lines[lineIndex].topY - m_scrollY;
    const float btnRight = rowRight - 4.0f * m_scale;
    const float btnTop = rowTop + (std::max)(2.0f * m_scale, (m_lines[lineIndex].height - btnSize) * 0.5f);
    return D2D1::RectF(btnRight - btnSize, btnTop, btnRight, btnTop + btnSize);
}

OcrResultWindow::TextPosition OcrResultWindow::hitTestTextPosition(POINT clientPt) const {
    if (m_lines.empty()) return {};

    RECT client{};
    if (m_hwnd) GetClientRect(m_hwnd, &client);
    D2D1_RECT_F canvasPane{};
    D2D1_RECT_F textPane{};
    computePaneRects((std::max)(1, static_cast<int>(client.right - client.left)),
                     (std::max)(1, static_cast<int>(client.bottom - client.top)),
                     canvasPane, textPane);
    const float header = textPane.top;
    const float indexColWidth = BaseIndexColWidth * m_scale;
    const float rowPadX = BaseRowPadX * m_scale;
    const float rowPadY = BaseRowPadY * m_scale;
    const float textOriginX = textPane.left + indexColWidth + rowPadX * 0.5f;
    const float relY = static_cast<float>(clientPt.y) - header + m_scrollY;

    int lineIdx = 0;
    if (relY <= m_lines.front().topY) {
        lineIdx = 0;
    } else if (relY >= m_lines.back().topY + m_lines.back().height) {
        lineIdx = static_cast<int>(m_lines.size()) - 1;
    } else {
        for (int i = 0; i < static_cast<int>(m_lines.size()); ++i) {
            const float nextTop = (i + 1 < static_cast<int>(m_lines.size()))
                ? m_lines[i + 1].topY
                : (m_lines[i].topY + m_lines[i].height);
            if (relY < nextTop) {
                lineIdx = i;
                break;
            }
        }
    }

    const auto& item = m_lines[lineIdx];
    if (!item.layout) {
        return {lineIdx, 0};
    }

    const float localX = static_cast<float>(clientPt.x) - textOriginX;
    const float localY = relY - (item.topY + rowPadY);
    BOOL isTrailingHit = FALSE;
    BOOL isInside = FALSE;
    DWRITE_HIT_TEST_METRICS metrics{};
    if (SUCCEEDED(item.layout->HitTestPoint(localX, localY, &isTrailingHit, &isInside, &metrics))) {
        UINT32 offset = metrics.textPosition + (isTrailingHit ? metrics.length : 0u);
        offset = (std::min)(offset, static_cast<UINT32>(item.text.size()));
        return {lineIdx, offset};
    }
    return {lineIdx, 0};
}

void OcrResultWindow::showResult(const std::string& text, const RECT* anchorRect,
                                 const std::wstring& statusBadge,
                                 const std::wstring& statusDetail,
                                 OcrTextSource source) {
    const bool hasAnchor = (anchorRect != nullptr && anchorRect->right > anchorRect->left && anchorRect->bottom > anchorRect->top);
    const RECT capturedAnchor = hasAnchor ? *anchorRect : RECT{};
    auto& dispatcher = tools3000::core::MainThreadDispatcher::instance();
    if (m_hwnd && GetWindowThreadProcessId(m_hwnd, nullptr) != GetCurrentThreadId()) {
        dispatcher.post([this, text, hasAnchor, capturedAnchor, statusBadge, statusDetail, source]() {
            showResult(text, hasAnchor ? &capturedAnchor : nullptr, statusBadge, statusDetail, source);
        });
        return;
    }
    if (!m_hwnd && dispatcher.isInitialized() && !dispatcher.isOwnerThread()) {
        dispatcher.post([this, text, hasAnchor, capturedAnchor, statusBadge, statusDetail, source]() {
            showResult(text, hasAnchor ? &capturedAnchor : nullptr, statusBadge, statusDetail, source);
        });
        return;
    }

    if ((!m_hwnd || !IsWindow(m_hwnd)) && !initialize()) return;

    const bool alreadyVisible = IsWindowVisible(m_hwnd) != FALSE;
    if (hasAnchor) {
        m_hasAnchorRect = true;
        m_anchorRect = capturedAnchor;
    } else if (!alreadyVisible) {
        m_hasAnchorRect = false;
        m_anchorRect = {};
    }

    // 纯文本入口清空旧工作台图像与回调，保证向后兼容 Text 模式
    resetWorkbenchRuntimeState(/*clearCallbacks=*/true);
    m_findReplaceVisible = false;
    m_waitingDeepOcrUpgrade = false;
    m_deepOcrRerunInFlight = false;
    ++m_deepOcrRerunGeneration;
    m_transientNotice.clear();
    m_transientNoticeUntil = 0;

    resetResultText(text, source);
    m_statusBadge = statusBadge;
    m_statusDetail = statusDetail;
    m_statusBadgeRect = {};
    m_hoverStatusBadge = false;
    m_maxScroll = 0.0f;
    m_totalContentHeight = 0.0f;
    m_copiedTime = 0;
    m_copySucceeded = false;
    m_copiedSelection = false;
    m_copiedWord = false;
    m_hoverTopMin = m_hoverTopMax = m_hoverTopClose = false;
    m_hoverZoomBarBtn = OcrZoomBarButton::None;
    m_hoverMerge = m_hoverCopy = m_hoverClose = m_hoverScrollbar = m_draggingScrollbar = false;
    m_pressedTopMinBtn = m_pressedTopMaxBtn = m_pressedTopCloseBtn = false;
    m_pressedZoomBarBtn = OcrZoomBarButton::None;
    m_pressedMergeBtn = m_pressedCopyBtn = m_pressedCloseBtn = false;
    resetColorBrushes();
    KillTimer(m_hwnd, CopyStateTimerId);

    if (!alreadyVisible || hasAnchor) {
        updatePlacement();
    } else {
        tools3000::core::VirtualDesktopController::ensureWindowOnCurrentVirtualDesktop(m_hwnd);
        rebuildTextLayout();
    }
    syncImeState(true);
    if (!alreadyVisible) {
        m_showTime = GetTickCount64();
        m_currentAlpha = 0.0f;
        ShowWindow(m_hwnd, SW_SHOW);
        SetTimer(m_hwnd, FadeTimerId, FadeIntervalMs, nullptr);
    } else {
        if (IsIconic(m_hwnd)) ShowWindow(m_hwnd, SW_RESTORE);
        // 窗口已可见时直接稳态满不透明 (255.0f)，杜绝旧版误设为 1.0f 导致窗口变 1/255 透明幽灵窗
        KillTimer(m_hwnd, FadeTimerId);
        m_currentAlpha = 255.0f;
    }
    SetForegroundWindow(m_hwnd);
    SetFocus(m_hwnd);
    render();
}

void OcrResultWindow::updateLoadingStatus(const std::string& statusText, const std::wstring& statusBadge) {
    auto& dispatcher = tools3000::core::MainThreadDispatcher::instance();
    if (m_hwnd && GetWindowThreadProcessId(m_hwnd, nullptr) != GetCurrentThreadId()) {
        dispatcher.post([this, statusText, statusBadge]() {
            updateLoadingStatus(statusText, statusBadge);
        });
        return;
    }
    if (!m_hwnd || !IsWindow(m_hwnd) || !IsWindowVisible(m_hwnd) || !m_isLoadingState) {
        return;
    }
    m_document.setLoadingPlaceholder(statusText);
    m_statusBadge = statusBadge;
    rebuildTextLayout();
    render();
}

void OcrResultWindow::copyAll() {
    const bool inPlaceOriginalWithPaneTrans =
        (effectiveViewMode() == OcrViewMode::InPlace) && !isShowingTranslated() && isTextPaneShowingTranslated();
    const std::string& full = inPlaceOriginalWithPaneTrans
        ? m_textPaneOriginalDocument.textUtf8()
        : m_document.textUtf8();
    if (full.empty()) return;
    m_copySucceeded = tools3000::core::WinUtils::copyToClipboard(full);
    m_copiedLineIndex = -1;
    m_copiedSelection = false;
    m_copiedWord = false;
    m_copiedTime = GetTickCount64();
    if (m_hwnd) SetTimer(m_hwnd, CopyStateTimerId, CopyStateDurationMs, nullptr);
    render();
}

void OcrResultWindow::copyLine(int lineIndex) {
    if (lineIndex < 0 || lineIndex >= static_cast<int>(m_lines.size())) return;
    const std::string utf8Line = tools3000::core::WinUtils::wstringToUtf8(m_lines[lineIndex].text);
    if (utf8Line.empty()) return;
    m_copySucceeded = tools3000::core::WinUtils::copyToClipboard(utf8Line);
    m_copiedLineIndex = lineIndex;
    m_copiedSelection = false;
    m_copiedWord = false;
    m_copiedTime = GetTickCount64();
    if (m_hwnd) SetTimer(m_hwnd, CopyStateTimerId, CopyStateDurationMs, nullptr);
    render();
}

uint64_t OcrResultWindow::beginLoadingSession() noexcept {
    return m_loadingSessionGeneration.fetch_add(1, std::memory_order_acq_rel) + 1;
}

bool OcrResultWindow::isLoadingSessionActive(uint64_t token) const noexcept {
    return token != 0 &&
           m_loadingSessionGeneration.load(std::memory_order_acquire) == token;
}

void OcrResultWindow::hide() {
    // 无论窗口句柄是否已初始化，关闭/取消动作必须立即递增会话代数，阻断在途异步 OCR 完成后重新弹出已关闭窗口
    m_loadingSessionGeneration.fetch_add(1, std::memory_order_acq_rel);
    if (!m_hwnd) return;
    if (GetCapture() == m_hwnd) ReleaseCapture();
    KillTimer(m_hwnd, FadeTimerId);
    KillTimer(m_hwnd, CopyStateTimerId);
    KillTimer(m_hwnd, LoadingAnimTimerId);
    KillTimer(m_hwnd, DeepOcrPollTimerId);
    m_isLoadingState = false;
    m_loadingStartTick = 0;
    m_statusBadge.clear();
    m_statusDetail.clear();
    m_statusBadgeRect = {};
    m_hoverStatusBadge = false;
    m_isMaximized = m_hasRestoreRect = m_spacePanKeyHeld = false;
    m_restoreRect = {};
    m_canvasZoomBar = {};
    m_hoverTopMin = m_hoverTopMax = m_hoverTopClose = false;
    m_hoverZoomBarBtn = OcrZoomBarButton::None;
    ShowWindow(m_hwnd, SW_HIDE);
    releaseSurface();
    m_lines.clear();
    m_lines.shrink_to_fit();
    m_textLayout.Reset();
    m_document.clear();
    resetWorkbenchRuntimeState(/*clearCallbacks=*/true);
    m_ocrLines.shrink_to_fit();
    m_ocrQrCodes.shrink_to_fit();
    m_findReplaceVisible = false;
    m_waitingDeepOcrUpgrade = false;
    m_deepOcrRerunInFlight = false;
    ++m_deepOcrRerunGeneration;
    m_transientNotice.clear();
    m_transientNoticeUntil = 0;
    clearSelection();
    syncImeState(true);
    m_draggingScrollbar = false;
    tools3000::core::WinUtils::trimWorkingSet();
}

void OcrResultWindow::updateHover(POINT point) {
    const bool hoverTopMin = (m_btnTopMinRect.right > m_btnTopMinRect.left) && contains(m_btnTopMinRect, point);
    const bool hoverTopMax = (m_btnTopMaxRect.right > m_btnTopMaxRect.left) && contains(m_btnTopMaxRect, point);
    const bool hoverTopClose = contains(m_btnTopCloseRect, point);
    const OcrZoomBarButton hoverZoomBarBtn = m_canvasZoomBar.hitTest(point);
    const bool overZoomBar = m_canvasZoomBar.containsBar(point);
    const bool hoverMerge = (m_btnMergeRect.right > m_btnMergeRect.left) && contains(m_btnMergeRect, point);
    const bool hoverPin = (m_btnPinRect.right > m_btnPinRect.left) && contains(m_btnPinRect, point);
    const bool hoverTranslate = (m_btnTranslateRect.right > m_btnTranslateRect.left) && contains(m_btnTranslateRect, point);
    const bool hoverCanvasStyle = (m_btnCanvasStyleRect.right > m_btnCanvasStyleRect.left) && contains(m_btnCanvasStyleRect, point);
    int hoverViewTab = -1;
    for (int i = 0; i < 3; ++i) {
        if (m_btnViewTabRects[i].right > m_btnViewTabRects[i].left && contains(m_btnViewTabRects[i], point)) {
            hoverViewTab = i;
            break;
        }
    }
    const bool hoverCopyTable = (m_btnCopyTableRect.right > m_btnCopyTableRect.left) && contains(m_btnCopyTableRect, point);
    const bool hoverCopy = contains(m_btnCopyRect, point);
    const bool hoverClose = contains(m_btnCloseRect, point);
    const bool hoverDeepGuideDismiss = (m_btnDeepGuideDismissRect.right > m_btnDeepGuideDismissRect.left) &&
                                       contains(m_btnDeepGuideDismissRect, point);
    const bool hoverDeepGuide = !hoverDeepGuideDismiss &&
                                (m_btnDeepGuideRect.right > m_btnDeepGuideRect.left) &&
                                contains(m_btnDeepGuideRect, point);
    const bool hoverStatusBadge = (!m_isLoadingState && !m_statusDetail.empty() &&
                                   m_statusBadgeRect.right > m_statusBadgeRect.left &&
                                   contains(m_statusBadgeRect, point));
    const int hoverActionPill = hitTestActionPill(point);
    const bool hoverInputSlot =
        (m_findInputRect.right > m_findInputRect.left && contains(m_findInputRect, point)) ||
        (m_replaceInputRect.right > m_replaceInputRect.left && contains(m_replaceInputRect, point)) ||
        (m_inlineEditBoxRect.right > m_inlineEditBoxRect.left && contains(m_inlineEditBoxRect, point));

    RECT client{};
    GetClientRect(m_hwnd, &client);
    const int clientW = client.right - client.left;
    const int clientH = client.bottom - client.top;
    const float header = effectiveHeaderHeight();

    D2D1_RECT_F canvasPane{};
    D2D1_RECT_F textPane{};
    computePaneRects(clientW, clientH, canvasPane, textPane);

    D2D1_RECT_F trackRect{};
    D2D1_RECT_F thumbRect{};
    const bool hoverScrollbar =
        computeScrollbarMetrics(clientW, clientH, trackRect, thumbRect) &&
        contains(trackRect, point);

    int hoverCanvasLine = -1;
    int hoverTranslatedBlock = -1;
    int hoverCanvasQr = -1;
    const bool inCanvasPane = (canvasPane.right > canvasPane.left && !m_isLoadingState &&
                               point.x >= canvasPane.left && point.x <= canvasPane.right &&
                               point.y >= canvasPane.top && point.y <= canvasPane.bottom);
    if (inCanvasPane && !m_roiSelectMode && !overZoomBar) {
        if (m_showingTranslated && !m_peekingOriginal) {
            hoverTranslatedBlock = hitTestTranslatedBlock(point, canvasPane);
        } else {
            hoverCanvasQr = hitTestCanvasQrCode(point, canvasPane);
            if (hoverCanvasQr < 0) hoverCanvasLine = hitTestCanvasOcrLine(point, canvasPane);
        }
    }

    int hoverLine = -1;
    int hoverCopyBtn = -1;
    bool inTextViewport = false;
    bool overLineIndex = false;
    if (!hoverScrollbar &&
        textPane.right > textPane.left &&
        point.x >= textPane.left && point.x <= textPane.right &&
        point.y >= textPane.top && point.y <= textPane.bottom) {
        inTextViewport = true;
        overLineIndex = (point.x < textPane.left + BaseIndexColWidth * m_scale);
        const float relY = static_cast<float>(point.y) - textPane.top + m_scrollY;
        for (int i = 0; i < static_cast<int>(m_lines.size()); ++i) {
            if (relY >= m_lines[i].topY && relY <= m_lines[i].topY + m_lines[i].height) {
                hoverLine = i;
                if (contains(computeLineCopyButtonRect(i, clientW), point)) hoverCopyBtn = i;
                break;
            }
        }
    }

    const bool hoverEnabledActionPill =
        (hoverActionPill >= 0 &&
         hoverActionPill < static_cast<int>(m_actionPills.size()) &&
         m_actionPills[static_cast<size_t>(hoverActionPill)].enabled);
    const bool hoverEnabledZoomBtn =
        hoverZoomBarBtn == OcrZoomBarButton::Reset || hoverZoomBarBtn == OcrZoomBarButton::Fit ||
        (hoverZoomBarBtn == OcrZoomBarButton::ZoomOut && m_canvasZoom > OcrResultViewMath::kMinCanvasZoom + 0.005f) ||
        (hoverZoomBarBtn == OcrZoomBarButton::ZoomIn && m_canvasZoom < OcrResultViewMath::kMaxCanvasZoom - 0.005f);
    const cv::Mat& activeCanvasImg = (m_showingTranslated && !m_peekingOriginal && !m_translatedImageBgra.empty())
        ? m_translatedImageBgra : m_sourceImageBgra;
    const bool canPanBlankCanvas =
        inCanvasPane && !overZoomBar && !m_roiSelectMode && hoverCanvasLine < 0 && hoverCanvasQr < 0 &&
        hoverTranslatedBlock < 0 &&
        OcrResultViewMath::canPanCanvas(canvasPane, activeCanvasImg.cols, activeCanvasImg.rows,
                                        m_canvasZoom, m_scale, canvasBottomPanClearance());
    const bool anyTopBtn = hoverTopMin || hoverTopMax || hoverTopClose || hoverMerge || hoverPin ||
                           hoverTranslate || hoverCanvasStyle || hoverViewTab >= 0 || hoverEnabledActionPill;
    const bool inDragHeader = (point.y >= 0 && point.y < header && !anyTopBtn);
    LPCWSTR cursorId = IDC_ARROW;
    if (hoverEnabledZoomBtn || anyTopBtn || hoverCopyTable || hoverCopy || hoverClose || hoverDeepGuide ||
        hoverDeepGuideDismiss || hoverScrollbar || hoverCopyBtn >= 0 || hoverCanvasQr >= 0 ||
        (overLineIndex && hoverLine >= 0)) {
        cursorId = IDC_HAND;
    } else if (overZoomBar) {
        cursorId = IDC_ARROW;
    } else if (m_roiSelectMode && inCanvasPane && hoverActionPill < 0) {
        cursorId = IDC_CROSS;
    } else if (inCanvasPane && m_spacePanKeyHeld && m_canvasZoom > OcrResultViewMath::kPanEnableZoomEpsilon) {
        cursorId = IDC_SIZEALL;
    } else if (hoverInputSlot || hoverTranslatedBlock >= 0 || hoverCanvasLine >= 0 ||
               (inTextViewport && !m_lines.empty() && !(overLineIndex && hoverLine >= 0) && hoverCopyBtn < 0)) {
        cursorId = IDC_IBEAM;
    } else if (canPanBlankCanvas || inDragHeader) {
        cursorId = IDC_SIZEALL;
    }
    SetCursor(LoadCursorW(nullptr, cursorId));

    if (hoverTopMin == m_hoverTopMin && hoverTopMax == m_hoverTopMax &&
        hoverTopClose == m_hoverTopClose && hoverZoomBarBtn == m_hoverZoomBarBtn &&
        hoverMerge == m_hoverMerge && hoverPin == m_hoverPin && hoverTranslate == m_hoverTranslate &&
        hoverCanvasStyle == m_hoverCanvasStyle && hoverViewTab == m_hoverViewTab &&
        hoverCopyTable == m_hoverCopyTable && hoverCopy == m_hoverCopy && hoverClose == m_hoverClose &&
        hoverDeepGuide == m_hoverDeepGuide && hoverDeepGuideDismiss == m_hoverDeepGuideDismiss &&
        hoverStatusBadge == m_hoverStatusBadge && hoverActionPill == m_hoverActionPill &&
        hoverScrollbar == m_hoverScrollbar && hoverLine == m_hoverLineIndex &&
        hoverCopyBtn == m_hoverLineCopyBtn && hoverCanvasLine == m_hoverCanvasLine &&
        hoverTranslatedBlock == m_hoverTranslatedBlock && hoverCanvasQr == m_hoverCanvasQr) {
        return;
    }
    m_hoverTopMin = hoverTopMin; m_hoverTopMax = hoverTopMax; m_hoverTopClose = hoverTopClose;
    m_hoverZoomBarBtn = hoverZoomBarBtn; m_hoverMerge = hoverMerge; m_hoverPin = hoverPin;
    m_hoverTranslate = hoverTranslate; m_hoverCanvasStyle = hoverCanvasStyle; m_hoverViewTab = hoverViewTab;
    m_hoverCopyTable = hoverCopyTable; m_hoverCopy = hoverCopy; m_hoverClose = hoverClose;
    m_hoverDeepGuide = hoverDeepGuide; m_hoverDeepGuideDismiss = hoverDeepGuideDismiss;
    m_hoverStatusBadge = hoverStatusBadge; m_hoverActionPill = hoverActionPill;
    m_hoverScrollbar = hoverScrollbar; m_hoverLineIndex = hoverLine; m_hoverLineCopyBtn = hoverCopyBtn;
    m_hoverCanvasLine = hoverCanvasLine; m_hoverTranslatedBlock = hoverTranslatedBlock; m_hoverCanvasQr = hoverCanvasQr;
    render();
}

void OcrResultWindow::render(int retryDepth) {
    if (!m_hwnd || !IsWindowVisible(m_hwnd)) return;
    if (!m_renderTarget && !createResources()) return;

    RECT client{};
    GetClientRect(m_hwnd, &client);
    const int width = client.right - client.left;
    const int height = client.bottom - client.top;
    if (!ensureSurface(width, height)) return;
    std::memset(m_pixels, 0, static_cast<size_t>(width) * height * 4);

    RECT bindRect{0, 0, width, height};
    if (FAILED(m_renderTarget->BindDC(m_memoryDc, &bindRect))) return;

    renderToBoundTarget(width, height);

    const HRESULT endResult = m_renderTarget->EndDraw();
    if (endResult == D2DERR_RECREATE_TARGET) {
        discardDeviceResources();
        if (retryDepth < 1 && createResources()) {
            rebuildTextLayout();
            render(retryDepth + 1);
        }
        return;
    }
    if (FAILED(endResult)) return;

    POINT source{0, 0};
    SIZE size{width, height};
    BLENDFUNCTION blend{AC_SRC_OVER, 0,
                        static_cast<BYTE>(std::clamp(m_currentAlpha, 0.0f, 255.0f)),
                        AC_SRC_ALPHA};
    UpdateLayeredWindow(m_hwnd, m_screenDc, nullptr, &size, m_memoryDc,
                        &source, 0, &blend, ULW_ALPHA);
}

void OcrResultWindow::renderToBoundTarget(int width, int height) {
    if (!m_brushBg) {
        const auto pal = resolveOcrThemePalette();
        m_isDarkTheme = pal.isDark;
        const auto brush = [&](D2D1_COLOR_F color,
                               Microsoft::WRL::ComPtr<ID2D1SolidColorBrush>& output) {
            return SUCCEEDED(m_renderTarget->CreateSolidColorBrush(color, &output));
        };
        if (!brush(pal.bg, m_brushBg) ||
            !brush(pal.innerHighlight, m_brushInnerHighlight) ||
            !brush(pal.text, m_brushText) ||
            !brush(pal.muted, m_brushMuted) ||
            !brush(pal.border, m_brushBorder) ||
            !brush(pal.btn, m_brushBtn) ||
            !brush(pal.btnHover, m_brushBtnHover) ||
            !brush(pal.accent, m_brushAccent) ||
            !brush(pal.accentSubtle, m_brushAccentSubtle) ||
            !brush(D2D1::ColorF(0x10B981, 0.88f), m_brushSuccess) ||
            !brush(D2D1::ColorF(0xEF4444, 0.88f), m_brushError) ||
            !brush(pal.selection, m_brushSelection)) {
            resetColorBrushes();
            m_renderTarget->BeginDraw();
            return;
        }
    }

    const float scale = m_scale;
    const float shadowInset = effectiveShadowInset();
    const float padding = effectivePadding();
    const float header = effectiveHeaderHeight();
    const float footer = effectiveFooterHeight();
    const float radius = effectiveCornerRadius();
    const float border = OcrResultStyle::BaseBorderWidth * scale;
    const float buttonHeight = OcrResultStyle::BaseButtonHeight * scale;
    const float copyWidth = OcrResultStyle::BaseButtonWidth * scale;
    const float closeWidth = OcrResultStyle::BaseCloseButtonWidth * scale;
    const float buttonGap = OcrResultStyle::BaseButtonGap * scale;
    const bool chinese = tools3000::core::isUiLanguageChinese();
    const bool hasImg = hasWorkbenchImage();
    const OcrViewMode effMode = effectiveViewMode();
    m_actionPills.clear();

    const float topCloseSz = 26.0f * scale;
    const float pillH = 26.0f * scale;
    const float pillTop = shadowInset + (std::max)(4.0f * scale, (header - shadowInset - pillH) * 0.5f);
    const float topGap = 7.0f * scale;
    const float winBtnGap = 4.0f * scale;

    m_btnTopCloseRect = D2D1::RectF(width - padding - topCloseSz, pillTop, width - padding, pillTop + topCloseSz);
    m_btnTopMaxRect = D2D1::RectF(m_btnTopCloseRect.left - winBtnGap - topCloseSz, pillTop,
                                  m_btnTopCloseRect.left - winBtnGap, pillTop + topCloseSz);
    m_btnTopMinRect = D2D1::RectF(m_btnTopMaxRect.left - winBtnGap - topCloseSz, pillTop,
                                  m_btnTopMaxRect.left - winBtnGap, pillTop + topCloseSz);
    float rightCursor = m_btnTopMinRect.left - 9.0f * scale;

    m_btnPinRect = {};
    if (hasImg && m_onPinToDesktop) {
        const float pinW = (chinese ? 76.0f : 64.0f) * scale;
        m_btnPinRect = D2D1::RectF(rightCursor - pinW, pillTop, rightCursor, pillTop + pillH);
        rightCursor = m_btnPinRect.left - topGap;
    }

    m_btnTranslateRect = {};
    if (hasImg && (m_onRequestTranslate || hasTranslation())) {
        const float trW = (chinese ? 66.0f : 78.0f) * scale;
        m_btnTranslateRect = D2D1::RectF(rightCursor - trW, pillTop, rightCursor, pillTop + pillH);
        rightCursor = m_btnTranslateRect.left - topGap;
    }

    m_btnMergeRect = {};
    if (effMode != OcrViewMode::InPlace) {
        const float mergeBtnW = (chinese ? 88.0f : 98.0f) * scale;
        m_btnMergeRect = D2D1::RectF(rightCursor - mergeBtnW, pillTop, rightCursor, pillTop + pillH);
        rightCursor = m_btnMergeRect.left - topGap;
    }

    // 左侧分段视图切换胶囊 ([原位] | [对照] | [文本]) 与 [底图/版面] 风格按钮
    for (int i = 0; i < 3; ++i) m_btnViewTabRects[i] = {};
    m_btnCanvasStyleRect = {};
    float leftCursor = padding;
    if (hasImg) {
        const float tabW = (chinese ? 46.0f : 54.0f) * scale;
        const float segPad = 2.5f * scale;
        const float segLeft = padding;
        for (int i = 0; i < 3; ++i) {
            const float x0 = segLeft + segPad + static_cast<float>(i) * tabW;
            m_btnViewTabRects[i] = D2D1::RectF(x0, pillTop + 2.0f * scale, x0 + tabW, pillTop + pillH - 2.0f * scale);
        }
        leftCursor = m_btnViewTabRects[2].right + segPad + topGap;
        if (effMode != OcrViewMode::Text && !isShowingTranslated()) {
            const float styleW = (chinese ? 54.0f : 62.0f) * scale;
            if (leftCursor + styleW + 8.0f * scale < rightCursor) {
                m_btnCanvasStyleRect = D2D1::RectF(leftCursor, pillTop, leftCursor + styleW, pillTop + pillH);
                leftCursor = m_btnCanvasStyleRect.right + topGap;
            }
        }
    }

    m_btnCloseRect = D2D1::RectF(
        width - padding - closeWidth, height - padding - buttonHeight,
        width - padding, height - padding);
    m_btnCopyRect = D2D1::RectF(
        m_btnCloseRect.left - buttonGap - copyWidth,
        m_btnCloseRect.top, m_btnCloseRect.left - buttonGap,
        m_btnCloseRect.bottom);
    m_btnCopyTableRect = {};
    if (hasDetectedTable() && !isShowingTranslated() && !m_isLoadingState) {
        const float tableW = (chinese ? 88.0f : 96.0f) * scale;
        m_btnCopyTableRect = D2D1::RectF(
            m_btnCopyRect.left - buttonGap - tableW,
            m_btnCopyRect.top,
            m_btnCopyRect.left - buttonGap,
            m_btnCopyRect.bottom);
    }

    m_renderTarget->BeginDraw();
    m_renderTarget->Clear(D2D1::ColorF(0, 0.0f));

    // 1. 分层柔和投影（最大化贴边态自动收敛为 0，释放全部工作区空间）
    const D2D1_RECT_F cardRect = D2D1::RectF(
        shadowInset, shadowInset,
        (std::max)(shadowInset + 2.0f, static_cast<float>(width) - shadowInset),
        (std::max)(shadowInset + 2.0f, static_cast<float>(height) - shadowInset));
    if (shadowInset > 0.1f) {
        detail::renderSoftCardShadow(m_renderTarget.Get(), cardRect, radius, scale, m_isDarkTheme);
    }

    // 2. 微晶玻璃卡片主体 + 内高光环 + 动态强调色细边
    const auto card = D2D1::RoundedRect(cardRect, radius, radius);
    m_renderTarget->FillRoundedRectangle(&card, m_brushBg.Get());
    if (m_brushInnerHighlight) {
        const float inOff = 1.0f * scale;
        const auto innerCard = D2D1::RoundedRect(
            D2D1::RectF(cardRect.left + inOff, cardRect.top + inOff,
                        cardRect.right - inOff, cardRect.bottom - inOff),
            (std::max)(1.0f, radius - inOff), (std::max)(1.0f, radius - inOff));
        m_renderTarget->DrawRoundedRectangle(&innerCard, m_brushInnerHighlight.Get(), 0.9f * scale);
    }
    m_renderTarget->DrawRoundedRectangle(&card, m_brushBorder.Get(), border);

    // 3. 顶栏分段切换胶囊 / 标题 / 引擎微署名 / 操作胶囊
    m_statusBadgeRect = {};
    const uint64_t nowTick = GetTickCount64();
    const bool hasTransient = !m_transientNotice.empty() && nowTick <= m_transientNoticeUntil;

    if (hasImg) {
        // 3a. 视图模式分段胶囊 ([原位] | [对照] | [文本])
        static constexpr const wchar_t* kTabZh[3] = {L"原位", L"对照", L"文本"};
        static constexpr const wchar_t* kTabEn[3] = {L"In-Place", L"Split", L"Text"};
        detail::renderSegmentedViewTabs(
            m_renderTarget.Get(), m_btnViewTabRects, chinese ? kTabZh : kTabEn,
            static_cast<int>(effMode), m_hoverViewTab, pillTop, pillH, scale, m_isDarkTheme,
            m_buttonFormat.Get(), m_brushBtn.Get(), m_brushBtnHover.Get(),
            m_brushAccent.Get(), m_brushAccentSubtle.Get(), m_brushText.Get(), m_brushMuted.Get());

        // 3b. [底图 / 版面] 原位风格切换胶囊
        if (m_btnCanvasStyleRect.right > m_btnCanvasStyleRect.left) {
            const bool isClean = (m_inPlaceStyle == OcrInPlaceStyle::CleanLayout);
            const wchar_t* sLabel = isClean ? (chinese ? L"版面" : L"Layout") : (chinese ? L"底图" : L"Image");
            detail::renderTopPillButton(
                m_renderTarget.Get(), m_btnCanvasStyleRect, scale, m_isDarkTheme, isClean, m_hoverCanvasStyle, false,
                sLabel, m_buttonFormat.Get(), m_brushBtn.Get(), m_brushBtnHover.Get(),
                m_brushAccent.Get(), m_brushAccentSubtle.Get(), m_brushText.Get(), m_brushMuted.Get());
        }

        // 3b+. [历史 (N)] 最近 20 条识别快照一键回看胶囊
        if (m_history.size() > 1 && !m_isLoadingState) {
            const std::wstring histLabel =
                std::wstring(tools3000::core::trWCstrFor(chinese, L"历史", L"History")) +
                L" (" + std::to_wstring(m_history.size()) + L")";
            const float histW = (chinese ? 64.0f : 74.0f) * scale;
            if (leftCursor + histW + 6.0f * scale < rightCursor) {
                const D2D1_RECT_F histRc = D2D1::RectF(leftCursor, pillTop, leftCursor + histW, pillTop + pillH);
                const int histIdx = static_cast<int>(m_actionPills.size());
                m_actionPills.push_back(ActionPill{WorkbenchActionId::HistoryMenu, histRc, histLabel, false});
                leftCursor = histRc.right + topGap;

                const bool hov = (m_hoverActionPill == histIdx);
                const auto histRr = D2D1::RoundedRect(histRc, pillH * 0.5f, pillH * 0.5f);
                if (m_brushBtn) {
                    m_renderTarget->FillRoundedRectangle(&histRr, hov ? m_brushBtnHover.Get() : m_brushBtn.Get());
                }
                ID2D1SolidColorBrush* hFg = hov ? m_brushText.Get() : m_brushMuted.Get();
                if (m_hintFormat && hFg) {
                    tools3000::core::DWriteTextFormatScope histScope(
                        m_hintFormat.Get(),
                        DWRITE_TEXT_ALIGNMENT_CENTER,
                        DWRITE_PARAGRAPH_ALIGNMENT_CENTER,
                        DWRITE_WORD_WRAPPING_NO_WRAP);
                    m_renderTarget->DrawTextW(histLabel.c_str(), static_cast<UINT32>(histLabel.size()),
                                              m_hintFormat.Get(), histRc, hFg, D2D1_DRAW_TEXT_OPTIONS_CLIP);
                }
            }
        }

        // 3c. 中间状态/引擎微署名（仅在剩余空间充足时渲染，紧贴文字宽度避免吞噬顶栏拖拽区）
        const float midAvail = rightCursor - leftCursor - 6.0f * scale;
        if (midAvail >= 68.0f * scale && m_hintFormat) {
            std::wstring midText;
            if (hasTransient) {
                midText = m_transientNotice;
            } else if (!m_isLoadingState && !m_statusBadge.empty()) {
                midText = L"·  " + m_statusBadge;
            }
            if (!midText.empty()) {
                const float midMaxW = (std::max)(1.0f, rightCursor - 4.0f * scale - leftCursor);
                float midDrawW = midMaxW;
                if (!hasTransient && !m_statusDetail.empty() && m_dwriteFactory) {
                    const float measuredW = tools3000::core::measureSingleLineTextWidth(
                        m_dwriteFactory.Get(), m_hintFormat.Get(), midText, midMaxW, pillH, midMaxW);
                    midDrawW = (std::min)(midMaxW, std::ceil(measuredW) + 8.0f * scale);
                }
                const D2D1_RECT_F midRc = D2D1::RectF(leftCursor, pillTop, leftCursor + midDrawW, pillTop + pillH);
                if (!hasTransient && !m_statusDetail.empty()) {
                    m_statusBadgeRect = midRc;
                    if (m_hoverStatusBadge && m_brushBtn) {
                        const auto hovPill = D2D1::RoundedRect(
                            D2D1::RectF(midRc.left - 3.0f * scale, midRc.top + 1.0f * scale,
                                        midRc.right + 2.0f * scale, midRc.bottom - 1.0f * scale),
                            5.0f * scale, 5.0f * scale);
                        m_renderTarget->FillRoundedRectangle(&hovPill, m_brushBtn.Get());
                    }
                }
                ID2D1SolidColorBrush* midFg = hasTransient
                    ? (m_isDarkTheme ? m_brushText.Get() : m_brushAccent.Get())
                    : ((m_hoverStatusBadge && m_brushText) ? m_brushText.Get() : m_brushMuted.Get());
                m_renderTarget->DrawTextW(
                    midText.c_str(), static_cast<UINT32>(midText.size()),
                    m_hintFormat.Get(), midRc, midFg, D2D1_DRAW_TEXT_OPTIONS_CLIP);
            }
        }
    } else {
        bool showingCopyNotice = false;
        std::wstring title;
        if (m_isLoadingState) {
            title = chinese ? L"正在文字识别" : L"Recognizing Text";
            if (!m_statusBadge.empty()) {
                title += L"  ·  " + m_statusBadge;
            }
        } else {
            title = chinese
                ? (L"文字识别结果 (" + std::to_wstring(m_lines.size()) + L" 行)")
                : (L"Recognized Text (" + std::to_wstring(m_lines.size()) + L" lines)");
            if (m_copiedTime && m_copySucceeded) {
                if (m_copiedWord) {
                    title += chinese ? L"  ·  已复制词块" : L"  ·  Copied word";
                    showingCopyNotice = true;
                } else if (m_copiedLineIndex >= 0) {
                    title += chinese
                        ? (L"  ·  已复制第 " + std::to_wstring(m_copiedLineIndex + 1) + L" 行")
                        : (L"  ·  Copied line " + std::to_wstring(m_copiedLineIndex + 1));
                    showingCopyNotice = true;
                } else if (m_copiedSelection) {
                    title += chinese ? L"  ·  已复制选中文字" : L"  ·  Copied selection";
                    showingCopyNotice = true;
                }
            }
        }
        const float titleRight = (std::max)(padding, rightCursor - 4.0f * scale);
        const float titleMeasuredW = tools3000::core::measureSingleLineTextWidth(
            m_dwriteFactory.Get(), m_titleFormat.Get(), title, (std::max)(40.0f, titleRight - padding), header - shadowInset, 0.0f);
        m_renderTarget->DrawTextW(
            title.c_str(), static_cast<UINT32>(title.size()), m_titleFormat.Get(),
            D2D1::RectF(padding, shadowInset, titleRight, header),
            m_brushText.Get(), D2D1_DRAW_TEXT_OPTIONS_CLIP);

        if (!m_isLoadingState && !showingCopyNotice && !m_statusBadge.empty() && m_hintFormat && m_brushMuted) {
            const float badgeLeft = padding + titleMeasuredW + 8.0f * scale;
            const float badgeMaxW = titleRight - badgeLeft;
            if (badgeMaxW >= 42.0f * scale) {
                const std::wstring badgeText = L"·  " + m_statusBadge;
                const float measuredW = tools3000::core::measureSingleLineTextWidth(
                    m_dwriteFactory.Get(), m_hintFormat.Get(), badgeText, badgeMaxW, header - shadowInset, badgeMaxW);
                const float badgeW = (std::min)(badgeMaxW, std::ceil(measuredW) + 8.0f * scale);
                const float badgeTop = shadowInset + (header - shadowInset - 22.0f * scale) * 0.5f;
                const D2D1_RECT_F badgeRc = D2D1::RectF(
                    badgeLeft, badgeTop, (std::min)(titleRight, badgeLeft + badgeW), badgeTop + 22.0f * scale);
                m_statusBadgeRect = badgeRc;
                if (m_hoverStatusBadge && m_brushBtn) {
                    const auto hovPill = D2D1::RoundedRect(
                        D2D1::RectF(badgeRc.left - 3.0f * scale, badgeRc.top, badgeRc.right + 2.0f * scale, badgeRc.bottom),
                        5.0f * scale, 5.0f * scale);
                    m_renderTarget->FillRoundedRectangle(&hovPill, m_brushBtn.Get());
                }
                ID2D1SolidColorBrush* badgeBrush = (m_hoverStatusBadge && m_brushText) ? m_brushText.Get() : m_brushMuted.Get();
                const float prevOpacity = badgeBrush->GetOpacity();
                badgeBrush->SetOpacity(m_hoverStatusBadge ? 0.96f : 0.72f);
                m_renderTarget->DrawTextW(badgeText.c_str(), static_cast<UINT32>(badgeText.size()), m_hintFormat.Get(),
                                          badgeRc, badgeBrush, D2D1_DRAW_TEXT_OPTIONS_CLIP);
                badgeBrush->SetOpacity(prevOpacity);
            }
        }
    }

    // 3d. 顶栏右侧操作胶囊：[合并段落] / [翻译] / [转为贴图] / [— □ ×]
    {
        if (m_btnMergeRect.right > m_btnMergeRect.left) {
            const bool isSingleLineMode = (m_document.defaultLineBreakMode() == OcrEngine::kLineBreakModeSingleLine);
            const wchar_t* mergeLabel = isSingleLineMode
                ? (chinese ? L"单行合并" : L"Single Line")
                : (chinese ? L"合并段落" : L"Merge Lines");
            detail::renderTopPillButton(
                m_renderTarget.Get(), m_btnMergeRect, scale, m_isDarkTheme,
                m_document.isMergeParagraphsEnabled(), m_hoverMerge, true, mergeLabel,
                m_buttonFormat.Get(), m_brushBtn.Get(), m_brushBtnHover.Get(),
                m_brushAccent.Get(), m_brushAccentSubtle.Get(), m_brushText.Get(), m_brushMuted.Get());
        }
        if (m_btnTranslateRect.right > m_btnTranslateRect.left) {
            const wchar_t* trLabel = m_translatingInFlight
                ? (chinese ? L"翻译中" : L"...")
                : (isShowingTranslated()
                    ? (chinese ? L"看原文" : L"Original")
                    : (hasTranslation() ? (chinese ? L"看译图" : L"Translated") : (chinese ? L"翻译" : L"Translate")));
            detail::renderTopPillButton(
                m_renderTarget.Get(), m_btnTranslateRect, scale, m_isDarkTheme,
                isShowingTranslated() || m_translatingInFlight, m_hoverTranslate, false, trLabel,
                m_buttonFormat.Get(), m_brushBtn.Get(), m_brushBtnHover.Get(),
                m_brushAccent.Get(), m_brushAccentSubtle.Get(), m_brushText.Get(), m_brushMuted.Get());
        }
        if (m_btnPinRect.right > m_btnPinRect.left) {
            detail::renderTopPillButton(
                m_renderTarget.Get(), m_btnPinRect, scale, m_isDarkTheme, false, m_hoverPin, false,
                chinese ? L"转为贴图" : L"Pin",
                m_buttonFormat.Get(), m_brushBtn.Get(), m_brushBtnHover.Get(),
                m_brushAccent.Get(), m_brushAccentSubtle.Get(), m_brushText.Get(), m_brushMuted.Get());
        }

        // 右上角标准原生三连控矢量按钮（最小化 — / 最大化 □ 或还原双框 / 关闭 ×）
        detail::renderWindowChromeButtons(
            m_renderTarget.Get(), m_d2dFactory.Get(), scale, m_isDarkTheme, m_isMaximized,
            m_btnTopMinRect, m_btnTopMaxRect, m_btnTopCloseRect,
            m_hoverTopMin, m_hoverTopMax, m_hoverTopClose,
            m_brushBtn.Get(), m_brushBtnHover.Get(), m_brushText.Get(), m_brushMuted.Get());
    }

    if (hasContextToolbar()) {
        renderContextToolbar(width, header, chinese);
    }

    D2D1_RECT_F canvasPane{};
    D2D1_RECT_F textPane{};
    computePaneRects(width, height, canvasPane, textPane);

    m_canvasZoomBar = {};
    if (canvasPane.right > canvasPane.left) {
        renderCanvasPane(canvasPane, chinese);
        m_canvasZoomBar = OcrResultViewMath::computeCanvasZoomBarLayout(
            canvasPane, scale, shouldShowCanvasZoomBar());
        if (m_canvasZoomBar.visible) {
            m_renderTarget->PushAxisAlignedClip(canvasPane, D2D1_ANTIALIAS_MODE_PER_PRIMITIVE);
            detail::renderCanvasZoomBar(
                m_renderTarget.Get(), m_canvasZoomBar, scale, m_isDarkTheme,
                m_canvasZoom, (std::abs(m_canvasPanX) > 0.5f || std::abs(m_canvasPanY) > 0.5f),
                m_hoverZoomBarBtn, m_monoFormat ? m_monoFormat.Get() : m_hintFormat.Get(),
                m_brushBtnHover.Get(), m_brushText.Get(), m_brushMuted.Get(), m_brushAccent.Get());
            m_renderTarget->PopAxisAlignedClip();
        }
    }

    if (!m_isLoadingState && textPane.right > textPane.left) {
        renderTextSubToolbar(textPane, chinese);
    }

    if (m_isLoadingState && !(canvasPane.right > canvasPane.left)) {
        const std::wstring stageMain = m_document.textWide().empty()
            ? (chinese ? L"正在识别..." : L"Recognizing...") : m_document.textWide();
        const uint64_t elapsedMs = (m_loadingStartTick > 0) ? (GetTickCount64() - m_loadingStartTick) : 0ULL;
        const std::wstring subHint = (elapsedMs >= 1200ULL)
            ? (chinese ? L"深度模型正在精细计算，请稍候（按 Esc 可关闭）"
                       : L"Deep model processing, please wait (Esc to close)")
            : std::wstring{};
        detail::renderLoadingCenterSpinner(
            m_renderTarget.Get(), m_d2dFactory.Get(), m_dwriteFactory.Get(),
            D2D1::RectF(padding, header, width - padding, height - footer),
            scale, m_loadingSpinAngle, stageMain, subHint,
            m_textFormat.Get(), m_hintFormat.Get(),
            m_brushBtn.Get(), m_brushAccent.Get(), m_brushText.Get(), m_brushMuted.Get());
    } else if (!m_isLoadingState && textPane.right > textPane.left && !m_lines.empty()) {
        const D2D1_RECT_F viewport = textPane;
        m_renderTarget->PushAxisAlignedClip(
            viewport, D2D1_ANTIALIAS_MODE_PER_PRIMITIVE);

        const float indexColWidth = BaseIndexColWidth * scale;
        const float rowPadX = BaseRowPadX * scale;
        const float rowPadY = BaseRowPadY * scale;
        const float rowRight = textPane.right - (m_maxScroll > 0.5f ? BaseScrollbarReserveWidth * scale : 0.0f);
        const float textOriginX = textPane.left + indexColWidth + rowPadX * 0.5f;

        const bool activeSelection = hasSelection();
        const TextPosition selStart = (m_selAnchor < m_selCaret) ? m_selAnchor : m_selCaret;
        const TextPosition selEnd = (m_selAnchor < m_selCaret) ? m_selCaret : m_selAnchor;
        const float baseBtnAlpha = m_isDarkTheme ? 0.08f : 0.055f;

        for (int i = 0; i < static_cast<int>(m_lines.size()); ++i) {
            const auto& item = m_lines[i];
            const float rowTop = textPane.top + item.topY - m_scrollY;
            const float rowBottom = rowTop + item.height;
            if (rowBottom < viewport.top || rowTop > viewport.bottom) continue;

            const D2D1_RECT_F rowRect = D2D1::RectF(textPane.left, rowTop, rowRight, rowBottom);
            const auto roundedRow = D2D1::RoundedRect(rowRect, 6.0f * scale, 6.0f * scale);
            bool linkedHighlight = false;
            if (effMode == OcrViewMode::Split) {
                const auto rowOcrIds = m_document.ocrLinesForTextRow(i);
                if (!rowOcrIds.empty()) {
                    if (m_hoverCanvasLine >= 0 &&
                        std::binary_search(rowOcrIds.begin(), rowOcrIds.end(), m_hoverCanvasLine)) {
                        linkedHighlight = true;
                    } else {
                        for (int selIdx : m_selectedCanvasLines) {
                            if (std::binary_search(rowOcrIds.begin(), rowOcrIds.end(), selIdx)) {
                                linkedHighlight = true;
                                break;
                            }
                        }
                    }
                }
            }

            if (m_copiedTime && m_copiedLineIndex == i && m_copySucceeded) {
                m_brushSuccess->SetOpacity(0.24f);
                m_renderTarget->FillRoundedRectangle(&roundedRow, m_brushSuccess.Get());
                m_brushSuccess->SetOpacity(0.88f);
            } else if (linkedHighlight && m_brushAccentSubtle) {
                m_renderTarget->FillRoundedRectangle(&roundedRow, m_brushAccentSubtle.Get());
            } else if (m_hoverLineIndex == i && !m_isSelectingText) {
                m_renderTarget->FillRoundedRectangle(&roundedRow, m_brushBtn.Get());
            } else if (i % 2 == 1) {
                m_brushBtn->SetOpacity(0.42f);
                m_renderTarget->FillRoundedRectangle(&roundedRow, m_brushBtn.Get());
                m_brushBtn->SetOpacity(1.0f);
                (void)baseBtnAlpha;
            }

            // 行号标签（点击可快捷复制本行）
            wchar_t idxBuf[16]{};
            swprintf_s(idxBuf, L"%02d", i + 1);
            m_renderTarget->DrawTextW(
                idxBuf, static_cast<UINT32>(wcslen(idxBuf)), m_hintFormat.Get(),
                D2D1::RectF(textPane.left + 6.0f * scale, rowTop,
                            textPane.left + indexColWidth, rowTop + rowPadY * 2.0f + OcrResultStyle::BaseBodyFont * scale * 1.5f),
                m_brushMuted.Get(), D2D1_DRAW_TEXT_OPTIONS_CLIP);

            const float textOriginY = rowTop + rowPadY;
            const bool hasSelOnLine = activeSelection && i >= selStart.line && i <= selEnd.line;
            const UINT32 subStart = (hasSelOnLine && i == selStart.line) ? selStart.offset : 0u;
            const UINT32 subEnd = hasSelOnLine
                ? ((i == selEnd.line) ? (std::min)(selEnd.offset, static_cast<UINT32>(item.text.size()))
                                      : static_cast<UINT32>(item.text.size()))
                : 0u;
            const bool showCopyIcon = (m_hoverLineIndex == i || m_hoverLineCopyBtn == i);
            detail::renderTextRowDecorations(
                m_renderTarget.Get(), item.layout.Get(), static_cast<UINT32>(item.text.size()),
                textOriginX, textOriginY, OcrResultStyle::BaseBodyFont * scale, scale,
                hasSelOnLine, subStart, subEnd,
                m_hasCaret && !activeSelection && m_selCaret.line == i, m_selCaret.offset,
                showCopyIcon, m_hoverLineCopyBtn == i,
                showCopyIcon ? computeLineCopyButtonRect(i, width) : D2D1_RECT_F{},
                m_brushSelection.Get(), m_brushText.Get(), m_brushMuted.Get(),
                m_brushAccent.Get(), m_brushBg.Get(), m_brushBtnHover.Get());
        }

        // 右侧独立滚动条轨道与滑块
        D2D1_RECT_F trackRect{};
        D2D1_RECT_F thumbRect{};
        if (computeScrollbarMetrics(width, height, trackRect, thumbRect)) {
            const float thumbRadius = (thumbRect.right - thumbRect.left) * 0.5f;
            const auto thumbRounded = D2D1::RoundedRect(thumbRect, thumbRadius, thumbRadius);
            if (m_hoverScrollbar || m_draggingScrollbar) {
                m_brushText->SetOpacity(0.45f);
                m_renderTarget->FillRoundedRectangle(&thumbRounded, m_brushText.Get());
                m_brushText->SetOpacity(1.0f);
            } else {
                m_renderTarget->FillRoundedRectangle(&thumbRounded, m_brushBtnHover.Get());
            }
        }

        m_renderTarget->PopAxisAlignedClip();
    }

    const float buttonRadius = 7.0f * scale;
    const bool hasSel = hasSelection() ||
                        ((effMode == OcrViewMode::InPlace ||
                          (effMode == OcrViewMode::Split && !isShowingTranslated())) &&
                         (hasCanvasCharSelection() || !m_selectedCanvasLines.empty()));
    const bool showingTransForCopy =
        (effMode == OcrViewMode::InPlace) ? isShowingTranslated() : isTextPaneShowingTranslated();
    ID2D1SolidColorBrush* copyBrush = m_hoverCopy ? m_brushBtnHover.Get() : m_brushAccentSubtle.Get();
    std::wstring copyLabel = hasSel
        ? (chinese ? L"复制选区" : L"Copy Selected")
        : (showingTransForCopy
            ? (chinese ? L"复制译文" : L"Copy Trans.")
            : (chinese ? L"复制全文" : L"Copy All"));
    bool isCopyFeedback = false;
    if (m_copiedTime && m_copiedLineIndex < 0 && !m_copiedWord) {
        isCopyFeedback = true;
        if (m_copySucceeded) {
            copyBrush = m_brushSuccess.Get();
            copyLabel = m_copiedSelection
                ? (chinese ? L"已复制选区" : L"Copied")
                : (chinese ? L"已复制" : L"Copied");
        } else {
            copyBrush = m_brushError.Get();
            copyLabel = chinese ? L"复制失败" : L"Copy Failed";
        }
    }
    float hintAnchorLeft = m_btnCopyRect.left;
    if (m_btnCopyTableRect.right > m_btnCopyTableRect.left) {
        const auto tableBtn = D2D1::RoundedRect(m_btnCopyTableRect, buttonRadius, buttonRadius);
        m_renderTarget->FillRoundedRectangle(
            &tableBtn, m_hoverCopyTable ? m_brushBtnHover.Get() : m_brushBtn.Get());
        const wchar_t* tblLabel = chinese ? L"复制表格" : L"Copy Table";
        m_renderTarget->DrawTextW(
            tblLabel, static_cast<UINT32>(wcslen(tblLabel)),
            m_buttonFormat.Get(), m_btnCopyTableRect, m_brushText.Get(),
            D2D1_DRAW_TEXT_OPTIONS_CLIP);
        hintAnchorLeft = m_btnCopyTableRect.left;

        // 表格 Markdown 复制与 CSV 导出按钮（紧邻「复制表格」左侧，空间不足自动安全收敛）
        auto emitFooterTableAction = [&](WorkbenchActionId aid, const wchar_t* lbl, float w) {
            if (hintAnchorLeft - buttonGap - w <= padding + 4.0f * scale) return;
            const D2D1_RECT_F rc = D2D1::RectF(hintAnchorLeft - buttonGap - w, m_btnCopyRect.top,
                                               hintAnchorLeft - buttonGap, m_btnCopyRect.bottom);
            const int idx = static_cast<int>(m_actionPills.size());
            m_actionPills.push_back(ActionPill{aid, rc, lbl, false});
            const auto rr = D2D1::RoundedRect(rc, buttonRadius, buttonRadius);
            m_renderTarget->FillRoundedRectangle(&rr, m_hoverActionPill == idx ? m_brushBtnHover.Get() : m_brushBtn.Get());
            m_renderTarget->DrawTextW(lbl, static_cast<UINT32>(wcslen(lbl)), m_buttonFormat.Get(), rc, m_brushText.Get(), D2D1_DRAW_TEXT_OPTIONS_CLIP);
            hintAnchorLeft = rc.left;
        };
        emitFooterTableAction(WorkbenchActionId::CopyTableMd,
                              tools3000::core::trWCstrFor(chinese, L"MD 表格", L"MD Table"),
                              (chinese ? 72.0f : 76.0f) * scale);
        emitFooterTableAction(WorkbenchActionId::ExportTableCsv,
                              tools3000::core::trWCstrFor(chinese, L"导出 CSV", L"Export CSV"),
                              (chinese ? 74.0f : 82.0f) * scale);
    }
    const auto copyButton = D2D1::RoundedRect(
        m_btnCopyRect, buttonRadius, buttonRadius);
    const auto closeButton = D2D1::RoundedRect(
        m_btnCloseRect, buttonRadius, buttonRadius);
    m_renderTarget->FillRoundedRectangle(&copyButton, copyBrush);
    if (!isCopyFeedback && m_brushAccent) {
        m_brushAccent->SetOpacity(m_hoverCopy ? 0.85f : 0.48f);
        m_renderTarget->DrawRoundedRectangle(&copyButton, m_brushAccent.Get(), 1.0f * scale);
        m_brushAccent->SetOpacity(1.0f);
    }
    m_renderTarget->FillRoundedRectangle(
        &closeButton, m_hoverClose ? m_brushBtnHover.Get() : m_brushBtn.Get());

    Microsoft::WRL::ComPtr<ID2D1SolidColorBrush> whiteTextBrush;
    if (isCopyFeedback) {
        m_renderTarget->CreateSolidColorBrush(D2D1::ColorF(1.0f, 1.0f, 1.0f, 1.0f), &whiteTextBrush);
    }
    m_renderTarget->DrawTextW(
        copyLabel.c_str(), static_cast<UINT32>(copyLabel.size()),
        m_buttonFormat.Get(), m_btnCopyRect,
        (isCopyFeedback && whiteTextBrush) ? whiteTextBrush.Get() : m_brushText.Get(),
        D2D1_DRAW_TEXT_OPTIONS_CLIP);
    const std::wstring closeLabel = chinese ? L"关闭" : L"Close";
    m_renderTarget->DrawTextW(
        closeLabel.c_str(), static_cast<UINT32>(closeLabel.size()),
        m_buttonFormat.Get(), m_btnCloseRect, m_brushText.Get(),
        D2D1_DRAW_TEXT_OPTIONS_CLIP);

    const float hintRight = (std::max)(padding + 10.0f, hintAnchorLeft - buttonGap);
    renderDeepOcrGuide(padding, height - padding - buttonHeight, hintRight, buttonHeight, chinese);
    float hintLeft = padding;
    if (m_btnDeepGuideRect.right > m_btnDeepGuideRect.left) {
        const float guideRight = (m_btnDeepGuideDismissRect.right > m_btnDeepGuideDismissRect.left)
            ? m_btnDeepGuideDismissRect.right
            : m_btnDeepGuideRect.right;
        hintLeft = guideRight + 10.0f * scale;
    }
    const float hintAvailW = hintRight - hintLeft;
    if (hintAvailW >= 90.0f * scale) {
        const wchar_t* fullHint = footerHintText(chinese, false);
        const wchar_t* compactHint = footerHintText(chinese, true);
        if (effMode == OcrViewMode::InPlace) {
            fullHint = chinese
                ? (hasTranslation() ? L"框选/双击复制 · 滚轮缩放 · Tab 切译图 · Esc" : L"点击/框选/双击复制 · 滚轮缩放 · Esc")
                : (hasTranslation() ? L"Drag/Dbl-click copy · Wheel zoom · Tab · Esc" : L"Click/Drag/Dbl-click copy · Wheel zoom · Esc");
            compactHint = chinese
                ? (hasTranslation() ? L"框选复制 · Tab 切译图" : L"点击/框选复制 · 滚轮缩放")
                : (hasTranslation() ? L"Drag copy · Tab toggle" : L"Click/Drag copy · Zoom");
        }
        const float fullW = tools3000::core::measureSingleLineTextWidth(
            m_dwriteFactory.Get(), m_hintFormat.Get(), fullHint, 4000.0f, buttonHeight, 0.0f);
        const wchar_t* hint = (fullW > hintAvailW) ? compactHint : fullHint;
        m_renderTarget->DrawTextW(
            hint, static_cast<UINT32>(wcslen(hint)), m_hintFormat.Get(),
            D2D1::RectF(hintLeft, height - padding - buttonHeight, hintRight, height - padding),
            m_brushMuted.Get(), D2D1_DRAW_TEXT_OPTIONS_CLIP);
    }

    // 悬停动作胶囊 / 顶栏三连控 / 画布缩放控制条 / 引擎微署名轻浮提示气泡
    const D2D1_RECT_F tipBounds = D2D1::RectF(
        cardRect.left + padding, cardRect.top + shadowInset,
        cardRect.right - padding, cardRect.bottom - padding);
    auto showCompactTooltip = [&](const D2D1_RECT_F& anchor, const std::wstring& text, bool preferAbove) {
        tools3000::core::FloatingTooltipLayoutSpec spec{};
        spec.anchorRect = anchor;
        spec.boundsRect = tipBounds;
        spec.padX = 8.0f * scale;
        spec.padY = 4.0f * scale;
        spec.minWidth = 48.0f * scale;
        spec.maxWidth = 240.0f * scale;
        spec.minHeight = 22.0f * scale;
        spec.maxHeight = 44.0f * scale;
        spec.anchorGapY = 4.0f * scale;
        spec.preferredTopY = preferAbove ? (anchor.top - 26.0f * scale) : (anchor.bottom + 4.0f * scale);
        spec.widthSlack = 2.0f * scale;
        detail::renderFloatingTooltipBubble(
            m_renderTarget.Get(), m_dwriteFactory.Get(), m_hintFormat.Get(), text, spec,
            6.0f * scale, 0.9f * scale,
            m_brushBg.Get(), m_brushBtn.Get(), m_brushBorder.Get(), m_brushText.Get());
    };
    if (m_hoverActionPill >= 0 && m_hoverActionPill < static_cast<int>(m_actionPills.size()) &&
        !m_actionPills[static_cast<size_t>(m_hoverActionPill)].tooltip.empty()) {
        const auto& hovPill = m_actionPills[static_cast<size_t>(m_hoverActionPill)];
        showCompactTooltip(hovPill.rect, hovPill.tooltip, false);
    } else if (m_hoverTopMin) {
        showCompactTooltip(m_btnTopMinRect, tools3000::core::trWCstrFor(chinese, L"最小化", L"Minimize"), false);
    } else if (m_hoverTopMax) {
        showCompactTooltip(m_btnTopMaxRect,
            m_isMaximized ? tools3000::core::trWCstrFor(chinese, L"还原", L"Restore")
                          : tools3000::core::trWCstrFor(chinese, L"最大化", L"Maximize"), false);
    } else if (m_hoverTopClose) {
        showCompactTooltip(m_btnTopCloseRect, tools3000::core::trWCstrFor(chinese, L"关闭", L"Close"), false);
    } else if (m_hoverZoomBarBtn != OcrZoomBarButton::None && m_canvasZoomBar.visible) {
        const wchar_t* zTip = nullptr;
        if (m_hoverZoomBarBtn == OcrZoomBarButton::ZoomOut) zTip = tools3000::core::trWCstrFor(chinese, L"缩小", L"Zoom Out");
        else if (m_hoverZoomBarBtn == OcrZoomBarButton::Reset) zTip = tools3000::core::trWCstrFor(chinese, L"重置缩放 (100%)", L"Reset Zoom (100%)");
        else if (m_hoverZoomBarBtn == OcrZoomBarButton::ZoomIn) zTip = tools3000::core::trWCstrFor(chinese, L"放大", L"Zoom In");
        else if (m_hoverZoomBarBtn == OcrZoomBarButton::Fit) zTip = tools3000::core::trWCstrFor(chinese, L"适配窗口", L"Fit to Window");
        if (zTip) {
            const D2D1_RECT_F bRc = m_canvasZoomBar.rectFor(m_hoverZoomBarBtn);
            const D2D1_RECT_F anchor = D2D1::RectF(bRc.left, m_canvasZoomBar.barRect.top - 2.0f * scale,
                                                   bRc.right, m_canvasZoomBar.barRect.bottom);
            showCompactTooltip(anchor, zTip, true);
        }
    }
    if (m_hoverStatusBadge && !m_isLoadingState && !m_statusDetail.empty()) {
        tools3000::core::FloatingTooltipLayoutSpec spec{};
        spec.anchorRect = m_statusBadgeRect;
        spec.boundsRect = tipBounds;
        spec.padX = 9.0f * scale;
        spec.padY = 6.0f * scale;
        spec.minWidth = 120.0f * scale;
        spec.maxWidth = (std::max)(140.0f * scale, (cardRect.right - cardRect.left) - 2.0f * padding);
        spec.minHeight = 26.0f * scale;
        spec.maxHeight = 88.0f * scale;
        spec.anchorGapY = 4.0f * scale;
        spec.preferredTopY = header + 2.0f * scale;
        spec.widthSlack = 2.0f * scale;
        detail::renderFloatingTooltipBubble(
            m_renderTarget.Get(), m_dwriteFactory.Get(), m_hintFormat.Get(), m_statusDetail, spec,
            7.0f * scale, 1.0f * scale,
            m_brushBg.Get(), m_brushBtn.Get(), m_brushBorder.Get(), m_brushText.Get());
    }
}

LRESULT CALLBACK OcrResultWindow::wndProc(
    HWND hwnd, UINT message, WPARAM wParam, LPARAM lParam) {
    return tools3000::core::invokeWndProcNoThrow(
        "OcrResultWindow::wndProc", hwnd, message, wParam, lParam,
        [&]() -> LRESULT {
            OcrResultWindow* self = reinterpret_cast<OcrResultWindow*>(
                GetWindowLongPtrW(hwnd, GWLP_USERDATA));
    if (message == WM_NCCREATE) {
        const auto* create = reinterpret_cast<CREATESTRUCTW*>(lParam);
        self = static_cast<OcrResultWindow*>(create->lpCreateParams);
        SetWindowLongPtrW(hwnd, GWLP_USERDATA, reinterpret_cast<LONG_PTR>(self));
    }
    if (!self) return DefWindowProcW(hwnd, message, wParam, lParam);

    if (message == WM_SYSCOMMAND) {
        const WPARAM cmd = wParam & 0xFFF0;
        if (cmd == SC_KEYMENU || cmd == SC_CONTEXTHELP) return 0;
        if (cmd == SC_MAXIMIZE) { self->setMaximized(true); return 0; }
        if (cmd == SC_RESTORE && !IsIconic(hwnd) && self->m_isMaximized) { self->setMaximized(false); return 0; }
    } else if (message == WM_HELP) {
        return 0;
    }

    switch (message) {
        case WM_NCCALCSIZE:
            return 0;
        case WM_NCACTIVATE:
            if (!IsIconic(hwnd)) return TRUE;
            return DefWindowProcW(hwnd, message, wParam, lParam);
        case WM_GETMINMAXINFO: {
            auto* mmi = reinterpret_cast<MINMAXINFO*>(lParam);
            if (mmi) {
                const float safeScale = (self->m_scale > 0.0f) ? self->m_scale : 1.0f;
                mmi->ptMinTrackSize.x = tools3000::core::dpi::scaleMetric(OcrResultStyle::BaseMinWidth, safeScale);
                mmi->ptMinTrackSize.y = tools3000::core::dpi::scaleMetric(OcrResultStyle::BaseMinHeight, safeScale);
            }
            return 0;
        }
        case WM_NCHITTEST: {
            POINT point{GET_X_LPARAM(lParam), GET_Y_LPARAM(lParam)};
            ScreenToClient(hwnd, &point);

            // 交互按钮与顶栏微署名悬停区最高优先级放行，绝不被窗口边缘缩放热区或标题栏拖拽拦截
            bool overTab = false;
            for (int i = 0; i < 3; ++i) {
                if (self->m_btnViewTabRects[i].right > self->m_btnViewTabRects[i].left &&
                    contains(self->m_btnViewTabRects[i], point)) {
                    overTab = true;
                    break;
                }
            }
            if (overTab ||
                self->hitTestActionPill(point) >= 0 ||
                self->m_canvasZoomBar.containsBar(point) ||
                (self->m_findInputRect.right > self->m_findInputRect.left && contains(self->m_findInputRect, point)) ||
                (self->m_replaceInputRect.right > self->m_replaceInputRect.left && contains(self->m_replaceInputRect, point)) ||
                (self->m_inlineEditBoxRect.right > self->m_inlineEditBoxRect.left && contains(self->m_inlineEditBoxRect, point)) ||
                (self->m_btnTopMinRect.right > self->m_btnTopMinRect.left && contains(self->m_btnTopMinRect, point)) ||
                (self->m_btnTopMaxRect.right > self->m_btnTopMaxRect.left && contains(self->m_btnTopMaxRect, point)) ||
                contains(self->m_btnTopCloseRect, point) ||
                (self->m_btnMergeRect.right > self->m_btnMergeRect.left && contains(self->m_btnMergeRect, point)) ||
                (self->m_btnPinRect.right > self->m_btnPinRect.left && contains(self->m_btnPinRect, point)) ||
                (self->m_btnTranslateRect.right > self->m_btnTranslateRect.left && contains(self->m_btnTranslateRect, point)) ||
                (self->m_btnCanvasStyleRect.right > self->m_btnCanvasStyleRect.left && contains(self->m_btnCanvasStyleRect, point)) ||
                (self->m_btnCopyTableRect.right > self->m_btnCopyTableRect.left && contains(self->m_btnCopyTableRect, point)) ||
                (self->m_btnDeepGuideRect.right > self->m_btnDeepGuideRect.left && contains(self->m_btnDeepGuideRect, point)) ||
                (self->m_btnDeepGuideDismissRect.right > self->m_btnDeepGuideDismissRect.left && contains(self->m_btnDeepGuideDismissRect, point)) ||
                contains(self->m_btnCopyRect, point) ||
                contains(self->m_btnCloseRect, point) ||
                (!self->m_isLoadingState && !self->m_statusDetail.empty() &&
                 self->m_statusBadgeRect.right > self->m_statusBadgeRect.left &&
                 contains(self->m_statusBadgeRect, point))) {
                return HTCLIENT;
            }

            if (!self->m_isMaximized) {
                RECT client{};
                GetClientRect(hwnd, &client);
                const int cw = client.right - client.left;
                const int ch = client.bottom - client.top;
                const int grip = (std::max)(10, static_cast<int>(std::lround((BaseShadowInset + 6.0f) * self->m_scale)));
                const bool onLeft = (point.x < grip), onRight = (point.x >= cw - grip);
                const bool onTop = (point.y < grip), onBottom = (point.y >= ch - grip);
                if (onTop && onLeft) return HTTOPLEFT;
                if (onTop && onRight) return HTTOPRIGHT;
                if (onBottom && onLeft) return HTBOTTOMLEFT;
                if (onBottom && onRight) return HTBOTTOMRIGHT;
                if (onLeft) return HTLEFT;
                if (onRight) return HTRIGHT;
                if (onTop) return HTTOP;
                if (onBottom) return HTBOTTOM;
            }

            const float dragBottom = self->effectiveHeaderHeight();
            return point.y < dragBottom ? HTCAPTION : HTCLIENT;
        }
        case WM_CLOSE: {
            self->hide();
            return 0;
        }
        case WM_SYSKEYDOWN: {
            if (wParam == VK_F4) {
                self->hide();
                return 0;
            }
            if (wParam == VK_RETURN && (lParam & 0x40000000) == 0) {
                self->toggleMaximizeRestore();
                return 0;
            }
            return DefWindowProcW(hwnd, message, wParam, lParam);
        }
        case WM_SYSCHAR: {
            if (wParam == VK_RETURN) return 0;
            return DefWindowProcW(hwnd, message, wParam, lParam);
        }
        case WM_NCLBUTTONDOWN: {
            if (wParam == HTCAPTION && self->m_isMaximized) {
                self->m_draggingWindow = true;
                self->m_dragPendingUnmaximize = true;
                GetCursorPos(&self->m_dragStartScreenPt);
                GetWindowRect(hwnd, &self->m_dragMaximizedRect);
                self->m_windowStartPos = {self->m_dragMaximizedRect.left, self->m_dragMaximizedRect.top};
                SetCapture(hwnd);
                return 0;
            }
            return DefWindowProcW(hwnd, message, wParam, lParam);
        }
        case WM_NCLBUTTONDBLCLK: {
            if (wParam == HTCAPTION) {
                if ((GetKeyState(VK_CONTROL) & 0x8000) != 0) self->resetSavedWindowSizeToAdaptive();
                else self->toggleMaximizeRestore();
                return 0;
            }
            return DefWindowProcW(hwnd, message, wParam, lParam);
        }
        case WM_NCMBUTTONDBLCLK: {
            if (wParam == HTCAPTION) {
                self->resetSavedWindowSizeToAdaptive();
                return 0;
            }
            return DefWindowProcW(hwnd, message, wParam, lParam);
        }
        case WM_ENTERSIZEMOVE: {
            RECT wr{};
            if (GetWindowRect(hwnd, &wr)) {
                self->m_moveStartX = static_cast<int>(wr.left);
                self->m_moveStartY = static_cast<int>(wr.top);
                self->m_resizeStartW = static_cast<int>(wr.right - wr.left);
                self->m_resizeStartH = static_cast<int>(wr.bottom - wr.top);
            }
            return 0;
        }
        case WM_EXITSIZEMOVE: {
            self->persistWindowGeometryDelta(
                self->m_moveStartX,
                self->m_moveStartY,
                self->m_resizeStartW,
                self->m_resizeStartH);
            return 0;
        }
        case WM_SIZE: {
            if (!self->m_updatingPlacement && wParam != SIZE_MINIMIZED) {
                self->clampCurrentCanvasPan();
                self->rebuildTextLayout();
                if (IsWindowVisible(hwnd)) {
                    self->render();
                }
            }
            return 0;
        }
        case WM_SETCURSOR: {
            if (LOWORD(lParam) == HTCLIENT) {
                return TRUE;
            }
            return DefWindowProcW(hwnd, message, wParam, lParam);
        }
        case WM_DROPFILES: {
            HDROP hDrop = reinterpret_cast<HDROP>(wParam);
            if (hDrop) {
                const UINT fileCount = DragQueryFileW(hDrop, 0xFFFFFFFF, nullptr, 0);
                std::wstring firstSupported;
                for (UINT i = 0; i < fileCount; ++i) {
                    const UINT len = DragQueryFileW(hDrop, i, nullptr, 0);
                    if (len == 0) continue;
                    std::wstring path(len, L'\0');
                    if (DragQueryFileW(hDrop, i, path.data(), len + 1) > 0) {
                        if (OcrResultWindow::isSupportedDroppedImagePath(path)) {
                            firstSupported = std::move(path);
                            break;
                        }
                    }
                }
                DragFinish(hDrop);
                if (!firstSupported.empty()) {
                    self->handleDroppedImageFile(firstSupported);
                }
            }
            return 0;
        }
        case WM_LBUTTONDBLCLK: {
            SetFocus(hwnd);
            const POINT point{GET_X_LPARAM(lParam), GET_Y_LPARAM(lParam)};
            if (self->m_canvasZoomBar.containsBar(point)) {
                const OcrZoomBarButton zBtn = self->m_canvasZoomBar.hitTest(point);
                if (zBtn != OcrZoomBarButton::None) self->executeCanvasZoomBarButton(zBtn);
                return 0;
            }
            RECT client{};
            GetClientRect(hwnd, &client);
            const int clientW = client.right - client.left;
            const int clientH = client.bottom - client.top;
            D2D1_RECT_F canvasPane{};
            D2D1_RECT_F textPane{};
            self->computePaneRects(clientW, clientH, canvasPane, textPane);
            if (canvasPane.right > canvasPane.left && !self->m_isLoadingState && !self->m_roiSelectMode &&
                point.x >= canvasPane.left && point.x <= canvasPane.right &&
                point.y >= canvasPane.top && point.y <= canvasPane.bottom) {
                if (self->m_showingTranslated && !self->m_peekingOriginal) {
                    const int blkIdx = self->hitTestTranslatedBlock(point, canvasPane);
                    if (blkIdx >= 0) {
                        self->beginEditTranslatedBlock(static_cast<size_t>(blkIdx));
                        return 0;
                    }
                } else {
                    const int hitLine = self->hitTestCanvasOcrLine(point, canvasPane);
                    if (hitLine >= 0 && hitLine < static_cast<int>(self->m_ocrLines.size())) {
                        const std::string word = self->selectAndCopyCanvasWordAt(point);
                        if (word.empty()) {
                            self->selectInPlaceLine(hitLine, false);
                            const std::string& lineText = self->m_ocrLines[hitLine].text;
                            if (!lineText.empty()) {
                                self->m_copySucceeded = tools3000::core::WinUtils::copyToClipboard(lineText);
                                self->m_copiedLineIndex = hitLine;
                                self->m_copiedSelection = false;
                                self->m_copiedWord = false;
                                self->m_copiedTime = GetTickCount64();
                                const bool zh = tools3000::core::isUiLanguageChinese();
                                self->setTransientNotice(
                                    tools3000::core::trWCstrFor(zh, L"已复制该行", L"Line copied"),
                                    CopyStateDurationMs);
                            }
                        }
                        return 0;
                    }
                }
                // 双击原图空白区：在 100% 与 200% 间以光标为中心快速切换
                const float targetZoom = OcrResultViewMath::computeDoubleClickZoomTarget(self->m_canvasZoom);
                if (std::abs(targetZoom - OcrResultViewMath::kDefaultCanvasZoom) < 0.01f) self->resetCanvasView();
                else self->setCanvasZoomAndPan(targetZoom, &point);
                return 0;
            }
            if (textPane.right > textPane.left &&
                point.x >= textPane.left + BaseIndexColWidth * self->m_scale &&
                point.x <= textPane.right &&
                point.y >= textPane.top && point.y <= textPane.bottom &&
                !self->m_lines.empty()) {
                const TextPosition hitPos = self->hitTestTextPosition(point);
                self->selectAndCopyWordAt(hitPos);
                return 0;
            }
            // 双击顶栏空白标题区：切换最大化/还原（按住 Ctrl 双击恢复自适应尺寸并居中）
            const float headerH = self->effectiveHeaderHeight();
            if (point.y >= 0 && static_cast<float>(point.y) < headerH &&
                self->hitTestActionPill(point) < 0 &&
                !contains(self->m_btnViewTabRects[0], point) &&
                !contains(self->m_btnViewTabRects[1], point) &&
                !contains(self->m_btnViewTabRects[2], point) &&
                !contains(self->m_btnCanvasStyleRect, point) &&
                !contains(self->m_btnTranslateRect, point) &&
                !contains(self->m_btnPinRect, point) &&
                !contains(self->m_btnMergeRect, point) &&
                !contains(self->m_btnTopMinRect, point) &&
                !contains(self->m_btnTopMaxRect, point) &&
                !contains(self->m_btnTopCloseRect, point) &&
                !contains(self->m_statusBadgeRect, point)) {
                if ((GetKeyState(VK_CONTROL) & 0x8000) != 0) self->resetSavedWindowSizeToAdaptive();
                else self->toggleMaximizeRestore();
                return 0;
            }
            return 0;
        }
        case WM_MBUTTONDOWN: {
            // 中键拖拽平移放大原图；轻击中键一键复位缩放与平移
            if (self->hasWorkbenchImage() && self->effectiveViewMode() != OcrViewMode::Text && !self->m_isLoadingState) {
                const POINT point{GET_X_LPARAM(lParam), GET_Y_LPARAM(lParam)};
                if (self->m_canvasZoom > OcrResultViewMath::kPanEnableZoomEpsilon) {
                    self->m_isPanningCanvas = true;
                    self->m_panningWithMiddleBtn = true;
                    self->m_panDragMoved = false;
                    self->m_panStartPt = point;
                    self->m_panStartX = self->m_canvasPanX;
                    self->m_panStartY = self->m_canvasPanY;
                    SetCapture(hwnd);
                    SetCursor(LoadCursorW(nullptr, IDC_SIZEALL));
                } else {
                    self->resetCanvasView();
                }
            }
            return 0;
        }
        case WM_MBUTTONUP: {
            if (self->m_isPanningCanvas && self->m_panningWithMiddleBtn) {
                const bool moved = self->m_panDragMoved;
                self->clearPressedInteractionState();
                if (GetCapture() == hwnd) ReleaseCapture();
                if (!moved) self->resetCanvasView();
                else self->updateHover({GET_X_LPARAM(lParam), GET_Y_LPARAM(lParam)});
            }
            return 0;
        }
        case WM_LBUTTONDOWN: {
            SetFocus(hwnd);
            const POINT point{GET_X_LPARAM(lParam), GET_Y_LPARAM(lParam)};
            RECT client{};
            GetClientRect(hwnd, &client);
            const int clientW = client.right - client.left;
            const int clientH = client.bottom - client.top;

            // 0. 顶栏 / 上下文条 / 文本工具条统一动作胶囊、查找输入槽与内联编辑框优先命中
            if (self->m_editingTranslatedBlockIdx >= 0) {
                if (self->m_inlineEditBoxRect.right > self->m_inlineEditBoxRect.left &&
                    contains(self->m_inlineEditBoxRect, point)) {
                    self->m_inlineEditSelectAll = false;
                    self->render();
                    return 0;
                }
                self->commitEditTranslatedBlock();
            }
            if (self->m_findReplaceVisible) {
                if (self->m_findInputRect.right > self->m_findInputRect.left &&
                    contains(self->m_findInputRect, point)) {
                    self->m_findFocusField = 0;
                    self->m_hasCaret = false;
                    self->syncImeState(false);
                    self->render();
                    return 0;
                }
                if (self->m_replaceInputRect.right > self->m_replaceInputRect.left &&
                    contains(self->m_replaceInputRect, point)) {
                    self->m_findFocusField = 1;
                    self->m_hasCaret = false;
                    self->syncImeState(false);
                    self->render();
                    return 0;
                }
            }
            const int hitPill = self->hitTestActionPill(point);
            if (hitPill >= 0) {
                if (self->m_actionPills[static_cast<size_t>(hitPill)].enabled) {
                    self->m_pressedActionPill = hitPill;
                    SetCapture(hwnd);
                }
                return 0;
            }

            for (int i = 0; i < 3; ++i) {
                if (self->m_btnViewTabRects[i].right > self->m_btnViewTabRects[i].left &&
                    contains(self->m_btnViewTabRects[i], point)) {
                    self->m_pressedViewTab = i;
                    SetCapture(hwnd);
                    return 0;
                }
            }
            if (self->m_btnCanvasStyleRect.right > self->m_btnCanvasStyleRect.left &&
                contains(self->m_btnCanvasStyleRect, point)) {
                self->m_pressedCanvasStyleBtn = true;
                SetCapture(hwnd);
                return 0;
            }
            if (self->m_btnTranslateRect.right > self->m_btnTranslateRect.left &&
                contains(self->m_btnTranslateRect, point)) {
                self->m_pressedTranslateBtn = true;
                SetCapture(hwnd);
                return 0;
            }
            if (self->m_btnPinRect.right > self->m_btnPinRect.left &&
                contains(self->m_btnPinRect, point)) {
                self->m_pressedPinBtn = true;
                SetCapture(hwnd);
                return 0;
            }
            if (self->m_btnTopMinRect.right > self->m_btnTopMinRect.left &&
                contains(self->m_btnTopMinRect, point)) {
                self->m_pressedTopMinBtn = true; SetCapture(hwnd); return 0;
            }
            if (self->m_btnTopMaxRect.right > self->m_btnTopMaxRect.left &&
                contains(self->m_btnTopMaxRect, point)) {
                self->m_pressedTopMaxBtn = true; SetCapture(hwnd); return 0;
            }
            if (contains(self->m_btnTopCloseRect, point)) {
                self->m_pressedTopCloseBtn = true; SetCapture(hwnd); return 0;
            }
            if (self->m_btnMergeRect.right > self->m_btnMergeRect.left &&
                contains(self->m_btnMergeRect, point)) {
                self->m_pressedMergeBtn = true;
                SetCapture(hwnd);
                return 0;
            }

            // 1. 优先命中右侧滚动条轨道/滑块
            D2D1_RECT_F trackRect{};
            D2D1_RECT_F thumbRect{};
            if (self->computeScrollbarMetrics(clientW, clientH, trackRect, thumbRect) &&
                contains(trackRect, point)) {
                self->m_draggingScrollbar = true;
                SetCapture(hwnd);
                const float vpH = trackRect.bottom - trackRect.top;
                const float thumbH = thumbRect.bottom - thumbRect.top;
                if (point.y >= thumbRect.top && point.y <= thumbRect.bottom) {
                    self->m_scrollbarDragOffset = static_cast<float>(point.y) - thumbRect.top;
                } else {
                    self->m_scrollbarDragOffset = thumbH * 0.5f;
                    const float ratio = std::clamp(
                        (static_cast<float>(point.y) - trackRect.top - self->m_scrollbarDragOffset) /
                            (std::max)(1.0f, vpH - thumbH),
                        0.0f, 1.0f);
                    self->m_scrollY = ratio * self->m_maxScroll;
                }
                self->render();
                return 0;
            }

            // 2. 底部升级胶囊 / 复制表格 / 复制 / 关闭按钮
            if (self->m_btnDeepGuideDismissRect.right > self->m_btnDeepGuideDismissRect.left &&
                contains(self->m_btnDeepGuideDismissRect, point)) {
                self->m_pressedDeepGuideDismiss = true;
                SetCapture(hwnd);
                return 0;
            }
            if (self->m_btnDeepGuideRect.right > self->m_btnDeepGuideRect.left &&
                contains(self->m_btnDeepGuideRect, point)) {
                self->m_pressedDeepGuide = true;
                SetCapture(hwnd);
                return 0;
            }
            if (self->m_btnCopyTableRect.right > self->m_btnCopyTableRect.left &&
                contains(self->m_btnCopyTableRect, point)) {
                self->m_pressedCopyTableBtn = true;
                SetCapture(hwnd);
                return 0;
            }
            if (contains(self->m_btnCopyRect, point)) {
                self->m_pressedCopyBtn = true;
                SetCapture(hwnd);
                return 0;
            }
            if (contains(self->m_btnCloseRect, point)) {
                self->m_pressedCloseBtn = true;
                SetCapture(hwnd);
                return 0;
            }

            D2D1_RECT_F canvasPane{};
            D2D1_RECT_F textPane{};
            self->computePaneRects(clientW, clientH, canvasPane, textPane);

            // 2.5 原位画布交互：悬浮缩放条 / ROI 框选 / Space+左键或空白处拖拽平移 / 二维码 / 字符划选 / 框选多行
            if (canvasPane.right > canvasPane.left && !self->m_isLoadingState &&
                point.x >= canvasPane.left && point.x <= canvasPane.right &&
                point.y >= canvasPane.top && point.y <= canvasPane.bottom) {
                if (self->m_canvasZoomBar.containsBar(point)) {
                    const OcrZoomBarButton zBtn = self->m_canvasZoomBar.hitTest(point);
                    if (zBtn != OcrZoomBarButton::None) {
                        self->m_pressedZoomBarBtn = zBtn;
                        SetCapture(hwnd);
                    }
                    return 0;
                }
                if (self->m_roiSelectMode) {
                    self->m_isDrawingRoi = true;
                    self->m_roiStartPt = point;
                    self->m_roiCurPt = point;
                    SetCapture(hwnd);
                    self->render();
                    return 0;
                }
                auto beginCanvasPan = [&]() {
                    self->m_isPanningCanvas = true;
                    self->m_panningWithMiddleBtn = false;
                    self->m_panDragMoved = false;
                    self->m_panStartPt = point;
                    self->m_panStartX = self->m_canvasPanX;
                    self->m_panStartY = self->m_canvasPanY;
                    SetCapture(hwnd);
                    SetCursor(LoadCursorW(nullptr, IDC_SIZEALL));
                };
                const bool zoomedForPan = (self->m_canvasZoom > OcrResultViewMath::kPanEnableZoomEpsilon);
                const bool spacePan = self->m_spacePanKeyHeld ||
                                      ((GetKeyState(VK_SPACE) & 0x8000) != 0 && !self->isTextInputActive());
                if (zoomedForPan && (spacePan || (self->m_showingTranslated && !self->m_peekingOriginal))) {
                    beginCanvasPan();
                    return 0;
                }
                const int qrIdx = self->hitTestCanvasQrCode(point, canvasPane);
                if (qrIdx >= 0) {
                    self->copyQrCode(qrIdx);
                    return 0;
                }
                if (!self->m_showingTranslated || self->m_peekingOriginal) {
                    const int hitLine = self->hitTestCanvasOcrLine(point, canvasPane);
                    if (hitLine >= 0) {
                        const CanvasCharPos pos = self->hitTestCanvasCharPosition(point, canvasPane);
                        self->m_canvasSelAnchor = pos;
                        self->m_canvasSelCaret = pos;
                        self->m_isCanvasCharSelecting = true;
                        self->m_canvasDragMoved = false;
                        self->m_canvasMouseDownLine = hitLine;
                        self->m_canvasMouseDownCtrl = (wParam & MK_CONTROL) != 0;
                        self->m_marqueeStartPt = point;
                        self->m_marqueeCurPt = point;
                        SetCapture(hwnd);
                        self->render();
                        return 0;
                    }
                    self->clearCanvasCharSelection();
                    self->m_selectedCanvasLines.clear();
                    if (zoomedForPan) {
                        beginCanvasPan();
                        self->render();
                        return 0;
                    }
                    self->m_isMarqueeSelecting = true;
                    self->m_marqueeStartPt = point;
                    self->m_marqueeCurPt = point;
                    SetCapture(hwnd);
                    self->render();
                    return 0;
                }
            }

            // 3. 文本窗格：行右侧单行复制小图标按钮或左侧行号快捷复制
            const float header = self->effectiveHeaderHeight();
            if (textPane.right > textPane.left &&
                point.x >= textPane.left && point.x <= textPane.right &&
                point.y >= textPane.top && point.y <= textPane.bottom &&
                !self->m_lines.empty()) {
                const float relY = static_cast<float>(point.y) - textPane.top + self->m_scrollY;
                for (int i = 0; i < static_cast<int>(self->m_lines.size()); ++i) {
                    if (relY >= self->m_lines[i].topY &&
                        relY <= self->m_lines[i].topY + self->m_lines[i].height) {
                        if (contains(self->computeLineCopyButtonRect(i, clientW), point) ||
                            point.x < textPane.left + BaseIndexColWidth * self->m_scale) {
                            self->m_pressedLineCopyBtn = i;
                            SetCapture(hwnd);
                            return 0;
                        }
                        break;
                    }
                }

                // 4. 文本正文区：定位微调编辑光标或进入字符级拖选
                self->m_mouseDownPt = point;
                self->m_hadSelectionOnMouseDown = self->hasSelection();
                const TextPosition hitPos = self->hitTestTextPosition(point);
                if ((wParam & MK_SHIFT) != 0 && self->m_selAnchor.isValid()) {
                    self->m_selCaret = hitPos;
                } else {
                    self->m_selAnchor = hitPos;
                    self->m_selCaret = hitPos;
                }
                self->m_hasCaret = true;
                self->m_isSelectingText = true;
                self->syncImeState(false);
                SetCapture(hwnd);
                SetCursor(LoadCursorW(nullptr, IDC_IBEAM));
                self->render();
                return 0;
            }

            if (self->hasSelection() || self->m_hasCaret) {
                self->clearSelection();
                self->render();
            }
            if (point.y >= 0 && point.y < header) {
                self->m_draggingWindow = true;
                self->m_dragPendingUnmaximize = self->m_isMaximized;
                GetCursorPos(&self->m_dragStartScreenPt);
                RECT wr{};
                GetWindowRect(hwnd, &wr);
                self->m_dragMaximizedRect = wr;
                self->m_windowStartPos = {wr.left, wr.top};
                SetCapture(hwnd);
                SetCursor(LoadCursorW(nullptr, IDC_SIZEALL));
            }
            return 0;
        }
        case WM_MOUSEMOVE: {
            if (!self->m_trackingMouse) {
                TRACKMOUSEEVENT tracking{sizeof(tracking), TME_LEAVE, hwnd, 0};
                self->m_trackingMouse = TrackMouseEvent(&tracking) != FALSE;
            }
            const POINT point{GET_X_LPARAM(lParam), GET_Y_LPARAM(lParam)};

            if (self->m_draggingWindow) {
                POINT curScreen{};
                GetCursorPos(&curScreen);
                if (self->m_dragPendingUnmaximize) {
                    if (std::abs(curScreen.x - self->m_dragStartScreenPt.x) < OcrResultViewMath::kMinDragUnmaximizeDistPx &&
                        std::abs(curScreen.y - self->m_dragStartScreenPt.y) < OcrResultViewMath::kMinDragUnmaximizeDistPx) {
                        return 0;
                    }
                    HMONITOR mon = MonitorFromPoint(curScreen, MONITOR_DEFAULTTONEAREST);
                    MONITORINFO mi{sizeof(mi)};
                    const RECT workArea = (mon && GetMonitorInfoW(mon, &mi)) ? mi.rcWork : tools3000::core::dpi::workArea(mon);
                    const float s = (self->m_scale > 0.25f) ? self->m_scale : 1.0f;
                    const RECT restored = OcrResultViewMath::computeDragRestoreWindowRect(
                        curScreen, self->m_dragMaximizedRect, self->m_restoreRect, workArea,
                        tools3000::core::dpi::scaleMetric(OcrResultStyle::BaseMinWidth, s),
                        tools3000::core::dpi::scaleMetric(OcrResultStyle::BaseMinHeight, s),
                        tools3000::core::dpi::scaleMetric(OcrResultStyle::BaseWidth, s),
                        tools3000::core::dpi::scaleMetric(OcrResultStyle::BaseHeight, s),
                        self->effectiveHeaderHeight());
                    self->m_isMaximized = false;
                    self->m_dragPendingUnmaximize = false;
                    self->m_windowStartPos = {restored.left, restored.top};
                    self->m_dragStartScreenPt = curScreen;
                    {
                        tools3000::core::ScopedFlagGuard placementGuard(self->m_updatingPlacement);
                        SetWindowPos(hwnd, HWND_TOPMOST, restored.left, restored.top,
                                     restored.right - restored.left, restored.bottom - restored.top,
                                     SWP_NOACTIVATE | SWP_NOOWNERZORDER);
                    }
                    self->clampCurrentCanvasPan();
                    self->rebuildTextLayout();
                    self->render();
                } else {
                    SetWindowPos(
                        hwnd, nullptr,
                        self->m_windowStartPos.x + (curScreen.x - self->m_dragStartScreenPt.x),
                        self->m_windowStartPos.y + (curScreen.y - self->m_dragStartScreenPt.y),
                        0, 0, SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE);
                }
                SetCursor(LoadCursorW(nullptr, IDC_SIZEALL));
                return 0;
            }

            if (self->m_isPanningCanvas) {
                const int dx = point.x - self->m_panStartPt.x;
                const int dy = point.y - self->m_panStartPt.y;
                if (std::abs(dx) >= 3 || std::abs(dy) >= 3) self->m_panDragMoved = true;
                self->m_canvasPanX = self->m_panStartX + static_cast<float>(dx);
                self->m_canvasPanY = self->m_panStartY + static_cast<float>(dy);
                self->clampCurrentCanvasPan();
                SetCursor(LoadCursorW(nullptr, IDC_SIZEALL));
                self->render();
                return 0;
            }

            if (self->m_draggingScrollbar) {
                RECT client{};
                GetClientRect(hwnd, &client);
                D2D1_RECT_F trackRect{};
                D2D1_RECT_F thumbRect{};
                if (self->computeScrollbarMetrics(
                        client.right - client.left, client.bottom - client.top,
                        trackRect, thumbRect)) {
                    const float vpH = trackRect.bottom - trackRect.top;
                    const float thumbH = thumbRect.bottom - thumbRect.top;
                    const float ratio = std::clamp(
                        (static_cast<float>(point.y) - trackRect.top - self->m_scrollbarDragOffset) /
                            (std::max)(1.0f, vpH - thumbH),
                        0.0f, 1.0f);
                    self->m_scrollY = ratio * self->m_maxScroll;
                    self->render();
                }
                return 0;
            }

            if (self->m_isDrawingRoi) {
                self->m_roiCurPt = point;
                SetCursor(LoadCursorW(nullptr, IDC_CROSS));
                self->render();
                return 0;
            }

            if (self->m_isCanvasCharSelecting) {
                self->m_marqueeCurPt = point;
                const int dx = std::abs(point.x - self->m_marqueeStartPt.x);
                const int dy = std::abs(point.y - self->m_marqueeStartPt.y);
                if (dx >= 4 || dy >= 4) {
                    self->m_canvasDragMoved = true;
                    self->m_selectedCanvasLines.clear();
                    RECT client{};
                    GetClientRect(hwnd, &client);
                    D2D1_RECT_F canvasPane{}, textPane{};
                    self->computePaneRects(client.right - client.left, client.bottom - client.top, canvasPane, textPane);
                    self->m_canvasSelCaret = self->hitTestCanvasCharPosition(point, canvasPane);
                    SetCursor(LoadCursorW(nullptr, IDC_IBEAM));
                    self->render();
                }
                return 0;
            }

            if (self->m_isMarqueeSelecting) {
                self->m_marqueeCurPt = point;
                const int dx = std::abs(point.x - self->m_marqueeStartPt.x);
                const int dy = std::abs(point.y - self->m_marqueeStartPt.y);
                if (dx >= 4 || dy >= 4) {
                    RECT client{};
                    GetClientRect(hwnd, &client);
                    D2D1_RECT_F canvasPane{}, textPane{};
                    self->computePaneRects(client.right - client.left, client.bottom - client.top, canvasPane, textPane);
                    self->updateMarqueeCanvasSelection(canvasPane);
                }
                self->render();
                return 0;
            }

            if (self->m_isSelectingText) {
                RECT client{};
                GetClientRect(hwnd, &client);
                const float header = self->effectiveHeaderHeight();
                const float footer = self->effectiveFooterHeight();
                const float vpBottom = static_cast<float>(client.bottom - client.top) - footer;
                if (self->m_maxScroll > 0.5f) {
                    if (point.y < header) {
                        self->m_scrollY = std::clamp(
                            self->m_scrollY - (header - point.y) * 0.35f, 0.0f, self->m_maxScroll);
                    } else if (point.y > vpBottom) {
                        self->m_scrollY = std::clamp(
                            self->m_scrollY + (point.y - vpBottom) * 0.35f, 0.0f, self->m_maxScroll);
                    }
                }
                self->m_selCaret = self->hitTestTextPosition(point);
                SetCursor(LoadCursorW(nullptr, IDC_IBEAM));
                self->render();
                return 0;
            }

            self->updateHover(point);
            return 0;
        }
        case WM_MOUSELEAVE:
            self->m_trackingMouse = false;
            self->m_hoverTopMin = self->m_hoverTopMax = self->m_hoverTopClose = false;
            self->m_hoverZoomBarBtn = OcrZoomBarButton::None;
            self->m_hoverMerge = self->m_hoverPin = self->m_hoverTranslate = false;
            self->m_hoverCanvasStyle = self->m_hoverCopyTable = self->m_hoverCopy = self->m_hoverClose = false;
            self->m_hoverDeepGuide = self->m_hoverDeepGuideDismiss = self->m_hoverStatusBadge = self->m_hoverScrollbar = false;
            self->m_hoverViewTab = self->m_hoverActionPill = self->m_hoverLineCopyBtn = self->m_hoverLineIndex = -1;
            self->m_hoverCanvasLine = self->m_hoverTranslatedBlock = self->m_hoverCanvasQr = -1;
            self->render();
            return 0;
        case WM_LBUTTONUP: {
            // 关键：ReleaseCapture() 会同步派发 WM_CAPTURECHANGED 清空全部按压态，
            // 因此必须在释放捕获之前先行快照按压状态，否则按钮点击 100% 被吞噬失效！
            const bool wasDraggingWindow = self->m_draggingWindow;
            const bool wasPendingUnmax = self->m_dragPendingUnmaximize;
            const bool wasPanningCanvas = self->m_isPanningCanvas && !self->m_panningWithMiddleBtn;
            const bool wasDraggingScrollbar = self->m_draggingScrollbar;
            const bool wasDrawingRoi = self->m_isDrawingRoi;
            const bool wasCanvasCharSelecting = self->m_isCanvasCharSelecting;
            const bool wasCanvasDragMoved = self->m_canvasDragMoved;
            const int downCanvasLine = self->m_canvasMouseDownLine;
            const bool downCanvasCtrl = self->m_canvasMouseDownCtrl;
            const bool wasMarquee = self->m_isMarqueeSelecting;
            const int wasPressedActionPill = self->m_pressedActionPill;
            const int wasPressedViewTab = self->m_pressedViewTab;
            const bool wasPressedCanvasStyle = self->m_pressedCanvasStyleBtn;
            const bool wasPressedTranslate = self->m_pressedTranslateBtn;
            const bool wasPressedPin = self->m_pressedPinBtn;
            const bool wasPressedCopyTable = self->m_pressedCopyTableBtn;
            const bool wasPressedTopMin = self->m_pressedTopMinBtn;
            const bool wasPressedTopMax = self->m_pressedTopMaxBtn;
            const bool wasPressedTopClose = self->m_pressedTopCloseBtn;
            const OcrZoomBarButton wasPressedZoomBarBtn = self->m_pressedZoomBarBtn;
            const bool wasPressedMerge = self->m_pressedMergeBtn;
            const bool wasPressedCopy = self->m_pressedCopyBtn;
            const bool wasPressedClose = self->m_pressedCloseBtn;
            const bool wasPressedDeepGuide = self->m_pressedDeepGuide;
            const bool wasPressedDeepGuideDismiss = self->m_pressedDeepGuideDismiss;
            const int wasPressedLineCopy = self->m_pressedLineCopyBtn;
            const bool wasSelectingText = self->m_isSelectingText;

            self->clearPressedInteractionState();

            if (GetCapture() == hwnd) ReleaseCapture();
            const POINT point{GET_X_LPARAM(lParam), GET_Y_LPARAM(lParam)};
            const float clickSlop = 8.0f * self->m_scale;

            if (wasDraggingWindow) {
                if (!wasPendingUnmax && !self->m_isMaximized) {
                    RECT wr{};
                    if (GetWindowRect(hwnd, &wr)) {
                        self->persistWindowGeometryDelta(
                            static_cast<int>(self->m_windowStartPos.x),
                            static_cast<int>(self->m_windowStartPos.y),
                            static_cast<int>(wr.right - wr.left),
                            static_cast<int>(wr.bottom - wr.top));
                    }
                }
                self->updateHover(point);
                return 0;
            }
            if (wasPanningCanvas) {
                self->updateHover(point);
                self->render();
                return 0;
            }

            if (wasDraggingScrollbar) {
                self->updateHover(point);
                self->render();
                return 0;
            }

            if (wasDrawingRoi) {
                RECT client{};
                GetClientRect(hwnd, &client);
                D2D1_RECT_F canvasPane{}, textPane{};
                self->computePaneRects(client.right - client.left, client.bottom - client.top, canvasPane, textPane);
                D2D1_RECT_F imgRect{};
                float imgScale = 1.0f;
                if (self->computeImageDestRect(canvasPane, imgRect, imgScale)) {
                    const D2D1_RECT_F roiCanvas = D2D1::RectF(
                        static_cast<float>((std::min)(self->m_roiStartPt.x, point.x)),
                        static_cast<float>((std::min)(self->m_roiStartPt.y, point.y)),
                        static_cast<float>((std::max)(self->m_roiStartPt.x, point.x)),
                        static_cast<float>((std::max)(self->m_roiStartPt.y, point.y)));
                    const cv::Rect imgRoi = self->mapCanvasRectToImage(roiCanvas, imgRect, imgScale);
                    if (imgRoi.width >= 6 && imgRoi.height >= 6) {
                        self->triggerRoiReRecognize(imgRoi);
                    } else {
                        self->render();
                    }
                }
                return 0;
            }

            if (wasCanvasCharSelecting) {
                if (!wasCanvasDragMoved && downCanvasLine >= 0) {
                    self->selectInPlaceLine(downCanvasLine, downCanvasCtrl);
                } else {
                    self->render();
                }
                self->updateHover(point);
                return 0;
            }

            if (wasMarquee) {
                self->updateHover(point);
                self->render();
                return 0;
            }

            if (wasPressedActionPill >= 0 &&
                wasPressedActionPill < static_cast<int>(self->m_actionPills.size())) {
                const auto pill = self->m_actionPills[static_cast<size_t>(wasPressedActionPill)];
                if (pill.enabled && containsExpanded(pill.rect, point, clickSlop)) {
                    self->executeActionPill(pill.id, pill.rect);
                }
                return 0;
            }

            if (wasPressedViewTab >= 0 && wasPressedViewTab < 3) {
                if (containsExpanded(self->m_btnViewTabRects[wasPressedViewTab], point, clickSlop)) {
                    self->setViewMode(static_cast<OcrViewMode>(wasPressedViewTab), true);
                }
                return 0;
            }
            if (wasPressedCanvasStyle) {
                if (containsExpanded(self->m_btnCanvasStyleRect, point, clickSlop)) {
                    self->setInPlaceStyle(
                        self->m_inPlaceStyle == OcrInPlaceStyle::Overlay
                            ? OcrInPlaceStyle::CleanLayout
                            : OcrInPlaceStyle::Overlay,
                        true);
                }
                return 0;
            }
            if (wasPressedTranslate) {
                if (containsExpanded(self->m_btnTranslateRect, point, clickSlop)) {
                    self->triggerInWindowTranslate();
                }
                return 0;
            }
            if (wasPressedPin) {
                if (containsExpanded(self->m_btnPinRect, point, clickSlop)) {
                    self->triggerPinToDesktop();
                }
                return 0;
            }
            if (wasPressedCopyTable) {
                if (containsExpanded(self->m_btnCopyTableRect, point, clickSlop)) {
                    self->copyTableIfAvailable();
                }
                return 0;
            }
            if (wasPressedZoomBarBtn != OcrZoomBarButton::None) {
                if (containsExpanded(self->m_canvasZoomBar.rectFor(wasPressedZoomBarBtn), point, clickSlop)) {
                    self->executeCanvasZoomBarButton(wasPressedZoomBarBtn);
                }
                return 0;
            }
            if (wasPressedTopMin) {
                if (containsExpanded(self->m_btnTopMinRect, point, clickSlop)) self->minimizeWindow();
                return 0;
            }
            if (wasPressedTopMax) {
                if (containsExpanded(self->m_btnTopMaxRect, point, clickSlop)) self->toggleMaximizeRestore();
                return 0;
            }
            if (wasPressedTopClose) {
                if (containsExpanded(self->m_btnTopCloseRect, point, clickSlop)) {
                    self->hide();
                }
                return 0;
            }
            if (wasPressedMerge) {
                if (containsExpanded(self->m_btnMergeRect, point, clickSlop)) {
                    self->setMergeParagraphs(!self->isMergeParagraphsEnabled());
                }
                return 0;
            }
            if (wasPressedCopy) {
                if (containsExpanded(self->m_btnCopyRect, point, clickSlop)) self->copySelectionOrAll();
                return 0;
            }
            if (wasPressedClose) {
                if (containsExpanded(self->m_btnCloseRect, point, clickSlop)) self->hide();
                return 0;
            }
            if (wasPressedDeepGuideDismiss) {
                if (containsExpanded(self->m_btnDeepGuideDismissRect, point, clickSlop)) {
                    self->dismissDeepOcrGuide();
                }
                return 0;
            }
            if (wasPressedDeepGuide) {
                if (containsExpanded(self->m_btnDeepGuideRect, point, clickSlop)) {
                    self->triggerDeepOcrUpgrade();
                }
                return 0;
            }
            if (wasPressedLineCopy >= 0) {
                RECT client{};
                GetClientRect(hwnd, &client);
                D2D1_RECT_F canvasPane{}, textPane{};
                self->computePaneRects(client.right - client.left, client.bottom - client.top, canvasPane, textPane);
                if (contains(self->computeLineCopyButtonRect(wasPressedLineCopy, client.right - client.left), point) ||
                    point.x < textPane.left + BaseIndexColWidth * self->m_scale) {
                    self->copyLine(wasPressedLineCopy);
                }
                return 0;
            }

            if (wasSelectingText) {
                self->m_selCaret = self->hitTestTextPosition(point);
                self->m_hasCaret = true;
                self->syncImeState(false);
                self->render();
                return 0;
            }
            return 0;
        }
        case WM_CAPTURECHANGED:
            self->clearPressedInteractionState();
            return 0;
        case WM_MOUSEWHEEL: {
            const int delta = GET_WHEEL_DELTA_WPARAM(wParam);
            POINT pt{GET_X_LPARAM(lParam), GET_Y_LPARAM(lParam)};
            ScreenToClient(hwnd, &pt);
            RECT client{};
            GetClientRect(hwnd, &client);
            D2D1_RECT_F canvasPane{}, textPane{};
            self->computePaneRects(client.right - client.left, client.bottom - client.top, canvasPane, textPane);
            if (canvasPane.right > canvasPane.left &&
                pt.x >= canvasPane.left && pt.x <= canvasPane.right &&
                pt.y >= canvasPane.top && pt.y <= canvasPane.bottom) {
                self->setCanvasZoomAndPan(OcrResultViewMath::stepWheelZoom(self->m_canvasZoom, delta), &pt);
                return 0;
            }
            const float amount = OcrResultStyle::BaseLineScroll * self->m_scale;
            self->m_scrollY = std::clamp(
                self->m_scrollY - (static_cast<float>(delta) / WHEEL_DELTA) * amount,
                0.0f, self->m_maxScroll);
            self->render();
            return 0;
        }
        case WM_ACTIVATE: {
            if (LOWORD(wParam) != WA_INACTIVE) {
                self->syncImeState(true);
            }
            return DefWindowProcW(hwnd, message, wParam, lParam);
        }
        case WM_SETFOCUS: {
            self->syncImeState(true);
            return 0;
        }
        case WM_IME_SETCONTEXT:
        case WM_IME_STARTCOMPOSITION:
        case WM_IME_COMPOSITION:
        case WM_IME_ENDCOMPOSITION:
        case WM_IME_CHAR: {
            const bool allowText = self->isTextInputActive();
            LRESULT imeResult = 0;
            if (tools3000::core::WindowImeGuard::filterNonTextImeMessage(
                    hwnd, message, wParam, lParam, allowText, imeResult)) {
                return imeResult;
            }
            return DefWindowProcW(hwnd, message, wParam, lParam);
        }
        case WM_CHAR: {
            const wchar_t ch = static_cast<wchar_t>(wParam);
            const bool ctrl = (GetKeyState(VK_CONTROL) & 0x8000) != 0;
            if (self->handleInlineOrFindChar(ch, ctrl)) {
                return 0;
            }
            if (!ctrl && ch >= 0x20 && ch != 0x7F && (self->m_hasCaret || self->hasSelection())) {
                self->insertTextAtCaret(std::wstring(1, ch));
                return 0;
            }
            return 0;
        }
        case WM_KEYDOWN: {
            const bool allowText = self->isTextInputActive();
            self->syncImeState(false);
            wParam = tools3000::core::WindowImeGuard::resolveShortcutVirtualKey(
                hwnd, wParam, lParam, allowText);
            const bool control = (GetKeyState(VK_CONTROL) & 0x8000) != 0;
            const bool shift = (GetKeyState(VK_SHIFT) & 0x8000) != 0;
            if (self->handleInlineOrFindKeyDown(wParam, control)) {
                return 0;
            }
            if (wParam == VK_F11) {
                self->toggleMaximizeRestore();
                return 0;
            }
            if (!control && (GetKeyState(VK_MENU) & 0x8000) != 0 && wParam == VK_RETURN) {
                self->toggleMaximizeRestore();
                return 0;
            }
            if (wParam == VK_ESCAPE) {
                if (self->m_roiSelectMode) {
                    self->setRoiSelectMode(false);
                } else if (self->hasCanvasCharSelection()) {
                    self->clearCanvasCharSelection();
                    self->render();
                } else if (!self->m_selectedCanvasLines.empty()) {
                    self->m_selectedCanvasLines.clear();
                    self->render();
                } else if (self->hasSelection()) {
                    self->clearSelection();
                    self->render();
                } else if (self->m_findReplaceVisible) {
                    self->toggleFindReplaceBar(false);
                } else {
                    self->hide();
                }
            } else if (wParam == VK_SPACE && !control && !self->isTextInputActive()) {
                if (self->m_showingTranslated && self->m_translation.valid() && (lParam & 0x40000000) == 0) {
                    self->setPeekOriginal(true);
                }
                if (self->hasWorkbenchImage() && self->effectiveViewMode() != OcrViewMode::Text) {
                    self->m_spacePanKeyHeld = true;
                }
            } else if (control && !allowText && self->hasWorkbenchImage() &&
                       self->effectiveViewMode() != OcrViewMode::Text &&
                       (wParam == VK_OEM_PLUS || wParam == VK_ADD)) {
                self->setCanvasZoomAndPan(OcrResultViewMath::stepZoomIn(self->m_canvasZoom), nullptr);
            } else if (control && !allowText && self->hasWorkbenchImage() &&
                       self->effectiveViewMode() != OcrViewMode::Text &&
                       (wParam == VK_OEM_MINUS || wParam == VK_SUBTRACT)) {
                self->setCanvasZoomAndPan(OcrResultViewMath::stepZoomOut(self->m_canvasZoom), nullptr);
            } else if (control && !allowText && self->hasWorkbenchImage() &&
                       self->effectiveViewMode() != OcrViewMode::Text &&
                       (wParam == '0' || wParam == VK_NUMPAD0)) {
                self->resetCanvasView();
            } else if (wParam == VK_TAB && self->hasTranslation()) {
                self->toggleShowTranslated();
            } else if (control && (wParam == 'F' || wParam == 'H')) {
                self->toggleFindReplaceBar(true);
            } else if (control && wParam == 'W') {
                self->hide();
            } else if (control && wParam == 'C') {
                self->copySelectionOrAll();
            } else if (control && wParam == 'X') {
                if (self->hasSelection()) {
                    self->copySelectionOrAll();
                    self->deleteBackwardAtCaret();
                }
            } else if (control && wParam == 'V') {
                const std::wstring clip = readClipboardWideText(hwnd);
                if (!clip.empty()) {
                    self->insertTextAtCaret(clip);
                }
            } else if (control && wParam == 'Z') {
                if (shift) {
                    self->redoEdit();
                } else {
                    self->undoEdit();
                }
            } else if (control && wParam == 'Y') {
                self->redoEdit();
            } else if (control && wParam == 'M') {
                self->setMergeParagraphs(!self->isMergeParagraphsEnabled());
            } else if (control && wParam == 'A') {
                if (self->effectiveViewMode() == OcrViewMode::InPlace && !self->m_ocrLines.empty()) {
                    self->clearCanvasCharSelection();
                    self->m_selectedCanvasLines.clear();
                    for (int i = 0; i < static_cast<int>(self->m_ocrLines.size()); ++i) {
                        self->m_selectedCanvasLines.push_back(i);
                    }
                    self->render();
                } else {
                    self->selectAll();
                }
            } else if (!control && wParam == VK_BACK && (self->m_hasCaret || self->hasSelection())) {
                self->deleteBackwardAtCaret();
            } else if (!control && wParam == VK_DELETE && (self->m_hasCaret || self->hasSelection())) {
                self->deleteForwardAtCaret();
            } else if (!control && wParam == VK_RETURN && (self->m_hasCaret || self->hasSelection())) {
                self->insertTextAtCaret(L"\n");
            } else if (!control && (wParam == VK_UP || wParam == VK_DOWN) &&
                       (self->m_hasCaret || self->hasSelection()) && !self->m_lines.empty()) {
                self->moveCaretVertical(wParam == VK_UP ? -1 : 1, shift);
            } else if (!control && (wParam == VK_HOME || wParam == VK_END) &&
                       (self->m_hasCaret || self->hasSelection()) && !self->m_lines.empty()) {
                self->moveCaretLineEdge(wParam == VK_END, shift);
            } else if (!control && (wParam == VK_LEFT || wParam == VK_RIGHT) &&
                       self->m_selCaret.isValid() && !self->m_lines.empty()) {
                TextPosition nextPos = self->m_selCaret;
                nextPos.line = std::clamp(nextPos.line, 0, static_cast<int>(self->m_lines.size()) - 1);
                nextPos.offset = (std::min)(nextPos.offset, static_cast<UINT32>(self->m_lines[nextPos.line].text.size()));
                if (wParam == VK_LEFT) {
                    if (!shift && self->hasSelection()) {
                        nextPos = (self->m_selAnchor < self->m_selCaret) ? self->m_selAnchor : self->m_selCaret;
                    } else if (nextPos.offset > 0) {
                        --nextPos.offset;
                    } else if (nextPos.line > 0) {
                        --nextPos.line;
                        nextPos.offset = static_cast<UINT32>(self->m_lines[nextPos.line].text.size());
                    }
                } else {
                    if (!shift && self->hasSelection()) {
                        nextPos = (self->m_selAnchor < self->m_selCaret) ? self->m_selCaret : self->m_selAnchor;
                    } else if (nextPos.offset < self->m_lines[nextPos.line].text.size()) {
                        ++nextPos.offset;
                    } else if (nextPos.line + 1 < static_cast<int>(self->m_lines.size())) {
                        ++nextPos.line;
                        nextPos.offset = 0;
                    }
                }
                self->m_selCaret = nextPos;
                if (!shift) self->m_selAnchor = nextPos;
                self->m_hasCaret = true;
                self->syncImeState(false);
                self->scrollTextLineIntoView(nextPos.line);
                self->render();
            } else {
                const float viewport = (std::max)(
                    1.0f, static_cast<float>(self->m_surfaceHeight) -
                              (self->effectiveHeaderHeight() + self->effectiveFooterHeight()));
                const float lineStep = OcrResultStyle::BaseLineScroll * self->m_scale;
                float next = self->m_scrollY;
                if (wParam == VK_UP) next -= lineStep;
                else if (wParam == VK_DOWN) next += lineStep;
                else if (wParam == VK_PRIOR) next -= viewport * 0.9f;
                else if (wParam == VK_NEXT) next += viewport * 0.9f;
                else if (wParam == VK_HOME) next = 0.0f;
                else if (wParam == VK_END) next = self->m_maxScroll;
                else return 0;
                self->m_scrollY = std::clamp(next, 0.0f, self->m_maxScroll);
                self->render();
            }
            return 0;
        }
        case WM_KEYUP:
            if (wParam == VK_SPACE) {
                self->m_spacePanKeyHeld = false;
                if (self->m_peekingOriginal) self->setPeekOriginal(false);
            }
            return 0;
        case WM_KILLFOCUS:
            self->m_spacePanKeyHeld = false;
            if (self->m_peekingOriginal) self->setPeekOriginal(false);
            return 0;
        case WM_SETTINGCHANGE:
        case WM_THEMECHANGED:
            self->reloadTheme();
            return 0;
        case WM_TIMER:
            if (wParam == FadeTimerId) {
                const float elapsed = static_cast<float>(
                    GetTickCount64() - self->m_showTime);
                const float progress = std::clamp(
                    elapsed / static_cast<float>(FadeDurationMs), 0.0f, 1.0f);
                self->m_currentAlpha = 255.0f *
                    (1.0f - std::pow(1.0f - progress, 3.0f));
                self->render();
                if (progress >= 1.0f) KillTimer(hwnd, FadeTimerId);
            } else if (wParam == CopyStateTimerId) {
                KillTimer(hwnd, CopyStateTimerId);
                self->m_copiedTime = 0;
                if (GetTickCount64() >= self->m_transientNoticeUntil) {
                    self->m_transientNotice.clear();
                }
                self->render();
            } else if (wParam == LoadingAnimTimerId) {
                if ((self->m_isLoadingState || self->m_translatingInFlight ||
                     self->m_vlmInFlight || self->m_roiRecognizeInFlight) &&
                    IsWindowVisible(hwnd)) {
                    self->m_loadingSpinAngle += 0.24f;
                    if (self->m_loadingSpinAngle > 6.2831853f) {
                        self->m_loadingSpinAngle -= 6.2831853f;
                    }
                    self->render();
                } else {
                    KillTimer(hwnd, LoadingAnimTimerId);
                }
            } else if (wParam == DeepOcrPollTimerId) {
                self->pollDeepOcrDownload();
            }
            return 0;
        case WM_DPICHANGED: {
            // 跨不同缩放率显示器拖拽时严格遵循系统 lParam 建议矩形，绝不重调 updatePlacement() 飞回屏幕中央
            const unsigned newDpi = HIWORD(wParam);
            HMONITOR mon = MonitorFromWindow(hwnd, MONITOR_DEFAULTTONEAREST);
            const float newScale = tools3000::core::WinUtils::getUiScaleForDpi(newDpi, mon);
            const bool scaleChanged = std::abs(self->m_scale - newScale) > 0.001f;
            self->m_scale = newScale;
            if (scaleChanged) self->createTextResources(newScale);
            if (self->m_isMaximized) {
                MONITORINFO mi{sizeof(mi)};
                const RECT workArea = (mon && GetMonitorInfoW(mon, &mi)) ? mi.rcWork : tools3000::core::dpi::workArea(mon);
                const RECT maxRc = OcrResultViewMath::computeMaximizedWorkAreaRect(
                    workArea,
                    tools3000::core::dpi::scaleMetric(OcrResultStyle::BaseMinWidth, newScale),
                    tools3000::core::dpi::scaleMetric(OcrResultStyle::BaseMinHeight, newScale));
                tools3000::core::ScopedFlagGuard placementGuard(self->m_updatingPlacement);
                SetWindowPos(hwnd, nullptr, maxRc.left, maxRc.top,
                             maxRc.right - maxRc.left, maxRc.bottom - maxRc.top,
                             SWP_NOZORDER | SWP_NOACTIVATE | SWP_NOOWNERZORDER);
            } else if (const auto* suggested = reinterpret_cast<const RECT*>(lParam)) {
                tools3000::core::ScopedFlagGuard placementGuard(self->m_updatingPlacement);
                SetWindowPos(
                    hwnd, nullptr,
                    suggested->left, suggested->top,
                    (std::max)(1L, suggested->right - suggested->left),
                    (std::max)(1L, suggested->bottom - suggested->top),
                    SWP_NOZORDER | SWP_NOACTIVATE | SWP_NOOWNERZORDER);
            }
            self->clampCurrentCanvasPan();
            self->rebuildTextLayout();
            if (IsWindowVisible(hwnd)) self->render();
            return 0;
        }
        case WM_DISPLAYCHANGE:
            if (!self->m_updatingPlacement && IsWindowVisible(hwnd)) {
                self->updatePlacement();
                self->render();
            }
            return 0;
        case WM_DESTROY:
            self->m_imeGuard.reset();
            KillTimer(hwnd, FadeTimerId);
            KillTimer(hwnd, CopyStateTimerId);
            KillTimer(hwnd, LoadingAnimTimerId);
            KillTimer(hwnd, DeepOcrPollTimerId);
            self->releaseSurface();
            if (self->m_hwnd == hwnd) self->m_hwnd = nullptr;
            return 0;
        default:
            return DefWindowProcW(hwnd, message, wParam, lParam);
    }
        });
}

}  // namespace tools3000::ocr

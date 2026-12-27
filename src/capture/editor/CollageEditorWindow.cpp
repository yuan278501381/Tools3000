// ─────────────────────────────────────────────────────────────────────────────
// CollageEditorWindow.cpp — 原生 Direct2D 拼图工作台实现
// ─────────────────────────────────────────────────────────────────────────────

#include "capture/editor/CollageEditorWindow.h"
#include "core/utils/SharedGpuContext.h"
#include "capture/core/CaptureFilenameTemplate.h"
#include "capture/editor/CaptureOverlay.h"
#include "capture/core/ClipboardUtils.h"
#include "capture/core/FloatingGlassBar.h"
#include "capture/pin/PinWindow.h"
#include "capture/core/ScreenCapture.h"
#include "core/config/ConfigManager.h"
#include "core/events/EventBus.h"
#include "core/events/MainThreadDispatcher.h"
#include "core/i18n/UiI18n.h"
#include "core/logger/Logger.h"
#include "core/stats/StatsManager.h"
#include "core/utils/DWriteFontUtils.h"
#include "core/utils/OutOfProcessFileDialog.h"
#include "core/utils/WinUtils.h"
#include "ui/KeyboardPipeline.h"

#include <imm.h>
#include <shellapi.h>
#include <windowsx.h>
#include <opencv2/imgcodecs.hpp>

#pragma comment(lib, "imm32.lib")

#include <algorithm>
#include <array>
#include <cmath>
#include <filesystem>

namespace tools3000::capture {
namespace {

constexpr const wchar_t* kCollageEditorClass = L"Tools3000_CollageEditorWindow";
constexpr int kDefaultWinDipW = 1040;
constexpr int kDefaultWinDipH = 720;
constexpr int kMinWinDipW = 680;
constexpr int kMinWinDipH = 480;
constexpr UINT_PTR kTimerAddCapture = 1001;
constexpr UINT_PTR kTimerWatchCaptureReturn = 1002;

enum ButtonId : int {
    kBtnWinMin = 100,
    kBtnWinMax = 101,
    kBtnWinClose = 102,

    kBtnModeVertical = 200,
    kBtnModeHorizontal = 201,
    kBtnModeGrid2 = 202,
    kBtnModeGrid3 = 203,
    kBtnModeGrid4 = 204,
    kBtnModeFreeform = 205,

    kBtnToggleUniform = 300,
    kBtnCycleGap = 301,
    kBtnCyclePad = 302,
    kBtnCycleRadius = 303,
    kBtnToggleShadow = 304,
    kBtnBgBase = 310,  // 310..315 对应 6 款背景

    kBtnAddCapture = 400,
    kBtnPasteClip = 401,
    kBtnEnterMarkup = 402,
    kBtnPin = 403,
    kBtnSaveAs = 404,
    kBtnCopyDone = 405,
};

bool ptInRectF(const D2D1_RECT_F& r, float x, float y) noexcept {
    return x >= r.left && x <= r.right && y >= r.top && y <= r.bottom;
}

D2D1_COLOR_F swatchColorForBg(int bgIdx) noexcept {
    switch (bgIdx) {
        case 0: return D2D1::ColorF(1.0f, 1.0f, 1.0f, 1.0f);
        case 1: return D2D1::ColorF(0.12f, 0.14f, 0.18f, 1.0f);
        case 2: return D2D1::ColorF(0.84f, 0.87f, 0.91f, 1.0f);
        case 3: return D2D1::ColorF(0.86f, 0.91f, 0.99f, 1.0f);
        case 4: return D2D1::ColorF(0.99f, 0.87f, 0.84f, 1.0f);
        default: return D2D1::ColorF(0.84f, 0.96f, 0.91f, 1.0f);
    }
}

int cycleStep(int cur, const std::initializer_list<int>& presets) noexcept {
    for (int v : presets) {
        if (v > cur) return v;
    }
    return *presets.begin();
}

}  // namespace

CollageEditorWindow& CollageEditorWindow::instance() {
    static CollageEditorWindow inst;
    return inst;
}

void CollageEditorWindow::openWithImages(std::vector<cv::Mat> images, CollageLayoutMode initialMode) {
    m_tiles.clear();
    m_tiles.reserve((std::min)(images.size(), CollageLayoutEngine::kMaxTiles));
    for (auto& img : images) {
        if (img.empty() || m_tiles.size() >= CollageLayoutEngine::kMaxTiles) continue;
        CollageTileItem item{};
        item.image = CollageLayoutEngine::ensureBgra(img);
        if (!item.image.empty()) {
            m_tiles.push_back(std::move(item));
        }
    }
    if (m_tiles.empty()) return;

    m_opts.mode = initialMode;
    m_viewZoom = 1.0f;
    m_viewPanX = 0.0f;
    m_viewPanY = 0.0f;
    m_selectedTile = -1;
    m_hoverTile = -1;
    m_layoutDirty = true;
    m_tileGpuCache.clear();
    m_freeDragLocked = false;
    m_activeSnapGuides.clear();
    m_waitingCaptureReturn = false;

    if (!ensureWindowCreated()) return;
    refreshLayoutOnly();

    if (IsWindowVisible(m_hwnd) == FALSE && ensureRenderResources()) {
        RECT winRc{};
        if (GetWindowRect(m_hwnd, &winRc)) {
            (void)m_backdropCache.ensureForScreenRect(m_rt.Get(), winRc, /*windowVisible=*/false);
        }
    }

    ShowWindow(m_hwnd, SW_SHOWNORMAL);
    SetForegroundWindow(m_hwnd);
    invalidate();
    core::StatsManager::instance().recordFeatureUsage("use_collage");
    LOG_INFO("[CollageEditor] Opened workbench with {} tiles (mode={})",
             m_tiles.size(), static_cast<int>(m_opts.mode));
}

void CollageEditorWindow::appendImages(std::vector<cv::Mat> images) {
    bool added = false;
    for (auto& img : images) {
        if (img.empty() || m_tiles.size() >= CollageLayoutEngine::kMaxTiles) continue;
        CollageTileItem item{};
        item.image = CollageLayoutEngine::ensureBgra(img);
        if (!item.image.empty()) {
            m_tiles.push_back(std::move(item));
            added = true;
        }
    }
    if (added) {
        if (m_opts.mode == CollageLayoutMode::Freeform) {
            CollageLayoutEngine::seedFreeformFromCurrentLayout(m_tiles, m_opts);
        }
        m_layoutDirty = true;
        refreshLayoutOnly();
    }
    if (m_hwnd && IsWindow(m_hwnd)) {
        m_waitingCaptureReturn = false;
        if (IsWindowVisible(m_hwnd) == FALSE && ensureRenderResources()) {
            RECT winRc{};
            if (GetWindowRect(m_hwnd, &winRc)) {
                (void)m_backdropCache.ensureForScreenRect(m_rt.Get(), winRc, /*windowVisible=*/false);
            }
        }
        ShowWindow(m_hwnd, SW_SHOWNORMAL);
        SetForegroundWindow(m_hwnd);
        invalidate();
    }
}

void CollageEditorWindow::close() {
    m_waitingCaptureReturn = false;
    if (m_hwnd && IsWindow(m_hwnd)) {
        ShowWindow(m_hwnd, SW_HIDE);
    }
    m_tiles.clear();
    m_tileGpuCache.clear();
    m_layout = {};
    m_layoutDirty = true;
    m_freeDragLocked = false;
    m_activeSnapGuides.clear();
    m_selectedTile = -1;
    m_hoverTile = -1;
    discardDeviceResources();
    core::WinUtils::trimWorkingSet();
}

void CollageEditorWindow::shutdown() {
    close();
    if (m_hwnd && IsWindow(m_hwnd)) {
        DestroyWindow(m_hwnd);
    }
    m_hwnd = nullptr;
    m_titleFmt.Reset();
    m_bodyFmt.Reset();
    m_captionFmt.Reset();
    m_dwFactory.Reset();
    m_d2dFactory.Reset();
    if (m_classRegistered && m_hInstance) {
        UnregisterClassW(kCollageEditorClass, m_hInstance);
        m_classRegistered = false;
    }
}

bool CollageEditorWindow::ensureWindowCreated() {
    if (m_hwnd && IsWindow(m_hwnd)) return true;

    m_hInstance = GetModuleHandleW(nullptr);
    if (!m_classRegistered) {
        WNDCLASSEXW wc{};
        wc.cbSize = sizeof(wc);
        wc.style = CS_HREDRAW | CS_VREDRAW | CS_DBLCLKS;
        wc.lpfnWndProc = &CollageEditorWindow::staticWndProc;
        wc.hInstance = m_hInstance;
        wc.hCursor = LoadCursorW(nullptr, IDC_ARROW);
        wc.lpszClassName = kCollageEditorClass;
        if (!RegisterClassExW(&wc) && GetLastError() != ERROR_CLASS_ALREADY_EXISTS) {
            return false;
        }
        m_classRegistered = true;
    }

    POINT cursor{};
    GetCursorPos(&cursor);
    HMONITOR mon = MonitorFromPoint(cursor, MONITOR_DEFAULTTONEAREST);
    m_scale = core::WinUtils::getUiScaleForMonitor(mon);
    MONITORINFO mi{sizeof(mi)};
    RECT work{0, 0, GetSystemMetrics(SM_CXSCREEN), GetSystemMetrics(SM_CYSCREEN)};
    if (mon && GetMonitorInfoW(mon, &mi)) work = mi.rcWork;

    const int ww = (std::min)(static_cast<int>(work.right - work.left) - 48,
                              static_cast<int>(std::lround(kDefaultWinDipW * m_scale)));
    const int wh = (std::min)(static_cast<int>(work.bottom - work.top) - 48,
                              static_cast<int>(std::lround(kDefaultWinDipH * m_scale)));
    const int wx = work.left + ((work.right - work.left) - ww) / 2;
    const int wy = work.top + ((work.bottom - work.top) - wh) / 2;

    const bool zh = core::isUiLanguageChinese();
    m_hwnd = CreateWindowExW(
        WS_EX_APPWINDOW | WS_EX_ACCEPTFILES,
        kCollageEditorClass,
        core::trWCstrFor(zh, L"拼图工作台 - Tools3000", L"Collage Workbench - Tools3000"),
        WS_OVERLAPPEDWINDOW,
        wx, wy, ww, wh,
        nullptr, nullptr, m_hInstance, this);
    if (!m_hwnd) return false;

    ImmAssociateContextEx(m_hwnd, nullptr, 0);
    core::WinUtils::applyUniversalRoundedCorners(m_hwnd, ww, wh, static_cast<int>(std::lround(10.0f * m_scale)));
    DragAcceptFiles(m_hwnd, TRUE);
    return true;
}

bool CollageEditorWindow::ensureRenderResources() {
    if (!m_d2dFactory) {
        if (FAILED(tools3000::core::gpu::acquireSharedD2DFactory(m_d2dFactory.GetAddressOf()))) {
            return false;
        }
    }
    if (!m_dwFactory) {
        if (FAILED(DWriteCreateFactory(DWRITE_FACTORY_TYPE_SHARED, __uuidof(IDWriteFactory),
                                       reinterpret_cast<IUnknown**>(m_dwFactory.GetAddressOf())))) {
            return false;
        }
    }
    if (!m_rt && m_hwnd) {
        RECT rc{};
        GetClientRect(m_hwnd, &rc);
        const UINT w = (std::max)(1u, static_cast<UINT>(rc.right - rc.left));
        const UINT h = (std::max)(1u, static_cast<UINT>(rc.bottom - rc.top));
        D2D1_RENDER_TARGET_PROPERTIES props = D2D1::RenderTargetProperties();
        props.dpiX = 96.0f;
        props.dpiY = 96.0f;
        const HRESULT hr = m_d2dFactory->CreateHwndRenderTarget(
            props, D2D1::HwndRenderTargetProperties(m_hwnd, D2D1::SizeU(w, h)), m_rt.GetAddressOf());
        if (FAILED(hr)) return false;
    }
    if (std::abs(m_textFormatScale - m_scale) > 0.01f || !m_titleFmt) {
        const wchar_t* fontName = tools3000::core::resolveInstalledUiFontFamily(m_dwFactory.Get());
        const wchar_t* localeName = tools3000::core::resolveInstalledUiLocaleNameW();
        m_titleFmt.Reset();
        m_bodyFmt.Reset();
        m_captionFmt.Reset();
        m_dwFactory->CreateTextFormat(fontName, nullptr, DWRITE_FONT_WEIGHT_SEMI_BOLD,
            DWRITE_FONT_STYLE_NORMAL, DWRITE_FONT_STRETCH_NORMAL, 14.0f * m_scale, localeName, m_titleFmt.GetAddressOf());
        m_dwFactory->CreateTextFormat(fontName, nullptr, DWRITE_FONT_WEIGHT_MEDIUM,
            DWRITE_FONT_STYLE_NORMAL, DWRITE_FONT_STRETCH_NORMAL, 12.5f * m_scale, localeName, m_bodyFmt.GetAddressOf());
        m_dwFactory->CreateTextFormat(fontName, nullptr, DWRITE_FONT_WEIGHT_MEDIUM,
            DWRITE_FONT_STYLE_NORMAL, DWRITE_FONT_STRETCH_NORMAL, 12.0f * m_scale, localeName, m_captionFmt.GetAddressOf());
        for (auto* f : {m_titleFmt.Get(), m_bodyFmt.Get(), m_captionFmt.Get()}) {
            if (f) {
                f->SetParagraphAlignment(DWRITE_PARAGRAPH_ALIGNMENT_CENTER);
                f->SetWordWrapping(DWRITE_WORD_WRAPPING_NO_WRAP);
                tools3000::core::applyUiReadingDirection(f);
            }
        }
        if (m_bodyFmt) m_bodyFmt->SetTextAlignment(DWRITE_TEXT_ALIGNMENT_CENTER);
        if (m_captionFmt) m_captionFmt->SetTextAlignment(DWRITE_TEXT_ALIGNMENT_CENTER);
        m_textFormatScale = m_scale;
    }
    return m_rt != nullptr;
}

void CollageEditorWindow::discardDeviceResources() {
    m_backdropCache.reset();
    for (auto& entry : m_tileGpuCache) {
        entry.bitmap.Reset();
    }
    m_rt.Reset();
}

void CollageEditorWindow::refreshLayoutOnly() {
    if (!m_layoutDirty) return;
    m_layoutDirty = false;
    m_layout = CollageLayoutEngine::computeLayout(m_tiles, m_opts);
    syncTileGpuCacheSize();
}

void CollageEditorWindow::syncTileGpuCacheSize() {
    if (m_tileGpuCache.size() != m_tiles.size()) {
        m_tileGpuCache.resize(m_tiles.size());
    }
}

ID2D1Bitmap* CollageEditorWindow::ensureTileGpuBitmap(size_t index) {
    if (!m_rt || index >= m_tiles.size()) return nullptr;
    syncTileGpuCacheSize();
    const auto& tile = m_tiles[index];
    if (tile.image.empty()) return nullptr;
    auto& cache = m_tileGpuCache[index];
    const int rot = ((tile.rotationQuarter % 4) + 4) % 4;
    if (cache.bitmap &&
        cache.srcData == tile.image.data &&
        cache.srcRows == tile.image.rows &&
        cache.srcCols == tile.image.cols &&
        cache.rotationQuarter == rot) {
        return cache.bitmap.Get();
    }

    cv::Mat bgra = CollageLayoutEngine::ensureBgra(tile.image);
    if (bgra.empty()) return nullptr;
    if (rot == 1) cv::rotate(bgra, bgra, cv::ROTATE_90_CLOCKWISE);
    else if (rot == 2) cv::rotate(bgra, bgra, cv::ROTATE_180);
    else if (rot == 3) cv::rotate(bgra, bgra, cv::ROTATE_90_COUNTERCLOCKWISE);

    // 预乘 Alpha（仅首次上传单张卡片时执行 1 次，后续 100% 驻留 GPU 零 CPU 开销）
    cv::Mat premul = bgra.clone();
    for (int y = 0; y < premul.rows; ++y) {
        cv::Vec4b* row = premul.ptr<cv::Vec4b>(y);
        for (int x = 0; x < premul.cols; ++x) {
            const uint32_t a = row[x][3];
            if (a < 255) {
                row[x][0] = static_cast<uchar>((row[x][0] * a + 127) / 255);
                row[x][1] = static_cast<uchar>((row[x][1] * a + 127) / 255);
                row[x][2] = static_cast<uchar>((row[x][2] * a + 127) / 255);
            }
        }
    }

    cache.bitmap.Reset();
    D2D1_BITMAP_PROPERTIES bmpProps = D2D1::BitmapProperties(
        D2D1::PixelFormat(DXGI_FORMAT_B8G8R8A8_UNORM, D2D1_ALPHA_MODE_PREMULTIPLIED));
    const HRESULT hr = m_rt->CreateBitmap(
        D2D1::SizeU(static_cast<UINT32>(premul.cols), static_cast<UINT32>(premul.rows)),
        premul.data, static_cast<UINT32>(premul.step[0]), bmpProps, cache.bitmap.GetAddressOf());
    if (FAILED(hr)) return nullptr;
    cache.srcData = tile.image.data;
    cache.srcRows = tile.image.rows;
    cache.srcCols = tile.image.cols;
    cache.rotationQuarter = rot;
    return cache.bitmap.Get();
}

cv::Mat CollageEditorWindow::composeExportImage() {
    refreshLayoutOnly();
    return CollageLayoutEngine::composeCollage(m_tiles, m_opts);
}

void CollageEditorWindow::beginLockedFreeformInteraction(int tileIndex, POINT clientPt) {
    refreshLayoutOnly();
    float sc = 1.0f, ox = 0.0f, oy = 0.0f;
    computeCanvasTransform(m_stageRect, sc, ox, oy);
    m_freeDragLocked = true;
    m_lockedScale = (std::max)(0.05f, sc);
    m_lockedOriginX = ox;
    m_lockedOriginY = oy;
    m_lockedFreeShiftX = m_layout.freeShiftX;
    m_lockedFreeShiftY = m_layout.freeShiftY;
    m_lockedDownScale = (std::max)(0.05, m_layout.downScale);
    m_activeSnapGuides.clear();
    m_dragSrcTile = tileIndex;
    m_dragStartClient = clientPt;
}

void CollageEditorWindow::endLockedFreeformInteraction(bool refreshLayout) {
    m_freeDragLocked = false;
    m_activeSnapGuides.clear();
    if (refreshLayout) {
        m_layoutDirty = true;
        refreshLayoutOnly();
    }
}

void CollageEditorWindow::invalidate() {
    if (m_hwnd && IsWindow(m_hwnd)) {
        InvalidateRect(m_hwnd, nullptr, FALSE);
    }
}

void CollageEditorWindow::computeCanvasTransform(
    const D2D1_RECT_F& stageRect, float& outScale, float& outOriginX, float& outOriginY) const noexcept {
    if (m_freeDragLocked) {
        outScale = m_lockedScale;
        outOriginX = m_lockedOriginX;
        outOriginY = m_lockedOriginY;
        return;
    }
    const float cw = static_cast<float>((std::max)(1, m_layout.canvasSize.width));
    const float ch = static_cast<float>((std::max)(1, m_layout.canvasSize.height));
    const float pad = 24.0f * m_scale;
    const float availW = (std::max)(32.0f, (stageRect.right - stageRect.left) - pad * 2.0f);
    const float availH = (std::max)(32.0f, (stageRect.bottom - stageRect.top) - pad * 2.0f);
    const float fit = (std::min)(1.0f, (std::min)(availW / cw, availH / ch));
    outScale = std::clamp(fit * m_viewZoom, 0.04f, 6.0f);
    const float drawW = cw * outScale;
    const float drawH = ch * outScale;
    outOriginX = stageRect.left + (stageRect.right - stageRect.left - drawW) * 0.5f + m_viewPanX;
    outOriginY = stageRect.top + (stageRect.bottom - stageRect.top - drawH) * 0.5f + m_viewPanY;
}

int CollageEditorWindow::hitTestTile(POINT pt, const D2D1_RECT_F& stageRect) const noexcept {
    if (!ptInRectF(stageRect, static_cast<float>(pt.x), static_cast<float>(pt.y))) return -1;
    float sc = 1.0f, ox = 0.0f, oy = 0.0f;
    computeCanvasTransform(stageRect, sc, ox, oy);
    const float cx = (static_cast<float>(pt.x) - ox) / sc;
    const float cy = (static_cast<float>(pt.y) - oy) / sc;
    for (int i = static_cast<int>(m_layout.tileRects.size()) - 1; i >= 0; --i) {
        const auto& r = m_layout.tileRects[static_cast<size_t>(i)];
        if (cx >= r.x && cx <= r.x + r.width && cy >= r.y && cy <= r.y + r.height) {
            return i;
        }
    }
    return -1;
}

void CollageEditorWindow::actionAddCapture() {
    if (m_tiles.size() >= CollageLayoutEngine::kMaxTiles) return;
    m_waitingCaptureReturn = true;
    if (m_hwnd && IsWindow(m_hwnd)) {
        ShowWindow(m_hwnd, SW_HIDE);
        SetTimer(m_hwnd, kTimerAddCapture, 90, nullptr);
    }
}

void CollageEditorWindow::actionPasteClipboard() {
    auto clips = ClipboardUtils::readImagesFromClipboard(nullptr, 12);
    if (!clips.empty()) {
        appendImages(std::move(clips));
    }
}

void CollageEditorWindow::actionEnterMarkupEdit() {
    cv::Mat snapshot = composeExportImage();
    if (snapshot.empty()) return;
    CaptureRegion region{};
    region.x = 0;
    region.y = 0;
    region.width = snapshot.cols;
    region.height = snapshot.rows;
    close();
    core::MainThreadDispatcher::instance().postDeferred([snapshot = std::move(snapshot), region]() {
        CaptureOverlay::instance().startEditHistoryImage(snapshot, region, "Tools3000", "Collage");
    });
}

void CollageEditorWindow::actionPinToDesktop() {
    cv::Mat snapshot = composeExportImage();
    if (snapshot.empty()) return;
    close();
    (void)PinWindow::createWithAutoFit(snapshot, PinSpawnOrigin::Collage);
}

void CollageEditorWindow::actionSaveAs() {
    cv::Mat exported = composeExportImage();
    if (exported.empty()) return;
    const bool zh = core::isUiLanguageChinese();
    auto& cfg = core::ConfigManager::instance();
    const std::string defNameUtf8 = formatSaveAsCaptureFilenameNow(
        loadConfiguredSaveAsFilenameTemplate(cfg),
        cfg.get<std::string>(kCaptureFilenameTemplateConfigKey, kDefaultCaptureFilenameTemplate),
        "Tools3000_Collage", "png", {}, {}, exported.cols, exported.rows);
    core::FileDialogRequest req{};
    req.mode = core::FileDialogMode::SaveFile;
    req.ownerHwnd = m_hwnd;
    req.defaultFileName = core::WinUtils::utf8ToWstring(defNameUtf8);
    req.defaultExtension = L"png";
    req.initialDirectory = resolveConfiguredCaptureSaveDirectory();
    req.filters = {
        {L"PNG (*.png)", L"*.png"},
        {L"JPEG (*.jpg)", L"*.jpg"},
        {L"WebP (*.webp)", L"*.webp"},
    };
    const auto dlgRes = core::OutOfProcessFileDialog::pickSaveFile(req);
    if (!dlgRes.accepted || dlgRes.selectedPath.empty()) return;

    std::filesystem::path targetPath = dlgRes.selectedPath;
    if (targetPath.extension().empty()) {
        if (dlgRes.selectedFilterIndex == 2) targetPath += L".jpg";
        else if (dlgRes.selectedFilterIndex == 3) targetPath += L".webp";
        else targetPath += L".png";
    }

    std::vector<uchar> encoded;
    std::wstring ext = targetPath.extension().wstring();
    std::transform(ext.begin(), ext.end(), ext.begin(), ::towlower);
    std::string fmt = (ext == L".jpg" || ext == L".jpeg") ? ".jpg" : (ext == L".webp" ? ".webp" : ".png");
    cv::Mat toSave = exported;
    if (fmt == ".jpg") {
        cv::Mat bgr;
        cv::cvtColor(exported, bgr, cv::COLOR_BGRA2BGR);
        toSave = bgr;
    }
    if (cv::imencode(fmt, toSave, encoded)) {
        FILE* fp = _wfopen(targetPath.c_str(), L"wb");
        if (fp) {
            fwrite(encoded.data(), 1, encoded.size(), fp);
            fclose(fp);
            core::EventBus::instance().publish(core::ShowToastEvent{
                core::trWCstrFor(zh, L"拼图已保存", L"Collage saved")});
        }
    }
}

void CollageEditorWindow::actionCopyAndClose() {
    cv::Mat exported = composeExportImage();
    if (exported.empty()) return;
    const bool zh = core::isUiLanguageChinese();
    if (ClipboardUtils::copyImageToClipboard(exported, L"", m_hwnd)) {
        core::EventBus::instance().publish(core::ShowToastEvent{
            core::trWCstrFor(zh, L"拼图已复制到剪贴板", L"Collage copied to clipboard")});
    }
    close();
}

void CollageEditorWindow::handleButtonClick(int buttonId) {
    if (buttonId == kBtnWinMin) {
        ShowWindow(m_hwnd, SW_MINIMIZE);
        return;
    }
    if (buttonId == kBtnWinMax) {
        ShowWindow(m_hwnd, IsZoomed(m_hwnd) ? SW_RESTORE : SW_MAXIMIZE);
        return;
    }
    if (buttonId == kBtnWinClose) {
        close();
        return;
    }
    if (buttonId >= kBtnModeVertical && buttonId <= kBtnModeFreeform) {
        const auto nextMode = static_cast<CollageLayoutMode>(buttonId - kBtnModeVertical);
        if (nextMode == CollageLayoutMode::Freeform && m_opts.mode != CollageLayoutMode::Freeform) {
            CollageLayoutEngine::seedFreeformFromCurrentLayout(m_tiles, m_opts);
        }
        m_opts.mode = nextMode;
        m_viewZoom = 1.0f;
        m_viewPanX = 0.0f;
        m_viewPanY = 0.0f;
        m_freeDragLocked = false;
        m_activeSnapGuides.clear();
        m_layoutDirty = true;
        refreshLayoutOnly();
        invalidate();
        return;
    }
    if (buttonId == kBtnToggleUniform) {
        m_opts.uniformAlign = !m_opts.uniformAlign;
        m_layoutDirty = true;
        refreshLayoutOnly();
        invalidate();
        return;
    }
    if (buttonId == kBtnCycleGap) {
        m_opts.gapPx = cycleStep(m_opts.gapPx, {0, 8, 12, 20, 32});
        m_layoutDirty = true;
        refreshLayoutOnly();
        invalidate();
        return;
    }
    if (buttonId == kBtnCyclePad) {
        m_opts.paddingPx = cycleStep(m_opts.paddingPx, {0, 12, 20, 36, 48});
        m_layoutDirty = true;
        refreshLayoutOnly();
        invalidate();
        return;
    }
    if (buttonId == kBtnCycleRadius) {
        m_opts.cornerRadiusPx = cycleStep(m_opts.cornerRadiusPx, {0, 8, 12, 20});
        invalidate();
        return;
    }
    if (buttonId == kBtnToggleShadow) {
        m_opts.dropShadow = !m_opts.dropShadow;
        invalidate();
        return;
    }
    if (buttonId >= kBtnBgBase && buttonId < kBtnBgBase + 6) {
        m_opts.background = static_cast<CollageBackgroundStyle>(buttonId - kBtnBgBase);
        invalidate();
        return;
    }
    if (buttonId == kBtnAddCapture) { actionAddCapture(); return; }
    if (buttonId == kBtnPasteClip) { actionPasteClipboard(); return; }
    if (buttonId == kBtnEnterMarkup) { actionEnterMarkupEdit(); return; }
    if (buttonId == kBtnPin) { actionPinToDesktop(); return; }
    if (buttonId == kBtnSaveAs) { actionSaveAs(); return; }
    if (buttonId == kBtnCopyDone) { actionCopyAndClose(); return; }
}

void CollageEditorWindow::render() {
    if (!m_hwnd || !IsWindowVisible(m_hwnd) || !ensureRenderResources()) return;
    if (!m_freeDragLocked) {
        refreshLayoutOnly();
    }

    RECT client{};
    GetClientRect(m_hwnd, &client);
    const float w = static_cast<float>((std::max)(1L, client.right - client.left));
    const float h = static_cast<float>((std::max)(1L, client.bottom - client.top));
    const D2D1_SIZE_U rtSz = m_rt->GetPixelSize();
    if (rtSz.width != static_cast<UINT32>(w) || rtSz.height != static_cast<UINT32>(h)) {
        m_rt->Resize(D2D1::SizeU(static_cast<UINT32>(w), static_cast<UINT32>(h)));
    }

    const float s = m_scale;
    const auto pal = FloatingGlassBar::resolveThemePalette();
    const bool dark = pal.isDark;
    const bool zh = core::isUiLanguageChinese();

    const float headerH = 46.0f * s;
    const float subBarH = 40.0f * s;
    const float footerH = 54.0f * s;
    m_headerRect = D2D1::RectF(0, 0, w, headerH);
    m_subBarRect = D2D1::RectF(0, headerH, w, headerH + subBarH);
    m_footerRect = D2D1::RectF(0, h - footerH, w, h);
    m_stageRect = D2D1::RectF(0, m_subBarRect.bottom, w, m_footerRect.top);

    m_buttons.clear();
    auto pushBtn = [&](int id, D2D1_RECT_F rc, std::wstring lbl, bool active = false,
                       bool primary = false, bool accentOutline = false, int swatch = -1) {
        m_buttons.push_back(HitButton{id, rc, std::move(lbl), active, primary, accentOutline, swatch});
    };

    // 1. 顶栏窗口控制按钮 + 6 态模式切换胶囊
    const float winBtnW = 34.0f * s;
    const float winBtnH = 28.0f * s;
    const float winBtnY = (headerH - winBtnH) * 0.5f;
    pushBtn(kBtnWinClose, D2D1::RectF(w - 10 * s - winBtnW, winBtnY, w - 10 * s, winBtnY + winBtnH), L"×");
    pushBtn(kBtnWinMax, D2D1::RectF(w - 14 * s - winBtnW * 2, winBtnY, w - 14 * s - winBtnW, winBtnY + winBtnH), L"□");
    pushBtn(kBtnWinMin, D2D1::RectF(w - 18 * s - winBtnW * 3, winBtnY, w - 18 * s - winBtnW * 2, winBtnY + winBtnH), L"−");

    const std::array<std::wstring, 6> modeLabels = {
        core::trWCstrFor(zh, L"纵向", L"Vertical"),
        core::trWCstrFor(zh, L"横向", L"Horizontal"),
        core::trWCstrFor(zh, L"2列", L"2 Cols"),
        core::trWCstrFor(zh, L"3列", L"3 Cols"),
        core::trWCstrFor(zh, L"4列", L"4 Cols"),
        core::trWCstrFor(zh, L"自定义", L"Freeform"),
    };
    const float pillH = 28.0f * s;
    const float pillW = (zh ? 58.0f : 68.0f) * s;
    const float modeTotalW = pillW * 6.0f + 5.0f * 4.0f * s;
    float mx = (w - modeTotalW) * 0.5f;
    const float my = (headerH - pillH) * 0.5f;
    for (int i = 0; i < 6; ++i) {
        pushBtn(kBtnModeVertical + i, D2D1::RectF(mx, my, mx + pillW, my + pillH),
                modeLabels[static_cast<size_t>(i)], static_cast<int>(m_opts.mode) == i);
        mx += pillW + 4.0f * s;
    }

    // 2. 次级样式精修条
    float sx = 16.0f * s;
    const float sy = m_subBarRect.top + (subBarH - 26.0f * s) * 0.5f;
    const float sh = 26.0f * s;
    auto addSubChip = [&](int id, const std::wstring& lbl, float dipW, bool active = false) {
        const float bw = dipW * s;
        pushBtn(id, D2D1::RectF(sx, sy, sx + bw, sy + sh), lbl, active);
        sx += bw + 8.0f * s;
    };
    if (m_opts.mode == CollageLayoutMode::Vertical || m_opts.mode == CollageLayoutMode::Horizontal) {
        addSubChip(kBtnToggleUniform,
                   m_opts.mode == CollageLayoutMode::Vertical
                       ? core::trWCstrFor(zh, L"等宽对齐", L"Match Width")
                       : core::trWCstrFor(zh, L"等高对齐", L"Match Height"),
                   zh ? 76.0f : 94.0f, m_opts.uniformAlign);
    }
    addSubChip(kBtnCycleGap,
               std::wstring(core::trWCstrFor(zh, L"间距 ", L"Gap ")) + std::to_wstring(m_opts.gapPx),
               68.0f);
    addSubChip(kBtnCyclePad,
               std::wstring(core::trWCstrFor(zh, L"边距 ", L"Pad ")) + std::to_wstring(m_opts.paddingPx),
               68.0f);
    addSubChip(kBtnCycleRadius,
               std::wstring(core::trWCstrFor(zh, L"圆角 ", L"Rad ")) + std::to_wstring(m_opts.cornerRadiusPx),
               68.0f);
    addSubChip(kBtnToggleShadow, core::trWCstrFor(zh, L"投影", L"Shadow"), 56.0f, m_opts.dropShadow);

    sx += 8.0f * s;
    const float swSz = 20.0f * s;
    const float swY = m_subBarRect.top + (subBarH - swSz) * 0.5f;
    for (int i = 0; i < 6; ++i) {
        pushBtn(kBtnBgBase + i, D2D1::RectF(sx, swY, sx + swSz, swY + swSz), L"",
                static_cast<int>(m_opts.background) == i, false, false, i);
        sx += swSz + 6.0f * s;
    }

    // 3. 底栏动作条
    const float fbH = 34.0f * s;
    const float fbY = m_footerRect.top + (footerH - fbH) * 0.5f;
    float lx = 16.0f * s;
    pushBtn(kBtnAddCapture, D2D1::RectF(lx, fbY, lx + 122.0f * s, fbY + fbH),
            core::trWCstrFor(zh, L"+ 继续截屏加图", L"+ Capture More"));
    lx += 130.0f * s;
    pushBtn(kBtnPasteClip, D2D1::RectF(lx, fbY, lx + 92.0f * s, fbY + fbH),
            core::trWCstrFor(zh, L"粘贴图片", L"Paste"));

    float rx = w - 16.0f * s;
    auto pushRight = [&](int id, const std::wstring& lbl, float dipW, bool primary = false, bool outline = false) {
        const float bw = dipW * s;
        pushBtn(id, D2D1::RectF(rx - bw, fbY, rx, fbY + fbH), lbl, false, primary, outline);
        rx -= bw + 8.0f * s;
    };
    pushRight(kBtnCopyDone, core::trWCstrFor(zh, L"复制完成", L"Copy & Done"), 98.0f, true, false);
    pushRight(kBtnSaveAs, core::trWCstrFor(zh, L"另存为", L"Save As"), 76.0f);
    pushRight(kBtnPin, core::trWCstrFor(zh, L"贴图置顶", L"Pin Top"), 84.0f);
    pushRight(kBtnEnterMarkup, core::trWCstrFor(zh, L"进入标注编辑", L"Annotate"), 112.0f, false, true);

    // ── 开始 Direct2D 绘制 ──────────────────────────────────────────────────
    m_rt->BeginDraw();
    const D2D1_COLOR_F bgStage = dark ? D2D1::ColorF(0.08f, 0.09f, 0.11f, 1.0f)
                                      : D2D1::ColorF(0.92f, 0.94f, 0.96f, 1.0f);
    const D2D1_COLOR_F borderCol = pal.divider;
    const D2D1_COLOR_F textMain = pal.primaryText;
    const D2D1_COLOR_F textMuted = pal.mutedText;

    // 顶栏/样式条/底栏统一接入全局材质（mica/mica_alt/acrylic/warm/solid）+ 真毛玻璃背板折射，与全家族 100% 视觉一致
    {
        const auto backdropCtx = m_backdropCache.makeContext(
            m_d2dFactory.Get(), D2D1::Point2F(0.0f, 0.0f), D2D1::SizeF(w, h));
        const FloatingGlassBar::ScopedGlassBackdrop backdropScope(
            backdropCtx.blurredBitmap ? &backdropCtx : nullptr);
        FloatingGlassBar::drawOpaqueGlassSurface(
            m_rt.Get(), D2D1::RectF(0.0f, 0.0f, w, h), IsZoomed(m_hwnd) ? 0.0f : 10.0f * s, dark);
    }

    Microsoft::WRL::ComPtr<ID2D1SolidColorBrush> br;
    m_rt->CreateSolidColorBrush(bgStage, br.GetAddressOf());
    if (!br) { m_rt->EndDraw(); return; }

    // 舞台底色与分隔线
    m_rt->FillRectangle(m_stageRect, br.Get());
    br->SetColor(borderCol);
    m_rt->DrawLine(D2D1::Point2F(0, m_headerRect.bottom), D2D1::Point2F(w, m_headerRect.bottom), br.Get(), 1.0f);
    m_rt->DrawLine(D2D1::Point2F(0, m_subBarRect.bottom), D2D1::Point2F(w, m_subBarRect.bottom), br.Get(), 1.0f);
    m_rt->DrawLine(D2D1::Point2F(0, m_footerRect.top), D2D1::Point2F(w, m_footerRect.top), br.Get(), 1.0f);

    // 顶栏标题 + 尺寸统计
    const std::wstring titleStr = std::wstring(core::trWCstrFor(zh, L"拼图工作台", L"Collage Workbench")) +
        L"  ·  " + std::to_wstring(m_tiles.size()) + core::trWCstrFor(zh, L" 张 · ", L" imgs · ") +
        std::to_wstring(m_layout.canvasSize.width) + L"×" + std::to_wstring(m_layout.canvasSize.height);
    br->SetColor(textMain);
    if (m_titleFmt) {
        m_rt->DrawTextW(titleStr.c_str(), static_cast<UINT32>(titleStr.size()), m_titleFmt.Get(),
                        D2D1::RectF(16.0f * s, 0, mx - 12.0f * s, headerH), br.Get(), D2D1_DRAW_TEXT_OPTIONS_CLIP);
    }

    // ── 120FPS Direct2D GPU 硬件实时合成中央拼图预览（0 CPU 重绘、0 整图重传） ──
    if (!m_tiles.empty() && m_layout.tileRects.size() == m_tiles.size()) {
        float sc = 1.0f, ox = 0.0f, oy = 0.0f;
        computeCanvasTransform(m_stageRect, sc, ox, oy);
        const D2D1_RECT_F dst = D2D1::RectF(
            ox, oy, ox + m_layout.canvasSize.width * sc, oy + m_layout.canvasSize.height * sc);

        m_rt->PushAxisAlignedClip(m_stageRect, D2D1_ANTIALIAS_MODE_PER_PRIMITIVE);

        // 1. 硬件绘制画布背景（纯色 / 透明棋盘格 / 3 款 GPU 线性渐变）
        if (m_opts.background == CollageBackgroundStyle::Transparent) {
            const float cell = 12.0f * s;
            for (float cy = dst.top; cy < dst.bottom; cy += cell) {
                for (float cx = dst.left; cx < dst.right; cx += cell) {
                    const bool even = (static_cast<int>((cx - dst.left) / cell) + static_cast<int>((cy - dst.top) / cell)) % 2 == 0;
                    br->SetColor(even ? D2D1::ColorF(0.88f, 0.90f, 0.92f, 1.0f) : D2D1::ColorF(0.76f, 0.79f, 0.83f, 1.0f));
                    m_rt->FillRectangle(D2D1::RectF(cx, cy, (std::min)(cx + cell, dst.right), (std::min)(cy + cell, dst.bottom)), br.Get());
                }
            }
        } else if (m_opts.background == CollageBackgroundStyle::White ||
                   m_opts.background == CollageBackgroundStyle::Dark) {
            br->SetColor(m_opts.background == CollageBackgroundStyle::Dark
                ? D2D1::ColorF(26.0f / 255.0f, 30.0f / 255.0f, 38.0f / 255.0f, 1.0f)
                : D2D1::ColorF(1.0f, 1.0f, 1.0f, 1.0f));
            m_rt->FillRectangle(dst, br.Get());
        } else {
            D2D1_GRADIENT_STOP stops[2]{};
            stops[0].position = 0.0f;
            stops[1].position = 1.0f;
            if (m_opts.background == CollageBackgroundStyle::GradientSky) {
                stops[0].color = D2D1::ColorF(224.0f / 255.0f, 236.0f / 255.0f, 255.0f / 255.0f, 1.0f);
                stops[1].color = D2D1::ColorF(243.0f / 255.0f, 232.0f / 255.0f, 255.0f / 255.0f, 1.0f);
            } else if (m_opts.background == CollageBackgroundStyle::GradientSunset) {
                stops[0].color = D2D1::ColorF(255.0f / 255.0f, 234.0f / 255.0f, 224.0f / 255.0f, 1.0f);
                stops[1].color = D2D1::ColorF(252.0f / 255.0f, 224.0f / 255.0f, 244.0f / 255.0f, 1.0f);
            } else {
                stops[0].color = D2D1::ColorF(220.0f / 255.0f, 252.0f / 255.0f, 240.0f / 255.0f, 1.0f);
                stops[1].color = D2D1::ColorF(224.0f / 255.0f, 242.0f / 255.0f, 254.0f / 255.0f, 1.0f);
            }
            Microsoft::WRL::ComPtr<ID2D1GradientStopCollection> stopCol;
            Microsoft::WRL::ComPtr<ID2D1LinearGradientBrush> gradBr;
            if (SUCCEEDED(m_rt->CreateGradientStopCollection(stops, 2, stopCol.GetAddressOf())) &&
                SUCCEEDED(m_rt->CreateLinearGradientBrush(
                    D2D1::LinearGradientBrushProperties(
                        D2D1::Point2F(dst.left, dst.top), D2D1::Point2F(dst.right, dst.bottom)),
                    stopCol.Get(), gradBr.GetAddressOf()))) {
                m_rt->FillRectangle(dst, gradBr.Get());
            } else {
                br->SetColor(D2D1::ColorF(1.0f, 1.0f, 1.0f, 1.0f));
                m_rt->FillRectangle(dst, br.Get());
            }
        }

        // 2. 硬件渲染每张独立卡片（自由拖拽期当前卡片自动置顶绘制，避免被其他卡片压住）
        const int liftedTile = ((m_draggingTile || m_resizingFreeTile) && m_opts.mode == CollageLayoutMode::Freeform)
            ? m_dragSrcTile : -1;
        auto drawOneTile = [&](int i) {
            const auto& r = m_layout.tileRects[static_cast<size_t>(i)];
            const D2D1_RECT_F tr = D2D1::RectF(
                ox + r.x * sc, oy + r.y * sc,
                ox + (r.x + r.width) * sc, oy + (r.y + r.height) * sc);
            const float rad = (std::min)(
                static_cast<float>(m_opts.cornerRadiusPx) * sc,
                (std::min)(tr.right - tr.left, tr.bottom - tr.top) * 0.45f);

            if (m_opts.dropShadow) {
                const float shOffY = (i == liftedTile ? 7.0f : 4.0f) * s;
                const float shSpread = (i == liftedTile ? 6.0f : 3.5f) * s;
                const float alphaBase = (i == liftedTile) ? 0.16f : 0.10f;
                for (int layer = 0; layer < 3; ++layer) {
                    const float exp = shSpread * (1.0f + layer * 0.65f);
                    const float a = alphaBase * (1.0f - layer * 0.30f);
                    br->SetColor(D2D1::ColorF(0.0f, 0.0f, 0.0f, a));
                    const D2D1_RECT_F sr = D2D1::RectF(
                        tr.left - exp * 0.45f, tr.top + shOffY * 0.35f,
                        tr.right + exp * 0.45f, tr.bottom + shOffY + exp * 0.55f);
                    if (rad > 0.5f) {
                        m_rt->FillRoundedRectangle(D2D1::RoundedRect(sr, rad + exp * 0.25f, rad + exp * 0.25f), br.Get());
                    } else {
                        m_rt->FillRectangle(sr, br.Get());
                    }
                }
            }

            if (ID2D1Bitmap* bmp = ensureTileGpuBitmap(static_cast<size_t>(i))) {
                if (rad > 0.5f && m_d2dFactory) {
                    Microsoft::WRL::ComPtr<ID2D1RoundedRectangleGeometry> clipGeo;
                    if (SUCCEEDED(m_d2dFactory->CreateRoundedRectangleGeometry(
                            D2D1::RoundedRect(tr, rad, rad), clipGeo.GetAddressOf()))) {
                        m_rt->PushLayer(D2D1::LayerParameters(tr, clipGeo.Get()), nullptr);
                        m_rt->DrawBitmap(bmp, tr, 1.0f, D2D1_BITMAP_INTERPOLATION_MODE_LINEAR);
                        m_rt->PopLayer();
                    } else {
                        m_rt->DrawBitmap(bmp, tr, 1.0f, D2D1_BITMAP_INTERPOLATION_MODE_LINEAR);
                    }
                } else {
                    m_rt->DrawBitmap(bmp, tr, 1.0f, D2D1_BITMAP_INTERPOLATION_MODE_LINEAR);
                }
            }
        };

        const int tileCount = static_cast<int>(m_layout.tileRects.size());
        for (int i = 0; i < tileCount; ++i) {
            if (i != liftedTile) drawOneTile(i);
        }
        if (liftedTile >= 0 && liftedTile < tileCount) {
            drawOneTile(liftedTile);
        }

        br->SetColor(borderCol);
        m_rt->DrawRectangle(dst, br.Get(), 1.0f);

        // 3. 自由拖拽期绘制智能磁吸对齐参考线
        if (!m_activeSnapGuides.empty()) {
            br->SetColor(D2D1::ColorF(pal.accentText.r, pal.accentText.g, pal.accentText.b, 0.92f));
            for (const auto& g : m_activeSnapGuides) {
                if (g.vertical) {
                    const float gx = ox + g.canvasPos * sc;
                    m_rt->DrawLine(D2D1::Point2F(gx, oy + g.spanStart * sc),
                                   D2D1::Point2F(gx, oy + g.spanEnd * sc), br.Get(), 1.5f * s);
                } else {
                    const float gy = oy + g.canvasPos * sc;
                    m_rt->DrawLine(D2D1::Point2F(ox + g.spanStart * sc, gy),
                                   D2D1::Point2F(ox + g.spanEnd * sc, gy), br.Get(), 1.5f * s);
                }
            }
        }

        // 卡片高亮与悬停微操作条（左转/右转/删除 + 自由画布缩放柄）
        m_tileHoverAction = {};
        const int activeIdx = (m_hoverTile >= 0) ? m_hoverTile : m_selectedTile;
        for (int i = 0; i < tileCount; ++i) {
            const auto& r = m_layout.tileRects[static_cast<size_t>(i)];
            const D2D1_RECT_F tr = D2D1::RectF(ox + r.x * sc, oy + r.y * sc,
                                               ox + (r.x + r.width) * sc, oy + (r.y + r.height) * sc);
            const bool isDropTarget = m_draggingTile && m_opts.mode != CollageLayoutMode::Freeform &&
                                      m_dragHoverTile == i && m_dragSrcTile != i;
            if (isDropTarget || i == m_selectedTile || i == m_hoverTile) {
                br->SetColor(isDropTarget ? pal.accentText : D2D1::ColorF(pal.accentText.r, pal.accentText.g, pal.accentText.b, i == m_selectedTile ? 0.95f : 0.65f));
                m_rt->DrawRectangle(tr, br.Get(), isDropTarget ? 2.5f * s : 1.8f * s);
            }
            if (i == activeIdx && !m_draggingTile && !m_resizingFreeTile) {
                m_tileHoverAction.tileIndex = i;
                const float ab = 22.0f * s;
                const float padIn = 6.0f * s;
                const float topY = tr.top + padIn;
                const float rightX = tr.right - padIn;
                m_tileHoverAction.removeRect = D2D1::RectF(rightX - ab, topY, rightX, topY + ab);
                m_tileHoverAction.rotRightRect = D2D1::RectF(rightX - ab * 2 - 4 * s, topY, rightX - ab - 4 * s, topY + ab);
                m_tileHoverAction.rotLeftRect = D2D1::RectF(rightX - ab * 3 - 8 * s, topY, rightX - ab * 2 - 8 * s, topY + ab);

                auto drawMiniBtn = [&](const D2D1_RECT_F& rc, const wchar_t* glyph, bool hot, bool danger) {
                    br->SetColor(hot ? (danger ? D2D1::ColorF(0.88f, 0.22f, 0.25f, 0.95f) : pal.accentText)
                                     : D2D1::ColorF(0.08f, 0.10f, 0.14f, 0.78f));
                    m_rt->FillRoundedRectangle(D2D1::RoundedRect(rc, 5 * s, 5 * s), br.Get());
                    br->SetColor(D2D1::ColorF(1, 1, 1, 1));
                    if (m_captionFmt) m_rt->DrawTextW(glyph, static_cast<UINT32>(wcslen(glyph)), m_captionFmt.Get(), rc, br.Get());
                };
                drawMiniBtn(m_tileHoverAction.rotLeftRect, L"↺", m_hoverTileAction == 1, false);
                drawMiniBtn(m_tileHoverAction.rotRightRect, L"↻", m_hoverTileAction == 2, false);
                if (m_tiles.size() > 1) {
                    drawMiniBtn(m_tileHoverAction.removeRect, L"×", m_hoverTileAction == 3, true);
                } else {
                    m_tileHoverAction.removeRect = {};
                }
                if (m_opts.mode == CollageLayoutMode::Freeform) {
                    const float hs = 12.0f * s;
                    m_tileHoverAction.freeResizeRect = D2D1::RectF(tr.right - hs, tr.bottom - hs, tr.right + 2 * s, tr.bottom + 2 * s);
                    br->SetColor(D2D1::ColorF(1, 1, 1, 1));
                    m_rt->FillEllipse(D2D1::Ellipse(D2D1::Point2F(tr.right, tr.bottom), 6.0f * s, 6.0f * s), br.Get());
                    br->SetColor(pal.accentText);
                    m_rt->DrawEllipse(D2D1::Ellipse(D2D1::Point2F(tr.right, tr.bottom), 6.0f * s, 6.0f * s), br.Get(), 2.0f * s);
                }
            }
        }
        m_rt->PopAxisAlignedClip();
    }

    // ── 渲染全部按钮胶囊 ────────────────────────────────────────────────────
    for (const auto& btn : m_buttons) {
        const bool hover = (m_hoverButtonId == btn.id);
        if (btn.colorSwatch >= 0) {
            const float cx = (btn.rect.left + btn.rect.right) * 0.5f;
            const float cy = (btn.rect.top + btn.rect.bottom) * 0.5f;
            const float r = (btn.rect.right - btn.rect.left) * 0.5f;
            br->SetColor(swatchColorForBg(btn.colorSwatch));
            m_rt->FillEllipse(D2D1::Ellipse(D2D1::Point2F(cx, cy), r - 1.5f * s, r - 1.5f * s), br.Get());
            br->SetColor(btn.active ? pal.accentText : borderCol);
            m_rt->DrawEllipse(D2D1::Ellipse(D2D1::Point2F(cx, cy), r, r), br.Get(), btn.active ? 2.0f * s : 1.0f * s);
            continue;
        }
        const float rad = 7.0f * s;
        if (btn.primary) {
            FloatingGlassBar::drawButtonPill(m_rt.Get(), btn.rect, rad, hover, false, false, true, 1.0f, dark);
            br->SetColor(pal.onAccent);
        } else if (btn.active || btn.accentOutline) {
            FloatingGlassBar::drawButtonPill(m_rt.Get(), btn.rect, rad, hover, true, false, false, 1.0f, dark);
            br->SetColor(pal.accentText);
        } else {
            const bool isClose = (btn.id == kBtnWinClose);
            if (isClose && hover) {
                FloatingGlassBar::drawButtonPill(m_rt.Get(), btn.rect, rad, true, false, true, false, 1.0f, dark);
                br->SetColor(pal.dangerText);
            } else {
                FloatingGlassBar::drawButtonPill(m_rt.Get(), btn.rect, rad, hover, false, false, false, 1.0f, dark);
                if (!hover) {
                    br->SetColor(borderCol);
                    m_rt->DrawRoundedRectangle(D2D1::RoundedRect(btn.rect, rad, rad), br.Get(), 0.85f);
                }
                br->SetColor(textMain);
            }
        }
        if (m_bodyFmt && !btn.label.empty()) {
            m_rt->DrawTextW(btn.label.c_str(), static_cast<UINT32>(btn.label.size()),
                            m_bodyFmt.Get(), btn.rect, br.Get(), D2D1_DRAW_TEXT_OPTIONS_CLIP);
        }
    }

    // 底部轻提示（自由画布/拖拽指引）
    const std::wstring tipStr = (m_opts.mode == CollageLayoutMode::Freeform)
        ? core::trWCstrFor(zh, L"拖拽卡片自由摆放 · 拖右下角圆点缩放 · 滚轮缩放预览", L"Drag tiles freely · Corner handle scales · Wheel zooms")
        : core::trWCstrFor(zh, L"拖拽卡片换序 · 支持拖入本地图片或 Ctrl+V 粘贴", L"Drag tiles to reorder · Drop images or Ctrl+V to paste");
    br->SetColor(textMuted);
    if (m_captionFmt && rx - lx > 140.0f * s) {
        m_rt->DrawTextW(tipStr.c_str(), static_cast<UINT32>(tipStr.size()), m_captionFmt.Get(),
                        D2D1::RectF(lx + 100.0f * s, m_footerRect.top, rx - 8.0f * s, m_footerRect.bottom),
                        br.Get(), D2D1_DRAW_TEXT_OPTIONS_CLIP);
    }

    if (m_rt->EndDraw() == D2DERR_RECREATE_TARGET) {
        discardDeviceResources();
    }
}

LRESULT CALLBACK CollageEditorWindow::staticWndProc(HWND hwnd, UINT msg, WPARAM wParam, LPARAM lParam) {
    CollageEditorWindow* self = nullptr;
    if (msg == WM_NCCREATE) {
        auto* cs = reinterpret_cast<CREATESTRUCTW*>(lParam);
        self = static_cast<CollageEditorWindow*>(cs->lpCreateParams);
        SetWindowLongPtrW(hwnd, GWLP_USERDATA, reinterpret_cast<LONG_PTR>(self));
    } else {
        self = reinterpret_cast<CollageEditorWindow*>(GetWindowLongPtrW(hwnd, GWLP_USERDATA));
    }
    return self ? self->handleMessage(hwnd, msg, wParam, lParam) : DefWindowProcW(hwnd, msg, wParam, lParam);
}

LRESULT CollageEditorWindow::handleMessage(HWND hwnd, UINT msg, WPARAM wParam, LPARAM lParam) {
    if (tools3000::ui::KeyboardPipeline::filterWindowMessage(hwnd, msg, wParam, lParam)) return 0;
    LRESULT ncRes = 0;
    if (core::WinUtils::handleFramelessNonClientMessage(hwnd, msg, wParam, lParam, ncRes)) return ncRes;

    switch (msg) {
        case WM_TIMER: {
            if (wParam == kTimerAddCapture) {
                KillTimer(hwnd, kTimerAddCapture);
                CaptureOptions opts{};
                opts.copyToClipboard = false;
                opts.saveToFile = false;
                opts.recordHistory = false;
                opts.afterSelectionAction = "toolbar";
                opts.showShortcutHints = core::ConfigManager::instance().get<bool>("/capture/showShortcutHints", true);
                opts.onImageCaptured = [](const cv::Mat& img, const CaptureRegion&) {
                    cv::Mat copy = img.clone();
                    core::MainThreadDispatcher::instance().postDeferred([copy = std::move(copy)]() mutable {
                        CollageEditorWindow::instance().appendImages({std::move(copy)});
                    });
                };
                ScreenCapture::instance().startCapture(opts);
                SetTimer(hwnd, kTimerWatchCaptureReturn, 250, nullptr);
                return 0;
            }
            if (wParam == kTimerWatchCaptureReturn) {
                if (!m_waitingCaptureReturn) {
                    KillTimer(hwnd, kTimerWatchCaptureReturn);
                    return 0;
                }
                if (!ScreenCapture::instance().isCapturing() && !CaptureOverlay::instance().isOverlayVisible()) {
                    m_waitingCaptureReturn = false;
                    KillTimer(hwnd, kTimerWatchCaptureReturn);
                    ShowWindow(hwnd, SW_SHOW);
                    SetForegroundWindow(hwnd);
                    invalidate();
                }
                return 0;
            }
            return 0;
        }
        case WM_NCCALCSIZE:
            return 0;
        case WM_ERASEBKGND:
            return 1;
        case WM_GETMINMAXINFO: {
            auto* mmi = reinterpret_cast<MINMAXINFO*>(lParam);
            mmi->ptMinTrackSize.x = static_cast<LONG>(std::lround(kMinWinDipW * m_scale));
            mmi->ptMinTrackSize.y = static_cast<LONG>(std::lround(kMinWinDipH * m_scale));
            return 0;
        }
        case WM_SIZE: {
            const int nw = LOWORD(lParam);
            const int nh = HIWORD(lParam);
            if (nw > 0 && nh > 0) {
                if (m_backdropCache.valid) {
                    const int capW = static_cast<int>(m_backdropCache.capturedScreenRect.right - m_backdropCache.capturedScreenRect.left);
                    const int capH = static_cast<int>(m_backdropCache.capturedScreenRect.bottom - m_backdropCache.capturedScreenRect.top);
                    if (std::abs(capW - nw) > 2 || std::abs(capH - nh) > 2) {
                        m_backdropCache.reset();
                    }
                }
                core::WinUtils::applyUniversalRoundedCorners(
                    hwnd, nw, nh, IsZoomed(hwnd) ? 0 : static_cast<int>(std::lround(10.0f * m_scale)));
                invalidate();
            }
            return 0;
        }
        case WM_EXITSIZEMOVE: {
            if (m_backdropCache.valid) {
                RECT winRc{};
                if (!GetWindowRect(hwnd, &winRc) ||
                    winRc.left != m_backdropCache.capturedScreenRect.left ||
                    winRc.top != m_backdropCache.capturedScreenRect.top ||
                    winRc.right != m_backdropCache.capturedScreenRect.right ||
                    winRc.bottom != m_backdropCache.capturedScreenRect.bottom) {
                    m_backdropCache.reset();
                }
            }
            invalidate();
            return 0;
        }
        case WM_DPICHANGED: {
            const unsigned dpi = HIWORD(wParam);
            const auto* suggested = reinterpret_cast<const RECT*>(lParam);
            HMONITOR mon = suggested ? MonitorFromRect(suggested, MONITOR_DEFAULTTONEAREST) : MonitorFromWindow(hwnd, MONITOR_DEFAULTTONEAREST);
            m_scale = core::WinUtils::getUiScaleForDpi(dpi, mon);
            if (suggested) {
                SetWindowPos(hwnd, nullptr, suggested->left, suggested->top,
                             suggested->right - suggested->left, suggested->bottom - suggested->top,
                             SWP_NOZORDER | SWP_NOACTIVATE);
            }
            invalidate();
            return 0;
        }
        case WM_NCHITTEST: {
            POINT pt{GET_X_LPARAM(lParam), GET_Y_LPARAM(lParam)};
            RECT wr{};
            GetWindowRect(hwnd, &wr);
            const int border = static_cast<int>(std::lround(6.0f * m_scale));
            if (!IsZoomed(hwnd)) {
                const bool left = pt.x < wr.left + border;
                const bool right = pt.x >= wr.right - border;
                const bool top = pt.y < wr.top + border;
                const bool bottom = pt.y >= wr.bottom - border;
                if (top && left) return HTTOPLEFT;
                if (top && right) return HTTOPRIGHT;
                if (bottom && left) return HTBOTTOMLEFT;
                if (bottom && right) return HTBOTTOMRIGHT;
                if (left) return HTLEFT;
                if (right) return HTRIGHT;
                if (top) return HTTOP;
                if (bottom) return HTBOTTOM;
            }
            POINT cpt = pt;
            ScreenToClient(hwnd, &cpt);
            if (ptInRectF(m_headerRect, static_cast<float>(cpt.x), static_cast<float>(cpt.y))) {
                for (const auto& b : m_buttons) {
                    if (ptInRectF(b.rect, static_cast<float>(cpt.x), static_cast<float>(cpt.y))) return HTCLIENT;
                }
                return HTCAPTION;
            }
            return HTCLIENT;
        }
        case WM_PAINT: {
            PAINTSTRUCT ps{};
            BeginPaint(hwnd, &ps);
            render();
            EndPaint(hwnd, &ps);
            return 0;
        }
        case WM_DROPFILES: {
            HDROP drop = reinterpret_cast<HDROP>(wParam);
            const UINT cnt = DragQueryFileW(drop, 0xFFFFFFFF, nullptr, 0);
            std::vector<cv::Mat> loaded;
            for (UINT i = 0; i < cnt && loaded.size() < CollageLayoutEngine::kMaxTiles; ++i) {
                wchar_t pathBuf[MAX_PATH * 2]{};
                if (DragQueryFileW(drop, i, pathBuf, static_cast<UINT>(std::size(pathBuf))) > 0) {
                    FILE* fp = _wfopen(pathBuf, L"rb");
                    if (!fp) continue;
                    fseek(fp, 0, SEEK_END);
                    const long sz = ftell(fp);
                    fseek(fp, 0, SEEK_SET);
                    if (sz > 0 && sz < 64 * 1024 * 1024) {
                        std::vector<uchar> bytes(static_cast<size_t>(sz));
                        fread(bytes.data(), 1, bytes.size(), fp);
                        cv::Mat decoded = cv::imdecode(bytes, cv::IMREAD_UNCHANGED);
                        if (!decoded.empty()) loaded.push_back(std::move(decoded));
                    }
                    fclose(fp);
                }
            }
            DragFinish(drop);
            if (!loaded.empty()) appendImages(std::move(loaded));
            return 0;
        }
        case WM_MOUSEWHEEL: {
            const int delta = GET_WHEEL_DELTA_WPARAM(wParam);
            const float factor = (delta > 0) ? 1.12f : (1.0f / 1.12f);
            m_viewZoom = std::clamp(m_viewZoom * factor, 0.25f, 4.0f);
            invalidate();
            return 0;
        }
        case WM_LBUTTONDBLCLK: {
            POINT pt{GET_X_LPARAM(lParam), GET_Y_LPARAM(lParam)};
            if (ptInRectF(m_stageRect, static_cast<float>(pt.x), static_cast<float>(pt.y))) {
                m_viewZoom = 1.0f;
                m_viewPanX = 0.0f;
                m_viewPanY = 0.0f;
                invalidate();
            }
            return 0;
        }
        case WM_MBUTTONDOWN:
        case WM_RBUTTONDOWN: {
            POINT pt{GET_X_LPARAM(lParam), GET_Y_LPARAM(lParam)};
            if (ptInRectF(m_stageRect, static_cast<float>(pt.x), static_cast<float>(pt.y))) {
                m_panning = true;
                m_panStartCursor = pt;
                m_panStartX = m_viewPanX;
                m_panStartY = m_viewPanY;
                SetCapture(hwnd);
            }
            return 0;
        }
        case WM_MBUTTONUP:
        case WM_RBUTTONUP:
            if (m_panning) {
                m_panning = false;
                if (GetCapture() == hwnd) ReleaseCapture();
            }
            return 0;
        case WM_LBUTTONDOWN: {
            POINT pt{GET_X_LPARAM(lParam), GET_Y_LPARAM(lParam)};
            const float fx = static_cast<float>(pt.x);
            const float fy = static_cast<float>(pt.y);
            for (const auto& btn : m_buttons) {
                if (ptInRectF(btn.rect, fx, fy)) {
                    handleButtonClick(btn.id);
                    return 0;
                }
            }
            if (m_tileHoverAction.tileIndex >= 0 &&
                m_tileHoverAction.tileIndex < static_cast<int>(m_tiles.size())) {
                const int ti = m_tileHoverAction.tileIndex;
                if (ptInRectF(m_tileHoverAction.rotLeftRect, fx, fy)) {
                    m_tiles[static_cast<size_t>(ti)].rotationQuarter = (m_tiles[static_cast<size_t>(ti)].rotationQuarter + 3) % 4;
                    m_layoutDirty = true;
                    refreshLayoutOnly();
                    invalidate();
                    return 0;
                }
                if (ptInRectF(m_tileHoverAction.rotRightRect, fx, fy)) {
                    m_tiles[static_cast<size_t>(ti)].rotationQuarter = (m_tiles[static_cast<size_t>(ti)].rotationQuarter + 1) % 4;
                    m_layoutDirty = true;
                    refreshLayoutOnly();
                    invalidate();
                    return 0;
                }
                if (m_tiles.size() > 1 && ptInRectF(m_tileHoverAction.removeRect, fx, fy)) {
                    m_tiles.erase(m_tiles.begin() + ti);
                    if (ti < static_cast<int>(m_tileGpuCache.size())) {
                        m_tileGpuCache.erase(m_tileGpuCache.begin() + ti);
                    }
                    m_selectedTile = -1;
                    m_hoverTile = -1;
                    m_layoutDirty = true;
                    refreshLayoutOnly();
                    invalidate();
                    return 0;
                }
                if (m_opts.mode == CollageLayoutMode::Freeform &&
                    ptInRectF(m_tileHoverAction.freeResizeRect, fx, fy)) {
                    m_selectedTile = ti;
                    m_resizingFreeTile = true;
                    m_dragOrigFreeScale = m_tiles[static_cast<size_t>(ti)].freeScale;
                    beginLockedFreeformInteraction(ti, pt);
                    SetCapture(hwnd);
                    return 0;
                }
            }
            const int hit = hitTestTile(pt, m_stageRect);
            m_selectedTile = hit;
            if (hit >= 0) {
                m_draggingTile = true;
                m_dragSrcTile = hit;
                m_dragHoverTile = hit;
                m_dragStartClient = pt;
                m_dragOrigFreeX = m_tiles[static_cast<size_t>(hit)].freeX;
                m_dragOrigFreeY = m_tiles[static_cast<size_t>(hit)].freeY;
                if (m_opts.mode == CollageLayoutMode::Freeform) {
                    beginLockedFreeformInteraction(hit, pt);
                }
                SetCapture(hwnd);
            }
            invalidate();
            return 0;
        }
        case WM_MOUSEMOVE: {
            POINT pt{GET_X_LPARAM(lParam), GET_Y_LPARAM(lParam)};
            if (m_panning) {
                m_viewPanX = m_panStartX + static_cast<float>(pt.x - m_panStartCursor.x);
                m_viewPanY = m_panStartY + static_cast<float>(pt.y - m_panStartCursor.y);
                invalidate();
                return 0;
            }
            if (m_resizingFreeTile && m_dragSrcTile >= 0 && m_dragSrcTile < static_cast<int>(m_tiles.size())) {
                const float effScale = static_cast<float>(m_lockedScale * m_lockedDownScale);
                const float dxFree = static_cast<float>(pt.x - m_dragStartClient.x) / (std::max)(0.05f, effScale);
                auto& tile = m_tiles[static_cast<size_t>(m_dragSrcTile)];
                const cv::Size baseSz = CollageLayoutEngine::rotatedSize(tile);
                const float deltaScale = dxFree / static_cast<float>((std::max)(32, baseSz.width));
                tile.freeScale = std::clamp(m_dragOrigFreeScale + deltaScale, 0.15f, 3.0f);
                if (static_cast<size_t>(m_dragSrcTile) < m_layout.tileRects.size()) {
                    const float ds = static_cast<float>(m_lockedDownScale);
                    const int newW = (std::max)(16, static_cast<int>(std::lround(static_cast<float>(baseSz.width) * tile.freeScale * ds)));
                    const int newH = (std::max)(16, static_cast<int>(std::lround(static_cast<float>(baseSz.height) * tile.freeScale * ds)));
                    m_layout.tileRects[static_cast<size_t>(m_dragSrcTile)].width = newW;
                    m_layout.tileRects[static_cast<size_t>(m_dragSrcTile)].height = newH;
                }
                invalidate();
                return 0;
            }
            if (m_draggingTile && m_dragSrcTile >= 0 && m_dragSrcTile < static_cast<int>(m_tiles.size())) {
                if (m_opts.mode == CollageLayoutMode::Freeform) {
                    const float effScale = static_cast<float>(m_lockedScale * m_lockedDownScale);
                    auto& tile = m_tiles[static_cast<size_t>(m_dragSrcTile)];
                    float nextX = m_dragOrigFreeX + static_cast<float>(pt.x - m_dragStartClient.x) / (std::max)(0.05f, effScale);
                    float nextY = m_dragOrigFreeY + static_cast<float>(pt.y - m_dragStartClient.y) / (std::max)(0.05f, effScale);
                    const cv::Size baseSz = CollageLayoutEngine::rotatedSize(tile);
                    const float tileW = static_cast<float>(baseSz.width) * std::clamp(tile.freeScale, 0.15f, 3.0f);
                    const float tileH = static_cast<float>(baseSz.height) * std::clamp(tile.freeScale, 0.15f, 3.0f);
                    const bool altDown = (GetKeyState(VK_MENU) & 0x8000) != 0;
                    if (!altDown && m_layout.tileRects.size() == m_tiles.size()) {
                        const float snapThreshCanvas = (8.0f * m_scale) / (std::max)(0.05f, m_lockedScale);
                        const auto snap = CollageLayoutEngine::snapFreeformPosition(
                            nextX, nextY, tileW, tileH, m_dragSrcTile, m_layout.tileRects,
                            m_lockedFreeShiftX, m_lockedFreeShiftY, m_lockedDownScale, m_opts.gapPx, snapThreshCanvas);
                        nextX = snap.x;
                        nextY = snap.y;
                        m_activeSnapGuides = snap.guides;
                    } else {
                        m_activeSnapGuides.clear();
                    }
                    tile.freeX = nextX;
                    tile.freeY = nextY;
                    if (static_cast<size_t>(m_dragSrcTile) < m_layout.tileRects.size()) {
                        const float ds = static_cast<float>(m_lockedDownScale);
                        auto& rc = m_layout.tileRects[static_cast<size_t>(m_dragSrcTile)];
                        rc.x = static_cast<int>(std::lround((tile.freeX + static_cast<float>(m_lockedFreeShiftX)) * ds));
                        rc.y = static_cast<int>(std::lround((tile.freeY + static_cast<float>(m_lockedFreeShiftY)) * ds));
                    }
                    invalidate();
                } else {
                    const int nh = hitTestTile(pt, m_stageRect);
                    if (nh >= 0 && nh != m_dragHoverTile) {
                        m_dragHoverTile = nh;
                        invalidate();
                    }
                }
                return 0;
            }
            const float fx = static_cast<float>(pt.x);
            const float fy = static_cast<float>(pt.y);
            int nextBtn = -1;
            for (const auto& b : m_buttons) {
                if (ptInRectF(b.rect, fx, fy)) { nextBtn = b.id; break; }
            }
            int nextAction = 0;
            if (m_tileHoverAction.tileIndex >= 0) {
                if (ptInRectF(m_tileHoverAction.rotLeftRect, fx, fy)) nextAction = 1;
                else if (ptInRectF(m_tileHoverAction.rotRightRect, fx, fy)) nextAction = 2;
                else if (ptInRectF(m_tileHoverAction.removeRect, fx, fy)) nextAction = 3;
                else if (ptInRectF(m_tileHoverAction.freeResizeRect, fx, fy)) nextAction = 4;
            }
            const int nextTile = (nextAction != 0) ? m_tileHoverAction.tileIndex : hitTestTile(pt, m_stageRect);
            if (nextBtn != m_hoverButtonId || nextTile != m_hoverTile || nextAction != m_hoverTileAction) {
                m_hoverButtonId = nextBtn;
                m_hoverTile = nextTile;
                m_hoverTileAction = nextAction;
                invalidate();
            }
            return 0;
        }
        case WM_CAPTURECHANGED: {
            if (m_resizingFreeTile || m_draggingTile) {
                m_resizingFreeTile = false;
                m_draggingTile = false;
                endLockedFreeformInteraction(m_opts.mode == CollageLayoutMode::Freeform);
                m_dragSrcTile = -1;
                m_dragHoverTile = -1;
                invalidate();
            }
            m_panning = false;
            return 0;
        }
        case WM_LBUTTONUP: {
            if (m_resizingFreeTile) {
                m_resizingFreeTile = false;
                if (GetCapture() == hwnd) ReleaseCapture();
                endLockedFreeformInteraction(true);
                m_dragSrcTile = -1;
                invalidate();
                return 0;
            }
            if (m_draggingTile) {
                m_draggingTile = false;
                if (GetCapture() == hwnd) ReleaseCapture();
                if (m_opts.mode == CollageLayoutMode::Freeform) {
                    endLockedFreeformInteraction(true);
                } else if (m_dragSrcTile >= 0 && m_dragHoverTile >= 0 &&
                    m_dragSrcTile != m_dragHoverTile &&
                    m_dragSrcTile < static_cast<int>(m_tiles.size()) &&
                    m_dragHoverTile < static_cast<int>(m_tiles.size())) {
                    auto moved = std::move(m_tiles[static_cast<size_t>(m_dragSrcTile)]);
                    m_tiles.erase(m_tiles.begin() + m_dragSrcTile);
                    m_tiles.insert(m_tiles.begin() + m_dragHoverTile, std::move(moved));
                    if (m_tileGpuCache.size() == m_tiles.size()) {
                        auto movedCache = std::move(m_tileGpuCache[static_cast<size_t>(m_dragSrcTile)]);
                        m_tileGpuCache.erase(m_tileGpuCache.begin() + m_dragSrcTile);
                        m_tileGpuCache.insert(m_tileGpuCache.begin() + m_dragHoverTile, std::move(movedCache));
                    }
                    m_selectedTile = m_dragHoverTile;
                    m_layoutDirty = true;
                    refreshLayoutOnly();
                }
                m_dragSrcTile = -1;
                m_dragHoverTile = -1;
                invalidate();
                return 0;
            }
            return 0;
        }
        case WM_SETCURSOR: {
            if (LOWORD(lParam) == HTCLIENT) {
                if (m_hoverTileAction == 4 || m_resizingFreeTile) {
                    SetCursor(LoadCursorW(nullptr, IDC_SIZENWSE));
                } else if (m_hoverButtonId >= 0 || m_hoverTileAction > 0) {
                    SetCursor(LoadCursorW(nullptr, IDC_HAND));
                } else if (m_hoverTile >= 0 || m_draggingTile) {
                    SetCursor(LoadCursorW(nullptr, IDC_SIZEALL));
                } else {
                    SetCursor(LoadCursorW(nullptr, IDC_ARROW));
                }
                return TRUE;
            }
            break;
        }
        case WM_KEYDOWN: {
            const bool ctrl = (GetKeyState(VK_CONTROL) & 0x8000) != 0;
            if (wParam == VK_ESCAPE) { close(); return 0; }
            if (ctrl && wParam == 'V') { actionPasteClipboard(); return 0; }
            if (ctrl && wParam == 'C') { actionCopyAndClose(); return 0; }
            if (ctrl && wParam == 'S') { actionSaveAs(); return 0; }
            if (ctrl && wParam == 'T') { actionPinToDesktop(); return 0; }
            if (ctrl && wParam == 'E') { actionEnterMarkupEdit(); return 0; }
            if (wParam == VK_DELETE && m_selectedTile >= 0 && m_selectedTile < static_cast<int>(m_tiles.size()) && m_tiles.size() > 1) {
                m_tiles.erase(m_tiles.begin() + m_selectedTile);
                if (m_selectedTile < static_cast<int>(m_tileGpuCache.size())) {
                    m_tileGpuCache.erase(m_tileGpuCache.begin() + m_selectedTile);
                }
                m_selectedTile = -1;
                m_layoutDirty = true;
                refreshLayoutOnly();
                invalidate();
                return 0;
            }
            return 0;
        }
        case WM_CLOSE:
            close();
            return 0;
        default:
            break;
    }
    return DefWindowProcW(hwnd, msg, wParam, lParam);
}

}  // namespace tools3000::capture

// ─────────────────────────────────────────────────────────────────────────────
// ClipboardHoverPreviewWindow.cpp — 剪贴板卡片窗外无焦点悬停放大预览浮窗实现 (#160)
// ─────────────────────────────────────────────────────────────────────────────

#include "ui/ClipboardHoverPreviewWindow.h"
#include "ui/ClipboardPopupPolicy.h"

#include "clipboard/ClipboardManager.h"
#include "core/config/ConfigManager.h"
#include "core/i18n/UiI18n.h"
#include "core/logger/Logger.h"
#include "core/stats/StatsManager.h"
#include "core/utils/DpiUtils.h"
#include "core/events/MainThreadDispatcher.h"
#include "core/utils/OutOfProcessFileDialog.h"
#include "core/utils/ThemeUtils.h"
#include "core/utils/WinUtils.h"

#include <d2d1.h>
#include "core/utils/SharedGpuContext.h"
#include <dwmapi.h>
#include <dwrite.h>
#include <shellapi.h>
#include <shlwapi.h>
#include <wincodec.h>
#include <wrl/client.h>

#pragma comment(lib, "shlwapi.lib")

#include <algorithm>
#include <cmath>
#include <filesystem>
#include <sstream>
#include <thread>
#include <vector>

using Microsoft::WRL::ComPtr;

namespace tools3000::ui {

namespace {

constexpr const wchar_t* kHoverPreviewWindowClass = L"Tools3000_ClipboardHoverPreviewWnd";
constexpr size_t kMaxPreviewTextBytes = 2400;
constexpr int kMaxPreviewTextLines = 24;
constexpr int kMaxPreviewFileRows = 14;
constexpr int kMaxZOrderOcclusionScan = 256;
constexpr UINT_PTR kWatchdogTimerId = 0x5433;
constexpr UINT kWatchdogIntervalMs = 180;

LRESULT CALLBACK hoverPreviewWndProc(HWND hwnd, UINT msg, WPARAM wParam, LPARAM lParam) {
    if (msg == WM_MOUSEACTIVATE) {
        return MA_NOACTIVATE;
    }
    if (msg == WM_NCHITTEST) {
        return HTTRANSPARENT;
    }
    if (msg == WM_TIMER && wParam == kWatchdogTimerId) {
        ClipboardHoverPreviewWindow::instance().onWatchdogTimer();
        return 0;
    }
    return DefWindowProcW(hwnd, msg, wParam, lParam);
}

void ensureHoverPreviewClassRegistered() {
    static bool s_registered = false;
    if (s_registered) return;
    WNDCLASSEXW wc{};
    wc.cbSize = sizeof(wc);
    wc.lpfnWndProc = hoverPreviewWndProc;
    wc.hInstance = GetModuleHandleW(nullptr);
    wc.lpszClassName = kHoverPreviewWindowClass;
    RegisterClassExW(&wc);
    s_registered = true;
}

std::string truncateUtf8Safe(std::string_view input, size_t maxBytes) {
    if (input.size() <= maxBytes) {
        return std::string(input);
    }
    size_t cut = maxBytes;
    while (cut > 0 && (static_cast<unsigned char>(input[cut]) & 0xC0u) == 0x80u) {
        --cut;
    }
    std::string out(input.substr(0, cut));
    out.append("...");
    return out;
}

std::wstring buildPreviewTextSnippet(
    const std::string& utf8,
    int& outTotalLines,
    size_t& outCharCount) {
    outTotalLines = 1;
    outCharCount = 0;
    for (size_t i = 0; i < utf8.size(); ++i) {
        const unsigned char c = static_cast<unsigned char>(utf8[i]);
        if (c == '\n') ++outTotalLines;
        if ((c & 0xC0u) != 0x80u) ++outCharCount;
    }

    const std::string bounded = truncateUtf8Safe(utf8, kMaxPreviewTextBytes);
    std::string trimmed;
    trimmed.reserve(bounded.size() + 8);
    int lines = 0;
    for (size_t i = 0; i < bounded.size(); ++i) {
        const char ch = bounded[i];
        if (ch == '\r') continue;
        if (ch == '\n') {
            ++lines;
            if (lines >= kMaxPreviewTextLines) {
                trimmed.append("\n...");
                break;
            }
        }
        trimmed.push_back(ch);
    }
    return tools3000::core::WinUtils::utf8ToWstring(trimmed);
}

std::vector<std::wstring> parseFilePathsFromText(const std::string& rawUtf8) {
    std::vector<std::wstring> out;
    std::istringstream iss(rawUtf8);
    std::string line;
    while (std::getline(iss, line)) {
        while (!line.empty() && (line.back() == '\r' || line.back() == ' ' || line.back() == '\t')) {
            line.pop_back();
        }
        size_t start = 0;
        while (start < line.size() && (line[start] == ' ' || line[start] == '\t')) {
            ++start;
        }
        if (start < line.size()) {
            out.push_back(tools3000::core::WinUtils::utf8ToWstring(line.substr(start)));
        }
    }
    return out;
}

std::wstring formatFileListPreviewBody(const std::vector<std::wstring>& paths) {
    std::wstring body;
    const int limit = (std::min)(static_cast<int>(paths.size()), kMaxPreviewFileRows);
    for (int i = 0; i < limit; ++i) {
        if (i > 0) body.push_back(L'\n');
        const std::filesystem::path p(paths[i]);
        std::wstring name = p.filename().wstring();
        if (name.empty()) name = paths[i];
        std::wstring parent = p.parent_path().wstring();
        body += std::to_wstring(i + 1) + L". " + name;
        if (!parent.empty()) {
            if (parent.size() > 42) {
                parent = L"..." + parent.substr(parent.size() - 39);
            }
            body += L"   [" + parent + L"]";
        }
    }
    if (static_cast<int>(paths.size()) > limit) {
        const std::wstring remainStr = std::to_wstring(static_cast<int>(paths.size()) - limit);
        body += L"\n";
        body += tools3000::core::UiI18n::trFmtW(
            L"... 另有 {0} 个文件",
            L"... +{0} more files",
            {remainStr});
    }
    return body;
}

struct DecodedHoverImage {
    HoverImageLayout layout{};
    int origW = 0;
    int origH = 0;
    std::vector<uint8_t> pbgra;
};

bool decodeImageForHoverPreviewWic(
    const std::filesystem::path& filePath,
    int maxBoxW,
    int maxBoxH,
    DecodedHoverImage& out) {
    const HRESULT hrCom = CoInitializeEx(nullptr, COINIT_MULTITHREADED);
    const bool needUninit = SUCCEEDED(hrCom);
    struct ComGuard {
        bool active;
        ~ComGuard() {
            if (active) CoUninitialize();
        }
    } comGuard{needUninit};

    ComPtr<IWICImagingFactory> factory;
    if (FAILED(CoCreateInstance(
            CLSID_WICImagingFactory, nullptr, CLSCTX_INPROC_SERVER, IID_PPV_ARGS(&factory)))) {
        return false;
    }

    ComPtr<IWICBitmapDecoder> decoder;
    if (FAILED(factory->CreateDecoderFromFilename(
            filePath.c_str(),
            nullptr,
            GENERIC_READ,
            WICDecodeMetadataCacheOnDemand,
            &decoder))) {
        return false;
    }

    ComPtr<IWICBitmapFrameDecode> frame;
    if (FAILED(decoder->GetFrame(0, &frame))) {
        return false;
    }

    UINT rawW = 0;
    UINT rawH = 0;
    if (FAILED(frame->GetSize(&rawW, &rawH)) || rawW == 0 || rawH == 0) {
        return false;
    }

    out.origW = static_cast<int>(rawW);
    out.origH = static_cast<int>(rawH);
    out.layout = ClipboardHoverPreviewPolicy::solveImageLayout(out.origW, out.origH, maxBoxW, maxBoxH);
    if (out.layout.dstW <= 0 || out.layout.dstH <= 0) {
        return false;
    }

    ComPtr<IWICBitmapSource> source = frame;

    // 超长竖图先按顶部首屏裁切，避免为 20000px 长截图申请巨量中间缩放缓冲
    if (out.layout.kind == HoverImageLayoutKind::LongVerticalTopCrop &&
        out.layout.srcCropH < out.origH) {
        ComPtr<IWICBitmapClipper> clipper;
        if (SUCCEEDED(factory->CreateBitmapClipper(&clipper))) {
            WICRect clipRc{0, 0, out.layout.srcCropW, out.layout.srcCropH};
            if (SUCCEEDED(clipper->Initialize(source.Get(), &clipRc))) {
                source = clipper;
            }
        }
    }

    if (out.layout.dstW != out.layout.srcCropW || out.layout.dstH != out.layout.srcCropH) {
        ComPtr<IWICBitmapScaler> scaler;
        if (FAILED(factory->CreateBitmapScaler(&scaler)) ||
            FAILED(scaler->Initialize(
                source.Get(),
                static_cast<UINT>(out.layout.dstW),
                static_cast<UINT>(out.layout.dstH),
                WICBitmapInterpolationModeFant))) {
            return false;
        }
        source = scaler;
    }

    ComPtr<IWICFormatConverter> converter;
    if (FAILED(factory->CreateFormatConverter(&converter)) ||
        FAILED(converter->Initialize(
            source.Get(),
            GUID_WICPixelFormat32bppPBGRA,
            WICBitmapDitherTypeNone,
            nullptr,
            0.0,
            WICBitmapPaletteTypeCustom))) {
        return false;
    }

    const UINT stride = static_cast<UINT>(out.layout.dstW) * 4u;
    const size_t totalBytes = static_cast<size_t>(stride) * static_cast<size_t>(out.layout.dstH);
    // 扩大至 64 MiB 安全上限以适配 4K/超宽屏动态大视口悬停预览
    if (totalBytes == 0 || totalBytes > 64u * 1024u * 1024u) {
        return false;
    }
    out.pbgra.resize(totalBytes);
    if (FAILED(converter->CopyPixels(nullptr, stride, static_cast<UINT>(totalBytes), out.pbgra.data()))) {
        out.pbgra.clear();
        return false;
    }
    return true;
}

template <typename DrawFn>
bool commitLayeredD2dSurface(
    ID2D1Factory* factory,
    HWND hwnd,
    const RECT& screenRect,
    DrawFn&& drawFn) {
    const int width = screenRect.right - screenRect.left;
    const int height = screenRect.bottom - screenRect.top;
    if (!factory || !hwnd || width <= 0 || height <= 0) {
        return false;
    }

    HDC memDc = CreateCompatibleDC(nullptr);
    if (!memDc) return false;

    BITMAPINFO bmi{};
    bmi.bmiHeader.biSize = sizeof(BITMAPINFOHEADER);
    bmi.bmiHeader.biWidth = width;
    bmi.bmiHeader.biHeight = -height;
    bmi.bmiHeader.biPlanes = 1;
    bmi.bmiHeader.biBitCount = 32;
    bmi.bmiHeader.biCompression = BI_RGB;

    void* bits = nullptr;
    HBITMAP dib = CreateDIBSection(memDc, &bmi, DIB_RGB_COLORS, &bits, nullptr, 0);
    if (!dib) {
        DeleteDC(memDc);
        return false;
    }

    HGDIOBJ oldObj = SelectObject(memDc, dib);
    bool ok = false;

    D2D1_RENDER_TARGET_PROPERTIES props = D2D1::RenderTargetProperties(
        D2D1_RENDER_TARGET_TYPE_DEFAULT,
        D2D1::PixelFormat(DXGI_FORMAT_B8G8R8A8_UNORM, D2D1_ALPHA_MODE_PREMULTIPLIED),
        96.0f,
        96.0f);

    ComPtr<ID2D1DCRenderTarget> dcRt;
    if (SUCCEEDED(factory->CreateDCRenderTarget(&props, &dcRt))) {
        RECT bindRc{0, 0, width, height};
        if (SUCCEEDED(dcRt->BindDC(memDc, &bindRc))) {
            dcRt->SetTextAntialiasMode(D2D1_TEXT_ANTIALIAS_MODE_GRAYSCALE);
            dcRt->BeginDraw();
            dcRt->Clear(D2D1::ColorF(0.0f, 0.0f, 0.0f, 0.0f));
            drawFn(dcRt.Get(), width, height);
            ok = SUCCEEDED(dcRt->EndDraw());
        }
    }

    if (ok) {
        POINT dstPt{screenRect.left, screenRect.top};
        SIZE dstSz{width, height};
        POINT srcPt{0, 0};
        BLENDFUNCTION blend{};
        blend.BlendOp = AC_SRC_OVER;
        blend.SourceConstantAlpha = 255;
        blend.AlphaFormat = AC_SRC_ALPHA;
        ok = UpdateLayeredWindow(
                 hwnd, nullptr, &dstPt, &dstSz, memDc, &srcPt, 0, &blend, ULW_ALPHA) != FALSE;
    }

    SelectObject(memDc, oldObj);
    DeleteObject(dib);
    DeleteDC(memDc);
    return ok;
}

void resolveMonitorAndScale(
    HWND anchorHwnd,
    RECT& outPopupRect,
    RECT& outWorkArea,
    float& outUiScale,
    float* outPhysicalDpiScale = nullptr) {
    GetWindowRect(anchorHwnd, &outPopupRect);
    HMONITOR mon = MonitorFromRect(&outPopupRect, MONITOR_DEFAULTTONEAREST);
    if (!mon) mon = tools3000::core::dpi::activeMonitor();
    MONITORINFO mi{};
    mi.cbSize = sizeof(mi);
    if (mon && GetMonitorInfoW(mon, &mi)) {
        outWorkArea = mi.rcWork;
    } else {
        outWorkArea = RECT{0, 0, GetSystemMetrics(SM_CXSCREEN), GetSystemMetrics(SM_CYSCREEN)};
    }
    const unsigned dpi = mon ? tools3000::core::dpi::effectiveDpiForMonitor(mon) : 96u; // dpi-ssot: physical-coord
    if (outPhysicalDpiScale) {
        *outPhysicalDpiScale = tools3000::core::dpi::scaleForDpi(dpi); // dpi-ssot: physical-coord
    }
    outUiScale = mon
        ? tools3000::core::WinUtils::getUiScaleForMonitor(mon)
        : tools3000::core::WinUtils::getUiScale(anchorHwnd);
}

ComPtr<IDWriteTextFormat> createPreviewTextFormat(
    IDWriteFactory* dwrite,
    float sizePx,
    DWRITE_FONT_WEIGHT weight,
    bool mono) {
    ComPtr<IDWriteTextFormat> fmt;
    if (!dwrite) return fmt;
    const wchar_t* family = mono ? L"Cascadia Mono" : L"Microsoft YaHei UI";
    if (FAILED(dwrite->CreateTextFormat(
            family,
            nullptr,
            weight,
            DWRITE_FONT_STYLE_NORMAL,
            DWRITE_FONT_STRETCH_NORMAL,
            (std::max)(12.0f, sizePx),
            L"",
            &fmt))) {
        (void)dwrite->CreateTextFormat(
            L"Segoe UI",
            nullptr,
            weight,
            DWRITE_FONT_STYLE_NORMAL,
            DWRITE_FONT_STRETCH_NORMAL,
            (std::max)(12.0f, sizePx),
            L"",
            &fmt);
    }
    return fmt;
}

}  // namespace

ClipboardHoverPreviewWindow& ClipboardHoverPreviewWindow::instance() {
    static ClipboardHoverPreviewWindow s_inst;
    return s_inst;
}

ClipboardHoverPreviewWindow::~ClipboardHoverPreviewWindow() {
    destroy();
}

bool ClipboardHoverPreviewWindow::ensureWindowAndFactories() {
    if (!m_d2dFactory) {
        if (FAILED(tools3000::core::gpu::acquireSharedD2DFactory(&m_d2dFactory))) {
            return false;
        }
    }
    if (!m_dwriteFactory) {
        if (FAILED(DWriteCreateFactory(
                DWRITE_FACTORY_TYPE_SHARED,
                __uuidof(IDWriteFactory),
                reinterpret_cast<IUnknown**>(&m_dwriteFactory)))) {
            return false;
        }
    }
    if (!m_hwnd || !IsWindow(m_hwnd)) {
        ensureHoverPreviewClassRegistered();
        m_hwnd = CreateWindowExW(
            WS_EX_LAYERED | WS_EX_TRANSPARENT | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE | WS_EX_TOPMOST,
            kHoverPreviewWindowClass,
            L"",
            WS_POPUP,
            0, 0, 1, 1,
            nullptr,
            nullptr,
            GetModuleHandleW(nullptr),
            nullptr);
        if (!m_hwnd) {
            return false;
        }
    }
    return true;
}

void ClipboardHoverPreviewWindow::showForItem(
    HWND anchorPopupHwnd,
    uint64_t itemId,
    int anchorCardCenterYScreenPx) {
    const bool anchorVisible =
        anchorPopupHwnd != nullptr && IsWindow(anchorPopupHwnd) != FALSE && IsWindowVisible(anchorPopupHwnd) != FALSE;
    const bool suppressed = m_suppressed.load(std::memory_order_acquire);
    const bool cursorOnAnchor = anchorVisible && isCursorUnoccludedOnPopup(anchorPopupHwnd);
    if (itemId == 0 ||
        !ClipboardHoverPreviewPolicy::shouldKeepHoverPreviewAlive(anchorVisible, suppressed, cursorOnAnchor)) {
        hide();
        return;
    }

    const uint64_t reqSeq = m_requestSeq.fetch_add(1, std::memory_order_acq_rel) + 1;
    m_activeItemId = itemId;

    auto& mgr = tools3000::clipboard::ClipboardManager::instance();
    const auto item = mgr.getItem(itemId);
    if (!item.is_object()) {
        hide();
        return;
    }

    const std::string kind = item.value("kind", "");
    const std::string textUtf8 = item.value("text", "");
    const int imageW = item.value("imageWidth", 0);
    const int imageH = item.value("imageHeight", 0);

    if (kind == "image") {
        const auto blobPath = mgr.resolveImageBlobPath(itemId);
        std::error_code ec;
        if (blobPath.empty() || !std::filesystem::is_regular_file(blobPath, ec)) {
            hide();
            return;
        }

        RECT popupRc{};
        RECT workArea{};
        float uiScale = 1.0f;
        float physicalScale = 1.0f;
        resolveMonitorAndScale(anchorPopupHwnd, popupRc, workArea, uiScale, &physicalScale);

        // 按显示器工作区与剪贴板主窗位置实时求解左右宽裕侧最大可用预览框（绝不压窗、带鱼屏温和封顶、纵向 86%）
        const auto dynBox = ClipboardHoverPreviewPolicy::computeDynamicImageMaxBox(
            popupRc, workArea, uiScale, physicalScale);
        const int maxBoxW = dynBox.maxBoxW;
        const int maxBoxH = dynBox.maxBoxH;
        const std::wstring noteW = tools3000::core::WinUtils::utf8ToWstring(item.value("note", std::string{}));

        std::thread([this, reqSeq, anchorPopupHwnd, anchorCardCenterYScreenPx, blobPath, maxBoxW, maxBoxH, noteW]() {
            if (reqSeq != m_requestSeq.load(std::memory_order_acquire)) {
                return;
            }
            DecodedHoverImage decoded{};
            if (!decodeImageForHoverPreviewWic(blobPath, maxBoxW, maxBoxH, decoded)) {
                return;
            }
            if (reqSeq != m_requestSeq.load(std::memory_order_acquire)) {
                return;
            }
            std::wstring footer;
            if (!noteW.empty()) {
                footer = noteW + L"  |  ";
            }
            footer += std::to_wstring(decoded.origW) + L" x " + std::to_wstring(decoded.origH);
            if (decoded.layout.kind == HoverImageLayoutKind::LongVerticalTopCrop) {
                footer += L"  |  " + tools3000::core::UiI18n::trW(L"长图首屏预览", L"Long Image Top View");
            } else if (decoded.layout.kind == HoverImageLayoutKind::SmallNative) {
                footer += L"  |  100%";
            } else {
                footer += L"  |  " + std::to_wstring(decoded.layout.zoomPercent) + L"%";
            }
            footer += L"  |  " + tools3000::core::UiI18n::trW(L"Space 查看原图", L"Space to open");

            tools3000::core::MainThreadDispatcher::instance().post(
                [this, reqSeq, anchorPopupHwnd, anchorCardCenterYScreenPx,
                 decoded = std::move(decoded), footer = std::move(footer)]() {
                    renderImagePayloadOnMainThread(
                        reqSeq,
                        anchorPopupHwnd,
                        anchorCardCenterYScreenPx,
                        decoded.layout,
                        decoded.origW,
                        decoded.origH,
                        decoded.pbgra,
                        footer);
                });
        }).detach();
        return;
    }

    if (kind == "files") {
        const auto paths = parseFilePathsFromText(textUtf8);
        if (!ClipboardHoverPreviewPolicy::shouldTriggerHoverPreviewForItem(
                kind, textUtf8, static_cast<int>(paths.size()), 0, 0)) {
            hide();
            return;
        }
        const std::wstring body = formatFileListPreviewBody(paths);
        const std::wstring countStr = std::to_wstring(paths.size());
        const std::wstring footer = tools3000::core::UiI18n::trFmtW(
            L"{0} 个文件",
            L"{0} files",
            {countStr});
        renderTextPayloadOnMainThread(reqSeq, anchorPopupHwnd, anchorCardCenterYScreenPx, body, footer, true);
        return;
    }

    if (kind == "text") {
        if (!ClipboardHoverPreviewPolicy::shouldTriggerHoverPreviewForItem(kind, textUtf8, 0, imageW, imageH)) {
            hide();
            return;
        }
        int totalLines = 1;
        size_t charCount = 0;
        const std::wstring body = buildPreviewTextSnippet(textUtf8, totalLines, charCount);
        const std::wstring charStr = std::to_wstring(charCount);
        const std::wstring lineStr = std::to_wstring(totalLines);
        const std::wstring footer = tools3000::core::UiI18n::trFmtW(
            L"{0} 字  |  {1} 行",
            L"{0} chars  |  {1} lines",
            {charStr, lineStr});
        renderTextPayloadOnMainThread(reqSeq, anchorPopupHwnd, anchorCardCenterYScreenPx, body, footer, false);
        return;
    }

    hide();
}

void ClipboardHoverPreviewWindow::renderImagePayloadOnMainThread(
    uint64_t reqSeq,
    HWND anchorPopupHwnd,
    int anchorCardCenterY,
    const HoverImageLayout& layout,
    int /*origW*/,
    int /*origH*/,
    const std::vector<uint8_t>& pbgraPixels,
    const std::wstring& footerText) {
    if (reqSeq != m_requestSeq.load(std::memory_order_acquire)) {
        return;
    }
    const bool anchorVisible =
        anchorPopupHwnd != nullptr && IsWindow(anchorPopupHwnd) != FALSE && IsWindowVisible(anchorPopupHwnd) != FALSE;
    const bool suppressed = m_suppressed.load(std::memory_order_acquire);
    const bool cursorOnAnchor = anchorVisible && isCursorUnoccludedOnPopup(anchorPopupHwnd);
    if (!ClipboardHoverPreviewPolicy::shouldKeepHoverPreviewAlive(anchorVisible, suppressed, cursorOnAnchor)) {
        hide();
        return;
    }
    if (pbgraPixels.empty() || !ensureWindowAndFactories()) {
        return;
    }

    RECT popupRc{};
    RECT workArea{};
    float scale = 1.0f;
    resolveMonitorAndScale(anchorPopupHwnd, popupRc, workArea, scale);

    const bool dark = tools3000::core::NativeThemePalette::isEffectiveDarkMode();
    const int shadowPad = static_cast<int>(std::lround(12.0f * scale));
    const int pad = static_cast<int>(std::lround(10.0f * scale));
    const int footerH = static_cast<int>(std::lround(28.0f * scale));
    const int minCardW = static_cast<int>(std::lround(ClipboardHoverPreviewPolicy::MIN_PREVIEW_W_DIP * scale));
    const int cardW = (std::max)(minCardW, layout.dstW + pad * 2);
    const int cardH = layout.dstH + pad * 2 + footerH;
    const int winW = cardW + shadowPad * 2;
    const int winH = cardH + shadowPad * 2;

    const RECT dockRc = ClipboardHoverPreviewPolicy::computeDockRect(
        popupRc,
        workArea,
        anchorCardCenterY,
        winW,
        winH,
        static_cast<int>(std::lround(10.0f * scale)),
        static_cast<int>(std::lround(8.0f * scale)));

    const bool committed = commitLayeredD2dSurface(
        m_d2dFactory,
        m_hwnd,
        dockRc,
        [&](ID2D1DCRenderTarget* rt, int surfW, int surfH) {
            const float sp = static_cast<float>(shadowPad);
            const float radius = 12.0f * scale;
            const D2D1_RECT_F cardRect = D2D1::RectF(
                sp, sp, static_cast<float>(surfW) - sp, static_cast<float>(surfH) - sp);

            // 柔和多层微投影
            for (int layer = 3; layer >= 1; --layer) {
                const float expand = static_cast<float>(layer) * 2.5f * scale;
                const float dy = static_cast<float>(layer) * 1.4f * scale;
                ComPtr<ID2D1SolidColorBrush> shBrush;
                const float a = dark ? (0.14f / layer) : (0.09f / layer);
                if (SUCCEEDED(rt->CreateSolidColorBrush(D2D1::ColorF(0.0f, 0.0f, 0.0f, a), &shBrush))) {
                    rt->FillRoundedRectangle(
                        D2D1::RoundedRect(
                            D2D1::RectF(cardRect.left - expand, cardRect.top - expand + dy,
                                        cardRect.right + expand, cardRect.bottom + expand + dy),
                            radius + expand * 0.5f,
                            radius + expand * 0.5f),
                        shBrush.Get());
                }
            }

            // 卡片底板与 1px 高清描边
            ComPtr<ID2D1SolidColorBrush> bgBrush;
            ComPtr<ID2D1SolidColorBrush> borderBrush;
            const D2D1_COLOR_F bgCol = dark
                ? D2D1::ColorF(0.105f, 0.115f, 0.140f, 0.97f)
                : D2D1::ColorF(0.992f, 0.994f, 0.998f, 0.98f);
            const D2D1_COLOR_F borderCol = dark
                ? D2D1::ColorF(1.0f, 1.0f, 1.0f, 0.14f)
                : D2D1::ColorF(0.08f, 0.10f, 0.14f, 0.13f);
            if (SUCCEEDED(rt->CreateSolidColorBrush(bgCol, &bgBrush))) {
                rt->FillRoundedRectangle(D2D1::RoundedRect(cardRect, radius, radius), bgBrush.Get());
            }

            // 创建并居中绘制 WIC 预乘 PBGRA 位图
            D2D1_BITMAP_PROPERTIES bmpProps{};
            bmpProps.pixelFormat = D2D1::PixelFormat(DXGI_FORMAT_B8G8R8A8_UNORM, D2D1_ALPHA_MODE_PREMULTIPLIED);
            bmpProps.dpiX = 96.0f;
            bmpProps.dpiY = 96.0f;
            ComPtr<ID2D1Bitmap> d2dBmp;
            const UINT32 stride = static_cast<UINT32>(layout.dstW) * 4u;
            if (SUCCEEDED(rt->CreateBitmap(
                    D2D1::SizeU(static_cast<UINT32>(layout.dstW), static_cast<UINT32>(layout.dstH)),
                    pbgraPixels.data(),
                    stride,
                    &bmpProps,
                    &d2dBmp))) {
                const float availW = (cardRect.right - cardRect.left) - static_cast<float>(pad * 2);
                const float availH = (cardRect.bottom - cardRect.top) - static_cast<float>(pad * 2 + footerH);
                const float drawW = (std::min)(availW, static_cast<float>(layout.dstW));
                const float drawH = (std::min)(availH, static_cast<float>(layout.dstH));
                const float imgLeft = cardRect.left + static_cast<float>(pad) + (availW - drawW) * 0.5f;
                const float imgTop = cardRect.top + static_cast<float>(pad) + (availH - drawH) * 0.5f;
                const D2D1_RECT_F imgRect = D2D1::RectF(imgLeft, imgTop, imgLeft + drawW, imgTop + drawH);

                // 为透明 PNG 提供淡棋盘底托底
                ComPtr<ID2D1SolidColorBrush> stageBrush;
                const D2D1_COLOR_F stageCol = dark
                    ? D2D1::ColorF(0.15f, 0.16f, 0.19f, 1.0f)
                    : D2D1::ColorF(0.94f, 0.95f, 0.97f, 1.0f);
                if (SUCCEEDED(rt->CreateSolidColorBrush(stageCol, &stageBrush))) {
                    rt->FillRoundedRectangle(D2D1::RoundedRect(imgRect, 7.0f * scale, 7.0f * scale), stageBrush.Get());
                }

                rt->DrawBitmap(d2dBmp.Get(), imgRect, 1.0f, D2D1_BITMAP_INTERPOLATION_MODE_LINEAR);

                // 超长竖图底部柔和渐隐提示下文延续
                if (layout.kind == HoverImageLayoutKind::LongVerticalTopCrop) {
                    const float fadeH = (std::min)(drawH * 0.25f, 44.0f * scale);
                    D2D1_GRADIENT_STOP stops[2] = {
                        {0.0f, D2D1::ColorF(bgCol.r, bgCol.g, bgCol.b, 0.0f)},
                        {1.0f, D2D1::ColorF(bgCol.r, bgCol.g, bgCol.b, 0.92f)},
                    };
                    ComPtr<ID2D1GradientStopCollection> stopCol;
                    ComPtr<ID2D1LinearGradientBrush> gradBrush;
                    if (SUCCEEDED(rt->CreateGradientStopCollection(stops, 2, &stopCol)) &&
                        SUCCEEDED(rt->CreateLinearGradientBrush(
                            D2D1::LinearGradientBrushProperties(
                                D2D1::Point2F(imgRect.left, imgRect.bottom - fadeH),
                                D2D1::Point2F(imgRect.left, imgRect.bottom)),
                            stopCol.Get(),
                            &gradBrush))) {
                        rt->FillRectangle(
                            D2D1::RectF(imgRect.left, imgRect.bottom - fadeH, imgRect.right, imgRect.bottom),
                            gradBrush.Get());
                    }
                }
            }

            // 底部精炼元数据条
            if (!footerText.empty()) {
                auto fmt = createPreviewTextFormat(
                    m_dwriteFactory, 12.0f * scale, DWRITE_FONT_WEIGHT_MEDIUM, false);
                if (fmt) {
                    fmt->SetTextAlignment(DWRITE_TEXT_ALIGNMENT_CENTER);
                    fmt->SetParagraphAlignment(DWRITE_PARAGRAPH_ALIGNMENT_CENTER);
                    fmt->SetWordWrapping(DWRITE_WORD_WRAPPING_NO_WRAP);
                    ComPtr<ID2D1SolidColorBrush> textBrush;
                    const D2D1_COLOR_F textCol = dark
                        ? D2D1::ColorF(0.76f, 0.79f, 0.85f, 1.0f)
                        : D2D1::ColorF(0.32f, 0.36f, 0.43f, 1.0f);
                    if (SUCCEEDED(rt->CreateSolidColorBrush(textCol, &textBrush))) {
                        const D2D1_RECT_F footRc = D2D1::RectF(
                            cardRect.left + static_cast<float>(pad),
                            cardRect.bottom - static_cast<float>(footerH + pad * 0.4f),
                            cardRect.right - static_cast<float>(pad),
                            cardRect.bottom - static_cast<float>(pad * 0.35f));
                        rt->DrawTextW(
                            footerText.c_str(),
                            static_cast<UINT32>(footerText.size()),
                            fmt.Get(),
                            footRc,
                            textBrush.Get());
                    }
                }
            }

            if (SUCCEEDED(rt->CreateSolidColorBrush(borderCol, &borderBrush))) {
                rt->DrawRoundedRectangle(
                    D2D1::RoundedRect(
                        D2D1::RectF(cardRect.left + 0.5f, cardRect.top + 0.5f,
                                    cardRect.right - 0.5f, cardRect.bottom - 0.5f),
                        radius,
                        radius),
                    borderBrush.Get(),
                    1.0f * scale);
            }
        });

    if (committed) {
        m_anchorPopupHwnd = anchorPopupHwnd;
        SetWindowPos(
            m_hwnd,
            HWND_TOPMOST,
            dockRc.left,
            dockRc.top,
            dockRc.right - dockRc.left,
            dockRc.bottom - dockRc.top,
            SWP_NOACTIVATE | SWP_SHOWWINDOW | SWP_NOOWNERZORDER);
        m_visible.store(true, std::memory_order_release);
        SetTimer(m_hwnd, kWatchdogTimerId, kWatchdogIntervalMs, nullptr);
    }
}

void ClipboardHoverPreviewWindow::renderTextPayloadOnMainThread(
    uint64_t reqSeq,
    HWND anchorPopupHwnd,
    int anchorCardCenterY,
    const std::wstring& bodyText,
    const std::wstring& footerText,
    bool isFileList) {
    if (reqSeq != m_requestSeq.load(std::memory_order_acquire)) {
        return;
    }
    const bool anchorVisible =
        anchorPopupHwnd != nullptr && IsWindow(anchorPopupHwnd) != FALSE && IsWindowVisible(anchorPopupHwnd) != FALSE;
    const bool suppressed = m_suppressed.load(std::memory_order_acquire);
    const bool cursorOnAnchor = anchorVisible && isCursorUnoccludedOnPopup(anchorPopupHwnd);
    if (!ClipboardHoverPreviewPolicy::shouldKeepHoverPreviewAlive(anchorVisible, suppressed, cursorOnAnchor)) {
        hide();
        return;
    }
    if (bodyText.empty() || !ensureWindowAndFactories()) {
        return;
    }

    RECT popupRc{};
    RECT workArea{};
    float scale = 1.0f;
    resolveMonitorAndScale(anchorPopupHwnd, popupRc, workArea, scale);

    const bool dark = tools3000::core::NativeThemePalette::isEffectiveDarkMode();
    const int shadowPad = static_cast<int>(std::lround(12.0f * scale));
    const int padX = static_cast<int>(std::lround(14.0f * scale));
    const int padY = static_cast<int>(std::lround(12.0f * scale));
    const int footerH = static_cast<int>(std::lround(26.0f * scale));

    const int workW = (std::max)(320, static_cast<int>(workArea.right - workArea.left));
    const int workH = (std::max)(240, static_cast<int>(workArea.bottom - workArea.top));
    const int baseCardW = (std::min)(
        static_cast<int>(std::lround(
            (isFileList ? ClipboardHoverPreviewPolicy::FILES_PREVIEW_W_DIP
                        : ClipboardHoverPreviewPolicy::TEXT_PREVIEW_W_DIP) * scale)),
        static_cast<int>(std::lround(workW * 0.60)));
    const int maxCardH = (std::min)(
        static_cast<int>(std::lround(
            (isFileList ? ClipboardHoverPreviewPolicy::FILES_PREVIEW_MAX_H_DIP
                        : ClipboardHoverPreviewPolicy::TEXT_PREVIEW_MAX_H_DIP) * scale)),
        static_cast<int>(std::lround(workH * 0.78)));

    auto bodyFmt = createPreviewTextFormat(
        m_dwriteFactory, (isFileList ? 12.5f : 13.0f) * scale, DWRITE_FONT_WEIGHT_MEDIUM, false);
    if (!bodyFmt) return;
    bodyFmt->SetWordWrapping(DWRITE_WORD_WRAPPING_WRAP);

    const float textMaxW = static_cast<float>((std::max)(120, baseCardW - padX * 2));
    const float textMaxH = static_cast<float>((std::max)(80, maxCardH - padY * 2 - footerH));

    ComPtr<IDWriteTextLayout> layout;
    if (FAILED(m_dwriteFactory->CreateTextLayout(
            bodyText.c_str(),
            static_cast<UINT32>(bodyText.size()),
            bodyFmt.Get(),
            textMaxW,
            textMaxH,
            &layout))) {
        return;
    }

    DWRITE_TEXT_METRICS metrics{};
    layout->GetMetrics(&metrics);
    const int measuredH = static_cast<int>(std::ceil((std::min)(metrics.height, textMaxH)));
    const int cardW = baseCardW;
    const int cardH = std::clamp(measuredH + padY * 2 + footerH + static_cast<int>(6.0f * scale),
                                 static_cast<int>(std::lround(96.0f * scale)),
                                 maxCardH);
    const int winW = cardW + shadowPad * 2;
    const int winH = cardH + shadowPad * 2;

    const RECT dockRc = ClipboardHoverPreviewPolicy::computeDockRect(
        popupRc,
        workArea,
        anchorCardCenterY,
        winW,
        winH,
        static_cast<int>(std::lround(10.0f * scale)),
        static_cast<int>(std::lround(8.0f * scale)));

    const bool committed = commitLayeredD2dSurface(
        m_d2dFactory,
        m_hwnd,
        dockRc,
        [&](ID2D1DCRenderTarget* rt, int surfW, int surfH) {
            const float sp = static_cast<float>(shadowPad);
            const float radius = 12.0f * scale;
            const D2D1_RECT_F cardRect = D2D1::RectF(
                sp, sp, static_cast<float>(surfW) - sp, static_cast<float>(surfH) - sp);

            for (int layer = 3; layer >= 1; --layer) {
                const float expand = static_cast<float>(layer) * 2.5f * scale;
                const float dy = static_cast<float>(layer) * 1.4f * scale;
                ComPtr<ID2D1SolidColorBrush> shBrush;
                const float a = dark ? (0.14f / layer) : (0.09f / layer);
                if (SUCCEEDED(rt->CreateSolidColorBrush(D2D1::ColorF(0.0f, 0.0f, 0.0f, a), &shBrush))) {
                    rt->FillRoundedRectangle(
                        D2D1::RoundedRect(
                            D2D1::RectF(cardRect.left - expand, cardRect.top - expand + dy,
                                        cardRect.right + expand, cardRect.bottom + expand + dy),
                            radius + expand * 0.5f,
                            radius + expand * 0.5f),
                        shBrush.Get());
                }
            }

            ComPtr<ID2D1SolidColorBrush> bgBrush;
            const D2D1_COLOR_F bgCol = dark
                ? D2D1::ColorF(0.105f, 0.115f, 0.140f, 0.97f)
                : D2D1::ColorF(0.992f, 0.994f, 0.998f, 0.98f);
            if (SUCCEEDED(rt->CreateSolidColorBrush(bgCol, &bgBrush))) {
                rt->FillRoundedRectangle(D2D1::RoundedRect(cardRect, radius, radius), bgBrush.Get());
            }

            const D2D1_RECT_F clipBody = D2D1::RectF(
                cardRect.left + static_cast<float>(padX),
                cardRect.top + static_cast<float>(padY),
                cardRect.right - static_cast<float>(padX),
                cardRect.bottom - static_cast<float>(footerH + padY * 0.7f));
            ComPtr<ID2D1SolidColorBrush> bodyBrush;
            const D2D1_COLOR_F bodyCol = dark
                ? D2D1::ColorF(0.92f, 0.94f, 0.97f, 1.0f)
                : D2D1::ColorF(0.11f, 0.13f, 0.17f, 1.0f);
            if (SUCCEEDED(rt->CreateSolidColorBrush(bodyCol, &bodyBrush))) {
                rt->PushAxisAlignedClip(clipBody, D2D1_ANTIALIAS_MODE_PER_PRIMITIVE);
                rt->DrawTextLayout(
                    D2D1::Point2F(clipBody.left, clipBody.top),
                    layout.Get(),
                    bodyBrush.Get(),
                    D2D1_DRAW_TEXT_OPTIONS_CLIP);
                rt->PopAxisAlignedClip();
            }

            // 底部细腻分割线与元数据
            ComPtr<ID2D1SolidColorBrush> divBrush;
            const D2D1_COLOR_F divCol = dark
                ? D2D1::ColorF(1.0f, 1.0f, 1.0f, 0.08f)
                : D2D1::ColorF(0.08f, 0.10f, 0.14f, 0.08f);
            const float divY = cardRect.bottom - static_cast<float>(footerH + padY * 0.35f);
            if (SUCCEEDED(rt->CreateSolidColorBrush(divCol, &divBrush))) {
                rt->DrawLine(
                    D2D1::Point2F(cardRect.left + static_cast<float>(padX), divY),
                    D2D1::Point2F(cardRect.right - static_cast<float>(padX), divY),
                    divBrush.Get(),
                    1.0f);
            }

            if (!footerText.empty()) {
                auto footFmt = createPreviewTextFormat(
                    m_dwriteFactory, 11.8f * scale, DWRITE_FONT_WEIGHT_MEDIUM, false);
                if (footFmt) {
                    footFmt->SetTextAlignment(DWRITE_TEXT_ALIGNMENT_LEADING);
                    footFmt->SetParagraphAlignment(DWRITE_PARAGRAPH_ALIGNMENT_CENTER);
                    footFmt->SetWordWrapping(DWRITE_WORD_WRAPPING_NO_WRAP);
                    ComPtr<ID2D1SolidColorBrush> footBrush;
                    const D2D1_COLOR_F footCol = dark
                        ? D2D1::ColorF(0.68f, 0.72f, 0.79f, 1.0f)
                        : D2D1::ColorF(0.38f, 0.42f, 0.49f, 1.0f);
                    if (SUCCEEDED(rt->CreateSolidColorBrush(footCol, &footBrush))) {
                        const D2D1_RECT_F footRc = D2D1::RectF(
                            cardRect.left + static_cast<float>(padX),
                            divY + 2.0f,
                            cardRect.right - static_cast<float>(padX),
                            cardRect.bottom - 3.0f);
                        rt->DrawTextW(
                            footerText.c_str(),
                            static_cast<UINT32>(footerText.size()),
                            footFmt.Get(),
                            footRc,
                            footBrush.Get());
                    }
                }
            }

            ComPtr<ID2D1SolidColorBrush> borderBrush;
            const D2D1_COLOR_F borderCol = dark
                ? D2D1::ColorF(1.0f, 1.0f, 1.0f, 0.14f)
                : D2D1::ColorF(0.08f, 0.10f, 0.14f, 0.13f);
            if (SUCCEEDED(rt->CreateSolidColorBrush(borderCol, &borderBrush))) {
                rt->DrawRoundedRectangle(
                    D2D1::RoundedRect(
                        D2D1::RectF(cardRect.left + 0.5f, cardRect.top + 0.5f,
                                    cardRect.right - 0.5f, cardRect.bottom - 0.5f),
                        radius,
                        radius),
                    borderBrush.Get(),
                    1.0f * scale);
            }
        });

    if (committed) {
        m_anchorPopupHwnd = anchorPopupHwnd;
        SetWindowPos(
            m_hwnd,
            HWND_TOPMOST,
            dockRc.left,
            dockRc.top,
            dockRc.right - dockRc.left,
            dockRc.bottom - dockRc.top,
            SWP_NOACTIVATE | SWP_SHOWWINDOW | SWP_NOOWNERZORDER);
        m_visible.store(true, std::memory_order_release);
        SetTimer(m_hwnd, kWatchdogTimerId, kWatchdogIntervalMs, nullptr);
    }
}

bool ClipboardHoverPreviewWindow::isPointUnoccludedOnTopLevelWindow(HWND targetHwnd, POINT pt) noexcept {
    if (!targetHwnd || !IsWindow(targetHwnd) || !IsWindowVisible(targetHwnd)) {
        return false;
    }
    RECT selfRc{};
    if (!GetWindowRect(targetHwnd, &selfRc) || !PtInRect(&selfRc, pt)) {
        return false;
    }
    int scanned = 0;
    for (HWND above = GetWindow(targetHwnd, GW_HWNDPREV);
         above != nullptr && scanned < kMaxZOrderOcclusionScan;
         above = GetWindow(above, GW_HWNDPREV), ++scanned) {
        if (!IsWindowVisible(above) || IsIconic(above)) {
            continue;
        }
        const LONG_PTR exStyle = GetWindowLongPtrW(above, GWL_EXSTYLE);
        if ((exStyle & WS_EX_TRANSPARENT) != 0) {
            continue;
        }
        DWORD cloaked = 0;
        if (SUCCEEDED(DwmGetWindowAttribute(above, DWMWA_CLOAKED, &cloaked, sizeof(cloaked))) && cloaked != 0) {
            continue;
        }
        RECT aboveRc{};
        if (GetWindowRect(above, &aboveRc) &&
            aboveRc.right > aboveRc.left &&
            aboveRc.bottom > aboveRc.top &&
            PtInRect(&aboveRc, pt)) {
            return false;
        }
    }
    return true;
}

bool ClipboardHoverPreviewWindow::isCursorUnoccludedOnPopup(HWND popupHwnd) noexcept {
    POINT pt{};
    if (!GetCursorPos(&pt)) {
        return false;
    }
    return isPointUnoccludedOnTopLevelWindow(popupHwnd, pt);
}

void ClipboardHoverPreviewWindow::onWatchdogTimer() {
    if (!m_visible.load(std::memory_order_acquire)) {
        if (m_hwnd && IsWindow(m_hwnd)) {
            KillTimer(m_hwnd, kWatchdogTimerId);
        }
        return;
    }
    const HWND anchor = m_anchorPopupHwnd;
    const bool anchorVisible =
        anchor != nullptr && IsWindow(anchor) != FALSE && IsWindowVisible(anchor) != FALSE;
    const bool suppressed = m_suppressed.load(std::memory_order_acquire);
    const bool cursorOnAnchor = anchorVisible && isCursorUnoccludedOnPopup(anchor);
    if (!ClipboardHoverPreviewPolicy::shouldKeepHoverPreviewAlive(anchorVisible, suppressed, cursorOnAnchor)) {
        hide();
    }
}

void ClipboardHoverPreviewWindow::cancelAndHideAsync() {
    m_requestSeq.fetch_add(1, std::memory_order_acq_rel);
    tools3000::core::MainThreadDispatcher::instance().post([this]() {
        hide();
    });
}

void ClipboardHoverPreviewWindow::setSuppressed(bool suppressed) {
    m_suppressed.store(suppressed, std::memory_order_release);
    if (suppressed) {
        cancelAndHideAsync();
    }
}

void ClipboardHoverPreviewWindow::hide() {
    m_requestSeq.fetch_add(1, std::memory_order_acq_rel);
    m_activeItemId = 0;
    m_anchorPopupHwnd = nullptr;
    if (m_hwnd && IsWindow(m_hwnd)) {
        KillTimer(m_hwnd, kWatchdogTimerId);
        ShowWindow(m_hwnd, SW_HIDE);
    }
    m_visible.store(false, std::memory_order_release);
}

void ClipboardHoverPreviewWindow::destroy() {
    hide();
    if (m_hwnd && IsWindow(m_hwnd)) {
        DestroyWindow(m_hwnd);
    }
    m_hwnd = nullptr;
    if (m_dwriteFactory) {
        m_dwriteFactory->Release();
        m_dwriteFactory = nullptr;
    }
    if (m_d2dFactory) {
        m_d2dFactory->Release();
        m_d2dFactory = nullptr;
    }
}

bool ClipboardHoverPreviewWindow::computeAdaptiveModeResizeRectForHwnd(
    HWND popupHwnd,
    int targetWidthDip,
    RECT& outRect) noexcept {
    if (!popupHwnd || !IsWindow(popupHwnd)) return false;
    RECT curRc{};
    if (!GetWindowRect(popupHwnd, &curRc)) return false;
    HMONITOR mon = MonitorFromRect(&curRc, MONITOR_DEFAULTTONEAREST);
    if (!mon) mon = tools3000::core::dpi::activeMonitor();
    MONITORINFO mi{};
    mi.cbSize = sizeof(mi);
    RECT workArea{0, 0, GetSystemMetrics(SM_CXSCREEN), GetSystemMetrics(SM_CYSCREEN)};
    if (mon && GetMonitorInfoW(mon, &mi)) {
        workArea = mi.rcWork;
    }
    const unsigned dpi = mon ? tools3000::core::dpi::effectiveDpiForMonitor(mon) : 96u; // dpi-ssot: physical-coord
    outRect = ClipboardPopupPolicy::computeModeResizeRect(curRc, workArea, dpi, targetWidthDip);
    return true;
}

void ClipboardHoverPreviewWindow::showForItemAtPopupDipY(
    HWND anchorPopupHwnd,
    uint64_t itemId,
    double anchorYDip) {
    if (!anchorPopupHwnd || !IsWindow(anchorPopupHwnd)) {
        hide();
        return;
    }
    RECT winRc{};
    GetWindowRect(anchorPopupHwnd, &winRc);
    HMONITOR mon = MonitorFromWindow(anchorPopupHwnd, MONITOR_DEFAULTTONEAREST);
    const unsigned dpi = mon ? tools3000::core::dpi::effectiveDpiForMonitor(mon) : 96u; // dpi-ssot: physical-coord
    const float scale = tools3000::core::dpi::scaleForDpi(dpi); // dpi-ssot: physical-coord (Slint logical DIP -> screen px)
    const int centerYScreen = winRc.top + static_cast<int>(std::lround(anchorYDip * scale));
    showForItem(anchorPopupHwnd, itemId, centerYScreen);
}

void ClipboardHoverPreviewWindow::openImageBlobWithViewerPreference(uint64_t itemId) {
    const auto blobPath = tools3000::clipboard::ClipboardManager::instance().resolveImageBlobPath(itemId);
    std::error_code ec;
    if (blobPath.empty() || !std::filesystem::exists(blobPath, ec)) {
        return;
    }

    // 按用户明确要求：严格优先使用 Windows 系统默认关联程序打开图片；
    // 仅当系统未注册默认打开程序（或 ShellExecuteW 报告无关联/失败）时，回退内置 Picasa 看图器。
    std::wstring ext = blobPath.extension().wstring();
    if (ext.empty()) {
        ext = L".png";
    }
    DWORD assocChars = 0;
    const HRESULT assocHr = AssocQueryStringW(
        ASSOCF_NONE, ASSOCSTR_EXECUTABLE, ext.c_str(), L"open", nullptr, &assocChars);
    const bool hasSystemDefaultAssoc = (SUCCEEDED(assocHr) || assocHr == S_FALSE) && assocChars > 1;

    const auto viewerExe =
        tools3000::core::WinUtils::getExeDirectory() / L"Tools3000_Picasa_Viewer.exe";
    const bool viewerExists = std::filesystem::is_regular_file(viewerExe, ec);

    const auto strategy = ClipboardPopupPolicy::resolveImageOpenStrategy(hasSystemDefaultAssoc, viewerExists);
    if (strategy == ClipboardPopupPolicy::ImageOpenStrategy::SystemDefault) {
        if (tools3000::core::WinUtils::openFile(blobPath.wstring())) {
            return;
        }
        // 系统打开失败（如无关联或关联损坏）时平滑回退内置 Picasa
        if (viewerExists) {
            const std::wstring arg = L"\"" + blobPath.wstring() + L"\"";
            if (tools3000::core::WinUtils::openProgram(viewerExe.wstring(), arg)) {
                tools3000::core::StatsManager::instance().recordFeatureUsage("use_pv");
            }
        }
        return;
    }

    if (viewerExists) {
        const std::wstring arg = L"\"" + blobPath.wstring() + L"\"";
        if (tools3000::core::WinUtils::openProgram(viewerExe.wstring(), arg)) {
            tools3000::core::StatsManager::instance().recordFeatureUsage("use_pv");
        }
    } else {
        (void)tools3000::core::WinUtils::openFile(blobPath.wstring());
    }
}

namespace {
std::wstring sanitizeClipboardNoteFileStemW(const std::wstring& rawNote) {
    std::wstring out;
    out.reserve(rawNote.size());
    for (wchar_t ch : rawNote) {
        if (ch < 0x20 || ch == 0x7F || ch == L'<' || ch == L'>' || ch == L':' ||
            ch == L'"' || ch == L'/' || ch == L'\\' || ch == L'|' || ch == L'?' || ch == L'*') {
            out.push_back(L'_');
        } else {
            out.push_back(ch);
        }
        if (out.size() >= 80) break;
    }
    while (!out.empty() && (out.front() == L' ' || out.front() == L'.')) out.erase(out.begin());
    while (!out.empty() && (out.back() == L' ' || out.back() == L'.')) out.pop_back();
    std::wstring upper = out;
    for (auto& c : upper) {
        if (c >= L'a' && c <= L'z') c = static_cast<wchar_t>(c - L'a' + L'A');
    }
    if (upper == L"CON" || upper == L"PRN" || upper == L"AUX" || upper == L"NUL" ||
        (upper.size() == 4 && (upper.rfind(L"COM", 0) == 0 || upper.rfind(L"LPT", 0) == 0) &&
         upper[3] >= L'1' && upper[3] <= L'9')) {
        out.push_back(L'_');
    }
    return out;
}

std::wstring buildTimestampedClipFileNameW() {
    SYSTEMTIME st{};
    GetLocalTime(&st);
    wchar_t buf[64]{};
    swprintf_s(buf, L"Tools3000_Clip_%04u%02u%02u_%02u%02u%02u.png",
               st.wYear, st.wMonth, st.wDay, st.wHour, st.wMinute, st.wSecond);
    return buf;
}
}  // namespace

bool ClipboardHoverPreviewWindow::saveImageBlobAsAsync(
    HWND ownerHwnd,
    uint64_t itemId,
    std::function<void()> onFinished) {
    auto& mgr = tools3000::clipboard::ClipboardManager::instance();
    const auto blobPath = mgr.resolveImageBlobPath(itemId);
    std::error_code ec;
    if (blobPath.empty() || !std::filesystem::exists(blobPath, ec)) {
        return false;
    }
    std::wstring defaultFileName;
    const auto itemJson = mgr.getItem(itemId);
    if (itemJson.is_object()) {
        const std::string noteUtf8 = itemJson.value("note", std::string{});
        if (!noteUtf8.empty()) {
            const std::wstring stem = sanitizeClipboardNoteFileStemW(
                tools3000::core::WinUtils::utf8ToWstring(noteUtf8));
            if (!stem.empty()) {
                defaultFileName = stem + L".png";
            }
        }
    }
    if (defaultFileName.empty()) {
        defaultFileName = buildTimestampedClipFileNameW();
    }
    std::thread([blobPath, ownerHwnd, defaultFileName = std::move(defaultFileName), onFinished = std::move(onFinished)]() mutable {
        tools3000::core::FileDialogRequest req{};
        req.mode = tools3000::core::FileDialogMode::SaveFile;
        req.ownerHwnd = ownerHwnd;
        req.defaultExtension = L"png";
        req.defaultFileName = defaultFileName;
        req.filters = {
            {L"PNG Image (*.png)", L"*.png"},
            {L"All Files (*.*)", L"*.*"},
        };
        const auto res = tools3000::core::OutOfProcessFileDialog::show(req);
        if (res.accepted && !res.selectedPath.empty()) {
            std::error_code copyEc;
            std::filesystem::copy_file(
                blobPath, res.selectedPath, std::filesystem::copy_options::overwrite_existing, copyEc);
        }
        if (onFinished) {
            tools3000::core::MainThreadDispatcher::instance().post(std::move(onFinished));
        }
    }).detach();
    return true;
}

}  // namespace tools3000::ui

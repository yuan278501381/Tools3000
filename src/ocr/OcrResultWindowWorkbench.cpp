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
#include "OcrResultGeometryPolicy.h"
#include "OcrResultStyle.h"
#include "ocr/DeepOcrEngine.h"
#include "ocr/OcrModelGuidePolicy.h"
#include "core/config/ConfigManager.h"
#include "core/events/MainThreadDispatcher.h"
#include "core/i18n/UiI18n.h"
#include "core/logger/Logger.h"
#include "core/text/ChineseScriptConverter.h"
#include "core/utils/DpiUtils.h"
#include "core/utils/DWriteFontUtils.h"
#include "core/utils/DWriteLayoutUtils.h"
#include "core/utils/OutOfProcessFileDialog.h"
#include "core/utils/WinUtils.h"

#include <objbase.h>
#include <wincodec.h>
#include <opencv2/imgproc.hpp>
#include <algorithm>
#include <cmath>
#include <cstring>
#include <ctime>
#include <cwchar>
#include <cwctype>
#include <filesystem>
#include <iomanip>
#include <regex>
#include <sstream>

#pragma comment(lib, "windowscodecs.lib")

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
constexpr float BaseContextToolbarH = 30.0f;
constexpr float BaseTextSubBarH = 28.0f;
constexpr float BaseFindBarH = 30.0f;

std::wstring formatLocalTimeHHMMSS() {
    std::time_t now = std::time(nullptr);
    std::tm tmLocal{};
    localtime_s(&tmLocal, &now);
    std::wostringstream oss;
    oss << std::put_time(&tmLocal, L"%H:%M:%S");
    return oss.str();
}

std::wstring buildTimestampedExportName(const wchar_t* prefix, const wchar_t* ext) {
    std::time_t now = std::time(nullptr);
    std::tm tmLocal{};
    localtime_s(&tmLocal, &now);
    std::wostringstream oss;
    oss << prefix << L"_" << std::put_time(&tmLocal, L"%Y%m%d_%H%M%S") << L"." << ext;
    return oss.str();
}

std::filesystem::path resolveConfiguredSaveDir() {
    const std::string configured =
        tools3000::core::ConfigManager::instance().get<std::string>("/capture/savePath", "");
    if (!configured.empty()) {
        std::filesystem::path p = tools3000::core::WinUtils::utf8ToPath(configured);
        std::error_code ec;
        if (std::filesystem::exists(p, ec) && std::filesystem::is_directory(p, ec)) {
            return p;
        }
    }
    return {};
}

std::vector<cv::Rect> resolveLineCharBoxes(const OcrResult& line) {
    const size_t cpCount = OcrEngine::countUtf8Codepoints(line.text);
    if (cpCount == 0) return {};
    if (line.charBoxes.size() == cpCount) {
        return line.charBoxes;
    }
    std::vector<cv::Rect> boxes = OcrEngine::buildProportionalCharBoxes(line.text, line.box);
    if (boxes.size() == cpCount) {
        return boxes;
    }
    boxes.clear();
    boxes.reserve(cpCount);
    const float charW = static_cast<float>((std::max)(1, line.box.width)) / static_cast<float>(cpCount);
    for (size_t i = 0; i < cpCount; ++i) {
        const int x0 = line.box.x + static_cast<int>(std::floor(static_cast<float>(i) * charW));
        const int x1 = line.box.x + static_cast<int>(std::ceil(static_cast<float>(i + 1) * charW));
        boxes.emplace_back(x0, line.box.y, (std::max)(1, x1 - x0), (std::max)(1, line.box.height));
    }
    return boxes;
}

int classifyCanvasWordChar(wchar_t ch) noexcept {
    if (std::iswspace(ch)) return 0;
    if ((ch >= 0x4E00 && ch <= 0x9FFF) || (ch >= 0x3400 && ch <= 0x4DBF) ||
        (ch >= 0x3040 && ch <= 0x30FF) || (ch >= 0xAC00 && ch <= 0xD7AF)) {
        return 2;
    }
    if (std::iswalnum(ch) || ch == L'_' || ch == L'-' || ch == L'.' || ch == L'/') {
        return 1;
    }
    return 3;
}

bool encodeMatWithWic(const cv::Mat& src, const GUID& containerFormat, std::vector<uint8_t>& outBytes) {
    outBytes.clear();
    if (src.empty() || src.cols <= 0 || src.rows <= 0) return false;

    const bool isJpeg = (IsEqualGUID(containerFormat, GUID_ContainerFormatJpeg) != FALSE);
    cv::Mat prepared;
    WICPixelFormatGUID pixelFormat = GUID_WICPixelFormat24bppBGR;
    if (isJpeg || src.channels() == 3) {
        if (src.type() == CV_8UC3) {
            prepared = src.isContinuous() ? src : src.clone();
        } else if (src.type() == CV_8UC4) {
            cv::cvtColor(src, prepared, cv::COLOR_BGRA2BGR);
        } else if (src.type() == CV_8UC1) {
            cv::cvtColor(src, prepared, cv::COLOR_GRAY2BGR);
        } else {
            cv::Mat conv;
            src.convertTo(conv, CV_8U);
            if (conv.channels() == 4) cv::cvtColor(conv, prepared, cv::COLOR_BGRA2BGR);
            else if (conv.channels() == 3) prepared = std::move(conv);
            else cv::cvtColor(conv, prepared, cv::COLOR_GRAY2BGR);
        }
        pixelFormat = GUID_WICPixelFormat24bppBGR;
    } else {
        if (src.type() == CV_8UC4) {
            prepared = src.isContinuous() ? src : src.clone();
        } else if (src.type() == CV_8UC1) {
            cv::cvtColor(src, prepared, cv::COLOR_GRAY2BGRA);
        } else {
            cv::Mat conv;
            src.convertTo(conv, CV_8U);
            if (conv.channels() == 4) prepared = std::move(conv);
            else if (conv.channels() == 3) cv::cvtColor(conv, prepared, cv::COLOR_BGR2BGRA);
            else cv::cvtColor(conv, prepared, cv::COLOR_GRAY2BGRA);
        }
        pixelFormat = GUID_WICPixelFormat32bppBGRA;
    }

    const HRESULT comHr = CoInitializeEx(nullptr, COINIT_APARTMENTTHREADED);
    const bool comInitedHere = SUCCEEDED(comHr);

    bool ok = false;
    {
        Microsoft::WRL::ComPtr<IWICImagingFactory> factory;
        Microsoft::WRL::ComPtr<IStream> memStream;
        Microsoft::WRL::ComPtr<IWICBitmapEncoder> encoder;
        Microsoft::WRL::ComPtr<IWICBitmapFrameEncode> frame;
        if (SUCCEEDED(CoCreateInstance(CLSID_WICImagingFactory, nullptr, CLSCTX_INPROC_SERVER,
                                       IID_PPV_ARGS(&factory))) &&
            SUCCEEDED(CreateStreamOnHGlobal(nullptr, TRUE, &memStream)) &&
            SUCCEEDED(factory->CreateEncoder(containerFormat, nullptr, &encoder)) &&
            SUCCEEDED(encoder->Initialize(memStream.Get(), WICBitmapEncoderNoCache)) &&
            SUCCEEDED(encoder->CreateNewFrame(&frame, nullptr)) &&
            SUCCEEDED(frame->Initialize(nullptr)) &&
            SUCCEEDED(frame->SetSize(static_cast<UINT>(prepared.cols), static_cast<UINT>(prepared.rows)))) {
            WICPixelFormatGUID reqFmt = pixelFormat;
            if (SUCCEEDED(frame->SetPixelFormat(&reqFmt)) && IsEqualGUID(reqFmt, pixelFormat)) {
                const UINT stride = static_cast<UINT>(prepared.step);
                const UINT bufSize = stride * static_cast<UINT>(prepared.rows);
                if (SUCCEEDED(frame->WritePixels(static_cast<UINT>(prepared.rows), stride, bufSize, prepared.data)) &&
                    SUCCEEDED(frame->Commit()) &&
                    SUCCEEDED(encoder->Commit())) {
                    HGLOBAL hGlobal = nullptr;
                    if (SUCCEEDED(GetHGlobalFromStream(memStream.Get(), &hGlobal)) && hGlobal) {
                        const SIZE_T sz = GlobalSize(hGlobal);
                        if (sz > 0) {
                            if (const void* ptr = GlobalLock(hGlobal)) {
                                outBytes.resize(sz);
                                std::memcpy(outBytes.data(), ptr, sz);
                                GlobalUnlock(hGlobal);
                                ok = true;
                            }
                        }
                    }
                }
            }
        }
    }

    if (comInitedHere) {
        CoUninitialize();
    }
    return ok;
}

bool copyMatAsDibAndPngToClipboard(const cv::Mat& src, HWND owner) {
    if (src.empty() || src.cols <= 0 || src.rows <= 0) return false;

    std::vector<uint8_t> pngBytes;
    encodeMatWithWic(src, GUID_ContainerFormatPng, pngBytes);

    // 构建标准 24 位底向上 CF_DIB（Alpha 与白底合成消除黑边，100% 兼容经典 Win32 与现代软件）
    const int w = src.cols;
    const int h = src.rows;
    const size_t rowStride = (static_cast<size_t>(w) * 3u + 3u) & ~size_t{3u};
    const size_t dibBytes = sizeof(BITMAPINFOHEADER) + rowStride * static_cast<size_t>(h);

    cv::Mat bgr24(h, w, CV_8UC3);
    if (src.type() == CV_8UC3) {
        src.copyTo(bgr24);
    } else if (src.type() == CV_8UC4) {
        for (int y = 0; y < h; ++y) {
            const auto* sRow = src.ptr<cv::Vec4b>(y);
            auto* dRow = bgr24.ptr<cv::Vec3b>(y);
            for (int x = 0; x < w; ++x) {
                const uint32_t a = sRow[x][3];
                if (a == 255u) {
                    dRow[x] = cv::Vec3b(sRow[x][0], sRow[x][1], sRow[x][2]);
                } else {
                    const uint32_t inv = 255u - a;
                    dRow[x][0] = static_cast<uint8_t>((sRow[x][0] * a + 255u * inv + 127u) / 255u);
                    dRow[x][1] = static_cast<uint8_t>((sRow[x][1] * a + 255u * inv + 127u) / 255u);
                    dRow[x][2] = static_cast<uint8_t>((sRow[x][2] * a + 255u * inv + 127u) / 255u);
                }
            }
        }
    } else if (src.type() == CV_8UC1) {
        cv::cvtColor(src, bgr24, cv::COLOR_GRAY2BGR);
    } else {
        return false;
    }

    const UINT cfPng = RegisterClipboardFormatW(L"PNG");
    tools3000::core::ScopedClipboardSession clipSession;
    if (!clipSession.open(owner, 15, 8)) return false;

    EmptyClipboard();
    bool wroteAny = false;

    if (cfPng != 0 && !pngBytes.empty()) {
        if (HGLOBAL hPng = GlobalAlloc(GMEM_MOVEABLE, pngBytes.size())) {
            if (void* dst = GlobalLock(hPng)) {
                std::memcpy(dst, pngBytes.data(), pngBytes.size());
                GlobalUnlock(hPng);
                if (SetClipboardData(cfPng, hPng) != nullptr) {
                    wroteAny = true;
                } else {
                    GlobalFree(hPng);
                }
            } else {
                GlobalFree(hPng);
            }
        }
    }

    if (HGLOBAL hDib = GlobalAlloc(GMEM_MOVEABLE, dibBytes)) {
        if (auto* dst = static_cast<uint8_t*>(GlobalLock(hDib))) {
            std::memset(dst, 0, dibBytes);
            auto* bih = reinterpret_cast<BITMAPINFOHEADER*>(dst);
            bih->biSize = sizeof(BITMAPINFOHEADER);
            bih->biWidth = w;
            bih->biHeight = h; // positive = bottom-up DIB
            bih->biPlanes = 1;
            bih->biBitCount = 24;
            bih->biCompression = BI_RGB;
            bih->biSizeImage = static_cast<DWORD>(rowStride * static_cast<size_t>(h));

            uint8_t* pixelBase = dst + sizeof(BITMAPINFOHEADER);
            for (int y = 0; y < h; ++y) {
                const uint8_t* srcRow = bgr24.ptr<uint8_t>(h - 1 - y);
                std::memcpy(pixelBase + static_cast<size_t>(y) * rowStride, srcRow, static_cast<size_t>(w) * 3u);
            }
            GlobalUnlock(hDib);
            if (SetClipboardData(CF_DIB, hDib) != nullptr) {
                wroteAny = true;
            } else {
                GlobalFree(hDib);
            }
        } else {
            GlobalFree(hDib);
        }
    }

    return wroteAny;
}

std::wstring readClipboardWideForInline(HWND owner) {
    std::wstring out;
    {
        tools3000::core::ScopedClipboardSession clipSession;
        if (!clipSession.open(owner, 4, 5)) return {};
        if (HANDLE hData = GetClipboardData(CF_UNICODETEXT)) {
            if (const auto* ptr = static_cast<const wchar_t*>(GlobalLock(hData))) {
                out.assign(ptr);
                GlobalUnlock(hData);
            }
        }
    }
    std::wstring clean;
    clean.reserve(out.size());
    for (wchar_t c : out) {
        if (c == L'\r' || c == L'\n') {
            if (!clean.empty() && clean.back() != L' ') clean.push_back(L' ');
        } else if (c >= 0x20 && c != 0x7F) {
            clean.push_back(c);
        }
    }
    return clean;
}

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

bool OcrResultWindow::hasContextToolbar() const noexcept {
    if (m_isLoadingState || !hasWorkbenchImage()) return false;
    if (effectiveViewMode() == OcrViewMode::Text) return false;
    if (m_showingTranslated && m_translation.valid()) return true;
    return static_cast<bool>(m_onRequestRoiReRecognize) ||
           static_cast<bool>(m_onRequestVlmOcr) ||
           static_cast<bool>(m_onRequestSpeakTts) ||
           static_cast<bool>(m_onRequestLookupOrSearch);
}

float OcrResultWindow::contextToolbarHeight() const noexcept {
    return hasContextToolbar() ? (BaseContextToolbarH * m_scale) : 0.0f;
}

float OcrResultWindow::textSubBarHeight(float paneWidth) const noexcept {
    if (m_isLoadingState) return 0.0f;
    const OcrViewMode mode = effectiveViewMode();
    if (mode == OcrViewMode::InPlace) return 0.0f;
    const bool chinese = tools3000::core::isUiLanguageChinese();
    float h = BaseTextSubBarH * m_scale;
    // 估算紧凑动作胶囊（撤销/重做/还原/去空行/去空格/净化复制/简繁/译文/替换）在当前窗格宽度下是否需要自动折行
    if (paneWidth > 1.0f) {
        const bool showTextExtra = (mode == OcrViewMode::Text) &&
                                   (static_cast<bool>(m_onRequestSpeakTts) || static_cast<bool>(m_onRequestLookupOrSearch));
        const float transW = hasTextSubBarTranslatePill()
            ? (m_textPaneTrans.inFlight ? (chinese ? 61.0f : 83.0f) : (chinese ? 45.0f : 69.0f))
            : 0.0f;
        const float estRowW = ((chinese ? 430.0f : 560.0f) + transW + (showTextExtra ? 96.0f : 0.0f)) * m_scale;
        if (paneWidth < estRowW) {
            h += (paneWidth < estRowW * 0.52f ? 52.0f : 26.0f) * m_scale;
        }
    }
    if (m_findReplaceVisible) {
        h += (BaseFindBarH + 4.0f) * m_scale;
    }
    return h;
}

void OcrResultWindow::computePaneRects(int clientW, int clientH,
                                       D2D1_RECT_F& outCanvasPane,
                                       D2D1_RECT_F& outTextPane) const noexcept {
    const float padding = effectivePadding();
    const float header = effectiveHeaderHeight();
    const float footer = effectiveFooterHeight();
    const float ctxH = contextToolbarHeight();
    const float vpLeft = padding;
    const float vpTop = header + ctxH;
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
        const float textLeft = vpLeft + leftW + gap;
        const float textSubH = textSubBarHeight(vpRight - textLeft);
        outCanvasPane = D2D1::RectF(vpLeft, vpTop, vpLeft + leftW, vpBottom);
        outTextPane = D2D1::RectF(textLeft,
                                  (std::min)(vpBottom - 1.0f, vpTop + textSubH),
                                  vpRight, vpBottom);
    } else {
        const float textSubH = textSubBarHeight(vpRight - vpLeft);
        outCanvasPane = {};
        outTextPane = D2D1::RectF(vpLeft,
                                  (std::min)(vpBottom - 1.0f, vpTop + textSubH),
                                  vpRight, vpBottom);
    }
}

bool OcrResultWindow::computeImageDestRect(const D2D1_RECT_F& canvasPane,
                                           D2D1_RECT_F& outImageRect,
                                           float& outImgScale) const noexcept {
    const cv::Mat& activeImg = (m_showingTranslated && !m_peekingOriginal && !m_translatedImageBgra.empty())
        ? m_translatedImageBgra
        : m_sourceImageBgra;
    const OcrCanvasImageMetrics m = OcrResultViewMath::computeCanvasImageMetrics(
        canvasPane, activeImg.cols, activeImg.rows,
        m_canvasZoom, m_canvasPanX, m_canvasPanY,
        m_scale, canvasBottomPanClearance());
    if (!m.valid) {
        outImageRect = {};
        outImgScale = 1.0f;
        return false;
    }
    outImageRect = m.imageRect;
    outImgScale = m.effectiveScale;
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

cv::Rect OcrResultWindow::mapCanvasRectToImage(const D2D1_RECT_F& canvasRect,
                                               const D2D1_RECT_F& imgDestRect,
                                               float imgScale) const noexcept {
    if (imgScale <= 0.001f || m_sourceImageRaw.empty()) return {};
    const int x0 = static_cast<int>(std::floor((canvasRect.left - imgDestRect.left) / imgScale));
    const int y0 = static_cast<int>(std::floor((canvasRect.top - imgDestRect.top) / imgScale));
    const int x1 = static_cast<int>(std::ceil((canvasRect.right - imgDestRect.left) / imgScale));
    const int y1 = static_cast<int>(std::ceil((canvasRect.bottom - imgDestRect.top) / imgScale));
    const cv::Rect bounds(0, 0, m_sourceImageRaw.cols, m_sourceImageRaw.rows);
    return cv::Rect(x0, y0, (std::max)(0, x1 - x0), (std::max)(0, y1 - y0)) & bounds;
}

int OcrResultWindow::hitTestCanvasOcrLine(POINT clientPt, const D2D1_RECT_F& canvasPane) const noexcept {
    if (m_ocrLines.empty() || (m_showingTranslated && !m_peekingOriginal)) return -1;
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

OcrResultWindow::CanvasCharPos OcrResultWindow::hitTestCanvasCharPosition(
    POINT clientPt, const D2D1_RECT_F& canvasPane) const noexcept {
    if (m_ocrLines.empty() || (m_showingTranslated && !m_peekingOriginal)) return {};
    D2D1_RECT_F imgRect{};
    float imgScale = 1.0f;
    if (!computeImageDestRect(canvasPane, imgRect, imgScale) || imgScale <= 0.001f) return {};

    const float imgX = (static_cast<float>(clientPt.x) - imgRect.left) / imgScale;
    const float imgY = (static_cast<float>(clientPt.y) - imgRect.top) / imgScale;

    int bestLine = hitTestCanvasOcrLine(clientPt, canvasPane);
    if (bestLine < 0) {
        // 拖拽划选跨行/越出左右边界时，按纵向最近 + 横向辅助距离锁定最合理的目标行
        float bestScore = 1e9f;
        for (int i = 0; i < static_cast<int>(m_ocrLines.size()); ++i) {
            const auto& b = m_ocrLines[i].box;
            if (b.width <= 0 || b.height <= 0) continue;
            const float cy = static_cast<float>(b.y) + static_cast<float>(b.height) * 0.5f;
            const float dy = std::abs(imgY - cy);
            float dx = 0.0f;
            if (imgX < static_cast<float>(b.x)) dx = static_cast<float>(b.x) - imgX;
            else if (imgX > static_cast<float>(b.x + b.width)) dx = imgX - static_cast<float>(b.x + b.width);
            const float score = dy * 4.0f + dx * 0.35f;
            if (score < bestScore) {
                bestScore = score;
                bestLine = i;
            }
        }
    }
    if (bestLine < 0 || bestLine >= static_cast<int>(m_ocrLines.size())) return {};

    const std::vector<cv::Rect> cboxes = resolveLineCharBoxes(m_ocrLines[bestLine]);
    if (cboxes.empty()) return {bestLine, 0};

    if (imgX <= static_cast<float>(cboxes.front().x)) {
        return {bestLine, 0};
    }
    for (size_t c = 0; c < cboxes.size(); ++c) {
        const float midX = static_cast<float>(cboxes[c].x) + static_cast<float>((std::max)(1, cboxes[c].width)) * 0.5f;
        if (imgX < midX) {
            return {bestLine, c};
        }
    }
    return {bestLine, cboxes.size()};
}

int OcrResultWindow::hitTestTranslatedBlock(POINT clientPt, const D2D1_RECT_F& canvasPane) const noexcept {
    if (!m_showingTranslated || m_peekingOriginal || m_translation.translatedBlocks.empty()) return -1;
    if (clientPt.x < canvasPane.left || clientPt.x > canvasPane.right ||
        clientPt.y < canvasPane.top || clientPt.y > canvasPane.bottom) {
        return -1;
    }
    D2D1_RECT_F imgRect{};
    float imgScale = 1.0f;
    if (!computeImageDestRect(canvasPane, imgRect, imgScale)) return -1;
    const float pad = 3.0f * m_scale;
    for (int i = 0; i < static_cast<int>(m_translation.translatedBlocks.size()); ++i) {
        const auto& b = m_translation.translatedBlocks[i].box;
        if (b.width <= 0 || b.height <= 0) continue;
        const D2D1_RECT_F rc = mapImageRectToCanvas(b, imgRect, imgScale);
        if (clientPt.x >= rc.left - pad && clientPt.x <= rc.right + pad &&
            clientPt.y >= rc.top - pad && clientPt.y <= rc.bottom + pad) {
            return i;
        }
    }
    return -1;
}

int OcrResultWindow::hitTestCanvasQrCode(POINT clientPt, const D2D1_RECT_F& canvasPane) const noexcept {
    if (m_ocrQrCodes.empty() || (m_showingTranslated && !m_peekingOriginal)) return -1;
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
    clearCanvasCharSelection();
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
    if (effectiveViewMode() == OcrViewMode::Split) {
        const int row = textRowForInPlaceLine(index);
        if (row >= 0) scrollTextLineIntoView(row);
    }
    if (m_hwnd && IsWindowVisible(m_hwnd)) render();
}

int OcrResultWindow::textRowForInPlaceLine(int index) const noexcept {
    const int row = m_document.primaryTextRowForOcrLine(index);
    return (row >= 0 && row < static_cast<int>(m_lines.size())) ? row : -1;
}

std::vector<int> OcrResultWindow::textRowsForInPlaceLine(int index) const {
    return m_document.textRowsForOcrLine(index);
}

std::vector<int> OcrResultWindow::inPlaceLinesForTextRow(int textRow) const {
    return m_document.ocrLinesForTextRow(textRow);
}

void OcrResultWindow::resetResultText(const std::string& text, OcrTextSource source) {
    const bool isZh = tools3000::core::isUiLanguageChinese();
    const std::string loadingLabel = tools3000::core::trUtf8CstrFor(isZh, "正在识别...", "Recognizing...");
    m_isLoadingState = (source == OcrTextSource::Loading) || (text == loadingLabel);
    m_loadingSpinAngle = 0.0f;
    m_loadingStartTick = m_isLoadingState ? GetTickCount64() : 0;
    if (m_hwnd) {
        if (m_isLoadingState) SetTimer(m_hwnd, LoadingAnimTimerIdWb, LoadingAnimIntervalMsWb, nullptr);
        else KillTimer(m_hwnd, LoadingAnimTimerIdWb);
    }
    const std::string defaultMode = OcrEngine::loadConfiguredLineBreakMode();
    const bool shouldMerge = !m_isLoadingState && isOcrBody(text, source) &&
                             (defaultMode != OcrEngine::kLineBreakModePreserve);
    m_document.load(m_ocrLines, text, source, defaultMode, shouldMerge);
    m_hoverLineIndex = m_hoverLineCopyBtn = m_pressedLineCopyBtn = m_copiedLineIndex = -1;
    m_scrollY = 0.0f;
    clearSelection();
}

void OcrResultWindow::setCanvasCharSelection(CanvasCharPos anchor, CanvasCharPos caret) {
    if (m_ocrLines.empty() || !anchor.isValid() || !caret.isValid()) {
        clearCanvasCharSelection();
        return;
    }
    const int maxLine = static_cast<int>(m_ocrLines.size()) - 1;
    anchor.line = std::clamp(anchor.line, 0, maxLine);
    caret.line = std::clamp(caret.line, 0, maxLine);
    anchor.charIdx = (std::min)(anchor.charIdx, OcrEngine::countUtf8Codepoints(m_ocrLines[anchor.line].text));
    caret.charIdx = (std::min)(caret.charIdx, OcrEngine::countUtf8Codepoints(m_ocrLines[caret.line].text));
    m_canvasSelAnchor = anchor;
    m_canvasSelCaret = caret;
    if (m_canvasSelAnchor != m_canvasSelCaret) {
        m_selectedCanvasLines.clear();
    }
    if (m_hwnd && IsWindowVisible(m_hwnd)) render();
}

void OcrResultWindow::clearCanvasCharSelection() noexcept {
    m_canvasSelAnchor = {};
    m_canvasSelCaret = {};
    m_isCanvasCharSelecting = false;
}

std::string OcrResultWindow::selectedInPlaceTextUtf8() const {
    if (hasCanvasCharSelection()) {
        const CanvasCharPos start = (m_canvasSelAnchor < m_canvasSelCaret) ? m_canvasSelAnchor : m_canvasSelCaret;
        const CanvasCharPos end = (m_canvasSelAnchor < m_canvasSelCaret) ? m_canvasSelCaret : m_canvasSelAnchor;
        const int maxLine = static_cast<int>(m_ocrLines.size()) - 1;
        const int sLine = std::clamp(start.line, 0, maxLine);
        const int eLine = std::clamp(end.line, 0, maxLine);

        std::string out;
        for (int i = sLine; i <= eLine; ++i) {
            if (i > sLine) out += "\r\n";
            const size_t cpCount = OcrEngine::countUtf8Codepoints(m_ocrLines[i].text);
            const size_t c0 = (i == sLine) ? (std::min)(start.charIdx, cpCount) : 0u;
            const size_t c1 = (i == eLine) ? (std::min)(end.charIdx, cpCount) : cpCount;
            if (c1 > c0) {
                out += OcrEngine::sliceUtf8Codepoints(m_ocrLines[i].text, c0, c1);
            }
        }
        return out;
    }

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

std::string OcrResultWindow::selectAndCopyCanvasWordAt(POINT clientPt) {
    if (m_ocrLines.empty() || !m_hwnd) return {};
    RECT client{};
    GetClientRect(m_hwnd, &client);
    D2D1_RECT_F canvasPane{}, textPane{};
    computePaneRects(client.right - client.left, client.bottom - client.top, canvasPane, textPane);
    const int hitLine = hitTestCanvasOcrLine(clientPt, canvasPane);
    if (hitLine < 0 || hitLine >= static_cast<int>(m_ocrLines.size())) return {};

    const CanvasCharPos pos = hitTestCanvasCharPosition(clientPt, canvasPane);
    const auto cps = OcrEngine::splitUtf8Codepoints(m_ocrLines[hitLine].text);
    if (cps.empty()) return {};

    size_t pivot = (pos.charIdx >= cps.size()) ? (cps.size() - 1) : pos.charIdx;
    auto cpClass = [&](size_t idx) -> int {
        const std::wstring w = tools3000::core::WinUtils::utf8ToWstring(cps[idx]);
        return w.empty() ? 0 : classifyCanvasWordChar(w[0]);
    };
    if (cpClass(pivot) == 0 && pivot > 0 && cpClass(pivot - 1) != 0) {
        --pivot;
    }
    const int cls = cpClass(pivot);
    size_t wStart = 0;
    size_t wEnd = cps.size();
    if (cls != 0) {
        wStart = pivot;
        while (wStart > 0 && cpClass(wStart - 1) == cls) --wStart;
        wEnd = pivot + 1;
        while (wEnd < cps.size() && cpClass(wEnd) == cls) ++wEnd;
    }

    m_selectedCanvasLines.clear();
    m_canvasSelAnchor = {hitLine, wStart};
    m_canvasSelCaret = {hitLine, wEnd};
    const std::string wordUtf8 = selectedInPlaceTextUtf8();
    if (!wordUtf8.empty()) {
        const bool zh = tools3000::core::isUiLanguageChinese();
        m_copySucceeded = tools3000::core::WinUtils::copyToClipboard(wordUtf8);
        m_copiedLineIndex = -1;
        m_copiedSelection = false;
        m_copiedWord = true;
        m_copiedTime = GetTickCount64();
        setTransientNotice(tools3000::core::trWCstrFor(zh, L"已复制词块", L"Word copied"), CopyStateDurationMsWb);
    }
    if (m_hwnd && IsWindowVisible(m_hwnd)) render();
    return wordUtf8;
}

void OcrResultWindow::scrollTextLineIntoView(int lineIdx) {
    if (lineIdx < 0 || lineIdx >= static_cast<int>(m_lines.size()) || !m_hwnd) return;
    RECT client{};
    GetClientRect(m_hwnd, &client);
    D2D1_RECT_F canvasPane{}, textPane{};
    computePaneRects(client.right - client.left, client.bottom - client.top, canvasPane, textPane);
    const float vpH = (textPane.bottom > textPane.top)
        ? (textPane.bottom - textPane.top)
        : (std::max)(1.0f, static_cast<float>(client.bottom - client.top) -
                           (OcrResultStyle::BaseHeaderHeight + OcrResultStyle::BaseFooterHeight) * m_scale);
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

    resetWorkbenchRuntimeState(/*clearCallbacks=*/true);
    m_sourceImageRaw = previewCopy.empty() ? cv::Mat{} : previewCopy.clone();
    m_sourceImageBgra = ensurePremultipliedBgra(previewCopy);
    m_waitingDeepOcrUpgrade = false;
    m_deepOcrRerunInFlight = false;
    ++m_deepOcrRerunGeneration;
    if (m_hwnd) KillTimer(m_hwnd, DeepOcrPollTimerIdWb);

    const bool isZh = tools3000::core::isUiLanguageChinese();
    const std::string loadingLabel = tools3000::core::trUtf8CstrFor(isZh, "正在识别...", "Recognizing...");
    resetResultText(loadingLabel, OcrTextSource::Loading);
    m_statusBadge = statusBadge;
    m_statusDetail.clear();
    m_copiedTime = 0;
    m_transientNotice.clear();
    m_transientNoticeUntil = 0;
    resetColorBrushes();
    uploadWorkbenchBitmaps();

    if (!alreadyVisible || hasAnchor) {
        updatePlacement();
    } else {
        rebuildTextLayout();
    }
    syncImeState(true);
    if (!alreadyVisible) {
        m_showTime = GetTickCount64();
        m_currentAlpha = 0.0f;
        ShowWindow(m_hwnd, SW_SHOW);
        SetTimer(m_hwnd, FadeTimerIdWb, FadeIntervalMsWb, nullptr);
    } else {
        if (IsIconic(m_hwnd)) ShowWindow(m_hwnd, SW_RESTORE);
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

    resetWorkbenchRuntimeState(/*clearCallbacks=*/false);
    m_sourceImageRaw = payload.sourceImage.empty() ? cv::Mat{} : payload.sourceImage.clone();
    m_sourceImageBgra = ensurePremultipliedBgra(payload.sourceImage);
    m_ocrLines = payload.lines;
    m_ocrQrCodes = payload.qrCodes;
    m_translation = payload.initialTranslation;
    m_translatedImageRaw = m_translation.translatedImage.empty() ? cv::Mat{} : m_translation.translatedImage.clone();
    m_translatedImageBgra = ensurePremultipliedBgra(m_translation.translatedImage);
    m_showingTranslated = payload.autoOpenTranslated && m_translation.valid();
    if (m_showingTranslated && m_viewMode == OcrViewMode::Text && !m_sourceImageBgra.empty()) {
        m_viewMode = OcrViewMode::InPlace;
    }
    m_onPinToDesktop = payload.onPinToDesktop;
    m_onPinTextToDesktop = payload.onPinTextToDesktop;
    m_onRequestTranslate = payload.onRequestTranslate;
    m_onRequestTranslateText = payload.onRequestTranslateText;
    m_onRequestReRecognize = payload.onRequestReRecognize;
    m_onRequestSpeakTts = payload.onRequestSpeakTts;
    m_onRequestLookupOrSearch = payload.onRequestLookupOrSearch;
    m_onRequestRoiReRecognize = payload.onRequestRoiReRecognize;
    m_onRequestVlmOcr = payload.onRequestVlmOcr;
    m_onDroppedImageFile = payload.onDroppedImageFile;
    m_onEditTranslatedBlock = payload.onEditTranslatedBlock;
    m_engineSources = payload.engineSources;
    const bool wasAutoRerun = m_deepOcrRerunInFlight;
    m_deepOcrRerunInFlight = false;
    if (!wasAutoRerun) {
        ++m_deepOcrRerunGeneration;
        m_waitingDeepOcrUpgrade = false;
    }

    auto result = payload.fullText.empty()
        ? collectOcrPageText(m_ocrLines, m_ocrQrCodes)
        : OcrPageText{payload.fullText, payload.textSource};
    if (result.source == OcrTextSource::Body &&
        std::none_of(m_ocrLines.begin(), m_ocrLines.end(), [](const OcrResult& line) {
            return isOcrBody(line.text, OcrTextSource::Body);
        })) {
        result.source = m_ocrQrCodes.empty() ? OcrTextSource::Notice : OcrTextSource::QrCode;
    }
    if (result.text.empty()) {
        const bool zh = tools3000::core::isUiLanguageChinese();
        result.text = tools3000::core::trUtf8CstrFor(zh, "未识别到文字", "No text recognized");
        result.source = OcrTextSource::Notice;
    }

    resetResultText(result.text, result.source);
    m_statusBadge = payload.statusBadge;
    m_statusDetail = payload.statusDetail;
    m_statusBadgeRect = {};
    m_hoverStatusBadge = false;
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
    if (!m_restoringFromHistory) {
        pushCurrentSnapshotToHistory();
    }

    updatePlacement();
    syncImeState(true);
    if (!alreadyVisible) {
        m_showTime = GetTickCount64();
        m_currentAlpha = 0.0f;
        ShowWindow(m_hwnd, SW_SHOW);
        SetTimer(m_hwnd, FadeTimerIdWb, FadeIntervalMsWb, nullptr);
    } else {
        if (IsIconic(m_hwnd)) ShowWindow(m_hwnd, SW_RESTORE);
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
        updatePlacement(/*isModeSwitch=*/true);
        if (IsWindowVisible(m_hwnd)) render();
    }
}

void OcrResultWindow::resetSavedWindowSizeToAdaptive() {
    m_isMaximized = false;
    m_hasRestoreRect = false;
    tools3000::core::ConfigManager::instance().mergePatch(
        {{"ocr",
          {{"resultWindowWidthDip", 0},
           {"resultWindowHeightDip", 0},
           {"resultWindowPosValid", false},
           {"resultWindowMonitor", ""}}}},
        "/ocr");
    updatePlacement(/*isModeSwitch=*/false);
    const bool zh = tools3000::core::isUiLanguageChinese();
    setTransientNotice(
        tools3000::core::trWCstrFor(
            zh,
            L"已恢复自适应尺寸并居中",
            L"Restored adaptive size and centered"),
        CopyStateDurationMsWb);
    if (m_hwnd && IsWindowVisible(m_hwnd)) {
        render();
    }
}

void OcrResultWindow::persistWindowGeometryDelta(int startX, int startY, int startW, int startH) {
    if (!m_hwnd || m_updatingPlacement || m_isMaximized || IsZoomed(m_hwnd)) return;
    RECT wr{};
    if (!GetWindowRect(m_hwnd, &wr)) return;

    HMONITOR mon = MonitorFromWindow(m_hwnd, MONITOR_DEFAULTTONEAREST);
    if (!mon) mon = tools3000::core::dpi::activeMonitor();
    const RECT workArea = tools3000::core::dpi::workArea(mon);
    const float scale = (m_scale > 0.25f)
        ? m_scale
        : tools3000::core::WinUtils::getUiScaleForMonitor(mon);
    const int margin = tools3000::core::dpi::scaleMetric(OcrResultStyle::BaseScreenMargin, scale);

    auto& cfg = tools3000::core::ConfigManager::instance();
    const bool rememberSize = cfg.get<bool>(OcrResultGeometryPolicy::kRememberSizeKey, true);
    const OcrResultPlacementMode placementMode = OcrResultGeometryPolicy::parsePlacementMode(
        cfg.get<std::string>(OcrResultGeometryPolicy::kPlacementModeKey, "remember"));
    const OcrGeometryDelta delta = OcrResultGeometryPolicy::computeGeometryDelta(
        rememberSize, placementMode, startX, startY, startW, startH, wr, workArea, scale, margin, mon);
    if (delta.empty()) return;

    nlohmann::json ocrPatch = nlohmann::json::object();
    if (delta.hasSize) {
        ocrPatch["resultWindowWidthDip"] = delta.widthDip;
        ocrPatch["resultWindowHeightDip"] = delta.heightDip;
    }
    if (delta.hasPosition) {
        ocrPatch["resultWindowPosValid"] = true;
        ocrPatch["resultWindowPosXRatio"] = delta.posXRatio;
        ocrPatch["resultWindowPosYRatio"] = delta.posYRatio;
        ocrPatch["resultWindowMonitor"] = delta.monitorDevice;
    }
    cfg.mergePatch({{"ocr", ocrPatch}}, "/ocr");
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
                m_translatedImageRaw = m_translation.translatedImage.empty()
                    ? cv::Mat{} : m_translation.translatedImage.clone();
                m_translatedImageBgra = ensurePremultipliedBgra(m_translation.translatedImage);
                uploadWorkbenchBitmaps();
                m_showingTranslated = true;
                m_peekingOriginal = false;
                m_roiSelectMode = false;
                cancelEditTranslatedBlock();
                if (m_currentHistoryIndex >= 0 && m_currentHistoryIndex < static_cast<int>(m_history.size())) {
                    m_history[static_cast<size_t>(m_currentHistoryIndex)].translation = m_translation;
                }
                if (m_viewMode == OcrViewMode::Text && hasWorkbenchImage()) {
                    m_viewMode = OcrViewMode::InPlace;
                    updatePlacement(/*isModeSwitch=*/true);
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
    m_peekingOriginal = false;
    cancelEditTranslatedBlock();
    m_showingTranslated = !m_showingTranslated;
    if (m_showingTranslated) {
        m_roiSelectMode = false;
    }
    if (m_showingTranslated && m_viewMode == OcrViewMode::Text && hasWorkbenchImage()) {
        m_viewMode = OcrViewMode::InPlace;
        updatePlacement(/*isModeSwitch=*/true);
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

void OcrResultWindow::setPeekOriginal(bool peeking) {
    if (!m_showingTranslated || !m_translation.valid()) {
        if (m_peekingOriginal) {
            m_peekingOriginal = false;
            if (m_hwnd && IsWindowVisible(m_hwnd)) render();
        }
        return;
    }
    if (m_peekingOriginal == peeking) return;
    m_peekingOriginal = peeking;
    if (m_hwnd && IsWindowVisible(m_hwnd)) render();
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
    const OcrTableGrid table = m_document.buildEffectiveTable();
    if (!table.isTable) return false;
    const bool ok = OcrTableReconstructor::copyTableToClipboard(table, m_hwnd);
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

void OcrResultWindow::setTransientNotice(std::wstring notice, uint64_t durationMs) {
    m_transientNotice = std::move(notice);
    m_transientNoticeUntil = GetTickCount64() + durationMs;
    if (m_hwnd) {
        SetTimer(m_hwnd, CopyStateTimerIdWb, static_cast<UINT>(durationMs), nullptr);
        if (IsWindowVisible(m_hwnd)) render();
    }
}

std::string OcrResultWindow::cleanOcrText(std::string_view input, bool stripBlankLines, bool collapseSpaces) {
    return OcrWorkbenchDocument::cleanOcrText(input, stripBlankLines, collapseSpaces);
}

std::string OcrResultWindow::regexReplaceOcrText(std::string_view input,
                                                 std::string_view pattern,
                                                 std::string_view replacement,
                                                 bool& outOk) {
    return OcrWorkbenchDocument::regexReplaceOcrText(input, pattern, replacement, outOk);
}

bool OcrResultWindow::isSupportedDroppedImagePath(const std::wstring& path) noexcept {
    if (path.empty()) return false;
    try {
        const std::wstring ext = tools3000::core::WinUtils::toLower(
            std::filesystem::path(path).extension().wstring());
        return ext == L".png" || ext == L".jpg" || ext == L".jpeg" ||
               ext == L".bmp" || ext == L".webp" || ext == L".tif" || ext == L".tiff";
    } catch (...) {
        return false;
    }
}

bool OcrResultWindow::copyTableMarkdownIfAvailable() {
    const OcrTableGrid table = m_document.buildEffectiveTable();
    if (!table.isTable) return false;
    const bool ok = OcrTableReconstructor::copyMarkdownTableToClipboard(table, m_hwnd);
    m_copySucceeded = ok;
    m_copiedLineIndex = -1;
    m_copiedSelection = false;
    m_copiedWord = false;
    m_copiedTime = GetTickCount64();
    const bool zh = tools3000::core::isUiLanguageChinese();
    setTransientNotice(
        ok ? tools3000::core::trWCstrFor(zh, L"已复制 Markdown 表格", L"Markdown table copied")
           : tools3000::core::trWCstrFor(zh, L"表格复制失败", L"Table copy failed"),
        CopyStateDurationMsWb);
    return ok;
}

bool OcrResultWindow::exportTableCsvToPath(const std::wstring& filePath) {
    const OcrTableGrid table = m_document.buildEffectiveTable();
    if (!table.isTable || filePath.empty()) return false;
    return OcrTableReconstructor::exportTableToCsvFile(table, filePath);
}

bool OcrResultWindow::exportTableCsvWithDialog() {
    if (!m_document.hasTable()) return false;
    const bool zh = tools3000::core::isUiLanguageChinese();

    tools3000::core::FileDialogRequest req;
    req.mode = tools3000::core::FileDialogMode::SaveFile;
    req.ownerHwnd = m_hwnd;
    req.defaultExtension = L"csv";
    req.defaultFileName = buildTimestampedExportName(L"Tools3000_Table", L"csv");
    req.initialDirectory = resolveConfiguredSaveDir();
    req.filters = {
        {tools3000::core::trWCstrFor(zh, L"CSV 表格 (*.csv)", L"CSV Spreadsheet (*.csv)"), L"*.csv"},
    };
    const auto dlgRes = tools3000::core::OutOfProcessFileDialog::show(req);
    if (dlgRes.cancelled) return false;
    if (!dlgRes.accepted || dlgRes.selectedPath.empty()) {
        setTransientNotice(
            tools3000::core::trWCstrFor(zh, L"无法打开保存对话框", L"Unable to open save dialog"),
            2200ULL);
        return false;
    }
    std::filesystem::path outPath = dlgRes.selectedPath;
    if (outPath.extension().empty()) {
        outPath += L".csv";
    }
    const bool ok = exportTableCsvToPath(outPath.wstring());
    setTransientNotice(
        ok ? tools3000::core::trWCstrFor(zh, L"CSV 表格已导出", L"CSV exported")
           : tools3000::core::trWCstrFor(zh, L"CSV 导出失败", L"CSV export failed"),
        2200ULL);
    return ok;
}

bool OcrResultWindow::copyTranslatedImage() {
    const cv::Mat& img = !m_translatedImageRaw.empty() ? m_translatedImageRaw : m_translation.translatedImage;
    if (img.empty()) return false;
    const bool ok = copyMatAsDibAndPngToClipboard(img, m_hwnd);
    const bool zh = tools3000::core::isUiLanguageChinese();
    setTransientNotice(
        ok ? tools3000::core::trWCstrFor(zh, L"已复制译图", L"Translated image copied")
           : tools3000::core::trWCstrFor(zh, L"复制失败", L"Copy failed"),
        CopyStateDurationMsWb);
    return ok;
}

bool OcrResultWindow::saveTranslatedImageToPath(const std::wstring& filePath) {
    const cv::Mat& img = !m_translatedImageRaw.empty() ? m_translatedImageRaw : m_translation.translatedImage;
    if (img.empty() || filePath.empty()) return false;

    std::filesystem::path outPath(filePath);
    std::wstring ext = tools3000::core::WinUtils::toLower(outPath.extension().wstring());
    if (ext.empty()) {
        ext = L".png";
        outPath += ext;
    }
    const GUID fmt = (ext == L".jpg" || ext == L".jpeg")
        ? GUID_ContainerFormatJpeg
        : GUID_ContainerFormatPng;

    std::vector<uint8_t> encoded;
    if (!encodeMatWithWic(img, fmt, encoded) || encoded.empty()) {
        LOG_WARN("OcrResultWindow: failed to encode translated image via WIC");
        return false;
    }
    const std::string bytes(reinterpret_cast<const char*>(encoded.data()), encoded.size());
    const bool ok = tools3000::core::WinUtils::atomicWriteFileWithFlush(outPath.wstring(), bytes);
    if (ok) {
        LOG_INFO("OcrResultWindow: saved translated image to {}",
                 tools3000::core::WinUtils::pathToUtf8(outPath));
    }
    return ok;
}

bool OcrResultWindow::saveTranslatedImage() {
    const cv::Mat& img = !m_translatedImageRaw.empty() ? m_translatedImageRaw : m_translation.translatedImage;
    if (img.empty()) return false;
    const bool zh = tools3000::core::isUiLanguageChinese();

    tools3000::core::FileDialogRequest req;
    req.mode = tools3000::core::FileDialogMode::SaveFile;
    req.ownerHwnd = m_hwnd;
    req.defaultExtension = L"png";
    req.defaultFileName = buildTimestampedExportName(L"Tools3000_Translated", L"png");
    req.initialDirectory = resolveConfiguredSaveDir();
    req.filters = {
        {tools3000::core::trWCstrFor(zh, L"PNG 图片 (*.png)", L"PNG Image (*.png)"), L"*.png"},
        {tools3000::core::trWCstrFor(zh, L"JPEG 图片 (*.jpg;*.jpeg)", L"JPEG Image (*.jpg;*.jpeg)"), L"*.jpg;*.jpeg"},
    };
    const auto dlgRes = tools3000::core::OutOfProcessFileDialog::show(req);
    if (dlgRes.cancelled) return false;
    if (!dlgRes.accepted || dlgRes.selectedPath.empty()) {
        setTransientNotice(
            tools3000::core::trWCstrFor(zh, L"无法打开保存对话框", L"Unable to open save dialog"),
            2200ULL);
        return false;
    }
    std::filesystem::path targetPath = dlgRes.selectedPath;
    if (targetPath.extension().empty()) {
        targetPath += (dlgRes.selectedFilterIndex == 2) ? L".jpg" : L".png";
    }
    const bool ok = saveTranslatedImageToPath(targetPath.wstring());
    setTransientNotice(
        ok ? tools3000::core::trWCstrFor(zh, L"译图已保存", L"Translated image saved")
           : tools3000::core::trWCstrFor(zh, L"保存失败", L"Save failed"),
        2200ULL);
    return ok;
}

bool OcrResultWindow::applyTextCleanup(bool stripBlankLines, bool collapseSpaces) {
    if (m_isLoadingState || m_document.textUtf8().empty()) return false;
    const bool zh = tools3000::core::isUiLanguageChinese();
    bool changed = false;
    if (stripBlankLines) {
        changed = m_document.stripBlankLines() || changed;
    }
    if (collapseSpaces) {
        changed = m_document.collapseExtraSpaces() || changed;
    }
    if (!changed) {
        setTransientNotice(
            stripBlankLines && !collapseSpaces
                ? tools3000::core::trWCstrFor(zh, L"未发现空行", L"No blank lines found")
                : tools3000::core::trWCstrFor(zh, L"未发现多余空格", L"No extra spaces found"),
            1800ULL);
        return false;
    }
    clearSelection();
    rebuildTextLayout();
    setTransientNotice(
        stripBlankLines && !collapseSpaces
            ? tools3000::core::trWCstrFor(zh, L"已去除空行", L"Blank lines stripped")
            : tools3000::core::trWCstrFor(zh, L"已去除多余空格", L"Extra spaces collapsed"),
        1800ULL);
    return true;
}

bool OcrResultWindow::applyChineseScriptConvert() {
    if (m_document.textUtf8().empty()) return false;
    const bool zh = tools3000::core::isUiLanguageChinese();
    const auto profileStr = tools3000::core::ConfigManager::instance().get<std::string>(
        "/translate/zhConvertProfile", "standard");
    const auto profile = tools3000::core::text::ChineseScriptConverter::parseProfile(profileStr);
    const auto outcome = m_document.convertChineseScript(profile);
    if (!outcome.changed) {
        setTransientNotice(tools3000::core::trWCstrFor(zh, L"文本无需简繁转换", L"No script conversion needed"), 1800ULL);
        return false;
    }
    clearSelection();
    rebuildTextLayout();
    setTransientNotice(
        outcome.toTraditional
            ? tools3000::core::trWCstrFor(zh, L"已转换为繁体中文", L"Converted to Traditional Chinese")
            : tools3000::core::trWCstrFor(zh, L"已转换为简体中文", L"Converted to Simplified Chinese"),
        1800ULL);
    return true;
}

bool OcrResultWindow::copyCleanText() {
    const std::string base = hasSelection()
        ? selectedTextUtf8()
        : (hasRowSelection() ? selectedRowsTextUtf8() : m_document.textUtf8());
    if (base.empty()) return false;
    const std::string cleaned = cleanOcrText(base, /*stripBlankLines=*/true, /*collapseSpaces=*/true);
    const bool ok = !cleaned.empty() && tools3000::core::WinUtils::copyToClipboard(cleaned);
    const bool zh = tools3000::core::isUiLanguageChinese();
    setTransientNotice(
        ok ? tools3000::core::trWCstrFor(zh, L"已纯净化复制", L"Clean text copied")
           : tools3000::core::trWCstrFor(zh, L"复制失败", L"Copy failed"),
        CopyStateDurationMsWb);
    return ok;
}

bool OcrResultWindow::applyRegexReplace(const std::string& pattern, const std::string& replacement) {
    const bool zh = tools3000::core::isUiLanguageChinese();
    bool ok = false;
    const bool changed = m_document.regexReplace(pattern, replacement, ok);
    if (!ok) {
        setTransientNotice(
            tools3000::core::trWCstrFor(zh, L"正则表达式无效", L"Invalid regex pattern"),
            2200ULL);
        return false;
    }
    if (!changed) {
        setTransientNotice(
            tools3000::core::trWCstrFor(zh, L"未找到匹配项", L"No match found"),
            1800ULL);
        return false;
    }
    clearSelection();
    rebuildTextLayout();
    setTransientNotice(tools3000::core::trWCstrFor(zh, L"替换完成", L"Replaced"), 1800ULL);
    return true;
}

void OcrResultWindow::toggleFindReplaceBar(bool visible) {
    if (m_findReplaceVisible == visible) return;
    m_findReplaceVisible = visible;
    syncImeState(false);
    if (visible) {
        m_findFocusField = 0;
        if (effectiveViewMode() == OcrViewMode::InPlace) {
            setViewMode(OcrViewMode::Split, false);
        }
    }
    rebuildTextLayout();
    if (m_hwnd && IsWindowVisible(m_hwnd)) render();
}

void OcrResultWindow::setRoiSelectMode(bool enabled) {
    if (enabled && (!hasWorkbenchImage() || !m_onRequestRoiReRecognize)) {
        m_roiSelectMode = false;
        return;
    }
    if (enabled) {
        m_showingTranslated = false;
        m_peekingOriginal = false;
        cancelEditTranslatedBlock();
        if (effectiveViewMode() == OcrViewMode::Text) {
            setViewMode(OcrViewMode::InPlace, false);
        }
    }
    m_roiSelectMode = enabled;
    m_isDrawingRoi = false;
    if (m_hwnd && IsWindowVisible(m_hwnd)) render();
}

bool OcrResultWindow::triggerRoiReRecognize(const cv::Rect& imageRoi) {
    if (!m_onRequestRoiReRecognize || m_sourceImageRaw.empty()) return false;
    const cv::Rect bounds(0, 0, m_sourceImageRaw.cols, m_sourceImageRaw.rows);
    const cv::Rect roi = imageRoi & bounds;
    if (roi.width < 6 || roi.height < 6) return false;

    const uint64_t reqId = ++m_roiRequestId;
    m_roiRecognizeInFlight = true;
    m_roiSelectMode = false;
    m_isDrawingRoi = false;
    if (m_hwnd) {
        SetTimer(m_hwnd, LoadingAnimTimerIdWb, LoadingAnimIntervalMsWb, nullptr);
        if (IsWindowVisible(m_hwnd)) render();
    }

    cv::Mat roiImg = m_sourceImageRaw(roi).clone();
    auto cb = m_onRequestRoiReRecognize;
    cb(roiImg, [this, reqId, roi](bool ok, std::vector<OcrResult> roiLines, std::string roiText) {
        auto apply = [this, reqId, roi, ok, lines = std::move(roiLines), text = std::move(roiText)]() mutable {
            if (m_roiRequestId != reqId) return;
            m_roiRecognizeInFlight = false;
            if (m_hwnd && !m_isLoadingState && !m_translatingInFlight && !m_vlmInFlight) {
                KillTimer(m_hwnd, LoadingAnimTimerIdWb);
            }
            const bool zh = tools3000::core::isUiLanguageChinese();
            std::string finalText = text;
            if (finalText.empty()) {
                for (const auto& l : lines) {
                    if (!finalText.empty()) finalText += "\r\n";
                    finalText += l.text;
                }
            }
            if (ok && !finalText.empty()) {
                if (m_textPaneTrans.showingTranslated) {
                    exitTextPaneTranslationToOriginal(false);
                }
                resetTextPaneTranslationState();
                const auto outcome = m_document.applyRoiReRecognize(roi, lines, finalText);
                if (outcome.changed) {
                    const std::string copyText = m_document.isMergeParagraphsEnabled()
                        ? formatActiveMergedModeForSelection(finalText)
                        : finalText;
                    tools3000::core::WinUtils::copyToClipboard(copyText);
                    rebuildTextLayout();
                    clearRowSelection();
                    if (!m_lines.empty() && outcome.firstAffectedRow >= 0 && outcome.lastAffectedRow >= 0) {
                        const int sLine = std::clamp(outcome.firstAffectedRow, 0, static_cast<int>(m_lines.size()) - 1);
                        const int eLine = std::clamp(outcome.lastAffectedRow, sLine, static_cast<int>(m_lines.size()) - 1);
                        m_selAnchor = {sLine, 0};
                        m_selCaret = {eLine, static_cast<UINT32>(m_lines[eLine].text.size())};
                        scrollTextLineIntoView(sLine);
                    }
                    setTransientNotice(
                        outcome.replacedInPlace
                            ? tools3000::core::trWCstrFor(zh, L"局部重识完成，已原位更新并复制", L"ROI updated in place & copied")
                            : tools3000::core::trWCstrFor(zh, L"局部重识完成，已按位置插入并复制", L"ROI inserted & copied"),
                        2600ULL);
                    return;
                }
            }
            setTransientNotice(
                tools3000::core::trWCstrFor(zh, L"局部区域未识别到文字", L"No text in selected ROI"),
                2200ULL);
        };
        auto& dispatcher = tools3000::core::MainThreadDispatcher::instance();
        if (dispatcher.isInitialized()) {
            dispatcher.post(std::move(apply));
        } else {
            apply();
        }
    });
    return true;
}

bool OcrResultWindow::triggerVlmOcr(int vlmMode) {
    if (!m_onRequestVlmOcr || m_sourceImageRaw.empty()) return false;
    if (m_vlmInFlight) return true;

    const uint64_t reqId = ++m_vlmRequestId;
    m_vlmInFlight = true;
    m_roiSelectMode = false;
    const bool zh = tools3000::core::isUiLanguageChinese();
    setTransientNotice(
        tools3000::core::trWCstrFor(zh, L"AI 识图中...", L"AI recognizing..."),
        30000ULL);
    if (m_hwnd) {
        SetTimer(m_hwnd, LoadingAnimTimerIdWb, LoadingAnimIntervalMsWb, nullptr);
    }

    cv::Mat imgCopy = m_sourceImageRaw.clone();
    auto cb = m_onRequestVlmOcr;
    cb(imgCopy, vlmMode, [this, reqId](bool ok, std::string markdownText, std::string provider, std::string error) {
        auto apply = [this, reqId, ok, md = std::move(markdownText),
                      prov = std::move(provider), err = std::move(error)]() mutable {
            if (m_vlmRequestId != reqId) return;
            m_vlmInFlight = false;
            if (m_hwnd && !m_isLoadingState && !m_translatingInFlight && !m_roiRecognizeInFlight) {
                KillTimer(m_hwnd, LoadingAnimTimerIdWb);
            }
            const bool chinese = tools3000::core::isUiLanguageChinese();
            if (ok && !md.empty()) {
                if (m_textPaneTrans.showingTranslated) {
                    exitTextPaneTranslationToOriginal(false);
                }
                resetTextPaneTranslationState();
                m_document.replaceWithAiText(md);
                clearSelection();
                if (m_viewMode == OcrViewMode::InPlace) {
                    m_viewMode = OcrViewMode::Split;
                    updatePlacement(/*isModeSwitch=*/true);
                } else {
                    rebuildTextLayout();
                }
                std::wstring notice = tools3000::core::trWCstrFor(
                    chinese, L"AI 识图完成，可一键复制", L"AI OCR ready");
                if (!prov.empty()) {
                    notice += L" (" + tools3000::core::WinUtils::utf8ToWstring(prov) + L")";
                }
                setTransientNotice(std::move(notice), 3000ULL);
            } else {
                const std::wstring errMsg = !err.empty()
                    ? tools3000::core::WinUtils::utf8ToWstring(err)
                    : std::wstring(tools3000::core::trWCstrFor(chinese, L"AI 识图失败", L"AI OCR failed"));
                setTransientNotice(errMsg, 3000ULL);
            }
        };
        auto& dispatcher = tools3000::core::MainThreadDispatcher::instance();
        if (dispatcher.isInitialized()) {
            dispatcher.post(std::move(apply));
        } else {
            apply();
        }
    });
    return true;
}

std::string OcrResultWindow::resolveActiveFocusTextUtf8() const {
    if (isTextPaneShowingTranslated()) {
        return hasSelection()
            ? selectedTextUtf8()
            : (hasRowSelection() ? selectedRowsTextUtf8() : m_document.textUtf8());
    }
    if (effectiveViewMode() == OcrViewMode::InPlace && isShowingTranslated() && !m_translation.translatedText.empty()) {
        return m_translation.translatedText;
    }
    const std::string canvasSel = selectedInPlaceTextUtf8();
    if (!canvasSel.empty()) {
        return canvasSel;
    }
    if (hasSelection()) {
        return selectedTextUtf8();
    }
    if (hasRowSelection()) {
        return selectedRowsTextUtf8();
    }
    return m_document.textUtf8();
}

bool OcrResultWindow::triggerSpeakTts() {
    if (!m_onRequestSpeakTts) return false;
    const std::string text = resolveActiveFocusTextUtf8();
    const bool zh = tools3000::core::isUiLanguageChinese();
    if (text.empty()) {
        setTransientNotice(tools3000::core::trWCstrFor(zh, L"无可朗读文本", L"No text to speak"), 1800ULL);
        return false;
    }
    auto cb = m_onRequestSpeakTts;
    cb(text);
    setTransientNotice(tools3000::core::trWCstrFor(zh, L"正在朗读...", L"Speaking..."), 1800ULL);
    return true;
}

bool OcrResultWindow::triggerLookupOrSearch() {
    if (!m_onRequestLookupOrSearch) return false;
    const std::string text = resolveActiveFocusTextUtf8();
    const bool zh = tools3000::core::isUiLanguageChinese();
    if (text.empty()) {
        setTransientNotice(tools3000::core::trWCstrFor(zh, L"无可查询文本", L"No text to look up"), 1800ULL);
        return false;
    }
    auto cb = m_onRequestLookupOrSearch;
    cb(text);
    return true;
}

bool OcrResultWindow::handleDroppedImageFile(const std::wstring& imageFilePath) {
    if (!isSupportedDroppedImagePath(imageFilePath)) return false;
    LOG_INFO("OcrResultWindow: received dropped image file: {}",
             tools3000::core::WinUtils::wstringToUtf8(imageFilePath));
    if (!m_onDroppedImageFile) return false;
    const bool zh = tools3000::core::isUiLanguageChinese();
    setTransientNotice(
        tools3000::core::trWCstrFor(zh, L"正在识别拖入图片...", L"Recognizing dropped image..."),
        3000ULL);
    auto cb = m_onDroppedImageFile;
    cb(imageFilePath);
    return true;
}

void OcrResultWindow::pushCurrentSnapshotToHistory() {
    if (m_sourceImageRaw.empty() && m_document.textUtf8().empty()) return;

    OcrHistorySnapshot snap{};
    snap.sourceImageRaw = m_sourceImageRaw.empty() ? cv::Mat{} : m_sourceImageRaw.clone();
    snap.lines = m_ocrLines;
    snap.qrCodes = m_ocrQrCodes;
    snap.engineSources = m_engineSources;
    snap.fullText = m_document.originalRawTextUtf8();
    snap.statusBadge = m_statusBadge;
    snap.statusDetail = m_statusDetail;
    snap.timestampLabel = formatLocalTimeHHMMSS();
    snap.translation = m_translation;

    if (m_history.size() >= kMaxHistorySnapshots) {
        m_history.erase(m_history.begin());
    }
    m_history.push_back(std::move(snap));
    m_currentHistoryIndex = static_cast<int>(m_history.size()) - 1;
}

bool OcrResultWindow::switchToHistory(size_t index) {
    if (index >= m_history.size()) return false;
    const auto& snap = m_history[index];
    OcrWorkbenchPayload payload{};
    payload.sourceImage = snap.sourceImageRaw.empty() ? cv::Mat{} : snap.sourceImageRaw.clone();
    payload.lines = snap.lines;
    payload.qrCodes = snap.qrCodes;
    payload.engineSources = snap.engineSources;
    payload.fullText = snap.fullText;
    payload.statusBadge = snap.statusBadge;
    payload.statusDetail = snap.statusDetail;
    payload.initialTranslation = snap.translation;
    payload.autoOpenTranslated = false;
    payload.onPinToDesktop = m_onPinToDesktop;
    payload.onPinTextToDesktop = m_onPinTextToDesktop;
    payload.onRequestTranslate = m_onRequestTranslate;
    payload.onRequestTranslateText = m_onRequestTranslateText;
    payload.onRequestReRecognize = m_onRequestReRecognize;
    payload.onRequestSpeakTts = m_onRequestSpeakTts;
    payload.onRequestLookupOrSearch = m_onRequestLookupOrSearch;
    payload.onRequestRoiReRecognize = m_onRequestRoiReRecognize;
    payload.onRequestVlmOcr = m_onRequestVlmOcr;
    payload.onDroppedImageFile = m_onDroppedImageFile;
    payload.onEditTranslatedBlock = m_onEditTranslatedBlock;

    m_currentHistoryIndex = static_cast<int>(index);
    m_restoringFromHistory = true;
    showWorkbenchResult(payload, nullptr);
    m_restoringFromHistory = false;
    return true;
}

void OcrResultWindow::clearHistory() {
    m_history.clear();
    m_history.shrink_to_fit();
    m_currentHistoryIndex = -1;
}

void OcrResultWindow::showHistoryPopupMenu(POINT screenPt) {
    if (!m_hwnd || !IsWindow(m_hwnd) || m_history.empty()) return;
    tools3000::core::WinUtils::applyNativeMenuTheme();
    HMENU menu = CreatePopupMenu();
    if (!menu) return;

    constexpr UINT kBaseId = 6200;
    // 最新记录优先显示在菜单顶部
    for (int i = static_cast<int>(m_history.size()) - 1; i >= 0; --i) {
        const auto& snap = m_history[static_cast<size_t>(i)];
        std::wstring preview = tools3000::core::WinUtils::utf8ToWstring(snap.fullText);
        for (wchar_t& ch : preview) {
            if (ch == L'\r' || ch == L'\n' || ch == L'\t') ch = L' ';
        }
        if (preview.size() > 26) {
            preview = preview.substr(0, 26) + L"...";
        }
        std::wstring itemText = L"[" + snap.timestampLabel + L"] " + preview;
        UINT flags = MF_STRING | (i == m_currentHistoryIndex ? MF_CHECKED : 0u);
        AppendMenuW(menu, flags, kBaseId + static_cast<UINT>(i), itemText.c_str());
    }
    const UINT cmd = TrackPopupMenu(
        menu, TPM_RETURNCMD | TPM_NONOTIFY | TPM_LEFTBUTTON,
        screenPt.x, screenPt.y, 0, m_hwnd, nullptr);
    DestroyMenu(menu);
    if (cmd >= kBaseId && cmd < kBaseId + static_cast<UINT>(m_history.size())) {
        switchToHistory(static_cast<size_t>(cmd - kBaseId));
    }
}

bool OcrResultWindow::beginEditTranslatedBlock(size_t blockIndex) {
    if (!m_showingTranslated || !m_translation.valid() ||
        blockIndex >= m_translation.translatedBlocks.size()) {
        return false;
    }
    m_peekingOriginal = false;
    m_editingTranslatedBlockIdx = static_cast<int>(blockIndex);
    m_inlineEditText = tools3000::core::WinUtils::utf8ToWstring(m_translation.translatedBlocks[blockIndex].text);
    m_inlineEditCaret = m_inlineEditText.size();
    m_inlineEditSelectAll = true;
    syncImeState(false);
    if (m_hwnd && IsWindowVisible(m_hwnd)) render();
    return true;
}

bool OcrResultWindow::commitEditTranslatedBlock(const std::string& newTranslatedText) {
    if (m_editingTranslatedBlockIdx < 0 ||
        static_cast<size_t>(m_editingTranslatedBlockIdx) >= m_translation.translatedBlocks.size()) {
        cancelEditTranslatedBlock();
        return false;
    }
    const size_t idx = static_cast<size_t>(m_editingTranslatedBlockIdx);
    m_editingTranslatedBlockIdx = -1;
    m_inlineEditText.clear();
    m_inlineEditCaret = 0;
    m_inlineEditSelectAll = false;
    m_inlineEditBoxRect = {};
    syncImeState(false);

    if (m_onEditTranslatedBlock && !m_translatedImageRaw.empty() && !m_sourceImageRaw.empty()) {
        cv::Mat updated = m_onEditTranslatedBlock(m_translatedImageRaw, m_sourceImageRaw, idx, newTranslatedText);
        if (!updated.empty()) {
            m_translatedImageRaw = std::move(updated);
            m_translation.translatedImage = m_translatedImageRaw.clone();
            m_translatedImageBgra = ensurePremultipliedBgra(m_translatedImageRaw);
            uploadWorkbenchBitmaps();
        }
    }

    m_translation.translatedBlocks[idx].text = newTranslatedText;
    std::string rebuilt;
    for (const auto& blk : m_translation.translatedBlocks) {
        if (blk.text.empty()) continue;
        if (!rebuilt.empty()) rebuilt += "\r\n";
        rebuilt += blk.text;
    }
    m_translation.translatedText = std::move(rebuilt);
    if (m_currentHistoryIndex >= 0 && m_currentHistoryIndex < static_cast<int>(m_history.size())) {
        m_history[static_cast<size_t>(m_currentHistoryIndex)].translation = m_translation;
    }

    const bool zh = tools3000::core::isUiLanguageChinese();
    setTransientNotice(tools3000::core::trWCstrFor(zh, L"译文块已更新", L"Block updated"), 1800ULL);
    return true;
}

bool OcrResultWindow::commitEditTranslatedBlock() {
    return commitEditTranslatedBlock(tools3000::core::WinUtils::wstringToUtf8(m_inlineEditText));
}

void OcrResultWindow::cancelEditTranslatedBlock() {
    if (m_editingTranslatedBlockIdx < 0) return;
    m_editingTranslatedBlockIdx = -1;
    m_inlineEditText.clear();
    m_inlineEditCaret = 0;
    m_inlineEditSelectAll = false;
    m_inlineEditBoxRect = {};
    syncImeState(false);
    if (m_hwnd && IsWindowVisible(m_hwnd)) render();
}

int OcrResultWindow::hitTestActionPill(POINT clientPt) const noexcept {
    for (int i = 0; i < static_cast<int>(m_actionPills.size()); ++i) {
        const auto& r = m_actionPills[static_cast<size_t>(i)].rect;
        if (r.right > r.left && r.bottom > r.top &&
            clientPt.x >= r.left && clientPt.x <= r.right &&
            clientPt.y >= r.top && clientPt.y <= r.bottom) {
            return i;
        }
    }
    return -1;
}

void OcrResultWindow::executeActionPill(WorkbenchActionId id, const D2D1_RECT_F& pillRect) {
    switch (id) {
        case WorkbenchActionId::HistoryMenu: {
            if (m_hwnd) {
                POINT sp{static_cast<LONG>(pillRect.left), static_cast<LONG>(pillRect.bottom)};
                ClientToScreen(m_hwnd, &sp);
                showHistoryPopupMenu(sp);
            }
            break;
        }
        case WorkbenchActionId::RoiReOcr:
            setRoiSelectMode(!m_roiSelectMode);
            break;
        case WorkbenchActionId::VlmOcr:
            triggerVlmOcr(0);
            break;
        case WorkbenchActionId::SpeakTts:
            triggerSpeakTts();
            break;
        case WorkbenchActionId::LookupSearch:
            triggerLookupOrSearch();
            break;
        case WorkbenchActionId::CopyTranslatedImg:
            copyTranslatedImage();
            break;
        case WorkbenchActionId::SaveTranslatedImg:
            saveTranslatedImage();
            break;
        case WorkbenchActionId::CopyTableMd:
            copyTableMarkdownIfAvailable();
            break;
        case WorkbenchActionId::ExportTableCsv:
            exportTableCsvWithDialog();
            break;
        case WorkbenchActionId::StripBlankLines:
            applyTextCleanup(/*stripBlankLines=*/true, /*collapseSpaces=*/false);
            break;
        case WorkbenchActionId::CollapseSpaces:
            applyTextCleanup(/*stripBlankLines=*/false, /*collapseSpaces=*/true);
            break;
        case WorkbenchActionId::CleanCopy:
            copyCleanText();
            break;
        case WorkbenchActionId::ConvertChineseScript:
            applyChineseScriptConvert();
            break;
        case WorkbenchActionId::ToggleFindReplace:
            toggleFindReplaceBar(!m_findReplaceVisible);
            break;
        case WorkbenchActionId::ExecuteReplace:
            applyRegexReplace(
                tools3000::core::WinUtils::wstringToUtf8(m_findPatternWide),
                tools3000::core::WinUtils::wstringToUtf8(m_replaceTextWide));
            break;
        case WorkbenchActionId::CloseFindReplace:
            toggleFindReplaceBar(false);
            break;
        case WorkbenchActionId::UndoEdit:
            undoEdit();
            break;
        case WorkbenchActionId::RedoEdit:
            redoEdit();
            break;
        case WorkbenchActionId::RestoreOriginal:
            restoreOriginalText();
            break;
        case WorkbenchActionId::ToggleTextTranslation:
            toggleTextPaneTranslation();
            break;
    }
}

bool OcrResultWindow::handleInlineOrFindKeyDown(WPARAM wParam, bool control) {
    // 1. 优先处理译图译文块内联编辑器键盘事件
    if (m_editingTranslatedBlockIdx >= 0) {
        if (wParam == VK_ESCAPE) {
            cancelEditTranslatedBlock();
            return true;
        }
        if (wParam == VK_RETURN) {
            commitEditTranslatedBlock();
            return true;
        }
        if (control && wParam == 'A') {
            m_inlineEditSelectAll = true;
            m_inlineEditCaret = m_inlineEditText.size();
            render();
            return true;
        }
        if (control && wParam == 'V') {
            const std::wstring clip = readClipboardWideForInline(m_hwnd);
            if (!clip.empty()) {
                if (m_inlineEditSelectAll) {
                    m_inlineEditText.clear();
                    m_inlineEditCaret = 0;
                    m_inlineEditSelectAll = false;
                }
                m_inlineEditText.insert(m_inlineEditCaret, clip);
                m_inlineEditCaret += clip.size();
                render();
            }
            return true;
        }
        if (wParam == VK_BACK) {
            if (m_inlineEditSelectAll) {
                m_inlineEditText.clear();
                m_inlineEditCaret = 0;
                m_inlineEditSelectAll = false;
            } else if (m_inlineEditCaret > 0) {
                m_inlineEditText.erase(m_inlineEditCaret - 1, 1);
                --m_inlineEditCaret;
            }
            render();
            return true;
        }
        if (wParam == VK_DELETE) {
            if (m_inlineEditSelectAll) {
                m_inlineEditText.clear();
                m_inlineEditCaret = 0;
                m_inlineEditSelectAll = false;
            } else if (m_inlineEditCaret < m_inlineEditText.size()) {
                m_inlineEditText.erase(m_inlineEditCaret, 1);
            }
            render();
            return true;
        }
        if (wParam == VK_LEFT) {
            m_inlineEditSelectAll = false;
            if (m_inlineEditCaret > 0) --m_inlineEditCaret;
            render();
            return true;
        }
        if (wParam == VK_RIGHT) {
            m_inlineEditSelectAll = false;
            if (m_inlineEditCaret < m_inlineEditText.size()) ++m_inlineEditCaret;
            render();
            return true;
        }
        if (wParam == VK_HOME) {
            m_inlineEditSelectAll = false;
            m_inlineEditCaret = 0;
            render();
            return true;
        }
        if (wParam == VK_END) {
            m_inlineEditSelectAll = false;
            m_inlineEditCaret = m_inlineEditText.size();
            render();
            return true;
        }
        return true;
    }

    // 2. 轻量查找/正则替换浮层输入条键盘事件（正文光标态或整行选中态时不拦截查找条外按键）
    if (m_findReplaceVisible && !m_hasCaret && !hasRowSelection()) {
        std::wstring& field = (m_findFocusField == 0) ? m_findPatternWide : m_replaceTextWide;
        if (wParam == VK_ESCAPE) {
            toggleFindReplaceBar(false);
            return true;
        }
        if (wParam == VK_TAB) {
            m_findFocusField = (m_findFocusField == 0) ? 1 : 0;
            render();
            return true;
        }
        if (wParam == VK_RETURN) {
            applyRegexReplace(
                tools3000::core::WinUtils::wstringToUtf8(m_findPatternWide),
                tools3000::core::WinUtils::wstringToUtf8(m_replaceTextWide));
            return true;
        }
        if (control && wParam == 'V') {
            const std::wstring clip = readClipboardWideForInline(m_hwnd);
            if (!clip.empty()) {
                field += clip;
                render();
            }
            return true;
        }
        if (wParam == VK_BACK) {
            if (!field.empty()) {
                field.pop_back();
                render();
            }
            return true;
        }
        return false;
    }
    return false;
}

bool OcrResultWindow::handleInlineOrFindChar(wchar_t ch, bool control) {
    if (control || ch < 0x20 || ch == 0x7F) return false;
    if (m_editingTranslatedBlockIdx >= 0) {
        if (m_inlineEditSelectAll) {
            m_inlineEditText.clear();
            m_inlineEditCaret = 0;
            m_inlineEditSelectAll = false;
        }
        m_inlineEditText.insert(m_inlineEditCaret, 1, ch);
        ++m_inlineEditCaret;
        render();
        return true;
    }
    if (m_findReplaceVisible && !m_hasCaret && !hasRowSelection()) {
        std::wstring& field = (m_findFocusField == 0) ? m_findPatternWide : m_replaceTextWide;
        field.push_back(ch);
        render();
        return true;
    }
    return false;
}

void OcrResultWindow::renderContextToolbar(int width, float topY, bool chinese) {
    if (!m_renderTarget || !hasContextToolbar()) return;
    const float scale = m_scale;
    const float padding = effectivePadding();
    const float barH = BaseContextToolbarH * scale;
    const float pillH = 22.0f * scale;
    const float pillTop = topY + (barH - pillH) * 0.5f;
    const float gap = 6.0f * scale;
    const float maxRight = static_cast<float>(width) - padding;
    float cursorX = padding;

    auto emitPill = [&](WorkbenchActionId id, const wchar_t* label, float baseW, bool active) {
        const float w = baseW * scale;
        if (cursorX + w > maxRight) return;
        const D2D1_RECT_F rc = D2D1::RectF(cursorX, pillTop, cursorX + w, pillTop + pillH);
        const int pillIdx = static_cast<int>(m_actionPills.size());
        m_actionPills.push_back(ActionPill{id, rc, label, active});
        cursorX = rc.right + gap;

        const bool hov = (m_hoverActionPill == pillIdx);
        const float r = pillH * 0.5f;
        const auto rr = D2D1::RoundedRect(rc, r, r);
        ID2D1SolidColorBrush* bg = active
            ? m_brushAccentSubtle.Get()
            : (hov ? m_brushBtnHover.Get() : m_brushBtn.Get());
        if (bg) m_renderTarget->FillRoundedRectangle(&rr, bg);
        if (active && m_brushAccent) {
            m_renderTarget->DrawRoundedRectangle(&rr, m_brushAccent.Get(), 1.0f * scale);
        }
        ID2D1SolidColorBrush* fg = active
            ? (m_isDarkTheme ? m_brushText.Get() : m_brushAccent.Get())
            : (hov ? m_brushText.Get() : m_brushMuted.Get());
        if (m_hintFormat && fg) {
            tools3000::core::DWriteTextFormatScope pillScope(
                m_hintFormat.Get(), DWRITE_TEXT_ALIGNMENT_CENTER,
                DWRITE_PARAGRAPH_ALIGNMENT_CENTER, DWRITE_WORD_WRAPPING_NO_WRAP);
            m_renderTarget->DrawTextW(label, static_cast<UINT32>(wcslen(label)),
                                      m_hintFormat.Get(), rc, fg, D2D1_DRAW_TEXT_OPTIONS_CLIP);
        }
    };

    if (m_showingTranslated && m_translation.valid()) {
        emitPill(WorkbenchActionId::CopyTranslatedImg,
                 tools3000::core::trWCstrFor(chinese, L"复制译图", L"Copy Image"),
                 chinese ? 68.0f : 80.0f, false);
        emitPill(WorkbenchActionId::SaveTranslatedImg,
                 tools3000::core::trWCstrFor(chinese, L"保存译图", L"Save Image"),
                 chinese ? 68.0f : 78.0f, false);
        if (m_onRequestSpeakTts) {
            emitPill(WorkbenchActionId::SpeakTts,
                     tools3000::core::trWCstrFor(chinese, L"朗读", L"Speak"),
                     chinese ? 46.0f : 52.0f, false);
        }
        if (cursorX + 80.0f * scale < maxRight && m_hintFormat && m_brushMuted) {
            std::wstring tip = tools3000::core::trWCstrFor(
                chinese, L"按住 Space 透视原图", L"Hold Space: Original");
            if (!m_translation.translatedBlocks.empty()) {
                tip += L"  ·  ";
                tip += tools3000::core::trWCstrFor(
                    chinese, L"双击译块可改字", L"Double-click block to edit");
            }
            m_renderTarget->DrawTextW(
                tip.c_str(), static_cast<UINT32>(tip.size()), m_hintFormat.Get(),
                D2D1::RectF(cursorX + 4.0f * scale, pillTop, maxRight, pillTop + pillH),
                m_brushMuted.Get(), D2D1_DRAW_TEXT_OPTIONS_CLIP);
        }
    } else {
        if (m_onRequestRoiReRecognize) {
            emitPill(WorkbenchActionId::RoiReOcr,
                     tools3000::core::trWCstrFor(chinese, L"局部重识", L"ROI OCR"),
                     chinese ? 68.0f : 66.0f, m_roiSelectMode);
        }
        if (m_onRequestVlmOcr) {
            emitPill(WorkbenchActionId::VlmOcr,
                     tools3000::core::trWCstrFor(chinese, L"AI 识图", L"AI OCR"),
                     chinese ? 62.0f : 58.0f, m_vlmInFlight);
        }
        if (m_onRequestSpeakTts) {
            emitPill(WorkbenchActionId::SpeakTts,
                     tools3000::core::trWCstrFor(chinese, L"朗读", L"Speak"),
                     chinese ? 46.0f : 52.0f, false);
        }
        if (m_onRequestLookupOrSearch) {
            emitPill(WorkbenchActionId::LookupSearch,
                     tools3000::core::trWCstrFor(chinese, L"查词", L"Lookup"),
                     chinese ? 46.0f : 56.0f, false);
        }
    }
}

void OcrResultWindow::renderTextSubToolbar(const D2D1_RECT_F& textPaneArea, bool chinese) {
    m_findInputRect = {};
    m_replaceInputRect = {};
    if (!m_renderTarget || m_isLoadingState || textPaneArea.right <= textPaneArea.left) return;

    const float scale = m_scale;
    const float paneW = textPaneArea.right - textPaneArea.left;
    const float subH = textSubBarHeight(paneW);
    if (subH <= 1.0f) return;

    const float barTop = textPaneArea.top - subH;
    const float pillH = 22.0f * scale;
    const float rowStep = 26.0f * scale;
    const float gap = 4.5f * scale;
    const float maxR = textPaneArea.right;
    float cx = textPaneArea.left;
    float curRowTop = barTop + (BaseTextSubBarH * scale - pillH) * 0.5f;

    auto emitPill = [&](WorkbenchActionId id,
                        const wchar_t* label,
                        float baseW,
                        bool active,
                        bool enabled = true,
                        const wchar_t* tooltip = L"") {
        const float w = baseW * scale;
        if (cx > textPaneArea.left + 1.0f && cx + w > maxR) {
            cx = textPaneArea.left;
            curRowTop += rowStep;
        }
        if (cx + w > maxR + 2.0f) return;
        const D2D1_RECT_F rc = D2D1::RectF(cx, curRowTop, cx + w, curRowTop + pillH);
        const int idx = static_cast<int>(m_actionPills.size());
        m_actionPills.push_back(ActionPill{id, rc, label, active, enabled, tooltip ? std::wstring(tooltip) : std::wstring{}});
        cx = rc.right + gap;

        const bool hov = enabled && (m_hoverActionPill == idx);
        const float r = pillH * 0.5f;
        const auto rr = D2D1::RoundedRect(rc, r, r);
        ID2D1SolidColorBrush* bg = !enabled
            ? m_brushBtn.Get()
            : (active ? m_brushAccentSubtle.Get() : (hov ? m_brushBtnHover.Get() : m_brushBtn.Get()));
        if (bg) {
            const float prevOp = bg->GetOpacity();
            if (!enabled) bg->SetOpacity(prevOp * 0.45f);
            m_renderTarget->FillRoundedRectangle(&rr, bg);
            if (!enabled) bg->SetOpacity(prevOp);
        }
        if (enabled && active && m_brushAccent) {
            m_renderTarget->DrawRoundedRectangle(&rr, m_brushAccent.Get(), 1.0f * scale);
        }
        ID2D1SolidColorBrush* fg = !enabled
            ? m_brushMuted.Get()
            : (active ? (m_isDarkTheme ? m_brushText.Get() : m_brushAccent.Get())
                      : (hov ? m_brushText.Get() : m_brushMuted.Get()));
        if (m_hintFormat && fg) {
            const float prevOp = fg->GetOpacity();
            if (!enabled) fg->SetOpacity(prevOp * 0.40f);
            tools3000::core::DWriteTextFormatScope pillScope(
                m_hintFormat.Get(), DWRITE_TEXT_ALIGNMENT_CENTER,
                DWRITE_PARAGRAPH_ALIGNMENT_CENTER, DWRITE_WORD_WRAPPING_NO_WRAP);
            m_renderTarget->DrawTextW(label, static_cast<UINT32>(wcslen(label)),
                                      m_hintFormat.Get(), rc, fg, D2D1_DRAW_TEXT_OPTIONS_CLIP);
            if (!enabled) fg->SetOpacity(prevOp);
        }
    };

    // 事务级历史控制组（撤销 / 重做 / 还原原文，不可用时灰显禁用态，Hover 提示快捷键）
    emitPill(WorkbenchActionId::UndoEdit,
             tools3000::core::trWCstrFor(chinese, L"撤销", L"Undo"),
             chinese ? 38.0f : 44.0f, false, canUndoEdit(),
             tools3000::core::trWCstrFor(chinese, L"撤销上一步 (Ctrl+Z)", L"Undo (Ctrl+Z)"));
    emitPill(WorkbenchActionId::RedoEdit,
             tools3000::core::trWCstrFor(chinese, L"重做", L"Redo"),
             chinese ? 38.0f : 44.0f, false, canRedoEdit(),
             tools3000::core::trWCstrFor(chinese, L"重做 (Ctrl+Y)", L"Redo (Ctrl+Y)"));
    emitPill(WorkbenchActionId::RestoreOriginal,
             tools3000::core::trWCstrFor(chinese, L"还原原文", L"Reset"),
             chinese ? 58.0f : 48.0f, false, canRestoreOriginalText(),
             tools3000::core::trWCstrFor(chinese, L"还原为初始识别原文", L"Restore original OCR text"));

    emitPill(WorkbenchActionId::StripBlankLines,
             tools3000::core::trWCstrFor(chinese, L"去空行", L"Strip Blanks"),
             chinese ? 48.0f : 74.0f, false);
    emitPill(WorkbenchActionId::CollapseSpaces,
             tools3000::core::trWCstrFor(chinese, L"去空格", L"Trim Spaces"),
             chinese ? 48.0f : 76.0f, false, true,
             tools3000::core::trWCstrFor(chinese, L"智能去除多余空格（保留英文单空格与代码缩进）", L"Smart trim extra spaces"));
    emitPill(WorkbenchActionId::CleanCopy,
             tools3000::core::trWCstrFor(chinese, L"净化复制", L"Clean Copy"),
             chinese ? 58.0f : 70.0f, false);
    emitPill(WorkbenchActionId::ConvertChineseScript,
             tools3000::core::trWCstrFor(chinese, L"简繁", L"Simp/Trad"),
             chinese ? 40.0f : 68.0f, false, true,
             tools3000::core::trWCstrFor(chinese, L"简体/繁体中文互转", L"Convert Simplified/Traditional Chinese"));
    if (hasTextSubBarTranslatePill()) {
        const bool transInFlight = m_textPaneTrans.inFlight;
        const bool transActive = m_textPaneTrans.showingTranslated;
        const bool transEnabled = transInFlight || transActive || !m_document.textUtf8().empty();
        const wchar_t* transLabel = transInFlight
            ? tools3000::core::trWCstrFor(chinese, L"翻译中...", L"Translating...")
            : (transActive
                ? tools3000::core::trWCstrFor(chinese, L"原文", L"Original")
                : tools3000::core::trWCstrFor(chinese, L"译文", L"Translate"));
        const wchar_t* transTip = transInFlight
            ? tools3000::core::trWCstrFor(chinese, L"正在翻译当前文本...", L"Translating current text...")
            : (transActive
                ? tools3000::core::trWCstrFor(chinese, L"当前显示译文，点击切回原文", L"Showing translation — click to view original")
                : tools3000::core::trWCstrFor(chinese, L"就地翻译当前文本", L"Translate text in place"));
        const float transBtnW = transInFlight
            ? (chinese ? 56.0f : 78.0f)
            : (transActive ? (chinese ? 40.0f : 56.0f) : (chinese ? 40.0f : 64.0f));
        emitPill(WorkbenchActionId::ToggleTextTranslation,
                 transLabel, transBtnW, transInFlight || transActive, transEnabled, transTip);
    }
    emitPill(WorkbenchActionId::ToggleFindReplace,
             tools3000::core::trWCstrFor(chinese, L"查找替换", L"Replace"),
             chinese ? 58.0f : 58.0f, m_findReplaceVisible, true,
             tools3000::core::trWCstrFor(chinese, L"查找与正则替换 (Ctrl+F / Ctrl+H)", L"Find & Regex Replace (Ctrl+F)"));

    // Text 独立模式无画布工具条时，将朗读与查词也直接挂在文本工具条右侧
    if (effectiveViewMode() == OcrViewMode::Text) {
        if (m_onRequestSpeakTts) {
            emitPill(WorkbenchActionId::SpeakTts,
                     tools3000::core::trWCstrFor(chinese, L"朗读", L"Speak"),
                     chinese ? 42.0f : 48.0f, false);
        }
        if (m_onRequestLookupOrSearch) {
            emitPill(WorkbenchActionId::LookupSearch,
                     tools3000::core::trWCstrFor(chinese, L"查词", L"Lookup"),
                     chinese ? 42.0f : 52.0f, false);
        }
    }

    // 轻量查找/正则替换双槽输入栏
    if (m_findReplaceVisible) {
        const float row2Top = curRowTop + pillH + 5.0f * scale;
        const float boxH = 24.0f * scale;
        const float closeW = 24.0f * scale;
        const float repBtnW = (chinese ? 48.0f : 58.0f) * scale;
        const float availInputs = (std::max)(80.0f * scale, (maxR - textPaneArea.left) - repBtnW - closeW - gap * 3.0f);
        const float eachW = (availInputs - gap) * 0.5f;

        m_findInputRect = D2D1::RectF(textPaneArea.left, row2Top, textPaneArea.left + eachW, row2Top + boxH);
        m_replaceInputRect = D2D1::RectF(m_findInputRect.right + gap, row2Top,
                                         m_findInputRect.right + gap + eachW, row2Top + boxH);
        const D2D1_RECT_F repBtnRc = D2D1::RectF(m_replaceInputRect.right + gap, row2Top,
                                                 m_replaceInputRect.right + gap + repBtnW, row2Top + boxH);
        const D2D1_RECT_F closeBtnRc = D2D1::RectF(repBtnRc.right + gap, row2Top,
                                                   repBtnRc.right + gap + closeW, row2Top + boxH);

        auto drawInputSlot = [&](const D2D1_RECT_F& rc, const std::wstring& val,
                                 const wchar_t* placeholder, bool focused) {
            const auto rr = D2D1::RoundedRect(rc, 5.0f * scale, 5.0f * scale);
            if (m_brushBtn) m_renderTarget->FillRoundedRectangle(&rr, m_brushBtn.Get());
            if (focused && m_brushAccent) {
                m_renderTarget->DrawRoundedRectangle(&rr, m_brushAccent.Get(), 1.2f * scale);
            } else if (m_brushBorder) {
                const float prevOp = m_brushBorder->GetOpacity();
                m_brushBorder->SetOpacity(0.45f);
                m_renderTarget->DrawRoundedRectangle(&rr, m_brushBorder.Get(), 0.9f * scale);
                m_brushBorder->SetOpacity(prevOp);
            }
            const D2D1_RECT_F inner = D2D1::RectF(rc.left + 6.0f * scale, rc.top, rc.right - 6.0f * scale, rc.bottom);
            if (m_hintFormat) {
                if (!val.empty()) {
                    std::wstring disp = val + (focused ? L"|" : L"");
                    m_renderTarget->DrawTextW(disp.c_str(), static_cast<UINT32>(disp.size()),
                                              m_hintFormat.Get(), inner, m_brushText.Get(), D2D1_DRAW_TEXT_OPTIONS_CLIP);
                } else {
                    m_renderTarget->DrawTextW(placeholder, static_cast<UINT32>(wcslen(placeholder)),
                                              m_hintFormat.Get(), inner, m_brushMuted.Get(), D2D1_DRAW_TEXT_OPTIONS_CLIP);
                }
            }
        };

        drawInputSlot(m_findInputRect, m_findPatternWide,
                      tools3000::core::trWCstrFor(chinese, L"查找 / 正则", L"Find / Regex"),
                      !m_hasCaret && !hasRowSelection() && m_findFocusField == 0);
        drawInputSlot(m_replaceInputRect, m_replaceTextWide,
                      tools3000::core::trWCstrFor(chinese, L"替换为", L"Replace with"),
                      !m_hasCaret && !hasRowSelection() && m_findFocusField == 1);

        const wchar_t* repLbl = tools3000::core::trWCstrFor(chinese, L"替换", L"Replace");
        const int repIdx = static_cast<int>(m_actionPills.size());
        m_actionPills.push_back(ActionPill{WorkbenchActionId::ExecuteReplace, repBtnRc, repLbl, false});
        const auto repRr = D2D1::RoundedRect(repBtnRc, 5.0f * scale, 5.0f * scale);
        if (m_brushAccentSubtle) m_renderTarget->FillRoundedRectangle(&repRr, m_hoverActionPill == repIdx ? m_brushBtnHover.Get() : m_brushAccentSubtle.Get());
        if (m_brushAccent) m_renderTarget->DrawRoundedRectangle(&repRr, m_brushAccent.Get(), 1.0f * scale);
        if (m_hintFormat && m_brushText) {
            tools3000::core::DWriteTextFormatScope repScope(
                m_hintFormat.Get(), DWRITE_TEXT_ALIGNMENT_CENTER,
                DWRITE_PARAGRAPH_ALIGNMENT_CENTER, DWRITE_WORD_WRAPPING_NO_WRAP);
            m_renderTarget->DrawTextW(repLbl, static_cast<UINT32>(wcslen(repLbl)),
                                      m_hintFormat.Get(), repBtnRc, m_brushText.Get(), D2D1_DRAW_TEXT_OPTIONS_CLIP);
        }

        const int clsIdx = static_cast<int>(m_actionPills.size());
        m_actionPills.push_back(ActionPill{WorkbenchActionId::CloseFindReplace, closeBtnRc, L"", false});
        const auto clsRr = D2D1::RoundedRect(closeBtnRc, 5.0f * scale, 5.0f * scale);
        if (m_brushBtn) m_renderTarget->FillRoundedRectangle(&clsRr, m_hoverActionPill == clsIdx ? m_brushBtnHover.Get() : m_brushBtn.Get());
        if (m_brushMuted) {
            const float xcx = (closeBtnRc.left + closeBtnRc.right) * 0.5f;
            const float xcy = (closeBtnRc.top + closeBtnRc.bottom) * 0.5f;
            const float half = 3.5f * scale;
            m_renderTarget->DrawLine(D2D1::Point2F(xcx - half, xcy - half), D2D1::Point2F(xcx + half, xcy + half), m_brushMuted.Get(), 1.3f * scale);
            m_renderTarget->DrawLine(D2D1::Point2F(xcx + half, xcy - half), D2D1::Point2F(xcx - half, xcy + half), m_brushMuted.Get(), 1.3f * scale);
        }
    }
}

void OcrResultWindow::renderInlineBlockEditor(const D2D1_RECT_F& canvasPane, bool chinese) {
    m_inlineEditBoxRect = {};
    if (!m_renderTarget || m_editingTranslatedBlockIdx < 0 ||
        static_cast<size_t>(m_editingTranslatedBlockIdx) >= m_translation.translatedBlocks.size()) {
        return;
    }
    D2D1_RECT_F imgRect{};
    float imgScale = 1.0f;
    if (!computeImageDestRect(canvasPane, imgRect, imgScale)) return;

    const float scale = m_scale;
    const auto& blk = m_translation.translatedBlocks[static_cast<size_t>(m_editingTranslatedBlockIdx)];
    D2D1_RECT_F boxRc = mapImageRectToCanvas(blk.box, imgRect, imgScale);

    const float minW = 220.0f * scale;
    const float boxW = (std::min)((canvasPane.right - canvasPane.left) - 16.0f * scale,
                                  (std::max)(minW, (boxRc.right - boxRc.left) + 24.0f * scale));
    const float inputH = 30.0f * scale;
    const float hintH = 18.0f * scale;
    const float totalH = inputH + hintH + 6.0f * scale;
    const float left = std::clamp(boxRc.left - 4.0f * scale,
                                  canvasPane.left + 8.0f * scale,
                                  (std::max)(canvasPane.left + 8.0f * scale, canvasPane.right - 8.0f * scale - boxW));
    const float top = std::clamp(boxRc.top - 4.0f * scale,
                                 canvasPane.top + 8.0f * scale,
                                 (std::max)(canvasPane.top + 8.0f * scale, canvasPane.bottom - 8.0f * scale - totalH));

    m_inlineEditBoxRect = D2D1::RectF(left, top, left + boxW, top + totalH);
    const auto panelRr = D2D1::RoundedRect(m_inlineEditBoxRect, 7.0f * scale, 7.0f * scale);
    if (m_brushBg) m_renderTarget->FillRoundedRectangle(&panelRr, m_brushBg.Get());
    if (m_brushAccent) m_renderTarget->DrawRoundedRectangle(&panelRr, m_brushAccent.Get(), 1.5f * scale);

    const D2D1_RECT_F editRc = D2D1::RectF(left + 6.0f * scale, top + 4.0f * scale,
                                           left + boxW - 6.0f * scale, top + inputH);
    const auto editRr = D2D1::RoundedRect(editRc, 4.5f * scale, 4.5f * scale);
    if (m_inlineEditSelectAll && m_brushSelection) {
        m_renderTarget->FillRoundedRectangle(&editRr, m_brushSelection.Get());
    } else if (m_brushBtn) {
        m_renderTarget->FillRoundedRectangle(&editRr, m_brushBtn.Get());
    }

    if (m_hintFormat && m_brushText) {
        std::wstring display = m_inlineEditText;
        if (!m_inlineEditSelectAll) {
            const size_t safeCaret = (std::min)(m_inlineEditCaret, display.size());
            display.insert(safeCaret, 1, L'|');
        }
        m_renderTarget->DrawTextW(
            display.c_str(), static_cast<UINT32>(display.size()), m_hintFormat.Get(),
            D2D1::RectF(editRc.left + 6.0f * scale, editRc.top, editRc.right - 6.0f * scale, editRc.bottom),
            m_brushText.Get(), D2D1_DRAW_TEXT_OPTIONS_CLIP);

        const wchar_t* subTip = tools3000::core::trWCstrFor(
            chinese, L"Enter 保存并重绘 · Esc 取消", L"Enter: Save · Esc: Cancel");
        m_renderTarget->DrawTextW(
            subTip, static_cast<UINT32>(wcslen(subTip)), m_hintFormat.Get(),
            D2D1::RectF(left + 8.0f * scale, top + inputH + 2.0f * scale, left + boxW - 8.0f * scale, top + totalH - 2.0f * scale),
            m_brushMuted.Get(), D2D1_DRAW_TEXT_OPTIONS_CLIP);
    }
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
        const bool drawTranslated = m_showingTranslated && !m_peekingOriginal && m_translatedBitmap;
        const bool drawCleanSheet = !drawTranslated && !m_peekingOriginal && !m_isLoadingState &&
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

        // 绘制原位文本块交互热区（非译图、非按住透视原图、非加载态）
        if (!drawTranslated && !m_peekingOriginal && !m_isLoadingState) {
            const wchar_t* uiFont = tools3000::core::resolveInstalledUiFontFamily(m_dwriteFactory.Get());
            const wchar_t* localeName = tools3000::core::resolveInstalledUiLocaleNameW();

            std::vector<int> linkedFromTextRow;
            if (effectiveViewMode() == OcrViewMode::Split) {
                if (m_hoverLineIndex >= 0) {
                    linkedFromTextRow = m_document.ocrLinesForTextRow(m_hoverLineIndex);
                } else if (hasRowSelection()) {
                    const int rStart = selectedRowStart();
                    const int rEnd = selectedRowEnd();
                    for (int r = rStart; r <= rEnd; ++r) {
                        const auto ids = m_document.ocrLinesForTextRow(r);
                        linkedFromTextRow.insert(linkedFromTextRow.end(), ids.begin(), ids.end());
                    }
                    std::sort(linkedFromTextRow.begin(), linkedFromTextRow.end());
                    linkedFromTextRow.erase(
                        std::unique(linkedFromTextRow.begin(), linkedFromTextRow.end()),
                        linkedFromTextRow.end());
                } else if (m_hasCaret && m_selCaret.isValid()) {
                    linkedFromTextRow = m_document.ocrLinesForTextRow(m_selCaret.line);
                }
            }

            for (int i = 0; i < static_cast<int>(m_ocrLines.size()); ++i) {
                const auto& line = m_ocrLines[i];
                if (line.box.width <= 0 || line.box.height <= 0) continue;
                const D2D1_RECT_F boxRc = mapImageRectToCanvas(line.box, imgRect, imgScale);
                const bool isSelected =
                    std::find(m_selectedCanvasLines.begin(), m_selectedCanvasLines.end(), i) != m_selectedCanvasLines.end();
                const bool isHovered = (m_hoverCanvasLine == i) ||
                                       (!linkedFromTextRow.empty() &&
                                        std::binary_search(linkedFromTextRow.begin(), linkedFromTextRow.end(), i));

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

            // 绘制字符级精确蓝色半透明选区高亮（支持半行 / 单词 / 跨行精确切片）
            if (hasCanvasCharSelection()) {
                Microsoft::WRL::ComPtr<ID2D1SolidColorBrush> charSelFill;
                Microsoft::WRL::ComPtr<ID2D1SolidColorBrush> charSelBorder;
                m_renderTarget->CreateSolidColorBrush(
                    D2D1::ColorF(59.0f / 255.0f, 130.0f / 255.0f, 246.0f / 255.0f, m_isDarkTheme ? 0.42f : 0.30f),
                    &charSelFill);
                m_renderTarget->CreateSolidColorBrush(
                    D2D1::ColorF(59.0f / 255.0f, 130.0f / 255.0f, 246.0f / 255.0f, 0.85f),
                    &charSelBorder);

                const CanvasCharPos sPos = (m_canvasSelAnchor < m_canvasSelCaret) ? m_canvasSelAnchor : m_canvasSelCaret;
                const CanvasCharPos ePos = (m_canvasSelAnchor < m_canvasSelCaret) ? m_canvasSelCaret : m_canvasSelAnchor;
                const int maxLine = static_cast<int>(m_ocrLines.size()) - 1;
                const int lineA = std::clamp(sPos.line, 0, maxLine);
                const int lineB = std::clamp(ePos.line, 0, maxLine);

                for (int i = lineA; i <= lineB; ++i) {
                    const std::vector<cv::Rect> cboxes = resolveLineCharBoxes(m_ocrLines[i]);
                    if (cboxes.empty()) continue;
                    const size_t c0 = (i == lineA) ? (std::min)(sPos.charIdx, cboxes.size()) : 0u;
                    const size_t c1 = (i == lineB) ? (std::min)(ePos.charIdx, cboxes.size()) : cboxes.size();
                    if (c1 <= c0) continue;

                    cv::Rect unionBox = cboxes[c0];
                    for (size_t c = c0 + 1; c < c1; ++c) {
                        unionBox |= cboxes[c];
                    }
                    if (unionBox.width <= 0 || unionBox.height <= 0) continue;
                    const D2D1_RECT_F selRc = mapImageRectToCanvas(unionBox, imgRect, imgScale);
                    const auto selRr = D2D1::RoundedRect(
                        D2D1::RectF(selRc.left - 1.0f * scale, selRc.top - 1.0f * scale,
                                    selRc.right + 1.0f * scale, selRc.bottom + 1.0f * scale),
                        3.0f * scale, 3.0f * scale);
                    if (charSelFill) m_renderTarget->FillRoundedRectangle(&selRr, charSelFill.Get());
                    if (charSelBorder) m_renderTarget->DrawRoundedRectangle(&selRr, charSelBorder.Get(), 1.1f * scale);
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

            // 局部 ROI 二次框选重识虚线框 + 实时 WxH 物理像素尺寸徽章
            if (m_roiSelectMode) {
                if (m_hintFormat && m_brushBg && m_brushText) {
                    const wchar_t* roiHint = tools3000::core::trWCstrFor(
                        chinese, L"拖动框选局部区域重识 · Esc 退出", L"Drag ROI to re-recognize (Esc to cancel)");
                    const float hw = (std::min)((canvasPane.right - canvasPane.left) - 16.0f * scale,
                                                (chinese ? 236.0f : 276.0f) * scale);
                    const float hh = 24.0f * scale;
                    const D2D1_RECT_F hrc = D2D1::RectF(
                        (canvasPane.left + canvasPane.right - hw) * 0.5f,
                        canvasPane.top + 8.0f * scale,
                        (canvasPane.left + canvasPane.right + hw) * 0.5f,
                        canvasPane.top + 8.0f * scale + hh);
                    const auto hrr = D2D1::RoundedRect(hrc, hh * 0.5f, hh * 0.5f);
                    m_renderTarget->FillRoundedRectangle(&hrr, m_brushBg.Get());
                    if (m_brushAccent) m_renderTarget->DrawRoundedRectangle(&hrr, m_brushAccent.Get(), 1.0f * scale);
                    tools3000::core::DWriteTextFormatScope hintScope(
                        m_hintFormat.Get(), DWRITE_TEXT_ALIGNMENT_CENTER,
                        DWRITE_PARAGRAPH_ALIGNMENT_CENTER, DWRITE_WORD_WRAPPING_NO_WRAP);
                    m_renderTarget->DrawTextW(roiHint, static_cast<UINT32>(wcslen(roiHint)),
                                              m_hintFormat.Get(), hrc, m_brushText.Get(), D2D1_DRAW_TEXT_OPTIONS_CLIP);
                }
                if (m_isDrawingRoi && m_d2dFactory && m_brushAccent) {
                    const D2D1_RECT_F roiRc = D2D1::RectF(
                        static_cast<float>((std::min)(m_roiStartPt.x, m_roiCurPt.x)),
                        static_cast<float>((std::min)(m_roiStartPt.y, m_roiCurPt.y)),
                        static_cast<float>((std::max)(m_roiStartPt.x, m_roiCurPt.x)),
                        static_cast<float>((std::max)(m_roiStartPt.y, m_roiCurPt.y)));
                    Microsoft::WRL::ComPtr<ID2D1StrokeStyle> dashStyle;
                    const D2D1_STROKE_STYLE_PROPERTIES dashProps = D2D1::StrokeStyleProperties(
                        D2D1_CAP_STYLE_FLAT, D2D1_CAP_STYLE_FLAT, D2D1_CAP_STYLE_FLAT,
                        D2D1_LINE_JOIN_MITER, 10.0f, D2D1_DASH_STYLE_DASH, 0.0f);
                    m_d2dFactory->CreateStrokeStyle(dashProps, nullptr, 0, &dashStyle);
                    if (m_brushAccentSubtle) m_renderTarget->FillRectangle(roiRc, m_brushAccentSubtle.Get());
                    m_renderTarget->DrawRectangle(roiRc, m_brushAccent.Get(), 1.6f * scale, dashStyle.Get());

                    const cv::Rect imgRoi = mapCanvasRectToImage(roiRc, imgRect, imgScale);
                    if (imgRoi.width > 0 && imgRoi.height > 0 && m_hintFormat && m_brushBg && m_brushText) {
                        const std::wstring dimTxt = std::to_wstring(imgRoi.width) + L" x " + std::to_wstring(imgRoi.height);
                        const float dw = 78.0f * scale;
                        const float dh = 20.0f * scale;
                        const float dx = std::clamp(roiRc.left, canvasPane.left + 4.0f * scale,
                                                    (std::max)(canvasPane.left + 4.0f * scale, canvasPane.right - dw - 4.0f * scale));
                        const float dy = (roiRc.top - dh - 4.0f * scale >= canvasPane.top + 4.0f * scale)
                            ? (roiRc.top - dh - 4.0f * scale)
                            : (roiRc.bottom + 4.0f * scale);
                        const D2D1_RECT_F drc = D2D1::RectF(dx, dy, dx + dw, dy + dh);
                        const auto drr = D2D1::RoundedRect(drc, 4.0f * scale, 4.0f * scale);
                        m_renderTarget->FillRoundedRectangle(&drr, m_brushBg.Get());
                        m_renderTarget->DrawRoundedRectangle(&drr, m_brushAccent.Get(), 1.0f * scale);
                        tools3000::core::DWriteTextFormatScope dimScope(
                            m_hintFormat.Get(), DWRITE_TEXT_ALIGNMENT_CENTER,
                            DWRITE_PARAGRAPH_ALIGNMENT_CENTER, DWRITE_WORD_WRAPPING_NO_WRAP);
                        m_renderTarget->DrawTextW(dimTxt.c_str(), static_cast<UINT32>(dimTxt.size()),
                                                  m_hintFormat.Get(), drc, m_brushText.Get(), D2D1_DRAW_TEXT_OPTIONS_CLIP);
                    }
                }
            }
        }

        // 译图态：悬停可编辑译文块时轻显虚线框，双击后显示原生内联编辑框
        if (drawTranslated && !m_isLoadingState && !m_translation.translatedBlocks.empty()) {
            if (m_hoverTranslatedBlock >= 0 &&
                m_hoverTranslatedBlock < static_cast<int>(m_translation.translatedBlocks.size()) &&
                m_hoverTranslatedBlock != m_editingTranslatedBlockIdx &&
                m_d2dFactory && m_brushAccent) {
                const D2D1_RECT_F brc = mapImageRectToCanvas(
                    m_translation.translatedBlocks[static_cast<size_t>(m_hoverTranslatedBlock)].box,
                    imgRect, imgScale);
                Microsoft::WRL::ComPtr<ID2D1StrokeStyle> dashStyle;
                const D2D1_STROKE_STYLE_PROPERTIES dashProps = D2D1::StrokeStyleProperties(
                    D2D1_CAP_STYLE_FLAT, D2D1_CAP_STYLE_FLAT, D2D1_CAP_STYLE_FLAT,
                    D2D1_LINE_JOIN_MITER, 10.0f, D2D1_DASH_STYLE_DASH, 0.0f);
                m_d2dFactory->CreateStrokeStyle(dashProps, nullptr, 0, &dashStyle);
                if (m_brushAccentSubtle) m_renderTarget->FillRectangle(brc, m_brushAccentSubtle.Get());
                m_renderTarget->DrawRectangle(brc, m_brushAccent.Get(), 1.25f * scale, dashStyle.Get());
            }
            if (m_editingTranslatedBlockIdx >= 0) {
                renderInlineBlockEditor(canvasPane, chinese);
            }
        }

        // 按住 Space 透视原图微晶角标
        if (m_peekingOriginal && m_showingTranslated && m_hintFormat && m_brushBg && m_brushText) {
            const wchar_t* peekTxt = tools3000::core::trWCstrFor(
                chinese, L"透视原图 · 松开回译图", L"Original (Release to return)");
            const float pw = (chinese ? 156.0f : 186.0f) * scale;
            const float ph = 24.0f * scale;
            const D2D1_RECT_F prc = D2D1::RectF(
                canvasPane.left + 10.0f * scale, canvasPane.top + 10.0f * scale,
                canvasPane.left + 10.0f * scale + pw, canvasPane.top + 10.0f * scale + ph);
            const auto prr = D2D1::RoundedRect(prc, ph * 0.5f, ph * 0.5f);
            m_renderTarget->FillRoundedRectangle(&prr, m_brushBg.Get());
            if (m_brushAccent) m_renderTarget->DrawRoundedRectangle(&prr, m_brushAccent.Get(), 1.0f * scale);
            tools3000::core::DWriteTextFormatScope peekScope(
                m_hintFormat.Get(), DWRITE_TEXT_ALIGNMENT_CENTER,
                DWRITE_PARAGRAPH_ALIGNMENT_CENTER, DWRITE_WORD_WRAPPING_NO_WRAP);
            m_renderTarget->DrawTextW(peekTxt, static_cast<UINT32>(wcslen(peekTxt)),
                                      m_hintFormat.Get(), prc, m_brushText.Get(), D2D1_DRAW_TEXT_OPTIONS_CLIP);
        }

        // 加载态 / 翻译中 / AI 识图中 / ROI 重识中：半透明柔和遮罩 + 居中微晶胶囊旋转器
        if ((m_isLoadingState || m_translatingInFlight || m_vlmInFlight || m_roiRecognizeInFlight) && dimBrush && m_brushBg) {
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
            const std::wstring msg = m_vlmInFlight
                ? std::wstring(tools3000::core::trWCstrFor(chinese, L"AI 识图中...", L"AI recognizing..."))
                : (m_roiRecognizeInFlight
                    ? (chinese ? L"正在局部重识..." : L"Recognizing ROI...")
                    : (m_translatingInFlight
                        ? (chinese ? L"正在原位翻译..." : L"Translating...")
                        : (m_document.textWide().empty() ? (chinese ? L"正在识别文字..." : L"Recognizing...") : m_document.textWide())));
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

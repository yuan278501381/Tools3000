// ─────────────────────────────────────────────────────────────────────────────
// OcrEngine.cpp — 双引擎高精度离线文字识别 (PP-OCRv4 OpenCV DNN + 增强版 Windows.Media.Ocr)
//                 及 ZXing-C++ 三层级联二维码/条码引擎、字符级 charBoxes 切分与 XY-Cut 分栏重排
//
// 版权声明: Copyright (c) 2026 Yy1 (yuan278501381). All rights reserved.
// ─────────────────────────────────────────────────────────────────────────────

#include "ocr/OcrEngine.h"
#include "ocr/DeepOcrEngine.h"
#include "core/config/ConfigManager.h"
#include "core/i18n/UiI18n.h"
#include "core/logger/Logger.h"
#include "core/stats/StatsManager.h"
#include "core/utils/TraceId.h"
#include "core/utils/WinUtils.h"

#include <opencv2/imgproc.hpp>
#include <opencv2/imgcodecs.hpp>
#include <opencv2/objdetect.hpp>
#include <opencv2/objdetect/barcode.hpp>

#include <ZXing/ReadBarcode.h>

#include <winrt/Windows.Foundation.h>
#include <winrt/Windows.Foundation.Collections.h>
#include <winrt/Windows.Globalization.h>
#include <winrt/Windows.Graphics.Imaging.h>
#include <winrt/Windows.Media.Ocr.h>

#include <unknwn.h>
#include <windows.h>
#include <objidl.h>
#include <MemoryBuffer.h>

#include <algorithm>
#include <array>
#include <cctype>
#include <cfloat>
#include <chrono>
#include <cmath>
#include <cstring>
#include <filesystem>
#include <fstream>
#include <future>
#include <iterator>
#include <string_view>
#include <thread>
#include <utility>

namespace tools3000::ocr {

namespace wf  = winrt::Windows::Foundation;
namespace wgi = winrt::Windows::Graphics::Imaging;
namespace wmo = winrt::Windows::Media::Ocr;
namespace wgl = winrt::Windows::Globalization;

namespace {

/// 检测当前线程是否已绑定在单线程单元 (STA / MainSTA)，以防直接调用 WinRT IAsyncOperation::get() 触发 hresult_illegal_method_call。
bool isCurrentThreadSta() noexcept {
    APTTYPE aptType = APTTYPE_CURRENT;
    APTTYPEQUALIFIER aptQualifier = APTTYPEQUALIFIER_NONE;
    if (FAILED(CoGetApartmentType(&aptType, &aptQualifier))) {
        return false;
    }
    return aptType == APTTYPE_STA || aptType == APTTYPE_MAINSTA;
}

/// 确保当前线程已进入 COM/WinRT 多线程公寓 (MTA)。
void ensureApartment() {
    if (isCurrentThreadSta()) {
        return;
    }
    static thread_local bool inited = false;
    if (inited) return;
    inited = true;
    try {
        winrt::init_apartment(winrt::apartment_type::multi_threaded);
    } catch (winrt::hresult_error const&) {
        // 线程已初始化为 MTA，忽略。
    }
}

/// 若调用方处于 STA 线程，自动派发至独立后台 MTA 线程同步执行，彻底防止 WinRT .get() 抛异常或消息泵死锁。
template <typename Fn>
auto runInMtaSafe(Fn&& fn) -> decltype(fn()) {
    using Ret = decltype(fn());
    if (!isCurrentThreadSta()) {
        ensureApartment();
        return fn();
    }
    const std::string parentTrace = tools3000::core::TraceId::current();
    std::packaged_task<Ret()> task([func = std::forward<Fn>(fn), parentTrace]() mutable -> Ret {
        if (!parentTrace.empty()) {
            tools3000::core::TraceId::Scope inherited(parentTrace);
            ensureApartment();
            return func();
        }
        ensureApartment();
        return func();
    });
    std::future<Ret> fut = task.get_future();
    std::thread worker(std::move(task));
    worker.join();
    return fut.get();
}

/// cv::Mat → SoftwareBitmap(Bgra8)。失败返回 nullptr。
wgi::SoftwareBitmap matToBitmap(const cv::Mat& src) {
    cv::Mat bgra;
    switch (src.channels()) {
        case 4: bgra = src; break;
        case 3: cv::cvtColor(src, bgra, cv::COLOR_BGR2BGRA); break;
        case 1: cv::cvtColor(src, bgra, cv::COLOR_GRAY2BGRA); break;
        default: return nullptr;
    }
    if (!bgra.isContinuous()) bgra = bgra.clone();

    wgi::SoftwareBitmap bitmap(wgi::BitmapPixelFormat::Bgra8, bgra.cols, bgra.rows,
                               wgi::BitmapAlphaMode::Premultiplied);
    {
        wgi::BitmapBuffer buffer = bitmap.LockBuffer(wgi::BitmapBufferAccessMode::Write);
        wf::IMemoryBufferReference ref = buffer.CreateReference();
        auto byteAccess = ref.as<::Windows::Foundation::IMemoryBufferByteAccess>();

        uint8_t* data = nullptr;
        uint32_t capacity = 0;
        winrt::check_hresult(byteAccess->GetBuffer(&data, &capacity));

        wgi::BitmapPlaneDescription desc = buffer.GetPlaneDescription(0);
        const size_t rowBytes = static_cast<size_t>(bgra.cols) * 4;
        for (int y = 0; y < bgra.rows; ++y) {
            std::memcpy(data + desc.StartIndex + static_cast<size_t>(desc.Stride) * y,
                        bgra.ptr(y), rowBytes);
        }
    }
    return bitmap;
}

std::string toLowerAsciiCopy(std::string s) {
    for (char& ch : s) {
        if (ch >= 'A' && ch <= 'Z') ch = static_cast<char>(ch - 'A' + 'a');
    }
    return s;
}

/// 创建一个 OCR 引擎: 优先读取 /ocr/language 配置（支持 auto 及指定语种 tag，缺失对应语言包时平滑回退可用语种绝不崩溃）。
wmo::OcrEngine createEngine() {
    std::string langPref;
    try {
        langPref = tools3000::core::ConfigManager::instance().get<std::string>("/ocr/language", "auto");
    } catch (...) {
        langPref = "auto";
    }

    const std::string lowerPref = toLowerAsciiCopy(langPref);
    if (!lowerPref.empty() && lowerPref != "auto" && lowerPref != "system") {
        const std::wstring wideTag = tools3000::core::WinUtils::utf8ToWstring(langPref);
        if (!wideTag.empty()) {
            try {
                wgl::Language requestedLang(wideTag);
                if (wmo::OcrEngine::IsLanguageSupported(requestedLang)) {
                    if (auto exact = wmo::OcrEngine::TryCreateFromLanguage(requestedLang)) {
                        return exact;
                    }
                }
            } catch (...) {
                // Invalid or unsupported language tag; try prefix match among installed recognizer languages.
            }

            try {
                const auto installed = wmo::OcrEngine::AvailableRecognizerLanguages();
                std::string primaryPrefix = lowerPref;
                if (const auto dashPos = primaryPrefix.find('-'); dashPos != std::string::npos) {
                    if (primaryPrefix.rfind("zh-hans", 0) == 0 || primaryPrefix == "zh-cn" || primaryPrefix == "zh-sg") {
                        primaryPrefix = "zh-hans";
                    } else if (primaryPrefix.rfind("zh-hant", 0) == 0 || primaryPrefix == "zh-tw" ||
                               primaryPrefix == "zh-hk" || primaryPrefix == "zh-mo") {
                        primaryPrefix = "zh-hant";
                    } else {
                        primaryPrefix = primaryPrefix.substr(0, dashPos);
                    }
                }

                for (const auto& cand : installed) {
                    const std::string candTag = toLowerAsciiCopy(tools3000::core::WinUtils::wstringToUtf8(cand.LanguageTag().c_str()));
                    bool matched = (candTag == lowerPref) ||
                                   (candTag.rfind(primaryPrefix + "-", 0) == 0) ||
                                   (candTag == primaryPrefix);
                    if (!matched && primaryPrefix == "zh-hans" && (candTag == "zh-cn" || candTag == "zh-sg")) {
                        matched = true;
                    }
                    if (!matched && primaryPrefix == "zh-hant" &&
                        (candTag == "zh-tw" || candTag == "zh-hk" || candTag == "zh-mo")) {
                        matched = true;
                    }
                    if (matched) {
                        if (auto fallbackMatch = wmo::OcrEngine::TryCreateFromLanguage(cand)) {
                            return fallbackMatch;
                        }
                    }
                }
            } catch (...) {
                // Ignore enumeration error and fall through to profile/available language fallback.
            }

            LOG_WARN("Requested OCR language '{}' is not installed on this machine; falling back to available OCR language",
                     langPref);
        }
    }

    try {
        if (auto e = wmo::OcrEngine::TryCreateFromUserProfileLanguages()) return e;
    } catch (...) {}

    try {
        const auto installed = wmo::OcrEngine::AvailableRecognizerLanguages();
        for (const auto& cand : installed) {
            if (auto firstAvail = wmo::OcrEngine::TryCreateFromLanguage(cand)) {
                return firstAvail;
            }
        }
    } catch (...) {}

    try {
        return wmo::OcrEngine::TryCreateFromLanguage(wgl::Language(L"en-US"));
    } catch (...) {
        return nullptr;
    }
}

uint32_t decodeSingleUtf8Codepoint(std::string_view sv, size_t& cursor) noexcept {
    if (cursor >= sv.size()) return 0;
    const uint8_t b0 = static_cast<uint8_t>(sv[cursor]);
    if (b0 < 0x80u) {
        ++cursor;
        return b0;
    }
    if ((b0 & 0xE0u) == 0xC0u && cursor + 1 < sv.size()) {
        const uint8_t b1 = static_cast<uint8_t>(sv[cursor + 1]);
        if ((b1 & 0xC0u) == 0x80u) {
            cursor += 2;
            return ((static_cast<uint32_t>(b0 & 0x1Fu) << 6) | static_cast<uint32_t>(b1 & 0x3Fu));
        }
    } else if ((b0 & 0xF0u) == 0xE0u && cursor + 2 < sv.size()) {
        const uint8_t b1 = static_cast<uint8_t>(sv[cursor + 1]);
        const uint8_t b2 = static_cast<uint8_t>(sv[cursor + 2]);
        if ((b1 & 0xC0u) == 0x80u && (b2 & 0xC0u) == 0x80u) {
            cursor += 3;
            return ((static_cast<uint32_t>(b0 & 0x0Fu) << 12) |
                    (static_cast<uint32_t>(b1 & 0x3Fu) << 6) |
                    static_cast<uint32_t>(b2 & 0x3Fu));
        }
    } else if ((b0 & 0xF8u) == 0xF0u && cursor + 3 < sv.size()) {
        const uint8_t b1 = static_cast<uint8_t>(sv[cursor + 1]);
        const uint8_t b2 = static_cast<uint8_t>(sv[cursor + 2]);
        const uint8_t b3 = static_cast<uint8_t>(sv[cursor + 3]);
        if ((b1 & 0xC0u) == 0x80u && (b2 & 0xC0u) == 0x80u && (b3 & 0xC0u) == 0x80u) {
            cursor += 4;
            return ((static_cast<uint32_t>(b0 & 0x07u) << 18) |
                    (static_cast<uint32_t>(b1 & 0x3Fu) << 12) |
                    (static_cast<uint32_t>(b2 & 0x3Fu) << 6) |
                    static_cast<uint32_t>(b3 & 0x3Fu));
        }
    }
    ++cursor;
    return b0;
}

bool isCjkOrFullwidthCodepoint(uint32_t cp) noexcept {
    return (cp >= 0x2E80u && cp <= 0x9FFFu) ||
           (cp >= 0xAC00u && cp <= 0xD7AFu) ||
           (cp >= 0xF900u && cp <= 0xFAFFu) ||
           (cp >= 0xFE10u && cp <= 0xFE6Fu) ||
           (cp >= 0xFF01u && cp <= 0xFF60u) ||
           (cp >= 0xFFE0u && cp <= 0xFFE6u) ||
           (cp >= 0x20000u && cp <= 0x323AFu);
}

float estimateGlyphVisualWeight(uint32_t cp) noexcept {
    if (cp == '\t') return 1.25f;
    if (cp == ' ') return 0.42f;
    if (isCjkOrFullwidthCodepoint(cp)) return 1.0f;
    switch (cp) {
        case 'i': case 'l': case 'I': case '1': case '!': case '|':
        case '.': case ',': case ':': case ';': case '\'': case '`':
        case '(': case ')': case '[': case ']': case '{': case '}':
            return 0.38f;
        case 'm': case 'w': case 'M': case 'W': case '@': case '%':
            return 0.78f;
        default:
            return 0.56f;
    }
}

bool isCjkOrFullwidth(wchar_t ch) noexcept {
    return (ch >= 0x3400 && ch <= 0x4DBF) ||
           (ch >= 0x4E00 && ch <= 0x9FFF) ||
           (ch >= 0x2E80 && ch <= 0x2FDF) ||
           (ch >= 0x3000 && ch <= 0x33FF) ||
           (ch >= 0xAC00 && ch <= 0xD7AF) ||
           (ch >= 0xF900 && ch <= 0xFAFF) ||
           (ch >= 0xFE10 && ch <= 0xFE6F) ||
           (ch >= 0xFF00 && ch <= 0xFFEF) ||
           (ch >= 0xD840 && ch <= 0xD884) ||
           (ch >= 0xDC00 && ch <= 0xDFFF);
}

bool isTightConnectorLeft(wchar_t ch) noexcept {
    return ch == L'/' || ch == L'\\' || ch == L'.' || ch == L'_' || ch == L'-' ||
           ch == L'#' || ch == L'(' || ch == L'[' || ch == L'{' || ch == L'@' ||
           ch == L':' || ch == L'—' || ch == L'–';
}

bool isTightConnectorRight(wchar_t ch) noexcept {
    return ch == L'/' || ch == L'\\' || ch == L'.' || ch == L'_' || ch == L'-' ||
           ch == L'#' || ch == L')' || ch == L']' || ch == L'}' || ch == L':' ||
           ch == L',' || ch == L';' || ch == L'—' || ch == L'–';
}

bool isAsciiDigit(wchar_t ch) noexcept {
    return ch >= L'0' && ch <= L'9';
}

bool isAsciiAlpha(wchar_t ch) noexcept {
    return (ch >= L'a' && ch <= L'z') || (ch >= L'A' && ch <= L'Z');
}

bool isSentenceTerminalPunct(wchar_t ch) noexcept {
    return ch == L'。' || ch == L'！' || ch == L'？' || ch == L'；' || ch == L'：' ||
           ch == L'.'  || ch == L'!'  || ch == L'?'  || ch == L';'  || ch == L':';
}

bool looksLikeListOrHeadingLine(std::wstring_view trimmed) noexcept {
    if (trimmed.empty()) return false;
    const wchar_t c0 = trimmed.front();
    if (c0 == L'#' || c0 == L'•' || c0 == L'·' || c0 == L'●' || c0 == L'○' ||
        c0 == L'▪' || c0 == L'▫' || c0 == L'—') {
        return true;
    }
    if ((c0 == L'-' || c0 == L'*' || c0 == L'+') && trimmed.size() >= 2 && trimmed[1] == L' ') {
        return true;
    }
    size_t idx = 0;
    if (c0 == L'(' || c0 == L'（' || c0 == L'[') {
        ++idx;
    }
    size_t digits = 0;
    while (idx < trimmed.size() && isAsciiDigit(trimmed[idx]) && digits < 4) {
        ++idx;
        ++digits;
    }
    if (digits > 0 && idx < trimmed.size()) {
        const wchar_t sep = trimmed[idx];
        if (sep == L'.' || sep == L')' || sep == L'）' || sep == L']' || sep == L'、') {
            if (idx + 1 >= trimmed.size() || trimmed[idx + 1] == L' ' || isCjkOrFullwidth(trimmed[idx + 1])) {
                return true;
            }
        }
    }
    return false;
}

struct AtomicLayoutBlock {
    std::wstring wtext;
    std::string utf8;
    float confidence = 1.0f;
    cv::Rect box;
    std::vector<cv::Rect> charBoxes;

    float left() const noexcept { return static_cast<float>(box.x); }
    float right() const noexcept { return static_cast<float>(box.x + (std::max)(1, box.width)); }
    float top() const noexcept { return static_cast<float>(box.y); }
    float bottom() const noexcept { return static_cast<float>(box.y + (std::max)(1, box.height)); }
    float cx() const noexcept { return static_cast<float>(box.x) + static_cast<float>((std::max)(1, box.width)) * 0.5f; }
    float cy() const noexcept { return static_cast<float>(box.y) + static_cast<float>((std::max)(1, box.height)) * 0.5f; }
    float w() const noexcept { return static_cast<float>((std::max)(1, box.width)); }
    float h() const noexcept { return static_cast<float>((std::max)(1, box.height)); }
};

cv::Rect mapTokenBoxToOrigRect(
    float x1, float y1, float x2, float y2,
    float safeScale, int borderPad,
    int maxImageWidth, int maxImageHeight) noexcept {
    int ox1 = static_cast<int>(std::round(x1 / safeScale)) - borderPad;
    int oy1 = static_cast<int>(std::round(y1 / safeScale)) - borderPad;
    int ox2 = static_cast<int>(std::round(x2 / safeScale)) - borderPad;
    int oy2 = static_cast<int>(std::round(y2 / safeScale)) - borderPad;
    if (maxImageWidth > 0 && maxImageHeight > 0) {
        ox1 = std::clamp(ox1, 0, maxImageWidth);
        oy1 = std::clamp(oy1, 0, maxImageHeight);
        ox2 = std::clamp(ox2, ox1, maxImageWidth);
        oy2 = std::clamp(oy2, oy1, maxImageHeight);
    } else {
        ox1 = (std::max)(0, ox1);
        oy1 = (std::max)(0, oy1);
        ox2 = (std::max)(ox1, ox2);
        oy2 = (std::max)(oy1, oy2);
    }
    return cv::Rect(ox1, oy1, (std::max)(1, ox2 - ox1), (std::max)(1, oy2 - oy1));
}

float computeMedianBlockHeight(const std::vector<AtomicLayoutBlock>& blocks) {
    if (blocks.empty()) return 16.0f;
    std::vector<float> heights;
    heights.reserve(blocks.size());
    for (const auto& b : blocks) {
        if (b.box.height > 1) heights.push_back(static_cast<float>(b.box.height));
    }
    if (heights.empty()) return 16.0f;
    const size_t mid = heights.size() / 2;
    std::nth_element(heights.begin(), heights.begin() + static_cast<std::ptrdiff_t>(mid), heights.end());
    return (std::max)(8.0f, heights[mid]);
}

std::vector<float> clusterRowCentersStrict(const std::vector<AtomicLayoutBlock>& subset, float medH) {
    if (subset.empty()) return {};
    std::vector<float> cys;
    cys.reserve(subset.size());
    for (const auto& b : subset) cys.push_back(b.cy());
    std::sort(cys.begin(), cys.end());

    std::vector<float> centers;
    centers.reserve(cys.size());
    float groupStart = cys.front();
    float sum = cys.front();
    size_t cnt = 1;
    const float tol = (std::max)(4.0f, medH * 0.34f);
    for (size_t i = 1; i < cys.size(); ++i) {
        if (cys[i] - groupStart <= tol) {
            sum += cys[i];
            ++cnt;
        } else {
            centers.push_back(sum / static_cast<float>(cnt));
            groupStart = cys[i];
            sum = cys[i];
            cnt = 1;
        }
    }
    centers.push_back(sum / static_cast<float>(cnt));
    return centers;
}

/// 扫描原图中的长竖向 UI 窗格分割线（如 ERP 侧边栏边框、分栏竖线），仅在未穿过任何文字块内部的空白列触发
std::vector<float> detectVerticalUiDividers(
    const cv::Mat& sourceImage,
    const std::vector<AtomicLayoutBlock>& blocks) {
    std::vector<float> dividers;
    if (sourceImage.empty() || sourceImage.cols < 64 || sourceImage.rows < 64 || blocks.size() < 2) {
        return dividers;
    }

    cv::Mat gray;
    if (sourceImage.channels() == 1) {
        gray = sourceImage;
    } else if (sourceImage.channels() == 3) {
        cv::cvtColor(sourceImage, gray, cv::COLOR_BGR2GRAY);
    } else if (sourceImage.channels() == 4) {
        cv::cvtColor(sourceImage, gray, cv::COLOR_BGRA2GRAY);
    } else {
        return dividers;
    }

    const int imgW = gray.cols;
    const int imgH = gray.rows;
    std::vector<uint8_t> textOccupiedX(static_cast<size_t>(imgW), 0);
    for (const auto& b : blocks) {
        const int x0 = std::clamp(b.box.x + 2, 0, imgW - 1);
        const int x1 = std::clamp(b.box.x + b.box.width - 2, 0, imgW - 1);
        for (int x = x0; x <= x1; ++x) {
            textOccupiedX[static_cast<size_t>(x)] = 1;
        }
    }

    const int yStep = (imgH > 900) ? 2 : 1;
    const int minSamplesNeeded = (std::max)(48, (imgH / yStep) * 32 / 100);
    std::vector<int> rawCandidates;

    for (int x = 8; x + 8 < imgW; ++x) {
        if (textOccupiedX[static_cast<size_t>(x)] != 0) continue;
        int edgeHits = 0;
        int maxRun = 0;
        int curRun = 0;
        int missAllowance = 0;
        for (int y = yStep; y + yStep < imgH; y += yStep) {
            const uint8_t* row = gray.ptr<uint8_t>(y);
            const uint8_t* prevRow = gray.ptr<uint8_t>(y - yStep);
            const int c = row[x];
            const int horizContrast = (std::max)(std::abs(c - static_cast<int>(row[x - 1])),
                                                 std::abs(c - static_cast<int>(row[x + 1])));
            const int vertContinuity = std::abs(c - static_cast<int>(prevRow[x]));
            if (horizContrast >= 9 && vertContinuity <= 5) {
                ++edgeHits;
                ++curRun;
                missAllowance = 3;
                if (curRun > maxRun) maxRun = curRun;
            } else if (missAllowance > 0) {
                --missAllowance;
            } else {
                curRun = 0;
            }
        }
        if (edgeHits >= minSamplesNeeded && maxRun >= minSamplesNeeded / 2) {
            rawCandidates.push_back(x);
        }
    }

    // 合并相邻 6px 内的双边框/滚动条竖线簇
    for (size_t i = 0; i < rawCandidates.size();) {
        size_t j = i + 1;
        int sumX = rawCandidates[i];
        while (j < rawCandidates.size() && rawCandidates[j] - rawCandidates[j - 1] <= 6) {
            sumX += rawCandidates[j];
            ++j;
        }
        dividers.push_back(static_cast<float>(sumX) / static_cast<float>(j - i));
        i = j;
    }
    return dividers;
}

struct LayoutVerticalSplit {
    bool valid = false;
    bool hasUiDivider = false;
    float splitX = 0.0f;
    float gapWidth = 0.0f;
    float score = 0.0f;
};

size_t countMultiColumnRowsInSide(
    const std::vector<AtomicLayoutBlock>& sideBlocks,
    float medH,
    bool mergeWordTokens) {
    if (sideBlocks.size() < 2) return 0;
    const float rowTol = (std::max)(3.8f, medH * 0.28f);
    const float subColGap = mergeWordTokens
        ? (std::max)(12.0f, medH * 0.85f)
        : (std::max)(6.0f, medH * 0.38f);

    std::vector<size_t> idx(sideBlocks.size());
    for (size_t i = 0; i < sideBlocks.size(); ++i) idx[i] = i;
    std::sort(idx.begin(), idx.end(), [&sideBlocks](size_t a, size_t b) {
        return sideBlocks[a].cy() < sideBlocks[b].cy();
    });

    size_t multiColRows = 0;
    size_t i = 0;
    while (i < idx.size()) {
        const float baseCy = sideBlocks[idx[i]].cy();
        std::vector<size_t> rowGroup = {idx[i]};
        size_t j = i + 1;
        while (j < idx.size() && (sideBlocks[idx[j]].cy() - baseCy) <= rowTol) {
            rowGroup.push_back(idx[j]);
            ++j;
        }
        if (rowGroup.size() >= 2) {
            std::sort(rowGroup.begin(), rowGroup.end(), [&sideBlocks](size_t a, size_t b) {
                return sideBlocks[a].left() < sideBlocks[b].left();
            });
            for (size_t k = 0; k + 1 < rowGroup.size(); ++k) {
                if (sideBlocks[rowGroup[k + 1]].left() - sideBlocks[rowGroup[k]].right() >= subColGap) {
                    ++multiColRows;
                    break;
                }
            }
        }
        i = j;
    }
    return multiColRows;
}

LayoutVerticalSplit findBestLayoutVerticalSplit(
    const std::vector<AtomicLayoutBlock>& blocks,
    float medH,
    const std::vector<float>& dividerXs,
    bool mergeWordTokens) {
    LayoutVerticalSplit best{};
    if (blocks.size() < 2) return best;

    std::vector<std::pair<float, float>> intervals;
    intervals.reserve(blocks.size());
    float minX = FLT_MAX;
    float maxX = -FLT_MAX;
    for (const auto& b : blocks) {
        const float l = b.left();
        const float r = (std::max)(l + 1.0f, b.right());
        intervals.emplace_back(l, r);
        minX = (std::min)(minX, l);
        maxX = (std::max)(maxX, r);
    }
    if (maxX - minX < medH * 4.0f) {
        return best;
    }

    std::sort(intervals.begin(), intervals.end(), [](const auto& a, const auto& b) {
        return (a.first != b.first) ? (a.first < b.first) : (a.second < b.second);
    });

    std::vector<std::pair<float, float>> merged;
    merged.reserve(intervals.size());
    for (const auto& iv : intervals) {
        if (merged.empty() || iv.first > merged.back().second) {
            merged.push_back(iv);
        } else {
            merged.back().second = (std::max)(merged.back().second, iv.second);
        }
    }
    if (merged.size() < 2) {
        return best;
    }

    const float minCandidateGap = (std::max)(10.0f, medH * 0.70f);
    const float classicCorridorMinW = (std::max)(14.0f, medH * 1.55f);
    const float syncTol = (std::max)(3.6f, medH * 0.24f);

    for (size_t i = 0; i + 1 < merged.size(); ++i) {
        const float gapL = merged[i].second;
        const float gapR = merged[i + 1].first;
        const float gapW = gapR - gapL;
        if (gapW < minCandidateGap) continue;

        const float midX = (gapL + gapR) * 0.5f;
        bool hasUiDivider = false;
        for (float dx : dividerXs) {
            if (dx >= gapL - 3.0f && dx <= gapR + 3.0f) {
                hasUiDivider = true;
                break;
            }
        }

        std::vector<AtomicLayoutBlock> leftBlocks;
        std::vector<AtomicLayoutBlock> rightBlocks;
        leftBlocks.reserve(blocks.size());
        rightBlocks.reserve(blocks.size());
        float leftMinX = FLT_MAX, leftMaxX = -FLT_MAX;
        float rightMinX = FLT_MAX, rightMaxX = -FLT_MAX;
        float leftMinY = FLT_MAX, leftMaxY = -FLT_MAX;
        float rightMinY = FLT_MAX, rightMaxY = -FLT_MAX;
        for (const auto& b : blocks) {
            if (b.cx() < midX) {
                leftBlocks.push_back(b);
                leftMinX = (std::min)(leftMinX, b.left());
                leftMaxX = (std::max)(leftMaxX, b.right());
                leftMinY = (std::min)(leftMinY, b.top());
                leftMaxY = (std::max)(leftMaxY, b.bottom());
            } else {
                rightBlocks.push_back(b);
                rightMinX = (std::min)(rightMinX, b.left());
                rightMaxX = (std::max)(rightMaxX, b.right());
                rightMinY = (std::min)(rightMinY, b.top());
                rightMaxY = (std::max)(rightMaxY, b.bottom());
            }
        }
        if (leftBlocks.empty() || rightBlocks.empty()) continue;

        // 若无物理竖分割线，且左右两侧在 Y 轴上根本处于上下不同楼层（零垂直跨度重叠），应交由水平切分处理而非竖劈
        const float vertSpanOverlap = (std::min)(leftMaxY, rightMaxY) - (std::max)(leftMinY, rightMinY);
        if (!hasUiDivider && vertSpanOverlap <= 0.0f) {
            continue;
        }

        const auto leftCys = clusterRowCentersStrict(leftBlocks, medH);
        const auto rightCys = clusterRowCentersStrict(rightBlocks, medH);
        const size_t leftLines = leftCys.size();
        const size_t rightLines = rightCys.size();

        // 双指针计算左右两侧视觉行的 1:1 严格水平基线对齐率
        size_t li = 0, ri = 0, matched = 0;
        while (li < leftCys.size() && ri < rightCys.size()) {
            const float diff = leftCys[li] - rightCys[ri];
            if (std::abs(diff) <= syncTol) {
                ++matched;
                ++li;
                ++ri;
            } else if (diff < 0.0f) {
                ++li;
            } else {
                ++ri;
            }
        }
        const size_t maxRows = (std::max)(leftLines, rightLines);
        const size_t minRows = (std::min)(leftLines, rightLines);
        const float globalSyncRatio = (maxRows > 0) ? (static_cast<float>(matched) / static_cast<float>(maxRows)) : 0.0f;
        const float minSyncRatio = (minRows > 0) ? (static_cast<float>(matched) / static_cast<float>(minRows)) : 0.0f;
        const float leftSpanW = (leftMaxX > leftMinX) ? (leftMaxX - leftMinX) : 0.0f;
        const float rightSpanW = (rightMaxX > rightMinX) ? (rightMaxX - rightMinX) : 0.0f;

        // 区分「左右并排的双宽栏文档/双面板」与「多列同步网格数据表 / 紧凑 Key-Value 表单」
        const size_t leftMultiColRows = countMultiColumnRowsInSide(leftBlocks, medH, mergeWordTokens);
        const bool isWideMultiColGridTable =
            (leftMultiColRows >= 2) &&
            (leftLines == rightLines) &&
            (globalSyncRatio >= 0.90f);
        const bool looksLikeTwoColumnLayout =
            !isWideMultiColGridTable &&
            (minRows >= 2) &&
            (gapW >= medH * 3.2f) &&
            (leftSpanW >= medH * 8.2f) &&
            (rightSpanW >= medH * 8.2f);

        const bool isSynchronizedTableOrForm =
            !hasUiDivider &&
            !looksLikeTwoColumnLayout &&
            (minRows >= 2) &&
            (globalSyncRatio >= 0.65f) &&
            (minSyncRatio >= 0.85f);

        bool shouldSplit = false;
        if (gapW >= (std::max)(440.0f, medH * 24.0f)) {
            // 1. 横跨半屏以上的超巨型水平空白鸿沟（如左上表单 vs 右上表单、左下备注 vs 右下金额区）：无条件隔离为独立分区
            shouldSplit = true;
        } else if (hasUiDivider && globalSyncRatio < 0.68f && maxRows >= 2) {
            // 2. 原图存在贯穿竖向 UI 分割线且两侧行高/行数异步（如主窗口 vs 右侧自定义字段侧边栏）：隔离为独立窗格
            shouldSplit = true;
        } else if (minRows >= 2) {
            // 垂直分栏（非半屏鸿沟、非物理分割线）要求左右两侧均至少具备 2 行，严禁单行伪分栏撕裂表格末行或段落末行
            if (gapW >= (std::max)(260.0f, medH * 16.0f)) {
                // 3. 260~440px 宽空白：仅当两侧行数与基线 1:1 严丝合缝对齐（宽表中间空缺列）时保留同表，否则切分
                if (!isSynchronizedTableOrForm || leftLines != rightLines || globalSyncRatio < 0.90f) {
                    shouldSplit = true;
                }
            } else if (gapW >= (std::max)(165.0f, medH * 10.5f) && !isSynchronizedTableOrForm) {
                // 4. 中大跨度空白且两侧并非行行严丝合缝对齐的数据表：隔离为独立分区
                shouldSplit = true;
            } else if (gapW >= classicCorridorMinW && !isSynchronizedTableOrForm) {
                // 5. 经典多栏垂直走廊：保护同步对齐的数据表与紧凑键值对表单，果断切分双栏正文与异构侧边栏
                shouldSplit = true;
            }
        }

        if (shouldSplit) {
            const float candidateScore =
                gapW +
                (hasUiDivider ? medH * 8.0f : 0.0f) +
                (1.0f - globalSyncRatio) * medH * 3.5f;
            if (candidateScore > best.score) {
                best.valid = true;
                best.hasUiDivider = hasUiDivider;
                best.splitX = midX;
                best.gapWidth = gapW;
                best.score = candidateScore;
            }
        }
    }
    return best;
}

void clusterAlignedRowsInRegion(
    std::vector<AtomicLayoutBlock> blocks,
    int regionId,
    int& ioNextAlignedRowId,
    bool mergeWordTokens,
    std::vector<OcrResult>& outResults) {
    if (blocks.empty()) return;

    // Step 1: 针对逐词分词引擎 (mergeWordTokens=true) 将同句紧邻单词缝合为单元格短语；
    //         针对已分块引擎 (PP-OCRv4 DBNet / 预切单元格) 仅缝合紧贴断片，保留相邻表格列独立性
    std::sort(blocks.begin(), blocks.end(), [](const AtomicLayoutBlock& a, const AtomicLayoutBlock& b) {
        if (std::abs(a.cy() - b.cy()) > 4.0f) return a.cy() < b.cy();
        return a.left() < b.left();
    });

    std::vector<AtomicLayoutBlock> phraseCells;
    phraseCells.reserve(blocks.size());
    std::vector<bool> consumed(blocks.size(), false);

    // 按 X 左边界索引以便同行向右贪心缝合紧邻词
    std::vector<size_t> byX(blocks.size());
    for (size_t i = 0; i < blocks.size(); ++i) byX[i] = i;
    std::sort(byX.begin(), byX.end(), [&blocks](size_t a, size_t b) {
        if (blocks[a].box.x != blocks[b].box.x) return blocks[a].box.x < blocks[b].box.x;
        return blocks[a].box.y < blocks[b].box.y;
    });

    auto isSharedColumnCorridor = [&blocks](float gapL, float gapR, float curCy, float localH) -> bool {
        if (gapR - gapL < (std::max)(6.0f, localH * 0.32f)) return false;
        bool otherRowHasLeftEdge = false;
        bool otherRowHasRightCol = false;
        for (const auto& other : blocks) {
            if (std::abs(other.cy() - curCy) <= localH * 0.65f) continue;
            // 若其他行有文字直接横穿该间隙，则不是垂直列走廊
            if (other.left() < gapR - 1.5f && other.right() > gapL + 1.5f) {
                return false;
            }
            if (std::abs(other.right() - gapL) <= localH * 0.75f) {
                otherRowHasLeftEdge = true;
            }
            if (std::abs(other.left() - gapR) <= localH * 0.75f) {
                otherRowHasRightCol = true;
            }
        }
        return otherRowHasLeftEdge && otherRowHasRightCol;
    };

    for (size_t orderIdx = 0; orderIdx < byX.size(); ++orderIdx) {
        const size_t seedIdx = byX[orderIdx];
        if (consumed[seedIdx]) continue;
        consumed[seedIdx] = true;

        AtomicLayoutBlock cur = std::move(blocks[seedIdx]);
        if (cur.wtext.empty()) continue;

        bool extended = true;
        while (extended) {
            extended = false;
            int bestNextOrder = -1;
            float bestGap = FLT_MAX;
            for (size_t probe = orderIdx + 1; probe < byX.size(); ++probe) {
                const size_t candIdx = byX[probe];
                if (consumed[candIdx]) continue;
                const auto& cand = blocks[candIdx];
                if (cand.wtext.empty()) continue;

                const float localH = (std::max)(10.0f, (cur.h() + cand.h()) * 0.5f);
                const float minH = (std::max)(8.0f, (std::min)(cur.h(), cand.h()));
                const float maxMergeGap = mergeWordTokens
                    ? (std::max)(9.0f, localH * 0.78f)
                    : (std::max)(3.0f, minH * 0.18f);
                const float gap = cand.left() - cur.right();
                if (gap > maxMergeGap) {
                    break; // 后续 X 更大，无需继续向后扫描
                }
                if (gap < -minH * 0.45f) continue;

                const float dy = std::abs(cand.cy() - cur.cy());
                const float overlapY = (std::min)(cur.bottom(), cand.bottom()) - (std::max)(cur.top(), cand.top());
                if (dy <= (std::max)(3.6f, minH * 0.28f) && overlapY >= minH * 0.55f) {
                    if (mergeWordTokens && gap >= 5.5f &&
                        isSharedColumnCorridor(cur.right(), cand.left(), cur.cy(), localH)) {
                        continue; // 贯穿多行的表格列走廊留给 Step 2 以 \t 分列
                    }
                    if (gap < bestGap) {
                        bestGap = gap;
                        bestNextOrder = static_cast<int>(probe);
                    }
                }
            }

            if (bestNextOrder >= 0) {
                const size_t attachIdx = byX[static_cast<size_t>(bestNextOrder)];
                consumed[attachIdx] = true;
                auto& nextBlk = blocks[attachIdx];

                const float localH = (std::max)(10.0f, (cur.h() + nextBlk.h()) * 0.5f);
                const float gap = nextBlk.left() - cur.right();
                const wchar_t lastCh = cur.wtext.back();
                const wchar_t firstCh = nextBlk.wtext.front();
                bool addSpace = false;
                if (isCjkOrFullwidth(lastCh) || isCjkOrFullwidth(firstCh)) {
                    if (gap > localH * 0.65f) addSpace = true;
                } else if (isTightConnectorLeft(lastCh) || isTightConnectorRight(firstCh)) {
                    if (gap > localH * 0.55f) addSpace = true;
                } else if (isAsciiDigit(lastCh) && isAsciiDigit(firstCh) && gap < localH * 0.32f) {
                    addSpace = false;
                } else if (gap >= localH * 0.14f) {
                    addSpace = true;
                }

                if (addSpace) {
                    cur.wtext.push_back(L' ');
                    cur.utf8.push_back(' ');
                    const int sx1 = (std::min)(cur.box.x + cur.box.width, nextBlk.box.x);
                    const int sx2 = (std::max)(sx1 + 1, nextBlk.box.x);
                    const int sy1 = (std::min)(cur.box.y, nextBlk.box.y);
                    const int sy2 = (std::max)(cur.box.y + cur.box.height, nextBlk.box.y + nextBlk.box.height);
                    cur.charBoxes.emplace_back(sx1, sy1, sx2 - sx1, (std::max)(1, sy2 - sy1));
                }

                cur.wtext += nextBlk.wtext;
                cur.utf8 += nextBlk.utf8;
                cur.confidence = (cur.confidence + nextBlk.confidence) * 0.5f;
                cur.charBoxes.insert(cur.charBoxes.end(), nextBlk.charBoxes.begin(), nextBlk.charBoxes.end());

                const int nx1 = (std::min)(cur.box.x, nextBlk.box.x);
                const int ny1 = (std::min)(cur.box.y, nextBlk.box.y);
                const int nx2 = (std::max)(cur.box.x + cur.box.width, nextBlk.box.x + nextBlk.box.width);
                const int ny2 = (std::max)(cur.box.y + cur.box.height, nextBlk.box.y + nextBlk.box.height);
                cur.box = cv::Rect(nx1, ny1, (std::max)(1, nx2 - nx1), (std::max)(1, ny2 - ny1));
                extended = true;
            }
        }

        phraseCells.push_back(std::move(cur));
    }

    if (phraseCells.empty()) return;

    // Step 2: 严苛水平基线锁同行分组（拒绝错位滚雪球漂移，仅真正对齐的单元格归为同一逻辑行）
    std::sort(phraseCells.begin(), phraseCells.end(), [](const AtomicLayoutBlock& a, const AtomicLayoutBlock& b) {
        return a.cy() < b.cy();
    });

    struct AlignedRowCandidate {
        std::vector<AtomicLayoutBlock> cells;
        float minCy = FLT_MAX;
        float maxCy = -FLT_MAX;
        float minBot = FLT_MAX;
        float maxBot = -FLT_MAX;
        float minTop = FLT_MAX;
        float maxBotAll = -FLT_MAX;
        float sumCy = 0.0f;
        float sumH = 0.0f;

        float avgCy() const noexcept { return cells.empty() ? 0.0f : sumCy / static_cast<float>(cells.size()); }
        float avgH() const noexcept { return cells.empty() ? 16.0f : sumH / static_cast<float>(cells.size()); }
    };

    std::vector<AlignedRowCandidate> candidateRows;
    for (auto& cell : phraseCells) {
        int bestRow = -1;
        float bestDy = FLT_MAX;
        for (int r = static_cast<int>(candidateRows.size()) - 1; r >= 0; --r) {
            const auto& row = candidateRows[static_cast<size_t>(r)];
            const float rowH = row.avgH();
            const float cellH = cell.h();
            const float minH = (std::max)(8.0f, (std::min)(rowH, cellH));
            const float maxH = (std::max)(rowH, cellH);
            // 字号差异过大（如大标题与旁侧角标）不绑为同一对齐行
            if (minH < maxH * 0.58f) continue;

            // 同一行内 X 投影不得重叠（重叠说明是上下两行）
            bool horizClash = false;
            for (const auto& existing : row.cells) {
                const float ox = (std::min)(existing.right(), cell.right()) - (std::max)(existing.left(), cell.left());
                const float minW = (std::min)(existing.w(), cell.w());
                if (ox > (std::max)(4.0f, minW * 0.22f)) {
                    horizClash = true;
                    break;
                }
            }
            if (horizClash) continue;

            // 整行全局水平极差锁：杜绝从左到右逐格倾斜爬坡漂移
            const float newMinCy = (std::min)(row.minCy, cell.cy());
            const float newMaxCy = (std::max)(row.maxCy, cell.cy());
            const float newMinBot = (std::min)(row.minBot, cell.bottom());
            const float newMaxBot = (std::max)(row.maxBot, cell.bottom());
            const float cySpan = newMaxCy - newMinCy;
            const float botSpan = newMaxBot - newMinBot;

            const float strictTol = (std::max)(3.8f, minH * 0.25f);
            const bool centerAligned = (cySpan <= strictTol);
            const bool baselineAligned = (botSpan <= strictTol) && (cySpan <= (std::max)(5.0f, minH * 0.32f));
            if (!centerAligned && !baselineAligned) continue;

            const float overlapY = (std::min)(row.maxBotAll, cell.bottom()) - (std::max)(row.minTop, cell.top());
            if (overlapY < minH * 0.60f) continue;

            const float dy = std::abs(cell.cy() - row.avgCy());
            if (dy < bestDy) {
                bestDy = dy;
                bestRow = r;
            }
        }

        if (bestRow >= 0) {
            auto& dst = candidateRows[static_cast<size_t>(bestRow)];
            dst.minCy = (std::min)(dst.minCy, cell.cy());
            dst.maxCy = (std::max)(dst.maxCy, cell.cy());
            dst.minBot = (std::min)(dst.minBot, cell.bottom());
            dst.maxBot = (std::max)(dst.maxBot, cell.bottom());
            dst.minTop = (std::min)(dst.minTop, cell.top());
            dst.maxBotAll = (std::max)(dst.maxBotAll, cell.bottom());
            dst.sumCy += cell.cy();
            dst.sumH += cell.h();
            dst.cells.push_back(std::move(cell));
        } else {
            AlignedRowCandidate nr;
            nr.minCy = nr.maxCy = cell.cy();
            nr.minBot = nr.maxBot = nr.maxBotAll = cell.bottom();
            nr.minTop = cell.top();
            nr.sumCy = cell.cy();
            nr.sumH = cell.h();
            nr.cells.push_back(std::move(cell));
            candidateRows.push_back(std::move(nr));
        }
    }

    std::sort(candidateRows.begin(), candidateRows.end(), [](const AlignedRowCandidate& a, const AlignedRowCandidate& b) {
        return a.avgCy() < b.avgCy();
    });

    // Step 3: 反跨骑冲突校验与超远非表格空隙切分，输出带 layoutRegionId 与 alignedRowId 的结果
    auto hasBridgeOrMultiRowTableSpan = [&](size_t selfRowIdx, float gapLeft, float gapRight) -> bool {
        int coSpanningRows = 0;
        for (size_t r = 0; r < candidateRows.size(); ++r) {
            if (r == selfRowIdx) continue;
            bool hasLeftSide = false;
            bool hasRightSide = false;
            for (const auto& c : candidateRows[r].cells) {
                if (c.right() > gapLeft + 4.0f && c.left() < gapRight - 4.0f) {
                    return true; // 其他行在该空白处有填充单元格（标准空缺格桥接）
                }
                if (c.right() <= gapLeft + 36.0f) hasLeftSide = true;
                if (c.left() >= gapRight - 36.0f) hasRightSide = true;
            }
            if (hasLeftSide && hasRightSide) {
                ++coSpanningRows;
            }
        }
        return coSpanningRows >= 1;
    };

    auto straddlesAdjacentRow = [&](size_t selfRowIdx, const AtomicLayoutBlock& cell) -> bool {
        for (size_t r = 0; r < candidateRows.size(); ++r) {
            if (r == selfRowIdx) continue;
            const auto& other = candidateRows[r];
            // 仅检查水平上与 cell 分处不同列的其他行
            const float minH = (std::max)(8.0f, (std::min)(other.avgH(), cell.h()));
            const float overlapY = (std::min)(other.maxBotAll, cell.bottom()) - (std::max)(other.minTop, cell.top());
            if (overlapY >= minH * 0.32f &&
                std::abs(cell.cy() - other.avgCy()) + 0.8f < std::abs(cell.cy() - candidateRows[selfRowIdx].avgCy())) {
                return true;
            }
        }
        return false;
    };

    auto emitSubRow = [&](std::vector<AtomicLayoutBlock>& subCells) {
        if (subCells.empty()) return;
        const int curAlignedRowId = ioNextAlignedRowId++;
        std::string lineUtf8;
        std::vector<cv::Rect> lineCharBoxes;
        int minX = INT_MAX, minY = INT_MAX, maxX = INT_MIN, maxY = INT_MIN;
        float confSum = 0.0f;

        for (size_t i = 0; i < subCells.size(); ++i) {
            auto& c = subCells[i];
            if (c.utf8.empty()) continue;
            if (!lineUtf8.empty() && i > 0) {
                const auto& prev = subCells[i - 1];
                lineUtf8.push_back('\t');
                const int gx1 = (std::min)(prev.box.x + prev.box.width, c.box.x);
                const int gx2 = (std::max)(gx1 + 1, c.box.x);
                const int gy1 = (std::min)(prev.box.y, c.box.y);
                const int gy2 = (std::max)(prev.box.y + prev.box.height, c.box.y + c.box.height);
                lineCharBoxes.emplace_back(gx1, gy1, gx2 - gx1, (std::max)(1, gy2 - gy1));
            }

            minX = (std::min)(minX, c.box.x);
            minY = (std::min)(minY, c.box.y);
            maxX = (std::max)(maxX, c.box.x + c.box.width);
            maxY = (std::max)(maxY, c.box.y + c.box.height);
            confSum += c.confidence;
            lineUtf8 += c.utf8;

            const size_t expectedCellCps = OcrEngine::countUtf8Codepoints(c.utf8);
            if (c.charBoxes.size() == expectedCellCps) {
                lineCharBoxes.insert(lineCharBoxes.end(), c.charBoxes.begin(), c.charBoxes.end());
            } else {
                auto fallbackBoxes = OcrEngine::buildProportionalCharBoxes(c.utf8, c.box);
                lineCharBoxes.insert(lineCharBoxes.end(), fallbackBoxes.begin(), fallbackBoxes.end());
            }
        }
        if (lineUtf8.empty() || minX > maxX || minY > maxY) return;

        OcrResult r;
        r.text = std::move(lineUtf8);
        r.confidence = confSum / static_cast<float>(subCells.size());
        r.box = cv::Rect(minX, minY, (std::max)(1, maxX - minX), (std::max)(1, maxY - minY));
        const size_t totalCps = OcrEngine::countUtf8Codepoints(r.text);
        if (lineCharBoxes.size() == totalCps) {
            r.charBoxes = std::move(lineCharBoxes);
        } else {
            r.charBoxes = OcrEngine::buildProportionalCharBoxes(r.text, r.box);
        }
        r.layoutRegionId = regionId;
        r.alignedRowId = curAlignedRowId;
        outResults.push_back(std::move(r));
    };

    auto isIsolatedCodeEditorLineNumberGutter = [&](size_t selfRowIdx,
                                                    const AtomicLayoutBlock& leftBlk,
                                                    const AtomicLayoutBlock& rightBlk,
                                                    float refH) -> bool {
        // 代码编辑器左侧行号槽隔离：仅当左侧块为 1~4 位纯数字行号、中间有清晰槽隙、右侧为长代码行或结构起始符，
        // 且紧邻下方存在与右侧正文左对齐、同时左侧行号槽留白的软折行续行时才分离（100% 保护普通表格序号列）。
        if (leftBlk.utf8.empty() || leftBlk.utf8.size() > 4) return false;
        for (unsigned char ch : leftBlk.utf8) {
            if (ch < '0' || ch > '9') return false;
        }
        const float gap = rightBlk.left() - leftBlk.right();
        if (gap < (std::max)(12.0f, refH * 0.85f)) return false;

        const bool rightLooksLikeCodeLine =
            (rightBlk.w() >= refH * 8.0f) ||
            (!rightBlk.utf8.empty() &&
             (rightBlk.utf8[0] == '{' || rightBlk.utf8[0] == '[' ||
              rightBlk.utf8[0] == '<' || rightBlk.utf8[0] == '"'));
        if (!rightLooksLikeCodeLine) return false;

        int alignedWrappedFollowers = 0;
        const size_t maxProbe = (std::min)(candidateRows.size(), selfRowIdx + 4u);
        for (size_t rr = selfRowIdx + 1; rr < maxProbe; ++rr) {
            const auto& nextCells = candidateRows[rr].cells;
            if (nextCells.empty()) break;
            const float verticalStep = candidateRows[rr].avgCy() - candidateRows[rr - 1].avgCy();
            if (verticalStep > refH * 2.4f) break;

            bool hasLeftGutterItem = false;
            bool hasAlignedBodyItem = false;
            for (const auto& nc : nextCells) {
                if (nc.right() <= rightBlk.left() - 6.0f) {
                    hasLeftGutterItem = true;
                }
                if (std::abs(nc.left() - rightBlk.left()) <= (std::max)(12.0f, refH * 0.9f) &&
                    nc.w() >= refH * 6.0f) {
                    hasAlignedBodyItem = true;
                }
            }
            if (!hasLeftGutterItem && hasAlignedBodyItem) {
                ++alignedWrappedFollowers;
            } else {
                break;
            }
        }
        return alignedWrappedFollowers >= 1;
    };

    for (size_t r = 0; r < candidateRows.size(); ++r) {
        auto& cells = candidateRows[r].cells;
        if (cells.empty()) continue;
        std::sort(cells.begin(), cells.end(), [](const AtomicLayoutBlock& a, const AtomicLayoutBlock& b) {
            return a.left() < b.left();
        });

        std::vector<AtomicLayoutBlock> curGroup;
        curGroup.reserve(cells.size());
        for (size_t i = 0; i < cells.size(); ++i) {
            if (!curGroup.empty()) {
                const auto& prev = curGroup.back();
                const float refH = (std::max)(10.0f, (prev.h() + cells[i].h()) * 0.5f);
                const float gap = cells[i].left() - prev.right();
                const bool unbridgedHugeGap =
                    (gap > (std::max)(440.0f, refH * 24.0f)) ||
                    ((gap > (std::max)(195.0f, refH * 12.0f)) &&
                     !hasBridgeOrMultiRowTableSpan(r, prev.right(), cells[i].left()));
                const bool editorGutterSplit =
                    (curGroup.size() == 1 && isIsolatedCodeEditorLineNumberGutter(r, prev, cells[i], refH));
                if (unbridgedHugeGap || editorGutterSplit || straddlesAdjacentRow(r, cells[i])) {
                    emitSubRow(curGroup);
                    curGroup.clear();
                }
            }
            curGroup.push_back(std::move(cells[i]));
        }
        emitSubRow(curGroup);
    }
}

void recursiveLayoutXYCut(
    std::vector<AtomicLayoutBlock> blocks,
    float medH,
    const std::vector<float>& dividerXs,
    int depth,
    bool mergeWordTokens,
    int& ioNextRegionId,
    int& ioNextAlignedRowId,
    std::vector<OcrResult>& outResults) {
    if (blocks.empty()) return;
    if (depth >= 10 || blocks.size() < 2) {
        clusterAlignedRowsInRegion(
            std::move(blocks), ioNextRegionId++, ioNextAlignedRowId, mergeWordTokens, outResults);
        return;
    }

    const LayoutVerticalSplit vSplit = findBestLayoutVerticalSplit(blocks, medH, dividerXs, mergeWordTokens);
    if (vSplit.valid && vSplit.hasUiDivider) {
        // 1. 存在物理竖向 UI 窗格分割线（如主窗体 vs 右侧侧边栏）：最高优先级隔离左右窗格
        std::vector<AtomicLayoutBlock> leftCol;
        std::vector<AtomicLayoutBlock> rightCol;
        leftCol.reserve(blocks.size());
        rightCol.reserve(blocks.size());
        for (auto& b : blocks) {
            if (b.cx() < vSplit.splitX) {
                leftCol.push_back(std::move(b));
            } else {
                rightCol.push_back(std::move(b));
            }
        }
        recursiveLayoutXYCut(std::move(leftCol), medH, dividerXs, depth + 1, mergeWordTokens, ioNextRegionId, ioNextAlignedRowId, outResults);
        recursiveLayoutXYCut(std::move(rightCol), medH, dividerXs, depth + 1, mergeWordTokens, ioNextRegionId, ioNextAlignedRowId, outResults);
        return;
    }

    // 2. 扫描全宽水平空白缝：若存在大跨度上下独立面板空白（>= 5.2*H），或切开可解锁局部垂直分栏走廊，优先水平切分面板
    std::vector<size_t> byY(blocks.size());
    for (size_t i = 0; i < blocks.size(); ++i) byY[i] = i;
    std::sort(byY.begin(), byY.end(), [&blocks](size_t a, size_t b) {
        return blocks[a].top() < blocks[b].top();
    });

    std::vector<float> prefixMaxBottom(blocks.size(), 0.0f);
    float runningBottom = -FLT_MAX;
    for (size_t i = 0; i < byY.size(); ++i) {
        runningBottom = (std::max)(runningBottom, blocks[byY[i]].bottom());
        prefixMaxBottom[i] = runningBottom;
    }

    size_t bestMajorPanelHIdx = 0;
    float bestMajorPanelHGap = 0.0f;
    const float hugePanelHGap = (std::max)(90.0f, medH * 5.2f);
    for (size_t i = 0; i + 1 < byY.size(); ++i) {
        const float hGap = blocks[byY[i + 1]].top() - prefixMaxBottom[i];
        if (hGap >= hugePanelHGap && hGap > bestMajorPanelHGap) {
            bestMajorPanelHGap = hGap;
            bestMajorPanelHIdx = i + 1;
        }
    }
    if (bestMajorPanelHIdx > 0 && bestMajorPanelHIdx < byY.size()) {
        std::vector<AtomicLayoutBlock> topBlocks;
        std::vector<AtomicLayoutBlock> botBlocks;
        topBlocks.reserve(bestMajorPanelHIdx);
        botBlocks.reserve(byY.size() - bestMajorPanelHIdx);
        for (size_t k = 0; k < bestMajorPanelHIdx; ++k) topBlocks.push_back(std::move(blocks[byY[k]]));
        for (size_t k = bestMajorPanelHIdx; k < byY.size(); ++k) botBlocks.push_back(std::move(blocks[byY[k]]));
        recursiveLayoutXYCut(std::move(topBlocks), medH, dividerXs, depth + 1, mergeWordTokens, ioNextRegionId, ioNextAlignedRowId, outResults);
        recursiveLayoutXYCut(std::move(botBlocks), medH, dividerXs, depth + 1, mergeWordTokens, ioNextRegionId, ioNextAlignedRowId, outResults);
        return;
    }

    if (vSplit.valid) {
        // 3. 当前面板内部存在有效垂直分栏走廊：切分左右分栏
        std::vector<AtomicLayoutBlock> leftCol;
        std::vector<AtomicLayoutBlock> rightCol;
        leftCol.reserve(blocks.size());
        rightCol.reserve(blocks.size());
        for (auto& b : blocks) {
            if (b.cx() < vSplit.splitX) {
                leftCol.push_back(std::move(b));
            } else {
                rightCol.push_back(std::move(b));
            }
        }
        recursiveLayoutXYCut(std::move(leftCol), medH, dividerXs, depth + 1, mergeWordTokens, ioNextRegionId, ioNextAlignedRowId, outResults);
        recursiveLayoutXYCut(std::move(rightCol), medH, dividerXs, depth + 1, mergeWordTokens, ioNextRegionId, ioNextAlignedRowId, outResults);
        return;
    }

    size_t bestHIdx = 0;
    float bestHScore = 0.0f;
    const float minHGap = (std::max)(4.0f, medH * 0.35f);

    for (size_t i = 0; i + 1 < byY.size(); ++i) {
        const float hGap = blocks[byY[i + 1]].top() - prefixMaxBottom[i];
        if (hGap < minHGap) continue;

        std::vector<AtomicLayoutBlock> topPart;
        std::vector<AtomicLayoutBlock> botPart;
        topPart.reserve(i + 1);
        botPart.reserve(byY.size() - (i + 1));
        for (size_t k = 0; k <= i; ++k) topPart.push_back(blocks[byY[k]]);
        for (size_t k = i + 1; k < byY.size(); ++k) botPart.push_back(blocks[byY[k]]);

        const auto topV = findBestLayoutVerticalSplit(topPart, medH, dividerXs, mergeWordTokens);
        const auto botV = findBestLayoutVerticalSplit(botPart, medH, dividerXs, mergeWordTokens);
        bool effectiveTopSplit = topV.valid;
        bool effectiveBotSplit = botV.valid;

        if (effectiveBotSplit && !topPart.empty()) {
            float maxTopCy = -FLT_MAX;
            for (const auto& b : topPart) maxTopCy = (std::max)(maxTopCy, b.cy());
            std::vector<AtomicLayoutBlock> botWithBoundary = botPart;
            for (const auto& b : topPart) {
                if (maxTopCy - b.cy() <= medH * 0.70f) botWithBoundary.push_back(b);
            }
            if (findBestLayoutVerticalSplit(botWithBoundary, medH, dividerXs, mergeWordTokens).valid) {
                effectiveBotSplit = false;
            }
        }
        if (effectiveTopSplit && !botPart.empty()) {
            float minBotCy = FLT_MAX;
            for (const auto& b : botPart) minBotCy = (std::min)(minBotCy, b.cy());
            std::vector<AtomicLayoutBlock> topWithBoundary = topPart;
            for (const auto& b : botPart) {
                if (b.cy() - minBotCy <= medH * 0.70f) topWithBoundary.push_back(b);
            }
            if (findBestLayoutVerticalSplit(topWithBoundary, medH, dividerXs, mergeWordTokens).valid) {
                effectiveTopSplit = false;
            }
        }

        if (effectiveTopSplit || effectiveBotSplit) {
            const float score = hGap * 2.0f +
                                (effectiveTopSplit ? topV.score : 0.0f) +
                                (effectiveBotSplit ? botV.score : 0.0f);
            if (score > bestHScore) {
                bestHScore = score;
                bestHIdx = i + 1;
            }
        }
    }

    if (bestHIdx > 0 && bestHIdx < byY.size()) {
        std::vector<AtomicLayoutBlock> topBlocks;
        std::vector<AtomicLayoutBlock> botBlocks;
        topBlocks.reserve(bestHIdx);
        botBlocks.reserve(byY.size() - bestHIdx);
        for (size_t k = 0; k < bestHIdx; ++k) topBlocks.push_back(std::move(blocks[byY[k]]));
        for (size_t k = bestHIdx; k < byY.size(); ++k) botBlocks.push_back(std::move(blocks[byY[k]]));
        recursiveLayoutXYCut(std::move(topBlocks), medH, dividerXs, depth + 1, mergeWordTokens, ioNextRegionId, ioNextAlignedRowId, outResults);
        recursiveLayoutXYCut(std::move(botBlocks), medH, dividerXs, depth + 1, mergeWordTokens, ioNextRegionId, ioNextAlignedRowId, outResults);
        return;
    }

    clusterAlignedRowsInRegion(
        std::move(blocks), ioNextRegionId++, ioNextAlignedRowId, mergeWordTokens, outResults);
}

struct LuminanceStats {
    int p10 = 0;
    int p50 = 128;
    int p90 = 255;
    int p95 = 255;
};

LuminanceStats computeLuminancePercentiles(const cv::Mat& image) noexcept {
    LuminanceStats stats{};
    if (image.empty()) return stats;

    cv::Mat gray;
    if (image.channels() == 1) {
        gray = image;
    } else if (image.channels() == 3) {
        cv::cvtColor(image, gray, cv::COLOR_BGR2GRAY);
    } else if (image.channels() == 4) {
        cv::cvtColor(image, gray, cv::COLOR_BGRA2GRAY);
    } else {
        return stats;
    }

    cv::Mat sample = gray;
    if (gray.cols > 320 || gray.rows > 320) {
        const double sc = 320.0 / static_cast<double>((std::max)(gray.cols, gray.rows));
        cv::resize(gray, sample, cv::Size(), sc, sc, cv::INTER_AREA);
    }

    std::array<uint32_t, 256> hist{};
    uint32_t total = 0;
    for (int r = 0; r < sample.rows; ++r) {
        const uint8_t* ptr = sample.ptr<uint8_t>(r);
        for (int c = 0; c < sample.cols; ++c) {
            ++hist[ptr[c]];
            ++total;
        }
    }
    if (total == 0) return stats;

    auto percentileAt = [&](double q) -> int {
        const uint32_t target = static_cast<uint32_t>(std::round(static_cast<double>(total) * q));
        uint32_t acc = 0;
        for (int i = 0; i < 256; ++i) {
            acc += hist[static_cast<size_t>(i)];
            if (acc >= target) return i;
        }
        return 255;
    };

    stats.p10 = percentileAt(0.10);
    stats.p50 = percentileAt(0.50);
    stats.p90 = percentileAt(0.90);
    stats.p95 = percentileAt(0.95);
    return stats;
}

size_t scoreRecognizedTokensQuality(const std::vector<OcrWordToken>& tokens) noexcept {
    size_t score = 0;
    for (const auto& t : tokens) {
        for (wchar_t ch : t.text) {
            if (ch <= L' ') continue;
            if (isCjkOrFullwidth(ch) || isAsciiAlpha(ch) || isAsciiDigit(ch)) {
                score += 3;
            } else {
                score += 1;
            }
        }
    }
    return score;
}

bool runWinOcrOnPreparedMat(
    wmo::OcrEngine const& engine,
    const cv::Mat& srcImg,
    int maxDim,
    std::vector<OcrWordToken>& outTokens,
    float& outScaleFactor,
    int& outBorderPad) {
    outTokens.clear();
    outBorderPad = 0;
    outScaleFactor = 1.0f;

    const WindowsOcrScalePlan plan = OcrEngine::planWindowsOcrScaling(srcImg.cols, srcImg.rows, maxDim);
    outBorderPad = plan.borderPad;
    outScaleFactor = plan.scaleFactor;

    cv::Mat prepared = srcImg;
    if (plan.borderPad > 0) {
        cv::copyMakeBorder(
            srcImg, prepared,
            plan.borderPad, plan.borderPad, plan.borderPad, plan.borderPad,
            cv::BORDER_REPLICATE);
    }
    if (plan.targetWidth > 0 && plan.targetHeight > 0 &&
        (plan.targetWidth != prepared.cols || plan.targetHeight != prepared.rows)) {
        const int interp = (plan.targetWidth < prepared.cols || plan.targetHeight < prepared.rows)
            ? cv::INTER_AREA
            : cv::INTER_CUBIC;
        cv::resize(prepared, prepared, cv::Size(plan.targetWidth, plan.targetHeight), 0.0, 0.0, interp);
        if (plan.applyUnsharpMask && plan.unsharpAmount > 0.0) {
            cv::Mat blurred;
            cv::GaussianBlur(prepared, blurred, cv::Size(0, 0), plan.unsharpSigma);
            cv::addWeighted(
                prepared,
                1.0 + plan.unsharpAmount,
                blurred,
                -plan.unsharpAmount,
                0.0,
                prepared);
        }
    }

    if (prepared.rows <= maxDim) {
        wgi::SoftwareBitmap bitmap = matToBitmap(prepared);
        if (!bitmap) return false;
        wmo::OcrResult result = engine.RecognizeAsync(bitmap).get();
        for (auto const& line : result.Lines()) {
            for (auto const& w : line.Words()) {
                std::wstring wt(w.Text().c_str());
                if (wt.empty()) continue;
                wf::Rect br = w.BoundingRect();
                outTokens.push_back(OcrWordToken{std::move(wt), br.X, br.Y, br.Width, br.Height});
            }
        }
    } else {
        const int overlap = (std::min)(96, maxDim / 8);
        const int step = (std::max)(64, maxDim - overlap);
        for (int tileTop = 0; tileTop < prepared.rows; tileTop += step) {
            const int tileH = (std::min)(maxDim, prepared.rows - tileTop);
            if (tileH < 8) break;
            cv::Mat tile = prepared(cv::Rect(0, tileTop, prepared.cols, tileH));
            wgi::SoftwareBitmap bitmap = matToBitmap(tile);
            if (!bitmap) return false;
            const size_t prevTokenCount = outTokens.size();
            wmo::OcrResult result = engine.RecognizeAsync(bitmap).get();
            for (auto const& line : result.Lines()) {
                for (auto const& w : line.Words()) {
                    std::wstring wt(w.Text().c_str());
                    if (wt.empty()) continue;
                    wf::Rect br = w.BoundingRect();
                    const float globalY = br.Y + static_cast<float>(tileTop);
                    if (tileTop > 0 && br.Y < static_cast<float>(overlap) + br.Height) {
                        bool duplicate = false;
                        const float candCy = globalY + br.Height * 0.5f;
                        for (size_t k = 0; k < prevTokenCount; ++k) {
                            const auto& existing = outTokens[k];
                            if (existing.y + existing.h < static_cast<float>(tileTop) - 4.0f) continue;
                            if (existing.text == wt &&
                                std::abs(existing.cy() - candCy) <= (std::max)(6.0f, br.Height * 0.6f) &&
                                std::abs(existing.x - br.X) <= (std::max)(8.0f, br.Width * 0.5f)) {
                                duplicate = true;
                                break;
                            }
                        }
                        if (duplicate) continue;
                    }
                    outTokens.push_back(OcrWordToken{std::move(wt), br.X, globalY, br.Width, br.Height});
                }
            }
            if (tileTop + tileH >= prepared.rows) break;
        }
    }
    return true;
}

}  // namespace

WindowsOcrScalePlan OcrEngine::planWindowsOcrScaling(int srcWidth, int srcHeight, int engineMaxDim) noexcept {
    WindowsOcrScalePlan plan{};
    if (srcWidth <= 0 || srcHeight <= 0) {
        return plan;
    }

    // 彻底移除旧版 1680px 硬截断上限：Windows 10/11 原生 Windows.Media.Ocr 的 MaxImageDimension 通常为 10000px，
    // 此前将 2K/宽屏 ERP 截图（如 2559x1316）压扁至 1680px 会导致 11~13px 细宋体汉字严重糊字断识。
    const int safeMaxDim = (engineMaxDim > 0) ? engineMaxDim : 1680;
    const int downscaleWidthCap = (std::min)(safeMaxDim, 4096);

    if (srcWidth > downscaleWidthCap) {
        const float rawScale = static_cast<float>(downscaleWidthCap) / static_cast<float>(srcWidth);
        const int targetW = (std::min)(downscaleWidthCap, (std::max)(1, static_cast<int>(std::floor(srcWidth * rawScale))));
        const int targetH = (std::max)(1, static_cast<int>(std::floor(srcHeight * rawScale)));
        plan.borderPad = 0;
        plan.targetWidth = targetW;
        plan.targetHeight = targetH;
        plan.scaleFactor = static_cast<float>(targetW) / static_cast<float>(srcWidth);
        plan.applyUnsharpMask = false;
        return plan;
    }

    int preparedW = srcWidth;
    int preparedH = srcHeight;
    if (srcWidth >= 8 && srcHeight >= 8 &&
        srcWidth + 24 <= safeMaxDim &&
        srcHeight + 24 <= safeMaxDim) {
        plan.borderPad = 12;
        preparedW = srcWidth + 24;
        preparedH = srcHeight + 24;
    }

    plan.targetWidth = preparedW;
    plan.targetHeight = preparedH;
    plan.scaleFactor = 1.0f;

    const int maxPreparedSide = (std::max)(preparedW, preparedH);
    if (maxPreparedSide < 1280) {
        // 小尺寸选区（弹窗/徽章/局部表格）：适度放大至最高 2.0x（上限 2560px）并温和锐化
        const int smallUpscaleCap = (std::min)(safeMaxDim, 2560);
        const float maxAllowedScale = static_cast<float>(smallUpscaleCap) / static_cast<float>((std::max)(1, maxPreparedSide));
        const float desiredScale = (std::min)(2.0f, std::floor(maxAllowedScale * 10.0f) * 0.1f);
        if (desiredScale >= 1.35f) {
            const int upW = (std::min)(smallUpscaleCap, (std::max)(1, static_cast<int>(std::round(static_cast<float>(preparedW) * desiredScale))));
            const int upH = (std::min)(smallUpscaleCap, (std::max)(1, static_cast<int>(std::round(static_cast<float>(preparedH) * desiredScale))));
            plan.targetWidth = upW;
            plan.targetHeight = upH;
            plan.scaleFactor = static_cast<float>(upW) / static_cast<float>(preparedW);
            plan.applyUnsharpMask = true;
            plan.unsharpSigma = 0.85;
            plan.unsharpAmount = 0.24;
        }
    } else if (maxPreparedSide <= 2800 && safeMaxDim >= 3840) {
        // 中大宽屏桌面/ERP 小字表单（如 1920x1080 ~ 2560x1440）：
        // 实测 1.5x 插值（上限 3960px）+ 轻量反锐化可显著拉开 11~13px 宋体笔画间距，兼顾速度与召回率。
        const int wideUpscaleCap = (std::min)(safeMaxDim, 3960);
        const float maxAllowedScale = static_cast<float>(wideUpscaleCap) / static_cast<float>((std::max)(1, maxPreparedSide));
        const float desiredScale = (std::min)(1.5f, std::floor(maxAllowedScale * 10.0f) * 0.1f);
        if (desiredScale >= 1.25f) {
            const int upW = (std::min)(wideUpscaleCap, (std::max)(1, static_cast<int>(std::round(static_cast<float>(preparedW) * desiredScale))));
            const int upH = (std::min)(wideUpscaleCap, (std::max)(1, static_cast<int>(std::round(static_cast<float>(preparedH) * desiredScale))));
            plan.targetWidth = upW;
            plan.targetHeight = upH;
            plan.scaleFactor = static_cast<float>(upW) / static_cast<float>(preparedW);
            plan.applyUnsharpMask = true;
            plan.unsharpSigma = 0.75;
            plan.unsharpAmount = 0.18;
        }
    }

    return plan;
}

std::vector<std::string> OcrEngine::splitUtf8Codepoints(std::string_view utf8) {
    std::vector<std::string> out;
    if (utf8.empty()) return out;
    out.reserve(utf8.size());
    size_t cursor = 0;
    while (cursor < utf8.size()) {
        const size_t start = cursor;
        (void)decodeSingleUtf8Codepoint(utf8, cursor);
        out.emplace_back(utf8.substr(start, cursor - start));
    }
    return out;
}

size_t OcrEngine::countUtf8Codepoints(std::string_view utf8) noexcept {
    size_t count = 0;
    size_t cursor = 0;
    while (cursor < utf8.size()) {
        (void)decodeSingleUtf8Codepoint(utf8, cursor);
        ++count;
    }
    return count;
}

std::string OcrEngine::sliceUtf8Codepoints(std::string_view utf8, size_t startIndex, size_t endExclusive) {
    if (utf8.empty() || startIndex >= endExclusive) return {};
    size_t idx = 0;
    size_t cursor = 0;
    size_t byteStart = utf8.size();
    size_t byteEnd = utf8.size();

    while (cursor < utf8.size()) {
        if (idx == startIndex) byteStart = cursor;
        if (idx == endExclusive) {
            byteEnd = cursor;
            break;
        }
        (void)decodeSingleUtf8Codepoint(utf8, cursor);
        ++idx;
    }
    if (idx <= startIndex) return {};
    if (byteEnd <= byteStart) return {};
    return std::string(utf8.substr(byteStart, byteEnd - byteStart));
}

std::vector<cv::Rect> OcrEngine::buildProportionalCharBoxes(std::string_view utf8, const cv::Rect& bounds) {
    std::vector<cv::Rect> boxes;
    if (utf8.empty()) return boxes;

    std::vector<float> weights;
    weights.reserve(utf8.size());
    size_t cursor = 0;
    float totalWeight = 0.0f;
    while (cursor < utf8.size()) {
        const uint32_t cp = decodeSingleUtf8Codepoint(utf8, cursor);
        const float w = estimateGlyphVisualWeight(cp);
        weights.push_back(w);
        totalWeight += w;
    }
    if (weights.empty()) return boxes;

    const float safeTotalW = (totalWeight > 1e-4f) ? totalWeight : static_cast<float>(weights.size());
    const float baseLeft = static_cast<float>(bounds.x);
    const float totalSpanPx = static_cast<float>((std::max)(1, bounds.width));
    const int boxY = bounds.y;
    const int boxH = (std::max)(1, bounds.height);

    boxes.reserve(weights.size());
    float accWeight = 0.0f;
    int prevRight = bounds.x;
    const int maxRight = bounds.x + (std::max)(1, bounds.width);

    for (size_t i = 0; i < weights.size(); ++i) {
        accWeight += weights[i];
        const int x0 = (i == 0) ? bounds.x : prevRight;
        int x1 = (i + 1 == weights.size())
            ? maxRight
            : static_cast<int>(std::round(baseLeft + totalSpanPx * (accWeight / safeTotalW)));
        x1 = std::clamp(x1, x0, maxRight);
        const int cellW = (std::max)(1, x1 - x0);
        boxes.emplace_back(x0, boxY, cellW, boxH);
        prevRight = x1;
    }
    return boxes;
}

bool OcrEngine::isDarkBackgroundImage(const cv::Mat& image) noexcept {
    if (image.empty()) return false;
    const auto st = computeLuminancePercentiles(image);
    return (st.p50 < 116) && (st.p95 >= st.p50 + 16);
}

cv::Mat OcrEngine::enhanceImageForRecognition(const cv::Mat& image, bool* outInverted) {
    if (outInverted) *outInverted = false;
    if (image.empty()) return {};

    const auto lum = computeLuminancePercentiles(image);
    const bool darkBg = (lum.p50 < 116) && (lum.p95 >= lum.p50 + 16);

    cv::Mat bgr;
    if (image.channels() == 3) {
        bgr = image.clone();
    } else if (image.channels() == 4) {
        cv::cvtColor(image, bgr, cv::COLOR_BGRA2BGR);
    } else if (image.channels() == 1) {
        cv::cvtColor(image, bgr, cv::COLOR_GRAY2BGR);
    } else {
        return image.clone();
    }

    cv::Mat gray;
    cv::cvtColor(bgr, gray, cv::COLOR_BGR2GRAY);

    if (darkBg) {
        // 针对黑底白字 / IDE 暗色语法高亮 / 低对比暗色毛玻璃：
        // 融合三通道最大色偏信号，避免暗蓝/暗红关键字在普通灰度化后与黑底融为一体
        cv::Mat channels[3];
        cv::split(bgr, channels);
        const double medB = cv::mean(channels[0])[0];
        const double medG = cv::mean(channels[1])[0];
        const double medR = cv::mean(channels[2])[0];

        cv::Mat diffB, diffG, diffR, maxColorDiff;
        cv::absdiff(channels[0], cv::Scalar(medB), diffB);
        cv::absdiff(channels[1], cv::Scalar(medG), diffG);
        cv::absdiff(channels[2], cv::Scalar(medR), diffR);
        cv::max(diffB, diffG, maxColorDiff);
        cv::max(maxColorDiff, diffR, maxColorDiff);

        cv::Mat boostedDark = cv::max(gray, maxColorDiff);
        auto clahe = cv::createCLAHE(2.4, cv::Size(8, 8));
        cv::Mat localEnhanced;
        clahe->apply(boostedDark, localEnhanced);

        // 反相为标准白底深墨字迹，完美契合 Windows.Media.Ocr 二值化先验
        cv::Mat inverted = 255 - localEnhanced;
        cv::Mat outBgr;
        cv::cvtColor(inverted, outBgr, cv::COLOR_GRAY2BGR);
        if (outInverted) *outInverted = true;
        return outBgr;
    }

    // 亮底但局部对比度偏低（如浅色毛玻璃悬浮窗、水印灰字）：执行温和 CLAHE 拉升笔画锐度
    if ((lum.p90 - lum.p10) < 95) {
        auto clahe = cv::createCLAHE(2.0, cv::Size(8, 8));
        cv::Mat enhancedGray;
        clahe->apply(gray, enhancedGray);
        cv::Mat outBgr;
        cv::cvtColor(enhancedGray, outBgr, cv::COLOR_GRAY2BGR);
        return outBgr;
    }

    return bgr;
}

namespace {

std::string normalizeBarcodeFormatName(ZXing::BarcodeFormat fmt) {
    switch (fmt) {
        case ZXing::BarcodeFormat::QRCode: return "QR_CODE";
        case ZXing::BarcodeFormat::MicroQRCode: return "MICRO_QR_CODE";
        case ZXing::BarcodeFormat::RMQRCode: return "RMQR_CODE";
        case ZXing::BarcodeFormat::EAN13: return "EAN_13";
        case ZXing::BarcodeFormat::EAN8: return "EAN_8";
        case ZXing::BarcodeFormat::UPCA: return "UPC_A";
        case ZXing::BarcodeFormat::UPCE: return "UPC_E";
        case ZXing::BarcodeFormat::DataMatrix: return "DATA_MATRIX";
        case ZXing::BarcodeFormat::PDF417: return "PDF_417";
        case ZXing::BarcodeFormat::Aztec: return "AZTEC";
        default: {
            std::string raw = ZXing::ToString(fmt);
            std::replace(raw.begin(), raw.end(), '-', '_');
            return raw.empty() ? std::string("BARCODE") : raw;
        }
    }
}

/// 采样灰度图四边外缘均值判断底色倾向，用于自动决定 Quiet Zone 静默边填充色（亮底补白、暗底补黑）
uint8_t estimateQuietZoneFillValue(const cv::Mat& gray) noexcept {
    if (gray.empty() || gray.cols < 4 || gray.rows < 4) return 255;
    const int band = (std::min)(4, (std::min)(gray.cols, gray.rows) / 4);
    const int safeBand = (std::max)(1, band);
    const double topMean = cv::mean(gray.rowRange(0, safeBand))[0];
    const double botMean = cv::mean(gray.rowRange(gray.rows - safeBand, gray.rows))[0];
    const double leftMean = cv::mean(gray.colRange(0, safeBand))[0];
    const double rightMean = cv::mean(gray.colRange(gray.cols - safeBand, gray.cols))[0];
    const double edgeAvg = 0.25 * (topMean + botMean + leftMean + rightMean);
    return (edgeAvg < 110.0) ? static_cast<uint8_t>(0) : static_cast<uint8_t>(255);
}

cv::Mat padQuietZone(const cv::Mat& gray, int padPx, uint8_t borderVal) {
    if (padPx <= 0) {
        return gray.isContinuous() ? gray : gray.clone();
    }
    cv::Mat out;
    cv::copyMakeBorder(gray, out, padPx, padPx, padPx, padPx, cv::BORDER_CONSTANT, cv::Scalar(borderVal));
    return out;
}

} // namespace

std::vector<OcrQrResult> OcrEngine::detectQrCodes(const cv::Mat& image) {
    std::vector<OcrQrResult> qrResults;
    if (image.empty() || image.cols < 16 || image.rows < 16) {
        return qrResults;
    }

    const auto scanStart = std::chrono::steady_clock::now();
    const char* hitLayer = "none";

    try {
        constexpr int kMaxBaseLongSide = 2400;
        constexpr int kCompactSmallSide = 160;
        constexpr int kQuietZoneMinPx = 16;
        constexpr int kQuietZoneMaxPx = 36;
        constexpr int kOpenCvFallbackMaxSide = 1280;

        float baseInvScale = 1.0f;
        cv::Mat scaledSrc = image;
        const int origMaxSide = (std::max)(image.cols, image.rows);
        if (origMaxSide > kMaxBaseLongSide) {
            const float sc = static_cast<float>(kMaxBaseLongSide) / static_cast<float>(origMaxSide);
            cv::resize(image, scaledSrc, cv::Size(), sc, sc, cv::INTER_AREA);
            baseInvScale = 1.0f / sc;
        }

        cv::Mat baseGray;
        if (scaledSrc.channels() == 1) {
            baseGray = scaledSrc.isContinuous() ? scaledSrc : scaledSrc.clone();
        } else if (scaledSrc.channels() == 3) {
            cv::cvtColor(scaledSrc, baseGray, cv::COLOR_BGR2GRAY);
        } else if (scaledSrc.channels() == 4) {
            cv::cvtColor(scaledSrc, baseGray, cv::COLOR_BGRA2GRAY);
        } else {
            return qrResults;
        }
        if (baseGray.type() != CV_8UC1) {
            baseGray.convertTo(baseGray, CV_8UC1);
        }

        auto appendDecodedQuad = [&](const std::string& text,
                                     const std::array<cv::Point2f, 4>& rawPts,
                                     bool hasPts,
                                     float passInvScale,
                                     const std::string& format,
                                     cv::Point2f passOffset = {0.0f, 0.0f}) {
            if (text.empty()) return;
            for (const auto& existing : qrResults) {
                if (existing.text == text) return;
            }

            OcrQrResult item;
            item.text = text;
            item.format = format.empty() ? "QR_CODE" : format;

            float minX = FLT_MAX, minY = FLT_MAX, maxX = -FLT_MAX, maxY = -FLT_MAX;
            bool validPts = false;
            if (hasPts) {
                for (size_t k = 0; k < 4; ++k) {
                    const float px = std::clamp(rawPts[k].x * passInvScale + passOffset.x,
                                                0.0f, static_cast<float>(image.cols));
                    const float py = std::clamp(rawPts[k].y * passInvScale + passOffset.y,
                                                0.0f, static_cast<float>(image.rows));
                    item.corners[k] = {px, py};
                    minX = (std::min)(minX, px);
                    minY = (std::min)(minY, py);
                    maxX = (std::max)(maxX, px);
                    maxY = (std::max)(maxY, py);
                }
                validPts = (maxX > minX) && (maxY > minY);
            }

            if (validPts) {
                const int rx = std::clamp(static_cast<int>(std::floor(minX)), 0, image.cols - 1);
                const int ry = std::clamp(static_cast<int>(std::floor(minY)), 0, image.rows - 1);
                const int rw = std::clamp(static_cast<int>(std::ceil(maxX)) - rx, 1, image.cols - rx);
                const int rh = std::clamp(static_cast<int>(std::ceil(maxY)) - ry, 1, image.rows - ry);
                item.boundingBox = cv::Rect(rx, ry, rw, rh);
            } else {
                item.boundingBox = cv::Rect(0, 0, image.cols, image.rows);
            }
            qrResults.push_back(std::move(item));
        };

        auto appendOpenCvDecoded = [&](const std::string& text, const cv::Mat& points, int rowIdx,
                                       float passInvScale, const std::string& format = "QR_CODE",
                                       cv::Point2f passOffset = {0.0f, 0.0f}) {
            std::array<cv::Point2f, 4> quad{};
            bool hasPts = false;
            if (rowIdx >= 0 && points.rows > rowIdx && points.cols == 4 && points.type() == CV_32FC2) {
                const auto* rowPts = points.ptr<cv::Point2f>(rowIdx);
                for (size_t k = 0; k < 4; ++k) quad[k] = rowPts[k];
                hasPts = true;
            } else if (points.total() == 4 && points.type() == CV_32FC2) {
                const auto* rawPts = points.ptr<cv::Point2f>();
                for (size_t k = 0; k < 4; ++k) quad[k] = rawPts[k];
                hasPts = true;
            }
            appendDecodedQuad(text, quad, hasPts, passInvScale, format, passOffset);
        };

        auto runZxingPass = [&](const cv::Mat& grayPass,
                                float passInvScale,
                                int padPx,
                                cv::Point2f passOffset,
                                ZXing::Binarizer binarizer,
                                ZXing::BarcodeFormats formats,
                                bool isPure = false) -> bool {
            if (grayPass.empty() || grayPass.cols < 16 || grayPass.rows < 16) return false;
            const cv::Mat continuous = grayPass.isContinuous() ? grayPass : grayPass.clone();

            ZXing::ReaderOptions opts;
            opts.setTryHarder(true);
            opts.setTryRotate(true);
            opts.setTryInvert(true);
            opts.setTryDownscale(true);
            opts.setBinarizer(binarizer);
            opts.setTextMode(ZXing::TextMode::Plain);
            opts.setFormats(formats);
            opts.setIsPure(isPure);

            const ZXing::ImageView view(
                continuous.data,
                continuous.cols,
                continuous.rows,
                ZXing::ImageFormat::Lum,
                static_cast<int>(continuous.step));

            const size_t beforeCount = qrResults.size();
            const ZXing::Barcodes barcodes = ZXing::ReadBarcodes(view, opts);
            for (const auto& b : barcodes) {
                if (!b.isValid()) continue;
                const std::string text = b.text();
                if (text.empty()) continue;

                const auto& pos = b.position();
                const float fPad = static_cast<float>(padPx);
                std::array<cv::Point2f, 4> quad = {
                    cv::Point2f(static_cast<float>(pos.topLeft().x) - fPad,
                                static_cast<float>(pos.topLeft().y) - fPad),
                    cv::Point2f(static_cast<float>(pos.topRight().x) - fPad,
                                static_cast<float>(pos.topRight().y) - fPad),
                    cv::Point2f(static_cast<float>(pos.bottomRight().x) - fPad,
                                static_cast<float>(pos.bottomRight().y) - fPad),
                    cv::Point2f(static_cast<float>(pos.bottomLeft().x) - fPad,
                                static_cast<float>(pos.bottomLeft().y) - fPad)
                };
                appendDecodedQuad(text, quad, true, passInvScale,
                                  normalizeBarcodeFormatName(b.format()), passOffset);
            }
            return qrResults.size() > beforeCount;
        };

        // 轻量级 QR 回字形 Finder Pattern 嵌套方阵簇预筛器（~1.5ms）：
        // 用于大图在全图扫描未命中时精准定位角落小码 / 圆点艺术码局部 ROI，避免全图盲目放大
        auto findQrCandidateRois = [](const cv::Mat& grayImg) -> std::vector<cv::Rect> {
            std::vector<cv::Rect> rois;
            if (grayImg.empty() || grayImg.cols < 48 || grayImg.rows < 48) return rois;

            cv::Mat bin;
            cv::adaptiveThreshold(grayImg, bin, 255, cv::ADAPTIVE_THRESH_MEAN_C, cv::THRESH_BINARY_INV, 15, 7);

            std::vector<std::vector<cv::Point>> contours;
            std::vector<cv::Vec4i> hierarchy;
            cv::findContours(bin, contours, hierarchy, cv::RETR_TREE, cv::CHAIN_APPROX_SIMPLE);
            if (contours.empty() || hierarchy.size() != contours.size()) return rois;

            struct FinderCand {
                cv::Rect box;
                float cx = 0.0f;
                float cy = 0.0f;
                float maxSide = 0.0f;
                int depth = 0; // 2=两层嵌套方框, 3=标准三层黑-白-黑回字形
            };
            std::vector<FinderCand> cands;
            cands.reserve(32);

            for (size_t i = 0; i < contours.size(); ++i) {
                const int firstChild = hierarchy[i][2];
                if (firstChild < 0 || contours[i].size() < 4u) continue;
                const cv::Rect r0 = cv::boundingRect(contours[i]);
                if (r0.width < 9 || r0.height < 9 || r0.width > 180 || r0.height > 180) continue;
                const float aspect = static_cast<float>(r0.width) / static_cast<float>(r0.height);
                if (aspect < 0.42f || aspect > 2.40f) continue;

                const double rectArea0 = static_cast<double>(r0.width) * static_cast<double>(r0.height);
                const double area0 = std::abs(cv::contourArea(contours[i]));
                if (area0 < 48.0 || area0 < rectArea0 * 0.35) continue;

                const float cx0 = static_cast<float>(r0.x) + 0.5f * static_cast<float>(r0.width);
                const float cy0 = static_cast<float>(r0.y) + 0.5f * static_cast<float>(r0.height);
                const float maxS0 = static_cast<float>((std::max)(r0.width, r0.height));

                int bestDepth = 0;
                for (int c1 = firstChild; c1 >= 0; c1 = hierarchy[static_cast<size_t>(c1)][0]) {
                    const cv::Rect r1 = cv::boundingRect(contours[static_cast<size_t>(c1)]);
                    const double rectArea1 = static_cast<double>(r1.width) * static_cast<double>(r1.height);
                    const double aRatio1 = rectArea1 / rectArea0;
                    if (aRatio1 < 0.14 || aRatio1 > 0.82) continue;
                    const float cx1 = static_cast<float>(r1.x) + 0.5f * static_cast<float>(r1.width);
                    const float cy1 = static_cast<float>(r1.y) + 0.5f * static_cast<float>(r1.height);
                    if (std::hypot(cx1 - cx0, cy1 - cy0) > maxS0 * 0.32f) continue;

                    if (bestDepth < 2) bestDepth = 2;
                    for (int c2 = hierarchy[static_cast<size_t>(c1)][2]; c2 >= 0; c2 = hierarchy[static_cast<size_t>(c2)][0]) {
                        const cv::Rect r2 = cv::boundingRect(contours[static_cast<size_t>(c2)]);
                        if (r2.width < 2 || r2.height < 2) continue;
                        const double rectArea2 = static_cast<double>(r2.width) * static_cast<double>(r2.height);
                        const double aRatio2 = rectArea2 / (std::max)(1.0, rectArea1);
                        if (aRatio2 < 0.08 || aRatio2 > 0.80) continue;
                        const float cx2 = static_cast<float>(r2.x) + 0.5f * static_cast<float>(r2.width);
                        const float cy2 = static_cast<float>(r2.y) + 0.5f * static_cast<float>(r2.height);
                        if (std::hypot(cx2 - cx0, cy2 - cy0) <= maxS0 * 0.35f) {
                            bestDepth = 3;
                            break;
                        }
                    }
                    if (bestDepth == 3) break;
                }

                if (bestDepth >= 2) {
                    cands.push_back({r0, cx0, cy0, maxS0, bestDepth});
                    if (cands.size() >= 64u) break;
                }
            }

            if (cands.size() < 2u) return rois;

            std::vector<uint8_t> visited(cands.size(), 0);
            struct ScoredRoi {
                cv::Rect roi;
                int score = 0;
            };
            std::vector<ScoredRoi> scored;
            const int64_t imgArea = static_cast<int64_t>(grayImg.cols) * static_cast<int64_t>(grayImg.rows);

            for (size_t i = 0; i < cands.size(); ++i) {
                if (visited[i]) continue;
                std::vector<size_t> queue{i};
                visited[i] = 1;
                cv::Rect unionBox = cands[i].box;
                int tripleCount = (cands[i].depth >= 3) ? 1 : 0;
                float maxFinder = cands[i].maxSide;

                for (size_t qIdx = 0; qIdx < queue.size(); ++qIdx) {
                    const auto& a = cands[queue[qIdx]];
                    for (size_t j = 0; j < cands.size(); ++j) {
                        if (visited[j]) continue;
                        const auto& b = cands[j];
                        const float hiS = (std::max)(a.maxSide, b.maxSide);
                        const float loS = (std::max)(1.0f, (std::min)(a.maxSide, b.maxSide));
                        if (hiS / loS > 2.4f) continue;
                        const float dist = std::hypot(a.cx - b.cx, a.cy - b.cy);
                        if (dist <= hiS * 14.0f) {
                            visited[j] = 1;
                            queue.push_back(j);
                            unionBox |= b.box;
                            if (b.depth >= 3) ++tripleCount;
                            maxFinder = (std::max)(maxFinder, b.maxSide);
                        }
                    }
                }

                const int totalCnt = static_cast<int>(queue.size());
                if (tripleCount >= 2 || (tripleCount >= 1 && totalCnt >= 2) || totalCnt >= 3) {
                    const int pad = (std::max)(
                        static_cast<int>(std::ceil(maxFinder * 2.5f)),
                        (std::max)(unionBox.width, unionBox.height) / 2) + 20;
                    const int rx0 = (std::max)(0, unionBox.x - pad);
                    const int ry0 = (std::max)(0, unionBox.y - pad);
                    const int rx1 = (std::min)(grayImg.cols, unionBox.x + unionBox.width + pad);
                    const int ry1 = (std::min)(grayImg.rows, unionBox.y + unionBox.height + pad);
                    const cv::Rect roi(rx0, ry0, rx1 - rx0, ry1 - ry0);
                    const int64_t roiArea = static_cast<int64_t>(roi.width) * static_cast<int64_t>(roi.height);
                    if (roi.width >= 32 && roi.height >= 32 &&
                        roi.width <= 760 && roi.height <= 760 &&
                        roiArea * 100LL <= imgArea * 70LL) {
                        scored.push_back({roi, tripleCount * 4 + totalCnt});
                    }
                }
            }

            std::sort(scored.begin(), scored.end(), [](const ScoredRoi& a, const ScoredRoi& b) {
                return a.score > b.score;
            });
            for (const auto& s : scored) {
                bool merged = false;
                for (auto& existing : rois) {
                    if ((existing & s.roi).area() > 0) {
                        const cv::Rect u = existing | s.roi;
                        if (u.width <= 760 && u.height <= 760) {
                            existing = u;
                            merged = true;
                            break;
                        }
                    }
                }
                if (!merged) {
                    rois.push_back(s.roi);
                    if (rois.size() >= 3u) break;
                }
            }
            return rois;
        };

        // ── 艺术/圆点/中心 Logo/低对比度多形态学强化解码器（仅在 L1 未命中时按需触发）──
        auto runArtisticEnhancementPasses = [&](const cv::Mat& targetGray,
                                                float passInvScale,
                                                cv::Point2f passOffset) -> bool {
            const int minDim = (std::min)(targetGray.cols, targetGray.rows);
            const int padPx = std::clamp(minDim / 16, kQuietZoneMinPx, kQuietZoneMaxPx);
            const uint8_t borderVal = estimateQuietZoneFillValue(targetGray);
            const bool isDarkCanvas = (borderVal == 0);
            const cv::Mat padded = padQuietZone(targetGray, padPx, borderVal);
            const auto matrixFormats = ZXing::BarcodeFormat::MatrixCodes;

            // L2.1: GlobalHistogram 二值化器（对纯白/纯黑 UI 弹窗截图比局部块阈值更抗空白漂移）
            if (runZxingPass(padded, passInvScale, padPx, passOffset,
                             ZXing::Binarizer::GlobalHistogram, ZXing::BarcodeFormat::Any)) {
                hitLayer = "L2-global-hist";
                return true;
            }

            // L2.2: 形态学圆点桥接（Chrome 恐龙码 / 微信圆点液化码专属：用 3x3 椭圆核桥接相邻圆点 1~3px 微缝）
            auto applyDotBridge = [&](const cv::Mat& src, int kernelSize, int morphShape) {
                cv::Mat bridged;
                const cv::Mat kernel = cv::getStructuringElement(morphShape, cv::Size(kernelSize, kernelSize));
                if (isDarkCanvas) {
                    cv::dilate(src, bridged, kernel);
                } else {
                    cv::erode(src, bridged, kernel);
                }
                return bridged;
            };

            {
                const cv::Mat bridged3 = applyDotBridge(padded, 3, cv::MORPH_ELLIPSE);
                if (runZxingPass(bridged3, passInvScale, padPx, passOffset,
                                 ZXing::Binarizer::LocalAverage, matrixFormats) ||
                    runZxingPass(bridged3, passInvScale, padPx, passOffset,
                                 ZXing::Binarizer::GlobalHistogram, matrixFormats)) {
                    hitLayer = "L2-dot-bridge-3x3";
                    return true;
                }
            }

            // L2.3: 高斯柔化 + Otsu 全局二值化（将分离圆点与圆角定位框柔化连通为规范等高线方块）
            {
                cv::Mat blurred, otsu;
                cv::GaussianBlur(padded, blurred, cv::Size(3, 3), 0.0);
                cv::threshold(blurred, otsu, 0, 255, cv::THRESH_BINARY | cv::THRESH_OTSU);
                if (runZxingPass(otsu, passInvScale, padPx, passOffset,
                                 ZXing::Binarizer::FixedThreshold, matrixFormats)) {
                    hitLayer = "L2-blur-otsu-3x3";
                    return true;
                }
                if (minDim >= 320) {
                    cv::GaussianBlur(padded, blurred, cv::Size(5, 5), 0.0);
                    cv::threshold(blurred, otsu, 0, 255, cv::THRESH_BINARY | cv::THRESH_OTSU);
                    if (runZxingPass(otsu, passInvScale, padPx, passOffset,
                                     ZXing::Binarizer::FixedThreshold, matrixFormats)) {
                        hitLayer = "L2-blur-otsu-5x5";
                        return true;
                    }
                }
            }

            // L2.4: 适度降采样 0.5x + 3x3 轻桥接（专克高清大尺寸圆点码：把 3~5px 粗点间隙压至 1~2px 后一拍即连）
            if (minDim >= 260) {
                cv::Mat halfGray;
                cv::resize(targetGray, halfGray, cv::Size(), 0.5, 0.5, cv::INTER_AREA);
                const int halfPad = std::clamp((std::min)(halfGray.cols, halfGray.rows) / 16,
                                               kQuietZoneMinPx, kQuietZoneMaxPx);
                const cv::Mat halfPadded = padQuietZone(halfGray, halfPad, borderVal);
                const float halfInvScale = passInvScale * 2.0f;

                if (runZxingPass(halfPadded, halfInvScale, halfPad, passOffset,
                                 ZXing::Binarizer::LocalAverage, matrixFormats)) {
                    hitLayer = "L2-half-scale";
                    return true;
                }
                const cv::Mat halfBridged = applyDotBridge(halfPadded, 3, cv::MORPH_ELLIPSE);
                if (runZxingPass(halfBridged, halfInvScale, halfPad, passOffset,
                                 ZXing::Binarizer::LocalAverage, matrixFormats) ||
                    runZxingPass(halfBridged, halfInvScale, halfPad, passOffset,
                                 ZXing::Binarizer::GlobalHistogram, matrixFormats)) {
                    hitLayer = "L2-half-dot-bridge";
                    return true;
                }
            }

            // L2.5: 强力 5x5 圆点桥接（仅在模块尺寸较大的中高清截选上启用）
            if (minDim >= 360) {
                const cv::Mat bridged5 = applyDotBridge(padded, 5, cv::MORPH_ELLIPSE);
                if (runZxingPass(bridged5, passInvScale, padPx, passOffset,
                                 ZXing::Binarizer::GlobalHistogram, matrixFormats)) {
                    hitLayer = "L2-dot-bridge-5x5";
                    return true;
                }
            }

            // L2.6: 低对比度 / 灰底水印码 CLAHE 增强 + 2x 放大微码兜底
            if ((std::max)(targetGray.cols, targetGray.rows) <= 1200) {
                cv::Mat claheImg;
                auto clahe = cv::createCLAHE(2.5, cv::Size(8, 8));
                clahe->apply(padded, claheImg);
                if (runZxingPass(claheImg, passInvScale, padPx, passOffset,
                                 ZXing::Binarizer::LocalAverage, ZXing::BarcodeFormat::Any)) {
                    hitLayer = "L2-clahe";
                    return true;
                }
                if ((std::max)(targetGray.cols, targetGray.rows) <= 640) {
                    cv::Mat up2;
                    cv::resize(targetGray, up2, cv::Size(), 2.0, 2.0, cv::INTER_CUBIC);
                    const int upPad = kQuietZoneMinPx * 2;
                    const cv::Mat upPadded = padQuietZone(up2, upPad, borderVal);
                    if (runZxingPass(upPadded, passInvScale * 0.5f, upPad, passOffset,
                                     ZXing::Binarizer::LocalAverage, ZXing::BarcodeFormat::Any)) {
                        hitLayer = "L2-upscale-2x";
                        return true;
                    }
                }
            }

            // L2.7: 若边缘估测为暗底但其实是浅色弹窗嵌入深色桌面，补一次纯白 Quiet Zone 复核
            if (isDarkCanvas) {
                const cv::Mat whitePadded = padQuietZone(targetGray, padPx, 255);
                if (runZxingPass(whitePadded, passInvScale, padPx, passOffset,
                                 ZXing::Binarizer::LocalAverage, matrixFormats)) {
                    hitLayer = "L2-white-border";
                    return true;
                }
            }
            return false;
        };

        // ═════════════════════════════════════════════════════════════════════
        // L1：ZXing-C++ 原生全格式极速直出（自动补齐 Quiet Zone 静默边）
        // ═════════════════════════════════════════════════════════════════════
        {
            const int minBaseDim = (std::min)(baseGray.cols, baseGray.rows);
            const int basePadPx = std::clamp(minBaseDim / 16, kQuietZoneMinPx, kQuietZoneMaxPx);
            const uint8_t baseBorderVal = estimateQuietZoneFillValue(baseGray);
            const cv::Mat basePadded = padQuietZone(baseGray, basePadPx, baseBorderVal);

            if (runZxingPass(basePadded, baseInvScale, basePadPx, {0.0f, 0.0f},
                             ZXing::Binarizer::LocalAverage, ZXing::BarcodeFormat::Any)) {
                hitLayer = "L1-zxing";
            } else if (minBaseDim < kCompactSmallSide) {
                cv::Mat up2;
                cv::resize(baseGray, up2, cv::Size(), 2.0, 2.0, cv::INTER_CUBIC);
                const int upPad = kQuietZoneMinPx * 2;
                const cv::Mat upPadded = padQuietZone(up2, upPad, baseBorderVal);
                if (runZxingPass(upPadded, baseInvScale * 0.5f, upPad, {0.0f, 0.0f},
                                 ZXing::Binarizer::LocalAverage, ZXing::BarcodeFormat::Any)) {
                    hitLayer = "L1-zxing-2x";
                }
            }
        }

        // ═════════════════════════════════════════════════════════════════════
        // L2：艺术圆点/Logo 形态学增强 + 大图局部 ROI 聚焦解码
        // ═════════════════════════════════════════════════════════════════════
        if (qrResults.empty()) {
            const bool enhancedHit = runArtisticEnhancementPasses(baseGray, baseInvScale, {0.0f, 0.0f});
            if (!enhancedHit && (std::max)(baseGray.cols, baseGray.rows) > 640) {
                std::vector<cv::Rect> candidateRois = findQrCandidateRois(baseGray);
                if (candidateRois.empty() && isDarkBackgroundImage(image)) {
                    cv::Mat invGray = 255 - baseGray;
                    candidateRois = findQrCandidateRois(invGray);
                }
                for (const auto& rawRoi : candidateRois) {
                    const cv::Rect roi = rawRoi & cv::Rect(0, 0, baseGray.cols, baseGray.rows);
                    if (roi.width < 24 || roi.height < 24) continue;
                    const cv::Mat patch = baseGray(roi).clone();
                    const cv::Point2f offset(
                        static_cast<float>(roi.x) * baseInvScale,
                        static_cast<float>(roi.y) * baseInvScale);
                    const int roiPad = std::clamp((std::min)(patch.cols, patch.rows) / 16,
                                                  kQuietZoneMinPx, kQuietZoneMaxPx);
                    const uint8_t roiBorder = estimateQuietZoneFillValue(patch);
                    const cv::Mat roiPadded = padQuietZone(patch, roiPad, roiBorder);
                    if (runZxingPass(roiPadded, baseInvScale, roiPad, offset,
                                     ZXing::Binarizer::LocalAverage, ZXing::BarcodeFormat::MatrixCodes)) {
                        hitLayer = "L2-roi-zxing";
                        break;
                    }
                    if (runArtisticEnhancementPasses(patch, baseInvScale, offset)) {
                        hitLayer = "L2-roi-artistic";
                        break;
                    }
                }
            }
        }

        // ═════════════════════════════════════════════════════════════════════
        // L3：OpenCV QRCodeDetector / BarcodeDetector 最终兜底（仅前两层全空时触发）
        // ═════════════════════════════════════════════════════════════════════
        if (qrResults.empty()) {
            cv::Mat fbGray = baseGray;
            float fbInvScale = baseInvScale;
            const int fbMax = (std::max)(fbGray.cols, fbGray.rows);
            if (fbMax > kOpenCvFallbackMaxSide) {
                const float sc = static_cast<float>(kOpenCvFallbackMaxSide) / static_cast<float>(fbMax);
                cv::resize(baseGray, fbGray, cv::Size(), sc, sc, cv::INTER_AREA);
                fbInvScale = baseInvScale / sc;
            }

            const int fbPad = kQuietZoneMinPx;
            const uint8_t fbBorder = estimateQuietZoneFillValue(fbGray);
            const cv::Mat fbPadded = padQuietZone(fbGray, fbPad, fbBorder);
            const cv::Point2f fbOffset(
                -static_cast<float>(fbPad) * fbInvScale,
                -static_cast<float>(fbPad) * fbInvScale);

            cv::QRCodeDetector detector;
            try {
                std::vector<std::string> decoded;
                cv::Mat points;
                (void)detector.detectAndDecodeMulti(fbPadded, decoded, points);
                for (int i = 0; i < static_cast<int>(decoded.size()); ++i) {
                    appendOpenCvDecoded(decoded[static_cast<size_t>(i)], points, i, fbInvScale, "QR_CODE", fbOffset);
                }
                if (qrResults.empty()) {
                    cv::Mat singlePoints;
                    std::string singleDecoded = detector.detectAndDecode(fbPadded, singlePoints);
                    appendOpenCvDecoded(singleDecoded, singlePoints, 0, fbInvScale, "QR_CODE", fbOffset);
                }
                if (!qrResults.empty()) {
                    hitLayer = "L3-opencv-qr";
                }
            } catch (...) {
            }

            if (qrResults.empty()) {
                try {
                    cv::barcode::BarcodeDetector barcodeDetector;
                    std::vector<std::string> barInfos;
                    std::vector<std::string> barTypes;
                    cv::Mat barPoints;
                    bool barDecoded = barcodeDetector.detectAndDecodeWithType(fbGray, barInfos, barTypes, barPoints);
                    if (!barDecoded && fbGray.cols >= 80 && fbGray.rows >= 32 &&
                        fbGray.cols <= 960 && fbGray.rows <= 640) {
                        cv::Mat wholePts(1, 4, CV_32FC2);
                        auto* wp = wholePts.ptr<cv::Point2f>(0);
                        wp[0] = cv::Point2f(0.0f, static_cast<float>(fbGray.rows - 1));
                        wp[1] = cv::Point2f(0.0f, 0.0f);
                        wp[2] = cv::Point2f(static_cast<float>(fbGray.cols - 1), 0.0f);
                        wp[3] = cv::Point2f(static_cast<float>(fbGray.cols - 1), static_cast<float>(fbGray.rows - 1));
                        barInfos.clear();
                        barTypes.clear();
                        if (barcodeDetector.decodeWithType(fbGray, wholePts, barInfos, barTypes)) {
                            barPoints = wholePts;
                            barDecoded = true;
                        }
                    }
                    if (barDecoded) {
                        for (size_t bi = 0; bi < barInfos.size(); ++bi) {
                            const std::string fmt = (bi < barTypes.size() && !barTypes[bi].empty())
                                ? barTypes[bi]
                                : std::string("BARCODE");
                            appendOpenCvDecoded(barInfos[bi], barPoints, static_cast<int>(bi), fbInvScale, fmt);
                        }
                        if (!qrResults.empty()) {
                            hitLayer = "L3-opencv-barcode";
                        }
                    }
                } catch (...) {
                }
            }
        }

        const auto elapsedMs = std::chrono::duration_cast<std::chrono::milliseconds>(
            std::chrono::steady_clock::now() - scanStart).count();
        LOG_DEBUG("QR/Barcode scan done: {}x{}, layer={}, found={}, elapsed={}ms",
                  image.cols, image.rows, hitLayer, qrResults.size(), elapsedMs);
    } catch (const std::exception& e) {
        LOG_WARN("QR detection skipped due to exception: {}", e.what());
    }
    return qrResults;
}

OcrEngine& OcrEngine::instance() {
    static OcrEngine inst;
    return inst;
}

bool OcrEngine::ensureWindowsOcrProbed() const noexcept {
    const int cached = m_windowsOcrState.load(std::memory_order_acquire);
    if (cached != 0) {
        return cached == 2;
    }
    std::lock_guard<std::mutex> lock(m_probeMutex);
    const int rechecked = m_windowsOcrState.load(std::memory_order_acquire);
    if (rechecked != 0) {
        return rechecked == 2;
    }
    bool ok = false;
    try {
        ok = runInMtaSafe([]() -> bool {
            return static_cast<bool>(createEngine());
        });
        if (ok) {
            LOG_INFO("OCR 引擎已就绪 (Windows.Media.Ocr)");
        } else {
            LOG_WARN("未检测到 OCR 语言包，OCR 功能不可用。可在系统设置中添加语言的“可选功能 → 光学字符识别”");
        }
    } catch (const std::exception& e) {
        LOG_ERROR("OCR 引擎初始化异常: {}", e.what());
        ok = false;
    } catch (...) {
        ok = false;
    }
    m_windowsOcrState.store(ok ? 2 : 1, std::memory_order_release);
    return ok;
}

bool OcrEngine::isWindowsOcrAvailable() const noexcept {
    return ensureWindowsOcrProbed();
}

bool OcrEngine::hasWindowsOcrChineseLanguagePack() const noexcept {
    const int cached = m_windowsOcrZhState.load(std::memory_order_acquire);
    if (cached != 0) {
        return cached == 2;
    }
    if (!ensureWindowsOcrProbed()) {
        m_windowsOcrZhState.store(1, std::memory_order_release);
        return false;
    }
    std::lock_guard<std::mutex> lock(m_probeMutex);
    const int rechecked = m_windowsOcrZhState.load(std::memory_order_acquire);
    if (rechecked != 0) {
        return rechecked == 2;
    }
    bool hasZh = false;
    try {
        hasZh = runInMtaSafe([]() -> bool {
            const auto installed = wmo::OcrEngine::AvailableRecognizerLanguages();
            for (const auto& lang : installed) {
                const std::string tag = toLowerAsciiCopy(
                    tools3000::core::WinUtils::wstringToUtf8(lang.LanguageTag().c_str()));
                if (tag == "zh" || tag == "zh-cn" || tag == "zh-sg" || tag.rfind("zh-hans", 0) == 0) {
                    return true;
                }
            }
            return false;
        });
    } catch (...) {
        hasZh = false;
    }
    m_windowsOcrZhState.store(hasZh ? 2 : 1, std::memory_order_release);
    return hasZh;
}

bool OcrEngine::isAvailable() const {
    const auto customVlm = loadCustomVlmConfig(true);
    if (customVlm.enabled && isCustomVlmConfigReady(customVlm)) {
        return true;
    }
    if (DeepOcrEngine::instance().isModelInstalled()) {
        return true;
    }
    return ensureWindowsOcrProbed();
}

bool OcrEngine::initialize() {
    // 惰性按需探测策略：冷启动不提前实例化 WinRT Windows.Media.Ocr（直省 ~20~40MB PrivateCommit 与 MTA 线程池），
    // 首次执行识字或打开 OCR 设置页查询状态时再按需探测并缓存结果。
    LOG_DEBUG("OcrEngine: deferred WinRT Windows.Media.Ocr probe until first use");
    return true;
}

namespace {

struct CachedOcrEntry {
    uint64_t key = 0;
    int width = 0;
    int height = 0;
    bool hasQrChecked = false;
    OcrPageExtraction page;
};

constexpr size_t kMaxRecentOcrCacheEntries = 8;
std::mutex g_ocrCacheMutex;
std::vector<CachedOcrEntry> g_ocrRecentCache;

uint64_t computeImageOcrCacheKey(const cv::Mat& image, std::string_view effectiveRoute) noexcept {
    if (image.empty() || image.cols <= 0 || image.rows <= 0) return 0;
    uint64_t h = 14695981039346656037ULL;
    auto mix = [&](uint64_t v) noexcept {
        h ^= v;
        h *= 1099511628211ULL;
    };
    mix(static_cast<uint64_t>(image.cols));
    mix(static_cast<uint64_t>(image.rows));
    mix(static_cast<uint64_t>(image.type()));
    for (unsigned char ch : effectiveRoute) {
        mix(ch);
    }

    const int elemBytes = static_cast<int>(image.elemSize());
    const int gridY = (std::min)(image.rows, 40);
    const int gridX = (std::min)(image.cols, 40);
    for (int gy = 0; gy < gridY; ++gy) {
        const int r = (gy * (image.rows - 1)) / (std::max)(1, gridY - 1);
        const uint8_t* rowPtr = image.ptr<uint8_t>(r);
        for (int gx = 0; gx < gridX; ++gx) {
            const int c = (gx * (image.cols - 1)) / (std::max)(1, gridX - 1);
            const uint8_t* px = rowPtr + static_cast<size_t>(c * elemBytes);
            uint64_t packed = 0;
            for (int b = 0; b < (std::min)(elemBytes, 4); ++b) {
                packed |= (static_cast<uint64_t>(px[b]) << (b * 8));
            }
            mix(packed);
        }
    }
    return h == 0 ? 1ULL : h;
}

bool lookupRecentOcrCache(uint64_t key, int w, int h, bool requireQr, OcrPageExtraction& outPage) {
    if (key == 0) return false;
    std::lock_guard<std::mutex> lock(g_ocrCacheMutex);
    for (size_t i = 0; i < g_ocrRecentCache.size(); ++i) {
        const auto& e = g_ocrRecentCache[i];
        if (e.key == key && e.width == w && e.height == h && (!requireQr || e.hasQrChecked)) {
            outPage = e.page;
            if (i + 1 < g_ocrRecentCache.size()) {
                CachedOcrEntry promoted = std::move(g_ocrRecentCache[i]);
                g_ocrRecentCache.erase(g_ocrRecentCache.begin() + static_cast<std::ptrdiff_t>(i));
                g_ocrRecentCache.push_back(std::move(promoted));
            }
            return true;
        }
    }
    return false;
}

void storeRecentOcrCache(uint64_t key, int w, int h, bool hasQrChecked, const OcrPageExtraction& page) {
    if (key == 0) return;
    std::lock_guard<std::mutex> lock(g_ocrCacheMutex);
    for (size_t i = 0; i < g_ocrRecentCache.size(); ++i) {
        if (g_ocrRecentCache[i].key == key && g_ocrRecentCache[i].width == w && g_ocrRecentCache[i].height == h) {
            if (!hasQrChecked && g_ocrRecentCache[i].hasQrChecked) {
                return;
            }
            g_ocrRecentCache.erase(g_ocrRecentCache.begin() + static_cast<std::ptrdiff_t>(i));
            break;
        }
    }
    if (g_ocrRecentCache.size() >= kMaxRecentOcrCacheEntries) {
        g_ocrRecentCache.erase(g_ocrRecentCache.begin());
    }
    g_ocrRecentCache.push_back(CachedOcrEntry{key, w, h, hasQrChecked, page});
}

void clearRecentOcrCache() {
    std::lock_guard<std::mutex> lock(g_ocrCacheMutex);
    g_ocrRecentCache.clear();
}

void persistLastOcrBackendBucket(const std::string& rawBackend) {
    std::string bucket;
    if (rawBackend == "winml_dml_gpu" || rawBackend == "winml_gpu") {
        bucket = "winml_gpu";
    } else if (rawBackend == "winml_cpu") {
        bucket = "winml_cpu";
    } else if (rawBackend == "opencv_dnn_cpu" || rawBackend == "opencv") {
        bucket = "opencv";
    } else {
        return;
    }
    auto& cfg = tools3000::core::ConfigManager::instance();
    if (cfg.get<std::string>("/ocr/lastActiveBackend", "") != bucket) {
        cfg.set<std::string>("/ocr/lastActiveBackend", bucket);
    }
}

std::vector<OcrEngineSource> buildDeepOcrEngineSources(const DeepOcrRunStats& stats) {
    auto& deep = DeepOcrEngine::instance();
    const std::string gen = !stats.engineGeneration.empty()
        ? stats.engineGeneration
        : deep.installedEngineGeneration();
    const std::string tier = !stats.activeTier.empty()
        ? stats.activeTier
        : deep.effectiveModelTier();
    std::string backend = stats.activeBackend;
    if (backend.empty() || backend == "none") {
        backend = deep.lastActiveBackendName();
    }
    if (backend == "none") {
        backend.clear();
    }

    const bool isV6 = (gen != "v4");
    const bool isServer = (tier == "server");

    std::vector<OcrEngineSource> sources;
    sources.reserve(3);
    sources.push_back(OcrEngineSource{
        isServer ? (isV6 ? "ppocr_v6_medium" : "ppocr_v4_server")
                 : (isV6 ? "ppocr_v6_small" : "ppocr_v4_mobile"),
        backend,
        0u,
        false
    });

    if (!isServer && stats.serverRefinedCount > 0) {
        sources.push_back(OcrEngineSource{
            isV6 ? "ppocr_v6_medium" : "ppocr_v4_server",
            backend,
            static_cast<uint32_t>(stats.serverRefinedCount),
            true
        });
    }

    if (!stats.detectedScript.empty() && stats.detectedScript != "cjk") {
        sources.push_back(OcrEngineSource{
            "script_" + stats.detectedScript,
            backend,
            0u,
            true
        });
    }
    return sources;
}

std::wstring formatSingleOcrSourceShortName(std::string_view id, bool isChineseUi) {
    if (id == "custom_vlm") {
        return isChineseUi ? L"自定义多模态" : L"Custom VLM";
    }
    if (id.rfind("custom_vlm:", 0) == 0) {
        const std::string_view modelPart = id.substr(11u);
        if (!modelPart.empty()) {
            return tools3000::core::WinUtils::utf8ToWstring(std::string(modelPart));
        }
        return isChineseUi ? L"自定义多模态" : L"Custom VLM";
    }
    if (id == "windows_ocr" || id == "windows") {
        return tools3000::core::trWCstrFor(isChineseUi, L"系统 OCR", L"Windows OCR");
    }
    if (id == "ppocr_v6_small") {
        return tools3000::core::trWCstrFor(isChineseUi, L"PP-OCRv6 轻量", L"PP-OCRv6 Small");
    }
    if (id == "ppocr_v6_medium") {
        return tools3000::core::trWCstrFor(isChineseUi, L"PP-OCRv6 高精度", L"PP-OCRv6 Medium");
    }
    if (id == "ppocr_v4_mobile") {
        return tools3000::core::trWCstrFor(isChineseUi, L"PP-OCRv4 轻量", L"PP-OCRv4 Mobile");
    }
    if (id == "ppocr_v4_server") {
        return tools3000::core::trWCstrFor(isChineseUi, L"PP-OCRv4 高精度", L"PP-OCRv4 Server");
    }
    if (id == "script_korean") {
        return tools3000::core::trWCstrFor(isChineseUi, L"韩语包", L"Korean Pack");
    }
    if (id == "script_cyrillic") {
        return tools3000::core::trWCstrFor(isChineseUi, L"俄语包", L"Cyrillic Pack");
    }
    if (id == "script_arabic") {
        return tools3000::core::trWCstrFor(isChineseUi, L"阿语包", L"Arabic Pack");
    }
    if (id == "script_thai") {
        return tools3000::core::trWCstrFor(isChineseUi, L"泰语包", L"Thai Pack");
    }
    if (id == "script_japan") {
        return tools3000::core::trWCstrFor(isChineseUi, L"日语包", L"Japanese Pack");
    }
    if (id == "script_latin") {
        return tools3000::core::trWCstrFor(isChineseUi, L"欧文包", L"Latin Pack");
    }
    return tools3000::core::WinUtils::utf8ToWstring(std::string(id));
}

std::wstring formatOcrBackendLabel(std::string_view backend, bool isChineseUi) {
    if (backend == "winml_dml_gpu") {
        return L"GPU DirectML";
    }
    if (backend == "winml_cpu") {
        return L"CPU WinML";
    }
    if (backend == "opencv_dnn_cpu") {
        return L"CPU DNN";
    }
    if (backend == "system") {
        return tools3000::core::trWCstrFor(isChineseUi, L"Windows 系统引擎", L"Windows System");
    }
    if (backend == "remote_vlm") {
        return isChineseUi ? L"自定义多模态模型" : L"Custom Vision LLM";
    }
    return {};
}

} // namespace

void OcrEngine::recordLastProvenance(const std::vector<OcrEngineSource>& sources, long long elapsedMs) {
    std::lock_guard<std::mutex> lock(m_lastProvenanceMutex);
    m_lastProvenanceSources = sources;
    m_lastProvenanceElapsedMs = elapsedMs;
}

std::vector<OcrEngineSource> OcrEngine::lastEngineSources(long long* outElapsedMs) const {
    std::lock_guard<std::mutex> lock(m_lastProvenanceMutex);
    if (outElapsedMs) {
        *outElapsedMs = m_lastProvenanceElapsedMs;
    }
    return m_lastProvenanceSources;
}

void OcrEngine::mergeEngineSources(
    std::vector<OcrEngineSource>& target,
    const std::vector<OcrEngineSource>& incoming) {
    for (const auto& inc : incoming) {
        if (inc.id.empty()) continue;
        bool found = false;
        for (auto& existing : target) {
            if (existing.id == inc.id) {
                existing.refinedCount += inc.refinedCount;
                if (existing.backend.empty() && !inc.backend.empty()) {
                    existing.backend = inc.backend;
                }
                if (!inc.isAuxiliary) {
                    existing.isAuxiliary = false;
                }
                found = true;
                break;
            }
        }
        if (!found) {
            target.push_back(inc);
        }
    }
}

void OcrEngine::formatEngineProvenance(
    const std::vector<OcrEngineSource>& sources,
    long long elapsedMs,
    bool isChineseUi,
    std::wstring& outShortLabel,
    std::wstring& outDetailTooltip) {
    outShortLabel.clear();
    outDetailTooltip.clear();

    std::vector<OcrEngineSource> deduped;
    mergeEngineSources(deduped, sources);
    if (deduped.empty()) {
        return;
    }

    // 主引擎在前、辅助源在后（稳定保序）
    std::stable_sort(deduped.begin(), deduped.end(),
                     [](const OcrEngineSource& a, const OcrEngineSource& b) {
                         return !a.isAuxiliary && b.isAuxiliary;
                     });

    const std::wstring firstName = formatSingleOcrSourceShortName(deduped[0].id, isChineseUi);
    if (deduped.size() == 1u) {
        outShortLabel = firstName;
    } else if (deduped.size() == 2u) {
        // 同代轻量 + 高精度精修，去重前缀更简洁："PP-OCRv6 轻量 + 高精度"
        if (deduped[0].id == "ppocr_v6_small" && deduped[1].id == "ppocr_v6_medium") {
            outShortLabel = firstName + L" + " + tools3000::core::trWCstrFor(isChineseUi, L"高精度", L"Medium");
        } else if (deduped[0].id == "ppocr_v4_mobile" && deduped[1].id == "ppocr_v4_server") {
            outShortLabel = firstName + L" + " + tools3000::core::trWCstrFor(isChineseUi, L"高精度", L"Server");
        } else {
            outShortLabel = firstName + L" + " + formatSingleOcrSourceShortName(deduped[1].id, isChineseUi);
        }
    } else {
        outShortLabel = firstName + L" +" + std::to_wstring(deduped.size() - 1u);
    }

    std::wstring detailBody;
    std::wstring primaryBackendLabel;
    for (size_t i = 0; i < deduped.size(); ++i) {
        if (i > 0) detailBody += L" + ";
        detailBody += formatSingleOcrSourceShortName(deduped[i].id, isChineseUi);
        if (deduped[i].refinedCount > 0) {
            if (isChineseUi) {
                detailBody += L"（" + std::wstring(tools3000::core::trWCstrFor(true, L"精修", L"Refined")) +
                              L" " + std::to_wstring(deduped[i].refinedCount) +
                              L" " + std::wstring(tools3000::core::trWCstrFor(true, L"行", L"lines")) + L"）";
            } else {
                detailBody += L" (refined " + std::to_wstring(deduped[i].refinedCount) + L")";
            }
        }
        if (primaryBackendLabel.empty() && !deduped[i].backend.empty()) {
            primaryBackendLabel = formatOcrBackendLabel(deduped[i].backend, isChineseUi);
        }
    }

    const std::wstring prefix = (deduped.size() > 1u)
        ? (std::wstring(tools3000::core::trWCstrFor(isChineseUi, L"识别引擎", L"OCR Engines")) +
           (isChineseUi ? L"（" : L" (") + std::to_wstring(deduped.size()) +
           (isChineseUi ? L"）：" : L"): "))
        : std::wstring(tools3000::core::trWCstrFor(isChineseUi, L"识别引擎：", L"OCR Engine: "));
    outDetailTooltip = prefix + detailBody;

    if (!primaryBackendLabel.empty()) {
        outDetailTooltip += L" · " + primaryBackendLabel;
    }
    if (elapsedMs > 0) {
        outDetailTooltip += L" · " + std::to_wstring(elapsedMs) + L" ms";
    }
}

void OcrEngine::shutdown() {
    clearRecentOcrCache();
    DeepOcrEngine::instance().shutdown();
    m_windowsOcrState.store(0, std::memory_order_release);
    winrt::clear_factory_cache();
    LOG_INFO("OCR 引擎已关闭");
}

void OcrEngine::clearCache() {
    clearRecentOcrCache();
}

tools3000::core::translate::CustomVlmConfig OcrEngine::loadCustomVlmConfig(bool resolveSharedCreds) {
    using tools3000::core::ConfigManager;
    using tools3000::core::translate::CustomVlmConfig;
    using tools3000::core::translate::TranslationService;

    CustomVlmConfig cfg{};
    try {
        auto& cm = ConfigManager::instance();
        cfg.enabled = cm.get<bool>("/ocr/customVlmEnabled", false);
        cfg.baseUrl = cm.get<std::string>("/ocr/customVlmBaseUrl", "");
        cfg.model = cm.get<std::string>("/ocr/customVlmModel", "");
        cfg.fallbackLocal = cm.get<bool>("/ocr/customVlmFallbackLocal", true);
        cfg.reuseTranslateCreds = cm.get<bool>("/ocr/customVlmReuseTranslateCreds", false);
        cfg.timeoutMs = std::clamp(cm.get<int>("/ocr/customVlmTimeoutMs", 30000), 3000, 60000);

        const std::string encKey = cm.get<std::string>("/ocr/customVlmApiKeyEnc", "");
        if (!encKey.empty()) {
            cfg.apiKey = TranslationService::unprotectSecretFromStorage(encKey);
        }
        if (cfg.apiKey.empty()) {
            // 向后兼容可能存在的手写明文配置项
            const std::string legacyPlain = cm.get<std::string>("/ocr/customVlmApiKey", "");
            if (!legacyPlain.empty()) {
                cfg.apiKey = legacyPlain;
            }
        }

        if (resolveSharedCreds && (cfg.reuseTranslateCreds || (cfg.apiKey.empty() && cfg.baseUrl.empty()))) {
            const auto tr = TranslationService::instance().loadSettings();
            if (cfg.baseUrl.empty() && !tr.openaiBaseUrl.empty() &&
                !TranslationService::isKeylessPublicOpenAiUrl(tr.openaiBaseUrl)) {
                cfg.baseUrl = tr.openaiBaseUrl;
            }
            if (cfg.apiKey.empty() && !tr.openaiApiKey.empty()) {
                cfg.apiKey = tr.openaiApiKey;
            }
            if (cfg.model.empty() && !tr.vlmOcrModel.empty()) {
                cfg.model = tr.vlmOcrModel;
            }
        }
    } catch (...) {
    }
    return cfg;
}

bool OcrEngine::saveCustomVlmConfig(
    const tools3000::core::translate::CustomVlmConfig& cfg,
    bool updateApiKey,
    bool clearApiKey) {
    using tools3000::core::ConfigManager;
    using tools3000::core::translate::TranslationService;

    nlohmann::json ocrPatch = {
        {"customVlmEnabled", cfg.enabled},
        {"customVlmBaseUrl", cfg.baseUrl},
        {"customVlmModel", cfg.model},
        {"customVlmFallbackLocal", cfg.fallbackLocal},
        {"customVlmReuseTranslateCreds", cfg.reuseTranslateCreds},
        {"customVlmTimeoutMs", std::clamp(cfg.timeoutMs > 0 ? cfg.timeoutMs : 30000, 3000, 60000)},
    };
    if (clearApiKey) {
        ocrPatch["customVlmApiKeyEnc"] = "";
        ocrPatch["customVlmApiKey"] = "";
    } else if (updateApiKey) {
        ocrPatch["customVlmApiKeyEnc"] = cfg.apiKey.empty()
            ? std::string{}
            : TranslationService::protectSecretForStorage(cfg.apiKey);
        // 清理任何历史明文残留，确保仅保存 DPAPI 密文
        ocrPatch["customVlmApiKey"] = "";
    }
    const bool ok = ConfigManager::instance().mergePatch({{"ocr", ocrPatch}}, "/ocr");
    if (ok) {
        clearRecentOcrCache();
    }
    return ok;
}

bool OcrEngine::isCustomVlmConfigReady(
    const tools3000::core::translate::CustomVlmConfig& cfg,
    std::string* outReasonCode) {
    using tools3000::core::translate::TranslationService;
    auto trimCopy = [](std::string_view sv) -> std::string {
        size_t s = 0;
        while (s < sv.size() && std::isspace(static_cast<unsigned char>(sv[s]))) ++s;
        size_t e = sv.size();
        while (e > s && std::isspace(static_cast<unsigned char>(sv[e - 1]))) --e;
        return std::string(sv.substr(s, e - s));
    };

    const std::string baseUrl = trimCopy(cfg.baseUrl);
    const std::string model = trimCopy(cfg.model);
    const std::string apiKey = trimCopy(cfg.apiKey);

    if (baseUrl.empty()) {
        if (outReasonCode) *outReasonCode = "missing_base_url";
        return false;
    }
    if (model.empty()) {
        if (outReasonCode) *outReasonCode = "missing_model";
        return false;
    }
    if (TranslationService::isKeylessPublicOpenAiUrl(baseUrl)) {
        if (outReasonCode) *outReasonCode = "vlm_model_required";
        return false;
    }
    std::string fullUrl;
    if (!TranslationService::normalizeOpenAiChatUrl(baseUrl, fullUrl)) {
        if (outReasonCode) *outReasonCode = "invalid_base_url";
        return false;
    }
    if (apiKey.empty() && !TranslationService::isLoopbackHttpUrl(fullUrl)) {
        if (outReasonCode) *outReasonCode = "missing_api_key";
        return false;
    }
    if (outReasonCode) outReasonCode->clear();
    return true;
}

tools3000::core::translate::VlmStructuredOcrResult OcrEngine::recognizeWithCustomVlm(
    const cv::Mat& image,
    const tools3000::core::translate::CustomVlmConfig& cfg,
    const std::atomic<bool>* cancelFlag) {
    using tools3000::core::translate::VlmStructuredOcrResult;
    using tools3000::core::translate::VlmVisionOcr;

    if (image.empty() || image.cols <= 0 || image.rows <= 0) {
        VlmStructuredOcrResult out{};
        out.errorCode = "empty_input";
        out.errorDetail = "Input image is empty";
        return out;
    }

    // 超大截图等比控边至 <= 2048px 再编码上传（降低带宽与推理耗时，0..1000 归一化坐标仍精确还原至原图像素）
    cv::Mat uploadMat = image;
    constexpr int kMaxUploadEdge = 2048;
    const int longEdge = (std::max)(image.cols, image.rows);
    if (longEdge > kMaxUploadEdge) {
        const double ratio = static_cast<double>(kMaxUploadEdge) / static_cast<double>(longEdge);
        const int scaledW = (std::max)(1, static_cast<int>(std::lround(image.cols * ratio)));
        const int scaledH = (std::max)(1, static_cast<int>(std::lround(image.rows * ratio)));
        cv::resize(image, uploadMat, cv::Size(scaledW, scaledH), 0.0, 0.0, cv::INTER_AREA);
    }

    std::vector<uint8_t> pngBuf;
    if (!cv::imencode(".png", uploadMat, pngBuf) || pngBuf.empty()) {
        VlmStructuredOcrResult out{};
        out.errorCode = "encode_failed";
        out.errorDetail = "Failed to encode image as PNG";
        return out;
    }
    const std::string b64 = tools3000::core::WinUtils::base64Encode(pngBuf);
    return VlmVisionOcr::recognizeWithRegionsPngBase64(b64, image.cols, image.rows, cfg, cancelFlag);
}

std::vector<OcrResult> OcrEngine::buildOcrResultsFromVlmRegions(
    const tools3000::core::translate::VlmStructuredOcrResult& vlmRes,
    int imageWidth,
    int imageHeight) {
    std::vector<OcrResult> out;
    if (!vlmRes.success || vlmRes.lines.empty()) {
        return out;
    }

    const int safeW = (std::max)(1, imageWidth);
    const int safeH = (std::max)(1, imageHeight);

    size_t noBboxCount = 0;
    for (const auto& l : vlmRes.lines) {
        if (!l.text.empty() && !l.hasBbox) {
            ++noBboxCount;
        }
    }

    const int marginX = std::clamp(safeW / 25, 4, 32);
    const int marginY = std::clamp(safeH / 25, 4, 28);
    const int usableW = (std::max)(1, safeW - marginX * 2);
    const int usableH = (std::max)(1, safeH - marginY * 2);
    const int fallbackSlotH = (noBboxCount > 0)
        ? (std::max)(12, usableH / static_cast<int>(noBboxCount))
        : 24;
    const int fallbackBoxH = std::clamp(fallbackSlotH - 2, 12, 48);

    out.reserve(vlmRes.lines.size());
    size_t noBboxIdx = 0;
    int alignedRowSeq = 0;

    for (const auto& line : vlmRes.lines) {
        if (line.text.empty()) continue;

        OcrResult item{};
        item.text = line.text;
        item.confidence = line.hasBbox ? 0.96f : 0.88f;
        item.layoutRegionId = 0;
        item.alignedRowId = alignedRowSeq++;

        if (line.hasBbox) {
            const int x1 = std::clamp(line.x1, 0, (std::max)(0, safeW - 1));
            const int y1 = std::clamp(line.y1, 0, (std::max)(0, safeH - 1));
            const int x2 = std::clamp(line.x2, x1 + 1, safeW);
            const int y2 = std::clamp(line.y2, y1 + 1, safeH);
            item.box = cv::Rect(x1, y1, (std::max)(1, x2 - x1), (std::max)(1, y2 - y1));
        } else {
            const int yTop = std::clamp(
                marginY + static_cast<int>(noBboxIdx) * fallbackSlotH,
                0,
                (std::max)(0, safeH - 1));
            const int h = (std::min)(fallbackBoxH, (std::max)(1, safeH - yTop));
            item.box = cv::Rect(
                std::clamp(marginX, 0, (std::max)(0, safeW - 1)),
                yTop,
                (std::min)(usableW, (std::max)(1, safeW - marginX)),
                (std::max)(1, h));
            ++noBboxIdx;
        }
        item.charBoxes = buildProportionalCharBoxes(item.text, item.box);
        out.push_back(std::move(item));
    }
    return out;
}

void OcrEngine::setCustomVlmInvokerForTesting(CustomVlmInvoker invoker) {
    std::lock_guard<std::mutex> lock(m_customVlmInvokerMutex);
    m_customVlmInvokerForTesting = std::move(invoker);
    clearRecentOcrCache();
}

tools3000::core::translate::VlmStructuredOcrResult OcrEngine::invokeCustomVlm(
    const cv::Mat& image,
    const tools3000::core::translate::CustomVlmConfig& cfg) const {
    CustomVlmInvoker customFn;
    {
        std::lock_guard<std::mutex> lock(m_customVlmInvokerMutex);
        customFn = m_customVlmInvokerForTesting;
    }
    if (customFn) {
        return customFn(image, cfg);
    }
    return recognizeWithCustomVlm(image, cfg, nullptr);
}

std::vector<OcrResult> OcrEngine::extractWithWindowsOcr(const cv::Mat& image) {
    if (isCurrentThreadSta()) {
        return runInMtaSafe([this, &image]() -> std::vector<OcrResult> {
            return extractWithWindowsOcr(image);
        });
    }

    std::vector<OcrResult> results;
    try {
        ensureApartment();
        wmo::OcrEngine engine = createEngine();
        if (!engine) {
            LOG_ERROR("OCR 不可用: 无语言包");
            return results;
        }

        const int maxDim = (std::max)(256, static_cast<int>(wmo::OcrEngine::MaxImageDimension()));
        const bool darkBg = isDarkBackgroundImage(image);

        std::vector<OcrWordToken> chosenTokens;
        float chosenScale = 1.0f;
        int chosenPad = 0;

        if (darkBg) {
            // 深底浅字 / 黑底代码截图：同时执行 CLAHE+反相增强路与原图路择优融合
            bool inverted = false;
            cv::Mat enhanced = enhanceImageForRecognition(image, &inverted);

            std::vector<OcrWordToken> enhTokens;
            float enhScale = 1.0f;
            int enhPad = 0;
            runWinOcrOnPreparedMat(engine, enhanced, maxDim, enhTokens, enhScale, enhPad);

            std::vector<OcrWordToken> rawTokens;
            float rawScale = 1.0f;
            int rawPad = 0;
            if (!runWinOcrOnPreparedMat(engine, image, maxDim, rawTokens, rawScale, rawPad)) {
                LOG_ERROR("OCR: 不支持的图像通道数: {}", image.channels());
                return results;
            }

            if (scoreRecognizedTokensQuality(enhTokens) >= scoreRecognizedTokensQuality(rawTokens)) {
                chosenTokens = std::move(enhTokens);
                chosenScale = enhScale;
                chosenPad = enhPad;
            } else {
                chosenTokens = std::move(rawTokens);
                chosenScale = rawScale;
                chosenPad = rawPad;
            }
        } else {
            if (!runWinOcrOnPreparedMat(engine, image, maxDim, chosenTokens, chosenScale, chosenPad)) {
                LOG_ERROR("OCR: 不支持的图像通道数: {}", image.channels());
                return results;
            }
            // 若亮底原图未检出文字但存在低对比度毛玻璃特征，自动补跑一次 CLAHE 增强兜底
            if (chosenTokens.empty()) {
                const auto lum = computeLuminancePercentiles(image);
                if ((lum.p90 - lum.p10) < 95) {
                    cv::Mat enhanced = enhanceImageForRecognition(image);
                    std::vector<OcrWordToken> enhTokens;
                    float enhScale = 1.0f;
                    int enhPad = 0;
                    if (runWinOcrOnPreparedMat(engine, enhanced, maxDim, enhTokens, enhScale, enhPad) &&
                        !enhTokens.empty()) {
                        chosenTokens = std::move(enhTokens);
                        chosenScale = enhScale;
                        chosenPad = enhPad;
                    }
                }
            }
        }

        if (chosenTokens.empty()) {
            LOG_INFO("OCR 完成, 识别行数: {}", results.size());
            return results;
        }

        results = assembleLinesWithXYCut(
            std::move(chosenTokens), chosenScale, chosenPad, image.cols, image.rows, image);

        LOG_INFO("OCR 完成, 识别行数: {}", results.size());
    } catch (winrt::hresult_error const& e) {
        LOG_ERROR("OCR WinRT 错误: 0x{:08X} {}",
                  static_cast<uint32_t>(e.code()),
                  tools3000::core::WinUtils::wstringToUtf8(e.message().c_str()));
    } catch (const std::exception& e) {
        LOG_ERROR("OCR 异常: {}", e.what());
    }
    return results;
}

std::vector<OcrResult> OcrEngine::extractText(const cv::Mat& image, const std::string& scriptModeOverride) {
    tools3000::core::TraceId::Scope scope;
    if (image.empty()) {
        LOG_WARN("OCR 输入图像为空");
        return {};
    }
    tools3000::core::StatsManager::instance().recordFeatureUsage("use_ocr");

    const auto customVlm = loadCustomVlmConfig(true);
    std::string enginePref = "auto";
    try {
        enginePref = toLowerAsciiCopy(
            tools3000::core::ConfigManager::instance().get<std::string>("/ocr/engine", "auto"));
    } catch (...) {
        enginePref = "auto";
    }

    const bool deepInstalled = DeepOcrEngine::instance().isModelInstalled();
    const bool allowDeepOcr = (enginePref == "auto" || enginePref == "ppocr" || enginePref == "ppocr_v4" || enginePref == "deep");
    std::string langPref = "auto";
    try {
        langPref = tools3000::core::ConfigManager::instance().get<std::string>("/ocr/language", "auto");
    } catch (...) {
    }
    const std::string tierTag = deepInstalled ? DeepOcrEngine::instance().effectiveModelTier() : "none";
    const std::string scriptTag = deepInstalled
        ? ((scriptModeOverride.empty() ? DeepOcrEngine::instance().configuredScriptMode() : scriptModeOverride) + "@" +
           DeepOcrEngine::instance().installedScriptPacksSignature())
        : "none";
    const std::string vlmTag = customVlm.enabled
        ? ("vlm:" + customVlm.baseUrl + ":" + customVlm.model + ":" + (customVlm.fallbackLocal ? "fb1:" : "fb0:"))
        : "";
    const std::string routeTag = vlmTag + ((allowDeepOcr && deepInstalled) ? ("deep:" + tierTag + ":" + scriptTag + ":") : "win:") + enginePref + ":" + langPref;
    const uint64_t cacheKey = computeImageOcrCacheKey(image, routeTag);

    const auto tStart = std::chrono::steady_clock::now();
    OcrPageExtraction cached{};
    if (lookupRecentOcrCache(cacheKey, image.cols, image.rows, /*requireQr=*/false, cached)) {
        recordLastProvenance(cached.engineSources, cached.elapsedMs);
        return cached.lines;
    }

    bool customVlmFailedFallback = false;
    if (customVlm.enabled) {
        std::string configErr;
        if (!isCustomVlmConfigReady(customVlm, &configErr)) {
            LOG_WARN("OcrEngine: 自定义多模态 OCR 配置不完整 (reason={}, fallbackLocal={})",
                     configErr,
                     customVlm.fallbackLocal);
            if (!customVlm.fallbackLocal) {
                recordLastProvenance({}, 0);
                return {};
            }
            customVlmFailedFallback = true;
        } else {
            const auto vlmRes = invokeCustomVlm(image, customVlm);
            if (vlmRes.success) {
                auto vlmLines = buildOcrResultsFromVlmRegions(vlmRes, image.cols, image.rows);
                const long long wallMs = std::chrono::duration_cast<std::chrono::milliseconds>(
                    std::chrono::steady_clock::now() - tStart).count();
                OcrPageExtraction entry{};
                entry.lines = vlmLines;
                entry.activeEngine = "custom_vlm";
                entry.usedCustomVlm = true;
                entry.customVlmAttempted = true;
                entry.customVlmHasBboxes = vlmRes.hasBboxes;
                entry.engineSources = {OcrEngineSource{
                    "custom_vlm:" + (vlmRes.modelUsed.empty() ? customVlm.model : vlmRes.modelUsed),
                    "remote_vlm", 0u, false}};
                entry.elapsedMs = (vlmRes.elapsedMs > 0) ? static_cast<long long>(vlmRes.elapsedMs) : wallMs;
                recordLastProvenance(entry.engineSources, entry.elapsedMs);
                storeRecentOcrCache(cacheKey, image.cols, image.rows, /*hasQrChecked=*/false, entry);
                return vlmLines;
            }
            const std::string errSummary = vlmRes.errorDetail.empty()
                ? vlmRes.errorCode
                : (vlmRes.errorCode + ": " + vlmRes.errorDetail);
            LOG_WARN("OcrEngine: 自定义多模态 OCR 识别失败 (model={}, error={}, fallbackLocal={})",
                     customVlm.model,
                     errSummary,
                     customVlm.fallbackLocal);
            if (!customVlm.fallbackLocal) {
                recordLastProvenance({}, std::chrono::duration_cast<std::chrono::milliseconds>(
                    std::chrono::steady_clock::now() - tStart).count());
                return {};
            }
            customVlmFailedFallback = true;
        }
    }

    if (allowDeepOcr && deepInstalled) {
        std::vector<OcrResult> deepResults;
        bool deepFailed = false;
        try {
            deepResults = DeepOcrEngine::instance().extractText(image, scriptModeOverride);
            deepFailed = DeepOcrEngine::instance().lastExtractFailed();
        } catch (const winrt::hresult_error& e) {
            LOG_ERROR("OcrEngine: DeepOcr WinRT exception (hr=0x{:08X}), falling back to Windows OCR",
                      static_cast<uint32_t>(e.code().value));
            deepResults.clear();
            deepFailed = true;
        } catch (const std::exception& e) {
            LOG_ERROR("OcrEngine: DeepOcr std exception ({}), falling back to Windows OCR", e.what());
            deepResults.clear();
            deepFailed = true;
        } catch (...) {
            LOG_ERROR("OcrEngine: DeepOcr unknown exception, falling back to Windows OCR");
            deepResults.clear();
            deepFailed = true;
        }
        const std::string activeBackend = DeepOcrEngine::instance().lastActiveBackendName();
        if (!deepFailed) {
            persistLastOcrBackendBucket(activeBackend);
        }
        if (deepFailed) {
            LOG_WARN("OcrEngine: DeepOcr engine failed during load/inference (enginePref={}, gen={}, backend={}, img={}x{}), falling back to Windows OCR",
                     enginePref, DeepOcrEngine::instance().installedEngineGeneration(), activeBackend, image.cols, image.rows);
        } else if (deepResults.empty()) {
            LOG_INFO("OcrEngine: DeepOcr returned 0 lines (enginePref={}, gen={}, backend={}, img={}x{}), probing Windows OCR fallback",
                     enginePref, DeepOcrEngine::instance().installedEngineGeneration(), activeBackend, image.cols, image.rows);
        }
        if (!deepResults.empty() || (enginePref == "ppocr_v4" && !deepFailed)) {
            const auto runStats = DeepOcrEngine::instance().lastRunStats();
            const long long wallMs = std::chrono::duration_cast<std::chrono::milliseconds>(
                std::chrono::steady_clock::now() - tStart).count();
            OcrPageExtraction entry;
            entry.lines = deepResults;
            entry.activeEngine = "ppocr_v4";
            entry.engineSources = buildDeepOcrEngineSources(runStats);
            entry.elapsedMs = (runStats.totalMs > 0) ? runStats.totalMs : wallMs;
            recordLastProvenance(entry.engineSources, entry.elapsedMs);
            if (!customVlmFailedFallback) {
                storeRecentOcrCache(cacheKey, image.cols, image.rows, /*hasQrChecked=*/false, entry);
            }
            return deepResults;
        }
    } else if (allowDeepOcr && !deepInstalled) {
        LOG_INFO("OcrEngine: DeepOcr model not installed (enginePref={}, dir='{}'), routing to Windows OCR",
                 enginePref,
                 tools3000::core::WinUtils::pathToUtf8(DeepOcrEngine::instance().resolveModelDirectory()));
    }

    auto winResults = extractWithWindowsOcr(image);
    {
        const long long wallMs = std::chrono::duration_cast<std::chrono::milliseconds>(
            std::chrono::steady_clock::now() - tStart).count();
        OcrPageExtraction entry;
        entry.lines = winResults;
        entry.activeEngine = "windows";
        entry.engineSources = {OcrEngineSource{"windows_ocr", "system", 0u, false}};
        entry.elapsedMs = wallMs;
        recordLastProvenance(entry.engineSources, entry.elapsedMs);
        if (!customVlmFailedFallback) {
            storeRecentOcrCache(cacheKey, image.cols, image.rows, /*hasQrChecked=*/false, entry);
        }
    }
    return winResults;
}

OcrPageExtraction OcrEngine::extractPage(const cv::Mat& image, const std::string& scriptModeOverride) {
    const auto tStart = std::chrono::steady_clock::now();
    OcrPageExtraction page{};
    if (image.empty()) {
        return page;
    }
    tools3000::core::StatsManager::instance().recordFeatureUsage("use_ocr");

    const auto customVlm = loadCustomVlmConfig(true);
    std::string enginePref = "auto";
    try {
        enginePref = toLowerAsciiCopy(
            tools3000::core::ConfigManager::instance().get<std::string>("/ocr/engine", "auto"));
    } catch (...) {
        enginePref = "auto";
    }

    const bool deepInstalled = DeepOcrEngine::instance().isModelInstalled();
    const bool preferDeep = (enginePref == "auto" || enginePref == "ppocr" || enginePref == "ppocr_v4" || enginePref == "deep") &&
                            deepInstalled;
    std::string langPref = "auto";
    try {
        langPref = tools3000::core::ConfigManager::instance().get<std::string>("/ocr/language", "auto");
    } catch (...) {
    }
    const std::string tierTag = preferDeep ? DeepOcrEngine::instance().effectiveModelTier() : "none";
    const std::string scriptTag = preferDeep
        ? ((scriptModeOverride.empty() ? DeepOcrEngine::instance().configuredScriptMode() : scriptModeOverride) + "@" +
           DeepOcrEngine::instance().installedScriptPacksSignature())
        : "none";
    const std::string vlmTag = customVlm.enabled
        ? ("vlm:" + customVlm.baseUrl + ":" + customVlm.model + ":" + (customVlm.fallbackLocal ? "fb1:" : "fb0:"))
        : "";
    const std::string routeTag = vlmTag + (preferDeep ? ("deep:" + tierTag + ":" + scriptTag + ":") : "win:") + enginePref + ":" + langPref;
    const uint64_t cacheKey = computeImageOcrCacheKey(image, routeTag);

    if (lookupRecentOcrCache(cacheKey, image.cols, image.rows, /*requireQr=*/true, page)) {
        recordLastProvenance(page.engineSources, page.elapsedMs);
        return page;
    }

    // 若文字行已在缓存中命中（如刚执行过 extractText），仅补齐极速 QR 扫描即可 0ms 复用文字结果
    OcrPageExtraction textOnlyCached{};
    if (lookupRecentOcrCache(cacheKey, image.cols, image.rows, /*requireQr=*/false, textOnlyCached)) {
        textOnlyCached.qrCodes = detectQrCodes(image);
        recordLastProvenance(textOnlyCached.engineSources, textOnlyCached.elapsedMs);
        storeRecentOcrCache(cacheKey, image.cols, image.rows, /*hasQrChecked=*/true, textOnlyCached);
        return textOnlyCached;
    }

    auto qrFuture = std::async(std::launch::async, [&image]() {
        try {
            return detectQrCodes(image);
        } catch (...) {
            return std::vector<OcrQrResult>{};
        }
    });

    auto consumeQrSafe = [&qrFuture]() -> std::vector<OcrQrResult> {
        try {
            return qrFuture.get();
        } catch (...) {
            return {};
        }
    };

    if (customVlm.enabled) {
        page.customVlmAttempted = true;
        std::string configErr;
        if (!isCustomVlmConfigReady(customVlm, &configErr)) {
            page.fallbackReason = configErr;
            LOG_WARN("OcrEngine: 自定义多模态 OCR 配置不完整 (reason={}, fallbackLocal={})",
                     configErr,
                     customVlm.fallbackLocal);
            if (!customVlm.fallbackLocal) {
                page.qrCodes = consumeQrSafe();
                page.activeEngine = "custom_vlm";
                page.elapsedMs = std::chrono::duration_cast<std::chrono::milliseconds>(
                    std::chrono::steady_clock::now() - tStart).count();
                recordLastProvenance({}, page.elapsedMs);
                return page;
            }
        } else {
            const auto vlmRes = invokeCustomVlm(image, customVlm);
            if (vlmRes.success) {
                page.lines = buildOcrResultsFromVlmRegions(vlmRes, image.cols, image.rows);
                page.qrCodes = consumeQrSafe();
                page.activeEngine = "custom_vlm";
                page.usedCustomVlm = true;
                page.customVlmHasBboxes = vlmRes.hasBboxes;
                page.engineSources = {OcrEngineSource{
                    "custom_vlm:" + (vlmRes.modelUsed.empty() ? customVlm.model : vlmRes.modelUsed),
                    "remote_vlm", 0u, false}};
                const long long wallMs = std::chrono::duration_cast<std::chrono::milliseconds>(
                    std::chrono::steady_clock::now() - tStart).count();
                page.elapsedMs = (vlmRes.elapsedMs > 0) ? static_cast<long long>(vlmRes.elapsedMs) : wallMs;
                recordLastProvenance(page.engineSources, page.elapsedMs);
                storeRecentOcrCache(cacheKey, image.cols, image.rows, /*hasQrChecked=*/true, page);
                return page;
            }
            page.fallbackReason = vlmRes.errorDetail.empty()
                ? vlmRes.errorCode
                : (vlmRes.errorCode + ": " + vlmRes.errorDetail);
            LOG_WARN("OcrEngine: 自定义多模态 OCR 识别失败 (model={}, error={}, fallbackLocal={})",
                     customVlm.model,
                     page.fallbackReason,
                     customVlm.fallbackLocal);
            if (!customVlm.fallbackLocal) {
                page.qrCodes = consumeQrSafe();
                page.activeEngine = "custom_vlm";
                page.elapsedMs = std::chrono::duration_cast<std::chrono::milliseconds>(
                    std::chrono::steady_clock::now() - tStart).count();
                recordLastProvenance({}, page.elapsedMs);
                return page;
            }
        }
    }

    if (preferDeep) {
        bool deepFailed = false;
        try {
            page.lines = DeepOcrEngine::instance().extractText(image, scriptModeOverride);
            deepFailed = DeepOcrEngine::instance().lastExtractFailed();
        } catch (const winrt::hresult_error& e) {
            LOG_ERROR("OcrEngine: DeepOcr page WinRT exception (hr=0x{:08X}), falling back to Windows OCR",
                      static_cast<uint32_t>(e.code().value));
            page.lines.clear();
            deepFailed = true;
        } catch (const std::exception& e) {
            LOG_ERROR("OcrEngine: DeepOcr page std exception ({}), falling back to Windows OCR", e.what());
            page.lines.clear();
            deepFailed = true;
        } catch (...) {
            LOG_ERROR("OcrEngine: DeepOcr page unknown exception, falling back to Windows OCR");
            page.lines.clear();
            deepFailed = true;
        }
        const std::string activeBackend = DeepOcrEngine::instance().lastActiveBackendName();
        if (!deepFailed) {
            persistLastOcrBackendBucket(activeBackend);
        }
        if (deepFailed) {
            LOG_WARN("OcrEngine: DeepOcr page engine failed during load/inference (enginePref={}, gen={}, backend={}, img={}x{}), falling back to Windows OCR",
                     enginePref, DeepOcrEngine::instance().installedEngineGeneration(), activeBackend, image.cols, image.rows);
        } else if (page.lines.empty()) {
            LOG_INFO("OcrEngine: DeepOcr page returned 0 lines (enginePref={}, gen={}, backend={}, img={}x{}), probing Windows OCR fallback",
                     enginePref, DeepOcrEngine::instance().installedEngineGeneration(), activeBackend, image.cols, image.rows);
        }
        if (!page.lines.empty() || (enginePref == "ppocr_v4" && !deepFailed)) {
            const auto runStats = DeepOcrEngine::instance().lastRunStats();
            const long long wallMs = std::chrono::duration_cast<std::chrono::milliseconds>(
                std::chrono::steady_clock::now() - tStart).count();
            page.qrCodes = consumeQrSafe();
            page.activeEngine = "ppocr_v4";
            page.engineSources = buildDeepOcrEngineSources(runStats);
            page.elapsedMs = (runStats.totalMs > 0) ? runStats.totalMs : wallMs;
            recordLastProvenance(page.engineSources, page.elapsedMs);
            if (!page.customVlmAttempted) {
                storeRecentOcrCache(cacheKey, image.cols, image.rows, /*hasQrChecked=*/true, page);
            }
            return page;
        }
    } else if ((enginePref == "auto" || enginePref == "ppocr" || enginePref == "ppocr_v4" || enginePref == "deep") && !deepInstalled) {
        LOG_INFO("OcrEngine: DeepOcr page model not installed (enginePref={}, dir='{}'), routing to Windows OCR",
                 enginePref,
                 tools3000::core::WinUtils::pathToUtf8(DeepOcrEngine::instance().resolveModelDirectory()));
    }

    page.lines = extractWithWindowsOcr(image);
    page.qrCodes = consumeQrSafe();
    page.activeEngine = "windows";
    page.engineSources = {OcrEngineSource{"windows_ocr", "system", 0u, false}};
    page.elapsedMs = std::chrono::duration_cast<std::chrono::milliseconds>(
        std::chrono::steady_clock::now() - tStart).count();
    recordLastProvenance(page.engineSources, page.elapsedMs);
    if (!page.customVlmAttempted) {
        storeRecentOcrCache(cacheKey, image.cols, image.rows, /*hasQrChecked=*/true, page);
    }
    return page;
}

std::string OcrEngine::recognizeToText(const cv::Mat& image) {
    const auto lines = extractText(image);
    std::string text;
    const OcrResult* prevLine = nullptr;
    for (auto const& r : lines) {
        if (r.text.empty()) continue;
        if (!text.empty() && prevLine != nullptr) {
            if (!shouldSeamlessJoinSoftWrappedJsonLine(text, r.text, &prevLine->box, &r.box)) {
                text += '\n';
            }
        }
        text += r.text;
        prevLine = &r;
    }
    return text;
}

OcrPageExtraction OcrEngine::recognizeImageFilePage(const std::string& utf8Path) {
    constexpr std::uintmax_t kMaxOcrImageFileBytes = 64ULL * 1024ULL * 1024ULL;
    cv::Mat img;
    try {
        const std::wstring wpath = tools3000::core::WinUtils::utf8ToWstring(utf8Path);
        std::error_code ec;
        const std::filesystem::path fsPath(wpath);
        if (!std::filesystem::is_regular_file(fsPath, ec) || ec) {
            LOG_WARN("OCR: 无法加载图片 {}", utf8Path);
            return {};
        }
        const std::uintmax_t fileBytes = std::filesystem::file_size(fsPath, ec);
        if (ec || fileBytes == 0 || fileBytes > kMaxOcrImageFileBytes) {
            LOG_WARN("OCR image file skipped due to invalid or oversized file size: bytes={}",
                     ec ? 0ULL : static_cast<unsigned long long>(fileBytes));
            return {};
        }
        std::ifstream f(fsPath, std::ios::binary);
        if (f) {
            std::vector<uint8_t> buf(static_cast<size_t>(fileBytes));
            f.read(reinterpret_cast<char*>(buf.data()), static_cast<std::streamsize>(buf.size()));
            if (static_cast<size_t>(f.gcount()) == buf.size() && !buf.empty()) {
                img = cv::imdecode(buf, cv::IMREAD_COLOR);
            }
        }
    } catch (const std::exception& e) {
        LOG_ERROR("OCR 读取图片失败: {} ({})", utf8Path, e.what());
    }
    if (img.empty()) {
        LOG_WARN("OCR: 无法加载图片 {}", utf8Path);
        return {};
    }
    return extractPage(img);
}

std::string OcrEngine::recognizeImageFile(const std::string& utf8Path) {
    const OcrPageExtraction page = recognizeImageFilePage(utf8Path);
    std::string text;
    const OcrResult* prevLine = nullptr;
    for (const auto& r : page.lines) {
        if (r.text.empty()) continue;
        if (!text.empty() && prevLine != nullptr) {
            if (!shouldSeamlessJoinSoftWrappedJsonLine(text, r.text, &prevLine->box, &r.box)) {
                text += '\n';
            }
        }
        text += r.text;
        prevLine = &r;
    }
    return text;
}

std::vector<OcrResult> OcrEngine::assembleRecognizedBlocksWithLayout(
    std::vector<OcrResult> rawBlocks,
    const cv::Mat& sourceImage) {
    if (rawBlocks.empty()) return {};

    std::vector<AtomicLayoutBlock> atomicBlocks;
    atomicBlocks.reserve(rawBlocks.size() * 2);

    auto pushAtomicSegment = [&](const std::string& segUtf8,
                                 const std::vector<cv::Rect>& segCharBoxes,
                                 const cv::Rect& fallbackBox,
                                 float conf) {
        if (segUtf8.empty()) return;
        std::wstring w = tools3000::core::WinUtils::utf8ToWstring(segUtf8);
        if (w.empty()) return;

        cv::Rect tightBox = fallbackBox;
        if (!segCharBoxes.empty()) {
            int x1 = INT_MAX, y1 = INT_MAX, x2 = INT_MIN, y2 = INT_MIN;
            for (const auto& cb : segCharBoxes) {
                x1 = (std::min)(x1, cb.x);
                y1 = (std::min)(y1, cb.y);
                x2 = (std::max)(x2, cb.x + (std::max)(1, cb.width));
                y2 = (std::max)(y2, cb.y + (std::max)(1, cb.height));
            }
            if (x1 <= x2 && y1 <= y2) {
                tightBox = cv::Rect(x1, y1, (std::max)(1, x2 - x1), (std::max)(1, y2 - y1));
            }
        }
        if (tightBox.width <= 0) tightBox.width = 1;
        if (tightBox.height <= 0) tightBox.height = 16;

        AtomicLayoutBlock ab;
        ab.wtext = std::move(w);
        ab.utf8 = segUtf8;
        ab.confidence = conf;
        ab.box = tightBox;
        const size_t expectedCps = countUtf8Codepoints(segUtf8);
        ab.charBoxes = (segCharBoxes.size() == expectedCps)
            ? segCharBoxes
            : buildProportionalCharBoxes(segUtf8, tightBox);
        atomicBlocks.push_back(std::move(ab));
    };

    for (auto& blk : rawBlocks) {
        if (blk.text.empty()) continue;
        const auto cps = splitUtf8Codepoints(blk.text);
        if (cps.empty()) continue;

        if (blk.charBoxes.size() == cps.size()) {
            const int blkH = (std::max)(10, blk.box.height);
            const int splitGapPx = (std::max)(26, static_cast<int>(std::round(blkH * 2.15f)));
            std::string curText;
            std::vector<cv::Rect> curBoxes;
            int lastNonSpaceRight = -1;

            auto flushCur = [&]() {
                // 去除段首尾纯空格
                while (!curBoxes.empty() && !curText.empty() && curText.front() == ' ') {
                    curText.erase(curText.begin());
                    curBoxes.erase(curBoxes.begin());
                }
                while (!curBoxes.empty() && !curText.empty() && curText.back() == ' ') {
                    curText.pop_back();
                    curBoxes.pop_back();
                }
                if (!curText.empty()) {
                    pushAtomicSegment(curText, curBoxes, blk.box, blk.confidence);
                }
                curText.clear();
                curBoxes.clear();
                lastNonSpaceRight = -1;
            };

            for (size_t i = 0; i < cps.size(); ++i) {
                if (cps[i] == "\t") {
                    flushCur();
                    continue;
                }
                const cv::Rect& cb = blk.charBoxes[i];
                if (cps[i] != " ") {
                    if (lastNonSpaceRight >= 0 && (cb.x - lastNonSpaceRight) > splitGapPx) {
                        flushCur();
                    }
                    lastNonSpaceRight = cb.x + (std::max)(1, cb.width);
                }
                curText += cps[i];
                curBoxes.push_back(cb);
            }
            flushCur();
        } else {
            pushAtomicSegment(blk.text, {}, blk.box, blk.confidence);
        }
    }

    if (atomicBlocks.empty()) return {};

    const float medH = computeMedianBlockHeight(atomicBlocks);
    const std::vector<float> dividerXs = detectVerticalUiDividers(sourceImage, atomicBlocks);

    std::vector<OcrResult> results;
    results.reserve(atomicBlocks.size());
    int nextRegionId = 0;
    int nextAlignedRowId = 0;
    recursiveLayoutXYCut(
        std::move(atomicBlocks), medH, dividerXs, 0, /*mergeWordTokens=*/false, nextRegionId, nextAlignedRowId, results);
    return results;
}

std::vector<OcrResult> OcrEngine::splitIntoAtomicBlocks(const std::vector<OcrResult>& lines) {
    std::vector<OcrResult> out;
    out.reserve(lines.size() * 2);

    for (const auto& ln : lines) {
        if (ln.text.empty()) continue;
        if (ln.text.find('\t') == std::string::npos) {
            OcrResult copy = ln;
            const size_t cpCount = countUtf8Codepoints(copy.text);
            if (copy.charBoxes.size() != cpCount) {
                copy.charBoxes = buildProportionalCharBoxes(copy.text, copy.box);
            }
            out.push_back(std::move(copy));
            continue;
        }

        const auto cps = splitUtf8Codepoints(ln.text);
        std::vector<cv::Rect> cboxes = (ln.charBoxes.size() == cps.size())
            ? ln.charBoxes
            : buildProportionalCharBoxes(ln.text, ln.box);

        std::string segText;
        std::vector<cv::Rect> segBoxes;
        auto flushSeg = [&]() {
            while (!segBoxes.empty() && !segText.empty() && segText.front() == ' ') {
                segText.erase(segText.begin());
                segBoxes.erase(segBoxes.begin());
            }
            while (!segBoxes.empty() && !segText.empty() && segText.back() == ' ') {
                segText.pop_back();
                segBoxes.pop_back();
            }
            if (!segText.empty() && !segBoxes.empty()) {
                int x1 = INT_MAX, y1 = INT_MAX, x2 = INT_MIN, y2 = INT_MIN;
                for (const auto& b : segBoxes) {
                    x1 = (std::min)(x1, b.x);
                    y1 = (std::min)(y1, b.y);
                    x2 = (std::max)(x2, b.x + (std::max)(1, b.width));
                    y2 = (std::max)(y2, b.y + (std::max)(1, b.height));
                }
                OcrResult item;
                item.text = std::move(segText);
                item.confidence = ln.confidence;
                item.box = cv::Rect(x1, y1, (std::max)(1, x2 - x1), (std::max)(1, y2 - y1));
                item.charBoxes = std::move(segBoxes);
                item.layoutRegionId = ln.layoutRegionId;
                item.alignedRowId = ln.alignedRowId;
                out.push_back(std::move(item));
            }
            segText.clear();
            segBoxes.clear();
        };

        for (size_t i = 0; i < cps.size(); ++i) {
            if (cps[i] == "\t") {
                flushSeg();
            } else {
                segText += cps[i];
                segBoxes.push_back(cboxes[i]);
            }
        }
        flushSeg();
    }
    return out;
}

std::vector<OcrResult> OcrEngine::assembleLinesWithXYCut(
    std::vector<OcrWordToken> tokens,
    float scaleFactor,
    int borderPad,
    int maxImageWidth,
    int maxImageHeight,
    const cv::Mat& sourceImage) {
    tokens.erase(
        std::remove_if(tokens.begin(), tokens.end(), [](const OcrWordToken& t) {
            return t.text.empty() || t.w < 0.0f || t.h < 0.0f;
        }),
        tokens.end());
    if (tokens.empty()) return {};

    const float safeScale = (scaleFactor > 0.0001f) ? scaleFactor : 1.0f;
    std::vector<AtomicLayoutBlock> wordBlocks;
    wordBlocks.reserve(tokens.size());
    for (const auto& tok : tokens) {
        std::string utf8 = tools3000::core::WinUtils::wstringToUtf8(tok.text);
        if (utf8.empty()) continue;
        const cv::Rect origRect = mapTokenBoxToOrigRect(
            tok.x, tok.y, tok.right(), tok.bottom(),
            safeScale, borderPad, maxImageWidth, maxImageHeight);
        AtomicLayoutBlock ab;
        ab.wtext = tok.text;
        ab.utf8 = std::move(utf8);
        ab.confidence = 1.0f;
        ab.box = origRect;
        ab.charBoxes = buildProportionalCharBoxes(ab.utf8, origRect);
        wordBlocks.push_back(std::move(ab));
    }
    if (wordBlocks.empty()) return {};

    const float medH = computeMedianBlockHeight(wordBlocks);
    const std::vector<float> dividerXs = detectVerticalUiDividers(sourceImage, wordBlocks);
    std::vector<OcrResult> results;
    results.reserve(wordBlocks.size());
    int nextRegionId = 0;
    int nextAlignedRowId = 0;
    recursiveLayoutXYCut(
        std::move(wordBlocks), medH, dividerXs, 0, /*mergeWordTokens=*/true, nextRegionId, nextAlignedRowId, results);
    return results;
}

bool OcrEngine::shouldSeamlessJoinSoftWrappedJsonLine(
    std::string_view accumulatedText,
    std::string_view nextLineText,
    const cv::Rect* prevBox,
    const cv::Rect* nextBox) noexcept {
    if (accumulatedText.empty() || nextLineText.empty()) {
        return false;
    }

    // 1. 物理同栏邻接校验（避免把左栏底行与右栏顶行或跨越大幅留白的无关文本误粘）
    if (prevBox != nullptr && nextBox != nullptr &&
        prevBox->width > 0 && prevBox->height > 0 &&
        nextBox->width > 0 && nextBox->height > 0) {
        const int maxH = (std::max)(prevBox->height, nextBox->height);
        if (nextBox->y < prevBox->y - maxH / 2) {
            return false;
        }
        const int verticalGap = nextBox->y - (prevBox->y + prevBox->height);
        const int maxGap = (std::max)(22, static_cast<int>(std::lround(static_cast<float>(maxH) * 2.4f)));
        if (verticalGap > maxGap) {
            return false;
        }
        const int hOverlap = (std::min)(prevBox->x + prevBox->width, nextBox->x + nextBox->width) -
                             (std::max)(prevBox->x, nextBox->x);
        if (hOverlap <= 0) {
            return false;
        }
    }

    auto isJsonKeyStart = [](std::string_view s, size_t start) noexcept -> bool {
        if (start >= s.size() || s[start] != '"') return false;
        size_t j = start + 1;
        size_t keyLen = 0;
        while (j < s.size() && s[j] != '"' && s[j] != '\r' && s[j] != '\n') {
            const unsigned char ch = static_cast<unsigned char>(s[j]);
            if (ch < 0x20) return false;
            ++j;
            ++keyLen;
            if (keyLen > 96) return false;
        }
        if (keyLen == 0 || j >= s.size() || s[j] != '"') return false;
        size_t k = j + 1;
        while (k < s.size() && (s[k] == ' ' || s[k] == '\t')) ++k;
        return (k < s.size() && s[k] == ':');
    };

    // 2. 精确双引号状态机（跳过 \" / \\ 转义），仅当处于未闭合 JSON 字符串且具备 JSON 语法上下文时触发
    bool inString = false;
    bool escaped = false;
    bool hasJsonContext = false;
    bool lastOpenAfterJsonPunct = false;
    char lastNonSpaceOutside = '\0';

    for (size_t i = 0; i < accumulatedText.size(); ++i) {
        const char ch = accumulatedText[i];
        if (inString) {
            if (escaped) {
                escaped = false;
                continue;
            }
            if (ch == '\\') {
                escaped = true;
                continue;
            }
            if (ch == '"') {
                inString = false;
                lastNonSpaceOutside = '"';
            }
            continue;
        }

        if (ch == '"') {
            if (!hasJsonContext && isJsonKeyStart(accumulatedText, i)) {
                hasJsonContext = true;
            }
            lastOpenAfterJsonPunct = (lastNonSpaceOutside == ':' ||
                                      lastNonSpaceOutside == ',' ||
                                      lastNonSpaceOutside == '[' ||
                                      lastNonSpaceOutside == '{');
            inString = true;
            escaped = false;
            continue;
        }

        if (ch == ':' && lastNonSpaceOutside == '"') {
            hasJsonContext = true;
        }
        if (ch != ' ' && ch != '\t' && ch != '\r' && ch != '\n') {
            lastNonSpaceOutside = ch;
        }
    }

    if (inString && (hasJsonContext || lastOpenAfterJsonPunct)) {
        // 3. 防呆护栏：若前一行实际因 OCR 漏掉闭合引号，而 nextLineText 已直接以新的 JSON 键 `"Key":` 开头，严禁误合并
        size_t nextStart = 0;
        while (nextStart < nextLineText.size() &&
               (nextLineText[nextStart] == ' ' || nextLineText[nextStart] == '\t')) {
            ++nextStart;
        }
        if (nextStart < nextLineText.size() && !isJsonKeyStart(nextLineText, nextStart)) {
            return true;
        }
        return false;
    }

    // 4. 通用软折行续接扩展：长 URL (`https://...`) 与 Windows 本地/UNC 文件路径 (`C:\...` / `\\host\...`) 跨行折断
    {
        // 提取 accumulatedText 最后一行（最近一个换行符之后）
        size_t lastNl = accumulatedText.find_last_of("\r\n");
        std::string_view prevLine = (lastNl == std::string_view::npos)
            ? accumulatedText
            : accumulatedText.substr(lastNl + 1);
        while (!prevLine.empty() && (prevLine.back() == ' ' || prevLine.back() == '\t')) {
            prevLine.remove_suffix(1);
        }
        std::string_view nextTrim = nextLineText;
        while (!nextTrim.empty() && (nextTrim.front() == ' ' || nextTrim.front() == '\t')) {
            nextTrim.remove_prefix(1);
        }
        while (!nextTrim.empty() && (nextTrim.back() == ' ' || nextTrim.back() == '\t')) {
            nextTrim.remove_suffix(1);
        }
        if (prevLine.empty() || nextTrim.empty() || nextTrim.find('\t') != std::string_view::npos) {
            return false;
        }

        // 取 prevLine 末尾最后一个非空 token
        const size_t lastSpace = prevLine.find_last_of(" \t");
        const std::string_view prevTailToken = (lastSpace == std::string_view::npos)
            ? prevLine
            : prevLine.substr(lastSpace + 1);

        auto startsWithCaseInsensitive = [](std::string_view s, std::string_view prefix) noexcept -> bool {
            if (s.size() < prefix.size()) return false;
            for (size_t i = 0; i < prefix.size(); ++i) {
                const unsigned char a = static_cast<unsigned char>(s[i]);
                const unsigned char b = static_cast<unsigned char>(prefix[i]);
                const unsigned char la = (a >= 'A' && a <= 'Z') ? static_cast<unsigned char>(a + 32) : a;
                const unsigned char lb = (b >= 'A' && b <= 'Z') ? static_cast<unsigned char>(b + 32) : b;
                if (la != lb) return false;
            }
            return true;
        };

        auto isUrlChar = [](unsigned char c) noexcept -> bool {
            return (c >= 'A' && c <= 'Z') || (c >= 'a' && c <= 'z') || (c >= '0' && c <= '9') ||
                   c == '/' || c == ':' || c == '.' || c == '-' || c == '_' || c == '?' ||
                   c == '&' || c == '=' || c == '%' || c == '#' || c == '~' || c == '+' ||
                   c == '@' || c == '!' || c == '$' || c == ',' || c == ';' || c == '(' || c == ')';
        };

        // 4a. 长 URL 软折行（如 https://host/a/b/ + c/d?x=1），严禁合并两条独立的 URL
        const bool prevIsUrl =
            startsWithCaseInsensitive(prevTailToken, "https://") ||
            startsWithCaseInsensitive(prevTailToken, "http://");
        const bool nextStartsNewUrl =
            startsWithCaseInsensitive(nextTrim, "https://") ||
            startsWithCaseInsensitive(nextTrim, "http://");
        if (prevIsUrl && !nextStartsNewUrl && nextTrim.find(' ') == std::string_view::npos) {
            bool allUrlChars = true;
            bool nextHasUrlPunct = false;
            for (char ch : nextTrim) {
                const unsigned char uc = static_cast<unsigned char>(ch);
                if (!isUrlChar(uc)) {
                    allUrlChars = false;
                    break;
                }
                if (uc == '/' || uc == '?' || uc == '&' || uc == '=' || uc == '%' || uc == '#' || uc == '.') {
                    nextHasUrlPunct = true;
                }
            }
            const char tailCh = prevTailToken.back();
            const bool prevEndsWithUrlDelim =
                tailCh == '/' || tailCh == '?' || tailCh == '&' || tailCh == '=' ||
                tailCh == '%' || tailCh == '#' || tailCh == '-' || tailCh == '_';
            if (allUrlChars && (prevEndsWithUrlDelim || (prevTailToken.size() >= 28 && nextHasUrlPunct))) {
                return true;
            }
        }

        // 4b. Windows 本地/UNC 文件路径在反斜杠 `\` 后软折行（如 C:\repo\Tools3000\ + build\Tools3000.exe）
        const bool prevIsWinPath =
            (prevTailToken.size() >= 4 &&
             ((prevTailToken[0] >= 'A' && prevTailToken[0] <= 'Z') || (prevTailToken[0] >= 'a' && prevTailToken[0] <= 'z')) &&
             prevTailToken[1] == ':' && prevTailToken[2] == '\\') ||
            (prevTailToken.size() >= 4 && prevTailToken[0] == '\\' && prevTailToken[1] == '\\');
        const bool nextStartsNewWinPath =
            (nextTrim.size() >= 3 &&
             ((nextTrim[0] >= 'A' && nextTrim[0] <= 'Z') || (nextTrim[0] >= 'a' && nextTrim[0] <= 'z')) &&
             nextTrim[1] == ':' && nextTrim[2] == '\\') ||
            (nextTrim.size() >= 2 && nextTrim[0] == '\\' && nextTrim[1] == '\\');
        if (prevIsWinPath && prevTailToken.back() == '\\' && !nextStartsNewWinPath && !nextStartsNewUrl &&
            nextTrim.front() != '\\' && nextTrim.front() != '"') {
            return true;
        }
    }

    return false;
}

std::string OcrEngine::orderTextBlocksWithXYCut(
    const std::vector<OcrResult>& blocks,
    const char* lineEnding) {
    if (blocks.empty()) return {};
    const char* eol = (lineEnding != nullptr) ? lineEnding : "\r\n";

    const auto orderedLines = assembleRecognizedBlocksWithLayout(blocks);
    std::string combined;
    const OcrResult* prevLine = nullptr;
    for (size_t i = 0; i < orderedLines.size(); ++i) {
        if (orderedLines[i].text.empty()) continue;
        if (!combined.empty() && prevLine != nullptr) {
            if (!shouldSeamlessJoinSoftWrappedJsonLine(combined, orderedLines[i].text,
                                                      &prevLine->box, &orderedLines[i].box)) {
                combined += eol;
            }
        }
        combined += orderedLines[i].text;
        prevLine = &orderedLines[i];
    }
    return combined;
}

namespace {

std::wstring_view trimOcrLineSegment(std::wstring_view s) noexcept {
    size_t a = 0;
    while (a < s.size() && (s[a] == L' ' || s[a] == L'\t' || s[a] == L'\r')) ++a;
    size_t b = s.size();
    while (b > a && (s[b - 1] == L' ' || s[b - 1] == L'\t' || s[b - 1] == L'\r')) --b;
    return s.substr(a, b - a);
}

void appendSmartJoinedOcrSegment(std::wstring& out, std::wstring_view cur) {
    const wchar_t prevLast = out.back();
    const wchar_t curFirst = cur.front();
    if (prevLast == L'-' && out.size() >= 2 && isAsciiAlpha(out[out.size() - 2]) &&
        (curFirst >= L'a' && curFirst <= L'z')) {
        out.pop_back();
    } else if (!isCjkOrFullwidth(prevLast) && !isCjkOrFullwidth(curFirst)) {
        out += L' ';
    }
    out.append(cur.data(), cur.size());
}

}  // namespace

std::wstring OcrEngine::smartMergeParagraphs(const std::wstring& rawMultiLineText) {
    if (rawMultiLineText.empty()) return {};

    std::vector<std::wstring> lines;
    size_t pos = 0;
    while (pos <= rawMultiLineText.size()) {
        const size_t nl = rawMultiLineText.find(L'\n', pos);
        std::wstring seg = (nl == std::wstring::npos)
            ? rawMultiLineText.substr(pos)
            : rawMultiLineText.substr(pos, nl - pos);
        if (!seg.empty() && seg.back() == L'\r') seg.pop_back();
        lines.push_back(std::move(seg));
        if (nl == std::wstring::npos) break;
        pos = nl + 1;
    }
    if (lines.size() <= 1) return rawMultiLineText;

    size_t maxLen = 0;
    for (const auto& ln : lines) {
        if (ln.find(L'\t') == std::wstring::npos) maxLen = (std::max)(maxLen, ln.size());
    }

    std::wstring out;
    out.reserve(rawMultiLineText.size());
    bool prevWasEmpty = true;
    bool pendingParagraphBreak = false;
    size_t prevRawLen = 0;
    bool prevHadTab = false;

    for (size_t i = 0; i < lines.size(); ++i) {
        const std::wstring_view cur = trimOcrLineSegment(lines[i]);
        if (cur.empty()) {
            if (!out.empty()) pendingParagraphBreak = true;
            prevWasEmpty = true;
            prevRawLen = 0;
            prevHadTab = false;
            continue;
        }

        const bool curHasTab = (cur.find(L'\t') != std::wstring_view::npos);
        const bool curIsList = looksLikeListOrHeadingLine(cur);
        const size_t leadingSpaces = lines[i].find_first_not_of(L' ');
        const bool hasDeepIndent = (leadingSpaces != std::wstring::npos && leadingSpaces >= 4);

        if (out.empty()) {
            out.append(cur.data(), cur.size());
        } else if (pendingParagraphBreak) {
            out += L"\n\n";
            out.append(cur.data(), cur.size());
            pendingParagraphBreak = false;
        } else if (prevWasEmpty) {
            out.append(cur.data(), cur.size());
        } else {
            const bool prevShortEnded = isSentenceTerminalPunct(out.back()) &&
                                        maxLen >= 16 && prevRawLen * 100 < maxLen * 68;
            const std::string outUtf8 = tools3000::core::WinUtils::wstringToUtf8(out);
            const std::string curUtf8 = tools3000::core::WinUtils::wstringToUtf8(std::wstring(cur));
            if (shouldSeamlessJoinSoftWrappedJsonLine(outUtf8, curUtf8)) {
                out.append(cur.data(), cur.size());
            } else if (prevHadTab || curHasTab || curIsList || hasDeepIndent || prevShortEnded) {
                out += L'\n';
                out.append(cur.data(), cur.size());
            } else {
                appendSmartJoinedOcrSegment(out, cur);
            }
        }

        prevWasEmpty = false;
        prevRawLen = cur.size();
        prevHadTab = curHasTab;
    }
    return out;
}

std::string OcrEngine::smartMergeParagraphsUtf8(const std::string& rawMultiLineUtf8) {
    if (rawMultiLineUtf8.empty()) return {};
    return tools3000::core::WinUtils::wstringToUtf8(
        smartMergeParagraphs(tools3000::core::WinUtils::utf8ToWstring(rawMultiLineUtf8)));
}

bool OcrEngine::isValidLineBreakMode(std::string_view raw) noexcept {
    return raw == kLineBreakModePreserve ||
           raw == kLineBreakModeSmartMerge ||
           raw == kLineBreakModeSingleLine;
}

std::string OcrEngine::normalizeLineBreakMode(std::string_view raw) {
    size_t b = 0;
    while (b < raw.size() && std::isspace(static_cast<unsigned char>(raw[b]))) ++b;
    size_t e = raw.size();
    while (e > b && std::isspace(static_cast<unsigned char>(raw[e - 1]))) --e;
    std::string lower;
    lower.reserve(e - b);
    for (size_t i = b; i < e; ++i) {
        lower.push_back(static_cast<char>(std::tolower(static_cast<unsigned char>(raw[i]))));
    }
    if (lower == kLineBreakModeSmartMerge) return kLineBreakModeSmartMerge;
    if (lower == kLineBreakModeSingleLine) return kLineBreakModeSingleLine;
    return kLineBreakModePreserve;
}

std::string OcrEngine::loadConfiguredLineBreakMode() {
    return normalizeLineBreakMode(tools3000::core::ConfigManager::instance().get<std::string>(
        kLineBreakModeConfigKey, kLineBreakModePreserve));
}

std::wstring OcrEngine::formatTextForLineBreakMode(const std::wstring& rawMultiLineText, std::string_view mode) {
    if (rawMultiLineText.empty()) return {};
    const std::string normalized = normalizeLineBreakMode(mode);
    if (normalized == kLineBreakModePreserve) return rawMultiLineText;
    if (normalized == kLineBreakModeSmartMerge) return smartMergeParagraphs(rawMultiLineText);

    // single_line：将全部换行折成单行并去首尾冗余空白，中/日/韩等 CJK 折行直连，英文/数字补单空格
    std::wstring out;
    out.reserve(rawMultiLineText.size());
    size_t pos = 0;
    while (pos <= rawMultiLineText.size()) {
        const size_t sep = rawMultiLineText.find_first_of(L"\r\n", pos);
        const std::wstring_view cur = trimOcrLineSegment(
            sep == std::wstring::npos
                ? std::wstring_view(rawMultiLineText).substr(pos)
                : std::wstring_view(rawMultiLineText).substr(pos, sep - pos));
        if (!cur.empty()) {
            if (out.empty()) {
                out.append(cur.data(), cur.size());
            } else {
                const std::string outUtf8 = tools3000::core::WinUtils::wstringToUtf8(out);
                const std::string curUtf8 = tools3000::core::WinUtils::wstringToUtf8(std::wstring(cur));
                if (shouldSeamlessJoinSoftWrappedJsonLine(outUtf8, curUtf8)) {
                    out.append(cur.data(), cur.size());
                } else {
                    appendSmartJoinedOcrSegment(out, cur);
                }
            }
        }
        if (sep == std::wstring::npos) break;
        pos = sep + 1;
        if (rawMultiLineText[sep] == L'\r' && pos < rawMultiLineText.size() && rawMultiLineText[pos] == L'\n') {
            ++pos;
        }
    }
    return out;
}

std::string OcrEngine::formatTextForLineBreakModeUtf8(const std::string& rawMultiLineUtf8, std::string_view mode) {
    if (rawMultiLineUtf8.empty()) return {};
    const std::string normalized = normalizeLineBreakMode(mode);
    if (normalized == kLineBreakModePreserve) return rawMultiLineUtf8;
    const std::wstring w = tools3000::core::WinUtils::utf8ToWstring(rawMultiLineUtf8);
    return tools3000::core::WinUtils::wstringToUtf8(formatTextForLineBreakMode(w, normalized));
}

}  // namespace tools3000::ocr

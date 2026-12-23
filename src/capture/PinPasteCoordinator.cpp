// ─────────────────────────────────────────────────────────────────────────────
// PinPasteCoordinator.cpp — 世界级连续历史贴图会话调度中枢与微晶字签渲染实现
//
// 版权声明: Copyright (c) 2026 Yy1 (yuan278501381). All rights reserved.
// ─────────────────────────────────────────────────────────────────────────────

#include "capture/PinPasteCoordinator.h"
#include "capture/PinGifDecoder.h"
#include "capture/PinSpawnCalculator.h"
#include "capture/CaptureHistory.h"
#include "capture/ClipboardUtils.h"
#include "core/logger/Logger.h"
#include "core/utils/DpiUtils.h"
#include "core/utils/DWriteFontUtils.h"
#include "core/utils/WinUtils.h"
#include <d2d1.h>
#include "core/utils/SharedGpuContext.h"
#include <dwrite.h>
#include <shellapi.h>
#include <wrl/client.h>
#include <algorithm>
#include <cerrno>
#include <cmath>
#include <cstdlib>
#include <cstring>
#include <cwctype>
#include <format>
#include <functional>
#include <opencv2/imgproc.hpp>

namespace tools3000::capture {

namespace {

using Microsoft::WRL::ComPtr;

bool isThaiChar(wchar_t ch) noexcept {
    return ch >= 0x0E00 && ch <= 0x0E7F;
}

bool isHangulChar(wchar_t ch) noexcept {
    return (ch >= 0xAC00 && ch <= 0xD7AF) ||
           (ch >= 0x1100 && ch <= 0x11FF) ||
           (ch >= 0x3130 && ch <= 0x318F);
}

bool isJapaneseKanaChar(wchar_t ch) noexcept {
    return (ch >= 0x3040 && ch <= 0x30FF) || (ch >= 0xFF66 && ch <= 0xFF9F);
}

bool isCjkIdeographChar(wchar_t ch) noexcept {
    return (ch >= 0x4E00 && ch <= 0x9FFF) ||
           (ch >= 0x3400 && ch <= 0x4DBF) ||
           (ch >= 0x3000 && ch <= 0x303F) ||
           (ch >= 0xFF00 && ch <= 0xFF65);
}

bool isCyrillicChar(wchar_t ch) noexcept {
    return ch >= 0x0400 && ch <= 0x052F;
}

bool isArabicChar(wchar_t ch) noexcept {
    return (ch >= 0x0600 && ch <= 0x06FF) ||
           (ch >= 0x0750 && ch <= 0x077F) ||
           (ch >= 0x08A0 && ch <= 0x08FF);
}

bool isAsciiTokenChar(wchar_t ch) noexcept {
    if (ch <= 0x20 || ch >= 0x7F) return false;
    return true;
}

const wchar_t* findFirstInstalledFont(IDWriteFactory* dwFactory,
                                      const wchar_t* const* candidates,
                                      size_t count,
                                      const wchar_t* fallback) noexcept {
    if (dwFactory) {
        ComPtr<IDWriteFontCollection> fontCollection;
        if (SUCCEEDED(dwFactory->GetSystemFontCollection(fontCollection.GetAddressOf(), FALSE)) && fontCollection) {
            for (size_t i = 0; i < count; ++i) {
                UINT32 idx = 0;
                BOOL exists = FALSE;
                if (SUCCEEDED(fontCollection->FindFamilyName(candidates[i], &idx, &exists)) && exists) {
                    return candidates[i];
                }
            }
        }
    }
    return fallback;
}

/// 优选高辨识等宽字体（0 带斜杠、O 圆润、1/l/I 物理字形特征鲜明）：
/// Consolas 在 Win10/11 全系原生自带且 0 天生带清晰居中斜杠，排在首位；
/// 配合 OpenType 'zero' + 'tnum' 确保 JetBrains Mono / Cascadia 同样清晰区分 0/O 与 1/l/I。
const wchar_t* resolveHighLegibilityMonoFont(IDWriteFactory* dwFactory) noexcept {
    static constexpr const wchar_t* kHighContrastMono[] = {
        L"Consolas",
        L"JetBrains Mono",
        L"Cascadia Mono",
        L"Cascadia Code"
    };
    return findFirstInstalledFont(dwFactory, kHighContrastMono, std::size(kHighContrastMono), L"Consolas");
}

struct ScriptFontProfile {
    const wchar_t* uiFont = L"Segoe UI";
    const wchar_t* locale = L"en-US";
    bool hasThaiOrComplex = false;
    bool hasNonLatinScript = false;
    bool isRtl = false;
};

ScriptFontProfile resolveContentScriptProfile(IDWriteFactory* dwFactory, const std::wstring& text) noexcept {
    size_t thaiCnt = 0;
    size_t arabicCnt = 0;
    size_t hangulCnt = 0;
    size_t kanaCnt = 0;
    size_t cjkCnt = 0;
    size_t cyrCnt = 0;
    for (wchar_t ch : text) {
        if (isThaiChar(ch)) ++thaiCnt;
        else if (isArabicChar(ch)) ++arabicCnt;
        else if (isHangulChar(ch)) ++hangulCnt;
        else if (isJapaneseKanaChar(ch)) ++kanaCnt;
        else if (isCjkIdeographChar(ch)) ++cjkCnt;
        else if (isCyrillicChar(ch)) ++cyrCnt;
    }

    ScriptFontProfile prof{};
    prof.hasThaiOrComplex = (thaiCnt > 0 || arabicCnt > 0);
    prof.hasNonLatinScript = (thaiCnt > 0 || arabicCnt > 0 || hangulCnt > 0 || kanaCnt > 0 || cjkCnt > 0 || cyrCnt > 0);

    if (arabicCnt > 0 && arabicCnt >= thaiCnt && arabicCnt >= hangulCnt && arabicCnt >= cjkCnt && arabicCnt >= kanaCnt) {
        static constexpr const wchar_t* kArabic[] = {L"Segoe UI", L"Tahoma", L"Segoe UI Variable Text", L"Arial"};
        prof.uiFont = findFirstInstalledFont(dwFactory, kArabic, std::size(kArabic), L"Segoe UI");
        prof.locale = L"ar-SA";
        prof.isRtl = true;
        return prof;
    }
    if (thaiCnt > 0 && thaiCnt >= hangulCnt && thaiCnt >= cjkCnt && thaiCnt >= kanaCnt) {
        static constexpr const wchar_t* kThai[] = {L"Leelawadee UI", L"Tahoma", L"Segoe UI"};
        prof.uiFont = findFirstInstalledFont(dwFactory, kThai, std::size(kThai), L"Leelawadee UI");
        prof.locale = L"th-TH";
        return prof;
    }
    if (hangulCnt > 0 && hangulCnt >= cjkCnt && hangulCnt >= kanaCnt) {
        static constexpr const wchar_t* kKo[] = {L"Malgun Gothic", L"Segoe UI Variable Text", L"Segoe UI"};
        prof.uiFont = findFirstInstalledFont(dwFactory, kKo, std::size(kKo), L"Malgun Gothic");
        prof.locale = L"ko-KR";
        return prof;
    }
    if (kanaCnt > 0) {
        static constexpr const wchar_t* kJa[] = {L"Yu Gothic UI", L"Meiryo UI", L"Segoe UI"};
        prof.uiFont = findFirstInstalledFont(dwFactory, kJa, std::size(kJa), L"Yu Gothic UI");
        prof.locale = L"ja-JP";
        return prof;
    }
    if (cjkCnt > 0) {
        const auto lang = tools3000::core::UiI18n::getEffectiveLanguage();
        if (lang == tools3000::core::UiLanguage::ZhTW) {
            static constexpr const wchar_t* kTw[] = {L"Microsoft JhengHei UI", L"Noto Sans TC", L"Microsoft YaHei UI"};
            prof.uiFont = findFirstInstalledFont(dwFactory, kTw, std::size(kTw), L"Microsoft JhengHei UI");
            prof.locale = L"zh-TW";
        } else {
            static constexpr const wchar_t* kZh[] = {L"Noto Sans SC", L"Source Han Sans SC", L"Microsoft YaHei UI", L"Segoe UI"};
            prof.uiFont = findFirstInstalledFont(dwFactory, kZh, std::size(kZh), L"Microsoft YaHei UI");
            prof.locale = L"zh-CN";
        }
        return prof;
    }
    if (cyrCnt > 0) {
        static constexpr const wchar_t* kRu[] = {L"Segoe UI Variable Text", L"Segoe UI", L"Microsoft YaHei UI"};
        prof.uiFont = findFirstInstalledFont(dwFactory, kRu, std::size(kRu), L"Segoe UI");
        prof.locale = L"ru-RU";
        return prof;
    }
    static constexpr const wchar_t* kLatin[] = {L"Segoe UI Variable Text", L"Segoe UI", L"Microsoft YaHei UI"};
    prof.uiFont = findFirstInstalledFont(dwFactory, kLatin, std::size(kLatin), L"Segoe UI");
    prof.locale = tools3000::core::resolveInstalledUiLocaleNameW();
    return prof;
}

/// 判定单个无空白 ASCII 片段是否为高混淆短码/密码/凭证/编号（如 myl2O1-17-$、v2.0.1、127.0.0.1、A0O1）
bool isHighLegibilityMonoToken(std::wstring_view tok) noexcept {
    if (tok.size() < 2) return false;
    bool hasDigit = false;
    bool hasAlpha = false;
    bool hasCodeSym = false;
    for (wchar_t ch : tok) {
        if (ch >= L'0' && ch <= L'9') {
            hasDigit = true;
        } else if ((ch >= L'A' && ch <= L'Z') || (ch >= L'a' && ch <= L'z')) {
            hasAlpha = true;
        } else if (ch == L'-' || ch == L'_' || ch == L'$' || ch == L'@' || ch == L'#' ||
                   ch == L'%' || ch == L'&' || ch == L'*' || ch == L'=' || ch == L'+' ||
                   ch == L'/' || ch == L'\\' || ch == L':' || ch == L'!' || ch == L'~') {
            hasCodeSym = true;
        }
    }
    // 含数字+字母，或含数字+符号，或含字母+密码/路径符号，或纯数字长码 (>= 4位) 均走高辨识斜杠零等宽字体
    if (hasDigit && (hasAlpha || hasCodeSym || tok.size() >= 4)) return true;
    if (hasAlpha && hasCodeSym && tok.size() >= 4) return true;
    return false;
}

float queryActiveMonitorScale() {
    wchar_t testMode[8]{};
    if (GetEnvironmentVariableW(L"TOOLS3000_TEST_MODE", testMode, 8) > 0 && testMode[0] == L'1') {
        return 1.0f;
    }
    POINT pt{};
    if (GetCursorPos(&pt)) {
        HMONITOR mon = MonitorFromPoint(pt, MONITOR_DEFAULTTONEAREST);
        return std::clamp(tools3000::core::WinUtils::getUiScaleForMonitor(mon), 1.0f, 3.5f);
    }
    return 1.0f;
}

std::wstring trimClipboardSourceText(const std::wstring& raw) {
    const size_t firstNonNewline = raw.find_first_not_of(L"\r\n");
    if (firstNonNewline == std::wstring::npos) return {};
    const size_t lastNonWs = raw.find_last_not_of(L" \t\r\n");
    if (lastNonWs == std::wstring::npos || lastNonWs < firstNonNewline) return {};
    return raw.substr(firstNonNewline, lastNonWs - firstNonNewline + 1);
}

std::wstring normalizeDisplayText(const std::wstring& trimmed, bool& outTruncated) {
    outTruncated = false;
    std::wstring out;
    out.reserve((std::min)(trimmed.size() + 32, static_cast<size_t>(2048)));

    constexpr int kMaxDisplayLines = 26;
    constexpr size_t kMaxDisplayChars = 1500;
    int lineCount = 1;

    for (size_t i = 0; i < trimmed.size(); ++i) {
        const wchar_t ch = trimmed[i];
        if (ch == L'\r') {
            if (i + 1 < trimmed.size() && trimmed[i + 1] == L'\n') {
                ++i;
            }
            if (lineCount >= kMaxDisplayLines) {
                outTruncated = true;
                break;
            }
            out.push_back(L'\n');
            ++lineCount;
        } else if (ch == L'\n') {
            if (lineCount >= kMaxDisplayLines) {
                outTruncated = true;
                break;
            }
            out.push_back(L'\n');
            ++lineCount;
        } else if (ch == L'\t') {
            out.append(L"    ");
        } else {
            out.push_back(ch);
        }

        if (out.size() >= kMaxDisplayChars) {
            outTruncated = (i + 1 < trimmed.size());
            break;
        }
    }

    if (outTruncated) {
        out.append(L" ...");
    }
    return out;
}

bool shouldUseMonospaceForNote(const std::wstring& text) noexcept {
    bool hasCjk = false;
    bool hasDigitOrTokenSym = false;
    int spaceCount = 0;
    bool isMultiLine = false;

    for (wchar_t ch : text) {
        if (ch >= 0x2E80) {
            hasCjk = true;
            break;
        }
        if (ch == L'\n') {
            isMultiLine = true;
        } else if (ch == L' ') {
            ++spaceCount;
        } else if (std::iswdigit(ch) ||
                   ch == L'@' || ch == L'#' || ch == L'$' || ch == L'%' ||
                   ch == L'&' || ch == L'*' || ch == L'_' || ch == L'=' ||
                   ch == L'+' || ch == L'/' || ch == L'\\' || ch == L':' ||
                   ch == L';' || ch == L'{' || ch == L'}' || ch == L'[' ||
                   ch == L']' || ch == L'<' || ch == L'>' || ch == L'!' ||
                   ch == L'~' || ch == L'`' || ch == L'|') {
            hasDigitOrTokenSym = true;
        }
    }

    if (hasCjk) return false;
    if (!isMultiLine) {
        // 单行凭证、密码 (如 Hycan@!0798)、API Key、IP、命令参数、短标识符优先使用现代等宽字体，精准区分 0/O 与 1/l/I
        if (spaceCount <= 1 || hasDigitOrTokenSym) return true;
        return false;
    }

    return hasDigitOrTokenSym ||
           text.find(L"  ") != std::wstring::npos ||
           text.find(L"def ") != std::wstring::npos ||
           text.find(L"const ") != std::wstring::npos ||
           text.find(L"function") != std::wstring::npos ||
           text.find(L"import ") != std::wstring::npos ||
           text.find(L"class ") != std::wstring::npos ||
           text.find(L"return ") != std::wstring::npos;
}

bool renderD2DBitmapToMat(int w, int h, const std::function<void(ID2D1DCRenderTarget*, ID2D1Factory*)>& drawFn, cv::Mat& outBgr) {
    if (w <= 0 || h <= 0) return false;

    BITMAPINFO bmi{};
    bmi.bmiHeader.biSize = sizeof(BITMAPINFOHEADER);
    bmi.bmiHeader.biWidth = w;
    bmi.bmiHeader.biHeight = -h; // top-down
    bmi.bmiHeader.biPlanes = 1;
    bmi.bmiHeader.biBitCount = 32;
    bmi.bmiHeader.biCompression = BI_RGB;

    HDC screenDc = GetDC(nullptr);
    HDC memDc = CreateCompatibleDC(screenDc);
    void* bits = nullptr;
    HBITMAP dib = CreateDIBSection(screenDc, &bmi, DIB_RGB_COLORS, &bits, nullptr, 0);
    ReleaseDC(nullptr, screenDc);

    if (!memDc || !dib || !bits) {
        if (dib) DeleteObject(dib);
        if (memDc) DeleteDC(memDc);
        return false;
    }

    std::memset(bits, 0, static_cast<size_t>(w) * static_cast<size_t>(h) * 4);
    HGDIOBJ oldBm = SelectObject(memDc, dib);

    bool ok = false;
    ComPtr<ID2D1Factory> d2dFactory;
    if (SUCCEEDED(tools3000::core::gpu::acquireSharedD2DFactory(d2dFactory.GetAddressOf())) && d2dFactory) {
        D2D1_RENDER_TARGET_PROPERTIES rtProps = D2D1::RenderTargetProperties(
            D2D1_RENDER_TARGET_TYPE_DEFAULT,
            D2D1::PixelFormat(DXGI_FORMAT_B8G8R8A8_UNORM, D2D1_ALPHA_MODE_PREMULTIPLIED),
            96.0f, 96.0f);
        ComPtr<ID2D1DCRenderTarget> rt;
        RECT bindRc{0, 0, w, h};
        if (SUCCEEDED(d2dFactory->CreateDCRenderTarget(&rtProps, rt.GetAddressOf())) &&
            rt && SUCCEEDED(rt->BindDC(memDc, &bindRc))) {
            rt->SetDpi(96.0f, 96.0f);
            rt->SetAntialiasMode(D2D1_ANTIALIAS_MODE_PER_PRIMITIVE);
            rt->SetTextAntialiasMode(D2D1_TEXT_ANTIALIAS_MODE_CLEARTYPE);

            rt->BeginDraw();
            drawFn(rt.Get(), d2dFactory.Get());
            ok = SUCCEEDED(rt->EndDraw());
        }
    }

    if (ok) {
        GdiFlush();
        cv::Mat bgra(h, w, CV_8UC4, bits);
        cv::cvtColor(bgra, outBgr, cv::COLOR_BGRA2BGR);
    }

    SelectObject(memDc, oldBm);
    DeleteObject(dib);
    DeleteDC(memDc);
    return ok && !outBgr.empty();
}

/// 剥离首尾空白视图
std::wstring_view trimWsView(std::wstring_view s) noexcept {
    size_t a = 0;
    while (a < s.size() && std::iswspace(s[a])) ++a;
    size_t b = s.size();
    while (b > a && std::iswspace(s[b - 1])) --b;
    return s.substr(a, b - a);
}

/// 解析非空有限浮点数（拒绝尾随垃圾与 NaN/Inf）
bool parseStrictDouble(std::wstring_view tok, double& outVal) noexcept {
    tok = trimWsView(tok);
    if (tok.empty()) return false;
    std::string ascii;
    ascii.reserve(tok.size());
    for (wchar_t ch : tok) {
        if (ch < 0x20 || ch > 0x7E) return false;
        ascii.push_back(static_cast<char>(ch));
    }
    char* endPtr = nullptr;
    errno = 0;
    const double val = std::strtod(ascii.c_str(), &endPtr);
    if (errno == ERANGE || endPtr != ascii.c_str() + ascii.size() || !std::isfinite(val)) {
        return false;
    }
    outVal = val;
    return true;
}

/// 解析 alpha 参数：支持 0..1 小数或 0%..100% 百分比
bool parseAlphaComponent(std::wstring_view tok, int& outAlpha255) noexcept {
    tok = trimWsView(tok);
    if (tok.empty()) return false;
    bool isPercent = false;
    if (tok.back() == L'%') {
        isPercent = true;
        tok.remove_suffix(1);
    }
    double val = 0.0;
    if (!parseStrictDouble(tok, val)) return false;
    if (isPercent) {
        if (val < 0.0 || val > 100.0) return false;
        outAlpha255 = std::clamp(static_cast<int>(std::lround(val * 2.55)), 0, 255);
    } else {
        if (val < 0.0 || val > 1.0) return false;
        outAlpha255 = std::clamp(static_cast<int>(std::lround(val * 255.0)), 0, 255);
    }
    return true;
}

/// 拆分 CSS 颜色函数括号内的 3~4 个参数，同时支持逗号语法、空格语法及 "/ alpha" 语法
bool splitCssColorArgs(std::wstring_view body,
                       std::wstring_view& arg0,
                       std::wstring_view& arg1,
                       std::wstring_view& arg2,
                       std::wstring_view& arg3,
                       bool& hasAlpha) noexcept {
    body = trimWsView(body);
    if (body.empty()) return false;

    hasAlpha = false;
    arg3 = {};
    std::wstring_view mainPart = body;

    const size_t slashPos = body.find(L'/');
    if (slashPos != std::wstring_view::npos) {
        // 拒绝出现多个 '/'
        if (body.find(L'/', slashPos + 1) != std::wstring_view::npos) {
            return false;
        }
        mainPart = trimWsView(body.substr(0, slashPos));
        arg3 = trimWsView(body.substr(slashPos + 1));
        if (arg3.empty()) return false;
        hasAlpha = true;
    }

    std::vector<std::wstring_view> tokens;
    tokens.reserve(4);
    const bool usesComma = (mainPart.find(L',') != std::wstring_view::npos);
    if (usesComma) {
        size_t pos = 0;
        while (pos <= mainPart.size()) {
            const size_t comma = mainPart.find(L',', pos);
            const std::wstring_view seg = (comma == std::wstring_view::npos)
                ? mainPart.substr(pos)
                : mainPart.substr(pos, comma - pos);
            const std::wstring_view trimmed = trimWsView(seg);
            if (trimmed.empty()) return false;
            tokens.push_back(trimmed);
            if (comma == std::wstring_view::npos) break;
            pos = comma + 1;
        }
    } else {
        size_t i = 0;
        while (i < mainPart.size()) {
            while (i < mainPart.size() && std::iswspace(mainPart[i])) ++i;
            if (i >= mainPart.size()) break;
            const size_t start = i;
            while (i < mainPart.size() && !std::iswspace(mainPart[i])) ++i;
            tokens.push_back(mainPart.substr(start, i - start));
        }
    }

    if (hasAlpha) {
        if (tokens.size() != 3) return false;
        arg0 = tokens[0];
        arg1 = tokens[1];
        arg2 = tokens[2];
        return true;
    }
    if (tokens.size() == 3) {
        arg0 = tokens[0];
        arg1 = tokens[1];
        arg2 = tokens[2];
        return true;
    }
    if (tokens.size() == 4 && usesComma) {
        arg0 = tokens[0];
        arg1 = tokens[1];
        arg2 = tokens[2];
        arg3 = tokens[3];
        hasAlpha = true;
        return true;
    }
    return false;
}

/// 标准 RGB (0..255) -> HSL (H: 0..360, S: 0..100, L: 0..100)
void rgbToHslInt(int r, int g, int b, int& outH, int& outS, int& outL) noexcept {
    const double rf = std::clamp(r, 0, 255) / 255.0;
    const double gf = std::clamp(g, 0, 255) / 255.0;
    const double bf = std::clamp(b, 0, 255) / 255.0;
    const double maxC = (std::max)({rf, gf, bf});
    const double minC = (std::min)({rf, gf, bf});
    const double delta = maxC - minC;
    const double l = (maxC + minC) * 0.5;
    double h = 0.0;
    double s = 0.0;
    if (delta > 1e-9) {
        s = delta / (1.0 - std::fabs(2.0 * l - 1.0));
        if (maxC == rf) {
            h = 60.0 * std::fmod((gf - bf) / delta, 6.0);
        } else if (maxC == gf) {
            h = 60.0 * (((bf - rf) / delta) + 2.0);
        } else {
            h = 60.0 * (((rf - gf) / delta) + 4.0);
        }
        if (h < 0.0) h += 360.0;
    }
    outH = static_cast<int>(std::lround(h)) % 360;
    if (outH < 0) outH += 360;
    outS = std::clamp(static_cast<int>(std::lround(s * 100.0)), 0, 100);
    outL = std::clamp(static_cast<int>(std::lround(l * 100.0)), 0, 100);
}

/// 读取剪贴板 CF_HDROP 中存在的多帧动画 GIF 路径（短暂持锁即释放，WIC 检查在锁外执行）
std::vector<std::wstring> readClipboardAnimatedGifPaths() {
    std::vector<std::wstring> rawDropPaths;
    bool opened = false;
    for (int attempt = 0; attempt < 3; ++attempt) {
        if (::OpenClipboard(nullptr)) {
            opened = true;
            break;
        }
        ::Sleep(8);
    }
    if (opened) {
        if (HANDLE hDropHandle = ::GetClipboardData(CF_HDROP)) {
            auto hDrop = static_cast<HDROP>(hDropHandle);
            const UINT count = ::DragQueryFileW(hDrop, 0xFFFFFFFFu, nullptr, 0);
            constexpr UINT kMaxInspect = 16;
            const UINT limit = (std::min)(count, kMaxInspect);
            for (UINT i = 0; i < limit; ++i) {
                const UINT chars = ::DragQueryFileW(hDrop, i, nullptr, 0);
                if (chars == 0 || chars > 32767) continue;
                std::wstring path(chars, L'\0');
                if (::DragQueryFileW(hDrop, i, path.data(), chars + 1) > 0) {
                    if (PinGifDecoder::hasGifExtension(path)) {
                        rawDropPaths.push_back(std::move(path));
                    }
                }
            }
        }
        ::CloseClipboard();
    }

    std::vector<std::wstring> animatedPaths;
    for (auto& path : rawDropPaths) {
        if (PinGifDecoder::isAnimatedGifFile(path)) {
            animatedPaths.push_back(std::move(path));
        }
    }
    return animatedPaths;
}

} // namespace

bool PinPasteCoordinator::parseHexColor(const std::wstring& in, cv::Scalar& bgr, std::wstring& label) {
    size_t a = in.find_first_not_of(L" \t\r\n");
    size_t b = in.find_last_not_of(L" \t\r\n");
    if (a == std::wstring::npos) return false;
    std::wstring s = in.substr(a, b - a + 1);
    if (s.size() < 4 || s[0] != L'#') return false;
    std::wstring hex = s.substr(1);
    if (hex.size() != 3 && hex.size() != 6 && hex.size() != 8) return false;
    for (wchar_t c : hex) if (!std::iswxdigit(c)) return false;

    auto hv = [](wchar_t c) -> int {
        c = std::towlower(c);
        return (c <= L'9') ? (c - L'0') : (c - L'a' + 10);
    };
    int r = 0, g = 0, bl = 0;
    if (hex.size() == 3) {
        r = hv(hex[0]) * 17;
        g = hv(hex[1]) * 17;
        bl = hv(hex[2]) * 17;
        bgr = cv::Scalar(bl, g, r);
    } else if (hex.size() == 6) {
        r = hv(hex[0]) * 16 + hv(hex[1]);
        g = hv(hex[2]) * 16 + hv(hex[3]);
        bl = hv(hex[4]) * 16 + hv(hex[5]);
        bgr = cv::Scalar(bl, g, r);
    } else {
        r = hv(hex[0]) * 16 + hv(hex[1]);
        g = hv(hex[2]) * 16 + hv(hex[3]);
        bl = hv(hex[4]) * 16 + hv(hex[5]);
        const int alpha = hv(hex[6]) * 16 + hv(hex[7]);
        bgr = cv::Scalar(bl, g, r, alpha);
    }
    label = s;
    return true;
}

bool PinPasteCoordinator::parseColorString(const std::wstring& in, cv::Scalar& bgr, std::wstring& label) {
    const std::wstring_view trimmed = trimWsView(in);
    if (trimmed.empty()) return false;

    // 1. #RGB / #RRGGBB / #RRGGBBAA
    if (trimmed[0] == L'#') {
        std::wstring rawLabel;
        if (!parseHexColor(std::wstring(trimmed), bgr, rawLabel)) {
            return false;
        }
        const int bVal = std::clamp(static_cast<int>(std::lround(bgr[0])), 0, 255);
        const int gVal = std::clamp(static_cast<int>(std::lround(bgr[1])), 0, 255);
        const int rVal = std::clamp(static_cast<int>(std::lround(bgr[2])), 0, 255);
        if (rawLabel.size() == 9) {
            const int aVal = std::clamp(static_cast<int>(std::lround(bgr[3])), 0, 255);
            label = std::format(L"#{:02X}{:02X}{:02X}{:02X}", rVal, gVal, bVal, aVal);
        } else {
            label = std::format(L"#{:02X}{:02X}{:02X}", rVal, gVal, bVal);
        }
        return true;
    }

    // 2. 函数式语法：rgb(...) / rgba(...) / hsl(...) / hsla(...)
    const size_t openParen = trimmed.find(L'(');
    if (openParen == std::wstring_view::npos || trimmed.back() != L')') {
        return false;
    }

    std::wstring fnName;
    fnName.reserve(openParen);
    for (size_t i = 0; i < openParen; ++i) {
        if (std::iswspace(trimmed[i])) return false;
        fnName.push_back(static_cast<wchar_t>(std::towlower(trimmed[i])));
    }

    const std::wstring_view body = trimmed.substr(openParen + 1, trimmed.size() - openParen - 2);
    std::wstring_view a0, a1, a2, a3;
    bool hasAlpha = false;
    if (!splitCssColorArgs(body, a0, a1, a2, a3, hasAlpha)) {
        return false;
    }

    int alpha255 = 255;
    if (hasAlpha) {
        if (!parseAlphaComponent(a3, alpha255)) {
            return false;
        }
    }

    if (fnName == L"rgb" || fnName == L"rgba") {
        auto parseChannel = [](std::wstring_view tok, int& outCh) -> bool {
            tok = trimWsView(tok);
            if (tok.empty()) return false;
            if (tok.back() == L'%') {
                tok.remove_suffix(1);
                double pct = 0.0;
                if (!parseStrictDouble(tok, pct) || pct < 0.0 || pct > 100.0) return false;
                outCh = std::clamp(static_cast<int>(std::lround(pct * 2.55)), 0, 255);
                return true;
            }
            double val = 0.0;
            if (!parseStrictDouble(tok, val) || val < 0.0 || val > 255.0) return false;
            outCh = std::clamp(static_cast<int>(std::lround(val)), 0, 255);
            return true;
        };

        int r = 0, g = 0, b = 0;
        if (!parseChannel(a0, r) || !parseChannel(a1, g) || !parseChannel(a2, b)) {
            return false;
        }

        if (hasAlpha && alpha255 < 255) {
            bgr = cv::Scalar(b, g, r, alpha255);
            label = std::format(L"#{:02X}{:02X}{:02X}{:02X}", r, g, b, alpha255);
        } else {
            bgr = cv::Scalar(b, g, r);
            label = std::format(L"#{:02X}{:02X}{:02X}", r, g, b);
        }
        return true;
    }

    if (fnName == L"hsl" || fnName == L"hsla") {
        // 解析色相角 h（支持可选 deg 后缀与任意实数，归一化至 [0, 360)）
        std::wstring_view hTok = trimWsView(a0);
        if (hTok.size() >= 3) {
            std::wstring tail;
            for (size_t i = hTok.size() - 3; i < hTok.size(); ++i) {
                tail.push_back(static_cast<wchar_t>(std::towlower(hTok[i])));
            }
            if (tail == L"deg") {
                hTok.remove_suffix(3);
            }
        }
        double hDeg = 0.0;
        if (!parseStrictDouble(hTok, hDeg)) return false;

        auto parsePercent = [](std::wstring_view tok, double& outPct) -> bool {
            tok = trimWsView(tok);
            if (tok.size() < 2 || tok.back() != L'%') return false;
            tok.remove_suffix(1);
            double v = 0.0;
            if (!parseStrictDouble(tok, v) || v < 0.0 || v > 100.0) return false;
            outPct = v;
            return true;
        };

        double sPct = 0.0, lPct = 0.0;
        if (!parsePercent(a1, sPct) || !parsePercent(a2, lPct)) {
            return false;
        }

        double h = std::fmod(hDeg, 360.0);
        if (h < 0.0) h += 360.0;
        const double s = sPct / 100.0;
        const double l = lPct / 100.0;
        const double c = (1.0 - std::fabs(2.0 * l - 1.0)) * s;
        const double x = c * (1.0 - std::fabs(std::fmod(h / 60.0, 2.0) - 1.0));
        const double m = l - c * 0.5;

        double r1 = 0.0, g1 = 0.0, b1 = 0.0;
        if (h < 60.0) {
            r1 = c; g1 = x; b1 = 0.0;
        } else if (h < 120.0) {
            r1 = x; g1 = c; b1 = 0.0;
        } else if (h < 180.0) {
            r1 = 0.0; g1 = c; b1 = x;
        } else if (h < 240.0) {
            r1 = 0.0; g1 = x; b1 = c;
        } else if (h < 300.0) {
            r1 = x; g1 = 0.0; b1 = c;
        } else {
            r1 = c; g1 = 0.0; b1 = x;
        }

        const int r = std::clamp(static_cast<int>(std::lround((r1 + m) * 255.0)), 0, 255);
        const int g = std::clamp(static_cast<int>(std::lround((g1 + m) * 255.0)), 0, 255);
        const int b = std::clamp(static_cast<int>(std::lround((b1 + m) * 255.0)), 0, 255);

        if (hasAlpha && alpha255 < 255) {
            bgr = cv::Scalar(b, g, r, alpha255);
            label = std::format(L"#{:02X}{:02X}{:02X}{:02X}", r, g, b, alpha255);
        } else {
            bgr = cv::Scalar(b, g, r);
            label = std::format(L"#{:02X}{:02X}{:02X}", r, g, b);
        }
        return true;
    }

    return false;
}

cv::Mat PinPasteCoordinator::renderColorSwatch(const cv::Scalar& bgr, const std::wstring& label, float dpiScaleOverride) {
    const float s = (dpiScaleOverride > 0.05f)
        ? std::clamp(dpiScaleOverride, 1.0f, 3.5f)
        : queryActiveMonitorScale();
    const int w = (std::max)(1, static_cast<int>(std::lround(204.0f * s)));
    const int h = (std::max)(1, static_cast<int>(std::lround(146.0f * s)));
    const int bVal = std::clamp(static_cast<int>(std::lround(bgr[0])), 0, 255);
    const int gVal = std::clamp(static_cast<int>(std::lround(bgr[1])), 0, 255);
    const int rVal = std::clamp(static_cast<int>(std::lround(bgr[2])), 0, 255);

    std::wstring upperHex = label;
    for (auto& ch : upperHex) ch = static_cast<wchar_t>(std::towupper(ch));
    const bool hasExplicitAlpha = (upperHex.size() == 9 && upperHex[0] == L'#');
    const int alphaVal = hasExplicitAlpha
        ? std::clamp(static_cast<int>(std::lround(bgr[3])), 0, 255)
        : 255;
    const float alphaNorm = alphaVal / 255.0f;

    if (upperHex.empty() || upperHex[0] != L'#') {
        upperHex = std::format(L"#{:02X}{:02X}{:02X}", rVal, gVal, bVal);
    }

    int hslH = 0, hslS = 0, hslL = 0;
    rgbToHslInt(rVal, gVal, bVal, hslH, hslS, hslL);

    const std::wstring hexHeading = hasExplicitAlpha
        ? std::format(L"#{} ({}%)", upperHex.substr(1, 6), static_cast<int>(std::lround(alphaNorm * 100.0f)))
        : upperHex;
    const std::wstring rgbSub = std::format(L"RGB {}, {}, {}", rVal, gVal, bVal);
    const std::wstring hslSub = std::format(L"HSL {}\x00B0, {}%, {}%", hslH, hslS, hslL);

    ComPtr<IDWriteFactory> dwFactory;
    DWriteCreateFactory(DWRITE_FACTORY_TYPE_SHARED, __uuidof(IDWriteFactory),
                        reinterpret_cast<IUnknown**>(dwFactory.GetAddressOf()));

    cv::Mat result;
    const bool rendered = renderD2DBitmapToMat(w, h, [&](ID2D1DCRenderTarget* rt, [[maybe_unused]] ID2D1Factory* factory) {
        const float fw = static_cast<float>(w);
        const float fh = static_cast<float>(h);
        const float footerTop = std::round(80.0f * s);

        // 1. 纯净瓷白微晶底座与顶部色块（含透明棋盘格衬底以直观展示 RGBA/HSLA 透明度）
        ComPtr<ID2D1SolidColorBrush> baseBrush, swatchBrush, opaqueSwatchBrush, checkerLight, checkerDark;
        ComPtr<ID2D1SolidColorBrush> dividerBrush, borderBrush, dotRingBrush, hexBrush, subBrush;
        rt->CreateSolidColorBrush(D2D1::ColorF(0.988f, 0.992f, 0.996f, 1.0f), baseBrush.GetAddressOf());
        rt->CreateSolidColorBrush(D2D1::ColorF(rVal / 255.0f, gVal / 255.0f, bVal / 255.0f, alphaNorm), swatchBrush.GetAddressOf());
        rt->CreateSolidColorBrush(D2D1::ColorF(rVal / 255.0f, gVal / 255.0f, bVal / 255.0f, 1.0f), opaqueSwatchBrush.GetAddressOf());
        rt->CreateSolidColorBrush(D2D1::ColorF(0.95f, 0.96f, 0.98f, 1.0f), checkerLight.GetAddressOf());
        rt->CreateSolidColorBrush(D2D1::ColorF(0.84f, 0.87f, 0.91f, 1.0f), checkerDark.GetAddressOf());
        rt->CreateSolidColorBrush(D2D1::ColorF(0.796f, 0.835f, 0.882f, 0.85f), dividerBrush.GetAddressOf());
        rt->CreateSolidColorBrush(D2D1::ColorF(0.750f, 0.796f, 0.855f, 0.92f), borderBrush.GetAddressOf());
        rt->CreateSolidColorBrush(D2D1::ColorF(0.710f, 0.761f, 0.831f, 0.90f), dotRingBrush.GetAddressOf());
        rt->CreateSolidColorBrush(D2D1::ColorF(0.059f, 0.090f, 0.165f, 0.98f), hexBrush.GetAddressOf());
        rt->CreateSolidColorBrush(D2D1::ColorF(0.278f, 0.333f, 0.412f, 0.94f), subBrush.GetAddressOf());

        const D2D1_RECT_F fullRc = D2D1::RectF(0.0f, 0.0f, fw, fh);
        if (baseBrush) rt->FillRectangle(fullRc, baseBrush.Get());
        if (hasExplicitAlpha && alphaVal < 255 && checkerLight && checkerDark) {
            const float cell = (std::max)(4.0f, std::round(8.0f * s));
            for (float cy = 0.0f; cy < footerTop; cy += cell) {
                for (float cx = 0.0f; cx < fw; cx += cell) {
                    const int ix = static_cast<int>(cx / cell);
                    const int iy = static_cast<int>(cy / cell);
                    const bool darkCell = ((ix + iy) & 1) != 0;
                    rt->FillRectangle(
                        D2D1::RectF(cx, cy, (std::min)(fw, cx + cell), (std::min)(footerTop, cy + cell)),
                        darkCell ? checkerDark.Get() : checkerLight.Get());
                }
            }
        }
        if (swatchBrush) rt->FillRectangle(D2D1::RectF(0.0f, 0.0f, fw, footerTop), swatchBrush.Get());
        if (dividerBrush) rt->DrawLine(D2D1::Point2F(0.0f, footerTop), D2D1::Point2F(fw, footerTop), dividerBrush.Get(), 1.0f * s);

        // 2. 底座左侧精致双环色珠 + 右侧 HEX / RGB / HSL 三行清晰等宽铭牌
        const D2D1_ELLIPSE dot = D2D1::Ellipse(D2D1::Point2F(20.0f * s, footerTop + 32.0f * s), 7.5f * s, 7.5f * s);
        if (opaqueSwatchBrush) rt->FillEllipse(dot, opaqueSwatchBrush.Get());
        if (dotRingBrush) rt->DrawEllipse(dot, dotRingBrush.Get(), 1.4f * s);

        if (dwFactory) {
            const wchar_t* monoFont = tools3000::core::resolveInstalledMonoFontFamily(dwFactory.Get());
            ComPtr<IDWriteTextFormat> hexFmt, subFmt;
            if (SUCCEEDED(dwFactory->CreateTextFormat(
                    monoFont, nullptr, DWRITE_FONT_WEIGHT_SEMI_BOLD,
                    DWRITE_FONT_STYLE_NORMAL, DWRITE_FONT_STRETCH_NORMAL,
                    13.0f * s, L"en-US", hexFmt.GetAddressOf())) && hexFmt) {
                hexFmt->SetWordWrapping(DWRITE_WORD_WRAPPING_NO_WRAP);
                hexFmt->SetParagraphAlignment(DWRITE_PARAGRAPH_ALIGNMENT_CENTER);
                if (hexBrush) {
                    rt->DrawTextW(hexHeading.c_str(), static_cast<UINT32>(hexHeading.size()),
                                  hexFmt.Get(), D2D1::RectF(35.0f * s, footerTop + 5.0f * s, fw - 8.0f * s, footerTop + 24.0f * s),
                                  hexBrush.Get(), D2D1_DRAW_TEXT_OPTIONS_CLIP);
                }
            }
            if (SUCCEEDED(dwFactory->CreateTextFormat(
                    monoFont, nullptr, DWRITE_FONT_WEIGHT_MEDIUM,
                    DWRITE_FONT_STYLE_NORMAL, DWRITE_FONT_STRETCH_NORMAL,
                    10.8f * s, L"en-US", subFmt.GetAddressOf())) && subFmt) {
                subFmt->SetWordWrapping(DWRITE_WORD_WRAPPING_NO_WRAP);
                subFmt->SetParagraphAlignment(DWRITE_PARAGRAPH_ALIGNMENT_CENTER);
                if (subBrush) {
                    rt->DrawTextW(rgbSub.c_str(), static_cast<UINT32>(rgbSub.size()),
                                  subFmt.Get(), D2D1::RectF(35.0f * s, footerTop + 24.0f * s, fw - 8.0f * s, footerTop + 42.0f * s),
                                  subBrush.Get(), D2D1_DRAW_TEXT_OPTIONS_CLIP);
                    rt->DrawTextW(hslSub.c_str(), static_cast<UINT32>(hslSub.size()),
                                  subFmt.Get(), D2D1::RectF(35.0f * s, footerTop + 42.0f * s, fw - 8.0f * s, fh - 4.0f * s),
                                  subBrush.Get(), D2D1_DRAW_TEXT_OPTIONS_CLIP);
                }
            }
        }

        // 3. 10px 同心圆角云母浅灰细边
        if (borderBrush) {
            const float inset = 0.75f * s;
            const float radius = 9.25f * s;
            const D2D1_ROUNDED_RECT innerBorder = D2D1::RoundedRect(
                D2D1::RectF(inset, inset, fw - inset, fh - inset), radius, radius);
            rt->DrawRoundedRectangle(innerBorder, borderBrush.Get(), 1.2f * s);
        }
    }, result);

    if (rendered) return result;

    // 极端无 D2D 环境保底
    cv::Mat fallback(h, w, CV_8UC3, bgr);
    return fallback;
}

cv::Mat PinPasteCoordinator::renderTextToImage(const std::wstring& text, float dpiScaleOverride) {
    return renderTextCard(text, nullptr, dpiScaleOverride);
}

cv::Mat PinPasteCoordinator::renderTextCard(const std::wstring& text,
                                            std::vector<TextCardBlockLayout>* outBlocks,
                                            float dpiScaleOverride) {
    if (outBlocks) outBlocks->clear();
    if (text.find_first_not_of(L" \t\r\n") == std::wstring::npos) {
        return {};
    }

    const std::wstring cleanSource = trimClipboardSourceText(text);
    if (cleanSource.empty()) {
        return {};
    }

    bool truncated = false;
    const std::wstring displayText = normalizeDisplayText(cleanSource, truncated);
    if (displayText.empty()) {
        return {};
    }

    const float s = (dpiScaleOverride > 0.05f)
        ? std::clamp(dpiScaleOverride, 1.0f, 3.5f)
        : queryActiveMonitorScale();

    ComPtr<IDWriteFactory> dwFactory;
    if (FAILED(DWriteCreateFactory(
            DWRITE_FACTORY_TYPE_SHARED, __uuidof(IDWriteFactory),
            reinterpret_cast<IUnknown**>(dwFactory.GetAddressOf()))) || !dwFactory) {
        return {};
    }

    // 1. 全球多语种内容脚本识别 + 高辨识斜杠零等宽字体选型
    const ScriptFontProfile scriptProf = resolveContentScriptProfile(dwFactory.Get(), displayText);
    const wchar_t* monoFont = resolveHighLegibilityMonoFont(dwFactory.Get());
    const bool wholeNoteMono = !scriptProf.hasNonLatinScript && shouldUseMonospaceForNote(displayText);
    const bool hasExplicitNewline = (displayText.find(L'\n') != std::wstring::npos);

    const wchar_t* baseFontFamily = wholeNoteMono ? monoFont : scriptProf.uiFont;
    const float fontPx = (hasExplicitNewline ? 14.5f : 15.5f) * s;
    // 单行字重从过粗的 600 调优至清晰的 400 (等宽斜杠零通透) / 500 (常规文字饱满锐利)，杜绝小字笔画粘连
    const DWRITE_FONT_WEIGHT baseWeight = wholeNoteMono
        ? DWRITE_FONT_WEIGHT_NORMAL
        : DWRITE_FONT_WEIGHT_MEDIUM;

    ComPtr<IDWriteTextFormat> textFormat;
    if (FAILED(dwFactory->CreateTextFormat(
            baseFontFamily, nullptr, baseWeight,
            DWRITE_FONT_STYLE_NORMAL, DWRITE_FONT_STRETCH_NORMAL,
            fontPx, scriptProf.locale, textFormat.GetAddressOf())) || !textFormat) {
        return {};
    }

    textFormat->SetTextAlignment(DWRITE_TEXT_ALIGNMENT_LEADING);
    textFormat->SetParagraphAlignment(DWRITE_PARAGRAPH_ALIGNMENT_NEAR);
    textFormat->SetWordWrapping(DWRITE_WORD_WRAPPING_WRAP);
    if (scriptProf.isRtl) {
        textFormat->SetReadingDirection(DWRITE_READING_DIRECTION_RIGHT_TO_LEFT);
    }
    // 废除旧版硬锁死 UNIFORM 23px 行高（会裁切泰语多层声调与拉丁重音），使用自适应自然行高
    textFormat->SetLineSpacing(DWRITE_LINE_SPACING_METHOD_DEFAULT, 0.0f, 0.0f);

    const float maxTextWidth = (hasExplicitNewline ? 640.0f : 560.0f) * s;
    ComPtr<IDWriteTextLayout> textLayout;
    if (FAILED(dwFactory->CreateTextLayout(
            displayText.c_str(), static_cast<UINT32>(displayText.size()),
            textFormat.Get(), maxTextWidth, 4096.0f * s,
            textLayout.GetAddressOf())) || !textLayout) {
        return {};
    }

    // 2. 构造 OpenType 斜杠零 ('zero'=1) + 等宽数字 ('tnum'=1) 排版特性
    ComPtr<IDWriteTypography> slashedZeroTypo;
    if (SUCCEEDED(dwFactory->CreateTypography(slashedZeroTypo.GetAddressOf())) && slashedZeroTypo) {
        slashedZeroTypo->AddFontFeature(DWRITE_FONT_FEATURE{DWRITE_FONT_FEATURE_TAG_SLASHED_ZERO, 1});
        slashedZeroTypo->AddFontFeature(DWRITE_FONT_FEATURE{DWRITE_FONT_FEATURE_TAG_TABULAR_FIGURES, 1});
    }

    if (wholeNoteMono && slashedZeroTypo) {
        textLayout->SetTypography(
            slashedZeroTypo.Get(),
            DWRITE_TEXT_RANGE{0, static_cast<UINT32>(displayText.size())});
    } else {
        // Run-Level 跨语种精细排版：
        // (a) 混排中的泰语/韩文/日文假名各自独立路由最清晰本地母语字体；
        // (b) 混排中的密码/验证码/版本号/订单号等 ASCII 混合 Token（如「Windows 登录密码\nmyl2O1-17-$」）
        //     独立施加高辨识斜杠零等宽字体，确保任何语种上下文中 0/O 与 1/l/I 均泾渭分明！
        static constexpr const wchar_t* kThai[] = {L"Leelawadee UI", L"Tahoma"};
        static constexpr const wchar_t* kArabic[] = {L"Segoe UI", L"Tahoma", L"Arial"};
        static constexpr const wchar_t* kKo[] = {L"Malgun Gothic"};
        static constexpr const wchar_t* kJa[] = {L"Yu Gothic UI", L"Meiryo UI"};
        const wchar_t* thaiFont = nullptr;
        const wchar_t* arabicFont = nullptr;
        const wchar_t* koFont = nullptr;
        const wchar_t* jaFont = nullptr;

        const size_t n = displayText.size();
        size_t i = 0;
        while (i < n) {
            if (isArabicChar(displayText[i])) {
                const size_t start = i;
                while (i < n && isArabicChar(displayText[i])) ++i;
                if (!arabicFont) arabicFont = findFirstInstalledFont(dwFactory.Get(), kArabic, std::size(kArabic), L"Segoe UI");
                const DWRITE_TEXT_RANGE rng{static_cast<UINT32>(start), static_cast<UINT32>(i - start)};
                textLayout->SetFontFamilyName(arabicFont, rng);
                textLayout->SetLocaleName(L"ar-SA", rng);
                continue;
            }
            if (isThaiChar(displayText[i])) {
                const size_t start = i;
                while (i < n && isThaiChar(displayText[i])) ++i;
                if (!thaiFont) thaiFont = findFirstInstalledFont(dwFactory.Get(), kThai, std::size(kThai), L"Leelawadee UI");
                const DWRITE_TEXT_RANGE rng{static_cast<UINT32>(start), static_cast<UINT32>(i - start)};
                textLayout->SetFontFamilyName(thaiFont, rng);
                textLayout->SetLocaleName(L"th-TH", rng);
                continue;
            }
            if (isHangulChar(displayText[i])) {
                const size_t start = i;
                while (i < n && isHangulChar(displayText[i])) ++i;
                if (!koFont) koFont = findFirstInstalledFont(dwFactory.Get(), kKo, std::size(kKo), L"Malgun Gothic");
                const DWRITE_TEXT_RANGE rng{static_cast<UINT32>(start), static_cast<UINT32>(i - start)};
                textLayout->SetFontFamilyName(koFont, rng);
                textLayout->SetLocaleName(L"ko-KR", rng);
                continue;
            }
            if (isJapaneseKanaChar(displayText[i])) {
                const size_t start = i;
                while (i < n && isJapaneseKanaChar(displayText[i])) ++i;
                if (!jaFont) jaFont = findFirstInstalledFont(dwFactory.Get(), kJa, std::size(kJa), L"Yu Gothic UI");
                const DWRITE_TEXT_RANGE rng{static_cast<UINT32>(start), static_cast<UINT32>(i - start)};
                textLayout->SetFontFamilyName(jaFont, rng);
                textLayout->SetLocaleName(L"ja-JP", rng);
                continue;
            }
            if (isAsciiTokenChar(displayText[i])) {
                const size_t start = i;
                while (i < n && isAsciiTokenChar(displayText[i])) ++i;
                const std::wstring_view tok(displayText.data() + start, i - start);
                if (isHighLegibilityMonoToken(tok)) {
                    const DWRITE_TEXT_RANGE rng{static_cast<UINT32>(start), static_cast<UINT32>(i - start)};
                    textLayout->SetFontFamilyName(monoFont, rng);
                    textLayout->SetFontWeight(DWRITE_FONT_WEIGHT_NORMAL, rng);
                    if (slashedZeroTypo) {
                        textLayout->SetTypography(slashedZeroTypo.Get(), rng);
                    }
                }
                continue;
            }
            ++i;
        }
    }

    DWRITE_TEXT_METRICS metrics{};
    if (FAILED(textLayout->GetMetrics(&metrics))) {
        return {};
    }
    DWRITE_OVERHANG_METRICS overhang{};
    const bool hasOverhang = SUCCEEDED(textLayout->GetOverhangMetrics(&overhang));
    const float extraTop = hasOverhang ? (std::max)(0.0f, std::ceil(overhang.top)) : 0.0f;
    const float extraBottom = hasOverhang ? (std::max)(0.0f, std::ceil(overhang.bottom)) : 0.0f;

    const bool effectiveMultiLine = hasExplicitNewline || (metrics.lineCount > 1);
    // 左侧为 2x3 微晶六点抓手预留清晰呼吸区，右侧留足舒适边距避免悬停微胶囊压字
    const float padLeft   = (effectiveMultiLine ? 24.0f : 24.0f) * s;
    const float padRight  = (effectiveMultiLine ? 22.0f : 24.0f) * s;
    const float padTop    = (effectiveMultiLine ? 13.0f : 11.0f) * s + extraTop;
    const float padBottom = (effectiveMultiLine ? 13.0f : 11.0f) * s + extraBottom;

    const float measuredW = std::ceil((std::max)(metrics.widthIncludingTrailingWhitespace, metrics.width)) + 2.0f * s;
    const float measuredH = std::ceil(metrics.height);

    const int minCardW = static_cast<int>(std::lround((effectiveMultiLine ? 188.0f : 124.0f) * s));
    const int maxCardW = static_cast<int>(std::ceil(maxTextWidth + padLeft + padRight));
    const int minCardH = static_cast<int>(std::lround((effectiveMultiLine ? 58.0f : 42.0f) * s));
    const int maxCardH = static_cast<int>(std::lround(1800.0f * s));

    const int w = std::clamp(static_cast<int>(std::ceil(measuredW + padLeft + padRight)), minCardW, maxCardW);
    const int h = std::clamp(static_cast<int>(std::ceil(measuredH + padTop + padBottom)), minCardH, maxCardH);

    const float layoutBoxW = (std::max)(16.0f, static_cast<float>(w) - padLeft - padRight);
    const float layoutBoxH = (std::max)(16.0f, static_cast<float>(h) - padTop - padBottom);
    textLayout->SetMaxWidth(layoutBoxW);
    textLayout->SetMaxHeight(layoutBoxH);
    if (!effectiveMultiLine) {
        textLayout->SetParagraphAlignment(DWRITE_PARAGRAPH_ALIGNMENT_CENTER);
    }

    // 3. 采集 DirectWrite 亚像素级逐行真实字符盒（供选字模式与 Alt 划词精确命中，彻底告别 96% 整卡死区）
    if (outBlocks) {
        UINT32 actualLines = 0;
        textLayout->GetLineMetrics(nullptr, 0, &actualLines);
        if (actualLines > 0) {
            std::vector<DWRITE_LINE_METRICS> lineMetrics(actualLines);
            if (SUCCEEDED(textLayout->GetLineMetrics(lineMetrics.data(), actualLines, &actualLines))) {
                UINT32 curPos = 0;
                for (UINT32 li = 0; li < actualLines && curPos < displayText.size(); ++li) {
                    const UINT32 totalLen = lineMetrics[li].length;
                    const UINT32 trailNl = lineMetrics[li].trailingWhitespaceLength;
                    // 仅剥离行尾 \r / \n，保留行内正常空格以维持精确字形对齐
                    UINT32 visibleLen = totalLen;
                    while (visibleLen > 0 && curPos + visibleLen <= displayText.size()) {
                        const wchar_t tailCh = displayText[curPos + visibleLen - 1];
                        if (tailCh == L'\r' || tailCh == L'\n') {
                            --visibleLen;
                        } else {
                            break;
                        }
                    }
                    (void)trailNl;

                    if (visibleLen > 0 && curPos + visibleLen <= displayText.size()) {
                        const std::wstring lineW = displayText.substr(curPos, visibleLen);
                        TextCardBlockLayout blk{};
                        blk.utf8Text = tools3000::core::WinUtils::wstringToUtf8(lineW);

                        int minX = INT_MAX, minY = INT_MAX, maxX = INT_MIN, maxY = INT_MIN;
                        UINT32 offset = 0;
                        while (offset < visibleLen) {
                            UINT32 cpLen = 1;
                            if (offset + 1 < visibleLen &&
                                displayText[curPos + offset] >= 0xD800 && displayText[curPos + offset] <= 0xDBFF &&
                                displayText[curPos + offset + 1] >= 0xDC00 && displayText[curPos + offset + 1] <= 0xDFFF) {
                                cpLen = 2;
                            }
                            UINT32 hitCount = 0;
                            DWRITE_HIT_TEST_METRICS htm{};
                            HRESULT hrHit = textLayout->HitTestTextRange(
                                curPos + offset, cpLen, padLeft, padTop, &htm, 1, &hitCount);
                            if (hrHit == E_NOT_SUFFICIENT_BUFFER && hitCount > 0) {
                                std::vector<DWRITE_HIT_TEST_METRICS> multi(hitCount);
                                if (SUCCEEDED(textLayout->HitTestTextRange(
                                        curPos + offset, cpLen, padLeft, padTop,
                                        multi.data(), hitCount, &hitCount)) && hitCount > 0) {
                                    htm = multi[0];
                                    hrHit = S_OK;
                                }
                            }
                            cv::Rect cb;
                            if (SUCCEEDED(hrHit) && hitCount > 0) {
                                const int x1 = std::clamp(static_cast<int>(std::floor(htm.left)), 0, w - 1);
                                const int y1 = std::clamp(static_cast<int>(std::floor(htm.top)), 0, h - 1);
                                const int x2 = std::clamp(static_cast<int>(std::ceil(htm.left + htm.width)), x1 + 1, w);
                                const int y2 = std::clamp(static_cast<int>(std::ceil(htm.top + htm.height)), y1 + 1, h);
                                cb = cv::Rect(x1, y1, (std::max)(1, x2 - x1), (std::max)(1, y2 - y1));
                                minX = (std::min)(minX, x1);
                                minY = (std::min)(minY, y1);
                                maxX = (std::max)(maxX, x2);
                                maxY = (std::max)(maxY, y2);
                            } else {
                                cb = cv::Rect(static_cast<int>(padLeft), static_cast<int>(padTop), 8, static_cast<int>(fontPx));
                            }
                            blk.charBoxes.push_back(cb);
                            offset += cpLen;
                        }

                        if (minX < maxX && minY < maxY) {
                            blk.lineBox = cv::Rect(minX, minY, maxX - minX, maxY - minY);
                        } else {
                            blk.lineBox = cv::Rect(
                                static_cast<int>(padLeft), static_cast<int>(padTop),
                                (std::max)(1, w - static_cast<int>(padLeft + padRight)),
                                (std::max)(1, static_cast<int>(fontPx)));
                        }
                        if (!blk.utf8Text.empty()) {
                            outBlocks->push_back(std::move(blk));
                        }
                    }
                    curPos += totalLen;
                }
            }
        }
    }

    cv::Mat result;
    renderD2DBitmapToMat(w, h, [&](ID2D1DCRenderTarget* rt, [[maybe_unused]] ID2D1Factory* factory) {
        const float fw = static_cast<float>(w);
        const float fh = static_cast<float>(h);
        const D2D1_RECT_F fullRc = D2D1::RectF(0.0f, 0.0f, fw, fh);

        // 1. 纯净高级亮白纸面底舱 (#FFFFFF -> #F9FAFB，零花哨干扰，清晰干净)
        const D2D1_GRADIENT_STOP bgStops[2] = {
            {0.0f, D2D1::ColorF(1.0f, 1.0f, 1.0f, 1.0f)},
            {1.0f, D2D1::ColorF(0.976f, 0.980f, 0.984f, 1.0f)},
        };
        ComPtr<ID2D1GradientStopCollection> bgStopCol;
        ComPtr<ID2D1LinearGradientBrush> bgBrush;
        if (SUCCEEDED(rt->CreateGradientStopCollection(bgStops, 2, bgStopCol.GetAddressOf())) && bgStopCol) {
            rt->CreateLinearGradientBrush(
                D2D1::LinearGradientBrushProperties(D2D1::Point2F(0.0f, 0.0f), D2D1::Point2F(0.0f, fh)),
                bgStopCol.Get(), bgBrush.GetAddressOf());
        }
        if (bgBrush) {
            rt->FillRectangle(fullRc, bgBrush.Get());
        } else {
            ComPtr<ID2D1SolidColorBrush> solidBg;
            rt->CreateSolidColorBrush(D2D1::ColorF(1.0f, 1.0f, 1.0f, 1.0f), solidBg.GetAddressOf());
            if (solidBg) rt->FillRectangle(fullRc, solidBg.Get());
        }

        // 2. 左侧极简 2x3 浅灰微晶六点拖拽抓手（彻底取代易被误认为输入光标的蓝色竖条，直觉传递“可随手拖动的独立贴图”）
        ComPtr<ID2D1SolidColorBrush> gripBrush;
        rt->CreateSolidColorBrush(D2D1::ColorF(0.580f, 0.639f, 0.722f, 0.62f), gripBrush.GetAddressOf());
        if (gripBrush) {
            const float dotR = (std::max)(1.05f, 1.25f * s);
            const float colGap = 4.2f * s;
            const float rowGap = 4.6f * s;
            const float gripLeftX = 9.2f * s;
            const float gripCenterY = effectiveMultiLine ? (22.0f * s) : (fh * 0.5f);
            for (int r = -1; r <= 1; ++r) {
                const float cy = gripCenterY + static_cast<float>(r) * rowGap;
                rt->FillEllipse(D2D1::Ellipse(D2D1::Point2F(gripLeftX, cy), dotR, dotR), gripBrush.Get());
                rt->FillEllipse(D2D1::Ellipse(D2D1::Point2F(gripLeftX + colGap, cy), dotR, dotR), gripBrush.Get());
            }
        }

        // 3. 8px * s 同心微圆角高反差抗融边双层细轮廓（白底贴在纯白网页上也层次清晰，与 Win11 8-DIP DWM 圆角严丝合缝）
        const float borderInset = 0.6f * s;
        const float cornerR = (std::max)(2.0f, 8.0f * s - borderInset);
        ComPtr<ID2D1SolidColorBrush> rimBrush;
        rt->CreateSolidColorBrush(D2D1::ColorF(0.68f, 0.74f, 0.82f, 0.90f), rimBrush.GetAddressOf());
        if (rimBrush) {
            const D2D1_ROUNDED_RECT rimRect = D2D1::RoundedRect(
                D2D1::RectF(borderInset, borderInset, fw - borderInset, fh - borderInset),
                cornerR, cornerR);
            rt->DrawRoundedRectangle(rimRect, rimBrush.Get(), 1.1f * s);
        }

        // 4. 高对比度深邃石墨黑正文渲染 (#0F172A，不强制 CLIP 防泰语/重音顶底声调被削边)
        ComPtr<ID2D1SolidColorBrush> textBrush;
        rt->CreateSolidColorBrush(D2D1::ColorF(0.059f, 0.090f, 0.165f, 0.99f), textBrush.GetAddressOf());
        if (textBrush) {
            rt->DrawTextLayout(
                D2D1::Point2F(padLeft, padTop),
                textLayout.Get(),
                textBrush.Get(),
                D2D1_DRAW_TEXT_OPTIONS_NONE);
        }
    }, result);

    return result;
}

namespace {

cv::Mat renderClipboardTextOrColor(const std::wstring& clipText,
                                   float& outCornerRadius,
                                   std::wstring& outCleanSource,
                                   std::vector<TextCardBlockLayout>& outTextBlocks) {
    outCornerRadius = 0.0f;
    outCleanSource.clear();
    outTextBlocks.clear();
    if (clipText.empty()) return {};

    const float scale = queryActiveMonitorScale();
    cv::Scalar c;
    std::wstring colorLabel;
    if (PinPasteCoordinator::parseColorString(clipText, c, colorLabel)) {
        cv::Mat swatch = PinPasteCoordinator::renderColorSwatch(c, colorLabel, scale);
        if (!swatch.empty()) {
            outCornerRadius = 8.0f * scale;
            outCleanSource = colorLabel;
        }
        return swatch;
    }

    cv::Mat note = PinPasteCoordinator::renderTextCard(clipText, &outTextBlocks, scale);
    if (!note.empty()) {
        outCornerRadius = 8.0f * scale;
        outCleanSource = trimClipboardSourceText(clipText);
    }
    return note;
}

} // namespace

uint64_t PinPasteCoordinator::computeContentFingerprint(const cv::Mat& image, const std::wstring& sourceText) noexcept {
    if (!sourceText.empty()) {
        constexpr uint64_t kFnvOffset = 14695981039346656037ULL;
        constexpr uint64_t kFnvPrime = 1099511628211ULL;
        uint64_t h = kFnvOffset;
        auto mix64 = [&](uint64_t v) noexcept {
            for (int i = 0; i < 8; ++i) {
                h ^= (v & 0xFFu);
                h *= kFnvPrime;
                v >>= 8;
            }
        };
        mix64(0x54585431ULL); // "TXT1"
        mix64(static_cast<uint64_t>(sourceText.size()));
        for (wchar_t ch : sourceText) {
            h ^= static_cast<uint64_t>(static_cast<uint16_t>(ch) & 0xFFu);
            h *= kFnvPrime;
            h ^= static_cast<uint64_t>((static_cast<uint16_t>(ch) >> 8) & 0xFFu);
            h *= kFnvPrime;
        }
        return h;
    }

    return CaptureHistory::computeImageFingerprint(image);
}

PinPasteCoordinator& PinPasteCoordinator::instance() {
    static PinPasteCoordinator coord;
    return coord;
}

void PinPasteCoordinator::reset() {
    std::lock_guard<std::mutex> lock(m_mutex);
    m_reverseIndex = 0;
    m_lastTriggerTime = {};
    m_lastClipboardSeq = 0;
    m_lastHistoryCount = 0;
    m_lastHistoryHeadId = 0;
}

int PinPasteCoordinator::currentReverseIndex() const {
    std::lock_guard<std::mutex> lock(m_mutex);
    return m_reverseIndex;
}

bool PinPasteCoordinator::isSessionActive() const {
    std::lock_guard<std::mutex> lock(m_mutex);
    if (m_lastTriggerTime.time_since_epoch().count() <= 0) return false;
    auto now = std::chrono::steady_clock::now();
    auto elapsed = std::chrono::duration_cast<std::chrono::milliseconds>(now - m_lastTriggerTime).count();
    return elapsed <= m_sessionTimeoutMs;
}

void PinPasteCoordinator::setSessionTimeoutMs(int timeoutMs) {
    std::lock_guard<std::mutex> lock(m_mutex);
    m_sessionTimeoutMs = (std::max)(500, timeoutMs);
}

std::vector<PinPasteCandidate> PinPasteCoordinator::resolveCandidates([[maybe_unused]] DWORD currentSeq, int historyCount) {
    std::vector<PinPasteCandidate> candidates;

    // 1. 探测系统剪贴板中的文本、CF_HDROP 图片文件与图像优先级（当富文本编辑器/Office 将 CF_UNICODETEXT 置于首位且附带预览位图时，优先转为微晶字签卡片；若为 CF_HDROP 图片文件则始终优先贴图）
    const ClipboardContentProbe probe = ClipboardUtils::inspectClipboardContent();

    Tools3000PinMetadata meta{};
    meta.magic = 0;
    std::vector<cv::Mat> clipImages;
    std::vector<std::wstring> clipGifPaths;
    bool clipFromTextOrColor = false;
    float generatedCornerRadius = 0.0f;
    std::wstring generatedSourceText;
    std::vector<TextCardBlockLayout> generatedTextBlocks;

    if (probe.preferTextOverImage && !probe.text.empty()) {
        cv::Mat card = renderClipboardTextOrColor(probe.text, generatedCornerRadius, generatedSourceText, generatedTextBlocks);
        if (!card.empty()) {
            clipImages.push_back(std::move(card));
            clipFromTextOrColor = true;
        }
    }

    if (clipImages.empty() && probe.hasImageDropFiles) {
        auto animGifs = readClipboardAnimatedGifPaths();
        for (auto& gifPath : animGifs) {
            cv::Mat firstFrame = PinGifDecoder::decodeGifFirstFrame(gifPath);
            if (!firstFrame.empty()) {
                clipImages.push_back(std::move(firstFrame));
                clipGifPaths.push_back(std::move(gifPath));
            }
        }
    }

    if (clipImages.empty()) {
        clipImages = ClipboardUtils::readImagesFromClipboard(&meta);
    }

    if (clipImages.empty() && !probe.text.empty()) {
        cv::Mat card = renderClipboardTextOrColor(probe.text, generatedCornerRadius, generatedSourceText, generatedTextBlocks);
        if (!card.empty()) {
            clipImages.push_back(std::move(card));
            clipFromTextOrColor = true;
        }
    }

    // 2. 零解码读取 CaptureHistory[0] 预缓存像素指纹
    auto& history = CaptureHistory::instance();
    const int count = (historyCount >= 0) ? historyCount : history.count();
    uint64_t latestHistoryFp = 0ULL;
    if (count > 0) {
        if (auto latestMeta = history.getMetadata(0); latestMeta.has_value()) {
            latestHistoryFp = latestMeta->contentFingerprint;
        }
    }

    // 检查单图剪贴板是否与 CaptureHistory[0] 像素内容完全一致（用 64-bit 像素指纹精准判重，
    // 绝不因两张不同截图恰好同尺寸而误吞新图；微晶字签/色卡/动图 GIF 绝不与历史截图判重）
    const bool clipboardMatchesHistory0 =
        (clipImages.size() == 1 && !clipFromTextOrColor && clipGifPaths.empty() && latestHistoryFp != 0ULL &&
         computeContentFingerprint(clipImages[0]) == latestHistoryFp);

    // 3. 构造候选列表（支持单图、多选 CF_HDROP 图片文件队列、动画 GIF 与微晶字签/色卡）
    std::unordered_set<uint64_t> seenClipFingerprints;
    if (!clipImages.empty() && !clipboardMatchesHistory0) {
        for (size_t i = 0; i < clipImages.size(); ++i) {
            const cv::Mat& img = clipImages[i];
            if (img.empty()) continue;
            const std::wstring gifPath = (i < clipGifPaths.size()) ? clipGifPaths[i] : std::wstring{};
            const std::wstring fpText = !gifPath.empty()
                ? (L"GIF:" + gifPath)
                : (clipFromTextOrColor ? generatedSourceText : std::wstring{});
            const uint64_t fp = computeContentFingerprint(img, fpText);
            if (fp != 0ULL && !seenClipFingerprints.insert(fp).second) {
                continue;
            }
            PinPasteCandidate clipCand;
            clipCand.image = img;
            clipCand.gifFilePath = gifPath;
            if (i == 0 && !clipFromTextOrColor && gifPath.empty() && meta.magic == 0x54333030 && meta.regionW > 0 && meta.regionH > 0) {
                clipCand.region = CaptureRegion{meta.regionX, meta.regionY, meta.regionW, meta.regionH, meta.cornerRadius};
                clipCand.padX = meta.padX;
                clipCand.padY = meta.padY;
            }
            clipCand.isFromClipboard = true;
            clipCand.isGeneratedCard = clipFromTextOrColor;
            clipCand.cardCornerRadius = generatedCornerRadius;
            clipCand.sourceText = generatedSourceText;
            if (clipFromTextOrColor) {
                clipCand.precomputedTextBlocks = generatedTextBlocks;
            }
            clipCand.contentFingerprint = fp;
            candidates.push_back(std::move(clipCand));
        }
    }

    // 依序推入 CaptureHistory 中的所有截图（从 0 到 count-1，即按保存时间倒序排列）
    for (int i = 0; i < count; ++i) {
        auto entryOpt = history.get(i);
        if (!entryOpt.has_value() || entryOpt->image.empty()) continue;
        const auto& entry = *entryOpt;
        PinPasteCandidate histCand;
        histCand.image = entry.image;
        histCand.region = entry.region;
        histCand.timestamp = entry.timestamp;
        if (entry.region.width > 0 && entry.image.cols > entry.region.width) {
            histCand.padX = (entry.image.cols - entry.region.width) / 2;
        }
        if (entry.region.height > 0 && entry.image.rows > entry.region.height) {
            histCand.padY = (entry.image.rows - entry.region.height) / 2;
        }
        histCand.isFromClipboard = false;
        histCand.contentFingerprint =
            (entry.contentFingerprint != 0ULL) ? entry.contentFingerprint : computeContentFingerprint(entry.image);
        candidates.push_back(std::move(histCand));
    }

    if (candidates.empty() && !clipImages.empty()) {
        const cv::Mat& img = clipImages[0];
        const std::wstring gifPath = !clipGifPaths.empty() ? clipGifPaths[0] : std::wstring{};
        const std::wstring fpText = !gifPath.empty()
            ? (L"GIF:" + gifPath)
            : (clipFromTextOrColor ? generatedSourceText : std::wstring{});
        const uint64_t fp = computeContentFingerprint(img, fpText);
        PinPasteCandidate clipCand;
        clipCand.image = img;
        clipCand.gifFilePath = gifPath;
        clipCand.isFromClipboard = true;
        clipCand.isGeneratedCard = clipFromTextOrColor;
        clipCand.cardCornerRadius = generatedCornerRadius;
        clipCand.sourceText = generatedSourceText;
        if (clipFromTextOrColor) {
            clipCand.precomputedTextBlocks = generatedTextBlocks;
        }
        clipCand.contentFingerprint = fp;
        candidates.push_back(std::move(clipCand));
    }

    return candidates;
}

std::optional<PinPasteDecision> PinPasteCoordinator::stepNext(
    const POINT* fallbackCursor,
    const std::unordered_set<uint64_t>* activeDesktopFingerprints) {
    std::lock_guard<std::mutex> lock(m_mutex);

    auto now = std::chrono::steady_clock::now();
    DWORD currentSeq = GetClipboardSequenceNumber();
    auto& history = CaptureHistory::instance();
    const int historyCount = history.count();
    uint64_t historyHeadId = 0;
    uint64_t latestHistoryFp = 0;
    if (historyCount > 0) {
        // 零磁盘 I/O / 零 PNG 解码直接拿最新条目 ID 与预缓存指纹
        if (auto headMeta = history.getMetadata(0); headMeta.has_value()) {
            historyHeadId = headMeta->id;
            latestHistoryFp = headMeta->contentFingerprint;
        }
    }

    bool sessionValid = false;
    if (m_lastTriggerTime.time_since_epoch().count() > 0) {
        auto elapsed = std::chrono::duration_cast<std::chrono::milliseconds>(now - m_lastTriggerTime).count();
        if (elapsed <= m_sessionTimeoutMs &&
            currentSeq == m_lastClipboardSeq &&
            historyCount == m_lastHistoryCount &&
            historyHeadId == m_lastHistoryHeadId) {
            sessionValid = true;
        }
    }

    if (!sessionValid) {
        m_reverseIndex = 0;
    } else {
        m_reverseIndex++;
    }

    // 惰性候选槽位：历史条目仅携带轻量元数据与预缓存指纹，决出唯一 targetIndex 后才按需解码那 1 张 PNG，
    // 彻底消除每次按 F3 遍历 20 张历史截图同步硬盘读盘 + OpenCV 全图解码造成的 300ms~1500ms 卡顿！
    struct LazySlot {
        bool isFromClipboard = false;
        uint64_t contentFingerprint = 0;
        uint64_t historyEntryId = 0;
        PinPasteCandidate clipCandidate;
    };
    std::vector<LazySlot> slots;
    slots.reserve(static_cast<size_t>(historyCount) + 4u);

    // 1. 解析系统剪贴板候选（不触发任何历史截图磁盘解码）
    const ClipboardContentProbe probe = ClipboardUtils::inspectClipboardContent();
    Tools3000PinMetadata meta{};
    meta.magic = 0;
    std::vector<cv::Mat> clipImages;
    std::vector<std::wstring> clipGifPaths;
    bool clipFromTextOrColor = false;
    float generatedCornerRadius = 0.0f;
    std::wstring generatedSourceText;
    std::vector<TextCardBlockLayout> generatedTextBlocks;

    if (probe.preferTextOverImage && !probe.text.empty()) {
        cv::Mat card = renderClipboardTextOrColor(probe.text, generatedCornerRadius, generatedSourceText, generatedTextBlocks);
        if (!card.empty()) {
            clipImages.push_back(std::move(card));
            clipFromTextOrColor = true;
        }
    }
    if (clipImages.empty() && probe.hasImageDropFiles) {
        auto animGifs = readClipboardAnimatedGifPaths();
        for (auto& gifPath : animGifs) {
            cv::Mat firstFrame = PinGifDecoder::decodeGifFirstFrame(gifPath);
            if (!firstFrame.empty()) {
                clipImages.push_back(std::move(firstFrame));
                clipGifPaths.push_back(std::move(gifPath));
            }
        }
    }
    if (clipImages.empty()) {
        clipImages = ClipboardUtils::readImagesFromClipboard(&meta);
    }
    if (clipImages.empty() && !probe.text.empty()) {
        cv::Mat card = renderClipboardTextOrColor(probe.text, generatedCornerRadius, generatedSourceText, generatedTextBlocks);
        if (!card.empty()) {
            clipImages.push_back(std::move(card));
            clipFromTextOrColor = true;
        }
    }

    const bool clipboardMatchesHistory0 =
        (clipImages.size() == 1 && !clipFromTextOrColor && clipGifPaths.empty() && latestHistoryFp != 0ULL &&
         computeContentFingerprint(clipImages[0]) == latestHistoryFp);

    std::unordered_set<uint64_t> seenClipFingerprints;
    if (!clipImages.empty() && !clipboardMatchesHistory0) {
        for (size_t i = 0; i < clipImages.size(); ++i) {
            const cv::Mat& img = clipImages[i];
            if (img.empty()) continue;
            const std::wstring gifPath = (i < clipGifPaths.size()) ? clipGifPaths[i] : std::wstring{};
            const std::wstring fpText = !gifPath.empty()
                ? (L"GIF:" + gifPath)
                : (clipFromTextOrColor ? generatedSourceText : std::wstring{});
            const uint64_t fp = computeContentFingerprint(img, fpText);
            if (fp != 0ULL && !seenClipFingerprints.insert(fp).second) {
                continue;
            }
            LazySlot slot;
            slot.isFromClipboard = true;
            slot.contentFingerprint = fp;
            slot.clipCandidate.image = img;
            slot.clipCandidate.gifFilePath = gifPath;
            if (i == 0 && !clipFromTextOrColor && gifPath.empty() && meta.magic == 0x54333030 && meta.regionW > 0 && meta.regionH > 0) {
                slot.clipCandidate.region = CaptureRegion{meta.regionX, meta.regionY, meta.regionW, meta.regionH, meta.cornerRadius};
                slot.clipCandidate.padX = meta.padX;
                slot.clipCandidate.padY = meta.padY;
            }
            slot.clipCandidate.isFromClipboard = true;
            slot.clipCandidate.isGeneratedCard = clipFromTextOrColor;
            slot.clipCandidate.cardCornerRadius = generatedCornerRadius;
            slot.clipCandidate.sourceText = generatedSourceText;
            if (clipFromTextOrColor) {
                slot.clipCandidate.precomputedTextBlocks = generatedTextBlocks;
            }
            slot.clipCandidate.contentFingerprint = fp;
            slots.push_back(std::move(slot));
        }
    }

    // 2. 零解码挂载全部历史元数据槽位
    for (int i = 0; i < historyCount; ++i) {
        auto metaOpt = history.getMetadata(i);
        if (!metaOpt.has_value() || metaOpt->id == 0) continue;
        LazySlot slot;
        slot.isFromClipboard = false;
        slot.contentFingerprint = metaOpt->contentFingerprint;
        slot.historyEntryId = metaOpt->id;
        slots.push_back(std::move(slot));
    }

    // 兜底：若历史为空但剪贴板有图（例如历史在判定瞬间被清空）
    if (slots.empty() && !clipImages.empty()) {
        const cv::Mat& img = clipImages[0];
        const std::wstring gifPath = !clipGifPaths.empty() ? clipGifPaths[0] : std::wstring{};
        const std::wstring fpText = !gifPath.empty()
            ? (L"GIF:" + gifPath)
            : (clipFromTextOrColor ? generatedSourceText : std::wstring{});
        const uint64_t fp = computeContentFingerprint(img, fpText);
        LazySlot slot;
        slot.isFromClipboard = true;
        slot.contentFingerprint = fp;
        slot.clipCandidate.image = img;
        slot.clipCandidate.gifFilePath = gifPath;
        slot.clipCandidate.isFromClipboard = true;
        slot.clipCandidate.isGeneratedCard = clipFromTextOrColor;
        slot.clipCandidate.cardCornerRadius = generatedCornerRadius;
        slot.clipCandidate.sourceText = generatedSourceText;
        if (clipFromTextOrColor) {
            slot.clipCandidate.precomputedTextBlocks = generatedTextBlocks;
        }
        slot.clipCandidate.contentFingerprint = fp;
        slots.push_back(std::move(slot));
    }

    if (slots.empty()) {
        LOG_INFO("PinPasteCoordinator: 剪贴板与历史记录中无可贴内容");
        m_reverseIndex = 0;
        return std::nullopt;
    }

    const int totalCandidates = static_cast<int>(slots.size());
    int targetIndex = m_reverseIndex % totalCandidates;
    bool alreadyVisibleOnDesktop = false;

    // 剪贴板新鲜复制最高优先契约：
    // 若用户刚刚更新了系统剪贴板（如在贴图上加完波浪线后按 Ctrl+C / 点复制），紧接着按 F3 时
    // 必须 100% 优先贴出刚复制的新剪贴板内容（与粘贴到微信的结果完全一致），绝不可跳过它翻出历史里的旧图！
    const bool freshClipboardExplicitCopy =
        (targetIndex == 0 && slots[0].isFromClipboard && currentSeq != m_lastClipboardSeq);

    // 真实桌面防重复套娃机制：仅用预缓存 64-bit 指纹 O(1) 跳过重复项，0 磁盘读取！
    if (!freshClipboardExplicitCopy && activeDesktopFingerprints && !activeDesktopFingerprints->empty()) {
        auto isAlreadyVisible = [&](int idx) -> bool {
            const uint64_t fp = slots[static_cast<size_t>(idx)].contentFingerprint;
            return fp != 0ULL && activeDesktopFingerprints->find(fp) != activeDesktopFingerprints->end();
        };

        int chosen = -1;
        for (int offset = 0; offset < totalCandidates; ++offset) {
            const int probeIdx = (targetIndex + offset) % totalCandidates;
            if (!isAlreadyVisible(probeIdx)) {
                chosen = probeIdx;
                break;
            }
        }
        if (chosen >= 0) {
            targetIndex = chosen;
            m_reverseIndex = chosen;
        } else {
            alreadyVisibleOnDesktop = true;
            targetIndex = 0;
            m_reverseIndex = 0;
        }
    }

    // 3. 按需水合最终唯一选中的那 1 个候选（历史条目文件若已外部缺失则自动顺延寻找下一个可读槽位）
    auto materializeSlot = [&](int idx) -> std::optional<PinPasteCandidate> {
        const auto& slot = slots[static_cast<size_t>(idx)];
        if (slot.isFromClipboard) {
            if (slot.clipCandidate.image.empty()) return std::nullopt;
            return slot.clipCandidate;
        }
        auto entryOpt = history.getById(slot.historyEntryId);
        if (!entryOpt.has_value() || entryOpt->image.empty()) {
            return std::nullopt;
        }
        const auto& entry = *entryOpt;
        PinPasteCandidate histCand;
        histCand.image = entry.image;
        histCand.region = entry.region;
        histCand.timestamp = entry.timestamp;
        if (entry.region.width > 0 && entry.image.cols > entry.region.width) {
            histCand.padX = (entry.image.cols - entry.region.width) / 2;
        }
        if (entry.region.height > 0 && entry.image.rows > entry.region.height) {
            histCand.padY = (entry.image.rows - entry.region.height) / 2;
        }
        histCand.isFromClipboard = false;
        histCand.contentFingerprint =
            (entry.contentFingerprint != 0ULL) ? entry.contentFingerprint : computeContentFingerprint(entry.image);
        return histCand;
    };

    std::optional<PinPasteCandidate> candidateOpt;
    for (int offset = 0; offset < totalCandidates; ++offset) {
        const int tryIdx = (targetIndex + offset) % totalCandidates;
        candidateOpt = materializeSlot(tryIdx);
        if (candidateOpt.has_value()) {
            targetIndex = tryIdx;
            break;
        }
    }

    // 极端兜底：如果历史磁盘文件全部被外部手动清空且剪贴板仍有原图
    if (!candidateOpt.has_value() && !clipImages.empty() && !clipImages[0].empty()) {
        const std::wstring gifPath = !clipGifPaths.empty() ? clipGifPaths[0] : std::wstring{};
        const std::wstring fpText = !gifPath.empty()
            ? (L"GIF:" + gifPath)
            : (clipFromTextOrColor ? generatedSourceText : std::wstring{});
        PinPasteCandidate fallback;
        fallback.image = clipImages[0];
        fallback.gifFilePath = gifPath;
        fallback.isFromClipboard = true;
        fallback.isGeneratedCard = clipFromTextOrColor;
        fallback.cardCornerRadius = generatedCornerRadius;
        fallback.sourceText = generatedSourceText;
        if (clipFromTextOrColor) {
            fallback.precomputedTextBlocks = generatedTextBlocks;
        }
        fallback.contentFingerprint = computeContentFingerprint(clipImages[0], fpText);
        candidateOpt = std::move(fallback);
        targetIndex = 0;
    }

    if (!candidateOpt.has_value()) {
        LOG_INFO("PinPasteCoordinator: 剪贴板与历史记录中无可贴内容");
        m_reverseIndex = 0;
        return std::nullopt;
    }

    const PinPasteCandidate& candidate = *candidateOpt;

    POINT cursor{};
    if (fallbackCursor) {
        cursor = *fallbackCursor;
    } else {
        GetCursorPos(&cursor);
    }

    HMONITOR mon = MonitorFromPoint(cursor, MONITOR_DEFAULTTONEAREST);
    RECT work = tools3000::core::dpi::workArea(mon);
    const float monScale = tools3000::core::WinUtils::getUiScaleForMonitor(mon);

    int minVx = GetSystemMetrics(SM_XVIRTUALSCREEN);
    int minVy = GetSystemMetrics(SM_YVIRTUALSCREEN);
    int maxVw = GetSystemMetrics(SM_CXVIRTUALSCREEN);
    int maxVh = GetSystemMetrics(SM_CYVIRTUALSCREEN);
    RECT vScreen{minVx, minVy, minVx + maxVw, minVy + maxVh};

    PinSpawnInput input;
    input.imageWidth = candidate.image.cols;
    input.imageHeight = candidate.image.rows;
    input.padX = candidate.padX;
    input.padY = candidate.padY;
    input.cursor = cursor;
    input.workArea = work;
    input.virtualScreen = vScreen;
    input.stackVerticallyOnIntersect = candidate.isGeneratedCard;
    input.stackGap = tools3000::core::dpi::scaleMetric(8, monScale);

    if (!candidate.isGeneratedCard && candidate.region.width > 0 && candidate.region.height > 0) {
        input.preferredRegion = PinSpawnRegion{
            candidate.region.x, candidate.region.y,
            candidate.region.width, candidate.region.height
        };
    }

    // 动态探测当前虚拟桌面所有现有活跃贴图窗口，用于阶梯避让或微晶便签栈垂直排布（隔离其他虚拟桌面窗口）
    HWND hExisting = nullptr;
    while ((hExisting = FindWindowExW(nullptr, hExisting, L"Tools3000_PinWindow", nullptr)) != nullptr) {
        if (tools3000::core::WinUtils::isWindowVisibleOnCurrentDesktop(hExisting)) {
            RECT rc{};
            GetWindowRect(hExisting, &rc);
            input.existingPins.push_back(rc);
        }
    }

    POINT spawnPos = PinSpawnCalculator::calculate(input);

    PinPasteDecision decision;
    decision.candidate = candidate;
    decision.spawnPos = spawnPos;
    decision.reverseIndex = m_reverseIndex;
    decision.targetIndex = targetIndex;
    decision.totalCount = totalCandidates;
    decision.isLooped = (m_reverseIndex > 0 && targetIndex == 0);
    decision.alreadyVisibleOnDesktop = alreadyVisibleOnDesktop;

    m_lastTriggerTime = now;
    m_lastClipboardSeq = currentSeq;
    m_lastHistoryCount = historyCount;
    m_lastHistoryHeadId = historyHeadId;

    LOG_INFO("PinPasteCoordinator: 贴出历史条目 [{}/{}], 尺寸={}x{}, 坐标=({}, {})",
             targetIndex + 1, totalCandidates, candidate.image.cols, candidate.image.rows, spawnPos.x, spawnPos.y);

    return decision;
}

} // namespace tools3000::capture

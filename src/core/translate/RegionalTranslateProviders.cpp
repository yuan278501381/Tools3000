// ─────────────────────────────────────────────────────────────────────────────
// RegionalTranslateProviders.cpp — 5 大传统/专业机翻适配器与 16 语种映射实现
// ─────────────────────────────────────────────────────────────────────────────

#include "core/translate/RegionalTranslateProviders.h"

#include "core/logger/Logger.h"
#include "core/translate/TranslateCrypto.h"
#include "core/utils/WinUtils.h"

#include <windows.h>
#include <winhttp.h>

#include <nlohmann/json.hpp>

#include <algorithm>
#include <chrono>
#include <cctype>
#include <cstring>
#include <memory>
#include <thread>
#include <unordered_map>

namespace tools3000::core::translate {

namespace {

using json = nlohmann::json;

constexpr const wchar_t* kRegionalApiUserAgent = L"Tools3000/1.4";
constexpr const char* kTencentTmtService = "tmt";
constexpr const char* kTencentTmtVersion = "2018-03-21";
constexpr const char* kVolcTranslateService = "translate";
constexpr const char* kVolcTranslateVersion = "2020-06-01";
constexpr const char* kVolcTranslateAction = "TranslateText";
constexpr const char* kAzureApiVersion = "3.0";
constexpr int kRegionalRetryDelayMs = 600;
constexpr int kRegionalRetrySliceMs = 50;

std::string trimAscii(std::string_view sv) {
    size_t start = 0;
    while (start < sv.size() && std::isspace(static_cast<unsigned char>(sv[start]))) ++start;
    size_t end = sv.size();
    while (end > start && std::isspace(static_cast<unsigned char>(sv[end - 1]))) --end;
    return std::string(sv.substr(start, end - start));
}

std::string toLowerAscii(std::string_view sv) {
    std::string out(sv);
    std::transform(out.begin(), out.end(), out.begin(), [](unsigned char c) {
        return static_cast<char>(std::tolower(c));
    });
    return out;
}

bool startsWithNoCase(std::string_view text, std::string_view prefix) noexcept {
    if (text.size() < prefix.size()) return false;
    for (size_t i = 0; i < prefix.size(); ++i) {
        if (std::tolower(static_cast<unsigned char>(text[i])) !=
            std::tolower(static_cast<unsigned char>(prefix[i]))) {
            return false;
        }
    }
    return true;
}

bool hasControlChars(std::string_view sv) noexcept {
    for (unsigned char c : sv) {
        if (c < 0x20u || c == 0x7Fu) return true;
    }
    return false;
}

bool isLoopbackHostLower(std::string_view hostLower) noexcept {
    return hostLower == "localhost" || hostLower == "127.0.0.1" || hostLower == "::1" || hostLower == "[::1]";
}

bool isBlockedSsrfHostLower(std::string_view hostLower) noexcept {
    if (hostLower.empty()) return true;
    if (hostLower == "0.0.0.0" || hostLower == "metadata.google.internal" ||
        hostLower == "metadata" || hostLower == "169.254.169.254") {
        return true;
    }
    if (hostLower.rfind("169.254.", 0) == 0) return true;
    if (hostLower.rfind("fe80:", 0) == 0 || hostLower.rfind("[fe80:", 0) == 0) return true;
    return false;
}

std::string canonicalizeBaseLang(std::string_view raw) {
    std::string low = toLowerAscii(trimAscii(raw));
    std::replace(low.begin(), low.end(), '_', '-');
    if (low.empty() || low == "auto") return "auto";
    if (low == "zh" || low == "zh-cn" || low == "zh-hans" || low == "zh-sg") return "zh-CN";
    if (low == "zh-tw" || low == "zh-hant" || low == "zh-hk" || low == "zh-mo") return "zh-TW";
    if (low == "en" || low == "en-us" || low == "en-gb") return "en";
    if (low == "ja" || low == "ja-jp" || low == "jp") return "ja";
    if (low == "ko" || low == "ko-kr" || low == "kor") return "ko";
    if (low == "fr" || low == "fr-fr" || low == "fr-ca" || low == "fra") return "fr";
    if (low == "de" || low == "de-de" || low == "de-at" || low == "de-ch") return "de";
    if (low == "es" || low == "es-es" || low == "es-419" || low == "es-mx" || low == "spa") return "es";
    if (low == "ru" || low == "ru-ru") return "ru";
    if (low == "pt" || low == "pt-br" || low == "pt-pt") return "pt-BR";
    if (low == "it" || low == "it-it" || low == "it-ch") return "it";
    if (low == "vi" || low == "vi-vn" || low == "vie") return "vi";
    if (low == "id" || low == "id-id" || low == "in" || low == "in-id") return "id";
    if (low == "ar" || low == "ar-sa" || low == "ar-eg" || low == "ar-ae" || low == "ara") return "ar";
    if (low == "pl" || low == "pl-pl") return "pl";
    if (low == "tr" || low == "tr-tr") return "tr";
    return trimAscii(raw);
}

struct ParsedEndpoint {
    bool valid = false;
    bool isHttps = true;
    INTERNET_PORT port = INTERNET_DEFAULT_HTTPS_PORT;
    std::wstring hostW;
    std::string hostLower;
    std::string hostHeaderValue;
    std::string canonicalPath;
    std::string query;
    std::wstring pathAndQueryW;
};

ParsedEndpoint crackEndpoint(std::string_view rawUrl) {
    ParsedEndpoint res{};
    const std::string trimmed = trimAscii(rawUrl);
    if (trimmed.empty() || hasControlChars(trimmed)) return res;

    const std::wstring wUrl = WinUtils::utf8ToWstring(trimmed);
    if (wUrl.empty()) return res;

    URL_COMPONENTS uc{};
    uc.dwStructSize = sizeof(uc);
    uc.dwHostNameLength = static_cast<DWORD>(-1);
    uc.dwUserNameLength = static_cast<DWORD>(-1);
    uc.dwPasswordLength = static_cast<DWORD>(-1);
    uc.dwUrlPathLength = static_cast<DWORD>(-1);
    uc.dwExtraInfoLength = static_cast<DWORD>(-1);

    if (!WinHttpCrackUrl(wUrl.c_str(), static_cast<DWORD>(wUrl.size()), 0, &uc)) {
        return res;
    }
    if (uc.nScheme != INTERNET_SCHEME_HTTPS && uc.nScheme != INTERNET_SCHEME_HTTP) {
        return res;
    }
    // 禁止 URL 携带 userinfo (user:pass@host) 防止欺骗性跳转与凭据泄漏
    if (uc.dwUserNameLength > 0 || uc.dwPasswordLength > 0) {
        return res;
    }
    if (!uc.lpszHostName || uc.dwHostNameLength == 0) {
        return res;
    }

    res.valid = true;
    res.isHttps = (uc.nScheme == INTERNET_SCHEME_HTTPS);
    res.port = uc.nPort;
    res.hostW.assign(uc.lpszHostName, uc.dwHostNameLength);
    res.hostLower = toLowerAscii(WinUtils::wstringToUtf8(res.hostW));

    const bool defaultPort = (res.isHttps && res.port == INTERNET_DEFAULT_HTTPS_PORT) ||
                             (!res.isHttps && res.port == INTERNET_DEFAULT_HTTP_PORT);
    res.hostHeaderValue = defaultPort
        ? res.hostLower
        : (res.hostLower + ":" + std::to_string(res.port));

    if (uc.lpszUrlPath && uc.dwUrlPathLength > 0) {
        res.canonicalPath = WinUtils::wstringToUtf8(std::wstring(uc.lpszUrlPath, uc.dwUrlPathLength));
    } else {
        res.canonicalPath = "/";
    }
    if (uc.lpszExtraInfo && uc.dwExtraInfoLength > 0) {
        std::string extra = WinUtils::wstringToUtf8(std::wstring(uc.lpszExtraInfo, uc.dwExtraInfoLength));
        if (!extra.empty() && extra.front() == '?') {
            res.query = extra.substr(1u);
        } else {
            res.query = std::move(extra);
        }
    }

    std::wstring pathW = (uc.lpszUrlPath && uc.dwUrlPathLength > 0)
        ? std::wstring(uc.lpszUrlPath, uc.dwUrlPathLength)
        : std::wstring(L"/");
    if (uc.lpszExtraInfo && uc.dwExtraInfoLength > 0) {
        pathW.append(uc.lpszExtraInfo, uc.dwExtraInfoLength);
    }
    res.pathAndQueryW = std::move(pathW);
    return res;
}

std::string flattenSingleLine(std::string_view s) {
    std::string out;
    out.reserve(s.size());
    bool prevSpace = false;
    for (unsigned char c : s) {
        if (c == '\r' || c == '\n') {
            if (!out.empty() && !prevSpace) {
                out.push_back(' ');
                prevSpace = true;
            }
        } else {
            out.push_back(static_cast<char>(c));
            prevSpace = (c == ' ' || c == '\t');
        }
    }
    return trimAscii(out);
}

std::vector<std::string> splitLinesNonEmpty(std::string_view mergedOut) {
    std::vector<std::string> lines;
    size_t pos = 0;
    while (pos <= mergedOut.size()) {
        const size_t nl = mergedOut.find('\n', pos);
        const std::string_view seg = (nl == std::string_view::npos)
            ? mergedOut.substr(pos)
            : mergedOut.substr(pos, nl - pos);
        std::string cleaned = trimAscii(seg);
        if (!cleaned.empty()) {
            lines.push_back(std::move(cleaned));
        }
        if (nl == std::string_view::npos) break;
        pos = nl + 1u;
    }
    return lines;
}

size_t countUtf8CodepointsFast(std::string_view utf8) noexcept {
    size_t count = 0;
    for (unsigned char c : utf8) {
        if ((c & 0xC0u) != 0x80u) {
            ++count;
        }
    }
    return count;
}

std::vector<std::pair<size_t, size_t>> splitIntoBatches(
    const std::vector<std::string>& texts,
    size_t maxCharsPerBatch,
    size_t maxItemsPerBatch) {
    std::vector<std::pair<size_t, size_t>> ranges;
    size_t start = 0;
    while (start < texts.size()) {
        size_t chars = 0;
        size_t end = start;
        while (end < texts.size()) {
            const size_t nextChars = chars + countUtf8CodepointsFast(texts[end]) + 16u;
            if (end > start && (nextChars > maxCharsPerBatch || (end - start) >= maxItemsPerBatch)) {
                break;
            }
            chars = nextChars;
            ++end;
        }
        ranges.emplace_back(start, end);
        start = end;
    }
    return ranges;
}

int64_t unixNowSeconds() noexcept {
    return static_cast<int64_t>(std::chrono::duration_cast<std::chrono::seconds>(
        std::chrono::system_clock::now().time_since_epoch()).count());
}

bool sleepCancelAwareMs(int totalMs, const std::atomic<bool>* cancelFlag) noexcept {
    int elapsed = 0;
    while (elapsed < totalMs) {
        if (cancelFlag && cancelFlag->load(std::memory_order_acquire)) {
            return false;
        }
        const int step = (std::min)(kRegionalRetrySliceMs, totalMs - elapsed);
        std::this_thread::sleep_for(std::chrono::milliseconds(step));
        elapsed += step;
    }
    return !(cancelFlag && cancelFlag->load(std::memory_order_acquire));
}

RegionalHttpResponse sendWithSingleTransientRetry(
    const RegionalHttpRequest& req,
    const RegionalHttpExecutor& executor,
    const std::atomic<bool>* cancelFlag) {
    RegionalHttpResponse resp{};
    for (int attempt = 0; attempt < 2; ++attempt) {
        resp = executor(req, cancelFlag);
        if (resp.cancelled) return resp;
        const bool retryable =
            (!resp.transportOk && resp.win32Error == ERROR_WINHTTP_TIMEOUT) ||
            (resp.transportOk && (resp.statusCode == 429 || resp.statusCode == 502 ||
                                  resp.statusCode == 503 || resp.statusCode == 504));
        if (retryable && attempt == 0) {
            if (!sleepCancelAwareMs(kRegionalRetryDelayMs, cancelFlag)) {
                resp.cancelled = true;
                return resp;
            }
            continue;
        }
        break;
    }
    return resp;
}

bool resolveEffectiveUrl(
    std::string_view customBaseUrl,
    std::string_view defaultUrl,
    std::string& outUrl) {
    const std::string chosen = trimAscii(customBaseUrl).empty()
        ? std::string(defaultUrl)
        : trimAscii(customBaseUrl);
    return RegionalTranslateProviders::validateSafeEndpointUrl(chosen, /*allowLoopbackHttp=*/true, outUrl);
}

std::string buildAzureFullUrl(
    std::string_view baseUrl,
    std::string_view srcCode,
    std::string_view dstCode) {
    std::string url(baseUrl);
    while (!url.empty() && url.back() == '/') {
        url.pop_back();
    }
    // 兼容用户只填根域名 https://api.cognitive.microsofttranslator.com 的场景
    const ParsedEndpoint ep = crackEndpoint(url);
    if (ep.valid && (ep.canonicalPath == "/" || ep.canonicalPath.empty())) {
        url += "/translate";
    }
    const char sep = (url.find('?') == std::string::npos) ? '?' : '&';
    if (url.find("api-version=") == std::string::npos) {
        url.push_back(sep);
        url += "api-version=";
        url += kAzureApiVersion;
    }
    url += "&to=" + RegionalTranslateProviders::percentEncodeUtf8(dstCode);
    if (!srcCode.empty() && srcCode != "auto") {
        url += "&from=" + RegionalTranslateProviders::percentEncodeUtf8(srcCode);
    }
    return url;
}

std::string buildVolcFullUrl(std::string_view baseUrl) {
    std::string url(baseUrl);
    while (!url.empty() && url.back() == '/') {
        url.pop_back();
    }
    const size_t qPos = url.find('?');
    if (qPos != std::string::npos) {
        url = url.substr(0, qPos);
    }
    url += "/?Action=" + std::string(kVolcTranslateAction) + "&Version=" + std::string(kVolcTranslateVersion);
    return url;
}

std::string mapHttpErrorCode(uint32_t statusCode) {
    if (statusCode == 401 || statusCode == 403) return "auth_failed";
    if (statusCode == 429) return "rate_limited";
    return "http_error";
}

// ── 多态区域机翻策略接口 ─────────────────────────────────────────────────────

class IRegionalAdapter {
public:
    virtual ~IRegionalAdapter() = default;
    virtual const char* id() const noexcept = 0;
    virtual TranslationBatchResult translate(
        const std::vector<std::string>& texts,
        const std::string& effectiveSourceLang,
        const std::string& effectiveTargetLang,
        const TranslationProfile& profile,
        int timeoutMs,
        const std::atomic<bool>* cancelFlag,
        const RegionalHttpExecutor& executor) const = 0;
};

class NiuTransAdapter final : public IRegionalAdapter {
public:
    const char* id() const noexcept override { return TranslationConstants::kProviderNiuTrans; }

    TranslationBatchResult translate(
        const std::vector<std::string>& texts,
        const std::string& effectiveSourceLang,
        const std::string& effectiveTargetLang,
        const TranslationProfile& profile,
        int timeoutMs,
        const std::atomic<bool>* cancelFlag,
        const RegionalHttpExecutor& executor) const override {
        TranslationBatchResult out{};
        out.providerUsed = id();
        out.effectiveTargetLang = effectiveTargetLang;
        out.translations.resize(texts.size());

        auto translateSingle = [&](std::string_view srcText, std::string& outDst,
                                   std::string& outDet, std::string& errCode,
                                   std::string& errDetail) -> bool {
            RegionalHttpRequest req{};
            if (!RegionalTranslateProviders::buildNiuTransRequest(
                    srcText, effectiveSourceLang, effectiveTargetLang, profile, timeoutMs,
                    req, errCode, errDetail)) {
                return false;
            }
            const RegionalHttpResponse http = sendWithSingleTransientRetry(req, executor, cancelFlag);
            if (http.cancelled) {
                errCode = "cancelled";
                return false;
            }
            if (!http.transportOk) {
                errCode = "network";
                errDetail = "winhttp_error=" + std::to_string(http.win32Error);
                return false;
            }
            if (http.statusCode < 200 || http.statusCode >= 300) {
                errCode = mapHttpErrorCode(http.statusCode);
                errDetail = "niutrans_http_" + std::to_string(http.statusCode);
                return false;
            }
            return RegionalTranslateProviders::parseNiuTransResponse(
                http.body, outDst, outDet, errCode, errDetail);
        };

        const auto batches = splitIntoBatches(texts, 900u, 12u);
        for (const auto& [beginIdx, endIdx] : batches) {
            if (cancelFlag && cancelFlag->load(std::memory_order_acquire)) {
                out.errorCode = "cancelled";
                return out;
            }
            const size_t count = endIdx - beginIdx;
            if (count == 1u) {
                std::string dst, det;
                if (!translateSingle(texts[beginIdx], dst, det, out.errorCode, out.errorDetail)) {
                    return out;
                }
                if (out.detectedSourceLang.empty() && !det.empty()) out.detectedSourceLang = std::move(det);
                out.translations[beginIdx] = std::move(dst);
                continue;
            }

            std::string merged;
            for (size_t i = beginIdx; i < endIdx; ++i) {
                if (i > beginIdx) merged.push_back('\n');
                merged += flattenSingleLine(texts[i]);
            }
            std::string mergedDst, det;
            if (!translateSingle(merged, mergedDst, det, out.errorCode, out.errorDetail)) {
                return out;
            }
            if (out.detectedSourceLang.empty() && !det.empty()) out.detectedSourceLang = std::move(det);

            const auto parts = splitLinesNonEmpty(mergedDst);
            if (parts.size() == count) {
                for (size_t i = 0; i < count; ++i) {
                    out.translations[beginIdx + i] = parts[i];
                }
            } else if (count <= 3u) {
                for (size_t i = beginIdx; i < endIdx; ++i) {
                    std::string singleDst, singleDet;
                    if (!translateSingle(texts[i], singleDst, singleDet, out.errorCode, out.errorDetail)) {
                        return out;
                    }
                    out.translations[i] = std::move(singleDst);
                }
            } else {
                out.errorCode = "invalid_response";
                out.errorDetail = "niutrans_line_mismatch";
                return out;
            }
        }
        out.success = true;
        return out;
    }
};

class BaiduAdapter final : public IRegionalAdapter {
public:
    const char* id() const noexcept override { return TranslationConstants::kProviderBaidu; }

    TranslationBatchResult translate(
        const std::vector<std::string>& texts,
        const std::string& effectiveSourceLang,
        const std::string& effectiveTargetLang,
        const TranslationProfile& profile,
        int timeoutMs,
        const std::atomic<bool>* cancelFlag,
        const RegionalHttpExecutor& executor) const override {
        TranslationBatchResult out{};
        out.providerUsed = id();
        out.effectiveTargetLang = effectiveTargetLang;
        out.translations.resize(texts.size());

        auto translateJoined = [&](std::string_view q, std::vector<std::string>& dstLines,
                                   std::string& det, std::string& errCode,
                                   std::string& errDetail) -> bool {
            const std::string salt = TranslateCrypto::generateRandomSalt();
            RegionalHttpRequest req{};
            if (!RegionalTranslateProviders::buildBaiduRequest(
                    q, effectiveSourceLang, effectiveTargetLang, profile, salt, timeoutMs,
                    req, errCode, errDetail)) {
                return false;
            }
            const RegionalHttpResponse http = sendWithSingleTransientRetry(req, executor, cancelFlag);
            if (http.cancelled) {
                errCode = "cancelled";
                return false;
            }
            if (!http.transportOk) {
                errCode = "network";
                errDetail = "winhttp_error=" + std::to_string(http.win32Error);
                return false;
            }
            if (http.statusCode < 200 || http.statusCode >= 300) {
                errCode = mapHttpErrorCode(http.statusCode);
                errDetail = "baidu_http_" + std::to_string(http.statusCode);
                return false;
            }
            return RegionalTranslateProviders::parseBaiduResponse(
                http.body, dstLines, det, errCode, errDetail);
        };

        const auto batches = splitIntoBatches(texts, 1800u, 16u);
        for (const auto& [beginIdx, endIdx] : batches) {
            if (cancelFlag && cancelFlag->load(std::memory_order_acquire)) {
                out.errorCode = "cancelled";
                return out;
            }
            const size_t count = endIdx - beginIdx;
            if (count == 1u) {
                std::vector<std::string> dstLines;
                std::string det;
                if (!translateJoined(texts[beginIdx], dstLines, det, out.errorCode, out.errorDetail)) {
                    return out;
                }
                if (out.detectedSourceLang.empty() && !det.empty()) out.detectedSourceLang = std::move(det);
                std::string merged;
                for (size_t i = 0; i < dstLines.size(); ++i) {
                    if (i > 0u) merged.push_back('\n');
                    merged += dstLines[i];
                }
                out.translations[beginIdx] = std::move(merged);
                continue;
            }

            std::string query;
            for (size_t i = beginIdx; i < endIdx; ++i) {
                if (i > beginIdx) query.push_back('\n');
                query += flattenSingleLine(texts[i]);
            }
            std::vector<std::string> dstLines;
            std::string det;
            if (!translateJoined(query, dstLines, det, out.errorCode, out.errorDetail)) {
                return out;
            }
            if (out.detectedSourceLang.empty() && !det.empty()) out.detectedSourceLang = std::move(det);

            if (dstLines.size() == count) {
                for (size_t i = 0; i < count; ++i) {
                    out.translations[beginIdx + i] = std::move(dstLines[i]);
                }
            } else if (count <= 3u) {
                for (size_t i = beginIdx; i < endIdx; ++i) {
                    std::vector<std::string> singleLines;
                    std::string singleDet;
                    if (!translateJoined(texts[i], singleLines, singleDet, out.errorCode, out.errorDetail)) {
                        return out;
                    }
                    std::string joined;
                    for (size_t k = 0; k < singleLines.size(); ++k) {
                        if (k > 0u) joined.push_back('\n');
                        joined += singleLines[k];
                    }
                    out.translations[i] = std::move(joined);
                }
            } else {
                out.errorCode = "invalid_response";
                out.errorDetail = "baidu_line_mismatch";
                return out;
            }
        }
        out.success = true;
        return out;
    }
};

class TencentTmtAdapter final : public IRegionalAdapter {
public:
    const char* id() const noexcept override { return TranslationConstants::kProviderTencentTmt; }

    TranslationBatchResult translate(
        const std::vector<std::string>& texts,
        const std::string& effectiveSourceLang,
        const std::string& effectiveTargetLang,
        const TranslationProfile& profile,
        int timeoutMs,
        const std::atomic<bool>* cancelFlag,
        const RegionalHttpExecutor& executor) const override {
        TranslationBatchResult out{};
        out.providerUsed = id();
        out.effectiveTargetLang = effectiveTargetLang;
        out.translations.resize(texts.size());

        const auto batches = splitIntoBatches(texts, 2000u, 20u);
        for (const auto& [beginIdx, endIdx] : batches) {
            if (cancelFlag && cancelFlag->load(std::memory_order_acquire)) {
                out.errorCode = "cancelled";
                return out;
            }
            std::vector<std::string> slice(texts.begin() + beginIdx, texts.begin() + endIdx);
            RegionalHttpRequest req{};
            if (!RegionalTranslateProviders::buildTencentTmtRequest(
                    slice, effectiveSourceLang, effectiveTargetLang, profile,
                    unixNowSeconds(), timeoutMs, req, out.errorCode, out.errorDetail)) {
                return out;
            }
            const RegionalHttpResponse http = sendWithSingleTransientRetry(req, executor, cancelFlag);
            if (http.cancelled) {
                out.errorCode = "cancelled";
                return out;
            }
            if (!http.transportOk) {
                out.errorCode = "network";
                out.errorDetail = "winhttp_error=" + std::to_string(http.win32Error);
                return out;
            }
            if (http.statusCode < 200 || http.statusCode >= 300) {
                out.errorCode = mapHttpErrorCode(http.statusCode);
                out.errorDetail = "tencent_tmt_http_" + std::to_string(http.statusCode);
                return out;
            }
            std::vector<std::string> chunk;
            std::string det;
            if (!RegionalTranslateProviders::parseTencentTmtResponse(
                    http.body, slice.size(), chunk, det, out.errorCode, out.errorDetail)) {
                return out;
            }
            if (out.detectedSourceLang.empty() && !det.empty()) out.detectedSourceLang = std::move(det);
            for (size_t i = 0; i < chunk.size(); ++i) {
                out.translations[beginIdx + i] = std::move(chunk[i]);
            }
        }
        out.success = true;
        return out;
    }
};

class VolcTranslateAdapter final : public IRegionalAdapter {
public:
    const char* id() const noexcept override { return TranslationConstants::kProviderVolcTranslate; }

    TranslationBatchResult translate(
        const std::vector<std::string>& texts,
        const std::string& effectiveSourceLang,
        const std::string& effectiveTargetLang,
        const TranslationProfile& profile,
        int timeoutMs,
        const std::atomic<bool>* cancelFlag,
        const RegionalHttpExecutor& executor) const override {
        TranslationBatchResult out{};
        out.providerUsed = id();
        out.effectiveTargetLang = effectiveTargetLang;
        out.translations.resize(texts.size());

        const auto batches = splitIntoBatches(texts, 4500u, 16u);
        for (const auto& [beginIdx, endIdx] : batches) {
            if (cancelFlag && cancelFlag->load(std::memory_order_acquire)) {
                out.errorCode = "cancelled";
                return out;
            }
            std::vector<std::string> slice(texts.begin() + beginIdx, texts.begin() + endIdx);
            RegionalHttpRequest req{};
            if (!RegionalTranslateProviders::buildVolcTranslateRequest(
                    slice, effectiveSourceLang, effectiveTargetLang, profile,
                    unixNowSeconds(), timeoutMs, req, out.errorCode, out.errorDetail)) {
                return out;
            }
            const RegionalHttpResponse http = sendWithSingleTransientRetry(req, executor, cancelFlag);
            if (http.cancelled) {
                out.errorCode = "cancelled";
                return out;
            }
            if (!http.transportOk) {
                out.errorCode = "network";
                out.errorDetail = "winhttp_error=" + std::to_string(http.win32Error);
                return out;
            }
            if (http.statusCode < 200 || http.statusCode >= 300) {
                out.errorCode = mapHttpErrorCode(http.statusCode);
                out.errorDetail = "volc_http_" + std::to_string(http.statusCode);
                return out;
            }
            std::vector<std::string> chunk;
            std::string det;
            if (!RegionalTranslateProviders::parseVolcTranslateResponse(
                    http.body, slice.size(), chunk, det, out.errorCode, out.errorDetail)) {
                return out;
            }
            if (out.detectedSourceLang.empty() && !det.empty()) out.detectedSourceLang = std::move(det);
            for (size_t i = 0; i < chunk.size(); ++i) {
                out.translations[beginIdx + i] = std::move(chunk[i]);
            }
        }
        out.success = true;
        return out;
    }
};

class AzureTranslatorAdapter final : public IRegionalAdapter {
public:
    const char* id() const noexcept override { return TranslationConstants::kProviderAzureTranslator; }

    TranslationBatchResult translate(
        const std::vector<std::string>& texts,
        const std::string& effectiveSourceLang,
        const std::string& effectiveTargetLang,
        const TranslationProfile& profile,
        int timeoutMs,
        const std::atomic<bool>* cancelFlag,
        const RegionalHttpExecutor& executor) const override {
        TranslationBatchResult out{};
        out.providerUsed = id();
        out.effectiveTargetLang = effectiveTargetLang;
        out.translations.resize(texts.size());

        const auto batches = splitIntoBatches(texts, 16000u, 40u);
        for (const auto& [beginIdx, endIdx] : batches) {
            if (cancelFlag && cancelFlag->load(std::memory_order_acquire)) {
                out.errorCode = "cancelled";
                return out;
            }
            std::vector<std::string> slice(texts.begin() + beginIdx, texts.begin() + endIdx);
            RegionalHttpRequest req{};
            if (!RegionalTranslateProviders::buildAzureTranslatorRequest(
                    slice, effectiveSourceLang, effectiveTargetLang, profile,
                    timeoutMs, req, out.errorCode, out.errorDetail)) {
                return out;
            }
            const RegionalHttpResponse http = sendWithSingleTransientRetry(req, executor, cancelFlag);
            if (http.cancelled) {
                out.errorCode = "cancelled";
                return out;
            }
            if (!http.transportOk) {
                out.errorCode = "network";
                out.errorDetail = "winhttp_error=" + std::to_string(http.win32Error);
                return out;
            }
            if (http.statusCode < 200 || http.statusCode >= 300) {
                out.errorCode = mapHttpErrorCode(http.statusCode);
                out.errorDetail = "azure_http_" + std::to_string(http.statusCode);
                return out;
            }
            std::vector<std::string> chunk;
            std::string det;
            if (!RegionalTranslateProviders::parseAzureTranslatorResponse(
                    http.body, slice.size(), chunk, det, out.errorCode, out.errorDetail)) {
                return out;
            }
            if (out.detectedSourceLang.empty() && !det.empty()) out.detectedSourceLang = std::move(det);
            for (size_t i = 0; i < chunk.size(); ++i) {
                out.translations[beginIdx + i] = std::move(chunk[i]);
            }
        }
        out.success = true;
        return out;
    }
};

const IRegionalAdapter* lookupRegionalAdapter(std::string_view kind) noexcept {
    static const NiuTransAdapter kNiuTrans;
    static const BaiduAdapter kBaidu;
    static const TencentTmtAdapter kTencentTmt;
    static const VolcTranslateAdapter kVolc;
    static const AzureTranslatorAdapter kAzure;
    static const std::unordered_map<std::string_view, const IRegionalAdapter*> kRegistry = {
        {TranslationConstants::kProviderNiuTrans, &kNiuTrans},
        {TranslationConstants::kProviderBaidu, &kBaidu},
        {TranslationConstants::kProviderTencentTmt, &kTencentTmt},
        {TranslationConstants::kProviderVolcTranslate, &kVolc},
        {TranslationConstants::kProviderAzureTranslator, &kAzure},
    };
    const auto it = kRegistry.find(kind);
    return (it == kRegistry.end()) ? nullptr : it->second;
}

} // namespace

// ─────────────────────────────────────────────────────────────────────────────
// RegionalTranslateProviders 公开实现
// ─────────────────────────────────────────────────────────────────────────────

bool RegionalTranslateProviders::isRegionalProviderKind(std::string_view kind) noexcept {
    return lookupRegionalAdapter(kind) != nullptr;
}

std::string RegionalTranslateProviders::defaultBaseUrlForKind(std::string_view kind) {
    if (kind == TranslationConstants::kProviderNiuTrans) {
        return TranslationConstants::kDefaultNiuTransBaseUrl;
    }
    if (kind == TranslationConstants::kProviderBaidu) {
        return TranslationConstants::kDefaultBaiduBaseUrl;
    }
    if (kind == TranslationConstants::kProviderTencentTmt) {
        return TranslationConstants::kDefaultTencentTmtBaseUrl;
    }
    if (kind == TranslationConstants::kProviderVolcTranslate) {
        return TranslationConstants::kDefaultVolcTranslateBaseUrl;
    }
    if (kind == TranslationConstants::kProviderAzureTranslator) {
        return TranslationConstants::kDefaultAzureTranslatorBaseUrl;
    }
    return {};
}

std::string RegionalTranslateProviders::defaultRegionForKind(std::string_view kind) {
    if (kind == TranslationConstants::kProviderTencentTmt) {
        return TranslationConstants::kDefaultTencentTmtRegion;
    }
    if (kind == TranslationConstants::kProviderVolcTranslate) {
        return TranslationConstants::kDefaultVolcTranslateRegion;
    }
    return {};
}

bool RegionalTranslateProviders::validateSafeEndpointUrl(
    std::string_view rawUrl,
    bool allowLoopbackHttp,
    std::string& outNormalizedUrl) {
    outNormalizedUrl.clear();
    const std::string trimmed = trimAscii(rawUrl);
    if (trimmed.empty() || hasControlChars(trimmed)) return false;
    if (!startsWithNoCase(trimmed, "https://") && !startsWithNoCase(trimmed, "http://")) {
        return false;
    }
    const ParsedEndpoint ep = crackEndpoint(trimmed);
    if (!ep.valid) return false;
    if (isBlockedSsrfHostLower(ep.hostLower)) return false;
    if (!ep.isHttps) {
        if (!allowLoopbackHttp || !isLoopbackHostLower(ep.hostLower)) {
            return false;
        }
    }
    outNormalizedUrl = trimmed;
    return true;
}

std::string RegionalTranslateProviders::percentEncodeUtf8(std::string_view input) {
    static constexpr char kHex[] = "0123456789ABCDEF";
    std::string out;
    out.reserve(input.size() * 2u);
    for (unsigned char c : input) {
        if ((c >= 'A' && c <= 'Z') || (c >= 'a' && c <= 'z') ||
            (c >= '0' && c <= '9') || c == '-' || c == '_' || c == '.' || c == '~') {
            out.push_back(static_cast<char>(c));
        } else {
            out.push_back('%');
            out.push_back(kHex[(c >> 4u) & 0x0Fu]);
            out.push_back(kHex[c & 0x0Fu]);
        }
    }
    return out;
}

// ── 16 语种精确映射 ──────────────────────────────────────────────────────────

std::string RegionalTranslateProviders::toNiuTransLangCode(std::string_view canonicalLang) {
    const std::string c = canonicalizeBaseLang(canonicalLang);
    if (c == "zh-CN") return "zh";
    if (c == "zh-TW") return "cht";
    if (c == "pt-BR") return "pt";
    if (c == "auto") return "auto";
    return c;
}

std::string RegionalTranslateProviders::toBaiduLangCode(std::string_view canonicalLang) {
    const std::string c = canonicalizeBaseLang(canonicalLang);
    if (c == "zh-CN") return "zh";
    if (c == "zh-TW") return "cht";
    if (c == "ja") return "jp";
    if (c == "ko") return "kor";
    if (c == "fr") return "fra";
    if (c == "es") return "spa";
    if (c == "vi") return "vie";
    if (c == "ar") return "ara";
    if (c == "pt-BR") return "pt";
    if (c == "auto") return "auto";
    return c;
}

std::string RegionalTranslateProviders::toTencentTmtLangCode(std::string_view canonicalLang) {
    const std::string c = canonicalizeBaseLang(canonicalLang);
    if (c == "zh-CN") return "zh";
    if (c == "zh-TW") return "zh-TW";
    if (c == "pt-BR") return "pt";
    if (c == "auto") return "auto";
    return c;
}

std::string RegionalTranslateProviders::toVolcLangCode(std::string_view canonicalLang) {
    const std::string c = canonicalizeBaseLang(canonicalLang);
    if (c == "zh-CN") return "zh";
    if (c == "zh-TW") return "zh-Hant";
    if (c == "pt-BR") return "pt";
    if (c == "auto") return "auto";
    return c;
}

std::string RegionalTranslateProviders::toAzureLangCode(std::string_view canonicalLang) {
    const std::string c = canonicalizeBaseLang(canonicalLang);
    if (c == "zh-CN") return "zh-Hans";
    if (c == "zh-TW") return "zh-Hant";
    if (c == "pt-BR") return "pt";
    if (c == "auto") return "auto";
    return c;
}

// ── 签名与请求载荷构造器 ──────────────────────────────────────────────────────

bool RegionalTranslateProviders::computeBaiduSign(
    std::string_view appId,
    std::string_view queryUtf8,
    std::string_view salt,
    std::string_view secretKey,
    std::string& outSignHex) {
    std::string raw;
    raw.reserve(appId.size() + queryUtf8.size() + salt.size() + secretKey.size());
    raw.append(appId);
    raw.append(queryUtf8);
    raw.append(salt);
    raw.append(secretKey);
    return TranslateCrypto::md5HexLower(raw, outSignHex);
}

bool RegionalTranslateProviders::buildNiuTransRequest(
    std::string_view text,
    std::string_view effectiveSourceLang,
    std::string_view effectiveTargetLang,
    const TranslationProfile& profile,
    int timeoutMs,
    RegionalHttpRequest& outReq,
    std::string& outErrCode,
    std::string& outErrDetail) {
    outReq = {};
    outErrCode.clear();
    outErrDetail.clear();

    const std::string apiKey = trimAscii(profile.apiKey);
    if (apiKey.empty()) {
        outErrCode = "missing_api_key";
        outErrDetail = "NiuTrans API key is required";
        return false;
    }
    std::string url;
    if (!resolveEffectiveUrl(profile.baseUrl, TranslationConstants::kDefaultNiuTransBaseUrl, url)) {
        outErrCode = "invalid_endpoint";
        outErrDetail = "Invalid NiuTrans endpoint URL";
        return false;
    }

    const std::string fromCode = (effectiveSourceLang.empty() || effectiveSourceLang == "auto")
        ? std::string("auto")
        : toNiuTransLangCode(effectiveSourceLang);
    const std::string toCode = toNiuTransLangCode(effectiveTargetLang);

    // 密钥放 POST JSON 请求体而非 URL Query，避免代理/日志泄漏
    json payload = {
        {"from", fromCode},
        {"to", toCode},
        {"apikey", apiKey},
        {"src_text", std::string(text)}
    };

    outReq.method = "POST";
    outReq.url = std::move(url);
    outReq.headers = {
        {"Content-Type", "application/json; charset=utf-8"},
        {"Accept", "application/json"}
    };
    outReq.body = payload.dump();
    outReq.timeoutMs = std::clamp(timeoutMs, TranslationConstants::kMinTimeoutMs, TranslationConstants::kMaxTimeoutMs);
    return true;
}

bool RegionalTranslateProviders::buildBaiduRequest(
    std::string_view queryUtf8,
    std::string_view effectiveSourceLang,
    std::string_view effectiveTargetLang,
    const TranslationProfile& profile,
    std::string_view salt,
    int timeoutMs,
    RegionalHttpRequest& outReq,
    std::string& outErrCode,
    std::string& outErrDetail) {
    outReq = {};
    outErrCode.clear();
    outErrDetail.clear();

    const std::string appId = trimAscii(profile.appId);
    const std::string secretKey = trimAscii(profile.apiKey);
    if (appId.empty() || secretKey.empty()) {
        outErrCode = "missing_api_key";
        outErrDetail = "Baidu Translate requires both AppID and SecretKey";
        return false;
    }
    std::string url;
    if (!resolveEffectiveUrl(profile.baseUrl, TranslationConstants::kDefaultBaiduBaseUrl, url)) {
        outErrCode = "invalid_endpoint";
        outErrDetail = "Invalid Baidu Translate endpoint URL";
        return false;
    }

    const std::string fromCode = (effectiveSourceLang.empty() || effectiveSourceLang == "auto")
        ? std::string("auto")
        : toBaiduLangCode(effectiveSourceLang);
    const std::string toCode = toBaiduLangCode(effectiveTargetLang);

    std::string signHex;
    if (!computeBaiduSign(appId, queryUtf8, salt, secretKey, signHex)) {
        outErrCode = "crypto_error";
        outErrDetail = "Failed to compute Baidu MD5 signature";
        return false;
    }

    outReq.method = "POST";
    outReq.url = std::move(url);
    outReq.headers = {
        {"Content-Type", "application/x-www-form-urlencoded; charset=utf-8"},
        {"Accept", "application/json"}
    };
    outReq.body =
        "q=" + percentEncodeUtf8(queryUtf8) +
        "&from=" + percentEncodeUtf8(fromCode) +
        "&to=" + percentEncodeUtf8(toCode) +
        "&appid=" + percentEncodeUtf8(appId) +
        "&salt=" + percentEncodeUtf8(salt) +
        "&sign=" + signHex;
    outReq.timeoutMs = std::clamp(timeoutMs, TranslationConstants::kMinTimeoutMs, TranslationConstants::kMaxTimeoutMs);
    return true;
}

bool RegionalTranslateProviders::buildTencentTmtRequest(
    const std::vector<std::string>& texts,
    std::string_view effectiveSourceLang,
    std::string_view effectiveTargetLang,
    const TranslationProfile& profile,
    int64_t unixTimestamp,
    int timeoutMs,
    RegionalHttpRequest& outReq,
    std::string& outErrCode,
    std::string& outErrDetail) {
    outReq = {};
    outErrCode.clear();
    outErrDetail.clear();

    const std::string secretId = trimAscii(profile.appId);
    const std::string secretKey = trimAscii(profile.apiKey);
    if (secretId.empty() || secretKey.empty()) {
        outErrCode = "missing_api_key";
        outErrDetail = "Tencent TMT requires both SecretId and SecretKey";
        return false;
    }
    if (hasControlChars(secretId) || hasControlChars(secretKey)) {
        outErrCode = "invalid_credentials";
        outErrDetail = "Invalid control characters in Tencent TMT credentials";
        return false;
    }
    std::string region = trimAscii(profile.region);
    if (region.empty()) region = TranslationConstants::kDefaultTencentTmtRegion;
    if (hasControlChars(region)) {
        outErrCode = "invalid_endpoint";
        outErrDetail = "Invalid control characters in Tencent TMT region";
        return false;
    }

    std::string url;
    if (!resolveEffectiveUrl(profile.baseUrl, TranslationConstants::kDefaultTencentTmtBaseUrl, url)) {
        outErrCode = "invalid_endpoint";
        outErrDetail = "Invalid Tencent TMT endpoint URL";
        return false;
    }
    const ParsedEndpoint ep = crackEndpoint(url);
    if (!ep.valid) {
        outErrCode = "invalid_endpoint";
        outErrDetail = "Cannot parse Tencent TMT endpoint URL";
        return false;
    }

    const std::string srcCode = (effectiveSourceLang.empty() || effectiveSourceLang == "auto")
        ? std::string("auto")
        : toTencentTmtLangCode(effectiveSourceLang);
    const std::string dstCode = toTencentTmtLangCode(effectiveTargetLang);

    const bool isBatch = (texts.size() > 1u);
    const std::string action = isBatch ? "TextTranslateBatch" : "TextTranslate";
    json bodyJson;
    if (isBatch) {
        bodyJson = {
            {"SourceTextList", texts},
            {"Source", srcCode},
            {"Target", dstCode},
            {"ProjectId", 0}
        };
    } else {
        bodyJson = {
            {"SourceText", texts.empty() ? std::string() : texts[0]},
            {"Source", srcCode},
            {"Target", dstCode},
            {"ProjectId", 0}
        };
    }
    const std::string payload = bodyJson.dump();

    // 标准 TC3-HMAC-SHA256 签名流程
    const std::string contentType = "application/json; charset=utf-8";
    const std::string actionLower = toLowerAscii(action);
    const std::string dateIso = TranslateCrypto::formatUtcDateIso(unixTimestamp);
    const std::string tsStr = std::to_string(unixTimestamp);

    std::string hashedPayload;
    if (!TranslateCrypto::sha256HexLower(payload, hashedPayload)) {
        outErrCode = "crypto_error";
        outErrDetail = "Failed to hash Tencent TMT payload";
        return false;
    }

    const std::string canonicalHeaders =
        "content-type:" + contentType + "\n" +
        "host:" + ep.hostHeaderValue + "\n" +
        "x-tc-action:" + actionLower + "\n";
    const std::string signedHeaders = "content-type;host;x-tc-action";
    const std::string canonicalRequest =
        "POST\n" + ep.canonicalPath + "\n" + ep.query + "\n" +
        canonicalHeaders + "\n" + signedHeaders + "\n" + hashedPayload;

    std::string hashedCanonicalReq;
    if (!TranslateCrypto::sha256HexLower(canonicalRequest, hashedCanonicalReq)) {
        outErrCode = "crypto_error";
        outErrDetail = "Failed to hash Tencent TC3 canonical request";
        return false;
    }

    const std::string credentialScope = dateIso + "/" + kTencentTmtService + "/tc3_request";
    const std::string stringToSign =
        "TC3-HMAC-SHA256\n" + tsStr + "\n" + credentialScope + "\n" + hashedCanonicalReq;

    std::array<uint8_t, TranslateCrypto::kSha256DigestBytes> secretDate{};
    std::array<uint8_t, TranslateCrypto::kSha256DigestBytes> secretService{};
    std::array<uint8_t, TranslateCrypto::kSha256DigestBytes> secretSigning{};
    std::string signature;
    if (!TranslateCrypto::hmacSha256Bytes("TC3" + secretKey, dateIso, secretDate) ||
        !TranslateCrypto::hmacSha256Bytes(secretDate.data(), secretDate.size(), kTencentTmtService, secretService) ||
        !TranslateCrypto::hmacSha256Bytes(secretService.data(), secretService.size(), "tc3_request", secretSigning) ||
        !TranslateCrypto::hmacSha256HexLower(secretSigning.data(), secretSigning.size(), stringToSign, signature)) {
        outErrCode = "crypto_error";
        outErrDetail = "Failed to sign Tencent TC3 request";
        return false;
    }

    const std::string authorization =
        "TC3-HMAC-SHA256 Credential=" + secretId + "/" + credentialScope +
        ", SignedHeaders=" + signedHeaders +
        ", Signature=" + signature;

    outReq.method = "POST";
    outReq.url = std::move(url);
    outReq.headers = {
        {"Content-Type", contentType},
        {"X-TC-Action", action},
        {"X-TC-Version", kTencentTmtVersion},
        {"X-TC-Timestamp", tsStr},
        {"X-TC-Region", region},
        {"Authorization", authorization}
    };
    outReq.body = payload;
    outReq.timeoutMs = std::clamp(timeoutMs, TranslationConstants::kMinTimeoutMs, TranslationConstants::kMaxTimeoutMs);
    return true;
}

bool RegionalTranslateProviders::buildVolcTranslateRequest(
    const std::vector<std::string>& texts,
    std::string_view effectiveSourceLang,
    std::string_view effectiveTargetLang,
    const TranslationProfile& profile,
    int64_t unixTimestamp,
    int timeoutMs,
    RegionalHttpRequest& outReq,
    std::string& outErrCode,
    std::string& outErrDetail) {
    outReq = {};
    outErrCode.clear();
    outErrDetail.clear();

    const std::string accessKey = trimAscii(profile.appId);
    const std::string secretKey = trimAscii(profile.apiKey);
    if (accessKey.empty() || secretKey.empty()) {
        outErrCode = "missing_api_key";
        outErrDetail = "Volcengine Translate requires both AccessKey and SecretKey";
        return false;
    }
    if (hasControlChars(accessKey) || hasControlChars(secretKey)) {
        outErrCode = "invalid_credentials";
        outErrDetail = "Invalid control characters in Volcengine credentials";
        return false;
    }
    std::string region = trimAscii(profile.region);
    if (region.empty()) region = TranslationConstants::kDefaultVolcTranslateRegion;
    if (hasControlChars(region)) {
        outErrCode = "invalid_endpoint";
        outErrDetail = "Invalid control characters in Volcengine region";
        return false;
    }

    std::string baseUrl;
    if (!resolveEffectiveUrl(profile.baseUrl, TranslationConstants::kDefaultVolcTranslateBaseUrl, baseUrl)) {
        outErrCode = "invalid_endpoint";
        outErrDetail = "Invalid Volcengine Translate endpoint URL";
        return false;
    }
    std::string fullUrl = buildVolcFullUrl(baseUrl);
    const ParsedEndpoint ep = crackEndpoint(fullUrl);
    if (!ep.valid) {
        outErrCode = "invalid_endpoint";
        outErrDetail = "Cannot parse Volcengine Translate endpoint URL";
        return false;
    }

    json bodyJson = {
        {"TargetLanguage", toVolcLangCode(effectiveTargetLang)},
        {"TextList", texts}
    };
    if (!effectiveSourceLang.empty() && effectiveSourceLang != "auto") {
        bodyJson["SourceLanguage"] = toVolcLangCode(effectiveSourceLang);
    }
    const std::string payload = bodyJson.dump();

    // 标准火山引擎 v4 HMAC-SHA256 签名（注意火山私钥直接为 secretKey，不加 AWS4 前缀）
    const std::string contentType = "application/json";
    const std::string xDate = TranslateCrypto::formatUtcBasicDateTime(unixTimestamp);
    const std::string shortDate = TranslateCrypto::formatUtcBasicDate(unixTimestamp);

    std::string hashedPayload;
    if (!TranslateCrypto::sha256HexLower(payload, hashedPayload)) {
        outErrCode = "crypto_error";
        outErrDetail = "Failed to hash Volcengine payload";
        return false;
    }

    const std::string canonicalQuery =
        "Action=" + std::string(kVolcTranslateAction) + "&Version=" + std::string(kVolcTranslateVersion);
    const std::string canonicalHeaders =
        "content-type:" + contentType + "\n" +
        "host:" + ep.hostHeaderValue + "\n" +
        "x-content-sha256:" + hashedPayload + "\n" +
        "x-date:" + xDate + "\n";
    const std::string signedHeaders = "content-type;host;x-content-sha256;x-date";
    const std::string canonicalRequest =
        "POST\n" + ep.canonicalPath + "\n" + canonicalQuery + "\n" +
        canonicalHeaders + "\n" + signedHeaders + "\n" + hashedPayload;

    std::string hashedCanonicalReq;
    if (!TranslateCrypto::sha256HexLower(canonicalRequest, hashedCanonicalReq)) {
        outErrCode = "crypto_error";
        outErrDetail = "Failed to hash Volcengine canonical request";
        return false;
    }

    const std::string credentialScope =
        shortDate + "/" + region + "/" + kVolcTranslateService + "/request";
    const std::string stringToSign =
        "HMAC-SHA256\n" + xDate + "\n" + credentialScope + "\n" + hashedCanonicalReq;

    std::array<uint8_t, TranslateCrypto::kSha256DigestBytes> kDate{};
    std::array<uint8_t, TranslateCrypto::kSha256DigestBytes> kRegion{};
    std::array<uint8_t, TranslateCrypto::kSha256DigestBytes> kService{};
    std::array<uint8_t, TranslateCrypto::kSha256DigestBytes> kSigning{};
    std::string signature;
    if (!TranslateCrypto::hmacSha256Bytes(secretKey, shortDate, kDate) ||
        !TranslateCrypto::hmacSha256Bytes(kDate.data(), kDate.size(), region, kRegion) ||
        !TranslateCrypto::hmacSha256Bytes(kRegion.data(), kRegion.size(), kVolcTranslateService, kService) ||
        !TranslateCrypto::hmacSha256Bytes(kService.data(), kService.size(), "request", kSigning) ||
        !TranslateCrypto::hmacSha256HexLower(kSigning.data(), kSigning.size(), stringToSign, signature)) {
        outErrCode = "crypto_error";
        outErrDetail = "Failed to sign Volcengine request";
        return false;
    }

    const std::string authorization =
        "HMAC-SHA256 Credential=" + accessKey + "/" + credentialScope +
        ", SignedHeaders=" + signedHeaders +
        ", Signature=" + signature;

    outReq.method = "POST";
    outReq.url = std::move(fullUrl);
    outReq.headers = {
        {"Content-Type", contentType},
        {"X-Date", xDate},
        {"X-Content-Sha256", hashedPayload},
        {"Authorization", authorization}
    };
    outReq.body = payload;
    outReq.timeoutMs = std::clamp(timeoutMs, TranslationConstants::kMinTimeoutMs, TranslationConstants::kMaxTimeoutMs);
    return true;
}

bool RegionalTranslateProviders::buildAzureTranslatorRequest(
    const std::vector<std::string>& texts,
    std::string_view effectiveSourceLang,
    std::string_view effectiveTargetLang,
    const TranslationProfile& profile,
    int timeoutMs,
    RegionalHttpRequest& outReq,
    std::string& outErrCode,
    std::string& outErrDetail) {
    outReq = {};
    outErrCode.clear();
    outErrDetail.clear();

    const std::string apiKey = trimAscii(profile.apiKey);
    if (apiKey.empty()) {
        outErrCode = "missing_api_key";
        outErrDetail = "Azure Translator subscription key is required";
        return false;
    }
    const std::string region = trimAscii(profile.region);
    if (hasControlChars(apiKey) || hasControlChars(region)) {
        outErrCode = "invalid_credentials";
        outErrDetail = "Invalid control characters in Azure Translator credentials";
        return false;
    }

    std::string baseUrl;
    if (!resolveEffectiveUrl(profile.baseUrl, TranslationConstants::kDefaultAzureTranslatorBaseUrl, baseUrl)) {
        outErrCode = "invalid_endpoint";
        outErrDetail = "Invalid Azure Translator endpoint URL";
        return false;
    }

    const std::string srcCode = (effectiveSourceLang.empty() || effectiveSourceLang == "auto")
        ? std::string()
        : toAzureLangCode(effectiveSourceLang);
    const std::string dstCode = toAzureLangCode(effectiveTargetLang);

    json arr = json::array();
    for (const auto& t : texts) {
        arr.push_back(json{{"Text", t}});
    }

    outReq.method = "POST";
    outReq.url = buildAzureFullUrl(baseUrl, srcCode, dstCode);
    outReq.headers = {
        {"Content-Type", "application/json; charset=utf-8"},
        {"Ocp-Apim-Subscription-Key", apiKey}
    };
    if (!region.empty()) {
        outReq.headers.emplace_back("Ocp-Apim-Subscription-Region", region);
    }
    outReq.body = arr.dump();
    outReq.timeoutMs = std::clamp(timeoutMs, TranslationConstants::kMinTimeoutMs, TranslationConstants::kMaxTimeoutMs);
    return true;
}

// ── 响应解析器 ───────────────────────────────────────────────────────────────

bool RegionalTranslateProviders::parseNiuTransResponse(
    std::string_view body,
    std::string& outText,
    std::string& outDetectedLang,
    std::string& outErrCode,
    std::string& outErrDetail) {
    outText.clear();
    outDetectedLang.clear();
    outErrCode.clear();
    outErrDetail.clear();
    try {
        const auto doc = json::parse(body.begin(), body.end());
        if (!doc.is_object()) {
            outErrCode = "invalid_response";
            outErrDetail = "niutrans_invalid_root";
            return false;
        }
        if (doc.contains("error_code") && !doc["error_code"].is_null()) {
            const std::string code = doc["error_code"].is_string()
                ? doc["error_code"].get<std::string>()
                : doc["error_code"].dump();
            if (!code.empty() && code != "0") {
                if (code == "13001" || code == "13002" || code == "13003") {
                    outErrCode = "rate_limited";
                } else if (code == "13007" || code == "13008" || code == "14001" || code == "14002") {
                    outErrCode = "auth_failed";
                } else {
                    outErrCode = "http_error";
                }
                outErrDetail = "niutrans_err_" + code;
                return false;
            }
        }
        if (!doc.contains("tgt_text") || !doc["tgt_text"].is_string()) {
            outErrCode = "invalid_response";
            outErrDetail = "niutrans_missing_tgt_text";
            return false;
        }
        outText = doc["tgt_text"].get<std::string>();
        if (doc.contains("from") && doc["from"].is_string()) {
            outDetectedLang = canonicalizeBaseLang(doc["from"].get<std::string>());
        }
        return true;
    } catch (...) {
        outErrCode = "invalid_response";
        outErrDetail = "niutrans_parse_failed";
        return false;
    }
}

bool RegionalTranslateProviders::parseBaiduResponse(
    std::string_view body,
    std::vector<std::string>& outDstLines,
    std::string& outDetectedLang,
    std::string& outErrCode,
    std::string& outErrDetail) {
    outDstLines.clear();
    outDetectedLang.clear();
    outErrCode.clear();
    outErrDetail.clear();
    try {
        const auto doc = json::parse(body.begin(), body.end());
        if (!doc.is_object()) {
            outErrCode = "invalid_response";
            outErrDetail = "baidu_invalid_root";
            return false;
        }
        if (doc.contains("error_code") && !doc["error_code"].is_null()) {
            const std::string code = doc["error_code"].is_string()
                ? doc["error_code"].get<std::string>()
                : doc["error_code"].dump();
            if (!code.empty() && code != "52000") {
                if (code == "54003" || code == "54005") {
                    outErrCode = "rate_limited";
                } else if (code == "52003" || code == "54000" || code == "54001" ||
                           code == "54004" || code == "58000" || code == "58002") {
                    outErrCode = "auth_failed";
                } else if (code == "58001") {
                    outErrCode = "unsupported_language";
                } else {
                    outErrCode = "http_error";
                }
                outErrDetail = "baidu_err_" + code;
                return false;
            }
        }
        if (!doc.contains("trans_result") || !doc["trans_result"].is_array() || doc["trans_result"].empty()) {
            outErrCode = "invalid_response";
            outErrDetail = "baidu_missing_trans_result";
            return false;
        }
        if (doc.contains("from") && doc["from"].is_string()) {
            outDetectedLang = canonicalizeBaseLang(doc["from"].get<std::string>());
        }
        for (const auto& entry : doc["trans_result"]) {
            if (!entry.is_object() || !entry.contains("dst") || !entry["dst"].is_string()) {
                outDstLines.clear();
                outErrCode = "invalid_response";
                outErrDetail = "baidu_invalid_item";
                return false;
            }
            outDstLines.push_back(entry["dst"].get<std::string>());
        }
        return !outDstLines.empty();
    } catch (...) {
        outDstLines.clear();
        outErrCode = "invalid_response";
        outErrDetail = "baidu_parse_failed";
        return false;
    }
}

bool RegionalTranslateProviders::parseTencentTmtResponse(
    std::string_view body,
    size_t expectedCount,
    std::vector<std::string>& outTranslations,
    std::string& outDetectedLang,
    std::string& outErrCode,
    std::string& outErrDetail) {
    outTranslations.clear();
    outDetectedLang.clear();
    outErrCode.clear();
    outErrDetail.clear();
    try {
        const auto doc = json::parse(body.begin(), body.end());
        if (!doc.is_object() || !doc.contains("Response") || !doc["Response"].is_object()) {
            outErrCode = "invalid_response";
            outErrDetail = "tencent_tmt_missing_response";
            return false;
        }
        const auto& resp = doc["Response"];
        if (resp.contains("Error") && resp["Error"].is_object()) {
            const std::string code = resp["Error"].value("Code", "");
            if (code.rfind("AuthFailure", 0) == 0 || code.rfind("UnauthorizedOperation", 0) == 0) {
                outErrCode = "auth_failed";
            } else if (code.rfind("RequestLimitExceeded", 0) == 0) {
                outErrCode = "rate_limited";
            } else if (code.rfind("UnsupportedOperation", 0) == 0) {
                outErrCode = "unsupported_language";
            } else {
                outErrCode = "http_error";
            }
            outErrDetail = code.empty() ? "tencent_tmt_api_error" : ("tencent_tmt_" + code);
            return false;
        }
        if (resp.contains("Source") && resp["Source"].is_string()) {
            outDetectedLang = canonicalizeBaseLang(resp["Source"].get<std::string>());
        }
        if (resp.contains("TargetTextList") && resp["TargetTextList"].is_array()) {
            const auto& arr = resp["TargetTextList"];
            if (arr.size() != expectedCount) {
                outErrCode = "invalid_response";
                outErrDetail = "tencent_tmt_count_mismatch";
                return false;
            }
            outTranslations.reserve(expectedCount);
            for (const auto& item : arr) {
                if (!item.is_string()) {
                    outTranslations.clear();
                    outErrCode = "invalid_response";
                    outErrDetail = "tencent_tmt_invalid_item";
                    return false;
                }
                outTranslations.push_back(item.get<std::string>());
            }
            return true;
        }
        if (expectedCount == 1u && resp.contains("TargetText") && resp["TargetText"].is_string()) {
            outTranslations.push_back(resp["TargetText"].get<std::string>());
            return true;
        }
        outErrCode = "invalid_response";
        outErrDetail = "tencent_tmt_missing_target";
        return false;
    } catch (...) {
        outTranslations.clear();
        outErrCode = "invalid_response";
        outErrDetail = "tencent_tmt_parse_failed";
        return false;
    }
}

bool RegionalTranslateProviders::parseVolcTranslateResponse(
    std::string_view body,
    size_t expectedCount,
    std::vector<std::string>& outTranslations,
    std::string& outDetectedLang,
    std::string& outErrCode,
    std::string& outErrDetail) {
    outTranslations.clear();
    outDetectedLang.clear();
    outErrCode.clear();
    outErrDetail.clear();
    try {
        const auto doc = json::parse(body.begin(), body.end());
        if (!doc.is_object()) {
            outErrCode = "invalid_response";
            outErrDetail = "volc_invalid_root";
            return false;
        }
        if (doc.contains("ResponseMetadata") && doc["ResponseMetadata"].is_object()) {
            const auto& meta = doc["ResponseMetadata"];
            if (meta.contains("Error") && meta["Error"].is_object()) {
                const std::string code = meta["Error"].value("Code", "");
                if (code.find("Signature") != std::string::npos ||
                    code.find("AccessKey") != std::string::npos ||
                    code.find("Auth") != std::string::npos ||
                    code.find("Unauthorized") != std::string::npos) {
                    outErrCode = "auth_failed";
                } else if (code.find("Limit") != std::string::npos || code.find("Throttl") != std::string::npos) {
                    outErrCode = "rate_limited";
                } else if (code.find("Language") != std::string::npos) {
                    outErrCode = "unsupported_language";
                } else {
                    outErrCode = "http_error";
                }
                outErrDetail = code.empty() ? "volc_api_error" : ("volc_" + code);
                return false;
            }
        }
        if (!doc.contains("TranslationList") || !doc["TranslationList"].is_array()) {
            outErrCode = "invalid_response";
            outErrDetail = "volc_missing_translation_list";
            return false;
        }
        const auto& arr = doc["TranslationList"];
        if (arr.size() != expectedCount) {
            outErrCode = "invalid_response";
            outErrDetail = "volc_count_mismatch";
            return false;
        }
        outTranslations.reserve(expectedCount);
        for (const auto& item : arr) {
            if (!item.is_object() || !item.contains("Translation") || !item["Translation"].is_string()) {
                outTranslations.clear();
                outErrCode = "invalid_response";
                outErrDetail = "volc_invalid_item";
                return false;
            }
            if (outDetectedLang.empty() &&
                item.contains("DetectedSourceLanguage") && item["DetectedSourceLanguage"].is_string()) {
                outDetectedLang = canonicalizeBaseLang(item["DetectedSourceLanguage"].get<std::string>());
            }
            outTranslations.push_back(item["Translation"].get<std::string>());
        }
        return true;
    } catch (...) {
        outTranslations.clear();
        outErrCode = "invalid_response";
        outErrDetail = "volc_parse_failed";
        return false;
    }
}

bool RegionalTranslateProviders::parseAzureTranslatorResponse(
    std::string_view body,
    size_t expectedCount,
    std::vector<std::string>& outTranslations,
    std::string& outDetectedLang,
    std::string& outErrCode,
    std::string& outErrDetail) {
    outTranslations.clear();
    outDetectedLang.clear();
    outErrCode.clear();
    outErrDetail.clear();
    try {
        const auto doc = json::parse(body.begin(), body.end());
        if (doc.is_object() && doc.contains("error") && doc["error"].is_object()) {
            const int code = doc["error"].value("code", 0);
            if (code == 401000 || code == 401001 || code == 403000) {
                outErrCode = "auth_failed";
            } else if (code == 429000 || code == 429001 || code == 429002) {
                outErrCode = "rate_limited";
            } else if (code == 400035 || code == 400036) {
                outErrCode = "unsupported_language";
            } else {
                outErrCode = "http_error";
            }
            outErrDetail = "azure_err_" + std::to_string(code);
            return false;
        }
        if (!doc.is_array() || doc.size() != expectedCount) {
            outErrCode = "invalid_response";
            outErrDetail = "azure_count_mismatch";
            return false;
        }
        outTranslations.reserve(expectedCount);
        for (const auto& entry : doc) {
            if (!entry.is_object()) {
                outTranslations.clear();
                outErrCode = "invalid_response";
                outErrDetail = "azure_invalid_entry";
                return false;
            }
            if (outDetectedLang.empty() && entry.contains("detectedLanguage") &&
                entry["detectedLanguage"].is_object()) {
                outDetectedLang = canonicalizeBaseLang(entry["detectedLanguage"].value("language", ""));
            }
            if (!entry.contains("translations") || !entry["translations"].is_array() ||
                entry["translations"].empty() || !entry["translations"][0].is_object() ||
                !entry["translations"][0].contains("text") || !entry["translations"][0]["text"].is_string()) {
                outTranslations.clear();
                outErrCode = "invalid_response";
                outErrDetail = "azure_missing_text";
                return false;
            }
            outTranslations.push_back(entry["translations"][0]["text"].get<std::string>());
        }
        return outTranslations.size() == expectedCount;
    } catch (...) {
        outTranslations.clear();
        outErrCode = "invalid_response";
        outErrDetail = "azure_parse_failed";
        return false;
    }
}

RegionalHttpResponse RegionalTranslateProviders::executeWinHttp(
    const RegionalHttpRequest& req,
    const std::atomic<bool>* cancelFlag) {
    RegionalHttpResponse result{};
    const ParsedEndpoint ep = crackEndpoint(req.url);
    if (!ep.valid) {
        result.win32Error = ERROR_INVALID_PARAMETER;
        return result;
    }
    if (cancelFlag && cancelFlag->load(std::memory_order_acquire)) {
        result.cancelled = true;
        return result;
    }

    const int clampedTimeout = std::clamp(
        req.timeoutMs, TranslationConstants::kMinTimeoutMs, TranslationConstants::kMaxTimeoutMs);

    HINTERNET session = WinHttpOpen(
        kRegionalApiUserAgent,
        WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY,
        WINHTTP_NO_PROXY_NAME,
        WINHTTP_NO_PROXY_BYPASS,
        0);
    if (!session) {
        session = WinHttpOpen(
            kRegionalApiUserAgent,
            WINHTTP_ACCESS_TYPE_DEFAULT_PROXY,
            WINHTTP_NO_PROXY_NAME,
            WINHTTP_NO_PROXY_BYPASS,
            0);
    }
    if (!session) {
        result.win32Error = GetLastError();
        return result;
    }

    WinHttpSetTimeouts(session, clampedTimeout, clampedTimeout, clampedTimeout, clampedTimeout);
    HINTERNET connection = WinHttpConnect(session, ep.hostW.c_str(), ep.port, 0);
    HINTERNET hReq = nullptr;
    if (connection && !(cancelFlag && cancelFlag->load(std::memory_order_acquire))) {
        const std::wstring wMethod = WinUtils::utf8ToWstring(req.method.empty() ? "POST" : req.method);
        const DWORD flags = ep.isHttps ? WINHTTP_FLAG_SECURE : 0;
        hReq = WinHttpOpenRequest(
            connection,
            wMethod.c_str(),
            ep.pathAndQueryW.c_str(),
            nullptr,
            WINHTTP_NO_REFERER,
            WINHTTP_DEFAULT_ACCEPT_TYPES,
            flags);
    }

    std::wstring headerBlock;
    for (const auto& [k, v] : req.headers) {
        if (hasControlChars(k) || hasControlChars(v)) continue;
        headerBlock += WinUtils::utf8ToWstring(k);
        headerBlock += L": ";
        headerBlock += WinUtils::utf8ToWstring(v);
        headerBlock += L"\r\n";
    }

    if (hReq) {
        const wchar_t* hdrPtr = headerBlock.empty() ? WINHTTP_NO_ADDITIONAL_HEADERS : headerBlock.c_str();
        const DWORD hdrLen = headerBlock.empty() ? 0u : static_cast<DWORD>(headerBlock.size());
        LPVOID bodyPtr = req.body.empty()
            ? WINHTTP_NO_REQUEST_DATA
            : const_cast<char*>(req.body.data());
        const DWORD bodyLen = static_cast<DWORD>(req.body.size());

        if (!(cancelFlag && cancelFlag->load(std::memory_order_acquire)) &&
            WinHttpSendRequest(hReq, hdrPtr, hdrLen, bodyPtr, bodyLen, bodyLen, 0) &&
            WinHttpReceiveResponse(hReq, nullptr)) {
            DWORD statusCode = 0;
            DWORD statusSize = sizeof(statusCode);
            WinHttpQueryHeaders(
                hReq,
                WINHTTP_QUERY_STATUS_CODE | WINHTTP_QUERY_FLAG_NUMBER,
                WINHTTP_HEADER_NAME_BY_INDEX,
                &statusCode,
                &statusSize,
                WINHTTP_NO_HEADER_INDEX);
            result.statusCode = statusCode;
            result.transportOk = true;

            while (true) {
                if (cancelFlag && cancelFlag->load(std::memory_order_acquire)) {
                    result.cancelled = true;
                    result.transportOk = false;
                    break;
                }
                DWORD available = 0;
                if (!WinHttpQueryDataAvailable(hReq, &available)) {
                    result.win32Error = GetLastError();
                    result.transportOk = false;
                    break;
                }
                if (available == 0) break;
                if (result.body.size() + available > TranslationConstants::kMaxHttpResponseBytes) {
                    result.win32Error = ERROR_BUFFER_OVERFLOW;
                    result.transportOk = false;
                    break;
                }
                const size_t offset = result.body.size();
                result.body.resize(offset + available);
                DWORD bytesRead = 0;
                if (!WinHttpReadData(hReq, result.body.data() + offset, available, &bytesRead)) {
                    result.win32Error = GetLastError();
                    result.transportOk = false;
                    break;
                }
                result.body.resize(offset + bytesRead);
                if (bytesRead == 0) break;
            }
        } else if (cancelFlag && cancelFlag->load(std::memory_order_acquire)) {
            result.cancelled = true;
        } else {
            result.win32Error = GetLastError();
        }
    } else if (cancelFlag && cancelFlag->load(std::memory_order_acquire)) {
        result.cancelled = true;
    } else {
        result.win32Error = GetLastError();
    }

    if (hReq) WinHttpCloseHandle(hReq);
    if (connection) WinHttpCloseHandle(connection);
    WinHttpCloseHandle(session);
    return result;
}

TranslationBatchResult RegionalTranslateProviders::executeRegionalProvider(
    std::string_view kind,
    const std::vector<std::string>& texts,
    const std::string& effectiveSourceLang,
    const std::string& effectiveTargetLang,
    const TranslationProfile& profile,
    int timeoutMs,
    const std::atomic<bool>* cancelFlag,
    const RegionalHttpExecutor& httpExecutor) {
    const IRegionalAdapter* adapter = lookupRegionalAdapter(kind);
    if (!adapter) {
        TranslationBatchResult err{};
        err.errorCode = "invalid_provider";
        err.errorDetail = "Unsupported regional provider kind: " + std::string(kind);
        return err;
    }
    if (texts.empty()) {
        TranslationBatchResult err{};
        err.errorCode = "empty_input";
        return err;
    }
    const RegionalHttpExecutor effectiveExec = httpExecutor
        ? httpExecutor
        : RegionalHttpExecutor([](const RegionalHttpRequest& r, const std::atomic<bool>* c) {
              return executeWinHttp(r, c);
          });
    return adapter->translate(
        texts, effectiveSourceLang, effectiveTargetLang, profile, timeoutMs, cancelFlag, effectiveExec);
}

} // namespace tools3000::core::translate

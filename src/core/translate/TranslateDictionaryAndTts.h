#pragma once
// ─────────────────────────────────────────────────────────────────────────────
// TranslateDictionaryAndTts.h — 单词词典 + SAPI5 零体积异步 TTS + 历史与生词本持久化
//
// 纯头文件模块 (Header-Only, 零 CMakeLists.txt 变更, 零外部新依赖库):
//   1. TranslateDictionary: 英语单词查词 (Free Dictionary API + AI JSON 兜底)
//   2. TtsPlayer:           懒启动后台 STA 线程复用 Windows 原生 SAPI5 COM 异步朗读
//   3. TranslateVault:      翻译历史 (上限 200) & 生词本 (上限 1000) 原子落盘 + CSV/Anki TSV 导出
// ─────────────────────────────────────────────────────────────────────────────

#ifndef TOOLS3000_CORE_TRANSLATE_TRANSLATEDICTIONARYANDTTS_H
#define TOOLS3000_CORE_TRANSLATE_TRANSLATEDICTIONARYANDTTS_H

#include "core/logger/Logger.h"
#include "core/translate/TranslationService.h"
#include "core/utils/WinUtils.h"

#include <windows.h>
#include <objbase.h>
#include <sapi.h>
#include <winhttp.h>
#include <wrl/client.h>

#include <nlohmann/json.hpp>

#include <algorithm>
#include <atomic>
#include <cctype>
#include <chrono>
#include <condition_variable>
#include <cstdint>
#include <cstring>
#include <cwchar>
#include <filesystem>
#include <fstream>
#include <mutex>
#include <sstream>
#include <string>
#include <string_view>
#include <thread>
#include <utility>
#include <vector>

namespace tools3000::core::translate {

namespace detail {

inline std::string dictTrimAscii(std::string_view sv) {
    size_t start = 0;
    while (start < sv.size() && std::isspace(static_cast<unsigned char>(sv[start]))) ++start;
    size_t end = sv.size();
    while (end > start && std::isspace(static_cast<unsigned char>(sv[end - 1]))) --end;
    return std::string(sv.substr(start, end - start));
}

inline std::string dictToLowerAscii(std::string_view sv) {
    std::string out(sv);
    std::transform(out.begin(), out.end(), out.begin(), [](unsigned char c) {
        return static_cast<char>(std::tolower(c));
    });
    return out;
}

inline std::string dictPercentEncode(std::string_view input) {
    static constexpr char kHex[] = "0123456789ABCDEF";
    std::string out;
    out.reserve(input.size() * 2u);
    for (unsigned char c : input) {
        if ((c >= 'A' && c <= 'Z') || (c >= 'a' && c <= 'z') ||
            (c >= '0' && c <= '9') || c == '-' || c == '_' || c == '.' || c == '~') {
            out.push_back(static_cast<char>(c));
        } else {
            out.push_back('%');
            out.push_back(kHex[(c >> 4) & 0x0F]);
            out.push_back(kHex[c & 0x0F]);
        }
    }
    return out;
}

inline int64_t dictUnixNowSeconds() noexcept {
    return static_cast<int64_t>(std::chrono::duration_cast<std::chrono::seconds>(
        std::chrono::system_clock::now().time_since_epoch()).count());
}

struct SimpleWinHttpResponse {
    bool transportOk = false;
    DWORD statusCode = 0;
    DWORD win32Error = 0;
    std::string body;
};

inline SimpleWinHttpResponse dictHttpRequest(
    std::string_view fullUrlUtf8,
    const wchar_t* method,
    const std::wstring& headers,
    const std::string& requestBody,
    int timeoutMs,
    size_t maxResponseBytes = 512u * 1024u) {
    SimpleWinHttpResponse out{};
    const std::wstring wUrl = WinUtils::utf8ToWstring(dictTrimAscii(fullUrlUtf8));
    if (wUrl.empty()) {
        out.win32Error = ERROR_INVALID_PARAMETER;
        return out;
    }

    URL_COMPONENTS uc{};
    uc.dwStructSize = sizeof(uc);
    uc.dwHostNameLength = static_cast<DWORD>(-1);
    uc.dwUrlPathLength = static_cast<DWORD>(-1);
    uc.dwExtraInfoLength = static_cast<DWORD>(-1);
    if (!WinHttpCrackUrl(wUrl.c_str(), static_cast<DWORD>(wUrl.size()), 0, &uc) ||
        (uc.nScheme != INTERNET_SCHEME_HTTPS && uc.nScheme != INTERNET_SCHEME_HTTP) ||
        !uc.lpszHostName || uc.dwHostNameLength == 0) {
        out.win32Error = ERROR_INVALID_PARAMETER;
        return out;
    }

    const std::wstring host(uc.lpszHostName, uc.dwHostNameLength);
    std::wstring pathAndQuery = (uc.lpszUrlPath && uc.dwUrlPathLength > 0)
        ? std::wstring(uc.lpszUrlPath, uc.dwUrlPathLength)
        : std::wstring(L"/");
    if (uc.lpszExtraInfo && uc.dwExtraInfoLength > 0) {
        pathAndQuery.append(uc.lpszExtraInfo, uc.dwExtraInfoLength);
    }

    const int clampedTimeout = std::clamp(timeoutMs, 1500, 30000);
    HINTERNET session = WinHttpOpen(
        L"Tools3000/1.4",
        WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY,
        WINHTTP_NO_PROXY_NAME,
        WINHTTP_NO_PROXY_BYPASS,
        0);
    if (!session) {
        session = WinHttpOpen(
            L"Tools3000/1.4",
            WINHTTP_ACCESS_TYPE_DEFAULT_PROXY,
            WINHTTP_NO_PROXY_NAME,
            WINHTTP_NO_PROXY_BYPASS,
            0);
    }
    if (!session) {
        out.win32Error = GetLastError();
        return out;
    }

    WinHttpSetTimeouts(session, clampedTimeout, clampedTimeout, clampedTimeout, clampedTimeout);
    HINTERNET conn = WinHttpConnect(session, host.c_str(), uc.nPort, 0);
    HINTERNET req = nullptr;
    if (conn) {
        const DWORD flags = (uc.nScheme == INTERNET_SCHEME_HTTPS) ? WINHTTP_FLAG_SECURE : 0;
        req = WinHttpOpenRequest(
            conn, method, pathAndQuery.c_str(), nullptr,
            WINHTTP_NO_REFERER, WINHTTP_DEFAULT_ACCEPT_TYPES, flags);
    }

    if (req) {
        const wchar_t* hdrPtr = headers.empty() ? WINHTTP_NO_ADDITIONAL_HEADERS : headers.c_str();
        const DWORD hdrLen = headers.empty() ? 0 : static_cast<DWORD>(headers.size());
        LPVOID bodyPtr = requestBody.empty()
            ? WINHTTP_NO_REQUEST_DATA
            : const_cast<char*>(requestBody.data());
        const DWORD bodyLen = static_cast<DWORD>(requestBody.size());

        if (WinHttpSendRequest(req, hdrPtr, hdrLen, bodyPtr, bodyLen, bodyLen, 0) &&
            WinHttpReceiveResponse(req, nullptr)) {
            DWORD statusCode = 0;
            DWORD statusSize = sizeof(statusCode);
            WinHttpQueryHeaders(
                req,
                WINHTTP_QUERY_STATUS_CODE | WINHTTP_QUERY_FLAG_NUMBER,
                WINHTTP_HEADER_NAME_BY_INDEX,
                &statusCode,
                &statusSize,
                WINHTTP_NO_HEADER_INDEX);
            out.statusCode = statusCode;
            out.transportOk = true;

            while (true) {
                DWORD avail = 0;
                if (!WinHttpQueryDataAvailable(req, &avail)) {
                    out.win32Error = GetLastError();
                    out.transportOk = false;
                    break;
                }
                if (avail == 0) break;
                if (out.body.size() + avail > maxResponseBytes) {
                    out.win32Error = ERROR_BUFFER_OVERFLOW;
                    out.transportOk = false;
                    break;
                }
                const size_t offset = out.body.size();
                out.body.resize(offset + avail);
                DWORD bytesRead = 0;
                if (!WinHttpReadData(req, out.body.data() + offset, avail, &bytesRead)) {
                    out.win32Error = GetLastError();
                    out.transportOk = false;
                    break;
                }
                out.body.resize(offset + bytesRead);
                if (bytesRead == 0) break;
            }
        } else {
            out.win32Error = GetLastError();
        }
    } else {
        out.win32Error = GetLastError();
    }

    if (req) WinHttpCloseHandle(req);
    if (conn) WinHttpCloseHandle(conn);
    WinHttpCloseHandle(session);
    return out;
}

inline std::string stripJsonFences(std::string_view raw) {
    std::string s = dictTrimAscii(raw);
    if (s.empty()) return {};
    const std::string low = dictToLowerAscii(s);
    const size_t closeThink = low.rfind("</think>");
    if (closeThink != std::string::npos) {
        s = dictTrimAscii(s.substr(closeThink + 8u));
    }
    if (s.rfind("```", 0) == 0) {
        const size_t nl = s.find('\n');
        if (nl != std::string::npos) {
            s = s.substr(nl + 1u);
            const size_t fence = s.rfind("```");
            if (fence != std::string::npos) {
                s = s.substr(0, fence);
            }
            s = dictTrimAscii(s);
        }
    }
    const size_t lbrace = s.find('{');
    const size_t rbrace = s.rfind('}');
    if (lbrace != std::string::npos && rbrace != std::string::npos && rbrace >= lbrace) {
        return s.substr(lbrace, rbrace - lbrace + 1u);
    }
    return s;
}

} // namespace detail

// ─────────────────────────────────────────────────────────────────────────────
// 1. 单词词典 (TranslateDictionary)
// ─────────────────────────────────────────────────────────────────────────────

struct DictMeaning {
    std::string partOfSpeech;
    std::vector<std::string> definitions;
    std::vector<std::string> examples;
};

struct WordLookupResult {
    bool success = false;
    bool isWord = false;
    std::string word;
    std::string phoneticUs;
    std::string phoneticUk;
    std::string audioUs;
    std::string audioUk;
    std::vector<DictMeaning> meanings;
    std::vector<std::string> forms;
    std::string source; // "dictionaryapi" | "ai_fallback"
    std::string error;
};

class TranslateDictionary final {
public:
    /// 严格判断去首尾空白后是否为单个英文词（长度 2..36，仅 ASCII 字母及词内连字符/撇号，不含空格与标点）
    static inline bool isLookupEligibleWord(std::string_view text) noexcept {
        size_t start = 0;
        while (start < text.size() && std::isspace(static_cast<unsigned char>(text[start]))) ++start;
        size_t end = text.size();
        while (end > start && std::isspace(static_cast<unsigned char>(text[end - 1]))) --end;

        const size_t len = end - start;
        if (len < 2u || len > 36u) return false;

        auto isAlpha = [](unsigned char c) noexcept {
            return (c >= 'A' && c <= 'Z') || (c >= 'a' && c <= 'z');
        };
        if (!isAlpha(static_cast<unsigned char>(text[start])) ||
            !isAlpha(static_cast<unsigned char>(text[end - 1]))) {
            return false;
        }

        size_t letterCount = 0;
        char prev = 0;
        for (size_t i = start; i < end; ++i) {
            const unsigned char c = static_cast<unsigned char>(text[i]);
            if (isAlpha(c)) {
                ++letterCount;
            } else if (c == '-' || c == '\'') {
                if (prev == '-' || prev == '\'') return false;
            } else {
                return false;
            }
            prev = static_cast<char>(c);
        }
        return letterCount >= 2u;
    }

    /// 纯离线解析 Free Dictionary API JSON 响应（支持完整离线单元测试）
    static inline WordLookupResult parseFreeDictionaryApiJson(
        std::string_view word,
        std::string_view body) {
        WordLookupResult res{};
        res.word = detail::dictTrimAscii(word);
        res.isWord = !res.word.empty();
        res.source = "dictionaryapi";

        try {
            const auto doc = nlohmann::json::parse(body.begin(), body.end());
            if (!doc.is_array() || doc.empty()) {
                res.error = "no_definitions";
                return res;
            }

            std::vector<std::string> genericPhonetics;
            std::vector<std::string> genericAudios;

            for (const auto& entry : doc) {
                if (!entry.is_object()) continue;
                if (entry.contains("word") && entry["word"].is_string()) {
                    const std::string w = detail::dictTrimAscii(entry["word"].get<std::string>());
                    if (!w.empty()) res.word = w;
                }
                if (entry.contains("phonetic") && entry["phonetic"].is_string()) {
                    const std::string ph = detail::dictTrimAscii(entry["phonetic"].get<std::string>());
                    if (!ph.empty()) genericPhonetics.push_back(ph);
                }

                if (entry.contains("phonetics") && entry["phonetics"].is_array()) {
                    for (const auto& phObj : entry["phonetics"]) {
                        if (!phObj.is_object()) continue;
                        const std::string phText = phObj.contains("text") && phObj["text"].is_string()
                            ? detail::dictTrimAscii(phObj["text"].get<std::string>())
                            : std::string();
                        const std::string phAudio = phObj.contains("audio") && phObj["audio"].is_string()
                            ? detail::dictTrimAscii(phObj["audio"].get<std::string>())
                            : std::string();
                        const std::string lowAudio = detail::dictToLowerAscii(phAudio);
                        const bool isUs = (lowAudio.find("-us.") != std::string::npos ||
                                           lowAudio.find("_us.") != std::string::npos ||
                                           lowAudio.find("/us/") != std::string::npos);
                        const bool isUk = (lowAudio.find("-uk.") != std::string::npos ||
                                           lowAudio.find("_uk.") != std::string::npos ||
                                           lowAudio.find("/uk/") != std::string::npos);
                        if (isUs) {
                            if (res.phoneticUs.empty() && !phText.empty()) res.phoneticUs = phText;
                            if (res.audioUs.empty() && !phAudio.empty()) res.audioUs = phAudio;
                        } else if (isUk) {
                            if (res.phoneticUk.empty() && !phText.empty()) res.phoneticUk = phText;
                            if (res.audioUk.empty() && !phAudio.empty()) res.audioUk = phAudio;
                        } else {
                            if (!phText.empty()) genericPhonetics.push_back(phText);
                            if (!phAudio.empty()) genericAudios.push_back(phAudio);
                        }
                    }
                }

                if (entry.contains("meanings") && entry["meanings"].is_array()) {
                    for (const auto& mObj : entry["meanings"]) {
                        if (!mObj.is_object()) continue;
                        const std::string pos = mObj.contains("partOfSpeech") && mObj["partOfSpeech"].is_string()
                            ? detail::dictTrimAscii(mObj["partOfSpeech"].get<std::string>())
                            : std::string();
                        if (!mObj.contains("definitions") || !mObj["definitions"].is_array()) continue;

                        DictMeaning* targetMeaning = nullptr;
                        for (auto& existing : res.meanings) {
                            if (existing.partOfSpeech == pos) {
                                targetMeaning = &existing;
                                break;
                            }
                        }
                        if (!targetMeaning) {
                            if (res.meanings.size() >= 6u) continue;
                            res.meanings.push_back(DictMeaning{pos, {}, {}});
                            targetMeaning = &res.meanings.back();
                        }

                        for (const auto& defObj : mObj["definitions"]) {
                            if (!defObj.is_object()) continue;
                            if (targetMeaning->definitions.size() < 4u &&
                                defObj.contains("definition") && defObj["definition"].is_string()) {
                                const std::string d = detail::dictTrimAscii(defObj["definition"].get<std::string>());
                                if (!d.empty() &&
                                    std::find(targetMeaning->definitions.begin(), targetMeaning->definitions.end(), d) ==
                                        targetMeaning->definitions.end()) {
                                    targetMeaning->definitions.push_back(d);
                                }
                            }
                            if (targetMeaning->examples.size() < 4u &&
                                defObj.contains("example") && defObj["example"].is_string()) {
                                const std::string ex = detail::dictTrimAscii(defObj["example"].get<std::string>());
                                if (!ex.empty() &&
                                    std::find(targetMeaning->examples.begin(), targetMeaning->examples.end(), ex) ==
                                        targetMeaning->examples.end()) {
                                    targetMeaning->examples.push_back(ex);
                                }
                            }
                        }
                    }
                }
            }

            // 清理空释义词性
            res.meanings.erase(
                std::remove_if(res.meanings.begin(), res.meanings.end(),
                               [](const DictMeaning& m) { return m.definitions.empty(); }),
                res.meanings.end());

            for (const auto& ph : genericPhonetics) {
                if (res.phoneticUs.empty()) {
                    res.phoneticUs = ph;
                } else if (res.phoneticUk.empty() && ph != res.phoneticUs) {
                    res.phoneticUk = ph;
                }
            }
            for (const auto& au : genericAudios) {
                if (res.audioUs.empty()) {
                    res.audioUs = au;
                } else if (res.audioUk.empty() && au != res.audioUs) {
                    res.audioUk = au;
                }
            }

            res.success = !res.meanings.empty();
            if (!res.success) {
                res.error = "no_definitions";
            }
        } catch (...) {
            res.success = false;
            res.error = "dictionary_json_parse_failed";
        }
        return res;
    }

    /// 联机查词：优先 Free Dictionary API，未命中或网络不可达时如已配置 AI 引擎则用简洁 JSON Prompt 兜底
    static inline WordLookupResult lookupWord(const std::string& rawWord, int timeoutMs = 6000) {
        WordLookupResult res{};
        const std::string cleaned = detail::dictTrimAscii(rawWord);
        if (!isLookupEligibleWord(cleaned)) {
            res.isWord = false;
            res.word = cleaned;
            res.error = "not_a_word";
            return res;
        }

        res.isWord = true;
        res.word = cleaned;
        const std::string lowerWord = detail::dictToLowerAscii(cleaned);
        const std::string url =
            "https://api.dictionaryapi.dev/api/v2/entries/en/" + detail::dictPercentEncode(lowerWord);

        const auto http = detail::dictHttpRequest(
            url, L"GET", L"Accept: application/json\r\n", "", timeoutMs);
        if (http.transportOk && http.statusCode >= 200 && http.statusCode < 300) {
            WordLookupResult parsed = parseFreeDictionaryApiJson(cleaned, http.body);
            if (parsed.success) {
                return parsed;
            }
        }

        // AI 引擎简洁 JSON 兜底（仅当用户已配置可用 AI 通道时尝试）
        WordLookupResult aiFallback = lookupWordViaAiFallback(cleaned, timeoutMs);
        if (aiFallback.success) {
            return aiFallback;
        }

        res.success = false;
        res.error = !http.transportOk
            ? ("network_error_" + std::to_string(http.win32Error))
            : ("http_" + std::to_string(http.statusCode));
        return res;
    }

private:
    static inline WordLookupResult parseAiFallbackJson(std::string_view word, std::string_view modelContent) {
        WordLookupResult res{};
        res.isWord = true;
        res.word = detail::dictTrimAscii(word);
        res.source = "ai_fallback";

        const std::string jsonStr = detail::stripJsonFences(modelContent);
        if (jsonStr.empty()) {
            res.error = "ai_empty_dict_json";
            return res;
        }
        try {
            const auto doc = nlohmann::json::parse(jsonStr);
            if (!doc.is_object()) {
                res.error = "ai_invalid_dict_json";
                return res;
            }
            if (doc.contains("phoneticUs") && doc["phoneticUs"].is_string()) {
                res.phoneticUs = detail::dictTrimAscii(doc["phoneticUs"].get<std::string>());
            }
            if (doc.contains("phoneticUk") && doc["phoneticUk"].is_string()) {
                res.phoneticUk = detail::dictTrimAscii(doc["phoneticUk"].get<std::string>());
            }
            if (doc.contains("forms") && doc["forms"].is_array()) {
                for (const auto& f : doc["forms"]) {
                    if (f.is_string() && res.forms.size() < 8u) {
                        const std::string s = detail::dictTrimAscii(f.get<std::string>());
                        if (!s.empty()) res.forms.push_back(s);
                    }
                }
            }
            if (doc.contains("meanings") && doc["meanings"].is_array()) {
                for (const auto& m : doc["meanings"]) {
                    if (!m.is_object() || res.meanings.size() >= 6u) continue;
                    DictMeaning item{};
                    item.partOfSpeech = m.value("partOfSpeech", "");
                    if (m.contains("definitions") && m["definitions"].is_array()) {
                        for (const auto& d : m["definitions"]) {
                            if (d.is_string() && item.definitions.size() < 4u) {
                                const std::string s = detail::dictTrimAscii(d.get<std::string>());
                                if (!s.empty()) item.definitions.push_back(s);
                            }
                        }
                    }
                    if (m.contains("examples") && m["examples"].is_array()) {
                        for (const auto& e : m["examples"]) {
                            if (e.is_string() && item.examples.size() < 4u) {
                                const std::string s = detail::dictTrimAscii(e.get<std::string>());
                                if (!s.empty()) item.examples.push_back(s);
                            }
                        }
                    }
                    if (!item.definitions.empty()) {
                        res.meanings.push_back(std::move(item));
                    }
                }
            }
            res.success = !res.meanings.empty();
            if (!res.success) res.error = "ai_no_meanings";
        } catch (...) {
            res.success = false;
            res.error = "ai_dict_parse_failed";
        }
        return res;
    }

    static inline WordLookupResult lookupWordViaAiFallback(const std::string& word, int timeoutMs) {
        WordLookupResult empty{};
        empty.isWord = true;
        empty.word = word;

        const TranslationSettings settings = TranslationService::instance().loadSettings();
        const std::string prompt =
            "Give a concise English dictionary entry for the word \"" + word + "\". "
            "Return ONLY valid JSON: "
            "{\"phoneticUs\":\"/.../\",\"phoneticUk\":\"/.../\",\"forms\":[\"...\"],"
            "\"meanings\":[{\"partOfSpeech\":\"noun\",\"definitions\":[\"...\"],\"examples\":[\"...\"]}]}. "
            "At most 3 meanings and 2 definitions each. No explanations or markdown fences.";

        if (settings.provider == TranslationConstants::kProviderClaude && !detail::dictTrimAscii(settings.claudeApiKey).empty()) {
            std::string url;
            const std::string base = detail::dictTrimAscii(settings.claudeBaseUrl).empty()
                ? std::string(TranslationConstants::kDefaultClaudeBaseUrl)
                : detail::dictTrimAscii(settings.claudeBaseUrl);
            if (!TranslationService::normalizeClaudeMessagesUrl(base, url)) return empty;
            const std::string model = detail::dictTrimAscii(settings.claudeModel).empty()
                ? std::string(TranslationConstants::kDefaultClaudeModel)
                : detail::dictTrimAscii(settings.claudeModel);
            const std::string payload = nlohmann::json{
                {"model", model},
                {"max_tokens", 768},
                {"temperature", 0.0},
                {"messages", nlohmann::json::array({
                    nlohmann::json{{"role", "user"}, {"content", prompt}}
                })}
            }.dump();
            const std::wstring headers =
                L"Content-Type: application/json; charset=utf-8\r\n"
                L"anthropic-version: 2023-06-01\r\n"
                L"x-api-key: " + WinUtils::utf8ToWstring(detail::dictTrimAscii(settings.claudeApiKey)) + L"\r\n";
            const auto http = detail::dictHttpRequest(url, L"POST", headers, payload, timeoutMs);
            if (!http.transportOk || http.statusCode < 200 || http.statusCode >= 300) return empty;
            try {
                const auto env = nlohmann::json::parse(http.body);
                if (env.is_object() && env.contains("content") && env["content"].is_array()) {
                    std::string text;
                    for (const auto& blk : env["content"]) {
                        if (blk.is_object() && blk.value("type", "") == "text" && blk["text"].is_string()) {
                            text += blk["text"].get<std::string>();
                        }
                    }
                    return parseAiFallbackJson(word, text);
                }
            } catch (...) {
            }
            return empty;
        }

        // OpenAI 兼容通道（非 Index-Translate 纯译模型且具备 API Key 或本机环回）
        if (!TranslationService::isKeylessPublicOpenAiUrl(settings.openaiBaseUrl)) {
            std::string url;
            if (!TranslationService::normalizeOpenAiChatUrl(settings.openaiBaseUrl, url)) return empty;
            const bool isLocal = TranslationService::isLoopbackHttpUrl(url);
            if (detail::dictTrimAscii(settings.openaiApiKey).empty() && !isLocal) return empty;
            const std::string model = detail::dictTrimAscii(settings.openaiModel).empty()
                ? std::string(TranslationConstants::kDefaultOpenAiModel)
                : detail::dictTrimAscii(settings.openaiModel);
            const std::string payload = nlohmann::json{
                {"model", model},
                {"temperature", 0.0},
                {"messages", nlohmann::json::array({
                    nlohmann::json{{"role", "user"}, {"content", prompt}}
                })}
            }.dump();
            std::wstring headers = L"Content-Type: application/json; charset=utf-8\r\n";
            if (!detail::dictTrimAscii(settings.openaiApiKey).empty()) {
                headers += L"Authorization: Bearer " + WinUtils::utf8ToWstring(detail::dictTrimAscii(settings.openaiApiKey)) + L"\r\n";
            }
            const auto http = detail::dictHttpRequest(url, L"POST", headers, payload, timeoutMs);
            if (!http.transportOk || http.statusCode < 200 || http.statusCode >= 300) return empty;
            std::string single;
            if (TranslationService::parseOpenAiSingleTextResponse(http.body, single)) {
                return parseAiFallbackJson(word, single);
            }
        }
        return empty;
    }
};

// ─────────────────────────────────────────────────────────────────────────────
// 2. 零体积异步 SAPI5 COM TTS 朗读器 (TtsPlayer)
// ─────────────────────────────────────────────────────────────────────────────

class TtsPlayer final {
public:
    static inline TtsPlayer& instance() {
        static TtsPlayer inst;
        return inst;
    }

    ~TtsPlayer() {
        shutdown();
    }

    /// 异步朗读 UTF-8 文本（rate 范围 -5..5，自动打断旧播报并按 langHint 挑选匹配系统语音）
    inline bool speakAsync(const std::string& textUtf8, const std::string& langHint = "", int rate = 0) {
        const std::string trimmed = detail::dictTrimAscii(textUtf8);
        if (trimmed.empty()) return false;

        std::wstring wide = WinUtils::utf8ToWstring(trimmed);
        constexpr size_t kMaxSpeakChars = 2000u;
        if (wide.size() > kMaxSpeakChars) {
            size_t cut = kMaxSpeakChars;
            if (cut > 0 && wide[cut - 1] >= 0xD800 && wide[cut - 1] <= 0xDBFF) {
                --cut;
            }
            wide.resize(cut);
        }
        if (wide.empty()) return false;

        const int clampedRate = std::clamp(rate, -5, 5);

        std::lock_guard<std::mutex> lock(m_mutex);
        if (m_shuttingDown) return false;
        ensureWorkerStartedLocked();

        m_pendingCmd = CommandType::Speak;
        m_pendingText = std::move(wide);
        m_pendingLangHint = langHint;
        m_pendingRate = clampedRate;
        m_hasPending = true;
        m_cv.notify_one();
        return true;
    }

    /// 立即中止当前朗读
    inline void stop() {
        std::lock_guard<std::mutex> lock(m_mutex);
        if (!m_workerStarted) return;
        m_pendingCmd = CommandType::Stop;
        m_pendingText.clear();
        m_hasPending = true;
        m_cv.notify_one();
    }

    /// 进程退出时优雅释放 SAPI5 COM 对象与后台线程（0 句柄泄漏）
    inline void shutdown() {
        std::thread workerToJoin;
        {
            std::lock_guard<std::mutex> lock(m_mutex);
            m_shuttingDown = true;
            if (m_workerStarted) {
                m_pendingCmd = CommandType::Exit;
                m_pendingText.clear();
                m_hasPending = true;
                m_cv.notify_one();
                workerToJoin = std::move(m_worker);
                m_workerStarted = false;
            }
        }
        if (workerToJoin.joinable()) {
            workerToJoin.join();
        }
    }

private:
    enum class CommandType : uint8_t {
        None = 0,
        Speak = 1,
        Stop = 2,
        Exit = 3,
    };

    TtsPlayer() = default;
    TtsPlayer(const TtsPlayer&) = delete;
    TtsPlayer& operator=(const TtsPlayer&) = delete;

    inline void ensureWorkerStartedLocked() {
        if (m_workerStarted) return;
        m_workerStarted = true;
        m_worker = std::thread([this]() { workerLoop(); });
    }

    static inline uint16_t resolveTargetLcid(std::string_view langHint, std::wstring_view text) noexcept {
        const std::string low = detail::dictToLowerAscii(detail::dictTrimAscii(langHint));
        if (!low.empty() && low != "auto") {
            if (low == "en-gb" || low == "en_gb") return 0x0809;
            if (low == "en" || low.rfind("en-", 0) == 0 || low.rfind("en_", 0) == 0) return 0x0409;
            if (low == "zh-tw" || low == "zh_tw" || low == "zh-hant" || low == "zh-hk") return 0x0404;
            if (low == "zh" || low.rfind("zh-", 0) == 0 || low.rfind("zh_", 0) == 0) return 0x0804;
            if (low == "ja" || low.rfind("ja-", 0) == 0) return 0x0411;
            if (low == "ko" || low.rfind("ko-", 0) == 0) return 0x0412;
            if (low == "fr" || low.rfind("fr-", 0) == 0) return 0x040C;
            if (low == "de" || low.rfind("de-", 0) == 0) return 0x0407;
            if (low == "es" || low.rfind("es-", 0) == 0) return 0x0C0A;
            if (low == "ru" || low.rfind("ru-", 0) == 0) return 0x0419;
            if (low == "pt" || low.rfind("pt-", 0) == 0) return 0x0416;
            if (low == "it" || low.rfind("it-", 0) == 0) return 0x0410;
            if (low == "ar" || low.rfind("ar-", 0) == 0) return 0x0401;
        }

        // 未给语种提示时按字符脚本轻量推断
        size_t han = 0, kana = 0, hangul = 0, latin = 0;
        for (wchar_t ch : text) {
            const uint32_t cp = static_cast<uint32_t>(ch);
            if ((cp >= 0x4E00 && cp <= 0x9FFF) || (cp >= 0x3400 && cp <= 0x4DBF)) ++han;
            else if ((cp >= 0x3040 && cp <= 0x30FF) || (cp >= 0x31F0 && cp <= 0x31FF)) ++kana;
            else if ((cp >= 0xAC00 && cp <= 0xD7AF) || (cp >= 0x1100 && cp <= 0x11FF)) ++hangul;
            else if ((cp >= 'A' && cp <= 'Z') || (cp >= 'a' && cp <= 'z')) ++latin;
        }
        if (kana > 0) return 0x0411;
        if (hangul > 0) return 0x0412;
        if (han > 0 && han * 3 >= (han + latin)) return 0x0804;
        if (latin > 0) return 0x0409;
        return 0;
    }

    static inline void selectBestVoiceToken(ISpVoice* voice, uint16_t targetLcid) {
        if (!voice) return;
        if (targetLcid == 0) {
            (void)voice->SetVoice(nullptr);
            return;
        }

        Microsoft::WRL::ComPtr<ISpObjectTokenCategory> category;
        if (FAILED(CoCreateInstance(
                __uuidof(SpObjectTokenCategory),
                nullptr,
                CLSCTX_ALL,
                __uuidof(ISpObjectTokenCategory),
                reinterpret_cast<void**>(category.GetAddressOf()))) ||
            !category) {
            return;
        }
        if (FAILED(category->SetId(SPCAT_VOICES, FALSE))) {
            return;
        }

        Microsoft::WRL::ComPtr<IEnumSpObjectTokens> enumTokens;
        if (FAILED(category->EnumTokens(nullptr, nullptr, enumTokens.GetAddressOf())) || !enumTokens) {
            return;
        }

        Microsoft::WRL::ComPtr<ISpObjectToken> exactMatch;
        Microsoft::WRL::ComPtr<ISpObjectToken> primaryMatch;
        const uint16_t targetPrimary = static_cast<uint16_t>(targetLcid & 0x03FFu);

        while (true) {
            Microsoft::WRL::ComPtr<ISpObjectToken> token;
            ULONG fetched = 0;
            if (FAILED(enumTokens->Next(1, token.GetAddressOf(), &fetched)) || fetched == 0 || !token) {
                break;
            }
            Microsoft::WRL::ComPtr<ISpDataKey> attrKey;
            if (FAILED(token->OpenKey(L"Attributes", attrKey.GetAddressOf())) || !attrKey) {
                continue;
            }
            LPWSTR langStr = nullptr;
            if (SUCCEEDED(attrKey->GetStringValue(L"Language", &langStr)) && langStr) {
                // Language 属性可能包含分号分隔的多个十六进制 LCID（如 "409;809"）
                const wchar_t* p = langStr;
                while (*p != L'\0') {
                    while (*p == L';' || *p == L' ') ++p;
                    if (*p == L'\0') break;
                    wchar_t* endPtr = nullptr;
                    const unsigned long lcidVal = std::wcstoul(p, &endPtr, 16);
                    if (endPtr == p) break;
                    const uint16_t lcid = static_cast<uint16_t>(lcidVal & 0xFFFFu);
                    if (lcid == targetLcid) {
                        exactMatch = token;
                        break;
                    }
                    if (!primaryMatch && (lcid & 0x03FFu) == targetPrimary) {
                        primaryMatch = token;
                    }
                    p = endPtr;
                }
                CoTaskMemFree(langStr);
            }
            if (exactMatch) break;
        }

        if (exactMatch) {
            (void)voice->SetVoice(exactMatch.Get());
        } else if (primaryMatch) {
            (void)voice->SetVoice(primaryMatch.Get());
        } else {
            (void)voice->SetVoice(nullptr);
        }
    }

    inline void workerLoop() {
        const HRESULT coHr = CoInitializeEx(nullptr, COINIT_APARTMENTTHREADED);
        const bool needUninit = (coHr == S_OK || coHr == S_FALSE);

        Microsoft::WRL::ComPtr<ISpVoice> voice;
        const HRESULT createHr = CoCreateInstance(
            __uuidof(SpVoice),
            nullptr,
            CLSCTX_ALL,
            __uuidof(ISpVoice),
            reinterpret_cast<void**>(voice.GetAddressOf()));
        if (FAILED(createHr) || !voice) {
            LOG_WARN("TtsPlayer: failed to create SAPI5 SpVoice COM instance (hr=0x{:08X})",
                     static_cast<uint32_t>(createHr));
        }

        uint16_t lastLcid = 0xFFFFu;
        while (true) {
            CommandType cmd = CommandType::None;
            std::wstring text;
            std::string langHint;
            int rate = 0;
            {
                std::unique_lock<std::mutex> lock(m_mutex);
                m_cv.wait(lock, [this]() { return m_hasPending; });
                cmd = m_pendingCmd;
                text = std::move(m_pendingText);
                langHint = std::move(m_pendingLangHint);
                rate = m_pendingRate;
                m_pendingCmd = CommandType::None;
                m_hasPending = false;
            }

            if (cmd == CommandType::Exit) {
                if (voice) {
                    (void)voice->Speak(L"", SPF_ASYNC | SPF_PURGEBEFORESPEAK, nullptr);
                }
                break;
            }
            if (!voice) continue;

            if (cmd == CommandType::Stop) {
                (void)voice->Speak(L"", SPF_ASYNC | SPF_PURGEBEFORESPEAK, nullptr);
            } else if (cmd == CommandType::Speak && !text.empty()) {
                const uint16_t targetLcid = resolveTargetLcid(langHint, text);
                if (targetLcid != lastLcid) {
                    selectBestVoiceToken(voice.Get(), targetLcid);
                    lastLcid = targetLcid;
                }
                (void)voice->SetRate(static_cast<long>(rate));
                (void)voice->Speak(
                    text.c_str(),
                    SPF_ASYNC | SPF_PURGEBEFORESPEAK | SPF_IS_NOT_XML,
                    nullptr);
            }
        }

        voice.Reset();
        if (needUninit) {
            CoUninitialize();
        }
    }

    std::mutex m_mutex;
    std::condition_variable m_cv;
    std::thread m_worker;
    bool m_workerStarted = false;
    bool m_shuttingDown = false;
    bool m_hasPending = false;
    CommandType m_pendingCmd = CommandType::None;
    std::wstring m_pendingText;
    std::string m_pendingLangHint;
    int m_pendingRate = 0;
};

// ─────────────────────────────────────────────────────────────────────────────
// 3. 翻译历史与生词本持久化仓库 (TranslateVault)
// ─────────────────────────────────────────────────────────────────────────────

struct TranslateHistoryEntry {
    uint64_t id = 0;
    int64_t timestampUnix = 0;
    std::string sourceText;
    std::string translatedText;
    std::string sourceLang;
    std::string targetLang;
    std::string providerUsed;
    std::string promptPreset;
};

struct VocabEntry {
    uint64_t id = 0;
    int64_t createdAtUnix = 0;
    std::string word;
    std::string phonetic;
    std::string translation;
    std::string note;
    std::string sourceLang;
    std::string targetLang;
};

class TranslateVault final {
public:
    static constexpr size_t kMaxHistoryEntries = 200u;
    static constexpr size_t kMaxVocabEntries = 1000u;

    static inline TranslateVault& instance() {
        static TranslateVault inst(WinUtils::getAppDataDirectory() / L"translate");
        return inst;
    }

    /// 支持传入独立存储目录（专供单元测试零污染隔离运行）
    explicit inline TranslateVault(std::filesystem::path storageDir)
        : m_storageDir(std::move(storageDir)) {}

    /// 添加翻译历史（与相邻重复原文自动合并更新并置顶，上限 200 条，原子落盘）
    inline uint64_t addHistory(
        const std::string& sourceText,
        const std::string& translatedText,
        const std::string& sourceLang,
        const std::string& targetLang,
        const std::string& providerUsed,
        const std::string& promptPreset = TranslationConstants::kPromptPresetAccurate) {
        const std::string src = detail::dictTrimAscii(sourceText);
        const std::string dst = detail::dictTrimAscii(translatedText);
        if (src.empty() || dst.empty()) return 0;

        std::lock_guard<std::mutex> lock(m_mutex);
        ensureHistoryLoadedLocked();

        const int64_t now = detail::dictUnixNowSeconds();
        if (!m_history.empty() && m_history.front().sourceText == src) {
            auto& top = m_history.front();
            top.timestampUnix = now;
            top.translatedText = dst;
            top.sourceLang = sourceLang;
            top.targetLang = targetLang;
            top.providerUsed = providerUsed;
            top.promptPreset = promptPreset;
            (void)saveHistoryLocked();
            return top.id;
        }

        // 若历史中存在完全同原文且同目标语的旧条，合并更新并置顶
        for (auto it = m_history.begin(); it != m_history.end(); ++it) {
            if (it->sourceText == src && it->targetLang == targetLang) {
                TranslateHistoryEntry merged = std::move(*it);
                m_history.erase(it);
                merged.timestampUnix = now;
                merged.translatedText = dst;
                merged.sourceLang = sourceLang;
                merged.providerUsed = providerUsed;
                merged.promptPreset = promptPreset;
                const uint64_t id = merged.id;
                m_history.insert(m_history.begin(), std::move(merged));
                (void)saveHistoryLocked();
                return id;
            }
        }

        TranslateHistoryEntry entry{};
        entry.id = ++m_nextHistoryId;
        entry.timestampUnix = now;
        entry.sourceText = src;
        entry.translatedText = dst;
        entry.sourceLang = sourceLang;
        entry.targetLang = targetLang;
        entry.providerUsed = providerUsed;
        entry.promptPreset = promptPreset;

        m_history.insert(m_history.begin(), std::move(entry));
        if (m_history.size() > kMaxHistoryEntries) {
            m_history.resize(kMaxHistoryEntries);
        }
        (void)saveHistoryLocked();
        return m_history.front().id;
    }

    inline std::vector<TranslateHistoryEntry> listHistory(int limit = 50) {
        std::lock_guard<std::mutex> lock(m_mutex);
        ensureHistoryLoadedLocked();
        if (limit <= 0 || static_cast<size_t>(limit) >= m_history.size()) {
            return m_history;
        }
        return std::vector<TranslateHistoryEntry>(
            m_history.begin(), m_history.begin() + static_cast<ptrdiff_t>(limit));
    }

    inline bool removeHistory(uint64_t id) {
        std::lock_guard<std::mutex> lock(m_mutex);
        ensureHistoryLoadedLocked();
        const size_t before = m_history.size();
        m_history.erase(
            std::remove_if(m_history.begin(), m_history.end(),
                           [id](const TranslateHistoryEntry& e) { return e.id == id; }),
            m_history.end());
        if (m_history.size() == before) return false;
        return saveHistoryLocked();
    }

    inline bool clearHistory() {
        std::lock_guard<std::mutex> lock(m_mutex);
        ensureHistoryLoadedLocked();
        m_history.clear();
        return saveHistoryLocked();
    }

    inline std::vector<VocabEntry> listVocab() {
        std::lock_guard<std::mutex> lock(m_mutex);
        ensureVocabLoadedLocked();
        return m_vocab;
    }

    inline bool isInVocab(std::string_view word) {
        const std::string key = normalizeVocabKey(word);
        if (key.empty()) return false;
        std::lock_guard<std::mutex> lock(m_mutex);
        ensureVocabLoadedLocked();
        for (const auto& item : m_vocab) {
            if (normalizeVocabKey(item.word) == key) {
                return true;
            }
        }
        return false;
    }

    inline bool toggleVocab(
        const std::string& word,
        const std::string& phonetic,
        const std::string& translation,
        const std::string& note,
        bool* outSaved = nullptr,
        const std::string& sourceLang = "",
        const std::string& targetLang = "") {
        const std::string cleanedWord = detail::dictTrimAscii(word);
        if (cleanedWord.empty()) {
            if (outSaved) *outSaved = false;
            return false;
        }
        const std::string key = normalizeVocabKey(cleanedWord);

        std::lock_guard<std::mutex> lock(m_mutex);
        ensureVocabLoadedLocked();

        for (auto it = m_vocab.begin(); it != m_vocab.end(); ++it) {
            if (normalizeVocabKey(it->word) == key) {
                m_vocab.erase(it);
                if (outSaved) *outSaved = false;
                return saveVocabLocked();
            }
        }

        VocabEntry entry{};
        entry.id = ++m_nextVocabId;
        entry.createdAtUnix = detail::dictUnixNowSeconds();
        entry.word = cleanedWord;
        entry.phonetic = detail::dictTrimAscii(phonetic);
        entry.translation = detail::dictTrimAscii(translation);
        entry.note = detail::dictTrimAscii(note);
        entry.sourceLang = sourceLang;
        entry.targetLang = targetLang;

        m_vocab.insert(m_vocab.begin(), std::move(entry));
        if (m_vocab.size() > kMaxVocabEntries) {
            m_vocab.resize(kMaxVocabEntries);
        }
        if (outSaved) *outSaved = true;
        return saveVocabLocked();
    }

    inline bool removeVocab(uint64_t id) {
        std::lock_guard<std::mutex> lock(m_mutex);
        ensureVocabLoadedLocked();
        const size_t before = m_vocab.size();
        m_vocab.erase(
            std::remove_if(m_vocab.begin(), m_vocab.end(),
                           [id](const VocabEntry& e) { return e.id == id; }),
            m_vocab.end());
        if (m_vocab.size() == before) return false;
        return saveVocabLocked();
    }

    inline bool clearVocab() {
        std::lock_guard<std::mutex> lock(m_mutex);
        ensureVocabLoadedLocked();
        m_vocab.clear();
        return saveVocabLocked();
    }

    /// 导出为严格 RFC 4180 转义的 UTF-8 CSV（可选 UTF-8 BOM 方便 Excel 直接打开）
    static inline std::string formatVocabAsCsv(
        const std::vector<VocabEntry>& items,
        bool withUtf8Bom = true) {
        auto escapeCsvField = [](std::string_view field) -> std::string {
            bool needQuote = false;
            for (char c : field) {
                if (c == ',' || c == '"' || c == '\r' || c == '\n') {
                    needQuote = true;
                    break;
                }
            }
            if (!needQuote) return std::string(field);
            std::string out;
            out.reserve(field.size() + 4u);
            out.push_back('"');
            for (char c : field) {
                if (c == '"') {
                    out += "\"\"";
                } else {
                    out.push_back(c);
                }
            }
            out.push_back('"');
            return out;
        };

        std::string csv;
        csv.reserve(items.size() * 96u + 64u);
        if (withUtf8Bom) {
            csv.append("\xEF\xBB\xBF", 3u);
        }
        csv += "Word,Phonetic,Translation,Note,SourceLang,TargetLang,CreatedAt\r\n";
        for (const auto& item : items) {
            csv += escapeCsvField(item.word);
            csv.push_back(',');
            csv += escapeCsvField(item.phonetic);
            csv.push_back(',');
            csv += escapeCsvField(item.translation);
            csv.push_back(',');
            csv += escapeCsvField(item.note);
            csv.push_back(',');
            csv += escapeCsvField(item.sourceLang);
            csv.push_back(',');
            csv += escapeCsvField(item.targetLang);
            csv.push_back(',');
            csv += std::to_string(item.createdAtUnix);
            csv += "\r\n";
        }
        return csv;
    }

    /// 导出为标准 Anki Tab-Separated 导入格式（Front\tBack，音标/释义/笔记换行转为 <br>，Tab 转空格）
    static inline std::string formatVocabAsAnkiTsv(const std::vector<VocabEntry>& items) {
        auto sanitizeAnkiField = [](std::string_view raw) -> std::string {
            std::string out;
            out.reserve(raw.size() + 8u);
            for (size_t i = 0; i < raw.size(); ++i) {
                const char c = raw[i];
                if (c == '\t') {
                    out.push_back(' ');
                } else if (c == '\r') {
                    if (i + 1u < raw.size() && raw[i + 1u] == '\n') {
                        ++i;
                    }
                    out += "<br>";
                } else if (c == '\n') {
                    out += "<br>";
                } else {
                    out.push_back(c);
                }
            }
            return out;
        };

        std::string tsv;
        tsv.reserve(items.size() * 96u);
        for (const auto& item : items) {
            const std::string front = sanitizeAnkiField(item.word);
            std::string back;
            if (!item.phonetic.empty()) {
                back += sanitizeAnkiField(item.phonetic);
            }
            if (!item.translation.empty()) {
                if (!back.empty()) back += "<br>";
                back += sanitizeAnkiField(item.translation);
            }
            if (!item.note.empty()) {
                if (!back.empty()) back += "<br>";
                back += sanitizeAnkiField(item.note);
            }
            tsv += front;
            tsv.push_back('\t');
            tsv += back;
            tsv.push_back('\n');
        }
        return tsv;
    }

private:
    static inline std::string normalizeVocabKey(std::string_view word) {
        const std::string trimmed = detail::dictTrimAscii(word);
        bool allAscii = true;
        for (unsigned char c : trimmed) {
            if (c >= 0x80u) {
                allAscii = false;
                break;
            }
        }
        return allAscii ? detail::dictToLowerAscii(trimmed) : trimmed;
    }

    inline std::filesystem::path historyFilePath() const {
        return m_storageDir / L"history.json";
    }

    inline std::filesystem::path vocabFilePath() const {
        return m_storageDir / L"vocab.json";
    }

    static inline bool readFileUtf8(const std::filesystem::path& filePath, std::string& outContent) {
        outContent.clear();
        std::error_code ec;
        if (!std::filesystem::exists(filePath, ec)) return false;
        std::ifstream in(filePath, std::ios::binary);
        if (!in.is_open()) return false;
        std::ostringstream ss;
        ss << in.rdbuf();
        outContent = ss.str();
        return true;
    }

    inline bool atomicWriteJsonFile(const std::filesystem::path& targetPath, const std::string& payload) const {
        std::error_code ec;
        std::filesystem::create_directories(m_storageDir, ec);
        return WinUtils::atomicWriteFileWithFlush(targetPath.wstring(), payload);
    }

    inline void ensureHistoryLoadedLocked() {
        if (m_historyLoaded) return;
        m_historyLoaded = true;
        std::string raw;
        if (!readFileUtf8(historyFilePath(), raw) || raw.empty()) return;
        try {
            const auto doc = nlohmann::json::parse(raw);
            if (!doc.is_object() || !doc.contains("items") || !doc["items"].is_array()) return;
            for (const auto& j : doc["items"]) {
                if (!j.is_object()) continue;
                TranslateHistoryEntry e{};
                e.id = j.value("id", static_cast<uint64_t>(0));
                e.timestampUnix = j.value("timestampUnix", static_cast<int64_t>(0));
                e.sourceText = j.value("sourceText", "");
                e.translatedText = j.value("translatedText", "");
                e.sourceLang = j.value("sourceLang", "");
                e.targetLang = j.value("targetLang", "");
                e.providerUsed = j.value("providerUsed", "");
                e.promptPreset = j.value("promptPreset", TranslationConstants::kPromptPresetAccurate);
                if (e.id == 0) e.id = ++m_nextHistoryId;
                else if (e.id > m_nextHistoryId) m_nextHistoryId = e.id;
                if (!e.sourceText.empty() && !e.translatedText.empty()) {
                    m_history.push_back(std::move(e));
                }
                if (m_history.size() >= kMaxHistoryEntries) break;
            }
        } catch (...) {
            LOG_WARN("TranslateVault: failed to parse history.json, starting fresh");
        }
    }

    inline bool saveHistoryLocked() const {
        nlohmann::json arr = nlohmann::json::array();
        for (const auto& e : m_history) {
            arr.push_back(nlohmann::json{
                {"id", e.id},
                {"timestampUnix", e.timestampUnix},
                {"sourceText", WinUtils::sanitizeUtf8(e.sourceText)},
                {"translatedText", WinUtils::sanitizeUtf8(e.translatedText)},
                {"sourceLang", e.sourceLang},
                {"targetLang", e.targetLang},
                {"providerUsed", e.providerUsed},
                {"promptPreset", e.promptPreset}
            });
        }
        const nlohmann::json doc = {
            {"schemaVersion", 1},
            {"items", arr}
        };
        return atomicWriteJsonFile(historyFilePath(), doc.dump(2));
    }

    inline void ensureVocabLoadedLocked() {
        if (m_vocabLoaded) return;
        m_vocabLoaded = true;
        std::string raw;
        if (!readFileUtf8(vocabFilePath(), raw) || raw.empty()) return;
        try {
            const auto doc = nlohmann::json::parse(raw);
            if (!doc.is_object() || !doc.contains("items") || !doc["items"].is_array()) return;
            for (const auto& j : doc["items"]) {
                if (!j.is_object()) continue;
                VocabEntry e{};
                e.id = j.value("id", static_cast<uint64_t>(0));
                e.createdAtUnix = j.value("createdAtUnix", static_cast<int64_t>(0));
                e.word = j.value("word", "");
                e.phonetic = j.value("phonetic", "");
                e.translation = j.value("translation", "");
                e.note = j.value("note", "");
                e.sourceLang = j.value("sourceLang", "");
                e.targetLang = j.value("targetLang", "");
                if (e.id == 0) e.id = ++m_nextVocabId;
                else if (e.id > m_nextVocabId) m_nextVocabId = e.id;
                if (!e.word.empty()) {
                    m_vocab.push_back(std::move(e));
                }
                if (m_vocab.size() >= kMaxVocabEntries) break;
            }
        } catch (...) {
            LOG_WARN("TranslateVault: failed to parse vocab.json, starting fresh");
        }
    }

    inline bool saveVocabLocked() const {
        nlohmann::json arr = nlohmann::json::array();
        for (const auto& e : m_vocab) {
            arr.push_back(nlohmann::json{
                {"id", e.id},
                {"createdAtUnix", e.createdAtUnix},
                {"word", WinUtils::sanitizeUtf8(e.word)},
                {"phonetic", WinUtils::sanitizeUtf8(e.phonetic)},
                {"translation", WinUtils::sanitizeUtf8(e.translation)},
                {"note", WinUtils::sanitizeUtf8(e.note)},
                {"sourceLang", e.sourceLang},
                {"targetLang", e.targetLang}
            });
        }
        const nlohmann::json doc = {
            {"schemaVersion", 1},
            {"items", arr}
        };
        return atomicWriteJsonFile(vocabFilePath(), doc.dump(2));
    }

    std::filesystem::path m_storageDir;
    std::mutex m_mutex;
    bool m_historyLoaded = false;
    bool m_vocabLoaded = false;
    uint64_t m_nextHistoryId = 0;
    uint64_t m_nextVocabId = 0;
    std::vector<TranslateHistoryEntry> m_history;
    std::vector<VocabEntry> m_vocab;
};

} // namespace tools3000::core::translate

#endif // TOOLS3000_CORE_TRANSLATE_TRANSLATEDICTIONARYANDTTS_H

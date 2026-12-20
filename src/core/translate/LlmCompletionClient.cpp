// ─────────────────────────────────────────────────────────────────────────────
// LlmCompletionClient.cpp — 跨模块通用大模型结构化补全客户端与待办 AI IPC 注册
// ─────────────────────────────────────────────────────────────────────────────

#include "core/translate/LlmCompletionClient.h"

#include "core/ipc/MessageBridge.h"
#include "core/logger/Logger.h"
#include "core/translate/TranslationService.h"

#include <Windows.h>
#include <winhttp.h>
#include <nlohmann/json.hpp>

#include <algorithm>
#include <cctype>
#include <chrono>
#include <cstring>

namespace tools3000::core::translate {

namespace {

using json = nlohmann::json;

constexpr const wchar_t* kLlmUserAgent = L"Tools3000-LlmClient/1.0";
constexpr int kMinLlmTimeoutMs = 8000;
constexpr int kMaxLlmTimeoutMs = 45000;
constexpr size_t kMaxLlmResponseBytes = 2u * 1024u * 1024u;
constexpr size_t kMaxDraftTasks = 20u;
constexpr size_t kMaxDraftSteps = 10u;

std::string trimAscii(std::string_view sv) {
    size_t start = 0;
    while (start < sv.size() && std::isspace(static_cast<unsigned char>(sv[start]))) {
        ++start;
    }
    size_t end = sv.size();
    while (end > start && std::isspace(static_cast<unsigned char>(sv[end - 1]))) {
        --end;
    }
    return std::string(sv.substr(start, end - start));
}

std::string toLowerAscii(std::string_view sv) {
    std::string out(sv);
    for (char& ch : out) {
        ch = static_cast<char>(std::tolower(static_cast<unsigned char>(ch)));
    }
    return out;
}

std::wstring utf8ToWide(std::string_view utf8) {
    if (utf8.empty()) return {};
    const int needed = MultiByteToWideChar(
        CP_UTF8, 0, utf8.data(), static_cast<int>(utf8.size()), nullptr, 0);
    if (needed <= 0) return {};
    std::wstring wide(static_cast<size_t>(needed), L'\0');
    MultiByteToWideChar(
        CP_UTF8, 0, utf8.data(), static_cast<int>(utf8.size()), wide.data(), needed);
    return wide;
}

bool isValidIsoDate(std::string_view s) {
    if (s.size() != 10) return false;
    for (size_t i = 0; i < 10; ++i) {
        if (i == 4 || i == 7) {
            if (s[i] != '-') return false;
        } else if (!std::isdigit(static_cast<unsigned char>(s[i]))) {
            return false;
        }
    }
    return true;
}

bool isValidReminderPrefix(std::string_view s) {
    if (s.size() < 16) return false;
    return isValidIsoDate(s.substr(0, 10)) && (s[10] == 'T' || s[10] == ' ') &&
           std::isdigit(static_cast<unsigned char>(s[11])) &&
           std::isdigit(static_cast<unsigned char>(s[12])) && s[13] == ':' &&
           std::isdigit(static_cast<unsigned char>(s[14])) &&
           std::isdigit(static_cast<unsigned char>(s[15]));
}

std::string normalizeRecurrenceToken(std::string_view raw) {
    const std::string low = toLowerAscii(trimAscii(raw));
    if (low == "daily" || low == "weekdays" || low == "weekly" || low == "monthly" ||
        low == "yearly") {
        return low;
    }
    if (low == "workdays") return "weekdays";
    if (low == "annual" || low == "annually") return "yearly";
    return "none";
}

std::string stripLeadingBulletOrNumber(std::string_view raw) {
    std::string s = trimAscii(raw);
    if (s.empty()) return s;
    // 剥离 "- " / "* " / "• "
    if ((s[0] == '-' || s[0] == '*') && s.size() >= 2 && s[1] == ' ') {
        return trimAscii(std::string_view(s).substr(2));
    }
    // 剥离 "1. " / "2) " / "3、"
    size_t i = 0;
    while (i < s.size() && std::isdigit(static_cast<unsigned char>(s[i]))) {
        ++i;
    }
    if (i > 0 && i < s.size()) {
        if (s[i] == '.' || s[i] == ')') {
            return trimAscii(std::string_view(s).substr(i + 1));
        }
        // UTF-8 中文顿号 "、" (E3 80 81)
        if (i + 3 <= s.size() && static_cast<unsigned char>(s[i]) == 0xE3 &&
            static_cast<unsigned char>(s[i + 1]) == 0x80 &&
            static_cast<unsigned char>(s[i + 2]) == 0x81) {
            return trimAscii(std::string_view(s).substr(i + 3));
        }
    }
    return s;
}

std::string stripThinkBlocks(std::string_view text) {
    std::string out(text);
    while (true) {
        const size_t openPos = out.find("<think>");
        if (openPos == std::string::npos) break;
        const size_t closePos = out.find("</think>", openPos + 7);
        if (closePos == std::string::npos) {
            out.erase(openPos);
            break;
        }
        out.erase(openPos, (closePos + 8) - openPos);
    }
    return out;
}

bool tryBuildSpecFromProfile(
    const TranslationProfile& prof,
    int defaultTimeoutMs,
    LlmEndpointSpec& outSpec) {
    if (!prof.enabled) return false;
    const std::string kind = TranslationService::normalizeProfileKind(prof.kind);
    if (kind == TranslationConstants::kProviderOpenAiCompatible) {
        const std::string rawUrl = prof.baseUrl.empty()
            ? std::string(TranslationConstants::kDefaultOpenAiBaseUrl)
            : prof.baseUrl;
        std::string fullUrl;
        if (!TranslationService::normalizeOpenAiChatUrl(rawUrl, fullUrl)) {
            return false;
        }
        // 严格过滤专职翻译的免费免 Key 端点（如 Bilibili Index-Translate-9B）
        if (TranslationService::isKeylessPublicOpenAiUrl(fullUrl)) {
            return false;
        }
        const bool isLocal = TranslationService::isLoopbackHttpUrl(fullUrl);
        if (prof.apiKey.empty() && !isLocal) {
            return false;
        }
        outSpec = {};
        outSpec.available = true;
        outSpec.isClaude = false;
        outSpec.profileId = prof.id;
        outSpec.displayName = prof.displayName.empty() ? "OpenAI Compatible" : prof.displayName;
        outSpec.fullUrl = std::move(fullUrl);
        outSpec.model = prof.model.empty()
            ? std::string(TranslationConstants::kDefaultOpenAiModel)
            : prof.model;
        outSpec.apiKey = prof.apiKey;
        outSpec.timeoutMs = std::clamp(defaultTimeoutMs, kMinLlmTimeoutMs, kMaxLlmTimeoutMs);
        return true;
    }

    if (kind == TranslationConstants::kProviderClaude) {
        if (prof.apiKey.empty()) return false;
        const std::string rawUrl = prof.baseUrl.empty()
            ? std::string(TranslationConstants::kDefaultClaudeBaseUrl)
            : prof.baseUrl;
        std::string fullUrl;
        if (!TranslationService::normalizeClaudeMessagesUrl(rawUrl, fullUrl)) {
            return false;
        }
        outSpec = {};
        outSpec.available = true;
        outSpec.isClaude = true;
        outSpec.profileId = prof.id;
        outSpec.displayName = prof.displayName.empty() ? "Claude" : prof.displayName;
        outSpec.fullUrl = std::move(fullUrl);
        outSpec.model = prof.model.empty()
            ? std::string(TranslationConstants::kDefaultClaudeModel)
            : prof.model;
        outSpec.apiKey = prof.apiKey;
        outSpec.timeoutMs = std::clamp(defaultTimeoutMs, kMinLlmTimeoutMs, kMaxLlmTimeoutMs);
        return true;
    }
    return false;
}

struct ParsedUrl {
    bool valid = false;
    bool isHttps = true;
    INTERNET_PORT port = INTERNET_DEFAULT_HTTPS_PORT;
    std::wstring host;
    std::wstring pathAndQuery;
};

ParsedUrl parseHttpUrl(std::string_view utf8Url) {
    ParsedUrl out{};
    const std::wstring wide = utf8ToWide(utf8Url);
    if (wide.empty()) return out;

    URL_COMPONENTS uc{};
    uc.dwStructSize = sizeof(uc);
    uc.dwHostNameLength = static_cast<DWORD>(-1);
    uc.dwUrlPathLength = static_cast<DWORD>(-1);
    uc.dwExtraInfoLength = static_cast<DWORD>(-1);
    if (!WinHttpCrackUrl(wide.c_str(), static_cast<DWORD>(wide.size()), 0, &uc)) {
        return out;
    }
    if (uc.nScheme != INTERNET_SCHEME_HTTPS && uc.nScheme != INTERNET_SCHEME_HTTP) {
        return out;
    }
    if (!uc.lpszHostName || uc.dwHostNameLength == 0) {
        return out;
    }
    out.isHttps = (uc.nScheme == INTERNET_SCHEME_HTTPS);
    out.port = uc.nPort;
    out.host.assign(uc.lpszHostName, uc.dwHostNameLength);
    if (uc.lpszUrlPath && uc.dwUrlPathLength > 0) {
        out.pathAndQuery.assign(uc.lpszUrlPath, uc.dwUrlPathLength);
    } else {
        out.pathAndQuery = L"/";
    }
    if (uc.lpszExtraInfo && uc.dwExtraInfoLength > 0) {
        out.pathAndQuery.append(uc.lpszExtraInfo, uc.dwExtraInfoLength);
    }
    out.valid = true;
    return out;
}

struct HttpPostResult {
    bool transportOk = false;
    bool cancelled = false;
    DWORD statusCode = 0;
    DWORD win32Error = 0;
    std::string body;
};

HttpPostResult winHttpPostJson(
    const ParsedUrl& url,
    const std::wstring& extraHeaders,
    const std::string& body,
    int timeoutMs,
    const std::atomic<bool>* cancelFlag) {
    HttpPostResult res{};
    if (!url.valid) {
        res.win32Error = ERROR_INVALID_PARAMETER;
        return res;
    }
    if (cancelFlag && cancelFlag->load(std::memory_order_acquire)) {
        res.cancelled = true;
        return res;
    }

    const int clampedTimeout = std::clamp(timeoutMs, kMinLlmTimeoutMs, kMaxLlmTimeoutMs);
    HINTERNET session = WinHttpOpen(
        kLlmUserAgent,
        WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY,
        WINHTTP_NO_PROXY_NAME,
        WINHTTP_NO_PROXY_BYPASS,
        0);
    if (!session) {
        session = WinHttpOpen(
            kLlmUserAgent,
            WINHTTP_ACCESS_TYPE_DEFAULT_PROXY,
            WINHTTP_NO_PROXY_NAME,
            WINHTTP_NO_PROXY_BYPASS,
            0);
    }
    if (!session) {
        res.win32Error = GetLastError();
        return res;
    }

    WinHttpSetTimeouts(session, clampedTimeout, clampedTimeout, clampedTimeout, clampedTimeout);
    HINTERNET connection = WinHttpConnect(session, url.host.c_str(), url.port, 0);
    HINTERNET request = nullptr;
    if (connection && !(cancelFlag && cancelFlag->load(std::memory_order_acquire))) {
        const DWORD flags = url.isHttps ? WINHTTP_FLAG_SECURE : 0;
        request = WinHttpOpenRequest(
            connection,
            L"POST",
            url.pathAndQuery.c_str(),
            nullptr,
            WINHTTP_NO_REFERER,
            WINHTTP_DEFAULT_ACCEPT_TYPES,
            flags);
    }

    if (request) {
        const wchar_t* hdrPtr = extraHeaders.empty() ? WINHTTP_NO_ADDITIONAL_HEADERS : extraHeaders.c_str();
        const DWORD hdrLen = extraHeaders.empty() ? 0 : static_cast<DWORD>(extraHeaders.size());
        LPVOID bodyPtr = body.empty() ? WINHTTP_NO_REQUEST_DATA : const_cast<char*>(body.data());
        const DWORD bodyLen = static_cast<DWORD>(body.size());

        if (!(cancelFlag && cancelFlag->load(std::memory_order_acquire)) &&
            WinHttpSendRequest(request, hdrPtr, hdrLen, bodyPtr, bodyLen, bodyLen, 0) &&
            WinHttpReceiveResponse(request, nullptr)) {
            DWORD statusCode = 0;
            DWORD statusSize = sizeof(statusCode);
            WinHttpQueryHeaders(
                request,
                WINHTTP_QUERY_STATUS_CODE | WINHTTP_QUERY_FLAG_NUMBER,
                WINHTTP_HEADER_NAME_BY_INDEX,
                &statusCode,
                &statusSize,
                WINHTTP_NO_HEADER_INDEX);
            res.statusCode = statusCode;
            res.transportOk = true;

            while (true) {
                if (cancelFlag && cancelFlag->load(std::memory_order_acquire)) {
                    res.cancelled = true;
                    break;
                }
                DWORD avail = 0;
                if (!WinHttpQueryDataAvailable(request, &avail)) {
                    res.win32Error = GetLastError();
                    break;
                }
                if (avail == 0) break;
                if (res.body.size() + avail > kMaxLlmResponseBytes) {
                    res.win32Error = ERROR_INSUFFICIENT_BUFFER;
                    break;
                }
                const size_t offset = res.body.size();
                res.body.resize(offset + avail);
                DWORD readBytes = 0;
                if (!WinHttpReadData(request, res.body.data() + offset, avail, &readBytes)) {
                    res.win32Error = GetLastError();
                    res.body.resize(offset);
                    break;
                }
                res.body.resize(offset + readBytes);
                if (readBytes == 0) break;
            }
        } else {
            if (cancelFlag && cancelFlag->load(std::memory_order_acquire)) {
                res.cancelled = true;
            } else {
                res.win32Error = GetLastError();
            }
        }
    } else {
        if (cancelFlag && cancelFlag->load(std::memory_order_acquire)) {
            res.cancelled = true;
        } else {
            res.win32Error = GetLastError();
        }
    }

    if (request) WinHttpCloseHandle(request);
    if (connection) WinHttpCloseHandle(connection);
    WinHttpCloseHandle(session);
    return res;
}

bool extractAssistantTextFromHttpBody(
    bool isClaude,
    std::string_view httpBody,
    std::string& outText,
    std::string& outError) {
    const json parsed = json::parse(httpBody, nullptr, false);
    if (parsed.is_discarded() || !parsed.is_object()) {
        outError = "invalid_json_response";
        return false;
    }

    if (isClaude) {
        if (parsed.contains("content") && parsed["content"].is_array()) {
            std::string joined;
            for (const auto& block : parsed["content"]) {
                if (block.is_object() && block.value("type", "") == "text" &&
                    block.contains("text") && block["text"].is_string()) {
                    if (!joined.empty()) joined.push_back('\n');
                    joined += block["text"].get<std::string>();
                }
            }
            if (!joined.empty()) {
                outText = std::move(joined);
                return true;
            }
        }
        outError = "claude_empty_content";
        return false;
    }

    if (parsed.contains("choices") && parsed["choices"].is_array() && !parsed["choices"].empty()) {
        const auto& first = parsed["choices"][0];
        if (first.is_object() && first.contains("message") && first["message"].is_object()) {
            const auto& msg = first["message"];
            if (msg.contains("content") && msg["content"].is_string()) {
                outText = msg["content"].get<std::string>();
                if (!outText.empty()) return true;
            }
        }
    }
    outError = "openai_empty_content";
    return false;
}

json draftToJson(const ParsedTodoDraft& d) {
    return {
        {"title", d.title},
        {"due_date", d.dueDate},
        {"reminder_at", d.reminderAt},
        {"recurrence", d.recurrence.empty() ? "none" : d.recurrence},
        {"important", d.important},
        {"in_my_day", d.inMyDay},
        {"list_hint", d.listHint},
        {"tags", d.tags},
        {"steps", d.steps},
        {"note", d.note},
    };
}

}  // namespace

LlmEndpointSpec LlmCompletionClient::selectBestLlmProfile(const TranslationSettings& settings) {
    LlmEndpointSpec spec{};

    // 1. 优先检查当前激活槽位（若本身就是通用大模型）
    if (const TranslationProfile* active = TranslationService::resolveActiveProfile(settings)) {
        if (tryBuildSpecFromProfile(*active, settings.timeoutMs, spec)) {
            return spec;
        }
    }

    // 2. 按 priority 升序遍历所有已启用的多服务槽位
    std::vector<const TranslationProfile*> sorted;
    sorted.reserve(settings.profiles.size());
    for (const auto& p : settings.profiles) {
        if (p.enabled) sorted.push_back(&p);
    }
    std::stable_sort(sorted.begin(), sorted.end(), [](const TranslationProfile* a, const TranslationProfile* b) {
        return a->priority < b->priority;
    });
    for (const TranslationProfile* p : sorted) {
        if (tryBuildSpecFromProfile(*p, settings.timeoutMs, spec)) {
            return spec;
        }
    }

    // 3. 兜底检查历史顶层 OpenAI / Claude 字段
    if (!settings.openaiBaseUrl.empty()) {
        TranslationProfile legacy{};
        legacy.id = TranslationConstants::kProfileIdOpenAiLegacy;
        legacy.kind = TranslationConstants::kProviderOpenAiCompatible;
        legacy.displayName = settings.openaiModel.empty() ? "OpenAI Compatible" : settings.openaiModel;
        legacy.baseUrl = settings.openaiBaseUrl;
        legacy.model = settings.openaiModel;
        legacy.apiKey = settings.openaiApiKey;
        legacy.enabled = true;
        if (tryBuildSpecFromProfile(legacy, settings.timeoutMs, spec)) {
            return spec;
        }
    }
    if (!settings.claudeApiKey.empty()) {
        TranslationProfile legacy{};
        legacy.id = TranslationConstants::kProfileIdClaudeLegacy;
        legacy.kind = TranslationConstants::kProviderClaude;
        legacy.displayName = settings.claudeModel.empty() ? "Claude" : settings.claudeModel;
        legacy.baseUrl = settings.claudeBaseUrl;
        legacy.model = settings.claudeModel;
        legacy.apiKey = settings.claudeApiKey;
        legacy.enabled = true;
        if (tryBuildSpecFromProfile(legacy, settings.timeoutMs, spec)) {
            return spec;
        }
    }

    spec.available = false;
    spec.unavailableReason = "not_configured";
    return spec;
}

std::string LlmCompletionClient::extractJsonPayload(std::string_view rawModelText) {
    std::string cleaned = stripThinkBlocks(rawModelText);

    // 1. 优先解包 Markdown ```json ... ``` 或 ``` ... ``` 代码块
    const size_t fenceStart = cleaned.find("```");
    if (fenceStart != std::string::npos) {
        size_t contentStart = cleaned.find('\n', fenceStart + 3);
        if (contentStart != std::string::npos) {
            ++contentStart;
            const size_t fenceEnd = cleaned.find("```", contentStart);
            if (fenceEnd != std::string::npos && fenceEnd > contentStart) {
                cleaned = cleaned.substr(contentStart, fenceEnd - contentStart);
            }
        }
    }

    // 2. 扫描首个 '{' 或 '[' 并做字符串感知括号配对，容忍模型在前后附带解释文字
    size_t startPos = std::string::npos;
    char openChar = '\0';
    char closeChar = '\0';
    for (size_t i = 0; i < cleaned.size(); ++i) {
        if (cleaned[i] == '{' || cleaned[i] == '[') {
            startPos = i;
            openChar = cleaned[i];
            closeChar = (openChar == '{') ? '}' : ']';
            break;
        }
    }
    if (startPos == std::string::npos) {
        return trimAscii(cleaned);
    }

    int depth = 0;
    bool inString = false;
    bool escaped = false;
    for (size_t i = startPos; i < cleaned.size(); ++i) {
        const char ch = cleaned[i];
        if (inString) {
            if (escaped) {
                escaped = false;
            } else if (ch == '\\') {
                escaped = true;
            } else if (ch == '"') {
                inString = false;
            }
            continue;
        }
        if (ch == '"') {
            inString = true;
            continue;
        }
        if (ch == openChar) {
            ++depth;
        } else if (ch == closeChar) {
            --depth;
            if (depth == 0) {
                return cleaned.substr(startPos, i - startPos + 1);
            }
        }
    }

    return trimAscii(std::string_view(cleaned).substr(startPos));
}

bool LlmCompletionClient::parseTodoAiParseResponse(
    std::string_view rawModelText,
    std::vector<ParsedTodoDraft>& outDrafts,
    std::string& outError) {
    outDrafts.clear();
    outError.clear();

    const std::string payload = extractJsonPayload(rawModelText);
    const json parsed = json::parse(payload, nullptr, false);
    if (parsed.is_discarded()) {
        outError = "invalid_json";
        return false;
    }

    const json* arrPtr = nullptr;
    if (parsed.is_array()) {
        arrPtr = &parsed;
    } else if (parsed.is_object() && parsed.contains("tasks") && parsed["tasks"].is_array()) {
        arrPtr = &parsed["tasks"];
    } else if (parsed.is_object() && parsed.contains("title") && parsed["title"].is_string()) {
        // 兼容模型单条直接返回 JSON 对象
        json wrapped = json::array();
        wrapped.push_back(parsed);
        return parseTodoAiParseResponse(wrapped.dump(), outDrafts, outError);
    }

    if (!arrPtr) {
        outError = "missing_tasks_array";
        return false;
    }

    for (const auto& item : *arrPtr) {
        if (!item.is_object()) continue;
        std::string title = trimAscii(item.value("title", ""));
        if (title.empty()) continue;

        ParsedTodoDraft draft{};
        draft.title = std::move(title);

        const std::string due = trimAscii(item.value("due_date", ""));
        if (isValidIsoDate(due)) {
            draft.dueDate = due;
        }
        std::string rem = trimAscii(item.value("reminder_at", ""));
        if (isValidReminderPrefix(rem)) {
            rem[10] = 'T';
            draft.reminderAt = rem.substr(0, 16);
        }
        draft.recurrence = normalizeRecurrenceToken(item.value("recurrence", "none"));
        draft.important = item.value("important", false);
        draft.inMyDay = item.value("in_my_day", false);
        draft.listHint = trimAscii(item.value("list_hint", ""));
        draft.note = trimAscii(item.value("note", ""));

        if (item.contains("tags") && item["tags"].is_array()) {
            for (const auto& tg : item["tags"]) {
                if (!tg.is_string()) continue;
                std::string cleanTag = trimAscii(tg.get<std::string>());
                if (!cleanTag.empty() && cleanTag[0] == '#') {
                    cleanTag = trimAscii(std::string_view(cleanTag).substr(1));
                }
                if (cleanTag.empty()) continue;
                const std::string low = toLowerAscii(cleanTag);
                const bool dup = std::any_of(draft.tags.begin(), draft.tags.end(), [&](const std::string& e) {
                    return toLowerAscii(e) == low;
                });
                if (!dup && draft.tags.size() < 8) {
                    draft.tags.push_back(std::move(cleanTag));
                }
            }
        }

        if (item.contains("steps") && item["steps"].is_array()) {
            for (const auto& st : item["steps"]) {
                std::string stepText;
                if (st.is_string()) {
                    stepText = stripLeadingBulletOrNumber(st.get<std::string>());
                } else if (st.is_object() && st.contains("title") && st["title"].is_string()) {
                    stepText = stripLeadingBulletOrNumber(st["title"].get<std::string>());
                }
                if (stepText.empty()) continue;
                if (draft.steps.size() < kMaxDraftSteps) {
                    draft.steps.push_back(std::move(stepText));
                }
            }
        }

        outDrafts.push_back(std::move(draft));
        if (outDrafts.size() >= kMaxDraftTasks) break;
    }

    if (outDrafts.empty()) {
        outError = "empty_tasks";
        return false;
    }
    return true;
}

bool LlmCompletionClient::parseTodoAiBreakdownResponse(
    std::string_view rawModelText,
    std::vector<std::string>& outSteps,
    std::string& outError) {
    outSteps.clear();
    outError.clear();

    const std::string payload = extractJsonPayload(rawModelText);
    const json parsed = json::parse(payload, nullptr, false);
    if (parsed.is_discarded()) {
        outError = "invalid_json";
        return false;
    }

    const json* arrPtr = nullptr;
    if (parsed.is_array()) {
        arrPtr = &parsed;
    } else if (parsed.is_object() && parsed.contains("steps") && parsed["steps"].is_array()) {
        arrPtr = &parsed["steps"];
    }
    if (!arrPtr) {
        outError = "missing_steps_array";
        return false;
    }

    for (const auto& item : *arrPtr) {
        std::string title;
        if (item.is_string()) {
            title = stripLeadingBulletOrNumber(item.get<std::string>());
        } else if (item.is_object() && item.contains("title") && item["title"].is_string()) {
            title = stripLeadingBulletOrNumber(item["title"].get<std::string>());
        }
        if (title.empty()) continue;
        const std::string low = toLowerAscii(title);
        const bool dup = std::any_of(outSteps.begin(), outSteps.end(), [&](const std::string& e) {
            return toLowerAscii(e) == low;
        });
        if (!dup) {
            outSteps.push_back(std::move(title));
            if (outSteps.size() >= kMaxDraftSteps) break;
        }
    }

    if (outSteps.empty()) {
        outError = "empty_steps";
        return false;
    }
    return true;
}

LlmCompletionResult LlmCompletionClient::completeText(
    const LlmEndpointSpec& spec,
    std::string_view systemPrompt,
    std::string_view userPrompt,
    const std::atomic<bool>* cancelFlag) {
    LlmCompletionResult result{};
    result.modelUsed = spec.model;
    result.providerName = spec.displayName;

    if (!spec.available) {
        result.errorCode = "LLM_NOT_CONFIGURED";
        result.errorMessage = spec.unavailableReason.empty()
            ? "No general LLM profile configured"
            : spec.unavailableReason;
        return result;
    }

    const auto startedAt = std::chrono::steady_clock::now();
    const ParsedUrl parsedUrl = parseHttpUrl(spec.fullUrl);
    if (!parsedUrl.valid) {
        result.errorCode = "INVALID_ENDPOINT";
        result.errorMessage = "Invalid LLM endpoint URL";
        return result;
    }

    std::wstring headers = L"Content-Type: application/json\r\nAccept: application/json\r\n";
    std::string reqBody;
    if (spec.isClaude) {
        headers += L"x-api-key: " + utf8ToWide(spec.apiKey) + L"\r\n";
        headers += L"anthropic-version: 2023-06-01\r\n";
        json payload = {
            {"model", spec.model},
            {"max_tokens", 2048},
            {"temperature", 0.2},
            {"system", std::string(systemPrompt)},
            {"messages", json::array({
                {{"role", "user"}, {"content", std::string(userPrompt)}}
            })},
        };
        reqBody = payload.dump();
    } else {
        if (!spec.apiKey.empty()) {
            headers += L"Authorization: Bearer " + utf8ToWide(spec.apiKey) + L"\r\n";
        }
        json payload = {
            {"model", spec.model},
            {"temperature", 0.2},
            {"messages", json::array({
                {{"role", "system"}, {"content", std::string(systemPrompt)}},
                {{"role", "user"}, {"content", std::string(userPrompt)}}
            })},
        };
        reqBody = payload.dump();
    }

    const HttpPostResult http = winHttpPostJson(parsedUrl, headers, reqBody, spec.timeoutMs, cancelFlag);
    const auto elapsed = std::chrono::duration_cast<std::chrono::milliseconds>(
        std::chrono::steady_clock::now() - startedAt);
    result.elapsedMs = static_cast<uint32_t>(std::max<int64_t>(0, elapsed.count()));

    if (http.cancelled) {
        result.errorCode = "CANCELLED";
        result.errorMessage = "Request cancelled";
        return result;
    }
    if (!http.transportOk) {
        result.errorCode = "NETWORK_ERROR";
        result.errorMessage = "WinHTTP error " + std::to_string(http.win32Error);
        LOG_WARN("LlmCompletionClient request transport failed: provider={} win32Err={}",
                 spec.displayName, http.win32Error);
        return result;
    }
    if (http.statusCode < 200 || http.statusCode >= 300) {
        result.errorCode = "HTTP_" + std::to_string(http.statusCode);
        result.errorMessage = "HTTP " + std::to_string(http.statusCode);
        LOG_WARN("LlmCompletionClient HTTP error: provider={} status={}",
                 spec.displayName, http.statusCode);
        return result;
    }

    std::string parseErr;
    if (!extractAssistantTextFromHttpBody(spec.isClaude, http.body, result.rawText, parseErr)) {
        result.errorCode = "EMPTY_RESPONSE";
        result.errorMessage = parseErr;
        return result;
    }

    result.success = true;
    return result;
}

LlmCompletionResult LlmCompletionClient::completeWithConfiguredProfile(
    std::string_view systemPrompt,
    std::string_view userPrompt,
    const std::atomic<bool>* cancelFlag) {
    const TranslationSettings settings = TranslationService::instance().loadSettings();
    const LlmEndpointSpec spec = selectBestLlmProfile(settings);
    return completeText(spec, systemPrompt, userPrompt, cancelFlag);
}

void registerTodoAiIpcHandlers(tools3000::core::MessageBridge& bridge) {
    bridge.registerHostHandler("todo.aiStatus", [](const json&) -> json {
        const TranslationSettings settings = TranslationService::instance().loadSettings();
        const LlmEndpointSpec spec = LlmCompletionClient::selectBestLlmProfile(settings);
        return {
            {"success", true},
            {"available", spec.available},
            {"providerName", spec.displayName},
            {"model", spec.model},
            {"unavailableReason", spec.unavailableReason},
        };
    });

    bridge.registerAsyncHostHandler("todo.aiParse", [](const json& params) -> json {
        const std::string text = trimAscii(params.value("text", ""));
        if (text.empty()) {
            return {
                {"success", false},
                {"errorCode", "EMPTY_INPUT"},
                {"error", "Input text cannot be empty"},
            };
        }
        const std::string today = params.value("today", "");
        const std::string weekday = params.value("weekday", "");
        const std::string language = params.value("language", "zh");
        std::string listContext;
        if (params.contains("lists") && params["lists"].is_array()) {
            for (const auto& l : params["lists"]) {
                if (l.is_string()) {
                    if (!listContext.empty()) listContext += ", ";
                    listContext += l.get<std::string>();
                }
            }
        }

        const std::string systemPrompt =
            "You are a precision task planner for a desktop To Do app. "
            "Extract concrete, actionable tasks from the user's natural language or meeting notes. "
            "Respond with STRICT JSON ONLY (no prose, no markdown fences) using schema: "
            "{\"tasks\":[{\"title\":string,\"due_date\":\"YYYY-MM-DD\" or \"\",\"reminder_at\":\"YYYY-MM-DDTHH:MM\" or \"\","
            "\"recurrence\":\"none\"|\"daily\"|\"weekdays\"|\"weekly\"|\"monthly\"|\"yearly\","
            "\"important\":boolean,\"in_my_day\":boolean,\"list_hint\":string,"
            "\"tags\":[string],\"steps\":[string],\"note\":string}]}. "
            "Keep titles concise and clean (strip date/reminder phrases from title). "
            "Preserve the user's language (" + language + ").";

        std::string userPrompt = "Current date: " + today;
        if (!weekday.empty()) userPrompt += " (" + weekday + ")";
        if (!listContext.empty()) userPrompt += "\nExisting lists: " + listContext;
        userPrompt += "\nUser input:\n" + text;

        const LlmCompletionResult llm = LlmCompletionClient::completeWithConfiguredProfile(
            systemPrompt, userPrompt);
        if (!llm.success) {
            return {
                {"success", false},
                {"errorCode", llm.errorCode},
                {"error", llm.errorMessage},
                {"providerName", llm.providerName},
                {"model", llm.modelUsed},
                {"elapsedMs", llm.elapsedMs},
            };
        }

        std::vector<ParsedTodoDraft> drafts;
        std::string parseErr;
        if (!LlmCompletionClient::parseTodoAiParseResponse(llm.rawText, drafts, parseErr)) {
            return {
                {"success", false},
                {"errorCode", "PARSE_FAILED"},
                {"error", parseErr},
                {"providerName", llm.providerName},
                {"model", llm.modelUsed},
                {"elapsedMs", llm.elapsedMs},
            };
        }

        json tasksJson = json::array();
        for (const auto& d : drafts) {
            tasksJson.push_back(draftToJson(d));
        }
        return {
            {"success", true},
            {"tasks", std::move(tasksJson)},
            {"providerName", llm.providerName},
            {"model", llm.modelUsed},
            {"elapsedMs", llm.elapsedMs},
        };
    });

    bridge.registerAsyncHostHandler("todo.aiBreakdown", [](const json& params) -> json {
        const std::string title = trimAscii(params.value("title", ""));
        if (title.empty()) {
            return {
                {"success", false},
                {"errorCode", "EMPTY_INPUT"},
                {"error", "Task title cannot be empty"},
            };
        }
        const std::string note = trimAscii(params.value("note", ""));
        const std::string language = params.value("language", "zh");
        std::string existingSteps;
        if (params.contains("existingSteps") && params["existingSteps"].is_array()) {
            for (const auto& s : params["existingSteps"]) {
                if (s.is_string()) {
                    if (!existingSteps.empty()) existingSteps += "; ";
                    existingSteps += s.get<std::string>();
                }
            }
        }

        const std::string systemPrompt =
            "You are a precision execution planner. Break down the task into 3 to 7 concrete, ordered, actionable sub-steps. "
            "Do not repeat existing steps. Keep each step concise (under 24 words) and verifiable. "
            "Respond with STRICT JSON ONLY: {\"steps\":[\"step 1\",\"step 2\",...]}. "
            "Use the same language as the task (" + language + ").";

        std::string userPrompt = "Task: " + title;
        if (!note.empty()) userPrompt += "\nContext/Note: " + note;
        if (!existingSteps.empty()) userPrompt += "\nExisting steps (do not duplicate): " + existingSteps;

        const LlmCompletionResult llm = LlmCompletionClient::completeWithConfiguredProfile(
            systemPrompt, userPrompt);
        if (!llm.success) {
            return {
                {"success", false},
                {"errorCode", llm.errorCode},
                {"error", llm.errorMessage},
                {"providerName", llm.providerName},
                {"model", llm.modelUsed},
                {"elapsedMs", llm.elapsedMs},
            };
        }

        std::vector<std::string> steps;
        std::string parseErr;
        if (!LlmCompletionClient::parseTodoAiBreakdownResponse(llm.rawText, steps, parseErr)) {
            return {
                {"success", false},
                {"errorCode", "PARSE_FAILED"},
                {"error", parseErr},
                {"providerName", llm.providerName},
                {"model", llm.modelUsed},
                {"elapsedMs", llm.elapsedMs},
            };
        }

        return {
            {"success", true},
            {"steps", std::move(steps)},
            {"providerName", llm.providerName},
            {"model", llm.modelUsed},
            {"elapsedMs", llm.elapsedMs},
        };
    });
}

}  // namespace tools3000::core::translate

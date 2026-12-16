#pragma once
// ─────────────────────────────────────────────────────────────────────────────
// VlmVisionOcr.h — 多模态 VLM 视觉 OCR 通道 (Header-Only, 0 体积膨胀)
//
// 职责:
//   直连用户已配置的多模态大模型 (Anthropic Claude Vision / OpenAI 兼容 Vision:
//   GPT-4o / Gemini / Qwen-VL / 本机 Ollama llava)，支持 4 档高精度场景识别:
//     - General:     横排/竖排/多栏/多语种混排精确提取
//     - Formula:     数学/物理/化学公式转标准 LaTeX ($...$ / $$...$$)
//     - Table:       复杂表格与合并单元格转精确对齐 Markdown 表格
//     - Handwriting: 手写笔记与批注高精度转录
// ─────────────────────────────────────────────────────────────────────────────

#ifndef TOOLS3000_CORE_TRANSLATE_VLMVISIONOCR_H
#define TOOLS3000_CORE_TRANSLATE_VLMVISIONOCR_H

#include "core/logger/Logger.h"
#include "core/translate/TranslationService.h"
#include "core/utils/WinUtils.h"

#include <windows.h>
#include <winhttp.h>

#include <nlohmann/json.hpp>

#include <algorithm>
#include <atomic>
#include <cctype>
#include <chrono>
#include <cstdint>
#include <string>
#include <string_view>

namespace tools3000::core::translate {

enum class VlmOcrMode : uint8_t {
    General = 0,
    Formula = 1,
    Table = 2,
    Handwriting = 3,
};

struct VlmOcrResult {
    bool success = false;
    std::string text;
    std::string providerName;
    uint32_t elapsedMs = 0;
    std::string errorCode;
    std::string errorDetail;
};

class VlmVisionOcr final {
public:
    /// 按 OCR 识别模式构建高精度系统/用户指令（纯函数，100% 离线可单测）
    static inline std::string buildPromptForMode(VlmOcrMode mode) {
        switch (mode) {
            case VlmOcrMode::Formula:
                return "Extract all mathematical, scientific, and chemical formulas and surrounding text from this image accurately. "
                       "Format inline equations with $...$ and display equations with $$...$$ using standard LaTeX syntax. "
                       "Output ONLY the recognized content without explanations or outer markdown code fences.";
            case VlmOcrMode::Table:
                return "Extract the table(s) from this image accurately, preserving column alignment, headers, numeric values, "
                       "and merged-cell semantics. Output ONLY clean, properly aligned GitHub-Flavored Markdown table(s) "
                       "without explanations or markdown code fences.";
            case VlmOcrMode::Handwriting:
                return "Transcribe all handwritten text, annotations, lists, and numbers from this image with high accuracy. "
                       "Preserve original reading order, indentation, and line breaks. "
                       "Output ONLY the transcribed text without commentary.";
            case VlmOcrMode::General:
            default:
                return "Perform high-accuracy OCR on this image. Extract all visible text verbatim, including vertical CJK text, "
                       "multi-column layouts, mixed scripts, punctuation, and symbols. Preserve original paragraph structure and line breaks. "
                       "Output ONLY the extracted text without explanations or markdown fences.";
        }
    }

    /// 构造 OpenAI 兼容 Vision Chat Completions 请求载荷（纯函数，100% 离线可单测）
    static inline std::string buildOpenAiVisionPayload(
        std::string_view model,
        std::string_view prompt,
        std::string_view base64Png) {
        const std::string dataUrl = ensurePngDataUrl(base64Png);
        const nlohmann::json body = {
            {"model", std::string(model)},
            {"temperature", 0.0},
            {"max_tokens", 4096},
            {"messages", nlohmann::json::array({
                nlohmann::json{
                    {"role", "user"},
                    {"content", nlohmann::json::array({
                        nlohmann::json{{"type", "text"}, {"text", std::string(prompt)}},
                        nlohmann::json{
                            {"type", "image_url"},
                            {"image_url", nlohmann::json{{"url", dataUrl}}}
                        }
                    })}
                }
            })}
        };
        return body.dump();
    }

    /// 构造 Anthropic Claude Vision Messages 请求载荷（纯函数，100% 离线可单测）
    static inline std::string buildClaudeVisionPayload(
        std::string_view model,
        std::string_view prompt,
        std::string_view base64Png) {
        const std::string rawBase64 = stripDataUrlPrefix(base64Png);
        const nlohmann::json body = {
            {"model", std::string(model)},
            {"max_tokens", 4096},
            {"temperature", 0.0},
            {"messages", nlohmann::json::array({
                nlohmann::json{
                    {"role", "user"},
                    {"content", nlohmann::json::array({
                        nlohmann::json{
                            {"type", "image"},
                            {"source", nlohmann::json{
                                {"type", "base64"},
                                {"media_type", "image/png"},
                                {"data", rawBase64}
                            }}
                        },
                        nlohmann::json{{"type", "text"}, {"text", std::string(prompt)}}
                    })}
                }
            })}
        };
        return body.dump();
    }

    /// 执行多模态 VLM 视觉识图（自动路由 Claude Vision 或 OpenAI 兼容 Vision；纯文本端点返回明确错误码）
    static inline VlmOcrResult recognizePngBase64(
        const std::string& base64Png,
        const TranslationSettings& settings,
        VlmOcrMode mode = VlmOcrMode::General,
        const std::atomic<bool>* cancelFlag = nullptr) {
        const auto startedAt = std::chrono::steady_clock::now();
        auto stamp = [&](VlmOcrResult r) {
            r.elapsedMs = static_cast<uint32_t>(std::chrono::duration_cast<std::chrono::milliseconds>(
                std::chrono::steady_clock::now() - startedAt).count());
            return r;
        };

        VlmOcrResult out{};
        if (trimAscii(base64Png).empty()) {
            out.errorCode = "empty_input";
            out.errorDetail = "PNG base64 image payload is empty";
            return stamp(std::move(out));
        }
        if (cancelFlag && cancelFlag->load(std::memory_order_acquire)) {
            out.errorCode = "cancelled";
            return stamp(std::move(out));
        }

        const std::string prompt = buildPromptForMode(mode);
        const std::string trimmedClaudeKey = trimAscii(settings.claudeApiKey);
        const std::string trimmedOpenAiKey = trimAscii(settings.openaiApiKey);
        const std::string trimmedVlmModel = trimAscii(settings.vlmOcrModel);
        const int timeoutMs = std::clamp(
            (std::max)(settings.timeoutMs, 25000),
            TranslationConstants::kMinTimeoutMs,
            TranslationConstants::kMaxTimeoutMs);

        // 1. 若首选为 Claude 且具备密钥（或本机中转），优先走原生 Claude Vision
        const bool claudePreferred = (settings.provider == TranslationConstants::kProviderClaude);
        std::string claudeUrl;
        const std::string claudeBase = trimAscii(settings.claudeBaseUrl).empty()
            ? std::string(TranslationConstants::kDefaultClaudeBaseUrl)
            : trimAscii(settings.claudeBaseUrl);
        const bool claudeUrlOk = TranslationService::normalizeClaudeMessagesUrl(claudeBase, claudeUrl);
        const bool claudeReady = claudeUrlOk && (!trimmedClaudeKey.empty() || TranslationService::isLoopbackHttpUrl(claudeUrl));

        if (claudePreferred) {
            if (!claudeReady) {
                out.errorCode = "missing_api_key";
                out.errorDetail = "Anthropic Claude API key is required for Claude Vision OCR";
                return stamp(std::move(out));
            }
            const std::string model = !trimmedVlmModel.empty()
                ? trimmedVlmModel
                : (trimAscii(settings.claudeModel).empty()
                    ? std::string(TranslationConstants::kDefaultClaudeModel)
                    : trimAscii(settings.claudeModel));
            return stamp(executeClaudeVision(claudeUrl, trimmedClaudeKey, model, prompt, base64Png, timeoutMs, cancelFlag));
        }

        // 2. 走 OpenAI 兼容 Vision 通道（显式拒绝纯文本 Index-Translate 公网端点）
        const bool isKeylessIndex = TranslationService::isKeylessPublicOpenAiUrl(settings.openaiBaseUrl);
        if (isKeylessIndex) {
            if (claudeReady) {
                const std::string model = !trimmedVlmModel.empty()
                    ? trimmedVlmModel
                    : (trimAscii(settings.claudeModel).empty()
                        ? std::string(TranslationConstants::kDefaultClaudeModel)
                        : trimAscii(settings.claudeModel));
                return stamp(executeClaudeVision(claudeUrl, trimmedClaudeKey, model, prompt, base64Png, timeoutMs, cancelFlag));
            }
            out.errorCode = "vlm_model_required";
            out.errorDetail =
                "Index-Translate is a text-only model and does not support image input. "
                "Configure a vision-capable model (GPT-4o, Gemini, Claude, Qwen-VL, or local Ollama llava).";
            return stamp(std::move(out));
        }

        std::string openAiUrl;
        if (!TranslationService::normalizeOpenAiChatUrl(settings.openaiBaseUrl, openAiUrl)) {
            if (claudeReady) {
                const std::string model = !trimmedVlmModel.empty()
                    ? trimmedVlmModel
                    : (trimAscii(settings.claudeModel).empty()
                        ? std::string(TranslationConstants::kDefaultClaudeModel)
                        : trimAscii(settings.claudeModel));
                return stamp(executeClaudeVision(claudeUrl, trimmedClaudeKey, model, prompt, base64Png, timeoutMs, cancelFlag));
            }
            out.errorCode = "vlm_model_required";
            out.errorDetail = "Configure a vision-capable OpenAI-compatible or Claude endpoint for VLM OCR.";
            return stamp(std::move(out));
        }

        const bool isLocalOpenAi = TranslationService::isLoopbackHttpUrl(openAiUrl);
        if (trimmedOpenAiKey.empty() && !isLocalOpenAi) {
            if (claudeReady) {
                const std::string model = !trimmedVlmModel.empty()
                    ? trimmedVlmModel
                    : (trimAscii(settings.claudeModel).empty()
                        ? std::string(TranslationConstants::kDefaultClaudeModel)
                        : trimAscii(settings.claudeModel));
                return stamp(executeClaudeVision(claudeUrl, trimmedClaudeKey, model, prompt, base64Png, timeoutMs, cancelFlag));
            }
            out.errorCode = "vlm_model_required";
            out.errorDetail =
                "A vision-capable API key or local multimodal endpoint (e.g. GPT-4o, Gemini, Claude, Qwen-VL, Ollama llava) is required.";
            return stamp(std::move(out));
        }

        const std::string model = !trimmedVlmModel.empty()
            ? trimmedVlmModel
            : (trimAscii(settings.openaiModel).empty()
                ? std::string("gpt-4o-mini")
                : trimAscii(settings.openaiModel));

        return stamp(executeOpenAiVision(openAiUrl, trimmedOpenAiKey, model, prompt, base64Png, timeoutMs, cancelFlag));
    }

private:
    static inline std::string trimAscii(std::string_view sv) {
        size_t s = 0;
        while (s < sv.size() && std::isspace(static_cast<unsigned char>(sv[s]))) ++s;
        size_t e = sv.size();
        while (e > s && std::isspace(static_cast<unsigned char>(sv[e - 1]))) --e;
        return std::string(sv.substr(s, e - s));
    }

    static inline std::string stripDataUrlPrefix(std::string_view b64) {
        std::string s = trimAscii(b64);
        if (s.rfind("data:", 0) == 0) {
            const size_t comma = s.find(',');
            if (comma != std::string::npos) {
                return s.substr(comma + 1u);
            }
        }
        return s;
    }

    static inline std::string ensurePngDataUrl(std::string_view b64) {
        std::string s = trimAscii(b64);
        if (s.rfind("data:", 0) == 0) {
            return s;
        }
        return "data:image/png;base64," + s;
    }

    static inline std::string cleanVlmOutputText(std::string_view raw) {
        std::string text = trimAscii(raw);
        if (text.empty()) return {};

        // 剥离推理思考块
        std::string lower(text);
        std::transform(lower.begin(), lower.end(), lower.begin(), [](unsigned char c) {
            return static_cast<char>(std::tolower(c));
        });
        const size_t closeThink = lower.rfind("</think>");
        if (closeThink != std::string::npos) {
            text = trimAscii(text.substr(closeThink + 8u));
        }
        if (text.rfind("```", 0) == 0) {
            const size_t firstNl = text.find('\n');
            if (firstNl != std::string::npos) {
                text = text.substr(firstNl + 1u);
                const size_t closeFence = text.rfind("```");
                if (closeFence != std::string::npos) {
                    text = text.substr(0, closeFence);
                }
                text = trimAscii(text);
            }
        }
        return text;
    }

    struct HttpRes {
        bool transportOk = false;
        bool cancelled = false;
        DWORD statusCode = 0;
        DWORD win32Error = 0;
        std::string body;
    };

    static inline HttpRes postJson(
        std::string_view fullUrlUtf8,
        const std::wstring& headers,
        const std::string& payload,
        int timeoutMs,
        const std::atomic<bool>* cancelFlag) {
        HttpRes out{};
        if (cancelFlag && cancelFlag->load(std::memory_order_acquire)) {
            out.cancelled = true;
            return out;
        }

        const std::wstring wUrl = WinUtils::utf8ToWstring(trimAscii(fullUrlUtf8));
        URL_COMPONENTS uc{};
        uc.dwStructSize = sizeof(uc);
        uc.dwHostNameLength = static_cast<DWORD>(-1);
        uc.dwUrlPathLength = static_cast<DWORD>(-1);
        uc.dwExtraInfoLength = static_cast<DWORD>(-1);
        if (wUrl.empty() ||
            !WinHttpCrackUrl(wUrl.c_str(), static_cast<DWORD>(wUrl.size()), 0, &uc) ||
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

        WinHttpSetTimeouts(session, timeoutMs, timeoutMs, timeoutMs, timeoutMs);
        HINTERNET conn = WinHttpConnect(session, host.c_str(), uc.nPort, 0);
        HINTERNET req = nullptr;
        if (conn && !(cancelFlag && cancelFlag->load(std::memory_order_acquire))) {
            const DWORD flags = (uc.nScheme == INTERNET_SCHEME_HTTPS) ? WINHTTP_FLAG_SECURE : 0;
            req = WinHttpOpenRequest(
                conn, L"POST", pathAndQuery.c_str(), nullptr,
                WINHTTP_NO_REFERER, WINHTTP_DEFAULT_ACCEPT_TYPES, flags);
        }

        if (req) {
            const wchar_t* hdrPtr = headers.empty() ? WINHTTP_NO_ADDITIONAL_HEADERS : headers.c_str();
            const DWORD hdrLen = headers.empty() ? 0 : static_cast<DWORD>(headers.size());
            LPVOID bodyPtr = payload.empty() ? WINHTTP_NO_REQUEST_DATA : const_cast<char*>(payload.data());
            const DWORD bodyLen = static_cast<DWORD>(payload.size());

            if (!(cancelFlag && cancelFlag->load(std::memory_order_acquire)) &&
                WinHttpSendRequest(req, hdrPtr, hdrLen, bodyPtr, bodyLen, bodyLen, 0) &&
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
                    if (cancelFlag && cancelFlag->load(std::memory_order_acquire)) {
                        out.cancelled = true;
                        out.transportOk = false;
                        break;
                    }
                    DWORD avail = 0;
                    if (!WinHttpQueryDataAvailable(req, &avail)) {
                        out.win32Error = GetLastError();
                        out.transportOk = false;
                        break;
                    }
                    if (avail == 0) break;
                    if (out.body.size() + avail > TranslationConstants::kMaxHttpResponseBytes) {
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
            } else if (cancelFlag && cancelFlag->load(std::memory_order_acquire)) {
                out.cancelled = true;
            } else {
                out.win32Error = GetLastError();
            }
        } else if (cancelFlag && cancelFlag->load(std::memory_order_acquire)) {
            out.cancelled = true;
        } else {
            out.win32Error = GetLastError();
        }

        if (req) WinHttpCloseHandle(req);
        if (conn) WinHttpCloseHandle(conn);
        WinHttpCloseHandle(session);
        return out;
    }

    static inline VlmOcrResult executeOpenAiVision(
        const std::string& fullUrl,
        const std::string& apiKey,
        const std::string& model,
        const std::string& prompt,
        const std::string& base64Png,
        int timeoutMs,
        const std::atomic<bool>* cancelFlag) {
        VlmOcrResult out{};
        out.providerName = model;

        std::wstring headers = L"Content-Type: application/json; charset=utf-8\r\n";
        if (!apiKey.empty()) {
            headers += L"Authorization: Bearer " + WinUtils::utf8ToWstring(apiKey) + L"\r\n";
        }
        const std::string payload = buildOpenAiVisionPayload(model, prompt, base64Png);
        const HttpRes http = postJson(fullUrl, headers, payload, timeoutMs, cancelFlag);
        if (http.cancelled) {
            out.errorCode = "cancelled";
            return out;
        }
        if (!http.transportOk) {
            out.errorCode = "network";
            out.errorDetail = "winhttp_error=" + std::to_string(http.win32Error);
            return out;
        }
        if (http.statusCode == 401 || http.statusCode == 403) {
            out.errorCode = "auth_failed";
            out.errorDetail = "openai_vision_http_" + std::to_string(http.statusCode);
            return out;
        }
        if (http.statusCode == 429) {
            out.errorCode = "rate_limited";
            out.errorDetail = "openai_vision_http_429";
            return out;
        }
        if (http.statusCode < 200 || http.statusCode >= 300) {
            out.errorCode = "http_error";
            out.errorDetail = "openai_vision_http_" + std::to_string(http.statusCode);
            return out;
        }

        try {
            const auto doc = nlohmann::json::parse(http.body);
            if (doc.is_object() && doc.contains("choices") && doc["choices"].is_array() && !doc["choices"].empty()) {
                const auto& msg = doc["choices"][0]["message"];
                if (msg.is_object() && msg.contains("content") && msg["content"].is_string()) {
                    out.text = cleanVlmOutputText(msg["content"].get<std::string>());
                    if (!out.text.empty()) {
                        out.success = true;
                        return out;
                    }
                }
            }
        } catch (...) {
        }
        out.errorCode = "invalid_response";
        out.errorDetail = "openai_vision_parse_failed";
        return out;
    }

    static inline VlmOcrResult executeClaudeVision(
        const std::string& fullUrl,
        const std::string& apiKey,
        const std::string& model,
        const std::string& prompt,
        const std::string& base64Png,
        int timeoutMs,
        const std::atomic<bool>* cancelFlag) {
        VlmOcrResult out{};
        out.providerName = "Claude (" + model + ")";

        std::wstring headers =
            L"Content-Type: application/json; charset=utf-8\r\n"
            L"anthropic-version: 2023-06-01\r\n";
        if (!apiKey.empty()) {
            headers += L"x-api-key: " + WinUtils::utf8ToWstring(apiKey) + L"\r\n";
        }
        const std::string payload = buildClaudeVisionPayload(model, prompt, base64Png);
        const HttpRes http = postJson(fullUrl, headers, payload, timeoutMs, cancelFlag);
        if (http.cancelled) {
            out.errorCode = "cancelled";
            return out;
        }
        if (!http.transportOk) {
            out.errorCode = "network";
            out.errorDetail = "winhttp_error=" + std::to_string(http.win32Error);
            return out;
        }
        if (http.statusCode == 401 || http.statusCode == 403) {
            out.errorCode = "auth_failed";
            out.errorDetail = "claude_vision_http_" + std::to_string(http.statusCode);
            return out;
        }
        if (http.statusCode == 429 || http.statusCode == 529) {
            out.errorCode = "rate_limited";
            out.errorDetail = "claude_vision_http_" + std::to_string(http.statusCode);
            return out;
        }
        if (http.statusCode < 200 || http.statusCode >= 300) {
            out.errorCode = "http_error";
            out.errorDetail = "claude_vision_http_" + std::to_string(http.statusCode);
            return out;
        }

        try {
            const auto doc = nlohmann::json::parse(http.body);
            if (doc.is_object() && doc.contains("content") && doc["content"].is_array()) {
                std::string merged;
                for (const auto& blk : doc["content"]) {
                    if (blk.is_object() && blk.value("type", "") == "text" && blk["text"].is_string()) {
                        const std::string piece = blk["text"].get<std::string>();
                        if (!piece.empty()) {
                            if (!merged.empty()) merged.push_back('\n');
                            merged += piece;
                        }
                    }
                }
                out.text = cleanVlmOutputText(merged);
                if (!out.text.empty()) {
                    out.success = true;
                    return out;
                }
            }
        } catch (...) {
        }
        out.errorCode = "invalid_response";
        out.errorDetail = "claude_vision_parse_failed";
        return out;
    }
};

} // namespace tools3000::core::translate

#endif // TOOLS3000_CORE_TRANSLATE_VLMVISIONOCR_H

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
#include <cmath>
#include <cstdint>
#include <string>
#include <string_view>
#include <vector>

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

/// OCR 可选自定义 OpenAI 兼容多模态识图模型配置 (Issue #261，完全自由模型名，绝不写死厂商/型号)
struct CustomVlmConfig {
    bool enabled = false;
    std::string baseUrl;
    std::string apiKey;               ///< 内存态明文；落盘一律经 Windows DPAPI 加密存 /ocr/customVlmApiKeyEnc
    std::string model;                ///< 自由填写任意 OpenAI 兼容多模态模型 ID
    bool fallbackLocal = true;        ///< 网络/鉴权/解析失败时自动回退本地 OCR
    bool reuseTranslateCreds = false; ///< 独立凭据为空或显式开启时一键复用 AI 翻译凭据
    int timeoutMs = 30000;
};

/// 多模态结构化识别单行文本及原图像素包围盒
struct VlmRegionLine {
    std::string text;
    int x1 = 0;
    int y1 = 0;
    int x2 = 0;
    int y2 = 0;
    bool hasBbox = false;
};

/// 多模态结构化带坐标识别结果
struct VlmStructuredOcrResult {
    bool success = false;
    std::vector<VlmRegionLine> lines;
    std::string rawText;
    bool hasBboxes = false;
    std::string modelUsed;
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

    /// 构建结构化带区域坐标识别提示词（要求返回 0..1000 归一化 JSON 坐标，供原位划词与贴回翻译复用）
    static inline std::string buildStructuredRegionPrompt() {
        return "Perform high-accuracy OCR on this image and extract all visible text lines in natural reading order. "
               "Return ONLY a single valid JSON object with no markdown code fences and no extra explanation, "
               "matching this exact schema:\n"
               "{\"lines\":[{\"text\":\"exact recognized text\",\"bbox\":[x1,y1,x2,y2]}]}\n"
               "Rules:\n"
               "1. bbox coordinates [x1,y1,x2,y2] are integers normalized to 0..1000 relative to image width and height "
               "(0=left/top, 1000=right/bottom, x1<x2, y1<y2).\n"
               "2. Preserve exact punctuation, symbols, numbers, CJK and Latin scripts verbatim.\n"
               "3. If no text is visible, return {\"lines\":[]}.";
    }

    /// 宽容解析多模态模型返回的结构化 JSON（自动剥离 <think> 与 Markdown 代码围栏，0..1000 映射原图像素；
    /// 若模型未返回 JSON 或坐标越界/无效，优雅降级为逐行纯文本且绝不丢内容）
    static inline VlmStructuredOcrResult parseStructuredRegionsResponse(
        std::string_view rawResponse,
        int imageWidth,
        int imageHeight) {
        VlmStructuredOcrResult out{};
        const std::string cleaned = cleanVlmOutputText(rawResponse);
        if (cleaned.empty()) {
            out.errorCode = "empty_response";
            out.errorDetail = "Vision model returned empty content";
            return out;
        }

        const int safeW = (std::max)(1, imageWidth);
        const int safeH = (std::max)(1, imageHeight);

        auto tryParseJsonSlice = [](const std::string& s) -> nlohmann::json {
            auto parsed = nlohmann::json::parse(s, nullptr, false);
            if (!parsed.is_discarded() && (parsed.is_object() || parsed.is_array())) {
                return parsed;
            }
            // 容错提取被前后说明文字包裹的首个完整 JSON 对象或数组
            const size_t objStart = s.find('{');
            const size_t objEnd = s.rfind('}');
            if (objStart != std::string::npos && objEnd != std::string::npos && objEnd > objStart) {
                parsed = nlohmann::json::parse(s.substr(objStart, objEnd - objStart + 1u), nullptr, false);
                if (!parsed.is_discarded() && parsed.is_object()) {
                    return parsed;
                }
            }
            const size_t arrStart = s.find('[');
            const size_t arrEnd = s.rfind(']');
            if (arrStart != std::string::npos && arrEnd != std::string::npos && arrEnd > arrStart) {
                parsed = nlohmann::json::parse(s.substr(arrStart, arrEnd - arrStart + 1u), nullptr, false);
                if (!parsed.is_discarded() && parsed.is_array()) {
                    return parsed;
                }
            }
            return nlohmann::json();
        };

        auto parseLineArray = [&](const nlohmann::json& arr) -> bool {
            if (!arr.is_array()) return false;
            out.lines.reserve(arr.size());
            for (const auto& item : arr) {
                if (item.is_string()) {
                    const std::string txt = trimAscii(item.get<std::string>());
                    if (!txt.empty()) {
                        VlmRegionLine line{};
                        line.text = txt;
                        line.hasBbox = false;
                        out.lines.push_back(std::move(line));
                    }
                    continue;
                }
                if (!item.is_object()) continue;
                std::string txt;
                if (item.contains("text") && item["text"].is_string()) {
                    txt = trimAscii(item["text"].get<std::string>());
                } else if (item.contains("content") && item["content"].is_string()) {
                    txt = trimAscii(item["content"].get<std::string>());
                }
                if (txt.empty()) continue;

                VlmRegionLine line{};
                line.text = std::move(txt);

                const nlohmann::json* bboxNode = nullptr;
                if (item.contains("bbox") && item["bbox"].is_array() && item["bbox"].size() == 4u) {
                    bboxNode = &item["bbox"];
                } else if (item.contains("box") && item["box"].is_array() && item["box"].size() == 4u) {
                    bboxNode = &item["box"];
                } else if (item.contains("box_2d") && item["box_2d"].is_array() && item["box_2d"].size() == 4u) {
                    bboxNode = &item["box_2d"];
                }

                if (bboxNode) {
                    bool allNum = true;
                    double coords[4]{};
                    for (size_t k = 0; k < 4u; ++k) {
                        if (!(*bboxNode)[k].is_number()) {
                            allNum = false;
                            break;
                        }
                        coords[k] = (*bboxNode)[k].get<double>();
                        if (!std::isfinite(coords[k])) {
                            allNum = false;
                            break;
                        }
                    }
                    // 校验 0..1000 归一化坐标区间有效性（严禁越界或倒置坐标污染原位选区）
                    if (allNum &&
                        coords[0] >= 0.0 && coords[1] >= 0.0 &&
                        coords[2] <= 1000.0 && coords[3] <= 1000.0 &&
                        coords[2] > coords[0] && coords[3] > coords[1]) {
                        int px1 = static_cast<int>(std::lround((coords[0] / 1000.0) * static_cast<double>(safeW)));
                        int py1 = static_cast<int>(std::lround((coords[1] / 1000.0) * static_cast<double>(safeH)));
                        int px2 = static_cast<int>(std::lround((coords[2] / 1000.0) * static_cast<double>(safeW)));
                        int py2 = static_cast<int>(std::lround((coords[3] / 1000.0) * static_cast<double>(safeH)));
                        px1 = std::clamp(px1, 0, (std::max)(0, safeW - 1));
                        py1 = std::clamp(py1, 0, (std::max)(0, safeH - 1));
                        px2 = std::clamp(px2, px1 + 1, safeW);
                        py2 = std::clamp(py2, py1 + 1, safeH);
                        line.x1 = px1;
                        line.y1 = py1;
                        line.x2 = px2;
                        line.y2 = py2;
                        line.hasBbox = true;
                        out.hasBboxes = true;
                    }
                }
                out.lines.push_back(std::move(line));
            }
            return true;
        };

        bool structuredMatched = false;
        const nlohmann::json doc = tryParseJsonSlice(cleaned);
        if (doc.is_object() && doc.contains("lines") && doc["lines"].is_array()) {
            structuredMatched = parseLineArray(doc["lines"]);
        } else if (doc.is_array()) {
            structuredMatched = parseLineArray(doc);
        }

        if (!structuredMatched) {
            // 优雅降级：模型返回了无坐标纯文本，按换行拆分为行，确保识别与译文内容零丢失
            size_t pos = 0;
            while (pos < cleaned.size()) {
                size_t nl = cleaned.find('\n', pos);
                if (nl == std::string::npos) nl = cleaned.size();
                std::string piece = cleaned.substr(pos, nl - pos);
                if (!piece.empty() && piece.back() == '\r') piece.pop_back();
                piece = trimAscii(piece);
                if (!piece.empty()) {
                    VlmRegionLine line{};
                    line.text = std::move(piece);
                    line.hasBbox = false;
                    out.lines.push_back(std::move(line));
                }
                pos = (nl < cleaned.size()) ? (nl + 1u) : cleaned.size();
            }
            out.hasBboxes = false;
        }

        for (size_t i = 0; i < out.lines.size(); ++i) {
            if (i > 0) out.rawText.push_back('\n');
            out.rawText += out.lines[i].text;
        }
        out.success = true;
        return out;
    }

    /// 通过自定义 OpenAI 兼容多模态模型发起结构化带坐标识别（Base64 PNG 入口，跨模块零 OpenCV 耦合）
    static inline VlmStructuredOcrResult recognizeWithRegionsPngBase64(
        const std::string& base64Png,
        int imageWidth,
        int imageHeight,
        const CustomVlmConfig& cfg,
        const std::atomic<bool>* cancelFlag = nullptr) {
        const auto startedAt = std::chrono::steady_clock::now();
        auto stamp = [&](VlmStructuredOcrResult r) {
            r.elapsedMs = static_cast<uint32_t>(std::chrono::duration_cast<std::chrono::milliseconds>(
                std::chrono::steady_clock::now() - startedAt).count());
            return r;
        };

        VlmStructuredOcrResult out{};
        if (trimAscii(base64Png).empty() || imageWidth <= 0 || imageHeight <= 0) {
            out.errorCode = "empty_input";
            out.errorDetail = "Image payload is empty";
            return stamp(std::move(out));
        }
        if (cancelFlag && cancelFlag->load(std::memory_order_acquire)) {
            out.errorCode = "cancelled";
            out.errorDetail = "OCR request cancelled";
            return stamp(std::move(out));
        }

        const std::string baseUrl = trimAscii(cfg.baseUrl);
        const std::string model = trimAscii(cfg.model);
        const std::string apiKey = trimAscii(cfg.apiKey);

        if (baseUrl.empty()) {
            out.errorCode = "missing_base_url";
            out.errorDetail = "Custom VLM base URL is required";
            return stamp(std::move(out));
        }
        if (model.empty()) {
            out.errorCode = "missing_model";
            out.errorDetail = "Custom VLM model name is required";
            return stamp(std::move(out));
        }
        if (TranslationService::isKeylessPublicOpenAiUrl(baseUrl)) {
            out.errorCode = "vlm_model_required";
            out.errorDetail = "Index-Translate is text-only and does not support vision OCR";
            return stamp(std::move(out));
        }

        std::string fullUrl;
        if (!TranslationService::normalizeOpenAiChatUrl(baseUrl, fullUrl)) {
            out.errorCode = "invalid_base_url";
            out.errorDetail = "Invalid OpenAI-compatible base URL";
            return stamp(std::move(out));
        }

        if (apiKey.empty() && !TranslationService::isLoopbackHttpUrl(fullUrl)) {
            out.errorCode = "missing_api_key";
            out.errorDetail = "API key is required for non-local endpoints";
            return stamp(std::move(out));
        }

        const int timeoutMs = std::clamp(
            cfg.timeoutMs > 0 ? cfg.timeoutMs : 30000,
            TranslationConstants::kMinTimeoutMs,
            TranslationConstants::kMaxTimeoutMs);

        const std::string prompt = buildStructuredRegionPrompt();
        const VlmOcrResult rawRes = executeOpenAiVision(
            fullUrl, apiKey, model, prompt, base64Png, timeoutMs, cancelFlag);
        if (!rawRes.success) {
            out.errorCode = rawRes.errorCode;
            out.errorDetail = rawRes.errorDetail;
            out.modelUsed = model;
            return stamp(std::move(out));
        }

        VlmStructuredOcrResult parsed = parseStructuredRegionsResponse(rawRes.text, imageWidth, imageHeight);
        parsed.modelUsed = model;
        return stamp(std::move(parsed));
    }

#ifdef OPENCV_IMGCODECS_HPP
    /// OpenCV cv::Mat 便捷结构化带坐标识别入口（自动编码 PNG 并在超大分辨率下无损等比控边上传，坐标精确映射回原图像素）
    static inline VlmStructuredOcrResult recognizeWithRegions(
        const cv::Mat& image,
        const CustomVlmConfig& cfg,
        const std::atomic<bool>* cancelFlag = nullptr) {
        if (image.empty() || image.cols <= 0 || image.rows <= 0) {
            VlmStructuredOcrResult out{};
            out.errorCode = "empty_input";
            out.errorDetail = "Input cv::Mat image is empty";
            return out;
        }
        std::vector<uint8_t> pngBuf;
        if (!cv::imencode(".png", image, pngBuf) || pngBuf.empty()) {
            VlmStructuredOcrResult out{};
            out.errorCode = "encode_failed";
            out.errorDetail = "Failed to encode image as PNG";
            return out;
        }
        const std::string b64 = WinUtils::base64Encode(pngBuf);
        return recognizeWithRegionsPngBase64(b64, image.cols, image.rows, cfg, cancelFlag);
    }
#endif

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

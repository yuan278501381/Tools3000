#pragma once
// ─────────────────────────────────────────────────────────────────────────────
// LlmCompletionClient.h — 跨模块通用大模型结构化补全客户端 (Tools3000Core 导出)
//
// 职责:
//   1. 零重复配置：自动复用「文本识别与翻译」中已 DPAPI 加密保存的通用大模型槽位
//      （OpenAI 兼容 / DeepSeek / 通义千问 / 智谱 / Gemini / 本地 Ollama / Claude）；
//   2. 严格排除专职翻译通道（Edge / Google / DeepL / Index-Translate-9B 等），
//      仅对具备通用指令遵循能力的 LLM 通道发请求，且严格按需联网（零后台静默流量）；
//   3. 提供纯静态离线响应提取与结构化校验函数，以及 `todo.aiStatus` / `todo.aiParse` /
//      `todo.aiBreakdown` 异步 IPC 处理器注册入口。
// ─────────────────────────────────────────────────────────────────────────────

#ifndef TOOLS3000_CORE_TRANSLATE_LLMCOMPLETIONCLIENT_H
#define TOOLS3000_CORE_TRANSLATE_LLMCOMPLETIONCLIENT_H

#include "core/translate/TranslationTypes.h"
#include "core/utils/Export.h"

#include <atomic>
#include <cstdint>
#include <string>
#include <string_view>
#include <vector>

namespace tools3000::core {
class MessageBridge;
}

namespace tools3000::core::translate {

struct LlmEndpointSpec {
    bool available = false;
    bool isClaude = false;
    std::string profileId;
    std::string displayName;
    std::string fullUrl;
    std::string model;
    std::string apiKey;
    int timeoutMs = 25000;
    std::string unavailableReason;
};

struct LlmCompletionResult {
    bool success = false;
    std::string rawText;
    std::string modelUsed;
    std::string providerName;
    std::string errorCode;
    std::string errorMessage;
    uint32_t elapsedMs = 0;
};

struct ParsedTodoDraft {
    std::string title;
    std::string dueDate;
    std::string reminderAt;
    std::string recurrence;
    bool important = false;
    bool inMyDay = false;
    std::string listHint;
    std::vector<std::string> tags;
    std::vector<std::string> steps;
    std::string note;
};

class TOOLS3000CORE_API LlmCompletionClient final {
public:
    /// 从当前翻译服务配置中自动筛选最优通用大模型槽位（自动过滤翻译专用免费通道）
    static LlmEndpointSpec selectBestLlmProfile(const TranslationSettings& settings);

    /// 从模型原始文本中剥离 <think> 思考链与 Markdown 围栏，提取首个完整 JSON 对象/数组片段
    static std::string extractJsonPayload(std::string_view rawModelText);

    /// 解析 `todo.aiParse` 模型输出为结构化待办草稿列表
    static bool parseTodoAiParseResponse(
        std::string_view rawModelText,
        std::vector<ParsedTodoDraft>& outDrafts,
        std::string& outError);

    /// 解析 `todo.aiBreakdown` 模型输出为 1~10 条可执行子步骤列表
    static bool parseTodoAiBreakdownResponse(
        std::string_view rawModelText,
        std::vector<std::string>& outSteps,
        std::string& outError);

    /// 使用指定端点执行一次结构化文本补全（阻塞调用，调用方须在异步工作线程中执行）
    static LlmCompletionResult completeText(
        const LlmEndpointSpec& spec,
        std::string_view systemPrompt,
        std::string_view userPrompt,
        const std::atomic<bool>* cancelFlag = nullptr);

    /// 使用当前持久化配置执行一次结构化文本补全
    static LlmCompletionResult completeWithConfiguredProfile(
        std::string_view systemPrompt,
        std::string_view userPrompt,
        const std::atomic<bool>* cancelFlag = nullptr);
};

/// 在 MessageBridge 上注册 `todo.aiStatus` / `todo.aiParse` / `todo.aiBreakdown` 宿主处理器
TOOLS3000CORE_API void registerTodoAiIpcHandlers(tools3000::core::MessageBridge& bridge);

}  // namespace tools3000::core::translate

#endif  // TOOLS3000_CORE_TRANSLATE_LLMCOMPLETIONCLIENT_H

#pragma once
// ─────────────────────────────────────────────────────────────────────────────
// TranslationTypes.h — 跨模块通用翻译引擎契约模型与常量单一事实源 (SSOT)
// ─────────────────────────────────────────────────────────────────────────────

#ifndef TOOLS3000_CORE_TRANSLATE_TRANSLATIONTYPES_H
#define TOOLS3000_CORE_TRANSLATE_TRANSLATIONTYPES_H

#include <cstddef>
#include <cstdint>
#include <functional>
#include <string>
#include <vector>

namespace tools3000::core::translate {

namespace TranslationConstants {
    inline constexpr const char* kProviderAutoFree = "auto_free";
    inline constexpr const char* kProviderOpenAiCompatible = "openai_compatible";
    inline constexpr const char* kProviderDeepL = "deepl";
    inline constexpr const char* kProviderClaude = "claude";
    inline constexpr const char* kDefaultProvider = kProviderOpenAiCompatible;

    inline constexpr const char* kFreePrimaryEdge = "edge";
    inline constexpr const char* kFreePrimaryGoogle = "google";

    inline constexpr const char* kTargetLangAuto = "auto";
    inline constexpr const char* kDefaultSecondaryTargetLang = "en";

    inline constexpr const char* kDefaultOpenAiBaseUrl = "https://api.openai.com/v1";
    inline constexpr const char* kDefaultOpenAiModel = "gpt-4o-mini";
    inline constexpr const char* kDefaultClaudeBaseUrl = "https://api.anthropic.com/v1";
    inline constexpr const char* kDefaultClaudeModel = "claude-3-5-haiku-latest";
    inline constexpr const char* kIndexTranslateHost = "index-translate.bilibili.com";
    inline constexpr const char* kIndexTranslateBaseUrl = "https://index-translate.bilibili.com/v1";
    inline constexpr const char* kIndexTranslateDefaultModel = "Index-Translate-9B";

    inline constexpr const char* kPromptPresetAccurate = "accurate";
    inline constexpr const char* kPromptPresetAcademic = "academic";
    inline constexpr const char* kPromptPresetNatural = "natural";
    inline constexpr const char* kPromptPresetCode = "code";
    inline constexpr const char* kPromptPresetPolish = "polish";
    inline constexpr const char* kPromptPresetCustom = "custom";

    inline constexpr const char* kDefaultSelectionIconBlacklist =
        "Code.exe,devenv.exe,WindowsTerminal.exe,cmd.exe,powershell.exe,pwsh.exe";

    inline constexpr int kDefaultTimeoutMs = 15000;
    inline constexpr int kMinTimeoutMs = 3000;
    inline constexpr int kMaxTimeoutMs = 60000;

    inline constexpr size_t kMaxHttpResponseBytes = 4u * 1024u * 1024u;
    inline constexpr size_t kMaxBatchCharacters = 18000u;
    inline constexpr size_t kMaxGlossaryEntries = 120u;
    inline constexpr size_t kMaxCompareEngines = 4u;
    inline constexpr int kEdgeTokenTtlSeconds = 480; // 8 分钟，避免 10 分钟过期边界撞车
    inline constexpr float kAutoCjkThresholdRatio = 0.28f;
} // namespace TranslationConstants

/// 翻译提供方类型
enum class TranslationProviderKind : int {
    AutoFree = 0,         // 免 Key 免费双源（Microsoft Edge 主通道 + Google Translate 备选）
    OpenAiCompatible = 1, // BYOK OpenAI 兼容协议（OpenAI / DeepSeek / Gemini / 中转站 / 本地 Ollama）
    DeepL = 2,            // BYOK DeepL API（自动按 :fx 后缀路由 Free/Pro，支持自定义端点）
    Claude = 3,           // BYOK 原生 Anthropic Claude Messages API
};

/// 持久化翻译设置快照（与 ConfigManager /translate/* 单一事实源对应）
struct TranslationSettings {
    std::string provider = TranslationConstants::kDefaultProvider;
    std::string freePrimary = TranslationConstants::kFreePrimaryEdge;
    std::string targetLang = TranslationConstants::kTargetLangAuto;
    std::string secondaryTargetLang = TranslationConstants::kDefaultSecondaryTargetLang;

    // 默认开箱即用：Bilibili Index-Translate 免费免 Key 公网端点（同时完整兼容 OpenAI / DeepSeek / 本地 Ollama）
    std::string openaiBaseUrl = TranslationConstants::kIndexTranslateBaseUrl;
    std::string openaiApiKey; // 内存态明文；持久化自动经 Windows DPAPI 加密
    std::string openaiModel = TranslationConstants::kIndexTranslateDefaultModel;

    // BYOK: DeepL
    std::string deeplBaseUrl;
    std::string deeplApiKey; // 内存态明文；持久化自动经 Windows DPAPI 加密

    // BYOK: Anthropic Claude
    std::string claudeBaseUrl = TranslationConstants::kDefaultClaudeBaseUrl;
    std::string claudeApiKey; // 内存态明文；持久化自动经 Windows DPAPI 加密存 /translate/claudeApiKeyEnc
    std::string claudeModel = TranslationConstants::kDefaultClaudeModel;

    // AI 场景 Prompt 预设与专业术语表
    std::string promptPreset = TranslationConstants::kPromptPresetAccurate;
    std::string customSystemPrompt;
    std::string glossaryText; // 每行 "原词 = 译词" / "原词 -> 译词" / "原词: 译词"

    // 多引擎同屏并行对照默认引擎集合（上限 4 家）
    std::vector<std::string> compareEngines = {"index_translate", "edge_free", "google_free"};

    // 划词自动浮标 & 三连空格就地翻译（均默认关闭）
    bool selectionIconEnabled = false;
    std::string selectionIconBlacklist = TranslationConstants::kDefaultSelectionIconBlacklist;
    bool tripleSpaceTranslateEnabled = false;

    // 多模态 VLM Vision OCR 通道（默认关闭）
    bool vlmOcrEnabled = false;
    std::string vlmOcrModel;

    int timeoutMs = TranslationConstants::kDefaultTimeoutMs;
};

/// OpenAI 兼容通道模型自适应分批、超时下限与安全并发策略（单一事实源）
struct OpenAiBatchPolicy {
    size_t maxCharsPerBatch = 4500;
    size_t maxItemsPerBatch = 20;
    int effectiveTimeoutMs = TranslationConstants::kDefaultTimeoutMs;
    size_t maxConcurrency = 2;
};

/// 翻译长耗时链路实时阶段事件（多批次长图/自动重试/主备容灾切源）
enum class TranslationStage : uint32_t {
    BatchProgress     = 1u, // 长文本/多段贴图分批翻译进度（current=已完成批数, total=总批数, detail=providerId）
    RetryingTransient = 2u, // 上游短暂波动或超时二分重试（detail=providerId）
    SwitchingFallback = 3u, // 主通道繁忙/失败，自动切换备用翻译通道（detail=fallbackProviderId）
};

using TranslationStageCallback = std::function<void(
    TranslationStage stage,
    uint32_t current,
    uint32_t total,
    const std::string& detail)>;

/// 批量翻译请求载荷
struct TranslationBatchRequest {
    std::vector<std::string> texts;
    std::string sourceLangOverride; // 空或 "auto" 时自动检测源语种；非空时显式传给底层引擎
    std::string targetLangOverride; // 非空时覆盖配置中的 targetLang
    std::string uiLanguageCode;     // 当前界面语种（如 "zh-CN" / "en" / "ja"），用于 auto 智能判定
    bool lockTargetLanguage = false; // 为 true 时锁定显式 targetLangOverride，不触发副目标语种反向互译与同语种免译跳过
    bool bypassCache = false;       // 连通性实测探针置 true，强制绕过会话缓存与同语种跳过
    std::string promptPresetOverride; // 非空时覆盖配置中的 promptPreset
    TranslationStageCallback onStage; // 可选实时阶段回调（仅多批/重试/切源时触发，单批快路径零打扰）
};

/// 单个翻译供应商的贡献明细（支持 1 / 2 / N+ 多源聚合与缓存/容灾溯源）
struct TranslationProviderContrib {
    std::string providerId;  // "index_translate" | "edge_free" | "google_free" | "deepl" | "openai_compatible" | "claude"
    std::string displayName; // 自定义 AI 模型短名（如 "gpt-4o-mini" / "claude-3-5-haiku-latest"）；内置引擎可留空按 UI 语种动态渲染
    uint32_t itemCount = 0;  // 该供应商贡献的文本段数
    bool fromCache = false;  // 是否完全命中会话缓存
    bool isFallback = false; // 是否经由容灾切源兜底产出
};

/// 批量翻译结果载荷
struct TranslationBatchResult {
    bool success = false;
    std::vector<std::string> translations;
    std::string providerUsed;        // "index_translate" | "edge_free" | "google_free" | "openai_compatible" | "deepl" | "claude" | "*_cache"
    std::vector<TranslationProviderContrib> providerBreakdown; // 真实贡献供应商明细（按主力/段数降序去重汇总）
    std::string detectedSourceLang;  // 如 "en" / "zh-Hans" / "ja"
    std::string effectiveTargetLang; // 实际翻译目标语种代码
    uint32_t elapsedMs = 0;
    std::string errorCode;           // "empty_input" | "cancelled" | "missing_api_key" | "invalid_endpoint" | "network" | "http_error" | "rate_limited" | "invalid_response"
    std::string errorDetail;
};

/// 多引擎并行对照中单个引擎的独立结果
struct SingleEngineTranslateResult {
    std::string providerId;
    std::string displayName;
    bool success = false;
    std::string translatedText;
    std::string detectedSourceLang;
    uint32_t elapsedMs = 0;
    std::string errorCode;
    std::string errorDetail;
};

/// 多引擎同屏并行对照汇总结果
struct MultiEngineTranslateResult {
    bool anySuccess = false;
    std::string detectedSourceLang;
    std::string effectiveTargetLang;
    std::vector<SingleEngineTranslateResult> results;
};

} // namespace tools3000::core::translate

#endif // TOOLS3000_CORE_TRANSLATE_TRANSLATIONTYPES_H

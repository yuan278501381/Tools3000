#pragma once
// ─────────────────────────────────────────────────────────────────────────────
// TranslationService.h — 跨模块通用多引擎翻译服务 (Tools3000Core 导出)
//
// 职责:
//   1. 通过多态策略分发统一管理免 Key 免费双源 (Edge 主 + Google 备)
//      与 BYOK (OpenAI 兼容 / DeepSeek / 本地 Ollama / DeepL)；
//   2. 自动继承 Windows 系统代理、DPAPI 加密保存 API Key、严禁日志泄露凭据；
//   3. 严格按需联网（仅用户显式触发翻译或连通性测试时发请求，零后台静默流量）。
// ─────────────────────────────────────────────────────────────────────────────

#ifndef TOOLS3000_CORE_TRANSLATE_TRANSLATIONSERVICE_H
#define TOOLS3000_CORE_TRANSLATE_TRANSLATIONSERVICE_H

#include "core/utils/Export.h"
#include "core/translate/TranslationTypes.h"

#include <atomic>
#include <mutex>
#include <string>
#include <string_view>
#include <utility>
#include <vector>

namespace tools3000::core::translate {

class TOOLS3000CORE_API TranslationService final {
public:
    static TranslationService& instance();

    /// 读取持久化翻译设置（自动解密 DPAPI 密钥）
    TranslationSettings loadSettings() const;

    /// 保存翻译设置（自动使用 DPAPI 加密密钥，严禁明文落盘）
    bool saveSettings(const TranslationSettings& settings);

    /// 使用当前配置执行批量翻译（线程安全；cancelFlag 置 true 时尽快中止）
    TranslationBatchResult translateBatch(
        const TranslationBatchRequest& request,
        const std::atomic<bool>* cancelFlag = nullptr);

    /// 使用指定配置执行批量翻译（供连通性测试与单元测试注入使用）
    TranslationBatchResult translateBatchWithSettings(
        const TranslationBatchRequest& request,
        const TranslationSettings& settings,
        const std::atomic<bool>* cancelFlag = nullptr);

    /// 多引擎同屏并行对照翻译（按勾选顺序并发请求最多 4 家独立引擎，互不容灾、客观返回各家译文与耗时）
    MultiEngineTranslateResult translateMultiEngine(
        const std::string& text,
        const std::vector<std::string>& engineIds,
        const std::string& sourceLangOverride,
        const std::string& targetLangOverride,
        const std::string& uiLanguageCode,
        const std::string& promptPresetOverride = "",
        const std::atomic<bool>* cancelFlag = nullptr);

    /// 多引擎同屏并行对照翻译（注入显式设置，便于测试与未保存预览）
    MultiEngineTranslateResult translateMultiEngineWithSettings(
        const std::string& text,
        const std::vector<std::string>& engineIds,
        const std::string& sourceLangOverride,
        const std::string& targetLangOverride,
        const std::string& uiLanguageCode,
        const TranslationSettings& baseSettings,
        const std::string& promptPresetOverride = "",
        const std::atomic<bool>* cancelFlag = nullptr);

    /// 清除内存中的临时令牌缓存（插件卸载或切换网络环境时调用）
    void clearTokenCache();

    // ── 纯静态工具与解析函数（单一事实源，100% 离线单元测试覆盖） ──────────────

    static TranslationProviderKind parseProviderKind(std::string_view provider) noexcept;
    static std::string canonicalizeLanguageCode(std::string_view raw);

    /// 智能双向目标语种判定：targetLang == "auto" 时按样本 CJK 占比自动切换主/副目标语种
    static std::string resolveEffectiveTargetLanguage(
        const std::vector<std::string>& texts,
        std::string_view configuredTargetLang,
        std::string_view secondaryTargetLang,
        std::string_view uiLanguageCode);

    /// 多引擎独立翻译工作台目标语种解析（#552 单一事实源）：
    /// - 源语为自动检测 ("auto") 且目标语为空、"auto" 或规范化后等于有效第一目标语种时，
    ///   自动交由 resolveEffectiveTargetLanguage 触发反向互译第二语言；
    /// - 指定非自动源语或手动切换为不同于第一目标语种的第三语种时，严格锁定用户选语。
    static std::string resolveMultiEngineEffectiveTargetLanguage(
        const std::vector<std::string>& texts,
        std::string_view sourceLangOverride,
        std::string_view targetLangOverride,
        std::string_view configuredTargetLang,
        std::string_view secondaryTargetLang,
        std::string_view uiLanguageCode);

    /// 规范化 OpenAI 兼容接口地址（自动补全 /chat/completions，允许本地 localhost HTTP）
    static bool normalizeOpenAiChatUrl(std::string_view baseUrl, std::string& outFullUrl);

    /// 判断提供方类型是否为合法的独立槽位 kind（覆盖 11 种受支持类型）
    static bool isSupportedProfileKind(std::string_view kind) noexcept;

    /// 判断 providerId 字符串是否为受支持的顶层 provider（含 auto_free 与全部 11 种槽位 kind）
    static bool isSupportedProviderId(std::string_view provider) noexcept;

    /// 规范化提供方 kind 别名（如 "openai"->"openai_compatible", "free_auto"->"auto_free", "edge"->"edge_free", "google"->"google_free"）
    static std::string normalizeProfileKind(std::string_view raw);

    /// 获取对应 kind 的默认显示名称
    static std::string defaultDisplayNameForKind(std::string_view kind, bool isChineseUi);

    /// 在配置槽位中按 ID 精确查找（不存在返回 nullptr）
    static const TranslationProfile* findProfileById(
        const TranslationSettings& settings,
        std::string_view profileId) noexcept;

    /// 解析当前激活的服务槽位（优先 activeProfileId；为空返回 nullptr 以回退旧 provider 字段）
    static const TranslationProfile* resolveActiveProfile(
        const TranslationSettings& settings) noexcept;

    /// 从旧顶层配置无损生成独立服务槽位集合（首次迁移专用，绝不将私有 Key 迁入免 Key 槽位）
    static std::vector<TranslationProfile> migrateLegacyToProfiles(
        const TranslationSettings& settings);

    /// 构造严格凭据隔离的槽位执行配置副本（清空所有无关厂商凭据，杜绝 Key 串台）
    static TranslationSettings buildIsolatedSettingsForProfile(
        const TranslationSettings& baseSettings,
        const TranslationProfile& profile);

    /// 将槽位列表序列化为脱敏 UI JSON 数组字符串（绝不包含明文 apiKey/appId 或 DPAPI 密文）
    static std::string serializeProfilesForUiJson(
        const std::vector<TranslationProfile>& profiles);

    /// 从 UI 提交的 JSON 数组安全合并槽位列表（空 apiKey/appId 且未传 clear* 时保留同 id 旧密钥）
    static bool mergeProfilesFromUiJson(
        std::string_view profilesJson,
        const std::vector<TranslationProfile>& existing,
        std::vector<TranslationProfile>& outMerged,
        std::string& outError);

    /// 规范化 Anthropic Claude Messages 接口地址（自动补全 /v1/messages 或 /messages）
    static bool normalizeClaudeMessagesUrl(std::string_view baseUrl, std::string& outFullUrl);

    /// 解析专业术语表文本（支持每行 "A = B" / "A -> B" / "A: B"，忽略注释与空行，上限 120 条）
    static std::vector<std::pair<std::string, std::string>> parseGlossaryEntries(std::string_view glossaryText);

    /// 按场景 Prompt 预设（accurate/academic/natural/code/polish/custom）与术语表构建 AI 系统提示词
    static std::string buildAiSystemPrompt(
        const TranslationSettings& settings,
        std::string_view targetLangHumanName);

    /// 构建 AI 系统提示词完整重载（支持显式源语言名与批量 JSON 数组模式约束）
    static std::string buildAiSystemPrompt(
        const TranslationSettings& settings,
        std::string_view targetLangHumanName,
        std::string_view sourceLangHumanName,
        bool batchJsonMode);

    /// 判断 URL 是否指向本机环回地址（localhost / 127.0.0.1 / [::1]），本地 Ollama 免 Key 放行
    static bool isLoopbackHttpUrl(std::string_view url) noexcept;

    /// 判断 URL 是否指向官方内置免 Key 公网 OpenAI 兼容端点（如 index-translate.bilibili.com）
    static bool isKeylessPublicOpenAiUrl(std::string_view url) noexcept;

    /// 按接口类型（内置免 Key 公网 / 本机环回 / 通用云端 BYOK）与模型规模计算自适应分批与安全并发策略
    static OpenAiBatchPolicy resolveOpenAiBatchPolicy(
        std::string_view fullUrl,
        std::string_view model,
        int configuredTimeoutMs) noexcept;

    /// 规范化 DeepL 端点地址（空值时自动按 :fx 后缀路由免费/专业端点）
    static bool normalizeDeepLUrl(std::string_view customBaseUrl,
                                  std::string_view apiKey,
                                  std::string& outFullUrl);

    /// 将目标语言代码映射到各引擎协议规范代码
    static std::string toEdgeLangCode(std::string_view canonicalLang);
    static std::string toGoogleLangCode(std::string_view canonicalLang);
    static std::string toDeepLLangCode(std::string_view canonicalLang);
    static std::string toDeepLSourceLangCode(std::string_view canonicalLang);
    static std::string toNiuTransLangCode(std::string_view canonicalLang);
    static std::string toBaiduLangCode(std::string_view canonicalLang);
    static std::string toTencentTmtLangCode(std::string_view canonicalLang);
    static std::string toVolcLangCode(std::string_view canonicalLang);
    static std::string toAzureLangCode(std::string_view canonicalLang);
    static std::string toHumanLanguageName(std::string_view canonicalLang);

    /// 基于字符脚本分布的轻量本地源语种推测（当上游如 AI 模型未返回 detectedSourceLang 时作展示补充）
    static std::string detectDominantSourceLang(const std::vector<std::string>& texts);

    /// 将内部翻译通道标识格式化为简洁可读名称（供贴图/划词浮窗阶段提示共用）
    static std::string formatProviderShortName(std::string_view providerId, bool isChineseUi);

    /// 结合当前配置格式化单个供应商可读短名（AI 自定义模型展示真实模型名，内置通道按 UI 语种本地化）
    static std::string formatProviderDisplayName(
        const TranslationSettings& settings,
        std::string_view providerId,
        bool isChineseUi);

    /// 将多源贡献列表按 1 / 2 / N+ 规则格式化为低噪微署名短串与完整悬停明细（UTF-8）
    static void formatProviderBreakdownSummary(
        const std::vector<TranslationProviderContrib>& breakdown,
        uint32_t elapsedMs,
        bool isChineseUi,
        std::string& outShortSummary,
        std::string& outDetailTooltip);

    /// 针对完整批量翻译结果生成低噪微署名短串与悬停明细（自动兼容无 breakdown 的单源/缓存结果）
    static void formatProviderSummary(
        const TranslationSettings& settings,
        const TranslationBatchResult& result,
        bool isChineseUi,
        std::string& outShortSummary,
        std::string& outDetailTooltip);

    /// 协议响应解析器（纯函数，支持单元测试精确验证各类边界响应）
    static bool parseEdgeTranslateResponse(
        std::string_view responseBody,
        size_t expectedCount,
        std::vector<std::string>& outTranslations,
        std::string& outDetectedLang);

    static bool parseGoogleTranslateResponse(
        std::string_view responseBody,
        std::string& outMergedText,
        std::string& outDetectedLang);

    static bool parseOpenAiBatchResponse(
        std::string_view responseBody,
        size_t expectedCount,
        std::vector<std::string>& outTranslations);

    /// 解析单条纯文本直译响应（规避单段划词含大量引号/换行时的 JSON 转义崩溃）
    static bool parseOpenAiSingleTextResponse(
        std::string_view responseBody,
        std::string& outTranslation);

    static bool parseDeepLTranslateResponse(
        std::string_view responseBody,
        size_t expectedCount,
        std::vector<std::string>& outTranslations,
        std::string& outDetectedLang);

    /// 解析 Anthropic Claude Messages API 响应（提取 content[].type=="text" 并复用思考链剥离与批量 JSON 解析）
    static bool parseClaudeTranslateResponse(
        std::string_view responseBody,
        size_t expectedCount,
        std::vector<std::string>& outTexts,
        std::string& outError);

    /// 从微软 Bing/Edge 翻译页 HTML 提取按需会话凭据（纯函数，支持离线单测）
    static bool parseBingTranslatorCredentials(
        std::string_view htmlBody,
        std::string& outIg,
        std::string& outIid,
        std::string& outKey,
        std::string& outToken);

    /// Windows DPAPI 密钥持久化加密/解密与前端遮罩辅助
    static std::string protectSecretForStorage(std::string_view plainSecret);
    static std::string unprotectSecretFromStorage(std::string_view storedSecret);
    static std::string maskApiKeyForUi(std::string_view plainSecret);

private:
    TranslationService() = default;
    ~TranslationService() = default;
    TranslationService(const TranslationService&) = delete;
    TranslationService& operator=(const TranslationService&) = delete;

    struct BingSessionCreds {
        std::string host;
        std::string ig;
        std::string iid;
        std::string key;
        std::string token;
        std::string cookieHeader;
        int64_t expireUnix = 0;
        uint32_t reqSeq = 0;
    };

    std::mutex m_edgeTokenMutex;
    BingSessionCreds m_cachedBingCreds;
    std::atomic<int64_t> m_edgeCooldownUntilUnix{0};

    bool acquireBingCredentials(int timeoutMs,
                                const std::atomic<bool>* cancelFlag,
                                BingSessionCreds& outCreds,
                                std::string& outErrorCode,
                                std::string& outErrorDetail);
};

} // namespace tools3000::core::translate

#endif // TOOLS3000_CORE_TRANSLATE_TRANSLATIONSERVICE_H

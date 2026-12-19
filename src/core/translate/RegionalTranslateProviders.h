#pragma once
// ─────────────────────────────────────────────────────────────────────────────
// RegionalTranslateProviders.h — 5 大传统/专业机翻适配器与 16 语种映射 (SSOT)
//
// 覆盖适配器:
//   - niutrans          小牛翻译 (单 API Key, POST JSON)
//   - baidu             百度翻译开放平台 (AppID + SecretKey + MD5 签名)
//   - tencent_tmt       腾讯云机器翻译 TMT (SecretId + SecretKey + TC3-HMAC-SHA256)
//   - volc_translate    火山翻译 Volcengine (AK + SK + HMAC-SHA256 v4)
//   - azure_translator  Microsoft Azure Translator (Key + 可选 Region)
//
// 全部基于 Win32 WinHTTP 与 TranslateCrypto (BCrypt)，零新增第三方依赖，
// 原生兼容 x64 与 ARM64，并暴露纯函数签名/载荷/解析接口供离线单元测试验证。
// ─────────────────────────────────────────────────────────────────────────────

#ifndef TOOLS3000_CORE_TRANSLATE_REGIONALTRANSLATEPROVIDERS_H
#define TOOLS3000_CORE_TRANSLATE_REGIONALTRANSLATEPROVIDERS_H

#include "core/utils/Export.h"
#include "core/translate/TranslationTypes.h"

#include <atomic>
#include <cstdint>
#include <functional>
#include <string>
#include <string_view>
#include <utility>
#include <vector>

namespace tools3000::core::translate {

/// 区域机翻 HTTP 请求描述（纯数据结构，支持单测 Mock 注入）
struct RegionalHttpRequest {
    std::string method = "POST";
    std::string url;
    std::vector<std::pair<std::string, std::string>> headers;
    std::string body;
    int timeoutMs = TranslationConstants::kDefaultTimeoutMs;
};

/// 区域机翻 HTTP 响应描述
struct RegionalHttpResponse {
    bool transportOk = false;
    bool cancelled = false;
    uint32_t statusCode = 0;
    uint32_t win32Error = 0;
    std::string body;
};

using RegionalHttpExecutor = std::function<RegionalHttpResponse(
    const RegionalHttpRequest& req,
    const std::atomic<bool>* cancelFlag)>;

class TOOLS3000CORE_API RegionalTranslateProviders final {
public:
    /// 判断提供方 kind 是否属于 5 大传统/专业机翻适配器
    static bool isRegionalProviderKind(std::string_view kind) noexcept;

    /// 获取对应区域机翻官方默认 HTTPS 端点（未命中返回空）
    static std::string defaultBaseUrlForKind(std::string_view kind);

    /// 获取对应区域机翻默认区域（腾讯 ap-guangzhou，火山 cn-north-1，其他空）
    static std::string defaultRegionForKind(std::string_view kind);

    /// URL 安全校验（仅允许 HTTPS 与本机环回 HTTP；拒绝 userinfo、控制字符及云元数据/0.0.0.0 SSRF）
    static bool validateSafeEndpointUrl(
        std::string_view rawUrl,
        bool allowLoopbackHttp,
        std::string& outNormalizedUrl);

    /// RFC 3986 UTF-8 URL 百分号编码
    static std::string percentEncodeUtf8(std::string_view input);

    // ── 16 语种精确映射（覆盖 zh-Hans/zh-Hant/en/ja/ko/fr/de/es/ru/pt/it/vi/id/ar/pl/tr）──
    static std::string toNiuTransLangCode(std::string_view canonicalLang);
    static std::string toBaiduLangCode(std::string_view canonicalLang);
    static std::string toTencentTmtLangCode(std::string_view canonicalLang);
    static std::string toVolcLangCode(std::string_view canonicalLang);
    static std::string toAzureLangCode(std::string_view canonicalLang);

    // ── 纯函数签名 / 请求构造器（100% 离线可单测，确定性输出） ──────────────────

    /// 计算百度翻译 MD5 小写十六进制签名：md5(appId + queryUtf8 + salt + secretKey)
    static bool computeBaiduSign(
        std::string_view appId,
        std::string_view queryUtf8,
        std::string_view salt,
        std::string_view secretKey,
        std::string& outSignHex);

    static bool buildNiuTransRequest(
        std::string_view text,
        std::string_view effectiveSourceLang,
        std::string_view effectiveTargetLang,
        const TranslationProfile& profile,
        int timeoutMs,
        RegionalHttpRequest& outReq,
        std::string& outErrCode,
        std::string& outErrDetail);

    static bool buildBaiduRequest(
        std::string_view queryUtf8,
        std::string_view effectiveSourceLang,
        std::string_view effectiveTargetLang,
        const TranslationProfile& profile,
        std::string_view salt,
        int timeoutMs,
        RegionalHttpRequest& outReq,
        std::string& outErrCode,
        std::string& outErrDetail);

    static bool buildTencentTmtRequest(
        const std::vector<std::string>& texts,
        std::string_view effectiveSourceLang,
        std::string_view effectiveTargetLang,
        const TranslationProfile& profile,
        int64_t unixTimestamp,
        int timeoutMs,
        RegionalHttpRequest& outReq,
        std::string& outErrCode,
        std::string& outErrDetail);

    static bool buildVolcTranslateRequest(
        const std::vector<std::string>& texts,
        std::string_view effectiveSourceLang,
        std::string_view effectiveTargetLang,
        const TranslationProfile& profile,
        int64_t unixTimestamp,
        int timeoutMs,
        RegionalHttpRequest& outReq,
        std::string& outErrCode,
        std::string& outErrDetail);

    static bool buildAzureTranslatorRequest(
        const std::vector<std::string>& texts,
        std::string_view effectiveSourceLang,
        std::string_view effectiveTargetLang,
        const TranslationProfile& profile,
        int timeoutMs,
        RegionalHttpRequest& outReq,
        std::string& outErrCode,
        std::string& outErrDetail);

    // ── 纯函数响应解析器（100% 离线可单测） ──────────────────────────────────

    static bool parseNiuTransResponse(
        std::string_view body,
        std::string& outText,
        std::string& outDetectedLang,
        std::string& outErrCode,
        std::string& outErrDetail);

    static bool parseBaiduResponse(
        std::string_view body,
        std::vector<std::string>& outDstLines,
        std::string& outDetectedLang,
        std::string& outErrCode,
        std::string& outErrDetail);

    static bool parseTencentTmtResponse(
        std::string_view body,
        size_t expectedCount,
        std::vector<std::string>& outTranslations,
        std::string& outDetectedLang,
        std::string& outErrCode,
        std::string& outErrDetail);

    static bool parseVolcTranslateResponse(
        std::string_view body,
        size_t expectedCount,
        std::vector<std::string>& outTranslations,
        std::string& outDetectedLang,
        std::string& outErrCode,
        std::string& outErrDetail);

    static bool parseAzureTranslatorResponse(
        std::string_view body,
        size_t expectedCount,
        std::vector<std::string>& outTranslations,
        std::string& outDetectedLang,
        std::string& outErrCode,
        std::string& outErrDetail);

    /// 多态策略分发执行 5 大传统/专业机翻适配器（httpExecutor 为空时默认走 WinHTTP）
    static TranslationBatchResult executeRegionalProvider(
        std::string_view kind,
        const std::vector<std::string>& texts,
        const std::string& effectiveSourceLang,
        const std::string& effectiveTargetLang,
        const TranslationProfile& profile,
        int timeoutMs,
        const std::atomic<bool>* cancelFlag = nullptr,
        const RegionalHttpExecutor& httpExecutor = {});

    /// 内部共享默认 WinHTTP 执行器
    static RegionalHttpResponse executeWinHttp(
        const RegionalHttpRequest& req,
        const std::atomic<bool>* cancelFlag);
};

} // namespace tools3000::core::translate

#endif // TOOLS3000_CORE_TRANSLATE_REGIONALTRANSLATEPROVIDERS_H

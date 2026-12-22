#pragma once
// ─────────────────────────────────────────────────────────────────────────────
// PrefInsightPolicy.h — 槽 4 (/v1/pref) 低熵偏好快照与槽 3 v6 稳态采集策略 (SSOT)
//
// 隐私与低熵物理隔离红线（可源码与抓包 100% 审计）：
//   1. 与 Slot 1 (/v1/latest)、Slot 2 (/v1/env)、Slot 3 (/v1/mod) 物理独立，
//      绝不携带 v/a/o/l/ol/p/f/ocr/idx/s/m/dpi/ram/th/adm 等跨槽维度；
//   2. 仅输出 8 个极低熵固定白名单枚举/Top-20 国家区域粗桶，零设备 ID、零频次、
//      零时间戳、零用户内容、零应用名/路径/自定义 URL；
//   3. 受 /general/anonymousUpdatePing 总开关与 72 小时稳态门控双重保护，每月最多 1 次。
// ─────────────────────────────────────────────────────────────────────────────

#ifndef TOOLS3000_CORE_UPDATE_PREFINSIGHTPOLICY_H
#define TOOLS3000_CORE_UPDATE_PREFINSIGHTPOLICY_H

#include "core/config/ConfigManager.h"

#include <array>
#include <cctype>
#include <cstdint>
#include <iterator>
#include <string>
#include <string_view>
#include <vector>

#include <nlohmann/json.hpp>

namespace tools3000::core {

/// 槽 4（/v1/pref）72h 稳态核心默认偏好与粗粒度 Windows 区域快照（8 维低熵白名单）
struct PrefInsightSnapshot {
    std::string searchHome;          // sh: "files" | "launcher" | "recent"
    std::string capturePost;         // cp: "toolbar" | "pin" | "copy" | "ocr" | "translate"
    std::string captureGranularity;  // cg: "std" | "fine" | "off"
    bool takeoverWinS = false;       // sw: "0" | "1"
    std::string translateMode;       // tm: "free" | "byok" | "local"
    std::string searchMemMode;       // sm: "full" | "trim" | "stop"
    std::string surfaceMaterial;     // mat: "mica" | "acrylic" | "solid"
    std::string winRegion;           // rg: Top-20 ISO 2-letter lowercase or "other"
};

namespace detail {

inline std::string trimLowerAsciiPref(std::string_view raw) {
    size_t begin = 0;
    size_t end = raw.size();
    while (begin < end && std::isspace(static_cast<unsigned char>(raw[begin]))) {
        ++begin;
    }
    while (end > begin && std::isspace(static_cast<unsigned char>(raw[end - 1]))) {
        --end;
    }
    std::string out;
    out.reserve(end - begin);
    for (size_t i = begin; i < end; ++i) {
        out.push_back(static_cast<char>(std::tolower(static_cast<unsigned char>(raw[i]))));
    }
    return out;
}

inline std::string extractEndpointHostLower(std::string_view rawUrl) {
    std::string low = trimLowerAsciiPref(rawUrl);
    if (low.empty()) {
        return {};
    }
    if (const size_t schemePos = low.find("://"); schemePos != std::string::npos) {
        low.erase(0, schemePos + 3);
    }
    const size_t pathPos = low.find_first_of("/?#");
    if (pathPos != std::string::npos) {
        low.resize(pathPos);
    }
    if (low.empty()) {
        return {};
    }
    if (low.front() == '[') {
        const size_t closeBracket = low.find(']');
        return (closeBracket != std::string::npos) ? low.substr(0, closeBracket + 1) : low;
    }
    const size_t colonPos = low.find(':');
    if (colonPos != std::string::npos) {
        low.resize(colonPos);
    }
    return low;
}

inline bool isLoopbackTranslateEndpoint(std::string_view rawUrl) {
    const std::string host = extractEndpointHostLower(rawUrl);
    return host == "localhost" || host == "127.0.0.1" ||
           host == "::1" || host == "[::1]" || host == "0.0.0.0";
}

inline bool isKeylessPublicTranslateEndpoint(std::string_view rawUrl) {
    const std::string host = extractEndpointHostLower(rawUrl);
    return host == "index-translate.bilibili.com";
}

inline bool jsonArrayHasAnyEntry(const ConfigManager& cfg, const std::string& key) {
    if (!cfg.has(key)) {
        return false;
    }
    const auto val = cfg.get<nlohmann::json>(key, nlohmann::json());
    return val.is_array() && !val.empty();
}

inline std::string readJsonStringField(const nlohmann::json& obj, const char* key) {
    if (!obj.is_object()) {
        return {};
    }
    const auto it = obj.find(key);
    if (it == obj.end() || !it->is_string()) {
        return {};
    }
    return it->get<std::string>();
}

}  // namespace detail

/// Top-20 ISO 3166-1 alpha-2 小写区域白名单（与 Worker ALLOWED_PREF_REGION 100% 逐字节对齐）
inline constexpr std::array<std::string_view, 20> kAllowedPrefTop20Regions = {
    "cn", "us", "tw", "hk", "jp", "kr", "de", "fr", "gb", "ru",
    "br", "es", "it", "pl", "tr", "vn", "id", "in", "ca", "au",
};

/// 槽 4 区域代码粗分桶：仅放行 Top-20 小写 ISO-2，其余全部折叠为 "other"
inline std::string normalizeWindowsRegionBucket(std::string_view rawIso2) {
    const std::string low = detail::trimLowerAsciiPref(rawIso2);
    if (low.size() != 2) {
        return "other";
    }
    for (const auto allowed : kAllowedPrefTop20Regions) {
        if (low == allowed) {
            return low;
        }
    }
    return "other";
}

/// 槽 4 搜索启动页白名单归一化（"files" | "launcher" | "recent"，默认 "files"）
inline std::string normalizePrefSearchHome(std::string_view raw) {
    const std::string low = detail::trimLowerAsciiPref(raw);
    if (low == "launcher" || low == "recent") {
        return low;
    }
    return "files";
}

/// 槽 4 截图选区完成后动作白名单归一化（"toolbar" | "pin" | "copy" | "ocr" | "translate"，默认 "toolbar"）
inline std::string normalizePrefCapturePost(std::string_view raw) {
    const std::string low = detail::trimLowerAsciiPref(raw);
    if (low == "pin" || low == "copy" || low == "ocr" || low == "translate") {
        return low;
    }
    return "toolbar";
}

/// 槽 4 截图元素探测模式与粒度白名单归一化（"std" | "fine" | "off"，默认 "std"）
inline std::string normalizePrefCaptureGranularity(std::string_view raw) {
    const std::string low = detail::trimLowerAsciiPref(raw);
    if (low == "fine" || low == "off") {
        return low;
    }
    return "std";
}

/// 槽 4 界面渲染材质偏好白名单归一化（"mica" | "acrylic" | "solid"，默认 "mica"）
inline std::string normalizePrefSurfaceMaterial(std::string_view raw) {
    const std::string low = detail::trimLowerAsciiPref(raw);
    if (low == "acrylic") {
        return "acrylic";
    }
    if (low == "solid" || low == "warm") {
        return "solid";
    }
    return "mica";
}

/// 槽 4 翻译引擎模式白名单归一化（"free" | "byok" | "local"，默认 "free"）
inline std::string normalizePrefTranslateMode(std::string_view raw) {
    const std::string low = detail::trimLowerAsciiPref(raw);
    if (low == "byok" || low == "local") {
        return low;
    }
    return "free";
}

/// 槽 4 搜索服务内存策略白名单归一化（"full" | "trim" | "stop"，默认 "trim"）
inline std::string normalizePrefSearchMemMode(std::string_view raw) {
    const std::string low = detail::trimLowerAsciiPref(raw);
    if (low == "full_resident" || low == "full") {
        return "full";
    }
    if (low == "idle_stop" || low == "stop") {
        return "stop";
    }
    return "trim";
}

/// 根据当前生效的翻译提供方、端点地址与槽位 ID 归类为 free / byok / local 三档
inline std::string classifyTranslateEngineMode(
    std::string_view rawProvider,
    std::string_view rawBaseUrl,
    std::string_view rawProfileId = {}) {
    const std::string provider = detail::trimLowerAsciiPref(rawProvider);
    const std::string profileId = detail::trimLowerAsciiPref(rawProfileId);

    if (provider == "ollama" || provider == "local" ||
        detail::isLoopbackTranslateEndpoint(rawBaseUrl)) {
        return "local";
    }

    if (provider.empty() ||
        provider == "auto_free" ||
        provider == "free_auto" ||
        provider == "index_translate" ||
        provider == "edge_free" ||
        provider == "google_free" ||
        provider == "bing" ||
        provider == "google" ||
        provider == "bilibili") {
        return "free";
    }

    if (provider == "openai_compatible" || provider == "openai") {
        if (profileId == "builtin_index_translate" ||
            detail::isKeylessPublicTranslateEndpoint(rawBaseUrl)) {
            return "free";
        }
        return "byok";
    }

    if (provider == "deepl" ||
        provider == "claude" ||
        provider == "niutrans" ||
        provider == "baidu" ||
        provider == "tencent_tmt" ||
        provider == "volc_translate" ||
        provider == "azure_translator") {
        return "byok";
    }

    return "free";
}

/// 运行期通过标准 Win32 API 读取系统国家/区域 ISO-2 并折叠为 Top-20 / "other"
inline std::string detectWindowsRegionBucket() {
    wchar_t iso2[16]{};
    const GEOID geo = ::GetUserGeoID(GEOCLASS_NATION);
    if (geo == GEOID_NOT_AVAILABLE) {
        return "other";
    }
    const int len = ::GetGeoInfoW(geo, GEO_ISO2, iso2, static_cast<int>(std::size(iso2)), 0);
    if (len <= 1) {
        return "other";
    }
    std::string ascii;
    ascii.reserve(static_cast<size_t>(len - 1));
    for (int i = 0; i < len - 1 && iso2[i] != L'\0'; ++i) {
        const wchar_t ch = iso2[i];
        if (ch >= L'A' && ch <= L'Z') {
            ascii.push_back(static_cast<char>(ch - L'A' + 'a'));
        } else if (ch >= L'a' && ch <= L'z') {
            ascii.push_back(static_cast<char>(ch));
        } else {
            return "other";
        }
    }
    return normalizeWindowsRegionBucket(ascii);
}

/// 严格按固定顺序构造槽 4 脱钩路径：/v1/pref?sh=<sh>&cp=<cp>&cg=<cg>&sw=<0|1>&tm=<tm>&sm=<sm>&mat=<mat>&rg=<rg>
inline std::string buildPrefInsightPath(const PrefInsightSnapshot& pref, bool allowAnonymousPing) {
    if (!allowAnonymousPing) {
        return {};
    }
    const std::string sh = normalizePrefSearchHome(pref.searchHome);
    const std::string cp = normalizePrefCapturePost(pref.capturePost);
    const std::string cg = normalizePrefCaptureGranularity(pref.captureGranularity);
    const char* sw = pref.takeoverWinS ? "1" : "0";
    const std::string tm = normalizePrefTranslateMode(pref.translateMode);
    const std::string sm = normalizePrefSearchMemMode(pref.searchMemMode);
    const std::string mat = normalizePrefSurfaceMaterial(pref.surfaceMaterial);
    const std::string rg = normalizeWindowsRegionBucket(pref.winRegion);

    return "/v1/pref?sh=" + sh +
           "&cp=" + cp +
           "&cg=" + cg +
           "&sw=" + sw +
           "&tm=" + tm +
           "&sm=" + sm +
           "&mat=" + mat +
           "&rg=" + rg;
}

/// 只读采集本地配置中的 8 个低熵默认偏好（不启服务、不写盘、不读任何密钥与内容）
inline PrefInsightSnapshot collectLocalPrefInsightSnapshot(const ConfigManager& cfg) {
    PrefInsightSnapshot snap{};

    // 1. sh: 搜索空态启动页（与 GPUI current_search_home_mode_key 对齐：files | recent | launcher）
    bool emptyQueryShowAll = true;
    if (cfg.has("/search/uiPreferences/emptyQueryShowAll")) {
        emptyQueryShowAll = cfg.get<bool>("/search/uiPreferences/emptyQueryShowAll", true);
    } else if (cfg.has("/search/emptyQueryShowAll")) {
        emptyQueryShowAll = cfg.get<bool>("/search/emptyQueryShowAll", true);
    }
    if (emptyQueryShowAll) {
        snap.searchHome = "files";
    } else {
        bool showHistoryOnEmpty = false;
        if (cfg.has("/search/uiPreferences/showHistoryOnEmpty")) {
            showHistoryOnEmpty = cfg.get<bool>("/search/uiPreferences/showHistoryOnEmpty", false);
        } else if (cfg.has("/search/showHistoryOnEmpty")) {
            showHistoryOnEmpty = cfg.get<bool>("/search/showHistoryOnEmpty", false);
        }
        nlohmann::json sectionOrder = nlohmann::json::array();
        if (cfg.has("/search/uiPreferences/homeSectionOrder")) {
            sectionOrder = cfg.get<nlohmann::json>("/search/uiPreferences/homeSectionOrder", nlohmann::json::array());
        } else if (cfg.has("/search/homeSectionOrder")) {
            sectionOrder = cfg.get<nlohmann::json>("/search/homeSectionOrder", nlohmann::json::array());
        }
        const bool firstIsRecentHistory =
            sectionOrder.is_array() && !sectionOrder.empty() && sectionOrder[0].is_string() &&
            sectionOrder[0].get<std::string>() == "recentHistory";
        snap.searchHome = (showHistoryOnEmpty && firstIsRecentHistory) ? "recent" : "launcher";
    }

    // 2. cp: 截图选区松手后默认动作（#348 精确配置键 /capture/afterSelectionAction）
    snap.capturePost = normalizePrefCapturePost(
        cfg.get<std::string>("/capture/afterSelectionAction", "toolbar"));

    // 3. cg: 截图智能元素探测开关与粒度（/capture/autoDetectWindow + /capture/elementDetectGranularity）
    if (!cfg.get<bool>("/capture/autoDetectWindow", true)) {
        snap.captureGranularity = "off";
    } else {
        snap.captureGranularity = normalizePrefCaptureGranularity(
            cfg.get<std::string>("/capture/elementDetectGranularity", "standard"));
    }

    // 4. sw: 是否接管系统 Win+S
    snap.takeoverWinS = cfg.get<bool>("/search/takeoverWinS", false);

    // 5. tm: 翻译引擎模式（优先读取生效的多槽位 activeProfile，否则按顶层 /translate/provider + baseUrl 判定）
    constexpr const char* kDefaultFreeIndexTranslateUrl = "https://index-translate.bilibili.com/v1";
    std::string effectiveProvider = cfg.get<std::string>("/translate/provider", "openai_compatible");
    std::string effectiveBaseUrl = cfg.get<std::string>("/translate/openaiBaseUrl", kDefaultFreeIndexTranslateUrl);
    if (detail::trimLowerAsciiPref(effectiveProvider) == "claude") {
        effectiveBaseUrl = cfg.get<std::string>("/translate/claudeBaseUrl", "");
    } else if (detail::trimLowerAsciiPref(effectiveProvider) == "deepl") {
        effectiveBaseUrl = cfg.get<std::string>("/translate/deeplBaseUrl", "");
    }
    const std::string activeProfileId = detail::trimLowerAsciiPref(
        cfg.get<std::string>("/translate/activeProfileId", ""));
    std::string matchedProfileId;
    if (!activeProfileId.empty() && cfg.has("/translate/profiles")) {
        const auto profiles = cfg.get<nlohmann::json>("/translate/profiles", nlohmann::json::array());
        if (profiles.is_array()) {
            for (const auto& item : profiles) {
                if (!item.is_object()) continue;
                const std::string itemId = detail::trimLowerAsciiPref(detail::readJsonStringField(item, "id"));
                if (itemId == activeProfileId) {
                    matchedProfileId = itemId;
                    const std::string itemKind = detail::readJsonStringField(item, "kind");
                    if (!itemKind.empty()) {
                        effectiveProvider = itemKind;
                    }
                    effectiveBaseUrl = detail::readJsonStringField(item, "baseUrl");
                    break;
                }
            }
        }
    }
    snap.translateMode = classifyTranslateEngineMode(effectiveProvider, effectiveBaseUrl, matchedProfileId);

    // 6. sm: 搜索服务内存策略
    snap.searchMemMode = normalizePrefSearchMemMode(
        cfg.get<std::string>("/search/memoryMode", "idle_trim"));

    // 7. mat: 界面渲染材质偏好（/general/surfaceMaterial -> mica | acrylic | solid）
    snap.surfaceMaterial = normalizePrefSurfaceMaterial(
        cfg.get<std::string>("/general/surfaceMaterial", "mica"));

    // 8. rg: Windows 系统区域 Top-20 粗分桶
    snap.winRegion = detectWindowsRegionBucket();
    return snap;
}

/// 槽 3 (c=6) 稳态纯布尔功能有无判断：绝不读取条目数量、应用名、URL、路径或任何凭据
inline void appendSteadyStateSlot3FeatureCodes(
    const ConfigManager& cfg,
    std::vector<std::string>& outCodes) {
    if (detail::jsonArrayHasAnyEntry(cfg, "/search/pinnedItems") ||
        detail::jsonArrayHasAnyEntry(cfg, "/search/uiPreferences/pinnedItems")) {
        outCodes.emplace_back("use_sch_pin");
    }
    if (cfg.get<bool>("/search/externalApiEnabled", false)) {
        outCodes.emplace_back("use_cli_mcp");
    }
    // 只读检测自动/云端备份总开关布尔态，绝不触碰任何目标目录、WebDAV URL、S3 端点或凭据字段
    if (cfg.get<bool>("/backup/enabled", false) ||
        cfg.get<bool>("/backup/autoBackupOnExit", false)) {
        outCodes.emplace_back("use_backup");
    }
}

/// 构造设置页隐私透明预览中 slots["pref"] 对象（完全兼容既有 slots 对象契约）
inline nlohmann::json buildPrefPreviewSlotJson(
    const PrefInsightSnapshot& prefSnap,
    bool active,
    const std::string& prefUrl,
    bool sentThisMonth,
    bool waitingSteadyState,
    int64_t remainingHours) {
    return {
        {"active", active},
        {"endpoint", "/v1/pref"},
        {"url", prefUrl},
        {"cadence", "monthly_after_72h_steady_state"},
        {"privacyNote", "Physically decoupled from version/OS/hardware/modules; 8 coarse enum & Top-20 region whitelist fields only (sh/cp/cg/sw/tm/sm/mat/rg); zero device ID/IP/user content."},
        {"sentThisMonth", sentThisMonth},
        {"waitingSteadyState", waitingSteadyState},
        {"remainingHours", remainingHours},
        {"fields", {
            {"sh", normalizePrefSearchHome(prefSnap.searchHome)},
            {"cp", normalizePrefCapturePost(prefSnap.capturePost)},
            {"cg", normalizePrefCaptureGranularity(prefSnap.captureGranularity)},
            {"sw", prefSnap.takeoverWinS ? "1" : "0"},
            {"tm", normalizePrefTranslateMode(prefSnap.translateMode)},
            {"sm", normalizePrefSearchMemMode(prefSnap.searchMemMode)},
            {"mat", normalizePrefSurfaceMaterial(prefSnap.surfaceMaterial)},
            {"rg", normalizeWindowsRegionBucket(prefSnap.winRegion)},
        }},
    };
}

}  // namespace tools3000::core

#endif  // TOOLS3000_CORE_UPDATE_PREFINSIGHTPOLICY_H

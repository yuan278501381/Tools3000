// ─────────────────────────────────────────────────────────────────────────────
// TranslationProfileStore.cpp — 翻译设置持久化、多服务独立槽位与 DPAPI 凭据存储
// ─────────────────────────────────────────────────────────────────────────────

#include "core/translate/TranslationService.h"
#include "core/translate/TranslationInternal.h"
#include "core/translate/RegionalTranslateProviders.h"

#include "core/config/ConfigManager.h"
#include "core/i18n/UiI18n.h"
#include "core/utils/WinUtils.h"

#include <windows.h>
#include <wincrypt.h>

#include <algorithm>
#include <cctype>
#include <cstdint>
#include <cstring>
#include <string>
#include <unordered_map>
#include <utility>
#include <vector>

#include <nlohmann/json.hpp>

namespace tools3000::core::translate {

namespace {

using json = nlohmann::json;

constexpr const char* kDpapiPrefix = "dpapi:";

std::string normalizeCompareEngineId(
    std::string_view raw,
    const std::vector<TranslationProfile>& profiles = {}) {
    const std::string trimmed = internal::trimAscii(raw);
    if (trimmed.empty()) return {};

    bool hasEnabledProfiles = false;
    for (const auto& p : profiles) {
        if (p.enabled && !p.id.empty()) {
            hasEnabledProfiles = true;
            break;
        }
    }

    // 1. 优先精确匹配已配置的独立槽位 ID（若槽位列表存在已启用项，绝不放行已禁用的槽位）
    for (const auto& p : profiles) {
        if (!p.id.empty() && p.id == trimmed) {
            if (!hasEnabledProfiles || p.enabled) {
                return p.id;
            }
            return {};
        }
    }

    // 2. 兼容历史旧别名，优先映射到对应 kind 的已启用最高优先级槽位 ID（确保与设置槽位 100% 契约统一）
    const std::string low = internal::toLowerAscii(trimmed);
    std::string canonicalKind = low;
    if (low == "edge" || low == "free_edge" || low == "microsoft_edge") {
        canonicalKind = TranslationConstants::kProviderEdgeFree;
    } else if (low == "google" || low == "free_google") {
        canonicalKind = TranslationConstants::kProviderGoogleFree;
    } else if (low == "bilibili") {
        canonicalKind = TranslationConstants::kProviderIndexTranslate;
    } else if (low == "openai") {
        canonicalKind = TranslationConstants::kProviderOpenAiCompatible;
    }

    if (hasEnabledProfiles) {
        if (const TranslationProfile* byKind = internal::findBestEnabledProfileByKind(profiles, canonicalKind)) {
            return byKind->id;
        }
        // 用户已明确配置启用槽位集合时，严禁私自复活已被禁用的内置引擎
        return {};
    }

    if (TranslationService::isSupportedProfileKind(canonicalKind)) {
        return canonicalKind;
    }
    return {};
}

std::vector<std::string> fallbackCompareEnginesFromProfiles(
    const std::vector<TranslationProfile>& profiles) {
    std::vector<const TranslationProfile*> enabled;
    for (const auto& p : profiles) {
        if (p.enabled && !p.id.empty()) {
            enabled.push_back(&p);
        }
    }
    std::stable_sort(enabled.begin(), enabled.end(), [](const TranslationProfile* a, const TranslationProfile* b) {
        return a->priority < b->priority;
    });
    std::vector<std::string> out;
    const size_t cap = (std::min)(enabled.size(), static_cast<size_t>(3));
    out.reserve(cap);
    for (size_t i = 0; i < cap; ++i) {
        out.push_back(enabled[i]->id);
    }
    if (out.empty()) {
        out = {"index_translate", "edge_free", "google_free"};
    }
    return out;
}

bool isValidProfileIdToken(std::string_view id) noexcept {
    if (id.empty() || id.size() > 64u) return false;
    for (unsigned char c : id) {
        const bool ok = (c >= 'a' && c <= 'z') || (c >= 'A' && c <= 'Z') ||
                        (c >= '0' && c <= '9') || c == '_' || c == '-' || c == '.';
        if (!ok) return false;
    }
    return true;
}

struct Utf8CpSpan {
    size_t offset = 0;
    size_t len = 0;
    uint32_t cp = 0;
};

size_t decodeValidUtf8Codepoint(std::string_view input, size_t pos, uint32_t& outCp) noexcept {
    outCp = 0;
    if (pos >= input.size()) return 0;
    const unsigned char b0 = static_cast<unsigned char>(input[pos]);
    if (b0 < 0x80u) {
        outCp = b0;
        return 1;
    }
    if (b0 >= 0xC2u && b0 <= 0xDFu) {
        if (pos + 1 < input.size()) {
            const unsigned char b1 = static_cast<unsigned char>(input[pos + 1]);
            if ((b1 & 0xC0u) == 0x80u) {
                outCp = (static_cast<uint32_t>(b0 & 0x1Fu) << 6) | static_cast<uint32_t>(b1 & 0x3Fu);
                return 2;
            }
        }
        return 0;
    }
    if (b0 >= 0xE0u && b0 <= 0xEFu) {
        if (pos + 2 < input.size()) {
            const unsigned char b1 = static_cast<unsigned char>(input[pos + 1]);
            const unsigned char b2 = static_cast<unsigned char>(input[pos + 2]);
            if ((b1 & 0xC0u) == 0x80u && (b2 & 0xC0u) == 0x80u) {
                if (b0 == 0xE0u && b1 < 0xA0u) return 0;
                if (b0 == 0xEDu && b1 >= 0xA0u) return 0;
                outCp = (static_cast<uint32_t>(b0 & 0x0Fu) << 12) |
                        (static_cast<uint32_t>(b1 & 0x3Fu) << 6) |
                        static_cast<uint32_t>(b2 & 0x3Fu);
                return 3;
            }
        }
        return 0;
    }
    if (b0 >= 0xF0u && b0 <= 0xF4u) {
        if (pos + 3 < input.size()) {
            const unsigned char b1 = static_cast<unsigned char>(input[pos + 1]);
            const unsigned char b2 = static_cast<unsigned char>(input[pos + 2]);
            const unsigned char b3 = static_cast<unsigned char>(input[pos + 3]);
            if ((b1 & 0xC0u) == 0x80u && (b2 & 0xC0u) == 0x80u && (b3 & 0xC0u) == 0x80u) {
                if (b0 == 0xF0u && b1 < 0x90u) return 0;
                if (b0 == 0xF4u && b1 >= 0x90u) return 0;
                outCp = (static_cast<uint32_t>(b0 & 0x07u) << 18) |
                        (static_cast<uint32_t>(b1 & 0x3Fu) << 12) |
                        (static_cast<uint32_t>(b2 & 0x3Fu) << 6) |
                        static_cast<uint32_t>(b3 & 0x3Fu);
                return 4;
            }
        }
        return 0;
    }
    return 0;
}

/// 清洗任意字节串为 100% 合法 UTF-8 并剔除内嵌 NUL，确保历史脏数据永不触发 nlohmann::json type_error.316
std::string sanitizeUtf8Clean(std::string_view input) {
    if (input.empty()) return {};
    std::string out;
    out.reserve(input.size());
    size_t i = 0;
    while (i < input.size()) {
        uint32_t cp = 0;
        const size_t seqLen = decodeValidUtf8Codepoint(input, i, cp);
        if (seqLen > 0) {
            if (cp != 0u) {
                out.append(input.data() + i, seqLen);
            }
            i += seqLen;
        } else {
            out.append("\xEF\xBF\xBD", 3);
            ++i;
        }
    }
    return out;
}

bool isMaskPlaceholderCodepoint(uint32_t cp) noexcept {
    return cp == 0x002Au || // '*'
           cp == 0x2022u || // '•' bullet
           cp == 0x25CFu || // '●' black circle
           cp == 0x00B7u || // '·' middle dot
           cp == 0x2219u || // '∙' bullet operator
           cp == 0x2217u || // '∗' asterisk operator
           cp == 0xFF0Au;   // '＊' fullwidth asterisk
}

bool isUnicodeSpaceCodepoint(uint32_t cp) noexcept {
    return cp == ' ' || cp == '\t' || cp == '\r' || cp == '\n' ||
           cp == '\v' || cp == '\f' || cp == 0x00A0u || cp == 0x3000u;
}

/// 判断提交的密钥字符串是否为纯掩码占位串（如 "********" / "••••••••••••"）
bool isPureMaskPlaceholderSecret(std::string_view raw) noexcept {
    if (raw.empty()) return false;
    size_t maskCount = 0;
    size_t i = 0;
    while (i < raw.size()) {
        uint32_t cp = 0;
        const size_t seqLen = decodeValidUtf8Codepoint(raw, i, cp);
        if (seqLen == 0) {
            return false;
        }
        i += seqLen;
        if (isUnicodeSpaceCodepoint(cp)) {
            continue;
        }
        if (isMaskPlaceholderCodepoint(cp)) {
            ++maskCount;
        } else {
            return false;
        }
    }
    return maskCount > 0;
}

/// 判断 UI 提交的密钥字段是否属于未修改占位（纯掩码或与旧脱敏掩码一致），绝不用掩码覆盖真密钥
bool isUnchangedOrMaskedSecretSubmission(
    std::string_view submittedTrimmed,
    std::string_view prevPlain,
    bool canInheritPrev) {
    if (submittedTrimmed.empty()) return true;
    if (isPureMaskPlaceholderSecret(submittedTrimmed)) return true;
    if (canInheritPrev && !prevPlain.empty()) {
        const std::string prevMasked = TranslationService::maskApiKeyForUi(prevPlain);
        if (!prevMasked.empty() && submittedTrimmed == prevMasked) {
            return true;
        }
    }
    return false;
}

TranslationProfile sanitizeProfileForStorage(const TranslationProfile& raw) {
    TranslationProfile p{};
    p.id = internal::trimAscii(sanitizeUtf8Clean(raw.id));
    p.kind = TranslationService::normalizeProfileKind(sanitizeUtf8Clean(raw.kind));
    if (!TranslationService::isSupportedProfileKind(p.kind)) {
        p.kind.clear();
    }
    p.displayName = internal::trimAscii(sanitizeUtf8Clean(raw.displayName));
    if (p.displayName.size() > 128u) {
        p.displayName = WinUtils::truncateUtf8Head(p.displayName, 128u);
    }
    p.baseUrl = internal::trimAscii(sanitizeUtf8Clean(raw.baseUrl));
    p.model = internal::trimAscii(sanitizeUtf8Clean(raw.model));
    p.apiKey = internal::trimAscii(sanitizeUtf8Clean(raw.apiKey));
    p.appId = internal::trimAscii(sanitizeUtf8Clean(raw.appId));
    p.region = internal::trimAscii(sanitizeUtf8Clean(raw.region));
    p.enabled = raw.enabled;
    p.priority = std::clamp(raw.priority, -1000, 10000);

    // 免 Key 内置端点强制清空任何意外传入的密钥，从源头杜绝私钥误发公网
    if (p.kind == TranslationConstants::kProviderIndexTranslate) {
        p.baseUrl = TranslationConstants::kIndexTranslateBaseUrl;
        if (p.model.empty()) p.model = TranslationConstants::kIndexTranslateDefaultModel;
        p.apiKey.clear();
        p.appId.clear();
    } else if (p.kind == TranslationConstants::kProviderEdgeFree ||
               p.kind == TranslationConstants::kProviderGoogleFree) {
        p.baseUrl.clear();
        p.model.clear();
        p.apiKey.clear();
        p.appId.clear();
        p.region.clear();
    } else if (p.kind == TranslationConstants::kProviderOpenAiCompatible) {
        if (TranslationService::isKeylessPublicOpenAiUrl(p.baseUrl)) {
            p.apiKey.clear();
            p.appId.clear();
        }
    } else if (RegionalTranslateProviders::isRegionalProviderKind(p.kind)) {
        if (p.region.empty()) {
            p.region = RegionalTranslateProviders::defaultRegionForKind(p.kind);
        }
    }
    return p;
}

std::vector<TranslationProfile> loadProfilesFromJsonNode(const json& arr) {
    std::vector<TranslationProfile> out;
    if (!arr.is_array()) return out;
    out.reserve((std::min)(arr.size(), TranslationConstants::kMaxTranslationProfiles));
    for (const auto& item : arr) {
        if (!item.is_object()) continue;
        TranslationProfile p{};
        p.id = item.value("id", std::string{});
        p.kind = item.value("kind", std::string{});
        p.displayName = item.value("displayName", std::string{});
        p.baseUrl = item.value("baseUrl", std::string{});
        p.model = item.value("model", std::string{});
        p.region = item.value("region", std::string{});
        p.enabled = item.value("enabled", true);
        p.priority = item.value("priority", static_cast<int>(out.size()));

        std::string rawKey = item.value("apiKeyEnc", std::string{});
        if (rawKey.empty()) {
            rawKey = item.value("apiKey", std::string{});
        }
        p.apiKey = TranslationService::unprotectSecretFromStorage(rawKey);

        std::string rawAppId = item.value("appIdEnc", std::string{});
        if (rawAppId.empty()) {
            rawAppId = item.value("appId", std::string{});
        }
        p.appId = TranslationService::unprotectSecretFromStorage(rawAppId);

        p = sanitizeProfileForStorage(p);
        if (!isValidProfileIdToken(p.id) || p.kind.empty()) continue;
        bool dup = false;
        for (const auto& existing : out) {
            if (existing.id == p.id) {
                dup = true;
                break;
            }
        }
        if (dup) continue;
        out.push_back(std::move(p));
        if (out.size() >= TranslationConstants::kMaxTranslationProfiles) break;
    }
    return out;
}

json serializeProfilesForStorageJson(const std::vector<TranslationProfile>& profiles) {
    json arr = json::array();
    for (const auto& raw : profiles) {
        const TranslationProfile p = sanitizeProfileForStorage(raw);
        if (!isValidProfileIdToken(p.id) || p.kind.empty()) continue;
        // 严禁落盘明文 apiKey / appId，一律经 Windows DPAPI 加密写入 *Enc 键
        arr.push_back(json{
            {"id", p.id},
            {"kind", p.kind},
            {"displayName", p.displayName},
            {"baseUrl", p.baseUrl},
            {"model", p.model},
            {"apiKeyEnc", TranslationService::protectSecretForStorage(p.apiKey)},
            {"appIdEnc", TranslationService::protectSecretForStorage(p.appId)},
            {"region", p.region},
            {"enabled", p.enabled},
            {"priority", p.priority}
        });
        if (arr.size() >= TranslationConstants::kMaxTranslationProfiles) break;
    }
    return arr;
}

std::string base64Encode(const uint8_t* data, size_t len) {
    if (!data || len == 0) return {};
    DWORD outLen = 0;
    if (!CryptBinaryToStringA(
            data, static_cast<DWORD>(len),
            CRYPT_STRING_BASE64 | CRYPT_STRING_NOCRLF,
            nullptr, &outLen) || outLen == 0) {
        return {};
    }
    std::string encoded(outLen, '\0');
    if (!CryptBinaryToStringA(
            data, static_cast<DWORD>(len),
            CRYPT_STRING_BASE64 | CRYPT_STRING_NOCRLF,
            encoded.data(), &outLen)) {
        return {};
    }
    while (!encoded.empty() && encoded.back() == '\0') encoded.pop_back();
    return encoded;
}

bool base64Decode(std::string_view input, std::vector<uint8_t>& outBytes) {
    outBytes.clear();
    if (input.empty()) return false;
    DWORD outLen = 0;
    if (!CryptStringToBinaryA(
            input.data(), static_cast<DWORD>(input.size()),
            CRYPT_STRING_BASE64,
            nullptr, &outLen, nullptr, nullptr) || outLen == 0) {
        return false;
    }
    outBytes.resize(outLen);
    if (!CryptStringToBinaryA(
            input.data(), static_cast<DWORD>(input.size()),
            CRYPT_STRING_BASE64,
            outBytes.data(), &outLen, nullptr, nullptr)) {
        outBytes.clear();
        return false;
    }
    outBytes.resize(outLen);
    return true;
}

} // namespace

namespace internal {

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

std::string normalizePromptPreset(std::string_view raw) {
    const std::string low = toLowerAscii(trimAscii(raw));
    if (low == TranslationConstants::kPromptPresetAcademic ||
        low == TranslationConstants::kPromptPresetNatural ||
        low == TranslationConstants::kPromptPresetCode ||
        low == TranslationConstants::kPromptPresetPolish ||
        low == TranslationConstants::kPromptPresetCustom ||
        low == TranslationConstants::kPromptPresetAccurate) {
        return low;
    }
    return TranslationConstants::kPromptPresetAccurate;
}

std::vector<std::string> sanitizeCompareEngines(
    const std::vector<std::string>& rawList,
    const std::vector<TranslationProfile>& profiles) {
    std::vector<std::string> out;
    out.reserve(TranslationConstants::kMaxCompareEngines);
    for (const auto& item : rawList) {
        const std::string id = normalizeCompareEngineId(item, profiles);
        if (id.empty()) continue;
        if (std::find(out.begin(), out.end(), id) != out.end()) continue;
        out.push_back(id);
        if (out.size() >= TranslationConstants::kMaxCompareEngines) break;
    }
    return out;
}

const TranslationProfile* findBestEnabledProfileByKind(
    const std::vector<TranslationProfile>& profiles,
    std::string_view kind) noexcept {
    const TranslationProfile* best = nullptr;
    for (const auto& p : profiles) {
        if (!p.enabled || p.kind != kind) continue;
        if (!best || p.priority < best->priority) {
            best = &p;
        }
    }
    return best;
}

} // namespace internal

// ─────────────────────────────────────────────────────────────────────────────
// 持久化设置加载与保存
// ─────────────────────────────────────────────────────────────────────────────

TranslationSettings TranslationService::loadSettings() const {
    auto& cfg = ConfigManager::instance();
    TranslationSettings s{};
    const std::string rawProvider = cfg.get<std::string>(
        "/translate/provider", TranslationConstants::kDefaultProvider);
    s.provider = isSupportedProviderId(rawProvider)
        ? rawProvider
        : std::string(TranslationConstants::kDefaultProvider);
    s.freePrimary = cfg.get<std::string>("/translate/freePrimary", TranslationConstants::kFreePrimaryEdge);
    if (s.freePrimary != TranslationConstants::kFreePrimaryEdge &&
        s.freePrimary != TranslationConstants::kFreePrimaryGoogle) {
        s.freePrimary = TranslationConstants::kFreePrimaryEdge;
    }
    s.targetLang = cfg.get<std::string>("/translate/targetLang", TranslationConstants::kTargetLangAuto);
    if (s.targetLang.empty()) s.targetLang = TranslationConstants::kTargetLangAuto;
    s.secondaryTargetLang = cfg.get<std::string>(
        "/translate/secondaryTargetLang", TranslationConstants::kDefaultSecondaryTargetLang);
    if (s.secondaryTargetLang.empty()) s.secondaryTargetLang = TranslationConstants::kDefaultSecondaryTargetLang;

    s.openaiBaseUrl = sanitizeUtf8Clean(cfg.get<std::string>("/translate/openaiBaseUrl", TranslationConstants::kIndexTranslateBaseUrl));
    if (internal::trimAscii(s.openaiBaseUrl).empty()) s.openaiBaseUrl = TranslationConstants::kIndexTranslateBaseUrl;
    s.openaiApiKey = unprotectSecretFromStorage(cfg.get<std::string>("/translate/openaiApiKey", ""));
    const char* fallbackModel = isKeylessPublicOpenAiUrl(s.openaiBaseUrl)
        ? TranslationConstants::kIndexTranslateDefaultModel
        : TranslationConstants::kDefaultOpenAiModel;
    s.openaiModel = sanitizeUtf8Clean(cfg.get<std::string>("/translate/openaiModel", fallbackModel));
    if (internal::trimAscii(s.openaiModel).empty()) s.openaiModel = fallbackModel;

    s.deeplBaseUrl = sanitizeUtf8Clean(cfg.get<std::string>("/translate/deeplBaseUrl", ""));
    s.deeplApiKey = unprotectSecretFromStorage(cfg.get<std::string>("/translate/deeplApiKey", ""));

    // BYOK: Anthropic Claude（DPAPI 加密键 /translate/claudeApiKeyEnc，绝不明文落盘）
    s.claudeBaseUrl = sanitizeUtf8Clean(cfg.get<std::string>("/translate/claudeBaseUrl", TranslationConstants::kDefaultClaudeBaseUrl));
    if (internal::trimAscii(s.claudeBaseUrl).empty()) s.claudeBaseUrl = TranslationConstants::kDefaultClaudeBaseUrl;
    std::string rawClaudeKey = cfg.get<std::string>("/translate/claudeApiKeyEnc", "");
    if (rawClaudeKey.empty()) {
        rawClaudeKey = cfg.get<std::string>("/translate/claudeApiKey", "");
    }
    s.claudeApiKey = unprotectSecretFromStorage(rawClaudeKey);
    s.claudeModel = sanitizeUtf8Clean(cfg.get<std::string>("/translate/claudeModel", TranslationConstants::kDefaultClaudeModel));
    if (internal::trimAscii(s.claudeModel).empty()) s.claudeModel = TranslationConstants::kDefaultClaudeModel;

    // 多服务独立槽位：若尚未存在 /translate/profiles，自动从旧配置无损迁移（不写盘，待用户保存时固化）
    s.activeProfileId = internal::trimAscii(cfg.get<std::string>("/translate/activeProfileId", ""));
    const bool hasPersistedActiveProfileId = cfg.has("/translate/activeProfileId");
    const json rawProfiles = cfg.get<json>("/translate/profiles", json::array());
    if (rawProfiles.is_array() && !rawProfiles.empty()) {
        s.profiles = loadProfilesFromJsonNode(rawProfiles);
    }
    if (s.profiles.empty()) {
        s.profiles = migrateLegacyToProfiles(s);
        if (s.activeProfileId.empty() && !hasPersistedActiveProfileId) {
            if (s.provider == TranslationConstants::kProviderOpenAiCompatible) {
                s.activeProfileId = isKeylessPublicOpenAiUrl(s.openaiBaseUrl)
                    ? TranslationConstants::kProfileIdIndexTranslate
                    : TranslationConstants::kProfileIdOpenAiLegacy;
            } else if (s.provider == TranslationConstants::kProviderDeepL) {
                s.activeProfileId = TranslationConstants::kProfileIdDeepLLegacy;
            } else if (s.provider == TranslationConstants::kProviderClaude) {
                s.activeProfileId = TranslationConstants::kProfileIdClaudeLegacy;
            } else if (s.provider == TranslationConstants::kProviderIndexTranslate) {
                s.activeProfileId = TranslationConstants::kProfileIdIndexTranslate;
            } else if (s.provider == TranslationConstants::kProviderEdgeFree) {
                s.activeProfileId = TranslationConstants::kProfileIdEdgeFree;
            } else if (s.provider == TranslationConstants::kProviderGoogleFree) {
                s.activeProfileId = TranslationConstants::kProfileIdGoogleFree;
            }
            // 注意：旧 provider == auto_free 时保持 activeProfileId 为空，保留三重容灾闭环
        }
    }
    if (!s.activeProfileId.empty() && !findProfileById(s, s.activeProfileId)) {
        // 若指向已删除的槽位 ID，回退为空以平滑走旧 provider 路由，避免死链
        s.activeProfileId.clear();
    }

    // Prompt 预设与专业术语表
    s.promptPreset = internal::normalizePromptPreset(
        cfg.get<std::string>("/translate/promptPreset", TranslationConstants::kPromptPresetAccurate));
    s.customSystemPrompt = sanitizeUtf8Clean(cfg.get<std::string>("/translate/customSystemPrompt", ""));
    s.glossaryText = sanitizeUtf8Clean(cfg.get<std::string>("/translate/glossaryText", ""));

    // 多引擎对照默认引擎集合（上限 4 家，严格受已启用槽位约束，绝不偷偷复活用户已关闭的引擎）
    const auto rawCompare = cfg.get<std::vector<std::string>>(
        "/translate/compareEngines", {"index_translate", "edge_free", "google_free"});
    s.compareEngines = internal::sanitizeCompareEngines(rawCompare, s.profiles);
    if (s.compareEngines.empty()) {
        s.compareEngines = fallbackCompareEnginesFromProfiles(s.profiles);
    }

    // 划词浮标、三连空格与多模态 VLM OCR 开关
    s.selectionIconEnabled = cfg.get<bool>("/translate/selectionIconEnabled", false);
    s.selectionIconBlacklist = sanitizeUtf8Clean(cfg.get<std::string>(
        "/translate/selectionIconBlacklist", TranslationConstants::kDefaultSelectionIconBlacklist));
    s.tripleSpaceTranslateEnabled = cfg.get<bool>("/translate/tripleSpaceTranslateEnabled", false);
    s.vlmOcrEnabled = cfg.get<bool>("/translate/vlmOcrEnabled", false);
    s.vlmOcrModel = sanitizeUtf8Clean(cfg.get<std::string>("/translate/vlmOcrModel", ""));

    s.timeoutMs = std::clamp(
        cfg.get<int>("/translate/timeoutMs", TranslationConstants::kDefaultTimeoutMs),
        TranslationConstants::kMinTimeoutMs,
        TranslationConstants::kMaxTimeoutMs);
    return s;
}

bool TranslationService::saveSettings(const TranslationSettings& settings) {
    auto& cfg = ConfigManager::instance();
    std::string provider = isSupportedProviderId(settings.provider)
        ? settings.provider
        : std::string(TranslationConstants::kDefaultProvider);
    std::string freePrimary = (settings.freePrimary == TranslationConstants::kFreePrimaryGoogle)
        ? std::string(TranslationConstants::kFreePrimaryGoogle)
        : std::string(TranslationConstants::kFreePrimaryEdge);
    const std::string targetLang = settings.targetLang.empty()
        ? std::string(TranslationConstants::kTargetLangAuto)
        : canonicalizeLanguageCode(settings.targetLang);
    const std::string secondaryLang = settings.secondaryTargetLang.empty()
        ? std::string(TranslationConstants::kDefaultSecondaryTargetLang)
        : canonicalizeLanguageCode(settings.secondaryTargetLang);
    std::string openaiBase = internal::trimAscii(settings.openaiBaseUrl).empty()
        ? std::string(TranslationConstants::kIndexTranslateBaseUrl)
        : internal::trimAscii(settings.openaiBaseUrl);
    std::string openaiApiKey = internal::trimAscii(settings.openaiApiKey);
    std::string openaiModel = internal::trimAscii(settings.openaiModel).empty()
        ? std::string(isKeylessPublicOpenAiUrl(openaiBase)
            ? TranslationConstants::kIndexTranslateDefaultModel
            : TranslationConstants::kDefaultOpenAiModel)
        : internal::trimAscii(settings.openaiModel);
    std::string deeplBase = internal::trimAscii(settings.deeplBaseUrl);
    std::string deeplApiKey = internal::trimAscii(settings.deeplApiKey);
    std::string claudeBase = internal::trimAscii(settings.claudeBaseUrl).empty()
        ? std::string(TranslationConstants::kDefaultClaudeBaseUrl)
        : internal::trimAscii(settings.claudeBaseUrl);
    std::string claudeApiKey = internal::trimAscii(settings.claudeApiKey);
    std::string claudeModel = internal::trimAscii(settings.claudeModel).empty()
        ? std::string(TranslationConstants::kDefaultClaudeModel)
        : internal::trimAscii(settings.claudeModel);

    std::vector<TranslationProfile> sanitizedProfiles;
    sanitizedProfiles.reserve((std::min)(settings.profiles.size(), TranslationConstants::kMaxTranslationProfiles));
    for (const auto& raw : settings.profiles) {
        TranslationProfile p = sanitizeProfileForStorage(raw);
        if (!isValidProfileIdToken(p.id) || p.kind.empty()) continue;
        bool dup = false;
        for (const auto& existing : sanitizedProfiles) {
            if (existing.id == p.id) {
                dup = true;
                break;
            }
        }
        if (dup) continue;
        sanitizedProfiles.push_back(std::move(p));
        if (sanitizedProfiles.size() >= TranslationConstants::kMaxTranslationProfiles) break;
    }

    std::string activeProfileId = internal::trimAscii(settings.activeProfileId);
    const TranslationProfile* activeProf = nullptr;
    if (!activeProfileId.empty()) {
        for (const auto& p : sanitizedProfiles) {
            if (p.id == activeProfileId) {
                activeProf = &p;
                break;
            }
        }
        if (!activeProf) {
            activeProfileId.clear();
        }
    }

    // 同步旧顶层字段确保老模块/单测零断层，同时严格杜绝跨槽位 Key 串台
    if (activeProf) {
        if (activeProf->kind == TranslationConstants::kProviderIndexTranslate) {
            provider = TranslationConstants::kProviderOpenAiCompatible;
            openaiBase = TranslationConstants::kIndexTranslateBaseUrl;
            openaiModel = activeProf->model.empty()
                ? std::string(TranslationConstants::kIndexTranslateDefaultModel)
                : activeProf->model;
            openaiApiKey.clear(); // 免 Key 公益槽位绝不写入私有 Key
        } else if (activeProf->kind == TranslationConstants::kProviderOpenAiCompatible) {
            provider = TranslationConstants::kProviderOpenAiCompatible;
            openaiBase = activeProf->baseUrl.empty()
                ? std::string(TranslationConstants::kDefaultOpenAiBaseUrl)
                : activeProf->baseUrl;
            openaiModel = activeProf->model.empty()
                ? std::string(isKeylessPublicOpenAiUrl(openaiBase)
                    ? TranslationConstants::kIndexTranslateDefaultModel
                    : TranslationConstants::kDefaultOpenAiModel)
                : activeProf->model;
            openaiApiKey = isKeylessPublicOpenAiUrl(openaiBase) ? std::string() : activeProf->apiKey;
        } else if (activeProf->kind == TranslationConstants::kProviderDeepL) {
            provider = TranslationConstants::kProviderDeepL;
            deeplBase = activeProf->baseUrl;
            deeplApiKey = activeProf->apiKey;
        } else if (activeProf->kind == TranslationConstants::kProviderClaude) {
            provider = TranslationConstants::kProviderClaude;
            claudeBase = activeProf->baseUrl.empty()
                ? std::string(TranslationConstants::kDefaultClaudeBaseUrl)
                : activeProf->baseUrl;
            claudeModel = activeProf->model.empty()
                ? std::string(TranslationConstants::kDefaultClaudeModel)
                : activeProf->model;
            claudeApiKey = activeProf->apiKey;
        } else if (activeProf->kind == TranslationConstants::kProviderEdgeFree) {
            provider = TranslationConstants::kProviderAutoFree;
            freePrimary = TranslationConstants::kFreePrimaryEdge;
        } else if (activeProf->kind == TranslationConstants::kProviderGoogleFree) {
            provider = TranslationConstants::kProviderAutoFree;
            freePrimary = TranslationConstants::kFreePrimaryGoogle;
        } else if (RegionalTranslateProviders::isRegionalProviderKind(activeProf->kind)) {
            provider = activeProf->kind;
            // 绝不覆写 openai*/deepl*/claude* 旧字段，各槽位凭据严格隔离在 profiles 中
        }
    }

    const std::string promptPreset = internal::normalizePromptPreset(settings.promptPreset);
    std::vector<std::string> compareEngines = internal::sanitizeCompareEngines(settings.compareEngines, sanitizedProfiles);
    if (compareEngines.empty()) {
        compareEngines = fallbackCompareEnginesFromProfiles(sanitizedProfiles);
    }
    const int timeoutMs = std::clamp(
        settings.timeoutMs, TranslationConstants::kMinTimeoutMs, TranslationConstants::kMaxTimeoutMs);

    json patchTranslate = {
        {"provider", provider},
        {"freePrimary", freePrimary},
        {"targetLang", targetLang},
        {"secondaryTargetLang", secondaryLang},
        {"openaiBaseUrl", sanitizeUtf8Clean(openaiBase)},
        {"openaiApiKey", protectSecretForStorage(sanitizeUtf8Clean(openaiApiKey))},
        {"openaiModel", sanitizeUtf8Clean(openaiModel)},
        {"deeplBaseUrl", sanitizeUtf8Clean(deeplBase)},
        {"deeplApiKey", protectSecretForStorage(sanitizeUtf8Clean(deeplApiKey))},
        {"claudeBaseUrl", sanitizeUtf8Clean(claudeBase)},
        {"claudeApiKeyEnc", protectSecretForStorage(sanitizeUtf8Clean(claudeApiKey))},
        {"claudeModel", sanitizeUtf8Clean(claudeModel)},
        {"promptPreset", promptPreset},
        {"customSystemPrompt", sanitizeUtf8Clean(settings.customSystemPrompt)},
        {"glossaryText", sanitizeUtf8Clean(settings.glossaryText)},
        {"compareEngines", compareEngines},
        {"selectionIconEnabled", settings.selectionIconEnabled},
        {"selectionIconBlacklist", sanitizeUtf8Clean(settings.selectionIconBlacklist)},
        {"tripleSpaceTranslateEnabled", settings.tripleSpaceTranslateEnabled},
        {"vlmOcrEnabled", settings.vlmOcrEnabled},
        {"vlmOcrModel", internal::trimAscii(sanitizeUtf8Clean(settings.vlmOcrModel))},
        {"timeoutMs", timeoutMs}
    };
    // 始终显式落盘 activeProfileId（即便为空串），防止清空回退免费聚合自动兜底后被旧磁盘值或首次迁移逻辑覆盖
    patchTranslate["activeProfileId"] = activeProfileId;
    if (!sanitizedProfiles.empty()) {
        patchTranslate["profiles"] = serializeProfilesForStorageJson(sanitizedProfiles);
    }

    return cfg.mergePatch({{"translate", std::move(patchTranslate)}}, "/translate");
}

// ─────────────────────────────────────────────────────────────────────────────
// 提供方枚举分类、多槽位迁移、凭据隔离与 UI 脱敏序列化
// ─────────────────────────────────────────────────────────────────────────────

TranslationProviderKind TranslationService::parseProviderKind(std::string_view provider) noexcept {
    if (provider == TranslationConstants::kProviderOpenAiCompatible || provider == "openai") {
        return TranslationProviderKind::OpenAiCompatible;
    }
    if (provider == TranslationConstants::kProviderDeepL) {
        return TranslationProviderKind::DeepL;
    }
    if (provider == TranslationConstants::kProviderClaude) {
        return TranslationProviderKind::Claude;
    }
    if (provider == TranslationConstants::kProviderNiuTrans) {
        return TranslationProviderKind::NiuTrans;
    }
    if (provider == TranslationConstants::kProviderBaidu) {
        return TranslationProviderKind::Baidu;
    }
    if (provider == TranslationConstants::kProviderTencentTmt) {
        return TranslationProviderKind::TencentTmt;
    }
    if (provider == TranslationConstants::kProviderVolcTranslate) {
        return TranslationProviderKind::VolcTranslate;
    }
    if (provider == TranslationConstants::kProviderAzureTranslator) {
        return TranslationProviderKind::AzureTranslator;
    }
    if (provider == TranslationConstants::kProviderIndexTranslate) {
        return TranslationProviderKind::IndexTranslate;
    }
    if (provider == TranslationConstants::kProviderEdgeFree || provider == "edge") {
        return TranslationProviderKind::EdgeFree;
    }
    if (provider == TranslationConstants::kProviderGoogleFree || provider == "google") {
        return TranslationProviderKind::GoogleFree;
    }
    return TranslationProviderKind::AutoFree;
}

bool TranslationService::isSupportedProfileKind(std::string_view kind) noexcept {
    return kind == TranslationConstants::kProviderIndexTranslate ||
           kind == TranslationConstants::kProviderEdgeFree ||
           kind == TranslationConstants::kProviderGoogleFree ||
           kind == TranslationConstants::kProviderOpenAiCompatible ||
           kind == TranslationConstants::kProviderDeepL ||
           kind == TranslationConstants::kProviderClaude ||
           kind == TranslationConstants::kProviderNiuTrans ||
           kind == TranslationConstants::kProviderBaidu ||
           kind == TranslationConstants::kProviderTencentTmt ||
           kind == TranslationConstants::kProviderVolcTranslate ||
           kind == TranslationConstants::kProviderAzureTranslator;
}

bool TranslationService::isSupportedProviderId(std::string_view provider) noexcept {
    return provider == TranslationConstants::kProviderAutoFree || isSupportedProfileKind(provider);
}

std::string TranslationService::normalizeProfileKind(std::string_view raw) {
    const std::string low = internal::toLowerAscii(internal::trimAscii(raw));
    if (low == "openai") return TranslationConstants::kProviderOpenAiCompatible;
    if (low == "free_auto") return TranslationConstants::kProviderAutoFree;
    if (low == "edge") return TranslationConstants::kProviderEdgeFree;
    if (low == "google") return TranslationConstants::kProviderGoogleFree;
    if (low == "tencent") return TranslationConstants::kProviderTencentTmt;
    if (low == "volc" || low == "volcengine") return TranslationConstants::kProviderVolcTranslate;
    if (low == "azure") return TranslationConstants::kProviderAzureTranslator;
    return low;
}

std::string TranslationService::defaultDisplayNameForKind(std::string_view kind, bool isChineseUi) {
    const std::string norm = normalizeProfileKind(kind);
    if (norm == TranslationConstants::kProviderOpenAiCompatible) {
        return tools3000::core::trUtf8CstrFor(isChineseUi, "OpenAI 兼容接口", "OpenAI-Compatible");
    }
    return formatProviderShortName(norm, isChineseUi);
}

const TranslationProfile* TranslationService::findProfileById(
    const TranslationSettings& settings,
    std::string_view profileId) noexcept {
    if (profileId.empty()) return nullptr;
    for (const auto& p : settings.profiles) {
        if (p.id == profileId) {
            return &p;
        }
    }
    return nullptr;
}

const TranslationProfile* TranslationService::resolveActiveProfile(
    const TranslationSettings& settings) noexcept {
    if (settings.activeProfileId.empty()) return nullptr;
    return findProfileById(settings, settings.activeProfileId);
}

std::vector<TranslationProfile> TranslationService::migrateLegacyToProfiles(
    const TranslationSettings& settings) {
    std::vector<TranslationProfile> out;
    out.reserve(6u);

    // 1. 内置三大免 Key 槽位（始终存在且严禁承载任何私有 API Key）
    TranslationProfile idx{};
    idx.id = TranslationConstants::kProfileIdIndexTranslate;
    idx.kind = TranslationConstants::kProviderIndexTranslate;
    idx.displayName = "Index-Translate";
    idx.baseUrl = TranslationConstants::kIndexTranslateBaseUrl;
    idx.model = (isKeylessPublicOpenAiUrl(settings.openaiBaseUrl) && !internal::trimAscii(settings.openaiModel).empty())
        ? internal::trimAscii(settings.openaiModel)
        : std::string(TranslationConstants::kIndexTranslateDefaultModel);
    idx.enabled = true;
    idx.priority = 0;
    out.push_back(std::move(idx));

    TranslationProfile edge{};
    edge.id = TranslationConstants::kProfileIdEdgeFree;
    edge.kind = TranslationConstants::kProviderEdgeFree;
    edge.displayName = "Edge Translate";
    edge.enabled = true;
    edge.priority = 1;
    out.push_back(std::move(edge));

    TranslationProfile google{};
    google.id = TranslationConstants::kProfileIdGoogleFree;
    google.kind = TranslationConstants::kProviderGoogleFree;
    google.displayName = "Google Translate";
    google.enabled = true;
    google.priority = 2;
    out.push_back(std::move(google));

    // 2. 无损迁移历史 BYOK OpenAI 兼容配置（排除内置 Index-Translate 域名）
    const std::string trimmedOaiUrl = internal::trimAscii(settings.openaiBaseUrl);
    const std::string trimmedOaiKey = internal::trimAscii(settings.openaiApiKey);
    const bool hasCustomOpenAi = (!trimmedOaiUrl.empty() && !isKeylessPublicOpenAiUrl(trimmedOaiUrl)) ||
                                 !trimmedOaiKey.empty();
    if (hasCustomOpenAi) {
        TranslationProfile oai{};
        oai.id = TranslationConstants::kProfileIdOpenAiLegacy;
        oai.kind = TranslationConstants::kProviderOpenAiCompatible;
        oai.displayName = isLoopbackHttpUrl(trimmedOaiUrl) ? "Ollama / Local" : "OpenAI-Compatible";
        oai.baseUrl = trimmedOaiUrl.empty()
            ? std::string(TranslationConstants::kDefaultOpenAiBaseUrl)
            : trimmedOaiUrl;
        oai.model = internal::trimAscii(settings.openaiModel).empty()
            ? std::string(TranslationConstants::kDefaultOpenAiModel)
            : internal::trimAscii(settings.openaiModel);
        // 若 URL 指向免 Key 公网端点，绝不迁移私有 Key
        oai.apiKey = isKeylessPublicOpenAiUrl(oai.baseUrl) ? std::string() : trimmedOaiKey;
        oai.enabled = true;
        oai.priority = 10;
        out.push_back(std::move(oai));
    }

    // 3. 无损迁移历史 DeepL 配置
    if (!internal::trimAscii(settings.deeplApiKey).empty() ||
        !internal::trimAscii(settings.deeplBaseUrl).empty() ||
        settings.provider == TranslationConstants::kProviderDeepL) {
        TranslationProfile deepl{};
        deepl.id = TranslationConstants::kProfileIdDeepLLegacy;
        deepl.kind = TranslationConstants::kProviderDeepL;
        deepl.displayName = "DeepL";
        deepl.baseUrl = internal::trimAscii(settings.deeplBaseUrl);
        deepl.apiKey = internal::trimAscii(settings.deeplApiKey);
        deepl.enabled = true;
        deepl.priority = 11;
        out.push_back(std::move(deepl));
    }

    // 4. 无损迁移历史 Claude 配置
    const std::string trimmedClaudeUrl = internal::trimAscii(settings.claudeBaseUrl);
    if (!internal::trimAscii(settings.claudeApiKey).empty() ||
        (!trimmedClaudeUrl.empty() && trimmedClaudeUrl != TranslationConstants::kDefaultClaudeBaseUrl) ||
        settings.provider == TranslationConstants::kProviderClaude) {
        TranslationProfile claude{};
        claude.id = TranslationConstants::kProfileIdClaudeLegacy;
        claude.kind = TranslationConstants::kProviderClaude;
        claude.displayName = "Claude";
        claude.baseUrl = trimmedClaudeUrl.empty()
            ? std::string(TranslationConstants::kDefaultClaudeBaseUrl)
            : trimmedClaudeUrl;
        claude.model = internal::trimAscii(settings.claudeModel).empty()
            ? std::string(TranslationConstants::kDefaultClaudeModel)
            : internal::trimAscii(settings.claudeModel);
        claude.apiKey = internal::trimAscii(settings.claudeApiKey);
        claude.enabled = true;
        claude.priority = 12;
        out.push_back(std::move(claude));
    }

    return out;
}

TranslationSettings TranslationService::buildIsolatedSettingsForProfile(
    const TranslationSettings& baseSettings,
    const TranslationProfile& profile) {
    const TranslationProfile cleanProf = sanitizeProfileForStorage(profile);
    TranslationSettings isolated = baseSettings;
    // 物理级凭据隔离：先清空一切跨槽位凭据，再仅注入目标槽位自身字段
    isolated.profiles = {cleanProf};
    isolated.activeProfileId = cleanProf.id;
    isolated.openaiBaseUrl.clear();
    isolated.openaiApiKey.clear();
    isolated.openaiModel.clear();
    isolated.deeplBaseUrl.clear();
    isolated.deeplApiKey.clear();
    isolated.claudeBaseUrl.clear();
    isolated.claudeApiKey.clear();
    isolated.claudeModel.clear();

    if (cleanProf.kind == TranslationConstants::kProviderIndexTranslate) {
        isolated.provider = TranslationConstants::kProviderIndexTranslate;
        isolated.openaiBaseUrl = TranslationConstants::kIndexTranslateBaseUrl;
        isolated.openaiModel = cleanProf.model.empty()
            ? std::string(TranslationConstants::kIndexTranslateDefaultModel)
            : cleanProf.model;
    } else if (cleanProf.kind == TranslationConstants::kProviderEdgeFree) {
        isolated.provider = TranslationConstants::kProviderEdgeFree;
        isolated.freePrimary = TranslationConstants::kFreePrimaryEdge;
    } else if (cleanProf.kind == TranslationConstants::kProviderGoogleFree) {
        isolated.provider = TranslationConstants::kProviderGoogleFree;
        isolated.freePrimary = TranslationConstants::kFreePrimaryGoogle;
    } else if (cleanProf.kind == TranslationConstants::kProviderOpenAiCompatible) {
        isolated.provider = TranslationConstants::kProviderOpenAiCompatible;
        isolated.openaiBaseUrl = cleanProf.baseUrl.empty()
            ? std::string(TranslationConstants::kDefaultOpenAiBaseUrl)
            : cleanProf.baseUrl;
        isolated.openaiModel = cleanProf.model.empty()
            ? std::string(TranslationConstants::kDefaultOpenAiModel)
            : cleanProf.model;
        isolated.openaiApiKey = isKeylessPublicOpenAiUrl(isolated.openaiBaseUrl)
            ? std::string()
            : cleanProf.apiKey;
    } else if (cleanProf.kind == TranslationConstants::kProviderDeepL) {
        isolated.provider = TranslationConstants::kProviderDeepL;
        isolated.deeplBaseUrl = cleanProf.baseUrl;
        isolated.deeplApiKey = cleanProf.apiKey;
    } else if (cleanProf.kind == TranslationConstants::kProviderClaude) {
        isolated.provider = TranslationConstants::kProviderClaude;
        isolated.claudeBaseUrl = cleanProf.baseUrl.empty()
            ? std::string(TranslationConstants::kDefaultClaudeBaseUrl)
            : cleanProf.baseUrl;
        isolated.claudeModel = cleanProf.model.empty()
            ? std::string(TranslationConstants::kDefaultClaudeModel)
            : cleanProf.model;
        isolated.claudeApiKey = cleanProf.apiKey;
    } else {
        isolated.provider = cleanProf.kind;
    }
    return isolated;
}

std::string TranslationService::serializeProfilesForUiJson(
    const std::vector<TranslationProfile>& profiles) {
    json arr = json::array();
    for (const auto& raw : profiles) {
        const TranslationProfile p = sanitizeProfileForStorage(raw);
        if (!isValidProfileIdToken(p.id) || p.kind.empty()) continue;
        // 严格脱敏：绝不向前端或导出 JSON 输出明文 apiKey / appId 或 DPAPI 密文
        arr.push_back(json{
            {"id", p.id},
            {"kind", p.kind},
            {"displayName", p.displayName},
            {"baseUrl", p.baseUrl},
            {"model", p.model},
            {"region", p.region},
            {"enabled", p.enabled},
            {"priority", p.priority},
            {"hasApiKey", !p.apiKey.empty()},
            {"apiKeyMasked", maskApiKeyForUi(p.apiKey)},
            {"hasAppId", !p.appId.empty()},
            {"appIdMasked", maskApiKeyForUi(p.appId)}
        });
    }
    return arr.dump(-1, ' ', false, json::error_handler_t::replace);
}

bool TranslationService::mergeProfilesFromUiJson(
    std::string_view profilesJson,
    const std::vector<TranslationProfile>& existing,
    std::vector<TranslationProfile>& outMerged,
    std::string& outError) {
    outMerged.clear();
    outError.clear();
    json doc;
    try {
        doc = json::parse(profilesJson.begin(), profilesJson.end());
    } catch (...) {
        outError = "invalid profiles json";
        return false;
    }
    if (!doc.is_array()) {
        outError = "profiles must be an array";
        return false;
    }
    if (doc.size() > TranslationConstants::kMaxTranslationProfiles) {
        outError = "too many translation profiles";
        return false;
    }

    std::unordered_map<std::string, const TranslationProfile*> prevMap;
    for (const auto& p : existing) {
        prevMap.emplace(p.id, &p);
    }

    outMerged.reserve(doc.size());
    for (size_t i = 0; i < doc.size(); ++i) {
        const auto& item = doc[i];
        if (!item.is_object()) {
            outError = "profile item must be an object";
            outMerged.clear();
            return false;
        }
        const std::string id = internal::trimAscii(item.value("id", std::string{}));
        if (!isValidProfileIdToken(id)) {
            outError = "invalid profile id: " + id;
            outMerged.clear();
            return false;
        }
        for (const auto& seen : outMerged) {
            if (seen.id == id) {
                outError = "duplicate profile id: " + id;
                outMerged.clear();
                return false;
            }
        }
        const std::string normKind = normalizeProfileKind(item.value("kind", std::string{}));
        if (!isSupportedProfileKind(normKind)) {
            outError = "unsupported profile kind: " + normKind;
            outMerged.clear();
            return false;
        }

        const TranslationProfile* prev = nullptr;
        if (auto it = prevMap.find(id); it != prevMap.end()) {
            prev = it->second;
        }

        TranslationProfile next{};
        next.id = id;
        next.kind = normKind;
        next.displayName = item.value("displayName", prev ? prev->displayName : std::string{});
        next.baseUrl = item.value("baseUrl", prev ? prev->baseUrl : std::string{});
        next.model = item.value("model", prev ? prev->model : std::string{});
        next.region = item.value("region", prev ? prev->region : std::string{});
        next.enabled = item.value("enabled", prev ? prev->enabled : true);
        next.priority = item.value("priority", prev ? prev->priority : static_cast<int>(i));

        // 仅当同 id 且同 kind 时允许继承旧密钥，严防切换槽位 kind 后旧 Key 泄漏至新厂商；
        // 同时严防前端误回传纯掩码串（"********" / "••••••••"）或旧 apiKeyMasked 覆写真实密钥
        const bool canInheritSecrets = (prev && prev->kind == normKind);
        if (item.value("clearApiKey", false)) {
            next.apiKey.clear();
        } else if (item.contains("apiKey") && item["apiKey"].is_string()) {
            const std::string submittedKey = internal::trimAscii(sanitizeUtf8Clean(item["apiKey"].get<std::string>()));
            const std::string_view prevKeyView = canInheritSecrets ? std::string_view(prev->apiKey) : std::string_view{};
            if (isUnchangedOrMaskedSecretSubmission(submittedKey, prevKeyView, canInheritSecrets)) {
                if (canInheritSecrets) {
                    next.apiKey = prev->apiKey;
                }
            } else {
                next.apiKey = submittedKey;
            }
        } else if (canInheritSecrets) {
            next.apiKey = prev->apiKey;
        }

        if (item.value("clearAppId", false)) {
            next.appId.clear();
        } else if (item.contains("appId") && item["appId"].is_string()) {
            const std::string submittedAppId = internal::trimAscii(sanitizeUtf8Clean(item["appId"].get<std::string>()));
            const std::string_view prevAppIdView = canInheritSecrets ? std::string_view(prev->appId) : std::string_view{};
            if (isUnchangedOrMaskedSecretSubmission(submittedAppId, prevAppIdView, canInheritSecrets)) {
                if (canInheritSecrets) {
                    next.appId = prev->appId;
                }
            } else {
                next.appId = submittedAppId;
            }
        } else if (canInheritSecrets) {
            next.appId = prev->appId;
        }

        // 若为 5 大区域机翻且填写了自定义 baseUrl，提前实施安全 URL 校验
        if (RegionalTranslateProviders::isRegionalProviderKind(normKind) && !internal::trimAscii(next.baseUrl).empty()) {
            std::string validated;
            if (!RegionalTranslateProviders::validateSafeEndpointUrl(next.baseUrl, /*allowLoopbackHttp=*/true, validated)) {
                outError = "invalid endpoint url for profile: " + id;
                outMerged.clear();
                return false;
            }
            next.baseUrl = std::move(validated);
        }

        outMerged.push_back(sanitizeProfileForStorage(next));
    }
    return true;
}

// ─────────────────────────────────────────────────────────────────────────────
// Windows DPAPI 密钥持久化加密/解密与前端遮罩辅助
// ─────────────────────────────────────────────────────────────────────────────

std::string TranslationService::protectSecretForStorage(std::string_view plainSecret) {
    if (plainSecret.empty()) return {};
    if (plainSecret.rfind(kDpapiPrefix, 0) == 0) {
        return std::string(plainSecret);
    }

    DATA_BLOB inBlob{};
    inBlob.pbData = reinterpret_cast<BYTE*>(const_cast<char*>(plainSecret.data()));
    inBlob.cbData = static_cast<DWORD>(plainSecret.size());
    DATA_BLOB outBlob{};
    if (!CryptProtectData(
            &inBlob,
            L"Tools3000.TranslateKey",
            nullptr,
            nullptr,
            nullptr,
            CRYPTPROTECT_UI_FORBIDDEN,
            &outBlob)) {
        return std::string(plainSecret);
    }
    std::string encoded = std::string(kDpapiPrefix) + base64Encode(outBlob.pbData, outBlob.cbData);
    LocalFree(outBlob.pbData);
    return encoded;
}

std::string TranslationService::unprotectSecretFromStorage(std::string_view storedSecret) {
    if (storedSecret.empty()) return {};
    if (storedSecret.rfind(kDpapiPrefix, 0) != 0) {
        return sanitizeUtf8Clean(storedSecret);
    }
    std::vector<uint8_t> cipherBytes;
    if (!base64Decode(storedSecret.substr(std::strlen(kDpapiPrefix)), cipherBytes) || cipherBytes.empty()) {
        return {};
    }
    DATA_BLOB inBlob{};
    inBlob.pbData = cipherBytes.data();
    inBlob.cbData = static_cast<DWORD>(cipherBytes.size());
    DATA_BLOB outBlob{};
    if (!CryptUnprotectData(
            &inBlob,
            nullptr,
            nullptr,
            nullptr,
            nullptr,
            CRYPTPROTECT_UI_FORBIDDEN,
            &outBlob)) {
        return {};
    }
    std::string plain(reinterpret_cast<const char*>(outBlob.pbData), outBlob.cbData);
    SecureZeroMemory(outBlob.pbData, outBlob.cbData);
    LocalFree(outBlob.pbData);
    return sanitizeUtf8Clean(plain);
}

std::string TranslationService::maskApiKeyForUi(std::string_view plainSecret) {
    const std::string trimmed = internal::trimAscii(plainSecret);
    if (trimmed.empty()) return {};

    // 先清洗非法 UTF-8 字节与 C0/DEL 控制字符，并记录完整 UTF-8 码点边界，
    // 数学上保证严禁在多字节字符内部截断导致 json.exception.type_error.316
    std::string clean;
    clean.reserve(trimmed.size());
    std::vector<Utf8CpSpan> spans;
    spans.reserve(trimmed.size());

    size_t i = 0;
    while (i < trimmed.size()) {
        uint32_t cp = 0;
        const size_t seqLen = decodeValidUtf8Codepoint(trimmed, i, cp);
        if (seqLen > 0) {
            if (cp >= 0x20u && cp != 0x7Fu) {
                const size_t outOff = clean.size();
                clean.append(trimmed.data() + i, seqLen);
                spans.push_back(Utf8CpSpan{outOff, seqLen, cp});
            }
            i += seqLen;
        } else {
            const size_t outOff = clean.size();
            clean.append("\xEF\xBF\xBD", 3);
            spans.push_back(Utf8CpSpan{outOff, 3u, 0xFFFDu});
            ++i;
        }
    }

    if (spans.size() <= 8u) {
        return "********";
    }

    const size_t headEnd = spans[3].offset + spans[3].len;
    const size_t tailStart = spans[spans.size() - 4].offset;
    return clean.substr(0, headEnd) + "****" + clean.substr(tailStart);
}

} // namespace tools3000::core::translate

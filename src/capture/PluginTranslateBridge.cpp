// ─────────────────────────────────────────────────────────────────────────────
// PluginTranslateBridge.cpp — 截图插件翻译 IPC 配置桥接与连通性测试实现
// ─────────────────────────────────────────────────────────────────────────────

#include "capture/PluginTranslateBridge.h"
#include "capture/core/OcrPresentationPolicy.h"

#include "core/config/ConfigManager.h"
#include "core/i18n/UiI18n.h"
#include "core/translate/TranslationService.h"

#include <algorithm>
#include <cctype>
#include <string>
#include <string_view>
#include <utility>
#include <vector>

namespace tools3000::capture::translate_bridge {

namespace {

std::string trimAsciiLocal(std::string_view sv) {
    size_t start = 0;
    while (start < sv.size() && std::isspace(static_cast<unsigned char>(sv[start]))) ++start;
    size_t end = sv.size();
    while (end > start && std::isspace(static_cast<unsigned char>(sv[end - 1]))) --end;
    return std::string(sv.substr(start, end - start));
}

std::string normalizeUrlForCompare(std::string_view raw) {
    std::string s = trimAsciiLocal(raw);
    std::transform(s.begin(), s.end(), s.begin(), [](unsigned char c) {
        return static_cast<char>(std::tolower(c));
    });
    while (!s.empty() && s.back() == '/') {
        s.pop_back();
    }
    return s;
}

tools3000::core::translate::TranslationProfile* findMutableProfileById(
    std::vector<tools3000::core::translate::TranslationProfile>& profiles,
    std::string_view profileId) noexcept {
    if (profileId.empty()) return nullptr;
    for (auto& p : profiles) {
        if (p.id == profileId) {
            return &p;
        }
    }
    return nullptr;
}

tools3000::core::translate::TranslationProfile* findMutableBestProfileByKind(
    std::vector<tools3000::core::translate::TranslationProfile>& profiles,
    std::string_view kind,
    std::string_view preferredId = {}) noexcept {
    using tools3000::core::translate::TranslationProfile;
    if (!preferredId.empty()) {
        if (TranslationProfile* exact = findMutableProfileById(profiles, preferredId)) {
            if (exact->kind == kind) {
                return exact;
            }
        }
    }
    if (TranslationProfile* byKindId = findMutableProfileById(profiles, kind)) {
        if (byKindId->kind == kind) {
            return byKindId;
        }
    }
    TranslationProfile* bestEnabled = nullptr;
    TranslationProfile* bestAny = nullptr;
    for (auto& p : profiles) {
        if (p.kind != kind) continue;
        if (!bestAny || p.priority < bestAny->priority) {
            bestAny = &p;
        }
        if (p.enabled && (!bestEnabled || p.priority < bestEnabled->priority)) {
            bestEnabled = &p;
        }
    }
    return bestEnabled ? bestEnabled : bestAny;
}

std::string langToUi(const std::string& rawLang, const std::string& fallbackUiLang) {
    std::string canonical = tools3000::core::translate::TranslationService::canonicalizeLanguageCode(rawLang);
    if (canonical.empty() || canonical == "auto") {
        canonical = tools3000::core::translate::TranslationService::canonicalizeLanguageCode(fallbackUiLang);
    }
    if (canonical == "zh-CN" || canonical == "auto" || canonical.empty()) return "zh-Hans";
    if (canonical == "zh-TW") return "zh-Hant";
    if (canonical == "pt-BR") return "pt";
    return canonical;
}

} // namespace

std::string providerToUi(const std::string& p) {
    using namespace tools3000::core::translate;
    if (p == TranslationConstants::kProviderOpenAiCompatible) return "openai";
    if (p == TranslationConstants::kProviderDeepL) return "deepl";
    if (p == TranslationConstants::kProviderClaude) return "claude";
    if (p == TranslationConstants::kProviderIndexTranslate) return "index_translate";
    if (p == TranslationConstants::kProviderEdgeFree) return "edge_free";
    if (p == TranslationConstants::kProviderGoogleFree) return "google_free";
    if (p == TranslationConstants::kProviderNiuTrans) return "niutrans";
    if (p == TranslationConstants::kProviderBaidu) return "baidu";
    if (p == TranslationConstants::kProviderTencentTmt) return "tencent_tmt";
    if (p == TranslationConstants::kProviderVolcTranslate) return "volc_translate";
    if (p == TranslationConstants::kProviderAzureTranslator) return "azure_translator";
    return "free_auto";
}

nlohmann::json serializeTranslateSettings(
    const tools3000::core::translate::TranslationSettings& s) {
    using namespace tools3000::core::translate;
    const std::string uiLang = tools3000::core::UiI18n::getEffectiveLanguageTag();
    const std::string targetUi = langToUi(s.targetLang, uiLang);
    const std::string secondaryUi = langToUi(s.secondaryTargetLang, targetUi == "en" ? "zh-CN" : "en");
    const int timeoutSec = std::clamp(
        (s.timeoutMs + 500) / 1000,
        TranslationConstants::kMinTimeoutMs / 1000,
        TranslationConstants::kMaxTimeoutMs / 1000);
    return {
        {"provider", providerToUi(s.provider)},
        {"targetLang", targetUi},
        {"secondaryTargetLang", secondaryUi},
        {"freePrimary", s.freePrimary == TranslationConstants::kFreePrimaryGoogle ? "google" : "edge"},
        {"openaiBaseUrl", s.openaiBaseUrl},
        {"openaiModel", s.openaiModel},
        {"hasOpenaiApiKey", !s.openaiApiKey.empty()},
        {"openaiApiKeyMasked", TranslationService::maskApiKeyForUi(s.openaiApiKey)},
        {"deeplEndpoint", s.deeplBaseUrl},
        {"hasDeeplApiKey", !s.deeplApiKey.empty()},
        {"deeplApiKeyMasked", TranslationService::maskApiKeyForUi(s.deeplApiKey)},
        {"claudeBaseUrl", s.claudeBaseUrl},
        {"claudeModel", s.claudeModel},
        {"hasClaudeKey", !s.claudeApiKey.empty()},
        {"hasClaudeApiKey", !s.claudeApiKey.empty()},
        {"claudeApiKeyMasked", TranslationService::maskApiKeyForUi(s.claudeApiKey)},
        {"promptPreset", s.promptPreset},
        {"customSystemPrompt", s.customSystemPrompt},
        {"glossaryText", s.glossaryText},
        {"compareEngines", s.compareEngines},
        {"selectionIconEnabled", s.selectionIconEnabled},
        {"selectionIconBlacklist", s.selectionIconBlacklist},
        {"tripleSpaceTranslateEnabled", s.tripleSpaceTranslateEnabled},
        {"vlmOcrEnabled", s.vlmOcrEnabled},
        {"vlmOcrModel", s.vlmOcrModel},
        {"timeoutSec", timeoutSec},
        {"capturePresentation", translateCapturePresentationToString(
            loadTranslateCapturePresentation(tools3000::core::ConfigManager::instance()))},
        {"zhConvertProfile", tools3000::core::ConfigManager::instance().get<std::string>(
            "/translate/zhConvertProfile", "standard")},
        {"activeProfileId", s.activeProfileId},
        {"profiles", nlohmann::json::parse(TranslationService::serializeProfilesForUiJson(s.profiles))}
    };
}

bool applyTranslateParams(
    tools3000::core::translate::TranslationSettings& dst,
    const nlohmann::json& params,
    std::string& outError) {
    using namespace tools3000::core::translate;
    if (!params.is_object()) {
        outError = "invalid translate settings payload";
        return false;
    }
    if (params.contains("profiles")) {
        const auto& value = params["profiles"];
        if (!value.is_array()) { outError = "profiles must be an array"; return false; }
        std::vector<TranslationProfile> merged;
        if (!TranslationService::mergeProfilesFromUiJson(value.dump(), dst.profiles, merged, outError)) {
            return false;
        }
        dst.profiles = std::move(merged);
    }

    bool hasExplicitActiveProfileId = false;
    bool hasExplicitProvider = false;
    bool hasExplicitFreePrimary = false;
    bool hasExplicitOpenAiBaseUrl = false;
    bool hasExplicitOpenAiModel = false;
    bool hasExplicitOpenAiKey = false;
    bool clearOpenAiKey = false;
    bool hasExplicitDeepLEndpoint = false;
    bool hasExplicitDeepLKey = false;
    bool clearDeepLKey = false;
    bool hasExplicitClaudeBaseUrl = false;
    bool hasExplicitClaudeModel = false;
    bool hasExplicitClaudeKey = false;
    bool clearClaudeKey = false;

    for (const auto& [key, value] : params.items()) {
        if (key == "profiles") {
            continue;
        } else if (key == "activeProfileId") {
            if (!value.is_string()) { outError = "invalid activeProfileId"; return false; }
            dst.activeProfileId = trimAsciiLocal(value.get<std::string>());
            hasExplicitActiveProfileId = true;
        } else if (key == "provider") {
            if (!value.is_string()) { outError = "invalid provider"; return false; }
            const std::string v = value.get<std::string>();
            if (v == "free_auto" || v == TranslationConstants::kProviderAutoFree) {
                dst.provider = TranslationConstants::kProviderAutoFree;
            } else if (v == "openai" || v == TranslationConstants::kProviderOpenAiCompatible) {
                dst.provider = TranslationConstants::kProviderOpenAiCompatible;
            } else {
                const std::string norm = TranslationService::normalizeProfileKind(v);
                if (!TranslationService::isSupportedProviderId(norm)) {
                    outError = "unsupported translation provider: " + v;
                    return false;
                }
                dst.provider = norm;
            }
            hasExplicitProvider = true;
        } else if (key == "targetLang") {
            if (!value.is_string() || value.get<std::string>().empty()) {
                outError = "invalid targetLang";
                return false;
            }
            dst.targetLang = TranslationService::canonicalizeLanguageCode(value.get<std::string>());
        } else if (key == "secondaryTargetLang") {
            if (!value.is_string() || value.get<std::string>().empty()) {
                outError = "invalid secondaryTargetLang";
                return false;
            }
            dst.secondaryTargetLang = TranslationService::canonicalizeLanguageCode(value.get<std::string>());
        } else if (key == "freePrimary") {
            if (!value.is_string()) { outError = "invalid freePrimary"; return false; }
            const std::string v = value.get<std::string>();
            if (v != TranslationConstants::kFreePrimaryEdge && v != TranslationConstants::kFreePrimaryGoogle) {
                outError = "unsupported freePrimary channel: " + v;
                return false;
            }
            dst.freePrimary = v;
            hasExplicitFreePrimary = true;
        } else if (key == "openaiBaseUrl") {
            if (!value.is_string()) { outError = "invalid openaiBaseUrl"; return false; }
            dst.openaiBaseUrl = trimAsciiLocal(value.get<std::string>());
            hasExplicitOpenAiBaseUrl = true;
        } else if (key == "openaiModel") {
            if (!value.is_string()) { outError = "invalid openaiModel"; return false; }
            dst.openaiModel = trimAsciiLocal(value.get<std::string>());
            hasExplicitOpenAiModel = true;
        } else if (key == "openaiApiKey") {
            if (!value.is_string()) { outError = "invalid openaiApiKey"; return false; }
            const std::string k = trimAsciiLocal(value.get<std::string>());
            if (!k.empty()) {
                dst.openaiApiKey = k;
                hasExplicitOpenAiKey = true;
            }
        } else if (key == "clearOpenaiApiKey") {
            if (!value.is_boolean()) { outError = "invalid clearOpenaiApiKey"; return false; }
            if (value.get<bool>()) {
                dst.openaiApiKey.clear();
                clearOpenAiKey = true;
            }
        } else if (key == "deeplEndpoint") {
            if (!value.is_string()) { outError = "invalid deeplEndpoint"; return false; }
            dst.deeplBaseUrl = trimAsciiLocal(value.get<std::string>());
            hasExplicitDeepLEndpoint = true;
        } else if (key == "deeplApiKey") {
            if (!value.is_string()) { outError = "invalid deeplApiKey"; return false; }
            const std::string k = trimAsciiLocal(value.get<std::string>());
            if (!k.empty()) {
                dst.deeplApiKey = k;
                hasExplicitDeepLKey = true;
            }
        } else if (key == "clearDeeplApiKey") {
            if (!value.is_boolean()) { outError = "invalid clearDeeplApiKey"; return false; }
            if (value.get<bool>()) {
                dst.deeplApiKey.clear();
                clearDeepLKey = true;
            }
        } else if (key == "claudeBaseUrl") {
            if (!value.is_string()) { outError = "invalid claudeBaseUrl"; return false; }
            dst.claudeBaseUrl = trimAsciiLocal(value.get<std::string>());
            hasExplicitClaudeBaseUrl = true;
        } else if (key == "claudeModel") {
            if (!value.is_string()) { outError = "invalid claudeModel"; return false; }
            dst.claudeModel = trimAsciiLocal(value.get<std::string>());
            hasExplicitClaudeModel = true;
        } else if (key == "claudeApiKey") {
            if (!value.is_string()) { outError = "invalid claudeApiKey"; return false; }
            const std::string k = trimAsciiLocal(value.get<std::string>());
            if (!k.empty()) {
                dst.claudeApiKey = k;
                hasExplicitClaudeKey = true;
            }
        } else if (key == "clearClaudeApiKey") {
            if (!value.is_boolean()) { outError = "invalid clearClaudeApiKey"; return false; }
            if (value.get<bool>()) {
                dst.claudeApiKey.clear();
                clearClaudeKey = true;
            }
        } else if (key == "promptPreset") {
            if (!value.is_string()) { outError = "invalid promptPreset"; return false; }
            const std::string p = value.get<std::string>();
            if (p != "accurate" && p != "academic" && p != "natural" &&
                p != "code" && p != "polish" && p != "custom") {
                outError = "unsupported promptPreset: " + p;
                return false;
            }
            dst.promptPreset = p;
        } else if (key == "customSystemPrompt") {
            if (!value.is_string() || value.get_ref<const std::string&>().size() > 8192) {
                outError = "invalid customSystemPrompt";
                return false;
            }
            dst.customSystemPrompt = value.get<std::string>();
        } else if (key == "glossaryText") {
            if (!value.is_string() || value.get_ref<const std::string&>().size() > 32768) {
                outError = "invalid glossaryText";
                return false;
            }
            dst.glossaryText = value.get<std::string>();
        } else if (key == "compareEngines") {
            if (!value.is_array()) { outError = "compareEngines must be an array"; return false; }
            std::vector<std::string> nextEngines;
            for (const auto& item : value) {
                if (!item.is_string()) continue;
                const std::string eid = item.get<std::string>();
                if (TranslationService::findProfileById(dst, eid) != nullptr ||
                    TranslationService::isSupportedProfileKind(eid)) {
                    if (std::find(nextEngines.begin(), nextEngines.end(), eid) == nextEngines.end() &&
                        nextEngines.size() < TranslationConstants::kMaxCompareEngines) {
                        nextEngines.push_back(eid);
                    }
                }
            }
            if (!nextEngines.empty()) {
                dst.compareEngines = std::move(nextEngines);
            }
        } else if (key == "selectionIconEnabled") {
            if (!value.is_boolean()) { outError = "invalid selectionIconEnabled"; return false; }
            dst.selectionIconEnabled = value.get<bool>();
        } else if (key == "selectionIconBlacklist") {
            if (!value.is_string() || value.get_ref<const std::string&>().size() > 4096) {
                outError = "invalid selectionIconBlacklist";
                return false;
            }
            dst.selectionIconBlacklist = value.get<std::string>();
        } else if (key == "tripleSpaceTranslateEnabled") {
            if (!value.is_boolean()) { outError = "invalid tripleSpaceTranslateEnabled"; return false; }
            dst.tripleSpaceTranslateEnabled = value.get<bool>();
        } else if (key == "vlmOcrEnabled") {
            if (!value.is_boolean()) { outError = "invalid vlmOcrEnabled"; return false; }
            dst.vlmOcrEnabled = value.get<bool>();
        } else if (key == "vlmOcrModel") {
            if (!value.is_string() || value.get_ref<const std::string&>().size() > 256) {
                outError = "invalid vlmOcrModel";
                return false;
            }
            dst.vlmOcrModel = value.get<std::string>();
        } else if (key == "timeoutSec") {
            if (!value.is_number_integer()) { outError = "invalid timeoutSec"; return false; }
            dst.timeoutMs = std::clamp(value.get<int>(), 3, 60) * 1000;
        } else if (key == "capturePresentation") {
            if (!value.is_string() || !isValidTranslatePresentationString(value.get<std::string>())) {
                outError = "invalid translate capturePresentation";
                return false;
            }
        } else if (key == "zhConvertProfile") {
            if (!value.is_string()) { outError = "invalid zhConvertProfile"; return false; }
            const std::string p = value.get<std::string>();
            if (p != "standard" && p != "tw" && p != "tw_phrases" && p != "hk") {
                outError = "unsupported zhConvertProfile: " + p;
                return false;
            }
        } else {
            outError = "unsupported translate setting: " + key;
            return false;
        }
    }

    // ── SSOT 通道对齐守卫（根治 Issue #447：旧 activeProfileId 在 saveSettings 中反杀顶层通道切换）──
    const bool hasOpenAiSwitch =
        hasExplicitOpenAiBaseUrl || hasExplicitOpenAiModel || hasExplicitOpenAiKey || clearOpenAiKey;
    const bool hasDeepLSwitch =
        hasExplicitDeepLEndpoint || hasExplicitDeepLKey || clearDeepLKey;
    const bool hasClaudeSwitch =
        hasExplicitClaudeBaseUrl || hasExplicitClaudeModel || hasExplicitClaudeKey || clearClaudeKey;
    const bool hasLegacyChannelSwitch =
        hasExplicitProvider || hasExplicitFreePrimary || hasOpenAiSwitch || hasDeepLSwitch || hasClaudeSwitch;

    if (hasExplicitActiveProfileId) {
        // 若外部显式传了内置槽位 kind 别名（如 "index_translate"），且精确 ID 不存在，则平滑映射到内置槽位 ID
        if (!dst.activeProfileId.empty() &&
            !findMutableProfileById(dst.profiles, dst.activeProfileId)) {
            const std::string normAlias = TranslationService::normalizeProfileKind(dst.activeProfileId);
            if (normAlias == TranslationConstants::kProviderIndexTranslate) {
                if (auto* p = findMutableBestProfileByKind(
                        dst.profiles, TranslationConstants::kProviderIndexTranslate,
                        TranslationConstants::kProfileIdIndexTranslate)) {
                    dst.activeProfileId = p->id;
                }
            } else if (normAlias == TranslationConstants::kProviderEdgeFree) {
                if (auto* p = findMutableBestProfileByKind(
                        dst.profiles, TranslationConstants::kProviderEdgeFree,
                        TranslationConstants::kProfileIdEdgeFree)) {
                    dst.activeProfileId = p->id;
                }
            } else if (normAlias == TranslationConstants::kProviderGoogleFree) {
                if (auto* p = findMutableBestProfileByKind(
                        dst.profiles, TranslationConstants::kProviderGoogleFree,
                        TranslationConstants::kProfileIdGoogleFree)) {
                    dst.activeProfileId = p->id;
                }
            }
        }
        // 若调用方显式指定 activeProfileId 且未传 profiles，同时附带了同类型模型更新（如切 Index-Translate 档位），同步落入该槽位
        if (!params.contains("profiles") && hasExplicitOpenAiModel && !dst.openaiModel.empty()) {
            if (auto* p = findMutableProfileById(dst.profiles, dst.activeProfileId)) {
                if (p->kind == TranslationConstants::kProviderIndexTranslate ||
                    p->kind == TranslationConstants::kProviderOpenAiCompatible) {
                    p->model = dst.openaiModel;
                }
            }
        }
    } else if (hasLegacyChannelSwitch) {
        // 若调用方仅提交了通道参数而未显式指定 provider，按参数归属推断目标 provider
        if (!hasExplicitProvider) {
            if (hasClaudeSwitch) {
                dst.provider = TranslationConstants::kProviderClaude;
            } else if (hasDeepLSwitch) {
                dst.provider = TranslationConstants::kProviderDeepL;
            } else if (hasOpenAiSwitch) {
                dst.provider = TranslationConstants::kProviderOpenAiCompatible;
            } else if (hasExplicitFreePrimary) {
                dst.provider = TranslationConstants::kProviderAutoFree;
            }
        }

        if (dst.provider == TranslationConstants::kProviderAutoFree) {
            // 免费聚合双源兜底模式：清空 activeProfileId，尊重 freePrimary 与三重容灾语义
            dst.activeProfileId.clear();
        } else if (dst.provider == TranslationConstants::kProviderIndexTranslate ||
                   (dst.provider == TranslationConstants::kProviderOpenAiCompatible &&
                    TranslationService::isKeylessPublicOpenAiUrl(dst.openaiBaseUrl))) {
            dst.openaiBaseUrl = TranslationConstants::kIndexTranslateBaseUrl;
            dst.openaiApiKey.clear();
            if (auto* idxProf = findMutableBestProfileByKind(
                    dst.profiles,
                    TranslationConstants::kProviderIndexTranslate,
                    TranslationConstants::kProfileIdIndexTranslate)) {
                idxProf->baseUrl = TranslationConstants::kIndexTranslateBaseUrl;
                idxProf->apiKey.clear();
                if (hasExplicitOpenAiModel && !dst.openaiModel.empty()) {
                    idxProf->model = dst.openaiModel;
                } else if (idxProf->model.empty()) {
                    idxProf->model = dst.openaiModel.empty()
                        ? std::string(TranslationConstants::kIndexTranslateDefaultModel)
                        : dst.openaiModel;
                }
                dst.activeProfileId = idxProf->id;
            } else {
                dst.activeProfileId.clear();
            }
        } else if (dst.provider == TranslationConstants::kProviderEdgeFree) {
            if (auto* edgeProf = findMutableBestProfileByKind(
                    dst.profiles,
                    TranslationConstants::kProviderEdgeFree,
                    TranslationConstants::kProfileIdEdgeFree)) {
                dst.activeProfileId = edgeProf->id;
            } else {
                dst.activeProfileId.clear();
            }
        } else if (dst.provider == TranslationConstants::kProviderGoogleFree) {
            if (auto* googleProf = findMutableBestProfileByKind(
                    dst.profiles,
                    TranslationConstants::kProviderGoogleFree,
                    TranslationConstants::kProfileIdGoogleFree)) {
                dst.activeProfileId = googleProf->id;
            } else {
                dst.activeProfileId.clear();
            }
        } else if (dst.provider == TranslationConstants::kProviderOpenAiCompatible) {
            // 严防跨槽位密钥串台：仅更新当前同源槽位、同 URL 槽位或 legacy 槽位，绝不覆盖无关自定义命名槽位
            TranslationProfile* targetProf = nullptr;
            const std::string normTargetUrl = normalizeUrlForCompare(dst.openaiBaseUrl);
            if (auto* curProf = findMutableProfileById(dst.profiles, dst.activeProfileId);
                curProf && curProf->kind == TranslationConstants::kProviderOpenAiCompatible) {
                if (!hasExplicitOpenAiBaseUrl ||
                    normalizeUrlForCompare(curProf->baseUrl) == normTargetUrl) {
                    targetProf = curProf;
                }
            }
            if (!targetProf && !normTargetUrl.empty()) {
                for (auto& p : dst.profiles) {
                    if (p.kind == TranslationConstants::kProviderOpenAiCompatible &&
                        normalizeUrlForCompare(p.baseUrl) == normTargetUrl) {
                        targetProf = &p;
                        break;
                    }
                }
            }
            if (!targetProf) {
                if (auto* legacyProf = findMutableProfileById(
                        dst.profiles, TranslationConstants::kProfileIdOpenAiLegacy);
                    legacyProf && legacyProf->kind == TranslationConstants::kProviderOpenAiCompatible) {
                    targetProf = legacyProf;
                }
            }
            if (!targetProf && !hasOpenAiSwitch) {
                targetProf = findMutableBestProfileByKind(
                    dst.profiles, TranslationConstants::kProviderOpenAiCompatible);
            }

            if (targetProf) {
                if (hasExplicitOpenAiBaseUrl) targetProf->baseUrl = dst.openaiBaseUrl;
                if (hasExplicitOpenAiModel) targetProf->model = dst.openaiModel;
                if (clearOpenAiKey) {
                    targetProf->apiKey.clear();
                } else if (hasExplicitOpenAiKey) {
                    targetProf->apiKey = dst.openaiApiKey;
                }
                dst.activeProfileId = targetProf->id;
            } else {
                // 未找到匹配槽位时清空 activeProfileId，让顶层 provider 与参数权威生效
                dst.activeProfileId.clear();
            }
        } else if (dst.provider == TranslationConstants::kProviderDeepL) {
            TranslationProfile* targetProf = nullptr;
            if (auto* curProf = findMutableProfileById(dst.profiles, dst.activeProfileId);
                curProf && curProf->kind == TranslationConstants::kProviderDeepL) {
                targetProf = curProf;
            }
            if (!targetProf) {
                targetProf = findMutableBestProfileByKind(
                    dst.profiles,
                    TranslationConstants::kProviderDeepL,
                    TranslationConstants::kProfileIdDeepLLegacy);
            }
            if (targetProf) {
                if (hasExplicitDeepLEndpoint) targetProf->baseUrl = dst.deeplBaseUrl;
                if (clearDeepLKey) {
                    targetProf->apiKey.clear();
                } else if (hasExplicitDeepLKey) {
                    targetProf->apiKey = dst.deeplApiKey;
                }
                dst.activeProfileId = targetProf->id;
            } else {
                dst.activeProfileId.clear();
            }
        } else if (dst.provider == TranslationConstants::kProviderClaude) {
            TranslationProfile* targetProf = nullptr;
            if (auto* curProf = findMutableProfileById(dst.profiles, dst.activeProfileId);
                curProf && curProf->kind == TranslationConstants::kProviderClaude) {
                targetProf = curProf;
            }
            if (!targetProf) {
                targetProf = findMutableBestProfileByKind(
                    dst.profiles,
                    TranslationConstants::kProviderClaude,
                    TranslationConstants::kProfileIdClaudeLegacy);
            }
            if (targetProf) {
                if (hasExplicitClaudeBaseUrl) targetProf->baseUrl = dst.claudeBaseUrl;
                if (hasExplicitClaudeModel) targetProf->model = dst.claudeModel;
                if (clearClaudeKey) {
                    targetProf->apiKey.clear();
                } else if (hasExplicitClaudeKey) {
                    targetProf->apiKey = dst.claudeApiKey;
                }
                dst.activeProfileId = targetProf->id;
            } else {
                dst.activeProfileId.clear();
            }
        } else {
            // 5 大区域/官方机翻（niutrans / baidu / tencent_tmt / volc_translate / azure_translator）
            TranslationProfile* targetProf = nullptr;
            if (auto* curProf = findMutableProfileById(dst.profiles, dst.activeProfileId);
                curProf && curProf->kind == dst.provider) {
                targetProf = curProf;
            }
            if (!targetProf) {
                targetProf = findMutableBestProfileByKind(dst.profiles, dst.provider);
            }
            if (targetProf) {
                dst.activeProfileId = targetProf->id;
            } else {
                dst.activeProfileId.clear();
            }
        }
    }
    return true;
}

nlohmann::json handleTestConnection(const nlohmann::json& params) {
    using namespace tools3000::core::translate;
    auto candidate = TranslationService::instance().loadSettings();
    if (params.is_object() && !params.empty()) {
        nlohmann::json basePatch = params;
        std::string targetProfileId;
        nlohmann::json draftProfile;
        if (basePatch.contains("profileId")) {
            if (!basePatch["profileId"].is_string()) {
                return {{"success", false}, {"errorCode", "invalid_params"}, {"errorMessage", "invalid profileId"}};
            }
            targetProfileId = basePatch["profileId"].get<std::string>();
            basePatch.erase("profileId");
        }
        if (basePatch.contains("profile")) {
            if (!basePatch["profile"].is_object()) {
                return {{"success", false}, {"errorCode", "invalid_params"}, {"errorMessage", "invalid profile"}};
            }
            draftProfile = basePatch["profile"];
            basePatch.erase("profile");
        }
        if (!basePatch.empty()) {
            std::string err;
            if (!applyTranslateParams(candidate, basePatch, err)) {
                return {{"success", false}, {"errorCode", "invalid_params"}, {"errorMessage", err}};
            }
        }
        if (draftProfile.is_object()) {
            nlohmann::json mergeList = nlohmann::json::array();
            for (const auto& p : candidate.profiles) {
                mergeList.push_back({
                    {"id", p.id}, {"kind", p.kind}, {"displayName", p.displayName},
                    {"baseUrl", p.baseUrl}, {"model", p.model}, {"region", p.region},
                    {"enabled", p.enabled}, {"priority", p.priority}
                });
            }
            const std::string draftId = draftProfile.value("id", std::string{});
            if (!draftId.empty()) {
                bool replaced = false;
                for (auto& existing : mergeList) {
                    if (existing.value("id", std::string{}) == draftId) {
                        existing = draftProfile;
                        replaced = true;
                        break;
                    }
                }
                if (!replaced) mergeList.push_back(draftProfile);
                targetProfileId = draftId;
            }
            std::vector<TranslationProfile> merged;
            std::string mergeErr;
            if (!TranslationService::mergeProfilesFromUiJson(mergeList.dump(), candidate.profiles, merged, mergeErr)) {
                return {{"success", false}, {"errorCode", "invalid_params"}, {"errorMessage", mergeErr}};
            }
            candidate.profiles = std::move(merged);
        }
        if (!targetProfileId.empty()) {
            candidate.activeProfileId = targetProfileId;
        }
    }
    TranslationBatchRequest req;
    req.texts = {"Hello, Tools3000!"};
    req.uiLanguageCode = tools3000::core::UiI18n::getEffectiveLanguageTag();
    req.bypassCache = true;
    const auto res = TranslationService::instance().translateBatchWithSettings(req, candidate);
    const std::string sampleOutput = res.translations.empty() ? "" : res.translations[0];
    return {
        {"success", res.success},
        {"providerUsed", res.providerUsed},
        {"resolvedTargetLang", res.effectiveTargetLang},
        {"elapsedMs", res.elapsedMs},
        {"sampleOutput", sampleOutput},
        {"errorCode", res.errorCode},
        {"errorMessage", res.errorDetail}
    };
}

} // namespace tools3000::capture::translate_bridge

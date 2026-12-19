// ─────────────────────────────────────────────────────────────────────────────
// PluginTranslateBridge.cpp — 截图插件翻译 IPC 配置桥接与连通性测试实现
// ─────────────────────────────────────────────────────────────────────────────

#include "capture/PluginTranslateBridge.h"
#include "capture/OcrPresentationPolicy.h"

#include "core/config/ConfigManager.h"
#include "core/i18n/UiI18n.h"
#include "core/translate/TranslationService.h"

#include <algorithm>
#include <string>
#include <utility>
#include <vector>

namespace tools3000::capture::translate_bridge {

namespace {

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
    for (const auto& [key, value] : params.items()) {
        if (key == "profiles") {
            continue;
        } else if (key == "activeProfileId") {
            if (!value.is_string()) { outError = "invalid activeProfileId"; return false; }
            dst.activeProfileId = value.get<std::string>();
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
        } else if (key == "openaiBaseUrl") {
            if (!value.is_string()) { outError = "invalid openaiBaseUrl"; return false; }
            dst.openaiBaseUrl = value.get<std::string>();
        } else if (key == "openaiModel") {
            if (!value.is_string()) { outError = "invalid openaiModel"; return false; }
            dst.openaiModel = value.get<std::string>();
        } else if (key == "openaiApiKey") {
            if (!value.is_string()) { outError = "invalid openaiApiKey"; return false; }
            const std::string k = value.get<std::string>();
            if (!k.empty()) dst.openaiApiKey = k;
        } else if (key == "clearOpenaiApiKey") {
            if (!value.is_boolean()) { outError = "invalid clearOpenaiApiKey"; return false; }
            if (value.get<bool>()) dst.openaiApiKey.clear();
        } else if (key == "deeplEndpoint") {
            if (!value.is_string()) { outError = "invalid deeplEndpoint"; return false; }
            dst.deeplBaseUrl = value.get<std::string>();
        } else if (key == "deeplApiKey") {
            if (!value.is_string()) { outError = "invalid deeplApiKey"; return false; }
            const std::string k = value.get<std::string>();
            if (!k.empty()) dst.deeplApiKey = k;
        } else if (key == "clearDeeplApiKey") {
            if (!value.is_boolean()) { outError = "invalid clearDeeplApiKey"; return false; }
            if (value.get<bool>()) dst.deeplApiKey.clear();
        } else if (key == "claudeBaseUrl") {
            if (!value.is_string()) { outError = "invalid claudeBaseUrl"; return false; }
            dst.claudeBaseUrl = value.get<std::string>();
        } else if (key == "claudeModel") {
            if (!value.is_string()) { outError = "invalid claudeModel"; return false; }
            dst.claudeModel = value.get<std::string>();
        } else if (key == "claudeApiKey") {
            if (!value.is_string()) { outError = "invalid claudeApiKey"; return false; }
            const std::string k = value.get<std::string>();
            if (!k.empty()) dst.claudeApiKey = k;
        } else if (key == "clearClaudeApiKey") {
            if (!value.is_boolean()) { outError = "invalid clearClaudeApiKey"; return false; }
            if (value.get<bool>()) dst.claudeApiKey.clear();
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

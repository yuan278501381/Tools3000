// ─────────────────────────────────────────────────────────────────────────────
// BackupMergeCompat.cpp — 备份包版本前后向兼容、配置受控深度合并与密钥可移植重封装实现
// ─────────────────────────────────────────────────────────────────────────────

#include "core/backup/BackupMergeCompat.h"
#include "core/backup/BackupCrypto.h"
#include "core/backup/ConfigBackupService.h"
#include "core/backup/ConfigBackupTypes.h"

#include <windows.h>
#include <wincrypt.h>

#include <array>
#include <cstdio>
#include <cstring>
#include <utility>
#include <vector>

namespace tools3000::core::backup {

namespace {

constexpr const char* kAppSecretDpapiPrefix = "dpapi:";

struct SecretFieldSpec {
    const char* section;
    const char* key;
    const char* portableId;
};

/// 跨机需要特殊处理的翻译 / VLM OCR 大模型 API 密钥字段（单一事实源）
constexpr std::array<SecretFieldSpec, 4> kManagedApiSecretFields = {{
    {"translate", "openaiApiKey", "translate.openaiApiKey"},
    {"translate", "deeplApiKey", "translate.deeplApiKey"},
    {"translate", "claudeApiKeyEnc", "translate.claudeApiKey"},
    {"ocr", "customVlmApiKeyEnc", "ocr.customVlmApiKey"},
}};

/// 历史明文遗留密钥字段（导出时统一清理，杜绝明文泄漏）
constexpr std::array<std::pair<const char*, const char*>, 2> kLegacyPlainSecretFields = {{
    {"translate", "claudeApiKey"},
    {"ocr", "customVlmApiKey"},
}};

/// 本机专属绝对路径字段（跨不同电脑盘符/用户名时默认保留目标机本地路径；默认窗口尺寸等通用设定不在此列）
constexpr std::array<std::pair<const char*, const char*>, 9> kMachineLocalPathFields = {{
    {"capture", "savePath"},
    {"capture", "saveDirectory"},
    {"capture", "defaultSavePath"},
    {"capture", "recordingSavePath"},
    {"capture", "recordingOutputDir"},
    {"capture", "screenshotSavePath"},
    {"general", "customDataDir"},
    {"general", "fileManagerCustomPath"},
    {"search", "customIndexPath"},
}};

std::string trimAscii(std::string_view sv) {
    size_t start = 0;
    while (start < sv.size() &&
           (sv[start] == ' ' || sv[start] == '\t' || sv[start] == '\r' || sv[start] == '\n')) {
        ++start;
    }
    size_t end = sv.size();
    while (end > start &&
           (sv[end - 1] == ' ' || sv[end - 1] == '\t' || sv[end - 1] == '\r' || sv[end - 1] == '\n')) {
        --end;
    }
    return std::string(sv.substr(start, end - start));
}

bool isManagedApiSecretField(std::string_view section, std::string_view key) noexcept {
    for (const auto& spec : kManagedApiSecretFields) {
        if (section == spec.section && key == spec.key) {
            return true;
        }
    }
    for (const auto& legacy : kLegacyPlainSecretFields) {
        if (section == legacy.first && key == legacy.second) {
            return true;
        }
    }
    return false;
}

bool isMachineLocalPathField(std::string_view section, std::string_view key) noexcept {
    for (const auto& entry : kMachineLocalPathFields) {
        if (section == entry.first && key == entry.second) {
            return true;
        }
    }
    return false;
}

bool isLikelyDpapiToken(std::string_view val) noexcept {
    return val.rfind(kAppSecretDpapiPrefix, 0) == 0 || val.rfind(kDpapiPrefix, 0) == 0;
}

/// 识别通用一次性版本升级迁移哨兵（布尔型且以 "Migrated" 结尾，如 /gesture/goldenPresetsV170Migrated、
/// /search/explicitContentOnlyV1Migrated、/spotlight/holdDurationV2Migrated 等）
bool isOneTimeMigrationSentinelKey(std::string_view key, const nlohmann::json& value) noexcept {
    static constexpr std::string_view kSuffix = "Migrated";
    return value.is_boolean() &&
           key.size() > kSuffix.size() &&
           key.compare(key.size() - kSuffix.size(), kSuffix.size(), kSuffix) == 0;
}

/// 递归受控深度合并对象子树：
///   - Object + Object：保留 target 独有的新功能键，递归合并重叠子树；
///   - 迁移哨兵归属隔离：若 incoming 覆写了模块子树却未显式携带本机已有的布尔型 *Migrated 哨兵，
///     说明该快照来自尚未执行该次迁移的更早版本，必须显式复位为 false 防止「旧数据 + 新哨兵=true」撕裂；
///   - 数组 / 基本类型：以 incoming 覆盖（保障规则集合/快捷键映射/搜索引擎等删除与修改精确同步）；
///   - 对受管 API 密钥字段与（可选）本机专属绝对路径字段按保护策略跳过盲目覆盖。
void deepMergeConfigObject(
    nlohmann::json& target,
    const nlohmann::json& incoming,
    std::string_view topSection,
    int depth,
    bool preserveLocalPaths,
    int& outPreservedPaths) {
    if (!target.is_object() || !incoming.is_object() || depth > 12) {
        return;
    }

    // 显式写入 false（而非仅 erase），确保随后经由 ConfigManager::fromJsonString (mergePatch)
    // 加载进内存时能彻底覆盖内存中残留的 true，驱动新版引擎自动无损重跑一次向前迁移。
    if (depth >= 1) {
        for (auto it = target.begin(); it != target.end(); ++it) {
            if (isOneTimeMigrationSentinelKey(it.key(), it.value()) &&
                it.value().get<bool>() &&
                !incoming.contains(it.key())) {
                it.value() = false;
            }
        }
    }

    for (auto it = incoming.begin(); it != incoming.end(); ++it) {
        const std::string& key = it.key();
        const nlohmann::json& val = it.value();

        // 顶层 /backup 与 /update 永远由本机独享
        if (depth == 0 && (key == "backup" || key == "update")) {
            continue;
        }

        const std::string_view sec = (depth == 0) ? std::string_view(key) : topSection;

        // 保护本机已配置的大模型 API 密钥：普通 config 合并绝不用空串或不可解密的源机 DPAPI 密文覆写
        if (depth == 1 && isManagedApiSecretField(sec, key)) {
            if (!target.contains(key)) {
                if (val.is_string() && !val.get<std::string>().empty() &&
                    !isLikelyDpapiToken(val.get<std::string>())) {
                    // 仅兼容历史明文导入并自动转存本机 DPAPI
                    std::string enc;
                    if (BackupMergeCompat::protectAppSecretDpapi(val.get<std::string>(), enc)) {
                        target[key] = std::move(enc);
                    }
                }
            }
            continue;
        }

        // 可选保留本机专属绝对目录路径（当本机已有非空路径时不被其他电脑盘符覆盖）
        if (depth == 1 && preserveLocalPaths && isMachineLocalPathField(sec, key)) {
            if (target.contains(key) && target[key].is_string() && !target[key].get<std::string>().empty()) {
                ++outPreservedPaths;
                continue;
            }
        }

        // 保护本机已配置的多服务翻译槽位凭据：合并 profiles 数组时按同 id+kind 保留本机 apiKeyEnc/appIdEnc，
        // 绝不用空串或不可解密的源机 DPAPI 密文覆写，也不放行跨机坏密文
        if (depth == 1 && sec == "translate" && key == "profiles" && val.is_array()) {
            const nlohmann::json prevProfiles =
                (target.contains(key) && target[key].is_array()) ? target[key] : nlohmann::json::array();
            nlohmann::json mergedProfiles = nlohmann::json::array();
            for (const auto& item : val) {
                if (!item.is_object()) continue;
                nlohmann::json nextItem = item;
                const std::string itemId = nextItem.value("id", std::string{});
                const std::string itemKind = nextItem.value("kind", std::string{});
                const nlohmann::json* prevMatch = nullptr;
                for (const auto& prev : prevProfiles) {
                    if (prev.is_object() &&
                        prev.value("id", std::string{}) == itemId &&
                        prev.value("kind", std::string{}) == itemKind) {
                        prevMatch = &prev;
                        break;
                    }
                }
                for (const auto& [encKey, plainKey] : std::array<std::pair<const char*, const char*>, 2>{{
                         {"apiKeyEnc", "apiKey"}, {"appIdEnc", "appId"}}}) {
                    std::string importedPlain;
                    if (nextItem.contains(plainKey) && nextItem[plainKey].is_string()) {
                        const std::string cand = nextItem[plainKey].get<std::string>();
                        if (!cand.empty() && !isLikelyDpapiToken(cand)) {
                            importedPlain = cand;
                        }
                    }
                    nextItem.erase(plainKey);
                    if (nextItem.contains(encKey) && nextItem[encKey].is_string()) {
                        const std::string encCand = nextItem[encKey].get<std::string>();
                        if (!encCand.empty() && !isLikelyDpapiToken(encCand) && importedPlain.empty()) {
                            importedPlain = encCand;
                        }
                    }
                    nextItem.erase(encKey);
                    if (prevMatch && prevMatch->contains(encKey) && (*prevMatch)[encKey].is_string() &&
                        !(*prevMatch)[encKey].get<std::string>().empty()) {
                        nextItem[encKey] = (*prevMatch)[encKey];
                    } else if (!importedPlain.empty()) {
                        std::string enc;
                        if (BackupMergeCompat::protectAppSecretDpapi(importedPlain, enc)) {
                            nextItem[encKey] = std::move(enc);
                        }
                    }
                }
                mergedProfiles.push_back(std::move(nextItem));
            }
            target[key] = std::move(mergedProfiles);
            continue;
        }

        if (val.is_object() && target.contains(key) && target[key].is_object()) {
            deepMergeConfigObject(target[key], val, sec, depth + 1, preserveLocalPaths, outPreservedPaths);
        } else {
            target[key] = val;
        }
    }
}

bool parseUtcIsoToFileTime100ns(std::string_view isoUtc, ULONGLONG& outTicks) noexcept {
    outTicks = 0;
    if (isoUtc.size() < 19) {
        return false;
    }
    unsigned year = 0;
    unsigned month = 0;
    unsigned day = 0;
    unsigned hour = 0;
    unsigned minute = 0;
    unsigned second = 0;
    const std::string prefix(isoUtc.substr(0, 19));
    if (std::sscanf(prefix.c_str(), "%4u-%2u-%2uT%2u:%2u:%2u",
                    &year, &month, &day, &hour, &minute, &second) != 6) {
        return false;
    }
    SYSTEMTIME st{};
    st.wYear = static_cast<WORD>(year);
    st.wMonth = static_cast<WORD>(month);
    st.wDay = static_cast<WORD>(day);
    st.wHour = static_cast<WORD>(hour);
    st.wMinute = static_cast<WORD>(minute);
    st.wSecond = static_cast<WORD>(second);
    FILETIME ft{};
    if (!SystemTimeToFileTime(&st, &ft)) {
        return false;
    }
    ULARGE_INTEGER uli{};
    uli.LowPart = ft.dwLowDateTime;
    uli.HighPart = ft.dwHighDateTime;
    outTicks = uli.QuadPart;
    return true;
}

bool getRegularFileWriteTime100ns(
    const std::filesystem::path& filePath,
    ULONGLONG& outTicks,
    bool* outNonEmpty = nullptr) noexcept {
    outTicks = 0;
    if (outNonEmpty) *outNonEmpty = false;
    if (filePath.empty()) return false;
    WIN32_FILE_ATTRIBUTE_DATA fad{};
    if (!GetFileAttributesExW(filePath.c_str(), GetFileExInfoStandard, &fad)) {
        return false;
    }
    if ((fad.dwFileAttributes & FILE_ATTRIBUTE_DIRECTORY) != 0) {
        return false;
    }
    ULARGE_INTEGER sz{};
    sz.LowPart = fad.nFileSizeLow;
    sz.HighPart = fad.nFileSizeHigh;
    if (outNonEmpty) *outNonEmpty = (sz.QuadPart > 0);
    ULARGE_INTEGER uli{};
    uli.LowPart = fad.ftLastWriteTime.dwLowDateTime;
    uli.HighPart = fad.ftLastWriteTime.dwHighDateTime;
    outTicks = uli.QuadPart;
    return true;
}

}  // namespace

bool BackupMergeCompat::isSupportedV2Schema(
    std::string_view format,
    int schemaVersion,
    int minReaderVersion,
    std::string& outError) {
    outError.clear();
    if (format != kBackupFormatV2) {
        return false;
    }
    if (schemaVersion < kBackupSchemaVersion) {
        outError = "unsupported_backup_schema";
        return false;
    }
    const int effectiveMinReader = (minReaderVersion > 0) ? minReaderVersion : schemaVersion;
    if (effectiveMinReader > kBackupSchemaVersion) {
        outError = "backup_requires_newer_app";
        return false;
    }
    return true;
}

bool BackupMergeCompat::protectAppSecretDpapi(std::string_view plainSecret, std::string& outStored) {
    outStored.clear();
    const std::string trimmed = trimAscii(plainSecret);
    if (trimmed.empty()) {
        return true;
    }
    if (trimmed.rfind(kAppSecretDpapiPrefix, 0) == 0) {
        outStored = trimmed;
        return true;
    }

    DATA_BLOB inBlob{};
    inBlob.pbData = reinterpret_cast<BYTE*>(const_cast<char*>(trimmed.data()));
    inBlob.cbData = static_cast<DWORD>(trimmed.size());
    DATA_BLOB outBlob{};
    if (!CryptProtectData(
            &inBlob,
            L"Tools3000.TranslateKey",
            nullptr,
            nullptr,
            nullptr,
            CRYPTPROTECT_UI_FORBIDDEN,
            &outBlob)) {
        return false;
    }
    outStored = std::string(kAppSecretDpapiPrefix) +
                BackupCrypto::base64Encode(outBlob.pbData, outBlob.cbData);
    SecureZeroMemory(outBlob.pbData, outBlob.cbData);
    LocalFree(outBlob.pbData);
    return true;
}

bool BackupMergeCompat::unprotectAppSecretDpapi(std::string_view storedSecret, std::string& outPlain) {
    outPlain.clear();
    const std::string trimmed = trimAscii(storedSecret);
    if (trimmed.empty()) {
        return true;
    }

    if (trimmed.rfind(kDpapiPrefix, 0) == 0) {
        return BackupCrypto::dpapiUnprotectUtf8(trimmed, outPlain);
    }
    if (trimmed.rfind(kAppSecretDpapiPrefix, 0) != 0) {
        outPlain = trimmed;
        return true;
    }

    std::vector<uint8_t> cipherBytes;
    if (!BackupCrypto::base64Decode(
            std::string_view(trimmed).substr(std::strlen(kAppSecretDpapiPrefix)), cipherBytes) ||
        cipherBytes.empty()) {
        return false;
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
        return false;
    }
    outPlain.assign(reinterpret_cast<const char*>(outBlob.pbData), outBlob.cbData);
    SecureZeroMemory(outBlob.pbData, outBlob.cbData);
    LocalFree(outBlob.pbData);
    return true;
}

int BackupMergeCompat::sanitizeAndExtractApiSecrets(
    nlohmann::json& inOutConfig,
    bool allowExtractPlainSecrets,
    nlohmann::json& outPortableSecrets) {
    outPortableSecrets = nlohmann::json::object();
    if (!inOutConfig.is_object()) {
        return 0;
    }

    int extractedCount = 0;
    for (const auto& spec : kManagedApiSecretFields) {
        if (!inOutConfig.contains(spec.section) || !inOutConfig[spec.section].is_object()) {
            continue;
        }
        auto& secObj = inOutConfig[spec.section];
        if (!secObj.contains(spec.key) || !secObj[spec.key].is_string()) {
            continue;
        }
        const std::string rawVal = secObj[spec.key].get<std::string>();
        // 普通配置中一律移除本机绑定的密文或明文，杜绝跨机坏密文污染或明文外泄
        secObj.erase(spec.key);

        if (allowExtractPlainSecrets && !rawVal.empty()) {
            std::string plain;
            if (unprotectAppSecretDpapi(rawVal, plain) && !plain.empty()) {
                outPortableSecrets[spec.portableId] = std::move(plain);
                ++extractedCount;
            }
        }
    }

    // 同时清理任何历史明文旧键（如 /translate/claudeApiKey、/ocr/customVlmApiKey）
    for (const auto& legacy : kLegacyPlainSecretFields) {
        if (!inOutConfig.contains(legacy.first) || !inOutConfig[legacy.first].is_object()) {
            continue;
        }
        auto& secObj = inOutConfig[legacy.first];
        if (!secObj.contains(legacy.second) || !secObj[legacy.second].is_string()) {
            continue;
        }
        const std::string rawVal = secObj[legacy.second].get<std::string>();
        secObj.erase(legacy.second);
        const char* portableId = (std::strcmp(legacy.first, "translate") == 0)
            ? "translate.claudeApiKey"
            : "ocr.customVlmApiKey";
        if (allowExtractPlainSecrets && !rawVal.empty() && !outPortableSecrets.contains(portableId)) {
            std::string plain;
            if (unprotectAppSecretDpapi(rawVal, plain) && !plain.empty()) {
                outPortableSecrets[portableId] = std::move(plain);
                ++extractedCount;
            }
        }
    }

    // 剥离并可选提取 /translate/profiles[*] 中的多槽位密钥（防止跨机坏 DPAPI 密文污染与指纹漂移）
    if (inOutConfig.contains("translate") && inOutConfig["translate"].is_object()) {
        auto& trObj = inOutConfig["translate"];
        if (trObj.contains("profiles") && trObj["profiles"].is_array()) {
            for (auto& prof : trObj["profiles"]) {
                if (!prof.is_object()) continue;
                const std::string profId = prof.value("id", std::string{});
                for (const auto& [fieldKey, suffix] : std::array<std::pair<const char*, const char*>, 4>{{
                         {"apiKeyEnc", ".apiKey"},
                         {"apiKey", ".apiKey"},
                         {"appIdEnc", ".appId"},
                         {"appId", ".appId"}}}) {
                    if (!prof.contains(fieldKey) || !prof[fieldKey].is_string()) continue;
                    const std::string rawVal = prof[fieldKey].get<std::string>();
                    prof.erase(fieldKey);
                    if (allowExtractPlainSecrets && !profId.empty() && !rawVal.empty()) {
                        const std::string portableId = "translate.profile." + profId + suffix;
                        if (!outPortableSecrets.contains(portableId)) {
                            std::string plain;
                            if (unprotectAppSecretDpapi(rawVal, plain) && !plain.empty()) {
                                outPortableSecrets[portableId] = std::move(plain);
                                ++extractedCount;
                            }
                        }
                    }
                }
            }
        }
    }

    return extractedCount;
}

std::string BackupMergeCompat::computeNormalizedConfigFingerprint(const nlohmann::json& fullConfigJson) {
    nlohmann::json normalized = fullConfigJson.is_object() ? fullConfigJson : nlohmann::json::object();
    normalized.erase("backup");
    normalized.erase("update");

    // 剥离本机绑定密文与本机专属路径噪声，使两台电脑在同步完成后算出 100% 一致的指纹
    nlohmann::json dummySecrets;
    (void)sanitizeAndExtractApiSecrets(normalized, false, dummySecrets);
    for (const auto& entry : kMachineLocalPathFields) {
        if (normalized.contains(entry.first) && normalized[entry.first].is_object()) {
            normalized[entry.first].erase(entry.second);
        }
    }
    return BackupCrypto::sha256Hex(normalized.dump());
}

void BackupMergeCompat::migrateRestoredConfigSchema(nlohmann::json& inOutConfig) {
    if (!inOutConfig.is_object()) {
        return;
    }
    // 兼容旧版剪贴板宽度字段：若仅有旧 popupWidthDip / width，平滑同步至双栏宽度默认值而不覆盖新字段
    if (inOutConfig.contains("clipboard") && inOutConfig["clipboard"].is_object()) {
        auto& clip = inOutConfig["clipboard"];
        if (!clip.contains("splitPaneWidthDip") && clip.contains("popupWidthDip") &&
            clip["popupWidthDip"].is_number_integer()) {
            const int w = clip["popupWidthDip"].get<int>();
            if (w >= 540 && w <= 1600) {
                clip["splitPaneWidthDip"] = w;
            }
        }
    }
}

ConfigMergeResult BackupMergeCompat::mergeRestoredConfigJson(
    const nlohmann::json& localConfig,
    const nlohmann::json& restoredConfig,
    const nlohmann::json& currentLocalBackupSubtree,
    const nlohmann::json& portableSecrets,
    const ConfigMergeOptions& options) {
    ConfigMergeResult result{};
    nlohmann::json base = localConfig.is_object() ? localConfig : nlohmann::json::object();
    nlohmann::json incoming = restoredConfig.is_object() ? restoredConfig : nlohmann::json::object();
    migrateRestoredConfigSchema(incoming);

    deepMergeConfigObject(
        base,
        incoming,
        std::string_view{},
        0,
        options.preserveMachineLocalPaths,
        result.preservedLocalPaths);

    // 若携带端到端加密包中的 portableSecrets 且用户勾选恢复密钥，用目标机当前用户 DPAPI 重新封装落盘
    if (options.applyPortableApiSecrets && portableSecrets.is_object() && !portableSecrets.empty()) {
        for (const auto& spec : kManagedApiSecretFields) {
            if (!portableSecrets.contains(spec.portableId) || !portableSecrets[spec.portableId].is_string()) {
                continue;
            }
            const std::string plain = trimAscii(portableSecrets[spec.portableId].get<std::string>());
            if (plain.empty()) {
                continue;
            }
            std::string reencrypted;
            if (protectAppSecretDpapi(plain, reencrypted) && !reencrypted.empty()) {
                if (!base.contains(spec.section) || !base[spec.section].is_object()) {
                    base[spec.section] = nlohmann::json::object();
                }
                base[spec.section][spec.key] = std::move(reencrypted);
                ++result.restoredApiSecrets;
            }
        }
        // 恢复多服务翻译槽位的可移植密钥（translate.profile.<id>.apiKey / .appId）
        if (base.contains("translate") && base["translate"].is_object() &&
            base["translate"].contains("profiles") && base["translate"]["profiles"].is_array()) {
            static constexpr std::string_view kProfPrefix = "translate.profile.";
            for (auto& prof : base["translate"]["profiles"]) {
                if (!prof.is_object()) continue;
                const std::string profId = prof.value("id", std::string{});
                if (profId.empty()) continue;
                for (const auto& [suffix, encKey] : std::array<std::pair<const char*, const char*>, 2>{{
                         {".apiKey", "apiKeyEnc"}, {".appId", "appIdEnc"}}}) {
                    const std::string portableId = std::string(kProfPrefix) + profId + suffix;
                    if (!portableSecrets.contains(portableId) || !portableSecrets[portableId].is_string()) {
                        continue;
                    }
                    const std::string plain = trimAscii(portableSecrets[portableId].get<std::string>());
                    if (plain.empty()) continue;
                    std::string reencrypted;
                    if (protectAppSecretDpapi(plain, reencrypted) && !reencrypted.empty()) {
                        prof[encKey] = std::move(reencrypted);
                        ++result.restoredApiSecrets;
                    }
                }
            }
        }
    }

    // 永远保护本机云备份凭据子树，杜绝恢复远端快照后破坏本机同步配置
    base.erase("backup");
    if (currentLocalBackupSubtree.is_object() && !currentLocalBackupSubtree.empty()) {
        base["backup"] = currentLocalBackupSubtree;
    }

    result.mergedConfig = std::move(base);
    return result;
}

void BackupMergeCompat::applySettingsUpdateParams(
    const CloudBackupSettings& current,
    const nlohmann::json& params,
    CloudBackupSettings& outNext,
    CloudBackupSecretUpdates& outSecrets) {
    outNext = current;
    outSecrets = {};
    if (!params.is_object()) {
        return;
    }

    const bool preserveEmpty =
        params.value("preserveEmptyConnectionFields", false) ||
        params.value("fromSyncAction", false);

    auto applyConnStr = [&](const char* key, const char* clearKey, std::string& target) {
        if (clearKey && params.value(clearKey, false)) {
            target.clear();
            return;
        }
        if (!params.contains(key) || !params[key].is_string()) {
            return;
        }
        const std::string incoming = params[key].get<std::string>();
        if (preserveEmpty && trimAscii(incoming).empty() && !trimAscii(target).empty()) {
            return;
        }
        target = incoming;
    };

    if (params.contains("enabled") && params["enabled"].is_boolean()) {
        outNext.enabled = params["enabled"].get<bool>();
    }
    if (params.contains("provider") && params["provider"].is_string()) {
        const auto p = ConfigBackupService::providerFromString(params["provider"].get<std::string>());
        if (p != BackupProviderType::None) {
            outNext.provider = p;
        }
    }
    if (params.contains("autoBackupOnExit") && params["autoBackupOnExit"].is_boolean()) {
        outNext.autoBackupOnExit = params["autoBackupOnExit"].get<bool>();
    }
    if (params.contains("keepCount") && params["keepCount"].is_number_integer()) {
        outNext.keepCount = params["keepCount"].get<int>();
    }
    if (params.contains("encryptionEnabled") && params["encryptionEnabled"].is_boolean()) {
        outNext.encryptionEnabled = params["encryptionEnabled"].get<bool>();
    }
    if (params.contains("scope") && params["scope"].is_object()) {
        outNext.scope = ConfigBackupService::scopeFromJson(params["scope"], outNext.scope);
    }

    applyConnStr("folderPath", "clearFolderPath", outNext.folderPath);
    applyConnStr("webdavUrl", "clearWebdavUrl", outNext.webdavUrl);
    applyConnStr("webdavUsername", "clearWebdavUsername", outNext.webdavUsername);
    if (params.value("clearWebdavPassword", false)) {
        outSecrets.updateWebdavPassword = true;
        outSecrets.webdavPassword.clear();
    } else if (params.contains("webdavPassword") && params["webdavPassword"].is_string() &&
               !params["webdavPassword"].get<std::string>().empty()) {
        outSecrets.updateWebdavPassword = true;
        outSecrets.webdavPassword = params["webdavPassword"].get<std::string>();
    }

    applyConnStr("s3Endpoint", "clearS3Endpoint", outNext.s3Endpoint);
    applyConnStr("s3Region", "clearS3Region", outNext.s3Region);
    applyConnStr("s3Bucket", "clearS3Bucket", outNext.s3Bucket);
    applyConnStr("s3Prefix", "clearS3Prefix", outNext.s3Prefix);
    applyConnStr("s3AccessKeyId", "clearS3AccessKeyId", outNext.s3AccessKeyId);
    if (params.contains("s3ForcePathStyle") && params["s3ForcePathStyle"].is_boolean()) {
        outNext.s3ForcePathStyle = params["s3ForcePathStyle"].get<bool>();
    }
    if (params.value("clearS3SecretKey", false)) {
        outSecrets.updateS3SecretKey = true;
        outSecrets.s3SecretKey.clear();
    } else if (params.contains("s3SecretKey") && params["s3SecretKey"].is_string() &&
               !params["s3SecretKey"].get<std::string>().empty()) {
        outSecrets.updateS3SecretKey = true;
        outSecrets.s3SecretKey = params["s3SecretKey"].get<std::string>();
    }
    if (params.value("clearEncryptionPassphrase", false)) {
        outSecrets.updateEncryptionPassphrase = true;
        outSecrets.encryptionPassphrase.clear();
    } else if (params.contains("encryptionPassphrase") && params["encryptionPassphrase"].is_string() &&
               !params["encryptionPassphrase"].get<std::string>().empty()) {
        outSecrets.updateEncryptionPassphrase = true;
        outSecrets.encryptionPassphrase = params["encryptionPassphrase"].get<std::string>();
    }
}

bool BackupMergeCompat::hasScopeDataModifiedAfterSync(
    const BackupScope& scope,
    const std::filesystem::path& dataDir,
    std::string_view lastSyncedAtIso) {
    if (dataDir.empty()) {
        return false;
    }

    // ISO 时间精度到整秒（舍去毫秒），加 1 秒容差避免同一秒内刚同步完被误判为新变更
    constexpr ULONGLONG kIsoSecondTolerance100ns = 10'000'000ULL;
    ULONGLONG syncedTicks = 0;
    const bool hasSyncTime = parseUtcIsoToFileTime100ns(lastSyncedAtIso, syncedTicks);
    const ULONGLONG thresholdTicks = hasSyncTime ? (syncedTicks + kIsoSecondTolerance100ns) : 0;

    auto checkFile = [&](const std::filesystem::path& p, bool requireNonEmpty) -> bool {
        ULONGLONG writeTicks = 0;
        bool nonEmpty = false;
        if (!getRegularFileWriteTime100ns(p, writeTicks, &nonEmpty)) {
            return false;
        }
        if (requireNonEmpty && !nonEmpty) {
            return false;
        }
        if (!hasSyncTime) {
            return true;
        }
        return writeTicks >= thresholdTicks;
    };

    if (scope.includeSettings) {
        if (checkFile(dataDir / L"config" / L"text_expander_rules.json", false) ||
            checkFile(dataDir / L"translate" / L"history.json", false) ||
            checkFile(dataDir / L"translate" / L"vocab.json", false)) {
            return true;
        }
    }

    if (scope.includeTodo) {
        if (checkFile(dataDir / L"todo" / L"todo.db.json", false) ||
            checkFile(dataDir / L"todo" / L"todo.wal.jsonl", true)) {
            return true;
        }
    }

    if (scope.includeGestureScripts) {
        std::error_code ec;
        const std::filesystem::path scriptsDir = dataDir / L"gestures" / L"scripts";
        if (std::filesystem::is_directory(scriptsDir, ec) && !ec) {
            for (const auto& entry : std::filesystem::directory_iterator(scriptsDir, ec)) {
                if (ec) break;
                if (entry.path().extension() == L".lua" && checkFile(entry.path(), false)) {
                    return true;
                }
            }
        }
    }

    if (scope.includeClipboard) {
        std::error_code ec;
        const std::filesystem::path clipDir = dataDir / L"clipboard";
        if (std::filesystem::is_directory(clipDir, ec) && !ec) {
            for (const auto& entry : std::filesystem::directory_iterator(clipDir, ec)) {
                if (ec) break;
                if (checkFile(entry.path(), false)) {
                    return true;
                }
            }
        }
    }

    return false;
}

bool BackupMergeCompat::checkAutoBackupExitLocalGuard(
    const ResolvedBackupConfig& resolved,
    const nlohmann::json& fullConfigJson,
    const std::filesystem::path& dataDir,
    AutoBackupExitEvaluation& outDecision) {
    const auto& s = resolved.settings;
    if (!s.enabled || !s.autoBackupOnExit) {
        outDecision = {AutoBackupExitAction::SkipDisabledOrIncomplete, "disabled", {}};
        return false;
    }
    if (s.provider == BackupProviderType::Folder && trimAscii(s.folderPath).empty()) {
        outDecision = {AutoBackupExitAction::SkipDisabledOrIncomplete, "missing_folder_path", {}};
        return false;
    }
    if (s.provider == BackupProviderType::WebDav && trimAscii(s.webdavUrl).empty()) {
        outDecision = {AutoBackupExitAction::SkipDisabledOrIncomplete, "missing_webdav_url", {}};
        return false;
    }
    if (s.provider == BackupProviderType::S3 &&
        (trimAscii(s.s3Endpoint).empty() || trimAscii(s.s3Bucket).empty() ||
         trimAscii(s.s3AccessKeyId).empty() || resolved.s3SecretKey.empty())) {
        outDecision = {AutoBackupExitAction::SkipDisabledOrIncomplete, "incomplete_s3_config", {}};
        return false;
    }
    if (!s.lastSyncedConfigSha256.empty()) {
        const std::string localFp = computeNormalizedConfigFingerprint(fullConfigJson);
        if (localFp == s.lastSyncedConfigSha256 &&
            !hasScopeDataModifiedAfterSync(s.scope, dataDir, s.lastSyncedAtIso)) {
            outDecision = {AutoBackupExitAction::SkipNoLocalChanges, "no_local_changes", {}};
            return false;
        }
    }
    return true;
}

}  // namespace tools3000::core::backup

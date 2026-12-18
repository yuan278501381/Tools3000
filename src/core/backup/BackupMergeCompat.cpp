// ─────────────────────────────────────────────────────────────────────────────
// BackupMergeCompat.cpp — 备份包版本前后向兼容、配置受控深度合并与密钥可移植重封装实现
// ─────────────────────────────────────────────────────────────────────────────

#include "core/backup/BackupMergeCompat.h"
#include "core/backup/BackupCrypto.h"
#include "core/backup/ConfigBackupTypes.h"

#include <windows.h>
#include <wincrypt.h>

#include <array>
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

        if (val.is_object() && target.contains(key) && target[key].is_object()) {
            deepMergeConfigObject(target[key], val, sec, depth + 1, preserveLocalPaths, outPreservedPaths);
        } else {
            target[key] = val;
        }
    }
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
    }

    // 永远保护本机云备份凭据子树，杜绝恢复远端快照后破坏本机同步配置
    base.erase("backup");
    if (currentLocalBackupSubtree.is_object() && !currentLocalBackupSubtree.empty()) {
        base["backup"] = currentLocalBackupSubtree;
    }

    result.mergedConfig = std::move(base);
    return result;
}

}  // namespace tools3000::core::backup

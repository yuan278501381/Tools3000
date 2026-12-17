// ─────────────────────────────────────────────────────────────────────────────
// MessageBridgeBackupHandlers.cpp — 配置云备份恢复 (backup.*) 与语言包导入导出 (i18n.*) IPC 处理器
// ─────────────────────────────────────────────────────────────────────────────

#include "core/ipc/MessageBridgeInternal.h"
#include "core/i18n/UiI18n.h"
#include "core/logger/Logger.h"
#include "core/config/ConfigManager.h"
#include "core/utils/WinUtils.h"
#include "core/utils/OutOfProcessFileDialog.h"
#include "core/backup/ConfigBackupService.h"
#include "core/Tools3000Version.h"

#include <windows.h>
#include <shellapi.h>
#include <algorithm>
#include <array>
#include <cstddef>
#include <cstdio>
#include <filesystem>
#include <fstream>
#include <iterator>
#include <map>
#include <optional>
#include <string>
#include <string_view>
#include <utility>

namespace tools3000::core::bridge_detail {

// Defined in MessageBridgeConfigHandlers.cpp within the same core bridge_detail namespace.
void syncRuntimeSettingsFromConfig(const char* source);

namespace {

std::string currentLocalDateCompactYmd() {
    SYSTEMTIME st{};
    GetLocalTime(&st);
    char buf[16]{};
    std::snprintf(buf, sizeof(buf), "%04u%02u%02u",
                  static_cast<unsigned>(st.wYear),
                  static_cast<unsigned>(st.wMonth),
                  static_cast<unsigned>(st.wDay));
    return std::string(buf);
}

bool isSafeBackupLocalPath(const std::filesystem::path& input, bool forImport) {
    if (input.empty() || !input.is_absolute()) {
        return false;
    }
    const std::wstring raw = input.wstring();
    if (raw.size() >= 4u &&
        ((raw[0] == L'\\' && raw[1] == L'\\' && (raw[2] == L'.' || raw[2] == L'?') && raw[3] == L'\\') ||
         (raw[0] == L'\\' && raw[1] == L'?' && raw[2] == L'?' && raw[3] == L'\\'))) {
        return false;
    }
    for (wchar_t ch : raw) {
        if (ch < 0x20) {
            return false;
        }
    }
    for (const auto& component : input) {
        if (component == L"..") {
            return false;
        }
    }
    const std::wstring fileName = input.filename().wstring();
    if (fileName.empty() || fileName == L"." || fileName == L".." ||
        fileName.find(L':') != std::wstring::npos) {
        return false;
    }
    const std::wstring extLower = tools3000::core::WinUtils::toLower(input.extension().wstring());
    if (forImport) {
        if (extLower != L".t3kpack" && extLower != L".t3kbak" && extLower != L".json") {
            return false;
        }
    } else {
        if (extLower != L".t3kpack") {
            return false;
        }
    }

    std::error_code ec;
    if (std::filesystem::is_symlink(input, ec)) {
        return false;
    }
    if (forImport) {
        ec.clear();
        if (!std::filesystem::is_regular_file(input, ec) || ec) {
            return false;
        }
        ec.clear();
        const auto sz = std::filesystem::file_size(input, ec);
        if (ec || sz == 0 || sz > tools3000::core::backup::kMaxBackupWireBytes) {
            return false;
        }
        return true;
    }

    if (input.parent_path().empty()) {
        return false;
    }
    ec.clear();
    if (std::filesystem::is_directory(input, ec)) {
        return false;
    }
    return true;
}

std::optional<std::filesystem::path> chooseBackupExportPath(bool encrypt) {
    using namespace tools3000::core;
    FileDialogRequest req{};
    req.ownerHwnd = nullptr;
    req.mode = FileDialogMode::SaveFile;
    req.title = UiI18n::trW(
        L"导出 Tools3000 备份包",
        L"Export Tools3000 Backup Package");
    if (encrypt) {
        req.filters = {
            {UiI18n::trW(
                L"Tools3000 加密备份包 (*.enc.t3kpack)",
                L"Tools3000 Encrypted Backup Package (*.enc.t3kpack)"), L"*.enc.t3kpack"},
            {UiI18n::trW(
                L"Tools3000 备份包 (*.t3kpack)",
                L"Tools3000 Backup Package (*.t3kpack)"), L"*.t3kpack"},
            {UiI18n::trW(L"所有文件 (*.*)", L"All Files (*.*)"), L"*.*"},
        };
        req.defaultExtension = L"enc.t3kpack";
    } else {
        req.filters = {
            {UiI18n::trW(
                L"Tools3000 备份包 (*.t3kpack)",
                L"Tools3000 Backup Package (*.t3kpack)"), L"*.t3kpack"},
            {UiI18n::trW(
                L"Tools3000 加密备份包 (*.enc.t3kpack)",
                L"Tools3000 Encrypted Backup Package (*.enc.t3kpack)"), L"*.enc.t3kpack"},
            {UiI18n::trW(L"所有文件 (*.*)", L"All Files (*.*)"), L"*.*"},
        };
        req.defaultExtension = L"t3kpack";
    }
    const char* ext = encrypt
        ? backup::kEncryptedBackupFileExtension
        : backup::kBackupFileExtension;
    req.defaultFileName = WinUtils::utf8ToWstring(
        std::string(backup::kBackupFilePrefix) + currentLocalDateCompactYmd() + ext);

    const auto res = OutOfProcessFileDialog::show(req);
    if (!res.accepted || res.selectedPath.empty()) {
        return std::nullopt;
    }
    return res.selectedPath;
}

std::optional<std::filesystem::path> chooseBackupImportPath() {
    using namespace tools3000::core;
    FileDialogRequest req{};
    req.ownerHwnd = nullptr;
    req.mode = FileDialogMode::OpenFile;
    req.title = UiI18n::trW(
        L"选择 Tools3000 备份包或配置文件",
        L"Select Tools3000 Backup Package or Config File");
    req.filters = {
        {UiI18n::trW(
            L"Tools3000 备份包与配置 (*.t3kpack;*.enc.t3kpack;*.t3kbak;*.enc.t3kbak;*.json)",
            L"Tools3000 Backup & Config (*.t3kpack;*.enc.t3kpack;*.t3kbak;*.enc.t3kbak;*.json)"),
         L"*.t3kpack;*.enc.t3kpack;*.t3kbak;*.enc.t3kbak;*.json"},
        {UiI18n::trW(
            L"Tools3000 备份包 (*.t3kpack;*.enc.t3kpack)",
            L"Tools3000 Backup Package (*.t3kpack;*.enc.t3kpack)"),
         L"*.t3kpack;*.enc.t3kpack"},
        {UiI18n::trW(
            L"旧版备份与配置 (*.t3kbak;*.enc.t3kbak;*.json)",
            L"Legacy Backup & Config (*.t3kbak;*.enc.t3kbak;*.json)"),
         L"*.t3kbak;*.enc.t3kbak;*.json"},
        {UiI18n::trW(L"所有文件 (*.*)", L"All Files (*.*)"), L"*.*"},
    };
    req.defaultExtension = L"t3kpack";
    const auto res = OutOfProcessFileDialog::show(req);
    if (!res.accepted || res.selectedPath.empty()) {
        return std::nullopt;
    }
    return res.selectedPath;
}

json handleInspectLocalBackupFile(const json& params) {
    using namespace tools3000::core;
    using namespace tools3000::core::backup;

    std::string suppliedPath;
    std::string passphrase;
    if (params.is_object()) {
        suppliedPath = params.value("path", "");
        if (suppliedPath.empty()) {
            suppliedPath = params.value("filePath", "");
        }
        passphrase = params.value("passphrase", "");
    }

    std::filesystem::path sourcePath;
    if (suppliedPath.empty()) {
        const auto selected = chooseBackupImportPath();
        if (!selected) {
            return {{"success", false}, {"cancelled", true}};
        }
        sourcePath = *selected;
    } else {
        sourcePath = WinUtils::utf8ToPath(suppliedPath);
    }

    if (!isSafeBackupLocalPath(sourcePath, true)) {
        LOG_WARN("Rejected unsafe or unreadable local backup path during inspect");
        return {
            {"success", false},
            {"errorCode", "invalid_source_path"},
            {"message", "Invalid or unreadable local backup file path"},
        };
    }

    const std::string utf8Path = WinUtils::pathToUtf8(sourcePath);
    BackupPackageSummary summary{};
    std::string err;
    if (!ConfigBackupService::inspectLocalPackageFile(sourcePath, passphrase, summary, err)) {
        return {
            {"success", false},
            {"filePath", utf8Path},
            {"path", utf8Path},
            {"errorCode", err},
            {"message", err},
        };
    }

    return {
        {"success", true},
        {"cancelled", false},
        {"filePath", utf8Path},
        {"path", utf8Path},
        {"summary", ConfigBackupService::summaryToJson(summary)},
        {"workflowCount", summary.workflowCount},
        {"textExpanderRuleCount", summary.textExpanderRuleCount},
        {"translateHistoryCount", summary.translateHistoryCount},
        {"translateVocabCount", summary.translateVocabCount},
        {"requiresPassphrase", summary.requiresPassphrase},
        {"encrypted", summary.encrypted},
    };
}

bool isApprovedDirectLangPackExportPath(const std::filesystem::path& input) {
    if (input.empty() || !input.is_absolute() ||
        tools3000::core::WinUtils::toLower(input.extension().wstring()) != L".json" ||
        std::any_of(input.begin(), input.end(), [](const auto& component) {
            return component == L"..";
        })) {
        return false;
    }

    std::error_code ec;
    const auto parent = std::filesystem::canonical(input.parent_path(), ec);
    if (ec || parent.empty()) return false;
    const auto resolved = (parent / input.filename()).lexically_normal();

    const std::array<std::filesystem::path, 3> allowedRoots = {
        tools3000::core::UiI18n::getCustomLanguagePackDirectory(),
        tools3000::core::WinUtils::getAppDataDirectory(),
        std::filesystem::temp_directory_path(ec),
    };
    for (const auto& root : allowedRoots) {
        if (root.empty()) continue;
        std::error_code rootEc;
        const auto canonRoot = std::filesystem::weakly_canonical(root, rootEc);
        if (!rootEc && !canonRoot.empty() && isPathWithin(resolved, canonRoot)) {
            return true;
        }
    }
    return false;
}

bool isSafeCustomLangPackInputFile(const std::filesystem::path& input, uint64_t& outSize) {
    outSize = 0;
    if (input.empty() || !input.is_absolute() ||
        tools3000::core::WinUtils::toLower(input.extension().wstring()) != L".json" ||
        std::any_of(input.begin(), input.end(), [](const auto& component) {
            return component == L"..";
        })) {
        return false;
    }
    WIN32_FILE_ATTRIBUTE_DATA fad{};
    if (!GetFileAttributesExW(input.c_str(), GetFileExInfoStandard, &fad)) {
        return false;
    }
    if ((fad.dwFileAttributes & FILE_ATTRIBUTE_DIRECTORY) != 0 ||
        (fad.dwFileAttributes & FILE_ATTRIBUTE_REPARSE_POINT) != 0) {
        return false;
    }
    ULARGE_INTEGER sz{};
    sz.LowPart = fad.nFileSizeLow;
    sz.HighPart = fad.nFileSizeHigh;
    outSize = sz.QuadPart;
    return outSize > 0 && outSize <= tools3000::core::UiI18n::kMaxCustomLanguagePackBytes;
}

std::optional<std::filesystem::path> chooseCustomLanguagePackPath(bool save, const std::string& defaultTag) {
    tools3000::core::FileDialogRequest req{};
    req.ownerHwnd = nullptr;
    req.mode = save ? tools3000::core::FileDialogMode::SaveFile
                    : tools3000::core::FileDialogMode::OpenFile;
    if (save) {
        req.title = tools3000::core::UiI18n::trW(
            L"导出 Tools3000 语言包",
            L"Export Tools3000 Language Pack");
        req.filters = {
            {tools3000::core::UiI18n::trW(
                L"Tools3000 语言包 (*.t3klang.json)",
                L"Tools3000 Language Pack (*.t3klang.json)"), L"*.t3klang.json"},
            {tools3000::core::UiI18n::trW(
                L"JSON 文件 (*.json)",
                L"JSON Files (*.json)"), L"*.json"},
            {tools3000::core::UiI18n::trW(
                L"所有文件 (*.*)",
                L"All Files (*.*)"), L"*.*"},
        };
        req.defaultExtension = L"t3klang.json";
        const std::string safeTag = tools3000::core::UiI18n::isValidCustomPackId(defaultTag)
            ? defaultTag
            : std::string("en-US");
        req.defaultFileName = tools3000::core::WinUtils::utf8ToWstring(
            "tools3000-lang-" + safeTag + ".t3klang.json");
    } else {
        req.title = tools3000::core::UiI18n::trW(
            L"导入 Tools3000 语言包",
            L"Import Tools3000 Language Pack");
        req.filters = {
            {tools3000::core::UiI18n::trW(
                L"Tools3000 语言包 (*.t3klang.json;*.json)",
                L"Tools3000 Language Pack (*.t3klang.json;*.json)"), L"*.t3klang.json;*.json"},
            {tools3000::core::UiI18n::trW(
                L"所有文件 (*.*)",
                L"All Files (*.*)"), L"*.*"},
        };
        req.defaultExtension = L"json";
    }
    const auto res = tools3000::core::OutOfProcessFileDialog::show(req);
    if (!res.accepted || res.selectedPath.empty()) {
        return std::nullopt;
    }
    return res.selectedPath;
}

json customPackMetaToJson(const tools3000::core::CustomLanguagePackMeta& meta) {
    return {
        {"id", meta.id},
        {"name", meta.name},
        {"nativeName", meta.nativeName},
        {"dir", meta.dir},
        {"baseLocale", meta.baseLocale},
        {"appVersion", meta.appVersion},
        {"author", meta.author},
    };
}

json customPackSummaryToJson(const tools3000::core::CustomLanguagePackSummary& pack,
                             const std::string& activePackId) {
    const std::string lowerId = tools3000::core::WinUtils::toLower(pack.meta.id);
    const std::string lowerActive = tools3000::core::WinUtils::toLower(activePackId);
    const bool isActive = !activePackId.empty() && lowerId == lowerActive;
    const std::string fileName = tools3000::core::WinUtils::pathToUtf8(
        tools3000::core::WinUtils::utf8ToPath(pack.filePath).filename());
    return {
        {"id", pack.meta.id},
        {"name", pack.meta.name},
        {"nativeName", pack.meta.nativeName},
        {"dir", pack.meta.dir},
        {"baseLocale", pack.meta.baseLocale},
        {"appVersion", pack.meta.appVersion},
        {"author", pack.meta.author},
        {"meta", customPackMetaToJson(pack.meta)},
        {"fileName", fileName},
        {"filePath", pack.filePath},
        {"uiCount", pack.uiEntryCount},
        {"nativeCount", pack.nativeEntryCount},
        {"uiEntryCount", pack.uiEntryCount},
        {"nativeEntryCount", pack.nativeEntryCount},
        {"isOfficialOverride", pack.isOfficialOverride},
        {"officialTag", pack.officialTag},
        {"fileSizeBytes", pack.fileSizeBytes},
        {"modifiedUnix", pack.modifiedUnix},
        {"active", isActive},
    };
}

void mergeNonEmptyUiOverrides(json& baseObj, const json& overlayObj, const std::string& prefix = "", int depth = 0) {
    if (depth > 16 || !baseObj.is_object() || !overlayObj.is_object()) return;
    for (auto it = overlayObj.begin(); it != overlayObj.end(); ++it) {
        const std::string fullKey = prefix.empty() ? it.key() : (prefix + "." + it.key());
        if (it.value().is_string()) {
            const std::string& val = it.value().get_ref<const std::string&>();
            if (!val.empty()) {
                baseObj[fullKey] = val;
            }
        } else if (it.value().is_object()) {
            mergeNonEmptyUiOverrides(baseObj, it.value(), fullKey, depth + 1);
        }
    }
}

std::size_t countUiEntriesInJson(const json& node, int depth = 0) noexcept {
    if (depth > 16 || !node.is_object()) return 0;
    std::size_t count = 0;
    for (auto it = node.begin(); it != node.end(); ++it) {
        if (it.value().is_object()) {
            count += countUiEntriesInJson(it.value(), depth + 1);
        } else if (it.value().is_string() && !it.value().get_ref<const std::string&>().empty()) {
            ++count;
        }
    }
    return count;
}

}  // namespace

void registerBackupHandlers(MessageBridge& bridge) {
    // ── 配置云备份与恢复 (同步盘 OneDrive/Google Drive · WebDAV · S3 SigV4 · .t3kpack 扩展位) ───
    bridge.registerAsyncHostHandler("backup.browseDirectory", [](const json&) -> json {
        const auto selected = choosePath(false, true);
        return selected ? json(WinUtils::wstringToUtf8(selected->wstring())) : json(nullptr);
    });

    bridge.registerAsyncHostHandler("backup.getSettings", [](const json&) -> json {
        using tools3000::core::backup::ConfigBackupService;
        const auto s = ConfigBackupService::instance().getSettings();
        const auto folders = ConfigBackupService::detectLocalSyncFolders();
        return {
            {"success", true},
            {"settings", ConfigBackupService::settingsToJson(s)},
            {"detectedFolders", ConfigBackupService::detectedFoldersToJson(folders)},
        };
    });

    bridge.registerAsyncHostHandler("backup.saveSettings", [](const json& params) -> json {
        using namespace tools3000::core::backup;
        if (!params.is_object()) {
            return {{"success", false}, {"errorCode", "invalid_params"}};
        }
        auto current = ConfigBackupService::instance().getSettings();
        CloudBackupSecretUpdates secrets{};

        if (params.contains("enabled") && params["enabled"].is_boolean()) current.enabled = params["enabled"].get<bool>();
        if (params.contains("provider") && params["provider"].is_string()) {
            const auto p = ConfigBackupService::providerFromString(params["provider"].get<std::string>());
            if (p != BackupProviderType::None) current.provider = p;
        }
        if (params.contains("autoBackupOnExit") && params["autoBackupOnExit"].is_boolean()) {
            current.autoBackupOnExit = params["autoBackupOnExit"].get<bool>();
        }
        if (params.contains("keepCount") && params["keepCount"].is_number_integer()) {
            current.keepCount = params["keepCount"].get<int>();
        }
        if (params.contains("encryptionEnabled") && params["encryptionEnabled"].is_boolean()) {
            current.encryptionEnabled = params["encryptionEnabled"].get<bool>();
        }
        if (params.contains("scope") && params["scope"].is_object()) {
            current.scope = ConfigBackupService::scopeFromJson(params["scope"], current.scope);
        }
        if (params.contains("folderPath") && params["folderPath"].is_string()) {
            current.folderPath = params["folderPath"].get<std::string>();
        }
        if (params.contains("webdavUrl") && params["webdavUrl"].is_string()) {
            current.webdavUrl = params["webdavUrl"].get<std::string>();
        }
        if (params.contains("webdavUsername") && params["webdavUsername"].is_string()) {
            current.webdavUsername = params["webdavUsername"].get<std::string>();
        }
        if (params.value("clearWebdavPassword", false)) {
            secrets.updateWebdavPassword = true;
            secrets.webdavPassword.clear();
        } else if (params.contains("webdavPassword") && params["webdavPassword"].is_string() &&
                   !params["webdavPassword"].get<std::string>().empty()) {
            secrets.updateWebdavPassword = true;
            secrets.webdavPassword = params["webdavPassword"].get<std::string>();
        }
        if (params.contains("s3Endpoint") && params["s3Endpoint"].is_string()) {
            current.s3Endpoint = params["s3Endpoint"].get<std::string>();
        }
        if (params.contains("s3Region") && params["s3Region"].is_string()) {
            current.s3Region = params["s3Region"].get<std::string>();
        }
        if (params.contains("s3Bucket") && params["s3Bucket"].is_string()) {
            current.s3Bucket = params["s3Bucket"].get<std::string>();
        }
        if (params.contains("s3Prefix") && params["s3Prefix"].is_string()) {
            current.s3Prefix = params["s3Prefix"].get<std::string>();
        }
        if (params.contains("s3AccessKeyId") && params["s3AccessKeyId"].is_string()) {
            current.s3AccessKeyId = params["s3AccessKeyId"].get<std::string>();
        }
        if (params.contains("s3ForcePathStyle") && params["s3ForcePathStyle"].is_boolean()) {
            current.s3ForcePathStyle = params["s3ForcePathStyle"].get<bool>();
        }
        if (params.value("clearS3SecretKey", false)) {
            secrets.updateS3SecretKey = true;
            secrets.s3SecretKey.clear();
        } else if (params.contains("s3SecretKey") && params["s3SecretKey"].is_string() &&
                   !params["s3SecretKey"].get<std::string>().empty()) {
            secrets.updateS3SecretKey = true;
            secrets.s3SecretKey = params["s3SecretKey"].get<std::string>();
        }
        if (params.value("clearEncryptionPassphrase", false)) {
            secrets.updateEncryptionPassphrase = true;
            secrets.encryptionPassphrase.clear();
        } else if (params.contains("encryptionPassphrase") && params["encryptionPassphrase"].is_string() &&
                   !params["encryptionPassphrase"].get<std::string>().empty()) {
            secrets.updateEncryptionPassphrase = true;
            secrets.encryptionPassphrase = params["encryptionPassphrase"].get<std::string>();
        }

        const bool ok = ConfigBackupService::instance().saveSettings(current, secrets);
        const auto updated = ConfigBackupService::instance().getSettings();
        return {
            {"success", ok},
            {"settings", ConfigBackupService::settingsToJson(updated)},
        };
    });

    bridge.registerAsyncHostHandler("backup.testConnection", [](const json& params) -> json {
        using tools3000::core::backup::ConfigBackupService;
        const json* draft = params.is_object() && !params.empty() ? &params : nullptr;
        const auto res = ConfigBackupService::instance().testConnection(draft);
        return ConfigBackupService::resultToJson(res);
    });

    bridge.registerAsyncHostHandler("backup.backupNow", [](const json&) -> json {
        using tools3000::core::backup::ConfigBackupService;
        const auto res = ConfigBackupService::instance().backupNow();
        json out = ConfigBackupService::resultToJson(res);
        out["settings"] = ConfigBackupService::settingsToJson(ConfigBackupService::instance().getSettings());
        return out;
    });

    bridge.registerAsyncHostHandler("backup.checkSyncStatus", [](const json& params) -> json {
        using tools3000::core::backup::ConfigBackupService;
        const json* draft = params.is_object() && !params.empty() ? &params : nullptr;
        const auto res = ConfigBackupService::instance().checkSyncStatus(draft);
        json out = ConfigBackupService::resultToJson(res);
        out["settings"] = ConfigBackupService::settingsToJson(ConfigBackupService::instance().getSettings());
        return out;
    });

    bridge.registerAsyncHostHandler("backup.syncNow", [](const json& params) -> json {
        using tools3000::core::backup::ConfigBackupService;
        std::string direction = "auto";
        std::string passphrase;
        const json* draft = nullptr;
        if (params.is_object()) {
            direction = params.value("direction", "auto");
            passphrase = params.value("passphrase", "");
            if (params.contains("draft") && params["draft"].is_object() && !params["draft"].empty()) {
                draft = &params["draft"];
            }
        }
        const auto res = ConfigBackupService::instance().syncNow(direction, passphrase, draft);
        if (res.success && res.syncDirection == "pull") {
            const bool restoredSettings =
                (res.hasSummary && res.summary.hasSettings) ||
                res.restoredTextExpanderRules > 0 ||
                res.restoredTranslateHistory > 0 ||
                res.restoredTranslateVocab > 0;
            if (restoredSettings) {
                syncRuntimeSettingsFromConfig("backup_sync_pull");
            } else if (res.restoredGestureScripts > 0) {
                MessageBridge::instance().pushEvent("config:changed", {{"source", "backup_sync_pull"}});
            }
        }
        json out = ConfigBackupService::resultToJson(res);
        out["settings"] = ConfigBackupService::settingsToJson(ConfigBackupService::instance().getSettings());
        return out;
    });

    bridge.registerAsyncHostHandler("backup.listSnapshots", [](const json& params) -> json {
        using tools3000::core::backup::ConfigBackupService;
        const json* draft = params.is_object() && !params.empty() ? &params : nullptr;
        const auto res = ConfigBackupService::instance().listSnapshots(draft);
        return ConfigBackupService::resultToJson(res);
    });

    bridge.registerAsyncHostHandler("backup.inspectRemoteSnapshot", [](const json& params) -> json {
        using tools3000::core::backup::ConfigBackupService;
        if (!params.is_object()) {
            return {{"success", false}, {"errorCode", "invalid_params"}};
        }
        const std::string snapshotId = params.value("snapshotId", "");
        const std::string passphrase = params.value("passphrase", "");
        if (snapshotId.empty()) {
            return {{"success", false}, {"errorCode", "invalid_snapshot_id"}};
        }
        const json* draftPtr = nullptr;
        if (params.contains("draft") && params["draft"].is_object() && !params["draft"].empty()) {
            draftPtr = &params["draft"];
        } else if (params.contains("provider") || params.contains("folderPath") ||
                   params.contains("webdavUrl") || params.contains("s3Endpoint") ||
                   params.contains("s3Bucket")) {
            draftPtr = &params;
        }
        const auto res = ConfigBackupService::instance().inspectRemoteSnapshot(
            snapshotId, passphrase, draftPtr);
        json out = ConfigBackupService::resultToJson(res);
        if (res.hasSummary) {
            out["encrypted"] = res.summary.encrypted;
            out["requiresPassphrase"] = res.summary.requiresPassphrase;
            out["workflowCount"] = res.summary.workflowCount;
            out["textExpanderRuleCount"] = res.summary.textExpanderRuleCount;
            out["translateHistoryCount"] = res.summary.translateHistoryCount;
            out["translateVocabCount"] = res.summary.translateVocabCount;
        }
        return out;
    });

    bridge.registerAsyncHostHandler("backup.restoreSnapshot", [](const json& params) -> json {
        using namespace tools3000::core::backup;
        if (!params.is_object()) {
            return {{"success", false}, {"errorCode", "invalid_params"}};
        }
        const std::string snapshotId = params.value("snapshotId", "");
        const std::string passphrase = params.value("passphrase", "");
        if (snapshotId.empty()) {
            return {{"success", false}, {"errorCode", "invalid_snapshot_id"}};
        }
        auto& svc = ConfigBackupService::instance();
        std::optional<BackupScope> restoreScopeOverride;
        if (params.contains("scope") && params["scope"].is_object()) {
            const BackupScope currentScope = svc.getSettings().scope;
            restoreScopeOverride = ConfigBackupService::scopeFromJson(params["scope"], currentScope);
        }
        const auto res = svc.restoreSnapshot(
            snapshotId,
            passphrase,
            restoreScopeOverride ? &(*restoreScopeOverride) : nullptr);
        const bool restoredSettings = res.success &&
            (!restoreScopeOverride || restoreScopeOverride->includeSettings) &&
            ((res.hasSummary && res.summary.hasSettings) ||
             res.restoredTextExpanderRules > 0 ||
             res.restoredTranslateHistory > 0 ||
             res.restoredTranslateVocab > 0);
        if (restoredSettings) {
            syncRuntimeSettingsFromConfig("backup_restore");
        } else if (res.success && res.restoredGestureScripts > 0) {
            MessageBridge::instance().pushEvent("config:changed", {{"source", "backup_restore"}});
        }
        return ConfigBackupService::resultToJson(res);
    });

    bridge.registerAsyncHostHandler("backup.chooseLocalExportPath", [](const json& params) -> json {
        using tools3000::core::backup::ConfigBackupService;
        bool encrypt = ConfigBackupService::instance().getSettings().encryptionEnabled;
        if (params.is_object()) {
            if (params.contains("encrypt") && params["encrypt"].is_boolean()) {
                encrypt = params["encrypt"].get<bool>();
            } else if (params.contains("encryptionEnabled") && params["encryptionEnabled"].is_boolean()) {
                encrypt = params["encryptionEnabled"].get<bool>();
            }
        }
        const auto selected = chooseBackupExportPath(encrypt);
        if (!selected) {
            return {{"success", false}, {"cancelled", true}};
        }
        const std::string utf8Path = WinUtils::pathToUtf8(*selected);
        return {
            {"success", true},
            {"cancelled", false},
            {"filePath", utf8Path},
            {"path", utf8Path},
            {"encrypted", encrypt},
        };
    });

    bridge.registerAsyncHostHandler("backup.exportLocalPackage", [](const json& params) -> json {
        using namespace tools3000::core::backup;
        auto& svc = ConfigBackupService::instance();
        const auto currentSettings = svc.getSettings();

        BackupScope scope = currentSettings.scope;
        bool encrypt = currentSettings.encryptionEnabled;
        std::string passphrase;
        std::string suppliedPath;

        if (params.is_object()) {
            if (params.contains("scope") && params["scope"].is_object()) {
                scope = ConfigBackupService::scopeFromJson(params["scope"], scope);
            }
            if (params.contains("encrypt") && params["encrypt"].is_boolean()) {
                encrypt = params["encrypt"].get<bool>();
            } else if (params.contains("encryptionEnabled") && params["encryptionEnabled"].is_boolean()) {
                encrypt = params["encryptionEnabled"].get<bool>();
            }
            if (params.contains("passphrase") && params["passphrase"].is_string()) {
                passphrase = params["passphrase"].get<std::string>();
            } else if (params.contains("encryptionPassphrase") && params["encryptionPassphrase"].is_string()) {
                passphrase = params["encryptionPassphrase"].get<std::string>();
            }
            suppliedPath = params.value("path", "");
            if (suppliedPath.empty()) {
                suppliedPath = params.value("filePath", "");
            }
        }

        if (encrypt && passphrase.empty()) {
            passphrase = svc.resolveRuntimeConfig(nullptr).encryptionPassphrase;
        }
        if (encrypt && passphrase.empty()) {
            return {
                {"success", false},
                {"errorCode", "empty_passphrase"},
                {"message", "Encryption passphrase is required"},
            };
        }

        std::filesystem::path targetPath;
        if (suppliedPath.empty()) {
            const auto selected = chooseBackupExportPath(encrypt);
            if (!selected) {
                return {{"success", false}, {"cancelled", true}};
            }
            targetPath = *selected;
        } else {
            targetPath = WinUtils::utf8ToPath(suppliedPath);
        }

        if (!isSafeBackupLocalPath(targetPath, false)) {
            LOG_WARN("Rejected unsafe local backup export path");
            return {
                {"success", false},
                {"errorCode", "invalid_target_path"},
                {"message", "Invalid local backup export path"},
            };
        }

        const auto res = svc.exportLocalPackageNow(targetPath, scope, encrypt, passphrase);
        json out = ConfigBackupService::resultToJson(res);
        const std::string utf8Path = WinUtils::pathToUtf8(targetPath);
        out["filePath"] = utf8Path;
        out["path"] = utf8Path;
        out["encrypted"] = encrypt;
        return out;
    });

    bridge.registerAsyncHostHandler("backup.chooseLocalImportFile", [](const json& params) -> json {
        return handleInspectLocalBackupFile(params);
    });

    bridge.registerAsyncHostHandler("backup.inspectLocalFile", [](const json& params) -> json {
        return handleInspectLocalBackupFile(params);
    });

    bridge.registerAsyncHostHandler("backup.importLocalPackage", [](const json& params) -> json {
        using namespace tools3000::core::backup;
        if (!params.is_object()) {
            return {{"success", false}, {"errorCode", "invalid_params"}};
        }
        std::string suppliedPath = params.value("path", "");
        if (suppliedPath.empty()) {
            suppliedPath = params.value("filePath", "");
        }
        if (suppliedPath.empty()) {
            return {
                {"success", false},
                {"errorCode", "invalid_source_path"},
                {"message", "Local backup file path is required"},
            };
        }

        const std::filesystem::path sourcePath = WinUtils::utf8ToPath(suppliedPath);
        if (!isSafeBackupLocalPath(sourcePath, true)) {
            LOG_WARN("Rejected unsafe or unreadable local backup path during import");
            return {
                {"success", false},
                {"errorCode", "invalid_source_path"},
                {"message", "Invalid or unreadable local backup file path"},
            };
        }

        auto& svc = ConfigBackupService::instance();
        const std::string passphrase = params.value("passphrase", "");
        BackupScope restoreScope = svc.getSettings().scope;
        if (params.contains("scope") && params["scope"].is_object()) {
            restoreScope = ConfigBackupService::scopeFromJson(params["scope"], restoreScope);
        } else {
            BackupPackageSummary summary{};
            std::string inspectErr;
            if (ConfigBackupService::inspectLocalPackageFile(sourcePath, passphrase, summary, inspectErr) &&
                !summary.requiresPassphrase) {
                restoreScope = summary.scope;
                if (restoreScope.includeClipboard && !svc.getClipboardBackupProvider().importSnapshot) {
                    restoreScope.includeClipboard = false;
                }
            }
        }

        const auto res = svc.importLocalPackageNow(sourcePath, restoreScope, passphrase);
        const bool restoredSettings = res.success &&
            restoreScope.includeSettings &&
            ((res.hasSummary && res.summary.hasSettings) ||
             res.restoredTextExpanderRules > 0 ||
             res.restoredTranslateHistory > 0 ||
             res.restoredTranslateVocab > 0);
        if (restoredSettings) {
            syncRuntimeSettingsFromConfig("backup_import");
        } else if (res.success && res.restoredGestureScripts > 0) {
            MessageBridge::instance().pushEvent("config:changed", {{"source", "backup_import"}});
        }

        json out = ConfigBackupService::resultToJson(res);
        const std::string utf8Path = WinUtils::pathToUtf8(sourcePath);
        out["filePath"] = utf8Path;
        out["path"] = utf8Path;
        return out;
    });

    // ── 自定义单文件语言包 (*.t3klang.json) 导出 / 校验 / 导入 / 热覆盖 ────
    bridge.registerAsyncHostHandler("i18n.listCustomPacks", [](const json&) -> json {
        const auto dir = UiI18n::getCustomLanguagePackDirectory();
        const std::string activeId = UiI18n::getActiveCustomPackId();
        const auto packs = UiI18n::listCustomLanguagePacks();
        json arr = json::array();
        for (const auto& pack : packs) {
            arr.push_back(customPackSummaryToJson(pack, activeId));
        }
        return {
            {"success", true},
            {"directory", WinUtils::pathToUtf8(dir)},
            {"activeCustomPackId", activeId},
            {"packs", std::move(arr)},
        };
    });

    bridge.registerAsyncHostHandler("i18n.getCustomPackPayload", [](const json& params) -> json {
        std::string targetId = params.is_object() ? params.value("id", "") : "";
        if (targetId.empty()) {
            targetId = UiI18n::getActiveCustomPackId();
        }
        if (targetId.empty()) {
            return {
                {"success", true},
                {"found", false},
                {"id", ""},
                {"meta", nullptr},
                {"ui", json::object()},
            };
        }
        if (!UiI18n::isValidCustomPackId(targetId)) {
            return {
                {"success", false},
                {"found", false},
                {"error", "invalid custom pack id"},
            };
        }

        CustomLanguagePackMeta meta{};
        std::string uiJsonStr;
        bool isOfficialOverride = false;
        std::string officialTag;
        if (!UiI18n::loadCustomLanguagePackUiPayload(
                targetId, meta, uiJsonStr, isOfficialOverride, officialTag)) {
            return {
                {"success", true},
                {"found", false},
                {"id", targetId},
                {"meta", nullptr},
                {"ui", json::object()},
            };
        }

        json uiObj = json::parse(uiJsonStr, nullptr, false);
        if (uiObj.is_discarded() || !uiObj.is_object()) {
            uiObj = json::object();
        }
        const auto packPath = UiI18n::resolveCustomPackFilePath(meta.id);
        std::error_code szEc;
        const uint64_t fileSizeBytes = (!packPath.empty() && std::filesystem::is_regular_file(packPath, szEc))
            ? std::filesystem::file_size(packPath, szEc)
            : 0u;
        const std::size_t uiCount = countUiEntriesInJson(uiObj);
        const std::size_t nativeCount = UiI18n::loadCustomPackNativeEntries(meta.id).size();
        json metaPayload = customPackMetaToJson(meta);
        metaPayload["fileName"] = WinUtils::pathToUtf8(packPath.filename());
        metaPayload["filePath"] = WinUtils::pathToUtf8(packPath);
        metaPayload["fileSizeBytes"] = fileSizeBytes;
        metaPayload["uiCount"] = uiCount;
        metaPayload["nativeCount"] = nativeCount;
        metaPayload["uiEntryCount"] = uiCount;
        metaPayload["nativeEntryCount"] = nativeCount;
        metaPayload["isOfficialOverride"] = isOfficialOverride;
        metaPayload["officialTag"] = officialTag;
        return {
            {"success", true},
            {"found", true},
            {"id", meta.id},
            {"isOfficialOverride", isOfficialOverride},
            {"officialTag", officialTag},
            {"meta", std::move(metaPayload)},
            {"ui", std::move(uiObj)},
        };
    });

    bridge.registerAsyncHostHandler("i18n.exportLanguagePack", [](const json& params) -> json {
        const std::string modeRaw = params.is_object() ? params.value("mode", "current") : "current";
        const bool isTemplateMode = (modeRaw == "template");
        std::string baseLangRaw = params.is_object() ? params.value("baseLang", "") : "";
        if (baseLangRaw.empty() || UiI18n::isFollowSystemSetting(baseLangRaw)) {
            const std::string configured = ConfigManager::instance().get<std::string>("/general/language", "auto");
            baseLangRaw = UiI18n::isCustomLanguageSetting(configured)
                ? configured
                : UiI18n::getEffectiveLanguageTag();
        }

        UiLanguage baseOfficialLang = UiLanguage::EnUS;
        std::string sourceCustomPackId;
        if (UiI18n::isCustomLanguageSetting(baseLangRaw)) {
            sourceCustomPackId = UiI18n::extractCustomPackId(baseLangRaw);
            baseOfficialLang = UiI18n::parseLanguageTag(UiI18n::resolveBaseLanguageTagForSetting(baseLangRaw));
        } else {
            baseOfficialLang = UiI18n::parseLanguageTag(baseLangRaw);
            sourceCustomPackId = UiI18n::toCanonicalTag(baseOfficialLang);
        }

        CustomLanguagePackMeta existingMeta{};
        std::string existingUiJsonStr;
        bool existingOfficialOverride = false;
        std::string existingOfficialTag;
        const bool hasExistingSourcePack = !sourceCustomPackId.empty() &&
            UiI18n::loadCustomLanguagePackUiPayload(
                sourceCustomPackId, existingMeta, existingUiJsonStr,
                existingOfficialOverride, existingOfficialTag);

        CustomLanguagePackMeta meta{};
        meta.id = isTemplateMode
            ? std::string("my-lang")
            : (UiI18n::isCustomLanguageSetting(baseLangRaw)
                   ? sourceCustomPackId
                   : std::string(UiI18n::toCanonicalTag(baseOfficialLang)));
        meta.baseLocale = UiI18n::toCanonicalTag(baseOfficialLang);
        meta.dir = UiI18n::isRtlLanguage(baseOfficialLang) ? "rtl" : "ltr";
        meta.name = isTemplateMode
            ? std::string("My Custom Language")
            : std::string(UiI18n::toOfficialEnglishName(baseOfficialLang));
        meta.nativeName = isTemplateMode
            ? std::string("My Custom Language")
            : std::string(UiI18n::toOfficialNativeName(baseOfficialLang));
        meta.appVersion = tools3000::version::string();
        meta.author.clear();

        if (hasExistingSourcePack && !isTemplateMode) {
            meta = existingMeta;
            if (meta.appVersion.empty()) {
                meta.appVersion = tools3000::version::string();
            }
        }

        if (params.is_object() && params.contains("customMeta") && params["customMeta"].is_object()) {
            const auto& cm = params["customMeta"];
            if (cm.contains("baseLocale") && cm["baseLocale"].is_string()) {
                UiLanguage parsedBase = UiLanguage::EnUS;
                if (UiI18n::tryParseOfficialLanguageTag(cm["baseLocale"].get<std::string>(), parsedBase)) {
                    baseOfficialLang = parsedBase;
                    meta.baseLocale = UiI18n::toCanonicalTag(parsedBase);
                    meta.dir = UiI18n::isRtlLanguage(parsedBase) ? "rtl" : "ltr";
                }
            }
            if (cm.contains("id") && cm["id"].is_string() && !cm["id"].get<std::string>().empty()) {
                const std::string reqId = cm["id"].get<std::string>();
                if (!UiI18n::isValidCustomPackId(reqId)) {
                    return {{"success", false}, {"error", "invalid customMeta.id"}};
                }
                UiLanguage matchedOfficial = UiLanguage::EnUS;
                meta.id = UiI18n::tryParseOfficialLanguageTag(reqId, matchedOfficial)
                    ? std::string(UiI18n::toCanonicalTag(matchedOfficial))
                    : reqId;
            }
            if (cm.contains("name") && cm["name"].is_string() && !cm["name"].get<std::string>().empty()) {
                meta.name = cm["name"].get<std::string>();
            }
            if (cm.contains("nativeName") && cm["nativeName"].is_string() && !cm["nativeName"].get<std::string>().empty()) {
                meta.nativeName = cm["nativeName"].get<std::string>();
            }
            if (cm.contains("dir") && cm["dir"].is_string()) {
                const std::string reqDir = WinUtils::toLower(cm["dir"].get<std::string>());
                if (reqDir == "ltr" || reqDir == "rtl") {
                    meta.dir = reqDir;
                }
            }
            if (cm.contains("author") && cm["author"].is_string()) {
                meta.author = cm["author"].get<std::string>();
            }
            if (cm.contains("appVersion") && cm["appVersion"].is_string() && !cm["appVersion"].get<std::string>().empty()) {
                meta.appVersion = cm["appVersion"].get<std::string>();
            }
        }

        if (meta.name.empty()) meta.name = meta.id;
        if (meta.nativeName.empty()) meta.nativeName = meta.name;

        std::map<std::string, std::string> nativeMap = UiI18n::loadNativeEntriesForExport(baseOfficialLang);
        if (!isTemplateMode && hasExistingSourcePack) {
            const auto overlayNative = UiI18n::loadCustomPackNativeEntries(sourceCustomPackId);
            for (const auto& [k, v] : overlayNative) {
                if (!k.empty() && !v.empty()) {
                    nativeMap[k] = v;
                }
            }
        }

        json uiJson = json::object();
        if (params.is_object() && params.contains("uiEntries") && params["uiEntries"].is_object()) {
            uiJson = params["uiEntries"];
        }
        if (!isTemplateMode && hasExistingSourcePack) {
            json parsedUi = json::parse(existingUiJsonStr, nullptr, false);
            if (!parsedUi.is_discarded() && parsedUi.is_object()) {
                if (uiJson.empty()) {
                    uiJson = std::move(parsedUi);
                } else {
                    mergeNonEmptyUiOverrides(uiJson, parsedUi);
                }
            }
        }

        json nativeJson = json::object();
        std::size_t nativeCount = 0;
        for (const auto& [k, v] : nativeMap) {
            nativeJson[k] = v;
            if (!v.empty()) {
                ++nativeCount;
            }
        }
        const std::size_t uiCount = countUiEntriesInJson(uiJson);

        std::optional<std::filesystem::path> destPath;
        const std::string suppliedTarget = params.is_object() ? params.value("targetPath", "") : "";
        if (!suppliedTarget.empty()) {
            const std::filesystem::path candidate = WinUtils::utf8ToPath(suppliedTarget);
            if (!isApprovedDirectLangPackExportPath(candidate)) {
                LOG_WARN("拒绝 WebView IPC 提供的未授权语言包导出路径");
                return {{"success", false}, {"error", "targetPath is outside approved directories"}};
            }
            destPath = candidate;
        } else {
            const std::string dialogTag = (isTemplateMode && meta.id == "my-lang")
                ? meta.baseLocale
                : meta.id;
            destPath = chooseCustomLanguagePackPath(true, dialogTag);
        }
        if (!destPath) {
            return {{"success", false}, {"cancelled", true}};
        }

        json exportDoc = {
            {"schemaVersion", UiI18n::kCustomLanguagePackSchemaVersion},
            {"meta", customPackMetaToJson(meta)},
            {"ui", std::move(uiJson)},
            {"native", std::move(nativeJson)},
        };
        std::string serialized = exportDoc.dump(2, ' ', false, json::error_handler_t::replace);
        serialized.push_back('\n');

        if (!WinUtils::atomicWriteFileWithFlush(destPath->wstring(), serialized)) {
            return {{"success", false}, {"error", "failed to write language pack file"}};
        }

        LOG_INFO("自定义语言包已导出: id={}, uiCount={}, nativeCount={}", meta.id, uiCount, nativeCount);
        return {
            {"success", true},
            {"id", meta.id},
            {"path", WinUtils::pathToUtf8(*destPath)},
            {"uiCount", uiCount},
            {"nativeCount", nativeCount},
        };
    });

    bridge.registerAsyncHostHandler("i18n.importLanguagePack", [](const json& params) -> json {
        const std::string rawJsonParam = params.is_object() ? params.value("rawJson", "") : "";
        const std::string filePathParam = params.is_object() ? params.value("filePath", "") : "";
        const bool activate = params.is_object() ? params.value("activate", false) : false;

        std::string payloadText;
        if (!rawJsonParam.empty()) {
            if (rawJsonParam.size() > UiI18n::kMaxCustomLanguagePackBytes) {
                return {
                    {"success", false},
                    {"errors", json::array({"Language pack exceeds maximum size limit (10 MB)"})},
                    {"warnings", json::array()},
                };
            }
            payloadText = rawJsonParam;
        } else {
            std::filesystem::path sourcePath;
            if (!filePathParam.empty()) {
                sourcePath = WinUtils::utf8ToPath(filePathParam);
                uint64_t sz = 0;
                if (!isSafeCustomLangPackInputFile(sourcePath, sz)) {
                    LOG_WARN("拒绝 WebView IPC 提供的未授权语言包导入路径");
                    const std::string reason = (sz > UiI18n::kMaxCustomLanguagePackBytes)
                        ? "Language pack exceeds maximum size limit (10 MB)"
                        : "Invalid, unreadable, or oversized language pack file path";
                    return {
                        {"success", false},
                        {"errors", json::array({reason})},
                        {"warnings", json::array()},
                    };
                }
            } else {
                const auto selected = chooseCustomLanguagePackPath(false, "");
                if (!selected) {
                    return {{"success", false}, {"cancelled", true}};
                }
                sourcePath = *selected;
                uint64_t sz = 0;
                if (!isSafeCustomLangPackInputFile(sourcePath, sz)) {
                    const std::string reason = (sz > UiI18n::kMaxCustomLanguagePackBytes)
                        ? "Language pack exceeds maximum size limit (10 MB)"
                        : "Selected file is unreadable or exceeds 10 MB limit";
                    return {
                        {"success", false},
                        {"errors", json::array({reason})},
                        {"warnings", json::array()},
                    };
                }
            }

            std::ifstream ifs(sourcePath, std::ios::binary);
            if (!ifs.is_open()) {
                return {
                    {"success", false},
                    {"errors", json::array({"Failed to open language pack file"})},
                    {"warnings", json::array()},
                };
            }
            payloadText.assign((std::istreambuf_iterator<char>(ifs)), std::istreambuf_iterator<char>());
            if (payloadText.size() > UiI18n::kMaxCustomLanguagePackBytes) {
                return {
                    {"success", false},
                    {"errors", json::array({"Language pack exceeds maximum size limit (10 MB)"})},
                    {"warnings", json::array()},
                };
            }
        }

        const auto validation = UiI18n::validateCustomLanguagePackJson(payloadText);
        if (!validation.valid) {
            return {
                {"success", false},
                {"errors", validation.errors},
                {"warnings", validation.warnings},
            };
        }

        if (!UiI18n::isValidCustomPackId(validation.meta.id)) {
            return {
                {"success", false},
                {"errors", json::array({"Invalid meta.id"})},
                {"warnings", validation.warnings},
            };
        }

        const auto customDir = UiI18n::getCustomLanguagePackDirectory();
        std::error_code dirEc;
        std::filesystem::create_directories(customDir, dirEc);
        const auto destPath = UiI18n::resolveCustomPackFilePath(validation.meta.id);
        if (destPath.empty()) {
            return {
                {"success", false},
                {"errors", json::array({"Failed to resolve destination language pack path"})},
                {"warnings", validation.warnings},
            };
        }

        // 规范化 meta 字段后原子写入 locales/custom/<id>.t3klang.json
        std::string_view stripped(payloadText);
        if (stripped.size() >= 3 &&
            static_cast<unsigned char>(stripped[0]) == 0xEFu &&
            static_cast<unsigned char>(stripped[1]) == 0xBBu &&
            static_cast<unsigned char>(stripped[2]) == 0xBFu) {
            stripped.remove_prefix(3);
        }
        json doc = json::parse(stripped.begin(), stripped.end(), nullptr, false);
        if (doc.is_discarded() || !doc.is_object()) {
            return {
                {"success", false},
                {"errors", json::array({"Failed to parse validated language pack JSON"})},
                {"warnings", validation.warnings},
            };
        }
        doc["schemaVersion"] = UiI18n::kCustomLanguagePackSchemaVersion;
        doc["meta"] = customPackMetaToJson(validation.meta);
        if (!doc.contains("ui") || !doc["ui"].is_object()) {
            doc["ui"] = json::object();
        }
        if (!doc.contains("native") || !doc["native"].is_object()) {
            doc["native"] = json::object();
        }
        std::string normalizedText = doc.dump(2, ' ', false, json::error_handler_t::replace);
        normalizedText.push_back('\n');

        if (!WinUtils::atomicWriteFileWithFlush(destPath.wstring(), normalizedText)) {
            return {
                {"success", false},
                {"errors", json::array({"Failed to save imported language pack"})},
                {"warnings", validation.warnings},
            };
        }

        UiI18n::reloadCustomPacks();

        const std::string targetLangSetting = validation.isOfficialOverride
            ? validation.officialTag
            : ("custom:" + validation.meta.id);
        if (activate) {
            auto& cfg = ConfigManager::instance();
            (void)cfg.mergePatch({
                {"general", {
                    {"language", targetLangSetting},
                    {"languageExplicit", true}
                }}
            }, "/general");
            UiI18n::setConfiguredLanguage(targetLangSetting);
            UiI18n::reloadCustomPacks();
            Logger::setLanguage(targetLangSetting);
        }

        broadcastAppearanceChangedEvent(true);
        LOG_INFO("自定义语言包已导入: id={}, officialOverride={}, activated={}",
                 validation.meta.id, validation.isOfficialOverride, activate);

        CustomLanguagePackSummary importedSummary{};
        importedSummary.meta = validation.meta;
        importedSummary.filePath = WinUtils::pathToUtf8(destPath);
        importedSummary.uiEntryCount = validation.uiEntryCount;
        importedSummary.nativeEntryCount = validation.nativeEntryCount;
        importedSummary.isOfficialOverride = validation.isOfficialOverride;
        importedSummary.officialTag = validation.officialTag;
        importedSummary.fileSizeBytes = normalizedText.size();

        return {
            {"success", true},
            {"id", validation.meta.id},
            {"isOfficialOverride", validation.isOfficialOverride},
            {"officialTag", validation.officialTag},
            {"languageSetting", targetLangSetting},
            {"activated", activate},
            {"path", importedSummary.filePath},
            {"uiCount", validation.uiEntryCount},
            {"nativeCount", validation.nativeEntryCount},
            {"uiEntryCount", validation.uiEntryCount},
            {"nativeEntryCount", validation.nativeEntryCount},
            {"meta", customPackMetaToJson(validation.meta)},
            {"pack", customPackSummaryToJson(importedSummary, UiI18n::getActiveCustomPackId())},
            {"warnings", validation.warnings},
        };
    });

    bridge.registerAsyncHostHandler("i18n.removeCustomPack", [](const json& params) -> json {
        const std::string rawId = params.is_object() ? params.value("id", "") : "";
        if (!UiI18n::isValidCustomPackId(rawId)) {
            return {{"success", false}, {"error", "invalid custom pack id"}};
        }

        // 删除前先查询其基线语种，以便当前正在使用 "custom:<id>" 时平滑回切
        std::string packBaseLocale;
        {
            CustomLanguagePackMeta meta{};
            std::string uiJson;
            bool isOfficial = false;
            std::string officialTag;
            if (UiI18n::loadCustomLanguagePackUiPayload(rawId, meta, uiJson, isOfficial, officialTag)) {
                packBaseLocale = meta.baseLocale;
            }
        }

        const auto packPath = UiI18n::resolveCustomPackFilePath(rawId);
        if (packPath.empty()) {
            return {{"success", false}, {"error", "invalid custom pack id"}};
        }

        bool removed = false;
        const DWORD attrs = GetFileAttributesW(packPath.c_str());
        if (attrs != INVALID_FILE_ATTRIBUTES) {
            if ((attrs & FILE_ATTRIBUTE_DIRECTORY) != 0 ||
                (attrs & FILE_ATTRIBUTE_REPARSE_POINT) != 0) {
                return {{"success", false}, {"error", "refused to remove unsafe custom pack path"}};
            }
            std::error_code ec;
            removed = std::filesystem::remove(packPath, ec) && !ec;
        }

        auto& cfg = ConfigManager::instance();
        const std::string currentLang = cfg.get<std::string>("/general/language", "auto");
        const std::string activeExtId = UiI18n::extractCustomPackId(currentLang);
        std::string fallbackLanguage;
        if (!activeExtId.empty() &&
            WinUtils::toLower(activeExtId) == WinUtils::toLower(rawId)) {
            UiLanguage parsedBase = UiLanguage::EnUS;
            if (!packBaseLocale.empty() && UiI18n::tryParseOfficialLanguageTag(packBaseLocale, parsedBase)) {
                fallbackLanguage = UiI18n::toCanonicalTag(parsedBase);
            } else {
                fallbackLanguage = "auto";
            }
            const bool isExplicit = !UiI18n::isFollowSystemSetting(fallbackLanguage);
            (void)cfg.mergePatch({
                {"general", {
                    {"language", fallbackLanguage},
                    {"languageExplicit", isExplicit}
                }}
            }, "/general");
            UiI18n::setConfiguredLanguage(fallbackLanguage);
            Logger::setLanguage(fallbackLanguage);
        }

        UiI18n::reloadCustomPacks();
        broadcastAppearanceChangedEvent(true);
        LOG_INFO("自定义语言包已移除: id={}, fallbackLanguage={}", rawId, fallbackLanguage);

        return {
            {"success", true},
            {"removed", removed},
            {"id", rawId},
            {"fallbackLanguage", fallbackLanguage},
        };
    });

    bridge.registerAsyncHostHandler("i18n.reloadCustomPacks", [](const json&) -> json {
        UiI18n::reloadCustomPacks();
        broadcastAppearanceChangedEvent(true);
        const auto dir = UiI18n::getCustomLanguagePackDirectory();
        const std::string activeId = UiI18n::getActiveCustomPackId();
        const auto packs = UiI18n::listCustomLanguagePacks();
        json arr = json::array();
        for (const auto& pack : packs) {
            arr.push_back(customPackSummaryToJson(pack, activeId));
        }
        LOG_INFO("自定义语言包热重载完成: count={}", packs.size());
        return {
            {"success", true},
            {"directory", WinUtils::pathToUtf8(dir)},
            {"activeCustomPackId", activeId},
            {"packs", std::move(arr)},
        };
    });

    bridge.registerAsyncHostHandler("i18n.openCustomPacksFolder", [](const json& params) -> json {
        const auto dir = UiI18n::getCustomLanguagePackDirectory();
        std::error_code ec;
        std::filesystem::create_directories(dir, ec);
        const std::string resolvedUtf8 = WinUtils::pathToUtf8(dir);
        if (ec && !std::filesystem::exists(dir, ec)) {
            return {{"success", false}, {"path", resolvedUtf8}, {"error", "failed to create custom language packs directory"}};
        }
        if (params.is_object() && params.value("dryRun", false)) {
            return {{"success", true}, {"path", resolvedUtf8}};
        }
        const HINSTANCE hInst = ShellExecuteW(
            nullptr, L"explore", dir.wstring().c_str(), nullptr, nullptr, SW_SHOWNORMAL);
        const bool ok = reinterpret_cast<INT_PTR>(hInst) > 32;
        return {
            {"success", ok},
            {"path", resolvedUtf8},
            {"error", ok ? "" : "failed to open custom language packs folder"},
        };
    });
}

}  // namespace tools3000::core::bridge_detail

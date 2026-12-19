// ─────────────────────────────────────────────────────────────────────────────
// ConfigBackupService.cpp — 统一 .t3kpack v2 全量可配置备份与云同步领域服务实现
// ─────────────────────────────────────────────────────────────────────────────

#include "core/backup/ConfigBackupService.h"
#include "core/backup/BackupCrypto.h"
#include "core/backup/BackupMergeCompat.h"
#include "core/backup/BackupTransport.h"
#include "core/config/ConfigManager.h"
#include "core/logger/Logger.h"
#include "core/utils/WinUtils.h"
#include "core/Tools3000Version.h"

#include <windows.h>

#include <algorithm>
#include <array>
#include <cctype>
#include <cstdio>
#include <fstream>
#include <unordered_set>

namespace tools3000::core::backup {

namespace {

constexpr const char* kCfgEnabled = "/backup/enabled";
constexpr const char* kCfgProvider = "/backup/provider";
constexpr const char* kCfgAutoOnExit = "/backup/autoBackupOnExit";
constexpr const char* kCfgKeepCount = "/backup/keepCount";
constexpr const char* kCfgEncryption = "/backup/encryptionEnabled";
constexpr const char* kCfgFolderPath = "/backup/folderPath";
constexpr const char* kCfgWebdavUrl = "/backup/webdavUrl";
constexpr const char* kCfgWebdavUser = "/backup/webdavUsername";
constexpr const char* kCfgWebdavPassEnc = "/backup/webdavPasswordEnc";
constexpr const char* kCfgS3Endpoint = "/backup/s3Endpoint";
constexpr const char* kCfgS3Region = "/backup/s3Region";
constexpr const char* kCfgS3Bucket = "/backup/s3Bucket";
constexpr const char* kCfgS3Prefix = "/backup/s3Prefix";
constexpr const char* kCfgS3AccessKey = "/backup/s3AccessKeyId";
constexpr const char* kCfgS3SecretEnc = "/backup/s3SecretKeyEnc";
constexpr const char* kCfgS3ForcePath = "/backup/s3ForcePathStyle";
constexpr const char* kCfgPassphraseEnc = "/backup/encryptionPassphraseEnc";
constexpr const char* kCfgLastAt = "/backup/lastBackupAtIso";
constexpr const char* kCfgLastStatus = "/backup/lastBackupStatus";
constexpr const char* kCfgLastFile = "/backup/lastBackupFile";
constexpr const char* kCfgLastSyncedAt = "/backup/lastSyncedAtIso";
constexpr const char* kCfgLastSyncedSnapshotId = "/backup/lastSyncedSnapshotId";
constexpr const char* kCfgLastSyncedConfigSha = "/backup/lastSyncedConfigSha256";

constexpr const char* kCfgScopeIncludeSettings = "/backup/scope/includeSettings";
constexpr const char* kCfgScopeIncludeGestureScripts = "/backup/scope/includeGestureScripts";
constexpr const char* kCfgScopeIncludeTodo = "/backup/scope/includeTodo";
constexpr const char* kCfgScopeIncludeClipboard = "/backup/scope/includeClipboard";
constexpr const char* kCfgScopeIncludeApiSecrets = "/backup/scope/includeApiSecrets";
constexpr const char* kCfgScopePreserveLocalPaths = "/backup/scope/preserveMachineLocalPaths";
constexpr const char* kCfgScopeClipboardText = "/backup/scope/clipboardText";
constexpr const char* kCfgScopeClipboardColor = "/backup/scope/clipboardColor";
constexpr const char* kCfgScopeClipboardImage = "/backup/scope/clipboardImage";
constexpr const char* kCfgScopeClipboardFile = "/backup/scope/clipboardFile";
constexpr const char* kCfgScopeClipboardMaxImageKb = "/backup/scope/clipboardMaxImageKb";
constexpr const char* kCfgScopeClipboardMaxTotalImageMb = "/backup/scope/clipboardMaxTotalImageMb";
constexpr const char* kCfgScopeClipboardMaxItems = "/backup/scope/clipboardMaxItems";

constexpr const char* kTodoDefaultListTasks = "tasks";
constexpr size_t kMaxAuxJsonFileBytes = 8u * 1024u * 1024u;  // 单个附属 JSON 文件最大 8 MB 防 OOM

std::string currentUtcIsoString() {
    SYSTEMTIME st{};
    GetSystemTime(&st);
    char buf[32]{};
    std::snprintf(buf, sizeof(buf), "%04u-%02u-%02uT%02u:%02u:%02uZ",
                  static_cast<unsigned>(st.wYear),
                  static_cast<unsigned>(st.wMonth),
                  static_cast<unsigned>(st.wDay),
                  static_cast<unsigned>(st.wHour),
                  static_cast<unsigned>(st.wMinute),
                  static_cast<unsigned>(st.wSecond));
    return std::string(buf);
}

std::string currentLocalStampCompact() {
    SYSTEMTIME st{};
    GetLocalTime(&st);
    char buf[32]{};
    std::snprintf(buf, sizeof(buf), "%04u%02u%02u-%02u%02u%02u",
                  static_cast<unsigned>(st.wYear),
                  static_cast<unsigned>(st.wMonth),
                  static_cast<unsigned>(st.wDay),
                  static_cast<unsigned>(st.wHour),
                  static_cast<unsigned>(st.wMinute),
                  static_cast<unsigned>(st.wSecond));
    return std::string(buf);
}

std::string getLocalMachineNameUtf8() {
    wchar_t buf[MAX_COMPUTERNAME_LENGTH + 1]{};
    DWORD len = static_cast<DWORD>(std::size(buf));
    if (GetComputerNameW(buf, &len) && len > 0) {
        return WinUtils::wstringToUtf8(std::wstring(buf, len));
    }
    return "WindowsPC";
}

std::wstring getEnvVarW(const wchar_t* name) {
    wchar_t buf[MAX_PATH * 2]{};
    const DWORD len = GetEnvironmentVariableW(name, buf, static_cast<DWORD>(std::size(buf)));
    if (len == 0 || len >= std::size(buf)) return {};
    return std::wstring(buf, len);
}

std::string decryptStoredSecret(const std::string& stored) {
    if (stored.empty()) return {};
    std::string plain;
    if (BackupCrypto::dpapiUnprotectUtf8(stored, plain)) {
        return plain;
    }
    return {};
}

bool storeEncryptedSecret(const char* key, const std::string& plaintext) {
    auto& cfg = ConfigManager::instance();
    if (plaintext.empty()) {
        cfg.set(key, std::string{});
        return true;
    }
    std::string enc;
    if (!BackupCrypto::dpapiProtectUtf8(plaintext, enc)) {
        return false;
    }
    cfg.set(key, enc);
    return true;
}

bool atomicWriteUtf8File(const std::filesystem::path& target, const std::string& content) {
    std::error_code ec;
    if (target.has_parent_path()) {
        std::filesystem::create_directories(target.parent_path(), ec);
    }
    const std::filesystem::path tmp = target.wstring() + L".tmp";
    {
        std::ofstream ofs(tmp, std::ios::binary | std::ios::trunc);
        if (!ofs) return false;
        ofs.write(content.data(), static_cast<std::streamsize>(content.size()));
        if (!ofs.good()) return false;
    }
    std::filesystem::rename(tmp, target, ec);
    if (ec) {
        std::filesystem::remove(target, ec);
        ec.clear();
        std::filesystem::rename(tmp, target, ec);
        if (ec) {
            std::filesystem::remove(tmp, ec);
            return false;
        }
    }
    return true;
}

bool endsWithLuaIgnoreCase(std::string_view name) noexcept {
    if (name.size() < 4u) return false;
    const size_t off = name.size() - 4u;
    return name[off] == '.' &&
           std::tolower(static_cast<unsigned char>(name[off + 1u])) == 'l' &&
           std::tolower(static_cast<unsigned char>(name[off + 2u])) == 'u' &&
           std::tolower(static_cast<unsigned char>(name[off + 3u])) == 'a';
}

bool hasAnyClipboardSubtype(const BackupScope& scope) noexcept {
    return scope.includeClipboard &&
           (scope.clipboardText || scope.clipboardColor || scope.clipboardImage || scope.clipboardFile);
}

bool hasAnyBackupSelection(const BackupScope& scope) noexcept {
    return scope.includeSettings ||
           scope.includeGestureScripts ||
           scope.includeTodo ||
           hasAnyClipboardSubtype(scope);
}

std::string jsonStringField(const nlohmann::json& obj, const char* key) {
    if (!obj.is_object() || !obj.contains(key) || !obj[key].is_string()) {
        return {};
    }
    return obj[key].get<std::string>();
}

nlohmann::json normalizeTodoDatabaseJson(const nlohmann::json& raw) {
    nlohmann::json db = {
        {"schema_version", 3},
        {"groups", nlohmann::json::array()},
        {"lists", nlohmann::json::array()},
        {"tasks", nlohmann::json::array()},
        {"view_prefs", nlohmann::json::object()},
        {"global_kanban_statuses", nlohmann::json::array()},
    };
    if (!raw.is_object()) {
        return db;
    }
    if (raw.contains("schema_version") && raw["schema_version"].is_number_integer()) {
        const int sv = raw["schema_version"].get<int>();
        if (sv >= 1) db["schema_version"] = sv;
    }
    if (raw.contains("groups") && raw["groups"].is_array()) {
        db["groups"] = raw["groups"];
    }
    if (raw.contains("lists") && raw["lists"].is_array()) {
        db["lists"] = raw["lists"];
    }
    if (raw.contains("tasks") && raw["tasks"].is_array()) {
        db["tasks"] = raw["tasks"];
    }
    if (raw.contains("view_prefs") && raw["view_prefs"].is_object()) {
        db["view_prefs"] = raw["view_prefs"];
    }
    if (raw.contains("global_kanban_statuses") && raw["global_kanban_statuses"].is_array()) {
        db["global_kanban_statuses"] = raw["global_kanban_statuses"];
    }
    return db;
}

void upsertByIdInArray(nlohmann::json& arr, const nlohmann::json& item) {
    if (!arr.is_array() || !item.is_object()) return;
    const std::string id = jsonStringField(item, "id");
    if (id.empty()) return;
    for (auto& existing : arr) {
        if (existing.is_object() && jsonStringField(existing, "id") == id) {
            existing = item;
            return;
        }
    }
    arr.push_back(item);
}

void eraseByIdInArray(nlohmann::json& arr, const std::string& targetId) {
    if (!arr.is_array() || targetId.empty()) return;
    nlohmann::json kept = nlohmann::json::array();
    for (auto& item : arr) {
        if (item.is_object() && jsonStringField(item, "id") == targetId) {
            continue;
        }
        kept.push_back(std::move(item));
    }
    arr = std::move(kept);
}

/// 1:1 等价重放 todo_engine::store::WalRecord 全部 9 类事务操作，确保未压实 WAL 零丢失
void applyTodoWalRecord(nlohmann::json& db, const nlohmann::json& rec) {
    if (!rec.is_object()) return;
    const std::string op = jsonStringField(rec, "op");
    if (op == "upsert_group") {
        if (rec.contains("group") && rec["group"].is_object()) {
            upsertByIdInArray(db["groups"], rec["group"]);
        }
    } else if (op == "delete_group") {
        const std::string groupId = jsonStringField(rec, "group_id");
        if (!groupId.empty()) {
            eraseByIdInArray(db["groups"], groupId);
            for (auto& listObj : db["lists"]) {
                if (listObj.is_object() && jsonStringField(listObj, "group_id") == groupId) {
                    listObj["group_id"] = "";
                }
            }
        }
    } else if (op == "upsert_list") {
        if (rec.contains("list") && rec["list"].is_object()) {
            upsertByIdInArray(db["lists"], rec["list"]);
        }
    } else if (op == "delete_list") {
        const std::string listId = jsonStringField(rec, "list_id");
        if (!listId.empty()) {
            eraseByIdInArray(db["lists"], listId);
            for (auto& taskObj : db["tasks"]) {
                if (taskObj.is_object() && jsonStringField(taskObj, "list_id") == listId) {
                    taskObj["list_id"] = kTodoDefaultListTasks;
                }
            }
        }
    } else if (op == "delete_list_with_tasks") {
        const std::string listId = jsonStringField(rec, "list_id");
        const bool deleteTasks = rec.contains("delete_tasks") && rec["delete_tasks"].is_boolean()
            ? rec["delete_tasks"].get<bool>()
            : false;
        if (!listId.empty()) {
            eraseByIdInArray(db["lists"], listId);
            if (deleteTasks) {
                nlohmann::json kept = nlohmann::json::array();
                for (auto& taskObj : db["tasks"]) {
                    if (taskObj.is_object() && jsonStringField(taskObj, "list_id") == listId) {
                        continue;
                    }
                    kept.push_back(std::move(taskObj));
                }
                db["tasks"] = std::move(kept);
            } else {
                for (auto& taskObj : db["tasks"]) {
                    if (taskObj.is_object() && jsonStringField(taskObj, "list_id") == listId) {
                        taskObj["list_id"] = kTodoDefaultListTasks;
                    }
                }
            }
        }
    } else if (op == "upsert_task") {
        if (rec.contains("task") && rec["task"].is_object()) {
            upsertByIdInArray(db["tasks"], rec["task"]);
        }
    } else if (op == "delete_task") {
        const std::string taskId = jsonStringField(rec, "task_id");
        if (!taskId.empty()) {
            eraseByIdInArray(db["tasks"], taskId);
        }
    } else if (op == "upsert_view_pref") {
        const std::string viewId = jsonStringField(rec, "view_id");
        if (!viewId.empty() && rec.contains("pref") && rec["pref"].is_object()) {
            db["view_prefs"][viewId] = rec["pref"];
        }
    } else if (op == "upsert_board_statuses") {
        const std::string boardId = jsonStringField(rec, "board_id");
        if (rec.contains("statuses") && rec["statuses"].is_array()) {
            if (boardId.empty()) {
                db["global_kanban_statuses"] = rec["statuses"];
            } else {
                for (auto& listObj : db["lists"]) {
                    if (listObj.is_object() && jsonStringField(listObj, "id") == boardId) {
                        listObj["kanban_statuses"] = rec["statuses"];
                        break;
                    }
                }
            }
        }
    } else if (op == "replace_all") {
        if (rec.contains("db") && rec["db"].is_object()) {
            db = normalizeTodoDatabaseJson(rec["db"]);
        }
    }
}

bool looksLikeLegacyConfigJson(const nlohmann::json& obj) {
    if (!obj.is_object() || obj.empty()) return false;
    if (obj.contains("format") || obj.contains("payload")) return false;
    static constexpr std::array<const char*, 29> kKnownConfigRoots = {
        "general", "appearance", "hotkeys", "gesture", "gestures",
        "clipboard", "search", "screenshot", "capture", "ocr",
        "recording", "plugins", "windowKit", "actions", "actionFlows",
        "workflows", "translate", "textExpander", "keyboardRemapper", "remapper",
        "quickLook", "tray", "spotlight", "keycast", "todo",
        "mouse", "window", "shortcuts", "backup"
    };
    for (const char* key : kKnownConfigRoots) {
        if (obj.contains(key)) {
            return true;
        }
    }
    return false;
}

int countWorkflowsInConfig(const nlohmann::json& cfgJson) noexcept {
    if (!cfgJson.is_object() || !cfgJson.contains("workflows") || !cfgJson["workflows"].is_object()) {
        return 0;
    }
    const auto& wf = cfgJson["workflows"];
    if (wf.contains("items") && wf["items"].is_array()) {
        return static_cast<int>(wf["items"].size());
    }
    return 0;
}

int countTextExpanderRulesPayload(const nlohmann::json& rulesJson) noexcept {
    if (rulesJson.is_array()) {
        return static_cast<int>(rulesJson.size());
    }
    if (rulesJson.is_object() && rulesJson.contains("rules") && rulesJson["rules"].is_array()) {
        return static_cast<int>(rulesJson["rules"].size());
    }
    return 0;
}

int countTranslateListPayload(const nlohmann::json& doc) noexcept {
    if (doc.is_array()) {
        return static_cast<int>(doc.size());
    }
    if (!doc.is_object()) {
        return 0;
    }
    for (const char* field : {"items", "history", "entries"}) {
        if (doc.contains(field) && doc[field].is_array()) {
            return static_cast<int>(doc[field].size());
        }
    }
    return 0;
}

bool tryReadOptionalJsonFile(const std::filesystem::path& filePath, nlohmann::json& outJson) {
    outJson = nullptr;
    std::error_code ec;
    if (filePath.empty() || !std::filesystem::is_regular_file(filePath, ec) || ec) {
        return false;
    }
    const auto sz = std::filesystem::file_size(filePath, ec);
    if (ec || sz == 0 || sz > kMaxAuxJsonFileBytes) {
        return false;
    }
    std::ifstream ifs(filePath, std::ios::binary);
    if (!ifs) {
        return false;
    }
    nlohmann::json parsed = nlohmann::json::parse(ifs, nullptr, false);
    if (parsed.is_discarded() || (!parsed.is_object() && !parsed.is_array())) {
        return false;
    }
    outJson = std::move(parsed);
    return true;
}

bool restoreAuxiliaryJsonFileAtomically(
    const std::filesystem::path& targetFile,
    const char* preRestorePrefix,
    const nlohmann::json& payloadJson,
    std::string* outPreRestorePath) {
    std::error_code ec;
    if (std::filesystem::is_regular_file(targetFile, ec) && !ec) {
        const std::filesystem::path preRestore =
            targetFile.parent_path() /
            WinUtils::utf8ToWstring(
                std::string(preRestorePrefix) + currentLocalStampCompact() + ".json");
        std::filesystem::copy_file(
            targetFile, preRestore, std::filesystem::copy_options::overwrite_existing, ec);
        if (!ec && outPreRestorePath) {
            *outPreRestorePath = WinUtils::wstringToUtf8(preRestore.wstring());
        }
    }
    return atomicWriteUtf8File(targetFile, payloadJson.dump(2));
}

ClipboardBackupCounts countClipboardPayload(const nlohmann::json& clipJson) {
    ClipboardBackupCounts counts{};
    if (!clipJson.is_object()) return counts;
    if (clipJson.contains("entries") && clipJson["entries"].is_array()) {
        for (const auto& entry : clipJson["entries"]) {
            if (!entry.is_object()) continue;
            const std::string k = jsonStringField(entry, "kind");
            if (k == "text") ++counts.text;
            else if (k == "color") ++counts.color;
            else if (k == "image") ++counts.image;
            else if (k == "files" || k == "file") ++counts.file;
        }
    }
    if (clipJson.contains("counts") && clipJson["counts"].is_object()) {
        const auto& c = clipJson["counts"];
        if (c.contains("skippedImages") && c["skippedImages"].is_number_integer()) {
            counts.skippedImages = std::max(0, c["skippedImages"].get<int>());
        }
    }
    return counts;
}

bool readFileBoundedUtf8(
    const std::filesystem::path& filePath,
    size_t maxBytes,
    std::string& outBytes,
    std::string& outError) {
    outBytes.clear();
    outError.clear();
    std::error_code ec;
    if (!std::filesystem::is_regular_file(filePath, ec)) {
        outError = "file_not_found";
        return false;
    }
    const auto sz = std::filesystem::file_size(filePath, ec);
    if (ec || sz == 0 || sz > maxBytes) {
        outError = (sz > maxBytes) ? "payload_too_large" : "snapshot_invalid_size";
        return false;
    }
    std::ifstream ifs(filePath, std::ios::binary);
    if (!ifs) {
        outError = "file_read_failed";
        return false;
    }
    outBytes.assign(std::istreambuf_iterator<char>(ifs), std::istreambuf_iterator<char>());
    if (outBytes.empty()) {
        outError = "file_read_failed";
        return false;
    }
    return true;
}

bool serializePackageBytes(
    const nlohmann::json& fullConfigJson,
    const std::filesystem::path& dataDir,
    const BackupScope& rawScope,
    bool encrypt,
    const std::string& passphraseUtf8,
    const ClipboardBackupProvider* clipboardProvider,
    std::string& outWireBytes,
    BackupPackageSummary& outSummary,
    std::string& outError) {
    outWireBytes.clear();
    outSummary = {};
    outError.clear();

    const BackupScope scope = ConfigBackupService::sanitizeScope(rawScope);
    if (!hasAnyBackupSelection(scope)) {
        outError = "empty_backup_scope";
        return false;
    }
    if (encrypt && passphraseUtf8.empty()) {
        outError = "empty_passphrase";
        return false;
    }

    std::string clipErr;
    const bool allowPortableSecrets = encrypt && scope.includeApiSecrets;
    const nlohmann::json envelopeDoc = ConfigBackupService::buildSnapshotEnvelope(
        fullConfigJson, dataDir, scope, clipboardProvider, &clipErr, allowPortableSecrets);
    if (!clipErr.empty() && clipboardProvider && clipboardProvider->exportSnapshot) {
        outError = clipErr;
        return false;
    }

    std::string plainWire = envelopeDoc.dump(2);
    if (plainWire.size() > kMaxBackupPayloadBytes) {
        outError = "payload_too_large";
        return false;
    }

    // 通过权威解包统计填充摘要（单一事实源）
    std::string inspectErr;
    (void)ConfigBackupService::inspectPackageBytes(plainWire, "", outSummary, inspectErr);
    outSummary.encrypted = encrypt;

    if (encrypt) {
        std::string encryptedEnv;
        if (!BackupCrypto::encryptEnvelope(plainWire, passphraseUtf8, encryptedEnv, outError)) {
            return false;
        }
        if (encryptedEnv.size() > kMaxBackupWireBytes) {
            outError = "payload_too_large";
            return false;
        }
        outWireBytes = std::move(encryptedEnv);
    } else {
        outWireBytes = std::move(plainWire);
    }
    return true;
}

bool restoreTodoDatabaseAtomically(
    const std::filesystem::path& dataDir,
    const nlohmann::json& todoDbJson,
    const TodoReloadCallback* todoReloadCallback,
    std::string& outPreRestorePath,
    int& outRestoredTaskCount,
    std::string& outError) {
    outPreRestorePath.clear();
    outRestoredTaskCount = 0;
    outError.clear();

    if (dataDir.empty() || !todoDbJson.is_object()) {
        outError = "invalid_todo_payload";
        return false;
    }

    const std::filesystem::path todoDir = dataDir / L"todo";
    const std::filesystem::path snapshotPath = todoDir / L"todo.db.json";
    const std::filesystem::path walPath = todoDir / L"todo.wal.jsonl";
    std::error_code ec;
    std::filesystem::create_directories(todoDir, ec);

    // 恢复前强制留存包含未压实 WAL 的完整旧库保险快照
    nlohmann::json existingCompacted;
    if (ConfigBackupService::loadCompactedTodoDatabase(dataDir, existingCompacted)) {
        const std::filesystem::path preRestoreTodo =
            todoDir / WinUtils::utf8ToWstring(
                std::string(kPreRestoreTodoFilePrefix) + currentLocalStampCompact() + ".json");
        if (atomicWriteUtf8File(preRestoreTodo, existingCompacted.dump(2))) {
            outPreRestorePath = WinUtils::wstringToUtf8(preRestoreTodo.wstring());
        }
    }

    const nlohmann::json normalized = normalizeTodoDatabaseJson(todoDbJson);
    if (!atomicWriteUtf8File(snapshotPath, normalized.dump(2))) {
        outError = "write_todo_failed";
        return false;
    }
    // 清空旧 WAL 防止残留旧事务重放覆盖刚恢复的新库
    if (!atomicWriteUtf8File(walPath, "")) {
        outError = "clear_todo_wal_failed";
        return false;
    }

    if (normalized.contains("tasks") && normalized["tasks"].is_array()) {
        outRestoredTaskCount = static_cast<int>(normalized["tasks"].size());
    }

    if (todoReloadCallback && todoReloadCallback->onTodoRestored) {
        try {
            todoReloadCallback->onTodoRestored();
        } catch (...) {
            LOG_WARN("ConfigBackupService: onTodoRestored callback threw an exception");
        }
    }
    return true;
}

bool applyExtractedPackage(
    const ExtractedBackupPackage& pkg,
    const BackupScope& rawRestoreScope,
    const std::filesystem::path& targetConfigFile,
    const std::filesystem::path& dataDir,
    const nlohmann::json& currentLocalBackupSubtree,
    const ClipboardBackupProvider* clipboardProvider,
    const TodoReloadCallback* todoReloadCallback,
    BackupOperationResult& res) {
    const BackupScope scope = ConfigBackupService::sanitizeScope(rawRestoreScope);
    bool appliedAny = false;

    // 1. 还原配置 (config.json)
    if (scope.includeSettings && pkg.summary.hasSettings && pkg.configJson.is_object()) {
        std::error_code ec;
        nlohmann::json localConfig = nlohmann::json::object();
        if (std::filesystem::is_regular_file(targetConfigFile, ec)) {
            std::ifstream localIfs(targetConfigFile, std::ios::binary);
            if (localIfs) {
                nlohmann::json parsedLocal = nlohmann::json::parse(localIfs, nullptr, false);
                if (parsedLocal.is_object()) {
                    localConfig = std::move(parsedLocal);
                }
            }
            const std::filesystem::path preRestore =
                targetConfigFile.parent_path() /
                WinUtils::utf8ToWstring(
                    std::string(kPreRestoreFilePrefix) + currentLocalStampCompact() + ".json");
            std::filesystem::copy_file(
                targetConfigFile, preRestore, std::filesystem::copy_options::overwrite_existing, ec);
            if (!ec) {
                res.preRestoreBackupPath = WinUtils::wstringToUtf8(preRestore.wstring());
            }
        }

        ConfigMergeOptions mergeOpts{};
        mergeOpts.preserveMachineLocalPaths = scope.preserveMachineLocalPaths;
        mergeOpts.applyPortableApiSecrets = scope.includeApiSecrets && pkg.summary.encrypted;
        const ConfigMergeResult mergeRes = BackupMergeCompat::mergeRestoredConfigJson(
            localConfig,
            pkg.configJson,
            currentLocalBackupSubtree,
            pkg.portableSecretsJson,
            mergeOpts);
        res.restoredApiSecrets = mergeRes.restoredApiSecrets;

        if (!atomicWriteUtf8File(targetConfigFile, mergeRes.mergedConfig.dump(2))) {
            res.errorCode = "write_config_failed";
            res.message = "Failed to write restored config.json";
            return false;
        }
        appliedAny = true;
    }

    // 1b. 随基础设置原子还原文本扩展器短语库与翻译历史/生词本（旧包缺省字段静默跳过，绝不覆盖现有文件）
    if (scope.includeSettings && !dataDir.empty()) {
        if (pkg.textExpanderRulesJson.is_object() || pkg.textExpanderRulesJson.is_array()) {
            const std::filesystem::path teFile = dataDir / L"config" / L"text_expander_rules.json";
            if (!restoreAuxiliaryJsonFileAtomically(
                    teFile,
                    kPreRestoreTextExpanderFilePrefix,
                    pkg.textExpanderRulesJson,
                    &res.preRestoreTextExpanderBackupPath)) {
                res.errorCode = "write_text_expander_rules_failed";
                res.message = "Failed to write restored text_expander_rules.json";
                return false;
            }
            res.restoredTextExpanderRules = pkg.summary.textExpanderRuleCount;
            appliedAny = true;
        }
        if (pkg.translateHistoryJson.is_object() || pkg.translateHistoryJson.is_array()) {
            const std::filesystem::path trHistFile = dataDir / L"translate" / L"history.json";
            if (!restoreAuxiliaryJsonFileAtomically(
                    trHistFile,
                    kPreRestoreTranslateHistoryFilePrefix,
                    pkg.translateHistoryJson,
                    &res.preRestoreTranslateHistoryBackupPath)) {
                res.errorCode = "write_translate_history_failed";
                res.message = "Failed to write restored translate/history.json";
                return false;
            }
            res.restoredTranslateHistory = pkg.summary.translateHistoryCount;
            appliedAny = true;
        }
        if (pkg.translateVocabJson.is_object() || pkg.translateVocabJson.is_array()) {
            const std::filesystem::path trVocabFile = dataDir / L"translate" / L"vocab.json";
            if (!restoreAuxiliaryJsonFileAtomically(
                    trVocabFile,
                    kPreRestoreTranslateVocabFilePrefix,
                    pkg.translateVocabJson,
                    nullptr)) {
                res.errorCode = "write_translate_vocab_failed";
                res.message = "Failed to write restored translate/vocab.json";
                return false;
            }
            res.restoredTranslateVocab = pkg.summary.translateVocabCount;
            appliedAny = true;
        }
    }

    // 2. 还原自定义 Lua 手势脚本
    if (scope.includeGestureScripts && pkg.customScriptsJson.is_object() &&
        !pkg.customScriptsJson.empty() && !dataDir.empty()) {
        std::error_code ec;
        const std::filesystem::path scriptsDir = dataDir / L"gestures" / L"scripts";
        std::filesystem::create_directories(scriptsDir, ec);
        for (auto it = pkg.customScriptsJson.begin(); it != pkg.customScriptsJson.end(); ++it) {
            if (!it.value().is_string() ||
                !isSafeBackupFileName(it.key()) ||
                !endsWithLuaIgnoreCase(it.key())) {
                continue;
            }
            if (atomicWriteUtf8File(
                    scriptsDir / WinUtils::utf8ToWstring(it.key()),
                    it.value().get<std::string>())) {
                ++res.restoredGestureScripts;
                appliedAny = true;
            }
        }
    }

    // 3. 还原 To Do 待办数据库
    if (scope.includeTodo && pkg.summary.hasTodo && pkg.todoDbJson.is_object() && !dataDir.empty()) {
        std::string todoErr;
        if (!restoreTodoDatabaseAtomically(
                dataDir,
                pkg.todoDbJson,
                todoReloadCallback,
                res.preRestoreTodoBackupPath,
                res.restoredTodoTasks,
                todoErr)) {
            res.errorCode = todoErr;
            res.message = "Failed to restore todo database";
            return false;
        }
        appliedAny = true;
    }

    // 4. 还原剪贴板历史（按用户选择的类型过滤 + 幂等去重合并）
    if (hasAnyClipboardSubtype(scope) && pkg.summary.hasClipboard && pkg.clipboardJson.is_object()) {
        if (!clipboardProvider || !clipboardProvider->importSnapshot) {
            if (!appliedAny) {
                res.errorCode = "clipboard_provider_unavailable";
                res.message = "Clipboard backup provider is not registered";
                return false;
            }
            LOG_WARN("ConfigBackupService: clipboard provider unavailable during restore");
        } else {
            int importedCount = 0;
            std::string clipErr;
            if (!clipboardProvider->importSnapshot(scope, pkg.clipboardJson, importedCount, clipErr)) {
                res.errorCode = clipErr.empty() ? "clipboard_import_failed" : clipErr;
                res.message = res.errorCode;
                return false;
            }
            res.restoredClipboardItems = importedCount;
            appliedAny = true;
        }
    }

    if (!appliedAny) {
        res.errorCode = "empty_restore_scope";
        res.message = "Selected restore scope does not match any module present in package";
        return false;
    }

    res.hasSummary = true;
    res.summary = pkg.summary;
    return true;
}

}  // namespace

ConfigBackupService::ConfigBackupService() = default;
ConfigBackupService::~ConfigBackupService() = default;

ConfigBackupService& ConfigBackupService::instance() {
    static ConfigBackupService svc;
    return svc;
}

std::string ConfigBackupService::providerToString(BackupProviderType provider) {
    switch (provider) {
        case BackupProviderType::Folder: return "folder";
        case BackupProviderType::WebDav: return "webdav";
        case BackupProviderType::S3:     return "s3";
        case BackupProviderType::None:
        default:                         return "none";
    }
}

BackupProviderType ConfigBackupService::providerFromString(std::string_view value) {
    if (value == "folder") return BackupProviderType::Folder;
    if (value == "webdav") return BackupProviderType::WebDav;
    if (value == "s3") return BackupProviderType::S3;
    return BackupProviderType::None;
}

BackupScope ConfigBackupService::sanitizeScope(const BackupScope& raw) {
    BackupScope out = raw;
    out.clipboardMaxImageKb = std::clamp(
        out.clipboardMaxImageKb, kMinClipboardMaxImageKb, kMaxClipboardMaxImageKb);
    out.clipboardMaxTotalImageMb = std::clamp(
        out.clipboardMaxTotalImageMb, kMinClipboardMaxTotalImageMb, kMaxClipboardMaxTotalImageMb);
    out.clipboardMaxItems = std::clamp(
        out.clipboardMaxItems, kMinClipboardMaxItems, kMaxClipboardMaxItems);
    return out;
}

void ConfigBackupService::setClipboardBackupProvider(ClipboardBackupProvider provider) {
    std::lock_guard<std::mutex> lock(m_providerMutex);
    m_clipboardProvider = std::move(provider);
}

ClipboardBackupProvider ConfigBackupService::getClipboardBackupProvider() const {
    std::lock_guard<std::mutex> lock(m_providerMutex);
    return m_clipboardProvider;
}

void ConfigBackupService::setTodoReloadCallback(TodoReloadCallback callback) {
    std::lock_guard<std::mutex> lock(m_providerMutex);
    m_todoReloadCallback = std::move(callback);
}

TodoReloadCallback ConfigBackupService::getTodoReloadCallback() const {
    std::lock_guard<std::mutex> lock(m_providerMutex);
    return m_todoReloadCallback;
}

void ConfigBackupService::setPostConfigSyncCallback(PostConfigSyncCallback callback) {
    std::lock_guard<std::mutex> lock(m_providerMutex);
    m_postConfigSyncCallback = std::move(callback);
}

PostConfigSyncCallback ConfigBackupService::getPostConfigSyncCallback() const {
    std::lock_guard<std::mutex> lock(m_providerMutex);
    return m_postConfigSyncCallback;
}

void ConfigBackupService::notifyPostConfigSync(const char* source) const {
    PostConfigSyncCallback cb = getPostConfigSyncCallback();
    if (!cb.onPostConfigSync) {
        return;
    }
    try {
        cb.onPostConfigSync(source ? source : "config_sync");
    } catch (...) {
        LOG_WARN("ConfigBackupService: onPostConfigSync callback threw an exception");
    }
}

CloudBackupSettings ConfigBackupService::getSettings() const {
    auto& cfg = ConfigManager::instance();
    CloudBackupSettings s{};
    s.enabled = cfg.get<bool>(kCfgEnabled, false);
    s.provider = providerFromString(cfg.get<std::string>(kCfgProvider, "folder"));
    if (s.provider == BackupProviderType::None) s.provider = BackupProviderType::Folder;
    s.autoBackupOnExit = cfg.get<bool>(kCfgAutoOnExit, false);
    s.keepCount = std::clamp(cfg.get<int>(kCfgKeepCount, kDefaultKeepCount), kMinKeepCount, kMaxKeepCount);
    s.encryptionEnabled = cfg.get<bool>(kCfgEncryption, false);

    BackupScope scope{};
    scope.includeSettings = cfg.get<bool>(kCfgScopeIncludeSettings, true);
    scope.includeGestureScripts = cfg.get<bool>(kCfgScopeIncludeGestureScripts, true);
    scope.includeTodo = cfg.get<bool>(kCfgScopeIncludeTodo, true);
    scope.includeClipboard = cfg.get<bool>(kCfgScopeIncludeClipboard, false);
    scope.includeApiSecrets = cfg.get<bool>(kCfgScopeIncludeApiSecrets, false);
    scope.preserveMachineLocalPaths = cfg.get<bool>(kCfgScopePreserveLocalPaths, true);
    scope.clipboardText = cfg.get<bool>(kCfgScopeClipboardText, true);
    scope.clipboardColor = cfg.get<bool>(kCfgScopeClipboardColor, true);
    scope.clipboardImage = cfg.get<bool>(kCfgScopeClipboardImage, false);
    scope.clipboardFile = cfg.get<bool>(kCfgScopeClipboardFile, false);
    scope.clipboardMaxImageKb = cfg.get<int>(kCfgScopeClipboardMaxImageKb, kDefaultClipboardMaxImageKb);
    scope.clipboardMaxTotalImageMb = cfg.get<int>(kCfgScopeClipboardMaxTotalImageMb, kDefaultClipboardMaxTotalImageMb);
    scope.clipboardMaxItems = cfg.get<int>(kCfgScopeClipboardMaxItems, kDefaultClipboardMaxItems);
    s.scope = sanitizeScope(scope);

    s.folderPath = cfg.get<std::string>(kCfgFolderPath, "");
    s.webdavUrl = cfg.get<std::string>(kCfgWebdavUrl, "");
    s.webdavUsername = cfg.get<std::string>(kCfgWebdavUser, "");
    s.hasWebdavPassword = !cfg.get<std::string>(kCfgWebdavPassEnc, "").empty();

    s.s3Endpoint = cfg.get<std::string>(kCfgS3Endpoint, "");
    s.s3Region = cfg.get<std::string>(kCfgS3Region, "auto");
    s.s3Bucket = cfg.get<std::string>(kCfgS3Bucket, "");
    s.s3Prefix = cfg.get<std::string>(kCfgS3Prefix, "tools3000-backups/");
    s.s3AccessKeyId = cfg.get<std::string>(kCfgS3AccessKey, "");
    s.s3ForcePathStyle = cfg.get<bool>(kCfgS3ForcePath, true);
    s.hasS3SecretKey = !cfg.get<std::string>(kCfgS3SecretEnc, "").empty();

    s.hasEncryptionPassphrase = !cfg.get<std::string>(kCfgPassphraseEnc, "").empty();

    s.lastBackupAtIso = cfg.get<std::string>(kCfgLastAt, "");
    s.lastBackupStatus = cfg.get<std::string>(kCfgLastStatus, "");
    s.lastBackupFile = cfg.get<std::string>(kCfgLastFile, "");
    s.lastSyncedAtIso = cfg.get<std::string>(kCfgLastSyncedAt, "");
    s.lastSyncedSnapshotId = cfg.get<std::string>(kCfgLastSyncedSnapshotId, "");
    s.lastSyncedConfigSha256 = cfg.get<std::string>(kCfgLastSyncedConfigSha, "");
    return s;
}

bool ConfigBackupService::saveSettings(
    const CloudBackupSettings& next,
    const CloudBackupSecretUpdates& secrets) {
    std::lock_guard<std::mutex> lock(m_opMutex);
    auto& cfg = ConfigManager::instance();
    const BackupScope scope = sanitizeScope(next.scope);

    cfg.set(kCfgEnabled, next.enabled);
    cfg.set(kCfgProvider, providerToString(next.provider));
    cfg.set(kCfgAutoOnExit, next.autoBackupOnExit);
    cfg.set(kCfgKeepCount, std::clamp(next.keepCount, kMinKeepCount, kMaxKeepCount));
    cfg.set(kCfgEncryption, next.encryptionEnabled);

    cfg.set(kCfgScopeIncludeSettings, scope.includeSettings);
    cfg.set(kCfgScopeIncludeGestureScripts, scope.includeGestureScripts);
    cfg.set(kCfgScopeIncludeTodo, scope.includeTodo);
    cfg.set(kCfgScopeIncludeClipboard, scope.includeClipboard);
    cfg.set(kCfgScopeIncludeApiSecrets, scope.includeApiSecrets);
    cfg.set(kCfgScopePreserveLocalPaths, scope.preserveMachineLocalPaths);
    cfg.set(kCfgScopeClipboardText, scope.clipboardText);
    cfg.set(kCfgScopeClipboardColor, scope.clipboardColor);
    cfg.set(kCfgScopeClipboardImage, scope.clipboardImage);
    cfg.set(kCfgScopeClipboardFile, scope.clipboardFile);
    cfg.set(kCfgScopeClipboardMaxImageKb, scope.clipboardMaxImageKb);
    cfg.set(kCfgScopeClipboardMaxTotalImageMb, scope.clipboardMaxTotalImageMb);
    cfg.set(kCfgScopeClipboardMaxItems, scope.clipboardMaxItems);

    cfg.set(kCfgFolderPath, next.folderPath);
    cfg.set(kCfgWebdavUrl, next.webdavUrl);
    cfg.set(kCfgWebdavUser, next.webdavUsername);
    if (secrets.updateWebdavPassword && !storeEncryptedSecret(kCfgWebdavPassEnc, secrets.webdavPassword)) {
        return false;
    }

    auto trimCopy = [](const std::string& raw) -> std::string {
        const size_t first = raw.find_first_not_of(" \t\r\n");
        if (first == std::string::npos) return {};
        return raw.substr(first, raw.find_last_not_of(" \t\r\n") - first + 1);
    };
    const std::string cleanRegion = trimCopy(next.s3Region);
    const std::string cleanPrefix = trimCopy(next.s3Prefix);
    cfg.set(kCfgS3Endpoint, trimCopy(next.s3Endpoint));
    cfg.set(kCfgS3Region, cleanRegion.empty() ? std::string("auto") : cleanRegion);
    cfg.set(kCfgS3Bucket, trimCopy(next.s3Bucket));
    cfg.set(kCfgS3Prefix, cleanPrefix.empty() ? std::string("tools3000-backups/") : cleanPrefix);
    cfg.set(kCfgS3AccessKey, trimCopy(next.s3AccessKeyId));
    cfg.set(kCfgS3ForcePath, next.s3ForcePathStyle);
    if (secrets.updateS3SecretKey && !storeEncryptedSecret(kCfgS3SecretEnc, secrets.s3SecretKey)) {
        return false;
    }
    if (secrets.updateEncryptionPassphrase &&
        !storeEncryptedSecret(kCfgPassphraseEnc, secrets.encryptionPassphrase)) {
        return false;
    }
    return cfg.flush();
}

ResolvedBackupConfig ConfigBackupService::resolveRuntimeConfig(const nlohmann::json* draftOverride) const {
    auto& cfg = ConfigManager::instance();
    ResolvedBackupConfig out{};
    out.settings = getSettings();
    out.webdavPassword = decryptStoredSecret(cfg.get<std::string>(kCfgWebdavPassEnc, ""));
    out.s3SecretKey = decryptStoredSecret(cfg.get<std::string>(kCfgS3SecretEnc, ""));
    out.encryptionPassphrase = decryptStoredSecret(cfg.get<std::string>(kCfgPassphraseEnc, ""));

    if (draftOverride && draftOverride->is_object()) {
        const auto& d = *draftOverride;
        const bool preserveEmpty =
            d.value("preserveEmptyConnectionFields", false) || d.value("fromSyncAction", false);
        auto applyDraftStr = [&](const char* key, std::string& target, bool keepNonEmptyDefault = false) {
            if (!d.contains(key) || !d[key].is_string()) return;
            const std::string val = d[key].get<std::string>();
            const bool emptyVal = (val.find_first_not_of(" \t\r\n") == std::string::npos);
            if ((preserveEmpty || keepNonEmptyDefault) && emptyVal && !target.empty()) return;
            target = val;
        };
        if (d.contains("provider") && d["provider"].is_string()) {
            out.settings.provider = providerFromString(d["provider"].get<std::string>());
        }
        if (d.contains("keepCount") && d["keepCount"].is_number_integer()) {
            out.settings.keepCount = std::clamp(d["keepCount"].get<int>(), kMinKeepCount, kMaxKeepCount);
        }
        if (d.contains("encryptionEnabled") && d["encryptionEnabled"].is_boolean()) {
            out.settings.encryptionEnabled = d["encryptionEnabled"].get<bool>();
        }
        if (d.contains("scope") && d["scope"].is_object()) {
            out.settings.scope = scopeFromJson(d["scope"], out.settings.scope);
        }
        applyDraftStr("folderPath", out.settings.folderPath);
        applyDraftStr("webdavUrl", out.settings.webdavUrl);
        applyDraftStr("webdavUsername", out.settings.webdavUsername);
        if (d.contains("webdavPassword") && d["webdavPassword"].is_string() && !d["webdavPassword"].get<std::string>().empty()) {
            out.webdavPassword = d["webdavPassword"].get<std::string>();
        }
        applyDraftStr("s3Endpoint", out.settings.s3Endpoint);
        applyDraftStr("s3Region", out.settings.s3Region, true);
        applyDraftStr("s3Bucket", out.settings.s3Bucket);
        applyDraftStr("s3Prefix", out.settings.s3Prefix, true);
        applyDraftStr("s3AccessKeyId", out.settings.s3AccessKeyId);
        if (d.contains("s3SecretKey") && d["s3SecretKey"].is_string() && !d["s3SecretKey"].get<std::string>().empty()) {
            out.s3SecretKey = d["s3SecretKey"].get<std::string>();
        }
        if (d.contains("s3ForcePathStyle") && d["s3ForcePathStyle"].is_boolean()) {
            out.settings.s3ForcePathStyle = d["s3ForcePathStyle"].get<bool>();
        }
        if (d.contains("encryptionPassphrase") && d["encryptionPassphrase"].is_string() &&
            !d["encryptionPassphrase"].get<std::string>().empty()) {
            out.encryptionPassphrase = d["encryptionPassphrase"].get<std::string>();
        }
    }
    return out;
}

std::vector<DetectedSyncFolder> ConfigBackupService::detectLocalSyncFolders() {
    const std::wstring userProfile = getEnvVarW(L"USERPROFILE");
    const std::wstring localAppData = getEnvVarW(L"LOCALAPPDATA");
    const std::wstring oneDriveEnv = getEnvVarW(L"OneDrive");
    const std::wstring oneDriveConsumer = getEnvVarW(L"OneDriveConsumer");
    const std::wstring oneDriveCommercial = getEnvVarW(L"OneDriveCommercial");

    const std::wstring cacheKey =
        userProfile + L"|" + localAppData + L"|" + oneDriveEnv + L"|" +
        oneDriveConsumer + L"|" + oneDriveCommercial;

    static std::mutex s_detectCacheMutex;
    static std::wstring s_cachedKey;
    static std::vector<DetectedSyncFolder> s_cachedFolders;
    static ULONGLONG s_cachedTickMs = 0;
    constexpr ULONGLONG kDetectCacheTtlMs = 600'000ull;  // 10 分钟内复用探测结果，避免打开设置页重复触碰磁盘

    const ULONGLONG nowTick = GetTickCount64();
    {
        std::lock_guard<std::mutex> lock(s_detectCacheMutex);
        if (s_cachedTickMs != 0 &&
            s_cachedKey == cacheKey &&
            nowTick >= s_cachedTickMs &&
            (nowTick - s_cachedTickMs) < kDetectCacheTtlMs) {
            return s_cachedFolders;
        }
    }

    std::vector<DetectedSyncFolder> out;
    std::unordered_set<std::string> seenPaths;
    std::error_code ec;

    auto tryAdd = [&](const std::string& id, const std::string& label, const std::filesystem::path& baseDir) {
        if (baseDir.empty() || !std::filesystem::is_directory(baseDir, ec)) return;
        const std::filesystem::path target = baseDir / L"Tools3000Backups";
        std::string utf8 = WinUtils::wstringToUtf8(target.wstring());
        std::string lower = utf8;
        std::transform(lower.begin(), lower.end(), lower.begin(), [](unsigned char c) {
            return static_cast<char>(std::tolower(c));
        });
        if (seenPaths.insert(lower).second) {
            out.push_back({id, label, std::move(utf8)});
        }
    };

    const std::filesystem::path home(userProfile);

    // 1. Microsoft OneDrive
    for (const auto& val : {oneDriveEnv, oneDriveConsumer, oneDriveCommercial}) {
        if (!val.empty()) {
            tryAdd("onedrive", "Microsoft OneDrive", std::filesystem::path(val));
        }
    }
    if (!home.empty()) {
        tryAdd("onedrive", "Microsoft OneDrive", home / L"OneDrive");
    }

    // 2. Google Drive（桌面客户端虚拟盘或个人目录）
    if (!home.empty()) {
        tryAdd("google-drive", "Google Drive", home / L"Google Drive");
        tryAdd("google-drive", "Google Drive", home / L"My Drive");
    }
    // 仅在本机存在 Google Drive for Desktop 元数据目录时才探测 G:..Z: 挂载盘，
    // 防止未安装 Google Drive 的用户在打开设置页时唤醒休眠中的机械硬盘或触发断连盘符卡顿。
    const bool hasGoogleDriveFs =
        !localAppData.empty() &&
        std::filesystem::is_directory(std::filesystem::path(localAppData) / L"Google" / L"DriveFS", ec);
    if (hasGoogleDriveFs) {
        const DWORD logicalMask = GetLogicalDrives();
        for (wchar_t drive = L'G'; drive <= L'Z'; ++drive) {
            if ((logicalMask & (1u << (drive - L'A'))) == 0) continue;
            const std::wstring root = std::wstring(1, drive) + L":\\";
            if (GetDriveTypeW(root.c_str()) != DRIVE_FIXED) continue;
            for (const wchar_t* sub : {L"My Drive", L"我的云端硬盘", L"我的雲端硬碟"}) {
                const std::filesystem::path p = std::filesystem::path(root) / sub;
                if (std::filesystem::is_directory(p, ec)) {
                    tryAdd("google-drive", "Google Drive", p);
                    break;
                }
            }
        }
    }

    // 3. Dropbox / iCloud Drive / 坚果云
    if (!home.empty()) {
        tryAdd("dropbox", "Dropbox", home / L"Dropbox");
        tryAdd("icloud", "iCloud Drive", home / L"iCloudDrive");
        tryAdd("nutstore", "Nutstore", home / L"Nutstore");
    }

    {
        std::lock_guard<std::mutex> lock(s_detectCacheMutex);
        s_cachedKey = cacheKey;
        s_cachedFolders = out;
        s_cachedTickMs = GetTickCount64();
    }
    return out;
}

bool ConfigBackupService::loadCompactedTodoDatabase(
    const std::filesystem::path& dataDir,
    nlohmann::json& outTodoDb) {
    outTodoDb = nlohmann::json::object();
    if (dataDir.empty()) return false;

    const std::filesystem::path todoDir = dataDir / L"todo";
    const std::filesystem::path snapshotPath = todoDir / L"todo.db.json";
    const std::filesystem::path walPath = todoDir / L"todo.wal.jsonl";

    std::error_code ec;
    const bool hasSnapshot = std::filesystem::is_regular_file(snapshotPath, ec);
    ec.clear();
    const bool hasWal = std::filesystem::is_regular_file(walPath, ec) &&
                        std::filesystem::file_size(walPath, ec) > 0;
    if (!hasSnapshot && !hasWal) {
        return false;
    }

    nlohmann::json db = normalizeTodoDatabaseJson(nlohmann::json::object());
    if (hasSnapshot) {
        std::ifstream ifs(snapshotPath, std::ios::binary);
        if (ifs) {
            nlohmann::json parsed = nlohmann::json::parse(ifs, nullptr, false);
            if (parsed.is_object()) {
                db = normalizeTodoDatabaseJson(parsed);
            }
        }
    }

    if (hasWal) {
        std::ifstream wal(walPath, std::ios::binary);
        std::string line;
        while (std::getline(wal, line)) {
            if (line.empty()) continue;
            nlohmann::json rec = nlohmann::json::parse(line, nullptr, false);
            if (!rec.is_object()) continue;
            applyTodoWalRecord(db, rec);
        }
    }

    outTodoDb = std::move(db);
    return true;
}

nlohmann::json ConfigBackupService::buildSnapshotEnvelope(
    const nlohmann::json& fullConfigJson,
    const std::filesystem::path& dataDir) {
    return buildSnapshotEnvelope(fullConfigJson, dataDir, BackupScope{}, nullptr, nullptr);
}

nlohmann::json ConfigBackupService::buildSnapshotEnvelope(
    const nlohmann::json& fullConfigJson,
    const std::filesystem::path& dataDir,
    const BackupScope& rawScope,
    const ClipboardBackupProvider* clipboardProvider,
    std::string* outClipboardWarning,
    bool allowPortableApiSecrets) {
    if (outClipboardWarning) outClipboardWarning->clear();
    const BackupScope scope = sanitizeScope(rawScope);

    nlohmann::json payload = nlohmann::json::object();
    bool hasSettings = false;
    int apiSecretCount = 0;
    int workflowCount = 0;
    int textExpanderRuleCount = 0;
    int translateHistoryCount = 0;
    int translateVocabCount = 0;
    int gestureScriptCount = 0;
    bool hasTodo = false;
    int todoTaskCount = 0;
    int todoListCount = 0;
    int todoGroupCount = 0;
    bool hasClipboard = false;
    ClipboardBackupCounts clipCounts{};
    std::string contentFingerprint;

    // 1. 基础设置（强制剥离 /backup、/update 与本机绑定 DPAPI 密文；开启端到端加密且勾选时提取可移植大模型密钥）
    if (scope.includeSettings) {
        nlohmann::json sanitizedConfig = fullConfigJson.is_object() ? fullConfigJson : nlohmann::json::object();
        sanitizedConfig.erase("backup");
        sanitizedConfig.erase("update");
        contentFingerprint = BackupMergeCompat::computeNormalizedConfigFingerprint(sanitizedConfig);
        nlohmann::json portableSecrets;
        apiSecretCount = BackupMergeCompat::sanitizeAndExtractApiSecrets(
            sanitizedConfig,
            allowPortableApiSecrets && scope.includeApiSecrets,
            portableSecrets);
        if (apiSecretCount > 0 && portableSecrets.is_object() && !portableSecrets.empty()) {
            payload["portableSecrets"] = std::move(portableSecrets);
        }
        workflowCount = countWorkflowsInConfig(sanitizedConfig);
        payload["config"] = std::move(sanitizedConfig);
        hasSettings = true;

        if (!dataDir.empty()) {
            nlohmann::json teRulesJson;
            if (tryReadOptionalJsonFile(dataDir / L"config" / L"text_expander_rules.json", teRulesJson)) {
                textExpanderRuleCount = countTextExpanderRulesPayload(teRulesJson);
                payload["textExpanderRules"] = std::move(teRulesJson);
            }
            nlohmann::json trHistJson;
            if (tryReadOptionalJsonFile(dataDir / L"translate" / L"history.json", trHistJson)) {
                translateHistoryCount = countTranslateListPayload(trHistJson);
                payload["translateHistory"] = std::move(trHistJson);
            }
            nlohmann::json trVocabJson;
            if (tryReadOptionalJsonFile(dataDir / L"translate" / L"vocab.json", trVocabJson)) {
                translateVocabCount = countTranslateListPayload(trVocabJson);
                payload["translateVocab"] = std::move(trVocabJson);
            }
        }
    }

    // 2. 自定义手势 Lua 脚本 (gestures/scripts/*.lua)
    if (scope.includeGestureScripts) {
        nlohmann::json customScripts = nlohmann::json::object();
        std::error_code ec;
        if (!dataDir.empty()) {
            const std::filesystem::path scriptsDir = dataDir / L"gestures" / L"scripts";
            if (std::filesystem::is_directory(scriptsDir, ec)) {
                for (const auto& entry : std::filesystem::directory_iterator(scriptsDir, ec)) {
                    if (ec || !entry.is_regular_file(ec)) continue;
                    const std::wstring ext = entry.path().extension().wstring();
                    if (_wcsicmp(ext.c_str(), L".lua") != 0) continue;
                    const auto fsz = entry.file_size(ec);
                    if (ec || fsz > 256u * 1024u) continue;
                    std::ifstream ifs(entry.path(), std::ios::binary);
                    if (!ifs) continue;
                    std::string scriptText(
                        (std::istreambuf_iterator<char>(ifs)),
                        std::istreambuf_iterator<char>());
                    const std::string name = WinUtils::wstringToUtf8(entry.path().filename().wstring());
                    if (isSafeBackupFileName(name)) {
                        customScripts[name] = std::move(scriptText);
                    }
                }
            }
        }
        gestureScriptCount = static_cast<int>(customScripts.size());
        payload["customGestureScripts"] = std::move(customScripts);
    }

    // 3. To Do 待办数据库快照（自动完整重放 todo.wal.jsonl，零丢失）
    if (scope.includeTodo && !dataDir.empty()) {
        nlohmann::json todoDb;
        if (loadCompactedTodoDatabase(dataDir, todoDb)) {
            todoTaskCount = todoDb.contains("tasks") && todoDb["tasks"].is_array()
                ? static_cast<int>(todoDb["tasks"].size())
                : 0;
            todoListCount = todoDb.contains("lists") && todoDb["lists"].is_array()
                ? static_cast<int>(todoDb["lists"].size())
                : 0;
            todoGroupCount = todoDb.contains("groups") && todoDb["groups"].is_array()
                ? static_cast<int>(todoDb["groups"].size())
                : 0;
            payload["todo"] = std::move(todoDb);
            hasTodo = true;
        }
    }

    // 4. 剪贴板快照（严格 DIP：仅通过已注入的 ClipboardBackupProvider 回调导出）
    if (hasAnyClipboardSubtype(scope)) {
        if (clipboardProvider && clipboardProvider->exportSnapshot) {
            nlohmann::json clipPayload;
            std::string clipErr;
            if (clipboardProvider->exportSnapshot(scope, clipPayload, clipErr)) {
                clipCounts = countClipboardPayload(clipPayload);
                payload["clipboard"] = std::move(clipPayload);
                hasClipboard = true;
            } else if (outClipboardWarning) {
                *outClipboardWarning = clipErr.empty() ? "clipboard_export_failed" : clipErr;
            }
        } else if (outClipboardWarning) {
            *outClipboardWarning = "clipboard_provider_unavailable";
        }
    }

    const std::string canonicalPayload = payload.dump();
    const std::string checksum = BackupCrypto::sha256Hex(canonicalPayload);

    return nlohmann::json{
        {"format", kBackupFormatV2},
        {"schemaVersion", kBackupSchemaVersion},
        {"minReaderVersion", kBackupMinReaderVersion},
        {"configSchemaVersion", kConfigSchemaVersion},
        {"encrypted", false},
        {"appVersion", tools3000::version::string()},
        {"exportedAt", currentUtcIsoString()},
        {"machineName", getLocalMachineNameUtf8()},
        {"contentFingerprint", contentFingerprint},
        {"scope", scopeToJson(scope)},
        {"summary", {
            {"hasSettings", hasSettings},
            {"apiSecretCount", apiSecretCount},
            {"workflowCount", workflowCount},
            {"textExpanderRuleCount", textExpanderRuleCount},
            {"translateHistoryCount", translateHistoryCount},
            {"translateVocabCount", translateVocabCount},
            {"gestureScriptCount", gestureScriptCount},
            {"hasTodo", hasTodo},
            {"todoTaskCount", todoTaskCount},
            {"todoListCount", todoListCount},
            {"todoGroupCount", todoGroupCount},
            {"hasClipboard", hasClipboard},
            {"clipboardCounts", {
                {"text", clipCounts.text},
                {"color", clipCounts.color},
                {"image", clipCounts.image},
                {"file", clipCounts.file},
                {"skippedImages", clipCounts.skippedImages},
            }},
        }},
        {"sha256", checksum},
        {"payload", std::move(payload)},
    };
}

bool ConfigBackupService::verifyAndExtractPackage(
    const std::string& rawOrEncryptedBytes,
    const std::string& passphraseUtf8,
    ExtractedBackupPackage& outPackage,
    std::string& outError) {
    outPackage = {};
    outError.clear();

    if (rawOrEncryptedBytes.empty() || rawOrEncryptedBytes.size() > kMaxBackupWireBytes) {
        outError = rawOrEncryptedBytes.empty() ? "invalid_backup_json" : "payload_too_large";
        return false;
    }

    nlohmann::json outer;
    try {
        outer = nlohmann::json::parse(rawOrEncryptedBytes);
    } catch (...) {
        outError = "invalid_backup_json";
        return false;
    }
    if (!outer.is_object()) {
        outError = "invalid_backup_root";
        return false;
    }

    const bool wasEncrypted = outer.value("encrypted", false);
    nlohmann::json plainDoc;
    if (wasEncrypted) {
        std::string plainText;
        if (!BackupCrypto::decryptEnvelope(rawOrEncryptedBytes, passphraseUtf8, plainText, outError)) {
            return false;
        }
        try {
            plainDoc = nlohmann::json::parse(plainText);
        } catch (...) {
            outError = "invalid_decrypted_payload";
            return false;
        }
    } else {
        plainDoc = std::move(outer);
    }

    if (!plainDoc.is_object()) {
        outError = "invalid_backup_root";
        return false;
    }

    const std::string format = jsonStringField(plainDoc, "format");
    const int schemaVer = plainDoc.contains("schemaVersion") && plainDoc["schemaVersion"].is_number_integer()
        ? plainDoc["schemaVersion"].get<int>()
        : 0;

    const int minReaderVer = plainDoc.contains("minReaderVersion") && plainDoc["minReaderVersion"].is_number_integer()
        ? plainDoc["minReaderVersion"].get<int>()
        : schemaVer;

    // ── 格式 1: v2+ 统一可配置备份包 (.t3kpack / .enc.t3kpack，Additive-Only 前后向兼容) ──
    if (format == kBackupFormatV2) {
        std::string schemaErr;
        if (!BackupMergeCompat::isSupportedV2Schema(format, schemaVer, minReaderVer, schemaErr)) {
            outError = schemaErr.empty() ? "unsupported_backup_schema" : schemaErr;
            return false;
        }
        if (!plainDoc.contains("payload") || !plainDoc["payload"].is_object()) {
            outError = "unsupported_backup_schema";
            return false;
        }
        const std::string expectedSha = jsonStringField(plainDoc, "sha256");
        const std::string actualSha = BackupCrypto::sha256Hex(plainDoc["payload"].dump());
        if (expectedSha.empty() || expectedSha != actualSha) {
            outError = "checksum_mismatch";
            return false;
        }

        const auto& payload = plainDoc["payload"];
        auto& sum = outPackage.summary;
        sum.format = kBackupFormatV2;
        sum.schemaVersion = schemaVer;
        sum.minReaderVersion = minReaderVer;
        sum.configSchemaVersion = plainDoc.contains("configSchemaVersion") && plainDoc["configSchemaVersion"].is_number_integer()
            ? plainDoc["configSchemaVersion"].get<int>()
            : kConfigSchemaVersion;
        sum.encrypted = wasEncrypted;
        sum.requiresPassphrase = false;
        sum.appVersion = jsonStringField(plainDoc, "appVersion");
        sum.exportedAt = jsonStringField(plainDoc, "exportedAt");
        sum.machineName = jsonStringField(plainDoc, "machineName");
        sum.contentFingerprint = jsonStringField(plainDoc, "contentFingerprint");
        sum.scope = plainDoc.contains("scope") && plainDoc["scope"].is_object()
            ? scopeFromJson(plainDoc["scope"])
            : BackupScope{};

        if (payload.contains("config") && payload["config"].is_object()) {
            outPackage.configJson = payload["config"];
            outPackage.configJson.erase("backup");
            sum.hasSettings = true;
            sum.workflowCount = countWorkflowsInConfig(outPackage.configJson);
            if (sum.contentFingerprint.empty()) {
                sum.contentFingerprint = BackupMergeCompat::computeNormalizedConfigFingerprint(outPackage.configJson);
            }
        }
        if (payload.contains("portableSecrets") && payload["portableSecrets"].is_object()) {
            outPackage.portableSecretsJson = payload["portableSecrets"];
            sum.apiSecretCount = static_cast<int>(outPackage.portableSecretsJson.size());
        }
        if (payload.contains("textExpanderRules") &&
            (payload["textExpanderRules"].is_object() || payload["textExpanderRules"].is_array())) {
            outPackage.textExpanderRulesJson = payload["textExpanderRules"];
            sum.textExpanderRuleCount = countTextExpanderRulesPayload(outPackage.textExpanderRulesJson);
        }
        if (payload.contains("translateHistory") &&
            (payload["translateHistory"].is_object() || payload["translateHistory"].is_array())) {
            outPackage.translateHistoryJson = payload["translateHistory"];
            sum.translateHistoryCount = countTranslateListPayload(outPackage.translateHistoryJson);
        }
        if (payload.contains("translateVocab") &&
            (payload["translateVocab"].is_object() || payload["translateVocab"].is_array())) {
            outPackage.translateVocabJson = payload["translateVocab"];
            sum.translateVocabCount = countTranslateListPayload(outPackage.translateVocabJson);
        }
        if (payload.contains("customGestureScripts") && payload["customGestureScripts"].is_object()) {
            outPackage.customScriptsJson = payload["customGestureScripts"];
            sum.gestureScriptCount = static_cast<int>(outPackage.customScriptsJson.size());
        }
        if (payload.contains("todo") && payload["todo"].is_object()) {
            outPackage.todoDbJson = normalizeTodoDatabaseJson(payload["todo"]);
            sum.hasTodo = true;
            sum.todoTaskCount = static_cast<int>(outPackage.todoDbJson["tasks"].size());
            sum.todoListCount = static_cast<int>(outPackage.todoDbJson["lists"].size());
            sum.todoGroupCount = static_cast<int>(outPackage.todoDbJson["groups"].size());
        }
        if (payload.contains("clipboard") && payload["clipboard"].is_object()) {
            outPackage.clipboardJson = payload["clipboard"];
            sum.hasClipboard = true;
            sum.clipboardCounts = countClipboardPayload(outPackage.clipboardJson);
        }

        // 按实际包内容校准摘要中的作用域标志，防止元数据与实际 payload 脱节
        sum.scope.includeSettings = sum.hasSettings;
        sum.scope.includeApiSecrets = sum.apiSecretCount > 0;
        sum.scope.includeGestureScripts = sum.gestureScriptCount > 0;
        sum.scope.includeTodo = sum.hasTodo;
        sum.scope.includeClipboard = sum.hasClipboard;
        if (sum.hasClipboard) {
            sum.scope.clipboardText = sum.clipboardCounts.text > 0 || sum.scope.clipboardText;
            sum.scope.clipboardColor = sum.clipboardCounts.color > 0 || sum.scope.clipboardColor;
            sum.scope.clipboardImage = sum.clipboardCounts.image > 0 || sum.scope.clipboardImage;
            sum.scope.clipboardFile = sum.clipboardCounts.file > 0 || sum.scope.clipboardFile;
        }
        return true;
    }

    // ── 格式 2: v1 历史云备份包 (.t3kbak / .enc.t3kbak) 向下兼容 ──
    if (format == kBackupFormatV1 && schemaVer == kLegacyBackupSchemaVersion) {
        if (!plainDoc.contains("payload") || !plainDoc["payload"].is_object()) {
            outError = "unsupported_backup_schema";
            return false;
        }
        const std::string expectedSha = jsonStringField(plainDoc, "sha256");
        const std::string actualSha = BackupCrypto::sha256Hex(plainDoc["payload"].dump());
        if (expectedSha.empty() || expectedSha != actualSha) {
            outError = "checksum_mismatch";
            return false;
        }
        const auto& payload = plainDoc["payload"];
        if (!payload.contains("config") || !payload["config"].is_object()) {
            outError = "missing_config_payload";
            return false;
        }

        outPackage.configJson = payload["config"];
        outPackage.configJson.erase("backup");
        if (payload.contains("customGestureScripts") && payload["customGestureScripts"].is_object()) {
            outPackage.customScriptsJson = payload["customGestureScripts"];
        }

        auto& sum = outPackage.summary;
        sum.format = kBackupFormatV1;
        sum.schemaVersion = kLegacyBackupSchemaVersion;
        sum.encrypted = wasEncrypted;
        sum.requiresPassphrase = false;
        sum.appVersion = jsonStringField(plainDoc, "appVersion");
        sum.exportedAt = jsonStringField(plainDoc, "exportedAt");
        sum.machineName = jsonStringField(plainDoc, "machineName");
        sum.hasSettings = true;
        sum.workflowCount = countWorkflowsInConfig(outPackage.configJson);
        sum.gestureScriptCount = static_cast<int>(outPackage.customScriptsJson.size());
        sum.scope.includeSettings = true;
        sum.scope.includeGestureScripts = sum.gestureScriptCount > 0;
        sum.scope.includeTodo = false;
        sum.scope.includeClipboard = false;
        return true;
    }

    // ── 格式 3: 旧版裸 config.json 向下兼容 ──
    if (format.empty() && looksLikeLegacyConfigJson(plainDoc)) {
        outPackage.configJson = std::move(plainDoc);
        outPackage.configJson.erase("backup");

        auto& sum = outPackage.summary;
        sum.format = kLegacyConfigJsonFormat;
        sum.schemaVersion = 0;
        sum.encrypted = wasEncrypted;
        sum.requiresPassphrase = false;
        sum.hasSettings = true;
        sum.workflowCount = countWorkflowsInConfig(outPackage.configJson);
        sum.gestureScriptCount = 0;
        sum.scope.includeSettings = true;
        sum.scope.includeGestureScripts = false;
        sum.scope.includeTodo = false;
        sum.scope.includeClipboard = false;
        return true;
    }

    outError = "unsupported_backup_schema";
    return false;
}

bool ConfigBackupService::inspectPackageBytes(
    const std::string& rawOrEncryptedBytes,
    const std::string& passphraseUtf8,
    BackupPackageSummary& outSummary,
    std::string& outError) {
    outSummary = {};
    outError.clear();

    if (rawOrEncryptedBytes.empty() || rawOrEncryptedBytes.size() > kMaxBackupWireBytes) {
        outError = rawOrEncryptedBytes.empty() ? "invalid_backup_json" : "payload_too_large";
        return false;
    }

    nlohmann::json outer;
    try {
        outer = nlohmann::json::parse(rawOrEncryptedBytes);
    } catch (...) {
        outError = "invalid_backup_json";
        return false;
    }
    if (!outer.is_object()) {
        outError = "invalid_backup_root";
        return false;
    }

    // 未提供口令的端到端加密包：提前返回 encrypted=true + requiresPassphrase=true 供 UI 弹窗索要口令
    if (outer.value("encrypted", false) && passphraseUtf8.empty()) {
        outSummary.format = jsonStringField(outer, "format");
        if (outSummary.format.empty()) outSummary.format = kBackupEnvelopeFormat;
        outSummary.schemaVersion = outer.contains("schemaVersion") && outer["schemaVersion"].is_number_integer()
            ? outer["schemaVersion"].get<int>()
            : kBackupSchemaVersion;
        outSummary.encrypted = true;
        outSummary.requiresPassphrase = true;
        return true;
    }

    ExtractedBackupPackage pkg{};
    if (!verifyAndExtractPackage(rawOrEncryptedBytes, passphraseUtf8, pkg, outError)) {
        return false;
    }
    outSummary = std::move(pkg.summary);
    return true;
}

bool ConfigBackupService::inspectLocalPackageFile(
    const std::filesystem::path& sourceFile,
    const std::string& passphraseUtf8,
    BackupPackageSummary& outSummary,
    std::string& outError) {
    std::string rawBytes;
    if (!readFileBoundedUtf8(sourceFile, kMaxBackupWireBytes, rawBytes, outError)) {
        return false;
    }
    return inspectPackageBytes(rawBytes, passphraseUtf8, outSummary, outError);
}

bool ConfigBackupService::verifyAndExtractSnapshot(
    const std::string& rawOrEncryptedBytes,
    const std::string& passphraseUtf8,
    nlohmann::json& outConfigJson,
    nlohmann::json& outCustomScriptsJson,
    std::string& outError) {
    outConfigJson = nlohmann::json::object();
    outCustomScriptsJson = nlohmann::json::object();
    outError.clear();

    ExtractedBackupPackage pkg{};
    if (!verifyAndExtractPackage(rawOrEncryptedBytes, passphraseUtf8, pkg, outError)) {
        return false;
    }
    if (!pkg.summary.hasSettings || !pkg.configJson.is_object()) {
        outError = "missing_config_payload";
        return false;
    }
    outConfigJson = std::move(pkg.configJson);
    outCustomScriptsJson = std::move(pkg.customScriptsJson);
    return true;
}

BackupOperationResult ConfigBackupService::exportLocalPackage(
    const std::filesystem::path& targetFile,
    const BackupScope& scope,
    bool encrypt,
    const std::string& passphraseUtf8,
    const nlohmann::json& fullConfigJson,
    const std::filesystem::path& dataDir,
    const ClipboardBackupProvider* clipboardProvider) {
    BackupOperationResult res{};
    if (targetFile.empty()) {
        res.errorCode = "invalid_target_path";
        res.message = "Target file path is empty";
        return res;
    }

    std::string wireBytes;
    BackupPackageSummary summary{};
    std::string err;
    if (!serializePackageBytes(
            fullConfigJson, dataDir, scope, encrypt, passphraseUtf8,
            clipboardProvider, wireBytes, summary, err)) {
        res.errorCode = err;
        res.message = err;
        return res;
    }

    if (!atomicWriteUtf8File(targetFile, wireBytes)) {
        res.errorCode = "file_write_failed";
        res.message = "Failed to write local backup package";
        return res;
    }

    res.success = true;
    res.snapshotName = WinUtils::wstringToUtf8(targetFile.filename().wstring());
    res.bytesTransferred = static_cast<uint64_t>(wireBytes.size());
    res.hasSummary = true;
    res.summary = std::move(summary);
    res.message = "exported";
    return res;
}

BackupOperationResult ConfigBackupService::importLocalPackage(
    const std::filesystem::path& sourceFile,
    const BackupScope& restoreScope,
    const std::string& passphraseUtf8,
    const std::filesystem::path& targetConfigFile,
    const std::filesystem::path& dataDir,
    const nlohmann::json& currentLocalBackupSubtree,
    const ClipboardBackupProvider* clipboardProvider,
    const TodoReloadCallback* todoReloadCallback) {
    BackupOperationResult res{};
    std::string wireBytes;
    std::string err;
    if (!readFileBoundedUtf8(sourceFile, kMaxBackupWireBytes, wireBytes, err)) {
        res.errorCode = err;
        res.message = err;
        return res;
    }

    ExtractedBackupPackage pkg{};
    if (!verifyAndExtractPackage(wireBytes, passphraseUtf8, pkg, err)) {
        res.errorCode = err;
        res.message = err;
        return res;
    }

    if (!applyExtractedPackage(
            pkg, restoreScope, targetConfigFile, dataDir, currentLocalBackupSubtree,
            clipboardProvider, todoReloadCallback, res)) {
        return res;
    }

    res.success = true;
    res.snapshotName = WinUtils::wstringToUtf8(sourceFile.filename().wstring());
    res.bytesTransferred = static_cast<uint64_t>(wireBytes.size());
    res.message = "imported";
    return res;
}

BackupOperationResult ConfigBackupService::exportLocalPackageNow(
    const std::filesystem::path& targetFile,
    const BackupScope& scope,
    bool encrypt,
    const std::string& passphraseUtf8) {
    std::lock_guard<std::mutex> lock(m_opMutex);
    auto& cfg = ConfigManager::instance();
    nlohmann::json fullCfg = nlohmann::json::object();
    try {
        fullCfg = nlohmann::json::parse(cfg.toJsonString(0));
    } catch (...) {
        fullCfg = nlohmann::json::object();
    }
    const auto dataDir = WinUtils::getAppDataDirectory();
    const ClipboardBackupProvider clipProv = getClipboardBackupProvider();
    const ClipboardBackupProvider* clipPtr = clipProv.exportSnapshot ? &clipProv : nullptr;

    BackupOperationResult res = exportLocalPackage(
        targetFile, scope, encrypt, passphraseUtf8, fullCfg, dataDir, clipPtr);
    if (res.success) {
        LOG_INFO("ConfigBackupService: local export succeeded (file={}, bytes={})",
                 res.snapshotName, res.bytesTransferred);
    } else {
        LOG_WARN("ConfigBackupService: local export failed (error={})", res.errorCode);
    }
    return res;
}

BackupOperationResult ConfigBackupService::importLocalPackageNow(
    const std::filesystem::path& sourceFile,
    const BackupScope& restoreScope,
    const std::string& passphraseUtf8) {
    std::lock_guard<std::mutex> lock(m_opMutex);
    auto& cfg = ConfigManager::instance();
    nlohmann::json fullCfg = nlohmann::json::object();
    try {
        fullCfg = nlohmann::json::parse(cfg.toJsonString(0));
    } catch (...) {
        fullCfg = nlohmann::json::object();
    }
    const nlohmann::json localBackupSubtree =
        (fullCfg.is_object() && fullCfg.contains("backup") && fullCfg["backup"].is_object())
            ? fullCfg["backup"]
            : nlohmann::json::object();

    const std::filesystem::path dataDir = WinUtils::getAppDataDirectory();
    const std::filesystem::path configPath = dataDir / L"config" / L"config.json";
    const ClipboardBackupProvider clipProv = getClipboardBackupProvider();
    const TodoReloadCallback todoCb = getTodoReloadCallback();
    const ClipboardBackupProvider* clipPtr = clipProv.importSnapshot ? &clipProv : nullptr;
    const TodoReloadCallback* todoPtr = todoCb.onTodoRestored ? &todoCb : nullptr;

    BackupOperationResult res = importLocalPackage(
        sourceFile, restoreScope, passphraseUtf8, configPath, dataDir,
        localBackupSubtree, clipPtr, todoPtr);
    if (res.success && restoreScope.includeSettings && res.summary.hasSettings) {
        std::ifstream ifs(configPath, std::ios::binary);
        if (ifs) {
            std::string restoredJson(
                (std::istreambuf_iterator<char>(ifs)),
                std::istreambuf_iterator<char>());
            if (!restoredJson.empty()) {
                cfg.fromJsonString(restoredJson);
                cfg.flush();
            }
        }
    }
    if (res.success) {
        LOG_INFO("ConfigBackupService: local import succeeded (file={}, todoTasks={}, clipItems={})",
                 res.snapshotName, res.restoredTodoTasks, res.restoredClipboardItems);
    } else {
        LOG_WARN("ConfigBackupService: local import failed (error={})", res.errorCode);
    }
    return res;
}

BackupOperationResult ConfigBackupService::testConnection(const nlohmann::json* draftOverride) const {
    BackupOperationResult res{};
    const ResolvedBackupConfig resolved = resolveRuntimeConfig(draftOverride);
    std::string err;
    auto transport = createBackupTransport(resolved, err);
    if (!transport) {
        res.errorCode = err;
        res.message = err;
        return res;
    }
    std::string detail;
    if (!transport->testConnection(err, detail)) {
        res.errorCode = err;
        res.message = err;
        return res;
    }
    res.success = true;
    res.message = detail;
    return res;
}

BackupOperationResult ConfigBackupService::backupWithConfig(
    const ResolvedBackupConfig& resolved,
    const nlohmann::json& fullConfigJson,
    const std::filesystem::path& dataDir,
    const ClipboardBackupProvider* clipboardProvider) {
    BackupOperationResult res{};
    std::string err;
    auto transport = createBackupTransport(resolved, err);
    if (!transport) {
        res.errorCode = err;
        res.message = err;
        return res;
    }

    std::string wirePayload;
    BackupPackageSummary summary{};
    if (!serializePackageBytes(
            fullConfigJson,
            dataDir,
            resolved.settings.scope,
            resolved.settings.encryptionEnabled,
            resolved.encryptionPassphrase,
            clipboardProvider,
            wirePayload,
            summary,
            err)) {
        res.errorCode = err;
        res.message = err;
        return res;
    }

    const char* fileExt = resolved.settings.encryptionEnabled
        ? kEncryptedBackupFileExtension
        : kBackupFileExtension;
    const std::string fileName =
        std::string(kBackupFilePrefix) + currentLocalStampCompact() + fileExt;
    if (!transport->uploadSnapshot(fileName, wirePayload, err)) {
        res.errorCode = err;
        res.message = err;
        return res;
    }

    // 保留最近 keepCount 份，自动清理超额历史快照
    const int keepCount = std::clamp(resolved.settings.keepCount, kMinKeepCount, kMaxKeepCount);
    std::vector<BackupSnapshotEntry> listed;
    std::string listErr;
    if (transport->listSnapshots(listed, listErr) && static_cast<int>(listed.size()) > keepCount) {
        for (size_t i = static_cast<size_t>(keepCount); i < listed.size(); ++i) {
            std::string delErr;
            if (transport->deleteSnapshot(listed[i].id, delErr)) {
                ++res.prunedCount;
            }
        }
    }

    res.success = true;
    res.snapshotName = fileName;
    res.bytesTransferred = static_cast<uint64_t>(wirePayload.size());
    res.hasSummary = true;
    res.summary = std::move(summary);
    res.message = "ok";
    return res;
}

BackupOperationResult ConfigBackupService::listWithConfig(const ResolvedBackupConfig& resolved) {
    BackupOperationResult res{};
    std::string err;
    auto transport = createBackupTransport(resolved, err);
    if (!transport) {
        res.errorCode = err;
        res.message = err;
        return res;
    }
    if (!transport->listSnapshots(res.snapshots, err)) {
        res.errorCode = err;
        res.message = err;
        return res;
    }
    res.success = true;
    return res;
}

BackupOperationResult ConfigBackupService::restoreWithConfig(
    const ResolvedBackupConfig& resolved,
    const std::string& snapshotId,
    const std::string& passphraseOverride,
    const std::filesystem::path& targetConfigFile,
    const std::filesystem::path& dataDir,
    const nlohmann::json& currentLocalBackupSubtree,
    const BackupScope* restoreScopeOverride,
    const ClipboardBackupProvider* clipboardProvider,
    const TodoReloadCallback* todoReloadCallback) {
    BackupOperationResult res{};
    std::string err;
    auto transport = createBackupTransport(resolved, err);
    if (!transport) {
        res.errorCode = err;
        res.message = err;
        return res;
    }

    std::string wireBytes;
    if (!transport->downloadSnapshot(snapshotId, wireBytes, err)) {
        res.errorCode = err;
        res.message = err;
        return res;
    }

    const std::string effectivePassphrase =
        !passphraseOverride.empty() ? passphraseOverride : resolved.encryptionPassphrase;
    ExtractedBackupPackage pkg{};
    if (!verifyAndExtractPackage(wireBytes, effectivePassphrase, pkg, err)) {
        res.errorCode = err;
        res.message = err;
        return res;
    }

    // 未显式指定恢复作用域时，按快照内实际包含模块恢复（跨新设备一键恢复时不漏模块）
    BackupScope effectiveScope = restoreScopeOverride ? *restoreScopeOverride : pkg.summary.scope;
    if (!restoreScopeOverride && pkg.summary.hasClipboard && (!clipboardProvider || !clipboardProvider->importSnapshot)) {
        effectiveScope.includeClipboard = false;
    }

    if (!applyExtractedPackage(
            pkg,
            effectiveScope,
            targetConfigFile,
            dataDir,
            currentLocalBackupSubtree,
            clipboardProvider,
            todoReloadCallback,
            res)) {
        return res;
    }

    res.success = true;
    res.snapshotName = snapshotId;
    res.bytesTransferred = static_cast<uint64_t>(wireBytes.size());
    res.message = "restored";
    return res;
}

BackupOperationResult ConfigBackupService::backupNow() {
    std::lock_guard<std::mutex> lock(m_opMutex);
    auto& cfg = ConfigManager::instance();
    const ResolvedBackupConfig resolved = resolveRuntimeConfig(nullptr);
    nlohmann::json fullCfg = nlohmann::json::object();
    try {
        fullCfg = nlohmann::json::parse(cfg.toJsonString(0));
    } catch (...) {
        fullCfg = nlohmann::json::object();
    }
    const auto dataDir = WinUtils::getAppDataDirectory();
    const ClipboardBackupProvider clipProv = getClipboardBackupProvider();
    const ClipboardBackupProvider* clipPtr = clipProv.exportSnapshot ? &clipProv : nullptr;

    BackupOperationResult res = backupWithConfig(resolved, fullCfg, dataDir, clipPtr);
    const std::string nowIso = currentUtcIsoString();
    cfg.set(kCfgLastAt, nowIso);
    cfg.set(kCfgLastStatus, res.success ? std::string("ok") : res.errorCode);
    if (res.success && !res.snapshotName.empty()) {
        cfg.set(kCfgLastFile, res.snapshotName);
        cfg.set(kCfgLastSyncedAt, nowIso);
        cfg.set(kCfgLastSyncedSnapshotId, res.snapshotName);
        cfg.set(kCfgLastSyncedConfigSha, BackupMergeCompat::computeNormalizedConfigFingerprint(fullCfg));
    }
    cfg.flush();

    if (res.success) {
        LOG_INFO("ConfigBackupService: backup succeeded (file={}, bytes={}, pruned={})",
                 res.snapshotName, res.bytesTransferred, res.prunedCount);
    } else {
        LOG_WARN("ConfigBackupService: backup failed (error={})", res.errorCode);
    }
    return res;
}

BackupOperationResult ConfigBackupService::listSnapshots(const nlohmann::json* draftOverride) const {
    const ResolvedBackupConfig resolved = resolveRuntimeConfig(draftOverride);
    return listWithConfig(resolved);
}

BackupOperationResult ConfigBackupService::checkSyncStatusWithConfig(
    const ResolvedBackupConfig& resolved,
    const nlohmann::json& fullConfigJson) {
    BackupOperationResult res{};
    std::string err;
    auto transport = createBackupTransport(resolved, err);
    if (!transport) {
        res.errorCode = err;
        res.message = err;
        return res;
    }

    std::vector<BackupSnapshotEntry> listed;
    if (!transport->listSnapshots(listed, err)) {
        res.errorCode = err;
        res.message = err;
        return res;
    }

    const std::string localFp = BackupMergeCompat::computeNormalizedConfigFingerprint(fullConfigJson);
    const std::string& lastSyncedSha = resolved.settings.lastSyncedConfigSha256;
    const std::string& lastSyncedId = resolved.settings.lastSyncedSnapshotId;
    const bool localChanged = !lastSyncedSha.empty() && (localFp != lastSyncedSha);

    res.success = true;
    res.snapshots = listed;
    if (listed.empty()) {
        res.syncState = "no_remote";
        res.syncDirection = "push";
        res.localHasUnsyncedChanges = true;
        res.remoteHasNewerSnapshot = false;
        res.message = "no_remote";
        return res;
    }

    const auto& latest = listed.front();
    res.remoteLatestSnapshotId = latest.id;
    res.remoteLatestModifiedAt = latest.modifiedAtIso;

    std::string remoteFp;
    std::string wireBytes;
    std::string dlErr;
    if (transport->downloadSnapshot(latest.id, wireBytes, dlErr)) {
        BackupPackageSummary latestSummary{};
        std::string insErr;
        if (inspectPackageBytes(wireBytes, resolved.encryptionPassphrase, latestSummary, insErr)) {
            res.hasSummary = true;
            res.summary = latestSummary;
            res.remoteLatestMachine = latestSummary.machineName;
            res.remoteLatestAppVersion = latestSummary.appVersion;
            if (!latestSummary.requiresPassphrase) {
                remoteFp = latestSummary.contentFingerprint;
            }
        }
    }

    if (!remoteFp.empty() && remoteFp == localFp) {
        res.syncState = "in_sync";
        res.syncDirection = "none";
        res.localHasUnsyncedChanges = false;
        res.remoteHasNewerSnapshot = false;
        res.message = "in_sync";
        return res;
    }

    const bool remoteChanged = lastSyncedId.empty() || (latest.id != lastSyncedId);
    res.localHasUnsyncedChanges = localChanged || lastSyncedSha.empty();
    res.remoteHasNewerSnapshot = remoteChanged;

    if (lastSyncedId.empty()) {
        // 首次建立同步关系（无共同祖先水位）且本机与云端内容指纹不一致：
        // 严禁静默覆盖本机（防止历史旧版备份反杀本机最新配置），也严禁盲目覆盖云端（防止新电脑覆写云端），
        // 统一升级为 conflict 交由用户根据远端来源设备/时间/版本号显式裁决推或拉。
        res.syncState = "conflict";
        res.syncDirection = "conflict";
        res.message = "sync_first_link_confirm";
    } else if (localChanged && remoteChanged) {
        res.syncState = "conflict";
        res.syncDirection = "conflict";
        res.message = "sync_conflict";
    } else if (remoteChanged && !localChanged) {
        res.syncState = "pull_recommended";
        res.syncDirection = "pull";
        res.message = "pull_recommended";
    } else {
        res.syncState = "push_recommended";
        res.syncDirection = "push";
        res.message = "push_recommended";
    }
    return res;
}

BackupOperationResult ConfigBackupService::checkSyncStatus(const nlohmann::json* draftOverride) const {
    auto& cfg = ConfigManager::instance();
    const ResolvedBackupConfig resolved = resolveRuntimeConfig(draftOverride);
    nlohmann::json fullCfg = nlohmann::json::object();
    try {
        fullCfg = nlohmann::json::parse(cfg.toJsonString(0));
    } catch (...) {
        fullCfg = nlohmann::json::object();
    }
    return checkSyncStatusWithConfig(resolved, fullCfg);
}

BackupOperationResult ConfigBackupService::syncNow(
    const std::string& direction,
    const std::string& passphraseOverride,
    const nlohmann::json* draftOverride) {
    if (direction == "push") {
        BackupOperationResult res = backupNow();
        res.syncDirection = "push";
        res.syncState = res.success ? "in_sync" : "push_failed";
        return res;
    }

    BackupOperationResult status = checkSyncStatus(draftOverride);
    if (!status.success) {
        return status;
    }

    if (direction == "pull_latest") {
        if (status.remoteLatestSnapshotId.empty()) {
            BackupOperationResult errRes{};
            errRes.success = false;
            errRes.errorCode = "no_remote_snapshots";
            errRes.message = "No remote snapshot available to pull";
            errRes.syncState = "no_remote";
            errRes.syncDirection = "none";
            return errRes;
        }
        const BackupScope currentScope = getSettings().scope;
        BackupOperationResult res = restoreSnapshot(
            status.remoteLatestSnapshotId, passphraseOverride, &currentScope);
        res.syncDirection = "pull";
        res.syncState = res.success ? "in_sync" : "pull_failed";
        res.remoteLatestSnapshotId = status.remoteLatestSnapshotId;
        res.remoteLatestModifiedAt = status.remoteLatestModifiedAt;
        res.remoteLatestMachine = status.remoteLatestMachine;
        res.remoteLatestAppVersion = status.remoteLatestAppVersion;
        return res;
    }

    // "auto" 智能双向手动同步：无冲突按状态直推/直拉，并发冲突交由用户确认
    if (status.syncState == "conflict") {
        status.errorCode = "sync_conflict";
        return status;
    }
    if (status.syncState == "pull_recommended" && !status.remoteLatestSnapshotId.empty()) {
        const BackupScope currentScope = getSettings().scope;
        BackupOperationResult res = restoreSnapshot(
            status.remoteLatestSnapshotId, passphraseOverride, &currentScope);
        res.syncDirection = "pull";
        res.syncState = res.success ? "in_sync" : "pull_failed";
        res.remoteLatestSnapshotId = status.remoteLatestSnapshotId;
        res.remoteLatestModifiedAt = status.remoteLatestModifiedAt;
        res.remoteLatestMachine = status.remoteLatestMachine;
        res.remoteLatestAppVersion = status.remoteLatestAppVersion;
        return res;
    }
    if (status.syncState == "in_sync") {
        auto& cfg = ConfigManager::instance();
        cfg.set(kCfgLastSyncedAt, currentUtcIsoString());
        if (!status.remoteLatestSnapshotId.empty()) {
            cfg.set(kCfgLastSyncedSnapshotId, status.remoteLatestSnapshotId);
        }
        try {
            const auto fullCfg = nlohmann::json::parse(cfg.toJsonString(0));
            cfg.set(kCfgLastSyncedConfigSha, BackupMergeCompat::computeNormalizedConfigFingerprint(fullCfg));
        } catch (...) {
        }
        cfg.flush();
        status.syncDirection = "none";
        return status;
    }

    BackupOperationResult pushed = backupNow();
    pushed.syncDirection = "push";
    pushed.syncState = pushed.success ? "in_sync" : "push_failed";
    return pushed;
}

BackupOperationResult ConfigBackupService::inspectRemoteSnapshot(
    const std::string& snapshotId,
    const std::string& passphraseOverride,
    const nlohmann::json* draftOverride) const {
    BackupOperationResult res{};
    const ResolvedBackupConfig resolved = resolveRuntimeConfig(draftOverride);
    std::string err;
    auto transport = createBackupTransport(resolved, err);
    if (!transport) {
        res.errorCode = err;
        res.message = err;
        return res;
    }

    std::string wireBytes;
    if (!transport->downloadSnapshot(snapshotId, wireBytes, err)) {
        res.errorCode = err;
        res.message = err;
        return res;
    }

    const std::string effectivePassphrase =
        !passphraseOverride.empty() ? passphraseOverride : resolved.encryptionPassphrase;
    BackupPackageSummary summary{};
    if (!inspectPackageBytes(wireBytes, effectivePassphrase, summary, err)) {
        res.errorCode = err;
        res.message = err;
        return res;
    }

    res.success = true;
    res.snapshotName = snapshotId;
    res.bytesTransferred = static_cast<uint64_t>(wireBytes.size());
    res.hasSummary = true;
    res.summary = std::move(summary);
    res.message = "ok";
    return res;
}

BackupOperationResult ConfigBackupService::restoreSnapshot(
    const std::string& snapshotId,
    const std::string& passphraseOverride,
    const BackupScope* restoreScopeOverride) {
    std::lock_guard<std::mutex> lock(m_opMutex);
    auto& cfg = ConfigManager::instance();
    const ResolvedBackupConfig resolved = resolveRuntimeConfig(nullptr);
    nlohmann::json fullCfg = nlohmann::json::object();
    try {
        fullCfg = nlohmann::json::parse(cfg.toJsonString(0));
    } catch (...) {
        fullCfg = nlohmann::json::object();
    }
    const nlohmann::json localBackupSubtree =
        (fullCfg.is_object() && fullCfg.contains("backup") && fullCfg["backup"].is_object())
            ? fullCfg["backup"]
            : nlohmann::json::object();

    const std::filesystem::path dataDir = WinUtils::getAppDataDirectory();
    const std::filesystem::path configPath = dataDir / L"config" / L"config.json";
    const ClipboardBackupProvider clipProv = getClipboardBackupProvider();
    const TodoReloadCallback todoCb = getTodoReloadCallback();
    const ClipboardBackupProvider* clipPtr = clipProv.importSnapshot ? &clipProv : nullptr;
    const TodoReloadCallback* todoPtr = todoCb.onTodoRestored ? &todoCb : nullptr;

    BackupOperationResult res = restoreWithConfig(
        resolved, snapshotId, passphraseOverride, configPath, dataDir,
        localBackupSubtree, restoreScopeOverride, clipPtr, todoPtr);
    const bool restoredSettings = res.success &&
        (!restoreScopeOverride || restoreScopeOverride->includeSettings) &&
        res.summary.hasSettings;
    if (restoredSettings) {
        std::ifstream ifs(configPath, std::ios::binary);
        if (ifs) {
            std::string restoredJson(
                (std::istreambuf_iterator<char>(ifs)),
                std::istreambuf_iterator<char>());
            if (!restoredJson.empty()) {
                cfg.fromJsonString(restoredJson);
                cfg.set(kCfgLastSyncedAt, currentUtcIsoString());
                cfg.set(kCfgLastSyncedSnapshotId, snapshotId);
                try {
                    const auto reloadedCfg = nlohmann::json::parse(cfg.toJsonString(0));
                    cfg.set(kCfgLastSyncedConfigSha, BackupMergeCompat::computeNormalizedConfigFingerprint(reloadedCfg));
                } catch (...) {
                }
                cfg.flush();
            }
        }
    }
    if (res.success) {
        LOG_INFO("ConfigBackupService: restored snapshot {} (preRestore={}, todoTasks={}, clipItems={})",
                 snapshotId, res.preRestoreBackupPath, res.restoredTodoTasks, res.restoredClipboardItems);
    } else {
        LOG_WARN("ConfigBackupService: restore snapshot {} failed (error={})", snapshotId, res.errorCode);
    }
    return res;
}

AutoBackupExitEvaluation ConfigBackupService::evaluateAutoBackupOnExitWithConfig(
    const ResolvedBackupConfig& resolved,
    const nlohmann::json& fullConfigJson,
    const std::filesystem::path& dataDir) {
    AutoBackupExitEvaluation eval{};
    if (!BackupMergeCompat::checkAutoBackupExitLocalGuard(resolved, fullConfigJson, dataDir, eval)) {
        return eval;
    }
    // 远端快检：另一台设备已推更新快照或云端存在未关联快照时严禁盲推覆盖冲突
    std::string err;
    auto transport = createBackupTransport(resolved, err);
    if (!transport) return {AutoBackupExitAction::SkipRemoteCheckFailed, err, {}};
    std::vector<BackupSnapshotEntry> listed;
    if (!transport->listSnapshots(listed, err)) {
        return {AutoBackupExitAction::SkipRemoteCheckFailed, err, {}};
    }
    if (!listed.empty()) {
        const std::string& latestId = listed.front().id;
        if (resolved.settings.lastSyncedSnapshotId.empty()) {
            return {AutoBackupExitAction::SkipRemoteConflict, "unlinked_remote_snapshots", latestId};
        }
        if (latestId != resolved.settings.lastSyncedSnapshotId) {
            return {AutoBackupExitAction::SkipRemoteConflict, "remote_has_newer_snapshot", latestId};
        }
    }
    return {AutoBackupExitAction::ProceedUpload, "ready", {}};
}

void ConfigBackupService::runAutoBackupOnExitIfEnabled() {
    const ResolvedBackupConfig resolved = resolveRuntimeConfig(nullptr);
    auto& cfg = ConfigManager::instance();
    nlohmann::json fullCfg = nlohmann::json::object();
    try {
        fullCfg = nlohmann::json::parse(cfg.toJsonString(0));
    } catch (...) {
        fullCfg = nlohmann::json::object();
    }
    const auto eval = evaluateAutoBackupOnExitWithConfig(resolved, fullCfg, WinUtils::getAppDataDirectory());
    if (eval.action == AutoBackupExitAction::SkipNoLocalChanges) {
        LOG_INFO("ConfigBackupService: skipped auto-backup on exit (reason={})", eval.reason);
        return;
    }
    if (eval.action == AutoBackupExitAction::SkipRemoteConflict ||
        eval.action == AutoBackupExitAction::SkipRemoteCheckFailed) {
        LOG_WARN("ConfigBackupService: skipped auto-backup on exit (reason={}, remote={})",
                 eval.reason, eval.remoteLatestSnapshotId);
        return;
    }
    if (eval.action != AutoBackupExitAction::ProceedUpload) return;
    (void)backupNow();
}

nlohmann::json ConfigBackupService::scopeToJson(const BackupScope& raw) {
    const BackupScope s = sanitizeScope(raw);
    return nlohmann::json{
        {"includeSettings", s.includeSettings},
        {"includeGestureScripts", s.includeGestureScripts},
        {"includeTodo", s.includeTodo},
        {"includeClipboard", s.includeClipboard},
        {"includeApiSecrets", s.includeApiSecrets},
        {"preserveMachineLocalPaths", s.preserveMachineLocalPaths},
        {"clipboardText", s.clipboardText},
        {"clipboardColor", s.clipboardColor},
        {"clipboardImage", s.clipboardImage},
        {"clipboardFile", s.clipboardFile},
        {"clipboardMaxImageKb", s.clipboardMaxImageKb},
        {"clipboardMaxTotalImageMb", s.clipboardMaxTotalImageMb},
        {"clipboardMaxItems", s.clipboardMaxItems},
    };
}

BackupScope ConfigBackupService::scopeFromJson(const nlohmann::json& j, const BackupScope& fallback) {
    BackupScope s = fallback;
    if (!j.is_object()) return sanitizeScope(s);
    if (j.contains("includeSettings") && j["includeSettings"].is_boolean()) {
        s.includeSettings = j["includeSettings"].get<bool>();
    }
    if (j.contains("includeGestureScripts") && j["includeGestureScripts"].is_boolean()) {
        s.includeGestureScripts = j["includeGestureScripts"].get<bool>();
    }
    if (j.contains("includeTodo") && j["includeTodo"].is_boolean()) {
        s.includeTodo = j["includeTodo"].get<bool>();
    }
    if (j.contains("includeClipboard") && j["includeClipboard"].is_boolean()) {
        s.includeClipboard = j["includeClipboard"].get<bool>();
    }
    if (j.contains("includeApiSecrets") && j["includeApiSecrets"].is_boolean()) {
        s.includeApiSecrets = j["includeApiSecrets"].get<bool>();
    }
    if (j.contains("preserveMachineLocalPaths") && j["preserveMachineLocalPaths"].is_boolean()) {
        s.preserveMachineLocalPaths = j["preserveMachineLocalPaths"].get<bool>();
    }
    if (j.contains("clipboardText") && j["clipboardText"].is_boolean()) {
        s.clipboardText = j["clipboardText"].get<bool>();
    }
    if (j.contains("clipboardColor") && j["clipboardColor"].is_boolean()) {
        s.clipboardColor = j["clipboardColor"].get<bool>();
    }
    if (j.contains("clipboardImage") && j["clipboardImage"].is_boolean()) {
        s.clipboardImage = j["clipboardImage"].get<bool>();
    }
    if (j.contains("clipboardFile") && j["clipboardFile"].is_boolean()) {
        s.clipboardFile = j["clipboardFile"].get<bool>();
    }
    if (j.contains("clipboardMaxImageKb") && j["clipboardMaxImageKb"].is_number_integer()) {
        s.clipboardMaxImageKb = j["clipboardMaxImageKb"].get<int>();
    }
    if (j.contains("clipboardMaxTotalImageMb") && j["clipboardMaxTotalImageMb"].is_number_integer()) {
        s.clipboardMaxTotalImageMb = j["clipboardMaxTotalImageMb"].get<int>();
    }
    if (j.contains("clipboardMaxItems") && j["clipboardMaxItems"].is_number_integer()) {
        s.clipboardMaxItems = j["clipboardMaxItems"].get<int>();
    }
    return sanitizeScope(s);
}

nlohmann::json ConfigBackupService::summaryToJson(const BackupPackageSummary& summary) {
    return nlohmann::json{
        {"format", summary.format},
        {"schemaVersion", summary.schemaVersion},
        {"minReaderVersion", summary.minReaderVersion},
        {"configSchemaVersion", summary.configSchemaVersion},
        {"encrypted", summary.encrypted},
        {"requiresPassphrase", summary.requiresPassphrase},
        {"appVersion", summary.appVersion},
        {"exportedAt", summary.exportedAt},
        {"machineName", summary.machineName},
        {"contentFingerprint", summary.contentFingerprint},
        {"scope", scopeToJson(summary.scope)},
        {"hasSettings", summary.hasSettings},
        {"apiSecretCount", summary.apiSecretCount},
        {"workflowCount", summary.workflowCount},
        {"textExpanderRuleCount", summary.textExpanderRuleCount},
        {"translateHistoryCount", summary.translateHistoryCount},
        {"translateVocabCount", summary.translateVocabCount},
        {"gestureScriptCount", summary.gestureScriptCount},
        {"hasTodo", summary.hasTodo},
        {"todoTaskCount", summary.todoTaskCount},
        {"todoListCount", summary.todoListCount},
        {"todoGroupCount", summary.todoGroupCount},
        {"hasClipboard", summary.hasClipboard},
        {"clipboardCounts", {
            {"text", summary.clipboardCounts.text},
            {"color", summary.clipboardCounts.color},
            {"image", summary.clipboardCounts.image},
            {"file", summary.clipboardCounts.file},
            {"skippedImages", summary.clipboardCounts.skippedImages},
        }},
    };
}

nlohmann::json ConfigBackupService::settingsToJson(const CloudBackupSettings& s) {
    return nlohmann::json{
        {"enabled", s.enabled},
        {"provider", providerToString(s.provider)},
        {"autoBackupOnExit", s.autoBackupOnExit},
        {"keepCount", s.keepCount},
        {"encryptionEnabled", s.encryptionEnabled},
        {"scope", scopeToJson(s.scope)},
        {"folderPath", s.folderPath},
        {"webdavUrl", s.webdavUrl},
        {"webdavUsername", s.webdavUsername},
        {"hasWebdavPassword", s.hasWebdavPassword},
        {"s3Endpoint", s.s3Endpoint},
        {"s3Region", s.s3Region},
        {"s3Bucket", s.s3Bucket},
        {"s3Prefix", s.s3Prefix},
        {"s3AccessKeyId", s.s3AccessKeyId},
        {"s3ForcePathStyle", s.s3ForcePathStyle},
        {"hasS3SecretKey", s.hasS3SecretKey},
        {"hasEncryptionPassphrase", s.hasEncryptionPassphrase},
        {"lastBackupAtIso", s.lastBackupAtIso},
        {"lastBackupStatus", s.lastBackupStatus},
        {"lastBackupFile", s.lastBackupFile},
        {"lastSyncedAtIso", s.lastSyncedAtIso},
        {"lastSyncedSnapshotId", s.lastSyncedSnapshotId},
        {"lastSyncedConfigSha256", s.lastSyncedConfigSha256},
    };
}

nlohmann::json ConfigBackupService::resultToJson(const BackupOperationResult& r) {
    nlohmann::json list = nlohmann::json::array();
    for (const auto& item : r.snapshots) {
        list.push_back({
            {"id", item.id},
            {"fileName", item.fileName},
            {"sizeBytes", item.sizeBytes},
            {"modifiedAtIso", item.modifiedAtIso},
            {"encrypted", item.encrypted},
        });
    }
    nlohmann::json out = {
        {"success", r.success},
        {"errorCode", r.errorCode},
        {"message", r.message},
        {"snapshotName", r.snapshotName},
        {"preRestoreBackupPath", r.preRestoreBackupPath},
        {"preRestoreTodoBackupPath", r.preRestoreTodoBackupPath},
        {"preRestoreTextExpanderBackupPath", r.preRestoreTextExpanderBackupPath},
        {"preRestoreTranslateHistoryBackupPath", r.preRestoreTranslateHistoryBackupPath},
        {"bytesTransferred", r.bytesTransferred},
        {"prunedCount", r.prunedCount},
        {"restoredGestureScripts", r.restoredGestureScripts},
        {"restoredTodoTasks", r.restoredTodoTasks},
        {"restoredClipboardItems", r.restoredClipboardItems},
        {"restoredTextExpanderRules", r.restoredTextExpanderRules},
        {"restoredTranslateHistory", r.restoredTranslateHistory},
        {"restoredTranslateVocab", r.restoredTranslateVocab},
        {"restoredApiSecrets", r.restoredApiSecrets},
        {"syncState", r.syncState},
        {"syncDirection", r.syncDirection},
        {"remoteLatestSnapshotId", r.remoteLatestSnapshotId},
        {"remoteLatestModifiedAt", r.remoteLatestModifiedAt},
        {"remoteLatestMachine", r.remoteLatestMachine},
        {"remoteLatestAppVersion", r.remoteLatestAppVersion},
        {"localHasUnsyncedChanges", r.localHasUnsyncedChanges},
        {"remoteHasNewerSnapshot", r.remoteHasNewerSnapshot},
        {"snapshots", std::move(list)},
    };
    if (r.hasSummary) {
        out["summary"] = summaryToJson(r.summary);
    }
    return out;
}

nlohmann::json ConfigBackupService::detectedFoldersToJson(const std::vector<DetectedSyncFolder>& folders) {
    nlohmann::json arr = nlohmann::json::array();
    for (const auto& f : folders) {
        arr.push_back({
            {"providerId", f.providerId},
            {"label", f.label},
            {"path", f.path},
        });
    }
    return arr;
}

}  // namespace tools3000::core::backup

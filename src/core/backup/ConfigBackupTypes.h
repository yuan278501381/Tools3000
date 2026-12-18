#pragma once
// ─────────────────────────────────────────────────────────────────────────────
// ConfigBackupTypes.h — 统一 .t3kpack v2 备份与云同步领域模型、枚举与不可变常量 (SSOT)
// ─────────────────────────────────────────────────────────────────────────────

#ifndef TOOLS3000_CORE_BACKUP_CONFIGBACKUPTYPES_H
#define TOOLS3000_CORE_BACKUP_CONFIGBACKUPTYPES_H

#include <nlohmann/json.hpp>

#include <cstddef>
#include <cstdint>
#include <string>
#include <vector>

namespace tools3000::core::backup {

inline constexpr int kBackupSchemaVersion = 2;
inline constexpr int kBackupMinReaderVersion = 2;
inline constexpr int kConfigSchemaVersion = 1;
inline constexpr int kLegacyBackupSchemaVersion = 1;
inline constexpr const char* kBackupFormatV2 = "tools3000-backup-pack";
inline constexpr const char* kBackupFormatV1 = "tools3000-config-backup";
inline constexpr const char* kBackupEnvelopeFormat = "tools3000-backup-envelope";
inline constexpr const char* kLegacyConfigJsonFormat = "legacy-config-json";

inline constexpr const char* kBackupFilePrefix = "tools3000-backup-";
inline constexpr const char* kBackupFileExtension = ".t3kpack";
inline constexpr const char* kEncryptedBackupFileExtension = ".enc.t3kpack";
inline constexpr const char* kLegacyBackupFileExtension = ".t3kbak";
inline constexpr const char* kLegacyEncryptedBackupFileExtension = ".enc.t3kbak";

inline constexpr const char* kPreRestoreFilePrefix = "config.pre-restore-";
inline constexpr const char* kPreRestoreTodoFilePrefix = "todo.db.pre-restore-";
inline constexpr const char* kPreRestoreTextExpanderFilePrefix = "text_expander_rules.pre_restore_";
inline constexpr const char* kPreRestoreTranslateHistoryFilePrefix = "translate_history.pre_restore_";
inline constexpr const char* kPreRestoreTranslateVocabFilePrefix = "translate_vocab.pre_restore_";
inline constexpr const char* kDpapiPrefix = "dpapi:v1:";

inline constexpr int kDefaultKeepCount = 10;
inline constexpr int kMinKeepCount = 1;
inline constexpr int kMaxKeepCount = 100;
inline constexpr uint32_t kPbkdf2Iterations = 100000;
inline constexpr uint32_t kHttpConnectTimeoutMs = 10000;
inline constexpr uint32_t kHttpRequestTimeoutMs = 20000;
inline constexpr size_t kMaxBackupPayloadBytes = 64u * 1024u * 1024u; // 64 MB 明文载荷安全上限（兼容剪贴板图片并防恶意 OOM）
inline constexpr size_t kMaxBackupWireBytes = 96u * 1024u * 1024u;    // 96 MB 传输/落盘安全上限（兼容 AES-GCM Base64 外层信封膨胀）

inline constexpr int kMinClipboardMaxImageKb = 64;
inline constexpr int kMaxClipboardMaxImageKb = 16384;
inline constexpr int kDefaultClipboardMaxImageKb = 2048;
inline constexpr int kMinClipboardMaxTotalImageMb = 1;
inline constexpr int kMaxClipboardMaxTotalImageMb = 48;
inline constexpr int kDefaultClipboardMaxTotalImageMb = 16;
inline constexpr int kMinClipboardMaxItems = 10;
inline constexpr int kMaxClipboardMaxItems = 5000;
inline constexpr int kDefaultClipboardMaxItems = 500;

enum class BackupProviderType {
    None = 0,
    Folder = 1,
    WebDav = 2,
    S3 = 3,
};

/// 统一备份/导入/恢复作用域配置（云备份与本地 .t3kpack 导入导出 100% 共享）
struct BackupScope {
    bool includeSettings = true;          // 基础设置、快捷键、手势规则、默认窗口尺寸、划词搜索引擎、动作流、超级面板、文本扩展短语、翻译历史/生词本与 WindowKit
    bool includeGestureScripts = true;    // 自定义手势 Lua 脚本 (gestures/scripts/*.lua)
    bool includeTodo = true;              // To Do 待办数据库快照 (todo.db.json + 已重放 WAL)
    bool includeClipboard = false;        // 历史剪贴板总开关（默认关闭，用户可按类型精细勾选）
    bool includeApiSecrets = false;       // 翻译/VLM OCR 大模型 API 密钥（仅在开启端到端 AES-256-GCM 加密时跨机重封装）
    bool preserveMachineLocalPaths = true;// 还原时保留目标机本地专属绝对保存路径（避免跨盘符覆盖，默认窗口尺寸仍正常同步）
    bool clipboardText = true;            // 纯文本 / 富文本 / HTML
    bool clipboardColor = true;           // 颜色条目
    bool clipboardImage = false;          // 图片条目（受体积上限护栏保护）
    bool clipboardFile = false;           // 文件路径引用（仅同步路径元数据，绝不拷贝实体大文件）
    int clipboardMaxImageKb = kDefaultClipboardMaxImageKb;           // 单张图片最大同步体积 (KB, 64..16384)
    int clipboardMaxTotalImageMb = kDefaultClipboardMaxTotalImageMb; // 剪贴板图片总同步上限 (MB, 1..48)
    int clipboardMaxItems = kDefaultClipboardMaxItems;               // 剪贴板最多同步最近 N 条 (10..5000)
};

/// 剪贴板各分类条目统计
struct ClipboardBackupCounts {
    int text = 0;
    int color = 0;
    int image = 0;
    int file = 0;
    int skippedImages = 0;
};

/// 备份包内容预览摘要（供导入/恢复前展示所含模块与精确条数）
struct BackupPackageSummary {
    std::string format;
    int schemaVersion = 0;
    int minReaderVersion = 0;
    int configSchemaVersion = 0;
    bool encrypted = false;
    bool requiresPassphrase = false;
    std::string appVersion;
    std::string exportedAt;
    std::string machineName;
    std::string contentFingerprint;
    BackupScope scope;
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
    ClipboardBackupCounts clipboardCounts;
};

/// 解包校验通过后的完整备份载荷
struct ExtractedBackupPackage {
    BackupPackageSummary summary;
    nlohmann::json configJson = nlohmann::json::object();
    nlohmann::json portableSecretsJson = nlohmann::json::object();
    nlohmann::json textExpanderRulesJson;
    nlohmann::json translateHistoryJson;
    nlohmann::json translateVocabJson;
    nlohmann::json customScriptsJson = nlohmann::json::object();
    nlohmann::json todoDbJson = nlohmann::json::object();
    nlohmann::json clipboardJson = nlohmann::json::object();
};

struct CloudBackupSettings {
    bool enabled = false;
    BackupProviderType provider = BackupProviderType::Folder;
    bool autoBackupOnExit = false;
    int keepCount = kDefaultKeepCount;
    bool encryptionEnabled = false;

    // 统一同步作用域配置（云备份与本地导出共享单一事实源）
    BackupScope scope;

    // 1. 同步文件夹（OneDrive / Google Drive / Dropbox / iCloud / 任意本地目录）
    std::string folderPath;

    // 2. WebDAV（坚果云 / Nextcloud / OwnCloud / NAS / Alist）
    std::string webdavUrl;
    std::string webdavUsername;
    bool hasWebdavPassword = false;

    // 3. S3 兼容对象存储（Cloudflare R2 / AWS S3 / MinIO / 阿里云 OSS / 腾讯云 COS）
    std::string s3Endpoint;
    std::string s3Region = "auto";
    std::string s3Bucket;
    std::string s3Prefix = "tools3000-backups/";
    std::string s3AccessKeyId;
    bool s3ForcePathStyle = true;
    bool hasS3SecretKey = false;

    // 端到端加密口令是否已设置（永不向前端回传明文口令）
    bool hasEncryptionPassphrase = false;

    // 最近一次备份与双向手动同步水位元数据
    std::string lastBackupAtIso;
    std::string lastBackupStatus;
    std::string lastBackupFile;
    std::string lastSyncedAtIso;
    std::string lastSyncedSnapshotId;
    std::string lastSyncedConfigSha256;
};

struct CloudBackupSecretUpdates {
    bool updateWebdavPassword = false;
    std::string webdavPassword;
    bool updateS3SecretKey = false;
    std::string s3SecretKey;
    bool updateEncryptionPassphrase = false;
    std::string encryptionPassphrase;
};

struct ResolvedBackupConfig {
    CloudBackupSettings settings;
    std::string webdavPassword;
    std::string s3SecretKey;
    std::string encryptionPassphrase;
};

struct BackupSnapshotEntry {
    std::string id;           // 唯一标识符（文件名或对象 Key）
    std::string fileName;     // 展示文件名
    uint64_t sizeBytes = 0;
    std::string modifiedAtIso;
    bool encrypted = false;
};

struct DetectedSyncFolder {
    std::string providerId;   // onedrive | google-drive | dropbox | icloud | nutstore
    std::string label;        // 展示名称
    std::string path;         // 推荐备份目标子目录（如 C:\Users\...\OneDrive\Tools3000Backups）
};

struct BackupOperationResult {
    bool success = false;
    std::string errorCode;
    std::string message;
    std::string snapshotName;
    std::string preRestoreBackupPath;
    std::string preRestoreTodoBackupPath;
    std::string preRestoreTextExpanderBackupPath;
    std::string preRestoreTranslateHistoryBackupPath;
    uint64_t bytesTransferred = 0;
    int prunedCount = 0;
    int restoredGestureScripts = 0;
    int restoredTodoTasks = 0;
    int restoredClipboardItems = 0;
    int restoredTextExpanderRules = 0;
    int restoredTranslateHistory = 0;
    int restoredTranslateVocab = 0;
    int restoredApiSecrets = 0;
    std::string syncState;                // in_sync | push_recommended | pull_recommended | conflict | no_remote
    std::string syncDirection;            // push | pull | none | conflict
    std::string remoteLatestSnapshotId;
    std::string remoteLatestModifiedAt;
    std::string remoteLatestMachine;
    std::string remoteLatestAppVersion;
    bool localHasUnsyncedChanges = false;
    bool remoteHasNewerSnapshot = false;
    bool hasSummary = false;
    BackupPackageSummary summary;
    std::vector<BackupSnapshotEntry> snapshots;
};

/// 退出自动备份安全守卫决策（防无变更重复推送与跨设备远端新快照覆盖冲突）
enum class AutoBackupExitAction {
    ProceedUpload = 0,
    SkipDisabledOrIncomplete = 1,
    SkipNoLocalChanges = 2,
    SkipRemoteConflict = 3,
    SkipRemoteCheckFailed = 4,
};

struct AutoBackupExitEvaluation {
    AutoBackupExitAction action = AutoBackupExitAction::SkipDisabledOrIncomplete;
    std::string reason;
    std::string remoteLatestSnapshotId;
};

}  // namespace tools3000::core::backup

#endif  // TOOLS3000_CORE_BACKUP_CONFIGBACKUPTYPES_H

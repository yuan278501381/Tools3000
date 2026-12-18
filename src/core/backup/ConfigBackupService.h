#pragma once
// ─────────────────────────────────────────────────────────────────────────────
// ConfigBackupService.h — 统一 .t3kpack v2 全量可配置备份与云同步领域门面服务
//
// 核心架构 (SSOT + DIP):
//   1. 统一打包/加密/解包/保险快照/按作用域还原管线，本地导入导出与云备份 100% 复用；
//   2. 支持三大云传输策略：同步盘目录 / WebDAV / S3 (AWS SigV4)；
//   3. 严格零反向依赖 (DIP)：通过 ClipboardBackupProvider / TodoReloadCallback 注入业务模块；
//   4. 向下 100% 兼容读取 v2 (.t3kpack / .enc.t3kpack)、v1 (.t3kbak / .enc.t3kbak) 与裸 config.json；
//   5. 安全保障：凭据 100% DPAPI 加密存储、导出剔除 /backup 凭据子树、恢复前强制留存 pre-restore 保险备份。
// ─────────────────────────────────────────────────────────────────────────────

#ifndef TOOLS3000_CORE_BACKUP_CONFIGBACKUPSERVICE_H
#define TOOLS3000_CORE_BACKUP_CONFIGBACKUPSERVICE_H

#include "core/backup/ConfigBackupTypes.h"
#include "core/utils/Export.h"

#include <nlohmann/json.hpp>

#include <filesystem>
#include <functional>
#include <mutex>
#include <string>
#include <string_view>
#include <vector>

namespace tools3000::core::backup {

/// 依赖倒置 (DIP) 剪贴板快照导出/导入提供者接口（严禁 core/backup 反向依赖 clipboard 模块）
struct ClipboardBackupProvider {
    std::function<bool(
        const BackupScope& scope,
        nlohmann::json& outClipboardPayload,
        std::string& outError)> exportSnapshot;
    std::function<bool(
        const BackupScope& scope,
        const nlohmann::json& clipboardPayload,
        int& outImportedCount,
        std::string& outError)> importSnapshot;
};

/// 依赖倒置 (DIP) To Do 数据恢复后热重载通知回调
struct TodoReloadCallback {
    std::function<void()> onTodoRestored;
};

/// 依赖倒置 (DIP) 配置恢复/导入/重置后的宿主热重载回调（同步动作流/超级面板热键与文本扩展器规则）
struct PostConfigSyncCallback {
    std::function<void(const char* source)> onPostConfigSync;
};

class TOOLS3000CORE_API ConfigBackupService final {
public:
    static ConfigBackupService& instance();

    static std::string providerToString(BackupProviderType provider);
    static BackupProviderType providerFromString(std::string_view value);
    static BackupScope sanitizeScope(const BackupScope& raw);

    /// 注册/注销剪贴板备份提供者与 To Do 恢复重载回调（线程安全；析构/停机时应传空结构体注销）
    void setClipboardBackupProvider(ClipboardBackupProvider provider);
    ClipboardBackupProvider getClipboardBackupProvider() const;
    void setTodoReloadCallback(TodoReloadCallback callback);
    TodoReloadCallback getTodoReloadCallback() const;
    void setPostConfigSyncCallback(PostConfigSyncCallback callback);
    PostConfigSyncCallback getPostConfigSyncCallback() const;
    /// 在 syncRuntimeSettingsFromConfig 收尾阶段触发已注册的宿主热重载回调（线程安全、异常隔离）
    void notifyPostConfigSync(const char* source) const;

    CloudBackupSettings getSettings() const;
    bool saveSettings(const CloudBackupSettings& next, const CloudBackupSecretUpdates& secrets);

    /// 解析当前有效运行配置（含 DPAPI 解密后的内存凭据），并可按前端草稿增量覆盖用于实时「测试连接」
    ResolvedBackupConfig resolveRuntimeConfig(const nlohmann::json* draftOverride = nullptr) const;

    /// 自动探测本机已挂载的 OneDrive / Google Drive / Dropbox / iCloud / 坚果云同步目录
    static std::vector<DetectedSyncFolder> detectLocalSyncFolders();

    /// 只读读取并完整重放 <dataDir>/todo/todo.db.json + todo.wal.jsonl，输出压实后的完整 TodoDatabase JSON
    static bool loadCompactedTodoDatabase(
        const std::filesystem::path& dataDir,
        nlohmann::json& outTodoDb);

    /// 构建版本化快照 JSON（兼容旧 2 参入口，默认使用 BackupScope{} 默认配置）
    static nlohmann::json buildSnapshotEnvelope(
        const nlohmann::json& fullConfigJson,
        const std::filesystem::path& dataDir);

    /// 构建 .t3kpack v2 可配置全量快照 JSON（支持设置 / Lua 手势脚本 / To Do / 剪贴板 / 加密大模型密钥）
    static nlohmann::json buildSnapshotEnvelope(
        const nlohmann::json& fullConfigJson,
        const std::filesystem::path& dataDir,
        const BackupScope& scope,
        const ClipboardBackupProvider* clipboardProvider = nullptr,
        std::string* outClipboardWarning = nullptr,
        bool allowPortableApiSecrets = false);

    /// 预览备份包字节内容摘要（支持 v2 / v1 / 裸 config.json；未提供口令的加密包返回 requiresPassphrase=true）
    static bool inspectPackageBytes(
        const std::string& rawOrEncryptedBytes,
        const std::string& passphraseUtf8,
        BackupPackageSummary& outSummary,
        std::string& outError);

    /// 预览本地备份文件内容摘要（自动应用安全文件大小护栏）
    static bool inspectLocalPackageFile(
        const std::filesystem::path& sourceFile,
        const std::string& passphraseUtf8,
        BackupPackageSummary& outSummary,
        std::string& outError);

    /// 统一校验并提取完整备份包（无缝兼容 v2 .t3kpack / v1 .t3kbak / 旧版裸 config.json）
    static bool verifyAndExtractPackage(
        const std::string& rawOrEncryptedBytes,
        const std::string& passphraseUtf8,
        ExtractedBackupPackage& outPackage,
        std::string& outError);

    /// 兼容旧版提取接口（校验完整性并提取纯净配置 JSON 与自定义脚本集合）
    static bool verifyAndExtractSnapshot(
        const std::string& rawOrEncryptedBytes,
        const std::string& passphraseUtf8,
        nlohmann::json& outConfigJson,
        nlohmann::json& outCustomScriptsJson,
        std::string& outError);

    /// 本地 .t3kpack 导出/导入显式参数化入口（供隔离目录单元测试与自定义路径复用）
    static BackupOperationResult exportLocalPackage(
        const std::filesystem::path& targetFile,
        const BackupScope& scope,
        bool encrypt,
        const std::string& passphraseUtf8,
        const nlohmann::json& fullConfigJson,
        const std::filesystem::path& dataDir,
        const ClipboardBackupProvider* clipboardProvider = nullptr);

    static BackupOperationResult importLocalPackage(
        const std::filesystem::path& sourceFile,
        const BackupScope& restoreScope,
        const std::string& passphraseUtf8,
        const std::filesystem::path& targetConfigFile,
        const std::filesystem::path& dataDir,
        const nlohmann::json& currentLocalBackupSubtree,
        const ClipboardBackupProvider* clipboardProvider = nullptr,
        const TodoReloadCallback* todoReloadCallback = nullptr);

    /// 实例级本地 .t3kpack 导出/导入入口（自动关联当前 ConfigManager、数据目录与已注册回调）
    BackupOperationResult exportLocalPackageNow(
        const std::filesystem::path& targetFile,
        const BackupScope& scope,
        bool encrypt,
        const std::string& passphraseUtf8 = {});

    BackupOperationResult importLocalPackageNow(
        const std::filesystem::path& sourceFile,
        const BackupScope& restoreScope,
        const std::string& passphraseUtf8 = {});

    BackupOperationResult testConnection(const nlohmann::json* draftOverride = nullptr) const;
    BackupOperationResult backupNow();
    BackupOperationResult checkSyncStatus(const nlohmann::json* draftOverride = nullptr) const;
    BackupOperationResult syncNow(
        const std::string& direction = "auto",
        const std::string& passphraseOverride = {},
        const nlohmann::json* draftOverride = nullptr);
    BackupOperationResult listSnapshots(const nlohmann::json* draftOverride = nullptr) const;
    BackupOperationResult inspectRemoteSnapshot(
        const std::string& snapshotId,
        const std::string& passphraseOverride = {},
        const nlohmann::json* draftOverride = nullptr) const;
    BackupOperationResult restoreSnapshot(
        const std::string& snapshotId,
        const std::string& passphraseOverride = {},
        const BackupScope* restoreScopeOverride = nullptr);

    /// 显式参数化云备份/列表/恢复端到端入口（供隔离目录单元测试与自动实机回归使用）
    static BackupOperationResult backupWithConfig(
        const ResolvedBackupConfig& resolved,
        const nlohmann::json& fullConfigJson,
        const std::filesystem::path& dataDir,
        const ClipboardBackupProvider* clipboardProvider = nullptr);

    static BackupOperationResult listWithConfig(const ResolvedBackupConfig& resolved);

    static BackupOperationResult checkSyncStatusWithConfig(
        const ResolvedBackupConfig& resolved,
        const nlohmann::json& fullConfigJson);

    static BackupOperationResult restoreWithConfig(
        const ResolvedBackupConfig& resolved,
        const std::string& snapshotId,
        const std::string& passphraseOverride,
        const std::filesystem::path& targetConfigFile,
        const std::filesystem::path& dataDir,
        const nlohmann::json& currentLocalBackupSubtree,
        const BackupScope* restoreScopeOverride = nullptr,
        const ClipboardBackupProvider* clipboardProvider = nullptr,
        const TodoReloadCallback* todoReloadCallback = nullptr);

    /// 退出自动备份纯可测守卫评估：先做配置指纹 + 作用域数据文件 mtime 防重，再快检远端新快照防覆盖冲突
    static AutoBackupExitEvaluation evaluateAutoBackupOnExitWithConfig(
        const ResolvedBackupConfig& resolved,
        const nlohmann::json& fullConfigJson,
        const std::filesystem::path& dataDir);

    /// 程序退出冷路径调用：仅当用户主动开启 enabled + autoBackupOnExit 且通过防重与无冲突校验时静默备份一次
    void runAutoBackupOnExitIfEnabled();

    /// JSON 序列化辅助（供 MessageBridge IPC 与前端直接复用）
    static nlohmann::json scopeToJson(const BackupScope& scope);
    static BackupScope scopeFromJson(const nlohmann::json& jsonObj, const BackupScope& fallback = {});
    static nlohmann::json summaryToJson(const BackupPackageSummary& summary);
    static nlohmann::json settingsToJson(const CloudBackupSettings& s);
    static nlohmann::json resultToJson(const BackupOperationResult& r);
    static nlohmann::json detectedFoldersToJson(const std::vector<DetectedSyncFolder>& folders);

private:
    ConfigBackupService();
    ~ConfigBackupService();
    ConfigBackupService(const ConfigBackupService&) = delete;
    ConfigBackupService& operator=(const ConfigBackupService&) = delete;

    mutable std::mutex m_opMutex;
    mutable std::mutex m_providerMutex;
    ClipboardBackupProvider m_clipboardProvider;
    TodoReloadCallback m_todoReloadCallback;
    PostConfigSyncCallback m_postConfigSyncCallback;
};

}  // namespace tools3000::core::backup

#endif  // TOOLS3000_CORE_BACKUP_CONFIGBACKUPSERVICE_H

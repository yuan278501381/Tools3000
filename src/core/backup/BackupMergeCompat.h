#pragma once
// ─────────────────────────────────────────────────────────────────────────────
// BackupMergeCompat.h — 备份包版本前后向兼容、配置受控深度合并、本机专属字段保护
//                       与翻译/OCR 大模型 API 密钥跨机 DPAPI 可移植重封装 (SSOT)
//
// 架构职责：
//   1. 纯领域模块，严禁反向依赖 translate / ocr / clipboard / ui 业务模块；
//   2. 为 ConfigBackupService 提供 Additive-Only 版本门控与幂等配置迁移链；
//   3. 保障旧版本恢复到新版本时保留新功能配置、新版本包声明 minReaderVersion<=当前版本时可平滑降级读取；
//   4. 端到端加密时安全解封/重封大模型 API Key，明文模式下严格剥离源机 DPAPI 密文且不破坏目标机本地密钥。
// ─────────────────────────────────────────────────────────────────────────────

#ifndef TOOLS3000_CORE_BACKUP_BACKUPMERGECOMPAT_H
#define TOOLS3000_CORE_BACKUP_BACKUPMERGECOMPAT_H

#include "core/backup/ConfigBackupTypes.h"
#include "core/utils/Export.h"

#include <nlohmann/json.hpp>

#include <filesystem>
#include <string>
#include <string_view>

namespace tools3000::core::backup {

struct ConfigMergeOptions {
    bool preserveMachineLocalPaths = true;
    bool applyPortableApiSecrets = false;
};

struct ConfigMergeResult {
    nlohmann::json mergedConfig = nlohmann::json::object();
    int restoredApiSecrets = 0;
    int preservedLocalPaths = 0;
};

class TOOLS3000CORE_API BackupMergeCompat final {
public:
    /// 校验 v2+ 备份包版本兼容性（Additive-Only：支持未来 schemaVersion>=2 且 minReaderVersion<=当前版本）
    static bool isSupportedV2Schema(
        std::string_view format,
        int schemaVersion,
        int minReaderVersion,
        std::string& outError);

    /// 将当前机 config.json 中的翻译/OCR 大模型 API 密钥剥离（防止不可跨机解密的本机 DPAPI 密文写入普通配置）
    /// 若 allowExtractPlainSecrets == true（仅在端到端 AES-256-GCM 加密启用时允许！），同步提取明文至 outPortableSecrets。
    static int sanitizeAndExtractApiSecrets(
        nlohmann::json& inOutConfig,
        bool allowExtractPlainSecrets,
        nlohmann::json& outPortableSecrets);

    /// 计算规范化配置指纹（剔除 /backup、/update、DPAPI 本机密文与本机专属绝对路径噪声，用于跨机变更检测）
    static std::string computeNormalizedConfigFingerprint(const nlohmann::json& fullConfigJson);

    /// 对恢复包内的旧版配置执行幂等向前迁移（保障历史版本配置平滑升维）
    static void migrateRestoredConfigSchema(nlohmann::json& inOutConfig);

    /// 受控深度合并恢复配置：
    ///   - 以 localConfig 为基座递归合并对象子树（保留本机已有但旧快照缺失的新功能字段）；
    ///   - 规则列表/数组（手势/动作流/搜索引擎/窗口布局等）按快照整体语义更新，避免旧规则残留；
    ///   - 永远保留本机 /backup 与 /update；保护目标机已有 API 密钥并在允许时使用目标机 DPAPI 重新封装 portableSecrets；
    ///   - 当 preserveMachineLocalPaths 为 true 时保留本机专属绝对路径，同时完整同步默认窗口尺寸等通用偏好。
    static ConfigMergeResult mergeRestoredConfigJson(
        const nlohmann::json& localConfig,
        const nlohmann::json& restoredConfig,
        const nlohmann::json& currentLocalBackupSubtree,
        const nlohmann::json& portableSecrets,
        const ConfigMergeOptions& options);

    /// 通用 "dpapi:<base64>" 当前用户加密/解密原语（与 TranslationService / OcrEngine 存储格式 100% 字节级兼容）
    static bool protectAppSecretDpapi(std::string_view plainSecret, std::string& outStored);
    static bool unprotectAppSecretDpapi(std::string_view storedSecret, std::string& outPlain);

    /// 结构化合并 `backup.saveSettings` 入参：
    /// 当 `preserveEmptyConnectionFields` 或 `fromSyncAction` 为 true 时，空连接字段绝不擦除硬盘已有非空凭据
    static void applySettingsUpdateParams(
        const CloudBackupSettings& current,
        const nlohmann::json& params,
        CloudBackupSettings& outNext,
        CloudBackupSecretUpdates& outSecrets);

    /// 检查当前备份作用域涵盖的本地附属数据文件（To Do / Lua 脚本 / 文本短语 / 翻译记录 / 剪贴板）
    /// 是否晚于上次同步时间 `lastSyncedAtIso` 发生修改，防止退出自动备份指纹防重误跳过待办等增量变更
    static bool hasScopeDataModifiedAfterSync(
        const BackupScope& scope,
        const std::filesystem::path& dataDir,
        std::string_view lastSyncedAtIso);

    /// 退出自动备份本地守卫（凭据完整性 + 配置指纹与作用域文件防重）：
    /// 返回 true 表示本机存在待同步变更可继续远端检查；返回 false 时由 outDecision 给出跳过原因
    static bool checkAutoBackupExitLocalGuard(
        const ResolvedBackupConfig& resolved,
        const nlohmann::json& fullConfigJson,
        const std::filesystem::path& dataDir,
        AutoBackupExitEvaluation& outDecision);
};

}  // namespace tools3000::core::backup

#endif  // TOOLS3000_CORE_BACKUP_BACKUPMERGECOMPAT_H

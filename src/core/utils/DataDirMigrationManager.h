#pragma once
// ─────────────────────────────────────────────────────────────────────────────
// DataDirMigrationManager.h — 标准安装模式自定义数据目录预检与两阶段冷迁移引擎
//
// 职责:
//   1. 6 重前置安全体检 (inspectTarget)：拦截便携模式、UNC、盘符根、系统受保护目录、
//      自身/子目录/父目录循环、不信任重解析点、不可写与空间不足，并自动探测目标目录现有数据；
//   2. 独立进程两阶段冷迁移事务 (executeMigrationJob / runWorkerFromJobFile)：
//      等待父进程与伴生宿主退出 -> 白名单安全复制 -> 关键文件字节级校验 ->
//      原子切换 HKCU\Software\Tools3000\DataDir 指针 -> 仅清扫白名单托管条目；
//   3. 支持可注入 registrySubKey，确保单元测试 100% 隔离不污染真实用户注册表。
// ─────────────────────────────────────────────────────────────────────────────

#ifndef TOOLS3000_CORE_UTILS_DATADIRMIGRATIONMANAGER_H
#define TOOLS3000_CORE_UTILS_DATADIRMIGRATIONMANAGER_H

#include "core/utils/Export.h"

#include <windows.h>

#include <cstdint>
#include <filesystem>
#include <optional>
#include <string>
#include <vector>

#include <nlohmann/json.hpp>

namespace tools3000::core {

/// 自定义数据目录目标预检输入参数
struct DataDirInspectInput {
    std::filesystem::path currentDir;
    std::filesystem::path rawTargetDir;
    bool isPortable = false;
    std::filesystem::path defaultDir;
    std::filesystem::path exeDir;
    bool resetToDefault = false;
    /// 单元测试专用：非空时替代磁盘剩余空间查询以确定性覆盖空间不足路径
    std::optional<uint64_t> simulatedTargetFreeBytesForTest;
};

/// 自定义数据目录目标预检结构化结果（与前端 JSON RPC 契约 1:1 映射）
struct DataDirInspectResult {
    bool ok = false;
    std::string reason;
    std::string reasonMessage;
    std::filesystem::path currentDir;
    std::filesystem::path rawTargetDir;
    std::filesystem::path effectiveTargetDir;
    std::filesystem::path adoptDir;
    bool hasExistingData = false;
    bool requiresSubdir = false;
    bool canAdopt = false;
    bool canMigrate = false;
    uint64_t sourceBytes = 0;
    uint64_t targetFreeBytes = 0;
};

/// 两阶段冷迁移作业契约（落盘为 %TEMP%\Tools3000_migrate_<pid>.json）
struct DataDirMigrationJob {
    std::string mode; // "migrate" | "adopt" | "reset_default"
    std::filesystem::path sourceDir;
    std::filesystem::path targetDir;
    DWORD parentPid = 0;
    std::filesystem::path relaunchExe;
    bool cleanupSource = true;
    bool waitForParent = true;
    std::filesystem::path resultFilePath;
};

/// 两阶段冷迁移执行结果（落盘为 %TEMP%\Tools3000_migrate_result.json）
struct DataDirMigrationResult {
    bool ok = false;
    std::string mode;
    std::filesystem::path targetDir;
    std::string errorCode;
    std::string errorMessage;
    uint64_t copiedFiles = 0;
    uint64_t copiedBytes = 0;
    std::vector<std::string> warnings;
};

class TOOLS3000CORE_API DataDirMigrationManager final {
public:
    DataDirMigrationManager() = delete;

    static constexpr const wchar_t* kDefaultRegistrySubKey = L"Software\\Tools3000";
    static constexpr const wchar_t* kRegistryValueName = L"DataDir";
    static constexpr const wchar_t* kDefaultSubdirName = L"Tools3000Data";
    static constexpr uint64_t kSpaceSafetyMarginBytes = 64ULL * 1024ULL * 1024ULL;
    static constexpr DWORD kMaxParentWaitMs = 15000u;

    /// 执行 6 重前置安全体检与目标目录状态探测（零磁盘残留副作用）
    static DataDirInspectResult inspectTarget(const DataDirInspectInput& input);

    /// 将预检结果序列化为前端共享 JSON RPC 契约对象
    static nlohmann::json inspectResultToJson(const DataDirInspectResult& result);

    /// 执行两阶段冷迁移事务（复制 -> 校验 -> 原子切换 HKCU -> 白名单清理源目录 -> 写结果）
    static DataDirMigrationResult executeMigrationJob(
        const DataDirMigrationJob& job,
        const std::wstring& registrySubKey = kDefaultRegistrySubKey);

    /// --migrate-data-dir <job.json> 独立冷迁移 Worker 入口（返回进程退出码：0=成功，非0=失败）
    static int runWorkerFromJobFile(
        const std::filesystem::path& jobFilePath,
        const std::wstring& registrySubKey = kDefaultRegistrySubKey);

    /// 获取默认迁移结果通知文件路径 (%TEMP%\Tools3000_migrate_result.json)
    static std::filesystem::path defaultResultFilePath();

    /// 原子写入迁移作业 JSON 文件
    static bool writeJobFile(
        const std::filesystem::path& jobFilePath,
        const DataDirMigrationJob& job);

    /// 读取并解析迁移作业 JSON 文件
    static std::optional<DataDirMigrationJob> readJobFile(
        const std::filesystem::path& jobFilePath);

    /// 原子写入迁移结果 JSON 文件
    static bool writeResultFile(
        const std::filesystem::path& resultFilePath,
        const DataDirMigrationResult& result);

    /// 读取并解析迁移结果 JSON 文件
    static std::optional<DataDirMigrationResult> readResultFile(
        const std::filesystem::path& resultFilePath);

    /// 以 DETACHED_PROCESS 独立拉起冷迁移子进程：Tools3000.exe --migrate-data-dir "<job.json>"
    static bool spawnMigrationWorker(
        const std::filesystem::path& exePath,
        const std::filesystem::path& jobFilePath,
        DWORD* outError = nullptr);

    /// 原子写入 HKCU\<registrySubKey>\DataDir (REG_SZ)
    static bool writeCustomDataDirPointer(
        const std::filesystem::path& targetDir,
        const std::wstring& registrySubKey = kDefaultRegistrySubKey);

    /// 删除 HKCU\<registrySubKey>\DataDir 值（不存在视为幂等成功）
    static bool clearCustomDataDirPointer(
        const std::wstring& registrySubKey = kDefaultRegistrySubKey);

    /// 读取 HKCU\<registrySubKey>\DataDir 值
    static std::optional<std::filesystem::path> readCustomDataDirPointer(
        const std::wstring& registrySubKey = kDefaultRegistrySubKey);
};

}  // namespace tools3000::core

#endif  // TOOLS3000_CORE_UTILS_DATADIRMIGRATIONMANAGER_H

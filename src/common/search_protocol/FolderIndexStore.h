#pragma once
// ─────────────────────────────────────────────────────────────────────────────
// FolderIndexStore.h — 网络盘 / UNC / 自定义目录独立紧凑二进制快照持久化 (Issue #363)
//
// 职责：
//   1. 定义外部文件夹索引记录与快照数据结构，供 Tools3000_Service 与 UserFolderIndexWorker
//      双向单一事实源复用（下沉至公共基础层 common/search_protocol，杜绝跨插件横向耦合）；
//   2. 提供独立紧凑二进制快照格式 T3KFIDX1（FNV-1a 64-bit + IEEE CRC32 双校验 +
//      防重解析点原子落盘），彻底隔离于本地 NTFS 的 EASYDB03 零拷贝 mmap 快照；
//   3. 支持断网/NAS 离线状态下毫秒级加载历史缓存，实现 Everything 1.5 离线保留缓存语义。
// ─────────────────────────────────────────────────────────────────────────────

#ifndef TOOLS3000_COMMON_SEARCH_PROTOCOL_FOLDERINDEXSTORE_H
#define TOOLS3000_COMMON_SEARCH_PROTOCOL_FOLDERINDEXSTORE_H

#include <cstdint>
#include <filesystem>
#include <string>
#include <string_view>
#include <vector>

namespace tools3000::service::folder_index {

/// 单条外部文件夹 / 网络盘 / UNC 索引记录（扫描阶段一次取齐全部元数据，搜索热路径 0 网络 I/O）
struct ExternalFolderRecord {
    uint64_t id = 0;
    uint64_t parentId = 0;
    std::wstring fileName;
    bool isDirectory = false;
    uint32_t attributes = 0;
    uint64_t fileSize = 0;
    uint64_t creationTime = 0;
    uint64_t lastWriteTime = 0;
};

/// 外部文件夹完整持久化快照载体
struct ExternalFolderSnapshot {
    std::string folderId;
    std::wstring rootPath;      // 规范化带尾斜杠路径（Z:\ / \\NAS\Media\ / D:\Work\）
    std::wstring displayLabel;  // 展示名称
    std::wstring remoteUnc;     // 映射网络盘对应的远程 UNC（可为空）
    bool isNetworkDrive = false;
    uint64_t lastSyncEpochSec = 0;
    std::vector<ExternalFolderRecord> records;
};

/// 外部快照安全体积硬上限（256 MiB，防损坏或恶意文件引发 OOM）
inline constexpr uint64_t kMaxFolderSnapshotBytes = 256ULL * 1024ULL * 1024ULL;
/// 外部快照单卷记录条数硬上限（1000 万条）
inline constexpr uint64_t kMaxFolderSnapshotRecords = 10'000'000ULL;

/// 为指定 folderKey/folderId 生成确定的快照文件路径：<snapshotDir>\<16位hex>.t3kfidx
[[nodiscard]] std::filesystem::path snapshotPathForFolder(
    const std::filesystem::path& snapshotDir,
    std::string_view folderKeyOrId);

/// 原子序列化并落盘外部文件夹快照（带 FNV-1a 64-bit + CRC32 双校验与 FlushFileBuffers）
[[nodiscard]] bool saveFolderSnapshot(
    const std::filesystem::path& snapshotFilePath,
    const ExternalFolderSnapshot& snapshot);

/// 校验并反序列化外部文件夹快照（发现魔数/版本/边界/双校验和异常安全返回 false，绝不抛异常）
[[nodiscard]] bool loadFolderSnapshot(
    const std::filesystem::path& snapshotFilePath,
    ExternalFolderSnapshot& outSnapshot);

/// 安全删除指定外部文件夹快照文件（文件不存在时亦返回 true）
bool deleteFolderSnapshot(const std::filesystem::path& snapshotFilePath) noexcept;

}  // namespace tools3000::service::folder_index

#endif  // TOOLS3000_COMMON_SEARCH_PROTOCOL_FOLDERINDEXSTORE_H

#pragma once
// ─────────────────────────────────────────────────────────────────────────────
// FolderIndexPipeHandlers.h — 外部文件夹(UNC/NAS/自定义目录)管道协议处理与活跃卷筛选器
//
// 职责：
//   1. 维护外部文件夹分块同步暂存会话表（遵守单帧 < 1MB 管道约束，Commit 时原子换表）；
//   2. 处理 folderIndexBegin/Chunk/Commit/Delta/SetState/Remove/Status 全部 7 条管道指令；
//   3. 统一筛选参与搜索/视口的活跃卷集合（本地卷 + 映射网络盘 + UNC + 自定义目录去重）；
//   4. 提供卷遥测聚合、部分就绪度判定与物理拔出卷清理（严守外部卷离线缓存保留铁律）。
// ─────────────────────────────────────────────────────────────────────────────

#ifndef TOOLS3000_SERVICE_FOLDERINDEXPIPEHANDLERS_H
#define TOOLS3000_SERVICE_FOLDERINDEXPIPEHANDLERS_H

#include "MftParser.h"
#include "VolumeIndexPolicy.h"

#include <nlohmann/json.hpp>

#include <cstddef>
#include <cstdint>
#include <functional>
#include <memory>
#include <shared_mutex>
#include <string>
#include <string_view>
#include <vector>

namespace tools3000::service::folder_pipe {

/// 服务层注入的最小上下文（与 main.cpp 全局状态解耦，零反向依赖）
struct FolderIndexPipeContext {
    std::shared_mutex* parsersMutex = nullptr;
    std::vector<std::shared_ptr<MftParser>>* parsers = nullptr;
    std::function<std::vector<std::shared_ptr<MftParser>>()> snapshotParsers;
    std::function<void()> invalidateContentPlanCache;
    std::function<void(const std::string&)> unregisterVolumeNotifyKey;
};

/// 判断管道 action 是否属于外部文件夹索引协议族
[[nodiscard]] bool isFolderIndexPipeAction(std::string_view action) noexcept;

/// 分发并处理 folderIndex* 管道指令；若 action 命中则填充 outResponse 并返回 true
[[nodiscard]] bool tryHandleFolderIndexPipeAction(
    std::string_view action,
    const nlohmann::json& reqJson,
    const FolderIndexPipeContext& ctx,
    nlohmann::json& outResponse);

/// 统一筛选参与搜索/虚拟视口的活跃卷集合（支持本地卷 + 映射网络盘 + UNC + 自定义目录，
/// 自动过滤与本地已就绪 NTFS 卷重叠的自定义子目录防结果双倍重复）
void selectActiveSearchVolumes(
    const std::vector<std::shared_ptr<MftParser>>& allParsers,
    const std::vector<char>& requestedDrives,
    std::vector<std::shared_ptr<MftParser>>& outActiveVolumes,
    std::vector<char>* outIndexingDrives,
    size_t* outTotalIndexed,
    uint64_t* outCombinedGen);

/// 聚合并生成本地索引卷遥测快照（跳过外部文件夹卷，避免混入 MFT/回退计数）
tools3000::service::volume_policy::AggregatedVolumeTelemetry collectAggregatedVolumeTelemetry(
    const std::vector<std::shared_ptr<MftParser>>& parsers,
    const std::vector<std::string>& excludedVolumeKeys,
    bool searchIndexReady);

/// 结合外部文件夹卷就绪度评估当前查询放行状态
tools3000::service::volume_policy::PartialQueryReadiness evaluateQueryReadinessWithExternal(
    const std::vector<std::shared_ptr<MftParser>>& parsers,
    bool parsersAssembled,
    const std::vector<char>& requestedDrives,
    bool initialWorkersActive);

/// 清理已热拔出的物理卷或挂载点卷（严格保留全部外部文件夹/网络盘离线缓存卷）
size_t pruneRemovedVolumes(const FolderIndexPipeContext& ctx);

}  // namespace tools3000::service::folder_pipe

#endif  // TOOLS3000_SERVICE_FOLDERINDEXPIPEHANDLERS_H

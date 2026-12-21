#pragma once

#include <algorithm>
#include <cstddef>
#include <cstdint>
#include <vector>

namespace tools3000::service {

/// 介质感知的搜索服务磁盘 I/O 与物理内存修剪单一事实源策略：
/// - EASYDB03 零拷贝 mmap：只读文件映射页由内核文件缓存托管，OS 回收页帧直接丢弃，
///   对机械盘 pagefile.sys 写入恒为 0 字节；
/// - SSD：256 MiB 增量 USN 阈值（覆盖跨版本升级与多日积压），100% 优先走极速增量 USN 回放，
///   彻底避免升级重启后误触发全盘 MFT 重扫；
/// - HDD（rotationalHdd=true）：大幅提升增量 USN 回放上限（512 MiB）避免动辄 80s 全盘 MFT 重扫；
///   自动闲置策略（isManualTrim == false）严禁强清工作集——即便全卷已零拷贝 mmap，
///   强清工作集也会将 200~300MB 只读索引页踢出物理工作集，导致下次搜索在机械盘上触发数万次硬缺页
///   （7~25s 卡顿与磁盘满载，Issue #59）；仅在用户显式点击「立即清理内存」(isManualTrim == true) 时放行。
struct ServiceStoragePolicy {
    static constexpr uint64_t kSsdMaxIncrementalUsnSpanBytes = 256ULL * 1024ULL * 1024ULL;
    static constexpr uint64_t kHddMaxIncrementalUsnSpanBytes = 512ULL * 1024ULL * 1024ULL;

    // 启动增量 USN 追平后立即后台压实快照的跨度高水位（64 MiB）：
    // 常规小幅增量（如升级重启期间 1~50 MiB）保留在内存 Delta 层，等正常关机或周期检查点顺带落盘，
    // 彻底消除每次升级重启后 1 秒即全量重写整份 70~300MB Tools3000.db 的写放大风暴。
    static constexpr uint64_t kStartupCatchUpCompactUsnSpanBytes = 64ULL * 1024ULL * 1024ULL;

    static constexpr size_t kSsdMaxSyncCatchUpStatRefresh = 256u;
    static constexpr size_t kHddMaxSyncCatchUpStatRefresh = 64u;

    static constexpr uint32_t kHddUsnReplayYieldEveryBatches = 8u;
    static constexpr uint32_t kHddUsnReplayYieldSleepMs = 1u;

    // 保留常量供兼容引用（历史阈值，HDD 自动修剪现已全面保护 mmap 工作集不被驱逐）
    static constexpr uint64_t kMaxHddMappedPrivateBytesForTrim = 48ULL * 1024ULL * 1024ULL;

    // 闲置期 Delta 自动合并压实阈值：超过该条数自动重写 EASYDB03 并重新切入只读 mmap 归零私有堆
    static constexpr size_t kAutoDeltaCompactRecordThreshold = 32768u;

    // 后台水合单卷 Delta 上限：防止 BackgroundHydrateLoop 将数百万条只读 mmap 记录 CoW 抄回堆内存
    static constexpr size_t kMaxMappedDeltaHydrationRecords = 16384u;

    static constexpr uint64_t maxIncrementalUsnSpanBytes(bool isRotationalDisk) noexcept {
        return isRotationalDisk ? kHddMaxIncrementalUsnSpanBytes : kSsdMaxIncrementalUsnSpanBytes;
    }

    static constexpr size_t maxSyncCatchUpStatRefresh(bool isRotationalDisk) noexcept {
        return isRotationalDisk ? kHddMaxSyncCatchUpStatRefresh : kSsdMaxSyncCatchUpStatRefresh;
    }

    /// 向后兼容两参重载：
    static constexpr bool shouldEvictWorkingSetToPagefile(
        bool pagefileOrDbOnHdd,
        bool isManualTrim) noexcept {
        return isManualTrim || !pagefileOrDbOnHdd;
    }

    /// 介质感知的物理工作集收缩判定（Issue #59 机械盘流畅度铁律）：
    /// - 用户手动触发「立即清理内存」（isManualTrim == true）：始终遵循用户显式意图；
    /// - SSD（pagefileOrDbOnHdd == false）：正常自动收缩工作集；
    /// - HDD（pagefileOrDbOnHdd == true）：自动修剪（isManualTrim == false）一律仅做堆紧缩与查询缓存释放，
    ///   绝不驱逐只读 mmap 索引页，彻底消除每次闲置 2 分钟后再次搜索被迫从机械盘重读数百 MB 的卡顿。
    static constexpr bool shouldEvictWorkingSetToPagefile(
        bool pagefileOrDbOnHdd,
        bool isManualTrim,
        bool allVolumesMapped,
        uint64_t privateBytes) noexcept {
        (void)allVolumesMapped;
        (void)privateBytes;
        return isManualTrim || !pagefileOrDbOnHdd;
    }

    /// 机械盘快照流式写出限速判定：只要目标 DB 所在卷或当前遍历卷任一为 HDD 即启用温和让渡，
    /// 避免 SSD 卷数据高速灌写到 C 盘（HDD）Tools3000.db 时瞬间打满 0 号机械盘队列。
    static constexpr bool shouldThrottleSnapshotWrite(
        bool dbFileOnHdd,
        bool sourceVolumeOnHdd) noexcept {
        return dbFileOnHdd || sourceVolumeOnHdd;
    }

    /// 闲置期高水位再修剪判定：
    /// - SSD 上当后台活动再次将工作集顶高到水位线以上时，按冷却期温和再修剪；
    /// - 系统/DB 位于 HDD 时继续禁止每 2 分钟高频反复空转修剪。
    static constexpr bool shouldTriggerIdleRetrim(
        bool pagefileOrDbOnHdd,
        uint64_t currentWorkingSetBytes,
        uint64_t watermarkBytes) noexcept {
        return !pagefileOrDbOnHdd && currentWorkingSetBytes >= watermarkBytes;
    }

    /// 闲置期是否触发 EASYDB03 Delta 合并压实（将内存 Delta 回写新基线并归零堆内存）
    static constexpr bool shouldCompactDeltaSnapshot(
        size_t totalDeltaRecords,
        bool anyUnmappedPopulatedVolume) noexcept {
        return anyUnmappedPopulatedVolume || totalDeltaRecords >= kAutoDeltaCompactRecordThreshold;
    }

    /// 启动快照挂载 + USN 追平后是否立即在后台异步重写压实 Tools3000.db：
    /// - 真正执行了全盘 MFT 重扫（anyFullRescan）-> 必须落盘；
    /// - 单次增量追平 USN 跨度极大（>= 64 MiB）-> 及时推进磁盘游标防后续越界；
    /// - Delta 记录达到高水位或存在未映射卷（shouldCompactDeltaSnapshot）-> 压实归零私有堆；
    /// - 常规小幅增量追平 -> 留驻轻量内存 Delta 层，延后至正常关机或周期检查点顺带落盘，实现升级零写放大。
    static constexpr bool shouldCompactAfterStartupCatchUp(
        bool anyFullRescan,
        uint64_t maxCatchUpUsnSpanBytes,
        size_t totalDeltaRecords,
        bool anyUnmappedPopulatedVolume) noexcept {
        return anyFullRescan ||
               maxCatchUpUsnSpanBytes >= kStartupCatchUpCompactUsnSpanBytes ||
               shouldCompactDeltaSnapshot(totalDeltaRecords, anyUnmappedPopulatedVolume);
    }

    /// 卷扫描线程是否进入后台 I/O 模式：仅含机械盘的扫描组降级，纯 SSD 组全速构建（SSD 零影响红线）
    static constexpr bool shouldUseBackgroundIoForVolumeScan(bool anyRotationalInGroup) noexcept {
        return anyRotationalInGroup;
    }

    /// 是否按物理磁盘号串行同盘多分区：仅机械盘需要防磁头来回拉扯，SSD 卷各自独立并行
    static constexpr bool shouldSerializeVolumesByPhysicalDisk(bool isRotationalDisk) noexcept {
        return isRotationalDisk;
    }

    // ── 双层增量持久化（EASYDB03 主库 + EASYDL01 侧车 WAL）与自适应写放大治理（Issue #372）──
    enum class SnapshotPersistenceAction : uint8_t {
        None = 0,
        SaveDeltaSidecar = 1,
        CompactFullSnapshot = 2,
    };

    struct PeriodicPersistenceInput {
        bool allPopulatedVolumesMapped = false;
        bool anyUnmappedPopulatedVolume = false;
        bool hasBaselineSnapshot = false;
        uint64_t existingDbBytes = 0;
        uint64_t deltaSidecarBytes = 0;
        size_t totalDeltaRecords = 0;
        uint64_t totalPrivateIndexBytes = 0;
        uint64_t meaningfulMutationsSincePersist = 0;
        uint64_t maxUsnSpanSincePersistBytes = 0;
        bool anyVolumeNearUsnWrap = false;
        uint64_t sinceLastDeltaOrFullSaveMs = 0;
        uint64_t sinceLastFullCompactMs = 0;
    };

    struct ShutdownPersistenceInput {
        bool forceSave = false;
        bool hasBaselineSnapshot = false;
        bool allPopulatedVolumesMapped = false;
        bool anyUnmappedPopulatedVolume = false;
        uint64_t existingDbBytes = 0;
        uint64_t deltaSidecarBytes = 0;
        size_t totalDeltaRecords = 0;
        uint64_t totalPrivateIndexBytes = 0;
        uint64_t meaningfulMutationsSincePersist = 0;
        uint64_t maxUsnSpanSincePersistBytes = 0;
        bool anyUsnAdvancedSincePersist = false;
    };

    // 轻量侧车落盘门槛（仅写几十 KB ~ 几 MB，彻底取代原每 5~20 分钟重写整份 667 MB 主库）
    static constexpr uint64_t kDeltaSidecarMinCooldownMs = 5ULL * 60ULL * 1000ULL;
    static constexpr uint64_t kDeltaSidecarMaxIntervalMs = 60ULL * 60ULL * 1000ULL;
    static constexpr uint64_t kDeltaSidecarMutationThreshold = 2048ULL;
    static constexpr uint64_t kDeltaSidecarIntervalMinMutations = 32ULL;
    static constexpr uint64_t kDeltaSidecarIntervalMinUsnSpanBytes = 2ULL * 1024ULL * 1024ULL;
    static constexpr uint64_t kDeltaSidecarShutdownMinUsnSpanBytes = 1ULL * 1024ULL * 1024ULL;

    // 整库 EASYDB03 压实（Compaction）高水位与写预算冷静期
    static constexpr size_t kFullCompactDeltaRecordThreshold = 65536u;
    static constexpr uint64_t kFullCompactMinSidecarBytes = 24ULL * 1024ULL * 1024ULL;
    static constexpr uint64_t kFullCompactSoftPrivateBytes = 128ULL * 1024ULL * 1024ULL;
    static constexpr uint64_t kFullCompactEmergencyPrivateBytes = 256ULL * 1024ULL * 1024ULL;
    static constexpr uint64_t kFullCompactCooldownSmallDbMs = 2ULL * 60ULL * 60ULL * 1000ULL;
    static constexpr uint64_t kFullCompactCooldownMediumDbMs = 6ULL * 60ULL * 60ULL * 1000ULL;
    static constexpr uint64_t kFullCompactCooldownLargeDbMs = 12ULL * 60ULL * 60ULL * 1000ULL;

    static constexpr uint64_t computeFullCompactCooldownMs(uint64_t existingDbBytes) noexcept {
        if (existingDbBytes >= 300ULL * 1024ULL * 1024ULL) {
            return kFullCompactCooldownLargeDbMs;
        }
        if (existingDbBytes >= 100ULL * 1024ULL * 1024ULL) {
            return kFullCompactCooldownMediumDbMs;
        }
        return kFullCompactCooldownSmallDbMs;
    }

    static constexpr uint64_t computeFullCompactSidecarLimitBytes(uint64_t existingDbBytes) noexcept {
        const uint64_t proportional = existingDbBytes / 20ULL;  // 5% of baseline DB size
        return proportional > kFullCompactMinSidecarBytes ? proportional : kFullCompactMinSidecarBytes;
    }

    /// 按卷真实 NTFS USN Journal MaximumSize 计算增量侧车检查点安全跨度：
    /// Windows 默认 USN Journal 往往仅 32 MiB，在 ~40% (12.8 MiB) 处写轻量侧车 WAL 可 100% 免疫断电环回。
    static constexpr uint64_t computeDeltaUsnCheckpointSpanBytes(
        uint64_t journalMaxSizeBytes,
        bool isRotationalDisk) noexcept {
        constexpr uint64_t kMinSpan = 2ULL * 1024ULL * 1024ULL;
        constexpr uint64_t kMaxSpan = 16ULL * 1024ULL * 1024ULL;
        if (journalMaxSizeBytes > 0ULL) {
            const uint64_t fortyPct = (journalMaxSizeBytes / 100ULL) * 40ULL;
            if (fortyPct < kMinSpan) return kMinSpan;
            if (fortyPct > kMaxSpan) return kMaxSpan;
            return fortyPct;
        }
        return isRotationalDisk ? (16ULL * 1024ULL * 1024ULL) : (12ULL * 1024ULL * 1024ULL);
    }

    /// 判定单卷已持久化 USN 是否逼近 NTFS Journal 环回或安全跨度线
    static constexpr bool isVolumeApproachingUsnWrap(
        uint64_t persistedUsn,
        uint64_t currentUsn,
        uint64_t lowestValidUsn,
        uint64_t journalMaxSizeBytes,
        bool isRotationalDisk) noexcept {
        if (currentUsn <= persistedUsn) {
            return false;
        }
        const uint64_t span = currentUsn - persistedUsn;
        const uint64_t threshold = computeDeltaUsnCheckpointSpanBytes(journalMaxSizeBytes, isRotationalDisk);
        if (span >= threshold) {
            return true;
        }
        if (journalMaxSizeBytes > 0ULL && lowestValidUsn > 0ULL && persistedUsn >= lowestValidUsn) {
            const uint64_t headroom = persistedUsn - lowestValidUsn;
            const uint64_t quarterMax = journalMaxSizeBytes / 4ULL;
            const uint64_t minHeadroom =
                quarterMax > (4ULL * 1024ULL * 1024ULL) ? quarterMax : (4ULL * 1024ULL * 1024ULL);
            if (headroom < minHeadroom && span >= (1ULL * 1024ULL * 1024ULL)) {
                return true;
            }
        }
        return false;
    }

    /// 运行期看门狗持久化决策（SSOT）：
    /// 优先以极轻量 EASYDL01 侧车推进持久化游标，仅在真正高水位且过写预算冷静期时才压实整份 EASYDB03。
    static constexpr SnapshotPersistenceAction decidePeriodicPersistenceAction(
        const PeriodicPersistenceInput& in) noexcept {
        if (in.anyUnmappedPopulatedVolume) {
            return SnapshotPersistenceAction::CompactFullSnapshot;
        }
        if (in.totalPrivateIndexBytes >= kFullCompactEmergencyPrivateBytes) {
            return SnapshotPersistenceAction::CompactFullSnapshot;
        }
        const uint64_t compactCooldown = computeFullCompactCooldownMs(in.existingDbBytes);
        const uint64_t sidecarLimit = computeFullCompactSidecarLimitBytes(in.existingDbBytes);
        const bool wantsFullCompact =
            in.totalDeltaRecords >= kFullCompactDeltaRecordThreshold ||
            in.deltaSidecarBytes >= sidecarLimit ||
            in.totalPrivateIndexBytes >= kFullCompactSoftPrivateBytes;
        if (wantsFullCompact && in.sinceLastFullCompactMs >= compactCooldown) {
            return SnapshotPersistenceAction::CompactFullSnapshot;
        }
        if (!in.hasBaselineSnapshot || !in.allPopulatedVolumesMapped) {
            return SnapshotPersistenceAction::None;
        }
        if (in.sinceLastDeltaOrFullSaveMs < kDeltaSidecarMinCooldownMs) {
            return SnapshotPersistenceAction::None;
        }
        if (in.anyVolumeNearUsnWrap ||
            in.meaningfulMutationsSincePersist >= kDeltaSidecarMutationThreshold) {
            return SnapshotPersistenceAction::SaveDeltaSidecar;
        }
        if (in.sinceLastDeltaOrFullSaveMs >= kDeltaSidecarMaxIntervalMs &&
            (in.meaningfulMutationsSincePersist >= kDeltaSidecarIntervalMinMutations ||
             in.maxUsnSpanSincePersistBytes >= kDeltaSidecarIntervalMinUsnSpanBytes)) {
            return SnapshotPersistenceAction::SaveDeltaSidecar;
        }
        return SnapshotPersistenceAction::None;
    }

    /// 停服 / 关机 / 注销 / 闲置停服持久化决策（SSOT）：
    /// 常规变更直接毫秒级写轻量侧车 WAL；仅在强刷、存在未映射卷或达到整库压实水位时重写主库。
    static constexpr SnapshotPersistenceAction decideShutdownPersistenceAction(
        const ShutdownPersistenceInput& in) noexcept {
        if (in.forceSave || in.anyUnmappedPopulatedVolume || !in.hasBaselineSnapshot || !in.allPopulatedVolumesMapped) {
            if (in.forceSave || in.anyUnmappedPopulatedVolume || in.anyUsnAdvancedSincePersist || in.totalDeltaRecords > 0) {
                return SnapshotPersistenceAction::CompactFullSnapshot;
            }
            return SnapshotPersistenceAction::None;
        }
        const uint64_t sidecarLimit = computeFullCompactSidecarLimitBytes(in.existingDbBytes);
        if (in.totalDeltaRecords >= kFullCompactDeltaRecordThreshold ||
            in.deltaSidecarBytes >= sidecarLimit ||
            in.totalPrivateIndexBytes >= kFullCompactSoftPrivateBytes) {
            return SnapshotPersistenceAction::CompactFullSnapshot;
        }
        if (in.meaningfulMutationsSincePersist > 0ULL ||
            in.maxUsnSpanSincePersistBytes >= kDeltaSidecarShutdownMinUsnSpanBytes) {
            return SnapshotPersistenceAction::SaveDeltaSidecar;
        }
        return SnapshotPersistenceAction::None;
    }

};

/// 全文内容候选的介质元数据（与 ContentCandidate 解耦，便于纯策略离线单测）
struct ContentSliceCandidateMeta {
    bool isRotationalDisk = false;
    uint32_t physicalDiskNumber = 0;
    bool hasPhysicalDiskNumber = false;
};

/// 单次渐进切片的介质感知执行计划
struct ContentSliceExecutionPlan {
    size_t sliceEndCursor = 0;       ///< 本切片可处理的候选上界（不含）
    bool isRotationalSlice = false;  ///< 是否为机械盘切片
    bool useBackgroundIo = false;    ///< 是否进入 THREAD_MODE_BACKGROUND_BEGIN
    size_t workerCount = 1;          ///< 工作线程数（HDD = 物理盘数，SSD = 满血预算）
    bool groupByPhysicalDisk = false;
};

/// 介质感知切片规划（SSOT）：
/// - SSD 区间：严格截断于首个 HDD 候选之前，满血多线程 + 普通 I/O 优先级，绝不被机械盘连坐降级；
/// - HDD 区间：截断于首个 SSD 候选或另一块物理盘之前，严格 1 线程顺序读 + 后台 I/O，杜绝同盘多线程争抢磁头。
template <typename MetaAccessor>
inline ContentSliceExecutionPlan planContentSliceExecution(
    size_t totalCandidates,
    size_t startCursor,
    size_t ssdWorkerBudget,
    MetaAccessor&& metaAt) {
    ContentSliceExecutionPlan plan{};
    plan.sliceEndCursor = startCursor;
    if (startCursor >= totalCandidates) {
        plan.workerCount = 0;
        return plan;
    }
    const ContentSliceCandidateMeta first = metaAt(startCursor);
    size_t end = startCursor;
    if (!first.isRotationalDisk) {
        while (end < totalCandidates && !metaAt(end).isRotationalDisk) ++end;
        plan.sliceEndCursor = end;
        plan.isRotationalSlice = false;
        plan.useBackgroundIo = false;
        plan.groupByPhysicalDisk = false;
        plan.workerCount = (std::max)(static_cast<size_t>(1),
                                      (std::min)(ssdWorkerBudget, end - startCursor));
        return plan;
    }
    // 机械盘候选已按物理盘聚簇排列：本切片仅覆盖当前物理盘的连续区块，严格 1 线程顺序读，
    // 既杜绝同盘多线程争抢磁头，又保证渐进 cursor 始终为连续前缀（下一片无缝衔接下一块物理盘）。
    const uint64_t firstBucket = first.hasPhysicalDiskNumber
        ? static_cast<uint64_t>(first.physicalDiskNumber)
        : 0xFFFFFFFFFFFFFFFFULL;
    while (end < totalCandidates) {
        const ContentSliceCandidateMeta m = metaAt(end);
        if (!m.isRotationalDisk) break;
        const uint64_t bucket = m.hasPhysicalDiskNumber
            ? static_cast<uint64_t>(m.physicalDiskNumber)
            : 0xFFFFFFFFFFFFFFFFULL;
        if (bucket != firstBucket) break;
        ++end;
    }
    plan.sliceEndCursor = end;
    plan.isRotationalSlice = true;
    plan.useBackgroundIo = true;
    plan.groupByPhysicalDisk = true;
    plan.workerCount = 1;
    return plan;
}

inline ContentSliceExecutionPlan planContentSliceExecution(
    const std::vector<ContentSliceCandidateMeta>& candidates,
    size_t startCursor,
    size_t ssdWorkerBudget) {
    return planContentSliceExecution(candidates.size(), startCursor, ssdWorkerBudget,
                                     [&](size_t i) { return candidates[i]; });
}

/// 物理盘分桶键：未知盘号的机械盘统一归入保守桶
inline uint64_t rotationalDiskBucketKey(const ContentSliceCandidateMeta& m) noexcept {
    return m.hasPhysicalDiskNumber ? static_cast<uint64_t>(m.physicalDiskNumber) : 0xFFFFFFFFFFFFFFFFULL;
}

}  // namespace tools3000::service

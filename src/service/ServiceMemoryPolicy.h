#pragma once

#include <cstddef>
#include <cstdint>

namespace tools3000::service {

/// 介质感知的搜索服务磁盘 I/O 与物理内存修剪单一事实源策略：
/// - EASYDB03 零拷贝 mmap：只读文件映射页由内核文件缓存托管，OS 回收页帧直接丢弃，
///   对机械盘 pagefile.sys 写入恒为 0 字节；
/// - SSD：保持 4 MiB 快速 USN 阈值与完整工作集收缩，兼顾极速扫描与任务管理器极致轻量；
/// - HDD（rotationalHdd=true）：大幅提升增量 USN 回放上限（128 MiB）避免动辄 80s 全盘 MFT 重扫；
///   自动闲置策略（isManualTrim == false）严禁强清工作集——即便全卷已零拷贝 mmap，
///   强清工作集也会将 200~300MB 只读索引页踢出物理工作集，导致下次搜索在机械盘上触发数万次硬缺页
///   （7~25s 卡顿与磁盘满载，Issue #59）；仅在用户显式点击「立即清理内存」(isManualTrim == true) 时放行。
struct ServiceStoragePolicy {
    static constexpr uint64_t kSsdMaxIncrementalUsnSpanBytes = 4ULL * 1024ULL * 1024ULL;
    static constexpr uint64_t kHddMaxIncrementalUsnSpanBytes = 128ULL * 1024ULL * 1024ULL;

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
};

}  // namespace tools3000::service

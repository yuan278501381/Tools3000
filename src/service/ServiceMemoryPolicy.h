#pragma once

#include <cstddef>
#include <cstdint>

namespace tools3000::service {

/// 介质感知的搜索服务磁盘 I/O 与物理内存修剪单一事实源策略：
/// - EASYDB03 零拷贝 mmap：只读文件映射页由内核文件缓存托管，OS 回收页帧直接丢弃，
///   对机械盘 pagefile.sys 写入恒为 0 字节；
/// - SSD：保持 4 MiB 快速 USN 阈值与完整工作集收缩，兼顾极速扫描与任务管理器极致轻量；
/// - HDD（rotationalHdd=true）：大幅提升增量 USN 回放上限（128 MiB）避免动辄 80s 全盘 MFT 重扫；
///   当索引尚未挂载只读 mmap 基线（或私有堆高于 48 MiB）时，禁止强清工作集避免机械盘 pagefile 换页风暴；
///   当全卷已零拷贝 mmap 且私有提交 <= 48 MiB 时，允许单次温和收缩工作集（0 换页写入，任务管理器直降个位数 MB）。
struct ServiceStoragePolicy {
    static constexpr uint64_t kSsdMaxIncrementalUsnSpanBytes = 4ULL * 1024ULL * 1024ULL;
    static constexpr uint64_t kHddMaxIncrementalUsnSpanBytes = 128ULL * 1024ULL * 1024ULL;

    static constexpr size_t kSsdMaxSyncCatchUpStatRefresh = 256u;
    static constexpr size_t kHddMaxSyncCatchUpStatRefresh = 64u;

    static constexpr uint32_t kHddUsnReplayYieldEveryBatches = 8u;
    static constexpr uint32_t kHddUsnReplayYieldSleepMs = 1u;

    // 机械盘上全卷零拷贝 mmap 生效后，仅当私有提交不高于 48 MiB 时允许安全收缩工作集（几乎零换页写入）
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

    /// 向后兼容两参重载（默认假设非全量 mmap 场景）：
    static constexpr bool shouldEvictWorkingSetToPagefile(
        bool pagefileOrDbOnHdd,
        bool isManualTrim) noexcept {
        return isManualTrim || !pagefileOrDbOnHdd;
    }

    /// 零拷贝 mmap 感知的物理工作集收缩判定：
    /// - 用户手动触发「立即清理内存」（isManualTrim == true）：始终遵循用户显式意图；
    /// - SSD（pagefileOrDbOnHdd == false）：正常自动收缩工作集；
    /// - HDD（pagefileOrDbOnHdd == true）：仅当所有卷均已挂载 EASYDB03 零拷贝只读基线且私有提交 <= 48 MiB
    ///   时允许安全温和收缩（只读文件页回收直接丢弃不写 pagefile.sys，彻底兼顾低内存与零机械盘风暴）。
    static constexpr bool shouldEvictWorkingSetToPagefile(
        bool pagefileOrDbOnHdd,
        bool isManualTrim,
        bool allVolumesMapped,
        uint64_t privateBytes) noexcept {
        if (isManualTrim || !pagefileOrDbOnHdd) {
            return true;
        }
        return allVolumesMapped && privateBytes <= kMaxHddMappedPrivateBytesForTrim;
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

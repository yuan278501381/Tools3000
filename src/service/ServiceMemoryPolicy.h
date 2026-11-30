#pragma once

#include <cstddef>
#include <cstdint>

namespace tools3000::service {

/// 介质感知的搜索服务磁盘 I/O 与物理内存修剪单一事实源策略：
/// - SSD：保持 4 MiB 快速 USN 阈值与完整工作集收缩，兼顾极速扫描与任务管理器极致轻量。
/// - HDD（rotationalHdd=true）：大幅提升增量 USN 回放上限（128 MiB）避免动辄 80s 全盘 MFT 重扫 + 28s 全量写快照；
///   且当系统盘或快照盘位于机械硬盘时，自动冷修剪仅执行缓存释放 + 索引紧缩 + HeapCompact，
///   严禁每 2 分钟强制将 260MB+ 私有索引页逐出到机械盘 pagefile.sys 引发换页磁盘风暴。
struct ServiceStoragePolicy {
    static constexpr uint64_t kSsdMaxIncrementalUsnSpanBytes = 4ULL * 1024ULL * 1024ULL;
    static constexpr uint64_t kHddMaxIncrementalUsnSpanBytes = 128ULL * 1024ULL * 1024ULL;

    static constexpr size_t kSsdMaxSyncCatchUpStatRefresh = 256u;
    static constexpr size_t kHddMaxSyncCatchUpStatRefresh = 64u;

    static constexpr uint32_t kHddUsnReplayYieldEveryBatches = 8u;
    static constexpr uint32_t kHddUsnReplayYieldSleepMs = 1u;

    static constexpr uint64_t maxIncrementalUsnSpanBytes(bool isRotationalDisk) noexcept {
        return isRotationalDisk ? kHddMaxIncrementalUsnSpanBytes : kSsdMaxIncrementalUsnSpanBytes;
    }

    static constexpr size_t maxSyncCatchUpStatRefresh(bool isRotationalDisk) noexcept {
        return isRotationalDisk ? kHddMaxSyncCatchUpStatRefresh : kSsdMaxSyncCatchUpStatRefresh;
    }

    /// 是否应对搜索服务进程执行 SetProcessWorkingSetSizeEx(-1, -1) 强行清零物理工作集：
    /// - 用户手动触发「立即清理内存」（isManualTrim == true）：始终遵循用户显式意图；
    /// - 系统盘与 DB 盘均为 SSD（pagefileOrDbOnHdd == false）：正常自动收缩工作集，保持 Win11/SSD 轻量口碑；
    /// - 系统盘或 DB 盘为机械硬盘（pagefileOrDbOnHdd == true）：自动冷修剪禁止强行清空工作集，防止机械盘 pagefile 换页风暴。
    static constexpr bool shouldEvictWorkingSetToPagefile(
        bool pagefileOrDbOnHdd,
        bool isManualTrim) noexcept {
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
    /// - 系统/DB 位于 HDD 时因不主动清零工作集，常驻工作集本就高于 64 MiB，禁止每 2 分钟重复空转紧缩。
    static constexpr bool shouldTriggerIdleRetrim(
        bool pagefileOrDbOnHdd,
        uint64_t currentWorkingSetBytes,
        uint64_t watermarkBytes) noexcept {
        return !pagefileOrDbOnHdd && currentWorkingSetBytes >= watermarkBytes;
    }
};

}  // namespace tools3000::service

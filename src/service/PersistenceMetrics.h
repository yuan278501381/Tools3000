#pragma once
// ─────────────────────────────────────────────────────────────────────────────
// PersistenceMetrics.h — 搜索服务双层持久化（EASYDB03 + EASYDL01）指标采集与仲裁助手
// ─────────────────────────────────────────────────────────────────────────────

#include "MftParser.h"
#include "ServiceMemoryPolicy.h"
#include "db/DatabaseManager.h"

#include <cctype>
#include <cstdint>
#include <memory>
#include <mutex>
#include <unordered_map>
#include <vector>

namespace tools3000::service {

struct ParserMemoryBreakdown {
    bool allPopulatedVolumesMapped = false;
    bool anyUnmappedPopulatedVolume = false;
    uint64_t totalPrivateIndexBytes = 0;
    uint64_t totalMappedBaselineBytes = 0;
    size_t totalDeltaRecords = 0;
    size_t populatedVolumes = 0;
};

inline ParserMemoryBreakdown collectParserMemoryBreakdown(
    const std::vector<std::shared_ptr<MftParser>>& parsers) {
    ParserMemoryBreakdown stats{};
    bool allMapped = true;
    for (const auto& parser : parsers) {
        if (!parser || parser->isExternalFolderVolume()) continue;
        const size_t files = parser->getFileCount();
        if (files == 0 && !parser->isInitialScanDone()) continue;
        ++stats.populatedVolumes;
        const bool mapped = parser->isMappedBaselineActive();
        if (!mapped && files > 0) {
            allMapped = false;
            stats.anyUnmappedPopulatedVolume = true;
        }
        stats.totalPrivateIndexBytes += parser->getPrivateIndexBytes();
        stats.totalMappedBaselineBytes += parser->getMappedBaselineBytes();
        stats.totalDeltaRecords += parser->getDeltaRecordCount();
    }
    stats.allPopulatedVolumesMapped = (stats.populatedVolumes > 0) && allMapped;
    return stats;
}

struct PersistenceDeltaMetrics {
    uint64_t meaningfulMutationsSincePersist = 0;
    uint64_t maxUsnSpanSincePersistBytes = 0;
    bool anyVolumeNearUsnWrap = false;
    bool anyUsnAdvanced = false;
};

struct PersistenceCursorTracker {
    std::mutex mutex;
    std::unordered_map<char, uint64_t> lastUsnByDrive;
    std::unordered_map<char, uint64_t> lastMutationByDrive;

    void recordPersisted(const std::vector<MftParser*>& rawParsers) {
        std::lock_guard<std::mutex> lock(mutex);
        for (const auto* parser : rawParsers) {
            if (!parser || parser->isExternalFolderVolume() || !parser->isInitialScanDone()) continue;
            const char drive = static_cast<char>(std::toupper(static_cast<unsigned char>(parser->getDriveLetter())));
            lastUsnByDrive[drive] = parser->getCurrentUsn();
            lastMutationByDrive[drive] = parser->getMeaningfulMutationCount();
        }
    }

    PersistenceDeltaMetrics computeMetrics(
        const std::vector<MftParser*>& rawParsers,
        bool probeJournalWrapBounds) {
        PersistenceDeltaMetrics metrics{};
        std::unordered_map<char, uint64_t> usnCopy;
        std::unordered_map<char, uint64_t> mutCopy;
        {
            std::lock_guard<std::mutex> lock(mutex);
            usnCopy = lastUsnByDrive;
            mutCopy = lastMutationByDrive;
        }

        for (const auto* parser : rawParsers) {
            if (!parser || parser->isExternalFolderVolume() || !parser->isInitialScanDone()) continue;
            const char drive = static_cast<char>(std::toupper(static_cast<unsigned char>(parser->getDriveLetter())));
            const uint64_t curUsn = parser->getCurrentUsn();
            const uint64_t curMut = parser->getMeaningfulMutationCount();
            const size_t pendingUsn = parser->pendingUsnChangeCount();

            const auto usnIt = usnCopy.find(drive);
            const bool hasPersistedUsn = (usnIt != usnCopy.end());
            const uint64_t persistedUsn = hasPersistedUsn ? usnIt->second : 0ULL;
            if (!hasPersistedUsn || curUsn != persistedUsn) {
                metrics.anyUsnAdvanced = true;
            }
            uint64_t span = 0ULL;
            if (hasPersistedUsn && curUsn > persistedUsn) {
                span = curUsn - persistedUsn;
                if (span > metrics.maxUsnSpanSincePersistBytes) {
                    metrics.maxUsnSpanSincePersistBytes = span;
                }
            }

            const auto mutIt = mutCopy.find(drive);
            const uint64_t persistedMut = (mutIt != mutCopy.end()) ? mutIt->second : 0ULL;
            if (curMut > persistedMut) {
                metrics.meaningfulMutationsSincePersist += (curMut - persistedMut);
            }
            metrics.meaningfulMutationsSincePersist += static_cast<uint64_t>(pendingUsn);

            if (probeJournalWrapBounds && hasPersistedUsn && span >= (1ULL * 1024ULL * 1024ULL)) {
                const auto bounds = parser->queryUsnJournalBounds();
                if (ServiceStoragePolicy::isVolumeApproachingUsnWrap(
                        persistedUsn,
                        curUsn,
                        bounds.valid ? bounds.lowestValidUsn : 0ULL,
                        bounds.valid ? bounds.maxSizeBytes : 0ULL,
                        parser->isRotationalDisk())) {
                    metrics.anyVolumeNearUsnWrap = true;
                }
            }
        }
        return metrics;
    }
};

inline ServiceStoragePolicy::SnapshotPersistenceAction decideShutdownPersistence(
    bool forceSave,
    bool allPopulatedVolumesMapped,
    bool anyUnmappedPopulatedVolume,
    size_t totalDeltaRecords,
    uint64_t totalPrivateIndexBytes,
    const PersistenceDeltaMetrics& metrics,
    const db::DbStats& dbStats,
    uint64_t sidecarBytes) noexcept {
    ServiceStoragePolicy::ShutdownPersistenceInput in{};
    in.forceSave = forceSave;
    in.hasBaselineSnapshot = dbStats.exists && dbStats.fileSize > 0;
    in.allPopulatedVolumesMapped = allPopulatedVolumesMapped;
    in.anyUnmappedPopulatedVolume = anyUnmappedPopulatedVolume;
    in.existingDbBytes = dbStats.fileSize;
    in.deltaSidecarBytes = sidecarBytes;
    in.totalDeltaRecords = totalDeltaRecords;
    in.totalPrivateIndexBytes = totalPrivateIndexBytes;
    in.meaningfulMutationsSincePersist = metrics.meaningfulMutationsSincePersist;
    in.maxUsnSpanSincePersistBytes = metrics.maxUsnSpanSincePersistBytes;
    in.anyUsnAdvancedSincePersist = metrics.anyUsnAdvanced;
    return ServiceStoragePolicy::decideShutdownPersistenceAction(in);
}

inline ServiceStoragePolicy::SnapshotPersistenceAction decidePeriodicPersistence(
    bool allPopulatedVolumesMapped,
    bool anyUnmappedPopulatedVolume,
    size_t totalDeltaRecords,
    uint64_t totalPrivateIndexBytes,
    const PersistenceDeltaMetrics& metrics,
    const db::DbStats& dbStats,
    uint64_t sidecarBytes,
    uint64_t nowTick,
    uint64_t lastSavedTick,
    uint64_t lastFullTick) noexcept {
    ServiceStoragePolicy::PeriodicPersistenceInput in{};
    in.allPopulatedVolumesMapped = allPopulatedVolumesMapped;
    in.anyUnmappedPopulatedVolume = anyUnmappedPopulatedVolume;
    in.hasBaselineSnapshot = dbStats.exists && dbStats.fileSize > 0;
    in.existingDbBytes = dbStats.fileSize;
    in.deltaSidecarBytes = sidecarBytes;
    in.totalDeltaRecords = totalDeltaRecords;
    in.totalPrivateIndexBytes = totalPrivateIndexBytes;
    in.meaningfulMutationsSincePersist = metrics.meaningfulMutationsSincePersist;
    in.maxUsnSpanSincePersistBytes = metrics.maxUsnSpanSincePersistBytes;
    in.anyVolumeNearUsnWrap = metrics.anyVolumeNearUsnWrap;
    in.sinceLastDeltaOrFullSaveMs =
        (lastSavedTick > 0 && nowTick >= lastSavedTick) ? (nowTick - lastSavedTick) : nowTick;
    in.sinceLastFullCompactMs =
        (lastFullTick > 0 && nowTick >= lastFullTick) ? (nowTick - lastFullTick) : nowTick;
    return ServiceStoragePolicy::decidePeriodicPersistenceAction(in);
}

inline const char* selectPeriodicDeltaReason(const PersistenceDeltaMetrics& metrics) noexcept {
    if (metrics.anyVolumeNearUsnWrap) return "USN wrap-guard";
    if (metrics.meaningfulMutationsSincePersist >= ServiceStoragePolicy::kDeltaSidecarMutationThreshold) {
        return "Periodic delta threshold";
    }
    return "Periodic delta window";
}

inline std::vector<MftParser*> toRawParserPointers(
    const std::vector<std::shared_ptr<MftParser>>& owners) {
    std::vector<MftParser*> raw;
    raw.reserve(owners.size());
    for (const auto& p : owners) {
        if (p) raw.push_back(p.get());
    }
    return raw;
}

// 按介质分组待扫描卷：同一块物理机械硬盘上的多个分区必须串行扫描；
// SSD 卷各自独立成组全速并行。
inline std::vector<std::vector<std::shared_ptr<MftParser>>> groupVolumesByPhysicalDisk(
    const std::vector<std::shared_ptr<MftParser>>& parsers) {
    std::vector<std::vector<std::shared_ptr<MftParser>>> groups;
    std::unordered_map<uint64_t, size_t> groupIndexByKey;
    constexpr uint64_t kUnknownHddKey = 0xFFFFFFFF00000001ULL;

    for (const auto& parser : parsers) {
        if (!parser || parser->isExternalFolderVolume()) continue;
        if (!ServiceStoragePolicy::shouldSerializeVolumesByPhysicalDisk(
                parser->isRotationalDisk())) {
            groups.push_back({parser});
            continue;
        }
        const uint64_t key = parser->hasPhysicalDiskNumber()
            ? static_cast<uint64_t>(parser->getPhysicalDiskNumber())
            : kUnknownHddKey;
        auto it = groupIndexByKey.find(key);
        if (it == groupIndexByKey.end()) {
            groupIndexByKey.emplace(key, groups.size());
            groups.push_back({parser});
        } else {
            groups[it->second].push_back(parser);
        }
    }
    return groups;
}

inline bool groupContainsRotationalDisk(
    const std::vector<std::shared_ptr<MftParser>>& group) noexcept {
    for (const auto& p : group) {
        if (p && p->isRotationalDisk()) return true;
    }
    return false;
}

struct StartupCatchUpSummary {
    ParserMemoryBreakdown loadStats{};
    std::vector<std::shared_ptr<MftParser>> missingParsers;
    std::vector<MftParser*> unchangedPersistedParsers;
    bool anyCatchUpRescanned = false;
    uint64_t maxCatchUpUsnSpanBytes = 0;
    bool shouldCompactAfterCatchUp = false;
    const char* snapshotReason = nullptr;
};

inline StartupCatchUpSummary summarizeStartupSnapshotLoad(
    const std::vector<std::shared_ptr<MftParser>>& initialParsers,
    bool deltaSidecarLoaded,
    bool needsV3Upgrade) {
    StartupCatchUpSummary summary{};
    summary.loadStats = collectParserMemoryBreakdown(initialParsers);
    summary.unchangedPersistedParsers.reserve(initialParsers.size());
    for (const auto& pShared : initialParsers) {
        if (!pShared || pShared->isExternalFolderVolume()) continue;
        const bool rescanned = pShared->consumeRescannedDuringCatchUp();
        const uint64_t catchUpSpanBytes = pShared->consumeLastCatchUpUsnSpanBytes();
        summary.anyCatchUpRescanned = summary.anyCatchUpRescanned || rescanned;
        if (catchUpSpanBytes > summary.maxCatchUpUsnSpanBytes) {
            summary.maxCatchUpUsnSpanBytes = catchUpSpanBytes;
        }
        if (!rescanned && catchUpSpanBytes == 0 && (deltaSidecarLoaded || pShared->getDeltaRecordCount() == 0)) {
            summary.unchangedPersistedParsers.push_back(pShared.get());
        }
        if (pShared->getFileCount() == 0 && !pShared->isInitialScanDone()) {
            summary.missingParsers.push_back(pShared);
        } else {
            pShared->StartListening();
        }
    }
    summary.shouldCompactAfterCatchUp = ServiceStoragePolicy::shouldCompactAfterStartupCatchUp(
        summary.anyCatchUpRescanned,
        summary.maxCatchUpUsnSpanBytes,
        summary.loadStats.totalDeltaRecords,
        summary.loadStats.anyUnmappedPopulatedVolume);
    if (!summary.missingParsers.empty() || summary.shouldCompactAfterCatchUp || needsV3Upgrade) {
        summary.snapshotReason = summary.anyCatchUpRescanned
            ? "USN catchup rescan"
            : (needsV3Upgrade ? "Upgrade EASYDB02->EASYDB03 mmap"
                              : (!summary.missingParsers.empty() ? "Updated complete" : "USN catchup delta compact"));
    }
    return summary;
}

}  // namespace tools3000::service

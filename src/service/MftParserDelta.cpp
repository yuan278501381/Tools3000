// ─────────────────────────────────────────────────────────────────────────────
// MftParserDelta.cpp — EASYDL01 增量侧车重放与实时 NTFS USN Journal 窗口探测
// ─────────────────────────────────────────────────────────────────────────────

#include "MftParser.h"
#include "MappedSnapshot.h"

#include <winioctl.h>

bool MftParser::applyDeltaSidecar(const std::vector<uint64_t>& deletedFrns,
                                  const std::vector<FileRecordInit>& upserts,
                                  const std::vector<bool>& hydratedFlags,
                                  uint64_t newLastUsn,
                                  uint32_t expectedVolumeSerial,
                                  uint64_t expectedJournalId) {
    if (!m_Store.isMappedBaselineActive()) {
        return false;
    }
    if (m_Initialized && expectedVolumeSerial != 0) {
        const uint32_t currentSerial = (m_VolumeSerial != 0) ? m_VolumeSerial : getVolumeSerialNumber();
        if (currentSerial != 0 && currentSerial != expectedVolumeSerial) {
            return false;
        }
    }
    const uint64_t curSavedJournal = tools3000::service::getMftParserUsnJournalId(this);
    if (expectedJournalId != 0 && curSavedJournal != 0 && expectedJournalId != curSavedJournal) {
        return false;
    }

    {
        std::unique_lock lock(m_MapMutex);
        m_Store.beginBatchSubtreeUpdates();
        for (uint64_t frn : deletedFrns) {
            if (frn != 0) {
                (void)m_Store.erase(frn);
            }
        }
        const size_t upsertCount = upserts.size();
        for (size_t i = 0; i < upsertCount; ++i) {
            const bool hydrated = (i < hydratedFlags.size()) ? hydratedFlags[i] : false;
            m_Store.upsert(upserts[i], hydrated, /*bulkImport=*/false);
        }
        m_Store.endBatchSubtreeUpdates();
        m_Store.compactIfSparse();
        m_FileCount.store(m_Store.size(), std::memory_order_release);
        {
            std::lock_guard<std::mutex> cacheLock(m_SearchCacheMutex);
            m_CachedQuery.clear();
            m_CachedCandidates.clear();
            m_CachedExcludePatterns.clear();
        }
    }

    if (newLastUsn > 0) {
        std::lock_guard<std::mutex> usnLock(m_UsnMutex);
        m_UsnJournalData.NextUsn = static_cast<USN>(newLastUsn);
        m_CurrentUsn.store(newLastUsn, std::memory_order_release);
    }
    if (expectedJournalId != 0) {
        tools3000::service::setMftParserSnapshotUsnJournalId(this, expectedJournalId);
    }
    m_IndexGeneration.fetch_add(1, std::memory_order_release);
    return true;
}

MftParser::UsnJournalBounds MftParser::queryUsnJournalBounds() const {
    UsnJournalBounds out{};
    if (!m_IsFallbackDirectoryWalk && !m_VolumeRemoved.load(std::memory_order_acquire)) {
        DWORD br = 0;
        USN_JOURNAL_DATA_V0 localData{};
        BOOL ok = FALSE;
        {
            std::shared_lock<std::shared_mutex> hLock(m_VolumeHandleMutex);
            if (m_hVolume != INVALID_HANDLE_VALUE) {
                ok = DeviceIoControl(
                    m_hVolume, FSCTL_QUERY_USN_JOURNAL,
                    nullptr, 0, &localData, sizeof(localData), &br, nullptr);
            }
        }
        if (ok) {
            out.journalId = static_cast<uint64_t>(localData.UsnJournalID);
            out.lowestValidUsn = static_cast<uint64_t>(localData.LowestValidUsn);
            out.nextUsn = static_cast<uint64_t>(localData.NextUsn);
            out.maxSizeBytes = static_cast<uint64_t>(localData.MaximumSize);
            out.valid = (out.maxSizeBytes > 0 || out.nextUsn > 0);
            return out;
        }
    }
    std::lock_guard<std::mutex> usnLock(m_UsnMutex);
    out.journalId = static_cast<uint64_t>(m_UsnJournalData.UsnJournalID);
    out.lowestValidUsn = static_cast<uint64_t>(m_UsnJournalData.LowestValidUsn);
    out.nextUsn = static_cast<uint64_t>(m_UsnJournalData.NextUsn);
    out.maxSizeBytes = static_cast<uint64_t>(m_UsnJournalData.MaximumSize);
    out.valid = (out.maxSizeBytes > 0 || out.nextUsn > 0);
    return out;
}

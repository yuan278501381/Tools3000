// ─────────────────────────────────────────────────────────────────────────────
// MftParserExternalFolder.cpp — 外部文件夹/网络盘/UNC 卷引擎、目录遍历回退与视口水化
//
// 与 MftParser.h 共用类声明，零接口破坏，承担：
//   1. 非 NTFS 卷目录遍历回退 EnumerateFilesViaDirectoryWalk；
//   2. 外部文件夹卷初始化、整表原子替换、增量变更应用与在线/离线缓存状态维护；
//   3. 外部卷全文内容扫描显式定向过滤判定与单页视口零网络 I/O 物化。
// ─────────────────────────────────────────────────────────────────────────────

#include "MftParser.h"
#include "MappedSnapshot.h"
#include "SensitivePathGuard.h"

#include <spdlog/spdlog.h>

#include <algorithm>
#include <chrono>
#include <cwctype>

namespace {

uint64_t externalFileTimeToUint64(const FILETIME& value) noexcept {
    ULARGE_INTEGER raw{};
    raw.LowPart = value.dwLowDateTime;
    raw.HighPart = value.dwHighDateTime;
    return raw.QuadPart;
}

struct ScopedExternalBackgroundIoPriority {
    bool active = false;
    explicit ScopedExternalBackgroundIoPriority(bool enable = true) noexcept {
        if (!enable) return;
        active = (SetThreadPriority(GetCurrentThread(), THREAD_MODE_BACKGROUND_BEGIN) != FALSE);
        if (!active) {
            SetThreadPriority(GetCurrentThread(), THREAD_PRIORITY_BELOW_NORMAL);
        }
    }
    ~ScopedExternalBackgroundIoPriority() noexcept {
        if (active) {
            SetThreadPriority(GetCurrentThread(), THREAD_MODE_BACKGROUND_END);
        }
    }
    ScopedExternalBackgroundIoPriority(const ScopedExternalBackgroundIoPriority&) = delete;
    ScopedExternalBackgroundIoPriority& operator=(const ScopedExternalBackgroundIoPriority&) = delete;
};

struct ScopedExternalScanPhaseGuard {
    std::atomic<uint8_t>& phase;
    ScopedExternalScanPhaseGuard(std::atomic<uint8_t>& target, MftParser::ScanPhase initial) noexcept
        : phase(target) {
        phase.store(static_cast<uint8_t>(initial), std::memory_order_release);
    }
    ~ScopedExternalScanPhaseGuard() noexcept {
        phase.store(static_cast<uint8_t>(MftParser::ScanPhase::Idle), std::memory_order_release);
    }
    ScopedExternalScanPhaseGuard(const ScopedExternalScanPhaseGuard&) = delete;
    ScopedExternalScanPhaseGuard& operator=(const ScopedExternalScanPhaseGuard&) = delete;
};

}  // namespace

void MftParser::EnumerateFilesViaDirectoryWalk(char driveLetter) {
    // 介质分流：仅机械盘进入后台 I/O 并周期性让步，SSD 目录遍历全速不降级
    const bool rotational = m_IsRotationalDisk;
    ScopedExternalBackgroundIoPriority bgIoGuard(rotational);
    constexpr uint32_t kHddDirYieldEvery = 64u;
    uint32_t dirsSinceYield = 0;
    ScopedExternalScanPhaseGuard phaseGuard(m_ScanPhase, ScanPhase::Scanning);
    m_ScanStartTickMs.store(GetTickCount64(), std::memory_order_release);
    m_ScannedRecords.store(0, std::memory_order_release);
    m_EstimatedRecords.store(0, std::memory_order_release);
    spdlog::info("Starting high-speed directory walk enumeration for volume {} ...", m_VolumeKey);
    std::wstring rootPath = !m_RootPath.empty()
        ? m_RootPath
        : std::wstring{static_cast<wchar_t>(driveLetter), L':', L'\\'};

    uint64_t nextId = 1;
    {
        std::unique_lock lock(m_MapMutex);
        m_Store.reserve(65536);
    }
    std::vector<std::pair<std::wstring, uint64_t>> dirsToScan;
    dirsToScan.reserve(8192);
    dirsToScan.push_back({rootPath, 0});

    int count = 0;
    std::vector<FileRecordInit> batch;
    batch.reserve(2048);

    auto flushBatch = [&]() {
        if (batch.empty()) return;
        std::unique_lock lock(m_MapMutex);
        for (const auto& item : batch) {
            m_Store.upsert(item, /*metadataHydrated=*/true);
        }
        m_FileCount.store(m_Store.size(), std::memory_order_release);
        m_ScannedRecords.store(static_cast<uint64_t>(count), std::memory_order_release);
        batch.clear();
        m_IndexGeneration.fetch_add(1, std::memory_order_release);
    };

    while (!dirsToScan.empty() && !m_StopRequested.load(std::memory_order_acquire)) {
        if (rotational && ++dirsSinceYield >= kHddDirYieldEvery) {
            dirsSinceYield = 0;
            Sleep(1);
        }
        auto [currentDir, parentId] = std::move(dirsToScan.back());
        dirsToScan.pop_back();

        std::wstring searchPattern = currentDir;
        if (searchPattern.back() != L'\\') searchPattern += L'\\';
        searchPattern += L'*';

        WIN32_FIND_DATAW findData;
        HANDLE hFind = FindFirstFileExW(
            searchPattern.c_str(),
            FindExInfoBasic,
            &findData,
            FindExSearchNameMatch,
            nullptr,
            FIND_FIRST_EX_LARGE_FETCH
        );

        if (hFind == INVALID_HANDLE_VALUE) continue;

        do {
            if (m_StopRequested.load(std::memory_order_acquire)) break;
            if (findData.cFileName[0] == L'.' &&
                (findData.cFileName[1] == L'\0' || (findData.cFileName[1] == L'.' && findData.cFileName[2] == L'\0'))) {
                continue;
            }

            // 跳过 NTFS 重解析点/符号链接，防止目录循环与死锁
            if (findData.dwFileAttributes & FILE_ATTRIBUTE_REPARSE_POINT) {
                continue;
            }

            const bool isDir = (findData.dwFileAttributes & FILE_ATTRIBUTE_DIRECTORY) != 0;
            const uint64_t fileId = nextId++;

            FileRecordInit record;
            record.fileReferenceNumber = fileId;
            record.parentFileReferenceNumber = parentId;
            record.isDirectory = isDir;
            record.fileAttributes = findData.dwFileAttributes;
            record.fileSize = isDir ? 0 : ((static_cast<uint64_t>(findData.nFileSizeHigh) << 32) | findData.nFileSizeLow);
            record.creationTime = (static_cast<uint64_t>(findData.ftCreationTime.dwHighDateTime) << 32) | findData.ftCreationTime.dwLowDateTime;
            record.lastWriteTime = (static_cast<uint64_t>(findData.ftLastWriteTime.dwHighDateTime) << 32) | findData.ftLastWriteTime.dwLowDateTime;
            record.fileName = findData.cFileName;

            if (isDir) {
                std::wstring subDir = currentDir;
                if (subDir.back() != L'\\') subDir += L'\\';
                subDir += findData.cFileName;
                dirsToScan.push_back({std::move(subDir), fileId});
            }

            batch.push_back(std::move(record));
            count++;

            if (batch.size() >= 2048) {
                flushBatch();
            }
        } while (FindNextFileW(hFind, &findData));

        FindClose(hFind);
    }

    flushBatch();
    if (m_StopRequested.load(std::memory_order_acquire)) {
        spdlog::info("Directory walk enumeration cancelled on volume {}", m_VolumeKey);
        return;
    }
    m_ScanPhase.store(static_cast<uint8_t>(ScanPhase::BuildingHierarchy), std::memory_order_release);
    {
        std::unique_lock lock(m_MapMutex);
        m_Store.recomputeHierarchyMetadata();
        m_Store.releaseBuildScratch();
        m_Store.shrinkExcessCapacity();
    }
    spdlog::info("Directory walk enumeration completed. Indexed {} files on volume {}", count, m_VolumeKey);
}

bool MftParser::InitializeExternalFolder(const ExternalFolderDescriptor& desc) {
    StopListening();
    {
        std::unique_lock<std::shared_mutex> hLock(m_VolumeHandleMutex);
        if (m_hVolume != INVALID_HANDLE_VALUE) {
            CloseHandle(m_hVolume);
            m_hVolume = INVALID_HANDLE_VALUE;
        }
        m_RawVolumeHandleForCancel.store(INVALID_HANDLE_VALUE, std::memory_order_release);
    }

    const std::wstring normRoot = tools3000::common::volume_mount::normalizeFolderRoot(desc.rootPath);
    if (normRoot.empty()) {
        return false;
    }

    const bool isUnc = tools3000::common::volume_mount::isUncNormalizedRoot(normRoot);
    const bool isDriveRoot = tools3000::common::volume_mount::isDriveLetterRoot(normRoot);

    m_VolumeRemoved.store(false, std::memory_order_release);
    resetStopRequest();
    tools3000::service::resetMftParserUsnJournalId(this);
    m_InitialScanDone.store(false, std::memory_order_release);
    m_LastEnumerateFailed.store(false, std::memory_order_release);
    m_ScanStartTickMs.store(0, std::memory_order_release);

    m_IsExternalFolderVolume = true;
    m_IsNetworkVolume = desc.isNetworkDrive || isUnc;
    m_IsFallbackDirectoryWalk = true;
    m_IsRotationalDisk = false;
    m_HasPhysicalDiskNumber = false;
    m_PhysicalDiskNumber = 0;

    m_DriveLetter = isDriveRoot ? tools3000::common::volume_mount::toUpperAsciiDrive(normRoot[0]) : 0;
    m_HostDriveLetter = isUnc ? 0 : tools3000::common::volume_mount::toUpperAsciiDrive(normRoot[0]);
    m_RootPath = normRoot;
    m_DevicePath.clear();
    m_VolumeGuid.clear();
    m_VolumeGuidBytes.fill(0);
    m_HasVolumeGuidBytes = false;
    m_VolumeKey = tools3000::common::volume_mount::makeExternalFolderVolumeKey(normRoot);
    m_DriveType = m_IsNetworkVolume ? DRIVE_REMOTE : DRIVE_FIXED;
    m_VolumeSerial = 0;
    m_VolumeLabel = !desc.displayLabel.empty()
        ? desc.displayLabel
        : tools3000::common::volume_mount::formatFolderDisplayPath(normRoot);
    m_ExternalFolderId = !desc.folderId.empty() ? desc.folderId : m_VolumeKey;
    m_RemoteUnc = desc.remoteUnc;
    m_ExternalOnline.store(desc.online, std::memory_order_release);
    m_LastExternalSyncEpochSec.store(desc.lastSyncEpochSec, std::memory_order_release);
    {
        std::lock_guard<std::mutex> lk(m_ExternalStateMutex);
        m_ExternalPhase = desc.online ? "ready" : "offline_cached";
        m_ExternalLastError.clear();
    }

    {
        std::unique_lock lock(m_MapMutex);
        m_Store.clear();
        m_Store.setDriveLetter(m_DriveLetter);
        m_Store.setMountRoot(m_RootPath);
        m_FileCount.store(0, std::memory_order_release);
    }
    m_Initialized = true;
    return true;
}

bool MftParser::replaceExternalRecords(
    std::vector<FileRecordInit>&& records,
    bool online,
    uint64_t lastSyncEpochSec) {
    if (!m_IsExternalFolderVolume) {
        return false;
    }

    ScopedExternalScanPhaseGuard phaseGuard(m_ScanPhase, ScanPhase::LoadingSnapshot);
    m_ScanStartTickMs.store(GetTickCount64(), std::memory_order_release);
    m_EstimatedRecords.store(static_cast<uint64_t>(records.size()), std::memory_order_release);

    {
        std::unique_lock lock(m_MapMutex);
        m_Store.clear();
        m_Store.setDriveLetter(m_DriveLetter);
        m_Store.setMountRoot(m_RootPath);
        m_Store.reserve(records.size());

        uint64_t inserted = 0;
        for (const auto& rec : records) {
            if (rec.fileReferenceNumber == 0 || rec.fileName.empty()) continue;
            // 外部卷记录全量标记 metadataHydrated=true，保证搜索与视口滚动 0 网络往返
            m_Store.upsert(rec, /*metadataHydrated=*/true, /*bulkImport=*/true);
            ++inserted;
        }
        m_ScannedRecords.store(inserted, std::memory_order_release);
        m_ScanPhase.store(static_cast<uint8_t>(ScanPhase::BuildingHierarchy), std::memory_order_release);
        m_Store.recomputeHierarchyMetadata();
        m_Store.releaseBuildScratch();
        m_Store.shrinkExcessCapacity();
        m_FileCount.store(m_Store.size(), std::memory_order_release);
        m_InitialScanDone.store(true, std::memory_order_release);
    }

    m_LastEnumerateFailed.store(false, std::memory_order_release);
    m_ExternalOnline.store(online, std::memory_order_release);
    if (lastSyncEpochSec > 0) {
        m_LastExternalSyncEpochSec.store(lastSyncEpochSec, std::memory_order_release);
    }
    {
        std::lock_guard<std::mutex> lk(m_ExternalStateMutex);
        m_ExternalPhase = online ? "watching" : "offline_cached";
        if (online) {
            m_ExternalLastError.clear();
        }
    }
    m_IndexGeneration.fetch_add(1, std::memory_order_release);
    {
        std::lock_guard<std::mutex> cacheLock(m_SearchCacheMutex);
        m_CachedQuery.clear();
        m_CachedCandidates.clear();
        m_CachedExcludePatterns.clear();
    }
    return true;
}

size_t MftParser::applyExternalDelta(
    const std::vector<uint64_t>& deletedIds,
    const std::vector<FileRecordInit>& upserts,
    bool online,
    uint64_t lastSyncEpochSec) {
    if (!m_IsExternalFolderVolume) {
        return 0;
    }

    size_t mutations = 0;
    {
        std::unique_lock lock(m_MapMutex);
        m_Store.beginBatchSubtreeUpdates();
        for (uint64_t id : deletedIds) {
            if (id != 0 && m_Store.erase(id)) {
                ++mutations;
            }
        }
        for (const auto& rec : upserts) {
            if (rec.fileReferenceNumber == 0 || rec.fileName.empty()) continue;
            m_Store.upsert(rec, /*metadataHydrated=*/true, /*bulkImport=*/false);
            ++mutations;
        }
        m_Store.endBatchSubtreeUpdates();
        if (mutations > 0) {
            m_Store.compactIfSparse();
            m_FileCount.store(m_Store.size(), std::memory_order_release);
            m_InitialScanDone.store(true, std::memory_order_release);
        }
    }

    m_ExternalOnline.store(online, std::memory_order_release);
    if (lastSyncEpochSec > 0) {
        m_LastExternalSyncEpochSec.store(lastSyncEpochSec, std::memory_order_release);
    }
    if (mutations > 0) {
        m_IndexGeneration.fetch_add(1, std::memory_order_release);
        std::lock_guard<std::mutex> cacheLock(m_SearchCacheMutex);
        m_CachedQuery.clear();
        m_CachedCandidates.clear();
        m_CachedExcludePatterns.clear();
    }
    return mutations;
}

void MftParser::setExternalOnlineState(
    bool online,
    uint64_t lastSyncEpochSec,
    const std::string& phase,
    uint64_t scannedCount,
    const std::string& lastError) {
    if (!m_IsExternalFolderVolume) {
        return;
    }
    m_ExternalOnline.store(online, std::memory_order_release);
    if (lastSyncEpochSec > 0) {
        m_LastExternalSyncEpochSec.store(lastSyncEpochSec, std::memory_order_release);
    }
    if (scannedCount > 0) {
        m_ScannedRecords.store(scannedCount, std::memory_order_release);
    }
    if (phase == "scanning") {
        m_ScanPhase.store(static_cast<uint8_t>(ScanPhase::Scanning), std::memory_order_release);
    } else if (phase == "loading_cache") {
        m_ScanPhase.store(static_cast<uint8_t>(ScanPhase::LoadingSnapshot), std::memory_order_release);
    } else {
        m_ScanPhase.store(static_cast<uint8_t>(ScanPhase::Idle), std::memory_order_release);
    }
    std::lock_guard<std::mutex> lk(m_ExternalStateMutex);
    if (!phase.empty()) {
        m_ExternalPhase = phase;
    } else {
        m_ExternalPhase = online ? "watching" : "offline_cached";
    }
    m_ExternalLastError = lastError;
}

bool MftParser::isExternalFolderExplicitlyTargeted(const std::wstring& normQuery) const {
    if (!m_IsExternalFolderVolume || normQuery.empty()) {
        return false;
    }
    std::wstring normSlashQuery = normQuery;
    for (wchar_t& ch : normSlashQuery) {
        if (ch == L'/') ch = L'\\';
    }
    if (m_DriveLetter != 0) {
        const wchar_t drvLower = static_cast<wchar_t>(std::towlower(static_cast<wchar_t>(m_DriveLetter)));
        const std::wstring driveToken = {drvLower, L':'};
        const size_t pos = normSlashQuery.find(driveToken);
        if (pos != std::wstring::npos &&
            (pos == 0 || !std::iswalnum(normSlashQuery[pos - 1]))) {
            return true;
        }
    }
    const std::wstring rootNoSlashLower = SearchExpression::normalize(getRootPrefixNoTrailingSlash());
    if (!rootNoSlashLower.empty() &&
        normSlashQuery.find(rootNoSlashLower) != std::wstring::npos) {
        return true;
    }
    if (!m_RemoteUnc.empty()) {
        std::wstring uncLower = SearchExpression::normalize(m_RemoteUnc);
        while (uncLower.size() > 2 && uncLower.back() == L'\\') uncLower.pop_back();
        if (!uncLower.empty() && normSlashQuery.find(uncLower) != std::wstring::npos) {
            return true;
        }
    }
    return false;
}

int MftParser::hydrateSearchResultProperties(SearchResult& result) {
    if (result.fullPath.empty()) {
        return 1;  // GhostNotFound
    }
    // 对浏览器密码/Cookie/密钥库及 Windows 凭据存储目录零句柄触碰，避免触发杀软浏览器密码保护盾误报
    if (tools3000::service::SensitivePathGuard::shouldSkipMetadataHandleTouch(result.fileName, result.fullPath)) {
        return 0;  // Valid
    }
    WIN32_FILE_ATTRIBUTE_DATA data{};
    if (!GetFileAttributesExW(result.fullPath.c_str(), GetFileExInfoStandard, &data)) {
        const DWORD err = GetLastError();
        if (err == ERROR_FILE_NOT_FOUND || err == ERROR_PATH_NOT_FOUND ||
            err == ERROR_INVALID_NAME || err == ERROR_BAD_PATHNAME ||
            err == ERROR_DIRECTORY || err == ERROR_NOT_READY ||
            err == ERROR_INVALID_DRIVE) {
            return 1;  // GhostNotFound
        }
        return 0;  // Valid
    }

    const uint64_t preservedDirSize = result.fileSize;
    result.isDirectory = (data.dwFileAttributes & FILE_ATTRIBUTE_DIRECTORY) != 0;
    result.fileAttributes = data.dwFileAttributes;
    result.creationTime = externalFileTimeToUint64(data.ftCreationTime);
    result.lastWriteTime = externalFileTimeToUint64(data.ftLastWriteTime);
    result.lastAccessTime = externalFileTimeToUint64(data.ftLastAccessTime);
    result.fileSize = result.isDirectory
        ? preservedDirSize
        : (static_cast<uint64_t>(data.nFileSizeHigh) << 32) | data.nFileSizeLow;
    return 0;  // Valid
}

void MftParser::releaseQueryCaches() {
    std::lock_guard<std::mutex> cacheLock(m_SearchCacheMutex);
    m_CachedQuery.clear();
    m_CachedQuery.shrink_to_fit();
    m_CachedCandidates.clear();
    m_CachedCandidates.shrink_to_fit();
    m_CachedExcludePatterns.clear();
    m_CachedExcludePatterns.shrink_to_fit();
    m_CachedGeneration = 0;
}

std::vector<SearchResult> MftParser::MaterializeViewportSlice(
    const std::vector<uint32_t>& slotIndices,
    bool hydrateMissingMetadata) {
    std::vector<SearchResult> out;
    out.reserve(slotIndices.size());
    if (slotIndices.empty()) return out;

    struct SliceMeta {
        uint64_t frn = 0;
        bool alreadyHydrated = false;
        bool valid = false;
    };
    std::vector<SliceMeta> metas(slotIndices.size());

    {
        std::shared_lock lock(m_MapMutex);
        for (size_t i = 0; i < slotIndices.size(); ++i) {
            const auto* rec = m_Store.at(slotIndices[i]);
            if (!rec) {
                out.push_back(SearchResult{});
                continue;
            }
            metas[i] = SliceMeta{rec->frn, rec->isMetadataHydrated(), true};
            out.push_back(SearchResult{
                m_Store.copyFileName(*rec),
                buildFullPath(rec->frn),
                rec->isDirectory(),
                m_Store.fileSizeOf(*rec),
                m_Store.creationTimeOf(*rec),
                m_Store.lastWriteTimeOf(*rec),
                0,
                rec->folderPriority(),
                rec->pathTier(),
                0ULL,
                rec->unpackAttributes(),
            });
        }
    }

    if (!hydrateMissingMetadata || m_IsExternalFolderVolume) {
        return out;
    }

    // 严格低预算按页水化：翻页响应必须锁定 < 15ms（机械盘 < 6ms），不阻塞 144FPS 拖拽滚动条
    const auto budget = m_IsRotationalDisk
        ? std::chrono::milliseconds(6)
        : std::chrono::milliseconds(15);
    const size_t maxStats = m_IsRotationalDisk ? 16u : 64u;
    const auto t0 = std::chrono::steady_clock::now();
    size_t statsDone = 0;

    struct HydratedEntry {
        uint64_t frn = 0;
        uint64_t size = 0;
        uint64_t ctime = 0;
        uint64_t mtime = 0;
    };
    std::vector<HydratedEntry> toWriteBack;
    toWriteBack.reserve(32);

    for (size_t i = 0; i < out.size(); ++i) {
        if (!metas[i].valid || out[i].fullPath.empty()) continue;
        const bool needsStat = !metas[i].alreadyHydrated ||
                               (!out[i].isDirectory && out[i].fileSize == 0) ||
                               out[i].creationTime == 0 ||
                               out[i].lastAccessTime == 0;
        if (!needsStat) continue;
        if (statsDone >= maxStats) break;
        if ((statsDone & 0x03u) == 0 && (std::chrono::steady_clock::now() - t0) >= budget) break;

        if (hydrateSearchResultProperties(out[i]) == 0) {
            if (!metas[i].alreadyHydrated && (out[i].fileSize != 0 || out[i].lastWriteTime != 0)) {
                toWriteBack.push_back(HydratedEntry{
                    metas[i].frn, out[i].fileSize, out[i].creationTime, out[i].lastWriteTime});
            }
        }
        ++statsDone;
    }

    if (!toWriteBack.empty()) {
        std::unique_lock writeLock(m_MapMutex);
        for (const auto& e : toWriteBack) {
            m_Store.updateMetadata(e.frn, e.size, e.ctime, e.mtime);
        }
    }

    return out;
}

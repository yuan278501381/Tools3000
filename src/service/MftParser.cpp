#include "MftParser.h"
#include "MftEnumerationPolicy.h"
#include "PinyinEngine.h"
#include "QueryThreadPool.h"
#include "SensitivePathGuard.h"
#include "ServiceMemoryPolicy.h"
#include "content/ContentSearchEngine.h"
#include <spdlog/spdlog.h>
#include <algorithm>
#include <chrono>
#include <condition_variable>
#include <iostream>
#include <cwctype>
#include <unordered_set>

#define BUF_LEN 65536


namespace {

uint64_t fileTimeToUint64(const FILETIME& value) noexcept {
    ULARGE_INTEGER raw{};
    raw.LowPart = value.dwLowDateTime;
    raw.HighPart = value.dwHighDateTime;
    return raw.QuadPart;
}

HANDLE openVolumeDeviceHandle(const std::wstring& devicePath) noexcept {
    if (devicePath.empty()) return INVALID_HANDLE_VALUE;
    HANDLE h = CreateFileW(devicePath.c_str(), GENERIC_READ | GENERIC_WRITE,
                           FILE_SHARE_READ | FILE_SHARE_WRITE, nullptr,
                           OPEN_EXISTING, FILE_ATTRIBUTE_NORMAL, nullptr);
    if (h == INVALID_HANDLE_VALUE) {
        h = CreateFileW(devicePath.c_str(), GENERIC_READ,
                        FILE_SHARE_READ | FILE_SHARE_WRITE, nullptr,
                        OPEN_EXISTING, FILE_ATTRIBUTE_NORMAL, nullptr);
    }
    return h;
}

struct ScopedBackgroundIoPriority {
    bool active = false;
    explicit ScopedBackgroundIoPriority(bool enable = true) noexcept {
        if (!enable) return;
        // Windows 原生线程后台模式：同时降低 CPU 优先级、磁盘 I/O 优先级（IoPriorityVeryLow）
        // 与内存页优先级，确保机械硬盘（HDD）上后台扫描/水合绝不抢占前台与 WebView2 磁盘读写。
        active = (SetThreadPriority(GetCurrentThread(), THREAD_MODE_BACKGROUND_BEGIN) != FALSE);
        if (!active) {
            SetThreadPriority(GetCurrentThread(), THREAD_PRIORITY_BELOW_NORMAL);
        }
    }
    ~ScopedBackgroundIoPriority() noexcept {
        if (active) {
            SetThreadPriority(GetCurrentThread(), THREAD_MODE_BACKGROUND_END);
        }
    }
    ScopedBackgroundIoPriority(const ScopedBackgroundIoPriority&) = delete;
    ScopedBackgroundIoPriority& operator=(const ScopedBackgroundIoPriority&) = delete;
};

struct VolumeStorageTopology {
    bool isRotational = false;
    bool hasDiskNumber = false;
    uint32_t diskNumber = 0;
};

VolumeStorageTopology detectVolumeStorageTopology(const std::wstring& volPath) noexcept {
    VolumeStorageTopology topo{};
    if (volPath.empty()) return topo;

    // 使用 0 访问权限（仅查询元数据）即可读取驱动器拓扑与寻道惩罚属性，非管理员也能工作
    HANDLE hVol = CreateFileW(
        volPath.c_str(),
        0,
        FILE_SHARE_READ | FILE_SHARE_WRITE,
        nullptr,
        OPEN_EXISTING,
        0,
        nullptr);
    if (hVol == INVALID_HANDLE_VALUE) {
        return topo;
    }

    DWORD bytesReturned = 0;
    STORAGE_DEVICE_NUMBER devNum{};
    if (DeviceIoControl(
            hVol,
            IOCTL_STORAGE_GET_DEVICE_NUMBER,
            nullptr,
            0,
            &devNum,
            sizeof(devNum),
            &bytesReturned,
            nullptr)) {
        topo.hasDiskNumber = true;
        topo.diskNumber = static_cast<uint32_t>(devNum.DeviceNumber);
    }

    auto querySeekPenalty = [](HANDLE hTarget, bool& outRotational) noexcept -> bool {
        STORAGE_PROPERTY_QUERY query{};
        query.PropertyId = StorageDeviceSeekPenaltyProperty;
        query.QueryType = PropertyStandardQuery;
        DEVICE_SEEK_PENALTY_DESCRIPTOR desc{};
        DWORD returned = 0;
        if (DeviceIoControl(
                hTarget,
                IOCTL_STORAGE_QUERY_PROPERTY,
                &query,
                sizeof(query),
                &desc,
                sizeof(desc),
                &returned,
                nullptr) &&
            returned >= sizeof(desc)) {
            outRotational = (desc.IncursSeekPenalty != FALSE);
            return true;
        }
        return false;
    };

    // 二级兜底：部分老式 SATA/IDE/RAID 或 Win10 LTSC 驱动未实现 SeekPenalty 属性，
    // 补充探测 TRIM 支持（机械硬盘不支持 TRIM -> TrimEnabled == FALSE）。
    auto queryTrimFallback = [](HANDLE hTarget, bool& outRotational) noexcept -> bool {
        STORAGE_PROPERTY_QUERY query{};
        query.PropertyId = StorageDeviceTrimProperty;
        query.QueryType = PropertyStandardQuery;
        DEVICE_TRIM_DESCRIPTOR desc{};
        DWORD returned = 0;
        if (DeviceIoControl(
                hTarget,
                IOCTL_STORAGE_QUERY_PROPERTY,
                &query,
                sizeof(query),
                &desc,
                sizeof(desc),
                &returned,
                nullptr) &&
            returned >= sizeof(desc)) {
            outRotational = (desc.TrimEnabled == FALSE);
            return true;
        }
        return false;
    };

    bool detected = querySeekPenalty(hVol, topo.isRotational);
    if (!detected) {
        detected = queryTrimFallback(hVol, topo.isRotational);
    }
    CloseHandle(hVol);

    if (!detected && topo.hasDiskNumber) {
        const std::wstring physPath = L"\\\\.\\PhysicalDrive" + std::to_wstring(topo.diskNumber);
        HANDLE hDisk = CreateFileW(
            physPath.c_str(),
            0,
            FILE_SHARE_READ | FILE_SHARE_WRITE,
            nullptr,
            OPEN_EXISTING,
            0,
            nullptr);
        if (hDisk != INVALID_HANDLE_VALUE) {
            if (!querySeekPenalty(hDisk, topo.isRotational)) {
                (void)queryTrimFallback(hDisk, topo.isRotational);
            }
            CloseHandle(hDisk);
        }
    }

    return topo;
}

struct ScopedScanPhaseGuard {
    std::atomic<uint8_t>& phase;
    ScopedScanPhaseGuard(std::atomic<uint8_t>& target, MftParser::ScanPhase initial) noexcept
        : phase(target) {
        phase.store(static_cast<uint8_t>(initial), std::memory_order_release);
    }
    ~ScopedScanPhaseGuard() noexcept {
        phase.store(static_cast<uint8_t>(MftParser::ScanPhase::Idle), std::memory_order_release);
    }
    ScopedScanPhaseGuard(const ScopedScanPhaseGuard&) = delete;
    ScopedScanPhaseGuard& operator=(const ScopedScanPhaseGuard&) = delete;
};

// 线程安全的每解析器 UsnJournalID 侧表（避免改动 MftParser.h 布局，同时精准持久化与核验 Journal 重建）
struct ParserJournalIdEntry {
    uint64_t liveJournalId = 0;
    uint64_t snapshotJournalId = 0;
};
std::mutex g_ParserJournalIdMutex;
std::unordered_map<const MftParser*, ParserJournalIdEntry> g_ParserJournalIds;

void setParserLiveJournalId(const MftParser* parser, uint64_t journalId) noexcept {
    if (!parser) return;
    std::lock_guard<std::mutex> lock(g_ParserJournalIdMutex);
    g_ParserJournalIds[parser].liveJournalId = journalId;
}

void setParserSnapshotJournalId(const MftParser* parser, uint64_t journalId) noexcept {
    if (!parser) return;
    std::lock_guard<std::mutex> lock(g_ParserJournalIdMutex);
    g_ParserJournalIds[parser].snapshotJournalId = journalId;
}

uint64_t getParserSnapshotJournalId(const MftParser* parser) noexcept {
    if (!parser) return 0ULL;
    std::lock_guard<std::mutex> lock(g_ParserJournalIdMutex);
    const auto it = g_ParserJournalIds.find(parser);
    return (it != g_ParserJournalIds.end()) ? it->second.snapshotJournalId : 0ULL;
}

void resetParserJournalIdState(const MftParser* parser) noexcept {
    if (!parser) return;
    std::lock_guard<std::mutex> lock(g_ParserJournalIdMutex);
    g_ParserJournalIds.erase(parser);
}

}  // namespace

namespace tools3000::service {

uint64_t getMftParserUsnJournalId(const MftParser* parser) noexcept {
    if (!parser) return 0ULL;
    std::lock_guard<std::mutex> lock(g_ParserJournalIdMutex);
    const auto it = g_ParserJournalIds.find(parser);
    if (it == g_ParserJournalIds.end()) return 0ULL;
    return (it->second.liveJournalId != 0ULL) ? it->second.liveJournalId : it->second.snapshotJournalId;
}

void setMftParserSnapshotUsnJournalId(const MftParser* parser, uint64_t journalId) noexcept {
    setParserSnapshotJournalId(parser, journalId);
}

bool parseUsnRecord(const BYTE* pBytes, DWORD remainingBytes, ParsedUsnRecord& out) noexcept {
    if (!pBytes || remainingBytes < sizeof(USN_RECORD_COMMON_HEADER)) {
        return false;
    }
    const auto* header = reinterpret_cast<const USN_RECORD_COMMON_HEADER*>(pBytes);
    if (header->RecordLength < sizeof(USN_RECORD_COMMON_HEADER) || header->RecordLength > remainingBytes) {
        return false;
    }
    out.recordLength = header->RecordLength;
    out.majorVersion = header->MajorVersion;
    out.isValid = false;
    out.fileName = {};

    if (header->MajorVersion == 2) {
        if (header->RecordLength < sizeof(USN_RECORD_V2)) {
            return true;
        }
        const auto* v2 = reinterpret_cast<const USN_RECORD_V2*>(pBytes);
        out.fileReferenceNumber = v2->FileReferenceNumber;
        out.parentFileReferenceNumber = v2->ParentFileReferenceNumber;
        out.reason = v2->Reason;
        out.fileAttributes = v2->FileAttributes;
        out.timeStamp = static_cast<uint64_t>(v2->TimeStamp.QuadPart);
        if (v2->FileNameLength > 0 &&
            static_cast<DWORD>(v2->FileNameOffset) + v2->FileNameLength <= header->RecordLength) {
            out.fileName = std::wstring_view(
                reinterpret_cast<const wchar_t*>(pBytes + v2->FileNameOffset),
                v2->FileNameLength / sizeof(wchar_t));
        }
        out.isValid = true;
        return true;
    }

    if (header->MajorVersion == 3) {
        if (header->RecordLength < sizeof(USN_RECORD_V3)) {
            return true;
        }
        const auto* v3 = reinterpret_cast<const USN_RECORD_V3*>(pBytes);
        std::memcpy(&out.fileReferenceNumber, v3->FileReferenceNumber.Identifier, sizeof(uint64_t));
        std::memcpy(&out.parentFileReferenceNumber, v3->ParentFileReferenceNumber.Identifier, sizeof(uint64_t));
        out.reason = v3->Reason;
        out.fileAttributes = v3->FileAttributes;
        out.timeStamp = static_cast<uint64_t>(v3->TimeStamp.QuadPart);
        if (v3->FileNameLength > 0 &&
            static_cast<DWORD>(v3->FileNameOffset) + v3->FileNameLength <= header->RecordLength) {
            out.fileName = std::wstring_view(
                reinterpret_cast<const wchar_t*>(pBytes + v3->FileNameOffset),
                v3->FileNameLength / sizeof(wchar_t));
        }
        out.isValid = true;
        return true;
    }

    return true;
}

QueryThreadPool& QueryThreadPool::instance() {
    static QueryThreadPool pool;
    return pool;
}

QueryThreadPool::QueryThreadPool() {
    const unsigned int hw = std::thread::hardware_concurrency();
    m_workerCount = (hw <= 2)
        ? static_cast<size_t>((std::max)(1u, hw))
        : static_cast<size_t>((std::min)(hw, 16u));
}

QueryThreadPool::~QueryThreadPool() {
    shutdown();
}

void QueryThreadPool::ensureStarted() {
    std::lock_guard<std::mutex> lk(m_mutex);
    if (m_started || m_stopping) {
        return;
    }
    m_started = true;
    m_workers.reserve(m_workerCount);
    for (size_t i = 0; i < m_workerCount; ++i) {
        m_workers.emplace_back(&QueryThreadPool::workerLoop, this);
    }
}

void QueryThreadPool::shutdown() noexcept {
    std::vector<std::thread> toJoin;
    {
        std::lock_guard<std::mutex> lk(m_mutex);
        if (!m_started && m_workers.empty()) {
            return;
        }
        m_stopping = true;
        toJoin.swap(m_workers);
        m_started = false;
    }
    m_workCv.notify_all();
    for (auto& w : toJoin) {
        if (w.joinable() && w.get_id() != std::this_thread::get_id()) {
            w.join();
        }
    }
    {
        std::lock_guard<std::mutex> lk(m_mutex);
        m_stopping = false;
    }
}

namespace {

thread_local int t_queryPoolTaskDepth = 0;

struct ScopedQueryPoolDepth {
    ScopedQueryPoolDepth() noexcept { ++t_queryPoolTaskDepth; }
    ~ScopedQueryPoolDepth() noexcept { --t_queryPoolTaskDepth; }
    ScopedQueryPoolDepth(const ScopedQueryPoolDepth&) = delete;
    ScopedQueryPoolDepth& operator=(const ScopedQueryPoolDepth&) = delete;
};

}  // namespace

void QueryThreadPool::finishOneItem(const std::shared_ptr<JobBatch>& batch) noexcept {
    if (batch->remaining.fetch_sub(1, std::memory_order_acq_rel) == 1) {
        std::lock_guard<std::mutex> doneLk(batch->doneMutex);
        batch->doneCv.notify_all();
    }
}

bool QueryThreadPool::stealOneTask() {
    std::shared_ptr<JobBatch> picked;
    size_t idx = 0;
    {
        std::lock_guard<std::mutex> lk(m_mutex);
        while (!m_batches.empty()) {
            auto& front = m_batches.front();
            const size_t cand = front->nextIndex.fetch_add(1, std::memory_order_relaxed);
            if (cand < front->count) {
                picked = front;
                idx = cand;
                if (cand + 1 >= front->count) {
                    m_batches.pop_front();
                }
                break;
            }
            m_batches.pop_front();
        }
    }
    if (!picked) {
        return false;
    }
    {
        ScopedQueryPoolDepth depthGuard;
        try {
            picked->fn(idx);
        } catch (...) {
        }
    }
    finishOneItem(picked);
    return true;
}

void QueryThreadPool::workerLoop() {
    while (true) {
        if (stealOneTask()) {
            continue;
        }
        std::unique_lock<std::mutex> lk(m_mutex);
        m_workCv.wait(lk, [this]() {
            return m_stopping || !m_batches.empty();
        });
        if (m_stopping && m_batches.empty()) {
            return;
        }
    }
}

void QueryThreadPool::parallelFor(size_t taskCount, const std::function<void(size_t)>& fn) {
    if (taskCount == 0 || !fn) {
        return;
    }
    // 嵌套在线程池任务内调用时严禁再次入队等待或跨批次窃取（否则持 shared_lock 线程
    // 窃取到外部请求的 unique_lock 任务会触发同线程 SRWLock 自死锁），直接同步完成。
    if (taskCount == 1 || m_workerCount <= 1 || t_queryPoolTaskDepth > 0) {
        ScopedQueryPoolDepth depthGuard;
        for (size_t i = 0; i < taskCount; ++i) {
            fn(i);
        }
        return;
    }

    ensureStarted();

    auto batch = std::make_shared<JobBatch>();
    batch->count = taskCount;
    batch->remaining.store(taskCount, std::memory_order_relaxed);
    batch->fn = fn;

    {
        std::unique_lock<std::mutex> lk(m_mutex);
        if (m_stopping || m_workers.empty()) {
            lk.unlock();
            ScopedQueryPoolDepth depthGuard;
            for (size_t i = 0; i < taskCount; ++i) {
                fn(i);
            }
            return;
        }
        m_batches.push_back(batch);
    }

    const size_t wakeCount = (std::min)(taskCount - 1, m_workerCount);
    if (wakeCount >= m_workerCount) {
        m_workCv.notify_all();
    } else {
        for (size_t i = 0; i < wakeCount; ++i) {
            m_workCv.notify_one();
        }
    }

    // 调用方只协作消费当前 batch 自身的分片，绝不跨批次窃取其他请求的任务，
    // 从根本上阻断跨查询锁层次反转与同线程 SRWLock 共享→独占自死锁。
    {
        ScopedQueryPoolDepth depthGuard;
        while (true) {
            const size_t myIdx = batch->nextIndex.fetch_add(1, std::memory_order_relaxed);
            if (myIdx >= taskCount) {
                break;
            }
            try {
                batch->fn(myIdx);
            } catch (...) {
            }
            finishOneItem(batch);
        }
    }

    if (batch->remaining.load(std::memory_order_acquire) > 0) {
        std::unique_lock<std::mutex> doneLk(batch->doneMutex);
        batch->doneCv.wait(doneLk, [&batch]() {
            return batch->remaining.load(std::memory_order_acquire) == 0;
        });
    }
}

}  // namespace tools3000::service

MftParser::MftParser() : m_DriveLetter('C'), m_hVolume(INVALID_HANDLE_VALUE) {
    m_Store.setDriveLetter('C');
}

MftParser::~MftParser() {
    requestStop();
    StopListening();
    releaseVolumeHandleForRemoval();
    resetParserJournalIdState(this);
}

size_t MftParser::getFileCount() const {
    return m_FileCount.load(std::memory_order_acquire);
}

uint64_t MftParser::getApproximateIndexBytes() const {
    std::shared_lock lock(m_MapMutex);
    return m_Store.approximateBytes();
}

void MftParser::shrinkIndexCapacity() {
    std::unique_lock lock(m_MapMutex);
    m_Store.shrinkExcessCapacity();
    m_FileCount.store(m_Store.size(), std::memory_order_release);
}

bool MftParser::queryFrnDiskMetadata(
    uint64_t frn,
    const std::wstring& fallbackPath,
    uint64_t& outFileSize,
    uint64_t& outCreationTime,
    uint64_t& outLastWriteTime
) const noexcept {
    if (!m_IsFallbackDirectoryWalk && frn != 0 && !m_VolumeRemoved.load(std::memory_order_acquire)) {
        HANDLE hFile = INVALID_HANDLE_VALUE;
        {
            std::shared_lock<std::shared_mutex> hLock(m_VolumeHandleMutex);
            if (m_hVolume != INVALID_HANDLE_VALUE && !m_VolumeRemoved.load(std::memory_order_acquire)) {
                FILE_ID_DESCRIPTOR desc{};
                desc.dwSize = sizeof(desc);
                desc.Type = FileIdType;
                desc.FileId.QuadPart = static_cast<LONGLONG>(frn);
                hFile = OpenFileById(
                    m_hVolume,
                    &desc,
                    FILE_READ_ATTRIBUTES,
                    FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE,
                    nullptr,
                    FILE_FLAG_BACKUP_SEMANTICS | FILE_FLAG_OPEN_REPARSE_POINT
                );
            }
        }
        if (hFile != INVALID_HANDLE_VALUE) {
            BY_HANDLE_FILE_INFORMATION info{};
            const BOOL ok = GetFileInformationByHandle(hFile, &info);
            CloseHandle(hFile);
            if (ok) {
                const bool isDir = (info.dwFileAttributes & FILE_ATTRIBUTE_DIRECTORY) != 0;
                outFileSize = isDir
                    ? 0ULL
                    : ((static_cast<uint64_t>(info.nFileSizeHigh) << 32) |
                       static_cast<uint64_t>(info.nFileSizeLow));
                outCreationTime = fileTimeToUint64(info.ftCreationTime);
                outLastWriteTime = fileTimeToUint64(info.ftLastWriteTime);
                return true;
            }
        }
    }
    if (!fallbackPath.empty()) {
        WIN32_FILE_ATTRIBUTE_DATA attr{};
        if (GetFileAttributesExW(fallbackPath.c_str(), GetFileExInfoStandard, &attr)) {
            const bool isDir = (attr.dwFileAttributes & FILE_ATTRIBUTE_DIRECTORY) != 0;
            outFileSize = isDir
                ? 0ULL
                : ((static_cast<uint64_t>(attr.nFileSizeHigh) << 32) |
                   static_cast<uint64_t>(attr.nFileSizeLow));
            outCreationTime = fileTimeToUint64(attr.ftCreationTime);
            outLastWriteTime = fileTimeToUint64(attr.ftLastWriteTime);
            return true;
        }
    }
    return false;
}

namespace {

constexpr DWORD kUsnDataModifyReasons =
    USN_REASON_DATA_OVERWRITE | USN_REASON_DATA_EXTEND | USN_REASON_DATA_TRUNCATION;

bool isIndexRelevantUsnReason(DWORD reason, bool hasFileName) noexcept {
    if (reason & USN_REASON_FILE_DELETE) {
        return true;
    }
    if ((reason & USN_REASON_FILE_CREATE) || (reason & USN_REASON_RENAME_NEW_NAME)) {
        return hasFileName;
    }
    if ((reason & USN_REASON_BASIC_INFO_CHANGE) ||
        ((reason & USN_REASON_CLOSE) && (reason & kUsnDataModifyReasons)) ||
        (reason & kUsnDataModifyReasons)) {
        return true;
    }
    return false;
}

}  // namespace

void MftParser::clearPendingUsnQueue() {
    std::lock_guard<std::mutex> applyLock(m_UsnApplyMutex);
    std::lock_guard<std::mutex> qLock(m_PendingUsnMutex);
    std::vector<tools3000::service::PendingUsnEvent>().swap(m_PendingUsnQueue);
    m_PendingUsnFirstQueuedTick = 0;
    m_PendingUsnCount.store(0, std::memory_order_release);
}

size_t MftParser::applyUsnEventBatchLocked(const std::vector<tools3000::service::PendingUsnEvent>& events) {
    if (events.empty()) {
        return 0;
    }

    std::vector<std::pair<uint64_t, std::wstring>> pendingStatRefresh;
    std::unordered_set<uint64_t> queuedFrns;
    std::unordered_set<uint64_t> deletedInBatch;
    std::unordered_set<uint64_t> mutatedFrnsInBatch;
    const bool needPathFallback =
        (m_RawVolumeHandleForCancel.load(std::memory_order_acquire) == INVALID_HANDLE_VALUE ||
         m_IsFallbackDirectoryWalk);

    {
        std::unique_lock lock(m_MapMutex);
        bool changed = false;

        for (const auto& ev : events) {
            const uint64_t frn = ev.fileReferenceNumber;
            if (ev.reason & USN_REASON_FILE_DELETE) {
                const bool erased = m_Store.erase(frn);
                changed = erased || changed;
                if (erased) {
                    mutatedFrnsInBatch.insert(frn);
                }
                deletedInBatch.insert(frn);
            } else if ((ev.reason & USN_REASON_FILE_CREATE) ||
                       (ev.reason & USN_REASON_RENAME_NEW_NAME)) {
                deletedInBatch.erase(frn);
                if (!ev.fileName.empty()) {
                    const bool isDir = (ev.fileAttributes & FILE_ATTRIBUTE_DIRECTORY) != 0;
                    FileRecordInit record;
                    record.fileReferenceNumber = frn;
                    record.parentFileReferenceNumber = ev.parentFileReferenceNumber;
                    record.isDirectory = isDir;
                    record.fileAttributes = ev.fileAttributes;
                    record.lastWriteTime = ev.timeStamp;
                    record.fileName = ev.fileName;

                    // `MED-15`: Never blindly zero out `fileSize` / `creationTime` on rename
                    // (`USN_REASON_RENAME_NEW_NAME`) or follow-up close events on an existing FRN.
                    const auto* existing = m_Store.find(frn);
                    if (existing != nullptr) {
                        const FileRecord oldRec = m_Store.view(*existing);
                        if (!isDir) {
                            record.fileSize = oldRec.fileSize;
                        }
                        record.creationTime = oldRec.creationTime;
                        if (record.lastWriteTime == 0) {
                            record.lastWriteTime = oldRec.lastWriteTime;
                        }
                    }

                    m_Store.upsert(record);
                    changed = true;
                    mutatedFrnsInBatch.insert(frn);

                    if (!isDir &&
                        ((ev.reason & USN_REASON_RENAME_NEW_NAME) != 0 ||
                         (ev.reason & USN_REASON_CLOSE) != 0 ||
                         (ev.reason & kUsnDataModifyReasons) != 0 ||
                         record.fileSize == 0) &&
                        !tools3000::service::SensitivePathGuard::isSensitiveCredentialFileName(ev.fileName) &&
                        queuedFrns.insert(frn).second) {
                        const std::wstring fullPath = buildFullPath(frn);
                        if (!tools3000::service::SensitivePathGuard::isSensitiveCredentialDirectoryPath(fullPath)) {
                            pendingStatRefresh.emplace_back(
                                frn,
                                needPathFallback ? fullPath : std::wstring{});
                        }
                    }
                }
            } else if ((ev.reason & USN_REASON_BASIC_INFO_CHANGE) ||
                       ((ev.reason & USN_REASON_CLOSE) && (ev.reason & kUsnDataModifyReasons)) ||
                       (ev.reason & kUsnDataModifyReasons)) {
                const auto* existing = m_Store.find(frn);
                if (existing != nullptr) {
                    const FileRecord oldRec = m_Store.view(*existing);
                    FileRecordInit record;
                    record.fileReferenceNumber = frn;
                    record.parentFileReferenceNumber = oldRec.parentFileReferenceNumber;
                    record.isDirectory = oldRec.isDirectory;
                    record.fileAttributes = ev.fileAttributes ? ev.fileAttributes : oldRec.fileAttributes;
                    record.fileSize = oldRec.fileSize;
                    record.creationTime = oldRec.creationTime;
                    record.lastWriteTime = ev.timeStamp ? ev.timeStamp : oldRec.lastWriteTime;
                    record.fileName = std::wstring(oldRec.fileName);

                    m_Store.upsert(record);
                    changed = true;
                    mutatedFrnsInBatch.insert(frn);

                    if (!oldRec.isDirectory &&
                        ((ev.reason & USN_REASON_CLOSE) != 0 ||
                         (ev.reason & kUsnDataModifyReasons) != 0) &&
                        !tools3000::service::SensitivePathGuard::isSensitiveCredentialFileName(oldRec.fileName) &&
                        queuedFrns.insert(frn).second) {
                        const std::wstring fullPath = buildFullPath(frn);
                        if (!tools3000::service::SensitivePathGuard::isSensitiveCredentialDirectoryPath(fullPath)) {
                            pendingStatRefresh.emplace_back(
                                frn,
                                needPathFallback ? fullPath : std::wstring{});
                        }
                    }
                }
            }
        }

        if (changed) {
            m_Store.compactIfSparse();
            m_FileCount.store(m_Store.size(), std::memory_order_release);
            m_IndexGeneration.fetch_add(1, std::memory_order_release);
            if (!mutatedFrnsInBatch.empty()) {
                m_MeaningfulUsnMutationCount.fetch_add(mutatedFrnsInBatch.size(), std::memory_order_release);
            }
            std::lock_guard<std::mutex> cacheLock(m_SearchCacheMutex);
            m_CachedQuery.clear();
            m_CachedCandidates.clear();
            m_CachedExcludePatterns.clear();
        }
    }

    // Refresh `fileSize`, `creationTime`, and `lastWriteTime` OUTSIDE `m_MapMutex` (`MED-15`)
    // so `size:` and `dm:` queries immediately see updated metadata after writes/renames.
    // 单次批量合并上限同步 stat 最近 64 条，超额条目仅标脏按需水合，确保冷态攒批合并 < 2ms 完成。
    if (!pendingStatRefresh.empty()) {
        constexpr size_t kMaxSyncStatRefreshPerFlush = 64u;
        struct RefreshedMeta {
            uint64_t frn = 0;
            uint64_t fileSize = 0;
            uint64_t creationTime = 0;
            uint64_t lastWriteTime = 0;
        };
        const size_t totalPending = pendingStatRefresh.size();
        const size_t syncStartIdx = (totalPending > kMaxSyncStatRefreshPerFlush)
            ? (totalPending - kMaxSyncStatRefreshPerFlush)
            : 0u;
        std::vector<RefreshedMeta> refreshed;
        refreshed.reserve(totalPending - syncStartIdx);
        for (size_t idx = syncStartIdx; idx < totalPending; ++idx) {
            const auto& [frn, fallbackPath] = pendingStatRefresh[idx];
            if (deletedInBatch.find(frn) != deletedInBatch.end()) continue;
            uint64_t fSize = 0;
            uint64_t cTime = 0;
            uint64_t mTime = 0;
            if (queryFrnDiskMetadata(frn, fallbackPath, fSize, cTime, mTime)) {
                refreshed.push_back(RefreshedMeta{frn, fSize, cTime, mTime});
            }
        }
        if (!refreshed.empty() || syncStartIdx > 0) {
            std::unique_lock statLock(m_MapMutex);
            for (size_t idx = 0; idx < syncStartIdx; ++idx) {
                const uint64_t deferredFrn = pendingStatRefresh[idx].first;
                if (deletedInBatch.find(deferredFrn) == deletedInBatch.end()) {
                    m_Store.markMetadataDirty(deferredFrn);
                }
            }
            for (const auto& item : refreshed) {
                m_Store.updateMetadata(item.frn, item.fileSize, item.creationTime, item.lastWriteTime);
            }
            m_IndexGeneration.fetch_add(1, std::memory_order_release);
            std::lock_guard<std::mutex> cacheLock(m_SearchCacheMutex);
            m_CachedQuery.clear();
            m_CachedCandidates.clear();
            m_CachedExcludePatterns.clear();
        }
    }

    return events.size();
}

size_t MftParser::flushPendingUsnChanges() {
    if (m_PendingUsnCount.load(std::memory_order_acquire) == 0) {
        return 0;
    }

    std::lock_guard<std::mutex> applyLock(m_UsnApplyMutex);
    std::vector<tools3000::service::PendingUsnEvent> batch;
    {
        std::lock_guard<std::mutex> qLock(m_PendingUsnMutex);
        if (m_PendingUsnQueue.empty()) {
            m_PendingUsnFirstQueuedTick = 0;
            m_PendingUsnCount.store(0, std::memory_order_release);
            return 0;
        }
        batch.swap(m_PendingUsnQueue);
        m_PendingUsnFirstQueuedTick = 0;
        m_PendingUsnCount.store(0, std::memory_order_release);
    }

    const size_t applied = applyUsnEventBatchLocked(batch);
    m_PendingUsnFlushCount.fetch_add(1, std::memory_order_release);
    return applied;
}

bool MftParser::flushPendingUsnChangesIfExpired(uint64_t nowTickMs) {
    if (m_PendingUsnCount.load(std::memory_order_acquire) == 0) {
        return false;
    }
    const uint64_t maxAgeMs = m_PendingUsnMaxAgeMs.load(std::memory_order_acquire);
    if (maxAgeMs == 0) {
        return false;
    }
    const uint64_t tick = (nowTickMs != 0) ? nowTickMs : GetTickCount64();
    bool expired = false;
    {
        std::lock_guard<std::mutex> qLock(m_PendingUsnMutex);
        if (!m_PendingUsnQueue.empty() &&
            m_PendingUsnFirstQueuedTick != 0 &&
            tick >= m_PendingUsnFirstQueuedTick &&
            (tick - m_PendingUsnFirstQueuedTick) >= maxAgeMs) {
            expired = true;
        }
    }
    if (expired) {
        flushPendingUsnChanges();
        return true;
    }
    return false;
}

void MftParser::processUsnEventBatch(
    std::vector<tools3000::service::PendingUsnEvent>&& events,
    uint64_t nowTickMs) {
    std::vector<tools3000::service::PendingUsnEvent> filtered;
    filtered.reserve(events.size());
    for (auto& ev : events) {
        if (isIndexRelevantUsnReason(ev.reason, !ev.fileName.empty())) {
            filtered.push_back(std::move(ev));
        }
    }

    if (filtered.empty()) {
        flushPendingUsnChangesIfExpired(nowTickMs);
        return;
    }

    if (m_ColdUsnBatching.load(std::memory_order_acquire)) {
        const uint64_t tick = (nowTickMs != 0) ? nowTickMs : GetTickCount64();
        const size_t limit = m_PendingUsnFlushLimit.load(std::memory_order_acquire);
        const uint64_t maxAgeMs = m_PendingUsnMaxAgeMs.load(std::memory_order_acquire);
        bool needFlush = false;
        {
            std::lock_guard<std::mutex> qLock(m_PendingUsnMutex);
            if (m_PendingUsnQueue.empty()) {
                m_PendingUsnFirstQueuedTick = tick;
            }
            for (auto& ev : filtered) {
                m_PendingUsnQueue.push_back(std::move(ev));
            }
            const size_t queuedSize = m_PendingUsnQueue.size();
            m_PendingUsnCount.store(queuedSize, std::memory_order_release);
            if (queuedSize >= limit) {
                needFlush = true;
            } else if (maxAgeMs > 0 &&
                       m_PendingUsnFirstQueuedTick != 0 &&
                       tick >= m_PendingUsnFirstQueuedTick &&
                       (tick - m_PendingUsnFirstQueuedTick) >= maxAgeMs) {
                needFlush = true;
            }
        }
        if (needFlush) {
            flushPendingUsnChanges();
        }
        return;
    }

    // 热态直通：严格在 m_UsnApplyMutex 内先接出可能残留的冷态待合并队列，再保序合并本批次，
    // 彻底杜绝冷转热临界微秒内的事件乱序竞态。
    std::lock_guard<std::mutex> applyLock(m_UsnApplyMutex);
    std::vector<tools3000::service::PendingUsnEvent> merged;
    bool hadQueued = false;
    if (m_PendingUsnCount.load(std::memory_order_acquire) > 0) {
        std::lock_guard<std::mutex> qLock(m_PendingUsnMutex);
        if (!m_PendingUsnQueue.empty()) {
            merged.swap(m_PendingUsnQueue);
            m_PendingUsnFirstQueuedTick = 0;
            m_PendingUsnCount.store(0, std::memory_order_release);
            hadQueued = true;
        }
    }
    if (hadQueued) {
        merged.reserve(merged.size() + filtered.size());
        for (auto& ev : filtered) {
            merged.push_back(std::move(ev));
        }
        applyUsnEventBatchLocked(merged);
        m_PendingUsnFlushCount.fetch_add(1, std::memory_order_release);
    } else {
        applyUsnEventBatchLocked(filtered);
    }
}

void MftParser::UsnListenerLoop() {
    READ_USN_JOURNAL_DATA_V0 rujd = {0};
    {
        std::lock_guard<std::mutex> usnLock(m_UsnMutex);
        const uint64_t initialUsn = m_CurrentUsn.load(std::memory_order_acquire);
        rujd.StartUsn = (initialUsn != 0) ? static_cast<USN>(initialUsn) : m_UsnJournalData.NextUsn;
        rujd.UsnJournalID = m_UsnJournalData.UsnJournalID;
    }
    rujd.ReasonMask = 0xFFFFFFFF; // All reasons
    rujd.ReturnOnlyOnClose = FALSE;
    rujd.Timeout = 0;
    rujd.BytesToWaitFor = 0;

    std::vector<BYTE> buffer(BUF_LEN);
    DWORD bytesReturned = 0;
    uint32_t consecutiveHandleRecoveries = 0;
    auto isListenerActive = [this]() noexcept -> bool {
        return m_IsListening.load(std::memory_order_acquire) &&
               !m_VolumeRemoved.load(std::memory_order_acquire) &&
               !m_StopRequested.load(std::memory_order_acquire);
    };
    auto sleepInterruptible = [&](uint32_t totalMs) noexcept -> bool {
        for (uint32_t elapsed = 0; elapsed < totalMs; elapsed += 100u) {
            if (!isListenerActive()) return false;
            Sleep((std::min)(100u, totalMs - elapsed));
        }
        return isListenerActive();
    };

    while (isListenerActive()) {
        BOOL ioOk = FALSE;
        DWORD err = ERROR_SUCCESS;
        {
            std::shared_lock<std::shared_mutex> hLock(m_VolumeHandleMutex);
            if (m_hVolume == INVALID_HANDLE_VALUE || m_VolumeRemoved.load(std::memory_order_acquire)) {
                err = ERROR_INVALID_HANDLE;
            } else {
                ioOk = DeviceIoControl(
                    m_hVolume, FSCTL_READ_USN_JOURNAL, &rujd, sizeof(rujd),
                    buffer.data(), BUF_LEN, &bytesReturned, NULL);
                if (!ioOk) err = GetLastError();
            }
        }
        if (!ioOk) {
            if (!isListenerActive()) break;
            if (err == ERROR_JOURNAL_ENTRY_DELETED || err == ERROR_JOURNAL_NOT_ACTIVE) {
                if (QueryUsnJournal() || reopenVolumeHandleForScan()) {
                    {
                        std::lock_guard<std::mutex> usnLock(m_UsnMutex);
                        rujd.UsnJournalID = m_UsnJournalData.UsnJournalID;
                        rujd.StartUsn = m_UsnJournalData.NextUsn;
                    }
                    m_CurrentUsn.store(static_cast<uint64_t>(rujd.StartUsn), std::memory_order_release);
                    consecutiveHandleRecoveries = 0;
                    EnumerateFiles();
                    flushPendingUsnChangesIfExpired();
                    Sleep(100);
                    continue;
                }
            }
            if (tools3000::service::isRecoverableVolumeHandleError(err)) {
                bool recovered = false;
                while (consecutiveHandleRecoveries < tools3000::service::kUsnListenerMaxHandleRecoveries &&
                       isListenerActive()) {
                    const uint32_t backoffMs =
                        tools3000::service::kUsnListenerRecoveryBackoffMs[consecutiveHandleRecoveries++];
                    spdlog::warn(
                        "Drive {}: USN listener DeviceIoControl failed (err={}), attempting volume handle recovery {}/{} after {}ms",
                        m_DriveLetter, err, consecutiveHandleRecoveries,
                        tools3000::service::kUsnListenerMaxHandleRecoveries, backoffMs);
                    if (!sleepInterruptible(backoffMs)) break;
                    if (reopenVolumeHandleForScan()) {
                        {
                            std::lock_guard<std::mutex> usnLock(m_UsnMutex);
                            if (rujd.UsnJournalID != m_UsnJournalData.UsnJournalID) {
                                rujd.UsnJournalID = m_UsnJournalData.UsnJournalID;
                                rujd.StartUsn = m_UsnJournalData.NextUsn;
                                m_CurrentUsn.store(static_cast<uint64_t>(rujd.StartUsn), std::memory_order_release);
                            }
                        }
                        spdlog::info("Drive {}: USN listener recovered volume handle on attempt {}/{}",
                                     m_DriveLetter, consecutiveHandleRecoveries,
                                     tools3000::service::kUsnListenerMaxHandleRecoveries);
                        recovered = true;
                        break;
                    }
                }
                if (recovered) continue;
            }
            if (isListenerActive()) {
                spdlog::warn("Drive {}: USN listener stopped due to DeviceIoControl error (err={})",
                             m_DriveLetter, err);
            }
            break;
        }
        consecutiveHandleRecoveries = 0;

        if (bytesReturned >= sizeof(USN)) {
            rujd.StartUsn = *reinterpret_cast<const USN*>(buffer.data());
            m_CurrentUsn.store(static_cast<uint64_t>(rujd.StartUsn), std::memory_order_release);
            std::lock_guard<std::mutex> usnLock(m_UsnMutex);
            m_UsnJournalData.NextUsn = rujd.StartUsn;
        }

        if (bytesReturned <= sizeof(USN)) {
            flushPendingUsnChangesIfExpired();
            Sleep(50);
            continue;
        }

        DWORD dwRetBytes = bytesReturned - sizeof(USN);
        const BYTE* pRecordBytes = buffer.data() + sizeof(USN);

        if (dwRetBytes > 0) {
            std::vector<tools3000::service::PendingUsnEvent> batch;
            tools3000::service::ParsedUsnRecord parsed{};
            while (dwRetBytes > 0 && tools3000::service::parseUsnRecord(pRecordBytes, dwRetBytes, parsed)) {
                if (parsed.isValid && isIndexRelevantUsnReason(parsed.reason, !parsed.fileName.empty())) {
                    tools3000::service::PendingUsnEvent ev;
                    ev.fileReferenceNumber = parsed.fileReferenceNumber;
                    ev.parentFileReferenceNumber = parsed.parentFileReferenceNumber;
                    ev.reason = parsed.reason;
                    ev.fileAttributes = parsed.fileAttributes;
                    ev.timeStamp = parsed.timeStamp;
                    if ((parsed.reason & USN_REASON_FILE_CREATE) ||
                        (parsed.reason & USN_REASON_RENAME_NEW_NAME)) {
                        ev.fileName.assign(parsed.fileName.data(), parsed.fileName.size());
                    }
                    batch.push_back(std::move(ev));
                }
                if (parsed.recordLength == 0 || parsed.recordLength > dwRetBytes) {
                    break;
                }
                dwRetBytes -= parsed.recordLength;
                pRecordBytes += parsed.recordLength;
            }
            processUsnEventBatch(std::move(batch));
        }
        Sleep(50); // Prevent 100% CPU on fast changes
    }
}

void MftParser::BackgroundHydrateLoop() {
    ScopedBackgroundIoPriority bgIoGuard;

    auto shouldAbort = [this]() noexcept {
        return m_StopHydration.load(std::memory_order_acquire) ||
               m_StopRequested.load(std::memory_order_acquire) ||
               m_VolumeRemoved.load(std::memory_order_acquire) ||
               !m_IsListening.load(std::memory_order_acquire) ||
               m_RawVolumeHandleForCancel.load(std::memory_order_acquire) == INVALID_HANDLE_VALUE;
    };
    if (shouldAbort()) {
        return;
    }

    std::vector<uint64_t> parentDirFrns;
    bool hydrateDriveRoot = false;
    {
        std::shared_lock readLock(m_MapMutex);
        const bool mappedActive = m_Store.isMappedBaselineActive();
        if (mappedActive &&
            m_Store.deltaRecordCount() >= tools3000::service::ServiceStoragePolicy::kMaxMappedDeltaHydrationRecords) {
            return;
        }
        std::unordered_set<uint64_t> seenParents;
        seenParents.reserve(mappedActive ? 512u : 8192u);
        const size_t totalSlots = m_Store.slotCount();
        // 零拷贝 mmap 基线生效期间，严禁把数百万条只读基线老记录全部 CoW 水合抄回私有堆；
        // 基线老文件采用搜索视口按需水合，后台水合仅处理 Delta 层中少量新建未水合文件。
        const size_t startSlot = mappedActive ? m_Store.baselineRecordCount() : 0u;
        for (size_t i = startSlot; i < totalSlots; ++i) {
            if ((i & 0x3FFFu) == 0 && shouldAbort()) {
                return;
            }
            const auto* rec = m_Store.at(i);
            if (!rec || rec->isDirectory() || rec->isMetadataHydrated()) {
                continue;
            }
            if (rec->parentFrn == 0) {
                hydrateDriveRoot = true;
            } else if (seenParents.insert(rec->parentFrn).second) {
                const std::wstring dirPath = buildFullPath(rec->parentFrn);
                if (!tools3000::service::SensitivePathGuard::isSensitiveCredentialDirectoryPath(dirPath)) {
                    parentDirFrns.push_back(rec->parentFrn);
                }
            }
        }
    }

    if (parentDirFrns.empty() && !hydrateDriveRoot) {
        return;
    }

    struct HydratedBatchItem {
        uint64_t frn = 0;
        uint64_t fileSize = 0;
        uint64_t creationTime = 0;
        uint64_t lastWriteTime = 0;
    };
    constexpr size_t kFlushBatchThreshold = 4096;
    std::vector<HydratedBatchItem> batch;
    batch.reserve(kFlushBatchThreshold + 256);
    std::vector<BYTE> dirBuffer(65536);

    auto flushHydratedBatch = [&]() {
        if (batch.empty() || shouldAbort()) {
            batch.clear();
            return;
        }
        {
            std::unique_lock writeLock(m_MapMutex);
            for (const auto& item : batch) {
                // 全盘后台水合不向内存侧表灌入数百万条 creationTime（搜索展示前排按需水合即可拿到精确创建时间）
                m_Store.updateMetadata(item.frn, item.fileSize, 0ULL, item.lastWriteTime);
            }
            m_IndexGeneration.fetch_add(1, std::memory_order_release);
        }
        batch.clear();
    };

    auto scanDirectoryHandle = [&](HANDLE hDir) {
        struct ScopedActiveDirHandle {
            std::atomic<HANDLE>& slot;
            explicit ScopedActiveDirHandle(std::atomic<HANDLE>& s, HANDLE h) noexcept : slot(s) {
                slot.store(h, std::memory_order_release);
            }
            ~ScopedActiveDirHandle() noexcept {
                slot.store(INVALID_HANDLE_VALUE, std::memory_order_release);
            }
        } activeDirGuard(m_ActiveDirHandleForCancel, hDir);

        FILE_INFO_BY_HANDLE_CLASS infoClass = FileIdBothDirectoryRestartInfo;
        while (!shouldAbort() &&
               GetFileInformationByHandleEx(hDir, infoClass, dirBuffer.data(), static_cast<DWORD>(dirBuffer.size()))) {
            infoClass = FileIdBothDirectoryInfo;
            const BYTE* cursor = dirBuffer.data();
            while (cursor != nullptr) {
                const auto* entry = reinterpret_cast<const FILE_ID_BOTH_DIR_INFO*>(cursor);
                const bool isDir = (entry->FileAttributes & FILE_ATTRIBUTE_DIRECTORY) != 0;
                const uint64_t fileId = static_cast<uint64_t>(entry->FileId.QuadPart);
                if (!isDir && fileId != 0) {
                    batch.push_back(HydratedBatchItem{
                        fileId,
                        static_cast<uint64_t>(entry->EndOfFile.QuadPart),
                        static_cast<uint64_t>(entry->CreationTime.QuadPart),
                        static_cast<uint64_t>(entry->LastWriteTime.QuadPart),
                    });
                }
                if (entry->NextEntryOffset == 0) {
                    break;
                }
                cursor += entry->NextEntryOffset;
            }
            if (batch.size() >= kFlushBatchThreshold) {
                flushHydratedBatch();
            }
        }
    };

    if (hydrateDriveRoot && !shouldAbort()) {
        const std::wstring rootDir = !m_RootPath.empty()
            ? m_RootPath
            : std::wstring{static_cast<wchar_t>(getHostDriveLetter()), L':', L'\\'};
        HANDLE hRoot = CreateFileW(
            rootDir.c_str(),
            FILE_LIST_DIRECTORY | SYNCHRONIZE,
            FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE,
            nullptr,
            OPEN_EXISTING,
            FILE_FLAG_BACKUP_SEMANTICS,
            nullptr);
        if (hRoot != INVALID_HANDLE_VALUE) {
            scanDirectoryHandle(hRoot);
            CloseHandle(hRoot);
        }
    }

    for (size_t idx = 0; idx < parentDirFrns.size(); ++idx) {
        if (shouldAbort()) {
            return;
        }
        FILE_ID_DESCRIPTOR desc{};
        desc.dwSize = sizeof(desc);
        desc.Type = FileIdType;
        desc.FileId.QuadPart = static_cast<LONGLONG>(parentDirFrns[idx]);
        HANDLE hDir = INVALID_HANDLE_VALUE;
        {
            std::shared_lock<std::shared_mutex> hLock(m_VolumeHandleMutex);
            if (m_hVolume != INVALID_HANDLE_VALUE && !shouldAbort()) {
                hDir = OpenFileById(
                    m_hVolume,
                    &desc,
                    FILE_LIST_DIRECTORY | SYNCHRONIZE,
                    FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE,
                    nullptr,
                    FILE_FLAG_BACKUP_SEMANTICS | FILE_FLAG_OPEN_REPARSE_POINT);
            }
        }
        if (hDir != INVALID_HANDLE_VALUE) {
            scanDirectoryHandle(hDir);
            CloseHandle(hDir);
        }
        if ((idx & 0x3Fu) == 0x3Fu) {
            SwitchToThread();
        }
    }

    flushHydratedBatch();
}

void MftParser::StartListening() {
    if (m_IsFallbackDirectoryWalk ||
        m_VolumeRemoved.load(std::memory_order_acquire) ||
        m_RawVolumeHandleForCancel.load(std::memory_order_acquire) == INVALID_HANDLE_VALUE) {
        return;
    }
    StopListening();
    if (m_VolumeRemoved.load(std::memory_order_acquire) ||
        m_RawVolumeHandleForCancel.load(std::memory_order_acquire) == INVALID_HANDLE_VALUE) {
        return;
    }
    m_StopHydration.store(false, std::memory_order_release);
    m_IsListening.store(true, std::memory_order_release);
    m_ListenerThread = std::make_unique<std::thread>(&MftParser::UsnListenerLoop, this);
    // 机械硬盘（HDD）随机寻道仅 ~100 IOPS：跳过全盘数十万目录的后台随机预水合，
    // 搜索结果页已具备按需实时元数据水合，彻底杜绝机械盘持续 100% 磁盘占用与系统卡顿。
    if (m_IsRotationalDisk) {
        spdlog::info("Drive {}: rotational HDD detected (disk #{}); skipping background random directory hydration to protect disk I/O",
                     m_DriveLetter, m_PhysicalDiskNumber);
    } else {
        m_HydrationThread = std::make_unique<std::thread>(&MftParser::BackgroundHydrateLoop, this);
    }
}

void MftParser::StopListening() {
    m_IsListening.store(false, std::memory_order_release);
    m_StopHydration.store(true, std::memory_order_release);
    if (HANDLE hActiveDir = m_ActiveDirHandleForCancel.load(std::memory_order_acquire);
        hActiveDir != INVALID_HANDLE_VALUE && hActiveDir != nullptr) {
        CancelIoEx(hActiveDir, nullptr);
    }
    if (HANDLE hVol = m_RawVolumeHandleForCancel.load(std::memory_order_acquire);
        hVol != INVALID_HANDLE_VALUE && hVol != nullptr) {
        CancelIoEx(hVol, nullptr);
    }
    if (m_HydrationThread && m_HydrationThread->joinable()) {
        m_HydrationThread->join();
    }
    m_HydrationThread.reset();
    if (m_ListenerThread && m_ListenerThread->joinable()) {
        m_ListenerThread->join();
    }
    m_ListenerThread.reset();
    if (!m_StopRequested.load(std::memory_order_acquire) &&
        !m_VolumeRemoved.load(std::memory_order_acquire)) {
        flushPendingUsnChanges();
    }
}

bool MftParser::releaseVolumeHandleForRemoval() noexcept {
    m_VolumeRemoved.store(true, std::memory_order_release);
    m_StopRequested.store(true, std::memory_order_release);
    m_StopHydration.store(true, std::memory_order_release);
    m_IsListening.store(false, std::memory_order_release);

    // 毫秒级无锁打断在途目录水合与卷设备同步 I/O，确保后续获取写锁与关句柄 < 50ms 完成
    if (HANDLE hActiveDir = m_ActiveDirHandleForCancel.load(std::memory_order_acquire);
        hActiveDir != INVALID_HANDLE_VALUE && hActiveDir != nullptr) {
        CancelIoEx(hActiveDir, nullptr);
    }
    if (HANDLE hCancel = m_RawVolumeHandleForCancel.load(std::memory_order_acquire);
        hCancel != INVALID_HANDLE_VALUE && hCancel != nullptr) {
        CancelIoEx(hCancel, nullptr);
    }

    HANDLE hToClose = INVALID_HANDLE_VALUE;
    {
        std::unique_lock<std::shared_mutex> hLock(m_VolumeHandleMutex);
        hToClose = m_hVolume;
        m_hVolume = INVALID_HANDLE_VALUE;
        m_RawVolumeHandleForCancel.store(INVALID_HANDLE_VALUE, std::memory_order_release);
    }
    if (hToClose != INVALID_HANDLE_VALUE && hToClose != nullptr) {
        CloseHandle(hToClose);
        return true;
    }
    return false;
}

HANDLE MftParser::getVolumeHandle() const noexcept {
    std::shared_lock<std::shared_mutex> hLock(m_VolumeHandleMutex);
    return m_hVolume;
}

bool MftParser::reopenVolumeHandleAndResume() {
    StopListening();
    if (m_DriveLetter == 0 && m_DevicePath.empty()) return false;
    m_VolumeRemoved.store(false, std::memory_order_release);
    resetStopRequest();
    if (!reopenVolumeHandleForScan()) {
        releaseVolumeHandleForRemoval();
        return false;
    }
    if (m_InitialScanDone.load(std::memory_order_acquire)) {
        const uint64_t lastUsn = getCurrentUsn();
        if (lastUsn != 0) (void)catchUpUsnJournal(lastUsn);
        StartListening();
    }
    return true;
}

bool MftParser::isDriveRotationalDisk(char driveLetter) noexcept {
    if (!((driveLetter >= 'A' && driveLetter <= 'Z') || (driveLetter >= 'a' && driveLetter <= 'z'))) {
        return false;
    }
    const char upperDrive = (driveLetter >= 'a' && driveLetter <= 'z')
        ? static_cast<char>(driveLetter - 'a' + 'A')
        : driveLetter;
    const std::wstring volPath = std::wstring(L"\\\\.\\") + static_cast<wchar_t>(upperDrive) + L":";
    return detectVolumeStorageTopology(volPath).isRotational;
}

bool MftParser::Initialize(char driveLetter) {
    auto desc = tools3000::common::volume_mount::makeDriveVolumeDescriptor(driveLetter);
    if (desc.mountRoot.empty()) {
        desc.driveLetter = driveLetter;
        desc.hostDriveLetter = driveLetter;
        desc.mountRoot = {static_cast<wchar_t>(driveLetter), L':', L'\\'};
        desc.devicePath = std::wstring(L"\\\\.\\") + static_cast<wchar_t>(driveLetter) + L":";
        desc.volumeKey = (driveLetter != 0) ? std::string(1, driveLetter) : std::string();
    }
    return Initialize(desc);
}

bool MftParser::Initialize(const tools3000::common::volume_mount::VolumeDescriptor& desc) {
    StopListening();
    {
        std::unique_lock<std::shared_mutex> hLock(m_VolumeHandleMutex);
        if (m_hVolume != INVALID_HANDLE_VALUE) {
            CloseHandle(m_hVolume);
            m_hVolume = INVALID_HANDLE_VALUE;
        }
        m_RawVolumeHandleForCancel.store(INVALID_HANDLE_VALUE, std::memory_order_release);
    }
    m_VolumeRemoved.store(false, std::memory_order_release);
    resetStopRequest();
    resetParserJournalIdState(this);
    m_InitialScanDone.store(false, std::memory_order_release);
    m_LastEnumerateFailed.store(false, std::memory_order_release);
    m_ScanStartTickMs.store(0, std::memory_order_release);
    m_DriveLetter = desc.driveLetter;
    m_RootPath = !desc.mountRoot.empty()
        ? tools3000::common::volume_mount::normalizeMountRoot(desc.mountRoot)
        : std::wstring{static_cast<wchar_t>(desc.driveLetter), L':', L'\\'};
    m_HostDriveLetter = (desc.hostDriveLetter != 0)
        ? desc.hostDriveLetter
        : ((!m_RootPath.empty()) ? tools3000::common::volume_mount::toUpperAsciiDrive(m_RootPath[0]) : m_DriveLetter);
    m_VolumeGuid = desc.volumeGuid;
    m_DevicePath = !desc.devicePath.empty()
        ? desc.devicePath
        : ((!m_VolumeGuid.empty()) ? tools3000::common::volume_mount::volumeGuidToDevicePath(m_VolumeGuid)
                                   : (std::wstring(L"\\\\.\\") + static_cast<wchar_t>(m_DriveLetter) + L":"));
    m_VolumeKey = !desc.volumeKey.empty()
        ? desc.volumeKey
        : tools3000::common::volume_mount::makeVolumeKey(m_DriveLetter, m_RootPath);
    m_VolumeGuidBytes = desc.guidBytes;
    m_HasVolumeGuidBytes = desc.hasGuidBytes;
    m_Store.setDriveLetter(m_DriveLetter);
    m_Store.setMountRoot(m_RootPath);
    m_VolumeSerial = getVolumeSerialNumber();
    m_Initialized = true;
    const std::wstring queryRoot = !m_VolumeGuid.empty() ? m_VolumeGuid : m_RootPath;
    m_DriveType = GetDriveTypeW(queryRoot.c_str());
    if (m_DriveType == DRIVE_UNKNOWN || m_DriveType == DRIVE_NO_ROOT_DIR) {
        m_DriveType = GetDriveTypeW(m_RootPath.c_str());
    }
    {
        const auto topo = detectVolumeStorageTopology(m_DevicePath);
        m_IsRotationalDisk = topo.isRotational;
        m_HasPhysicalDiskNumber = topo.hasDiskNumber;
        m_PhysicalDiskNumber = topo.diskNumber;
        spdlog::info("Volume {} storage topology detected (rotationalHdd={}, physicalDisk={})",
                     m_VolumeKey,
                     m_IsRotationalDisk ? "true" : "false",
                     m_HasPhysicalDiskNumber ? std::to_string(m_PhysicalDiskNumber) : "unknown");
    }
    {
        wchar_t labelBuf[MAX_PATH + 1]{};
        if (GetVolumeInformationW(queryRoot.c_str(), labelBuf, MAX_PATH, nullptr, nullptr, nullptr, nullptr, 0)) {
            m_VolumeLabel.assign(labelBuf);
        } else {
            m_VolumeLabel.clear();
        }
    }

    // 优先尝试以直接 NTFS 卷设备句柄打开以实现 100ms 级 MFT 全盘枚举（无盘符卷直连 \\?\Volume{GUID}）
    HANDLE hOpened = openVolumeDeviceHandle(m_DevicePath);
    {
        std::unique_lock<std::shared_mutex> hLock(m_VolumeHandleMutex);
        m_hVolume = hOpened;
        m_RawVolumeHandleForCancel.store(hOpened, std::memory_order_release);
    }

    if (hOpened == INVALID_HANDLE_VALUE || !QueryUsnJournal()) {
        {
            std::unique_lock<std::shared_mutex> hLock(m_VolumeHandleMutex);
            if (m_hVolume != INVALID_HANDLE_VALUE) {
                CloseHandle(m_hVolume);
                m_hVolume = INVALID_HANDLE_VALUE;
            }
            m_RawVolumeHandleForCancel.store(INVALID_HANDLE_VALUE, std::memory_order_release);
        }
        // 当以非管理员或便携模式运行时，自动启用极速目录树遍历作为优雅回退（独立以挂载根 m_RootPath 启动）
        m_IsFallbackDirectoryWalk = true;
        spdlog::warn("Volume handle unavailable (Error: {}). Enabled DirectoryWalk fallback mode for volume {}",
                     GetLastError(), m_VolumeKey);
        return true;
    }

    m_IsFallbackDirectoryWalk = false;
    return true;
}

bool MftParser::reopenVolumeHandleForScan() {
    if ((m_DriveLetter == 0 && m_DevicePath.empty()) ||
        m_StopRequested.load(std::memory_order_acquire) ||
        m_VolumeRemoved.load(std::memory_order_acquire)) {
        return false;
    }
    const std::wstring devPath = !m_DevicePath.empty()
        ? m_DevicePath
        : (std::wstring(L"\\\\.\\") + static_cast<wchar_t>(m_DriveLetter) + L":");
    HANDLE hNew = openVolumeDeviceHandle(devPath);
    if (hNew == INVALID_HANDLE_VALUE) {
        const DWORD openErr = GetLastError();
        spdlog::warn("Volume {}: reopenVolumeHandleForScan CreateFileW failed (err={})",
                     m_VolumeKey, openErr);
        SetLastError(openErr);
        return false;
    }

    HANDLE hOld = INVALID_HANDLE_VALUE;
    {
        std::unique_lock<std::shared_mutex> hLock(m_VolumeHandleMutex);
        if (m_StopRequested.load(std::memory_order_acquire) ||
            m_VolumeRemoved.load(std::memory_order_acquire)) {
            CloseHandle(hNew);
            return false;
        }
        hOld = m_hVolume;
        m_hVolume = hNew;
        m_RawVolumeHandleForCancel.store(hNew, std::memory_order_release);
    }
    if (hOld != INVALID_HANDLE_VALUE && hOld != nullptr) CloseHandle(hOld);

    if (!QueryUsnJournal()) {
        const DWORD journalErr = GetLastError();
        spdlog::warn("Drive {}: reopenVolumeHandleForScan QueryUsnJournal failed (err={})",
                     m_DriveLetter, journalErr);
        HANDLE hToClose = INVALID_HANDLE_VALUE;
        {
            std::unique_lock<std::shared_mutex> hLock(m_VolumeHandleMutex);
            if (m_hVolume == hNew) {
                hToClose = m_hVolume;
                m_hVolume = INVALID_HANDLE_VALUE;
                m_RawVolumeHandleForCancel.store(INVALID_HANDLE_VALUE, std::memory_order_release);
            }
        }
        if (hToClose != INVALID_HANDLE_VALUE && hToClose != nullptr) CloseHandle(hToClose);
        SetLastError(journalErr);
        return false;
    }

    m_IsFallbackDirectoryWalk = false;
    spdlog::info("Drive {}: reopened volume handle for scan/USN monitoring", m_DriveLetter);
    return true;
}

bool MftParser::QueryUsnJournal() {
    DWORD br = 0;
    USN_JOURNAL_DATA_V0 localData{};
    BOOL ok = FALSE;
    DWORD lastErr = ERROR_SUCCESS;
    {
        std::shared_lock<std::shared_mutex> hLock(m_VolumeHandleMutex);
        if (m_hVolume == INVALID_HANDLE_VALUE || m_VolumeRemoved.load(std::memory_order_acquire)) {
            SetLastError(ERROR_INVALID_HANDLE);
            return false;
        }
        ok = DeviceIoControl(m_hVolume, FSCTL_QUERY_USN_JOURNAL, NULL, 0, &localData, sizeof(localData), &br, NULL);
        if (!ok) {
            lastErr = GetLastError();
            // Try creating it
            CREATE_USN_JOURNAL_DATA cujd;
            cujd.MaximumSize = 0; // default
            cujd.AllocationDelta = 0; // default
            if (!DeviceIoControl(m_hVolume, FSCTL_CREATE_USN_JOURNAL, &cujd, sizeof(cujd), NULL, 0, &br, NULL)) {
                const DWORD createErr = GetLastError();
                SetLastError(lastErr != ERROR_SUCCESS ? lastErr : createErr);
                return false;
            }
            // Try query again
            ok = DeviceIoControl(m_hVolume, FSCTL_QUERY_USN_JOURNAL, NULL, 0, &localData, sizeof(localData), &br, NULL);
            if (!ok) {
                lastErr = GetLastError();
            }
        }
    }
    if (!ok) {
        SetLastError(lastErr);
        return false;
    }
    std::lock_guard<std::mutex> usnLock(m_UsnMutex);
    m_UsnJournalData = localData;
    setParserLiveJournalId(this, static_cast<uint64_t>(localData.UsnJournalID));
    return true;
}

void MftParser::EnumerateFilesViaDirectoryWalk(char driveLetter) {
    // 介质分流：仅机械盘进入后台 I/O 并周期性让步，SSD 目录遍历全速不降级
    const bool rotational = m_IsRotationalDisk;
    ScopedBackgroundIoPriority bgIoGuard(rotational);
    constexpr uint32_t kHddDirYieldEvery = 64u;
    uint32_t dirsSinceYield = 0;
    ScopedScanPhaseGuard phaseGuard(m_ScanPhase, ScanPhase::Scanning);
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

void MftParser::EnumerateFiles() {
    auto isAborted = [this]() noexcept -> bool {
        return m_StopRequested.load(std::memory_order_acquire) ||
               m_VolumeRemoved.load(std::memory_order_acquire);
    };
    if (isAborted()) return;

    const size_t previousFileCount = m_FileCount.load(std::memory_order_acquire);
    const bool hadHealthyIndex =
        m_InitialScanDone.load(std::memory_order_acquire) && previousFileCount > 0;
    auto isRootAccessible = [this]() noexcept -> bool {
        if (!m_RootPath.empty()) return GetFileAttributesW(m_RootPath.c_str()) != INVALID_FILE_ATTRIBUTES;
        if (m_DriveLetter == 0) return false;
        const std::wstring root{static_cast<wchar_t>(m_DriveLetter), L':', L'\\'};
        return GetFileAttributesW(root.c_str()) != INVALID_FILE_ATTRIBUTES;
    };
    auto resetStore = [this](size_t reserveCount, bool clearPending, bool clearReadyFlag) {
        if (clearPending) clearPendingUsnQueue();
        std::unique_lock lock(m_MapMutex);
        if (clearReadyFlag) m_InitialScanDone.store(false, std::memory_order_release);
        m_Store.clear();
        m_Store.setDriveLetter(m_DriveLetter);
        m_Store.setMountRoot(m_RootPath);
        if (reserveCount > 0) m_Store.reserve(reserveCount);
        m_FileCount.store(0, std::memory_order_release);
    };
    auto runDirectoryWalkRebuild = [&](bool allowEmptyWhenPreviouslyPopulated) -> bool {
        if (!isRootAccessible()) {
            spdlog::error("Drive {}: directory walk aborted because volume root is inaccessible (prevCount={})",
                          m_DriveLetter, previousFileCount);
            m_LastEnumerateFailed.store(true, std::memory_order_release);
            return false;
        }
        resetStore(0, /*clearPending=*/true, /*clearReadyFlag=*/true);
        EnumerateFilesViaDirectoryWalk(m_DriveLetter);
        if (isAborted()) return false;
        const size_t walkCount = m_FileCount.load(std::memory_order_acquire);
        const bool accepted = tools3000::service::shouldAcceptRebuiltVolumeResult(
            /*enumFinishedNormally=*/true, previousFileCount, walkCount, allowEmptyWhenPreviouslyPopulated);
        if (accepted) {
            m_LastEnumerateFailed.store(false, std::memory_order_release);
            m_InitialScanDone.store(true, std::memory_order_release);
            return true;
        }
        m_LastEnumerateFailed.store(true, std::memory_order_release);
        return false;
    };

    // 在清空已有健康 m_Store 之前，先预检卷句柄健康度并尝试无损自愈重开
    if (!m_IsFallbackDirectoryWalk) {
        const bool handleMissing =
            (m_RawVolumeHandleForCancel.load(std::memory_order_acquire) == INVALID_HANDLE_VALUE);
        if (handleMissing || !QueryUsnJournal()) {
            const DWORD probeErr = handleMissing ? ERROR_INVALID_HANDLE : GetLastError();
            spdlog::warn("Drive {}: volume handle pre-check failed before MFT rebuild (err={}, prevCount={}), reopening volume handle...",
                         m_DriveLetter, probeErr, previousFileCount);
            if (!reopenVolumeHandleForScan()) {
                if (isAborted()) {
                    spdlog::info("Drive {}: MFT rebuild cancelled during handle reopen.", m_DriveLetter);
                    return;
                }
                if (hadHealthyIndex) {
                    spdlog::error("Drive {}: volume handle reopen failed; preserving existing healthy index ({} files) and aborting rebuild",
                                  m_DriveLetter, previousFileCount);
                    m_LastEnumerateFailed.store(true, std::memory_order_release);
                    return;
                }
                (void)runDirectoryWalkRebuild(/*allowEmptyWhenPreviouslyPopulated=*/true);
                return;
            }
        }
    } else {
        (void)runDirectoryWalkRebuild(/*allowEmptyWhenPreviouslyPopulated=*/true);
        return;
    }

    ScopedScanPhaseGuard phaseGuard(m_ScanPhase, ScanPhase::Scanning);
    m_ScanStartTickMs.store(GetTickCount64(), std::memory_order_release);
    m_ScannedRecords.store(0, std::memory_order_release);
    spdlog::info("Drive {}: starting MFT enumeration...", m_DriveLetter);

    bool storeCleared = false;
    bool mftAccepted = false;
    DWORD finalEnumErr = ERROR_SUCCESS;
    USN enumHighUsn = 0;
    uint64_t enumJournalId = 0;
    int lastEnumCount = 0;
    std::vector<BYTE> buffer(BUF_LEN);
    FileRecordInit reusableRecord;
    reusableRecord.fileName.reserve(128);

    for (int attempt = 0; attempt < 2; ++attempt) {
        if (isAborted()) {
            spdlog::info("Drive {}: MFT enumeration interrupted by stop/removal request.", m_DriveLetter);
            return;
        }

        size_t estimatedRecords = 131072;
        {
            NTFS_VOLUME_DATA_BUFFER ntfsVolData{};
            DWORD volBytesReturned = 0;
            BOOL volInfoOk = FALSE;
            DWORD volInfoErr = ERROR_SUCCESS;
            {
                std::shared_lock<std::shared_mutex> hLock(m_VolumeHandleMutex);
                if (m_hVolume != INVALID_HANDLE_VALUE && !m_VolumeRemoved.load(std::memory_order_acquire)) {
                    volInfoOk = DeviceIoControl(
                        m_hVolume, FSCTL_GET_NTFS_VOLUME_DATA, nullptr, 0,
                        &ntfsVolData, sizeof(ntfsVolData), &volBytesReturned, nullptr);
                    if (!volInfoOk) volInfoErr = GetLastError();
                } else {
                    volInfoErr = ERROR_INVALID_HANDLE;
                }
            }
            if (volInfoOk && ntfsVolData.BytesPerFileRecordSegment > 0 &&
                ntfsVolData.MftValidDataLength.QuadPart > 0) {
                const uint64_t rawSlots =
                    static_cast<uint64_t>(ntfsVolData.MftValidDataLength.QuadPart) /
                    static_cast<uint64_t>(ntfsVolData.BytesPerFileRecordSegment);
                estimatedRecords = static_cast<size_t>(std::clamp<uint64_t>(rawSlots, 65536ULL, 8000000ULL));
            } else if (!volInfoOk) {
                spdlog::warn("Drive {}: FSCTL_GET_NTFS_VOLUME_DATA failed (err={}), using default estimate",
                             m_DriveLetter, volInfoErr);
            }
            m_EstimatedRecords.store(static_cast<uint64_t>(estimatedRecords), std::memory_order_release);
        }

        if (!QueryUsnJournal()) {
            finalEnumErr = GetLastError();
            if (attempt == 0) {
                spdlog::warn("Drive {}: QueryUsnJournal failed during MFT enumeration (err={}), reopening volume handle and retrying...",
                             m_DriveLetter, finalEnumErr);
                if (reopenVolumeHandleForScan()) continue;
            }
            break;
        }
        {
            std::lock_guard<std::mutex> usnLock(m_UsnMutex);
            enumHighUsn = m_UsnJournalData.NextUsn;
            enumJournalId = static_cast<uint64_t>(m_UsnJournalData.UsnJournalID);
        }
        if (storeCleared) resetStore(estimatedRecords, /*clearPending=*/false, /*clearReadyFlag=*/false);

        MFT_ENUM_DATA_V0 med{0, 0, enumHighUsn};
        DWORD bytesReturned = 0;
        DWORD enumBreakErr = ERROR_SUCCESS;
        int count = 0;

        while (!isAborted()) {
            BOOL enumOk = FALSE;
            {
                std::shared_lock<std::shared_mutex> hLock(m_VolumeHandleMutex);
                if (m_hVolume == INVALID_HANDLE_VALUE || m_VolumeRemoved.load(std::memory_order_acquire)) {
                    enumBreakErr = ERROR_INVALID_HANDLE;
                    break;
                }
                enumOk = DeviceIoControl(
                    m_hVolume, FSCTL_ENUM_USN_DATA, &med, sizeof(med),
                    buffer.data(), BUF_LEN, &bytesReturned, NULL);
                if (!enumOk) enumBreakErr = GetLastError();
            }
            if (!enumOk) break;
            if (bytesReturned < sizeof(USN)) {
                enumBreakErr = ERROR_INVALID_DATA;
                break;
            }
            USN* pUsn = reinterpret_cast<USN*>(buffer.data());
            if (bytesReturned == sizeof(USN)) {
                if (*pUsn > 0 && static_cast<DWORDLONG>(*pUsn) > med.StartFileReferenceNumber) {
                    med.StartFileReferenceNumber = static_cast<DWORDLONG>(*pUsn);
                    continue;
                }
                enumBreakErr = (count > 0) ? ERROR_HANDLE_EOF : ERROR_NO_MORE_FILES;
                break;
            }

            // 首笔有效 MFT 数据落库前才清空旧健康索引，确保首调用句柄失效时原健康库 0 损伤
            if (!storeCleared) {
                resetStore(estimatedRecords, /*clearPending=*/true, /*clearReadyFlag=*/true);
                storeCleared = true;
            }

            DWORD dwRetBytes = bytesReturned - sizeof(USN);
            const BYTE* pRecordBytes = buffer.data() + sizeof(USN);

            std::unique_lock lock(m_MapMutex);
            tools3000::service::ParsedUsnRecord parsed{};
            while (!m_StopRequested.load(std::memory_order_relaxed) &&
                   !m_VolumeRemoved.load(std::memory_order_relaxed) &&
                   dwRetBytes > 0 &&
                   tools3000::service::parseUsnRecord(pRecordBytes, dwRetBytes, parsed)) {
                if (parsed.isValid && !parsed.fileName.empty()) {
                    reusableRecord.fileReferenceNumber = parsed.fileReferenceNumber;
                    reusableRecord.parentFileReferenceNumber = parsed.parentFileReferenceNumber;
                    reusableRecord.isDirectory = (parsed.fileAttributes & FILE_ATTRIBUTE_DIRECTORY) != 0;
                    reusableRecord.fileAttributes = parsed.fileAttributes;
                    reusableRecord.fileSize = 0;
                    reusableRecord.creationTime = 0;
                    reusableRecord.lastWriteTime = parsed.timeStamp;
                    reusableRecord.fileName.assign(parsed.fileName.data(), parsed.fileName.size());
                    m_Store.upsert(reusableRecord, /*metadataHydrated=*/false, /*bulkImport=*/true);
                    count++;
                }
                if (parsed.recordLength == 0 || parsed.recordLength > dwRetBytes) break;
                dwRetBytes -= parsed.recordLength;
                pRecordBytes += parsed.recordLength;
            }
            m_FileCount.store(m_Store.size(), std::memory_order_release);
            m_ScannedRecords.store(static_cast<uint64_t>(count), std::memory_order_release);
            med.StartFileReferenceNumber = *pUsn;
        }

        if (isAborted()) {
            spdlog::info("Drive {}: MFT enumeration interrupted by stop/removal request.", m_DriveLetter);
            return;
        }

        lastEnumCount = count;
        finalEnumErr = enumBreakErr;
        if (tools3000::service::shouldAcceptRebuiltVolumeResult(
                tools3000::service::isNormalMftEnumTermination(enumBreakErr),
                previousFileCount, static_cast<size_t>(count), /*usedDirectoryWalkFallback=*/false)) {
            if (!storeCleared) {
                resetStore(0, /*clearPending=*/true, /*clearReadyFlag=*/false);
                storeCleared = true;
            }
            mftAccepted = true;
            break;
        }

        if (attempt == 0) {
            spdlog::warn("Drive {}: FSCTL_ENUM_USN_DATA failed (err={}, count={}), reopening volume handle and retrying...",
                         m_DriveLetter, enumBreakErr, count);
            if (reopenVolumeHandleForScan()) continue;
        }
        break;
    }

    if (!mftAccepted) {
        if (!storeCleared && hadHealthyIndex) {
            spdlog::error("Drive {}: MFT enumeration failed (err={}, prevCount={}); preserving existing healthy index and marking rebuild failed",
                          m_DriveLetter, finalEnumErr, previousFileCount);
            m_LastEnumerateFailed.store(true, std::memory_order_release);
            return;
        }
        if (isRootAccessible() && !isAborted()) {
            spdlog::warn("Drive {}: MFT enumeration failed (err={}, count={}), falling back to directory walk enumeration",
                         m_DriveLetter, finalEnumErr, lastEnumCount);
            if (runDirectoryWalkRebuild(/*allowEmptyWhenPreviouslyPopulated=*/false)) return;
        }
        spdlog::error("Drive {}: MFT enumeration failed and could not recover (err={}, prevCount={}, newCount={}); blocking snapshot overwrite",
                      m_DriveLetter, finalEnumErr, previousFileCount, lastEnumCount);
        resetStore(0, /*clearPending=*/false, /*clearReadyFlag=*/true);
        m_LastEnumerateFailed.store(true, std::memory_order_release);
        return;
    }

    m_ScanPhase.store(static_cast<uint8_t>(ScanPhase::BuildingHierarchy), std::memory_order_release);
    size_t storeCount = 0;
    uint64_t storeBytes = 0;
    {
        std::unique_lock lock(m_MapMutex);
        // Precompute full directory hierarchy & pathTier bitfields once after out-of-order MFT scan (`P-02`).
        m_Store.recomputeHierarchyMetadata();
        // Names repeat heavily across a volume, so interning pays for itself
        // during enumeration; afterwards only a trickle of USN updates arrives
        // and the lookup table is no longer worth its footprint.
        m_Store.releaseBuildScratch();
        m_Store.shrinkExcessCapacity();
        // `MED-14`: Read `m_Store.size()` and `m_Store.approximateBytes()` strictly BEFORE
        // releasing `m_MapMutex` so concurrent USN listener / snapshot readers never race.
        storeCount = m_Store.size();
        m_FileCount.store(storeCount, std::memory_order_release);
        storeBytes = m_Store.approximateBytes();
        m_InitialScanDone.store(true, std::memory_order_release);
    }
    m_LastEnumerateFailed.store(false, std::memory_order_release);
    m_CurrentUsn.store(static_cast<uint64_t>(enumHighUsn), std::memory_order_release);
    setParserSnapshotJournalId(this, enumJournalId);
    m_IndexGeneration.fetch_add(1, std::memory_order_release);
    spdlog::info("Drive {}: MFT enumeration completed. Indexed {} files ({} MB records+names, {} B/file)",
                 m_DriveLetter, storeCount, storeBytes / (1024 * 1024),
                 storeCount ? storeBytes / storeCount : 0);
}


std::wstring MftParser::buildFullPath(DWORDLONG fileReferenceNumber) const {
    m_LastSearchPathBuildCount.fetch_add(1, std::memory_order_relaxed);
    const auto* stored = m_Store.find(fileReferenceNumber);
    if (!stored) return L"";

    const tools3000::service::StoredFileRecord* chain[512];
    size_t chainLen = 0;
    DWORDLONG visited[512];
    size_t visitedLen = 0;
    DWORDLONG current = fileReferenceNumber;
    for (size_t depth = 0; depth < 512; ++depth) {
        if (visitedLen < 512) {
            visited[visitedLen++] = current;
        }
        const auto* node = m_Store.find(current);
        if (!node) break;
        const uint16_t nLen = node->nameLength();
        bool isDot = false;
        if (nLen == 1) {
            tools3000::service::FileViewScratch dotScratch;
            const auto rec = m_Store.view(*node, dotScratch);
            isDot = (rec.fileName == L".");
        }
        if (nLen > 0 && !isDot) {
            chain[chainLen++] = node;
        }
        if (node->parentFrn == current || node->parentFrn == 0) break;
        if (std::find(visited, visited + visitedLen, node->parentFrn) !=
            (visited + visitedLen)) {
            break;
        }
        current = node->parentFrn;
    }
    if (chainLen == 0) return L"";

    const std::wstring prefix = !m_RootPath.empty()
        ? m_RootPath
        : std::wstring{static_cast<wchar_t>(getHostDriveLetter()), L':', L'\\'};
    size_t estimatedLen = prefix.size();
    for (size_t i = 0; i < chainLen; ++i) {
        estimatedLen += chain[i]->nameLength() + 1;
    }
    std::wstring path;
    path.reserve(estimatedLen);
    path.append(prefix);
    const size_t baseLen = path.size();
    for (size_t i = chainLen; i > 0; --i) {
        if (path.size() > baseLen && path.back() != L'\\') path += L'\\';
        m_Store.appendNameTo(*chain[i - 1], path);
    }
    return path;
}

uint64_t MftParser::getCurrentUsn() const {
    const uint64_t cur = m_CurrentUsn.load(std::memory_order_acquire);
    if (cur != 0) {
        return cur;
    }
    std::lock_guard<std::mutex> usnLock(m_UsnMutex);
    return static_cast<uint64_t>(m_UsnJournalData.NextUsn);
}

uint32_t MftParser::getVolumeSerialNumber() const {
    const std::wstring queryRoot = !m_VolumeGuid.empty()
        ? m_VolumeGuid
        : (!m_RootPath.empty() ? m_RootPath : std::wstring{static_cast<wchar_t>(m_DriveLetter), L':', L'\\'});
    DWORD serial = 0;
    GetVolumeInformationW(queryRoot.c_str(), nullptr, 0, &serial, nullptr, nullptr, nullptr, 0);
    return serial;
}

void MftParser::exportSnapshot(const SnapshotVisitor& visit, uint64_t& outLastUsn, uint32_t& outVolumeSerial) const {
    std::shared_lock lock(m_MapMutex);
    if (visit) {
        tools3000::service::FileViewScratch scratch;
        m_Store.forEach([&](const tools3000::service::StoredFileRecord& record) {
            visit(m_Store.view(record, scratch));
        });
    }
    outLastUsn = getCurrentUsn();
    outVolumeSerial = getVolumeSerialNumber();
}

bool MftParser::withSnapshotLock(const StoreSnapshotCallback& fn) const {
    if (!fn) return false;
    std::shared_lock lock(m_MapMutex);
    return fn(m_Store, getCurrentUsn(), getVolumeSerialNumber());
}

bool MftParser::importSnapshot(const SnapshotProducer& next, size_t expectedRecords,
                               uint64_t lastUsn, uint32_t volumeSerial) {
    if (m_Initialized && volumeSerial != 0) {
        const uint32_t currentSerial = (m_VolumeSerial != 0) ? m_VolumeSerial : getVolumeSerialNumber();
        if (currentSerial != 0 && currentSerial != volumeSerial) {
            spdlog::warn("Drive {}: snapshot volume serial (0x{:X}) does not match current volume (0x{:X}), discarding snapshot",
                         m_DriveLetter, volumeSerial, currentSerial);
            return false;
        }
    }
    if (!next) return false;

    ScopedScanPhaseGuard phaseGuard(m_ScanPhase, ScanPhase::LoadingSnapshot);
    m_ScanStartTickMs.store(GetTickCount64(), std::memory_order_release);
    m_ScannedRecords.store(0, std::memory_order_release);
    m_EstimatedRecords.store(static_cast<uint64_t>(expectedRecords), std::memory_order_release);
    clearPendingUsnQueue();

    {
        std::unique_lock lock(m_MapMutex);
        m_Store.clear();
        m_Store.setDriveLetter(m_DriveLetter ? m_DriveLetter : 'C');
        m_Store.reserve(expectedRecords);

        FileRecordInit scratch;
        uint64_t imported = 0;
        while (true) {
            scratch.fileName.clear();
            scratch.fileReferenceNumber = 0;
            scratch.parentFileReferenceNumber = 0;
            scratch.isDirectory = false;
            scratch.fileAttributes = 0;
            scratch.fileSize = 0;
            scratch.creationTime = 0;
            scratch.lastWriteTime = 0;
            if (!next(scratch)) break;
            const bool hasPersistedMeta = (scratch.fileSize > 0 || scratch.creationTime != 0);
            m_Store.upsert(scratch, /*metadataHydrated=*/hasPersistedMeta, /*bulkImport=*/true);
            if ((++imported & 0x1FFFu) == 0) {
                m_ScannedRecords.store(imported, std::memory_order_release);
            }
        }
        m_ScannedRecords.store(imported, std::memory_order_release);
        m_ScanPhase.store(static_cast<uint8_t>(ScanPhase::BuildingHierarchy), std::memory_order_release);
        m_Store.recomputeHierarchyMetadata();
        m_Store.releaseBuildScratch();
        m_Store.shrinkExcessCapacity();
        m_FileCount.store(m_Store.size(), std::memory_order_release);
        m_InitialScanDone.store(true, std::memory_order_release);
    }

    {
        std::lock_guard<std::mutex> usnLock(m_UsnMutex);
        m_UsnJournalData.NextUsn = static_cast<USN>(lastUsn);
    }
    setParserSnapshotJournalId(this, 0ULL);
    m_LastEnumerateFailed.store(false, std::memory_order_release);
    m_CurrentUsn.store(lastUsn, std::memory_order_release);
    m_IndexGeneration.fetch_add(1, std::memory_order_release);
    return true;
}

bool MftParser::importSnapshot(std::vector<FileRecordInit>&& records, uint64_t lastUsn, uint32_t volumeSerial) {
    size_t cursor = 0;
    const size_t total = records.size();
    return importSnapshot(
        [&](FileRecordInit& out) {
            if (cursor >= total) return false;
            out = std::move(records[cursor++]);
            return true;
        },
        total, lastUsn, volumeSerial);
}

bool MftParser::attachMappedBaseline(tools3000::service::MappedVolumeBaseline baseline,
                                     uint64_t lastUsn,
                                     uint32_t volumeSerial) {
    if (!baseline.valid()) return false;
    if (m_Initialized && volumeSerial != 0) {
        const uint32_t currentSerial = (m_VolumeSerial != 0) ? m_VolumeSerial : getVolumeSerialNumber();
        if (currentSerial != 0 && currentSerial != volumeSerial) {
            spdlog::warn("Drive {}: EASYDB03 snapshot volume serial (0x{:X}) does not match current volume (0x{:X}), discarding snapshot",
                         m_DriveLetter, volumeSerial, currentSerial);
            return false;
        }
    }

    ScopedScanPhaseGuard phaseGuard(m_ScanPhase, ScanPhase::LoadingSnapshot);
    const uint64_t savedJournalId = baseline.usnJournalId();
    const uint64_t expectedCount = baseline.recordCount;
    m_ScannedRecords.store(expectedCount, std::memory_order_release);
    m_EstimatedRecords.store(expectedCount, std::memory_order_release);
    clearPendingUsnQueue();

    {
        std::unique_lock lock(m_MapMutex);
        if (!m_Store.attachMappedBaseline(std::move(baseline))) {
            return false;
        }
        m_Store.setDriveLetter(m_DriveLetter ? m_DriveLetter : m_Store.driveLetter());
        m_FileCount.store(m_Store.size(), std::memory_order_release);
        m_InitialScanDone.store(true, std::memory_order_release);
        {
            std::lock_guard<std::mutex> cacheLock(m_SearchCacheMutex);
            m_CachedQuery.clear();
            m_CachedCandidates.clear();
            m_CachedExcludePatterns.clear();
        }
    }

    {
        std::lock_guard<std::mutex> usnLock(m_UsnMutex);
        m_UsnJournalData.NextUsn = static_cast<USN>(lastUsn);
    }
    setParserSnapshotJournalId(this, savedJournalId);
    m_LastEnumerateFailed.store(false, std::memory_order_release);
    m_CurrentUsn.store(lastUsn, std::memory_order_release);
    m_IndexGeneration.fetch_add(1, std::memory_order_release);
    return true;
}

bool MftParser::trySwapMappedBaselineAfterSave(tools3000::service::MappedVolumeBaseline baseline,
                                               uint64_t expectedGeneration,
                                               uint64_t exportedUsn,
                                               bool& outNeedsUsnCatchUp) {
    outNeedsUsnCatchUp = false;
    if (!baseline.valid()) return false;

    std::unique_lock lock(m_MapMutex);
    const uint64_t curGen = m_IndexGeneration.load(std::memory_order_acquire);
    const bool concurrentChange = (curGen != expectedGeneration);
    if (concurrentChange) {
        // 纯内存/无卷句柄测试模式（或目录遍历降级模式）下，如果保存期间外部改过内存索引，保守不覆盖防丢变更；
        // 真实 NTFS 卷持有卷句柄且有有效 exportedUsn，则照常切入只读基线，放锁后立刻补跑极轻量 USN 追赶！
        if (m_RawVolumeHandleForCancel.load(std::memory_order_acquire) == INVALID_HANDLE_VALUE ||
            m_IsFallbackDirectoryWalk || exportedUsn == 0) {
            return false;
        }
        outNeedsUsnCatchUp = true;
    }

    const uint64_t swappedJournalId = baseline.usnJournalId();
    if (!m_Store.attachMappedBaseline(std::move(baseline))) {
        outNeedsUsnCatchUp = false;
        return false;
    }
    if (swappedJournalId != 0ULL) {
        setParserSnapshotJournalId(this, swappedJournalId);
    }
    m_Store.setDriveLetter(m_DriveLetter ? m_DriveLetter : m_Store.driveLetter());
    m_FileCount.store(m_Store.size(), std::memory_order_release);
    m_IndexGeneration.fetch_add(1, std::memory_order_release);
    {
        std::lock_guard<std::mutex> cacheLock(m_SearchCacheMutex);
        m_CachedQuery.clear();
        m_CachedCandidates.clear();
        m_CachedExcludePatterns.clear();
    }
    return true;
}

bool MftParser::isMappedBaselineActive() const {
    std::shared_lock lock(m_MapMutex);
    return m_Store.isMappedBaselineActive();
}

size_t MftParser::getDeltaRecordCount() const {
    std::shared_lock lock(m_MapMutex);
    return m_Store.deltaRecordCount();
}

uint64_t MftParser::getMappedBaselineBytes() const {
    std::shared_lock lock(m_MapMutex);
    return m_Store.mappedBaselineBytes();
}

uint64_t MftParser::getPrivateIndexBytes() const {
    std::shared_lock lock(m_MapMutex);
    return m_Store.privateHeapBytes();
}

bool MftParser::catchUpUsnJournal(uint64_t fromUsn) {
    if (m_VolumeRemoved.load(std::memory_order_acquire) ||
        m_RawVolumeHandleForCancel.load(std::memory_order_acquire) == INVALID_HANDLE_VALUE ||
        m_IsFallbackDirectoryWalk) {
        return false;
    }
    m_LastCatchUpUsnSpanBytes.store(0, std::memory_order_release);
    flushPendingUsnChanges();
    ScopedScanPhaseGuard phaseGuard(m_ScanPhase, ScanPhase::Syncing);

    if (!QueryUsnJournal()) {
        return false;
    }

    constexpr DWORD kDataModifyReasons =
        USN_REASON_DATA_OVERWRITE | USN_REASON_DATA_EXTEND | USN_REASON_DATA_TRUNCATION;

    USN lowestValidUsn = 0;
    USN nextUsn = 0;
    DWORDLONG usnJournalId = 0;
    {
        std::lock_guard<std::mutex> usnLock(m_UsnMutex);
        lowestValidUsn = m_UsnJournalData.LowestValidUsn;
        nextUsn = m_UsnJournalData.NextUsn;
        usnJournalId = m_UsnJournalData.UsnJournalID;
    }

    const uint64_t savedJournalId = getParserSnapshotJournalId(this);
    const uint64_t currentJournalId = static_cast<uint64_t>(usnJournalId);
    if (tools3000::service::shouldRebuildForUsnJournalIdMismatch(savedJournalId, currentJournalId)) {
        spdlog::warn(
            "USN journal ID mismatch on drive {}: (saved=0x{:X}, current=0x{:X}), triggering full rebuild",
            m_DriveLetter, savedJournalId, currentJournalId);
        EnumerateFiles();
        m_RescannedDuringCatchUp.store(true, std::memory_order_release);
        return true;
    }

    const auto startUsn = static_cast<USN>(fromUsn);
    if (fromUsn == 0 || startUsn < lowestValidUsn || startUsn > nextUsn) {
        spdlog::warn("USN journal on drive {} is out of range (fromUsn: {}, lowest: {}, next: {}), triggering full rebuild",
                     m_DriveLetter, fromUsn, lowestValidUsn, nextUsn);
        EnumerateFiles();
        m_RescannedDuringCatchUp.store(true, std::memory_order_release);
        return true;
    }

    // 介质感知的增量 USN 回放阈值（单一事实源来自 ServiceStoragePolicy）：
    // - SSD：放宽至 256 MiB，确保跨版本覆盖升级与日常停服重开 100% 走极速增量 USN 回放；
    // - HDD（rotationalHdd=true）：放宽至 512 MiB，避免升级重启或积压 USN
    //   即误触发 80s 全盘 MFT 重扫 + 全量写快照将机械盘打满。
    const uint64_t maxIncrementalUsnSpanBytes =
        tools3000::service::ServiceStoragePolicy::maxIncrementalUsnSpanBytes(m_IsRotationalDisk);
    const uint64_t usnSpanBytes = (nextUsn > startUsn)
        ? static_cast<uint64_t>(nextUsn - startUsn)
        : 0ULL;
    if (usnSpanBytes > maxIncrementalUsnSpanBytes) {
        spdlog::info(
            "USN journal backlog on drive {}: is {} MB (> {} MB, media={}), performing full MFT rescan instead of journal replay",
            m_DriveLetter,
            usnSpanBytes / (1024ULL * 1024ULL),
            maxIncrementalUsnSpanBytes / (1024ULL * 1024ULL),
            m_IsRotationalDisk ? "hdd" : "ssd");
        EnumerateFiles();
        m_RescannedDuringCatchUp.store(true, std::memory_order_release);
        return true;
    }

    READ_USN_JOURNAL_DATA_V0 rujd = {0};
    rujd.StartUsn = fromUsn;
    rujd.ReasonMask = 0xFFFFFFFF;
    rujd.ReturnOnlyOnClose = FALSE;
    rujd.Timeout = 0;
    rujd.BytesToWaitFor = 0;
    rujd.UsnJournalID = usnJournalId;

    std::vector<BYTE> buffer(BUF_LEN);
    DWORD bytesReturned = 0;
    bool anyChanged = false;
    std::vector<std::pair<uint64_t, std::wstring>> pendingStatRefresh;
    std::unordered_set<uint64_t> queuedFrns;
    std::unordered_set<uint64_t> deletedInCatchUp;
    const bool needPathFallback =
        (m_RawVolumeHandleForCancel.load(std::memory_order_acquire) == INVALID_HANDLE_VALUE ||
         m_IsFallbackDirectoryWalk);
    uint32_t replayBatches = 0;

    // 批量回放期间合并全部目录子树重算，避免几十次目录更名触发 O(K * N * D) 级联全表扫描卡死
    {
        std::unique_lock batchLock(m_MapMutex);
        m_Store.beginBatchSubtreeUpdates();
    }
    struct ScopedBatchEnd {
        std::shared_mutex& mtx;
        tools3000::service::FileIndexStore& store;
        ~ScopedBatchEnd() {
            std::unique_lock lk(mtx);
            store.endBatchSubtreeUpdates();
        }
    } batchEndGuard{m_MapMutex, m_Store};

    DWORD lastCatchUpErr = ERROR_SUCCESS;
    while (!m_StopRequested.load(std::memory_order_acquire) &&
           !m_VolumeRemoved.load(std::memory_order_acquire)) {
        BOOL ioOk = FALSE;
        {
            std::shared_lock<std::shared_mutex> hLock(m_VolumeHandleMutex);
            if (m_hVolume == INVALID_HANDLE_VALUE || m_VolumeRemoved.load(std::memory_order_acquire)) {
                break;
            }
            ioOk = DeviceIoControl(
                m_hVolume, FSCTL_READ_USN_JOURNAL, &rujd, sizeof(rujd),
                buffer.data(), BUF_LEN, &bytesReturned, NULL);
            if (!ioOk) {
                lastCatchUpErr = GetLastError();
            }
        }
        if (!ioOk) break;
        if (bytesReturned < sizeof(USN)) break;

        USN* pNextUsn = reinterpret_cast<USN*>(buffer.data());
        const USN prevStartUsn = rujd.StartUsn;
        rujd.StartUsn = *pNextUsn;
        m_CurrentUsn.store(static_cast<uint64_t>(rujd.StartUsn), std::memory_order_release);
        {
            std::lock_guard<std::mutex> usnLock(m_UsnMutex);
            m_UsnJournalData.NextUsn = rujd.StartUsn;
        }

        if (bytesReturned == sizeof(USN) || rujd.StartUsn <= prevStartUsn) break;

        DWORD dwRetBytes = bytesReturned - sizeof(USN);
        const BYTE* pRecordBytes = buffer.data() + sizeof(USN);

        if (dwRetBytes > 0) {
            std::unique_lock lock(m_MapMutex);
            tools3000::service::ParsedUsnRecord parsed{};
            while (dwRetBytes > 0 && tools3000::service::parseUsnRecord(pRecordBytes, dwRetBytes, parsed)) {
                if (parsed.isValid) {
                    const uint64_t frn = parsed.fileReferenceNumber;
                    if (parsed.reason & USN_REASON_FILE_DELETE) {
                        anyChanged = m_Store.erase(frn) || anyChanged;
                        deletedInCatchUp.insert(frn);
                    } else if ((parsed.reason & USN_REASON_FILE_CREATE) ||
                               (parsed.reason & USN_REASON_RENAME_NEW_NAME)) {
                        deletedInCatchUp.erase(frn);
                        if (!parsed.fileName.empty()) {
                            const bool isDir = (parsed.fileAttributes & FILE_ATTRIBUTE_DIRECTORY) != 0;
                            FileRecordInit record;
                            record.fileReferenceNumber = frn;
                            record.parentFileReferenceNumber = parsed.parentFileReferenceNumber;
                            record.isDirectory = isDir;
                            record.fileAttributes = parsed.fileAttributes;
                            record.lastWriteTime = parsed.timeStamp;
                            record.fileName = std::wstring(parsed.fileName);

                            // `MED-15`: Preserve existing `fileSize` and `creationTime` across renames
                            // and queue lock-free metadata refresh for modified/renamed files.
                            const auto* existing = m_Store.find(frn);
                            if (existing != nullptr) {
                                const FileRecord oldRec = m_Store.view(*existing);
                                if (!isDir) {
                                    record.fileSize = oldRec.fileSize;
                                }
                                record.creationTime = oldRec.creationTime;
                                if (record.lastWriteTime == 0) {
                                    record.lastWriteTime = oldRec.lastWriteTime;
                                }
                            }

                            m_Store.upsert(record);
                            anyChanged = true;

                            if (!isDir &&
                                ((parsed.reason & USN_REASON_RENAME_NEW_NAME) != 0 ||
                                 (parsed.reason & USN_REASON_CLOSE) != 0 ||
                                 (parsed.reason & kDataModifyReasons) != 0 ||
                                 record.fileSize == 0) &&
                                queuedFrns.insert(frn).second) {
                                pendingStatRefresh.emplace_back(
                                    frn,
                                    needPathFallback ? buildFullPath(frn) : std::wstring{});
                            }
                        }
                    } else if ((parsed.reason & USN_REASON_BASIC_INFO_CHANGE) ||
                               ((parsed.reason & USN_REASON_CLOSE) && (parsed.reason & kDataModifyReasons)) ||
                               (parsed.reason & kDataModifyReasons)) {
                        const auto* existing = m_Store.find(frn);
                        if (existing != nullptr) {
                            const FileRecord oldRec = m_Store.view(*existing);
                            FileRecordInit record;
                            record.fileReferenceNumber = frn;
                            record.parentFileReferenceNumber = oldRec.parentFileReferenceNumber;
                            record.isDirectory = oldRec.isDirectory;
                            record.fileAttributes = parsed.fileAttributes ? parsed.fileAttributes : oldRec.fileAttributes;
                            record.fileSize = oldRec.fileSize;
                            record.creationTime = oldRec.creationTime;
                            record.lastWriteTime = parsed.timeStamp ? parsed.timeStamp : oldRec.lastWriteTime;
                            record.fileName = std::wstring(oldRec.fileName);

                            m_Store.upsert(record);
                            anyChanged = true;

                            if (!oldRec.isDirectory &&
                                ((parsed.reason & USN_REASON_CLOSE) != 0 ||
                                 (parsed.reason & kDataModifyReasons) != 0) &&
                                queuedFrns.insert(frn).second) {
                                pendingStatRefresh.emplace_back(
                                    frn,
                                    needPathFallback ? buildFullPath(frn) : std::wstring{});
                            }
                        }
                    }
                }

                if (parsed.recordLength == 0 || parsed.recordLength > dwRetBytes) {
                    break;
                }
                dwRetBytes -= parsed.recordLength;
                pRecordBytes += parsed.recordLength;
            }
            m_FileCount.store(m_Store.size(), std::memory_order_release);
        }
        if (m_IsRotationalDisk) {
            ++replayBatches;
            if ((replayBatches % tools3000::service::ServiceStoragePolicy::kHddUsnReplayYieldEveryBatches) == 0u) {
                Sleep(tools3000::service::ServiceStoragePolicy::kHddUsnReplayYieldSleepMs);
            }
        }
    }

    if (m_StopRequested.load(std::memory_order_acquire) ||
        m_VolumeRemoved.load(std::memory_order_acquire)) {
        return false;
    }
    if (lastCatchUpErr == ERROR_JOURNAL_ENTRY_DELETED || lastCatchUpErr == ERROR_JOURNAL_NOT_ACTIVE) {
        spdlog::warn("USN journal entries deleted on drive {}:, re-enumerating files", m_DriveLetter);
        EnumerateFiles();
        m_RescannedDuringCatchUp.store(true, std::memory_order_release);
        return true;
    }

    // Refresh disk metadata OUTSIDE `m_MapMutex` (`MED-15`).
    // Bound synchronous per-file `OpenFileById` refreshes during startup USN catchup
    // so tens of thousands of build/unpack changes accumulated while the service was stopped never stall
    // `loadSnapshot` for minutes; excess entries are marked dirty (`!FlagMetadataHydrated`) so `size:`/`dm:`
    // queries stat on demand and `BackgroundHydrateLoop` batch-hydrates directories asynchronously.
    if (!pendingStatRefresh.empty()) {
        const size_t maxSyncCatchUpStatRefresh =
            tools3000::service::ServiceStoragePolicy::maxSyncCatchUpStatRefresh(m_IsRotationalDisk);
        struct RefreshedMeta {
            uint64_t frn = 0;
            uint64_t fileSize = 0;
            uint64_t creationTime = 0;
            uint64_t lastWriteTime = 0;
        };
        const size_t totalPending = pendingStatRefresh.size();
        const size_t syncStartIdx = (totalPending > maxSyncCatchUpStatRefresh)
            ? (totalPending - maxSyncCatchUpStatRefresh)
            : 0;
        std::vector<RefreshedMeta> refreshed;
        refreshed.reserve(totalPending - syncStartIdx);
        for (size_t idx = syncStartIdx; idx < totalPending; ++idx) {
            const auto& [frn, fallbackPath] = pendingStatRefresh[idx];
            if (deletedInCatchUp.find(frn) != deletedInCatchUp.end()) continue;
            uint64_t fSize = 0;
            uint64_t cTime = 0;
            uint64_t mTime = 0;
            if (queryFrnDiskMetadata(frn, fallbackPath, fSize, cTime, mTime)) {
                refreshed.push_back(RefreshedMeta{frn, fSize, cTime, mTime});
            }
        }
        if (!refreshed.empty() || syncStartIdx > 0) {
            std::unique_lock statLock(m_MapMutex);
            for (size_t idx = 0; idx < syncStartIdx; ++idx) {
                const uint64_t deferredFrn = pendingStatRefresh[idx].first;
                if (deletedInCatchUp.find(deferredFrn) == deletedInCatchUp.end()) {
                    m_Store.markMetadataDirty(deferredFrn);
                }
            }
            for (const auto& item : refreshed) {
                m_Store.updateMetadata(item.frn, item.fileSize, item.creationTime, item.lastWriteTime);
            }
            anyChanged = true;
        }
    }

    if (anyChanged) {
        std::unique_lock lock(m_MapMutex);
        m_Store.compactIfSparse();
        m_IndexGeneration.fetch_add(1, std::memory_order_release);
        m_MeaningfulUsnMutationCount.fetch_add(
            (std::max<size_t>)(1u, deletedInCatchUp.size() + pendingStatRefresh.size()),
            std::memory_order_release);
        std::lock_guard<std::mutex> cacheLock(m_SearchCacheMutex);
        m_CachedQuery.clear();
        m_CachedCandidates.clear();
        m_CachedExcludePatterns.clear();
    }

    setParserSnapshotJournalId(this, currentJournalId);
    m_LastCatchUpUsnSpanBytes.store(usnSpanBytes, std::memory_order_release);
    return true;
}

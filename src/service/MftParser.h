#pragma once
#include "FileIndexStore.h"
#include "SearchExpression.h"
#include "../common/VolumeMountPolicy.h"
#include "content/IContentExtractor.h"
#include "db/RunHistoryManager.h"
#include <windows.h>
#include <winioctl.h>
#include <array>
#include <string>
#include <vector>
#include <unordered_map>
#include <unordered_set>
#include <functional>
#include <memory>
#include <mutex>
#include <shared_mutex>
#include <thread>
#include <atomic>
#include <utility>

enum class ViewportSortField : uint8_t {
    Relevance = 0,
    Name = 1,
    Path = 2,
    Size = 3,
    Modified = 4,
    Created = 5,
    Accessed = 6,
    Ext = 7,
    Type = 8,
    Attributes = 9,
    RunCount = 10,
};

/// 16 字节紧凑虚拟视口命中项（零路径拼接、零字符串拷贝，支持 500 万行全盘扫描）
struct ViewportSlotHit {
    uint32_t slotIdx = 0;
    uint16_t volumeIdx = 0;
    uint8_t  pathTier = tools3000::service::kPathTierPrimaryUser;
    uint8_t  flags = 0;          // bit0: isDirectory, bit1: exactStemMatch
    int16_t  matchRank = 7;
    int16_t  folderPriority = 200;
    uint32_t lastWriteSec = 0;
};

/// 文件夹与普通文件在相关度主序中的相对优先策略（0 额外内存位编码，支持 2,000 万行原生并行排序）
enum class FolderFileOrder : uint8_t {
    Mixed = 0,
    FoldersFirst = 1,
    FilesFirst = 2,
};

/// 16 字节全局排序键（单条 uint64 比较解决 99.5% 排序，支持多线程分块排序 + 毫秒取消）
struct ViewportSortKeyEntry {
    uint64_t primaryKey = 0;
    uint32_t slotIdx = 0;
    uint16_t volumeIdx = 0;
    uint16_t secondaryKey = 0;
};

struct SearchResult {
    std::wstring fileName;
    std::wstring fullPath;
    bool isDirectory = false;
    uint64_t fileSize = 0;
    uint64_t creationTime = 0;
    uint64_t lastWriteTime = 0;
    int matchRank = 7;
    int folderPriority = 200;
    uint8_t pathTier = tools3000::service::kPathTierUncomputed;
    uint64_t lastAccessTime = 0;
    uint32_t fileAttributes = 0;
};

struct SearchExcludeOptions {
    std::vector<std::wstring> patterns;
    bool excludeHidden = false;
    bool excludeSystem = false;
    bool excludeFolders = false;
    bool excludeFiles = false;
    bool excludeShortcuts = false;
};

struct ContentCandidate {
    std::wstring fileName;
    std::wstring fullPath;
    uint64_t fileSize = 0;
    uint64_t creationTime = 0;
    uint64_t lastWriteTime = 0;
    double priorityScore = 0.0;
    bool isHeavyFormat = false;
    bool isRotationalDisk = false;
    char driveLetter = 0;
    uint32_t physicalDiskNumber = 0;
    bool hasPhysicalDiskNumber = false;
};

struct ContentCandidateOptions {
    SearchExcludeOptions excludeOpts;
    const tools3000::service::content::ContentFormatFilter* formatFilter = nullptr;
    std::vector<std::pair<std::wstring, double>> dialogPriorities;
    std::wstring userProfileDirLower;
    std::wstring desktopDirLower;
    std::wstring documentsDirLower;
    std::wstring downloadsDirLower;
    size_t maxCandidates = 300000;
};

namespace tools3000::service {

struct ParsedUsnRecord {
    uint64_t fileReferenceNumber = 0;
    uint64_t parentFileReferenceNumber = 0;
    DWORD reason = 0;
    DWORD fileAttributes = 0;
    uint64_t timeStamp = 0;
    std::wstring_view fileName;
    DWORD recordLength = 0;
    WORD majorVersion = 0;
    bool isValid = false;
};

/// 紧凑冷态待合并 USN 增量事件（仅保存真正改变索引的创建/删除/重命名/修改字段，几十 KB 即可缓存数千条变更）
struct PendingUsnEvent {
    uint64_t fileReferenceNumber = 0;
    uint64_t parentFileReferenceNumber = 0;
    DWORD reason = 0;
    DWORD fileAttributes = 0;
    uint64_t timeStamp = 0;
    std::wstring fileName;
};

bool parseUsnRecord(const BYTE* pBytes, DWORD remainingBytes, ParsedUsnRecord& out) noexcept;

}  // namespace tools3000::service

class MftParser {
public:
    MftParser();
    ~MftParser();

    bool Initialize(char driveLetter);
    bool Initialize(const tools3000::common::volume_mount::VolumeDescriptor& desc);

    /// 外部文件夹 / 映射网络盘 / UNC 网络路径卷描述符（由用户会话 UserFolderIndexWorker 采集同步，0 Session 0 网络阻塞）
    struct ExternalFolderDescriptor {
        std::string folderId;
        std::wstring rootPath;
        std::wstring displayLabel;
        std::wstring remoteUnc;
        bool isNetworkDrive = false;
        bool online = true;
        uint64_t lastSyncEpochSec = 0;
    };

    /// 初始化为外部文件夹 / 网络盘 / UNC 索引卷（零设备句柄、零网络探测）
    bool InitializeExternalFolder(const ExternalFolderDescriptor& desc);
    /// 原子整表替换外部文件夹索引记录（全量标记 metadataHydrated=true，搜索热路径零网络 I/O）
    bool replaceExternalRecords(std::vector<FileRecordInit>&& records,
                                bool online,
                                uint64_t lastSyncEpochSec);
    /// 批量应用外部文件夹实时增量变更（删除 + 新增/重命名/修改）
    size_t applyExternalDelta(const std::vector<uint64_t>& deletedIds,
                              const std::vector<FileRecordInit>& upserts,
                              bool online,
                              uint64_t lastSyncEpochSec);
    /// 更新外部文件夹在线/离线缓存状态（绝不清空已有缓存索引）
    void setExternalOnlineState(bool online,
                                uint64_t lastSyncEpochSec = 0,
                                const std::string& phase = {},
                                uint64_t scannedCount = 0,
                                const std::string& lastError = {});

    void EnumerateFiles();
    void requestStop() noexcept {
        m_StopRequested.store(true, std::memory_order_release);
        m_StopHydration.store(true, std::memory_order_release);
    }
    void resetStopRequest() noexcept {
        m_StopRequested.store(false, std::memory_order_release);
        m_StopHydration.store(false, std::memory_order_release);
    }

    // USN Journal Monitoring & Safe Eject Handle Control (Issue #260)
    void StartListening();
    void StopListening();
    /// 在 <50ms 内中断本卷 I/O 与监听并彻底关闭持久卷句柄，放行 Windows 安全弹出（绝不 join 线程，可在 SCM 回调中调用）
    bool releaseVolumeHandleForRemoval() noexcept;
    /// 安全弹出被其他进程取消 (DBT_DEVICEQUERYREMOVEFAILED) 后，异步重开卷句柄并恢复 USN 监听
    bool reopenVolumeHandleAndResume();
    HANDLE getVolumeHandle() const noexcept;
    bool isVolumeRemoved() const noexcept {
        return m_VolumeRemoved.load(std::memory_order_acquire);
    }
    /// 卷级独立就绪判定：仅当本卷已完成初始扫描/快照载入且未被移除时，方允许查询安全读取
    bool isReadyForQuery() const noexcept {
        return m_InitialScanDone.load(std::memory_order_acquire) &&
               !m_VolumeRemoved.load(std::memory_order_acquire);
    }
    uint64_t getScanStartTickMs() const noexcept {
        return m_ScanStartTickMs.load(std::memory_order_acquire);
    }

    // 冷态 USN 增量延迟合并缓冲（避免服务闲置修剪后，后台高频写盘瞬间将 180MB 主索引页全部 Fault 回工作集）
    static constexpr size_t kDefaultPendingUsnFlushLimit = 4096u;
    static constexpr uint64_t kDefaultPendingUsnMaxAgeMs = 15ULL * 60ULL * 1000ULL;

    void setColdUsnBatchingEnabled(bool enabled) noexcept {
        m_ColdUsnBatching.store(enabled, std::memory_order_release);
    }
    bool isColdUsnBatchingEnabled() const noexcept {
        return m_ColdUsnBatching.load(std::memory_order_acquire);
    }
    void setPendingUsnFlushPolicy(size_t maxEntries, uint64_t maxAgeMs) noexcept {
        m_PendingUsnFlushLimit.store(maxEntries > 0 ? maxEntries : 1u, std::memory_order_release);
        m_PendingUsnMaxAgeMs.store(maxAgeMs, std::memory_order_release);
    }
    size_t pendingUsnChangeCount() const noexcept {
        return m_PendingUsnCount.load(std::memory_order_acquire);
    }
    uint64_t totalPendingUsnFlushes() const noexcept {
        return m_PendingUsnFlushCount.load(std::memory_order_acquire);
    }
    /// 毫秒级批量合并待处理 USN 队列至主索引（热路径 0 锁原子预检；保证严格事件因果顺序与锁层次无死锁）
    size_t flushPendingUsnChanges();
    /// 安全兜底：若待合并队列最老条目已达到 maxAgeMs，自动触发批量合并
    bool flushPendingUsnChangesIfExpired(uint64_t nowTickMs = 0);
    /// 统一 USN 事件批处理入口：冷态入队攒批（达上限或超龄自动合并），热态即时合并
    void processUsnEventBatch(std::vector<tools3000::service::PendingUsnEvent>&& events, uint64_t nowTickMs = 0);

    // Quick search
    using CancellationCheck = std::function<bool()>;
    std::vector<SearchResult> Search(const std::wstring& query, int limit = 100,
                                     const SearchExcludeOptions& excludeOpts = {},
                                     const CancellationCheck& isCancelled = {},
                                     const SearchParseOptions& parseOpts = {});
    /// 复用调用方已预解析的 `SearchExpression` 执行单卷查询，避免多卷遍历触发 (V+1) 倍重复解析与路径探测
    std::vector<SearchResult> Search(const std::wstring& query,
                                     const SearchExpression& preParsedExpr,
                                     int limit = 100,
                                     const SearchExcludeOptions& excludeOpts = {},
                                     const CancellationCheck& isCancelled = {},
                                     const SearchParseOptions& parseOpts = {});

    // 全规模自适应零拷贝分块直通索引（每 4096 槽位仅 8B，0 排序 0 缓冲，支持任意文件规模无上限）
    static constexpr size_t kDirectChunkSlots = 4096;
    struct DirectVolumeChunkTable {
        uint64_t totalLive = 0;
        std::vector<uint64_t> chunkPrefixSums;  // chunkPrefixSums[c] = 前 c+1 个块累计有效条数
    };

    // 并行构建本卷分块有效计数表（2000 万文件 ~55ms / 20KB，350 万文件 ~10ms / 3.5KB）
    bool BuildDirectChunkTable(const SearchExcludeOptions& excludeOpts,
                               const CancellationCheck& isCancelled,
                               DirectVolumeChunkTable& outTable);

    // 根据本卷内逻辑序号 [localOffset, localOffset + count) 经由分块前缀和 O(log(N/4096)) 精准提取槽位
    void ResolveDirectChunkRange(const DirectVolumeChunkTable& table,
                                 size_t localOffset,
                                 size_t count,
                                 const SearchExcludeOptions& excludeOpts,
                                 std::vector<uint32_t>& outSlots) const;

    // 500 万~2000 万+ 行零拷贝虚拟视口扫描：支持空查询全量枚举与任意表达式，不截断、不拼接路径
    void CollectViewportSlots(uint16_t volumeIdx,
                              const std::wstring& query,
                              const SearchExcludeOptions& excludeOpts,
                              const CancellationCheck& isCancelled,
                              const SearchParseOptions& parseOpts,
                              std::vector<ViewportSlotHit>& outHits,
                              const SearchExpression* preParsedExpr = nullptr);

    // 当前卷逻辑槽位总数（供 4 字节全局槽位紧凑编码使用）
    size_t getSlotCount() const {
        std::shared_lock<std::shared_mutex> lock(m_MapMutex);
        return m_Store.slotCount();
    }

    // 单次共享锁批量提取本卷排序键（供全盘跨卷 500 万行全局排序使用）
    void ExtractViewportSortKeys(const std::vector<ViewportSlotHit>& hits,
                                 size_t beginIdx,
                                 size_t endIdx,
                                 ViewportSortField sortField,
                                 bool emptyQuery,
                                 const tools3000::service::db::RunHistorySnapshot* runHistorySnap,
                                 const std::unordered_set<std::wstring>* runHistoryBasenamesLower,
                                 std::vector<ViewportSortKeyEntry>& outKeys,
                                 const CancellationCheck& isCancelled = {},
                                 FolderFileOrder folderFileOrder = FolderFileOrder::Mixed) const;

    // 在持有卷读锁的回调内安全访问底层索引（供跨卷排序名称平局决胜，避免逐次加解锁）
    template <typename Fn>
    void withReadLock(Fn&& fn) const {
        std::shared_lock<std::shared_mutex> lock(m_MapMutex);
        fn(m_Store);
    }

    // 仅允许在已持有 `withReadLock` 共享读锁的回调内部调用：零锁拼接完整路径（供跨卷重复组路径 tie-break 使用）
    std::wstring buildFullPathLocked(uint64_t fileReferenceNumber) const {
        return buildFullPath(static_cast<DWORDLONG>(fileReferenceNumber));
    }

    // 仅对少量未水合 SSD 候选在严格时间预算内轻量按需水合 fileSize（用于 `sizedupe:` 窄范围查询，绝不阻塞大盘）；
    // 若水合触发只读基线 `promoteBaselineToDelta` 迁槽，同步将最新逻辑 slotIdx 就地回写给调用方。
    void hydrateSmallUnhydratedSizesBounded(
        std::vector<uint32_t>& inOutCandidateSlots,
        uint32_t maxBudgetMs,
        const CancellationCheck& isCancelled);

    // 仅物化单页（<= 256 行）完整路径与元数据，毫秒级响应虚拟视口翻页
    std::vector<SearchResult> MaterializeViewportSlice(
        const std::vector<uint32_t>& slotIndices,
        bool hydrateMissingMetadata = true);

    // Zero-disk-I/O in-memory candidate collection dedicated to full-text content search
    std::vector<ContentCandidate> CollectContentCandidates(
        const SearchExpression& fileFilterExpr,
        const ContentCandidateOptions& options = {},
        const CancellationCheck& isCancelled = {}
    ) const;

    // 快照导出与载入接口
    //
    // 导出为流式访问：全盘索引有数百万条记录，物化成第二份 vector 会让保存快照
    // 的瞬间内存翻倍，因此改由调用方逐条消费。
    using SnapshotVisitor = std::function<void(const FileRecord&)>;
    void exportSnapshot(const SnapshotVisitor& visit, uint64_t& outLastUsn, uint32_t& outVolumeSerial) const;

    // 多趟流式快照访问：在单次 m_MapMutex 共享锁内执行回调，使 DatabaseManager::saveSnapshot
    // 以固定 4 MiB 缓冲直接分块落盘，彻底消除 300 万文件下 150-250 MB 临时堆峰值。
    using StoreSnapshotCallback = std::function<bool(
        const tools3000::service::FileIndexStore& store,
        uint64_t lastUsn,
        uint32_t volumeSerial)>;
    bool withSnapshotLock(const StoreSnapshotCallback& fn) const;

    // 导入同理走拉取式回调：填充 out 并返回 true 表示还有下一条。调用方可以复用
    // 同一个 out，于是整个恢复过程只存在一份记录的临时字符串。
    using SnapshotProducer = std::function<bool(FileRecordInit& out)>;
    bool importSnapshot(const SnapshotProducer& next, size_t expectedRecords,
                        uint64_t lastUsn, uint32_t volumeSerial);
    bool importSnapshot(std::vector<FileRecordInit>&& records, uint64_t lastUsn, uint32_t volumeSerial);

    /// 零拷贝加载 EASYDB03 只读基线（毫秒级挂载，跳过反序列化与层级重建）
    bool attachMappedBaseline(tools3000::service::MappedVolumeBaseline baseline,
                              uint64_t lastUsn,
                              uint32_t volumeSerial);

    /// 重放 EASYDL01 轻量增量侧车记录至只读基线之上的 Delta 层，并推进该卷 USN 游标
    bool applyDeltaSidecar(const std::vector<uint64_t>& deletedFrns,
                           const std::vector<FileRecordInit>& upserts,
                           const std::vector<bool>& hydratedFlags,
                           uint64_t newLastUsn,
                           uint32_t expectedVolumeSerial,
                           uint64_t expectedJournalId);

    /// NTFS USN Journal 实时边界快照（供看门狗冷路径评估距环回安全边距，绝不在热路径调用）
    struct UsnJournalBounds {
        uint64_t journalId = 0;
        uint64_t lowestValidUsn = 0;
        uint64_t nextUsn = 0;
        uint64_t maxSizeBytes = 0;
        bool valid = false;
    };
    UsnJournalBounds queryUsnJournalBounds() const;

    /// 单调递增的去重有效索引变更计数（用于区分真实文件变动与纯日志/游标噪音）
    uint64_t getMeaningfulMutationCount() const noexcept {
        return m_MeaningfulUsnMutationCount.load(std::memory_order_acquire);
    }

    /// 保存 EASYDB03 后无中断热切入新只读基线并释放旧堆内存：
    /// 若保存窗口期间发生并发 USN 变更且持有卷句柄，自动通知调用方补跑一次轻量 USN 追赶，保证零丢事件。
    bool trySwapMappedBaselineAfterSave(tools3000::service::MappedVolumeBaseline baseline,
                                        uint64_t expectedGeneration,
                                        uint64_t exportedUsn,
                                        bool& outNeedsUsnCatchUp);

    bool isMappedBaselineActive() const;
    size_t getDeltaRecordCount() const;
    uint64_t getMappedBaselineBytes() const;
    uint64_t getPrivateIndexBytes() const;

    bool catchUpUsnJournal(uint64_t fromUsn);
    bool consumeRescannedDuringCatchUp() noexcept {
        return m_RescannedDuringCatchUp.exchange(false, std::memory_order_acq_rel);
    }
    uint64_t consumeLastCatchUpUsnSpanBytes() noexcept {
        return m_LastCatchUpUsnSpanBytes.exchange(0, std::memory_order_acq_rel);
    }
    bool isInitialScanDone() const noexcept {
        return m_InitialScanDone.load(std::memory_order_acquire);
    }
    bool lastEnumerateFailed() const noexcept {
        return m_LastEnumerateFailed.load(std::memory_order_acquire);
    }

    enum class ScanPhase : uint8_t {
        Idle = 0,
        Scanning = 1,
        BuildingHierarchy = 2,
        Syncing = 3,
        LoadingSnapshot = 4,
    };

    ScanPhase getScanPhase() const noexcept {
        return static_cast<ScanPhase>(m_ScanPhase.load(std::memory_order_acquire));
    }
    uint64_t getScannedRecords() const noexcept {
        return m_ScannedRecords.load(std::memory_order_acquire);
    }
    uint64_t getEstimatedRecords() const noexcept {
        return m_EstimatedRecords.load(std::memory_order_acquire);
    }
    const std::wstring& getVolumeLabel() const noexcept {
        return m_VolumeLabel;
    }

    char getDriveLetter() const { return m_DriveLetter; }
    char getHostDriveLetter() const noexcept { return m_HostDriveLetter != 0 ? m_HostDriveLetter : m_DriveLetter; }
    bool isMountPointVolume() const noexcept { return !m_IsExternalFolderVolume && m_DriveLetter == 0 && !m_RootPath.empty(); }
    bool isExternalFolderVolume() const noexcept { return m_IsExternalFolderVolume; }
    bool isNetworkVolume() const noexcept { return m_IsNetworkVolume; }
    const std::string& getExternalFolderId() const noexcept { return m_ExternalFolderId; }
    const std::wstring& getRemoteUnc() const noexcept { return m_RemoteUnc; }
    bool isExternalOnline() const noexcept { return m_ExternalOnline.load(std::memory_order_acquire); }
    uint64_t getLastExternalSyncEpochSec() const noexcept { return m_LastExternalSyncEpochSec.load(std::memory_order_acquire); }
    std::string getExternalPhase() const {
        std::lock_guard<std::mutex> lk(m_ExternalStateMutex);
        return m_ExternalPhase;
    }
    std::string getExternalLastError() const {
        std::lock_guard<std::mutex> lk(m_ExternalStateMutex);
        return m_ExternalLastError;
    }
    const std::wstring& getRootPath() const noexcept { return m_RootPath; }
    const std::wstring& getVolumeGuid() const noexcept { return m_VolumeGuid; }
    const std::string& getVolumeKey() const noexcept { return m_VolumeKey; }
    bool hasVolumeGuidBytes() const noexcept { return m_HasVolumeGuidBytes; }
    const std::array<uint8_t, 16>& getVolumeGuidBytes() const noexcept { return m_VolumeGuidBytes; }
    std::wstring getRootPrefixNoTrailingSlash() const {
        if (!m_RootPath.empty()) {
            std::wstring p = m_RootPath;
            while (p.size() > 2 && p.back() == L'\\') p.pop_back();
            return p;
        }
        return {static_cast<wchar_t>(getHostDriveLetter()), L':'};
    }
    uint64_t computeRootClauseMask(const SearchExpression& expr) const {
        const auto segs = tools3000::common::volume_mount::splitMountRootSegments(m_RootPath);
        if (segs.empty()) {
            const wchar_t driveW = static_cast<wchar_t>(getHostDriveLetter());
            return (driveW != 0) ? expr.computeDirectorySegmentMask(std::wstring_view(&driveW, 1)) : 0ULL;
        }
        uint64_t mask = 0ULL;
        for (const auto& seg : segs) mask |= expr.computeDirectorySegmentMask(seg);
        return mask;
    }
    UINT getDriveType() const { return m_DriveType; }
    bool isRotationalDisk() const noexcept { return m_IsRotationalDisk; }
    bool isFallbackDirectoryWalk() const noexcept { return m_IsFallbackDirectoryWalk; }
    /// 探测任意盘符所在物理介质是否为机械旋转硬盘（HDD）；供服务层系统盘 / 快照盘介质感知分治复用
    static bool isDriveRotationalDisk(char driveLetter) noexcept;
    uint32_t getPhysicalDiskNumber() const noexcept { return m_PhysicalDiskNumber; }
    bool hasPhysicalDiskNumber() const noexcept { return m_HasPhysicalDiskNumber; }
    uint64_t getCurrentUsn() const;
    uint32_t getVolumeSerialNumber() const;
    size_t getFileCount() const;
    uint64_t getIndexGeneration() const noexcept {
        return m_IndexGeneration.load(std::memory_order_acquire);
    }
    uint64_t getApproximateIndexBytes() const;
    void releaseQueryCaches();
    void shrinkIndexCapacity();
    size_t getLastSearchPathBuildCount() const noexcept {
        return m_LastSearchPathBuildCount.load(std::memory_order_relaxed);
    }
    void setRealTimeValidation(bool enable) noexcept { m_ValidateExistence.store(enable, std::memory_order_release); }
    bool isRealTimeValidationEnabled() const noexcept {
        return m_ValidateExistence.load(std::memory_order_acquire) ||
               (m_IsListening.load(std::memory_order_acquire) &&
                m_RawVolumeHandleForCancel.load(std::memory_order_acquire) != INVALID_HANDLE_VALUE);
    }

private:
    char m_DriveLetter = 0;
    char m_HostDriveLetter = 0;
    std::wstring m_RootPath;
    std::wstring m_DevicePath;
    std::wstring m_VolumeGuid;
    std::string m_VolumeKey;
    std::array<uint8_t, 16> m_VolumeGuidBytes{};
    bool m_HasVolumeGuidBytes = false;
    UINT m_DriveType = DRIVE_UNKNOWN;
    mutable std::shared_mutex m_VolumeHandleMutex;
    HANDLE m_hVolume = INVALID_HANDLE_VALUE;
    std::atomic<HANDLE> m_RawVolumeHandleForCancel{INVALID_HANDLE_VALUE};
    std::atomic<HANDLE> m_ActiveDirHandleForCancel{INVALID_HANDLE_VALUE};
    std::atomic<bool> m_VolumeRemoved{false};
    std::atomic<uint64_t> m_ScanStartTickMs{0};
    mutable std::mutex m_UsnMutex;
    USN_JOURNAL_DATA_V0 m_UsnJournalData{};
    std::atomic<uint64_t> m_CurrentUsn{0};
    std::atomic<bool> m_ValidateExistence{false};
    std::atomic<bool> m_InitialScanDone{false};
    std::atomic<bool> m_LastEnumerateFailed{false};

    // Listener & Low-priority Background Hydration Threads
    mutable std::mutex m_ThreadLifecycleMutex;
    std::atomic<bool> m_IsListening{false};
    std::atomic<bool> m_StopRequested{false};
    std::atomic<bool> m_StopHydration{false};
    std::unique_ptr<std::thread> m_ListenerThread;
    std::unique_ptr<std::thread> m_HydrationThread;
    void UsnListenerLoop();
    void BackgroundHydrateLoop();

    // Memory structures
    mutable std::shared_mutex m_MapMutex;
    mutable std::atomic<size_t> m_LastSearchPathBuildCount{0};
    tools3000::service::FileIndexStore m_Store;
    std::atomic<size_t> m_FileCount{0};
    std::atomic<uint64_t> m_IndexGeneration{0};
    std::mutex m_SearchCacheMutex;
    std::wstring m_CachedQuery;
    std::vector<DWORDLONG> m_CachedCandidates;
    uint64_t m_CachedGeneration = 0;
    bool m_CachedExcludeHidden = false;
    bool m_CachedExcludeSystem = false;
    bool m_CachedExcludeFolders = false;
    bool m_CachedExcludeFiles = false;
    bool m_CachedExcludeShortcuts = false;
    std::vector<std::wstring> m_CachedExcludePatterns;
    SearchParseOptions m_CachedParseOptions{};

    bool reopenVolumeHandleForScan();
    bool QueryUsnJournal();
    void EnumerateFilesViaDirectoryWalk(char driveLetter);
    void clearPendingUsnQueue();
    size_t applyUsnEventBatchLocked(const std::vector<tools3000::service::PendingUsnEvent>& events);
    std::wstring buildFullPath(DWORDLONG fileReferenceNumber) const;
    bool isExternalFolderExplicitlyTargeted(const std::wstring& normQuery) const;
    static int hydrateSearchResultProperties(SearchResult& result);

    // 冷态 USN 攒批队列（锁顺序铁律：m_UsnApplyMutex -> m_PendingUsnMutex(短持 swap 即放) -> m_MapMutex -> m_SearchCacheMutex）
    std::atomic<bool> m_ColdUsnBatching{false};
    std::atomic<size_t> m_PendingUsnFlushLimit{kDefaultPendingUsnFlushLimit};
    std::atomic<uint64_t> m_PendingUsnMaxAgeMs{kDefaultPendingUsnMaxAgeMs};
    std::atomic<size_t> m_PendingUsnCount{0};
    std::atomic<uint64_t> m_PendingUsnFlushCount{0};
    mutable std::mutex m_UsnApplyMutex;
    mutable std::mutex m_PendingUsnMutex;
    std::vector<tools3000::service::PendingUsnEvent> m_PendingUsnQueue;
    uint64_t m_PendingUsnFirstQueuedTick{0};
    bool queryFrnDiskMetadata(
        uint64_t frn,
        const std::wstring& fallbackPath,
        uint64_t& outFileSize,
        uint64_t& outCreationTime,
        uint64_t& outLastWriteTime
    ) const noexcept;

    bool m_IsFallbackDirectoryWalk{false};
    bool m_IsExternalFolderVolume{false};
    bool m_IsNetworkVolume{false};
    std::string m_ExternalFolderId;
    std::wstring m_RemoteUnc;
    std::atomic<bool> m_ExternalOnline{true};
    std::atomic<uint64_t> m_LastExternalSyncEpochSec{0};
    mutable std::mutex m_ExternalStateMutex;
    std::string m_ExternalPhase;
    std::string m_ExternalLastError;
    bool m_Initialized{false};
    bool m_IsRotationalDisk{false};
    bool m_HasPhysicalDiskNumber{false};
    uint32_t m_PhysicalDiskNumber{0};
    std::atomic<bool> m_RescannedDuringCatchUp{false};
    std::atomic<uint64_t> m_LastCatchUpUsnSpanBytes{0};
    uint32_t m_VolumeSerial{0};
    std::wstring m_VolumeLabel;
    std::atomic<uint8_t> m_ScanPhase{static_cast<uint8_t>(ScanPhase::Idle)};
    std::atomic<uint64_t> m_ScannedRecords{0};
    std::atomic<uint64_t> m_EstimatedRecords{0};
    std::atomic<uint64_t> m_MeaningfulUsnMutationCount{0};
};

#include "DuplicateFileEngine.h"

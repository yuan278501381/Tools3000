#pragma once
// ─────────────────────────────────────────────────────────────────────────────
// MappedSnapshot.h — EASYDB03 零拷贝只读内存映射快照基线 (x64 & ARM64 8字节对齐)
//
// 核心设计目标:
//   1. 磁盘二进制布局与运行时 StoredFileRecord / 开放寻址 FRN 哈希表 / 双轨字符串池
//      100% 同构，启动阶段毫秒级只读 MapViewOfFile 挂载，跳过百万级反序列化与层级重建；
//   2. 只读文件映射页由 Windows 内核页缓存统一托管，不计入进程 Private Commit，
//      系统回收页帧时直接丢弃，对机械盘 pagefile.sys 写入量恒为 0 字节；
//   3. 文件以 FILE_SHARE_READ | FILE_SHARE_DELETE（不含 FILE_SHARE_WRITE）打开，
//      既彻底阻断外部进程写坏映射页触发 STATUS_IN_PAGE_ERROR，又允许服务进程内
//      通过 MoveFileExW 无缝 A/B 原子热替换 Tools3000.db。
// ─────────────────────────────────────────────────────────────────────────────

#ifndef WIN32_LEAN_AND_MEAN
#define WIN32_LEAN_AND_MEAN
#endif
#include <windows.h>

#include <array>
#include <cstddef>
#include <cstdint>
#include <cstring>
#include <memory>
#include <string>
#include <vector>

class MftParser;

namespace tools3000::service {

struct StoredFileRecord;

namespace snapshot_v3 {

inline constexpr uint64_t kDbMagicV3 = 0x3330424459534145ULL;  // 'EASYDB03'
inline constexpr uint32_t kDbVersionV3 = 3u;
inline constexpr uint64_t kSectionAlignment = 8ULL;
inline constexpr uint32_t kMaxVolumesV3 = 64u;
inline constexpr uint32_t kStoredFileRecordBytesV3 = 40u;
inline constexpr uint64_t kVolumeFlagHasGuid = 1ULL << 0;

inline constexpr uint64_t alignUp8(uint64_t value) noexcept {
    return (value + (kSectionAlignment - 1ULL)) & ~(kSectionAlignment - 1ULL);
}

// 前 32 字节与传统 DbHeader 100% 字节同构，确保 getStats() 与工具链向下兼容读取。
struct alignas(8) DbHeaderV3 {
    uint64_t magic = kDbMagicV3;
    uint32_t version = kDbVersionV3;
    uint32_t volumeCount = 0;
    uint64_t timestamp = 0;
    uint64_t totalRecords = 0;
    uint64_t fileSizeBytes = 0;
    uint32_t headerSize = 64u;
    uint32_t volumeEntrySize = 128u;
    uint32_t flags = 0;
    uint32_t recordStructSize = kStoredFileRecordBytesV3;
    uint64_t reserved = 0;
};
static_assert(sizeof(DbHeaderV3) == 64, "DbHeaderV3 must remain 64 bytes");
static_assert(offsetof(DbHeaderV3, magic) == 0);
static_assert(offsetof(DbHeaderV3, version) == 8);
static_assert(offsetof(DbHeaderV3, volumeCount) == 12);
static_assert(offsetof(DbHeaderV3, timestamp) == 16);
static_assert(offsetof(DbHeaderV3, totalRecords) == 24);

struct alignas(8) DbVolumeDirectoryV3 {
    uint16_t driveLetter = 0;
    uint16_t reserved1 = 0;
    uint32_t volumeSerial = 0;
    uint64_t lastUsn = 0;
    uint32_t recordCount = 0;
    uint32_t hashSlotCount = 0;
    uint32_t pinyinCount = 0;
    uint32_t largeSizeCount = 0;
    uint64_t asciiPoolBytes = 0;
    uint64_t widePoolChars = 0;
    uint64_t recordsOffset = 0;
    uint64_t slotsOffset = 0;
    uint64_t pinyinOffset = 0;
    uint64_t largeSizesOffset = 0;
    uint64_t asciiPoolOffset = 0;
    uint64_t widePoolOffset = 0;
    uint64_t volumeFlags = 0;
    uint64_t usnJournalId = 0;  // 复用原 reserved2 槽位持久化 NTFS UsnJournalID（旧快照为 0 保持兼容）
    uint64_t reserved3[2] = {}; // 16 字节复用为 128-bit Volume GUID（volumeFlags & kVolumeFlagHasGuid 时有效）
};
static_assert(sizeof(DbVolumeDirectoryV3) == 128, "DbVolumeDirectoryV3 must remain 128 bytes");
static_assert(offsetof(DbVolumeDirectoryV3, usnJournalId) == 104,
              "DbVolumeDirectoryV3::usnJournalId must occupy original reserved2 slot");
static_assert(sizeof(DbVolumeDirectoryV3::reserved3) == 16,
              "DbVolumeDirectoryV3::reserved3 must hold 128-bit Volume GUID");

inline void setDirectoryVolumeGuid(DbVolumeDirectoryV3& dir, const std::array<uint8_t, 16>& guid) noexcept {
    std::memcpy(dir.reserved3, guid.data(), 16);
    dir.volumeFlags |= kVolumeFlagHasGuid;
}

inline bool readDirectoryVolumeGuid(const DbVolumeDirectoryV3& dir, std::array<uint8_t, 16>& outGuid) noexcept {
    if ((dir.volumeFlags & kVolumeFlagHasGuid) == 0ULL) {
        outGuid.fill(0);
        return false;
    }
    std::memcpy(outGuid.data(), dir.reserved3, 16);
    return true;
}

struct alignas(4) MappedPinyinEntry {
    uint32_t initialsOffset = 0;
    uint16_t initialsLength = 0;
    uint8_t  isAscii = 1;
    uint8_t  reserved = 0;
};
static_assert(sizeof(MappedPinyinEntry) == 8, "MappedPinyinEntry must remain 8 bytes");

struct alignas(8) MappedLargeSizeEntry {
    uint64_t frn = 0;
    uint64_t fileSize = 0;
};
static_assert(sizeof(MappedLargeSizeEntry) == 16, "MappedLargeSizeEntry must remain 16 bytes");

}  // namespace snapshot_v3

class MappedSnapshotFile;

/// 单卷只读零拷贝基线视图（持有父文件映射的共享引用，保障句柄在全卷使用期间恒定有效）
struct MappedVolumeBaseline {
    std::shared_ptr<const MappedSnapshotFile> owner;
    char driveLetter = 0;
    uint32_t volumeSerial = 0;
    uint64_t lastUsn = 0;
    std::array<uint8_t, 16> volumeGuidBytes{};
    bool hasVolumeGuid = false;

    const StoredFileRecord* records = nullptr;
    uint32_t recordCount = 0;

    const uint32_t* hashSlots = nullptr;
    uint32_t hashSlotCount = 0;

    const snapshot_v3::MappedPinyinEntry* pinyin = nullptr;
    uint32_t pinyinCount = 0;

    const snapshot_v3::MappedLargeSizeEntry* largeSizes = nullptr;
    uint32_t largeSizeCount = 0;

    const char* asciiPool = nullptr;
    uint64_t asciiPoolBytes = 0;

    const wchar_t* widePool = nullptr;
    uint64_t widePoolChars = 0;

    uint64_t mappedBytes = 0;

    /// 从父映射文件目录项读取该卷持久化的 NTFS UsnJournalID（旧快照为 0）
    inline uint64_t usnJournalId() const noexcept;

    bool valid() const noexcept {
        return owner != nullptr &&
               (recordCount == 0 || (records != nullptr && hashSlots != nullptr && hashSlotCount > 0));
    }

    void reset() noexcept {
        owner.reset();
        driveLetter = 0;
        volumeSerial = 0;
        lastUsn = 0;
        volumeGuidBytes.fill(0);
        hasVolumeGuid = false;
        records = nullptr;
        recordCount = 0;
        hashSlots = nullptr;
        hashSlotCount = 0;
        pinyin = nullptr;
        pinyinCount = 0;
        largeSizes = nullptr;
        largeSizeCount = 0;
        asciiPool = nullptr;
        asciiPoolBytes = 0;
        widePool = nullptr;
        widePoolChars = 0;
        mappedBytes = 0;
    }
};

/// 只读 EASYDB03 内存映射文件宿主（线程安全不可变视图）
class MappedSnapshotFile : public std::enable_shared_from_this<MappedSnapshotFile> {
public:
    MappedSnapshotFile(const MappedSnapshotFile&) = delete;
    MappedSnapshotFile& operator=(const MappedSnapshotFile&) = delete;
    ~MappedSnapshotFile();

    /// 以只读零拷贝方式打开并校验 EASYDB03 快照文件（失败返回 nullptr，不抛异常）
    static std::shared_ptr<const MappedSnapshotFile> openReadOnly(const std::wstring& path) noexcept;

    const snapshot_v3::DbHeaderV3& header() const noexcept { return m_header; }
    size_t totalBytes() const noexcept { return m_totalBytes; }
    const std::wstring& filePath() const noexcept { return m_filePath; }
    size_t volumeCount() const noexcept { return m_volumes.size(); }

    /// 按目录索引提取该卷持久化的 NTFS UsnJournalID（旧快照为 0）
    uint64_t volumeUsnJournalIdAt(size_t index) const noexcept {
        return (index < m_volumes.size()) ? m_volumes[index].usnJournalId : 0ULL;
    }

    /// 按盘符（大小写不敏感）提取该卷持久化的 NTFS UsnJournalID（旧快照为 0）
    uint64_t volumeUsnJournalId(char driveLetter) const noexcept {
        auto toUpperAscii = [](uint16_t raw) noexcept -> char {
            if (raw > 0x7Fu) return 0;
            const unsigned char ch = static_cast<unsigned char>(raw);
            if (ch >= 'a' && ch <= 'z') return static_cast<char>(ch - ('a' - 'A'));
            if (ch >= 'A' && ch <= 'Z') return static_cast<char>(ch);
            return 0;
        };
        const char target = (driveLetter == 0)
            ? '\0'
            : toUpperAscii(static_cast<unsigned char>(driveLetter));
        if (driveLetter != 0 && target == 0) return 0ULL;
        for (const auto& dir : m_volumes) {
            const char entryDrive = (dir.driveLetter == 0) ? '\0' : toUpperAscii(dir.driveLetter);
            if (entryDrive == target) {
                return dir.usnJournalId;
            }
        }
        return 0ULL;
    }

    /// 按 128-bit Volume GUID 提取该卷持久化的 NTFS UsnJournalID（支持无盘符目录挂载卷）
    uint64_t volumeUsnJournalIdByGuid(const std::array<uint8_t, 16>& guidBytes) const noexcept {
        std::array<uint8_t, 16> dirGuid{};
        for (const auto& dir : m_volumes) {
            if (snapshot_v3::readDirectoryVolumeGuid(dir, dirGuid) && dirGuid == guidBytes) {
                return dir.usnJournalId;
            }
        }
        return 0ULL;
    }

    /// 按 128-bit Volume GUID 提取该卷的只读零拷贝基线视图（支持无盘符目录挂载卷）
    bool getVolumeBaselineByGuid(const std::array<uint8_t, 16>& guidBytes, MappedVolumeBaseline& outView) const noexcept;

    /// 按盘符（大小写不敏感）提取该卷的只读零拷贝基线视图
    bool getVolumeBaseline(char driveLetter, MappedVolumeBaseline& outView) const noexcept;

    /// 按目录索引提取只读零拷贝基线视图
    bool getVolumeBaselineAt(size_t index, MappedVolumeBaseline& outView) const noexcept;

private:
    MappedSnapshotFile() = default;

    HANDLE m_fileHandle = INVALID_HANDLE_VALUE;
    HANDLE m_mappingHandle = nullptr;
    const uint8_t* m_viewPtr = nullptr;
    size_t m_totalBytes = 0;
    std::wstring m_filePath;
    snapshot_v3::DbHeaderV3 m_header{};
    std::vector<snapshot_v3::DbVolumeDirectoryV3> m_volumes;
};

inline uint64_t MappedVolumeBaseline::usnJournalId() const noexcept {
    if (!owner) return 0ULL;
    if (hasVolumeGuid) {
        const uint64_t byGuid = owner->volumeUsnJournalIdByGuid(volumeGuidBytes);
        if (byGuid != 0ULL) return byGuid;
    }
    return (driveLetter != 0) ? owner->volumeUsnJournalId(driveLetter) : 0ULL;
}

/// 判定快照记录的 UsnJournalID 与当前卷实时 UsnJournalID 是否发生重建不匹配（旧快照 0 保持兼容）
inline constexpr bool shouldRebuildForUsnJournalIdMismatch(
    uint64_t savedJournalId,
    uint64_t currentJournalId) noexcept {
    return savedJournalId != 0ULL && savedJournalId != currentJournalId;
}

/// 查询/更新 MftParser 实例当前已知的 NTFS UsnJournalID（由 MftParser.cpp 实现）
uint64_t getMftParserUsnJournalId(const MftParser* parser) noexcept;
void setMftParserSnapshotUsnJournalId(const MftParser* parser, uint64_t journalId) noexcept;
void resetMftParserUsnJournalId(const MftParser* parser) noexcept;

}  // namespace tools3000::service

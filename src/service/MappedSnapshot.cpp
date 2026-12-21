#include "MappedSnapshot.h"
#include "FileIndexStore.h"
#include "SafeMappedRead.h"
#include "common/AtomicFile.h"

#include <algorithm>
#include <cctype>
#include <limits>

namespace tools3000::service {

namespace {

static_assert(sizeof(StoredFileRecord) == snapshot_v3::kStoredFileRecordBytesV3,
              "EASYDB03 binary layout requires StoredFileRecord to remain 40 bytes");

constexpr bool isPowerOfTwoU32(uint32_t value) noexcept {
    return value != 0 && (value & (value - 1u)) == 0;
}

bool checkedRange(uint64_t offset, uint64_t byteLength, uint64_t minStart, uint64_t totalBytes) noexcept {
    if (byteLength == 0) {
        return offset <= totalBytes;
    }
    if ((offset & (snapshot_v3::kSectionAlignment - 1ULL)) != 0) {
        return false;
    }
    if (offset < minStart || offset > totalBytes) {
        return false;
    }
    return byteLength <= totalBytes - offset;
}

bool checkedMulU64(uint64_t a, uint64_t b, uint64_t& out) noexcept {
    if (a == 0 || b == 0) {
        out = 0;
        return true;
    }
    if (a > (std::numeric_limits<uint64_t>::max)() / b) {
        return false;
    }
    out = a * b;
    return true;
}

char toUpperDriveAscii(uint16_t raw) noexcept {
    if (raw > 0x7Fu) return 0;
    const unsigned char ch = static_cast<unsigned char>(raw);
    if (ch >= 'a' && ch <= 'z') return static_cast<char>(ch - ('a' - 'A'));
    if (ch >= 'A' && ch <= 'Z') return static_cast<char>(ch);
    return 0;
}

bool validateVolumeDirectory(const snapshot_v3::DbVolumeDirectoryV3& dir,
                             const uint8_t* viewPtr,
                             uint64_t minPayloadOffset,
                             uint64_t totalBytes) noexcept {
    if (dir.driveLetter != 0 && toUpperDriveAscii(dir.driveLetter) == 0) {
        return false;
    }
    if (dir.asciiPoolBytes > (std::numeric_limits<uint32_t>::max)() ||
        dir.widePoolChars > (std::numeric_limits<uint32_t>::max)()) {
        return false;
    }

    if (dir.recordCount > 0) {
        if (!isPowerOfTwoU32(dir.hashSlotCount) || dir.hashSlotCount < dir.recordCount) {
            return false;
        }
    } else if (dir.hashSlotCount != 0 && !isPowerOfTwoU32(dir.hashSlotCount)) {
        return false;
    }

    uint64_t recordsBytes = 0;
    uint64_t slotsBytes = 0;
    uint64_t pinyinBytes = 0;
    uint64_t largeBytes = 0;
    uint64_t wideBytes = 0;
    if (!checkedMulU64(dir.recordCount, sizeof(StoredFileRecord), recordsBytes) ||
        !checkedMulU64(dir.hashSlotCount, sizeof(uint32_t), slotsBytes) ||
        !checkedMulU64(dir.pinyinCount, sizeof(snapshot_v3::MappedPinyinEntry), pinyinBytes) ||
        !checkedMulU64(dir.largeSizeCount, sizeof(snapshot_v3::MappedLargeSizeEntry), largeBytes) ||
        !checkedMulU64(dir.widePoolChars, sizeof(wchar_t), wideBytes)) {
        return false;
    }

    if (!checkedRange(dir.recordsOffset, recordsBytes, minPayloadOffset, totalBytes) ||
        !checkedRange(dir.slotsOffset, slotsBytes, minPayloadOffset, totalBytes) ||
        !checkedRange(dir.pinyinOffset, pinyinBytes, minPayloadOffset, totalBytes) ||
        !checkedRange(dir.largeSizesOffset, largeBytes, minPayloadOffset, totalBytes) ||
        !checkedRange(dir.asciiPoolOffset, dir.asciiPoolBytes, minPayloadOffset, totalBytes) ||
        !checkedRange(dir.widePoolOffset, wideBytes, minPayloadOffset, totalBytes)) {
        return false;
    }

    // 轻量抽检首尾记录（不触碰全文件百万页，确保毫秒级挂载同时阻断截断/IO错误）
    if (dir.recordCount > 0) {
        StoredFileRecord probeRec{};
        if (!safeMappedMemcpy(&probeRec, viewPtr + dir.recordsOffset, sizeof(probeRec))) {
            return false;
        }
        const uint64_t lastRecOff = dir.recordsOffset + static_cast<uint64_t>(dir.recordCount - 1u) * sizeof(StoredFileRecord);
        if (!safeMappedMemcpy(&probeRec, viewPtr + lastRecOff, sizeof(probeRec))) {
            return false;
        }
        uint32_t probeSlot = 0;
        if (!safeMappedMemcpy(&probeSlot, viewPtr + dir.slotsOffset, sizeof(probeSlot))) {
            return false;
        }
        const uint64_t lastSlotOff = dir.slotsOffset + static_cast<uint64_t>(dir.hashSlotCount - 1u) * sizeof(uint32_t);
        if (!safeMappedMemcpy(&probeSlot, viewPtr + lastSlotOff, sizeof(probeSlot))) {
            return false;
        }
    }

    return true;
}

}  // namespace

MappedSnapshotFile::~MappedSnapshotFile() {
    if (m_viewPtr != nullptr) {
        UnmapViewOfFile(m_viewPtr);
        m_viewPtr = nullptr;
    }
    if (m_mappingHandle != nullptr) {
        CloseHandle(m_mappingHandle);
        m_mappingHandle = nullptr;
    }
    if (m_fileHandle != INVALID_HANDLE_VALUE) {
        CloseHandle(m_fileHandle);
        m_fileHandle = INVALID_HANDLE_VALUE;
    }
}

std::shared_ptr<const MappedSnapshotFile> MappedSnapshotFile::openReadOnly(const std::wstring& path) noexcept {
    if (path.empty()) return nullptr;
    try {
        if (tools3000::common::pathContainsReparsePoint(path)) {
            return nullptr;
        }

        // 仅允许 FILE_SHARE_READ | FILE_SHARE_DELETE（严格排除 FILE_SHARE_WRITE）：
        // 1) 杜绝外部进程原地修改/截断映射文件引发 STATUS_IN_PAGE_ERROR；
        // 2) 允许服务进程内通过 MoveFileExW 将当前活跃映射文件重命名为 .old.* 以完成无中断热替换。
        HANDLE hFile = CreateFileW(
            path.c_str(),
            GENERIC_READ,
            FILE_SHARE_READ | FILE_SHARE_DELETE,
            nullptr,
            OPEN_EXISTING,
            FILE_ATTRIBUTE_NORMAL | FILE_FLAG_OPEN_REPARSE_POINT,
            nullptr);
        if (hFile == INVALID_HANDLE_VALUE) {
            return nullptr;
        }

        std::shared_ptr<MappedSnapshotFile> instance(new MappedSnapshotFile());
        instance->m_fileHandle = hFile;
        instance->m_filePath = path;

        if (GetFileType(hFile) != FILE_TYPE_DISK) {
            return nullptr;
        }

        BY_HANDLE_FILE_INFORMATION fileInfo{};
        if (!GetFileInformationByHandle(hFile, &fileInfo) ||
            (fileInfo.dwFileAttributes & FILE_ATTRIBUTE_REPARSE_POINT) != 0 ||
            (fileInfo.dwFileAttributes & FILE_ATTRIBUTE_DIRECTORY) != 0) {
            return nullptr;
        }

        LARGE_INTEGER fileSize{};
        if (!GetFileSizeEx(hFile, &fileSize) ||
            fileSize.QuadPart < static_cast<LONGLONG>(sizeof(snapshot_v3::DbHeaderV3))) {
            return nullptr;
        }
        const uint64_t rawBytes = static_cast<uint64_t>(fileSize.QuadPart);
        if (rawBytes > (std::numeric_limits<size_t>::max)()) {
            return nullptr;
        }

        HANDLE hMapping = CreateFileMappingW(hFile, nullptr, PAGE_READONLY, 0, 0, nullptr);
        if (!hMapping) {
            return nullptr;
        }
        instance->m_mappingHandle = hMapping;

        const size_t totalBytes = static_cast<size_t>(rawBytes);
        void* mapped = MapViewOfFile(hMapping, FILE_MAP_READ, 0, 0, totalBytes);
        if (!mapped) {
            return nullptr;
        }
        instance->m_viewPtr = static_cast<const uint8_t*>(mapped);
        instance->m_totalBytes = totalBytes;

        snapshot_v3::DbHeaderV3 header{};
        if (!safeMappedMemcpy(&header, instance->m_viewPtr, sizeof(header))) {
            return nullptr;
        }
        if (header.magic != snapshot_v3::kDbMagicV3 ||
            header.version != snapshot_v3::kDbVersionV3 ||
            header.headerSize != sizeof(snapshot_v3::DbHeaderV3) ||
            header.volumeEntrySize != sizeof(snapshot_v3::DbVolumeDirectoryV3) ||
            header.recordStructSize != sizeof(StoredFileRecord) ||
            header.fileSizeBytes != rawBytes ||
            header.volumeCount > snapshot_v3::kMaxVolumesV3) {
            return nullptr;
        }

        const uint64_t dirTableBytes =
            static_cast<uint64_t>(header.volumeCount) * sizeof(snapshot_v3::DbVolumeDirectoryV3);
        const uint64_t minPayloadOffset = sizeof(snapshot_v3::DbHeaderV3) + dirTableBytes;
        if (minPayloadOffset > rawBytes) {
            return nullptr;
        }

        instance->m_header = header;
        instance->m_volumes.resize(header.volumeCount);
        for (uint32_t i = 0; i < header.volumeCount; ++i) {
            const uint64_t entryOff =
                sizeof(snapshot_v3::DbHeaderV3) + static_cast<uint64_t>(i) * sizeof(snapshot_v3::DbVolumeDirectoryV3);
            if (!safeMappedMemcpy(&instance->m_volumes[i], instance->m_viewPtr + entryOff,
                                  sizeof(snapshot_v3::DbVolumeDirectoryV3))) {
                return nullptr;
            }
            if (!validateVolumeDirectory(instance->m_volumes[i], instance->m_viewPtr, minPayloadOffset, rawBytes)) {
                return nullptr;
            }
        }

        return instance;
    } catch (...) {
        return nullptr;
    }
}

bool MappedSnapshotFile::getVolumeBaselineAt(size_t index, MappedVolumeBaseline& outView) const noexcept {
    outView.reset();
    if (index >= m_volumes.size() || !m_viewPtr) {
        return false;
    }
    const auto& dir = m_volumes[index];
    const char drive = (dir.driveLetter == 0) ? '\0' : toUpperDriveAscii(dir.driveLetter);
    if (dir.driveLetter != 0 && drive == 0) {
        return false;
    }

    outView.owner = shared_from_this();
    outView.driveLetter = drive;
    outView.volumeSerial = dir.volumeSerial;
    outView.lastUsn = dir.lastUsn;
    outView.hasVolumeGuid = snapshot_v3::readDirectoryVolumeGuid(dir, outView.volumeGuidBytes);

    if (dir.recordCount > 0) {
        outView.records = reinterpret_cast<const StoredFileRecord*>(m_viewPtr + dir.recordsOffset);
        outView.recordCount = dir.recordCount;
    }
    if (dir.hashSlotCount > 0) {
        outView.hashSlots = reinterpret_cast<const uint32_t*>(m_viewPtr + dir.slotsOffset);
        outView.hashSlotCount = dir.hashSlotCount;
    }
    if (dir.pinyinCount > 0) {
        outView.pinyin = reinterpret_cast<const snapshot_v3::MappedPinyinEntry*>(m_viewPtr + dir.pinyinOffset);
        outView.pinyinCount = dir.pinyinCount;
    }
    if (dir.largeSizeCount > 0) {
        outView.largeSizes =
            reinterpret_cast<const snapshot_v3::MappedLargeSizeEntry*>(m_viewPtr + dir.largeSizesOffset);
        outView.largeSizeCount = dir.largeSizeCount;
    }
    if (dir.asciiPoolBytes > 0) {
        outView.asciiPool = reinterpret_cast<const char*>(m_viewPtr + dir.asciiPoolOffset);
        outView.asciiPoolBytes = dir.asciiPoolBytes;
    }
    if (dir.widePoolChars > 0) {
        outView.widePool = reinterpret_cast<const wchar_t*>(m_viewPtr + dir.widePoolOffset);
        outView.widePoolChars = dir.widePoolChars;
    }

    outView.mappedBytes =
        static_cast<uint64_t>(dir.recordCount) * sizeof(StoredFileRecord) +
        static_cast<uint64_t>(dir.hashSlotCount) * sizeof(uint32_t) +
        static_cast<uint64_t>(dir.pinyinCount) * sizeof(snapshot_v3::MappedPinyinEntry) +
        static_cast<uint64_t>(dir.largeSizeCount) * sizeof(snapshot_v3::MappedLargeSizeEntry) +
        dir.asciiPoolBytes +
        dir.widePoolChars * sizeof(wchar_t);

    return outView.valid();
}

bool MappedSnapshotFile::getVolumeBaselineByGuid(
    const std::array<uint8_t, 16>& guidBytes,
    MappedVolumeBaseline& outView) const noexcept {
    outView.reset();
    std::array<uint8_t, 16> dirGuid{};
    for (size_t i = 0; i < m_volumes.size(); ++i) {
        if (snapshot_v3::readDirectoryVolumeGuid(m_volumes[i], dirGuid) && dirGuid == guidBytes) {
            return getVolumeBaselineAt(i, outView);
        }
    }
    return false;
}

bool MappedSnapshotFile::getVolumeBaseline(char driveLetter, MappedVolumeBaseline& outView) const noexcept {
    outView.reset();
    const char target = (driveLetter == 0) ? '\0' : toUpperDriveAscii(static_cast<unsigned char>(driveLetter));
    if (driveLetter != 0 && target == 0) return false;
    for (size_t i = 0; i < m_volumes.size(); ++i) {
        const char entryDrive = (m_volumes[i].driveLetter == 0) ? '\0' : toUpperDriveAscii(m_volumes[i].driveLetter);
        if (entryDrive == target) {
            return getVolumeBaselineAt(i, outView);
        }
    }
    return false;
}

}  // namespace tools3000::service

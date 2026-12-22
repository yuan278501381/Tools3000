#include "FolderIndexStore.h"

#include "../AtomicFile.h"
#include "../VolumeMountPolicy.h"

#include <windows.h>

#include <algorithm>
#include <array>
#include <cstring>
#include <limits>
#include <system_error>

namespace tools3000::service::folder_index {

namespace {

// 魔数 "T3KFIDX1" (小端序)
constexpr uint64_t kSnapshotMagicV1 = 0x31584449464B3354ULL;
constexpr uint32_t kSnapshotVersionV1 = 1u;
constexpr uint32_t kHeaderFlagNetworkDrive = 1u << 0;
constexpr uint16_t kRecordFlagDirectory = 1u << 0;

#pragma pack(push, 1)
struct FolderSnapshotHeaderV1 {
    uint64_t magic = kSnapshotMagicV1;
    uint32_t version = kSnapshotVersionV1;
    uint32_t flags = 0;
    uint64_t lastSyncEpochSec = 0;
    uint64_t recordCount = 0;
    uint64_t payloadBytes = 0;
    uint64_t payloadFnv64 = 0;
    uint32_t payloadCrc32 = 0;
    uint32_t metaBytes = 0;
    uint64_t reserved = 0;
};

struct PackedFolderRecordV1 {
    uint64_t id = 0;
    uint64_t parentId = 0;
    uint64_t fileSize = 0;
    uint64_t creationTime = 0;
    uint64_t lastWriteTime = 0;
    uint32_t attributes = 0;
    uint16_t nameUtf8Len = 0;
    uint16_t flags = 0;
};
#pragma pack(pop)

static_assert(sizeof(FolderSnapshotHeaderV1) == 64, "FolderSnapshotHeaderV1 must be 64 bytes");
static_assert(sizeof(PackedFolderRecordV1) == 48, "PackedFolderRecordV1 must be 48 bytes");

uint64_t fnv1a64(const uint8_t* data, size_t len) noexcept {
    uint64_t hash = 14695981039346656037ULL;
    for (size_t i = 0; i < len; ++i) {
        hash ^= static_cast<uint64_t>(data[i]);
        hash *= 1099511628211ULL;
    }
    return hash;
}

uint32_t ieeeCrc32(const uint8_t* data, size_t len) noexcept {
    static const std::array<uint32_t, 256> kTable = []() noexcept {
        std::array<uint32_t, 256> t{};
        for (uint32_t i = 0; i < 256; ++i) {
            uint32_t c = i;
            for (int bit = 0; bit < 8; ++bit) {
                c = (c & 1u) ? (0xEDB88320u ^ (c >> 1)) : (c >> 1);
            }
            t[i] = c;
        }
        return t;
    }();
    uint32_t crc = 0xFFFFFFFFu;
    for (size_t i = 0; i < len; ++i) {
        crc = kTable[(crc ^ data[i]) & 0xFFu] ^ (crc >> 8);
    }
    return crc ^ 0xFFFFFFFFu;
}

void appendBytes(std::string& dst, const void* src, size_t len) {
    if (len == 0) return;
    const auto* p = static_cast<const char*>(src);
    dst.append(p, len);
}

void appendU32(std::string& dst, uint32_t v) {
    appendBytes(dst, &v, sizeof(v));
}

bool appendLengthPrefixedUtf8(std::string& dst, std::string_view s) {
    if (s.size() > 65535u) return false;
    appendU32(dst, static_cast<uint32_t>(s.size()));
    appendBytes(dst, s.data(), s.size());
    return true;
}

bool readLengthPrefixedUtf8(const uint8_t* base, size_t limit, size_t& cursor, std::string& out) {
    if (cursor + sizeof(uint32_t) > limit) return false;
    uint32_t len = 0;
    std::memcpy(&len, base + cursor, sizeof(uint32_t));
    cursor += sizeof(uint32_t);
    if (len > 65535u || cursor + len > limit) return false;
    out.assign(reinterpret_cast<const char*>(base + cursor), len);
    cursor += len;
    return true;
}

}  // namespace

std::filesystem::path snapshotPathForFolder(
    const std::filesystem::path& snapshotDir,
    std::string_view folderKeyOrId) {
    std::string lowered;
    lowered.reserve(folderKeyOrId.size());
    for (char ch : folderKeyOrId) {
        if (ch >= 'A' && ch <= 'Z') {
            lowered.push_back(static_cast<char>(ch - 'A' + 'a'));
        } else {
            lowered.push_back(ch);
        }
    }
    const uint64_t hash = fnv1a64(
        reinterpret_cast<const uint8_t*>(lowered.data()), lowered.size());
    wchar_t hexBuf[32]{};
    swprintf_s(hexBuf, L"%016llx.t3kfidx", static_cast<unsigned long long>(hash));
    return snapshotDir / hexBuf;
}

bool saveFolderSnapshot(
    const std::filesystem::path& snapshotFilePath,
    const ExternalFolderSnapshot& snapshot) {
    if (snapshotFilePath.empty() || snapshot.records.size() > kMaxFolderSnapshotRecords) {
        return false;
    }

    const std::filesystem::path parentDir = snapshotFilePath.parent_path();
    if (!parentDir.empty()) {
        std::error_code ec;
        std::filesystem::create_directories(parentDir, ec);
        if (!tools3000::common::ensureDirectorySafeNoReparse(parentDir.wstring())) {
            return false;
        }
    }

    // 1. 编码元数据段（UTF-8 长度前缀）
    std::string metaBuf;
    metaBuf.reserve(256);
    const std::string rootUtf8 = tools3000::common::volume_mount::wideToUtf8(snapshot.rootPath);
    const std::string labelUtf8 = tools3000::common::volume_mount::wideToUtf8(snapshot.displayLabel);
    const std::string uncUtf8 = tools3000::common::volume_mount::wideToUtf8(snapshot.remoteUnc);
    if (!appendLengthPrefixedUtf8(metaBuf, snapshot.folderId) ||
        !appendLengthPrefixedUtf8(metaBuf, rootUtf8) ||
        !appendLengthPrefixedUtf8(metaBuf, labelUtf8) ||
        !appendLengthPrefixedUtf8(metaBuf, uncUtf8)) {
        return false;
    }

    // 2. 预估总缓冲并组装 [Header][Meta][Records]
    const size_t estPayload = metaBuf.size() + snapshot.records.size() * (sizeof(PackedFolderRecordV1) + 28u);
    if (estPayload > kMaxFolderSnapshotBytes) {
        return false;
    }

    std::string fileBuf;
    fileBuf.reserve(sizeof(FolderSnapshotHeaderV1) + estPayload);
    fileBuf.resize(sizeof(FolderSnapshotHeaderV1), '\0');
    fileBuf.append(metaBuf);

    for (const auto& rec : snapshot.records) {
        if (rec.id == 0 || rec.fileName.empty()) continue;
        const std::string nameUtf8 = tools3000::common::volume_mount::wideToUtf8(rec.fileName);
        if (nameUtf8.empty() || nameUtf8.size() > (std::numeric_limits<uint16_t>::max)()) {
            continue;
        }
        PackedFolderRecordV1 packed{};
        packed.id = rec.id;
        packed.parentId = rec.parentId;
        packed.fileSize = rec.isDirectory ? 0ULL : rec.fileSize;
        packed.creationTime = rec.creationTime;
        packed.lastWriteTime = rec.lastWriteTime;
        packed.attributes = rec.attributes;
        packed.nameUtf8Len = static_cast<uint16_t>(nameUtf8.size());
        packed.flags = rec.isDirectory ? kRecordFlagDirectory : 0u;
        appendBytes(fileBuf, &packed, sizeof(packed));
        appendBytes(fileBuf, nameUtf8.data(), nameUtf8.size());

        if (fileBuf.size() > kMaxFolderSnapshotBytes) {
            return false;
        }
    }

    // 3. 回填头部与双重校验和（精确统计实际写入的有效记录数）
    const size_t payloadLen = fileBuf.size() - sizeof(FolderSnapshotHeaderV1);
    const auto* payloadPtr = reinterpret_cast<const uint8_t*>(fileBuf.data() + sizeof(FolderSnapshotHeaderV1));

    // 重新精确计数有效写入记录数
    uint64_t writtenCount = 0;
    for (const auto& rec : snapshot.records) {
        if (rec.id == 0 || rec.fileName.empty()) continue;
        const std::string nameUtf8 = tools3000::common::volume_mount::wideToUtf8(rec.fileName);
        if (!nameUtf8.empty() && nameUtf8.size() <= (std::numeric_limits<uint16_t>::max)()) {
            ++writtenCount;
        }
    }

    FolderSnapshotHeaderV1 header{};
    header.magic = kSnapshotMagicV1;
    header.version = kSnapshotVersionV1;
    header.flags = snapshot.isNetworkDrive ? kHeaderFlagNetworkDrive : 0u;
    header.lastSyncEpochSec = snapshot.lastSyncEpochSec;
    header.recordCount = writtenCount;
    header.payloadBytes = static_cast<uint64_t>(payloadLen);
    header.payloadFnv64 = fnv1a64(payloadPtr, payloadLen);
    header.payloadCrc32 = ieeeCrc32(payloadPtr, payloadLen);
    header.metaBytes = static_cast<uint32_t>(metaBuf.size());
    header.reserved = 0;

    std::memcpy(fileBuf.data(), &header, sizeof(header));
    return tools3000::common::atomicWriteFileWithFlush(snapshotFilePath.wstring(), fileBuf);
}

bool loadFolderSnapshot(
    const std::filesystem::path& snapshotFilePath,
    ExternalFolderSnapshot& outSnapshot) {
    outSnapshot = ExternalFolderSnapshot{};
    if (snapshotFilePath.empty()) return false;

    const std::wstring pathW = snapshotFilePath.wstring();
    if (tools3000::common::pathContainsReparsePoint(pathW)) {
        return false;
    }

    HANDLE hFile = CreateFileW(
        pathW.c_str(),
        GENERIC_READ,
        FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE,
        nullptr,
        OPEN_EXISTING,
        FILE_ATTRIBUTE_NORMAL | FILE_FLAG_SEQUENTIAL_SCAN | FILE_FLAG_OPEN_REPARSE_POINT,
        nullptr);
    if (hFile == INVALID_HANDLE_VALUE) {
        return false;
    }

    struct ScopedHandle {
        HANDLE h = INVALID_HANDLE_VALUE;
        ~ScopedHandle() {
            if (h != INVALID_HANDLE_VALUE) CloseHandle(h);
        }
    } guard{hFile};

    BY_HANDLE_FILE_INFORMATION fi{};
    if (GetFileType(hFile) != FILE_TYPE_DISK ||
        !GetFileInformationByHandle(hFile, &fi) ||
        (fi.dwFileAttributes & (FILE_ATTRIBUTE_REPARSE_POINT | FILE_ATTRIBUTE_DIRECTORY)) != 0) {
        return false;
    }

    const uint64_t fileSize =
        (static_cast<uint64_t>(fi.nFileSizeHigh) << 32) | static_cast<uint64_t>(fi.nFileSizeLow);
    if (fileSize < sizeof(FolderSnapshotHeaderV1) || fileSize > kMaxFolderSnapshotBytes) {
        return false;
    }

    std::vector<uint8_t> raw(static_cast<size_t>(fileSize));
    size_t totalRead = 0;
    while (totalRead < raw.size()) {
        const DWORD chunk = static_cast<DWORD>(
            (std::min<size_t>)(raw.size() - totalRead, 4u * 1024u * 1024u));
        DWORD br = 0;
        if (!ReadFile(hFile, raw.data() + totalRead, chunk, &br, nullptr) || br == 0) {
            return false;
        }
        totalRead += br;
    }

    FolderSnapshotHeaderV1 header{};
    std::memcpy(&header, raw.data(), sizeof(header));
    if (header.magic != kSnapshotMagicV1 ||
        header.version != kSnapshotVersionV1 ||
        header.recordCount > kMaxFolderSnapshotRecords ||
        header.payloadBytes != (fileSize - sizeof(FolderSnapshotHeaderV1)) ||
        header.metaBytes > header.payloadBytes) {
        return false;
    }

    const uint8_t* payload = raw.data() + sizeof(FolderSnapshotHeaderV1);
    const size_t payloadLen = static_cast<size_t>(header.payloadBytes);
    if (fnv1a64(payload, payloadLen) != header.payloadFnv64 ||
        ieeeCrc32(payload, payloadLen) != header.payloadCrc32) {
        return false;
    }

    // 解析元数据段
    size_t metaCursor = 0;
    const size_t metaLimit = static_cast<size_t>(header.metaBytes);
    std::string folderIdUtf8;
    std::string rootUtf8;
    std::string labelUtf8;
    std::string uncUtf8;
    if (!readLengthPrefixedUtf8(payload, metaLimit, metaCursor, folderIdUtf8) ||
        !readLengthPrefixedUtf8(payload, metaLimit, metaCursor, rootUtf8) ||
        !readLengthPrefixedUtf8(payload, metaLimit, metaCursor, labelUtf8) ||
        !readLengthPrefixedUtf8(payload, metaLimit, metaCursor, uncUtf8) ||
        metaCursor != metaLimit) {
        return false;
    }

    ExternalFolderSnapshot loaded{};
    loaded.folderId = std::move(folderIdUtf8);
    loaded.rootPath = tools3000::common::volume_mount::normalizeFolderRoot(
        tools3000::common::volume_mount::utf8ToWide(rootUtf8));
    if (loaded.rootPath.empty()) {
        return false;
    }
    loaded.displayLabel = tools3000::common::volume_mount::utf8ToWide(labelUtf8);
    loaded.remoteUnc = tools3000::common::volume_mount::utf8ToWide(uncUtf8);
    loaded.isNetworkDrive = (header.flags & kHeaderFlagNetworkDrive) != 0;
    loaded.lastSyncEpochSec = header.lastSyncEpochSec;

    // 解析记录段
    size_t cursor = metaLimit;
    loaded.records.reserve(static_cast<size_t>(header.recordCount));
    for (uint64_t i = 0; i < header.recordCount; ++i) {
        if (cursor + sizeof(PackedFolderRecordV1) > payloadLen) {
            return false;
        }
        PackedFolderRecordV1 packed{};
        std::memcpy(&packed, payload + cursor, sizeof(packed));
        cursor += sizeof(packed);

        if (packed.nameUtf8Len == 0 || cursor + packed.nameUtf8Len > payloadLen) {
            return false;
        }
        const std::string_view nameUtf8(
            reinterpret_cast<const char*>(payload + cursor), packed.nameUtf8Len);
        cursor += packed.nameUtf8Len;

        ExternalFolderRecord rec{};
        rec.id = packed.id;
        rec.parentId = packed.parentId;
        rec.fileName = tools3000::common::volume_mount::utf8ToWide(nameUtf8);
        rec.isDirectory = (packed.flags & kRecordFlagDirectory) != 0;
        rec.attributes = packed.attributes;
        rec.fileSize = rec.isDirectory ? 0ULL : packed.fileSize;
        rec.creationTime = packed.creationTime;
        rec.lastWriteTime = packed.lastWriteTime;
        if (rec.id == 0 || rec.fileName.empty()) {
            return false;
        }
        loaded.records.push_back(std::move(rec));
    }

    if (cursor != payloadLen) {
        return false;
    }

    outSnapshot = std::move(loaded);
    return true;
}

bool deleteFolderSnapshot(const std::filesystem::path& snapshotFilePath) noexcept {
    if (snapshotFilePath.empty()) return true;
    std::error_code ec;
    const bool existed = std::filesystem::exists(snapshotFilePath, ec);
    if (!existed) return true;
    std::filesystem::remove(snapshotFilePath, ec);
    return !ec;
}

}  // namespace tools3000::service::folder_index

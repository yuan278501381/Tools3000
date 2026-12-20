#pragma once
// ─────────────────────────────────────────────────────────────────────────────
// DeltaSidecar.h — EASYDL01 轻量增量侧车 WAL 格式 (x64 & ARM64 8 字节对齐)
//
// 核心设计目标（彻底根治大库运行期 50~80 GB/天 全量写放大，Issue #372）:
//   1. 与只读零拷贝基线 Tools3000.db (EASYDB03) 强绑定（baselineTimestamp + baselineFileSizeBytes）；
//   2. 运行期与常规关机仅原子落盘内存 Delta 增量记录 + 被删基线 FRN + 各卷推进后的 lastUsn 游标，
//      单次写入量由数百 MB 骤降至几十 KB ~ 几 MB（写放大降低 3 个数量级），同时稳态免疫
//      Windows 默认 32 MiB NTFS USN Journal 环回导致的断电全盘重扫；
//   3. 内置 FNV-1a 64-bit + IEEE CRC32 双重载荷校验和，任何断电半写/截断/主库失配均自动
//      静默丢弃并无缝回退至基线 lastUsn 做 USN 追平（100% Fail-Safe）。
// ─────────────────────────────────────────────────────────────────────────────

#include <cstddef>
#include <cstdint>
#include <string>

namespace tools3000::service::delta_v1 {

inline constexpr uint64_t kDeltaMagicV1 = 0x31304C4459534145ULL;  // 'EASYDL01'
inline constexpr uint32_t kDeltaVersionV1 = 1u;
inline constexpr uint32_t kMaxDeltaVolumesV1 = 64u;
inline constexpr uint32_t kMaxDeltaNameCharsV1 = 1024u;
inline constexpr uint64_t kMaxDeltaSidecarFileBytesV1 = 256ULL * 1024ULL * 1024ULL;

inline constexpr uint8_t kDeltaFlagDirectory = 1u << 0;
inline constexpr uint8_t kDeltaFlagAsciiName = 1u << 1;
inline constexpr uint8_t kDeltaFlagMetadataHydrated = 1u << 2;

struct alignas(8) DeltaHeaderV1 {
    uint64_t magic = kDeltaMagicV1;
    uint32_t version = kDeltaVersionV1;
    uint32_t volumeCount = 0;
    uint64_t baselineTimestamp = 0;
    uint64_t baselineFileSizeBytes = 0;
    uint64_t savedTimestamp = 0;
    uint64_t payloadBytes = 0;
    uint64_t payloadFnv64 = 0;
    uint32_t payloadCrc32 = 0;
    uint32_t flags = 0;
};
static_assert(sizeof(DeltaHeaderV1) == 64, "DeltaHeaderV1 must remain 64 bytes");

struct alignas(8) DeltaVolumeEntryV1 {
    uint16_t driveLetter = 0;
    uint16_t reserved1 = 0;
    uint32_t volumeSerial = 0;
    uint64_t usnJournalId = 0;
    uint64_t lastUsn = 0;
    uint32_t liveRecordCount = 0;
    uint32_t deletedFrnCount = 0;
    uint64_t dataOffset = 0;
    uint64_t dataBytes = 0;
};
static_assert(sizeof(DeltaVolumeEntryV1) == 48, "DeltaVolumeEntryV1 must remain 48 bytes");

struct alignas(8) DeltaRecordPodV1 {
    uint64_t frn = 0;
    uint64_t parentFrn = 0;
    uint64_t fileSize = 0;
    uint64_t creationTime = 0;
    uint64_t lastWriteTime = 0;
    uint32_t attributes = 0;
    uint16_t nameCharCount = 0;
    uint8_t flags = 0;
    uint8_t reserved = 0;
};
static_assert(sizeof(DeltaRecordPodV1) == 48, "DeltaRecordPodV1 must remain 48 bytes");

inline std::wstring resolveDeltaSidecarPath(const std::wstring& dbPath) {
    if (dbPath.empty()) return L"";
    return dbPath + L".delta";
}

/// 增量双哈希累加器（FNV-1a 64-bit + 标准 IEEE CRC32，零外部依赖，x64 / ARM64 完全一致）
struct DeltaPayloadHasher {
    uint64_t fnv64 = 14695981039346656037ULL;
    uint32_t crc32 = 0xFFFFFFFFu;

    void update(const void* data, size_t bytes) noexcept {
        if (!data || bytes == 0) return;
        const auto* p = static_cast<const uint8_t*>(data);
        for (size_t i = 0; i < bytes; ++i) {
            const uint8_t b = p[i];
            fnv64 ^= static_cast<uint64_t>(b);
            fnv64 *= 1099511628211ULL;

            uint32_t c = (crc32 ^ static_cast<uint32_t>(b)) & 0xFFu;
            for (int bit = 0; bit < 8; ++bit) {
                c = (c & 1u) ? (0xEDB88320u ^ (c >> 1)) : (c >> 1);
            }
            crc32 = (crc32 >> 8) ^ c;
        }
    }

    uint64_t finishFnv64() const noexcept { return fnv64; }
    uint32_t finishCrc32() const noexcept { return crc32 ^ 0xFFFFFFFFu; }
};

inline bool validateDeltaHeaderAgainstBaseline(
    const DeltaHeaderV1& header,
    uint64_t expectedBaselineTimestamp,
    uint64_t expectedBaselineFileSizeBytes,
    uint64_t actualFileSizeBytes) noexcept {
    if (header.magic != kDeltaMagicV1 || header.version != kDeltaVersionV1) {
        return false;
    }
    if (header.volumeCount == 0 || header.volumeCount > kMaxDeltaVolumesV1) {
        return false;
    }
    if (expectedBaselineTimestamp == 0 || expectedBaselineFileSizeBytes == 0) {
        return false;
    }
    if (header.baselineTimestamp != expectedBaselineTimestamp ||
        header.baselineFileSizeBytes != expectedBaselineFileSizeBytes) {
        return false;
    }
    if (actualFileSizeBytes < sizeof(DeltaHeaderV1) ||
        actualFileSizeBytes > kMaxDeltaSidecarFileBytesV1) {
        return false;
    }
    if (header.payloadBytes != actualFileSizeBytes - sizeof(DeltaHeaderV1)) {
        return false;
    }
    const uint64_t dirBytes = static_cast<uint64_t>(header.volumeCount) * sizeof(DeltaVolumeEntryV1);
    return header.payloadBytes >= dirBytes;
}

}  // namespace tools3000::service::delta_v1

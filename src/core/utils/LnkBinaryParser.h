#pragma once
// ─────────────────────────────────────────────────────────────────────────────
// LnkBinaryParser.h — 纯只读二进制 MS-SHLLINK (.lnk) 本地目录解析器
//
// 仅限 src/core/utils/WinUtilsShell.cpp 内部使用：
//   - 零 COM / 零 IShellLinkW / 零第三方 Shell 扩展加载进主进程；
//   - 零网络阻塞（显式拒绝 UNC 共享路径与 DRIVE_REMOTE 离线映射盘）；
//   - 严格防整数溢出与字节对齐安全（memcpy 小端读取，原生兼容 x64 与 ARM64）。
// ─────────────────────────────────────────────────────────────────────────────

#ifndef TOOLS3000_CORE_UTILS_LNKBINARYPARSER_H
#define TOOLS3000_CORE_UTILS_LNKBINARYPARSER_H

#include "core/utils/FileManagerLauncher.h"

#include <windows.h>
#include <cstdint>
#include <cstring>
#include <cwctype>
#include <filesystem>
#include <string>
#include <string_view>
#include <vector>

namespace tools3000::core::lnk_detail {

constexpr uint32_t kLnkHeaderSize = 0x0000004Cu;
constexpr uint64_t kMaxLnkFileBytes = 2ULL * 1024ULL * 1024ULL;
constexpr uint8_t kLnkClsidBytes[16] = {
    0x01, 0x14, 0x02, 0x00, 0x00, 0x00, 0x00, 0x00,
    0xC0, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x46
};

constexpr uint32_t kLinkFlagHasLinkTargetIdList = 0x00000001u;
constexpr uint32_t kLinkFlagHasLinkInfo = 0x00000002u;
constexpr uint32_t kLinkFlagHasName = 0x00000004u;
constexpr uint32_t kLinkFlagHasRelativePath = 0x00000008u;
constexpr uint32_t kLinkFlagHasWorkingDir = 0x00000010u;
constexpr uint32_t kLinkFlagHasArguments = 0x00000020u;
constexpr uint32_t kLinkFlagHasIconLocation = 0x00000040u;
constexpr uint32_t kLinkFlagIsUnicode = 0x00000080u;
constexpr uint32_t kLinkFlagForceNoLinkInfo = 0x00000100u;

constexpr uint32_t kLinkInfoMinHeaderSize = 28u;
constexpr uint32_t kLinkInfoUnicodeHeaderSize = 36u;
constexpr uint32_t kLinkInfoFlagVolumeIdAndLocalBasePath = 0x00000001u;
constexpr uint32_t kLinkInfoFlagCommonNetworkRelativeLink = 0x00000002u;

constexpr uint32_t kExtraBlockSignatureEnvVar = 0xA0000001u;
constexpr uint32_t kExtraBlockSignatureIconEnv = 0xA0000007u;
constexpr uint32_t kExtraEnvVarBlockMinSize = 788u;
constexpr size_t kExtraEnvVarUnicodeOffset = 268u;
constexpr size_t kExtraEnvVarUnicodeChars = 260u;
constexpr size_t kLnkHeaderIconIndexOffset = 56u;
constexpr uint32_t kIdListExtSignatureBeef0004 = 0xBEEF0004u;

struct LnkIconHint {
    std::wstring iconLocation;
    int iconIndex = 0;
    std::wstring targetPath;
    bool targetIsDirectory = false;
};

inline bool readU16Le(const std::vector<uint8_t>& buf, size_t offset, uint16_t& out) noexcept {
    if (offset > buf.size() || buf.size() - offset < sizeof(uint16_t)) return false;
    std::memcpy(&out, buf.data() + offset, sizeof(uint16_t));
    return true;
}

inline bool readU32Le(const std::vector<uint8_t>& buf, size_t offset, uint32_t& out) noexcept {
    if (offset > buf.size() || buf.size() - offset < sizeof(uint32_t)) return false;
    std::memcpy(&out, buf.data() + offset, sizeof(uint32_t));
    return true;
}

inline std::wstring ansiBytesToWstring(const char* data, size_t byteLen) {
    if (!data || byteLen == 0) return {};
    const int srcLen = static_cast<int>(byteLen);
    const int needed = MultiByteToWideChar(CP_ACP, 0, data, srcLen, nullptr, 0);
    if (needed <= 0) return {};
    std::wstring out(static_cast<size_t>(needed), L'\0');
    const int written = MultiByteToWideChar(CP_ACP, 0, data, srcLen, out.data(), needed);
    if (written <= 0) return {};
    out.resize(static_cast<size_t>(written));
    return out;
}

inline std::wstring readNullTerminatedAnsiSlice(const std::vector<uint8_t>& buf,
                                                size_t regionStart,
                                                size_t regionEnd,
                                                size_t relOffset) {
    if (regionStart >= regionEnd || regionEnd > buf.size() || relOffset >= regionEnd - regionStart) return {};
    const size_t start = regionStart + relOffset;
    size_t pos = start;
    while (pos < regionEnd && buf[pos] != 0) ++pos;
    if (pos == start || pos >= regionEnd) return {};
    return ansiBytesToWstring(reinterpret_cast<const char*>(buf.data() + start), pos - start);
}

inline std::wstring readNullTerminatedUtf16Slice(const std::vector<uint8_t>& buf,
                                                 size_t regionStart,
                                                 size_t regionEnd,
                                                 size_t relOffset) {
    if (regionStart >= regionEnd || regionEnd > buf.size() || relOffset >= regionEnd - regionStart) return {};
    const size_t start = regionStart + relOffset;
    std::wstring out;
    size_t pos = start;
    while (regionEnd - pos >= sizeof(uint16_t)) {
        uint16_t ch = 0;
        std::memcpy(&ch, buf.data() + pos, sizeof(uint16_t));
        if (ch == 0) return out;
        out.push_back(static_cast<wchar_t>(ch));
        pos += sizeof(uint16_t);
    }
    return {};
}

inline std::wstring combineLinkInfoPath(const std::wstring& localBase, const std::wstring& commonSuffix) {
    if (localBase.empty()) return {};
    if (commonSuffix.empty()) return localBase;
    const bool baseEndsSlash = (localBase.back() == L'\\' || localBase.back() == L'/');
    const bool suffixStartsSlash = (commonSuffix.front() == L'\\' || commonSuffix.front() == L'/');
    if (baseEndsSlash && suffixStartsSlash) return localBase + commonSuffix.substr(1);
    if (!baseEndsSlash && !suffixStartsSlash) return localBase + L"\\" + commonSuffix;
    return localBase + commonSuffix;
}

inline bool isValidPathSegmentName(std::wstring_view name) noexcept {
    if (name.empty()) return false;
    for (const wchar_t ch : name) {
        if (ch < 0x20 || ch == L'<' || ch == L'>' || ch == L':' ||
            ch == L'"' || ch == L'/' || ch == L'\\' || ch == L'|' ||
            ch == L'?' || ch == L'*') {
            return false;
        }
    }
    return true;
}

inline std::wstring tryExtractIdListLocalPath(const std::vector<uint8_t>& buf,
                                              size_t idListStart,
                                              size_t idListEnd,
                                              bool allowFileLeaf) {
    if (idListStart >= idListEnd || idListEnd > buf.size()) return {};
    std::wstring accPath;
    size_t pos = idListStart;
    bool sawFileLeaf = false;
    while (idListEnd - pos >= sizeof(uint16_t)) {
        uint16_t itemSize = 0;
        if (!readU16Le(buf, pos, itemSize) || itemSize == 0) break;
        if (itemSize < 3u || itemSize > idListEnd - pos) return {};
        const size_t itemEnd = pos + itemSize;
        const uint8_t itemType = buf[pos + 2];
        const uint8_t typeClass = static_cast<uint8_t>(itemType & 0x70u);

        if (typeClass == 0x20u && itemSize >= 6u) {
            const std::wstring driveStr = readNullTerminatedAnsiSlice(buf, pos, itemEnd, 3u);
            if (driveStr.size() >= 2 && std::iswalpha(driveStr[0]) && driveStr[1] == L':') {
                accPath = driveStr.substr(0, 2) + L"\\";
                sawFileLeaf = false;
            }
        } else if (typeClass == 0x30u && !accPath.empty()) {
            if (sawFileLeaf) return {};
            const uint8_t subType = static_cast<uint8_t>(itemType & 0x0Fu);
            // 0x31 / 0x35 为目录项；0x32 / 0x36 为普通文件项
            const bool isDirEntry = (subType == 0x01u || subType == 0x05u);
            const bool isFileEntry = (subType == 0x02u || subType == 0x06u);
            if (!isDirEntry && !(allowFileLeaf && isFileEntry)) return {};
            const bool isUnicodeShortName = (subType == 0x05u || subType == 0x06u);

            std::wstring segmentName;
            if (itemSize >= 24u) {
                uint16_t extOff = 0;
                if (readU16Le(buf, itemEnd - sizeof(uint16_t), extOff) &&
                    extOff >= 14u && extOff < itemSize && (itemSize - extOff) >= 10u) {
                    uint16_t extSize = 0, extVer = 0;
                    uint32_t extSig = 0;
                    if (readU16Le(buf, pos + extOff, extSize) &&
                        readU16Le(buf, pos + extOff + 2u, extVer) &&
                        readU32Le(buf, pos + extOff + 4u, extSig) &&
                        extSig == kIdListExtSignatureBeef0004 &&
                        extSize >= 20u && extSize <= itemSize - extOff) {
                        size_t nameRelInExt = 0;
                        if (extVer >= 9u) nameRelInExt = 46u;
                        else if (extVer == 8u) nameRelInExt = 42u;
                        else if (extVer == 7u) nameRelInExt = 38u;
                        else if (extVer >= 3u) nameRelInExt = 20u;
                        if (nameRelInExt > 0 && nameRelInExt < extSize) {
                            std::wstring longName = readNullTerminatedUtf16Slice(
                                buf, pos + extOff, pos + extOff + extSize, nameRelInExt);
                            if (isValidPathSegmentName(longName)) segmentName = std::move(longName);
                        }
                    }
                }
            }
            if (segmentName.empty() && itemSize > 14u) {
                std::wstring shortName = isUnicodeShortName
                    ? readNullTerminatedUtf16Slice(buf, pos, itemEnd, 14u)
                    : readNullTerminatedAnsiSlice(buf, pos, itemEnd, 14u);
                if (isValidPathSegmentName(shortName)) segmentName = std::move(shortName);
            }
            if (segmentName.empty()) return {};
            if (!accPath.empty() && accPath.back() != L'\\') accPath.push_back(L'\\');
            accPath += segmentName;
            if (isFileEntry) sawFileLeaf = true;
        }
        pos = itemEnd;
    }
    return accPath;
}

inline std::wstring tryExtractIdListLocalDirPath(const std::vector<uint8_t>& buf,
                                                 size_t idListStart,
                                                 size_t idListEnd) {
    return tryExtractIdListLocalPath(buf, idListStart, idListEnd, /*allowFileLeaf=*/false);
}

inline bool isSafeLocalDrivePathNoNetwork(const std::wstring& path) noexcept {
    if (path.size() < 3) return false;
    if (path[0] == L'\\' && path[1] == L'\\') return false;
    if (!std::iswalpha(path[0]) || path[1] != L':' || (path[2] != L'\\' && path[2] != L'/')) return false;
    const wchar_t driveRoot[4] = {path[0], L':', L'\\', L'\0'};
    const UINT driveType = GetDriveTypeW(driveRoot);
    return driveType != DRIVE_REMOTE && driveType != DRIVE_NO_ROOT_DIR && driveType != DRIVE_UNKNOWN;
}

inline bool parseLocalLnkDirectoryTarget(const std::wstring& cleanLnk, std::wstring& outTargetDir) {
    outTargetDir.clear();
    if (cleanLnk.size() < 5) return false;
    const std::wstring ext = std::filesystem::path(cleanLnk).extension().wstring();
    if (_wcsicmp(ext.c_str(), L".lnk") != 0) return false;

    HANDLE hFile = CreateFileW(
        cleanLnk.c_str(),
        GENERIC_READ,
        FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE,
        nullptr,
        OPEN_EXISTING,
        FILE_ATTRIBUTE_NORMAL | FILE_FLAG_SEQUENTIAL_SCAN,
        nullptr);
    if (hFile == INVALID_HANDLE_VALUE) return false;

    LARGE_INTEGER fileSize{};
    const BOOL gotSize = GetFileSizeEx(hFile, &fileSize);
    if (!gotSize ||
        fileSize.QuadPart < static_cast<LONGLONG>(kLnkHeaderSize) ||
        static_cast<uint64_t>(fileSize.QuadPart) > kMaxLnkFileBytes) {
        CloseHandle(hFile);
        return false;
    }

    std::vector<uint8_t> buf(static_cast<size_t>(fileSize.QuadPart));
    DWORD bytesRead = 0;
    const BOOL readOk = ReadFile(hFile, buf.data(), static_cast<DWORD>(buf.size()), &bytesRead, nullptr);
    CloseHandle(hFile);
    if (!readOk || bytesRead < kLnkHeaderSize) return false;
    buf.resize(bytesRead);

    // 1. 校验 MS-SHLLINK 魔数 (0x4C) 与 CLSID ({00021401-0000-0000-C000-000000000046})
    uint32_t headerSize = 0;
    if (!readU32Le(buf, 0u, headerSize) || headerSize != kLnkHeaderSize) return false;
    if (std::memcmp(buf.data() + 4u, kLnkClsidBytes, sizeof(kLnkClsidBytes)) != 0) return false;

    uint32_t linkFlags = 0;
    if (!readU32Le(buf, 20u, linkFlags)) return false;
    if ((linkFlags & kLinkFlagHasArguments) != 0) return false;

    size_t offset = kLnkHeaderSize;
    size_t idListStart = 0;
    size_t idListEnd = 0;
    std::wstring linkInfoCandidate;
    std::wstring relativeCandidate;
    std::wstring envCandidate;
    bool networkOnlyLinkInfo = false;

    // 2. LinkTargetIDList
    if ((linkFlags & kLinkFlagHasLinkTargetIdList) != 0) {
        uint16_t idListSize = 0;
        if (!readU16Le(buf, offset, idListSize)) return false;
        offset += sizeof(uint16_t);
        if (idListSize > buf.size() - offset) return false;
        idListStart = offset;
        idListEnd = offset + idListSize;
        offset = idListEnd;
    }

    // 3. LinkInfo（优先 Unicode LocalBasePath + CommonPathSuffix，回退 ANSI）
    if ((linkFlags & kLinkFlagHasLinkInfo) != 0) {
        uint32_t linkInfoSize = 0;
        if (!readU32Le(buf, offset, linkInfoSize) ||
            linkInfoSize < kLinkInfoMinHeaderSize ||
            linkInfoSize > buf.size() - offset) {
            return false;
        }
        const size_t infoStart = offset;
        const size_t infoEnd = offset + linkInfoSize;

        uint32_t linkInfoHeaderSize = 0;
        uint32_t linkInfoFlags = 0;
        if (readU32Le(buf, infoStart + 4u, linkInfoHeaderSize) &&
            readU32Le(buf, infoStart + 8u, linkInfoFlags) &&
            linkInfoHeaderSize >= kLinkInfoMinHeaderSize &&
            linkInfoHeaderSize <= linkInfoSize) {
            const bool hasLocalBase = (linkInfoFlags & kLinkInfoFlagVolumeIdAndLocalBasePath) != 0;
            const bool hasNetworkLink = (linkInfoFlags & kLinkInfoFlagCommonNetworkRelativeLink) != 0;
            if (!hasLocalBase && hasNetworkLink) networkOnlyLinkInfo = true;
            if (hasLocalBase && (linkFlags & kLinkFlagForceNoLinkInfo) == 0) {
                std::wstring localBaseW;
                std::wstring commonSuffixW;
                if (linkInfoHeaderSize >= kLinkInfoUnicodeHeaderSize) {
                    uint32_t localBaseOffU = 0, suffixOffU = 0;
                    if (readU32Le(buf, infoStart + 28u, localBaseOffU) && localBaseOffU > 0) {
                        localBaseW = readNullTerminatedUtf16Slice(buf, infoStart, infoEnd, localBaseOffU);
                    }
                    if (readU32Le(buf, infoStart + 32u, suffixOffU) && suffixOffU > 0) {
                        commonSuffixW = readNullTerminatedUtf16Slice(buf, infoStart, infoEnd, suffixOffU);
                    }
                }
                if (localBaseW.empty()) {
                    uint32_t localBaseOffA = 0, suffixOffA = 0;
                    if (readU32Le(buf, infoStart + 16u, localBaseOffA) && localBaseOffA > 0) {
                        localBaseW = readNullTerminatedAnsiSlice(buf, infoStart, infoEnd, localBaseOffA);
                    }
                    if (readU32Le(buf, infoStart + 24u, suffixOffA) && suffixOffA > 0) {
                        commonSuffixW = readNullTerminatedAnsiSlice(buf, infoStart, infoEnd, suffixOffA);
                    }
                }
                linkInfoCandidate = combineLinkInfoPath(localBaseW, commonSuffixW);
            }
        }
        offset = infoEnd;
    }

    if (networkOnlyLinkInfo) return false;

    // 4. StringData（提取 RelativePath）
    const bool isUnicodeStrings = (linkFlags & kLinkFlagIsUnicode) != 0;
    auto readStringDataEntry = [&](std::wstring& outStr) -> bool {
        uint16_t charCount = 0;
        if (!readU16Le(buf, offset, charCount)) return false;
        offset += sizeof(uint16_t);
        const size_t byteLen = static_cast<size_t>(charCount) * (isUnicodeStrings ? sizeof(uint16_t) : 1u);
        if (byteLen > buf.size() - offset) return false;
        if (charCount > 0) {
            if (isUnicodeStrings) {
                outStr.resize(charCount);
                std::memcpy(outStr.data(), buf.data() + offset, byteLen);
            } else {
                outStr = ansiBytesToWstring(reinterpret_cast<const char*>(buf.data() + offset), byteLen);
            }
        } else {
            outStr.clear();
        }
        offset += byteLen;
        return true;
    };

    bool stringSectionValid = true;
    std::wstring dummyStr;
    if (stringSectionValid && (linkFlags & kLinkFlagHasName) != 0) {
        stringSectionValid = readStringDataEntry(dummyStr);
    }
    if (stringSectionValid && (linkFlags & kLinkFlagHasRelativePath) != 0) {
        std::wstring relPath;
        if (readStringDataEntry(relPath)) {
            if (!relPath.empty()) {
                const std::filesystem::path lnkParent = std::filesystem::path(cleanLnk).parent_path();
                if (!lnkParent.empty()) {
                    relativeCandidate = (lnkParent / relPath).lexically_normal().wstring();
                }
            }
        } else {
            stringSectionValid = false;
        }
    }
    if (stringSectionValid && (linkFlags & kLinkFlagHasWorkingDir) != 0) {
        stringSectionValid = readStringDataEntry(dummyStr);
    }
    if (stringSectionValid && (linkFlags & kLinkFlagHasIconLocation) != 0) {
        stringSectionValid = readStringDataEntry(dummyStr);
    }

    // 5. ExtraData (EnvironmentVariableDataBlock)
    if (stringSectionValid) {
        while (buf.size() - offset >= sizeof(uint32_t)) {
            uint32_t blockSize = 0;
            if (!readU32Le(buf, offset, blockSize) || blockSize < 4u || blockSize > buf.size() - offset) break;
            if (blockSize >= 8u) {
                uint32_t blockSig = 0;
                if (readU32Le(buf, offset + 4u, blockSig) &&
                    blockSig == kExtraBlockSignatureEnvVar &&
                    blockSize >= kExtraEnvVarBlockMinSize) {
                    const size_t uniEnd = offset + kExtraEnvVarUnicodeOffset +
                                          kExtraEnvVarUnicodeChars * sizeof(uint16_t);
                    std::wstring rawEnv = readNullTerminatedUtf16Slice(buf, offset, uniEnd, kExtraEnvVarUnicodeOffset);
                    if (!rawEnv.empty()) {
                        wchar_t expanded[MAX_PATH * 4]{};
                        const DWORD expLen = ExpandEnvironmentStringsW(
                            rawEnv.c_str(), expanded, static_cast<DWORD>(std::size(expanded)));
                        envCandidate = (expLen > 0 && expLen < std::size(expanded))
                            ? std::wstring(expanded)
                            : std::move(rawEnv);
                    }
                }
            }
            offset += blockSize;
        }
    }

    auto tryAcceptCandidate = [&](const std::wstring& rawCandidate) -> bool {
        if (rawCandidate.empty()) return false;
        const std::wstring normalized = FileManagerLauncher::normalizeTargetPath(rawCandidate);
        if (!isSafeLocalDrivePathNoNetwork(normalized)) return false;
        const DWORD attrs = GetFileAttributesW(normalized.c_str());
        if (attrs != INVALID_FILE_ATTRIBUTES && (attrs & FILE_ATTRIBUTE_DIRECTORY) != 0) {
            outTargetDir = normalized;
            return true;
        }
        return false;
    };

    if (tryAcceptCandidate(linkInfoCandidate)) return true;
    if (tryAcceptCandidate(envCandidate)) return true;
    if (idListEnd > idListStart) {
        if (tryAcceptCandidate(tryExtractIdListLocalDirPath(buf, idListStart, idListEnd))) return true;
    }
    if (tryAcceptCandidate(relativeCandidate)) return true;
    return false;
}

inline std::wstring expandEnvVarsW(const std::wstring& raw) {
    if (raw.empty()) return {};
    if (raw.find(L'%') == std::wstring::npos) return raw;
    wchar_t expanded[MAX_PATH * 4]{};
    const DWORD expLen = ExpandEnvironmentStringsW(
        raw.c_str(), expanded, static_cast<DWORD>(std::size(expanded)));
    if (expLen > 0 && expLen < std::size(expanded)) {
        return std::wstring(expanded);
    }
    return raw;
}

/// 纯内存二进制解析 MS-SHLLINK (.lnk) 的图标路径、图标索引与本地目标路径（支持带参数的快捷方式，零 COM）
inline bool parseLocalLnkIconHintFromBytes(const std::vector<uint8_t>& buf,
                                           const std::wstring& lnkParentDir,
                                           LnkIconHint& outHint,
                                           bool checkFilesystem = true) {
    outHint = LnkIconHint{};
    if (buf.size() < kLnkHeaderSize) return false;

    uint32_t headerSize = 0;
    if (!readU32Le(buf, 0u, headerSize) || headerSize != kLnkHeaderSize) return false;
    if (std::memcmp(buf.data() + 4u, kLnkClsidBytes, sizeof(kLnkClsidBytes)) != 0) return false;

    uint32_t linkFlags = 0;
    if (!readU32Le(buf, 20u, linkFlags)) return false;

    uint32_t iconIndexRaw = 0;
    if (readU32Le(buf, kLnkHeaderIconIndexOffset, iconIndexRaw)) {
        outHint.iconIndex = static_cast<int>(static_cast<int32_t>(iconIndexRaw));
    }

    size_t offset = kLnkHeaderSize;
    size_t idListStart = 0;
    size_t idListEnd = 0;
    std::wstring linkInfoCandidate;
    std::wstring relativeCandidate;
    std::wstring iconLocationCandidate;
    std::wstring envTargetCandidate;
    std::wstring envIconCandidate;
    bool networkOnlyLinkInfo = false;

    // 1. LinkTargetIDList
    if ((linkFlags & kLinkFlagHasLinkTargetIdList) != 0) {
        uint16_t idListSize = 0;
        if (!readU16Le(buf, offset, idListSize)) return false;
        offset += sizeof(uint16_t);
        if (idListSize > buf.size() - offset) return false;
        idListStart = offset;
        idListEnd = offset + idListSize;
        offset = idListEnd;
    }

    // 2. LinkInfo
    if ((linkFlags & kLinkFlagHasLinkInfo) != 0) {
        uint32_t linkInfoSize = 0;
        if (!readU32Le(buf, offset, linkInfoSize) ||
            linkInfoSize < kLinkInfoMinHeaderSize ||
            linkInfoSize > buf.size() - offset) {
            return false;
        }
        const size_t infoStart = offset;
        const size_t infoEnd = offset + linkInfoSize;

        uint32_t linkInfoHeaderSize = 0;
        uint32_t linkInfoFlags = 0;
        if (readU32Le(buf, infoStart + 4u, linkInfoHeaderSize) &&
            readU32Le(buf, infoStart + 8u, linkInfoFlags) &&
            linkInfoHeaderSize >= kLinkInfoMinHeaderSize &&
            linkInfoHeaderSize <= linkInfoSize) {
            const bool hasLocalBase = (linkInfoFlags & kLinkInfoFlagVolumeIdAndLocalBasePath) != 0;
            const bool hasNetworkLink = (linkInfoFlags & kLinkInfoFlagCommonNetworkRelativeLink) != 0;
            if (!hasLocalBase && hasNetworkLink) networkOnlyLinkInfo = true;
            if (hasLocalBase && (linkFlags & kLinkFlagForceNoLinkInfo) == 0) {
                std::wstring localBaseW;
                std::wstring commonSuffixW;
                if (linkInfoHeaderSize >= kLinkInfoUnicodeHeaderSize) {
                    uint32_t localBaseOffU = 0, suffixOffU = 0;
                    if (readU32Le(buf, infoStart + 28u, localBaseOffU) && localBaseOffU > 0) {
                        localBaseW = readNullTerminatedUtf16Slice(buf, infoStart, infoEnd, localBaseOffU);
                    }
                    if (readU32Le(buf, infoStart + 32u, suffixOffU) && suffixOffU > 0) {
                        commonSuffixW = readNullTerminatedUtf16Slice(buf, infoStart, infoEnd, suffixOffU);
                    }
                }
                if (localBaseW.empty()) {
                    uint32_t localBaseOffA = 0, suffixOffA = 0;
                    if (readU32Le(buf, infoStart + 16u, localBaseOffA) && localBaseOffA > 0) {
                        localBaseW = readNullTerminatedAnsiSlice(buf, infoStart, infoEnd, localBaseOffA);
                    }
                    if (readU32Le(buf, infoStart + 24u, suffixOffA) && suffixOffA > 0) {
                        commonSuffixW = readNullTerminatedAnsiSlice(buf, infoStart, infoEnd, suffixOffA);
                    }
                }
                linkInfoCandidate = combineLinkInfoPath(localBaseW, commonSuffixW);
            }
        }
        offset = infoEnd;
    }

    // 3. StringData（严格按 MS-SHLLINK 顺序读取：Name -> RelativePath -> WorkingDir -> Arguments -> IconLocation）
    const bool isUnicodeStrings = (linkFlags & kLinkFlagIsUnicode) != 0;
    auto readStringDataEntry = [&](std::wstring& outStr) -> bool {
        uint16_t charCount = 0;
        if (!readU16Le(buf, offset, charCount)) return false;
        offset += sizeof(uint16_t);
        const size_t byteLen = static_cast<size_t>(charCount) * (isUnicodeStrings ? sizeof(uint16_t) : 1u);
        if (byteLen > buf.size() - offset) return false;
        if (charCount > 0) {
            if (isUnicodeStrings) {
                outStr.resize(charCount);
                std::memcpy(outStr.data(), buf.data() + offset, byteLen);
            } else {
                outStr = ansiBytesToWstring(reinterpret_cast<const char*>(buf.data() + offset), byteLen);
            }
        } else {
            outStr.clear();
        }
        offset += byteLen;
        return true;
    };

    bool stringSectionValid = true;
    std::wstring dummyStr;
    if (stringSectionValid && (linkFlags & kLinkFlagHasName) != 0) {
        stringSectionValid = readStringDataEntry(dummyStr);
    }
    if (stringSectionValid && (linkFlags & kLinkFlagHasRelativePath) != 0) {
        std::wstring relPath;
        if (readStringDataEntry(relPath)) {
            if (!relPath.empty() && !lnkParentDir.empty()) {
                relativeCandidate = (std::filesystem::path(lnkParentDir) / relPath).lexically_normal().wstring();
            }
        } else {
            stringSectionValid = false;
        }
    }
    if (stringSectionValid && (linkFlags & kLinkFlagHasWorkingDir) != 0) {
        stringSectionValid = readStringDataEntry(dummyStr);
    }
    if (stringSectionValid && (linkFlags & kLinkFlagHasArguments) != 0) {
        stringSectionValid = readStringDataEntry(dummyStr);
    }
    if (stringSectionValid && (linkFlags & kLinkFlagHasIconLocation) != 0) {
        stringSectionValid = readStringDataEntry(iconLocationCandidate);
    }

    // 4. ExtraData（EnvironmentVariableDataBlock & IconEnvironmentDataBlock）
    if (stringSectionValid) {
        while (buf.size() - offset >= sizeof(uint32_t)) {
            uint32_t blockSize = 0;
            if (!readU32Le(buf, offset, blockSize) || blockSize < 4u || blockSize > buf.size() - offset) break;
            if (blockSize >= 8u) {
                uint32_t blockSig = 0;
                if (readU32Le(buf, offset + 4u, blockSig) && blockSize >= kExtraEnvVarBlockMinSize) {
                    if (blockSig == kExtraBlockSignatureEnvVar || blockSig == kExtraBlockSignatureIconEnv) {
                        const size_t uniEnd = offset + kExtraEnvVarUnicodeOffset +
                                              kExtraEnvVarUnicodeChars * sizeof(uint16_t);
                        std::wstring rawEnv = readNullTerminatedUtf16Slice(buf, offset, uniEnd, kExtraEnvVarUnicodeOffset);
                        if (!rawEnv.empty()) {
                            std::wstring expanded = expandEnvVarsW(rawEnv);
                            if (blockSig == kExtraBlockSignatureEnvVar) {
                                envTargetCandidate = std::move(expanded);
                            } else {
                                envIconCandidate = std::move(expanded);
                            }
                        }
                    }
                }
            }
            offset += blockSize;
        }
    }

    auto resolveCandidatePath = [&](const std::wstring& rawCandidate) -> std::wstring {
        if (rawCandidate.empty()) return {};
        std::wstring expanded = expandEnvVarsW(rawCandidate);
        if (expanded.size() >= 2 && expanded.front() == L'"' && expanded.back() == L'"') {
            expanded = expanded.substr(1, expanded.size() - 2);
        }
        std::wstring normalized = FileManagerLauncher::normalizeTargetPath(expanded);
        if (normalized.size() >= 2 && normalized[0] == L'\\' && normalized[1] == L'\\') {
            return {};
        }
        if (checkFilesystem) {
            if (!isSafeLocalDrivePathNoNetwork(normalized)) {
                // 允许诸如 "shell32.dll" 等系统目录相对图标模块名，通过 SearchPathW 本地快速定位
                if (normalized.find(L'\\') == std::wstring::npos &&
                    normalized.find(L'/') == std::wstring::npos &&
                    normalized.find(L':') == std::wstring::npos) {
                    wchar_t foundBuf[MAX_PATH * 2]{};
                    const DWORD foundLen = SearchPathW(
                        nullptr, normalized.c_str(), nullptr,
                        static_cast<DWORD>(std::size(foundBuf)), foundBuf, nullptr);
                    if (foundLen > 0 && foundLen < std::size(foundBuf)) {
                        normalized.assign(foundBuf, foundLen);
                    }
                }
                if (!isSafeLocalDrivePathNoNetwork(normalized)) return {};
            }
        }
        return normalized;
    };

    auto tryAcceptIconLocation = [&](const std::wstring& raw) -> bool {
        const std::wstring resolved = resolveCandidatePath(raw);
        if (resolved.empty()) return false;
        if (checkFilesystem) {
            const DWORD attrs = GetFileAttributesW(resolved.c_str());
            if (attrs == INVALID_FILE_ATTRIBUTES || (attrs & FILE_ATTRIBUTE_DIRECTORY) != 0) {
                return false;
            }
        }
        outHint.iconLocation = resolved;
        return true;
    };

    (void)(tryAcceptIconLocation(envIconCandidate) || tryAcceptIconLocation(iconLocationCandidate));

    if (!networkOnlyLinkInfo) {
        auto tryAcceptTarget = [&](const std::wstring& raw) -> bool {
            const std::wstring resolved = resolveCandidatePath(raw);
            if (resolved.empty()) return false;
            if (checkFilesystem) {
                const DWORD attrs = GetFileAttributesW(resolved.c_str());
                if (attrs == INVALID_FILE_ATTRIBUTES) return false;
                outHint.targetIsDirectory = (attrs & FILE_ATTRIBUTE_DIRECTORY) != 0;
            }
            outHint.targetPath = resolved;
            return true;
        };

        if (!tryAcceptTarget(linkInfoCandidate) &&
            !tryAcceptTarget(envTargetCandidate)) {
            bool idAccepted = false;
            if (idListEnd > idListStart) {
                idAccepted = tryAcceptTarget(
                    tryExtractIdListLocalPath(buf, idListStart, idListEnd, /*allowFileLeaf=*/true));
            }
            if (!idAccepted) {
                (void)tryAcceptTarget(relativeCandidate);
            }
        }
    }

    return !outHint.iconLocation.empty() || !outHint.targetPath.empty();
}

/// 纯只读二进制解析磁盘上的 MS-SHLLINK (.lnk) 快捷方式图标位置与本地目标（零 COM / 零第三方 Shell 扩展）
inline bool parseLocalLnkIconHint(const std::wstring& cleanLnk, LnkIconHint& outHint) {
    outHint = LnkIconHint{};
    if (cleanLnk.size() < 5) return false;
    const std::wstring ext = std::filesystem::path(cleanLnk).extension().wstring();
    if (_wcsicmp(ext.c_str(), L".lnk") != 0) return false;

    HANDLE hFile = CreateFileW(
        cleanLnk.c_str(),
        GENERIC_READ,
        FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE,
        nullptr,
        OPEN_EXISTING,
        FILE_ATTRIBUTE_NORMAL | FILE_FLAG_SEQUENTIAL_SCAN,
        nullptr);
    if (hFile == INVALID_HANDLE_VALUE) return false;

    LARGE_INTEGER fileSize{};
    const BOOL gotSize = GetFileSizeEx(hFile, &fileSize);
    if (!gotSize ||
        fileSize.QuadPart < static_cast<LONGLONG>(kLnkHeaderSize) ||
        static_cast<uint64_t>(fileSize.QuadPart) > kMaxLnkFileBytes) {
        CloseHandle(hFile);
        return false;
    }

    std::vector<uint8_t> buf(static_cast<size_t>(fileSize.QuadPart));
    DWORD bytesRead = 0;
    const BOOL readOk = ReadFile(hFile, buf.data(), static_cast<DWORD>(buf.size()), &bytesRead, nullptr);
    CloseHandle(hFile);
    if (!readOk || bytesRead < kLnkHeaderSize) return false;
    buf.resize(bytesRead);

    const std::wstring parentDir = std::filesystem::path(cleanLnk).parent_path().wstring();
    return parseLocalLnkIconHintFromBytes(buf, parentDir, outHint, /*checkFilesystem=*/true);
}

}  // namespace tools3000::core::lnk_detail

#endif  // TOOLS3000_CORE_UTILS_LNKBINARYPARSER_H

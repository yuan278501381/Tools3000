#include "core/utils/OfficeAndPdfPreview.h"
#include "core/utils/UiThreadJoin.h"
#include "core/utils/WinUtils.h"

#ifndef WIN32_LEAN_AND_MEAN
#define WIN32_LEAN_AND_MEAN
#endif
#include <windows.h>
#include <wincrypt.h>
#include <ole2.h>
#include <filter.h>
#include <filterr.h>
#include <zlib.h>

#include <winrt/Windows.Foundation.h>
#include <winrt/Windows.Data.Pdf.h>
#include <winrt/Windows.Storage.Streams.h>
#include <winrt/Windows.UI.h>

#include <algorithm>
#include <cctype>
#include <cmath>
#include <cstdint>
#include <cstdio>
#include <cstring>
#include <map>
#include <mutex>
#include <string>
#include <string_view>
#include <thread>
#include <unordered_map>
#include <unordered_set>
#include <utility>
#include <vector>

namespace tools3000::core {

namespace {

constexpr uint64_t kMaxPreviewArchiveBytes = 128ULL * 1024ULL * 1024ULL; // 128 MB
constexpr size_t kMaxSingleEntryUncompressedBytes = 24ULL * 1024ULL * 1024ULL; // 24 MB
constexpr uint8_t kOle2Signature[8] = {0xD0, 0xCF, 0x11, 0xE0, 0xA1, 0xB1, 0x1A, 0xE1};

#pragma pack(push, 1)
struct ZipEocdRecord {
    uint32_t signature; // 0x06054b50
    uint16_t diskNumber;
    uint16_t cdDiskNumber;
    uint16_t numEntriesThisDisk;
    uint16_t totalEntries;
    uint32_t cdSize;
    uint32_t cdOffset;
    uint16_t commentLength;
};

struct Zip64EocdLocator {
    uint32_t signature; // 0x07064b50
    uint32_t eocd64DiskNumber;
    uint64_t eocd64Offset;
    uint32_t totalDisks;
};

struct Zip64EocdRecord {
    uint32_t signature; // 0x06064b50
    uint64_t recordSize;
    uint16_t versionMadeBy;
    uint16_t versionNeeded;
    uint32_t diskNumber;
    uint32_t cdDiskNumber;
    uint64_t numEntriesThisDisk;
    uint64_t totalEntries;
    uint64_t cdSize;
    uint64_t cdOffset;
};

struct ZipCdFileHeader {
    uint32_t signature; // 0x02014b50
    uint16_t versionMadeBy;
    uint16_t versionNeeded;
    uint16_t bitFlag;
    uint16_t compressionMethod;
    uint16_t lastModTime;
    uint16_t lastModDate;
    uint32_t crc32;
    uint32_t compressedSize;
    uint32_t uncompressedSize;
    uint16_t filenameLength;
    uint16_t extraFieldLength;
    uint16_t commentLength;
    uint16_t diskNumberStart;
    uint16_t internalFileAttr;
    uint32_t externalFileAttr;
    uint32_t localHeaderOffset;
};

struct ZipLocalFileHeader {
    uint32_t signature; // 0x04034b50
    uint16_t versionNeeded;
    uint16_t bitFlag;
    uint16_t compressionMethod;
    uint16_t lastModTime;
    uint16_t lastModDate;
    uint32_t crc32;
    uint32_t compressedSize;
    uint32_t uncompressedSize;
    uint16_t filenameLength;
    uint16_t extraFieldLength;
};
#pragma pack(pop)

bool readFileBytesZeroLock(const std::wstring& filePath, uint64_t maxBytes, std::vector<uint8_t>& outBytes) {
    outBytes.clear();
    HANDLE hFile = CreateFileW(
        filePath.c_str(),
        GENERIC_READ,
        FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE,
        nullptr,
        OPEN_EXISTING,
        FILE_FLAG_SEQUENTIAL_SCAN,
        nullptr);
    if (hFile == INVALID_HANDLE_VALUE) {
        return false;
    }

    LARGE_INTEGER fileSize{};
    if (!GetFileSizeEx(hFile, &fileSize) || fileSize.QuadPart <= 0 ||
        static_cast<uint64_t>(fileSize.QuadPart) > maxBytes) {
        CloseHandle(hFile);
        return false;
    }

    const size_t totalSize = static_cast<size_t>(fileSize.QuadPart);
    outBytes.resize(totalSize);
    size_t offset = 0;
    while (offset < totalSize) {
        const DWORD chunk = static_cast<DWORD>((std::min<size_t>)(totalSize - offset, 1024 * 1024));
        DWORD bytesRead = 0;
        if (!ReadFile(hFile, outBytes.data() + offset, chunk, &bytesRead, nullptr) || bytesRead == 0) {
            break;
        }
        offset += bytesRead;
    }
    CloseHandle(hFile);
    if (offset == 0) {
        outBytes.clear();
        return false;
    }
    outBytes.resize(offset);
    return true;
}

std::string normalizeZipEntryPath(std::string_view rawPath) {
    std::string out;
    out.reserve(rawPath.size());
    for (char c : rawPath) {
        char norm = (c == '\\') ? '/' : c;
        if (norm == '/' && out.empty()) {
            continue;
        }
        out.push_back(norm);
    }
    return out;
}

class MemoryZipReader {
public:
    struct EntryMeta {
        std::string name;
        uint16_t compressionMethod = 0;
        uint16_t bitFlag = 0;
        uint64_t compressedSize = 0;
        uint64_t uncompressedSize = 0;
        uint64_t localHeaderOffset = 0;
    };

    bool open(const std::vector<uint8_t>& buffer) {
        m_data = buffer.data();
        m_size = buffer.size();
        m_entries.clear();
        m_indexByLowerName.clear();

        if (!m_data || m_size < sizeof(ZipEocdRecord)) {
            return false;
        }

        const size_t maxBackScan = (std::min<size_t>)(m_size, 65535 + sizeof(ZipEocdRecord));
        const size_t scanMin = m_size - maxBackScan;
        size_t eocdPos = std::string::npos;
        size_t fallbackEocdPos = std::string::npos;
        for (size_t pos = m_size - sizeof(ZipEocdRecord); ; --pos) {
            uint32_t sig = 0;
            std::memcpy(&sig, m_data + pos, sizeof(sig));
            if (sig == 0x06054b50u) {
                ZipEocdRecord cand{};
                std::memcpy(&cand, m_data + pos, sizeof(cand));
                if (pos + sizeof(ZipEocdRecord) + cand.commentLength == m_size) {
                    eocdPos = pos;
                    break;
                }
                if (fallbackEocdPos == std::string::npos) {
                    fallbackEocdPos = pos;
                }
            }
            if (pos <= scanMin) {
                break;
            }
        }
        if (eocdPos == std::string::npos) {
            eocdPos = fallbackEocdPos;
        }
        if (eocdPos == std::string::npos) {
            return false;
        }

        ZipEocdRecord eocd{};
        std::memcpy(&eocd, m_data + eocdPos, sizeof(eocd));
        uint64_t cdOffset = eocd.cdOffset;
        uint64_t cdSize = eocd.cdSize;
        const bool eocdHasZip64Sentinel =
            (eocd.cdOffset == 0xFFFFFFFFu || eocd.cdSize == 0xFFFFFFFFu ||
             eocd.totalEntries == 0xFFFFu || eocd.numEntriesThisDisk == 0xFFFFu);
        if (eocdPos >= sizeof(Zip64EocdLocator)) {
            Zip64EocdLocator loc{};
            std::memcpy(&loc, m_data + eocdPos - sizeof(Zip64EocdLocator), sizeof(loc));
            if (loc.signature == 0x07064b50u &&
                loc.eocd64Offset <= m_size &&
                m_size - loc.eocd64Offset >= sizeof(Zip64EocdRecord)) {
                Zip64EocdRecord z64{};
                std::memcpy(&z64, m_data + loc.eocd64Offset, sizeof(z64));
                if (z64.signature == 0x06064b50u) {
                    if (eocdHasZip64Sentinel || eocd.cdOffset == 0xFFFFFFFFu) {
                        cdOffset = z64.cdOffset;
                    }
                    if (eocdHasZip64Sentinel || eocd.cdSize == 0xFFFFFFFFu) {
                        cdSize = z64.cdSize;
                    }
                }
            }
        }
        if (cdOffset > m_size || cdSize > m_size - cdOffset) {
            return false;
        }

        size_t cursor = static_cast<size_t>(cdOffset);
        const size_t cdEnd = static_cast<size_t>(cdOffset + cdSize);
        while (cursor + sizeof(ZipCdFileHeader) <= cdEnd) {
            ZipCdFileHeader cd{};
            std::memcpy(&cd, m_data + cursor, sizeof(cd));
            if (cd.signature != 0x02014b50u) {
                break;
            }
            const size_t headerTotal =
                sizeof(ZipCdFileHeader) + cd.filenameLength + cd.extraFieldLength + cd.commentLength;
            if (headerTotal > cdEnd - cursor) {
                break;
            }

            uint64_t compSize = cd.compressedSize;
            uint64_t uncompSize = cd.uncompressedSize;
            uint64_t localOff = cd.localHeaderOffset;
            if (cd.extraFieldLength >= 4 &&
                (uncompSize == 0xFFFFFFFFu || compSize == 0xFFFFFFFFu || localOff == 0xFFFFFFFFu)) {
                const uint8_t* exBase = m_data + cursor + sizeof(ZipCdFileHeader) + cd.filenameLength;
                size_t exOff = 0;
                while (exOff + 4 <= cd.extraFieldLength) {
                    uint16_t headerId = 0;
                    uint16_t dataSize = 0;
                    std::memcpy(&headerId, exBase + exOff, sizeof(headerId));
                    std::memcpy(&dataSize, exBase + exOff + 2, sizeof(dataSize));
                    exOff += 4;
                    if (dataSize > cd.extraFieldLength - exOff) {
                        break;
                    }
                    if (headerId == 0x0001u) {
                        const uint8_t* p = exBase + exOff;
                        const uint8_t* end = p + dataSize;
                        if (cd.uncompressedSize == 0xFFFFFFFFu && end - p >= 8) {
                            std::memcpy(&uncompSize, p, 8);
                            p += 8;
                        }
                        if (cd.compressedSize == 0xFFFFFFFFu && end - p >= 8) {
                            std::memcpy(&compSize, p, 8);
                            p += 8;
                        }
                        if (cd.localHeaderOffset == 0xFFFFFFFFu && end - p >= 8) {
                            std::memcpy(&localOff, p, 8);
                            p += 8;
                        }
                        break;
                    }
                    exOff += dataSize;
                }
            }

            std::string_view rawName(
                reinterpret_cast<const char*>(m_data + cursor + sizeof(ZipCdFileHeader)),
                cd.filenameLength);
            EntryMeta meta;
            meta.name = normalizeZipEntryPath(rawName);
            meta.compressionMethod = cd.compressionMethod;
            meta.bitFlag = cd.bitFlag;
            meta.compressedSize = compSize;
            meta.uncompressedSize = uncompSize;
            meta.localHeaderOffset = localOff;

            std::string lowerName = WinUtils::toLower(meta.name);
            m_indexByLowerName[lowerName] = m_entries.size();
            m_entries.push_back(std::move(meta));
            cursor += headerTotal;
        }

        return !m_entries.empty();
    }

    const std::vector<EntryMeta>& entries() const noexcept { return m_entries; }

    bool hasEntry(std::string_view path) const {
        const std::string key = WinUtils::toLower(normalizeZipEntryPath(path));
        return m_indexByLowerName.find(key) != m_indexByLowerName.end();
    }

    bool extractTextEntry(std::string_view path, std::string& outUtf8, size_t maxOutBytes = kMaxSingleEntryUncompressedBytes) const {
        outUtf8.clear();
        const std::string key = WinUtils::toLower(normalizeZipEntryPath(path));
        auto it = m_indexByLowerName.find(key);
        if (it == m_indexByLowerName.end()) {
            return false;
        }
        const EntryMeta& meta = m_entries[it->second];
        if ((meta.bitFlag & 0x0001u) != 0) {
            return false; // Encrypted ZIP entry
        }
        if (meta.localHeaderOffset > m_size || m_size - meta.localHeaderOffset < sizeof(ZipLocalFileHeader)) {
            return false;
        }

        ZipLocalFileHeader local{};
        std::memcpy(&local, m_data + meta.localHeaderOffset, sizeof(local));
        if (local.signature != 0x04034b50u) {
            return false;
        }

        const uint64_t localHdrTotal =
            static_cast<uint64_t>(sizeof(ZipLocalFileHeader)) +
            local.filenameLength +
            local.extraFieldLength;
        if (localHdrTotal > m_size - meta.localHeaderOffset) {
            return false;
        }
        const uint64_t dataStart = meta.localHeaderOffset + localHdrTotal;
        if (meta.compressedSize > m_size - dataStart) {
            return false;
        }

        const uint8_t* compPtr = m_data + dataStart;
        if (meta.compressionMethod == 0) {
            const size_t copyLen = static_cast<size_t>((std::min<uint64_t>)(meta.compressedSize, maxOutBytes));
            outUtf8.assign(reinterpret_cast<const char*>(compPtr), copyLen);
            return true;
        }
        if (meta.compressionMethod != 8 || meta.compressedSize > static_cast<uint64_t>(UINT_MAX)) {
            return false;
        }

        z_stream zs{};
        zs.next_in = const_cast<Bytef*>(reinterpret_cast<const Bytef*>(compPtr));
        zs.avail_in = static_cast<uInt>(meta.compressedSize);
        if (inflateInit2(&zs, -MAX_WBITS) != Z_OK) {
            return false;
        }

        outUtf8.reserve(static_cast<size_t>((std::min<uint64_t>)(
            meta.uncompressedSize ? meta.uncompressedSize : 65536ULL, maxOutBytes)));
        char chunk[32768];
        int ret = Z_OK;
        while (ret == Z_OK && outUtf8.size() < maxOutBytes) {
            zs.next_out = reinterpret_cast<Bytef*>(chunk);
            zs.avail_out = static_cast<uInt>(sizeof(chunk));
            ret = inflate(&zs, Z_NO_FLUSH);
            if (ret != Z_OK && ret != Z_STREAM_END) {
                inflateEnd(&zs);
                return false;
            }
            const size_t have = sizeof(chunk) - zs.avail_out;
            const size_t canAppend = (std::min<size_t>)(have, maxOutBytes - outUtf8.size());
            outUtf8.append(chunk, canAppend);
            if (canAppend < have) {
                break;
            }
        }
        inflateEnd(&zs);
        return true;
    }

    bool extractBinaryEntry(std::string_view path, std::vector<uint8_t>& outBytes, size_t maxOutBytes = 8ULL * 1024ULL * 1024ULL) const {
        outBytes.clear();
        std::string tmp;
        if (!extractTextEntry(path, tmp, maxOutBytes)) {
            return false;
        }
        outBytes.assign(reinterpret_cast<const uint8_t*>(tmp.data()),
                        reinterpret_cast<const uint8_t*>(tmp.data()) + tmp.size());
        return true;
    }

private:
    const uint8_t* m_data = nullptr;
    size_t m_size = 0;
    std::vector<EntryMeta> m_entries;
    std::unordered_map<std::string, size_t> m_indexByLowerName;
};

void appendUnicodeCpAsUtf8(uint32_t cp, std::string& out) {
    if (cp == 0 || cp > 0x10FFFFu || (cp >= 0xD800u && cp <= 0xDFFFu)) {
        return;
    }
    if (cp <= 0x7Fu) {
        out.push_back(static_cast<char>(cp));
    } else if (cp <= 0x7FFu) {
        out.push_back(static_cast<char>(0xC0u | ((cp >> 6) & 0x1Fu)));
        out.push_back(static_cast<char>(0x80u | (cp & 0x3Fu)));
    } else if (cp <= 0xFFFFu) {
        out.push_back(static_cast<char>(0xE0u | ((cp >> 12) & 0x0Fu)));
        out.push_back(static_cast<char>(0x80u | ((cp >> 6) & 0x3Fu)));
        out.push_back(static_cast<char>(0x80u | (cp & 0x3Fu)));
    } else {
        out.push_back(static_cast<char>(0xF0u | ((cp >> 18) & 0x07u)));
        out.push_back(static_cast<char>(0x80u | ((cp >> 12) & 0x3Fu)));
        out.push_back(static_cast<char>(0x80u | ((cp >> 6) & 0x3Fu)));
        out.push_back(static_cast<char>(0x80u | (cp & 0x3Fu)));
    }
}

bool decodeXmlEntityToUtf8(std::string_view entity, std::string& out) {
    if (entity == "lt") { out.push_back('<'); return true; }
    if (entity == "gt") { out.push_back('>'); return true; }
    if (entity == "amp") { out.push_back('&'); return true; }
    if (entity == "quot") { out.push_back('"'); return true; }
    if (entity == "apos") { out.push_back('\''); return true; }
    if (entity == "nbsp") { out.push_back(' '); return true; }
    if (entity.size() >= 2 && entity[0] == '#') {
        uint32_t cp = 0;
        if (entity.size() >= 3 && (entity[1] == 'x' || entity[1] == 'X')) {
            for (size_t i = 2; i < entity.size(); ++i) {
                const char c = entity[i];
                uint32_t nib = 0;
                if (c >= '0' && c <= '9') nib = static_cast<uint32_t>(c - '0');
                else if (c >= 'a' && c <= 'f') nib = static_cast<uint32_t>(c - 'a' + 10);
                else if (c >= 'A' && c <= 'F') nib = static_cast<uint32_t>(c - 'A' + 10);
                else return false;
                cp = (cp << 4) | nib;
                if (cp > 0x10FFFFu) return false;
            }
        } else {
            for (size_t i = 1; i < entity.size(); ++i) {
                const char c = entity[i];
                if (c < '0' || c > '9') return false;
                cp = cp * 10u + static_cast<uint32_t>(c - '0');
                if (cp > 0x10FFFFu) return false;
            }
        }
        if (cp == 0xA0u) cp = 0x20u;
        appendUnicodeCpAsUtf8(cp, out);
        return true;
    }
    return false;
}

void appendXmlDecodedUtf8(std::string_view raw, std::string& out) {
    size_t i = 0;
    while (i < raw.size()) {
        if (raw[i] == '&') {
            const size_t semi = raw.find(';', i + 1);
            if (semi != std::string_view::npos && (semi - (i + 1)) <= 12) {
                if (decodeXmlEntityToUtf8(raw.substr(i + 1, semi - (i + 1)), out)) {
                    i = semi + 1;
                    continue;
                }
            }
        }
        out.push_back(raw[i]);
        ++i;
    }
}

std::string decodeXmlAttrToUtf8(std::string_view raw) {
    std::string out;
    out.reserve(raw.size());
    appendXmlDecodedUtf8(raw, out);
    return out;
}

struct XmlTag {
    std::string fullLower;
    std::string localLower;
    bool isClosing = false;
    bool isSelfClosing = false;
    size_t attrStart = 0;
    size_t closeBracket = std::string_view::npos;
};

bool parseXmlTag(std::string_view xml, size_t ltPos, XmlTag& out) {
    if (ltPos >= xml.size() || xml[ltPos] != '<') return false;
    const size_t closeTag = xml.find('>', ltPos + 1);
    if (closeTag == std::string_view::npos) return false;

    size_t p = ltPos + 1;
    while (p < closeTag && std::isspace(static_cast<unsigned char>(xml[p]))) ++p;
    if (p >= closeTag || xml[p] == '!' || xml[p] == '?') return false;

    out = XmlTag{};
    out.closeBracket = closeTag;
    if (xml[p] == '/') {
        out.isClosing = true;
        ++p;
        while (p < closeTag && std::isspace(static_cast<unsigned char>(xml[p]))) ++p;
    }

    size_t nameEnd = p;
    while (nameEnd < closeTag &&
           !std::isspace(static_cast<unsigned char>(xml[nameEnd])) &&
           xml[nameEnd] != '/' && xml[nameEnd] != '>') {
        ++nameEnd;
    }
    if (nameEnd == p) return false;

    std::string_view fullName = xml.substr(p, nameEnd - p);
    out.fullLower.reserve(fullName.size());
    for (char c : fullName) {
        out.fullLower.push_back(static_cast<char>(std::tolower(static_cast<unsigned char>(c))));
    }
    const size_t colonPos = out.fullLower.rfind(':');
    out.localLower = (colonPos != std::string::npos) ? out.fullLower.substr(colonPos + 1) : out.fullLower;
    out.attrStart = nameEnd;

    size_t back = closeTag;
    while (back > nameEnd && std::isspace(static_cast<unsigned char>(xml[back - 1]))) {
        --back;
    }
    if (!out.isClosing && back > nameEnd && xml[back - 1] == '/') {
        out.isSelfClosing = true;
    }
    return true;
}

bool nextXmlTag(std::string_view xml, size_t& ioPos, XmlTag& outTag, size_t* outLt = nullptr) {
    while (ioPos < xml.size()) {
        const size_t lt = xml.find('<', ioPos);
        if (lt == std::string_view::npos) { ioPos = xml.size(); return false; }
        if (lt + 3 < xml.size() && xml.substr(lt, 4) == "<!--") {
            const size_t cc = xml.find("-->", lt + 4);
            ioPos = (cc != std::string_view::npos) ? (cc + 3) : xml.size();
            continue;
        }
        if (parseXmlTag(xml, lt, outTag)) {
            if (outLt) *outLt = lt;
            ioPos = outTag.closeBracket + 1;
            return true;
        }
        ioPos = lt + 1;
    }
    return false;
}

template <typename Fn>
void forEachXmlAttr(std::string_view xml, size_t attrStart, size_t closeBracket, Fn&& fn) {
    size_t p = attrStart;
    while (p < closeBracket) {
        while (p < closeBracket && (std::isspace(static_cast<unsigned char>(xml[p])) || xml[p] == '/')) ++p;
        if (p >= closeBracket) break;
        const size_t nameStart = p;
        while (p < closeBracket && !std::isspace(static_cast<unsigned char>(xml[p])) &&
               xml[p] != '=' && xml[p] != '/' && xml[p] != '>') ++p;
        std::string_view rawAttr = xml.substr(nameStart, p - nameStart);
        while (p < closeBracket && std::isspace(static_cast<unsigned char>(xml[p]))) ++p;
        if (p >= closeBracket || xml[p] != '=') continue;
        ++p;
        while (p < closeBracket && std::isspace(static_cast<unsigned char>(xml[p]))) ++p;
        if (p >= closeBracket) break;
        std::string_view val;
        if (xml[p] == '"' || xml[p] == '\'') {
            const char quote = xml[p++];
            const size_t endQuote = xml.find(quote, p);
            if (endQuote == std::string_view::npos || endQuote > closeBracket) break;
            val = xml.substr(p, endQuote - p);
            p = endQuote + 1;
        } else {
            const size_t valStart = p;
            while (p < closeBracket && !std::isspace(static_cast<unsigned char>(xml[p])) && xml[p] != '/') ++p;
            val = xml.substr(valStart, p - valStart);
        }
        if (!fn(rawAttr, val)) break;
    }
}

std::string_view getXmlAttr(
    std::string_view xml,
    size_t attrStart,
    size_t closeBracket,
    std::string_view targetAttrLower,
    bool matchLocalName = true) {
    std::string_view found;
    forEachXmlAttr(xml, attrStart, closeBracket, [&](std::string_view rawAttr, std::string_view val) {
        if (matchLocalName) {
            const size_t colon = rawAttr.rfind(':');
            if (colon != std::string_view::npos) rawAttr = rawAttr.substr(colon + 1);
        }
        if (rawAttr.size() == targetAttrLower.size()) {
            bool eq = true;
            for (size_t k = 0; k < rawAttr.size(); ++k) {
                if (std::tolower(static_cast<unsigned char>(rawAttr[k])) != targetAttrLower[k]) { eq = false; break; }
            }
            if (eq) { found = val; return false; }
        }
        return true;
    });
    return found;
}

void extractXlsxTextRuns(std::string_view fragment, std::string& outUtf8) {
    size_t pos = 0;
    bool inT = false;
    int rPhDepth = 0;
    while (pos < fragment.size()) {
        const size_t lt = fragment.find('<', pos);
        if (lt == std::string_view::npos) {
            if (inT && rPhDepth == 0) appendXmlDecodedUtf8(fragment.substr(pos), outUtf8);
            break;
        }
        if (inT && rPhDepth == 0 && lt > pos) appendXmlDecodedUtf8(fragment.substr(pos, lt - pos), outUtf8);
        if (lt + 8 < fragment.size() && fragment.substr(lt, 9) == "<![CDATA[") {
            const size_t cc = fragment.find("]]>", lt + 9);
            if (cc != std::string_view::npos) {
                if (inT && rPhDepth == 0) outUtf8.append(fragment.data() + lt + 9, cc - (lt + 9));
                pos = cc + 3;
                continue;
            }
        }
        if (lt + 3 < fragment.size() && fragment.substr(lt, 4) == "<!--") {
            const size_t cc = fragment.find("-->", lt + 4);
            pos = (cc != std::string_view::npos) ? (cc + 3) : fragment.size();
            continue;
        }
        XmlTag tag{};
        if (!parseXmlTag(fragment, lt, tag)) { pos = lt + 1; continue; }
        if (tag.localLower == "rph") {
            if (tag.isClosing) { if (rPhDepth > 0) --rPhDepth; }
            else if (!tag.isSelfClosing) ++rPhDepth;
        } else if (tag.localLower == "t") {
            if (tag.isClosing) inT = false;
            else if (!tag.isSelfClosing) inT = true;
        }
        pos = tag.closeBracket + 1;
    }
}

size_t findMatchingCloseTag(std::string_view xml, size_t startAfterOpen, std::string_view localTagName, size_t& outAfterClose) {
    int depth = 1;
    size_t scan = startAfterOpen;
    XmlTag t{};
    size_t lt = 0;
    while (nextXmlTag(xml, scan, t, &lt)) {
        if (t.localLower == localTagName) {
            if (t.isClosing) {
                if (--depth == 0) { outAfterClose = scan; return lt; }
            } else if (!t.isSelfClosing) {
                ++depth;
            }
        }
    }
    outAfterClose = xml.size();
    return xml.size();
}

void parseSharedStringsXml(std::string_view xml, std::vector<std::string>& outStrings) {
    size_t pos = 0;
    std::string buf;
    XmlTag tag{};
    while (nextXmlTag(xml, pos, tag)) {
        if (!tag.isClosing && tag.localLower == "si") {
            if (tag.isSelfClosing) { outStrings.emplace_back(); continue; }
            size_t afterSi = xml.size();
            const size_t siClose = findMatchingCloseTag(xml, pos, "si", afterSi);
            buf.clear();
            extractXlsxTextRuns(xml.substr(pos, siClose - pos), buf);
            outStrings.push_back(buf);
            pos = afterSi;
        }
    }
}

bool parseExcelColPrefix(std::string_view cellRef, size_t& outColZeroBased, size_t& outConsumed) noexcept {
    size_t letters = 0, colOneBased = 0;
    while (letters < cellRef.size()) {
        const char c = cellRef[letters];
        if (!((c >= 'A' && c <= 'Z') || (c >= 'a' && c <= 'z'))) break;
        const size_t digit = static_cast<size_t>(std::toupper(static_cast<unsigned char>(c)) - 'A' + 1);
        if (colOneBased > (SIZE_MAX - digit) / 26u) return false;
        colOneBased = colOneBased * 26u + digit;
        ++letters;
    }
    if (letters == 0 || colOneBased == 0) return false;
    outColZeroBased = colOneBased - 1;
    outConsumed = letters;
    return true;
}

bool parseExcelCellColumnIndex(std::string_view cellRef, size_t& outColIndex) noexcept {
    size_t consumed = 0;
    return parseExcelColPrefix(cellRef, outColIndex, consumed);
}

bool parseExcelCellRef(std::string_view cellRef, size_t& outRowZeroBased, size_t& outColZeroBased) noexcept {
    size_t idx = 0;
    if (!parseExcelColPrefix(cellRef, outColZeroBased, idx) || idx >= cellRef.size()) return false;
    size_t rowOneBased = 0, digits = 0;
    while (idx < cellRef.size()) {
        const char c = cellRef[idx++];
        if (c < '0' || c > '9') return false;
        const size_t d = static_cast<size_t>(c - '0');
        if (rowOneBased > (SIZE_MAX - d) / 10u) return false;
        rowOneBased = rowOneBased * 10u + d;
        ++digits;
    }
    if (digits == 0 || rowOneBased == 0) return false;
    outRowZeroBased = rowOneBased - 1;
    return true;
}

enum class XlsxNumberFmtKind : uint8_t { General = 0, Date = 1, DateTime = 2, Time = 3, Percent = 4, CurrencyOrDecimal = 5 };

struct XlsxStyleTable {
    std::vector<XlsxNumberFmtKind> xfKinds;
    std::vector<int> xfDecimals;
};

XlsxNumberFmtKind classifyExcelNumFmt(uint32_t numFmtId, std::string_view formatCode, int& outDecimals) {
    outDecimals = -1;
    if ((numFmtId >= 14 && numFmtId <= 17) || (numFmtId >= 27 && numFmtId <= 31) ||
        numFmtId == 36 || numFmtId == 50 || numFmtId == 57 || numFmtId == 58) return XlsxNumberFmtKind::Date;
    if (numFmtId == 22) return XlsxNumberFmtKind::DateTime;
    if ((numFmtId >= 18 && numFmtId <= 21) || (numFmtId >= 45 && numFmtId <= 47)) return XlsxNumberFmtKind::Time;
    if (numFmtId == 9) { outDecimals = 0; return XlsxNumberFmtKind::Percent; }
    if (numFmtId == 10) { outDecimals = 2; return XlsxNumberFmtKind::Percent; }
    if (numFmtId == 2 || numFmtId == 4) { outDecimals = 2; return XlsxNumberFmtKind::CurrencyOrDecimal; }
    if (formatCode.empty()) return XlsxNumberFmtKind::General;

    std::string cleaned;
    cleaned.reserve(formatCode.size());
    bool inQuotes = false, inBrackets = false;
    for (size_t i = 0; i < formatCode.size(); ++i) {
        const char ch = formatCode[i];
        if (ch == '"') { inQuotes = !inQuotes; continue; }
        if (inQuotes) continue;
        if (ch == ';') break;
        if (ch == '\\' && i + 1 < formatCode.size()) { ++i; continue; }
        if (ch == '[') { inBrackets = true; continue; }
        if (ch == ']') { inBrackets = false; continue; }
        if (!inBrackets) cleaned.push_back(static_cast<char>(std::tolower(static_cast<unsigned char>(ch))));
    }
    if (cleaned.find('%') != std::string::npos) {
        const size_t dotPos = cleaned.find('.');
        int dec = 0;
        if (dotPos != std::string::npos) {
            for (size_t k = dotPos + 1; k < cleaned.size() && (cleaned[k] == '0' || cleaned[k] == '#'); ++k) ++dec;
        }
        outDecimals = std::clamp(dec, 0, 4);
        return XlsxNumberFmtKind::Percent;
    }
    const bool hasY = cleaned.find('y') != std::string::npos, hasD = cleaned.find('d') != std::string::npos;
    const bool hasH = cleaned.find('h') != std::string::npos, hasS = cleaned.find('s') != std::string::npos;
    const bool hasM = cleaned.find('m') != std::string::npos;
    if ((hasY || hasD) && (hasH || hasS)) return XlsxNumberFmtKind::DateTime;
    if (hasY || (hasM && hasD)) return XlsxNumberFmtKind::Date;
    if (hasH && (hasM || hasS)) return XlsxNumberFmtKind::Time;
    return XlsxNumberFmtKind::General;
}

XlsxStyleTable parseXlsxStylesXml(std::string_view xml) {
    XlsxStyleTable table;
    if (xml.empty()) return table;
    std::unordered_map<uint32_t, std::string> customNumFmts;
    size_t pos = 0;
    bool inCellXfs = false;
    XmlTag tag{};
    while (nextXmlTag(xml, pos, tag)) {
        if (!tag.isClosing && tag.localLower == "numfmt") {
            const std::string idStr = decodeXmlAttrToUtf8(getXmlAttr(xml, tag.attrStart, tag.closeBracket, "numfmtid"));
            const std::string codeStr = decodeXmlAttrToUtf8(getXmlAttr(xml, tag.attrStart, tag.closeBracket, "formatcode"));
            if (!idStr.empty() && !codeStr.empty()) {
                try { customNumFmts[static_cast<uint32_t>(std::stoul(idStr))] = codeStr; } catch (...) {}
            }
        } else if (tag.localLower == "cellxfs") {
            if (tag.isClosing) inCellXfs = false;
            else if (!tag.isSelfClosing) inCellXfs = true;
        } else if (inCellXfs && !tag.isClosing && tag.localLower == "xf") {
            const std::string idStr = decodeXmlAttrToUtf8(getXmlAttr(xml, tag.attrStart, tag.closeBracket, "numfmtid"));
            uint32_t numFmtId = 0;
            if (!idStr.empty()) { try { numFmtId = static_cast<uint32_t>(std::stoul(idStr)); } catch (...) {} }
            auto it = customNumFmts.find(numFmtId);
            int dec = -1;
            table.xfKinds.push_back(classifyExcelNumFmt(numFmtId, it != customNumFmts.end() ? std::string_view(it->second) : std::string_view{}, dec));
            table.xfDecimals.push_back(dec);
        }
    }
    return table;
}

std::string formatExcelSerialDate(double serial, XlsxNumberFmtKind kind) {
    if (!std::isfinite(serial) || serial < 0.0 || serial > 2958465.99999) return {};
    auto calcHms = [&]() {
        int totalSec = static_cast<int>(std::llround((serial - std::floor(serial)) * 86400.0)) % 86400;
        if (totalSec < 0) totalSec += 86400;
        return std::tuple<int, int, int>{totalSec / 3600, (totalSec % 3600) / 60, totalSec % 60};
    };
    if (kind == XlsxNumberFmtKind::Time) {
        auto [hh, mm, ss] = calcHms();
        char buf[32]{};
        std::snprintf(buf, sizeof(buf), "%02d:%02d:%02d", hh, mm, ss);
        return buf;
    }
    int64_t dayNum = static_cast<int64_t>(std::floor(serial));
    if (dayNum >= 60) dayNum -= 1;
    const int64_t z = (dayNum - 25568) + 719468;
    const int64_t era = (z >= 0 ? z : z - 146096) / 146097;
    const uint64_t doe = static_cast<uint64_t>(z - era * 146097);
    const uint64_t yoe = (doe - doe / 1460 + doe / 36524 - doe / 146096) / 365;
    int64_t y = static_cast<int64_t>(yoe) + era * 400;
    const uint64_t doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    const uint64_t mp = (5 * doy + 2) / 153;
    const unsigned d = static_cast<unsigned>(doy - (153 * mp + 2) / 5 + 1);
    const unsigned m = static_cast<unsigned>(mp + (mp < 10 ? 3 : -9));
    y += (m <= 2) ? 1 : 0;

    char buf[48]{};
    if (kind == XlsxNumberFmtKind::DateTime) {
        auto [hh, mm, ss] = calcHms();
        (void)ss;
        std::snprintf(buf, sizeof(buf), "%04lld-%02u-%02u %02d:%02d", static_cast<long long>(y), m, d, hh, mm);
    } else {
        std::snprintf(buf, sizeof(buf), "%04lld-%02u-%02u", static_cast<long long>(y), m, d);
    }
    return buf;
}

std::string formatXlsxNumericValue(std::string_view vRaw, int styleIndex, const XlsxStyleTable& styles) {
    if (vRaw.empty()) return {};
    bool isLongPureInt = (vRaw.size() >= 14);
    for (char c : vRaw) { if (isLongPureInt && (c < '0' || c > '9')) { isLongPureInt = false; break; } }
    if (isLongPureInt) return std::string(vRaw);

    char* endPtr = nullptr;
    const std::string tmp(vRaw);
    const double val = std::strtod(tmp.c_str(), &endPtr);
    if (!endPtr || *endPtr != '\0' || !std::isfinite(val)) return tmp;

    if (styleIndex >= 0 && static_cast<size_t>(styleIndex) < styles.xfKinds.size()) {
        const auto kind = styles.xfKinds[static_cast<size_t>(styleIndex)];
        const int dec = styles.xfDecimals[static_cast<size_t>(styleIndex)];
        if (kind == XlsxNumberFmtKind::Date || kind == XlsxNumberFmtKind::DateTime || kind == XlsxNumberFmtKind::Time) {
            std::string formatted = formatExcelSerialDate(val, kind);
            if (!formatted.empty()) return formatted;
        } else if (kind == XlsxNumberFmtKind::Percent) {
            char buf[64]{};
            std::snprintf(buf, sizeof(buf), "%.*f%%", (dec >= 0) ? dec : 1, val * 100.0);
            return buf;
        } else if (kind == XlsxNumberFmtKind::CurrencyOrDecimal && dec >= 0) {
            char buf[64]{};
            std::snprintf(buf, sizeof(buf), "%.*f", dec, val);
            return buf;
        }
    }
    if (tmp.find('.') != std::string::npos && tmp.size() >= 12 && std::fabs(val) < 1e12) {
        char buf[64]{};
        std::snprintf(buf, sizeof(buf), "%.10g", val);
        return buf;
    }
    return tmp;
}

std::string decodeXlsxCellValue(
    std::string_view cellInnerXml,
    std::string_view cellType,
    int styleIndex,
    const std::vector<std::string>& sharedStrings,
    const XlsxStyleTable& styles) {
    if (cellType == "inlineStr") { std::string utf8; extractXlsxTextRuns(cellInnerXml, utf8); return utf8; }
    std::string vRaw;
    size_t pos = 0;
    bool inV = false;
    int fDepth = 0;
    while (pos < cellInnerXml.size()) {
        const size_t lt = cellInnerXml.find('<', pos);
        if (lt == std::string_view::npos) { if (inV && fDepth == 0) appendXmlDecodedUtf8(cellInnerXml.substr(pos), vRaw); break; }
        if (inV && fDepth == 0 && lt > pos) appendXmlDecodedUtf8(cellInnerXml.substr(pos, lt - pos), vRaw);
        XmlTag tag{};
        if (!parseXmlTag(cellInnerXml, lt, tag)) { pos = lt + 1; continue; }
        if (tag.localLower == "f") {
            if (tag.isClosing) { if (fDepth > 0) --fDepth; }
            else if (!tag.isSelfClosing) ++fDepth;
        } else if (tag.localLower == "v") {
            if (tag.isClosing) { inV = false; break; }
            if (!tag.isSelfClosing) inV = true;
        }
        pos = tag.closeBracket + 1;
    }
    if (cellType == "s") {
        size_t s = 0, e = vRaw.size();
        while (s < e && std::isspace(static_cast<unsigned char>(vRaw[s]))) ++s;
        while (e > s && std::isspace(static_cast<unsigned char>(vRaw[e - 1]))) --e;
        if (s >= e) return {};
        size_t idx = 0;
        for (size_t k = s; k < e; ++k) {
            if (vRaw[k] < '0' || vRaw[k] > '9') return {};
            idx = idx * 10u + static_cast<size_t>(vRaw[k] - '0');
        }
        return (idx < sharedStrings.size()) ? sharedStrings[idx] : std::string{};
    }
    if (cellType == "b") {
        if (vRaw == "1") return "TRUE";
        if (vRaw == "0") return "FALSE";
    }
    if (!vRaw.empty()) return (cellType.empty() || cellType == "n") ? formatXlsxNumericValue(vRaw, styleIndex, styles) : vRaw;
    std::string fallbackT;
    extractXlsxTextRuns(cellInnerXml, fallbackT);
    return fallbackT;
}

SpreadsheetSheetPreview parseWorksheetXml(
    std::string_view sheetName,
    std::string_view xml,
    const std::vector<std::string>& sharedStrings,
    const XlsxStyleTable& styles,
    size_t maxRows,
    size_t maxCols) {
    SpreadsheetSheetPreview sheet;
    sheet.name = std::string(sheetName);
    size_t pos = 0, maxObservedCols = 0, autoExcelRowZero = 0;
    std::unordered_map<size_t, size_t> excelRowToRenderedRow;
    std::vector<SpreadsheetMergeRange> rawMerges;
    std::unordered_map<size_t, double> colWidthByIdx;
    XmlTag tag{};

    while (nextXmlTag(xml, pos, tag)) {
        if (!tag.isClosing && tag.localLower == "col") {
            const std::string minStr = decodeXmlAttrToUtf8(getXmlAttr(xml, tag.attrStart, tag.closeBracket, "min"));
            const std::string maxStr = decodeXmlAttrToUtf8(getXmlAttr(xml, tag.attrStart, tag.closeBracket, "max"));
            const std::string widthStr = decodeXmlAttrToUtf8(getXmlAttr(xml, tag.attrStart, tag.closeBracket, "width"));
            if (!minStr.empty() && !widthStr.empty()) {
                try {
                    const size_t cMin = static_cast<size_t>(std::stoul(minStr));
                    const size_t cMax = maxStr.empty() ? cMin : static_cast<size_t>(std::stoul(maxStr));
                    const double wVal = std::stod(widthStr);
                    if (cMin >= 1 && wVal > 0.5 && wVal < 256.0) {
                        for (size_t c = cMin; c <= (std::min)(cMax, maxCols); ++c) colWidthByIdx[c - 1] = wVal;
                    }
                } catch (...) {}
            }
        } else if (!tag.isClosing && tag.localLower == "mergecell") {
            const std::string_view ref = getXmlAttr(xml, tag.attrStart, tag.closeBracket, "ref");
            const size_t colon = ref.find(':');
            size_t r1 = 0, c1 = 0, r2 = 0, c2 = 0;
            if (colon != std::string_view::npos &&
                parseExcelCellRef(ref.substr(0, colon), r1, c1) &&
                parseExcelCellRef(ref.substr(colon + 1), r2, c2) &&
                r2 >= r1 && c2 >= c1 && c1 < maxCols) {
                rawMerges.push_back({static_cast<uint32_t>(r1), static_cast<uint32_t>(c1),
                                     static_cast<uint32_t>(r2), static_cast<uint32_t>((std::min)(c2, maxCols - 1))});
            }
        } else if (!tag.isClosing && tag.localLower == "row") {
            size_t excelRowZero = autoExcelRowZero;
            const std::string rowAttr = decodeXmlAttrToUtf8(getXmlAttr(xml, tag.attrStart, tag.closeBracket, "r"));
            if (!rowAttr.empty()) {
                try { const size_t pr = static_cast<size_t>(std::stoul(rowAttr)); if (pr >= 1) excelRowZero = pr - 1; } catch (...) {}
            }
            autoExcelRowZero = excelRowZero + 1;
            if (tag.isSelfClosing) continue;
            if (sheet.rows.size() >= maxRows) {
                sheet.truncatedRows = true;
                XmlTag endTag{};
                while (nextXmlTag(xml, pos, endTag)) {
                    if (endTag.isClosing && endTag.localLower == "sheetdata") break;
                }
                continue;
            }
            std::vector<std::string> rowCells;
            size_t nextColIdx = 0;
            XmlTag innerTag{};
            while (nextXmlTag(xml, pos, innerTag)) {
                if (innerTag.isClosing && innerTag.localLower == "row") break;
                if (!innerTag.isClosing && innerTag.localLower == "c") {
                    const std::string_view cellRef = getXmlAttr(xml, innerTag.attrStart, innerTag.closeBracket, "r");
                    size_t colIdx = nextColIdx;
                    if (!cellRef.empty()) parseExcelCellColumnIndex(cellRef, colIdx);
                    nextColIdx = colIdx + 1;
                    if (innerTag.isSelfClosing) continue;
                    const std::string_view cellType = getXmlAttr(xml, innerTag.attrStart, innerTag.closeBracket, "t");
                    const std::string_view styleAttr = getXmlAttr(xml, innerTag.attrStart, innerTag.closeBracket, "s");
                    int styleIdx = -1;
                    if (!styleAttr.empty()) { try { styleIdx = std::stoi(std::string(styleAttr)); } catch (...) {} }
                    size_t afterC = xml.size();
                    const size_t cClose = findMatchingCloseTag(xml, pos, "c", afterC);
                    if (colIdx >= maxCols) {
                        sheet.truncatedCols = true;
                    } else {
                        std::string val = decodeXlsxCellValue(xml.substr(pos, cClose - pos), cellType, styleIdx, sharedStrings, styles);
                        if (!val.empty()) {
                            if (rowCells.size() <= colIdx) rowCells.resize(colIdx + 1);
                            rowCells[colIdx] = std::move(val);
                        }
                    }
                    pos = afterC;
                }
            }
            while (!rowCells.empty() && rowCells.back().empty()) rowCells.pop_back();
            if (!rowCells.empty()) {
                excelRowToRenderedRow[excelRowZero] = sheet.rows.size();
                maxObservedCols = (std::max)(maxObservedCols, rowCells.size());
                sheet.rows.push_back(std::move(rowCells));
            }
        }
    }

    for (const auto& rm : rawMerges) {
        auto itStart = excelRowToRenderedRow.find(rm.startRow);
        if (itStart == excelRowToRenderedRow.end()) continue;
        const size_t mappedStartRow = itStart->second;
        size_t mappedEndRow = mappedStartRow;
        for (size_t rr = rm.startRow; rr <= rm.endRow; ++rr) {
            auto itR = excelRowToRenderedRow.find(rr);
            if (itR != excelRowToRenderedRow.end()) mappedEndRow = (std::max)(mappedEndRow, itR->second);
        }
        const size_t clampedEndCol = (std::min<size_t>)(rm.endCol, maxCols - 1);
        if (clampedEndCol + 1 > maxObservedCols) maxObservedCols = clampedEndCol + 1;
        if (mappedEndRow > mappedStartRow || clampedEndCol > rm.startCol) {
            sheet.merges.push_back({static_cast<uint32_t>(mappedStartRow), rm.startCol,
                                    static_cast<uint32_t>(mappedEndRow), static_cast<uint32_t>(clampedEndCol)});
        }
    }
    if (maxObservedCols > 0) {
        for (auto& r : sheet.rows) { if (r.size() < maxObservedCols) r.resize(maxObservedCols); }
        if (!colWidthByIdx.empty()) {
            sheet.colWidths.resize(maxObservedCols, 0.0);
            for (const auto& [colIdx, w] : colWidthByIdx) {
                if (colIdx < maxObservedCols) sheet.colWidths[colIdx] = w;
            }
        }
    }
    return sheet;
}

std::string sanitizeMarkdownTableCell(std::string_view text) {
    std::string out;
    out.reserve(text.size());
    for (char c : text) {
        if (c == '\r') continue;
        if (c == '\n' || c == '\t') { if (out.empty() || out.back() != ' ') out.push_back(' '); }
        else if (c == '|') out += "\\|";
        else out.push_back(c);
    }
    while (!out.empty() && out.back() == ' ') out.pop_back();
    return out;
}

void appendStyledWordRun(const std::string& rawRun, bool bold, bool italic, std::string& out) {
    if (rawRun.empty() || (!bold && !italic)) { out += rawRun; return; }
    size_t lead = 0, trail = rawRun.size();
    while (lead < trail && (rawRun[lead] == ' ' || rawRun[lead] == '\t')) ++lead;
    while (trail > lead && (rawRun[trail - 1] == ' ' || rawRun[trail - 1] == '\t')) --trail;
    if (lead >= trail) { out += rawRun; return; }
    out.append(rawRun.data(), lead);
    const char* marker = (bold && italic) ? "***" : (bold ? "**" : "*");
    out += marker;
    out.append(rawRun.data() + lead, trail - lead);
    out += marker;
    out.append(rawRun.data() + trail, rawRun.size() - trail);
}

void extractWordParagraphText(
    std::string_view pInnerXml,
    int& outHeadingLevel,
    bool& outIsListItem,
    std::string& outText,
    std::vector<std::string>* outImageRids = nullptr,
    bool emitRichMarkdown = false) {
    outHeadingLevel = 0;
    outIsListItem = false;
    outText.clear();
    if (outImageRids) outImageRids->clear();

    size_t pos = 0, textSizeBeforeChoice = 0;
    bool inT = false, inRun = false, inRunPr = false, runBold = false, runItalic = false, choiceProducedText = false;
    int skipDepth = 0;
    std::string currentRunText;
    auto flushRun = [&]() {
        if (!currentRunText.empty()) {
            appendStyledWordRun(currentRunText, emitRichMarkdown && runBold, emitRichMarkdown && runItalic, outText);
            currentRunText.clear();
        }
    };
    auto appendSlice = [&](std::string_view slice) {
        appendXmlDecodedUtf8(slice, (inRun && emitRichMarkdown) ? currentRunText : outText);
    };

    while (pos < pInnerXml.size()) {
        const size_t lt = pInnerXml.find('<', pos);
        if (lt == std::string_view::npos) { if (inT && skipDepth == 0) appendSlice(pInnerXml.substr(pos)); break; }
        if (inT && skipDepth == 0 && lt > pos) appendSlice(pInnerXml.substr(pos, lt - pos));
        XmlTag tag{};
        if (!parseXmlTag(pInnerXml, lt, tag)) { pos = lt + 1; continue; }
        if (tag.localLower == "choice" && skipDepth == 0) {
            if (!tag.isClosing && !tag.isSelfClosing) { flushRun(); textSizeBeforeChoice = outText.size(); choiceProducedText = false; }
            else if (tag.isClosing) { flushRun(); choiceProducedText = (outText.size() > textSizeBeforeChoice); }
        } else if (tag.localLower == "instrtext" || tag.localLower == "deltext" || (tag.localLower == "fallback" && choiceProducedText)) {
            if (tag.isClosing) { if (skipDepth > 0) --skipDepth; if (tag.localLower == "fallback" && skipDepth == 0) choiceProducedText = false; }
            else if (!tag.isSelfClosing) ++skipDepth;
        } else if (skipDepth == 0) {
            if (tag.localLower == "r") {
                flushRun();
                inRun = (!tag.isClosing && !tag.isSelfClosing);
                inRunPr = runBold = runItalic = false;
            } else if (inRun && tag.localLower == "rpr") {
                inRunPr = (!tag.isClosing && !tag.isSelfClosing);
            } else if (inRunPr && !tag.isClosing && (tag.localLower == "b" || tag.localLower == "i")) {
                const std::string val = WinUtils::toLower(decodeXmlAttrToUtf8(getXmlAttr(pInnerXml, tag.attrStart, tag.closeBracket, "val")));
                const bool on = (val != "0" && val != "false");
                if (tag.localLower == "b") runBold = on; else runItalic = on;
            } else if (!tag.isClosing && tag.localLower == "pstyle") {
                const std::string sv = WinUtils::toLower(decodeXmlAttrToUtf8(getXmlAttr(pInnerXml, tag.attrStart, tag.closeBracket, "val")));
                if (sv == "1" || sv.find("heading1") != std::string::npos || sv.find("heading 1") != std::string::npos) outHeadingLevel = 1;
                else if (sv == "2" || sv.find("heading2") != std::string::npos || sv.find("heading 2") != std::string::npos) outHeadingLevel = 2;
                else if (sv == "3" || sv.find("heading3") != std::string::npos || sv.find("heading 3") != std::string::npos) outHeadingLevel = 3;
            } else if (!tag.isClosing && tag.localLower == "numpr") {
                outIsListItem = true;
            } else if (!tag.isClosing && tag.localLower == "blip" && outImageRids) {
                std::string rid = decodeXmlAttrToUtf8(getXmlAttr(pInnerXml, tag.attrStart, tag.closeBracket, "embed"));
                if (rid.empty()) rid = decodeXmlAttrToUtf8(getXmlAttr(pInnerXml, tag.attrStart, tag.closeBracket, "link"));
                if (!rid.empty()) outImageRids->push_back(std::move(rid));
            } else if (!tag.isClosing && tag.localLower == "imagedata" && outImageRids) {
                std::string rid = decodeXmlAttrToUtf8(getXmlAttr(pInnerXml, tag.attrStart, tag.closeBracket, "id"));
                if (!rid.empty()) outImageRids->push_back(std::move(rid));
            } else if (tag.localLower == "t") {
                if (tag.isClosing) inT = false;
                else if (!tag.isSelfClosing) inT = true;
            } else if (!tag.isClosing && tag.localLower == "tab") {
                ((inRun && emitRichMarkdown) ? currentRunText : outText).push_back('\t');
            } else if (!tag.isClosing && (tag.localLower == "br" || tag.localLower == "cr")) {
                flushRun();
                outText.push_back('\n');
            }
        }
        pos = tag.closeBracket + 1;
    }
    flushRun();
}

void parseWordDocumentXmlToMarkdown(
    std::string_view xml,
    size_t maxChars,
    std::string& outMd,
    bool& outTruncated,
    const std::unordered_map<std::string, size_t>* imageIdxByLowerRid = nullptr,
    bool* outEmittedInlineImages = nullptr) {
    outMd.clear();
    outTruncated = false;
    size_t pos = 0;
    std::string paraText;
    std::vector<std::string> paraImageRids;
    XmlTag tag{};

    while (nextXmlTag(xml, pos, tag)) {
        if (outMd.size() >= maxChars) { outTruncated = true; break; }
        if (!tag.isClosing && tag.localLower == "tbl" && !tag.isSelfClosing) {
            size_t afterTbl = xml.size();
            const size_t tblClose = findMatchingCloseTag(xml, pos, "tbl", afterTbl);
            std::string_view tblInner = xml.substr(pos, tblClose - pos);
            std::vector<std::vector<std::string>> tableRows;
            size_t maxCols = 0, trScan = 0;
            XmlTag trTag{};
            while (tableRows.size() < 120 && nextXmlTag(tblInner, trScan, trTag)) {
                if (trTag.isClosing || trTag.localLower != "tr" || trTag.isSelfClosing) continue;
                size_t afterTr = tblInner.size();
                const size_t trClose = findMatchingCloseTag(tblInner, trScan, "tr", afterTr);
                std::string_view trInner = tblInner.substr(trScan, trClose - trScan);
                std::vector<std::string> cells;
                size_t tcScan = 0;
                XmlTag tcTag{};
                while (cells.size() < 24 && nextXmlTag(trInner, tcScan, tcTag)) {
                    if (tcTag.isClosing || tcTag.localLower != "tc") continue;
                    if (tcTag.isSelfClosing) { cells.emplace_back(); continue; }
                    size_t afterTc = trInner.size();
                    const size_t tcClose = findMatchingCloseTag(trInner, tcScan, "tc", afterTc);
                    std::string_view tcInner = trInner.substr(tcScan, tcClose - tcScan);
                    std::string cellAcc;
                    size_t pScan = 0;
                    XmlTag pTag{};
                    while (nextXmlTag(tcInner, pScan, pTag)) {
                        if (pTag.isClosing || pTag.localLower != "p" || pTag.isSelfClosing) continue;
                        size_t afterP = tcInner.size();
                        const size_t pClose = findMatchingCloseTag(tcInner, pScan, "p", afterP);
                        int h = 0; bool li = false;
                        extractWordParagraphText(tcInner.substr(pScan, pClose - pScan), h, li, paraText, nullptr, false);
                        if (!paraText.empty()) {
                            if (!cellAcc.empty()) cellAcc.push_back(' ');
                            cellAcc += sanitizeMarkdownTableCell(paraText);
                        }
                        pScan = afterP;
                    }
                    cells.push_back(std::move(cellAcc));
                    tcScan = afterTc;
                }
                if (!cells.empty()) { maxCols = (std::max)(maxCols, cells.size()); tableRows.push_back(std::move(cells)); }
                trScan = afterTr;
            }
            if (!tableRows.empty() && maxCols > 0) {
                if (!outMd.empty() && outMd.back() != '\n') outMd.push_back('\n');
                outMd.push_back('\n');
                for (size_t r = 0; r < tableRows.size(); ++r) {
                    outMd += "| ";
                    for (size_t c = 0; c < maxCols; ++c) {
                        outMd += (c < tableRows[r].size() ? tableRows[r][c] : std::string{}) + " | ";
                    }
                    outMd.push_back('\n');
                    if (r == 0) {
                        outMd += "| ";
                        for (size_t c = 0; c < maxCols; ++c) outMd += "--- | ";
                        outMd.push_back('\n');
                    }
                    if (outMd.size() >= maxChars) { outTruncated = true; break; }
                }
                outMd.push_back('\n');
            }
            pos = afterTbl;
            continue;
        }
        if (!tag.isClosing && tag.localLower == "p" && !tag.isSelfClosing) {
            size_t afterP = xml.size();
            const size_t pClose = findMatchingCloseTag(xml, pos, "p", afterP);
            int heading = 0; bool isList = false;
            paraImageRids.clear();
            extractWordParagraphText(
                xml.substr(pos, pClose - pos), heading, isList, paraText,
                imageIdxByLowerRid ? &paraImageRids : nullptr, true);
            while (!paraText.empty() && (paraText.back() == ' ' || paraText.back() == '\t')) paraText.pop_back();
            if (!paraText.empty()) {
                if (heading == 1) outMd += "# ";
                else if (heading == 2) outMd += "## ";
                else if (heading == 3) outMd += "### ";
                else if (isList) outMd += "- ";
                outMd += paraText + "\n\n";
            }
            if (imageIdxByLowerRid) {
                for (const auto& rid : paraImageRids) {
                    auto itImg = imageIdxByLowerRid->find(WinUtils::toLower(rid));
                    if (itImg != imageIdxByLowerRid->end()) {
                        outMd += "![embedded](tools3000-embed://" + std::to_string(itImg->second) + ")\n\n";
                        if (outEmittedInlineImages) *outEmittedInlineImages = true;
                    }
                }
            }
            pos = afterP;
        }
    }
}

std::string encodeBinaryImageDataUri(const uint8_t* imgData, size_t imgLen, std::string_view mimeType) {
    if (!imgData || imgLen == 0 || mimeType.empty()) return {};
    DWORD b64Chars = 0;
    if (!CryptBinaryToStringA(
            imgData, static_cast<DWORD>(imgLen),
            CRYPT_STRING_BASE64 | CRYPT_STRING_NOCRLF, nullptr, &b64Chars) || b64Chars == 0) {
        return {};
    }
    std::string prefix = "data:";
    prefix.append(mimeType);
    prefix.append(";base64,");
    std::string out;
    out.resize(prefix.size() + b64Chars);
    std::memcpy(out.data(), prefix.data(), prefix.size());
    DWORD written = b64Chars;
    if (!CryptBinaryToStringA(
            imgData, static_cast<DWORD>(imgLen),
            CRYPT_STRING_BASE64 | CRYPT_STRING_NOCRLF, out.data() + prefix.size(), &written)) {
        return {};
    }
    out.resize(prefix.size() + written);
    while (!out.empty() && out.back() == '\0') out.pop_back();
    return out;
}

std::string_view mediaMimeForExtension(std::string_view lowerName) noexcept {
    if (lowerName.ends_with(".png")) return "image/png";
    if (lowerName.ends_with(".jpg") || lowerName.ends_with(".jpeg")) return "image/jpeg";
    if (lowerName.ends_with(".gif")) return "image/gif";
    if (lowerName.ends_with(".webp")) return "image/webp";
    if (lowerName.ends_with(".bmp")) return "image/bmp";
    return {};
}

std::string_view sniffImageMimeFromBytes(const uint8_t* data, size_t len) noexcept {
    if (!data || len < 4) return {};
    if (len >= 8 && data[0] == 0x89 && data[1] == 'P' && data[2] == 'N' && data[3] == 'G' &&
        data[4] == 0x0D && data[5] == 0x0A && data[6] == 0x1A && data[7] == 0x0A) {
        return "image/png";
    }
    if (data[0] == 0xFF && data[1] == 0xD8 && data[2] == 0xFF) return "image/jpeg";
    if (len >= 6 && std::memcmp(data, "GIF8", 4) == 0) return "image/gif";
    if (len >= 12 && std::memcmp(data, "RIFF", 4) == 0 && std::memcmp(data + 8, "WEBP", 4) == 0) return "image/webp";
    if (data[0] == 'B' && data[1] == 'M') return "image/bmp";
    return {};
}

struct ZipRelEntry {
    std::string id;
    std::string typeLower;
    std::string target;
};

void parseRelationshipEntries(std::string_view relsXml, std::vector<ZipRelEntry>& outRels) {
    outRels.clear();
    size_t pos = 0;
    XmlTag tag{};
    while (nextXmlTag(relsXml, pos, tag)) {
        if (!tag.isClosing && tag.localLower == "relationship") {
            ZipRelEntry rel;
            rel.id = decodeXmlAttrToUtf8(getXmlAttr(relsXml, tag.attrStart, tag.closeBracket, "id"));
            rel.typeLower = WinUtils::toLower(decodeXmlAttrToUtf8(getXmlAttr(relsXml, tag.attrStart, tag.closeBracket, "type")));
            rel.target = decodeXmlAttrToUtf8(getXmlAttr(relsXml, tag.attrStart, tag.closeBracket, "target"));
            if (!rel.target.empty()) outRels.push_back(std::move(rel));
        }
    }
}

void collectAlternateContentBranches(
    std::string_view acInner,
    std::vector<std::string_view>& outChoices,
    std::vector<std::string_view>& outFallbacks) {
    size_t pos = 0;
    XmlTag sub{};
    while (nextXmlTag(acInner, pos, sub)) {
        if (!sub.isClosing && !sub.isSelfClosing && (sub.localLower == "choice" || sub.localLower == "fallback")) {
            size_t afterSub = acInner.size();
            const size_t subClose = findMatchingCloseTag(acInner, pos, sub.localLower, afterSub);
            std::string_view body = acInner.substr(pos, subClose - pos);
            if (sub.localLower == "choice") outChoices.push_back(body);
            else outFallbacks.push_back(body);
            pos = afterSub;
        }
    }
}

void extractDrawingParagraphs(std::string_view xmlSlice, std::vector<std::string>& outLines, int depth = 0) {
    if (depth > 24) return;
    size_t pos = 0;
    std::string para;
    XmlTag tag{};
    while (nextXmlTag(xmlSlice, pos, tag)) {
        if (!tag.isClosing && tag.localLower == "alternatecontent" && !tag.isSelfClosing) {
            size_t afterAc = xmlSlice.size();
            const size_t acClose = findMatchingCloseTag(xmlSlice, pos, "alternatecontent", afterAc);
            std::vector<std::string_view> choices, fallbacks;
            collectAlternateContentBranches(xmlSlice.substr(pos, acClose - pos), choices, fallbacks);
            const size_t beforeLines = outLines.size();
            for (auto c : choices) extractDrawingParagraphs(c, outLines, depth + 1);
            if (outLines.size() == beforeLines) {
                for (auto fb : fallbacks) extractDrawingParagraphs(fb, outLines, depth + 1);
            }
            pos = afterAc;
            continue;
        }
        if (!tag.isClosing && tag.localLower == "p" && !tag.isSelfClosing) {
            size_t afterP = xmlSlice.size();
            const size_t pClose = findMatchingCloseTag(xmlSlice, pos, "p", afterP);
            std::string_view pInner = xmlSlice.substr(pos, pClose - pos);
            para.clear();
            size_t scan = 0, beforeChoiceLen = 0;
            bool inT = false, choiceHadText = false;
            int skipFallback = 0;
            while (scan < pInner.size()) {
                const size_t innerLt = pInner.find('<', scan);
                if (innerLt == std::string_view::npos) {
                    if (inT && skipFallback == 0) appendXmlDecodedUtf8(pInner.substr(scan), para);
                    break;
                }
                if (inT && skipFallback == 0 && innerLt > scan) appendXmlDecodedUtf8(pInner.substr(scan, innerLt - scan), para);
                XmlTag sub{};
                if (!parseXmlTag(pInner, innerLt, sub)) { scan = innerLt + 1; continue; }
                if (sub.localLower == "choice" && skipFallback == 0) {
                    if (!sub.isClosing && !sub.isSelfClosing) { beforeChoiceLen = para.size(); choiceHadText = false; }
                    else if (sub.isClosing) choiceHadText = (para.size() > beforeChoiceLen);
                } else if (sub.localLower == "fallback" && choiceHadText) {
                    if (sub.isClosing) { if (skipFallback > 0) --skipFallback; if (skipFallback == 0) choiceHadText = false; }
                    else if (!sub.isSelfClosing) ++skipFallback;
                } else if (skipFallback == 0) {
                    if (sub.localLower == "t") { if (sub.isClosing) inT = false; else if (!sub.isSelfClosing) inT = true; }
                    else if (!sub.isClosing && sub.localLower == "br") para.push_back('\n');
                }
                scan = sub.closeBracket + 1;
            }
            while (!para.empty() && std::isspace(static_cast<unsigned char>(para.back()))) para.pop_back();
            size_t lead = 0;
            while (lead < para.size() && std::isspace(static_cast<unsigned char>(para[lead]))) ++lead;
            if (lead < para.size()) outLines.push_back(para.substr(lead));
            pos = afterP;
        }
    }
}

void parseSlideXmlToMarkdown(std::string_view xml, int slideNumber, std::string& outMd) {
    std::vector<std::string> lines;
    extractDrawingParagraphs(xml, lines);
    if (lines.empty()) return;
    outMd += "## Slide " + std::to_string(slideNumber) + " · " + lines[0] + "\n\n";
    for (size_t i = 1; i < lines.size(); ++i) {
        outMd += "- " + lines[i] + "\n";
    }
    outMd.push_back('\n');
}

// ── Legacy Office IFilter Safe Extraction (SEH Protected) ─────────────────────
using PfnLoadIFilter = HRESULT (STDAPICALLTYPE*)(PCWSTR pwcsPath, IUnknown* pUnkOuter, void** ppIUnk);

PfnLoadIFilter resolveLoadIFilter() noexcept {
    static std::once_flag s_once;
    static PfnLoadIFilter s_fn = nullptr;
    std::call_once(s_once, []() {
        HMODULE hMod = LoadLibraryExW(L"query.dll", nullptr, LOAD_LIBRARY_SEARCH_SYSTEM32);
        if (!hMod) hMod = LoadLibraryW(L"query.dll");
        if (hMod) {
            s_fn = reinterpret_cast<PfnLoadIFilter>(GetProcAddress(hMod, "LoadIFilter"));
        }
    });
    return s_fn;
}

HRESULT sehCallLoadIFilter(PfnLoadIFilter fn, PCWSTR path, void** ppFilter) noexcept {
    if (!fn || !path || !ppFilter) return E_INVALIDARG;
    *ppFilter = nullptr;
    __try { return fn(path, nullptr, ppFilter); }
    __except (EXCEPTION_EXECUTE_HANDLER) { *ppFilter = nullptr; return E_FAIL; }
}

HRESULT sehCallIFilterInit(IFilter* pFilter, ULONG grfFlags, ULONG* pdwFlags) noexcept {
    __try { return pFilter->Init(grfFlags, 0, nullptr, pdwFlags); }
    __except (EXCEPTION_EXECUTE_HANDLER) { return E_FAIL; }
}

HRESULT sehCallIFilterGetChunk(IFilter* pFilter, STAT_CHUNK* pStat) noexcept {
    __try { return pFilter->GetChunk(pStat); }
    __except (EXCEPTION_EXECUTE_HANDLER) { return E_FAIL; }
}

HRESULT sehCallIFilterGetText(IFilter* pFilter, ULONG* pcwcBuffer, WCHAR* awcBuffer) noexcept {
    __try { return pFilter->GetText(pcwcBuffer, awcBuffer); }
    __except (EXCEPTION_EXECUTE_HANDLER) { *pcwcBuffer = 0; return E_FAIL; }
}

void sehReleaseUnknown(IUnknown* ptr) noexcept {
    if (!ptr) return;
    __try { ptr->Release(); }
    __except (EXCEPTION_EXECUTE_HANDLER) {}
}

bool isCurrentThreadStaApartment() noexcept {
    APTTYPE aptType = APTTYPE_CURRENT;
    APTTYPEQUALIFIER aptQualifier = APTTYPEQUALIFIER_NONE;
    if (FAILED(CoGetApartmentType(&aptType, &aptQualifier))) return false;
    return aptType == APTTYPE_STA || aptType == APTTYPE_MAINSTA;
}

bool rawPdfContainsEncryptDictionary(const std::vector<uint8_t>& raw) noexcept {
    static constexpr char kNeedle[] = "/Encrypt";
    if (raw.size() < sizeof(kNeedle) - 1) return false;
    auto it = std::search(
        raw.begin(), raw.end(),
        reinterpret_cast<const uint8_t*>(kNeedle),
        reinterpret_cast<const uint8_t*>(kNeedle) + (sizeof(kNeedle) - 1));
    return it != raw.end();
}

winrt::Windows::Data::Pdf::PdfDocument loadWinrtPdfDocFromBytes(const std::vector<uint8_t>& rawPdfBytes) {
    winrt::Windows::Storage::Streams::InMemoryRandomAccessStream pdfStream;
    {
        winrt::Windows::Storage::Streams::DataWriter writer(pdfStream);
        writer.WriteBytes(winrt::array_view<const uint8_t>(
            rawPdfBytes.data(), rawPdfBytes.data() + rawPdfBytes.size()));
        writer.StoreAsync().get();
        writer.FlushAsync().get();
        (void)writer.DetachStream();
    }
    pdfStream.Seek(0);
    return winrt::Windows::Data::Pdf::PdfDocument::LoadFromStreamAsync(pdfStream).get();
}

std::string renderWinrtPdfPageToPngUri(
    const winrt::Windows::Data::Pdf::PdfDocument& pdfDoc,
    uint32_t pageIndex,
    uint32_t targetWidthPx,
    uint32_t maxWidthPx,
    uint32_t fallbackWidthPx,
    uint64_t maxPngBytes) {
    auto page = pdfDoc.GetPage(pageIndex);
    const auto sz = page.Size();
    winrt::Windows::Data::Pdf::PdfPageRenderOptions opts;
    opts.DestinationWidth((sz.Width > 1.0f) ? (std::clamp)(targetWidthPx, 640u, maxWidthPx) : fallbackWidthPx);
    opts.BackgroundColor(winrt::Windows::UI::Color{255, 255, 255, 255});

    winrt::Windows::Storage::Streams::InMemoryRandomAccessStream pngStream;
    page.RenderToStreamAsync(pngStream, opts).get();
    const uint64_t pngSize64 = pngStream.Size();
    if (pngSize64 == 0 || pngSize64 > maxPngBytes) return {};

    pngStream.Seek(0);
    const uint32_t pngSize = static_cast<uint32_t>(pngSize64);
    std::vector<uint8_t> pngBytes(pngSize);
    winrt::Windows::Storage::Streams::DataReader reader(pngStream);
    reader.LoadAsync(pngSize).get();
    reader.ReadBytes(winrt::array_view<uint8_t>(pngBytes.data(), pngBytes.data() + pngBytes.size()));
    (void)reader.DetachStream();
    return encodeBinaryImageDataUri(pngBytes.data(), pngBytes.size(), "image/png");
}

PdfPreviewResult rasterizePdfBufferOnMta(
    const std::vector<uint8_t>& rawPdfBytes,
    uint32_t maxPages,
    uint32_t targetWidthPx) {
    PdfPreviewResult res;
    const HRESULT hrCo = CoInitializeEx(nullptr, COINIT_MULTITHREADED);
    const bool needUninit = SUCCEEDED(hrCo);
    try {
        auto pdfDoc = loadWinrtPdfDocFromBytes(rawPdfBytes);
        if (pdfDoc) {
            if (pdfDoc.IsPasswordProtected()) {
                res.passwordProtected = true;
            } else {
                const uint32_t pageCount = pdfDoc.PageCount();
                res.totalPageCount = pageCount;
                const uint32_t renderCount = (std::min)(pageCount, maxPages);
                res.pageDataUris.reserve(renderCount);
                for (uint32_t i = 0; i < renderCount; ++i) {
                    std::string uri = renderWinrtPdfPageToPngUri(
                        pdfDoc, i, targetWidthPx, 1920u, 1200u, 16ULL * 1024ULL * 1024ULL);
                    if (!uri.empty()) res.pageDataUris.push_back(std::move(uri));
                }
                res.ok = !res.pageDataUris.empty();
            }
        }
    } catch (const winrt::hresult_error& ex) {
        const uint32_t code = static_cast<uint32_t>(ex.code().value);
        if (code == 0x8007052Bu || rawPdfContainsEncryptDictionary(rawPdfBytes)) res.passwordProtected = true;
    } catch (...) {
        if (rawPdfContainsEncryptDictionary(rawPdfBytes)) res.passwordProtected = true;
    }
    winrt::clear_factory_cache();
    if (needUninit) CoUninitialize();
    return res;
}

PdfSinglePageResult rasterizePdfSinglePageOnMta(
    const std::vector<uint8_t>& rawPdfBytes,
    uint32_t pageIndex,
    uint32_t targetWidthPx) {
    PdfSinglePageResult res;
    res.pageIndex = pageIndex;
    const HRESULT hrCo = CoInitializeEx(nullptr, COINIT_MULTITHREADED);
    const bool needUninit = SUCCEEDED(hrCo);
    try {
        auto pdfDoc = loadWinrtPdfDocFromBytes(rawPdfBytes);
        if (pdfDoc) {
            if (pdfDoc.IsPasswordProtected()) {
                res.passwordProtected = true;
            } else {
                const uint32_t pageCount = pdfDoc.PageCount();
                res.totalPageCount = pageCount;
                if (pageIndex < pageCount) {
                    std::string uri = renderWinrtPdfPageToPngUri(
                        pdfDoc, pageIndex, targetWidthPx, 2400u, 1440u, 24ULL * 1024ULL * 1024ULL);
                    if (!uri.empty()) {
                        res.pageDataUri = std::move(uri);
                        res.ok = true;
                    }
                }
            }
        }
    } catch (const winrt::hresult_error& ex) {
        const uint32_t code = static_cast<uint32_t>(ex.code().value);
        if (code == 0x8007052Bu || rawPdfContainsEncryptDictionary(rawPdfBytes)) res.passwordProtected = true;
    } catch (...) {
        if (rawPdfContainsEncryptDictionary(rawPdfBytes)) res.passwordProtected = true;
    }
    winrt::clear_factory_cache();
    if (needUninit) CoUninitialize();
    return res;
}

bool containsWideAsciiNeedle(const std::vector<uint8_t>& raw, std::string_view asciiNeedle) noexcept {
    if (asciiNeedle.empty() || raw.size() < asciiNeedle.size() * 2) return false;
    const size_t scanLimit = (std::min<size_t>)(raw.size(), 256 * 1024);
    std::vector<uint8_t> utf16Needle(asciiNeedle.size() * 2, 0);
    for (size_t i = 0; i < asciiNeedle.size(); ++i) {
        utf16Needle[i * 2] = static_cast<uint8_t>(asciiNeedle[i]);
    }
    auto it = std::search(
        raw.begin(), raw.begin() + static_cast<std::ptrdiff_t>(scanLimit),
        utf16Needle.begin(), utf16Needle.end());
    return it != (raw.begin() + static_cast<std::ptrdiff_t>(scanLimit));
}

bool isEncryptedOle2Container(const std::vector<uint8_t>& raw) noexcept {
    return containsWideAsciiNeedle(raw, "EncryptedPackage") ||
           containsWideAsciiNeedle(raw, "EncryptionInfo") ||
           containsWideAsciiNeedle(raw, "DRMEncryptedTransform");
}

void extractPackageEmbeddedImages(
    const MemoryZipReader& zip,
    std::string_view mediaPrefixLower,
    size_t maxImages,
    std::vector<std::string>& outDataUris) {
    outDataUris.clear();
    std::vector<std::string> mediaEntries;
    for (const auto& entry : zip.entries()) {
        const std::string lower = WinUtils::toLower(entry.name);
        if (lower.rfind(mediaPrefixLower, 0) == 0 && !mediaMimeForExtension(lower).empty()) {
            mediaEntries.push_back(entry.name);
        }
    }
    std::sort(mediaEntries.begin(), mediaEntries.end());

    std::vector<uint8_t> imgBytes;
    for (const auto& entryPath : mediaEntries) {
        if (outDataUris.size() >= maxImages) break;
        const std::string lower = WinUtils::toLower(entryPath);
        const std::string_view mime = mediaMimeForExtension(lower);
        if (mime.empty()) continue;
        if (!zip.extractBinaryEntry(entryPath, imgBytes, 6ULL * 1024ULL * 1024ULL) || imgBytes.empty()) {
            continue;
        }
        std::string uri = encodeBinaryImageDataUri(imgBytes.data(), imgBytes.size(), mime);
        if (!uri.empty()) {
            outDataUris.push_back(std::move(uri));
        }
    }
}

std::string findSheetRelationshipId(
    std::string_view xml,
    size_t attrStart,
    size_t closeBracket,
    const std::unordered_map<std::string, std::string>& relTargetByLowerId) {
    std::string rid = decodeXmlAttrToUtf8(getXmlAttr(xml, attrStart, closeBracket, "r:id", false));
    if (!rid.empty() && relTargetByLowerId.find(WinUtils::toLower(rid)) != relTargetByLowerId.end()) return rid;
    forEachXmlAttr(xml, attrStart, closeBracket, [&](std::string_view rawAttr, std::string_view val) {
        const std::string lowerAttr = WinUtils::toLower(std::string(rawAttr));
        if (lowerAttr == "id" || (lowerAttr.size() > 3 && lowerAttr.ends_with(":id"))) {
            std::string decoded = decodeXmlAttrToUtf8(val);
            if (relTargetByLowerId.find(WinUtils::toLower(decoded)) != relTargetByLowerId.end()) {
                rid = std::move(decoded);
                return false;
            }
            if (rid.empty()) rid = std::move(decoded);
        }
        return true;
    });
    return rid;
}

std::string resolveRelativeZipTarget(std::string_view baseDirWithSlash, std::string_view rawTarget) {
    if (rawTarget.empty()) return {};
    std::string cleaned(rawTarget);
    for (char& c : cleaned) {
        if (c == '\\') c = '/';
    }
    const bool isAbsolute = !cleaned.empty() && cleaned[0] == '/';
    size_t lead = 0;
    while (lead < cleaned.size() && cleaned[lead] == '/') ++lead;
    cleaned.erase(0, lead);
    if (cleaned.empty()) return {};

    const std::string lowerCleaned = WinUtils::toLower(cleaned);
    const bool hasKnownPackageRoot =
        lowerCleaned.rfind("ppt/", 0) == 0 ||
        lowerCleaned.rfind("word/", 0) == 0 ||
        lowerCleaned.rfind("xl/", 0) == 0 ||
        lowerCleaned.rfind("docprops/", 0) == 0 ||
        lowerCleaned.rfind("_rels/", 0) == 0 ||
        lowerCleaned.rfind("customxml/", 0) == 0;

    std::string combined;
    if (isAbsolute || hasKnownPackageRoot) {
        combined = std::move(cleaned);
    } else {
        combined.assign(baseDirWithSlash);
        for (char& c : combined) {
            if (c == '\\') c = '/';
        }
        if (!combined.empty() && combined.back() != '/') combined.push_back('/');
        combined += cleaned;
    }

    std::vector<std::string_view> parts;
    size_t pos = 0;
    while (pos <= combined.size()) {
        const size_t slash = combined.find('/', pos);
        const size_t end = (slash == std::string::npos) ? combined.size() : slash;
        std::string_view seg(combined.data() + pos, end - pos);
        if (seg == "..") {
            if (!parts.empty()) parts.pop_back();
        } else if (!seg.empty() && seg != ".") {
            parts.push_back(seg);
        }
        if (slash == std::string::npos) break;
        pos = slash + 1;
    }

    std::string out;
    for (size_t i = 0; i < parts.size(); ++i) {
        if (i > 0) out.push_back('/');
        out.append(parts[i].data(), parts[i].size());
    }
    return out;
}

std::string extractZipImageDataUri(
    const MemoryZipReader& zip,
    std::string_view entryPath,
    size_t maxBytes = 6ULL * 1024ULL * 1024ULL) {
    std::vector<uint8_t> imgBytes;
    if (!zip.extractBinaryEntry(entryPath, imgBytes, maxBytes) || imgBytes.empty()) {
        return {};
    }
    std::string_view mime = mediaMimeForExtension(WinUtils::toLower(std::string(entryPath)));
    if (mime.empty()) {
        mime = sniffImageMimeFromBytes(imgBytes.data(), imgBytes.size());
    }
    if (mime.empty()) return {};
    return encodeBinaryImageDataUri(imgBytes.data(), imgBytes.size(), mime);
}

std::map<int, std::string> collectNumberedPptSlides(const MemoryZipReader& zip) {
    std::map<int, std::string> byNumber;
    static constexpr std::string_view kPrefix = "ppt/slides/slide";
    static constexpr std::string_view kSuffix = ".xml";
    for (const auto& entry : zip.entries()) {
        const std::string lower = WinUtils::toLower(entry.name);
        if (lower.size() > kPrefix.size() + kSuffix.size() &&
            lower.compare(0, kPrefix.size(), kPrefix) == 0 &&
            lower.compare(lower.size() - kSuffix.size(), kSuffix.size(), kSuffix) == 0) {
            std::string_view numPart(lower.data() + kPrefix.size(), lower.size() - kPrefix.size() - kSuffix.size());
            int no = 0;
            bool okDigits = !numPart.empty();
            for (char c : numPart) {
                if (c < '0' || c > '9') { okDigits = false; break; }
                no = no * 10 + (c - '0');
            }
            if (okDigits && no > 0) byNumber[no] = entry.name;
        }
    }
    return byNumber;
}

} // namespace

SpreadsheetPreviewResult OfficeAndPdfPreview::extractXlsxPreview(
    const std::wstring& filePath,
    size_t maxSheets,
    size_t maxRowsPerSheet,
    size_t maxColsPerRow) {
    SpreadsheetPreviewResult result;
    std::vector<uint8_t> raw;
    if (!readFileBytesZeroLock(filePath, kMaxPreviewArchiveBytes, raw)) return result;
    if (raw.size() >= 8 && std::memcmp(raw.data(), kOle2Signature, 8) == 0) {
        result.encryptedOrUnsupported = isEncryptedOle2Container(raw);
        return result;
    }

    MemoryZipReader zip;
    if (!zip.open(raw)) return result;

    std::unordered_map<std::string, std::string> relTargetByLowerId;
    std::string customSharedStringsPath;
    std::string relsXml;
    if (zip.extractTextEntry("xl/_rels/workbook.xml.rels", relsXml)) {
        std::vector<ZipRelEntry> rels;
        parseRelationshipEntries(relsXml, rels);
        for (const auto& rel : rels) {
            std::string target = resolveRelativeZipTarget("xl/", rel.target);
            if (!target.empty() && !zip.hasEntry(target)) {
                std::string alt = normalizeZipEntryPath(rel.target);
                if (zip.hasEntry(alt)) target = std::move(alt);
            }
            if (rel.typeLower.find("sharedstrings") != std::string::npos && !target.empty()) {
                customSharedStringsPath = target;
            }
            if (!rel.id.empty() && !target.empty()) {
                relTargetByLowerId[WinUtils::toLower(rel.id)] = std::move(target);
            }
        }
    }

    std::vector<std::string> sharedStrings;
    std::string sharedXml;
    if (zip.extractTextEntry("xl/sharedStrings.xml", sharedXml) ||
        (!customSharedStringsPath.empty() && zip.extractTextEntry(customSharedStringsPath, sharedXml))) {
        parseSharedStringsXml(sharedXml, sharedStrings);
        sharedXml.clear();
    }

    XlsxStyleTable styles;
    std::string stylesXml;
    if (zip.extractTextEntry("xl/styles.xml", stylesXml)) {
        styles = parseXlsxStylesXml(stylesXml);
        stylesXml.clear();
    }

    struct SheetEntryRef { std::string name; std::string zipPath; };
    std::vector<SheetEntryRef> sheetRefs;
    std::string workbookXml;
    if (zip.extractTextEntry("xl/workbook.xml", workbookXml)) {
        size_t pos = 0;
        size_t fallbackIdx = 1;
        while (pos < workbookXml.size()) {
            const size_t lt = workbookXml.find('<', pos);
            if (lt == std::string::npos) break;
            XmlTag tag{};
            if (!parseXmlTag(workbookXml, lt, tag)) { pos = lt + 1; continue; }
            if (!tag.isClosing && tag.localLower == "sheet") {
                std::string name = decodeXmlAttrToUtf8(getXmlAttr(workbookXml, tag.attrStart, tag.closeBracket, "name"));
                const std::string rid = findSheetRelationshipId(
                    workbookXml, tag.attrStart, tag.closeBracket, relTargetByLowerId);
                std::string targetPath;
                auto it = relTargetByLowerId.find(WinUtils::toLower(rid));
                if (it != relTargetByLowerId.end() && zip.hasEntry(it->second)) {
                    targetPath = it->second;
                } else {
                    std::string candidate = "xl/worksheets/sheet" + std::to_string(fallbackIdx) + ".xml";
                    if (zip.hasEntry(candidate)) targetPath = std::move(candidate);
                }
                if (name.empty()) name = "Sheet" + std::to_string(fallbackIdx);
                if (!targetPath.empty()) sheetRefs.push_back({std::move(name), std::move(targetPath)});
                ++fallbackIdx;
            }
            pos = tag.closeBracket + 1;
        }
    }

    if (sheetRefs.empty()) {
        for (size_t i = 1; i <= 24; ++i) {
            std::string candidate = "xl/worksheets/sheet" + std::to_string(i) + ".xml";
            if (zip.hasEntry(candidate)) sheetRefs.push_back({"Sheet" + std::to_string(i), std::move(candidate)});
        }
    }

    result.totalSheetCount = sheetRefs.size();
    result.truncatedSheets = (sheetRefs.size() > maxSheets);
    const size_t limit = (std::min)(sheetRefs.size(), maxSheets);
    std::string sheetXml;
    for (size_t i = 0; i < limit; ++i) {
        if (!zip.extractTextEntry(sheetRefs[i].zipPath, sheetXml)) continue;
        result.sheets.push_back(parseWorksheetXml(
            sheetRefs[i].name, sheetXml, sharedStrings, styles, maxRowsPerSheet, maxColsPerRow));
    }
    result.ok = !result.sheets.empty();
    return result;
}

DocumentPreviewResult OfficeAndPdfPreview::extractDocxOrPptxPreview(
    const std::wstring& filePath,
    const std::string& lowerExt,
    size_t maxChars) {
    DocumentPreviewResult result;
    std::vector<uint8_t> raw;
    if (!readFileBytesZeroLock(filePath, kMaxPreviewArchiveBytes, raw)) return result;
    if (raw.size() >= 8 && std::memcmp(raw.data(), kOle2Signature, 8) == 0) {
        result.encryptedOrUnsupported = isEncryptedOle2Container(raw);
        return result;
    }

    MemoryZipReader zip;
    if (!zip.open(raw)) return result;

    if (lowerExt == "docx" || lowerExt == "docm") {
        std::string mainDocPath = "word/document.xml";
        if (!zip.hasEntry(mainDocPath)) {
            std::string rootRels;
            if (zip.extractTextEntry("_rels/.rels", rootRels)) {
                std::vector<ZipRelEntry> rels;
                parseRelationshipEntries(rootRels, rels);
                for (const auto& rel : rels) {
                    const std::string target = resolveRelativeZipTarget("", rel.target);
                    if (rel.typeLower.find("officedocument") != std::string::npos && !target.empty() && zip.hasEntry(target)) {
                        mainDocPath = target;
                        break;
                    }
                }
            }
        }

        std::unordered_map<std::string, size_t> imageIdxByLowerRid;
        std::string relsXml;
        if (zip.extractTextEntry("word/_rels/document.xml.rels", relsXml)) {
            std::vector<ZipRelEntry> rels;
            parseRelationshipEntries(relsXml, rels);
            for (const auto& rel : rels) {
                if (result.embeddedImages.size() >= 12) break;
                if (rel.id.empty() || rel.typeLower.find("image") == std::string::npos) continue;
                const std::string target = resolveRelativeZipTarget("word/", rel.target);
                if (target.empty()) continue;
                std::string uri = extractZipImageDataUri(zip, target, 6ULL * 1024ULL * 1024ULL);
                if (!uri.empty()) {
                    imageIdxByLowerRid[WinUtils::toLower(rel.id)] = result.embeddedImages.size();
                    result.embeddedImages.push_back(std::move(uri));
                }
            }
        }

        std::string docXml;
        if (!zip.extractTextEntry(mainDocPath, docXml)) return result;
        parseWordDocumentXmlToMarkdown(
            docXml, maxChars, result.markdownText, result.truncated,
            imageIdxByLowerRid.empty() ? nullptr : &imageIdxByLowerRid,
            &result.hasInlineImageMarkers);

        if (result.markdownText.empty()) {
            std::vector<std::string> extraXmlPaths;
            for (const auto& entry : zip.entries()) {
                const std::string lower = WinUtils::toLower(entry.name);
                if ((lower.rfind("word/header", 0) == 0 || lower.rfind("word/footer", 0) == 0 ||
                     lower == "word/footnotes.xml" || lower == "word/endnotes.xml") &&
                    lower.ends_with(".xml")) {
                    extraXmlPaths.push_back(entry.name);
                }
            }
            std::sort(extraXmlPaths.begin(), extraXmlPaths.end());
            std::string partXml, partMd;
            bool partTrunc = false;
            for (const auto& ep : extraXmlPaths) {
                if (result.markdownText.size() >= maxChars) break;
                if (zip.extractTextEntry(ep, partXml)) {
                    parseWordDocumentXmlToMarkdown(partXml, maxChars - result.markdownText.size(), partMd, partTrunc);
                    if (!partMd.empty()) result.markdownText += partMd;
                }
            }
        }

        if (result.embeddedImages.empty()) {
            extractPackageEmbeddedImages(zip, "word/media/", 8, result.embeddedImages);
        }
        result.emptyDocument = result.markdownText.empty() && result.embeddedImages.empty();
        result.ok = true;
        return result;
    }

    if (lowerExt == "pptx" || lowerExt == "pptm" || lowerExt == "ppsx") {
        const auto slideEntries = collectNumberedPptSlides(zip);
        std::string slideXml;
        size_t slideCount = 0;
        for (const auto& [slideNo, entryName] : slideEntries) {
            if (slideCount >= 30 || result.markdownText.size() >= maxChars) {
                result.truncated = true;
                break;
            }
            if (zip.extractTextEntry(entryName, slideXml)) {
                parseSlideXmlToMarkdown(slideXml, slideNo, result.markdownText);
                ++slideCount;
            }
        }
        extractPackageEmbeddedImages(zip, "ppt/media/", 8, result.embeddedImages);
        if (!slideEntries.empty() || zip.hasEntry("ppt/presentation.xml")) {
            result.emptyDocument = result.markdownText.empty() && result.embeddedImages.empty();
            result.ok = true;
        }
        return result;
    }
    return result;
}

namespace {

constexpr size_t kMaxImagesPerSlide = 6;
constexpr size_t kMaxTotalPptImages = 40;
constexpr size_t kMaxSingleSlideImageBytes = 6ULL * 1024ULL * 1024ULL;

struct SlideScanContext {
    const MemoryZipReader& zip;
    const std::unordered_map<std::string, std::string>& imagePathByLowerRid;
    std::unordered_set<std::string>& seenImageKeys;
    std::vector<std::string>& bgImages;
    size_t& ioTotalExtractedImages;
    PresentationSlidePreview& outSlide;
};

void tryExtractImageFromBlipTag(
    std::string_view xmlSlice,
    const XmlTag& tag,
    bool inBackground,
    SlideScanContext& ctx) {
    if (ctx.ioTotalExtractedImages >= kMaxTotalPptImages) return;
    if (!inBackground && ctx.outSlide.images.size() >= kMaxImagesPerSlide) return;
    if (inBackground && ctx.bgImages.size() >= 2) return;

    std::string rid = WinUtils::toLower(decodeXmlAttrToUtf8(getXmlAttr(xmlSlice, tag.attrStart, tag.closeBracket, "embed")));
    if (rid.empty() && tag.localLower == "imagedata") {
        rid = WinUtils::toLower(decodeXmlAttrToUtf8(getXmlAttr(xmlSlice, tag.attrStart, tag.closeBracket, "id")));
    }
    if (rid.empty()) rid = WinUtils::toLower(decodeXmlAttrToUtf8(getXmlAttr(xmlSlice, tag.attrStart, tag.closeBracket, "link")));
    if (rid.empty()) return;

    auto itImg = ctx.imagePathByLowerRid.find(rid);
    if (itImg == ctx.imagePathByLowerRid.end()) return;
    if (!ctx.seenImageKeys.insert(WinUtils::toLower(itImg->second)).second) return;

    std::string uri = extractZipImageDataUri(ctx.zip, itImg->second, kMaxSingleSlideImageBytes);
    if (uri.empty()) return;
    if (inBackground) ctx.bgImages.push_back(std::move(uri));
    else { ctx.outSlide.images.push_back(std::move(uri)); ++ctx.ioTotalExtractedImages; }
}

void scanSlideImagesOnly(std::string_view xmlSlice, int depth, bool inBackground, SlideScanContext& ctx) {
    if (depth > 32) return;
    size_t pos = 0;
    XmlTag tag{};
    while (nextXmlTag(xmlSlice, pos, tag)) {
        if (!tag.isClosing && tag.localLower == "alternatecontent" && !tag.isSelfClosing) {
            size_t afterAc = xmlSlice.size();
            const size_t acClose = findMatchingCloseTag(xmlSlice, pos, "alternatecontent", afterAc);
            std::vector<std::string_view> choices, fallbacks;
            collectAlternateContentBranches(xmlSlice.substr(pos, acClose - pos), choices, fallbacks);
            const size_t prevFg = ctx.outSlide.images.size(), prevBg = ctx.bgImages.size();
            for (auto c : choices) scanSlideImagesOnly(c, depth + 1, inBackground, ctx);
            if (ctx.outSlide.images.size() == prevFg && ctx.bgImages.size() == prevBg) {
                for (auto fb : fallbacks) scanSlideImagesOnly(fb, depth + 1, inBackground, ctx);
            }
            pos = afterAc;
        } else if (!tag.isClosing && (tag.localLower == "blip" || tag.localLower == "imagedata")) {
            tryExtractImageFromBlipTag(xmlSlice, tag, inBackground, ctx);
        }
    }
}

void scanSlideXmlSlice(std::string_view slice, int depth, bool inBackground, SlideScanContext& ctx) {
    if (depth > 32) return;
    size_t pos = 0;
    XmlTag tag{};
    while (nextXmlTag(slice, pos, tag)) {
        if (!tag.isClosing && tag.localLower == "alternatecontent" && !tag.isSelfClosing) {
            size_t afterAc = slice.size();
            const size_t acClose = findMatchingCloseTag(slice, pos, "alternatecontent", afterAc);
            std::vector<std::string_view> choices, fallbacks;
            collectAlternateContentBranches(slice.substr(pos, acClose - pos), choices, fallbacks);
            const size_t pT = ctx.outSlide.title.size(), pB = ctx.outSlide.bodyBlocks.size(),
                         pTb = ctx.outSlide.tables.size(), pI = ctx.outSlide.images.size(), pBg = ctx.bgImages.size();
            for (auto c : choices) scanSlideXmlSlice(c, depth + 1, inBackground, ctx);
            if (ctx.outSlide.title.size() == pT && ctx.outSlide.bodyBlocks.size() == pB &&
                ctx.outSlide.tables.size() == pTb && ctx.outSlide.images.size() == pI && ctx.bgImages.size() == pBg) {
                for (auto fb : fallbacks) scanSlideXmlSlice(fb, depth + 1, inBackground, ctx);
            }
            pos = afterAc;
        } else if (!tag.isClosing && tag.localLower == "bg" && !tag.isSelfClosing) {
            size_t afterBg = slice.size();
            const size_t bgClose = findMatchingCloseTag(slice, pos, "bg", afterBg);
            scanSlideImagesOnly(slice.substr(pos, bgClose - pos), depth + 1, true, ctx);
            pos = afterBg;
        } else if (!tag.isClosing && tag.localLower == "grpsp" && !tag.isSelfClosing) {
            size_t afterGrp = slice.size();
            const size_t grpClose = findMatchingCloseTag(slice, pos, "grpsp", afterGrp);
            scanSlideXmlSlice(slice.substr(pos, grpClose - pos), depth + 1, inBackground, ctx);
            pos = afterGrp;
        } else if (!tag.isClosing && tag.localLower == "sp" && !tag.isSelfClosing) {
            size_t afterSp = slice.size();
            const size_t spClose = findMatchingCloseTag(slice, pos, "sp", afterSp);
            std::string_view spInner = slice.substr(pos, spClose - pos);
            if (!inBackground) {
                bool isTitlePh = false, isSlideNumOrFooter = false;
                size_t scanPh = 0;
                XmlTag phTag{};
                while (nextXmlTag(spInner, scanPh, phTag)) {
                    if (!phTag.isClosing && phTag.localLower == "ph") {
                        const std::string phType = WinUtils::toLower(decodeXmlAttrToUtf8(getXmlAttr(spInner, phTag.attrStart, phTag.closeBracket, "type")));
                        if (phType == "title" || phType == "ctrtitle") isTitlePh = true;
                        else if (phType == "sldnum" || phType == "dt" || phType == "ftr") isSlideNumOrFooter = true;
                        break;
                    }
                }
                if (!isSlideNumOrFooter) {
                    std::vector<std::string> lines;
                    extractDrawingParagraphs(spInner, lines);
                    for (auto& ln : lines) {
                        if (isTitlePh && ctx.outSlide.title.empty()) ctx.outSlide.title = std::move(ln);
                        else if (ctx.outSlide.bodyBlocks.size() < 40) ctx.outSlide.bodyBlocks.push_back(std::move(ln));
                    }
                }
            }
            scanSlideImagesOnly(spInner, depth + 1, inBackground, ctx);
            pos = afterSp;
        } else if (!tag.isClosing && tag.localLower == "tbl" && !tag.isSelfClosing && ctx.outSlide.tables.size() < 4) {
            size_t afterTbl = slice.size();
            const size_t tblClose = findMatchingCloseTag(slice, pos, "tbl", afterTbl);
            std::string_view tblInner = slice.substr(pos, tblClose - pos);
            PresentationSlideTable tbl;
            size_t trScan = 0;
            XmlTag trTag{};
            while (tbl.rows.size() < 24 && nextXmlTag(tblInner, trScan, trTag)) {
                if (trTag.isClosing || trTag.localLower != "tr" || trTag.isSelfClosing) continue;
                size_t afterTr = tblInner.size();
                const size_t trClose = findMatchingCloseTag(tblInner, trScan, "tr", afterTr);
                std::string_view trInner = tblInner.substr(trScan, trClose - trScan);
                std::vector<std::string> cells;
                size_t tcScan = 0;
                XmlTag tcTag{};
                while (cells.size() < 12 && nextXmlTag(trInner, tcScan, tcTag)) {
                    if (tcTag.isClosing || tcTag.localLower != "tc" || tcTag.isSelfClosing) continue;
                    size_t afterTc = trInner.size();
                    const size_t tcClose = findMatchingCloseTag(trInner, tcScan, "tc", afterTc);
                    std::string_view tcInner = trInner.substr(tcScan, tcClose - tcScan);
                    std::vector<std::string> cellLines;
                    extractDrawingParagraphs(tcInner, cellLines);
                    std::string joined;
                    for (size_t k = 0; k < cellLines.size(); ++k) { if (k > 0) joined += " "; joined += cellLines[k]; }
                    cells.push_back(std::move(joined));
                    scanSlideImagesOnly(tcInner, depth + 1, inBackground, ctx);
                    tcScan = afterTc;
                }
                if (!cells.empty()) tbl.rows.push_back(std::move(cells));
                trScan = afterTr;
            }
            if (!tbl.rows.empty()) ctx.outSlide.tables.push_back(std::move(tbl));
            pos = afterTbl;
        } else if (!tag.isClosing && (tag.localLower == "blip" || tag.localLower == "imagedata")) {
            tryExtractImageFromBlipTag(slice, tag, inBackground, ctx);
        }
    }
}

void parseStructuredSlideXml(
    std::string_view slideXml,
    const MemoryZipReader& zip,
    const std::string& slideEntryName,
    int slideNumber,
    size_t& ioTotalExtractedImages,
    PresentationSlidePreview& outSlide) {
    outSlide = PresentationSlidePreview{};
    outSlide.slideNumber = slideNumber;

    std::unordered_map<std::string, std::string> imagePathByLowerRid;
    std::vector<std::string> slideRelImagePaths;
    std::string notesZipPath;
    std::string slideLayoutZipPath;
    {
        const size_t slash = slideEntryName.rfind('/');
        const std::string dir = (slash != std::string::npos) ? slideEntryName.substr(0, slash + 1) : std::string("ppt/slides/");
        const std::string file = (slash != std::string::npos) ? slideEntryName.substr(slash + 1) : slideEntryName;
        std::string relsXml;
        if (zip.extractTextEntry(dir + "_rels/" + file + ".rels", relsXml)) {
            std::vector<ZipRelEntry> rels;
            parseRelationshipEntries(relsXml, rels);
            for (const auto& rel : rels) {
                const std::string resolved = resolveRelativeZipTarget(dir, rel.target);
                if (resolved.empty()) continue;
                if (rel.typeLower.find("image") != std::string::npos) {
                    if (!rel.id.empty()) imagePathByLowerRid[WinUtils::toLower(rel.id)] = resolved;
                    slideRelImagePaths.push_back(resolved);
                } else if (rel.typeLower.find("notesslide") != std::string::npos && notesZipPath.empty()) {
                    notesZipPath = resolved;
                } else if (rel.typeLower.find("slidelayout") != std::string::npos && slideLayoutZipPath.empty()) {
                    slideLayoutZipPath = resolved;
                }
            }
        }
    }

    std::unordered_set<std::string> seenImageKeys;
    std::vector<std::string> bgImages;
    SlideScanContext ctx{zip, imagePathByLowerRid, seenImageKeys, bgImages, ioTotalExtractedImages, outSlide};
    scanSlideXmlSlice(slideXml, 0, false, ctx);

    for (auto& bgUri : bgImages) {
        if (outSlide.images.size() >= kMaxImagesPerSlide || ioTotalExtractedImages >= kMaxTotalPptImages) break;
        outSlide.images.push_back(std::move(bgUri));
        ++ioTotalExtractedImages;
    }

    // 单页无图兜底：先尝试本页关系直接关联图片，再检查 slideLayout 背景/版式图片
    if (outSlide.images.empty() && ioTotalExtractedImages < kMaxTotalPptImages) {
        for (const auto& relPath : slideRelImagePaths) {
            if (outSlide.images.size() >= kMaxImagesPerSlide || ioTotalExtractedImages >= kMaxTotalPptImages) break;
            if (!seenImageKeys.insert(WinUtils::toLower(relPath)).second) continue;
            std::string uri = extractZipImageDataUri(zip, relPath, kMaxSingleSlideImageBytes);
            if (!uri.empty()) {
                outSlide.images.push_back(std::move(uri));
                ++ioTotalExtractedImages;
            }
        }
    }
    if (outSlide.images.empty() && !slideLayoutZipPath.empty() && ioTotalExtractedImages < kMaxTotalPptImages) {
        std::string layoutXml;
        if (zip.extractTextEntry(slideLayoutZipPath, layoutXml)) {
            const size_t slash = slideLayoutZipPath.rfind('/');
            const std::string lDir = (slash != std::string::npos) ? slideLayoutZipPath.substr(0, slash + 1) : std::string("ppt/slideLayouts/");
            const std::string lFile = (slash != std::string::npos) ? slideLayoutZipPath.substr(slash + 1) : slideLayoutZipPath;
            std::unordered_map<std::string, std::string> layoutImgByRid;
            std::string lRelsXml;
            if (zip.extractTextEntry(lDir + "_rels/" + lFile + ".rels", lRelsXml)) {
                std::vector<ZipRelEntry> lRels;
                parseRelationshipEntries(lRelsXml, lRels);
                for (const auto& rel : lRels) {
                    if (!rel.id.empty() && rel.typeLower.find("image") != std::string::npos) {
                        const std::string resolved = resolveRelativeZipTarget(lDir, rel.target);
                        if (!resolved.empty()) layoutImgByRid[WinUtils::toLower(rel.id)] = resolved;
                    }
                }
            }
            if (!layoutImgByRid.empty()) {
                std::vector<std::string> layoutBgImgs;
                SlideScanContext lCtx{zip, layoutImgByRid, seenImageKeys, layoutBgImgs, ioTotalExtractedImages, outSlide};
                scanSlideImagesOnly(layoutXml, 0, true, lCtx);
                for (auto& uri : layoutBgImgs) {
                    if (outSlide.images.size() >= kMaxImagesPerSlide || ioTotalExtractedImages >= kMaxTotalPptImages) break;
                    outSlide.images.push_back(std::move(uri));
                    ++ioTotalExtractedImages;
                }
            }
        }
    }

    if (outSlide.title.empty() && !outSlide.bodyBlocks.empty() && outSlide.bodyBlocks.front().size() <= 160) {
        outSlide.title = std::move(outSlide.bodyBlocks.front());
        outSlide.bodyBlocks.erase(outSlide.bodyBlocks.begin());
    }

    if (!notesZipPath.empty()) {
        std::string notesXml;
        if (zip.extractTextEntry(notesZipPath, notesXml)) {
            std::vector<std::string> noteLines;
            extractDrawingParagraphs(notesXml, noteLines);
            for (const auto& ln : noteLines) {
                bool allDigits = !ln.empty();
                for (char c : ln) {
                    if (c < '0' || c > '9') { allDigits = false; break; }
                }
                if (allDigits && ln.size() <= 4) continue;
                if (!outSlide.notes.empty()) outSlide.notes.push_back('\n');
                outSlide.notes += ln;
            }
        }
    }
}

// ── 零依赖 OLE2 / CFBF (.ppt PowerPoint 97-2003) 二进制容器与幻灯片解析器 ────
uint16_t readLe16(const uint8_t* p) noexcept {
    uint16_t v = 0; std::memcpy(&v, p, sizeof(v)); return v;
}
uint32_t readLe32(const uint8_t* p) noexcept {
    uint32_t v = 0; std::memcpy(&v, p, sizeof(v)); return v;
}
uint64_t readLe64(const uint8_t* p) noexcept {
    uint64_t v = 0; std::memcpy(&v, p, sizeof(v)); return v;
}

class Ole2CompoundFileReader {
public:
    struct DirEntry {
        std::string nameLower;
        uint8_t objectType = 0;
        uint32_t startSector = 0xFFFFFFFEu;
        uint64_t streamSize = 0;
    };

    bool open(const std::vector<uint8_t>& buffer) {
        m_data = buffer.data();
        m_size = buffer.size();
        m_fat.clear();
        m_miniFat.clear();
        m_miniStream.clear();
        m_entries.clear();
        if (!m_data || m_size < 512 || std::memcmp(m_data, kOle2Signature, 8) != 0) return false;
        if (readLe16(m_data + 0x1C) != 0xFFFEu) return false;

        m_majorVersion = readLe16(m_data + 0x1A);
        const uint16_t sectorShift = readLe16(m_data + 0x1E);
        const uint16_t miniShift = readLe16(m_data + 0x20);
        if (sectorShift != 9u && sectorShift != 12u) return false;
        if (miniShift < 4u || miniShift > sectorShift) return false;

        m_sectorSize = size_t{1} << sectorShift;
        m_miniSectorSize = size_t{1} << miniShift;
        if (m_size < m_sectorSize) return false;
        m_maxSectors = (m_size - m_sectorSize) / m_sectorSize;
        if (m_maxSectors == 0) return false;

        const uint32_t numFatSectors = readLe32(m_data + 0x2C);
        const uint32_t firstDirSector = readLe32(m_data + 0x30);
        m_miniStreamCutoff = readLe32(m_data + 0x38);
        const uint32_t firstMiniFatSector = readLe32(m_data + 0x3C);
        const uint32_t numMiniFatSectors = readLe32(m_data + 0x40);
        uint32_t difatSec = readLe32(m_data + 0x44);
        const uint32_t numDifatSectors = readLe32(m_data + 0x48);

        static constexpr uint32_t kMaxRegSect = 0xFFFFFFFAu;
        std::vector<uint32_t> fatSectorIds;
        const size_t fatCap = (std::min<size_t>)(numFatSectors ? numFatSectors : 109u, 131072u);
        for (size_t i = 0; i < 109u && fatSectorIds.size() < fatCap; ++i) {
            const uint32_t s = readLe32(m_data + 0x4C + i * 4u);
            if (s <= kMaxRegSect && s < m_maxSectors) fatSectorIds.push_back(s);
        }
        std::unordered_set<uint32_t> visitedDifat;
        const size_t entriesPerDifat = (m_sectorSize / 4u) - 1u;
        for (uint32_t step = 0; step < (std::min<uint32_t>)(numDifatSectors, 4096u) &&
             difatSec <= kMaxRegSect && difatSec < m_maxSectors && fatSectorIds.size() < fatCap; ++step) {
            if (!visitedDifat.insert(difatSec).second) break;
            const uint8_t* secPtr = sectorPtr(difatSec);
            if (!secPtr) break;
            for (size_t i = 0; i < entriesPerDifat && fatSectorIds.size() < fatCap; ++i) {
                const uint32_t s = readLe32(secPtr + i * 4u);
                if (s <= kMaxRegSect && s < m_maxSectors) fatSectorIds.push_back(s);
            }
            difatSec = readLe32(secPtr + entriesPerDifat * 4u);
        }
        if (fatSectorIds.empty()) return false;

        const size_t entriesPerFat = m_sectorSize / 4u;
        m_fat.reserve((std::min<size_t>)(fatSectorIds.size() * entriesPerFat, m_maxSectors + entriesPerFat));
        for (uint32_t fs : fatSectorIds) {
            const uint8_t* ptr = sectorPtr(fs);
            if (!ptr) continue;
            for (size_t i = 0; i < entriesPerFat; ++i) m_fat.push_back(readLe32(ptr + i * 4u));
        }
        if (m_fat.empty()) return false;

        std::vector<uint8_t> dirBytes;
        if (!readSectorChain(firstDirSector, 8ULL * 1024ULL * 1024ULL, dirBytes) || dirBytes.size() < 128) {
            return false;
        }
        const DirEntry* rootEntry = nullptr;
        for (size_t off = 0; off + 128 <= dirBytes.size(); off += 128) {
            const uint8_t* e = dirBytes.data() + off;
            const uint8_t objType = e[66];
            if (objType == 0) continue;
            const uint16_t nameByteLen = readLe16(e + 64);
            std::string nameUtf8;
            if (nameByteLen >= 2 && nameByteLen <= 64 && (nameByteLen % 2u) == 0) {
                size_t wLen = nameByteLen / 2u;
                std::wstring wName;
                wName.reserve(wLen);
                for (size_t k = 0; k < wLen; ++k) {
                    const wchar_t ch = static_cast<wchar_t>(readLe16(e + k * 2u));
                    if (ch == L'\0') break;
                    wName.push_back(ch);
                }
                nameUtf8 = WinUtils::toLower(WinUtils::wstringToUtf8(wName));
            }
            DirEntry de;
            de.nameLower = std::move(nameUtf8);
            de.objectType = objType;
            de.startSector = readLe32(e + 116);
            de.streamSize = (m_majorVersion >= 4) ? readLe64(e + 120) : static_cast<uint64_t>(readLe32(e + 120));
            m_entries.push_back(std::move(de));
            if (objType == 5 && !rootEntry) rootEntry = &m_entries.back();
        }
        // Re-locate rootEntry safely after vector growth
        rootEntry = nullptr;
        for (const auto& de : m_entries) {
            if (de.objectType == 5) { rootEntry = &de; break; }
        }
        if (firstMiniFatSector <= kMaxRegSect && numMiniFatSectors > 0) {
            std::vector<uint8_t> mfBytes;
            const size_t mfCap = (std::min<size_t>)(static_cast<size_t>(numMiniFatSectors) * m_sectorSize, 4ULL * 1024ULL * 1024ULL);
            if (readSectorChain(firstMiniFatSector, mfCap, mfBytes)) {
                m_miniFat.reserve(mfBytes.size() / 4u);
                for (size_t i = 0; i + 4 <= mfBytes.size(); i += 4) m_miniFat.push_back(readLe32(mfBytes.data() + i));
            }
        }
        if (rootEntry && rootEntry->streamSize > 0 && rootEntry->startSector <= kMaxRegSect) {
            const size_t cap = static_cast<size_t>((std::min<uint64_t>)(rootEntry->streamSize, 16ULL * 1024ULL * 1024ULL));
            if (readSectorChain(rootEntry->startSector, cap, m_miniStream) && m_miniStream.size() > cap) {
                m_miniStream.resize(cap);
            }
        }
        return !m_entries.empty();
    }

    bool hasEntry(std::string_view lowerName) const noexcept {
        for (const auto& e : m_entries) {
            if (e.nameLower == lowerName) return true;
        }
        return false;
    }

    bool readStream(std::string_view lowerName, std::vector<uint8_t>& out, size_t maxBytes) const {
        out.clear();
        const DirEntry* found = nullptr;
        for (const auto& e : m_entries) {
            if (e.objectType == 2 && e.nameLower == lowerName) { found = &e; break; }
        }
        if (!found) return false;
        if (found->streamSize == 0) return true;
        const size_t targetLen = static_cast<size_t>((std::min<uint64_t>)(found->streamSize, maxBytes));
        if (found->streamSize < m_miniStreamCutoff && !m_miniStream.empty() && !m_miniFat.empty()) {
            const size_t maxMiniSects = m_miniStream.size() / m_miniSectorSize;
            std::vector<uint8_t> visited(m_miniFat.size(), 0);
            uint32_t sec = found->startSector;
            out.reserve(targetLen);
            while (sec <= 0xFFFFFFFAu && sec < m_miniFat.size() && sec < maxMiniSects && out.size() < targetLen) {
                if (visited[sec]) break;
                visited[sec] = 1;
                const size_t off = static_cast<size_t>(sec) * m_miniSectorSize;
                const size_t copyNow = (std::min<size_t>)(m_miniSectorSize, targetLen - out.size());
                out.insert(out.end(), m_miniStream.data() + off, m_miniStream.data() + off + copyNow);
                sec = m_miniFat[sec];
            }
            return !out.empty();
        }
        if (!readSectorChain(found->startSector, targetLen, out)) return false;
        if (out.size() > targetLen) out.resize(targetLen);
        return !out.empty();
    }

private:
    const uint8_t* sectorPtr(uint32_t sec) const noexcept {
        if (sec >= m_maxSectors) return nullptr;
        const uint64_t off = (static_cast<uint64_t>(sec) + 1ULL) * static_cast<uint64_t>(m_sectorSize);
        if (off > m_size || m_size - off < m_sectorSize) return nullptr;
        return m_data + off;
    }

    bool readSectorChain(uint32_t startSec, size_t maxBytes, std::vector<uint8_t>& out) const {
        out.clear();
        if (startSec > 0xFFFFFFFAu || startSec >= m_fat.size() || startSec >= m_maxSectors) return false;
        std::vector<uint8_t> visited(m_fat.size(), 0);
        uint32_t sec = startSec;
        const size_t maxSteps = (maxBytes / m_sectorSize) + 2u;
        size_t steps = 0;
        while (sec <= 0xFFFFFFFAu && sec < m_fat.size() && sec < m_maxSectors &&
               out.size() < maxBytes && steps < maxSteps) {
            if (visited[sec]) break;
            visited[sec] = 1;
            const uint8_t* ptr = sectorPtr(sec);
            if (!ptr) break;
            const size_t take = (std::min<size_t>)(m_sectorSize, maxBytes - out.size());
            out.insert(out.end(), ptr, ptr + take);
            sec = m_fat[sec];
            ++steps;
        }
        return !out.empty();
    }

    const uint8_t* m_data = nullptr;
    size_t m_size = 0;
    uint16_t m_majorVersion = 3;
    size_t m_sectorSize = 512;
    size_t m_miniSectorSize = 64;
    size_t m_maxSectors = 0;
    uint32_t m_miniStreamCutoff = 4096;
    std::vector<uint32_t> m_fat;
    std::vector<uint32_t> m_miniFat;
    std::vector<uint8_t> m_miniStream;
    std::vector<DirEntry> m_entries;
};

std::string decodeCp1252ToUtf8(const uint8_t* data, size_t len) {
    if (!data || len == 0) return {};
    const UINT cp = IsValidCodePage(1252) ? 1252u : CP_ACP;
    const int wLen = MultiByteToWideChar(
        cp, 0, reinterpret_cast<const char*>(data), static_cast<int>(len), nullptr, 0);
    if (wLen > 0) {
        std::wstring wide(static_cast<size_t>(wLen), L'\0');
        MultiByteToWideChar(
            cp, 0, reinterpret_cast<const char*>(data), static_cast<int>(len), wide.data(), wLen);
        return WinUtils::wstringToUtf8(wide);
    }
    std::string out;
    out.reserve(len);
    for (size_t i = 0; i < len; ++i) appendUnicodeCpAsUtf8(data[i], out);
    return out;
}

bool isLegacyPptMasterPlaceholderNoise(std::string_view text) {
    const std::string lower = WinUtils::toLower(std::string(text));
    static constexpr std::string_view kNoiseNeedles[] = {
        "click to edit master", "click to add title", "click to add subtitle",
        "click to add text", "click to add first slide", "second level", "third level",
        "fourth level", "fifth level",
        "\xE5\x8D\x95\xE5\x87\xBB\xE6\xAD\xA4\xE5\xA4\x84\xE7\xBC\x96\xE8\xBE\x91\xE6\xAF\x8D\xE7\x89\x88", // 单击此处编辑母版
        "\xE5\x8D\x95\xE5\x87\xBB\xE6\xAD\xA4\xE5\xA4\x84\xE6\xB7\xBB\xE5\x8A\xA0\xE6\xA0\x87\xE9\xA2\x98", // 单击此处添加标题
        "\xE5\x8D\x95\xE5\x87\xBB\xE6\xAD\xA4\xE5\xA4\x84\xE6\xB7\xBB\xE5\x8A\xA0\xE5\x89\xAF\xE6\xA0\x87\xE9\xA2\x98", // 单击此处添加副标题
        "\xE5\x8D\x95\xE5\x87\xBB\xE6\xAD\xA4\xE5\xA4\x84\xE6\xB7\xBB\xE5\x8A\xA0\xE6\x96\x87\xE6\x9C\xAC" // 单击此处添加文本
    };
    for (std::string_view n : kNoiseNeedles) {
        if (lower.find(n) != std::string::npos) return true;
    }
    return lower == "*" || lower == "#";
}

void splitAndAppendLegacyPptText(
    std::string_view rawUtf8,
    bool isTitleHint,
    PresentationSlidePreview& targetSlide) {
    std::string norm;
    norm.reserve(rawUtf8.size());
    for (size_t i = 0; i < rawUtf8.size(); ++i) {
        const unsigned char ch = static_cast<unsigned char>(rawUtf8[i]);
        if (ch == '\r' || ch == 0x0Bu) {
            norm.push_back('\n');
            if (ch == '\r' && i + 1 < rawUtf8.size() && rawUtf8[i + 1] == '\n') ++i;
        } else if (ch >= 0x20u || ch == '\n' || ch == '\t') {
            norm.push_back(static_cast<char>(ch));
        }
    }
    size_t pos = 0;
    while (pos <= norm.size()) {
        const size_t nl = norm.find('\n', pos);
        const size_t end = (nl == std::string::npos) ? norm.size() : nl;
        size_t s = pos, e = end;
        while (s < e && std::isspace(static_cast<unsigned char>(norm[s]))) ++s;
        while (e > s && std::isspace(static_cast<unsigned char>(norm[e - 1]))) --e;
        if (e > s) {
            std::string line = norm.substr(s, e - s);
            if (!isLegacyPptMasterPlaceholderNoise(line)) {
                const bool dupTitle = (line == targetSlide.title);
                bool dupBody = false;
                for (const auto& b : targetSlide.bodyBlocks) {
                    if (b == line) { dupBody = true; break; }
                }
                if (!dupTitle && !dupBody) {
                    if (isTitleHint && targetSlide.title.empty()) targetSlide.title = std::move(line);
                    else if (targetSlide.bodyBlocks.size() < 40) targetSlide.bodyBlocks.push_back(std::move(line));
                }
            }
        }
        if (nl == std::string::npos) break;
        pos = nl + 1;
    }
}

void extractLegacyPptPictures(const std::vector<uint8_t>& picStream, std::vector<std::string>& outImages) {
    outImages.clear();
    if (picStream.size() < 16) return;
    static constexpr size_t kMaxLegacyImages = 24;
    auto pushImageBytes = [&](const uint8_t* ptr, size_t len, std::string_view mime) {
        if (outImages.size() >= kMaxLegacyImages || !ptr || len < 16 || len > kMaxSingleSlideImageBytes) return;
        std::string uri = encodeBinaryImageDataUri(ptr, len, mime);
        if (!uri.empty()) outImages.push_back(std::move(uri));
    };

    // 1. 优先按 OfficeArt BLIP 记录边界解析 (0xF01D/0xF02A JPEG, 0xF01E PNG)
    size_t off = 0;
    while (off + 8 <= picStream.size() && outImages.size() < kMaxLegacyImages) {
        const uint16_t recType = readLe16(picStream.data() + off + 2);
        const uint32_t recLen = readLe32(picStream.data() + off + 4);
        if (recType < 0xF000u || recLen > picStream.size() - (off + 8)) break;
        const uint8_t* payload = picStream.data() + off + 8;
        if (recType == 0xF01Eu || recType == 0xF01Du || recType == 0xF02Au) {
            const size_t probe = (std::min<size_t>)(recLen, 64u);
            for (size_t k = 0; k + 8 <= probe; ++k) {
                if (recType == 0xF01Eu && payload[k] == 0x89 && payload[k + 1] == 'P' &&
                    payload[k + 2] == 'N' && payload[k + 3] == 'G' &&
                    payload[k + 4] == 0x0D && payload[k + 5] == 0x0A &&
                    payload[k + 6] == 0x1A && payload[k + 7] == 0x0A) {
                    pushImageBytes(payload + k, recLen - k, "image/png");
                    break;
                }
                if ((recType == 0xF01Du || recType == 0xF02Au) &&
                    payload[k] == 0xFF && payload[k + 1] == 0xD8 && payload[k + 2] == 0xFF) {
                    pushImageBytes(payload + k, recLen - k, "image/jpeg");
                    break;
                }
            }
        }
        off += 8u + static_cast<size_t>(recLen);
    }

    // 2. 若非标准 0-offset BLIP 流，回退按 PNG/JPEG 签名精准切块
    if (outImages.empty()) {
        size_t pos = 0;
        while (pos + 16 < picStream.size() && outImages.size() < kMaxLegacyImages) {
            if (picStream[pos] == 0x89 && picStream[pos + 1] == 'P' && picStream[pos + 2] == 'N' &&
                picStream[pos + 3] == 'G' && picStream[pos + 4] == 0x0D && picStream[pos + 5] == 0x0A &&
                picStream[pos + 6] == 0x1A && picStream[pos + 7] == 0x0A) {
                size_t cur = pos + 8;
                bool foundIend = false;
                while (cur + 12 <= picStream.size() && (cur - pos) < kMaxSingleSlideImageBytes) {
                    const uint32_t cLen = (uint32_t(picStream[cur]) << 24) | (uint32_t(picStream[cur + 1]) << 16) |
                                          (uint32_t(picStream[cur + 2]) << 8) | uint32_t(picStream[cur + 3]);
                    if (cLen > picStream.size() - cur - 12) break;
                    const bool isIend = (std::memcmp(picStream.data() + cur + 4, "IEND", 4) == 0);
                    cur += 12u + cLen;
                    if (isIend) { foundIend = true; break; }
                }
                if (foundIend) {
                    pushImageBytes(picStream.data() + pos, cur - pos, "image/png");
                    pos = cur;
                    continue;
                }
            } else if (picStream[pos] == 0xFF && picStream[pos + 1] == 0xD8 && picStream[pos + 2] == 0xFF) {
                size_t cur = pos + 3;
                const size_t endCap = (std::min<size_t>)(picStream.size(), pos + kMaxSingleSlideImageBytes);
                bool foundEoi = false;
                while (cur + 1 < endCap) {
                    if (picStream[cur] == 0xFF && picStream[cur + 1] == 0xD9) {
                        cur += 2;
                        foundEoi = true;
                        break;
                    }
                    ++cur;
                }
                if (foundEoi && cur - pos >= 32) {
                    pushImageBytes(picStream.data() + pos, cur - pos, "image/jpeg");
                    pos = cur;
                    continue;
                }
            }
            ++pos;
        }
    }
}

struct LegacyPptParseState {
    bool encrypted = false;
    double aspectRatio = 4.0 / 3.0;
    std::vector<PresentationSlidePreview> listSlides;
    std::vector<PresentationSlidePreview> directSlides;
    std::vector<std::string> notesList;
    PresentationSlidePreview orphanSlide;
};

void walkLegacyPptRecords(
    const uint8_t* data,
    size_t len,
    int depth,
    int scopeKind, // 0=root, 1=listSlides, 2=directSlide, 3=notes, 4=master(skip)
    int currentTextType,
    LegacyPptParseState& st) {
    if (depth > 24 || st.encrypted || scopeKind == 4) return;
    size_t off = 0;
    int textType = currentTextType;
    while (off + 8 <= len && !st.encrypted) {
        const uint16_t verInst = readLe16(data + off);
        const uint16_t recType = readLe16(data + off + 2);
        const uint32_t recLen = readLe32(data + off + 4);
        if (recLen > len - (off + 8)) break;
        const uint8_t* body = data + off + 8;
        const uint16_t recVer = verInst & 0x000Fu;
        const uint16_t recInst = (verInst >> 4) & 0x0FFFu;

        if (recType == 0x2F18u) { // RT_DocumentEncryptionAtom
            st.encrypted = true;
            return;
        }
        if (recType == 0x03E9u && recLen >= 8) { // RT_DocumentAtom (slideSize x, y)
            const int32_t sx = static_cast<int32_t>(readLe32(body));
            const int32_t sy = static_cast<int32_t>(readLe32(body + 4));
            if (sx > 100 && sy > 100) st.aspectRatio = std::clamp(double(sx) / double(sy), 1.0, 2.5);
        } else if (recType == 0x03F8u) { // RT_MainMaster -> 跳过母版噪音
            off += 8u + recLen;
            continue;
        } else if (recType == 0x0FF0u) { // RT_SlideListWithText
            const int subScope = (recInst == 0) ? 1 : (recInst == 2 ? 3 : 4);
            walkLegacyPptRecords(body, recLen, depth + 1, subScope, 4, st);
        } else if (recType == 0x03EEu) { // RT_Slide
            st.directSlides.emplace_back();
            walkLegacyPptRecords(body, recLen, depth + 1, 2, 4, st);
        } else if (recType == 0x03F0u) { // RT_Notes
            st.notesList.emplace_back();
            walkLegacyPptRecords(body, recLen, depth + 1, 3, 2, st);
        } else if (recType == 0x03F3u) { // RT_SlidePersistAtom
            if (scopeKind == 1) st.listSlides.emplace_back();
            else if (scopeKind == 3) st.notesList.emplace_back();
            textType = 4;
        } else if (recType == 0x0F9Fu && recLen >= 4) { // RT_TextHeaderAtom
            textType = static_cast<int>(readLe32(body));
        } else if (recType == 0x0FA0u || recType == 0x0FA8u) { // RT_TextCharsAtom / RT_TextBytesAtom
            std::string utf8;
            if (recType == 0x0FA0u) {
                const size_t chars = recLen / 2u;
                std::wstring wide;
                wide.reserve(chars);
                for (size_t i = 0; i < chars; ++i) wide.push_back(static_cast<wchar_t>(readLe16(body + i * 2u)));
                utf8 = WinUtils::wstringToUtf8(wide);
            } else {
                utf8 = decodeCp1252ToUtf8(body, recLen);
            }
            if (!utf8.empty()) {
                const bool isTitle = (textType == 0 || textType == 6);
                if (scopeKind == 1) {
                    if (st.listSlides.empty()) st.listSlides.emplace_back();
                    splitAndAppendLegacyPptText(utf8, isTitle, st.listSlides.back());
                } else if (scopeKind == 2 && !st.directSlides.empty()) {
                    splitAndAppendLegacyPptText(utf8, isTitle, st.directSlides.back());
                } else if (scopeKind == 3) {
                    if (st.notesList.empty()) st.notesList.emplace_back();
                    PresentationSlidePreview tmp;
                    splitAndAppendLegacyPptText(utf8, false, tmp);
                    for (const auto& ln : tmp.bodyBlocks) {
                        if (!st.notesList.back().empty()) st.notesList.back().push_back('\n');
                        st.notesList.back() += ln;
                    }
                } else if (scopeKind == 0) {
                    splitAndAppendLegacyPptText(utf8, isTitle, st.orphanSlide);
                }
            }
        } else if (recVer == 0x0Fu) {
            walkLegacyPptRecords(body, recLen, depth + 1, scopeKind, textType, st);
        }
        off += 8u + static_cast<size_t>(recLen);
    }
}

DocumentPreviewResult runLegacyIFilterOnCurrentThread(
    PfnLoadIFilter loadIFilter,
    const std::wstring& filePath,
    size_t maxChars) {
    DocumentPreviewResult res;
    const HRESULT hrCo = CoInitializeEx(nullptr, COINIT_MULTITHREADED);
    const bool needUninit = SUCCEEDED(hrCo);
    void* rawFilter = nullptr;
    if (SUCCEEDED(sehCallLoadIFilter(loadIFilter, filePath.c_str(), &rawFilter)) && rawFilter) {
        auto* pFilter = static_cast<IFilter*>(rawFilter);
        ULONG flags = 0;
        const ULONG initFlags = IFILTER_INIT_CANON_PARAGRAPHS | IFILTER_INIT_HARD_LINE_BREAKS | IFILTER_INIT_CANON_SPACES;
        if (SUCCEEDED(sehCallIFilterInit(pFilter, initFlags, &flags))) {
            std::wstring wideAcc;
            wideAcc.reserve(16384);
            WCHAR chunkBuf[8192];
            STAT_CHUNK stat{};
            while (wideAcc.size() < maxChars) {
                if (sehCallIFilterGetChunk(pFilter, &stat) != S_OK) break;
                if ((stat.flags & CHUNK_TEXT) == 0) continue;
                if (!wideAcc.empty() && wideAcc.back() != L'\n') wideAcc.push_back(L'\n');
                while (wideAcc.size() < maxChars) {
                    ULONG cwc = static_cast<ULONG>(std::size(chunkBuf));
                    const HRESULT hrText = sehCallIFilterGetText(pFilter, &cwc, chunkBuf);
                    if (SUCCEEDED(hrText) && cwc > 0) wideAcc.append(chunkBuf, cwc);
                    if (hrText == FILTER_S_LAST_TEXT || FAILED(hrText) || cwc == 0) break;
                }
            }
            if (wideAcc.size() >= maxChars) res.truncated = true;
            res.markdownText = WinUtils::wstringToUtf8(wideAcc);
            while (!res.markdownText.empty() && std::isspace(static_cast<unsigned char>(res.markdownText.back()))) {
                res.markdownText.pop_back();
            }
            res.ok = !res.markdownText.empty();
        }
        sehReleaseUnknown(pFilter);
    }
    if (needUninit) CoUninitialize();
    return res;
}

} // namespace

PresentationPreviewResult OfficeAndPdfPreview::extractPptxPresentationPreview(
    const std::wstring& filePath,
    size_t maxSlides) {
    PresentationPreviewResult result;
    std::vector<uint8_t> raw;
    if (!readFileBytesZeroLock(filePath, kMaxPreviewArchiveBytes, raw)) return result;
    if (raw.size() >= 8 && std::memcmp(raw.data(), kOle2Signature, 8) == 0) {
        result.encryptedOrUnsupported = isEncryptedOle2Container(raw);
        return result;
    }

    MemoryZipReader zip;
    if (!zip.open(raw)) return result;

    std::unordered_map<std::string, std::string> presRelByLowerId;
    std::string presRelsXml;
    if (zip.extractTextEntry("ppt/_rels/presentation.xml.rels", presRelsXml)) {
        std::vector<ZipRelEntry> rels;
        parseRelationshipEntries(presRelsXml, rels);
        for (const auto& rel : rels) {
            const std::string resolved = resolveRelativeZipTarget("ppt/", rel.target);
            if (!rel.id.empty() && !resolved.empty()) presRelByLowerId[WinUtils::toLower(rel.id)] = resolved;
        }
    }

    std::vector<std::string> orderedSlidePaths;
    std::string presXml;
    if (zip.extractTextEntry("ppt/presentation.xml", presXml)) {
        size_t pos = 0;
        while (pos < presXml.size()) {
            const size_t lt = presXml.find('<', pos);
            if (lt == std::string::npos) break;
            XmlTag tag{};
            if (!parseXmlTag(presXml, lt, tag)) { pos = lt + 1; continue; }
            if (!tag.isClosing && tag.localLower == "sldsz") {
                const std::string cxStr = decodeXmlAttrToUtf8(getXmlAttr(presXml, tag.attrStart, tag.closeBracket, "cx"));
                const std::string cyStr = decodeXmlAttrToUtf8(getXmlAttr(presXml, tag.attrStart, tag.closeBracket, "cy"));
                if (!cxStr.empty() && !cyStr.empty()) {
                    try {
                        const double cx = std::stod(cxStr), cy = std::stod(cyStr);
                        if (cx > 1000.0 && cy > 1000.0) result.slideAspectRatio = std::clamp(cx / cy, 1.0, 2.5);
                    } catch (...) {}
                }
            } else if (!tag.isClosing && tag.localLower == "sldid") {
                const std::string rid = findSheetRelationshipId(presXml, tag.attrStart, tag.closeBracket, presRelByLowerId);
                auto it = presRelByLowerId.find(WinUtils::toLower(rid));
                if (it != presRelByLowerId.end() && zip.hasEntry(it->second)) orderedSlidePaths.push_back(it->second);
            }
            pos = tag.closeBracket + 1;
        }
    }

    if (orderedSlidePaths.empty()) {
        for (const auto& [no, path] : collectNumberedPptSlides(zip)) {
            (void)no;
            orderedSlidePaths.push_back(path);
        }
    }
    if (orderedSlidePaths.empty() && !zip.hasEntry("ppt/presentation.xml")) return result;

    result.totalSlideCount = orderedSlidePaths.size();
    result.truncated = (orderedSlidePaths.size() > maxSlides);
    const size_t limit = (std::min)(orderedSlidePaths.size(), maxSlides);
    size_t totalImages = 0;
    std::string slideXml;
    bool anyVisibleContent = false;
    for (size_t i = 0; i < limit; ++i) {
        if (!zip.extractTextEntry(orderedSlidePaths[i], slideXml)) continue;
        PresentationSlidePreview slide;
        parseStructuredSlideXml(slideXml, zip, orderedSlidePaths[i], static_cast<int>(i + 1), totalImages, slide);
        if (!slide.title.empty() || !slide.bodyBlocks.empty() || !slide.tables.empty() || !slide.images.empty()) {
            anyVisibleContent = true;
        }
        result.slides.push_back(std::move(slide));
    }

    // 全白空页或首页无图时，兜底检查 docProps/thumbnail.jpeg / docProps/thumbnail.png 封面缩略图
    if (!anyVisibleContent || (!result.slides.empty() && result.slides[0].images.empty())) {
        std::vector<std::string> thumbCandidates;
        std::string rootRels;
        if (zip.extractTextEntry("_rels/.rels", rootRels)) {
            std::vector<ZipRelEntry> rels;
            parseRelationshipEntries(rootRels, rels);
            for (const auto& rel : rels) {
                if (rel.typeLower.find("thumbnail") != std::string::npos) {
                    const std::string resolved = resolveRelativeZipTarget("", rel.target);
                    if (!resolved.empty()) thumbCandidates.push_back(resolved);
                }
            }
        }
        thumbCandidates.push_back("docProps/thumbnail.jpeg");
        thumbCandidates.push_back("docProps/thumbnail.jpg");
        thumbCandidates.push_back("docProps/thumbnail.png");

        for (const auto& thumbPath : thumbCandidates) {
            if (!zip.hasEntry(thumbPath)) continue;
            std::string uri = extractZipImageDataUri(zip, thumbPath, kMaxSingleSlideImageBytes);
            if (!uri.empty()) {
                if (result.slides.empty()) {
                    PresentationSlidePreview cover;
                    cover.slideNumber = 1;
                    result.slides.push_back(std::move(cover));
                    if (result.totalSlideCount == 0) result.totalSlideCount = 1;
                }
                result.slides[0].images.push_back(std::move(uri));
                anyVisibleContent = true;
                break;
            }
        }
    }

    result.emptyPresentation = !anyVisibleContent;
    result.ok = true;
    return result;
}

PresentationPreviewResult OfficeAndPdfPreview::extractLegacyPptPresentationPreview(
    const std::wstring& filePath,
    size_t maxSlides) {
    PresentationPreviewResult result;
    std::vector<uint8_t> raw;
    if (!readFileBytesZeroLock(filePath, kMaxPreviewArchiveBytes, raw)) return result;
    if (raw.size() < 512 || std::memcmp(raw.data(), kOle2Signature, 8) != 0) return result;
    if (isEncryptedOle2Container(raw)) {
        result.encryptedOrUnsupported = true;
        return result;
    }

    Ole2CompoundFileReader ole;
    if (!ole.open(raw)) return result;
    if (ole.hasEntry("encryptedpackage") || ole.hasEntry("encryptioninfo") || ole.hasEntry("drmencryptedtransform")) {
        result.encryptedOrUnsupported = true;
        return result;
    }

    // 检查 Current User 流的加密标记 (RT_CurrentUserAtom 0x0FF6, headerToken == 0xF3D1C4DF)
    std::vector<uint8_t> curUser;
    if (ole.readStream("current user", curUser, 65536) && curUser.size() >= 16) {
        const uint16_t recType = readLe16(curUser.data() + 2);
        const uint32_t recLen = readLe32(curUser.data() + 4);
        if (recType == 0x0FF6u && recLen >= 8 && curUser.size() >= 16) {
            const uint32_t hdrToken = readLe32(curUser.data() + 12);
            if (hdrToken == 0xF3D1C4DFu) {
                result.encryptedOrUnsupported = true;
                return result;
            }
        }
    }

    std::vector<uint8_t> pptDoc;
    const bool hasPptDoc = ole.readStream("powerpoint document", pptDoc, 48ULL * 1024ULL * 1024ULL);
    std::vector<uint8_t> pictures;
    const bool hasPictures = ole.readStream("pictures", pictures, 48ULL * 1024ULL * 1024ULL);
    if (!hasPptDoc && !hasPictures) return result;

    LegacyPptParseState st;
    if (hasPptDoc && !pptDoc.empty()) {
        walkLegacyPptRecords(pptDoc.data(), pptDoc.size(), 0, 0, 4, st);
        if (st.encrypted) {
            result.encryptedOrUnsupported = true;
            return result;
        }
    }
    result.slideAspectRatio = st.aspectRatio;

    auto slideHasText = [](const PresentationSlidePreview& s) {
        return !s.title.empty() || !s.bodyBlocks.empty();
    };
    auto trimEmptySlides = [&](std::vector<PresentationSlidePreview>& vec) {
        vec.erase(std::remove_if(vec.begin(), vec.end(), [&](const PresentationSlidePreview& s) {
            return !slideHasText(s);
        }), vec.end());
    };
    trimEmptySlides(st.listSlides);
    trimEmptySlides(st.directSlides);

    std::vector<PresentationSlidePreview> merged;
    if (!st.listSlides.empty() && !st.directSlides.empty()) {
        const size_t n = (std::max)(st.listSlides.size(), st.directSlides.size());
        merged.resize(n);
        for (size_t i = 0; i < n; ++i) {
            if (i < st.listSlides.size()) merged[i] = std::move(st.listSlides[i]);
            if (i < st.directSlides.size()) {
                auto& ds = st.directSlides[i];
                if (!ds.title.empty()) splitAndAppendLegacyPptText(ds.title, merged[i].title.empty(), merged[i]);
                for (const auto& b : ds.bodyBlocks) splitAndAppendLegacyPptText(b, false, merged[i]);
            }
        }
    } else if (!st.directSlides.empty()) {
        merged = std::move(st.directSlides);
    } else if (!st.listSlides.empty()) {
        merged = std::move(st.listSlides);
    }
    if (merged.empty() && slideHasText(st.orphanSlide)) {
        merged.push_back(std::move(st.orphanSlide));
    }

    for (size_t i = 0; i < merged.size() && i < st.notesList.size(); ++i) {
        if (!st.notesList[i].empty()) merged[i].notes = std::move(st.notesList[i]);
    }

    std::vector<std::string> extractedPics;
    if (hasPictures && !pictures.empty()) {
        extractLegacyPptPictures(pictures, extractedPics);
    }
    if (merged.empty() && !extractedPics.empty()) {
        merged.emplace_back();
    }
    if (!merged.empty() && !extractedPics.empty()) {
        for (size_t i = 0; i < extractedPics.size(); ++i) {
            auto& dst = merged[i % merged.size()];
            if (dst.images.size() < kMaxImagesPerSlide) dst.images.push_back(std::move(extractedPics[i]));
        }
    }

    result.totalSlideCount = merged.size();
    result.truncated = (merged.size() > maxSlides);
    const size_t limit = (std::min)(merged.size(), maxSlides);
    bool anyVisibleContent = false;
    for (size_t i = 0; i < limit; ++i) {
        auto& s = merged[i];
        s.slideNumber = static_cast<int>(i + 1);
        if (s.title.empty() && !s.bodyBlocks.empty() && s.bodyBlocks.front().size() <= 160) {
            s.title = std::move(s.bodyBlocks.front());
            s.bodyBlocks.erase(s.bodyBlocks.begin());
        }
        if (!s.title.empty() || !s.bodyBlocks.empty() || !s.images.empty()) anyVisibleContent = true;
        result.slides.push_back(std::move(s));
    }

    result.emptyPresentation = !anyVisibleContent;
    result.ok = anyVisibleContent;
    return result;
}

DocumentPreviewResult OfficeAndPdfPreview::extractLegacyOfficePreview(
    const std::wstring& filePath,
    size_t maxChars) {
    DocumentPreviewResult result;
    PfnLoadIFilter loadIFilter = resolveLoadIFilter();
    if (!loadIFilter) return result;

    if (isCurrentThreadStaApartment()) {
        auto sharedRes = std::make_shared<DocumentPreviewResult>();
        std::thread mtaWorker([sharedRes, filePath, maxChars, loadIFilter]() {
            *sharedRes = runLegacyIFilterOnCurrentThread(loadIFilter, filePath, maxChars);
        });
        if (joinWorkerWhilePumpingSentMessages(mtaWorker, 5000)) {
            return std::move(*sharedRes);
        }
        return result;
    }
    return runLegacyIFilterOnCurrentThread(loadIFilter, filePath, maxChars);
}

PdfPreviewResult OfficeAndPdfPreview::renderPdfPreviewPages(
    const std::wstring& filePath,
    uint32_t maxPages,
    uint32_t targetWidthPx) {
    PdfPreviewResult res;
    std::vector<uint8_t> rawPdf;
    if (!readFileBytesZeroLock(filePath, kMaxPreviewArchiveBytes, rawPdf)) {
        return res;
    }
    if (rawPdf.size() < 5) {
        return res;
    }
    return renderPdfPreviewPagesFromMemory(rawPdf.data(), rawPdf.size(), maxPages, targetWidthPx);
}

PdfSinglePageResult OfficeAndPdfPreview::renderPdfSinglePage(
    const std::wstring& filePath,
    uint32_t pageIndex,
    uint32_t targetWidthPx) {
    PdfSinglePageResult res;
    res.pageIndex = pageIndex;
    std::vector<uint8_t> rawPdf;
    if (!readFileBytesZeroLock(filePath, kMaxPreviewArchiveBytes, rawPdf) || rawPdf.size() < 8) {
        return res;
    }
    if (isCurrentThreadStaApartment()) {
        auto sharedRes = std::make_shared<PdfSinglePageResult>();
        auto sharedBuf = std::make_shared<std::vector<uint8_t>>(std::move(rawPdf));
        std::thread mtaWorker([sharedRes, sharedBuf, pageIndex, targetWidthPx]() {
            *sharedRes = rasterizePdfSinglePageOnMta(*sharedBuf, pageIndex, targetWidthPx);
        });
        if (joinWorkerWhilePumpingSentMessages(mtaWorker, 8000)) {
            return std::move(*sharedRes);
        }
        return res;
    }
    return rasterizePdfSinglePageOnMta(rawPdf, pageIndex, targetWidthPx);
}

PdfPreviewResult OfficeAndPdfPreview::renderPdfPreviewPagesFromMemory(
    const uint8_t* pdfBytes,
    size_t pdfSize,
    uint32_t maxPages,
    uint32_t targetWidthPx) {
    PdfPreviewResult res;
    if (!pdfBytes || pdfSize < 8) {
        return res;
    }

    std::vector<uint8_t> buffer(pdfBytes, pdfBytes + pdfSize);
    if (isCurrentThreadStaApartment()) {
        auto sharedRes = std::make_shared<PdfPreviewResult>();
        auto sharedBuf = std::make_shared<std::vector<uint8_t>>(std::move(buffer));
        std::thread mtaWorker([sharedRes, sharedBuf, maxPages, targetWidthPx]() {
            *sharedRes = rasterizePdfBufferOnMta(*sharedBuf, maxPages, targetWidthPx);
        });
        if (joinWorkerWhilePumpingSentMessages(mtaWorker, 8000)) {
            return std::move(*sharedRes);
        }
        return res;
    }
    return rasterizePdfBufferOnMta(buffer, maxPages, targetWidthPx);
}

PdfPreviewResult OfficeAndPdfPreview::renderAiOrEpsPreviewPages(
    const std::wstring& filePath,
    uint32_t maxPages,
    uint32_t targetWidthPx) {
    PdfPreviewResult res;
    std::vector<uint8_t> raw;
    if (!readFileBytesZeroLock(filePath, kMaxPreviewArchiveBytes, raw)) {
        return res;
    }
    if (raw.size() < 8) {
        return res;
    }

    static constexpr size_t kMaxPdfHeaderScanBytes = 4ULL * 1024ULL * 1024ULL;
    const size_t scanLimit = (std::min)(raw.size(), kMaxPdfHeaderScanBytes);
    size_t pdfOffset = std::string::npos;
    for (size_t i = 0; i + 7 < scanLimit; ++i) {
        if (raw[i] == '%' && raw[i + 1] == 'P' && raw[i + 2] == 'D' &&
            raw[i + 3] == 'F' && raw[i + 4] == '-' &&
            std::isdigit(static_cast<unsigned char>(raw[i + 5])) &&
            raw[i + 6] == '.') {
            pdfOffset = i;
            break;
        }
    }
    if (pdfOffset == std::string::npos) {
        return res;
    }

    const uint8_t* sliceStart = raw.data() + pdfOffset;
    const size_t sliceLen = raw.size() - pdfOffset;
    res = renderPdfPreviewPagesFromMemory(sliceStart, sliceLen, maxPages, targetWidthPx);
    if (res.ok || res.passwordProtected) {
        return res;
    }

    // 部分混合 PostScript + PDF 的 .eps/.ai 在 PDF %%EOF 后跟有大量 PostScript 尾注，
    // 导致严格校验尾部 %%EOF 距离的解析器退回；自动裁剪至首个有效 %%EOF 边界重试。
    static constexpr char kEofMarker[] = "%%EOF";
    std::string_view pdfView(reinterpret_cast<const char*>(sliceStart), sliceLen);
    size_t searchFrom = 8;
    while (searchFrom < pdfView.size()) {
        const size_t eofPos = pdfView.find(kEofMarker, searchFrom);
        if (eofPos == std::string_view::npos) {
            break;
        }
        size_t cutLen = eofPos + (sizeof(kEofMarker) - 1);
        while (cutLen < pdfView.size() && (pdfView[cutLen] == '\r' || pdfView[cutLen] == '\n')) {
            ++cutLen;
        }
        if (cutLen < sliceLen) {
            auto retryRes = renderPdfPreviewPagesFromMemory(sliceStart, cutLen, maxPages, targetWidthPx);
            if (retryRes.ok || retryRes.passwordProtected) {
                return retryRes;
            }
        }
        searchFrom = eofPos + 5;
    }

    return res;
}

} // namespace tools3000::core

#pragma once
// ─────────────────────────────────────────────────────────────────────────────
// DwgPreviewDetail.h — AutoCAD DWG/DWT/DWS 缩略图解析、R2004+ LZ77 解压、
//   WMF/WIC 内存转码与 DWF/DWFX 辅助内部实现（仅由 DesignAndCadPreview.cpp 包含）
// ─────────────────────────────────────────────────────────────────────────────

#ifndef TOOLS3000_CORE_UTILS_DWGPREVIEWDETAIL_H
#define TOOLS3000_CORE_UTILS_DWGPREVIEWDETAIL_H

#ifndef WIN32_LEAN_AND_MEAN
#define WIN32_LEAN_AND_MEAN
#endif
#ifndef NOMINMAX
#define NOMINMAX
#endif
#include <windows.h>
#include <ole2.h>
#include <wincodec.h>

#include <algorithm>
#include <array>
#include <cmath>
#include <cstdint>
#include <cstring>
#include <string>
#include <string_view>
#include <vector>

namespace tools3000::core::dwg_detail {

constexpr uint32_t kDwgR2004PageMaskSeed = 0x4164536Bu;
constexpr uint32_t kDwgR2004DataPageType = 0x4163043Bu;
constexpr uint32_t kAldusPlaceableWmfMagic = 0x9AC6CDD7u;
constexpr size_t kMaxDwgDecompBytes = 8ULL * 1024ULL * 1024ULL;
constexpr size_t kMaxDwgSeekerReadBytes = 8ULL * 1024ULL * 1024ULL;
constexpr size_t kMaxDwgFallbackScanBytes = 1024ULL * 1024ULL;
constexpr size_t kMaxDwgR2004Pages = 256u;
constexpr uint8_t kMaxDwgDirEntries = 16u;

inline uint16_t readLe16Local(const uint8_t* p) noexcept {
    return static_cast<uint16_t>(static_cast<uint16_t>(p[0]) | (static_cast<uint16_t>(p[1]) << 8));
}

inline int16_t readLeI16Local(const uint8_t* p) noexcept {
    return static_cast<int16_t>(readLe16Local(p));
}

inline uint32_t readLe32Local(const uint8_t* p) noexcept {
    return static_cast<uint32_t>(p[0]) |
           (static_cast<uint32_t>(p[1]) << 8) |
           (static_cast<uint32_t>(p[2]) << 16) |
           (static_cast<uint32_t>(p[3]) << 24);
}

inline uint16_t readBe16Local(const uint8_t* p) noexcept {
    return static_cast<uint16_t>((static_cast<uint16_t>(p[0]) << 8) | static_cast<uint16_t>(p[1]));
}

inline std::string resolveDwgVersionLabel(std::string_view ver6) {
    if (ver6 == "AC1012") return "AutoCAD R13";
    if (ver6 == "AC1014") return "AutoCAD R14";
    if (ver6 == "AC1015") return "AutoCAD 2000";
    if (ver6 == "AC1018") return "AutoCAD 2004";
    if (ver6 == "AC1021") return "AutoCAD 2007";
    if (ver6 == "AC1024") return "AutoCAD 2010";
    if (ver6 == "AC1027") return "AutoCAD 2013";
    if (ver6 == "AC1032") return "AutoCAD 2018+ / TArch";
    if (ver6.size() == 6 && ver6.rfind("AC10", 0) == 0) {
        return "AutoCAD (" + std::string(ver6) + ")";
    }
    return "AutoCAD DWG";
}

// ── R2004 / R18 DWG LZ77 解压器（ODA 规范 4.6，严格防越界与防膨胀）──────────────

inline bool readDwgLongOffset(
    const uint8_t* src,
    size_t srcLen,
    size_t& ip,
    size_t maxLimit,
    uint32_t& outVal) noexcept {
    uint64_t total = 0;
    while (ip < srcLen && src[ip] == 0x00u) {
        total += 0xFFu;
        ++ip;
        if (total > maxLimit) return false;
    }
    if (ip >= srcLen) return false;
    total += src[ip++];
    if (total > maxLimit) return false;
    outVal = static_cast<uint32_t>(total);
    return true;
}

inline bool readDwgLiteralLength(
    const uint8_t* src,
    size_t srcLen,
    size_t& ip,
    uint8_t opcode,
    size_t maxLimit,
    uint32_t& outLen) noexcept {
    if (opcode >= 0x10u) return false;
    uint64_t total = 0;
    if (opcode == 0x00u) {
        uint32_t ext = 0;
        if (!readDwgLongOffset(src, srcLen, ip, maxLimit, ext)) return false;
        total = 0x0Fu + static_cast<uint64_t>(ext) + 3u;
    } else {
        total = static_cast<uint64_t>(opcode) + 3u;
    }
    if (total > maxLimit) return false;
    outLen = static_cast<uint32_t>(total);
    return true;
}

inline bool readDwgTwoByteOffset(
    const uint8_t* src,
    size_t srcLen,
    size_t& ip,
    uint32_t& outOffset,
    uint32_t& outLitCount) noexcept {
    if (ip + 2u > srcLen) return false;
    const uint8_t firstByte = src[ip++];
    const uint8_t secondByte = src[ip++];
    outOffset = (static_cast<uint32_t>(firstByte) >> 2) | (static_cast<uint32_t>(secondByte) << 6);
    outLitCount = static_cast<uint32_t>(firstByte & 0x03u);
    return true;
}

inline bool decompressDwgR2004Lz77(
    const uint8_t* src,
    size_t srcLen,
    std::vector<uint8_t>& dst,
    size_t maxOutBytes = kMaxDwgDecompBytes) {
    dst.clear();
    if (!src || srcLen == 0 || maxOutBytes == 0) return false;

    const size_t safeMaxOut = (std::min)(maxOutBytes, kMaxDwgDecompBytes);
    size_t ip = 0;
    uint8_t opcode1 = src[ip++];

    const size_t maxIterations = safeMaxOut + 4096u;
    size_t iterCount = 0;

    while (++iterCount <= maxIterations) {
        if (opcode1 == 0x11u) {
            return !dst.empty();
        }

        if ((opcode1 & 0xF0u) == 0x00u) {
            uint32_t litLen = 0;
            if (!readDwgLiteralLength(src, srcLen, ip, opcode1, safeMaxOut, litLen)) {
                return false;
            }
            if (litLen > srcLen - ip || litLen > safeMaxOut - dst.size()) {
                return false;
            }
            dst.insert(dst.end(), src + ip, src + ip + litLen);
            ip += litLen;
            if (ip >= srcLen) return !dst.empty();
            opcode1 = src[ip++];
            continue;
        }

        uint32_t compBytes = 0;
        uint32_t compOffset = 0;
        uint32_t litCount = 0;

        if (opcode1 >= 0x40u) {
            if (ip >= srcLen) return false;
            const uint8_t opcode2 = src[ip++];
            compBytes = ((static_cast<uint32_t>(opcode1) & 0xF0u) >> 4) - 1u;
            compOffset = (static_cast<uint32_t>(opcode2) << 2) |
                         ((static_cast<uint32_t>(opcode1) & 0x0Cu) >> 2);
            litCount = static_cast<uint32_t>(opcode1 & 0x03u);
        } else if (opcode1 >= 0x21u) {
            compBytes = (static_cast<uint32_t>(opcode1) & 0x1Fu) + 2u;
            if (!readDwgTwoByteOffset(src, srcLen, ip, compOffset, litCount)) return false;
        } else if (opcode1 == 0x20u) {
            uint32_t ext = 0;
            if (!readDwgLongOffset(src, srcLen, ip, safeMaxOut, ext)) return false;
            compBytes = ext + 0x21u;
            if (!readDwgTwoByteOffset(src, srcLen, ip, compOffset, litCount)) return false;
        } else if (opcode1 >= 0x12u) {
            compBytes = (static_cast<uint32_t>(opcode1) & 0x0Fu) + 2u;
            uint32_t rawOff = 0;
            if (!readDwgTwoByteOffset(src, srcLen, ip, rawOff, litCount)) return false;
            compOffset = rawOff + 0x3FFFu;
        } else {
            // opcode1 == 0x10
            uint32_t ext = 0;
            if (!readDwgLongOffset(src, srcLen, ip, safeMaxOut, ext)) return false;
            compBytes = ext + 9u;
            uint32_t rawOff = 0;
            if (!readDwgTwoByteOffset(src, srcLen, ip, rawOff, litCount)) return false;
            compOffset = rawOff + 0x3FFFu;
        }

        const size_t backDist = static_cast<size_t>(compOffset) + 1u;
        if (backDist == 0 || backDist > dst.size() || compBytes > safeMaxOut - dst.size()) {
            return false;
        }
        const size_t oldSize = dst.size();
        const size_t srcPos = oldSize - backDist;
        dst.resize(oldSize + compBytes);
        for (size_t k = 0; k < compBytes; ++k) {
            dst[oldSize + k] = dst[srcPos + k];
        }

        if (litCount > 0) {
            if (litCount > srcLen - ip || litCount > safeMaxOut - dst.size()) {
                return false;
            }
            dst.insert(dst.end(), src + ip, src + ip + litCount);
            ip += litCount;
        }

        if (ip >= srcLen) return !dst.empty();
        opcode1 = src[ip++];
    }

    return false;
}

// ── R2004+ Data Section Page Header 解掩码与连续多页解压拼接 ───────────────────

struct DwgR2004PageHeader {
    uint32_t pageType = 0;
    uint32_t sectionNumber = 0;
    uint32_t dataSize = 0;
    uint32_t pageSize = 0;
    uint64_t startOffset = 0;
};

inline bool unmaskDwgR2004PageHeader(
    const uint8_t* raw32,
    uint64_t physicalFileOffset,
    DwgR2004PageHeader& outHdr) noexcept {
    if (!raw32) return false;
    const uint32_t secMask = kDwgR2004PageMaskSeed ^ static_cast<uint32_t>(physicalFileOffset & 0xFFFFFFFFULL);
    uint32_t words[8] = {};
    for (int i = 0; i < 8; ++i) {
        words[i] = readLe32Local(raw32 + i * 4) ^ secMask;
    }
    if (words[0] != kDwgR2004DataPageType) {
        return false;
    }
    outHdr.pageType = words[0];
    outHdr.sectionNumber = words[1];
    outHdr.dataSize = words[2];
    outHdr.pageSize = words[3];
    outHdr.startOffset = static_cast<uint64_t>(words[4]) | (static_cast<uint64_t>(words[5]) << 32);
    return true;
}

inline bool tryDecompressR2004PreviewPages(
    const uint8_t* buf,
    size_t bufLen,
    uint64_t readStartFileOffset,
    const uint8_t sentinel16[16],
    std::vector<uint8_t>& outSection) {
    outSection.clear();
    if (!buf || bufLen < 32u) return false;

    DwgR2004PageHeader firstHdr{};
    if (!unmaskDwgR2004PageHeader(buf, readStartFileOffset, firstHdr)) {
        return false;
    }

    const uint32_t targetSection = firstHdr.sectionNumber;
    size_t localPos = 0;
    size_t pagesDecoded = 0;

    while (localPos + 32u <= bufLen && pagesDecoded < kMaxDwgR2004Pages) {
        DwgR2004PageHeader hdr{};
        if (!unmaskDwgR2004PageHeader(buf + localPos, readStartFileOffset + localPos, hdr)) {
            break;
        }
        if (pagesDecoded > 0 && hdr.sectionNumber != targetSection) {
            break;
        }

        const size_t payloadLocal = localPos + 32u;
        const size_t availPayload = bufLen - payloadLocal;
        if (availPayload == 0) break;

        const size_t compSize = (hdr.dataSize > 0 && hdr.dataSize <= availPayload)
            ? static_cast<size_t>(hdr.dataSize)
            : availPayload;

        const uint8_t* payloadPtr = buf + payloadLocal;
        std::vector<uint8_t> pageBytes;

        const bool rawStartsWithSentinel =
            (pagesDecoded == 0 && compSize >= 16u && std::memcmp(payloadPtr, sentinel16, 16) == 0);
        if (rawStartsWithSentinel) {
            pageBytes.assign(payloadPtr, payloadPtr + compSize);
        } else {
            const size_t remainBudget = (outSection.size() < kMaxDwgDecompBytes)
                ? (kMaxDwgDecompBytes - outSection.size())
                : 0u;
            if (remainBudget == 0) break;

            if (!decompressDwgR2004Lz77(payloadPtr, compSize, pageBytes, remainBudget)) {
                // 若非压缩页（如大页中段无 Sentinel 的明文数据），允许作为原始载荷回退
                if (pagesDecoded == 0) {
                    const auto it = std::search(
                        payloadPtr, payloadPtr + compSize,
                        sentinel16, sentinel16 + 16);
                    if (it != payloadPtr + compSize) {
                        pageBytes.assign(payloadPtr, payloadPtr + compSize);
                    } else {
                        break;
                    }
                } else {
                    break;
                }
            }
        }

        if (pageBytes.empty()) break;

        if (hdr.startOffset <= kMaxDwgDecompBytes &&
            hdr.startOffset + pageBytes.size() <= kMaxDwgDecompBytes &&
            hdr.startOffset >= outSection.size()) {
            const size_t targetStart = static_cast<size_t>(hdr.startOffset);
            if (targetStart > outSection.size()) {
                outSection.resize(targetStart, 0);
            }
            outSection.insert(outSection.end(), pageBytes.begin(), pageBytes.end());
        } else {
            const size_t canTake = (std::min)(pageBytes.size(), kMaxDwgDecompBytes - outSection.size());
            outSection.insert(outSection.end(), pageBytes.begin(), pageBytes.begin() + canTake);
        }

        ++pagesDecoded;
        if (outSection.size() >= kMaxDwgDecompBytes) break;

        // 探测紧邻下一页的物理对齐边界（支持 32B 对齐 / 原始紧密拼接 / pageSize 步进）
        const size_t candAlign32 = payloadLocal + ((compSize + 0x1Fu) & ~static_cast<size_t>(0x1Fu));
        const size_t candRaw = payloadLocal + compSize;
        const size_t candPageSize =
            (hdr.pageSize >= 32u + compSize && hdr.pageSize <= bufLen - localPos)
                ? (localPos + static_cast<size_t>(hdr.pageSize))
                : 0u;

        size_t nextLocal = 0;
        const std::array<size_t, 3> candidates = {candAlign32, candRaw, candPageSize};
        for (size_t cand : candidates) {
            if (cand <= localPos || cand + 32u > bufLen) continue;
            DwgR2004PageHeader probeHdr{};
            if (unmaskDwgR2004PageHeader(buf + cand, readStartFileOffset + cand, probeHdr) &&
                probeHdr.sectionNumber == targetSection) {
                nextLocal = cand;
                break;
            }
        }
        if (nextLocal == 0) break;
        localPos = nextLocal;
    }

    return !outSection.empty();
}

// ── WIC 内存通用图像解码 -> PNG DataURI（解决 BI_RLE8 / 1/4/16bit DIB 兼容）────

template <typename EncodeRgbaFn>
bool decodeMemoryImageViaWicToPngDataUri(
    const uint8_t* rawBytes,
    size_t rawLen,
    EncodeRgbaFn&& encodeRgbaToPngDataUriFn,
    std::string& outDataUri,
    uint32_t& outW,
    uint32_t& outH) {
    outDataUri.clear();
    outW = 0;
    outH = 0;
    if (!rawBytes || rawLen < 16u || rawLen > 32ULL * 1024ULL * 1024ULL) return false;

    const HRESULT hrCo = CoInitializeEx(nullptr, COINIT_MULTITHREADED);
    const bool needUninit = SUCCEEDED(hrCo);
    bool ok = false;

    IWICImagingFactory* pFactory = nullptr;
    if (SUCCEEDED(CoCreateInstance(
            CLSID_WICImagingFactory, nullptr, CLSCTX_INPROC_SERVER, IID_PPV_ARGS(&pFactory))) &&
        pFactory) {
        IWICStream* pStream = nullptr;
        if (SUCCEEDED(pFactory->CreateStream(&pStream)) && pStream) {
            if (SUCCEEDED(pStream->InitializeFromMemory(
                    const_cast<BYTE*>(rawBytes), static_cast<DWORD>(rawLen)))) {
                IWICBitmapDecoder* pDecoder = nullptr;
                if (SUCCEEDED(pFactory->CreateDecoderFromStream(
                        pStream, nullptr, WICDecodeMetadataCacheOnDemand, &pDecoder)) &&
                    pDecoder) {
                    IWICBitmapFrameDecode* pFrame = nullptr;
                    if (SUCCEEDED(pDecoder->GetFrame(0, &pFrame)) && pFrame) {
                        UINT w = 0, h = 0;
                        if (SUCCEEDED(pFrame->GetSize(&w, &h)) && w > 0 && h > 0 && w <= 4096u && h <= 4096u) {
                            IWICFormatConverter* pConv = nullptr;
                            if (SUCCEEDED(pFactory->CreateFormatConverter(&pConv)) && pConv) {
                                if (SUCCEEDED(pConv->Initialize(
                                        pFrame,
                                        GUID_WICPixelFormat32bppRGBA,
                                        WICBitmapDitherTypeNone,
                                        nullptr,
                                        0.0,
                                        WICBitmapPaletteTypeCustom))) {
                                    std::vector<uint8_t> rgba(static_cast<size_t>(w) * h * 4u, 255u);
                                    if (SUCCEEDED(pConv->CopyPixels(
                                            nullptr, w * 4u, static_cast<UINT>(rgba.size()), rgba.data()))) {
                                        std::string uri = encodeRgbaToPngDataUriFn(rgba.data(), w, h);
                                        if (!uri.empty()) {
                                            outDataUri = std::move(uri);
                                            outW = w;
                                            outH = h;
                                            ok = true;
                                        }
                                    }
                                }
                                pConv->Release();
                            }
                        }
                        pFrame->Release();
                    }
                    pDecoder->Release();
                }
            }
            pStream->Release();
        }
        pFactory->Release();
    }

    if (needUninit) CoUninitialize();
    return ok;
}

// ── WMF 矢量缩略图光栅化 -> PNG DataURI（零 GDI/MetaFile 句柄泄漏）──────────────

template <typename EncodeRgbaFn>
bool decodeWmfToPngDataUri(
    const uint8_t* rawData,
    size_t rawLen,
    EncodeRgbaFn&& encodeRgbaToPngDataUriFn,
    std::string& outDataUri,
    uint32_t& outW,
    uint32_t& outH) {
    outDataUri.clear();
    outW = 0;
    outH = 0;
    if (!rawData || rawLen < 18u || rawLen > 16ULL * 1024ULL * 1024ULL) return false;

    const uint8_t* metaPtr = rawData;
    size_t metaLen = rawLen;
    bool hasAldusBox = false;
    int32_t aldusLeft = 0;
    int32_t aldusTop = 0;
    int32_t aldusRight = 0;
    int32_t aldusBottom = 0;

    // 跳过 22 字节 Aldus Placeable Metafile Header (0x9AC6CDD7 little-endian)
    if (rawLen >= 40u && readLe32Local(rawData) == kAldusPlaceableWmfMagic) {
        aldusLeft = readLeI16Local(rawData + 6);
        aldusTop = readLeI16Local(rawData + 8);
        aldusRight = readLeI16Local(rawData + 10);
        aldusBottom = readLeI16Local(rawData + 12);
        if (aldusRight != aldusLeft && aldusBottom != aldusTop) {
            hasAldusBox = true;
        }
        metaPtr = rawData + 22u;
        metaLen = rawLen - 22u;
    }

    if (metaLen < 18u) return false;
    const uint16_t mtType = readLe16Local(metaPtr + 0);
    const uint16_t mtHeaderSize = readLe16Local(metaPtr + 2);
    const uint16_t mtVersion = readLe16Local(metaPtr + 4);
    const uint32_t mtSizeWords = readLe32Local(metaPtr + 6);

    if ((mtType != 1u && mtType != 2u) || mtHeaderSize != 9u ||
        (mtVersion != 0x0300u && mtVersion != 0x0100u) || mtSizeWords < 9u) {
        return false;
    }
    const uint64_t declaredBytes = static_cast<uint64_t>(mtSizeWords) * 2ULL;
    if (declaredBytes > metaLen + 64ULL) {
        return false;
    }

    uint32_t canvasW = 640u;
    uint32_t canvasH = 480u;
    if (hasAldusBox) {
        const double spanW = static_cast<double>(std::abs(aldusRight - aldusLeft));
        const double spanH = static_cast<double>(std::abs(aldusBottom - aldusTop));
        if (spanW > 0.0 && spanH > 0.0) {
            constexpr double kTargetLongSide = 800.0;
            const double ratio = spanW / spanH;
            if (ratio >= 1.0) {
                canvasW = static_cast<uint32_t>(std::clamp(std::lround(kTargetLongSide), 64L, 1600L));
                canvasH = static_cast<uint32_t>(
                    std::clamp(std::lround(kTargetLongSide / ratio), 64L, 1600L));
            } else {
                canvasH = static_cast<uint32_t>(std::clamp(std::lround(kTargetLongSide), 64L, 1600L));
                canvasW = static_cast<uint32_t>(
                    std::clamp(std::lround(kTargetLongSide * ratio), 64L, 1600L));
            }
        }
    }

    HMETAFILE hmf = SetMetaFileBitsEx(static_cast<UINT>(metaLen), metaPtr);
    if (!hmf) return false;

    HDC hMemDc = CreateCompatibleDC(nullptr);
    if (!hMemDc) {
        DeleteMetaFile(hmf);
        return false;
    }

    BITMAPINFO bmi{};
    bmi.bmiHeader.biSize = sizeof(BITMAPINFOHEADER);
    bmi.bmiHeader.biWidth = static_cast<LONG>(canvasW);
    bmi.bmiHeader.biHeight = -static_cast<LONG>(canvasH); // top-down
    bmi.bmiHeader.biPlanes = 1;
    bmi.bmiHeader.biBitCount = 32;
    bmi.bmiHeader.biCompression = BI_RGB;

    void* dibBits = nullptr;
    HBITMAP hDib = CreateDIBSection(hMemDc, &bmi, DIB_RGB_COLORS, &dibBits, nullptr, 0);
    if (!hDib || !dibBits) {
        if (hDib) DeleteObject(hDib);
        DeleteDC(hMemDc);
        DeleteMetaFile(hmf);
        return false;
    }

    HGDIOBJ hOldBmp = SelectObject(hMemDc, hDib);
    const size_t pixelCount = static_cast<size_t>(canvasW) * canvasH;
    std::memset(dibBits, 0xFF, pixelCount * 4u);

    SetMapMode(hMemDc, MM_ANISOTROPIC);
    SetViewportOrgEx(hMemDc, 0, 0, nullptr);
    SetViewportExtEx(hMemDc, static_cast<int>(canvasW), static_cast<int>(canvasH), nullptr);
    if (hasAldusBox) {
        SetWindowOrgEx(hMemDc, aldusLeft, aldusTop, nullptr);
        SetWindowExtEx(hMemDc, aldusRight - aldusLeft, aldusBottom - aldusTop, nullptr);
    } else {
        SetWindowOrgEx(hMemDc, 0, 0, nullptr);
        SetWindowExtEx(hMemDc, static_cast<int>(canvasW), static_cast<int>(canvasH), nullptr);
    }

    const BOOL played = PlayMetaFile(hMemDc, hmf);
    GdiFlush();

    bool encoded = false;
    if (played) {
        std::vector<uint8_t> rgba(pixelCount * 4u, 255u);
        const auto* srcBgra = static_cast<const uint8_t*>(dibBits);
        for (size_t i = 0; i < pixelCount; ++i) {
            rgba[i * 4 + 0] = srcBgra[i * 4 + 2];
            rgba[i * 4 + 1] = srcBgra[i * 4 + 1];
            rgba[i * 4 + 2] = srcBgra[i * 4 + 0];
            rgba[i * 4 + 3] = 255u;
        }
        std::string uri = encodeRgbaToPngDataUriFn(rgba.data(), canvasW, canvasH);
        if (!uri.empty()) {
            outDataUri = std::move(uri);
            outW = canvasW;
            outH = canvasH;
            encoded = true;
        }
    }

    SelectObject(hMemDc, hOldBmp);
    DeleteObject(hDib);
    DeleteDC(hMemDc);
    DeleteMetaFile(hmf);
    return encoded;
}

// ── JPEG 尺寸轻量探测（供 DWF/DWFX ZIP 内嵌 JPG 缩略图使用）───────────────────

inline bool parseJpegDimensions(
    const uint8_t* data,
    size_t len,
    uint32_t& outW,
    uint32_t& outH) noexcept {
    outW = 0;
    outH = 0;
    if (!data || len < 4u || data[0] != 0xFFu || data[1] != 0xD8u) return false;
    size_t pos = 2u;
    while (pos + 4u <= len) {
        while (pos < len && data[pos] != 0xFFu) ++pos;
        while (pos < len && data[pos] == 0xFFu) ++pos;
        if (pos >= len) break;
        const uint8_t marker = data[pos++];
        if (marker == 0xD9u || marker == 0xDAu) break; // EOI / SOS
        if (marker == 0x01u || (marker >= 0xD0u && marker <= 0xD7u)) continue;
        if (pos + 2u > len) break;
        const uint16_t segLen = readBe16Local(data + pos);
        if (segLen < 2u || pos + segLen > len) break;
        const bool isSof = (marker >= 0xC0u && marker <= 0xCFu) &&
                           marker != 0xC4u && marker != 0xC8u && marker != 0xCCu;
        if (isSof && segLen >= 7u) {
            const uint32_t h = readBe16Local(data + pos + 3u);
            const uint32_t w = readBe16Local(data + pos + 5u);
            if (w > 0 && h > 0 && w <= 32768u && h <= 32768u) {
                outW = w;
                outH = h;
                return true;
            }
            return false;
        }
        pos += segLen;
    }
    return false;
}

// ── 多策略 DWG Preview 目录解析 + 缓冲内最大 PNG 兜底扫描 ─────────────────────

template <typename FindPngSpanFn, typename ParsePngFn, typename EncodeB64Fn, typename WrapDibFn, typename EncodeRgbaFn>
bool parseDwgPreviewBuffer(
    const uint8_t* buf,
    size_t bufLen,
    bool isRawFileBuffer,
    uint64_t readStart,
    const uint8_t sentinel16[16],
    const uint8_t pngSig8[8],
    FindPngSpanFn&& findPngSpanFn,
    ParsePngFn&& parsePngDimFn,
    EncodeB64Fn&& encodeBase64Fn,
    WrapDibFn&& wrapDibFn,
    EncodeRgbaFn&& encodeRgbaFn,
    std::string& outDataUri,
    uint32_t& outW,
    uint32_t& outH) {
    outDataUri.clear();
    outW = 0;
    outH = 0;
    if (!buf || bufLen < 21u) return false;

    uint64_t bestPixels = 0;
    bool bestIsPng = false;

    auto acceptCandidate = [&](std::string&& uri, uint32_t w, uint32_t h, bool isPng) {
        if (uri.empty() || w == 0 || h == 0) return;
        const uint64_t area = static_cast<uint64_t>(w) * static_cast<uint64_t>(h);
        if (area > bestPixels || (area == bestPixels && isPng && !bestIsPng)) {
            bestPixels = area;
            bestIsPng = isPng;
            outDataUri = std::move(uri);
            outW = w;
            outH = h;
        }
    };

    auto tryDecodeEntryPayload = [&](uint8_t code, const uint8_t* ptr, size_t len,
                                     std::string& uri, uint32_t& w, uint32_t& h, bool& isPng) -> bool {
        uri.clear();
        w = 0;
        h = 0;
        isPng = false;
        if (!ptr || len < 16u) return false;

        auto tryPng = [&]() -> bool {
            size_t span = 0;
            uint32_t pw = 0, ph = 0;
            if (findPngSpanFn(ptr, len, 0u, span, pw, ph)) {
                std::string encoded = encodeBase64Fn("data:image/png;base64,", ptr, span);
                if (!encoded.empty()) {
                    uri = std::move(encoded);
                    w = pw;
                    h = ph;
                    isPng = true;
                    return true;
                }
            } else if (parsePngDimFn(ptr, len, pw, ph)) {
                std::string encoded = encodeBase64Fn("data:image/png;base64,", ptr, len);
                if (!encoded.empty()) {
                    uri = std::move(encoded);
                    w = pw;
                    h = ph;
                    isPng = true;
                    return true;
                }
            }
            return false;
        };

        auto tryDib = [&]() -> bool {
            uint32_t dw = 0, dh = 0;
            std::string encoded;
            if (wrapDibFn(ptr, len, encoded, dw, dh) && !encoded.empty()) {
                uri = std::move(encoded);
                w = dw;
                h = dh;
                isPng = false;
                return true;
            }
            return false;
        };

        auto tryWmf = [&]() -> bool {
            uint32_t ww = 0, wh = 0;
            std::string encoded;
            if (decodeWmfToPngDataUri(ptr, len, encodeRgbaFn, encoded, ww, wh) && !encoded.empty()) {
                uri = std::move(encoded);
                w = ww;
                h = wh;
                isPng = false;
                return true;
            }
            return false;
        };

        if (code == 6u) {
            return tryPng() || tryDib();
        }
        if (code == 2u) {
            return tryDib() || tryPng();
        }
        if (code == 3u) {
            return tryPng() || tryWmf() || tryDib();
        }
        return false;
    };

    // 1. 定位 Sentinel 并按多策略候选偏移 + 顺序载荷游标解析目录
    size_t sentinelLocal = std::string::npos;
    if (bufLen >= 16u && std::memcmp(buf, sentinel16, 16) == 0) {
        sentinelLocal = 0;
    } else {
        const uint8_t* it = std::search(buf, buf + bufLen, sentinel16, sentinel16 + 16);
        if (it != buf + bufLen) {
            sentinelLocal = static_cast<size_t>(it - buf);
        }
    }

    if (sentinelLocal != std::string::npos && sentinelLocal + 21u <= bufLen) {
        const uint8_t rawNumEntries = buf[sentinelLocal + 20u];
        const uint8_t numEntries = (std::min)(rawNumEntries, kMaxDwgDirEntries);
        size_t dirPos = sentinelLocal + 21u;
        size_t seqCursor = sentinelLocal + 21u + static_cast<size_t>(numEntries) * 9u;

        for (uint8_t i = 0; i < numEntries; ++i) {
            if (dirPos + 9u > bufLen) break;
            const uint8_t code = buf[dirPos];
            const uint32_t entryStart = readLe32Local(buf + dirPos + 1u);
            const uint32_t entrySize = readLe32Local(buf + dirPos + 5u);
            dirPos += 9u;

            const size_t thisSeqCursor = seqCursor;
            if (entrySize <= bufLen - seqCursor) {
                seqCursor += entrySize;
            } else {
                seqCursor = bufLen;
            }

            if (code != 2u && code != 3u && code != 6u) continue;
            if (entrySize < 16u || entrySize > bufLen) continue;

            std::array<size_t, 5> candidates{};
            size_t candCount = 0;
            auto pushCand = [&](size_t off) {
                if (off > bufLen || entrySize > bufLen - off) return;
                for (size_t k = 0; k < candCount; ++k) {
                    if (candidates[k] == off) return;
                }
                if (candCount < candidates.size()) {
                    candidates[candCount++] = off;
                }
            };

            // 优先级 1: 绝对文件偏移 entryStart - readStart（原始文件缓冲模式）
            if (isRawFileBuffer && static_cast<uint64_t>(entryStart) >= readStart) {
                const uint64_t rel = static_cast<uint64_t>(entryStart) - readStart;
                if (rel <= bufLen) pushCand(static_cast<size_t>(rel));
            }
            // 优先级 2: 相对 Sentinel 首
            if (entryStart <= bufLen - sentinelLocal) {
                pushCand(sentinelLocal + static_cast<size_t>(entryStart));
            }
            // 优先级 3: 相对 Sentinel 尾 (+16)
            if (sentinelLocal + 16u <= bufLen && entryStart <= bufLen - (sentinelLocal + 16u)) {
                pushCand(sentinelLocal + 16u + static_cast<size_t>(entryStart));
            }
            // 优先级 4: 相对计数首 (+20)
            if (sentinelLocal + 20u <= bufLen && entryStart <= bufLen - (sentinelLocal + 20u)) {
                pushCand(sentinelLocal + 20u + static_cast<size_t>(entryStart));
            }
            // 优先级 5: 顺序载荷游标（解决 AutoCAD 2013/2018+、天正、中望 entryStart=0 或相对段首存盘）
            if (thisSeqCursor <= bufLen) {
                pushCand(thisSeqCursor);
            }

            for (size_t k = 0; k < candCount; ++k) {
                std::string uri;
                uint32_t w = 0, h = 0;
                bool isPng = false;
                if (tryDecodeEntryPayload(code, buf + candidates[k], entrySize, uri, w, h, isPng)) {
                    acceptCandidate(std::move(uri), w, h, isPng);
                    break;
                }
            }
        }
    }

    if (!outDataUri.empty()) {
        return true;
    }

    // 2. 段内兜底扫描：扫描缓冲内最大合法内嵌 PNG
    size_t searchPos = 0;
    while (searchPos + 33u <= bufLen) {
        const uint8_t* hit = std::search(buf + searchPos, buf + bufLen, pngSig8, pngSig8 + 8);
        if (hit == buf + bufLen) break;
        const size_t hitPos = static_cast<size_t>(hit - buf);
        size_t spanLen = 0;
        uint32_t w = 0, h = 0;
        if (findPngSpanFn(buf, bufLen, hitPos, spanLen, w, h)) {
            std::string uri = encodeBase64Fn("data:image/png;base64,", buf + hitPos, spanLen);
            acceptCandidate(std::move(uri), w, h, true);
            searchPos = hitPos + spanLen;
        } else {
            searchPos = hitPos + 8u;
        }
    }

    return !outDataUri.empty();
}

struct DwgSnapshotRawResult {
    bool ok = false;
    uint32_t width = 0;
    uint32_t height = 0;
    std::string formatLabel;
    std::string metaSummary;
    std::string dataUri;
};

template <typename FindPngSpanFn, typename ParsePngFn, typename EncodeB64Fn, typename WrapDibFn, typename EncodeRgbaFn>
DwgSnapshotRawResult extractDwgHeaderSnapshotImpl(
    const std::wstring& filePath,
    std::string_view labelOverride,
    const uint8_t sentinel16[16],
    const uint8_t pngSig8[8],
    FindPngSpanFn&& findPngSpanFn,
    ParsePngFn&& parsePngDimFn,
    EncodeB64Fn&& encodeBase64Fn,
    WrapDibFn&& wrapDibFn,
    EncodeRgbaFn&& encodeRgbaFn) {
    DwgSnapshotRawResult res;

    HANDLE hFile = CreateFileW(
        filePath.c_str(),
        GENERIC_READ,
        FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE,
        nullptr,
        OPEN_EXISTING,
        FILE_FLAG_RANDOM_ACCESS,
        nullptr);
    if (hFile == INVALID_HANDLE_VALUE) {
        if (!labelOverride.empty()) {
            res.formatLabel = std::string(labelOverride);
            res.metaSummary = res.formatLabel;
        }
        return res;
    }

    LARGE_INTEGER fileSize{};
    if (!GetFileSizeEx(hFile, &fileSize) || fileSize.QuadPart < 32) {
        CloseHandle(hFile);
        if (!labelOverride.empty()) {
            res.formatLabel = std::string(labelOverride);
            res.metaSummary = res.formatLabel;
        }
        return res;
    }
    const uint64_t totalFileSize = static_cast<uint64_t>(fileSize.QuadPart);

    uint8_t header[64] = {};
    DWORD headerRead = 0;
    const bool hdrOk = ReadFile(
        hFile,
        header,
        static_cast<DWORD>((std::min<uint64_t>)(totalFileSize, sizeof(header))),
        &headerRead,
        nullptr) != FALSE;

    if (hdrOk && headerRead >= 24 && header[0] == 'A' && header[1] == 'C') {
        std::string_view verTag(reinterpret_cast<const char*>(header), 6);
        res.formatLabel = labelOverride.empty()
            ? resolveDwgVersionLabel(verTag)
            : std::string(labelOverride);
    } else {
        CloseHandle(hFile);
        if (!labelOverride.empty()) {
            res.formatLabel = std::string(labelOverride);
            res.metaSummary = res.formatLabel;
        }
        return res;
    }
    res.metaSummary = res.formatLabel;

    auto readWindow = [&](uint64_t startOff, size_t maxBytes, std::vector<uint8_t>& outBuf) -> bool {
        outBuf.clear();
        if (startOff >= totalFileSize || maxBytes == 0) return false;
        const size_t want = static_cast<size_t>((std::min<uint64_t>)(totalFileSize - startOff, maxBytes));
        outBuf.resize(want);
        LARGE_INTEGER seekPos{};
        seekPos.QuadPart = static_cast<LONGLONG>(startOff);
        DWORD got = 0;
        if (SetFilePointerEx(hFile, seekPos, nullptr, FILE_BEGIN) == FALSE ||
            ReadFile(hFile, outBuf.data(), static_cast<DWORD>(want), &got, nullptr) == FALSE ||
            got < 21u) {
            outBuf.clear();
            return false;
        }
        outBuf.resize(got);
        return true;
    };

    const uint32_t imageSeeker = readLe32Local(header + 0x0D);
    const bool hasValidSeeker =
        (imageSeeker >= 0x14u && static_cast<uint64_t>(imageSeeker) + 24ULL < totalFileSize);

    std::vector<uint8_t> seekerBuf;
    std::vector<uint8_t> headBuf;
    std::vector<uint8_t> tailBuf;
    uint64_t tailReadStart = 0;

    if (hasValidSeeker) {
        readWindow(imageSeeker, kMaxDwgSeekerReadBytes, seekerBuf);
    } else {
        readWindow(0, kMaxDwgFallbackScanBytes, headBuf);
        if (totalFileSize > kMaxDwgFallbackScanBytes) {
            tailReadStart = totalFileSize - kMaxDwgFallbackScanBytes;
            readWindow(tailReadStart, kMaxDwgFallbackScanBytes, tailBuf);
        }
    }

    auto tryParseBuf = [&](const uint8_t* ptr, size_t len, bool isRawFileBuf, uint64_t startOff) -> bool {
        std::string uri;
        uint32_t w = 0, h = 0;
        if (parseDwgPreviewBuffer(
                ptr, len, isRawFileBuf, startOff,
                sentinel16, pngSig8,
                findPngSpanFn, parsePngDimFn,
                encodeBase64Fn, wrapDibFn, encodeRgbaFn,
                uri, w, h)) {
            res.ok = true;
            res.width = w;
            res.height = h;
            res.dataUri = std::move(uri);
            return true;
        }
        return false;
    };

    if (!seekerBuf.empty()) {
        const bool directSentinel =
            seekerBuf.size() >= 16u && std::memcmp(seekerBuf.data(), sentinel16, 16) == 0;
        if (!directSentinel) {
            std::vector<uint8_t> decompSection;
            if (tryDecompressR2004PreviewPages(
                    seekerBuf.data(), seekerBuf.size(), imageSeeker, sentinel16, decompSection)) {
                (void)tryParseBuf(decompSection.data(), decompSection.size(), false, 0);
            }
        }
        if (!res.ok) {
            (void)tryParseBuf(seekerBuf.data(), seekerBuf.size(), true, imageSeeker);
        }
    }

    if (!res.ok && hasValidSeeker) {
        readWindow(0, kMaxDwgFallbackScanBytes, headBuf);
        if (totalFileSize > kMaxDwgFallbackScanBytes) {
            tailReadStart = totalFileSize - kMaxDwgFallbackScanBytes;
            readWindow(tailReadStart, kMaxDwgFallbackScanBytes, tailBuf);
        }
    }
    CloseHandle(hFile); // Immediate zero-lock release!

    if (!res.ok && !headBuf.empty()) {
        (void)tryParseBuf(headBuf.data(), headBuf.size(), true, 0);
    }
    if (!res.ok && !tailBuf.empty()) {
        (void)tryParseBuf(tailBuf.data(), tailBuf.size(), true, tailReadStart);
    }

    if (res.ok && res.width > 0 && res.height > 0) {
        res.metaSummary = res.formatLabel + " · " + std::to_string(res.width) + "×" + std::to_string(res.height);
    }
    return res;
}

} // namespace tools3000::core::dwg_detail

#endif // TOOLS3000_CORE_UTILS_DWGPREVIEWDETAIL_H

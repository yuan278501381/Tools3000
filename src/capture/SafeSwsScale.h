#pragma once
// ─────────────────────────────────────────────────────────────────────────────
// SafeSwsScale.h — FFmpeg libswscale 64 字节对齐 + 尾部安全垫单一事实源工具
//
// 根治问题 (Issue #556 · 0xc0000374 STATUS_HEAP_CORRUPTION):
//   当目标或源分辨率宽度非 16/32/64 对齐（如 394x64 的 CV_8UC3 行步长 1182 字节）时，
//   OpenCV cv::Mat 与紧密排布 std::vector 既不满足 SIMD 行对齐，末尾也缺少
//   AV_INPUT_BUFFER_PADDING_SIZE (64B) 余量。libswscale AVX2/SSE 向量指令在
//   最后一行尾部写回或预读时会直接写穿堆尾校验头，引发致命堆损坏崩溃。
//
// 设计原则:
//   - 起始指针 64 字节对齐 + 行步长 64 字节对齐 + 尾部 >= 128 字节安全垫
//   - 支持外部传入可复用 SafeSwsScratchBuffer，热路径零重复堆分配
//   - Header-only、零外部额外依赖、原生兼容 x64 与 ARM64
//
// 版权声明: Copyright (c) 2026 Yy1 (yuan278501381) & Tools3000 contributors. GPL-3.0 License.
// ─────────────────────────────────────────────────────────────────────────────

#ifndef TOOLS3000_CAPTURE_SAFESWSSCALE_H
#define TOOLS3000_CAPTURE_SAFESWSSCALE_H

#include <opencv2/core.hpp>

extern "C" {
#include <libavcodec/avcodec.h>
#include <libavutil/frame.h>
#include <libswscale/swscale.h>
}

#include <algorithm>
#include <cstdint>
#include <cstring>
#include <limits>
#include <vector>

namespace tools3000::capture {

/// libswscale 对齐与尾部安全垫常量（满足 SSE/AVX2/AVX-512/NEON 及 AV_INPUT_BUFFER_PADDING_SIZE）
inline constexpr int kSafeSwsRowAlignment = 64;
inline constexpr size_t kSafeSwsTailPaddingBytes =
    (AV_INPUT_BUFFER_PADDING_SIZE * 2 > 128) ? static_cast<size_t>(AV_INPUT_BUFFER_PADDING_SIZE * 2) : 128u;

/// 将行字节数向上对齐到 64 字节边界，溢出时返回 0
[[nodiscard]] inline int alignSwsStride64(int minRowBytes) noexcept {
    if (minRowBytes <= 0) {
        return 0;
    }
    constexpr int kMask = kSafeSwsRowAlignment - 1;
    if (minRowBytes > (std::numeric_limits<int>::max)() - kMask) {
        return 0;
    }
    return (minRowBytes + kMask) & ~kMask;
}

/// 可复用的 64 字节起始对齐 + 64 字节行对齐 + 尾部安全垫暂存缓冲区
class SafeSwsScratchBuffer {
public:
    SafeSwsScratchBuffer() = default;

    /// 确保内部缓冲可容纳 height 行（每行 64B 对齐）外加尾部安全垫，返回 64B 对齐首地址
    [[nodiscard]] uint8_t* prepare(int minRowBytes, int height, int& outAlignedStride) {
        outAlignedStride = 0;
        if (minRowBytes <= 0 || height <= 0) {
            return nullptr;
        }
        const int stride = alignSwsStride64(minRowBytes);
        if (stride <= 0) {
            return nullptr;
        }
        const size_t strideSz = static_cast<size_t>(stride);
        const size_t heightSz = static_cast<size_t>(height);
        if (heightSz > ((std::numeric_limits<size_t>::max)() - kSafeSwsTailPaddingBytes - kSafeSwsRowAlignment) / strideSz) {
            return nullptr;
        }
        const size_t payloadBytes = strideSz * heightSz;
        const size_t requiredRawBytes = payloadBytes + kSafeSwsTailPaddingBytes + static_cast<size_t>(kSafeSwsRowAlignment);
        if (m_storage.size() < requiredRawBytes) {
            m_storage.assign(requiredRawBytes, 0u);
        } else {
            // 仅清零尾部安全垫，避免每帧无谓 memset 整个大缓冲
            uint8_t* base = alignedDataPtr();
            std::memset(base + payloadBytes, 0, kSafeSwsTailPaddingBytes);
        }
        outAlignedStride = stride;
        return alignedDataPtr();
    }

    void release() noexcept {
        m_storage.clear();
        m_storage.shrink_to_fit();
    }

    [[nodiscard]] size_t capacityBytes() const noexcept {
        return m_storage.capacity();
    }

private:
    [[nodiscard]] uint8_t* alignedDataPtr() noexcept {
        const auto rawAddr = reinterpret_cast<uintptr_t>(m_storage.data());
        const uintptr_t alignMask = static_cast<uintptr_t>(kSafeSwsRowAlignment - 1);
        const auto alignedAddr = (rawAddr + alignMask) & ~alignMask;
        return reinterpret_cast<uint8_t*>(alignedAddr);
    }

    std::vector<uint8_t> m_storage;
};

/// 将任意 FFmpeg AVFrame 安全经 libswscale 转换为 CV_8UC3 (BGR24) cv::Mat（零堆尾写穿）
[[nodiscard]] inline bool safeSwsScaleAvFrameToBgrMat(
    SwsContext* sws,
    const AVFrame* srcFrame,
    int dstW,
    int dstH,
    cv::Mat& outBgr,
    SafeSwsScratchBuffer* reusableScratch = nullptr) {
    if (!sws || !srcFrame || srcFrame->width <= 0 || srcFrame->height <= 0 || dstW <= 0 || dstH <= 0) {
        return false;
    }
    if (dstW > (std::numeric_limits<int>::max)() / 3) {
        return false;
    }
    const int tightRowBytes = dstW * 3;

    SafeSwsScratchBuffer localScratch;
    SafeSwsScratchBuffer& scratch = reusableScratch ? *reusableScratch : localScratch;
    int alignedStride = 0;
    uint8_t* alignedDst = scratch.prepare(tightRowBytes, dstH, alignedStride);
    if (!alignedDst || alignedStride < tightRowBytes) {
        return false;
    }

    uint8_t* dstData[4] = {alignedDst, nullptr, nullptr, nullptr};
    int dstLinesize[4] = {alignedStride, 0, 0, 0};
    const int scaledRows = sws_scale(
        sws,
        srcFrame->data,
        srcFrame->linesize,
        0,
        srcFrame->height,
        dstData,
        dstLinesize);
    if (scaledRows <= 0) {
        return false;
    }

    outBgr.create(dstH, dstW, CV_8UC3);
    if (outBgr.empty()) {
        return false;
    }
    for (int y = 0; y < dstH; ++y) {
        std::memcpy(
            outBgr.ptr<uint8_t>(y),
            alignedDst + static_cast<size_t>(y) * static_cast<size_t>(alignedStride),
            static_cast<size_t>(tightRowBytes));
    }
    return true;
}

/// 将任意 FFmpeg AVFrame 安全经 libswscale 转换为 BGRA 缓冲（64B 行对齐 + 尾部安全垫，返回紧凑 BGRA 或对齐步长）
[[nodiscard]] inline bool safeSwsScaleAvFrameToBgraBuffer(
    SwsContext* sws,
    const AVFrame* srcFrame,
    int dstW,
    int dstH,
    std::vector<uint8_t>& outBgra,
    int& outStride,
    SafeSwsScratchBuffer* reusableScratch = nullptr) {
    outBgra.clear();
    outStride = 0;
    if (!sws || !srcFrame || srcFrame->width <= 0 || srcFrame->height <= 0 || dstW <= 0 || dstH <= 0) {
        return false;
    }
    if (dstW > (std::numeric_limits<int>::max)() / 4) {
        return false;
    }
    const int tightRowBytes = dstW * 4;

    SafeSwsScratchBuffer localScratch;
    SafeSwsScratchBuffer& scratch = reusableScratch ? *reusableScratch : localScratch;
    int alignedStride = 0;
    uint8_t* alignedDst = scratch.prepare(tightRowBytes, dstH, alignedStride);
    if (!alignedDst || alignedStride < tightRowBytes) {
        return false;
    }

    uint8_t* dstData[4] = {alignedDst, nullptr, nullptr, nullptr};
    int dstLinesize[4] = {alignedStride, 0, 0, 0};
    const int scaledRows = sws_scale(
        sws,
        srcFrame->data,
        srcFrame->linesize,
        0,
        srcFrame->height,
        dstData,
        dstLinesize);
    if (scaledRows <= 0) {
        return false;
    }

    outBgra.resize(static_cast<size_t>(tightRowBytes) * static_cast<size_t>(dstH));
    for (int y = 0; y < dstH; ++y) {
        std::memcpy(
            outBgra.data() + static_cast<size_t>(y) * static_cast<size_t>(tightRowBytes),
            alignedDst + static_cast<size_t>(y) * static_cast<size_t>(alignedStride),
            static_cast<size_t>(tightRowBytes));
    }
    outStride = tightRowBytes;
    return true;
}

/// 将任意紧凑 packed 像素缓冲 (BGR24 / BGRA32) 安全经 libswscale 写入 AVFrame（杜绝 SIMD 源缓冲末尾读穿）
[[nodiscard]] inline bool safeSwsScalePackedToAvFrame(
    SwsContext* sws,
    const uint8_t* srcData,
    int srcStride,
    int srcWidth,
    int srcHeight,
    int bytesPerPixel,
    AVFrame* dstFrame,
    SafeSwsScratchBuffer* reusableScratch = nullptr) {
    if (!sws || !srcData || !dstFrame || srcWidth <= 0 || srcHeight <= 0 ||
        (bytesPerPixel != 3 && bytesPerPixel != 4)) {
        return false;
    }
    if (srcWidth > (std::numeric_limits<int>::max)() / bytesPerPixel) {
        return false;
    }
    const int tightRowBytes = srcWidth * bytesPerPixel;
    if (srcStride < tightRowBytes) {
        return false;
    }

    SafeSwsScratchBuffer localScratch;
    SafeSwsScratchBuffer& scratch = reusableScratch ? *reusableScratch : localScratch;
    int alignedStride = 0;
    uint8_t* alignedSrc = scratch.prepare(tightRowBytes, srcHeight, alignedStride);
    if (!alignedSrc || alignedStride < tightRowBytes) {
        return false;
    }

    const size_t padPerRow = static_cast<size_t>(alignedStride - tightRowBytes);
    for (int y = 0; y < srcHeight; ++y) {
        uint8_t* dstRow = alignedSrc + static_cast<size_t>(y) * static_cast<size_t>(alignedStride);
        const uint8_t* srcRow = srcData + static_cast<size_t>(y) * static_cast<size_t>(srcStride);
        std::memcpy(dstRow, srcRow, static_cast<size_t>(tightRowBytes));
        if (padPerRow > 0) {
            std::memset(dstRow + tightRowBytes, 0, padPerRow);
        }
    }

    const uint8_t* srcSlice[4] = {alignedSrc, nullptr, nullptr, nullptr};
    int srcLinesize[4] = {alignedStride, 0, 0, 0};
    return sws_scale(
        sws,
        srcSlice,
        srcLinesize,
        0,
        srcHeight,
        dstFrame->data,
        dstFrame->linesize) > 0;
}

/// 将 BGR24 cv::Mat 安全经 libswscale 写入目标编码 AVFrame（杜绝 SIMD 源缓冲末尾读穿）
[[nodiscard]] inline bool safeSwsScaleBgrMatToAvFrame(
    SwsContext* sws,
    const cv::Mat& srcBgr,
    AVFrame* dstFrame,
    SafeSwsScratchBuffer* reusableScratch = nullptr) {
    if (srcBgr.empty() || srcBgr.type() != CV_8UC3) {
        return false;
    }
    return safeSwsScalePackedToAvFrame(
        sws,
        srcBgr.data,
        static_cast<int>(srcBgr.step[0]),
        srcBgr.cols,
        srcBgr.rows,
        3,
        dstFrame,
        reusableScratch);
}

} // namespace tools3000::capture

#endif // TOOLS3000_CAPTURE_SAFESWSSCALE_H

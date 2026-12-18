#pragma once
// ─────────────────────────────────────────────────────────────────────────────
// PinAlphaUtils.h — 透明 PNG 贴图 Per-Pixel Alpha 纯像素工具单一事实源
// ─────────────────────────────────────────────────────────────────────────────

#ifndef TOOLS3000_CAPTURE_PINALPHAUTILS_H
#define TOOLS3000_CAPTURE_PINALPHAUTILS_H

#include <cstddef>
#include <cstdint>
#include <opencv2/core.hpp>

namespace tools3000::capture::PinAlphaUtils {

/// 检测图像是否包含真实透明像素（4 通道 BGRA 且至少存在 1 个 alpha < 255 像素）
inline bool imageHasRealTransparency(const cv::Mat& image) noexcept {
    if (image.empty() || image.type() != CV_8UC4) {
        return false;
    }
    for (int r = 0; r < image.rows; ++r) {
        const auto* row = image.ptr<cv::Vec4b>(r);
        for (int c = 0; c < image.cols; ++c) {
            if (row[c][3] < 255) {
                return true;
            }
        }
    }
    return false;
}

/// 对 UpdateLayeredWindow 预乘 BGRA 缓冲施加可命中透明保底：
/// 非穿透态下将 alpha==0 写入 (0,0,0,1)（0.39% 肉眼不可见），保证透明区域依然可拖动、缩放与右键交互。
inline void applyTransparentHitTestAlphaFloor(uint32_t* bgraPixels, size_t pixelCount) noexcept {
    if (!bgraPixels || pixelCount == 0) return;
    for (size_t i = 0; i < pixelCount; ++i) {
        if ((bgraPixels[i] & 0xFF000000u) == 0u) {
            bgraPixels[i] = 0x01000000u;
        }
    }
}

}  // namespace tools3000::capture::PinAlphaUtils

#endif  // TOOLS3000_CAPTURE_PINALPHAUTILS_H

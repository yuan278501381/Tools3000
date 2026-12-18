#pragma once
// ─────────────────────────────────────────────────────────────────────────────
// DeepOcrTileDetector — DeepOCR 长截图纵向滑窗切片规划与跨片检测框去重引擎
//
// 职责:
//   1. 判断输入图像是否为高纵横比超长截图（普通尺寸截图零开销直通）
//   2. 生成高清晰度纵向滑窗切片计划（保证切片内缩放比 >= 0.75x，相邻重叠 160~200px）
//   3. 将各片 DBNet 四点检测框映射回原图坐标系，并执行跨片重叠去重与切缝截断残框抑制
//
// 版权声明: Copyright (c) 2026 Yy1 (yuan278501381) & Tools3000 contributors.
// ─────────────────────────────────────────────────────────────────────────────

#ifndef TOOLS3000_OCR_DEEPOCRTILEDETECTOR_H
#define TOOLS3000_OCR_DEEPOCRTILEDETECTOR_H

#include "ocr/DeepOcrEngine.h"

#include <vector>

namespace tools3000::ocr {

struct DeepOcrVerticalTile {
    int yStart = 0;         // 原图纵向起点（含）
    int yEnd = 0;           // 原图纵向终点（不含）
    int overlapTop = 0;     // 与上一片重叠高度 (px)
    int overlapBottom = 0;  // 与下一片重叠高度 (px)

    int height() const noexcept { return yEnd - yStart; }
};

struct DeepOcrTilePlan {
    bool useTiling = false;
    std::vector<DeepOcrVerticalTile> tiles;
};

class DeepOcrTileDetector {
public:
    static constexpr int kMinTiledOverlapPx = 160;
    static constexpr int kMaxTiledOverlapPx = 200;
    static constexpr int kMaxVerticalTiles = 32;
    static constexpr float kMinTallAspectRatio = 1.8f;

    /// 规划超长截图纵向滑窗切片方案；常规尺寸或非细长图返回 useTiling = false（0 额外开销直通）
    static DeepOcrTilePlan planVerticalTiles(
        int origWidth,
        int origHeight,
        int detMaxSideLen = DeepOcrConstants::kDetMaxSideLen) noexcept;

    /// 将各切片的局部 DBNet 检测框映射回原图全局坐标，并执行跨重叠区去重与边界断裂框抑制
    static std::vector<DbDetectedQuad> mergeTiledQuads(
        const std::vector<std::vector<DbDetectedQuad>>& perTileQuads,
        const DeepOcrTilePlan& plan,
        int origWidth,
        int origHeight);
};

} // namespace tools3000::ocr

#endif // TOOLS3000_OCR_DEEPOCRTILEDETECTOR_H

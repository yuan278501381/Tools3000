// ─────────────────────────────────────────────────────────────────────────────
// DeepOcrTileDetector.cpp — DeepOCR 长截图纵向滑窗切片规划与跨片检测框去重实现
//
// 版权声明: Copyright (c) 2026 Yy1 (yuan278501381) & Tools3000 contributors.
// ─────────────────────────────────────────────────────────────────────────────

#include "ocr/DeepOcrTileDetector.h"

#include <algorithm>
#include <cfloat>
#include <cmath>

namespace tools3000::ocr {

namespace {

struct MappedQuadCandidate {
    DbDetectedQuad quad{};
    float minX = 0.0f;
    float minY = 0.0f;
    float maxX = 0.0f;
    float maxY = 0.0f;
    float width = 0.0f;
    float height = 0.0f;
    float area = 0.0f;
    size_t tileIndex = 0;
    bool touchesCutEdge = false;
    bool suppressed = false;

    float qualityScore() const noexcept {
        const float edgePenalty = touchesCutEdge ? 0.35f : 1.0f;
        return area * (0.65f + 0.35f * std::clamp(quad.score, 0.0f, 1.0f)) * edgePenalty;
    }
};

bool isSameDetectionAcrossTiles(const MappedQuadCandidate& a, const MappedQuadCandidate& b) noexcept {
    if (a.tileIndex == b.tileIndex) return false;

    const float ix1 = (std::max)(a.minX, b.minX);
    const float iy1 = (std::max)(a.minY, b.minY);
    const float ix2 = (std::min)(a.maxX, b.maxX);
    const float iy2 = (std::min)(a.maxY, b.maxY);
    const float iw = ix2 - ix1;
    const float ih = iy2 - iy1;
    if (iw <= 0.0f || ih <= 0.0f) return false;

    const float interArea = iw * ih;
    const float unionArea = a.area + b.area - interArea;
    const float minArea = (std::max)(1.0f, (std::min)(a.area, b.area));
    const float iou = (unionArea > 1e-3f) ? (interArea / unionArea) : 0.0f;
    if (iou >= 0.35f) return true;

    const float containment = interArea / minArea;
    if (containment >= 0.55f) return true;

    const float minH = (std::max)(1.0f, (std::min)(a.height, b.height));
    const float minW = (std::max)(1.0f, (std::min)(a.width, b.width));
    const float yOverlapRatio = ih / minH;
    const float xOverlapRatio = iw / minW;
    if (yOverlapRatio >= 0.60f && xOverlapRatio >= 0.50f) {
        return true;
    }

    // 切缝截断残框：若其中一方紧贴切片内部切缝，且横向高度重合、纵向与完整框存在明显重叠，则判定为同一行断裂残框
    if ((a.touchesCutEdge || b.touchesCutEdge) && yOverlapRatio >= 0.35f && xOverlapRatio >= 0.55f) {
        return true;
    }
    return false;
}

} // namespace

DeepOcrTilePlan DeepOcrTileDetector::planVerticalTiles(
    int origWidth,
    int origHeight,
    int detMaxSideLen) noexcept {
    DeepOcrTilePlan plan{};
    if (origWidth < 64 || origHeight <= 0 || detMaxSideLen <= 0) {
        return plan;
    }

    const int triggerHeight = (detMaxSideLen * 3) / 2;
    const float aspect = static_cast<float>(origHeight) / static_cast<float>(origWidth);
    if (origHeight <= triggerHeight || aspect < kMinTallAspectRatio) {
        return plan;
    }

    // 规划切片高度：尽量保证切片送入 DBNet 时保持 >= 0.75x 清晰分辨率，同时防极端超长图切片数爆炸
    int targetTileH = detMaxSideLen;
    if (origWidth > detMaxSideLen) {
        targetTileH = std::clamp(origWidth, detMaxSideLen, (detMaxSideLen * 4) / 3);
    } else {
        const int maxForScale75 = static_cast<int>(std::floor(static_cast<float>(detMaxSideLen) / 0.75f));
        targetTileH = (std::min)(detMaxSideLen, maxForScale75);
    }

    int overlapPx = std::clamp(targetTileH / 7, kMinTiledOverlapPx, kMaxTiledOverlapPx);
    if (overlapPx >= targetTileH / 2) {
        overlapPx = targetTileH / 4;
    }

    // 极端超长截图防护：若按默认窗高会超过最大切片数，平滑放宽窗高以控制总延迟
    const int minStep = (std::max)(64, targetTileH - overlapPx);
    const int estCount = 1 + (std::max)(0, origHeight - targetTileH + minStep - 1) / minStep;
    if (estCount > kMaxVerticalTiles) {
        const int requiredStep = (origHeight - overlapPx + kMaxVerticalTiles - 1) / kMaxVerticalTiles;
        targetTileH = (std::max)(targetTileH, requiredStep + overlapPx);
    }

    const int step = (std::max)(64, targetTileH - overlapPx);
    std::vector<DeepOcrVerticalTile> tiles;
    int y = 0;
    while (y < origHeight) {
        int yEnd = (std::min)(origHeight, y + targetTileH);
        int yStart = y;
        if (yEnd == origHeight && yStart > 0 && (yEnd - yStart) < targetTileH) {
            const int pulledStart = (std::max)(0, origHeight - targetTileH);
            if (tiles.empty() || pulledStart > tiles.back().yStart) {
                yStart = pulledStart;
            }
        }
        DeepOcrVerticalTile tile{};
        tile.yStart = yStart;
        tile.yEnd = yEnd;
        tiles.push_back(tile);
        if (yEnd >= origHeight) break;
        y = yStart + step;
    }

    if (tiles.size() <= 1u) {
        return plan;
    }

    for (size_t i = 0; i < tiles.size(); ++i) {
        if (i > 0) {
            tiles[i].overlapTop = (std::max)(0, tiles[i - 1].yEnd - tiles[i].yStart);
        }
        if (i + 1 < tiles.size()) {
            tiles[i].overlapBottom = (std::max)(0, tiles[i].yEnd - tiles[i + 1].yStart);
        }
    }

    plan.useTiling = true;
    plan.tiles = std::move(tiles);
    return plan;
}

std::vector<DbDetectedQuad> DeepOcrTileDetector::mergeTiledQuads(
    const std::vector<std::vector<DbDetectedQuad>>& perTileQuads,
    const DeepOcrTilePlan& plan,
    int origWidth,
    int origHeight) {
    if (plan.tiles.empty() || perTileQuads.empty() || origWidth <= 0 || origHeight <= 0) {
        return {};
    }

    const size_t tileCount = (std::min)(perTileQuads.size(), plan.tiles.size());
    std::vector<MappedQuadCandidate> candidates;
    size_t totalReserve = 0;
    for (size_t t = 0; t < tileCount; ++t) totalReserve += perTileQuads[t].size();
    candidates.reserve(totalReserve);

    constexpr float kCutEdgeMarginPx = 6.0f;

    for (size_t t = 0; t < tileCount; ++t) {
        const auto& tile = plan.tiles[t];
        const float tileH = static_cast<float>(tile.height());
        const bool hasTopSeam = (t > 0 && tile.overlapTop > 0);
        const bool hasBottomSeam = (t + 1 < tileCount && tile.overlapBottom > 0);

        for (const auto& localQuad : perTileQuads[t]) {
            float localMinY = FLT_MAX;
            float localMaxY = -FLT_MAX;
            float minX = FLT_MAX;
            float minY = FLT_MAX;
            float maxX = -FLT_MAX;
            float maxY = -FLT_MAX;

            DbDetectedQuad globalQuad = localQuad;
            for (size_t k = 0; k < 4; ++k) {
                localMinY = (std::min)(localMinY, localQuad.corners[k].y);
                localMaxY = (std::max)(localMaxY, localQuad.corners[k].y);
                const float gx = std::clamp(localQuad.corners[k].x, 0.0f, static_cast<float>(origWidth));
                const float gy = std::clamp(localQuad.corners[k].y + static_cast<float>(tile.yStart),
                                            0.0f, static_cast<float>(origHeight));
                globalQuad.corners[k] = cv::Point2f(gx, gy);
                minX = (std::min)(minX, gx);
                minY = (std::min)(minY, gy);
                maxX = (std::max)(maxX, gx);
                maxY = (std::max)(maxY, gy);
            }

            const float w = maxX - minX;
            const float h = maxY - minY;
            if (w < DeepOcrConstants::kDetMinBoxSidePx || h < DeepOcrConstants::kDetMinBoxSidePx) {
                continue;
            }

            const bool touchesTopCut = hasTopSeam && (localMinY <= kCutEdgeMarginPx);
            const bool touchesBottomCut = hasBottomSeam && (localMaxY >= tileH - kCutEdgeMarginPx);

            MappedQuadCandidate cand{};
            cand.quad = globalQuad;
            cand.minX = minX;
            cand.minY = minY;
            cand.maxX = maxX;
            cand.maxY = maxY;
            cand.width = w;
            cand.height = h;
            cand.area = w * h;
            cand.tileIndex = t;
            cand.touchesCutEdge = touchesTopCut || touchesBottomCut;
            candidates.push_back(cand);
        }
    }

    // 跨重叠区成对比较：淘汰重复检出与内部切缝截断残框，保留更完整且不触缝的检测框
    for (size_t i = 0; i < candidates.size(); ++i) {
        if (candidates[i].suppressed) continue;
        for (size_t j = i + 1; j < candidates.size(); ++j) {
            if (candidates[j].suppressed) continue;
            if (!isSameDetectionAcrossTiles(candidates[i], candidates[j])) continue;

            const auto& a = candidates[i];
            const auto& b = candidates[j];
            bool keepA = true;
            if (a.touchesCutEdge != b.touchesCutEdge) {
                keepA = !a.touchesCutEdge;
            } else {
                keepA = (a.qualityScore() >= b.qualityScore());
            }
            if (keepA) {
                candidates[j].suppressed = true;
            } else {
                candidates[i].suppressed = true;
                break;
            }
        }
    }

    std::vector<const MappedQuadCandidate*> kept;
    kept.reserve(candidates.size());
    for (const auto& c : candidates) {
        if (!c.suppressed) kept.push_back(&c);
    }

    std::sort(kept.begin(), kept.end(), [](const MappedQuadCandidate* a, const MappedQuadCandidate* b) {
        const float cyA = 0.5f * (a->minY + a->maxY);
        const float cyB = 0.5f * (b->minY + b->maxY);
        const float rowTol = (std::max)(6.0f, (std::min)(a->height, b->height) * 0.45f);
        if (std::abs(cyA - cyB) > rowTol) return cyA < cyB;
        return a->minX < b->minX;
    });

    std::vector<DbDetectedQuad> merged;
    merged.reserve(kept.size());
    for (const auto* c : kept) {
        merged.push_back(c->quad);
    }
    return merged;
}

} // namespace tools3000::ocr

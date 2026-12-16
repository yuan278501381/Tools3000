#pragma once
// ─────────────────────────────────────────────────────────────────────────────
// PinGridLayout — 贴图自适应不重叠网格平铺纯算法 (SSOT)
//
// 职责:
//   1. 基于显示器工作区尺寸与 DPI 缩放计算最优 (cols, rows) 网格单元
//   2. 按各贴图宽高比等比缩放并居中落位，保证零重叠、零出界、清晰锐利
//   3. 支持折叠态贴图保持紧凑胶囊尺寸（超格时安全钳制）
// ─────────────────────────────────────────────────────────────────────────────

#ifndef TOOLS3000_CAPTURE_PINGRIDLAYOUT_H
#define TOOLS3000_CAPTURE_PINGRIDLAYOUT_H

#include <windows.h>
#include <algorithm>
#include <cmath>
#include <vector>

namespace tools3000::capture {

/// 自适应网格平铺输入项（原图/当前尺寸与是否保持紧凑胶囊尺寸）
struct PinGridItemInput {
    int width = 1;
    int height = 1;
    bool preserveSize = false;
};

/// 自适应网格平铺计算结果（保证零重叠、零出界、按宽高比居中落位）
struct PinGridCellRect {
    int x = 0;
    int y = 0;
    int width = 1;
    int height = 1;
};

/// 纯算法：基于工作区尺寸计算最优 (cols, rows) 不重叠网格平铺坐标与等比缩放目标尺寸
inline std::vector<PinGridCellRect> computeAdaptivePinGridTileLayout(
    const RECT& workArea,
    const std::vector<PinGridItemInput>& items,
    float dpiScale,
    bool reserveTopGroupBar) {
    std::vector<PinGridCellRect> results;
    const size_t n = items.size();
    if (n == 0) {
        return results;
    }

    const float scale = std::clamp(dpiScale, 1.0f, 4.0f);
    const int waW = (std::max)(1, static_cast<int>(workArea.right - workArea.left));
    const int waH = (std::max)(1, static_cast<int>(workArea.bottom - workArea.top));

    int marginX = static_cast<int>(std::lround(24.0f * scale));
    int marginTop = static_cast<int>(std::lround((reserveTopGroupBar ? 58.0f : 24.0f) * scale));
    int marginBottom = static_cast<int>(std::lround(24.0f * scale));
    int gap = static_cast<int>(std::lround(14.0f * scale));

    if (marginX * 2 >= waW) {
        marginX = (std::max)(0, waW / 16);
    }
    if (marginTop + marginBottom >= waH) {
        marginTop = (std::max)(0, waH / 16);
        marginBottom = (std::max)(0, waH / 16);
    }

    const int areaLeft = workArea.left + marginX;
    const int areaTop = workArea.top + marginTop;
    const int availW = (std::max)(1, waW - marginX * 2);
    const int availH = (std::max)(1, waH - marginTop - marginBottom);

    auto fitInsideCell = [](const PinGridItemInput& item, int cellW, int cellH, int& outW, int& outH) {
        const int srcW = (std::max)(1, item.width);
        const int srcH = (std::max)(1, item.height);
        if (item.preserveSize) {
            outW = std::clamp(srcW, 1, cellW);
            outH = std::clamp(srcH, 1, cellH);
            return;
        }
        const double sx = static_cast<double>(cellW) / static_cast<double>(srcW);
        const double sy = static_cast<double>(cellH) / static_cast<double>(srcH);
        const double fitScale = (std::min)({1.0, sx, sy});
        outW = std::clamp(static_cast<int>(std::floor(static_cast<double>(srcW) * fitScale)), 1, cellW);
        outH = std::clamp(static_cast<int>(std::floor(static_cast<double>(srcH) * fitScale)), 1, cellH);
    };

    int bestCols = 1;
    int bestRows = static_cast<int>(n);
    int bestGap = gap;
    double bestScore = -1.0;

    auto evaluateGrid = [&](int tryGap) {
        for (int cols = 1; cols <= static_cast<int>(n); ++cols) {
            const int rows = static_cast<int>((n + static_cast<size_t>(cols) - 1) / static_cast<size_t>(cols));
            const int totalGapX = (cols - 1) * tryGap;
            const int totalGapY = (rows - 1) * tryGap;
            if (totalGapX >= availW || totalGapY >= availH) {
                continue;
            }
            const int cellW = (availW - totalGapX) / cols;
            const int cellH = (availH - totalGapY) / rows;
            if (cellW < 1 || cellH < 1) {
                continue;
            }

            double totalRenderedArea = 0.0;
            for (const auto& item : items) {
                int tw = 1, th = 1;
                fitInsideCell(item, cellW, cellH, tw, th);
                totalRenderedArea += static_cast<double>(tw) * static_cast<double>(th);
            }
            const int emptySlots = cols * rows - static_cast<int>(n);
            const double cellAspect = static_cast<double>(cellW) / static_cast<double>(cellH);
            const double screenAspect = static_cast<double>(availW) / static_cast<double>(availH);
            const double aspectPenalty = std::abs(std::log((std::max)(0.05, cellAspect / (std::max)(0.05, screenAspect))));
            const double score = totalRenderedArea - static_cast<double>(emptySlots) * 8.0 - aspectPenalty * 4.0;
            if (score > bestScore) {
                bestScore = score;
                bestCols = cols;
                bestRows = rows;
                bestGap = tryGap;
            }
        }
    };

    evaluateGrid(gap);
    if (bestScore < 0.0) {
        evaluateGrid(0);
    }
    if (bestScore < 0.0) {
        bestCols = static_cast<int>(std::ceil(std::sqrt(static_cast<double>(n))));
        bestRows = static_cast<int>((n + static_cast<size_t>(bestCols) - 1) / static_cast<size_t>(bestCols));
        bestGap = 0;
    }

    const int cellW = (std::max)(1, (availW - (bestCols - 1) * bestGap) / bestCols);
    const int cellH = (std::max)(1, (availH - (bestRows - 1) * bestGap) / bestRows);
    const int gridTotalW = bestCols * cellW + (bestCols - 1) * bestGap;
    const int gridTotalH = bestRows * cellH + (bestRows - 1) * bestGap;
    const int gridOriginX = areaLeft + (std::max)(0, (availW - gridTotalW) / 2);
    const int gridOriginY = areaTop + (std::max)(0, (availH - gridTotalH) / 2);

    results.reserve(n);
    for (size_t idx = 0; idx < n; ++idx) {
        const int row = static_cast<int>(idx) / bestCols;
        const int col = static_cast<int>(idx) % bestCols;
        const int cellX = gridOriginX + col * (cellW + bestGap);
        const int cellY = gridOriginY + row * (cellH + bestGap);
        int tw = 1;
        int th = 1;
        fitInsideCell(items[idx], cellW, cellH, tw, th);
        const int px = cellX + (cellW - tw) / 2;
        const int py = cellY + (cellH - th) / 2;
        results.push_back(PinGridCellRect{px, py, tw, th});
    }
    return results;
}

}  // namespace tools3000::capture

#endif  // TOOLS3000_CAPTURE_PINGRIDLAYOUT_H

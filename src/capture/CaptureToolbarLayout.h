#pragma once

#include "capture/CaptureState.h"
#include <algorithm>
#include <array>

namespace tools3000::capture {

/// 解析给定参考矩形（选区或锚点）在虚拟画布中归属的最佳物理显示器可见边界
/// （最大相交面积优先，次选最近中心距离；单屏或无快照时安全回退全画布，绝不坠入 L 型虚拟桌面黑洞）。
D2D1_RECT_F resolveCaptureViewportBounds(const CaptureState& state,
                                         const D2D1_RECT_F& referenceRect,
                                         D2D1_SIZE_F surfaceSize) noexcept;

float resolveCaptureToolbarUiScale(const CaptureState& state, const D2D1_RECT_F& viewport) noexcept;

/// Build the same command for a tool reached through the overflow menu.
bool captureToolForId(const CaptureState& state, std::string_view id, ToolbarButton& button);
const wchar_t* scrollDirectionHint(bool chinese);

/// Rebuilds the capture/record toolbar from one shared layout algorithm used by
/// both painting and hit testing. Rows wrap when high-DPI controls would exceed
/// the physical work surface.
void rebuildCaptureToolbar(CaptureState& state, const D2D1_RECT_F& selectionRect,
                           D2D1_SIZE_F surfaceSize);

/// 执行截图向区域录屏模式的原子转换与状态清理
void transitionToRecordMode(CaptureState& state);

/// 获取工具栏按钮的悬停提示文本（传入 options 时动态反映「完成」按钮的真实交付动作）
std::wstring tooltipForButton(
    const ToolbarButton& button,
    bool chinese,
    const CaptureOptions* options = nullptr);

/// 计算悬停提示浮层矩形（含双工具栏跨栏避让、侧边竖排圆钮水平弹出与多屏物理视口约束）
D2D1_RECT_F calculateTooltipRect(const D2D1_RECT_F& buttonRect, float tw, float th, float scale,
                                 D2D1_SIZE_F surfaceSize, const D2D1_RECT_F& selRect,
                                 const D2D1_RECT_F& secondaryRect,
                                 const D2D1_RECT_F& primaryRect = {},
                                 bool isVerticalSideBar = false,
                                 const D2D1_RECT_F* viewportBounds = nullptr);

/// 尺寸仪表舱弹出配置菜单（px / dp 切换、坐标开关、单位开关、常用像素预设与自定义尺寸输入）单一事实源几何布局
struct SizeMenuLayout {
    D2D1_RECT_F menuRect{};
    D2D1_RECT_F segmentTrackRect{};
    D2D1_RECT_F pxSegmentRect{};
    D2D1_RECT_F dpSegmentRect{};
    D2D1_RECT_F formulaRect{};
    float dividerY = 0.0f;
    D2D1_RECT_F positionRowRect{};
    D2D1_RECT_F positionSwitchRect{};
    D2D1_RECT_F unitRowRect{};
    D2D1_RECT_F unitSwitchRect{};
    float presetsDividerY = 0.0f;
    D2D1_RECT_F presetsHeaderRect{};
    std::array<D2D1_RECT_F, 5> presetChipRects{};
    D2D1_RECT_F customSizeRowRect{};
};

/// 根据已定位的菜单外框计算内部各交互分区精确几何（供绘制与点击命中共享）
SizeMenuLayout computeSizeMenuLayoutFromRect(const D2D1_RECT_F& menuRect, float scale);

/// 根据尺寸胶囊 HUD 位置与当前显示器视口边界计算完整尺寸配置菜单几何布局
SizeMenuLayout computeSizeMenuLayout(const D2D1_RECT_F& hudRect, D2D1_SIZE_F surfaceSize, float scale,
                                     const D2D1_RECT_F* viewportBounds = nullptr);

/// 选区比例预设气泡弹窗几何布局（尺寸胶囊徽章、主工具栏按钮与侧边栏按钮共用单一事实源）(#478)
struct AspectRatioPopupLayout {
    D2D1_RECT_F panelRect{};
    D2D1_RECT_F titleRect{};
    D2D1_RECT_F swapButtonRect{};
    float dividerY = 0.0f;
    std::array<D2D1_RECT_F, static_cast<std::size_t>(AspectRatioPreset::COUNT)> itemRects{};
    float scale = 1.0f;
};

/// 根据锚点矩形与物理视口边界计算选区比例预设气泡弹窗精确布局（自动上下翻转与边界防溢出）
inline AspectRatioPopupLayout computeAspectRatioPopupLayout(
    const D2D1_RECT_F& anchorRect,
    D2D1_SIZE_F surfaceSize,
    float scale,
    const D2D1_RECT_F* viewportBounds = nullptr,
    const D2D1_RECT_F* avoidToolbarRect = nullptr) {
    const float s = std::clamp(scale > 0.0f ? scale : 1.0f, 0.5f, 5.0f);
    AspectRatioPopupLayout out{};
    out.scale = s;

    const float padX = 10.0f * s;
    const float padY = 9.0f * s;
    const float headerH = 26.0f * s;
    const float dividerGap = 6.0f * s;
    const float cellGap = 5.0f * s;
    const float cellH = 28.0f * s;
    const float panelW = 244.0f * s;
    const float panelH = padY + headerH + dividerGap * 2.0f + 4.0f * cellH + 3.0f * cellGap + padY;

    const float margin = 6.0f * s;
    const float gap = 8.0f * s;
    const bool useVp = (viewportBounds != nullptr &&
                        viewportBounds->right > viewportBounds->left + 32.0f &&
                        viewportBounds->bottom > viewportBounds->top + 32.0f);
    const float vpL = useVp ? viewportBounds->left : 0.0f;
    const float vpT = useVp ? viewportBounds->top : 0.0f;
    const float vpR = useVp ? viewportBounds->right : surfaceSize.width;
    const float vpB = useVp ? viewportBounds->bottom : surfaceSize.height;

    const float minX = vpL + margin;
    const float maxX = (std::max)(minX, vpR - margin - panelW);
    const float minY = vpT + margin;
    const float maxY = (std::max)(minY, vpB - margin - panelH);

    const float anchorCx = (anchorRect.left + anchorRect.right) * 0.5f;
    const float panelX = std::clamp(anchorCx - panelW * 0.5f, minX, maxX);

    auto overlapsAvoid = [&](float py) -> bool {
        if (!avoidToolbarRect || avoidToolbarRect->right <= avoidToolbarRect->left ||
            avoidToolbarRect->bottom <= avoidToolbarRect->top) {
            return false;
        }
        return panelX < avoidToolbarRect->right && (panelX + panelW) > avoidToolbarRect->left &&
               py < avoidToolbarRect->bottom && (py + panelH) > avoidToolbarRect->top;
    };

    const float belowY = anchorRect.bottom + gap;
    const float aboveY = anchorRect.top - gap - panelH;
    const bool fitsBelow = (belowY + panelH <= vpB - margin);
    const bool fitsAbove = (aboveY >= minY);

    float panelY = belowY;
    if (fitsBelow && !overlapsAvoid(belowY)) {
        panelY = belowY;
    } else if (fitsAbove && !overlapsAvoid(aboveY)) {
        panelY = aboveY;
    } else if (fitsBelow) {
        panelY = belowY;
    } else if (fitsAbove) {
        panelY = aboveY;
    } else {
        const float spaceBelow = (vpB - margin) - belowY;
        const float spaceAbove = (anchorRect.top - gap) - minY;
        panelY = (spaceAbove > spaceBelow) ? aboveY : belowY;
    }
    panelY = std::clamp(panelY, minY, maxY);

    out.panelRect = D2D1::RectF(panelX, panelY, panelX + panelW, panelY + panelH);
    const float swapW = 62.0f * s;
    const float swapH = 22.0f * s;
    const float headerTop = panelY + padY;
    out.titleRect = D2D1::RectF(panelX + padX, headerTop, panelX + panelW - padX - swapW - 6.0f * s, headerTop + headerH);
    out.swapButtonRect = D2D1::RectF(
        panelX + panelW - padX - swapW, headerTop + (headerH - swapH) * 0.5f,
        panelX + panelW - padX, headerTop + (headerH + swapH) * 0.5f);
    out.dividerY = headerTop + headerH + dividerGap;

    const float gridTop = out.dividerY + dividerGap;
    const float innerW = panelW - padX * 2.0f;
    const float colW = (innerW - cellGap * 2.0f) / 3.0f;

    auto cellRect = [&](int row, int col, int colSpan) -> D2D1_RECT_F {
        const float cx = panelX + padX + static_cast<float>(col) * (colW + cellGap);
        const float cy = gridTop + static_cast<float>(row) * (cellH + cellGap);
        const float cw = static_cast<float>(colSpan) * colW + static_cast<float>(colSpan - 1) * cellGap;
        return D2D1::RectF(cx, cy, cx + cw, cy + cellH);
    };

    // Row 0: [ Free (2 cols) ] [ 1:1 ]
    out.itemRects[static_cast<std::size_t>(AspectRatioPreset::Free)] = cellRect(0, 0, 2);
    out.itemRects[static_cast<std::size_t>(AspectRatioPreset::Ratio_1_1)] = cellRect(0, 2, 1);
    // Row 1: [ 4:3 ] [ 3:2 ] [ 16:9 ]
    out.itemRects[static_cast<std::size_t>(AspectRatioPreset::Ratio_4_3)] = cellRect(1, 0, 1);
    out.itemRects[static_cast<std::size_t>(AspectRatioPreset::Ratio_3_2)] = cellRect(1, 1, 1);
    out.itemRects[static_cast<std::size_t>(AspectRatioPreset::Ratio_16_9)] = cellRect(1, 2, 1);
    // Row 2: [ 16:10 ] [ 21:9 ] [ 1.618:1 ]
    out.itemRects[static_cast<std::size_t>(AspectRatioPreset::Ratio_16_10)] = cellRect(2, 0, 1);
    out.itemRects[static_cast<std::size_t>(AspectRatioPreset::Ratio_21_9)] = cellRect(2, 1, 1);
    out.itemRects[static_cast<std::size_t>(AspectRatioPreset::Ratio_Golden)] = cellRect(2, 2, 1);
    // Row 3: [ 9:16 ] [ 3:4 ] [ 2:3 ]
    out.itemRects[static_cast<std::size_t>(AspectRatioPreset::Ratio_9_16)] = cellRect(3, 0, 1);
    out.itemRects[static_cast<std::size_t>(AspectRatioPreset::Ratio_3_4)] = cellRect(3, 1, 1);
    out.itemRects[static_cast<std::size_t>(AspectRatioPreset::Ratio_2_3)] = cellRect(3, 2, 1);
    return out;
}

/// 悬停在调色盘按钮 (ChooseCustomColor / SelectColor) 上滚动滚轮时微调不透明度 (30..255, +-15) 或明度 (Ctrl+滚轮, +-6%)
void adjustPaletteColorByWheel(CaptureState& state, MarkupTool btnTool, int delta, bool adjustBrightness);

}  // namespace tools3000::capture

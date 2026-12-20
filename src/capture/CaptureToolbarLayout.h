#pragma once

#include "capture/CaptureState.h"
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

/// 悬停在调色盘按钮 (ChooseCustomColor / SelectColor) 上滚动滚轮时微调不透明度 (30..255, +-15) 或明度 (Ctrl+滚轮, +-6%)
void adjustPaletteColorByWheel(CaptureState& state, MarkupTool btnTool, int delta, bool adjustBrightness);

}  // namespace tools3000::capture

#pragma once
// ─────────────────────────────────────────────────────────────────────────────
// SeasonalToolbarDecorator.h — 截图主工具栏 Direct2D 纯静态节日点缀装饰器
//
// 设计原则：
//   1. 视觉权重 <= 5%：左上角精致挂件 + 顶边 2~3px 自然起伏微边线 + 边角极淡纹理；
//   2. 纯静态高精矢量绘制：0 持续 GPU 刷新、0 额外帧循环、0 命中测试干扰；
//   3. 选区与屏幕边界感知：当工具栏上方紧贴选区或屏幕顶边剩余高度 < 16px 时，
//      自动翻转至背离选区的安全角或平滑收敛至面板圆角内侧，绝不遮挡待截像素或被裁半；
//   4. 深浅双主题高对比自适应：浅色模式积雪采用淡冰蓝 + 细腻冷灰描边，绝不隐身。
// ─────────────────────────────────────────────────────────────────────────────

#ifndef TOOLS3000_CAPTURE_SEASONALTOOLBARDECORATOR_H
#define TOOLS3000_CAPTURE_SEASONALTOOLBARDECORATOR_H

#include "core/utils/SeasonalDecorations.h"

#include <d2d1.h>
#include <algorithm>
#include <cstdint>

namespace tools3000::capture {

/// 截图主工具栏节日挂件几何锚点策略
enum class SeasonalAnchorCorner : uint8_t {
    TopLeft = 0,      ///< 默认左上角肩部外沿挂载
    TopRight = 1,     ///< 左侧贴屏时镜像至右上角肩部外沿
    BottomLeft = 2,   ///< 上方紧贴选区或屏顶 (<16px) 且下方安全时翻转至左下角
    BottomRight = 3,  ///< 上方与左侧均受限、下方与右侧安全时翻转至右下角
    CompactInset = 4, ///< 四周受限或位于选区内部时自动收敛：取消外探挂件，仅绘制内嵌微边线与角纹
};

/// 截图主工具栏节日点缀几何求解结果（纯数据结构体，供渲染与单元测试共享）
struct SeasonalToolbarPlacement {
    SeasonalAnchorCorner anchor = SeasonalAnchorCorner::TopLeft;
    bool drawTopEdgeTrim = true;    ///< 是否绘制 2~3px 顶边微积雪/微光棱
    bool topEdgeInsetOnly = false;  ///< 为 true 时顶边微边线严格收敛于工具栏顶缘内侧，0 像素向上外溢
    bool drawCornerTexture = true;  ///< 是否绘制角落极淡冰霜/祥云/月华/金箔纹理
    bool drawBadge = true;          ///< 是否绘制挂件徽章（CompactInset 时收敛隐藏）
    bool badgeMirroredX = false;    ///< 右侧锚点时水平镜像挂件倾斜朝向
    bool badgeOnBottom = false;     ///< 翻转到底部背离角时为 true
    float badgeScale = 1.0f;        ///< 挂件缩放系数（1.0 或紧凑态 0.90）
    D2D1_POINT_2F badgeAnchor{};    ///< 挂件中心参考点（逻辑画布坐标）
};

/// 纯数学几何求解函数（非导出独立纯函数，可直接被渲染器与 Core/Capture 单元测试零链接复用）：
/// 基于主工具栏矩形、当前选区矩形与画布尺寸求解无遮挡、无裁切的节日点缀安全几何。
inline SeasonalToolbarPlacement computeSeasonalToolbarPlacement(
    const D2D1_RECT_F& primaryToolbarRect,
    const D2D1_RECT_F& selectionRect,
    const D2D1_SIZE_F& canvasSize,
    float scale) noexcept {
    SeasonalToolbarPlacement out{};
    const float s = (std::max)(scale, 0.5f);
    const auto validRect = [](const D2D1_RECT_F& rc) noexcept {
        return (rc.right - rc.left) > 1.0f && (rc.bottom - rc.top) > 1.0f;
    };
    const auto rangesOverlap = [](float a0, float a1, float b0, float b1) noexcept {
        return a0 < b1 && b0 < a1;
    };

    if (!validRect(primaryToolbarRect) || canvasSize.width <= 1.0f || canvasSize.height <= 1.0f) {
        out.anchor = SeasonalAnchorCorner::CompactInset;
        out.drawTopEdgeTrim = false;
        out.drawCornerTexture = false;
        out.drawBadge = false;
        return out;
    }

    constexpr float kTopClearanceMinDip = 16.0f;
    constexpr float kBottomClearanceMinDip = 16.0f;
    constexpr float kSideClearanceMinDip = 10.0f;

    const float topMin = kTopClearanceMinDip * s;
    const float bottomMin = kBottomClearanceMinDip * s;
    const float sideMin = kSideClearanceMinDip * s;

    const float topScreenRoom = primaryToolbarRect.top;
    const float bottomScreenRoom = canvasSize.height - primaryToolbarRect.bottom;
    const float leftScreenRoom = primaryToolbarRect.left;
    const float rightScreenRoom = canvasSize.width - primaryToolbarRect.right;

    const bool hasSel = validRect(selectionRect);
    const bool horizOverlapSel =
        hasSel && rangesOverlap(primaryToolbarRect.left - 8.0f * s, primaryToolbarRect.right + 8.0f * s,
                                selectionRect.left, selectionRect.right);
    const bool insideSelection =
        hasSel &&
        primaryToolbarRect.left >= selectionRect.left - 2.0f * s &&
        primaryToolbarRect.right <= selectionRect.right + 2.0f * s &&
        primaryToolbarRect.top >= selectionRect.top - 2.0f * s &&
        primaryToolbarRect.bottom <= selectionRect.bottom + 2.0f * s;

    bool topCrowdedBySelection = false;
    bool bottomCrowdedBySelection = false;
    if (hasSel && horizOverlapSel && !insideSelection) {
        if (primaryToolbarRect.top >= selectionRect.bottom - 2.0f * s) {
            const float gapAbove = primaryToolbarRect.top - selectionRect.bottom;
            topCrowdedBySelection = (gapAbove < topMin);
        }
        if (primaryToolbarRect.bottom <= selectionRect.top + 2.0f * s) {
            const float gapBelow = selectionRect.top - primaryToolbarRect.bottom;
            bottomCrowdedBySelection = (gapBelow < bottomMin);
        }
    }

    const bool topSafe = !insideSelection && !topCrowdedBySelection && (topScreenRoom >= topMin);
    const bool bottomSafe = !insideSelection && !bottomCrowdedBySelection && (bottomScreenRoom >= bottomMin);
    const bool preferRight = (leftScreenRoom < sideMin) && (rightScreenRoom >= sideMin);

    if (topSafe) {
        out.anchor = preferRight ? SeasonalAnchorCorner::TopRight : SeasonalAnchorCorner::TopLeft;
        out.drawTopEdgeTrim = true;
        out.topEdgeInsetOnly = false;
        out.drawCornerTexture = true;
        out.drawBadge = true;
        out.badgeMirroredX = preferRight;
        out.badgeOnBottom = false;
        out.badgeScale = 1.0f;
        const float ax = preferRight ? (primaryToolbarRect.right - 6.0f * s)
                                     : (primaryToolbarRect.left + 6.0f * s);
        const float ay = primaryToolbarRect.top - 1.5f * s;
        out.badgeAnchor = D2D1::Point2F(ax, ay);
    } else if (bottomSafe) {
        // 工具栏上方紧贴选区或屏顶 -> 自动翻转至背离选区的底角，顶边雪线严格内敛 0 像素上溢
        out.anchor = preferRight ? SeasonalAnchorCorner::BottomRight : SeasonalAnchorCorner::BottomLeft;
        out.drawTopEdgeTrim = true;
        out.topEdgeInsetOnly = true;
        out.drawCornerTexture = true;
        out.drawBadge = true;
        out.badgeMirroredX = preferRight;
        out.badgeOnBottom = true;
        out.badgeScale = 0.90f;
        const float ax = preferRight ? (primaryToolbarRect.right - 7.0f * s)
                                     : (primaryToolbarRect.left + 7.0f * s);
        const float ay = primaryToolbarRect.bottom + 1.0f * s;
        out.badgeAnchor = D2D1::Point2F(ax, ay);
    } else {
        // 四周紧贴边界或工具栏位于选区内部 -> 自动收敛：取消外探挂件，仅保留内嵌极淡边线与角纹
        out.anchor = SeasonalAnchorCorner::CompactInset;
        out.drawTopEdgeTrim = true;
        out.topEdgeInsetOnly = true;
        out.drawCornerTexture = true;
        out.drawBadge = false;
        out.badgeMirroredX = preferRight;
        out.badgeOnBottom = false;
        out.badgeScale = 0.0f;
        out.badgeAnchor = D2D1::Point2F(primaryToolbarRect.left + 8.0f * s, primaryToolbarRect.top + 8.0f * s);
    }

    return out;
}

class SeasonalToolbarDecorator {
public:
    /// 按当前配置与系统本地日期自动解析主题并在主工具栏绘制纯静态节日点缀
    static void drawPrimaryToolbarAccent(
        ID2D1RenderTarget* rt,
        ID2D1Factory* factory,
        const D2D1_RECT_F& primaryToolbarRect,
        const D2D1_RECT_F& selectionRect,
        const D2D1_SIZE_F& canvasSize,
        bool isDark,
        float scale,
        float cornerRadius);

    /// 使用显式指定的 SeasonalTheme 绘制主工具栏纯静态节日点缀（便于预览与测试复用）
    static void drawPrimaryToolbarAccentForTheme(
        ID2D1RenderTarget* rt,
        ID2D1Factory* factory,
        tools3000::core::SeasonalTheme theme,
        const D2D1_RECT_F& primaryToolbarRect,
        const D2D1_RECT_F& selectionRect,
        const D2D1_SIZE_F& canvasSize,
        bool isDark,
        float scale,
        float cornerRadius);
};

}  // namespace tools3000::capture

#endif  // TOOLS3000_CAPTURE_SEASONALTOOLBARDECORATOR_H

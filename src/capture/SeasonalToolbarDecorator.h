#pragma once
// ─────────────────────────────────────────────────────────────────────────────
// SeasonalToolbarDecorator.h — 截图主工具栏 Direct2D 极简微晶材质节日氛围层
//
// 方案 B（Apple / Linear / Raycast / Antigravity Frost Vignette 极简去卡通路线）：
//   1. 彻底移除所有具象卡通挂件与深色硬描边，视觉权重 <= 4%；
//   2. 纯内嵌式玻璃氛围层（严格裁剪在主工具栏圆角内部，0 像素外溢、0 遮挡待截选区、
//      0 屏幕裁半、0 倒挂违和）；
//   3. 双层微晶工艺：
//      - 层 1：零硬描边柔光顶棱 / 柔雾雪韵（水平两端与竖向双向平滑羽化渐隐）；
//      - 层 2：角落细腻玻璃结霜微纹理 / 香槟星芒 / 现代单线祥云 / 银月细线水印；
//   4. 纯静态高精矢量绘制：0 持续 GPU 刷新、0 命中测试干扰、深浅双主题高质感自适应。
// ─────────────────────────────────────────────────────────────────────────────

#ifndef TOOLS3000_CAPTURE_SEASONALTOOLBARDECORATOR_H
#define TOOLS3000_CAPTURE_SEASONALTOOLBARDECORATOR_H

#include "core/utils/SeasonalDecorations.h"

#include <d2d1.h>
#include <algorithm>
#include <cstdint>

namespace tools3000::capture {

/// 截图主工具栏内嵌微晶氛围层布局模式（彻底废除外部倒挂与外探挂件）
enum class SeasonalAmbientMode : uint8_t {
    Disabled = 0,    ///< 面板或画布尺寸无效时不绘制
    FullInset = 1,   ///< 标准内嵌微晶氛围层（柔光顶棱 + 右端主微纹 + 左肩极淡呼应，0 外溢）
    SubtleInset = 2, ///< 工具栏位于选区内部或极窄时进一步克制权重，依旧 100% 内嵌无外溢
};

/// 截图主工具栏节日氛围层几何求解结果（纯数据结构体，供渲染与单元测试共享）
struct SeasonalToolbarPlacement {
    SeasonalAmbientMode mode = SeasonalAmbientMode::Disabled;
    bool insetOnly = true;                 ///< 恒为 true：所有氛围层严格裁剪在圆角面板内，0 像素外溢
    bool drawTopLuminousEdge = false;      ///< 是否绘制零硬描边柔光顶棱
    bool drawPrimaryCorner = false;        ///< 是否绘制主端（默认右上角）边缘霜花/微纹理
    bool drawSecondaryShoulder = false;    ///< 是否绘制远端（左肩）极淡呼应微光雾
    bool mirroredRtl = false;              ///< 是否镜像主端至左角（默认 false -> 右上角）
    float ambientOpacity = 0.0f;           ///< 整体氛围克制系数（FullInset: 1.0, SubtleInset: 0.82）
    D2D1_RECT_F clipBounds{};              ///< 严格裁剪边界（恒等于 primaryToolbarRect）
    D2D1_POINT_2F primaryCornerOrigin{};   ///< 主端角饰内嵌原点（逻辑画布坐标）
    D2D1_POINT_2F secondaryCornerOrigin{}; ///< 远端肩角微雾内嵌原点（逻辑画布坐标）
};

/// 纯数学几何求解函数（非导出独立纯函数，可直接被渲染器与单元测试零链接复用）：
/// 无论主工具栏处于选区上方、下方、贴屏顶、贴屏底或选区内部，始终输出严格内嵌、
/// 零外溢、零倒挂的安全微晶氛围层几何。
inline SeasonalToolbarPlacement computeSeasonalToolbarPlacement(
    const D2D1_RECT_F& primaryToolbarRect,
    const D2D1_RECT_F& selectionRect,
    const D2D1_SIZE_F& canvasSize,
    float scale) noexcept {
    SeasonalToolbarPlacement out{};
    out.insetOnly = true;

    const float s = (std::max)(scale, 0.5f);
    const auto validRect = [](const D2D1_RECT_F& rc) noexcept {
        return (rc.right - rc.left) > 1.0f && (rc.bottom - rc.top) > 1.0f;
    };

    if (!validRect(primaryToolbarRect) || canvasSize.width <= 1.0f || canvasSize.height <= 1.0f) {
        out.mode = SeasonalAmbientMode::Disabled;
        out.ambientOpacity = 0.0f;
        return out;
    }

    const float barW = primaryToolbarRect.right - primaryToolbarRect.left;
    const float barH = primaryToolbarRect.bottom - primaryToolbarRect.top;
    if (barW < 28.0f * s || barH < 14.0f * s) {
        out.mode = SeasonalAmbientMode::Disabled;
        out.ambientOpacity = 0.0f;
        return out;
    }

    const bool hasSel = validRect(selectionRect);
    const bool insideSelection =
        hasSel &&
        primaryToolbarRect.left >= selectionRect.left - 2.0f * s &&
        primaryToolbarRect.right <= selectionRect.right + 2.0f * s &&
        primaryToolbarRect.top >= selectionRect.top - 2.0f * s &&
        primaryToolbarRect.bottom <= selectionRect.bottom + 2.0f * s;
    const bool compactWidth = (barW < 136.0f * s);

    out.mode = (insideSelection || compactWidth)
        ? SeasonalAmbientMode::SubtleInset
        : SeasonalAmbientMode::FullInset;
    out.insetOnly = true;
    out.mirroredRtl = false;
    out.clipBounds = primaryToolbarRect;
    out.drawTopLuminousEdge = (barW >= 36.0f * s && barH >= 16.0f * s);
    out.drawPrimaryCorner = (barW >= 64.0f * s && barH >= 20.0f * s);
    out.drawSecondaryShoulder = (barW >= 156.0f * s && barH >= 22.0f * s && !insideSelection);
    out.ambientOpacity = (out.mode == SeasonalAmbientMode::SubtleInset) ? 0.82f : 1.0f;
    out.primaryCornerOrigin = D2D1::Point2F(primaryToolbarRect.right, primaryToolbarRect.top);
    out.secondaryCornerOrigin = D2D1::Point2F(primaryToolbarRect.left, primaryToolbarRect.top);
    return out;
}

class SeasonalToolbarDecorator {
public:
    /// 按当前配置与系统本地日期自动解析主题并在主工具栏绘制纯静态内嵌节日氛围层
    static void drawPrimaryToolbarAccent(
        ID2D1RenderTarget* rt,
        ID2D1Factory* factory,
        const D2D1_RECT_F& primaryToolbarRect,
        const D2D1_RECT_F& selectionRect,
        const D2D1_SIZE_F& canvasSize,
        bool isDark,
        float scale,
        float cornerRadius);

    /// 使用显式指定的 SeasonalTheme 绘制主工具栏纯静态内嵌节日氛围层（便于预览与测试复用）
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

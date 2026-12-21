#pragma once
// ─────────────────────────────────────────────────────────────────────────────
// NumberBadgeMetrics.h — 截图序号徽章单一事实源度量与纯色圆点规则 (SSOT)
//
// 职责：
//   1. 统一 MarkupEngine 落盘、D2D 实时预览、命中盒与缩放手柄的尺寸缩放公式；
//   2. 支持 0.20x ~ 3.00x 精细档位（最小直径约 6px 的小圆点），100% 向后兼容旧整数 thickness；
//   3. 统一 hideLabel=true 时的「纯色无描边无阴影」样式决策与空心环自适应线宽。
//
// 版权声明: Copyright (c) 2026 Yy1 (yuan278501381) & Tools3000 contributors. GPL-3.0 License.
// ─────────────────────────────────────────────────────────────────────────────

#ifndef TOOLS3000_CAPTURE_NUMBERBADGEMETRICS_H
#define TOOLS3000_CAPTURE_NUMBERBADGEMETRICS_H

#include <algorithm>
#include <array>
#include <cmath>
#include <cstdio>
#include <string>

namespace tools3000::capture {

constexpr float kNumberBadgeBaseRadiusPx = 15.0f;
constexpr float kNumberBadgeMinScale = 0.20f;
constexpr float kNumberBadgeMaxScale = 3.00f;

constexpr std::array<float, 11> kNumberBadgeSizePresets = {
    0.20f, 0.35f, 0.50f, 0.70f, 0.84f, 1.00f, 1.25f, 1.50f, 2.00f, 2.50f, 3.00f
};

/// 计算有效序号缩放系数：若显式指定 numberSizeScale (>0) 则优先使用，否则向后兼容旧整数 thickness 映射
inline float resolveNumberSizeScale(float thickness, float explicitScale) noexcept {
    if (explicitScale > 0.0f) {
        return std::clamp(explicitScale, kNumberBadgeMinScale, kNumberBadgeMaxScale);
    }
    const float thick = thickness > 0.0f ? thickness : 2.0f;
    return std::clamp(0.76f + thick * 0.08f, 0.80f, kNumberBadgeMaxScale);
}

/// 在离散精细档位上步进一档（支持连续拖拽后的任意缩放值定位最近相邻档位）
inline float stepNumberSizeScale(float currentScale, int delta) noexcept {
    const float clamped = std::clamp(currentScale, kNumberBadgeMinScale, kNumberBadgeMaxScale);
    if (delta == 0) return clamped;
    int nearestIdx = 0;
    float bestDist = std::abs(clamped - kNumberBadgeSizePresets[0]);
    for (int i = 1; i < static_cast<int>(kNumberBadgeSizePresets.size()); ++i) {
        const float d = std::abs(clamped - kNumberBadgeSizePresets[i]);
        if (d < bestDist) {
            bestDist = d;
            nearestIdx = i;
        }
    }
    const int step = delta > 0 ? 1 : -1;
    const int nextIdx = std::clamp(nearestIdx + step, 0, static_cast<int>(kNumberBadgeSizePresets.size()) - 1);
    return kNumberBadgeSizePresets[nextIdx];
}

/// 隐藏序号文字（仅显示徽章圆点/方点）时默认关闭阴影、白边/深边
inline bool shouldDrawNumberBadgeChrome(bool hideLabel) noexcept {
    return !hideLabel;
}

/// 序号徽章实心/透明空心与隐藏文字样式策略单一事实源 (SSOT，供 D2D 实时预览与 GDI+ 烘焙导出共用)
struct NumberBadgeRenderStyle {
    bool fillInterior = true;        // 实心模式填充主色；空心模式恒为 false（100% 透明中空）
    bool fillHollowBackdrop = false; // 空心模式严禁填充任何内部白底/深底（恒为 false，直接透出底图）
    bool drawSolidShadow = true;     // 仅实心且显示编号时绘制柔和投影；纯圆点与空心均关闭
    bool drawSolidInnerRing = true;  // 仅实心且显示编号时绘制精致内高光环；纯圆点与空心均关闭
    bool drawHollowOutline = false;  // 空心模式绘制纯矢量彩色外环
};

/// 解析序号徽章渲染策略：保证空心模式 100% 透明中空，同时完整保留 hideLabel 纯圆点/纯圆环基线
[[nodiscard]] inline constexpr NumberBadgeRenderStyle resolveNumberBadgeRenderStyle(
    bool fillBadge, bool hideLabel) noexcept {
    const bool drawChrome = !hideLabel;
    NumberBadgeRenderStyle style{};
    style.fillInterior = fillBadge;
    style.fillHollowBackdrop = false;
    style.drawSolidShadow = fillBadge && drawChrome;
    style.drawSolidInnerRing = fillBadge && drawChrome;
    style.drawHollowOutline = !fillBadge;
    return style;
}

/// 选区内序号工具「下一序号幽灵光标预览」默认半透明度
inline constexpr float kNumberGhostCursorOpacity = 0.72f;

/// 序号工具幽灵光标预览可见性判定上下文（纯值结构，零 Win32/D2D 依赖，供渲染与防回退单测共用）
struct NumberGhostCursorContext {
    bool isNumberToolActive = false;
    bool isSelectionReady = false;
    bool isBusyInteracting = false;
    bool hasOpenPopupOrMenu = false;
    bool isCursorInSelection = false;
    bool isCursorOverUiChrome = false;
    bool isCursorOverSelectionHandle = false;
    bool isCursorOverMarkupElement = false;
};

/// 判断当前光标位置是否应显示「下一序号幽灵预览」
[[nodiscard]] inline constexpr bool shouldShowNumberGhostCursor(
    const NumberGhostCursorContext& ctx) noexcept {
    return ctx.isNumberToolActive &&
           ctx.isSelectionReady &&
           !ctx.isBusyInteracting &&
           !ctx.hasOpenPopupOrMenu &&
           ctx.isCursorInSelection &&
           !ctx.isCursorOverUiChrome &&
           !ctx.isCursorOverSelectionHandle &&
           !ctx.isCursorOverMarkupElement;
}

/// 纯几何判定：光标是否命中选区 8 向缩放控点（与 CaptureInput::hitTestSelectionBox 1:1 对齐）
[[nodiscard]] inline bool isPointOnSelectionEightHandles(
    float px, float py, float left, float top, float right, float bottom, float halfExtent) noexcept {
    const float cx = (left + right) * 0.5f;
    const float cy = (top + bottom) * 0.5f;
    const float xs[8] = {left, cx, right, right, right, cx, left, left};
    const float ys[8] = {top, top, top, cy, bottom, bottom, bottom, cy};
    for (int i = 0; i < 8; ++i) {
        if (std::abs(px - xs[i]) <= halfExtent && std::abs(py - ys[i]) <= halfExtent) {
            return true;
        }
    }
    return false;
}

/// 空心描边自适应线宽：避免 0.20x 小圆点下固定 2.2px 粗环堵死成实心
inline float resolveNumberHollowStrokeWidth(float scale, bool hideLabel) noexcept {
    const float safeScale = scale > 0.0f ? scale : 1.0f;
    if (!hideLabel) {
        return 2.2f * safeScale;
    }
    return (std::max)(1.0f, 2.2f * safeScale);
}

/// 格式化滚轮/快捷键调节时的 Toast 文案（例如 "0.20x (6px)"）
inline std::wstring formatNumberSizeLabel(float scale) {
    const float clamped = std::clamp(scale, kNumberBadgeMinScale, kNumberBadgeMaxScale);
    const int diameterPx = (std::max)(1, static_cast<int>(std::lround(kNumberBadgeBaseRadiusPx * 2.0f * clamped)));
    wchar_t buf[48]{};
    std::swprintf(buf, sizeof(buf) / sizeof(buf[0]), L"%.2fx (%dpx)", clamped, diameterPx);
    return buf;
}

} // namespace tools3000::capture

#endif // TOOLS3000_CAPTURE_NUMBERBADGEMETRICS_H

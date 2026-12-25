#pragma once
// ─────────────────────────────────────────────────────────────────────────────
// PinSnapPolicy.h — 贴图拖拽屏幕边缘与邻近贴图磁性吸附纯策略 (SSOT)
//
// 职责 (#517):
//   1. 收紧默认磁吸半径至利落克制的 6 DIP 且高分屏物理上限钳制至 10px
//      （100% DPI = 6px, 150% DPI = 9px, 200%+ DPI = 10px），根治 18~24px 过宽误吸附；
//   2. 拖拽中按住 Alt (VK_MENU) 临时禁用磁吸，实现 Figma / Snipaste 级 1px 像素精调；
//   3. 支持 /capture/pinEdgeSnapPx 配置项（默认 6，设 0 永久关闭磁吸）；
//   4. 屏幕四边与多张贴图竞争吸附时采用最近距离优先 (Nearest-Edge Wins)，避免遍历顺序抖动；
//   5. 100% 零 HWND/GDI 运行时依赖，支持离线确定性单元测试。
//
// 版权声明: Copyright (c) 2026 Yy1 (yuan278501381). All rights reserved.
// ─────────────────────────────────────────────────────────────────────────────

#ifndef TOOLS3000_CAPTURE_PINSNAPPOLICY_H
#define TOOLS3000_CAPTURE_PINSNAPPOLICY_H

#include <windows.h>

#include <algorithm>
#include <cmath>
#include <cstdlib>
#include <vector>

namespace tools3000::capture {

/// 贴图边缘磁性吸附策略常量单一事实源 (SSOT)
namespace PinSnapConstants {
inline constexpr const char* kEdgeSnapConfigKey = "/capture/pinEdgeSnapPx";
inline constexpr int kDefaultEdgeSnapDip = 6;
inline constexpr int kMinDefaultEdgeSnapPx = 5;
inline constexpr int kMaxDefaultEdgeSnapPx = 10;
inline constexpr int kMaxConfigurableSnapDip = 24;
inline constexpr int kMaxPhysicalSnapPx = 32;
inline constexpr float kMinDpiScale = 1.0f;
inline constexpr float kMaxDpiScale = 5.0f;
} // namespace PinSnapConstants

/// 计算当前有效物理磁吸像素阈值：
/// - altHeld == true 或 configuredDip <= 0 时返回 0（完全禁用磁吸）；
/// - 默认档 (6 DIP)：按 DPI 缩放后夹紧至 [5, 10] 物理像素（100%=6, 150%=9, 200%=10）；
/// - 自定义正值档：按安全范围缩放，确保小值不强行抬升、大值不失控。
[[nodiscard]] inline int computeMagneticSnapDistancePx(
    int configuredDip,
    float dpiScale,
    bool altHeld) noexcept {
    if (altHeld || configuredDip <= 0) {
        return 0;
    }
    const int clampedDip = std::clamp(configuredDip, 1, PinSnapConstants::kMaxConfigurableSnapDip);
    const float safeScale = std::clamp(
        dpiScale > 0.0f ? dpiScale : 1.0f,
        PinSnapConstants::kMinDpiScale,
        PinSnapConstants::kMaxDpiScale);
    const int scaledPx = static_cast<int>(
        std::lround(static_cast<double>(clampedDip) * static_cast<double>(safeScale)));

    if (clampedDip == PinSnapConstants::kDefaultEdgeSnapDip) {
        return std::clamp(
            scaledPx,
            PinSnapConstants::kMinDefaultEdgeSnapPx,
            PinSnapConstants::kMaxDefaultEdgeSnapPx);
    }

    const int customCap = (std::min)(
        PinSnapConstants::kMaxPhysicalSnapPx,
        (std::max)(PinSnapConstants::kMaxDefaultEdgeSnapPx, clampedDip * 2));
    return std::clamp(scaledPx, 1, customCap);
}

/// 纯几何贴图磁性吸附求解（最近边优先）：
/// - 同时考虑工作区四边 (workArea) 与相邻可见贴图四边 (otherPins)；
/// - X / Y 两轴独立选择在 snapDistPx 阈值内绝对距离最小的目标位置，距离相同时优先工作区边界。
[[nodiscard]] inline POINT applyMagneticSnap(
    POINT targetPos,
    int curW,
    int curH,
    const RECT& workArea,
    const std::vector<RECT>& otherPins,
    int snapDistPx) noexcept {
    if (snapDistPx <= 0 || curW <= 0 || curH <= 0) {
        return targetPos;
    }

    LONG bestX = targetPos.x;
    LONG bestDistX = static_cast<LONG>(snapDistPx) + 1;
    LONG bestY = targetPos.y;
    LONG bestDistY = static_cast<LONG>(snapDistPx) + 1;

    auto considerX = [&](LONG candidateX) noexcept {
        const LONG dist = std::abs(targetPos.x - candidateX);
        if (dist <= static_cast<LONG>(snapDistPx) && dist < bestDistX) {
            bestDistX = dist;
            bestX = candidateX;
        }
    };
    auto considerY = [&](LONG candidateY) noexcept {
        const LONG dist = std::abs(targetPos.y - candidateY);
        if (dist <= static_cast<LONG>(snapDistPx) && dist < bestDistY) {
            bestDistY = dist;
            bestY = candidateY;
        }
    };

    // 1. 当前显示器工作区四边（优先级高于同距相邻贴图）
    if (workArea.right > workArea.left && workArea.bottom > workArea.top) {
        considerX(workArea.left);
        considerX(workArea.right - curW);
        considerY(workArea.top);
        considerY(workArea.bottom - curH);
    }

    // 2. 相邻可见贴图四边：左对齐 / 右对齐 / 左贴右 / 右贴左 & 顶对齐 / 底对齐 / 顶贴底 / 底贴顶
    for (const auto& otherRc : otherPins) {
        if (otherRc.right <= otherRc.left || otherRc.bottom <= otherRc.top) {
            continue;
        }
        considerX(otherRc.left);
        considerX(otherRc.right - curW);
        considerX(otherRc.right);
        considerX(otherRc.left - curW);

        considerY(otherRc.top);
        considerY(otherRc.bottom - curH);
        considerY(otherRc.bottom);
        considerY(otherRc.top - curH);
    }

    return POINT{bestX, bestY};
}

} // namespace tools3000::capture

#endif // TOOLS3000_CAPTURE_PINSNAPPOLICY_H

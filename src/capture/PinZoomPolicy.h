#pragma once
// ─────────────────────────────────────────────────────────────────────────────
// PinZoomPolicy.h — 桌面贴图缩放、100% 磁吸、精细透明度与 HUD 格式化纯策略 (SSOT)
//
// 职责 (#393):
//   1. 普通滚轮采用规整 10% 几何步进 (1.10^notches)，Alt + 滚轮与 Alt + '+/-'
//      启用 ±1% 线性精细缩放（对齐整数百分比，极小图自动保底每满格至少变化 ±1px）；
//   2. 双向跨越 100% (1.0) 时提供磁吸回正，避免反复滚轮难回原始像素尺寸；
//   3. Ctrl/Shift + 滚轮 5% 调节透明度，叠加 Alt 自动切入 1% 精细透明度；
//   4. 统一格式化贴图缩放/透明度微晶 HUD 胶囊文案，并根据当前贴图显示宽度自适应降级，
//      确保大贴图展示「百分比 · 像素尺寸」、窄贴图零溢出不裁切。
//
// 版权声明: Copyright (c) 2026 Yy1 (yuan278501381). All rights reserved.
// ─────────────────────────────────────────────────────────────────────────────

#ifndef TOOLS3000_CAPTURE_PINZOOMPOLICY_H
#define TOOLS3000_CAPTURE_PINZOOMPOLICY_H

#include <algorithm>
#include <cmath>
#include <cstdint>
#include <format>
#include <string>
#include <string_view>

namespace tools3000::capture {

namespace PinZoomPolicy {

inline constexpr double kMinScale = 0.10;
inline constexpr double kMaxScale = 5.0;
inline constexpr double kNormalWheelStepBase = 1.10;
inline constexpr double kFineZoomStepPercent = 0.01;
inline constexpr double kSnapTo100Threshold = 0.004;
inline constexpr int kStandardWheelDelta = 120;

inline constexpr float kMinOpacity = 0.10f;
inline constexpr float kMaxOpacity = 1.0f;
inline constexpr float kNormalOpacityStep = 0.05f;
inline constexpr float kFineOpacityStep = 0.01f;

inline constexpr float kHudFullDetailMinWidthDip = 188.0f;
inline constexpr float kHudPrefixMinWidthDip = 96.0f;

struct PinZoomStepResult {
    double targetScale = 1.0;
    bool snappedTo100 = false;
    bool fineMode = false;
};

/// 计算贴图滚轮（含高精度触控板/亚刻度滚轮）缩放目标倍率。
/// - 普通模式：规整 10% 几何步进 (1.10^notches)；
/// - 精细模式 (Alt)：线性 ±1% 对齐整数百分比，极小图自动保底满格至少 ±1px；
/// - 双向跨越 1.0 时磁吸停在精确 100%，已在 100% 附近时顺畅越过绝不卡滞。
[[nodiscard]] inline PinZoomStepResult computePinWheelZoomTarget(
    double currentScale,
    int wheelDelta,
    bool fineAltMode,
    int origWidth,
    int origHeight) noexcept {
    const double clampedCurrent = std::clamp(currentScale, kMinScale, kMaxScale);
    PinZoomStepResult result{};
    result.targetScale = clampedCurrent;
    result.fineMode = fineAltMode;
    if (wheelDelta == 0) {
        return result;
    }

    const double notches = static_cast<double>(wheelDelta) / static_cast<double>(kStandardWheelDelta);
    double rawTarget = clampedCurrent;

    if (fineAltMode) {
        const int origMaxDim = (std::max)(origWidth, origHeight);
        const double minPixelStep = (origMaxDim > 0) ? (1.0 / static_cast<double>(origMaxDim)) : 0.0;
        const bool usingOnePercentStep = (minPixelStep <= kFineZoomStepPercent + 1e-9);
        const double roundedNotches = std::round(notches);
        const bool isIntegerNotches =
            std::abs(notches) >= 1.0 - 1e-6 && std::abs(notches - roundedNotches) <= 1e-6;

        if (usingOnePercentStep && isIntegerNotches) {
            const int stepCount = static_cast<int>(std::llround(roundedNotches));
            int nextPct = 100;
            if (stepCount > 0) {
                nextPct = static_cast<int>(std::floor(clampedCurrent * 100.0 + 1e-6)) + stepCount;
            } else {
                nextPct = static_cast<int>(std::ceil(clampedCurrent * 100.0 - 1e-6)) + stepCount;
            }
            rawTarget = static_cast<double>(nextPct) / 100.0;
        } else {
            const double effectiveStep = (std::max)(kFineZoomStepPercent, minPixelStep);
            rawTarget = clampedCurrent + effectiveStep * notches;
        }
    } else {
        rawTarget = clampedCurrent * std::pow(kNormalWheelStepBase, notches);
    }

    // 100% 原始尺寸磁吸回正：仅在跨越 1.0 时吸附一次，已在 100% 处继续滚动时直接放行
    const bool crossedUpTo100 =
        (clampedCurrent < 1.0 - kSnapTo100Threshold) && (rawTarget >= 1.0 - 1e-6);
    const bool crossedDownTo100 =
        (clampedCurrent > 1.0 + kSnapTo100Threshold) && (rawTarget <= 1.0 + 1e-6);
    if (crossedUpTo100 || crossedDownTo100) {
        rawTarget = 1.0;
        result.snappedTo100 = true;
    }

    result.targetScale = std::clamp(rawTarget, kMinScale, kMaxScale);
    return result;
}

/// 计算键盘 '+' / '-' 及 Alt + '+' / '-' 缩放目标倍率（与滚轮共享同一策略 SSOT）。
[[nodiscard]] inline PinZoomStepResult computePinKeyZoomTarget(
    double currentScale,
    bool zoomIn,
    bool fineAltMode,
    int origWidth,
    int origHeight) noexcept {
    return computePinWheelZoomTarget(
        currentScale,
        zoomIn ? kStandardWheelDelta : -kStandardWheelDelta,
        fineAltMode,
        origWidth,
        origHeight);
}

/// 计算 Ctrl/Shift + 滚轮（及叠加 Alt 的 1% 精细模式）目标透明度。
[[nodiscard]] inline float computePinWheelOpacityTarget(
    float currentOpacity,
    int wheelDelta,
    bool fineAltMode) noexcept {
    const float clampedCurrent = std::clamp(currentOpacity, kMinOpacity, kMaxOpacity);
    if (wheelDelta == 0) {
        return clampedCurrent;
    }
    const double notches = static_cast<double>(wheelDelta) / static_cast<double>(kStandardWheelDelta);
    const double step = static_cast<double>(fineAltMode ? kFineOpacityStep : kNormalOpacityStep);
    const double roundedNotches = std::round(notches);
    const bool isIntegerNotches =
        std::abs(notches) >= 1.0 - 1e-6 && std::abs(notches - roundedNotches) <= 1e-6;

    double raw = static_cast<double>(clampedCurrent) + step * notches;
    if (isIntegerNotches) {
        const int pctStep = fineAltMode ? 1 : 5;
        const int stepCount = static_cast<int>(std::llround(roundedNotches));
        const int curPct = static_cast<int>(std::llround(static_cast<double>(clampedCurrent) * 100.0));
        const int nextPct = curPct + stepCount * pctStep;
        raw = static_cast<double>(nextPct) / 100.0;
    }
    return std::clamp(static_cast<float>(raw), kMinOpacity, kMaxOpacity);
}

/// 格式化贴图缩放 HUD 胶囊文本，依据当前贴图宽度自适应防溢出。
[[nodiscard]] inline std::wstring formatPinZoomHudText(
    double scale,
    int origWidth,
    int origHeight,
    bool fineMode,
    float displayWidthPx,
    float dpiScale,
    std::wstring_view finePrefix) {
    const double safeScale = std::clamp(scale, kMinScale, kMaxScale);
    const float safeDpi = (std::max)(0.5f, dpiScale);
    const int pct = static_cast<int>(std::llround(safeScale * 100.0));
    const bool hasValidDims = (origWidth > 0 && origHeight > 0);
    const bool canShowFullDetail =
        hasValidDims && (displayWidthPx <= 0.0f || displayWidthPx >= kHudFullDetailMinWidthDip * safeDpi);
    const bool canShowPrefix =
        fineMode && !finePrefix.empty() &&
        (displayWidthPx <= 0.0f || displayWidthPx >= kHudPrefixMinWidthDip * safeDpi);

    if (canShowFullDetail) {
        const int curW = (std::max)(1, static_cast<int>(std::llround(static_cast<double>(origWidth) * safeScale)));
        const int curH = (std::max)(1, static_cast<int>(std::llround(static_cast<double>(origHeight) * safeScale)));
        if (canShowPrefix) {
            return std::format(L"{} {}% \u00B7 {}\u00D7{}", finePrefix, pct, curW, curH);
        }
        return std::format(L"{}% \u00B7 {}\u00D7{}", pct, curW, curH);
    }

    if (canShowPrefix) {
        return std::format(L"{} {}%", finePrefix, pct);
    }
    return std::format(L"{}%", pct);
}

/// 格式化贴图透明度 HUD 胶囊文本。
[[nodiscard]] inline std::wstring formatPinOpacityHudText(
    float opacity,
    bool fineMode,
    float displayWidthPx,
    float dpiScale,
    std::wstring_view finePrefix) {
    const float safeOpacity = std::clamp(opacity, kMinOpacity, kMaxOpacity);
    const float safeDpi = (std::max)(0.5f, dpiScale);
    const int pct = static_cast<int>(std::llround(static_cast<double>(safeOpacity) * 100.0));
    const bool canShowPrefix =
        fineMode && !finePrefix.empty() &&
        (displayWidthPx <= 0.0f || displayWidthPx >= kHudPrefixMinWidthDip * safeDpi);
    if (canShowPrefix) {
        return std::format(L"{} {}%", finePrefix, pct);
    }
    return std::format(L"{}%", pct);
}

} // namespace PinZoomPolicy

} // namespace tools3000::capture

#endif // TOOLS3000_CAPTURE_PINZOOMPOLICY_H

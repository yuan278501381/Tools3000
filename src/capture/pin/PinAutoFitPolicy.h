#pragma once
// ─────────────────────────────────────────────────────────────────────────────
// PinAutoFitPolicy.h — 超大贴图自动适配屏幕与单张边框覆写纯策略 (SSOT)
//
// 职责 (#493 / #492-1):
//   1. 来源分流：本机区域截图原地贴图 (RegionCaptureInPlace) 严守 1:1 像素对齐，
//      剪贴板/文件/历史/拼图/长图/动图等外部或巨型贴图按 85% 工作区自动等比适配；
//   2. 超长图/超宽图防压扁保护：避免极端长图或超宽全景图被压成不可读细条；
//   3. 右键「适配屏幕」纯几何计算：等比缩放至 85% 工作区上限且永不放大超出 1:1；
//   4. 单张贴图在全局 None 风格下强制开启边框的有效边框风格解析 (SSOT)。
//   5. 100% 零 HWND/GDI 运行时依赖，支持离线确定性单元测试。
//
// 版权声明: Copyright (c) 2026 Yy1 (yuan278501381). All rights reserved.
// ─────────────────────────────────────────────────────────────────────────────

#ifndef TOOLS3000_CAPTURE_PINAUTOFITPOLICY_H
#define TOOLS3000_CAPTURE_PINAUTOFITPOLICY_H

#include "capture/pin/PinBorderChromeWindow.h"

#include <algorithm>
#include <cmath>
#include <cstdint>

namespace tools3000::capture {

/// 贴图生成来源（决定是否参与超大原图自动适配屏幕）
enum class PinSpawnOrigin : uint8_t {
    RegionCaptureInPlace = 0,
    ClipboardImage,
    ImageFile,
    CaptureHistory,
    LongCapture,
    Collage,
    TextCard,
    SessionRestore,
    GifAnimation,
};

/// 贴图自动适配屏幕计算结果
struct PinAutoFitResult {
    float scale = 1.0f;
    bool fitted = false;
    int targetWidth = 0;
    int targetHeight = 0;
};

/// 贴图自动适配屏幕策略常量 (SSOT)
namespace PinAutoFitConstants {
inline constexpr float kMaxWorkAreaFraction = 0.85f;
inline constexpr float kMinScale = 0.1f;
inline constexpr float kMaxScale = 1.0f;
inline constexpr float kMinReadableDip = 360.0f;
inline constexpr int kMinViewportPx = 240;
inline constexpr float kFittedScaleThreshold = 0.995f;
inline constexpr float kMinDpiScale = 1.0f;
inline constexpr float kMaxDpiScale = 3.5f;
inline constexpr int kCascadeAvoidGapDip = 16;
inline constexpr int kCascadeStepDip = 28;
inline constexpr int kCascadeCycleLength = 6;
inline constexpr uint64_t kCascadeResetIdleMs = 4000u;
} // namespace PinAutoFitConstants

/// 计算新建贴图的初始缩放比例与目标显示尺寸。
/// - RegionCaptureInPlace 与禁用 autoFitEnabled 时恒定返回 1:1；
/// - 超过 85% 工作区时等比缩放到视口内，并对极端超长/超宽图施加可读宽度/高度保护；
/// - 永远不放大超过原图 1:1，缩放下限安全钳制至 kMinScale (0.1f)。
[[nodiscard]] inline PinAutoFitResult computePinInitialScale(
    int imgW,
    int imgH,
    int workW,
    int workH,
    float dpiScale,
    PinSpawnOrigin origin,
    bool autoFitEnabled) noexcept {
    if (!autoFitEnabled ||
        origin == PinSpawnOrigin::RegionCaptureInPlace ||
        imgW <= 0 || imgH <= 0 || workW <= 0 || workH <= 0) {
        return PinAutoFitResult{1.0f, false, imgW, imgH};
    }

    const int maxW = (std::max)(
        PinAutoFitConstants::kMinViewportPx,
        static_cast<int>(std::lround(static_cast<double>(workW) * PinAutoFitConstants::kMaxWorkAreaFraction)));
    const int maxH = (std::max)(
        PinAutoFitConstants::kMinViewportPx,
        static_cast<int>(std::lround(static_cast<double>(workH) * PinAutoFitConstants::kMaxWorkAreaFraction)));

    if (imgW <= maxW && imgH <= maxH) {
        return PinAutoFitResult{1.0f, false, imgW, imgH};
    }

    const float scaleX = static_cast<float>(maxW) / static_cast<float>(imgW);
    const float scaleY = static_cast<float>(maxH) / static_cast<float>(imgH);
    float scale = (std::min)(scaleX, scaleY);

    // 极端超长图 / 超宽图防压扁保护：确保较短一维不低于 kMinReadableDip * safeDpi（且不超过原尺寸及另一维视口上限）
    const float safeDpi = std::clamp(
        dpiScale, PinAutoFitConstants::kMinDpiScale, PinAutoFitConstants::kMaxDpiScale);
    const int minReadablePx = static_cast<int>(
        std::lround(static_cast<double>(PinAutoFitConstants::kMinReadableDip) * safeDpi));

    if (imgH > maxH && scaleY < scaleX &&
        static_cast<float>(imgW) * scale < static_cast<float>(minReadablePx) &&
        imgW > minReadablePx) {
        scale = (std::min)(
            PinAutoFitConstants::kMaxScale,
            (std::min)(scaleX, static_cast<float>(minReadablePx) / static_cast<float>(imgW)));
    } else if (imgW > maxW && scaleX < scaleY &&
               static_cast<float>(imgH) * scale < static_cast<float>(minReadablePx) &&
               imgH > minReadablePx) {
        scale = (std::min)(
            PinAutoFitConstants::kMaxScale,
            (std::min)(scaleY, static_cast<float>(minReadablePx) / static_cast<float>(imgH)));
    }

    scale = std::clamp(scale, PinAutoFitConstants::kMinScale, PinAutoFitConstants::kMaxScale);
    const bool fitted = (scale < PinAutoFitConstants::kFittedScaleThreshold);
    const int targetW = (std::max)(1, static_cast<int>(std::lround(static_cast<double>(imgW) * scale)));
    const int targetH = (std::max)(1, static_cast<int>(std::lround(static_cast<double>(imgH) * scale)));
    return PinAutoFitResult{scale, fitted, targetW, targetH};
}

/// 计算右键「适配屏幕」一键目标倍率：按 85% 工作区等比缩放到 [0.1f, 1.0f]，绝不放大超出原图 1:1。
[[nodiscard]] inline float computeFitToWorkAreaScale(
    int imgW,
    int imgH,
    int workW,
    int workH) noexcept {
    if (imgW <= 0 || imgH <= 0 || workW <= 0 || workH <= 0) {
        return 1.0f;
    }
    const int maxW = (std::max)(
        PinAutoFitConstants::kMinViewportPx,
        static_cast<int>(std::lround(static_cast<double>(workW) * PinAutoFitConstants::kMaxWorkAreaFraction)));
    const int maxH = (std::max)(
        PinAutoFitConstants::kMinViewportPx,
        static_cast<int>(std::lround(static_cast<double>(workH) * PinAutoFitConstants::kMaxWorkAreaFraction)));
    const float scaleX = static_cast<float>(maxW) / static_cast<float>(imgW);
    const float scaleY = static_cast<float>(maxH) / static_cast<float>(imgH);
    return std::clamp(
        (std::min)(scaleX, scaleY),
        PinAutoFitConstants::kMinScale,
        PinAutoFitConstants::kMaxScale);
}

/// 解析单张贴图的实际生效边框风格 (#492-1)：
/// 当全局边框风格为 None，但用户显式右键强开单张边框且 showBorder 为真时，
/// 局部提升为 SoftGlow 渲染，其余情况严格遵循全局边框风格。
[[nodiscard]] constexpr PinBorderStyle resolveEffectivePinBorderStyle(
    PinBorderStyle globalStyle,
    bool showBorder,
    bool forceBorderOverride) noexcept {
    if (globalStyle == PinBorderStyle::None && forceBorderOverride && showBorder) {
        return PinBorderStyle::SoftGlow;
    }
    return globalStyle;
}

/// 计算连续贴图的智能避让与对角级联弹出原点 (#472)：
/// - 当 avoidRect 非空（如保持打开的历史剪贴板面板）时，优先选择工作区中水平净空更大的一侧
///   （avoidRect 右侧 +16 DIP 或左侧 -16 DIP）落位，避免新建贴图遮挡剪贴板面板；
/// - 若贴图过宽在左右两侧均无法容纳，则优雅回退至工作区居中；
/// - 施加 6 步循环对角级联偏移（步长 = round(28 * dpiScale)，左侧向 (-dx, +dy) 展开，右侧/居中向 (+dx, +dy) 展开），
///   并严格钳制在 workArea 边界（且有避让侧时严防偏移反推覆盖 avoidRect），原生兼容多屏负坐标。
[[nodiscard]] inline POINT computeCascadedPinOrigin(
    int pinW,
    int pinH,
    const RECT& workArea,
    const RECT& avoidRect,
    int cascadeIndex,
    float dpiScale) noexcept {
    const float safeDpi = std::clamp(
        dpiScale, PinAutoFitConstants::kMinDpiScale, PinAutoFitConstants::kMaxDpiScale);
    const int workW = (std::max)(1, static_cast<int>(workArea.right - workArea.left));
    const int workH = (std::max)(1, static_cast<int>(workArea.bottom - workArea.top));
    const int safeW = (std::max)(1, pinW);
    const int safeH = (std::max)(1, pinH);
    const int gapPx = static_cast<int>(
        std::lround(static_cast<double>(PinAutoFitConstants::kCascadeAvoidGapDip) * safeDpi));
    const int stepPx = static_cast<int>(
        std::lround(static_cast<double>(PinAutoFitConstants::kCascadeStepDip) * safeDpi));
    const int slot = (cascadeIndex <= 0) ? 0 : (cascadeIndex % PinAutoFitConstants::kCascadeCycleLength);

    const int minWorkX = static_cast<int>(workArea.left);
    const int maxWorkX = (safeW >= workW) ? minWorkX : static_cast<int>(workArea.right - safeW);
    const int minWorkY = static_cast<int>(workArea.top);
    const int maxWorkY = (safeH >= workH) ? minWorkY : static_cast<int>(workArea.bottom - safeH);

    int baseX = (safeW >= workW) ? minWorkX : (minWorkX + (workW - safeW) / 2);
    int baseY = (safeH >= workH) ? minWorkY : (minWorkY + (workH - safeH) / 2);
    int clampMinX = minWorkX;
    int clampMaxX = maxWorkX;
    int cascadeDirX = 1;

    const bool hasAvoid = (avoidRect.right > avoidRect.left) && (avoidRect.bottom > avoidRect.top);
    if (hasAvoid) {
        const bool intersectsWork =
            (avoidRect.right > workArea.left) && (avoidRect.left < workArea.right) &&
            (avoidRect.bottom > workArea.top) && (avoidRect.top < workArea.bottom);
        if (intersectsWork) {
            const int avoidL = std::clamp(
                static_cast<int>(avoidRect.left),
                static_cast<int>(workArea.left),
                static_cast<int>(workArea.right));
            const int avoidR = std::clamp(
                static_cast<int>(avoidRect.right),
                static_cast<int>(workArea.left),
                static_cast<int>(workArea.right));
            const int freeLeft = (avoidL - minWorkX) - gapPx;
            const int freeRight = (static_cast<int>(workArea.right) - avoidR) - gapPx;

            if (freeRight >= freeLeft && freeRight >= safeW) {
                baseX = avoidR + gapPx;
                baseY = std::clamp(static_cast<int>(avoidRect.top), minWorkY, maxWorkY);
                clampMinX = baseX;
                clampMaxX = (std::max)(clampMinX, maxWorkX);
                cascadeDirX = 1;
            } else if (freeLeft >= safeW) {
                baseX = avoidL - gapPx - safeW;
                baseY = std::clamp(static_cast<int>(avoidRect.top), minWorkY, maxWorkY);
                clampMinX = minWorkX;
                clampMaxX = (std::max)(clampMinX, baseX);
                cascadeDirX = -1;
            }
        }
    }

    const int rawX = baseX + cascadeDirX * slot * stepPx;
    const int rawY = baseY + slot * stepPx;
    const int finalX = std::clamp(rawX, clampMinX, clampMaxX);
    const int finalY = std::clamp(rawY, minWorkY, maxWorkY);
    return POINT{finalX, finalY};
}

/// 连续剪贴板贴图单调级联序号状态机 (#472)：空闲超过 4s 自动归零重新展开，支持纯单测确定性注入时间片
class PinCascadeTracker {
public:
    [[nodiscard]] int nextSlot(uint64_t nowTickMs) noexcept {
        if (m_lastTickMs != 0 &&
            nowTickMs >= m_lastTickMs &&
            (nowTickMs - m_lastTickMs) <= PinAutoFitConstants::kCascadeResetIdleMs) {
            const int slot = m_nextIndex;
            m_nextIndex = (m_nextIndex + 1) % PinAutoFitConstants::kCascadeCycleLength;
            m_lastTickMs = nowTickMs;
            return slot;
        }
        m_lastTickMs = nowTickMs;
        m_nextIndex = 1 % PinAutoFitConstants::kCascadeCycleLength;
        return 0;
    }

    void reset() noexcept {
        m_lastTickMs = 0;
        m_nextIndex = 0;
    }

private:
    uint64_t m_lastTickMs = 0;
    int m_nextIndex = 0;
};

inline PinCascadeTracker& clipboardPinCascadeTracker() noexcept {
    static PinCascadeTracker s_tracker;
    return s_tracker;
}

} // namespace tools3000::capture

#endif // TOOLS3000_CAPTURE_PINAUTOFITPOLICY_H

#pragma once
// ─────────────────────────────────────────────────────────────────────────────
// StudioRenderRecoveryPolicy.h — 演播室 Direct2D 渲染容错、设备丢失自愈、
//                                关闭逃生门与安全预览画布纯策略 (SSOT)
// ─────────────────────────────────────────────────────────────────────────────

#ifndef TOOLS3000_CAPTURE_STUDIORENDERRECOVERYPOLICY_H
#define TOOLS3000_CAPTURE_STUDIORENDERRECOVERYPOLICY_H

#ifndef WIN32_LEAN_AND_MEAN
#define WIN32_LEAN_AND_MEAN
#endif
#include <windows.h>
#include <d2d1.h>

#include <algorithm>
#include <cmath>
#include <cstdint>

namespace tools3000::capture {

inline constexpr int kStudioMaxConsecutiveRenderFailures = 3;
inline constexpr int kStudioPreviewMinSidePx = 320;
inline constexpr int kStudioPreviewFastMaxLongEdgePx = 1360;
inline constexpr int kStudioPreviewMinLongEdgePx = 1280;
inline constexpr int kStudioPreviewMaxLongEdgePx = 3200;

enum class StudioRenderTargetBackend : uint8_t {
    DefaultHardware = 0,
    SoftwareFallback = 1,
};

struct StudioRenderTargetFallbackPlan {
    bool trySoftwareFallback = false;
    bool markUnavailable = false;
};

struct StudioEndDrawDecision {
    bool succeeded = false;
    bool deviceLost = false;
    bool shouldDiscardAndRetry = false;
    bool shouldAbortSession = false;
    int nextConsecutiveFailures = 0;
};

struct StudioPreviewCanvasDimensions {
    int width = 0;
    int height = 0;
};

/// 判定 HRESULT 是否属于 Direct2D / DXGI 设备丢失或目标重建类错误
[[nodiscard]] constexpr bool isDeviceLostRenderError(HRESULT hr) noexcept {
    return hr == D2DERR_RECREATE_TARGET ||
           hr == DXGI_ERROR_DEVICE_REMOVED ||
           hr == DXGI_ERROR_DEVICE_RESET;
}

/// 判定 HRESULT 是否属于需要丢弃设备资源并触发自愈重建的可恢复渲染错误
[[nodiscard]] constexpr bool isRecoverableRenderError(HRESULT hr) noexcept {
    return FAILED(hr);
}

/// 根据刚失败的渲染目标后端与错误码，决定是否降级为软件渲染目标或直接判定渲染不可用
[[nodiscard]] constexpr StudioRenderTargetFallbackPlan evaluateRenderTargetCreationFailure(
    StudioRenderTargetBackend failedBackend, HRESULT hr) noexcept {
    if (SUCCEEDED(hr)) {
        return {false, false};
    }
    if (failedBackend == StudioRenderTargetBackend::DefaultHardware) {
        return {true, false};
    }
    return {false, true};
}

/// 判定连续渲染失败次数是否已达到安全退场阈值
[[nodiscard]] constexpr bool shouldAbortStudioOnRenderFailure(
    int consecutiveFailures,
    int maxConsecutiveFailures = kStudioMaxConsecutiveRenderFailures) noexcept {
    const int safeLimit = (maxConsecutiveFailures > 0) ? maxConsecutiveFailures : 1;
    return consecutiveFailures >= safeLimit;
}

/// 判定运行期连续 EndDraw 失败后，下一次重建是否应直接优先切换为软件渲染目标
[[nodiscard]] constexpr bool shouldPreferSoftwareAfterEndDrawFailure(
    int nextConsecutiveFailures,
    bool currentlyUsingSoftware,
    int maxConsecutiveFailures = kStudioMaxConsecutiveRenderFailures) noexcept {
    const int safeLimit = (maxConsecutiveFailures > 0) ? maxConsecutiveFailures : 1;
    return !currentlyUsingSoftware &&
           nextConsecutiveFailures >= 2 &&
           nextConsecutiveFailures < safeLimit;
}

/// 评估单次 EndDraw() 的返回结果，统一输出设备丢失标记、重建重试决策与连续失败熔断决策
[[nodiscard]] constexpr StudioEndDrawDecision evaluateEndDrawFailure(
    HRESULT hr,
    int currentConsecutiveFailures,
    int maxConsecutiveFailures = kStudioMaxConsecutiveRenderFailures) noexcept {
    const int safeCurrent = (currentConsecutiveFailures > 0) ? currentConsecutiveFailures : 0;
    if (SUCCEEDED(hr)) {
        return {true, false, false, false, 0};
    }
    const int nextFailures = safeCurrent + 1;
    const bool devLost = isDeviceLostRenderError(hr);
    const bool abortNow = shouldAbortStudioOnRenderFailure(nextFailures, maxConsecutiveFailures);
    return {false, devLost, !abortNow, abortNow, nextFailures};
}

/// 关闭逃生门策略：当无可用渲染目标、已判定渲染不可用或仍处于准备遮罩态时，
/// 严禁弹出不可见的自绘 D2D 确认弹窗，直接保留原始录屏并安全关闭演播室窗口。
[[nodiscard]] constexpr bool shouldBypassInCanvasCloseConfirm(
    bool hasRenderTarget,
    bool renderTargetUnavailable,
    bool preparingSession) noexcept {
    return !hasRenderTarget || renderTargetUnavailable || preparingSession;
}

/// 根据源视频尺寸与舞台物理视口计算安全的预览合成画布尺寸：
/// - 同步按视口宽/高完整适配，并以长边封顶，彻底修复竖屏（如 689x1304 或超窄 240x1440）
///   因强行抬高宽度至 960px 导致高度暴涨至 1816~5760px 进而触发超大纹理/内存提交激增的问题；
/// - 保证输出宽高为偶数且处于安全像素边界内。
[[nodiscard]] inline StudioPreviewCanvasDimensions computeSafePreviewCanvasSize(
    int refOrigW,
    int refOrigH,
    int viewportPhysW,
    int viewportPhysH,
    bool fastInteractive) noexcept {
    const int safeOrigW = (std::max)(1, refOrigW);
    const int safeOrigH = (std::max)(1, refOrigH);
    const int safeVpW = (std::max)(kStudioPreviewMinSidePx, viewportPhysW);
    const int safeVpH = (std::max)(kStudioPreviewMinSidePx, viewportPhysH);

    const double srcAspect = static_cast<double>(safeOrigW) / static_cast<double>(safeOrigH);
    const int origLongEdge = (std::max)(safeOrigW, safeOrigH);
    const int vpLongEdge = (std::max)(safeVpW, safeVpH);
    const int maxLongEdge = fastInteractive
        ? kStudioPreviewFastMaxLongEdgePx
        : std::clamp((std::max)(origLongEdge, vpLongEdge),
                     kStudioPreviewMinLongEdgePx,
                     kStudioPreviewMaxLongEdgePx);

    // 1. 先按物理视口等比完整容纳源视频
    double fitW = static_cast<double>(safeVpW);
    double fitH = fitW / srcAspect;
    if (fitH > static_cast<double>(safeVpH)) {
        fitH = static_cast<double>(safeVpH);
        fitW = fitH * srcAspect;
    }

    // 2. 保证清晰预览下限，同时不超过原片长边与视口长边上限，严防竖屏过度放大拉爆高度
    const double fitLongEdge = (std::max)(fitW, fitH);
    const double desiredMinLongEdge = static_cast<double>(
        (std::min)(maxLongEdge, (std::max)(960, (std::min)(origLongEdge, vpLongEdge))));
    if (fitLongEdge > 0.0 && fitLongEdge < desiredMinLongEdge) {
        const double upScale = desiredMinLongEdge / fitLongEdge;
        fitW *= upScale;
        fitH *= upScale;
    }

    // 3. 长边硬封顶（横屏封宽、竖屏封高）
    const double curLongEdge = (std::max)(fitW, fitH);
    if (curLongEdge > static_cast<double>(maxLongEdge)) {
        const double downScale = static_cast<double>(maxLongEdge) / curLongEdge;
        fitW *= downScale;
        fitH *= downScale;
    }

    // 4. 偶数对齐并守住安全最小下限
    int outW = static_cast<int>(std::llround(fitW)) & ~1;
    int outH = static_cast<int>(std::llround(fitH)) & ~1;
    if (outW < 64) outW = 64;
    if (outH < 64) outH = 64;
    if ((std::max)(outW, outH) < kStudioPreviewMinSidePx) {
        if (safeOrigW >= safeOrigH) {
            outW = kStudioPreviewMinSidePx;
            outH = (std::max)(64, static_cast<int>(std::llround(outW / srcAspect)) & ~1);
        } else {
            outH = kStudioPreviewMinSidePx;
            outW = (std::max)(64, static_cast<int>(std::llround(outH * srcAspect)) & ~1);
        }
    }
    return {outW, outH};
}

} // namespace tools3000::capture

#endif // TOOLS3000_CAPTURE_STUDIORENDERRECOVERYPOLICY_H

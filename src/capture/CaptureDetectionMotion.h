#pragma once
// ─────────────────────────────────────────────────────────────────────────────
// CaptureDetectionMotion.h — 截图智能选区捕捉过渡策略与真实时钟物理弹簧原语 (SSOT)
//
// 职责:
//   1. 区分「鼠标移动自动捕捉（零滞后瞬切）」与「滚轮/Tab 主动切父子层级（~90ms 临界阻尼微动效）」；
//   2. 定义跨顶层窗口（例如浏览器 -> Windows 任务栏）仅拿到粗框时的极短异步 UIA 宽限策略，
//      彻底消除「先闪整条任务栏 -> 几十毫秒后再缩回小按钮」的二次抽搐与卡顿感；
//   3. 提供基于真实 QPC 流逝时间与子步进保护的临界阻尼弹簧积分器，杜绝固定 dt=0.016f
//      在 4K/高分屏掉帧时的慢动作粘滞以及大 dt 数值发散。
// ─────────────────────────────────────────────────────────────────────────────

#ifndef TOOLS3000_CAPTURE_CAPTUREDETECTIONMOTION_H
#define TOOLS3000_CAPTURE_CAPTUREDETECTIONMOTION_H

#include "capture/WindowElementDetector.h"
#include <d2d1.h>
#include <algorithm>
#include <cmath>
#include <cstdint>
#include <vector>

namespace tools3000::capture {

// 高刚度临界阻尼弹簧参数（ω = sqrt(3200) ≈ 56.6 rad/s, ζ = 114 / (2*56.6) ≈ 1.008，
// 视觉 ~65ms 即达 90%+，~200ms 亚像素级彻底收口并销毁计时器，全程零过冲）
inline constexpr float kHierarchySpringStiffness = 3200.0f;
inline constexpr float kHierarchySpringDamping = 114.0f;
inline constexpr float kSpringMinDtSeconds = 0.001f;
inline constexpr float kSpringMaxDtSeconds = 0.050f;
inline constexpr float kSpringDefaultFirstFrameDtSeconds = 0.016f;
inline constexpr float kSpringMaxSubStepSeconds = 0.004f;
inline constexpr float kSpringPositionEpsilon = 0.6f;
inline constexpr float kSpringVelocityEpsilon = 18.0f; // 18px/s 在 60Hz 单帧位移 < 0.3px，亚像素级干脆吸附并立刻释放 RENDER_TIMER_ID

// 跨入新顶层窗口且同步探测仅返回整窗/任务栏粗框时的异步 UIA 极短宽限时间（毫秒）。
// 仅约 2 帧，足以让绝大多数 Win11 任务栏 / 现代窗口 UIA 精化一步到位锁定细粒度控件，
// 若超时仍未回包则立刻瞬时落回暂存粗框保底，绝不丢框也绝不出现二次拉扯。
inline constexpr UINT kCrossWindowCoarseDeferMs = 32u;

enum class CursorDetectionAction {
    ApplySyncImmediately,
    KeepActiveAwaitAsync,
    DeferCrossWindowCoarse,
};

struct CursorDetectionContext {
    bool allowAsyncRefine = false;
    bool hasValidOverlayHwnd = false;
    bool hasTopWindow = false;
    bool sameTopWindow = false;
    bool hasActiveVisualRect = false;
    bool hasAsyncRefinedActive = false;
    bool syncOnlyCoarseWindow = false;
};

[[nodiscard]] inline bool isCoarseWindowOnlyCandidates(
    const std::vector<DetectedElementCandidate>& candidates) noexcept {
    if (candidates.empty()) return true;
    const auto kind = candidates.front().kind;
    return kind != DetectedCandidateKind::Win32Child &&
           kind != DetectedCandidateKind::UiaElement &&
           kind != DetectedCandidateKind::VisionRegion;
}

[[nodiscard]] inline CursorDetectionAction decideCursorDetectionTransition(
    const CursorDetectionContext& ctx) noexcept {
    if (!ctx.allowAsyncRefine || !ctx.hasValidOverlayHwnd || !ctx.hasTopWindow ||
        !ctx.hasActiveVisualRect || !ctx.syncOnlyCoarseWindow) {
        return CursorDetectionAction::ApplySyncImmediately;
    }
    if (ctx.sameTopWindow && ctx.hasAsyncRefinedActive) {
        return CursorDetectionAction::KeepActiveAwaitAsync;
    }
    if (!ctx.sameTopWindow) {
        return CursorDetectionAction::DeferCrossWindowCoarse;
    }
    return CursorDetectionAction::ApplySyncImmediately;
}

[[nodiscard]] inline float computeClampedQpcDtSeconds(
    std::int64_t nowQpc,
    std::int64_t prevQpc,
    std::int64_t freqQpc) noexcept {
    if (prevQpc <= 0 || freqQpc <= 0 || nowQpc <= prevQpc) {
        return kSpringDefaultFirstFrameDtSeconds;
    }
    const double rawDt =
        static_cast<double>(nowQpc - prevQpc) / static_cast<double>(freqQpc);
    return static_cast<float>(std::clamp(
        rawDt,
        static_cast<double>(kSpringMinDtSeconds),
        static_cast<double>(kSpringMaxDtSeconds)));
}

/// 单轴临界阻尼弹簧步进（带最大子步切分保护，保证在任意帧率抖动下按真实物理时间稳定收敛）
[[nodiscard]] inline bool stepSelectionSpringAxis(
    float& pos,
    float target,
    float& vel,
    float dtSeconds) noexcept {
    const float clampedDt = std::clamp(dtSeconds, kSpringMinDtSeconds, kSpringMaxDtSeconds);
    const int subSteps = (std::max)(1, static_cast<int>(std::ceil(clampedDt / kSpringMaxSubStepSeconds)));
    const float h = clampedDt / static_cast<float>(subSteps);

    for (int i = 0; i < subSteps; ++i) {
        const float force = -kHierarchySpringStiffness * (pos - target) - kHierarchySpringDamping * vel;
        vel += force * h;
        pos += vel * h;
    }

    if (std::abs(pos - target) < kSpringPositionEpsilon && std::abs(vel) < kSpringVelocityEpsilon) {
        pos = target;
        vel = 0.0f;
        return true;
    }
    return false;
}

/// 四边矩形临界阻尼弹簧步进；全部四边均落位时返回 true 并精确吸附到 target
[[nodiscard]] inline bool stepSelectionSpringRect(
    D2D1_RECT_F& current,
    const D2D1_RECT_F& target,
    D2D1_RECT_F& velocity,
    float dtSeconds) noexcept {
    const bool lOk = stepSelectionSpringAxis(current.left, target.left, velocity.left, dtSeconds);
    const bool tOk = stepSelectionSpringAxis(current.top, target.top, velocity.top, dtSeconds);
    const bool rOk = stepSelectionSpringAxis(current.right, target.right, velocity.right, dtSeconds);
    const bool bOk = stepSelectionSpringAxis(current.bottom, target.bottom, velocity.bottom, dtSeconds);
    if (lOk && tOk && rOk && bOk) {
        current = target;
        velocity = D2D1::RectF(0.0f, 0.0f, 0.0f, 0.0f);
        return true;
    }
    return false;
}

}  // namespace tools3000::capture

#endif  // TOOLS3000_CAPTURE_CAPTUREDETECTIONMOTION_H

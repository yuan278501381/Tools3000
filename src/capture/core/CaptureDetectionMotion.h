#pragma once
// ─────────────────────────────────────────────────────────────────────────────
// CaptureDetectionMotion.h — 截图智能选区捕捉防闪烁状态机与物理弹簧原语 (SSOT)
//
// 职责:
//   1. 区分「鼠标移动自动捕捉（零滞后瞬切）」与「滚轮/Tab 主动切父子层级（~90ms 临界阻尼微动效）」；
//   2. 跨顶层窗口（例如浏览器 -> Windows 任务栏）仅拿到粗框时的极短异步 UIA 宽限策略 (32ms)，
//      彻底消除「先闪整条任务栏 -> 几十毫秒后再缩回小按钮」的二次抽搐与卡顿感；
//   3. 非对称面积扩张滞后 (135ms Gap-Bridge Dwell) + 光标速度感知节流 (Velocity-Aware Coalescing) +
//      大面积扩张确认后的 55ms 极速临界阻尼微过渡，彻底消灭网页密集元素缝隙间移动导致的
//      「小亮洞 -> 整屏爆亮 -> 小亮洞」频闪，同时保持同级/缩小元素 0ms 零延迟跟手；
//   4. 提供基于真实 QPC 流逝时间与子步进保护的临界阻尼弹簧积分器，杜绝固定 dt=0.016f
//      在 4K/高分屏掉帧时的慢动作粘滞以及大 dt 数值发散。
// ─────────────────────────────────────────────────────────────────────────────

#ifndef TOOLS3000_CAPTURE_CAPTUREDETECTIONMOTION_H
#define TOOLS3000_CAPTURE_CAPTUREDETECTIONMOTION_H

#include "capture/core/ElementHierarchyPolicy.h"
#include "capture/core/WindowElementDetector.h"
#include <d2d1.h>
#include <algorithm>
#include <cmath>
#include <cstdint>
#include <vector>

namespace tools3000::capture {

// 滚轮/Tab 主动切换父子层级的高刚度临界阻尼弹簧参数
// （ω = sqrt(3200) ≈ 56.6 rad/s, ζ = 114 / (2*56.6) ≈ 1.008，
//  视觉 ~65ms 即达 90%+，~200ms 亚像素级彻底收口并销毁计时器，全程零过冲）
inline constexpr float kHierarchySpringStiffness = 3200.0f;
inline constexpr float kHierarchySpringDamping = 114.0f;

// 缝隙停留确认后的大面积扩张极速光学防闪微过渡参数
// （ω = sqrt(7200) ≈ 84.9 rad/s, ζ = 171 / (2*84.9) ≈ 1.008，
//  仅 ~45ms 即达 92%+、~105ms 亚像素彻底收口，柔化 1 帧白光硬闪且严守零粘滞拖尾红线）
inline constexpr float kExpansionSpringStiffness = 7200.0f;
inline constexpr float kExpansionSpringDamping = 171.0f;

inline constexpr float kSpringMinDtSeconds = 0.001f;
inline constexpr float kSpringMaxDtSeconds = 0.050f;
inline constexpr float kSpringDefaultFirstFrameDtSeconds = 0.016f;
inline constexpr float kSpringMaxSubStepSeconds = 0.004f;
inline constexpr float kSpringPositionEpsilon = 0.6f;
inline constexpr float kSpringVelocityEpsilon = 18.0f; // 18px/s 在 60Hz 单帧位移 < 0.3px，亚像素级干脆吸附并立刻释放 RENDER_TIMER_ID

// 跨入新顶层窗口且同步探测仅返回整窗/任务栏粗框时的异步 UIA 极短宽限时间（毫秒）。
// 压缩至 ~14ms（约 1 帧），兼顾防二次抽搐与鼠标快速跨窗扫过时的极致跟手响应。
inline constexpr UINT kCrossWindowCoarseDeferMs = 14u;

// 第 1 层：非对称缝隙扩张滞后 (Asymmetric Expansion Dwell / Gap-Bridge Hysteresis) 常量
inline constexpr UINT kExpansionDwellMs = 45u;                // 鼠标停留在缝隙/空白处满 45ms 即顺滑扩张至外层容器
inline constexpr UINT kAsyncRefineAwaitFallbackMs = 260u;     // 同窗等待异步 UIA 精化的兜底宽限（远高于 55ms UIA 预算，消除竞态闪整窗）
inline constexpr UINT kAsyncRefineInFlightMaxWaitMs = 350u;   // UIA 在途期间推迟粗框回退的最大宽限上限（防极端卡死旧框）
inline constexpr UINT kExpansionDwellRecheckMs = 20u;         // 到期时若鼠标仍处于高速扫过或在途，短步进 20ms 复检
inline constexpr double kExpansionAreaRatioThreshold = 2.6;   // 新框面积 >= 旧框 2.6 倍视为大幅扩张
inline constexpr int64_t kExpansionMinTargetAreaPx2 = 19200;  // 160x120，小于此面积的小控件正常切换永不滞后
inline constexpr double kExpansionContainmentThreshold = 0.68;// 旧框 >= 68% 面积落在新框内部 -> 子元素跌回父容器
inline constexpr float kDwellCommitMaxSpeedPxPerSec = 650.0f; // 放宽停留确认提交的残留速度上限，显著减少反复顺延
inline constexpr double kDwellIdleCommitMs = 30.0;            // 鼠标静止 >= 30ms 视为已停稳，直接允许提交

// 第 2 层：光标速度感知节流 (Velocity-Aware Motion Gate) 常量
inline constexpr float kFastSweepEnterSpeedPxPerSec = 2400.0f;// 仅极端跨屏高速甩鼠标才暂停沿途细碎抢切，日常扫屏指哪亮哪
inline constexpr float kFastSweepExitSpeedPxPerSec = 1100.0f; // 高速扫屏快速恢复阈值（迟滞防临界震荡）
inline constexpr UINT kFastSweepSettleMs = 20u;               // 高速扫屏减速/停稳落地探针周期
inline constexpr double kFastSweepIdleSettleMs = 20.0;        // 鼠标完全停稳 >= 20ms 立即解除高速态并精准锁定落点
inline constexpr double kVelocityDecayWindowMs = 80.0;        // 超过 80ms 无移动则认为瞬时速率已衰减归零
inline constexpr double kVelocityResetGapMs = 120.0;          // 两次采样间隔 > 120ms 时直接重启测速基线

// 第 3 层 (#403 / #476)：温和悬停时间防抖 (40ms Hover Debounce)、像素空间死区 (4 DIP) 与滚轮层级短距锁定滞回 (12 DIP)
inline constexpr UINT kHoverProbeDebounceMs = 40u;
inline constexpr float kHoverDebounceSpeedDipPerSec = 420.0f;
inline constexpr float kHoverMicroJitterDip = 4.0f;
inline constexpr float kSpatialDeadzoneDip = 4.0f;
inline constexpr float kHierarchyUnlockDistanceDip = 12.0f;
inline constexpr int kHierarchyLockGuardMarginDip = 6;

// 第 4 层 (#476)：多层级边界迟滞抗抖滤波器（专治视频网站卡片嵌套层 A->B->A 频闪，兄弟卡片 0ms 瞬切）
inline constexpr double kOscillationGuardWindowMs = 150.0;
inline constexpr double kOscillationNearCoincidentIoU = 0.85;
inline constexpr double kOscillationNestedContainmentThreshold = 0.85;
inline constexpr double kOscillationSiblingDisjointIoU = 0.25;
inline constexpr double kOscillationPrevMatchIoU = 0.85;
inline constexpr float kOscillationBoundaryMarginDip = 6.0f;

enum class CursorDetectionAction {
    ApplySyncImmediately,
    KeepActiveAwaitAsync,
    DeferCrossWindowCoarse,
};

enum class RefinedCandidateDecision {
    ApplyImmediately,
    DeferExpansionDwell,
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
    // 同一顶层窗口启用异步 UIA 精化且同步仅返回粗框时（典型如 Chrome/Electron）：
    // 无论上次是否曾发生粗框兜底，均绝不 0ms 瞬闪整窗粗框覆盖现有活跃框，而是保持现有框等待异步 UIA 返回。
    if (ctx.sameTopWindow) {
        return CursorDetectionAction::KeepActiveAwaitAsync;
    }
    return CursorDetectionAction::DeferCrossWindowCoarse;
}

/// 轻量纯值光标速率追踪器（外部提供单调毫秒时钟，无 Win32 全局依赖，100% 确定性可单测）
struct CursorVelocityTracker {
    bool hasSample = false;
    POINT lastPt{0, 0};
    double lastSampleMs = 0.0;
    float smoothedSpeedPxPerSec = 0.0f;
    bool fastSweeping = false;

    void reset() noexcept {
        hasSample = false;
        lastPt = {0, 0};
        lastSampleMs = 0.0;
        smoothedSpeedPxPerSec = 0.0f;
        fastSweeping = false;
    }

    float update(POINT screenPt, double nowMs) noexcept {
        if (!hasSample || nowMs < lastSampleMs) {
            hasSample = true;
            lastPt = screenPt;
            lastSampleMs = nowMs;
            smoothedSpeedPxPerSec = 0.0f;
            fastSweeping = false;
            return 0.0f;
        }

        const double dtMs = nowMs - lastSampleMs;
        if (dtMs <= 0.0) {
            return smoothedSpeedPxPerSec;
        }

        const double dx = static_cast<double>(screenPt.x - lastPt.x);
        const double dy = static_cast<double>(screenPt.y - lastPt.y);
        const double dist = std::hypot(dx, dy);

        lastPt = screenPt;
        lastSampleMs = nowMs;

        if (dtMs >= kVelocityResetGapMs) {
            // 长时间停顿后的首帧移动，按真实时长起步，不继承历史高速残值
            const float instSpeed = static_cast<float>(dist * 1000.0 / dtMs);
            smoothedSpeedPxPerSec = instSpeed;
        } else {
            // 保护高回报率鼠标 < 1ms 微小间隔避免除零尖峰
            const double safeDtMs = (std::max)(dtMs, 2.0);
            const float instSpeed = static_cast<float>(dist * 1000.0 / safeDtMs);
            constexpr float kEmaAlpha = 0.55f;
            smoothedSpeedPxPerSec =
                smoothedSpeedPxPerSec * (1.0f - kEmaAlpha) + instSpeed * kEmaAlpha;
        }

        if (!fastSweeping && smoothedSpeedPxPerSec >= kFastSweepEnterSpeedPxPerSec) {
            fastSweeping = true;
        } else if (fastSweeping && smoothedSpeedPxPerSec <= kFastSweepExitSpeedPxPerSec) {
            fastSweeping = false;
        }
        return smoothedSpeedPxPerSec;
    }

    [[nodiscard]] double idleDurationMs(double nowMs) const noexcept {
        if (!hasSample || nowMs <= lastSampleMs) return 0.0;
        return nowMs - lastSampleMs;
    }

    [[nodiscard]] float decayedSpeed(double nowMs) const noexcept {
        if (!hasSample) return 0.0f;
        const double idle = idleDurationMs(nowMs);
        if (idle >= kVelocityDecayWindowMs) return 0.0f;
        const float factor = static_cast<float>(1.0 - (idle / kVelocityDecayWindowMs));
        return smoothedSpeedPxPerSec * factor;
    }
};

/// 判定新候选是否为「精细控件划过缝隙跌落至外层大容器」的大幅面积扩张。
/// 进入更小元素、或切换到相邻同量级兄弟元素（即使面积稍大但不包裹旧框且非容器回退）均返回 false（0ms 瞬切）。
[[nodiscard]] inline bool isSignificantExpansionFallback(
    const RECT& currentRect,
    const DetectedElementCandidate& nextCandidate) noexcept {
    const int64_t curW = static_cast<int64_t>(currentRect.right) - currentRect.left;
    const int64_t curH = static_cast<int64_t>(currentRect.bottom) - currentRect.top;
    const int64_t nextW = static_cast<int64_t>(nextCandidate.rect.right) - nextCandidate.rect.left;
    const int64_t nextH = static_cast<int64_t>(nextCandidate.rect.bottom) - nextCandidate.rect.top;
    if (curW <= 0 || curH <= 0 || nextW <= 0 || nextH <= 0) {
        return false;
    }

    const int64_t curArea = curW * curH;
    const int64_t nextArea = nextW * nextH;
    if (nextArea < kExpansionMinTargetAreaPx2) {
        return false;
    }
    if (static_cast<double>(nextArea) < static_cast<double>(curArea) * kExpansionAreaRatioThreshold) {
        return false;
    }

    const int64_t interL = (std::max)(currentRect.left, nextCandidate.rect.left);
    const int64_t interT = (std::max)(currentRect.top, nextCandidate.rect.top);
    const int64_t interR = (std::min)(currentRect.right, nextCandidate.rect.right);
    const int64_t interB = (std::min)(currentRect.bottom, nextCandidate.rect.bottom);
    const int64_t interArea =
        (interR > interL && interB > interT) ? ((interR - interL) * (interB - interT)) : 0;
    const double containedRatio = static_cast<double>(interArea) / static_cast<double>(curArea);

    const bool isCoarseOrContainer =
        nextCandidate.isContainerFallback ||
        nextCandidate.kind == DetectedCandidateKind::WindowClient ||
        nextCandidate.kind == DetectedCandidateKind::WindowFrame ||
        nextCandidate.kind == DetectedCandidateKind::MonitorDisplay ||
        nextCandidate.kind == DetectedCandidateKind::VirtualDesktop;

    return (containedRatio >= kExpansionContainmentThreshold) || isCoarseOrContainer;
}

/// 仲裁单次候选提交：同顶层窗口内从精细控件大幅扩张跌入容器/文档区时走缝隙桥接滞后，
/// 跨窗切换、首帧无框、进入更小控件或同级兄弟元素切换全部 0ms 立即提交。
[[nodiscard]] inline RefinedCandidateDecision decideRefinedCandidateCommit(
    bool sameTopWindow,
    const RECT& currentRect,
    const std::vector<DetectedElementCandidate>& nextCandidates,
    std::size_t selectedIndex = 0,
    bool bypassExpansionDwell = false) noexcept {
    if (bypassExpansionDwell || !sameTopWindow || nextCandidates.empty()) {
        return RefinedCandidateDecision::ApplyImmediately;
    }
    if (currentRect.right <= currentRect.left || currentRect.bottom <= currentRect.top) {
        return RefinedCandidateDecision::ApplyImmediately;
    }
    const std::size_t idx = (selectedIndex < nextCandidates.size()) ? selectedIndex : 0;
    const DetectedElementCandidate& chosen = nextCandidates[idx];
    const RECT& nextRect = chosen.rect;
    const bool sameRect =
        std::abs(currentRect.left - nextRect.left) <= 2 &&
        std::abs(currentRect.top - nextRect.top) <= 2 &&
        std::abs(currentRect.right - nextRect.right) <= 2 &&
        std::abs(currentRect.bottom - nextRect.bottom) <= 2;
    if (sameRect) {
        return RefinedCandidateDecision::ApplyImmediately;
    }
    if (isSignificantExpansionFallback(currentRect, chosen)) {
        return RefinedCandidateDecision::DeferExpansionDwell;
    }
    return RefinedCandidateDecision::ApplyImmediately;
}

/// 缝隙扩张滞后定时器到期仲裁：停留满 requiredDwellMs 且光标已停稳或减速至瞄准速率以下时允许平滑展开。
[[nodiscard]] inline bool shouldCommitDeferredExpansion(
    double nowMs,
    double dwellStartedMs,
    const CursorVelocityTracker& tracker,
    UINT requiredDwellMs = kExpansionDwellMs) noexcept {
    if (nowMs - dwellStartedMs < static_cast<double>(requiredDwellMs)) {
        return false;
    }
    return tracker.idleDurationMs(nowMs) >= kDwellIdleCommitMs ||
           tracker.decayedSpeed(nowMs) <= kDwellCommitMaxSpeedPxPerSec;
}

/// 判定扩张滞后定时器到期时，是否因同窗异步 UIA 仍在途而暂缓粗框整窗回退（最高宽限 350ms）
[[nodiscard]] inline bool shouldDeferCoarseFallbackWhileAsyncInFlight(
    uint64_t pendingAsyncRefineGen,
    bool hasAsyncRefinedActive,
    const std::vector<DetectedElementCandidate>& pendingCandidates,
    double nowMs,
    double dwellStartedMs) noexcept {
    if (pendingAsyncRefineGen == 0 || !hasAsyncRefinedActive) {
        return false;
    }
    if (!isCoarseWindowOnlyCandidates(pendingCandidates)) {
        return false;
    }
    return (nowMs - dwellStartedMs) < static_cast<double>(kAsyncRefineInFlightMaxWaitMs);
}

/// 判定部分超时 DFS 返回的半成品大幅扩张结果是否应被忽略，以保持当前稳定的精细框
[[nodiscard]] inline bool shouldIgnorePartialTimeoutExpansion(
    bool isPartialTimeout,
    bool sameTopWindow,
    bool hasAsyncRefinedActive,
    bool preferWindowFrame,
    const RECT& currentRect,
    const std::vector<DetectedElementCandidate>& candidates,
    std::size_t selectedIndex = 0) noexcept {
    if (!isPartialTimeout || !sameTopWindow || !hasAsyncRefinedActive ||
        preferWindowFrame || candidates.empty()) {
        return false;
    }
    const std::size_t idx = (selectedIndex < candidates.size()) ? selectedIndex : 0;
    return isSignificantExpansionFallback(currentRect, candidates[idx]);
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

/// 单轴临界阻尼弹簧步进（支持自定义刚度/阻尼 + 最大子步切分保护）
[[nodiscard]] inline bool stepSelectionSpringAxisWithParams(
    float& pos,
    float target,
    float& vel,
    float dtSeconds,
    float stiffness,
    float damping) noexcept {
    const float clampedDt = std::clamp(dtSeconds, kSpringMinDtSeconds, kSpringMaxDtSeconds);
    const int subSteps = (std::max)(1, static_cast<int>(std::ceil(clampedDt / kSpringMaxSubStepSeconds)));
    const float h = clampedDt / static_cast<float>(subSteps);

    for (int i = 0; i < subSteps; ++i) {
        const float force = -stiffness * (pos - target) - damping * vel;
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

/// 单轴临界阻尼弹簧步进（默认使用滚轮层级切换刚度/阻尼）
[[nodiscard]] inline bool stepSelectionSpringAxis(
    float& pos,
    float target,
    float& vel,
    float dtSeconds) noexcept {
    return stepSelectionSpringAxisWithParams(
        pos, target, vel, dtSeconds, kHierarchySpringStiffness, kHierarchySpringDamping);
}

/// 四边矩形临界阻尼弹簧步进（自定义刚度/阻尼）
[[nodiscard]] inline bool stepSelectionSpringRectWithParams(
    D2D1_RECT_F& current,
    const D2D1_RECT_F& target,
    D2D1_RECT_F& velocity,
    float dtSeconds,
    float stiffness,
    float damping) noexcept {
    const bool lOk = stepSelectionSpringAxisWithParams(current.left, target.left, velocity.left, dtSeconds, stiffness, damping);
    const bool tOk = stepSelectionSpringAxisWithParams(current.top, target.top, velocity.top, dtSeconds, stiffness, damping);
    const bool rOk = stepSelectionSpringAxisWithParams(current.right, target.right, velocity.right, dtSeconds, stiffness, damping);
    const bool bOk = stepSelectionSpringAxisWithParams(current.bottom, target.bottom, velocity.bottom, dtSeconds, stiffness, damping);
    if (lOk && tOk && rOk && bOk) {
        current = target;
        velocity = D2D1::RectF(0.0f, 0.0f, 0.0f, 0.0f);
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
    return stepSelectionSpringRectWithParams(
        current, target, velocity, dtSeconds, kHierarchySpringStiffness, kHierarchySpringDamping);
}

/// 判定是否命中 #403 悬停探测防抖（Hover Debounce & Hysteresis）：
///   - 首帧尚无高亮框时永不延迟（0ms 立刻高亮）；
///   - 当已有高亮框且鼠标正在快速划过页面（速度 >= 420 DIP/s）或距离上次探测不足 40ms 时，
///     走 40ms 时间防抖合批，彻底消除每移动 2px 就疯狂重算切换框体导致的闪跳感。
[[nodiscard]] inline bool shouldDebounceHoverProbe(
    float speedPxPerSec,
    float dpiScale,
    bool hasActiveVisualRect,
    double msSinceLastProbe) noexcept {
    if (!hasActiveVisualRect) {
        return false;
    }
    const float scale = std::clamp(dpiScale > 0.0f ? dpiScale : 1.0f, 1.0f, 5.0f);
    if (speedPxPerSec >= kHoverDebounceSpeedDipPerSec * scale) {
        return true;
    }
    return msSinceLastProbe >= 0.0 && msSinceLastProbe < static_cast<double>(kHoverProbeDebounceMs);
}

/// 判定用户通过滚轮/Tab 手动选定层级后，当前光标位置是否仍应保持短距层级锁定：
///   - 鼠标微抖距锁定锚点 < 12 DIP：保持当前选定层不重置；
///   - 光标仍在当前锁定框（含 6 DIP 容差）内：保持当前选定层；
///   - 移出当前框且位移超过 12 DIP 阈值：解除锁定恢复自由探测。
[[nodiscard]] inline bool shouldPreserveUserLockedHierarchy(
    bool userLocked,
    POINT cursorClientPt,
    const RECT& lockedRect,
    POINT cursorScreenPt,
    POINT lockAnchorScreenPt,
    float dpiScale) noexcept {
    if (!userLocked) {
        return false;
    }
    const float scale = std::clamp(dpiScale > 0.0f ? dpiScale : 1.0f, 1.0f, 5.0f);
    const double unlockDistPx = static_cast<double>(kHierarchyUnlockDistanceDip * scale);
    if (lockAnchorScreenPt.x != INT_MIN && lockAnchorScreenPt.y != INT_MIN) {
        const double dx = static_cast<double>(cursorScreenPt.x - lockAnchorScreenPt.x);
        const double dy = static_cast<double>(cursorScreenPt.y - lockAnchorScreenPt.y);
        if (std::hypot(dx, dy) < unlockDistPx) {
            return true;
        }
    }
    if (lockedRect.right > lockedRect.left && lockedRect.bottom > lockedRect.top) {
        const int margin = static_cast<int>(std::lround(static_cast<float>(kHierarchyLockGuardMarginDip) * scale));
        RECT guardRect{
            lockedRect.left - margin,
            lockedRect.top - margin,
            lockedRect.right + margin,
            lockedRect.bottom + margin
        };
        if (PtInRect(&guardRect, cursorClientPt) != FALSE) {
            return true;
        }
    }
    return false;
}

/// 第 1 层 (#476)：像素空间死区判定（约 4 DIP 按 DPI 缩放）：
/// 仅当光标仍位于当前锁定高亮框内部、且相对上次真实探测点位移 < 4 DIP 时复用当前锁定框；
/// 一旦光标滑出当前锁定框边界，即使仅位移 1~2px 也立即解除死区触发新探测，绝不黏滞卡手。
[[nodiscard]] inline bool isWithinDetectionSpatialDeadzone(
    POINT currentScreenPt,
    POINT lastProbedScreenPt,
    POINT currentClientPt,
    const RECT& activeDetectedRect,
    bool hasDetectedHierarchy,
    float dpiScale,
    const RECT* windowFrameRect = nullptr,
    bool wasWindowFrameEdgeSnapped = false) noexcept {
    if (!hasDetectedHierarchy ||
        lastProbedScreenPt.x == INT_MIN || lastProbedScreenPt.y == INT_MIN) {
        return false;
    }
    if (activeDetectedRect.right <= activeDetectedRect.left ||
        activeDetectedRect.bottom <= activeDetectedRect.top) {
        return false;
    }
    if (PtInRect(&activeDetectedRect, currentClientPt) == FALSE) {
        return false;
    }
    // #488 若提供顶层窗口外框，当光标跨入 10 DIP 进入带（或跨出 16 DIP 退出迟滞带）时
    // 立即解除 4 DIP 框内死区，防止缓慢贴边时卡在内部大面板上迟迟不切整窗框，同时避免 10 DIP 临界抖动。
    if (windowFrameRect != nullptr &&
        hierarchyRectWidth(*windowFrameRect) > 0 &&
        hierarchyRectHeight(*windowFrameRect) > 0) {
        const POINT lastClientPt{
            currentClientPt.x - (currentScreenPt.x - lastProbedScreenPt.x),
            currentClientPt.y - (currentScreenPt.y - lastProbedScreenPt.y)
        };
        const float effectiveEdgeDip = resolveWindowFrameEdgeMagnetDip(wasWindowFrameEdgeSnapped);
        const bool wasInEdgeBand = isPointInWindowFrameEdgeBand(*windowFrameRect, lastClientPt, dpiScale, effectiveEdgeDip);
        const bool nowInEdgeBand = isPointInWindowFrameEdgeBand(*windowFrameRect, currentClientPt, dpiScale, effectiveEdgeDip);
        if (wasInEdgeBand != nowInEdgeBand) {
            return false;
        }
    }
    const float scale = std::clamp(dpiScale > 0.0f ? dpiScale : 1.0f, 1.0f, 5.0f);
    const double deadzonePx = static_cast<double>(kSpatialDeadzoneDip * scale);
    const double dx = static_cast<double>(currentScreenPt.x - lastProbedScreenPt.x);
    const double dy = static_cast<double>(currentScreenPt.y - lastProbedScreenPt.y);
    return std::hypot(dx, dy) < deadzonePx;
}

namespace oscillation_detail {

[[nodiscard]] inline int64_t rectArea64(const RECT& r) noexcept {
    if (r.right <= r.left || r.bottom <= r.top) return 0;
    return static_cast<int64_t>(r.right - r.left) * static_cast<int64_t>(r.bottom - r.top);
}

[[nodiscard]] inline int maxEdgeDiff(const RECT& a, const RECT& b) noexcept {
    const int dl = std::abs(static_cast<int>(a.left - b.left));
    const int dt = std::abs(static_cast<int>(a.top - b.top));
    const int dr = std::abs(static_cast<int>(a.right - b.right));
    const int db = std::abs(static_cast<int>(a.bottom - b.bottom));
    return (std::max)((std::max)(dl, dt), (std::max)(dr, db));
}

[[nodiscard]] inline int64_t intersectArea64(const RECT& a, const RECT& b) noexcept {
    const LONG l = (std::max)(a.left, b.left);
    const LONG t = (std::max)(a.top, b.top);
    const LONG r = (std::min)(a.right, b.right);
    const LONG bm = (std::min)(a.bottom, b.bottom);
    if (r <= l || bm <= t) return 0;
    return static_cast<int64_t>(r - l) * static_cast<int64_t>(bm - t);
}

[[nodiscard]] inline double iou64(const RECT& a, const RECT& b) noexcept {
    const int64_t aa = rectArea64(a);
    const int64_t ab = rectArea64(b);
    if (aa <= 0 || ab <= 0) return 0.0;
    const int64_t inter = intersectArea64(a, b);
    if (inter <= 0) return 0.0;
    const int64_t uni = aa + ab - inter;
    return uni > 0 ? static_cast<double>(inter) / static_cast<double>(uni) : 0.0;
}

[[nodiscard]] inline double minContainment64(const RECT& a, const RECT& b) noexcept {
    const int64_t aa = rectArea64(a);
    const int64_t ab = rectArea64(b);
    const int64_t minA = (std::min)(aa, ab);
    if (minA <= 0) return 0.0;
    return static_cast<double>(intersectArea64(a, b)) / static_cast<double>(minA);
}

}  // namespace oscillation_detail

enum class OscillationFilterDecision {
    Accept,
    HoldCurrent,
};

struct OscillationFilterInput {
    std::uintptr_t topHwndKey = 0;
    RECT candidateRect{};
    POINT cursorClientPt{0, 0};
    POINT cursorScreenPt{0, 0};
    float dpiScale = 1.0f;
    double nowMs = 0.0;
    bool isUserHierarchySwitch = false;
    bool isWindowFrameEdgeSnap = false; // #488 光标落入窗口外缘磁性整窗带/阴影宽容带，0 延迟瞬切整窗框
};

/// 第 3 层 (#476)：多层级边界迟滞抗抖状态机（零 Win32 全局依赖，100% 确定性可单测）
/// 专治爱奇艺/优酷/B站等视频卡片内嵌套容器（卡片/封面/悬浮遮罩/角标）之间的 A->B->A 高频闪烁；
/// 移向独立兄弟卡片、移出当前框、贴近窗口外缘磁性整窗带或用户主动按 Tab/滚轮切换层级时 0ms 瞬切，绝不黏滞。
struct DetectionOscillationFilter {
    bool hasCurrent = false;
    RECT currentRect{};
    bool hasPrev = false;
    RECT prevRect{};
    double lastSwitchMs = 0.0;
    POINT lastSwitchScreenPt{INT_MIN, INT_MIN};
    std::uintptr_t lastTopHwndKey = 0;
    bool lastCommitWasWindowFrameEdgeSnap = false;

    void reset() noexcept {
        hasCurrent = false;
        currentRect = {};
        hasPrev = false;
        prevRect = {};
        lastSwitchMs = 0.0;
        lastSwitchScreenPt = {INT_MIN, INT_MIN};
        lastTopHwndKey = 0;
        lastCommitWasWindowFrameEdgeSnap = false;
    }

    [[nodiscard]] OscillationFilterDecision evaluate(const OscillationFilterInput& in) const noexcept {
        using namespace oscillation_detail;
        // #488 进入窗口外缘磁性整窗带（或从边缘整窗磁吸平稳移回窗口内部区块）时 0 延迟瞬切，
        // 避免内部大面板与 WindowFrame 的高 IoU (>0.85) 或 150ms 嵌套保护窗吞掉/卡死整窗切换。
        if (in.isUserHierarchySwitch ||
            in.isWindowFrameEdgeSnap ||
            (lastCommitWasWindowFrameEdgeSnap && !in.isWindowFrameEdgeSnap) ||
            !hasCurrent) {
            return OscillationFilterDecision::Accept;
        }
        if (rectArea64(currentRect) <= 0 || rectArea64(in.candidateRect) <= 0) {
            return OscillationFilterDecision::Accept;
        }
        if (in.topHwndKey != lastTopHwndKey) {
            return OscillationFilterDecision::Accept;
        }
        // 光标已滑出当前锁定框（例如移往相邻兄弟卡片）-> 0 延迟立刻瞬切
        if (PtInRect(&currentRect, in.cursorClientPt) == FALSE) {
            return OscillationFilterDecision::Accept;
        }
        // 完全相同的矩形无任何视觉跳变，直接放行；1~2px 内缩遮罩边框抖动交由下方近重合迟滞护栏拦截
        if (maxEdgeDiff(currentRect, in.candidateRect) == 0) {
            return OscillationFilterDecision::Accept;
        }

        const double iou = iou64(currentRect, in.candidateRect);
        const double containment = minContainment64(currentRect, in.candidateRect);

        // 无重叠 / 低重合的独立兄弟区域 -> 0 延迟立刻瞬切
        if (iou <= kOscillationSiblingDisjointIoU &&
            containment < kOscillationNestedContainmentThreshold) {
            return OscillationFilterDecision::Accept;
        }

        const double elapsedMs = (in.nowMs >= lastSwitchMs) ? (in.nowMs - lastSwitchMs) : 0.0;
        const bool withinGuardWindow = (lastSwitchMs > 0.0 && elapsedMs < kOscillationGuardWindowMs);

        // 规则 A：A -> B -> A 往返振荡抑制（短窗口内跳回刚离开的重叠父/子框）
        if (withinGuardWindow && hasPrev) {
            const bool returnsToPrev =
                iou64(in.candidateRect, prevRect) >= kOscillationPrevMatchIoU ||
                maxEdgeDiff(in.candidateRect, prevRect) <= 4;
            const bool prevOverlappedCur =
                iou64(currentRect, prevRect) >= 0.45 ||
                minContainment64(currentRect, prevRect) >= kOscillationNestedContainmentThreshold;
            if (returnsToPrev && prevOverlappedCur) {
                return OscillationFilterDecision::HoldCurrent;
            }
        }

        // 规则 B：近乎重合的叠层（如视频封面图 vs 悬浮预览/播放遮罩，IoU > 0.85），
        // 且光标仍落在当前框内并在窄边界迟滞带内微移 -> 保持稳定框不跳闪
        const float scale = std::clamp(in.dpiScale > 0.0f ? in.dpiScale : 1.0f, 1.0f, 5.0f);
        const double marginPx = static_cast<double>(kOscillationBoundaryMarginDip * scale);
        if (iou > kOscillationNearCoincidentIoU) {
            const bool smallMove =
                lastSwitchScreenPt.x != INT_MIN &&
                std::hypot(static_cast<double>(in.cursorScreenPt.x - lastSwitchScreenPt.x),
                           static_cast<double>(in.cursorScreenPt.y - lastSwitchScreenPt.y)) <= marginPx;
            const bool insideBoth = (PtInRect(&in.candidateRect, in.cursorClientPt) != FALSE);
            if (withinGuardWindow || smallMove || insideBoth) {
                return OscillationFilterDecision::HoldCurrent;
            }
        }

        // 规则 C：强包含嵌套层（卡片容器 <-> 封面/遮罩/角标）在短窗口内连续跳变 -> 保持当前框防闪
        if (withinGuardWindow && containment >= kOscillationNestedContainmentThreshold) {
            return OscillationFilterDecision::HoldCurrent;
        }

        return OscillationFilterDecision::Accept;
    }

    void recordCommit(std::uintptr_t topHwndKey,
                      const RECT& committedRect,
                      POINT screenPt,
                      double nowMs,
                      bool resetHistory = false,
                      bool isWindowFrameEdgeSnap = false) noexcept {
        using namespace oscillation_detail;
        if (resetHistory || !hasCurrent || topHwndKey != lastTopHwndKey) {
            hasPrev = false;
            prevRect = {};
        } else if (maxEdgeDiff(currentRect, committedRect) > 2) {
            prevRect = currentRect;
            hasPrev = true;
        }
        currentRect = committedRect;
        hasCurrent = (rectArea64(committedRect) > 0);
        lastTopHwndKey = topHwndKey;
        lastSwitchMs = nowMs;
        lastSwitchScreenPt = screenPt;
        lastCommitWasWindowFrameEdgeSnap = isWindowFrameEdgeSnap;
    }
};

}  // namespace tools3000::capture

#endif  // TOOLS3000_CAPTURE_CAPTUREDETECTIONMOTION_H

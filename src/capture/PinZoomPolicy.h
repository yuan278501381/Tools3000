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

#if defined(_WIN32)
#ifndef NOMINMAX
#define NOMINMAX
#endif
#ifndef WIN32_LEAN_AND_MEAN
#define WIN32_LEAN_AND_MEAN
#endif
#include <windows.h>
#endif

namespace tools3000::capture {

namespace PinZoomPolicy {

inline constexpr double kMinScale = 0.10;
inline constexpr double kMaxScale = 5.0;
inline constexpr double kNormalWheelStepBase = 1.10;
inline constexpr double kFineZoomStepPercent = 0.01;
inline constexpr double kSnapTo100Threshold = 0.004;
inline constexpr int kStandardWheelDelta = 120;
inline constexpr uint64_t kWheelAccumResetMs = 250u;
inline constexpr int kFineSubNotchThreshold = 60;
inline constexpr uint64_t kDirectAnchorSessionMs = 400u;
inline constexpr double kDirectAnchorMoveTolerancePx = 2.0;
inline constexpr uint16_t kAltMenuSuppressMaskVk = 0xE8u;
inline constexpr uintptr_t kInternalKeyboardExtraTag = 0x54334B42u; // "T3KB"

inline constexpr float kMinOpacity = 0.10f;
inline constexpr float kMaxOpacity = 1.0f;
inline constexpr float kNormalOpacityStep = 0.05f;
inline constexpr float kFineOpacityStep = 0.01f;

inline constexpr float kHudFullDetailMinWidthDip = 188.0f;
inline constexpr float kHudPrefixMinWidthDip = 96.0f;

/// 贴图缩放与折叠收起锚点模式（唯一配置键 /capture/pinZoomAnchorMode，默认值 "cursor"）
enum class PinZoomAnchorMode : uint8_t {
    Cursor = 0,   ///< 跟随光标位置（默认）：光标在图内锚定光标，图外优雅退化至贴图几何中心
    Center = 1,   ///< 贴图中心：始终以贴图几何中心对称缩放与原地收起
    TopLeft = 2,  ///< 左上角：始终锁定贴图左上角坐标不漂移
};

/// 将配置字符串解析为锚点模式枚举（空串或非法值统一回退为默认 Cursor）
[[nodiscard]] constexpr PinZoomAnchorMode parsePinZoomAnchorMode(std::string_view value) noexcept {
    if (value == "center") return PinZoomAnchorMode::Center;
    if (value == "top_left") return PinZoomAnchorMode::TopLeft;
    return PinZoomAnchorMode::Cursor;
}

/// 将锚点模式枚举序列化为持久化配置字符串（SSOT）
[[nodiscard]] constexpr const char* pinZoomAnchorModeToString(PinZoomAnchorMode mode) noexcept {
    switch (mode) {
        case PinZoomAnchorMode::Center: return "center";
        case PinZoomAnchorMode::TopLeft: return "top_left";
        case PinZoomAnchorMode::Cursor:
        default: return "cursor";
    }
}

struct PinWheelModifiers {
    bool ctrl = false;
    bool shift = false;
    bool alt = false;
};

/// 合并 WM_MOUSEWHEEL wParam 修饰位与全局异步物理键态。
/// 悬停非焦点贴图滚轮时，线程局部 GetKeyState(VK_MENU) 因未收到 WM_SYSKEYDOWN 恒为 0，
/// 必须叠加跨进程物理键态 GetAsyncKeyState(VK_MENU / VK_LMENU / VK_RMENU) (#393)。
[[nodiscard]] constexpr PinWheelModifiers resolvePinWheelModifiers(
    bool mkCtrl,
    bool mkShift,
    bool asyncCtrl,
    bool asyncShift,
    bool asyncAlt) noexcept {
    return PinWheelModifiers{
        mkCtrl || asyncCtrl,
        mkShift || asyncShift,
        asyncAlt
    };
}

/// 精细微调轨（Alt + 滚轮）走零舞台直通原地即时落位路径，
/// 避免 1% 微调启停全屏硬件舞台引发的边框/阴影/备注条闪灭与 100ms 阻尼延迟；
/// 普通 10% 大幅滚轮保持 120Hz 硬件舞台。
[[nodiscard]] constexpr bool shouldUseDirectFineZoomPath(bool fineMode) noexcept {
    return fineMode;
}

#if defined(_WIN32)
[[nodiscard]] inline PinWheelModifiers queryAsyncPinWheelModifiers(WPARAM wParam) noexcept {
    const WORD keys = LOWORD(wParam);
    const bool mkCtrl = (keys & MK_CONTROL) != 0;
    const bool mkShift = (keys & MK_SHIFT) != 0;
    const bool asyncCtrl =
        ((GetAsyncKeyState(VK_CONTROL) & 0x8000) != 0) ||
        ((GetAsyncKeyState(VK_LCONTROL) & 0x8000) != 0) ||
        ((GetAsyncKeyState(VK_RCONTROL) & 0x8000) != 0);
    const bool asyncShift =
        ((GetAsyncKeyState(VK_SHIFT) & 0x8000) != 0) ||
        ((GetAsyncKeyState(VK_LSHIFT) & 0x8000) != 0) ||
        ((GetAsyncKeyState(VK_RSHIFT) & 0x8000) != 0);
    const bool asyncAlt =
        ((GetAsyncKeyState(VK_MENU) & 0x8000) != 0) ||
        ((GetAsyncKeyState(VK_LMENU) & 0x8000) != 0) ||
        ((GetAsyncKeyState(VK_RMENU) & 0x8000) != 0);
    return resolvePinWheelModifiers(mkCtrl, mkShift, asyncCtrl, asyncShift, asyncAlt);
}

/// 在消费 Alt + 滚轮后向系统注入无害未分配虚键 0xE8 (Down + Up) 脉冲，
/// 携带内部签名 "T3KB"（被本进程 KeyboardHook 与按键回显 100% 忽略），
/// 彻底阻断松开 Alt 时误触发前台窗口（Chrome / VS Code / Explorer / WinUI3）菜单栏与 KeyTips。
inline void emitAltMenuNeutralizePulse() noexcept {
    INPUT inputs[2]{};
    inputs[0].type = INPUT_KEYBOARD;
    inputs[0].ki.wVk = kAltMenuSuppressMaskVk;
    inputs[0].ki.dwFlags = 0;
    inputs[0].ki.dwExtraInfo = static_cast<ULONG_PTR>(kInternalKeyboardExtraTag);
    inputs[1].type = INPUT_KEYBOARD;
    inputs[1].ki.wVk = kAltMenuSuppressMaskVk;
    inputs[1].ki.dwFlags = KEYEVENTF_KEYUP;
    inputs[1].ki.dwExtraInfo = static_cast<ULONG_PTR>(kInternalKeyboardExtraTag);
    (void)SendInput(2, inputs, sizeof(INPUT));
}
#endif

/// 每窗滚轮亚刻度累积器：
/// - 机械滚轮满格 (|rawDelta| >= 120) 直接透传，保证每格精准 ±1%；
/// - 精密触控板/无极滚轮 (0 < |rawDelta| < 120) 精细模式下满 60 吐出 ±120（±1%），
///   超时 250ms、反向或切换粗/细模式自动清零，无死区无过冲。
struct PinWheelAccumulator {
    int pendingDelta = 0;
    uint64_t lastTickMs = 0;
    bool lastFineMode = false;

    void reset() noexcept {
        pendingDelta = 0;
        lastTickMs = 0;
    }

    [[nodiscard]] int consume(int rawDelta, uint64_t nowTickMs, bool fineMode) noexcept {
        if (rawDelta == 0) {
            return 0;
        }
        const bool timedOut =
            (lastTickMs != 0 && nowTickMs >= lastTickMs && (nowTickMs - lastTickMs) > kWheelAccumResetMs);
        const bool modeChanged = (pendingDelta != 0 && fineMode != lastFineMode);
        const bool reversed = (pendingDelta != 0 && ((pendingDelta > 0) != (rawDelta > 0)));
        if (timedOut || modeChanged || reversed) {
            pendingDelta = 0;
        }
        lastTickMs = nowTickMs;
        lastFineMode = fineMode;

        if (std::abs(rawDelta) >= kStandardWheelDelta) {
            pendingDelta = 0;
            return rawDelta;
        }
        if (!fineMode) {
            pendingDelta = 0;
            return rawDelta;
        }

        pendingDelta += rawDelta;
        const int steps = pendingDelta / kFineSubNotchThreshold;
        if (steps == 0) {
            return 0;
        }
        pendingDelta -= steps * kFineSubNotchThreshold;
        return steps * kStandardWheelDelta;
    }
};

struct PinDirectZoomRect {
    int left = 0;
    int top = 0;
    int width = 1;
    int height = 1;
};

struct PinResolvedAnchor {
    double anchorX = 0.0;
    double anchorY = 0.0;
    double relX = 0.5;
    double relY = 0.5;
    bool reusedSession = false;
};

struct PinScaledOrigin {
    int left = 0;
    int top = 0;
};

/// 根据锚点模式与当前窗口浮点矩形、光标位置，计算缩放锚点 (anchorX, anchorY, relX, relY)：
/// - Cursor：若 hasCursorPt 且光标落在 [curLeft, curLeft + curW] x [curTop, curTop + curH] 内，
///           以光标为锚点；否则优雅退化为贴图几何中心；
/// - Center：始终返回贴图几何中心 (curLeft + curW*0.5, curTop + curH*0.5, 0.5, 0.5)；
/// - TopLeft：始终返回左上角 (curLeft, curTop, 0.0, 0.0)。
[[nodiscard]] constexpr PinResolvedAnchor computeZoomAnchorForMode(
    PinZoomAnchorMode mode,
    double curLeft,
    double curTop,
    double curW,
    double curH,
    double cursorX,
    double cursorY,
    bool hasCursorPt) noexcept {
    const double safeW = (curW > 1.0) ? curW : 1.0;
    const double safeH = (curH > 1.0) ? curH : 1.0;
    switch (mode) {
        case PinZoomAnchorMode::TopLeft:
            return PinResolvedAnchor{curLeft, curTop, 0.0, 0.0, false};
        case PinZoomAnchorMode::Center:
            return PinResolvedAnchor{
                curLeft + safeW * 0.5,
                curTop + safeH * 0.5,
                0.5,
                0.5,
                false};
        case PinZoomAnchorMode::Cursor:
        default:
            if (hasCursorPt &&
                cursorX >= curLeft && cursorX <= curLeft + safeW &&
                cursorY >= curTop && cursorY <= curTop + safeH) {
                return PinResolvedAnchor{
                    cursorX,
                    cursorY,
                    (cursorX - curLeft) / safeW,
                    (cursorY - curTop) / safeH,
                    false};
            }
            return PinResolvedAnchor{
                curLeft + safeW * 0.5,
                curTop + safeH * 0.5,
                0.5,
                0.5,
                false};
    }
}

/// 计算单步离散缩放（setScale：快捷键 +/-/0、右键比例、中键复位等）的新窗口左上角坐标，
/// 并依据可选显示器工作区安全钳制，防止放大或复位飞出屏幕外（兼容多屏负坐标与超大缩放）。
[[nodiscard]] inline PinScaledOrigin computeScaledWindowOriginForMode(
    PinZoomAnchorMode mode,
    const PinDirectZoomRect& currentWinRect,
    int newWidth,
    int newHeight,
    double cursorX,
    double cursorY,
    bool hasCursorPt,
    const PinDirectZoomRect* workArea = nullptr) noexcept {
    const int safeNewW = (std::max)(1, newWidth);
    const int safeNewH = (std::max)(1, newHeight);
    const double curLeft = static_cast<double>(currentWinRect.left);
    const double curTop = static_cast<double>(currentWinRect.top);
    const double curW = (std::max)(1.0, static_cast<double>(currentWinRect.width));
    const double curH = (std::max)(1.0, static_cast<double>(currentWinRect.height));

    const PinResolvedAnchor anchor = computeZoomAnchorForMode(
        mode, curLeft, curTop, curW, curH, cursorX, cursorY, hasCursorPt);

    int newLeft = static_cast<int>(std::llround(anchor.anchorX - static_cast<double>(safeNewW) * anchor.relX));
    int newTop = static_cast<int>(std::llround(anchor.anchorY - static_cast<double>(safeNewH) * anchor.relY));

    if (workArea != nullptr && workArea->width > 0 && workArea->height > 0) {
        const int workLeft = workArea->left;
        const int workTop = workArea->top;
        const int workRight = workArea->left + workArea->width;
        const int workBottom = workArea->top + workArea->height;

        if (workArea->width >= safeNewW) {
            newLeft = std::clamp(newLeft, workLeft, workRight - safeNewW);
        } else {
            // 放大后宽于当前屏幕：保持锚点静止不跳动，仅防止整窗飞出可视工作区外
            const int minVisX = (std::min)(64, (std::max)(1, workArea->width / 4));
            newLeft = std::clamp(newLeft, workLeft + minVisX - safeNewW, workRight - minVisX);
        }

        if (workArea->height >= safeNewH) {
            newTop = std::clamp(newTop, workTop, workBottom - safeNewH);
        } else {
            const int minVisY = (std::min)(64, (std::max)(1, workArea->height / 4));
            newTop = std::clamp(newTop, workTop + minVisY - safeNewH, workBottom - minVisY);
        }
    }

    return PinScaledOrigin{newLeft, newTop};
}

/// 直通微调浮点锚点会话：
/// 400ms 内、同锚点模式且窗口未被拖拽/外部移动期间（Cursor 模式下光标移动 <= 2px），
/// 持续复用原始浮点 (anchorX, anchorY, relX, relY)，消除连续 1% 缩放因整型坐标逐帧取整累积引发的像素漂移。
struct PinZoomAnchorSession {
    bool active = false;
    uint64_t lastTickMs = 0;
    PinZoomAnchorMode lastMode = PinZoomAnchorMode::Cursor;
    double anchorX = 0.0;
    double anchorY = 0.0;
    double relX = 0.5;
    double relY = 0.5;
    PinDirectZoomRect lastAppliedRect{};
    bool hasLastAppliedRect = false;

    void reset() noexcept {
        active = false;
        lastTickMs = 0;
        hasLastAppliedRect = false;
    }

    [[nodiscard]] PinResolvedAnchor resolve(
        const PinDirectZoomRect& currentWinRect,
        double cursorX,
        double cursorY,
        bool hasCursorPt,
        uint64_t nowTickMs,
        PinZoomAnchorMode mode = PinZoomAnchorMode::Cursor) noexcept {
        const double curLeft = static_cast<double>(currentWinRect.left);
        const double curTop = static_cast<double>(currentWinRect.top);
        const double curW = (std::max)(1.0, static_cast<double>(currentWinRect.width));
        const double curH = (std::max)(1.0, static_cast<double>(currentWinRect.height));

        const bool sameMode = (lastMode == mode);
        const bool withinTime =
            active && sameMode && (nowTickMs >= lastTickMs) && ((nowTickMs - lastTickMs) <= kDirectAnchorSessionMs);
        const bool rectUnchanged =
            !hasLastAppliedRect ||
            (currentWinRect.left == lastAppliedRect.left &&
             currentWinRect.top == lastAppliedRect.top &&
             currentWinRect.width == lastAppliedRect.width &&
             currentWinRect.height == lastAppliedRect.height);
        const bool cursorStable =
            (mode != PinZoomAnchorMode::Cursor) ||
            !hasCursorPt ||
            (std::abs(cursorX - anchorX) <= kDirectAnchorMoveTolerancePx &&
             std::abs(cursorY - anchorY) <= kDirectAnchorMoveTolerancePx);

        if (withinTime && rectUnchanged && cursorStable) {
            lastTickMs = nowTickMs;
            return PinResolvedAnchor{anchorX, anchorY, relX, relY, true};
        }

        const PinResolvedAnchor fresh = computeZoomAnchorForMode(
            mode, curLeft, curTop, curW, curH, cursorX, cursorY, hasCursorPt);
        anchorX = fresh.anchorX;
        anchorY = fresh.anchorY;
        relX = fresh.relX;
        relY = fresh.relY;
        lastMode = mode;
        active = true;
        lastTickMs = nowTickMs;
        hasLastAppliedRect = false;
        return PinResolvedAnchor{anchorX, anchorY, relX, relY, false};
    }

    void recordAppliedRect(int left, int top, int width, int height) noexcept {
        lastAppliedRect = PinDirectZoomRect{left, top, width, height};
        hasLastAppliedRect = true;
    }
};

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
            // float32 在 100%~500% 处的 ULP*100 可达 ~4.8e-5（如 1.02f*100 = 101.999998），
            // 必须使用 1e-3 容差（>20x float32 噪底且远小于 1% 步长），杜绝任何整数百分比处原地死锁 (#393)
            constexpr double kFloatPctEps = 1e-3;
            const int stepCount = static_cast<int>(std::llround(roundedNotches));
            int nextPct = 100;
            if (stepCount > 0) {
                nextPct = static_cast<int>(std::floor(clampedCurrent * 100.0 + kFloatPctEps)) + stepCount;
            } else {
                nextPct = static_cast<int>(std::ceil(clampedCurrent * 100.0 - kFloatPctEps)) + stepCount;
            }
            rawTarget = static_cast<double>(nextPct) / 100.0;
        } else {
            const double effectiveStep = (std::max)(kFineZoomStepPercent, minPixelStep);
            rawTarget = clampedCurrent + effectiveStep * notches;
        }
    } else {
        rawTarget = clampedCurrent * std::pow(kNormalWheelStepBase, notches);
    }

    // 100% 原始尺寸磁吸回正：仅在普通 10% 粗缩放跨越 1.0 时吸附一次；
    // 精细模式 (±1%) 本身按整数百分比步进天然经过 100%，取消冗余磁吸消除粘滞感 (#393)
    if (!fineAltMode) {
        const bool crossedUpTo100 =
            (clampedCurrent < 1.0 - kSnapTo100Threshold) && (rawTarget >= 1.0 - 1e-6);
        const bool crossedDownTo100 =
            (clampedCurrent > 1.0 + kSnapTo100Threshold) && (rawTarget <= 1.0 + 1e-6);
        if (crossedUpTo100 || crossedDownTo100) {
            rawTarget = 1.0;
            result.snappedTo100 = true;
        }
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

using PinZoomPolicy::PinZoomAnchorMode;
using PinZoomPolicy::parsePinZoomAnchorMode;
using PinZoomPolicy::pinZoomAnchorModeToString;
using PinZoomPolicy::computeZoomAnchorForMode;
using PinZoomPolicy::computeScaledWindowOriginForMode;

} // namespace tools3000::capture

#endif // TOOLS3000_CAPTURE_PINZOOMPOLICY_H

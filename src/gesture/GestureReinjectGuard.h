#pragma once
// ─────────────────────────────────────────────────────────────────────────────
// GestureReinjectGuard — 手势左键态自愈 (#332) 与 SendInput 拦截自愈熔断 (#331)
//
// 高内聚纯策略与非阻塞诊断组件：
//   1. 左键过期锚点自愈判定 (shouldClearStaleLeftHold) 与摇杆未消费输入守恒判定
//      (shouldReinjectSuppressedRockerMiss)，彻底消灭 #332 右键/手势永久黑洞；
//   2. SendInput 补发失败 15 秒滑动窗口连续熔断守卫 (ReinjectFailureGuard) 与
//      60 秒 Toast 防刷屏冷却，彻底化解 #331 安全驱动拦截导致的右键瘫痪；
//   3. 非阻塞光标窗口诊断 (formatCursorWindowDiagnostics) 与特殊系统目标
//      (任务栏 / 桌面) 0ms 直通策略收敛。
// ─────────────────────────────────────────────────────────────────────────────

#ifndef TOOLS3000_GESTURE_GESTUREREINJECTGUARD_H
#define TOOLS3000_GESTURE_GESTUREREINJECTGUARD_H

#include <windows.h>
#include "gesture/GestureInputPolicy.h"
#include "gesture/GestureProfile.h"
#include "core/utils/WinUtils.h"

#include <array>
#include <cstdint>
#include <cstdio>
#include <mutex>
#include <optional>
#include <string>
#include <string_view>
#include <unordered_map>

namespace tools3000::gesture {

/// 将手势触发按下事件映射为对应的 GestureTriggerMask 单键位（非可熔断触发键返回 None）
inline constexpr uint32_t triggerMaskBitForEvent(MouseEventType type) noexcept {
    switch (type) {
        case MouseEventType::RightDown:  return GestureTriggerMask::Right;
        case MouseEventType::MiddleDown: return GestureTriggerMask::Middle;
        case MouseEventType::X1Down:     return GestureTriggerMask::X1;
        case MouseEventType::X2Down:     return GestureTriggerMask::X2;
        default:                         return GestureTriggerMask::None;
    }
}

/// #332 纯策略判定：当引擎侧仍认为左键按住，但事件包携带钩子侧权威快照表明左键已抬起时，
/// 立即清理过期左键锚点态，防止后续右键被误判为左键摇杆而永久黑洞。
inline constexpr bool shouldClearStaleLeftHold(
    bool engineLeftHoldActive,
    bool hasLeftHoldTruth,
    bool leftHoldTruth) noexcept {
    return engineLeftHoldActive && hasLeftHoldTruth && !leftHoldTruth;
}

/// #332 输入守恒兜底纯策略判定：若某次按键按下已在底层钩子中被吞没，但左键摇杆分支未消费该事件，
/// 必须立即清理配对抬起吞噬位并补发原生点击，绝不允许被吞按键无声消失。
inline constexpr bool shouldReinjectSuppressedRockerMiss(
    bool downWasSuppressed,
    bool rockerConsumed) noexcept {
    return downWasSuppressed && !rockerConsumed;
}

/// SendInput 补发失败记录结果
struct ReinjectFailureOutcome {
    uint32_t consecutiveFailures = 0;
    bool trippedNow = false;
    bool shouldNotifyToast = false;
    uint32_t trippedMask = 0;
};

/// #331 线程安全 SendInput 补发拦截熔断守卫：
/// 同一触发键在 15s 滑窗内连续失败 >= 2 次时自动置位该键熔断掩码（切回 0ms 原生直通），
/// 并在 60s 冷却期内至多触发一次全局提示 Toast，防止安全软件/反作弊驱动静默拦截导致点击彻底失效。
class ReinjectFailureGuard {
public:
    static constexpr uint64_t kFailureWindowMs = 15000;
    static constexpr uint32_t kTripThreshold = 2;
    static constexpr uint64_t kToastCooldownMs = 60000;

    void recordSuccess(MouseEventType trigger) noexcept {
        const int idx = slotIndexForEvent(trigger);
        if (idx < 0) return;
        std::lock_guard lock(m_mutex);
        m_slots[static_cast<size_t>(idx)] = ButtonFailureState{};
    }

    ReinjectFailureOutcome recordFailure(MouseEventType trigger, uint64_t nowMs) noexcept {
        ReinjectFailureOutcome out{};
        const int idx = slotIndexForEvent(trigger);
        const uint32_t bit = triggerMaskBitForEvent(trigger);
        std::lock_guard lock(m_mutex);
        if (idx < 0 || bit == GestureTriggerMask::None) {
            out.trippedMask = m_trippedMask;
            return out;
        }

        auto& slot = m_slots[static_cast<size_t>(idx)];
        const bool withinWindow =
            slot.consecutiveFailures > 0 &&
            nowMs >= slot.lastFailureTickMs &&
            (nowMs - slot.lastFailureTickMs) <= kFailureWindowMs;
        slot.consecutiveFailures = withinWindow ? (slot.consecutiveFailures + 1) : 1;
        slot.lastFailureTickMs = nowMs;

        out.consecutiveFailures = slot.consecutiveFailures;
        if (slot.consecutiveFailures >= kTripThreshold) {
            const bool wasTripped = (m_trippedMask & bit) != 0;
            m_trippedMask |= bit;
            out.trippedNow = !wasTripped;
            if (out.trippedNow) {
                const bool cooldownElapsed =
                    !m_hasNotifiedToast ||
                    nowMs < m_lastToastTickMs ||
                    (nowMs - m_lastToastTickMs) >= kToastCooldownMs;
                if (cooldownElapsed) {
                    out.shouldNotifyToast = true;
                    m_hasNotifiedToast = true;
                    m_lastToastTickMs = nowMs;
                }
            }
        }
        out.trippedMask = m_trippedMask;
        return out;
    }

    void clearAll() noexcept {
        std::lock_guard lock(m_mutex);
        m_slots = {};
        m_trippedMask = 0;
    }

    uint32_t trippedButtonMask() const noexcept {
        std::lock_guard lock(m_mutex);
        return m_trippedMask;
    }

private:
    struct ButtonFailureState {
        uint32_t consecutiveFailures = 0;
        uint64_t lastFailureTickMs = 0;
    };

    static constexpr int slotIndexForEvent(MouseEventType trigger) noexcept {
        switch (trigger) {
            case MouseEventType::RightDown:  return 0;
            case MouseEventType::MiddleDown: return 1;
            case MouseEventType::X1Down:     return 2;
            case MouseEventType::X2Down:     return 3;
            default:                         return -1;
        }
    }

    mutable std::mutex m_mutex;
    std::array<ButtonFailureState, 4> m_slots{};
    uint32_t m_trippedMask = 0;
    uint64_t m_lastToastTickMs = 0;
    bool m_hasNotifiedToast = false;
};

/// 将任意 UTF-8 标识清洗为单行纯 ASCII 诊断片段（防控制字符与非 ASCII 污染英文日志）
inline std::string sanitizeAsciiDiagToken(std::string_view raw, size_t maxLen = 64) {
    if (raw.empty()) return "none";
    std::string out;
    out.reserve((std::min)(raw.size(), maxLen));
    for (unsigned char ch : raw) {
        if (out.size() >= maxLen) break;
        if (ch >= 0x21 && ch <= 0x7E) {
            out.push_back(static_cast<char>(ch));
        } else if (ch == ' ') {
            out.push_back('_');
        } else {
            out.push_back('?');
        }
    }
    return out.empty() ? std::string("none") : out;
}

/// #331 非阻塞光标窗口诊断：使用 WindowFromPoint -> GA_ROOT 采集 hwnd/class/exe/elevated（绝不跨进程 SendMessage）
inline std::string formatCursorWindowDiagnostics(POINT pt) {
    HWND hit = WindowFromPoint(pt);
    HWND root = (hit && IsWindow(hit)) ? GetAncestor(hit, GA_ROOT) : nullptr;
    if (!root || !IsWindow(root)) {
        root = (hit && IsWindow(hit)) ? hit : nullptr;
    }

    std::string clsAscii = "none";
    std::string exeAscii = "none";
    const char* elevatedStr = "0";
    if (root) {
        wchar_t clsBuf[128]{};
        if (GetClassNameW(root, clsBuf, static_cast<int>(std::size(clsBuf))) > 0) {
            clsAscii = sanitizeAsciiDiagToken(tools3000::core::WinUtils::wstringToUtf8(clsBuf));
        }
        exeAscii = sanitizeAsciiDiagToken(tools3000::core::WinUtils::getProcessNameFromWindow(root));
        const auto access = tools3000::core::WinUtils::queryWindowProcessAccess(root);
        if (access.tokenQueryOk) {
            elevatedStr = access.tokenElevated ? "1" : "0";
        } else if (access.queryLimitedOk) {
            elevatedStr = "denied";
        } else {
            elevatedStr = "unknown";
        }
    }

    char headBuf[96]{};
    std::snprintf(headBuf, sizeof(headBuf), "pt=(%ld,%ld) hwnd=0x%llX",
                  pt.x, pt.y, static_cast<unsigned long long>(reinterpret_cast<uintptr_t>(root)));
    std::string out(headBuf);
    out += " class=";
    out += clsAscii;
    out += " exe=";
    out += exeAscii;
    out += " elevated=";
    out += elevatedStr;
    return out;
}

/// 构造补发原生点击所需的成对 [DOWN, UP] INPUT 载荷与中文按键名（复用同一事实源，消除重复分支）
inline bool buildReinjectMouseInputs(
    MouseEventType trigger,
    std::array<INPUT, 2>& outInputs,
    const char*& outBtnName) noexcept {
    outInputs = {};
    outInputs[0].type = INPUT_MOUSE;
    outInputs[0].mi.dwExtraInfo = kSelfReinjectMouseExtraInfo;
    outInputs[1].type = INPUT_MOUSE;
    outInputs[1].mi.dwExtraInfo = kSelfReinjectMouseExtraInfo;
    if (trigger == MouseEventType::RightDown) {
        outInputs[0].mi.dwFlags = MOUSEEVENTF_RIGHTDOWN;
        outInputs[1].mi.dwFlags = MOUSEEVENTF_RIGHTUP;
        outBtnName = "右";
        return true;
    }
    if (trigger == MouseEventType::MiddleDown) {
        outInputs[0].mi.dwFlags = MOUSEEVENTF_MIDDLEDOWN;
        outInputs[1].mi.dwFlags = MOUSEEVENTF_MIDDLEUP;
        outBtnName = "中";
        return true;
    }
    if (trigger == MouseEventType::X1Down) {
        outInputs[0].mi.dwFlags = MOUSEEVENTF_XDOWN;
        outInputs[0].mi.mouseData = XBUTTON1;
        outInputs[1].mi.dwFlags = MOUSEEVENTF_XUP;
        outInputs[1].mi.mouseData = XBUTTON1;
        outBtnName = "侧键1";
        return true;
    }
    if (trigger == MouseEventType::X2Down) {
        outInputs[0].mi.dwFlags = MOUSEEVENTF_XDOWN;
        outInputs[0].mi.mouseData = XBUTTON2;
        outInputs[1].mi.dwFlags = MOUSEEVENTF_XUP;
        outInputs[1].mi.mouseData = XBUTTON2;
        outBtnName = "侧键2";
        return true;
    }
    outBtnName = "";
    return false;
}

/// 特殊系统目标（任务栏 / 桌面）0ms 直通状态快照
struct SpecialTargetBypassState {
    bool right = false;
    bool middle = false;
    bool all = false;

    constexpr uint8_t encoded() const noexcept {
        return static_cast<uint8_t>((right ? 1u : 0u) | (middle ? 2u : 0u) | (all ? 4u : 0u));
    }
};

/// 统一计算任务栏 / 桌面特殊目标的 0ms 直通掩码（融合 ScopeRules、旧版 /gesture/exceptions 与专属 Profile 开关）
inline SpecialTargetBypassState resolveSpecialTargetBypass(
    const std::optional<std::string>& scopeEvaluated,
    const nlohmann::json& exceptions,
    std::string_view classA,
    std::string_view classB,
    const std::unordered_map<std::string, GestureProfile>& profiles,
    std::string_view defaultSpecialProfile,
    bool missingProfileDisablesRight) {
    SpecialTargetBypassState out{};
    if (!scopeEvaluated.has_value()) {
        out.all = out.right = out.middle = true;
        return out;
    }
    if (exceptions.is_array()) {
        for (const auto& rule : exceptions) {
            if (!rule.is_object()) continue;
            const std::string ruleType = rule.value("type", "");
            const std::string ruleValue = rule.value("value", "");
            if (ruleType == "process" &&
                tools3000::core::WinUtils::toLower(ruleValue) == "explorer.exe") {
                out.all = out.right = out.middle = true;
                return out;
            }
            if (ruleType == "class" && (ruleValue == classA || ruleValue == classB)) {
                out.all = out.right = out.middle = true;
                return out;
            }
        }
    }

    const auto itDef = profiles.find("default");
    const GestureProfile* defaultProf = (itDef != profiles.end()) ? &itDef->second : nullptr;
    const std::string targetName = scopeEvaluated->empty()
        ? std::string(defaultSpecialProfile) : *scopeEvaluated;
    const auto itTarget = profiles.find(targetName);
    const GestureProfile* targetProf = (itTarget != profiles.end()) ? &itTarget->second : nullptr;

    auto isTriggerDisabled = [&](const std::string& key, bool missingDisables) -> bool {
        if (!targetProf) {
            return missingDisables ||
                   (defaultProf && defaultProf->getTriggerState(key) == TriggerModeState::Disabled);
        }
        const TriggerModeState state = targetProf->getTriggerState(key);
        if (state == TriggerModeState::Disabled) return true;
        if (state == TriggerModeState::Enabled) return false;
        return defaultProf && defaultProf->getTriggerState(key) == TriggerModeState::Disabled;
    };

    out.right = isTriggerDisabled("right", missingProfileDisablesRight);
    out.middle = isTriggerDisabled("middle", false);
    return out;
}

}  // namespace tools3000::gesture

#endif  // TOOLS3000_GESTURE_GESTUREREINJECTGUARD_H

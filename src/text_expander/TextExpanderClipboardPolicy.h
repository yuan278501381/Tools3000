#pragma once
// -----------------------------------------------------------------------------
// TextExpanderClipboardPolicy.h -- 文本扩展器剪贴板握手与异步还原纯算法策略 (SSOT)
//
// 零 Win32 依赖，100% 确定性纯函数与状态机调度元数据，供 TextExpanderManager 与单元测试共用。
// -----------------------------------------------------------------------------

#ifndef TOOLS3000_TEXT_EXPANDER_CLIPBOARD_POLICY_H
#define TOOLS3000_TEXT_EXPANDER_CLIPBOARD_POLICY_H

#include <cstddef>
#include <cstdint>
#include <string>
#include <utility>

namespace tools3000::text_expander {

/// 退格落地自适应延时参数（给足目标控件消化连续退格的时间）
inline constexpr uint32_t kPostBackspaceBaseDelayMs = 24u;
inline constexpr uint32_t kPostBackspacePerCharDelayMs = 4u;
inline constexpr uint32_t kPostBackspaceMaxDelayMs = 72u;

/// 粘贴快捷键分批发送每阶段间隔（降低极端重负载下修饰键与主键消息合并吞键概率）
inline constexpr uint32_t kPasteKeyStageDelayMs = 6u;

/// 剪贴板消费回执与异步还原守护窗口参数
/// - kMinRestoreFloorAfterPasteMs: 发完 Ctrl+V 后无论是否提前收到回执，至少守护 450ms，
///   彻底防止不遵守隐私标志的第三方剪贴板监控软件提前触发 WM_RENDERFORMAT 导致抢跑还原。
/// - kPostConsumeGraceMs: 收到目标应用 WM_RENDERFORMAT 消费回执后额外留足 220ms 给富文本/Electron/Chromium 异步完成粘贴。
/// - kUnconsumedFallbackRestoreMs: 若极慢应用始终未触发回执，最长耐心守护至 1200ms 兜底还原，绝不永久占用用户剪贴板。
/// - kCursorLeftMaxWaitForConsumeMs: 带 {{cursor}} 光标左移时优先等待消费回执的上限（180ms），
///   之后再追加 kCursorLeftPostConsumeSettleMs (24ms) 落地再发左箭头，防左移早于粘贴完成。
inline constexpr uint64_t kMinRestoreFloorAfterPasteMs = 450u;
inline constexpr uint64_t kPostConsumeGraceMs = 220u;
inline constexpr uint64_t kUnconsumedFallbackRestoreMs = 1200u;
inline constexpr uint32_t kCursorLeftMaxWaitForConsumeMs = 180u;
inline constexpr uint32_t kCursorLeftPostConsumeSettleMs = 24u;

/// 计算退格落地自适应延时（ms）：eraseCount==0 返回 0，否则 clamp(24 + eraseCount * 4, 24, 72)
[[nodiscard]] constexpr uint32_t computePostBackspaceDelayMs(size_t eraseCount) noexcept {
    if (eraseCount == 0u) {
        return 0u;
    }
    constexpr size_t kMaxUsefulCount =
        (kPostBackspaceMaxDelayMs - kPostBackspaceBaseDelayMs) / kPostBackspacePerCharDelayMs;
    if (eraseCount >= kMaxUsefulCount) {
        return kPostBackspaceMaxDelayMs;
    }
    const uint32_t delay =
        kPostBackspaceBaseDelayMs + static_cast<uint32_t>(eraseCount) * kPostBackspacePerCharDelayMs;
    if (delay < kPostBackspaceBaseDelayMs) {
        return kPostBackspaceBaseDelayMs;
    }
    return (delay > kPostBackspaceMaxDelayMs) ? kPostBackspaceMaxDelayMs : delay;
}

/// 计算目标剪贴板还原截止时间戳（ms）：
/// - 未消费：pasteDispatchedMs + 1200ms
/// - 已消费：max(pasteDispatchedMs + 450ms, max(consumedAtMs, pasteDispatchedMs) + 220ms)，
///   且不超过 pasteDispatchedMs + 1200ms + 220ms 硬封顶。
[[nodiscard]] constexpr uint64_t computeTargetRestoreDeadlineMs(
    uint64_t pasteDispatchedMs,
    bool consumed,
    uint64_t consumedAtMs) noexcept {
    if (!consumed) {
        return pasteDispatchedMs + kUnconsumedFallbackRestoreMs;
    }
    const uint64_t effectiveConsumedMs =
        (consumedAtMs < pasteDispatchedMs) ? pasteDispatchedMs : consumedAtMs;
    const uint64_t floorDeadline = pasteDispatchedMs + kMinRestoreFloorAfterPasteMs;
    const uint64_t graceDeadline = effectiveConsumedMs + kPostConsumeGraceMs;
    const uint64_t hardCapDeadline =
        pasteDispatchedMs + kUnconsumedFallbackRestoreMs + kPostConsumeGraceMs;
    const uint64_t candidate = (graceDeadline > floorDeadline) ? graceDeadline : floorDeadline;
    return (candidate < hardCapDeadline) ? candidate : hardCapDeadline;
}

/// 计算距离截止时间还需等待的毫秒数（已到期返回 0）
[[nodiscard]] constexpr uint64_t computeRemainingWaitMs(
    uint64_t nowMs,
    uint64_t deadlineMs) noexcept {
    return (nowMs >= deadlineMs) ? 0u : (deadlineMs - nowMs);
}

/// 异步剪贴板还原撤销/终结原因（纯 ASCII 日志标签来源）
enum class RestoreCancelReason : uint8_t {
    None = 0,
    ExternalClipboardOverwrite = 1,
    NonceMismatchAtRestore = 2,
    WorkerStopping = 3,
    SupersededByNewExpansion = 4,
    RestoreWriteFailed = 5,
};

[[nodiscard]] inline constexpr const char* restoreCancelReasonName(
    RestoreCancelReason reason) noexcept {
    switch (reason) {
        case RestoreCancelReason::None:
            return "none";
        case RestoreCancelReason::ExternalClipboardOverwrite:
            return "external_overwrite";
        case RestoreCancelReason::NonceMismatchAtRestore:
            return "nonce_mismatch";
        case RestoreCancelReason::WorkerStopping:
            return "worker_stopping";
        case RestoreCancelReason::SupersededByNewExpansion:
            return "superseded";
        case RestoreCancelReason::RestoreWriteFailed:
            return "restore_write_failed";
        default:
            return "unknown";
    }
}

/// 挂起还原调度状态机（纯算法、无 Win32 依赖）：
/// 管理单轮或连发多轮短语的消费回执推进、原始快照 S0 继承判定与外部覆盖即时撤销。
struct PendingRestoreSchedule {
    bool active = false;
    std::string ruleId;
    uint64_t nonce = 0;
    uint64_t pasteDispatchedMs = 0;
    bool consumedByTarget = false;
    uint64_t consumedAtMs = 0;
    uint64_t targetRestoreDeadlineMs = 0;
    bool hasInheritedOriginalSnapshot = false;

    /// 判定连发新短语时是否应直接继承已挂起的最原始用户剪贴板快照 S0
    [[nodiscard]] static constexpr bool shouldInheritOriginalSnapshot(
        bool hasActivePending,
        bool previousNonceStillOnClipboard) noexcept {
        return hasActivePending && previousNonceStillOnClipboard;
    }

    /// 武装或刷新一轮挂起还原调度
    void arm(std::string nextRuleId,
             uint64_t nextNonce,
             uint64_t nowMs,
             bool alreadyConsumed,
             uint64_t alreadyConsumedAtMs,
             bool inheritedOriginalSnapshot) {
        active = true;
        ruleId = std::move(nextRuleId);
        nonce = nextNonce;
        pasteDispatchedMs = nowMs;
        consumedByTarget = alreadyConsumed;
        consumedAtMs = alreadyConsumed ? alreadyConsumedAtMs : 0u;
        hasInheritedOriginalSnapshot = inheritedOriginalSnapshot;
        targetRestoreDeadlineMs = computeTargetRestoreDeadlineMs(
            pasteDispatchedMs, consumedByTarget, consumedAtMs);
    }

    /// 首次收到目标应用 WM_RENDERFORMAT 消费回执时推进状态并重算截止时间
    bool markConsumed(uint64_t nowMs) noexcept {
        if (!active || consumedByTarget) {
            return false;
        }
        consumedByTarget = true;
        consumedAtMs = nowMs;
        targetRestoreDeadlineMs = computeTargetRestoreDeadlineMs(
            pasteDispatchedMs, true, consumedAtMs);
        return true;
    }

    /// 收到外部 Ctrl+C 触发的 WM_DESTROYCLIPBOARD 时立即撤销挂起还原
    bool cancelByExternalOverwrite() noexcept {
        if (!active) {
            return false;
        }
        reset();
        return true;
    }

    [[nodiscard]] constexpr bool isReadyToRestore(uint64_t nowMs) const noexcept {
        return active && nowMs >= targetRestoreDeadlineMs;
    }

    [[nodiscard]] constexpr uint64_t remainingWaitMs(uint64_t nowMs) const noexcept {
        if (!active) {
            return 0u;
        }
        return computeRemainingWaitMs(nowMs, targetRestoreDeadlineMs);
    }

    [[nodiscard]] constexpr uint64_t elapsedSincePasteMs(uint64_t nowMs) const noexcept {
        if (!active || nowMs < pasteDispatchedMs) {
            return 0u;
        }
        return nowMs - pasteDispatchedMs;
    }

    [[nodiscard]] constexpr uint64_t consumeLatencyMs() const noexcept {
        if (!consumedByTarget || consumedAtMs < pasteDispatchedMs) {
            return 0u;
        }
        return consumedAtMs - pasteDispatchedMs;
    }

    void reset() noexcept {
        active = false;
        ruleId.clear();
        nonce = 0;
        pasteDispatchedMs = 0;
        consumedByTarget = false;
        consumedAtMs = 0;
        targetRestoreDeadlineMs = 0;
        hasInheritedOriginalSnapshot = false;
    }
};

}  // namespace tools3000::text_expander

#endif  // TOOLS3000_TEXT_EXPANDER_CLIPBOARD_POLICY_H

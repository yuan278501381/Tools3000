#pragma once
// ─────────────────────────────────────────────────────────────────────────────
// StarPromptPolicy.h — 开源社区 GitHub Star 克制引导纯函数策略 (SSOT)
//
// 设计原则（世界级桌面开源软件心智礼仪）：
//   1. 价值兑现后轻触：装机满 14 天且至少 5 个活跃日（或核心效率操作 >= 30 次）；
//   2. 负面情绪避让：近 7 天发生过更新失败、提交过 Bug 反馈或处于灰度熔断时静默避让；
//   3. 尊重离线洁癖：关闭自动更新检查（离线模式）绝不弹出外网 GitHub 引导；
//   4. 终身严格封顶：全生命周期至多轻显 2 次（稍后再说冷却 30 天，第 2 次或点去 Star/不再提示即永久静默）；
//   5. 100% 本地状态机：零账号、零 OAuth、零设备 ID、零数据上传。
// ─────────────────────────────────────────────────────────────────────────────

#ifndef TOOLS3000_CORE_UPDATE_STARPROMPTPOLICY_H
#define TOOLS3000_CORE_UPDATE_STARPROMPTPOLICY_H

#include <algorithm>
#include <cstdint>
#include <string>
#include <string_view>

namespace tools3000::core {

inline constexpr int kStarPromptMinInstalledDays = 14;
inline constexpr int kStarPromptMinActiveDays = 5;
inline constexpr uint64_t kStarPromptMinCoreActions = 30;
inline constexpr int64_t kStarPromptNegativeCooldownSeconds = 7LL * 24LL * 3600LL;
inline constexpr int64_t kStarPromptSnoozeCooldownSeconds = 30LL * 24LL * 3600LL;
inline constexpr int kStarPromptMaxShows = 2; // 首次展示 + 最多 1 次 30 天后温和回访

inline constexpr const char* kStarPromptGitHubRepoUrl = "https://github.com/yuan278501381/Tools3000";

/// 配置键单一事实源
inline constexpr const char* kStarPromptStateConfigKey = "/engagement/starPromptState"; // "" | "snoozed" | "completed" | "dismissed"
inline constexpr const char* kStarPromptSnoozeCountConfigKey = "/engagement/starPromptSnoozeCount";
inline constexpr const char* kStarPromptLastSnoozedUnixConfigKey = "/engagement/starPromptLastSnoozedUnix";
inline constexpr const char* kStarPromptActiveDaysConfigKey = "/engagement/activeDays";
inline constexpr const char* kStarPromptLastActiveDayConfigKey = "/engagement/lastActiveDay";
inline constexpr const char* kStarPromptCoreActionsConfigKey = "/engagement/coreActionCount";
inline constexpr const char* kStarPromptLastUpdateErrorUnixConfigKey = "/update/lastErrorUnix";
inline constexpr const char* kStarPromptLastBugFeedbackUnixConfigKey = "/feedback/lastBugSubmitUnix";

struct StarPromptPolicyInput {
    int64_t nowUnix = 0;
    int64_t firstSeenUnix = 0;
    int activeDays = 0;
    uint64_t coreActionCount = 0;
    bool checkUpdatesEnabled = true;
    bool rolloutHalted = false;
    int64_t lastUpdateErrorUnix = 0;
    int64_t lastBugFeedbackUnix = 0;
    std::string state; // "" | "unseen" | "snoozed" | "completed" | "dismissed"
    int snoozeCount = 0;
    int64_t lastSnoozedUnix = 0;
};

struct StarPromptDecision {
    bool shouldShowBanner = false;      // 设置页与 What's New 是否展示非模态轻横幅
    bool eligibleByUsage = false;       // 是否已达成装机时长与真实获益里程碑
    int installedDays = 0;
    int activeDays = 0;
    uint64_t coreActionCount = 0;
    bool canSnoozeAgain = false;        // true = 当前是第 1 次展示，允许「稍后再说」；false = 最后一次展示
    std::string normalizedState;        // "unseen" | "snoozed" | "completed" | "dismissed"
    std::string suppressionReason;      // 诊断用：空串表示可展示，否则为精确抑制码
};

inline std::string normalizeStarPromptState(std::string_view raw) {
    if (raw == "completed" || raw == "starred") {
        return "completed";
    }
    if (raw == "dismissed") {
        return "dismissed";
    }
    if (raw == "snoozed") {
        return "snoozed";
    }
    return "unseen";
}

/// 纯函数裁决是否应展示 GitHub Star 非模态轻横幅（零 IO、确定性、100% 可测）
inline StarPromptDecision evaluateStarPromptPolicy(const StarPromptPolicyInput& in) noexcept {
    StarPromptDecision out{};
    out.normalizedState = normalizeStarPromptState(in.state);
    out.activeDays = (std::max)(0, in.activeDays);
    out.coreActionCount = in.coreActionCount;
    if (in.firstSeenUnix > 0 && in.nowUnix > in.firstSeenUnix) {
        const int64_t elapsedSec = in.nowUnix - in.firstSeenUnix;
        const int64_t days = elapsedSec / 86400LL;
        out.installedDays = days > 100000LL ? 100000 : static_cast<int>(days);
    }

    const bool metDuration = out.installedDays >= kStarPromptMinInstalledDays;
    const bool metUsage =
        (out.activeDays >= kStarPromptMinActiveDays) ||
        (out.coreActionCount >= kStarPromptMinCoreActions);
    out.eligibleByUsage = metDuration && metUsage;

    // 1. 终身终态优先拦截
    if (out.normalizedState == "completed") {
        out.suppressionReason = "already_completed";
        return out;
    }
    if (out.normalizedState == "dismissed") {
        out.suppressionReason = "permanently_dismissed";
        return out;
    }

    // 2. 离线洁癖尊重：用户关闭自动联网更新时不推送外网 GitHub 引导
    if (!in.checkUpdatesEnabled) {
        out.suppressionReason = "offline_updates_disabled";
        return out;
    }

    // 3. 价值兑现门槛检查
    if (!metDuration) {
        out.suppressionReason = "installed_days_below_threshold";
        return out;
    }
    if (!metUsage) {
        out.suppressionReason = "usage_below_threshold";
        return out;
    }

    // 4. 负面情绪避让门禁（近 7 天更新失败 / Bug 反馈 / 灰度熔断）
    if (in.rolloutHalted) {
        out.suppressionReason = "rollout_halted";
        return out;
    }
    if (in.lastUpdateErrorUnix > 0 && in.nowUnix >= in.lastUpdateErrorUnix &&
        (in.nowUnix - in.lastUpdateErrorUnix) < kStarPromptNegativeCooldownSeconds) {
        out.suppressionReason = "recent_update_error";
        return out;
    }
    if (in.lastBugFeedbackUnix > 0 && in.nowUnix >= in.lastBugFeedbackUnix &&
        (in.nowUnix - in.lastBugFeedbackUnix) < kStarPromptNegativeCooldownSeconds) {
        out.suppressionReason = "recent_bug_feedback";
        return out;
    }

    // 5. 频次上限与 30 天长冷却检查（全生命周期最多提示 kStarPromptMaxShows = 2 次）
    const int safeSnoozeCount = (std::max)(0, in.snoozeCount);
    if (out.normalizedState == "snoozed") {
        // 第 1 次点「稍后再说」后 snoozeCount == 1 -> 满 30 天允许第 2 次（最后一次）展示；
        // 第 2 次之后（snoozeCount >= kStarPromptMaxShows）自动永久静默
        if (safeSnoozeCount >= kStarPromptMaxShows) {
            out.suppressionReason = "max_shows_reached";
            return out;
        }
        if (in.lastSnoozedUnix <= 0 || in.nowUnix < in.lastSnoozedUnix ||
            (in.nowUnix - in.lastSnoozedUnix) < kStarPromptSnoozeCooldownSeconds) {
            out.suppressionReason = "snooze_cooldown_active";
            return out;
        }
        // 已满足 30 天冷却的最后一次展示：不再允许继续 snooze
        out.shouldShowBanner = true;
        out.canSnoozeAgain = (safeSnoozeCount + 1) < kStarPromptMaxShows;
        return out;
    }

    // 首次达成门槛
    out.shouldShowBanner = true;
    out.canSnoozeAgain = (safeSnoozeCount + 1) < kStarPromptMaxShows;
    return out;
}

}  // namespace tools3000::core

#endif  // TOOLS3000_CORE_UPDATE_STARPROMPTPOLICY_H

//! 开源社区 GitHub Star 克制引导纯函数策略（`StarPromptPolicy` SSOT）。
//!
//! 核心不变量：
//! 1. 价值兑现门槛：装机 >= 14 天且（活跃日 >= 5 或核心操作 >= 30）；
//! 2. 负面情绪避让：近 7 天有更新错误、Bug 反馈或处于灰度熔断时静默避让；
//! 3. 尊重离线洁癖：关闭自动更新检查绝不弹出外网引导；
//! 4. 终身严格封顶：全生命周期至多轻显 2 次（稍后再说冷却 30 天，第 2 次后永久静默）；
//! 5. 100% 本地状态机：零账号、零设备 ID、零数据上传。

use serde::{Deserialize, Serialize};

use crate::constants::{
    STAR_PROMPT_MAX_SHOWS, STAR_PROMPT_MIN_ACTIVE_DAYS, STAR_PROMPT_MIN_CORE_ACTIONS,
    STAR_PROMPT_MIN_INSTALLED_DAYS, STAR_PROMPT_NEGATIVE_COOLDOWN_SECS,
    STAR_PROMPT_SNOOZE_COOLDOWN_SECS,
};

/// Star 引导策略裁决输入。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct StarPromptPolicyInput {
    pub now_unix: i64,
    pub first_seen_unix: i64,
    pub active_days: i32,
    pub core_action_count: u64,
    pub check_updates_enabled: bool,
    pub rollout_halted: bool,
    pub last_update_error_unix: i64,
    pub last_bug_feedback_unix: i64,
    /// `""` | `"unseen"` | `"snoozed"` | `"completed"` | `"dismissed"`
    pub state: String,
    pub snooze_count: i32,
    pub last_snoozed_unix: i64,
}

impl Default for StarPromptPolicyInput {
    fn default() -> Self {
        Self {
            now_unix: 0,
            first_seen_unix: 0,
            active_days: 0,
            core_action_count: 0,
            check_updates_enabled: true,
            rollout_halted: false,
            last_update_error_unix: 0,
            last_bug_feedback_unix: 0,
            state: String::new(),
            snooze_count: 0,
            last_snoozed_unix: 0,
        }
    }
}

/// Star 引导策略裁决输出。
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct StarPromptDecision {
    pub should_show_banner: bool,
    pub eligible_by_usage: bool,
    pub installed_days: i32,
    pub active_days: i32,
    pub core_action_count: u64,
    pub can_snooze_again: bool,
    /// `"unseen"` | `"snoozed"` | `"completed"` | `"dismissed"`
    pub normalized_state: String,
    /// 空串表示可展示，否则为精确抑制码。
    pub suppression_reason: String,
}

/// 归一化 Star 引导持久化状态值。
pub fn normalize_star_prompt_state(raw: &str) -> &'static str {
    match raw.trim() {
        "completed" | "starred" => "completed",
        "dismissed" => "dismissed",
        "snoozed" => "snoozed",
        _ => "unseen",
    }
}

/// 纯函数裁决是否应展示 GitHub Star 非模态轻横幅。
pub fn evaluate_star_prompt_policy(input: &StarPromptPolicyInput) -> StarPromptDecision {
    let normalized = normalize_star_prompt_state(&input.state);
    let active_days = input.active_days.max(0);
    let installed_days = if input.first_seen_unix > 0 && input.now_unix > input.first_seen_unix {
        let elapsed_days = (input.now_unix - input.first_seen_unix) / 86_400;
        elapsed_days.min(100_000) as i32
    } else {
        0
    };

    let met_duration = installed_days >= STAR_PROMPT_MIN_INSTALLED_DAYS;
    let met_usage = active_days >= STAR_PROMPT_MIN_ACTIVE_DAYS
        || input.core_action_count >= STAR_PROMPT_MIN_CORE_ACTIONS;

    let mut out = StarPromptDecision {
        should_show_banner: false,
        eligible_by_usage: met_duration && met_usage,
        installed_days,
        active_days,
        core_action_count: input.core_action_count,
        can_snooze_again: false,
        normalized_state: normalized.to_string(),
        suppression_reason: String::new(),
    };

    // 1. 终身终态优先拦截
    if normalized == "completed" {
        out.suppression_reason = "already_completed".to_string();
        return out;
    }
    if normalized == "dismissed" {
        out.suppression_reason = "permanently_dismissed".to_string();
        return out;
    }

    // 2. 离线洁癖尊重
    if !input.check_updates_enabled {
        out.suppression_reason = "offline_updates_disabled".to_string();
        return out;
    }

    // 3. 价值兑现门槛
    if !met_duration {
        out.suppression_reason = "installed_days_below_threshold".to_string();
        return out;
    }
    if !met_usage {
        out.suppression_reason = "usage_below_threshold".to_string();
        return out;
    }

    // 4. 负面情绪避让门禁（近 7 天更新错 / Bug 反馈 / 灰度熔断）
    if input.rollout_halted {
        out.suppression_reason = "rollout_halted".to_string();
        return out;
    }
    if input.last_update_error_unix > 0
        && input.now_unix >= input.last_update_error_unix
        && (input.now_unix - input.last_update_error_unix) < STAR_PROMPT_NEGATIVE_COOLDOWN_SECS
    {
        out.suppression_reason = "recent_update_error".to_string();
        return out;
    }
    if input.last_bug_feedback_unix > 0
        && input.now_unix >= input.last_bug_feedback_unix
        && (input.now_unix - input.last_bug_feedback_unix) < STAR_PROMPT_NEGATIVE_COOLDOWN_SECS
    {
        out.suppression_reason = "recent_bug_feedback".to_string();
        return out;
    }

    // 5. 终身最多 2 次 + 30 天长冷却检查
    let safe_snooze_count = input.snooze_count.max(0);
    if normalized == "snoozed" {
        if safe_snooze_count >= STAR_PROMPT_MAX_SHOWS {
            out.suppression_reason = "max_shows_reached".to_string();
            return out;
        }
        if input.last_snoozed_unix <= 0
            || input.now_unix < input.last_snoozed_unix
            || (input.now_unix - input.last_snoozed_unix) < STAR_PROMPT_SNOOZE_COOLDOWN_SECS
        {
            out.suppression_reason = "snooze_cooldown_active".to_string();
            return out;
        }
        out.should_show_banner = true;
        out.can_snooze_again = (safe_snooze_count + 1) < STAR_PROMPT_MAX_SHOWS;
        return out;
    }

    // 首次达成门槛
    out.should_show_banner = true;
    out.can_snooze_again = (safe_snooze_count + 1) < STAR_PROMPT_MAX_SHOWS;
    out
}

/// 用户点击 Star 横幅按钮后的状态转移结果。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct StarPromptTransition {
    pub next_state: String,
    pub next_snooze_count: i32,
    pub next_last_snoozed_unix: i64,
}

/// 根据用户响应 (`"completed"`/`"starred"` | `"snoozed"`/`"later"` | `"dismissed"`) 计算下一状态。
pub fn apply_star_prompt_action(
    action: &str,
    current_snooze_count: i32,
    now_unix: i64,
) -> Result<StarPromptTransition, &'static str> {
    let safe_count = current_snooze_count.max(0);
    match action.trim().to_ascii_lowercase().as_str() {
        "completed" | "starred" | "star" => Ok(StarPromptTransition {
            next_state: "completed".to_string(),
            next_snooze_count: safe_count,
            next_last_snoozed_unix: now_unix,
        }),
        "dismissed" | "dismiss" | "never" => Ok(StarPromptTransition {
            next_state: "dismissed".to_string(),
            next_snooze_count: safe_count,
            next_last_snoozed_unix: now_unix,
        }),
        "snoozed" | "snooze" | "later" => {
            let next_count = safe_count.saturating_add(1);
            let next_state = if next_count >= STAR_PROMPT_MAX_SHOWS {
                "dismissed"
            } else {
                "snoozed"
            };
            Ok(StarPromptTransition {
                next_state: next_state.to_string(),
                next_snooze_count: next_count,
                next_last_snoozed_unix: now_unix,
            })
        }
        _ => Err("invalid_star_prompt_action"),
    }
}

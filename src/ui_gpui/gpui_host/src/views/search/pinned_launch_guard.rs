// ─────────────────────────────────────────────────────────────────────────────
// search/pinned_launch_guard.rs — 快速启动卡片幂等防连点守卫
//
// 职责：
//   - 防止用户在快速启动页连点同一卡片时重复派发 `search.openFile` 与 `search.saveSettings`；
//   - 区分普通打开与「打开所在目录 (`reveal_in_folder`)」，不同卡片互不阻塞；
//   - 提供可注入 `Instant` 的纯函数便于精确单元测试验证边界窗口。
//
// 版权声明: Copyright (c) 2026 Yy1 (yuan278501381). All rights reserved.
// ─────────────────────────────────────────────────────────────────────────────

use std::time::{Duration, Instant};

pub(super) const PINNED_LAUNCH_DEBOUNCE_MS: u64 = 500;

/// 构造快速启动卡片防连点幂等键（区分普通启动与「打开所在目录」）
pub(super) fn pinned_launch_guard_key(item_id: &str, reveal_in_folder: bool) -> String {
    format!("{}:{}", item_id, if reveal_in_folder { 1 } else { 0 })
}

/// 快速启动卡片 500ms 幂等防连点守卫（纯函数，支持单元测试注入 Instant）：
/// 若同一 `(item_id, reveal_in_folder)` 在 `PINNED_LAUNCH_DEBOUNCE_MS` 窗口内重复触发则拦截并返回 `false`；
/// 不同项、不同动作或超过窗口期则刷新守卫并返回 `true` 放行。
pub(super) fn try_acquire_pinned_launch_guard(
    guard: &mut Option<(String, Instant)>,
    item_id: &str,
    reveal_in_folder: bool,
    now: Instant,
) -> bool {
    let key = pinned_launch_guard_key(item_id, reveal_in_folder);
    let window = Duration::from_millis(PINNED_LAUNCH_DEBOUNCE_MS);
    if let Some((prev_key, prev_at)) = guard.as_ref() {
        if prev_key == &key && now.saturating_duration_since(*prev_at) < window {
            return false;
        }
    }
    *guard = Some((key, now));
    true
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pinned_launch_guard_debounces_same_item_within_500ms_and_allows_others() {
        let mut guard: Option<(String, Instant)> = None;
        let t0 = Instant::now();

        // 首次点击必须放行
        assert!(try_acquire_pinned_launch_guard(&mut guard, "pitem_chosen", false, t0));
        // 500ms 窗口内（含 0ms、120ms、499ms）同 ID 同模式必须防抖拦截
        assert!(!try_acquire_pinned_launch_guard(&mut guard, "pitem_chosen", false, t0));
        assert!(!try_acquire_pinned_launch_guard(
            &mut guard,
            "pitem_chosen",
            false,
            t0 + Duration::from_millis(120),
        ));
        assert!(!try_acquire_pinned_launch_guard(
            &mut guard,
            "pitem_chosen",
            false,
            t0 + Duration::from_millis(PINNED_LAUNCH_DEBOUNCE_MS - 1),
        ));

        // 到达或超过 500ms 窗口后必须重新放行（且拦截期间不得重置初始时间戳）
        let t_allow = t0 + Duration::from_millis(PINNED_LAUNCH_DEBOUNCE_MS);
        assert!(try_acquire_pinned_launch_guard(
            &mut guard,
            "pitem_chosen",
            false,
            t_allow,
        ));
        // 刷新后再次在 500ms 内重复触发应继续被拦
        assert!(!try_acquire_pinned_launch_guard(
            &mut guard,
            "pitem_chosen",
            false,
            t_allow + Duration::from_millis(100),
        ));

        // 同一 ID 切换 reveal_in_folder 模式时应独立放行
        let t_reveal = t_allow + Duration::from_millis(150);
        assert!(try_acquire_pinned_launch_guard(
            &mut guard,
            "pitem_chosen",
            true,
            t_reveal,
        ));
        assert!(!try_acquire_pinned_launch_guard(
            &mut guard,
            "pitem_chosen",
            true,
            t_reveal + Duration::from_millis(200),
        ));

        // 不同 item_id 在 500ms 内立即可点，绝不互相阻塞
        let t_other = t_reveal + Duration::from_millis(250);
        assert!(try_acquire_pinned_launch_guard(
            &mut guard,
            "pitem_other",
            false,
            t_other,
        ));
    }
}

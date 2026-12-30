//! 512 槽无锁原子键鼠计数、64-bit 白名单月活位图与 `KeyPressRepeatFilter`。
//!
//! 严格对照原 C++ `StatsManager.h/.cpp` 与 `KeyPressRepeatFilter.h`：
//! - 零堆分配、零锁、零系统调用，专为 1000Hz 键鼠钩子热路径设计；
//! - `KeyPressRepeatFilter` 64 字节单缓存行对齐（8 × `AtomicU64` = 512 槽），精准拦截 Issue `#533`
//!   OS 长按连发虚高统计；
//! - 36 项严格 ASCII 升序白名单月活短码映射至 64-bit 原子去重位图。

use std::collections::BTreeMap;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};

use serde::{Deserialize, Serialize};

use crate::constants::{
    KEY_REPEAT_FILTER_WORD_COUNT, MAX_FAST_TRACKED_FEATURES, TRACKED_KEY_SLOT_COUNT,
};

/// 严格按 ASCII 字典序升序排列的 36 个白名单月活短码（单一事实源，适配 64-bit 原子位图）。
pub const WHITELISTED_FEATURE_USAGE_CODES: &[&str] = &[
    "use_backup",
    "use_cap",
    "use_cap_beauty",
    "use_cl",
    "use_cli_mcp",
    "use_clp",
    "use_clp_trash",
    "use_collage",
    "use_dlg",
    "use_draw",
    "use_ev_ipc",
    "use_fl",
    "use_fm_3p",
    "use_gst",
    "use_hc",
    "use_inpaint",
    "use_kc",
    "use_ocr",
    "use_pin",
    "use_pin_live",
    "use_pq",
    "use_pv",
    "use_ql",
    "use_rb",
    "use_rec",
    "use_sch",
    "use_sch_ft",
    "use_sch_pin",
    "use_scroll",
    "use_sp",
    "use_superpanel",
    "use_td",
    "use_te",
    "use_tr",
    "use_tr_win",
    "use_wf",
];

/// O(log N) 二分查找白名单短码对应的 0..63 位索引。
#[inline]
pub fn find_whitelisted_feature_index(feature_code: &str) -> Option<usize> {
    WHITELISTED_FEATURE_USAGE_CODES
        .binary_search(&feature_code)
        .ok()
}

/// 判断短码是否处于官方 36 项白名单内（零路径/零内容/零窗口名）。
#[inline]
pub fn is_whitelisted_feature_usage_code(feature_code: &str) -> bool {
    find_whitelisted_feature_index(feature_code).is_some()
}

/// 64 字节单缓存行对齐的 512 槽无锁物理按键自动连发过滤器（解决 Issue `#533`）。
#[repr(align(64))]
pub struct KeyPressRepeatFilter {
    pressed_bits: [AtomicU64; KEY_REPEAT_FILTER_WORD_COUNT],
}

impl Default for KeyPressRepeatFilter {
    fn default() -> Self {
        Self::new()
    }
}

impl KeyPressRepeatFilter {
    /// 创建全零初始按压位图。
    pub const fn new() -> Self {
        Self {
            pressed_bits: [const { AtomicU64::new(0) }; KEY_REPEAT_FILTER_WORD_COUNT],
        }
    }

    /// 处理物理按键按下事件（含 OS 自动连发）。
    /// - `stats_vk`: 规范化统计键码 `0..512`（小键盘回车映射 `0x10D`）
    /// - `count_key_repeat`: 是否将长按触发的系统自动连发计入按键统计
    /// - 返回 `true` 表示本次按下应计入统计；`false` 表示越界或应过滤的自动连发
    #[inline]
    pub fn on_key_down(&self, stats_vk: usize, count_key_repeat: bool) -> bool {
        if stats_vk >= TRACKED_KEY_SLOT_COUNT {
            return false;
        }
        let word_idx = stats_vk >> 6;
        let bit = 1u64 << (stats_vk & 63);
        let prev = self.pressed_bits[word_idx].fetch_or(bit, Ordering::AcqRel);
        let was_already_down = (prev & bit) != 0;
        if !was_already_down {
            return true;
        }
        count_key_repeat
    }

    /// 处理物理按键抬起事件：清零该键在位图中的按压位（必须对所有 `WM_KEYUP`/`WM_SYSKEYUP` 调用）。
    #[inline]
    pub fn on_key_up(&self, stats_vk: usize) {
        if stats_vk >= TRACKED_KEY_SLOT_COUNT {
            return;
        }
        let word_idx = stats_vk >> 6;
        let bit = 1u64 << (stats_vk & 63);
        self.pressed_bits[word_idx].fetch_and(!bit, Ordering::AcqRel);
    }

    /// 原子清零全部 512 个槽位（用于锁屏、休眠、钩子暂停/重装或关闭统计态复位）。
    pub fn reset_all(&self) {
        for word in &self.pressed_bits {
            word.store(0, Ordering::Release);
        }
    }

    /// 只读诊断查询指定槽位当前是否处于按压置位态。
    #[inline]
    pub fn is_key_pressed(&self, stats_vk: usize) -> bool {
        if stats_vk >= TRACKED_KEY_SLOT_COUNT {
            return false;
        }
        let word_idx = stats_vk >> 6;
        let bit = 1u64 << (stats_vk & 63);
        (self.pressed_bits[word_idx].load(Ordering::Acquire) & bit) != 0
    }
}

/// 原子采集缓冲区排空后的当日增量快照（供后台落盘线程定期合并）。
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct StatsDeltaSnapshot {
    pub total_keys: u64,
    pub left_clicks: u64,
    pub right_clicks: u64,
    pub scrolls: u64,
    pub mouse_distance: f64,
    pub key_counts: BTreeMap<u16, u64>,
    pub feature_usage_mask: u64,
    pub core_actions: u64,
}

impl StatsDeltaSnapshot {
    /// 将 64-bit 月活位图解码为白名单短码列表。
    pub fn decode_feature_codes(&self) -> Vec<&'static str> {
        decode_feature_usage_mask(self.feature_usage_mask)
    }

    /// 判断本快照是否存在任何非零增量。
    pub fn is_empty(&self) -> bool {
        self.total_keys == 0
            && self.left_clicks == 0
            && self.right_clicks == 0
            && self.scrolls == 0
            && self.mouse_distance == 0.0
            && self.key_counts.is_empty()
            && self.feature_usage_mask == 0
            && self.core_actions == 0
    }
}

/// 将 64-bit 原子月活位图解码为对应的白名单短码列表。
pub fn decode_feature_usage_mask(mask: u64) -> Vec<&'static str> {
    let mut out = Vec::new();
    for (idx, &code) in WHITELISTED_FEATURE_USAGE_CODES.iter().enumerate() {
        if idx < MAX_FAST_TRACKED_FEATURES && (mask & (1u64 << idx)) != 0 {
            out.push(code);
        }
    }
    out
}

/// 512 槽无锁原子键鼠计数与 64-bit 白名单月活热路径收集器。
pub struct AtomicInputStats {
    collection_enabled: AtomicBool,
    count_key_repeat: AtomicBool,
    repeat_filter: KeyPressRepeatFilter,
    pending_keys: [AtomicU64; TRACKED_KEY_SLOT_COUNT],
    pending_total_keys: AtomicU64,
    pending_left_clicks: AtomicU64,
    pending_right_clicks: AtomicU64,
    pending_scrolls: AtomicU64,
    pending_mouse_distance_bits: AtomicU64,
    pending_feature_mask: AtomicU64,
    recorded_month_feature_mask: AtomicU64,
    pending_core_actions: AtomicU64,
}

impl Default for AtomicInputStats {
    fn default() -> Self {
        Self::new()
    }
}

impl AtomicInputStats {
    /// 创建默认启用采集、默认过滤长按连发的无锁热路径收集器。
    pub const fn new() -> Self {
        Self {
            collection_enabled: AtomicBool::new(true),
            count_key_repeat: AtomicBool::new(false),
            repeat_filter: KeyPressRepeatFilter::new(),
            pending_keys: [const { AtomicU64::new(0) }; TRACKED_KEY_SLOT_COUNT],
            pending_total_keys: AtomicU64::new(0),
            pending_left_clicks: AtomicU64::new(0),
            pending_right_clicks: AtomicU64::new(0),
            pending_scrolls: AtomicU64::new(0),
            pending_mouse_distance_bits: AtomicU64::new(0),
            pending_feature_mask: AtomicU64::new(0),
            recorded_month_feature_mask: AtomicU64::new(0),
            pending_core_actions: AtomicU64::new(0),
        }
    }

    pub fn set_collection_enabled(&self, enabled: bool) {
        self.collection_enabled.store(enabled, Ordering::Release);
        if !enabled {
            self.repeat_filter.reset_all();
        }
    }

    #[inline]
    pub fn is_collection_enabled(&self) -> bool {
        self.collection_enabled.load(Ordering::Acquire)
    }

    pub fn set_count_key_repeat(&self, enabled: bool) {
        self.count_key_repeat.store(enabled, Ordering::Release);
    }

    #[inline]
    pub fn is_count_key_repeat(&self) -> bool {
        self.count_key_repeat.load(Ordering::Acquire)
    }

    /// 供键盘钩子热路径调用：经过 `KeyPressRepeatFilter` 后无锁累加指定键码槽与总按键数。
    #[inline]
    pub fn record_key_down(&self, stats_vk: usize) -> bool {
        if !self.collection_enabled.load(Ordering::Acquire) {
            return false;
        }
        let allow_repeat = self.count_key_repeat.load(Ordering::Acquire);
        if !self.repeat_filter.on_key_down(stats_vk, allow_repeat) {
            return false;
        }
        self.pending_keys[stats_vk].fetch_add(1, Ordering::Relaxed);
        self.pending_total_keys.fetch_add(1, Ordering::Relaxed);
        true
    }

    /// 供键盘钩子热路径调用：释放按压位，防卡键丢计数。
    #[inline]
    pub fn record_key_up(&self, stats_vk: usize) {
        self.repeat_filter.on_key_up(stats_vk);
    }

    /// 复位全部按压状态（锁屏/休眠/切窗等边界事件调用）。
    pub fn reset_key_repeat_state(&self) {
        self.repeat_filter.reset_all();
    }

    /// 只读访问底层连发过滤器引用。
    pub fn repeat_filter(&self) -> &KeyPressRepeatFilter {
        &self.repeat_filter
    }

    #[inline]
    pub fn record_left_click(&self) {
        if self.collection_enabled.load(Ordering::Acquire) {
            self.pending_left_clicks.fetch_add(1, Ordering::Relaxed);
        }
    }

    #[inline]
    pub fn record_right_click(&self) {
        if self.collection_enabled.load(Ordering::Acquire) {
            self.pending_right_clicks.fetch_add(1, Ordering::Relaxed);
        }
    }

    #[inline]
    pub fn record_scroll(&self) {
        if self.collection_enabled.load(Ordering::Acquire) {
            self.pending_scrolls.fetch_add(1, Ordering::Relaxed);
        }
    }

    /// 无锁 CAS 累加鼠标移动像素距离（过滤 NaN/无穷/负值）。
    #[inline]
    pub fn record_mouse_distance(&self, pixels: f64) {
        if !self.collection_enabled.load(Ordering::Acquire)
            || !pixels.is_finite()
            || pixels <= 0.0
        {
            return;
        }
        let mut cur_bits = self.pending_mouse_distance_bits.load(Ordering::Relaxed);
        loop {
            let next_val = f64::from_bits(cur_bits) + pixels;
            match self.pending_mouse_distance_bits.compare_exchange_weak(
                cur_bits,
                next_val.to_bits(),
                Ordering::AcqRel,
                Ordering::Relaxed,
            ) {
                Ok(_) => break,
                Err(actual) => cur_bits = actual,
            }
        }
    }

    /// 钩子/高频热路径专用无锁月活登记（单条原子位掩码，0 锁、0 分配、0 系统调用）。
    /// 当月已登记的短码自动去重，不重复置脏刷盘。
    #[inline]
    pub fn record_feature_usage_lock_free(&self, feature_code: &str) -> bool {
        let Some(idx) = find_whitelisted_feature_index(feature_code) else {
            return false;
        };
        if idx >= MAX_FAST_TRACKED_FEATURES {
            return false;
        }
        let bit = 1u64 << idx;
        self.pending_core_actions.fetch_add(1, Ordering::Relaxed);
        if (self.recorded_month_feature_mask.load(Ordering::Acquire) & bit) == 0 {
            self.pending_feature_mask.fetch_or(bit, Ordering::AcqRel);
        }
        true
    }

    /// 跨月复位已记录月活去重位图。
    pub fn reset_recorded_month_mask(&self) {
        self.recorded_month_feature_mask
            .store(0, Ordering::Release);
    }

    /// 原子排空当前全部增量，供后台落盘线程合并到持久化存储。
    pub fn drain_delta(&self) -> StatsDeltaSnapshot {
        let mut key_counts = BTreeMap::new();
        for (vk, slot) in self.pending_keys.iter().enumerate() {
            let count = slot.swap(0, Ordering::AcqRel);
            if count > 0 {
                key_counts.insert(vk as u16, count);
            }
        }

        let mask = self.pending_feature_mask.swap(0, Ordering::AcqRel);
        if mask != 0 {
            self.recorded_month_feature_mask
                .fetch_or(mask, Ordering::AcqRel);
        }

        let dist_bits = self.pending_mouse_distance_bits.swap(0, Ordering::AcqRel);

        StatsDeltaSnapshot {
            total_keys: self.pending_total_keys.swap(0, Ordering::AcqRel),
            left_clicks: self.pending_left_clicks.swap(0, Ordering::AcqRel),
            right_clicks: self.pending_right_clicks.swap(0, Ordering::AcqRel),
            scrolls: self.pending_scrolls.swap(0, Ordering::AcqRel),
            mouse_distance: f64::from_bits(dist_bits),
            key_counts,
            feature_usage_mask: mask,
            core_actions: self.pending_core_actions.swap(0, Ordering::AcqRel),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn whitelisted_feature_codes_are_strictly_sorted_and_fit_64_bits() {
        assert!(WHITELISTED_FEATURE_USAGE_CODES.len() <= MAX_FAST_TRACKED_FEATURES);
        assert_eq!(WHITELISTED_FEATURE_USAGE_CODES.len(), 36);
        for pair in WHITELISTED_FEATURE_USAGE_CODES.windows(2) {
            assert!(
                pair[0] < pair[1],
                "whitelist must be strictly sorted: {} >= {}",
                pair[0],
                pair[1]
            );
        }
        assert!(is_whitelisted_feature_usage_code("use_cap"));
        assert!(is_whitelisted_feature_usage_code("use_wf"));
        assert!(!is_whitelisted_feature_usage_code("use_nonexistent"));
    }

    #[test]
    fn key_press_repeat_filter_blocks_os_auto_repeat_and_supports_extended_vk_512() {
        let filter = KeyPressRepeatFilter::new();
        assert_eq!(std::mem::align_of::<KeyPressRepeatFilter>(), 64);

        // 标准 VK 'A' (0x41) 与扩展小键盘回车 (0x10D = 269)
        assert!(filter.on_key_down(0x41, false));
        assert!(!filter.on_key_down(0x41, false)); // 自动连发被拦截
        assert!(filter.on_key_down(0x41, true)); // 显式开启连发计数时放行
        assert!(filter.is_key_pressed(0x41));

        filter.on_key_up(0x41);
        assert!(!filter.is_key_pressed(0x41));
        assert!(filter.on_key_down(0x41, false));

        assert!(filter.on_key_down(0x10D, false));
        assert!(!filter.on_key_down(0x10D, false));
        assert!(!filter.on_key_down(512, false)); // 越界安全拒绝

        filter.reset_all();
        assert!(!filter.is_key_pressed(0x41));
        assert!(!filter.is_key_pressed(0x10D));
    }

    #[test]
    fn atomic_stats_collects_and_drains_lock_free_with_feature_dedup() {
        let stats = AtomicInputStats::new();
        assert!(stats.record_key_down(0x41));
        assert!(!stats.record_key_down(0x41)); // 过滤连发
        stats.record_key_up(0x41);
        assert!(stats.record_key_down(0x41));
        assert!(stats.record_key_down(0x10D));

        stats.record_left_click();
        stats.record_right_click();
        stats.record_scroll();
        stats.record_mouse_distance(123.5);
        stats.record_mouse_distance(6.5);
        stats.record_mouse_distance(f64::NAN);

        assert!(stats.record_feature_usage_lock_free("use_cap"));
        assert!(stats.record_feature_usage_lock_free("use_ocr"));
        assert!(!stats.record_feature_usage_lock_free("invalid_code"));

        let delta1 = stats.drain_delta();
        assert_eq!(delta1.total_keys, 3);
        assert_eq!(delta1.key_counts.get(&0x41), Some(&2));
        assert_eq!(delta1.key_counts.get(&0x10D), Some(&1));
        assert_eq!(delta1.left_clicks, 1);
        assert_eq!(delta1.right_clicks, 1);
        assert_eq!(delta1.scrolls, 1);
        assert!((delta1.mouse_distance - 130.0).abs() < 1e-6);
        assert_eq!(delta1.decode_feature_codes(), vec!["use_cap", "use_ocr"]);
        assert_eq!(delta1.core_actions, 2);

        // 当月重复触发同一短码不再重新置位 pending_feature_mask，但仍累计 core_actions
        assert!(stats.record_feature_usage_lock_free("use_cap"));
        let delta2 = stats.drain_delta();
        assert_eq!(delta2.feature_usage_mask, 0);
        assert_eq!(delta2.core_actions, 1);
    }
}

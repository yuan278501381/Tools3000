//! 通用上下文微引导状态单一事实源 (`MicroGuideState`)。
//!
//! 100% 对照原 C++ `src/core/config/MicroGuideState.h`：
//! - 读写持久化节点 `/onboarding/microGuides/<tipId>`；
//! - 字段模型：`{ "dismissed": bool, "useCount": u32, "graduated": bool }`；
//! - 默认达到毕业阈值 `useCount >= 3` 后自动静默毕业 (`graduated = true`)。

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::constants::{
    MICRO_GUIDE_DEFAULT_GRADUATE_USE_COUNT, MICRO_GUIDE_MAX_TIP_ID_LEN, MICRO_GUIDE_MAX_USE_COUNT,
    MICRO_GUIDE_ROOT_PREFIX,
};
use crate::store::ConfigStore;

/// 单条微引导状态记录。
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MicroGuideRecord {
    pub dismissed: bool,
    pub use_count: u32,
    pub graduated: bool,
}

/// 校验微引导 `tipId` 合法性（1..=64 ASCII，仅允许 `[A-Za-z0-9_.-]`，防 JSON Pointer 注入）。
pub fn is_valid_tip_id(tip_id: &str) -> bool {
    if tip_id.is_empty() || tip_id.len() > MICRO_GUIDE_MAX_TIP_ID_LEN {
        return false;
    }
    tip_id
        .bytes()
        .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-' | b'.'))
}

/// 构造指定 `tipId` 对应的 JSON Pointer 路径（ID 非法返回 `None`）。
pub fn config_path_for_tip(tip_id: &str) -> Option<String> {
    if !is_valid_tip_id(tip_id) {
        return None;
    }
    Some(format!("{MICRO_GUIDE_ROOT_PREFIX}/{tip_id}"))
}

/// 从配置存储读取指定微引导状态。
pub fn read_record(store: &ConfigStore, tip_id: &str) -> MicroGuideRecord {
    let Some(path) = config_path_for_tip(tip_id) else {
        return MicroGuideRecord::default();
    };
    let Some(Value::Object(map)) = store.get_value(&path) else {
        return MicroGuideRecord::default();
    };
    MicroGuideRecord {
        dismissed: map
            .get("dismissed")
            .and_then(Value::as_bool)
            .unwrap_or(false),
        use_count: map
            .get("useCount")
            .and_then(Value::as_u64)
            .map(|n| n.min(u64::from(MICRO_GUIDE_MAX_USE_COUNT)) as u32)
            .unwrap_or(0),
        graduated: map
            .get("graduated")
            .and_then(Value::as_bool)
            .unwrap_or(false),
    }
}

/// 判断是否应向用户展示指定微引导（未关闭、未毕业且 `use_count < threshold`）。
pub fn should_show(store: &ConfigStore, tip_id: &str, graduate_threshold: u32) -> bool {
    if !is_valid_tip_id(tip_id) {
        return false;
    }
    let threshold = graduate_threshold.max(1);
    let rec = read_record(store, tip_id);
    !rec.dismissed && !rec.graduated && rec.use_count < threshold
}

/// 使用默认阈值（`3`）判断是否应展示微引导。
pub fn should_show_default(store: &ConfigStore, tip_id: &str) -> bool {
    should_show(store, tip_id, MICRO_GUIDE_DEFAULT_GRADUATE_USE_COUNT)
}

fn write_record(store: &ConfigStore, path: &str, rec: MicroGuideRecord) -> bool {
    let obj = json!({
        "dismissed": rec.dismissed,
        "useCount": rec.use_count,
        "graduated": rec.graduated,
    });
    store.set_value(path, obj).is_ok()
}

/// 标记用户主动关闭该微引导。
pub fn mark_dismissed(store: &ConfigStore, tip_id: &str) -> bool {
    let Some(path) = config_path_for_tip(tip_id) else {
        return false;
    };
    let mut rec = read_record(store, tip_id);
    rec.dismissed = true;
    write_record(store, &path, rec)
}

/// 标记用户已掌握并毕业该微引导。
pub fn mark_graduated(store: &ConfigStore, tip_id: &str) -> bool {
    let Some(path) = config_path_for_tip(tip_id) else {
        return false;
    };
    let mut rec = read_record(store, tip_id);
    rec.graduated = true;
    write_record(store, &path, rec)
}

/// 记录一次有效功能使用；当 `use_count >= threshold`（默认 3）时自动毕业。
pub fn record_use(store: &ConfigStore, tip_id: &str, graduate_threshold: u32) -> MicroGuideRecord {
    let mut rec = read_record(store, tip_id);
    let Some(path) = config_path_for_tip(tip_id) else {
        return rec;
    };
    let threshold = graduate_threshold.max(1);
    if rec.use_count < MICRO_GUIDE_MAX_USE_COUNT {
        rec.use_count += 1;
    }
    if rec.use_count >= threshold {
        rec.graduated = true;
    }
    let _ = write_record(store, &path, rec);
    rec
}

/// 使用默认毕业阈值（3）记录一次使用。
pub fn record_use_default(store: &ConfigStore, tip_id: &str) -> MicroGuideRecord {
    record_use(store, tip_id, MICRO_GUIDE_DEFAULT_GRADUATE_USE_COUNT)
}

/// 重置单个微引导状态。
pub fn reset_tip(store: &ConfigStore, tip_id: &str) -> bool {
    let Some(path) = config_path_for_tip(tip_id) else {
        return false;
    };
    store.remove(&path).is_ok()
}

/// 重置全部微引导状态。
pub fn reset_all(store: &ConfigStore) -> bool {
    store.remove(MICRO_GUIDE_ROOT_PREFIX).is_ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn auto_graduates_at_three_uses_and_supports_dismiss_and_reset() {
        let store = ConfigStore::new();
        assert!(!is_valid_tip_id("bad/slash"));
        assert!(!is_valid_tip_id(""));
        assert!(is_valid_tip_id("capture.pin_tip-1"));

        assert!(should_show_default(&store, "capture_tip"));

        let r1 = record_use_default(&store, "capture_tip");
        assert_eq!(r1.use_count, 1);
        assert!(!r1.graduated);
        assert!(should_show_default(&store, "capture_tip"));

        let r2 = record_use_default(&store, "capture_tip");
        assert_eq!(r2.use_count, 2);
        assert!(!r2.graduated);
        assert!(should_show_default(&store, "capture_tip"));

        // 第 3 次使用自动毕业
        let r3 = record_use_default(&store, "capture_tip");
        assert_eq!(r3.use_count, 3);
        assert!(r3.graduated);
        assert!(!should_show_default(&store, "capture_tip"));

        // 另一条主动关闭
        assert!(mark_dismissed(&store, "clipboard_tip"));
        assert!(!should_show_default(&store, "clipboard_tip"));

        // 全部重置恢复展示
        assert!(reset_all(&store));
        assert!(should_show_default(&store, "capture_tip"));
        assert!(should_show_default(&store, "clipboard_tip"));
    }
}

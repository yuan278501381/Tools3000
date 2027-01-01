//! R3.1 截图/录屏/贴图/OCR 独立配置开关自动迁移器。
//!
//! 契约：加载旧版 `config.json` 时，若缺 `/features/screenshot/enabled`、`/features/recording/enabled`、
//! `/features/pin/enabled`、`/ocr/enabled`，自动继承 `/plugins/capture/enabled` 原值。

use serde_json::{Map, Value};

use crate::constants::{
    FEATURE_PIN_ENABLED_POINTER, FEATURE_RECORDING_ENABLED_POINTER,
    FEATURE_SCREENSHOT_ENABLED_POINTER, LEGACY_CAPTURE_PLUGIN_ENABLED_POINTER,
    OCR_ENABLED_POINTER,
};

/// R3.1 需要从 `/plugins/capture/enabled` 自动迁移继承的 4 个目标开关指针。
pub const R31_MIGRATED_SWITCH_POINTERS: &[&str] = &[
    FEATURE_SCREENSHOT_ENABLED_POINTER,
    FEATURE_RECORDING_ENABLED_POINTER,
    FEATURE_PIN_ENABLED_POINTER,
    OCR_ENABLED_POINTER,
];

/// R3.1 独立功能开关快照。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct FeatureSwitchSnapshot {
    pub screenshot_enabled: bool,
    pub recording_enabled: bool,
    pub pin_enabled: bool,
    pub ocr_enabled: bool,
}

impl Default for FeatureSwitchSnapshot {
    fn default() -> Self {
        Self {
            screenshot_enabled: true,
            recording_enabled: true,
            pin_enabled: true,
            ocr_enabled: true,
        }
    }
}

/// 纯函数：对加载后的配置对象执行 R3.1 独立开关自动迁移。
/// 仅在目标指针缺失且存在布尔值 `/plugins/capture/enabled` 时填充；返回 `true` 表示发生了迁移变更。
pub fn migrate_legacy_feature_switches(root: &mut Value) -> bool {
    let Some(legacy_enabled) = root
        .pointer(LEGACY_CAPTURE_PLUGIN_ENABLED_POINTER)
        .and_then(Value::as_bool)
    else {
        return false;
    };

    let mut changed = false;
    for pointer in R31_MIGRATED_SWITCH_POINTERS {
        if root.pointer(pointer).is_none() && set_pointer_if_missing(root, pointer, Value::Bool(legacy_enabled)) {
            changed = true;
        }
    }
    changed
}

fn set_pointer_if_missing(root: &mut Value, pointer: &str, val: Value) -> bool {
    if !root.is_object() {
        return false;
    }
    let trimmed = pointer.strip_prefix('/').unwrap_or(pointer);
    let tokens: Vec<&str> = trimmed.split('/').filter(|s| !s.is_empty()).collect();
    if tokens.is_empty() {
        return false;
    }

    let mut cur = root;
    for seg in &tokens[..tokens.len() - 1] {
        if !cur.is_object() {
            *cur = Value::Object(Map::new());
        }
        let obj = cur.as_object_mut().expect("object");
        cur = obj
            .entry((*seg).to_string())
            .or_insert_with(|| Value::Object(Map::new()));
    }
    if !cur.is_object() {
        *cur = Value::Object(Map::new());
    }
    let last = *tokens.last().expect("non-empty");
    let obj = cur.as_object_mut().expect("object");
    if obj.contains_key(last) {
        false
    } else {
        obj.insert(last.to_string(), val);
        true
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    #[test]
    fn migrates_missing_r31_switches_from_legacy_capture_plugin_and_preserves_explicit() {
        let mut legacy = json!({
            "plugins": { "capture": { "enabled": false } },
            "ocr": { "enabled": true }
        });

        assert!(migrate_legacy_feature_switches(&mut legacy));
        assert_eq!(
            legacy.pointer(FEATURE_SCREENSHOT_ENABLED_POINTER),
            Some(&json!(false))
        );
        assert_eq!(
            legacy.pointer(FEATURE_RECORDING_ENABLED_POINTER),
            Some(&json!(false))
        );
        assert_eq!(
            legacy.pointer(FEATURE_PIN_ENABLED_POINTER),
            Some(&json!(false))
        );
        // 已显式配置的 /ocr/enabled 绝不被覆盖
        assert_eq!(legacy.pointer(OCR_ENABLED_POINTER), Some(&json!(true)));

        // 二次迁移幂等无副作用
        assert!(!migrate_legacy_feature_switches(&mut legacy));
    }
}

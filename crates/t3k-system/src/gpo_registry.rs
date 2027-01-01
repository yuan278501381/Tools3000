//! 企业级 GPO/MDM 注册表只读策略读取器 (`HKLM\SOFTWARE\Policies\Tools3000` & `HKCU\SOFTWARE\Policies\Tools3000`)。
//!
//! 递归将注册表子键/键值映射为标准化 JSON Pointer (`"/network/airgapMode"`, `"/clipboard/dlp/ttlSeconds"` 等)。

use std::collections::BTreeMap;

use serde_json::Value;

use crate::constants::GPO_POLICY_REG_SUBKEY;

/// 双层 Windows 注册表 GPO 策略快照明细 (`machine` = HKLM, `user` = HKCU)。
#[derive(Debug, Clone, Default, PartialEq)]
pub struct RegistryGpoLayers {
    pub machine: BTreeMap<String, Value>,
    pub user: BTreeMap<String, Value>,
}

/// 只读采集 `HKLM\SOFTWARE\Policies\Tools3000` 与 `HKCU\SOFTWARE\Policies\Tools3000`。
pub fn read_windows_gpo_policy_layers() -> RegistryGpoLayers {
    #[cfg(windows)]
    {
        let mut out = RegistryGpoLayers::default();
        if let Ok(key) = windows_registry::LOCAL_MACHINE.open(GPO_POLICY_REG_SUBKEY) {
            collect_reg_key_recursive(&key, "", &mut out.machine, 0);
        }
        if let Ok(key) = windows_registry::CURRENT_USER.open(GPO_POLICY_REG_SUBKEY) {
            collect_reg_key_recursive(&key, "", &mut out.user, 0);
        }
        out
    }
    #[cfg(not(windows))]
    {
        RegistryGpoLayers::default()
    }
}

/// 将注册表值名转换为标准 JSON Pointer（支持点分写法 `network.airgap_mode` -> `/network/airgapMode` 或直接子键层次）。
pub fn normalize_gpo_value_to_pointer(prefix: &str, name: &str) -> String {
    let clean_name = name.trim().replace('.', "/");
    let raw = if prefix.is_empty() {
        format!("/{clean_name}")
    } else {
        format!("{prefix}/{clean_name}")
    };
    raw.split('/')
        .filter(|s| !s.is_empty())
        .map(snake_to_camel_if_known)
        .fold(String::new(), |mut acc, seg| {
            acc.push('/');
            acc.push_str(&seg);
            acc
        })
}

fn snake_to_camel_if_known(seg: &str) -> String {
    match seg {
        "airgap_mode" => "airgapMode".to_string(),
        "ttl_seconds" => "ttlSeconds".to_string(),
        "disable_persistence" => "disablePersistence".to_string(),
        "disable_remote_sync" => "disableRemoteSync".to_string(),
        "external_api" => "externalApi".to_string(),
        "surface_material" => "surfaceMaterial".to_string(),
        "accent_color" => "accentColor".to_string(),
        other => other.to_string(),
    }
}

#[cfg(windows)]
fn collect_reg_key_recursive(
    key: &windows_registry::Key,
    prefix: &str,
    out: &mut BTreeMap<String, Value>,
    depth: usize,
) {
    if depth >= 6 {
        return;
    }
    if let Ok(values) = key.values() {
        for (name, reg_val) in values {
            if name.trim().is_empty() {
                continue;
            }
            let pointer = normalize_gpo_value_to_pointer(prefix, &name);
            if let Some(json_val) = convert_reg_value(&reg_val) {
                out.insert(pointer, json_val);
            }
        }
    }
    if let Ok(subkeys) = key.keys() {
        for sub_name in subkeys {
            if let Ok(sub_key) = key.open(&sub_name) {
                let next_prefix = format!("{prefix}/{sub_name}");
                collect_reg_key_recursive(&sub_key, &next_prefix, out, depth + 1);
            }
        }
    }
}

#[cfg(windows)]
fn convert_reg_value(val: &windows_registry::Value) -> Option<Value> {
    use windows_registry::Type;
    match val.ty() {
        Type::U32 => {
            let n = u32::try_from(val.clone()).ok()?;
            // 常规布尔策略项 `0`/`1` 亦可被 ConfigStore::get_or::<bool> 与数字兼容消费，
            // 若注册表显式写入 DWORD，先按布尔/整数规则：0/1 -> Bool，其余 -> Number
            if n <= 1 {
                Some(Value::Bool(n == 1))
            } else {
                Some(Value::from(n))
            }
        }
        Type::U64 => {
            let n = u64::try_from(val.clone()).ok()?;
            Some(Value::from(n))
        }
        Type::String | Type::ExpandString => {
            let s = String::try_from(val.clone()).ok()?;
            let trimmed = s.trim();
            if trimmed.eq_ignore_ascii_case("true") {
                Some(Value::Bool(true))
            } else if trimmed.eq_ignore_ascii_case("false") {
                Some(Value::Bool(false))
            } else {
                Some(Value::String(trimmed.to_string()))
            }
        }
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn normalizes_gpo_pointers_and_reads_registry_without_panic() {
        assert_eq!(
            normalize_gpo_value_to_pointer("", "network.airgap_mode"),
            "/network/airgapMode"
        );
        assert_eq!(
            normalize_gpo_value_to_pointer("/clipboard/dlp", "ttl_seconds"),
            "/clipboard/dlp/ttlSeconds"
        );
        let _layers = read_windows_gpo_policy_layers();
    }
}

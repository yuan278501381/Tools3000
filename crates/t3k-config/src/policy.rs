//! R3.4 3 层 GPO/MDM 策略覆盖链 (`HKLM` > `HKCU` > `config.json` > `Default`)、
//! 断网模式 (`network.airgap_mode`) 与剪贴板 DLP/TTL 企业策略。

use std::collections::BTreeMap;
use std::fmt;

use serde::{Deserialize, Serialize};
use serde_json::Value;
use t3k_system::read_windows_gpo_policy_layers;

use crate::constants::{
    CLIPBOARD_DLP_DISABLE_PERSISTENCE_POINTER, CLIPBOARD_DLP_DISABLE_REMOTE_SYNC_POINTER,
    CLIPBOARD_DLP_TTL_SECONDS_POINTER, ERR_POLICY_LOCKED, NETWORK_AIRGAP_MODE_POINTER,
};

/// 策略保护下的配置写入错误。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ConfigWriteError {
    PolicyLocked { pointer: String },
    InvalidInput(String),
}

impl ConfigWriteError {
    pub const fn error_code(&self) -> &'static str {
        match self {
            Self::PolicyLocked { .. } => ERR_POLICY_LOCKED,
            Self::InvalidInput(_) => "E_INVALID_PARAMS",
        }
    }
}

impl fmt::Display for ConfigWriteError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::PolicyLocked { pointer } => {
                write!(f, "[{ERR_POLICY_LOCKED}] configuration pointer '{pointer}' is locked by GPO/MDM policy")
            }
            Self::InvalidInput(msg) => write!(f, "invalid config write: {msg}"),
        }
    }
}

impl std::error::Error for ConfigWriteError {}

/// 企业剪贴板 DLP / TTL 策略快照。
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ClipboardDlpPolicy {
    pub disable_persistence: bool,
    pub ttl_seconds: u64,
    pub disable_remote_sync: bool,
}

/// 3 层 GPO/MDM 策略覆盖引擎：
/// `HKLM\SOFTWARE\Policies\Tools3000` > `HKCU\SOFTWARE\Policies\Tools3000` > `config.json` > `Default`。
#[derive(Debug, Clone, Default, PartialEq)]
pub struct PolicyOverrideEngine {
    machine_policy: BTreeMap<String, Value>,
    user_policy: BTreeMap<String, Value>,
}

impl PolicyOverrideEngine {
    /// 从真实 Windows HKLM/HKCU 注册表策略树构造（0 写入）。
    pub fn from_windows_registry() -> Self {
        let layers = read_windows_gpo_policy_layers();
        Self::from_layers(layers.machine, layers.user)
    }

    /// 依赖注入构造器（支持 100% 离线确定性并发单测）。
    pub fn from_layers(
        machine: BTreeMap<String, Value>,
        user: BTreeMap<String, Value>,
    ) -> Self {
        let machine_policy = machine
            .into_iter()
            .map(|(k, v)| (normalize_policy_pointer(&k), v))
            .collect();
        let user_policy = user
            .into_iter()
            .map(|(k, v)| (normalize_policy_pointer(&k), v))
            .collect();
        Self {
            machine_policy,
            user_policy,
        }
    }

    /// 判断指定 JSON Pointer 是否被 HKLM 或 HKCU GPO/MDM 策略锁定。
    pub fn is_policy_locked(&self, pointer: &str) -> bool {
        let norm = normalize_policy_pointer(pointer);
        if norm.is_empty() {
            return !self.machine_policy.is_empty() || !self.user_policy.is_empty();
        }
        Self::map_locks_pointer(&self.machine_policy, &norm)
            || Self::map_locks_pointer(&self.user_policy, &norm)
    }

    /// 按 `Machine (HKLM) > User (HKCU)` 优先级读取策略覆盖值。
    pub fn resolve_policy_value(&self, pointer: &str) -> Option<&Value> {
        let norm = normalize_policy_pointer(pointer);
        self.machine_policy
            .get(&norm)
            .or_else(|| self.user_policy.get(&norm))
    }

    /// 校验单个指针写入是否受 GPO 锁阻断；锁定则返回 `ConfigWriteError::PolicyLocked` (`E_POLICY_LOCKED`)。
    pub fn check_write_pointer(&self, pointer: &str) -> Result<(), ConfigWriteError> {
        let norm = normalize_policy_pointer(pointer);
        if self.is_policy_locked(&norm) {
            return Err(ConfigWriteError::PolicyLocked { pointer: norm });
        }
        Ok(())
    }

    /// 校验 RFC 7396 `merge_patch` 对象涉及的所有指针是否命中 GPO 锁。
    pub fn check_merge_patch(&self, patch: &Value) -> Result<(), ConfigWriteError> {
        let mut pointers = Vec::new();
        collect_leaf_pointers(patch, "", &mut pointers);
        for ptr in pointers {
            self.check_write_pointer(&ptr)?;
        }
        Ok(())
    }

    /// 返回当前生效的所有锁定指针列表（供 UI 渲染只读锁图标）。
    pub fn locked_pointers(&self) -> Vec<String> {
        let mut keys: Vec<String> = self
            .machine_policy
            .keys()
            .chain(self.user_policy.keys())
            .cloned()
            .collect();
        keys.sort();
        keys.dedup();
        keys
    }

    fn map_locks_pointer(map: &BTreeMap<String, Value>, norm: &str) -> bool {
        if map.contains_key(norm) {
            return true;
        }
        let sub_prefix = format!("{norm}/");
        for k in map.keys() {
            if k.starts_with(&sub_prefix) || norm.starts_with(&format!("{k}/")) {
                return true;
            }
        }
        false
    }
}

pub fn normalize_policy_pointer(pointer: &str) -> String {
    let t = pointer.trim();
    if t.is_empty() || t == "/" {
        return String::new();
    }
    if t.starts_with('/') {
        t.to_string()
    } else {
        format!("/{t}")
    }
}

fn collect_leaf_pointers(val: &Value, prefix: &str, out: &mut Vec<String>) {
    match val {
        Value::Object(map) if !map.is_empty() => {
            for (k, v) in map {
                let next = format!("{prefix}/{k}");
                collect_leaf_pointers(v, &next, out);
            }
        }
        _ => {
            if !prefix.is_empty() {
                out.push(prefix.to_string());
            }
        }
    }
}

/// 读取 `network.airgap_mode` 默认或策略值指针。
pub const fn airgap_mode_pointer() -> &'static str {
    NETWORK_AIRGAP_MODE_POINTER
}

/// 读取剪贴板 DLP/TTL 策略字段元组指针。
pub const fn clipboard_dlp_pointers() -> (&'static str, &'static str, &'static str) {
    (
        CLIPBOARD_DLP_DISABLE_PERSISTENCE_POINTER,
        CLIPBOARD_DLP_TTL_SECONDS_POINTER,
        CLIPBOARD_DLP_DISABLE_REMOTE_SYNC_POINTER,
    )
}

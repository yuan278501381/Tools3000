//! 内存配置存储核心：`RwLock<Value>` + `AtomicU64 version` + JSON Pointer + RFC 7396 `merge_patch`。
//!
//! 关键防回退不变量：
//! 1. `merge_patch_would_change` 严格 no-op 预检：若 patch 不会产生任何实质状态变化，
//!    不递增 `version`、不触发变更订阅、不触发磁盘写入；
//! 2. `/search/pipeToken` 永久保留不变量：只要原配置存在非空字符串 `/search/pipeToken`，
//!    `merge_patch` 与 `reset` 均强制无损保留，绝不允许前端回写或清空把搜索鉴权令牌抹掉。

use std::collections::BTreeMap;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, RwLock};

use serde::de::DeserializeOwned;
use serde_json::{Map, Value};
use t3k_logging::t3k_warn;

use crate::constants::{
    CLIPBOARD_DLP_DISABLE_PERSISTENCE_POINTER, CLIPBOARD_DLP_DISABLE_REMOTE_SYNC_POINTER,
    CLIPBOARD_DLP_TTL_SECONDS_POINTER, DEFAULT_LOG_LEVEL, DEFAULT_LOG_RETENTION_DAYS,
    GENERAL_LOG_LEVEL_POINTER, GENERAL_LOG_RETENTION_DAYS_POINTER, NETWORK_AIRGAP_MODE_POINTER,
    PIPE_TOKEN_POINTER, WILDCARD_NOTIFICATION_KEY,
};
use crate::policy::{ClipboardDlpPolicy, ConfigWriteError, PolicyOverrideEngine};

/// 配置变更订阅回调 ID。
pub type ConfigCallbackId = u64;

type ChangeCallback = Arc<dyn Fn(&str) + Send + Sync>;

struct SubscriberEntry {
    id: ConfigCallbackId,
    callback: ChangeCallback,
}

/// 线程安全内存配置存储引擎。
pub struct ConfigStore {
    data: RwLock<Value>,
    policy: RwLock<PolicyOverrideEngine>,
    version: AtomicU64,
    next_cb_id: AtomicU64,
    subscribers: Mutex<Vec<SubscriberEntry>>,
}

impl Default for ConfigStore {
    fn default() -> Self {
        Self::new()
    }
}

impl ConfigStore {
    /// 创建一个空 JSON Object 配置存储（初始版本号 `1`）。
    pub fn new() -> Self {
        Self::from_value(Value::Object(Map::new()))
    }

    /// 以指定初始配置对象构造存储（非 Object 自动回退空 Object）。
    pub fn from_value(initial: Value) -> Self {
        let root = if initial.is_object() {
            initial
        } else {
            Value::Object(Map::new())
        };
        Self {
            data: RwLock::new(root),
            policy: RwLock::new(PolicyOverrideEngine::default()),
            version: AtomicU64::new(1),
            next_cb_id: AtomicU64::new(1),
            subscribers: Mutex::new(Vec::new()),
        }
    }

    /// 注入 3 层 GPO/MDM 策略覆盖表（Machine HKLM > User HKCU），递增 `version` 并触发通知。
    pub fn set_policy_layers(
        &self,
        machine: BTreeMap<String, Value>,
        user: BTreeMap<String, Value>,
    ) {
        let next_engine = PolicyOverrideEngine::from_layers(machine, user);
        let changed = {
            let mut guard = self.policy.write().unwrap_or_else(|p| p.into_inner());
            if *guard == next_engine {
                false
            } else {
                *guard = next_engine;
                self.version.fetch_add(1, Ordering::AcqRel);
                true
            }
        };
        if changed {
            self.notify_change(WILDCARD_NOTIFICATION_KEY);
        }
    }

    /// 从真实 Windows 注册表 (`HKLM\SOFTWARE\Policies\Tools3000` & `HKCU\...`) 重新加载企业策略。
    pub fn reload_gpo_policies(&self) {
        let engine = PolicyOverrideEngine::from_windows_registry();
        let changed = {
            let mut guard = self.policy.write().unwrap_or_else(|p| p.into_inner());
            if *guard == engine {
                false
            } else {
                *guard = engine;
                self.version.fetch_add(1, Ordering::AcqRel);
                true
            }
        };
        if changed {
            self.notify_change(WILDCARD_NOTIFICATION_KEY);
        }
    }

    /// 判断指定配置指针是否已被企业 GPO/MDM 策略锁定（UI 应显示只读锁图标）。
    pub fn is_policy_locked(&self, pointer: &str) -> bool {
        self.policy
            .read()
            .unwrap_or_else(|p| p.into_inner())
            .is_policy_locked(pointer)
    }

    /// 按 3 层优先级读取生效配置值 (`HKLM Policy > HKCU Policy > config.json`)。
    pub fn get_effective_value(&self, pointer: &str) -> Option<Value> {
        {
            let p_guard = self.policy.read().unwrap_or_else(|p| p.into_inner());
            if let Some(v) = p_guard.resolve_policy_value(pointer) {
                return Some(v.clone());
            }
        }
        self.get_value(pointer)
    }

    /// 按 3 层优先级反序列化生效强类型值 (`HKLM > HKCU > config.json > Default`)。
    pub fn get_effective_or<T: DeserializeOwned>(&self, pointer: &str, default: T) -> T {
        self.get_effective_value(pointer)
            .and_then(|v| serde_json::from_value(v).ok())
            .unwrap_or(default)
    }

    /// 读取当前生效的 `network.airgap_mode`（断网模式）。
    pub fn is_airgap_mode_enabled(&self) -> bool {
        self.get_effective_or(NETWORK_AIRGAP_MODE_POINTER, false)
    }

    /// 读取当前生效的诊断日志级别（`HKLM > HKCU > config.json > DEFAULT_LOG_LEVEL(trace)`）。
    pub fn effective_log_level(&self) -> t3k_logging::LogLevel {
        self.get_effective_value(GENERAL_LOG_LEVEL_POINTER)
            .and_then(|v| v.as_str().and_then(t3k_logging::LogLevel::parse_level))
            .unwrap_or(DEFAULT_LOG_LEVEL)
    }

    /// 读取当前生效的诊断日志级别小写规范名（默认 `"trace"`）。
    pub fn effective_log_level_str(&self) -> &'static str {
        self.effective_log_level().as_str()
    }

    /// 读取当前生效的日志自动保留天数（默认 7 天；0 表示永久保留）。
    pub fn effective_log_retention_days(&self) -> u32 {
        self.get_effective_value(GENERAL_LOG_RETENTION_DAYS_POINTER)
            .and_then(|v| {
                v.as_u64()
                    .and_then(|n| u32::try_from(n).ok())
                    .or_else(|| v.as_str().and_then(|s| s.trim().parse::<u32>().ok()))
            })
            .unwrap_or(DEFAULT_LOG_RETENTION_DAYS)
    }

    /// 读取当前生效的企业剪贴板 DLP / TTL 策略。
    pub fn clipboard_dlp_policy(&self) -> ClipboardDlpPolicy {
        ClipboardDlpPolicy {
            disable_persistence: self
                .get_effective_or(CLIPBOARD_DLP_DISABLE_PERSISTENCE_POINTER, false),
            ttl_seconds: self.get_effective_or(CLIPBOARD_DLP_TTL_SECONDS_POINTER, 0u64),
            disable_remote_sync: self
                .get_effective_or(CLIPBOARD_DLP_DISABLE_REMOTE_SYNC_POINTER, false),
        }
    }

    /// 策略受控写入单个配置指针；命中 GPO 锁定立即返回 `E_POLICY_LOCKED`。
    pub fn set_value_checked(&self, pointer: &str, value: Value) -> Result<bool, ConfigWriteError> {
        {
            let p_guard = self.policy.read().unwrap_or_else(|p| p.into_inner());
            p_guard.check_write_pointer(pointer)?;
        }
        self.set_value(pointer, value)
            .map_err(ConfigWriteError::InvalidInput)
    }

    /// 策略受控删除单个配置指针；命中 GPO 锁定立即返回 `E_POLICY_LOCKED`。
    pub fn remove_checked(&self, pointer: &str) -> Result<bool, ConfigWriteError> {
        {
            let p_guard = self.policy.read().unwrap_or_else(|p| p.into_inner());
            p_guard.check_write_pointer(pointer)?;
        }
        self.remove(pointer).map_err(ConfigWriteError::InvalidInput)
    }

    /// 策略受控 RFC 7396 `merge_patch`；任意命中 GPO 锁定的叶子字段均拒绝写入并返回 `E_POLICY_LOCKED`。
    pub fn merge_patch_checked(
        &self,
        patch: &Value,
        notification_key: &str,
    ) -> Result<bool, ConfigWriteError> {
        {
            let p_guard = self.policy.read().unwrap_or_else(|p| p.into_inner());
            p_guard.check_merge_patch(patch)?;
        }
        self.merge_patch(patch, notification_key)
            .map_err(ConfigWriteError::InvalidInput)
    }

    /// 零锁读取内存配置单调递增版本号（供渲染与 i18n 缓存热路径 O(1) 一致性校验）。
    #[inline]
    pub fn version(&self) -> u64 {
        self.version.load(Ordering::Acquire)
    }

    /// 获取完整配置的只读快照拷贝。
    pub fn snapshot(&self) -> Value {
        match self.data.read() {
            Ok(g) => g.clone(),
            Err(p) => p.into_inner().clone(),
        }
    }

    /// 将当前完整配置序列化为格式化 JSON 文本（2 空格缩进）。
    pub fn to_pretty_json(&self) -> Result<String, serde_json::Error> {
        let snap = self.snapshot();
        serde_json::to_string_pretty(&snap)
    }

    /// 按 JSON Pointer（如 `"/general/theme"`）读取原始 `Value` 克隆。
    pub fn get_value(&self, pointer: &str) -> Option<Value> {
        let norm = normalize_pointer(pointer)?;
        let guard = match self.data.read() {
            Ok(g) => g,
            Err(p) => p.into_inner(),
        };
        guard.pointer(&norm).cloned()
    }

    /// 按 JSON Pointer 反序列化强类型值，缺失或类型不匹配时返回 `default`。
    pub fn get_or<T: DeserializeOwned>(&self, pointer: &str, default: T) -> T {
        self.get_value(pointer)
            .and_then(|v| serde_json::from_value(v).ok())
            .unwrap_or(default)
    }

    /// 判断给定 JSON Pointer 路径是否存在。
    pub fn has(&self, pointer: &str) -> bool {
        let Some(norm) = normalize_pointer(pointer) else {
            return false;
        };
        let guard = match self.data.read() {
            Ok(g) => g,
            Err(p) => p.into_inner(),
        };
        guard.pointer(&norm).is_some()
    }

    /// 设置指定 JSON Pointer 节点值；若值与当前完全相等则 no-op 返回 `Ok(false)`。
    /// 返回 `Ok(true)` 表示发生实质变更且已递增 `version` 并通知观察者。
    pub fn set_value(&self, pointer: &str, value: Value) -> Result<bool, String> {
        let tokens = parse_pointer_tokens(pointer)?;
        if tokens.is_empty() {
            if !value.is_object() {
                return Err("root config value must be a JSON object".to_string());
            }
            return self.replace_root(value, WILDCARD_NOTIFICATION_KEY);
        }

        let changed = {
            let mut guard = match self.data.write() {
                Ok(g) => g,
                Err(p) => p.into_inner(),
            };
            if !guard.is_object() {
                *guard = Value::Object(Map::new());
            }
            let norm = normalize_pointer(pointer).unwrap_or_default();
            if guard.pointer(&norm) == Some(&value) {
                false
            } else {
                set_by_tokens(&mut guard, &tokens, value)?;
                self.version.fetch_add(1, Ordering::AcqRel);
                true
            }
        };

        if changed {
            self.notify_change(pointer);
        }
        Ok(changed)
    }

    /// 删除指定 JSON Pointer 节点；不存在时 no-op 返回 `Ok(false)`。
    pub fn remove(&self, pointer: &str) -> Result<bool, String> {
        let tokens = parse_pointer_tokens(pointer)?;
        if tokens.is_empty() {
            return Err("cannot remove root config object".to_string());
        }

        let changed = {
            let mut guard = match self.data.write() {
                Ok(g) => g,
                Err(p) => p.into_inner(),
            };
            let removed = remove_by_tokens(&mut guard, &tokens)?;
            if removed {
                self.version.fetch_add(1, Ordering::AcqRel);
            }
            removed
        };

        if changed {
            self.notify_change(pointer);
        }
        Ok(changed)
    }

    /// 以 RFC 7396 `merge_patch` 方式原子合并多个配置项：
    /// 1. `merge_patch_would_change` no-op 预检（同时考虑 `/search/pipeToken` 保留不变量）；
    /// 2. 永久保留原非空 `/search/pipeToken`，绝不被 patch 覆盖或删除；
    /// 3. 返回 `Ok(true)` 表示有实质变更（已递增 `version` 并触发通知），`Ok(false)` 表示 no-op。
    pub fn merge_patch(&self, patch: &Value, notification_key: &str) -> Result<bool, String> {
        if !patch.is_object() {
            return Err("merge patch root must be a JSON object".to_string());
        }

        let changed = {
            let mut guard = match self.data.write() {
                Ok(g) => g,
                Err(p) => p.into_inner(),
            };
            if !guard.is_object() {
                *guard = Value::Object(Map::new());
            }
            if !merge_patch_would_change(&guard, patch) {
                return Ok(false);
            }

            let existing_pipe_token = extract_non_empty_pipe_token(&guard);
            let before = guard.clone();

            apply_rfc7396_merge_patch(&mut guard, patch);

            if let Some(token) = existing_pipe_token {
                restore_pipe_token(&mut guard, token);
            }

            if *guard == before {
                false
            } else {
                self.version.fetch_add(1, Ordering::AcqRel);
                true
            }
        };

        if changed {
            let key = if notification_key.is_empty() {
                WILDCARD_NOTIFICATION_KEY
            } else {
                notification_key
            };
            self.notify_change(key);
        }
        Ok(changed)
    }

    /// 清空全部配置，但永久保留既有非空 `/search/pipeToken`。
    pub fn reset(&self) -> Value {
        let next = {
            let mut guard = match self.data.write() {
                Ok(g) => g,
                Err(p) => p.into_inner(),
            };
            let preserved = extract_non_empty_pipe_token(&guard);
            let mut empty = Value::Object(Map::new());
            if let Some(token) = preserved {
                restore_pipe_token(&mut empty, token);
            }
            *guard = empty.clone();
            self.version.fetch_add(1, Ordering::AcqRel);
            empty
        };
        self.notify_change(WILDCARD_NOTIFICATION_KEY);
        next
    }

    /// 用已加载的外部配置完整替换内存根节点（保留版本号递增）。
    pub fn replace_root(&self, new_root: Value, notification_key: &str) -> Result<bool, String> {
        if !new_root.is_object() {
            return Err("config root must be a JSON object".to_string());
        }
        let changed = {
            let mut guard = match self.data.write() {
                Ok(g) => g,
                Err(p) => p.into_inner(),
            };
            if *guard == new_root {
                false
            } else {
                *guard = new_root;
                self.version.fetch_add(1, Ordering::AcqRel);
                true
            }
        };
        if changed && !notification_key.is_empty() {
            self.notify_change(notification_key);
        }
        Ok(changed)
    }

    /// 注册配置变更回调，返回唯一回调 ID。
    pub fn on_change<F>(&self, callback: F) -> ConfigCallbackId
    where
        F: Fn(&str) + Send + Sync + 'static,
    {
        let id = self.next_cb_id.fetch_add(1, Ordering::Relaxed);
        let mut subs = match self.subscribers.lock() {
            Ok(g) => g,
            Err(p) => p.into_inner(),
        };
        subs.push(SubscriberEntry {
            id,
            callback: Arc::new(callback),
        });
        id
    }

    /// 取消注册配置变更回调。
    pub fn remove_on_change(&self, id: ConfigCallbackId) {
        if id == 0 {
            return;
        }
        let mut subs = match self.subscribers.lock() {
            Ok(g) => g,
            Err(p) => p.into_inner(),
        };
        subs.retain(|e| e.id != id);
    }

    /// 清空全部回调。
    pub fn clear_callbacks(&self) {
        let mut subs = match self.subscribers.lock() {
            Ok(g) => g,
            Err(p) => p.into_inner(),
        };
        subs.clear();
    }

    fn notify_change(&self, key: &str) {
        let snapshot: Vec<(ConfigCallbackId, ChangeCallback)> = {
            let subs = match self.subscribers.lock() {
                Ok(g) => g,
                Err(p) => p.into_inner(),
            };
            subs.iter()
                .map(|e| (e.id, Arc::clone(&e.callback)))
                .collect()
        };
        for (id, cb) in snapshot {
            if catch_unwind(AssertUnwindSafe(|| cb(key))).is_err() {
                t3k_warn!("ConfigStore: 配置变更回调发生 panic，已隔离, id={id}");
            }
        }
    }
}

/// 纯函数：判断 RFC 7396 `merge_patch` 应用于 `target` 后是否会产生任何实际变更。
/// 杜绝相同坐标或相同配置重复提交触发无意义的 `config.json` + `.bak` 双写刷盘。
pub fn merge_patch_would_change(target: &Value, patch: &Value) -> bool {
    let Some(patch_obj) = patch.as_object() else {
        return target != patch;
    };
    let Some(target_obj) = target.as_object() else {
        return true;
    };

    for (key, patch_val) in patch_obj {
        if patch_val.is_null() {
            if target_obj.contains_key(key) {
                return true;
            }
            continue;
        }
        let Some(existing) = target_obj.get(key) else {
            return true;
        };
        if patch_val.is_object() {
            if merge_patch_would_change(existing, patch_val) {
                return true;
            }
        } else if existing != patch_val {
            return true;
        }
    }
    false
}

/// 纯函数：按 RFC 7396 规范将 `patch` 原地合并到 `target`。
pub fn apply_rfc7396_merge_patch(target: &mut Value, patch: &Value) {
    let Some(patch_obj) = patch.as_object() else {
        *target = patch.clone();
        return;
    };
    if !target.is_object() {
        *target = Value::Object(Map::new());
    }
    let target_obj = target.as_object_mut().expect("ensured object");
    for (key, patch_val) in patch_obj {
        if patch_val.is_null() {
            target_obj.remove(key);
        } else if patch_val.is_object() {
            let entry = target_obj
                .entry(key.clone())
                .or_insert_with(|| Value::Object(Map::new()));
            apply_rfc7396_merge_patch(entry, patch_val);
        } else {
            target_obj.insert(key.clone(), patch_val.clone());
        }
    }
}

fn extract_non_empty_pipe_token(root: &Value) -> Option<String> {
    root.pointer(PIPE_TOKEN_POINTER)
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())
        .map(ToString::to_string)
}

fn restore_pipe_token(root: &mut Value, token: String) {
    if !root.is_object() {
        *root = Value::Object(Map::new());
    }
    let root_obj = root.as_object_mut().expect("root is object");
    let search_entry = root_obj
        .entry("search".to_string())
        .or_insert_with(|| Value::Object(Map::new()));
    if !search_entry.is_object() {
        *search_entry = Value::Object(Map::new());
    }
    search_entry
        .as_object_mut()
        .expect("search is object")
        .insert("pipeToken".to_string(), Value::String(token));
}

fn normalize_pointer(pointer: &str) -> Option<String> {
    if pointer.is_empty() {
        return Some(String::new());
    }
    if pointer.starts_with('/') {
        Some(pointer.to_string())
    } else {
        Some(format!("/{pointer}"))
    }
}

fn decode_pointer_token(raw: &str) -> Result<String, String> {
    let mut out = String::with_capacity(raw.len());
    let mut chars = raw.chars();
    while let Some(ch) = chars.next() {
        if ch == '~' {
            match chars.next() {
                Some('0') => out.push('~'),
                Some('1') => out.push('/'),
                _ => return Err(format!("invalid JSON pointer escape in token `{raw}`")),
            }
        } else {
            out.push(ch);
        }
    }
    Ok(out)
}

fn parse_pointer_tokens(pointer: &str) -> Result<Vec<String>, String> {
    if pointer.is_empty() {
        return Ok(Vec::new());
    }
    let trimmed = pointer.strip_prefix('/').unwrap_or(pointer);
    if trimmed.is_empty() {
        return Ok(Vec::new());
    }
    trimmed.split('/').map(decode_pointer_token).collect()
}

fn set_by_tokens(root: &mut Value, tokens: &[String], value: Value) -> Result<(), String> {
    let mut current = root;
    for token in &tokens[..tokens.len() - 1] {
        if !current.is_object() {
            *current = Value::Object(Map::new());
        }
        let obj = current.as_object_mut().expect("ensured object");
        current = obj
            .entry(token.clone())
            .or_insert_with(|| Value::Object(Map::new()));
    }
    if !current.is_object() {
        *current = Value::Object(Map::new());
    }
    let last = tokens.last().expect("non-empty tokens");
    current
        .as_object_mut()
        .expect("ensured object")
        .insert(last.clone(), value);
    Ok(())
}

fn remove_by_tokens(root: &mut Value, tokens: &[String]) -> Result<bool, String> {
    let mut current = root;
    for token in &tokens[..tokens.len() - 1] {
        match current {
            Value::Object(map) => {
                let Some(next) = map.get_mut(token) else {
                    return Ok(false);
                };
                current = next;
            }
            Value::Array(arr) => {
                let Ok(idx) = token.parse::<usize>() else {
                    return Ok(false);
                };
                let Some(next) = arr.get_mut(idx) else {
                    return Ok(false);
                };
                current = next;
            }
            _ => return Ok(false),
        }
    }

    let last = tokens.last().expect("non-empty tokens");
    match current {
        Value::Object(map) => Ok(map.remove(last).is_some()),
        Value::Array(arr) => {
            if let Ok(idx) = last.parse::<usize>()
                && idx < arr.len()
            {
                arr.remove(idx);
                return Ok(true);
            }
            Ok(false)
        }
        _ => Ok(false),
    }
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::{AtomicUsize, Ordering};

    use serde_json::json;

    use super::*;

    #[test]
    fn merge_patch_noop_precheck_skips_version_bump_and_callbacks() {
        let store = ConfigStore::from_value(json!({
            "general": { "theme": "dark", "language": "zh-CN" },
            "windowPlacement": { "x": 100, "y": 200 }
        }));
        let notify_count = Arc::new(AtomicUsize::new(0));
        let n_c = Arc::clone(&notify_count);
        store.on_change(move |_| {
            n_c.fetch_add(1, Ordering::SeqCst);
        });

        let v0 = store.version();
        // 完全相同的 patch 与删除不存在的键都必须是严格 no-op
        let noop_patch = json!({
            "general": { "theme": "dark" },
            "windowPlacement": { "x": 100, "nonexistent": null }
        });
        assert!(!merge_patch_would_change(&store.snapshot(), &noop_patch));
        assert!(!store.merge_patch(&noop_patch, "*").unwrap());
        assert_eq!(store.version(), v0);
        assert_eq!(notify_count.load(Ordering::SeqCst), 0);

        // 真正变更才会递增 version 并触发一次通知
        let real_patch = json!({ "general": { "theme": "light" } });
        assert!(merge_patch_would_change(&store.snapshot(), &real_patch));
        assert!(store.merge_patch(&real_patch, "/general/theme").unwrap());
        assert_eq!(store.version(), v0 + 1);
        assert_eq!(notify_count.load(Ordering::SeqCst), 1);
        assert_eq!(store.get_or("/general/theme", String::new()), "light");
    }

    #[test]
    fn pipe_token_invariant_survives_merge_patch_overwrite_delete_and_reset() {
        let store = ConfigStore::new();
        store
            .set_value(PIPE_TOKEN_POINTER, json!("secret-token-xyz-999"))
            .unwrap();
        store.set_value("/general/theme", json!("dark")).unwrap();

        // 企图用 merge_patch 覆盖、清空、删除 /search/pipeToken 或删除整个 /search 节点
        store
            .merge_patch(&json!({ "search": { "pipeToken": "tampered", "enabled": true } }), "*")
            .unwrap();
        assert_eq!(
            store.get_or(PIPE_TOKEN_POINTER, String::new()),
            "secret-token-xyz-999"
        );
        assert!(store.get_or("/search/enabled", false));

        store
            .merge_patch(&json!({ "search": { "pipeToken": null } }), "*")
            .unwrap();
        assert_eq!(
            store.get_or(PIPE_TOKEN_POINTER, String::new()),
            "secret-token-xyz-999"
        );

        store.merge_patch(&json!({ "search": null }), "*").unwrap();
        assert_eq!(
            store.get_or(PIPE_TOKEN_POINTER, String::new()),
            "secret-token-xyz-999"
        );

        // 即使 reset 清空全部配置，/search/pipeToken 也必须永久保留
        store.reset();
        assert_eq!(
            store.get_or(PIPE_TOKEN_POINTER, String::new()),
            "secret-token-xyz-999"
        );
        assert!(!store.has("/general/theme"));
    }

    #[test]
    fn json_pointer_get_set_remove_and_rfc6901_escaping() {
        let store = ConfigStore::new();
        assert!(store.set_value("/a/b~1c/d~0e", json!(42)).unwrap());
        assert!(store.has("/a/b~1c/d~0e"));
        assert_eq!(store.get_or("/a/b~1c/d~0e", 0), 42);
        // 写入相同值 no-op
        assert!(!store.set_value("/a/b~1c/d~0e", json!(42)).unwrap());
        assert!(store.remove("/a/b~1c/d~0e").unwrap());
        assert!(!store.has("/a/b~1c/d~0e"));
    }

    #[test]
    fn gpo_three_tier_policy_chain_locks_writes_and_resolves_priority() {
        let store = ConfigStore::from_value(json!({
            "network": { "airgapMode": false },
            "clipboard": { "dlp": { "ttlSeconds": 60, "disablePersistence": false } },
            "general": { "theme": "light" }
        }));

        // Machine (HKLM) 覆盖 User (HKCU) 覆盖 config.json
        let machine = BTreeMap::from([
            ("/network/airgapMode".to_string(), json!(true)),
            ("/clipboard/dlp/disablePersistence".to_string(), json!(true)),
        ]);
        let user = BTreeMap::from([
            ("/network/airgapMode".to_string(), json!(false)),
            ("/clipboard/dlp/ttlSeconds".to_string(), json!(300)),
        ]);
        store.set_policy_layers(machine, user);

        assert!(store.is_airgap_mode_enabled());
        let dlp = store.clipboard_dlp_policy();
        assert!(dlp.disable_persistence);
        assert_eq!(dlp.ttl_seconds, 300);
        assert!(!dlp.disable_remote_sync);

        assert!(store.is_policy_locked("/network/airgapMode"));
        assert!(store.is_policy_locked("/clipboard/dlp/ttlSeconds"));
        assert!(!store.is_policy_locked("/general/theme"));

        // 被 GPO 锁定的项写入必须返回 E_POLICY_LOCKED
        let err1 = store
            .set_value_checked("/network/airgapMode", json!(false))
            .unwrap_err();
        assert_eq!(err1.error_code(), "E_POLICY_LOCKED");

        let err2 = store
            .merge_patch_checked(&json!({ "clipboard": { "dlp": { "ttlSeconds": 0 } } }), "*")
            .unwrap_err();
        assert_eq!(err2.error_code(), "E_POLICY_LOCKED");

        // 未锁定项正常写入
        assert!(
            store
                .set_value_checked("/general/theme", json!("dark"))
                .unwrap()
        );
    }

    #[test]
    fn effective_log_level_defaults_to_trace_and_respects_config_and_gpo() {
        let store = ConfigStore::new();
        assert_eq!(store.effective_log_level(), t3k_logging::LogLevel::Trace);
        assert_eq!(store.effective_log_level_str(), "trace");
        assert_eq!(store.effective_log_retention_days(), 7);

        // 非法值安全回退默认 trace
        store
            .set_value(GENERAL_LOG_LEVEL_POINTER, json!("invalid-level"))
            .unwrap();
        assert_eq!(store.effective_log_level(), t3k_logging::LogLevel::Trace);

        // 合法配置大小写不敏感解析
        store
            .set_value(GENERAL_LOG_LEVEL_POINTER, json!("WARN"))
            .unwrap();
        assert_eq!(store.effective_log_level(), t3k_logging::LogLevel::Warn);
        assert_eq!(store.effective_log_level_str(), "warn");

        // GPO 策略优先级高于 config.json
        let machine = BTreeMap::from([(GENERAL_LOG_LEVEL_POINTER.to_string(), json!("debug"))]);
        store.set_policy_layers(machine, BTreeMap::new());
        assert_eq!(store.effective_log_level(), t3k_logging::LogLevel::Debug);
        assert_eq!(store.effective_log_level_str(), "debug");
    }

    #[test]
    fn replace_root_and_reset_notify_and_preserve_pipe_token() {
        let store = ConfigStore::new();
        store
            .set_value(PIPE_TOKEN_POINTER, json!("tok-abc-123"))
            .unwrap();
        store.set_value("/general/theme", json!("dark")).unwrap();

        let keys = Arc::new(Mutex::new(Vec::<String>::new()));
        let k_c = Arc::clone(&keys);
        store.on_change(move |k| {
            k_c.lock().unwrap().push(k.to_string());
        });

        let reset_val = store.reset();
        assert_eq!(
            reset_val.pointer(PIPE_TOKEN_POINTER).and_then(Value::as_str),
            Some("tok-abc-123")
        );
        assert!(!store.has("/general/theme"));
        assert_eq!(
            store.get_or(PIPE_TOKEN_POINTER, String::new()),
            "tok-abc-123"
        );
        assert!(store.replace_root(json!({ "general": { "theme": "light" } }), "*").unwrap());
        assert_eq!(keys.lock().unwrap().as_slice(), &["*", "*"]);
    }
}

//! `TextExpanderManager` 与 `TextExpanderModule`（规则 CRUD、原子持久化与 `textExpander.*` 强类型 RPC）。

use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};

use serde_json::{Value, json};
use t3k_extension_sdk::{
    ActivationPolicy, CompatDimension, ConfigSectionSpec, FaultDomain, FeatureModule,
    ModuleDescriptor, RpcError, RpcRegistrationError, RpcRouter,
};
use t3k_logging::t3k_info;
use t3k_system::fs_atomic::atomic_write_str;

use crate::clipboard_handshake::DeferredClipboardHandshake;
use crate::constants::{
    CONFIG_SECTION_POINTER, DEFAULT_SENSITIVE_PROCESSES, I18N_NAMESPACE, MODULE_ID,
};
use crate::matcher::{
    DynamicTemplateEvaluator, LocalDateTime, MatchResult, TextExpanderMatcher,
    apply_delimiter_retention, evaluate_rule_expansion,
};
use crate::types::{
    AppScopeMode, TextExpanderRule, TextExpanderSettings, default_sample_rules,
    has_duplicate_trigger, normalize_rule_app_name, normalize_rule_apps, parse_rule_apps_string,
    parse_rule_from_json, rules_have_scope_conflict, validate_rule_candidate,
};

struct ManagerState {
    settings: TextExpanderSettings,
    rules: Vec<TextExpanderRule>,
    matcher: TextExpanderMatcher,
    rules_file_path: Option<PathBuf>,
    handshake: DeferredClipboardHandshake,
}

/// 设置变更持久化回调类型（用于同步写回 `/textExpander` 配置节点）。
pub type SettingsPersistHook = Arc<dyn Fn(&Value) + Send + Sync>;

/// 线程安全文本扩展器核心管理器。
pub struct TextExpanderManager {
    inner: Mutex<ManagerState>,
    id_seq: AtomicU64,
    rules_version: AtomicU64,
    evaluator: Mutex<Option<Arc<dyn DynamicTemplateEvaluator>>>,
    settings_persist_hook: Mutex<Option<SettingsPersistHook>>,
}

impl Default for TextExpanderManager {
    fn default() -> Self {
        Self::new(TextExpanderSettings::default(), default_sample_rules())
    }
}

impl TextExpanderManager {
    pub fn new(settings: TextExpanderSettings, initial_rules: Vec<TextExpanderRule>) -> Self {
        let mut matcher = TextExpanderMatcher::new();
        matcher.set_rules(initial_rules.clone());
        Self {
            inner: Mutex::new(ManagerState {
                settings,
                rules: initial_rules,
                matcher,
                rules_file_path: None,
                handshake: DeferredClipboardHandshake::new(),
            }),
            id_seq: AtomicU64::new(1),
            rules_version: AtomicU64::new(1),
            evaluator: Mutex::new(None),
            settings_persist_hook: Mutex::new(None),
        }
    }

    pub fn set_rules_file_path(&self, path: PathBuf) {
        self.inner
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .rules_file_path = Some(path);
    }

    /// 原子规则版本号（供键盘钩子热路径 O(1) 判断规则是否变更，杜绝每次按键全量克隆规则列表）。
    #[inline]
    pub fn rules_version(&self) -> u64 {
        self.rules_version.load(Ordering::Acquire)
    }

    /// 注册设置更新持久化回调（由 P1 组合根绑定至 `ConfigStore` `/textExpander`）。
    pub fn set_settings_persist_hook(&self, hook: SettingsPersistHook) {
        *self
            .settings_persist_hook
            .lock()
            .unwrap_or_else(|p| p.into_inner()) = Some(hook);
    }

    /// 从已配置的 `rules_file_path` 加载持久化规则 JSON（若文件存在且含 `rules` 数组）。
    pub fn load_rules_from_disk(&self) -> usize {
        let path_opt = self
            .inner
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .rules_file_path
            .clone();
        let Some(path) = path_opt else {
            return 0;
        };
        let Ok(raw) = std::fs::read_to_string(&path) else {
            return 0;
        };
        let Ok(doc) = serde_json::from_str::<Value>(&raw) else {
            return 0;
        };
        let Some(arr) = doc
            .get("rules")
            .and_then(Value::as_array)
            .or_else(|| doc.as_array())
        else {
            return 0;
        };
        let mut loaded = Vec::with_capacity(arr.len());
        let mut max_seq = 1u64;
        for item in arr {
            if let Ok(mut parsed) = parse_rule_from_json(item)
                && validate_rule_candidate(&parsed).is_ok()
            {
                if parsed.id.is_empty() {
                    parsed.id = self.next_rule_id();
                } else if let Some(num) = parsed
                    .id
                    .strip_prefix("rule_")
                    .and_then(|s| s.parse::<u64>().ok())
                {
                    max_seq = max_seq.max(num.saturating_add(1));
                }
                loaded.push(parsed);
            }
        }
        self.id_seq.fetch_max(max_seq, Ordering::AcqRel);
        let count = loaded.len();
        let mut guard = self.inner.lock().unwrap_or_else(|p| p.into_inner());
        guard.rules = loaded.clone();
        guard.matcher.set_rules(loaded);
        self.rules_version.fetch_add(1, Ordering::AcqRel);
        count
    }

    pub fn set_dynamic_evaluator(&self, evaluator: Arc<dyn DynamicTemplateEvaluator>) {
        *self.evaluator.lock().unwrap_or_else(|p| p.into_inner()) = Some(evaluator);
    }

    pub fn dynamic_evaluator(&self) -> Option<Arc<dyn DynamicTemplateEvaluator>> {
        self.evaluator
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .clone()
    }

    pub fn get_settings(&self) -> TextExpanderSettings {
        self.inner
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .settings
            .clone()
    }

    pub fn get_settings_json(&self) -> Value {
        let s = self.get_settings();
        json!({
            "enabled": s.enabled,
            "autoExcludeSensitiveApps": s.auto_exclude_sensitive_apps,
            "restoreClipboard": s.restore_clipboard,
            "excludedProcesses": s.excluded_processes,
            "defaultSensitiveProcesses": DEFAULT_SENSITIVE_PROCESSES,
        })
    }

    pub fn update_settings(&self, params: &Value) -> Value {
        self.apply_settings_internal(params, true)
    }

    /// 由 `ConfigStore` 反向同步设置至内存态（不回写 `settings_persist_hook`，杜绝配置变更回路重入）。
    pub fn sync_settings_from_config(&self, params: &Value) -> Value {
        self.apply_settings_internal(params, false)
    }

    fn apply_settings_internal(&self, params: &Value, notify_persist: bool) -> Value {
        let Some(obj) = params.as_object() else {
            return json!({ "success": false, "error": "invalid_params" });
        };
        let mut guard = self.inner.lock().unwrap_or_else(|p| p.into_inner());
        if let Some(v) = obj.get("enabled").and_then(Value::as_bool) {
            guard.settings.enabled = v;
        }
        if let Some(v) = obj.get("autoExcludeSensitiveApps").and_then(Value::as_bool) {
            guard.settings.auto_exclude_sensitive_apps = v;
        }
        if let Some(v) = obj.get("restoreClipboard").and_then(Value::as_bool) {
            guard.settings.restore_clipboard = v;
        }
        if let Some(exc) = obj.get("excludedProcesses") {
            match exc {
                Value::Array(arr) => {
                    let raw: Vec<String> = arr
                        .iter()
                        .filter_map(Value::as_str)
                        .map(ToString::to_string)
                        .collect();
                    guard.settings.excluded_processes = normalize_rule_apps(&raw);
                }
                Value::String(csv) => {
                    guard.settings.excluded_processes = parse_rule_apps_string(csv);
                }
                _ => {}
            }
        }
        if !guard.settings.enabled {
            guard.matcher.clear();
        }
        let snapshot = json!({
            "enabled": guard.settings.enabled,
            "autoExcludeSensitiveApps": guard.settings.auto_exclude_sensitive_apps,
            "restoreClipboard": guard.settings.restore_clipboard,
            "excludedProcesses": guard.settings.excluded_processes,
        });
        drop(guard);
        if notify_persist {
            let persist_hook = self
                .settings_persist_hook
                .lock()
                .unwrap_or_else(|p| p.into_inner())
                .clone();
            if let Some(hook) = persist_hook {
                hook(&snapshot);
            }
        }
        json!({
            "success": true,
            "enabled": snapshot["enabled"],
            "autoExcludeSensitiveApps": snapshot["autoExcludeSensitiveApps"],
            "restoreClipboard": snapshot["restoreClipboard"],
            "excludedProcesses": snapshot["excludedProcesses"],
            "defaultSensitiveProcesses": DEFAULT_SENSITIVE_PROCESSES,
        })
    }

    pub fn list_rules(&self) -> Vec<TextExpanderRule> {
        self.inner
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .rules
            .clone()
    }

    pub fn list_rules_json(&self) -> Value {
        serde_json::to_value(self.list_rules()).unwrap_or_else(|_| json!([]))
    }

    fn persist_locked(state: &ManagerState) -> bool {
        let Some(ref path) = state.rules_file_path else {
            return true;
        };
        let doc = json!({
            "version": 1,
            "rules": state.rules,
        });
        let Ok(text) = serde_json::to_string_pretty(&doc) else {
            return false;
        };
        atomic_write_str(path, &text).is_ok()
    }

    fn next_rule_id(&self) -> String {
        let seq = self.id_seq.fetch_add(1, Ordering::Relaxed);
        format!("rule_{seq}")
    }

    pub fn upsert_rule(&self, params: &Value) -> Value {
        let mut candidate = match parse_rule_from_json(params) {
            Ok(r) => r,
            Err(err) => return json!({ "success": false, "error": err }),
        };
        if let Err(err) = validate_rule_candidate(&candidate) {
            return json!({ "success": false, "error": err });
        }

        let mut guard = self.inner.lock().unwrap_or_else(|p| p.into_inner());
        if has_duplicate_trigger(&guard.rules, &candidate) {
            return json!({ "success": false, "error": "duplicate_trigger" });
        }

        let mut updated = false;
        if !candidate.id.is_empty() {
            for existing in &mut guard.rules {
                if existing.id == candidate.id {
                    if params.get("hitCount").is_none() {
                        candidate.hit_count = existing.hit_count;
                    }
                    *existing = candidate.clone();
                    updated = true;
                    break;
                }
            }
        }
        if !updated {
            if candidate.id.is_empty() {
                candidate.id = self.next_rule_id();
            }
            guard.rules.push(candidate.clone());
        }

        let next_rules = guard.rules.clone();
        guard.matcher.set_rules(next_rules);
        self.rules_version.fetch_add(1, Ordering::AcqRel);
        let saved = Self::persist_locked(&guard);
        json!({
            "success": saved,
            "rule": candidate,
            "rules": guard.rules,
            "error": if saved { "" } else { "save_failed" },
        })
    }

    pub fn delete_rule(&self, id: &str) -> Value {
        if id.is_empty() {
            return json!({ "success": false, "error": "empty_id" });
        }
        let mut guard = self.inner.lock().unwrap_or_else(|p| p.into_inner());
        let before = guard.rules.len();
        guard.rules.retain(|r| r.id != id);
        let removed = guard.rules.len() != before;
        let saved = if removed {
            let next_rules = guard.rules.clone();
            guard.matcher.set_rules(next_rules);
            self.rules_version.fetch_add(1, Ordering::AcqRel);
            Self::persist_locked(&guard)
        } else {
            true
        };
        json!({
            "success": removed && saved,
            "removed": removed,
            "rules": guard.rules,
        })
    }

    pub fn toggle_rule(&self, id: &str, enabled: bool) -> Value {
        if id.is_empty() {
            return json!({ "success": false, "error": "empty_id" });
        }
        let mut guard = self.inner.lock().unwrap_or_else(|p| p.into_inner());
        let mut found = false;
        for r in &mut guard.rules {
            if r.id == id {
                r.enabled = enabled;
                found = true;
                break;
            }
        }
        let saved = if found {
            let next_rules = guard.rules.clone();
            guard.matcher.set_rules(next_rules);
            self.rules_version.fetch_add(1, Ordering::AcqRel);
            Self::persist_locked(&guard)
        } else {
            false
        };
        json!({
            "success": found && saved,
            "rules": guard.rules,
            "error": if !found { "not_found" } else if saved { "" } else { "save_failed" },
        })
    }

    pub fn import_rules(&self, params: &Value) -> Value {
        let (items, replace_all) = if let Some(arr) = params.as_array() {
            (arr, false)
        } else if let Some(obj) = params.as_object()
            && let Some(arr) = obj.get("rules").and_then(Value::as_array)
        {
            let replace = obj
                .get("mode")
                .and_then(Value::as_str)
                .is_some_and(|m| m.eq_ignore_ascii_case("replace"));
            (arr, replace)
        } else {
            return json!({ "success": false, "error": "invalid_import_payload" });
        };

        let mut guard = self.inner.lock().unwrap_or_else(|p| p.into_inner());
        let mut next_rules = if replace_all {
            Vec::new()
        } else {
            guard.rules.clone()
        };
        let mut imported = 0usize;
        let mut skipped = 0usize;

        for item in items {
            let Ok(mut parsed) = parse_rule_from_json(item) else {
                skipped += 1;
                continue;
            };
            if validate_rule_candidate(&parsed).is_err() {
                skipped += 1;
                continue;
            }
            if parsed.id.is_empty() {
                parsed.id = self.next_rule_id();
            }

            let parsed_lower = parsed.trigger.to_lowercase();
            let mut merged = false;
            for existing in &mut next_rules {
                let same_id = existing.id == parsed.id;
                let conflict = existing.mode == parsed.mode
                    && existing.match_mode == parsed.match_mode
                    && rules_have_scope_conflict(existing, &parsed)
                    && existing.trigger.to_lowercase() == parsed_lower;
                if same_id || conflict {
                    parsed.id = existing.id.clone();
                    *existing = parsed.clone();
                    merged = true;
                    break;
                }
            }
            if !merged {
                next_rules.push(parsed);
            }
            imported += 1;
        }

        guard.rules = next_rules.clone();
        guard.matcher.set_rules(next_rules);
        self.rules_version.fetch_add(1, Ordering::AcqRel);
        let saved = Self::persist_locked(&guard);
        json!({
            "success": saved,
            "imported": imported,
            "skipped": skipped,
            "rules": guard.rules,
        })
    }

    pub fn export_rules_json(&self) -> Value {
        let guard = self.inner.lock().unwrap_or_else(|p| p.into_inner());
        json!({
            "version": 1,
            "rules": guard.rules,
        })
    }

    pub fn test_rule_json(&self, params: &Value, now: LocalDateTime) -> Value {
        let Some(obj) = params.as_object() else {
            return json!({ "success": false, "matched": false, "error": "invalid_params" });
        };
        let rule_val = obj.get("rule").filter(|v| v.is_object()).unwrap_or(params);
        let candidate = match parse_rule_from_json(rule_val) {
            Ok(r) => r,
            Err(err) => return json!({ "success": false, "matched": false, "error": err }),
        };
        if let Err(err) = validate_rule_candidate(&candidate) {
            return json!({ "success": false, "matched": false, "error": err });
        }

        let sample = obj
            .get("sampleInput")
            .and_then(Value::as_str)
            .unwrap_or_default();
        if sample.is_empty() {
            return json!({ "success": false, "matched": false, "error": "empty_sample_input" });
        }

        let active_process = obj
            .get("activeProcess")
            .or_else(|| obj.get("process"))
            .and_then(Value::as_str)
            .map(normalize_rule_app_name)
            .unwrap_or_else(|| {
                if candidate.app_scope_mode == AppScopeMode::Whitelist {
                    candidate.apps.first().cloned().unwrap_or_default()
                } else {
                    String::new()
                }
            });

        let Some(hit) =
            TextExpanderMatcher::match_sample_input(candidate.clone(), sample, &active_process)
        else {
            return json!({
                "success": true,
                "matched": false,
                "matchedText": "",
                "matchedCharCount": 0,
                "eraseCount": 0,
                "captures": [],
                "output": "",
                "moveLeftSteps": 0,
                "error": "",
            });
        };

        let clipboard_text = obj
            .get("clipboard")
            .and_then(Value::as_str)
            .unwrap_or_default();
        let locale = obj.get("locale").and_then(Value::as_str).unwrap_or("zh-CN");
        let eval_slot = self.evaluator.lock().unwrap_or_else(|p| p.into_inner()).clone();
        let eval = evaluate_rule_expansion(
            &candidate,
            &hit.matched_text,
            &hit.captures,
            clipboard_text,
            now,
            locale,
            eval_slot.as_ref(),
        );
        let mut expanded = crate::matcher::ExpandedOutput {
            text: eval.output,
            move_left_steps: eval.move_left_steps,
        };
        if eval.success {
            apply_delimiter_retention(&mut expanded, &hit);
        }

        json!({
            "success": eval.success,
            "matched": true,
            "matchedText": hit.matched_text,
            "matchedCharCount": hit.matched_char_count,
            "eraseCount": hit.erase_count,
            "captures": hit.captures,
            "output": if eval.success { expanded.text } else { String::new() },
            "moveLeftSteps": if eval.success { expanded.move_left_steps } else { 0 },
            "error": eval.error,
        })
    }

    /// 推送单个键入字符（完整执行模块级 11 个敏感进程与全局黑名单一票否决 + `#523` `AppScopeMode` 多态匹配）。
    pub fn push_key_char(&self, ch: char, active_process: &str) -> Option<MatchResult> {
        let mut guard = self.inner.lock().unwrap_or_else(|p| p.into_inner());
        let settings = guard.settings.clone();
        guard.matcher.push_char_with_policy(ch, active_process, &settings)
    }

    /// 访问内部 `#522` 非阻塞剪贴板握手状态机。
    pub fn with_handshake<R>(&self, f: impl FnOnce(&mut DeferredClipboardHandshake) -> R) -> R {
        let mut guard = self.inner.lock().unwrap_or_else(|p| p.into_inner());
        f(&mut guard.handshake)
    }
}

/// `t3k-text-expander` OCP 模块扩展实现（归属 `FaultDomain::CoreHost`）。
pub struct TextExpanderModule {
    manager: Arc<TextExpanderManager>,
}

impl Default for TextExpanderModule {
    fn default() -> Self {
        Self::new(Arc::new(TextExpanderManager::default()))
    }
}

impl TextExpanderModule {
    pub fn new(manager: Arc<TextExpanderManager>) -> Self {
        Self { manager }
    }

    pub fn manager(&self) -> &Arc<TextExpanderManager> {
        &self.manager
    }
}

impl FeatureModule for TextExpanderModule {
    fn descriptor(&self) -> ModuleDescriptor {
        ModuleDescriptor {
            id: MODULE_ID.to_string(),
            i18n_namespace: I18N_NAMESPACE.to_string(),
            fault_domain: FaultDomain::CoreHost,
            activation_policy: ActivationPolicy::LazyOnCommand,
            hotkeys: Vec::new(),
            config_sections: vec![ConfigSectionSpec {
                section_pointer: CONFIG_SECTION_POINTER.to_string(),
                schema_version: 1,
                defaults: self.manager.get_settings_json(),
            }],
            compat_dimensions: vec![
                CompatDimension::OsAndDesktopShell,
                CompatDimension::HighRateInputAndFullscreenGuard,
                CompatDimension::I18n16LocalesAndRtl,
                CompatDimension::PortableAndAtomicPersistence,
            ],
        }
    }

    fn register_rpc(&self, router: &mut RpcRouter) -> Result<(), RpcRegistrationError> {
        let mgr = Arc::clone(&self.manager);
        router.register_fn(MODULE_ID, "textExpander.getSettings", move |_req| {
            Ok(mgr.get_settings_json())
        })?;

        let mgr = Arc::clone(&self.manager);
        router.register_fn(MODULE_ID, "textExpander.updateSettings", move |req| {
            Ok(mgr.update_settings(&req.payload))
        })?;

        let mgr = Arc::clone(&self.manager);
        router.register_fn(MODULE_ID, "textExpander.listRules", move |_req| {
            Ok(mgr.list_rules_json())
        })?;

        let mgr = Arc::clone(&self.manager);
        router.register_fn(MODULE_ID, "textExpander.upsertRule", move |req| {
            Ok(mgr.upsert_rule(&req.payload))
        })?;

        let mgr = Arc::clone(&self.manager);
        router.register_fn(MODULE_ID, "textExpander.deleteRule", move |req| {
            let id = req
                .payload
                .get("id")
                .and_then(Value::as_str)
                .unwrap_or_default();
            Ok(mgr.delete_rule(id))
        })?;

        let mgr = Arc::clone(&self.manager);
        router.register_fn(MODULE_ID, "textExpander.toggleRule", move |req| {
            let id = req
                .payload
                .get("id")
                .and_then(Value::as_str)
                .unwrap_or_default();
            let enabled = req
                .payload
                .get("enabled")
                .and_then(Value::as_bool)
                .unwrap_or(true);
            Ok(mgr.toggle_rule(id, enabled))
        })?;

        let mgr = Arc::clone(&self.manager);
        router.register_fn(MODULE_ID, "textExpander.importRules", move |req| {
            Ok(mgr.import_rules(&req.payload))
        })?;

        let mgr = Arc::clone(&self.manager);
        router.register_fn(MODULE_ID, "textExpander.exportRules", move |_req| {
            Ok(mgr.export_rules_json())
        })?;

        let mgr = Arc::clone(&self.manager);
        router.register_fn(MODULE_ID, "textExpander.testRule", move |req| {
            if !req.payload.is_object() {
                return Err(RpcError::new("INVALID_PARAMS", "testRule requires JSON object"));
            }
            Ok(mgr.test_rule_json(&req.payload, current_local_datetime_win32()))
        })?;

        Ok(())
    }

    fn on_activate(&self) -> Result<(), String> {
        t3k_info!("[TextExpander] 模块已按需激活 (FaultDomain::CoreHost)");
        Ok(())
    }

    fn on_deactivate(&self) -> Result<(), String> {
        let mut guard = self.manager.inner.lock().unwrap_or_else(|p| p.into_inner());
        guard.matcher.clear();
        t3k_info!("[TextExpander] 模块已安全停用并清空滑动输入缓冲");
        Ok(())
    }
}

fn current_local_datetime_win32() -> LocalDateTime {
    #[cfg(windows)]
    {
        #[repr(C)]
        struct SystemTime {
            year: u16,
            month: u16,
            day_of_week: u16,
            day: u16,
            hour: u16,
            minute: u16,
            second: u16,
            milliseconds: u16,
        }
        #[link(name = "kernel32")]
        unsafe extern "system" {
            fn GetLocalTime(lpSystemTime: *mut SystemTime);
        }
        let mut st = SystemTime {
            year: 2026,
            month: 1,
            day_of_week: 0,
            day: 1,
            hour: 0,
            minute: 0,
            second: 0,
            milliseconds: 0,
        };
        unsafe {
            GetLocalTime(&mut st);
        }
        let unix_seconds = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_secs() as i64)
            .unwrap_or(0);
        LocalDateTime {
            year: i32::from(st.year),
            month: u32::from(st.month),
            day: u32::from(st.day),
            hour: u32::from(st.hour),
            minute: u32::from(st.minute),
            second: u32::from(st.second),
            weekday: i32::from(st.day_of_week % 7),
            unix_seconds,
        }
    }
    #[cfg(not(windows))]
    {
        LocalDateTime::default()
    }
}

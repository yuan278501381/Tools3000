//! `UpdateService` 门面与 `t3k-extension-sdk::FeatureModule` 接入实现（注册 `app.*` RPC）。

use std::sync::{Arc, Mutex};
use std::time::{SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use t3k_config::ConfigStore;
use t3k_extension_sdk::{
    ActivationPolicy, CompatDimension, ConfigSectionSpec, FaultDomain, FeatureModule,
    ModuleDescriptor, RpcError, RpcRegistrationError, RpcRouter,
};
use t3k_logging::t3k_info;

use crate::constants::{
    CFG_ANONYMOUS_UPDATE_PING, CFG_CHECK_UPDATES, CFG_DISMISSED_VERSION, CFG_FIRST_SEEN_UNIX,
    CFG_LAST_BUG_FEEDBACK_UNIX, CFG_LAST_SEEN_VERSION, CFG_LAST_UPDATE_ERROR_UNIX,
    CFG_RECEIVE_BETA_UPDATES, CFG_SHOW_CHANGELOG_ON_UPDATE, CFG_STAR_PROMPT_ACTIVE_DAYS,
    CFG_STAR_PROMPT_CORE_ACTIONS, CFG_STAR_PROMPT_LAST_SNOOZED_UNIX, CFG_STAR_PROMPT_SNOOZE_COUNT,
    CFG_STAR_PROMPT_STATE, CURRENT_APP_VERSION, STAR_PROMPT_GITHUB_REPO_URL, UPDATE_MODULE_ID,
};
use crate::rollout_policy::{
    is_newer_strict_release_semver, is_strict_prerelease_semver, normalize_strict_release_tag,
};
use crate::star_prompt::{
    StarPromptDecision, StarPromptPolicyInput, apply_star_prompt_action,
    evaluate_star_prompt_policy,
};
use crate::telemetry::{
    EnvInsightSnapshot, ModInsightSnapshot, PrivacyPingPreviewContext, build_privacy_ping_preview,
};

/// 更新状态快照。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct UpdateStateSnapshot {
    pub status: String,
    pub has_update: bool,
    pub is_portable: bool,
    pub current_version: String,
    pub latest_version: String,
    pub release_url: String,
    pub release_notes: String,
    pub asset_name: String,
    pub download_url: String,
    pub progress: u8,
    pub error: String,
    pub verification_detail: String,
    pub rollout_active: bool,
    pub rollout_percent: i32,
    pub rollout_halted: bool,
}

impl Default for UpdateStateSnapshot {
    fn default() -> Self {
        Self {
            status: "idle".to_string(),
            has_update: false,
            is_portable: false,
            current_version: CURRENT_APP_VERSION.to_string(),
            latest_version: String::new(),
            release_url: String::new(),
            release_notes: String::new(),
            asset_name: String::new(),
            download_url: String::new(),
            progress: 0,
            error: String::new(),
            verification_detail: String::new(),
            rollout_active: false,
            rollout_percent: 0,
            rollout_halted: false,
        }
    }
}

/// 更新检查执行器注入抽象（DIP，支持真实 WinHTTP 与离线测试桩）。
pub trait UpdateCheckProvider: Send + Sync {
    fn check(&self, force: bool, current: &UpdateStateSnapshot) -> UpdateStateSnapshot;
}

/// 默认离线只读检查桩（未注入外网传输器时安全保持零后台流量）。
pub struct NoopUpdateCheckProvider;

impl UpdateCheckProvider for NoopUpdateCheckProvider {
    fn check(&self, _force: bool, current: &UpdateStateSnapshot) -> UpdateStateSnapshot {
        let mut next = current.clone();
        if next.status == "idle" {
            next.status = "upToDate".to_string();
        }
        next
    }
}

/// 启动期升级更新日志展示决策。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ChangelogLaunchDecision {
    pub should_show: bool,
    pub should_persist_current_version: bool,
    pub previous_version: String,
    pub current_version: String,
}

/// 纯函数裁决启动期是否自动弹出离线 What's New。
pub fn evaluate_changelog_on_startup(
    current_version: &str,
    last_seen_version: &str,
    show_changelog_on_update: bool,
) -> ChangelogLaunchDecision {
    let cur = current_version.trim().to_string();
    let prev = last_seen_version.trim().to_string();
    if prev.is_empty() {
        return ChangelogLaunchDecision {
            should_show: false,
            should_persist_current_version: !cur.is_empty(),
            previous_version: String::new(),
            current_version: cur,
        };
    }
    let upgraded = is_newer_strict_release_semver(&cur, &prev);
    ChangelogLaunchDecision {
        should_show: upgraded && show_changelog_on_update,
        should_persist_current_version: upgraded && !show_changelog_on_update,
        previous_version: prev,
        current_version: cur,
    }
}

/// 更新领域服务门面。
pub struct UpdateService {
    config: Arc<ConfigStore>,
    state: Mutex<UpdateStateSnapshot>,
    checker: Mutex<Arc<dyn UpdateCheckProvider>>,
}

impl UpdateService {
    pub fn new(config: Arc<ConfigStore>) -> Self {
        Self {
            config,
            state: Mutex::new(UpdateStateSnapshot::default()),
            checker: Mutex::new(Arc::new(NoopUpdateCheckProvider)),
        }
    }

    pub fn set_check_provider(&self, provider: Arc<dyn UpdateCheckProvider>) {
        let mut guard = match self.checker.lock() {
            Ok(g) => g,
            Err(p) => p.into_inner(),
        };
        *guard = provider;
    }

    pub fn state_snapshot(&self) -> UpdateStateSnapshot {
        match self.state.lock() {
            Ok(g) => g.clone(),
            Err(p) => p.into_inner().clone(),
        }
    }

    pub fn set_state(&self, next: UpdateStateSnapshot) {
        let mut guard = match self.state.lock() {
            Ok(g) => g,
            Err(p) => p.into_inner(),
        };
        *guard = next;
    }

    pub fn check_for_updates(&self, force: bool) -> UpdateStateSnapshot {
        let current = self.state_snapshot();
        let provider = match self.checker.lock() {
            Ok(g) => Arc::clone(&g),
            Err(p) => Arc::clone(&p.into_inner()),
        };
        let next = provider.check(force, &current);
        self.set_state(next.clone());
        next
    }

    pub fn dismiss_current_update(&self) -> Result<bool, String> {
        let latest = self.state_snapshot().latest_version;
        if latest.is_empty() {
            return Ok(false);
        }
        let norm = normalize_strict_release_tag(&latest);
        let to_store = if norm.is_empty() { latest } else { norm };
        self.config
            .set_value(CFG_DISMISSED_VERSION, Value::String(to_store))
    }

    pub fn evaluate_star_prompt(&self, now_unix: i64) -> StarPromptDecision {
        let state = self.state_snapshot();
        let input = StarPromptPolicyInput {
            now_unix,
            first_seen_unix: self.config.get_or(CFG_FIRST_SEEN_UNIX, 0),
            active_days: self.config.get_or(CFG_STAR_PROMPT_ACTIVE_DAYS, 0),
            core_action_count: self.config.get_or(CFG_STAR_PROMPT_CORE_ACTIONS, 0),
            check_updates_enabled: self.config.get_or(CFG_CHECK_UPDATES, true),
            rollout_halted: state.rollout_halted,
            last_update_error_unix: self.config.get_or(CFG_LAST_UPDATE_ERROR_UNIX, 0),
            last_bug_feedback_unix: self.config.get_or(CFG_LAST_BUG_FEEDBACK_UNIX, 0),
            state: self.config.get_or(CFG_STAR_PROMPT_STATE, String::new()),
            snooze_count: self.config.get_or(CFG_STAR_PROMPT_SNOOZE_COUNT, 0),
            last_snoozed_unix: self.config.get_or(CFG_STAR_PROMPT_LAST_SNOOZED_UNIX, 0),
        };
        evaluate_star_prompt_policy(&input)
    }

    pub fn respond_star_prompt(
        &self,
        action: &str,
        now_unix: i64,
    ) -> Result<StarPromptDecision, String> {
        let current_snooze = self.config.get_or(CFG_STAR_PROMPT_SNOOZE_COUNT, 0);
        let transition = apply_star_prompt_action(action, current_snooze, now_unix)
            .map_err(str::to_string)?;
        self.config
            .set_value(CFG_STAR_PROMPT_STATE, Value::String(transition.next_state))?;
        self.config.set_value(
            CFG_STAR_PROMPT_SNOOZE_COUNT,
            Value::from(transition.next_snooze_count),
        )?;
        self.config.set_value(
            CFG_STAR_PROMPT_LAST_SNOOZED_UNIX,
            Value::from(transition.next_last_snoozed_unix),
        )?;
        Ok(self.evaluate_star_prompt(now_unix))
    }

    pub fn changelog_state(&self) -> ChangelogLaunchDecision {
        let last_seen: String = self.config.get_or(CFG_LAST_SEEN_VERSION, String::new());
        let show_on_update: bool = self.config.get_or(CFG_SHOW_CHANGELOG_ON_UPDATE, true);
        evaluate_changelog_on_startup(CURRENT_APP_VERSION, &last_seen, show_on_update)
    }

    pub fn mark_changelog_seen(&self) -> Result<bool, String> {
        self.config.set_value(
            CFG_LAST_SEEN_VERSION,
            Value::String(CURRENT_APP_VERSION.to_string()),
        )
    }

    pub fn privacy_ping_preview(&self, now_unix: i64) -> Value {
        let arch = if cfg!(target_arch = "aarch64") {
            "arm64"
        } else {
            "x64"
        };
        let env_snap = EnvInsightSnapshot {
            disk_topology: "ssd".to_string(),
            monitor_bucket: "1".to_string(),
            dpi_bucket: "100".to_string(),
            ram_bucket: "16".to_string(),
            theme: self
                .config
                .get_or("/general/theme", "system".to_string()),
            elevated: false,
        };
        let mod_snap = ModInsightSnapshot::default();
        let ui_lang = self
            .config
            .get_or("/general/language", "zh-CN".to_string());
        let pkg_channel = if self.state_snapshot().is_portable {
            "portable"
        } else {
            "setup"
        };
        let preview = build_privacy_ping_preview(
            &self.config,
            &PrivacyPingPreviewContext {
                now_unix,
                arch,
                os_class: "w11",
                ui_lang: &ui_lang,
                os_primary_lang: "zh-CN",
                pkg_channel,
                env_snap: &env_snap,
                mod_snap: &mod_snap,
            },
        );
        serde_json::to_value(preview).unwrap_or_else(|_| json!({}))
    }
}

fn unix_now() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0)
}

/// OCP `FeatureModule` 实现（默认惰性激活 `LazyOnCommand`，零冷启动重负载）。
pub struct UpdateFeatureModule {
    service: Arc<UpdateService>,
}

impl UpdateFeatureModule {
    pub fn new(service: Arc<UpdateService>) -> Self {
        Self { service }
    }

    pub fn service(&self) -> &Arc<UpdateService> {
        &self.service
    }
}

impl FeatureModule for UpdateFeatureModule {
    fn descriptor(&self) -> ModuleDescriptor {
        ModuleDescriptor {
            id: UPDATE_MODULE_ID.to_string(),
            i18n_namespace: "update".to_string(),
            fault_domain: FaultDomain::CoreHost,
            activation_policy: ActivationPolicy::LazyOnCommand,
            hotkeys: Vec::new(),
            config_sections: vec![ConfigSectionSpec {
                section_pointer: "/update".to_string(),
                schema_version: 1,
                defaults: json!({
                    "dismissedVersion": "",
                    "rolloutSeed": "",
                }),
            }],
            compat_dimensions: vec![
                CompatDimension::CrossArchAndPowerLifecycle,
                CompatDimension::EnterpriseProxyAndWinHttpCerts,
                CompatDimension::PortableAndAtomicPersistence,
            ],
        }
    }

    fn register_rpc(&self, router: &mut RpcRouter) -> Result<(), RpcRegistrationError> {
        let owner = UPDATE_MODULE_ID;

        let svc = Arc::clone(&self.service);
        router.register_fn(owner, "app.getVersion", move |_req| {
            let state = svc.state_snapshot();
            Ok(json!({
                "version": CURRENT_APP_VERSION,
                "isPreRelease": is_strict_prerelease_semver(CURRENT_APP_VERSION),
                "isPortable": state.is_portable,
                "arch": if cfg!(target_arch = "aarch64") { "arm64" } else { "x64" },
                "channel": if svc.config.get_or(CFG_RECEIVE_BETA_UPDATES, false) { "beta" } else { "stable" },
            }))
        })?;

        let svc = Arc::clone(&self.service);
        router.register_fn(owner, "app.getUpdateState", move |_req| {
            let snap = svc.state_snapshot();
            serde_json::to_value(snap).map_err(|e| RpcError::new("SERIALIZE_ERROR", e.to_string()))
        })?;

        let svc = Arc::clone(&self.service);
        router.register_fn(owner, "app.checkForUpdates", move |req| {
            let force = req
                .payload
                .get("force")
                .and_then(Value::as_bool)
                .unwrap_or(false);
            let snap = svc.check_for_updates(force);
            serde_json::to_value(snap).map_err(|e| RpcError::new("SERIALIZE_ERROR", e.to_string()))
        })?;

        let svc = Arc::clone(&self.service);
        router.register_fn(owner, "app.dismissUpdate", move |_req| {
            let changed = svc
                .dismiss_current_update()
                .map_err(|e| RpcError::new("CONFIG_ERROR", e))?;
            Ok(json!({ "success": true, "dismissed": changed }))
        })?;

        let svc = Arc::clone(&self.service);
        router.register_fn(owner, "app.getChangelogState", move |_req| {
            let decision = svc.changelog_state();
            serde_json::to_value(decision)
                .map_err(|e| RpcError::new("SERIALIZE_ERROR", e.to_string()))
        })?;

        let svc = Arc::clone(&self.service);
        router.register_fn(owner, "app.markChangelogSeen", move |_req| {
            let changed = svc
                .mark_changelog_seen()
                .map_err(|e| RpcError::new("CONFIG_ERROR", e))?;
            Ok(json!({ "success": true, "persisted": changed }))
        })?;

        let svc = Arc::clone(&self.service);
        router.register_fn(owner, "app.getStarPromptState", move |req| {
            let now = req
                .payload
                .get("nowUnix")
                .and_then(Value::as_i64)
                .unwrap_or_else(unix_now);
            let decision = svc.evaluate_star_prompt(now);
            Ok(json!({
                "decision": decision,
                "repoUrl": STAR_PROMPT_GITHUB_REPO_URL,
            }))
        })?;

        let svc = Arc::clone(&self.service);
        router.register_fn(owner, "app.respondStarPrompt", move |req| {
            let action = req
                .payload
                .get("action")
                .and_then(Value::as_str)
                .ok_or_else(|| RpcError::new("INVALID_PARAMS", "missing action"))?;
            let now = req
                .payload
                .get("nowUnix")
                .and_then(Value::as_i64)
                .unwrap_or_else(unix_now);
            let decision = svc
                .respond_star_prompt(action, now)
                .map_err(|e| RpcError::new("INVALID_ACTION", e))?;
            Ok(json!({
                "success": true,
                "decision": decision,
                "repoUrl": STAR_PROMPT_GITHUB_REPO_URL,
            }))
        })?;

        let svc = Arc::clone(&self.service);
        router.register_fn(owner, "app.getPrivacyPingPreview", move |req| {
            let now = req
                .payload
                .get("nowUnix")
                .and_then(Value::as_i64)
                .unwrap_or_else(unix_now);
            Ok(svc.privacy_ping_preview(now))
        })?;

        let svc = Arc::clone(&self.service);
        router.register_fn(owner, "app.getSystemInfo", move |_req| {
            Ok(json!({
                "appVersion": CURRENT_APP_VERSION,
                "arch": if cfg!(target_arch = "aarch64") { "arm64" } else { "x64" },
                "checkUpdates": svc.config.get_or(CFG_CHECK_UPDATES, true),
                "anonymousUpdatePing": svc.config.get_or(CFG_ANONYMOUS_UPDATE_PING, true),
            }))
        })?;

        Ok(())
    }

    fn on_activate(&self) -> Result<(), String> {
        t3k_info!("[INFO] t3k-update 模块已按需惰性激活");
        Ok(())
    }
}

//! `t3k-gesture` `FeatureModule` 声明与全部 `gesture.*` + `hotcorner.*` 强类型 RPC 路由注册器。
//!
//! 归属故障域：`FaultDomain::CoreHost`；激活策略：`ActivationPolicy::LazyOnCommand`。

use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use t3k_extension_sdk::{
    ActivationPolicy, CompatDimension, ConfigSectionSpec, FaultDomain, FeatureModule,
    ModuleDescriptor, RpcRegistrationError, RpcRouter,
};
use t3k_logging::t3k_info;

use crate::action::GestureAction;
use crate::constants::{
    DEFAULT_SHAPE_MATCH_THRESHOLD, GESTURE_CONFIG_POINTER, GESTURE_CONFIG_SCHEMA_VERSION,
    GESTURE_I18N_NAMESPACE, GESTURE_MODULE_ID, HOTCORNER_CONFIG_POINTER, MAX_CUSTOM_GESTURE_SHAPES,
    RPC_GESTURE_CANCEL_SCREEN_RECORD, RPC_GESTURE_DELETE_CUSTOM_SHAPE, RPC_GESTURE_EXPORT_PROFILE,
    RPC_GESTURE_GET_PROFILES, RPC_GESTURE_GET_SCOPE_RULES, RPC_GESTURE_GET_SETTINGS,
    RPC_GESTURE_GET_STATE, RPC_GESTURE_GET_STATUS, RPC_GESTURE_IGNORE_NEXT,
    RPC_GESTURE_IMPORT_PROFILE, RPC_GESTURE_LIST_SHAPES, RPC_GESTURE_PAUSE_FOR_MINUTES,
    RPC_GESTURE_REORDER_MAPPINGS, RPC_GESTURE_RESET_DEFAULT_PRESETS, RPC_GESTURE_SAVE_CUSTOM_SHAPE,
    RPC_GESTURE_SET_PAUSED, RPC_GESTURE_SET_RECORDING_MODE, RPC_GESTURE_SET_TRIGGER_BATCH,
    RPC_GESTURE_SET_TRIGGER_STATE, RPC_GESTURE_START_SCREEN_RECORD, RPC_GESTURE_TEST_RECOGNIZE,
    RPC_GESTURE_TOGGLE_PAUSE, RPC_GESTURE_UPDATE_PROFILE, RPC_GESTURE_UPDATE_SCOPE_RULES,
    RPC_GESTURE_UPDATE_SETTINGS, RPC_HOTCORNER_GET_SETTINGS, RPC_HOTCORNER_UPDATE_SETTINGS,
};
use crate::default_presets::{
    GESTURE_MIGRATION_FLAG_KEYS, PRO_RIGHT_CLICK_APP_PRESETS,
    create_v1725_default_profiles_map, create_v1725_factory_profile_by_name,
    migrate_and_backfill_profiles_from_config,
};
use crate::geometry::{ShapeSamplePoint, TrackPoint};
use crate::hot_corner::HotCornerState;
use crate::input_policy::{
    CloseTabFallbackPolicy, DEFAULT_PAUSE_CANCEL_MS, DEFAULT_TRAIL_OUTLINE_WIDTH_DIP,
    DEFAULT_TRAIL_WIDTH_DIP, GestureBypassModifier, GestureHudPosition, GestureTargetMode,
    clamp_trail_outline_width, clamp_trail_width,
};
use crate::profile::{
    GestureProfile, TriggerModeState, compute_active_trigger_mask,
    compute_bound_stroke_suffix_mask, compute_rocker_bound_flags, resolve_effective_action,
    resolve_effective_mapping,
};
use crate::recognizer::{GestureRecognizer, RecognizerConfig};
use crate::reinject_guard::{ReinjectFailureGuard, TriggerMode};
use crate::scope_rule::{ScopeRule, ScopeRuleEngine};
use crate::shapes::{
    CustomGestureShape, builtin_gesture_shapes, builtin_shape_to_json, compile_named_shape_template,
    format_shape_gesture_code, match_best_named_shape_template, normalize_raw_points_to_32,
    sanitize_custom_shape_id,
};

/// 一键「当前应用加入手势免打扰」操作结果（1:1 对齐 `v1.7.25` `QuickDisableAppResult::Status`）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum QuickDisableAppStatus {
    Added,
    Updated,
    AlreadyDisabled,
    ProtectedWindow,
    UnknownWindow,
}

/// 手势引擎运行时配置与状态快照（与原版 `config.json` `/gesture` 节 1:1 字段对齐）。
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct GestureSettingsSnapshot {
    pub enabled: bool,
    pub paused: bool,
    pub pause_until_epoch_ms: u64,
    pub ignore_next_count: u32,
    pub recording_mode: bool,
    pub screen_recording: bool,
    pub trigger_mode: TriggerMode,
    pub min_segment_distance: i32,
    pub shape_match_threshold: i32,
    pub enable_scribble_cancel: bool,
    pub show_trail: bool,
    #[serde(default = "default_true")]
    pub trail_fade_enabled: bool,
    #[serde(default = "default_true")]
    pub show_action_hint: bool,
    #[serde(default = "default_true")]
    pub auto_bypass_fullscreen: bool,
    #[serde(default = "default_true")]
    pub loop_virtual_desktop: bool,
    #[serde(default = "default_true")]
    pub auto_bypass_pro_right_click_apps: bool,
    #[serde(default)]
    pub target_mode: GestureTargetMode,
    #[serde(default)]
    pub initial_timeout_ms: i32,
    #[serde(default = "default_true")]
    pub pause_cancel_enabled: bool,
    #[serde(default = "default_pause_cancel_ms")]
    pub pause_cancel_ms: i32,
    #[serde(default = "default_true")]
    pub enable_rocker_gestures: bool,
    #[serde(default)]
    pub bypass_modifier: GestureBypassModifier,
    #[serde(default)]
    pub close_tab_fallback_policy: CloseTabFallbackPolicy,
    pub hud_position: GestureHudPosition,
    #[serde(default = "default_trail_color_mode")]
    pub trail_color_mode: String,
    #[serde(default = "default_trail_color")]
    pub trail_color: String,
    #[serde(default = "default_trail_width")]
    pub trail_width: f32,
    #[serde(default = "default_trail_outline_width")]
    pub trail_outline_width: f32,
    #[serde(default = "default_injected_mouse_policy")]
    pub injected_mouse_policy: String,
    #[serde(default = "default_web_search_engine")]
    pub web_search_engine: String,
    #[serde(default = "default_true")]
    pub replace_similar_tracks: bool,
    #[serde(default)]
    pub volume_feedback_sound: bool,
}

const fn default_true() -> bool {
    true
}

const fn default_pause_cancel_ms() -> i32 {
    DEFAULT_PAUSE_CANCEL_MS
}

fn default_trail_color_mode() -> String {
    "auto".to_string()
}

fn default_trail_color() -> String {
    "#3B82F6".to_string()
}

const fn default_trail_width() -> f32 {
    DEFAULT_TRAIL_WIDTH_DIP
}

const fn default_trail_outline_width() -> f32 {
    DEFAULT_TRAIL_OUTLINE_WIDTH_DIP
}

fn default_injected_mouse_policy() -> String {
    "auto".to_string()
}

fn default_web_search_engine() -> String {
    "bing".to_string()
}

impl Default for GestureSettingsSnapshot {
    fn default() -> Self {
        Self {
            enabled: true,
            paused: false,
            pause_until_epoch_ms: 0,
            ignore_next_count: 0,
            recording_mode: false,
            screen_recording: false,
            trigger_mode: TriggerMode::RightOnly,
            min_segment_distance: 24,
            shape_match_threshold: DEFAULT_SHAPE_MATCH_THRESHOLD,
            enable_scribble_cancel: true,
            show_trail: true,
            trail_fade_enabled: true,
            show_action_hint: true,
            auto_bypass_fullscreen: true,
            loop_virtual_desktop: true,
            auto_bypass_pro_right_click_apps: true,
            target_mode: GestureTargetMode::UnderPointer,
            initial_timeout_ms: 0,
            pause_cancel_enabled: true,
            pause_cancel_ms: DEFAULT_PAUSE_CANCEL_MS,
            enable_rocker_gestures: true,
            bypass_modifier: GestureBypassModifier::None,
            close_tab_fallback_policy: CloseTabFallbackPolicy::Passthrough,
            hud_position: GestureHudPosition::Bottom,
            trail_color_mode: default_trail_color_mode(),
            trail_color: default_trail_color(),
            trail_width: DEFAULT_TRAIL_WIDTH_DIP,
            trail_outline_width: DEFAULT_TRAIL_OUTLINE_WIDTH_DIP,
            injected_mouse_policy: default_injected_mouse_policy(),
            web_search_engine: default_web_search_engine(),
            replace_similar_tracks: true,
            volume_feedback_sound: false,
        }
    }
}

/// 宿主环境只读状态标记（远程桌面/虚拟机检测、当前提权态、提权配置态）。
#[derive(Debug, Clone, Copy, Default)]
pub struct GestureRuntimeEnvFlags {
    pub detected_virtual_or_remote_env: bool,
    pub elevated: bool,
    pub run_as_admin: bool,
}

type PersistHookFn = Arc<dyn Fn(&Value) + Send + Sync>;
pub type HotCornerMonitorsProviderFn = Arc<dyn Fn() -> Vec<crate::hot_corner::MonitorRectInfo> + Send + Sync>;

fn parse_trigger_mode_compat(v: &Value) -> Option<TriggerMode> {
    if let Ok(tm) = serde_json::from_value::<TriggerMode>(v.clone()) {
        return Some(tm);
    }
    let s = v.as_str()?.trim().to_ascii_lowercase();
    Some(match s.as_str() {
        "middle" | "middle_only" | "middleonly" => TriggerMode::MiddleOnly,
        "both" => TriggerMode::Both,
        "all" => TriggerMode::All,
        "x1" | "xbutton1" | "x1_only" | "x1only" => TriggerMode::X1Only,
        "x2" | "xbutton2" | "x2_only" | "x2only" => TriggerMode::X2Only,
        _ => TriggerMode::RightOnly,
    })
}

fn trigger_mode_to_button_str(mode: TriggerMode) -> &'static str {
    match mode {
        TriggerMode::RightOnly => "right",
        TriggerMode::MiddleOnly => "middle",
        TriggerMode::Both => "both",
        TriggerMode::All => "all",
        TriggerMode::X1Only => "x1",
        TriggerMode::X2Only => "x2",
    }
}

struct GestureHubInner {
    settings: GestureSettingsSnapshot,
    profiles: HashMap<String, GestureProfile>,
    custom_shapes: Vec<CustomGestureShape>,
    hot_corner: HotCornerState,
    migration_flags: HashMap<String, bool>,
    env_flags: GestureRuntimeEnvFlags,
}

impl Default for GestureHubInner {
    fn default() -> Self {
        let mut migration_flags = HashMap::new();
        for &k in GESTURE_MIGRATION_FLAG_KEYS {
            migration_flags.insert(k.to_string(), true);
        }
        Self {
            settings: GestureSettingsSnapshot::default(),
            profiles: create_v1725_default_profiles_map(),
            custom_shapes: Vec::new(),
            hot_corner: HotCornerState::default(),
            migration_flags,
            env_flags: GestureRuntimeEnvFlags::default(),
        }
    }
}

/// 鼠标手势共享运行时状态句柄（供 `GestureFeatureModule` RPC 与 P1 1000Hz 热路径零脑裂共享）。
pub struct GestureSharedState {
    inner: Mutex<GestureHubInner>,
    scope_engine: Arc<ScopeRuleEngine>,
    reinject_guard: Arc<ReinjectFailureGuard>,
    persist_hook: Mutex<Option<PersistHookFn>>,
    hotcorner_monitors_provider: Mutex<Option<HotCornerMonitorsProviderFn>>,
    enabled_atomic: AtomicBool,
    paused_atomic: AtomicBool,
    pause_until_epoch_ms_atomic: AtomicU64,
    revision: AtomicU64,
}

impl Default for GestureSharedState {
    fn default() -> Self {
        Self::new()
    }
}

impl GestureSharedState {
    pub fn new() -> Self {
        let defaults = GestureSettingsSnapshot::default();
        Self {
            inner: Mutex::new(GestureHubInner::default()),
            scope_engine: Arc::new(ScopeRuleEngine::new()),
            reinject_guard: Arc::new(ReinjectFailureGuard::new()),
            persist_hook: Mutex::new(None),
            hotcorner_monitors_provider: Mutex::new(None),
            enabled_atomic: AtomicBool::new(defaults.enabled),
            paused_atomic: AtomicBool::new(defaults.paused),
            pause_until_epoch_ms_atomic: AtomicU64::new(defaults.pause_until_epoch_ms),
            revision: AtomicU64::new(1),
        }
    }

    /// 绑定持久化回写钩子：任意设置/规则/Profile 变更均实时落盘至 `ConfigStore` `/gesture`。
    pub fn set_persist_hook(&self, hook: PersistHookFn) {
        *self.persist_hook.lock().unwrap_or_else(|e| e.into_inner()) = Some(hook);
    }

    /// 绑定活跃显示器拓扑探针（供 `hotcorner.getSettings` 返回 `detectedMonitors`）。
    pub fn set_hotcorner_monitors_provider(&self, provider: HotCornerMonitorsProviderFn) {
        *self
            .hotcorner_monitors_provider
            .lock()
            .unwrap_or_else(|e| e.into_inner()) = Some(provider);
    }

    /// 采样已连接的显示器拓扑 JSON 数组（供 `hotcorner.getSettings` 返回 `detectedMonitors`）。
    pub fn detected_monitors_json(&self) -> Vec<Value> {
        let prov = self
            .hotcorner_monitors_provider
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clone();
        let Some(cb) = prov else {
            return Vec::new();
        };
        cb().into_iter()
            .map(|m| {
                json!({
                    "id": m.id,
                    "deviceName": m.device_name,
                    "displayName": m.display_name,
                    "name": m.display_name,
                    "index": m.index,
                    "isPrimary": m.is_primary,
                    "rect": {
                        "x": m.rc_monitor.left,
                        "y": m.rc_monitor.top,
                        "w": m.rc_monitor.width(),
                        "h": m.rc_monitor.height(),
                        "left": m.rc_monitor.left,
                        "top": m.rc_monitor.top,
                        "right": m.rc_monitor.right,
                        "bottom": m.rc_monitor.bottom,
                    },
                    "dpiScale": m.dpi_scale,
                })
            })
            .collect()
    }

    /// 更新宿主环境状态标记（供 `gesture.getState` 向设置页回传）。
    pub fn set_runtime_env_flags(&self, flags: GestureRuntimeEnvFlags) {
        self.inner
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .env_flags = flags;
    }

    /// 立即序列化当前完整 `/gesture` 配置并通过持久化钩子落盘（持锁外调用防死锁）。
    pub fn persist_now(&self) {
        let hook = self
            .persist_hook
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clone();
        if let Some(cb) = hook {
            let full = self.to_full_config_json();
            cb(&full);
        }
    }

    /// 导出完整 `/gesture` 持久化 JSON（1:1 兼容 `v1.7.25` 与 Rust `config.json`）。
    pub fn to_full_config_json(&self) -> Value {
        let rules: Vec<Value> = self
            .scope_engine
            .get_rules()
            .iter()
            .map(ScopeRule::to_compat_json)
            .collect();
        let g = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        let mut profiles_vec: Vec<&GestureProfile> = g.profiles.values().collect();
        profiles_vec.sort_by(|a, b| {
            let a_def = a.name.eq_ignore_ascii_case("default");
            let b_def = b.name.eq_ignore_ascii_case("default");
            b_def
                .cmp(&a_def)
                .then_with(|| a.name.to_ascii_lowercase().cmp(&b.name.to_ascii_lowercase()))
        });
        let profiles_json: Vec<Value> = profiles_vec
            .iter()
            .map(|p| p.to_compat_json())
            .collect();
        let custom_shapes_json: Vec<Value> = g
            .custom_shapes
            .iter()
            .map(|c| {
                let pts: Vec<Value> = c.points.iter().map(|p| json!([p.x, p.y])).collect();
                json!({
                    "id": c.id,
                    "name": c.name,
                    "createdAt": c.created_at,
                    "points": pts,
                })
            })
            .collect();

        let mut root = serde_json::to_value(&g.settings).unwrap_or_else(|_| json!({}));
        if let Some(map) = root.as_object_mut() {
            map.insert("trailVisible".to_string(), json!(g.settings.show_trail));
            map.insert(
                "triggerButton".to_string(),
                json!(trigger_mode_to_button_str(g.settings.trigger_mode)),
            );
            map.insert("profiles".to_string(), Value::Array(profiles_json));
            map.insert("scopeRules".to_string(), Value::Array(rules));
            map.insert("customShapes".to_string(), Value::Array(custom_shapes_json));
            map.insert("hotCorners".to_string(), g.hot_corner.to_settings_json());
            for &flag_key in GESTURE_MIGRATION_FLAG_KEYS {
                let val = g.migration_flags.get(flag_key).copied().unwrap_or(true);
                map.insert(flag_key.to_string(), json!(val));
            }
        }
        root
    }

    /// 恢复指定或全部出厂 `v1.7.25` 世界级默认预置方案（返回恢复后的总映射数）。
    pub fn reset_default_presets(&self, profile_name: Option<&str>) -> usize {
        let total = {
            let mut g = self.inner.lock().unwrap_or_else(|e| e.into_inner());
            match profile_name.map(str::trim).filter(|s| !s.is_empty() && !s.eq_ignore_ascii_case("all")) {
                Some(target) => {
                    if let Some(fresh) = create_v1725_factory_profile_by_name(target) {
                        let count = fresh.mappings.len();
                        g.profiles.insert(fresh.name.clone(), fresh);
                        count
                    } else {
                        return 0;
                    }
                }
                None => {
                    let defaults = create_v1725_default_profiles_map();
                    let mut count = 0usize;
                    for (k, v) in defaults {
                        count += v.mappings.len();
                        g.profiles.insert(k, v);
                    }
                    count
                }
            }
        };
        self.scope_engine
            .set_browser_fallback_enabled(self.profile_snapshot("browser").is_some());
        self.bump_revision();
        self.persist_now();
        total
    }

    fn sync_atomics(&self, s: &GestureSettingsSnapshot) {
        self.enabled_atomic.store(s.enabled, Ordering::Release);
        self.paused_atomic.store(s.paused, Ordering::Release);
        self.pause_until_epoch_ms_atomic
            .store(s.pause_until_epoch_ms, Ordering::Release);
        self.bump_revision();
    }

    #[inline]
    pub fn bump_revision(&self) -> u64 {
        self.revision.fetch_add(1, Ordering::AcqRel) + 1
    }

    #[inline]
    pub fn revision(&self) -> u64 {
        self.revision.load(Ordering::Acquire)
    }

    /// 一次性从原版 `/gesture` JSON 对象全量加载配置、Profiles、ScopeRules 与 CustomShapes，
    /// 并自动运行 `v1.7.25` 幂等迁移与早期 Rust 缩水测试版无损补全（绝不覆写用户自定义改动）。
    pub fn load_from_config_json(&self, gesture_val: &Value) {
        let Some(obj) = gesture_val.as_object() else {
            return;
        };
        let mut should_persist = false;
        {
            let mut g = self.inner.lock().unwrap_or_else(|e| e.into_inner());
            apply_settings_patch_to_snapshot(&mut g.settings, obj);
            let mut had_saved_profiles = false;
            if let Some(arr) = obj.get("profiles").and_then(Value::as_array) {
                for item in arr {
                    if let Some(prof) = GestureProfile::from_json_compat(item)
                        && !prof.name.is_empty()
                    {
                        had_saved_profiles = true;
                        g.profiles.insert(prof.name.clone(), prof);
                    }
                }
            }
            if !g.profiles.contains_key("default") {
                g.profiles.insert("default".to_string(), GestureProfile::create_default_global());
            }
            let outcome = migrate_and_backfill_profiles_from_config(
                &mut g.profiles,
                obj,
                had_saved_profiles,
            );
            for &flag_key in GESTURE_MIGRATION_FLAG_KEYS {
                g.migration_flags.insert(flag_key.to_string(), true);
            }
            if outcome.profiles_mutated || (had_saved_profiles && outcome.flags_mutated) {
                should_persist = true;
            }

            if let Some(arr) = obj.get("customShapes").and_then(Value::as_array) {
                let mut loaded = Vec::new();
                for item in arr.iter().take(MAX_CUSTOM_GESTURE_SHAPES) {
                    if let Some(id_raw) = item.get("id").and_then(Value::as_str)
                        && let Some(id) = sanitize_custom_shape_id(id_raw)
                        && let Some(pts_arr) = item.get("points").and_then(Value::as_array)
                    {
                        let pts = parse_points_from_json(pts_arr);
                        if let Some(norm) = normalize_raw_points_to_32(&pts) {
                            let name = item
                                .get("name")
                                .and_then(Value::as_str)
                                .map(str::trim)
                                .filter(|s| !s.is_empty())
                                .unwrap_or(&id)
                                .to_string();
                            loaded.push(CustomGestureShape {
                                id,
                                name,
                                points: norm.to_vec(),
                                created_at: item
                                    .get("createdAt")
                                    .and_then(Value::as_i64)
                                    .unwrap_or(0),
                            });
                        }
                    }
                }
                g.custom_shapes = loaded;
            }
            if let Some(hc_val) = obj.get("hotCorners") {
                g.hot_corner.load_from_json(hc_val);
            }
            self.scope_engine
                .set_auto_bypass_fullscreen(g.settings.auto_bypass_fullscreen);
            self.scope_engine
                .set_browser_fallback_enabled(g.profiles.contains_key("browser"));
            self.sync_atomics(&g.settings);
        }
        if let Some(rules_val) = obj.get("scopeRules")
            && let Ok(rules) = serde_json::from_value::<Vec<ScopeRule>>(rules_val.clone())
        {
            self.scope_engine.set_rules(rules);
            self.bump_revision();
        }
        if should_persist {
            self.persist_now();
        }
    }

    pub fn compute_active_trigger_mask(&self) -> u32 {
        let g = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        compute_active_trigger_mask(g.settings.trigger_mode, &g.profiles)
    }

    pub fn compute_bound_stroke_suffix_mask(&self) -> u32 {
        let g = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        compute_bound_stroke_suffix_mask(&g.profiles)
    }

    pub fn compute_rocker_bindings_for_profile(
        &self,
        profile_name: Option<&str>,
    ) -> (bool, bool, bool, bool, bool) {
        let g = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        let prof = profile_name.and_then(|n| g.profiles.get(n));
        let global = g.profiles.get("default");
        let (rl, lr, rm, lm) = compute_rocker_bound_flags(prof, global);
        (g.settings.enable_rocker_gestures, rl, lr, rm, lm)
    }

    /// 完整映射解析（含 `instantExecute` 与 `silentToast` 元数据）。
    pub fn resolve_mapping(
        &self,
        profile_name: Option<&str>,
        gesture_code: &str,
    ) -> crate::profile::EffectiveMappingResult {
        let g = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        let profile = profile_name.and_then(|name| g.profiles.get(name));
        let global = g.profiles.get("default");
        resolve_effective_mapping(profile, global, gesture_code)
    }

    pub fn scope_engine(&self) -> &Arc<ScopeRuleEngine> {
        &self.scope_engine
    }

    pub fn reinject_guard(&self) -> &Arc<ReinjectFailureGuard> {
        &self.reinject_guard
    }

    /// 无锁快路径检查手势引擎总开关。
    pub fn is_enabled_atomic(&self) -> bool {
        self.enabled_atomic.load(Ordering::Acquire)
    }

    /// 无锁快路径检查当前原始暂停标记。
    pub fn is_paused_atomic(&self) -> bool {
        self.paused_atomic.load(Ordering::Acquire)
    }

    /// 无锁检查在指定时间戳（毫秒 epoch）是否处于暂停中（自动识别 `pauseForMinutes` 到期）。
    pub fn is_effectively_paused(&self, now_epoch_ms: u64) -> bool {
        if !self.paused_atomic.load(Ordering::Acquire) {
            return false;
        }
        let until = self.pause_until_epoch_ms_atomic.load(Ordering::Acquire);
        until == 0 || now_epoch_ms < until
    }

    /// 读取当前设置与运行时状态完整快照。
    pub fn settings_snapshot(&self) -> GestureSettingsSnapshot {
        self.inner
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .settings
            .clone()
    }

    /// 设置暂停状态并同步原子标记（供热键与托盘菜单联动）。
    pub fn set_paused(&self, paused: bool) {
        let mut g = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        g.settings.paused = paused;
        g.settings.pause_until_epoch_ms = 0;
        self.sync_atomics(&g.settings);
        self.bump_revision();
    }

    /// 切换会话级暂停状态（不修改持久化 `/gesture/enabled` 主开关），返回最新 `paused` 状态。
    pub fn toggle_paused(&self) -> bool {
        let mut g = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        let next = !g.settings.paused;
        g.settings.paused = next;
        g.settings.pause_until_epoch_ms = 0;
        self.sync_atomics(&g.settings);
        self.bump_revision();
        next
    }

    /// 切换全屏手势直绘录制态（支持捕获完成或超时自动退出）。
    pub fn set_screen_recording(&self, active: bool) {
        {
            let mut g = self.inner.lock().unwrap_or_else(|e| e.into_inner());
            if g.settings.screen_recording == active {
                return;
            }
            g.settings.screen_recording = active;
        }
        self.bump_revision();
    }

    /// 检查当前所有已启用预设中是否存在空白处左键双击 (`LDBL`) 规则。
    pub fn has_any_enabled_empty_space_double_click(&self) -> bool {
        let g = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        crate::double_click::has_any_enabled_empty_space_double_click_preset(&g.profiles)
    }

    /// 为指定激活 Profile 计算 4/8 方向斜向识别提示掩码。
    pub fn compute_profile_recognition_hints(
        &self,
        profile_name: Option<&str>,
        required_prefix: &str,
        trigger_mode: TriggerMode,
    ) -> crate::recognizer::ProfileRecognitionHints {
        let g = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        let app_prof = profile_name.and_then(|n| g.profiles.get(n));
        let def_prof = g.profiles.get("default");
        let right_enabled = app_prof
            .map(|p| p.get_trigger_state("right"))
            .or_else(|| def_prof.map(|p| p.get_trigger_state("right")))
            .unwrap_or(TriggerModeState::Enabled)
            != TriggerModeState::Disabled;
        let allow_bare = crate::input_policy::allows_bare_right_code_fallback(
            required_prefix,
            trigger_mode,
            right_enabled,
        );
        crate::recognizer::compute_effective_profile_recognition_hints(
            app_prof,
            def_prof,
            required_prefix,
            allow_bare,
        )
    }

    /// 将指定进程幂等写入 `/gesture/scopeRules` (`RuleEffect::Disable`) 并持久化落盘（1:1 对齐 `v1.7.25` 一键免打扰）。
    pub fn disable_gestures_for_process(&self, process_name: &str) -> QuickDisableAppStatus {
        let trimmed = process_name.trim();
        if trimmed.is_empty() {
            return QuickDisableAppStatus::UnknownWindow;
        }
        let low = trimmed.to_ascii_lowercase();
        if matches!(
            low.as_str(),
            "explorer.exe"
                | "shellexperiencehost.exe"
                | "searchhost.exe"
                | "startmenuexperiencehost.exe"
                | "tools3000.exe"
                | "tools3000_gpuihost.exe"
                | "tools3000_overlay.exe"
        ) {
            return QuickDisableAppStatus::ProtectedWindow;
        }

        let mut rules = self.scope_engine.get_rules();
        let mut status = QuickDisableAppStatus::Added;
        if let Some(existing) = rules.iter_mut().find(|r| {
            r.window_handle == 0
                && r.window_class.trim().is_empty()
                && r.window_title.trim().is_empty()
                && r.process_name.eq_ignore_ascii_case(trimmed)
        }) {
            if existing.enabled && existing.effect == crate::scope_rule::RuleEffect::Disable {
                return QuickDisableAppStatus::AlreadyDisabled;
            }
            existing.enabled = true;
            existing.effect = crate::scope_rule::RuleEffect::Disable;
            existing.profile_name.clear();
            status = QuickDisableAppStatus::Updated;
        } else {
            rules.insert(
                0,
                ScopeRule {
                    id: format!("quick_disable_{low}"),
                    name: trimmed.to_string(),
                    enabled: true,
                    process_name: trimmed.to_string(),
                    window_class: String::new(),
                    window_title: String::new(),
                    window_handle: 0,
                    match_mode: crate::scope_rule::MatchMode::Exact,
                    effect: crate::scope_rule::RuleEffect::Disable,
                    profile_name: String::new(),
                },
            );
        }
        self.scope_engine.set_rules(rules);
        self.bump_revision();
        self.persist_now();
        status
    }

    /// 若设置了 `ignoreNext`，原子递减计数并返回 `true` 以跳过本次手势。
    pub fn consume_ignore_next(&self) -> bool {
        let mut g = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        if g.settings.ignore_next_count > 0 {
            g.settings.ignore_next_count -= 1;
            return true;
        }
        false
    }

    /// 获取指定名称的 Profile 快照。
    pub fn profile_snapshot(&self, name: &str) -> Option<GestureProfile> {
        self.inner
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .profiles
            .get(name)
            .cloned()
    }

    /// 获取全量 Profiles 快照。
    pub fn profiles_snapshot(&self) -> HashMap<String, GestureProfile> {
        self.inner
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .profiles
            .clone()
    }

    /// 获取自定义曲线模板列表快照。
    pub fn custom_shapes_snapshot(&self) -> Vec<CustomGestureShape> {
        self.inner
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .custom_shapes
            .clone()
    }

    /// 获取触发角状态机快照。
    pub fn hot_corner_snapshot(&self) -> HotCornerState {
        self.inner
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .hot_corner
            .clone()
    }

    /// 按应用覆写 > 全局继承 SSOT 解析给定手势码的有效绑定动作。
    pub fn resolve_action(
        &self,
        profile_name: Option<&str>,
        gesture_code: &str,
    ) -> Option<GestureAction> {
        let g = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        let profile = profile_name.and_then(|name| g.profiles.get(name));
        let global = g.profiles.get("default");
        resolve_effective_action(profile, global, gesture_code)
    }

    /// 判断指定触发键（如 `"right"` / `"middle"`）在给定 Profile 中是否未被显式禁用。
    pub fn is_trigger_allowed_in_profile(
        &self,
        profile_name: Option<&str>,
        trigger_key: &str,
    ) -> bool {
        let g = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(name) = profile_name
            && let Some(prof) = g.profiles.get(name)
        {
            match prof.get_trigger_state(trigger_key) {
                TriggerModeState::Enabled => return true,
                TriggerModeState::Disabled => return false,
                TriggerModeState::Default => {}
            }
        }
        if let Some(global) = g.profiles.get("default") {
            return global.get_trigger_state(trigger_key) != TriggerModeState::Disabled;
        }
        true
    }
}

/// 鼠标手势与屏幕触发角功能模块。
pub struct GestureFeatureModule {
    shared: Arc<GestureSharedState>,
}

impl Default for GestureFeatureModule {
    fn default() -> Self {
        Self::new()
    }
}

impl GestureFeatureModule {
    pub fn new() -> Self {
        Self::with_shared_state(Arc::new(GestureSharedState::new()))
    }

    /// 使用外部共享 `GestureSharedState` 构造模块（供 P1 主宿主组合根与输入热路径共享同一事实源）。
    pub fn with_shared_state(shared: Arc<GestureSharedState>) -> Self {
        Self { shared }
    }

    pub fn shared_state(&self) -> &Arc<GestureSharedState> {
        &self.shared
    }

    pub fn settings_snapshot(&self) -> GestureSettingsSnapshot {
        self.shared.settings_snapshot()
    }

    pub fn shared_settings(&self) -> GestureSettingsSnapshot {
        self.shared.settings_snapshot()
    }

    pub fn is_paused_atomic(&self) -> bool {
        self.shared.is_paused_atomic()
    }

    pub fn scope_engine(&self) -> &Arc<ScopeRuleEngine> {
        self.shared.scope_engine()
    }

    pub fn reinject_guard(&self) -> &Arc<ReinjectFailureGuard> {
        self.shared.reinject_guard()
    }
}

fn apply_settings_patch_to_snapshot(
    s: &mut GestureSettingsSnapshot,
    obj: &serde_json::Map<String, Value>,
) {
    if let Some(v) = obj.get("enabled").and_then(Value::as_bool) {
        s.enabled = v;
    }
    if let Some(v) = obj
        .get("minSegmentDistance")
        .and_then(Value::as_i64)
        .or_else(|| {
            obj.get("recognizer")
                .and_then(|r| r.get("minSegmentDistance"))
                .and_then(Value::as_i64)
        })
    {
        s.min_segment_distance = (v as i32).clamp(8, 120);
    }
    if let Some(v) = obj.get("shapeMatchThreshold").and_then(Value::as_i64) {
        s.shape_match_threshold = (v as i32).clamp(50, 100);
    }
    if let Some(v) = obj.get("enableScribbleCancel").and_then(Value::as_bool) {
        s.enable_scribble_cancel = v;
    }
    if let Some(v) = obj
        .get("showTrail")
        .or_else(|| obj.get("trailVisible"))
        .and_then(Value::as_bool)
    {
        s.show_trail = v;
    }
    if let Some(v) = obj.get("trailFadeEnabled").and_then(Value::as_bool) {
        s.trail_fade_enabled = v;
    }
    if let Some(v) = obj.get("showActionHint").and_then(Value::as_bool) {
        s.show_action_hint = v;
    }
    if let Some(v) = obj.get("autoBypassFullscreen").and_then(Value::as_bool) {
        s.auto_bypass_fullscreen = v;
    }
    if let Some(v) = obj.get("loopVirtualDesktop").and_then(Value::as_bool) {
        s.loop_virtual_desktop = v;
    }
    if let Some(v) = obj
        .get("autoBypassProRightClickApps")
        .and_then(Value::as_bool)
    {
        s.auto_bypass_pro_right_click_apps = v;
    }
    if let Some(v) = obj.get("targetMode").and_then(Value::as_str) {
        s.target_mode = GestureTargetMode::parse(v);
    }
    if let Some(v) = obj.get("initialTimeoutMs").and_then(Value::as_i64) {
        s.initial_timeout_ms = (v as i32).clamp(0, 5000);
    }
    if let Some(v) = obj.get("pauseCancelEnabled").and_then(Value::as_bool) {
        s.pause_cancel_enabled = v;
    }
    if let Some(v) = obj.get("pauseCancelMs").and_then(Value::as_i64) {
        s.pause_cancel_ms = (v as i32).clamp(400, 2000);
    }
    if let Some(v) = obj.get("enableRockerGestures").and_then(Value::as_bool) {
        s.enable_rocker_gestures = v;
    }
    if let Some(v) = obj.get("bypassModifier").and_then(Value::as_str) {
        s.bypass_modifier = GestureBypassModifier::parse(v);
    }
    if let Some(v) = obj.get("closeTabFallbackPolicy").and_then(Value::as_str) {
        s.close_tab_fallback_policy = CloseTabFallbackPolicy::parse(v);
    }
    if let Some(v) = obj.get("hudPosition").and_then(Value::as_str) {
        s.hud_position = GestureHudPosition::parse(v);
    }
    if let Some(v) = obj.get("trailColorMode").and_then(Value::as_str) {
        let trimmed = v.trim().to_ascii_lowercase();
        s.trail_color_mode = if trimmed == "custom" {
            "custom".to_string()
        } else {
            "auto".to_string()
        };
    }
    if let Some(v) = obj.get("trailColor").and_then(Value::as_str) {
        let trimmed = v.trim();
        if !trimmed.is_empty() {
            s.trail_color = trimmed.to_string();
        }
    }
    if let Some(v) = obj.get("trailWidth").and_then(Value::as_f64) {
        s.trail_width = clamp_trail_width(v as f32);
    }
    if let Some(v) = obj.get("trailOutlineWidth").and_then(Value::as_f64) {
        s.trail_outline_width = clamp_trail_outline_width(v as f32);
    }
    if let Some(v) = obj.get("injectedMousePolicy").and_then(Value::as_str) {
        let lower = v.trim().to_ascii_lowercase();
        s.injected_mouse_policy = match lower.as_str() {
            "always" | "allow" | "on" | "true" => "always".to_string(),
            "off" | "ignore" | "never" | "false" => "off".to_string(),
            _ => "auto".to_string(),
        };
    }
    if let Some(v) = obj.get("webSearchEngine").and_then(Value::as_str) {
        let trimmed = v.trim();
        if !trimmed.is_empty() {
            s.web_search_engine = trimmed.to_string();
        }
    }
    if let Some(v) = obj.get("replaceSimilarTracks").and_then(Value::as_bool) {
        s.replace_similar_tracks = v;
    }
    if let Some(v) = obj.get("volumeFeedbackSound").and_then(Value::as_bool) {
        s.volume_feedback_sound = v;
    }
    if let Some(tm_val) = obj
        .get("triggerMode")
        .or_else(|| obj.get("triggerButton"))
        && let Some(tm) = parse_trigger_mode_compat(tm_val)
    {
        s.trigger_mode = tm;
    }
}

fn parse_points_from_json(arr: &[Value]) -> Vec<ShapeSamplePoint> {
    let mut out = Vec::with_capacity(arr.len().min(1024));
    for item in arr.iter().take(1024) {
        if let Some(pair) = item.as_array()
            && pair.len() >= 2
            && let (Some(x), Some(y)) = (pair[0].as_f64(), pair[1].as_f64())
            && x.is_finite()
            && y.is_finite()
        {
            out.push(ShapeSamplePoint::new(x, y));
        } else if let Some(obj) = item.as_object()
            && let (Some(x), Some(y)) = (
                obj.get("x").and_then(Value::as_f64),
                obj.get("y").and_then(Value::as_f64),
            )
            && x.is_finite()
            && y.is_finite()
        {
            out.push(ShapeSamplePoint::new(x, y));
        }
    }
    out
}

impl FeatureModule for GestureFeatureModule {
    fn descriptor(&self) -> ModuleDescriptor {
        ModuleDescriptor {
            id: GESTURE_MODULE_ID.to_string(),
            i18n_namespace: GESTURE_I18N_NAMESPACE.to_string(),
            fault_domain: FaultDomain::CoreHost,
            activation_policy: ActivationPolicy::LazyOnCommand,
            hotkeys: Vec::new(),
            config_sections: vec![
                ConfigSectionSpec {
                    section_pointer: GESTURE_CONFIG_POINTER.to_string(),
                    schema_version: GESTURE_CONFIG_SCHEMA_VERSION,
                    defaults: serde_json::to_value(GestureSettingsSnapshot::default())
                        .unwrap_or_else(|_| json!({})),
                },
                ConfigSectionSpec {
                    section_pointer: HOTCORNER_CONFIG_POINTER.to_string(),
                    schema_version: GESTURE_CONFIG_SCHEMA_VERSION,
                    defaults: HotCornerState::default().to_settings_json(),
                },
            ],
            compat_dimensions: vec![
                CompatDimension::DisplayTopologyAndVirtualDesktop,
                CompatDimension::HighRateInputAndFullscreenGuard,
                CompatDimension::CrossArchAndPowerLifecycle,
                CompatDimension::I18n16LocalesAndRtl,
            ],
        }
    }

    fn register_rpc(&self, router: &mut RpcRouter) -> Result<(), RpcRegistrationError> {
        // 1. gesture.togglePause
        {
            let shared = Arc::clone(&self.shared);
            router.register_fn(GESTURE_MODULE_ID, RPC_GESTURE_TOGGLE_PAUSE, move |_req| {
                let mut g = shared.inner.lock().unwrap_or_else(|e| e.into_inner());
                g.settings.paused = !g.settings.paused;
                g.settings.pause_until_epoch_ms = 0;
                shared.sync_atomics(&g.settings);
                Ok(json!({ "paused": g.settings.paused }))
            })?;
        }

        // 2. gesture.getProfiles（1:1 对齐原版 C++ 返回 JSON Array，default/global 置首，动作含 compat 字段）
        {
            let shared = Arc::clone(&self.shared);
            router.register_fn(GESTURE_MODULE_ID, RPC_GESTURE_GET_PROFILES, move |_req| {
                let g = shared.inner.lock().unwrap_or_else(|e| e.into_inner());
                let mut profiles: Vec<&GestureProfile> = g.profiles.values().collect();
                profiles.sort_by(|a, b| {
                    let a_def = a.name.eq_ignore_ascii_case("default")
                        || a.name.eq_ignore_ascii_case("global");
                    let b_def = b.name.eq_ignore_ascii_case("default")
                        || b.name.eq_ignore_ascii_case("global");
                    b_def
                        .cmp(&a_def)
                        .then_with(|| a.name.to_ascii_lowercase().cmp(&b.name.to_ascii_lowercase()))
                });
                let arr: Vec<Value> = profiles.iter().map(|p| p.to_compat_json()).collect();
                Ok(Value::Array(arr))
            })?;
        }

        // 3-5. gesture.getState / getSettings / getStatus
        for method in [
            RPC_GESTURE_GET_STATE,
            RPC_GESTURE_GET_SETTINGS,
            RPC_GESTURE_GET_STATUS,
        ] {
            let shared = Arc::clone(&self.shared);
            router.register_fn(GESTURE_MODULE_ID, method, move |_req| {
                let now_ms = std::time::SystemTime::now()
                    .duration_since(std::time::UNIX_EPOCH)
                    .map(|d| d.as_millis() as u64)
                    .unwrap_or(0);
                let mut g = shared.inner.lock().unwrap_or_else(|e| e.into_inner());
                if g.settings.paused
                    && g.settings.pause_until_epoch_ms > 0
                    && now_ms >= g.settings.pause_until_epoch_ms
                {
                    g.settings.paused = false;
                    g.settings.pause_until_epoch_ms = 0;
                    shared.sync_atomics(&g.settings);
                }
                let rem_ms = if g.settings.paused && g.settings.pause_until_epoch_ms > now_ms {
                    g.settings.pause_until_epoch_ms.saturating_sub(now_ms)
                } else {
                    0
                };
                let rem_sec = rem_ms.div_ceil(1000);
                let mut val = serde_json::to_value(&g.settings).unwrap_or_else(|_| json!({}));
                val["active"] = json!(g.settings.enabled && !g.settings.paused);
                val["ignoreNext"] = json!(g.settings.ignore_next_count > 0);
                val["pauseRemainingMs"] = json!(rem_ms);
                val["pauseRemainingSec"] = json!(rem_sec);
                val["pauseRemainingSeconds"] = json!(rem_sec);
                val["pausedUntilMs"] = json!(g.settings.pause_until_epoch_ms);
                val["trailVisible"] = json!(g.settings.show_trail);
                val["triggerButton"] = json!(trigger_mode_to_button_str(g.settings.trigger_mode));
                val["reinjectTrippedMask"] = json!(shared.reinject_guard.tripped_button_mask());
                val["proRightClickPresetApps"] =
                    serde_json::to_value(PRO_RIGHT_CLICK_APP_PRESETS).unwrap_or_else(|_| json!([]));
                val["detectedVirtualOrRemoteEnv"] = json!(g.env_flags.detected_virtual_or_remote_env);
                val["elevated"] = json!(g.env_flags.elevated);
                val["runAsAdmin"] = json!(g.env_flags.run_as_admin);
                Ok(val)
            })?;
        }

        // 6. gesture.pauseForMinutes（minutes == 0 表示立即恢复，对齐 GPUI 按钮与 v1.7.25）
        {
            let shared = Arc::clone(&self.shared);
            router.register_fn(GESTURE_MODULE_ID, RPC_GESTURE_PAUSE_FOR_MINUTES, move |req| {
                let raw_mins = req.payload.get("minutes").and_then(Value::as_u64);
                if raw_mins == Some(0) {
                    let mut g = shared.inner.lock().unwrap_or_else(|e| e.into_inner());
                    g.settings.paused = false;
                    g.settings.pause_until_epoch_ms = 0;
                    g.settings.ignore_next_count = 0;
                    shared.sync_atomics(&g.settings);
                    return Ok(json!({
                        "success": true,
                        "paused": false,
                        "pauseUntilEpochMs": 0,
                        "pauseRemainingSec": 0,
                    }));
                }
                let mins = raw_mins.unwrap_or(5).clamp(1, 24 * 60);
                let now_ms = std::time::SystemTime::now()
                    .duration_since(std::time::UNIX_EPOCH)
                    .map(|d| d.as_millis() as u64)
                    .unwrap_or(0);
                let mut g = shared.inner.lock().unwrap_or_else(|e| e.into_inner());
                g.settings.paused = true;
                g.settings.pause_until_epoch_ms = now_ms.saturating_add(mins * 60_000);
                shared.sync_atomics(&g.settings);
                Ok(json!({
                    "success": true,
                    "paused": true,
                    "pauseUntilEpochMs": g.settings.pause_until_epoch_ms,
                    "pauseRemainingSec": mins * 60,
                }))
            })?;
        }

        // 7. gesture.ignoreNext（支持 count: 0 或 enabled: false 取消）
        {
            let shared = Arc::clone(&self.shared);
            router.register_fn(GESTURE_MODULE_ID, RPC_GESTURE_IGNORE_NEXT, move |req| {
                let explicit_disable =
                    req.payload.get("enabled").and_then(Value::as_bool) == Some(false)
                        || req.payload.get("count").and_then(Value::as_u64) == Some(0);
                let count = if explicit_disable {
                    0
                } else {
                    req.payload
                        .get("count")
                        .and_then(Value::as_u64)
                        .unwrap_or(1)
                        .clamp(1, 10) as u32
                };
                let mut g = shared.inner.lock().unwrap_or_else(|e| e.into_inner());
                g.settings.ignore_next_count = count;
                shared.bump_revision();
                Ok(json!({
                    "success": true,
                    "ignoreNext": count > 0,
                    "ignoreNextCount": count,
                }))
            })?;
        }

        // 8. gesture.exportProfile（同时兼容 profileId / profileName / profile）
        {
            let shared = Arc::clone(&self.shared);
            router.register_fn(GESTURE_MODULE_ID, RPC_GESTURE_EXPORT_PROFILE, move |req| {
                let name = req
                    .payload
                    .get("profileName")
                    .or_else(|| req.payload.get("profileId"))
                    .or_else(|| req.payload.get("profile"))
                    .and_then(Value::as_str)
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .unwrap_or("default");
                let g = shared.inner.lock().unwrap_or_else(|e| e.into_inner());
                match g.profiles.get(name) {
                    Some(prof) => Ok(json!({
                        "success": true,
                        "exportedCount": prof.mappings.len(),
                        "profile": prof.to_compat_json(),
                    })),
                    None => Ok(json!({ "success": false, "error": "profile not found" })),
                }
            })?;
        }

        // 9. gesture.importProfile（兼容 compat JSON 与 merge/replace 模式，并落盘）
        {
            let shared = Arc::clone(&self.shared);
            router.register_fn(GESTURE_MODULE_ID, RPC_GESTURE_IMPORT_PROFILE, move |req| {
                let target_val = req.payload.get("profile").unwrap_or(&req.payload);
                let mode = req
                    .payload
                    .get("mode")
                    .and_then(Value::as_str)
                    .unwrap_or("replace");
                let parsed = GestureProfile::from_json_compat(target_val)
                    .or_else(|| serde_json::from_value::<GestureProfile>(target_val.clone()).ok());
                match parsed {
                    Some(prof) if !prof.name.trim().is_empty() => {
                        let name = prof.name.clone();
                        let imported_count = prof.mappings.len();
                        {
                            let mut g = shared.inner.lock().unwrap_or_else(|e| e.into_inner());
                            if mode.eq_ignore_ascii_case("merge")
                                && let Some(existing) = g.profiles.get_mut(&name)
                            {
                                for m in prof.mappings {
                                    existing.add_mapping(m);
                                }
                                for (k, st) in prof.trigger_states {
                                    existing.set_trigger_state(k, st);
                                }
                            } else {
                                g.profiles.insert(name.clone(), prof);
                            }
                            shared
                                .scope_engine
                                .set_browser_fallback_enabled(g.profiles.contains_key("browser"));
                        }
                        shared.bump_revision();
                        shared.persist_now();
                        Ok(json!({
                            "success": true,
                            "profileName": name,
                            "importedMappings": imported_count,
                        }))
                    }
                    _ => Ok(json!({ "success": false, "error": "invalid profile payload" })),
                }
            })?;
        }

        // 10. gesture.listShapes
        {
            let shared = Arc::clone(&self.shared);
            router.register_fn(GESTURE_MODULE_ID, RPC_GESTURE_LIST_SHAPES, move |_req| {
                let mut list: Vec<Value> = builtin_gesture_shapes()
                    .iter()
                    .map(builtin_shape_to_json)
                    .collect();
                let g = shared.inner.lock().unwrap_or_else(|e| e.into_inner());
                for c in &g.custom_shapes {
                    let pts: Vec<Value> = c.points.iter().map(|p| json!([p.x, p.y])).collect();
                    list.push(json!({
                        "id": c.id,
                        "code": format_shape_gesture_code(&c.id),
                        "name": c.name,
                        "builtin": false,
                        "createdAt": c.created_at,
                        "points": pts,
                    }));
                }
                Ok(json!({ "shapes": list }))
            })?;
        }

        // 11. gesture.saveCustomShape
        {
            let shared = Arc::clone(&self.shared);
            router.register_fn(GESTURE_MODULE_ID, RPC_GESTURE_SAVE_CUSTOM_SHAPE, move |req| {
                let explicit_id = req
                    .payload
                    .get("id")
                    .and_then(Value::as_str)
                    .map(str::trim)
                    .filter(|s| !s.is_empty());
                let pts_arr = req
                    .payload
                    .get("points")
                    .and_then(Value::as_array)
                    .map(|a| parse_points_from_json(a))
                    .unwrap_or_default();
                let Some(norm32) = normalize_raw_points_to_32(&pts_arr) else {
                    return Ok(json!({ "success": false, "error": "insufficient shape points" }));
                };
                let raw_name = req
                    .payload
                    .get("name")
                    .and_then(Value::as_str)
                    .map(str::trim)
                    .filter(|s| !s.is_empty());

                let assigned_id = {
                    let mut g = shared.inner.lock().unwrap_or_else(|e| e.into_inner());
                    let id = if let Some(raw_id) = explicit_id {
                        let Some(clean) = sanitize_custom_shape_id(raw_id) else {
                            return Ok(json!({ "success": false, "error": "invalid shape id" }));
                        };
                        g.custom_shapes.retain(|c| c.id != clean);
                        clean
                    } else {
                        let base = raw_name
                            .and_then(sanitize_custom_shape_id)
                            .unwrap_or_else(|| "shape".to_string());
                        let mut seq = g.custom_shapes.len() + 1;
                        let mut cand = format!("{base}_{seq}");
                        while g.custom_shapes.iter().any(|c| c.id == cand) {
                            seq += 1;
                            cand = format!("{base}_{seq}");
                        }
                        cand
                    };
                    if g.custom_shapes.len() >= MAX_CUSTOM_GESTURE_SHAPES {
                        return Ok(json!({ "success": false, "error": "custom shape limit reached" }));
                    }
                    let final_name = raw_name.unwrap_or(&id).to_string();
                    let shape = CustomGestureShape {
                        id: id.clone(),
                        name: final_name,
                        points: norm32.to_vec(),
                        created_at: req
                            .payload
                            .get("createdAt")
                            .and_then(Value::as_i64)
                            .unwrap_or(0),
                    };
                    g.custom_shapes.push(shape);
                    id
                };
                shared.bump_revision();
                shared.persist_now();
                Ok(json!({
                    "success": true,
                    "id": assigned_id,
                    "code": format_shape_gesture_code(&assigned_id)
                }))
            })?;
        }

        // 12. gesture.deleteCustomShape
        {
            let shared = Arc::clone(&self.shared);
            router.register_fn(GESTURE_MODULE_ID, RPC_GESTURE_DELETE_CUSTOM_SHAPE, move |req| {
                let raw_id = req
                    .payload
                    .as_str()
                    .or_else(|| req.payload.get("id").and_then(Value::as_str))
                    .unwrap_or_default();
                let removed = {
                    let mut g = shared.inner.lock().unwrap_or_else(|e| e.into_inner());
                    let before = g.custom_shapes.len();
                    g.custom_shapes.retain(|c| !c.id.eq_ignore_ascii_case(raw_id));
                    g.custom_shapes.len() != before
                };
                if removed {
                    shared.bump_revision();
                    shared.persist_now();
                }
                Ok(json!({ "success": removed }))
            })?;
        }

        // 13. gesture.testRecognize（同时支持 GPUI 沙盒 `{ code, profileId }` 查表与原始 `{ points }` 识别）
        {
            let shared = Arc::clone(&self.shared);
            router.register_fn(GESTURE_MODULE_ID, RPC_GESTURE_TEST_RECOGNIZE, move |req| {
                let profile_id = req
                    .payload
                    .get("profileId")
                    .or_else(|| req.payload.get("profileName"))
                    .or_else(|| req.payload.get("profile"))
                    .and_then(Value::as_str)
                    .map(str::trim)
                    .filter(|s| !s.is_empty());

                if let Some(code_raw) = req
                    .payload
                    .get("code")
                    .or_else(|| req.payload.get("gestureCode"))
                    .and_then(Value::as_str)
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                {
                    let res = shared.resolve_mapping(profile_id, code_raw);
                    let active = res.is_active();
                    let action_val = res
                        .mapping
                        .as_ref()
                        .map(|m| m.action.to_compat_json())
                        .unwrap_or(Value::Null);
                    return Ok(json!({
                        "code": code_raw,
                        "matched": active,
                        "profileName": res.source_profile_name,
                        "action": action_val,
                        "directionCode": code_raw,
                        "shapeMatch": Value::Null,
                    }));
                }

                let pts = req
                    .payload
                    .get("points")
                    .and_then(Value::as_array)
                    .map(|a| {
                        parse_points_from_json(a)
                            .into_iter()
                            .map(|p| TrackPoint::new(p.x.round() as i32, p.y.round() as i32))
                            .collect::<Vec<_>>()
                    })
                    .unwrap_or_default();
                let dpi_scale = req
                    .payload
                    .get("dpiScale")
                    .and_then(Value::as_f64)
                    .unwrap_or(1.0);
                let (dir_code, shape_hit) = {
                    let g = shared.inner.lock().unwrap_or_else(|e| e.into_inner());
                    let mut rec = GestureRecognizer::new(RecognizerConfig {
                        min_segment_distance: g.settings.min_segment_distance,
                        enable_scribble_cancel: g.settings.enable_scribble_cancel,
                        dpi_scale,
                        ..RecognizerConfig::default()
                    });
                    for p in &pts {
                        rec.add_point(p.x, p.y);
                    }
                    let dir_code = rec.finalize().map(|r| r.code);

                    let mut shape_templates = Vec::new();
                    for spec in builtin_gesture_shapes() {
                        if let Some(t) =
                            compile_named_shape_template(spec.code, spec.id, &g.custom_shapes)
                        {
                            shape_templates.push(t);
                        }
                    }
                    for c in &g.custom_shapes {
                        if let Some(t) = compile_named_shape_template(
                            format_shape_gesture_code(&c.id),
                            &c.id,
                            &g.custom_shapes,
                        ) {
                            shape_templates.push(t);
                        }
                    }
                    let shape_hit = match_best_named_shape_template(
                        &pts,
                        &shape_templates,
                        g.settings.shape_match_threshold,
                        g.settings.min_segment_distance,
                        dpi_scale,
                    );
                    (dir_code, shape_hit)
                };
                let lookup_code = shape_hit
                    .as_ref()
                    .map(|s| s.code.as_str())
                    .or(dir_code.as_deref());
                let (matched, prof_name, action_val) = if let Some(c) = lookup_code {
                    let res = shared.resolve_mapping(profile_id, c);
                    (
                        res.is_active(),
                        res.source_profile_name,
                        res.mapping
                            .as_ref()
                            .map(|m| m.action.to_compat_json())
                            .unwrap_or(Value::Null),
                    )
                } else {
                    (false, String::new(), Value::Null)
                };
                Ok(json!({
                    "code": lookup_code.unwrap_or(""),
                    "matched": matched,
                    "profileName": prof_name,
                    "action": action_val,
                    "directionCode": dir_code,
                    "shapeMatch": shape_hit,
                }))
            })?;
        }

        // 14. gesture.updateSettings（1:1 兼容原版全部设置项与别名，修改后立即落盘）
        {
            let shared = Arc::clone(&self.shared);
            router.register_fn(GESTURE_MODULE_ID, RPC_GESTURE_UPDATE_SETTINGS, move |req| {
                let Some(obj) = req.payload.as_object() else {
                    return Ok(json!({ "success": false }));
                };
                {
                    let mut g = shared.inner.lock().unwrap_or_else(|e| e.into_inner());
                    apply_settings_patch_to_snapshot(&mut g.settings, obj);
                    shared
                        .scope_engine
                        .set_auto_bypass_fullscreen(g.settings.auto_bypass_fullscreen);
                    shared.sync_atomics(&g.settings);
                }
                shared.persist_now();
                Ok(json!({ "success": true }))
            })?;
        }

        // 15. gesture.updateProfile（兼容原版 C++ 动作与 Rust serde 格式，修改后立即落盘）
        {
            let shared = Arc::clone(&self.shared);
            router.register_fn(GESTURE_MODULE_ID, RPC_GESTURE_UPDATE_PROFILE, move |req| {
                let parsed = GestureProfile::from_json_compat(&req.payload)
                    .or_else(|| serde_json::from_value::<GestureProfile>(req.payload.clone()).ok());
                match parsed {
                    Some(prof) if !prof.name.trim().is_empty() => {
                        {
                            let mut g = shared.inner.lock().unwrap_or_else(|e| e.into_inner());
                            g.profiles.insert(prof.name.clone(), prof);
                            shared
                                .scope_engine
                                .set_browser_fallback_enabled(g.profiles.contains_key("browser"));
                        }
                        shared.bump_revision();
                        shared.persist_now();
                        Ok(json!({ "success": true }))
                    }
                    _ => Ok(json!({ "success": false, "error": "invalid profile" })),
                }
            })?;
        }

        // 16. gesture.setTriggerState（兼容 profile/profileName/profileId 与 trigger/triggerKey，修改后立即落盘）
        {
            let shared = Arc::clone(&self.shared);
            router.register_fn(GESTURE_MODULE_ID, RPC_GESTURE_SET_TRIGGER_STATE, move |req| {
                let prof_name = req
                    .payload
                    .get("profile")
                    .or_else(|| req.payload.get("profileName"))
                    .or_else(|| req.payload.get("profileId"))
                    .and_then(Value::as_str)
                    .unwrap_or("default");
                let key = req
                    .payload
                    .get("trigger")
                    .or_else(|| req.payload.get("triggerKey"))
                    .and_then(Value::as_str)
                    .unwrap_or_default();
                let st = TriggerModeState::parse_str(
                    req.payload
                        .get("state")
                        .and_then(Value::as_str)
                        .unwrap_or("default"),
                );
                let ok = {
                    let mut g = shared.inner.lock().unwrap_or_else(|e| e.into_inner());
                    if let Some(prof) = g.profiles.get_mut(prof_name)
                        && !key.is_empty()
                    {
                        prof.set_trigger_state(key, st);
                        true
                    } else {
                        false
                    }
                };
                if ok {
                    shared.bump_revision();
                    shared.persist_now();
                }
                Ok(json!({ "success": ok }))
            })?;
        }

        // 17. gesture.setTriggerBatch（同时兼容 `{ states: {...} }` 与 GPUI `{ profile, state: "default" }`，修改后立即落盘）
        {
            let shared = Arc::clone(&self.shared);
            router.register_fn(GESTURE_MODULE_ID, RPC_GESTURE_SET_TRIGGER_BATCH, move |req| {
                let prof_name = req
                    .payload
                    .get("profile")
                    .or_else(|| req.payload.get("profileName"))
                    .or_else(|| req.payload.get("profileId"))
                    .and_then(Value::as_str)
                    .unwrap_or("default");
                let ok = {
                    let mut g = shared.inner.lock().unwrap_or_else(|e| e.into_inner());
                    if let Some(prof) = g.profiles.get_mut(prof_name) {
                        if let Some(states) = req.payload.get("states").and_then(Value::as_object) {
                            for (k, v) in states {
                                if let Some(s) = v.as_str() {
                                    prof.set_trigger_state(k.clone(), TriggerModeState::parse_str(s));
                                }
                            }
                            true
                        } else if let Some(single_state) =
                            req.payload.get("state").and_then(Value::as_str)
                        {
                            prof.set_all_trigger_states(TriggerModeState::parse_str(single_state));
                            true
                        } else {
                            false
                        }
                    } else {
                        false
                    }
                };
                if ok {
                    shared.bump_revision();
                    shared.persist_now();
                }
                Ok(json!({ "success": ok }))
            })?;
        }

        // 18. gesture.reorderMappings（同时兼容 `{ orderedCodes }` 与 GPUI `{ profile, fromIndex, toIndex }`，修改后立即落盘）
        {
            let shared = Arc::clone(&self.shared);
            router.register_fn(GESTURE_MODULE_ID, RPC_GESTURE_REORDER_MAPPINGS, move |req| {
                let prof_name = req
                    .payload
                    .get("profile")
                    .or_else(|| req.payload.get("profileName"))
                    .or_else(|| req.payload.get("profileId"))
                    .and_then(Value::as_str)
                    .unwrap_or("default");
                let ok = {
                    let mut g = shared.inner.lock().unwrap_or_else(|e| e.into_inner());
                    if let Some(prof) = g.profiles.get_mut(prof_name) {
                        if let (Some(from_idx), Some(to_idx)) = (
                            req.payload.get("fromIndex").and_then(Value::as_u64),
                            req.payload.get("toIndex").and_then(Value::as_u64),
                        ) {
                            prof.move_mapping(from_idx as usize, to_idx as usize)
                        } else if let Some(arr) =
                            req.payload.get("orderedCodes").and_then(Value::as_array)
                        {
                            let codes: Vec<String> = arr
                                .iter()
                                .filter_map(Value::as_str)
                                .map(str::to_string)
                                .collect();
                            prof.reorder_mappings(&codes);
                            true
                        } else {
                            false
                        }
                    } else {
                        false
                    }
                };
                if ok {
                    shared.bump_revision();
                    shared.persist_now();
                }
                Ok(json!({ "success": ok }))
            })?;
        }

        // 19-22. pause / recording / screenRecord
        {
            let shared = Arc::clone(&self.shared);
            router.register_fn(GESTURE_MODULE_ID, RPC_GESTURE_SET_PAUSED, move |req| {
                let paused = req
                    .payload
                    .as_bool()
                    .or_else(|| req.payload.get("paused").and_then(Value::as_bool))
                    .unwrap_or(false);
                let mut g = shared.inner.lock().unwrap_or_else(|e| e.into_inner());
                g.settings.paused = paused;
                if !paused {
                    g.settings.pause_until_epoch_ms = 0;
                }
                shared.sync_atomics(&g.settings);
                Ok(json!({ "success": true, "paused": paused }))
            })?;
        }
        {
            let shared = Arc::clone(&self.shared);
            router.register_fn(GESTURE_MODULE_ID, RPC_GESTURE_SET_RECORDING_MODE, move |req| {
                let rec = req
                    .payload
                    .as_bool()
                    .or_else(|| req.payload.get("recording").and_then(Value::as_bool))
                    .unwrap_or(false);
                shared
                    .inner
                    .lock()
                    .unwrap_or_else(|e| e.into_inner())
                    .settings
                    .recording_mode = rec;
                shared.bump_revision();
                Ok(json!({ "success": true }))
            })?;
        }
        {
            let shared = Arc::clone(&self.shared);
            router.register_fn(GESTURE_MODULE_ID, RPC_GESTURE_START_SCREEN_RECORD, move |_req| {
                shared
                    .inner
                    .lock()
                    .unwrap_or_else(|e| e.into_inner())
                    .settings
                    .screen_recording = true;
                shared.bump_revision();
                Ok(json!({ "success": true }))
            })?;
        }
        {
            let shared = Arc::clone(&self.shared);
            router.register_fn(GESTURE_MODULE_ID, RPC_GESTURE_CANCEL_SCREEN_RECORD, move |_req| {
                shared
                    .inner
                    .lock()
                    .unwrap_or_else(|e| e.into_inner())
                    .settings
                    .screen_recording = false;
                shared.bump_revision();
                Ok(json!({ "success": true }))
            })?;
        }

        // 23-24. gesture.getScopeRules / updateScopeRules（支持整数/字符串双协议与单事务 initProfile，修改后立即落盘）
        {
            let se = Arc::clone(&self.shared.scope_engine);
            router.register_fn(GESTURE_MODULE_ID, RPC_GESTURE_GET_SCOPE_RULES, move |_req| {
                let list: Vec<Value> = se
                    .get_rules()
                    .iter()
                    .map(ScopeRule::to_compat_json)
                    .collect();
                Ok(Value::Array(list))
            })?;
        }
        {
            let shared = Arc::clone(&self.shared);
            router.register_fn(GESTURE_MODULE_ID, RPC_GESTURE_UPDATE_SCOPE_RULES, move |req| {
                let target = req.payload.get("rules").unwrap_or(&req.payload);
                match serde_json::from_value::<Vec<ScopeRule>>(target.clone()) {
                    Ok(rules) => {
                        shared.scope_engine.set_rules(rules);
                        if let Some(init_prof_val) = req.payload.get("initProfile")
                            && let Some(prof) = GestureProfile::from_json_compat(init_prof_val)
                                .or_else(|| {
                                    serde_json::from_value::<GestureProfile>(init_prof_val.clone())
                                        .ok()
                                })
                            && !prof.name.trim().is_empty()
                        {
                            let mut g = shared.inner.lock().unwrap_or_else(|e| e.into_inner());
                            g.profiles.entry(prof.name.clone()).or_insert(prof);
                            shared
                                .scope_engine
                                .set_browser_fallback_enabled(g.profiles.contains_key("browser"));
                        }
                        shared.bump_revision();
                        shared.persist_now();
                        Ok(json!({ "success": true }))
                    }
                    Err(_) => Ok(json!({ "success": false, "error": "invalid scope rules" })),
                }
            })?;
        }

        // 25. gesture.resetDefaultPresets（一键恢复指定或全部 v1.7.25 世界级预置并持久化）
        {
            let shared = Arc::clone(&self.shared);
            router.register_fn(
                GESTURE_MODULE_ID,
                RPC_GESTURE_RESET_DEFAULT_PRESETS,
                move |req| {
                    let target = req
                        .payload
                        .get("profile")
                        .or_else(|| req.payload.get("profileName"))
                        .or_else(|| req.payload.get("profileId"))
                        .and_then(Value::as_str);
                    let restored = shared.reset_default_presets(target);
                    Ok(json!({
                        "success": restored > 0,
                        "restoredCount": restored,
                        "profile": target.unwrap_or("all"),
                    }))
                },
            )?;
        }

        // 26-27. hotcorner.getSettings / updateSettings
        {
            let shared = Arc::clone(&self.shared);
            router.register_fn(GESTURE_MODULE_ID, RPC_HOTCORNER_GET_SETTINGS, move |_req| {
                let mut settings = {
                    let g = shared.inner.lock().unwrap_or_else(|e| e.into_inner());
                    g.hot_corner.to_settings_json()
                };
                let detected = shared.detected_monitors_json();
                if let Some(obj) = settings.as_object_mut() {
                    obj.insert("detectedMonitors".to_string(), json!(detected));
                }
                Ok(settings)
            })?;
        }
        {
            let shared = Arc::clone(&self.shared);
            router.register_fn(GESTURE_MODULE_ID, RPC_HOTCORNER_UPDATE_SETTINGS, move |req| {
                {
                    let mut g = shared.inner.lock().unwrap_or_else(|e| e.into_inner());
                    g.hot_corner.apply_patch_json(&req.payload);
                }
                shared.bump_revision();
                shared.persist_now();
                Ok(json!({ "success": true }))
            })?;
        }

        Ok(())
    }

    fn on_activate(&self) -> Result<(), String> {
        t3k_info!("激活鼠标手势与触发角模块 (t3k-gesture)");
        Ok(())
    }

    fn on_deactivate(&self) -> Result<(), String> {
        self.shared.reinject_guard.clear_all();
        t3k_info!("停用鼠标手势与触发角模块 (t3k-gesture)");
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use t3k_extension_sdk::{ModuleRegistry, RpcRequest};

    use super::*;
    use crate::action::{BuiltinCommand, GestureAction, GestureMapping};
    use crate::scope_rule::WindowScopeContext;

    #[test]
    fn shared_state_sees_live_rpc_updates_for_settings_pause_profiles_and_scope_rules() {
        let shared = Arc::new(GestureSharedState::new());
        let module = GestureFeatureModule::with_shared_state(Arc::clone(&shared));
        assert!(Arc::ptr_eq(module.shared_state(), &shared));

        let mut reg = ModuleRegistry::new();
        reg.register(Box::new(module)).unwrap();

        // 1. updateSettings RPC 更新对热路径共享状态立即可见
        let upd = reg.dispatch_rpc(&RpcRequest {
            method: RPC_GESTURE_UPDATE_SETTINGS.to_string(),
            trace_id: "g-shared-1".to_string(),
            payload: json!({
                "enabled": false,
                "minSegmentDistance": 32,
                "shapeMatchThreshold": 85,
                "showTrail": false,
                "triggerMode": "middle_only"
            }),
        });
        assert!(upd.ok);
        assert!(!shared.is_enabled_atomic());
        let snap = shared.settings_snapshot();
        assert!(!snap.enabled);
        assert_eq!(snap.min_segment_distance, 32);
        assert_eq!(snap.shape_match_threshold, 85);
        assert!(!snap.show_trail);
        assert_eq!(snap.trigger_mode, TriggerMode::MiddleOnly);

        // 2. pauseForMinutes 与 setPaused 联动原子无锁检查及到期判断
        let pause_resp = reg.dispatch_rpc(&RpcRequest {
            method: RPC_GESTURE_PAUSE_FOR_MINUTES.to_string(),
            trace_id: "g-shared-2".to_string(),
            payload: json!({ "minutes": 5 }),
        });
        assert!(pause_resp.ok);
        let until = pause_resp.data.unwrap()["pauseUntilEpochMs"]
            .as_u64()
            .unwrap();
        assert!(shared.is_paused_atomic());
        assert!(shared.is_effectively_paused(until.saturating_sub(1)));
        assert!(!shared.is_effectively_paused(until));

        let unpause = reg.dispatch_rpc(&RpcRequest {
            method: RPC_GESTURE_SET_PAUSED.to_string(),
            trace_id: "g-shared-3".to_string(),
            payload: json!({ "paused": false }),
        });
        assert!(unpause.ok);
        assert!(!shared.is_paused_atomic());

        // 3. updateScopeRules 与 updateProfile 对热路径 resolve_action 立即可见
        let scope_resp = reg.dispatch_rpc(&RpcRequest {
            method: RPC_GESTURE_UPDATE_SCOPE_RULES.to_string(),
            trace_id: "g-shared-4".to_string(),
            payload: json!({
                "rules": [{
                    "id": "custom_app_rule",
                    "processName": "notepad.exe",
                    "effect": "use_profile",
                    "profileName": "notepad_prof",
                    "enabled": true
                }]
            }),
        });
        assert!(scope_resp.ok && scope_resp.data.unwrap()["success"] == json!(true));
        let evaluated = shared.scope_engine().evaluate(&WindowScopeContext {
            process_name: "notepad.exe".to_string(),
            ..Default::default()
        });
        assert_eq!(evaluated.as_deref(), Some("notepad_prof"));

        let mut prof = GestureProfile::new("notepad_prof");
        prof.add_mapping(GestureMapping {
            id: "R".to_string(),
            enabled: true,
            instant_execute: false,
            silent_toast: false,
            gesture_code: "R".to_string(),
            action: GestureAction::builtin("搜索", BuiltinCommand::ToggleSearch),
        });
        let prof_resp = reg.dispatch_rpc(&RpcRequest {
            method: RPC_GESTURE_UPDATE_PROFILE.to_string(),
            trace_id: "g-shared-5".to_string(),
            payload: serde_json::to_value(&prof).unwrap(),
        });
        assert!(prof_resp.ok && prof_resp.data.unwrap()["success"] == json!(true));

        let resolved = shared.resolve_action(evaluated.as_deref(), "R");
        assert!(resolved.is_some());
        assert_eq!(resolved.unwrap().builtin_cmd, BuiltinCommand::ToggleSearch);

        // 4. ignoreNext 计数消费
        let ign = reg.dispatch_rpc(&RpcRequest {
            method: RPC_GESTURE_IGNORE_NEXT.to_string(),
            trace_id: "g-shared-6".to_string(),
            payload: json!({ "count": 2 }),
        });
        assert!(ign.ok);
        assert!(shared.consume_ignore_next());
        assert!(shared.consume_ignore_next());
        assert!(!shared.consume_ignore_next());
    }

    #[test]
    fn w4d_2d_hotcorner_incremental_ops_volume_feedback_and_unique_shape_ids() {
        let shared = Arc::new(GestureSharedState::new());
        shared.set_hotcorner_monitors_provider(Arc::new(|| {
            vec![crate::hot_corner::MonitorRectInfo {
                id: "DISPLAY#DEL#01".to_string(),
                device_name: r"\\.\DISPLAY1".to_string(),
                display_name: "Dell 4K".to_string(),
                index: 1,
                is_primary: true,
                rc_monitor: crate::ScreenRect::new(0, 0, 1920, 1080),
                dpi_scale: 1.5,
            }]
        }));
        let module = GestureFeatureModule::with_shared_state(Arc::clone(&shared));
        let mut reg = ModuleRegistry::new();
        reg.register(Box::new(module)).unwrap();

        // 1. volumeFeedbackSound 持久化读写
        let g_upd = reg.dispatch_rpc(&RpcRequest {
            method: RPC_GESTURE_UPDATE_SETTINGS.to_string(),
            trace_id: "g-vol-1".to_string(),
            payload: json!({ "volumeFeedbackSound": true }),
        });
        assert!(g_upd.ok && shared.settings_snapshot().volume_feedback_sound);

        // 2. saveCustomShape 无 id 时自动分配互异 ID（绝不覆写首条）
        let pts = json!([[0.0, 0.0], [50.0, 0.0], [50.0, 50.0], [0.0, 50.0]]);
        let s1 = reg
            .dispatch_rpc(&RpcRequest {
                method: RPC_GESTURE_SAVE_CUSTOM_SHAPE.to_string(),
                trace_id: "g-shape-1".to_string(),
                payload: json!({ "name": "Square", "points": pts }),
            })
            .data
            .unwrap();
        let s2 = reg
            .dispatch_rpc(&RpcRequest {
                method: RPC_GESTURE_SAVE_CUSTOM_SHAPE.to_string(),
                trace_id: "g-shape-2".to_string(),
                payload: json!({ "name": "Square", "points": pts }),
            })
            .data
            .unwrap();
        assert_ne!(s1["id"], s2["id"]);

        // 3. hotcorner.updateSettings RFC 7396 增量操作（绝不互相抹除）+ run/shell/lua + OpenSuperPanel=52
        let u1 = reg.dispatch_rpc(&RpcRequest {
            method: RPC_HOTCORNER_UPDATE_SETTINGS.to_string(),
            trace_id: "hc-1".to_string(),
            payload: json!({
                "enabled": true,
                "zoneUpdate": {
                    "zone": "topRight",
                    "trigger": "hover",
                    "actionType": "builtin",
                    "commandIndex": 52,
                    "commandParam": "p1"
                }
            }),
        });
        assert!(u1.ok);
        let u2 = reg.dispatch_rpc(&RpcRequest {
            method: RPC_HOTCORNER_UPDATE_SETTINGS.to_string(),
            trace_id: "hc-2".to_string(),
            payload: json!({
                "zoneUpdate": {
                    "zone": "bottomLeft",
                    "trigger": "leftClick",
                    "actionType": "lua",
                    "luaScript": "t3k.toast('hi')"
                }
            }),
        });
        assert!(u2.ok);
        let u3 = reg.dispatch_rpc(&RpcRequest {
            method: RPC_HOTCORNER_UPDATE_SETTINGS.to_string(),
            trace_id: "hc-3".to_string(),
            payload: json!({
                "zoneBatchUpdate": {
                    "zone": "topLeft",
                    "triggers": {
                        "hover": { "actionType": "run", "programPath": "notepad.exe" },
                        "rightClick": { "actionType": "shell", "shellCommand": "echo ok" }
                    }
                }
            }),
        });
        assert!(u3.ok);
        let u4 = reg.dispatch_rpc(&RpcRequest {
            method: RPC_HOTCORNER_UPDATE_SETTINGS.to_string(),
            trace_id: "hc-4".to_string(),
            payload: json!({
                "monitorOverride": {
                    "monitorId": "DISPLAY#DEL#01",
                    "mode": "custom",
                    "copyFromShared": true
                }
            }),
        });
        assert!(u4.ok);

        let snap = reg
            .dispatch_rpc(&RpcRequest {
                method: RPC_HOTCORNER_GET_SETTINGS.to_string(),
                trace_id: "hc-get".to_string(),
                payload: json!({}),
            })
            .data
            .unwrap();
        assert_eq!(snap["enabled"], json!(true));
        assert_eq!(snap["shared"]["topRight"]["hover"]["commandIndex"], json!(52));
        assert_eq!(snap["shared"]["topRight"]["hover"]["commandParam"], json!("p1"));
        assert_eq!(snap["shared"]["bottomLeft"]["leftClick"]["actionType"], json!("lua"));
        assert_eq!(snap["shared"]["bottomLeft"]["leftClick"]["luaScript"], json!("t3k.toast('hi')"));
        assert_eq!(snap["shared"]["topLeft"]["hover"]["actionType"], json!("run"));
        assert_eq!(snap["shared"]["topLeft"]["rightClick"]["actionType"], json!("shell"));
        assert_eq!(snap["monitors"]["DISPLAY#DEL#01"]["mode"], json!("custom"));
        assert_eq!(snap["detectedMonitors"].as_array().unwrap().len(), 1);

        // clearZone 仅清目标热区，绝不影响同级热区
        let _ = reg.dispatch_rpc(&RpcRequest {
            method: RPC_HOTCORNER_UPDATE_SETTINGS.to_string(),
            trace_id: "hc-clear".to_string(),
            payload: json!({ "clearZone": { "zone": "topLeft" } }),
        });
        let after_clear = reg
            .dispatch_rpc(&RpcRequest {
                method: RPC_HOTCORNER_GET_SETTINGS.to_string(),
                trace_id: "hc-get2".to_string(),
                payload: json!({}),
            })
            .data
            .unwrap();
        assert_eq!(after_clear["shared"]["topLeft"]["hover"]["actionType"], json!("none"));
        assert_eq!(after_clear["shared"]["topRight"]["hover"]["commandIndex"], json!(52));
    }
}

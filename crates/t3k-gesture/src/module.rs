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
    DEFAULT_NAMED_SHAPE_MATCH_THRESHOLD, GESTURE_CONFIG_POINTER, GESTURE_CONFIG_SCHEMA_VERSION,
    GESTURE_I18N_NAMESPACE, GESTURE_MODULE_ID, HOTCORNER_CONFIG_POINTER, MAX_CUSTOM_GESTURE_SHAPES,
    RPC_GESTURE_CANCEL_SCREEN_RECORD, RPC_GESTURE_DELETE_CUSTOM_SHAPE, RPC_GESTURE_EXPORT_PROFILE,
    RPC_GESTURE_GET_PROFILES, RPC_GESTURE_GET_SCOPE_RULES, RPC_GESTURE_GET_SETTINGS,
    RPC_GESTURE_GET_STATE, RPC_GESTURE_GET_STATUS, RPC_GESTURE_IGNORE_NEXT,
    RPC_GESTURE_IMPORT_PROFILE, RPC_GESTURE_LIST_SHAPES, RPC_GESTURE_PAUSE_FOR_MINUTES,
    RPC_GESTURE_REORDER_MAPPINGS, RPC_GESTURE_SAVE_CUSTOM_SHAPE, RPC_GESTURE_SET_PAUSED,
    RPC_GESTURE_SET_RECORDING_MODE, RPC_GESTURE_SET_TRIGGER_BATCH, RPC_GESTURE_SET_TRIGGER_STATE,
    RPC_GESTURE_START_SCREEN_RECORD, RPC_GESTURE_TEST_RECOGNIZE, RPC_GESTURE_TOGGLE_PAUSE,
    RPC_GESTURE_UPDATE_PROFILE, RPC_GESTURE_UPDATE_SCOPE_RULES, RPC_GESTURE_UPDATE_SETTINGS,
    RPC_HOTCORNER_GET_SETTINGS, RPC_HOTCORNER_UPDATE_SETTINGS,
};
use crate::geometry::{ShapeSamplePoint, TrackPoint};
use crate::hot_corner::HotCornerState;
use crate::input_policy::GestureHudPosition;
use crate::profile::{GestureProfile, TriggerModeState, resolve_effective_action};
use crate::recognizer::{GestureRecognizer, RecognizerConfig};
use crate::reinject_guard::{ReinjectFailureGuard, TriggerMode};
use crate::scope_rule::{ScopeRule, ScopeRuleEngine};
use crate::shapes::{
    CustomGestureShape, builtin_gesture_shapes, builtin_shape_to_json, compile_named_shape_template,
    format_shape_gesture_code, match_best_named_shape_template, normalize_raw_points_to_32,
    sanitize_custom_shape_id,
};

/// 手势引擎运行时配置与状态快照。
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
    pub hud_position: GestureHudPosition,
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
            min_segment_distance: 14,
            shape_match_threshold: DEFAULT_NAMED_SHAPE_MATCH_THRESHOLD,
            enable_scribble_cancel: true,
            show_trail: true,
            hud_position: GestureHudPosition::Bottom,
        }
    }
}

struct GestureHubInner {
    settings: GestureSettingsSnapshot,
    profiles: HashMap<String, GestureProfile>,
    custom_shapes: Vec<CustomGestureShape>,
    hot_corner: HotCornerState,
}

impl Default for GestureHubInner {
    fn default() -> Self {
        let mut profiles = HashMap::new();
        profiles.insert("default".to_string(), GestureProfile::create_default_global());
        profiles.insert("browser".to_string(), GestureProfile::create_browser_profile());
        let desk = GestureProfile::create_desktop_profile();
        profiles.insert(desk.name.clone(), desk);
        let tb = GestureProfile::create_taskbar_profile();
        profiles.insert(tb.name.clone(), tb);
        Self {
            settings: GestureSettingsSnapshot::default(),
            profiles,
            custom_shapes: Vec::new(),
            hot_corner: HotCornerState::default(),
        }
    }
}

/// 鼠标手势共享运行时状态句柄（供 `GestureFeatureModule` RPC 与 P1 1000Hz 热路径零脑裂共享）。
pub struct GestureSharedState {
    inner: Mutex<GestureHubInner>,
    scope_engine: Arc<ScopeRuleEngine>,
    reinject_guard: Arc<ReinjectFailureGuard>,
    enabled_atomic: AtomicBool,
    paused_atomic: AtomicBool,
    pause_until_epoch_ms_atomic: AtomicU64,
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
            enabled_atomic: AtomicBool::new(defaults.enabled),
            paused_atomic: AtomicBool::new(defaults.paused),
            pause_until_epoch_ms_atomic: AtomicU64::new(defaults.pause_until_epoch_ms),
        }
    }

    fn sync_atomics(&self, s: &GestureSettingsSnapshot) {
        self.enabled_atomic.store(s.enabled, Ordering::Release);
        self.paused_atomic.store(s.paused, Ordering::Release);
        self.pause_until_epoch_ms_atomic
            .store(s.pause_until_epoch_ms, Ordering::Release);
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

        // 2. gesture.getProfiles（1:1 对齐原版 C++ 返回 JSON Array，global 置首）
        {
            let shared = Arc::clone(&self.shared);
            router.register_fn(GESTURE_MODULE_ID, RPC_GESTURE_GET_PROFILES, move |_req| {
                let g = shared.inner.lock().unwrap_or_else(|e| e.into_inner());
                let mut profiles: Vec<&GestureProfile> = g.profiles.values().collect();
                profiles.sort_by(|a, b| {
                    let a_global = a.name.eq_ignore_ascii_case("global");
                    let b_global = b.name.eq_ignore_ascii_case("global");
                    b_global
                        .cmp(&a_global)
                        .then_with(|| a.name.to_ascii_lowercase().cmp(&b.name.to_ascii_lowercase()))
                });
                Ok(serde_json::to_value(&profiles).unwrap_or_else(|_| json!([])))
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
                let mut val = serde_json::to_value(&g.settings).unwrap_or_else(|_| json!({}));
                val["reinjectTrippedMask"] = json!(shared.reinject_guard.tripped_button_mask());
                Ok(val)
            })?;
        }

        // 6. gesture.pauseForMinutes
        {
            let shared = Arc::clone(&self.shared);
            router.register_fn(GESTURE_MODULE_ID, RPC_GESTURE_PAUSE_FOR_MINUTES, move |req| {
                let mins = req
                    .payload
                    .get("minutes")
                    .and_then(Value::as_u64)
                    .unwrap_or(5)
                    .clamp(1, 24 * 60);
                let now_ms = std::time::SystemTime::now()
                    .duration_since(std::time::UNIX_EPOCH)
                    .map(|d| d.as_millis() as u64)
                    .unwrap_or(0);
                let mut g = shared.inner.lock().unwrap_or_else(|e| e.into_inner());
                g.settings.paused = true;
                g.settings.pause_until_epoch_ms = now_ms.saturating_add(mins * 60_000);
                shared.sync_atomics(&g.settings);
                Ok(json!({ "success": true, "pauseUntilEpochMs": g.settings.pause_until_epoch_ms }))
            })?;
        }

        // 7. gesture.ignoreNext
        {
            let shared = Arc::clone(&self.shared);
            router.register_fn(GESTURE_MODULE_ID, RPC_GESTURE_IGNORE_NEXT, move |req| {
                let count = req
                    .payload
                    .get("count")
                    .and_then(Value::as_u64)
                    .unwrap_or(1)
                    .clamp(1, 10) as u32;
                let mut g = shared.inner.lock().unwrap_or_else(|e| e.into_inner());
                g.settings.ignore_next_count = count;
                Ok(json!({ "success": true, "ignoreNextCount": count }))
            })?;
        }

        // 8. gesture.exportProfile
        {
            let shared = Arc::clone(&self.shared);
            router.register_fn(GESTURE_MODULE_ID, RPC_GESTURE_EXPORT_PROFILE, move |req| {
                let name = req
                    .payload
                    .get("profileName")
                    .and_then(Value::as_str)
                    .unwrap_or("default");
                let g = shared.inner.lock().unwrap_or_else(|e| e.into_inner());
                match g.profiles.get(name) {
                    Some(prof) => Ok(json!({ "success": true, "profile": prof })),
                    None => Ok(json!({ "success": false, "error": "profile not found" })),
                }
            })?;
        }

        // 9. gesture.importProfile
        {
            let shared = Arc::clone(&self.shared);
            router.register_fn(GESTURE_MODULE_ID, RPC_GESTURE_IMPORT_PROFILE, move |req| {
                let target_val = req.payload.get("profile").unwrap_or(&req.payload);
                match serde_json::from_value::<GestureProfile>(target_val.clone()) {
                    Ok(prof) if !prof.name.trim().is_empty() => {
                        let name = prof.name.clone();
                        shared
                            .inner
                            .lock()
                            .unwrap_or_else(|e| e.into_inner())
                            .profiles
                            .insert(name.clone(), prof);
                        Ok(json!({ "success": true, "profileName": name }))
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
                let raw_id = req.payload.get("id").and_then(Value::as_str).unwrap_or("shape");
                let Some(id) = sanitize_custom_shape_id(raw_id) else {
                    return Ok(json!({ "success": false, "error": "invalid shape id" }));
                };
                let pts_arr = req
                    .payload
                    .get("points")
                    .and_then(Value::as_array)
                    .map(|a| parse_points_from_json(a))
                    .unwrap_or_default();
                let Some(norm32) = normalize_raw_points_to_32(&pts_arr) else {
                    return Ok(json!({ "success": false, "error": "insufficient shape points" }));
                };
                let name = req
                    .payload
                    .get("name")
                    .and_then(Value::as_str)
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .unwrap_or(&id)
                    .to_string();
                let shape = CustomGestureShape {
                    id: id.clone(),
                    name,
                    points: norm32.to_vec(),
                    created_at: req
                        .payload
                        .get("createdAt")
                        .and_then(Value::as_i64)
                        .unwrap_or(0),
                };
                let mut g = shared.inner.lock().unwrap_or_else(|e| e.into_inner());
                g.custom_shapes.retain(|c| c.id != id);
                if g.custom_shapes.len() >= MAX_CUSTOM_GESTURE_SHAPES {
                    return Ok(json!({ "success": false, "error": "custom shape limit reached" }));
                }
                g.custom_shapes.push(shape);
                Ok(json!({ "success": true, "id": id, "code": format_shape_gesture_code(&id) }))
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
                let mut g = shared.inner.lock().unwrap_or_else(|e| e.into_inner());
                let before = g.custom_shapes.len();
                g.custom_shapes.retain(|c| !c.id.eq_ignore_ascii_case(raw_id));
                Ok(json!({ "success": g.custom_shapes.len() != before }))
            })?;
        }

        // 13. gesture.testRecognize
        {
            let shared = Arc::clone(&self.shared);
            router.register_fn(GESTURE_MODULE_ID, RPC_GESTURE_TEST_RECOGNIZE, move |req| {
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
                    if let Some(t) = compile_named_shape_template(spec.code, spec.id, &g.custom_shapes) {
                        shape_templates.push(t);
                    }
                }
                for c in &g.custom_shapes {
                    if let Some(t) =
                        compile_named_shape_template(format_shape_gesture_code(&c.id), &c.id, &g.custom_shapes)
                    {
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
                Ok(json!({
                    "directionCode": dir_code,
                    "shapeMatch": shape_hit,
                }))
            })?;
        }

        // 14. gesture.updateSettings
        {
            let shared = Arc::clone(&self.shared);
            router.register_fn(GESTURE_MODULE_ID, RPC_GESTURE_UPDATE_SETTINGS, move |req| {
                let Some(obj) = req.payload.as_object() else {
                    return Ok(json!({ "success": false }));
                };
                let mut g = shared.inner.lock().unwrap_or_else(|e| e.into_inner());
                if let Some(v) = obj.get("enabled").and_then(Value::as_bool) {
                    g.settings.enabled = v;
                }
                if let Some(v) = obj.get("minSegmentDistance").and_then(Value::as_i64) {
                    g.settings.min_segment_distance = (v as i32).clamp(8, 120);
                }
                if let Some(v) = obj.get("shapeMatchThreshold").and_then(Value::as_i64) {
                    g.settings.shape_match_threshold = (v as i32).clamp(50, 100);
                }
                if let Some(v) = obj.get("enableScribbleCancel").and_then(Value::as_bool) {
                    g.settings.enable_scribble_cancel = v;
                }
                if let Some(v) = obj.get("showTrail").and_then(Value::as_bool) {
                    g.settings.show_trail = v;
                }
                if let Some(v) = obj.get("hudPosition").and_then(Value::as_str) {
                    g.settings.hud_position = GestureHudPosition::parse(v);
                }
                if let Some(tm_val) = obj.get("triggerMode")
                    && let Ok(tm) = serde_json::from_value::<TriggerMode>(tm_val.clone())
                {
                    g.settings.trigger_mode = tm;
                }
                shared.sync_atomics(&g.settings);
                Ok(json!({ "success": true }))
            })?;
        }

        // 15. gesture.updateProfile
        {
            let shared = Arc::clone(&self.shared);
            router.register_fn(GESTURE_MODULE_ID, RPC_GESTURE_UPDATE_PROFILE, move |req| {
                match serde_json::from_value::<GestureProfile>(req.payload.clone()) {
                    Ok(prof) if !prof.name.trim().is_empty() => {
                        shared
                            .inner
                            .lock()
                            .unwrap_or_else(|e| e.into_inner())
                            .profiles
                            .insert(prof.name.clone(), prof);
                        Ok(json!({ "success": true }))
                    }
                    _ => Ok(json!({ "success": false, "error": "invalid profile" })),
                }
            })?;
        }

        // 16. gesture.setTriggerState
        {
            let shared = Arc::clone(&self.shared);
            router.register_fn(GESTURE_MODULE_ID, RPC_GESTURE_SET_TRIGGER_STATE, move |req| {
                let prof_name = req
                    .payload
                    .get("profileName")
                    .and_then(Value::as_str)
                    .unwrap_or("default");
                let key = req
                    .payload
                    .get("triggerKey")
                    .and_then(Value::as_str)
                    .unwrap_or_default();
                let st = TriggerModeState::parse_str(
                    req.payload.get("state").and_then(Value::as_str).unwrap_or("default"),
                );
                let mut g = shared.inner.lock().unwrap_or_else(|e| e.into_inner());
                if let Some(prof) = g.profiles.get_mut(prof_name)
                    && !key.is_empty()
                {
                    prof.set_trigger_state(key, st);
                    return Ok(json!({ "success": true }));
                }
                Ok(json!({ "success": false }))
            })?;
        }

        // 17. gesture.setTriggerBatch
        {
            let shared = Arc::clone(&self.shared);
            router.register_fn(GESTURE_MODULE_ID, RPC_GESTURE_SET_TRIGGER_BATCH, move |req| {
                let prof_name = req
                    .payload
                    .get("profileName")
                    .and_then(Value::as_str)
                    .unwrap_or("default");
                let mut g = shared.inner.lock().unwrap_or_else(|e| e.into_inner());
                if let (Some(prof), Some(states)) = (
                    g.profiles.get_mut(prof_name),
                    req.payload.get("states").and_then(Value::as_object),
                ) {
                    for (k, v) in states {
                        if let Some(s) = v.as_str() {
                            prof.set_trigger_state(k.clone(), TriggerModeState::parse_str(s));
                        }
                    }
                    return Ok(json!({ "success": true }));
                }
                Ok(json!({ "success": false }))
            })?;
        }

        // 18. gesture.reorderMappings
        {
            let shared = Arc::clone(&self.shared);
            router.register_fn(GESTURE_MODULE_ID, RPC_GESTURE_REORDER_MAPPINGS, move |req| {
                let prof_name = req
                    .payload
                    .get("profileName")
                    .and_then(Value::as_str)
                    .unwrap_or("default");
                let codes: Vec<String> = req
                    .payload
                    .get("orderedCodes")
                    .and_then(Value::as_array)
                    .map(|arr| {
                        arr.iter()
                            .filter_map(Value::as_str)
                            .map(str::to_string)
                            .collect()
                    })
                    .unwrap_or_default();
                let mut g = shared.inner.lock().unwrap_or_else(|e| e.into_inner());
                if let Some(prof) = g.profiles.get_mut(prof_name) {
                    prof.reorder_mappings(&codes);
                    return Ok(json!({ "success": true }));
                }
                Ok(json!({ "success": false }))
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
                Ok(json!({ "success": true }))
            })?;
        }

        // 23-24. gesture.getScopeRules / updateScopeRules
        {
            let se = Arc::clone(&self.shared.scope_engine);
            router.register_fn(GESTURE_MODULE_ID, RPC_GESTURE_GET_SCOPE_RULES, move |_req| {
                Ok(serde_json::to_value(se.get_rules()).unwrap_or_else(|_| json!([])))
            })?;
        }
        {
            let se = Arc::clone(&self.shared.scope_engine);
            router.register_fn(GESTURE_MODULE_ID, RPC_GESTURE_UPDATE_SCOPE_RULES, move |req| {
                let target = req.payload.get("rules").unwrap_or(&req.payload);
                match serde_json::from_value::<Vec<ScopeRule>>(target.clone()) {
                    Ok(rules) => {
                        se.set_rules(rules);
                        Ok(json!({ "success": true }))
                    }
                    Err(_) => Ok(json!({ "success": false, "error": "invalid scope rules" })),
                }
            })?;
        }

        // 25-26. hotcorner.getSettings / updateSettings
        {
            let shared = Arc::clone(&self.shared);
            router.register_fn(GESTURE_MODULE_ID, RPC_HOTCORNER_GET_SETTINGS, move |_req| {
                let g = shared.inner.lock().unwrap_or_else(|e| e.into_inner());
                Ok(g.hot_corner.to_settings_json())
            })?;
        }
        {
            let shared = Arc::clone(&self.shared);
            router.register_fn(GESTURE_MODULE_ID, RPC_HOTCORNER_UPDATE_SETTINGS, move |req| {
                let mut g = shared.inner.lock().unwrap_or_else(|e| e.into_inner());
                g.hot_corner.load_from_json(&req.payload);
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
}

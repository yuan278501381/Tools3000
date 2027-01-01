//! `t3k-overlays` `FeatureModule` 声明与 `spotlight.*` / `screenAnnotator.*` / `quicklook.*` RPC 路由注册器。
//!
//! 归属故障域：`FaultDomain::CoreHost`；激活策略：`ActivationPolicy::LazyOnCommand`。

use std::sync::{Arc, Mutex};

use serde_json::{Value, json};
use t3k_config::{ConfigStore, apply_rfc7396_merge_patch};
use t3k_extension_sdk::{
    ActivationPolicy, CompatDimension, ConfigSectionSpec, FaultDomain, FeatureModule, HotkeySpec,
    ModuleDescriptor, RpcError, RpcRegistrationError, RpcRouter,
};
use t3k_system::RectI;
use t3k_logging::t3k_info;
use t3k_system::safe_path::SafeProbeOptions;

use crate::quicklook_host::{
    QuickLookLayout, QuickLookExplorerSync, probe_and_build_preview_payload,
};
use crate::screen_annotator::{
    DEFAULT_SCREEN_ANNOTATOR_HOTKEY, ScreenAnnotatorOverlay, ScreenAnnotatorSettings,
};
use crate::spotlight::{SpotlightOverlay, SpotlightSettings};

pub const OVERLAYS_MODULE_ID: &str = "overlays";
pub const OVERLAYS_I18N_NAMESPACE: &str = "overlays";

pub const RPC_SPOTLIGHT_GET_SETTINGS: &str = "spotlight.getSettings";
pub const RPC_SPOTLIGHT_UPDATE_SETTINGS: &str = "spotlight.updateSettings";
pub const RPC_SPOTLIGHT_TRIGGER: &str = "spotlight.trigger";
pub const RPC_SPOTLIGHT_DISMISS: &str = "spotlight.dismiss";
pub const RPC_SPOTLIGHT_GET_STATE: &str = "spotlight.getState";

pub const RPC_ANNOTATOR_GET_SETTINGS: &str = "screenAnnotator.getSettings";
pub const RPC_ANNOTATOR_UPDATE_SETTINGS: &str = "screenAnnotator.updateSettings";
pub const RPC_ANNOTATOR_TOGGLE: &str = "screenAnnotator.toggle";
pub const RPC_ANNOTATOR_GET_STATE: &str = "screenAnnotator.getState";

pub const RPC_QUICKLOOK_PREVIEW: &str = "quicklook.preview";
pub const RPC_QUICKLOOK_COMPUTE_LAYOUT: &str = "quicklook.computeLayout";
pub const RPC_QUICKLOOK_RESOLVE_HTML: &str = "quicklook.resolveHtmlResource";
pub const RPC_QUICKLOOK_STEP_ORDERED: &str = "quicklook.stepOrderedSibling";

/// 配置持久化回调：`(section_pointer, rfc7396_patch)`，如 `("/spotlight", &patch)` / `("/screenAnnotator", &patch)`。
pub type OverlaySettingsPersistFn = Arc<dyn Fn(&str, &Value) + Send + Sync + 'static>;
/// 聚光灯 P3 同步驱动回调：`(action, payload)`，如 `"SpotlightShow"` / `"SpotlightHide"` / `"SpotlightUpdateSettings"`。
pub type SpotlightHostIpcFn = Arc<dyn Fn(&str, &Value) + Send + Sync + 'static>;
/// 屏幕画图 P3 同步驱动回调：`(action, payload)`，如 `"AnnotatorToggle"` / `"AnnotatorUpdateSettings"`。
pub type AnnotatorHostIpcFn = Arc<dyn Fn(&str, &Value) + Send + Sync + 'static>;

/// 系统原生浮层总成模块（聚合聚光灯、屏幕画图与 QuickLook 路由）。
pub struct OverlaysFeatureModule {
    spotlight: Arc<Mutex<SpotlightOverlay>>,
    annotator: Arc<Mutex<ScreenAnnotatorOverlay>>,
    on_settings_persisted: Option<OverlaySettingsPersistFn>,
    on_spotlight_ipc: Option<SpotlightHostIpcFn>,
    on_annotator_ipc: Option<AnnotatorHostIpcFn>,
}

impl Default for OverlaysFeatureModule {
    fn default() -> Self {
        Self::new()
    }
}

impl OverlaysFeatureModule {
    pub fn new() -> Self {
        Self {
            spotlight: Arc::new(Mutex::new(SpotlightOverlay::new())),
            annotator: Arc::new(Mutex::new(ScreenAnnotatorOverlay::new())),
            on_settings_persisted: None,
            on_spotlight_ipc: None,
            on_annotator_ipc: None,
        }
    }

    /// 注入纯函数式宿主桥接回调（`ConfigStore` 持久化 + P3 `OverlayHost` 同步/唤醒，0 图形依赖）。
    pub fn with_host_bridges(
        mut self,
        on_settings_persisted: Option<OverlaySettingsPersistFn>,
        on_spotlight_ipc: Option<SpotlightHostIpcFn>,
        on_annotator_ipc: Option<AnnotatorHostIpcFn>,
    ) -> Self {
        self.on_settings_persisted = on_settings_persisted;
        self.on_spotlight_ipc = on_spotlight_ipc;
        self.on_annotator_ipc = on_annotator_ipc;
        self
    }

    pub fn spotlight(&self) -> &Arc<Mutex<SpotlightOverlay>> {
        &self.spotlight
    }

    pub fn annotator(&self) -> &Arc<Mutex<ScreenAnnotatorOverlay>> {
        &self.annotator
    }

    /// 从统一配置中心 `ConfigStore` 同步聚光灯与屏幕画图设置（以默认值为基底按 RFC 7396 合并）。
    pub fn sync_from_config_store(&self, store: &ConfigStore) {
        {
            let mut guard = self.spotlight.lock().unwrap_or_else(|p| p.into_inner());
            let mut base =
                serde_json::to_value(SpotlightSettings::default()).unwrap_or_else(|_| json!({}));
            if let Some(patch) = store.get_value("/spotlight")
                && patch.is_object()
            {
                apply_rfc7396_merge_patch(&mut base, &patch);
            }
            if let Ok(updated) = serde_json::from_value::<SpotlightSettings>(base) {
                guard.update_settings(updated);
            }
        }
        {
            let mut guard = self.annotator.lock().unwrap_or_else(|p| p.into_inner());
            let mut base = serde_json::to_value(ScreenAnnotatorSettings::default())
                .unwrap_or_else(|_| json!({}));
            if let Some(patch) = store.get_value("/screenAnnotator")
                && patch.is_object()
            {
                apply_rfc7396_merge_patch(&mut base, &patch);
            }
            if let Ok(updated) = serde_json::from_value::<ScreenAnnotatorSettings>(base) {
                guard.update_settings(updated);
            }
        }
    }

    /// 重置聚光灯内存态为默认值并广播至 P3 `OverlayHost`。
    pub fn reset_spotlight_defaults(&self) {
        let updated_json = {
            let mut guard = self.spotlight.lock().unwrap_or_else(|p| p.into_inner());
            let defaults = SpotlightSettings::default();
            let val = serde_json::to_value(&defaults).unwrap_or(Value::Null);
            guard.update_settings(defaults);
            val
        };
        if let Some(ref ipc) = self.on_spotlight_ipc {
            ipc("SpotlightUpdateSettings", &updated_json);
        }
    }

    /// 重置屏幕画图内存态为默认值并广播至 P3 `OverlayHost`。
    pub fn reset_annotator_defaults(&self) {
        let updated_json = {
            let mut guard = self.annotator.lock().unwrap_or_else(|p| p.into_inner());
            let defaults = ScreenAnnotatorSettings::default();
            let val = serde_json::to_value(&defaults).unwrap_or(Value::Null);
            guard.update_settings(defaults);
            val
        };
        if let Some(ref ipc) = self.on_annotator_ipc {
            ipc("AnnotatorUpdateSettings", &updated_json);
        }
    }
}

impl FeatureModule for OverlaysFeatureModule {
    fn descriptor(&self) -> ModuleDescriptor {
        ModuleDescriptor {
            id: OVERLAYS_MODULE_ID.to_string(),
            i18n_namespace: OVERLAYS_I18N_NAMESPACE.to_string(),
            fault_domain: FaultDomain::CoreHost,
            activation_policy: ActivationPolicy::LazyOnCommand,
            hotkeys: vec![
                HotkeySpec {
                    action_id: "spotlight.toggle".to_string(),
                    default_shortcut: "Double+Ctrl".to_string(),
                    allow_in_fullscreen_default: false,
                },
                HotkeySpec {
                    action_id: "screenAnnotator.toggle".to_string(),
                    default_shortcut: DEFAULT_SCREEN_ANNOTATOR_HOTKEY.to_string(),
                    allow_in_fullscreen_default: false,
                },
            ],
            config_sections: vec![
                ConfigSectionSpec {
                    section_pointer: "/spotlight".to_string(),
                    schema_version: 2,
                    defaults: serde_json::to_value(SpotlightSettings::default())
                        .unwrap_or(Value::Null),
                },
                ConfigSectionSpec {
                    section_pointer: "/screenAnnotator".to_string(),
                    schema_version: 1,
                    defaults: serde_json::to_value(ScreenAnnotatorSettings::default())
                        .unwrap_or(Value::Null),
                },
            ],
            compat_dimensions: vec![
                CompatDimension::OsAndDesktopShell,
                CompatDimension::DisplayTopologyAndVirtualDesktop,
                CompatDimension::AccessibilityHighContrastAndTextScale,
                CompatDimension::SafeStorageCloudAndNetworkPath,
                CompatDimension::I18n16LocalesAndRtl,
            ],
        }
    }

    fn register_rpc(&self, router: &mut RpcRouter) -> Result<(), RpcRegistrationError> {
        // ── spotlight.* ──────────────────────────────────────────────────────
        {
            let sp = Arc::clone(&self.spotlight);
            router.register_fn(OVERLAYS_MODULE_ID, RPC_SPOTLIGHT_GET_SETTINGS, move |_req| {
                let guard = sp.lock().unwrap_or_else(|p| p.into_inner());
                Ok(serde_json::to_value(guard.settings()).unwrap_or(Value::Null))
            })?;
        }
        {
            let sp = Arc::clone(&self.spotlight);
            let persist_cb = self.on_settings_persisted.clone();
            let ipc_cb = self.on_spotlight_ipc.clone();
            router.register_fn(OVERLAYS_MODULE_ID, RPC_SPOTLIGHT_UPDATE_SETTINGS, move |req| {
                if !req.payload.is_object() {
                    return Err(RpcError::new(
                        "INVALID_SETTINGS",
                        "spotlight.updateSettings payload must be a JSON object",
                    ));
                }
                let updated_json = {
                    let mut guard = sp.lock().unwrap_or_else(|p| p.into_inner());
                    let mut merged = serde_json::to_value(guard.settings()).unwrap_or(json!({}));
                    apply_rfc7396_merge_patch(&mut merged, &req.payload);
                    let updated: SpotlightSettings = serde_json::from_value(merged)
                        .map_err(|e| RpcError::new("INVALID_SETTINGS", e.to_string()))?;
                    let normalized_json = serde_json::to_value(&updated).unwrap_or(Value::Null);
                    guard.update_settings(updated);
                    normalized_json
                };
                if let Some(ref persist) = persist_cb {
                    persist("/spotlight", &req.payload);
                }
                if let Some(ref ipc) = ipc_cb {
                    ipc("SpotlightUpdateSettings", &updated_json);
                }
                Ok(json!({ "success": true }))
            })?;
        }
        {
            let sp = Arc::clone(&self.spotlight);
            let ipc_cb = self.on_spotlight_ipc.clone();
            router.register_fn(OVERLAYS_MODULE_ID, RPC_SPOTLIGHT_TRIGGER, move |req| {
                let x_opt = parse_optional_coord(&req.payload, "x");
                let y_opt = parse_optional_coord(&req.payload, "y");
                let now_ms = req.payload.get("nowMs").and_then(Value::as_u64).unwrap_or(1);
                let bypass = req
                    .payload
                    .get("fullscreenBypass")
                    .and_then(Value::as_bool)
                    .unwrap_or(false);
                let reduced = req
                    .payload
                    .get("reducedMotion")
                    .and_then(Value::as_bool)
                    .unwrap_or(false);
                let (triggered, anim_state, double_ctrl_mode) = {
                    let mut guard = sp.lock().unwrap_or_else(|p| p.into_inner());
                    let triggered = guard.trigger(
                        (x_opt.unwrap_or(0), y_opt.unwrap_or(0)),
                        now_ms,
                        bypass,
                        reduced,
                    );
                    (
                        triggered,
                        guard.anim_state(),
                        guard.settings().double_ctrl_mode.clone(),
                    )
                };
                if triggered && let Some(ref ipc) = ipc_cb {
                    let mut ipc_payload = json!({
                        "nowMs": now_ms,
                        "fullscreenBypass": bypass,
                        "reducedMotion": reduced,
                        "doubleCtrlMode": double_ctrl_mode,
                        "animState": anim_state,
                    });
                    if let Some(obj) = ipc_payload.as_object_mut() {
                        if let Some(x) = x_opt {
                            obj.insert("x".to_string(), json!(x));
                        }
                        if let Some(y) = y_opt {
                            obj.insert("y".to_string(), json!(y));
                        }
                    }
                    ipc("SpotlightShow", &ipc_payload);
                }
                Ok(json!({
                    "triggered": triggered,
                    "animState": anim_state,
                }))
            })?;
        }
        {
            let sp = Arc::clone(&self.spotlight);
            let ipc_cb = self.on_spotlight_ipc.clone();
            router.register_fn(OVERLAYS_MODULE_ID, RPC_SPOTLIGHT_DISMISS, move |req| {
                let now_ms = req.payload.get("nowMs").and_then(Value::as_u64).unwrap_or(1);
                let anim_state = {
                    let mut guard = sp.lock().unwrap_or_else(|p| p.into_inner());
                    guard.dismiss(now_ms);
                    guard.anim_state()
                };
                if let Some(ref ipc) = ipc_cb {
                    ipc(
                        "SpotlightHide",
                        &json!({
                            "nowMs": now_ms,
                            "animState": anim_state,
                        }),
                    );
                }
                Ok(json!({ "animState": anim_state }))
            })?;
        }
        {
            let sp = Arc::clone(&self.spotlight);
            router.register_fn(OVERLAYS_MODULE_ID, RPC_SPOTLIGHT_GET_STATE, move |_req| {
                let guard = sp.lock().unwrap_or_else(|p| p.into_inner());
                Ok(json!({
                    "active": guard.is_active(),
                    "showing": guard.is_spotlight_showing(),
                    "animState": guard.anim_state(),
                    "captureOverlayVisible": guard.is_capture_overlay_visible(),
                }))
            })?;
        }

        // ── screenAnnotator.* ────────────────────────────────────────────────
        {
            let ann = Arc::clone(&self.annotator);
            router.register_fn(OVERLAYS_MODULE_ID, RPC_ANNOTATOR_GET_SETTINGS, move |_req| {
                let guard = ann.lock().unwrap_or_else(|p| p.into_inner());
                Ok(serde_json::to_value(guard.settings()).unwrap_or(Value::Null))
            })?;
        }
        {
            let ann = Arc::clone(&self.annotator);
            let persist_cb = self.on_settings_persisted.clone();
            let ipc_cb = self.on_annotator_ipc.clone();
            router.register_fn(OVERLAYS_MODULE_ID, RPC_ANNOTATOR_UPDATE_SETTINGS, move |req| {
                if !req.payload.is_object() {
                    return Err(RpcError::new(
                        "INVALID_SETTINGS",
                        "screenAnnotator.updateSettings payload must be a JSON object",
                    ));
                }
                let updated_json = {
                    let mut guard = ann.lock().unwrap_or_else(|p| p.into_inner());
                    let mut merged = serde_json::to_value(guard.settings()).unwrap_or(json!({}));
                    apply_rfc7396_merge_patch(&mut merged, &req.payload);
                    let updated: ScreenAnnotatorSettings = serde_json::from_value(merged)
                        .map_err(|e| RpcError::new("INVALID_SETTINGS", e.to_string()))?;
                    let normalized_json =
                        serde_json::to_value(updated.normalized()).unwrap_or(Value::Null);
                    guard.update_settings(updated);
                    normalized_json
                };
                if let Some(ref persist) = persist_cb {
                    persist("/screenAnnotator", &req.payload);
                }
                if let Some(ref ipc) = ipc_cb {
                    ipc("AnnotatorUpdateSettings", &updated_json);
                }
                Ok(json!({ "success": true }))
            })?;
        }
        {
            let ann = Arc::clone(&self.annotator);
            let ipc_cb = self.on_annotator_ipc.clone();
            router.register_fn(OVERLAYS_MODULE_ID, RPC_ANNOTATOR_TOGGLE, move |_req| {
                let (next_mode, stroke_count, active_tool, active_color) = {
                    let mut guard = ann.lock().unwrap_or_else(|p| p.into_inner());
                    let next_mode = guard.toggle();
                    (
                        next_mode,
                        guard.document().strokes().len(),
                        guard.active_tool(),
                        guard.active_color_hex().to_string(),
                    )
                };
                if let Some(ref ipc) = ipc_cb {
                    ipc(
                        "AnnotatorToggle",
                        &json!({
                            "mode": next_mode,
                            "strokeCount": stroke_count,
                            "activeTool": active_tool,
                            "activeColor": active_color,
                        }),
                    );
                }
                Ok(json!({
                    "mode": next_mode,
                    "strokeCount": stroke_count,
                }))
            })?;
        }
        {
            let ann = Arc::clone(&self.annotator);
            router.register_fn(OVERLAYS_MODULE_ID, RPC_ANNOTATOR_GET_STATE, move |_req| {
                let guard = ann.lock().unwrap_or_else(|p| p.into_inner());
                Ok(json!({
                    "mode": guard.mode(),
                    "activeTool": guard.active_tool(),
                    "activeColor": guard.active_color_hex(),
                    "strokeCount": guard.document().strokes().len(),
                    "zoomLaserCount": guard.zoom_laser_count(),
                }))
            })?;
        }

        // ── quicklook.* ──────────────────────────────────────────────────────
        router.register_fn(OVERLAYS_MODULE_ID, RPC_QUICKLOOK_PREVIEW, move |req| {
            let path = req
                .payload
                .get("path")
                .and_then(Value::as_str)
                .unwrap_or_default();
            let is_zh = req
                .payload
                .get("isZh")
                .and_then(Value::as_bool)
                .unwrap_or(true);
            let opts = SafeProbeOptions::default();
            let payload = probe_and_build_preview_payload(path, &opts, is_zh);
            Ok(serde_json::to_value(payload).unwrap_or(Value::Null))
        })?;

        router.register_fn(OVERLAYS_MODULE_ID, RPC_QUICKLOOK_COMPUTE_LAYOUT, move |req| {
            let obj = req
                .payload
                .as_object()
                .ok_or_else(|| RpcError::new("INVALID_PARAMS", "payload must be an object"))?;
            let work = RectI::new(
                obj.get("workLeft").and_then(Value::as_i64).unwrap_or(0) as i32,
                obj.get("workTop").and_then(Value::as_i64).unwrap_or(0) as i32,
                obj.get("workRight").and_then(Value::as_i64).unwrap_or(1920) as i32,
                obj.get("workBottom").and_then(Value::as_i64).unwrap_or(1040) as i32,
            );
            let dpi = obj.get("dpiScale").and_then(Value::as_f64).unwrap_or(1.0) as f32;
            let file_type = obj
                .get("type")
                .or_else(|| obj.get("fileType"))
                .and_then(Value::as_str)
                .unwrap_or("document");
            let cw = obj.get("contentWidth").and_then(Value::as_i64).unwrap_or(0) as i32;
            let ch = obj.get("contentHeight").and_then(Value::as_i64).unwrap_or(0) as i32;
            let fallback = obj
                .get("isFallbackCard")
                .and_then(Value::as_bool)
                .unwrap_or(false);
            let rect = QuickLookLayout::compute_window_rect(work, dpi, file_type, cw, ch, fallback, None);
            Ok(serde_json::to_value(rect).unwrap_or(Value::Null))
        })?;

        router.register_fn(OVERLAYS_MODULE_ID, RPC_QUICKLOOK_RESOLVE_HTML, move |req| {
            let root = req
                .payload
                .get("rootHtmlPath")
                .and_then(Value::as_str)
                .unwrap_or_default();
            let rel = req
                .payload
                .get("relativePath")
                .and_then(Value::as_str)
                .unwrap_or_default();
            let res = QuickLookLayout::resolve_sandboxed_html_resource(root, rel);
            Ok(serde_json::to_value(res).unwrap_or(Value::Null))
        })?;

        router.register_fn(OVERLAYS_MODULE_ID, RPC_QUICKLOOK_STEP_ORDERED, move |req| {
            let list: Vec<String> = req
                .payload
                .get("orderedPaths")
                .and_then(Value::as_array)
                .map(|arr| {
                    arr.iter()
                        .filter_map(Value::as_str)
                        .map(str::to_string)
                        .collect()
                })
                .unwrap_or_default();
            let current = req
                .payload
                .get("currentPath")
                .and_then(Value::as_str)
                .unwrap_or_default();
            let delta = req.payload.get("delta").and_then(Value::as_i64).unwrap_or(1) as i32;
            let next = QuickLookExplorerSync::resolve_ordered_sibling_path(&list, current, delta);
            Ok(json!({ "nextPath": next }))
        })?;

        Ok(())
    }

    fn on_activate(&self) -> Result<(), String> {
        t3k_info!("激活系统原生浮层模块 (t3k-overlays)");
        Ok(())
    }

    fn on_deactivate(&self) -> Result<(), String> {
        self.spotlight
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .hide_now();
        t3k_info!("停用系统原生浮层模块 (t3k-overlays)");
        Ok(())
    }
}

fn parse_optional_coord(payload: &Value, key: &str) -> Option<i32> {
    let val = payload.get(key)?;
    if let Some(i) = val.as_i64() {
        return i32::try_from(i).ok();
    }
    if let Some(f) = val.as_f64()
        && f.is_finite()
        && f >= i32::MIN as f64
        && f <= i32::MAX as f64
    {
        return Some(f.round() as i32);
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;
    use t3k_extension_sdk::{ModuleRegistry, RpcRequest};

    #[test]
    fn overlays_module_registers_and_dispatches_all_routes() {
        let mut reg = ModuleRegistry::new();
        reg.register(Box::new(OverlaysFeatureModule::new()))
            .expect("register overlays module");

        let sp = reg.dispatch_rpc(&RpcRequest {
            method: RPC_SPOTLIGHT_TRIGGER.into(),
            trace_id: "tr-1".into(),
            payload: json!({ "x": 320, "y": 240, "nowMs": 100 }),
        });
        assert!(sp.ok);
        assert_eq!(sp.data.unwrap()["triggered"], json!(true));

        let ann = reg.dispatch_rpc(&RpcRequest {
            method: RPC_ANNOTATOR_TOGGLE.into(),
            trace_id: "tr-2".into(),
            payload: json!({}),
        });
        assert!(ann.ok);
        assert_eq!(ann.data.unwrap()["mode"], json!("drawing"));

        let ql = reg.dispatch_rpc(&RpcRequest {
            method: RPC_QUICKLOOK_RESOLVE_HTML.into(),
            trace_id: "tr-3".into(),
            payload: json!({
                "rootHtmlPath": r"C:\Demo\index.html",
                "relativePath": "../escape.css"
            }),
        });
        assert!(ql.ok);
        assert_eq!(ql.data.unwrap()["allowed"], json!(false));
    }

    #[test]
    fn host_bridges_persist_rfc7396_patches_sync_from_config_and_emit_p3_events() {
        let store = Arc::new(ConfigStore::from_value(json!({
            "spotlight": {
                "spotlightSize": 420,
                "spotlightColor": "#10b981",
                "doubleCtrlMode": "zoom"
            },
            "screenAnnotator": {
                "defaultTool": "arrow",
                "defaultColor": "#3B82F6"
            }
        })));
        let persisted_calls: Arc<Mutex<Vec<(String, Value)>>> = Arc::new(Mutex::new(Vec::new()));
        let spotlight_events: Arc<Mutex<Vec<(String, Value)>>> = Arc::new(Mutex::new(Vec::new()));
        let annotator_events: Arc<Mutex<Vec<(String, Value)>>> = Arc::new(Mutex::new(Vec::new()));

        let store_c = Arc::clone(&store);
        let p_c = Arc::clone(&persisted_calls);
        let sp_c = Arc::clone(&spotlight_events);
        let an_c = Arc::clone(&annotator_events);

        let module = OverlaysFeatureModule::new().with_host_bridges(
            Some(Arc::new(move |ptr, patch| {
                p_c.lock().unwrap().push((ptr.to_string(), patch.clone()));
                let key_root = ptr.trim_start_matches('/');
                let _ = store_c.merge_patch(&json!({ key_root: patch }), key_root);
            })),
            Some(Arc::new(move |action, payload| {
                sp_c.lock().unwrap().push((action.to_string(), payload.clone()));
            })),
            Some(Arc::new(move |action, payload| {
                an_c.lock().unwrap().push((action.to_string(), payload.clone()));
            })),
        );
        module.sync_from_config_store(&store);

        let mut reg = ModuleRegistry::new();
        reg.register(Box::new(module)).expect("register module");

        // 启动水合验证
        let sp_cur = reg
            .dispatch_rpc(&RpcRequest {
                method: RPC_SPOTLIGHT_GET_SETTINGS.into(),
                trace_id: "tr-hydrate-1".into(),
                payload: json!({}),
            })
            .data
            .unwrap();
        assert_eq!(sp_cur["spotlightSize"], json!(420));
        assert_eq!(sp_cur["spotlightColor"], json!("#10b981"));
        assert_eq!(sp_cur["doubleCtrlMode"], json!("zoom"));

        // RFC 7396 增量更新：仅更新 spotlightSize，必须保留 spotlightColor 与 doubleCtrlMode 并落盘+推 P3
        let upd = reg.dispatch_rpc(&RpcRequest {
            method: RPC_SPOTLIGHT_UPDATE_SETTINGS.into(),
            trace_id: "tr-upd-1".into(),
            payload: json!({ "spotlightSize": 512 }),
        });
        assert!(upd.ok);
        assert_eq!(store.get_or("/spotlight/spotlightSize", 0), 512);
        assert_eq!(store.get_or("/spotlight/spotlightColor", String::new()), "#10b981");
        assert_eq!(store.get_or("/spotlight/doubleCtrlMode", String::new()), "zoom");

        // spotlight.trigger / dismiss 驱动 P3 SpotlightShow / SpotlightHide
        assert!(
            reg.dispatch_rpc(&RpcRequest {
                method: RPC_SPOTLIGHT_TRIGGER.into(),
                trace_id: "tr-trig-1".into(),
                payload: json!({ "x": 100, "y": 200, "nowMs": 50 }),
            })
            .ok
        );
        assert!(
            reg.dispatch_rpc(&RpcRequest {
                method: RPC_SPOTLIGHT_DISMISS.into(),
                trace_id: "tr-dis-1".into(),
                payload: json!({ "nowMs": 90 }),
            })
            .ok
        );

        let sp_ev = spotlight_events.lock().unwrap();
        assert_eq!(sp_ev[0].0, "SpotlightUpdateSettings");
        assert_eq!(sp_ev[1].0, "SpotlightShow");
        assert_eq!(sp_ev[1].1["doubleCtrlMode"], json!("zoom"));
        assert_eq!(sp_ev[2].0, "SpotlightHide");

        // screenAnnotator.updateSettings + toggle 驱动持久化与 P3 AnnotatorToggle
        assert!(
            reg.dispatch_rpc(&RpcRequest {
                method: RPC_ANNOTATOR_UPDATE_SETTINGS.into(),
                trace_id: "tr-ann-upd".into(),
                payload: json!({ "defaultStrokeWidth": 8.0 }),
            })
            .ok
        );
        assert_eq!(store.get_or("/screenAnnotator/defaultTool", String::new()), "arrow");
        assert_eq!(store.get_or("/screenAnnotator/defaultStrokeWidth", 0.0_f64), 8.0);

        assert!(
            reg.dispatch_rpc(&RpcRequest {
                method: RPC_ANNOTATOR_TOGGLE.into(),
                trace_id: "tr-ann-tog".into(),
                payload: json!({}),
            })
            .ok
        );
        let an_ev = annotator_events.lock().unwrap();
        assert_eq!(an_ev[0].0, "AnnotatorUpdateSettings");
        assert_eq!(an_ev[1].0, "AnnotatorToggle");
        assert_eq!(an_ev[1].1["mode"], json!("drawing"));
        assert_eq!(persisted_calls.lock().unwrap().len(), 2);
    }

    #[test]
    fn spotlight_trigger_omits_absent_xy_and_forwards_explicit_xy() {
        let spotlight_events: Arc<Mutex<Vec<(String, Value)>>> = Arc::new(Mutex::new(Vec::new()));
        let sp_c = Arc::clone(&spotlight_events);

        let module = OverlaysFeatureModule::new().with_host_bridges(
            None,
            Some(Arc::new(move |action, payload| {
                sp_c.lock().unwrap().push((action.to_string(), payload.clone()));
            })),
            None,
        );

        let mut reg = ModuleRegistry::new();
        reg.register(Box::new(module)).expect("register module");

        // 1. 缺省 {} 不应注入 x / y，交由 P3 OverlayHost 回落到实时鼠标指针坐标
        let empty_resp = reg.dispatch_rpc(&RpcRequest {
            method: RPC_SPOTLIGHT_TRIGGER.into(),
            trace_id: "tr-empty-xy".into(),
            payload: json!({}),
        });
        assert!(empty_resp.ok);

        // 2. 非数值/空值也不应注入 x / y
        let null_resp = reg.dispatch_rpc(&RpcRequest {
            method: RPC_SPOTLIGHT_TRIGGER.into(),
            trace_id: "tr-null-xy".into(),
            payload: json!({ "x": null, "y": "invalid", "nowMs": 20 }),
        });
        assert!(null_resp.ok);

        // 3. 显式传入 {"x": 120, "y": 240} 必须原样透传
        let explicit_resp = reg.dispatch_rpc(&RpcRequest {
            method: RPC_SPOTLIGHT_TRIGGER.into(),
            trace_id: "tr-explicit-xy".into(),
            payload: json!({ "x": 120, "y": 240, "nowMs": 40 }),
        });
        assert!(explicit_resp.ok);

        let events = spotlight_events.lock().unwrap();
        assert_eq!(events.len(), 3);
        assert_eq!(events[0].0, "SpotlightShow");
        assert!(events[0].1.get("x").is_none());
        assert!(events[0].1.get("y").is_none());

        assert_eq!(events[1].0, "SpotlightShow");
        assert!(events[1].1.get("x").is_none());
        assert!(events[1].1.get("y").is_none());

        assert_eq!(events[2].0, "SpotlightShow");
        assert_eq!(events[2].1.get("x"), Some(&json!(120)));
        assert_eq!(events[2].1.get("y"), Some(&json!(240)));
    }
}

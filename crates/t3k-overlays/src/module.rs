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
use t3k_graphics::RectI;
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

/// 系统原生浮层总成模块（聚合聚光灯、屏幕画图与 QuickLook 路由）。
pub struct OverlaysFeatureModule {
    spotlight: Arc<Mutex<SpotlightOverlay>>,
    annotator: Arc<Mutex<ScreenAnnotatorOverlay>>,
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
        }
    }

    pub fn spotlight(&self) -> &Arc<Mutex<SpotlightOverlay>> {
        &self.spotlight
    }

    pub fn annotator(&self) -> &Arc<Mutex<ScreenAnnotatorOverlay>> {
        &self.annotator
    }

    /// 从统一配置中心 `ConfigStore` 同步聚光灯与屏幕画图设置。
    pub fn sync_from_config_store(&self, store: &ConfigStore) {
        if let Some(patch) = store.get_value("/spotlight") {
            let mut guard = self.spotlight.lock().unwrap_or_else(|p| p.into_inner());
            let mut base = serde_json::to_value(guard.settings()).unwrap_or_else(|_| json!({}));
            apply_rfc7396_merge_patch(&mut base, &patch);
            if let Ok(updated) = serde_json::from_value::<SpotlightSettings>(base) {
                guard.update_settings(updated);
            }
        }
        if let Some(patch) = store.get_value("/screenAnnotator") {
            let mut guard = self.annotator.lock().unwrap_or_else(|p| p.into_inner());
            let mut base = serde_json::to_value(guard.settings()).unwrap_or_else(|_| json!({}));
            apply_rfc7396_merge_patch(&mut base, &patch);
            if let Ok(updated) = serde_json::from_value::<ScreenAnnotatorSettings>(base) {
                guard.update_settings(updated);
            }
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
            router.register_fn(OVERLAYS_MODULE_ID, RPC_SPOTLIGHT_UPDATE_SETTINGS, move |req| {
                let mut guard = sp.lock().unwrap_or_else(|p| p.into_inner());
                let mut merged = serde_json::to_value(guard.settings()).unwrap_or(json!({}));
                apply_rfc7396_merge_patch(&mut merged, &req.payload);
                let updated: SpotlightSettings = serde_json::from_value(merged)
                    .map_err(|e| RpcError::new("INVALID_SETTINGS", e.to_string()))?;
                guard.update_settings(updated);
                Ok(json!({ "success": true }))
            })?;
        }
        {
            let sp = Arc::clone(&self.spotlight);
            router.register_fn(OVERLAYS_MODULE_ID, RPC_SPOTLIGHT_TRIGGER, move |req| {
                let x = req.payload.get("x").and_then(Value::as_i64).unwrap_or(0) as i32;
                let y = req.payload.get("y").and_then(Value::as_i64).unwrap_or(0) as i32;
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
                let mut guard = sp.lock().unwrap_or_else(|p| p.into_inner());
                let triggered = guard.trigger((x, y), now_ms, bypass, reduced);
                Ok(json!({
                    "triggered": triggered,
                    "animState": guard.anim_state(),
                }))
            })?;
        }
        {
            let sp = Arc::clone(&self.spotlight);
            router.register_fn(OVERLAYS_MODULE_ID, RPC_SPOTLIGHT_DISMISS, move |req| {
                let now_ms = req.payload.get("nowMs").and_then(Value::as_u64).unwrap_or(1);
                let mut guard = sp.lock().unwrap_or_else(|p| p.into_inner());
                guard.dismiss(now_ms);
                Ok(json!({ "animState": guard.anim_state() }))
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
            router.register_fn(OVERLAYS_MODULE_ID, RPC_ANNOTATOR_UPDATE_SETTINGS, move |req| {
                let mut guard = ann.lock().unwrap_or_else(|p| p.into_inner());
                let mut merged = serde_json::to_value(guard.settings()).unwrap_or(json!({}));
                apply_rfc7396_merge_patch(&mut merged, &req.payload);
                let updated: ScreenAnnotatorSettings = serde_json::from_value(merged)
                    .map_err(|e| RpcError::new("INVALID_SETTINGS", e.to_string()))?;
                guard.update_settings(updated);
                Ok(json!({ "success": true }))
            })?;
        }
        {
            let ann = Arc::clone(&self.annotator);
            router.register_fn(OVERLAYS_MODULE_ID, RPC_ANNOTATOR_TOGGLE, move |_req| {
                let mut guard = ann.lock().unwrap_or_else(|p| p.into_inner());
                let next_mode = guard.toggle();
                Ok(json!({
                    "mode": next_mode,
                    "strokeCount": guard.document().strokes().len(),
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
}

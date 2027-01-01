//! `t3k-capture-grab` `FeatureModule` 声明与 `captureGrab.*` RPC 路由注册器。
//!
//! 归属故障域：`FaultDomain::CoreHost`；激活策略：`ActivationPolicy::LazyOnHotkey`。

use std::sync::{Arc, Mutex};

use serde_json::{Value, json};
use t3k_config::ConfigStore;
use t3k_extension_sdk::{
    ActivationPolicy, CompatDimension, ConfigSectionSpec, FaultDomain, FeatureModule, HotkeySpec,
    ModuleDescriptor, RpcRegistrationError, RpcRouter,
};
use t3k_system::RectI;
use t3k_logging::t3k_info;

#[cfg(feature = "full")]
use crate::history::CaptureHistory;
use crate::history::CaptureRegionHistory;
use crate::multi_monitor::{
    CAPTURE_OVERLAY_RENDERER_CONFIG_KEY, CaptureOverlayRendererPreference,
};
use crate::selection::{
    CaptureFilenameTemplate, DEFAULT_CAPTURE_FILENAME_TEMPLATE, FilenameTemplateContext,
};

pub const CAPTURE_GRAB_MODULE_ID: &str = "capture_grab";
pub const CAPTURE_GRAB_I18N_NAMESPACE: &str = "capture";

pub const RPC_CAPTURE_GET_RENDERER_PREF: &str = "captureGrab.getRendererPreference";
pub const RPC_CAPTURE_SET_RENDERER_PREF: &str = "captureGrab.setRendererPreference";
pub const RPC_CAPTURE_LIST_REGION_HISTORY: &str = "captureGrab.listRegionHistory";
pub const RPC_CAPTURE_RECORD_REGION: &str = "captureGrab.recordRegion";
pub const RPC_CAPTURE_LIST_HISTORY: &str = "captureGrab.listCaptureHistory";
pub const RPC_CAPTURE_FORMAT_FILENAME: &str = "captureGrab.formatFilename";

/// 硬件采图与多屏覆盖层宿主扩展模块实现。
pub struct CaptureGrabFeatureModule {
    renderer_pref: Arc<Mutex<CaptureOverlayRendererPreference>>,
    region_history: Arc<Mutex<CaptureRegionHistory>>,
    #[cfg(feature = "full")]
    capture_history: Arc<Mutex<CaptureHistory>>,
}

impl Default for CaptureGrabFeatureModule {
    fn default() -> Self {
        Self::new()
    }
}

impl CaptureGrabFeatureModule {
    pub fn new() -> Self {
        Self {
            renderer_pref: Arc::new(Mutex::new(CaptureOverlayRendererPreference::Auto)),
            region_history: Arc::new(Mutex::new(CaptureRegionHistory::new())),
            #[cfg(feature = "full")]
            capture_history: Arc::new(Mutex::new(CaptureHistory::default())),
        }
    }

    pub fn region_history(&self) -> &Arc<Mutex<CaptureRegionHistory>> {
        &self.region_history
    }

    #[cfg(feature = "full")]
    pub fn capture_history(&self) -> &Arc<Mutex<CaptureHistory>> {
        &self.capture_history
    }

    /// 从统一配置中心 `ConfigStore` 同步多屏硬件覆盖层渲染后端偏好设置。
    pub fn sync_from_config_store(&self, store: &ConfigStore) {
        let raw: String = store.get_or("/capture/overlayRenderer", "auto".to_string());
        let parsed = CaptureOverlayRendererPreference::parse(&raw);
        *self.renderer_pref.lock().unwrap_or_else(|p| p.into_inner()) = parsed;
    }
}

impl FeatureModule for CaptureGrabFeatureModule {
    fn descriptor(&self) -> ModuleDescriptor {
        ModuleDescriptor {
            id: CAPTURE_GRAB_MODULE_ID.to_string(),
            i18n_namespace: CAPTURE_GRAB_I18N_NAMESPACE.to_string(),
            fault_domain: FaultDomain::CoreHost,
            activation_policy: ActivationPolicy::LazyOnHotkey,
            hotkeys: vec![HotkeySpec {
                action_id: "capture.region".to_string(),
                default_shortcut: "F1".to_string(),
                allow_in_fullscreen_default: true,
            }],
            config_sections: vec![ConfigSectionSpec {
                section_pointer: "/capture".to_string(),
                schema_version: 2,
                defaults: json!({
                    "overlayRenderer": CaptureOverlayRendererPreference::Auto.as_str(),
                    "filenameTemplate": DEFAULT_CAPTURE_FILENAME_TEMPLATE,
                    "rendererConfigKey": CAPTURE_OVERLAY_RENDERER_CONFIG_KEY,
                }),
            }],
            compat_dimensions: vec![
                CompatDimension::OsAndDesktopShell,
                CompatDimension::GraphicsColorAndHdr,
                CompatDimension::DisplayTopologyAndVirtualDesktop,
                CompatDimension::AccessibilityHighContrastAndTextScale,
                CompatDimension::HighRateInputAndFullscreenGuard,
            ],
        }
    }

    fn register_rpc(&self, router: &mut RpcRouter) -> Result<(), RpcRegistrationError> {
        {
            let pref = Arc::clone(&self.renderer_pref);
            router.register_fn(CAPTURE_GRAB_MODULE_ID, RPC_CAPTURE_GET_RENDERER_PREF, move |_| {
                let val = *pref.lock().unwrap_or_else(|p| p.into_inner());
                Ok(json!({ "overlayRenderer": val.as_str() }))
            })?;
        }
        {
            let pref = Arc::clone(&self.renderer_pref);
            router.register_fn(
                CAPTURE_GRAB_MODULE_ID,
                RPC_CAPTURE_SET_RENDERER_PREF,
                move |req| {
                    let raw = req
                        .payload
                        .get("overlayRenderer")
                        .and_then(Value::as_str)
                        .unwrap_or("auto");
                    let parsed = CaptureOverlayRendererPreference::parse(raw);
                    *pref.lock().unwrap_or_else(|p| p.into_inner()) = parsed;
                    Ok(json!({ "success": true, "overlayRenderer": parsed.as_str() }))
                },
            )?;
        }
        {
            let rh = Arc::clone(&self.region_history);
            router.register_fn(
                CAPTURE_GRAB_MODULE_ID,
                RPC_CAPTURE_LIST_REGION_HISTORY,
                move |_| {
                    let entries = rh.lock().unwrap_or_else(|p| p.into_inner()).entries();
                    Ok(serde_json::to_value(entries).unwrap_or(Value::Array(Vec::new())))
                },
            )?;
        }
        {
            let rh = Arc::clone(&self.region_history);
            router.register_fn(CAPTURE_GRAB_MODULE_ID, RPC_CAPTURE_RECORD_REGION, move |req| {
                let left = req.payload.get("left").and_then(Value::as_i64).unwrap_or(0) as i32;
                let top = req.payload.get("top").and_then(Value::as_i64).unwrap_or(0) as i32;
                let right = req.payload.get("right").and_then(Value::as_i64).unwrap_or(0) as i32;
                let bottom = req.payload.get("bottom").and_then(Value::as_i64).unwrap_or(0) as i32;
                let now_ms = req.payload.get("nowMs").and_then(Value::as_i64).unwrap_or(1);
                let ok = rh
                    .lock()
                    .unwrap_or_else(|p| p.into_inner())
                    .record(RectI::new(left, top, right, bottom), now_ms);
                Ok(json!({ "recorded": ok }))
            })?;
        }
        #[cfg(feature = "full")]
        {
            let ch = Arc::clone(&self.capture_history);
            router.register_fn(CAPTURE_GRAB_MODULE_ID, RPC_CAPTURE_LIST_HISTORY, move |_| {
                Ok(ch
                    .lock()
                    .unwrap_or_else(|p| p.into_inner())
                    .to_metadata_json())
            })?;
        }
        router.register_fn(
            CAPTURE_GRAB_MODULE_ID,
            RPC_CAPTURE_FORMAT_FILENAME,
            move |req| {
                let tmpl = req
                    .payload
                    .get("template")
                    .and_then(Value::as_str)
                    .unwrap_or(DEFAULT_CAPTURE_FILENAME_TEMPLATE);
                let ext = req
                    .payload
                    .get("extension")
                    .and_then(Value::as_str)
                    .unwrap_or("png");
                let ctx: FilenameTemplateContext = req
                    .payload
                    .get("context")
                    .cloned()
                    .and_then(|v| serde_json::from_value(v).ok())
                    .unwrap_or_default();
                let formatted = CaptureFilenameTemplate::format_filename(tmpl, &ctx, ext);
                Ok(json!({ "filename": formatted }))
            },
        )?;
        Ok(())
    }

    fn on_activate(&self) -> Result<(), String> {
        t3k_info!("激活多屏硬件采图与覆盖层宿主模块 (t3k-capture-grab)");
        Ok(())
    }

    fn on_deactivate(&self) -> Result<(), String> {
        self.region_history
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .reset_cursor();
        t3k_info!("停用多屏硬件采图与覆盖层宿主模块 (t3k-capture-grab)");
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use t3k_extension_sdk::{ModuleRegistry, RpcRequest};

    #[test]
    fn capture_grab_module_registers_and_handles_rpc() {
        let mut reg = ModuleRegistry::new();
        reg.register(Box::new(CaptureGrabFeatureModule::new()))
            .expect("register capture grab module");

        let r1 = reg.dispatch_rpc(&RpcRequest {
            method: RPC_CAPTURE_SET_RENDERER_PREF.into(),
            trace_id: "cg-1".into(),
            payload: json!({ "overlayRenderer": "software" }),
        });
        assert!(r1.ok);
        assert_eq!(r1.data.unwrap()["overlayRenderer"], json!("software"));

        let r2 = reg.dispatch_rpc(&RpcRequest {
            method: RPC_CAPTURE_RECORD_REGION.into(),
            trace_id: "cg-2".into(),
            payload: json!({ "left": -1200, "top": 50, "right": -400, "bottom": 650, "nowMs": 100 }),
        });
        assert!(r2.ok);
        assert_eq!(r2.data.unwrap()["recorded"], json!(true));
    }
}

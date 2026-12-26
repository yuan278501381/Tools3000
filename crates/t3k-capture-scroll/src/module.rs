//! `t3k-capture-scroll` 功能扩展模块注册（实现 `t3k_extension_sdk::FeatureModule`）。
//!
//! 声明 `FaultDomain::CoreHost` + `ActivationPolicy::LazyOnCommand`，零冷启动预载。
//!
//! Copyright (c) 2026 Yy1 (yuan278501381) & Tools3000 contributors. GPL-3.0 License.

use serde_json::{Value, json};
use t3k_extension_sdk::{
    ActivationPolicy, CompatDimension, ConfigSectionSpec, FaultDomain, FeatureModule, HotkeySpec,
    ModuleDescriptor, RpcError, RpcRegistrationError, RpcRouter,
};
use t3k_graphics::{ImageBuf, PixelFormat};

use crate::collage::{CollageLayoutEngine, CollageStyleOptions, CollageTileItem};
use crate::scroll_1d::ManualResyncPolicy;

pub const CAPTURE_SCROLL_MODULE_ID: &str = "capture_scroll";

#[derive(Debug, Default)]
pub struct CaptureScrollFeatureModule;

impl CaptureScrollFeatureModule {
    pub const fn new() -> Self {
        Self
    }
}

impl FeatureModule for CaptureScrollFeatureModule {
    fn descriptor(&self) -> ModuleDescriptor {
        ModuleDescriptor {
            id: CAPTURE_SCROLL_MODULE_ID.to_string(),
            i18n_namespace: "capture".to_string(),
            fault_domain: FaultDomain::CoreHost,
            activation_policy: ActivationPolicy::LazyOnCommand,
            hotkeys: vec![HotkeySpec {
                action_id: "capture.scroll".to_string(),
                default_shortcut: "Alt+Shift+L".to_string(),
                allow_in_fullscreen_default: false,
            }],
            config_sections: vec![ConfigSectionSpec {
                section_pointer: "/capture/scroll".to_string(),
                schema_version: 1,
                defaults: json!({
                    "speedPreset": "normal",
                    "maxOutputBytes": 268435456,
                    "collageGapPx": 12,
                    "collagePaddingPx": 20,
                    "collageCornerRadiusPx": 10,
                }),
            }],
            compat_dimensions: vec![
                CompatDimension::OsAndDesktopShell,
                CompatDimension::DisplayTopologyAndVirtualDesktop,
                CompatDimension::I18n16LocalesAndRtl,
            ],
        }
    }

    fn register_rpc(&self, router: &mut RpcRouter) -> Result<(), RpcRegistrationError> {
        let mod_id = CAPTURE_SCROLL_MODULE_ID.to_string();

        router.register_fn(mod_id.clone(), "scroll.status", |_req| {
            let resync = ManualResyncPolicy::production();
            Ok(json!({
                "module": CAPTURE_SCROLL_MODULE_ID,
                "engine": "pure_rust_zero_opencv",
                "requiredForwardHits": resync.required_forward_hits,
                "allowSettleOnlyResync": resync.allow_settle_only_resync,
            }))
        })?;

        router.register_fn(mod_id, "scroll.computeCollageLayout", |req| {
            let sizes = req
                .payload
                .get("tileSizes")
                .and_then(Value::as_array)
                .ok_or_else(|| RpcError::new("INVALID_PARAMS", "missing array field 'tileSizes'"))?;
            let opts: CollageStyleOptions = req
                .payload
                .get("options")
                .cloned()
                .and_then(|v| serde_json::from_value(v).ok())
                .unwrap_or_default();

            let mut items = Vec::with_capacity(sizes.len());
            for entry in sizes {
                let w = entry.get("width").and_then(Value::as_u64).unwrap_or(0) as u32;
                let h = entry.get("height").and_then(Value::as_u64).unwrap_or(0) as u32;
                let rot = entry.get("rotationQuarter").and_then(Value::as_i64).unwrap_or(0) as i32;
                let img = ImageBuf::new_zeroed(w.clamp(1, 4096), h.clamp(1, 4096), PixelFormat::Gray8)
                    .ok_or_else(|| RpcError::new("INVALID_PARAMS", "invalid tile dimension"))?;
                let mut tile = CollageTileItem::new(img);
                tile.rotation_quarter = rot;
                items.push(tile);
            }
            let layout = CollageLayoutEngine::compute_layout(&items, opts);
            serde_json::to_value(layout)
                .map_err(|e| RpcError::new("INTERNAL_ERROR", format!("serialize collage layout failed: {e}")))
        })?;

        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use t3k_extension_sdk::{ModuleRegistry, ModuleState, RpcRequest};

    use super::*;

    #[test]
    fn capture_scroll_module_registers_lazily_and_computes_collage_layout_via_rpc() {
        let mut reg = ModuleRegistry::new();
        reg.register(Box::new(CaptureScrollFeatureModule::new()))
            .expect("capture_scroll module descriptor must validate");
        assert_eq!(reg.state_of(CAPTURE_SCROLL_MODULE_ID), Some(ModuleState::Registered));

        let resp = reg.dispatch_rpc(&RpcRequest {
            method: "scroll.computeCollageLayout".to_string(),
            trace_id: "trace-scroll-01".to_string(),
            payload: json!({
                "tileSizes": [
                    { "width": 200, "height": 100, "rotationQuarter": 0 },
                    { "width": 100, "height": 200, "rotationQuarter": 1 }
                ],
                "options": {
                    "mode": "vertical",
                    "uniform_align": true,
                    "gap_px": 10,
                    "padding_px": 20,
                    "corner_radius_px": 8,
                    "drop_shadow": true,
                    "background": "white"
                }
            }),
        });
        assert!(resp.ok);
        let data = resp.data.unwrap();
        assert_eq!(data["canvas_width"], 240);
        assert_eq!(data["canvas_height"], 250);
    }
}

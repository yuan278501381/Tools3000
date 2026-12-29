//! `t3k-remapper` 对 `t3k-extension-sdk::FeatureModule` 的统一扩展接入与 `keyboardRemapper.*` / `mouseRemapper.*` RPC 路由。

use std::sync::{Arc, Mutex};

use serde_json::{Value, json};
use t3k_extension_sdk::{
    ActivationPolicy, CompatDimension, ConfigSectionSpec, FaultDomain, FeatureModule,
    ModuleDescriptor, RpcRegistrationError, RpcRouter,
};
use t3k_logging::t3k_info;

use crate::constants::{KEYBOARD_CONFIG_SECTION, MODULE_ID, MOUSE_CONFIG_SECTION};
use crate::keyboard::KeyboardRemapperController;
use crate::mouse::MouseRemapperController;

/// 设置持久化回调：参数为 `(config_pointer, latest_settings_json)`。
pub type RemapperPersistHook = Arc<dyn Fn(&str, &Value) + Send + Sync>;

/// 键鼠统一映射功能模块（归属 `FaultDomain::CoreHost`，零 FFI 直连 `tools3000_kbd_remap_rs`）。
pub struct RemapperModule {
    keyboard: Arc<KeyboardRemapperController>,
    mouse: Arc<MouseRemapperController>,
    persist_hook: Arc<Mutex<Option<RemapperPersistHook>>>,
}

impl Default for RemapperModule {
    fn default() -> Self {
        Self::new(
            Arc::new(KeyboardRemapperController::default()),
            Arc::new(MouseRemapperController::default()),
        )
    }
}

impl RemapperModule {
    pub fn new(
        keyboard: Arc<KeyboardRemapperController>,
        mouse: Arc<MouseRemapperController>,
    ) -> Self {
        Self {
            keyboard,
            mouse,
            persist_hook: Arc::new(Mutex::new(None)),
        }
    }

    pub fn with_persist_hook(self, hook: RemapperPersistHook) -> Self {
        *self.persist_hook.lock().unwrap_or_else(|p| p.into_inner()) = Some(hook);
        self
    }

    pub fn keyboard(&self) -> &Arc<KeyboardRemapperController> {
        &self.keyboard
    }

    pub fn mouse(&self) -> &Arc<MouseRemapperController> {
        &self.mouse
    }
}

impl FeatureModule for RemapperModule {
    fn descriptor(&self) -> ModuleDescriptor {
        ModuleDescriptor {
            id: MODULE_ID.to_string(),
            i18n_namespace: MODULE_ID.to_string(),
            fault_domain: FaultDomain::CoreHost,
            activation_policy: ActivationPolicy::LazyOnCommand,
            hotkeys: Vec::new(),
            config_sections: vec![
                ConfigSectionSpec {
                    section_pointer: KEYBOARD_CONFIG_SECTION.to_string(),
                    schema_version: 1,
                    defaults: self.keyboard.get_settings_json(),
                },
                ConfigSectionSpec {
                    section_pointer: MOUSE_CONFIG_SECTION.to_string(),
                    schema_version: 1,
                    defaults: self.mouse.get_settings_json(),
                },
            ],
            compat_dimensions: vec![
                CompatDimension::OsAndDesktopShell,
                CompatDimension::HighRateInputAndFullscreenGuard,
                CompatDimension::I18n16LocalesAndRtl,
                CompatDimension::CrossArchAndPowerLifecycle,
                CompatDimension::PortableAndAtomicPersistence,
            ],
        }
    }

    fn register_rpc(&self, router: &mut RpcRouter) -> Result<(), RpcRegistrationError> {
        // ── keyboardRemapper.* ──
        let kb = Arc::clone(&self.keyboard);
        router.register_fn(MODULE_ID, "keyboardRemapper.getSettings", move |_req| {
            Ok(kb.get_settings_json())
        })?;

        let kb = Arc::clone(&self.keyboard);
        let hook_kb = Arc::clone(&self.persist_hook);
        router.register_fn(MODULE_ID, "keyboardRemapper.updateSettings", move |req| {
            let res = kb.update_settings_json(&req.payload);
            let hook = hook_kb.lock().unwrap_or_else(|p| p.into_inner()).clone();
            if let Some(h) = hook {
                h(KEYBOARD_CONFIG_SECTION, &kb.get_settings_json());
            }
            Ok(res)
        })?;

        let kb = Arc::clone(&self.keyboard);
        let hook_kb_p = Arc::clone(&self.persist_hook);
        router.register_fn(MODULE_ID, "keyboardRemapper.applyPreset", move |req| {
            let preset = req
                .payload
                .get("preset")
                .or_else(|| req.payload.get("presetId"))
                .and_then(Value::as_str)
                .unwrap_or("arrows_ijkl");
            let res = kb.apply_preset(preset);
            let hook = hook_kb_p.lock().unwrap_or_else(|p| p.into_inner()).clone();
            if let Some(h) = hook {
                h(KEYBOARD_CONFIG_SECTION, &kb.get_settings_json());
            }
            Ok(res)
        })?;

        let kb = Arc::clone(&self.keyboard);
        router.register_fn(
            MODULE_ID,
            "keyboardRemapper.testLaunchProgram",
            move |req| {
                let target = req.payload.get("program").unwrap_or(&req.payload);
                Ok(kb.test_launch_program(target))
            },
        )?;

        let kb = Arc::clone(&self.keyboard);
        router.register_fn(MODULE_ID, "keyboardRemapper.browseProgram", move |req| {
            Ok(kb.browse_program(&req.payload))
        })?;

        let kb = Arc::clone(&self.keyboard);
        router.register_fn(MODULE_ID, "keyboardRemapper.resetState", move |_req| {
            kb.reset_runtime_state();
            Ok(json!({ "success": true }))
        })?;

        // ── mouseRemapper.* ──
        let ms = Arc::clone(&self.mouse);
        router.register_fn(MODULE_ID, "mouseRemapper.getSettings", move |_req| {
            Ok(ms.get_settings_json())
        })?;

        let ms = Arc::clone(&self.mouse);
        let hook_ms = Arc::clone(&self.persist_hook);
        router.register_fn(MODULE_ID, "mouseRemapper.updateSettings", move |req| {
            let res = ms.update_settings_json(&req.payload);
            let hook = hook_ms.lock().unwrap_or_else(|p| p.into_inner()).clone();
            if let Some(h) = hook {
                h(MOUSE_CONFIG_SECTION, &ms.get_settings_json());
            }
            Ok(res)
        })?;

        let ms = Arc::clone(&self.mouse);
        router.register_fn(MODULE_ID, "mouseRemapper.listDevices", move |_req| {
            let devices = ms.enumerate_mouse_devices();
            Ok(json!({
                "success": true,
                "devices": devices,
            }))
        })?;

        let ms = Arc::clone(&self.mouse);
        router.register_fn(MODULE_ID, "mouseRemapper.resetState", move |_req| {
            ms.reset_runtime_state();
            Ok(json!({ "success": true }))
        })?;

        Ok(())
    }

    fn on_activate(&self) -> Result<(), String> {
        t3k_info!("[Remapper] 键鼠统一映射模块已按需激活 (FaultDomain::CoreHost, rlib 零 FFI)");
        Ok(())
    }

    fn on_deactivate(&self) -> Result<(), String> {
        self.keyboard.reset_runtime_state();
        self.mouse.reset_runtime_state();
        t3k_info!("[Remapper] 键鼠统一映射模块已优雅停用并复位按住键状态机");
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use t3k_extension_sdk::{ModuleRegistry, RpcRequest};

    #[test]
    fn browse_program_delegates_to_registered_handler() {
        let kb = Arc::new(KeyboardRemapperController::default());
        kb.set_browse_program_handler(Arc::new(|payload| {
            let picked = payload
                .get("autoSelectPathForTest")
                .and_then(Value::as_str)
                .unwrap_or(r"C:\Windows\notepad.exe");
            json!({
                "success": true,
                "cancelled": false,
                "path": picked,
            })
        }));
        let ms = Arc::new(MouseRemapperController::default());
        let mut reg = ModuleRegistry::new();
        reg.register(Box::new(RemapperModule::new(kb, ms)))
            .unwrap();

        let resp = reg.dispatch_rpc(&RpcRequest {
            method: "keyboardRemapper.browseProgram".to_string(),
            trace_id: "rm-browse-1".to_string(),
            payload: json!({ "autoSelectPathForTest": r"D:\Tools\app.exe" }),
        });
        assert!(resp.ok);
        let data = resp.data.unwrap();
        assert_eq!(data["cancelled"], json!(false));
        assert_eq!(data["path"], json!(r"D:\Tools\app.exe"));
    }
}

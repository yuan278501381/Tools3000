//! `t3k-tray` 对 `t3k-extension-sdk::FeatureModule` 的统一扩展接入与 `tray.*` 强类型 RPC 路由。

use std::sync::{Arc, Mutex};

use serde_json::{Value, json};
use t3k_extension_sdk::{
    ActivationPolicy, CompatDimension, ConfigSectionSpec, FaultDomain, FeatureModule,
    ModuleDescriptor, RpcError, RpcRegistrationError, RpcRouter,
};
use t3k_logging::t3k_info;

use crate::click_policy::{
    QuickFeatureDispatchPlan, TrayLeftClickAction, TrayLeftClickFeature,
};
use crate::constants::{CONFIG_SECTION_POINTER, DEFAULT_NOTIFICATION_TIMEOUT_MS, MODULE_ID};
use crate::win32_icon::{TrayIconController, TrayNotificationIcon, TraySettings, TrayShellBackend};

/// 托盘动作外部宿主执行器回调（依赖倒置，零业务反向依赖）。
pub type TrayActionHandler = Arc<dyn Fn(&str, &Value) -> Result<Value, String> + Send + Sync>;

/// 托盘多域聚合快照外部提供器（依赖倒置，供宿主组合根注入 8 域原子聚合，消除重复路由）。
pub type TraySnapshotHandler = Arc<dyn Fn(&str) -> Value + Send + Sync>;

/// 托盘设置持久化外部钩子（依赖倒置，供宿主将 `tray.updateSettings` 写回 `/general/tray*`）。
pub type TraySettingsPersistHandler = Arc<dyn Fn(&TraySettings) -> Result<(), String> + Send + Sync>;

/// 系统托盘功能模块（归属 `FaultDomain::CoreHost`，冷启极轻 `ActivationPolicy::EagerTiny`）。
pub struct TrayModule {
    controller: Arc<TrayIconController>,
    action_handler: Arc<Mutex<Option<TrayActionHandler>>>,
    snapshot_handler: Arc<Mutex<Option<TraySnapshotHandler>>>,
    settings_persist_handler: Arc<Mutex<Option<TraySettingsPersistHandler>>>,
    last_actions: Arc<Mutex<Vec<String>>>,
}

impl TrayModule {
    #[cfg(windows)]
    pub fn new() -> Self {
        Self::with_controller(Arc::new(TrayIconController::with_win32_backend()))
    }

    pub fn with_backend(backend: Arc<dyn TrayShellBackend>) -> Self {
        Self::with_controller(Arc::new(TrayIconController::with_backend(backend)))
    }

    pub fn with_controller(controller: Arc<TrayIconController>) -> Self {
        Self {
            controller,
            action_handler: Arc::new(Mutex::new(None)),
            snapshot_handler: Arc::new(Mutex::new(None)),
            settings_persist_handler: Arc::new(Mutex::new(None)),
            last_actions: Arc::new(Mutex::new(Vec::new())),
        }
    }

    pub fn controller(&self) -> &Arc<TrayIconController> {
        &self.controller
    }

    pub fn set_action_handler(&self, handler: TrayActionHandler) {
        *self
            .action_handler
            .lock()
            .unwrap_or_else(|p| p.into_inner()) = Some(handler);
    }

    pub fn set_snapshot_handler(&self, handler: TraySnapshotHandler) {
        *self
            .snapshot_handler
            .lock()
            .unwrap_or_else(|p| p.into_inner()) = Some(handler);
    }

    pub fn set_settings_persist_handler(&self, handler: TraySettingsPersistHandler) {
        *self
            .settings_persist_handler
            .lock()
            .unwrap_or_else(|p| p.into_inner()) = Some(handler);
    }

    pub fn recorded_actions(&self) -> Vec<String> {
        self.last_actions
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .clone()
    }

    fn settings_to_json(s: &TraySettings) -> Value {
        json!({
            "leftClickAction": s.left_click_action.as_str(),
            "leftClickFeature": s.left_click_feature.as_str(),
            "iconTheme": s.icon_theme,
            "tooltipClearDelayMs": s.tooltip_clear_delay_ms,
        })
    }

    fn is_supported_tray_action(action: &str) -> bool {
        matches!(
            action,
            "openSettings"
                | "openAbout"
                | "search"
                | "todo"
                | "clipboard"
                | "screenshot"
                | "recording"
                | "ocr"
                | "pin_paste"
                | "translate"
                | "screenAnnotator"
                | "pauseGesture"
                | "emergencyFlush"
                | "restartElevated"
                | "restartDemoted"
                | "exit"
        )
    }
}

#[cfg(windows)]
impl Default for TrayModule {
    fn default() -> Self {
        Self::new()
    }
}

impl FeatureModule for TrayModule {
    fn descriptor(&self) -> ModuleDescriptor {
        ModuleDescriptor {
            id: MODULE_ID.to_string(),
            i18n_namespace: MODULE_ID.to_string(),
            fault_domain: FaultDomain::CoreHost,
            activation_policy: ActivationPolicy::EagerTiny,
            hotkeys: Vec::new(),
            config_sections: vec![ConfigSectionSpec {
                section_pointer: CONFIG_SECTION_POINTER.to_string(),
                schema_version: 1,
                defaults: Self::settings_to_json(&TraySettings::default()),
            }],
            compat_dimensions: vec![
                CompatDimension::OsAndDesktopShell,
                CompatDimension::DisplayTopologyAndVirtualDesktop,
                CompatDimension::MultiUserAndSessionSecurity,
                CompatDimension::I18n16LocalesAndRtl,
                CompatDimension::AccessibilityHighContrastAndTextScale,
            ],
        }
    }

    fn register_rpc(&self, router: &mut RpcRouter) -> Result<(), RpcRegistrationError> {
        let ctrl = Arc::clone(&self.controller);
        let handler_slot = Arc::clone(&self.action_handler);
        let history = Arc::clone(&self.last_actions);
        router.register_fn(MODULE_ID, "tray.action", move |req| {
            let Some(action) = req.payload.get("action").and_then(Value::as_str) else {
                return Err(RpcError::new("INVALID_PARAMS", "missing tray action"));
            };
            if !Self::is_supported_tray_action(action) {
                return Err(RpcError::new(
                    "UNKNOWN_TRAY_ACTION",
                    format!("unknown tray action: {action}"),
                ));
            }

            let from_left_click = req
                .payload
                .get("fromLeftClick")
                .and_then(Value::as_bool)
                .unwrap_or(false);
            let tooltip_delay_ms = if from_left_click {
                let feat = TrayLeftClickFeature::parse_or_default(action);
                if feat.as_str() == action {
                    QuickFeatureDispatchPlan::for_feature(feat).delay_ms
                } else {
                    0
                }
            } else {
                0
            };

            let handler = handler_slot
                .lock()
                .unwrap_or_else(|p| p.into_inner())
                .clone();

            // 仅在无外部宿主动作处理器时由模块本地直接取反，防止与宿主 `Pause Gestures` 分发器双重取反相互抵消
            if action == "pauseGesture" && handler.is_none() {
                let next = !ctrl.is_gesture_paused();
                ctrl.set_gesture_paused(next);
            }

            {
                let mut log = history.lock().unwrap_or_else(|p| p.into_inner());
                log.push(action.to_string());
            }

            if let Some(cb) = handler {
                let custom = cb(action, &req.payload)
                    .map_err(|e| RpcError::new("TRAY_ACTION_FAILED", e))?;
                return Ok(json!({
                    "success": true,
                    "action": action,
                    "tooltipClearDelayMs": tooltip_delay_ms,
                    "gesturePaused": ctrl.is_gesture_paused(),
                    "result": custom,
                }));
            }

            Ok(json!({
                "success": true,
                "action": action,
                "tooltipClearDelayMs": tooltip_delay_ms,
                "gesturePaused": ctrl.is_gesture_paused(),
            }))
        })?;

        let ctrl = Arc::clone(&self.controller);
        let snap_slot = Arc::clone(&self.snapshot_handler);
        router.register_fn(MODULE_ID, "tray.getSnapshot", move |req| {
            let settings = ctrl.settings();
            let mut base = json!({
                "success": true,
                "ok": true,
                "created": ctrl.is_created(),
                "recreateCount": ctrl.recreate_count(),
                "gesturePaused": ctrl.is_gesture_paused(),
                "tooltip": ctrl.resolved_tooltip(),
                "settings": Self::settings_to_json(&settings),
            });
            let provider = snap_slot
                .lock()
                .unwrap_or_else(|p| p.into_inner())
                .clone();
            if let Some(cb) = provider {
                let extra = cb(&req.trace_id);
                if let (Some(dst), Some(src)) = (base.as_object_mut(), extra.as_object()) {
                    for (k, v) in src {
                        dst.insert(k.clone(), v.clone());
                    }
                }
            }
            Ok(base)
        })?;

        let ctrl = Arc::clone(&self.controller);
        router.register_fn(MODULE_ID, "tray.getSettings", move |_req| {
            let settings = ctrl.settings();
            Ok(Self::settings_to_json(&settings))
        })?;

        let ctrl = Arc::clone(&self.controller);
        let persist_slot = Arc::clone(&self.settings_persist_handler);
        router.register_fn(MODULE_ID, "tray.updateSettings", move |req| {
            if !req.payload.is_object() {
                return Err(RpcError::new("INVALID_PARAMS", "settings object required"));
            }
            let mut next = ctrl.settings();
            if let Some(v) = req.payload.get("leftClickAction").and_then(Value::as_str) {
                next.left_click_action = TrayLeftClickAction::parse_or_default(v);
            }
            if let Some(v) = req.payload.get("leftClickFeature").and_then(Value::as_str) {
                next.left_click_feature = TrayLeftClickFeature::parse_or_default(v);
            }
            let mut icon_theme_changed = false;
            if let Some(v) = req.payload.get("iconTheme").and_then(Value::as_str) {
                let trimmed = v.trim();
                if matches!(trimmed, "system" | "light" | "dark" | "color") {
                    icon_theme_changed = next.icon_theme != trimmed;
                    next.icon_theme = trimmed.to_string();
                }
            }
            if let Some(v) = req
                .payload
                .get("tooltipClearDelayMs")
                .and_then(Value::as_u64)
            {
                next.tooltip_clear_delay_ms = (v as u32).clamp(0, 500);
            }
            if let Some(cb) = persist_slot
                .lock()
                .unwrap_or_else(|p| p.into_inner())
                .clone()
            {
                cb(&next).map_err(|e| RpcError::new("TRAY_SETTINGS_PERSIST_FAILED", e))?;
            }
            ctrl.update_settings(next.clone());
            if icon_theme_changed || req.payload.get("iconTheme").is_some() {
                ctrl.refresh_theme_icon(&next.icon_theme);
            }
            Ok(json!({
                "success": true,
                "settings": Self::settings_to_json(&next),
            }))
        })?;

        let ctrl = Arc::clone(&self.controller);
        router.register_fn(MODULE_ID, "tray.showNotification", move |req| {
            let title = req
                .payload
                .get("title")
                .and_then(Value::as_str)
                .unwrap_or("Tools3000");
            let message = req
                .payload
                .get("message")
                .and_then(Value::as_str)
                .unwrap_or("");
            let icon = match req.payload.get("icon").and_then(Value::as_str) {
                Some("warning") => TrayNotificationIcon::Warning,
                Some("error") => TrayNotificationIcon::Error,
                Some("none") => TrayNotificationIcon::None,
                _ => TrayNotificationIcon::Info,
            };
            let timeout = req
                .payload
                .get("timeoutMs")
                .and_then(Value::as_u64)
                .unwrap_or(u64::from(DEFAULT_NOTIFICATION_TIMEOUT_MS)) as u32;
            let delivered = ctrl
                .show_notification(title, message, icon, timeout)
                .is_ok();
            Ok(json!({
                "success": true,
                "delivered": delivered,
            }))
        })?;

        let ctrl = Arc::clone(&self.controller);
        router.register_fn(MODULE_ID, "tray.recreate", move |_req| {
            let ok = ctrl.recreate().is_ok();
            Ok(json!({
                "success": ok,
                "created": ctrl.is_created(),
                "recreateCount": ctrl.recreate_count(),
            }))
        })?;

        Ok(())
    }

    fn on_activate(&self) -> Result<(), String> {
        t3k_info!("[Tray] 系统托盘模块已激活 (FaultDomain::CoreHost, EagerTiny)");
        Ok(())
    }

    fn on_deactivate(&self) -> Result<(), String> {
        self.controller.destroy();
        t3k_info!("[Tray] 系统托盘模块已优雅停用");
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicBool, Ordering};
    use t3k_extension_sdk::RpcRequest;

    #[derive(Default)]
    struct NoopTrayBackend;

    impl TrayShellBackend for NoopTrayBackend {
        fn register_taskbar_created_message(&self) -> u32 { 0 }
        fn add_icon(&self, _spec: &crate::win32_icon::TrayIconSpec) -> Result<(), u32> { Ok(()) }
        fn modify_icon(&self, _spec: &crate::win32_icon::TrayIconSpec) -> Result<(), u32> { Ok(()) }
        fn delete_icon(&self, _hwnd: usize, _uid: u32) -> Result<(), u32> { Ok(()) }
        fn show_balloon(
            &self,
            _hwnd: usize,
            _uid: u32,
            _title: &str,
            _message: &str,
            _icon: TrayNotificationIcon,
            _timeout_ms: u32,
        ) -> Result<(), u32> {
            Ok(())
        }
        fn query_icon_rect(&self, _hwnd: usize, _uid: u32) -> Option<crate::placement::ScreenRect> {
            None
        }
    }

    #[test]
    fn pause_gesture_avoids_double_negation_when_action_handler_attached() {
        let ctrl = Arc::new(TrayIconController::with_backend(Arc::new(NoopTrayBackend)));
        let mod_tray = TrayModule::with_controller(Arc::clone(&ctrl));
        let ctrl_cb = Arc::clone(&ctrl);
        mod_tray.set_action_handler(Arc::new(move |action, _payload| {
            assert_eq!(action, "pauseGesture");
            let next = !ctrl_cb.is_gesture_paused();
            ctrl_cb.set_gesture_paused(next);
            Ok(json!({ "paused": next }))
        }));

        let mut router = RpcRouter::new();
        mod_tray.register_rpc(&mut router).expect("register rpc");

        let resp = router.dispatch(&RpcRequest {
            method: "tray.action".to_string(),
            trace_id: "t-pg-1".to_string(),
            payload: json!({ "action": "pauseGesture" }),
        });
        assert!(resp.ok, "{resp:?}");
        assert!(ctrl.is_gesture_paused(), "must pause on first click without double negation");
        assert_eq!(resp.data.as_ref().and_then(|v| v.get("gesturePaused")).and_then(Value::as_bool), Some(true));

        let resp2 = router.dispatch(&RpcRequest {
            method: "tray.action".to_string(),
            trace_id: "t-pg-2".to_string(),
            payload: json!({ "action": "pauseGesture" }),
        });
        assert!(resp2.ok);
        assert!(!ctrl.is_gesture_paused(), "must unpause on second click");
    }

    #[test]
    fn tray_update_settings_invokes_persist_hook_and_refreshes_icon_theme() {
        let ctrl = Arc::new(TrayIconController::with_backend(Arc::new(NoopTrayBackend)));
        let mod_tray = TrayModule::with_controller(Arc::clone(&ctrl));
        let persisted = Arc::new(AtomicBool::new(false));
        let persisted_ref = Arc::clone(&persisted);
        mod_tray.set_settings_persist_handler(Arc::new(move |s| {
            assert_eq!(s.icon_theme, "dark");
            assert_eq!(s.left_click_action, TrayLeftClickAction::OpenSettings);
            persisted_ref.store(true, Ordering::Release);
            Ok(())
        }));

        let mut router = RpcRouter::new();
        mod_tray.register_rpc(&mut router).expect("register rpc");

        let resp = router.dispatch(&RpcRequest {
            method: "tray.updateSettings".to_string(),
            trace_id: "t-upd-1".to_string(),
            payload: json!({
                "leftClickAction": "open_settings",
                "iconTheme": "dark"
            }),
        });
        assert!(resp.ok, "{resp:?}");
        assert!(persisted.load(Ordering::Acquire));
        assert_eq!(ctrl.settings().icon_theme, "dark");
        assert_eq!(ctrl.settings().left_click_action, TrayLeftClickAction::OpenSettings);
    }
}

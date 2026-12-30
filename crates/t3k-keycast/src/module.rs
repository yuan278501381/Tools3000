//! `t3k-keycast` 对 `t3k-extension-sdk::FeatureModule` 的统一扩展接入与 `keycast.*` 强类型 RPC 路由。

use std::sync::{Arc, Mutex};

use serde_json::{Value, json};
use t3k_extension_sdk::{
    ActivationPolicy, CompatDimension, ConfigSectionSpec, FaultDomain, FeatureModule, HotkeySpec,
    ModuleDescriptor, RpcError, RpcRegistrationError, RpcRouter,
};
use t3k_logging::t3k_info;
use t3k_system::default_monotonic_clock_ms;

use crate::constants::{
    CONFIG_SECTION_POINTER, DEFAULT_PREVIEW_DURATION_MS, DEFAULT_PREVIEW_SAMPLE_COMBO, MODULE_ID,
    TOGGLE_HOTKEY_ACTION_ID,
};
use crate::privacy::KeycastForegroundContext;
use crate::state::{KeycastKeyEvent, KeycastStateMachine, PushKeyOutcome};
use crate::style::{
    HighContrastPolicy, KeycastRect, KeycastSettings, KeycastStyleTokens, normalize_position,
    resolve_style_tokens,
};

/// 按键回显宿主 DIP 回调钩子（由 P1 组合根注入，使 `t3k-keycast` 0 反向依赖配置持久化与 IPC）。
pub type KeycastSettingsChangedFn =
    Arc<dyn Fn(&KeycastSettings, bool, Option<&str>, Option<u64>) + Send + Sync>;
pub type KeycastPreviewPositionFn =
    Arc<dyn Fn(&KeycastSettings, &str, u64, bool) + Send + Sync>;
pub type KeycastTriggerDemoFn = Arc<dyn Fn(&KeycastSettings, &str) + Send + Sync>;
pub type KeycastDockingChangedFn = Arc<dyn Fn(Option<KeycastRect>) + Send + Sync>;

#[derive(Default, Clone)]
pub struct KeycastHostHooks {
    pub on_settings_changed: Option<KeycastSettingsChangedFn>,
    pub on_preview_position: Option<KeycastPreviewPositionFn>,
    pub on_trigger_demo: Option<KeycastTriggerDemoFn>,
    pub on_docking_region_changed: Option<KeycastDockingChangedFn>,
}

/// 线程安全按键回显功能模块实现（归属 `FaultDomain::CoreHost`）。
pub struct KeycastModule {
    state: Arc<Mutex<KeycastStateMachine>>,
    accent_color: Arc<Mutex<String>>,
    system_high_contrast: Arc<Mutex<bool>>,
    hooks: KeycastHostHooks,
}

impl Default for KeycastModule {
    fn default() -> Self {
        Self::new(KeycastSettings::default())
    }
}

impl KeycastModule {
    pub fn new(initial: KeycastSettings) -> Self {
        Self::with_shared_state(Arc::new(Mutex::new(KeycastStateMachine::new(initial))))
    }

    /// 使用外部共享 `KeycastStateMachine` 构造模块（供 P1 主宿主组合根与输入热路径消除双实例脑裂）。
    pub fn with_shared_state(state: Arc<Mutex<KeycastStateMachine>>) -> Self {
        Self {
            state,
            accent_color: Arc::new(Mutex::new("blue".to_string())),
            system_high_contrast: Arc::new(Mutex::new(false)),
            hooks: KeycastHostHooks::default(),
        }
    }

    /// 挂载 P1 宿主持久化/广播回调钩子（依赖倒置）。
    pub fn with_host_hooks(mut self, hooks: KeycastHostHooks) -> Self {
        self.hooks = hooks;
        self
    }

    /// 获取共享按键回显状态机句柄，使热路径与 `keycast.*` RPC 路由读写同一实例。
    pub fn shared_state(&self) -> &Arc<Mutex<KeycastStateMachine>> {
        &self.state
    }

    pub fn get_settings(&self) -> KeycastSettings {
        self.state
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .settings()
            .clone()
    }

    pub fn set_theme_context(&self, accent_color: impl Into<String>, high_contrast: bool) {
        *self.accent_color.lock().unwrap_or_else(|p| p.into_inner()) = accent_color.into();
        *self
            .system_high_contrast
            .lock()
            .unwrap_or_else(|p| p.into_inner()) = high_contrast;
    }

    pub fn current_style_tokens(&self) -> KeycastStyleTokens {
        let settings = self.get_settings();
        let accent = self
            .accent_color
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .clone();
        let hc = *self
            .system_high_contrast
            .lock()
            .unwrap_or_else(|p| p.into_inner());
        resolve_style_tokens(&settings, &accent, hc, false)
    }

    pub fn push_key_event(
        &self,
        event: &KeycastKeyEvent,
        now_ms: u64,
        fg_ctx: &KeycastForegroundContext,
    ) -> PushKeyOutcome {
        self.state
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .push_key(event, now_ms, fg_ctx)
    }

    pub fn tick_animation(&self, now_ms: u64, dt_sec: f32) -> bool {
        self.state
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .tick(now_ms, dt_sec)
    }

    pub fn settings_to_rpc_json(s: &KeycastSettings) -> Value {
        json!({
            "enabled": s.enabled,
            "showKeyboard": s.show_keyboard,
            "showMouse": s.show_mouse,
            "autoBypassFullscreen": s.auto_bypass_fullscreen,
            "filterMode": s.filter_mode,
            "includeFunctionKeys": s.include_function_keys,
            "position": s.position,
            "offsetX": s.offset_x,
            "offsetY": s.offset_y,
            "hasCustomPosition": s.has_custom_position,
            "customX": s.custom_x,
            "customY": s.custom_y,
            "mergeRecentKeys": s.merge_recent_keys,
            "mergeTimeoutMs": s.merge_timeout_ms,
            "onlyShortcuts": s.filter_mode == "smart_shortcuts",
            "displayDurationMs": s.display_duration_ms,
            "fontSize": s.font_size,
            "opacity": s.opacity,
            "textColor": s.text_color,
            "backgroundColor": s.background_color,
            "modifierKeycapColor": s.modifier_keycap_color,
            "modifierKeycapOpacity": s.modifier_keycap_opacity,
            "modifierTextColor": s.modifier_text_color,
            "firstKeyAnim": s.first_key_anim,
            "subsequentKeyAnim": s.subsequent_key_anim,
            "rowCascadeAnim": s.row_cascade_anim,
            "exitDriftAnim": s.exit_drift_anim,
            "autoMutePasswordFields": s.auto_mute_password_fields,
            "autoMutePrivacyApps": s.auto_mute_privacy_apps,
            "privacyExcludedApps": s.privacy_excluded_apps,
            "highContrastPolicy": s.high_contrast_policy,
        })
    }

    pub fn apply_patch_to_settings(s: &mut KeycastSettings, params: &Value) {
        if let Some(v) = params.get("enabled").and_then(Value::as_bool) {
            s.enabled = v;
        }
        if let Some(v) = params.get("showKeyboard").and_then(Value::as_bool) {
            s.show_keyboard = v;
        }
        if let Some(v) = params.get("showMouse").and_then(Value::as_bool) {
            s.show_mouse = v;
        }
        if let Some(v) = params.get("autoBypassFullscreen").and_then(Value::as_bool) {
            s.auto_bypass_fullscreen = v;
        }
        if let Some(v) = params.get("filterMode").and_then(Value::as_str) {
            s.filter_mode = v.to_string();
        }
        if let Some(v) = params.get("includeFunctionKeys").and_then(Value::as_bool) {
            s.include_function_keys = v;
        }
        if let Some(v) = params.get("position").and_then(Value::as_str) {
            s.position = normalize_position(v);
            if params.get("hasCustomPosition").is_none() {
                s.has_custom_position = false;
            }
        }
        if let Some(v) = params.get("offsetX").and_then(Value::as_i64) {
            s.offset_x = v as i32;
            if params.get("hasCustomPosition").is_none() {
                s.has_custom_position = false;
            }
        }
        if let Some(v) = params.get("offsetY").and_then(Value::as_i64) {
            s.offset_y = v as i32;
            if params.get("hasCustomPosition").is_none() {
                s.has_custom_position = false;
            }
        }
        if let Some(v) = params.get("hasCustomPosition").and_then(Value::as_bool) {
            s.has_custom_position = v;
        }
        if let Some(v) = params.get("customX").and_then(Value::as_i64) {
            s.custom_x = v as i32;
        }
        if let Some(v) = params.get("customY").and_then(Value::as_i64) {
            s.custom_y = v as i32;
        }
        if let Some(v) = params.get("mergeRecentKeys").and_then(Value::as_bool) {
            s.merge_recent_keys = v;
        }
        if let Some(v) = params.get("mergeTimeoutMs").and_then(Value::as_u64) {
            s.merge_timeout_ms = v;
        }
        if params.get("filterMode").is_none()
            && let Some(v) = params.get("onlyShortcuts").and_then(Value::as_bool)
        {
            s.filter_mode = if v {
                "smart_shortcuts".to_string()
            } else {
                "all_keys".to_string()
            };
        }
        if let Some(v) = params.get("displayDurationMs").and_then(Value::as_u64) {
            s.display_duration_ms = v;
        }
        if let Some(v) = params.get("fontSize").and_then(Value::as_i64) {
            s.font_size = v as i32;
        }
        if let Some(v) = params.get("opacity").and_then(Value::as_i64) {
            s.opacity = v as i32;
        }
        if let Some(v) = params.get("textColor").and_then(Value::as_str) {
            s.text_color = v.to_string();
        }
        if let Some(v) = params.get("backgroundColor").and_then(Value::as_str) {
            s.background_color = v.to_string();
        }
        if let Some(v) = params.get("modifierKeycapColor").and_then(Value::as_str) {
            s.modifier_keycap_color = v.to_string();
        }
        if let Some(v) = params.get("modifierKeycapOpacity").and_then(Value::as_i64) {
            s.modifier_keycap_opacity = v as i32;
        }
        if let Some(v) = params.get("modifierTextColor").and_then(Value::as_str) {
            s.modifier_text_color = v.to_string();
        }
        if let Some(v) = params.get("firstKeyAnim").and_then(Value::as_str) {
            s.first_key_anim = v.to_string();
        }
        if let Some(v) = params.get("subsequentKeyAnim").and_then(Value::as_str) {
            s.subsequent_key_anim = v.to_string();
        }
        if let Some(v) = params.get("rowCascadeAnim").and_then(Value::as_bool) {
            s.row_cascade_anim = v;
        }
        if let Some(v) = params.get("exitDriftAnim").and_then(Value::as_bool) {
            s.exit_drift_anim = v;
        }
        if let Some(v) = params.get("autoMutePasswordFields").and_then(Value::as_bool) {
            s.auto_mute_password_fields = v;
        }
        if let Some(v) = params.get("autoMutePrivacyApps").and_then(Value::as_bool) {
            s.auto_mute_privacy_apps = v;
        }
        if let Some(arr) = params.get("privacyExcludedApps").and_then(Value::as_array) {
            s.privacy_excluded_apps = arr
                .iter()
                .filter_map(Value::as_str)
                .map(ToString::to_string)
                .collect();
        }
        if let Some(hc_str) = params.get("highContrastPolicy").and_then(Value::as_str) {
            s.high_contrast_policy = match hc_str {
                "force_aaa_dark" => HighContrastPolicy::ForceAaaDark,
                "force_aaa_light" => HighContrastPolicy::ForceAaaLight,
                "off" => HighContrastPolicy::Off,
                _ => HighContrastPolicy::Auto,
            };
        }
    }
}

impl FeatureModule for KeycastModule {
    fn descriptor(&self) -> ModuleDescriptor {
        ModuleDescriptor {
            id: MODULE_ID.to_string(),
            i18n_namespace: MODULE_ID.to_string(),
            fault_domain: FaultDomain::CoreHost,
            activation_policy: ActivationPolicy::LazyOnHotkey,
            hotkeys: vec![HotkeySpec {
                action_id: TOGGLE_HOTKEY_ACTION_ID.to_string(),
                default_shortcut: String::new(),
                allow_in_fullscreen_default: false,
            }],
            config_sections: vec![ConfigSectionSpec {
                section_pointer: CONFIG_SECTION_POINTER.to_string(),
                schema_version: 1,
                defaults: Self::settings_to_rpc_json(&KeycastSettings::default()),
            }],
            compat_dimensions: vec![
                CompatDimension::OsAndDesktopShell,
                CompatDimension::DisplayTopologyAndVirtualDesktop,
                CompatDimension::HighRateInputAndFullscreenGuard,
                CompatDimension::I18n16LocalesAndRtl,
                CompatDimension::AccessibilityHighContrastAndTextScale,
            ],
        }
    }

    fn register_rpc(&self, router: &mut RpcRouter) -> Result<(), RpcRegistrationError> {
        let state = Arc::clone(&self.state);
        router.register_fn(MODULE_ID, "keycast.getSettings", move |_req| {
            let guard = state.lock().unwrap_or_else(|p| p.into_inner());
            Ok(Self::settings_to_rpc_json(guard.settings()))
        })?;

        let state = Arc::clone(&self.state);
        let on_settings_changed = self.hooks.on_settings_changed.clone();
        router.register_fn(MODULE_ID, "keycast.updateSettings", move |req| {
            let Some(obj) = req.payload.as_object() else {
                return Err(RpcError::new("INVALID_PARAMS", "keycast settings object required"));
            };
            if obj.is_empty() {
                return Err(RpcError::new("EMPTY_PARAMS", "no settings supplied"));
            }
            let want_preview = req
                .payload
                .get("preview")
                .and_then(Value::as_bool)
                .unwrap_or(false);
            let preview_sample = req
                .payload
                .get("previewSample")
                .and_then(Value::as_str)
                .unwrap_or(DEFAULT_PREVIEW_SAMPLE_COMBO)
                .to_string();
            let preview_dur = req
                .payload
                .get("previewDurationMs")
                .and_then(Value::as_u64)
                .unwrap_or(DEFAULT_PREVIEW_DURATION_MS);

            let updated = {
                let mut guard = state.lock().unwrap_or_else(|p| p.into_inner());
                let mut next = guard.settings().clone();
                Self::apply_patch_to_settings(&mut next, &req.payload);
                guard.update_settings(next);

                if want_preview {
                    guard.show_position_preview(
                        &preview_sample,
                        preview_dur,
                        false,
                        default_monotonic_clock_ms(),
                    );
                }
                guard.settings().clone()
            };

            if let Some(ref cb) = on_settings_changed {
                cb(
                    &updated,
                    want_preview,
                    want_preview.then_some(preview_sample.as_str()),
                    want_preview.then_some(preview_dur),
                );
            }

            Ok(json!({
                "success": true,
                "enabled": updated.enabled,
                "showKeyboard": updated.show_keyboard,
                "showMouse": updated.show_mouse,
                "position": updated.position,
                "offsetX": updated.offset_x,
                "offsetY": updated.offset_y,
                "hasCustomPosition": updated.has_custom_position,
            }))
        })?;

        let state = Arc::clone(&self.state);
        let on_preview = self.hooks.on_preview_position.clone();
        router.register_fn(MODULE_ID, "keycast.previewPosition", move |req| {
            let sample = req
                .payload
                .get("sample")
                .and_then(Value::as_str)
                .unwrap_or(DEFAULT_PREVIEW_SAMPLE_COMBO)
                .to_string();
            let duration = req
                .payload
                .get("durationMs")
                .and_then(Value::as_u64)
                .unwrap_or(DEFAULT_PREVIEW_DURATION_MS);
            let force = req
                .payload
                .get("force")
                .and_then(Value::as_bool)
                .unwrap_or(false);

            let (previewed, cur) = {
                let mut guard = state.lock().unwrap_or_else(|p| p.into_inner());
                if req.payload.is_object() {
                    let mut next = guard.settings().clone();
                    Self::apply_patch_to_settings(&mut next, &req.payload);
                    guard.update_settings(next);
                }
                let previewed =
                    guard.show_position_preview(&sample, duration, force, default_monotonic_clock_ms());
                (previewed, guard.settings().clone())
            };

            if let Some(ref cb) = on_preview {
                cb(&cur, &sample, duration, force);
            }

            Ok(json!({
                "success": true,
                "previewed": previewed,
                "position": cur.position,
                "offsetX": cur.offset_x,
                "offsetY": cur.offset_y,
                "hasCustomPosition": cur.has_custom_position,
                "showKeyboard": cur.show_keyboard,
                "showMouse": cur.show_mouse,
            }))
        })?;

        let state = Arc::clone(&self.state);
        let on_reset = self.hooks.on_settings_changed.clone();
        router.register_fn(MODULE_ID, "keycast.resetDefaults", move |_req| {
            let updated = {
                let mut guard = state.lock().unwrap_or_else(|p| p.into_inner());
                guard.reset_defaults();
                guard.settings().clone()
            };
            if let Some(ref cb) = on_reset {
                cb(&updated, false, None, None);
            }
            Ok(json!({ "success": true }))
        })?;

        let state = Arc::clone(&self.state);
        let on_trigger = self.hooks.on_trigger_demo.clone();
        router.register_fn(MODULE_ID, "keycast.trigger", move |req| {
            let combo = req
                .payload
                .get("combo")
                .and_then(Value::as_str)
                .unwrap_or("Win + E")
                .to_string();
            let event = KeycastKeyEvent::from_combo_str(&combo);
            let (settings, active_rows, outcome) = {
                let mut guard = state.lock().unwrap_or_else(|p| p.into_inner());
                let outcome = guard.push_key(
                    &event,
                    default_monotonic_clock_ms(),
                    &KeycastForegroundContext::default(),
                );
                (guard.settings().clone(), guard.rows().len(), outcome)
            };
            let both_muted = !settings.show_keyboard && !settings.show_mouse;
            if !both_muted
                && let Some(ref cb) = on_trigger
            {
                cb(&settings, &combo);
            }
            Ok(json!({
                "success": true,
                "combo": combo,
                "activeRows": active_rows,
                "muted": matches!(outcome, PushKeyOutcome::Muted(_)) || both_muted,
                "showKeyboard": settings.show_keyboard,
                "showMouse": settings.show_mouse,
                "bothMuted": both_muted,
            }))
        })?;

        let state = Arc::clone(&self.state);
        let on_dock = self.hooks.on_docking_region_changed.clone();
        router.register_fn(MODULE_ID, "keycast.setDockingRegion", move |req| {
            let active = req
                .payload
                .get("active")
                .and_then(Value::as_bool)
                .unwrap_or(false);
            let region = if active {
                let x = req.payload.get("x").and_then(Value::as_i64).unwrap_or(0) as i32;
                let y = req.payload.get("y").and_then(Value::as_i64).unwrap_or(0) as i32;
                let w = req.payload.get("width").and_then(Value::as_i64).unwrap_or(0) as i32;
                let h = req.payload.get("height").and_then(Value::as_i64).unwrap_or(0) as i32;
                Some(KeycastRect::new(x, y, x + w, y + h))
            } else {
                None
            };
            let (docked, effective_region) = {
                let mut guard = state.lock().unwrap_or_else(|p| p.into_inner());
                guard.set_docking_region(region);
                (guard.is_docked(), guard.docking_region())
            };
            if let Some(ref cb) = on_dock {
                cb(effective_region);
            }
            Ok(json!({ "success": true, "docked": docked }))
        })?;

        let state = Arc::clone(&self.state);
        let accent = Arc::clone(&self.accent_color);
        let hc = Arc::clone(&self.system_high_contrast);
        router.register_fn(MODULE_ID, "keycast.getState", move |_req| {
            let guard = state.lock().unwrap_or_else(|p| p.into_inner());
            let accent_str = accent.lock().unwrap_or_else(|p| p.into_inner()).clone();
            let hc_flag = *hc.lock().unwrap_or_else(|p| p.into_inner());
            let tokens = resolve_style_tokens(guard.settings(), &accent_str, hc_flag, false);
            Ok(json!({
                "activeRows": guard.rows(),
                "docked": guard.is_docked(),
                "styleTokens": tokens,
            }))
        })?;

        Ok(())
    }

    fn on_activate(&self) -> Result<(), String> {
        t3k_info!("[Keycast] 模块已按需激活 (FaultDomain::CoreHost)");
        Ok(())
    }

    fn on_deactivate(&self) -> Result<(), String> {
        self.state
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .clear();
        t3k_info!("[Keycast] 模块已安全停用并清空活跃回显队列");
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use t3k_extension_sdk::{ModuleRegistry, RpcRequest};

    use super::*;

    #[test]
    fn shared_state_reflects_rpc_and_runtime_mutations_without_split_brain() {
        let shared = Arc::new(Mutex::new(KeycastStateMachine::new(KeycastSettings::default())));
        let module = KeycastModule::with_shared_state(Arc::clone(&shared));
        assert!(Arc::ptr_eq(module.shared_state(), &shared));

        let mut reg = ModuleRegistry::new();
        reg.register(Box::new(module)).unwrap();

        // 1. RPC 修改设置后，共享状态机应立即可见
        let upd = reg.dispatch_rpc(&RpcRequest {
            method: "keycast.updateSettings".to_string(),
            trace_id: "kc-shared-1".to_string(),
            payload: json!({
                "enabled": true,
                "position": "top-left",
                "fontSize": 40,
            }),
        });
        assert!(upd.ok);
        {
            let guard = shared.lock().unwrap();
            assert!(guard.settings().enabled);
            assert_eq!(guard.settings().position, "top_left");
            assert_eq!(guard.settings().font_size, 40);
        }

        // 2. 热路径直接向共享状态机推送按键后，keycast.getState RPC 应立即可见
        {
            let mut guard = shared.lock().unwrap();
            let ev = KeycastKeyEvent::from_combo_str("Ctrl + K");
            let outcome = guard.push_key(&ev, 1000, &KeycastForegroundContext::default());
            assert!(matches!(outcome, PushKeyOutcome::StartedNewRow { total_rows: 1 }));
        }
        let state_resp = reg.dispatch_rpc(&RpcRequest {
            method: "keycast.getState".to_string(),
            trace_id: "kc-shared-2".to_string(),
            payload: json!({}),
        });
        assert!(state_resp.ok);
        let rows = state_resp.data.unwrap()["activeRows"]
            .as_array()
            .expect("activeRows array")
            .len();
        assert_eq!(rows, 1);

        // 3. keycast.trigger RPC 写入的连击行也对共享句柄立即可见
        let trig = reg.dispatch_rpc(&RpcRequest {
            method: "keycast.trigger".to_string(),
            trace_id: "kc-shared-3".to_string(),
            payload: json!({ "combo": "Alt + Tab" }),
        });
        assert!(trig.ok);
        let guard = shared.lock().unwrap();
        assert_eq!(guard.rows().len(), 2);
    }

    #[test]
    fn rpc_json_roundtrip_preserves_all_four_filter_modes_without_only_shortcuts_clobber() {
        for mode in [
            "smart_shortcuts",
            "shortcuts_only",
            "with_single_modifiers",
            "all_keys",
        ] {
            let src = KeycastSettings {
                filter_mode: mode.to_string(),
                show_keyboard: true,
                show_mouse: false,
                ..Default::default()
            };
            let rpc = KeycastModule::settings_to_rpc_json(&src);
            let mut dst = KeycastSettings::default();
            KeycastModule::apply_patch_to_settings(&mut dst, &rpc);
            assert_eq!(
                dst.filter_mode, mode,
                "filterMode {mode} must survive settings_to_rpc_json -> apply_patch_to_settings"
            );
            assert!(!dst.show_mouse);
        }

        // 无 filterMode 时老字段 onlyShortcuts 仍保持向后兼容
        let mut legacy = KeycastSettings::default();
        KeycastModule::apply_patch_to_settings(&mut legacy, &json!({ "onlyShortcuts": false }));
        assert_eq!(legacy.filter_mode, "all_keys");
        KeycastModule::apply_patch_to_settings(&mut legacy, &json!({ "onlyShortcuts": true }));
        assert_eq!(legacy.filter_mode, "smart_shortcuts");
    }
}

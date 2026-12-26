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

/// 线程安全按键回显功能模块实现（归属 `FaultDomain::CoreHost`）。
pub struct KeycastModule {
    state: Arc<Mutex<KeycastStateMachine>>,
    accent_color: Arc<Mutex<String>>,
    system_high_contrast: Arc<Mutex<bool>>,
}

impl Default for KeycastModule {
    fn default() -> Self {
        Self::new(KeycastSettings::default())
    }
}

impl KeycastModule {
    pub fn new(initial: KeycastSettings) -> Self {
        Self {
            state: Arc::new(Mutex::new(KeycastStateMachine::new(initial))),
            accent_color: Arc::new(Mutex::new("blue".to_string())),
            system_high_contrast: Arc::new(Mutex::new(false)),
        }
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

    fn settings_to_rpc_json(s: &KeycastSettings) -> Value {
        json!({
            "enabled": s.enabled,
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

    fn apply_patch_to_settings(s: &mut KeycastSettings, params: &Value) {
        if let Some(v) = params.get("enabled").and_then(Value::as_bool) {
            s.enabled = v;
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
        if let Some(v) = params.get("onlyShortcuts").and_then(Value::as_bool) {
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
        router.register_fn(MODULE_ID, "keycast.updateSettings", move |req| {
            let Some(obj) = req.payload.as_object() else {
                return Err(RpcError::new("INVALID_PARAMS", "keycast settings object required"));
            };
            if obj.is_empty() {
                return Err(RpcError::new("EMPTY_PARAMS", "no settings supplied"));
            }
            let mut guard = state.lock().unwrap_or_else(|p| p.into_inner());
            let mut next = guard.settings().clone();
            Self::apply_patch_to_settings(&mut next, &req.payload);
            guard.update_settings(next);

            if req
                .payload
                .get("preview")
                .and_then(Value::as_bool)
                .unwrap_or(false)
            {
                let sample = req
                    .payload
                    .get("previewSample")
                    .and_then(Value::as_str)
                    .unwrap_or(DEFAULT_PREVIEW_SAMPLE_COMBO);
                let dur = req
                    .payload
                    .get("previewDurationMs")
                    .and_then(Value::as_u64)
                    .unwrap_or(DEFAULT_PREVIEW_DURATION_MS);
                guard.show_position_preview(sample, dur, false, default_monotonic_clock_ms());
            }

            let updated = guard.settings();
            Ok(json!({
                "success": true,
                "position": updated.position,
                "offsetX": updated.offset_x,
                "offsetY": updated.offset_y,
                "hasCustomPosition": updated.has_custom_position,
            }))
        })?;

        let state = Arc::clone(&self.state);
        router.register_fn(MODULE_ID, "keycast.previewPosition", move |req| {
            let mut guard = state.lock().unwrap_or_else(|p| p.into_inner());
            if req.payload.is_object() {
                let mut next = guard.settings().clone();
                Self::apply_patch_to_settings(&mut next, &req.payload);
                guard.update_settings(next);
            }
            let sample = req
                .payload
                .get("sample")
                .and_then(Value::as_str)
                .unwrap_or(DEFAULT_PREVIEW_SAMPLE_COMBO);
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
            let previewed =
                guard.show_position_preview(sample, duration, force, default_monotonic_clock_ms());
            let cur = guard.settings();
            Ok(json!({
                "success": true,
                "previewed": previewed,
                "position": cur.position,
                "offsetX": cur.offset_x,
                "offsetY": cur.offset_y,
                "hasCustomPosition": cur.has_custom_position,
            }))
        })?;

        let state = Arc::clone(&self.state);
        router.register_fn(MODULE_ID, "keycast.resetDefaults", move |_req| {
            let mut guard = state.lock().unwrap_or_else(|p| p.into_inner());
            guard.reset_defaults();
            Ok(json!({ "success": true }))
        })?;

        let state = Arc::clone(&self.state);
        router.register_fn(MODULE_ID, "keycast.trigger", move |req| {
            let combo = req
                .payload
                .get("combo")
                .and_then(Value::as_str)
                .unwrap_or("Win + E");
            let event = KeycastKeyEvent::from_combo_str(combo);
            let mut guard = state.lock().unwrap_or_else(|p| p.into_inner());
            let outcome = guard.push_key(
                &event,
                default_monotonic_clock_ms(),
                &KeycastForegroundContext::default(),
            );
            Ok(json!({
                "success": true,
                "combo": combo,
                "activeRows": guard.rows().len(),
                "muted": matches!(outcome, PushKeyOutcome::Muted(_)),
            }))
        })?;

        let state = Arc::clone(&self.state);
        router.register_fn(MODULE_ID, "keycast.setDockingRegion", move |req| {
            let active = req
                .payload
                .get("active")
                .and_then(Value::as_bool)
                .unwrap_or(false);
            let mut guard = state.lock().unwrap_or_else(|p| p.into_inner());
            if active {
                let x = req.payload.get("x").and_then(Value::as_i64).unwrap_or(0) as i32;
                let y = req.payload.get("y").and_then(Value::as_i64).unwrap_or(0) as i32;
                let w = req.payload.get("width").and_then(Value::as_i64).unwrap_or(0) as i32;
                let h = req.payload.get("height").and_then(Value::as_i64).unwrap_or(0) as i32;
                guard.set_docking_region(Some(KeycastRect::new(x, y, x + w, y + h)));
            } else {
                guard.set_docking_region(None);
            }
            Ok(json!({ "success": true, "docked": guard.is_docked() }))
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

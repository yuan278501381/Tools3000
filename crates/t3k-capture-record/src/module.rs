//! `t3k-capture-record` `FeatureModule` 声明与 6 条核心 `recording.*` RPC 路由。
//!
//! 架构契约：
//! - 归属故障域：`FaultDomain::OnDemandMediaWorker`
//! - 激活策略：`ActivationPolicy::OnDemandWorker`（严格遵守 `t3k-extension-sdk` 冷启动 0 预载铁律）
//! - 6 条核心 RPC 路由：
//!   1. `recording.getSettings`
//!   2. `recording.updateSettings`
//!   3. `recording.startOverlay`
//!   4. `recording.getCapabilities`
//!   5. `recording.getEncoderCapabilities`
//!   6. `recording.resetEncoderCache`

use std::path::PathBuf;
use std::sync::{Arc, Mutex};

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use t3k_config::ConfigStore;
use t3k_extension_sdk::{
    ActivationPolicy, CompatDimension, ConfigSectionSpec, FaultDomain, FeatureModule,
    ModuleDescriptor, RpcRegistrationError, RpcRouter,
};
use t3k_logging::t3k_info;

use crate::constants::{
    ALLOWED_COUNTDOWN_SECONDS, CAPTURE_RECORD_CONFIG_POINTER,
    CAPTURE_RECORD_CONFIG_SCHEMA_VERSION, CAPTURE_RECORD_I18N_NAMESPACE, CAPTURE_RECORD_MODULE_ID,
    DEFAULT_CAPTURE_MICROPHONE, DEFAULT_CAPTURE_SYSTEM_AUDIO, DEFAULT_COUNTDOWN_SECONDS,
    DEFAULT_RECORD_BITRATE_MBPS, DEFAULT_RECORD_FPS, MAX_RECORD_BITRATE_MBPS, MAX_RECORD_FPS,
    MIN_RECORD_BITRATE_MBPS, MIN_RECORD_FPS, RPC_RECORDING_GET_CAPABILITIES,
    RPC_RECORDING_GET_ENCODER_CAPABILITIES, RPC_RECORDING_GET_SETTINGS,
    RPC_RECORDING_RESET_ENCODER_CACHE, RPC_RECORDING_START_OVERLAY, RPC_RECORDING_UPDATE_SETTINGS,
};
use crate::encoder_policy::{
    RecordEncoderMode, RecordEncoderProbeCache, RecordFormat, probe_full_recording_capabilities,
    probe_recording_encoder_capabilities,
};
use crate::wasapi_capture::enumerate_audio_devices;

/// 录制运行态枚举。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RecordState {
    #[default]
    Idle,
    Countdown,
    Recording,
    Paused,
    Stopping,
}

/// 录制选区范围模式。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RecordScopeMode {
    #[default]
    Region,
    Window,
    Fullscreen,
}

impl RecordScopeMode {
    pub fn parse_str(text: &str) -> Self {
        match text.trim().to_ascii_lowercase().as_str() {
            "window" => Self::Window,
            "fullscreen" => Self::Fullscreen,
            _ => Self::Region,
        }
    }

    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Region => "region",
            Self::Window => "window",
            Self::Fullscreen => "fullscreen",
        }
    }
}

/// 录屏与演播室统一设置模型（字段名与 GPUI `settings_media` 100% 兼容）。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RecordingSettings {
    pub format: String,
    pub fps: u32,
    pub bitrate: u32,
    pub include_cursor: bool,
    pub show_click_effects: bool,
    pub show_click_zoom: bool,
    pub include_keycast: bool,
    pub capture_system_audio: bool,
    pub capture_microphone: bool,
    pub system_audio_device_id: String,
    pub microphone_device_id: String,
    pub system_audio_volume: u32,
    pub microphone_volume: u32,
    pub countdown_seconds: u32,
    pub gif_show_progress_bar: bool,
    pub gif_loop_count: i32,
    pub experimental_gpu_encoding: bool,
    pub encoder_mode: String,
    pub voice_enhance: bool,
    pub hide_desktop_icons: bool,
    pub hide_taskbar: bool,
    pub typing_auto_zoom: bool,
    pub hide_indicator_in_capture: bool,
    pub copy_to_clipboard: bool,
    pub studio_mode: bool,
    pub studio_auto_zoom: bool,
    pub studio_zoom_mode: i32,
    pub studio_zoom_factor: f64,
    pub studio_zoom_pacing: f64,
    pub studio_zoom_sensitivity: f64,
    pub studio_focus_spotlight_dim: f64,
    pub studio_lock_camera_hold: bool,
    pub studio_smooth_cursor: bool,
    pub studio_cursor_scale: f64,
    pub studio_auto_frame: bool,
    pub studio_padding_ratio: f64,
    pub studio_inset_border: f64,
    pub studio_theme: String,
    pub studio_auto_captions: bool,
    pub studio_bg_blur: f64,
    pub studio_shadow: f64,
    pub studio_corner_radius: f64,
    pub studio_motion_blur: bool,
    pub studio_cursor_halo: bool,
    pub studio_click_style: i32,
    pub studio_custom_bg: String,
    pub save_directory: String,
}

impl Default for RecordingSettings {
    fn default() -> Self {
        Self {
            format: RecordFormat::Mp4H264.as_str().to_string(),
            fps: DEFAULT_RECORD_FPS,
            bitrate: DEFAULT_RECORD_BITRATE_MBPS,
            include_cursor: true,
            show_click_effects: false,
            show_click_zoom: true,
            include_keycast: true,
            capture_system_audio: DEFAULT_CAPTURE_SYSTEM_AUDIO,
            capture_microphone: DEFAULT_CAPTURE_MICROPHONE,
            system_audio_device_id: String::new(),
            microphone_device_id: String::new(),
            system_audio_volume: 100,
            microphone_volume: 100,
            countdown_seconds: DEFAULT_COUNTDOWN_SECONDS,
            gif_show_progress_bar: false,
            gif_loop_count: 0,
            experimental_gpu_encoding: false,
            encoder_mode: RecordEncoderMode::Auto.as_str().to_string(),
            voice_enhance: true,
            hide_desktop_icons: false,
            hide_taskbar: false,
            typing_auto_zoom: false,
            hide_indicator_in_capture: true,
            copy_to_clipboard: false,
            studio_mode: true,
            studio_auto_zoom: true,
            studio_zoom_mode: 1,
            studio_zoom_factor: 1.32,
            studio_zoom_pacing: 0.32,
            studio_zoom_sensitivity: 0.32,
            studio_focus_spotlight_dim: 0.18,
            studio_lock_camera_hold: true,
            studio_smooth_cursor: true,
            studio_cursor_scale: 1.35,
            studio_auto_frame: true,
            studio_padding_ratio: 0.092,
            studio_inset_border: 7.0,
            studio_theme: "mesh_champagne_gold".to_string(),
            studio_auto_captions: false,
            studio_bg_blur: 0.0,
            studio_shadow: 0.72,
            studio_corner_radius: 18.0,
            studio_motion_blur: false,
            studio_cursor_halo: false,
            studio_click_style: 0,
            studio_custom_bg: String::new(),
            save_directory: String::new(),
        }
    }
}

struct RecordingModuleState {
    settings: RecordingSettings,
    record_state: RecordState,
    last_overlay_scope: Option<RecordScopeMode>,
}

impl Default for RecordingModuleState {
    fn default() -> Self {
        Self {
            settings: RecordingSettings::default(),
            record_state: RecordState::Idle,
            last_overlay_scope: None,
        }
    }
}

/// GPU 硬编录屏与演播室功能模块（实现 `t3k_extension_sdk::FeatureModule`）。
pub struct CaptureRecordFeatureModule {
    state: Arc<Mutex<RecordingModuleState>>,
    encoder_cache: Arc<RecordEncoderProbeCache>,
    config_store: Option<Arc<ConfigStore>>,
}

impl Default for CaptureRecordFeatureModule {
    fn default() -> Self {
        Self::new_in_memory()
    }
}

impl CaptureRecordFeatureModule {
    /// 以空缓存路径构造（仅内存态，不写磁盘；适用于默认无副作用构建）。
    pub fn new_in_memory() -> Self {
        Self {
            state: Arc::new(Mutex::new(RecordingModuleState::default())),
            encoder_cache: Arc::new(RecordEncoderProbeCache::with_path(PathBuf::new())),
            config_store: None,
        }
    }

    /// 绑定指定持久化编码器缓存路径（供生产配置目录或隔离单测目录使用）。
    pub fn with_encoder_cache_path(cache_path: impl Into<PathBuf>) -> Self {
        Self {
            state: Arc::new(Mutex::new(RecordingModuleState::default())),
            encoder_cache: Arc::new(RecordEncoderProbeCache::with_path(cache_path)),
            config_store: None,
        }
    }

    /// 绑定统一 `t3k_config::ConfigStore`，使 `recording.updateSettings` 同步回写 `/recording` 配置域。
    pub fn with_config_store(mut self, store: Arc<ConfigStore>) -> Self {
        self.config_store = Some(store);
        self
    }

    pub fn encoder_cache(&self) -> &Arc<RecordEncoderProbeCache> {
        &self.encoder_cache
    }

    pub fn set_record_state(&self, next: RecordState) {
        self.state.lock().unwrap_or_else(|e| e.into_inner()).record_state = next;
    }

    pub fn record_state(&self) -> RecordState {
        self.state.lock().unwrap_or_else(|e| e.into_inner()).record_state
    }

    pub fn last_overlay_scope(&self) -> Option<RecordScopeMode> {
        self.state
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .last_overlay_scope
    }
}

fn apply_settings_patch(settings: &mut RecordingSettings, obj: &serde_json::Map<String, Value>) -> Result<(), &'static str> {
    if obj.is_empty() {
        return Err("no settings supplied");
    }

    // 1. 先执行全字段合法性校验，保证失败时原子无部分写入
    for (key, value) in obj {
        match key.as_str() {
            "format" => {
                let valid = value
                    .as_str()
                    .and_then(RecordFormat::parse_str)
                    .is_some();
                if !valid {
                    return Err("invalid recording format");
                }
            }
            "encoderMode" => {
                let valid = matches!(value.as_str(), Some("auto" | "hardware" | "software"));
                if !valid {
                    return Err("invalid encoderMode");
                }
            }
            "fps" => {
                let Some(v) = value.as_u64() else {
                    return Err("fps must be an integer");
                };
                if !(MIN_RECORD_FPS as u64..=MAX_RECORD_FPS as u64).contains(&v) {
                    return Err("fps must be between 1 and 120");
                }
            }
            "bitrate" => {
                let Some(v) = value.as_u64() else {
                    return Err("bitrate must be an integer");
                };
                if !(MIN_RECORD_BITRATE_MBPS as u64..=MAX_RECORD_BITRATE_MBPS as u64).contains(&v) {
                    return Err("bitrate must be between 1 and 100");
                }
            }
            "countdownSeconds" => {
                let Some(v) = value.as_u64() else {
                    return Err("countdownSeconds must be an integer");
                };
                if !ALLOWED_COUNTDOWN_SECONDS.contains(&(v as u32)) {
                    return Err("countdownSeconds must be one of 0, 3, 5, 10");
                }
            }
            _ => {}
        }
    }

    // 2. 应用有效更新
    for (key, value) in obj {
        match key.as_str() {
            "format" => {
                if let Some(s) = value.as_str() {
                    settings.format = s.to_string();
                }
            }
            "encoderMode" => {
                if let Some(s) = value.as_str() {
                    settings.encoder_mode = s.to_string();
                }
            }
            "fps" => {
                if let Some(v) = value.as_u64() {
                    settings.fps = v as u32;
                }
            }
            "bitrate" => {
                if let Some(v) = value.as_u64() {
                    settings.bitrate = v as u32;
                }
            }
            "countdownSeconds" => {
                if let Some(v) = value.as_u64() {
                    settings.countdown_seconds = v as u32;
                }
            }
            "includeCursor" => {
                if let Some(b) = value.as_bool() {
                    settings.include_cursor = b;
                }
            }
            "showClickEffects" => {
                if let Some(b) = value.as_bool() {
                    settings.show_click_effects = b;
                }
            }
            "showClickZoom" => {
                if let Some(b) = value.as_bool() {
                    settings.show_click_zoom = b;
                }
            }
            "includeKeycast" => {
                if let Some(b) = value.as_bool() {
                    settings.include_keycast = b;
                }
            }
            "captureSystemAudio" => {
                if let Some(b) = value.as_bool() {
                    settings.capture_system_audio = b;
                }
            }
            "captureMicrophone" => {
                if let Some(b) = value.as_bool() {
                    settings.capture_microphone = b;
                }
            }
            "systemAudioDeviceId" => {
                if let Some(s) = value.as_str() {
                    settings.system_audio_device_id = s.to_string();
                }
            }
            "microphoneDeviceId" => {
                if let Some(s) = value.as_str() {
                    settings.microphone_device_id = s.to_string();
                }
            }
            "experimentalGpuEncoding" => {
                if let Some(b) = value.as_bool() {
                    settings.experimental_gpu_encoding = b;
                }
            }
            "systemAudioVolume" => {
                if let Some(v) = value.as_u64() {
                    settings.system_audio_volume = (v as u32).clamp(0, 200);
                }
            }
            "microphoneVolume" => {
                if let Some(v) = value.as_u64() {
                    settings.microphone_volume = (v as u32).clamp(0, 200);
                }
            }
            "voiceEnhance" => {
                if let Some(b) = value.as_bool() {
                    settings.voice_enhance = b;
                }
            }
            "gifShowProgressBar" => {
                if let Some(b) = value.as_bool() {
                    settings.gif_show_progress_bar = b;
                }
            }
            "gifLoopCount" => {
                if let Some(v) = value.as_i64() {
                    settings.gif_loop_count = (v as i32).clamp(-1, 100);
                }
            }
            "copyToClipboard" => {
                if let Some(b) = value.as_bool() {
                    settings.copy_to_clipboard = b;
                }
            }
            "studioMode" => {
                if let Some(b) = value.as_bool() {
                    settings.studio_mode = b;
                }
            }
            "studioAutoZoom" => {
                if let Some(b) = value.as_bool() {
                    settings.studio_auto_zoom = b;
                }
            }
            "studioZoomMode" => {
                if let Some(v) = value.as_i64() {
                    settings.studio_zoom_mode = (v as i32).clamp(0, 2);
                }
            }
            "studioZoomFactor" => {
                if let Some(v) = value.as_f64() && v.is_finite() {
                    settings.studio_zoom_factor = v.clamp(1.0, 2.8);
                }
            }
            "studioAutoFrame" => {
                if let Some(b) = value.as_bool() {
                    settings.studio_auto_frame = b;
                }
            }
            "studioTheme" => {
                if let Some(s) = value.as_str() {
                    settings.studio_theme = s.to_string();
                }
            }
            "saveDirectory" => {
                if let Some(s) = value.as_str() {
                    settings.save_directory = s.to_string();
                }
            }
            _ => {}
        }
    }
    Ok(())
}

impl FeatureModule for CaptureRecordFeatureModule {
    fn descriptor(&self) -> ModuleDescriptor {
        ModuleDescriptor {
            id: CAPTURE_RECORD_MODULE_ID.to_string(),
            i18n_namespace: CAPTURE_RECORD_I18N_NAMESPACE.to_string(),
            fault_domain: FaultDomain::OnDemandMediaWorker,
            activation_policy: ActivationPolicy::OnDemandWorker,
            hotkeys: Vec::new(),
            config_sections: vec![ConfigSectionSpec {
                section_pointer: CAPTURE_RECORD_CONFIG_POINTER.to_string(),
                schema_version: CAPTURE_RECORD_CONFIG_SCHEMA_VERSION,
                defaults: serde_json::to_value(RecordingSettings::default())
                    .unwrap_or_else(|_| json!({})),
            }],
            compat_dimensions: vec![
                CompatDimension::OsAndDesktopShell,
                CompatDimension::DisplayTopologyAndVirtualDesktop,
                CompatDimension::CrossArchAndPowerLifecycle,
                CompatDimension::I18n16LocalesAndRtl,
            ],
        }
    }

    fn register_rpc(&self, router: &mut RpcRouter) -> Result<(), RpcRegistrationError> {
        // 1. recording.getSettings
        {
            let st = Arc::clone(&self.state);
            router.register_fn(CAPTURE_RECORD_MODULE_ID, RPC_RECORDING_GET_SETTINGS, move |_req| {
                let g = st.lock().unwrap_or_else(|e| e.into_inner());
                Ok(serde_json::to_value(&g.settings).unwrap_or_else(|_| json!({})))
            })?;
        }

        // 2. recording.updateSettings
        {
            let st = Arc::clone(&self.state);
            let cfg_store = self.config_store.clone();
            router.register_fn(
                CAPTURE_RECORD_MODULE_ID,
                RPC_RECORDING_UPDATE_SETTINGS,
                move |req| {
                    let Some(obj) = req.payload.as_object() else {
                        return Ok(json!({ "success": false, "error": "no settings supplied" }));
                    };
                    let mut g = st.lock().unwrap_or_else(|e| e.into_inner());
                    match apply_settings_patch(&mut g.settings, obj) {
                        Ok(()) => {
                            if let Some(store) = &cfg_store
                                && let Ok(snapshot) = serde_json::to_value(&g.settings)
                            {
                                let _ = store.set_value(CAPTURE_RECORD_CONFIG_POINTER, snapshot);
                            }
                            Ok(json!({ "success": true, "error": "" }))
                        }
                        Err(msg) => Ok(json!({ "success": false, "error": msg })),
                    }
                },
            )?;
        }

        // 3. recording.startOverlay
        {
            let st = Arc::clone(&self.state);
            router.register_fn(
                CAPTURE_RECORD_MODULE_ID,
                RPC_RECORDING_START_OVERLAY,
                move |req| {
                    let mut g = st.lock().unwrap_or_else(|e| e.into_inner());
                    if g.record_state != RecordState::Idle {
                        return Ok(json!({
                            "success": false,
                            "error": "recording_already_active"
                        }));
                    }
                    let mode_str = req
                        .payload
                        .get("mode")
                        .and_then(Value::as_str)
                        .unwrap_or("region");
                    let scope = RecordScopeMode::parse_str(mode_str);
                    g.last_overlay_scope = Some(scope);
                    Ok(json!({
                        "success": true,
                        "mode": scope.as_str()
                    }))
                },
            )?;
        }

        // 4. recording.getCapabilities
        {
            let cache = Arc::clone(&self.encoder_cache);
            router.register_fn(
                CAPTURE_RECORD_MODULE_ID,
                RPC_RECORDING_GET_CAPABILITIES,
                move |_req| {
                    let report = probe_full_recording_capabilities(Some(cache.as_ref()));
                    Ok(serde_json::to_value(report).unwrap_or_else(|_| json!({})))
                },
            )?;
        }

        // 5. recording.getEncoderCapabilities
        {
            let cache = Arc::clone(&self.encoder_cache);
            router.register_fn(
                CAPTURE_RECORD_MODULE_ID,
                RPC_RECORDING_GET_ENCODER_CAPABILITIES,
                move |_req| {
                    let report = probe_recording_encoder_capabilities(Some(cache.as_ref()));
                    Ok(serde_json::to_value(report).unwrap_or_else(|_| json!({})))
                },
            )?;
        }

        // 6. recording.resetEncoderCache
        {
            let cache = Arc::clone(&self.encoder_cache);
            router.register_fn(
                CAPTURE_RECORD_MODULE_ID,
                RPC_RECORDING_RESET_ENCODER_CACHE,
                move |_req| {
                    let cleared = cache.clear_all();
                    Ok(json!({ "success": cleared }))
                },
            )?;
        }

        // 7. recording.getAudioDevices
        {
            router.register_fn(
                CAPTURE_RECORD_MODULE_ID,
                "recording.getAudioDevices",
                move |_req| {
                    let devices = enumerate_audio_devices();
                    Ok(json!({ "devices": devices }))
                },
            )?;
        }

        // 8. captureRecord.startSession / pauseSession / resumeSession / stopSession / getStatus
        {
            let st = Arc::clone(&self.state);
            router.register_fn(
                CAPTURE_RECORD_MODULE_ID,
                "captureRecord.startSession",
                move |req| {
                    let mut g = st.lock().unwrap_or_else(|e| e.into_inner());
                    if matches!(g.record_state, RecordState::Recording | RecordState::Paused) {
                        return Ok(json!({
                            "success": false,
                            "error": "recording_already_active"
                        }));
                    }
                    if let Some(mode_str) = req.payload.get("mode").and_then(Value::as_str) {
                        g.last_overlay_scope = Some(RecordScopeMode::parse_str(mode_str));
                    }
                    g.record_state = RecordState::Recording;
                    Ok(json!({
                        "success": true,
                        "state": g.record_state,
                        "settings": &g.settings,
                    }))
                },
            )?;
        }
        {
            let st = Arc::clone(&self.state);
            router.register_fn(
                CAPTURE_RECORD_MODULE_ID,
                "captureRecord.pauseSession",
                move |_req| {
                    let mut g = st.lock().unwrap_or_else(|e| e.into_inner());
                    if g.record_state == RecordState::Recording {
                        g.record_state = RecordState::Paused;
                    }
                    Ok(json!({ "success": true, "state": g.record_state }))
                },
            )?;
        }
        {
            let st = Arc::clone(&self.state);
            router.register_fn(
                CAPTURE_RECORD_MODULE_ID,
                "captureRecord.resumeSession",
                move |_req| {
                    let mut g = st.lock().unwrap_or_else(|e| e.into_inner());
                    if g.record_state == RecordState::Paused {
                        g.record_state = RecordState::Recording;
                    }
                    Ok(json!({ "success": true, "state": g.record_state }))
                },
            )?;
        }
        {
            let st = Arc::clone(&self.state);
            router.register_fn(
                CAPTURE_RECORD_MODULE_ID,
                "captureRecord.stopSession",
                move |_req| {
                    let mut g = st.lock().unwrap_or_else(|e| e.into_inner());
                    g.record_state = RecordState::Idle;
                    Ok(json!({ "success": true, "state": g.record_state }))
                },
            )?;
        }
        {
            let st = Arc::clone(&self.state);
            router.register_fn(
                CAPTURE_RECORD_MODULE_ID,
                "captureRecord.getStatus",
                move |_req| {
                    let g = st.lock().unwrap_or_else(|e| e.into_inner());
                    Ok(json!({
                        "state": g.record_state,
                        "scope": g.last_overlay_scope.map(RecordScopeMode::as_str),
                    }))
                },
            )?;
        }

        Ok(())
    }

    fn on_activate(&self) -> Result<(), String> {
        t3k_info!("激活按需录屏与演播室模块 (t3k-capture-record, FaultDomain::OnDemandMediaWorker)");
        Ok(())
    }

    fn on_deactivate(&self) -> Result<(), String> {
        self.set_record_state(RecordState::Idle);
        t3k_info!("停用录屏与演播室模块 (t3k-capture-record)");
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use t3k_extension_sdk::{ModuleRegistry, RpcRequest};

    use super::*;

    #[test]
    fn module_registers_audio_devices_and_capture_record_session_rpcs() {
        let mut reg = ModuleRegistry::new();
        reg.register(Box::new(CaptureRecordFeatureModule::new_in_memory()))
            .unwrap();

        let mut call = |method: &str, payload| {
            reg.dispatch_rpc(&RpcRequest {
                method: method.to_string(),
                trace_id: "trace-mod".to_string(),
                payload,
            })
        };

        let devs = call("recording.getAudioDevices", json!({}));
        assert!(devs.ok);
        assert!(devs.data.unwrap()["devices"].is_array());

        let start = call("captureRecord.startSession", json!({ "mode": "fullscreen" }));
        assert!(start.ok);
        assert_eq!(start.data.unwrap()["state"], json!("recording"));

        let pause = call("captureRecord.pauseSession", json!({}));
        assert_eq!(pause.data.unwrap()["state"], json!("paused"));

        let resume = call("captureRecord.resumeSession", json!({}));
        assert_eq!(resume.data.unwrap()["state"], json!("recording"));

        let status = call("captureRecord.getStatus", json!({}));
        assert_eq!(status.data.unwrap()["scope"], json!("fullscreen"));

        let stop = call("captureRecord.stopSession", json!({}));
        assert_eq!(stop.data.unwrap()["state"], json!("idle"));
    }
}

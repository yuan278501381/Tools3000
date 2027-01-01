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

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::{Arc, Mutex, OnceLock, RwLock, Weak};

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
    pub studio_watermark_enabled: bool,
    pub studio_watermark_mode: i32,
    pub studio_watermark_anchor: i32,
    pub studio_watermark_text: String,
    pub studio_watermark_image_path: String,
    pub studio_watermark_scale: f64,
    pub studio_watermark_opacity: f64,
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
            hide_indicator_in_capture: false,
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
            studio_watermark_enabled: false,
            studio_watermark_mode: 0,
            studio_watermark_anchor: 3,
            studio_watermark_text: "{user} · {date} {time}".to_string(),
            studio_watermark_image_path: String::new(),
            studio_watermark_scale: 1.0,
            studio_watermark_opacity: 0.88,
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

pub type RecordingBeforePatchHook =
    Arc<dyn Fn(&Value) -> Result<(), (String, String)> + Send + Sync>;
pub type RecordingAfterPatchHook = Arc<dyn Fn(&Value) + Send + Sync>;

/// 宿主侧注入的 `recording.updateSettings` 合规校验与域同步钩子（DIP：`t3k-capture-record` 不反向依赖 `compliance_guard` / `domain_sync`）。
#[derive(Clone)]
pub struct RecordingUpdateHooks {
    pub before_patch: RecordingBeforePatchHook,
    pub after_patch: RecordingAfterPatchHook,
}

type ConfigScopedUpdateHooksRegistry =
    RwLock<HashMap<usize, (Weak<ConfigStore>, RecordingUpdateHooks)>>;

fn update_hooks_registry() -> &'static ConfigScopedUpdateHooksRegistry {
    static REG: OnceLock<ConfigScopedUpdateHooksRegistry> = OnceLock::new();
    REG.get_or_init(|| RwLock::new(HashMap::new()))
}

/// 按 `Arc<ConfigStore>` 绑定 `recording.updateSettings` 的 GPO 策略门控与 `domain_sync` 回调。
pub fn register_recording_update_hooks_for_config(
    store: &Arc<ConfigStore>,
    hooks: RecordingUpdateHooks,
) {
    let key = Arc::as_ptr(store) as usize;
    let mut map = update_hooks_registry()
        .write()
        .unwrap_or_else(|e| e.into_inner());
    map.retain(|_, (weak, _)| weak.strong_count() > 0);
    map.insert(key, (Arc::downgrade(store), hooks));
}

fn lookup_recording_update_hooks_for_config(
    store: &Arc<ConfigStore>,
) -> Option<RecordingUpdateHooks> {
    let key = Arc::as_ptr(store) as usize;
    let map = update_hooks_registry()
        .read()
        .unwrap_or_else(|e| e.into_inner());
    let (weak, hooks) = map.get(&key)?;
    let upgraded = weak.upgrade()?;
    if Arc::ptr_eq(&upgraded, store) {
        Some(hooks.clone())
    } else {
        None
    }
}

/// 宿主侧注入的 `recording.startOverlay` 派发钩子（DIP：`t3k-capture-record` 不反向依赖 IPC/宿主注册表）。
pub type RecordingOverlayStartHook =
    Arc<dyn Fn(RecordScopeMode, &Value) -> Result<Value, String> + Send + Sync>;

type ConfigScopedStartOverlayRegistry =
    RwLock<HashMap<usize, (Weak<ConfigStore>, RecordingOverlayStartHook)>>;

fn start_overlay_hook_registry() -> &'static ConfigScopedStartOverlayRegistry {
    static REG: OnceLock<ConfigScopedStartOverlayRegistry> = OnceLock::new();
    REG.get_or_init(|| RwLock::new(HashMap::new()))
}

/// 按 `Arc<ConfigStore>` 身份绑定宿主侧 `recording.startOverlay` 派发钩子。
///
/// 使用 `Weak<ConfigStore>` + `Arc::ptr_eq` 双重校验，支持多 `HostCompositionRoot` 并行测试完全隔离、
/// 零跨实例串扰且自动回收失效条目。
pub fn register_start_overlay_hook_for_config(
    store: &Arc<ConfigStore>,
    hook: RecordingOverlayStartHook,
) {
    let key = Arc::as_ptr(store) as usize;
    let mut map = start_overlay_hook_registry()
        .write()
        .unwrap_or_else(|e| e.into_inner());
    map.retain(|_, (weak, _)| weak.strong_count() > 0);
    map.insert(key, (Arc::downgrade(store), hook));
}

fn lookup_start_overlay_hook_for_config(
    store: &Arc<ConfigStore>,
) -> Option<RecordingOverlayStartHook> {
    let key = Arc::as_ptr(store) as usize;
    let map = start_overlay_hook_registry()
        .read()
        .unwrap_or_else(|e| e.into_inner());
    let (weak, hook) = map.get(&key)?;
    let upgraded = weak.upgrade()?;
    if Arc::ptr_eq(&upgraded, store) {
        Some(Arc::clone(hook))
    } else {
        None
    }
}

/// GPU 硬编录屏与演播室功能模块（实现 `t3k_extension_sdk::FeatureModule`）。
pub struct CaptureRecordFeatureModule {
    state: Arc<Mutex<RecordingModuleState>>,
    encoder_cache: Arc<RecordEncoderProbeCache>,
    config_store: Option<Arc<ConfigStore>>,
    start_overlay_hook: Option<RecordingOverlayStartHook>,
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
            start_overlay_hook: None,
        }
    }

    /// 绑定指定持久化编码器缓存路径（供生产配置目录或隔离单测目录使用）。
    pub fn with_encoder_cache_path(cache_path: impl Into<PathBuf>) -> Self {
        Self {
            state: Arc::new(Mutex::new(RecordingModuleState::default())),
            encoder_cache: Arc::new(RecordEncoderProbeCache::with_path(cache_path)),
            config_store: None,
            start_overlay_hook: None,
        }
    }

    /// 绑定统一 `t3k_config::ConfigStore`：
    /// 1. 构造期立即从 `/recording` 回灌到 `RecordingSettings`（缺键保留默认值，绝不写回覆盖磁盘用户字段）；
    /// 2. 后续 `recording.updateSettings` 仅以 RFC 7396 `merge_patch` 局部写回变更键。
    pub fn with_config_store(mut self, store: Arc<ConfigStore>) -> Self {
        if let Some(existing) = store.get_value(CAPTURE_RECORD_CONFIG_POINTER) {
            let mut g = self.state.lock().unwrap_or_else(|e| e.into_inner());
            hydrate_settings_from_value(&mut g.settings, &existing);
        }
        self.config_store = Some(store);
        self
    }

    /// 显式注入实例级 `recording.startOverlay` 派发钩子（优先于 `ConfigStore` 绑定表）。
    pub fn with_start_overlay_hook(mut self, hook: RecordingOverlayStartHook) -> Self {
        self.start_overlay_hook = Some(hook);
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

/// 从 `ConfigStore` `/recording` JSON 对象容错回灌 `RecordingSettings`（缺键保留默认值，绝不报错覆盖）。
fn hydrate_settings_from_value(settings: &mut RecordingSettings, value: &Value) {
    let Some(obj) = value.as_object() else {
        return;
    };
    if let Some(s) = obj.get("format").and_then(Value::as_str)
        && let Some(parsed) = RecordFormat::parse_str(s)
    {
        settings.format = parsed.as_str().to_string();
    }
    if let Some(s) = obj.get("encoderMode").and_then(Value::as_str)
        && matches!(s, "auto" | "hardware" | "software")
    {
        settings.encoder_mode = s.to_string();
    }
    if let Some(v) = obj.get("fps").and_then(Value::as_u64)
        && (MIN_RECORD_FPS as u64..=MAX_RECORD_FPS as u64).contains(&v)
    {
        settings.fps = v as u32;
    }
    if let Some(v) = obj
        .get("bitrate")
        .or_else(|| obj.get("bitrateMbps"))
        .and_then(Value::as_u64)
        && (MIN_RECORD_BITRATE_MBPS as u64..=MAX_RECORD_BITRATE_MBPS as u64).contains(&v)
    {
        settings.bitrate = v as u32;
    }
    if let Some(v) = obj
        .get("countdownSeconds")
        .or_else(|| obj.get("countdownSec"))
        .and_then(Value::as_u64)
        && ALLOWED_COUNTDOWN_SECONDS.contains(&(v as u32))
    {
        settings.countdown_seconds = v as u32;
    }
    if let Some(b) = obj.get("includeCursor").and_then(Value::as_bool) {
        settings.include_cursor = b;
    }
    if let Some(b) = obj.get("showClickEffects").and_then(Value::as_bool) {
        settings.show_click_effects = b;
    }
    if let Some(b) = obj.get("showClickZoom").and_then(Value::as_bool) {
        settings.show_click_zoom = b;
    }
    if let Some(b) = obj.get("includeKeycast").and_then(Value::as_bool) {
        settings.include_keycast = b;
    }
    if let Some(b) = obj
        .get("captureSystemAudio")
        .or_else(|| obj.get("recordSysAudio"))
        .or_else(|| obj.get("systemAudio"))
        .and_then(Value::as_bool)
    {
        settings.capture_system_audio = b;
    }
    if let Some(b) = obj
        .get("captureMicrophone")
        .or_else(|| obj.get("recordMic"))
        .or_else(|| obj.get("microphone"))
        .and_then(Value::as_bool)
    {
        settings.capture_microphone = b;
    }
    if let Some(s) = obj.get("systemAudioDeviceId").and_then(Value::as_str) {
        settings.system_audio_device_id = s.to_string();
    }
    if let Some(s) = obj
        .get("microphoneDeviceId")
        .or_else(|| obj.get("micDeviceId"))
        .and_then(Value::as_str)
    {
        settings.microphone_device_id = s.to_string();
    }
    if let Some(v) = obj.get("systemAudioVolume").and_then(Value::as_u64) {
        settings.system_audio_volume = (v as u32).clamp(0, 200);
    }
    if let Some(v) = obj.get("microphoneVolume").and_then(Value::as_u64) {
        settings.microphone_volume = (v as u32).clamp(0, 200);
    }
    if let Some(b) = obj.get("gifShowProgressBar").and_then(Value::as_bool) {
        settings.gif_show_progress_bar = b;
    }
    if let Some(v) = obj.get("gifLoopCount").and_then(Value::as_i64) {
        settings.gif_loop_count = (v as i32).clamp(-1, 100);
    }
    if let Some(b) = obj.get("experimentalGpuEncoding").and_then(Value::as_bool) {
        settings.experimental_gpu_encoding = b;
    }
    if let Some(b) = obj.get("voiceEnhance").and_then(Value::as_bool) {
        settings.voice_enhance = b;
    }
    if let Some(b) = obj.get("hideDesktopIcons").and_then(Value::as_bool) {
        settings.hide_desktop_icons = b;
    }
    if let Some(b) = obj.get("hideTaskbar").and_then(Value::as_bool) {
        settings.hide_taskbar = b;
    }
    if let Some(b) = obj.get("typingAutoZoom").and_then(Value::as_bool) {
        settings.typing_auto_zoom = b;
    }
    if let Some(b) = obj.get("hideIndicatorInCapture").and_then(Value::as_bool) {
        settings.hide_indicator_in_capture = b;
    }
    if let Some(b) = obj.get("copyToClipboard").and_then(Value::as_bool) {
        settings.copy_to_clipboard = b;
    }
    if let Some(b) = obj.get("studioMode").and_then(Value::as_bool) {
        settings.studio_mode = b;
    }
    if let Some(b) = obj.get("studioAutoZoom").and_then(Value::as_bool) {
        settings.studio_auto_zoom = b;
    }
    if let Some(v) = obj.get("studioZoomMode").and_then(Value::as_i64) {
        settings.studio_zoom_mode = (v as i32).clamp(0, 2);
    }
    if let Some(v) = obj.get("studioZoomFactor").and_then(Value::as_f64)
        && v.is_finite()
    {
        settings.studio_zoom_factor = v.clamp(1.0, 2.8);
    }
    if let Some(v) = obj.get("studioZoomPacing").and_then(Value::as_f64)
        && v.is_finite()
    {
        settings.studio_zoom_pacing = v.clamp(0.0, 1.0);
    }
    if let Some(v) = obj.get("studioZoomSensitivity").and_then(Value::as_f64)
        && v.is_finite()
    {
        settings.studio_zoom_sensitivity = v.clamp(0.0, 1.0);
    }
    if let Some(v) = obj.get("studioFocusSpotlightDim").and_then(Value::as_f64)
        && v.is_finite()
    {
        settings.studio_focus_spotlight_dim = v.clamp(0.0, 1.0);
    }
    if let Some(b) = obj.get("studioLockCameraHold").and_then(Value::as_bool) {
        settings.studio_lock_camera_hold = b;
    }
    if let Some(b) = obj.get("studioSmoothCursor").and_then(Value::as_bool) {
        settings.studio_smooth_cursor = b;
    }
    if let Some(v) = obj.get("studioCursorScale").and_then(Value::as_f64)
        && v.is_finite()
    {
        settings.studio_cursor_scale = v.clamp(0.5, 4.0);
    }
    if let Some(b) = obj.get("studioAutoFrame").and_then(Value::as_bool) {
        settings.studio_auto_frame = b;
    }
    if let Some(v) = obj.get("studioPaddingRatio").and_then(Value::as_f64)
        && v.is_finite()
    {
        settings.studio_padding_ratio = v.clamp(0.0, 0.35);
    }
    if let Some(v) = obj.get("studioInsetBorder").and_then(Value::as_f64)
        && v.is_finite()
    {
        settings.studio_inset_border = v.clamp(0.0, 48.0);
    }
    if let Some(s) = obj.get("studioTheme").and_then(Value::as_str) {
        settings.studio_theme = s.to_string();
    }
    if let Some(b) = obj.get("studioAutoCaptions").and_then(Value::as_bool) {
        settings.studio_auto_captions = b;
    }
    if let Some(v) = obj.get("studioBgBlur").and_then(Value::as_f64)
        && v.is_finite()
    {
        settings.studio_bg_blur = v.clamp(0.0, 64.0);
    }
    if let Some(v) = obj.get("studioShadow").and_then(Value::as_f64)
        && v.is_finite()
    {
        settings.studio_shadow = v.clamp(0.0, 1.0);
    }
    if let Some(v) = obj.get("studioCornerRadius").and_then(Value::as_f64)
        && v.is_finite()
    {
        settings.studio_corner_radius = v.clamp(0.0, 64.0);
    }
    if let Some(b) = obj.get("studioMotionBlur").and_then(Value::as_bool) {
        settings.studio_motion_blur = b;
    }
    if let Some(b) = obj.get("studioCursorHalo").and_then(Value::as_bool) {
        settings.studio_cursor_halo = b;
    }
    if let Some(v) = obj.get("studioClickStyle").and_then(Value::as_i64) {
        settings.studio_click_style = (v as i32).clamp(0, 3);
    }
    if let Some(s) = obj.get("studioCustomBg").and_then(Value::as_str) {
        settings.studio_custom_bg = s.to_string();
    }
    if let Some(s) = obj.get("saveDirectory").and_then(Value::as_str) {
        settings.save_directory = s.to_string();
    }
    if let Some(b) = obj.get("studioWatermarkEnabled").and_then(Value::as_bool) {
        settings.studio_watermark_enabled = b;
    }
    if let Some(v) = obj.get("studioWatermarkMode").and_then(Value::as_i64) {
        settings.studio_watermark_mode = (v as i32).clamp(0, 2);
    }
    if let Some(v) = obj.get("studioWatermarkAnchor").and_then(Value::as_i64) {
        settings.studio_watermark_anchor = (v as i32).clamp(0, 4);
    }
    if let Some(s) = obj.get("studioWatermarkText").and_then(Value::as_str) {
        settings.studio_watermark_text = s.to_string();
    }
    if let Some(s) = obj.get("studioWatermarkImagePath").and_then(Value::as_str) {
        settings.studio_watermark_image_path = s.to_string();
    }
    if let Some(v) = obj.get("studioWatermarkScale").and_then(Value::as_f64)
        && v.is_finite()
    {
        settings.studio_watermark_scale = v.clamp(0.35, 2.80);
    }
    if let Some(v) = obj.get("studioWatermarkOpacity").and_then(Value::as_f64)
        && v.is_finite()
    {
        settings.studio_watermark_opacity = v.clamp(0.04, 1.0);
    }
}

fn apply_settings_patch(
    settings: &mut RecordingSettings,
    obj: &serde_json::Map<String, Value>,
) -> Result<serde_json::Map<String, Value>, &'static str> {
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

    // 2. 应用有效更新并收集局部写回映射（严禁用默认值覆写未触及键）
    let mut normalized_patch = serde_json::Map::new();
    for (key, value) in obj {
        match key.as_str() {
            "format" => {
                if let Some(s) = value.as_str()
                    && let Some(parsed) = RecordFormat::parse_str(s)
                {
                    settings.format = parsed.as_str().to_string();
                    normalized_patch.insert("format".to_string(), json!(settings.format));
                }
            }
            "encoderMode" => {
                if let Some(s) = value.as_str() {
                    settings.encoder_mode = s.to_string();
                    normalized_patch.insert("encoderMode".to_string(), json!(settings.encoder_mode));
                }
            }
            "fps" => {
                if let Some(v) = value.as_u64() {
                    settings.fps = v as u32;
                    normalized_patch.insert("fps".to_string(), json!(settings.fps));
                }
            }
            "bitrate" => {
                if let Some(v) = value.as_u64() {
                    settings.bitrate = v as u32;
                    normalized_patch.insert("bitrate".to_string(), json!(settings.bitrate));
                }
            }
            "countdownSeconds" => {
                if let Some(v) = value.as_u64() {
                    settings.countdown_seconds = v as u32;
                    normalized_patch.insert(
                        "countdownSeconds".to_string(),
                        json!(settings.countdown_seconds),
                    );
                }
            }
            "includeCursor" => {
                if let Some(b) = value.as_bool() {
                    settings.include_cursor = b;
                    normalized_patch.insert("includeCursor".to_string(), json!(b));
                }
            }
            "showClickEffects" => {
                if let Some(b) = value.as_bool() {
                    settings.show_click_effects = b;
                    normalized_patch.insert("showClickEffects".to_string(), json!(b));
                }
            }
            "showClickZoom" => {
                if let Some(b) = value.as_bool() {
                    settings.show_click_zoom = b;
                    normalized_patch.insert("showClickZoom".to_string(), json!(b));
                }
            }
            "includeKeycast" => {
                if let Some(b) = value.as_bool() {
                    settings.include_keycast = b;
                    normalized_patch.insert("includeKeycast".to_string(), json!(b));
                }
            }
            "captureSystemAudio" => {
                if let Some(b) = value.as_bool() {
                    settings.capture_system_audio = b;
                    normalized_patch.insert("captureSystemAudio".to_string(), json!(b));
                }
            }
            "captureMicrophone" => {
                if let Some(b) = value.as_bool() {
                    settings.capture_microphone = b;
                    normalized_patch.insert("captureMicrophone".to_string(), json!(b));
                }
            }
            "systemAudioDeviceId" => {
                if let Some(s) = value.as_str() {
                    settings.system_audio_device_id = s.to_string();
                    normalized_patch.insert("systemAudioDeviceId".to_string(), json!(s));
                }
            }
            "microphoneDeviceId" => {
                if let Some(s) = value.as_str() {
                    settings.microphone_device_id = s.to_string();
                    normalized_patch.insert("microphoneDeviceId".to_string(), json!(s));
                }
            }
            "experimentalGpuEncoding" => {
                if let Some(b) = value.as_bool() {
                    settings.experimental_gpu_encoding = b;
                    normalized_patch.insert("experimentalGpuEncoding".to_string(), json!(b));
                }
            }
            "systemAudioVolume" => {
                if let Some(v) = value.as_u64() {
                    settings.system_audio_volume = (v as u32).clamp(0, 200);
                    normalized_patch.insert(
                        "systemAudioVolume".to_string(),
                        json!(settings.system_audio_volume),
                    );
                }
            }
            "microphoneVolume" => {
                if let Some(v) = value.as_u64() {
                    settings.microphone_volume = (v as u32).clamp(0, 200);
                    normalized_patch.insert(
                        "microphoneVolume".to_string(),
                        json!(settings.microphone_volume),
                    );
                }
            }
            "voiceEnhance" => {
                if let Some(b) = value.as_bool() {
                    settings.voice_enhance = b;
                    normalized_patch.insert("voiceEnhance".to_string(), json!(b));
                }
            }
            "hideDesktopIcons" => {
                if let Some(b) = value.as_bool() {
                    settings.hide_desktop_icons = b;
                    normalized_patch.insert("hideDesktopIcons".to_string(), json!(b));
                }
            }
            "hideTaskbar" => {
                if let Some(b) = value.as_bool() {
                    settings.hide_taskbar = b;
                    normalized_patch.insert("hideTaskbar".to_string(), json!(b));
                }
            }
            "typingAutoZoom" => {
                if let Some(b) = value.as_bool() {
                    settings.typing_auto_zoom = b;
                    normalized_patch.insert("typingAutoZoom".to_string(), json!(b));
                }
            }
            "hideIndicatorInCapture" => {
                if let Some(b) = value.as_bool() {
                    settings.hide_indicator_in_capture = b;
                    normalized_patch.insert("hideIndicatorInCapture".to_string(), json!(b));
                }
            }
            "gifShowProgressBar" => {
                if let Some(b) = value.as_bool() {
                    settings.gif_show_progress_bar = b;
                    normalized_patch.insert("gifShowProgressBar".to_string(), json!(b));
                }
            }
            "gifLoopCount" => {
                if let Some(v) = value.as_i64() {
                    settings.gif_loop_count = (v as i32).clamp(-1, 100);
                    normalized_patch.insert("gifLoopCount".to_string(), json!(settings.gif_loop_count));
                }
            }
            "copyToClipboard" => {
                if let Some(b) = value.as_bool() {
                    settings.copy_to_clipboard = b;
                    normalized_patch.insert("copyToClipboard".to_string(), json!(b));
                }
            }
            "studioMode" => {
                if let Some(b) = value.as_bool() {
                    settings.studio_mode = b;
                    normalized_patch.insert("studioMode".to_string(), json!(b));
                }
            }
            "studioAutoZoom" => {
                if let Some(b) = value.as_bool() {
                    settings.studio_auto_zoom = b;
                    normalized_patch.insert("studioAutoZoom".to_string(), json!(b));
                }
            }
            "studioZoomMode" => {
                if let Some(v) = value.as_i64() {
                    settings.studio_zoom_mode = (v as i32).clamp(0, 2);
                    normalized_patch.insert(
                        "studioZoomMode".to_string(),
                        json!(settings.studio_zoom_mode),
                    );
                }
            }
            "studioZoomFactor" => {
                if let Some(v) = value.as_f64() && v.is_finite() {
                    settings.studio_zoom_factor = v.clamp(1.0, 2.8);
                    normalized_patch.insert(
                        "studioZoomFactor".to_string(),
                        json!(settings.studio_zoom_factor),
                    );
                }
            }
            "studioZoomPacing" => {
                if let Some(v) = value.as_f64() && v.is_finite() {
                    settings.studio_zoom_pacing = v.clamp(0.0, 1.0);
                    normalized_patch.insert(
                        "studioZoomPacing".to_string(),
                        json!(settings.studio_zoom_pacing),
                    );
                }
            }
            "studioZoomSensitivity" => {
                if let Some(v) = value.as_f64() && v.is_finite() {
                    settings.studio_zoom_sensitivity = v.clamp(0.0, 1.0);
                    normalized_patch.insert(
                        "studioZoomSensitivity".to_string(),
                        json!(settings.studio_zoom_sensitivity),
                    );
                }
            }
            "studioFocusSpotlightDim" => {
                if let Some(v) = value.as_f64() && v.is_finite() {
                    settings.studio_focus_spotlight_dim = v.clamp(0.0, 1.0);
                    normalized_patch.insert(
                        "studioFocusSpotlightDim".to_string(),
                        json!(settings.studio_focus_spotlight_dim),
                    );
                }
            }
            "studioLockCameraHold" => {
                if let Some(b) = value.as_bool() {
                    settings.studio_lock_camera_hold = b;
                    normalized_patch.insert("studioLockCameraHold".to_string(), json!(b));
                }
            }
            "studioSmoothCursor" => {
                if let Some(b) = value.as_bool() {
                    settings.studio_smooth_cursor = b;
                    normalized_patch.insert("studioSmoothCursor".to_string(), json!(b));
                }
            }
            "studioCursorScale" => {
                if let Some(v) = value.as_f64() && v.is_finite() {
                    settings.studio_cursor_scale = v.clamp(0.5, 4.0);
                    normalized_patch.insert(
                        "studioCursorScale".to_string(),
                        json!(settings.studio_cursor_scale),
                    );
                }
            }
            "studioAutoFrame" => {
                if let Some(b) = value.as_bool() {
                    settings.studio_auto_frame = b;
                    normalized_patch.insert("studioAutoFrame".to_string(), json!(b));
                }
            }
            "studioPaddingRatio" => {
                if let Some(v) = value.as_f64() && v.is_finite() {
                    settings.studio_padding_ratio = v.clamp(0.0, 0.35);
                    normalized_patch.insert(
                        "studioPaddingRatio".to_string(),
                        json!(settings.studio_padding_ratio),
                    );
                }
            }
            "studioInsetBorder" => {
                if let Some(v) = value.as_f64() && v.is_finite() {
                    settings.studio_inset_border = v.clamp(0.0, 48.0);
                    normalized_patch.insert(
                        "studioInsetBorder".to_string(),
                        json!(settings.studio_inset_border),
                    );
                }
            }
            "studioTheme" => {
                if let Some(s) = value.as_str() {
                    settings.studio_theme = s.to_string();
                    normalized_patch.insert("studioTheme".to_string(), json!(s));
                }
            }
            "studioAutoCaptions" => {
                if let Some(b) = value.as_bool() {
                    settings.studio_auto_captions = b;
                    normalized_patch.insert("studioAutoCaptions".to_string(), json!(b));
                }
            }
            "studioBgBlur" => {
                if let Some(v) = value.as_f64() && v.is_finite() {
                    settings.studio_bg_blur = v.clamp(0.0, 64.0);
                    normalized_patch.insert("studioBgBlur".to_string(), json!(settings.studio_bg_blur));
                }
            }
            "studioShadow" => {
                if let Some(v) = value.as_f64() && v.is_finite() {
                    settings.studio_shadow = v.clamp(0.0, 1.0);
                    normalized_patch.insert("studioShadow".to_string(), json!(settings.studio_shadow));
                }
            }
            "studioCornerRadius" => {
                if let Some(v) = value.as_f64() && v.is_finite() {
                    settings.studio_corner_radius = v.clamp(0.0, 64.0);
                    normalized_patch.insert(
                        "studioCornerRadius".to_string(),
                        json!(settings.studio_corner_radius),
                    );
                }
            }
            "studioMotionBlur" => {
                if let Some(b) = value.as_bool() {
                    settings.studio_motion_blur = b;
                    normalized_patch.insert("studioMotionBlur".to_string(), json!(b));
                }
            }
            "studioCursorHalo" => {
                if let Some(b) = value.as_bool() {
                    settings.studio_cursor_halo = b;
                    normalized_patch.insert("studioCursorHalo".to_string(), json!(b));
                }
            }
            "studioClickStyle" => {
                if let Some(v) = value.as_i64() {
                    settings.studio_click_style = (v as i32).clamp(0, 3);
                    normalized_patch.insert(
                        "studioClickStyle".to_string(),
                        json!(settings.studio_click_style),
                    );
                }
            }
            "studioCustomBg" => {
                if let Some(s) = value.as_str() {
                    settings.studio_custom_bg = s.to_string();
                    normalized_patch.insert("studioCustomBg".to_string(), json!(s));
                }
            }
            "saveDirectory" => {
                if let Some(s) = value.as_str() {
                    settings.save_directory = s.to_string();
                    normalized_patch.insert("saveDirectory".to_string(), json!(s));
                }
            }
            "studioWatermarkEnabled" => {
                if let Some(b) = value.as_bool() {
                    settings.studio_watermark_enabled = b;
                    normalized_patch.insert("studioWatermarkEnabled".to_string(), json!(b));
                }
            }
            "studioWatermarkMode" => {
                if let Some(v) = value.as_i64() {
                    settings.studio_watermark_mode = (v as i32).clamp(0, 2);
                    normalized_patch.insert(
                        "studioWatermarkMode".to_string(),
                        json!(settings.studio_watermark_mode),
                    );
                }
            }
            "studioWatermarkAnchor" => {
                if let Some(v) = value.as_i64() {
                    settings.studio_watermark_anchor = (v as i32).clamp(0, 4);
                    normalized_patch.insert(
                        "studioWatermarkAnchor".to_string(),
                        json!(settings.studio_watermark_anchor),
                    );
                }
            }
            "studioWatermarkText" => {
                if let Some(s) = value.as_str() {
                    settings.studio_watermark_text = s.to_string();
                    normalized_patch.insert("studioWatermarkText".to_string(), json!(s));
                }
            }
            "studioWatermarkImagePath" => {
                if let Some(s) = value.as_str() {
                    settings.studio_watermark_image_path = s.to_string();
                    normalized_patch.insert("studioWatermarkImagePath".to_string(), json!(s));
                }
            }
            "studioWatermarkScale" => {
                if let Some(v) = value.as_f64() && v.is_finite() {
                    settings.studio_watermark_scale = v.clamp(0.35, 2.80);
                    normalized_patch.insert(
                        "studioWatermarkScale".to_string(),
                        json!(settings.studio_watermark_scale),
                    );
                }
            }
            "studioWatermarkOpacity" => {
                if let Some(v) = value.as_f64() && v.is_finite() {
                    settings.studio_watermark_opacity = v.clamp(0.04, 1.0);
                    normalized_patch.insert(
                        "studioWatermarkOpacity".to_string(),
                        json!(settings.studio_watermark_opacity),
                    );
                }
            }
            _ => {}
        }
    }
    Ok(normalized_patch)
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
            let cfg_store = self.config_store.clone();
            router.register_fn(CAPTURE_RECORD_MODULE_ID, RPC_RECORDING_GET_SETTINGS, move |_req| {
                let mut g = st.lock().unwrap_or_else(|e| e.into_inner());
                if let Some(store) = &cfg_store
                    && let Some(existing) = store.get_value(CAPTURE_RECORD_CONFIG_POINTER)
                {
                    hydrate_settings_from_value(&mut g.settings, &existing);
                }
                Ok(serde_json::to_value(&g.settings).unwrap_or_else(|_| json!({})))
            })?;
        }

        // 2. recording.updateSettings（局部 RFC 7396 merge_patch 写回 + GPO 合规门控 + domain_sync，绝不覆写其他 /recording/* 键）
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
                    let hooks_opt = cfg_store
                        .as_ref()
                        .and_then(lookup_recording_update_hooks_for_config);
                    if let Some(ref hooks) = hooks_opt
                        && let Err((code, msg)) = (hooks.before_patch)(&req.payload)
                    {
                        return Err(t3k_extension_sdk::RpcError::new(code, msg));
                    }
                    let mut g = st.lock().unwrap_or_else(|e| e.into_inner());
                    if let Some(store) = &cfg_store
                        && let Some(existing) = store.get_value(CAPTURE_RECORD_CONFIG_POINTER)
                    {
                        hydrate_settings_from_value(&mut g.settings, &existing);
                    }
                    match apply_settings_patch(&mut g.settings, obj) {
                        Ok(local_patch) => {
                            let patch_val = Value::Object(local_patch.clone());
                            if let Some(store) = &cfg_store
                                && !local_patch.is_empty()
                            {
                                let _ = store.merge_patch(
                                    &json!({ "recording": Value::Object(local_patch) }),
                                    CAPTURE_RECORD_CONFIG_POINTER,
                                );
                            }
                            if let Some(ref hooks) = hooks_opt {
                                (hooks.after_patch)(&patch_val);
                            }
                            Ok(json!({ "success": true, "error": "" }))
                        }
                        Err(msg) => Ok(json!({ "success": false, "error": msg })),
                    }
                },
            )?;
        }

        // 3. recording.startOverlay（同时兼容 scope/mode，并经 DIP 钩子转发 P3 OverlayHost）
        {
            let st = Arc::clone(&self.state);
            let cfg_store = self.config_store.clone();
            let direct_hook = self.start_overlay_hook.clone();
            router.register_fn(
                CAPTURE_RECORD_MODULE_ID,
                RPC_RECORDING_START_OVERLAY,
                move |req| {
                    let scope = {
                        let mut g = st.lock().unwrap_or_else(|e| e.into_inner());
                        if g.record_state != RecordState::Idle {
                            return Ok(json!({
                                "success": false,
                                "error": "recording_already_active"
                            }));
                        }
                        let mode_str = req
                            .payload
                            .get("scope")
                            .or_else(|| req.payload.get("mode"))
                            .and_then(Value::as_str)
                            .unwrap_or("region");
                        let scope = RecordScopeMode::parse_str(mode_str);
                        g.last_overlay_scope = Some(scope);
                        scope
                    };

                    let hook_opt = direct_hook.clone().or_else(|| {
                        cfg_store
                            .as_ref()
                            .and_then(lookup_start_overlay_hook_for_config)
                    });
                    if let Some(hook) = hook_opt {
                        match hook(scope, &req.payload) {
                            Ok(overlay) => {
                                let dispatched = overlay
                                    .get("dispatched")
                                    .and_then(Value::as_bool)
                                    .unwrap_or(false);
                                return Ok(json!({
                                    "success": true,
                                    "mode": scope.as_str(),
                                    "scope": scope.as_str(),
                                    "dispatched": dispatched,
                                    "overlay": overlay,
                                }));
                            }
                            Err(err) => {
                                return Ok(json!({
                                    "success": false,
                                    "mode": scope.as_str(),
                                    "scope": scope.as_str(),
                                    "error": err,
                                }));
                            }
                        }
                    }

                    Ok(json!({
                        "success": true,
                        "mode": scope.as_str(),
                        "scope": scope.as_str(),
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

    #[test]
    fn with_config_store_hydrates_existing_values_and_updates_via_local_merge() {
        let store = Arc::new(ConfigStore::new());
        let _ = store.set_value(
            "/recording",
            json!({
                "fps": 60,
                "studioMode": false,
                "hideTaskbar": true,
                "saveDirectory": "D:/Captures",
                "studioExport": { "rememberParams": true, "quality": "high" },
                "preferredVideoFormat": "mp4_h265"
            }),
        );

        let module = CaptureRecordFeatureModule::new_in_memory().with_config_store(Arc::clone(&store));
        let mut reg = ModuleRegistry::new();
        reg.register(Box::new(module)).unwrap();

        // 1. 构造后立即回灌已有配置，缺键保留默认值且绝不回写覆盖磁盘字段
        let got = reg.dispatch_rpc(&RpcRequest {
            method: "recording.getSettings".to_string(),
            trace_id: "t-hyd".to_string(),
            payload: json!({}),
        });
        let data = got.data.unwrap();
        assert_eq!(data["fps"], json!(60));
        assert_eq!(data["studioMode"], json!(false));
        assert_eq!(data["hideTaskbar"], json!(true));
        assert_eq!(data["saveDirectory"], json!("D:/Captures"));
        assert_eq!(data["bitrate"], json!(DEFAULT_RECORD_BITRATE_MBPS));
        // 构造回灌期间绝不把未在磁盘中的默认键写入 ConfigStore
        assert!(store.get_value("/recording/bitrate").is_none());

        // 2. 修改单项配置仅局部 merge 写回，严禁冲掉其他 /recording/* 键（如 studioExport / preferredVideoFormat）
        let upd = reg.dispatch_rpc(&RpcRequest {
            method: "recording.updateSettings".to_string(),
            trace_id: "t-upd".to_string(),
            payload: json!({ "bitrate": 24, "hideDesktopIcons": true }),
        });
        assert_eq!(upd.data.unwrap()["success"], json!(true));

        assert_eq!(store.get_or::<u32>("/recording/bitrate", 0), 24);
        assert!(store.get_or::<bool>("/recording/hideDesktopIcons", false));
        assert_eq!(store.get_or::<u32>("/recording/fps", 0), 60);
        assert!(!store.get_or::<bool>("/recording/studioMode", true));
        assert!(store.get_or::<bool>("/recording/hideTaskbar", false));
        assert_eq!(
            store.get_value("/recording/studioExport/rememberParams"),
            Some(json!(true)),
            "局部 merge 写回绝不能冲掉其他 /recording/* 子节点"
        );
        assert_eq!(
            store.get_value("/recording/preferredVideoFormat"),
            Some(json!("mp4_h265"))
        );
        assert!(
            store.get_value("/recording/studioTheme").is_none(),
            "未修改的默认字段不得批量灌入磁盘配置"
        );
    }

    #[test]
    fn start_overlay_dispatches_registered_hook_with_scope_and_mode() {
        let store = Arc::new(ConfigStore::new());
        let seen = Arc::new(Mutex::new(Vec::<(RecordScopeMode, Value)>::new()));
        let seen_cb = Arc::clone(&seen);
        register_start_overlay_hook_for_config(
            &store,
            Arc::new(move |scope, payload| {
                seen_cb.lock().unwrap().push((scope, payload.clone()));
                Ok(json!({ "dispatched": true, "role": "overlay" }))
            }),
        );

        let module =
            CaptureRecordFeatureModule::new_in_memory().with_config_store(Arc::clone(&store));
        let mut reg = ModuleRegistry::new();
        reg.register(Box::new(module)).unwrap();

        let resp = reg.dispatch_rpc(&RpcRequest {
            method: "recording.startOverlay".to_string(),
            trace_id: "t-ov".to_string(),
            payload: json!({ "scope": "fullscreen" }),
        });
        assert!(resp.ok);
        let data = resp.data.unwrap();
        assert_eq!(data["success"], json!(true));
        assert_eq!(data["scope"], json!("fullscreen"));
        assert_eq!(data["mode"], json!("fullscreen"));
        assert_eq!(data["dispatched"], json!(true));

        let calls = seen.lock().unwrap();
        assert_eq!(calls.len(), 1);
        assert_eq!(calls[0].0, RecordScopeMode::Fullscreen);
    }
}

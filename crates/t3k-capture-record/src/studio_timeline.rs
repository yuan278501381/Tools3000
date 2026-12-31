//! 演播室时间轴、弹簧运镜求解器、多段剪辑变速、背景套壳、标注合成与 `#556` 极扁分辨率防护。
//!
//! 关键安全红线 (`#556`):
//! - 当源视频极扁（如 `394x64`、`400x32`、`rows < 48` 或 `w < 64`）时，所有视口裁剪、圆角半径、
//!   内边距、标注归一化投影与水印矩形均强制通过 `safe_clamp_*`，彻底根治 `clamp(min > max)` 反转崩溃！

use serde::{Deserialize, Serialize};
use t3k_graphics::{ImageBuf, PixelFormat};

use crate::constants::{STUDIO_ULTRA_FLAT_MIN_SAFE_HEIGHT, STUDIO_ULTRA_FLAT_MIN_SAFE_WIDTH};

// ── 防反转安全 Clamp 原语 (#556 根治核心) ──────────────────────────────────────

/// 永不因 `min > max` 触发 panic 的安全浮点夹紧函数。
#[inline]
pub fn safe_clamp_f32(val: f32, lo: f32, hi: f32) -> f32 {
    if !val.is_finite() {
        return lo.min(hi);
    }
    let (a, b) = if lo <= hi { (lo, hi) } else { (hi, lo) };
    val.clamp(a, b)
}

/// 永不因 `min > max` 触发 panic 的安全双精度夹紧函数。
#[inline]
pub fn safe_clamp_f64(val: f64, lo: f64, hi: f64) -> f64 {
    if !val.is_finite() {
        return lo.min(hi);
    }
    let (a, b) = if lo <= hi { (lo, hi) } else { (hi, lo) };
    val.clamp(a, b)
}

/// 永不因 `min > max` 触发 panic 的安全整数夹紧函数。
#[inline]
pub const fn safe_clamp_i32(val: i32, lo: i32, hi: i32) -> i32 {
    let (a, b) = if lo <= hi { (lo, hi) } else { (hi, lo) };
    if val < a {
        a
    } else if val > b {
        b
    } else {
        val
    }
}

// ── 时间轴与演播室配置数据契约 ─────────────────────────────────────────────────

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum StudioCursorKind {
    #[default]
    Arrow = 0,
    IBeam = 1,
    Hand = 2,
    Cross = 3,
    Hidden = 4,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct StudioCursorSample {
    pub pts_ms: i64,
    pub x: f32,
    pub y: f32,
    #[serde(default)]
    pub kind: StudioCursorKind,
    #[serde(default)]
    pub left_down: bool,
    #[serde(default)]
    pub right_down: bool,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct StudioClickEvent {
    pub pts_ms: i64,
    pub x: f32,
    pub y: f32,
    #[serde(default)]
    pub is_right: bool,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct StudioFocusEvent {
    pub pts_ms: i64,
    pub x: f32,
    pub y: f32,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct StudioWindowChangeEvent {
    pub pts_ms: i64,
    pub window_id: u64,
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct StudioCaptionSegment {
    pub start_ms: i64,
    pub end_ms: i64,
    pub text: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum StudioZoomMode {
    None = 0,
    #[default]
    Zoom2D = 1,
    Motion3D = 2,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum StudioZoomPreset {
    #[default]
    Gentle = 0,
    Balanced = 1,
    Dynamic = 2,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum StudioClickEffectStyle {
    #[default]
    CrystalPulse = 0,
    SoftTouch = 1,
    DualRipple = 2,
    TactileOnly = 3,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum StudioAspectRatio {
    #[default]
    Original = 0,
    Ratio16x9 = 1,
    Ratio9x16 = 2,
    Ratio4x3 = 3,
    Ratio1x1 = 4,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum StudioAnnotationKind {
    BlurMask = 0,
    Spotlight = 1,
    #[default]
    Rectangle = 2,
    Arrow = 3,
    Text = 4,
    TextPlain = 5,
    TextBubble = 6,
    TextDashed = 7,
    TextNeon = 8,
    StepBadge = 9,
    GlowLine = 10,
    DashedLine = 11,
    RoundedBox = 12,
    CircleRing = 13,
    SketchCircle = 14,
    BoldArrow = 15,
    HandPointer = 16,
    Magnifier = 17,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct StudioAnnotationItem {
    #[serde(default)]
    pub kind: StudioAnnotationKind,
    pub start_ms: i64,
    pub end_ms: i64,
    pub x0: f32,
    pub y0: f32,
    pub x1: f32,
    pub y1: f32,
    #[serde(default = "default_annotation_color")]
    pub color_hex: String,
    #[serde(default)]
    pub text: String,
    #[serde(default = "default_stroke_width")]
    pub stroke_width: f32,
    #[serde(default = "default_true")]
    pub enabled: bool,
    #[serde(default)]
    pub custom_step_text: bool,
}

fn default_annotation_color() -> String {
    "#EF4444".to_string()
}

const fn default_stroke_width() -> f32 {
    3.0
}

const fn default_true() -> bool {
    true
}

impl Default for StudioAnnotationItem {
    fn default() -> Self {
        Self {
            kind: StudioAnnotationKind::Rectangle,
            start_ms: 0,
            end_ms: 3000,
            x0: 0.35,
            y0: 0.35,
            x1: 0.65,
            y1: 0.55,
            color_hex: default_annotation_color(),
            text: String::new(),
            stroke_width: 3.0,
            enabled: true,
            custom_step_text: false,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct StudioZoomSegment {
    pub start_ms: i64,
    pub end_ms: i64,
    pub focus_x: f32,
    pub focus_y: f32,
    pub target_zoom: f32,
    #[serde(default = "default_true")]
    pub enabled: bool,
    #[serde(default)]
    pub manual_inserted: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct StudioCutSegment {
    pub start_ms: i64,
    pub end_ms: i64,
    /// `<= 0.01` 表示彻底剪除跳过；`> 1.0` 表示倍速快放（如 `2.0`）。
    pub speed_factor: f32,
    #[serde(default = "default_true")]
    pub enabled: bool,
}

/// 磁性波纹切片模型：每段保留的视频切片对应原始录屏中的一段连续时间区间与独立倍速。
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct StudioVideoClip {
    pub src_start_ms: i64,
    pub src_end_ms: i64,
    pub speed: f32,
}

impl StudioVideoClip {
    pub fn kept_duration_ms(&self) -> i64 {
        let raw_span = (self.src_end_ms - self.src_start_ms).max(0) as f64;
        let sp = if self.speed.is_finite() && self.speed > 0.1 {
            self.speed as f64
        } else {
            1.0
        };
        (raw_span / sp).round().max(1.0) as i64
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct StudioWatermarkConfig {
    #[serde(default)]
    pub enabled: bool,
    #[serde(default)]
    pub mode: i32,
    #[serde(default)]
    pub image_path_utf8: String,
    #[serde(default)]
    pub text_template: String,
    #[serde(default = "default_watermark_anchor")]
    pub anchor: i32,
    #[serde(default = "default_watermark_norm")]
    pub custom_norm_x: f32,
    #[serde(default = "default_watermark_norm")]
    pub custom_norm_y: f32,
    #[serde(default = "default_one_f32")]
    pub scale: f32,
    #[serde(default = "default_watermark_opacity")]
    pub opacity: f32,
    #[serde(default = "default_watermark_margin")]
    pub margin_ratio: f32,
    #[serde(default)]
    pub policy_forced: bool,
}

const fn default_watermark_anchor() -> i32 {
    3
}
const fn default_watermark_norm() -> f32 {
    0.85
}
const fn default_one_f32() -> f32 {
    1.0
}
const fn default_watermark_opacity() -> f32 {
    0.88
}
const fn default_watermark_margin() -> f32 {
    0.04
}

impl Default for StudioWatermarkConfig {
    fn default() -> Self {
        Self {
            enabled: false,
            mode: 0,
            image_path_utf8: String::new(),
            text_template: String::new(),
            anchor: 3,
            custom_norm_x: 0.85,
            custom_norm_y: 0.85,
            scale: 1.0,
            opacity: 0.88,
            margin_ratio: 0.04,
            policy_forced: false,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct StudioRenderConfig {
    pub auto_zoom_enabled: bool,
    pub zoom_mode: StudioZoomMode,
    pub typing_auto_zoom: bool,
    pub default_zoom_factor: f32,
    pub zoom_pacing: f32,
    pub auto_zoom_sensitivity: f32,
    pub focus_spotlight_dim: f32,
    pub lock_camera_while_zoomed: bool,
    pub motion_blur_enabled: bool,
    pub smooth_cursor_enabled: bool,
    pub cursor_scale: f32,
    pub cursor_highlight_halo: bool,
    pub show_click_ripple: bool,
    pub click_effect_style: StudioClickEffectStyle,
    pub auto_frame_enabled: bool,
    pub aspect_ratio: StudioAspectRatio,
    pub background_preset_key: String,
    pub custom_background_path: String,
    pub padding_ratio: f32,
    pub inset_border_width: f32,
    pub inset_border_color_hex: String,
    pub background_blur: f32,
    pub corner_radius: f32,
    pub shadow_intensity: f32,
    pub auto_captions_enabled: bool,
    pub export_srt_sidecar: bool,
    #[serde(default = "default_one_f32")]
    pub audio_volume: f32,
    #[serde(default = "default_one_f32")]
    pub mic_volume: f32,
    #[serde(default)]
    pub audio_muted: bool,
    #[serde(default)]
    pub watermark: StudioWatermarkConfig,
}

impl Default for StudioRenderConfig {
    fn default() -> Self {
        Self {
            auto_zoom_enabled: true,
            zoom_mode: StudioZoomMode::Zoom2D,
            typing_auto_zoom: false,
            default_zoom_factor: 1.32,
            zoom_pacing: 0.32,
            auto_zoom_sensitivity: 0.32,
            focus_spotlight_dim: 0.18,
            lock_camera_while_zoomed: true,
            motion_blur_enabled: true,
            smooth_cursor_enabled: true,
            cursor_scale: 1.35,
            cursor_highlight_halo: false,
            show_click_ripple: true,
            click_effect_style: StudioClickEffectStyle::CrystalPulse,
            auto_frame_enabled: true,
            aspect_ratio: StudioAspectRatio::Original,
            background_preset_key: "mesh_champagne_gold".to_string(),
            custom_background_path: String::new(),
            padding_ratio: 0.092,
            inset_border_width: 7.0,
            inset_border_color_hex: "#FFFFFF".to_string(),
            background_blur: 0.0,
            corner_radius: 18.0,
            shadow_intensity: 0.72,
            auto_captions_enabled: false,
            export_srt_sidecar: true,
            audio_volume: 1.0,
            mic_volume: 1.0,
            audio_muted: false,
            watermark: StudioWatermarkConfig::default(),
        }
    }
}

impl StudioRenderConfig {
    /// 应用三档运镜预设（柔和 / 标准 / 动感）。
    pub fn apply_zoom_preset(&mut self, preset: StudioZoomPreset) {
        match preset {
            StudioZoomPreset::Gentle => {
                self.default_zoom_factor = 1.32;
                self.zoom_pacing = 0.32;
                self.auto_zoom_sensitivity = 0.32;
                self.focus_spotlight_dim = 0.18;
                self.lock_camera_while_zoomed = true;
            }
            StudioZoomPreset::Balanced => {
                self.default_zoom_factor = 1.60;
                self.zoom_pacing = 0.55;
                self.auto_zoom_sensitivity = 0.60;
                self.focus_spotlight_dim = 0.10;
                self.lock_camera_while_zoomed = true;
            }
            StudioZoomPreset::Dynamic => {
                self.default_zoom_factor = 1.95;
                self.zoom_pacing = 0.82;
                self.auto_zoom_sensitivity = 0.88;
                self.focus_spotlight_dim = 0.00;
                self.lock_camera_while_zoomed = false;
            }
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum StudioExportFormat {
    #[default]
    Mp4H264 = 0,
    Mp4Hevc = 1,
    GifWeChat = 2,
    GifHd = 3,
    WebpAnimated = 4,
    WebmVp9 = 5,
}

impl StudioExportFormat {
    pub const fn extension(self) -> &'static str {
        match self {
            Self::Mp4H264 | Self::Mp4Hevc => ".mp4",
            Self::GifWeChat | Self::GifHd => ".gif",
            Self::WebpAnimated => ".webp",
            Self::WebmVp9 => ".webm",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum StudioExportResolution {
    Original = 0,
    Res2160p = 1,
    Res1440p = 2,
    #[default]
    Res1080p = 3,
    Res720p = 4,
    Res640p = 5,
    Res480p = 6,
}

impl StudioExportResolution {
    pub const fn max_long_edge(self) -> Option<u32> {
        match self {
            Self::Original => None,
            Self::Res2160p => Some(3840),
            Self::Res1440p => Some(2560),
            Self::Res1080p => Some(1920),
            Self::Res720p => Some(1280),
            Self::Res640p => Some(800),
            Self::Res480p => Some(600),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum StudioExportQuality {
    #[default]
    Recommended = 0,
    High = 1,
    Compact = 2,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct StudioExportOptions {
    pub format: StudioExportFormat,
    pub resolution: StudioExportResolution,
    pub fps: u32,
    pub quality: StudioExportQuality,
    pub base_bitrate_mbps: u32,
    pub gif_show_progress_bar: bool,
    pub gif_loop_count: i32,
}

impl Default for StudioExportOptions {
    fn default() -> Self {
        Self {
            format: StudioExportFormat::Mp4H264,
            resolution: StudioExportResolution::Res1080p,
            fps: 30,
            quality: StudioExportQuality::Recommended,
            base_bitrate_mbps: 10,
            gif_show_progress_bar: false,
            gif_loop_count: 0,
        }
    }
}

/// 雕刻声学山峦波形的自适应包络配置（1:1 承袭 `v1.7.25` 三类信号分布统计分析）。
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct StudioWaveformEnvelopeConfig {
    pub has_audio: bool,
    pub noise_floor: f32,
    pub active_pedestal: f32,
    pub reference_peak: f32,
    pub gamma: f32,
}

impl Default for StudioWaveformEnvelopeConfig {
    fn default() -> Self {
        Self {
            has_audio: false,
            noise_floor: 0.014,
            active_pedestal: 0.014,
            reference_peak: 0.65,
            gamma: 0.92,
        }
    }
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct StudioTimelineData {
    pub region_x: i32,
    pub region_y: i32,
    pub source_width: u32,
    pub source_height: u32,
    pub fps: u32,
    pub duration_ms: i64,
    #[serde(default)]
    pub cursor_samples: Vec<StudioCursorSample>,
    #[serde(default)]
    pub click_events: Vec<StudioClickEvent>,
    #[serde(default)]
    pub focus_events: Vec<StudioFocusEvent>,
    #[serde(default)]
    pub window_events: Vec<StudioWindowChangeEvent>,
    #[serde(default)]
    pub captions: Vec<StudioCaptionSegment>,
    #[serde(default)]
    pub zoom_segments: Vec<StudioZoomSegment>,
    #[serde(default)]
    pub cut_segments: Vec<StudioCutSegment>,
    #[serde(default)]
    pub annotations: Vec<StudioAnnotationItem>,
    #[serde(default)]
    pub audio_waveform_peaks: Vec<f32>,
}

// ── 物理滤波与二阶临界阻尼弹簧求解器 ───────────────────────────────────────────

/// One-Euro 自适应低通滤波器（慢速精细操作消抖，高速移动零滞后）。
#[derive(Debug, Clone, Copy)]
pub struct OneEuroFilter1D {
    min_cutoff: f64,
    beta: f64,
    d_cutoff: f64,
    prev_value: f64,
    prev_deriv: f64,
    prev_time_sec: f64,
    initialized: bool,
}

impl Default for OneEuroFilter1D {
    fn default() -> Self {
        Self::new(1.35, 0.018, 1.0)
    }
}

impl OneEuroFilter1D {
    pub const fn new(min_cutoff: f64, beta: f64, d_cutoff: f64) -> Self {
        Self {
            min_cutoff,
            beta,
            d_cutoff,
            prev_value: 0.0,
            prev_deriv: 0.0,
            prev_time_sec: 0.0,
            initialized: false,
        }
    }

    pub fn snap_to(&mut self, value: f64, timestamp_sec: f64) {
        self.prev_value = value;
        self.prev_deriv = 0.0;
        self.prev_time_sec = timestamp_sec;
        self.initialized = true;
    }

    fn smoothing_alpha(dt: f64, cutoff_hz: f64) -> f64 {
        let tau = 1.0 / (2.0 * std::f64::consts::PI * cutoff_hz.max(1e-4));
        1.0 / (1.0 + tau / dt.max(1e-5))
    }

    pub fn filter(&mut self, value: f64, timestamp_sec: f64) -> f64 {
        if !self.initialized || timestamp_sec <= self.prev_time_sec {
            self.snap_to(value, timestamp_sec);
            return value;
        }
        let dt = (timestamp_sec - self.prev_time_sec).max(1e-4);
        let deriv = (value - self.prev_value) / dt;
        let alpha_d = Self::smoothing_alpha(dt, self.d_cutoff);
        let filtered_deriv = alpha_d * deriv + (1.0 - alpha_d) * self.prev_deriv;
        let cutoff = self.min_cutoff + self.beta * filtered_deriv.abs();
        let alpha = Self::smoothing_alpha(dt, cutoff);
        let filtered = alpha * value + (1.0 - alpha) * self.prev_value;

        self.prev_value = filtered;
        self.prev_deriv = filtered_deriv;
        self.prev_time_sec = timestamp_sec;
        filtered
    }
}

/// 二阶临界阻尼弹簧物理求解器 (`zeta = 1.0`，任意步长无条件稳定、零超调)。
#[derive(Debug, Clone, Copy)]
pub struct CriticallyDampedSpring1D {
    omega: f64,
    pos: f64,
    vel: f64,
    initialized: bool,
}

impl CriticallyDampedSpring1D {
    pub const fn new(omega: f64) -> Self {
        Self {
            omega,
            pos: 0.0,
            vel: 0.0,
            initialized: false,
        }
    }

    pub fn reset(&mut self, initial_pos: f64, initial_vel: f64) {
        self.pos = initial_pos;
        self.vel = initial_vel;
        self.initialized = true;
    }

    pub fn step(&mut self, target: f64, dt_sec: f64) -> f64 {
        if !self.initialized {
            self.reset(target, 0.0);
            return target;
        }
        let dt = safe_clamp_f64(dt_sec, 1e-4, 0.25);
        let w = self.omega.max(0.5);
        let x0 = self.pos - target;
        let v0 = self.vel;
        let exp_term = (-w * dt).exp();
        let c1 = x0;
        let c2 = v0 + w * x0;
        self.pos = target + (c1 + c2 * dt) * exp_term;
        self.vel = (c2 - w * (c1 + c2 * dt)) * exp_term;
        self.pos
    }
}

// ── 帧评估结果与多段剪辑/极扁分辨率安全运算 ────────────────────────────────────

#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct StudioCameraFrameState {
    pub center_x: f32,
    pub center_y: f32,
    pub zoom: f32,
    pub crop_x: f32,
    pub crop_y: f32,
    pub crop_w: f32,
    pub crop_h: f32,
    pub tilt_yaw_deg: f32,
    pub tilt_pitch_deg: f32,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct StudioEvaluatedFrame {
    pub pts_ms: i64,
    pub source_width: f32,
    pub source_height: f32,
    pub camera: StudioCameraFrameState,
    pub smooth_cursor_x: f32,
    pub smooth_cursor_y: f32,
    pub cursor_kind: StudioCursorKind,
    pub spotlight_alpha: f32,
    pub active_caption: String,
}

/// 安全的源画面裁剪矩形计算（严守 `#556` 极扁分辨率 `rows < 48` / `w < 64` 绝不发生 `clamp(min > max)`）。
pub fn resolve_safe_studio_crop_rect(
    src_w: u32,
    src_h: u32,
    center_x: f32,
    center_y: f32,
    zoom: f32,
) -> StudioCameraFrameState {
    let sw = (src_w.max(2)) as f32;
    let sh = (src_h.max(2)) as f32;
    let safe_zoom = safe_clamp_f32(zoom, 1.0, 3.0);

    let crop_w = safe_clamp_f32(sw / safe_zoom, 2.0_f32.min(sw), sw);
    let crop_h = safe_clamp_f32(sh / safe_zoom, 2.0_f32.min(sh), sh);
    let half_w = crop_w * 0.5;
    let half_h = crop_h * 0.5;

    let max_cx = (sw - half_w).max(half_w);
    let max_cy = (sh - half_h).max(half_h);
    let cx = safe_clamp_f32(center_x, half_w, max_cx);
    let cy = safe_clamp_f32(center_y, half_h, max_cy);

    let crop_x = safe_clamp_f32(cx - half_w, 0.0, (sw - crop_w).max(0.0));
    let crop_y = safe_clamp_f32(cy - half_h, 0.0, (sh - crop_h).max(0.0));

    StudioCameraFrameState {
        center_x: cx,
        center_y: cy,
        zoom: safe_zoom,
        crop_x,
        crop_y,
        crop_w,
        crop_h,
        tilt_yaw_deg: 0.0,
        tilt_pitch_deg: 0.0,
    }
}

/// 计算标注在目标画布上的像素包围盒（极扁/超小分辨率 `w < 64` 或 `rows < 48` 零反转 panic）。
pub fn resolve_safe_annotation_pixel_rect(
    ann: &StudioAnnotationItem,
    canvas_w: u32,
    canvas_h: u32,
) -> (i32, i32, i32, i32) {
    let max_x = (canvas_w as i32).saturating_sub(1).max(0);
    let max_y = (canvas_h as i32).saturating_sub(1).max(0);
    let x0 = safe_clamp_i32((safe_clamp_f32(ann.x0, 0.0, 1.0) * (canvas_w as f32)).round() as i32, 0, max_x);
    let y0 = safe_clamp_i32((safe_clamp_f32(ann.y0, 0.0, 1.0) * (canvas_h as f32)).round() as i32, 0, max_y);
    let x1 = safe_clamp_i32((safe_clamp_f32(ann.x1, 0.0, 1.0) * (canvas_w as f32)).round() as i32, 0, max_x);
    let y1 = safe_clamp_i32((safe_clamp_f32(ann.y1, 0.0, 1.0) * (canvas_h as f32)).round() as i32, 0, max_y);
    (x0.min(x1), y0.min(y1), x0.max(x1), y0.max(y1))
}

/// 计算背景套壳布局（内嵌画布边距、内框尺寸与圆角半径），对 `rows < 48` / `w < 64` 自动柔化缩放，零反转。
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct StudioFrameShellLayout {
    pub canvas_w: u32,
    pub canvas_h: u32,
    pub pad_x: u32,
    pub pad_y: u32,
    pub inner_w: u32,
    pub inner_h: u32,
    pub safe_corner_radius: f32,
}

pub fn resolve_safe_frame_shell_layout(
    canvas_w: u32,
    canvas_h: u32,
    config: &StudioRenderConfig,
) -> StudioFrameShellLayout {
    let cw = canvas_w.max(2);
    let ch = canvas_h.max(2);

    if !config.auto_frame_enabled {
        let max_r = ((cw.min(ch) as f32) * 0.45).max(0.0);
        return StudioFrameShellLayout {
            canvas_w: cw,
            canvas_h: ch,
            pad_x: 0,
            pad_y: 0,
            inner_w: cw,
            inner_h: ch,
            safe_corner_radius: safe_clamp_f32(config.corner_radius, 0.0, max_r),
        };
    }

    // 极扁或极小分辨率（w < 64 或 h < 48）时压缩边距比例，确保 inner_w / inner_h 恒 >= 2 且 pad 不吞没画面
    let ultra_flat = cw < STUDIO_ULTRA_FLAT_MIN_SAFE_WIDTH || ch < STUDIO_ULTRA_FLAT_MIN_SAFE_HEIGHT;
    let pad_ratio = if ultra_flat {
        safe_clamp_f32(config.padding_ratio, 0.0, 0.08)
    } else {
        safe_clamp_f32(config.padding_ratio, 0.0, 0.22)
    };

    let short_side = cw.min(ch) as f32;
    let raw_pad = (short_side * pad_ratio).round() as u32;
    let max_pad_x = cw.saturating_sub(2) / 2;
    let max_pad_y = ch.saturating_sub(2) / 2;
    let pad_x = raw_pad.min(max_pad_x);
    let pad_y = raw_pad.min(max_pad_y);
    let inner_w = cw.saturating_sub(pad_x * 2).max(2);
    let inner_h = ch.saturating_sub(pad_y * 2).max(2);
    let max_radius = ((inner_w.min(inner_h) as f32) * 0.45).max(0.0);
    let safe_corner_radius = safe_clamp_f32(config.corner_radius, 0.0, max_radius);

    StudioFrameShellLayout {
        canvas_w: cw,
        canvas_h: ch,
        pad_x,
        pad_y,
        inner_w,
        inner_h,
        safe_corner_radius,
    }
}

/// 计算对齐偶数的输出画布尺寸（兼容极扁源画面，永不出现 0 或奇数维度）。
pub fn resolve_output_canvas_size(
    src_width: u32,
    src_height: u32,
    aspect: StudioAspectRatio,
) -> (u32, u32) {
    let sw = src_width.max(2);
    let sh = src_height.max(2);
    let (w, h) = match aspect {
        StudioAspectRatio::Original => (sw, sh),
        StudioAspectRatio::Ratio16x9 => {
            let target_h = ((sw as f64) * 9.0 / 16.0).round() as u32;
            if target_h >= sh {
                (sw, target_h)
            } else {
                (((sh as f64) * 16.0 / 9.0).round() as u32, sh)
            }
        }
        StudioAspectRatio::Ratio9x16 => {
            let target_w = ((sh as f64) * 9.0 / 16.0).round() as u32;
            if target_w >= sw {
                (target_w, sh)
            } else {
                (sw, ((sw as f64) * 16.0 / 9.0).round() as u32)
            }
        }
        StudioAspectRatio::Ratio4x3 => {
            let target_h = ((sw as f64) * 3.0 / 4.0).round() as u32;
            if target_h >= sh {
                (sw, target_h)
            } else {
                (((sh as f64) * 4.0 / 3.0).round() as u32, sh)
            }
        }
        StudioAspectRatio::Ratio1x1 => {
            let side = sw.max(sh);
            (side, side)
        }
    };
    let even_w = ((w + 1) & !1).max(2);
    let even_h = ((h + 1) & !1).max(2);
    (even_w, even_h)
}

/// 根据导出格式与分辨率档位计算偶数对齐输出尺寸（微信 GIF 自动钳制长边 <= 800px）。
pub fn resolve_export_dimensions(
    src_width: u32,
    src_height: u32,
    export_opts: &StudioExportOptions,
    aspect: StudioAspectRatio,
) -> (u32, u32) {
    let (base_w, base_h) = resolve_output_canvas_size(src_width, src_height, aspect);
    let mut cap = export_opts.resolution.max_long_edge();
    if export_opts.format == StudioExportFormat::GifWeChat {
        cap = Some(cap.map_or(800, |c| c.min(800)));
    }
    let Some(max_edge) = cap else {
        return (base_w, base_h);
    };
    let long_edge = base_w.max(base_h);
    if long_edge <= max_edge {
        return (base_w, base_h);
    }
    let scale = (max_edge as f64) / (long_edge as f64);
    let out_w = ((((base_w as f64) * scale).round() as u32) & !1).max(2);
    let out_h = ((((base_h as f64) * scale).round() as u32) & !1).max(2);
    (out_w, out_h)
}

/// 4 档防顶部裁切视口定位档位（保护打字输入框与顶部标题栏/导航栏不被放大视口切出画外）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AntiTopCropTier {
    /// 第 1 档 (`y_norm <= 0.12`)：标题栏/标签栏极顶部区域，强制贴顶 (`crop_y = 0`)。
    TopBarLock,
    /// 第 2 档 (`0.12 < y_norm <= 0.24`)：地址栏/搜索框上栏区域，施加 `0.10 * view_h` 上方留白偏置。
    UpperToolbarGuard,
    /// 第 3 档 (`0.24 < y_norm <= 0.36`)：表单上半屏区域，施加 `0.06 * view_h` 温和上方留白偏置。
    UpperMidFormGuard,
    /// 第 4 档 (`y_norm > 0.36`)：正文安全区，保证焦点周围上下至少 `18%` 内边距不被裁切。
    StandardSafeMargin,
}

/// 根据焦点垂直归一化位置判定 4 档防顶部裁切等级，并计算修正后的安全垂直中心 `center_y`。
pub fn resolve_anti_top_crop_center_y(
    focus_y: f32,
    src_h: f32,
    zoom: f32,
) -> (AntiTopCropTier, f32) {
    let sh = src_h.max(2.0);
    let safe_zoom = safe_clamp_f32(zoom, 1.0, 3.0);
    let view_h = safe_clamp_f32(sh / safe_zoom, 2.0_f32.min(sh), sh);
    let half_h = view_h * 0.5;
    let fy = safe_clamp_f32(focus_y, 0.0, sh);
    let y_norm = fy / sh;

    let (tier, biased_cy) = if y_norm <= 0.12 {
        (AntiTopCropTier::TopBarLock, half_h)
    } else if y_norm <= 0.24 {
        (AntiTopCropTier::UpperToolbarGuard, fy - view_h * 0.10)
    } else if y_norm <= 0.36 {
        (AntiTopCropTier::UpperMidFormGuard, fy - view_h * 0.06)
    } else {
        (AntiTopCropTier::StandardSafeMargin, fy)
    };

    let max_cy = (sh - half_h).max(half_h);
    let mut cy = safe_clamp_f32(biased_cy, half_h, max_cy);
    // 二次校验：无论在哪一档，必须确保原始焦点 `fy` 落于视口安全内侧 `[crop_y + 0.16*view_h, crop_y + 0.84*view_h]`
    let margin = view_h * 0.16;
    let min_cy_for_focus = fy - (half_h - margin);
    let max_cy_for_focus = fy + (half_h - margin);
    if min_cy_for_focus <= max_cy_for_focus {
        cy = safe_clamp_f32(cy, min_cy_for_focus, max_cy_for_focus);
    }
    cy = safe_clamp_f32(cy, half_h, max_cy);
    (tier, cy)
}

/// 演播室时间轴分析器（多段剪辑变速、自动运镜聚类与逐帧弹簧评估）。
pub struct StudioTimelineAnalyzer;

impl StudioTimelineAnalyzer {
    /// 将非破坏性 `cut_segments` 编译为连续保留切片列表（支持剪除与倍速区间）。
    pub fn build_effective_video_clips(timeline: &StudioTimelineData) -> Vec<StudioVideoClip> {
        let total = timeline.duration_ms.max(1);
        let mut cuts: Vec<StudioCutSegment> = timeline
            .cut_segments
            .iter()
            .copied()
            .filter(|c| c.enabled && c.end_ms > c.start_ms)
            .collect();
        cuts.sort_by_key(|c| c.start_ms);

        let mut clips = Vec::new();
        let mut cursor = 0i64;
        for cut in cuts {
            let s = cut.start_ms.clamp(0, total);
            let e = cut.end_ms.clamp(s, total);
            if s > cursor {
                clips.push(StudioVideoClip {
                    src_start_ms: cursor,
                    src_end_ms: s,
                    speed: 1.0,
                });
            }
            if cut.speed_factor > 0.01 && e > s {
                clips.push(StudioVideoClip {
                    src_start_ms: s,
                    src_end_ms: e,
                    speed: safe_clamp_f32(cut.speed_factor, 0.25, 8.0),
                });
            }
            cursor = cursor.max(e);
        }
        if cursor < total {
            clips.push(StudioVideoClip {
                src_start_ms: cursor,
                src_end_ms: total,
                speed: 1.0,
            });
        }
        if clips.is_empty() {
            clips.push(StudioVideoClip {
                src_start_ms: 0,
                src_end_ms: total,
                speed: 1.0,
            });
        }
        clips
    }

    /// 计算剪辑与变速后的成片总时长（毫秒）。
    pub fn total_kept_duration_ms(clips: &[StudioVideoClip]) -> i64 {
        clips.iter().map(StudioVideoClip::kept_duration_ms).sum::<i64>().max(1)
    }

    /// 将成片时间戳 `kept_ms` 映射回原始源视频时间戳 `src_ms`。
    pub fn map_kept_to_source_ms(clips: &[StudioVideoClip], kept_ms: i64) -> i64 {
        if clips.is_empty() {
            return kept_ms.max(0);
        }
        let mut remaining = kept_ms.max(0);
        for clip in clips {
            let dur = clip.kept_duration_ms();
            if remaining <= dur {
                let speed = safe_clamp_f32(clip.speed, 0.25, 8.0) as f64;
                let offset = ((remaining as f64) * speed).round() as i64;
                return (clip.src_start_ms + offset).clamp(clip.src_start_ms, clip.src_end_ms);
            }
            remaining -= dur;
        }
        clips.last().map_or(0, |c| c.src_end_ms)
    }

    /// 将原始源视频时间戳 `src_ms` 映射至成片有效时间戳 `kept_ms`（若落在已删除片段返回 `None`）。
    pub fn map_source_to_kept_ms(clips: &[StudioVideoClip], src_ms: i64) -> Option<i64> {
        if clips.is_empty() {
            return Some(src_ms.max(0));
        }
        let mut acc_kept = 0_i64;
        for clip in clips {
            if src_ms >= clip.src_start_ms && src_ms <= clip.src_end_ms {
                let speed = safe_clamp_f32(clip.speed, 0.25, 8.0) as f64;
                let local = (((src_ms - clip.src_start_ms) as f64) / speed).round() as i64;
                return Some(acc_kept + local.clamp(0, clip.kept_duration_ms()));
            }
            acc_kept += clip.kept_duration_ms();
        }
        None
    }

    /// 查询指定成片有效时间戳 `kept_ms` 所在片段的倍速因子（用于音频播放速率同步）。
    pub fn active_clip_speed_at_kept_ms(clips: &[StudioVideoClip], kept_ms: i64) -> f32 {
        if clips.is_empty() {
            return 1.0;
        }
        let mut remaining = kept_ms.max(0);
        for clip in clips {
            let dur = clip.kept_duration_ms();
            if remaining <= dur {
                return safe_clamp_f32(clip.speed, 0.25, 8.0);
            }
            remaining -= dur;
        }
        clips
            .last()
            .map_or(1.0, |c| safe_clamp_f32(c.speed, 0.25, 8.0))
    }

    /// 多目标磁性吸附（与 `main:StudioPreviewWindowInput.cpp` 等价）：
    /// 在 `anchors` 中寻找距 `target_ms` 最近且 `<= threshold_ms` 的吸附锚点。
    pub fn snap_kept_time_ms(
        target_ms: i64,
        anchors: &[i64],
        threshold_ms: i64,
    ) -> Option<i64> {
        let th = threshold_ms.max(0);
        let mut best: Option<(i64, i64)> = None;
        for &anchor in anchors {
            let d = (target_ms - anchor).abs();
            if d <= th && best.is_none_or(|(bd, _)| d < bd) {
                best = Some((d, anchor));
            }
        }
        best.map(|(_, a)| a)
    }

    /// 动态按出场时间重排自动步骤徽章 (`1, 2, 3...`)，跳过用户自定义文案的步骤标注。
    pub fn resequence_auto_step_badges(annotations: &mut [StudioAnnotationItem]) {
        let mut indices: Vec<usize> = annotations
            .iter()
            .enumerate()
            .filter(|(_, a)| {
                a.enabled && a.kind == StudioAnnotationKind::StepBadge && !a.custom_step_text
            })
            .map(|(i, _)| i)
            .collect();
        indices.sort_by_key(|&i| (annotations[i].start_ms, i));
        for (seq, idx) in indices.into_iter().enumerate() {
            annotations[idx].text = (seq + 1).to_string();
        }
    }

    /// 根据焦点垂直归一化位置判定 4 档防顶部裁切等级，并计算修正后的安全垂直中心 `center_y`。
    pub fn resolve_anti_top_crop_center_y(
        focus_y: f32,
        src_h: f32,
        zoom: f32,
    ) -> (AntiTopCropTier, f32) {
        resolve_anti_top_crop_center_y(focus_y, src_h, zoom)
    }

/// 基于点击事件与打字焦点聚类自动生成平滑缩放关键帧段（支持 `typing_auto_zoom` + 4 档防顶部裁切）。
pub fn build_auto_zoom_segments(
    timeline: &StudioTimelineData,
    default_zoom: f32,
    sensitivity: f32,
) -> Vec<StudioZoomSegment> {
    Self::build_auto_zoom_segments_with_options(
        timeline,
        default_zoom,
        !timeline.focus_events.is_empty(),
        sensitivity,
    )
}

/// 基于点击事件与可选 `focus_events`（打字自动运镜）聚类生成平滑缩放关键帧段，并施加 4 档防顶部裁切修正。
pub fn build_auto_zoom_segments_with_options(
    timeline: &StudioTimelineData,
    default_zoom: f32,
    include_typing_focus: bool,
    sensitivity: f32,
) -> Vec<StudioZoomSegment> {
    #[derive(Clone, Copy)]
    struct RawAnchor {
        pts_ms: i64,
        x: f32,
        y: f32,
        is_typing: bool,
    }

    let clamped_zoom = safe_clamp_f32(default_zoom, 1.0, 2.8);
    let sens = safe_clamp_f32(sensitivity, 0.0, 1.0);
    let sw = timeline.source_width.max(2) as f32;
    let sh = timeline.source_height.max(2) as f32;
    let max_focus_pts = if include_typing_focus {
        timeline.focus_events.iter().map(|f| f.pts_ms).max().unwrap_or(0)
    } else {
        0
    };
    let max_click_pts = timeline.click_events.iter().map(|c| c.pts_ms).max().unwrap_or(0);
    let dur_ms = timeline
        .duration_ms
        .max(max_click_pts + 1400)
        .max(max_focus_pts + 1400)
        .max(1);
    if clamped_zoom <= 1.02 {
        return Vec::new();
    }

    let mut anchors: Vec<RawAnchor> = Vec::with_capacity(
        timeline.click_events.len()
            + if include_typing_focus {
                timeline.focus_events.len()
            } else {
                0
            },
    );
    for clk in &timeline.click_events {
        anchors.push(RawAnchor {
            pts_ms: clk.pts_ms,
            x: safe_clamp_f32(clk.x, 0.0, sw),
            y: safe_clamp_f32(clk.y, 0.0, sh),
            is_typing: false,
        });
    }
    if include_typing_focus {
        for foc in &timeline.focus_events {
            anchors.push(RawAnchor {
                pts_ms: foc.pts_ms,
                x: safe_clamp_f32(foc.x, 0.0, sw),
                y: safe_clamp_f32(foc.y, 0.0, sh),
                is_typing: true,
            });
        }
    }
    if anchors.is_empty() {
        return Vec::new();
    }
    anchors.sort_by_key(|a| a.pts_ms);

    let merge_gap_ms = (2200.0 - 900.0 * sens).round() as i64;
    let hold_ms = (1500.0 + 700.0 * (1.0 - sens)).round() as i64;
    let lead_in_ms = (220.0 + 30.0 * (1.0 - sens)).round() as i64;

    let mut segments: Vec<StudioZoomSegment> = Vec::new();
    for anc in anchors {
        let start = (anc.pts_ms - lead_in_ms).clamp(0, dur_ms);
        let end = (anc.pts_ms + hold_ms).clamp(start + 1, dur_ms);
        if let Some(last) = segments.last_mut() {
            let dist = (anc.x - last.focus_x).hypot(anc.y - last.focus_y);
            let same_zone = dist < sw * 0.28 && (anc.y - last.focus_y).abs() < sh * 0.26;
            if start <= last.end_ms + merge_gap_ms && same_zone {
                last.end_ms = last.end_ms.max(end);
                if anc.is_typing {
                    // 打字焦点高权重吸附，避免旧点击偏置把输入框拖出视口
                    last.focus_x = last.focus_x * 0.25 + anc.x * 0.75;
                    last.focus_y = last.focus_y * 0.25 + anc.y * 0.75;
                } else {
                    last.focus_x = (last.focus_x + anc.x) * 0.5;
                    last.focus_y = (last.focus_y + anc.y) * 0.5;
                }
                continue;
            }
        }
        segments.push(StudioZoomSegment {
            start_ms: start,
            end_ms: end,
            focus_x: anc.x,
            focus_y: anc.y,
            target_zoom: clamped_zoom,
            enabled: true,
            manual_inserted: false,
        });
    }

    // 应用 4 档防顶部裁切修正（保留原始 x，垂直中心按 4 档防护校正）
    for seg in &mut segments {
        let (_, safe_cy) = resolve_anti_top_crop_center_y(seg.focus_y, sh, seg.target_zoom);
        seg.focus_y = safe_cy;
    }
    segments
}

/// 格式化毫秒为标准 SRT 时间码 (`HH:MM:SS,mmm`)。
pub fn format_srt_timestamp(ms: i64) -> String {
    let clamped = ms.max(0);
    let hours = clamped / 3_600_000;
    let mins = (clamped % 3_600_000) / 60_000;
    let secs = (clamped % 60_000) / 1_000;
    let millis = clamped % 1_000;
    format!("{hours:02}:{mins:02}:{secs:02},{millis:03}")
}

/// 将源时间轴字幕按 `cut_segments` 裁剪与变速映射到成片时间轴，并生成标准 `.srt` 文本。
pub fn format_srt_content(
    captions: &[StudioCaptionSegment],
    cuts: &[StudioCutSegment],
) -> String {
    let max_cap_end = captions.iter().map(|c| c.end_ms).max().unwrap_or(0);
    let max_cut_end = cuts.iter().map(|c| c.end_ms + 1000).max().unwrap_or(0);
    let total_ms = max_cap_end.max(max_cut_end).max(1);
    let temp_tl = StudioTimelineData {
        duration_ms: total_ms,
        cut_segments: cuts.to_vec(),
        ..Default::default()
    };
    let clips = Self::build_effective_video_clips(&temp_tl);

    let mut out = String::new();
    let mut seq = 1usize;
    for seg in captions {
        if seg.text.trim().is_empty() || seg.end_ms <= seg.start_ms {
            continue;
        }
        let mut min_kept: Option<i64> = None;
        let mut max_kept: Option<i64> = None;
        for clip in &clips {
            let ov_s = seg.start_ms.max(clip.src_start_ms);
            let ov_e = seg.end_ms.min(clip.src_end_ms);
            if ov_e > ov_s
                && let (Some(ks), Some(ke)) = (
                    Self::map_source_to_kept_ms(&clips, ov_s),
                    Self::map_source_to_kept_ms(&clips, ov_e),
                )
            {
                min_kept = Some(min_kept.map_or(ks, |m| m.min(ks)));
                max_kept = Some(max_kept.map_or(ke, |m| m.max(ke)));
            }
        }
        let (Some(mapped_start), Some(mapped_end)) = (min_kept, max_kept) else {
            continue;
        };
        // 完全落在被剪除片段内或有效时长不足 80ms 的字幕自动剥离
        if mapped_end <= mapped_start + 80 {
            continue;
        }
        out.push_str(&format!(
            "{seq}\r\n{} --> {}\r\n{}\r\n\r\n",
            Self::format_srt_timestamp(mapped_start),
            Self::format_srt_timestamp(mapped_end),
            seg.text.trim()
        ));
        seq += 1;
    }
    out
}

/// 写出带 UTF-8 BOM 的时间轴裁剪对齐 `.srt` 侧车文件（原位原子落盘）。
pub fn export_srt_file(
    srt_path: &std::path::Path,
    captions: &[StudioCaptionSegment],
    cuts: &[StudioCutSegment],
) -> bool {
    if srt_path.as_os_str().is_empty() || captions.is_empty() {
        return false;
    }
    let content = Self::format_srt_content(captions, cuts);
    if content.is_empty() {
        return false;
    }
    if let Some(parent) = srt_path.parent()
        && !parent.as_os_str().is_empty()
    {
        let _ = std::fs::create_dir_all(parent);
    }
    let mut bytes = Vec::with_capacity(3 + content.len());
    bytes.extend_from_slice(&[0xEF, 0xBB, 0xBF]);
    bytes.extend_from_slice(content.as_bytes());
    let tmp = srt_path.with_extension("srt.tmp");
    if std::fs::write(&tmp, &bytes).is_err() {
        return false;
    }
    if std::fs::rename(&tmp, srt_path).is_err() {
        let _ = std::fs::remove_file(&tmp);
        return std::fs::write(srt_path, &bytes).is_ok();
    }
    true
}

/// 离线语音活动检测（VAD）：基于音频 PCM RMS 能量包络切分语音活跃时间窗 `(start_ms, end_ms)`。
/// 仅用于真实 ASR 切段，严禁向时间轴插入 `[Voice #N]` 等假占位字幕文案。
pub fn detect_voice_activity_windows_from_audio(
    samples_f32: &[f32],
    sample_rate: u32,
    channels: u16,
    duration_ms: i64,
) -> Vec<(i64, i64)> {
    let ch = (channels as usize).max(1);
    let sr = sample_rate.max(8_000) as usize;
    let total_frames = samples_f32.len() / ch;
    if total_frames == 0 || duration_ms <= 0 {
        return Vec::new();
    }
    // 按 50ms 能量窗计算 RMS
    let win_frames = (sr / 20).max(1);
    let mut peaks = Vec::new();
    let mut cursor = 0usize;
    while cursor < total_frames {
        let end = (cursor + win_frames).min(total_frames);
        let mut sum_sq = 0.0f64;
        let mut count = 0usize;
        for f in cursor..end {
            for c in 0..ch {
                let s = samples_f32[f * ch + c] as f64;
                if s.is_finite() {
                    sum_sq += s * s;
                    count += 1;
                }
            }
        }
        let rms = if count > 0 {
            (sum_sq / (count as f64)).sqrt() as f32
        } else {
            0.0
        };
        peaks.push(rms.clamp(0.0, 1.0));
        cursor = end;
    }
    Self::detect_voice_activity_windows_from_peaks(&peaks, duration_ms)
}

/// 基于波形能量包络切分离线语音活动时间窗 `(start_ms, end_ms)`（纯静音返回空向量，绝不伪造字幕）。
pub fn detect_voice_activity_windows_from_peaks(
    peaks: &[f32],
    duration_ms: i64,
) -> Vec<(i64, i64)> {
    if peaks.is_empty() || duration_ms <= 180 {
        return Vec::new();
    }
    let bucket_ms = (duration_ms as f64) / (peaks.len() as f64);
    let active_threshold = 0.035f32;
    let merge_gap_ms = 350i64;
    let min_seg_ms = 180i64;
    let max_seg_ms = 4_500i64;

    let mut raw_ranges: Vec<(i64, i64)> = Vec::new();
    let mut cur_start: Option<i64> = None;
    for (idx, &p) in peaks.iter().enumerate() {
        let s_ms = ((idx as f64) * bucket_ms).round() as i64;
        let e_ms = (((idx + 1) as f64) * bucket_ms).round() as i64;
        if p.is_finite() && p >= active_threshold {
            if let Some(last) = raw_ranges.last_mut()
                && cur_start.is_none()
                && s_ms - last.1 <= merge_gap_ms
            {
                cur_start = Some(last.0);
                raw_ranges.pop();
            } else if cur_start.is_none() {
                cur_start = Some(s_ms);
            }
        } else if let Some(st) = cur_start.take() {
            let prev_end = s_ms.max(st);
            if prev_end - st >= min_seg_ms {
                raw_ranges.push((st, prev_end));
            }
        }
        if idx + 1 == peaks.len()
            && let Some(st) = cur_start.take()
            && e_ms - st >= min_seg_ms
        {
            raw_ranges.push((st, e_ms));
        }
    }

    let mut out = Vec::new();
    for (st, en) in raw_ranges {
        let mut s = st;
        while s < en {
            let seg_end = (s + max_seg_ms).min(en);
            if seg_end - s >= min_seg_ms {
                out.push((s, seg_end));
            }
            s = seg_end;
        }
    }
    out
}

    /// 基于全片波形桶分布自动识别三类声学场景（风扇底噪 / 重度压限背景音乐 / 抑扬顿挫人声讲解），
    /// 生成雕刻山峦波形包络参数（1:1 对齐 `v1.7.25` `StudioTimelineAnalyzer::AnalyzeWaveformProfile`）。
    pub fn analyze_waveform_profile(peaks: &[f32]) -> StudioWaveformEnvelopeConfig {
        let mut cfg = StudioWaveformEnvelopeConfig::default();
        if peaks.is_empty() {
            return cfg;
        }
        let mut active: Vec<f32> = Vec::with_capacity(peaks.len());
        for &raw in peaks {
            if raw.is_finite() {
                let v = raw.clamp(0.0, 1.0);
                if v >= 0.014 {
                    active.push(v);
                }
            }
        }
        if active.is_empty() {
            return cfg;
        }
        active.sort_by(|a, b| a.total_cmp(b));
        let n = active.len();
        let idx12 = (((n - 1) as f64) * 0.12).floor() as usize;
        let idx98 = (((n - 1) as f64) * 0.98).floor() as usize;
        let act_p12 = active[idx12.min(n - 1)];
        let act_p98 = active[idx98.min(n - 1)];
        if act_p98 < 0.014 {
            return cfg;
        }

        cfg.has_audio = true;
        // 情况 1：全程微弱恒定风扇/电流底噪（峰值低且动态极窄）
        if act_p98 < 0.115 && (act_p98 - act_p12) < 0.022 {
            cfg.noise_floor = act_p12 * 0.88;
            cfg.active_pedestal = cfg.noise_floor;
            cfg.reference_peak = (act_p98 * 5.0).max(0.38);
            cfg.gamma = 1.15;
            return cfg;
        }
        // 情况 2：重度压限背景音乐（高基底且峰值比紧凑）
        if act_p12 > 0.13 && act_p12 / act_p98.max(0.05) > 0.40 {
            cfg.noise_floor = 0.012;
            cfg.active_pedestal = act_p12 * 0.80;
            cfg.reference_peak = act_p98.max(cfg.active_pedestal + 0.10);
            cfg.gamma = 1.35;
            return cfg;
        }
        // 情况 3：抑扬顿挫人声讲解 / 常规混合音轨
        cfg.noise_floor = safe_clamp_f32(act_p12 * 0.55, 0.008, (act_p98 * 0.24).max(0.008));
        cfg.active_pedestal = cfg.noise_floor;
        cfg.reference_peak = act_p98.max(cfg.noise_floor + 0.12);
        cfg.gamma = 0.92;
        cfg
    }

    /// 采样指定源时间区间 `[start_ms, end_ms]` 的雕刻波形单列 `(body_rms, peak_crest)`，范围 `[0.0, 1.0]`。
    pub fn sample_sculpted_waveform_column(
        peaks: &[f32],
        total_duration_ms: i64,
        start_ms: i64,
        end_ms: i64,
        profile: &StudioWaveformEnvelopeConfig,
    ) -> (f32, f32) {
        if !profile.has_audio || peaks.is_empty() || total_duration_ms <= 0 {
            return (0.0, 0.0);
        }
        let n = peaks.len();
        let dur_f = total_duration_ms as f64;
        let s_ratio = safe_clamp_f64((start_ms as f64) / dur_f, 0.0, 1.0);
        let e_ratio = safe_clamp_f64((end_ms.max(start_ms) as f64) / dur_f, s_ratio, 1.0);
        let i0 = ((s_ratio * (n as f64)).floor() as usize).min(n - 1);
        let end_idx = ((e_ratio * (n as f64)).floor() as usize).clamp(i0, n - 1);

        let mut max_val = 0.0f32;
        let mut sum_sq = 0.0f64;
        let mut count = 0usize;
        for &raw in &peaks[i0..=end_idx] {
            let v = if raw.is_finite() { raw.clamp(0.0, 1.0) } else { 0.0 };
            if v > max_val {
                max_val = v;
            }
            sum_sq += (v as f64) * (v as f64);
            count += 1;
        }
        if count == 0 || max_val <= profile.noise_floor + 0.004 {
            return (0.0, 0.0);
        }

        let rms_val = (sum_sq / (count as f64)).sqrt() as f32;
        let compressed_music = profile.active_pedestal > profile.noise_floor + 0.02;
        let span = (profile.reference_peak - profile.active_pedestal).max(0.10);

        let norm_body = safe_clamp_f32((rms_val - profile.active_pedestal) / span, 0.0, 1.0);
        let mut body = norm_body.powf(profile.gamma.max(0.3));
        if compressed_music {
            body = safe_clamp_f32(0.10 + 0.90 * body, 0.09, 1.0);
        }

        let norm_peak = safe_clamp_f32((max_val - profile.active_pedestal) / span, 0.0, 1.0);
        let mut cand_crest = norm_peak.powf((profile.gamma * 0.82).max(0.85));
        if compressed_music {
            cand_crest = safe_clamp_f32(0.16 + 0.84 * cand_crest, 0.14, 1.0);
        }
        let peak = cand_crest.min(body + 0.26).max(body).clamp(0.0, 1.0);
        (body.clamp(0.0, 1.0), peak)
    }

    /// 预计算整条时间轴在目标帧率下的平滑光标与弹簧摄像机轨迹（严格免疫 `#556` 极扁分辨率）。
    pub fn bake_evaluated_frames(
        timeline: &StudioTimelineData,
        config: &StudioRenderConfig,
        target_fps: u32,
    ) -> Vec<StudioEvaluatedFrame> {
        let safe_fps = target_fps.clamp(1, 120);
        let sw = timeline.source_width.max(2);
        let sh = timeline.source_height.max(2);
        let sw_f = sw as f32;
        let sh_f = sh as f32;
        let dur_ms = timeline.duration_ms.max(1);
        let frame_step_ms = (1000.0 / (safe_fps as f64)).max(1.0);
        let frame_count = ((dur_ms as f64) / frame_step_ms).ceil().max(1.0) as usize;
        let dt_sec = 1.0 / (safe_fps as f64);

        let pacing = safe_clamp_f32(config.zoom_pacing, 0.0, 1.0) as f64;
        let omega_in = 4.5 + 7.0 * pacing;
        let omega_out = omega_in * 0.78;

        let mut spring_zoom = CriticallyDampedSpring1D::new(omega_in);
        let mut spring_cx = CriticallyDampedSpring1D::new(omega_in);
        let mut spring_cy = CriticallyDampedSpring1D::new(omega_in);
        spring_zoom.reset(1.0, 0.0);
        spring_cx.reset((sw_f * 0.5) as f64, 0.0);
        spring_cy.reset((sh_f * 0.5) as f64, 0.0);

        let mut filter_x = OneEuroFilter1D::default();
        let mut filter_y = OneEuroFilter1D::default();

        let mut out = Vec::with_capacity(frame_count);
        for idx in 0..frame_count {
            let pts_ms = ((idx as f64) * frame_step_ms).round() as i64;
            let ts_sec = (pts_ms as f64) * 0.001;

            // 光标采样与 One-Euro 滤波
            let (raw_cx, raw_cy, cursor_kind) = sample_cursor_at(timeline, pts_ms, sw_f, sh_f);
            let (smooth_cx, smooth_cy) = if config.smooth_cursor_enabled {
                (
                    safe_clamp_f32(filter_x.filter(raw_cx as f64, ts_sec) as f32, 0.0, sw_f),
                    safe_clamp_f32(filter_y.filter(raw_cy as f64, ts_sec) as f32, 0.0, sh_f),
                )
            } else {
                (raw_cx, raw_cy)
            };

            // 自动缩放目标查询（含实时打字/点击焦点追踪 + 4 档防顶部裁切视口修正）
            let mut desired_zoom = 1.0_f64;
            let mut desired_cx = (sw_f * 0.5) as f64;
            let mut desired_cy = (sh_f * 0.5) as f64;
            let mut spotlight_alpha = 0.0_f32;

            if config.auto_zoom_enabled && config.zoom_mode != StudioZoomMode::None {
                for seg in &timeline.zoom_segments {
                    if seg.enabled && pts_ms >= seg.start_ms && pts_ms <= seg.end_ms {
                        let dz = safe_clamp_f32(seg.target_zoom, 1.0, 2.8);
                        desired_zoom = dz as f64;
                        let mut fx = safe_clamp_f32(seg.focus_x, 0.0, sw_f);
                        let mut fy = safe_clamp_f32(seg.focus_y, 0.0, sh_f);
                        if !seg.manual_inserted {
                            if let Some(foc) = timeline
                                .focus_events
                                .iter()
                                .filter(|f| f.pts_ms >= seg.start_ms && f.pts_ms <= pts_ms + 120)
                                .max_by_key(|f| f.pts_ms)
                            {
                                fx = safe_clamp_f32(foc.x, 0.0, sw_f);
                                fy = safe_clamp_f32(foc.y, 0.0, sh_f);
                            }
                            let (_, safe_cy) = Self::resolve_anti_top_crop_center_y(fy, sh_f, dz);
                            fy = safe_cy;
                        }
                        desired_cx = fx as f64;
                        desired_cy = fy as f64;
                        spotlight_alpha = safe_clamp_f32(config.focus_spotlight_dim, 0.0, 0.65);
                        break;
                    }
                }
            }

            if desired_zoom >= spring_zoom.pos {
                spring_zoom.omega = omega_in;
            } else {
                spring_zoom.omega = omega_out;
            }
            let z = safe_clamp_f32(spring_zoom.step(desired_zoom, dt_sec) as f32, 1.0, 3.0);
            let cx = spring_cx.step(desired_cx, dt_sec) as f32;
            let cy = spring_cy.step(desired_cy, dt_sec) as f32;

            let mut camera = resolve_safe_studio_crop_rect(sw, sh, cx, cy, z);
            if config.zoom_mode == StudioZoomMode::Motion3D && z > 1.05 {
                let norm_dx = safe_clamp_f32((cx - sw_f * 0.5) / (sw_f * 0.45).max(1.0), -1.0, 1.0);
                let norm_dy = safe_clamp_f32((cy - sh_f * 0.5) / (sh_f * 0.45).max(1.0), -1.0, 1.0);
                camera.tilt_yaw_deg = norm_dx * 6.0;
                camera.tilt_pitch_deg = -norm_dy * 4.5;
            }

            let active_caption = timeline
                .captions
                .iter()
                .find(|c| pts_ms >= c.start_ms && pts_ms <= c.end_ms)
                .map(|c| c.text.clone())
                .unwrap_or_default();

            out.push(StudioEvaluatedFrame {
                pts_ms,
                source_width: sw_f,
                source_height: sh_f,
                camera,
                smooth_cursor_x: smooth_cx,
                smooth_cursor_y: smooth_cy,
                cursor_kind,
                spotlight_alpha,
                active_caption,
            });
        }
        out
    }
}

fn sample_cursor_at(
    timeline: &StudioTimelineData,
    pts_ms: i64,
    sw: f32,
    sh: f32,
) -> (f32, f32, StudioCursorKind) {
    if timeline.cursor_samples.is_empty() {
        return (sw * 0.5, sh * 0.5, StudioCursorKind::Arrow);
    }
    let idx = timeline
        .cursor_samples
        .partition_point(|s| s.pts_ms <= pts_ms);
    if idx == 0 {
        let s = timeline.cursor_samples[0];
        return (
            safe_clamp_f32(s.x, 0.0, sw),
            safe_clamp_f32(s.y, 0.0, sh),
            s.kind,
        );
    }
    if idx >= timeline.cursor_samples.len() {
        let s = *timeline.cursor_samples.last().unwrap();
        return (
            safe_clamp_f32(s.x, 0.0, sw),
            safe_clamp_f32(s.y, 0.0, sh),
            s.kind,
        );
    }
    let a = timeline.cursor_samples[idx - 1];
    let b = timeline.cursor_samples[idx];
    let span = (b.pts_ms - a.pts_ms).max(1) as f32;
    let alpha = safe_clamp_f32(((pts_ms - a.pts_ms) as f32) / span, 0.0, 1.0);
    (
        safe_clamp_f32(a.x + (b.x - a.x) * alpha, 0.0, sw),
        safe_clamp_f32(a.y + (b.y - a.y) * alpha, 0.0, sh),
        a.kind,
    )
}

/// 纯 Rust 演播室单帧安全合成（背景套壳 + 视口裁剪缩放 + 标注框渲染，严格免疫 `#556` 极扁分辨率）。
pub fn compose_studio_frame_safe(
    raw_frame: &ImageBuf,
    eval: &StudioEvaluatedFrame,
    config: &StudioRenderConfig,
    target_w: u32,
    target_h: u32,
    annotations: &[StudioAnnotationItem],
) -> Option<ImageBuf> {
    let layout = resolve_safe_frame_shell_layout(target_w.max(2), target_h.max(2), config);
    // 1. 构建渐变背景底板
    let mut canvas = ImageBuf::new_zeroed(layout.canvas_w, layout.canvas_h, PixelFormat::Bgra8Straight)?;
    for y in 0..layout.canvas_h {
        let ty = (y as f32) / (layout.canvas_h.max(1) as f32);
        let row = canvas.row_mut(y);
        for x in 0..layout.canvas_w {
            let tx = (x as f32) / (layout.canvas_w.max(1) as f32);
            let b = (36.0 + 48.0 * (1.0 - ty) + 28.0 * tx).clamp(0.0, 255.0) as u8;
            let g = (28.0 + 38.0 * ty + 24.0 * (1.0 - tx)).clamp(0.0, 255.0) as u8;
            let r = (44.0 + 52.0 * tx + 22.0 * ty).clamp(0.0, 255.0) as u8;
            let off = (x as usize) * 4;
            row[off] = b;
            row[off + 1] = g;
            row[off + 2] = r;
            row[off + 3] = 255;
        }
    }

    // 2. 将裁剪后的源画面安全贴入内嵌画布（极扁如 394x64 或 40x24 零越界）
    let sw = raw_frame.width();
    let sh = raw_frame.height();
    let bpp = raw_frame.format().bytes_per_pixel();
    if sw == 0 || sh == 0 || (bpp != 3 && bpp != 4) {
        return Some(canvas);
    }
    let safe_cam = resolve_safe_studio_crop_rect(
        sw,
        sh,
        eval.camera.center_x,
        eval.camera.center_y,
        eval.camera.zoom.max(1.0),
    );
    for dy in 0..layout.inner_h {
        let sy_f = safe_cam.crop_y
            + ((dy as f32) + 0.5) * (safe_cam.crop_h / (layout.inner_h as f32));
        let sy = safe_clamp_i32(sy_f.floor() as i32, 0, (sh as i32).saturating_sub(1)) as u32;
        let src_row = raw_frame.row(sy);
        let dst_row = canvas.row_mut(layout.pad_y + dy);
        for dx in 0..layout.inner_w {
            let sx_f = safe_cam.crop_x
                + ((dx as f32) + 0.5) * (safe_cam.crop_w / (layout.inner_w as f32));
            let sx = safe_clamp_i32(sx_f.floor() as i32, 0, (sw as i32).saturating_sub(1)) as u32;
            let s_off = (sx as usize) * bpp;
            let d_off = ((layout.pad_x + dx) as usize) * 4;
            dst_row[d_off] = src_row[s_off];
            dst_row[d_off + 1] = src_row[s_off + 1];
            dst_row[d_off + 2] = src_row[s_off + 2];
            dst_row[d_off + 3] = 255;
        }
    }

    // 3. 叠加当前时间片内激活的标注框（使用防反转 safe_clamp 边界）
    for ann in annotations {
        if !ann.enabled || eval.pts_ms < ann.start_ms || eval.pts_ms > ann.end_ms {
            continue;
        }
        let (rx0, ry0, rx1, ry1) =
            resolve_safe_annotation_pixel_rect(ann, layout.inner_w, layout.inner_h);
        let x0 = (layout.pad_x as i32 + rx0) as u32;
        let y0 = (layout.pad_y as i32 + ry0) as u32;
        let x1 = (layout.pad_x as i32 + rx1) as u32;
        let y1 = (layout.pad_y as i32 + ry1) as u32;
        draw_rect_outline_bgra(&mut canvas, x0, y0, x1, y1, [68, 68, 239, 255]);
    }

    Some(canvas)
}

fn draw_rect_outline_bgra(
    canvas: &mut ImageBuf,
    x0: u32,
    y0: u32,
    x1: u32,
    y1: u32,
    bgra: [u8; 4],
) {
    let w = canvas.width();
    let h = canvas.height();
    if w == 0 || h == 0 || x0 >= w || y0 >= h {
        return;
    }
    let rx1 = x1.min(w - 1);
    let ry1 = y1.min(h - 1);
    for x in x0..=rx1 {
        let top = canvas.row_mut(y0);
        let off = (x as usize) * 4;
        top[off..off + 4].copy_from_slice(&bgra);
        let bot = canvas.row_mut(ry1);
        bot[off..off + 4].copy_from_slice(&bgra);
    }
    for y in y0..=ry1 {
        let row = canvas.row_mut(y);
        let off0 = (x0 as usize) * 4;
        let off1 = (rx1 as usize) * 4;
        row[off0..off0 + 4].copy_from_slice(&bgra);
        row[off1..off1 + 4].copy_from_slice(&bgra);
    }
}

/// 演播室导出预估成片体积（字节）：综合输出宽高、裁剪后有效时长 (`kept_duration_sec`)、
/// 帧率、3 档画质与全部 6 种导出格式（含 `GifWeChat <= 4.8MB` 微信硬预算护栏）。
pub fn estimate_export_size_bytes(
    out_w: u32,
    out_h: u32,
    kept_duration_sec: f64,
    opts: &StudioExportOptions,
) -> u64 {
    let dur = if kept_duration_sec.is_finite() {
        kept_duration_sec.max(0.1)
    } else {
        0.1
    };
    let pixels = (out_w.max(2) as f64) * (out_h.max(2) as f64);
    let res_scale = (pixels / (1920.0 * 1080.0)).clamp(0.10, 4.5);
    let fps = opts.fps.clamp(1, 60) as f64;
    let fps_scale = (fps / 30.0).clamp(0.25, 2.2);
    let quality_mult = match opts.quality {
        StudioExportQuality::High => 1.45,
        StudioExportQuality::Recommended => 1.0,
        StudioExportQuality::Compact => 0.62,
    };

    match opts.format {
        StudioExportFormat::Mp4H264 => {
            let base_mbps = (opts.base_bitrate_mbps.clamp(2, 60) as f64) * 0.65;
            let video_bps = base_mbps * 1_000_000.0 * res_scale.powf(0.72) * fps_scale.powf(0.55) * quality_mult;
            let audio_bps = 192_000.0;
            (((video_bps + audio_bps) / 8.0) * dur).round().max(32_768.0) as u64
        }
        StudioExportFormat::Mp4Hevc => {
            let base_mbps = (opts.base_bitrate_mbps.clamp(2, 60) as f64) * 0.48;
            let video_bps = base_mbps * 1_000_000.0 * res_scale.powf(0.72) * fps_scale.powf(0.55) * quality_mult;
            let audio_bps = 192_000.0;
            (((video_bps + audio_bps) / 8.0) * dur).round().max(24_576.0) as u64
        }
        StudioExportFormat::WebmVp9 => {
            let base_mbps = (opts.base_bitrate_mbps.clamp(2, 60) as f64) * 0.44;
            let video_bps = base_mbps * 1_000_000.0 * res_scale.powf(0.72) * fps_scale.powf(0.55) * quality_mult;
            let audio_bps = 128_000.0;
            (((video_bps + audio_bps) / 8.0) * dur).round().max(24_576.0) as u64
        }
        StudioExportFormat::GifWeChat => {
            // 微信聊天动图自动压缩至 <= 4.8 MiB 护栏内
            let bytes_per_frame = pixels * 0.14 * quality_mult;
            let raw = (bytes_per_frame * fps.min(18.0) * dur).round().max(16_384.0) as u64;
            raw.min(4_800_000)
        }
        StudioExportFormat::GifHd => {
            let bytes_per_frame = pixels * 0.24 * quality_mult;
            (bytes_per_frame * fps.min(24.0) * dur).round().max(32_768.0) as u64
        }
        StudioExportFormat::WebpAnimated => {
            let bytes_per_frame = pixels * 0.085 * quality_mult;
            (bytes_per_frame * fps.min(30.0) * dur).round().max(16_384.0) as u64
        }
    }
}

#[cfg(test)]
mod contract_tests {
    use super::*;

    #[test]
    fn kept_time_bidirectional_mapping_and_magnetic_snap_work() {
        let clips = vec![
            StudioVideoClip { src_start_ms: 0, src_end_ms: 2000, speed: 1.0 },
            StudioVideoClip { src_start_ms: 4000, src_end_ms: 8000, speed: 2.0 },
        ];
        assert_eq!(StudioTimelineAnalyzer::total_kept_duration_ms(&clips), 4000);
        assert_eq!(StudioTimelineAnalyzer::map_source_to_kept_ms(&clips, 1000), Some(1000));
        assert_eq!(StudioTimelineAnalyzer::map_source_to_kept_ms(&clips, 3000), None);
        assert_eq!(StudioTimelineAnalyzer::map_source_to_kept_ms(&clips, 6000), Some(3000));
        assert!((StudioTimelineAnalyzer::active_clip_speed_at_kept_ms(&clips, 2500) - 2.0).abs() < 0.01);
        assert_eq!(StudioTimelineAnalyzer::snap_kept_time_ms(1985, &[0, 2000, 4000], 80), Some(2000));
        assert_eq!(StudioTimelineAnalyzer::snap_kept_time_ms(1500, &[0, 2000, 4000], 80), None);
    }

    #[test]
    fn resequence_step_badges_and_export_size_estimator_react_to_all_params() {
        let mut anns = vec![
            StudioAnnotationItem { kind: StudioAnnotationKind::StepBadge, start_ms: 3000, end_ms: 4000, text: "9".into(), ..Default::default() },
            StudioAnnotationItem { kind: StudioAnnotationKind::StepBadge, start_ms: 1000, end_ms: 2000, text: "7".into(), ..Default::default() },
            StudioAnnotationItem { kind: StudioAnnotationKind::StepBadge, start_ms: 2000, end_ms: 3000, text: "A".into(), custom_step_text: true, ..Default::default() },
        ];
        StudioTimelineAnalyzer::resequence_auto_step_badges(&mut anns);
        assert_eq!(anns[1].text, "1");
        assert_eq!(anns[0].text, "2");
        assert_eq!(anns[2].text, "A");

        let opts_1080 = StudioExportOptions { format: StudioExportFormat::Mp4H264, fps: 30, quality: StudioExportQuality::Recommended, ..Default::default() };
        let opts_4k_60 = StudioExportOptions { format: StudioExportFormat::Mp4H264, fps: 60, quality: StudioExportQuality::High, ..Default::default() };
        let opts_wx = StudioExportOptions { format: StudioExportFormat::GifWeChat, fps: 18, quality: StudioExportQuality::High, ..Default::default() };
        let s1 = estimate_export_size_bytes(1920, 1080, 10.0, &opts_1080);
        let s2 = estimate_export_size_bytes(3840, 2160, 10.0, &opts_4k_60);
        let s_short = estimate_export_size_bytes(1920, 1080, 5.0, &opts_1080);
        let s_wx = estimate_export_size_bytes(800, 600, 60.0, &opts_wx);
        assert!(s2 > s1);
        assert!(s1 > s_short);
        assert!(s_wx <= 4_800_000);
    }

    #[test]
    fn build_auto_zoom_segments_generates_typing_segments_with_anti_top_crop() {
        let tl = StudioTimelineData {
            source_width: 1920,
            source_height: 1080,
            duration_ms: 6000,
            focus_events: vec![
                StudioFocusEvent { pts_ms: 500, x: 960.0, y: 70.0 },    // Tier 1: 极顶部标签/标题区
                StudioFocusEvent { pts_ms: 4500, x: 240.0, y: 200.0 },  // Tier 2: 顶部地址栏/搜索栏
            ],
            ..Default::default()
        };
        let segs = StudioTimelineAnalyzer::build_auto_zoom_segments_with_options(&tl, 2.0, true, 0.6);
        assert_eq!(segs.len(), 2, "typing_auto_zoom must emit segments for focus_events");

        // 2.0x 缩放时 view_h = 540, half_h = 270
        let (t1, cy1) = StudioTimelineAnalyzer::resolve_anti_top_crop_center_y(70.0, 1080.0, 2.0);
        assert_eq!(t1, AntiTopCropTier::TopBarLock);
        let crop1 = resolve_safe_studio_crop_rect(1920, 1080, segs[0].focus_x, cy1, 2.0);
        assert!((crop1.crop_y - 0.0).abs() < 1e-3, "Tier 1 top bar must never be cropped at top");

        let (t2, cy2) = StudioTimelineAnalyzer::resolve_anti_top_crop_center_y(200.0, 1080.0, 2.0);
        assert_eq!(t2, AntiTopCropTier::UpperToolbarGuard);
        let crop2 = resolve_safe_studio_crop_rect(1920, 1080, segs[1].focus_x, cy2, 2.0);
        assert!(crop2.crop_y <= 200.0 - 540.0 * 0.16 + 1.0, "Tier 2 must preserve top headroom");

        // 若关闭 typing_auto_zoom 且无 click_events，则不产生运镜段
        let no_typing =
            StudioTimelineAnalyzer::build_auto_zoom_segments_with_options(&tl, 2.0, false, 0.6);
        assert!(no_typing.is_empty());
    }

    #[test]
    fn export_srt_file_maps_cut_segments_and_audio_energy_segments() {
        let dir = std::env::temp_dir().join(format!("t3k_srt_unit_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let srt_path = dir.join("captions.srt");

        let captions = vec![
            StudioCaptionSegment { start_ms: 500, end_ms: 1800, text: "第一句字幕".to_string() },
            StudioCaptionSegment { start_ms: 2200, end_ms: 3600, text: "被剪除片段".to_string() },
            StudioCaptionSegment { start_ms: 4000, end_ms: 6000, text: "二倍速后续".to_string() },
        ];
        let cuts = vec![
            StudioCutSegment { start_ms: 2000, end_ms: 4000, speed_factor: 0.0, enabled: true },
            StudioCutSegment { start_ms: 4000, end_ms: 6000, speed_factor: 2.0, enabled: true },
        ];
        assert!(StudioTimelineAnalyzer::export_srt_file(&srt_path, &captions, &cuts));
        let raw = std::fs::read(&srt_path).unwrap();
        assert!(raw.starts_with(&[0xEF, 0xBB, 0xBF]), "SRT must contain UTF-8 BOM");
        let text = String::from_utf8_lossy(&raw[3..]);
        assert!(text.contains("第一句字幕"));
        assert!(!text.contains("被剪除片段"), "deleted cut captions must be stripped");
        assert!(text.contains("00:00:02,000 --> 00:00:03,000"), "2x speed cut must remap SRT timestamps");

        // 离线语音活动检测仅输出纯时间窗 (start_ms, end_ms)，严禁伪造 [Voice #N] 字幕文本
        let silent = vec![0.0f32; 48_000];
        assert!(
            StudioTimelineAnalyzer::detect_voice_activity_windows_from_audio(
                &silent, 48_000, 1, 1000
            )
            .is_empty()
        );
        let mut active = vec![0.0f32; 48_000 * 2];
        for s in &mut active[12_000..36_000] {
            *s = 0.25;
        }
        let windows = StudioTimelineAnalyzer::detect_voice_activity_windows_from_audio(
            &active, 48_000, 1, 2000,
        );
        assert_eq!(windows.len(), 1);
        assert!(windows[0].0 >= 200 && windows[0].1 <= 850);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn sculpted_waveform_profile_classifies_silence_fan_music_and_speech() {
        // 1. 纯静音
        let silent = vec![0.002f32; 512];
        let p_silent = StudioTimelineAnalyzer::analyze_waveform_profile(&silent);
        assert!(!p_silent.has_audio);
        assert_eq!(
            StudioTimelineAnalyzer::sample_sculpted_waveform_column(&silent, 10_000, 0, 1000, &p_silent),
            (0.0, 0.0)
        );

        // 2. 恒定微弱风扇底噪
        let fan: Vec<f32> = (0..512).map(|i| 0.055 + ((i % 5) as f32) * 0.001).collect();
        let p_fan = StudioTimelineAnalyzer::analyze_waveform_profile(&fan);
        assert!(p_fan.has_audio);
        assert!((p_fan.gamma - 1.15).abs() < 1e-4);
        let (fan_body, fan_peak) =
            StudioTimelineAnalyzer::sample_sculpted_waveform_column(&fan, 10_000, 1000, 1200, &p_fan);
        assert!(fan_body < 0.15 && fan_peak < 0.35, "fan noise must stay subdued, got ({fan_body}, {fan_peak})");

        // 3. 重度压限背景音乐
        let music: Vec<f32> = (0..512)
            .map(|i| 0.42 + 0.35 * ((i as f32) * 0.3).sin().abs())
            .collect();
        let p_music = StudioTimelineAnalyzer::analyze_waveform_profile(&music);
        assert!(p_music.has_audio);
        assert!((p_music.gamma - 1.35).abs() < 1e-4);
        assert!(p_music.active_pedestal > p_music.noise_floor + 0.02);

        // 4. 抑扬顿挫人声讲解（含明显静音气口）
        let mut speech = vec![0.003f32; 1024];
        for (i, slot) in speech.iter_mut().enumerate().take(360).skip(120) {
            let phase = (i as f32) * 0.17;
            *slot = 0.08 + 0.58 * phase.sin().abs();
        }
        let p_speech = StudioTimelineAnalyzer::analyze_waveform_profile(&speech);
        assert!(p_speech.has_audio);
        assert!((p_speech.gamma - 0.92).abs() < 1e-4);
        let (sil_b, sil_p) = StudioTimelineAnalyzer::sample_sculpted_waveform_column(
            &speech, 10_000, 5000, 6000, &p_speech,
        );
        assert_eq!((sil_b, sil_p), (0.0, 0.0), "quiet gap in speech must return pure zero");
        let (vox_b, vox_p) = StudioTimelineAnalyzer::sample_sculpted_waveform_column(
            &speech, 10_000, 1500, 2500, &p_speech,
        );
        assert!(vox_b > 0.25 && vox_p >= vox_b && vox_p <= 1.0);
    }
}

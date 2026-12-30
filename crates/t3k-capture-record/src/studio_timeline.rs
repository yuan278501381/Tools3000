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

    /// 基于点击事件聚类自动生成平滑缩放关键帧段（支持敏感度控制，保留极扁分辨率边界）。
    pub fn build_auto_zoom_segments(
        timeline: &StudioTimelineData,
        default_zoom: f32,
        sensitivity: f32,
    ) -> Vec<StudioZoomSegment> {
        let clamped_zoom = safe_clamp_f32(default_zoom, 1.0, 2.8);
        let sens = safe_clamp_f32(sensitivity, 0.0, 1.0);
        let sw = timeline.source_width.max(2) as f32;
        let sh = timeline.source_height.max(2) as f32;
        let dur_ms = timeline.duration_ms.max(1);
        if timeline.click_events.is_empty() || clamped_zoom <= 1.02 {
            return Vec::new();
        }

        let merge_gap_ms = (2200.0 - 900.0 * sens).round() as i64;
        let hold_ms = (1500.0 + 700.0 * (1.0 - sens)).round() as i64;
        let mut clicks = timeline.click_events.clone();
        clicks.sort_by_key(|c| c.pts_ms);

        let mut segments: Vec<StudioZoomSegment> = Vec::new();
        for clk in clicks {
            let fx = safe_clamp_f32(clk.x, 0.0, sw);
            let fy = safe_clamp_f32(clk.y, 0.0, sh);
            let start = (clk.pts_ms - 220).clamp(0, dur_ms);
            let end = (clk.pts_ms + hold_ms).clamp(start + 1, dur_ms);
            if let Some(last) = segments.last_mut()
                && start <= last.end_ms + merge_gap_ms
            {
                last.end_ms = last.end_ms.max(end);
                last.focus_x = (last.focus_x + fx) * 0.5;
                last.focus_y = (last.focus_y + fy) * 0.5;
                continue;
            }
            segments.push(StudioZoomSegment {
                start_ms: start,
                end_ms: end,
                focus_x: fx,
                focus_y: fy,
                target_zoom: clamped_zoom,
                enabled: true,
                manual_inserted: false,
            });
        }
        segments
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
        let omega = 4.5 + 7.0 * pacing;

        let mut spring_zoom = CriticallyDampedSpring1D::new(omega);
        let mut spring_cx = CriticallyDampedSpring1D::new(omega);
        let mut spring_cy = CriticallyDampedSpring1D::new(omega);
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

            // 自动缩放目标查询
            let mut desired_zoom = 1.0_f64;
            let mut desired_cx = (sw_f * 0.5) as f64;
            let mut desired_cy = (sh_f * 0.5) as f64;
            let mut spotlight_alpha = 0.0_f32;

            if config.auto_zoom_enabled && config.zoom_mode != StudioZoomMode::None {
                for seg in &timeline.zoom_segments {
                    if seg.enabled && pts_ms >= seg.start_ms && pts_ms <= seg.end_ms {
                        desired_zoom = safe_clamp_f32(seg.target_zoom, 1.0, 2.8) as f64;
                        desired_cx = safe_clamp_f32(seg.focus_x, 0.0, sw_f) as f64;
                        desired_cy = safe_clamp_f32(seg.focus_y, 0.0, sh_f) as f64;
                        spotlight_alpha = safe_clamp_f32(config.focus_spotlight_dim, 0.0, 0.65);
                        break;
                    }
                }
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
}

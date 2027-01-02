//! 鼠标聚光灯、点击水波纹与流光轨迹覆盖层 (`SpotlightOverlay`) 状态机与物理几何引擎。
//!
//! 关键工程红线：
//! 1. **FocusAssistAvoidance 物理避让**：全屏暗角模式强制缩减 `vw - 1, vh - 1` 打破 Windows
//!    `SHQueryUserNotificationState` 全屏独占判定，并兼容 FL 10_0 最大纹理上限 (8192px)；
//! 2. **空间滞回局部微视口 (`apply_spatial_hysteresis_viewport`)**：瞬态特效绝不建全屏窗，
//!    采用 64px 量化滞回包围盒消灭逐帧 `SetWindowPos` / `ResizeBuffers`；
//! 3. **`#554` 模态截屏期间屏蔽键盘活动回调防抢焦**：`capture_overlay_visible == true` 时，
//!    键盘活动事件与触发请求立即静默拦截，严禁唤起聚光灯、触发双击 Ctrl 或干扰截图覆盖层焦点。

use serde::{Deserialize, Serialize};
#[cfg(feature = "full")]
use t3k_graphics::palette::resolve_accent_color;
use t3k_system::{ColorF, RectF, RectI};

/// 全屏暗角默认最大 GPU 纹理边长上限（Feature Level 11_0+）。
pub const DEFAULT_MAX_TEXTURE_DIM: i32 = 16_384;
/// 老旧 Feature Level 10_0 显卡最大纹理边长上限。
pub const FL10_MAX_TEXTURE_DIM: i32 = 8_192;

/// 双击 Ctrl 状态机时间窗口常量（毫秒）。
pub const CTRL_DOUBLE_TAP_MIN_GAP_MS: u64 = 30;
pub const CTRL_DOUBLE_TAP_MAX_GAP_MS: u64 = 380;
pub const CTRL_FIRST_HOLD_MAX_MS: u64 = 280;
pub const CTRL_AUTO_REPEAT_ABORT_MS: u64 = 260;

/// 聚光灯渐入首帧起步不透明度与光孔向心收缩初始倍率增量：
/// - 首帧立即呈现清晰可辨的电影级暗角与光孔（杜绝 0.05 近透明隐形首帧），随后丝滑缓出至 1.0；
/// - 初始光孔缩放过冲约束在 1.45x（杜绝 3.2x 巨孔吞没整个视口导致暗角消失）。
pub const SPOTLIGHT_FADE_IN_INITIAL_ALPHA: f32 = 0.62;
pub const SPOTLIGHT_FADE_IN_MAX_SCALE_OVERSHOOT: f32 = 0.45;

/// Win32 虚拟键码常量镜像（跨平台测试零 Win32 依赖）。
pub const VK_ESCAPE_CODE: u32 = 0x1B;
pub const VK_CONTROL_CODE: u32 = 0x11;
pub const VK_LCONTROL_CODE: u32 = 0xA2;
pub const VK_RCONTROL_CODE: u32 = 0xA3;
pub const VK_OEM_PLUS_CODE: u32 = 0xBB;
pub const VK_ADD_CODE: u32 = 0x6B;
pub const VK_OEM_MINUS_CODE: u32 = 0xBD;
pub const VK_SUBTRACT_CODE: u32 = 0x6D;
pub const VK_NUMPAD0_CODE: u32 = 0x60;

/// 聚光灯持久化配置（与 `/spotlight/*` 1:1 对齐）。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SpotlightSettings {
    pub enabled: bool,
    pub trigger_double_ctrl: bool,
    pub trigger_hotkey: String,
    pub trigger_shake_mouse: bool,
    pub auto_bypass_fullscreen: bool,
    pub spotlight_color: String,
    pub spotlight_size: i32,
    pub animation_duration_ms: i32,
    pub hold_duration_ms: i32,
    pub shake_threshold: i32,
    pub shake_min_distance: i32,
    pub spotlight_anim_style: String,
    pub double_ctrl_mode: String,
    pub zoom_level: f32,
    pub zoom_follow_cursor: bool,
    pub zoom_wheel_adjust: bool,
    pub click_ripple_enabled: bool,
    pub mouse_trail_enabled: bool,
    pub click_ripple_style: String,
    pub mouse_trail_style: String,
    pub mouse_trail_color_mode: String,
    pub left_click_color: String,
    pub right_click_color: String,
    pub middle_click_color: String,
}

impl Default for SpotlightSettings {
    fn default() -> Self {
        Self {
            enabled: true,
            trigger_double_ctrl: true,
            trigger_hotkey: "Double+Ctrl".to_string(),
            trigger_shake_mouse: false,
            auto_bypass_fullscreen: true,
            spotlight_color: "auto".to_string(),
            spotlight_size: 300,
            animation_duration_ms: 1000,
            hold_duration_ms: 0,
            shake_threshold: 4,
            shake_min_distance: 400,
            spotlight_anim_style: "inward_gravity".to_string(),
            double_ctrl_mode: "spotlight".to_string(),
            zoom_level: 2.0,
            zoom_follow_cursor: true,
            zoom_wheel_adjust: true,
            click_ripple_enabled: false,
            mouse_trail_enabled: false,
            click_ripple_style: "sparkle_burst".to_string(),
            mouse_trail_style: "sonar_pulses".to_string(),
            mouse_trail_color_mode: "rainbow".to_string(),
            left_click_color: "auto".to_string(),
            right_click_color: "#fb7185".to_string(),
            middle_click_color: "#fbbf24".to_string(),
        }
    }
}

/// 视口几何边界（兼容多屏负坐标原点）。
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ViewportBounds {
    pub x: i32,
    pub y: i32,
    pub width: i32,
    pub height: i32,
    pub is_fullscreen: bool,
}

impl ViewportBounds {
    pub const fn is_valid(&self) -> bool {
        self.width > 0 && self.height > 0
    }

    pub const fn right(&self) -> i32 {
        self.x.saturating_add(self.width)
    }

    pub const fn bottom(&self) -> i32 {
        self.y.saturating_add(self.height)
    }
}

/// 全屏聚光灯 4-Rect 裁剪几何分解结果（仅 `center_box` 走径向渐变，其余 4 条外带纯色快填）。
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct FourRectClipLayout {
    pub center_box: RectF,
    pub outer_strips: [RectF; 4],
    pub outer_strip_count: usize,
}

/// 聚光灯主动画状态机阶段。
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SpotlightAnimState {
    #[default]
    Idle,
    FadeIn,
    Holding,
    FadeOut,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CtrlDoubleTapState {
    Idle,
    FirstPressed,
    WaitingSecond,
}

/// 键盘活动事件处理决策结果。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SpotlightKeyboardOutcome {
    Ignored,
    /// `#554`：模态截屏激活期间强制静默屏蔽键盘活动回调，杜绝误触发与焦点抢夺。
    SuppressedForCaptureModal,
    TriggerRequested,
    DismissRequested,
    HideNowRequested,
    ZoomStepDeltaMilli(i32),
    ZoomResetRequested,
}

/// 鼠标轨迹粒子种类。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TrailParticleKind {
    OrbMain,
    OrbSub,
    Sparklet,
    RibbonNode,
    SonarRing,
    CometDot,
    QuantumOrb,
    TeslaBolt,
    InkStroke,
    GridRuler,
    DewBubble,
}

#[derive(Debug, Clone, PartialEq)]
pub struct ClickRipple {
    pub x: i32,
    pub y: i32,
    pub start_ms: u64,
    pub max_radius: f32,
    pub duration_ms: f32,
}

#[derive(Debug, Clone, PartialEq)]
pub struct TrailParticle {
    pub x: i32,
    pub y: i32,
    pub time_ms: u64,
    pub kind: TrailParticleKind,
    pub size: f32,
    pub duration_ms: f32,
}

/// 强制 `vw - 1, vh - 1` 物理尺寸缩减以打破 Windows 专注助手全屏独占判定。
///
/// 若多 4K 跨屏超出 `max_texture_dim`（如老显卡 FeatureLevel 10_0 为 `8192`），
/// 则优雅回落至光标所在的最近单块显示器并同样执行 `(mw - 1, mh - 1)` 避让。
pub fn compute_fullscreen_avoidance_bounds(
    virtual_desktop: RectI,
    nearest_monitor: RectI,
    max_texture_dim: i32,
) -> ViewportBounds {
    let safe_max_tex = max_texture_dim.max(256);
    let raw_vw = virtual_desktop.width().max(2);
    let raw_vh = virtual_desktop.height().max(2);
    let avoid_w = (raw_vw - 1).max(1);
    let avoid_h = (raw_vh - 1).max(1);

    if avoid_w > safe_max_tex || avoid_h > safe_max_tex {
        let mw = (nearest_monitor.width().max(2) - 1).clamp(1, safe_max_tex);
        let mh = (nearest_monitor.height().max(2) - 1).clamp(1, safe_max_tex);
        return ViewportBounds {
            x: nearest_monitor.left,
            y: nearest_monitor.top,
            width: mw,
            height: mh,
            is_fullscreen: true,
        };
    }

    ViewportBounds {
        x: virtual_desktop.left,
        y: virtual_desktop.top,
        width: avoid_w,
        height: avoid_h,
        is_fullscreen: true,
    }
}

/// 空间滞回局部视口计算纯算法：内容未越出已有滞回视口时 0 移动、0 表面重建。
#[allow(clippy::too_many_arguments)]
pub fn apply_spatial_hysteresis_viewport(
    current_sticky: ViewportBounds,
    content_min_x: i32,
    content_min_y: i32,
    content_max_x: i32,
    content_max_y: i32,
    safe_bounds: RectI,
    lookahead_margin_px: i32,
    min_dim_px: i32,
    quantize_px: i32,
) -> ViewportBounds {
    let safe_w = safe_bounds.width().max(1);
    let safe_h = safe_bounds.height().max(1);
    let req_w = (content_max_x - content_min_x).max(1);
    let req_h = (content_max_y - content_min_y).max(1);

    if current_sticky.is_valid()
        && !current_sticky.is_fullscreen
        && content_min_x >= current_sticky.x
        && content_min_y >= current_sticky.y
        && content_max_x <= current_sticky.right()
        && content_max_y <= current_sticky.bottom()
        && current_sticky.x >= safe_bounds.left
        && current_sticky.y >= safe_bounds.top
        && current_sticky.right() <= safe_bounds.right
        && current_sticky.bottom() <= safe_bounds.bottom
    {
        return current_sticky;
    }

    let step = quantize_px.max(16);
    let desired_w = req_w + lookahead_margin_px.max(0) * 2;
    let desired_h = req_h + lookahead_margin_px.max(0) * 2;
    let new_w = (((desired_w + step - 1) / step) * step)
        .max(min_dim_px)
        .min(safe_w);
    let new_h = (((desired_h + step - 1) / step) * step)
        .max(min_dim_px)
        .min(safe_h);

    let cx = (content_min_x + content_max_x) / 2;
    let cy = (content_min_y + content_max_y) / 2;
    let max_x = (safe_bounds.right - new_w).max(safe_bounds.left);
    let max_y = (safe_bounds.bottom - new_h).max(safe_bounds.top);
    let new_x = (cx - new_w / 2).clamp(safe_bounds.left, max_x);
    let new_y = (cy - new_h / 2).clamp(safe_bounds.top, max_y);

    ViewportBounds {
        x: new_x,
        y: new_y,
        width: new_w,
        height: new_h,
        is_fullscreen: false,
    }
}

/// 全屏聚光灯 4-Rect 裁剪几何分解纯算法。
pub fn compute_four_rect_clip_geometry(
    surface_w: f32,
    surface_h: f32,
    center_x: f32,
    center_y: f32,
    outer_radius: f32,
) -> FourRectClipLayout {
    let mut layout = FourRectClipLayout::default();
    if surface_w <= 0.0 || surface_h <= 0.0 {
        return layout;
    }
    let pad_r = outer_radius.max(1.0).ceil() + 2.0;
    let cl_l = (center_x - pad_r).clamp(0.0, surface_w);
    let cl_t = (center_y - pad_r).clamp(0.0, surface_h);
    let cl_r = (center_x + pad_r).clamp(0.0, surface_w);
    let cl_b = (center_y + pad_r).clamp(0.0, surface_h);

    layout.center_box = RectF::new(cl_l, cl_t, cl_r, cl_b);
    let mut count = 0usize;
    if cl_t > 0.0 {
        layout.outer_strips[count] = RectF::new(0.0, 0.0, surface_w, cl_t);
        count += 1;
    }
    if cl_b < surface_h {
        layout.outer_strips[count] = RectF::new(0.0, cl_b, surface_w, surface_h);
        count += 1;
    }
    if cl_l > 0.0 && cl_b > cl_t {
        layout.outer_strips[count] = RectF::new(0.0, cl_t, cl_l, cl_b);
        count += 1;
    }
    if cl_r < surface_w && cl_b > cl_t {
        layout.outer_strips[count] = RectF::new(cl_r, cl_t, surface_w, cl_b);
        count += 1;
    }
    layout.outer_strip_count = count;
    layout
}

/// HSL (`h` 0..360, `s`/`l` 0..1) -> `ColorF`。
pub fn hsl_to_rgb(mut h: f32, s: f32, l: f32, alpha: f32) -> ColorF {
    while h < 0.0 {
        h += 360.0;
    }
    while h >= 360.0 {
        h -= 360.0;
    }
    let c = (1.0 - (2.0 * l - 1.0).abs()) * s;
    let x = c * (1.0 - ((h / 60.0) % 2.0 - 1.0).abs());
    let m = l - c * 0.5;
    let (r, g, b) = if h < 60.0 {
        (c, x, 0.0)
    } else if h < 120.0 {
        (x, c, 0.0)
    } else if h < 180.0 {
        (0.0, c, x)
    } else if h < 240.0 {
        (0.0, x, c)
    } else if h < 300.0 {
        (x, 0.0, c)
    } else {
        (c, 0.0, x)
    };
    ColorF::rgba(r + m, g + m, b + m, alpha.clamp(0.0, 1.0))
}

/// 解析聚光灯自定义颜色或 `"auto"`（联动全局主题强调色）。
#[cfg(feature = "full")]
pub fn resolve_spotlight_color(
    color_spec: &str,
    global_accent_id: &str,
    is_dark: bool,
    alpha: f32,
) -> ColorF {
    let trimmed = color_spec.trim();
    if trimmed.is_empty() || trimmed.eq_ignore_ascii_case("auto") {
        return resolve_accent_color(global_accent_id, is_dark).with_alpha(alpha);
    }
    resolve_accent_color(trimmed, is_dark).with_alpha(alpha)
}

#[inline]
pub const fn is_ctrl_vk(vk: u32) -> bool {
    matches!(vk, VK_CONTROL_CODE | VK_LCONTROL_CODE | VK_RCONTROL_CODE)
}

/// `#554` 纯门控：模态截图/长截图激活期间屏蔽聚光灯键盘活动回调防抢焦。
#[inline]
pub const fn should_suppress_spotlight_keyboard_callback(capture_overlay_visible: bool) -> bool {
    capture_overlay_visible
}

#[derive(Debug, Clone, Copy, Default)]
struct ShakeAxisTracker {
    current_dir: i32,
    candidate_dir: i32,
    confirmed_travel_dip: f32,
    pending_reversal_dip: f32,
    reversals: i32,
    total_distance_dip: f32,
    window_start_ms: u64,
    last_active_ms: u64,
}

#[derive(Debug, Clone, Copy, Default)]
struct MouseShakeTracker {
    has_last: bool,
    last_x: i32,
    last_y: i32,
    last_ms: u64,
    x_axis: ShakeAxisTracker,
    y_axis: ShakeAxisTracker,
}

impl MouseShakeTracker {
    const MIN_STROKE_DIP: f32 = 32.0;
    const MIN_STEP_NOISE_DIP: f32 = 0.5;
    const MAX_SAMPLE_GAP_MS: u64 = 220;
    const MAX_BURST_WINDOW_MS: u64 = 750;
    const MIN_SPEED_EVAL_WINDOW_MS: u64 = 80;
    const MIN_AVG_SPEED_DIP_PER_SEC: f32 = 700.0;

    fn reset(&mut self) {
        *self = Self::default();
    }

    #[allow(clippy::too_many_arguments)]
    fn feed(
        &mut self,
        x: i32,
        y: i32,
        now_ms: u64,
        dpi_scale: f32,
        mouse_button_down: bool,
        reversal_threshold: i32,
        min_distance_dip: i32,
    ) -> bool {
        if mouse_button_down {
            self.reset();
            return false;
        }
        if !self.has_last {
            self.has_last = true;
            self.last_x = x;
            self.last_y = y;
            self.last_ms = now_ms;
            return false;
        }
        if now_ms < self.last_ms || now_ms.saturating_sub(self.last_ms) > Self::MAX_SAMPLE_GAP_MS {
            self.x_axis = ShakeAxisTracker::default();
            self.y_axis = ShakeAxisTracker::default();
            self.last_x = x;
            self.last_y = y;
            self.last_ms = now_ms;
            return false;
        }
        let safe_scale = if dpi_scale.is_finite() && dpi_scale >= 0.5 {
            dpi_scale.clamp(0.5, 4.0)
        } else {
            1.0
        };
        let dx_dip = (x - self.last_x) as f32 / safe_scale;
        let dy_dip = (y - self.last_y) as f32 / safe_scale;
        self.last_x = x;
        self.last_y = y;
        self.last_ms = now_ms;

        let threshold = reversal_threshold.clamp(3, 20);
        let min_dist = min_distance_dip.clamp(100, 2000) as f32;
        let hit_x = Self::update_axis(&mut self.x_axis, dx_dip, now_ms, threshold, min_dist);
        let hit_y = Self::update_axis(&mut self.y_axis, dy_dip, now_ms, threshold, min_dist);
        if hit_x || hit_y {
            self.reset();
            return true;
        }
        false
    }

    fn update_axis(
        axis: &mut ShakeAxisTracker,
        delta_dip: f32,
        now_ms: u64,
        threshold: i32,
        min_dist: f32,
    ) -> bool {
        let mag = delta_dip.abs();
        if mag < Self::MIN_STEP_NOISE_DIP {
            return false;
        }
        let step_dir = if delta_dip > 0.0 { 1 } else { -1 };
        if axis.current_dir != 0 && now_ms.saturating_sub(axis.last_active_ms) > Self::MAX_SAMPLE_GAP_MS {
            *axis = ShakeAxisTracker::default();
        }
        if axis.current_dir == 0 {
            if axis.candidate_dir != step_dir {
                axis.candidate_dir = step_dir;
                axis.confirmed_travel_dip = mag;
                axis.window_start_ms = now_ms;
            } else {
                axis.confirmed_travel_dip += mag;
            }
            if axis.confirmed_travel_dip >= Self::MIN_STROKE_DIP {
                axis.current_dir = step_dir;
                axis.reversals = 0;
                axis.total_distance_dip = axis.confirmed_travel_dip;
                axis.pending_reversal_dip = 0.0;
                axis.last_active_ms = now_ms;
            }
            return false;
        }
        if step_dir == axis.current_dir {
            axis.pending_reversal_dip = 0.0;
            axis.confirmed_travel_dip += mag;
            axis.total_distance_dip += mag;
            axis.last_active_ms = now_ms;
            return Self::check_triggered(axis, now_ms, threshold, min_dist);
        }
        axis.pending_reversal_dip += mag;
        if axis.pending_reversal_dip < Self::MIN_STROKE_DIP {
            return false;
        }
        if now_ms.saturating_sub(axis.window_start_ms) > Self::MAX_BURST_WINDOW_MS {
            axis.current_dir = step_dir;
            axis.confirmed_travel_dip = axis.pending_reversal_dip;
            axis.pending_reversal_dip = 0.0;
            axis.reversals = 0;
            axis.total_distance_dip = axis.confirmed_travel_dip;
            axis.window_start_ms = now_ms;
            axis.last_active_ms = now_ms;
            return false;
        }
        axis.current_dir = step_dir;
        axis.confirmed_travel_dip = axis.pending_reversal_dip;
        axis.total_distance_dip += axis.pending_reversal_dip;
        axis.pending_reversal_dip = 0.0;
        axis.reversals += 1;
        axis.last_active_ms = now_ms;
        Self::check_triggered(axis, now_ms, threshold, min_dist)
    }

    fn check_triggered(axis: &ShakeAxisTracker, now_ms: u64, threshold: i32, min_dist: f32) -> bool {
        if axis.reversals < threshold || axis.total_distance_dip < min_dist {
            return false;
        }
        let elapsed = now_ms.saturating_sub(axis.window_start_ms);
        if elapsed > Self::MAX_BURST_WINDOW_MS {
            return false;
        }
        if elapsed >= Self::MIN_SPEED_EVAL_WINDOW_MS {
            let avg_speed = (axis.total_distance_dip * 1000.0) / (elapsed as f32);
            if avg_speed < Self::MIN_AVG_SPEED_DIP_PER_SEC {
                return false;
            }
        }
        true
    }
}

/// 聚光灯覆盖层核心状态机（支持全屏避让、空间滞回、双击 Ctrl 与 `#554` 模态截屏静默）。
#[derive(Debug, Clone)]
pub struct SpotlightOverlay {
    settings: SpotlightSettings,
    anim_state: SpotlightAnimState,
    anim_start_ms: u64,
    hold_start_ms: u64,
    target_pos: (i32, i32),
    current_alpha: f32,
    focus_progress: f32,
    scale_pulse: f32,
    reticle_angle: f32,
    ring_only_mode: bool,
    cinema_zoom_cursor_only: bool,
    hotkey_managed_by_manager: bool,
    capture_overlay_visible: bool,
    annotator_drawing: bool,
    cinema_zoom_active: bool,
    ctrl_state: CtrlDoubleTapState,
    ctrl_physically_down: bool,
    first_ctrl_down_ms: u64,
    first_ctrl_up_ms: u64,
    sticky_local_viewport: ViewportBounds,
    ripples: Vec<ClickRipple>,
    trail: Vec<TrailParticle>,
    shake_tracker: MouseShakeTracker,
}

impl Default for SpotlightOverlay {
    fn default() -> Self {
        Self::new()
    }
}

impl SpotlightOverlay {
    pub fn new() -> Self {
        Self {
            settings: SpotlightSettings::default(),
            anim_state: SpotlightAnimState::Idle,
            anim_start_ms: 0,
            hold_start_ms: 0,
            target_pos: (0, 0),
            current_alpha: 0.0,
            focus_progress: 0.0,
            scale_pulse: 1.0,
            reticle_angle: 0.0,
            ring_only_mode: false,
            cinema_zoom_cursor_only: false,
            hotkey_managed_by_manager: false,
            capture_overlay_visible: false,
            annotator_drawing: false,
            cinema_zoom_active: false,
            ctrl_state: CtrlDoubleTapState::Idle,
            ctrl_physically_down: false,
            first_ctrl_down_ms: 0,
            first_ctrl_up_ms: 0,
            sticky_local_viewport: ViewportBounds::default(),
            ripples: Vec::new(),
            trail: Vec::new(),
            shake_tracker: MouseShakeTracker::default(),
        }
    }

    pub fn settings(&self) -> &SpotlightSettings {
        &self.settings
    }

    pub fn update_settings(&mut self, settings: SpotlightSettings) {
        self.settings = settings;
    }

    pub fn anim_state(&self) -> SpotlightAnimState {
        self.anim_state
    }

    pub fn current_alpha(&self) -> f32 {
        self.current_alpha
    }

    pub fn focus_progress(&self) -> f32 {
        self.focus_progress
    }

    pub fn scale_pulse(&self) -> f32 {
        self.scale_pulse
    }

    pub fn reticle_angle(&self) -> f32 {
        self.reticle_angle
    }

    pub fn hold_start_ms(&self) -> u64 {
        self.hold_start_ms
    }

    pub fn ring_only_mode(&self) -> bool {
        self.ring_only_mode
    }

    pub fn cinema_zoom_cursor_only(&self) -> bool {
        self.cinema_zoom_cursor_only
    }

    pub fn target_pos(&self) -> (i32, i32) {
        self.target_pos
    }

    pub fn set_target_pos(&mut self, pt: (i32, i32)) {
        self.target_pos = pt;
    }

    /// 推入摇晃寻光标位移样本（1:1 对照 `MouseShakeDetector` 四重抗误触判据）。
    pub fn feed_shake_sample(
        &mut self,
        x: i32,
        y: i32,
        now_ms: u64,
        dpi_scale: f32,
        mouse_button_down: bool,
    ) -> bool {
        if !self.settings.enabled
            || !self.settings.trigger_shake_mouse
            || self.capture_overlay_visible
            || self.anim_state != SpotlightAnimState::Idle
        {
            self.shake_tracker.reset();
            return false;
        }
        self.shake_tracker.feed(
            x,
            y,
            now_ms,
            dpi_scale,
            mouse_button_down,
            self.settings.shake_threshold,
            self.settings.shake_min_distance,
        )
    }

    pub fn reset_shake_detector(&mut self) {
        self.shake_tracker.reset();
    }

    pub fn set_hotkey_managed_by_manager(&mut self, managed: bool) {
        self.hotkey_managed_by_manager = managed;
    }

    /// 同步模态截屏覆盖层可见状态（`#554` 门控输入）。
    pub fn set_capture_overlay_visible(&mut self, visible: bool) {
        self.capture_overlay_visible = visible;
        if visible {
            self.ctrl_state = CtrlDoubleTapState::Idle;
            self.ctrl_physically_down = false;
        }
    }

    pub fn is_capture_overlay_visible(&self) -> bool {
        self.capture_overlay_visible
    }

    pub fn set_annotator_drawing(&mut self, drawing: bool) {
        self.annotator_drawing = drawing;
    }

    pub fn set_cinema_zoom_active(&mut self, active: bool) {
        self.cinema_zoom_active = active;
    }

    /// 聚光灯主暗角/光环自身是否正在展示（供热键双向切换）。
    pub fn is_spotlight_showing(&self) -> bool {
        !self.cinema_zoom_cursor_only
            && matches!(
                self.anim_state,
                SpotlightAnimState::FadeIn | SpotlightAnimState::Holding
            )
    }

    pub fn is_active(&self) -> bool {
        self.anim_state != SpotlightAnimState::Idle
            || !self.ripples.is_empty()
            || !self.trail.is_empty()
    }

    /// 触发聚光灯；若禁用或处于模态截屏中则立即静默跳过。
    pub fn trigger(
        &mut self,
        pt: (i32, i32),
        now_ms: u64,
        fullscreen_bypass_active: bool,
        reduced_motion: bool,
    ) -> bool {
        if !self.settings.enabled || self.capture_overlay_visible {
            return false;
        }
        if self.settings.auto_bypass_fullscreen && fullscreen_bypass_active {
            return false;
        }
        self.target_pos = pt;
        self.ring_only_mode = false;
        self.cinema_zoom_cursor_only = false;
        self.anim_start_ms = now_ms;
        self.hold_start_ms = now_ms;
        if reduced_motion {
            self.anim_state = SpotlightAnimState::Holding;
            self.current_alpha = 1.0;
            self.focus_progress = 1.0;
            self.scale_pulse = 1.0;
        } else {
            self.anim_state = SpotlightAnimState::FadeIn;
            self.current_alpha = SPOTLIGHT_FADE_IN_INITIAL_ALPHA;
            self.focus_progress = 0.0;
            self.scale_pulse = 1.0 + SPOTLIGHT_FADE_IN_MAX_SCALE_OVERSHOOT;
        }
        true
    }

    /// 启动电影放大伴随光环或纯虚拟光标同步模式。
    pub fn enter_cinema_zoom_companion(
        &mut self,
        pt: (i32, i32),
        ring_companion: bool,
        now_ms: u64,
    ) {
        self.target_pos = pt;
        self.ring_only_mode = ring_companion;
        self.cinema_zoom_cursor_only = !ring_companion;
        self.cinema_zoom_active = true;
        self.anim_start_ms = now_ms;
        self.anim_state = if ring_companion {
            SpotlightAnimState::FadeIn
        } else {
            SpotlightAnimState::Holding
        };
        self.current_alpha = if ring_companion {
            SPOTLIGHT_FADE_IN_INITIAL_ALPHA
        } else {
            1.0
        };
        self.focus_progress = if ring_companion { 0.0 } else { 1.0 };
        self.scale_pulse = 1.0;
    }

    pub fn on_cinema_zoom_ended(&mut self, now_ms: u64) {
        self.cinema_zoom_active = false;
        let was_ring = self.ring_only_mode;
        let was_cursor_only = self.cinema_zoom_cursor_only;
        self.cinema_zoom_cursor_only = false;
        if was_ring {
            if self.anim_state != SpotlightAnimState::Idle {
                self.anim_state = SpotlightAnimState::FadeOut;
                self.anim_start_ms = now_ms;
            } else {
                self.ring_only_mode = false;
            }
        } else if was_cursor_only {
            self.hide_now();
        }
    }

    pub fn dismiss(&mut self, now_ms: u64) {
        match self.anim_state {
            SpotlightAnimState::Idle => {}
            SpotlightAnimState::FadeOut => self.hide_now(),
            SpotlightAnimState::FadeIn | SpotlightAnimState::Holding => {
                self.anim_state = SpotlightAnimState::FadeOut;
                self.anim_start_ms = now_ms;
            }
        }
    }

    pub fn hide_now(&mut self) {
        self.anim_state = SpotlightAnimState::Idle;
        self.ring_only_mode = false;
        self.cinema_zoom_cursor_only = false;
        self.current_alpha = 0.0;
        self.focus_progress = 0.0;
        self.scale_pulse = 1.0;
        self.reticle_angle = 0.0;
        self.sticky_local_viewport = ViewportBounds::default();
        self.ripples.clear();
        self.trail.clear();
        self.shake_tracker.reset();
    }

    pub fn push_ripple(&mut self, ripple: ClickRipple) {
        if self.capture_overlay_visible {
            return;
        }
        self.ripples.push(ripple);
    }

    pub fn push_trail_particle(&mut self, particle: TrailParticle) {
        if self.capture_overlay_visible {
            return;
        }
        self.trail.push(particle);
    }

    /// 键盘活动回调核心状态机（严格执行 `#554` 模态截屏静默屏蔽）。
    pub fn on_keyboard_event(
        &mut self,
        vk_code: u32,
        is_key_down: bool,
        now_ms: u64,
    ) -> SpotlightKeyboardOutcome {
        // #554 硬红线：模态截屏激活期间彻底屏蔽键盘活动回调，防止抢焦、误弹聚光灯或污染双击状态机
        if should_suppress_spotlight_keyboard_callback(self.capture_overlay_visible) {
            self.ctrl_state = CtrlDoubleTapState::Idle;
            self.ctrl_physically_down = false;
            return SpotlightKeyboardOutcome::SuppressedForCaptureModal;
        }

        let is_ctrl = is_ctrl_vk(vk_code);
        if is_key_down {
            if vk_code == VK_ESCAPE_CODE {
                self.ctrl_state = CtrlDoubleTapState::Idle;
                // Issue #164 分层 Esc 栈：画图绘画态优先由画板消费 Esc
                if self.annotator_drawing {
                    return SpotlightKeyboardOutcome::Ignored;
                }
                if self.anim_state != SpotlightAnimState::Idle || self.cinema_zoom_active {
                    self.hide_now();
                    return SpotlightKeyboardOutcome::HideNowRequested;
                }
                return SpotlightKeyboardOutcome::Ignored;
            }

            // 仅经典全屏聚光灯模式下按任意键退出；电影放大模式全程允许自由打字
            if self.anim_state != SpotlightAnimState::Idle
                && !self.ring_only_mode
                && !self.cinema_zoom_cursor_only
                && !self.cinema_zoom_active
            {
                self.dismiss(now_ms);
                return SpotlightKeyboardOutcome::DismissRequested;
            }

            // 电影放大活跃期间：支持 Ctrl+(=/+/-/0) 调倍
            if self.cinema_zoom_active
                && self.ctrl_physically_down
                && self.settings.zoom_wheel_adjust
                && !is_ctrl
            {
                if vk_code == VK_OEM_PLUS_CODE || vk_code == VK_ADD_CODE {
                    return SpotlightKeyboardOutcome::ZoomStepDeltaMilli(250);
                }
                if vk_code == VK_OEM_MINUS_CODE || vk_code == VK_SUBTRACT_CODE {
                    return SpotlightKeyboardOutcome::ZoomStepDeltaMilli(-250);
                }
                if vk_code == ('0' as u32) || vk_code == VK_NUMPAD0_CODE {
                    return SpotlightKeyboardOutcome::ZoomResetRequested;
                }
            }

            if is_ctrl {
                if self.hotkey_managed_by_manager
                    || !self.settings.enabled
                    || !self.settings.trigger_double_ctrl
                {
                    self.ctrl_physically_down = true;
                    return SpotlightKeyboardOutcome::Ignored;
                }

                // 硬件 Auto-Repeat 静默拦截：长按 >260ms 熔断重置
                if self.ctrl_physically_down {
                    if self.ctrl_state == CtrlDoubleTapState::FirstPressed
                        && now_ms.saturating_sub(self.first_ctrl_down_ms) > CTRL_AUTO_REPEAT_ABORT_MS
                    {
                        self.ctrl_state = CtrlDoubleTapState::Idle;
                    }
                    return SpotlightKeyboardOutcome::Ignored;
                }
                self.ctrl_physically_down = true;

                if self.ctrl_state == CtrlDoubleTapState::WaitingSecond {
                    let gap = now_ms.saturating_sub(self.first_ctrl_up_ms);
                    if (CTRL_DOUBLE_TAP_MIN_GAP_MS..=CTRL_DOUBLE_TAP_MAX_GAP_MS).contains(&gap) {
                        self.ctrl_state = CtrlDoubleTapState::Idle;
                        self.first_ctrl_down_ms = 0;
                        self.first_ctrl_up_ms = 0;
                        return SpotlightKeyboardOutcome::TriggerRequested;
                    }
                }
                self.ctrl_state = CtrlDoubleTapState::FirstPressed;
                self.first_ctrl_down_ms = now_ms;
                return SpotlightKeyboardOutcome::Ignored;
            }

            // 任意非 Ctrl 键污染熔断（如 Ctrl+C / Ctrl+V），绝不误触发双击 Ctrl
            self.ctrl_state = CtrlDoubleTapState::Idle;
            self.first_ctrl_down_ms = 0;
            self.first_ctrl_up_ms = 0;
            return SpotlightKeyboardOutcome::Ignored;
        }

        // KeyUp
        if is_ctrl {
            self.ctrl_physically_down = false;
            if self.ctrl_state == CtrlDoubleTapState::FirstPressed {
                let hold = now_ms.saturating_sub(self.first_ctrl_down_ms);
                if hold <= CTRL_FIRST_HOLD_MAX_MS {
                    self.ctrl_state = CtrlDoubleTapState::WaitingSecond;
                    self.first_ctrl_up_ms = now_ms;
                } else {
                    self.ctrl_state = CtrlDoubleTapState::Idle;
                }
            }
        }
        SpotlightKeyboardOutcome::Ignored
    }

    /// 推进动画状态机并清理过期水波纹/轨迹粒子。
    pub fn tick(&mut self, now_ms: u64, reduced_motion: bool) -> bool {
        self.ripples.retain(|r| {
            (now_ms.saturating_sub(r.start_ms) as f32) < r.duration_ms.max(1.0)
        });
        self.trail.retain(|p| {
            (now_ms.saturating_sub(p.time_ms) as f32) < p.duration_ms.max(1.0)
        });

        let cfg_anim_ms = self.settings.animation_duration_ms.clamp(200, 3000) as u64;
        let fade_in_ms = if self.settings.animation_duration_ms == 1000 {
            420
        } else {
            (cfg_anim_ms / 2).max(120)
        };
        let fade_out_ms = if self.settings.animation_duration_ms == 1000 {
            380
        } else {
            (cfg_anim_ms / 2).max(120)
        };
        let elapsed = now_ms.saturating_sub(self.anim_start_ms);

        match self.anim_state {
            SpotlightAnimState::Idle => {}
            SpotlightAnimState::FadeIn => {
                if reduced_motion || elapsed >= fade_in_ms {
                    self.anim_state = SpotlightAnimState::Holding;
                    self.hold_start_ms = now_ms;
                    self.current_alpha = 1.0;
                    self.focus_progress = 1.0;
                    self.scale_pulse = 1.0;
                    self.reticle_angle = 45.0;
                } else {
                    let progress = (elapsed as f32 / fade_in_ms as f32).clamp(0.0, 1.0);
                    self.focus_progress = progress;
                    let ease_out = 1.0 - (1.0 - progress).powi(4);
                    self.current_alpha = SPOTLIGHT_FADE_IN_INITIAL_ALPHA
                        + (1.0 - SPOTLIGHT_FADE_IN_INITIAL_ALPHA) * ease_out;
                    if progress > 0.72 {
                        let pulse_t = (progress - 0.72) / 0.28;
                        self.scale_pulse = 1.0 + 0.08 * (pulse_t * std::f32::consts::PI).sin();
                    } else {
                        self.scale_pulse =
                            1.0 + (1.0 - ease_out) * SPOTLIGHT_FADE_IN_MAX_SCALE_OVERSHOOT;
                    }
                    self.reticle_angle = ease_out * 45.0;
                }
            }
            SpotlightAnimState::Holding => {
                self.current_alpha = 1.0;
                self.focus_progress = 1.0;
                self.scale_pulse = 1.0;
                if self.ctrl_physically_down || self.ring_only_mode || self.cinema_zoom_cursor_only {
                    self.hold_start_ms = now_ms;
                } else if self.settings.hold_duration_ms > 0
                    && now_ms.saturating_sub(self.hold_start_ms)
                        >= self.settings.hold_duration_ms as u64
                {
                    self.anim_state = SpotlightAnimState::FadeOut;
                    self.anim_start_ms = now_ms;
                }
            }
            SpotlightAnimState::FadeOut => {
                if reduced_motion || elapsed >= fade_out_ms {
                    self.anim_state = SpotlightAnimState::Idle;
                    self.ring_only_mode = false;
                    self.current_alpha = 0.0;
                    self.focus_progress = 0.0;
                    self.scale_pulse = 1.0;
                } else {
                    let progress = (elapsed as f32 / fade_out_ms as f32).clamp(0.0, 1.0);
                    self.focus_progress = progress;
                    let wave_ease = 1.0 - (1.0 - progress).powf(2.2);
                    self.scale_pulse = 1.0 + wave_ease * 4.5;
                    self.current_alpha = (1.0 - progress).powf(2.2).clamp(0.0, 1.0);
                    if self.current_alpha <= 0.004 {
                        self.anim_state = SpotlightAnimState::Idle;
                        self.ring_only_mode = false;
                        self.current_alpha = 0.0;
                        self.focus_progress = 0.0;
                        self.scale_pulse = 1.0;
                    }
                }
            }
        }
        self.is_active()
    }

    /// 计算当前帧精确物理视口边界：
    /// - 全屏暗角模式强制执行 `(vw - 1, vh - 1)` 专注助手避让；
    /// - 仅局部特效（水波纹/轨迹/伴随光环）执行空间滞回局部包围盒，绝不建全屏窗。
    pub fn calculate_viewport_bounds(
        &mut self,
        virtual_desktop: RectI,
        nearest_monitor: RectI,
        dpi_scale: f32,
        max_texture_dim: i32,
    ) -> ViewportBounds {
        self.calculate_viewport_bounds_with_extras(
            virtual_desktop,
            nearest_monitor,
            dpi_scale,
            max_texture_dim,
            None,
            &[],
            &[],
        )
    }

    /// 支持并入外部波纹/轨迹/Track 2 同步虚拟光标矩形的 64px 量化空间滞回局部包围盒。
    #[allow(clippy::too_many_arguments)]
    pub fn calculate_viewport_bounds_with_extras(
        &mut self,
        virtual_desktop: RectI,
        nearest_monitor: RectI,
        dpi_scale: f32,
        max_texture_dim: i32,
        virtual_cursor_rect: Option<RectI>,
        extra_ripples: &[(i32, i32, f32)],
        extra_trail: &[(i32, i32, f32)],
    ) -> ViewportBounds {
        let cinema_overlay_mode = self.ring_only_mode || self.cinema_zoom_cursor_only;
        if self.anim_state != SpotlightAnimState::Idle && !cinema_overlay_mode {
            self.sticky_local_viewport = ViewportBounds::default();
            return compute_fullscreen_avoidance_bounds(
                virtual_desktop,
                nearest_monitor,
                max_texture_dim,
            );
        }

        let has_visual =
            self.anim_state != SpotlightAnimState::Idle && !self.cinema_zoom_cursor_only;
        let has_ripples = !self.ripples.is_empty() || !extra_ripples.is_empty();
        let has_trail = !self.trail.is_empty() || !extra_trail.is_empty();
        if !has_visual && !has_ripples && !has_trail && virtual_cursor_rect.is_none() {
            self.sticky_local_viewport = ViewportBounds::default();
            return ViewportBounds::default();
        }

        let s = dpi_scale.clamp(1.0, 3.0);
        let mut min_x = i32::MAX;
        let mut min_y = i32::MAX;
        let mut max_x = i32::MIN;
        let mut max_y = i32::MIN;

        if has_visual && self.ring_only_mode {
            let r = (38.0 * s).ceil() as i32 + 10;
            min_x = min_x.min(self.target_pos.0 - r);
            min_y = min_y.min(self.target_pos.1 - r);
            max_x = max_x.max(self.target_pos.0 + r);
            max_y = max_y.max(self.target_pos.1 + r);
        }
        if let Some(vc) = virtual_cursor_rect {
            min_x = min_x.min(vc.left);
            min_y = min_y.min(vc.top);
            max_x = max_x.max(vc.right);
            max_y = max_y.max(vc.bottom);
        }
        for rip in &self.ripples {
            let r = (rip.max_radius + 24.0 * s).ceil() as i32;
            min_x = min_x.min(rip.x - r);
            min_y = min_y.min(rip.y - r);
            max_x = max_x.max(rip.x + r);
            max_y = max_y.max(rip.y + r);
        }
        for &(rx, ry, max_r) in extra_ripples {
            let r = (max_r + 24.0 * s).ceil() as i32;
            min_x = min_x.min(rx - r);
            min_y = min_y.min(ry - r);
            max_x = max_x.max(rx + r);
            max_y = max_y.max(ry + r);
        }
        for p in &self.trail {
            let r = (p.size + 16.0 * s).ceil() as i32;
            min_x = min_x.min(p.x - r);
            min_y = min_y.min(p.y - r);
            max_x = max_x.max(p.x + r);
            max_y = max_y.max(p.y + r);
        }
        for &(px, py, size) in extra_trail {
            let r = (size + 24.0 * s).ceil() as i32;
            min_x = min_x.min(px - r);
            min_y = min_y.min(py - r);
            max_x = max_x.max(px + r);
            max_y = max_y.max(py + r);
        }

        let spans_multi = min_x < nearest_monitor.left
            || max_x > nearest_monitor.right
            || min_y < nearest_monitor.top
            || max_y > nearest_monitor.bottom;
        let mut safe = if spans_multi {
            virtual_desktop
        } else {
            nearest_monitor
        };
        // Track 2 虚拟光标需允许贴到物理屏幕最边缘防裁切，无虚拟光标时留 4px 安全边
        if virtual_cursor_rect.is_none() {
            safe.right = (safe.right - 4).max(safe.left + 256);
            safe.bottom = (safe.bottom - 4).max(safe.top + 256);
        }

        let has_moving =
            has_trail || (has_visual && self.ring_only_mode) || virtual_cursor_rect.is_some();
        let lookahead = if has_moving { 128 } else { 0 };
        let min_dim = if has_moving { 256 } else { 64 };
        let quant = if has_moving { 64 } else { 16 };
        self.sticky_local_viewport = apply_spatial_hysteresis_viewport(
            self.sticky_local_viewport,
            min_x,
            min_y,
            max_x,
            max_y,
            safe,
            lookahead,
            min_dim,
            quant,
        );
        self.sticky_local_viewport
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn spotlight_fullscreen_avoidance_enforces_vw_minus_1_and_vh_minus_1() {
        let virt = RectI::new(-1920, 0, 1920, 1080); // 3840 x 1080
        let mon = RectI::new(0, 0, 1920, 1080);
        let bounds = compute_fullscreen_avoidance_bounds(virt, mon, DEFAULT_MAX_TEXTURE_DIM);
        assert!(bounds.is_fullscreen);
        assert_eq!(bounds.x, -1920);
        assert_eq!(bounds.y, 0);
        assert_eq!(bounds.width, 3839);
        assert_eq!(bounds.height, 1079);

        // FL 10_0 8192px 上限降级到光标所在单屏并同样保持 -1px 避让
        let huge_virt = RectI::new(0, 0, 11_520, 2160);
        let mon4k = RectI::new(3840, 0, 7680, 2160);
        let fl10 = compute_fullscreen_avoidance_bounds(huge_virt, mon4k, FL10_MAX_TEXTURE_DIM);
        assert_eq!(fl10.x, 3840);
        assert_eq!(fl10.width, 3839);
        assert_eq!(fl10.height, 2159);
    }

    #[test]
    fn issue_554_modal_capture_suppresses_spotlight_keyboard_activity_and_trigger() {
        let mut spotlight = SpotlightOverlay::new();
        spotlight.set_capture_overlay_visible(true);

        // 模态截屏期间连续双击 Ctrl 全部被拦截，绝不触发聚光灯或抢焦
        assert_eq!(
            spotlight.on_keyboard_event(VK_LCONTROL_CODE, true, 100),
            SpotlightKeyboardOutcome::SuppressedForCaptureModal
        );
        assert_eq!(
            spotlight.on_keyboard_event(VK_LCONTROL_CODE, false, 160),
            SpotlightKeyboardOutcome::SuppressedForCaptureModal
        );
        assert_eq!(
            spotlight.on_keyboard_event(VK_LCONTROL_CODE, true, 240),
            SpotlightKeyboardOutcome::SuppressedForCaptureModal
        );
        assert!(!spotlight.trigger((500, 500), 250, false, false));
        assert_eq!(spotlight.anim_state(), SpotlightAnimState::Idle);

        // 退出模态截屏后恢复正常双击 Ctrl 检测
        spotlight.set_capture_overlay_visible(false);
        assert_eq!(
            spotlight.on_keyboard_event(VK_LCONTROL_CODE, true, 1000),
            SpotlightKeyboardOutcome::Ignored
        );
        assert_eq!(
            spotlight.on_keyboard_event(VK_LCONTROL_CODE, false, 1080),
            SpotlightKeyboardOutcome::Ignored
        );
        assert_eq!(
            spotlight.on_keyboard_event(VK_LCONTROL_CODE, true, 1180),
            SpotlightKeyboardOutcome::TriggerRequested
        );
    }

    #[test]
    fn spatial_hysteresis_and_four_rect_clip_geometry() {
        let safe = RectI::new(0, 0, 1916, 1076);
        let first = apply_spatial_hysteresis_viewport(
            ViewportBounds::default(),
            400,
            400,
            460,
            460,
            safe,
            80,
            224,
            64,
        );
        // 稍微移动但仍在滞回视口内 -> 0 移动、0 重建
        let second = apply_spatial_hysteresis_viewport(
            first, 415, 410, 475, 470, safe, 80, 224, 64,
        );
        assert_eq!(first, second);

        let clip = compute_four_rect_clip_geometry(1919.0, 1079.0, 960.0, 540.0, 150.0);
        assert_eq!(clip.outer_strip_count, 4);
        assert!(clip.center_box.width() < 320.0);
    }

    #[test]
    fn spotlight_fade_in_first_frame_and_early_ticks_keep_visible_vignette_and_bounded_hole() {
        let mut sp = SpotlightOverlay::new();
        assert!(sp.trigger((400, 250), 1000, false, false));
        assert_eq!(sp.anim_state(), SpotlightAnimState::FadeIn);
        assert!(
            sp.current_alpha() >= SPOTLIGHT_FADE_IN_INITIAL_ALPHA - 1e-4,
            "首帧不透明度不得回落至近透明，实际={}",
            sp.current_alpha()
        );
        assert!(
            sp.scale_pulse() <= 1.0 + SPOTLIGHT_FADE_IN_MAX_SCALE_OVERSHOOT + 1e-4,
            "首帧光孔倍率不得吞没屏幕，实际={}",
            sp.scale_pulse()
        );

        let mut prev_alpha = sp.current_alpha();
        for dt in [4u64, 16, 40, 100, 220, 450] {
            sp.tick(1000 + dt, false);
            assert!(
                sp.current_alpha() >= prev_alpha - 1e-4,
                "FadeIn 阶段 alpha 在 t=+{dt}ms 不得回掉: prev={prev_alpha}, cur={}",
                sp.current_alpha()
            );
            assert!(
                sp.scale_pulse() <= 1.0 + SPOTLIGHT_FADE_IN_MAX_SCALE_OVERSHOOT + 1e-4,
                "FadeIn 阶段 scale_pulse 越界: {}",
                sp.scale_pulse()
            );
            prev_alpha = sp.current_alpha();
        }
        assert_eq!(sp.anim_state(), SpotlightAnimState::Holding);
        assert!((sp.current_alpha() - 1.0).abs() < 1e-5);
    }
}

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
use t3k_graphics::palette::resolve_accent_color;
use t3k_graphics::{ColorF, RectF, RectI};

/// 全屏暗角默认最大 GPU 纹理边长上限（Feature Level 11_0+）。
pub const DEFAULT_MAX_TEXTURE_DIM: i32 = 16_384;
/// 老旧 Feature Level 10_0 显卡最大纹理边长上限。
pub const FL10_MAX_TEXTURE_DIM: i32 = 8_192;

/// 双击 Ctrl 状态机时间窗口常量（毫秒）。
pub const CTRL_DOUBLE_TAP_MIN_GAP_MS: u64 = 30;
pub const CTRL_DOUBLE_TAP_MAX_GAP_MS: u64 = 380;
pub const CTRL_FIRST_HOLD_MAX_MS: u64 = 280;
pub const CTRL_AUTO_REPEAT_ABORT_MS: u64 = 260;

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

    pub fn target_pos(&self) -> (i32, i32) {
        self.target_pos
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
        } else {
            self.anim_state = SpotlightAnimState::FadeIn;
            self.current_alpha = 0.05;
            self.focus_progress = 0.0;
        }
        self.scale_pulse = 1.0;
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
        self.current_alpha = if ring_companion { 0.05 } else { 1.0 };
        self.focus_progress = if ring_companion { 0.0 } else { 1.0 };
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
        self.sticky_local_viewport = ViewportBounds::default();
        self.ripples.clear();
        self.trail.clear();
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

        let fade_ms = self.settings.animation_duration_ms.clamp(120, 3000) as u64;
        let fade_in_ms = (fade_ms / 3).max(80);
        let fade_out_ms = (fade_ms / 4).max(80);
        let elapsed = now_ms.saturating_sub(self.anim_start_ms);

        match self.anim_state {
            SpotlightAnimState::Idle => {}
            SpotlightAnimState::FadeIn => {
                if reduced_motion || elapsed >= fade_in_ms {
                    self.anim_state = SpotlightAnimState::Holding;
                    self.hold_start_ms = now_ms;
                    self.current_alpha = 1.0;
                    self.focus_progress = 1.0;
                } else {
                    let t = (elapsed as f32 / fade_in_ms as f32).clamp(0.0, 1.0);
                    self.focus_progress = 1.0 - (1.0 - t).powi(3);
                    self.current_alpha = self.focus_progress;
                }
            }
            SpotlightAnimState::Holding => {
                self.current_alpha = 1.0;
                self.focus_progress = 1.0;
                if self.settings.hold_duration_ms > 0
                    && !self.ring_only_mode
                    && !self.cinema_zoom_cursor_only
                    && now_ms.saturating_sub(self.hold_start_ms) >= self.settings.hold_duration_ms as u64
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
                } else {
                    let t = (elapsed as f32 / fade_out_ms as f32).clamp(0.0, 1.0);
                    self.current_alpha = (1.0 - t) * (1.0 - t);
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
        let cinema_overlay_mode = self.ring_only_mode || self.cinema_zoom_cursor_only;
        if self.anim_state != SpotlightAnimState::Idle && !cinema_overlay_mode {
            self.sticky_local_viewport = ViewportBounds::default();
            return compute_fullscreen_avoidance_bounds(
                virtual_desktop,
                nearest_monitor,
                max_texture_dim,
            );
        }

        let has_visual = self.anim_state != SpotlightAnimState::Idle && !self.cinema_zoom_cursor_only;
        if !has_visual && self.ripples.is_empty() && self.trail.is_empty() {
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
        for rip in &self.ripples {
            let r = (rip.max_radius + 24.0 * s).ceil() as i32;
            min_x = min_x.min(rip.x - r);
            min_y = min_y.min(rip.y - r);
            max_x = max_x.max(rip.x + r);
            max_y = max_y.max(rip.y + r);
        }
        for p in &self.trail {
            let r = (p.size + 16.0 * s).ceil() as i32;
            min_x = min_x.min(p.x - r);
            min_y = min_y.min(p.y - r);
            max_x = max_x.max(p.x + r);
            max_y = max_y.max(p.y + r);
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
        safe.right = (safe.right - 4).max(safe.left + 256);
        safe.bottom = (safe.bottom - 4).max(safe.top + 256);

        let has_moving = !self.trail.is_empty() || (has_visual && self.ring_only_mode);
        let lookahead = if has_moving { 80 } else { 0 };
        let min_dim = if has_moving { 224 } else { 64 };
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
}

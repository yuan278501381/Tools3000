//! 聚光灯与电影级平滑交互放大覆盖层 (`overlays/spotlight_zoom/mod.rs`)。
//!
//! 职责边界（1:1 对照 `SpotlightOverlay.cpp` / `Renderer.cpp` / `InputController.cpp` & `CinemaZoomEngine.cpp`）：
//! - **全生命周期状态机**：每帧调用 `self.spotlight.tick(now, reduced_motion)` 推进 `FadeIn -> Holding -> FadeOut -> Idle`；
//! - **局部最小包围盒红线**：全屏聚光灯暗角强制 `vw - 1, vh - 1`；独立点击水波纹 / 鼠标流光 / 伴随光环 /
//!   Track 2 虚拟光标严格走 `calculate_viewport_bounds_with_extras`（64px 量化滞回局部最小包围盒，绝不建全屏窗）；
//! - **无侵入聚焦**：`Tools3000_SpotlightOverlay` 强制 `click_through = true, no_activate = true`，严禁调 `SetForegroundWindow`；
//! - **电影平滑放大 (`CinemaZoom`)**：完整接入 `CinemaZoomEngine::step_frame` 临界阻尼弹簧与 24% 中心死区跟焦，
//!   主屏宽高取 `SM_CXSCREEN x SM_CYSCREEN`，启用硬件双线性平滑 + 无锁崩溃复位守卫 + Track 2 虚拟光标 +
//!   `ZoomingOut` 平滑拉回 + 分层 `Esc` 栈礼让屏幕画笔标注 + 硬件态轻量局部角标窗。

pub mod cinema_zoom;
pub mod spotlight_render;

use std::sync::{Mutex, OnceLock};

use serde_json::json;
use t3k_graphics::{ImageBuf, RectF, RectI};
use t3k_ipc::InputStreamEventKind;
use t3k_ipc::shm_ring::InputStreamSlot;
use t3k_logging::t3k_info;
use t3k_overlays::{
    AnnotatorMode, CinemaZoomConfig, CinemaZoomEngine, CinemaZoomPhase, ClickRipple,
    DEFAULT_MAX_TEXTURE_DIM, SpotlightAnimState, SpotlightOverlay, SpotlightSettings,
    TrailParticle, TrailParticleKind, ViewportBounds, compute_fullscreen_avoidance_bounds,
};
use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, POINT, RECT, WPARAM};
use windows::Win32::Graphics::Gdi::{
    GetMonitorInfoW, MONITOR_DEFAULTTONEAREST, MONITORINFO, MonitorFromPoint, MonitorFromWindow,
};
use windows::Win32::UI::Input::KeyboardAndMouse::{
    GetAsyncKeyState, GetKeyState, VK_ADD, VK_CONTROL, VK_ESCAPE, VK_LBUTTON, VK_LCONTROL,
    VK_LMENU, VK_LSHIFT, VK_LWIN, VK_MBUTTON, VK_MENU, VK_NUMPAD0, VK_OEM_MINUS, VK_OEM_PLUS,
    VK_RBUTTON, VK_RCONTROL, VK_RMENU, VK_RSHIFT, VK_RWIN, VK_SHIFT, VK_SUBTRACT,
};
use windows::Win32::UI::WindowsAndMessaging::{
    CURSORINFO, DefWindowProcW, GetClassNameW, GetCursorInfo, GetCursorPos, GetForegroundWindow,
    GetSystemMetrics, GetWindowRect, GetWindowThreadProcessId, HWND_TOPMOST, IDC_ARROW, IsIconic,
    IsWindow, IsWindowVisible, SC_CONTEXTHELP, SC_KEYMENU, SM_CXSCREEN, SM_CYSCREEN,
    SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOSIZE, SetWindowPos, WM_CHAR, WM_CLOSE, WM_HELP, WM_KEYDOWN,
    WM_LBUTTONDOWN, WM_LBUTTONUP, WM_MOUSEACTIVATE, WM_MOUSEMOVE, WM_MOUSEWHEEL, WM_RBUTTONUP,
    WM_SYSCOMMAND, WM_SYSKEYDOWN,
};

use crate::dcomp_surface::{
    OverlaySurfaceTier, ensure_dcomp_popup_window, present_dcomp_or_layered_d2d_window,
};
use crate::ipc_client::OverlayIpcClient;
use crate::native_win::{
    ensure_layered_popup_window, hide_native_window, make_backdrop_query, now_epoch_ms,
    present_layered_glass_d2d_window,
};
use crate::overlay_i18n::OverlayI18n;
use crate::overlays::shared_ui::overlay_effective_scale_for_point;
use crate::render::d2d::exp_damp_f32;
use crate::theme_sync::OverlayThemeHub;

#[allow(unused_imports)]
pub use self::cinema_zoom::{
    CinemaZoomMode, MagnificationSession, capture_desktop_excluding_overlays,
    compute_zoom_source_rect, render_cinemazoom_badge_d2d, render_cinemazoom_scene_d2d,
};
#[allow(unused_imports)]
pub use self::spotlight_render::{
    ClickSparkle, DEFAULT_SPOTLIGHT_DIM_OPACITY, MAX_DIM_OPACITY, MAX_SPOTLIGHT_RADIUS,
    MIN_DIM_OPACITY, MIN_SPOTLIGHT_RADIUS, RichClickRipple, RichTrailParticle,
    SpotlightRenderScene, SpotlightRenderSceneEx, build_rich_click_ripple,
    render_spotlight_scene_d2d, render_spotlight_scene_ex_d2d,
};

pub const CLASS_SPOTLIGHT_OVERLAY: &str = "Tools3000_SpotlightOverlay";
pub const CLASS_CINEMA_ZOOM_OVERLAY: &str = "Tools3000_CinemaZoomOverlay";

const DEFAULT_RADIUS_PX: f32 = 150.0;
const DEFAULT_ZOOM_FACTOR: f32 = 2.0;
const MIN_ZOOM_FACTOR: f32 = 1.0;
const MAX_ZOOM_FACTOR: f32 = 4.0;
const WHEEL_RADIUS_STEP: f32 = 16.0;
const WHEEL_DIM_STEP: f32 = 0.06;
const RIPPLE_LIFETIME_MS: u64 = 520;
const MAX_TRAIL_PARTICLES: usize = 48;
const MA_NOACTIVATE: isize = 3;

/// 查询主显示器物理尺寸 (`SM_CXSCREEN x SM_CYSCREEN`，`MagSetFullscreenTransform` 唯一合法基准)。
#[inline]
fn query_primary_screen_size() -> (i32, i32) {
    let pw = unsafe { GetSystemMetrics(SM_CXSCREEN) }.max(1);
    let ph = unsafe { GetSystemMetrics(SM_CYSCREEN) }.max(1);
    (pw, ph)
}

/// 查询点所在最近显示器的完整物理矩形（用于局部滞回视口边界约束）。
fn query_nearest_monitor_rect(pt: (i32, i32), fallback: RectI) -> RectI {
    let hmon = unsafe { MonitorFromPoint(POINT { x: pt.0, y: pt.1 }, MONITOR_DEFAULTTONEAREST) };
    if !hmon.is_invalid() {
        let mut mi = MONITORINFO {
            cbSize: std::mem::size_of::<MONITORINFO>() as u32,
            ..Default::default()
        };
        if unsafe { GetMonitorInfoW(hmon, &mut mi) }.as_bool() {
            let r = mi.rcMonitor;
            if r.right > r.left && r.bottom > r.top {
                return RectI::new(r.left, r.top, r.right, r.bottom);
            }
        }
    }
    fallback
}

/// 前台全屏独占应用检测（排除桌面/任务栏/自身进程），用于 `autoBypassFullscreen` 免打扰。
fn is_foreground_exclusive_fullscreen() -> bool {
    let fg = unsafe { GetForegroundWindow() };
    if fg.is_invalid()
        || fg.0.is_null()
        || !unsafe { IsWindowVisible(fg).as_bool() }
        || unsafe { IsIconic(fg).as_bool() }
    {
        return false;
    }
    let mut pid = 0u32;
    let _ = unsafe { GetWindowThreadProcessId(fg, Some(&mut pid)) };
    if pid == std::process::id() {
        return false;
    }
    let mut cls_buf = [0u16; 96];
    let cls_len = unsafe { GetClassNameW(fg, &mut cls_buf) };
    if cls_len > 0 {
        let cls = String::from_utf16_lossy(&cls_buf[..cls_len as usize]);
        if matches!(
            cls.as_str(),
            "Progman" | "WorkerW" | "Shell_TrayWnd" | "Shell_SecondaryTrayWnd"
        ) {
            return false;
        }
    }
    let mut rc = RECT::default();
    if unsafe { GetWindowRect(fg, &mut rc) }.is_err() {
        return false;
    }
    let hmon = unsafe { MonitorFromWindow(fg, MONITOR_DEFAULTTONEAREST) };
    if hmon.is_invalid() {
        return false;
    }
    let mut mi = MONITORINFO {
        cbSize: std::mem::size_of::<MONITORINFO>() as u32,
        ..Default::default()
    };
    if !unsafe { GetMonitorInfoW(hmon, &mut mi) }.as_bool() {
        return false;
    }
    let mr = mi.rcMonitor;
    rc.left <= mr.left && rc.top <= mr.top && rc.right >= mr.right && rc.bottom >= mr.bottom
}

/// 聚光灯 + 电影平滑放大统一宿主机状态（保留既有公开字段与方法契约）。
pub struct SpotlightZoomHostOverlay {
    pub spotlight: SpotlightOverlay,
    pub cinema_zoom: CinemaZoomEngine,
    pub virtual_bounds: ViewportBounds,
    pub avoidance_bounds: ViewportBounds,
    pub cursor_pt: (i32, i32),
    pub hwnd_raw: usize,
    pub zoom_hwnd_raw: usize,

    pub mode: CinemaZoomMode,
    pub smooth_cursor: (f32, f32),
    pub radius_px: f32,
    pub target_radius_px: f32,
    pub dim_opacity: f32,
    pub target_dim_opacity: f32,
    pub zoom_factor: f32,
    pub target_zoom_factor: f32,
    pub mag_session: MagnificationSession,
    pub desktop_snapshot: Option<ImageBuf>,
    pub ripples: Vec<ClickRipple>,
    pub trail: Vec<TrailParticle>,
    pub rich_ripples: Vec<RichClickRipple>,
    pub rich_trail: Vec<RichTrailParticle>,
    pub last_tick_ms: u64,
    pub show_hint_pill: bool,
    pub settings_color_spec: String,
    pub hotkey_paused: bool,
    pub cinema_zoom_active: bool,
    pub zoom_follow_cursor: bool,
    pub zoom_wheel_adjust: bool,
    trail_hue: f32,
    trail_sub_counter: u32,
    last_render_bounds: ViewportBounds,
}

impl Default for SpotlightZoomHostOverlay {
    fn default() -> Self {
        let virt = RectI::new(0, 0, 1920, 1080);
        let avoidance_bounds =
            compute_fullscreen_avoidance_bounds(virt, virt, DEFAULT_MAX_TEXTURE_DIM);
        Self {
            spotlight: SpotlightOverlay::new(),
            cinema_zoom: CinemaZoomEngine::new(),
            virtual_bounds: ViewportBounds {
                x: virt.left,
                y: virt.top,
                width: virt.width(),
                height: virt.height(),
                is_fullscreen: true,
            },
            avoidance_bounds,
            cursor_pt: (960, 540),
            hwnd_raw: 0,
            zoom_hwnd_raw: 0,
            mode: CinemaZoomMode::Spotlight,
            smooth_cursor: (960.0, 540.0),
            radius_px: DEFAULT_RADIUS_PX,
            target_radius_px: DEFAULT_RADIUS_PX,
            dim_opacity: DEFAULT_SPOTLIGHT_DIM_OPACITY,
            target_dim_opacity: DEFAULT_SPOTLIGHT_DIM_OPACITY,
            zoom_factor: MIN_ZOOM_FACTOR,
            target_zoom_factor: DEFAULT_ZOOM_FACTOR,
            mag_session: MagnificationSession::new(),
            desktop_snapshot: None,
            ripples: Vec::new(),
            trail: Vec::new(),
            rich_ripples: Vec::new(),
            rich_trail: Vec::new(),
            last_tick_ms: 0,
            show_hint_pill: false,
            settings_color_spec: "auto".to_string(),
            hotkey_paused: false,
            cinema_zoom_active: false,
            zoom_follow_cursor: true,
            zoom_wheel_adjust: true,
            trail_hue: 0.0,
            trail_sub_counter: 0,
            last_render_bounds: ViewportBounds::default(),
        }
    }
}

impl Drop for SpotlightZoomHostOverlay {
    fn drop(&mut self) {
        self.mag_session.end_session();
    }
}

impl SpotlightZoomHostOverlay {
    /// 是否处于聚光灯、电影放大或任意活跃波纹/流光/虚拟光标状态。
    pub fn is_any_active(&self) -> bool {
        self.spotlight.is_active()
            || self.cinema_zoom_active
            || !self.ripples.is_empty()
            || !self.trail.is_empty()
            || !self.rich_ripples.is_empty()
            || !self.rich_trail.is_empty()
            || self.mag_session.needs_virtual_cursor()
    }

    /// 是否需要接收 Channel 2 共享内存键鼠流（覆盖独立点击波纹、独立流光与摇晃寻光标）。
    pub fn needs_input_stream(&self) -> bool {
        if self.spotlight.is_capture_overlay_visible() {
            return false;
        }
        let s = self.spotlight.settings();
        self.is_any_active()
            || (s.enabled
                && (s.click_ripple_enabled || s.mouse_trail_enabled || s.trigger_shake_mouse))
    }

    /// 是否需要主循环推进动画步进（覆盖 FadeIn/Holding/FadeOut、CinemaZoom 弹簧、独立波纹/流光与虚拟光标）。
    pub fn needs_animation_tick(&self) -> bool {
        self.is_any_active()
    }

    /// 跨模块桥接（供 `annotator_overlay`）：电影放大是否处于活跃/推近/拉回状态。
    pub fn is_zoom_active(&self) -> bool {
        self.cinema_zoom_active && self.cinema_zoom.is_active()
    }

    /// 跨模块桥接（供 `annotator_overlay`）：当前实时放大倍率。
    pub fn current_zoom_factor(&self) -> f32 {
        if self.cinema_zoom_active {
            self.zoom_factor.max(1.0)
        } else {
            1.0
        }
    }

    /// 跨模块桥接（供 `annotator_overlay`）：当前 CinemaZoom 逻辑可见桌面视口矩形。
    pub fn visible_logical_viewport_rect(&self) -> Option<RectI> {
        if !self.cinema_zoom_active || self.zoom_factor <= 1.01 {
            return None;
        }
        if let Some(vp) = self.cinema_zoom.visible_viewport() {
            return Some(vp);
        }
        let (pw, ph) = query_primary_screen_size();
        let virt = self.virtual_rect_i();
        let origin = CinemaZoomEngine::compute_zoom_viewport_origin(
            self.smooth_cursor.0 as f64,
            self.smooth_cursor.1 as f64,
            self.zoom_factor,
            pw,
            ph,
            virt,
        );
        Some(CinemaZoomEngine::compute_zoom_visible_viewport_rect(
            origin.x,
            origin.y,
            self.zoom_factor,
            pw,
            ph,
        ))
    }

    /// 跨模块桥接（供 `annotator_overlay`）：落笔画线时锁镜防漂移，松手恢复跟焦。
    pub fn set_follow_cursor_paused(&mut self, paused: bool) {
        self.cinema_zoom.set_follow_cursor_paused(paused);
    }

    /// 更新多屏虚拟桌面包围盒并强制计算 `vw - 1, vh - 1` 安全边界。
    pub fn update_virtual_desktop(&mut self, virtual_rect: RectI, max_tex_dim: i32) {
        self.virtual_bounds = ViewportBounds {
            x: virtual_rect.left,
            y: virtual_rect.top,
            width: virtual_rect.width(),
            height: virtual_rect.height(),
            is_fullscreen: true,
        };
        self.avoidance_bounds = compute_fullscreen_avoidance_bounds(
            virtual_rect,
            virtual_rect,
            max_tex_dim.max(256),
        );
    }

    /// `#554`：向聚光灯同步模态截屏可见状态，防止双击 Ctrl 抢焦及波纹/轨迹乱入截图。
    pub fn sync_capture_modal_visible(&mut self, visible: bool) {
        self.spotlight.set_capture_overlay_visible(visible);
        if visible && self.is_any_active() {
            self.dismiss_spotlight();
        }
    }

    /// 录制快捷键期间静默热键响应。
    #[allow(dead_code)]
    pub fn set_hotkey_paused(&mut self, paused: bool) {
        self.hotkey_paused = paused;
    }

    /// 从 IPC `spotlight.updateSettings` / 配置 JSON 完整同步全部 24 项参数并写回 `SpotlightOverlay`。
    pub fn sync_settings_json(&mut self, params: &serde_json::Value) {
        let mut s: SpotlightSettings = self.spotlight.settings().clone();

        if let Some(v) = params.get("enabled").and_then(|v| v.as_bool()) {
            s.enabled = v;
        }
        if let Some(v) = params.get("triggerDoubleCtrl").and_then(|v| v.as_bool()) {
            s.trigger_double_ctrl = v;
        }
        if let Some(v) = params.get("triggerHotkey").and_then(|v| v.as_str()) {
            s.trigger_hotkey = v.to_string();
        }
        if let Some(v) = params.get("triggerShakeMouse").and_then(|v| v.as_bool()) {
            s.trigger_shake_mouse = v;
        }
        if let Some(v) = params.get("autoBypassFullscreen").and_then(|v| v.as_bool()) {
            s.auto_bypass_fullscreen = v;
        }
        if let Some(mode_raw) = params
            .get("doubleCtrlMode")
            .or_else(|| params.get("double_ctrl_mode"))
            .and_then(|v| v.as_str())
        {
            self.mode = CinemaZoomMode::parse(mode_raw);
            s.double_ctrl_mode = mode_raw.to_string();
        }
        if let Some(radius) = params
            .get("radius")
            .or_else(|| params.get("radiusPx"))
            .or_else(|| params.get("spotlightRadius"))
            .and_then(|v| v.as_f64())
            .or_else(|| {
                params
                    .get("spotlightSize")
                    .and_then(|v| v.as_f64())
                    .map(|diameter| diameter * 0.5)
            })
        {
            let clamped = (radius as f32).clamp(MIN_SPOTLIGHT_RADIUS, MAX_SPOTLIGHT_RADIUS);
            self.target_radius_px = clamped;
            self.radius_px = clamped;
            s.spotlight_size = (clamped * 2.0).round() as i32;
        }
        if let Some(dim) = params
            .get("dimOpacity")
            .or_else(|| params.get("opacity"))
            .or_else(|| params.get("backgroundOpacity"))
            .and_then(|v| v.as_f64())
        {
            let clamped = (dim as f32).clamp(MIN_DIM_OPACITY, MAX_DIM_OPACITY);
            self.target_dim_opacity = clamped;
            self.dim_opacity = clamped;
        }
        if let Some(zoom) = params
            .get("zoomFactor")
            .or_else(|| params.get("cinemaZoomFactor"))
            .or_else(|| params.get("targetZoom"))
            .or_else(|| params.get("zoomLevel"))
            .and_then(|v| v.as_f64())
        {
            let clamped = (zoom as f32).clamp(1.1, MAX_ZOOM_FACTOR);
            self.target_zoom_factor = clamped;
            s.zoom_level = clamped;
        }
        if let Some(follow) = params.get("zoomFollowCursor").and_then(|v| v.as_bool()) {
            self.zoom_follow_cursor = follow;
            s.zoom_follow_cursor = follow;
        }
        if let Some(wheel) = params.get("zoomWheelAdjust").and_then(|v| v.as_bool()) {
            self.zoom_wheel_adjust = wheel;
            s.zoom_wheel_adjust = wheel;
        }
        if let Some(color) = params
            .get("spotlightColor")
            .or_else(|| params.get("color"))
            .and_then(|v| v.as_str())
        {
            let trimmed = color.trim();
            if !trimmed.is_empty() {
                self.settings_color_spec = trimmed.to_string();
                s.spotlight_color = trimmed.to_string();
            }
        }
        if let Some(v) = params.get("animationDurationMs").and_then(|v| v.as_i64()) {
            s.animation_duration_ms = (v as i32).clamp(200, 3000);
        }
        if let Some(v) = params.get("holdDurationMs").and_then(|v| v.as_i64()) {
            s.hold_duration_ms = (v as i32).clamp(0, 60_000);
        }
        if let Some(v) = params.get("shakeThreshold").and_then(|v| v.as_i64()) {
            s.shake_threshold = (v as i32).clamp(3, 20);
        }
        if let Some(v) = params.get("shakeMinDistance").and_then(|v| v.as_i64()) {
            s.shake_min_distance = (v as i32).clamp(100, 2000);
        }
        if let Some(v) = params.get("spotlightAnimStyle").and_then(|v| v.as_str()) {
            s.spotlight_anim_style = v.to_string();
        }
        if let Some(v) = params.get("clickRippleEnabled").and_then(|v| v.as_bool()) {
            s.click_ripple_enabled = v;
        }
        if let Some(v) = params.get("mouseTrailEnabled").and_then(|v| v.as_bool()) {
            s.mouse_trail_enabled = v;
        }
        if let Some(v) = params.get("clickRippleStyle").and_then(|v| v.as_str()) {
            s.click_ripple_style = v.to_string();
        }
        if let Some(v) = params.get("mouseTrailStyle").and_then(|v| v.as_str()) {
            s.mouse_trail_style = v.to_string();
        }
        if let Some(v) = params.get("mouseTrailColorMode").and_then(|v| v.as_str()) {
            s.mouse_trail_color_mode = v.to_string();
        }
        if let Some(v) = params.get("leftClickColor").and_then(|v| v.as_str()) {
            s.left_click_color = v.to_string();
        }
        if let Some(v) = params.get("rightClickColor").and_then(|v| v.as_str()) {
            s.right_click_color = v.to_string();
        }
        if let Some(v) = params.get("middleClickColor").and_then(|v| v.as_str()) {
            s.middle_click_color = v.to_string();
        }
        if let Some(show_hint) = params
            .get("showHint")
            .or_else(|| params.get("showHintPill"))
            .and_then(|v| v.as_bool())
        {
            self.show_hint_pill = show_hint;
        }

        let enabled = s.enabled;
        self.spotlight.update_settings(s);
        self.cinema_zoom.update_config(CinemaZoomConfig {
            target_zoom: self.target_zoom_factor,
            follow_cursor: self.zoom_follow_cursor,
            wheel_adjust: self.zoom_wheel_adjust,
        });

        if !enabled && self.is_any_active() {
            self.dismiss_spotlight();
            return;
        }
        if self.is_any_active() {
            let _ = self.render_spotlight();
            if self.cinema_zoom_active {
                let _ = self.render_cinema_zoom_frame();
            }
        }
    }

    /// 按当前 `/spotlight/doubleCtrlMode` 路由切换聚光灯 / 电影平滑放大（供 M4 热键路由调用）。
    pub fn toggle_by_hotkey(&mut self, cursor_pt: (i32, i32)) -> bool {
        self.toggle_by_hotkey_with_settings(cursor_pt, None)
    }

    /// 原子先同步内联设置再按 `/spotlight/doubleCtrlMode` 切换聚光灯 / 电影平滑放大（消除竞态）。
    #[allow(dead_code)]
    pub fn toggle_by_hotkey_with_settings(
        &mut self,
        cursor_pt: (i32, i32),
        inline_settings: Option<&serde_json::Value>,
    ) -> bool {
        if self.spotlight.is_spotlight_showing() || self.cinema_zoom_active {
            self.dismiss_spotlight();
            return false;
        }
        if let Some(cfg) = inline_settings {
            self.sync_settings_json(cfg);
        }
        if self.hotkey_paused || self.spotlight.is_capture_overlay_visible() {
            return false;
        }
        self.cursor_pt = cursor_pt;
        self.smooth_cursor = (cursor_pt.0 as f32, cursor_pt.1 as f32);
        match self.mode {
            CinemaZoomMode::Spotlight => self.trigger_spotlight(cursor_pt, false),
            CinemaZoomMode::CinemaZoom | CinemaZoomMode::CinemaZoomRing => {
                let ts = now_epoch_ms();
                self.spotlight.enter_cinema_zoom_companion(
                    cursor_pt,
                    self.mode.is_ring_companion(),
                    ts,
                );
                let target = self.target_zoom_factor.clamp(1.2, MAX_ZOOM_FACTOR);
                let _ = self.trigger_cinema_zoom(target);
                true
            }
        }
    }

    /// 触发全屏聚光灯（FocusAssist 避让尺寸 `vw - 1, vh - 1`）。
    pub fn trigger_spotlight(&mut self, cursor_pt: (i32, i32), fullscreen_bypass: bool) -> bool {
        if self.hotkey_paused {
            return false;
        }
        let caps = OverlayThemeHub::global().capabilities();
        let ts = now_epoch_ms();
        let ok = self
            .spotlight
            .trigger(cursor_pt, ts, fullscreen_bypass, caps.reduced_motion);
        if ok {
            self.cursor_pt = cursor_pt;
            self.smooth_cursor = (cursor_pt.0 as f32, cursor_pt.1 as f32);
            self.last_tick_ms = ts;
            self.ripples.clear();
            self.trail.clear();
            let _ = self.render_spotlight();
            self.notify_state_changed();
        }
        ok
    }

    fn avoidance_rect(&self) -> RectI {
        RectI::new(
            self.avoidance_bounds.x,
            self.avoidance_bounds.y,
            self.avoidance_bounds.x + self.avoidance_bounds.width.max(1),
            self.avoidance_bounds.y + self.avoidance_bounds.height.max(1),
        )
    }

    fn virtual_rect_i(&self) -> RectI {
        RectI::new(
            self.virtual_bounds.x,
            self.virtual_bounds.y,
            self.virtual_bounds.x + self.virtual_bounds.width.max(1),
            self.virtual_bounds.y + self.virtual_bounds.height.max(1),
        )
    }

    /// 计算当前帧 `Tools3000_SpotlightOverlay` 精确物理视口：
    /// - 全屏暗幕态：严格 `(vw - 1, vh - 1)` 专注助手避让；
    /// - 仅波纹/轨迹/伴随光环/Track 2 虚拟光标：严格走 64px 量化滞回局部最小包围盒（绝不建全屏窗）。
    pub fn compute_current_render_bounds(&mut self) -> ViewportBounds {
        let virt = self.virtual_rect_i();
        let nearest = query_nearest_monitor_rect(self.cursor_pt, virt);
        let dpi_scale = overlay_effective_scale_for_point(self.cursor_pt);

        let vc_rect = if self.mag_session.needs_virtual_cursor() {
            let pad = (48.0 * dpi_scale).ceil() as i32;
            Some(RectI::new(
                self.cursor_pt.0 - pad,
                self.cursor_pt.1 - pad,
                self.cursor_pt.0 + pad,
                self.cursor_pt.1 + pad,
            ))
        } else {
            None
        };

        let mut extra_ripples: Vec<(i32, i32, f32)> =
            Vec::with_capacity(self.ripples.len() + self.rich_ripples.len());
        for r in &self.ripples {
            extra_ripples.push((r.x, r.y, r.max_radius));
        }
        for r in &self.rich_ripples {
            extra_ripples.push((r.x, r.y, r.max_radius));
        }

        let mut extra_trail: Vec<(i32, i32, f32)> =
            Vec::with_capacity(self.trail.len() + self.rich_trail.len());
        for p in &self.trail {
            extra_trail.push((p.x, p.y, p.size));
        }
        for p in &self.rich_trail {
            extra_trail.push((p.x, p.y, p.size));
        }

        let bounds = self.spotlight.calculate_viewport_bounds_with_extras(
            virt,
            nearest,
            dpi_scale,
            DEFAULT_MAX_TEXTURE_DIM,
            vc_rect,
            &extra_ripples,
            &extra_trail,
        );
        self.last_render_bounds = bounds;
        bounds
    }

    /// 构造纯函数 D2D 聚光灯场景描述（向后兼容旧版 `SpotlightRenderScene` 签名）。
    #[allow(dead_code)]
    pub fn build_spotlight_scene(&self, now_ms: u64) -> SpotlightRenderScene {
        let rect = if self.last_render_bounds.is_valid() {
            RectI::new(
                self.last_render_bounds.x,
                self.last_render_bounds.y,
                self.last_render_bounds.right(),
                self.last_render_bounds.bottom(),
            )
        } else {
            self.avoidance_rect()
        };
        self.build_spotlight_scene_ex_for_rect(now_ms, rect).base
    }

    pub(crate) fn build_spotlight_scene_ex_for_rect(
        &self,
        now_ms: u64,
        rect: RectI,
    ) -> SpotlightRenderSceneEx {
        let w = rect.width().max(1) as f32;
        let h = rect.height().max(1) as f32;
        let cx = self.smooth_cursor.0 - rect.left as f32;
        let cy = self.smooth_cursor.1 - rect.top as f32;
        let accent_id = OverlayThemeHub::global().snapshot().accent_id;
        let ui_scale = overlay_effective_scale_for_point(self.cursor_pt);
        let settings = self.spotlight.settings();

        let local_ripples: Vec<ClickRipple> = self
            .ripples
            .iter()
            .map(|r| ClickRipple {
                x: r.x - rect.left,
                y: r.y - rect.top,
                ..r.clone()
            })
            .collect();
        let local_trail: Vec<TrailParticle> = self
            .trail
            .iter()
            .map(|p| TrailParticle {
                x: p.x - rect.left,
                y: p.y - rect.top,
                ..p.clone()
            })
            .collect();
        let local_rich_ripples: Vec<RichClickRipple> = self
            .rich_ripples
            .iter()
            .map(|r| RichClickRipple {
                x: r.x - rect.left,
                y: r.y - rect.top,
                ..r.clone()
            })
            .collect();
        let local_rich_trail: Vec<RichTrailParticle> = self
            .rich_trail
            .iter()
            .map(|p| RichTrailParticle {
                x: p.x - rect.left,
                y: p.y - rect.top,
                ..p.clone()
            })
            .collect();

        let render_virtual_cursor = self.mag_session.needs_virtual_cursor();
        let mut virtual_cursor_handle = 0usize;
        if render_virtual_cursor {
            let mut ci = CURSORINFO {
                cbSize: std::mem::size_of::<CURSORINFO>() as u32,
                ..Default::default()
            };
            if unsafe { GetCursorInfo(&mut ci) }.is_ok() && !ci.hCursor.0.is_null() {
                virtual_cursor_handle = ci.hCursor.0 as usize;
            }
        }

        let ring_only_mode = self.spotlight.ring_only_mode()
            || (self.cinema_zoom_active && self.mode.is_ring_companion());
        let cinema_zoom_cursor_only = self.spotlight.cinema_zoom_cursor_only()
            || (self.cinema_zoom_active && !ring_only_mode);

        let base = SpotlightRenderScene {
            canvas_size: (w, h),
            center_local: (cx, cy),
            radius_px: self.radius_px.clamp(MIN_SPOTLIGHT_RADIUS, MAX_SPOTLIGHT_RADIUS),
            dim_opacity: self.dim_opacity.clamp(MIN_DIM_OPACITY, MAX_DIM_OPACITY),
            anim_alpha: self.spotlight.current_alpha(),
            focus_progress: self.spotlight.focus_progress(),
            anim_state: self.spotlight.anim_state(),
            ring_only_mode,
            cinema_zoom_level: if self.cinema_zoom_active {
                self.zoom_factor.max(1.05)
            } else {
                1.0
            },
            spotlight_color_spec: self.settings_color_spec.clone(),
            accent_id,
            ui_scale,
            now_ms,
            ripples: local_ripples,
            trail: local_trail,
            show_hint_pill: self.show_hint_pill,
            clear_transparent: true,
        };
        SpotlightRenderSceneEx {
            base,
            scale_pulse: self.spotlight.scale_pulse(),
            reticle_angle: self.spotlight.reticle_angle(),
            hold_start_ms: self.spotlight.hold_start_ms(),
            spotlight_anim_style: settings.spotlight_anim_style.clone(),
            mouse_trail_style: settings.mouse_trail_style.clone(),
            mouse_trail_color_mode: settings.mouse_trail_color_mode.clone(),
            cinema_zoom_cursor_only,
            bounds_origin: (rect.left, rect.top),
            rich_ripples: local_rich_ripples,
            rich_trail: local_rich_trail,
            render_virtual_cursor,
            virtual_cursor_screen_pos: self.cursor_pt,
            virtual_cursor_handle,
        }
    }

    /// 绘制并呈递 `Tools3000_SpotlightOverlay`（强制 `click_through = true, no_activate = true`，0 抢焦）。
    pub fn render_spotlight(&mut self) -> Result<(), String> {
        let bounds = self.compute_current_render_bounds();
        if !bounds.is_valid() {
            if self.hwnd_raw != 0 {
                hide_native_window("spotlight_overlay", self.hwnd_raw);
            }
            return Ok(());
        }
        let rect = RectI::new(bounds.x, bounds.y, bounds.right(), bounds.bottom());
        let hwnd = ensure_dcomp_popup_window(
            &mut self.hwnd_raw,
            CLASS_SPOTLIGHT_OVERLAY,
            "Tools3000 Spotlight",
            Some(spotlight_wnd_proc),
            IDC_ARROW,
            rect,
            true,
            true,
            false,
            0,
        )?;
        // 严禁调用 SetForegroundWindow：保持无侵入聚焦，底层 IDE/浏览器/PPT 全程可正常交互
        let now_ms = now_epoch_ms();
        let scene = self.build_spotlight_scene_ex_for_rect(now_ms, rect);
        present_dcomp_or_layered_d2d_window(
            OverlaySurfaceTier::DynamicSwapChain,
            "spotlight_overlay",
            hwnd,
            rect,
            0,
            255,
            true,
            None,
            |gfx, rt, palette, _style| {
                let i18n = OverlayI18n::global();
                render_spotlight_scene_ex_d2d(gfx, rt, &scene, palette, i18n);
            },
        )
    }

    /// 触发电影级平滑交互放大（按需惰性加载 `Magnification.dll` + 硬件平滑 + 临界阻尼弹簧）。
    pub fn trigger_cinema_zoom(&mut self, zoom_factor: f32) -> Result<(), String> {
        let clamped_zoom = zoom_factor.clamp(1.1, MAX_ZOOM_FACTOR);
        self.target_zoom_factor = clamped_zoom;
        let caps = OverlayThemeHub::global().capabilities();
        self.cinema_zoom_active = true;
        let cfg = CinemaZoomConfig {
            target_zoom: clamped_zoom,
            follow_cursor: self.zoom_follow_cursor,
            wheel_adjust: self.zoom_wheel_adjust,
        };
        self.cinema_zoom.activate(self.cursor_pt, cfg);
        self.spotlight.set_cinema_zoom_active(true);
        self.last_tick_ms = now_epoch_ms();

        let (pw, ph) = query_primary_screen_size();
        let virt = self.virtual_rect_i();
        let first_step = self.cinema_zoom.step_frame(
            0.016,
            self.cursor_pt,
            pw,
            ph,
            virt,
            caps.reduced_motion,
        );
        self.zoom_factor = first_step
            .map(|(_, z)| z)
            .unwrap_or_else(|| if caps.reduced_motion { clamped_zoom } else { 1.15 });

        let mag_ok = self.mag_session.begin_session();
        if !mag_ok {
            let excludes = [
                HWND(self.hwnd_raw as *mut _),
                HWND(self.zoom_hwnd_raw as *mut _),
            ];
            self.desktop_snapshot = capture_desktop_excluding_overlays(virt, &excludes);
        } else {
            self.desktop_snapshot = None;
            let origin = first_step.map(|(o, _)| o).unwrap_or_else(|| {
                CinemaZoomEngine::compute_zoom_viewport_origin(
                    self.smooth_cursor.0 as f64,
                    self.smooth_cursor.1 as f64,
                    self.zoom_factor,
                    pw,
                    ph,
                    virt,
                )
            });
            let _ = self
                .mag_session
                .apply_transform(self.zoom_factor, origin.x, origin.y, pw, ph);
        }

        if self.spotlight.anim_state() == SpotlightAnimState::Idle {
            self.spotlight.enter_cinema_zoom_companion(
                self.cursor_pt,
                self.mode.is_ring_companion(),
                self.last_tick_ms,
            );
        }
        let _ = self.render_spotlight();
        self.render_cinema_zoom_frame()?;
        self.notify_state_changed();
        Ok(())
    }

    /// 渲染 `Tools3000_CinemaZoomOverlay`：
    /// - 硬件 Magnification 活跃态：仅按角标胶囊局部尺寸（停靠逻辑可见视口右上角）创建轻量局部窗，绝不建多余全屏窗；
    /// - 软件降级态：全屏尺寸绘制桌面放大底图 + 角标。
    pub fn render_cinema_zoom_frame(&mut self) -> Result<(), String> {
        let hardware_mag = self.mag_session.is_initialized();
        let snap = OverlayThemeHub::global().snapshot();
        let zoom_val = self.zoom_factor.clamp(MIN_ZOOM_FACTOR, MAX_ZOOM_FACTOR);

        if hardware_mag {
            let anchor_vp = self
                .visible_logical_viewport_rect()
                .unwrap_or_else(|| self.avoidance_rect());
            let scale = overlay_effective_scale_for_point((
                anchor_vp.right - 120,
                anchor_vp.top + 32,
            ))
            .clamp(0.85, 3.0);
            let badge_w = (196.0 * scale).round() as i32;
            let badge_h = (38.0 * scale).round() as i32;
            let pad = (6.0 * scale).round() as i32;
            let win_w = badge_w + pad * 2;
            let win_h = badge_h + pad * 2;
            let win_x = (anchor_vp.right - win_w - (16.0 * scale).round() as i32)
                .max(anchor_vp.left + (8.0 * scale).round() as i32);
            let win_y = anchor_vp.top + (14.0 * scale).round() as i32;
            let rect = RectI::from_xywh(win_x, win_y, win_w, win_h);
            let hwnd = ensure_layered_popup_window(
                &mut self.zoom_hwnd_raw,
                CLASS_CINEMA_ZOOM_OVERLAY,
                "Tools3000 CinemaZoom",
                Some(spotlight_wnd_proc),
                IDC_ARROW,
                rect,
                true,
                true,
                true,
                0,
            )?;
            let bq = make_backdrop_query(rect, &snap);
            present_layered_glass_d2d_window(
                "cinema_zoom_overlay",
                hwnd,
                rect,
                0,
                255,
                true,
                Some(&bq),
                |gfx, rt, palette, floating_style, backdrop| {
                    let i18n = OverlayI18n::global();
                    let badge_rect =
                        RectF::from_xywh(pad as f32, pad as f32, badge_w as f32, badge_h as f32);
                    render_cinemazoom_badge_d2d(
                        gfx,
                        rt,
                        badge_rect,
                        zoom_val,
                        palette,
                        floating_style,
                        backdrop,
                        i18n,
                    );
                },
            )?;
            self.ensure_spotlight_above_zoom_zorder();
            return Ok(());
        }

        // 软件降级桌面采样放大路径
        let rect = self.avoidance_rect();
        let hwnd = ensure_layered_popup_window(
            &mut self.zoom_hwnd_raw,
            CLASS_CINEMA_ZOOM_OVERLAY,
            "Tools3000 CinemaZoom",
            Some(spotlight_wnd_proc),
            IDC_ARROW,
            rect,
            true,
            true,
            true,
            0,
        )?;
        let snapshot = self.desktop_snapshot.clone();
        let cursor_local = (
            (self.smooth_cursor.0 - rect.left as f32).clamp(0.0, rect.width().max(1) as f32),
            (self.smooth_cursor.1 - rect.top as f32).clamp(0.0, rect.height().max(1) as f32),
        );
        let w = rect.width().max(1) as f32;
        let h = rect.height().max(1) as f32;
        let dst_rect = RectF::new(0.0, 0.0, w, h);

        present_layered_glass_d2d_window(
            "cinema_zoom_overlay",
            hwnd,
            rect,
            0,
            255,
            true,
            None,
            |gfx, rt, palette, floating_style, backdrop| {
                let i18n = OverlayI18n::global();
                render_cinemazoom_scene_d2d(
                    gfx,
                    rt,
                    snapshot.as_ref(),
                    dst_rect,
                    cursor_local,
                    zoom_val,
                    palette,
                    floating_style,
                    backdrop,
                    i18n,
                );
            },
        )?;
        self.ensure_spotlight_above_zoom_zorder();
        Ok(())
    }

    fn ensure_spotlight_above_zoom_zorder(&self) {
        if self.hwnd_raw == 0 || self.zoom_hwnd_raw == 0 {
            return;
        }
        let spot_hwnd = HWND(self.hwnd_raw as *mut _);
        let zoom_hwnd = HWND(self.zoom_hwnd_raw as *mut _);
        unsafe {
            if IsWindow(Some(spot_hwnd)).as_bool() && IsWindow(Some(zoom_hwnd)).as_bool() {
                let _ = SetWindowPos(
                    spot_hwnd,
                    Some(HWND_TOPMOST),
                    0,
                    0,
                    0,
                    0,
                    SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE,
                );
                let _ = SetWindowPos(
                    zoom_hwnd,
                    Some(spot_hwnd),
                    0,
                    0,
                    0,
                    0,
                    SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE,
                );
            }
        }
    }

    /// `Ctrl + 滚轮` 调整电影级放大倍率（受 `zoom_wheel_adjust` 控制）。
    pub fn adjust_zoom_by_wheel(&mut self, wheel_delta: i16) -> f32 {
        if !self.cinema_zoom_active || !self.zoom_wheel_adjust {
            return self.target_zoom_factor;
        }
        self.cinema_zoom.adjust_zoom_by_wheel(wheel_delta as i32);
        let next = self.cinema_zoom.current_target_zoom();
        self.target_zoom_factor = next;
        let caps = OverlayThemeHub::global().capabilities();
        if caps.reduced_motion {
            self.zoom_factor = next;
        }
        next
    }

    /// `Ctrl + 0` 复位至用户配置的 `zoomLevel`（绝不硬编码 2.0x）。
    pub fn reset_zoom_to_configured(&mut self) {
        if !self.cinema_zoom_active {
            return;
        }
        self.cinema_zoom.reset_zoom_to_configured();
        let next = self.cinema_zoom.configured_target_zoom();
        self.target_zoom_factor = next;
        if OverlayThemeHub::global().capabilities().reduced_motion {
            self.zoom_factor = next;
        }
    }

    /// 滚轮调整聚光灯开孔半径。
    pub fn adjust_radius_by_wheel(&mut self, wheel_delta: i16) -> f32 {
        let steps = wheel_delta as f32 / 120.0;
        let next = (self.target_radius_px + steps * WHEEL_RADIUS_STEP)
            .clamp(MIN_SPOTLIGHT_RADIUS, MAX_SPOTLIGHT_RADIUS);
        self.target_radius_px = next;
        let caps = OverlayThemeHub::global().capabilities();
        if caps.reduced_motion {
            self.radius_px = next;
        }
        next
    }

    /// `Alt + 滚轮` 调整背景暗幕不透明度。
    pub fn adjust_dim_opacity_by_wheel(&mut self, wheel_delta: i16) -> f32 {
        let steps = wheel_delta as f32 / 120.0;
        let next = (self.target_dim_opacity + steps * WHEEL_DIM_STEP)
            .clamp(MIN_DIM_OPACITY, MAX_DIM_OPACITY);
        self.target_dim_opacity = next;
        let caps = OverlayThemeHub::global().capabilities();
        if caps.reduced_motion {
            self.dim_opacity = next;
        }
        next
    }

    /// 记录一次鼠标点击水波纹（兼容左/右/中键独立配色与 9 款风格微粒）。
    pub fn push_click_ripple(&mut self, pt: (i32, i32), is_right: bool) {
        self.push_click_ripple_button(pt, if is_right { 1 } else { 0 });
    }

    /// 按按键编号记录点击水波纹（`0=左键, 1=右键, 2=中键`）。
    pub fn push_click_ripple_button(&mut self, pt: (i32, i32), button: u8) {
        let now = now_epoch_ms();
        let dpi_scale = overlay_effective_scale_for_point(pt);
        let settings = self.spotlight.settings();
        let color = match button {
            1 => settings.right_click_color.as_str(),
            2 => settings.middle_click_color.as_str(),
            _ => settings.left_click_color.as_str(),
        };
        let style = settings.click_ripple_style.as_str();
        let rich = build_rich_click_ripple(POINT { x: pt.0, y: pt.1 }, now, dpi_scale, style, color);
        self.rich_ripples.push(rich);
        // 兼容旧单测读取 self.ripples
        self.ripples.push(ClickRipple {
            x: pt.0,
            y: pt.1,
            start_ms: now,
            max_radius: if button == 1 { 90.0 } else { 72.0 },
            duration_ms: RIPPLE_LIFETIME_MS as f32,
        });
    }

    /// 按 `main:processMouseMoveLocked` 风格步进阈值采样 9 款鼠标流光粒子。
    fn sample_mouse_trail_particle(&mut self, pt: (i32, i32), now_ms: u64) {
        let dpi_scale = overlay_effective_scale_for_point(pt);
        let style = self.spotlight.settings().mouse_trail_style.clone();
        let color = self.spotlight.settings().spotlight_color.clone();

        let dist = if let Some(last) = self.rich_trail.last() {
            let dx = (pt.0 - last.x) as f32;
            let dy = (pt.1 - last.y) as f32;
            (dx * dx + dy * dy).sqrt()
        } else {
            100.0 * dpi_scale
        };

        let base_threshold = match style.as_str() {
            "aurora_ribbon" => 10.0,
            "sonar_pulses" => 36.0,
            "classic_comet" => 6.0,
            "quantum_lens" => 20.0,
            "tesla_arc" => 16.0,
            "zen_ink" => 14.0,
            "blueprint_grid" => 32.0,
            "morning_dew" => 26.0,
            _ => 28.0, // stardust_orbs
        };
        if dist < base_threshold * dpi_scale {
            return;
        }

        match style.as_str() {
            "stardust_orbs" => {
                self.trail_hue = (self.trail_hue + 18.0) % 360.0;
                self.rich_trail.push(RichTrailParticle {
                    x: pt.0,
                    y: pt.1,
                    time_ms: now_ms,
                    kind: TrailParticleKind::OrbMain,
                    size: 7.2 * dpi_scale,
                    duration_ms: 280.0,
                    color: color.clone(),
                    hue: self.trail_hue,
                    extra: 0.0,
                });
                self.trail_sub_counter = self.trail_sub_counter.wrapping_add(1);
                let ang = (((self.trail_sub_counter * 73) % 360) as f32).to_radians();
                let off_d = (5.0 + ((self.trail_sub_counter * 5) % 4) as f32) * dpi_scale;
                self.rich_trail.push(RichTrailParticle {
                    x: pt.0 + (ang.cos() * off_d) as i32,
                    y: pt.1 + (ang.sin() * off_d) as i32,
                    time_ms: now_ms,
                    kind: TrailParticleKind::Sparklet,
                    size: 2.0 * dpi_scale,
                    duration_ms: 210.0,
                    color: color.clone(),
                    hue: (self.trail_hue + 12.0) % 360.0,
                    extra: 0.0,
                });
                if self.trail_sub_counter.is_multiple_of(2) {
                    self.rich_trail.push(RichTrailParticle {
                        x: pt.0 - (ang.cos() * 3.0 * dpi_scale) as i32,
                        y: pt.1 - (ang.sin() * 3.0 * dpi_scale) as i32,
                        time_ms: now_ms,
                        kind: TrailParticleKind::OrbSub,
                        size: 4.0 * dpi_scale,
                        duration_ms: 240.0,
                        color,
                        hue: (self.trail_hue + 350.0) % 360.0,
                        extra: 0.0,
                    });
                }
            }
            "aurora_ribbon" => {
                self.trail_hue = (self.trail_hue + 6.0) % 360.0;
                self.rich_trail.push(RichTrailParticle {
                    x: pt.0,
                    y: pt.1,
                    time_ms: now_ms,
                    kind: TrailParticleKind::RibbonNode,
                    size: 2.2 * dpi_scale,
                    duration_ms: 300.0,
                    color,
                    hue: self.trail_hue,
                    extra: 0.0,
                });
            }
            "sonar_pulses" => {
                self.trail_hue = (self.trail_hue + 38.0) % 360.0;
                self.rich_trail.push(RichTrailParticle {
                    x: pt.0,
                    y: pt.1,
                    time_ms: now_ms,
                    kind: TrailParticleKind::SonarRing,
                    size: 16.0 * dpi_scale,
                    duration_ms: 360.0,
                    color,
                    hue: self.trail_hue,
                    extra: 0.0,
                });
            }
            "quantum_lens" => {
                self.trail_hue = (self.trail_hue + 24.0) % 360.0;
                let extra = ((self.rich_trail.len() * 45) % 360) as f32;
                self.rich_trail.push(RichTrailParticle {
                    x: pt.0,
                    y: pt.1,
                    time_ms: now_ms,
                    kind: TrailParticleKind::QuantumOrb,
                    size: 8.0 * dpi_scale,
                    duration_ms: 320.0,
                    color,
                    hue: self.trail_hue,
                    extra,
                });
            }
            "tesla_arc" => {
                self.trail_hue = (self.trail_hue + 15.0) % 360.0;
                self.trail_sub_counter = self.trail_sub_counter.wrapping_add(1);
                let jitter = ((self.trail_sub_counter.wrapping_mul(11) % 14) as i32 - 7) as f32;
                self.rich_trail.push(RichTrailParticle {
                    x: pt.0,
                    y: pt.1,
                    time_ms: now_ms,
                    kind: TrailParticleKind::TeslaBolt,
                    size: 2.0 * dpi_scale,
                    duration_ms: 220.0,
                    color,
                    hue: self.trail_hue,
                    extra: jitter * dpi_scale,
                });
            }
            "zen_ink" => {
                self.trail_hue = (self.trail_hue + 8.0) % 360.0;
                let sz = ((14.0 - (dist / dpi_scale) * 0.25) * dpi_scale)
                    .clamp(3.0 * dpi_scale, 12.0 * dpi_scale);
                self.rich_trail.push(RichTrailParticle {
                    x: pt.0,
                    y: pt.1,
                    time_ms: now_ms,
                    kind: TrailParticleKind::InkStroke,
                    size: sz,
                    duration_ms: 400.0,
                    color,
                    hue: self.trail_hue,
                    extra: 0.0,
                });
            }
            "blueprint_grid" => {
                self.trail_hue = (self.trail_hue + 12.0) % 360.0;
                self.rich_trail.push(RichTrailParticle {
                    x: pt.0,
                    y: pt.1,
                    time_ms: now_ms,
                    kind: TrailParticleKind::GridRuler,
                    size: 14.0 * dpi_scale,
                    duration_ms: 300.0,
                    color,
                    hue: self.trail_hue,
                    extra: 0.0,
                });
            }
            "morning_dew" => {
                self.trail_hue = (self.trail_hue + 20.0) % 360.0;
                let sz = (5.5 + ((self.rich_trail.len() % 3) as f32) * 1.5) * dpi_scale;
                self.rich_trail.push(RichTrailParticle {
                    x: pt.0,
                    y: pt.1,
                    time_ms: now_ms,
                    kind: TrailParticleKind::DewBubble,
                    size: sz,
                    duration_ms: 350.0,
                    color,
                    hue: self.trail_hue,
                    extra: 0.0,
                });
            }
            _ => {
                self.trail_hue = (self.trail_hue + 12.0) % 360.0;
                self.rich_trail.push(RichTrailParticle {
                    x: pt.0,
                    y: pt.1,
                    time_ms: now_ms,
                    kind: TrailParticleKind::CometDot,
                    size: 8.5 * dpi_scale,
                    duration_ms: 360.0,
                    color,
                    hue: self.trail_hue,
                    extra: 0.0,
                });
            }
        }
        if self.rich_trail.len() > MAX_TRAIL_PARTICLES {
            let excess = self.rich_trail.len() - MAX_TRAIL_PARTICLES;
            self.rich_trail.drain(0..excess);
        }
    }

    /// 启动 CinemaZoom 平滑拉回（若已在 `ZoomingOut` 再次调用则立刻急停复位）。
    pub fn request_zoom_out(&mut self) {
        if !self.cinema_zoom_active {
            self.dismiss_spotlight();
            return;
        }
        let caps = OverlayThemeHub::global().capabilities();
        if caps.reduced_motion
            || self.cinema_zoom.phase() == CinemaZoomPhase::ZoomingOut
            || !self.mag_session.is_initialized()
        {
            self.dismiss_spotlight();
            return;
        }
        self.cinema_zoom.dismiss(false);
        self.spotlight.on_cinema_zoom_ended(now_epoch_ms());
    }

    /// 推进聚光灯主动画状态机、CinemaZoom 临界阻尼弹簧与波纹/流光生命周期。
    pub fn tick_animation(&mut self) -> bool {
        if !self.is_any_active() {
            return false;
        }
        let now = now_epoch_ms();
        let prev = if self.last_tick_ms == 0 {
            now.saturating_sub(16)
        } else {
            self.last_tick_ms
        };
        let dt_ms = now.saturating_sub(prev).clamp(1, 100);
        let dt_sec = dt_ms as f32 / 1000.0;
        self.last_tick_ms = now;

        let caps = OverlayThemeHub::global().capabilities();
        let mut dirty = false;

        // 1. 核心修复：每帧推进 SpotlightOverlay::tick（彻底消除 FadeIn 首帧 0.05 卡死与 holdDurationMs 失效）
        let prev_state = self.spotlight.anim_state();
        let prev_alpha = self.spotlight.current_alpha();
        let prev_focus = self.spotlight.focus_progress();
        let prev_reticle = self.spotlight.reticle_angle();
        self.spotlight.set_target_pos(self.cursor_pt);
        let _ = self.spotlight.tick(now, caps.reduced_motion);
        if self.spotlight.anim_state() != prev_state
            || (self.spotlight.current_alpha() - prev_alpha).abs() > 0.001
            || (self.spotlight.focus_progress() - prev_focus).abs() > 0.001
            || (self.spotlight.reticle_angle() - prev_reticle).abs() > 0.05
        {
            dirty = true;
        }
        // Holding 态带有常驻波纹/呼吸的动效需持续渲染
        if self.spotlight.anim_state() == SpotlightAnimState::Holding
            && !self.spotlight.ring_only_mode()
            && !self.spotlight.cinema_zoom_cursor_only()
            && matches!(
                self.spotlight.settings().spotlight_anim_style.as_str(),
                "tactical_sonar" | "aurora_ripple"
            )
        {
            dirty = true;
        }

        // 2. 光标/半径/暗幕平滑插值
        let tx = self.cursor_pt.0 as f32;
        let ty = self.cursor_pt.1 as f32;
        if caps.reduced_motion {
            if (self.smooth_cursor.0 - tx).abs() > 0.25 || (self.smooth_cursor.1 - ty).abs() > 0.25
            {
                self.smooth_cursor = (tx, ty);
                dirty = true;
            }
            if (self.radius_px - self.target_radius_px).abs() > 0.25 {
                self.radius_px = self.target_radius_px;
                dirty = true;
            }
            if (self.dim_opacity - self.target_dim_opacity).abs() > 0.002 {
                self.dim_opacity = self.target_dim_opacity;
                dirty = true;
            }
        } else {
            let nx = exp_damp_f32(self.smooth_cursor.0, tx, 22.0, dt_sec);
            let ny = exp_damp_f32(self.smooth_cursor.1, ty, 22.0, dt_sec);
            if (nx - self.smooth_cursor.0).abs() > 0.2 || (ny - self.smooth_cursor.1).abs() > 0.2 {
                self.smooth_cursor = (nx, ny);
                dirty = true;
            }
            let nr = exp_damp_f32(self.radius_px, self.target_radius_px, 18.0, dt_sec);
            if (nr - self.radius_px).abs() > 0.2 {
                self.radius_px = nr;
                dirty = true;
            }
            let nd = exp_damp_f32(self.dim_opacity, self.target_dim_opacity, 16.0, dt_sec);
            if (nd - self.dim_opacity).abs() > 0.0015 {
                self.dim_opacity = nd;
                dirty = true;
            }
        }

        // 3. CinemaZoom 临界阻尼弹簧 + 24% 中心死区跟焦 + 主屏基准 + ZoomingOut 平滑收尾
        if self.cinema_zoom_active {
            let (pw, ph) = query_primary_screen_size();
            let virt = self.virtual_rect_i();
            if let Some((origin, next_z)) = self.cinema_zoom.step_frame(
                dt_sec as f64,
                self.cursor_pt,
                pw,
                ph,
                virt,
                caps.reduced_motion,
            ) {
                if (next_z - self.zoom_factor).abs() > 0.002
                    || self.cinema_zoom.phase() != CinemaZoomPhase::Active
                    || self.mag_session.needs_virtual_cursor()
                {
                    dirty = true;
                }
                self.zoom_factor = next_z;
                if self.mag_session.is_initialized() {
                    let _ = self
                        .mag_session
                        .apply_transform(next_z, origin.x, origin.y, pw, ph);
                }
            } else {
                // ZoomingOut 已平滑归零至 1.0x -> 完整收尾并联动清理画板激光笔
                self.dismiss_spotlight();
                return false;
            }
        }

        // 4. 清理过期波纹与轨迹粒子
        let before_ripples = self.ripples.len() + self.rich_ripples.len();
        self.ripples
            .retain(|r| (now.saturating_sub(r.start_ms) as f32) < r.duration_ms);
        self.rich_ripples
            .retain(|r| (now.saturating_sub(r.start_ms) as f32) < r.duration_ms);
        let before_trail = self.trail.len() + self.rich_trail.len();
        self.trail
            .retain(|p| (now.saturating_sub(p.time_ms) as f32) < p.duration_ms);
        self.rich_trail
            .retain(|p| (now.saturating_sub(p.time_ms) as f32) < p.duration_ms);
        let after_ripples = self.ripples.len() + self.rich_ripples.len();
        let after_trail = self.trail.len() + self.rich_trail.len();
        if after_ripples != before_ripples
            || after_trail != before_trail
            || after_ripples > 0
            || after_trail > 0
        {
            dirty = true;
        }

        // 5. 若全部特效与聚光灯均已退场，自动隐藏窗口并释放缓冲
        if !self.is_any_active() {
            if self.hwnd_raw != 0 {
                hide_native_window("spotlight_overlay", self.hwnd_raw);
            }
            if self.zoom_hwnd_raw != 0 {
                hide_native_window("cinema_zoom_overlay", self.zoom_hwnd_raw);
            }
            self.notify_state_changed();
            return false;
        }

        if dirty {
            let _ = self.render_spotlight();
            if self.cinema_zoom_active {
                let _ = self.render_cinema_zoom_frame();
            }
        }

        dirty
            || matches!(
                self.spotlight.anim_state(),
                SpotlightAnimState::FadeIn | SpotlightAnimState::FadeOut
            )
            || (self.cinema_zoom_active && self.cinema_zoom.phase() != CinemaZoomPhase::Active)
            || after_ripples > 0
            || after_trail > 0
    }

    /// 消费来自 P1 主进程的共享内存键鼠输入流事件（支持独立波纹/流光/摇晃寻光标/分层 Esc 栈）。
    pub fn consume_stream_events(&mut self, slots: &[InputStreamSlot]) {
        if slots.is_empty() || self.spotlight.is_capture_overlay_visible() {
            return;
        }
        let now = now_epoch_ms();
        let mut dirty = false;
        let is_pure_modifier = |vk: u16| -> bool {
            matches!(
                vk,
                v if v == VK_CONTROL.0
                    || v == VK_LCONTROL.0
                    || v == VK_RCONTROL.0
                    || v == VK_SHIFT.0
                    || v == VK_LSHIFT.0
                    || v == VK_RSHIFT.0
                    || v == VK_MENU.0
                    || v == VK_LMENU.0
                    || v == VK_RMENU.0
                    || v == VK_LWIN.0
                    || v == VK_RWIN.0
            )
        };

        let settings_snapshot = self.spotlight.settings().clone();
        let bypass_fullscreen = settings_snapshot.auto_bypass_fullscreen
            && !self.spotlight.is_spotlight_showing()
            && !self.cinema_zoom_active
            && is_foreground_exclusive_fullscreen();

        for slot in slots {
            if slot.event_kind == InputStreamEventKind::MouseMove as u32 {
                self.cursor_pt = (slot.x, slot.y);
                let dpi_scale = overlay_effective_scale_for_point(self.cursor_pt);
                if settings_snapshot.enabled
                    && settings_snapshot.mouse_trail_enabled
                    && !bypass_fullscreen
                {
                    self.sample_mouse_trail_particle(self.cursor_pt, now);
                    dirty = true;
                }
                if settings_snapshot.enabled
                    && settings_snapshot.trigger_shake_mouse
                    && self.spotlight.anim_state() == SpotlightAnimState::Idle
                    && !self.cinema_zoom_active
                    && !bypass_fullscreen
                {
                    let btn_down = unsafe {
                        GetAsyncKeyState(VK_LBUTTON.0 as i32) < 0
                            || GetAsyncKeyState(VK_RBUTTON.0 as i32) < 0
                            || GetAsyncKeyState(VK_MBUTTON.0 as i32) < 0
                    };
                    if self
                        .spotlight
                        .feed_shake_sample(slot.x, slot.y, now, dpi_scale, btn_down)
                    {
                        let _ = self.trigger_spotlight(self.cursor_pt, false);
                        dirty = true;
                    }
                }
                if self.is_any_active() {
                    dirty = true;
                }
            } else if slot.event_kind == InputStreamEventKind::MouseButtonDown as u32 {
                self.cursor_pt = (slot.x, slot.y);
                if self.spotlight.is_spotlight_showing()
                    && !self.cinema_zoom_active
                    && !self.mode.is_ring_companion()
                {
                    self.dismiss_spotlight();
                    return;
                }
                if settings_snapshot.enabled
                    && settings_snapshot.click_ripple_enabled
                    && !bypass_fullscreen
                {
                    let button = if (slot.vk_or_button & 0x02) != 0 {
                        1
                    } else if (slot.vk_or_button & 0x04) != 0 {
                        2
                    } else {
                        0
                    };
                    self.push_click_ripple_button((slot.x, slot.y), button);
                    dirty = true;
                } else if self.cinema_zoom_active && settings_snapshot.enabled {
                    let button = if (slot.vk_or_button & 0x02) != 0 {
                        1
                    } else if (slot.vk_or_button & 0x04) != 0 {
                        2
                    } else {
                        0
                    };
                    if settings_snapshot.click_ripple_enabled {
                        self.push_click_ripple_button((slot.x, slot.y), button);
                        dirty = true;
                    }
                }
            } else if slot.event_kind == InputStreamEventKind::MouseWheel as u32 {
                if !self.spotlight.is_spotlight_showing() && !self.cinema_zoom_active {
                    continue;
                }
                let delta = slot.delta as i16;
                let ctrl = unsafe { GetKeyState(VK_CONTROL.0 as i32) < 0 };
                let alt = unsafe { GetKeyState(VK_MENU.0 as i32) < 0 };
                if ctrl && self.cinema_zoom_active {
                    self.adjust_zoom_by_wheel(delta);
                } else if alt {
                    self.adjust_dim_opacity_by_wheel(delta);
                } else {
                    self.adjust_radius_by_wheel(delta);
                }
                dirty = true;
            } else if slot.event_kind == InputStreamEventKind::KeyDown as u32 {
                if !self.spotlight.is_spotlight_showing() && !self.cinema_zoom_active {
                    continue;
                }
                let vk = slot.vk_or_button as u16;
                if vk == VK_ESCAPE.0 {
                    // Issue #164 分层 Esc 栈：屏幕画笔处于 Drawing 态时礼让画板优先退出
                    let annotator_drawing = crate::overlays::annotator_overlay::global_screen_annotator()
                        .try_lock()
                        .is_ok_and(|an| an.inner.mode() == AnnotatorMode::Drawing);
                    if annotator_drawing {
                        continue;
                    }
                    if self.cinema_zoom_active {
                        self.request_zoom_out();
                    } else {
                        self.dismiss_spotlight();
                    }
                    return;
                }
                if self.cinema_zoom_active {
                    let ctrl = unsafe { GetKeyState(VK_CONTROL.0 as i32) < 0 };
                    if ctrl && self.zoom_wheel_adjust && !is_pure_modifier(vk) {
                        if vk == VK_OEM_PLUS.0 || vk == VK_ADD.0 {
                            self.adjust_zoom_by_wheel(120);
                            dirty = true;
                        } else if vk == VK_OEM_MINUS.0 || vk == VK_SUBTRACT.0 {
                            self.adjust_zoom_by_wheel(-120);
                            dirty = true;
                        } else if vk == b'0' as u16 || vk == VK_NUMPAD0.0 {
                            self.reset_zoom_to_configured();
                            dirty = true;
                        }
                    }
                } else if !self.mode.is_ring_companion() && !is_pure_modifier(vk) {
                    self.dismiss_spotlight();
                    return;
                }
            }
        }
        if dirty {
            let _ = self.tick_animation();
        }
    }

    /// 退场聚光灯与电影平滑放大（100% 确定性恢复 `MagShowSystemCursor(TRUE)`、1.0x 归零并清理画板激光笔）。
    pub fn dismiss_spotlight(&mut self) {
        let was_active =
            self.is_any_active() || self.hwnd_raw != 0 || self.zoom_hwnd_raw != 0;
        let ended_cinema = self.cinema_zoom_active;
        let ended_mag = self.mag_session.end_session();
        self.spotlight.set_cinema_zoom_active(false);
        self.spotlight.hide_now();
        self.cinema_zoom.dismiss(true);
        self.cinema_zoom_active = false;
        self.zoom_factor = MIN_ZOOM_FACTOR;
        self.desktop_snapshot = None;
        self.ripples.clear();
        self.trail.clear();
        self.rich_ripples.clear();
        self.rich_trail.clear();
        self.last_render_bounds = ViewportBounds::default();
        hide_native_window("spotlight_overlay", self.hwnd_raw);
        hide_native_window("cinema_zoom_overlay", self.zoom_hwnd_raw);
        if ended_cinema
            && let Ok(mut an) =
                crate::overlays::annotator_overlay::global_screen_annotator().try_lock()
        {
            an.clear_zoom_laser_strokes();
        }
        if was_active && !ended_mag {
            t3k_info!("[CinemaZoom] Session ended and reset to 1.0x cleanly");
            t3k_logging::flush_global_logger();
        }
        if was_active {
            self.notify_state_changed_with_ended(ended_cinema);
        }
    }

    pub fn zoom_phase(&self) -> CinemaZoomPhase {
        self.cinema_zoom.phase()
    }

    fn notify_state_changed(&self) {
        self.notify_state_changed_with_ended(false);
    }

    fn notify_state_changed_with_ended(&self, cinema_zoom_ended: bool) {
        let client = OverlayIpcClient::global();
        if client.has_pipe_session() {
            let _ = client.notify_host(
                "spotlight.stateChanged",
                json!({
                    "active": self.is_any_active(),
                    "spotlightActive": self.spotlight.is_active(),
                    "cinemaZoomActive": self.cinema_zoom_active,
                    "cinemaZoomEnded": cinema_zoom_ended,
                    "mode": match self.mode {
                        CinemaZoomMode::Spotlight => "spotlight",
                        CinemaZoomMode::CinemaZoom => "cinema_zoom",
                        CinemaZoomMode::CinemaZoomRing => "cinema_zoom_ring",
                    },
                    "radiusPx": self.target_radius_px,
                    "dimOpacity": self.target_dim_opacity,
                    "zoomFactor": if self.cinema_zoom_active { self.zoom_factor } else { 1.0 },
                }),
            );
        }
    }
}

static SPOTLIGHT_HOST: OnceLock<Mutex<SpotlightZoomHostOverlay>> = OnceLock::new();

pub fn global_spotlight_overlay() -> &'static Mutex<SpotlightZoomHostOverlay> {
    SPOTLIGHT_HOST.get_or_init(|| Mutex::new(SpotlightZoomHostOverlay::default()))
}

/// 进程热重启 Ledger 恢复钩子：在激活态聚光灯尚未退场时恢复 `vw - 1, vh - 1` 安全暗角。
pub fn restore_spotlight_from_ledger() {
    let mut guard = global_spotlight_overlay()
        .lock()
        .unwrap_or_else(|p| p.into_inner());
    if guard.spotlight.is_active() {
        let _ = guard.render_spotlight();
    }
    if guard.cinema_zoom_active {
        let _ = guard.render_cinema_zoom_frame();
    }
}

unsafe extern "system" fn spotlight_wnd_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    match msg {
        WM_MOUSEACTIVATE => LRESULT(MA_NOACTIVATE),
        WM_SYSCOMMAND => {
            let cmd = (wparam.0 & 0xFFF0) as u32;
            if cmd == SC_KEYMENU || cmd == SC_CONTEXTHELP {
                return LRESULT(0);
            }
            unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) }
        }
        WM_HELP => LRESULT(0),
        WM_MOUSEMOVE => {
            let mut pt = POINT::default();
            let _ = unsafe { GetCursorPos(&mut pt) };
            if let Ok(mut g) = global_spotlight_overlay().lock()
                && g.is_any_active()
            {
                let now = now_epoch_ms();
                g.cursor_pt = (pt.x, pt.y);
                if g.spotlight.settings().mouse_trail_enabled {
                    g.sample_mouse_trail_particle((pt.x, pt.y), now);
                }
                let _ = g.tick_animation();
            }
            LRESULT(0)
        }
        WM_MOUSEWHEEL => {
            let delta = ((wparam.0 >> 16) & 0xFFFF) as i16;
            let ctrl_down =
                unsafe { GetKeyState(VK_CONTROL.0 as i32) } < 0 || (wparam.0 & 0x0008) != 0;
            let alt_down = unsafe { GetKeyState(VK_MENU.0 as i32) } < 0;
            if let Ok(mut g) = global_spotlight_overlay().lock()
                && g.is_any_active()
            {
                if ctrl_down && g.cinema_zoom_active {
                    g.adjust_zoom_by_wheel(delta);
                } else if alt_down {
                    g.adjust_dim_opacity_by_wheel(delta);
                } else {
                    g.adjust_radius_by_wheel(delta);
                }
                let _ = g.tick_animation();
            }
            LRESULT(0)
        }
        WM_LBUTTONDOWN => {
            let mut pt = POINT::default();
            let _ = unsafe { GetCursorPos(&mut pt) };
            if let Ok(mut g) = global_spotlight_overlay().lock()
                && g.is_any_active()
            {
                g.push_click_ripple((pt.x, pt.y), false);
                let _ = g.render_spotlight();
            }
            LRESULT(0)
        }
        WM_LBUTTONUP | WM_RBUTTONUP => {
            if let Ok(mut g) = global_spotlight_overlay().lock()
                && !g.cinema_zoom_active
            {
                g.dismiss_spotlight();
            }
            LRESULT(0)
        }
        WM_KEYDOWN | WM_SYSKEYDOWN => {
            let vk = wparam.0 as u16;
            if vk == VK_ESCAPE.0 {
                if let Ok(mut g) = global_spotlight_overlay().lock() {
                    g.dismiss_spotlight();
                }
                return LRESULT(0);
            }
            let is_mod = matches!(
                vk,
                v if v == VK_CONTROL.0
                    || v == VK_LCONTROL.0
                    || v == VK_RCONTROL.0
                    || v == VK_SHIFT.0
                    || v == VK_LSHIFT.0
                    || v == VK_RSHIFT.0
                    || v == VK_MENU.0
                    || v == VK_LMENU.0
                    || v == VK_RMENU.0
                    || v == VK_LWIN.0
                    || v == VK_RWIN.0
            );
            if let Ok(mut g) = global_spotlight_overlay().lock()
                && g.is_any_active()
            {
                if g.cinema_zoom_active {
                    let ctrl = unsafe { GetKeyState(VK_CONTROL.0 as i32) < 0 };
                    if ctrl && g.zoom_wheel_adjust && !is_mod {
                        if vk == VK_OEM_PLUS.0 || vk == VK_ADD.0 {
                            g.adjust_zoom_by_wheel(120);
                            let _ = g.tick_animation();
                        } else if vk == VK_OEM_MINUS.0 || vk == VK_SUBTRACT.0 {
                            g.adjust_zoom_by_wheel(-120);
                            let _ = g.tick_animation();
                        } else if vk == b'0' as u16 || vk == VK_NUMPAD0.0 {
                            g.reset_zoom_to_configured();
                            let _ = g.tick_animation();
                        }
                    }
                } else if !g.mode.is_ring_companion() && !is_mod {
                    g.dismiss_spotlight();
                }
            }
            LRESULT(0)
        }
        WM_CHAR if wparam.0 as u32 == 27 => {
            if let Ok(mut g) = global_spotlight_overlay().lock() {
                g.dismiss_spotlight();
            }
            LRESULT(0)
        }
        WM_CLOSE => {
            if let Ok(mut g) = global_spotlight_overlay().lock() {
                g.dismiss_spotlight();
            }
            LRESULT(0)
        }
        _ => unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) },
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::native_win::{destroy_native_window, lock_test_ui, with_overlay_gfx};
    use crate::overlay_i18n::OverlayI18n;
    use crate::visual_snapshot::render_d2d_offscreen_premul;
    use t3k_graphics::{ColorF, PixelFormat};

    #[test]
    fn spotlight_uses_vw_minus_1_and_suppresses_during_capture_modal() {
        let mut host = SpotlightZoomHostOverlay::default();
        host.update_virtual_desktop(RectI::new(0, 0, 2560, 1440), 16384);
        assert_eq!(host.avoidance_bounds.width, 2559);
        assert_eq!(host.avoidance_bounds.height, 1439);

        host.sync_capture_modal_visible(true);
        assert!(!host.trigger_spotlight((500, 500), false));
        assert!(!host.toggle_by_hotkey((500, 500)));

        host.sync_capture_modal_visible(false);
        assert_eq!(host.zoom_phase(), CinemaZoomPhase::Idle);
    }

    #[test]
    fn spotlight_tick_advances_fade_in_and_local_effects_use_hysteresis_bounds() {
        let mut host = SpotlightZoomHostOverlay::default();
        host.update_virtual_desktop(RectI::new(0, 0, 1920, 1080), 16384);
        host.sync_settings_json(&json!({
            "clickRippleEnabled": true,
            "mouseTrailEnabled": true,
            "clickRippleStyle": "sparkle_burst",
            "mouseTrailStyle": "stardust_orbs",
            "leftClickColor": "#38BDF8",
            "rightClickColor": "#FB7185",
            "middleClickColor": "#FBBF24",
            "triggerShakeMouse": true,
            "spotlightAnimStyle": "tactical_sonar",
            "holdDurationMs": 1200,
        }));
        assert!(host.needs_input_stream());
        assert!(host.spotlight.settings().click_ripple_enabled);
        assert!(host.spotlight.settings().mouse_trail_enabled);
        assert!(host.spotlight.settings().trigger_shake_mouse);
        assert_eq!(host.spotlight.settings().spotlight_anim_style, "tactical_sonar");

        // 仅独立水波纹活跃时：必须采用局部最小包围盒，绝不建全屏窗！
        host.push_click_ripple_button((400, 300), 1);
        let local_bounds = host.compute_current_render_bounds();
        assert!(local_bounds.is_valid());
        assert!(!local_bounds.is_fullscreen);
        assert!(local_bounds.width < 400);
        assert!(local_bounds.height < 400);

        // 经典聚光灯非减弱动画下首帧采用高可见起步不透明度，tick() 平滑推进 FadeIn -> Holding
        host.spotlight.trigger((600, 400), 1000, false, false);
        assert!(
            (host.spotlight.current_alpha()
                - t3k_overlays::spotlight::SPOTLIGHT_FADE_IN_INITIAL_ALPHA)
                .abs()
                < 0.01
        );
        let _ = host.spotlight.tick(1500, false);
        assert_eq!(host.spotlight.anim_state(), SpotlightAnimState::Holding);
        assert!((host.spotlight.current_alpha() - 1.0).abs() < 0.01);

        // Ctrl+0 复位为用户配置倍率而非硬编码 2.0x
        host.sync_settings_json(&json!({ "zoomLevel": 3.25 }));
        host.cinema_zoom_active = true;
        host.cinema_zoom.activate(
            (500, 500),
            CinemaZoomConfig {
                target_zoom: 3.25,
                follow_cursor: true,
                wheel_adjust: true,
            },
        );
        host.adjust_zoom_by_wheel(-240);
        assert!(host.target_zoom_factor < 3.0);
        host.reset_zoom_to_configured();
        assert!((host.target_zoom_factor - 3.25).abs() < 0.01);

        destroy_native_window("spotlight_overlay", &mut host.hwnd_raw);
        destroy_native_window("cinema_zoom_overlay", &mut host.zoom_hwnd_raw);
    }

    #[test]
    fn spotlight_wheel_resize_alt_dim_and_smooth_follow_clamp_cleanly() {
        let mut host = SpotlightZoomHostOverlay::default();
        let r1 = host.adjust_radius_by_wheel(120);
        assert!((r1 - (DEFAULT_RADIUS_PX + WHEEL_RADIUS_STEP)).abs() < 0.01);
        for _ in 0..50 {
            host.adjust_radius_by_wheel(1200);
        }
        assert_eq!(host.target_radius_px, MAX_SPOTLIGHT_RADIUS);
        for _ in 0..50 {
            host.adjust_radius_by_wheel(-1200);
        }
        assert_eq!(host.target_radius_px, MIN_SPOTLIGHT_RADIUS);

        for _ in 0..40 {
            host.adjust_dim_opacity_by_wheel(1200);
        }
        assert_eq!(host.target_dim_opacity, MAX_DIM_OPACITY);
        for _ in 0..40 {
            host.adjust_dim_opacity_by_wheel(-1200);
        }
        assert_eq!(host.target_dim_opacity, MIN_DIM_OPACITY);

        host.cursor_pt = (1400, 820);
        host.smooth_cursor = (400.0, 220.0);
        host.spotlight.trigger((1400, 820), 1000, false, false);
        host.last_tick_ms = 1000;
        let _ = host.tick_animation();
        assert!(host.smooth_cursor.0 >= 400.0);
        assert!(host.smooth_cursor.0 <= 1400.0);
        destroy_native_window("spotlight_overlay", &mut host.hwnd_raw);
    }

    #[test]
    fn cinemazoom_mode_routing_zoom_clamping_and_offscreen_d2d_smoke() {
        let mut host = SpotlightZoomHostOverlay::default();
        host.sync_settings_json(&json!({
            "doubleCtrlMode": "cinema_zoom_ring",
            "radius": 210.0,
            "dimOpacity": 0.72,
            "zoomFactor": 9.5,
            "spotlightColor": "#3B82F6",
        }));
        assert_eq!(host.mode, CinemaZoomMode::CinemaZoomRing);
        assert!((host.target_radius_px - 210.0).abs() < 0.01);
        assert!((host.target_dim_opacity - 0.72).abs() < 0.001);
        assert_eq!(host.target_zoom_factor, MAX_ZOOM_FACTOR);

        let src_rect = compute_zoom_source_rect(1920.0, 1080.0, 960.0, 540.0, 2.0);
        assert!((src_rect.width() - 960.0).abs() < 0.5);
        assert!((src_rect.height() - 540.0).abs() < 0.5);

        let _ui_guard = lock_test_ui();
        let hub = OverlayThemeHub::global();
        let palette = hub.current_palette();
        let floating = hub.current_floating_style();
        let i18n = OverlayI18n::with_dirs(None, None, t3k_i18n::UiLanguage::ZhCN);

        let scene = SpotlightRenderScene {
            canvas_size: (640.0, 360.0),
            center_local: (320.0, 180.0),
            radius_px: 110.0,
            dim_opacity: 0.70,
            cinema_zoom_level: 1.0,
            ring_only_mode: false,
            ..Default::default()
        };

        let spot_buf = with_overlay_gfx(|gfx| {
            render_d2d_offscreen_premul(gfx, 640, 360, |rt| {
                render_spotlight_scene_d2d(gfx, rt, &scene, &palette, &i18n);
            })
        })
        .expect("gfx init")
        .expect("spotlight offscreen d2d render");
        let corner_alpha = spot_buf.as_bytes()[3];
        let center_idx = (180 * spot_buf.stride()) + 320 * 4 + 3;
        let center_alpha = spot_buf.as_bytes()[center_idx];
        assert!(
            corner_alpha > center_alpha + 40,
            "aperture expected darker corners ({corner_alpha}) than center ({center_alpha})"
        );

        let mut fake_bg = ImageBuf::new_zeroed(640, 360, PixelFormat::Bgra8Straight).unwrap();
        for px in fake_bg.as_bytes_mut().as_chunks_mut::<4>().0 {
            px[0] = 90;
            px[1] = 140;
            px[2] = 210;
            px[3] = 255;
        }
        let zoom_buf = with_overlay_gfx(|gfx| {
            render_d2d_offscreen_premul(gfx, 640, 360, |rt| {
                render_cinemazoom_scene_d2d(
                    gfx,
                    rt,
                    Some(&fake_bg),
                    RectF::new(0.0, 0.0, 640.0, 360.0),
                    (320.0, 180.0),
                    2.0,
                    &palette,
                    floating,
                    None,
                    &i18n,
                );
            })
        })
        .expect("gfx init")
        .expect("cinemazoom offscreen d2d render");
        assert_eq!(zoom_buf.width(), 640);
        assert!(zoom_buf.as_bytes().as_chunks::<4>().0.iter().any(|p| p[3] > 0));

        destroy_native_window("spotlight_overlay", &mut host.hwnd_raw);
        destroy_native_window("cinema_zoom_overlay", &mut host.zoom_hwnd_raw);
        let _ = ColorF::rgba(0.0, 0.0, 0.0, 0.0);
    }

    #[test]
    fn settings_sync_negative_multimonitor_coords_and_cursor_only_cinemazoom_work_correctly() {
        let mut host = SpotlightZoomHostOverlay::default();
        host.sync_settings_json(&json!({
            "doubleCtrlMode": "cinema_zoom",
            "spotlightSize": 320.0,
            "zoomLevel": 2.75,
            "zoomFollowCursor": false,
            "zoomWheelAdjust": false,
        }));
        assert_eq!(host.mode, CinemaZoomMode::CinemaZoom);
        assert!((host.target_radius_px - 160.0).abs() < 0.01);
        assert!((host.target_zoom_factor - 2.75).abs() < 0.01);
        assert!(!host.zoom_follow_cursor);
        assert!(!host.zoom_wheel_adjust);

        let unchanged = host.adjust_zoom_by_wheel(120);
        assert!((unchanged - 2.75).abs() < 0.01);

        host.update_virtual_desktop(RectI::new(-1920, -200, 1920, 1080), 16384);
        host.spotlight.trigger((-1000, 300), 1000, false, true);
        host.cursor_pt = (-1000, 300);
        host.smooth_cursor = (-1000.0, 300.0);
        host.cinema_zoom_active = true;
        host.zoom_factor = 2.5;
        host.ripples.push(ClickRipple {
            x: -1120,
            y: 260,
            start_ms: 1000,
            max_radius: 72.0,
            duration_ms: 520.0,
        });
        host.trail.push(TrailParticle {
            x: -980,
            y: 340,
            time_ms: 1000,
            kind: TrailParticleKind::OrbMain,
            size: 10.0,
            duration_ms: 320.0,
        });

        let scene = host.build_spotlight_scene(1050);
        assert!(scene.cinema_zoom_level > 1.01);
        assert!(!scene.ring_only_mode);
        assert!((scene.center_local.0 - 920.0).abs() < 0.1);
        assert!((scene.center_local.1 - 500.0).abs() < 0.1);
        assert_eq!(scene.ripples[0].x, 800);
        assert_eq!(scene.ripples[0].y, 460);
        assert_eq!(scene.trail[0].x, 940);
        assert_eq!(scene.trail[0].y, 540);

        let _ui_guard = lock_test_ui();
        let hub = OverlayThemeHub::global();
        let palette = hub.current_palette();
        let i18n = OverlayI18n::with_dirs(None, None, t3k_i18n::UiLanguage::ZhCN);
        let cursor_only_scene = SpotlightRenderScene {
            canvas_size: (320.0, 200.0),
            ring_only_mode: false,
            cinema_zoom_level: 2.5,
            dim_opacity: 0.80,
            ..Default::default()
        };
        let buf = with_overlay_gfx(|gfx| {
            render_d2d_offscreen_premul(gfx, 320, 200, |rt| {
                render_spotlight_scene_d2d(gfx, rt, &cursor_only_scene, &palette, &i18n);
            })
        })
        .expect("gfx init")
        .expect("cursor_only offscreen render");
        assert_eq!(buf.as_bytes()[3], 0);

        {
            let mut g = global_spotlight_overlay().lock().unwrap_or_else(|p| p.into_inner());
            g.cinema_zoom_active = true;
            g.spotlight.trigger((400, 400), 1000, false, true);
        }
        unsafe {
            let _ = spotlight_wnd_proc(HWND::default(), WM_LBUTTONUP, WPARAM(0), LPARAM(0));
        }
        {
            let mut g = global_spotlight_overlay().lock().unwrap_or_else(|p| p.into_inner());
            assert!(g.cinema_zoom_active);
            g.dismiss_spotlight();
            destroy_native_window("spotlight_overlay", &mut g.hwnd_raw);
            destroy_native_window("cinema_zoom_overlay", &mut g.zoom_hwnd_raw);
        }

        let mut race_host = SpotlightZoomHostOverlay::default();
        let inline = json!({
            "doubleCtrlMode": "cinema_zoom_ring",
            "zoomLevel": 2.4,
            "spotlightSize": 260.0,
        });
        assert!(race_host.toggle_by_hotkey_with_settings((300, 200), Some(&inline)));
        assert_eq!(race_host.mode, CinemaZoomMode::CinemaZoomRing);
        assert!(race_host.cinema_zoom_active);
        assert!((race_host.target_radius_px - 130.0).abs() < 0.01);
        assert!(!race_host.toggle_by_hotkey_with_settings((300, 200), Some(&inline)));
        assert!(!race_host.is_any_active());

        let mut stream_host = SpotlightZoomHostOverlay::default();
        stream_host.spotlight.trigger((400, 400), 1000, false, true);
        let init_r = stream_host.target_radius_px;
        stream_host.consume_stream_events(&[InputStreamSlot {
            event_kind: InputStreamEventKind::MouseWheel as u32,
            delta: 120,
            ..Default::default()
        }]);
        assert!(stream_host.target_radius_px > init_r);
        stream_host.consume_stream_events(&[InputStreamSlot {
            event_kind: InputStreamEventKind::KeyDown as u32,
            vk_or_button: b'A' as u32,
            ..Default::default()
        }]);
        assert!(!stream_host.is_any_active());

        destroy_native_window("spotlight_overlay", &mut race_host.hwnd_raw);
        destroy_native_window("zoom_hwnd", &mut race_host.zoom_hwnd_raw);
        destroy_native_window("spotlight_overlay", &mut stream_host.hwnd_raw);
        destroy_native_window("zoom_hwnd", &mut stream_host.zoom_hwnd_raw);
    }
}

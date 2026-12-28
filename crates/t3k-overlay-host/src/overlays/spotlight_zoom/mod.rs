//! 聚光灯与电影级平滑交互放大覆盖层 (`overlays/spotlight_zoom/mod.rs`)。
//!
//! 职责边界（1:1 对照 `SpotlightOverlay.cpp` / `Renderer.cpp` / `InputController.cpp` & `CinemaZoomEngine.cpp`）：
//! - **径向柔边聚光灯**：委托 `spotlight_render::render_spotlight_scene_d2d` 使用 `ID2D1RadialGradientBrush`
//!   彻底取代旧版四矩形硬切方块，支持 60FPS 阻尼平滑跟随、点击水波纹、光流轨迹粒子与底部微晶提示胶囊；
//! - **FocusAssist 避让红线**：全屏暗角物理尺寸严格 `vw - 1, vh - 1` (`compute_fullscreen_avoidance_bounds`)；
//! - **`#554` 模态截屏静默**：截屏期间屏蔽触发与抢焦；
//! - **电影平滑放大 (`CinemaZoom`)**：按需惰性加载 `Magnification.dll`（0 静态导入），支持双 Ctrl 三态路由
//!   （`spotlight` / `cinema_zoom` / `cinema_zoom_ring`），不支持系统放大时无缝降级为 `WDA_EXCLUDEFROMCAPTURE`
//!   桌面采样软件平滑放大，退场/`Esc`/`Drop` 100% 恢复 `MagShowSystemCursor(TRUE)` 与 `1.0x` 归零。

pub mod cinema_zoom;
pub mod spotlight_render;

use std::sync::{Mutex, OnceLock};

use serde_json::json;
use t3k_graphics::{ImageBuf, RectF, RectI};
use t3k_ipc::InputStreamEventKind;
use t3k_ipc::shm_ring::InputStreamSlot;
use t3k_logging::t3k_info;
use t3k_overlays::{
    CinemaZoomConfig, CinemaZoomEngine, CinemaZoomPhase, ClickRipple, DEFAULT_MAX_TEXTURE_DIM,
    SpotlightAnimState, SpotlightOverlay, TrailParticle, TrailParticleKind, ViewportBounds,
    compute_fullscreen_avoidance_bounds,
};
use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, POINT, WPARAM};
use windows::Win32::UI::Input::KeyboardAndMouse::{
    GetKeyState, VK_ADD, VK_CONTROL, VK_ESCAPE, VK_LBUTTON, VK_LCONTROL, VK_LMENU, VK_LSHIFT,
    VK_LWIN, VK_MENU, VK_NUMPAD0, VK_OEM_MINUS, VK_OEM_PLUS, VK_RBUTTON, VK_RCONTROL, VK_RMENU,
    VK_RSHIFT, VK_RWIN, VK_SHIFT, VK_SUBTRACT,
};
use windows::Win32::UI::WindowsAndMessaging::{
    DefWindowProcW, GetCursorPos, HWND_TOPMOST, IDC_ARROW, IsWindow, SC_CONTEXTHELP, SC_KEYMENU,
    SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOSIZE, SetForegroundWindow, SetWindowPos, WM_CHAR, WM_CLOSE,
    WM_HELP, WM_KEYDOWN, WM_LBUTTONDOWN, WM_LBUTTONUP, WM_MOUSEMOVE, WM_MOUSEWHEEL, WM_RBUTTONUP,
    WM_SYSCOMMAND, WM_SYSKEYDOWN,
};

use crate::ipc_client::OverlayIpcClient;
use crate::native_win::{
    ensure_layered_popup_window, hide_native_window, make_backdrop_query, now_epoch_ms,
    present_layered_d2d_window, present_layered_glass_d2d_window,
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
    DEFAULT_SPOTLIGHT_DIM_OPACITY, MAX_DIM_OPACITY, MAX_SPOTLIGHT_RADIUS, MIN_DIM_OPACITY,
    MIN_SPOTLIGHT_RADIUS, SpotlightRenderScene, render_spotlight_scene_d2d,
};

pub const CLASS_SPOTLIGHT_OVERLAY: &str = "Tools3000_SpotlightOverlay";
pub const CLASS_CINEMA_ZOOM_OVERLAY: &str = "Tools3000_CinemaZoomOverlay";

const DEFAULT_RADIUS_PX: f32 = 155.0;
const DEFAULT_ZOOM_FACTOR: f32 = 2.0;
const MIN_ZOOM_FACTOR: f32 = 1.0;
const MAX_ZOOM_FACTOR: f32 = 4.0;
const WHEEL_RADIUS_STEP: f32 = 16.0;
const WHEEL_DIM_STEP: f32 = 0.06;
const RIPPLE_LIFETIME_MS: u64 = 520;
const TRAIL_LIFETIME_MS: u64 = 320;
const MAX_TRAIL_PARTICLES: usize = 24;

/// 聚光灯 + 电影平滑放大统一宿主机状态（保留 §2.2 既有公开字段与方法契约）。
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
    pub last_tick_ms: u64,
    pub show_hint_pill: bool,
    pub settings_color_spec: String,
    pub hotkey_paused: bool,
    pub cinema_zoom_active: bool,
    pub zoom_follow_cursor: bool,
    pub zoom_wheel_adjust: bool,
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
            last_tick_ms: 0,
            show_hint_pill: true,
            settings_color_spec: "auto".to_string(),
            hotkey_paused: false,
            cinema_zoom_active: false,
            zoom_follow_cursor: true,
            zoom_wheel_adjust: true,
        }
    }
}

impl Drop for SpotlightZoomHostOverlay {
    fn drop(&mut self) {
        self.mag_session.end_session();
    }
}

impl SpotlightZoomHostOverlay {
    /// 是否处于聚光灯或电影放大任一激活态。
    pub fn is_any_active(&self) -> bool {
        self.spotlight.is_active() || self.cinema_zoom_active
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

    /// `#554`：向聚光灯同步模态截屏可见状态，防止双击 Ctrl 抢焦。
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

    /// 从 IPC `spotlight.updateSettings` / 配置 JSON 同步参数。
    pub fn sync_settings_json(&mut self, params: &serde_json::Value) {
        if let Some(mode_raw) = params
            .get("doubleCtrlMode")
            .or_else(|| params.get("double_ctrl_mode"))
            .and_then(|v| v.as_str())
        {
            self.mode = CinemaZoomMode::parse(mode_raw);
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
            self.target_zoom_factor = (zoom as f32).clamp(1.1, MAX_ZOOM_FACTOR);
        }
        if let Some(follow) = params.get("zoomFollowCursor").and_then(|v| v.as_bool()) {
            self.zoom_follow_cursor = follow;
        }
        if let Some(wheel) = params.get("zoomWheelAdjust").and_then(|v| v.as_bool()) {
            self.zoom_wheel_adjust = wheel;
        }
        if let Some(color) = params
            .get("spotlightColor")
            .or_else(|| params.get("color"))
            .and_then(|v| v.as_str())
        {
            let trimmed = color.trim();
            if !trimmed.is_empty() {
                self.settings_color_spec = trimmed.to_string();
            }
        }
        if let Some(show_hint) = params
            .get("showHint")
            .or_else(|| params.get("showHintPill"))
            .and_then(|v| v.as_bool())
        {
            self.show_hint_pill = show_hint;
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
        if self.is_any_active() {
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
                let ok = self.trigger_spotlight(cursor_pt, false);
                if ok {
                    let target = self.target_zoom_factor.clamp(1.2, MAX_ZOOM_FACTOR);
                    let _ = self.trigger_cinema_zoom(target);
                }
                ok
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

    /// 构造纯函数 D2D 聚光灯场景描述（实机渲染与 `--snapshot-phase4` 共用）。
    pub fn build_spotlight_scene(&self, now_ms: u64) -> SpotlightRenderScene {
        let rect = self.avoidance_rect();
        let w = rect.width().max(1) as f32;
        let h = rect.height().max(1) as f32;
        let cx = (self.smooth_cursor.0 - rect.left as f32).clamp(0.0, w);
        let cy = (self.smooth_cursor.1 - rect.top as f32).clamp(0.0, h);
        let accent_id = OverlayThemeHub::global().snapshot().accent_id;
        let ui_scale = overlay_effective_scale_for_point(self.cursor_pt);
        let focus_progress = match self.spotlight.anim_state() {
            SpotlightAnimState::Holding => 1.0,
            SpotlightAnimState::Idle => 0.0,
            _ => self.spotlight.current_alpha().clamp(0.0, 1.0),
        };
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
        SpotlightRenderScene {
            canvas_size: (w, h),
            center_local: (cx, cy),
            radius_px: self.radius_px.clamp(MIN_SPOTLIGHT_RADIUS, MAX_SPOTLIGHT_RADIUS),
            dim_opacity: self.dim_opacity.clamp(MIN_DIM_OPACITY, MAX_DIM_OPACITY),
            anim_alpha: self.spotlight.current_alpha(),
            focus_progress,
            anim_state: self.spotlight.anim_state(),
            ring_only_mode: self.cinema_zoom_active && self.mode.is_ring_companion(),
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
        }
    }

    /// 绘制并呈递全屏 `Tools3000_SpotlightOverlay`（径向柔边开孔 + `vw - 1, vh - 1`）。
    pub fn render_spotlight(&mut self) -> Result<(), String> {
        let rect = self.avoidance_rect();
        let hwnd = ensure_layered_popup_window(
            &mut self.hwnd_raw,
            CLASS_SPOTLIGHT_OVERLAY,
            "Tools3000 Spotlight",
            Some(spotlight_wnd_proc),
            IDC_ARROW,
            rect,
            true,
            false,
            false,
            0,
        )?;
        let _ = unsafe { SetForegroundWindow(hwnd) };
        let now_ms = now_epoch_ms();
        let scene = self.build_spotlight_scene(now_ms);
        present_layered_d2d_window(
            "spotlight_overlay",
            hwnd,
            rect,
            0,
            255,
            true,
            None,
            |_gfx, rt, palette, _style| {
                let i18n = OverlayI18n::global();
                render_spotlight_scene_d2d(_gfx, rt, &scene, palette, i18n);
            },
        )
    }

    /// 触发电影级平滑交互放大（按需惰性加载 `Magnification.dll`，失败时降级桌面采样放大）。
    pub fn trigger_cinema_zoom(&mut self, zoom_factor: f32) -> Result<(), String> {
        let clamped_zoom = zoom_factor.clamp(1.1, MAX_ZOOM_FACTOR);
        self.target_zoom_factor = clamped_zoom;
        let caps = OverlayThemeHub::global().capabilities();
        self.zoom_factor = if caps.reduced_motion {
            clamped_zoom
        } else {
            self.zoom_factor.max(1.15).min(clamped_zoom)
        };
        self.cinema_zoom_active = true;
        let cfg = CinemaZoomConfig {
            target_zoom: clamped_zoom,
            follow_cursor: self.zoom_follow_cursor,
            wheel_adjust: self.zoom_wheel_adjust,
        };
        self.cinema_zoom.activate(self.cursor_pt, cfg);
        self.last_tick_ms = now_epoch_ms();

        // 若当前尚未持有系统放大对话，尝试按需启动。
        let mag_ok = self.mag_session.begin_session();
        let virt = self.virtual_rect_i();
        if !mag_ok {
            // 软件降级路径：抓拍桌面底图时强制排除自身所有覆盖窗，0 递归自拍。
            let excludes = [
                HWND(self.hwnd_raw as *mut _),
                HWND(self.zoom_hwnd_raw as *mut _),
            ];
            self.desktop_snapshot = capture_desktop_excluding_overlays(virt, &excludes);
        } else {
            self.desktop_snapshot = None;
            let origin = CinemaZoomEngine::compute_zoom_viewport_origin(
                self.smooth_cursor.0 as f64,
                self.smooth_cursor.1 as f64,
                self.zoom_factor,
                virt.width().max(1),
                virt.height().max(1),
                virt,
            );
            let _ = self.mag_session.apply_transform(
                self.zoom_factor,
                origin.x,
                origin.y,
                virt.width().max(1),
                virt.height().max(1),
            );
        }

        // 确保 `Tools3000_SpotlightOverlay` 可见以承接 Esc/滚轮/光环（对齐 E2E 契约）。
        if self.hwnd_raw == 0 || !self.spotlight.is_active() {
            let _ = self.trigger_spotlight(self.cursor_pt, false);
        } else {
            let _ = self.render_spotlight();
        }
        self.render_cinema_zoom_frame()?;
        self.notify_state_changed();
        Ok(())
    }

    /// 渲染 `Tools3000_CinemaZoomOverlay` 当前帧（硬件放大时仅绘角标胶囊；软件降级时绘桌面放大底图+角标）。
    pub fn render_cinema_zoom_frame(&mut self) -> Result<(), String> {
        let rect = self.avoidance_rect();
        let hardware_mag = self.mag_session.is_initialized();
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
        let snapshot = if hardware_mag {
            None
        } else {
            self.desktop_snapshot.clone()
        };
        let zoom_val = self.zoom_factor.clamp(MIN_ZOOM_FACTOR, MAX_ZOOM_FACTOR);
        let cursor_local = (
            (self.smooth_cursor.0 - rect.left as f32).clamp(0.0, rect.width().max(1) as f32),
            (self.smooth_cursor.1 - rect.top as f32).clamp(0.0, rect.height().max(1) as f32),
        );
        let w = rect.width().max(1) as f32;
        let h = rect.height().max(1) as f32;
        let dst_rect = RectF::new(0.0, 0.0, w, h);

        let snap = OverlayThemeHub::global().snapshot();
        let badge_w = 186.0_f32;
        let badge_h = 38.0_f32;
        let badge_rect_i = RectI::from_xywh(
            rect.right - badge_w as i32 - 20,
            rect.top + 20,
            badge_w as i32,
            badge_h as i32,
        );
        let bq = if snapshot.is_some() {
            None
        } else {
            Some(make_backdrop_query(badge_rect_i, &snap))
        };

        present_layered_glass_d2d_window(
            "cinema_zoom_overlay",
            hwnd,
            rect,
            0,
            255,
            true,
            bq.as_ref(),
            |gfx, rt, palette, floating_style, backdrop| {
                let i18n = OverlayI18n::global();
                if let Some(ref bg) = snapshot {
                    render_cinemazoom_scene_d2d(
                        gfx,
                        rt,
                        Some(bg),
                        dst_rect,
                        cursor_local,
                        zoom_val,
                        palette,
                        floating_style,
                        backdrop,
                        i18n,
                    );
                } else {
                    let badge_rect = RectF::new(w - badge_w - 20.0, 20.0, w - 20.0, 20.0 + badge_h);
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
                }
            },
        )?;
        self.ensure_spotlight_above_zoom_zorder();
        Ok(())
    }

    /// 保持 `Tools3000_SpotlightOverlay` 在 Z 序上严格高于 `Tools3000_CinemaZoomOverlay`（防止软件放大窗遮挡伴随光环）。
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
        let steps = wheel_delta as f32 / 120.0;
        let next = (self.target_zoom_factor + steps * 0.25).clamp(1.1, MAX_ZOOM_FACTOR);
        self.target_zoom_factor = next;
        self.cinema_zoom.adjust_zoom_by_wheel(wheel_delta as i32);
        let caps = OverlayThemeHub::global().capabilities();
        if caps.reduced_motion {
            self.zoom_factor = next;
        }
        next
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

    /// 记录一次鼠标点击水波纹。
    pub fn push_click_ripple(&mut self, pt: (i32, i32), is_right: bool) {
        let now = now_epoch_ms();
        self.ripples.push(ClickRipple {
            x: pt.0,
            y: pt.1,
            start_ms: now,
            max_radius: if is_right { 90.0 } else { 72.0 },
            duration_ms: RIPPLE_LIFETIME_MS as f32,
        });
    }

    /// 推进光标阻尼平滑跟随、半径/暗幕/放大倍率插值与水波纹/光流粒子生命周期。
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

        let tx = self.cursor_pt.0 as f32;
        let ty = self.cursor_pt.1 as f32;
        if caps.reduced_motion {
            if (self.smooth_cursor.0 - tx).abs() > 0.25 || (self.smooth_cursor.1 - ty).abs() > 0.25 {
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
            if self.cinema_zoom_active && (self.zoom_factor - self.target_zoom_factor).abs() > 0.01 {
                self.zoom_factor = self.target_zoom_factor;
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
            if self.cinema_zoom_active {
                let nz = exp_damp_f32(self.zoom_factor, self.target_zoom_factor, 14.0, dt_sec);
                if (nz - self.zoom_factor).abs() > 0.005 {
                    self.zoom_factor = nz;
                    dirty = true;
                }
            }
        }

        let before_ripples = self.ripples.len();
        self.ripples
            .retain(|r| (now.saturating_sub(r.start_ms) as f32) < r.duration_ms);
        let before_trail = self.trail.len();
        self.trail
            .retain(|p| (now.saturating_sub(p.time_ms) as f32) < p.duration_ms);
        if self.ripples.len() != before_ripples
            || self.trail.len() != before_trail
            || !self.ripples.is_empty()
            || !self.trail.is_empty()
        {
            dirty = true;
        }

        if dirty {
            if self.spotlight.is_active() {
                let _ = self.render_spotlight();
            }
            if self.cinema_zoom_active {
                if self.mag_session.is_initialized() && self.zoom_follow_cursor {
                    let virt = self.virtual_rect_i();
                    let origin = CinemaZoomEngine::compute_zoom_viewport_origin(
                        self.smooth_cursor.0 as f64,
                        self.smooth_cursor.1 as f64,
                        self.zoom_factor,
                        virt.width().max(1),
                        virt.height().max(1),
                        virt,
                    );
                    let _ = self.mag_session.apply_transform(
                        self.zoom_factor,
                        origin.x,
                        origin.y,
                        virt.width().max(1),
                        virt.height().max(1),
                    );
                }
                let _ = self.render_cinema_zoom_frame();
            }
        }

        dirty || self.spotlight.anim_state() != SpotlightAnimState::Holding
    }

    /// 消费来自 C++ 主进程的共享内存键鼠输入流事件。
    #[allow(dead_code)]
    pub fn consume_stream_events(&mut self, slots: &[InputStreamSlot]) {
        if !self.is_any_active() || slots.is_empty() {
            return;
        }
        let now = now_epoch_ms();
        let mut moved = false;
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
        for slot in slots {
            if slot.event_kind == InputStreamEventKind::MouseMove as u32 {
                self.cursor_pt = (slot.x, slot.y);
                self.trail.push(TrailParticle {
                    x: slot.x,
                    y: slot.y,
                    time_ms: now,
                    kind: TrailParticleKind::OrbMain,
                    size: 10.0,
                    duration_ms: TRAIL_LIFETIME_MS as f32,
                });
                if self.trail.len() > MAX_TRAIL_PARTICLES {
                    let excess = self.trail.len() - MAX_TRAIL_PARTICLES;
                    self.trail.drain(0..excess);
                }
                moved = true;
            } else if slot.event_kind == InputStreamEventKind::MouseButtonDown as u32 {
                if !self.cinema_zoom_active && !self.mode.is_ring_companion() {
                    self.dismiss_spotlight();
                    return;
                }
                let is_right = (slot.vk_or_button & 0x02) != 0;
                self.push_click_ripple((slot.x, slot.y), is_right);
                moved = true;
            } else if slot.event_kind == InputStreamEventKind::MouseWheel as u32 {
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
                moved = true;
            } else if slot.event_kind == InputStreamEventKind::KeyDown as u32 {
                let vk = slot.vk_or_button as u16;
                if vk == VK_ESCAPE.0 {
                    self.dismiss_spotlight();
                    return;
                }
                if self.cinema_zoom_active {
                    let ctrl = unsafe { GetKeyState(VK_CONTROL.0 as i32) < 0 };
                    if ctrl && self.zoom_wheel_adjust && !is_pure_modifier(vk) {
                        if vk == VK_OEM_PLUS.0 || vk == VK_ADD.0 {
                            self.adjust_zoom_by_wheel(120);
                            moved = true;
                        } else if vk == VK_OEM_MINUS.0 || vk == VK_SUBTRACT.0 {
                            self.adjust_zoom_by_wheel(-120);
                            moved = true;
                        } else if vk == b'0' as u16 || vk == VK_NUMPAD0.0 {
                            self.target_zoom_factor = 2.0_f32.clamp(MIN_ZOOM_FACTOR, MAX_ZOOM_FACTOR);
                            if OverlayThemeHub::global().capabilities().reduced_motion {
                                self.zoom_factor = self.target_zoom_factor;
                            }
                            moved = true;
                        }
                    }
                } else if !self.mode.is_ring_companion() && !is_pure_modifier(vk) {
                    self.dismiss_spotlight();
                    return;
                }
            }
        }
        if moved {
            let _ = self.tick_animation();
        }
    }

    /// 退场聚光灯与电影平滑放大（100% 确定性恢复 `MagShowSystemCursor(TRUE)` 与 `1.0x` 归零）。
    pub fn dismiss_spotlight(&mut self) {
        let was_active =
            self.is_any_active() || self.hwnd_raw != 0 || self.zoom_hwnd_raw != 0;
        let ended_cinema = self.cinema_zoom_active;
        let ended_mag = self.mag_session.end_session();
        self.spotlight.hide_now();
        self.cinema_zoom.dismiss(true);
        self.cinema_zoom_active = false;
        self.zoom_factor = MIN_ZOOM_FACTOR;
        self.desktop_snapshot = None;
        self.ripples.clear();
        self.trail.clear();
        hide_native_window("spotlight_overlay", self.hwnd_raw);
        hide_native_window("cinema_zoom_overlay", self.zoom_hwnd_raw);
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
                let ldown = unsafe { GetKeyState(VK_LBUTTON.0 as i32) } < 0;
                let rdown = unsafe { GetKeyState(VK_RBUTTON.0 as i32) } < 0;
                g.trail.push(TrailParticle {
                    x: pt.x,
                    y: pt.y,
                    time_ms: now,
                    kind: if rdown {
                        TrailParticleKind::SonarRing
                    } else if ldown {
                        TrailParticleKind::Sparklet
                    } else {
                        TrailParticleKind::OrbMain
                    },
                    size: if ldown || rdown { 14.0 } else { 10.0 },
                    duration_ms: TRAIL_LIFETIME_MS as f32,
                });
                if g.trail.len() > MAX_TRAIL_PARTICLES {
                    let excess = g.trail.len() - MAX_TRAIL_PARTICLES;
                    g.trail.drain(0..excess);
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
                            g.target_zoom_factor = 2.0_f32.clamp(MIN_ZOOM_FACTOR, MAX_ZOOM_FACTOR);
                            if OverlayThemeHub::global().capabilities().reduced_motion {
                                g.zoom_factor = g.target_zoom_factor;
                            }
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

        // 平滑插值向目标收敛
        host.cursor_pt = (1400, 820);
        host.smooth_cursor = (400.0, 220.0);
        host.spotlight.trigger((1400, 820), 1000, false, false);
        host.last_tick_ms = 1000;
        let _ = host.tick_animation();
        assert!(host.smooth_cursor.0 >= 400.0);
        assert!(host.smooth_cursor.0 <= 1400.0);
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

        // 源裁剪窗严格不超过画布边界且随缩放因子居中于光标。
        let src_rect = compute_zoom_source_rect(1920.0, 1080.0, 960.0, 540.0, 2.0);
        assert!((src_rect.width() - 960.0).abs() < 0.5);
        assert!((src_rect.height() - 540.0).abs() < 0.5);
        assert!((src_rect.left - 480.0).abs() < 0.5);
        assert!((src_rect.top - 270.0).abs() < 0.5);

        // D2D 离屏冒烟验证径向渐变压暗层、光晕描边与 CinemaZoom 渲染管线均无崩溃且产生有效像素。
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
        // 四角应当接近暗幕透明度（非纯透明，证明径向渐变蒙版生效），中心孔应当更通透。
        let corner_alpha = spot_buf.as_bytes()[3];
        let center_idx = (180 * spot_buf.stride()) + 320 * 4 + 3;
        let center_alpha = spot_buf.as_bytes()[center_idx];
        assert!(
            corner_alpha > center_alpha + 40,
            "radial aperture expected darker corners ({corner_alpha}) than center ({center_alpha})"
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

        // 测试结束后显式销毁可能存在的原生窗句柄，绝不泄漏。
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

        // zoomWheelAdjust == false 时 Ctrl+滚轮不得修改倍率；开启后允许调倍
        let unchanged = host.adjust_zoom_by_wheel(120);
        assert!((unchanged - 2.75).abs() < 0.01);

        // 负坐标多屏虚拟桌面下，center_local、ripples、trail 都必须扣除 avoidance_bounds 原点偏移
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

        // 纯光标 CinemaZoom 模式：D2D 渲染不得压暗全屏或绘制聚光灯蒙版，且单击不退场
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

        // inline_settings 在 toggle_by_hotkey_with_settings 开启前先同步，防止首帧误走 Spotlight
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

        // 流式 MouseWheel 调整聚光灯半径，经典聚光灯下按任意非修饰键退出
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

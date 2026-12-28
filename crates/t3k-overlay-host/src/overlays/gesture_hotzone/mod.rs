//! 多屏手势轨迹实时窗 & 8 触发角微光指示器 (`overlays/gesture_hotzone/mod.rs`)。
//!
//! 严格落实 FocusAssistAvoidance 与多屏混合 DPI 契约：
//! - 彻底消除硬编码 `1920x1080` 与 `dpi_scale = 1.0`，统一调用 `enumerate_monitor_topology` 与
//!   `shared_ui::overlay_effective_scale_for_point` 解析真实多屏负坐标拓扑与每屏 DPI；
//! - `Tools3000_GestureTrailOverlay` 始终基于 `compute_local_trail_bounds` 计算局部最小包围盒，
//!   绝对禁止创建全屏窗口（全屏退让 1px + `WS_EX_NOACTIVATE | WS_EX_TOOLWINDOW | WS_EX_TOPMOST | WS_EX_TRANSPARENT`）；
//! - `Tools3000_HotZoneIndicator` 严格守住 `<= 24px` 指示条厚度、0 抢焦与 0 鼠标/滚轮拦截。

pub mod hotzone_render;
pub mod trail_render;

use std::sync::{Mutex, OnceLock};

use t3k_gesture::{
    HotCornerState, HotZone, HotZoneGeometryParams, LocalTrailBounds, MonitorRectInfo,
    ScreenRect as GestureScreenRect, TrackPoint, compute_fullscreen_avoidance_span,
    compute_local_trail_bounds,
};
use t3k_graphics::RectI;
use t3k_ipc::InputStreamEventKind;
use t3k_ipc::shm_ring::InputStreamSlot;
use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, WPARAM};
use windows::Win32::UI::WindowsAndMessaging::{
    DefWindowProcW, HTTRANSPARENT, IDC_ARROW, MA_NOACTIVATE, SW_HIDE, ShowWindow, WM_CLOSE,
    WM_MOUSEACTIVATE, WM_NCHITTEST,
};

use crate::capture::live_window::screen_grab::enumerate_monitor_topology;
use crate::native_win::{
    ensure_layered_popup_window, hide_native_window, make_backdrop_query,
    present_layered_d2d_window, present_layered_glass_d2d_window, query_virtual_screen_full_rect,
};
use crate::overlay_i18n::OverlayI18n;
use crate::overlays::shared_ui::overlay_effective_scale_for_point;
use crate::theme_sync::OverlayThemeHub;

#[allow(unused_imports)]
pub use hotzone_render::{
    HotZoneRenderParams, MAX_HOTZONE_INDICATOR_THICKNESS_PX, compute_clamped_zone_indicator_rect,
    localized_hotzone_name, render_hotzone_scene_d2d,
};
#[allow(unused_imports)]
pub use trail_render::{
    GestureTrailRenderParams, HUD_BOTTOM_RESERVE_DIP, compute_hud_capsule_rect,
    parse_gesture_direction_icons, render_gesture_trail_scene_d2d,
};

pub const CLASS_GESTURE_TRAIL: &str = "Tools3000_GestureTrailOverlay";
pub const CLASS_HOT_ZONE_INDICATOR: &str = "Tools3000_HotZoneIndicator";

#[inline]
fn to_gesture_rect(r: RectI) -> GestureScreenRect {
    GestureScreenRect::new(r.left, r.top, r.right, r.bottom)
}

/// 查询真实多屏虚拟桌面全矩形与全部物理显示器列表（原生兼容负坐标与混合 DPI）。
fn query_real_virtual_topology() -> (GestureScreenRect, Vec<GestureScreenRect>, Vec<f32>) {
    let fallback = query_virtual_screen_full_rect();
    let topo = enumerate_monitor_topology(fallback);
    let mut union_l = i32::MAX;
    let mut union_t = i32::MAX;
    let mut union_r = i32::MIN;
    let mut union_b = i32::MIN;
    let mut mons = Vec::with_capacity(topo.monitor_rects.len());
    for mr in &topo.monitor_rects {
        if mr.is_valid() {
            union_l = union_l.min(mr.left);
            union_t = union_t.min(mr.top);
            union_r = union_r.max(mr.right);
            union_b = union_b.max(mr.bottom);
            mons.push(to_gesture_rect(*mr));
        }
    }
    let virt = if union_r > union_l && union_b > union_t {
        GestureScreenRect::new(union_l, union_t, union_r, union_b)
    } else {
        to_gesture_rect(fallback)
    };
    if mons.is_empty() {
        mons.push(virt);
    }
    (virt, mons, topo.effective_scales)
}

/// 纯函数：在 `compute_local_trail_bounds` 基础上按需为 HUD 胶囊预留底部/水平安全区，
/// 并严格保证永不覆盖整块显示器或整个虚拟桌面（专注助手避让 `vw-1, vh-1`）。
pub fn compute_trail_bounds_with_hud(
    points: &[TrackPoint],
    virt: GestureScreenRect,
    monitors: &[GestureScreenRect],
    dpi_scale: f64,
    has_hud: bool,
) -> Option<LocalTrailBounds> {
    let base = compute_local_trail_bounds(points, virt, monitors, dpi_scale, 24.0)?;
    if !has_hud {
        return Some(base);
    }
    let scale = dpi_scale.clamp(1.0, 4.0) as f32;
    let min_w = (220.0 * scale).ceil() as i32;
    let hud_reserve_h = (HUD_BOTTOM_RESERVE_DIP * scale).ceil() as i32;

    let mut left = base.rect.left;
    let mut top = base.rect.top;
    let mut right = base.rect.right;
    let mut bottom = base.rect.bottom.saturating_add(hud_reserve_h);

    if right - left < min_w {
        let extra = min_w - (right - left);
        left = left.saturating_sub(extra / 2);
        right = left.saturating_add(min_w);
    }

    // 严格钳位回虚拟屏，优先向内收缩保持尺寸
    if right > virt.right {
        let shift = right - virt.right;
        left = (left - shift).max(virt.left);
        right = virt.right;
    }
    if left < virt.left {
        let shift = virt.left - left;
        right = (right + shift).min(virt.right);
        left = virt.left;
    }
    if bottom > virt.bottom {
        let shift = bottom - virt.bottom;
        top = (top - shift).max(virt.top);
        bottom = virt.bottom;
    }
    if top < virt.top {
        top = virt.top;
    }

    let mut avoided = base.avoided_fullscreen;
    let max_vw = compute_fullscreen_avoidance_span(virt.width());
    let max_vh = compute_fullscreen_avoidance_span(virt.height());
    if (right - left) >= virt.width() && (bottom - top) >= virt.height() {
        right = left + max_vw;
        bottom = top + max_vh;
        avoided = true;
    }
    for mon in monitors {
        if !mon.is_valid() {
            continue;
        }
        if left <= mon.left
            && top <= mon.top
            && right >= mon.right
            && bottom >= mon.bottom
            && (right - left) == mon.width()
            && (bottom - top) == mon.height()
        {
            if right - left > 1 {
                right -= 1;
            }
            if bottom - top > 1 {
                bottom -= 1;
            }
            avoided = true;
        }
    }

    Some(LocalTrailBounds {
        rect: GestureScreenRect::new(left, top, right.max(left + 1), bottom.max(top + 1)),
        avoided_fullscreen: avoided,
    })
}

/// 手势轨迹最小包围盒视觉浮窗 (`Tools3000_GestureTrailOverlay`)。
#[derive(Debug, Clone)]
pub struct GestureTrailOverlay {
    pub visible: bool,
    pub points: Vec<TrackPoint>,
    pub hud_label: String,
    pub bounds: Option<LocalTrailBounds>,
    pub hwnd_raw: usize,
    pub gesture_code: String,
    pub cancelled: bool,
    pub fade_alpha: f32,
    pub fade_started_ms: Option<u64>,
    pub dpi_scale: f32,
}

impl Default for GestureTrailOverlay {
    fn default() -> Self {
        Self {
            visible: false,
            points: Vec::new(),
            hud_label: String::new(),
            bounds: None,
            hwnd_raw: 0,
            gesture_code: String::new(),
            cancelled: false,
            fade_alpha: 1.0,
            fade_started_ms: None,
            dpi_scale: 1.0,
        }
    }
}

const MAX_TRAIL_POINTS: usize = 2048;

impl GestureTrailOverlay {
    pub fn push_points_and_resize(&mut self, pts: &[TrackPoint]) {
        if pts.is_empty() {
            return;
        }
        self.points.extend_from_slice(pts);
        if self.points.len() > MAX_TRAIL_POINTS {
            let overflow = self.points.len() - MAX_TRAIL_POINTS;
            self.points.drain(..overflow);
        }
        self.cancelled = false;
        self.fade_alpha = 1.0;
        self.fade_started_ms = None;

        let anchor_pt = *self.points.last().expect("non-empty points");
        let (virt, monitors, _) = query_real_virtual_topology();
        let scale = overlay_effective_scale_for_point((anchor_pt.x, anchor_pt.y)).clamp(1.0, 4.0);
        self.dpi_scale = scale;

        let has_hud = !self.hud_label.trim().is_empty()
            || !self.gesture_code.trim().is_empty()
            || self.cancelled;
        let Some(b) = compute_trail_bounds_with_hud(
            &self.points,
            virt,
            &monitors,
            f64::from(scale),
            has_hud,
        ) else {
            return;
        };
        self.bounds = Some(b);
        self.visible = true;
        let _ = self.render_trail();
    }

    pub fn set_hud_label(&mut self, label: String) {
        self.hud_label = label;
        if self.visible && !self.points.is_empty() {
            let anchor_pt = *self.points.last().unwrap();
            let (virt, monitors, _) = query_real_virtual_topology();
            let scale = overlay_effective_scale_for_point((anchor_pt.x, anchor_pt.y)).clamp(1.0, 4.0);
            self.dpi_scale = scale;
            let has_hud = !self.hud_label.trim().is_empty()
                || !self.gesture_code.trim().is_empty()
                || self.cancelled;
            if let Some(b) = compute_trail_bounds_with_hud(
                &self.points,
                virt,
                &monitors,
                f64::from(scale),
                has_hud,
            ) {
                self.bounds = Some(b);
            }
            let _ = self.render_trail();
        }
    }

    #[allow(dead_code)]
    pub fn set_gesture_code(&mut self, code: String) {
        self.gesture_code = code;
        if self.visible {
            let _ = self.render_trail();
        }
    }

    #[allow(dead_code)]
    pub fn set_cancelled(&mut self, cancelled: bool) {
        self.cancelled = cancelled;
        if self.visible {
            let _ = self.render_trail();
        }
    }

    #[allow(dead_code)]
    pub fn set_fade_alpha(&mut self, alpha: f32) {
        self.fade_alpha = alpha.clamp(0.0, 1.0);
        if self.visible {
            let _ = self.render_trail();
        }
    }

    fn render_trail(&mut self) -> Result<(), String> {
        let Some(ref b) = self.bounds else {
            return Ok(());
        };
        let rect = RectI::new(
            b.rect.left,
            b.rect.top,
            b.rect.left + b.rect.width().max(24),
            b.rect.top + b.rect.height().max(24),
        );
        let hwnd = ensure_layered_popup_window(
            &mut self.hwnd_raw,
            CLASS_GESTURE_TRAIL,
            "Tools3000 Gesture Trail",
            Some(passive_gesture_wnd_proc),
            IDC_ARROW,
            rect,
            true,
            true,
            true,
            0,
        )?;
        let pts = self.points.clone();
        let hud = self.hud_label.clone();
        let code = self.gesture_code.clone();
        let cancelled = self.cancelled;
        let fade_alpha = self.fade_alpha;
        let dpi_scale = self.dpi_scale.clamp(1.0, 4.0);
        let snap = OverlayThemeHub::global().snapshot();
        let bq = make_backdrop_query(rect, &snap);

        present_layered_glass_d2d_window(
            "gesture_trail_overlay",
            hwnd,
            rect,
            12,
            252,
            true,
            Some(&bq),
            |gfx, rt, palette, style, bg_ctx| {
                let mut rp = GestureTrailRenderParams::new(
                    &pts,
                    (rect.left, rect.top),
                    (rect.width().max(24) as f32, rect.height().max(24) as f32),
                );
                rp.dpi_scale = dpi_scale;
                rp.hud_label = &hud;
                rp.gesture_code = &code;
                rp.is_recognized = !cancelled && (!hud.is_empty() || !code.is_empty() || pts.len() < 4);
                rp.cancelled = cancelled;
                rp.fade_alpha = fade_alpha;
                let i18n = OverlayI18n::global();
                render_gesture_trail_scene_d2d(gfx, rt, &rp, palette, style, bg_ctx, i18n);
            },
        )
    }

    pub fn consume_stream_points(&mut self, slots: &[InputStreamSlot]) -> usize {
        let mut pts = Vec::new();
        for s in slots {
            if s.event_kind == InputStreamEventKind::MouseMove as u32 {
                pts.push(TrackPoint { x: s.x, y: s.y });
            }
        }
        let n = pts.len();
        if n > 0 {
            self.push_points_and_resize(&pts);
        }
        n
    }

    /// 结束手势轨迹绘制并启动 ~400ms 平滑渐隐（保留最终识别码与动作 HUD 标签）。
    pub fn end_trail(&mut self, code: &str, hud_label: &str, cancelled: bool, now_ms: u64) {
        if !self.visible && self.points.is_empty() {
            return;
        }
        if !code.trim().is_empty() {
            self.gesture_code = code.trim().to_string();
        }
        if !hud_label.trim().is_empty() {
            self.hud_label = hud_label.trim().to_string();
        }
        self.cancelled = cancelled;
        self.fade_alpha = 1.0;
        self.fade_started_ms = Some(now_ms);
        if let Some(anchor_pt) = self.points.last().copied() {
            let (virt, monitors, _) = query_real_virtual_topology();
            let scale =
                overlay_effective_scale_for_point((anchor_pt.x, anchor_pt.y)).clamp(1.0, 4.0);
            self.dpi_scale = scale;
            let has_hud = !self.hud_label.trim().is_empty()
                || !self.gesture_code.trim().is_empty()
                || self.cancelled;
            if let Some(b) = compute_trail_bounds_with_hud(
                &self.points,
                virt,
                &monitors,
                f64::from(scale),
                has_hud,
            ) {
                self.bounds = Some(b);
            }
        }
        let _ = self.render_trail();
    }

    /// 步进手势轨迹 ~400ms 渐隐动画，结束后自动清空并隐藏浮窗。
    pub fn tick_fade(&mut self, now_ms: u64) -> bool {
        let Some(started) = self.fade_started_ms else {
            return false;
        };
        const TRAIL_FADE_MS: f32 = 400.0;
        let elapsed = now_ms.saturating_sub(started) as f32;
        if elapsed >= TRAIL_FADE_MS {
            self.clear();
            return false;
        }
        let next_alpha = (1.0 - elapsed / TRAIL_FADE_MS).clamp(0.0, 1.0);
        if (self.fade_alpha - next_alpha).abs() >= 0.02 {
            self.fade_alpha = next_alpha;
            if self.visible {
                let _ = self.render_trail();
            }
        }
        true
    }

    pub fn clear(&mut self) {
        self.points.clear();
        self.hud_label.clear();
        self.gesture_code.clear();
        self.cancelled = false;
        self.fade_alpha = 1.0;
        self.fade_started_ms = None;
        self.bounds = None;
        if self.visible {
            self.visible = false;
            hide_native_window("gesture_trail_overlay", self.hwnd_raw);
        }
    }
}

/// 屏幕 8 触发角微光指示条浮窗 (`Tools3000_HotZoneIndicator`)。
#[derive(Debug, Clone)]
pub struct HotZoneIndicatorOverlay {
    pub visible: bool,
    pub active_zone: HotZone,
    pub state: HotCornerState,
    pub indicator_rect: RectI,
    pub hwnd_raw: usize,
    pub dpi_scale: f32,
    pub dwell_progress: f32,
    pub pulsed: bool,
    pub action_label: String,
}

impl Default for HotZoneIndicatorOverlay {
    fn default() -> Self {
        Self {
            visible: false,
            active_zone: HotZone::None,
            state: HotCornerState::default(),
            indicator_rect: RectI::default(),
            hwnd_raw: 0,
            dpi_scale: 1.0,
            dwell_progress: 0.45,
            pulsed: false,
            action_label: String::new(),
        }
    }
}

impl HotZoneIndicatorOverlay {
    pub fn show_zone(&mut self, zone: HotZone, monitor_rect: RectI) {
        if zone == HotZone::None {
            self.hide();
            return;
        }
        let effective_mon_rect = if monitor_rect.is_valid() {
            monitor_rect
        } else {
            let fallback = query_virtual_screen_full_rect();
            let topo = enumerate_monitor_topology(fallback);
            topo.monitor_rects.first().copied().unwrap_or(fallback)
        };
        let cx = effective_mon_rect.left + effective_mon_rect.width() / 2;
        let cy = effective_mon_rect.top + effective_mon_rect.height() / 2;
        let dpi_scale = overlay_effective_scale_for_point((cx, cy)).clamp(1.0, 4.0);
        self.dpi_scale = dpi_scale;

        let mon = MonitorRectInfo {
            id: "active".to_string(),
            device_name: "DISPLAY".to_string(),
            display_name: "Active".to_string(),
            index: 0,
            is_primary: effective_mon_rect.left == 0 && effective_mon_rect.top == 0,
            rc_monitor: to_gesture_rect(effective_mon_rect),
            dpi_scale: f64::from(dpi_scale),
        };
        let params = HotZoneGeometryParams::default();
        let zr = compute_clamped_zone_indicator_rect(&mon, zone, &params);
        self.indicator_rect = RectI::new(zr.left, zr.top, zr.right, zr.bottom);
        self.active_zone = zone;
        self.state.active_zone = zone;
        self.state.hover_fired_for_entry = false;
        self.visible = true;
        let _ = self.render_indicator();
    }

    #[allow(dead_code)]
    pub fn set_dwell_progress(&mut self, progress: f32) {
        self.dwell_progress = progress.clamp(0.0, 1.0);
        if self.visible && self.active_zone != HotZone::None {
            let _ = self.render_indicator();
        }
    }

    #[allow(dead_code)]
    pub fn pulse_trigger(&mut self) {
        self.pulsed = true;
        self.state.hover_fired_for_entry = true;
        self.dwell_progress = 1.0;
        if self.visible && self.active_zone != HotZone::None {
            let _ = self.render_indicator();
        }
    }

    fn render_indicator(&mut self) -> Result<(), String> {
        let rect = self.indicator_rect;
        if !rect.is_valid() {
            return Ok(());
        }
        let hwnd = ensure_layered_popup_window(
            &mut self.hwnd_raw,
            CLASS_HOT_ZONE_INDICATOR,
            "Tools3000 HotZone",
            Some(passive_gesture_wnd_proc),
            IDC_ARROW,
            rect,
            true,
            true,
            true,
            0,
        )?;
        let zone = self.active_zone;
        let dpi_scale = self.dpi_scale.clamp(1.0, 4.0);
        let dwell = self.dwell_progress;
        let pulsed = self.pulsed || self.state.hover_fired_for_entry;
        let action_label = self.action_label.clone();

        present_layered_d2d_window(
            "hot_zone_indicator",
            hwnd,
            rect,
            6,
            245,
            true,
            None,
            |gfx, rt, palette, style| {
                let mut rp = HotZoneRenderParams::new(
                    zone,
                    (rect.width().max(4) as f32, rect.height().max(4) as f32),
                    dpi_scale,
                );
                rp.dwell_progress = dwell;
                rp.pulsed = pulsed;
                rp.action_label = &action_label;
                rp.show_label_capsule = false;
                let i18n = OverlayI18n::global();
                render_hotzone_scene_d2d(gfx, rt, &rp, palette, style, None, i18n);
            },
        )
    }

    pub fn hide(&mut self) {
        self.active_zone = HotZone::None;
        self.state.active_zone = HotZone::None;
        self.state.hover_fired_for_entry = false;
        self.pulsed = false;
        self.dwell_progress = 0.45;
        if self.visible {
            self.visible = false;
            hide_native_window("hot_zone_indicator", self.hwnd_raw);
        }
    }
}

static GESTURE_TRAIL: OnceLock<Mutex<GestureTrailOverlay>> = OnceLock::new();
static HOT_ZONE_IND: OnceLock<Mutex<HotZoneIndicatorOverlay>> = OnceLock::new();

pub fn global_gesture_trail() -> &'static Mutex<GestureTrailOverlay> {
    GESTURE_TRAIL.get_or_init(|| Mutex::new(GestureTrailOverlay::default()))
}

pub fn global_hot_zone_indicator() -> &'static Mutex<HotZoneIndicatorOverlay> {
    HOT_ZONE_IND.get_or_init(|| Mutex::new(HotZoneIndicatorOverlay::default()))
}

unsafe extern "system" fn passive_gesture_wnd_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    match msg {
        WM_MOUSEACTIVATE => LRESULT(MA_NOACTIVATE as isize),
        WM_NCHITTEST => LRESULT(HTTRANSPARENT as isize),
        WM_CLOSE => {
            unsafe {
                let _ = ShowWindow(hwnd, SW_HIDE);
            }
            LRESULT(0)
        }
        _ => unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) },
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;
    use t3k_gesture::ALL_HOT_ZONES;
    use t3k_graphics::{FloatingOverlayStyle, SurfaceMaterial, ThemePalette};
    use t3k_i18n::UiLanguage;

    fn test_i18n(lang: UiLanguage) -> OverlayI18n {
        let cat = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .parent()
            .and_then(|p| p.parent())
            .map(|root| root.join("resources").join("locales").join("native"));
        OverlayI18n::with_dirs(cat, None, lang)
    }

    #[test]
    fn negative_multimonitor_and_mixed_dpi_local_trail_bounds_never_go_fullscreen() {
        let left_mon = GestureScreenRect::new(-1920, -120, 0, 960);
        let primary_mon = GestureScreenRect::new(0, 0, 2560, 1440);
        let virt = GestureScreenRect::new(-1920, -120, 2560, 1440);
        let monitors = [left_mon, primary_mon];

        // 1. 左侧负坐标副屏 (150% DPI) 的局部手势轨迹
        let pts_neg = [
            TrackPoint { x: -1200, y: 200 },
            TrackPoint { x: -980, y: 200 },
            TrackPoint { x: -980, y: 420 },
        ];
        let b_neg = compute_trail_bounds_with_hud(&pts_neg, virt, &monitors, 1.5, true)
            .expect("neg bounds");
        assert!(b_neg.rect.left < 0 && b_neg.rect.right <= 0);
        assert!(b_neg.rect.width() < left_mon.width());
        assert!(b_neg.rect.height() < left_mon.height());

        // 2. 跨双屏超长轨迹，必须严格退让避免触发 Focus Assist 全屏判定
        let pts_span = [
            TrackPoint { x: -1920, y: -120 },
            TrackPoint { x: 2559, y: 1439 },
        ];
        let b_span = compute_trail_bounds_with_hud(&pts_span, virt, &monitors, 2.0, true)
            .expect("span bounds");
        assert!(b_span.avoided_fullscreen);
        assert!(
            b_span.rect.width() < virt.width() || b_span.rect.height() < virt.height(),
            "must never cover full virtual screen"
        );
    }

    #[test]
    fn all_eight_hotzones_enforce_24px_thickness_across_dpi_and_negative_monitors() {
        let params = HotZoneGeometryParams::default();
        for &dpi_scale in &[1.0, 1.5, 2.0, 2.5] {
            let mon = MonitorRectInfo {
                id: "neg_left".to_string(),
                device_name: "DISPLAY2".to_string(),
                display_name: "Left 4K".to_string(),
                index: 1,
                is_primary: false,
                rc_monitor: GestureScreenRect::new(-2560, -200, 0, 1240),
                dpi_scale,
            };
            for &zone in &ALL_HOT_ZONES {
                let zr = compute_clamped_zone_indicator_rect(&mon, zone, &params);
                assert!(zr.is_valid(), "invalid rect for {zone:?} @ {dpi_scale}x");
                assert!(zr.left >= mon.rc_monitor.left && zr.right <= mon.rc_monitor.right);
                assert!(zr.top >= mon.rc_monitor.top && zr.bottom <= mon.rc_monitor.bottom);
                if zone.is_corner() {
                    assert!(zr.width() <= 24 && zr.height() <= 24);
                } else if matches!(zone, HotZone::LeftEdge | HotZone::RightEdge) {
                    assert!(zr.width() <= 24, "edge width {} > 24 for {zone:?}", zr.width());
                } else {
                    assert!(zr.height() <= 24, "edge height {} > 24 for {zone:?}", zr.height());
                }
            }
        }
    }

    #[test]
    fn gesture_trail_and_hotzone_hwnd_and_d2d_offscreen_render_cleanly() {
        let _ui_guard = crate::native_win::lock_test_ui();
        let mut trail = GestureTrailOverlay::default();
        trail.set_gesture_code("R-D".to_string());
        trail.set_hud_label("关闭标签页".to_string());
        trail.push_points_and_resize(&[
            TrackPoint { x: 400, y: 300 },
            TrackPoint { x: 520, y: 305 },
            TrackPoint { x: 520, y: 430 },
        ]);
        let b = trail.bounds.expect("bounds");
        assert!(b.rect.width() < 500 && b.rect.height() < 500);
        trail.clear();
        assert!(!trail.visible);
        crate::native_win::destroy_native_window("gesture_trail_overlay", &mut trail.hwnd_raw);

        let mut hz = HotZoneIndicatorOverlay::default();
        hz.show_zone(HotZone::RightEdge, RectI::new(0, 0, 1920, 1080));
        assert!(hz.indicator_rect.width() <= 24);
        hz.hide();
        crate::native_win::destroy_native_window("hot_zone_indicator", &mut hz.hwnd_raw);

        let gfx = crate::render::d2d::SharedGraphics::new().expect("SharedGraphics");
        let i18n_zh = test_i18n(UiLanguage::ZhCN);
        let i18n_ar = test_i18n(UiLanguage::ArSA);
        let pal_dark = ThemePalette::resolve_for_state(true, false, SurfaceMaterial::Acrylic, "blue");
        let pal_hc = ThemePalette::resolve_for_state(true, true, SurfaceMaterial::PurePorcelain, "cyan");

        let img = crate::visual_snapshot::render_d2d_offscreen_premul(&gfx, 640, 420, |rt| {
            let pts = [
                TrackPoint::new(80, 100),
                TrackPoint::new(220, 104),
                TrackPoint::new(260, 140),
                TrackPoint::new(265, 290),
            ];
            let mut rp = GestureTrailRenderParams::new(&pts, (0, 0), (420.0, 360.0));
            rp.hud_label = "关闭标签页";
            rp.gesture_code = "R-D";
            render_gesture_trail_scene_d2d(
                &gfx,
                rt,
                &rp,
                &pal_dark,
                FloatingOverlayStyle::Frosted,
                None,
                &i18n_zh,
            );

            let mut hp = HotZoneRenderParams::new(HotZone::TopRight, (200.0, 120.0), 1.0);
            hp.origin = (420.0, 20.0);
            hp.action_label = "截图";
            hp.show_label_capsule = true;
            render_hotzone_scene_d2d(
                &gfx,
                rt,
                &hp,
                &pal_hc,
                FloatingOverlayStyle::Solid,
                None,
                &i18n_ar,
            );
        })
        .expect("offscreen gesture_hotzone render");
        assert_eq!((img.width(), img.height()), (640, 420));
    }
}

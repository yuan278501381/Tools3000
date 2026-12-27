//! 鼠标手势轨迹实时窗 & 屏幕触发角微光指示器 (`overlays/gesture_hotzone.rs`)。
//!
//! 严格落实 FocusAssistAvoidance：
//! - `Tools3000_GestureTrailOverlay` 始终基于 `compute_local_trail_bounds` 计算局部最小包围盒，**严禁建虚拟全屏窗**；
//! - `Tools3000_HotZoneIndicatorOverlay` 基于 `compute_zone_indicator_rect` 计算 8 热区最小局部矩形；
//! - 实时坐标点经 Channel 2 `InputStreamConsumer` 或 IPC `gesture.trailPoint` 接收（0 低级钩子）。

use std::sync::{Mutex, OnceLock};

use t3k_gesture::{
    HotCornerState, HotZone, HotZoneGeometryParams, LocalTrailBounds, MonitorRectInfo,
    ScreenRect as GestureScreenRect, TrackPoint, compute_local_trail_bounds,
    compute_zone_indicator_rect,
};
use t3k_graphics::{RectF, RectI};
use t3k_ipc::InputStreamEventKind;
use t3k_ipc::shm_ring::InputStreamSlot;
use windows::Foundation::Numerics::Vector2;
use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, WPARAM};
use windows::Win32::UI::WindowsAndMessaging::{
    DefWindowProcW, IDC_ARROW, SW_HIDE, ShowWindow, WM_CLOSE,
};

use crate::native_win::{
    color_to_d2d, draw_themed_text_d2d, ensure_layered_popup_window, hide_native_window,
    present_layered_d2d_window,
};
use crate::render::d2d::{TextAlign, TextParaAlign, TextWeight};

pub const CLASS_GESTURE_TRAIL: &str = "Tools3000_GestureTrailOverlay";
pub const CLASS_HOT_ZONE_INDICATOR: &str = "Tools3000_HotZoneIndicator";

/// 手势轨迹最小包围盒视觉浮窗 (`Tools3000_GestureTrailOverlay`)。
#[derive(Debug, Clone, Default)]
pub struct GestureTrailOverlay {
    pub visible: bool,
    pub points: Vec<TrackPoint>,
    pub hud_label: String,
    pub bounds: Option<LocalTrailBounds>,
    pub hwnd_raw: usize,
}

impl GestureTrailOverlay {
    pub fn push_points_and_resize(&mut self, pts: &[TrackPoint]) {
        if pts.is_empty() {
            return;
        }
        self.points.extend_from_slice(pts);
        let virt = GestureScreenRect::new(0, 0, 1920, 1080);
        let monitors = [virt];
        let Some(b) = compute_local_trail_bounds(&self.points, virt, &monitors, 1.0, 18.0) else {
            return;
        };
        self.bounds = Some(b);
        self.visible = true;
        let _ = self.render_trail();
    }

    pub fn set_hud_label(&mut self, label: String) {
        self.hud_label = label;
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
        present_layered_d2d_window(
            "gesture_trail_overlay",
            hwnd,
            rect,
            6,
            250,
            true,
            None,
            |gfx, rt, palette, _| {
                if let Ok(br) =
                    unsafe { rt.CreateSolidColorBrush(&color_to_d2d(palette.accent), None) }
                {
                    for pair in pts.windows(2) {
                        let p0 = Vector2 {
                            x: (pair[0].x - rect.left) as f32,
                            y: (pair[0].y - rect.top) as f32,
                        };
                        let p1 = Vector2 {
                            x: (pair[1].x - rect.left) as f32,
                            y: (pair[1].y - rect.top) as f32,
                        };
                        unsafe {
                            rt.DrawLine(p0, p1, &br, 3.5, None);
                        }
                    }
                }
                if !hud.is_empty() {
                    let w = rect.width().max(24) as f32;
                    let h = rect.height().max(24) as f32;
                    draw_themed_text_d2d(
                        gfx,
                        rt,
                        &hud,
                        RectF::new(4.0, (h - 24.0).max(0.0), w - 4.0, h),
                        palette.primary_text,
                        12.0,
                        TextWeight::SemiBold,
                        TextAlign::Center,
                        TextParaAlign::Center,
                    );
                }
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

    pub fn clear(&mut self) {
        self.points.clear();
        self.hud_label.clear();
        self.bounds = None;
        if self.visible {
            self.visible = false;
            hide_native_window("gesture_trail_overlay", self.hwnd_raw);
        }
    }
}

/// 屏幕 8 触发角微光指示条浮窗 (`Tools3000_HotZoneIndicatorOverlay`)。
#[derive(Debug, Clone, Default)]
pub struct HotZoneIndicatorOverlay {
    pub visible: bool,
    pub active_zone: HotZone,
    pub state: HotCornerState,
    pub indicator_rect: RectI,
    pub hwnd_raw: usize,
}

impl HotZoneIndicatorOverlay {
    pub fn show_zone(&mut self, zone: HotZone, monitor_rect: RectI) {
        if zone == HotZone::None {
            self.hide();
            return;
        }
        let mon = MonitorRectInfo {
            id: "primary".to_string(),
            device_name: "DISPLAY1".to_string(),
            display_name: "Primary".to_string(),
            index: 0,
            is_primary: true,
            rc_monitor: GestureScreenRect::new(
                monitor_rect.left,
                monitor_rect.top,
                monitor_rect.right,
                monitor_rect.bottom,
            ),
            dpi_scale: 1.0,
        };
        let params = HotZoneGeometryParams::default();
        let zr = compute_zone_indicator_rect(&mon, zone, &params);
        self.indicator_rect = RectI::new(zr.left, zr.top, zr.right, zr.bottom);
        self.active_zone = zone;
        self.state.active_zone = zone;
        self.state.hover_fired_for_entry = false;
        self.visible = true;
        let _ = self.render_indicator();
    }

    fn render_indicator(&mut self) -> Result<(), String> {
        let rect = self.indicator_rect;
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
        present_layered_d2d_window(
            "hot_zone_indicator",
            hwnd,
            rect,
            4,
            230,
            true,
            None,
            |_gfx, rt, palette, _| {
                let tint = if self.state.hover_fired_for_entry {
                    palette.primary_text
                } else {
                    palette.accent
                };
                if let Ok(br) = unsafe { rt.CreateSolidColorBrush(&color_to_d2d(tint), None) } {
                    let w = rect.width().max(1) as f32;
                    let h = rect.height().max(1) as f32;
                    unsafe {
                        rt.FillRectangle(&crate::render::d2d::rect_f(0.0, 0.0, w, h), &br);
                    }
                }
            },
        )
    }

    pub fn hide(&mut self) {
        self.active_zone = HotZone::None;
        self.state.active_zone = HotZone::None;
        self.state.hover_fired_for_entry = false;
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
    if msg == WM_CLOSE {
        unsafe {
            let _ = ShowWindow(hwnd, SW_HIDE);
        }
        return LRESULT(0);
    }
    unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn gesture_trail_uses_local_minimal_bounding_box_not_fullscreen() {
        let _ui_guard = crate::native_win::lock_test_ui();
        let mut trail = GestureTrailOverlay::default();
        trail.push_points_and_resize(&[
            TrackPoint { x: 400, y: 300 },
            TrackPoint { x: 520, y: 410 },
        ]);
        let b = trail.bounds.expect("bounds");
        assert!(b.rect.width() < 300 && b.rect.height() < 300);
        trail.clear();
        assert!(!trail.visible);
        crate::native_win::destroy_native_window("gesture_trail_overlay", &mut trail.hwnd_raw);
    }
}

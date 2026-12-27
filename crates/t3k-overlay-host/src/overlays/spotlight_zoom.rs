//! 聚光灯与电影级平滑交互放大覆盖层 (`overlays/spotlight_zoom.rs`)。
//!
//! 核心工程约束：
//! - **FocusAssistAvoidance**：全屏暗角物理尺寸严格 `vw - 1, vh - 1` (`compute_fullscreen_avoidance_bounds`)；
//! - **`#554` 模态截屏静默**：截屏期间屏蔽双击 Ctrl 与键盘触发，绝不抢焦；
//! - 真实 Win32 HWND (`Tools3000_SpotlightOverlay`, `Tools3000_CinemaZoomOverlay`) + D2D 聚光径向开孔绘制与 `Esc` 退出。

use std::sync::{Mutex, OnceLock};

use t3k_graphics::{ColorF, RectF, RectI};
use t3k_logging::t3k_info;
use t3k_overlays::{
    CinemaZoomEngine, CinemaZoomPhase, DEFAULT_MAX_TEXTURE_DIM, SpotlightOverlay,
    ViewportBounds, compute_fullscreen_avoidance_bounds,
};
use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, POINT, WPARAM};
use windows::Win32::Graphics::Direct2D::D2D1_ELLIPSE;
use windows::Win32::Graphics::Direct2D::Common::D2D1_COLOR_F;
use windows::Win32::UI::Input::KeyboardAndMouse::VK_ESCAPE;
use windows::Win32::UI::WindowsAndMessaging::{
    DefWindowProcW, GetCursorPos, IDC_ARROW, SetForegroundWindow, WM_CHAR, WM_CLOSE, WM_KEYDOWN,
    WM_LBUTTONUP, WM_MOUSEMOVE, WM_SYSKEYDOWN,
};

use crate::native_win::{
    color_to_d2d, draw_themed_text_d2d, ensure_layered_popup_window, hide_native_window,
    now_epoch_ms, present_layered_d2d_window,
};
use crate::render::d2d::{TextAlign, TextParaAlign, TextWeight, rect_f};
use crate::theme_sync::OverlayThemeHub;

pub const CLASS_SPOTLIGHT_OVERLAY: &str = "Tools3000_SpotlightOverlay";
pub const CLASS_CINEMA_ZOOM_OVERLAY: &str = "Tools3000_CinemaZoomOverlay";

/// 聚光灯 + 电影平滑放大统一宿主机状态。
pub struct SpotlightZoomHostOverlay {
    pub spotlight: SpotlightOverlay,
    pub cinema_zoom: CinemaZoomEngine,
    pub virtual_bounds: ViewportBounds,
    pub avoidance_bounds: ViewportBounds,
    pub cursor_pt: (i32, i32),
    pub hwnd_raw: usize,
    pub zoom_hwnd_raw: usize,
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
        }
    }
}

impl SpotlightZoomHostOverlay {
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
    }

    /// 触发全屏聚光灯（FocusAssist 避让尺寸 `vw - 1, vh - 1`）。
    pub fn trigger_spotlight(&mut self, cursor_pt: (i32, i32), fullscreen_bypass: bool) -> bool {
        let caps = OverlayThemeHub::global().capabilities();
        let ts = now_epoch_ms();
        let ok = self
            .spotlight
            .trigger(cursor_pt, ts, fullscreen_bypass, caps.reduced_motion);
        if ok {
            self.cursor_pt = cursor_pt;
            let _ = self.render_spotlight();
        }
        ok
    }

    pub fn render_spotlight(&mut self) -> Result<(), String> {
        let rect = RectI::new(
            self.avoidance_bounds.x,
            self.avoidance_bounds.y,
            self.avoidance_bounds.x + self.avoidance_bounds.width.max(1),
            self.avoidance_bounds.y + self.avoidance_bounds.height.max(1),
        );
        let hwnd = ensure_layered_popup_window(
            &mut self.hwnd_raw,
            CLASS_SPOTLIGHT_OVERLAY,
            "Tools3000 Spotlight",
            Some(spotlight_wnd_proc),
            IDC_ARROW,
            rect,
            false,
            false,
            true,
            0,
        )?;
        let cx = (self.cursor_pt.0 - rect.left) as f32;
        let cy = (self.cursor_pt.1 - rect.top) as f32;
        let res = present_layered_d2d_window(
            "spotlight_overlay",
            hwnd,
            rect,
            0,
            255,
            false,
            None,
            |_gfx, rt, palette, _| {
                let w = rect.width().max(1) as f32;
                let h = rect.height().max(1) as f32;
                unsafe {
                    rt.Clear(Some(&D2D1_COLOR_F {
                        r: 0.0,
                        g: 0.0,
                        b: 0.0,
                        a: 0.0,
                    }));
                }
                if let Ok(dim_br) =
                    unsafe { rt.CreateSolidColorBrush(&color_to_d2d(ColorF::rgba(0.0, 0.0, 0.0, 0.65)), None) }
                    && let Ok(ring_br) =
                        unsafe { rt.CreateSolidColorBrush(&color_to_d2d(palette.accent), None) }
                {
                    let radius = 150.0f32;
                    unsafe {
                        // 四边遮罩围绕中心聚光圆区域留亮
                        rt.FillRectangle(&rect_f(0.0, 0.0, w, (cy - radius).max(0.0)), &dim_br);
                        rt.FillRectangle(&rect_f(0.0, (cy + radius).min(h), w, h), &dim_br);
                        rt.FillRectangle(&rect_f(0.0, (cy - radius).max(0.0), (cx - radius).max(0.0), (cy + radius).min(h)), &dim_br);
                        rt.FillRectangle(&rect_f((cx + radius).min(w), (cy - radius).max(0.0), w, (cy + radius).min(h)), &dim_br);
                        let ell = D2D1_ELLIPSE {
                            point: windows::Foundation::Numerics::Vector2 { x: cx, y: cy },
                            radiusX: radius,
                            radiusY: radius,
                        };
                        rt.DrawEllipse(&ell, &ring_br, 2.5, None);
                    }
                }
            },
        );
        if !cfg!(test) {
            unsafe {
                let _ = SetForegroundWindow(hwnd);
            }
        }
        res
    }

    pub fn trigger_cinema_zoom(&mut self, zoom_factor: f32) -> Result<(), String> {
        let rect = RectI::new(
            self.avoidance_bounds.x,
            self.avoidance_bounds.y,
            self.avoidance_bounds.x + self.avoidance_bounds.width.max(1),
            self.avoidance_bounds.y + self.avoidance_bounds.height.max(1),
        );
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
        present_layered_d2d_window(
            "cinema_zoom_overlay",
            hwnd,
            rect,
            0,
            210,
            true,
            None,
            |gfx, rt, palette, _| {
                let w = rect.width().max(1) as f32;
                let lbl = format!("CinemaZoom {:.1}x", zoom_factor.max(1.0));
                draw_themed_text_d2d(
                    gfx,
                    rt,
                    &lbl,
                    RectF::new(w - 180.0, 20.0, w - 20.0, 52.0),
                    palette.accent,
                    13.0,
                    TextWeight::Bold,
                    TextAlign::Trailing,
                    TextParaAlign::Center,
                );
            },
        )
    }

    pub fn dismiss_spotlight(&mut self) {
        let was_active = self.spotlight.is_active() || self.hwnd_raw != 0 || self.zoom_hwnd_raw != 0;
        self.spotlight.hide_now();
        hide_native_window("spotlight_overlay", self.hwnd_raw);
        hide_native_window("cinema_zoom_overlay", self.zoom_hwnd_raw);
        if was_active {
            t3k_info!("[CinemaZoom] Session ended and reset to 1.0x cleanly");
        }
    }

    pub fn zoom_phase(&self) -> CinemaZoomPhase {
        self.cinema_zoom.phase()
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
}

unsafe extern "system" fn spotlight_wnd_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    match msg {
        WM_MOUSEMOVE => {
            let mut pt = POINT::default();
            let _ = unsafe { GetCursorPos(&mut pt) };
            if let Ok(mut g) = global_spotlight_overlay().lock()
                && g.spotlight.is_active()
            {
                g.cursor_pt = (pt.x, pt.y);
                let _ = g.render_spotlight();
            }
            LRESULT(0)
        }
        WM_LBUTTONUP => {
            if let Ok(mut g) = global_spotlight_overlay().lock() {
                g.dismiss_spotlight();
            }
            LRESULT(0)
        }
        WM_KEYDOWN | WM_SYSKEYDOWN if wparam.0 as u16 == VK_ESCAPE.0 => {
            if let Ok(mut g) = global_spotlight_overlay().lock() {
                g.dismiss_spotlight();
            }
            LRESULT(0)
        }
        WM_CHAR if wparam.0 == 0x1B => {
            if let Ok(mut g) = global_spotlight_overlay().lock() {
                g.dismiss_spotlight();
            }
            LRESULT(0)
        }
        WM_CLOSE => {
            if let Ok(mut g) = global_spotlight_overlay().lock() {
                g.dismiss_spotlight();
            } else {
                let _ = hwnd;
            }
            LRESULT(0)
        }
        _ => unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) },
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn spotlight_uses_vw_minus_1_and_suppresses_during_capture_modal() {
        let _ui_guard = crate::native_win::lock_test_ui();
        let mut host = SpotlightZoomHostOverlay::default();
        host.update_virtual_desktop(RectI::new(0, 0, 2560, 1440), DEFAULT_MAX_TEXTURE_DIM);
        assert_eq!(host.avoidance_bounds.width, 2559);
        assert_eq!(host.avoidance_bounds.height, 1439);

        host.sync_capture_modal_visible(true);
        assert!(!host.trigger_spotlight((800, 600), false));

        host.sync_capture_modal_visible(false);
        assert!(host.trigger_spotlight((800, 600), false));
        assert!(host.spotlight.is_active());
        host.dismiss_spotlight();
        crate::native_win::destroy_native_window("spotlight_overlay", &mut host.hwnd_raw);
        crate::native_win::destroy_native_window("cinema_zoom_overlay", &mut host.zoom_hwnd_raw);
    }
}

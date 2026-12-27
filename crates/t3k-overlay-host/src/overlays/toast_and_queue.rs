//! Toast、粘贴队列浮窗、快捷键 HUD 提示条与动作流直框 (`overlays/toast_and_queue.rs`)。
//!
//! 全部创建真实 Win32 HWND 并以 D2D/Layered + 五档材质 + `OverlayThemeHub` + 通用圆角呈现。

use std::sync::{Mutex, OnceLock};

use t3k_graphics::{ColorF, RectF, RectI, ShortcutHintMetrics};
use t3k_overlays::{
    PasteQueueButtonId, PasteQueueLayoutMetrics, PasteQueueOverlay, PasteQueueSnapshot,
    QuickRegionMarqueeOverlay, ToastGlassPalette, ToastOverlay, ToastStyle,
};
use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, WPARAM};
use windows::Win32::UI::Input::KeyboardAndMouse::VK_ESCAPE;
use windows::Win32::UI::WindowsAndMessaging::{
    DefWindowProcW, IDC_ARROW, IDC_HAND, WM_CLOSE, WM_KEYDOWN, WM_LBUTTONUP,
};

use crate::ipc_client::OverlayIpcClient;
use crate::native_win::{
    color_to_d2d, draw_themed_card_d2d, draw_themed_card_with_backdrop_d2d, draw_themed_text_d2d,
    ensure_layered_popup_window, hide_native_window, make_backdrop_query, now_epoch_ms,
    present_layered_d2d_window, present_layered_glass_d2d_window,
};
use crate::render::d2d::{TextAlign, TextParaAlign, TextWeight, rect_f, rounded_rect};
use crate::theme_sync::OverlayThemeHub;

pub const CLASS_TOAST_OVERLAY: &str = "Tools3000_ToastOverlay";
pub const CLASS_PASTE_QUEUE_OVERLAY: &str = "Tools3000_PasteQueueOverlay";
pub const CLASS_MARQUEE_OVERLAY: &str = "Tools3000_QuickRegionMarqueeOverlay";

/// 1. 全局清透冰晶毛玻璃轻提示宿主 (`Tools3000_ToastOverlay`)。
pub struct ToastHostOverlay {
    inner: ToastOverlay,
    rect: RectI,
    dpi_scale: f32,
    pub hwnd_raw: usize,
}

impl Default for ToastHostOverlay {
    fn default() -> Self {
        Self {
            inner: ToastOverlay::new(),
            rect: RectI::new(760, 80, 1160, 128),
            dpi_scale: 1.0,
            hwnd_raw: 0,
        }
    }
}

impl ToastHostOverlay {
    pub fn show(&mut self, text: &str, work_area: RectI) -> bool {
        let hub = OverlayThemeHub::global();
        let snap = hub.snapshot();
        let caps = &snap.capabilities;
        let ok = self.inner.show_toast(text, now_epoch_ms(), caps);
        if ok {
            let _palette = ToastGlassPalette::resolve_with_capabilities(snap.effective_dark, caps);
            let font_px = ToastStyle::resolve_font_size(self.dpi_scale, caps.text_scale_factor);
            let est_w = ((self.inner.display_text().chars().count() as f32) * font_px * 0.85 + 64.0)
                .clamp(160.0, 560.0) as i32;
            let h = ((40.0 * self.dpi_scale.max(1.0)).round() as i32).max(36);
            let x = work_area.left + (work_area.width() - est_w) / 2;
            let y = work_area.top + 32;
            self.rect = RectI::new(x, y, x + est_w, y + h);
            let _ = self.render_toast();
        }
        ok
    }

    fn render_toast(&mut self) -> Result<(), String> {
        let rect = self.rect;
        let hwnd = ensure_layered_popup_window(
            &mut self.hwnd_raw,
            CLASS_TOAST_OVERLAY,
            "Tools3000 Toast",
            Some(passive_toast_wnd_proc),
            IDC_ARROW,
            rect,
            true,
            true,
            true,
            0,
        )?;
        let snap = OverlayThemeHub::global().snapshot();
        let bq = make_backdrop_query(rect, &snap);
        let msg = self.text().to_string();
        present_layered_glass_d2d_window(
            "toast_overlay",
            hwnd,
            rect,
            12,
            245,
            true,
            Some(&bq),
            |gfx, rt, palette, style, bg_ctx| {
                let w = rect.width().max(1) as f32;
                let h = rect.height().max(1) as f32;
                draw_themed_card_with_backdrop_d2d(rt, w, h, 12.0, palette, style, bg_ctx);
                draw_themed_text_d2d(
                    gfx,
                    rt,
                    &msg,
                    RectF::new(14.0, 4.0, w - 14.0, h - 4.0),
                    palette.primary_text,
                    12.5,
                    TextWeight::SemiBold,
                    TextAlign::Center,
                    TextParaAlign::Center,
                );
            },
        )
    }

    pub fn tick(&mut self) -> bool {
        let caps = OverlayThemeHub::global().capabilities();
        let alive = self.inner.tick(now_epoch_ms(), &caps);
        if !alive && self.hwnd_raw != 0 {
            hide_native_window("toast_overlay", self.hwnd_raw);
        }
        alive
    }

    pub fn text(&self) -> &str {
        self.inner.display_text()
    }
}

/// 2. 粘贴队列交互式浮层 (`Tools3000_PasteQueueOverlay`)。
#[derive(Debug, Clone, Default)]
pub struct PasteQueueHostOverlay {
    pub visible: bool,
    pub snapshot: PasteQueueSnapshot,
    pub layout: Option<PasteQueueLayoutMetrics>,
    pub rect: RectI,
    pub dpi_scale: f32,
    pub hwnd_raw: usize,
}

impl PasteQueueHostOverlay {
    pub fn update_and_show(&mut self, snapshot: PasteQueueSnapshot, work_area: RectI) {
        let caps = OverlayThemeHub::global().capabilities();
        let dpi = if self.dpi_scale > 0.5 { self.dpi_scale } else { 1.0 };
        let text_scale = caps.text_scale_factor.max(1.0);
        let metrics =
            PasteQueueOverlay::compute_layout_metrics(dpi, text_scale, work_area.width());
        let (x, y) = PasteQueueOverlay::compute_default_position(
            work_area,
            metrics.window_width,
            metrics.window_height,
            dpi,
        );
        self.rect = RectI::new(x, y, x + metrics.window_width, y + metrics.window_height);
        self.layout = Some(metrics);
        self.snapshot = snapshot;
        self.visible = true;
        let _ = self.render_queue();
    }

    fn render_queue(&mut self) -> Result<(), String> {
        let rect = self.rect;
        let hwnd = ensure_layered_popup_window(
            &mut self.hwnd_raw,
            CLASS_PASTE_QUEUE_OVERLAY,
            "Tools3000 Paste Queue",
            Some(paste_queue_wnd_proc),
            IDC_HAND,
            rect,
            false,
            true,
            true,
            0,
        )?;
        let snap = OverlayThemeHub::global().snapshot();
        let bq = make_backdrop_query(rect, &snap);
        let header = format!(
            "Paste Queue ({}/{})",
            self.snapshot.current_index, self.snapshot.total_count
        );
        let preview = self.snapshot.next_preview_text.clone();
        present_layered_glass_d2d_window(
            "paste_queue_overlay",
            hwnd,
            rect,
            10,
            248,
            true,
            Some(&bq),
            |gfx, rt, palette, style, bg_ctx| {
                let w = rect.width().max(1) as f32;
                let h = rect.height().max(1) as f32;
                draw_themed_card_with_backdrop_d2d(rt, w, h, 10.0, palette, style, bg_ctx);
                draw_themed_text_d2d(
                    gfx,
                    rt,
                    &header,
                    RectF::new(12.0, 6.0, w - 12.0, 28.0),
                    palette.accent,
                    12.0,
                    TextWeight::SemiBold,
                    TextAlign::Leading,
                    TextParaAlign::Center,
                );
                draw_themed_text_d2d(
                    gfx,
                    rt,
                    &preview,
                    RectF::new(12.0, 30.0, w - 12.0, h - 8.0),
                    palette.primary_text,
                    12.0,
                    TextWeight::Medium,
                    TextAlign::Leading,
                    TextParaAlign::Near,
                );
            },
        )
    }

    pub fn hit_test(&self, x: f32, y: f32) -> PasteQueueButtonId {
        let Some(ref layout) = self.layout else {
            return PasteQueueButtonId::None;
        };
        PasteQueueOverlay::hit_test_button(layout, x, y, 4.0)
    }

    pub fn hide(&mut self) {
        if self.visible {
            self.visible = false;
            hide_native_window("paste_queue_overlay", self.hwnd_raw);
        }
    }
}

/// 3. 快捷键提示 HUD 胶囊窗 (`ShortcutHintOverlay`)。
#[derive(Debug, Clone, Default)]
pub struct ShortcutHintOverlay {
    pub visible: bool,
    pub combo_label: String,
    pub description: String,
    pub font_px: f32,
    pub rect: RectI,
    pub hwnd_raw: usize,
}

impl ShortcutHintOverlay {
    pub fn show(&mut self, combo: &str, description: &str, work_area: RectI) {
        let caps = OverlayThemeHub::global().capabilities();
        let scale = ShortcutHintMetrics::scale_for_dpi(96);
        let font_px =
            (ShortcutHintMetrics::BASE_LABEL_FONT * scale * caps.text_scale_factor).max(11.8);
        let w = (300.0 * scale).round() as i32;
        let h = ((ShortcutHintMetrics::BASE_KEY_HEIGHT + ShortcutHintMetrics::BASE_VERTICAL_PADDING)
            * scale)
            .round() as i32;
        let x = work_area.left + (work_area.width() - w) / 2;
        let y = work_area.bottom - h - 48;
        self.rect = RectI::new(x, y, x + w, y + h);
        self.combo_label = combo.to_string();
        self.description = description.to_string();
        self.font_px = font_px;
        self.visible = true;
        let _ = self.render_hint();
    }

    fn render_hint(&mut self) -> Result<(), String> {
        let rect = self.rect;
        let hwnd = ensure_layered_popup_window(
            &mut self.hwnd_raw,
            crate::capture::live_window::CLASS_SHORTCUT_HINT_OVERLAY,
            "Tools3000 Shortcut Hint",
            Some(passive_toast_wnd_proc),
            IDC_ARROW,
            rect,
            true,
            true,
            true,
            0,
        )?;
        let label = format!("{}  {}", self.combo_label, self.description);
        let fpx = self.font_px.max(11.8);
        present_layered_d2d_window(
            "shortcut_hint_overlay",
            hwnd,
            rect,
            10,
            242,
            true,
            None,
            |gfx, rt, palette, style| {
                let w = rect.width().max(1) as f32;
                let h = rect.height().max(1) as f32;
                draw_themed_card_d2d(rt, w, h, 10.0, palette, style);
                draw_themed_text_d2d(
                    gfx,
                    rt,
                    &label,
                    RectF::new(12.0, 2.0, w - 12.0, h - 2.0),
                    palette.primary_text,
                    fpx,
                    TextWeight::SemiBold,
                    TextAlign::Center,
                    TextParaAlign::Center,
                );
            },
        )
    }

    pub fn hide(&mut self) {
        if self.visible {
            self.visible = false;
            hide_native_window("shortcut_hint_overlay", self.hwnd_raw);
        }
    }
}

/// 4. 动作流右键/修饰拖框局部最小包围盒视觉框 (`Tools3000_QuickRegionMarqueeOverlay`)。
#[derive(Debug, Clone, Default)]
pub struct QuickRegionMarqueeHostOverlay {
    pub visible: bool,
    pub outer_bounds: RectI,
    pub marquee_rect: RectI,
    pub workflow_label: String,
    pub hwnd_raw: usize,
}

impl QuickRegionMarqueeHostOverlay {
    pub fn update_drag_box(&mut self, selection: RectI, workflow_label: &str) {
        let caps = OverlayThemeHub::global().capabilities();
        let work = RectI::new(0, 0, 1920, 1080);
        if let Some(geo) = QuickRegionMarqueeOverlay::compute_marquee_geometry(
            selection,
            work,
            work,
            (workflow_label.chars().count() as f32) * 14.0,
            1.0,
            caps.text_scale_factor,
        ) {
            self.outer_bounds = geo.window_screen_rect;
        } else {
            self.outer_bounds = selection;
        }
        self.marquee_rect = selection;
        self.workflow_label = workflow_label.to_string();
        self.visible = true;
        let _ = self.render_marquee();
    }

    fn render_marquee(&mut self) -> Result<(), String> {
        let rect = self.outer_bounds;
        let hwnd = ensure_layered_popup_window(
            &mut self.hwnd_raw,
            CLASS_MARQUEE_OVERLAY,
            "Tools3000 Quick Marquee",
            Some(passive_toast_wnd_proc),
            IDC_ARROW,
            rect,
            true,
            true,
            true,
            0,
        )?;
        let sel = self.marquee_rect;
        let lbl = self.workflow_label.clone();
        present_layered_d2d_window(
            "quick_region_marquee",
            hwnd,
            rect,
            6,
            245,
            true,
            None,
            |gfx, rt, palette, _| {
                let lx = (sel.left - rect.left) as f32;
                let ty = (sel.top - rect.top) as f32;
                let rx = (sel.right - rect.left) as f32;
                let by = (sel.bottom - rect.top) as f32;
                if let Ok(br) =
                    unsafe { rt.CreateSolidColorBrush(&color_to_d2d(palette.accent), None) }
                    && let Ok(fill) = unsafe {
                        rt.CreateSolidColorBrush(
                            &color_to_d2d(ColorF::rgba(
                                palette.accent.r,
                                palette.accent.g,
                                palette.accent.b,
                                0.14,
                            )),
                            None,
                        )
                    }
                {
                    let rr = rounded_rect(rect_f(lx + 1.0, ty + 1.0, rx - 1.0, by - 1.0), 6.0);
                    unsafe {
                        rt.FillRoundedRectangle(&rr, &fill);
                        rt.DrawRoundedRectangle(&rr, &br, 2.0, None);
                    }
                }
                if !lbl.is_empty() {
                    draw_themed_text_d2d(
                        gfx,
                        rt,
                        &lbl,
                        RectF::new(lx + 6.0, (by + 2.0).min(rect.height() as f32 - 22.0), rx, rect.height() as f32),
                        palette.primary_text,
                        12.0,
                        TextWeight::SemiBold,
                        TextAlign::Leading,
                        TextParaAlign::Near,
                    );
                }
            },
        )
    }

    pub fn hide(&mut self) {
        if self.visible {
            self.visible = false;
            hide_native_window("quick_region_marquee", self.hwnd_raw);
        }
    }
}

static TOAST_HOST: OnceLock<Mutex<ToastHostOverlay>> = OnceLock::new();
static PASTE_QUEUE_HOST: OnceLock<Mutex<PasteQueueHostOverlay>> = OnceLock::new();
static SHORTCUT_HINT_HOST: OnceLock<Mutex<ShortcutHintOverlay>> = OnceLock::new();
static MARQUEE_HOST: OnceLock<Mutex<QuickRegionMarqueeHostOverlay>> = OnceLock::new();

pub fn global_toast_overlay() -> &'static Mutex<ToastHostOverlay> {
    TOAST_HOST.get_or_init(|| Mutex::new(ToastHostOverlay::default()))
}

pub fn global_paste_queue_overlay() -> &'static Mutex<PasteQueueHostOverlay> {
    PASTE_QUEUE_HOST.get_or_init(|| Mutex::new(PasteQueueHostOverlay::default()))
}

pub fn global_shortcut_hint_overlay() -> &'static Mutex<ShortcutHintOverlay> {
    SHORTCUT_HINT_HOST.get_or_init(|| Mutex::new(ShortcutHintOverlay::default()))
}

pub fn global_quick_region_marquee() -> &'static Mutex<QuickRegionMarqueeHostOverlay> {
    MARQUEE_HOST.get_or_init(|| Mutex::new(QuickRegionMarqueeHostOverlay::default()))
}

unsafe extern "system" fn passive_toast_wnd_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    if msg == WM_CLOSE {
        unsafe {
            let _ = windows::Win32::UI::WindowsAndMessaging::ShowWindow(
                hwnd,
                windows::Win32::UI::WindowsAndMessaging::SW_HIDE,
            );
        }
        return LRESULT(0);
    }
    unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) }
}

unsafe extern "system" fn paste_queue_wnd_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    match msg {
        WM_LBUTTONUP => {
            let x = (lparam.0 & 0xFFFF) as i16 as f32;
            let y = ((lparam.0 >> 16) & 0xFFFF) as i16 as f32;
            let btn = global_paste_queue_overlay()
                .lock()
                .map(|g| g.hit_test(x, y))
                .unwrap_or(PasteQueueButtonId::None);
            if btn != PasteQueueButtonId::None && OverlayIpcClient::global().has_pipe_session() {
                let _ = OverlayIpcClient::global().notify_host(
                    "pasteQueue.buttonClick",
                    serde_json::json!({ "button": format!("{btn:?}") }),
                );
            }
            LRESULT(0)
        }
        WM_KEYDOWN if wparam.0 as u16 == VK_ESCAPE.0 => {
            if let Ok(mut g) = global_paste_queue_overlay().lock() {
                g.hide();
            }
            LRESULT(0)
        }
        WM_CLOSE => {
            if let Ok(mut g) = global_paste_queue_overlay().lock() {
                g.hide();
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
    fn toast_and_marquee_minimal_bounds_work() {
        let _ui_guard = crate::native_win::lock_test_ui();
        let mut toast = ToastHostOverlay::default();
        assert!(toast.show("[OK] 已复制", RectI::new(0, 0, 1920, 1040)));
        assert_eq!(toast.text(), "已复制");

        let mut marquee = QuickRegionMarqueeHostOverlay::default();
        marquee.update_drag_box(RectI::new(100, 100, 340, 260), "OCR");
        assert!(marquee.visible);
        assert!(marquee.outer_bounds.width() >= 240);
        marquee.hide();
        assert!(!marquee.visible);
        crate::native_win::destroy_native_window("toast_overlay", &mut toast.hwnd_raw);
        crate::native_win::destroy_native_window("quick_region_marquee", &mut marquee.hwnd_raw);
    }
}

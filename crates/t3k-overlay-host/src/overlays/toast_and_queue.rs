#![allow(dead_code)]
//! Toast、粘贴队列浮窗、剪贴板悬停富媒体预览、快捷键 HUD 提示条与动作流框
//! (`overlays/toast_and_queue.rs`)。
//!
//! 全部创建真实 Win32 HWND 并以 D2D/Layered + 五档材质 + `OverlayThemeHub` + 通用圆角呈现。

use std::ffi::c_void;
use std::sync::{Mutex, OnceLock};

use t3k_graphics::{
    ColorF, FloatingOverlayStyle, GlassBackdropContext, PointF, RectF, RectI,
    ShortcutHintMetrics, ThemePalette, VectorIconId,
};
use t3k_overlays::{
    PasteQueueButtonId, PasteQueueLayoutMetrics, PasteQueueOverlay, PasteQueueSnapshot,
    QuickRegionMarqueeOverlay, ToastGlassPalette, ToastOverlay, ToastStyle,
};
use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, POINT, WPARAM};
use windows::Win32::Graphics::Direct2D::ID2D1RenderTarget;
use windows::Win32::UI::Input::KeyboardAndMouse::{ReleaseCapture, SetCapture, VK_ESCAPE};
use windows::Win32::UI::WindowsAndMessaging::{
    DefWindowProcW, GetCursorPos, IDC_ARROW, IDC_HAND, SWP_NOACTIVATE, SWP_NOSIZE,
    SWP_NOZORDER, SetWindowPos, WM_CLOSE, WM_KEYDOWN, WM_LBUTTONDOWN, WM_LBUTTONUP,
    WM_MOUSEMOVE,
};

use crate::ipc_client::OverlayIpcClient;
use crate::native_win::{
    color_to_d2d, draw_themed_text_d2d, ensure_layered_popup_window,
    hide_native_window, make_backdrop_query, now_epoch_ms, present_layered_d2d_window,
    present_layered_glass_d2d_window, render_vector_icon_d2d,
};
use crate::overlay_i18n::OverlayI18n;
use crate::overlays::shared_ui::{
    IconPillButtonParams, clamp_popup_rect_to_work_area, draw_dwrite_text,
    draw_glass_capsule_d2d, draw_icon_pill_button_d2d, draw_rounded_rect,
    fill_ellipse, fill_rounded_rect,
    overlay_effective_scale, overlay_effective_scale_for_point, overlay_scaled_font_px,
    overlay_text_format, query_monitor_work_area_at_point, resolve_wcag_accessible_fg, rtl_rect,
};
use crate::render::d2d::{SharedGraphics, TextAlign, TextParaAlign, TextWeight, rect_f, rounded_rect};
use crate::theme_sync::OverlayThemeHub;

#[allow(unused_imports)]
pub use super::clipboard_hover_preview::{
    CLASS_CLIPBOARD_HOVER_PREVIEW, ClipboardHoverPreviewItem, ClipboardHoverPreviewPolicy,
    ClipboardHoverPreviewSceneModel, ClipboardHoverPreviewWindow, DynamicImageBoxBounds,
    HoverImageLayout, HoverImageLayoutKind, HoverPreviewKind, global_clipboard_hover_preview,
    render_clipboard_hover_preview_scene_d2d,
};

pub const CLASS_TOAST_OVERLAY: &str = "Tools3000_ToastOverlay";
pub const CLASS_PASTE_QUEUE_OVERLAY: &str = "Tools3000_PasteQueueOverlay";
pub const CLASS_MARQUEE_OVERLAY: &str = "Tools3000_QuickRegionMarqueeOverlay";

/// Toast 语义级别（在剥离 `[OK]`/`[WARN]`/`[ERROR]` 前缀前识别）。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum ToastTone {
    #[default]
    Info,
    Success,
    Warning,
    Error,
}

impl ToastTone {
    pub fn detect(raw_text: &str) -> Self {
        let upper = raw_text.trim_start().to_ascii_uppercase();
        if upper.starts_with("[OK]")
            || upper.starts_with("[SUCCESS]")
            || upper.starts_with("[DONE]")
        {
            Self::Success
        } else if upper.starts_with("[WARN]") || upper.starts_with("[WARNING]") {
            Self::Warning
        } else if upper.starts_with("[ERR]")
            || upper.starts_with("[ERROR]")
            || upper.starts_with("[FAIL]")
        {
            Self::Error
        } else {
            Self::Info
        }
    }

    pub const fn icon(self) -> VectorIconId {
        match self {
            Self::Success => VectorIconId::ActionCheck,
            Self::Warning | Self::Error => VectorIconId::ActionAlertTriangle,
            Self::Info => VectorIconId::ActionNote,
        }
    }
}

/// 纯渲染场景模型：Toast 轻提示胶囊。
#[derive(Debug, Clone)]
pub struct ToastSceneModel {
    pub message: String,
    pub tone: ToastTone,
    pub opacity: f32,
    pub scale: f32,
}

impl Default for ToastSceneModel {
    fn default() -> Self {
        Self {
            message: String::new(),
            tone: ToastTone::Info,
            opacity: 1.0,
            scale: 1.0,
        }
    }
}

/// 1. 全局清透冰晶毛玻璃轻提示宿主 (`Tools3000_ToastOverlay`)。
pub struct ToastHostOverlay {
    inner: ToastOverlay,
    rect: RectI,
    dpi_scale: f32,
    tone: ToastTone,
    pub hwnd_raw: usize,
}

impl Default for ToastHostOverlay {
    fn default() -> Self {
        Self {
            inner: ToastOverlay::new(),
            rect: RectI::new(760, 80, 1160, 128),
            dpi_scale: 1.0,
            tone: ToastTone::Info,
            hwnd_raw: 0,
        }
    }
}

impl ToastHostOverlay {
    pub fn show(&mut self, text: &str, work_area: RectI) -> bool {
        let hub = OverlayThemeHub::global();
        let snap = hub.snapshot();
        let caps = &snap.capabilities;
        let tone = ToastTone::detect(text);
        let ok = self.inner.show_toast(text, now_epoch_ms(), caps);
        if ok {
            self.tone = tone;
            let _palette = ToastGlassPalette::resolve_with_capabilities(snap.effective_dark, caps);
            let s = if self.hwnd_raw != 0 {
                overlay_effective_scale(Some(HWND(self.hwnd_raw as *mut c_void)))
            } else {
                overlay_effective_scale_for_point((
                    work_area.left + work_area.width() / 2,
                    work_area.bottom - 60,
                ))
            };
            self.dpi_scale = s;
            let font_px = ToastStyle::resolve_font_size(s, caps.text_scale_factor)
                .max(overlay_scaled_font_px(12.5));
            let msg = self.inner.display_text();
            let char_w = msg
                .chars()
                .map(|c| if c.is_ascii() { 0.56 } else { 1.0 })
                .sum::<f32>()
                * font_px;
            let icon_pad = 36.0 * s;
            let est_w = (char_w + icon_pad + 36.0 * s).clamp(180.0 * s, 580.0 * s);
            let est_h = (font_px * 1.45 + 16.0 * s).max(40.0 * s);
            self.rect = ToastOverlay::compute_placement(
                work_area,
                est_w,
                est_h - 16.0 * s,
                s,
                caps,
            );
            let _ = self.render_toast();
        }
        ok
    }

    pub fn rect(&self) -> RectI {
        self.rect
    }

    pub fn tone(&self) -> ToastTone {
        self.tone
    }

    pub fn opacity(&self) -> f32 {
        self.inner.opacity()
    }

    pub fn to_scene_model(&self, scale: f32) -> ToastSceneModel {
        ToastSceneModel {
            message: self.text().to_string(),
            tone: self.tone,
            opacity: self.inner.opacity().max(0.05),
            scale: scale.max(0.75),
        }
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
            false,
            0,
        )?;
        let snap = OverlayThemeHub::global().snapshot();
        let bq = make_backdrop_query(rect, &snap);
        let scale = overlay_effective_scale(Some(hwnd));
        let model = self.to_scene_model(scale);
        let alpha_byte = (model.opacity.clamp(0.05, 1.0) * 245.0).round() as u8;
        let corner = (12.0 * scale).round() as i32;
        present_layered_glass_d2d_window(
            "toast_overlay",
            hwnd,
            rect,
            corner.max(10),
            alpha_byte,
            true,
            Some(&bq),
            |gfx, rt, palette, style, bg_ctx| {
                let w = rect.width().max(1) as f32;
                let h = rect.height().max(1) as f32;
                render_toast_scene_d2d(gfx, rt, w, h, &model, palette, style, bg_ctx);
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

/// 纯 D2D 渲染 Toast 微晶玻璃轻提示场景（供运行时与 M4 `--snapshot-phase4` 离线快拍共用）。
#[allow(clippy::too_many_arguments)]
pub fn render_toast_scene_d2d(
    gfx: &SharedGraphics,
    rt: &ID2D1RenderTarget,
    rect_w: f32,
    rect_h: f32,
    model: &ToastSceneModel,
    palette: &ThemePalette,
    style: FloatingOverlayStyle,
    bg_ctx: Option<&GlassBackdropContext>,
) {
    let s = model.scale.max(0.75);
    let container = RectF::new(0.0, 0.0, rect_w, rect_h);
    let margin = (ToastStyle::OUTER_MARGIN * s).min(rect_w * 0.12).min(rect_h * 0.16);
    let cap = RectF::new(
        margin,
        margin,
        (rect_w - margin).max(margin + 40.0),
        (rect_h - margin).max(margin + 24.0),
    );
    let radius = (cap.height() * 0.5).min(12.0 * s);

    draw_glass_capsule_d2d(rt, cap, radius, palette, style, bg_ctx, true);

    let i18n = OverlayI18n::global();
    let rtl = i18n.is_rtl();

    let tone_color = match model.tone {
        ToastTone::Success => ColorF::rgb_u8(22, 163, 74, 1.0),
        ToastTone::Warning => ColorF::rgb_u8(217, 119, 6, 1.0),
        ToastTone::Error => palette.danger_text,
        ToastTone::Info => palette.accent,
    };
    let badge_sz = (22.0 * s).min(cap.height() - 8.0 * s).max(16.0);
    let pad_x = 12.0 * s;
    let badge_raw = RectF::new(
        cap.left + pad_x,
        cap.top + (cap.height() - badge_sz) * 0.5,
        cap.left + pad_x + badge_sz,
        cap.top + (cap.height() + badge_sz) * 0.5,
    );
    let badge_rect = rtl_rect(container, badge_raw, rtl);
    let badge_bg = tone_color.with_alpha(0.20);
    fill_rounded_rect(rt, badge_rect, badge_sz * 0.5, badge_bg);
    draw_rounded_rect(
        rt,
        badge_rect,
        badge_sz * 0.5,
        1.0,
        tone_color.with_alpha(0.62),
    );
    let icon_pad = 4.0 * s;
    let icon_rect = RectF::new(
        badge_rect.left + icon_pad,
        badge_rect.top + icon_pad,
        badge_rect.right - icon_pad,
        badge_rect.bottom - icon_pad,
    );
    let icon_fg = resolve_wcag_accessible_fg(tone_color, palette.panel_bg, palette);
    render_vector_icon_d2d(gfx, rt, model.tone.icon(), icon_rect, icon_fg, None);

    let text_raw = RectF::new(
        badge_raw.right + 8.0 * s,
        cap.top + 3.0 * s,
        cap.right - pad_x,
        cap.bottom - 3.0 * s,
    );
    let text_rect = rtl_rect(container, text_raw, rtl);
    let font_px = overlay_scaled_font_px(12.5);
    let text_fg = resolve_wcag_accessible_fg(palette.primary_text, palette.panel_bg, palette);
    if let Ok(fmt) = overlay_text_format(
        &gfx.dwrite_factory,
        None,
        font_px,
        TextWeight::SemiBold,
        if rtl { TextAlign::Trailing } else { TextAlign::Leading },
        TextParaAlign::Center,
        false,
        i18n,
    ) {
        draw_dwrite_text(rt, &model.message, &fmt, text_rect, text_fg);
    }
}

/// 纯渲染场景模型：PasteQueue 粘贴队列悬浮胶囊。
#[derive(Debug, Clone)]
pub struct PasteQueueSceneModel {
    pub snapshot: PasteQueueSnapshot,
    pub layout: PasteQueueLayoutMetrics,
    pub hovered_button: PasteQueueButtonId,
    pub pulse_phase: f32,
    pub scale: f32,
}

/// 2. 粘贴队列交互式浮层 (`Tools3000_PasteQueueOverlay`)。
#[derive(Debug, Clone)]
pub struct PasteQueueHostOverlay {
    pub visible: bool,
    pub snapshot: PasteQueueSnapshot,
    pub layout: Option<PasteQueueLayoutMetrics>,
    pub rect: RectI,
    pub dpi_scale: f32,
    pub hwnd_raw: usize,
    pub hovered_button: PasteQueueButtonId,
    pub dragging: bool,
    pub drag_start_cursor: (i32, i32),
    pub drag_start_rect: RectI,
    pub user_positioned: bool,
    pub pulse_phase: f32,
}

impl Default for PasteQueueHostOverlay {
    fn default() -> Self {
        Self {
            visible: false,
            snapshot: PasteQueueSnapshot::default(),
            layout: None,
            rect: RectI::default(),
            dpi_scale: 0.0,
            hwnd_raw: 0,
            hovered_button: PasteQueueButtonId::None,
            dragging: false,
            drag_start_cursor: (0, 0),
            drag_start_rect: RectI::default(),
            user_positioned: false,
            pulse_phase: 0.0,
        }
    }
}

impl PasteQueueHostOverlay {
    pub const fn button_action_name(btn: PasteQueueButtonId) -> &'static str {
        match btn {
            PasteQueueButtonId::PasteNext => "next",
            PasteQueueButtonId::Badge => "toggle",
            PasteQueueButtonId::AutoFillTab => "auto_fill",
            PasteQueueButtonId::Skip => "skip",
            PasteQueueButtonId::Close => "close",
            PasteQueueButtonId::None => "",
        }
    }

    pub fn build_button_click_payload(btn: PasteQueueButtonId) -> serde_json::Value {
        serde_json::json!({
            "action": Self::button_action_name(btn),
            "button": format!("{btn:?}"),
        })
    }

    pub fn update_and_show(&mut self, snapshot: PasteQueueSnapshot, work_area: RectI) {
        let caps = OverlayThemeHub::global().capabilities();
        let dpi = if self.dpi_scale > 0.5 {
            self.dpi_scale
        } else {
            overlay_effective_scale_for_point((
                work_area.left + work_area.width() / 2,
                work_area.bottom - 80,
            ))
        };
        let text_scale = caps.text_scale_factor.max(1.0);
        let metrics =
            PasteQueueOverlay::compute_layout_metrics(dpi, text_scale, work_area.width());
        let (x, y) = if self.user_positioned && self.rect.width() > 0 {
            let clamped = clamp_popup_rect_to_work_area(
                RectI::from_xywh(
                    self.rect.left,
                    self.rect.top,
                    metrics.window_width,
                    metrics.window_height,
                ),
                None,
                work_area,
                8,
            );
            (clamped.left, clamped.top)
        } else {
            PasteQueueOverlay::compute_default_position(
                work_area,
                metrics.window_width,
                metrics.window_height,
                dpi,
            )
        };
        self.rect = RectI::new(x, y, x + metrics.window_width, y + metrics.window_height);
        self.layout = Some(metrics);
        self.snapshot = snapshot;
        self.visible = true;
        self.pulse_phase = (self.pulse_phase + 0.35) % std::f32::consts::TAU;
        let _ = self.render_queue();
    }

    pub fn to_scene_model(&self, scale: f32) -> PasteQueueSceneModel {
        let layout = self
            .layout
            .unwrap_or_else(|| PasteQueueOverlay::compute_layout_metrics(scale, 1.0, 1920));
        PasteQueueSceneModel {
            snapshot: self.snapshot.clone(),
            layout,
            hovered_button: self.hovered_button,
            pulse_phase: self.pulse_phase,
            scale: scale.max(0.75),
        }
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
            false,
            0,
        )?;
        let snap = OverlayThemeHub::global().snapshot();
        let bq = make_backdrop_query(rect, &snap);
        let scale = overlay_effective_scale(Some(hwnd));
        let model = self.to_scene_model(scale);
        let corner = model.layout.corner_radius.round() as i32;
        present_layered_glass_d2d_window(
            "paste_queue_overlay",
            hwnd,
            rect,
            corner.max(10),
            248,
            true,
            Some(&bq),
            |gfx, rt, palette, style, bg_ctx| {
                let w = rect.width().max(1) as f32;
                let h = rect.height().max(1) as f32;
                render_paste_queue_scene_d2d(gfx, rt, w, h, &model, palette, style, bg_ctx);
            },
        )
    }

    pub fn hit_test(&self, x: f32, y: f32) -> PasteQueueButtonId {
        let Some(ref layout) = self.layout else {
            return PasteQueueButtonId::None;
        };
        let i18n = OverlayI18n::global();
        let hx = if i18n.is_rtl() {
            (self.rect.width().max(1) as f32) - x
        } else {
            x
        };
        PasteQueueOverlay::hit_test_button(layout, hx, y, 4.0)
    }

    pub fn hide(&mut self) {
        self.dragging = false;
        self.hovered_button = PasteQueueButtonId::None;
        if self.visible {
            self.visible = false;
            hide_native_window("paste_queue_overlay", self.hwnd_raw);
        }
    }
}

/// 纯 D2D 渲染 PasteQueue 粘贴队列胶囊场景（供运行时与 M4 `--snapshot-phase4` 离线快拍共用）。
#[allow(clippy::too_many_arguments)]
pub fn render_paste_queue_scene_d2d(
    gfx: &SharedGraphics,
    rt: &ID2D1RenderTarget,
    rect_w: f32,
    rect_h: f32,
    model: &PasteQueueSceneModel,
    palette: &ThemePalette,
    style: FloatingOverlayStyle,
    bg_ctx: Option<&GlassBackdropContext>,
) {
    let s = model.scale.max(0.75);
    let container = RectF::new(0.0, 0.0, rect_w, rect_h);
    let i18n = OverlayI18n::global();
    let rtl = i18n.is_rtl();
    let layout = &model.layout;
    let snap = &model.snapshot;

    let cap = rtl_rect(container, layout.capsule_rect, rtl);
    draw_glass_capsule_d2d(rt, cap, layout.corner_radius, palette, style, bg_ctx, true);

    // 1. 左侧/RTL右侧 计数或录制脉冲徽章
    let badge_rect = rtl_rect(container, layout.badge_rect, rtl);
    let rec_col = ColorF::rgb_u8(220, 38, 38, 1.0);
    let badge_bg = if snap.recording {
        rec_col.with_alpha(0.20)
    } else if snap.has_pending() {
        palette.accent_soft_bg
    } else {
        palette.chip_bg
    };
    let badge_border = if snap.recording {
        rec_col.with_alpha(0.72)
    } else if snap.has_pending() {
        palette.accent_border
    } else {
        palette.chip_border
    };
    let badge_hovered = model.hovered_button == PasteQueueButtonId::Badge;
    let badge_fill = if badge_hovered {
        palette.hover_bg
    } else {
        badge_bg
    };
    fill_rounded_rect(rt, badge_rect, badge_rect.height() * 0.5, badge_fill);
    draw_rounded_rect(rt, badge_rect, badge_rect.height() * 0.5, 1.0, badge_border);

    let count_text = if snap.recording {
        format!("REC {}", snap.total_count)
    } else if snap.total_count > 0 {
        format!(
            "{}/{}",
            (snap.current_index + 1).min(snap.total_count),
            snap.total_count
        )
    } else {
        "0/0".to_string()
    };

    if snap.recording {
        let dot_r = 3.8 * s;
        let pulse = 0.55 + 0.45 * model.pulse_phase.sin().abs();
        let dot_x = if rtl {
            badge_rect.right - 10.0 * s
        } else {
            badge_rect.left + 10.0 * s
        };
        let dot_y = badge_rect.top + badge_rect.height() * 0.5;
        fill_ellipse(
            rt,
            PointF::new(dot_x, dot_y),
            dot_r + 2.0 * s * pulse,
            dot_r + 2.0 * s * pulse,
            rec_col.with_alpha(0.25 * pulse),
        );
        fill_ellipse(rt, PointF::new(dot_x, dot_y), dot_r, dot_r, rec_col);
    }

    let badge_fg = resolve_wcag_accessible_fg(
        if snap.recording {
            palette.danger_text
        } else {
            palette.primary_text
        },
        palette.panel_bg,
        palette,
    );
    let badge_text_rect = if snap.recording {
        if rtl {
            RectF::new(
                badge_rect.left + 4.0 * s,
                badge_rect.top,
                badge_rect.right - 16.0 * s,
                badge_rect.bottom,
            )
        } else {
            RectF::new(
                badge_rect.left + 16.0 * s,
                badge_rect.top,
                badge_rect.right - 4.0 * s,
                badge_rect.bottom,
            )
        }
    } else {
        badge_rect
    };
    if let Ok(fmt) = overlay_text_format(
        &gfx.dwrite_factory,
        None,
        overlay_scaled_font_px(11.8),
        TextWeight::SemiBold,
        TextAlign::Center,
        TextParaAlign::Center,
        false,
        i18n,
    ) {
        draw_dwrite_text(rt, &count_text, &fmt, badge_text_rect, badge_fg);
    }

    // 2. 中部状态与下一条预览文案
    let text_rect = rtl_rect(container, layout.text_area_rect, rtl);
    let mid_y = text_rect.top + text_rect.height() * 0.46;
    let status_line = if snap.recording {
        i18n.tr("录制队列中", "Queue Recording")
    } else if snap.auto_filling {
        i18n.tr("自动填充 Tab", "Auto-Fill Tab")
    } else {
        i18n.tr("粘贴队列", "Paste Queue")
    };
    let title_fg = resolve_wcag_accessible_fg(palette.accent_text, palette.panel_bg, palette);
    if let Ok(fmt_title) = overlay_text_format(
        &gfx.dwrite_factory,
        None,
        overlay_scaled_font_px(11.8),
        TextWeight::SemiBold,
        if rtl { TextAlign::Trailing } else { TextAlign::Leading },
        TextParaAlign::Center,
        false,
        i18n,
    ) {
        draw_dwrite_text(
            rt,
            &status_line,
            &fmt_title,
            RectF::new(text_rect.left, text_rect.top, text_rect.right, mid_y + 1.0),
            title_fg,
        );
    }

    let trimmed_preview = snap.next_preview_text.trim().replace(['\r', '\n'], " ");
    let preview_line = if trimmed_preview.is_empty() {
        if snap.has_pending() {
            i18n.tr("就绪", "Ready")
        } else {
            i18n.tr("队列为空", "Queue Empty")
        }
    } else {
        format!("{} {}", i18n.tr("下一条:", "Next:"), trimmed_preview)
    };
    let body_fg = resolve_wcag_accessible_fg(palette.primary_text, palette.panel_bg, palette);
    if let Ok(fmt_body) = overlay_text_format(
        &gfx.dwrite_factory,
        None,
        overlay_scaled_font_px(12.0),
        TextWeight::Medium,
        if rtl { TextAlign::Trailing } else { TextAlign::Leading },
        TextParaAlign::Center,
        false,
        i18n,
    ) {
        draw_dwrite_text(
            rt,
            &preview_line,
            &fmt_body,
            RectF::new(text_rect.left, mid_y, text_rect.right, text_rect.bottom),
            body_fg,
        );
    }

    // 3. 右侧 4 个矢量交互按钮 (PasteNext / AutoFillTab / Skip / Close)
    let btn_specs = [
        (
            PasteQueueButtonId::PasteNext,
            VectorIconId::ActionCopy,
            snap.has_pending(),
            false,
            false,
        ),
        (
            PasteQueueButtonId::AutoFillTab,
            VectorIconId::ActionArrowRight,
            snap.auto_filling,
            snap.auto_filling,
            false,
        ),
        (
            PasteQueueButtonId::Skip,
            VectorIconId::ActionSkip,
            false,
            false,
            false,
        ),
        (
            PasteQueueButtonId::Close,
            VectorIconId::ActionClose,
            false,
            false,
            true,
        ),
    ];

    for (idx, (btn_id, icon_id, accent_primary, active, is_close)) in
        btn_specs.iter().enumerate()
    {
        let r = rtl_rect(container, layout.button_rects[idx], rtl);
        let enabled = PasteQueueOverlay::is_button_interactive(snap, *btn_id);
        let hovered = enabled && model.hovered_button == *btn_id;
        draw_icon_pill_button_d2d(
            gfx,
            rt,
            &IconPillButtonParams {
                rect: r,
                radius: (8.0 * s).min(r.height() * 0.5),
                icon: Some(*icon_id),
                label: None,
                hovered,
                active: *active || *accent_primary,
                disabled: !enabled,
                danger: *is_close && hovered,
                accent_override: if *accent_primary {
                    Some(palette.accent)
                } else {
                    None
                },
                font_size_dip: overlay_scaled_font_px(11.8),
                icon_size_dip: 14.5 * s,
                stroke_override: None,
            },
            palette,
            i18n,
        );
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
        let (rect, hwnd_raw) = crate::capture::live_window::shortcut_hint::show_custom_shortcut_hint(
            combo,
            description,
            work_area,
        );
        self.rect = rect;
        self.hwnd_raw = hwnd_raw;
        self.combo_label = combo.to_string();
        self.description = description.to_string();
        self.font_px = font_px;
        self.visible = true;
    }

    pub fn hide(&mut self) {
        if self.visible {
            self.visible = false;
            crate::capture::live_window::shortcut_hint::hide_shortcut_hint_window();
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
        let work = query_monitor_work_area_at_point((
            selection.left + selection.width() / 2,
            selection.top + selection.height() / 2,
        ));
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
                        RectF::new(
                            lx + 6.0,
                            (by + 2.0).min(rect.height() as f32 - 22.0),
                            rx,
                            rect.height() as f32,
                        ),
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
        WM_MOUSEMOVE => {
            let x = (lparam.0 & 0xFFFF) as i16 as f32;
            let y = ((lparam.0 >> 16) & 0xFFFF) as i16 as f32;
            let mut cursor = POINT::default();
            let _ = unsafe { GetCursorPos(&mut cursor) };
            let mut moved_rect: Option<RectI> = None;
            let mut need_rerender = false;
            if let Ok(mut g) = global_paste_queue_overlay().lock() {
                if g.dragging {
                    let dx = cursor.x - g.drag_start_cursor.0;
                    let dy = cursor.y - g.drag_start_cursor.1;
                    let work = query_monitor_work_area_at_point((cursor.x, cursor.y));
                    let raw = RectI::from_xywh(
                        g.drag_start_rect.left + dx,
                        g.drag_start_rect.top + dy,
                        g.drag_start_rect.width(),
                        g.drag_start_rect.height(),
                    );
                    let clamped = clamp_popup_rect_to_work_area(raw, None, work, 6);
                    g.rect = clamped;
                    g.user_positioned = true;
                    moved_rect = Some(clamped);
                } else {
                    let hit = g.hit_test(x, y);
                    if hit != g.hovered_button {
                        g.hovered_button = hit;
                        need_rerender = true;
                    }
                }
                if need_rerender {
                    let _ = g.render_queue();
                }
            }
            if let Some(r) = moved_rect {
                unsafe {
                    let _ = SetWindowPos(
                        hwnd,
                        None,
                        r.left,
                        r.top,
                        0,
                        0,
                        SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE,
                    );
                }
            }
            LRESULT(0)
        }
        WM_LBUTTONDOWN => {
            let x = (lparam.0 & 0xFFFF) as i16 as f32;
            let y = ((lparam.0 >> 16) & 0xFFFF) as i16 as f32;
            let mut cursor = POINT::default();
            let _ = unsafe { GetCursorPos(&mut cursor) };
            if let Ok(mut g) = global_paste_queue_overlay().lock() {
                let hit = g.hit_test(x, y);
                if hit == PasteQueueButtonId::None {
                    g.dragging = true;
                    g.drag_start_cursor = (cursor.x, cursor.y);
                    g.drag_start_rect = g.rect;
                    unsafe {
                        SetCapture(hwnd);
                    }
                }
            }
            LRESULT(0)
        }
        WM_LBUTTONUP => {
            let x = (lparam.0 & 0xFFFF) as i16 as f32;
            let y = ((lparam.0 >> 16) & 0xFFFF) as i16 as f32;
            let mut was_dragging = false;
            let mut clicked = PasteQueueButtonId::None;
            if let Ok(mut g) = global_paste_queue_overlay().lock() {
                if g.dragging {
                    g.dragging = false;
                    was_dragging = true;
                } else {
                    let btn = g.hit_test(x, y);
                    if btn != PasteQueueButtonId::None
                        && PasteQueueOverlay::is_button_interactive(&g.snapshot, btn)
                    {
                        clicked = btn;
                    }
                    if btn == PasteQueueButtonId::Close && !OverlayIpcClient::global().has_pipe_session()
                    {
                        g.hide();
                    }
                }
            }
            if was_dragging {
                let _ = unsafe { ReleaseCapture() };
            }
            if clicked != PasteQueueButtonId::None && OverlayIpcClient::global().has_pipe_session() {
                let payload = PasteQueueHostOverlay::build_button_click_payload(clicked);
                let _ = OverlayIpcClient::global().notify_host("pasteQueue.buttonClick", payload);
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
    use crate::native_win::{destroy_native_window, lock_test_ui};
    use crate::overlays::shared_ui::overlay_theme_parts;
    use crate::visual_snapshot::render_d2d_offscreen_premul;

    #[test]
    fn toast_and_marquee_minimal_bounds_work() {
        let _ui_guard = lock_test_ui();
        let mut toast = ToastHostOverlay::default();
        assert!(toast.show("[OK] 已复制", RectI::new(0, 0, 1920, 1040)));
        assert_eq!(toast.text(), "已复制");
        assert_eq!(toast.tone(), ToastTone::Success);

        let mut marquee = QuickRegionMarqueeHostOverlay::default();
        marquee.update_drag_box(RectI::new(100, 100, 340, 260), "OCR");
        assert!(marquee.visible);
        assert!(marquee.outer_bounds.width() >= 240);
        marquee.hide();
        assert!(!marquee.visible);
        destroy_native_window("toast_overlay", &mut toast.hwnd_raw);
        destroy_native_window("quick_region_marquee", &mut marquee.hwnd_raw);
    }

    #[test]
    fn paste_queue_button_payload_includes_action_and_button() {
        let next = PasteQueueHostOverlay::build_button_click_payload(PasteQueueButtonId::PasteNext);
        assert_eq!(next["action"], "next");
        assert_eq!(next["button"], "PasteNext");

        let toggle = PasteQueueHostOverlay::build_button_click_payload(PasteQueueButtonId::Badge);
        assert_eq!(toggle["action"], "toggle");
        assert_eq!(toggle["button"], "Badge");

        let autofill =
            PasteQueueHostOverlay::build_button_click_payload(PasteQueueButtonId::AutoFillTab);
        assert_eq!(autofill["action"], "auto_fill");
        assert_eq!(autofill["button"], "AutoFillTab");

        let skip = PasteQueueHostOverlay::build_button_click_payload(PasteQueueButtonId::Skip);
        assert_eq!(skip["action"], "skip");
        assert_eq!(skip["button"], "Skip");

        let close = PasteQueueHostOverlay::build_button_click_payload(PasteQueueButtonId::Close);
        assert_eq!(close["action"], "close");
        assert_eq!(close["button"], "Close");
    }

    #[test]
    fn hover_preview_docks_safely_on_negative_multimonitor() {
        let item = ClipboardHoverPreviewItem {
            id: 7,
            kind: HoverPreviewKind::Text,
            content: "Hello\nWorld\nTools3000".to_string(),
            char_count: 21,
            line_count: 3,
            ..Default::default()
        };
        let work_left = RectI::new(-1920, 0, 0, 1040);
        let popup = RectI::new(-1890, 200, -1450, 760);
        let docked =
            ClipboardHoverPreviewWindow::compute_dock_rect(&item, popup, 260, work_left, 1.0);
        assert!(docked.left >= work_left.left + 8);
        assert!(docked.right <= work_left.right - 8);
        assert!(docked.top >= work_left.top + 8);
        assert!(docked.bottom <= work_left.bottom - 8);
        // 左侧不足时翻转到右侧
        assert!(docked.left >= popup.right);
    }

    #[test]
    fn toast_queue_and_hover_preview_d2d_offscreen_smoke() {
        let gfx = SharedGraphics::new().expect("SharedGraphics::new");
        let (_, palette, style) = overlay_theme_parts();

        let toast_model = ToastSceneModel {
            message: "已保存至剪贴板".to_string(),
            tone: ToastTone::Success,
            opacity: 1.0,
            scale: 1.0,
        };
        let img1 = render_d2d_offscreen_premul(&gfx, 300, 64, |rt| {
            render_toast_scene_d2d(&gfx, rt, 300.0, 64.0, &toast_model, &palette, style, None);
        })
        .expect("toast offscreen");
        assert!(img1.as_bytes().iter().any(|&b| b != 0));

        let pq_model = PasteQueueSceneModel {
            snapshot: PasteQueueSnapshot {
                active: true,
                recording: false,
                auto_filling: false,
                current_index: 1,
                total_count: 5,
                next_preview_text: "SELECT * FROM items".to_string(),
            },
            layout: PasteQueueOverlay::compute_layout_metrics(1.0, 1.0, 1920),
            hovered_button: PasteQueueButtonId::PasteNext,
            pulse_phase: 0.5,
            scale: 1.0,
        };
        let img2 = render_d2d_offscreen_premul(
            &gfx,
            pq_model.layout.window_width as u32,
            pq_model.layout.window_height as u32,
            |rt| {
                render_paste_queue_scene_d2d(
                    &gfx,
                    rt,
                    pq_model.layout.window_width as f32,
                    pq_model.layout.window_height as f32,
                    &pq_model,
                    &palette,
                    style,
                    None,
                );
            },
        )
        .expect("paste queue offscreen");
        assert!(img2.as_bytes().iter().any(|&b| b != 0));

        let hp_model = ClipboardHoverPreviewSceneModel {
            item: ClipboardHoverPreviewItem {
                id: 99,
                kind: HoverPreviewKind::FileList,
                source_app: "Explorer.exe".to_string(),
                timestamp_label: "12:00".to_string(),
                file_paths: vec![
                    r"C:\Tools3000\readme.md".to_string(),
                    r"C:\Tools3000\logo.png".to_string(),
                ],
                ..Default::default()
            },
            scale: 1.0,
        };
        let img3 = render_d2d_offscreen_premul(&gfx, 368, 200, |rt| {
            render_clipboard_hover_preview_scene_d2d(
                &gfx, rt, 368.0, 200.0, &hp_model, &palette, style, None,
            );
        })
        .expect("hover preview offscreen");
        assert!(img3.as_bytes().iter().any(|&b| b != 0));
    }

    #[test]
    fn hover_preview_from_json_parses_image_file_and_newline_file_list() {
        let img_json = serde_json::json!({
            "id": 11,
            "kind": "image",
            "imageFile": "shot_v3.png",
            "imageWidth": 1280,
            "imageHeight": 720,
            "sourceApp": "SnippingTool.exe"
        });
        let img_item = ClipboardHoverPreviewItem::from_json(&img_json);
        assert_eq!(img_item.kind, HoverPreviewKind::Image);
        assert_eq!(img_item.image_path.as_deref(), Some("shot_v3.png"));
        assert_eq!((img_item.image_width, img_item.image_height), (1280, 720));

        let files_json = serde_json::json!({
            "id": 12,
            "kind": "file",
            "text": "C:\\Tools3000\\a.txt\r\nC:\\Tools3000\\b.png\n"
        });
        let files_item = ClipboardHoverPreviewItem::from_json(&files_json);
        assert_eq!(files_item.kind, HoverPreviewKind::FileList);
        assert_eq!(
            files_item.file_paths,
            vec!["C:\\Tools3000\\a.txt", "C:\\Tools3000\\b.png"]
        );

        let win = ClipboardHoverPreviewWindow {
            visible: true,
            rect: RectI::new(100, 100, 468, 300),
            anchor_popup_rect: RectI::new(480, 100, 900, 600),
            ..Default::default()
        };
        assert!(!win.should_watchdog_auto_hide(200, 200));
        assert!(!win.should_watchdog_auto_hide(600, 300));
        assert!(win.should_watchdog_auto_hide(20, 20));
    }

    #[test]
    fn toast_and_paste_queue_windows_use_wda_none() {
        use windows::Win32::UI::WindowsAndMessaging::{GetWindowDisplayAffinity, WDA_NONE};

        let _ui_guard = crate::native_win::lock_test_ui();
        let wa = RectI::new(0, 0, 1920, 1040);

        let mut toast = ToastHostOverlay::default();
        assert!(toast.show("[OK] WDA check", wa));
        let mut toast_aff = 0xFFFFu32;
        unsafe {
            GetWindowDisplayAffinity(HWND(toast.hwnd_raw as *mut c_void), &mut toast_aff)
                .expect("GetWindowDisplayAffinity(toast)");
        }
        assert_eq!(toast_aff, WDA_NONE.0);
        crate::native_win::destroy_native_window("toast_overlay", &mut toast.hwnd_raw);

        let mut pq = PasteQueueHostOverlay::default();
        pq.update_and_show(PasteQueueSnapshot::default(), wa);
        let mut pq_aff = 0xFFFFu32;
        unsafe {
            GetWindowDisplayAffinity(HWND(pq.hwnd_raw as *mut c_void), &mut pq_aff)
                .expect("GetWindowDisplayAffinity(paste_queue)");
        }
        assert_eq!(pq_aff, WDA_NONE.0);
        pq.hide();
        crate::native_win::destroy_native_window("paste_queue_overlay", &mut pq.hwnd_raw);
    }
}

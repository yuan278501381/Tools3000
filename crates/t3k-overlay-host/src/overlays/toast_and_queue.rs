#![allow(dead_code)]
//! Toast、粘贴队列浮窗、剪贴板悬停富媒体预览、快捷键 HUD 提示条与动作流框
//! (`overlays/toast_and_queue.rs`)。
//!
//! 全部创建真实 Win32 HWND 并以 D2D/Layered + 五档材质 + `OverlayThemeHub` + 通用圆角呈现。

use std::ffi::c_void;
use std::sync::{Mutex, OnceLock};

use t3k_graphics::{
    ColorF, FloatingOverlayStyle, GlassBackdropContext, ImageBuf, PointF, RectF, RectI,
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
    DefWindowProcW, GetCursorPos, IDC_ARROW, IDC_HAND, KillTimer, SWP_NOACTIVATE, SWP_NOSIZE,
    SWP_NOZORDER, SetTimer, SetWindowPos, WM_CLOSE, WM_KEYDOWN, WM_LBUTTONDOWN, WM_LBUTTONUP,
    WM_MOUSEMOVE, WM_TIMER,
};

use crate::ipc_client::OverlayIpcClient;
use crate::native_win::{
    color_to_d2d, draw_image_buf_d2d, draw_themed_text_d2d, ensure_layered_popup_window,
    hide_native_window, make_backdrop_query, now_epoch_ms, present_layered_d2d_window,
    present_layered_glass_d2d_window, render_vector_icon_d2d,
};
use crate::overlay_i18n::OverlayI18n;
use crate::overlays::shared_ui::{
    IconPillButtonParams, clamp_popup_rect_to_work_area, draw_badge_pill_d2d, draw_dwrite_text,
    draw_glass_capsule_d2d, draw_icon_pill_button_d2d, draw_rounded_rect,
    draw_themed_window_card_d2d, fill_ellipse, fill_rounded_rect, measure_text_size_dip,
    overlay_effective_scale, overlay_effective_scale_for_point, overlay_scaled_font_px,
    overlay_text_format, query_monitor_work_area_at_point, resolve_wcag_accessible_fg, rtl_rect,
};
use crate::render::d2d::{SharedGraphics, TextAlign, TextParaAlign, TextWeight, rect_f, rounded_rect};
use crate::theme_sync::OverlayThemeHub;

pub const CLASS_TOAST_OVERLAY: &str = "Tools3000_ToastOverlay";
pub const CLASS_PASTE_QUEUE_OVERLAY: &str = "Tools3000_PasteQueueOverlay";
pub const CLASS_MARQUEE_OVERLAY: &str = "Tools3000_QuickRegionMarqueeOverlay";
pub const CLASS_CLIPBOARD_HOVER_PREVIEW: &str = "Tools3000_ClipboardHoverPreviewWnd";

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
            true,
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
            true,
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

/// 剪贴板悬停富媒体预览类型。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum HoverPreviewKind {
    #[default]
    Text,
    Code,
    Image,
    FileList,
}

/// 剪贴板悬停预览数据载荷。
#[derive(Debug, Clone, Default)]
pub struct ClipboardHoverPreviewItem {
    pub id: u64,
    pub kind: HoverPreviewKind,
    pub title: String,
    pub content: String,
    pub source_app: String,
    pub timestamp_label: String,
    pub language_hint: String,
    pub char_count: usize,
    pub line_count: usize,
    pub image_width: u32,
    pub image_height: u32,
    pub image_path: Option<String>,
    pub image_buf: Option<ImageBuf>,
    pub file_paths: Vec<String>,
}

impl ClipboardHoverPreviewItem {
    pub fn from_json(val: &serde_json::Value) -> Self {
        let raw_kind = val
            .get("kind")
            .or_else(|| val.get("contentType"))
            .or_else(|| val.get("type"))
            .and_then(|v| v.as_str())
            .unwrap_or("text")
            .to_ascii_lowercase();
        let mut file_paths: Vec<String> = val
            .get("filePaths")
            .or_else(|| val.get("files"))
            .and_then(|v| v.as_array())
            .map(|arr| {
                arr.iter()
                    .filter_map(|x| x.as_str().map(str::to_string))
                    .collect()
            })
            .unwrap_or_default();
        let content = val
            .get("content")
            .or_else(|| val.get("text"))
            .or_else(|| val.get("preview"))
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .to_string();
        let kind = if raw_kind.contains("image") || raw_kind.contains("png") {
            HoverPreviewKind::Image
        } else if raw_kind.contains("file") || !file_paths.is_empty() {
            HoverPreviewKind::FileList
        } else if raw_kind.contains("code") || raw_kind.contains("html") || raw_kind.contains("json")
        {
            HoverPreviewKind::Code
        } else {
            HoverPreviewKind::Text
        };
        if kind == HoverPreviewKind::FileList && file_paths.is_empty() && !content.is_empty() {
            file_paths = content
                .lines()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(str::to_string)
                .collect();
        }
        let char_count = val
            .get("charCount")
            .and_then(|v| v.as_u64())
            .map(|n| n as usize)
            .unwrap_or_else(|| content.chars().count());
        let line_count = val
            .get("lineCount")
            .and_then(|v| v.as_u64())
            .map(|n| n as usize)
            .unwrap_or_else(|| {
                if content.is_empty() {
                    0
                } else {
                    content.lines().count().max(1)
                }
            });
        let image_path = val
            .get("imagePath")
            .or_else(|| val.get("imageFile"))
            .and_then(|v| v.as_str())
            .filter(|s| !s.is_empty())
            .map(str::to_string);
        let image_buf = image_path
            .as_deref()
            .and_then(crate::capture::collage_editor::decode_image_file_wic);
        let image_width = val
            .get("imageWidth")
            .and_then(|v| v.as_u64())
            .map(|n| n as u32)
            .or_else(|| image_buf.as_ref().map(|b| b.width()))
            .unwrap_or(0);
        let image_height = val
            .get("imageHeight")
            .and_then(|v| v.as_u64())
            .map(|n| n as u32)
            .or_else(|| image_buf.as_ref().map(|b| b.height()))
            .unwrap_or(0);

        Self {
            id: val.get("id").and_then(|v| v.as_u64()).unwrap_or(0),
            kind,
            title: val
                .get("title")
                .and_then(|v| v.as_str())
                .unwrap_or("")
                .to_string(),
            content,
            source_app: val
                .get("sourceApp")
                .or_else(|| val.get("appName"))
                .and_then(|v| v.as_str())
                .unwrap_or("")
                .to_string(),
            timestamp_label: val
                .get("timestamp")
                .or_else(|| val.get("timeLabel"))
                .and_then(|v| v.as_str())
                .unwrap_or("")
                .to_string(),
            language_hint: val
                .get("language")
                .and_then(|v| v.as_str())
                .unwrap_or("")
                .to_string(),
            char_count,
            line_count,
            image_width,
            image_height,
            image_path,
            image_buf,
            file_paths,
        }
    }
}

/// 纯渲染场景模型：剪贴板悬停富媒体预览卡。
#[derive(Debug, Clone, Default)]
pub struct ClipboardHoverPreviewSceneModel {
    pub item: ClipboardHoverPreviewItem,
    pub scale: f32,
}

/// 剪贴板悬停富媒体预览窗 (`Tools3000_ClipboardHoverPreviewWnd`)。
#[derive(Debug, Clone, Default)]
pub struct ClipboardHoverPreviewWindow {
    pub visible: bool,
    pub item: ClipboardHoverPreviewItem,
    pub rect: RectI,
    pub anchor_popup_rect: RectI,
    pub dpi_scale: f32,
    pub hwnd_raw: usize,
}

const TIMER_ID_HOVER_WATCHDOG: usize = 0x30A1;

impl ClipboardHoverPreviewWindow {
    pub const BASE_WIDTH_DIP: f32 = 368.0;
    pub const BASE_MAX_HEIGHT_DIP: f32 = 320.0;
    pub const DOCK_GAP_DIP: f32 = 10.0;

    /// 计算悬停预览浮窗在主列表窗口左侧或右侧的停靠矩形（支持负坐标多屏工作区安全限位）。
    pub fn compute_dock_rect(
        item: &ClipboardHoverPreviewItem,
        popup_rect: RectI,
        anchor_y_px: i32,
        work_area: RectI,
        scale: f32,
    ) -> RectI {
        let s = scale.clamp(0.75, 4.0);
        let w = (Self::BASE_WIDTH_DIP * s)
            .round()
            .min((work_area.width() - 24).max(240) as f32) as i32;
        let h = match item.kind {
            HoverPreviewKind::Image => (264.0 * s).round() as i32,
            HoverPreviewKind::FileList => {
                let rows = item.file_paths.len().clamp(1, 7) as f32;
                ((88.0 + rows * 24.0) * s)
                    .clamp(140.0 * s, Self::BASE_MAX_HEIGHT_DIP * s)
                    .round() as i32
            }
            HoverPreviewKind::Text | HoverPreviewKind::Code => {
                let lines = item.content.lines().count().clamp(2, 10) as f32;
                ((84.0 + lines * 20.0) * s)
                    .clamp(136.0 * s, Self::BASE_MAX_HEIGHT_DIP * s)
                    .round() as i32
            }
        }
        .min((work_area.height() - 24).max(120));

        let gap = (Self::DOCK_GAP_DIP * s).round() as i32;
        let left_candidate = popup_rect.left - w - gap;
        let right_candidate = popup_rect.right + gap;
        let prefer_x = if left_candidate >= work_area.left + 6 {
            left_candidate
        } else if right_candidate + w <= work_area.right - 6 {
            right_candidate
        } else if (popup_rect.left - work_area.left) >= (work_area.right - popup_rect.right) {
            work_area.left + 8
        } else {
            work_area.right - w - 8
        };
        let prefer_y = anchor_y_px - h / 3;
        clamp_popup_rect_to_work_area(
            RectI::from_xywh(prefer_x, prefer_y, w, h),
            Some(popup_rect),
            work_area,
            8,
        )
    }

    pub fn show_preview(
        &mut self,
        item: ClipboardHoverPreviewItem,
        popup_rect: RectI,
        anchor_y_px: i32,
        work_area: RectI,
    ) {
        let s = overlay_effective_scale_for_point((
            popup_rect.left + popup_rect.width() / 2,
            anchor_y_px,
        ));
        self.dpi_scale = s;
        self.anchor_popup_rect = popup_rect;
        self.rect = Self::compute_dock_rect(&item, popup_rect, anchor_y_px, work_area, s);
        self.item = item;
        self.visible = true;
        let _ = self.render_preview();
        if self.hwnd_raw != 0 {
            let hwnd = HWND(self.hwnd_raw as *mut c_void);
            unsafe {
                let _ = SetTimer(Some(hwnd), TIMER_ID_HOVER_WATCHDOG, 180, None);
            }
        }
    }

    pub fn show_from_json(
        &mut self,
        item_json: &serde_json::Value,
        popup_rect: RectI,
        anchor_y_px: i32,
        work_area: RectI,
    ) {
        let item = ClipboardHoverPreviewItem::from_json(item_json);
        self.show_preview(item, popup_rect, anchor_y_px, work_area);
    }

    pub fn to_scene_model(&self, scale: f32) -> ClipboardHoverPreviewSceneModel {
        ClipboardHoverPreviewSceneModel {
            item: self.item.clone(),
            scale: scale.max(0.75),
        }
    }

    fn render_preview(&mut self) -> Result<(), String> {
        let rect = self.rect;
        // 悬停预览：无焦点、置顶、工具窗且鼠标穿透 (click_through = true)
        let hwnd = ensure_layered_popup_window(
            &mut self.hwnd_raw,
            CLASS_CLIPBOARD_HOVER_PREVIEW,
            "Tools3000 Clipboard Preview",
            Some(hover_preview_wnd_proc),
            IDC_ARROW,
            rect,
            true,
            true,
            true,
            0,
        )?;
        let snap = OverlayThemeHub::global().snapshot();
        let bq = make_backdrop_query(rect, &snap);
        let s = overlay_effective_scale(Some(hwnd));
        let model = self.to_scene_model(s);
        let corner = (14.0 * s).round() as i32;
        present_layered_glass_d2d_window(
            "clipboard_hover_preview",
            hwnd,
            rect,
            corner.max(10),
            250,
            true,
            Some(&bq),
            |gfx, rt, palette, style, bg_ctx| {
                let w = rect.width().max(1) as f32;
                let h = rect.height().max(1) as f32;
                render_clipboard_hover_preview_scene_d2d(
                    gfx, rt, w, h, &model, palette, style, bg_ctx,
                );
            },
        )
    }

    pub fn should_watchdog_auto_hide(&self, cursor_x: i32, cursor_y: i32) -> bool {
        if !self.visible {
            return false;
        }
        let in_box = |r: RectI, pad: i32| -> bool {
            r.width() > 0
                && r.height() > 0
                && cursor_x >= r.left - pad
                && cursor_x <= r.right + pad
                && cursor_y >= r.top - pad
                && cursor_y <= r.bottom + pad
        };
        !in_box(self.rect, 16) && !in_box(self.anchor_popup_rect, 24)
    }

    pub fn hide(&mut self) {
        if self.hwnd_raw != 0 {
            let hwnd = HWND(self.hwnd_raw as *mut c_void);
            unsafe {
                let _ = KillTimer(Some(hwnd), TIMER_ID_HOVER_WATCHDOG);
            }
        }
        if self.visible {
            self.visible = false;
            hide_native_window("clipboard_hover_preview", self.hwnd_raw);
        }
    }
}

/// 纯 D2D 渲染剪贴板悬停富媒体预览卡（供运行时与 M4 `--snapshot-phase4` 离线快拍共用）。
#[allow(clippy::too_many_arguments)]
pub fn render_clipboard_hover_preview_scene_d2d(
    gfx: &SharedGraphics,
    rt: &ID2D1RenderTarget,
    rect_w: f32,
    rect_h: f32,
    model: &ClipboardHoverPreviewSceneModel,
    palette: &ThemePalette,
    style: FloatingOverlayStyle,
    bg_ctx: Option<&GlassBackdropContext>,
) {
    let s = model.scale.max(0.75);
    let container = RectF::new(0.0, 0.0, rect_w, rect_h);
    let i18n = OverlayI18n::global();
    let rtl = i18n.is_rtl();
    let item = &model.item;

    let corner = 14.0 * s;
    draw_themed_window_card_d2d(rt, container, corner, palette, style, bg_ctx, true);

    let pad = 14.0 * s;
    let header_h = 26.0 * s;
    let kind_label = match item.kind {
        HoverPreviewKind::Text => i18n.tr("文本", "Text"),
        HoverPreviewKind::Code => {
            if item.language_hint.is_empty() {
                "Code".to_string()
            } else {
                item.language_hint.clone()
            }
        }
        HoverPreviewKind::Image => i18n.tr("预览图像", "Preview Image"),
        HoverPreviewKind::FileList => i18n.tr("文件", "Files"),
    };

    // Header 徽章 + 来源应用/时间戳
    let badge_raw = RectF::new(pad, pad, pad + 88.0 * s, pad + header_h);
    let badge_rect = rtl_rect(container, badge_raw, rtl);
    draw_badge_pill_d2d(
        gfx,
        rt,
        badge_rect,
        header_h * 0.5,
        &kind_label,
        palette.accent_soft_bg,
        Some(palette.accent_border),
        palette.accent_text,
        overlay_scaled_font_px(11.8),
        i18n,
    );

    let meta_right = if !item.source_app.is_empty() && !item.timestamp_label.is_empty() {
        format!("{} · {}", item.source_app, item.timestamp_label)
    } else if !item.source_app.is_empty() {
        item.source_app.clone()
    } else {
        item.timestamp_label.clone()
    };
    if !meta_right.is_empty() {
        let meta_raw = RectF::new(badge_raw.right + 8.0 * s, pad, rect_w - pad, pad + header_h);
        let meta_rect = rtl_rect(container, meta_raw, rtl);
        let meta_fg =
            resolve_wcag_accessible_fg(palette.secondary_text, palette.panel_bg, palette);
        if let Ok(fmt) = overlay_text_format(
            &gfx.dwrite_factory,
            None,
            overlay_scaled_font_px(11.8),
            TextWeight::Medium,
            if rtl { TextAlign::Leading } else { TextAlign::Trailing },
            TextParaAlign::Center,
            false,
            i18n,
        ) {
            draw_dwrite_text(rt, &meta_right, &fmt, meta_rect, meta_fg);
        }
    }

    let footer_h = 24.0 * s;
    let body_top = pad + header_h + 10.0 * s;
    let body_bottom = (rect_h - pad - footer_h - 8.0 * s).max(body_top + 36.0 * s);
    let body_rect = RectF::new(pad, body_top, (rect_w - pad).max(pad + 60.0), body_bottom);
    fill_rounded_rect(rt, body_rect, 10.0 * s, palette.chip_bg);
    draw_rounded_rect(rt, body_rect, 10.0 * s, 1.0, palette.chip_border);

    let body_fg = resolve_wcag_accessible_fg(palette.primary_text, palette.panel_bg, palette);
    let mut text_align = if rtl { TextAlign::Trailing } else { TextAlign::Leading };

    match item.kind {
        HoverPreviewKind::Image => {
            let img_pad = 8.0 * s;
            let img_box = RectF::new(
                body_rect.left + img_pad,
                body_rect.top + img_pad,
                body_rect.right - img_pad,
                body_rect.bottom - img_pad,
            );
            if let Some(ref img) = item.image_buf {
                let iw = img.width().max(1) as f32;
                let ih = img.height().max(1) as f32;
                let scale = (img_box.width() / iw).min(img_box.height() / ih).min(1.0);
                let dw = iw * scale;
                let dh = ih * scale;
                let dx = img_box.left + (img_box.width() - dw) * 0.5;
                let dy = img_box.top + (img_box.height() - dh) * 0.5;
                draw_image_buf_d2d(rt, img, RectF::new(dx, dy, dx + dw, dy + dh), 1.0);
            } else {
                let icon_sz = 32.0 * s;
                let cx = img_box.left + img_box.width() * 0.5;
                let cy = img_box.top + img_box.height() * 0.5 - 10.0 * s;
                render_vector_icon_d2d(
                    gfx,
                    rt,
                    VectorIconId::ActionSnapshot,
                    RectF::new(
                        cx - icon_sz * 0.5,
                        cy - icon_sz * 0.5,
                        cx + icon_sz * 0.5,
                        cy + icon_sz * 0.5,
                    ),
                    palette.accent,
                    None,
                );
                let label = item
                    .image_path
                    .as_deref()
                    .and_then(|p| p.rsplit(['\\', '/']).next())
                    .filter(|n| !n.is_empty())
                    .map(str::to_string)
                    .unwrap_or_else(|| i18n.tr("剪贴板图像", "Clipboard Image"));
                if let Ok(fmt) = overlay_text_format(
                    &gfx.dwrite_factory,
                    None,
                    overlay_scaled_font_px(12.0),
                    TextWeight::Medium,
                    TextAlign::Center,
                    TextParaAlign::Near,
                    false,
                    i18n,
                ) {
                    draw_dwrite_text(
                        rt,
                        &label,
                        &fmt,
                        RectF::new(img_box.left, cy + 20.0 * s, img_box.right, img_box.bottom),
                        body_fg,
                    );
                }
            }
        }
        HoverPreviewKind::FileList => {
            let row_h = 22.0 * s;
            let mut y = body_rect.top + 8.0 * s;
            let fmt_row = overlay_text_format(
                &gfx.dwrite_factory,
                None,
                overlay_scaled_font_px(12.0),
                TextWeight::Medium,
                text_align,
                TextParaAlign::Center,
                false,
                i18n,
            )
            .ok();
            for path in item.file_paths.iter().take(7) {
                if y + row_h > body_rect.bottom - 4.0 * s {
                    break;
                }
                let icon_raw = RectF::new(
                    body_rect.left + 10.0 * s,
                    y + 3.0 * s,
                    body_rect.left + 26.0 * s,
                    y + 19.0 * s,
                );
                let icon_r = rtl_rect(container, icon_raw, rtl);
                render_vector_icon_d2d(
                    gfx,
                    rt,
                    VectorIconId::ActionOpenFolder,
                    icon_r,
                    palette.accent,
                    None,
                );
                let name = path.rsplit(['\\', '/']).next().unwrap_or(path);
                let label_raw = RectF::new(
                    icon_raw.right + 8.0 * s,
                    y,
                    body_rect.right - 10.0 * s,
                    y + row_h,
                );
                let label_r = rtl_rect(container, label_raw, rtl);
                if let Some(ref fmt) = fmt_row {
                    draw_dwrite_text(rt, name, fmt, label_r, body_fg);
                }
                y += row_h;
            }
        }
        HoverPreviewKind::Text | HoverPreviewKind::Code => {
            if item.kind == HoverPreviewKind::Code {
                text_align = TextAlign::Leading;
            }
            let inner = RectF::new(
                body_rect.left + 10.0 * s,
                body_rect.top + 8.0 * s,
                body_rect.right - 10.0 * s,
                body_rect.bottom - 8.0 * s,
            );
            let clipped: String = item.content.chars().take(600).collect();
            if let Ok(fmt) = overlay_text_format(
                &gfx.dwrite_factory,
                if item.kind == HoverPreviewKind::Code {
                    Some("Cascadia Code")
                } else {
                    None
                },
                overlay_scaled_font_px(12.0),
                TextWeight::Medium,
                text_align,
                TextParaAlign::Near,
                true,
                i18n,
            ) {
                draw_dwrite_text(rt, &clipped, &fmt, inner, body_fg);
            }
        }
    }

    // Footer 元信息栏 (`{0} chars · {1} lines` / `{0} files` / `WxH`)
    let footer_text = match item.kind {
        HoverPreviewKind::FileList => {
            let count_s = item.file_paths.len().to_string();
            i18n.tr_fmt("{0} 个文件", "{0} files", &[&count_s])
        }
        HoverPreviewKind::Image => {
            if item.image_width > 0 && item.image_height > 0 {
                format!("{}×{} px", item.image_width, item.image_height)
            } else {
                i18n.tr("预览图像", "Preview Image")
            }
        }
        HoverPreviewKind::Text | HoverPreviewKind::Code => {
            let cc = item.char_count.to_string();
            let lc = item.line_count.to_string();
            i18n.tr_fmt("{0} 字符 · {1} 行", "{0} chars · {1} lines", &[&cc, &lc])
        }
    };
    let footer_rect = RectF::new(pad, rect_h - pad - footer_h, rect_w - pad, rect_h - pad);
    let footer_fg =
        resolve_wcag_accessible_fg(palette.secondary_text, palette.panel_bg, palette);
    if let Ok(fmt) = overlay_text_format(
        &gfx.dwrite_factory,
        None,
        overlay_scaled_font_px(11.8),
        TextWeight::Medium,
        if rtl { TextAlign::Trailing } else { TextAlign::Leading },
        TextParaAlign::Center,
        false,
        i18n,
    ) {
        let _ = measure_text_size_dip(&gfx.dwrite_factory, &footer_text, &fmt, rect_w - pad * 2.0);
        draw_dwrite_text(rt, &footer_text, &fmt, footer_rect, footer_fg);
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
static CLIPBOARD_HOVER_PREVIEW: OnceLock<Mutex<ClipboardHoverPreviewWindow>> = OnceLock::new();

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

pub fn global_clipboard_hover_preview() -> &'static Mutex<ClipboardHoverPreviewWindow> {
    CLIPBOARD_HOVER_PREVIEW.get_or_init(|| Mutex::new(ClipboardHoverPreviewWindow::default()))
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

unsafe extern "system" fn hover_preview_wnd_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    if msg == WM_TIMER && wparam.0 == TIMER_ID_HOVER_WATCHDOG {
        let mut pt = POINT::default();
        if unsafe { GetCursorPos(&mut pt) }.is_ok()
            && let Ok(mut g) = global_clipboard_hover_preview().lock()
            && g.should_watchdog_auto_hide(pt.x, pt.y)
        {
            g.hide();
        }
        return LRESULT(0);
    }
    if msg == WM_CLOSE {
        if let Ok(mut g) = global_clipboard_hover_preview().lock() {
            g.hide();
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
}

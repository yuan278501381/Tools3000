#![allow(dead_code)]
//! Toast、粘贴队列浮窗、剪贴板悬停富媒体预览、快捷键 HUD 提示条与动作流框
//! (`overlays/toast_and_queue.rs`)。
//!
//! 全部创建真实 Win32 HWND 并以 D2D/Layered + 五档材质 + `OverlayThemeHub` + 通用圆角呈现：
//! - **TQ-02 / TQ-06**：Toast 接入 DirectWrite 真实多行测高（最多 3 行折行 + 与渲染统一字号），
//!   `tick()` 在淡入/淡出阶段实时驱动 `render_toast()` 推进透明度至 100%，稳定停留期 0 重绘、淡出后释放冷路径 presenter，
//!   并在截图活跃期自动避让；
//! - **TQ-01 / TQ-03 / TQ-04 / TQ-05**：粘贴队列补齐 JSON 容错解析（`nextItem.preview`/`loopMode`）、
//!   关闭即发送 `"clear"` 清队列并停连填、`AutoFillTab` 运行态切换停止方块图标并发 `"stop_auto_fill"`、
//!   完整无焦点消息循环（`WM_MOUSEACTIVATE => MA_NOACTIVATE`、`WM_MOUSELEAVE`、`WM_SETCURSOR`、`WM_CAPTURECHANGED`、
//!   按钮按下态与松手 4dip 容差校验）、工作区右下角停靠、30fps 录制脉冲定时器与悬停动态快捷键提示。

#[path = "paste_queue_render.rs"]
mod pq_render;

#[allow(unused_imports)]
pub use pq_render::{
    PasteQueueDisplayConfig, PasteQueueRenderExtras, build_paste_queue_lines,
    render_paste_queue_scene_d2d, render_paste_queue_scene_ext_d2d,
};

use std::ffi::c_void;
use std::mem::size_of;
use std::sync::{Mutex, OnceLock};

use t3k_graphics::{
    ColorF, FloatingOverlayStyle, GlassBackdropContext, RectF, RectI,
    ShortcutHintMetrics, ThemePalette, VectorIconId,
};
use t3k_logging::t3k_warn;
use t3k_overlays::{
    PasteQueueButtonId, PasteQueueLayoutMetrics, PasteQueueOverlay, PasteQueueSnapshot,
    QuickRegionMarqueeOverlay, ToastGlassPalette, ToastOverlay, ToastStyle,
};
use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, POINT, WPARAM};
use windows::Win32::Graphics::Direct2D::Common::D2D1_GRADIENT_STOP;
use windows::Win32::Graphics::Direct2D::{
    D2D1_ANTIALIAS_MODE_PER_PRIMITIVE, D2D1_EXTEND_MODE_CLAMP, D2D1_GAMMA_2_2,
    D2D1_LINEAR_GRADIENT_BRUSH_PROPERTIES, ID2D1RenderTarget,
};
use windows_numerics::{Matrix3x2, Vector2};
use windows::Win32::Graphics::DirectWrite::DWRITE_TEXT_METRICS;
use windows::Win32::Graphics::Gdi::ScreenToClient;
use windows::Win32::UI::Controls::WM_MOUSELEAVE;
use windows::Win32::UI::Input::KeyboardAndMouse::{
    GetAsyncKeyState, GetCapture, ReleaseCapture, SetCapture, TME_LEAVE, TRACKMOUSEEVENT,
    TrackMouseEvent, VK_ESCAPE, VK_LBUTTON,
};
use windows::Win32::UI::WindowsAndMessaging::{
    DefWindowProcW, DispatchMessageW, GetCursorPos, HTTRANSPARENT, HWND_TOPMOST, IDC_ARROW,
    IsWindow, KillTimer, MA_NOACTIVATE, MNC_CLOSE, MSG, MWMO_INPUTAVAILABLE,
    MsgWaitForMultipleObjectsEx, PM_REMOVE, PeekMessageW, PostQuitMessage, QS_ALLINPUT,
    SC_CONTEXTHELP, SC_KEYMENU, SWP_NOACTIVATE, SWP_NOOWNERZORDER, SWP_NOSIZE, SetTimer,
    SetWindowPos, TranslateMessage, WM_CANCELMODE, WM_CAPTURECHANGED, WM_CLOSE, WM_DISPLAYCHANGE,
    WM_DPICHANGED, WM_HELP, WM_KEYDOWN, WM_LBUTTONDOWN, WM_LBUTTONUP, WM_MENUCHAR,
    WM_MOUSEACTIVATE, WM_MOUSEMOVE, WM_NCHITTEST, WM_QUIT, WM_SETCURSOR, WM_SYSCOMMAND, WM_TIMER,
};

use crate::ipc_client::OverlayIpcClient;
use crate::native_win::{
    color_to_d2d, draw_themed_text_d2d, hide_native_window, make_backdrop_query, now_epoch_ms,
    rect_f_to_d2d, release_native_presenter_for_hwnd, with_overlay_gfx,
};
use crate::overlay_i18n::OverlayI18n;
use crate::overlays::shared_ui::{
    clamp_popup_rect_to_work_area, draw_dwrite_text, draw_rounded_rect, fill_rounded_rect,
    overlay_dpi_scaled_font_px, overlay_effective_scale, overlay_effective_scale_for_point,
    overlay_text_format, query_monitor_work_area_at_point, rtl_rect,
};
use crate::render::d2d::{SharedGraphics, TextAlign, TextParaAlign, TextWeight, rect_f, rounded_rect};
use crate::theme_sync::OverlayThemeHub;
use crate::ui_native::chrome::{NativeCursorKind, apply_native_cursor};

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

const TIMER_ID_PQ_PULSE: usize = 0x30B1;
const TOAST_MAX_WRAP_LINES: usize = 3;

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

/// 纯渲染场景模型：Toast 轻提示胶囊（保持字段签名与离线快照 100% 兼容）。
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

/// Toast 测高与绘制统一字号单一事实源（1:1 对齐 `main:ToastStyle::BaseFontSize = 15.5`）。
#[inline]
pub fn resolve_toast_render_font_px(dpi_scale: f32, text_scale_factor: f32) -> f32 {
    ToastStyle::resolve_font_size(dpi_scale, text_scale_factor)
}

fn measure_toast_text_dwrite(
    text: &str,
    dpi_scale: f32,
    text_scale_factor: f32,
    max_text_w: f32,
) -> Option<(f32, f32)> {
    let font_px = resolve_toast_render_font_px(dpi_scale, text_scale_factor);
    let max_h = font_px * 1.45 * (TOAST_MAX_WRAP_LINES as f32);
    let i18n = OverlayI18n::global();
    with_overlay_gfx(|gfx| {
        let fmt = overlay_text_format(
            &gfx.dwrite_factory,
            None,
            font_px,
            TextWeight::Medium,
            TextAlign::Center,
            TextParaAlign::Center,
            true,
            i18n,
        )
        .ok()?;
        let wide: Vec<u16> = text.encode_utf16().collect();
        let layout = unsafe {
            gfx.dwrite_factory
                .CreateTextLayout(&wide, &fmt, max_text_w.max(80.0), max_h)
        }
        .ok()?;
        let mut metrics = DWRITE_TEXT_METRICS::default();
        unsafe { layout.GetMetrics(&mut metrics) }.ok()?;
        let capped_h = metrics.height.min(max_h).max(font_px * 1.35);
        Some((metrics.widthIncludingTrailingWhitespace.ceil(), capped_h.ceil()))
    })
    .flatten()
}

fn is_capture_overlay_busy() -> bool {
    if crate::capture::live_window::is_capture_overlay_active() {
        return true;
    }
    if let Ok(sc) = crate::capture::scroll_overlay::ScrollCaptureOverlay::global().try_lock()
        && sc.visible
    {
        return true;
    }
    false
}

/// 1. 全局清透冰晶毛玻璃轻提示宿主 (`Tools3000_ToastOverlay`)。
pub struct ToastHostOverlay {
    inner: ToastOverlay,
    rect: RectI,
    dpi_scale: f32,
    tone: ToastTone,
    last_rendered_alpha: u8,
    last_rendered_scale_q: u16,
    pub capture_suppressed: bool,
    pub hwnd_raw: usize,
}

impl Default for ToastHostOverlay {
    fn default() -> Self {
        Self {
            inner: ToastOverlay::new(),
            rect: RectI::new(760, 80, 1160, 128),
            dpi_scale: 1.0,
            tone: ToastTone::Info,
            last_rendered_alpha: 0,
            last_rendered_scale_q: 0,
            capture_suppressed: false,
            hwnd_raw: 0,
        }
    }
}

impl ToastHostOverlay {
    /// 供 `ipc_dispatch.rs` 同步截图/录屏选区活跃状态，截图期间自动静默避让。
    pub fn set_capture_active(&mut self, active: bool) {
        self.capture_suppressed = active;
        if active && self.hwnd_raw != 0 {
            self.dismiss_now();
        }
    }

    /// 立即中止 Toast 动画状态机并隐藏释放 presenter，防止 `WM_CLOSE` 后被主循环 `tick_at` 重新拉起。
    pub fn dismiss_now(&mut self) {
        self.inner.hide_now();
        self.last_rendered_alpha = 0;
        self.last_rendered_scale_q = 0;
        if self.hwnd_raw != 0 {
            hide_native_window("toast_overlay", self.hwnd_raw);
            release_native_presenter_for_hwnd(self.hwnd_raw);
        }
    }

    pub fn show(&mut self, text: &str, work_area: RectI) -> bool {
        self.show_with_duration(text, work_area, None)
    }

    pub fn show_with_duration(
        &mut self,
        text: &str,
        work_area: RectI,
        duration_ms: Option<u64>,
    ) -> bool {
        if self.capture_suppressed || is_capture_overlay_busy() {
            return false;
        }
        let hub = OverlayThemeHub::global();
        let snap = hub.snapshot();
        let caps = &snap.capabilities;
        let tone = ToastTone::detect(text);
        let ok = self
            .inner
            .show_toast_with_duration(text, now_epoch_ms(), duration_ms, caps);
        if ok {
            self.tone = tone;
            let s = if self.hwnd_raw != 0 {
                overlay_effective_scale(Some(HWND(self.hwnd_raw as *mut c_void)))
            } else {
                overlay_effective_scale_for_point((
                    work_area.left + work_area.width() / 2,
                    work_area.bottom - 60,
                ))
            };
            self.dpi_scale = s;
            let msg = self.inner.display_text();
            let max_text_w = ToastStyle::max_text_layout_width(s, work_area.width()).max(140.0 * s);
            let (measured_w, measured_h) =
                measure_toast_text_dwrite(msg, s, caps.text_scale_factor, max_text_w)
                    .unwrap_or_else(|| {
                        let font_px = resolve_toast_render_font_px(s, caps.text_scale_factor);
                        let est_w = (msg
                            .chars()
                            .map(|c| if c.is_ascii() { 0.56 } else { 1.0 })
                            .sum::<f32>()
                            * font_px)
                            .clamp(80.0 * s, max_text_w);
                        (est_w, (font_px * 1.45).max(20.0 * s))
                    });
            self.rect = ToastOverlay::compute_placement(work_area, measured_w, measured_h, s, caps);
            self.last_rendered_alpha = 0;
            self.last_rendered_scale_q = 0;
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

    pub fn last_rendered_alpha(&self) -> u8 {
        self.last_rendered_alpha
    }

    /// 当前是否正处于 160ms 淡入或 240ms 淡出高频动画阶段（供主循环开启 120Hz 节拍平滑推进）。
    pub fn is_animating(&self) -> bool {
        matches!(
            self.inner.phase(),
            t3k_overlays::ToastAnimPhase::FadeIn | t3k_overlays::ToastAnimPhase::FadeOut
        )
    }

    pub fn to_scene_model(&self, scale: f32) -> ToastSceneModel {
        ToastSceneModel {
            message: self.text().to_string(),
            tone: self.tone,
            opacity: self.inner.opacity().max(0.02),
            scale: scale.max(0.75),
        }
    }

    fn render_toast(&mut self) -> Result<(), String> {
        let rect = self.rect;
        let hide_assist = crate::capture_visibility::should_exclude_from_capture(
            crate::capture_visibility::OverlayCaptureVisibilityCategory::CaptureAndAssist,
        );
        let hwnd = crate::dcomp_surface::ensure_dcomp_popup_window(
            &mut self.hwnd_raw,
            CLASS_TOAST_OVERLAY,
            "Tools3000 Toast",
            Some(passive_toast_wnd_proc),
            IDC_ARROW,
            rect,
            true,
            true,
            hide_assist,
            0,
        )?;
        crate::capture_visibility::apply_category_display_affinity(
            hwnd,
            crate::capture_visibility::OverlayCaptureVisibilityCategory::CaptureAndAssist,
        );
        let snap = OverlayThemeHub::global().snapshot();
        let bq = make_backdrop_query(rect, &snap);
        let scale = overlay_effective_scale(Some(hwnd));
        let model = self.to_scene_model(scale);
        let alpha_byte = (self.inner.opacity().clamp(0.0, 1.0) * 255.0).round() as u8;
        let anim_scale = self.inner.anim_scale().clamp(0.85, 1.05);
        let scale_q = (anim_scale * 1000.0).round() as u16;
        let corner = (12.0 * scale).round() as i32;
        // DComp B 档硬件 0 重绘淡出快车道：尺寸缩放已稳态且已渲染过首帧时仅改 EffectGroup 透明度
        if self.last_rendered_scale_q == scale_q
            && self.last_rendered_alpha > 0
            && crate::dcomp_surface::set_dcomp_window_opacity_fast(self.hwnd_raw, alpha_byte.max(1))
        {
            self.last_rendered_alpha = alpha_byte;
            return Ok(());
        }
        let res = crate::dcomp_surface::present_dcomp_or_layered_glass_window(
            crate::dcomp_surface::OverlaySurfaceTier::StaticSurface,
            "toast_overlay",
            hwnd,
            rect,
            corner.max(10),
            alpha_byte.max(1),
            true,
            Some(true),
            Some(&bq),
            |gfx, rt, palette, style, bg_ctx| {
                let w = rect.width().max(1) as f32;
                let h = rect.height().max(1) as f32;
                render_toast_scene_with_anim_d2d(
                    gfx, rt, w, h, &model, anim_scale, palette, style, bg_ctx,
                );
            },
        );
        if res.is_ok() {
            self.last_rendered_alpha = alpha_byte;
            self.last_rendered_scale_q = scale_q;
        }
        res
    }

    /// TQ-02 核心修复：在淡入 (`FadeIn`) 与淡出 (`FadeOut`) 期间实时提交 `render_toast()` 推进透明度至 255/255，
    /// 稳定停留期 (`Holding` 且 alpha 稳定) 零重绘保持 0% CPU，结束后立即隐藏并释放冷路径 presenter。
    pub fn tick(&mut self) -> bool {
        self.tick_at(now_epoch_ms())
    }

    pub fn tick_at(&mut self, now_ms: u64) -> bool {
        let caps = OverlayThemeHub::global().capabilities();
        let alive = self.inner.tick(now_ms, &caps);
        if !alive {
            if self.hwnd_raw != 0 {
                hide_native_window("toast_overlay", self.hwnd_raw);
                release_native_presenter_for_hwnd(self.hwnd_raw);
            }
            self.last_rendered_alpha = 0;
            self.last_rendered_scale_q = 0;
            return false;
        }
        let next_alpha = (self.inner.opacity().clamp(0.0, 1.0) * 255.0).round() as u8;
        let next_scale_q = (self.inner.anim_scale().clamp(0.85, 1.05) * 1000.0).round() as u16;
        if next_alpha != self.last_rendered_alpha || next_scale_q != self.last_rendered_scale_q {
            let _ = self.render_toast();
        }
        true
    }

    pub fn text(&self) -> &str {
        self.inner.display_text()
    }
}

/// 纯 D2D 渲染 Toast 微晶玻璃轻提示场景（1:1 复刻 `main:src/ui/ToastOverlay.cpp` 居中清透冰晶胶囊）。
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
    render_toast_scene_with_anim_d2d(gfx, rt, rect_w, rect_h, model, 1.0, palette, style, bg_ctx);
}

#[allow(clippy::too_many_arguments)]
fn render_toast_scene_with_anim_d2d(
    gfx: &SharedGraphics,
    rt: &ID2D1RenderTarget,
    rect_w: f32,
    rect_h: f32,
    model: &ToastSceneModel,
    anim_scale: f32,
    palette: &ThemePalette,
    _style: FloatingOverlayStyle,
    _bg_ctx: Option<&GlassBackdropContext>,
) {
    let s = model.scale.max(0.75);
    let margin = (ToastStyle::OUTER_MARGIN * s)
        .min(rect_w * 0.12)
        .min(rect_h * 0.16);
    let cap = RectF::new(
        margin,
        margin,
        (rect_w - margin).max(margin + 40.0),
        (rect_h - margin).max(margin + 24.0),
    );
    let cap_w = cap.width().max(1.0);
    let cap_h = cap.height().max(1.0);
    let corner_radius = if cap_h <= 64.0 * s {
        cap_h * 0.5
    } else {
        16.0 * s
    };

    // 严格保留 DComp StaticSurface::BeginDraw 预设的图集偏移矩阵 origin_xf，严禁裸覆盖抹零！
    let mut origin_xf = Matrix3x2::identity();
    unsafe {
        rt.GetTransform(&mut origin_xf);
    }
    let cx = rect_w * 0.5;
    let cy = rect_h * 0.5;
    let sc = anim_scale.clamp(0.85, 1.05);
    let scaled_xf = Matrix3x2 {
        m11: sc,
        m12: 0.0,
        m21: 0.0,
        m22: sc,
        m31: cx * (1.0 - sc),
        m32: cy * (1.0 - sc),
    };
    let combined_xf = scaled_xf * origin_xf;
    unsafe {
        rt.SetTransform(&combined_xf);
    }

    let caps = OverlayThemeHub::global().capabilities();
    let toast_pal =
        ToastGlassPalette::for_theme(palette.is_dark, palette.is_high_contrast || caps.high_contrast);

    let (active_text_col, halo_col) = if toast_pal.is_high_contrast {
        fill_rounded_rect(rt, cap, corner_radius, toast_pal.bg_top);
        draw_rounded_rect(
            rt,
            cap,
            corner_radius,
            ToastStyle::STROKE_WIDTH * s,
            toast_pal.outer_contour,
        );
        (toast_pal.text, None)
    } else {
        // 1. 仅向下轻柔偏移的双层水滴微阴影（1:1 对齐 main:ToastOverlay.cpp）
        let shadow_far = RectF::new(
            cap.left - 2.2 * s,
            cap.top + 0.8 * s,
            cap.right + 2.2 * s,
            cap.bottom + 4.4 * s,
        );
        fill_rounded_rect(rt, shadow_far, corner_radius + 2.2 * s, toast_pal.shadow_far);

        let shadow_near = RectF::new(
            cap.left - 0.8 * s,
            cap.top + 0.4 * s,
            cap.right + 0.8 * s,
            cap.bottom + 2.2 * s,
        );
        fill_rounded_rect(
            rt,
            shadow_near,
            corner_radius + 0.8 * s,
            toast_pal.shadow_near,
        );

        // 2. 清透冰晶毛玻璃半透主体（垂直折射渐变）
        let bg_rr = rounded_rect(rect_f_to_d2d(cap), corner_radius);
        let fill_stops = [
            D2D1_GRADIENT_STOP {
                position: 0.0,
                color: color_to_d2d(toast_pal.bg_top),
            },
            D2D1_GRADIENT_STOP {
                position: 1.0,
                color: color_to_d2d(toast_pal.bg_bottom),
            },
        ];
        let fill_props = D2D1_LINEAR_GRADIENT_BRUSH_PROPERTIES {
            startPoint: Vector2 { x: 0.0, y: cap.top },
            endPoint: Vector2 {
                x: 0.0,
                y: cap.bottom,
            },
        };
        let mut filled_grad = false;
        unsafe {
            if let Ok(sc_col) = rt.CreateGradientStopCollection(
                &fill_stops,
                D2D1_GAMMA_2_2,
                D2D1_EXTEND_MODE_CLAMP,
            ) && let Ok(brush) = rt.CreateLinearGradientBrush(&fill_props, None, &sc_col)
            {
                rt.FillRoundedRectangle(&bg_rr, &brush);
                filled_grad = true;
            }
        }
        if !filled_grad {
            fill_rounded_rect(rt, cap, corner_radius, toast_pal.bg_top);
        }

        // 3. 外侧极淡冷银分离丝（0.38*s 外扩，0.75*s 线宽）
        let outer_off = 0.38 * s;
        let outer_rect = RectF::new(
            cap.left - outer_off,
            cap.top - outer_off,
            cap.right + outer_off,
            cap.bottom + outer_off,
        );
        draw_rounded_rect(
            rt,
            outer_rect,
            corner_radius + outer_off,
            0.75 * s,
            toast_pal.outer_contour,
        );

        // 4. 内侧纯白镜面折射内高光环（0.62*s 内缩，1.15*s 垂直渐变线宽）
        let inner_in = 0.62 * s;
        let inner_rect = RectF::new(
            cap.left + inner_in,
            cap.top + inner_in,
            cap.right - inner_in,
            cap.bottom - inner_in,
        );
        let inner_r = (corner_radius - inner_in).max(1.0);
        let rim_stops = [
            D2D1_GRADIENT_STOP {
                position: 0.0,
                color: color_to_d2d(toast_pal.inner_rim_top),
            },
            D2D1_GRADIENT_STOP {
                position: 1.0,
                color: color_to_d2d(toast_pal.inner_rim_bottom),
            },
        ];
        let rim_props = D2D1_LINEAR_GRADIENT_BRUSH_PROPERTIES {
            startPoint: Vector2 {
                x: 0.0,
                y: inner_rect.top,
            },
            endPoint: Vector2 {
                x: 0.0,
                y: inner_rect.bottom,
            },
        };
        let mut drew_rim = false;
        unsafe {
            if let Ok(sc_rim) = rt.CreateGradientStopCollection(
                &rim_stops,
                D2D1_GAMMA_2_2,
                D2D1_EXTEND_MODE_CLAMP,
            ) && let Ok(rim_brush) = rt.CreateLinearGradientBrush(&rim_props, None, &sc_rim)
            {
                rt.DrawRoundedRectangle(
                    &rounded_rect(rect_f_to_d2d(inner_rect), inner_r),
                    &rim_brush,
                    1.15 * s,
                    None,
                );
                drew_rim = true;
            }
        }
        if !drew_rim {
            draw_rounded_rect(rt, inner_rect, inner_r, 1.15 * s, toast_pal.inner_rim_top);
        }

        (toast_pal.text, Some(toast_pal.text_halo))
    };

    let pad_x = ToastStyle::HORIZONTAL_PADDING * s * 0.75;
    let text_layout_w = (cap_w - pad_x * 2.0).max(1.0);
    let text_rect = RectF::new(
        cx - text_layout_w * 0.5,
        cy - cap_h * 0.5,
        cx + text_layout_w * 0.5,
        cy + cap_h * 0.5,
    );
    let font_px = resolve_toast_render_font_px(s, caps.text_scale_factor);
    let i18n = OverlayI18n::global();

    unsafe {
        rt.PushAxisAlignedClip(&rect_f_to_d2d(cap), D2D1_ANTIALIAS_MODE_PER_PRIMITIVE);
    }
    if let Ok(fmt) = overlay_text_format(
        &gfx.dwrite_factory,
        None,
        font_px,
        TextWeight::Medium,
        TextAlign::Center,
        TextParaAlign::Center,
        true,
        i18n,
    ) {
        if let Some(halo) = halo_col {
            let halo_rect = RectF::new(
                text_rect.left,
                text_rect.top + 0.75 * s,
                text_rect.right,
                text_rect.bottom + 0.75 * s,
            );
            draw_dwrite_text(rt, &model.message, &fmt, halo_rect, halo);
        }
        draw_dwrite_text(rt, &model.message, &fmt, text_rect, active_text_col);
    }
    unsafe {
        rt.PopAxisAlignedClip();
        rt.SetTransform(&origin_xf);
    }
}

/// 纯渲染场景模型：PasteQueue 粘贴队列悬浮胶囊（保持字段签名与离线快照 100% 兼容）。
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
    pub pressed_button: PasteQueueButtonId,
    pub loop_mode: bool,
    pub display_config: PasteQueueDisplayConfig,
    pub capture_suppressed: bool,
    pub dragging: bool,
    pub drag_start_cursor: (i32, i32),
    pub drag_start_rect: RectI,
    pub user_positioned: bool,
    pub pulse_phase: f32,
    last_pulse_ms: u64,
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
            pressed_button: PasteQueueButtonId::None,
            loop_mode: false,
            display_config: PasteQueueDisplayConfig::default(),
            capture_suppressed: false,
            dragging: false,
            drag_start_cursor: (0, 0),
            drag_start_rect: RectI::default(),
            user_positioned: false,
            pulse_phase: 0.0,
            last_pulse_ms: 0,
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
            PasteQueueButtonId::Close => "clear",
            PasteQueueButtonId::None => "",
        }
    }

    /// TQ-03: 按实时快照裁决按钮动作（`AutoFillTab` 运行中发 `"stop_auto_fill"`，`Close` 发 `"clear"` 退出并清空队列）。
    pub const fn action_name_for_snapshot(
        btn: PasteQueueButtonId,
        snap: &PasteQueueSnapshot,
    ) -> &'static str {
        match btn {
            PasteQueueButtonId::AutoFillTab if snap.auto_filling => "stop_auto_fill",
            _ => Self::button_action_name(btn),
        }
    }

    pub fn build_button_click_payload(btn: PasteQueueButtonId) -> serde_json::Value {
        serde_json::json!({
            "action": Self::button_action_name(btn),
            "button": format!("{btn:?}"),
        })
    }

    pub fn build_button_click_payload_for_snapshot(
        btn: PasteQueueButtonId,
        snap: &PasteQueueSnapshot,
    ) -> serde_json::Value {
        serde_json::json!({
            "action": Self::action_name_for_snapshot(btn, snap),
            "button": format!("{btn:?}"),
        })
    }

    /// TQ-01 / TQ-05 / P1-PQ-1: 供 `ipc_dispatch.rs` 调用的完整 JSON 同步入口（提取 `loopMode` 与 `DisplayConfig`）。
    pub fn update_and_show_from_json(&mut self, payload: &serde_json::Value, work_area: RectI) {
        let snap = match serde_json::from_value::<PasteQueueSnapshot>(payload.clone()) {
            Ok(s) => s,
            Err(err) => {
                t3k_warn!("[WARN] PasteQueueSnapshot 反序列化失败，使用兜底空快照: {err}");
                PasteQueueSnapshot::default()
            }
        };
        self.loop_mode = payload
            .get("loopMode")
            .and_then(serde_json::Value::as_bool)
            .unwrap_or(false);
        let mut cfg = if cfg!(test) {
            PasteQueueDisplayConfig::default()
        } else {
            PasteQueueDisplayConfig::load_from_sandbox()
        };
        cfg.apply_payload_overrides(payload);
        self.display_config = cfg;
        if !self.display_config.show_overlay {
            self.hide();
            return;
        }
        self.update_and_show(snap, work_area);
    }

    /// 供 `Esc` 按键构造通知 P1 的载荷（连填中急停，其余清空队列解除 `Ctrl+V` 接管）。
    pub fn build_escape_action_payload(snap: &PasteQueueSnapshot) -> serde_json::Value {
        if snap.auto_filling {
            serde_json::json!({
                "action": "stop_auto_fill",
                "button": "Escape",
            })
        } else {
            serde_json::json!({
                "action": "clear",
                "button": "Close",
            })
        }
    }

    /// 截图/录屏选区期间自动隐身避让，退出截图后自动恢复显示。
    pub fn set_capture_active(&mut self, active: bool) {
        self.capture_suppressed = active;
        if active {
            if self.visible && self.hwnd_raw != 0 {
                hide_native_window("paste_queue_overlay", self.hwnd_raw);
            }
        } else if self.visible && self.snapshot.active && self.display_config.show_overlay {
            let _ = self.render_queue();
        }
    }

    /// P0-PQ-1: 跨屏拖拽收尾 / `WM_DPICHANGED` / `WM_DISPLAYCHANGE` 时刷新目标屏 DPI、重算布局并钳制工作区。
    pub fn refresh_placement_and_dpi(&mut self) {
        let caps = OverlayThemeHub::global().capabilities();
        let anchor_pt = if self.user_positioned && self.rect.width() > 0 {
            (
                self.rect.left + self.rect.width() / 2,
                self.rect.top + self.rect.height() / 2,
            )
        } else {
            (self.rect.left, self.rect.top)
        };
        let work_area = query_monitor_work_area_at_point(anchor_pt);
        let dpi = if self.hwnd_raw != 0 {
            overlay_effective_scale(Some(HWND(self.hwnd_raw as *mut c_void)))
        } else {
            overlay_effective_scale_for_point(anchor_pt)
        };
        self.dpi_scale = dpi;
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
                6,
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
    }

    pub fn update_and_show(&mut self, snapshot: PasteQueueSnapshot, work_area: RectI) {
        if !self.display_config.show_overlay {
            self.hide();
            return;
        }
        let caps = OverlayThemeHub::global().capabilities();
        let dpi = if self.dpi_scale > 0.5 {
            self.dpi_scale
        } else {
            overlay_effective_scale_for_point((
                work_area.right - 120,
                work_area.bottom - 80,
            ))
        };
        self.dpi_scale = dpi;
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
        if self.capture_suppressed || is_capture_overlay_busy() {
            if self.hwnd_raw != 0 {
                hide_native_window("paste_queue_overlay", self.hwnd_raw);
            }
            return;
        }
        let _ = self.render_queue();
        self.sync_pulse_timer();
    }

    fn sync_pulse_timer(&self) {
        if self.hwnd_raw == 0 {
            return;
        }
        let hwnd = HWND(self.hwnd_raw as *mut c_void);
        let need_pulse = self.visible
            && !self.capture_suppressed
            && (self.snapshot.recording || self.snapshot.auto_filling);
        unsafe {
            if need_pulse {
                let _ = SetTimer(Some(hwnd), TIMER_ID_PQ_PULSE, 40, None);
            } else {
                let _ = KillTimer(Some(hwnd), TIMER_ID_PQ_PULSE);
            }
        }
    }

    /// 供主循环 tick 或 `WM_TIMER` 节流推进录制/连填脉冲动画（~25fps）。
    pub fn tick_pulse(&mut self, now_ms: u64) -> bool {
        if !self.visible
            || self.capture_suppressed
            || !(self.snapshot.recording || self.snapshot.auto_filling)
        {
            return false;
        }
        if now_ms.saturating_sub(self.last_pulse_ms) < 36 {
            return false;
        }
        self.last_pulse_ms = now_ms;
        self.pulse_phase = (self.pulse_phase + 0.24) % std::f32::consts::TAU;
        let _ = self.render_queue();
        true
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
        let hide_assist = crate::capture_visibility::should_exclude_from_capture(
            crate::capture_visibility::OverlayCaptureVisibilityCategory::CaptureAndAssist,
        );
        let hwnd = crate::dcomp_surface::ensure_dcomp_popup_window(
            &mut self.hwnd_raw,
            CLASS_PASTE_QUEUE_OVERLAY,
            "Tools3000 Paste Queue",
            Some(paste_queue_wnd_proc),
            IDC_ARROW,
            rect,
            false,
            true,
            hide_assist,
            0,
        )?;
        crate::capture_visibility::apply_category_display_affinity(
            hwnd,
            crate::capture_visibility::OverlayCaptureVisibilityCategory::CaptureAndAssist,
        );
        let snap = OverlayThemeHub::global().snapshot();
        let bq = make_backdrop_query(rect, &snap);
        let scale = overlay_effective_scale(Some(hwnd));
        self.dpi_scale = scale;
        let model = self.to_scene_model(scale);
        let extras = PasteQueueRenderExtras {
            pressed_button: self.pressed_button,
            loop_mode: self.loop_mode,
            display_config: self.display_config.clone(),
        };
        let corner = model.layout.corner_radius.round() as i32;
        crate::dcomp_surface::present_dcomp_or_layered_glass_window(
            crate::dcomp_surface::OverlaySurfaceTier::StaticSurface,
            "paste_queue_overlay",
            hwnd,
            rect,
            corner.max(10),
            248,
            true,
            Some(true),
            Some(&bq),
            |gfx, rt, palette, style, bg_ctx| {
                let w = rect.width().max(1) as f32;
                let h = rect.height().max(1) as f32;
                render_paste_queue_scene_ext_d2d(
                    gfx, rt, w, h, &model, &extras, palette, style, bg_ctx,
                );
            },
        )
    }

    pub fn hit_test(&self, x: f32, y: f32) -> PasteQueueButtonId {
        self.hit_test_with_slop(x, y, 4.0)
    }

    pub fn hit_test_with_slop(&self, x: f32, y: f32, pad_px: f32) -> PasteQueueButtonId {
        let Some(ref layout) = self.layout else {
            return PasteQueueButtonId::None;
        };
        let i18n = OverlayI18n::global();
        let hx = if i18n.is_rtl() {
            (self.rect.width().max(1) as f32) - x
        } else {
            x
        };
        PasteQueueOverlay::hit_test_button(layout, hx, y, pad_px)
    }

    pub fn hide(&mut self) {
        self.dragging = false;
        self.hovered_button = PasteQueueButtonId::None;
        self.pressed_button = PasteQueueButtonId::None;
        if self.hwnd_raw != 0 {
            unsafe {
                let _ = KillTimer(Some(HWND(self.hwnd_raw as *mut c_void)), TIMER_ID_PQ_PULSE);
            }
        }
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
        let scale = overlay_effective_scale_for_point((
            work_area.left + work_area.width() / 2,
            work_area.bottom - 40,
        ));
        let font_px = overlay_dpi_scaled_font_px(ShortcutHintMetrics::BASE_LABEL_FONT, scale);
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
        let center = (
            selection.left + selection.width() / 2,
            selection.top + selection.height() / 2,
        );
        let work = query_monitor_work_area_at_point(center);
        let scale = overlay_effective_scale_for_point(center).clamp(0.75, 4.0);
        if let Some(geo) = QuickRegionMarqueeOverlay::compute_marquee_geometry(
            selection,
            work,
            work,
            (workflow_label.chars().count() as f32) * 14.0 * scale,
            scale,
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
        let hwnd = crate::dcomp_surface::ensure_dcomp_popup_window(
            &mut self.hwnd_raw,
            CLASS_MARQUEE_OVERLAY,
            "Tools3000 Quick Marquee",
            Some(passive_toast_wnd_proc),
            IDC_ARROW,
            rect,
            true,
            true,
            false,
            0,
        )?;
        let sel = self.marquee_rect;
        let lbl = self.workflow_label.clone();
        let scale = overlay_effective_scale_for_point((
            sel.left + sel.width() / 2,
            sel.top + sel.height() / 2,
        ))
        .clamp(0.75, 4.0);
        let font_px = overlay_dpi_scaled_font_px(12.0, scale);
        crate::dcomp_surface::present_dcomp_or_layered_d2d_window(
            crate::dcomp_surface::OverlaySurfaceTier::StaticSurface,
            "quick_region_marquee",
            hwnd,
            rect,
            (6.0 * scale).round() as i32,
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
                    let rr = rounded_rect(
                        rect_f(lx + 1.0, ty + 1.0, rx - 1.0, by - 1.0),
                        6.0 * scale,
                    );
                    unsafe {
                        rt.FillRoundedRectangle(&rr, &fill);
                        rt.DrawRoundedRectangle(&rr, &br, (2.0 * scale).max(1.5), None);
                    }
                }
                if !lbl.is_empty() {
                    draw_themed_text_d2d(
                        gfx,
                        rt,
                        &lbl,
                        RectF::new(
                            lx + 6.0 * scale,
                            (by + 2.0 * scale).min(rect.height() as f32 - 22.0 * scale),
                            rx,
                            rect.height() as f32,
                        ),
                        palette.primary_text,
                        font_px,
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
    match msg {
        WM_NCHITTEST => LRESULT(HTTRANSPARENT as isize),
        WM_MOUSEACTIVATE => LRESULT(MA_NOACTIVATE as isize),
        WM_SYSCOMMAND => {
            let cmd = (wparam.0 as u32) & 0xFFF0;
            if cmd == SC_KEYMENU || cmd == SC_CONTEXTHELP {
                return LRESULT(0);
            }
            unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) }
        }
        WM_HELP => LRESULT(1),
        WM_CLOSE => {
            let raw = hwnd.0 as usize;
            if let Ok(mut g) = global_toast_overlay().try_lock()
                && g.hwnd_raw == raw
            {
                g.dismiss_now();
            }
            if let Ok(mut g) = global_quick_region_marquee().try_lock()
                && g.hwnd_raw == raw
            {
                g.hide();
            }
            if let Ok(mut g) = global_shortcut_hint_overlay().try_lock()
                && g.hwnd_raw == raw
            {
                g.hide();
            }
            unsafe {
                let _ = windows::Win32::UI::WindowsAndMessaging::ShowWindow(
                    hwnd,
                    windows::Win32::UI::WindowsAndMessaging::SW_HIDE,
                );
            }
            LRESULT(0)
        }
        _ => unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) },
    }
}

unsafe extern "system" fn paste_queue_wnd_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    match msg {
        // TQ-04: 绝对防抢焦红线，点击按钮或拖拽胶囊绝不夺走目标表单输入框光标
        WM_MOUSEACTIVATE => LRESULT(MA_NOACTIVATE as isize),
        WM_SYSCOMMAND => {
            let cmd = (wparam.0 as u32) & 0xFFF0;
            if cmd == SC_KEYMENU || cmd == SC_CONTEXTHELP {
                return LRESULT(0);
            }
            unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) }
        }
        WM_MENUCHAR => LRESULT(((MNC_CLOSE as usize) << 16) as isize),
        WM_HELP => LRESULT(1),
        WM_TIMER if wparam.0 == TIMER_ID_PQ_PULSE => {
            if let Ok(mut g) = global_paste_queue_overlay().lock() {
                let _ = g.tick_pulse(now_epoch_ms());
            }
            LRESULT(0)
        }
        WM_SETCURSOR => {
            let mut cursor_kind = NativeCursorKind::Arrow;
            let mut pt = POINT::default();
            if unsafe { GetCursorPos(&mut pt).is_ok() && ScreenToClient(hwnd, &mut pt).as_bool() }
                && let Ok(g) = global_paste_queue_overlay().try_lock()
            {
                if g.dragging {
                    cursor_kind = NativeCursorKind::Grabbing;
                } else {
                    let hit = g.hit_test(pt.x as f32, pt.y as f32);
                    if hit != PasteQueueButtonId::None
                        && PasteQueueOverlay::is_button_interactive(&g.snapshot, hit)
                    {
                        cursor_kind = NativeCursorKind::Hand;
                    } else if hit != PasteQueueButtonId::None && hit != PasteQueueButtonId::Badge {
                        // P0-PQ-2: 禁用态按钮显标准箭头，绝不误显拖动手势
                        cursor_kind = NativeCursorKind::Arrow;
                    } else if let Some(ref lay) = g.layout {
                        let container = RectF::new(
                            0.0,
                            0.0,
                            g.rect.width().max(1) as f32,
                            g.rect.height().max(1) as f32,
                        );
                        let c =
                            rtl_rect(container, lay.capsule_rect, OverlayI18n::global().is_rtl());
                        let fx = pt.x as f32;
                        let fy = pt.y as f32;
                        if fx >= c.left && fx <= c.right && fy >= c.top && fy <= c.bottom {
                            cursor_kind = NativeCursorKind::Grab;
                        }
                    }
                }
            }
            apply_native_cursor(hwnd, cursor_kind);
            LRESULT(1)
        }
        WM_MOUSEMOVE => {
            unsafe {
                let mut tme = TRACKMOUSEEVENT {
                    cbSize: size_of::<TRACKMOUSEEVENT>() as u32,
                    dwFlags: TME_LEAVE,
                    hwndTrack: hwnd,
                    dwHoverTime: 0,
                };
                let _ = TrackMouseEvent(&mut tme);
            }
            let x = (lparam.0 & 0xFFFF) as i16 as f32;
            let y = ((lparam.0 >> 16) & 0xFFFF) as i16 as f32;
            let mut cursor = POINT::default();
            let _ = unsafe { GetCursorPos(&mut cursor) };
            let mut moved_rect: Option<RectI> = None;
            let mut end_stale_drag = false;
            if let Ok(mut g) = global_paste_queue_overlay().lock() {
                if g.dragging {
                    // P0-PQ-1: 物理左键已松开时兜底收尾防粘连
                    if unsafe { (GetAsyncKeyState(VK_LBUTTON.0 as i32) as u16 & 0x8000) == 0 } {
                        g.dragging = false;
                        end_stale_drag = true;
                    } else {
                        let dx = cursor.x - g.drag_start_cursor.0;
                        let dy = cursor.y - g.drag_start_cursor.1;
                        let raw = RectI::from_xywh(
                            g.drag_start_rect.left + dx,
                            g.drag_start_rect.top + dy,
                            g.drag_start_rect.width(),
                            g.drag_start_rect.height(),
                        );
                        g.rect = raw;
                        g.user_positioned = true;
                        moved_rect = Some(raw);
                    }
                } else {
                    let hit = if g.pressed_button != PasteQueueButtonId::None {
                        let slop_hit = g.hit_test_with_slop(x, y, 6.0);
                        if slop_hit == g.pressed_button {
                            g.pressed_button
                        } else {
                            PasteQueueButtonId::None
                        }
                    } else {
                        g.hit_test(x, y)
                    };
                    if hit != g.hovered_button {
                        g.hovered_button = hit;
                        let _ = g.render_queue();
                    }
                }
            }
            if end_stale_drag {
                if unsafe { GetCapture() } == hwnd {
                    let _ = unsafe { ReleaseCapture() };
                }
                if let Ok(mut g) = global_paste_queue_overlay().lock()
                    && g.visible
                {
                    g.refresh_placement_and_dpi();
                    let _ = g.render_queue();
                }
            } else if let Some(r) = moved_rect {
                unsafe {
                    let _ = SetWindowPos(
                        hwnd,
                        Some(HWND_TOPMOST),
                        r.left,
                        r.top,
                        0,
                        0,
                        SWP_NOSIZE | SWP_NOACTIVATE | SWP_NOOWNERZORDER,
                    );
                }
            }
            LRESULT(0)
        }
        WM_MOUSELEAVE => {
            if let Ok(mut g) = global_paste_queue_overlay().lock()
                && !g.dragging
                && g.pressed_button == PasteQueueButtonId::None
                && g.hovered_button != PasteQueueButtonId::None
            {
                g.hovered_button = PasteQueueButtonId::None;
                if g.visible {
                    let _ = g.render_queue();
                }
            }
            LRESULT(0)
        }
        WM_LBUTTONDOWN => {
            let x = (lparam.0 & 0xFFFF) as i16 as f32;
            let y = ((lparam.0 >> 16) & 0xFFFF) as i16 as f32;
            let mut cursor = POINT::default();
            let _ = unsafe { GetCursorPos(&mut cursor) };
            let mut want_button_capture = false;
            let mut start_drag_pump = false;
            {
                if let Ok(mut g) = global_paste_queue_overlay().lock() {
                    let hit = g.hit_test(x, y);
                    if hit != PasteQueueButtonId::None
                        && PasteQueueOverlay::is_button_interactive(&g.snapshot, hit)
                    {
                        g.pressed_button = hit;
                        g.hovered_button = hit;
                        want_button_capture = true;
                        let _ = g.render_queue();
                    } else if hit == PasteQueueButtonId::None || hit == PasteQueueButtonId::Badge {
                        // P0-PQ-1: 仅空白胶囊区或非交互态徽章允许拖拽；点中禁用按钮绝不触发误拖
                        g.dragging = true;
                        g.pressed_button = PasteQueueButtonId::None;
                        g.drag_start_cursor = (cursor.x, cursor.y);
                        g.drag_start_rect = g.rect;
                        start_drag_pump = true;
                    }
                }
            }
            if want_button_capture {
                unsafe {
                    SetCapture(hwnd);
                }
            } else if start_drag_pump {
                unsafe {
                    SetCapture(hwnd);
                }
                apply_native_cursor(hwnd, NativeCursorKind::Grabbing);
                // P0-PQ-1: 针对 WS_EX_NOACTIVATE 非前景胶囊的原生可靠拖拽泵（1:1 对齐 main:1105-1164）：
                // 循环期间绝不持有 global_paste_queue_overlay() 锁，杜绝 DispatchMessageW/ReleaseCapture 重入死锁。
                if !cfg!(test) {
                    let mut drag_msg = MSG::default();
                    while unsafe { IsWindow(Some(hwnd)).as_bool() } {
                        let still_dragging = global_paste_queue_overlay()
                            .lock()
                            .map(|g| g.dragging)
                            .unwrap_or(false);
                        if !still_dragging {
                            break;
                        }
                        if unsafe { (GetAsyncKeyState(VK_LBUTTON.0 as i32) as u16 & 0x8000) == 0 } {
                            break;
                        }
                        apply_native_cursor(hwnd, NativeCursorKind::Grabbing);
                        let mut stop_loop = false;
                        while unsafe {
                            PeekMessageW(&mut drag_msg, None, 0, 0, PM_REMOVE).as_bool()
                        } {
                            if drag_msg.message == WM_QUIT {
                                unsafe { PostQuitMessage(drag_msg.wParam.0 as i32) };
                                stop_loop = true;
                                break;
                            }
                            if drag_msg.message == WM_LBUTTONUP
                                || (drag_msg.message == WM_KEYDOWN
                                    && drag_msg.wParam.0 as u16 == VK_ESCAPE.0)
                            {
                                stop_loop = true;
                                break;
                            }
                            unsafe {
                                let _ = TranslateMessage(&drag_msg);
                                DispatchMessageW(&drag_msg);
                            }
                        }
                        if stop_loop || !unsafe { IsWindow(Some(hwnd)).as_bool() } {
                            break;
                        }
                        let mut cur = POINT::default();
                        if unsafe { GetCursorPos(&mut cur).is_ok() } {
                            let mut moved: Option<RectI> = None;
                            if let Ok(mut g) = global_paste_queue_overlay().lock()
                                && g.dragging
                            {
                                let nx = g.drag_start_rect.left + (cur.x - g.drag_start_cursor.0);
                                let ny = g.drag_start_rect.top + (cur.y - g.drag_start_cursor.1);
                                let raw = RectI::from_xywh(
                                    nx,
                                    ny,
                                    g.drag_start_rect.width(),
                                    g.drag_start_rect.height(),
                                );
                                if raw != g.rect {
                                    g.rect = raw;
                                    g.user_positioned = true;
                                    moved = Some(raw);
                                }
                            }
                            if let Some(r) = moved {
                                unsafe {
                                    let _ = SetWindowPos(
                                        hwnd,
                                        Some(HWND_TOPMOST),
                                        r.left,
                                        r.top,
                                        0,
                                        0,
                                        SWP_NOSIZE | SWP_NOACTIVATE | SWP_NOOWNERZORDER,
                                    );
                                }
                            }
                        }
                        unsafe {
                            let _ = MsgWaitForMultipleObjectsEx(
                                None,
                                8,
                                QS_ALLINPUT,
                                MWMO_INPUTAVAILABLE,
                            );
                        }
                    }
                    if unsafe { GetCapture() } == hwnd {
                        let _ = unsafe { ReleaseCapture() };
                    }
                    if let Ok(mut g) = global_paste_queue_overlay().lock() {
                        g.dragging = false;
                        if g.visible {
                            g.refresh_placement_and_dpi();
                            let _ = g.render_queue();
                        }
                    }
                }
            }
            LRESULT(0)
        }
        WM_LBUTTONUP => {
            let x = (lparam.0 & 0xFFFF) as i16 as f32;
            let y = ((lparam.0 >> 16) & 0xFFFF) as i16 as f32;
            let mut click_payload: Option<serde_json::Value> = None;
            let mut need_release = false;
            let mut was_dragging = false;
            {
                if let Ok(mut g) = global_paste_queue_overlay().lock() {
                    if g.dragging {
                        g.dragging = false;
                        was_dragging = true;
                        need_release = true;
                    } else if g.pressed_button != PasteQueueButtonId::None {
                        let pressed = g.pressed_button;
                        g.pressed_button = PasteQueueButtonId::None;
                        need_release = true;
                        let verified = g.hit_test_with_slop(x, y, 6.0);
                        g.hovered_button = g.hit_test(x, y);
                        if verified == pressed
                            && PasteQueueOverlay::is_button_interactive(&g.snapshot, pressed)
                        {
                            click_payload = Some(
                                PasteQueueHostOverlay::build_button_click_payload_for_snapshot(
                                    pressed,
                                    &g.snapshot,
                                ),
                            );
                            if pressed == PasteQueueButtonId::Close {
                                g.hide();
                            } else if g.visible {
                                let _ = g.render_queue();
                            }
                        } else if g.visible {
                            let _ = g.render_queue();
                        }
                    }
                }
            }
            if need_release && unsafe { GetCapture() } == hwnd {
                let _ = unsafe { ReleaseCapture() };
            }
            if was_dragging
                && let Ok(mut g) = global_paste_queue_overlay().lock()
                && g.visible
            {
                g.refresh_placement_and_dpi();
                let _ = g.render_queue();
            }
            if let Some(payload) = click_payload
                && OverlayIpcClient::global().has_pipe_session()
            {
                let _ = OverlayIpcClient::global().notify_host("pasteQueue.buttonClick", payload);
            }
            LRESULT(0)
        }
        WM_CAPTURECHANGED | WM_CANCELMODE => {
            if let Ok(mut g) = global_paste_queue_overlay().try_lock() {
                let changed = g.dragging || g.pressed_button != PasteQueueButtonId::None;
                g.dragging = false;
                g.pressed_button = PasteQueueButtonId::None;
                if changed && g.visible {
                    let _ = g.render_queue();
                }
            }
            if msg == WM_CANCELMODE && unsafe { GetCapture() } == hwnd {
                let _ = unsafe { ReleaseCapture() };
            }
            LRESULT(0)
        }
        WM_DPICHANGED | WM_DISPLAYCHANGE => {
            if let Ok(mut g) = global_paste_queue_overlay().try_lock()
                && g.visible
            {
                g.refresh_placement_and_dpi();
                let _ = g.render_queue();
            }
            LRESULT(0)
        }
        WM_KEYDOWN if wparam.0 as u16 == VK_ESCAPE.0 => {
            let esc_payload = global_paste_queue_overlay().lock().ok().map(|mut g| {
                let payload = PasteQueueHostOverlay::build_escape_action_payload(&g.snapshot);
                if !g.snapshot.auto_filling {
                    g.hide();
                }
                payload
            });
            if let Some(payload) = esc_payload
                && OverlayIpcClient::global().has_pipe_session()
            {
                let _ = OverlayIpcClient::global().notify_host("pasteQueue.buttonClick", payload);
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

        // TQ-02 防回退：tick_at 必须推进淡入动画并把实际提交 alpha 推至 255
        let t0 = now_epoch_ms();
        assert!(toast.tick_at(t0 + 220));
        assert_eq!(toast.last_rendered_alpha(), 255);
        assert!((toast.opacity() - 1.0).abs() < 0.01);

        // TQ-06 防回退：截图活跃期自动避让不弹 Toast
        toast.set_capture_active(true);
        assert!(!toast.show("[INFO] 截图期应静默", RectI::new(0, 0, 1920, 1040)));
        toast.set_capture_active(false);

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
    fn paste_queue_button_payload_handles_clear_and_stop_auto_fill() {
        let idle_snap = PasteQueueSnapshot {
            active: true,
            total_count: 3,
            ..Default::default()
        };
        let autofill_snap = PasteQueueSnapshot {
            active: true,
            auto_filling: true,
            total_count: 3,
            ..Default::default()
        };

        let next = PasteQueueHostOverlay::build_button_click_payload_for_snapshot(
            PasteQueueButtonId::PasteNext,
            &idle_snap,
        );
        assert_eq!(next["action"], "next");

        let toggle = PasteQueueHostOverlay::build_button_click_payload_for_snapshot(
            PasteQueueButtonId::Badge,
            &idle_snap,
        );
        assert_eq!(toggle["action"], "toggle");

        // TQ-03 防回退：AutoFillTab 在空闲态发 auto_fill，在连填运行态发 stop_auto_fill
        let start_af = PasteQueueHostOverlay::build_button_click_payload_for_snapshot(
            PasteQueueButtonId::AutoFillTab,
            &idle_snap,
        );
        assert_eq!(start_af["action"], "auto_fill");
        let stop_af = PasteQueueHostOverlay::build_button_click_payload_for_snapshot(
            PasteQueueButtonId::AutoFillTab,
            &autofill_snap,
        );
        assert_eq!(stop_af["action"], "stop_auto_fill");

        let skip = PasteQueueHostOverlay::build_button_click_payload_for_snapshot(
            PasteQueueButtonId::Skip,
            &idle_snap,
        );
        assert_eq!(skip["action"], "skip");

        // TQ-03 防回退：Close 按钮必须发送 clear 清空后台队列防继续劫持 Ctrl+V
        let close = PasteQueueHostOverlay::build_button_click_payload_for_snapshot(
            PasteQueueButtonId::Close,
            &idle_snap,
        );
        assert_eq!(close["action"], "clear");

        // P1-PQ-1 防回退：Esc 在连填中发 stop_auto_fill，非连填中发 clear
        assert_eq!(
            PasteQueueHostOverlay::build_escape_action_payload(&autofill_snap)["action"],
            "stop_auto_fill"
        );
        assert_eq!(
            PasteQueueHostOverlay::build_escape_action_payload(&idle_snap)["action"],
            "clear"
        );

        // P1-PQ-1 防回退：主行直显下一条预览，悬停 AutoFillTab 提示 Tab 连续自动填表（绝不写死 Shift+Tab）
        let i18n = OverlayI18n::global();
        let mut cfg = PasteQueueDisplayConfig::default();
        cfg.apply_payload_overrides(&serde_json::json!({
            "pasteHotkey": "Ctrl+Alt+V",
            "hijackCtrlV": false
        }));
        assert_eq!(cfg.paste_hotkey, "Ctrl+Alt+V");
        assert!(!cfg.hijack_ctrl_v);
        let preview_snap = PasteQueueSnapshot {
            active: true,
            total_count: 2,
            next_preview_text: "hello@example.com".to_string(),
            ..Default::default()
        };
        let (title, sub_af) =
            build_paste_queue_lines(&preview_snap, PasteQueueButtonId::AutoFillTab, &cfg, i18n);
        assert_eq!(title, "hello@example.com");
        assert!(sub_af.contains("Tab"));
        assert!(!sub_af.contains("Shift+Tab"));
        let (_, sub_idle) =
            build_paste_queue_lines(&preview_snap, PasteQueueButtonId::None, &cfg, i18n);
        assert!(sub_idle.contains("Ctrl+Alt+V"));

        // TQ-04 防回退：WM_MOUSEACTIVATE 必须返回 MA_NOACTIVATE
        let ma = unsafe {
            paste_queue_wnd_proc(HWND::default(), WM_MOUSEACTIVATE, WPARAM(0), LPARAM(0))
        };
        assert_eq!(ma.0, MA_NOACTIVATE as isize);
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
                auto_filling: true,
                current_index: 1,
                total_count: 5,
                next_preview_text: "SELECT * FROM items".to_string(),
            },
            layout: PasteQueueOverlay::compute_layout_metrics(1.0, 1.0, 1920),
            hovered_button: PasteQueueButtonId::AutoFillTab,
            pulse_phase: 0.5,
            scale: 1.0,
        };
        let img2 = render_d2d_offscreen_premul(
            &gfx,
            pq_model.layout.window_width as u32,
            pq_model.layout.window_height as u32,
            |rt| {
                render_paste_queue_scene_ext_d2d(
                    &gfx,
                    rt,
                    pq_model.layout.window_width as f32,
                    pq_model.layout.window_height as f32,
                    &pq_model,
                    &PasteQueueRenderExtras {
                        pressed_button: PasteQueueButtonId::None,
                        loop_mode: true,
                        ..Default::default()
                    },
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
            "note": "验收备注",
            "sourceApp": "SnippingTool.exe"
        });
        let img_item = ClipboardHoverPreviewItem::from_json(&img_json);
        assert_eq!(img_item.kind, HoverPreviewKind::Image);
        assert_eq!(img_item.image_path.as_deref(), Some("shot_v3.png"));
        assert_eq!((img_item.image_width, img_item.image_height), (1280, 720));
        assert_eq!(img_item.note, "验收备注");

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

        // CH-01 (#567)：仅宿主弹窗矩形保活，穿透预览窗 self.rect 绝不豁免
        let win = ClipboardHoverPreviewWindow {
            visible: true,
            rect: RectI::new(100, 100, 468, 300),
            anchor_popup_rect: RectI::new(480, 100, 900, 600),
            ..Default::default()
        };
        assert!(win.should_watchdog_auto_hide(200, 200));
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

    #[test]
    fn toast_d2d_preserves_nonzero_dcomp_atlas_offset() {
        use windows::Win32::Graphics::Direct2D::Common::{
            D2D1_ALPHA_MODE_PREMULTIPLIED, D2D1_PIXEL_FORMAT,
        };
        use windows::Win32::Graphics::Direct2D::{
            D2D1_ANTIALIAS_MODE_ALIASED, D2D1_RENDER_TARGET_PROPERTIES,
            D2D1_RENDER_TARGET_TYPE_DEFAULT, D2D1_RENDER_TARGET_USAGE_NONE,
        };
        use windows::Win32::Graphics::Dxgi::Common::DXGI_FORMAT_B8G8R8A8_UNORM;
        use windows::Win32::Graphics::Imaging::{
            CLSID_WICImagingFactory, GUID_WICPixelFormat32bppPBGRA, IWICImagingFactory,
            WICBitmapCacheOnDemand,
        };
        use windows::Win32::System::Com::{
            CLSCTX_INPROC_SERVER, COINIT_APARTMENTTHREADED, CoCreateInstance, CoInitializeEx,
        };
        use windows::core::Interface;

        let gfx = SharedGraphics::new().expect("SharedGraphics::new");
        let palette = OverlayThemeHub::global().current_palette();
        let style = OverlayThemeHub::global().current_floating_style();
        let (cw, ch) = (520u32, 260u32);
        let (ox, oy) = (96u32, 72u32);
        let atlas_xf = Matrix3x2::translation(ox as f32, oy as f32);
        let model = ToastSceneModel {
            message: "[OK] DComp Atlas Offset Check".to_string(),
            tone: ToastTone::Info,
            opacity: 1.0,
            scale: 1.0,
        };

        unsafe {
            let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
            let wic: IWICImagingFactory =
                CoCreateInstance(&CLSID_WICImagingFactory, None, CLSCTX_INPROC_SERVER)
                    .expect("IWICImagingFactory");
            let bmp = wic
                .CreateBitmap(cw, ch, &GUID_WICPixelFormat32bppPBGRA, WICBitmapCacheOnDemand)
                .expect("CreateBitmap");
            let rt_props = D2D1_RENDER_TARGET_PROPERTIES {
                r#type: D2D1_RENDER_TARGET_TYPE_DEFAULT,
                pixelFormat: D2D1_PIXEL_FORMAT {
                    format: DXGI_FORMAT_B8G8R8A8_UNORM,
                    alphaMode: D2D1_ALPHA_MODE_PREMULTIPLIED,
                },
                dpiX: 96.0,
                dpiY: 96.0,
                usage: D2D1_RENDER_TARGET_USAGE_NONE,
                minLevel: Default::default(),
            };
            let wic_rt = gfx
                .d2d_factory
                .CreateWicBitmapRenderTarget(&bmp, &rt_props)
                .expect("CreateWicBitmapRenderTarget");
            let rt: ID2D1RenderTarget = wic_rt.cast().expect("cast RT");
            rt.BeginDraw();
            rt.SetTransform(&atlas_xf);
            rt.PushAxisAlignedClip(
                &crate::render::d2d::rect_f(0.0, 0.0, 320.0, 76.0),
                D2D1_ANTIALIAS_MODE_ALIASED,
            );
            render_toast_scene_with_anim_d2d(
                &gfx, &rt, 320.0, 76.0, &model, 0.98, &palette, style, None,
            );
            let mut after = Matrix3x2::default();
            rt.GetTransform(&mut after);
            rt.PopAxisAlignedClip();
            rt.EndDraw(None, None).expect("EndDraw");
            assert!((after.m31 - ox as f32).abs() < 0.01);
            assert!((after.m32 - oy as f32).abs() < 0.01);

            let mut buf = vec![0u8; (cw * ch * 4) as usize];
            bmp.CopyPixels(std::ptr::null(), cw * 4, &mut buf)
                .expect("CopyPixels");
            let slot_px: usize = (oy..oy + 76)
                .flat_map(|y| (ox..ox + 320).map(move |x| (x, y)))
                .filter(|&(x, y)| buf[((y * cw + x) * 4 + 3) as usize] > 8)
                .count();
            let orig_px: usize = (0..64)
                .flat_map(|y| (0..88).map(move |x| (x, y)))
                .filter(|&(x, y)| buf[((y * cw + x) * 4 + 3) as usize] > 8)
                .count();
            assert!(slot_px > 2000, "Toast 必须在非零 DComp 图集槽位内渲染, actual={slot_px}");
            assert_eq!(orig_px, 0, "Toast 严禁抹除图集偏移向 (0,0) 泄漏绘制");
        }
    }

    #[test]
    fn toast_dismiss_now_prevents_tick_from_reviving_window() {
        let _ui_guard = crate::native_win::lock_test_ui();
        let mut toast = ToastHostOverlay::default();
        let prev_cap = toast.capture_suppressed;
        toast.capture_suppressed = false;
        assert!(toast.show("[OK] ResetBarrier Check", RectI::new(0, 0, 1920, 1080)));
        toast.dismiss_now();
        assert!(
            !toast.tick_at(now_epoch_ms().saturating_add(16)),
            "WM_CLOSE / dismiss_now 后 tick_at 必须返回 false，严禁复活重绘"
        );
        toast.capture_suppressed = prev_cap;
        crate::native_win::destroy_native_window("toast_overlay", &mut toast.hwnd_raw);
    }
}

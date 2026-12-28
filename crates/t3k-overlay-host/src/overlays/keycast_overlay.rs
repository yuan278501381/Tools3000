//! 3D 立体键帽按键回显浮窗 (`overlays/keycast_overlay.rs` — `Tools3000_KeycastOverlay`)。
//!
//! 1:1 复刻原 C++ `KeycastOverlay.cpp` + `KeycastStyle.h`：
//! - **严格 Channel 1 vs Channel 2 分工**：
//!   - Channel 1 (`keycast.pushKey`) 负责过滤与带前台进程名的组合键；
//!   - Channel 2 (`consume_stream_and_update`) **绝不重复推入键盘按键**（根治 `x2` 双倍计数），
//!     仅消费鼠标左/右/中键点击波纹与滚轮提示，且消费前（无论 `visible` 真假）强制核验
//!     `CoherenceBlockReader` Bit 13 (`SENSITIVE_PASSWORD_FIELD`) 与 `evaluate_privacy_mute`；
//! - **3D 立体斜角键帽胶囊**：修饰键 vs 主键双色立体分型、底部键帽裙边阴影 (3D Skirt)、
//!   顶部镜面内高光棱线、四窗格 Windows 矢量徽标、弹性缩放入场 (`scale`)、`×N` 连击徽章、
//!   平滑上推淡出历史行、鼠标准星同心波纹与滚轮矢量箭头提示；
//! - **全域 5 档材质 & 无障碍对齐**：支持 `Solid`/`Warm`/`Mica`/`MicaAlt`/`Acrylic`、
//!   深浅主题、主题强调色、WCAG AAA (`>= 7.0:1`) 高对比度、多屏混合 High-DPI 与 `ar-SA` RTL 镜像；
//! - **非激活零穿透窗体**：`WS_EX_NOACTIVATE | WS_EX_TOOLWINDOW | WS_EX_TOPMOST | WS_EX_TRANSPARENT`。

use std::sync::{Mutex, OnceLock};

use t3k_graphics::{
    ColorF, FloatingOverlayStyle, GlassBackdropContext, PointF, RectF, RectI, ThemePalette,
    VectorIconId,
};
use t3k_ipc::InputStreamEventKind;
use t3k_ipc::shm_ring::InputStreamSlot;
use t3k_keycast::{
    KeycastAnchor, KeycastCapsuleMetrics, KeycastForegroundContext, KeycastHorizontalAlign,
    KeycastItem, KeycastKeyEvent, KeycastRect, KeycastRow, KeycastSettings, KeycastStateMachine,
    KeycastStyleTokens, KeycastVerticalAlign, PrivacyMuteDecision, PushKeyOutcome, RgbaColor,
    compute_capsule_metrics, compute_overlay_placement, evaluate_privacy_mute,
    format_display_label, format_repeat_badge, is_function_key_token, is_modifier_token,
    resolve_style_tokens,
};
use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, WPARAM};
use windows::Win32::Graphics::Direct2D::Common::{
    D2D1_FIGURE_BEGIN_FILLED, D2D1_FIGURE_END_CLOSED, D2D1_GRADIENT_STOP,
};
use windows::Win32::Graphics::Direct2D::{
    D2D1_EXTEND_MODE_CLAMP, D2D1_GAMMA_2_2, D2D1_LINEAR_GRADIENT_BRUSH_PROPERTIES, ID2D1Brush,
    ID2D1PathGeometry, ID2D1RenderTarget,
};
use windows::Win32::UI::WindowsAndMessaging::{
    DefWindowProcW, HTTRANSPARENT, IDC_ARROW, MA_NOACTIVATE, SW_HIDE, ShowWindow, WM_CLOSE,
    WM_MOUSEACTIVATE, WM_NCHITTEST,
};
use windows::core::Interface;
use windows_numerics::Matrix3x2;

use crate::ipc_client::OverlayIpcClient;
use crate::native_win::{
    ensure_layered_popup_window, hide_native_window, make_backdrop_query, now_epoch_ms,
    present_layered_glass_d2d_window, query_primary_work_area, render_vector_icon_d2d,
};
use crate::overlay_i18n::OverlayI18n;
use crate::overlays::shared_ui::{
    create_solid_brush, draw_badge_pill_d2d, draw_dwrite_text, draw_ellipse,
    draw_glass_capsule_d2d, draw_line, draw_rounded_rect, fill_ellipse, fill_rounded_rect,
    measure_text_width_dip, overlay_effective_scale_for_point, overlay_text_format,
    resolve_wcag_accessible_fg, rtl_x,
};
use crate::render::d2d::{SharedGraphics, TextAlign, TextParaAlign, TextWeight, rect_f, rounded_rect};
use crate::theme_sync::OverlayThemeHub;

pub const CLASS_KEYCAST_OVERLAY: &str = "Tools3000_KeycastOverlay";

/// P1 `SharedInputCoherenceBlock::host_context_bits` Bit 13: 敏感密码窗实时静音位。
pub const CONTEXT_BIT_SENSITIVE_PASSWORD_FIELD: u64 = 1 << 13;

const MOUSE_FEEDBACK_HOLD_MS: u64 = 650;
const MOUSE_FEEDBACK_FADE_MS: u64 = 280;
const STATUS_BANNER_HOLD_MS: u64 = 1200;
const STATUS_BANNER_FADE_MS: u64 = 320;
const MAX_MOUSE_FEEDBACK_ITEMS: usize = 3;

/// 鼠标流反馈事件类型（仅来自 Channel 2 鼠标流）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum KeycastMouseKind {
    LeftClick,
    RightClick,
    MiddleClick,
    ScrollUp,
    ScrollDown,
}

/// 鼠标准星点击波纹与滚轮指示状态。
#[derive(Debug, Clone, PartialEq)]
pub struct KeycastMouseFeedback {
    pub kind: KeycastMouseKind,
    pub screen_x: i32,
    pub screen_y: i32,
    pub start_ms: u64,
    pub pressed: bool,
    pub repeat_count: u32,
    pub ripple_progress: f32,
    pub opacity: f32,
}

/// `recording.keycastToggle` 瞬态开启/关闭提示胶囊（替代伪键 `"Keycast Ready"`）。
#[derive(Debug, Clone, PartialEq)]
pub struct KeycastStatusBanner {
    pub enabled: bool,
    pub text: String,
    pub start_ms: u64,
    pub opacity: f32,
}

/// 按键回显原生浮层宿主 (`Tools3000_KeycastOverlay`)。
pub struct KeycastHostOverlay {
    pub visible: bool,
    pub machine: KeycastStateMachine,
    pub placement_rect: RectI,
    pub dpi_scale: f32,
    pub hwnd_raw: usize,
    pub mouse_events: Vec<KeycastMouseFeedback>,
    pub status_banner: Option<KeycastStatusBanner>,
    pub last_cursor_pt: (i32, i32),
    pub last_work_area: RectI,
    pub is_password_muted: bool,
    pub last_fg_context: KeycastForegroundContext,
}

impl Default for KeycastHostOverlay {
    fn default() -> Self {
        Self {
            visible: false,
            machine: KeycastStateMachine::new(KeycastSettings::default()),
            placement_rect: RectI::new(40, 880, 440, 1020),
            dpi_scale: 1.0,
            hwnd_raw: 0,
            mouse_events: Vec::new(),
            status_banner: None,
            last_cursor_pt: (0, 0),
            last_work_area: RectI::new(0, 0, 1920, 1040),
            is_password_muted: false,
            last_fg_context: KeycastForegroundContext::default(),
        }
    }
}

impl KeycastHostOverlay {
    pub fn last_foreground_context(&self) -> &KeycastForegroundContext {
        &self.last_fg_context
    }
}

#[inline]
fn rgba_to_color_f(c: RgbaColor) -> ColorF {
    ColorF::rgba(c.r, c.g, c.b, c.a)
}

#[inline]
fn is_special_keycap_token(tok: &str) -> bool {
    if is_modifier_token(tok) || is_function_key_token(tok) {
        return true;
    }
    matches!(
        tok,
        "Space"
            | "Up"
            | "Down"
            | "Left"
            | "Right"
            | "Menu"
            | "Sleep"
            | "PlayPause"
            | "Enter"
            | "Tab"
            | "Esc"
    ) || tok.starts_with("Browser")
        || tok.starts_with("Launch")
}

#[inline]
fn arrow_icon_for_token(tok: &str) -> Option<VectorIconId> {
    match tok {
        "Up" => Some(VectorIconId::ActionArrowUp),
        "Down" => Some(VectorIconId::ActionArrowDown),
        "Left" => Some(VectorIconId::ActionArrowLeft),
        "Right" => Some(VectorIconId::ActionArrowRight),
        _ => None,
    }
}

fn format_mouse_feedback_label(kind: KeycastMouseKind, repeat: u32, i18n: &OverlayI18n) -> String {
    let base = match kind {
        KeycastMouseKind::LeftClick => i18n.tr("单击", "Click"),
        KeycastMouseKind::RightClick => i18n.tr("右键", "Right Click"),
        KeycastMouseKind::MiddleClick => i18n.tr("中键", "Middle Click"),
        KeycastMouseKind::ScrollUp => i18n.tr("向上滚动", "Scroll Up"),
        KeycastMouseKind::ScrollDown => i18n.tr("向下滚动", "Scroll Down"),
    };
    if repeat > 1 {
        format!("{base} ×{repeat}")
    } else {
        base
    }
}

fn is_sensitive_password_context(fg: &KeycastForegroundContext, host_context_bits: u64) -> bool {
    (host_context_bits & CONTEXT_BIT_SENSITIVE_PASSWORD_FIELD) != 0
        || fg.uia_is_password
        || (fg.focused_control_style & t3k_keycast::constants::ES_PASSWORD_STYLE) != 0
}

impl KeycastHostOverlay {
    /// Channel 2 消费入口：严格**仅**处理鼠标点击波纹与滚轮提示，绝不重复推入键盘按键（消除 `x2` 双倍计数）；
    /// 消费前无论 `visible` 真假均强制检查 `CoherenceBlockReader` Bit 13 密码隐私静音位。
    pub fn consume_stream_and_update(
        &mut self,
        slots: &[InputStreamSlot],
        fg: &KeycastForegroundContext,
        work_area: RectI,
    ) -> usize {
        let bits = OverlayIpcClient::global().read_host_context_bits();
        self.consume_stream_with_context_bits(slots, fg, work_area, bits, now_epoch_ms())
    }

    /// 可确定性单测的 Channel 2 鼠标流消费核心实现（接收显式 `host_context_bits` 与时间戳）。
    pub fn consume_stream_with_context_bits(
        &mut self,
        slots: &[InputStreamSlot],
        fg: &KeycastForegroundContext,
        work_area: RectI,
        host_context_bits: u64,
        ts_ms: u64,
    ) -> usize {
        let bit13_sensitive = is_sensitive_password_context(fg, host_context_bits);
        let mute = evaluate_privacy_mute(self.machine.settings(), fg, self.machine.is_docked());
        if bit13_sensitive || mute != PrivacyMuteDecision::Allowed {
            self.is_password_muted =
                bit13_sensitive || mute == PrivacyMuteDecision::PasswordFieldFocused;
            if self.is_password_muted || mute == PrivacyMuteDecision::CaptureOverlayVisible {
                self.mouse_events.clear();
                self.machine.clear();
                if self.visible {
                    self.visible = false;
                    hide_native_window("keycast_overlay", self.hwnd_raw);
                }
            }
            return 0;
        }
        self.is_password_muted = false;

        if !self.machine.settings().enabled {
            return 0;
        }

        let mut consumed = 0usize;
        let mut visual_changed = false;
        for &slot in slots {
            match slot.event_kind {
                k if k == InputStreamEventKind::MouseMove as u32 => {
                    self.last_cursor_pt = (slot.x, slot.y);
                }
                k if k == InputStreamEventKind::MouseButtonDown as u32 => {
                    let kind = match slot.vk_or_button {
                        2 => KeycastMouseKind::RightClick,
                        3 => KeycastMouseKind::MiddleClick,
                        _ => KeycastMouseKind::LeftClick,
                    };
                    self.last_cursor_pt = (slot.x, slot.y);
                    self.record_mouse_event_internal(kind, slot.x, slot.y, true, ts_ms);
                    consumed += 1;
                    visual_changed = true;
                }
                k if k == InputStreamEventKind::MouseButtonUp as u32 => {
                    let kind = match slot.vk_or_button {
                        2 => KeycastMouseKind::RightClick,
                        3 => KeycastMouseKind::MiddleClick,
                        _ => KeycastMouseKind::LeftClick,
                    };
                    for ev in &mut self.mouse_events {
                        if ev.kind == kind {
                            ev.pressed = false;
                        }
                    }
                    consumed += 1;
                }
                k if k == InputStreamEventKind::MouseWheel as u32 && slot.delta != 0 => {
                    let kind = if slot.delta > 0 {
                        KeycastMouseKind::ScrollUp
                    } else {
                        KeycastMouseKind::ScrollDown
                    };
                    self.last_cursor_pt = (slot.x, slot.y);
                    self.record_mouse_event_internal(kind, slot.x, slot.y, false, ts_ms);
                    consumed += 1;
                    visual_changed = true;
                }
                // Channel 1 (`keycast.pushKey`) 是唯一键盘事件源，此处严禁消费 KeyDown/KeyUp！
                _ => {}
            }
        }

        if visual_changed {
            self.status_banner = None;
            self.refresh_placement_and_show(work_area, ts_ms);
        }
        consumed
    }

    fn record_mouse_event_internal(
        &mut self,
        kind: KeycastMouseKind,
        x: i32,
        y: i32,
        pressed: bool,
        ts_ms: u64,
    ) {
        if let Some(last) = self.mouse_events.last_mut()
            && last.kind == kind
            && ts_ms.saturating_sub(last.start_ms) <= 450
        {
            last.repeat_count = last.repeat_count.saturating_add(1);
            last.start_ms = ts_ms;
            last.pressed = pressed;
            last.ripple_progress = 0.08;
            last.opacity = 1.0;
            last.screen_x = x;
            last.screen_y = y;
            return;
        }
        self.mouse_events.push(KeycastMouseFeedback {
            kind,
            screen_x: x,
            screen_y: y,
            start_ms: ts_ms,
            pressed,
            repeat_count: 1,
            ripple_progress: 0.05,
            opacity: 1.0,
        });
        while self.mouse_events.len() > MAX_MOUSE_FEEDBACK_ITEMS {
            self.mouse_events.remove(0);
        }
    }

    /// Channel 1 键盘组合键推入入口（由 `keycast.pushKey` 驱动，含 Bit 13 与隐私应用静音保护）。
    pub fn push_key_event(
        &mut self,
        ev: &KeycastKeyEvent,
        ts_ms: u64,
        fg: &KeycastForegroundContext,
        work_area: RectI,
    ) -> bool {
        if !fg.process_name.is_empty() {
            self.last_fg_context = fg.clone();
        }
        let bits = OverlayIpcClient::global().read_host_context_bits();
        if is_sensitive_password_context(fg, bits) {
            self.is_password_muted = true;
            return false;
        }
        let mute = evaluate_privacy_mute(self.machine.settings(), fg, self.machine.is_docked());
        if mute != PrivacyMuteDecision::Allowed {
            self.is_password_muted = mute == PrivacyMuteDecision::PasswordFieldFocused;
            return false;
        }
        self.is_password_muted = false;

        self.sync_dpi_and_viewport(work_area);
        let outcome = self.machine.push_key(ev, ts_ms, fg);
        if !matches!(
            outcome,
            PushKeyOutcome::Muted(_) | PushKeyOutcome::FilteredOut
        ) {
            self.status_banner = None;
            self.refresh_placement_and_show(work_area, ts_ms);
            true
        } else {
            false
        }
    }

    /// 展示短暂渐隐的 Keycast 开启/关闭状态胶囊（用于 `recording.keycastToggle`，替代伪键 `"Keycast Ready"`）。
    pub fn show_status_capsule(&mut self, enabled: bool, work_area: RectI) {
        let i18n = OverlayI18n::global();
        let text = if enabled {
            i18n.tr("按键回显已开启", "Keycast Enabled")
        } else {
            i18n.tr("按键回显已关闭", "Keycast Disabled")
        };
        let mut settings = self.machine.settings().clone();
        settings.enabled = enabled;
        self.machine.update_settings(settings);
        self.status_banner = Some(KeycastStatusBanner {
            enabled,
            text,
            start_ms: now_epoch_ms(),
            opacity: 1.0,
        });
        self.refresh_placement_and_show(work_area, now_epoch_ms());
    }

    pub fn clear_all(&mut self) {
        self.machine.clear();
        self.mouse_events.clear();
        self.status_banner = None;
        if self.visible {
            self.visible = false;
            hide_native_window("keycast_overlay", self.hwnd_raw);
        }
    }

    pub fn tick_fade(&mut self, ts_ms: u64) -> bool {
        let rows_alive = self.machine.tick(ts_ms, 0.016);

        // 步进鼠标点击波纹与滚轮指示淡出
        for ev in &mut self.mouse_events {
            let elapsed = ts_ms.saturating_sub(ev.start_ms);
            ev.ripple_progress = ((elapsed as f32) / 480.0).clamp(0.0, 1.0);
            if elapsed > MOUSE_FEEDBACK_HOLD_MS {
                let over = elapsed - MOUSE_FEEDBACK_HOLD_MS;
                ev.opacity = (1.0 - (over as f32) / (MOUSE_FEEDBACK_FADE_MS as f32)).max(0.0);
            } else {
                ev.opacity = 1.0;
            }
        }
        self.mouse_events.retain(|ev| ev.opacity > 0.02);

        // 步进状态胶囊淡出
        if let Some(ref mut banner) = self.status_banner {
            let elapsed = ts_ms.saturating_sub(banner.start_ms);
            if elapsed > STATUS_BANNER_HOLD_MS {
                let over = elapsed - STATUS_BANNER_HOLD_MS;
                banner.opacity = (1.0 - (over as f32) / (STATUS_BANNER_FADE_MS as f32)).max(0.0);
            }
        }
        if self
            .status_banner
            .as_ref()
            .is_some_and(|b| b.opacity <= 0.02)
        {
            self.status_banner = None;
        }

        let alive = rows_alive || !self.mouse_events.is_empty() || self.status_banner.is_some();
        if alive && self.visible {
            let mut needs_render = !self.mouse_events.is_empty();
            if let Some(ref b) = self.status_banner
                && b.opacity < 0.995
            {
                needs_render = true;
            }
            if !needs_render {
                for r in self.machine.rows() {
                    if r.opacity < 0.995 || r.offset_y.abs() > 0.05 || r.is_exiting {
                        needs_render = true;
                        break;
                    }
                    for it in &r.items {
                        if (it.scale - 1.0).abs() > 0.005
                            || it.opacity < 0.995
                            || it.offset_x.abs() > 0.05
                            || it.offset_y.abs() > 0.05
                            || (it.repeat_count > 1 && it.badge_width_progress < 0.995)
                        {
                            needs_render = true;
                            break;
                        }
                    }
                    if needs_render {
                        break;
                    }
                }
            }
            if needs_render {
                let _ = self.render_keycast_window();
            }
        } else if !alive && self.visible {
            self.visible = false;
            hide_native_window("keycast_overlay", self.hwnd_raw);
        }
        alive
    }

    pub fn current_style_tokens(&self) -> KeycastStyleTokens {
        let snap = OverlayThemeHub::global().snapshot();
        resolve_style_tokens(
            self.machine.settings(),
            &snap.accent_id,
            snap.capabilities.high_contrast,
            !snap.effective_dark,
        )
    }

    fn sync_dpi_and_viewport(&mut self, work_area: RectI) {
        let effective_wa = if work_area.is_valid() {
            work_area
        } else {
            query_primary_work_area()
        };
        self.last_work_area = effective_wa;
        let cx = effective_wa.left + effective_wa.width() / 2;
        let cy = effective_wa.top + effective_wa.height() / 2;
        let scale = overlay_effective_scale_for_point((cx, cy)).clamp(1.0, 4.0);
        self.dpi_scale = scale;

        let metrics = compute_capsule_metrics(self.machine.settings().font_size, scale);
        let placed = compute_overlay_placement(
            KeycastRect::new(
                effective_wa.left,
                effective_wa.top,
                effective_wa.right,
                effective_wa.bottom,
            ),
            scale,
            self.machine.settings().font_size,
            &self.machine.settings().position,
            self.machine.settings().offset_x,
            self.machine.settings().offset_y,
            self.machine.settings().has_custom_position,
            self.machine.settings().custom_x,
            self.machine.settings().custom_y,
            self.machine.is_docked(),
        );
        self.machine.set_viewport(placed.width.max(160), scale);
        let _ = metrics;
    }

    fn refresh_placement_and_show(&mut self, work_area: RectI, _ts_ms: u64) {
        self.sync_dpi_and_viewport(work_area);
        let settings = self.machine.settings();
        let wa = self.last_work_area;
        let kr = KeycastRect::new(wa.left, wa.top, wa.right, wa.bottom);
        let placed = compute_overlay_placement(
            kr,
            self.dpi_scale.max(1.0),
            settings.font_size,
            &settings.position,
            settings.offset_x,
            settings.offset_y,
            settings.has_custom_position,
            settings.custom_x,
            settings.custom_y,
            self.machine.is_docked(),
        );
        self.placement_rect =
            RectI::new(placed.x, placed.y, placed.x + placed.width, placed.y + placed.height);
        self.visible = true;
        let _ = self.render_keycast_window();
    }

    fn render_keycast_window(&mut self) -> Result<(), String> {
        let rect = self.placement_rect;
        if !rect.is_valid() {
            return Ok(());
        }
        let hwnd = ensure_layered_popup_window(
            &mut self.hwnd_raw,
            CLASS_KEYCAST_OVERLAY,
            "Tools3000 Keycast",
            Some(keycast_wnd_proc),
            IDC_ARROW,
            rect,
            true,
            true,
            true,
            0,
        )?;

        let tokens = self.current_style_tokens();
        let settings = self.machine.settings().clone();
        let rows = self.machine.rows().to_vec();
        let mouse_events = self.mouse_events.clone();
        let status_banner = self.status_banner.clone();
        let docked = self.machine.is_docked();
        let anchor = KeycastAnchor::parse_or_default(&settings.position);
        let dpi_scale = self.dpi_scale.clamp(1.0, 4.0);
        let is_password_muted = self.is_password_muted;
        let hub = OverlayThemeHub::global();
        let snap = hub.snapshot();
        let palette_check = hub.current_palette();
        let win_alpha = if palette_check.is_high_contrast {
            255u8
        } else {
            ((settings.opacity.clamp(20, 100) as f32 / 100.0) * 255.0).round() as u8
        };
        let bq = make_backdrop_query(rect, &snap);

        present_layered_glass_d2d_window(
            "keycast_overlay",
            hwnd,
            rect,
            10,
            win_alpha,
            true,
            Some(&bq),
            |gfx, rt, palette, style, bg_ctx| {
                let params = KeycastSceneRenderParams {
                    rows: &rows,
                    mouse_events: &mouse_events,
                    status_banner: status_banner.as_ref(),
                    settings: &settings,
                    tokens: &tokens,
                    anchor,
                    viewport_size: (rect.width().max(1) as f32, rect.height().max(1) as f32),
                    dpi_scale,
                    docked,
                    is_password_muted,
                };
                let i18n = OverlayI18n::global();
                render_keycast_scene_d2d(gfx, rt, &params, palette, style, bg_ctx, i18n);
            },
        )
    }
}

/// 纯 D2D Keycast 场景渲染参数（供实机 `Tools3000_KeycastOverlay` 与 `--snapshot-phase4` 共用）。
pub struct KeycastSceneRenderParams<'a> {
    pub rows: &'a [KeycastRow],
    pub mouse_events: &'a [KeycastMouseFeedback],
    pub status_banner: Option<&'a KeycastStatusBanner>,
    pub settings: &'a KeycastSettings,
    pub tokens: &'a KeycastStyleTokens,
    pub anchor: KeycastAnchor,
    pub viewport_size: (f32, f32),
    pub dpi_scale: f32,
    pub docked: bool,
    pub is_password_muted: bool,
}

/// 绘制原 C++ 1:1 四窗格倾斜 Windows 徽标 (`ID2D1PathGeometry`)。
fn draw_windows_logo_d2d(
    gfx: &SharedGraphics,
    rt: &ID2D1RenderTarget,
    center_x: f32,
    center_y: f32,
    logo_size: f32,
    color: ColorF,
) {
    if logo_size <= 2.0 || color.a <= 0.01 {
        return;
    }
    let half = logo_size * 0.5;
    let map_x = |u: f32| center_x - half + (u / 640.0) * logo_size;
    let map_y = |v: f32| center_y - half + (v / 640.0) * logo_size;

    let Ok(path): Result<ID2D1PathGeometry, _> = (unsafe { gfx.d2d_factory.CreatePathGeometry() })
    else {
        return;
    };
    let Ok(sink) = (unsafe { path.Open() }) else {
        return;
    };
    let Some(brush) = create_solid_brush(rt, color) else {
        return;
    };

    unsafe {
        // 窗格 1 [左上]
        sink.BeginFigure(PointF::new(map_x(0.0), map_y(290.0)).to_vector2(), D2D1_FIGURE_BEGIN_FILLED);
        sink.AddLine(PointF::new(map_x(0.0), map_y(95.0)).to_vector2());
        sink.AddLine(PointF::new(map_x(265.0), map_y(58.0)).to_vector2());
        sink.AddLine(PointF::new(map_x(265.0), map_y(290.0)).to_vector2());
        sink.EndFigure(D2D1_FIGURE_END_CLOSED);

        // 窗格 2 [右上]
        sink.BeginFigure(PointF::new(map_x(305.0), map_y(52.0)).to_vector2(), D2D1_FIGURE_BEGIN_FILLED);
        sink.AddLine(PointF::new(map_x(640.0), map_y(0.0)).to_vector2());
        sink.AddLine(PointF::new(map_x(640.0), map_y(290.0)).to_vector2());
        sink.AddLine(PointF::new(map_x(305.0), map_y(290.0)).to_vector2());
        sink.EndFigure(D2D1_FIGURE_END_CLOSED);

        // 窗格 3 [右下]
        sink.BeginFigure(PointF::new(map_x(640.0), map_y(350.0)).to_vector2(), D2D1_FIGURE_BEGIN_FILLED);
        sink.AddLine(PointF::new(map_x(640.0), map_y(640.0)).to_vector2());
        sink.AddLine(PointF::new(map_x(305.0), map_y(588.0)).to_vector2());
        sink.AddLine(PointF::new(map_x(305.0), map_y(350.0)).to_vector2());
        sink.EndFigure(D2D1_FIGURE_END_CLOSED);

        // 窗格 4 [左下]
        sink.BeginFigure(PointF::new(map_x(265.0), map_y(350.0)).to_vector2(), D2D1_FIGURE_BEGIN_FILLED);
        sink.AddLine(PointF::new(map_x(265.0), map_y(582.0)).to_vector2());
        sink.AddLine(PointF::new(map_x(0.0), map_y(545.0)).to_vector2());
        sink.AddLine(PointF::new(map_x(0.0), map_y(350.0)).to_vector2());
        sink.EndFigure(D2D1_FIGURE_END_CLOSED);

        if sink.Close().is_ok() {
            let b: ID2D1Brush = brush.cast().unwrap();
            rt.FillGeometry(&path, &b, None);
        }
    }
}

/// 绘制 3D 立体键帽（底部键帽裙边阴影 + 垂直渐变顶面 + 顶部镜面内高光 + 边框）。
#[allow(clippy::too_many_arguments)]
fn draw_3d_keycap_shell(
    rt: &ID2D1RenderTarget,
    rect: RectF,
    radius: f32,
    face_color: ColorF,
    border_color: ColorF,
    border_width: f32,
    skirt_depth: f32,
    is_dark: bool,
    high_contrast: bool,
    alpha: f32,
) {
    if !rect.is_valid() || alpha <= 0.01 {
        return;
    }
    let safe_r = radius.clamp(2.0, rect.width().min(rect.height()) * 0.5);
    if high_contrast {
        fill_rounded_rect(rt, rect, safe_r, face_color.scale_alpha(alpha));
        draw_rounded_rect(
            rt,
            rect.inset(border_width * 0.5, border_width * 0.5),
            (safe_r - border_width * 0.5).max(1.0),
            border_width.max(1.5),
            border_color.scale_alpha(alpha),
        );
        return;
    }

    // 1. 底部键帽立体裙边阴影 (3D Keycap Skirt)
    if skirt_depth > 0.4 {
        let skirt_rect = RectF::from_xywh(
            rect.left,
            rect.top + skirt_depth,
            rect.width(),
            rect.height(),
        );
        let skirt_col = face_color.shift_luminance(-0.24, (face_color.a * 0.92 * alpha).clamp(0.0, 1.0));
        fill_rounded_rect(rt, skirt_rect, safe_r, skirt_col);
    }

    // 2. 键帽顶面垂直微渐变 (Top Face Bevel)
    let top_face = face_color.shift_luminance(0.06, (face_color.a * alpha).clamp(0.0, 1.0));
    let bot_face = face_color.shift_luminance(-0.05, (face_color.a * alpha).clamp(0.0, 1.0));
    unsafe {
        let stops = [
            D2D1_GRADIENT_STOP {
                position: 0.0,
                color: top_face.to_d2d(),
            },
            D2D1_GRADIENT_STOP {
                position: 1.0,
                color: bot_face.to_d2d(),
            },
        ];
        let props = D2D1_LINEAR_GRADIENT_BRUSH_PROPERTIES {
            startPoint: PointF::new(rect.left, rect.top).to_vector2(),
            endPoint: PointF::new(rect.left, rect.bottom).to_vector2(),
        };
        if let Ok(sc) =
            rt.CreateGradientStopCollection(&stops, D2D1_GAMMA_2_2, D2D1_EXTEND_MODE_CLAMP)
            && let Ok(grad) = rt.CreateLinearGradientBrush(&props, None, &sc)
        {
            let rr = rounded_rect(rect_f(rect.left, rect.top, rect.right, rect.bottom), safe_r);
            rt.FillRoundedRectangle(&rr, &grad);
        } else {
            fill_rounded_rect(rt, rect, safe_r, face_color.scale_alpha(alpha));
        }
    }

    // 3. 顶部镜面内高光棱线 (Top Specular Highlight)
    let hl_y = rect.top + 1.0;
    let hl_inset = safe_r * 0.45;
    if rect.width() > hl_inset * 2.0 + 4.0 {
        let hl_col = ColorF::rgba(1.0, 1.0, 1.0, (if is_dark { 0.30 } else { 0.72 }) * alpha);
        draw_line(
            rt,
            PointF::new(rect.left + hl_inset, hl_y),
            PointF::new(rect.right - hl_inset, hl_y),
            1.0,
            hl_col,
        );
    }

    // 4. 键帽微轮廓边框
    draw_rounded_rect(
        rt,
        rect.inset(0.45, 0.45),
        (safe_r - 0.45).max(1.0),
        border_width.max(0.9),
        border_color.scale_alpha(alpha),
    );
}

/// 用 DirectWrite 精确测量单个 `KeycastItem` 的胶囊渲染总宽度。
fn measure_keycast_item_dwrite(
    gfx: &SharedGraphics,
    item: &KeycastItem,
    metrics: &KeycastCapsuleMetrics,
    settings: &KeycastSettings,
    i18n: &OverlayI18n,
) -> f32 {
    let Ok(main_fmt) = overlay_text_format(
        &gfx.dwrite_factory,
        None,
        metrics.scaled_font_size,
        TextWeight::SemiBold,
        TextAlign::Center,
        TextParaAlign::Center,
        false,
        i18n,
    ) else {
        return t3k_keycast::estimate_item_width_px(item, settings, 1.0);
    };
    let Ok(cap_fmt) = overlay_text_format(
        &gfx.dwrite_factory,
        None,
        metrics.keycap_font_size,
        TextWeight::Bold,
        TextAlign::Center,
        TextParaAlign::Center,
        false,
        i18n,
    ) else {
        return t3k_keycast::estimate_item_width_px(item, settings, 1.0);
    };

    let has_mod_bg = settings.modifier_keycap_opacity > 2;
    let mut total_w = metrics.padding_x;
    for (idx, tok) in item.tokens.iter().enumerate() {
        let disp = format_display_label(tok);
        let cur_has_box = if is_modifier_token(tok) {
            has_mod_bg
        } else {
            is_special_keycap_token(tok)
        };
        let tok_w = if tok == "Win" {
            if cur_has_box {
                metrics.win_width
            } else {
                metrics.scaled_font_size * 1.20
            }
        } else if is_modifier_token(tok) {
            let tw = measure_text_width_dip(&gfx.dwrite_factory, disp, &cap_fmt);
            (tw + metrics.scaled_font_size * 0.85).max(metrics.win_width)
        } else if arrow_icon_for_token(tok).is_some() {
            metrics.win_width
        } else if is_special_keycap_token(tok) {
            let tw = measure_text_width_dip(&gfx.dwrite_factory, disp, &cap_fmt);
            let min_w = if tok == "Space" {
                metrics.scaled_font_size * 2.2
            } else {
                metrics.win_width
            };
            (tw + metrics.scaled_font_size * 0.72).max(min_w)
        } else {
            let tw = measure_text_width_dip(&gfx.dwrite_factory, disp, &main_fmt);
            (tw + metrics.scaled_font_size * 0.62).max(metrics.scaled_font_size * 1.05)
        };
        total_w += tok_w;
        if idx + 1 < item.tokens.len() {
            let next_tok = &item.tokens[idx + 1];
            let next_has_box = if is_modifier_token(next_tok) {
                has_mod_bg
            } else {
                is_special_keycap_token(next_tok)
            };
            let lg = if cur_has_box {
                metrics.scaled_font_size * 0.22
            } else {
                metrics.scaled_font_size * 0.16
            };
            let rg = if next_has_box {
                metrics.scaled_font_size * 0.22
            } else {
                metrics.scaled_font_size * 0.18
            };
            total_w += lg + metrics.plus_width + rg;
        }
    }

    if item.repeat_count > 1 {
        let badge = format!("×{}", item.repeat_count);
        let bw = measure_text_width_dip(&gfx.dwrite_factory, &badge, &cap_fmt);
        let prog = if item.badge_width_progress > 0.05 {
            item.badge_width_progress.clamp(0.0, 1.0)
        } else {
            1.0
        };
        total_w += (metrics.scaled_font_size * 0.28 + bw + metrics.scaled_font_size * 0.48) * prog;
        let _ = format_repeat_badge(item.repeat_count);
    }

    total_w + metrics.padding_x
}

/// 绘制单个 3D 键帽组合胶囊（修饰键双色立体键帽、功能键立体键帽、普通主键、'+' 连接符与 `×N` 徽章）。
#[allow(clippy::too_many_arguments)]
fn draw_keycast_item_capsule(
    gfx: &SharedGraphics,
    rt: &ID2D1RenderTarget,
    item: &KeycastItem,
    capsule_rect: RectF,
    metrics: &KeycastCapsuleMetrics,
    settings: &KeycastSettings,
    tokens: &KeycastStyleTokens,
    palette: &ThemePalette,
    floating_style: FloatingOverlayStyle,
    backdrop: Option<&GlassBackdropContext>,
    i18n: &OverlayI18n,
    scale: f32,
    alpha: f32,
) {
    if alpha <= 0.01 || !capsule_rect.is_valid() {
        return;
    }

    let mut old_xform = Matrix3x2::default();
    let has_scale = (item.scale - 1.0).abs() > 0.01;
    if has_scale {
        unsafe {
            rt.GetTransform(&mut old_xform);
            let cx = capsule_rect.left + capsule_rect.width() * 0.5;
            let cy = capsule_rect.top + capsule_rect.height() * 0.5;
            let s = item.scale.clamp(0.45, 1.35);
            let scale_mat = Matrix3x2::translation(-cx, -cy)
                * Matrix3x2::scale(s, s)
                * Matrix3x2::translation(cx, cy);
            rt.SetTransform(&(scale_mat * old_xform));
        }
    }

    // 1. 外层微晶玻璃胶囊底座
    draw_glass_capsule_d2d(
        rt,
        capsule_rect,
        metrics.capsule_radius,
        palette,
        floating_style,
        backdrop,
        true,
    );

    let Ok(main_fmt) = overlay_text_format(
        &gfx.dwrite_factory,
        None,
        metrics.scaled_font_size,
        TextWeight::SemiBold,
        TextAlign::Center,
        TextParaAlign::Center,
        false,
        i18n,
    ) else {
        if has_scale {
            unsafe { rt.SetTransform(&old_xform); }
        }
        return;
    };
    let Ok(cap_fmt) = overlay_text_format(
        &gfx.dwrite_factory,
        None,
        metrics.keycap_font_size,
        TextWeight::Bold,
        TextAlign::Center,
        TextParaAlign::Center,
        false,
        i18n,
    ) else {
        if has_scale {
            unsafe { rt.SetTransform(&old_xform); }
        }
        return;
    };
    let Ok(plus_fmt) = overlay_text_format(
        &gfx.dwrite_factory,
        None,
        metrics.plus_font_size,
        TextWeight::Medium,
        TextAlign::Center,
        TextParaAlign::Center,
        false,
        i18n,
    ) else {
        if has_scale {
            unsafe { rt.SetTransform(&old_xform); }
        }
        return;
    };

    let is_rtl = i18n.is_rtl();
    let cap_h = metrics.cap_height;
    let center_y = capsule_rect.top + capsule_rect.height() * 0.5;
    let keycap_alpha = (settings.modifier_keycap_opacity as f32 / 100.0).clamp(0.0, 1.0);
    let has_mod_bg = keycap_alpha > 0.02;

    let mod_bg = rgba_to_color_f(tokens.modifier_keycap_bg);
    let mod_border = rgba_to_color_f(tokens.modifier_keycap_border);
    let mod_fg = rgba_to_color_f(tokens.modifier_text_color).scale_alpha(alpha);
    let func_bg = rgba_to_color_f(tokens.func_key_bg);
    let func_border = rgba_to_color_f(tokens.func_key_border);
    let main_fg = resolve_wcag_accessible_fg(
        rgba_to_color_f(tokens.text_color),
        palette.panel_bg,
        palette,
    )
    .scale_alpha(alpha);
    let plus_fg = rgba_to_color_f(tokens.plus_color).scale_alpha(alpha);

    let mut cur_ltr = capsule_rect.left + metrics.padding_x;

    for (idx, tok) in item.tokens.iter().enumerate() {
        let disp = format_display_label(tok);
        let cur_has_box = if is_modifier_token(tok) {
            has_mod_bg
        } else {
            is_special_keycap_token(tok)
        };

        if tok == "Win" {
            let btn_w = if cur_has_box {
                metrics.win_width
            } else {
                metrics.scaled_font_size * 1.20
            };
            let draw_x = rtl_x(capsule_rect.left, capsule_rect.width(), cur_ltr, btn_w, is_rtl);
            let krect = RectF::from_xywh(draw_x, center_y - cap_h * 0.5, btn_w, cap_h);
            if cur_has_box {
                draw_3d_keycap_shell(
                    rt,
                    krect,
                    metrics.cap_radius,
                    mod_bg.scale_alpha(keycap_alpha),
                    mod_border,
                    metrics.border_width,
                    2.2 * scale,
                    palette.is_dark,
                    palette.is_high_contrast,
                    alpha,
                );
            }
            draw_windows_logo_d2d(
                gfx,
                rt,
                krect.left + krect.width() * 0.5,
                center_y,
                cap_h * 0.56,
                if cur_has_box { mod_fg } else { main_fg },
            );
            cur_ltr += btn_w;
        } else if is_modifier_token(tok) {
            let tw = measure_text_width_dip(&gfx.dwrite_factory, disp, &cap_fmt);
            let btn_w = (tw + metrics.scaled_font_size * 0.85).max(metrics.win_width);
            let draw_x = rtl_x(capsule_rect.left, capsule_rect.width(), cur_ltr, btn_w, is_rtl);
            let krect = RectF::from_xywh(draw_x, center_y - cap_h * 0.5, btn_w, cap_h);
            if cur_has_box {
                draw_3d_keycap_shell(
                    rt,
                    krect,
                    metrics.cap_radius,
                    mod_bg.scale_alpha(keycap_alpha),
                    mod_border,
                    metrics.border_width,
                    2.2 * scale,
                    palette.is_dark,
                    palette.is_high_contrast,
                    alpha,
                );
            }
            draw_dwrite_text(
                rt,
                disp,
                &cap_fmt,
                krect,
                if cur_has_box { mod_fg } else { main_fg },
            );
            cur_ltr += btn_w;
        } else if let Some(arrow_icon) = arrow_icon_for_token(tok) {
            let btn_w = metrics.win_width;
            let draw_x = rtl_x(capsule_rect.left, capsule_rect.width(), cur_ltr, btn_w, is_rtl);
            let krect = RectF::from_xywh(draw_x, center_y - cap_h * 0.5, btn_w, cap_h);
            draw_3d_keycap_shell(
                rt,
                krect,
                metrics.cap_radius,
                func_bg,
                func_border,
                metrics.border_width,
                1.8 * scale,
                palette.is_dark,
                palette.is_high_contrast,
                alpha,
            );
            let icon_sz = (cap_h * 0.62).max(12.0);
            render_vector_icon_d2d(
                gfx,
                rt,
                arrow_icon,
                RectF::from_xywh(
                    krect.left + (btn_w - icon_sz) * 0.5,
                    center_y - icon_sz * 0.5,
                    icon_sz,
                    icon_sz,
                ),
                main_fg,
                Some(2.0),
            );
            cur_ltr += btn_w;
        } else if is_special_keycap_token(tok) {
            let tw = measure_text_width_dip(&gfx.dwrite_factory, disp, &cap_fmt);
            let min_w = if tok == "Space" {
                metrics.scaled_font_size * 2.2
            } else {
                metrics.win_width
            };
            let btn_w = (tw + metrics.scaled_font_size * 0.72).max(min_w);
            let draw_x = rtl_x(capsule_rect.left, capsule_rect.width(), cur_ltr, btn_w, is_rtl);
            let krect = RectF::from_xywh(draw_x, center_y - cap_h * 0.5, btn_w, cap_h);
            draw_3d_keycap_shell(
                rt,
                krect,
                metrics.cap_radius,
                func_bg,
                func_border,
                metrics.border_width,
                1.8 * scale,
                palette.is_dark,
                palette.is_high_contrast,
                alpha,
            );
            draw_dwrite_text(rt, disp, &cap_fmt, krect, main_fg);
            cur_ltr += btn_w;
        } else {
            // 普通主键：轻量立体主键帽或清晰高对比主键文字
            let tw = measure_text_width_dip(&gfx.dwrite_factory, disp, &main_fmt);
            let btn_w = (tw + metrics.scaled_font_size * 0.62).max(metrics.scaled_font_size * 1.05);
            let draw_x = rtl_x(capsule_rect.left, capsule_rect.width(), cur_ltr, btn_w, is_rtl);
            let krect = RectF::from_xywh(draw_x, center_y - cap_h * 0.5, btn_w, cap_h);
            let primary_cap_bg = if palette.is_high_contrast {
                palette.chip_bg
            } else if palette.is_dark {
                ColorF::rgba(1.0, 1.0, 1.0, 0.08)
            } else {
                ColorF::rgb_u8(241, 245, 249, 0.92)
            };
            draw_3d_keycap_shell(
                rt,
                krect,
                metrics.cap_radius,
                primary_cap_bg,
                func_border,
                metrics.border_width,
                1.4 * scale,
                palette.is_dark,
                palette.is_high_contrast,
                alpha,
            );
            draw_dwrite_text(rt, disp, &main_fmt, krect, main_fg);
            cur_ltr += btn_w;
        }

        if idx + 1 < item.tokens.len() {
            let next_tok = &item.tokens[idx + 1];
            let next_has_box = if is_modifier_token(next_tok) {
                has_mod_bg
            } else {
                is_special_keycap_token(next_tok)
            };
            let lg = if cur_has_box {
                metrics.scaled_font_size * 0.22
            } else {
                metrics.scaled_font_size * 0.16
            };
            let rg = if next_has_box {
                metrics.scaled_font_size * 0.22
            } else {
                metrics.scaled_font_size * 0.18
            };
            cur_ltr += lg;
            let plus_x = rtl_x(
                capsule_rect.left,
                capsule_rect.width(),
                cur_ltr,
                metrics.plus_width,
                is_rtl,
            );
            draw_dwrite_text(
                rt,
                "+",
                &plus_fmt,
                RectF::from_xywh(plus_x, center_y - cap_h * 0.5, metrics.plus_width, cap_h),
                plus_fg,
            );
            cur_ltr += metrics.plus_width + rg;
        }
    }

    // 2. 连击 `×N` 徽章（弹性缩放入场）
    if item.repeat_count > 1 {
        let prog = if item.badge_width_progress > 0.05 {
            item.badge_width_progress.clamp(0.0, 1.0)
        } else {
            1.0
        };
        let badge_op = if item.badge_opacity > 0.05 {
            item.badge_opacity.clamp(0.0, 1.0)
        } else {
            1.0
        };
        let badge_txt = format!("×{}", item.repeat_count);
        let tw = measure_text_width_dip(&gfx.dwrite_factory, &badge_txt, &cap_fmt);
        let badge_w = (tw + metrics.scaled_font_size * 0.56).max(24.0 * scale);
        let badge_h = (cap_h * 0.88).max(18.0 * scale);
        cur_ltr += metrics.scaled_font_size * 0.24 * prog;
        let bx = rtl_x(capsule_rect.left, capsule_rect.width(), cur_ltr, badge_w, is_rtl);
        let by = center_y - badge_h * 0.5;
        let brect = RectF::from_xywh(bx, by, badge_w, badge_h);

        let b_alpha = alpha * badge_op;
        let badge_bg = rgba_to_color_f(tokens.repeat_badge_bg).scale_alpha(b_alpha);
        let badge_border = rgba_to_color_f(tokens.repeat_badge_border).scale_alpha(b_alpha);
        let badge_fg = resolve_wcag_accessible_fg(
            rgba_to_color_f(tokens.repeat_badge_text),
            palette.panel_bg,
            palette,
        )
        .scale_alpha(b_alpha);

        draw_badge_pill_d2d(
            gfx,
            rt,
            brect,
            badge_h * 0.5,
            &badge_txt,
            badge_bg,
            Some(badge_border),
            badge_fg,
            metrics.keycap_font_size,
            i18n,
        );
    }

    if has_scale {
        unsafe {
            rt.SetTransform(&old_xform);
        }
    }
}

/// 绘制鼠标点击同心波纹与滚轮矢量提示胶囊。
#[allow(clippy::too_many_arguments)]
fn draw_mouse_feedback_pill(
    gfx: &SharedGraphics,
    rt: &ID2D1RenderTarget,
    ev: &KeycastMouseFeedback,
    pill_rect: RectF,
    scale: f32,
    palette: &ThemePalette,
    floating_style: FloatingOverlayStyle,
    backdrop: Option<&GlassBackdropContext>,
    i18n: &OverlayI18n,
) {
    if ev.opacity <= 0.02 || !pill_rect.is_valid() {
        return;
    }
    draw_glass_capsule_d2d(
        rt,
        pill_rect,
        pill_rect.height() * 0.5,
        palette,
        floating_style,
        backdrop,
        true,
    );

    let is_rtl = i18n.is_rtl();
    let pad_x = 12.0 * scale;
    let ring_box = (pill_rect.height() - 10.0 * scale).max(20.0);
    let ring_x = rtl_x(
        pill_rect.left,
        pill_rect.width(),
        pill_rect.left + pad_x,
        ring_box,
        is_rtl,
    );
    let cx = ring_x + ring_box * 0.5;
    let cy = pill_rect.top + pill_rect.height() * 0.5;

    let ring_color = match ev.kind {
        KeycastMouseKind::RightClick => ColorF::from_hex(0xF59E0B, ev.opacity),
        KeycastMouseKind::MiddleClick => ColorF::from_hex(0x10B981, ev.opacity),
        _ => palette.accent.scale_alpha(ev.opacity),
    };

    match ev.kind {
        KeycastMouseKind::ScrollUp | KeycastMouseKind::ScrollDown => {
            let icon = if ev.kind == KeycastMouseKind::ScrollUp {
                VectorIconId::ActionArrowUp
            } else {
                VectorIconId::ActionArrowDown
            };
            let max_r = ring_box * 0.48;
            draw_ellipse(
                rt,
                PointF::new(cx, cy),
                max_r,
                max_r,
                1.25 * scale,
                ring_color.scale_alpha(0.55),
            );
            let icon_sz = (ring_box * 0.68).max(12.0);
            render_vector_icon_d2d(
                gfx,
                rt,
                icon,
                RectF::from_xywh(cx - icon_sz * 0.5, cy - icon_sz * 0.5, icon_sz, icon_sz),
                ring_color,
                Some(2.1),
            );
        }
        KeycastMouseKind::LeftClick
        | KeycastMouseKind::RightClick
        | KeycastMouseKind::MiddleClick => {
            // 同心波纹圆环 (Concentric Ripples)
            let p = ev.ripple_progress.clamp(0.0, 1.0);
            for ring_idx in 0..3 {
                let phase = (p + (ring_idx as f32) * 0.28) % 1.0;
                let r = (ring_box * 0.18) + phase * (ring_box * 0.34);
                let ring_a = ((1.0 - phase) * 0.80 * ev.opacity).clamp(0.0, 1.0);
                draw_ellipse(
                    rt,
                    PointF::new(cx, cy),
                    r,
                    r,
                    1.3 * scale,
                    ring_color.with_alpha(ring_a),
                );
            }
            let core_r = (ring_box * 0.18).max(3.2);
            fill_ellipse(rt, PointF::new(cx, cy), core_r, core_r, ring_color);
        }
    }

    let label = format_mouse_feedback_label(ev.kind, ev.repeat_count, i18n);
    let font_px = (12.5 * scale).max(11.8);
    if let Ok(fmt) = overlay_text_format(
        &gfx.dwrite_factory,
        None,
        font_px,
        TextWeight::SemiBold,
        TextAlign::Leading,
        TextParaAlign::Center,
        false,
        i18n,
    ) {
        let text_ltr = pill_rect.left + pad_x + ring_box + 8.0 * scale;
        let text_w = (pill_rect.right - pad_x - text_ltr).max(20.0);
        let text_x = rtl_x(pill_rect.left, pill_rect.width(), text_ltr, text_w, is_rtl);
        let fg = resolve_wcag_accessible_fg(palette.primary_text, palette.panel_bg, palette)
            .scale_alpha(ev.opacity);
        draw_dwrite_text(
            rt,
            &label,
            &fmt,
            RectF::from_xywh(text_x, pill_rect.top, text_w, pill_rect.height()),
            fg,
        );
    }
}

/// 统一 D2D Keycast 场景渲染入口（实机 `Tools3000_KeycastOverlay` 与 `--snapshot-phase4` 共用）。
pub fn render_keycast_scene_d2d(
    gfx: &SharedGraphics,
    rt: &ID2D1RenderTarget,
    params: &KeycastSceneRenderParams<'_>,
    palette: &ThemePalette,
    floating_style: FloatingOverlayStyle,
    backdrop: Option<&GlassBackdropContext>,
    i18n: &OverlayI18n,
) {
    let scale = params.dpi_scale.clamp(1.0, 4.0);
    let vw = params.viewport_size.0.max(48.0);
    let vh = params.viewport_size.1.max(36.0);
    let metrics = compute_capsule_metrics(params.settings.font_size, scale);
    let is_rtl = i18n.is_rtl();

    // 水平对齐遵循锚点 + RTL 逻辑镜像
    let h_align = match (params.anchor.horizontal_align(), is_rtl) {
        (KeycastHorizontalAlign::Left, true) => KeycastHorizontalAlign::Right,
        (KeycastHorizontalAlign::Right, true) => KeycastHorizontalAlign::Left,
        (other, _) => other,
    };
    let v_align = params.anchor.vertical_align();
    let edge_pad = if params.docked { 6.0 } else { 12.0 } * scale;
    let item_gap = 8.0 * scale;

    // 1. 密码隐私静音提示条（若处于 Bit 13 密码隐私静音态）
    if params.is_password_muted {
        let txt = i18n.tr("密码框隐私静音中", "Muted in Password Field");
        if let Ok(fmt) = overlay_text_format(
            &gfx.dwrite_factory,
            None,
            (12.5 * scale).max(11.8),
            TextWeight::SemiBold,
            TextAlign::Leading,
            TextParaAlign::Center,
            false,
            i18n,
        ) {
            let tw = measure_text_width_dip(&gfx.dwrite_factory, &txt, &fmt);
            let icon_sz = 14.0 * scale;
            let cap_w = (24.0 * scale + icon_sz + 8.0 * scale + tw).min((vw - edge_pad * 2.0).max(80.0));
            let cap_h = (34.0 * scale).max(28.0);
            let cx = match h_align {
                KeycastHorizontalAlign::Left => edge_pad,
                KeycastHorizontalAlign::Center => (vw - cap_w) * 0.5,
                KeycastHorizontalAlign::Right => vw - edge_pad - cap_w,
            };
            let cy = (vh - cap_h) * 0.5;
            let rect = RectF::from_xywh(cx, cy, cap_w, cap_h);
            draw_glass_capsule_d2d(rt, rect, cap_h * 0.5, palette, floating_style, backdrop, true);
            let ix = rtl_x(rect.left, rect.width(), rect.left + 12.0 * scale, icon_sz, is_rtl);
            render_vector_icon_d2d(
                gfx,
                rt,
                VectorIconId::ActionShield,
                RectF::from_xywh(ix, rect.top + (cap_h - icon_sz) * 0.5, icon_sz, icon_sz),
                palette.accent_text,
                Some(1.8),
            );
            let tx_ltr = rect.left + 12.0 * scale + icon_sz + 8.0 * scale;
            let tx_w = (rect.right - 12.0 * scale - tx_ltr).max(16.0);
            let tx = rtl_x(rect.left, rect.width(), tx_ltr, tx_w, is_rtl);
            draw_dwrite_text(
                rt,
                &txt,
                &fmt,
                RectF::from_xywh(tx, rect.top, tx_w, cap_h),
                resolve_wcag_accessible_fg(palette.primary_text, palette.panel_bg, palette),
            );
        }
        return;
    }

    // 2. `recording.keycastToggle` 瞬态开启/关闭状态胶囊
    if let Some(banner) = params.status_banner
        && banner.opacity > 0.02
    {
        if let Ok(fmt) = overlay_text_format(
            &gfx.dwrite_factory,
            None,
            (13.0 * scale).max(11.8),
            TextWeight::SemiBold,
            TextAlign::Leading,
            TextParaAlign::Center,
            false,
            i18n,
        ) {
            let tw = measure_text_width_dip(&gfx.dwrite_factory, &banner.text, &fmt);
            let icon_sz = 15.0 * scale;
            let cap_w = (24.0 * scale + icon_sz + 8.0 * scale + tw).min((vw - edge_pad * 2.0).max(80.0));
            let cap_h = (36.0 * scale).max(30.0);
            let cx = match h_align {
                KeycastHorizontalAlign::Left => edge_pad,
                KeycastHorizontalAlign::Center => (vw - cap_w) * 0.5,
                KeycastHorizontalAlign::Right => vw - edge_pad - cap_w,
            };
            let cy = match v_align {
                KeycastVerticalAlign::Top => 10.0 * scale,
                KeycastVerticalAlign::Middle => (vh - cap_h) * 0.5,
                KeycastVerticalAlign::Bottom => (vh - cap_h - 10.0 * scale).max(4.0),
            };
            let rect = RectF::from_xywh(cx, cy, cap_w, cap_h);
            draw_glass_capsule_d2d(rt, rect, cap_h * 0.5, palette, floating_style, backdrop, true);
            let ix = rtl_x(rect.left, rect.width(), rect.left + 12.0 * scale, icon_sz, is_rtl);
            let icon_col = if banner.enabled {
                palette.accent_text
            } else {
                palette.muted_text
            }
            .scale_alpha(banner.opacity);
            render_vector_icon_d2d(
                gfx,
                rt,
                VectorIconId::ActionKeycast,
                RectF::from_xywh(ix, rect.top + (cap_h - icon_sz) * 0.5, icon_sz, icon_sz),
                icon_col,
                Some(1.8),
            );
            let tx_ltr = rect.left + 12.0 * scale + icon_sz + 8.0 * scale;
            let tx_w = (rect.right - 12.0 * scale - tx_ltr).max(16.0);
            let tx = rtl_x(rect.left, rect.width(), tx_ltr, tx_w, is_rtl);
            let fg = resolve_wcag_accessible_fg(palette.primary_text, palette.panel_bg, palette)
                .scale_alpha(banner.opacity);
            draw_dwrite_text(rt, &banner.text, &fmt, RectF::from_xywh(tx, rect.top, tx_w, cap_h), fg);
        }
        return;
    }

    // 3. 计算多行键盘胶囊 + 鼠标反馈胶囊总高度与锚点基准 Y
    let has_mouse = !params.mouse_events.is_empty();
    let mouse_row_h = (34.0 * scale).max(28.0);
    let total_rows = params.rows.len();
    let mut base_y = match v_align {
        KeycastVerticalAlign::Top => (if params.docked { 8.0 } else { 12.0 }) * scale,
        KeycastVerticalAlign::Middle => {
            let kb_h = (total_rows as f32) * metrics.row_step;
            let m_h = if has_mouse { mouse_row_h + 8.0 * scale } else { 0.0 };
            ((vh - (kb_h + m_h)) * 0.5).max(4.0)
        }
        KeycastVerticalAlign::Bottom => {
            let m_h = if has_mouse { mouse_row_h + 8.0 * scale } else { 0.0 };
            (vh - metrics.capsule_height - 10.0 * scale - m_h).max(4.0)
        }
    };

    // 绘制键盘历史行（Bottom/Docked 向上推移，Top 向下堆叠）
    let row_iter: Vec<(usize, &KeycastRow)> = if v_align == KeycastVerticalAlign::Bottom || params.docked {
        params.rows.iter().enumerate().rev().collect()
    } else {
        params.rows.iter().enumerate().collect()
    };

    for (order_idx, (_orig_idx, row)) in row_iter.iter().enumerate() {
        let row_y = if v_align == KeycastVerticalAlign::Bottom || params.docked {
            base_y - (order_idx as f32) * metrics.row_step + row.offset_y * scale
        } else {
            base_y + (order_idx as f32) * metrics.row_step + row.offset_y * scale
        };
        if row_y + metrics.capsule_height < 0.0 || row_y > vh {
            continue;
        }

        let widths: Vec<f32> = row
            .items
            .iter()
            .map(|it| measure_keycast_item_dwrite(gfx, it, &metrics, params.settings, i18n))
            .collect();
        let total_w: f32 = widths.iter().sum::<f32>()
            + (widths.len().saturating_sub(1) as f32) * item_gap;
        let max_avail = (vw - edge_pad * 2.0).max(48.0);
        let clamped_total = total_w.min(max_avail);

        let start_x = match h_align {
            KeycastHorizontalAlign::Left => edge_pad,
            KeycastHorizontalAlign::Center => ((vw - clamped_total) * 0.5).max(edge_pad),
            KeycastHorizontalAlign::Right => (vw - edge_pad - clamped_total).max(edge_pad),
        };

        let mut cur_x = start_x;
        for (item, &iw) in row.items.iter().zip(widths.iter()) {
            let eff_w = iw.min(max_avail);
            let draw_x = if is_rtl {
                rtl_x(start_x, clamped_total, cur_x, eff_w, true)
            } else {
                cur_x
            };
            let cap_rect = RectF::from_xywh(
                draw_x + item.offset_x * scale,
                row_y + item.offset_y * scale,
                eff_w,
                metrics.capsule_height,
            );
            let item_alpha = (row.opacity * item.opacity).clamp(0.0, 1.0);
            draw_keycast_item_capsule(
                gfx,
                rt,
                item,
                cap_rect,
                &metrics,
                params.settings,
                params.tokens,
                palette,
                floating_style,
                backdrop,
                i18n,
                scale,
                item_alpha,
            );
            cur_x += eff_w + item_gap;
        }
    }

    // 4. 绘制鼠标点击同心波纹与滚轮矢量提示行
    if has_mouse {
        let mouse_y = match v_align {
            KeycastVerticalAlign::Bottom => (vh - mouse_row_h - 8.0 * scale).max(4.0),
            KeycastVerticalAlign::Middle => {
                base_y += (total_rows as f32) * metrics.row_step;
                base_y.min(vh - mouse_row_h - 4.0)
            }
            KeycastVerticalAlign::Top => {
                (base_y + (total_rows as f32) * metrics.row_step).min(vh - mouse_row_h - 4.0)
            }
        };

        let font_px = (12.5 * scale).max(11.8);
        let pill_widths: Vec<f32> = params
            .mouse_events
            .iter()
            .map(|ev| {
                let label = format_mouse_feedback_label(ev.kind, ev.repeat_count, i18n);
                let tw = overlay_text_format(
                    &gfx.dwrite_factory,
                    None,
                    font_px,
                    TextWeight::SemiBold,
                    TextAlign::Leading,
                    TextParaAlign::Center,
                    false,
                    i18n,
                )
                .map(|fmt| measure_text_width_dip(&gfx.dwrite_factory, &label, &fmt))
                .unwrap_or(64.0);
                (24.0 * scale + (mouse_row_h - 10.0 * scale).max(20.0) + 8.0 * scale + tw)
                    .max(96.0 * scale)
            })
            .collect();

        let total_mw: f32 = pill_widths.iter().sum::<f32>()
            + (pill_widths.len().saturating_sub(1) as f32) * item_gap;
        let max_avail = (vw - edge_pad * 2.0).max(80.0);
        let clamped_mw = total_mw.min(max_avail);
        let start_mx = match h_align {
            KeycastHorizontalAlign::Left => edge_pad,
            KeycastHorizontalAlign::Center => ((vw - clamped_mw) * 0.5).max(edge_pad),
            KeycastHorizontalAlign::Right => (vw - edge_pad - clamped_mw).max(edge_pad),
        };
        let mut cur_mx = start_mx;
        for (ev, &pw) in params.mouse_events.iter().zip(pill_widths.iter()) {
            let eff_w = pw.min(max_avail);
            let draw_x = if is_rtl {
                rtl_x(start_mx, clamped_mw, cur_mx, eff_w, true)
            } else {
                cur_mx
            };
            let pill_rect = RectF::from_xywh(draw_x, mouse_y, eff_w, mouse_row_h);
            draw_mouse_feedback_pill(
                gfx,
                rt,
                ev,
                pill_rect,
                scale,
                palette,
                floating_style,
                backdrop,
                i18n,
            );
            cur_mx += eff_w + item_gap;
        }
    }
}

static KEYCAST_HOST: OnceLock<Mutex<KeycastHostOverlay>> = OnceLock::new();

pub fn global_keycast_overlay() -> &'static Mutex<KeycastHostOverlay> {
    KEYCAST_HOST.get_or_init(|| Mutex::new(KeycastHostOverlay::default()))
}

/// 进程热重启 Ledger 恢复钩子：保持上次激活中的按键提示胶囊。
pub fn restore_keycast_from_ledger() {
    let mut guard = global_keycast_overlay()
        .lock()
        .unwrap_or_else(|p| p.into_inner());
    if guard.visible && (!guard.machine.rows().is_empty() || !guard.mouse_events.is_empty()) {
        let _ = guard.render_keycast_window();
    }
}

unsafe extern "system" fn keycast_wnd_proc(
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
    use t3k_graphics::{SurfaceMaterial, wcag_contrast_ratio};
    use t3k_i18n::UiLanguage;

    fn test_i18n(lang: UiLanguage) -> OverlayI18n {
        let cat = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .parent()
            .and_then(|p| p.parent())
            .map(|root| root.join("resources").join("locales").join("native"));
        OverlayI18n::with_dirs(cat, None, lang)
    }

    #[test]
    fn keycast_batches_repeats_and_respects_password_privacy_mute() {
        let _ui_guard = crate::native_win::lock_test_ui();
        let mut host = KeycastHostOverlay::default();
        let wa = RectI::new(0, 0, 1920, 1040);

        let secret_fg = KeycastForegroundContext {
            uia_is_password: true,
            ..Default::default()
        };
        let ev = KeycastKeyEvent::from_combo_str("Ctrl + A");
        assert!(!host.push_key_event(&ev, 1000, &secret_fg, wa));

        let safe_fg = KeycastForegroundContext::default();
        assert!(host.push_key_event(&ev, 1100, &safe_fg, wa));
        assert!(host.push_key_event(&ev, 1180, &safe_fg, wa));
        assert_eq!(host.machine.rows().last().unwrap().items[0].repeat_count, 2);
        assert!(host.visible);
        host.clear_all();
        crate::native_win::destroy_native_window("keycast_overlay", &mut host.hwnd_raw);
    }

    #[test]
    fn channel2_consumes_only_mouse_events_without_keyboard_double_count_and_respects_bit13() {
        let _ui_guard = crate::native_win::lock_test_ui();
        let mut host = KeycastHostOverlay::default();
        let wa = RectI::new(0, 0, 1920, 1040);
        let safe_fg = KeycastForegroundContext::default();

        // 1. 即使 KeyDown/KeyUp 存在于 Channel 2 SHM 环中，Keycast 也绝不可二次推入键盘按键（杜绝 x2）
        let kb_slot = InputStreamSlot {
            seq: 1,
            event_kind: InputStreamEventKind::KeyDown as u32,
            vk_or_button: 0x50, // 'P'
            x: 0,
            y: 0,
            delta: 0x06, // Ctrl+Shift
            timestamp_ms: 1000,
        };
        let consumed_kb = host.consume_stream_with_context_bits(&[kb_slot], &safe_fg, wa, 0, 1000);
        assert_eq!(consumed_kb, 0);
        assert!(host.machine.rows().is_empty());
        assert!(!host.visible);

        // 2. visible == false 且 keycast.enabled == true 时，鼠标点击与滚轮流仍被正常消费
        let click_slot = InputStreamSlot {
            seq: 2,
            event_kind: InputStreamEventKind::MouseButtonDown as u32,
            vk_or_button: 2, // Right click
            x: 500,
            y: 400,
            delta: 0,
            timestamp_ms: 1100,
        };
        let wheel_slot = InputStreamSlot {
            seq: 3,
            event_kind: InputStreamEventKind::MouseWheel as u32,
            vk_or_button: 0,
            x: 500,
            y: 400,
            delta: 120,
            timestamp_ms: 1150,
        };
        let consumed_mouse =
            host.consume_stream_with_context_bits(&[click_slot, wheel_slot], &safe_fg, wa, 0, 1150);
        assert_eq!(consumed_mouse, 2);
        assert!(host.visible);
        assert_eq!(host.mouse_events.len(), 2);
        assert_eq!(host.mouse_events[0].kind, KeycastMouseKind::RightClick);
        assert_eq!(host.mouse_events[1].kind, KeycastMouseKind::ScrollUp);

        // 3. Bit 13 (SENSITIVE_PASSWORD_FIELD) 置位时立即静音并隐藏
        let consumed_muted = host.consume_stream_with_context_bits(
            &[click_slot],
            &safe_fg,
            wa,
            CONTEXT_BIT_SENSITIVE_PASSWORD_FIELD,
            1200,
        );
        assert_eq!(consumed_muted, 0);
        assert!(host.is_password_muted);
        assert!(!host.visible);
        assert!(host.mouse_events.is_empty());

        host.clear_all();
        crate::native_win::destroy_native_window("keycast_overlay", &mut host.hwnd_raw);
    }

    #[test]
    fn keycast_3d_keycaps_five_materials_wcag_aaa_and_rtl_render_offscreen_cleanly() {
        let gfx = crate::render::d2d::SharedGraphics::new().expect("SharedGraphics");
        let i18n_zh = test_i18n(UiLanguage::ZhCN);
        let i18n_ar = test_i18n(UiLanguage::ArSA);

        let mut machine = KeycastStateMachine::new(KeycastSettings::default());
        let fg = KeycastForegroundContext::default();
        let ev1 = KeycastKeyEvent::from_combo_str("Ctrl + Shift + P");
        let _ = machine.push_key(&ev1, 1000, &fg);
        let _ = machine.push_key(&ev1, 1100, &fg);
        let ev2 = KeycastKeyEvent::from_combo_str("Win + Space");
        let _ = machine.push_key(&ev2, 1600, &fg);
        let _ = machine.tick(1650, 0.016);

        let mouse = [
            KeycastMouseFeedback {
                kind: KeycastMouseKind::LeftClick,
                screen_x: 320,
                screen_y: 220,
                start_ms: 1600,
                pressed: true,
                repeat_count: 1,
                ripple_progress: 0.45,
                opacity: 1.0,
            },
            KeycastMouseFeedback {
                kind: KeycastMouseKind::ScrollUp,
                screen_x: 320,
                screen_y: 220,
                start_ms: 1620,
                pressed: false,
                repeat_count: 2,
                ripple_progress: 0.3,
                opacity: 1.0,
            },
        ];

        for mat in SurfaceMaterial::ALL {
            let pal = ThemePalette::resolve_for_state(
                mat != SurfaceMaterial::WarmPaper,
                false,
                mat,
                "blue",
            );
            let tokens = resolve_style_tokens(machine.settings(), "blue", false, !pal.is_dark);
            let img = crate::visual_snapshot::render_d2d_offscreen_premul(&gfx, 640, 240, |rt| {
                let params = KeycastSceneRenderParams {
                    rows: machine.rows(),
                    mouse_events: &mouse,
                    status_banner: None,
                    settings: machine.settings(),
                    tokens: &tokens,
                    anchor: KeycastAnchor::BottomCenter,
                    viewport_size: (640.0, 240.0),
                    dpi_scale: 1.0,
                    docked: false,
                    is_password_muted: false,
                };
                render_keycast_scene_d2d(
                    &gfx,
                    rt,
                    &params,
                    &pal,
                    FloatingOverlayStyle::Frosted,
                    None,
                    &i18n_zh,
                );
            })
            .expect("render keycast 5 materials");
            assert_eq!((img.width(), img.height()), (640, 240));
        }

        // 高对比度 WCAG AAA + RTL 阿拉伯语渲染
        let hc_pal =
            ThemePalette::resolve_for_state(true, true, SurfaceMaterial::PurePorcelain, "cyan");
        assert!(wcag_contrast_ratio(hc_pal.primary_text, hc_pal.panel_bg) >= 7.0);
        let hc_tokens = resolve_style_tokens(machine.settings(), "cyan", true, false);
        let img_hc = crate::visual_snapshot::render_d2d_offscreen_premul(&gfx, 640, 240, |rt| {
            let params = KeycastSceneRenderParams {
                rows: machine.rows(),
                mouse_events: &mouse,
                status_banner: None,
                settings: machine.settings(),
                tokens: &hc_tokens,
                anchor: KeycastAnchor::TopRight,
                viewport_size: (640.0, 240.0),
                dpi_scale: 1.25,
                docked: false,
                is_password_muted: false,
            };
            render_keycast_scene_d2d(
                &gfx,
                rt,
                &params,
                &hc_pal,
                FloatingOverlayStyle::Solid,
                None,
                &i18n_ar,
            );
        })
        .expect("render keycast hc rtl");
        assert_eq!((img_hc.width(), img_hc.height()), (640, 240));
    }
}

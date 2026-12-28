//! 屏幕取窗探测器 (`Tools3000_ScreenWindowPicker`) 与 QuickLook 极速预览原生宿主 (`Tools3000_QuickLookNativeHost`)。
//!
//! 严格遵守安全与架构红线：
//! - **Rule-R8 零钩子**：`ScreenWindowPicker` 采用透明顶层窗 + Win32 `WindowFromPoint` / `ChildWindowFromPointEx`，
//!   绝不安装任何 `WH_KEYBOARD_LL` / `WH_MOUSE_LL` 低级钩子；
//! - **QuickLook**：强制经过 `t3k_overlays::resolve_preview_payload_from_probe` 与 `SANDBOXED_HTML_CSP_HEADER`，
//!   支持云占位 (`CLOUD`) / 离线 (`OFFLINE`) 语义徽章、视频播放进度与 P4 Worker 外部打开委托；
//! - 全量渲染接入 `shared_ui` 五档材质、WCAG AAA 高对比度、矢量图标与 16 语种词典。

use serde_json::json;
use t3k_graphics::{
    ColorF, FloatingOverlayStyle, GlassBackdropContext, PointF, RectF, RectI, ThemePalette,
    VectorIconId,
};
use t3k_overlays::{
    QuickLookLayout, QuickLookPreviewPayload, QuickLookSemanticBadge, QuickLookWindowRectSpec,
    SANDBOXED_HTML_CSP_HEADER, resolve_preview_payload_from_probe,
};
use t3k_system::safe_path::SafePathProbeResult;
use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, POINT, RECT, WPARAM};
use windows::Win32::UI::Controls::WM_MOUSELEAVE;
use windows::Win32::UI::Input::KeyboardAndMouse::{
    TME_LEAVE, TRACKMOUSEEVENT, TrackMouseEvent, VK_ESCAPE,
};
use windows::Win32::UI::WindowsAndMessaging::{
    CWP_SKIPDISABLED, CWP_SKIPINVISIBLE, CWP_SKIPTRANSPARENT, ChildWindowFromPointEx,
    DefWindowProcW, GA_ROOT, GetAncestor, GetCursorPos, GetWindowRect, IDC_ARROW, IDC_CROSS,
    IDC_HAND, LoadCursorW, SC_CONTEXTHELP, SC_KEYMENU, SetCursor, WM_CLOSE, WM_KEYDOWN,
    WM_LBUTTONUP, WM_MOUSEMOVE, WM_RBUTTONUP, WM_SETCURSOR, WM_SYSCOMMAND, WindowFromPoint,
};

use super::{global_quicklook_host, global_screen_window_picker};
use crate::ipc_client::OverlayIpcClient;
use crate::native_win::{
    ensure_layered_popup_window, hide_native_window, make_backdrop_query,
    present_layered_d2d_window, present_layered_glass_d2d_window,
};
use crate::overlay_i18n::OverlayI18n;
use crate::overlays::shared_ui::{
    IconPillButtonParams, draw_badge_pill_d2d, draw_dwrite_text, draw_glass_capsule_d2d,
    draw_icon_pill_button_d2d, draw_line, draw_rounded_rect, draw_themed_window_card_d2d,
    fill_rounded_rect, overlay_effective_scale_for_point, overlay_text_format,
    resolve_wcag_accessible_fg, rtl_rect,
};
use crate::render::d2d::{SharedGraphics, TextAlign, TextParaAlign, TextWeight};
use crate::theme_sync::OverlayThemeHub;

pub const CLASS_WINDOW_PICKER: &str = "Tools3000_ScreenWindowPicker";
pub const CLASS_QUICKLOOK_NATIVE: &str = "Tools3000_QuickLookNativeHost";

/// 4. 屏幕吸管/取窗探测器 (`Tools3000_ScreenWindowPicker`) — 0 低级钩子，纯 `WindowFromPoint` + 高亮框。
#[derive(Debug, Clone, Default)]
pub struct ScreenWindowPicker {
    pub active: bool,
    pub virtual_rect: RectI,
    pub hovered_hwnd: usize,
    pub hovered_rect: RectI,
    pub hwnd_raw: usize,
}

impl ScreenWindowPicker {
    pub fn start(&mut self, virtual_rect: RectI) {
        self.active = true;
        self.hovered_hwnd = 0;
        self.virtual_rect = RectI::new(
            virtual_rect.left,
            virtual_rect.top,
            virtual_rect.left + (virtual_rect.width() - 1).max(320),
            virtual_rect.top + (virtual_rect.height() - 1).max(240),
        );
        self.hovered_rect = self.virtual_rect;
        let _ = self.render_picker();
    }

    pub(crate) fn render_picker(&mut self) -> Result<(), String> {
        let rect = self.virtual_rect;
        let hwnd = ensure_layered_popup_window(
            &mut self.hwnd_raw,
            CLASS_WINDOW_PICKER,
            "Tools3000 Window Picker",
            Some(window_picker_wnd_proc),
            IDC_CROSS,
            rect,
            false,
            false,
            false, // WDA_NONE：对齐 main:ScreenWindowPicker.cpp，取窗高亮框无需隐身隔离
            0,
        )?;
        let hov = self.hovered_rect;
        let i18n = OverlayI18n::global();
        present_layered_d2d_window(
            "screen_window_picker",
            hwnd,
            rect,
            0,
            245,
            false,
            None,
            |gfx, rt, palette, style| {
                render_window_picker_scene_d2d(gfx, rt, rect, hov, palette, style, i18n);
            },
        )
    }

    /// 根据光标屏坐标命中物理桌面根窗与子控件边界（**0 `WH_MOUSE_LL` / `WH_KEYBOARD_LL`**）。
    pub fn probe_window_at_point(&mut self, pt: POINT, resolve_root: bool) -> Option<RectI> {
        let hwnd = unsafe { WindowFromPoint(pt) };
        if hwnd.0.is_null() || hwnd.0 as usize == self.hwnd_raw {
            return None;
        }
        let target = if resolve_root {
            let root = unsafe { GetAncestor(hwnd, GA_ROOT) };
            if !root.0.is_null() { root } else { hwnd }
        } else {
            let child = unsafe {
                ChildWindowFromPointEx(
                    hwnd,
                    pt,
                    CWP_SKIPINVISIBLE | CWP_SKIPDISABLED | CWP_SKIPTRANSPARENT,
                )
            };
            if !child.0.is_null() { child } else { hwnd }
        };
        let mut rc = RECT::default();
        if unsafe { GetWindowRect(target, &mut rc) }.is_err() {
            return None;
        }
        let rect = RectI::new(rc.left, rc.top, rc.right, rc.bottom);
        self.hovered_hwnd = target.0 as usize;
        self.hovered_rect = rect;
        Some(rect)
    }

    /// 坐标元组便捷封装 (`probe_window_at_point`)。
    pub fn probe_window_at_xy(&mut self, x: i32, y: i32, resolve_root: bool) -> Option<RectI> {
        self.probe_window_at_point(POINT { x, y }, resolve_root)
    }

    pub fn cancel_or_finish(&mut self) {
        if self.active {
            self.active = false;
            hide_native_window("screen_window_picker", self.hwnd_raw);
        }
    }
}

/// 纯 D2D 渲染屏幕取窗探测器高亮框与微晶玻璃引导胶囊。
pub fn render_window_picker_scene_d2d(
    gfx: &SharedGraphics,
    rt: &windows::Win32::Graphics::Direct2D::ID2D1RenderTarget,
    canvas_rect: RectI,
    hovered_rect: RectI,
    palette: &ThemePalette,
    style: FloatingOverlayStyle,
    i18n: &OverlayI18n,
) {
    let lx = (hovered_rect.left - canvas_rect.left) as f32;
    let ty = (hovered_rect.top - canvas_rect.top) as f32;
    let rx = (hovered_rect.right - canvas_rect.left) as f32;
    let by = (hovered_rect.bottom - canvas_rect.top) as f32;
    let target_f = RectF::new(lx, ty, rx, by);
    if target_f.is_valid() {
        fill_rounded_rect(rt, target_f, 8.0, palette.accent.with_alpha(0.14));
        draw_rounded_rect(rt, target_f, 8.0, 2.5, palette.accent);
    }

    let hint_box = RectF::from_xywh(16.0, 14.0, 320.0, 36.0);
    draw_glass_capsule_d2d(rt, hint_box, 18.0, palette, style, None, false);
    let hint = format!(
        "{} · {}",
        i18n.tr("单击", "Click"),
        i18n.tr("退出 (Esc)", "Exit (Esc)")
    );
    if let Ok(fmt) = overlay_text_format(
        &gfx.dwrite_factory,
        None,
        12.5,
        TextWeight::SemiBold,
        TextAlign::Center,
        TextParaAlign::Center,
        false,
        i18n,
    ) {
        let fg = resolve_wcag_accessible_fg(palette.primary_text, palette.panel_bg, palette);
        draw_dwrite_text(rt, &hint, &fmt, hint_box.inset(10.0, 0.0), fg);
    }
}

/// 5. QuickLook 极速预览原生宿主 (`Tools3000_QuickLookNativeHost`)。
#[derive(Debug, Clone, Default)]
pub struct QuickLookNativeHost {
    pub visible: bool,
    pub current_path: String,
    pub payload: Option<QuickLookPreviewPayload>,
    pub window_spec: Option<QuickLookWindowRectSpec>,
    pub sandbox_csp_header: String,
    pub video_playing: bool,
    pub video_position_ms: u64,
    pub video_duration_ms: u64,
    pub video_muted: bool,
    pub hovered_button: Option<&'static str>,
    pub hwnd_raw: usize,
}

impl QuickLookNativeHost {
    pub fn open_from_safe_probe(
        &mut self,
        path: &str,
        probe: &SafePathProbeResult,
        work_area: RectI,
        content_w: i32,
        content_h: i32,
    ) {
        let i18n = OverlayI18n::global();
        let is_zh = matches!(
            i18n.current_language(),
            t3k_i18n::UiLanguage::ZhCN | t3k_i18n::UiLanguage::ZhTW
        );
        let payload = resolve_preview_payload_from_probe(path, probe, is_zh);
        let scale = overlay_effective_scale_for_point((
            work_area.left + work_area.width() / 2,
            work_area.top + work_area.height() / 2,
        ));
        let spec = QuickLookLayout::compute_window_rect(
            work_area,
            scale,
            &payload.file_type,
            content_w,
            content_h,
            payload.cloud_placeholder || payload.network_unavailable,
            None,
        );
        self.sandbox_csp_header = SANDBOXED_HTML_CSP_HEADER.to_string();
        self.current_path = path.to_string();
        self.window_spec = Some(spec);
        self.payload = Some(payload);
        self.visible = true;
        let _ = self.render_quicklook();
    }

    fn render_quicklook(&mut self) -> Result<(), String> {
        let Some(spec) = self.window_spec else {
            return Ok(());
        };
        let rect = RectI::new(
            spec.x,
            spec.y,
            spec.x + spec.width.max(240),
            spec.y + spec.height.max(180),
        );
        let hwnd = ensure_layered_popup_window(
            &mut self.hwnd_raw,
            CLASS_QUICKLOOK_NATIVE,
            "Tools3000 QuickLook",
            Some(quicklook_wnd_proc),
            IDC_ARROW,
            rect,
            false,
            false,
            false,
            0,
        )?;
        let snap = OverlayThemeHub::global().snapshot();
        let bq = make_backdrop_query(rect, &snap);
        let scale = overlay_effective_scale_for_point((rect.left, rect.top));
        let i18n = OverlayI18n::global();
        let payload_ref = self.payload.as_ref();
        let v_playing = self.video_playing;
        let v_pos = self.video_position_ms;
        let v_dur = self.video_duration_ms;
        let v_muted = self.video_muted;

        present_layered_glass_d2d_window(
            "quicklook_native_host",
            hwnd,
            rect,
            12,
            252,
            false,
            Some(&bq),
            |gfx, rt, palette, style, bg_ctx| {
                let bounds = RectF::from_xywh(0.0, 0.0, rect.width().max(1) as f32, rect.height().max(1) as f32);
                render_quicklook_scene_d2d(
                    gfx,
                    rt,
                    bounds,
                    payload_ref,
                    v_playing,
                    v_pos,
                    v_dur,
                    v_muted,
                    scale,
                    palette,
                    style,
                    bg_ctx,
                    i18n,
                );
            },
        )
    }

    pub fn set_video_playing(&mut self, playing: bool) {
        self.video_playing = playing;
        if self.visible {
            let _ = self.render_quicklook();
        }
    }

    pub fn apply_video_control(&mut self, action: &str, payload: &serde_json::Value) {
        match action {
            "play" => self.video_playing = true,
            "pause" => self.video_playing = false,
            "toggle" => self.video_playing = !self.video_playing,
            "mute" => self.video_muted = true,
            "unmute" => self.video_muted = false,
            "toggleMute" => self.video_muted = !self.video_muted,
            "seek" => {
                if let Some(pos) = payload.get("positionMs").and_then(|v| v.as_u64()) {
                    self.video_position_ms = pos.min(self.video_duration_ms.max(pos));
                }
            }
            _ => {
                if let Some(p) = payload.get("playing").and_then(|v| v.as_bool()) {
                    self.video_playing = p;
                }
                if let Some(m) = payload.get("muted").and_then(|v| v.as_bool()) {
                    self.video_muted = m;
                }
                if let Some(pos) = payload.get("positionMs").and_then(|v| v.as_u64()) {
                    self.video_position_ms = pos.min(self.video_duration_ms.max(pos));
                }
            }
        }
        if self.visible {
            let _ = self.render_quicklook();
        }
    }

    pub fn video_state_json(&self) -> serde_json::Value {
        json!({
            "ok": true,
            "playing": self.video_playing,
            "positionMs": self.video_position_ms,
            "durationMs": self.video_duration_ms,
            "muted": self.video_muted
        })
    }

    /// Rule-H1：同目录系统右键菜单或外部打开委托 P4 `Tools3000_Worker.exe`。
    pub fn request_worker_shell_open(&self, path: &str) -> u64 {
        OverlayIpcClient::global().delegate_to_worker(
            "shell-menu",
            "openDefault",
            json!({ "path": path }),
            |_| {},
        )
    }

    pub fn hit_test_at(&self, x_dip: f32, y_dip: f32, is_rtl: bool) -> Option<&'static str> {
        let spec = self.window_spec?;
        let bounds = RectF::from_xywh(0.0, 0.0, spec.width.max(1) as f32, spec.height.max(1) as f32);
        let s = overlay_effective_scale_for_point((spec.x, spec.y)).clamp(0.85, 3.0);
        let pad = 14.0 * s;
        let in_rc = |rc: RectF| -> bool {
            x_dip >= rc.left - 2.0
                && x_dip <= rc.right + 2.0
                && y_dip >= rc.top - 2.0
                && y_dip <= rc.bottom + 2.0
        };

        let close_rc = rtl_rect(
            bounds,
            RectF::from_xywh(bounds.right - pad - 28.0 * s, bounds.top + 12.0 * s, 28.0 * s, 28.0 * s),
            is_rtl,
        );
        if in_rc(close_rc) {
            return Some("close");
        }
        let open_rc = rtl_rect(
            bounds,
            RectF::from_xywh(bounds.right - pad - 62.0 * s, bounds.top + 12.0 * s, 28.0 * s, 28.0 * s),
            is_rtl,
        );
        if in_rc(open_rc) && !self.current_path.is_empty() {
            return Some("open_external");
        }
        if self.video_duration_ms > 0 {
            let mute_rc = rtl_rect(
                bounds,
                RectF::from_xywh(bounds.left + pad, bounds.bottom - 36.0 * s, 26.0 * s, 26.0 * s),
                is_rtl,
            );
            if in_rc(mute_rc) {
                return Some("toggle_mute");
            }
        }
        None
    }

    pub fn handle_click_at(&mut self, x_dip: f32, y_dip: f32, is_rtl: bool) -> Option<&'static str> {
        let hit = self.hit_test_at(x_dip, y_dip, is_rtl)?;
        match hit {
            "close" => {
                self.close();
                Some("close")
            }
            "open_external" => {
                let _ = self.request_worker_shell_open(&self.current_path);
                Some("open_external")
            }
            "toggle_mute" => {
                self.video_muted = !self.video_muted;
                if self.visible {
                    let _ = self.render_quicklook();
                }
                Some("toggle_mute")
            }
            _ => None,
        }
    }

    pub fn close(&mut self) {
        if self.visible {
            self.visible = false;
            self.video_playing = false;
            self.hovered_button = None;
            hide_native_window("quicklook_native_host", self.hwnd_raw);
        }
    }
}

/// 纯 D2D 渲染 QuickLook 原生预览卡片。
#[allow(clippy::too_many_arguments)]
pub fn render_quicklook_scene_d2d(
    gfx: &SharedGraphics,
    rt: &windows::Win32::Graphics::Direct2D::ID2D1RenderTarget,
    bounds: RectF,
    payload: Option<&QuickLookPreviewPayload>,
    video_playing: bool,
    video_position_ms: u64,
    video_duration_ms: u64,
    video_muted: bool,
    scale: f32,
    palette: &ThemePalette,
    floating_style: FloatingOverlayStyle,
    backdrop: Option<&GlassBackdropContext>,
    i18n: &OverlayI18n,
) {
    if !bounds.is_valid() {
        return;
    }
    let s = scale.clamp(0.85, 3.0);
    let pad = 16.0 * s;
    let is_rtl = i18n.is_rtl();

    draw_themed_window_card_d2d(rt, bounds, 12.0 * s, palette, floating_style, backdrop, false);

    let title = payload
        .map(|p| p.name.clone())
        .filter(|n| !n.is_empty())
        .unwrap_or_else(|| "QuickLook".to_string());

    // 顶栏：文件名 + 语义徽标 (CLOUD / OFFLINE / 类型) + 外部打开 + 关闭按钮
    let close_rc = rtl_rect(
        bounds,
        RectF::from_xywh(bounds.right - pad - 28.0 * s, bounds.top + 12.0 * s, 28.0 * s, 28.0 * s),
        is_rtl,
    );
    let open_rc = rtl_rect(
        bounds,
        RectF::from_xywh(bounds.right - pad - 62.0 * s, bounds.top + 12.0 * s, 28.0 * s, 28.0 * s),
        is_rtl,
    );
    draw_icon_pill_button_d2d(
        gfx,
        rt,
        &IconPillButtonParams {
            rect: open_rc,
            radius: 7.0 * s,
            icon: Some(VectorIconId::ActionExternalLink),
            icon_size_dip: 14.0 * s.min(1.2),
            ..Default::default()
        },
        palette,
        i18n,
    );
    draw_icon_pill_button_d2d(
        gfx,
        rt,
        &IconPillButtonParams {
            rect: close_rc,
            radius: 7.0 * s,
            icon: Some(VectorIconId::ActionClose),
            icon_size_dip: 14.0 * s.min(1.2),
            ..Default::default()
        },
        palette,
        i18n,
    );

    if let Some(p) = payload {
        let badge_txt = match p.semantic_badge {
            QuickLookSemanticBadge::Cloud => "CLOUD".to_string(),
            QuickLookSemanticBadge::Offline => "OFFLINE".to_string(),
            QuickLookSemanticBadge::None => p.file_type.to_ascii_uppercase(),
        };
        let badge_col = match p.semantic_badge {
            QuickLookSemanticBadge::Cloud => palette.accent_text,
            QuickLookSemanticBadge::Offline => resolve_wcag_accessible_fg(
                ColorF::rgb_u8(217, 119, 6, 1.0),
                palette.panel_bg,
                palette,
            ),
            QuickLookSemanticBadge::None => palette.secondary_text,
        };
        let badge_rc = rtl_rect(
            bounds,
            RectF::from_xywh(bounds.right - pad - 156.0 * s, bounds.top + 14.0 * s, 86.0 * s, 24.0 * s),
            is_rtl,
        );
        draw_badge_pill_d2d(
            gfx,
            rt,
            badge_rc,
            6.0 * s,
            &badge_txt,
            palette.chip_bg,
            Some(badge_col.with_alpha(0.45)),
            badge_col,
            11.8,
            i18n,
        );
    }

    if let Ok(tfmt) = overlay_text_format(
        &gfx.dwrite_factory,
        None,
        14.0,
        TextWeight::SemiBold,
        TextAlign::Leading,
        TextParaAlign::Center,
        false,
        i18n,
    ) {
        let fg = resolve_wcag_accessible_fg(palette.primary_text, palette.panel_bg, palette);
        let trc = rtl_rect(
            bounds,
            RectF::new(bounds.left + pad, bounds.top + 10.0 * s, bounds.right - pad - 166.0 * s, bounds.top + 42.0 * s),
            is_rtl,
        );
        draw_dwrite_text(rt, &title, &tfmt, trc, fg);
    }

    draw_line(
        rt,
        PointF::new(bounds.left + pad, bounds.top + 48.0 * s),
        PointF::new(bounds.right - pad, bounds.top + 48.0 * s),
        1.0,
        palette.divider,
    );

    let body_rc = RectF::new(
        bounds.left + pad,
        bounds.top + 58.0 * s,
        bounds.right - pad,
        bounds.bottom - 44.0 * s,
    );
    fill_rounded_rect(rt, body_rc, 8.0 * s, palette.chip_bg);
    draw_rounded_rect(rt, body_rc, 8.0 * s, 1.0, palette.chip_border);

    let body_text = if video_duration_ms > 0 {
        format!(
            "{}  |  {}/{} ms",
            if video_playing {
                i18n.tr("播放", "Play Media")
            } else {
                i18n.tr("暂停", "Pause Media")
            },
            video_position_ms,
            video_duration_ms
        )
    } else if let Some(p) = payload {
        if !p.content.is_empty() {
            p.content.clone()
        } else {
            format!("{} · {}", p.path, p.formatted_size)
        }
    } else {
        String::new()
    };

    if let Ok(bfmt) = overlay_text_format(
        &gfx.dwrite_factory,
        None,
        12.5,
        TextWeight::Medium,
        TextAlign::Leading,
        TextParaAlign::Near,
        true,
        i18n,
    ) {
        let fg = resolve_wcag_accessible_fg(palette.primary_text, palette.panel_bg, palette);
        draw_dwrite_text(rt, &body_text, &bfmt, body_rc.inset(12.0 * s, 10.0 * s), fg);
    }

    // 底栏元数据与音视频静音指示
    if video_duration_ms > 0 {
        let mute_rc = rtl_rect(
            bounds,
            RectF::from_xywh(bounds.left + pad, bounds.bottom - 36.0 * s, 26.0 * s, 26.0 * s),
            is_rtl,
        );
        draw_icon_pill_button_d2d(
            gfx,
            rt,
            &IconPillButtonParams {
                rect: mute_rc,
                radius: 6.0 * s,
                icon: Some(if video_muted {
                    VectorIconId::ActionSpeakerMuted
                } else {
                    VectorIconId::ActionSpeaker
                }),
                icon_size_dip: 14.0 * s.min(1.2),
                ..Default::default()
            },
            palette,
            i18n,
        );
    }
    if let Some(p) = payload
        && let Ok(ffmt) = overlay_text_format(
            &gfx.dwrite_factory,
            None,
            11.8,
            TextWeight::Medium,
            TextAlign::Trailing,
            TextParaAlign::Center,
            false,
            i18n,
        )
    {
        let meta = format!("{} · {}", p.formatted_size, p.safe_probe_status);
        let fg = resolve_wcag_accessible_fg(palette.secondary_text, palette.panel_bg, palette);
        draw_dwrite_text(
            rt,
            &meta,
            &ffmt,
            RectF::new(bounds.left + pad + 40.0 * s, bounds.bottom - 36.0 * s, bounds.right - pad, bounds.bottom - 10.0 * s),
            fg,
        );
    }
    let _ = ColorF::TRANSPARENT;
}

pub(super) unsafe extern "system" fn window_picker_wnd_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    match msg {
        WM_MOUSEMOVE => {
            let mut pt = POINT::default();
            let _ = unsafe { GetCursorPos(&mut pt) };
            if let Ok(mut g) = global_screen_window_picker().lock()
                && g.active
                && g.probe_window_at_point(pt, true).is_some()
            {
                let _ = g.render_picker();
            }
            LRESULT(0)
        }
        WM_LBUTTONUP => {
            let picked = if let Ok(mut g) = global_screen_window_picker().lock() {
                let h = g.hovered_hwnd;
                let r = g.hovered_rect;
                g.cancel_or_finish();
                Some((h, r))
            } else {
                None
            };
            if let Some((h, r)) = picked
                && OverlayIpcClient::global().has_pipe_session()
            {
                let _ = OverlayIpcClient::global().notify_host(
                    "window.picked",
                    json!({
                        "hwnd": h,
                        "rect": { "x": r.left, "y": r.top, "width": r.width(), "height": r.height() }
                    }),
                );
            }
            LRESULT(0)
        }
        WM_RBUTTONUP => {
            if let Ok(mut g) = global_screen_window_picker().lock() {
                g.cancel_or_finish();
            }
            LRESULT(0)
        }
        WM_SETCURSOR => {
            if let Ok(cur) = unsafe { LoadCursorW(None, IDC_CROSS) } {
                unsafe { SetCursor(Some(cur)) };
            }
            LRESULT(1)
        }
        WM_SYSCOMMAND => {
            let cmd = (wparam.0 as u32) & 0xFFF0;
            if cmd == SC_KEYMENU || cmd == SC_CONTEXTHELP {
                return LRESULT(0);
            }
            unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) }
        }
        WM_KEYDOWN if wparam.0 as u16 == VK_ESCAPE.0 => {
            if let Ok(mut g) = global_screen_window_picker().lock() {
                g.cancel_or_finish();
            }
            LRESULT(0)
        }
        WM_CLOSE => {
            if let Ok(mut g) = global_screen_window_picker().lock() {
                g.cancel_or_finish();
            }
            LRESULT(0)
        }
        _ => unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) },
    }
}

pub(super) unsafe extern "system" fn quicklook_wnd_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    match msg {
        WM_SYSCOMMAND => {
            let cmd = (wparam.0 as u32) & 0xFFF0;
            if cmd == SC_KEYMENU || cmd == SC_CONTEXTHELP {
                return LRESULT(0);
            }
            unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) }
        }
        WM_SETCURSOR => {
            let mut pt = POINT::default();
            let mut over_btn = false;
            if unsafe { GetCursorPos(&mut pt) }.is_ok() {
                let mut rc = RECT::default();
                if unsafe { GetWindowRect(hwnd, &mut rc) }.is_ok() {
                    let x = (pt.x - rc.left) as f32;
                    let y = (pt.y - rc.top) as f32;
                    let is_rtl = OverlayI18n::global().is_rtl();
                    if let Ok(g) = global_quicklook_host().lock() {
                        over_btn = g.hit_test_at(x, y, is_rtl).is_some();
                    }
                }
            }
            let cid = if over_btn { IDC_HAND } else { IDC_ARROW };
            if let Ok(cur) = unsafe { LoadCursorW(None, cid) } {
                unsafe { SetCursor(Some(cur)) };
            }
            LRESULT(1)
        }
        WM_MOUSEMOVE => {
            unsafe {
                let mut tme = TRACKMOUSEEVENT {
                    cbSize: std::mem::size_of::<TRACKMOUSEEVENT>() as u32,
                    dwFlags: TME_LEAVE,
                    hwndTrack: hwnd,
                    dwHoverTime: 0,
                };
                let _ = TrackMouseEvent(&mut tme);
            }
            let x = (lparam.0 & 0xFFFF) as i16 as f32;
            let y = ((lparam.0 >> 16) & 0xFFFF) as i16 as f32;
            let is_rtl = OverlayI18n::global().is_rtl();
            if let Ok(mut g) = global_quicklook_host().lock() {
                let hit = g.hit_test_at(x, y, is_rtl);
                if g.hovered_button != hit {
                    g.hovered_button = hit;
                    if g.visible {
                        let _ = g.render_quicklook();
                    }
                }
            }
            LRESULT(0)
        }
        WM_MOUSELEAVE => {
            if let Ok(mut g) = global_quicklook_host().lock()
                && g.hovered_button.take().is_some()
                && g.visible
            {
                let _ = g.render_quicklook();
            }
            LRESULT(0)
        }
        WM_LBUTTONUP => {
            let x = (lparam.0 & 0xFFFF) as i16 as f32;
            let y = ((lparam.0 >> 16) & 0xFFFF) as i16 as f32;
            let is_rtl = OverlayI18n::global().is_rtl();
            if let Ok(mut g) = global_quicklook_host().lock() {
                let _ = g.handle_click_at(x, y, is_rtl);
            }
            LRESULT(0)
        }
        WM_KEYDOWN if wparam.0 as u16 == VK_ESCAPE.0 => {
            if let Ok(mut g) = global_quicklook_host().lock() {
                g.close();
            }
            LRESULT(0)
        }
        WM_CLOSE => {
            if let Ok(mut g) = global_quicklook_host().lock() {
                g.close();
            }
            LRESULT(0)
        }
        _ => unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) },
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use t3k_overlays::SANDBOXED_HTML_CSP_HEADER;
    use t3k_system::safe_path::{PathMediaClass, ProbeStatus};

    #[test]
    fn quicklook_cloud_placeholder_never_blocks_and_video_state_works() {
        let _ui = crate::native_win::lock_test_ui();
        let mut ql = QuickLookNativeHost::default();
        let probe = SafePathProbeResult {
            status: ProbeStatus::CloudPlaceholderBlocked,
            attributes: 0,
            media_class: PathMediaClass::LocalFixed,
            resolved_path: r"C:\OneDrive\design.png".to_string(),
            is_directory: false,
            is_cloud_placeholder: true,
            from_circuit_breaker: false,
            used_elevated_unc_fallback: false,
            win32_error: 0,
            file_size: 4096,
        };
        ql.open_from_safe_probe(
            r"C:\OneDrive\design.png",
            &probe,
            RectI::new(0, 0, 1920, 1040),
            1200,
            800,
        );
        assert!(ql.visible);
        assert!(ql.payload.as_ref().is_some_and(|p| p.cloud_placeholder));
        assert_eq!(ql.sandbox_csp_header, SANDBOXED_HTML_CSP_HEADER);
        ql.apply_video_control("toggle", &json!({}));
        assert!(ql.video_playing);
        assert_eq!(ql.video_state_json()["playing"], json!(true));
        ql.close();
        crate::native_win::destroy_native_window("quicklook_native_host", &mut ql.hwnd_raw);
    }

    #[test]
    fn quicklook_rtl_click_hits_mute_open_and_close_buttons() {
        let mut ql = QuickLookNativeHost {
            visible: false,
            current_path: r"D:\Media\demo.mp4".to_string(),
            video_duration_ms: 12000,
            window_spec: Some(QuickLookWindowRectSpec {
                x: 100,
                y: 100,
                width: 800,
                height: 600,
            }),
            ..Default::default()
        };
        let s = overlay_effective_scale_for_point((100, 100)).clamp(0.85, 3.0);
        let pad = 14.0 * s;

        // RTL 下静音按钮从左下镜像到右下
        let mute_x_rtl = 800.0 - pad - 13.0 * s;
        let mute_y = 600.0 - 23.0 * s;
        assert_eq!(ql.handle_click_at(mute_x_rtl, mute_y, true), Some("toggle_mute"));
        assert!(ql.video_muted);

        // RTL 下打开按钮从右上镜像到左上
        let open_x_rtl = pad + 48.0 * s;
        let head_y = 26.0 * s;
        assert_eq!(ql.handle_click_at(open_x_rtl, head_y, true), Some("open_external"));

        // RTL 下关闭按钮在左上角
        let close_x_rtl = pad + 14.0 * s;
        assert_eq!(ql.handle_click_at(close_x_rtl, head_y, true), Some("close"));
    }

    #[test]
    fn screen_window_picker_uses_wda_none_and_right_click_cancels() {
        use windows::Win32::UI::WindowsAndMessaging::{GetWindowDisplayAffinity, WDA_NONE};

        let _ui = crate::native_win::lock_test_ui();
        {
            let mut g = global_screen_window_picker().lock().unwrap();
            g.start(RectI::new(0, 0, 800, 600));
            assert!(g.active);
            assert_ne!(g.hwnd_raw, 0);
            let mut affinity = 0u32;
            let ok = unsafe {
                GetWindowDisplayAffinity(HWND(g.hwnd_raw as *mut std::ffi::c_void), &mut affinity)
            }
            .is_ok();
            assert!(ok);
            assert_eq!(affinity, WDA_NONE.0);
        }
        let hwnd = global_screen_window_picker().lock().unwrap().hwnd_raw;
        unsafe {
            let _ = window_picker_wnd_proc(
                HWND(hwnd as *mut std::ffi::c_void),
                WM_RBUTTONUP,
                WPARAM(0),
                LPARAM(0),
            );
        }
        {
            let mut g = global_screen_window_picker().lock().unwrap();
            assert!(!g.active);
            crate::native_win::destroy_native_window("screen_window_picker", &mut g.hwnd_raw);
        }
    }
}

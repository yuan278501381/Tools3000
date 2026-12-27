//! 演播室预览与剪辑主窗 (`studio_ocr/studio_preview.rs` — `Tools3000_StudioPreviewWindow`)。
//!
//! 核心职责：
//! 1. 接入 `t3k-capture-record` 的 `StudioTimelineData`、`StudioRenderConfig`、`StudioExportOptions`、
//!    `StudioRenderRecoveryPolicy`（三级渲染降级与关闭逃生门）及 `#556` 安全夹紧 (`compute_safe_preview_canvas_size`)；
//! 2. 创建真实 `Tools3000_StudioPreviewWindow` HWND + D2D 预览画布、时间轴拖拽刻度与播放/导出交互、
//!    `Esc` 逃生门关闭；
//! 3. 接入 `StudioSessionStore` 自动工程快照与毒丸崩溃熔断器；
//! 4. 导出成片时统一经 `OverlayIpcClient::global().delegate_to_worker("studio-export", ...)` 委托 P4 `Tools3000_Worker.exe`。

use std::path::Path;
use std::sync::{Mutex, OnceLock};

use serde_json::json;
use t3k_capture_record::{
    ExportProgressState, StudioExportJobPayload, StudioExportOptions,
    StudioPreviewCanvasDimensions, StudioRenderConfig, StudioRenderRecoveryPolicy,
    StudioRecoveryGateDecision, StudioRecoverySession, StudioSessionStore, StudioTimelineData,
    compute_safe_preview_canvas_size, should_bypass_in_canvas_close_confirm,
};
use t3k_graphics::{ColorF, RectF, RectI};
use t3k_logging::{t3k_info, t3k_warn};
use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, WPARAM};
use windows::Win32::UI::Input::KeyboardAndMouse::VK_ESCAPE;
use windows::Win32::UI::WindowsAndMessaging::{
    DefWindowProcW, IDC_ARROW, WM_CLOSE, WM_KEYDOWN, WM_LBUTTONUP,
};

use crate::ipc_client::OverlayIpcClient;
use crate::native_win::{
    color_to_d2d, draw_themed_card_d2d, draw_themed_text_d2d, ensure_layered_popup_window,
    hide_native_window, make_backdrop_query, present_layered_d2d_window,
};
use crate::render::d2d::{TextAlign, TextParaAlign, TextWeight, rect_f, rounded_rect};
use crate::theme_sync::OverlayThemeHub;

pub const CLASS_STUDIO_PREVIEW: &str = "Tools3000_StudioPreviewWindow";

/// 演播室预览窗口宿主模型。
#[derive(Debug, Clone)]
pub struct StudioPreviewWindow {
    pub visible: bool,
    pub preparing_session: bool,
    pub has_render_target: bool,
    pub render_target_unavailable: bool,
    pub window_rect: RectI,
    pub raw_video_path: String,
    pub source_width: u32,
    pub source_height: u32,
    pub preview_canvas: StudioPreviewCanvasDimensions,
    pub playhead_sec: f64,
    pub playing: bool,
    pub timeline: StudioTimelineData,
    pub render_config: StudioRenderConfig,
    pub export_opts: StudioExportOptions,
    pub export_progress: ExportProgressState,
    pub recovery_policy: StudioRenderRecoveryPolicy,
    pub hwnd_raw: usize,
}

impl Default for StudioPreviewWindow {
    fn default() -> Self {
        let win_rect = RectI::new(140, 80, 1260, 760);
        Self {
            visible: false,
            preparing_session: false,
            has_render_target: true,
            render_target_unavailable: false,
            window_rect: win_rect,
            raw_video_path: String::new(),
            source_width: 1920,
            source_height: 1080,
            preview_canvas: compute_safe_preview_canvas_size(
                1920,
                1080,
                win_rect.width() as u32,
                win_rect.height() as u32,
                false,
            ),
            playhead_sec: 0.0,
            playing: false,
            timeline: StudioTimelineData::default(),
            render_config: StudioRenderConfig::default(),
            export_opts: StudioExportOptions::default(),
            export_progress: ExportProgressState::Running,
            recovery_policy: StudioRenderRecoveryPolicy::default(),
            hwnd_raw: 0,
        }
    }
}

impl StudioPreviewWindow {
    /// 打开演播室预览会话并创建真实 `Tools3000_StudioPreviewWindow` HWND。
    pub fn open_session(
        &mut self,
        raw_video_path: impl Into<String>,
        source_width: u32,
        source_height: u32,
        fast_preview: bool,
    ) {
        let w = source_width.max(2);
        let h = source_height.max(2);
        self.raw_video_path = raw_video_path.into();
        self.source_width = w;
        self.source_height = h;
        self.preview_canvas = compute_safe_preview_canvas_size(
            w,
            h,
            self.window_rect.width().max(320) as u32,
            self.window_rect.height().max(240) as u32,
            fast_preview,
        );
        self.playhead_sec = 0.0;
        self.visible = true;
        self.preparing_session = false;
        self.export_progress = ExportProgressState::Running;

        let _ = self.render_preview_window();
        t3k_info!(
            "演播室预览已打开: raw={}, src={}x{}, canvas={}x{}",
            self.raw_video_path,
            w,
            h,
            self.preview_canvas.width,
            self.preview_canvas.height
        );
    }

    pub fn render_preview_window(&mut self) -> Result<(), String> {
        if !self.visible {
            return Ok(());
        }
        let rect = self.window_rect;
        let hwnd = ensure_layered_popup_window(
            &mut self.hwnd_raw,
            CLASS_STUDIO_PREVIEW,
            "Tools3000 Studio Preview",
            Some(studio_preview_wnd_proc),
            IDC_ARROW,
            rect,
            false,
            false,
            false,
            0,
        )?;
        let snap = OverlayThemeHub::global().snapshot();
        let bq = make_backdrop_query(rect, &snap);
        let title = format!(
            "Studio Preview ({}x{}) | {}",
            self.preview_canvas.width,
            self.preview_canvas.height,
            self.raw_video_path
        );
        let play_lbl = if self.playing { "Pause" } else { "Play" };
        let dur_sec = ((self.timeline.duration_ms.max(1000)) as f64) / 1000.0;
        let ratio = (self.playhead_sec / dur_sec).clamp(0.0, 1.0) as f32;
        let time_lbl = format!("{:.1}s / {:.1}s", self.playhead_sec, dur_sec);

        let res = present_layered_d2d_window(
            "studio_preview_window",
            hwnd,
            rect,
            12,
            254,
            false,
            Some(&bq),
            |gfx, rt, palette, style| {
                let w = rect.width().max(320) as f32;
                let h = rect.height().max(240) as f32;
                draw_themed_card_d2d(rt, w, h, 12.0, palette, style);
                draw_themed_text_d2d(
                    gfx,
                    rt,
                    &title,
                    RectF::new(16.0, 10.0, w - 90.0, 38.0),
                    palette.primary_text,
                    13.0,
                    TextWeight::SemiBold,
                    TextAlign::Leading,
                    TextParaAlign::Center,
                );
                draw_themed_text_d2d(
                    gfx,
                    rt,
                    "Esc Close",
                    RectF::new(w - 94.0, 10.0, w - 14.0, 38.0),
                    palette.accent,
                    12.0,
                    TextWeight::SemiBold,
                    TextAlign::Trailing,
                    TextParaAlign::Center,
                );

                // 中央预览舞台框
                let stage = rect_f(24.0, 48.0, w - 24.0, h - 92.0);
                if let Ok(st_br) = unsafe {
                    rt.CreateSolidColorBrush(&color_to_d2d(ColorF::rgba(0.08, 0.09, 0.12, 1.0)), None)
                } {
                    let rr = rounded_rect(stage, 8.0);
                    unsafe {
                        rt.FillRoundedRectangle(&rr, &st_br);
                    }
                }
                draw_themed_text_d2d(
                    gfx,
                    rt,
                    &format!("Canvas {}x{}", self.preview_canvas.width, self.preview_canvas.height),
                    RectF::new(stage.left, stage.top, stage.right, stage.bottom),
                    palette.secondary_text,
                    14.0,
                    TextWeight::Medium,
                    TextAlign::Center,
                    TextParaAlign::Center,
                );

                // 底部时间轴轨道与控制条
                let track_y = h - 58.0;
                if let Ok(trk_bg) =
                    unsafe { rt.CreateSolidColorBrush(&color_to_d2d(palette.panel_border), None) }
                    && let Ok(trk_fg) =
                        unsafe { rt.CreateSolidColorBrush(&color_to_d2d(palette.accent), None) }
                {
                    unsafe {
                        rt.FillRectangle(&rect_f(24.0, track_y, w - 24.0, track_y + 6.0), &trk_bg);
                        let fill_w = (w - 48.0) * ratio;
                        rt.FillRectangle(
                            &rect_f(24.0, track_y, 24.0 + fill_w, track_y + 6.0),
                            &trk_fg,
                        );
                    }
                }
                draw_themed_text_d2d(
                    gfx,
                    rt,
                    play_lbl,
                    RectF::new(24.0, h - 44.0, 96.0, h - 12.0),
                    palette.accent,
                    12.5,
                    TextWeight::Bold,
                    TextAlign::Leading,
                    TextParaAlign::Center,
                );
                draw_themed_text_d2d(
                    gfx,
                    rt,
                    &time_lbl,
                    RectF::new(104.0, h - 44.0, 260.0, h - 12.0),
                    palette.primary_text,
                    12.0,
                    TextWeight::Medium,
                    TextAlign::Leading,
                    TextParaAlign::Center,
                );
                draw_themed_text_d2d(
                    gfx,
                    rt,
                    "Export",
                    RectF::new(w - 110.0, h - 44.0, w - 24.0, h - 12.0),
                    palette.accent,
                    12.5,
                    TextWeight::Bold,
                    TextAlign::Trailing,
                    TextParaAlign::Center,
                );
            },
        );
        if let Err(err) = res {
            let _ = self.on_end_draw_hresult(-1);
            return Err(err);
        }
        Ok(())
    }

    pub fn scrub_timeline(&mut self, ratio: f64) {
        let dur_sec = ((self.timeline.duration_ms.max(1000)) as f64) / 1000.0;
        self.playhead_sec = (ratio.clamp(0.0, 1.0)) * dur_sec;
        if self.visible {
            let _ = self.render_preview_window();
        }
    }

    pub fn toggle_play(&mut self) {
        self.playing = !self.playing;
        if self.visible {
            let _ = self.render_preview_window();
        }
    }

    /// 检查当前是否应触发关闭逃生门（直接旁路自绘确认弹窗，100% 保留原始 MP4）。
    pub fn should_bypass_close_dialog(&self) -> bool {
        should_bypass_in_canvas_close_confirm(
            self.has_render_target,
            self.render_target_unavailable,
            self.preparing_session,
        )
    }

    /// 汇报 D2D `EndDraw` 结果给三级自愈状态机，达到熔断线时安全退场但绝不删原片。
    pub fn on_end_draw_hresult(&mut self, hr: i32) -> bool {
        let decision = self.recovery_policy.record_end_draw_result(hr);
        if decision.should_abort_session {
            self.render_target_unavailable = true;
            t3k_warn!(
                "演播室渲染连续失败达到熔断线，已开启关闭逃生门并完整保留原片: {}",
                self.raw_video_path
            );
            self.close_window();
            return false;
        }
        decision.succeeded
    }

    /// 通过 `StudioSessionStore` 保存可恢复工程，或执行毒丸崩溃检查。
    pub fn save_recovery_snapshot(&self, recovery_dir: &Path) -> bool {
        if self.raw_video_path.trim().is_empty() {
            return false;
        }
        let session = StudioRecoverySession {
            raw_video_path_utf8: self.raw_video_path.clone(),
            recorded_duration_sec: (self.timeline.duration_ms.max(0) as f64) / 1000.0,
            playhead_kept_sec: self.playhead_sec,
            config: self.render_config.clone(),
            timeline: self.timeline.clone(),
            export_opts: self.export_opts,
            ..Default::default()
        };
        StudioSessionStore::save_session_to_dir(recovery_dir, &session)
    }

    /// 从目录尝试读取并触发毒丸熔断器门禁（连续崩溃 >= 2 次自动隔离 JSON，保留原始 MP4）。
    pub fn evaluate_startup_recovery(&mut self, recovery_dir: &Path) -> StudioRecoveryGateDecision {
        let res = StudioSessionStore::begin_recovery_attempt_from_dir(recovery_dir, 0, true);
        if res.decision == StudioRecoveryGateDecision::ProceedRecovery
            && let Some(sess) = res.session
        {
            self.render_config = sess.config;
            self.timeline = sess.timeline;
            self.export_opts = sess.export_opts;
            self.open_session(
                sess.raw_video_path_utf8,
                self.source_width,
                self.source_height,
                false,
            );
            self.playhead_sec = sess.playhead_kept_sec;
        }
        res.decision
    }

    /// 委托 P1 -> P4 `Tools3000_Worker.exe` 执行 `studio-export` 合成导出。
    pub fn request_worker_export(&self, output_path: &str) -> u64 {
        let payload = StudioExportJobPayload {
            raw_input_path_utf8: self.raw_video_path.clone(),
            final_output_path_utf8: output_path.to_string(),
            trace_id: String::new(),
            config: self.render_config.clone(),
            timeline: self.timeline.clone(),
            export_opts: self.export_opts,
        };
        let params = serde_json::to_value(payload).unwrap_or_else(|_| json!({}));
        OverlayIpcClient::global().delegate_to_worker("studio-export", "export", params, |_| {})
    }

    pub fn close_window(&mut self) {
        if self.visible {
            self.visible = false;
            self.playing = false;
            hide_native_window("studio_preview_window", self.hwnd_raw);
        }
    }
}

static STUDIO_PREVIEW: OnceLock<Mutex<StudioPreviewWindow>> = OnceLock::new();

pub fn global_studio_preview() -> &'static Mutex<StudioPreviewWindow> {
    STUDIO_PREVIEW.get_or_init(|| Mutex::new(StudioPreviewWindow::default()))
}

unsafe extern "system" fn studio_preview_wnd_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    match msg {
        WM_LBUTTONUP => {
            let x = (lparam.0 & 0xFFFF) as i16 as f32;
            let y = ((lparam.0 >> 16) & 0xFFFF) as i16 as f32;
            if let Ok(mut g) = global_studio_preview().lock() {
                let w = g.window_rect.width().max(320) as f32;
                let h = g.window_rect.height().max(240) as f32;
                if y <= 40.0 && x >= w - 100.0 {
                    let _ = g.should_bypass_close_dialog();
                    g.close_window();
                } else if y >= h - 72.0 && y <= h - 44.0 {
                    let ratio = ((x - 24.0) / (w - 48.0).max(1.0)) as f64;
                    g.scrub_timeline(ratio);
                } else if y > h - 44.0 {
                    if x <= 104.0 {
                        g.toggle_play();
                    } else if x >= w - 115.0 {
                        let out = format!("{}.export.mp4", g.raw_video_path);
                        let _ = g.request_worker_export(&out);
                    }
                }
            }
            LRESULT(0)
        }
        WM_KEYDOWN if wparam.0 as u16 == VK_ESCAPE.0 => {
            if let Ok(mut g) = global_studio_preview().lock() {
                let _ = g.should_bypass_close_dialog();
                g.close_window();
            }
            LRESULT(0)
        }
        WM_CLOSE => {
            if let Ok(mut g) = global_studio_preview().lock() {
                let _ = g.should_bypass_close_dialog();
                g.close_window();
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
    fn ultra_flat_resolution_and_escape_hatch_remain_safe() {
        let _ui_guard = crate::native_win::lock_test_ui();
        let mut win = StudioPreviewWindow::default();
        win.open_session(r"C:\Temp\demo_394x64.mp4", 394, 64, true);
        assert!(win.visible);
        assert!(win.preview_canvas.width >= 64 && win.preview_canvas.height >= 64);
        assert!(!win.should_bypass_close_dialog());

        win.render_target_unavailable = true;
        assert!(win.should_bypass_close_dialog());
        win.close_window();
        assert!(!win.visible);
        crate::native_win::destroy_native_window("studio_preview_window", &mut win.hwnd_raw);
    }
}

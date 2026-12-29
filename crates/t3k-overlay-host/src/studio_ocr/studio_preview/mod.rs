//! 录屏演播室窗口 (`Tools3000_StudioPreviewWindow`)。
//!
//! 对接 `crates/t3k-capture-record` 与 C++ `StudioPreviewWindow*.cpp` 蓝图，完整提供：
//! 1. `#556` 极扁分辨率安全画布钳位、`StudioRenderRecoveryPolicy` 三级自愈逃生门与 `StudioSessionStore` 毒丸崩溃恢复；
//! 2. `WS_OVERLAPPEDWINDOW | WS_CLIPCHILDREN` 原生无边框宿主、动态 `DwmExtendFrameIntoClientArea`、`WM_NCCALCSIZE`/`WM_NCHITTEST`/`WM_GETMINMAXINFO` 与 5 档主题材质适配；
//! 3. 媒体基础动态解码（缩略图胶片条 + 音频 PCM 提取 + `StudioAudioPlayer` 播放同步）；
//! 4. 左侧 6 栏检视抽屉（背景 / 运镜 / 光标 / 标注 / 音频 / 水印）+ 3 轨时间轴 + 非破坏性导出交付卡片；
//! 5. 无头快照渲染入口 `StudioPreviewSnapshot` + `render_studio_preview_snapshot_to_d2d`。

pub mod drawers;
pub mod export_ui;
pub mod input;
mod input_actions;
pub mod render;
mod stage_render;
pub mod timeline;
pub mod video_decoder;

use std::cell::RefCell;
use std::collections::HashMap;
use std::ffi::c_void;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use std::thread::JoinHandle;

use t3k_capture_record::{
    ExportProgressState, PcmStreamBuffer, RecoveryStabilityTracker, StudioAnnotationKind,
    StudioAudioPlayer, StudioExportFormat, StudioExportOptions, StudioPreviewCanvasDimensions,
    StudioRecoveryGateDecision, StudioRecoverySession, StudioRenderConfig,
    StudioRenderRecoveryPolicy, StudioSessionStore, StudioTimelineData, StudioVideoClip,
    compute_safe_preview_canvas_size, safe_clamp_f64, should_bypass_in_canvas_close_confirm,
};
use t3k_graphics::RectI;
use t3k_system::VisualThemeSnapshot;
use windows::Win32::Foundation::{D2DERR_RECREATE_TARGET, HINSTANCE, HWND};
use windows::Win32::Graphics::Direct2D::ID2D1Bitmap;
use windows::Win32::Graphics::Gdi::{
    GetMonitorInfoW, HBRUSH, InvalidateRect, MONITOR_DEFAULTTONEAREST, MONITORINFO,
    MonitorFromWindow,
};
use windows::Win32::System::LibraryLoader::{
    GetModuleHandleW, GetProcAddress, LOAD_LIBRARY_SEARCH_SYSTEM32, LoadLibraryExW,
};
use windows::Win32::UI::WindowsAndMessaging::{
    CS_DBLCLKS, CS_HREDRAW, CS_VREDRAW, CreateWindowExW, IDC_ARROW, IsWindow, KillTimer,
    LoadCursorW, RegisterClassExW, SW_HIDE, SW_SHOWNORMAL, SWP_FRAMECHANGED, SWP_NOACTIVATE,
    SWP_NOZORDER, SetForegroundWindow, SetTimer, SetWindowPos, SetWindowTextW, ShowWindow,
    WM_APP, WNDCLASSEXW, WS_CLIPCHILDREN, WS_EX_APPWINDOW, WS_OVERLAPPEDWINDOW,
};
use windows::core::{HRESULT, PCSTR, PCWSTR};

use crate::native_win::{compute_effective_ui_scale, load_sandbox_config};
use crate::overlay_i18n::OverlayI18n;
use crate::render::d2d::{HwndRenderSurface, SharedGraphics};
use crate::surface_host::{mark_window_hidden, mark_window_visible};
use crate::theme_sync::{
    DwmBackdropCache, OverlayThemeHub, apply_overlay_rounded_corners,
};

use drawers::{BackdropCategory, DrawerTab};
use export_ui::default_export_stem;
use input::{DragState, InlineTextEditState, get_hwnd_dpi_scale, now_ms, studio_preview_wnd_proc};
use render::{
    compute_studio_hit_layout_with_scroll, create_bitmap_from_bgra8_direct,
    render_studio_scene_to_d2d, resolve_studio_ui_palette,
};
#[cfg(test)]
use render::compute_studio_hit_layout;
use timeline::TimelineUndoState;
use video_decoder::{StudioVideoDecoder, load_image_bgra_wic, spawn_background_media_loader};

pub use render::{StudioPreviewSnapshot, render_studio_preview_snapshot_to_d2d};
pub use video_decoder::compute_safe_preview_canvas_dims;

pub const CLASS_STUDIO_PREVIEW: &str = "Tools3000_StudioPreviewWindow";
pub(crate) const WM_STUDIO_WORKER_EVENT: u32 = WM_APP + 0x410;
pub(crate) const TIMER_PLAYBACK_ID: usize = 1001;
pub(crate) const TIMER_STABILITY_ID: usize = 1002;

#[derive(Default)]
struct StudioGpuCache {
    gfx: Option<SharedGraphics>,
    surfaces: HashMap<usize, HwndRenderSurface>,
    last_epoch: u64,
    preview_bmp: Option<(u64, ID2D1Bitmap)>,
    thumb_bmps: Vec<(f64, ID2D1Bitmap)>,
    custom_bg_bmp: Option<(String, ID2D1Bitmap)>,
    watermark_bmp: Option<(String, ID2D1Bitmap)>,
}

thread_local! {
    static STUDIO_GPU_CACHE: RefCell<StudioGpuCache> = RefCell::new(StudioGpuCache::default());
}

pub(crate) fn resize_studio_gpu_surface(hwnd_raw: usize, pw: u32, ph: u32, dpi: u32) {
    STUDIO_GPU_CACHE.with(|cell| {
        if let Some(surf) = cell.borrow_mut().surfaces.get_mut(&hwnd_raw) {
            surf.resize(pw, ph, dpi);
        }
    });
}

pub(crate) fn release_studio_gpu_resources_for_hwnd(hwnd_raw: usize) {
    STUDIO_GPU_CACHE.with(|cell| {
        let mut cache = cell.borrow_mut();
        if let Some(mut surf) = cache.surfaces.remove(&hwnd_raw) {
            surf.release();
        }
        cache.last_epoch = 0;
        cache.preview_bmp = None;
        cache.thumb_bmps.clear();
        cache.custom_bg_bmp = None;
        cache.watermark_bmp = None;
    });
}

pub(crate) fn release_studio_thread_local_caches() {
    STUDIO_GPU_CACHE.with(|cell| {
        let mut cache = cell.borrow_mut();
        for surf in cache.surfaces.values_mut() {
            surf.release();
        }
        *cache = StudioGpuCache::default();
    });
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub(crate) enum InlineEditTarget {
    #[default]
    None,
    WatermarkText,
    ExportFilename,
    AnnotationText(usize),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum ShellPickTarget {
    CustomBackdrop,
    WatermarkLogo,
    ExportFolder,
}

#[derive(Debug, Clone)]
pub(crate) enum WorkerWakeEvent {
    MediaDecoded {
        generation: u64,
        duration_ms: u64,
        width: u32,
        height: u32,
        thumbnails: Vec<(f64, u32, u32, Vec<u8>)>,
        waveform_peaks: Vec<f32>,
        audio_pcm: Option<PcmStreamBuffer>,
    },
    ShellDialogPicked {
        generation: u64,
        target: ShellPickTarget,
        path: String,
    },
    ExportFinished {
        generation: u64,
        success: bool,
        canceled: bool,
        output_path: String,
        file_bytes: u64,
        error: String,
    },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub(crate) enum HoverPart {
    #[default]
    None,
    HeaderRawMode,
    HeaderKeepRaw,
    HeaderExport,
    HeaderMinimize,
    HeaderMaximize,
    HeaderClose,
    DrawerControl(usize),
    TimelineAddMark,
    TimelineAddZoom,
    TimelineSplit,
    TimelineDelete,
    TimelineClipSpeed,
    TimelineUndo,
    TimelineRedo,
    TimelineJumpStart,
    TimelineStepBack,
    TimelinePlayPause,
    TimelineStepFwd,
    TimelineSpeed,
    TimelineLoop,
    TimelineZoomFit,
    TimelineZoomOut,
    TimelineZoomSlider,
    TimelineZoomIn,
    TimelineAvMute,
    TimelineAvVolume,
    TimelineClip(usize),
    TimelineClipHandleL(usize),
    TimelineClipHandleR(usize),
    TimelineZoomSeg(usize),
    TimelineZoomHandleL(usize),
    TimelineZoomHandleR(usize),
    TimelineAnnotSeg(usize),
    TimelineAnnotHandleL(usize),
    TimelineAnnotHandleR(usize),
    StageAnnotHandleStart(usize),
    StageAnnotHandleEnd(usize),
    TimelineScrub,
    ModalControl(usize),
    ModalBackdrop,
}

/// 演播室窗口状态与渲染/恢复控制面（完全 `Send` 安全，D2D/COM 缓存隔离在 UI 线程局部存储）。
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

    pub(crate) video_clips: Vec<StudioVideoClip>,
    pub(crate) export_dir: String,
    pub(crate) export_name: String,
    pub(crate) export_active: bool,
    pub(crate) export_percent: f32,
    pub(crate) export_stage_text: String,
    pub(crate) audio_gain: f32,
    pub(crate) mic_gain: f32,
    pub(crate) generation_token: Arc<AtomicU64>,
    pub(crate) decoder: StudioVideoDecoder,
    pub(crate) audio_player: StudioAudioPlayer,
    pub(crate) playback_speed: f64,
    pub(crate) loop_playback: bool,
    pub(crate) preview_volume: f32,
    pub(crate) preview_muted: bool,
    pub(crate) last_tick_ms: u64,
    pub(crate) raw_mode_preview: bool,
    pub(crate) keep_raw_on_close: bool,
    pub(crate) is_maximized: bool,
    pub(crate) active_drawer: DrawerTab,
    pub(crate) drawer_collapsed: bool,
    pub(crate) drawer_scroll_y: f32,
    pub(crate) backdrop_category: BackdropCategory,
    pub(crate) selected_clip_idx: Option<usize>,
    pub(crate) selected_zoom_idx: Option<usize>,
    pub(crate) selected_annot_idx: Option<usize>,
    pub(crate) hovered_part: HoverPart,
    pub(crate) hover_timeline_sec: Option<f64>,
    pub(crate) timeline_zoom: f32,
    pub(crate) timeline_scroll_px: f32,
    pub(crate) undo_stack: Vec<TimelineUndoState>,
    pub(crate) redo_stack: Vec<TimelineUndoState>,
    pub(crate) drag_state: DragState,
    pub(crate) inline_edit: InlineTextEditState,
    pub(crate) active_annot_tool: StudioAnnotationKind,
    pub(crate) active_annot_color: u32,
    pub(crate) export_modal_open: bool,
    pub(crate) export_completed_card: bool,
    pub(crate) export_result_path: String,
    pub(crate) export_result_bytes: u64,
    pub(crate) export_save_prefs: bool,
    pub(crate) export_auto_close: bool,
    pub(crate) export_toast_text: String,
    pub(crate) close_confirm_open: bool,
    pub(crate) has_unsaved_edits: bool,
    pub(crate) skip_studio_next_time: bool,
    pub(crate) last_recovery_dir: Option<PathBuf>,
    pub(crate) recovery_tracker: RecoveryStabilityTracker,
    pub(crate) recovery_poison_warning: String,
    pub(crate) pending_worker_events: Arc<Mutex<Vec<WorkerWakeEvent>>>,
    pub(crate) bg_loader_handle: Option<JoinHandle<()>>,
}

impl Default for StudioPreviewWindow {
    fn default() -> Self {
        Self {
            visible: false,
            preparing_session: false,
            has_render_target: false,
            render_target_unavailable: false,
            window_rect: RectI::new(120, 80, 1400, 860),
            raw_video_path: String::new(),
            source_width: 1280,
            source_height: 720,
            preview_canvas: StudioPreviewCanvasDimensions {
                width: 1280,
                height: 720,
            },
            playhead_sec: 0.0,
            playing: false,
            timeline: StudioTimelineData::default(),
            render_config: StudioRenderConfig::default(),
            export_opts: StudioExportOptions::default(),
            export_progress: ExportProgressState::DoneOk,
            recovery_policy: StudioRenderRecoveryPolicy::default(),
            hwnd_raw: 0,
            video_clips: Vec::new(),
            export_dir: String::new(),
            export_name: "Tools3000_Studio".to_string(),
            export_active: false,
            export_percent: 0.0,
            export_stage_text: String::new(),
            audio_gain: 1.0,
            mic_gain: 1.0,
            generation_token: Arc::new(AtomicU64::new(1)),
            decoder: StudioVideoDecoder::default(),
            audio_player: StudioAudioPlayer::new(),
            playback_speed: 1.0,
            loop_playback: false,
            preview_volume: 1.0,
            preview_muted: false,
            last_tick_ms: 0,
            raw_mode_preview: false,
            keep_raw_on_close: true,
            is_maximized: false,
            active_drawer: DrawerTab::Background,
            drawer_collapsed: false,
            drawer_scroll_y: 0.0,
            backdrop_category: BackdropCategory::All,
            selected_clip_idx: Some(0),
            selected_zoom_idx: None,
            selected_annot_idx: None,
            hovered_part: HoverPart::None,
            hover_timeline_sec: None,
            timeline_zoom: 1.0,
            timeline_scroll_px: 0.0,
            undo_stack: Vec::new(),
            redo_stack: Vec::new(),
            drag_state: DragState::None,
            inline_edit: InlineTextEditState::default(),
            active_annot_tool: StudioAnnotationKind::Rectangle,
            active_annot_color: 0xFFEF4444,
            export_modal_open: false,
            export_completed_card: false,
            export_result_path: String::new(),
            export_result_bytes: 0,
            export_save_prefs: true,
            export_auto_close: false,
            export_toast_text: String::new(),
            close_confirm_open: false,
            has_unsaved_edits: false,
            skip_studio_next_time: false,
            last_recovery_dir: None,
            recovery_tracker: RecoveryStabilityTracker::default(),
            recovery_poison_warning: String::new(),
            pending_worker_events: Arc::new(Mutex::new(Vec::new())),
            bg_loader_handle: None,
        }
    }
}

impl StudioPreviewWindow {
    pub fn open_session(
        &mut self,
        raw_video_path: impl Into<String>,
        source_width: u32,
        source_height: u32,
        fast_preview: bool,
    ) {
        let gen_tok = self.generation_token.fetch_add(1, Ordering::AcqRel) + 1;
        self.playing = false;
        self.audio_player.close();
        self.raw_video_path = raw_video_path.into();
        self.source_width = source_width.max(16);
        self.source_height = source_height.max(16);
        self.preview_canvas = compute_safe_preview_canvas_size(
            self.source_width,
            self.source_height,
            self.window_rect.width().max(320) as u32,
            self.window_rect.height().max(240) as u32,
            fast_preview,
        );
        self.playhead_sec = 0.0;
        self.timeline = StudioTimelineData::default();
        self.video_clips.clear();
        self.export_progress = ExportProgressState::DoneOk;
        self.export_active = false;
        self.export_percent = 0.0;
        self.export_stage_text.clear();
        self.export_modal_open = false;
        self.export_completed_card = false;
        self.close_confirm_open = false;
        self.has_unsaved_edits = false;
        self.undo_stack.clear();
        self.redo_stack.clear();
        self.drawer_scroll_y = 0.0;
        self.export_toast_text.clear();

        self.export_name = default_export_stem(&self.raw_video_path);
        if self.export_opts.format == StudioExportFormat::WebmVp9 {
            self.export_opts.format = StudioExportFormat::Mp4H264;
        }
        let cfg = load_sandbox_config();
        if let Some(dir) = cfg
            .get("recording")
            .and_then(|r| r.get("studioExport"))
            .and_then(|se| se.get("directory"))
            .and_then(|v| v.as_str())
            && !dir.trim().is_empty()
        {
            self.export_dir = dir.trim().to_string();
        } else if self.export_dir.trim().is_empty() {
            self.export_dir = self.resolve_effective_export_dir().display().to_string();
        }

        self.recovery_policy = StudioRenderRecoveryPolicy::default();
        self.render_target_unavailable = false;

        let file_ready = !self.raw_video_path.is_empty()
            && std::fs::metadata(&self.raw_video_path)
                .map(|m| m.len() >= 1024)
                .unwrap_or(false);
        self.preparing_session = !file_ready;

        self.decoder = StudioVideoDecoder::open(
            &self.raw_video_path,
            self.source_width,
            self.source_height,
            fast_preview,
        );
        if self.decoder.has_real_video {
            self.source_width = self.decoder.source_width.max(16);
            self.source_height = self.decoder.source_height.max(16);
            self.preparing_session = false;
        }
        self.ensure_default_clip();

        self.ensure_studio_hwnd();
        self.sync_window_title();
        self.visible = true;
        self.last_tick_ms = now_ms();
        self.recovery_tracker.arm(self.last_tick_ms);

        if file_ready && !cfg!(test) {
            self.bg_loader_handle = spawn_background_media_loader(
                self.raw_video_path.clone(),
                self.source_width,
                self.source_height,
                gen_tok,
                Arc::clone(&self.generation_token),
                Arc::clone(&self.pending_worker_events),
                self.hwnd_raw,
            );
        }

        if self.hwnd_raw != 0 {
            let hwnd = HWND(self.hwnd_raw as *mut c_void);
            let snap = OverlayThemeHub::global().snapshot();
            self.sync_dwm_surface(&snap);
            if !cfg!(test) {
                unsafe {
                    let _ = ShowWindow(hwnd, SW_SHOWNORMAL);
                    let _ = SetForegroundWindow(hwnd);
                    let _ = InvalidateRect(Some(hwnd), None, false);
                }
                mark_window_visible(
                    "studio_preview_window",
                    hwnd,
                    self.window_rect.width(),
                    self.window_rect.height(),
                    10,
                    now_ms(),
                );
            }
        }
    }

    pub fn render_preview_window(&mut self) -> Result<(), String> {
        if self.render_target_unavailable {
            return Ok(());
        }
        if self.hwnd_raw == 0 {
            self.has_render_target = true;
            return Ok(());
        }
        let hwnd = HWND(self.hwnd_raw as *mut c_void);
        if !unsafe { IsWindow(Some(hwnd)).as_bool() } {
            return Ok(());
        }

        let s = get_hwnd_dpi_scale(hwnd);
        let dpi = (s * 96.0).round() as u32;
        let ui_scale = compute_effective_ui_scale(Some(hwnd));
        let pal = resolve_studio_ui_palette();
        let snap = self.to_snapshot();
        let hovered = self.hovered_part;
        let selected_clip = self.selected_clip_idx;
        let selected_zoom = self.selected_zoom_idx;
        let selected_annot = self.selected_annot_idx;
        let hover_sec = self.hover_timeline_sec;
        let inline_target = self.inline_edit.target;
        let inline_buf = self.inline_edit.buffer.clone();
        let can_undo = !self.undo_stack.is_empty();
        let can_redo = !self.redo_stack.is_empty();
        let drawer_scroll_y = self.drawer_scroll_y;

        let frame_opt = self.decoder.cached_frame.clone();
        let custom_bg_path = self.render_config.custom_background_path.clone();
        let wm_path = self.render_config.watermark.image_path_utf8.clone();
        let thumb_entries = self.decoder.thumbnails.clone();
        let hwnd_key = self.hwnd_raw;
        let ww = self.window_rect.width().max(320) as u32;
        let wh = self.window_rect.height().max(240) as u32;

        let render_res: Result<(), String> = STUDIO_GPU_CACHE.with(|cell| {
            let mut cache = cell.borrow_mut();
            if cache.gfx.is_none() {
                cache.gfx = Some(SharedGraphics::new()?);
            }
            cache
                .surfaces
                .entry(hwnd_key)
                .or_insert_with(|| HwndRenderSurface::new(hwnd, ww, wh, dpi));
            let StudioGpuCache {
                gfx,
                surfaces,
                last_epoch,
                preview_bmp,
                thumb_bmps,
                custom_bg_bmp,
                watermark_bmp,
            } = &mut *cache;
            let gfx = gfx.as_ref().ok_or("missing SharedGraphics")?;
            let surf = surfaces
                .get_mut(&hwnd_key)
                .ok_or("missing HwndRenderSurface")?;
            let (lw, lh) = surf.logical_size();
            let lo = compute_studio_hit_layout_with_scroll(lw, lh, &snap, drawer_scroll_y);

            surf.render(gfx, ui_scale, |rt, brush, epoch| {
                if *last_epoch != epoch {
                    *last_epoch = epoch;
                    *preview_bmp = None;
                    thumb_bmps.clear();
                    *custom_bg_bmp = None;
                    *watermark_bmp = None;
                }
                if let Some(ref f) = frame_opt {
                    let stamp = ((f.timestamp_sec * 1000.0).round() as u64)
                        ^ ((f.width as u64) << 32)
                        ^ (f.height as u64);
                    let need_rebuild = preview_bmp.as_ref().is_none_or(|(st, _)| *st != stamp);
                    if need_rebuild
                        && let Some(bmp) = create_bitmap_from_bgra8_direct(rt, f.width, f.height, &f.bgra)
                    {
                        *preview_bmp = Some((stamp, bmp));
                    }
                }
                if !custom_bg_path.is_empty() {
                    let need = custom_bg_bmp.as_ref().is_none_or(|(p, _)| *p != custom_bg_path);
                    if need
                        && let Some((w, h, buf)) = load_image_bgra_wic(&custom_bg_path)
                        && let Some(bmp) = create_bitmap_from_bgra8_direct(rt, w, h, &buf)
                    {
                        *custom_bg_bmp = Some((custom_bg_path.clone(), bmp));
                    }
                } else {
                    *custom_bg_bmp = None;
                }
                if !wm_path.is_empty() {
                    let need = watermark_bmp.as_ref().is_none_or(|(p, _)| *p != wm_path);
                    if need
                        && let Some((w, h, buf)) = load_image_bgra_wic(&wm_path)
                        && let Some(bmp) = create_bitmap_from_bgra8_direct(rt, w, h, &buf)
                    {
                        *watermark_bmp = Some((wm_path.clone(), bmp));
                    }
                } else {
                    *watermark_bmp = None;
                }
                if thumb_bmps.is_empty() && !thumb_entries.is_empty() {
                    for t in &thumb_entries {
                        if let Some(bmp) = create_bitmap_from_bgra8_direct(rt, t.width, t.height, &t.bgra) {
                            thumb_bmps.push((t.timestamp_sec, bmp));
                        }
                    }
                }

                render_studio_scene_to_d2d(
                    gfx,
                    rt,
                    brush,
                    &pal,
                    &snap,
                    &lo,
                    preview_bmp.as_ref().map(|(_, b)| b),
                    custom_bg_bmp.as_ref().map(|(_, b)| b),
                    watermark_bmp.as_ref().map(|(_, b)| b),
                    thumb_bmps,
                    &hovered,
                    selected_clip,
                    selected_zoom,
                    selected_annot,
                    hover_sec,
                    inline_target,
                    &inline_buf,
                    can_undo,
                    can_redo,
                );
            })
        });

        if let Err(err) = render_res {
            if err.contains("RECREATE_TARGET") {
                let _ = self.on_end_draw_hresult(D2DERR_RECREATE_TARGET.0);
                return Ok(());
            }
            return Err(err);
        }
        let _ = self.recovery_policy.record_end_draw_result(0);
        self.has_render_target = true;
        Ok(())
    }

    #[allow(dead_code)]
    pub fn scrub_timeline(&mut self, ratio: f64) {
        let r = safe_clamp_f64(ratio, 0.0, 1.0);
        let dur = self.decoder.duration_sec.max(0.5);
        self.playhead_sec = safe_clamp_f64(r * dur, 0.0, dur);
        self.audio_player
            .sync_playback(self.playing, self.playhead_sec, self.playback_speed as f32, true);
        let _ = self.decoder.decode_frame_at_sec(self.playhead_sec);
    }

    pub fn toggle_play(&mut self) {
        self.playing = !self.playing;
        self.last_tick_ms = now_ms();
        self.audio_player
            .sync_playback(self.playing, self.playhead_sec, self.playback_speed as f32, true);
    }

    pub fn should_bypass_close_dialog(&self) -> bool {
        should_bypass_in_canvas_close_confirm(
            self.has_render_target,
            self.render_target_unavailable,
            self.preparing_session,
        )
    }

    /// 响应 D2D `EndDraw` 返回值，触发三级自愈策略并在极端故障下启动纯计算逃生门。
    pub fn on_end_draw_hresult(&mut self, hr: i32) -> bool {
        let decision = self.recovery_policy.record_end_draw_result(hr);
        if decision.should_discard_and_retry || decision.should_abort_session {
            self.has_render_target = false;
            release_studio_gpu_resources_for_hwnd(self.hwnd_raw);
        }
        if decision.should_abort_session {
            self.render_target_unavailable = true;
            return false;
        }
        true
    }

    pub fn save_recovery_snapshot(&self, recovery_dir: &Path) -> bool {
        let mut timeline = self.timeline.clone();
        let dur_ms = timeline
            .duration_ms
            .max((self.decoder.duration_sec.max(0.5) * 1000.0).round() as i64);
        timeline.duration_ms = dur_ms;
        timeline.source_width = self.source_width.max(16);
        timeline.source_height = self.source_height.max(16);
        timeline.cut_segments =
            timeline::compute_cut_segments_from_clips(&self.video_clips, dur_ms);
        let sess = StudioRecoverySession {
            raw_video_path_utf8: self.raw_video_path.clone(),
            recorded_duration_sec: self.decoder.duration_sec,
            playhead_kept_sec: self.playhead_sec,
            saved_at_epoch_sec: (now_ms() / 1000) as i64,
            config: self.render_config.clone(),
            timeline,
            video_clips: self.video_clips.clone(),
            export_opts: self.export_opts,
            ..Default::default()
        };
        StudioSessionStore::save_session_to_dir(recovery_dir, &sess)
    }

    /// 供 P1 `studio.exportProgress` 推送真实实时进度与完成/取消通知（替代纯假递增定时器）。
    #[allow(dead_code)]
    pub fn on_export_progress(
        &mut self,
        percent: f32,
        stage: &str,
        finished: Option<(bool, String, String)>,
    ) {
        let stage_low = stage.trim().to_ascii_lowercase();
        let is_canceled_stage = matches!(stage_low.as_str(), "canceled" | "cancelled");
        if is_canceled_stage {
            self.export_active = false;
            self.export_progress = ExportProgressState::Canceled;
            self.export_percent = 0.0;
            self.export_stage_text.clear();
            self.export_completed_card = false;
            self.export_toast_text.clear();
        } else {
            self.export_percent = t3k_capture_record::safe_clamp_f32(percent, 0.0, 100.0);
            if !stage.trim().is_empty() {
                self.export_stage_text = stage.to_string();
            }
            if let Some((ok, path, err)) = finished {
                let err_low = err.trim().to_ascii_lowercase();
                if !ok && matches!(err_low.as_str(), "canceled" | "cancelled") {
                    self.export_active = false;
                    self.export_progress = ExportProgressState::Canceled;
                    self.export_percent = 0.0;
                    self.export_stage_text.clear();
                    self.export_completed_card = false;
                    self.export_toast_text.clear();
                } else {
                    self.export_active = false;
                    self.export_progress = if ok {
                        ExportProgressState::DoneOk
                    } else {
                        ExportProgressState::DoneFail
                    };
                    if ok {
                        if !path.trim().is_empty() {
                            self.export_result_path = path;
                        }
                        self.export_result_bytes = std::fs::metadata(&self.export_result_path)
                            .map(|m| m.len())
                            .unwrap_or(0);
                        self.has_unsaved_edits = false;
                        if self.export_auto_close {
                            self.finish_exported_session_and_close();
                        } else {
                            self.export_modal_open = true;
                            self.export_completed_card = true;
                        }
                    } else {
                        self.export_completed_card = false;
                        self.export_toast_text = if err.trim().is_empty() {
                            OverlayI18n::global().tr("导出失败，请重试", "Export failed")
                        } else {
                            err
                        };
                    }
                }
            }
        }
        if self.hwnd_raw != 0 {
            let hwnd = HWND(self.hwnd_raw as *mut c_void);
            if unsafe { IsWindow(Some(hwnd)).as_bool() } {
                unsafe {
                    let _ = InvalidateRect(Some(hwnd), None, false);
                }
            }
        }
    }

    pub fn evaluate_startup_recovery(
        &mut self,
        recovery_dir: &Path,
    ) -> StudioRecoveryGateDecision {
        self.last_recovery_dir = Some(recovery_dir.to_path_buf());
        let epoch_sec = (now_ms() / 1000) as i64;
        let res = StudioSessionStore::begin_recovery_attempt_from_dir(recovery_dir, epoch_sec, true);
        if res.decision == StudioRecoveryGateDecision::ProceedRecovery
            && let Some(ref s) = res.session
        {
            self.raw_video_path = s.raw_video_path_utf8.clone();
            self.render_config = s.config.clone();
            self.timeline = s.timeline.clone();
            self.video_clips = s.video_clips.clone();
            self.export_opts = s.export_opts;
            self.playhead_sec = s.playhead_kept_sec;
            self.recovery_tracker.arm(now_ms());
        } else if res.decision == StudioRecoveryGateDecision::Quarantined {
            self.recovery_poison_warning = OverlayI18n::global().tr(
                "检测到上次恢复连续异常，已隔离损坏草稿以确保安全启动",
                "Quarantined unstable recovery snapshot for safe startup",
            );
        }
        res.decision
    }

    /// 委托 P1 -> P4 `Tools3000_Worker.exe` 执行 `studio-export` 合成导出。
    #[allow(dead_code)]
    pub fn request_worker_export(&self, output_path: &str) -> u64 {
        let payload = self.build_export_payload(output_path);
        let params = serde_json::to_value(&payload).unwrap_or_default();
        crate::ipc_client::OverlayIpcClient::global().delegate_to_worker(
            "studio-export",
            "export",
            params,
            |_| {},
        )
    }

    pub fn close_window(&mut self) {
        let _ = self.generation_token.fetch_add(1, Ordering::AcqRel);
        if self.export_active {
            self.cancel_active_export_async();
        }
        self.playing = false;
        self.visible = false;
        self.audio_player.close();
        if self.hwnd_raw != 0 {
            let hwnd = HWND(self.hwnd_raw as *mut c_void);
            if unsafe { IsWindow(Some(hwnd)).as_bool() } {
                unsafe {
                    let _ = KillTimer(Some(hwnd), TIMER_PLAYBACK_ID);
                    let _ = KillTimer(Some(hwnd), TIMER_STABILITY_ID);
                    let _ = ShowWindow(hwnd, SW_HIDE);
                }
            }
            mark_window_hidden("studio_preview_window", hwnd, now_ms());
        }
    }

    pub(crate) fn sync_window_title(&self) {
        if self.hwnd_raw == 0 {
            return;
        }
        let hwnd = HWND(self.hwnd_raw as *mut c_void);
        if !unsafe { IsWindow(Some(hwnd)).as_bool() } {
            return;
        }
        let i18n = OverlayI18n::global();
        let ready = !self.preparing_session
            || (!self.raw_video_path.is_empty()
                && std::fs::metadata(&self.raw_video_path)
                    .map(|m| m.len() >= 1024)
                    .unwrap_or(false));
        let title = if ready {
            i18n.tr("Tools3000 录屏演播室", "Tools3000 Studio")
        } else {
            i18n.tr("Tools3000 录屏演播室 (正在准备...)", "Tools3000 Studio (Preparing...)")
        };
        let mut wide: Vec<u16> = title.encode_utf16().collect();
        wide.push(0);
        unsafe {
            let _ = SetWindowTextW(hwnd, PCWSTR(wide.as_ptr()));
        }
    }

    pub(crate) fn sync_dwm_surface(&self, snap: &VisualThemeSnapshot) {
        if self.hwnd_raw == 0 {
            return;
        }
        let hwnd = HWND(self.hwnd_raw as *mut c_void);
        if !unsafe { IsWindow(Some(hwnd)).as_bool() } {
            return;
        }
        let s = get_hwnd_dpi_scale(hwnd);
        let radius = if self.is_maximized {
            0
        } else {
            (10.0 * s).round() as i32
        };
        apply_overlay_rounded_corners(
            hwnd,
            self.window_rect.width(),
            self.window_rect.height(),
            radius,
        );
        DwmBackdropCache::global().sync_window(hwnd, snap);
    }

    fn ensure_studio_hwnd(&mut self) {
        if self.hwnd_raw != 0 && unsafe { IsWindow(Some(HWND(self.hwnd_raw as *mut c_void))).as_bool() }
        {
            return;
        }
        static REGISTERED: OnceLock<()> = OnceLock::new();
        let hinst: HINSTANCE = unsafe {
            GetModuleHandleW(None)
                .map(HINSTANCE::from)
                .unwrap_or_default()
        };
        let class_w: Vec<u16> = CLASS_STUDIO_PREVIEW.encode_utf16().chain(Some(0)).collect();
        REGISTERED.get_or_init(|| unsafe {
            let wc = WNDCLASSEXW {
                cbSize: std::mem::size_of::<WNDCLASSEXW>() as u32,
                style: CS_DBLCLKS | CS_HREDRAW | CS_VREDRAW,
                lpfnWndProc: Some(studio_preview_wnd_proc),
                hInstance: hinst,
                hCursor: LoadCursorW(None, IDC_ARROW).unwrap_or_default(),
                hbrBackground: HBRUSH::default(),
                lpszClassName: PCWSTR(class_w.as_ptr()),
                ..Default::default()
            };
            let _ = RegisterClassExW(&wc);
        });

        let mut x = 120i32;
        let mut y = 80i32;
        let mut w = 1280i32;
        let mut h = 780i32;
        unsafe {
            let mon = MonitorFromWindow(HWND::default(), MONITOR_DEFAULTTONEAREST);
            let mut mi = MONITORINFO {
                cbSize: std::mem::size_of::<MONITORINFO>() as u32,
                ..Default::default()
            };
            if !mon.is_invalid() && GetMonitorInfoW(mon, &mut mi).as_bool() {
                let work_w = (mi.rcWork.right - mi.rcWork.left).max(640);
                let work_h = (mi.rcWork.bottom - mi.rcWork.top).max(480);
                w = 1280.min(work_w - 40).max(1020.min(work_w));
                h = 780.min(work_h - 40).max(650.min(work_h));
                x = mi.rcWork.left + (work_w - w) / 2;
                y = mi.rcWork.top + (work_h - h) / 2;
            }
        }
        self.window_rect = RectI::new(x, y, x + w, y + h);

        let title_w: Vec<u16> = "Tools3000 Studio\0".encode_utf16().collect();
        let hwnd = unsafe {
            CreateWindowExW(
                WS_EX_APPWINDOW,
                PCWSTR(class_w.as_ptr()),
                PCWSTR(title_w.as_ptr()),
                WS_OVERLAPPEDWINDOW | WS_CLIPCHILDREN,
                x,
                y,
                w,
                h,
                None,
                None,
                Some(hinst),
                None,
            )
        };
        if let Ok(hwnd) = hwnd
            && !hwnd.is_invalid()
        {
            self.hwnd_raw = hwnd.0 as usize;
            extend_dwm_frame_dynamic(hwnd);
            unsafe {
                let _ = SetWindowPos(
                    hwnd,
                    None,
                    0,
                    0,
                    0,
                    0,
                    SWP_NOZORDER | SWP_NOACTIVATE | SWP_FRAMECHANGED,
                );
                let _ = SetTimer(Some(hwnd), TIMER_PLAYBACK_ID, 16, None);
                let _ = SetTimer(Some(hwnd), TIMER_STABILITY_ID, 500, None);
            }
        }
    }
}

/// 动态加载 `dwmapi.dll` 调用 `DwmExtendFrameIntoClientArea`（零静态链接）。
fn extend_dwm_frame_dynamic(hwnd: HWND) {
    #[repr(C)]
    struct Margins {
        cx_left_width: i32,
        cx_right_width: i32,
        cy_top_height: i32,
        cy_bottom_height: i32,
    }
    type FnDwmExtend = unsafe extern "system" fn(HWND, *const Margins) -> HRESULT;
    let wide: Vec<u16> = "dwmapi.dll\0".encode_utf16().collect();
    unsafe {
        let hmod = GetModuleHandleW(PCWSTR(wide.as_ptr()))
            .ok()
            .filter(|h| !h.is_invalid())
            .or_else(|| {
                LoadLibraryExW(PCWSTR(wide.as_ptr()), None, LOAD_LIBRARY_SEARCH_SYSTEM32).ok()
            });
        let Some(hmod) = hmod else {
            return;
        };
        let Some(proc_ptr) = GetProcAddress(
            hmod,
            PCSTR(c"DwmExtendFrameIntoClientArea".as_ptr().cast()),
        ) else {
            return;
        };
        let f: FnDwmExtend = std::mem::transmute(proc_ptr);
        let margins = Margins {
            cx_left_width: 0,
            cx_right_width: 0,
            cy_top_height: 0,
            cy_bottom_height: 1,
        };
        let _ = f(hwnd, &margins);
    }
}

static GLOBAL_STUDIO_PREVIEW: OnceLock<Mutex<StudioPreviewWindow>> = OnceLock::new();

pub fn global_studio_preview() -> &'static Mutex<StudioPreviewWindow> {
    GLOBAL_STUDIO_PREVIEW.get_or_init(|| Mutex::new(StudioPreviewWindow::default()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::native_win::{destroy_native_window, lock_test_ui};
    use crate::render::d2d::{SharedGraphics, rect_f};
    use timeline::hit_rect;
    use windows::Win32::Graphics::Direct2D::Common::{
        D2D1_ALPHA_MODE_PREMULTIPLIED, D2D1_PIXEL_FORMAT,
    };
    use windows::Win32::Graphics::Direct2D::{
        D2D1_RENDER_TARGET_PROPERTIES, D2D1_RENDER_TARGET_TYPE_DEFAULT,
        D2D1_RENDER_TARGET_USAGE_NONE, ID2D1RenderTarget,
    };
    use windows::Win32::Graphics::Dxgi::Common::DXGI_FORMAT_B8G8R8A8_UNORM;
    use windows::Win32::Graphics::Imaging::{
        CLSID_WICImagingFactory, GUID_WICPixelFormat32bppPBGRA, IWICImagingFactory,
        WICBitmapCacheOnDemand,
    };
    use windows::Win32::System::Com::{
        CLSCTX_INPROC_SERVER, COINIT_APARTMENTTHREADED, CoCreateInstance, CoInitializeEx,
        CoUninitialize,
    };
    use windows::core::Interface;

    #[test]
    fn ultra_flat_resolution_and_escape_hatch_remain_safe() {
        let _guard = lock_test_ui();
        let mut win = StudioPreviewWindow::default();
        win.open_session("C:\\temp\\ultra_flat.mp4", 3840, 12, true);
        assert!(win.visible);
        assert!(win.preview_canvas.width >= 64);
        assert!(win.preview_canvas.height >= 64);
        // 第 1、2 次失败后均继续尝试自愈；第 3 次达到默认上限触发熔断
        assert!(win.on_end_draw_hresult(-0x7766FFF4));
        assert!(win.on_end_draw_hresult(-0x7766FFF4));
        assert!(!win.on_end_draw_hresult(-0x7766FFF4));
        assert!(win.render_target_unavailable);
        win.close_window();
        destroy_native_window("studio_preview_window", &mut win.hwnd_raw);
    }

    #[test]
    fn preview_canvas_556_clamps_extreme_aspect_ratios() {
        let dims_flat = compute_safe_preview_canvas_dims(8000, 4, 1280, 780, true);
        assert!(dims_flat.width >= 64 && dims_flat.height >= 64);
        let dims_tall = compute_safe_preview_canvas_dims(4, 8000, 1280, 780, true);
        assert!(dims_tall.width >= 64 && dims_tall.height >= 64);
    }

    #[test]
    fn header_e2e_hitboxes_cover_max_and_export_targets() {
        let snap = StudioPreviewSnapshot::demo();
        let w = 1280.0f32;
        let h = 780.0f32;
        let lo = compute_studio_hit_layout(w, h, &snap);
        assert!(hit_rect(lo.header.max_btn, w - 58.0, 23.0));
        assert!(hit_rect(lo.header.export_btn, w - 171.0, 23.0));
        assert_eq!(
            render::hit_test_header(&lo.header, w - 58.0, 23.0),
            Some(HoverPart::HeaderMaximize)
        );
        assert_eq!(
            render::hit_test_header(&lo.header, w - 171.0, 23.0),
            Some(HoverPart::HeaderExport)
        );
    }

    #[test]
    fn webm_vp9_is_rejected_with_localized_hint() {
        let mut win = StudioPreviewWindow::default();
        win.export_opts.format = StudioExportFormat::WebmVp9;
        let id = win.start_async_export();
        assert_eq!(id, 0);
        assert!(!win.export_toast_text.is_empty());
    }

    #[test]
    fn stale_generation_token_worker_events_are_dropped() {
        let _guard = lock_test_ui();
        let mut win = StudioPreviewWindow::default();
        win.open_session("sample_a.mp4", 1280, 720, true);
        let stale_gen = win.generation_token.load(Ordering::Acquire);
        win.open_session("sample_b.mp4", 1920, 1080, true);
        {
            let mut q = win.pending_worker_events.lock().unwrap();
            q.push(WorkerWakeEvent::ExportFinished {
                generation: stale_gen,
                success: true,
                canceled: false,
                output_path: "stale_out.mp4".to_string(),
                file_bytes: 2048,
                error: String::new(),
            });
        }
        win.drain_worker_events();
        assert!(!win.export_completed_card);
        assert!(win.export_result_path.is_empty());
        destroy_native_window("studio_preview_window", &mut win.hwnd_raw);
    }

    #[test]
    fn timeline_split_undo_redo_and_zoom_bounds() {
        let mut win = StudioPreviewWindow::default();
        win.source_width = 1920;
        win.source_height = 1080;
        win.decoder.duration_sec = 10.0;
        win.ensure_default_clip();
        win.playhead_sec = 4.5;
        assert!(win.split_at_playhead());
        assert_eq!(win.video_clips.len(), 2);
        win.cycle_selected_clip_speed();
        let payload = win.build_export_payload("out.mp4");
        assert!(
            payload
                .timeline
                .cut_segments
                .iter()
                .any(|c| (c.speed_factor - 1.25).abs() < 1e-4)
        );
        assert!(win.undo_timeline());
        assert_eq!(win.video_clips.len(), 2);
        assert!(win.undo_timeline());
        assert_eq!(win.video_clips.len(), 1);
        assert!(win.redo_timeline());
        assert_eq!(win.video_clips.len(), 2);

        win.add_zoom_at_playhead(0.5, 0.5);
        assert!((win.timeline.zoom_segments[0].focus_x - 960.0).abs() < 1e-3);
        assert!((win.timeline.zoom_segments[0].focus_y - 540.0).abs() < 1e-3);
        win.adjust_zoom_factor_delta(10.0);
        assert!((win.timeline.zoom_segments[0].target_zoom - 3.0).abs() < 1e-4);
        win.adjust_zoom_factor_delta(-10.0);
        assert!((win.timeline.zoom_segments[0].target_zoom - 1.25).abs() < 1e-4);
    }

    #[test]
    fn studio_preview_snapshot_renders_offscreen_d2d() {
        struct TestComGuard(bool);
        impl Drop for TestComGuard {
            fn drop(&mut self) {
                if self.0 {
                    unsafe { CoUninitialize() };
                }
            }
        }
        let com_hr = unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED) };
        let _com_guard = TestComGuard(com_hr.is_ok());

        let gfx = SharedGraphics::new().expect("SharedGraphics::new failed");
        let snap = StudioPreviewSnapshot::demo();
        unsafe {
            let wic: IWICImagingFactory =
                CoCreateInstance(&CLSID_WICImagingFactory, None, CLSCTX_INPROC_SERVER)
                    .expect("CoCreateInstance IWICImagingFactory failed");
            let bmp = wic
                .CreateBitmap(
                    1280,
                    780,
                    &GUID_WICPixelFormat32bppPBGRA,
                    WICBitmapCacheOnDemand,
                )
                .expect("WIC CreateBitmap failed");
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
                .expect("CreateWicBitmapRenderTarget failed");
            let rt: ID2D1RenderTarget = wic_rt.cast().expect("cast ID2D1RenderTarget failed");
            rt.BeginDraw();
            render_studio_preview_snapshot_to_d2d(&gfx, &rt, rect_f(0.0, 0.0, 1280.0, 780.0), &snap)
                .expect("snapshot render failed");
            rt.EndDraw(None, None).expect("EndDraw failed");

            let mut buf = vec![0u8; 1280 * 780 * 4];
            bmp.CopyPixels(std::ptr::null(), 1280 * 4, &mut buf)
                .expect("CopyPixels failed");
            assert!(buf.iter().any(|&b| b != 0));
        }
    }

    #[test]
    fn export_progress_and_named_backdrop_and_modal_guard_work() {
        let mut win = StudioPreviewWindow::default();
        win.export_modal_open = true;
        win.export_progress = ExportProgressState::Running;
        win.on_export_progress(42.5, "Encoding", None);
        assert!((win.export_percent - 42.5).abs() < 1e-3);
        assert_eq!(win.export_stage_text, "Encoding");
        assert!(!win.export_completed_card);

        // 失败事件绝不触发完成卡
        win.on_export_progress(
            100.0,
            "Failed",
            Some((false, "C:\\existing.mp4".to_string(), "mux failed".to_string())),
        );
        assert_eq!(win.export_progress, ExportProgressState::DoneFail);
        assert!(!win.export_completed_card);
        assert!(!win.export_toast_text.is_empty());

        // 真成功事件弹出完成卡并保持窗口可见
        win.on_export_progress(
            100.0,
            "Done",
            Some((true, "C:\\out.mp4".to_string(), String::new())),
        );
        assert_eq!(win.export_progress, ExportProgressState::DoneOk);
        assert!(win.export_completed_card);
        assert_eq!(win.export_result_path, "C:\\out.mp4");

        // 命名壁纸预设与禁用模态控件检查
        win.execute_drawer_action(
            HWND::default(),
            drawers::DrawerAction::SelectBackdropPreset(0),
            render::rect_xywh(0.0, 0.0, 100.0, 40.0),
            10.0,
        );
        assert_eq!(win.render_config.background_preset_key, "abyssal_indigo");
        win.export_opts.format = StudioExportFormat::WebmVp9;
        win.export_active = false;
        win.export_progress = ExportProgressState::Canceled;
        win.export_completed_card = false;
        let snap = win.to_snapshot();
        let modal_lo = export_ui::compute_modal_layout(1280.0, 780.0, &snap);
        let confirm = modal_lo
            .controls
            .iter()
            .find(|c| matches!(c.action, export_ui::ModalAction::StartExport))
            .expect("StartExport control must exist");
        assert!(!confirm.enabled);
    }

    #[test]
    fn export_cancel_resets_state_without_error_toast_or_closing() {
        let mut win = StudioPreviewWindow::default();
        win.visible = true;
        win.export_modal_open = true;
        win.export_active = true;
        win.export_progress = ExportProgressState::Running;
        win.export_percent = 55.0;
        win.export_stage_text = "Encoding".to_string();

        // 1. 导出中点击取消按钮应关停浮层且不崩溃
        win.execute_modal_action(export_ui::ModalAction::CloseExportModal);
        assert!(!win.export_modal_open);
        assert!(win.visible);

        // 2. 收到 P1 `studio.exportProgress` stage="canceled" 时复位就绪态且不报错误吐司、不关窗
        win.on_export_progress(
            55.0,
            "canceled",
            Some((false, String::new(), "canceled".to_string())),
        );
        assert!(!win.export_active);
        assert_eq!(win.export_progress, ExportProgressState::Canceled);
        assert!((win.export_percent - 0.0).abs() < 1e-6);
        assert!(win.export_stage_text.is_empty());
        assert!(win.export_toast_text.is_empty());
        assert!(!win.export_completed_card);
        assert!(win.visible);

        // 3. `finished == None` 且 `stage == "cancelled"` 亦正确复位
        win.export_active = true;
        win.export_progress = ExportProgressState::Running;
        win.export_percent = 20.0;
        win.on_export_progress(20.0, "cancelled", None);
        assert!(!win.export_active);
        assert_eq!(win.export_progress, ExportProgressState::Canceled);
        assert!((win.export_percent - 0.0).abs() < 1e-6);
        assert!(win.export_toast_text.is_empty());
        assert!(win.visible);

        // 4. `WorkerWakeEvent::ExportFinished { canceled: true }` 同样复位且不报错误吐司
        win.export_active = true;
        win.export_progress = ExportProgressState::Running;
        win.export_percent = 70.0;
        let gen_tok = win.generation_token.load(Ordering::Acquire);
        {
            let mut q = win.pending_worker_events.lock().unwrap();
            q.push(WorkerWakeEvent::ExportFinished {
                generation: gen_tok,
                success: false,
                canceled: true,
                output_path: String::new(),
                file_bytes: 0,
                error: "canceled".to_string(),
            });
        }
        win.drain_worker_events();
        assert!(!win.export_active);
        assert_eq!(win.export_progress, ExportProgressState::Canceled);
        assert!((win.export_percent - 0.0).abs() < 1e-6);
        assert!(win.export_toast_text.is_empty());
        assert!(win.visible);
    }
}

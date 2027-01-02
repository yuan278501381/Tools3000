//! 录屏演播室窗口 (`Tools3000_StudioPreviewWindow`)。
//!
//! 对接 `crates/t3k-capture-record` 与 C++ `StudioPreviewWindow*.cpp` 蓝图，完整提供：
//! 1. `#556` 极扁分辨率安全画布钳位、`StudioRenderRecoveryPolicy` 三级自愈逃生门与 `StudioSessionStore` 毒丸崩溃恢复；
//! 2. `WS_OVERLAPPEDWINDOW | WS_CLIPCHILDREN` 原生无边框宿主、动态 `DwmExtendFrameIntoClientArea`、`WM_NCCALCSIZE`/`WM_NCHITTEST`/`WM_GETMINMAXINFO` 与 5 档主题材质适配；
//! 3. 媒体基础动态解码（缩略图胶片条 + 音频 PCM 提取 + `StudioAudioPlayer` 播放同步）；
//! 4. 左侧 6 栏检视抽屉（背景 / 运镜 / 光标 / 标注 / 音频 / 水印）+ 3 轨时间轴 + 非破坏性导出交付卡片；
//! 5. 无头快照渲染入口 `StudioPreviewSnapshot` + `render_studio_preview_snapshot_to_d2d`。

mod annot_cards;
mod backdrop_thumbs;
pub mod drawers;
pub mod export_ui;
pub mod frame_prefetch;
pub mod inline_edit;
pub mod input;
mod input_actions;
mod luxury_primitives;
pub mod persistence;
pub mod render;
mod stage_render;
pub mod timeline;
pub mod video_decoder;
mod waveform_cinema;

use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
use std::ffi::c_void;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use std::thread::JoinHandle;

use t3k_capture_record::{
    ExportProgressState, PcmStreamBuffer, RecoveryStabilityTracker, StudioAnnotationKind,
    StudioAudioPlayer, StudioExportOptions, StudioPreviewCanvasDimensions,
    StudioRecoveryGateDecision, StudioRecoverySession, StudioRenderConfig,
    StudioRenderRecoveryPolicy, StudioSessionStore, StudioTimelineAnalyzer, StudioTimelineData,
    StudioVideoClip, StudioZoomMode, compute_safe_preview_canvas_size, safe_clamp_f64,
    should_bypass_in_canvas_close_confirm,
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
    BringWindowToTop, CS_DBLCLKS, CS_HREDRAW, CS_VREDRAW, CreateWindowExW, GetForegroundWindow,
    GetWindowThreadProcessId, HWND_NOTOPMOST, HWND_TOPMOST, IDC_ARROW, IsWindow, KillTimer,
    LoadCursorW, RegisterClassExW, SW_HIDE, SW_SHOWNORMAL, SWP_FRAMECHANGED, SWP_NOACTIVATE,
    SWP_NOMOVE, SWP_NOSIZE, SWP_NOZORDER, SetForegroundWindow, SetTimer, SetWindowPos,
    SetWindowTextW, ShowWindow, WM_APP, WNDCLASSEXW, WS_CLIPCHILDREN, WS_EX_APPWINDOW,
    WS_OVERLAPPEDWINDOW,
};
use windows::core::{HRESULT, PCSTR, PCWSTR};

use crate::native_win::compute_effective_ui_scale;
use crate::overlay_i18n::OverlayI18n;
use crate::render::d2d::{HwndRenderSurface, SharedGraphics};
use crate::render::frame_pacer::with_dcomp_noredir_if_preferred;
use crate::surface_host::{mark_window_hidden, mark_window_visible};
use crate::theme_sync::{
    DwmBackdropCache, OverlayThemeHub, apply_overlay_rounded_corners,
};

use backdrop_thumbs::StudioBackdropGpuBank;
use drawers::{BackdropCategory, DrawerTab, collect_backdrop_page_items};
use export_ui::{copy_file_hdrop_to_clipboard, default_export_stem};
use frame_prefetch::{PrefetchIdleUpgradeTracker, StudioFramePrefetcher};
use input::{DragState, InlineTextEditState, get_hwnd_dpi_scale, now_ms, studio_preview_wnd_proc};
use render::{
    compute_studio_hit_layout_with_scroll, create_bitmap_from_bgra8_direct,
    render_studio_scene_to_d2d, resolve_studio_ui_palette,
};
#[cfg(test)]
use render::compute_studio_hit_layout;
use timeline::TimelineUndoState;
use video_decoder::{
    DecodedBgraFrame, StudioVideoDecoder, load_image_bgra_wic, spawn_background_media_loader,
};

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
    preview_bmp: Option<(u64, u32, u32, ID2D1Bitmap)>,
    thumb_bmps: Vec<(f64, ID2D1Bitmap)>,
    backdrop_bank: StudioBackdropGpuBank,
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
        cache.backdrop_bank.clear();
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
    PreviewFrameReady {
        generation: u64,
        frame: DecodedBgraFrame,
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
    pub(crate) backdrop_page: usize,
    pub(crate) hover_changed_ms: u64,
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
    pub(crate) frame_prefetcher: Option<StudioFramePrefetcher>,
    pub(crate) prefetch_upgrade_tracker: PrefetchIdleUpgradeTracker,
    pub(crate) has_active_timers: bool,
    pub(crate) session_exported_paths: HashSet<String>,
    pub(crate) recovery_dirty_since_ms: Option<u64>,
    pub(crate) active_snap_kept_sec: Option<f64>,
    pub(crate) last_synced_source_sec: f64,
    pub(crate) baked_frames: Vec<t3k_capture_record::StudioEvaluatedFrame>,
    pub(crate) baked_fps: u32,
    pub(crate) baked_dirty: bool,
}

/// 准备栏单次录屏会话覆写参数（优先级高于 `/recording/studio*` 持久化默认）。
#[derive(Debug, Clone, Copy, Default)]
pub struct StudioSessionLaunchOverrides {
    pub zoom_mode: i32,
    pub typing_auto_zoom: bool,
    pub show_click_effects: bool,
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
            backdrop_page: 0,
            hover_changed_ms: 0,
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
            frame_prefetcher: None,
            prefetch_upgrade_tracker: PrefetchIdleUpgradeTracker::default(),
            has_active_timers: false,
            session_exported_paths: HashSet::new(),
            recovery_dirty_since_ms: None,
            active_snap_kept_sec: None,
            last_synced_source_sec: -1.0,
            baked_frames: Vec::new(),
            baked_fps: 60,
            baked_dirty: true,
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
        self.open_session_with_timeline(raw_video_path, source_width, source_height, fast_preview, None);
    }

    /// 打开演播室会话并可选导入录屏期采集的 `StudioTimelineData`（鼠标轨迹/点击事件自动生成运镜段）。
    ///
    /// **锁安全契约**：本方法不直接调用 `ShowWindow`/`SetForegroundWindow`（避免持锁期间同步重入
    /// `WM_SIZE` `try_lock` 丢失尺寸）；外部请优先通过 `open_studio_session_unlocked` 在释放锁后激活窗口。
    pub fn open_session_with_timeline(
        &mut self,
        raw_video_path: impl Into<String>,
        source_width: u32,
        source_height: u32,
        fast_preview: bool,
        recorded_timeline: Option<StudioTimelineData>,
    ) {
        self.open_session_with_timeline_and_options(
            raw_video_path,
            source_width,
            source_height,
            fast_preview,
            recorded_timeline,
            None,
        );
    }

    pub fn open_session_with_timeline_and_options(
        &mut self,
        raw_video_path: impl Into<String>,
        source_width: u32,
        source_height: u32,
        fast_preview: bool,
        recorded_timeline: Option<StudioTimelineData>,
        session_opts: Option<StudioSessionLaunchOverrides>,
    ) {
        let gen_tok = self.generation_token.fetch_add(1, Ordering::AcqRel) + 1;
        self.stop_frame_prefetcher();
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
        self.last_synced_source_sec = -1.0;
        self.timeline = recorded_timeline.unwrap_or_default();
        self.video_clips.clear();
        self.session_exported_paths.clear();
        self.recovery_dirty_since_ms = None;
        self.active_snap_kept_sec = None;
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
        persistence::hydrate_studio_export_prefs_from_config(self);
        persistence::hydrate_studio_render_config_from_config(self);
        if let Some(opts) = session_opts {
            self.render_config.zoom_mode = match opts.zoom_mode {
                0 => StudioZoomMode::None,
                1 => StudioZoomMode::Zoom2D,
                _ => StudioZoomMode::Motion3D,
            };
            self.render_config.auto_zoom_enabled = opts.zoom_mode != 0;
            self.render_config.typing_auto_zoom = opts.typing_auto_zoom;
            self.render_config.show_click_ripple = opts.show_click_effects;
        }
        if self.export_dir.trim().is_empty() {
            self.export_dir = self.resolve_effective_export_dir().display().to_string();
        }
        self.audio_gain = self.render_config.audio_volume.clamp(0.0, 2.0);
        self.mic_gain = self.render_config.mic_volume.clamp(0.0, 2.0);
        self.preview_muted = self.render_config.audio_muted;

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
        self.timeline.source_width = self.source_width;
        self.timeline.source_height = self.source_height;
        self.ensure_default_clip();

        // 若采集到了真实点击/打字轨迹且尚未有手动运镜段，自动聚类生成平滑运镜关键帧（含 4 档防顶部裁切）
        if self.render_config.auto_zoom_enabled
            && self.render_config.zoom_mode != StudioZoomMode::None
            && self.timeline.zoom_segments.is_empty()
            && (!self.timeline.click_events.is_empty()
                || (self.render_config.typing_auto_zoom && !self.timeline.focus_events.is_empty()))
        {
            self.timeline.zoom_segments =
                StudioTimelineAnalyzer::build_auto_zoom_segments_with_options(
                    &self.timeline,
                    self.render_config.default_zoom_factor,
                    self.render_config.typing_auto_zoom,
                    self.render_config.auto_zoom_sensitivity,
                );
        }
        self.baked_dirty = true;
        self.ensure_baked_frames_current();

        // 确保 HWND 存在并强制重建 TIMER_PLAYBACK_ID / TIMER_STABILITY_ID（彻底根治二次打开死锁！）
        self.ensure_studio_hwnd();
        self.arm_studio_timers();
        self.sync_window_title();
        self.visible = true;
        self.last_tick_ms = now_ms();
        self.recovery_tracker.arm(self.last_tick_ms);
        if self.last_recovery_dir.is_none() {
            self.last_recovery_dir = Some(persistence::resolve_default_studio_recovery_dir());
        }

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
            self.frame_prefetcher = StudioFramePrefetcher::spawn(
                self.raw_video_path.clone(),
                self.source_width,
                self.source_height,
                gen_tok,
                Arc::clone(&self.generation_token),
                Arc::clone(&self.pending_worker_events),
                self.hwnd_raw,
            );
            // 会话就绪立即写初始恢复检查点（#556）
            if let Some(ref dir) = self.last_recovery_dir {
                persistence::spawn_async_recovery_save(dir.clone(), self.build_recovery_session());
            }
        }

        if self.hwnd_raw != 0 {
            let snap = OverlayThemeHub::global().snapshot();
            self.sync_dwm_surface(&snap);
        }
    }

    pub(crate) fn stop_frame_prefetcher(&mut self) {
        if let Some(mut pf) = self.frame_prefetcher.take() {
            pf.shutdown();
        }
    }

    /// 每次打开（新建或复用隐藏 HWND）一律重新装配 16ms 播放定时器与 500ms 稳态/自动保存定时器。
    pub(crate) fn arm_studio_timers(&mut self) {
        if self.hwnd_raw != 0 {
            let hwnd = HWND(self.hwnd_raw as *mut c_void);
            if unsafe { IsWindow(Some(hwnd)).as_bool() } {
                unsafe {
                    let _ = SetTimer(Some(hwnd), TIMER_PLAYBACK_ID, 16, None);
                    let _ = SetTimer(Some(hwnd), TIMER_STABILITY_ID, 500, None);
                }
                self.has_active_timers = true;
                return;
            }
        }
        self.has_active_timers = false;
    }

    /// 按当前 kept-time 播放头统一同步后台异步视频帧预取与 WASAPI 音频倍速/删段跳转。
    pub(crate) fn sync_preview_media_at_playhead(&mut self, force_seek: bool) {
        let src_sec = self.kept_to_source_sec(self.playhead_sec);
        let clip_spd = self.active_clip_speed_at_playhead();
        let eff_speed = ((self.playback_speed as f32) * clip_spd).clamp(0.25, 4.0);
        let jumped = self.last_synced_source_sec >= 0.0
            && (src_sec - self.last_synced_source_sec).abs() > 0.14;
        self.last_synced_source_sec = src_sec;

        let eff_vol = (self.preview_volume * self.audio_gain).clamp(0.0, 2.0);
        self.audio_player.set_volume(eff_vol);
        self.audio_player.set_muted(self.preview_muted);
        self.audio_player
            .sync_playback(self.playing, src_sec, eff_speed, force_seek || jumped);

        let prefer_proxy = self.playing || self.drag_state != DragState::None;
        if prefer_proxy {
            self.prefetch_upgrade_tracker
                .mark_proxy_activity(src_sec, now_ms());
        } else {
            self.prefetch_upgrade_tracker.mark_hires_satisfied();
        }
        if let Some(ref pf) = self.frame_prefetcher {
            pf.request_src_sec_tiered(src_sec, prefer_proxy);
        } else {
            let _ = self.decoder.decode_frame_at_sec_tiered(src_sec, prefer_proxy);
        }
    }

    /// 若预烘焙弹簧帧缓存已脏，重新运行 `StudioTimelineAnalyzer::bake_evaluated_frames`。
    pub(crate) fn ensure_baked_frames_current(&mut self) {
        if !self.baked_dirty && !self.baked_frames.is_empty() {
            return;
        }
        let mut tl = self.timeline.clone();
        tl.source_width = self.source_width.max(16);
        tl.source_height = self.source_height.max(16);
        let fallback_ms = (self.kept_duration_sec() * 1000.0).round().max(1.0) as i64;
        if tl.duration_ms <= 0 {
            tl.duration_ms = fallback_ms;
        }
        let fps = self.baked_fps.clamp(24, 120);
        self.baked_frames =
            StudioTimelineAnalyzer::bake_evaluated_frames(&tl, &self.render_config, fps);
        self.baked_dirty = false;
    }

    /// 按源视频时间戳在缓存 `baked_frames` 中 O(1)/O(log N) 采样对应物理帧态。
    pub(crate) fn sample_baked_frame_at_ms(
        &self,
        source_ms: i64,
    ) -> Option<t3k_capture_record::StudioEvaluatedFrame> {
        if self.baked_frames.is_empty() {
            return None;
        }
        let fps = self.baked_fps.clamp(24, 120) as f64;
        let step_ms = (1000.0 / fps).max(1.0);
        let approx = ((source_ms.max(0) as f64) / step_ms).round() as usize;
        if approx < self.baked_frames.len()
            && (self.baked_frames[approx].pts_ms - source_ms).abs() as f64 <= step_ms
        {
            return Some(self.baked_frames[approx].clone());
        }
        let idx = self
            .baked_frames
            .partition_point(|f| f.pts_ms <= source_ms)
            .saturating_sub(1)
            .min(self.baked_frames.len().saturating_sub(1));
        Some(self.baked_frames[idx].clone())
    }

    /// `P1-D4`: 保留全部 `manual_inserted == true` 手动段并重算自动运镜段，立即标脏触发重烘焙。
    pub(crate) fn rebuild_auto_zoom_segments_preserving_manual(&mut self) {
        self.timeline.zoom_segments.retain(|seg| seg.manual_inserted);
        if self.render_config.auto_zoom_enabled
            && self.render_config.zoom_mode != StudioZoomMode::None
            && (!self.timeline.click_events.is_empty()
                || (self.render_config.typing_auto_zoom && !self.timeline.focus_events.is_empty()))
        {
            let auto_segs = StudioTimelineAnalyzer::build_auto_zoom_segments_with_options(
                &self.timeline,
                self.render_config.default_zoom_factor,
                self.render_config.typing_auto_zoom,
                self.render_config.auto_zoom_sensitivity,
            );
            for cand in auto_segs {
                let overlaps_manual = self.timeline.zoom_segments.iter().any(|m| {
                    m.manual_inserted && cand.start_ms < m.end_ms && cand.end_ms > m.start_ms
                });
                if !overlaps_manual {
                    self.timeline.zoom_segments.push(cand);
                }
            }
            self.timeline.zoom_segments.sort_by_key(|s| s.start_ms);
        }
        self.baked_dirty = true;
    }

    /// 标记编辑已变脏并重设 500ms 自动保存防抖时间戳（`#556`）。
    pub(crate) fn mark_dirty_for_autosave(&mut self) {
        self.has_unsaved_edits = true;
        self.baked_dirty = true;
        self.recovery_dirty_since_ms = Some(now_ms());
    }

    pub(crate) fn build_recovery_session(&self) -> StudioRecoverySession {
        let mut timeline = self.timeline.clone();
        let dur_ms = timeline
            .duration_ms
            .max((self.decoder.duration_sec.max(0.5) * 1000.0).round() as i64);
        timeline.duration_ms = dur_ms;
        timeline.source_width = self.source_width.max(16);
        timeline.source_height = self.source_height.max(16);
        timeline.cut_segments =
            timeline::compute_cut_segments_from_clips(&self.video_clips, dur_ms);
        let mut cfg = self.render_config.clone();
        cfg.audio_volume = self.audio_gain.clamp(0.0, 2.0);
        cfg.mic_volume = self.mic_gain.clamp(0.0, 2.0);
        cfg.audio_muted = self.preview_muted;
        StudioRecoverySession {
            raw_video_path_utf8: self.raw_video_path.clone(),
            recorded_duration_sec: self.decoder.duration_sec,
            playhead_kept_sec: self.playhead_sec,
            saved_at_epoch_sec: (now_ms() / 1000) as i64,
            config: cfg,
            timeline,
            video_clips: self.video_clips.clone(),
            export_opts: self.export_opts,
            ..Default::default()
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
        self.ensure_baked_frames_current();
        let snap = self.to_snapshot();
        let hovered = self.hovered_part;
        let selected_clip = self.selected_clip_idx;
        let selected_zoom = self.selected_zoom_idx;
        let selected_annot = self.selected_annot_idx;
        let hover_sec = self.hover_timeline_sec;
        let inline_target = self.inline_edit.target;
        let inline_buf = self.inline_edit.buffer.clone();
        let inline_sel = self.inline_edit.selection_range();
        let can_undo = !self.undo_stack.is_empty();
        let can_redo = !self.redo_stack.is_empty();
        let drawer_scroll_y = self.drawer_scroll_y;

        let frame_opt = self.decoder.cached_frame.clone();
        let custom_bg_path = self.render_config.custom_background_path.clone();
        let preset_bg_key = self.render_config.background_preset_key.clone();
        let bg_blur_px = self.render_config.background_blur;
        let (visible_thumb_ids, _, _) =
            collect_backdrop_page_items(self.backdrop_category, self.backdrop_page);
        let coach_anim_sec = if matches!(
            hovered,
            HoverPart::TimelineSplit
                | HoverPart::TimelineDelete
                | HoverPart::TimelineClipSpeed
                | HoverPart::TimelineUndo
                | HoverPart::TimelineRedo
                | HoverPart::TimelineAddMark
                | HoverPart::TimelineAddZoom
        ) {
            let elapsed_ms = now_ms().saturating_sub(self.hover_changed_ms);
            (elapsed_ms >= 160).then_some((elapsed_ms.saturating_sub(160) as f32) * 0.001)
        } else {
            None
        };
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
                backdrop_bank,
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
                    backdrop_bank.clear();
                    *watermark_bmp = None;
                }
                if let Some(ref f) = frame_opt {
                    let stamp = ((f.timestamp_sec * 1000.0).round() as u64)
                        ^ ((f.width as u64) << 32)
                        ^ (f.height as u64);
                    let reused = if let Some((st, bw, bh, bmp)) = preview_bmp.as_mut() {
                        if *st == stamp {
                            true
                        } else if *bw == f.width && *bh == f.height {
                            // 复用现有 ID2D1Bitmap，经 CopyFromMemory 零重建更新显存像素
                            let pitch = f.width * 4;
                            if f.bgra.len() >= (pitch as usize) * (f.height as usize)
                                && unsafe {
                                    bmp.CopyFromMemory(None, f.bgra.as_ptr().cast(), pitch)
                                }
                                .is_ok()
                            {
                                *st = stamp;
                                true
                            } else {
                                false
                            }
                        } else {
                            false
                        }
                    } else {
                        false
                    };
                    if !reused
                        && let Some(bmp) =
                            create_bitmap_from_bgra8_direct(rt, f.width, f.height, &f.bgra)
                    {
                        *preview_bmp = Some((stamp, f.width, f.height, bmp));
                    }
                }
                // 1. 懒加载并上传当前分页 28 枚真实 64x64 背景缩略图
                if !snap.drawer_collapsed && snap.active_drawer == DrawerTab::Background {
                    backdrop_bank.ensure_thumbs_uploaded(rt, &visible_thumb_ids);
                }
                // 2. 构建/命中带真实 bg_blur 景深虚化的舞台完整背景位图
                let stage_bg_bmp = backdrop_bank
                    .get_or_upload_stage_bg(rt, &preset_bg_key, &custom_bg_path, bg_blur_px)
                    .cloned();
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
                        if let Some(bmp) =
                            create_bitmap_from_bgra8_direct(rt, t.width, t.height, &t.bgra)
                        {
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
                    preview_bmp.as_ref().map(|(_, _, _, b)| b),
                    None,
                    stage_bg_bmp.as_ref(),
                    watermark_bmp.as_ref().map(|(_, b)| b),
                    thumb_bmps,
                    &backdrop_bank.thumb_bmps,
                    &hovered,
                    selected_clip,
                    selected_zoom,
                    selected_annot,
                    hover_sec,
                    inline_target,
                    &inline_buf,
                    inline_sel,
                    can_undo,
                    can_redo,
                    coach_anim_sec,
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
        let dur = self.kept_duration_sec();
        self.playhead_sec = safe_clamp_f64(r * dur, 0.0, dur);
        self.sync_preview_media_at_playhead(true);
    }

    pub fn toggle_play(&mut self) {
        self.playing = !self.playing;
        self.last_tick_ms = now_ms();
        self.sync_preview_media_at_playhead(true);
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
        let sess = self.build_recovery_session();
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
                        self.session_exported_paths
                            .insert(persistence::normalize_path_key(&self.export_result_path));
                        self.export_result_bytes = std::fs::metadata(&self.export_result_path)
                            .map(|m| m.len())
                            .unwrap_or(0);
                        self.has_unsaved_edits = false;
                        self.recovery_dirty_since_ms = None;
                        if !cfg!(test) && persistence::resolve_auto_copy_on_export_enabled() {
                            let _ = copy_file_hdrop_to_clipboard(&self.export_result_path);
                        }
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
        self.stop_frame_prefetcher();
        self.playing = false;
        self.visible = false;
        self.recovery_dirty_since_ms = None;
        self.active_snap_kept_sec = None;

        // 1. 立即释放 IMFSourceReader 原片文件锁与 WASAPI 音频线程句柄
        self.decoder = StudioVideoDecoder::default();
        self.audio_player.close();

        // 2. 释放 D2D 显存资源并关闭窗口定时器
        if self.hwnd_raw != 0 {
            let hwnd = HWND(self.hwnd_raw as *mut c_void);
            release_studio_gpu_resources_for_hwnd(self.hwnd_raw);
            if unsafe { IsWindow(Some(hwnd)).as_bool() } {
                unsafe {
                    let _ = KillTimer(Some(hwnd), TIMER_PLAYBACK_ID);
                    let _ = KillTimer(Some(hwnd), TIMER_STABILITY_ID);
                    let _ = ShowWindow(hwnd, SW_HIDE);
                }
            }
            mark_window_hidden("studio_preview_window", hwnd, now_ms());
        }
        self.has_active_timers = false;

        // 3. 持久化「下次跳过演播室」偏好（若勾选）
        if self.skip_studio_next_time {
            persistence::persist_skip_studio_next_time(true);
        }

        // 4. 安全清理原始临时母带：仅当 !keep_raw_on_close 且原片不在已导出成品保护集合内才删除
        if !self.keep_raw_on_close && !self.raw_video_path.is_empty() {
            let raw_key = persistence::normalize_path_key(&self.raw_video_path);
            if !self.session_exported_paths.contains(&raw_key) {
                let _ = std::fs::remove_file(&self.raw_video_path);
            }
        }

        // 5. 冷路径修剪物理工作集（重型演播室窗口退场）
        if !cfg!(test) {
            let _ = t3k_system::trim_working_set_guarded(false, false);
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
                with_dcomp_noredir_if_preferred(WS_EX_APPWINDOW),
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
            if !crate::dcomp_surface::is_hwnd_dcomp_noredir(hwnd) {
                extend_dwm_frame_dynamic(hwnd);
            }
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
            }
        }
    }
}

/// 在**互斥锁外**显示并强制前台激活演播室窗口（杜绝同步 `WM_SIZE` `try_lock` 失败丢尺寸）。
pub(crate) fn activate_studio_hwnd_unlocked(hwnd_raw: usize) {
    if cfg!(test) || hwnd_raw == 0 {
        return;
    }
    let hwnd = HWND(hwnd_raw as *mut c_void);
    if !unsafe { IsWindow(Some(hwnd)).as_bool() } {
        return;
    }
    let (ww, wh) = global_studio_preview()
        .lock()
        .ok()
        .map(|g| (g.window_rect.width(), g.window_rect.height()))
        .unwrap_or((1280, 780));
    unsafe {
        use windows::Win32::System::Threading::{AttachThreadInput, GetCurrentThreadId};
        let fg = GetForegroundWindow();
        let cur_tid = GetCurrentThreadId();
        let fg_tid = if !fg.is_invalid() && !fg.0.is_null() {
            GetWindowThreadProcessId(fg, None)
        } else {
            0
        };
        let attached = fg_tid != 0
            && fg_tid != cur_tid
            && AttachThreadInput(cur_tid, fg_tid, true).as_bool();
        let _ = ShowWindow(hwnd, SW_SHOWNORMAL);
        let _ = SetWindowPos(
            hwnd,
            Some(HWND_TOPMOST),
            0,
            0,
            0,
            0,
            SWP_NOMOVE | SWP_NOSIZE,
        );
        let _ = BringWindowToTop(hwnd);
        let _ = SetForegroundWindow(hwnd);
        let _ = SetWindowPos(
            hwnd,
            Some(HWND_NOTOPMOST),
            0,
            0,
            0,
            0,
            SWP_NOMOVE | SWP_NOSIZE,
        );
        let _ = SetForegroundWindow(hwnd);
        if attached {
            let _ = AttachThreadInput(cur_tid, fg_tid, false);
        }
        let _ = InvalidateRect(Some(hwnd), None, false);
    }
    mark_window_visible("studio_preview_window", hwnd, ww, wh, 10, now_ms());
}

/// 锁安全演播室会话打开总入口：在互斥锁内完成状态初始化与重建 Timer，在**锁外**激活显示窗口。
pub fn open_studio_session_unlocked(
    raw_video_path: impl Into<String>,
    source_width: u32,
    source_height: u32,
    fast_preview: bool,
    recorded_timeline: Option<StudioTimelineData>,
) -> usize {
    open_studio_session_with_options_unlocked(
        raw_video_path,
        source_width,
        source_height,
        fast_preview,
        recorded_timeline,
        None,
    )
}

/// 携带准备栏会话覆写的演播室打开入口（供 `stop_flow.rs` 传入当次 `zoom_mode`/`typing_auto_zoom`/`show_click_effects`）。
pub fn open_studio_session_with_options_unlocked(
    raw_video_path: impl Into<String>,
    source_width: u32,
    source_height: u32,
    fast_preview: bool,
    recorded_timeline: Option<StudioTimelineData>,
    session_opts: Option<StudioSessionLaunchOverrides>,
) -> usize {
    let hwnd_raw = if let Ok(mut studio) = global_studio_preview().lock() {
        studio.open_session_with_timeline_and_options(
            raw_video_path,
            source_width,
            source_height,
            fast_preview,
            recorded_timeline,
            session_opts,
        );
        studio.hwnd_raw
    } else {
        0
    };
    activate_studio_hwnd_unlocked(hwnd_raw);
    hwnd_raw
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
    fn all_six_export_formats_including_webm_vp9_and_gif_wechat_are_enabled() {
        let mut win = StudioPreviewWindow::default();
        win.export_modal_open = true;
        win.export_opts.format = t3k_capture_record::StudioExportFormat::WebmVp9;
        let payload_webm = win.build_export_payload("out.webm");
        assert_eq!(
            payload_webm.export_opts.format,
            t3k_capture_record::StudioExportFormat::WebmVp9
        );

        let snap = win.to_snapshot();
        let modal_lo = export_ui::compute_modal_layout(1280.0, 780.0, &snap);
        let formats: Vec<t3k_capture_record::StudioExportFormat> = modal_lo
            .controls
            .iter()
            .filter_map(|c| match c.action {
                export_ui::ModalAction::SelectFormat(f) if c.enabled => Some(f),
                _ => None,
            })
            .collect();
        assert_eq!(formats.len(), 6, "6 种导出格式（含 WebM VP9 与微信 GIF）必须全部可用");
        assert!(formats.contains(&t3k_capture_record::StudioExportFormat::WebmVp9));
        assert!(formats.contains(&t3k_capture_record::StudioExportFormat::GifWeChat));
        let confirm = modal_lo
            .controls
            .iter()
            .find(|c| matches!(c.action, export_ui::ModalAction::StartExport))
            .expect("StartExport control must exist");
        assert!(confirm.enabled, "WebM VP9 导出确认按钮必须启用");
    }

    #[test]
    fn reopen_restores_timers_releases_decoder_and_kept_time_skips_deleted_clips() {
        let _guard = lock_test_ui();
        let tmp = std::env::temp_dir().join(format!(
            "t3k_studio_reopen_test_{}_{}",
            std::process::id(),
            now_ms()
        ));
        let _ = std::fs::remove_dir_all(&tmp);
        std::fs::create_dir_all(&tmp).unwrap();
        let raw_mp4 = tmp.join("raw_session.mp4");
        std::fs::write(&raw_mp4, vec![0x22u8; 4096]).unwrap();

        let mut win = StudioPreviewWindow::default();
        // 第 1 次打开 -> 必须装配定时器
        win.open_session(raw_mp4.display().to_string(), 1280, 720, true);
        assert!(win.visible);
        assert_ne!(win.hwnd_raw, 0);
        assert!(win.has_active_timers, "首次打开必须装配播放与稳态定时器");
        let first_hwnd = win.hwnd_raw;

        // 模拟 10 秒素材拆分三段并删除中间段 [3000..7000)，验证 kept-time 有效时长缩短与跳删段
        win.decoder.duration_sec = 10.0;
        win.video_clips = vec![
            StudioVideoClip {
                src_start_ms: 0,
                src_end_ms: 3000,
                speed: 1.0,
            },
            StudioVideoClip {
                src_start_ms: 7000,
                src_end_ms: 10000,
                speed: 2.0,
            },
        ];
        win.sync_cut_segments_from_video_clips();
        // kept 时长 = 3.0s + (3.0s / 2.0) = 4.5s
        assert!((win.kept_duration_sec() - 4.5).abs() < 0.02);
        // kept_sec = 3.5s -> 跳过 [3000..7000) 落入第二段 7000 + 500*2 = 8000ms (8.0s)
        assert!((win.kept_to_source_sec(3.5) - 8.0).abs() < 0.05);
        win.playhead_sec = 3.5;
        assert!((win.active_clip_speed_at_playhead() - 2.0).abs() < 1e-4);

        // 关闭窗口：必须停止定时器、释放解码器、在 !keep_raw_on_close 时删除未导出原片
        win.keep_raw_on_close = false;
        win.close_window();
        assert!(!win.visible);
        assert!(!win.has_active_timers, "关窗必须停止定时器");
        assert!(!win.decoder.has_real_video, "关窗必须立即释放解码器句柄");
        assert!(!raw_mp4.exists(), "未勾选保留原片且未导出时关窗应安全清理临时原片");

        // 第 2 次复用同一隐藏 HWND 打开：必须重新装配定时器（根治二次打开永久死锁！）
        let raw_mp4_2 = tmp.join("raw_session_2.mp4");
        std::fs::write(&raw_mp4_2, vec![0x33u8; 4096]).unwrap();
        win.open_session(raw_mp4_2.display().to_string(), 1920, 1080, true);
        assert!(win.visible);
        assert_eq!(win.hwnd_raw, first_hwnd, "第二次打开应复用隐藏 HWND");
        assert!(win.has_active_timers, "复用 HWND 二次打开必须重建定时器");

        // 若原片路径登记在 session_exported_paths 保护集合内，即使 !keep_raw_on_close 也绝不可误删
        win.keep_raw_on_close = false;
        win.session_exported_paths
            .insert(persistence::normalize_path_key(&raw_mp4_2.display().to_string()));
        win.close_window();
        assert!(raw_mp4_2.exists(), "已导出成品保护集合内的文件绝不可被误删");

        destroy_native_window("studio_preview_window", &mut win.hwnd_raw);
        let _ = std::fs::remove_dir_all(&tmp);
    }

    #[test]
    fn recovery_poison_pill_quarantines_after_two_unstable_attempts_and_preserves_raw_mp4() {
        let _guard = lock_test_ui();
        let tmp = std::env::temp_dir().join(format!(
            "t3k_studio_poison_556_{}_{}",
            std::process::id(),
            now_ms()
        ));
        let _ = std::fs::remove_dir_all(&tmp);
        let rec_dir = tmp.join("studio_recovery");
        std::fs::create_dir_all(&rec_dir).unwrap();

        let raw_mp4 = tmp.join("precious_raw.mp4");
        let original_bytes = vec![0x5Au8; 4096];
        std::fs::write(&raw_mp4, &original_bytes).unwrap();

        let mut win = StudioPreviewWindow::default();
        win.raw_video_path = raw_mp4.display().to_string();
        win.source_width = 1280;
        win.source_height = 720;
        win.decoder.duration_sec = 6.0;
        win.ensure_default_clip();
        assert!(win.save_recovery_snapshot(&rec_dir));

        // 连续 2 次恢复但未满 4000ms 稳态即崩溃/重启：放行 2 次且计数升至 2
        assert_eq!(
            win.evaluate_startup_recovery(&rec_dir),
            StudioRecoveryGateDecision::ProceedRecovery
        );
        assert_eq!(
            win.evaluate_startup_recovery(&rec_dir),
            StudioRecoveryGateDecision::ProceedRecovery
        );

        // 第 3 次启动恢复：触发 `#556` 毒丸熔断隔离，且 100% 保留原始 MP4 字节完好无损！
        assert_eq!(
            win.evaluate_startup_recovery(&rec_dir),
            StudioRecoveryGateDecision::Quarantined
        );
        assert!(!StudioSessionStore::session_file_path_for(&rec_dir).exists());
        let q_dir = StudioSessionStore::quarantine_dir_for(&rec_dir);
        let quarantined_count = std::fs::read_dir(&q_dir)
            .map(|it| it.filter_map(Result::ok).count())
            .unwrap_or(0);
        assert!(quarantined_count >= 1, "quarantine/ 下必须存在隔离的毒丸会话 JSON");
        assert!(raw_mp4.exists(), "毒丸熔断 100% 严禁删除原片 MP4");
        assert_eq!(std::fs::read(&raw_mp4).unwrap(), original_bytes);

        let _ = std::fs::remove_dir_all(&tmp);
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

        // 49 款官方壁纸 SSOT 预设选择检查（索引 0 = "blossom_silk"）
        win.execute_drawer_action(
            HWND::default(),
            drawers::DrawerAction::SelectBackdropPreset(0),
            render::rect_xywh(0.0, 0.0, 100.0, 40.0),
            10.0,
        );
        assert_eq!(
            win.render_config.background_preset_key,
            t3k_capture_record::STUDIO_BACKDROP_PRESETS[0].key
        );
        assert_eq!(t3k_capture_record::STUDIO_BACKDROP_PRESETS.len(), 49);

        // 切换自动字幕：无论静音还是仅含音频峰值，无真实 ASR 文本时绝不插入 [Voice #N] 假占位字幕
        win.timeline.captions.clear();
        win.timeline.audio_waveform_peaks.clear();
        win.execute_drawer_action(
            HWND::default(),
            drawers::DrawerAction::ToggleAutoCaptions,
            render::rect_xywh(0.0, 0.0, 100.0, 28.0),
            10.0,
        );
        assert!(win.timeline.captions.is_empty(), "纯静音或无音频轨道禁止插入假占位字幕");

        // 即使存在音频波形峰值，无真实 ASR 转写结果时也必须保持 captions 为空，绝不造假文案
        win.render_config.auto_captions_enabled = false;
        win.timeline.duration_ms = 2000;
        win.timeline.audio_waveform_peaks = vec![0.0, 0.0, 0.25, 0.30, 0.28, 0.0, 0.0, 0.22, 0.26, 0.0];
        win.execute_drawer_action(
            HWND::default(),
            drawers::DrawerAction::ToggleAutoCaptions,
            render::rect_xywh(0.0, 0.0, 100.0, 28.0),
            10.0,
        );
        assert!(
            win.timeline.captions.is_empty(),
            "无真实 ASR 转写文本时不得插入 [Voice #N] 等假占位字幕"
        );

        // 仅当存在真实字幕条目时，开启自动字幕并导出 .srt 侧车才会按 cut_segments 裁剪映射写出
        let srt_dir = std::env::temp_dir().join(format!("t3k_preview_srt_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&srt_dir);
        std::fs::create_dir_all(&srt_dir).unwrap();
        let srt_path = srt_dir.join("real_captions.srt");
        win.timeline.captions = vec![
            t3k_capture_record::StudioCaptionSegment {
                start_ms: 200,
                end_ms: 900,
                text: "真实语音转写句子".to_string(),
            },
            t3k_capture_record::StudioCaptionSegment {
                start_ms: 1100,
                end_ms: 1800,
                text: "剪掉的段落".to_string(),
            },
        ];
        let cuts = vec![t3k_capture_record::StudioCutSegment {
            start_ms: 1000,
            end_ms: 2000,
            speed_factor: 0.0,
            enabled: true,
        }];
        assert!(t3k_capture_record::StudioTimelineAnalyzer::export_srt_file(
            &srt_path,
            &win.timeline.captions,
            &cuts
        ));
        let srt_bytes = std::fs::read(&srt_path).unwrap();
        let srt_text = String::from_utf8_lossy(&srt_bytes);
        assert!(srt_text.contains("真实语音转写句子"));
        assert!(!srt_text.contains("剪掉的段落"));
        assert!(!srt_text.contains("[Voice #"));
        let _ = std::fs::remove_dir_all(&srt_dir);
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

    #[test]
    fn studio_luxury_parity_pagination_18_annots_real_blur_and_views() {
        // 1. 49 款背景分页契约：每页 28 槽，总计 2 页，全 49 款无遗漏
        let (p0, idx0, total) = drawers::collect_backdrop_page_items(BackdropCategory::All, 0);
        let (p1, idx1, total1) = drawers::collect_backdrop_page_items(BackdropCategory::All, 1);
        assert_eq!(total, 2);
        assert_eq!(total1, 2);
        assert_eq!(idx0, 0);
        assert_eq!(idx1, 1);
        assert_eq!(p0.len(), 28);
        assert_eq!(p1.len(), 21);
        assert_eq!(p0.len() + p1.len(), t3k_capture_record::STUDIO_BACKDROP_PRESETS.len());

        // 2. 18 款标注可视化微缩卡片布局完整暴露
        let mut snap = StudioPreviewSnapshot::demo();
        snap.active_drawer = DrawerTab::Annotations;
        let lo = compute_studio_hit_layout(1280.0, 780.0, &snap);
        let annot_count = lo
            .drawer
            .controls
            .iter()
            .filter(|c| matches!(c.action, drawers::DrawerAction::SelectAnnotTool(_)))
            .count();
        assert_eq!(annot_count, 18, "Annotations gallery must expose all 18 visual cards");

        // 3. 真实背景模糊生效：blur=0 与 blur=24 的像素必须明显不同
        let (_, _, raw_clear) =
            backdrop_thumbs::build_stage_backdrop_bgra("blossom_silk", "", 0.0).unwrap();
        let (_, _, raw_blur) =
            backdrop_thumbs::build_stage_backdrop_bgra("blossom_silk", "", 24.0).unwrap();
        assert_eq!(raw_clear.len(), raw_blur.len());
        let diff_sum: u64 = raw_clear
            .iter()
            .zip(raw_blur.iter())
            .step_by(17)
            .map(|(&a, &b)| (a as i32 - b as i32).unsigned_abs() as u64)
            .sum();
        assert!(diff_sum > 2000, "background_blur must genuinely blur stage backdrop (diff={diff_sum})");

        // 4. 离屏渲染验证：浅色+18款标注卡片、高定导出弹窗、双环光学快门准备卡
        if let Ok(out_dir_str) = std::env::var("T3K_STUDIO_AUDIT_OUT_DIR") {
            let out_dir = PathBuf::from(out_dir_str);
            let _ = std::fs::create_dir_all(&out_dir);
            struct AuditComGuard(bool);
            impl Drop for AuditComGuard {
                fn drop(&mut self) {
                    if self.0 {
                        unsafe { CoUninitialize() };
                    }
                }
            }
            let hr = unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED) };
            let _cg = AuditComGuard(hr.is_ok());
            let gfx = SharedGraphics::new().expect("SharedGraphics::new failed");

            let render_and_save = |filename: &str, dark: bool, s: &StudioPreviewSnapshot| {
                crate::visual_snapshot::apply_snapshot_theme(
                    dark,
                    t3k_system::SurfaceMaterialKind::Solid,
                    "solid",
                );
                let img = crate::visual_snapshot::render_d2d_offscreen_premul(&gfx, 1280, 780, |rt| {
                    let _ = render_studio_preview_snapshot_to_d2d(
                        &gfx,
                        rt,
                        rect_f(0.0, 0.0, 1280.0, 780.0),
                        s,
                    );
                })
                .expect("offscreen render failed");
                crate::visual_snapshot::save_image_png(&img, &out_dir.join(filename))
                    .expect("save png failed");
            };

            let mut s_light = StudioPreviewSnapshot::demo();
            s_light.active_drawer = DrawerTab::Annotations;
            s_light.render_config.background_preset_key = "sunlit_cream".to_string();
            s_light.render_config.background_blur = 14.0;
            render_and_save("studio_light_annot18.png", false, &s_light);

            let mut s_modal = StudioPreviewSnapshot::demo();
            s_modal.export_modal_open = true;
            render_and_save("studio_dark_export_modal.png", true, &s_modal);

            let mut s_prep = StudioPreviewSnapshot::demo();
            s_prep.preparing_session = true;
            s_prep.anim_time_sec = 1.1;
            render_and_save("studio_dark_preparing.png", true, &s_prep);
        }
    }
}

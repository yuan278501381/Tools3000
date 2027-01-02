//! `capture/scroll_overlay` — 长截图 5 窗协同家族 + 长图精修工作台。
//!
//! 协同窗口家族：
//! - `Tools3000_ScrollCaptureOverlay`（穿透取景边框 + 25ms 调度定时器）
//! - `Tools3000_ScrollCaptureControlBar` / `Tools3000_ScrollPopover` / `Tools3000_ScrollTooltip`
//! - `Tools3000_ScrollCaptureDock`（4 边全景预览胶片舱 + 实时视口雷达 + 越界回跳胶囊）
//! - `Tools3000_ScrollCutLoupe`（横/纵双态 1:1 真实像素比例放大镜）
//! - `Tools3000_ScrollCaptureEditorOverlay`（长图精修工作台：4096px 瓦片切片 + Minimap + 无损四边裁切）

pub mod auto_scroll;
pub mod control_bar;
pub mod dock;
pub mod editor_overlay;
pub mod frame;
pub mod loupe;
pub mod ocr_dispatch;
pub mod standalone_edit;

#[cfg(test)]
mod tests;

use std::ffi::c_void;
use std::path::PathBuf;
use std::sync::{Mutex, OnceLock};

use serde_json::json;
use t3k_capture_scroll::{
    ManualResyncGuard, ManualResyncPolicy, PAN_DEFAULT_BUDGET_BYTES, PanAddResult,
    ScrollFrameTransition, ScrollPanCanvas, VerticalScrollStitcher, analyze_frame_transition,
    compute_frame_texture_std,
};
use t3k_graphics::{
    BackdropPreset, ImageBuf, PixelFormat, RectF, RectI, build_frosted_backdrop,
    upload_backdrop_bitmap,
};
use t3k_ipc::{InputStreamEventKind, InputStreamSlot};
use windows::Win32::Foundation::HWND;
use windows::Win32::Graphics::Direct2D::ID2D1RenderTarget;
use windows::Win32::UI::Input::KeyboardAndMouse::{
    GetKeyState, VK_CONTROL, VK_ESCAPE, VK_F1, VK_RETURN, VK_SHIFT, VK_SPACE,
};
use windows::Win32::UI::WindowsAndMessaging::{
    HWND_TOPMOST, IsWindowVisible, SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOSIZE, SetWindowPos,
};

use crate::capture::collage_editor::export::{
    CaptureExportConfig, compute_centered_markup_rect, emit_overlay_completion_toast,
    encode_image_for_path_with_quality, filter_index_for_format, format_capture_export_filename,
    normalize_capture_format, notify_clipboard_image_copied_if_png,
    resolve_save_path_with_extension, save_dialog_filters_json, save_image_with_export_config,
};
use crate::dcomp_presenter::DCompPresenter;
use crate::ipc_client::OverlayIpcClient;
use crate::native_win::{
    capture_virtual_screen_bgra, compute_effective_ui_scale_for_point, crop_image_buf,
    destroy_native_window, hide_native_window, now_epoch_ms, write_image_to_clipboard_dib,
};
use crate::overlay_i18n::OverlayI18n;
use crate::render::d2d::SharedGraphics;
use crate::surface_host::SurfacePresenterKind;
use crate::theme_sync::{OverlayThemeHub, to_graphics_material};

use self::auto_scroll::{
    AutoScrollNonMatchAction, AutoScrollRuntime, AutoScrollStepPhase, CursorPrepareOutcome,
    ScrollUiHotZones, ScrollViewportRadar, VerticalStitchSession, WHEEL_DELTA_UNIT,
    is_motion_settled, prepare_cursor_for_auto_scroll, query_work_area_for_rect,
    send_vertical_wheel_units, speed_profile_for,
};
use self::control_bar::{ControlBarLayout, PopoverItem, PopoverKind};
use self::dock::{ScrollDockHitTarget, ScrollDockLayout};
use self::editor_overlay::{
    MIN_CROP_DIMENSION_PX, ScrollCaptureEditorWindow, clamp_scroll_crop_range,
};
use self::frame::FrameBorderVisualState;
#[allow(unused_imports)]
pub use self::ocr_dispatch::{
    CLASS_SCROLL_OCR_DISPATCHER, WM_APP_SCROLL_OCR_READY, allocate_scroll_ocr_request_seq,
    consume_pending_scroll_ocr_on_ui_thread, current_scroll_ocr_request_seq,
    dispatch_scroll_ocr_async, open_direct_annotate_from_scroll, should_accept_scroll_ocr_result,
};
#[cfg(test)]
pub use self::standalone_edit::clear_standalone_edit_launcher_for_test;
#[allow(unused_imports)]
pub use self::standalone_edit::{
    StandaloneEditDispatchOutcome, StandaloneEditLaunchRequest, StandaloneEditLauncherFn,
    StandaloneEditSourceKind, build_standalone_edit_request, has_pending_standalone_edit_request,
    launch_standalone_edit, register_standalone_edit_launcher, should_prefer_long_canvas_for_image,
    take_pending_standalone_edit_request,
};

pub const CLASS_SCROLL_OVERLAY: &str = "Tools3000_ScrollCaptureOverlay";
pub const CLASS_SCROLL_CONTROL_BAR: &str = "Tools3000_ScrollCaptureControlBar";
pub const CLASS_SCROLL_POPOVER: &str = "Tools3000_ScrollPopover";
pub const CLASS_SCROLL_DOCK: &str = "Tools3000_ScrollCaptureDock";
pub const CLASS_SCROLL_LOUPE: &str = "Tools3000_ScrollCutLoupe";
pub const CLASS_SCROLL_TOOLTIP: &str = "Tools3000_ScrollTooltip";
pub const CLASS_SCROLL_BANNER: &str = "Tools3000_ScrollStatusBanner";
pub const WM_QUERY_SCROLL_CTRL_BTN_CENTER: u32 = 0x8052;
pub const TAG_SCROLL_CAPTURE_WHEEL: usize = 0x5433_5343;

const POLL_CAPTURE_INTERVAL_MS: u64 = 24;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ScrollOverlayMode {
    Vertical1D,
    Horizontal1D,
    PanCanvas2D,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum ScrollSpeedPreset {
    Slow,
    #[default]
    Normal,
    Fast,
}

impl ScrollSpeedPreset {
    pub const fn interval_ms(self) -> u64 {
        speed_profile_for(self).delay_ms
    }

    pub const fn wheel_notches(self) -> i32 {
        match self {
            Self::Slow => 1,
            Self::Normal => 1,
            Self::Fast => 2,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum ScrollRuntimeState {
    #[default]
    Idle,
    AutoScrolling,
    PausedManual,
    HoldAtBottom,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ScrollFinishAction {
    Confirm,
    Copy,
    Pin,
    SaveAs,
    Cancelled,
    Annotate,
    Ocr,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct ScrollCropRange {
    pub top_row: i32,
    pub bottom_row: i32,
    pub left_col: i32,
    pub right_col: i32,
}

pub struct ScrollCaptureOverlay {
    pub hwnd_raw: usize,
    pub control_bar_hwnd_raw: usize,
    pub popover_hwnd_raw: usize,
    pub dock_hwnd_raw: usize,
    pub loupe_hwnd_raw: usize,
    pub tooltip_hwnd_raw: usize,
    pub banner_hwnd_raw: usize,
    pub visible: bool,
    pub paused: bool,
    pub mode: ScrollOverlayMode,
    pub capture_frame_rect: RectI,
    pub control_bar_rect: RectI,
    pub thumbnail_rect: RectI,
    pub loupe_rect: Option<RectI>,
    pub stitcher: VerticalScrollStitcher,
    pub vertical_session: VerticalStitchSession,
    pub horizontal_canvas: ScrollPanCanvas,
    pub pan_canvas: ScrollPanCanvas,
    pub pan_radar: ScrollViewportRadar,
    pub resync_guard: ManualResyncGuard,
    pub auto_runtime: AutoScrollRuntime,
    pub presenter_kind: SurfacePresenterKind,
    pub stitched_frames: usize,
    pub stitched_revision: u64,
    pub cached_stitched_revision: u64,
    pub generation_token: u64,
    pub dpi_scale: f32,
    pub runtime_state: ScrollRuntimeState,
    pub speed_preset: ScrollSpeedPreset,
    pub crop: ScrollCropRange,
    pub crop_modified: bool,
    pub active_crop_edge: u8,
    pub dock_orientation: u8,
    pub dock_scroll_x: f32,
    pub dock_scroll_y: f32,
    pub dock_auto_follow: bool,
    pub dock_layout: ScrollDockLayout,
    pub dock_hovered: ScrollDockHitTarget,
    pub dock_pressed: ScrollDockHitTarget,
    pub dock_dragging_handle: u8,
    pub dock_dragging_scroll: bool,
    pub dock_drag_start_x: f32,
    pub dock_drag_start_y: f32,
    pub dock_drag_start_scroll_x: f32,
    pub dock_drag_start_scroll_y: f32,
    pub dock_drag_last_raw_x: f32,
    pub dock_drag_last_raw_y: f32,
    pub dock_drag_virtual_x: f32,
    pub dock_drag_virtual_y: f32,
    pub dock_auto_scroll_timer_active: bool,
    pub dock_thumb_cache_rev: u64,
    pub dock_thumb_cache_size: (u32, u32),
    pub dock_thumb_cache: Option<ImageBuf>,
    pub control_layout: ControlBarLayout,
    pub control_user_dragged: bool,
    pub control_custom_pos: (i32, i32),
    pub control_dragging: bool,
    pub control_drag_offset: (i32, i32),
    pub control_hovered_btn: Option<usize>,
    pub control_pressed_btn: Option<usize>,
    pub control_hovered_grip: bool,
    pub control_hovered_status: bool,
    pub popover_visible: bool,
    pub popover_kind: PopoverKind,
    pub popover_rect: RectI,
    pub last_popover_rect: RectI,
    pub last_popover_closed_ms: u64,
    pub popover_items: Vec<PopoverItem>,
    pub popover_item_rects: Vec<RectF>,
    pub popover_hovered: Option<usize>,
    pub popover_pressed: Option<usize>,
    pub tooltip_visible: bool,
    pub tooltip_text: String,
    pub tooltip_rect: RectI,
    pub shortcut_hint_shown: bool,
    pub loupe_visible: bool,
    pub loupe_auto_hide_at_ms: u64,
    pub loupe_locked_cross_offset: Option<i32>,
    pub loupe_is_seam_warning: bool,
    pub loupe_warning_msg: String,
    pub resync_tracking_active: bool,
    pub seam_warning_curr_frame: Option<ImageBuf>,
    pub resync_alert_until_ms: u64,
    pub resync_flash_until_ms: u64,
    pub banner_text: String,
    pub banner_until_ms: u64,
    pub banner_tone: u8,
    pub show_editor_on_finish: bool,
    pub configured_save_dir: Option<PathBuf>,
    pub configured_image_format: String,
    pub export_config: CaptureExportConfig,
    pub pin_auto_fit: bool,
    pub poll_timer_active: bool,
    pub finish_requested: bool,
    pub cached_stitched_full: Option<ImageBuf>,
    pub last_poll_frame_hash: u64,
    pub last_poll_ms: u64,
    pub last_auto_scroll_ms: u64,
    pub auto_scroll_started_ms: u64,
    pub last_transient_key: (u16, u64),
    pub last_motion_ms: u64,
    pub stall_unchanged_count: u32,
    pub stream_ctrl_down: bool,
    pub stream_shift_down: bool,
}

impl Default for ScrollCaptureOverlay {
    fn default() -> Self {
        let kind = if DCompPresenter::should_prefer_dcomp() {
            SurfacePresenterKind::DirectComposition
        } else {
            SurfacePresenterKind::LayeredFallback
        };
        Self {
            hwnd_raw: 0,
            control_bar_hwnd_raw: 0,
            popover_hwnd_raw: 0,
            dock_hwnd_raw: 0,
            loupe_hwnd_raw: 0,
            tooltip_hwnd_raw: 0,
            banner_hwnd_raw: 0,
            visible: false,
            paused: false,
            mode: ScrollOverlayMode::Vertical1D,
            capture_frame_rect: RectI::new(160, 120, 860, 720),
            control_bar_rect: RectI::new(160, 728, 608, 768),
            thumbnail_rect: RectI::new(872, 120, 1096, 620),
            loupe_rect: None,
            stitcher: VerticalScrollStitcher::new(),
            vertical_session: VerticalStitchSession::new(),
            horizontal_canvas: ScrollPanCanvas::new(),
            pan_canvas: ScrollPanCanvas::new(),
            pan_radar: ScrollViewportRadar::default(),
            resync_guard: ManualResyncGuard::new(ManualResyncPolicy::production()),
            auto_runtime: AutoScrollRuntime::default(),
            presenter_kind: kind,
            stitched_frames: 0,
            stitched_revision: 0,
            cached_stitched_revision: u64::MAX,
            generation_token: 0,
            dpi_scale: 1.0,
            runtime_state: ScrollRuntimeState::Idle,
            speed_preset: ScrollSpeedPreset::Normal,
            crop: ScrollCropRange::default(),
            crop_modified: false,
            active_crop_edge: 0,
            dock_orientation: 0,
            dock_scroll_x: 0.0,
            dock_scroll_y: 0.0,
            dock_auto_follow: true,
            dock_layout: ScrollDockLayout::default(),
            dock_hovered: ScrollDockHitTarget::None,
            dock_pressed: ScrollDockHitTarget::None,
            dock_dragging_handle: 0,
            dock_dragging_scroll: false,
            dock_drag_start_x: 0.0,
            dock_drag_start_y: 0.0,
            dock_drag_start_scroll_x: 0.0,
            dock_drag_start_scroll_y: 0.0,
            dock_drag_last_raw_x: 0.0,
            dock_drag_last_raw_y: 0.0,
            dock_drag_virtual_x: 0.0,
            dock_drag_virtual_y: 0.0,
            dock_auto_scroll_timer_active: false,
            dock_thumb_cache_rev: u64::MAX,
            dock_thumb_cache_size: (0, 0),
            dock_thumb_cache: None,
            control_layout: ControlBarLayout::default(),
            control_user_dragged: false,
            control_custom_pos: (0, 0),
            control_dragging: false,
            control_drag_offset: (0, 0),
            control_hovered_btn: None,
            control_pressed_btn: None,
            control_hovered_grip: false,
            control_hovered_status: false,
            popover_visible: false,
            popover_kind: PopoverKind::None,
            popover_rect: RectI::default(),
            last_popover_rect: RectI::default(),
            last_popover_closed_ms: 0,
            popover_items: Vec::new(),
            popover_item_rects: Vec::new(),
            popover_hovered: None,
            popover_pressed: None,
            tooltip_visible: false,
            tooltip_text: String::new(),
            tooltip_rect: RectI::default(),
            shortcut_hint_shown: false,
            loupe_visible: false,
            loupe_auto_hide_at_ms: 0,
            loupe_locked_cross_offset: None,
            loupe_is_seam_warning: false,
            loupe_warning_msg: String::new(),
            resync_tracking_active: false,
            seam_warning_curr_frame: None,
            resync_alert_until_ms: 0,
            resync_flash_until_ms: 0,
            banner_text: String::new(),
            banner_until_ms: 0,
            banner_tone: 0,
            show_editor_on_finish: false,
            configured_save_dir: None,
            configured_image_format: "png".to_string(),
            export_config: CaptureExportConfig::default(),
            pin_auto_fit: true,
            poll_timer_active: false,
            finish_requested: false,
            cached_stitched_full: None,
            last_poll_frame_hash: 0,
            last_poll_ms: 0,
            last_auto_scroll_ms: 0,
            auto_scroll_started_ms: 0,
            last_transient_key: (0, 0),
            last_motion_ms: 0,
            stall_unchanged_count: 0,
            stream_ctrl_down: false,
            stream_shift_down: false,
        }
    }
}

fn fast_frame_sample_hash(img: &ImageBuf) -> u64 {
    let w = img.width() as usize;
    let h = img.height() as usize;
    if w == 0 || h == 0 {
        return 0;
    }
    let bpp = img.format().bytes_per_pixel();
    let step_x = (w / 32).max(1);
    let step_y = (h / 32).max(1);
    let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
    let mut y = 0usize;
    while y < h {
        let row = img.row(y as u32);
        let mut x = 0usize;
        while x < w {
            let off = x * bpp;
            for b in &row[off..off + bpp.min(3)] {
                hash ^= *b as u64;
                hash = hash.wrapping_mul(0x0100_0000_01b3);
            }
            x += step_x;
        }
        y += step_y;
    }
    hash
}

impl ScrollCaptureOverlay {
    pub fn global() -> &'static Mutex<Self> {
        static INST: OnceLock<Mutex<ScrollCaptureOverlay>> = OnceLock::new();
        INST.get_or_init(|| Mutex::new(ScrollCaptureOverlay::default()))
    }

    pub fn ui_hot_zones(&self) -> ScrollUiHotZones {
        ScrollUiHotZones {
            control_bar: self.control_bar_rect,
            dock: self.thumbnail_rect,
            dock_visible: self.stitched_frames > 0 && self.thumbnail_rect.width() > 0,
            popover: if self.popover_visible {
                Some(self.popover_rect)
            } else {
                None
            },
            loupe: if self.loupe_visible {
                self.loupe_rect
            } else {
                None
            },
            dpi_scale: self.dpi_scale,
        }
    }

    pub fn current_viewport_radar(&self, now_ms: u64) -> ScrollViewportRadar {
        match self.mode {
            ScrollOverlayMode::Vertical1D => self.vertical_session.viewport_radar(now_ms),
            ScrollOverlayMode::Horizontal1D | ScrollOverlayMode::PanCanvas2D => {
                let mut r = self.pan_radar;
                if r.extended_edge_flash && now_ms >= r.edge_flash_until_ms {
                    r.extended_edge_flash = false;
                }
                r
            }
        }
    }

    pub fn effective_bottom(&self, full_h: i32) -> i32 {
        if self.crop.bottom_row > self.crop.top_row && self.crop.bottom_row <= full_h {
            self.crop.bottom_row
        } else {
            full_h.max(1)
        }
    }

    pub fn effective_right(&self, full_w: i32) -> i32 {
        if self.crop.right_col > self.crop.left_col && self.crop.right_col <= full_w {
            self.crop.right_col
        } else {
            full_w.max(1)
        }
    }

    pub fn is_crop_modified(&self, full_w: i32, full_h: i32) -> bool {
        self.crop.top_row > 0
            || self.effective_bottom(full_h) < full_h
            || self.crop.left_col > 0
            || self.effective_right(full_w) < full_w
    }

    /// O(1) 查询当前完整拼接图像素尺寸（`Vertical1D` 模式直读分段元数据，0 整图重建）。
    pub fn stitched_dimensions(&self) -> Option<(i32, i32)> {
        if self.mode == ScrollOverlayMode::Vertical1D
            && let Some(dims) = self.vertical_session.stitched_dimensions()
        {
            return Some(dims);
        }
        self.cached_stitched_full
            .as_ref()
            .map(|i| (i.width() as i32, i.height() as i32))
    }

    /// O(1) 查询当前拼接画布估算内存占用字节数（0 整图重建）。
    pub fn stitched_estimated_bytes(&self) -> usize {
        if self.mode == ScrollOverlayMode::Vertical1D
            && self.vertical_session.stitched_dimensions().is_some()
        {
            return self.vertical_session.estimated_stitched_bytes();
        }
        self.cached_stitched_full
            .as_ref()
            .map(|i| i.as_bytes().len())
            .unwrap_or(0)
    }

    pub fn effective_cropped_output_dimensions(&self) -> (i32, i32) {
        let Some((raw_w, raw_h)) = self.stitched_dimensions() else {
            return (
                self.capture_frame_rect.width().max(1),
                self.capture_frame_rect.height().max(1),
            );
        };
        let fw = raw_w.max(1);
        let fh = raw_h.max(1);
        let top = self.crop.top_row.clamp(0, fh - 1);
        let bot = self.effective_bottom(fh).clamp(top + 1, fh);
        let left = self.crop.left_col.clamp(0, fw - 1);
        let right = self.effective_right(fw).clamp(left + 1, fw);
        ((right - left).max(1), (bot - top).max(1))
    }

    pub fn reset_crop(&mut self) {
        if let Some((fw, fh)) = self.stitched_dimensions() {
            self.crop = ScrollCropRange {
                top_row: 0,
                bottom_row: fh,
                left_col: 0,
                right_col: fw,
            };
        } else {
            self.crop = ScrollCropRange::default();
        }
        self.crop_modified = false;
        self.active_crop_edge = 0;
        loupe::hide_loupe(self);
        let _ = self.render_all_windows();
    }

    pub fn toggle_shortcut_guide(&mut self) {
        self.shortcut_hint_shown = !self.shortcut_hint_shown;
        if cfg!(test) {
            return;
        }
        if self.shortcut_hint_shown {
            use crate::capture::live_window::shortcut_hint::{
                ShortcutAvoidPriority, ShortcutHintContext, ShortcutObstacle,
                show_shortcut_hint_context,
            };
            let to_rf = |r: RectI| {
                RectF::new(
                    r.left as f32,
                    r.top as f32,
                    r.right as f32,
                    r.bottom as f32,
                )
            };
            let work = query_work_area_for_rect(self.capture_frame_rect);
            let mut obstacles = vec![ShortcutObstacle {
                rect: to_rf(self.capture_frame_rect),
                priority: ShortcutAvoidPriority::Hard,
            }];
            if self.control_bar_rect.width() > 0 {
                obstacles.push(ShortcutObstacle {
                    rect: to_rf(self.control_bar_rect),
                    priority: ShortcutAvoidPriority::Hard,
                });
            }
            if self.stitched_frames > 0 && self.thumbnail_rect.width() > 0 {
                obstacles.push(ShortcutObstacle {
                    rect: to_rf(self.thumbnail_rect),
                    priority: ShortcutAvoidPriority::Hard,
                });
            }
            show_shortcut_hint_context(
                ShortcutHintContext::ScrollCapture,
                work,
                self.dpi_scale,
                &obstacles,
            );
            enforce_scroll_z_order(self);
        } else {
            crate::capture::live_window::shortcut_hint::hide_shortcut_hint_window();
        }
    }

    pub fn can_undo_last_segment(&self) -> bool {
        match self.mode {
            ScrollOverlayMode::Vertical1D => self.vertical_session.segment_count() > 1,
            ScrollOverlayMode::Horizontal1D => self.horizontal_canvas.can_undo(),
            ScrollOverlayMode::PanCanvas2D => self.pan_canvas.can_undo(),
        }
    }

    /// 同步裁切边界与非纵向模式缓存：
    /// - `Vertical1D` 滚动热路径彻底惰性化，绝不重建 `cached_stitched_full`（仅 O(1) 读取分段尺寸刷新 `crop`），
    ///   直到最终完成/导出/标注等冷路径再由 `full_stitched_image()` 一次性物化整图；
    /// - `Horizontal1D` / `PanCanvas2D` 仅在 `stitched_revision` 变更时刷新缓存。
    fn sync_cached_stitched_if_dirty(&mut self) {
        if self.mode == ScrollOverlayMode::Vertical1D {
            if self.cached_stitched_revision == self.stitched_revision {
                return;
            }
            self.cached_stitched_full = None;
            self.cached_stitched_revision = self.stitched_revision;
        } else {
            if self.cached_stitched_revision == self.stitched_revision
                && self.cached_stitched_full.is_some()
            {
                return;
            }
            self.cached_stitched_full = match self.mode {
                ScrollOverlayMode::Vertical1D => None,
                ScrollOverlayMode::Horizontal1D => self.horizontal_canvas.image().cloned(),
                ScrollOverlayMode::PanCanvas2D => self.pan_canvas.image().cloned(),
            };
            self.cached_stitched_revision = self.stitched_revision;
        }
        if let Some((fw, fh)) = self.stitched_dimensions() {
            if !self.crop_modified {
                self.crop = ScrollCropRange {
                    top_row: 0,
                    bottom_row: fh,
                    left_col: 0,
                    right_col: fw,
                };
            } else {
                let norm = clamp_scroll_crop_range(
                    ScrollCropRange {
                        top_row: self.crop.top_row,
                        bottom_row: self.effective_bottom(fh),
                        left_col: self.crop.left_col,
                        right_col: self.effective_right(fw),
                    },
                    fw,
                    fh,
                    MIN_CROP_DIMENSION_PX,
                    0,
                );
                self.crop = norm;
                self.crop_modified = self.is_crop_modified(fw, fh);
            }
        }
    }

    pub fn open(&mut self, frame_rect: RectI, mode: ScrollOverlayMode) {
        self.generation_token = self.generation_token.wrapping_add(1);
        let exp_cfg = CaptureExportConfig::load_current();
        let auto_start = exp_cfg.scroll_auto_start;
        self.show_editor_on_finish = exp_cfg.scroll_show_editor_on_finish;
        self.configured_save_dir = Some(exp_cfg.save_dir.clone());
        self.configured_image_format = exp_cfg.format.clone();
        self.pin_auto_fit = exp_cfg.pin_auto_fit;
        self.export_config = exp_cfg;

        let center_pt = (
            (frame_rect.left + frame_rect.right) / 2,
            (frame_rect.top + frame_rect.bottom) / 2,
        );
        self.dpi_scale = if cfg!(test) {
            1.0
        } else {
            compute_effective_ui_scale_for_point(center_pt).clamp(1.0, 4.0)
        };

        self.visible = true;
        self.finish_requested = false;
        self.mode = mode;
        self.capture_frame_rect = frame_rect;
        self.control_user_dragged = false;
        self.control_dragging = false;
        self.dock_auto_follow = true;
        self.dock_scroll_x = 0.0;
        self.dock_scroll_y = 0.0;
        self.dock_auto_scroll_timer_active = false;
        self.dock_thumb_cache = None;
        self.dock_thumb_cache_rev = u64::MAX;
        self.crop = ScrollCropRange::default();
        self.crop_modified = false;
        self.active_crop_edge = 0;
        self.popover_visible = false;
        self.popover_kind = PopoverKind::None;
        self.last_popover_rect = RectI::default();
        self.last_popover_closed_ms = 0;
        self.loupe_visible = false;
        self.loupe_rect = None;
        self.loupe_auto_hide_at_ms = 0;
        self.shortcut_hint_shown = false;
        self.resync_alert_until_ms = 0;
        self.resync_flash_until_ms = 0;
        self.banner_until_ms = 0;
        self.banner_text.clear();
        self.stream_ctrl_down = false;
        self.stream_shift_down = false;

        let enable_auto = auto_start && mode != ScrollOverlayMode::PanCanvas2D;
        self.paused = !enable_auto;
        self.runtime_state = if enable_auto {
            ScrollRuntimeState::AutoScrolling
        } else {
            ScrollRuntimeState::PausedManual
        };

        let now = now_epoch_ms();
        self.last_poll_ms = now;
        self.last_auto_scroll_ms = now;
        self.auto_scroll_started_ms = if enable_auto { now } else { 0 };
        self.last_transient_key = (0, 0);
        self.last_motion_ms = now;
        self.stall_unchanged_count = 0;
        self.last_poll_frame_hash = 0;

        self.stitcher = VerticalScrollStitcher::new();
        self.vertical_session = VerticalStitchSession::new();
        self.horizontal_canvas = ScrollPanCanvas::new();
        self.pan_canvas = ScrollPanCanvas::new();
        self.pan_radar = ScrollViewportRadar::default();
        self.resync_guard.reset();
        self.auto_runtime = AutoScrollRuntime::for_capture_height(frame_rect.height());
        self.resync_tracking_active = false;
        self.seam_warning_curr_frame = None;
        self.cached_stitched_full = None;
        self.stitched_frames = 0;
        self.stitched_revision = 0;
        self.cached_stitched_revision = u64::MAX;

        if !cfg!(test)
            && let Some(init_img) = capture_virtual_screen_bgra(frame_rect)
        {
            self.last_poll_frame_hash = fast_frame_sample_hash(&init_img);
            let _ = self.push_frame(&init_img);
        }

        let _ = self.render_all_windows();
    }

    pub fn render_all_windows(&mut self) -> Result<(), String> {
        if !self.visible {
            return Ok(());
        }
        frame::render_frame_window(self)?;
        control_bar::render_control_bar_window(self)?;
        dock::render_dock_window(self)?;
        if self.popover_visible {
            control_bar::render_popover_window(self)?;
        }
        if self.loupe_visible {
            loupe::render_loupe_window(self)?;
        }
        enforce_scroll_z_order(self);
        Ok(())
    }

    fn update_pan_radar_from_canvas(&mut self, now_ms: u64, extended: bool) {
        let canvas = match self.mode {
            ScrollOverlayMode::Horizontal1D => &self.horizontal_canvas,
            ScrollOverlayMode::PanCanvas2D => &self.pan_canvas,
            ScrollOverlayMode::Vertical1D => return,
        };
        let Some(img) = canvas.image() else {
            self.pan_radar = ScrollViewportRadar::default();
            return;
        };
        let vr = canvas.last_view_rect();
        self.pan_radar = ScrollViewportRadar {
            canvas_w: img.width() as i32,
            canvas_h: img.height() as i32,
            view_x: vr.left.max(0),
            view_y: vr.top.max(0),
            view_w: vr.width().max(1),
            view_h: vr.height().max(1),
            valid: true,
            extended_edge_flash: extended,
            edge_flash_until_ms: if extended {
                now_ms + 650
            } else {
                self.pan_radar.edge_flash_until_ms
            },
        };
    }

    pub fn push_frame(&mut self, frame: &ImageBuf) -> bool {
        self.push_frame_inner(frame, None)
    }

    fn push_frame_inner(
        &mut self,
        frame: &ImageBuf,
        precomputed_tr: Option<ScrollFrameTransition>,
    ) -> bool {
        if !self.visible || self.finish_requested {
            return false;
        }
        let now = now_epoch_ms();
        let mut need_dock_refresh = false;
        let ok = match self.mode {
            ScrollOverlayMode::Vertical1D => {
                let outcome = self
                    .vertical_session
                    .push_frame_with_transition(frame, precomputed_tr, now);
                if outcome.stitched_changed {
                    self.stitched_frames = self.vertical_session.segment_count();
                    self.stitched_revision = self.stitched_revision.wrapping_add(1);
                    self.resync_tracking_active = self.vertical_session.resync_active();
                    // 向上越顶反向扩图时同步平移无损裁切标尺，确保裁切线稳固锚定原内容行
                    if outcome.prepended_rows > 0 && self.crop_modified {
                        let shift = outcome.prepended_rows as i32;
                        self.crop.top_row = self.crop.top_row.saturating_add(shift);
                        if self.crop.bottom_row > 0 {
                            self.crop.bottom_row = self.crop.bottom_row.saturating_add(shift);
                        }
                    }
                    if outcome.resync_recovered {
                        self.seam_warning_curr_frame = None;
                        self.resync_alert_until_ms = 0;
                        self.resync_flash_until_ms = now + 750;
                        self.banner_text =
                            OverlayI18n::global().tr("接缝已重新对齐", "Seam re-aligned");
                        self.banner_tone = 2;
                        self.banner_until_ms = now + 1200;
                        loupe::hide_loupe(self);
                    }
                    true
                } else if outcome.backward_silent {
                    // 正常手动向上回滚：静默刷新视口雷达并清除告警，绝不误弹失配放大镜！
                    let had_warn = self.resync_tracking_active || self.loupe_is_seam_warning;
                    self.resync_tracking_active = false;
                    self.seam_warning_curr_frame = None;
                    self.resync_alert_until_ms = 0;
                    if had_warn {
                        loupe::hide_loupe(self);
                    }
                    need_dock_refresh = true;
                    false
                } else if outcome.overlap_lost_warning {
                    self.resync_tracking_active = true;
                    self.seam_warning_curr_frame = Some(frame.clone());
                    self.resync_alert_until_ms = now + 1800;
                    let warn = OverlayI18n::global().tr(
                        "滚动过快 · 请略微上滚自动续接",
                        "Scrolled too fast · Scroll up slightly to resume",
                    );
                    self.banner_text = warn.clone();
                    self.banner_tone = 1;
                    self.banner_until_ms = now + 1800;
                    let _ = loupe::show_seam_warning_loupe(self, warn);
                    false
                } else {
                    false
                }
            }
            ScrollOverlayMode::Horizontal1D => {
                let prev_w = self.horizontal_canvas.image().map(|i| i.width()).unwrap_or(0);
                let res = self
                    .horizontal_canvas
                    .add_frame(frame, true, PAN_DEFAULT_BUDGET_BYTES);
                if matches!(res, PanAddResult::Updated | PanAddResult::Relocated) {
                    if res == PanAddResult::Updated {
                        self.stitched_frames += 1;
                        self.stitched_revision = self.stitched_revision.wrapping_add(1);
                    }
                    let new_w = self.horizontal_canvas.image().map(|i| i.width()).unwrap_or(0);
                    self.update_pan_radar_from_canvas(now, new_w > prev_w && prev_w > 0);
                    true
                } else {
                    false
                }
            }
            ScrollOverlayMode::PanCanvas2D => {
                let prev_dim = self
                    .pan_canvas
                    .image()
                    .map(|i| (i.width(), i.height()))
                    .unwrap_or((0, 0));
                let res = self
                    .pan_canvas
                    .add_frame(frame, false, PAN_DEFAULT_BUDGET_BYTES);
                if matches!(res, PanAddResult::Updated | PanAddResult::Relocated) {
                    if res == PanAddResult::Updated {
                        self.stitched_frames += 1;
                        self.stitched_revision = self.stitched_revision.wrapping_add(1);
                    }
                    let new_dim = self
                        .pan_canvas
                        .image()
                        .map(|i| (i.width(), i.height()))
                        .unwrap_or((0, 0));
                    self.update_pan_radar_from_canvas(
                        now,
                        prev_dim.0 > 0 && (new_dim.0 > prev_dim.0 || new_dim.1 > prev_dim.1),
                    );
                    true
                } else {
                    false
                }
            }
        };
        if ok {
            self.last_motion_ms = now;
            self.stall_unchanged_count = 0;
            self.sync_cached_stitched_if_dirty();
            let _ = self.render_all_windows();
        } else if need_dock_refresh && !cfg!(test) {
            let _ = dock::render_dock_window(self);
        }
        ok
    }

    pub fn undo_last_segment(&mut self) -> bool {
        if !self.visible {
            return false;
        }
        let now = now_epoch_ms();
        let undone = match self.mode {
            ScrollOverlayMode::Vertical1D => {
                if self.vertical_session.undo_last_segment(now) {
                    self.stitched_frames = self.vertical_session.segment_count();
                    self.resync_tracking_active = false;
                    self.seam_warning_curr_frame = None;
                    loupe::hide_loupe(self);
                    true
                } else {
                    false
                }
            }
            ScrollOverlayMode::Horizontal1D => {
                if self.horizontal_canvas.undo_last() {
                    self.stitched_frames = self.stitched_frames.saturating_sub(1).max(1);
                    self.update_pan_radar_from_canvas(now, false);
                    true
                } else {
                    false
                }
            }
            ScrollOverlayMode::PanCanvas2D => {
                if self.pan_canvas.undo_last() {
                    self.stitched_frames = self.stitched_frames.saturating_sub(1).max(1);
                    self.update_pan_radar_from_canvas(now, false);
                    true
                } else {
                    false
                }
            }
        };
        if undone {
            self.stitched_revision = self.stitched_revision.wrapping_add(1);
            self.sync_cached_stitched_if_dirty();
            let _ = self.render_all_windows();
        }
        undone
    }

    pub fn switch_mode(&mut self, next_mode: ScrollOverlayMode) {
        if self.mode == next_mode {
            return;
        }
        self.mode = next_mode;
        self.paused = true;
        self.runtime_state = ScrollRuntimeState::PausedManual;
        self.stitcher = VerticalScrollStitcher::new();
        self.vertical_session.reset();
        self.horizontal_canvas = ScrollPanCanvas::new();
        self.pan_canvas = ScrollPanCanvas::new();
        self.pan_radar = ScrollViewportRadar::default();
        self.resync_guard.reset();
        self.auto_runtime = AutoScrollRuntime::for_capture_height(self.capture_frame_rect.height());
        self.resync_tracking_active = false;
        self.seam_warning_curr_frame = None;
        self.cached_stitched_full = None;
        self.dock_thumb_cache = None;
        self.dock_thumb_cache_rev = u64::MAX;
        self.stitched_frames = 0;
        self.stitched_revision = self.stitched_revision.wrapping_add(1);
        self.cached_stitched_revision = u64::MAX;
        self.crop = ScrollCropRange::default();
        self.crop_modified = false;
        self.active_crop_edge = 0;
        self.dock_scroll_x = 0.0;
        self.dock_scroll_y = 0.0;
        self.dock_auto_follow = true;
        self.last_poll_frame_hash = 0;
        loupe::hide_loupe(self);

        let now = now_epoch_ms();
        let i18n = OverlayI18n::global();
        self.banner_text = match next_mode {
            ScrollOverlayMode::Vertical1D => {
                i18n.tr("已切换至纵向模式，画布已重置", "Switched to Vertical — canvas reset")
            }
            ScrollOverlayMode::Horizontal1D => i18n.tr(
                "已切换至横向模式，画布已重置",
                "Switched to Horizontal — canvas reset",
            ),
            ScrollOverlayMode::PanCanvas2D => {
                i18n.tr("已切换至全向模式，画布已重置", "Switched to Omni — canvas reset")
            }
        };
        self.banner_tone = 0;
        self.banner_until_ms = now + 1500;

        if !cfg!(test)
            && let Some(init_img) = capture_virtual_screen_bgra(self.capture_frame_rect)
        {
            self.last_poll_frame_hash = fast_frame_sample_hash(&init_img);
            let _ = self.push_frame(&init_img);
        }
        let _ = self.render_all_windows();
    }

    pub fn toggle_mode(&mut self) {
        let next = match self.mode {
            ScrollOverlayMode::Vertical1D => ScrollOverlayMode::Horizontal1D,
            ScrollOverlayMode::Horizontal1D => ScrollOverlayMode::PanCanvas2D,
            ScrollOverlayMode::PanCanvas2D => ScrollOverlayMode::Vertical1D,
        };
        self.switch_mode(next);
    }

    pub fn toggle_pause(&mut self) {
        if self.mode == ScrollOverlayMode::PanCanvas2D {
            self.paused = true;
            self.runtime_state = ScrollRuntimeState::PausedManual;
            let _ = self.render_all_windows();
            return;
        }
        let starting_auto = self.runtime_state != ScrollRuntimeState::AutoScrolling;
        let now = now_epoch_ms();
        if starting_auto {
            self.paused = false;
            self.runtime_state = ScrollRuntimeState::AutoScrolling;
            self.stall_unchanged_count = 0;
            self.last_auto_scroll_ms = 0;
            self.auto_scroll_started_ms = now;
            self.active_crop_edge = 0;
            self.dock_auto_follow = true;
            self.auto_runtime
                .reset_for_resume(self.capture_frame_rect.height());
            loupe::hide_loupe(self);
            t3k_logging::t3k_info!(
                "[ScrollCapture] 启动自动滚动: mode={:?}, rect={}x{}, wheel_units={}",
                self.mode,
                self.capture_frame_rect.width(),
                self.capture_frame_rect.height(),
                self.auto_runtime.wheel_units
            );
        } else {
            self.paused = true;
            self.runtime_state = ScrollRuntimeState::PausedManual;
            self.auto_runtime.phase = AutoScrollStepPhase::ReadyToScroll;
            t3k_logging::t3k_info!(
                "[ScrollCapture] 暂停自动滚动: frames={}",
                self.stitched_frames
            );
        }
        let _ = self.render_all_windows();
    }

    pub fn set_speed_preset(&mut self, preset: ScrollSpeedPreset) {
        self.speed_preset = preset;
        let _ = control_bar::render_control_bar_window(self);
    }

    fn enter_hold_at_bottom(&mut self, now: u64, reason_overshoot: bool) {
        self.runtime_state = ScrollRuntimeState::HoldAtBottom;
        self.paused = true;
        self.auto_runtime.phase = AutoScrollStepPhase::ReadyToScroll;
        self.auto_runtime.recovery_sm.reset();
        self.banner_text = if reason_overshoot {
            OverlayI18n::global().tr(
                "滚动幅度过大 · 已驻留请手动微滚接管",
                "Step overshot · Holding for manual wheel",
            )
        } else {
            OverlayI18n::global().tr(
                "已触底驻留 · 可手滚补截或按 Enter 完成",
                "Reached end · Wheel ready or press Enter",
            )
        };
        self.banner_tone = 1;
        self.banner_until_ms = now + 2200;
        t3k_logging::t3k_info!(
            "[ScrollCapture] 自动滚动驻留: overshoot={}, frames={}, wheel_units={}",
            reason_overshoot,
            self.stitched_frames,
            self.auto_runtime.wheel_units
        );
        let _ = self.render_all_windows();
    }

    fn evaluate_auto_settled_frame(
        &mut self,
        frame: ImageBuf,
        now: u64,
        from_lazy_load: bool,
        backtrack_attempt: u32,
    ) {
        let sp = speed_profile_for(self.speed_preset);
        if self.mode == ScrollOverlayMode::Horizontal1D {
            let moved = self.push_frame(&frame);
            if moved {
                self.auto_runtime.horiz_channel.on_moved();
                self.auto_runtime.phase = AutoScrollStepPhase::ReadyToScroll;
            } else if self.auto_runtime.horiz_channel.on_unchanged() {
                self.enter_hold_at_bottom(now, false);
            } else {
                self.auto_runtime.phase = AutoScrollStepPhase::ReadyToScroll;
            }
            return;
        }

        // 纵向闭环评估：运动沉降后做精确位移评估、亚刻度升级、超调回滚保护与懒加载二次采样
        let Some(last_ref) = self.vertical_session.last_frame().cloned() else {
            let _ = self.push_frame(&frame);
            self.auto_runtime.phase = AutoScrollStepPhase::ReadyToScroll;
            return;
        };
        let bgr = frame.convert_to(PixelFormat::Bgr8).to_tight();
        let tr = analyze_frame_transition(&last_ref, &bgr);

        // 1. 亚刻度 (<120) 遇老式控件静止 -> 升至整格 120 重试
        if tr.is_unchanged && self.auto_runtime.wheel_units < WHEEL_DELTA_UNIT {
            self.auto_runtime.allow_sub_detent = false;
            self.auto_runtime.wheel_units = WHEEL_DELTA_UNIT;
            self.auto_runtime.phase = AutoScrollStepPhase::ReadyToScroll;
            return;
        }

        // 2. 正向有效匹配 -> 闭环比例自调节步长 + 复用已算 tr 推入拼接（0 重复计算）
        if tr.matched && !tr.is_unchanged && !tr.is_backward_scroll && tr.scroll_delta >= 3 {
            let dyn_h = (bgr.height() as i32 - tr.sticky_top_rows - tr.sticky_bottom_rows).max(80);
            self.auto_runtime.recovery_sm.on_forward_success();
            self.auto_runtime.adapt_wheel_units_after_forward_match(
                tr.scroll_delta,
                dyn_h,
                self.speed_preset,
            );
            let _ = self.push_frame_inner(&frame, Some(tr));
            self.auto_runtime.phase = AutoScrollStepPhase::ReadyToScroll;
            return;
        }

        // 3. 超调失配保护（!matched && !is_unchanged && !is_backward_scroll）：绝不计入 stagnant_probes！
        let dyn_h = (bgr.height() as i32 - tr.sticky_top_rows - tr.sticky_bottom_rows).max(60);
        let rem_overlap = dyn_h - tr.scroll_delta;
        let is_overshoot = !tr.is_unchanged
            && !tr.is_backward_scroll
            && (!tr.matched || rem_overlap < (dyn_h * 12 / 100).max(18))
            && compute_frame_texture_std(&bgr) >= 3.0;
        if is_overshoot {
            let min_units = if self.auto_runtime.allow_sub_detent {
                48
            } else {
                WHEEL_DELTA_UNIT
            };
            let max_bt = self.auto_runtime.recovery_sm.policy().max_overshoot_backtracks;
            if backtrack_attempt < max_bt {
                let bt_scale = if backtrack_attempt == 0 {
                    0.55
                } else {
                    self.auto_runtime.recovery_sm.policy().overshoot_step_scale
                };
                let backtrack_units = ((self.auto_runtime.wheel_units as f64 * bt_scale).round()
                    as i32)
                    .max(min_units);
                let _ = send_vertical_wheel_units(backtrack_units);
                self.auto_runtime.wheel_units =
                    ((self.auto_runtime.wheel_units as f64
                        * self.auto_runtime.recovery_sm.policy().overshoot_step_scale)
                        .round() as i32)
                        .max(min_units);
                if !self.auto_runtime.allow_sub_detent {
                    self.auto_runtime.wheel_units =
                        ((self.auto_runtime.wheel_units + WHEEL_DELTA_UNIT / 2) / WHEEL_DELTA_UNIT)
                            .max(1)
                            * WHEEL_DELTA_UNIT;
                }
                self.auto_runtime.phase = AutoScrollStepPhase::WaitingBacktrack {
                    ready_at_ms: now + sp.delay_ms.max(85),
                    attempt: backtrack_attempt + 1,
                };
                return;
            }
            let action = self
                .auto_runtime
                .recovery_sm
                .on_overshoot_mismatch(&mut self.auto_runtime.wheel_units, min_units);
            if action == AutoScrollNonMatchAction::HoldForManualOvershoot {
                self.enter_hold_at_bottom(now, true);
            } else {
                self.auto_runtime.phase = AutoScrollStepPhase::ReadyToScroll;
            }
            return;
        }

        // 4. 真正静止或回弹：若在回滚中已经退回上帧原位，立刻以小步长进入下一轮防拉锯
        if backtrack_attempt > 0 {
            self.auto_runtime.phase = AutoScrollStepPhase::ReadyToScroll;
            return;
        }
        if from_lazy_load {
            // 懒加载二次采样仍无位移 -> 推进停滞探针计数，避免空转多等一轮
            let action = self
                .auto_runtime
                .recovery_sm
                .on_unchanged_or_rebound(tr.is_unchanged);
            if action == AutoScrollNonMatchAction::StopAtBottom {
                self.enter_hold_at_bottom(now, false);
            } else {
                self.auto_runtime.phase = AutoScrollStepPhase::ReadyToScroll;
            }
            return;
        }
        let action = self
            .auto_runtime
            .recovery_sm
            .on_unchanged_or_rebound(tr.is_unchanged);
        match action {
            AutoScrollNonMatchAction::WaitLazyLoadAndRecheck => {
                self.auto_runtime.phase = AutoScrollStepPhase::WaitingLazyLoad {
                    ready_at_ms: now + self.auto_runtime.recovery_sm.policy().lazy_load_wait_ms,
                };
            }
            AutoScrollNonMatchAction::StopAtBottom => {
                self.enter_hold_at_bottom(now, false);
            }
            _ => {
                self.auto_runtime.phase = AutoScrollStepPhase::ReadyToScroll;
            }
        }
    }

    /// 定时抓帧与非阻塞闭环自动滚动步进（供 `WM_TIMER` 与 M4 主循环统一调用）。
    pub fn tick_poll_and_auto_scroll(&mut self) {
        if !self.visible || self.finish_requested {
            return;
        }
        let now = now_epoch_ms();

        // 1. 放大镜定时收起 & 横幅过期隐藏
        if self.loupe_visible && self.loupe_auto_hide_at_ms > 0 && now >= self.loupe_auto_hide_at_ms
        {
            loupe::hide_loupe(self);
        }
        if self.banner_until_ms > 0 && now >= self.banner_until_ms && self.banner_hwnd_raw != 0 {
            self.banner_until_ms = 0;
            hide_native_window("scroll_status_banner", self.banner_hwnd_raw);
        }

        if cfg!(test) {
            return;
        }

        // 2. 自动滚动闭环状态机（纵向 / 横向双通道 + 光标安全入区/热区避让 + 运动沉降 + 超调回滚 + 懒加载）
        if self.runtime_state == ScrollRuntimeState::AutoScrolling
            && self.mode != ScrollOverlayMode::PanCanvas2D
        {
            let sp = speed_profile_for(self.speed_preset);
            let phase = std::mem::take(&mut self.auto_runtime.phase);
            match phase {
                AutoScrollStepPhase::ReadyToScroll => {
                    let zones = self.ui_hot_zones();
                    match prepare_cursor_for_auto_scroll(
                        self.capture_frame_rect,
                        &zones,
                        &mut self.auto_runtime.need_cursor_nudge,
                    ) {
                        CursorPrepareOutcome::BlockedByUiHotZone => {
                            // 光标正在控制栏/Dock 热区上：温和让步本步，绝不打空计为假触底！
                            self.auto_runtime.phase = AutoScrollStepPhase::ReadyToScroll;
                            return;
                        }
                        CursorPrepareOutcome::MovedNeedsSettle => {
                            // 光标刚程序化移入捕获区：非阻塞等待 45ms 待 Windows 完成滚轮目标窗切换再发轮
                            self.auto_runtime.phase = AutoScrollStepPhase::WaitingCursorSettle {
                                ready_at_ms: now + 45,
                            };
                            return;
                        }
                        CursorPrepareOutcome::Ready => {}
                    }
                    let units = self.auto_runtime.wheel_units.max(48);
                    let sent = if self.mode == ScrollOverlayMode::Horizontal1D {
                        self.auto_runtime.horiz_channel.send_step(units)
                    } else {
                        send_vertical_wheel_units(-units)
                    };
                    self.last_auto_scroll_ms = now;
                    if sent {
                        self.auto_runtime.phase = AutoScrollStepPhase::WaitingScrollDelay {
                            ready_at_ms: now + sp.delay_ms,
                        };
                    } else {
                        self.enter_hold_at_bottom(now, false);
                    }
                }
                AutoScrollStepPhase::WaitingCursorSettle { ready_at_ms } => {
                    if now < ready_at_ms {
                        self.auto_runtime.phase =
                            AutoScrollStepPhase::WaitingCursorSettle { ready_at_ms };
                        return;
                    }
                    let units = self.auto_runtime.wheel_units.max(48);
                    let sent = if self.mode == ScrollOverlayMode::Horizontal1D {
                        self.auto_runtime.horiz_channel.send_step(units)
                    } else {
                        send_vertical_wheel_units(-units)
                    };
                    self.last_auto_scroll_ms = now;
                    if sent {
                        self.auto_runtime.phase = AutoScrollStepPhase::WaitingScrollDelay {
                            ready_at_ms: now + sp.delay_ms,
                        };
                    } else {
                        self.enter_hold_at_bottom(now, false);
                    }
                }
                AutoScrollStepPhase::WaitingScrollDelay { ready_at_ms } => {
                    if now < ready_at_ms {
                        self.auto_runtime.phase =
                            AutoScrollStepPhase::WaitingScrollDelay { ready_at_ms };
                    } else if let Some(sample) = capture_virtual_screen_bgra(self.capture_frame_rect)
                    {
                        self.auto_runtime.phase = AutoScrollStepPhase::SettlingMotion {
                            prev_sample: sample,
                            step: 0,
                            next_check_ms: now + sp.settle_step_ms,
                            from_lazy_load: false,
                            backtrack_attempt: 0,
                        };
                    } else {
                        self.auto_runtime.phase = AutoScrollStepPhase::ReadyToScroll;
                    }
                }
                AutoScrollStepPhase::WaitingLazyLoad { ready_at_ms } => {
                    if now < ready_at_ms {
                        self.auto_runtime.phase =
                            AutoScrollStepPhase::WaitingLazyLoad { ready_at_ms };
                    } else if let Some(sample) = capture_virtual_screen_bgra(self.capture_frame_rect)
                    {
                        self.auto_runtime.phase = AutoScrollStepPhase::SettlingMotion {
                            prev_sample: sample,
                            step: 0,
                            next_check_ms: now + sp.settle_step_ms,
                            from_lazy_load: true,
                            backtrack_attempt: 0,
                        };
                    } else {
                        self.auto_runtime.phase = AutoScrollStepPhase::ReadyToScroll;
                    }
                }
                AutoScrollStepPhase::WaitingBacktrack {
                    ready_at_ms,
                    attempt,
                } => {
                    if now < ready_at_ms {
                        self.auto_runtime.phase = AutoScrollStepPhase::WaitingBacktrack {
                            ready_at_ms,
                            attempt,
                        };
                    } else if let Some(sample) = capture_virtual_screen_bgra(self.capture_frame_rect)
                    {
                        self.auto_runtime.phase = AutoScrollStepPhase::SettlingMotion {
                            prev_sample: sample,
                            step: 0,
                            next_check_ms: now + sp.settle_step_ms,
                            from_lazy_load: false,
                            backtrack_attempt: attempt,
                        };
                    } else {
                        self.auto_runtime.phase = AutoScrollStepPhase::ReadyToScroll;
                    }
                }
                AutoScrollStepPhase::SettlingMotion {
                    prev_sample,
                    step,
                    next_check_ms,
                    from_lazy_load,
                    backtrack_attempt,
                } => {
                    if now < next_check_ms {
                        self.auto_runtime.phase = AutoScrollStepPhase::SettlingMotion {
                            prev_sample,
                            step,
                            next_check_ms,
                            from_lazy_load,
                            backtrack_attempt,
                        };
                    } else if let Some(curr) = capture_virtual_screen_bgra(self.capture_frame_rect) {
                        if is_motion_settled(&prev_sample, &curr) || step + 1 >= sp.max_settle_steps
                        {
                            self.last_poll_frame_hash = fast_frame_sample_hash(&curr);
                            self.evaluate_auto_settled_frame(
                                curr,
                                now,
                                from_lazy_load,
                                backtrack_attempt,
                            );
                        } else {
                            self.auto_runtime.phase = AutoScrollStepPhase::SettlingMotion {
                                prev_sample: curr,
                                step: step + 1,
                                next_check_ms: now + sp.settle_step_ms,
                                from_lazy_load,
                                backtrack_attempt,
                            };
                        }
                    } else {
                        self.auto_runtime.phase = AutoScrollStepPhase::ReadyToScroll;
                    }
                }
            }
            return;
        }

        // 3. 手动 / 驻留 / 2D 全向模式周期性像素变化轮询（快速 hash 节流，仅变化时入栈拼接）
        if now.saturating_sub(self.last_poll_ms) >= POLL_CAPTURE_INTERVAL_MS {
            self.last_poll_ms = now;
            if let Some(frame) = capture_virtual_screen_bgra(self.capture_frame_rect) {
                let h = fast_frame_sample_hash(&frame);
                if h != self.last_poll_frame_hash {
                    self.last_poll_frame_hash = h;
                    let _ = self.push_frame(&frame);
                }
            }
        }
    }

    /// 处理 Channel 2 (`InputStreamSlot`) 跨进程 1000Hz 输入流事件（供 M4 `main.rs` 调用）。
    pub fn handle_input_stream_slots(&mut self, slots: &[InputStreamSlot]) {
        if !self.visible || self.finish_requested {
            return;
        }
        for slot in slots {
            let kind = slot.event_kind;
            if kind == InputStreamEventKind::KeyDown as u32 {
                let vk = slot.vk_or_button as u16;
                if vk == VK_CONTROL.0 || vk == 0xA2 || vk == 0xA3 {
                    self.stream_ctrl_down = true;
                    continue;
                }
                if vk == VK_SHIFT.0 || vk == 0xA0 || vk == 0xA1 {
                    self.stream_shift_down = true;
                    continue;
                }
                if self.dispatch_transient_key(vk, self.stream_ctrl_down, self.stream_shift_down) {
                    if !self.visible || self.finish_requested {
                        return;
                    }
                    continue;
                }
            } else if kind == InputStreamEventKind::KeyUp as u32 {
                let vk = slot.vk_or_button as u16;
                if vk == VK_CONTROL.0 || vk == 0xA2 || vk == 0xA3 {
                    self.stream_ctrl_down = false;
                } else if vk == VK_SHIFT.0 || vk == 0xA0 || vk == 0xA1 {
                    self.stream_shift_down = false;
                }
            } else if kind == InputStreamEventKind::MouseWheel as u32 {
                let in_dock = slot.x >= self.thumbnail_rect.left
                    && slot.x <= self.thumbnail_rect.right
                    && slot.y >= self.thumbnail_rect.top
                    && slot.y <= self.thumbnail_rect.bottom;
                if in_dock {
                    self.dock_auto_follow = false;
                    let step = -(slot.delta as f32 / 120.0) * 56.0 * self.dpi_scale.max(1.0);
                    if self.dock_orientation == 1 {
                        self.dock_scroll_x =
                            (self.dock_scroll_x + step).clamp(0.0, self.dock_layout.max_scroll_x);
                    } else {
                        self.dock_scroll_y =
                            (self.dock_scroll_y + step).clamp(0.0, self.dock_layout.max_scroll_y);
                    }
                    let _ = dock::render_dock_window(self);
                } else if self.runtime_state == ScrollRuntimeState::AutoScrolling {
                    // 用户手动滚轮介入 -> 无感交棒手动就绪态
                    self.paused = true;
                    self.runtime_state = ScrollRuntimeState::PausedManual;
                    self.auto_runtime.phase = AutoScrollStepPhase::ReadyToScroll;
                    let _ = self.render_all_windows();
                }
            } else if kind == InputStreamEventKind::MouseButtonDown as u32 {
                let ctrl_pad = 4;
                let in_ctrl = slot.x >= self.control_bar_rect.left - ctrl_pad
                    && slot.x <= self.control_bar_rect.right + ctrl_pad
                    && slot.y >= self.control_bar_rect.top - ctrl_pad
                    && slot.y <= self.control_bar_rect.bottom + ctrl_pad;
                let in_open_pop = self.popover_visible
                    && slot.x >= self.popover_rect.left - ctrl_pad
                    && slot.x <= self.popover_rect.right + ctrl_pad
                    && slot.y >= self.popover_rect.top - ctrl_pad
                    && slot.y <= self.popover_rect.bottom + ctrl_pad;
                let in_recent_pop = !self.popover_visible
                    && self.last_popover_closed_ms > 0
                    && now_epoch_ms().saturating_sub(self.last_popover_closed_ms) <= 180
                    && slot.x >= self.last_popover_rect.left - ctrl_pad
                    && slot.x <= self.last_popover_rect.right + ctrl_pad
                    && slot.y >= self.last_popover_rect.top - ctrl_pad
                    && slot.y <= self.last_popover_rect.bottom + ctrl_pad;
                let in_pop = in_open_pop || in_recent_pop;
                let in_dock = slot.x >= self.thumbnail_rect.left
                    && slot.x <= self.thumbnail_rect.right
                    && slot.y >= self.thumbnail_rect.top
                    && slot.y <= self.thumbnail_rect.bottom;
                if self.popover_visible && !in_ctrl && !in_open_pop {
                    control_bar::close_popover(self);
                }
                if !in_dock {
                    self.active_crop_edge = 0;
                }
                let within_start_grace = self.auto_scroll_started_ms > 0
                    && now_epoch_ms().saturating_sub(self.auto_scroll_started_ms) <= 240;
                if !in_ctrl
                    && !in_pop
                    && !in_dock
                    && !within_start_grace
                    && self.runtime_state == ScrollRuntimeState::AutoScrolling
                {
                    // 用户左键点击底层滚动条或正文 -> 无感交棒手动抓帧态
                    self.paused = true;
                    self.runtime_state = ScrollRuntimeState::PausedManual;
                    self.auto_runtime.phase = AutoScrollStepPhase::ReadyToScroll;
                    let _ = self.render_all_windows();
                }
            }
        }
    }

    /// 统一处理长截图瞬态快捷键（供窗口 `WM_KEYDOWN` 与 Channel 2 输入流共用，带 120ms 同键去重防双触发自杀）。
    pub fn dispatch_transient_key(&mut self, vk: u16, ctrl: bool, shift: bool) -> bool {
        let now = now_epoch_ms();
        let is_toggle_or_terminal = matches!(
            vk,
            v if v == VK_SPACE.0 || v == VK_ESCAPE.0 || v == VK_RETURN.0 || v == VK_F1.0
        );
        if is_toggle_or_terminal
            && self.last_transient_key.0 == vk
            && now.saturating_sub(self.last_transient_key.1) <= 120
        {
            return true;
        }
        if is_toggle_or_terminal {
            self.last_transient_key = (vk, now);
        }
        if vk == VK_ESCAPE.0 {
            self.close();
            return true;
        }
        if vk == VK_RETURN.0 {
            self.finish_with_action(ScrollFinishAction::Confirm);
            return true;
        }
        if vk == VK_F1.0 {
            self.toggle_shortcut_guide();
            return true;
        }
        if ctrl && vk == b'Z' as u16 {
            let _ = self.undo_last_segment();
            return true;
        }
        if ctrl && vk == b'S' as u16 {
            self.finish_with_action(ScrollFinishAction::SaveAs);
            return true;
        }
        if ctrl && vk == b'C' as u16 {
            self.finish_with_action(ScrollFinishAction::Copy);
            return true;
        }
        if ctrl && vk == b'T' as u16 {
            self.finish_with_action(ScrollFinishAction::Pin);
            return true;
        }
        if vk == VK_SPACE.0 && self.mode != ScrollOverlayMode::PanCanvas2D {
            self.toggle_pause();
            return true;
        }
        self.runtime_state != ScrollRuntimeState::AutoScrolling
            && dock::nudge_active_crop_edge(self, vk, shift)
    }

    pub fn full_stitched_image(&self) -> Option<ImageBuf> {
        let built = if self.mode == ScrollOverlayMode::Vertical1D {
            self.vertical_session
                .build_stitched_image()
                .or_else(|| self.cached_stitched_full.clone())
        } else {
            self.cached_stitched_full.clone().or_else(|| match self.mode {
                ScrollOverlayMode::Vertical1D => None,
                ScrollOverlayMode::Horizontal1D => self.horizontal_canvas.image().cloned(),
                ScrollOverlayMode::PanCanvas2D => self.pan_canvas.image().cloned(),
            })
        };
        built
            .or_else(|| capture_virtual_screen_bgra(self.capture_frame_rect))
            .map(|i| i.convert_to(PixelFormat::Bgra8Straight))
    }

    pub fn cropped_stitched_image(&self) -> Option<ImageBuf> {
        let base = self.full_stitched_image()?;
        let fw = base.width() as i32;
        let fh = base.height() as i32;
        if fw <= 0 || fh <= 0 {
            return None;
        }
        let top = self.crop.top_row.clamp(0, fh - 1);
        let bot = self.effective_bottom(fh).clamp(top + 1, fh);
        let left = self.crop.left_col.clamp(0, fw - 1);
        let right = self.effective_right(fw).clamp(left + 1, fw);
        let cropped = if top == 0 && bot == fh && left == 0 && right == fw {
            base
        } else {
            crop_image_buf(&base, RectI::new(left, top, right, bot))?
        };
        Some(cropped.convert_to(PixelFormat::Bgra8Straight))
    }

    fn effective_export_config(&self) -> CaptureExportConfig {
        let mut cfg = self.export_config.clone();
        if let Some(ref dir) = self.configured_save_dir {
            cfg.save_dir = dir.clone();
        }
        if !self.configured_image_format.trim().is_empty() {
            cfg.format = normalize_capture_format(&self.configured_image_format);
        }
        cfg
    }

    pub fn finish_and_save(&mut self) {
        self.finish_with_action(ScrollFinishAction::Confirm);
    }

    pub fn finish_with_action(&mut self, action: ScrollFinishAction) {
        if self.finish_requested {
            return;
        }
        if action == ScrollFinishAction::Cancelled {
            self.close();
            return;
        }
        self.finish_requested = true;
        let full_img_opt = self.full_stitched_image();
        let img_opt = self.cropped_stitched_image();
        let crop_snapshot = self.crop;
        let crop_modified = self.crop_modified;
        let frame_rect = self.capture_frame_rect;
        let frames = self.stitched_frames.max(1);
        let show_editor = self.show_editor_on_finish;
        let pin_auto_fit = self.pin_auto_fit;
        let exp_cfg = self.effective_export_config();
        let save_dir = exp_cfg.save_dir.clone();

        match action {
            ScrollFinishAction::Confirm => {
                if show_editor && let Some(full_img) = full_img_opt {
                    // scrollShowEditorOnFinish 开启时进入长图精修工作台，绝不误跳拼图编辑器
                    self.close();
                    if let Ok(mut ed) = ScrollCaptureEditorWindow::global().lock() {
                        ed.open(full_img, crop_snapshot, frames, frame_rect, Some(save_dir));
                    }
                    return;
                }
                self.close();
                if let Some(img) = img_opt {
                    let saved = if exp_cfg.save_to_file {
                        save_image_with_export_config(&img, &exp_cfg, "Tools3000_Scroll").ok()
                    } else {
                        None
                    };
                    let copied = if exp_cfg.copy_to_clipboard {
                        write_image_to_clipboard_dib(&img)
                    } else {
                        false
                    };
                    let _ = notify_clipboard_image_copied_if_png(
                        saved.as_deref(),
                        copied,
                        "Tools3000.exe",
                    );
                    let i18n = OverlayI18n::global();
                    let toast_msg = match (saved.is_some(), copied) {
                        (true, true) => i18n.tr(
                            "长截图已保存并复制到剪贴板",
                            "Scroll capture saved and copied to clipboard",
                        ),
                        (true, false) => i18n.tr("长截图已保存", "Scroll capture saved"),
                        (false, true) => i18n.tr(
                            "长截图已复制到剪贴板",
                            "Scroll capture copied to clipboard",
                        ),
                        (false, false) => i18n.tr("长截图已完成", "Scroll capture completed"),
                    };
                    emit_overlay_completion_toast(&toast_msg, frame_rect);
                    t3k_logging::t3k_info!(
                        "[ScrollCapture] 长截图完成: frames={}, copied={}, fmt={}, quality={}, file={}",
                        frames,
                        copied,
                        exp_cfg.format,
                        exp_cfg.quality,
                        saved
                            .as_ref()
                            .map(|p| p.display().to_string())
                            .unwrap_or_default()
                    );
                }
            }
            ScrollFinishAction::Copy => {
                self.close();
                if let Some(ref img) = img_opt
                    && write_image_to_clipboard_dib(img)
                {
                    let msg = OverlayI18n::global().tr(
                        "长截图已复制到剪贴板",
                        "Scroll capture copied to clipboard",
                    );
                    emit_overlay_completion_toast(&msg, frame_rect);
                }
            }
            ScrollFinishAction::SaveAs => {
                if let Some(img) = img_opt {
                    let ext = normalize_capture_format(&exp_cfg.format);
                    let def_name = format_capture_export_filename(
                        &exp_cfg.save_as_filename_template,
                        "Tools3000_Scroll",
                        &ext,
                        img.width(),
                        img.height(),
                        None,
                    );
                    let init_filter_idx = filter_index_for_format(&ext);
                    let quality = exp_cfg.quality;
                    let client = OverlayIpcClient::global();
                    self.close();
                    if client.has_pipe_session() && !cfg!(test) {
                        let dir_str = save_dir.display().to_string();
                        let _ = client.delegate_to_worker(
                            "shell-dialog",
                            "saveFile",
                            json!({
                                "mode": "saveFile",
                                "defaultFileName": def_name,
                                "defaultExtension": ext,
                                "initialDirectory": dir_str,
                                "initialFilterIndex": init_filter_idx,
                                "filters": save_dialog_filters_json()
                            }),
                            move |resp| {
                                let accepted = resp
                                    .get("accepted")
                                    .and_then(|v| v.as_bool())
                                    .unwrap_or(false);
                                let filter_idx = resp
                                    .get("selectedFilterIndex")
                                    .and_then(|v| v.as_u64())
                                    .unwrap_or(u64::from(init_filter_idx)) as u32;
                                if accepted
                                    && let Some(path_str) =
                                        resp.get("selectedPath").and_then(|v| v.as_str())
                                    && !path_str.trim().is_empty()
                                {
                                    let target =
                                        resolve_save_path_with_extension(path_str, filter_idx);
                                    if let Ok(bytes) = encode_image_for_path_with_quality(
                                        &img, &target, quality,
                                    ) && t3k_system::fs_atomic::atomic_write_bytes(
                                        &target, &bytes, false,
                                    )
                                    .is_ok()
                                    {
                                        let msg = OverlayI18n::global()
                                            .tr("长截图已保存", "Scroll capture saved");
                                        emit_overlay_completion_toast(&msg, frame_rect);
                                    }
                                }
                            },
                        );
                        return;
                    }
                    // 无 P4 管道或测试期：严禁调用进程内 comdlg32，按配置模板与格式安全落盘并弹 Toast
                    if save_image_with_export_config(&img, &exp_cfg, "Tools3000_Scroll").is_ok() {
                        let msg =
                            OverlayI18n::global().tr("长截图已保存", "Scroll capture saved");
                        emit_overlay_completion_toast(&msg, frame_rect);
                    }
                    return;
                }
                self.close();
            }
            ScrollFinishAction::Pin => {
                self.close();
                if let Some(img) = img_opt {
                    let w = img.width().max(1) as i32;
                    let h = img.height().max(1) as i32;
                    let pin_rect = if pin_auto_fit {
                        let work = query_work_area_for_rect(frame_rect);
                        compute_centered_markup_rect(w, h, work)
                    } else {
                        RectI::from_xywh(frame_rect.left, frame_rect.top, w, h)
                    };
                    let _ = super::pin_windows::create_pin_from_image(
                        None,
                        img,
                        pin_rect,
                        String::new(),
                        format!("scroll_{}", now_epoch_ms()),
                        true,
                    );
                }
            }
            ScrollFinishAction::Annotate => {
                // 1:1 对齐 main:ScreenCapture.cpp:732-758：一步打包完整 1:1 原图 + 无损裁切区间直通 1:1 长画布标注，
                // 不再先跳无标注纯裁剪窗，更绝不掉入 pin_id = 0 破损路径！
                self.close();
                if let Some(full_img) = full_img_opt {
                    let work = query_work_area_for_rect(frame_rect);
                    let initial_crop = if crop_modified {
                        Some(crop_snapshot)
                    } else {
                        None
                    };
                    let req = build_standalone_edit_request(
                        full_img,
                        initial_crop,
                        work,
                        frames,
                        StandaloneEditSourceKind::ScrollCapture,
                        exp_cfg.format,
                        exp_cfg.quality,
                        exp_cfg.filename_template,
                        Some(save_dir),
                    );
                    let _ = launch_standalone_edit(req);
                }
            }
            ScrollFinishAction::Ocr => {
                // 使用独立 OCR 请求序号并在关闭 5 窗后通过 UI 线程安全派发通道打开 OcrResultWindow
                self.close();
                if let Some(img) = img_opt {
                    let _ = dispatch_scroll_ocr_async(img);
                }
            }
            ScrollFinishAction::Cancelled => self.close(),
        }
    }

    pub fn close(&mut self) {
        self.generation_token = self.generation_token.wrapping_add(1);
        self.visible = false;
        self.paused = false;
        self.finish_requested = false;
        self.runtime_state = ScrollRuntimeState::Idle;
        self.loupe_rect = None;
        self.popover_visible = false;
        self.popover_kind = PopoverKind::None;
        self.last_popover_rect = RectI::default();
        self.last_popover_closed_ms = 0;
        self.loupe_visible = false;
        self.popover_visible = false;
        self.popover_kind = PopoverKind::None;
        self.last_popover_rect = RectI::default();
        self.last_popover_closed_ms = 0;
        self.tooltip_visible = false;
        self.shortcut_hint_shown = false;
        self.dock_dragging_handle = 0;
        self.dock_dragging_scroll = false;
        self.control_dragging = false;
        self.active_crop_edge = 0;
        self.banner_until_ms = 0;

        dock::stop_dock_auto_scroll_timer(self);
        frame::kill_frame_poll_timer(self.hwnd_raw);
        self.poll_timer_active = false;
        self.resync_guard.reset();
        self.vertical_session.reset();
        self.auto_runtime.phase = AutoScrollStepPhase::ReadyToScroll;
        self.resync_tracking_active = false;
        self.seam_warning_curr_frame = None;
        control_bar::clear_control_bar_hit_bounds();

        hide_native_window("scroll_status_banner", self.banner_hwnd_raw);
        hide_native_window("scroll_tooltip", self.tooltip_hwnd_raw);
        hide_native_window("scroll_cut_loupe", self.loupe_hwnd_raw);
        hide_native_window("scroll_capture_popover", self.popover_hwnd_raw);
        hide_native_window("scroll_capture_dock", self.dock_hwnd_raw);
        hide_native_window("scroll_capture_control_bar", self.control_bar_hwnd_raw);
        hide_native_window("scroll_capture_overlay", self.hwnd_raw);

        destroy_native_window("scroll_status_banner", &mut self.banner_hwnd_raw);
        destroy_native_window("scroll_tooltip", &mut self.tooltip_hwnd_raw);
        destroy_native_window("scroll_cut_loupe", &mut self.loupe_hwnd_raw);
        destroy_native_window("scroll_capture_popover", &mut self.popover_hwnd_raw);
        destroy_native_window("scroll_capture_dock", &mut self.dock_hwnd_raw);
        destroy_native_window("scroll_capture_control_bar", &mut self.control_bar_hwnd_raw);
        destroy_native_window("scroll_capture_overlay", &mut self.hwnd_raw);
        if !cfg!(test) {
            crate::capture::live_window::shortcut_hint::hide_shortcut_hint_window();
        }

        self.cached_stitched_full = None;
        self.dock_thumb_cache = None;
        self.dock_thumb_cache_rev = u64::MAX;
        self.stitched_frames = 0;
        dock::release_dock_bitmap_cache();
        loupe::release_loupe_bitmap_cache();
    }
}

/// 窗口消息统一瞬态热键入口（供 `frame` / `control_bar` / `dock` `WM_KEYDOWN` 消费，避免按键穿透）。
pub fn handle_scroll_transient_keydown(vk: u16) -> bool {
    let ctrl = unsafe { (GetKeyState(VK_CONTROL.0 as i32) as u16 & 0x8000) != 0 };
    let shift = unsafe { (GetKeyState(VK_SHIFT.0 as i32) as u16 & 0x8000) != 0 };
    if let Ok(mut g) = ScrollCaptureOverlay::global().lock()
        && g.visible
    {
        return g.dispatch_transient_key(vk, ctrl, shift);
    }
    false
}

pub fn enforce_scroll_z_order(ov: &ScrollCaptureOverlay) {
    if cfg!(test) || !ov.visible {
        return;
    }
    let order = [
        ov.hwnd_raw,
        ov.banner_hwnd_raw,
        ov.dock_hwnd_raw,
        ov.loupe_hwnd_raw,
        ov.control_bar_hwnd_raw,
        ov.tooltip_hwnd_raw,
        ov.popover_hwnd_raw,
    ];
    for raw in order {
        if raw == 0 {
            continue;
        }
        let hwnd = HWND(raw as *mut c_void);
        unsafe {
            if IsWindowVisible(hwnd).as_bool() {
                let _ = SetWindowPos(
                    hwnd,
                    Some(HWND_TOPMOST),
                    0,
                    0,
                    0,
                    0,
                    SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE,
                );
            }
        }
    }
}

pub fn start_scroll_capture_live(frame_rect: RectI, mode: ScrollOverlayMode) -> Result<(), String> {
    let mut guard = ScrollCaptureOverlay::global()
        .lock()
        .map_err(|e| e.to_string())?;
    guard.open(frame_rect, mode);
    Ok(())
}

pub fn stop_scroll_capture_live() {
    if let Ok(mut guard) = ScrollCaptureOverlay::global().lock() {
        guard.close();
    }
}

/// 真实 D2D 离屏场景渲染助手（供 M4 `--snapshot-phase3` `scroll_capture_dock_bar.png` 直接复用）。
pub fn render_scroll_capture_snapshot_to_d2d(
    gfx: &SharedGraphics,
    rt: &ID2D1RenderTarget,
    ov: &ScrollCaptureOverlay,
    desktop_bg: Option<&ImageBuf>,
    dpi_scale: f32,
) {
    let s = dpi_scale.max(1.0);
    let hub = OverlayThemeHub::global();
    let snap = hub.snapshot();
    let palette = hub.current_palette();
    let style = hub.current_floating_style();
    let _material = to_graphics_material(snap.surface_material);

    let make_ctx = |rect: RectI| {
        desktop_bg.and_then(|bg| {
            let cropped = crop_image_buf(bg, rect)?;
            let frosted = build_frosted_backdrop(
                &cropped,
                snap.effective_dark,
                BackdropPreset::LightFrosted,
                1280,
            )?;
            let bmp = upload_backdrop_bitmap(rt, &frosted).ok()?;
            Some(t3k_graphics::GlassBackdropContext {
                blurred_bitmap: bmp,
                canvas_origin: t3k_graphics::PointF::new(rect.left as f32, rect.top as f32),
                canvas_size: t3k_graphics::SizeF::new(
                    rect.width().max(1) as f32,
                    rect.height().max(1) as f32,
                ),
            })
        })
    };

    let f_pad = (frame::FRAME_PAD_DIP * s).ceil();
    let f_rect = frame::frame_window_rect(ov.capture_frame_rect, s);
    let f_state = FrameBorderVisualState::resolve(ov, now_epoch_ms());
    unsafe {
        let mut prev = windows_numerics::Matrix3x2::default();
        rt.GetTransform(&mut prev);
        rt.SetTransform(&windows_numerics::Matrix3x2::translation(
            f_rect.left as f32,
            f_rect.top as f32,
        ));
        frame::draw_scroll_frame_scene_d2d(
            rt,
            f_rect.width().max(1) as f32,
            f_rect.height().max(1) as f32,
            f_pad,
            f_state,
            s,
            &palette,
        );
        rt.SetTransform(&prev);
    }

    let (out_w, out_h) = ov.effective_cropped_output_dimensions();
    let metrics_text = format!("{out_w} × {out_h}");
    let is_auto = ov.runtime_state == ScrollRuntimeState::AutoScrolling
        && ov.mode != ScrollOverlayMode::PanCanvas2D;
    let ctrl_layout =
        control_bar::build_control_bar_layout(s, 1920, &metrics_text, ov.mode, is_auto);
    let bar_rect = RectI::from_xywh(
        ov.control_bar_rect.left,
        ov.control_bar_rect.top,
        ctrl_layout.bar_width,
        ctrl_layout.bar_height,
    );
    let bar_ctx = make_ctx(bar_rect);
    control_bar::draw_scroll_control_bar_scene_d2d(
        gfx,
        rt,
        bar_rect.left as f32,
        bar_rect.top as f32,
        &ctrl_layout,
        &metrics_text,
        ov.mode,
        ov.runtime_state,
        false,
        ov.control_hovered_btn,
        ov.control_pressed_btn,
        ov.control_hovered_grip,
        s,
        &palette,
        style,
        bar_ctx.as_ref(),
    );

    let owned_full = if ov.cached_stitched_full.is_none() {
        ov.full_stitched_image()
    } else {
        None
    };
    let full_img = ov.cached_stitched_full.as_ref().or(owned_full.as_ref());
    let (fw, fh) = full_img
        .map(|i| (i.width() as i32, i.height() as i32))
        .unwrap_or((out_w, out_h));
    let dock_rect = ov.thumbnail_rect;
    let dock_layout = dock::compute_scroll_dock_layout(
        dock_rect.width().max(200) as f32,
        dock_rect.height().max(240) as f32,
        fw,
        fh,
        ov.crop,
        ov.dock_scroll_x,
        ov.dock_scroll_y,
        ov.crop_modified,
        s,
        ov.can_undo_last_segment(),
        ov.dock_orientation,
        ov.dock_auto_follow,
    );
    let thumb = full_img.and_then(|img| {
        let tw = (dock_layout.image_rect.width().round() as u32).clamp(32, 640);
        let th = (dock_layout.image_rect.height().round() as u32).clamp(32, 1600);
        t3k_capture_scroll::resize_image_high_quality(img, tw, th)
    });
    let est_bytes = full_img.map(|i| i.as_bytes().len()).unwrap_or(0);
    let dock_ctx = make_ctx(dock_rect);
    dock::draw_scroll_dock_scene_d2d(
        gfx,
        rt,
        dock_rect.left as f32,
        dock_rect.top as f32,
        &dock_layout,
        thumb.as_ref(),
        ov.stitched_frames.max(1),
        out_w,
        out_h,
        est_bytes,
        ov.active_crop_edge,
        ov.dock_hovered,
        s,
        &palette,
        style,
        dock_ctx.as_ref(),
    );

    if let Some(lrect) = ov.loupe_rect {
        let lw = lrect.width().max(180);
        let lh = lrect.height().max(96);
        let slice = full_img.and_then(|f| {
            let y0 = (ov.crop.top_row - lh / 2).clamp(0, (fh - lh).max(0));
            let x0 = ((fw - lw) / 2).max(0);
            crop_image_buf(f, RectI::new(x0, y0, (x0 + lw).min(fw), (y0 + lh).min(fh)))
        });
        let i18n = OverlayI18n::global();
        let meta = i18n.tr_fmt(
            "裁切 -{0} px · 成品 {1} × {2}",
            "Trim -{0} px · {1} × {2}",
            &[
                &ov.crop.top_row.max(0).to_string(),
                &out_w.to_string(),
                &out_h.to_string(),
            ],
        );
        let hint = i18n.tr("Shift 微调", "Shift fine");
        let loupe_ctx = make_ctx(lrect);
        loupe::draw_scroll_loupe_scene_d2d(
            gfx,
            rt,
            lrect.left as f32,
            lrect.top as f32,
            lw as f32,
            lh as f32,
            slice.as_ref(),
            (lh as f32) * 0.42,
            true,
            ov.active_crop_edge.max(1),
            ov.loupe_is_seam_warning,
            &meta,
            &hint,
            false,
            s,
            &palette,
            style,
            loupe_ctx.as_ref(),
        );
    }
}

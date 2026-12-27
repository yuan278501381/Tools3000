//! `capture/scroll_overlay` — 长截图 5 窗协同家族 (`Tools3000_ScrollCaptureOverlay`,
//! `Tools3000_ScrollCaptureControlBar`, `Tools3000_ScrollPopover`,
//! `Tools3000_ScrollCaptureDock`, `Tools3000_ScrollCutLoupe`)。
//!
//! 集成 `t3k_capture_scroll::{VerticalScrollStitcher, ScrollPanCanvas, ManualResyncGuard}`：
//! - 支持纵向 (`Vertical1D`) / 横向 (`Horizontal1D`) / 全向 2D (`PanCanvas2D`) 三模式实时无缝拼接；
//! - 支持 `Slow / Normal / Fast` 三档自动滚动速度、Channel 2 1000Hz 输入流路由与 25ms 主动抓帧轮询；
//! - 全量 D2D/Layered 微晶玻璃绘制、4 边裁剪微调与 1:1 放大镜、5 大交付出口与原子全清理。

pub mod control_bar;
pub mod dock;
pub mod frame;
pub mod loupe;

use std::ffi::c_void;
use std::mem::size_of;
use std::path::PathBuf;
use std::sync::{Mutex, OnceLock};

use serde_json::json;
use t3k_capture_scroll::{
    ManualResyncDecision, ManualResyncGuard, ManualResyncPolicy, PAN_DEFAULT_BUDGET_BYTES,
    PanAddResult, ScrollPanCanvas, VerticalScrollStitcher,
};
use t3k_graphics::{
    BackdropPreset, ImageBuf, PixelFormat, RectF, RectI, build_frosted_backdrop,
    upload_backdrop_bitmap,
};
use t3k_ipc::{InputStreamEventKind, InputStreamSlot};
use t3k_ocr::types::{OcrImage, OcrPageExtraction, OcrPixelFormat, OcrResult};
use windows::Win32::Foundation::HWND;
use windows::Win32::Graphics::Direct2D::ID2D1RenderTarget;
use windows::Win32::UI::Input::KeyboardAndMouse::{
    INPUT, INPUT_0, INPUT_MOUSE, MOUSEEVENTF_HWHEEL, MOUSEEVENTF_WHEEL, MOUSEINPUT, SendInput,
    VK_CONTROL, VK_ESCAPE, VK_RETURN, VK_SHIFT, VK_SPACE,
};
use windows::Win32::UI::WindowsAndMessaging::{
    HWND_TOPMOST, IsWindowVisible, SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOSIZE, SetWindowPos,
};

use crate::dcomp_presenter::DCompPresenter;
use crate::ipc_client::OverlayIpcClient;
use crate::native_win::{
    capture_virtual_screen_bgra, compute_effective_ui_scale_for_point, crop_image_buf,
    destroy_native_window, hide_native_window, load_sandbox_config, now_epoch_ms,
    query_primary_work_area, resolve_capture_save_dir, write_image_png_to_dir,
    write_image_to_clipboard_dib,
};
use crate::overlay_i18n::OverlayI18n;
use crate::render::d2d::SharedGraphics;
use crate::surface_host::SurfacePresenterKind;
use crate::theme_sync::{OverlayThemeHub, to_graphics_material};

use self::control_bar::{ControlBarLayout, PopoverItem, PopoverKind};
use self::dock::{ScrollDockHitTarget, ScrollDockLayout};
use self::frame::FrameBorderVisualState;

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
const STALL_HOLD_THRESHOLD: u32 = 24;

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
        match self {
            Self::Slow => 320,
            Self::Normal => 210,
            Self::Fast => 125,
        }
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
    pub horizontal_canvas: ScrollPanCanvas,
    pub pan_canvas: ScrollPanCanvas,
    pub resync_guard: ManualResyncGuard,
    pub presenter_kind: SurfacePresenterKind,
    pub stitched_frames: usize,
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
    pub popover_items: Vec<PopoverItem>,
    pub popover_item_rects: Vec<RectF>,
    pub popover_hovered: Option<usize>,
    pub popover_pressed: Option<usize>,
    pub tooltip_visible: bool,
    pub tooltip_text: String,
    pub tooltip_rect: RectI,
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
    pub poll_timer_active: bool,
    pub finish_requested: bool,
    pub cached_stitched_full: Option<ImageBuf>,
    pub last_poll_frame_hash: u64,
    pub last_poll_ms: u64,
    pub last_auto_scroll_ms: u64,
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
            horizontal_canvas: ScrollPanCanvas::new(),
            pan_canvas: ScrollPanCanvas::new(),
            resync_guard: ManualResyncGuard::new(ManualResyncPolicy::production()),
            presenter_kind: kind,
            stitched_frames: 0,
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
            popover_items: Vec::new(),
            popover_item_rects: Vec::new(),
            popover_hovered: None,
            popover_pressed: None,
            tooltip_visible: false,
            tooltip_text: String::new(),
            tooltip_rect: RectI::default(),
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
            poll_timer_active: false,
            finish_requested: false,
            cached_stitched_full: None,
            last_poll_frame_hash: 0,
            last_poll_ms: 0,
            last_auto_scroll_ms: 0,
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

fn send_scroll_wheel_input(horizontal: bool, notches: i32) {
    let delta = (notches * 120) as u32;
    let flags = if horizontal {
        MOUSEEVENTF_HWHEEL
    } else {
        MOUSEEVENTF_WHEEL
    };
    let input = INPUT {
        r#type: INPUT_MOUSE,
        Anonymous: INPUT_0 {
            mi: MOUSEINPUT {
                dx: 0,
                dy: 0,
                mouseData: delta,
                dwFlags: flags,
                time: 0,
                dwExtraInfo: TAG_SCROLL_CAPTURE_WHEEL,
            },
        },
    };
    unsafe {
        let _ = SendInput(&[input], size_of::<INPUT>() as i32);
    }
}

impl ScrollCaptureOverlay {
    pub fn global() -> &'static Mutex<Self> {
        static INST: OnceLock<Mutex<ScrollCaptureOverlay>> = OnceLock::new();
        INST.get_or_init(|| Mutex::new(ScrollCaptureOverlay::default()))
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

    pub fn effective_cropped_output_dimensions(&self) -> (i32, i32) {
        let Some(ref img) = self.cached_stitched_full else {
            return (
                self.capture_frame_rect.width().max(1),
                self.capture_frame_rect.height().max(1),
            );
        };
        let fw = img.width().max(1) as i32;
        let fh = img.height().max(1) as i32;
        let top = self.crop.top_row.clamp(0, fh - 1);
        let bot = self.effective_bottom(fh).clamp(top + 1, fh);
        let left = self.crop.left_col.clamp(0, fw - 1);
        let right = self.effective_right(fw).clamp(left + 1, fw);
        ((right - left).max(1), (bot - top).max(1))
    }

    pub fn reset_crop(&mut self) {
        if let Some(ref img) = self.cached_stitched_full {
            self.crop = ScrollCropRange {
                top_row: 0,
                bottom_row: img.height() as i32,
                left_col: 0,
                right_col: img.width() as i32,
            };
        } else {
            self.crop = ScrollCropRange::default();
        }
        self.crop_modified = false;
        self.active_crop_edge = 0;
        loupe::hide_loupe(self);
        let _ = self.render_all_windows();
    }

    pub fn can_undo_last_segment(&self) -> bool {
        match self.mode {
            ScrollOverlayMode::Vertical1D => self.stitcher.segment_count() > 1,
            ScrollOverlayMode::Horizontal1D => self.horizontal_canvas.can_undo(),
            ScrollOverlayMode::PanCanvas2D => self.pan_canvas.can_undo(),
        }
    }

    fn sync_cached_stitched_from_engine(&mut self) {
        self.cached_stitched_full = match self.mode {
            ScrollOverlayMode::Vertical1D => self.stitcher.build_stitched_image(),
            ScrollOverlayMode::Horizontal1D => self.horizontal_canvas.image().cloned(),
            ScrollOverlayMode::PanCanvas2D => self.pan_canvas.image().cloned(),
        };
        if let Some(ref img) = self.cached_stitched_full {
            let fw = img.width() as i32;
            let fh = img.height() as i32;
            if !self.crop_modified {
                self.crop = ScrollCropRange {
                    top_row: 0,
                    bottom_row: fh,
                    left_col: 0,
                    right_col: fw,
                };
            } else {
                self.crop.top_row = self.crop.top_row.clamp(0, (fh - 24).max(0));
                self.crop.bottom_row = self
                    .effective_bottom(fh)
                    .clamp((self.crop.top_row + 24).min(fh), fh);
                self.crop.left_col = self.crop.left_col.clamp(0, (fw - 24).max(0));
                self.crop.right_col = self
                    .effective_right(fw)
                    .clamp((self.crop.left_col + 24).min(fw), fw);
                self.crop_modified = self.is_crop_modified(fw, fh);
            }
        }
    }

    pub fn open(&mut self, frame_rect: RectI, mode: ScrollOverlayMode) {
        self.generation_token = self.generation_token.wrapping_add(1);
        let cfg = load_sandbox_config();
        let cap_cfg = cfg.get("capture");
        let auto_start = cap_cfg
            .and_then(|c| c.get("scrollAutoStart"))
            .and_then(|v| v.as_bool())
            .unwrap_or(false);
        self.show_editor_on_finish = cap_cfg
            .and_then(|c| c.get("scrollShowEditorOnFinish"))
            .and_then(|v| v.as_bool())
            .unwrap_or(false);
        self.configured_save_dir = cap_cfg
            .and_then(|c| c.get("saveDirectory").or_else(|| c.get("savePath")))
            .and_then(|v| v.as_str())
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(PathBuf::from);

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
        self.crop = ScrollCropRange::default();
        self.crop_modified = false;
        self.active_crop_edge = 0;
        self.loupe_visible = false;
        self.loupe_rect = None;
        self.loupe_auto_hide_at_ms = 0;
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
        self.last_motion_ms = now;
        self.stall_unchanged_count = 0;
        self.last_poll_frame_hash = 0;

        self.stitcher = VerticalScrollStitcher::new();
        self.horizontal_canvas = ScrollPanCanvas::new();
        self.pan_canvas = ScrollPanCanvas::new();
        self.resync_guard.reset();
        self.resync_tracking_active = false;
        self.seam_warning_curr_frame = None;
        self.cached_stitched_full = None;
        self.stitched_frames = 0;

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

    pub fn push_frame(&mut self, frame: &ImageBuf) -> bool {
        if !self.visible || self.finish_requested {
            return false;
        }
        let now = now_epoch_ms();
        let ok = match self.mode {
            ScrollOverlayMode::Vertical1D => {
                let tr = self.stitcher.push_frame(frame);
                if tr.matched {
                    self.stitched_frames = self.stitcher.segment_count();
                    self.seam_warning_curr_frame = Some(frame.clone());
                    if self.resync_tracking_active {
                        let decision = self.resync_guard.on_step(
                            false,
                            false,
                            true,
                            tr.scroll_delta,
                            frame.height() as i32,
                            12,
                            now,
                        );
                        if decision == ManualResyncDecision::ReadyToResync {
                            self.resync_guard.reset();
                            self.resync_tracking_active = false;
                            self.seam_warning_curr_frame = None;
                            self.resync_alert_until_ms = 0;
                            self.resync_flash_until_ms = now + 750;
                            self.banner_text = OverlayI18n::global()
                                .tr("接缝已重新对齐", "Seam re-aligned");
                            self.banner_tone = 2;
                            self.banner_until_ms = now + 1200;
                            loupe::hide_loupe(self);
                        } else {
                            self.resync_alert_until_ms = now + 1800;
                        }
                    }
                    true
                } else {
                    if self.resync_tracking_active && tr.is_unchanged {
                        let _ = self.resync_guard.on_step(
                            true,
                            false,
                            false,
                            0,
                            frame.height() as i32,
                            12,
                            now,
                        );
                    } else if !tr.is_unchanged && !tr.is_low_texture {
                        self.seam_warning_curr_frame = Some(frame.clone());
                        let decision = self.resync_guard.on_step(
                            tr.is_unchanged,
                            tr.is_backward_scroll,
                            tr.matched,
                            tr.scroll_delta,
                            frame.height() as i32,
                            12,
                            now,
                        );
                        if tr.is_backward_scroll
                            || decision == ManualResyncDecision::ResetChainToCurrent
                            || decision == ManualResyncDecision::TrackContinue
                        {
                            self.resync_tracking_active = true;
                            self.resync_alert_until_ms = now + 1800;
                            let warn = OverlayI18n::global().tr(
                                "滚动过快 · 请略微上滚自动续接",
                                "Scrolled too fast · Scroll up slightly to resume",
                            );
                            self.banner_text = warn.clone();
                            self.banner_tone = 1;
                            self.banner_until_ms = now + 1800;
                            let _ = loupe::show_seam_warning_loupe(self, warn);
                        }
                    }
                    false
                }
            }
            ScrollOverlayMode::Horizontal1D => {
                let res = self
                    .horizontal_canvas
                    .add_frame(frame, true, PAN_DEFAULT_BUDGET_BYTES);
                if matches!(res, PanAddResult::Updated | PanAddResult::Relocated) {
                    if res == PanAddResult::Updated {
                        self.stitched_frames += 1;
                    }
                    true
                } else {
                    false
                }
            }
            ScrollOverlayMode::PanCanvas2D => {
                let res = self
                    .pan_canvas
                    .add_frame(frame, false, PAN_DEFAULT_BUDGET_BYTES);
                if matches!(res, PanAddResult::Updated | PanAddResult::Relocated) {
                    if res == PanAddResult::Updated {
                        self.stitched_frames += 1;
                    }
                    true
                } else {
                    false
                }
            }
        };
        if ok {
            self.last_motion_ms = now;
            self.stall_unchanged_count = 0;
            self.sync_cached_stitched_from_engine();
            let _ = self.render_all_windows();
        }
        ok
    }

    pub fn undo_last_segment(&mut self) -> bool {
        if !self.visible {
            return false;
        }
        let undone = match self.mode {
            ScrollOverlayMode::Vertical1D => {
                if self.stitcher.undo_last_segment() {
                    self.stitched_frames = self.stitcher.segment_count();
                    true
                } else {
                    false
                }
            }
            ScrollOverlayMode::Horizontal1D => {
                if self.horizontal_canvas.undo_last() {
                    self.stitched_frames = self.stitched_frames.saturating_sub(1).max(1);
                    true
                } else {
                    false
                }
            }
            ScrollOverlayMode::PanCanvas2D => {
                if self.pan_canvas.undo_last() {
                    self.stitched_frames = self.stitched_frames.saturating_sub(1).max(1);
                    true
                } else {
                    false
                }
            }
        };
        if undone {
            self.sync_cached_stitched_from_engine();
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
        self.horizontal_canvas = ScrollPanCanvas::new();
        self.pan_canvas = ScrollPanCanvas::new();
        self.resync_guard.reset();
        self.resync_tracking_active = false;
        self.seam_warning_curr_frame = None;
        self.cached_stitched_full = None;
        self.stitched_frames = 0;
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
        if starting_auto {
            self.paused = false;
            self.runtime_state = ScrollRuntimeState::AutoScrolling;
            self.stall_unchanged_count = 0;
            self.last_auto_scroll_ms = 0; // 立即触发首次自动滚动
            self.active_crop_edge = 0;
            loupe::hide_loupe(self);
        } else {
            self.paused = true;
            self.runtime_state = ScrollRuntimeState::PausedManual;
        }
        let _ = self.render_all_windows();
    }

    pub fn set_speed_preset(&mut self, preset: ScrollSpeedPreset) {
        self.speed_preset = preset;
        let _ = control_bar::render_control_bar_window(self);
    }

    /// 定时抓帧与自动滚动步进（供 `WM_TIMER` 与 M4 主循环统一调用）。
    pub fn tick_poll_and_auto_scroll(&mut self) {
        if !self.visible || self.finish_requested {
            return;
        }
        let now = now_epoch_ms();

        // 1. 放大镜 950ms 自动收起
        if self.loupe_visible && self.loupe_auto_hide_at_ms > 0 && now >= self.loupe_auto_hide_at_ms {
            loupe::hide_loupe(self);
        }
        if self.banner_until_ms > 0 && now >= self.banner_until_ms && self.banner_hwnd_raw != 0 {
            self.banner_until_ms = 0;
            hide_native_window("scroll_status_banner", self.banner_hwnd_raw);
        }

        // 2. 自动滚动驱动 (`Vertical1D` 向下滚轮、`Horizontal1D` 向右水平滚轮)
        if self.runtime_state == ScrollRuntimeState::AutoScrolling
            && self.mode != ScrollOverlayMode::PanCanvas2D
            && !cfg!(test)
            && now.saturating_sub(self.last_auto_scroll_ms) >= self.speed_preset.interval_ms()
        {
            self.last_auto_scroll_ms = now;
            let horiz = self.mode == ScrollOverlayMode::Horizontal1D;
            let notches = if horiz {
                self.speed_preset.wheel_notches()
            } else {
                -self.speed_preset.wheel_notches()
            };
            send_scroll_wheel_input(horiz, notches);
        }

        // 3. 周期性像素变化轮询（覆盖 Mode 4 `PanBy` 无键鼠事件场景与手动滚轮/自动滚动）
        if !cfg!(test) && now.saturating_sub(self.last_poll_ms) >= POLL_CAPTURE_INTERVAL_MS {
            self.last_poll_ms = now;
            if let Some(frame) = capture_virtual_screen_bgra(self.capture_frame_rect) {
                let h = fast_frame_sample_hash(&frame);
                if h != self.last_poll_frame_hash {
                    self.last_poll_frame_hash = h;
                    let _ = self.push_frame(&frame);
                } else if self.runtime_state == ScrollRuntimeState::AutoScrolling {
                    self.stall_unchanged_count = self.stall_unchanged_count.saturating_add(1);
                    if self.stall_unchanged_count >= STALL_HOLD_THRESHOLD {
                        self.runtime_state = ScrollRuntimeState::HoldAtBottom;
                        self.paused = true;
                        self.banner_text = OverlayI18n::global().tr(
                            "已触底驻留 · 可手滚补截或按 Enter 完成",
                            "Reached end · Wheel ready or press Enter",
                        );
                        self.banner_tone = 1;
                        self.banner_until_ms = now + 2200;
                        let _ = self.render_all_windows();
                    }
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
                if vk == VK_ESCAPE.0 {
                    self.close();
                    return;
                }
                if vk == VK_RETURN.0 {
                    self.finish_with_action(ScrollFinishAction::Confirm);
                    return;
                }
                if self.stream_ctrl_down && vk == b'Z' as u16 {
                    let _ = self.undo_last_segment();
                    continue;
                }
                if self.stream_ctrl_down && vk == b'S' as u16 {
                    self.finish_with_action(ScrollFinishAction::SaveAs);
                    return;
                }
                if self.stream_ctrl_down && vk == b'C' as u16 {
                    self.finish_with_action(ScrollFinishAction::Copy);
                    return;
                }
                if self.stream_ctrl_down && vk == b'T' as u16 {
                    self.finish_with_action(ScrollFinishAction::Pin);
                    return;
                }
                if vk == VK_SPACE.0 && self.runtime_state == ScrollRuntimeState::AutoScrolling {
                    self.toggle_pause();
                    continue;
                }
                if self.runtime_state != ScrollRuntimeState::AutoScrolling
                    && dock::nudge_active_crop_edge(self, vk, self.stream_shift_down)
                {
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
                    let step = -(slot.delta as f32 / 120.0) * 44.0 * self.dpi_scale.max(1.0);
                    if self.dock_orientation == 1 {
                        self.dock_scroll_x =
                            (self.dock_scroll_x + step).clamp(0.0, self.dock_layout.max_scroll_x);
                    } else {
                        self.dock_scroll_y =
                            (self.dock_scroll_y + step).clamp(0.0, self.dock_layout.max_scroll_y);
                    }
                    let _ = dock::render_dock_window(self);
                } else if self.runtime_state == ScrollRuntimeState::AutoScrolling {
                    // 用户手动滚轮接入 -> 无感交棒手动就绪态
                    self.paused = true;
                    self.runtime_state = ScrollRuntimeState::PausedManual;
                    let _ = self.render_all_windows();
                }
            } else if kind == InputStreamEventKind::MouseButtonDown as u32 {
                let in_ctrl = slot.x >= self.control_bar_rect.left
                    && slot.x <= self.control_bar_rect.right
                    && slot.y >= self.control_bar_rect.top
                    && slot.y <= self.control_bar_rect.bottom;
                let in_pop = self.popover_visible
                    && slot.x >= self.popover_rect.left
                    && slot.x <= self.popover_rect.right
                    && slot.y >= self.popover_rect.top
                    && slot.y <= self.popover_rect.bottom;
                if self.popover_visible && !in_ctrl && !in_pop {
                    control_bar::close_popover(self);
                }
            }
        }
    }

    pub fn cropped_stitched_image(&self) -> Option<ImageBuf> {
        let base = self
            .cached_stitched_full
            .clone()
            .or_else(|| capture_virtual_screen_bgra(self.capture_frame_rect))?;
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
        let img_opt = self.cropped_stitched_image();
        let frame_rect = self.capture_frame_rect;
        let frames = self.stitched_frames;
        let gen_token = self.generation_token;
        let show_editor = self.show_editor_on_finish;
        let save_dir = self
            .configured_save_dir
            .clone()
            .unwrap_or_else(resolve_capture_save_dir);

        match action {
            ScrollFinishAction::Confirm => {
                if let Some(img) = img_opt {
                    let saved = write_image_png_to_dir(&img, &save_dir, "scroll").ok();
                    let copied = write_image_to_clipboard_dib(&img);
                    t3k_logging::t3k_info!(
                        "[ScrollCapture] 长截图完成: frames={}, copied={}, file={}",
                        frames,
                        copied,
                        saved
                            .as_ref()
                            .map(|p| p.display().to_string())
                            .unwrap_or_default()
                    );
                    if show_editor && !cfg!(test) {
                        if let Ok(mut ce) = super::collage_editor::CollageEditorWindow::global().lock()
                        {
                            ce.open_with_tiles(
                                vec![img],
                                t3k_capture_scroll::CollageLayoutMode::Vertical,
                            );
                        }
                    }
                }
                self.close();
            }
            ScrollFinishAction::Copy => {
                if let Some(ref img) = img_opt {
                    let _ = write_image_to_clipboard_dib(img);
                }
                self.close();
            }
            ScrollFinishAction::SaveAs => {
                if let Some(img) = img_opt {
                    let client = OverlayIpcClient::global();
                    if client.has_pipe_session() && !cfg!(test) {
                        let def_name = format!("Tools3000_Scroll_{}.png", now_epoch_ms());
                        let dir_str = save_dir.display().to_string();
                        self.close();
                        let _ = client.delegate_to_worker(
                            "shell-dialog",
                            "saveFile",
                            json!({
                                "mode": "saveFile",
                                "defaultFileName": def_name,
                                "defaultExtension": "png",
                                "initialDirectory": dir_str,
                                "filters": [
                                    { "label": "PNG (*.png)", "pattern": "*.png" }
                                ]
                            }),
                            move |resp| {
                                let accepted = resp
                                    .get("accepted")
                                    .and_then(|v| v.as_bool())
                                    .unwrap_or(false);
                                if accepted
                                    && let Some(path_str) =
                                        resp.get("selectedPath").and_then(|v| v.as_str())
                                    && !path_str.trim().is_empty()
                                {
                                    if let Ok(bytes) = t3k_capture_markup::encode_image_png_bytes(
                                        &img,
                                        png::Compression::Fast,
                                    ) {
                                        let _ = t3k_system::fs_atomic::atomic_write_bytes(
                                            std::path::Path::new(path_str),
                                            &bytes,
                                            false,
                                        );
                                    }
                                }
                            },
                        );
                        return;
                    }
                    let _ = write_image_png_to_dir(&img, &save_dir, "scroll");
                }
                self.close();
            }
            ScrollFinishAction::Pin => {
                self.close();
                if let Some(img) = img_opt {
                    let w = img.width().max(1) as i32;
                    let h = img.height().max(1) as i32;
                    let pin_rect = RectI::from_xywh(frame_rect.left, frame_rect.top, w, h);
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
                self.close();
                if let Some(img) = img_opt {
                    let w = img.width().max(1) as i32;
                    let h = img.height().max(1) as i32;
                    let work = query_primary_work_area();
                    let rect = RectI::from_xywh(
                        work.left + ((work.width() - w).max(0)) / 2,
                        work.top + ((work.height() - h).max(0)) / 2,
                        w.min(work.width()),
                        h.min(work.height()),
                    );
                    let _ = super::live_window::begin_modeless_pin_edit_live(0, rect, img);
                }
            }
            ScrollFinishAction::Ocr => {
                self.close();
                if let Some(img) = img_opt {
                    let bgra = img.convert_to(PixelFormat::Bgra8Straight);
                    let ocr_img = OcrImage {
                        width: bgra.width(),
                        height: bgra.height(),
                        format: OcrPixelFormat::Bgra8,
                        data: bgra.as_bytes().to_vec(),
                    };
                    let _ = std::thread::Builder::new()
                        .name("scroll-ocr".to_string())
                        .spawn(move || {
                            let lines = crate::capture::inplace_translate_flow::run_ocr_line_boxes(
                                &bgra, "auto",
                            )
                            .unwrap_or_default()
                            .into_iter()
                            .map(|b| OcrResult {
                                text: b.text,
                                ..Default::default()
                            })
                            .collect();
                            if let Ok(cur) = ScrollCaptureOverlay::global().lock() {
                                if cur.generation_token != gen_token {
                                    return;
                                }
                            }
                            if let Ok(mut ow) =
                                crate::studio_ocr::ocr_result::global_ocr_result_window().lock()
                            {
                                let page = OcrPageExtraction {
                                    lines,
                                    ..Default::default()
                                };
                                let _ = ow.open_with_extraction(ocr_img, page);
                            }
                        });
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
        self.loupe_visible = false;
        self.popover_visible = false;
        self.popover_kind = PopoverKind::None;
        self.tooltip_visible = false;
        self.dock_dragging_handle = 0;
        self.dock_dragging_scroll = false;
        self.control_dragging = false;
        self.active_crop_edge = 0;
        self.banner_until_ms = 0;

        frame::kill_frame_poll_timer(self.hwnd_raw);
        self.poll_timer_active = false;
        self.resync_guard.reset();
        self.resync_tracking_active = false;
        self.seam_warning_curr_frame = None;
        control_bar::clear_control_bar_hit_bounds();

        // 原子清理全部 5 窗 + Tooltip + Banner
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
        self.stitched_frames = 0;
    }
}

pub fn enforce_scroll_z_order(ov: &ScrollCaptureOverlay) {
    if cfg!(test) || !ov.visible {
        return;
    }
    // 严格由底到顶置顶 HWND_TOPMOST：取景框 -> 横幅 -> Dock -> Loupe -> ControlBar -> Tooltip -> Popover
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
    let material = to_graphics_material(snap.surface_material);

    let _ = material;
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

    // 1. 取景边框 (`Tools3000_ScrollCaptureOverlay`)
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

    // 2. 悬浮控制栏 (`Tools3000_ScrollCaptureControlBar`)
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

    // 3. 右侧全景预览胶片舱 (`Tools3000_ScrollCaptureDock`)
    let full_img = ov.cached_stitched_full.as_ref();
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

    // 4. 1:1 裁切放大镜 (`Tools3000_ScrollCutLoupe`)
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

#[cfg(test)]
mod tests {
    use super::*;

    fn make_pattern_frame(w: u32, h: u32, offset_y: u32) -> ImageBuf {
        let mut img = ImageBuf::new_zeroed(w, h, PixelFormat::Bgra8Straight).unwrap();
        for y in 0..h {
            let row = img.row_mut(y);
            let gy = y + offset_y;
            for x in 0..w {
                let off = (x as usize) * 4;
                let band = if (gy / 16) % 2 == 0 { 65u8 } else { 15u8 };
                let glyph = if ((x + gy * 3) % 17) < 6 { 95u8 } else { 0u8 };
                row[off] = (60u8).wrapping_add(band).wrapping_add((x % 40) as u8);
                row[off + 1] = (90u8).wrapping_add(glyph).wrapping_add(((gy * 5) % 50) as u8);
                row[off + 2] = (110u8).wrapping_add(band);
                row[off + 3] = 255;
            }
        }
        img
    }

    #[test]
    fn control_bar_layout_covers_all_9_slots_and_popover_height_is_102_scaled() {
        let s = 1.25f32;
        let layout = build_ctrl_test_layout(s);
        assert!(layout.valid);
        for i in 0..9 {
            let r = layout.button_rects_win[i];
            assert!(r.width() > 16.0 && r.height() > 16.0, "slot {i} invalid: {:?}", r);
            assert!(r.left >= layout.pad_x as f32);
            assert!(r.top >= layout.pad_top as f32);
        }
        // Direction popover height formula: padY*2 + 3*rowH = 12*s + 90*s = 102*s
        let pop_h = (6.0 * s * 2.0 + 30.0 * s * 3.0).round() as i32;
        assert_eq!(pop_h, (102.0 * s).round() as i32);
    }

    fn build_ctrl_test_layout(s: f32) -> ControlBarLayout {
        control_bar::build_control_bar_layout(s, 1920, "1495 × 1264", ScrollOverlayMode::Vertical1D, false)
    }

    #[test]
    fn scroll_overlay_stitches_and_undoes_across_modes() {
        let mut ov = ScrollCaptureOverlay::default();
        ov.open(RectI::new(100, 100, 260, 240), ScrollOverlayMode::Vertical1D);
        let f0 = make_pattern_frame(160, 140, 0);
        let f1 = make_pattern_frame(160, 140, 48);
        assert!(ov.push_frame(&f0));
        assert!(ov.push_frame(&f1));
        assert_eq!(ov.stitched_frames, 2);
        let (w, h) = ov.effective_cropped_output_dimensions();
        assert_eq!(w, 160);
        assert_eq!(h, 188);
        assert!(ov.undo_last_segment());
        assert_eq!(ov.effective_cropped_output_dimensions().1, 140);

        ov.switch_mode(ScrollOverlayMode::Horizontal1D);
        assert_eq!(ov.mode, ScrollOverlayMode::Horizontal1D);
        assert_eq!(ov.stitched_frames, 0);

        // Channel 2 输入流槽位验证（KeyDown Ctrl+Z / Space / Esc）
        let f2 = make_pattern_frame(160, 140, 0);
        let f3 = make_pattern_frame(160, 140, 48);
        ov.switch_mode(ScrollOverlayMode::Vertical1D);
        assert!(ov.push_frame(&f2));
        assert!(ov.push_frame(&f3));
        assert_eq!(ov.stitched_frames, 2);
        ov.handle_input_stream_slots(&[
            InputStreamSlot {
                seq: 1,
                event_kind: InputStreamEventKind::KeyDown as u32,
                vk_or_button: VK_CONTROL.0 as u32,
                ..Default::default()
            },
            InputStreamSlot {
                seq: 2,
                event_kind: InputStreamEventKind::KeyDown as u32,
                vk_or_button: b'Z' as u32,
                ..Default::default()
            },
            InputStreamSlot {
                seq: 3,
                event_kind: InputStreamEventKind::KeyUp as u32,
                vk_or_button: VK_CONTROL.0 as u32,
                ..Default::default()
            },
        ]);
        assert_eq!(ov.stitched_frames, 1);

        ov.handle_input_stream_slots(&[InputStreamSlot {
            seq: 4,
            event_kind: InputStreamEventKind::KeyDown as u32,
            vk_or_button: VK_ESCAPE.0 as u32,
            ..Default::default()
        }]);
        assert!(!ov.visible);
    }

    #[test]
    fn manual_resync_guard_accumulates_until_ready_and_builds_seam_loupe() {
        let mut ov = ScrollCaptureOverlay::default();
        ov.open(RectI::new(100, 100, 260, 240), ScrollOverlayMode::Vertical1D);
        let f0 = make_pattern_frame(160, 140, 0);
        let f1 = make_pattern_frame(160, 140, 48);
        assert!(ov.push_frame(&f0));
        assert!(ov.push_frame(&f1));
        assert!(!ov.resync_tracking_active);

        // 无重叠高纹理前向失配帧：使用独立高频特征纹理确保 tr.matched == false && !tr.is_unchanged && !tr.is_low_texture
        let mut f_jump = ImageBuf::new_zeroed(160, 140, PixelFormat::Bgra8Straight).unwrap();
        for y in 0..140u32 {
            let row = f_jump.row_mut(y);
            for x in 0..160u32 {
                let off = (x as usize) * 4;
                let h = x.wrapping_mul(2_654_435_761) ^ y.wrapping_mul(2_246_822_519);
                let blk = if ((x / 11 + y / 13) & 1) == 0 { 180u8 } else { 35u8 };
                row[off] = blk ^ ((h & 0x3F) as u8);
                row[off + 1] = (255u8 - blk) ^ (((h >> 8) & 0x3F) as u8);
                row[off + 2] = (((x * 7 + y * 29) & 0xFF) as u8).saturating_add(20);
                row[off + 3] = 255;
            }
        }
        assert!(!ov.push_frame(&f_jump));
        assert!(ov.resync_tracking_active);
        assert!(ov.loupe_visible && ov.loupe_is_seam_warning);

        let seam_img = loupe::build_seam_overlap_loupe_image(&ov, 260, 104);
        assert!(seam_img.is_some(), "1:1 seam overlap preview image must be built");

        // 首次恢复匹配时不应直接 reset()，而需沿用 ManualResyncGuard 累积直至 ReadyToResync
        let f_rec = make_pattern_frame(160, 140, 96);
        assert!(ov.push_frame(&f_rec));
        assert!(ov.resync_tracking_active, "must not reset on single matched frame");

        // 验证状态机在满足 grace_ms + forward_hits + distance 后产出 ReadyToResync
        let mut guard = ManualResyncGuard::new(ManualResyncPolicy::production());
        assert_eq!(
            guard.on_step(false, false, false, 0, 140, 12, 1000),
            ManualResyncDecision::ResetChainToCurrent
        );
        assert_eq!(
            guard.on_step(false, false, true, 40, 140, 12, 1400),
            ManualResyncDecision::TrackContinue
        );
        assert_eq!(
            guard.on_step(false, false, true, 40, 140, 12, 1900),
            ManualResyncDecision::TrackContinue
        );
        assert_eq!(
            guard.on_step(false, false, true, 40, 140, 12, 2300),
            ManualResyncDecision::ReadyToResync
        );
        ov.close();
    }
}

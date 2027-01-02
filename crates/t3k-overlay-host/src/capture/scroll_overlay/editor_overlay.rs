//! `scroll_overlay/editor_overlay` — 长图精修编辑工作台 (`Tools3000_ScrollCaptureEditorOverlay`)。
//!
//! 1:1 对照 `main:src/capture/ScrollCaptureEditorOverlay.{h,cpp}`：
//! - 超长图按 `4096px` 瓦片切片绘制，杜绝 Direct2D 最大纹理尺寸溢出；
//! - 独立滚轮卷动、`Ctrl+滚轮` 缩放与拖拽平移视口；
//! - 顶部速跳栏（顶 / 中 / 底 / 1:1 / 适应）+ 右侧 Minimap 全景缩略导航与无损上下/左右裁切标尺；
//! - 导出 / 复制 / 贴图 / 二次标注 / OCR 全闭环交付。

use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
use std::ffi::c_void;
use std::mem::size_of;
use std::path::PathBuf;
use std::sync::{Mutex, OnceLock};

use serde_json::json;
use t3k_graphics::{
    ColorF, FloatingOverlayStyle, ImageBuf, PixelFormat, RectF, RectI, ThemePalette,
    draw_glass_panel,
};
use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, POINT, RECT, WPARAM};
use windows::Win32::Graphics::Direct2D::{
    D2D1_ANTIALIAS_MODE_PER_PRIMITIVE, D2D1_ROUNDED_RECT, ID2D1RenderTarget, ID2D1SolidColorBrush,
};
use windows::Win32::Graphics::Gdi::{
    BeginPaint, EndPaint, GetMonitorInfoW, InvalidateRect, MONITOR_DEFAULTTONEAREST, MONITORINFO,
    MonitorFromRect, MonitorFromWindow, PAINTSTRUCT, ScreenToClient,
};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::Threading::GetCurrentThreadId;
use windows::Win32::UI::Controls::WM_MOUSELEAVE;
use windows::Win32::UI::Input::Ime::{HIMC, ImmAssociateContextEx};
use windows::Win32::UI::Input::KeyboardAndMouse::{
    GetKeyState, ReleaseCapture, SetCapture, TME_LEAVE, TRACKMOUSEEVENT, TrackMouseEvent,
    VK_CONTROL, VK_ESCAPE, VK_RETURN,
};
use windows::Win32::UI::WindowsAndMessaging::{
    CS_DBLCLKS, CreateWindowExW, DefWindowProcW, DestroyWindow, GetCursorPos, GetWindowRect,
    GetWindowThreadProcessId, HTBOTTOM, HTBOTTOMLEFT, HTBOTTOMRIGHT, HTCAPTION, HTCLIENT, HTLEFT,
    HTRIGHT, HTTOP, HTTOPLEFT, HTTOPRIGHT, IDC_ARROW, IDC_HAND, IDC_SIZEALL, IDC_SIZENS,
    IDC_SIZEWE, IsWindow, IsZoomed, LoadCursorW, MINMAXINFO, MNC_CLOSE, NCCALCSIZE_PARAMS,
    RegisterClassExW, SC_CONTEXTHELP, SC_KEYMENU, SW_HIDE, SW_MAXIMIZE, SW_MINIMIZE, SW_RESTORE,
    SW_SHOWNORMAL, SWP_FRAMECHANGED, SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOSIZE, SWP_NOZORDER,
    SetCursor, SetForegroundWindow, SetWindowPos, SetWindowTextW, ShowWindow, WM_CAPTURECHANGED,
    WM_CLOSE, WM_DESTROY, WM_DPICHANGED, WM_DWMCOMPOSITIONCHANGED, WM_ERASEBKGND,
    WM_GETMINMAXINFO, WM_HELP, WM_KEYDOWN, WM_LBUTTONDBLCLK, WM_LBUTTONDOWN, WM_LBUTTONUP,
    WM_MENUCHAR, WM_MOUSEMOVE, WM_MOUSEWHEEL, WM_NCACTIVATE, WM_NCCALCSIZE, WM_NCHITTEST,
    WM_NCPAINT, WM_PAINT, WM_SETCURSOR, WM_SETTINGCHANGE, WM_SIZE, WM_SYSCOMMAND, WM_THEMECHANGED,
    WM_TIMER, WNDCLASSEXW, WS_CLIPCHILDREN, WS_EX_APPWINDOW, WS_OVERLAPPEDWINDOW,
};
use windows::core::PCWSTR;
use windows_numerics::Vector2;

use crate::capture::collage_editor::export::{
    CaptureExportConfig, compute_centered_markup_rect, emit_overlay_completion_toast,
    encode_image_for_path_with_quality, filter_index_for_format, format_capture_export_filename,
    normalize_capture_format, notify_clipboard_image_copied_if_png,
    query_work_area_for_hwnd_or_rect, resolve_save_path_with_extension, save_dialog_filters_json,
    save_image_with_export_config,
};
use crate::ipc_client::OverlayIpcClient;
use crate::native_win::{
    TextDrawOptions, color_to_d2d, compute_effective_ui_scale, compute_effective_ui_scale_for_point,
    crop_image_buf, draw_themed_text_d2d, draw_themed_text_with_options_d2d, now_epoch_ms,
    to_wide_null, with_overlay_gfx, write_image_to_clipboard_dib,
};
use crate::overlay_i18n::OverlayI18n;
use crate::render::bitmap_cache::D2dBitmapCache;
use crate::render::d2d::{HwndRenderSurface, SharedGraphics, TextAlign, TextParaAlign, TextWeight, rect_f, rounded_rect};
use crate::render::frame_pacer::{
    DEFAULT_MAX_MOUSEMOVE_COALESCE, InteractiveFramePacer, coalesce_pending_mouse_moves,
    with_dcomp_noredir_if_preferred,
};
use crate::surface_host::{mark_window_hidden, mark_window_visible};
use crate::theme_sync::{
    DwmBackdropCache, OverlayThemeHub, apply_overlay_rounded_corners, handle_overlay_nc_message,
    to_graphics_material,
};

use super::ScrollCropRange;

pub const CLASS_SCROLL_EDITOR_OVERLAY: &str = "Tools3000_ScrollCaptureEditorOverlay";
pub const MIN_CROP_DIMENSION_PX: i32 = 24;
pub const MAX_TILE_HEIGHT_PX: u32 = 4096;
const DEFAULT_EDITOR_W_DIP: i32 = 1060;
const DEFAULT_EDITOR_H_DIP: i32 = 760;
const MIN_EDITOR_W_DIP: i32 = 680;
const MIN_EDITOR_H_DIP: i32 = 480;
const TIMER_EDITOR_PACING_TAIL: usize = 2001;

thread_local! {
    static SCROLL_EDITOR_CLASS_REG: RefCell<HashSet<String>> = RefCell::new(HashSet::new());
    static SCROLL_EDITOR_SURFACES: RefCell<HashMap<isize, HwndRenderSurface>> = RefCell::new(HashMap::new());
    static SCROLL_EDITOR_BITMAP_CACHE: RefCell<D2dBitmapCache> = RefCell::new(D2dBitmapCache::default());
    static SCROLL_EDITOR_PACER: RefCell<InteractiveFramePacer> = RefCell::new(InteractiveFramePacer::new());
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct EditorButtonsCacheKey {
    w_bits: u32,
    h_bits: u32,
    dpi_bits: u32,
    maximized: bool,
    fit_mode: bool,
    zoom_is_100: bool,
    crop_modified: bool,
    lang: t3k_i18n::UiLanguage,
}

pub(crate) fn release_scroll_editor_bitmap_cache() {
    SCROLL_EDITOR_BITMAP_CACHE.with(|c| c.borrow_mut().clear());
}

/// 供单元测试与运行期共享的长图精修工作台几何布局快照（1:1 对齐 `main:ScrollEditorLayoutMetrics`）。
#[derive(Debug, Clone, Copy, Default)]
pub struct ScrollEditorLayoutMetrics {
    pub stage_rect: RectF,
    pub minimap_panel_rect: RectF,
    pub minimap_image_rect: RectF,
    pub top_header_rect: RectF,
    pub bottom_bar_rect: RectF,
}

/// 夹取并规范化无损裁切区间，保障顶底/左右不交叉且保留最小有效尺寸（1:1 对齐 `main`）。
pub fn clamp_scroll_crop_range(
    mut candidate: ScrollCropRange,
    image_width: i32,
    image_height: i32,
    min_keep_px: i32,
    anchor_edge: u8,
) -> ScrollCropRange {
    if image_width <= 0 || image_height <= 0 {
        return ScrollCropRange::default();
    }
    let eff_min_w = min_keep_px.clamp(1, image_width);
    let eff_min_h = min_keep_px.clamp(1, image_height);

    candidate.left_col = candidate.left_col.clamp(0, image_width);
    candidate.right_col = candidate.right_col.clamp(0, image_width);
    candidate.top_row = candidate.top_row.clamp(0, image_height);
    candidate.bottom_row = candidate.bottom_row.clamp(0, image_height);

    if candidate.bottom_row - candidate.top_row < eff_min_h {
        match anchor_edge {
            1 => {
                candidate.top_row = (candidate.bottom_row - eff_min_h).max(0);
                candidate.bottom_row = (candidate.top_row + eff_min_h).min(image_height);
            }
            2 => {
                candidate.bottom_row = (candidate.top_row + eff_min_h).min(image_height);
                candidate.top_row = (candidate.bottom_row - eff_min_h).max(0);
            }
            _ => {
                let mid = (candidate.top_row + candidate.bottom_row) / 2;
                candidate.top_row = (mid - eff_min_h / 2).clamp(0, image_height - eff_min_h);
                candidate.bottom_row = candidate.top_row + eff_min_h;
            }
        }
    }

    if candidate.right_col - candidate.left_col < eff_min_w {
        match anchor_edge {
            3 => {
                candidate.left_col = (candidate.right_col - eff_min_w).max(0);
                candidate.right_col = (candidate.left_col + eff_min_w).min(image_width);
            }
            4 => {
                candidate.right_col = (candidate.left_col + eff_min_w).min(image_width);
                candidate.left_col = (candidate.right_col - eff_min_w).max(0);
            }
            _ => {
                let mid = (candidate.left_col + candidate.right_col) / 2;
                candidate.left_col = (mid - eff_min_w / 2).clamp(0, image_width - eff_min_w);
                candidate.right_col = candidate.left_col + eff_min_w;
            }
        }
    }
    candidate
}

/// 计算主高清视口、右侧 Minimap 缩略导航舱及顶底工具栏布局（1:1 对齐 `main:computeEditorLayout`）。
pub fn compute_editor_layout(
    client_width: f32,
    client_height: f32,
    image_width: i32,
    image_height: i32,
    dpi_scale: f32,
) -> ScrollEditorLayoutMetrics {
    let s = dpi_scale.max(1.0);
    let cw = client_width.max(320.0);
    let ch = client_height.max(240.0);

    let header_h = 44.0 * s;
    let top_header_rect = RectF::new(0.0, 0.0, cw, header_h);

    let bottom_h = 52.0 * s;
    let bottom_bar_rect = RectF::new(0.0, (ch - bottom_h).max(header_h + 64.0 * s), cw, ch);

    let stage_top = top_header_rect.bottom + 8.0 * s;
    let stage_bottom = (bottom_bar_rect.top - 8.0 * s).max(stage_top + 60.0 * s);

    let mini_margin_r = 14.0 * s;
    let mini_panel_w = (cw * 0.13).clamp(96.0 * s, 152.0 * s);
    let mini_panel_left = (cw * 0.65).max(cw - mini_margin_r - mini_panel_w);
    let minimap_panel_rect = RectF::new(
        mini_panel_left,
        stage_top + 4.0 * s,
        cw - mini_margin_r,
        stage_bottom - 4.0 * s,
    );

    let stage_rect = RectF::new(
        16.0 * s,
        stage_top,
        (minimap_panel_rect.left - 14.0 * s).max(120.0 * s),
        stage_bottom,
    );

    let pad_x = 10.0 * s;
    let pad_y = 14.0 * s;
    let avail_w = (minimap_panel_rect.width() - pad_x * 2.0).max(16.0 * s);
    let avail_h = (minimap_panel_rect.height() - pad_y * 2.0).max(32.0 * s);

    let (draw_w, draw_h) = if image_width > 0 && image_height > 0 {
        let aspect = (image_width as f32) / (image_height as f32);
        if avail_h * aspect <= avail_w {
            (
                (avail_h * aspect).clamp(avail_w.min(24.0 * s), avail_w),
                avail_h,
            )
        } else {
            (
                avail_w,
                (avail_w / aspect).clamp(avail_h.min(32.0 * s), avail_h),
            )
        }
    } else {
        (avail_w, avail_h)
    };
    let mini_cx = (minimap_panel_rect.left + minimap_panel_rect.right) * 0.5;
    let mini_cy = (minimap_panel_rect.top + minimap_panel_rect.bottom) * 0.5;
    let minimap_image_rect = RectF::new(
        mini_cx - draw_w * 0.5,
        mini_cy - draw_h * 0.5,
        mini_cx + draw_w * 0.5,
        mini_cy + draw_h * 0.5,
    );

    ScrollEditorLayoutMetrics {
        stage_rect,
        minimap_panel_rect,
        minimap_image_rect,
        top_header_rect,
        bottom_bar_rect,
    }
}

/// 右侧 Minimap 纵坐标 -> 原图行号精确映射。
pub fn map_minimap_y_to_image_row(
    minimap_y: f32,
    minimap_image_rect: RectF,
    image_height: i32,
) -> i32 {
    if image_height <= 0 {
        return 0;
    }
    let h = minimap_image_rect.height();
    if h <= 0.5 {
        return 0;
    }
    let ratio = ((minimap_y - minimap_image_rect.top) / h).clamp(0.0, 1.0);
    (ratio * (image_height as f32)).round().clamp(0.0, image_height as f32) as i32
}

/// 原图行号 -> 右侧 Minimap 纵坐标精确映射。
pub fn map_image_row_to_minimap_y(
    image_row: i32,
    minimap_image_rect: RectF,
    image_height: i32,
) -> f32 {
    if image_height <= 0 {
        return minimap_image_rect.top;
    }
    let ratio = ((image_row as f32) / (image_height as f32)).clamp(0.0, 1.0);
    minimap_image_rect.top + ratio * minimap_image_rect.height()
}

/// 将超长图按 `max_tile_h`（默认 `4096px`）切分为 `(y_start, slice_height)` 瓦片列表。
pub fn compute_tile_slices(image_height: u32, max_tile_h: u32) -> Vec<(u32, u32)> {
    let step = max_tile_h.max(1);
    let mut out = Vec::new();
    let mut y = 0u32;
    while y < image_height {
        let h = (image_height - y).min(step);
        out.push((y, h));
        y += h;
    }
    out
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EditorBtnId {
    WinMin,
    WinMax,
    WinClose,
    JumpTop,
    JumpMid,
    JumpBottom,
    Zoom100,
    ZoomFit,
    ResetCrop,
    Annotate,
    Ocr,
    Pin,
    SaveAs,
    Copy,
    Confirm,
}

#[derive(Debug, Clone)]
struct EditorButton {
    id: EditorBtnId,
    rect: RectF,
    label: String,
    primary: bool,
    outline: bool,
    enabled: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
enum EditorDragKind {
    #[default]
    None,
    PanStage,
    MinimapScrub,
    CropEdge(u8), // 1=top, 2=bottom, 3=left, 4=right (stage or minimap)
}

pub struct ScrollCaptureEditorWindow {
    pub hwnd_raw: usize,
    pub visible: bool,
    pub window_rect: RectI,
    pub dpi_scale: f32,
    pub maximized: bool,
    pub source_image: Option<ImageBuf>,
    pub tile_slices: Vec<(u32, ImageBuf)>,
    pub minimap_thumb: Option<ImageBuf>,
    pub frame_count: usize,
    pub crop: ScrollCropRange,
    pub zoom: f32,
    pub fit_mode: bool,
    pub scroll_x: f32,
    pub scroll_y: f32,
    pub save_dir: Option<PathBuf>,
    pub hover_btn: Option<EditorBtnId>,
    pub pressed_btn: Option<EditorBtnId>,
    drag_kind: EditorDragKind,
    drag_in_minimap: bool,
    drag_start_x: f32,
    drag_start_y: f32,
    drag_orig_scroll_x: f32,
    drag_orig_scroll_y: f32,
    pub toast_text: String,
    pub toast_until_ms: u64,
    pub generation_token: u64,
    cached_buttons: Option<(EditorButtonsCacheKey, Vec<EditorButton>)>,
}

impl Default for ScrollCaptureEditorWindow {
    fn default() -> Self {
        Self {
            hwnd_raw: 0,
            visible: false,
            window_rect: RectI::new(120, 70, 1180, 830),
            dpi_scale: 1.0,
            maximized: false,
            source_image: None,
            tile_slices: Vec::new(),
            minimap_thumb: None,
            frame_count: 0,
            crop: ScrollCropRange::default(),
            zoom: 1.0,
            fit_mode: true,
            scroll_x: 0.0,
            scroll_y: 0.0,
            save_dir: None,
            hover_btn: None,
            pressed_btn: None,
            drag_kind: EditorDragKind::None,
            drag_in_minimap: false,
            drag_start_x: 0.0,
            drag_start_y: 0.0,
            drag_orig_scroll_x: 0.0,
            drag_orig_scroll_y: 0.0,
            toast_text: String::new(),
            toast_until_ms: 0,
            generation_token: 0,
            cached_buttons: None,
        }
    }
}

impl ScrollCaptureEditorWindow {
    pub fn global() -> &'static Mutex<Self> {
        static INST: OnceLock<Mutex<ScrollCaptureEditorWindow>> = OnceLock::new();
        INST.get_or_init(|| Mutex::new(ScrollCaptureEditorWindow::default()))
    }

    /// 打开长图精修编辑工作台（传入完整未裁切原图 + 当前无损裁切区间 + 目标显示器参考框）。
    pub fn open(
        &mut self,
        full_image: ImageBuf,
        initial_crop: ScrollCropRange,
        frame_count: usize,
        anchor_rect: RectI,
        save_dir: Option<PathBuf>,
    ) {
        self.generation_token = self.generation_token.wrapping_add(1);
        let bgra = full_image.convert_to(PixelFormat::Bgra8Straight).to_tight();
        let fw = bgra.width() as i32;
        let fh = bgra.height() as i32;
        if fw <= 0 || fh <= 0 {
            return;
        }

        let norm_crop = if initial_crop.bottom_row <= initial_crop.top_row
            || initial_crop.right_col <= initial_crop.left_col
        {
            ScrollCropRange {
                top_row: 0,
                bottom_row: fh,
                left_col: 0,
                right_col: fw,
            }
        } else {
            clamp_scroll_crop_range(initial_crop, fw, fh, MIN_CROP_DIMENSION_PX, 0)
        };

        // 切分 <= 4096px 瓦片切片
        let mut tiles = Vec::new();
        for (y0, slice_h) in compute_tile_slices(bgra.height(), MAX_TILE_HEIGHT_PX) {
            if let Some(sub) = crop_image_buf(
                &bgra,
                RectI::from_xywh(0, y0 as i32, bgra.width() as i32, slice_h as i32),
            ) {
                tiles.push((y0, sub));
            }
        }

        // 生成 Minimap 缩略图
        let thumb_w = bgra.width().clamp(24, 180);
        let thumb_h = (((bgra.height() as f64) * (thumb_w as f64) / (bgra.width().max(1) as f64))
            .round() as u32)
            .clamp(24, 1400);
        let thumb = t3k_capture_scroll::resize_image_high_quality(&bgra, thumb_w, thumb_h);

        self.source_image = Some(bgra);
        self.tile_slices = tiles;
        self.minimap_thumb = thumb;
        self.frame_count = frame_count.max(1);
        self.crop = norm_crop;
        self.save_dir = save_dir;
        self.fit_mode = true;
        self.zoom = 1.0;
        self.scroll_x = 0.0;
        self.scroll_y = 0.0;
        self.hover_btn = None;
        self.pressed_btn = None;
        self.drag_kind = EditorDragKind::None;
        self.visible = true;

        let work = query_work_area_for_hwnd_or_rect(0, anchor_rect);
        let s = if cfg!(test) {
            1.0
        } else {
            compute_effective_ui_scale_for_point((
                (work.left + work.right) / 2,
                (work.top + work.bottom) / 2,
            ))
            .clamp(1.0, 4.0)
        };
        let ww = ((DEFAULT_EDITOR_W_DIP as f32 * s).round() as i32).min((work.width() - 32).max(400));
        let wh = ((DEFAULT_EDITOR_H_DIP as f32 * s).round() as i32).min((work.height() - 32).max(320));
        let wx = work.left + ((work.width() - ww).max(0)) / 2;
        let wy = work.top + ((work.height() - wh).max(0)) / 2;
        self.window_rect = RectI::from_xywh(wx, wy, ww, wh);
        self.dpi_scale = s;
        self.recompute_fit_zoom();

        if !cfg!(test) {
            let _ = self.render_window();
        }
    }

    pub fn is_crop_modified(&self) -> bool {
        let Some(ref img) = self.source_image else {
            return false;
        };
        let fw = img.width() as i32;
        let fh = img.height() as i32;
        self.crop.top_row > 0
            || self.crop.left_col > 0
            || self.crop.bottom_row < fh
            || self.crop.right_col < fw
    }

    pub fn cropped_image(&self) -> Option<ImageBuf> {
        let img = self.source_image.as_ref()?;
        let fw = img.width() as i32;
        let fh = img.height() as i32;
        let c = clamp_scroll_crop_range(self.crop, fw, fh, 1, 0);
        if c.top_row == 0 && c.bottom_row == fh && c.left_col == 0 && c.right_col == fw {
            Some(img.clone())
        } else {
            crop_image_buf(img, RectI::new(c.left_col, c.top_row, c.right_col, c.bottom_row))
        }
    }

    pub fn recompute_fit_zoom(&mut self) {
        let Some(ref img) = self.source_image else {
            return;
        };
        let lay = compute_editor_layout(
            self.window_rect.width().max(320) as f32,
            self.window_rect.height().max(240) as f32,
            img.width() as i32,
            img.height() as i32,
            self.dpi_scale,
        );
        let pad = 24.0 * self.dpi_scale.max(1.0);
        let avail_w = (lay.stage_rect.width() - pad * 2.0).max(48.0);
        let fit_w = (avail_w / (img.width().max(1) as f32)).clamp(0.10, 1.0);
        self.zoom = fit_w;
        self.fit_mode = true;
        self.clamp_scroll();
    }

    pub fn jump_to_fraction(&mut self, frac_y: f32) {
        let max_y = self.max_scroll_y();
        self.scroll_y = (max_y * frac_y.clamp(0.0, 1.0)).clamp(0.0, max_y);
    }

    pub fn set_zoom(&mut self, next_zoom: f32, is_fit: bool) {
        let old_zoom = self.zoom.max(0.05);
        let clamped = next_zoom.clamp(0.10, 4.0);
        let ratio = clamped / old_zoom;
        self.zoom = clamped;
        self.fit_mode = is_fit;
        self.scroll_x *= ratio;
        self.scroll_y *= ratio;
        self.clamp_scroll();
    }

    pub fn reset_crop(&mut self) {
        if let Some(ref img) = self.source_image {
            self.crop = ScrollCropRange {
                top_row: 0,
                bottom_row: img.height() as i32,
                left_col: 0,
                right_col: img.width() as i32,
            };
        }
    }

    fn stage_metrics(&self) -> (ScrollEditorLayoutMetrics, f32, f32, f32, f32) {
        let (iw, ih) = self
            .source_image
            .as_ref()
            .map(|i| (i.width() as i32, i.height() as i32))
            .unwrap_or((1, 1));
        let lay = compute_editor_layout(
            self.window_rect.width().max(320) as f32,
            self.window_rect.height().max(240) as f32,
            iw,
            ih,
            self.dpi_scale,
        );
        let disp_w = (iw as f32) * self.zoom;
        let disp_h = (ih as f32) * self.zoom;
        let pad = 20.0 * self.dpi_scale.max(1.0);
        let avail_w = (lay.stage_rect.width() - pad * 2.0).max(16.0);
        let avail_h = (lay.stage_rect.height() - pad * 2.0).max(16.0);
        let max_sx = (disp_w - avail_w).max(0.0);
        let max_sy = (disp_h - avail_h).max(0.0);
        (lay, disp_w, disp_h, max_sx, max_sy)
    }

    fn max_scroll_y(&self) -> f32 {
        self.stage_metrics().4
    }

    pub fn clamp_scroll(&mut self) {
        let (_, _, _, max_sx, max_sy) = self.stage_metrics();
        self.scroll_x = self.scroll_x.clamp(0.0, max_sx);
        self.scroll_y = self.scroll_y.clamp(0.0, max_sy);
    }

    fn stage_image_origin(&self, lay: &ScrollEditorLayoutMetrics, disp_w: f32, disp_h: f32) -> (f32, f32) {
        let pad = 20.0 * self.dpi_scale.max(1.0);
        let avail_w = (lay.stage_rect.width() - pad * 2.0).max(16.0);
        let avail_h = (lay.stage_rect.height() - pad * 2.0).max(16.0);
        let ox = lay.stage_rect.left + pad + ((avail_w - disp_w).max(0.0)) * 0.5 - self.scroll_x;
        let oy = lay.stage_rect.top + pad + ((avail_h - disp_h).max(0.0)) * 0.5 - self.scroll_y;
        (ox, oy)
    }

    pub fn show_toast(&mut self, msg: String) {
        self.toast_text = msg;
        self.toast_until_ms = now_epoch_ms() + 1800;
    }

    pub fn render_window(&mut self) -> Result<(), String> {
        if !self.visible {
            return Ok(());
        }
        let hwnd = ensure_scroll_editor_hwnd(self)?;
        self.dpi_scale = if cfg!(test) {
            1.0
        } else {
            compute_effective_ui_scale(Some(hwnd)).clamp(1.0, 4.0)
        };
        let title = OverlayI18n::global().tr(
            "长图精修工作台 - Tools3000",
            "Scroll Capture Editor - Tools3000",
        );
        let title_w = to_wide_null(&title);
        unsafe {
            let _ = SetWindowTextW(hwnd, PCWSTR(title_w.as_ptr()));
            let _ = InvalidateRect(Some(hwnd), None, false);
        }
        if !cfg!(test) {
            unsafe {
                let _ = ShowWindow(hwnd, SW_SHOWNORMAL);
                let _ = SetForegroundWindow(hwnd);
            }
            mark_window_visible(
                "scroll_editor_overlay",
                hwnd,
                self.window_rect.width().max(1),
                self.window_rect.height().max(1),
                if self.maximized {
                    0
                } else {
                    (10.0 * self.dpi_scale).round() as i32
                },
                now_epoch_ms(),
            );
        }
        Ok(())
    }

    pub fn action_copy(&mut self, close_after: bool) {
        let anchor_rect = self.window_rect;
        let copied = self
            .cropped_image()
            .is_some_and(|img| write_image_to_clipboard_dib(&img));
        let msg = OverlayI18n::global().tr("已复制到剪贴板", "Copied to clipboard");
        if copied && !close_after {
            self.show_toast(msg.clone());
        }
        if close_after {
            self.close();
        }
        if copied {
            emit_overlay_completion_toast(&msg, anchor_rect);
        }
    }

    pub fn action_confirm(&mut self) {
        let anchor_rect = self.window_rect;
        let mut cfg = CaptureExportConfig::load_current();
        if let Some(ref dir) = self.save_dir {
            cfg.save_dir = dir.clone();
        }
        let img_opt = self.cropped_image();
        self.close();
        if let Some(img) = img_opt {
            let saved = if cfg.save_to_file {
                save_image_with_export_config(&img, &cfg, "Tools3000_Scroll").ok()
            } else {
                None
            };
            let copied = if cfg.copy_to_clipboard {
                write_image_to_clipboard_dib(&img)
            } else {
                false
            };
            let _ = notify_clipboard_image_copied_if_png(saved.as_deref(), copied, "Tools3000.exe");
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
            emit_overlay_completion_toast(&toast_msg, anchor_rect);
        }
    }

    pub fn action_pin(&mut self) {
        let Some(img) = self.cropped_image() else {
            return;
        };
        let work = query_work_area_for_hwnd_or_rect(self.hwnd_raw, self.window_rect);
        let rect = compute_centered_markup_rect(
            img.width().max(1) as i32,
            img.height().max(1) as i32,
            work,
        );
        self.close();
        let _ = crate::capture::pin_windows::create_pin_from_image(
            None,
            img,
            rect,
            String::new(),
            format!("scroll_edit_{}", now_epoch_ms()),
            true,
        );
    }

    pub fn action_annotate(&mut self) {
        let Some(img) = self.cropped_image() else {
            return;
        };
        let work = query_work_area_for_hwnd_or_rect(self.hwnd_raw, self.window_rect);
        let frames = self.frame_count.max(1);
        let mut cfg = CaptureExportConfig::load_current();
        if let Some(ref dir) = self.save_dir {
            cfg.save_dir = dir.clone();
        }
        self.close();
        let req = super::build_standalone_edit_request(
            img,
            None,
            work,
            frames,
            super::StandaloneEditSourceKind::ScrollEditor,
            cfg.format,
            cfg.quality,
            cfg.filename_template,
            Some(cfg.save_dir),
        );
        let _ = super::launch_standalone_edit(req);
    }

    pub fn action_ocr(&mut self) {
        let Some(img) = self.cropped_image() else {
            return;
        };
        self.close();
        super::dispatch_scroll_ocr_async(img);
    }

    pub fn action_save_as(&mut self) {
        let Some(img) = self.cropped_image() else {
            return;
        };
        let mut cfg = CaptureExportConfig::load_current();
        if let Some(ref dir) = self.save_dir {
            cfg.save_dir = dir.clone();
        }
        let ext = normalize_capture_format(&cfg.format);
        let def_name = format_capture_export_filename(
            &cfg.save_as_filename_template,
            "Tools3000_Scroll",
            &ext,
            img.width(),
            img.height(),
            None,
        );
        let init_filter_idx = filter_index_for_format(&ext);
        let quality = cfg.quality;
        let anchor_rect = self.window_rect;
        let client = OverlayIpcClient::global();
        if client.has_pipe_session() && !cfg!(test) {
            let gen_token = self.generation_token;
            let hwnd_raw = self.hwnd_raw;
            let _ = client.delegate_to_worker(
                "shell-dialog",
                "saveFile",
                json!({
                    "mode": "saveFile",
                    "defaultFileName": def_name,
                    "defaultExtension": ext,
                    "initialDirectory": cfg.save_dir.display().to_string(),
                    "initialFilterIndex": init_filter_idx,
                    "ownerHwnd": hwnd_raw as u64,
                    "filters": save_dialog_filters_json()
                }),
                move |resp| {
                    let accepted = resp
                        .get("accepted")
                        .and_then(|v| v.as_bool())
                        .unwrap_or(false);
                    if !accepted {
                        return;
                    }
                    let filter_idx = resp
                        .get("selectedFilterIndex")
                        .and_then(|v| v.as_u64())
                        .unwrap_or(u64::from(init_filter_idx)) as u32;
                    if let Some(path_str) = resp.get("selectedPath").and_then(|v| v.as_str())
                        && !path_str.trim().is_empty()
                    {
                        let target = resolve_save_path_with_extension(path_str, filter_idx);
                        if let Ok(bytes) = encode_image_for_path_with_quality(&img, &target, quality)
                            && t3k_system::fs_atomic::atomic_write_bytes(&target, &bytes, false)
                                .is_ok()
                        {
                            let msg = OverlayI18n::global().tr("长图已保存", "Saved");
                            if let Ok(mut g) = ScrollCaptureEditorWindow::global().lock()
                                && g.generation_token == gen_token
                            {
                                g.show_toast(msg.clone());
                                if g.hwnd_raw != 0 {
                                    unsafe {
                                        let _ = InvalidateRect(
                                            Some(HWND(g.hwnd_raw as *mut c_void)),
                                            None,
                                            false,
                                        );
                                    }
                                }
                            }
                            emit_overlay_completion_toast(&msg, anchor_rect);
                        }
                    }
                },
            );
            return;
        }
        // 无 P4 管道或测试期：严禁调用进程内 comdlg32，按配置模板与格式安全落盘并弹 Toast
        if save_image_with_export_config(&img, &cfg, "Tools3000_Scroll").is_ok() {
            let msg = OverlayI18n::global().tr("长图已保存", "Saved");
            self.show_toast(msg.clone());
            emit_overlay_completion_toast(&msg, anchor_rect);
        }
    }

    fn buttons_cache_key(&self, lay: &ScrollEditorLayoutMetrics) -> EditorButtonsCacheKey {
        EditorButtonsCacheKey {
            w_bits: lay.top_header_rect.width().to_bits(),
            h_bits: lay.bottom_bar_rect.bottom.to_bits(),
            dpi_bits: self.dpi_scale.max(1.0).to_bits(),
            maximized: self.maximized,
            fit_mode: self.fit_mode,
            zoom_is_100: !self.fit_mode && (self.zoom - 1.0).abs() < 0.02,
            crop_modified: self.is_crop_modified(),
            lang: OverlayI18n::global().current_language(),
        }
    }

    fn buttons_cached(&mut self, lay: &ScrollEditorLayoutMetrics) -> &[EditorButton] {
        let key = self.buttons_cache_key(lay);
        let hit = self.cached_buttons.as_ref().is_some_and(|(k, _)| *k == key);
        if !hit {
            let btns = build_editor_buttons(self, lay);
            self.cached_buttons = Some((key, btns));
        }
        &self.cached_buttons.as_ref().expect("cached editor buttons").1
    }

    pub fn close(&mut self) {
        self.generation_token = self.generation_token.wrapping_add(1);
        self.visible = false;
        self.drag_kind = EditorDragKind::None;
        self.source_image = None;
        self.tile_slices.clear();
        self.minimap_thumb = None;
        if self.hwnd_raw != 0 {
            let h = HWND(self.hwnd_raw as *mut c_void);
            release_editor_surface(h);
            DwmBackdropCache::global().forget_window(h);
            mark_window_hidden("scroll_editor_overlay", h, now_epoch_ms());
            unsafe {
                if IsWindow(Some(h)).as_bool() {
                    if GetWindowThreadProcessId(h, None) == GetCurrentThreadId() {
                        let _ = DestroyWindow(h);
                    } else {
                        let _ = ShowWindow(h, SW_HIDE);
                    }
                }
            }
            self.hwnd_raw = 0;
        }
    }
}

fn build_editor_buttons(
    editor: &ScrollCaptureEditorWindow,
    lay: &ScrollEditorLayoutMetrics,
) -> Vec<EditorButton> {
    let s = editor.dpi_scale.max(1.0);
    let i18n = OverlayI18n::global();
    let mut btns = Vec::with_capacity(16);
    let w = lay.top_header_rect.width();

    // 顶栏窗口三键
    let wb_w = 34.0 * s;
    let wb_h = 28.0 * s;
    let wb_y = (lay.top_header_rect.height() - wb_h) * 0.5;
    btns.push(EditorButton {
        id: EditorBtnId::WinClose,
        rect: RectF::new(w - 10.0 * s - wb_w, wb_y, w - 10.0 * s, wb_y + wb_h),
        label: "X".to_string(),
        primary: false,
        outline: false,
        enabled: true,
    });
    btns.push(EditorButton {
        id: EditorBtnId::WinMax,
        rect: RectF::new(
            w - 14.0 * s - wb_w * 2.0,
            wb_y,
            w - 14.0 * s - wb_w,
            wb_y + wb_h,
        ),
        label: if editor.maximized { "R".to_string() } else { "M".to_string() },
        primary: false,
        outline: false,
        enabled: true,
    });
    btns.push(EditorButton {
        id: EditorBtnId::WinMin,
        rect: RectF::new(
            w - 18.0 * s - wb_w * 3.0,
            wb_y,
            w - 18.0 * s - wb_w * 2.0,
            wb_y + wb_h,
        ),
        label: "-".to_string(),
        primary: false,
        outline: false,
        enabled: true,
    });

    // 顶部速跳与缩放胶囊（顶 / 中 / 底 / 1:1 / 适应）
    let jump_defs = [
        (EditorBtnId::JumpTop, i18n.tr("顶", "Top"), 42.0),
        (EditorBtnId::JumpMid, i18n.tr("中", "Mid"), 42.0),
        (EditorBtnId::JumpBottom, i18n.tr("底", "Bot"), 42.0),
        (EditorBtnId::Zoom100, "1:1".to_string(), 46.0),
        (EditorBtnId::ZoomFit, i18n.tr("适应", "Fit"), 52.0),
    ];
    let total_jw: f32 = jump_defs.iter().map(|(_, _, bw)| bw * s).sum::<f32>() + 4.0 * 4.0 * s;
    let mut jx = ((w - total_jw) * 0.5).max(200.0 * s);
    let max_jr = w - 130.0 * s;
    if jx + total_jw > max_jr {
        jx = (max_jr - total_jw).max(120.0 * s);
    }
    let jy = (lay.top_header_rect.height() - 26.0 * s) * 0.5;
    for (id, label, bw_dip) in jump_defs {
        let bw = bw_dip * s;
        let active = (id == EditorBtnId::ZoomFit && editor.fit_mode)
            || (id == EditorBtnId::Zoom100 && !editor.fit_mode && (editor.zoom - 1.0).abs() < 0.02);
        btns.push(EditorButton {
            id,
            rect: RectF::new(jx, jy, jx + bw, jy + 26.0 * s),
            label,
            primary: false,
            outline: active,
            enabled: true,
        });
        jx += bw + 4.0 * s;
    }

    // 底部工具栏动作按钮
    let bh = 32.0 * s;
    let by = lay.bottom_bar_rect.top + (lay.bottom_bar_rect.height() - bh) * 0.5;
    let rst_w = 88.0 * s;
    btns.push(EditorButton {
        id: EditorBtnId::ResetCrop,
        rect: RectF::new(16.0 * s, by, 16.0 * s + rst_w, by + bh),
        label: i18n.tr("重置裁切", "Reset Crop"),
        primary: false,
        outline: editor.is_crop_modified(),
        enabled: editor.is_crop_modified(),
    });

    let mut rx = w - 16.0 * s;
    let right_defs = [
        (EditorBtnId::Confirm, i18n.tr("完成", "Done"), 78.0, true, false),
        (EditorBtnId::Copy, i18n.tr("复制", "Copy"), 70.0, false, false),
        (EditorBtnId::SaveAs, i18n.tr("另存为", "Save As"), 76.0, false, false),
        (EditorBtnId::Pin, i18n.tr("贴图", "Pin"), 68.0, false, false),
        (EditorBtnId::Ocr, "OCR".to_string(), 62.0, false, false),
        (EditorBtnId::Annotate, i18n.tr("二次标注", "Annotate"), 88.0, false, true),
    ];
    for (id, label, bw_dip, primary, outline) in right_defs {
        let bw = bw_dip * s;
        btns.push(EditorButton {
            id,
            rect: RectF::new(rx - bw, by, rx, by + bh),
            label,
            primary,
            outline,
            enabled: true,
        });
        rx -= bw + 8.0 * s;
    }
    btns
}

fn pt(x: f32, y: f32) -> Vector2 {
    Vector2 { x, y }
}

fn pt_in(r: RectF, x: f32, y: f32) -> bool {
    r.width() > 0.0 && r.height() > 0.0 && x >= r.left && x <= r.right && y >= r.top && y <= r.bottom
}

#[allow(clippy::too_many_arguments)]
fn draw_scroll_editor_scene_d2d(
    gfx: &SharedGraphics,
    rt: &ID2D1RenderTarget,
    shared_brush: Option<&ID2D1SolidColorBrush>,
    device_epoch: u64,
    editor: &ScrollCaptureEditorWindow,
    w: f32,
    h: f32,
    palette: &ThemePalette,
    floating_style: FloatingOverlayStyle,
) {
    let s = editor.dpi_scale.max(1.0);
    let snap = OverlayThemeHub::global().snapshot();
    let is_interacting = editor.drag_kind != EditorDragKind::None;
    let gp_style = t3k_graphics::GlassPanelStyle {
        overlay_style: floating_style,
        material: to_graphics_material(snap.surface_material),
        is_dark: palette.is_dark,
        shadow_scale: 1.0,
        fast_interactive_mode: is_interacting,
    };
    let frame_brush: Option<ID2D1SolidColorBrush> = shared_brush.cloned().or_else(|| unsafe {
        rt.CreateSolidColorBrush(&color_to_d2d(ColorF::rgba(1.0, 1.0, 1.0, 1.0)), None)
            .ok()
    });
    let (lay, disp_w, disp_h, _, _) = editor.stage_metrics();
    let btns_key = editor.buttons_cache_key(&lay);
    let owned_btns;
    let btns: &[EditorButton] = if let Some((k, ref cached)) = editor.cached_buttons
        && k == btns_key
    {
        cached
    } else {
        owned_btns = build_editor_buttons(editor, &lay);
        &owned_btns
    };

    let radius = if editor.maximized { 0.0 } else { 10.0 * s };
    draw_glass_panel(
        rt,
        RectF::new(0.0, 0.0, w, h),
        radius,
        &gp_style,
        palette,
        None,
        snap.capabilities.transparency_enabled,
    );

    let stage_bg = if palette.is_dark {
        ColorF::rgba(0.07, 0.08, 0.11, 1.0)
    } else {
        ColorF::rgba(0.92, 0.94, 0.96, 1.0)
    };
    unsafe {
        if let Some(ref br) = frame_brush {
            br.SetColor(&color_to_d2d(stage_bg));
            rt.FillRoundedRectangle(
                &rounded_rect(
                    rect_f(lay.stage_rect.left, lay.stage_rect.top, lay.stage_rect.right, lay.stage_rect.bottom),
                    8.0 * s,
                ),
                br,
            );
            rt.FillRoundedRectangle(
                &rounded_rect(
                    rect_f(
                        lay.minimap_panel_rect.left,
                        lay.minimap_panel_rect.top,
                        lay.minimap_panel_rect.right,
                        lay.minimap_panel_rect.bottom,
                    ),
                    8.0 * s,
                ),
                br,
            );
            br.SetColor(&color_to_d2d(palette.divider));
            rt.DrawLine(pt(0.0, lay.top_header_rect.bottom), pt(w, lay.top_header_rect.bottom), br, 1.0, None);
            rt.DrawLine(pt(0.0, lay.bottom_bar_rect.top), pt(w, lay.bottom_bar_rect.top), br, 1.0, None);
        }
    }

    // 顶栏标题与当前裁切成品尺寸
    let cw_out = (editor.crop.right_col - editor.crop.left_col).max(1);
    let ch_out = (editor.crop.bottom_row - editor.crop.top_row).max(1);
    let zoom_pct = (editor.zoom * 100.0).round() as i32;
    let title = OverlayI18n::global().tr_fmt(
        "长图精修 · {0}×{1} · {2}%",
        "Scroll Editor · {0}×{1} · {2}%",
        &[&cw_out.to_string(), &ch_out.to_string(), &zoom_pct.to_string()],
    );
    draw_themed_text_d2d(
        gfx,
        rt,
        &title,
        RectF::new(16.0 * s, 0.0, (w * 0.34).max(180.0 * s), lay.top_header_rect.bottom),
        palette.primary_text,
        12.5 * s,
        TextWeight::SemiBold,
        TextAlign::Leading,
        TextParaAlign::Center,
    );

    // 主视口：按 <=4096px 瓦片切片绘制，并叠加无损四边裁切暗幕与标尺线
    if let Some(ref full) = editor.source_image {
        let fw = full.width().max(1) as f32;
        let fh = full.height().max(1) as f32;
        let (ox, oy) = editor.stage_image_origin(&lay, disp_w, disp_h);
        let img_dst = RectF::new(ox, oy, ox + disp_w, oy + disp_h);

        unsafe {
            rt.PushAxisAlignedClip(
                &rect_f(lay.stage_rect.left, lay.stage_rect.top, lay.stage_rect.right, lay.stage_rect.bottom),
                D2D1_ANTIALIAS_MODE_PER_PRIMITIVE,
            );
        }
        let cache_gen = (editor.generation_token & 0x0000_FFFF_FFFF_FFFF) << 16;
        for (slice_idx, (y0, slice_img)) in editor.tile_slices.iter().enumerate() {
            let ty = oy + (*y0 as f32) * editor.zoom;
            let th = (slice_img.height() as f32) * editor.zoom;
            if ty + th < lay.stage_rect.top - 4.0 || ty > lay.stage_rect.bottom + 4.0 {
                continue;
            }
            let slice_key = cache_gen | ((slice_idx as u64) + 1);
            SCROLL_EDITOR_BITMAP_CACHE.with(|c| {
                let _ = c.borrow_mut().draw_image_cached(
                    rt,
                    device_epoch,
                    slice_key,
                    slice_img,
                    RectF::new(ox, ty, ox + disp_w, ty + th),
                    0.0,
                    0,
                    1.0,
                );
            });
        }

        let top_y = oy + (editor.crop.top_row as f32 / fh) * disp_h;
        let bot_y = oy + (editor.crop.bottom_row as f32 / fh) * disp_h;
        let left_x = ox + (editor.crop.left_col as f32 / fw) * disp_w;
        let right_x = ox + (editor.crop.right_col as f32 / fw) * disp_w;

        let scrim = ColorF::rgba(0.02, 0.04, 0.08, 0.46);
        unsafe {
            if let Some(ref sbr) = frame_brush {
                sbr.SetColor(&color_to_d2d(scrim));
                if top_y > img_dst.top {
                    rt.FillRectangle(&rect_f(img_dst.left, img_dst.top, img_dst.right, top_y), sbr);
                }
                if bot_y < img_dst.bottom {
                    rt.FillRectangle(&rect_f(img_dst.left, bot_y, img_dst.right, img_dst.bottom), sbr);
                }
                if left_x > img_dst.left {
                    rt.FillRectangle(&rect_f(img_dst.left, top_y, left_x, bot_y), sbr);
                }
                if right_x < img_dst.right {
                    rt.FillRectangle(&rect_f(right_x, top_y, img_dst.right, bot_y), sbr);
                }
                sbr.SetColor(&color_to_d2d(palette.accent));
                rt.DrawRectangle(&rect_f(left_x, top_y, right_x, bot_y), sbr, 1.8 * s, None);
                // 四边外凸拖柄
                let mx = (left_x + right_x) * 0.5;
                let my = (top_y + bot_y) * 0.5;
                let hw = 24.0 * s;
                let hh = 5.0 * s;
                rt.FillRoundedRectangle(&rounded_rect(rect_f(mx - hw, top_y - hh * 2.0, mx + hw, top_y), 4.0 * s), sbr);
                rt.FillRoundedRectangle(&rounded_rect(rect_f(mx - hw, bot_y, mx + hw, bot_y + hh * 2.0), 4.0 * s), sbr);
                rt.FillRoundedRectangle(&rounded_rect(rect_f(left_x - hh * 2.0, my - hw, left_x, my + hw), 4.0 * s), sbr);
                rt.FillRoundedRectangle(&rounded_rect(rect_f(right_x, my - hw, right_x + hh * 2.0, my + hw), 4.0 * s), sbr);
            }
            rt.PopAxisAlignedClip();
        }

        // 右侧 Minimap 全景缩略导航 + 实时视口高亮框 + 无损顶底裁切标尺
        let mrc = lay.minimap_image_rect;
        if let Some(ref thumb) = editor.minimap_thumb {
            let thumb_key = cache_gen | 0xFFFF;
            SCROLL_EDITOR_BITMAP_CACHE.with(|c| {
                let _ = c.borrow_mut().draw_image_cached(
                    rt,
                    device_epoch,
                    thumb_key,
                    thumb,
                    mrc,
                    0.0,
                    0,
                    1.0,
                );
            });
        }
        let m_top_y = map_image_row_to_minimap_y(editor.crop.top_row, mrc, full.height() as i32);
        let m_bot_y = map_image_row_to_minimap_y(editor.crop.bottom_row, mrc, full.height() as i32);
        unsafe {
            if let Some(ref br) = frame_brush {
                br.SetColor(&color_to_d2d(scrim));
                if m_top_y > mrc.top {
                    rt.FillRectangle(&rect_f(mrc.left, mrc.top, mrc.right, m_top_y), br);
                }
                if m_bot_y < mrc.bottom {
                    rt.FillRectangle(&rect_f(mrc.left, m_bot_y, mrc.right, mrc.bottom), br);
                }
                // 当前主视口在 Minimap 上的映射窗口
                let vis_top_row = (((lay.stage_rect.top - oy) / editor.zoom).clamp(0.0, fh)) as i32;
                let vis_bot_row = (((lay.stage_rect.bottom - oy) / editor.zoom).clamp(0.0, fh)) as i32;
                let vy0 = map_image_row_to_minimap_y(vis_top_row, mrc, full.height() as i32);
                let vy1 = map_image_row_to_minimap_y(vis_bot_row, mrc, full.height() as i32).max(vy0 + 8.0 * s);
                let vfill = ColorF::rgba(palette.accent.r, palette.accent.g, palette.accent.b, 0.16);
                br.SetColor(&color_to_d2d(vfill));
                rt.FillRectangle(&rect_f(mrc.left, vy0, mrc.right, vy1.min(mrc.bottom)), br);
                br.SetColor(&color_to_d2d(palette.accent));
                rt.DrawRectangle(&rect_f(mrc.left, vy0, mrc.right, vy1.min(mrc.bottom)), br, 1.4 * s, None);
                // 顶/底无损裁切标尺线
                rt.DrawLine(pt(mrc.left - 4.0 * s, m_top_y), pt(mrc.right + 4.0 * s, m_top_y), br, 2.0 * s, None);
                rt.DrawLine(pt(mrc.left - 4.0 * s, m_bot_y), pt(mrc.right + 4.0 * s, m_bot_y), br, 2.0 * s, None);
            }
        }
    }

    // 绘制所有按钮（统一复用单支 frame_brush，0 次循环内 CreateSolidColorBrush）
    for b in btns {
        let is_hov = editor.hover_btn == Some(b.id) && b.enabled;
        let is_prs = editor.pressed_btn == Some(b.id) && b.enabled;
        let bg = if b.primary {
            palette.accent
        } else if b.id == EditorBtnId::WinClose && (is_hov || is_prs) {
            ColorF::rgba(0.90, 0.24, 0.24, 0.90)
        } else if is_prs {
            palette.press_bg
        } else if is_hov {
            palette.hover_bg
        } else if b.outline {
            ColorF::rgba(palette.accent.r, palette.accent.g, palette.accent.b, 0.16)
        } else {
            palette.chip_bg
        };
        let rr = D2D1_ROUNDED_RECT {
            rect: rect_f(b.rect.left, b.rect.top, b.rect.right, b.rect.bottom),
            radiusX: 6.5 * s,
            radiusY: 6.5 * s,
        };
        unsafe {
            if let Some(ref br) = frame_brush {
                br.SetColor(&color_to_d2d(bg));
                rt.FillRoundedRectangle(&rr, br);
                if b.outline {
                    br.SetColor(&color_to_d2d(palette.accent));
                    rt.DrawRoundedRectangle(&rr, br, 1.1 * s, None);
                }
            }
        }
        let fg = if !b.enabled {
            ColorF::rgba(palette.muted_text.r, palette.muted_text.g, palette.muted_text.b, 0.45)
        } else if b.primary || (b.id == EditorBtnId::WinClose && (is_hov || is_prs)) {
            palette.accent_text
        } else if b.outline {
            palette.accent
        } else {
            palette.primary_text
        };
        draw_themed_text_with_options_d2d(
            gfx,
            rt,
            &b.label,
            b.rect,
            fg,
            12.0 * s,
            if b.primary || b.outline {
                TextWeight::SemiBold
            } else {
                TextWeight::Medium
            },
            TextAlign::Center,
            TextParaAlign::Center,
            &TextDrawOptions {
                wrap: false,
                ellipsis: true,
                ..Default::default()
            },
        );
    }

    // 短暂 Toast 反馈
    if now_epoch_ms() < editor.toast_until_ms && !editor.toast_text.is_empty() {
        let measured_tw = crate::studio_ocr::glass_tooltip::measure_themed_text_width_px(
            gfx,
            &editor.toast_text,
            12.0 * s,
            TextWeight::SemiBold,
            None,
            true,
            true,
        );
        let tw = (measured_tw + 32.0 * s).clamp(130.0 * s, (w - 24.0 * s).max(130.0 * s));
        let th = 30.0 * s;
        let trc = RectF::new((w - tw) * 0.5, lay.stage_rect.bottom - th - 12.0 * s, (w + tw) * 0.5, lay.stage_rect.bottom - 12.0 * s);
        unsafe {
            if let Ok(bg) = rt.CreateSolidColorBrush(&color_to_d2d(palette.panel_bg), None) {
                rt.FillRoundedRectangle(&rounded_rect(rect_f(trc.left, trc.top, trc.right, trc.bottom), 8.0 * s), &bg);
            }
            if let Ok(bd) = rt.CreateSolidColorBrush(&color_to_d2d(palette.accent), None) {
                rt.DrawRoundedRectangle(&rounded_rect(rect_f(trc.left, trc.top, trc.right, trc.bottom), 8.0 * s), &bd, 1.0, None);
            }
        }
        draw_themed_text_d2d(
            gfx,
            rt,
            &editor.toast_text,
            trc,
            palette.primary_text,
            12.0 * s,
            TextWeight::SemiBold,
            TextAlign::Center,
            TextParaAlign::Center,
        );
    }
}

fn ensure_scroll_editor_hwnd(editor: &mut ScrollCaptureEditorWindow) -> Result<HWND, String> {
    let cur_tid = unsafe { GetCurrentThreadId() };
    if editor.hwnd_raw != 0 {
        let h = HWND(editor.hwnd_raw as *mut c_void);
        if unsafe { IsWindow(Some(h)).as_bool() }
            && unsafe { GetWindowThreadProcessId(h, None) } == cur_tid
        {
            return Ok(h);
        }
        editor.hwnd_raw = 0;
    }

    let hmod = unsafe { GetModuleHandleW(PCWSTR::null()) }
        .map_err(|e| format!("GetModuleHandleW failed: {e}"))?;
    let hinst = windows::Win32::Foundation::HINSTANCE(hmod.0);
    let already = SCROLL_EDITOR_CLASS_REG.with(|c| c.borrow().contains(CLASS_SCROLL_EDITOR_OVERLAY));
    if !already {
        let cls_w = to_wide_null(CLASS_SCROLL_EDITOR_OVERLAY);
        let cursor = unsafe { LoadCursorW(None, IDC_ARROW) }.unwrap_or_default();
        let wc = WNDCLASSEXW {
            cbSize: size_of::<WNDCLASSEXW>() as u32,
            style: CS_DBLCLKS,
            lpfnWndProc: Some(scroll_editor_wnd_proc),
            hInstance: hinst,
            hCursor: cursor,
            lpszClassName: PCWSTR(cls_w.as_ptr()),
            ..Default::default()
        };
        let atom = unsafe { RegisterClassExW(&wc) };
        if atom == 0 {
            let err = unsafe { windows::Win32::Foundation::GetLastError() };
            if err.0 != 1410 {
                return Err(format!("RegisterClassExW({CLASS_SCROLL_EDITOR_OVERLAY}) failed: {err:?}"));
            }
        }
        SCROLL_EDITOR_CLASS_REG.with(|c| {
            c.borrow_mut().insert(CLASS_SCROLL_EDITOR_OVERLAY.to_string());
        });
    }

    let wr = editor.window_rect;
    let cls_w = to_wide_null(CLASS_SCROLL_EDITOR_OVERLAY);
    let title_w = to_wide_null("Scroll Capture Editor - Tools3000");
    let hwnd = unsafe {
        CreateWindowExW(
            with_dcomp_noredir_if_preferred(WS_EX_APPWINDOW),
            PCWSTR(cls_w.as_ptr()),
            PCWSTR(title_w.as_ptr()),
            WS_OVERLAPPEDWINDOW | WS_CLIPCHILDREN,
            wr.left,
            wr.top,
            wr.width().max(400),
            wr.height().max(320),
            None,
            None,
            Some(hinst),
            None,
        )
    }
    .map_err(|e| format!("CreateWindowExW({CLASS_SCROLL_EDITOR_OVERLAY}) failed: {e}"))?;

    unsafe {
        let _ = ImmAssociateContextEx(hwnd, HIMC::default(), 0);
        let _ = SetWindowPos(
            hwnd,
            None,
            0,
            0,
            0,
            0,
            SWP_NOMOVE | SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE | SWP_FRAMECHANGED,
        );
    }
    let _ = apply_overlay_rounded_corners(
        hwnd,
        wr.width().max(400),
        wr.height().max(320),
        (10.0 * editor.dpi_scale).round() as i32,
    );
    let snap = OverlayThemeHub::global().snapshot();
    DwmBackdropCache::global().sync_window(hwnd, &snap);
    SCROLL_EDITOR_SURFACES.with(|cell| {
        cell.borrow_mut().insert(
            hwnd.0 as isize,
            HwndRenderSurface::new(hwnd, wr.width().max(1) as u32, wr.height().max(1) as u32, 96),
        );
    });
    editor.hwnd_raw = hwnd.0 as usize;
    Ok(hwnd)
}

fn release_editor_surface(hwnd: HWND) {
    release_scroll_editor_bitmap_cache();
    SCROLL_EDITOR_SURFACES.with(|cell| {
        if let Some(mut s) = cell.borrow_mut().remove(&(hwnd.0 as isize)) {
            s.release();
        }
    });
}

fn render_editor_surface(hwnd: HWND) {
    // 纵深防御：WM_PAINT 同步重入时禁止阻塞锁死，偶发争用时延后一帧重绘
    let Ok(g) = ScrollCaptureEditorWindow::global().try_lock() else {
        invalidate(hwnd);
        return;
    };
    if !g.visible {
        return;
    }
    let snap = OverlayThemeHub::global().snapshot();
    let palette = OverlayThemeHub::global().current_palette();
    let style = OverlayThemeHub::global().current_floating_style();
    let w = g.window_rect.width().max(320) as f32;
    let h = g.window_rect.height().max(240) as f32;
    let eff_scale = (g.dpi_scale.max(1.0) * snap.capabilities.text_scale_factor).clamp(0.85, 6.0);
    with_overlay_gfx(|gfx| {
        SCROLL_EDITOR_SURFACES.with(|cell| {
            let mut map = cell.borrow_mut();
            let surf = map
                .entry(hwnd.0 as isize)
                .or_insert_with(|| HwndRenderSurface::new(hwnd, w as u32, h as u32, 96));
            let _ = surf.render(gfx, eff_scale, |rt, br, epoch| {
                draw_scroll_editor_scene_d2d(gfx, rt, Some(br), epoch, &g, w, h, &palette, style);
            });
        });
    });
}

fn invalidate(hwnd: HWND) {
    if !hwnd.is_invalid() {
        unsafe {
            let _ = InvalidateRect(Some(hwnd), None, false);
        }
    }
}

fn invalidate_paced(hwnd: HWND) {
    SCROLL_EDITOR_PACER
        .with(|p| p.borrow_mut().request_invalidate(hwnd, TIMER_EDITOR_PACING_TAIL, false));
}

fn execute_editor_button(g: &mut ScrollCaptureEditorWindow, hwnd: HWND, id: EditorBtnId) {
    match id {
        EditorBtnId::WinMin => unsafe {
            let _ = ShowWindow(hwnd, SW_MINIMIZE);
        },
        EditorBtnId::WinMax => unsafe {
            let zoomed = IsZoomed(hwnd).as_bool();
            let _ = ShowWindow(hwnd, if zoomed { SW_RESTORE } else { SW_MAXIMIZE });
            g.maximized = !zoomed;
            invalidate(hwnd);
        },
        EditorBtnId::WinClose => g.close(),
        EditorBtnId::JumpTop => {
            g.jump_to_fraction(0.0);
            invalidate(hwnd);
        }
        EditorBtnId::JumpMid => {
            g.jump_to_fraction(0.5);
            invalidate(hwnd);
        }
        EditorBtnId::JumpBottom => {
            g.jump_to_fraction(1.0);
            invalidate(hwnd);
        }
        EditorBtnId::Zoom100 => {
            g.set_zoom(1.0, false);
            invalidate(hwnd);
        }
        EditorBtnId::ZoomFit => {
            g.recompute_fit_zoom();
            invalidate(hwnd);
        }
        EditorBtnId::ResetCrop => {
            g.reset_crop();
            invalidate(hwnd);
        }
        EditorBtnId::Annotate => g.action_annotate(),
        EditorBtnId::Ocr => g.action_ocr(),
        EditorBtnId::Pin => g.action_pin(),
        EditorBtnId::SaveAs => g.action_save_as(),
        EditorBtnId::Copy => {
            g.action_copy(false);
            invalidate(hwnd);
        }
        EditorBtnId::Confirm => g.action_confirm(),
    }
}

fn hit_test_crop_edge(editor: &ScrollCaptureEditorWindow, fx: f32, fy: f32) -> Option<(u8, bool)> {
    let img = editor.source_image.as_ref()?;
    let fw = img.width().max(1) as f32;
    let fh = img.height().max(1) as f32;
    let s = editor.dpi_scale.max(1.0);
    let (lay, disp_w, disp_h, _, _) = editor.stage_metrics();
    let tol = 10.0 * s;

    // 1. Minimap 顶/底标尺命中
    if pt_in(lay.minimap_panel_rect, fx, fy) {
        let mrc = lay.minimap_image_rect;
        let m_top = map_image_row_to_minimap_y(editor.crop.top_row, mrc, img.height() as i32);
        let m_bot = map_image_row_to_minimap_y(editor.crop.bottom_row, mrc, img.height() as i32);
        if (fy - m_top).abs() <= tol {
            return Some((1, true));
        }
        if (fy - m_bot).abs() <= tol {
            return Some((2, true));
        }
        return None;
    }

    // 2. 主视口四边裁切线命中
    if pt_in(lay.stage_rect, fx, fy) {
        let (ox, oy) = editor.stage_image_origin(&lay, disp_w, disp_h);
        let top_y = oy + (editor.crop.top_row as f32 / fh) * disp_h;
        let bot_y = oy + (editor.crop.bottom_row as f32 / fh) * disp_h;
        let left_x = ox + (editor.crop.left_col as f32 / fw) * disp_w;
        let right_x = ox + (editor.crop.right_col as f32 / fw) * disp_w;
        if fx >= left_x - tol && fx <= right_x + tol {
            if (fy - top_y).abs() <= tol {
                return Some((1, false));
            }
            if (fy - bot_y).abs() <= tol {
                return Some((2, false));
            }
        }
        if fy >= top_y - tol && fy <= bot_y + tol {
            if (fx - left_x).abs() <= tol {
                return Some((3, false));
            }
            if (fx - right_x).abs() <= tol {
                return Some((4, false));
            }
        }
    }
    None
}

fn scrub_minimap_to_y(g: &mut ScrollCaptureEditorWindow, fy: f32) {
    let Some(ref img) = g.source_image else {
        return;
    };
    let ih = img.height() as i32;
    let (lay, _, _, _, _) = g.stage_metrics();
    let row = map_minimap_y_to_image_row(fy, lay.minimap_image_rect, ih);
    let target_y = (row as f32) * g.zoom - lay.stage_rect.height() * 0.5;
    g.scroll_y = target_y.clamp(0.0, g.max_scroll_y());
}

unsafe extern "system" fn scroll_editor_wnd_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    match msg {
        WM_ERASEBKGND => LRESULT(1),
        WM_SYSCOMMAND => {
            let cmd = (wparam.0 & 0xFFF0) as u32;
            if cmd == SC_KEYMENU || cmd == SC_CONTEXTHELP {
                return LRESULT(0);
            }
            unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) }
        }
        WM_MENUCHAR => LRESULT((MNC_CLOSE << 16) as isize),
        WM_HELP => LRESULT(1),
        WM_NCCALCSIZE => {
            if wparam.0 != 0 && lparam.0 != 0 {
                unsafe {
                    let params = &mut *(lparam.0 as *mut NCCALCSIZE_PARAMS);
                    if IsZoomed(hwnd).as_bool() {
                        let mon = MonitorFromRect(&params.rgrc[0], MONITOR_DEFAULTTONEAREST);
                        let mut mi = MONITORINFO {
                            cbSize: size_of::<MONITORINFO>() as u32,
                            ..Default::default()
                        };
                        if GetMonitorInfoW(mon, &mut mi).as_bool() {
                            params.rgrc[0] = mi.rcWork;
                        }
                    }
                }
            }
            LRESULT(0)
        }
        WM_GETMINMAXINFO => {
            if lparam.0 != 0 {
                let s = ScrollCaptureEditorWindow::global()
                    .try_lock()
                    .map(|g| g.dpi_scale.max(1.0))
                    .unwrap_or(1.0);
                unsafe {
                    let mmi = &mut *(lparam.0 as *mut MINMAXINFO);
                    mmi.ptMinTrackSize.x = (MIN_EDITOR_W_DIP as f32 * s).round() as i32;
                    mmi.ptMinTrackSize.y = (MIN_EDITOR_H_DIP as f32 * s).round() as i32;
                    let mon = MonitorFromWindow(hwnd, MONITOR_DEFAULTTONEAREST);
                    let mut mi = MONITORINFO {
                        cbSize: size_of::<MONITORINFO>() as u32,
                        ..Default::default()
                    };
                    if GetMonitorInfoW(mon, &mut mi).as_bool() {
                        mmi.ptMaxPosition.x = mi.rcWork.left - mi.rcMonitor.left;
                        mmi.ptMaxPosition.y = mi.rcWork.top - mi.rcMonitor.top;
                        mmi.ptMaxSize.x = mi.rcWork.right - mi.rcWork.left;
                        mmi.ptMaxSize.y = mi.rcWork.bottom - mi.rcWork.top;
                    }
                }
                return LRESULT(0);
            }
            unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) }
        }
        WM_NCHITTEST => {
            let sx = (lparam.0 & 0xFFFF) as i16 as i32;
            let sy = ((lparam.0 >> 16) & 0xFFFF) as i16 as i32;
            let mut wr = RECT::default();
            let _ = unsafe { GetWindowRect(hwnd, &mut wr) };
            let zoomed = unsafe { IsZoomed(hwnd).as_bool() };
            let s = ScrollCaptureEditorWindow::global()
                .try_lock()
                .map(|g| g.dpi_scale.max(1.0))
                .unwrap_or(1.0);
            if !zoomed {
                let edge = (6.0 * s).round() as i32;
                let corner = (10.0 * s).round() as i32;
                let (ol, or_, ot, ob) = (
                    sx - wr.left < edge,
                    wr.right - sx < edge,
                    sy - wr.top < edge,
                    wr.bottom - sy < edge,
                );
                let (nl, nr, nt, nb) = (
                    sx - wr.left < corner,
                    wr.right - sx < corner,
                    sy - wr.top < corner,
                    wr.bottom - sy < corner,
                );
                if nt && nl && (ot || ol) {
                    return LRESULT(HTTOPLEFT as isize);
                }
                if nt && nr && (ot || or_) {
                    return LRESULT(HTTOPRIGHT as isize);
                }
                if nb && nl && (ob || ol) {
                    return LRESULT(HTBOTTOMLEFT as isize);
                }
                if nb && nr && (ob || or_) {
                    return LRESULT(HTBOTTOMRIGHT as isize);
                }
                if ol {
                    return LRESULT(HTLEFT as isize);
                }
                if or_ {
                    return LRESULT(HTRIGHT as isize);
                }
                if ot {
                    return LRESULT(HTTOP as isize);
                }
                if ob {
                    return LRESULT(HTBOTTOM as isize);
                }
            }
            let mut cpt = POINT { x: sx, y: sy };
            let _ = unsafe { ScreenToClient(hwnd, &mut cpt) };
            if let Ok(mut g) = ScrollCaptureEditorWindow::global().try_lock() {
                let (lay, _, _, _, _) = g.stage_metrics();
                if pt_in(lay.top_header_rect, cpt.x as f32, cpt.y as f32) {
                    let btns = g.buttons_cached(&lay);
                    if !btns.iter().any(|b| pt_in(b.rect, cpt.x as f32, cpt.y as f32)) {
                        return LRESULT(HTCAPTION as isize);
                    }
                }
            }
            LRESULT(HTCLIENT as isize)
        }
        WM_NCACTIVATE | WM_NCPAINT | WM_DWMCOMPOSITIONCHANGED => {
            if let Some(res) = handle_overlay_nc_message(hwnd, msg, wparam, lparam) {
                return res;
            }
            unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) }
        }
        WM_SIZE => {
            let w = (lparam.0 & 0xFFFF) as i16 as i32;
            let h = ((lparam.0 >> 16) & 0xFFFF) as i16 as i32;
            let mut wr = RECT::default();
            let _ = unsafe { GetWindowRect(hwnd, &mut wr) };
            let zoomed = unsafe { IsZoomed(hwnd).as_bool() };
            let snap = OverlayThemeHub::global().snapshot();
            let s = ScrollCaptureEditorWindow::global()
                .try_lock()
                .map(|mut g| {
                    g.maximized = zoomed;
                    if wr.right > wr.left && wr.bottom > wr.top {
                        g.window_rect = RectI::new(wr.left, wr.top, wr.right, wr.bottom);
                    }
                    if g.fit_mode {
                        g.recompute_fit_zoom();
                    } else {
                        g.clamp_scroll();
                    }
                    g.dpi_scale.max(1.0)
                })
                .unwrap_or(1.0);
            let rad = if zoomed { 0 } else { (10.0 * s).round() as i32 };
            let _ = apply_overlay_rounded_corners(hwnd, w.max(1), h.max(1), rad);
            DwmBackdropCache::global().sync_window(hwnd, &snap);
            SCROLL_EDITOR_SURFACES.with(|cell| {
                if let Some(surf) = cell.borrow_mut().get_mut(&(hwnd.0 as isize)) {
                    surf.resize(w.max(1) as u32, h.max(1) as u32, 96);
                }
            });
            invalidate(hwnd);
            LRESULT(0)
        }
        WM_DPICHANGED => {
            let new_dpi = (wparam.0 & 0xFFFF) as u32;
            let new_s = if new_dpi > 0 {
                (new_dpi as f32 / 96.0).clamp(1.0, 4.0)
            } else {
                1.0
            };
            if lparam.0 != 0 {
                let sr = unsafe { *(lparam.0 as *const RECT) };
                let sw = (sr.right - sr.left).max(1);
                let sh = (sr.bottom - sr.top).max(1);
                unsafe {
                    let _ = SetWindowPos(hwnd, None, sr.left, sr.top, sw, sh, SWP_NOZORDER | SWP_NOACTIVATE);
                }
                if let Ok(mut g) = ScrollCaptureEditorWindow::global().try_lock() {
                    g.dpi_scale = new_s;
                    g.window_rect = RectI::new(sr.left, sr.top, sr.right, sr.bottom);
                }
                let _ = apply_overlay_rounded_corners(hwnd, sw, sh, (10.0 * new_s).round() as i32);
                SCROLL_EDITOR_SURFACES.with(|cell| {
                    if let Some(surf) = cell.borrow_mut().get_mut(&(hwnd.0 as isize)) {
                        surf.resize(sw as u32, sh as u32, 96);
                    }
                });
            }
            let snap = OverlayThemeHub::global().refresh_local_environment();
            DwmBackdropCache::global().sync_window(hwnd, &snap);
            invalidate(hwnd);
            LRESULT(0)
        }
        WM_THEMECHANGED | WM_SETTINGCHANGE => {
            let snap = OverlayThemeHub::global().refresh_local_environment();
            DwmBackdropCache::global().sync_window(hwnd, &snap);
            invalidate(hwnd);
            LRESULT(0)
        }
        WM_PAINT => {
            SCROLL_EDITOR_PACER
                .with(|p| p.borrow_mut().on_paint_started(hwnd, TIMER_EDITOR_PACING_TAIL));
            let mut ps = PAINTSTRUCT::default();
            unsafe {
                let _ = BeginPaint(hwnd, &mut ps);
            }
            render_editor_surface(hwnd);
            unsafe {
                let _ = EndPaint(hwnd, &ps);
            }
            LRESULT(0)
        }
        WM_TIMER if wparam.0 == TIMER_EDITOR_PACING_TAIL => {
            SCROLL_EDITOR_PACER
                .with(|p| p.borrow_mut().on_tail_timer(hwnd, TIMER_EDITOR_PACING_TAIL));
            LRESULT(0)
        }
        WM_SETCURSOR => {
            if (lparam.0 & 0xFFFF) as u16 as u32 == HTCLIENT {
                let mut pt_cur = POINT::default();
                let mut cid = IDC_ARROW;
                if unsafe { GetCursorPos(&mut pt_cur).is_ok() && ScreenToClient(hwnd, &mut pt_cur).as_bool() }
                    && let Ok(g) = ScrollCaptureEditorWindow::global().try_lock()
                {
                    let fx = pt_cur.x as f32;
                    let fy = pt_cur.y as f32;
                    if g.hover_btn.is_some() {
                        cid = IDC_HAND;
                    } else if let Some((edge, _)) = hit_test_crop_edge(&g, fx, fy) {
                        cid = if edge <= 2 { IDC_SIZENS } else { IDC_SIZEWE };
                    } else {
                        let (lay, _, _, _, _) = g.stage_metrics();
                        if pt_in(lay.minimap_panel_rect, fx, fy) {
                            cid = IDC_HAND;
                        } else if pt_in(lay.stage_rect, fx, fy) {
                            cid = IDC_SIZEALL;
                        }
                    }
                }
                if let Ok(cur) = unsafe { LoadCursorW(None, cid) } {
                    unsafe {
                        let _ = SetCursor(Some(cur));
                    }
                }
                return LRESULT(1);
            }
            unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) }
        }
        WM_MOUSEWHEEL => {
            let delta = ((wparam.0 >> 16) as i16) as f32;
            let ctrl = unsafe { (GetKeyState(VK_CONTROL.0 as i32) as u16 & 0x8000) != 0 };
            if let Ok(mut g) = ScrollCaptureEditorWindow::global().lock() {
                if ctrl {
                    let factor = if delta > 0.0 { 1.14 } else { 1.0 / 1.14 };
                    let next = g.zoom * factor;
                    g.set_zoom(next, false);
                } else {
                    let step = -(delta / 120.0) * 96.0 * g.dpi_scale.max(1.0);
                    g.scroll_y = (g.scroll_y + step).clamp(0.0, g.max_scroll_y());
                }
                invalidate(hwnd);
            }
            LRESULT(0)
        }
        WM_LBUTTONDBLCLK => {
            let fx = (lparam.0 & 0xFFFF) as i16 as f32;
            let fy = ((lparam.0 >> 16) & 0xFFFF) as i16 as f32;
            if let Ok(mut g) = ScrollCaptureEditorWindow::global().lock() {
                let (lay, _, _, _, _) = g.stage_metrics();
                if pt_in(lay.stage_rect, fx, fy) {
                    if g.fit_mode {
                        g.set_zoom(1.0, false);
                    } else {
                        g.recompute_fit_zoom();
                    }
                    invalidate(hwnd);
                } else if pt_in(lay.top_header_rect, fx, fy) {
                    execute_editor_button(&mut g, hwnd, EditorBtnId::WinMax);
                }
            }
            LRESULT(0)
        }
        WM_LBUTTONDOWN => {
            let fx = (lparam.0 & 0xFFFF) as i16 as f32;
            let fy = ((lparam.0 >> 16) & 0xFFFF) as i16 as f32;
            let (need_capture, need_invalidate) =
                if let Ok(mut g) = ScrollCaptureEditorWindow::global().lock() {
                    let (lay, _, _, _, _) = g.stage_metrics();
                    let btns = build_editor_buttons(&g, &lay);
                    if let Some(b) = btns.iter().find(|b| b.enabled && pt_in(b.rect, fx, fy)) {
                        g.pressed_btn = Some(b.id);
                        (true, true)
                    } else if let Some((edge, in_mini)) = hit_test_crop_edge(&g, fx, fy) {
                        g.drag_kind = EditorDragKind::CropEdge(edge);
                        g.drag_in_minimap = in_mini;
                        (true, false)
                    } else if pt_in(lay.minimap_panel_rect, fx, fy) {
                        g.drag_kind = EditorDragKind::MinimapScrub;
                        scrub_minimap_to_y(&mut g, fy);
                        (true, true)
                    } else if pt_in(lay.stage_rect, fx, fy) {
                        g.drag_kind = EditorDragKind::PanStage;
                        g.drag_start_x = fx;
                        g.drag_start_y = fy;
                        g.drag_orig_scroll_x = g.scroll_x;
                        g.drag_orig_scroll_y = g.scroll_y;
                        (true, false)
                    } else {
                        (false, false)
                    }
                } else {
                    (false, false)
                };
            if need_capture {
                unsafe {
                    let _ = SetCapture(hwnd);
                }
            }
            if need_invalidate {
                invalidate(hwnd);
            }
            LRESULT(0)
        }
        WM_MOUSEMOVE => {
            let (_latest_w, latest_l) =
                coalesce_pending_mouse_moves(hwnd, wparam, lparam, DEFAULT_MAX_MOUSEMOVE_COALESCE);
            let fx = (latest_l.0 & 0xFFFF) as i16 as f32;
            let fy = ((latest_l.0 >> 16) & 0xFFFF) as i16 as f32;
            unsafe {
                let mut tme = TRACKMOUSEEVENT {
                    cbSize: size_of::<TRACKMOUSEEVENT>() as u32,
                    dwFlags: TME_LEAVE,
                    hwndTrack: hwnd,
                    dwHoverTime: 0,
                };
                let _ = TrackMouseEvent(&mut tme);
            }
            if let Ok(mut g) = ScrollCaptureEditorWindow::global().lock() {
                match g.drag_kind {
                    EditorDragKind::PanStage => {
                        g.scroll_x = g.drag_orig_scroll_x - (fx - g.drag_start_x);
                        g.scroll_y = g.drag_orig_scroll_y - (fy - g.drag_start_y);
                        g.clamp_scroll();
                        invalidate_paced(hwnd);
                        return LRESULT(0);
                    }
                    EditorDragKind::MinimapScrub => {
                        scrub_minimap_to_y(&mut g, fy);
                        invalidate_paced(hwnd);
                        return LRESULT(0);
                    }
                    EditorDragKind::CropEdge(edge) => {
                        if let Some((fw, fh)) = g
                            .source_image
                            .as_ref()
                            .map(|i| (i.width() as i32, i.height() as i32))
                        {
                            let (lay, disp_w, disp_h, _, _) = g.stage_metrics();
                            let mut cand = g.crop;
                            if g.drag_in_minimap {
                                let row = map_minimap_y_to_image_row(fy, lay.minimap_image_rect, fh);
                                if edge == 1 {
                                    cand.top_row = row;
                                } else {
                                    cand.bottom_row = row;
                                }
                            } else {
                                let (ox, oy) = g.stage_image_origin(&lay, disp_w, disp_h);
                                match edge {
                                    1 => cand.top_row = (((fy - oy) / disp_h.max(1.0)) * fh as f32).round() as i32,
                                    2 => cand.bottom_row = (((fy - oy) / disp_h.max(1.0)) * fh as f32).round() as i32,
                                    3 => cand.left_col = (((fx - ox) / disp_w.max(1.0)) * fw as f32).round() as i32,
                                    4 => cand.right_col = (((fx - ox) / disp_w.max(1.0)) * fw as f32).round() as i32,
                                    _ => {}
                                }
                            }
                            g.crop = clamp_scroll_crop_range(cand, fw, fh, MIN_CROP_DIMENSION_PX, edge);
                            invalidate_paced(hwnd);
                        }
                        return LRESULT(0);
                    }
                    EditorDragKind::None => {}
                }
                let (lay, _, _, _, _) = g.stage_metrics();
                let next_hov = g
                    .buttons_cached(&lay)
                    .iter()
                    .find(|b| b.enabled && pt_in(b.rect, fx, fy))
                    .map(|b| b.id);
                if next_hov != g.hover_btn {
                    g.hover_btn = next_hov;
                    invalidate_paced(hwnd);
                }
            }
            LRESULT(0)
        }
        WM_MOUSELEAVE => {
            if let Ok(mut g) = ScrollCaptureEditorWindow::global().lock()
                && g.hover_btn.is_some()
            {
                g.hover_btn = None;
                invalidate(hwnd);
            }
            LRESULT(0)
        }
        WM_CAPTURECHANGED => {
            if let Ok(mut g) = ScrollCaptureEditorWindow::global().try_lock()
                && (g.drag_kind != EditorDragKind::None || g.pressed_btn.is_some())
            {
                g.drag_kind = EditorDragKind::None;
                g.pressed_btn = None;
                invalidate(hwnd);
            }
            LRESULT(0)
        }
        WM_LBUTTONUP => {
            let fx = (lparam.0 & 0xFFFF) as i16 as f32;
            let fy = ((lparam.0 >> 16) & 0xFFFF) as i16 as f32;
            // 先取出按压按钮并释锁再调 ReleaseCapture()，避免同步 WM_CAPTURECHANGED 抢先清空 pressed_btn
            let pressed = ScrollCaptureEditorWindow::global().lock().ok().and_then(|mut g| {
                g.drag_kind = EditorDragKind::None;
                g.pressed_btn.take()
            });
            unsafe {
                let _ = ReleaseCapture();
            }
            if let Some(pressed) = pressed
                && let Ok(mut g) = ScrollCaptureEditorWindow::global().lock()
            {
                let (lay, _, _, _, _) = g.stage_metrics();
                let btns = build_editor_buttons(&g, &lay);
                let released = btns
                    .iter()
                    .find(|b| b.enabled && pt_in(b.rect, fx, fy))
                    .map(|b| b.id);
                if released == Some(pressed) {
                    execute_editor_button(&mut g, hwnd, pressed);
                } else {
                    invalidate(hwnd);
                }
            }
            LRESULT(0)
        }
        WM_KEYDOWN => {
            let vk = wparam.0 as u16;
            let ctrl = unsafe { (GetKeyState(VK_CONTROL.0 as i32) as u16 & 0x8000) != 0 };
            if let Ok(mut g) = ScrollCaptureEditorWindow::global().lock() {
                if vk == VK_ESCAPE.0 {
                    g.close();
                } else if vk == VK_RETURN.0 {
                    g.action_confirm();
                } else if ctrl && vk == b'C' as u16 {
                    g.action_copy(false);
                    invalidate(hwnd);
                } else if ctrl && vk == b'S' as u16 {
                    g.action_save_as();
                } else if ctrl && vk == b'T' as u16 {
                    g.action_pin();
                } else if ctrl && vk == b'E' as u16 {
                    g.action_annotate();
                }
            }
            LRESULT(0)
        }
        WM_CLOSE => {
            if let Ok(mut g) = ScrollCaptureEditorWindow::global().lock() {
                g.close();
            }
            LRESULT(0)
        }
        WM_DESTROY => {
            SCROLL_EDITOR_PACER
                .with(|p| p.borrow_mut().reset(hwnd, TIMER_EDITOR_PACING_TAIL));
            release_editor_surface(hwnd);
            DwmBackdropCache::global().forget_window(hwnd);
            LRESULT(0)
        }
        _ => unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) },
    }
}

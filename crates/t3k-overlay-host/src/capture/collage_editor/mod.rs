//! `capture/collage_editor` — 原生 Direct2D 拼图工作台 (`Tools3000_CollageEditorWindow`)。
//!
//! 集成 `t3k_capture_scroll::{CollageLayoutEngine, CollageLayoutMode, CollageStyleOptions}`：
//! - 标准可调大小无边框原生窗口 (`WS_OVERLAPPEDWINDOW | WS_CLIPCHILDREN`, 最小 `680x480`, 默认 `1040x720`)；
//! - 动态 `dwmapi.dll` `DwmExtendFrameIntoClientArea` + 4 参数圆角双保险 + `HwndRenderSurface` ClearType；
//! - Windows WIC (`CLSID_WICImagingFactory` -> `GUID_WICPixelFormat32bppBGRA`) 零新增依赖多格式解码；
//! - 所有文件选择/保存一律委托 P4 `"shell-dialog"` Worker，零进程内 Shell 对话框注入。

pub mod export;
pub mod input;
pub mod render;

use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
use std::ffi::c_void;
use std::mem::size_of;
use std::path::Path;
use std::ptr::null;
use std::sync::{Mutex, OnceLock};

use serde_json::json;
use t3k_capture_scroll::{
    collage::MAX_COLLAGE_TILES, CollageBackgroundStyle, CollageLayoutEngine, CollageLayoutMode,
    CollageLayoutResult, CollageStyleOptions, CollageTileItem, FreeformSnapGuide,
};
use t3k_graphics::{GlassBackdropContext, ImageBuf, PixelFormat, RectF, RectI};
use windows::Win32::Foundation::{GENERIC_READ, HWND, POINT, RPC_E_CHANGED_MODE};
use windows::Win32::Graphics::Direct2D::ID2D1RenderTarget;
use windows::Win32::Graphics::Gdi::{
    GetMonitorInfoW, InvalidateRect, MONITOR_DEFAULTTONEAREST, MONITORINFO, MonitorFromPoint,
};
use windows::Win32::Graphics::Imaging::{
    CLSID_WICImagingFactory, GUID_WICPixelFormat32bppBGRA, IWICBitmapSource, IWICImagingFactory,
    WICBitmapDitherTypeNone, WICBitmapPaletteTypeCustom, WICDecodeMetadataCacheOnLoad,
};
use windows::Win32::System::Com::{
    CLSCTX_INPROC_SERVER, COINIT_APARTMENTTHREADED, CoCreateInstance, CoInitializeEx,
    CoUninitialize,
};
use windows::Win32::System::LibraryLoader::{GetModuleHandleW, GetProcAddress, LoadLibraryW};
use windows::Win32::System::Threading::GetCurrentThreadId;
use windows::Win32::UI::Controls::MARGINS;
use windows::Win32::UI::Input::Ime::{HIMC, ImmAssociateContextEx};
use windows::Win32::UI::Shell::DragAcceptFiles;
use windows::Win32::UI::WindowsAndMessaging::{
    CS_DBLCLKS, CreateWindowExW, DestroyWindow, GetCursorPos, GetWindowThreadProcessId, IDC_ARROW,
    IsWindow, KillTimer, LoadCursorW, RegisterClassExW, SW_HIDE, SW_SHOWNORMAL, SWP_FRAMECHANGED,
    SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOSIZE, SWP_NOZORDER, SetForegroundWindow, SetWindowPos,
    SetWindowTextW, ShowWindow, WNDCLASSEXW, WS_CLIPCHILDREN, WS_EX_ACCEPTFILES, WS_EX_APPWINDOW,
    WS_OVERLAPPEDWINDOW,
};
use windows::core::{HRESULT, Interface, PCSTR, PCWSTR};

use crate::ipc_client::OverlayIpcClient;
use crate::native_win::{
    compute_effective_ui_scale, compute_effective_ui_scale_for_point, now_epoch_ms,
    query_primary_work_area, to_wide_null, with_overlay_gfx, write_image_to_clipboard_dib,
};
use crate::render::d2d::{HwndRenderSurface, SharedGraphics};
use crate::render::frame_pacer::with_dcomp_noredir_if_preferred;
use crate::surface_host::{mark_window_hidden, mark_window_visible};
use crate::theme_sync::{DwmBackdropCache, OverlayThemeHub, apply_overlay_rounded_corners};

use self::render::{
    CollageBtnId, CollageStageLayout, CollageStageLayoutKey, TileHoverAction,
    compute_stage_layout, compute_stage_layout_key, draw_collage_editor_scene_d2d,
    draw_collage_editor_scene_d2d_cached, release_collage_bitmap_cache, retain_collage_bitmap_keys,
};

pub const CLASS_COLLAGE_EDITOR: &str = "Tools3000_CollageEditorWindow";
const DEFAULT_WIN_DIP_W: i32 = 1040;
const DEFAULT_WIN_DIP_H: i32 = 720;
const MAX_IMAGE_FILE_BYTES: u64 = 64 * 1024 * 1024;

thread_local! {
    static COLLAGE_CLASS_REGISTERED: RefCell<HashSet<String>> = RefCell::new(HashSet::new());
    static COLLAGE_SURFACES: RefCell<HashMap<isize, HwndRenderSurface>> = RefCell::new(HashMap::new());
}

type FnDwmExtendFrameIntoClientArea = unsafe extern "system" fn(HWND, *const MARGINS) -> HRESULT;

fn dyn_dwm_extend_frame_bottom_1px(hwnd: HWND) {
    let dll_w = to_wide_null("dwmapi.dll");
    let module = unsafe {
        GetModuleHandleW(PCWSTR(dll_w.as_ptr()))
            .or_else(|_| LoadLibraryW(PCWSTR(dll_w.as_ptr())))
            .ok()
    };
    let Some(module) = module else {
        return;
    };
    let Some(proc) = (unsafe {
        GetProcAddress(module, PCSTR(c"DwmExtendFrameIntoClientArea".as_ptr().cast()))
    }) else {
        return;
    };
    let func: FnDwmExtendFrameIntoClientArea = unsafe { std::mem::transmute(proc) };
    let margins = MARGINS {
        cxLeftWidth: 0,
        cxRightWidth: 0,
        cyTopHeight: 0,
        cyBottomHeight: 1,
    };
    unsafe {
        let _ = func(hwnd, &margins);
    }
}

struct ComInitGuard {
    should_uninit: bool,
}

impl ComInitGuard {
    fn enter() -> Self {
        let hr = unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED) };
        let should_uninit = hr.is_ok() && hr != RPC_E_CHANGED_MODE;
        Self { should_uninit }
    }
}

impl Drop for ComInitGuard {
    fn drop(&mut self) {
        if self.should_uninit {
            unsafe { CoUninitialize() };
        }
    }
}

/// 通过 Windows WIC (`CLSID_WICImagingFactory` -> `GUID_WICPixelFormat32bppBGRA`) 多格式解码本地图片。
/// 支持 PNG / JPEG / BMP / WebP / TIFF / GIF；对 0 字节或损坏文件安全返回 `None`。
pub fn decode_image_file_wic(path: &str) -> Option<ImageBuf> {
    let p = Path::new(path);
    let meta = std::fs::metadata(p).ok()?;
    if !meta.is_file() || meta.len() == 0 || meta.len() > MAX_IMAGE_FILE_BYTES {
        return None;
    }
    let _com = ComInitGuard::enter();
    let wide = to_wide_null(path);
    unsafe {
        let factory: IWICImagingFactory =
            CoCreateInstance(&CLSID_WICImagingFactory, None, CLSCTX_INPROC_SERVER).ok()?;
        let decoder = factory
            .CreateDecoderFromFilename(
                PCWSTR(wide.as_ptr()),
                None,
                GENERIC_READ,
                WICDecodeMetadataCacheOnLoad,
            )
            .ok()?;
        let frame = decoder.GetFrame(0).ok()?;
        let mut w = 0u32;
        let mut h = 0u32;
        frame.GetSize(&mut w, &mut h).ok()?;
        if w == 0 || h == 0 || w > 12_000 || h > 12_000 {
            return None;
        }
        let converter = factory.CreateFormatConverter().ok()?;
        let src: IWICBitmapSource = frame.cast().ok()?;
        converter
            .Initialize(
                &src,
                &GUID_WICPixelFormat32bppBGRA,
                WICBitmapDitherTypeNone,
                None,
                0.0,
                WICBitmapPaletteTypeCustom,
            )
            .ok()?;
        let mut img = ImageBuf::new_zeroed(w, h, PixelFormat::Bgra8Straight)?;
        let stride = img.stride() as u32;
        converter
            .CopyPixels(null(), stride, img.as_bytes_mut())
            .ok()?;
        Some(img)
    }
}

pub struct CollageEditorWindow {
    pub hwnd_raw: usize,
    pub visible: bool,
    pub window_rect: RectI,
    pub tiles: Vec<CollageTileItem>,
    pub tile_cache_ids: Vec<u64>,
    pub(crate) next_tile_cache_id: u64,
    pub(crate) cached_stage_layout: Option<(CollageStageLayoutKey, CollageStageLayout)>,
    pub options: CollageStyleOptions,
    pub last_layout: Option<CollageLayoutResult>,
    pub dpi_scale: f32,
    pub maximized: bool,
    pub view_zoom: f32,
    pub view_pan_x: f32,
    pub view_pan_y: f32,
    pub hover_btn: Option<CollageBtnId>,
    pub pressed_btn: Option<CollageBtnId>,
    pub hover_tile: Option<usize>,
    pub selected_tile: Option<usize>,
    pub hover_action: TileHoverAction,
    pub dragging_tile: Option<usize>,
    pub resizing_tile: Option<usize>,
    pub panning: bool,
    pub pan_start_x: f32,
    pub pan_start_y: f32,
    pub pan_orig_x: f32,
    pub pan_orig_y: f32,
    pub drag_start_x: f32,
    pub drag_start_y: f32,
    pub drag_orig_free_x: f32,
    pub drag_orig_free_y: f32,
    pub drag_orig_scale: f32,
    pub free_drag_locked: bool,
    pub locked_scale: f32,
    pub locked_origin_x: f32,
    pub locked_origin_y: f32,
    pub locked_free_shift_x: i32,
    pub locked_free_shift_y: i32,
    pub locked_down_scale: f64,
    pub drag_hover_tile: Option<usize>,
    pub snap_guides: Vec<FreeformSnapGuide>,
    pub generation_token: u64,
    pub waiting_capture_return: bool,
    pub toast_text: String,
    pub toast_until_ms: u64,
}

impl Default for CollageEditorWindow {
    fn default() -> Self {
        Self {
            hwnd_raw: 0,
            visible: false,
            window_rect: RectI::new(120, 80, 1160, 800),
            tiles: Vec::new(),
            tile_cache_ids: Vec::new(),
            next_tile_cache_id: 1,
            cached_stage_layout: None,
            options: CollageStyleOptions::default(),
            last_layout: None,
            dpi_scale: 1.0,
            maximized: false,
            view_zoom: 1.0,
            view_pan_x: 0.0,
            view_pan_y: 0.0,
            hover_btn: None,
            pressed_btn: None,
            hover_tile: None,
            selected_tile: None,
            hover_action: TileHoverAction::default(),
            dragging_tile: None,
            resizing_tile: None,
            panning: false,
            pan_start_x: 0.0,
            pan_start_y: 0.0,
            pan_orig_x: 0.0,
            pan_orig_y: 0.0,
            drag_start_x: 0.0,
            drag_start_y: 0.0,
            drag_orig_free_x: 0.0,
            drag_orig_free_y: 0.0,
            drag_orig_scale: 1.0,
            free_drag_locked: false,
            locked_scale: 1.0,
            locked_origin_x: 0.0,
            locked_origin_y: 0.0,
            locked_free_shift_x: 0,
            locked_free_shift_y: 0,
            locked_down_scale: 1.0,
            drag_hover_tile: None,
            snap_guides: Vec::new(),
            generation_token: 0,
            waiting_capture_return: false,
            toast_text: String::new(),
            toast_until_ms: 0,
        }
    }
}

/// 脱锁后需要执行的拼图窗口关闭载荷（杜绝持 `CollageEditorWindow::global()` 锁期间调 `DestroyWindow`/`ShowWindow` 引发同线程死锁）。
#[derive(Debug, Clone, Copy, Default)]
pub struct CollagePendingWinClose {
    pub hwnd_raw: usize,
}

impl CollageEditorWindow {
    pub fn global() -> &'static Mutex<Self> {
        static INST: OnceLock<Mutex<CollageEditorWindow>> = OnceLock::new();
        INST.get_or_init(|| Mutex::new(CollageEditorWindow::default()))
    }

    fn alloc_tile_cache_id(&mut self) -> u64 {
        let id = self.next_tile_cache_id.max(1);
        self.next_tile_cache_id = id.wrapping_add(1).max(1);
        id
    }

    /// 获取或惰性刷新缓存的舞台与按钮布局（消灭 1000Hz `WM_MOUSEMOVE` / `WM_NCHITTEST` 每像素 25 次 `String` 堆分配）。
    pub fn stage_layout_cached(&mut self, w: f32, h: f32) -> &CollageStageLayout {
        let key = compute_stage_layout_key(w, h, self.dpi_scale, self);
        let hit = self
            .cached_stage_layout
            .as_ref()
            .is_some_and(|(k, _)| *k == key);
        if !hit {
            let layout = compute_stage_layout(w, h, self.dpi_scale, self);
            self.cached_stage_layout = Some((key, layout));
        }
        &self.cached_stage_layout.as_ref().expect("cached layout").1
    }

    /// 纯状态打开：完成瓦片初始化与布局计算，绝不在持锁期调用任何 Win32 创窗/显窗 API。
    pub fn prepare_open_with_tiles(&mut self, images: Vec<ImageBuf>, mode: CollageLayoutMode) {
        self.generation_token = self.generation_token.wrapping_add(1);
        let total_incoming = images.len();
        self.tiles = images
            .into_iter()
            .take(MAX_COLLAGE_TILES)
            .map(CollageTileItem::new)
            .collect();
        self.tile_cache_ids.clear();
        self.tile_cache_ids.reserve(self.tiles.len());
        for _ in 0..self.tiles.len() {
            let id = self.alloc_tile_cache_id();
            self.tile_cache_ids.push(id);
        }
        self.cached_stage_layout = None;
        self.options.mode = mode;
        self.visible = true;
        self.view_zoom = 1.0;
        self.view_pan_x = 0.0;
        self.view_pan_y = 0.0;
        self.hover_btn = None;
        self.pressed_btn = None;
        self.hover_tile = None;
        self.selected_tile = None;
        self.dragging_tile = None;
        self.resizing_tile = None;
        self.panning = false;
        self.drag_hover_tile = None;
        self.free_drag_locked = false;
        self.locked_free_shift_x = 0;
        self.locked_free_shift_y = 0;
        self.locked_down_scale = 1.0;
        self.snap_guides.clear();
        self.waiting_capture_return = false;
        if total_incoming > MAX_COLLAGE_TILES {
            self.show_limit_reached_toast();
        }
        if mode == CollageLayoutMode::Freeform {
            self.ensure_freeform_positions_initialized();
        }
        self.recompute_layout();
    }

    /// 供独立非全局实例测试复用；运行期全局单例必须优先走 `open_collage_editor_unlocked`。
    pub fn open_with_tiles(&mut self, images: Vec<ImageBuf>, mode: CollageLayoutMode) {
        self.prepare_open_with_tiles(images, mode);
        let _ = self.render_window();
    }

    pub fn show_limit_reached_toast(&mut self) {
        let msg = crate::overlay_i18n::OverlayI18n::global().tr_fmt(
            "最多支持 {0} 张图片，已达拼图上限",
            "Maximum {0} images reached",
            &[&MAX_COLLAGE_TILES.to_string()],
        );
        self.show_toast(msg);
    }

    pub fn append_tiles_with_report(&mut self, images: Vec<ImageBuf>) -> (usize, usize) {
        let mut added = 0usize;
        let mut truncated = 0usize;
        for img in images {
            if self.tiles.len() >= MAX_COLLAGE_TILES {
                truncated += 1;
                continue;
            }
            self.tiles.push(CollageTileItem::new(img));
            let id = self.alloc_tile_cache_id();
            self.tile_cache_ids.push(id);
            added += 1;
        }
        if truncated > 0 {
            self.show_limit_reached_toast();
        }
        if added > 0 {
            if self.options.mode == CollageLayoutMode::Freeform {
                self.ensure_freeform_positions_initialized();
            }
            self.recompute_layout();
        }
        (added, truncated)
    }

    pub fn append_tiles(&mut self, images: Vec<ImageBuf>) {
        let _ = self.append_tiles_with_report(images);
    }

    /// 移除指定索引图块并同步回收对应 GPU 纹理缓存键（保证至少保留 1 张）。
    pub fn remove_tile_at(&mut self, index: usize) -> bool {
        if self.tiles.len() <= 1 || index >= self.tiles.len() {
            return false;
        }
        self.tiles.remove(index);
        if index < self.tile_cache_ids.len() {
            self.tile_cache_ids.remove(index);
            retain_collage_bitmap_keys(&self.tile_cache_ids);
        }
        if self.hover_tile == Some(index) {
            self.hover_tile = None;
        } else if let Some(hi) = self.hover_tile
            && hi > index
        {
            self.hover_tile = Some(hi - 1);
        }
        if self.selected_tile == Some(index) {
            self.selected_tile = None;
        } else if let Some(si) = self.selected_tile
            && si > index
        {
            self.selected_tile = Some(si - 1);
        }
        self.recompute_layout();
        true
    }

    /// 非自由模式拖拽插入重排（移除 `src` 后插入到 `dst`，保持其余卡片相对顺序不变）。
    pub fn reorder_tile_insert(&mut self, src: usize, dst: usize) -> bool {
        if src == dst || src >= self.tiles.len() || dst >= self.tiles.len() {
            return false;
        }
        let moved = self.tiles.remove(src);
        self.tiles.insert(dst, moved);
        if self.tile_cache_ids.len() == self.tiles.len() {
            let moved_id = self.tile_cache_ids.remove(src);
            self.tile_cache_ids.insert(dst, moved_id);
        }
        self.selected_tile = Some(dst);
        true
    }

    /// 锁定自由画布拖拽/缩放的坐标基准，彻底消除每帧重算包络导致的画布跳动。
    pub fn begin_locked_freeform_interaction(
        &mut self,
        stage_rect: RectF,
        client_x: f32,
        client_y: f32,
    ) {
        if self.last_layout.is_none() {
            self.recompute_layout();
        }
        self.free_drag_locked = false;
        let (sc, ox, oy) = render::compute_canvas_transform(self, stage_rect, self.dpi_scale);
        let (shift_x, shift_y, down_scale) = self
            .last_layout
            .as_ref()
            .map(|l| (l.free_shift_x, l.free_shift_y, l.down_scale.max(0.05)))
            .unwrap_or((0, 0, 1.0));
        self.free_drag_locked = true;
        self.locked_scale = sc.max(0.05);
        self.locked_origin_x = ox;
        self.locked_origin_y = oy;
        self.locked_free_shift_x = shift_x;
        self.locked_free_shift_y = shift_y;
        self.locked_down_scale = down_scale;
        self.drag_start_x = client_x;
        self.drag_start_y = client_y;
        self.snap_guides.clear();
    }

    /// 结束自由画布坐标锁定，并在松手后按新包络重算画布尺寸。
    pub fn end_locked_freeform_interaction(&mut self, refresh_layout: bool) {
        self.free_drag_locked = false;
        self.snap_guides.clear();
        if refresh_layout {
            self.recompute_layout();
        }
    }

    /// 智能瀑布流/多列网格映射：依据当前图块数量映射至 `Grid2` / `Grid3` / `Grid4` 并重算排版。
    pub fn apply_smart_waterfall_mode(&mut self) {
        let mode = match self.tiles.len() {
            0..=4 => CollageLayoutMode::Grid2,
            5..=9 => CollageLayoutMode::Grid3,
            _ => CollageLayoutMode::Grid4,
        };
        self.set_mode(mode);
    }

    /// 纯状态切背景（零 Win32 同步调用，仅在窗口已建时标脏重绘，避免持锁调 `ShowWindow`/`SetForegroundWindow`）。
    pub fn set_background_state(&mut self, bg: CollageBackgroundStyle) {
        self.options.background = bg;
        self.recompute_layout();
    }

    pub fn set_background(&mut self, bg: CollageBackgroundStyle) {
        self.set_background_state(bg);
        if self.visible && self.hwnd_raw != 0 {
            unsafe {
                let _ = InvalidateRect(Some(HWND(self.hwnd_raw as *mut c_void)), None, false);
            }
        }
    }

    /// 纯状态切模式（零 Win32 同步调用）。
    pub fn set_mode_state(&mut self, mode: CollageLayoutMode) {
        let prev_opts = self.options;
        if mode == CollageLayoutMode::Freeform && prev_opts.mode != CollageLayoutMode::Freeform {
            self.seed_freeform_from_layout(prev_opts, true);
        }
        self.options.mode = mode;
        if mode == CollageLayoutMode::Freeform {
            self.ensure_freeform_positions_initialized();
        }
        self.view_zoom = 1.0;
        self.view_pan_x = 0.0;
        self.view_pan_y = 0.0;
        self.free_drag_locked = false;
        self.drag_hover_tile = None;
        self.snap_guides.clear();
        self.recompute_layout();
    }

    pub fn set_mode(&mut self, mode: CollageLayoutMode) {
        self.set_mode_state(mode);
        if self.visible && self.hwnd_raw != 0 {
            unsafe {
                let _ = InvalidateRect(Some(HWND(self.hwnd_raw as *mut c_void)), None, false);
            }
        }
    }

    /// 按切入自由模式前的真实渲染位置与缩放比例初始化各瓦片自由坐标，消除切模式跳变。
    pub fn seed_freeform_from_layout(&mut self, prev_opts: CollageStyleOptions, overwrite_existing: bool) {
        if self.tiles.is_empty() {
            return;
        }
        let mut seed_opts = prev_opts;
        if seed_opts.mode == CollageLayoutMode::Freeform {
            seed_opts.mode = if self.tiles.len() >= 3 {
                CollageLayoutMode::Grid2
            } else {
                CollageLayoutMode::Horizontal
            };
        }
        let lay = CollageLayoutEngine::compute_layout(&self.tiles, seed_opts);
        let inv_ds = (1.0 / lay.down_scale.max(0.05)) as f32;
        for (i, t) in self.tiles.iter_mut().enumerate() {
            if (!t.free_pos_initialized || overwrite_existing)
                && let Some(rc) = lay.tile_rects.get(i)
            {
                let (rw, _rh) = CollageLayoutEngine::rotated_size(t);
                t.free_x = (rc.left as f32) * inv_ds;
                t.free_y = (rc.top as f32) * inv_ds;
                t.free_scale = if rw > 0 {
                    (((rc.width() as f32) * inv_ds) / (rw as f32)).clamp(0.15, 3.0)
                } else {
                    1.0
                };
                t.free_pos_initialized = true;
            }
        }
    }

    pub fn ensure_freeform_positions_initialized(&mut self) {
        let all_init = self.tiles.iter().all(|t| t.free_pos_initialized);
        if all_init || self.tiles.is_empty() {
            return;
        }
        self.seed_freeform_from_layout(self.options, false);
    }

    pub fn recompute_layout(&mut self) {
        if self.tiles.is_empty() {
            self.last_layout = None;
            return;
        }
        self.last_layout = Some(CollageLayoutEngine::compute_layout(&self.tiles, self.options));
    }

    pub fn show_toast(&mut self, text: String) {
        self.toast_text = text;
        self.toast_until_ms = now_epoch_ms() + 1800;
    }

    pub fn render_window(&mut self) -> Result<(), String> {
        if !self.visible {
            return Ok(());
        }
        let hwnd = ensure_collage_hwnd(self)?;
        self.dpi_scale = if cfg!(test) {
            1.0
        } else {
            compute_effective_ui_scale(Some(hwnd)).clamp(1.0, 4.0)
        };
        let title = crate::overlay_i18n::OverlayI18n::global()
            .tr("拼图工作台 - Tools3000", "Collage Workbench - Tools3000");
        let title_w = to_wide_null(&title);
        unsafe {
            let _ = SetWindowTextW(hwnd, PCWSTR(title_w.as_ptr()));
            let _ = InvalidateRect(Some(hwnd), None, false);
        }
        if cfg!(test) {
            unsafe {
                let _ = ShowWindow(hwnd, SW_HIDE);
            }
        } else {
            unsafe {
                let _ = ShowWindow(hwnd, SW_SHOWNORMAL);
                let _ = SetForegroundWindow(hwnd);
            }
            mark_window_visible(
                "collage_editor",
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

    pub fn action_paste_clipboard(&mut self) {
        let remaining = MAX_COLLAGE_TILES.saturating_sub(self.tiles.len());
        if remaining == 0 {
            self.show_limit_reached_toast();
            return;
        }
        let (images, skipped, truncated) = export::read_clipboard_images(remaining);
        if !images.is_empty() {
            let (_added, extra_trunc) = self.append_tiles_with_report(images);
            if truncated > 0 || extra_trunc > 0 {
                self.show_limit_reached_toast();
            } else if skipped > 0 {
                let msg = crate::overlay_i18n::OverlayI18n::global().tr_fmt(
                    "已跳过 {0} 个损坏或不支持的文件",
                    "Skipped {0} invalid image file(s)",
                    &[&skipped.to_string()],
                );
                self.show_toast(msg);
            }
        } else if skipped > 0 {
            let msg = crate::overlay_i18n::OverlayI18n::global().tr_fmt(
                "已跳过 {0} 个损坏或不支持的文件",
                "Skipped {0} invalid image file(s)",
                &[&skipped.to_string()],
            );
            self.show_toast(msg);
        }
    }

    pub fn action_pick_images(&mut self) {
        let client = OverlayIpcClient::global();
        if !client.has_pipe_session() || cfg!(test) {
            return;
        }
        let gen_token = self.generation_token;
        let hwnd_raw = self.hwnd_raw;
        let _ = client.delegate_to_worker(
            "shell-dialog",
            "openFiles",
            json!({
                "mode": "openFiles",
                "allowMultiSelect": true,
                "ownerHwnd": hwnd_raw as u64,
                "filters": [
                    { "label": "Images (*.png;*.jpg;*.jpeg;*.webp;*.bmp;*.tiff;*.gif)", "pattern": "*.png;*.jpg;*.jpeg;*.webp;*.bmp;*.tiff;*.gif" }
                ]
            }),
            move |resp| {
                let accepted = resp
                    .get("accepted")
                    .and_then(|v| v.as_bool())
                    .unwrap_or(false);
                if !accepted {
                    return;
                }
                let mut paths = Vec::new();
                if let Some(arr) = resp.get("selectedPaths").and_then(|v| v.as_array()) {
                    for p in arr {
                        if let Some(s) = p.as_str() {
                            paths.push(s.to_string());
                        }
                    }
                } else if let Some(s) = resp.get("selectedPath").and_then(|v| v.as_str()) {
                    paths.push(s.to_string());
                }
                if paths.is_empty() {
                    return;
                }
                let mut decoded = Vec::new();
                let mut skipped = 0usize;
                for p in paths {
                    if let Some(img) = decode_image_file_wic(&p) {
                        decoded.push(img);
                    } else {
                        skipped += 1;
                    }
                }
                if let Ok(mut g) = CollageEditorWindow::global().lock() {
                    if g.generation_token != gen_token || !g.visible {
                        return;
                    }
                    if !decoded.is_empty() {
                        g.append_tiles(decoded);
                    }
                    if skipped > 0 {
                        let msg = crate::overlay_i18n::OverlayI18n::global().tr_fmt(
                            "已跳过 {0} 个损坏或不支持的文件",
                            "Skipped {0} invalid image file(s)",
                            &[&skipped.to_string()],
                        );
                        g.show_toast(msg);
                    }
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
            },
        );
    }

    /// 锁内纯准备：合成拼图并生成独立标注请求与待关闭窗口句柄（全部 Win32 动作留给脱锁后执行）。
    pub fn prepare_enter_markup(
        &mut self,
    ) -> Option<(
        CollagePendingWinClose,
        crate::capture::scroll_overlay::StandaloneEditLaunchRequest,
    )> {
        let img = export::compose_collage_aligned(&self.tiles, self.options)?;
        let work = export::query_work_area_for_hwnd_or_rect(self.hwnd_raw, self.window_rect);
        let tile_count = self.tiles.len().max(1);
        let cfg = export::CaptureExportConfig::load_current();
        let close_plan = self.prepare_close();
        let req = crate::capture::scroll_overlay::build_standalone_edit_request(
            img,
            None,
            work,
            tile_count,
            crate::capture::scroll_overlay::StandaloneEditSourceKind::CollageWorkbench,
            cfg.format,
            cfg.quality,
            cfg.filename_template,
            Some(cfg.save_dir),
        );
        Some((close_plan, req))
    }

    pub fn action_enter_markup(&mut self) {
        if let Some((close_plan, req)) = self.prepare_enter_markup() {
            finalize_close_window_unlocked(close_plan);
            let _ = crate::capture::scroll_overlay::launch_standalone_edit(req);
        }
    }

    /// 锁内纯准备：合成拼图并生成待关闭句柄与贴图几何参数。
    pub fn prepare_pin_to_desktop(
        &mut self,
    ) -> Option<(CollagePendingWinClose, ImageBuf, RectI, String)> {
        let img = export::compose_collage_aligned(&self.tiles, self.options)?;
        let work = export::query_work_area_for_hwnd_or_rect(self.hwnd_raw, self.window_rect);
        let rect = export::compute_centered_markup_rect(
            img.width().max(1) as i32,
            img.height().max(1) as i32,
            work,
        );
        let close_plan = self.prepare_close();
        Some((close_plan, img, rect, format!("collage_{}", now_epoch_ms())))
    }

    pub fn action_pin_to_desktop(&mut self) {
        if let Some((close_plan, img, rect, key)) = self.prepare_pin_to_desktop() {
            finalize_close_window_unlocked(close_plan);
            let _ = crate::capture::pin_windows::create_pin_from_image(
                None,
                img,
                rect,
                String::new(),
                key,
                true,
            );
        }
    }

    pub fn action_save_as(&mut self) {
        let Some(img) = export::compose_collage_aligned(&self.tiles, self.options) else {
            return;
        };
        let cfg = export::CaptureExportConfig::load_current();
        let ext = export::normalize_capture_format(&cfg.format);
        let def_name = export::format_capture_export_filename(
            &cfg.save_as_filename_template,
            "Tools3000_Collage",
            &ext,
            img.width(),
            img.height(),
            None,
        );
        let anchor_rect = self.window_rect;
        let client = OverlayIpcClient::global();
        if client.has_pipe_session() && !cfg!(test) {
            let dir_str = cfg.save_dir.display().to_string();
            let gen_token = self.generation_token;
            let hwnd_raw = self.hwnd_raw;
            let quality = cfg.quality;
            let init_filter_idx = export::filter_index_for_format(&ext);
            let _ = client.delegate_to_worker(
                "shell-dialog",
                "saveFile",
                json!({
                    "mode": "saveFile",
                    "defaultFileName": def_name,
                    "defaultExtension": ext,
                    "initialDirectory": dir_str,
                    "initialFilterIndex": init_filter_idx,
                    "ownerHwnd": hwnd_raw as u64,
                    "filters": export::save_dialog_filters_json()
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
                        let target_path =
                            export::resolve_save_path_with_extension(path_str, filter_idx);
                        if let Ok(bytes) =
                            export::encode_image_for_path_with_quality(&img, &target_path, quality)
                            && t3k_system::fs_atomic::atomic_write_bytes(
                                &target_path,
                                &bytes,
                                false,
                            )
                            .is_ok()
                        {
                            let msg = crate::overlay_i18n::OverlayI18n::global()
                                .tr("拼图已保存", "Collage saved");
                            if let Ok(mut g) = CollageEditorWindow::global().lock()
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
                            export::emit_overlay_completion_toast(&msg, anchor_rect);
                        }
                    }
                },
            );
            return;
        }
        // 无 P4 管道或测试期：严禁调用进程内 comdlg32，直接按配置模板与格式安全落盘并弹 Toast
        if export::save_image_with_export_config(&img, &cfg, "Tools3000_Collage").is_ok() {
            let msg = crate::overlay_i18n::OverlayI18n::global().tr("拼图已保存", "Collage saved");
            self.show_toast(msg.clone());
            export::emit_overlay_completion_toast(&msg, anchor_rect);
        }
    }

    /// 锁内纯准备：合成拼图并生成待关闭句柄，复制剪贴板与完成 Toast 均留到脱锁后执行。
    pub fn prepare_copy_and_close(&mut self) -> (CollagePendingWinClose, Option<ImageBuf>, RectI) {
        let anchor_rect = self.window_rect;
        let composed = export::compose_collage_aligned(&self.tiles, self.options);
        let close_plan = self.prepare_close();
        (close_plan, composed, anchor_rect)
    }

    pub fn action_copy_and_close(&mut self) {
        let (close_plan, composed, anchor_rect) = self.prepare_copy_and_close();
        finalize_copy_and_close_unlocked(close_plan, composed, anchor_rect);
    }

    /// 锁内纯状态关闭：重置会话并取走句柄，绝不在持锁期调 `DestroyWindow`/`ShowWindow`。
    pub fn prepare_close(&mut self) -> CollagePendingWinClose {
        self.generation_token = self.generation_token.wrapping_add(1);
        self.visible = false;
        self.waiting_capture_return = false;
        self.hover_btn = None;
        self.pressed_btn = None;
        self.hover_tile = None;
        self.selected_tile = None;
        self.dragging_tile = None;
        self.resizing_tile = None;
        self.panning = false;
        self.drag_hover_tile = None;
        self.free_drag_locked = false;
        self.tiles.clear();
        self.tile_cache_ids.clear();
        self.cached_stage_layout = None;
        self.last_layout = None;
        self.snap_guides.clear();
        let hwnd_raw = std::mem::take(&mut self.hwnd_raw);
        CollagePendingWinClose { hwnd_raw }
    }

    pub fn close(&mut self) {
        let plan = self.prepare_close();
        finalize_close_window_unlocked(plan);
    }
}

/// 脱锁执行窗口销毁与 DWM/渲染表面清理（零持锁调用 `DestroyWindow` / `ShowWindow`，根治 `AppHangB1`）。
pub(crate) fn finalize_close_window_unlocked(plan: CollagePendingWinClose) {
    if plan.hwnd_raw == 0 {
        return;
    }
    let h = HWND(plan.hwnd_raw as *mut c_void);
    unsafe {
        let _ = KillTimer(Some(h), input::TIMER_ADD_CAPTURE_START);
        let _ = KillTimer(Some(h), input::TIMER_ADD_CAPTURE_WATCH);
    }
    release_window_surface(h);
    DwmBackdropCache::global().forget_window(h);
    mark_window_hidden("collage_editor", h, now_epoch_ms());
    unsafe {
        if IsWindow(Some(h)).as_bool() {
            if GetWindowThreadProcessId(h, None) == GetCurrentThreadId() {
                let _ = DestroyWindow(h);
            } else {
                let _ = ShowWindow(h, SW_HIDE);
            }
        }
    }
}

pub(crate) fn finalize_copy_and_close_unlocked(
    close_plan: CollagePendingWinClose,
    composed: Option<ImageBuf>,
    anchor_rect: RectI,
) {
    finalize_close_window_unlocked(close_plan);
    if let Some(img) = composed
        && write_image_to_clipboard_dib(&img)
    {
        let msg = crate::overlay_i18n::OverlayI18n::global()
            .tr("拼图已复制到剪贴板", "Collage copied to clipboard");
        export::emit_overlay_completion_toast(&msg, anchor_rect);
    }
}

/// 全局脱锁打开拼图工作台（所有生产调用点唯一事实源，100% 规避持全局锁调 `CreateWindowExW`/`ShowWindow` 死锁）。
pub fn open_collage_editor_unlocked(images: Vec<ImageBuf>, mode: CollageLayoutMode) {
    {
        let Ok(mut g) = CollageEditorWindow::global().lock() else {
            return;
        };
        g.prepare_open_with_tiles(images, mode);
    }
    let _ = present_collage_editor_window_unlocked();
}

/// 全局脱锁切换拼图布局模式。
pub fn set_collage_editor_mode_unlocked(mode: CollageLayoutMode) {
    let (visible, hwnd_raw) = {
        let Ok(mut g) = CollageEditorWindow::global().lock() else {
            return;
        };
        g.set_mode_state(mode);
        (g.visible, g.hwnd_raw)
    };
    if visible {
        if hwnd_raw != 0 {
            unsafe {
                let _ = InvalidateRect(Some(HWND(hwnd_raw as *mut c_void)), None, false);
            }
        } else {
            let _ = present_collage_editor_window_unlocked();
        }
    }
}

/// 全局脱锁关闭拼图工作台。
pub fn close_collage_editor_unlocked() {
    let plan = CollageEditorWindow::global()
        .lock()
        .ok()
        .map(|mut g| g.prepare_close())
        .unwrap_or_default();
    finalize_close_window_unlocked(plan);
}

/// 脱锁创建/呈现拼图工作台原生窗口：全部 `CreateWindowExW`/`SetWindowPos`/`ShowWindow`/`SetForegroundWindow`
/// 均在不持有 `CollageEditorWindow::global()` 互斥锁的状态下执行。
fn present_collage_editor_window_unlocked() -> Result<(), String> {
    let cur_tid = unsafe { GetCurrentThreadId() };
    let (visible, existing_hwnd, maximized) = {
        let Ok(mut g) = CollageEditorWindow::global().lock() else {
            return Ok(());
        };
        if !g.visible {
            return Ok(());
        }
        let valid_existing = if g.hwnd_raw != 0 {
            let h = HWND(g.hwnd_raw as *mut c_void);
            if unsafe { IsWindow(Some(h)).as_bool() }
                && unsafe { GetWindowThreadProcessId(h, None) } == cur_tid
            {
                Some(h)
            } else {
                g.hwnd_raw = 0;
                None
            }
        } else {
            None
        };
        (g.visible, valid_existing, g.maximized)
    };
    if !visible {
        return Ok(());
    }

    let hwnd = match existing_hwnd {
        Some(h) => h,
        None => {
            let (new_hwnd, rect, init_scale) = create_collage_hwnd_unlocked()?;
            let still_visible = {
                let Ok(mut g) = CollageEditorWindow::global().lock() else {
                    finalize_close_window_unlocked(CollagePendingWinClose {
                        hwnd_raw: new_hwnd.0 as usize,
                    });
                    return Ok(());
                };
                if !g.visible {
                    false
                } else {
                    g.hwnd_raw = new_hwnd.0 as usize;
                    g.window_rect = rect;
                    g.dpi_scale = init_scale;
                    true
                }
            };
            if !still_visible {
                finalize_close_window_unlocked(CollagePendingWinClose {
                    hwnd_raw: new_hwnd.0 as usize,
                });
                return Ok(());
            }
            new_hwnd
        }
    };

    let dpi_scale = if cfg!(test) {
        1.0
    } else {
        compute_effective_ui_scale(Some(hwnd)).clamp(1.0, 4.0)
    };
    let win_rect = {
        let Ok(mut g) = CollageEditorWindow::global().lock() else {
            return Ok(());
        };
        g.dpi_scale = dpi_scale;
        g.window_rect
    };

    let title = crate::overlay_i18n::OverlayI18n::global()
        .tr("拼图工作台 - Tools3000", "Collage Workbench - Tools3000");
    let title_w = to_wide_null(&title);
    unsafe {
        let _ = SetWindowTextW(hwnd, PCWSTR(title_w.as_ptr()));
        let _ = InvalidateRect(Some(hwnd), None, false);
    }
    if cfg!(test) {
        unsafe {
            let _ = ShowWindow(hwnd, SW_HIDE);
        }
    } else {
        unsafe {
            let _ = ShowWindow(hwnd, SW_SHOWNORMAL);
            let _ = SetForegroundWindow(hwnd);
        }
        mark_window_visible(
            "collage_editor",
            hwnd,
            win_rect.width().max(1),
            win_rect.height().max(1),
            if maximized {
                0
            } else {
                (10.0 * dpi_scale).round() as i32
            },
            now_epoch_ms(),
        );
    }
    Ok(())
}

fn create_collage_hwnd_unlocked() -> Result<(HWND, RectI, f32), String> {
    let hmod = unsafe { GetModuleHandleW(PCWSTR::null()) }
        .map_err(|e| format!("GetModuleHandleW failed: {e}"))?;
    let hinst = windows::Win32::Foundation::HINSTANCE(hmod.0);
    let already = COLLAGE_CLASS_REGISTERED.with(|c| c.borrow().contains(CLASS_COLLAGE_EDITOR));
    if !already {
        let cls_w = to_wide_null(CLASS_COLLAGE_EDITOR);
        let cursor = unsafe { LoadCursorW(None, IDC_ARROW) }.unwrap_or_default();
        let wc = WNDCLASSEXW {
            cbSize: size_of::<WNDCLASSEXW>() as u32,
            style: CS_DBLCLKS,
            lpfnWndProc: Some(input::collage_editor_wnd_proc),
            hInstance: hinst,
            hCursor: cursor,
            lpszClassName: PCWSTR(cls_w.as_ptr()),
            ..Default::default()
        };
        let atom = unsafe { RegisterClassExW(&wc) };
        if atom == 0 {
            let err = unsafe { windows::Win32::Foundation::GetLastError() };
            if err.0 != 1410 {
                return Err(format!("RegisterClassExW({CLASS_COLLAGE_EDITOR}) failed: {err:?}"));
            }
        }
        COLLAGE_CLASS_REGISTERED.with(|c| {
            c.borrow_mut().insert(CLASS_COLLAGE_EDITOR.to_string());
        });
    }

    let work = if cfg!(test) {
        query_primary_work_area()
    } else {
        let mut pt = POINT::default();
        unsafe {
            if GetCursorPos(&mut pt).is_ok() {
                let mon = MonitorFromPoint(pt, MONITOR_DEFAULTTONEAREST);
                let mut mi = MONITORINFO {
                    cbSize: size_of::<MONITORINFO>() as u32,
                    ..Default::default()
                };
                if GetMonitorInfoW(mon, &mut mi).as_bool()
                    && mi.rcWork.right > mi.rcWork.left
                    && mi.rcWork.bottom > mi.rcWork.top
                {
                    RectI::new(
                        mi.rcWork.left,
                        mi.rcWork.top,
                        mi.rcWork.right,
                        mi.rcWork.bottom,
                    )
                } else {
                    query_primary_work_area()
                }
            } else {
                query_primary_work_area()
            }
        }
    };
    let s = if cfg!(test) {
        1.0
    } else {
        compute_effective_ui_scale_for_point((
            (work.left + work.right) / 2,
            (work.top + work.bottom) / 2,
        ))
        .clamp(1.0, 4.0)
    };
    let ww = ((DEFAULT_WIN_DIP_W as f32 * s).round() as i32).min(work.width() - 32);
    let wh = ((DEFAULT_WIN_DIP_H as f32 * s).round() as i32).min(work.height() - 32);
    let wx = work.left + ((work.width() - ww).max(0)) / 2;
    let wy = work.top + ((work.height() - wh).max(0)) / 2;
    let rect = RectI::from_xywh(wx, wy, ww, wh);

    let cls_w = to_wide_null(CLASS_COLLAGE_EDITOR);
    let title = crate::overlay_i18n::OverlayI18n::global()
        .tr("拼图工作台 - Tools3000", "Collage Workbench - Tools3000");
    let title_w = to_wide_null(&title);
    let hwnd = unsafe {
        CreateWindowExW(
            with_dcomp_noredir_if_preferred(WS_EX_APPWINDOW | WS_EX_ACCEPTFILES),
            PCWSTR(cls_w.as_ptr()),
            PCWSTR(title_w.as_ptr()),
            WS_OVERLAPPEDWINDOW | WS_CLIPCHILDREN,
            wx,
            wy,
            ww,
            wh,
            None,
            None,
            Some(hinst),
            None,
        )
    }
    .map_err(|e| format!("CreateWindowExW({CLASS_COLLAGE_EDITOR}) failed: {e}"))?;

    unsafe {
        let _ = ImmAssociateContextEx(hwnd, HIMC::default(), 0);
        DragAcceptFiles(hwnd, true);
    }
    if !crate::dcomp_surface::is_hwnd_dcomp_noredir(hwnd) {
        dyn_dwm_extend_frame_bottom_1px(hwnd);
    }
    unsafe {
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
    let _ = apply_overlay_rounded_corners(hwnd, ww, wh, (10.0 * s).round() as i32);
    let snap = OverlayThemeHub::global().snapshot();
    DwmBackdropCache::global().sync_window(hwnd, &snap);

    COLLAGE_SURFACES.with(|cell| {
        cell.borrow_mut().insert(
            hwnd.0 as isize,
            HwndRenderSurface::new(hwnd, ww as u32, wh as u32, 96),
        );
    });
    Ok((hwnd, rect, s))
}

fn ensure_collage_hwnd(editor: &mut CollageEditorWindow) -> Result<HWND, String> {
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
    let (hwnd, rect, s) = create_collage_hwnd_unlocked()?;
    editor.window_rect = rect;
    editor.dpi_scale = s;
    editor.hwnd_raw = hwnd.0 as usize;
    Ok(hwnd)
}

pub(crate) fn resize_window_surface(hwnd: HWND, w: u32, h: u32, dpi: u32) {
    COLLAGE_SURFACES.with(|cell| {
        if let Some(surf) = cell.borrow_mut().get_mut(&(hwnd.0 as isize)) {
            surf.resize(w.max(1), h.max(1), dpi.max(96));
        }
    });
}

pub(crate) fn release_window_surface(hwnd: HWND) {
    release_collage_bitmap_cache();
    COLLAGE_SURFACES.with(|cell| {
        if let Some(mut surf) = cell.borrow_mut().remove(&(hwnd.0 as isize)) {
            surf.release();
        }
    });
}

pub(crate) fn render_window_surface(hwnd: HWND) {
    // 纵深防御：WM_PAINT 可能由 Win32 同步触发，严禁阻塞锁导致同线程重入死锁；
    // 偶发争用时延后一帧重绘即可。
    let Ok(mut g) = CollageEditorWindow::global().try_lock() else {
        unsafe {
            let _ = InvalidateRect(Some(hwnd), None, false);
        }
        return;
    };
    if !g.visible {
        return;
    }
    let snap = OverlayThemeHub::global().snapshot();
    let palette = OverlayThemeHub::global().current_palette();
    let style = OverlayThemeHub::global().current_floating_style();
    let s = g.dpi_scale.max(1.0);
    let w = g.window_rect.width().max(320) as f32;
    let h = g.window_rect.height().max(240) as f32;
    let eff_scale = (s * snap.capabilities.text_scale_factor).clamp(0.85, 6.0);
    let _ = g.stage_layout_cached(w, h);
    let mut hover_act = TileHoverAction::default();

    with_overlay_gfx(|gfx| {
        COLLAGE_SURFACES.with(|cell| {
            let mut map = cell.borrow_mut();
            let surf = map
                .entry(hwnd.0 as isize)
                .or_insert_with(|| HwndRenderSurface::new(hwnd, w as u32, h as u32, 96));
            let _ = surf.render(gfx, eff_scale, |rt, brush, epoch| {
                draw_collage_editor_scene_d2d_cached(
                    gfx,
                    rt,
                    Some(brush),
                    epoch,
                    &g,
                    RectF::new(0.0, 0.0, w, h),
                    s,
                    &palette,
                    style,
                    None,
                    Some(&mut hover_act),
                );
            });
        });
    });
    g.hover_action = hover_act;
}

pub fn is_waiting_capture_return() -> bool {
    CollageEditorWindow::global()
        .lock()
        .map(|g| g.waiting_capture_return)
        .unwrap_or(false)
}

pub fn deliver_captured_image_to_collage(img: ImageBuf) -> bool {
    let hwnd_raw = {
        let Ok(mut g) = CollageEditorWindow::global().lock() else {
            return false;
        };
        if !g.waiting_capture_return {
            return false;
        }
        g.waiting_capture_return = false;
        g.visible = true;
        g.append_tiles(vec![img]);
        g.hwnd_raw
    };
    if hwnd_raw != 0 {
        let hwnd = HWND(hwnd_raw as *mut c_void);
        unsafe {
            let _ = KillTimer(Some(hwnd), input::TIMER_ADD_CAPTURE_WATCH);
            if !cfg!(test) {
                let _ = ShowWindow(hwnd, SW_SHOWNORMAL);
                let _ = SetForegroundWindow(hwnd);
            }
            let _ = InvalidateRect(Some(hwnd), None, false);
        }
    }
    true
}

/// 真实 D2D 离屏场景渲染助手（供 M4 `--snapshot-phase3` `collage_editor_grid.png` 直接复用）。
pub fn render_collage_editor_snapshot_to_d2d(
    gfx: &SharedGraphics,
    rt: &ID2D1RenderTarget,
    editor: &CollageEditorWindow,
    bounds: RectF,
    dpi_scale: f32,
    backdrop: Option<&GlassBackdropContext>,
) {
    let hub = OverlayThemeHub::global();
    let palette = hub.current_palette();
    let style = hub.current_floating_style();
    draw_collage_editor_scene_d2d(
        gfx,
        rt,
        editor,
        bounds,
        dpi_scale,
        &palette,
        style,
        backdrop,
        None,
    );
}

#[cfg(test)]
pub(crate) fn test_collage_global_lock() -> &'static Mutex<()> {
    static LOCK: OnceLock<Mutex<()>> = OnceLock::new();
    LOCK.get_or_init(|| Mutex::new(()))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn make_tile(w: u32, h: u32, bgra: [u8; 4]) -> ImageBuf {
        ImageBuf::filled_bgra(w, h, PixelFormat::Bgra8Straight, bgra).unwrap()
    }

    #[test]
    fn collage_editor_supports_all_modes_backgrounds_and_wic_skip_invalid() {
        let mut editor = CollageEditorWindow::default();
        editor.open_with_tiles(
            vec![
                make_tile(240, 160, [40, 120, 220, 255]),
                make_tile(180, 220, [210, 90, 60, 255]),
                make_tile(200, 160, [60, 190, 130, 255]),
            ],
            CollageLayoutMode::Grid2,
        );
        assert!(editor.visible);
        assert_eq!(editor.tiles.len(), 3);
        let lay = editor.last_layout.as_ref().expect("layout computed");
        assert!(lay.canvas_width > 200 && lay.canvas_height > 200);

        editor.apply_smart_waterfall_mode();
        assert_eq!(editor.options.mode, CollageLayoutMode::Grid2);
        editor.set_mode(CollageLayoutMode::Freeform);
        assert!(editor.tiles.iter().all(|t| t.free_pos_initialized));
        editor.set_background(CollageBackgroundStyle::GradientSky);
        assert_eq!(editor.options.background, CollageBackgroundStyle::GradientSky);

        // 0 字节或不存在文件必须安全返回 None 不崩溃
        let empty_path = std::env::temp_dir().join(format!("t3k_empty_wic_{}.png", std::process::id()));
        let _ = std::fs::write(&empty_path, b"");
        assert!(decode_image_file_wic(&empty_path.display().to_string()).is_none());
        let _ = std::fs::remove_file(&empty_path);

        editor.close();
        assert!(!editor.visible);
    }

    #[test]
    fn collage_add_capture_return_delivers_tile_and_clears_wait_flag() {
        let _serial = test_collage_global_lock().lock().unwrap_or_else(|e| e.into_inner());
        {
            let mut g = CollageEditorWindow::global().lock().unwrap();
            g.open_with_tiles(
                vec![make_tile(200, 150, [20, 40, 60, 255])],
                CollageLayoutMode::Grid2,
            );
            g.waiting_capture_return = true;
        }
        assert!(is_waiting_capture_return());
        assert!(deliver_captured_image_to_collage(make_tile(240, 180, [80, 120, 200, 255])));
        assert!(!is_waiting_capture_return());
        {
            let mut g = CollageEditorWindow::global().lock().unwrap();
            assert_eq!(g.tiles.len(), 2);
            assert!(g.last_layout.is_some());
            g.close();
        }
    }

    #[test]
    fn collage_freeform_seed_inherits_positions_and_scales_without_jump() {
        let mut editor = CollageEditorWindow::default();
        editor.open_with_tiles(
            vec![
                make_tile(400, 200, [10, 20, 30, 255]),
                make_tile(200, 200, [40, 50, 60, 255]),
            ],
            CollageLayoutMode::Vertical,
        );
        let before = editor.last_layout.clone().expect("vertical layout");
        editor.set_mode(CollageLayoutMode::Freeform);
        let after = editor.last_layout.clone().expect("freeform layout");
        assert_eq!(before.tile_rects.len(), after.tile_rects.len());
        assert!((editor.tiles[0].free_scale - 1.0).abs() < 0.05);
        assert!((editor.tiles[1].free_scale - 2.0).abs() < 0.05);
        for (b, a) in before.tile_rects.iter().zip(after.tile_rects.iter()) {
            assert!((b.left - a.left).abs() <= 2 && (b.top - a.top).abs() <= 2);
            assert!((b.width() - a.width()).abs() <= 2 && (b.height() - a.height()).abs() <= 2);
        }
        editor.close();
    }

    #[test]
    fn collage_freeform_drag_lock_freezes_canvas_origin_and_shift() {
        let mut editor = CollageEditorWindow::default();
        editor.open_with_tiles(
            vec![
                make_tile(200, 150, [10, 20, 30, 255]),
                make_tile(200, 150, [40, 50, 60, 255]),
            ],
            CollageLayoutMode::Horizontal,
        );
        editor.set_mode(CollageLayoutMode::Freeform);
        let stage = RectF::new(0.0, 86.0, 1040.0, 666.0);
        editor.begin_locked_freeform_interaction(stage, 300.0, 300.0);
        assert!(editor.free_drag_locked);
        let tf_before = render::compute_canvas_transform(&editor, stage, 1.0);
        let shift_before = (editor.locked_free_shift_x, editor.locked_free_shift_y);
        editor.tiles[0].free_x -= 120.0;
        let tf_during = render::compute_canvas_transform(&editor, stage, 1.0);
        assert_eq!(tf_before, tf_during);
        assert_eq!(
            shift_before,
            (editor.locked_free_shift_x, editor.locked_free_shift_y)
        );
        editor.end_locked_freeform_interaction(true);
        assert!(!editor.free_drag_locked);
        editor.close();
    }

    #[test]
    fn collage_non_freeform_reorder_inserts_instead_of_swapping() {
        let mut editor = CollageEditorWindow::default();
        editor.open_with_tiles(
            vec![
                make_tile(80, 60, [10, 0, 0, 255]),
                make_tile(80, 60, [20, 0, 0, 255]),
                make_tile(80, 60, [30, 0, 0, 255]),
                make_tile(80, 60, [40, 0, 0, 255]),
            ],
            CollageLayoutMode::Grid2,
        );
        assert!(editor.reorder_tile_insert(0, 2));
        let order: Vec<u8> = editor.tiles.iter().map(|t| t.image.row(0)[0]).collect();
        assert_eq!(order, vec![20, 30, 10, 40]);
        assert_eq!(editor.selected_tile, Some(2));
        editor.close();
    }

    #[test]
    fn collage_enforces_36_tile_limit_and_emits_toast() {
        let mut editor = CollageEditorWindow::default();
        let initial: Vec<ImageBuf> = (0..35)
            .map(|i| make_tile(40, 40, [i as u8, 100, 150, 255]))
            .collect();
        editor.open_with_tiles(initial, CollageLayoutMode::Grid4);
        assert_eq!(editor.tiles.len(), 35);
        let (added, truncated) = editor.append_tiles_with_report(vec![
            make_tile(40, 40, [1, 2, 3, 255]),
            make_tile(40, 40, [4, 5, 6, 255]),
            make_tile(40, 40, [7, 8, 9, 255]),
        ]);
        assert_eq!(added, 1);
        assert_eq!(truncated, 2);
        assert_eq!(editor.tiles.len(), MAX_COLLAGE_TILES);
        assert!(!editor.toast_text.is_empty());
        editor.close();
    }

    #[test]
    fn collage_gradient_export_matches_preview_stops_and_diagonal_direction() {
        let tile = make_tile(10, 10, [0, 0, 0, 255]);
        for bg in [
            CollageBackgroundStyle::GradientSky,
            CollageBackgroundStyle::GradientSunset,
            CollageBackgroundStyle::GradientEmerald,
        ] {
            let opts = CollageStyleOptions {
                mode: CollageLayoutMode::Vertical,
                padding_px: 40,
                gap_px: 0,
                corner_radius_px: 0,
                drop_shadow: false,
                background: bg,
                ..Default::default()
            };
            let composed = export::compose_collage_aligned(&[CollageTileItem::new(tile.clone())], opts)
                .expect("aligned compose");
            let (rgb0, rgb1) = export::collage_gradient_stops_rgb(bg).expect("gradient stops");
            let tl = &composed.row(0)[0..4];
            assert_eq!([tl[2], tl[1], tl[0]], rgb0, "top-left mismatch for {bg:?}");
            let w = composed.width() as usize;
            let h = composed.height();
            let br = &composed.row(h - 1)[(w - 1) * 4..w * 4];
            assert_eq!([br[2], br[1], br[0]], rgb1, "bottom-right mismatch for {bg:?}");
        }
    }

    #[test]
    fn collage_markup_viewport_and_save_formats_prevent_distortion_and_overflow() {
        let secondary_work = RectI::new(-1920, 0, 0, 1040);
        let rect = export::compute_centered_markup_rect(600, 4800, secondary_work);
        assert!(rect.left >= secondary_work.left && rect.right <= secondary_work.right);
        assert!(rect.top >= secondary_work.top && rect.bottom <= secondary_work.bottom);
        let orig_ratio = 600.0 / 4800.0;
        let fit_ratio = rect.width() as f64 / rect.height() as f64;
        assert!((orig_ratio - fit_ratio).abs() < 0.02, "aspect distorted: {orig_ratio} vs {fit_ratio}");

        assert_eq!(
            export::resolve_save_path_with_extension("C:\\tmp\\demo", 1),
            std::path::PathBuf::from("C:\\tmp\\demo.png")
        );
        assert_eq!(
            export::resolve_save_path_with_extension("C:\\tmp\\demo", 2),
            std::path::PathBuf::from("C:\\tmp\\demo.jpg")
        );
        assert_eq!(
            export::resolve_save_path_with_extension("C:\\tmp\\demo", 3),
            std::path::PathBuf::from("C:\\tmp\\demo.webp")
        );
        assert_eq!(
            export::resolve_save_path_with_extension("C:\\tmp\\demo", 4),
            std::path::PathBuf::from("C:\\tmp\\demo.bmp")
        );
        assert_eq!(
            export::resolve_save_path_with_extension("C:\\tmp\\demo.JPG", 1),
            std::path::PathBuf::from("C:\\tmp\\demo.JPG")
        );

        let mut img = ImageBuf::new_zeroed(32, 24, PixelFormat::Bgra8Straight).unwrap();
        for y in 0..24u32 {
            let row = img.row_mut(y);
            for x in 0..32u32 {
                let off = (x as usize) * 4;
                row[off] = (x * 7) as u8;
                row[off + 1] = (y * 10) as u8;
                row[off + 2] = ((x + y) * 4) as u8;
                row[off + 3] = 255;
            }
        }
        let png = export::encode_image_for_path(&img, Path::new("out.png")).expect("png");
        assert!(png.starts_with(&[0x89, b'P', b'N', b'G']));
        let jpg_hi =
            export::encode_image_for_path_with_quality(&img, Path::new("out.jpg"), 95).expect("jpg");
        let jpg_lo =
            export::encode_image_for_path_with_quality(&img, Path::new("out.jpg"), 25).expect("jpg");
        assert!(jpg_hi.starts_with(&[0xFF, 0xD8, 0xFF]));
        assert!(jpg_lo.starts_with(&[0xFF, 0xD8, 0xFF]));
        let bmp = export::encode_image_for_path(&img, Path::new("out.bmp")).expect("bmp");
        assert_eq!(&bmp[0..2], b"BM");
        let pid = std::process::id();
        let tmp_bmp = std::env::temp_dir().join(format!("t3k_bmp_rt_{pid}.bmp"));
        std::fs::write(&tmp_bmp, &bmp).expect("write bmp");
        let dec_bmp = decode_image_file_wic(&tmp_bmp.display().to_string())
            .expect("WIC must decode 24bpp BMP");
        let _ = std::fs::remove_file(&tmp_bmp);
        assert_eq!((dec_bmp.width(), dec_bmp.height()), (32, 24));
        assert_eq!(dec_bmp.row(0)[0..3], img.row(0)[0..3]);

        let webp = export::encode_image_vp8l_fallback(&img).expect("vp8l webp");
        assert_eq!(&webp[0..4], b"RIFF");
        assert_eq!(&webp[8..12], b"WEBP");
        assert_eq!(&webp[12..16], b"VP8L");
        assert_eq!(webp[20], 0x2F);
        let hdr_bits = u32::from_le_bytes([webp[21], webp[22], webp[23], webp[24]]);
        assert_eq!((hdr_bits & 0x3FFF) + 1, 32);
        assert_eq!(((hdr_bits >> 14) & 0x3FFF) + 1, 24);
        // 经 Windows WIC 实测往返解码：PNG/JPG/BMP 全环境强校验；WebP 在装有 WIC WebP 扩展的机器上逐行无损强校验
        let tmp_jpg = std::env::temp_dir().join(format!("t3k_jpg_rt_{pid}.jpg"));
        std::fs::write(&tmp_jpg, &jpg_hi).expect("write jpg");
        let dec_jpg = decode_image_file_wic(&tmp_jpg.display().to_string())
            .expect("WIC must decode JPEG");
        let _ = std::fs::remove_file(&tmp_jpg);
        assert_eq!((dec_jpg.width(), dec_jpg.height()), (32, 24));

        let tmp_webp = std::env::temp_dir().join(format!("t3k_vp8l_rt_{pid}.webp"));
        std::fs::write(&tmp_webp, &webp).expect("write webp");
        let decoded = decode_image_file_wic(&tmp_webp.display().to_string());
        let _ = std::fs::remove_file(&tmp_webp);
        if let Some(decoded) = decoded {
            assert_eq!((decoded.width(), decoded.height()), (32, 24));
            for y in 0..24u32 {
                assert_eq!(
                    decoded.row(y),
                    img.row(y),
                    "VP8L roundtrip mismatch on row {y}"
                );
            }
        }
    }

    #[test]
    fn collage_enter_markup_packages_standalone_request_without_pin_id_zero() {
        crate::capture::scroll_overlay::clear_standalone_edit_launcher_for_test();
        let _ = crate::capture::scroll_overlay::take_pending_standalone_edit_request();

        let mut editor = CollageEditorWindow::default();
        editor.open_with_tiles(
            vec![
                make_tile(320, 220, [20, 60, 120, 255]),
                make_tile(320, 220, [120, 60, 20, 255]),
            ],
            CollageLayoutMode::Vertical,
        );
        editor.action_enter_markup();
        assert!(!editor.visible);

        let req = crate::capture::scroll_overlay::take_pending_standalone_edit_request()
            .expect("standalone edit request should be queued");
        assert_eq!(
            req.source_kind,
            crate::capture::scroll_overlay::StandaloneEditSourceKind::CollageWorkbench
        );
        assert_eq!(req.frame_count, 2);
        assert_eq!(req.image.width(), 320 + 20 * 2);
        assert_eq!(req.image.height(), 220 * 2 + 12 + 20 * 2);
        assert!(
            !req.prefer_long_canvas,
            "compact collage fits work area and should not force long canvas"
        );

        // 超长拼图超出工作区高度 -> 自动升级 prefer_long_canvas = true
        let mut tall_editor = CollageEditorWindow::default();
        tall_editor.open_with_tiles(
            vec![
                make_tile(400, 1600, [10, 20, 30, 255]),
                make_tile(400, 1600, [30, 20, 10, 255]),
            ],
            CollageLayoutMode::Vertical,
        );
        tall_editor.action_enter_markup();
        let tall_req = crate::capture::scroll_overlay::take_pending_standalone_edit_request()
            .expect("tall standalone edit request");
        assert!(
            tall_req.prefer_long_canvas,
            "oversized collage must automatically request 1:1 long canvas"
        );
    }

    #[test]
    fn collage_tile_cache_ids_stage_layout_cache_and_zero_pushlayer_render_stay_in_sync() {
        let mut editor = CollageEditorWindow::default();
        editor.prepare_open_with_tiles(
            vec![
                make_tile(120, 80, [20, 80, 220, 255]),
                make_tile(80, 120, [220, 80, 20, 255]),
                make_tile(100, 100, [40, 200, 90, 255]),
            ],
            CollageLayoutMode::Grid2,
        );
        assert_eq!(editor.tile_cache_ids.len(), 3);
        let orig_ids = editor.tile_cache_ids.clone();

        // 重排后 cache id 必须跟随对应图块一起移动（零误用旧纹理）
        assert!(editor.reorder_tile_insert(0, 2));
        assert_eq!(editor.tile_cache_ids, vec![orig_ids[1], orig_ids[2], orig_ids[0]]);

        // 追加图块分配新唯一 cache id
        editor.append_tiles(vec![make_tile(64, 64, [200, 200, 40, 255])]);
        assert_eq!(editor.tile_cache_ids.len(), 4);
        assert!(!orig_ids.contains(&editor.tile_cache_ids[3]));

        // 移除图块后 cache id 同步缩容
        assert!(editor.remove_tile_at(1));
        assert_eq!(editor.tile_cache_ids.len(), 3);
        assert!(!editor.tile_cache_ids.contains(&orig_ids[2]));

        // 舞台布局缓存命中与失效校验
        let ptr1 = editor.stage_layout_cached(1040.0, 720.0) as *const _;
        let ptr2 = editor.stage_layout_cached(1040.0, 720.0) as *const _;
        assert_eq!(ptr1, ptr2, "unchanged stage layout must hit cache without realloc");
        editor.options.gap_px += 4;
        let lay_after = editor.stage_layout_cached(1040.0, 720.0);
        assert!(lay_after.buttons.iter().any(|b| b.id == CollageBtnId::CycleGap));

        // 带旋转 + 圆角 + 透明棋盘格真实离屏 D2D 渲染（零 PushLayer、零 CPU 旋转）
        editor.tiles[0].rotation_quarter = 1;
        editor.tiles[1].rotation_quarter = 2;
        editor.options.corner_radius_px = 16;
        editor.options.background = CollageBackgroundStyle::Transparent;
        editor.recompute_layout();
        let gfx = SharedGraphics::new().expect("SharedGraphics");
        let rendered = crate::visual_snapshot::render_d2d_offscreen_premul(&gfx, 640, 480, |rt| {
            let hub = OverlayThemeHub::global();
            let pal = hub.current_palette();
            let st = hub.current_floating_style();
            draw_collage_editor_scene_d2d_cached(
                &gfx,
                rt,
                None,
                1,
                &editor,
                RectF::new(0.0, 0.0, 640.0, 480.0),
                1.0,
                &pal,
                st,
                None,
                None,
            );
        })
        .expect("offscreen cached collage render");
        assert!(rendered.as_bytes().iter().any(|&b| b != 0));
        render::release_collage_bitmap_cache();
        editor.close();
        assert!(editor.tile_cache_ids.is_empty());
    }
}

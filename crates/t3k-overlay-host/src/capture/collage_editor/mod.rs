//! `capture/collage_editor` — 原生 Direct2D 拼图工作台 (`Tools3000_CollageEditorWindow`)。
//!
//! 集成 `t3k_capture_scroll::{CollageLayoutEngine, CollageLayoutMode, CollageStyleOptions}`：
//! - 标准可调大小无边框原生窗口 (`WS_OVERLAPPEDWINDOW | WS_CLIPCHILDREN`, 最小 `680x480`, 默认 `1040x720`)；
//! - 动态 `dwmapi.dll` `DwmExtendFrameIntoClientArea` + 4 参数圆角双保险 + `HwndRenderSurface` ClearType；
//! - Windows WIC (`CLSID_WICImagingFactory` -> `GUID_WICPixelFormat32bppBGRA`) 零新增依赖多格式解码；
//! - 所有文件选择/保存一律委托 P4 `"shell-dialog"` Worker，零进程内 Shell 对话框注入。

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
use windows::Win32::Foundation::{GENERIC_READ, HWND, RPC_E_CHANGED_MODE};
use windows::Win32::Graphics::Direct2D::ID2D1RenderTarget;
use windows::Win32::Graphics::Gdi::InvalidateRect;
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
    CS_DBLCLKS, CreateWindowExW, DestroyWindow, GetWindowThreadProcessId, IDC_ARROW, IsWindow,
    KillTimer, LoadCursorW, RegisterClassExW, SW_HIDE, SW_SHOWNORMAL, SWP_FRAMECHANGED,
    SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOSIZE, SWP_NOZORDER, SetForegroundWindow, SetWindowPos,
    SetWindowTextW, ShowWindow, WNDCLASSEXW, WS_CLIPCHILDREN, WS_EX_ACCEPTFILES, WS_EX_APPWINDOW,
    WS_OVERLAPPEDWINDOW,
};
use windows::core::{HRESULT, Interface, PCSTR, PCWSTR};

use crate::ipc_client::OverlayIpcClient;
use crate::native_win::{
    compute_effective_ui_scale, compute_effective_ui_scale_for_point, now_epoch_ms,
    query_primary_work_area, resolve_capture_save_dir, to_wide_null, with_overlay_gfx,
    write_image_png_to_dir, write_image_to_clipboard_dib,
};
use crate::render::d2d::{HwndRenderSurface, SharedGraphics};
use crate::surface_host::{mark_window_hidden, mark_window_visible};
use crate::theme_sync::{DwmBackdropCache, OverlayThemeHub, apply_overlay_rounded_corners};

use self::render::{CollageBtnId, TileHoverAction, draw_collage_editor_scene_d2d};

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
            snap_guides: Vec::new(),
            generation_token: 0,
            waiting_capture_return: false,
            toast_text: String::new(),
            toast_until_ms: 0,
        }
    }
}

impl CollageEditorWindow {
    pub fn global() -> &'static Mutex<Self> {
        static INST: OnceLock<Mutex<CollageEditorWindow>> = OnceLock::new();
        INST.get_or_init(|| Mutex::new(CollageEditorWindow::default()))
    }

    pub fn open_with_tiles(&mut self, images: Vec<ImageBuf>, mode: CollageLayoutMode) {
        self.generation_token = self.generation_token.wrapping_add(1);
        self.tiles = images
            .into_iter()
            .take(MAX_COLLAGE_TILES)
            .map(CollageTileItem::new)
            .collect();
        self.options.mode = mode;
        self.visible = true;
        self.view_zoom = 1.0;
        self.view_pan_x = 0.0;
        self.view_pan_y = 0.0;
        self.hover_tile = None;
        self.selected_tile = None;
        self.dragging_tile = None;
        self.resizing_tile = None;
        self.free_drag_locked = false;
        self.snap_guides.clear();
        self.waiting_capture_return = false;
        if mode == CollageLayoutMode::Freeform {
            self.ensure_freeform_positions_initialized();
        }
        self.recompute_layout();
        let _ = self.render_window();
    }

    pub fn append_tiles(&mut self, images: Vec<ImageBuf>) {
        for img in images {
            if self.tiles.len() >= MAX_COLLAGE_TILES {
                break;
            }
            self.tiles.push(CollageTileItem::new(img));
        }
        if self.options.mode == CollageLayoutMode::Freeform {
            self.ensure_freeform_positions_initialized();
        }
        self.recompute_layout();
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

    pub fn set_background(&mut self, bg: CollageBackgroundStyle) {
        self.options.background = bg;
        self.recompute_layout();
        if self.visible {
            let _ = self.render_window();
        }
    }

    pub fn set_mode(&mut self, mode: CollageLayoutMode) {
        self.options.mode = mode;
        if mode == CollageLayoutMode::Freeform {
            self.ensure_freeform_positions_initialized();
        }
        self.recompute_layout();
        if self.visible {
            let _ = self.render_window();
        }
    }

    pub fn ensure_freeform_positions_initialized(&mut self) {
        let all_init = self.tiles.iter().all(|t| t.free_pos_initialized);
        if all_init || self.tiles.is_empty() {
            return;
        }
        let mut opts = self.options;
        if opts.mode == CollageLayoutMode::Freeform {
            opts.mode = CollageLayoutMode::Grid2;
        }
        let lay = CollageLayoutEngine::compute_layout(&self.tiles, opts);
        for (i, t) in self.tiles.iter_mut().enumerate() {
            if !t.free_pos_initialized
                && let Some(rc) = lay.tile_rects.get(i)
            {
                t.free_x = rc.left as f32;
                t.free_y = rc.top as f32;
                t.free_scale = 1.0;
                t.free_pos_initialized = true;
            }
        }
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
        if let Some(img) = crate::capture::pin_window_native::read_clipboard_dib_as_image_buf() {
            self.append_tiles(vec![img]);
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

    pub fn action_enter_markup(&mut self) {
        let Some(img) = CollageLayoutEngine::compose_collage(&self.tiles, self.options) else {
            return;
        };
        let w = img.width().max(1) as i32;
        let h = img.height().max(1) as i32;
        let work = query_primary_work_area();
        let rect = RectI::from_xywh(
            work.left + ((work.width() - w).max(0)) / 2,
            work.top + ((work.height() - h).max(0)) / 2,
            w.min(work.width()),
            h.min(work.height()),
        );
        self.close();
        let _ = crate::capture::live_window::begin_modeless_pin_edit_live(0, rect, img);
    }

    pub fn action_pin_to_desktop(&mut self) {
        let Some(img) = CollageLayoutEngine::compose_collage(&self.tiles, self.options) else {
            return;
        };
        let w = img.width().max(1) as i32;
        let h = img.height().max(1) as i32;
        let work = query_primary_work_area();
        let rect = RectI::from_xywh(
            work.left + ((work.width() - w).max(0)) / 2,
            work.top + ((work.height() - h).max(0)) / 2,
            w,
            h,
        );
        self.close();
        let _ = crate::capture::pin_windows::create_pin_from_image(
            None,
            img,
            rect,
            String::new(),
            format!("collage_{}", now_epoch_ms()),
            true,
        );
    }

    pub fn action_save_as(&mut self) {
        let Some(img) = CollageLayoutEngine::compose_collage(&self.tiles, self.options) else {
            return;
        };
        let save_dir = resolve_capture_save_dir();
        let client = OverlayIpcClient::global();
        if client.has_pipe_session() && !cfg!(test) {
            let def_name = format!("Tools3000_Collage_{}.png", now_epoch_ms());
            let dir_str = save_dir.display().to_string();
            let gen_token = self.generation_token;
            let hwnd_raw = self.hwnd_raw;
            let _ = client.delegate_to_worker(
                "shell-dialog",
                "saveFile",
                json!({
                    "mode": "saveFile",
                    "defaultFileName": def_name,
                    "defaultExtension": "png",
                    "initialDirectory": dir_str,
                    "ownerHwnd": hwnd_raw as u64,
                    "filters": [
                        { "label": "PNG (*.png)", "pattern": "*.png" }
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
                    if let Some(path_str) = resp.get("selectedPath").and_then(|v| v.as_str())
                        && !path_str.trim().is_empty()
                        && let Ok(bytes) = CollageLayoutEngine::encode_png(&img)
                        && t3k_system::fs_atomic::atomic_write_bytes(
                            Path::new(path_str),
                            &bytes,
                            false,
                        )
                        .is_ok()
                        && let Ok(mut g) = CollageEditorWindow::global().lock()
                        && g.generation_token == gen_token
                    {
                        let msg = crate::overlay_i18n::OverlayI18n::global()
                            .tr("拼图已保存", "Collage saved");
                        g.show_toast(msg);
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
            return;
        }
        if write_image_png_to_dir(&img, &save_dir, "collage").is_ok() {
            let msg = crate::overlay_i18n::OverlayI18n::global().tr("拼图已保存", "Collage saved");
            self.show_toast(msg);
        }
    }

    pub fn action_copy_and_close(&mut self) {
        if let Some(img) = CollageLayoutEngine::compose_collage(&self.tiles, self.options) {
            let _ = write_image_to_clipboard_dib(&img);
        }
        self.close();
    }

    pub fn close(&mut self) {
        self.generation_token = self.generation_token.wrapping_add(1);
        self.visible = false;
        self.waiting_capture_return = false;
        self.tiles.clear();
        self.last_layout = None;
        self.snap_guides.clear();
        if self.hwnd_raw != 0 {
            let h = HWND(self.hwnd_raw as *mut c_void);
            unsafe {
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
            self.hwnd_raw = 0;
        }
    }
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

    let work = query_primary_work_area();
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
    editor.window_rect = RectI::from_xywh(wx, wy, ww, wh);
    editor.dpi_scale = s;

    let cls_w = to_wide_null(CLASS_COLLAGE_EDITOR);
    let title = crate::overlay_i18n::OverlayI18n::global()
        .tr("拼图工作台 - Tools3000", "Collage Workbench - Tools3000");
    let title_w = to_wide_null(&title);
    let hwnd = unsafe {
        CreateWindowExW(
            WS_EX_APPWINDOW | WS_EX_ACCEPTFILES,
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
    dyn_dwm_extend_frame_bottom_1px(hwnd);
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
    COLLAGE_SURFACES.with(|cell| {
        if let Some(mut surf) = cell.borrow_mut().remove(&(hwnd.0 as isize)) {
            surf.release();
        }
    });
}

pub(crate) fn render_window_surface(hwnd: HWND) {
    let Ok(mut g) = CollageEditorWindow::global().lock() else {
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
    let mut hover_act = TileHoverAction::default();

    with_overlay_gfx(|gfx| {
        COLLAGE_SURFACES.with(|cell| {
            let mut map = cell.borrow_mut();
            let surf = map
                .entry(hwnd.0 as isize)
                .or_insert_with(|| HwndRenderSurface::new(hwnd, w as u32, h as u32, 96));
            let _ = surf.render(gfx, eff_scale, |rt, _brush, _epoch| {
                draw_collage_editor_scene_d2d(
                    gfx,
                    rt,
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
}

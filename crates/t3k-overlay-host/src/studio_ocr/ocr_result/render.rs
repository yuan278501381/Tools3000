//! OCR 结果工作台共享 D2D 渲染管线与标准化宿主窗口管理：
//! - `WS_OVERLAPPEDWINDOW | WS_CLIPCHILDREN` + `WS_EX_APPWINDOW` 标准可调大小无边框宿主窗；
//! - 动态加载 `dwmapi.dll`（`DwmExtendFrameIntoClientArea` + 沉浸暗色模式 + `DWMSBT_NONE` 防 Win11 Mica 覆写客户区）与 4 参数通用圆角；
//! - 顶栏 44px（视图/版面胶囊 + OCR 引擎语种状态徽章 + 右上角纯矢量三连控 + 置顶开关 + 自适应功能胶囊）；
//! - 实机采用双缓冲 `ID2D1DCRenderTarget` + 32-bit `DIBSection` + 原子 `BitBlt`，与离线 `render_ocr_workbench_snapshot_to_d2d` 共用同一份 `draw_ocr_workbench_scene_d2d` 管线，彻底杜绝 Win11 Mica `#F3F3F3` 空板与 `BeginPaint`/`EndPaint` 丢帧。

use std::cell::RefCell;
use std::collections::HashMap;
use std::ffi::c_void;
use std::mem::size_of;
use std::ptr::null_mut;
use std::sync::OnceLock;

use t3k_graphics::{
    ColorF, FloatingOverlayStyle, GlassPanelStyle, RectF, ThemePalette, draw_glass_panel,
};
use t3k_ocr::types::FloatRect;
use t3k_ocr::ui::result_window::{
    OcrInPlaceStyle, OcrResultViewMath, OcrViewMode, WindowChromeButton,
};
use windows::Win32::Foundation::{HINSTANCE, HWND, RECT};
use windows::Win32::Graphics::Direct2D::Common::{
    D2D1_ALPHA_MODE_PREMULTIPLIED, D2D1_COLOR_F, D2D1_PIXEL_FORMAT,
};
use windows::Win32::Graphics::Direct2D::{
    D2D1_RENDER_TARGET_PROPERTIES, D2D1_RENDER_TARGET_TYPE_DEFAULT,
    D2D1_RENDER_TARGET_TYPE_SOFTWARE, D2D1_RENDER_TARGET_USAGE_NONE, D2D1_ROUNDED_RECT,
    D2D1_TEXT_ANTIALIAS_MODE_CLEARTYPE, D2D1_TEXT_ANTIALIAS_MODE_GRAYSCALE, ID2D1DCRenderTarget,
    ID2D1RenderTarget, ID2D1SolidColorBrush,
};
use windows::Win32::Graphics::Dwm::{
    DWMSBT_NONE, DWMWA_SYSTEMBACKDROP_TYPE, DWMWA_USE_IMMERSIVE_DARK_MODE,
};
use windows::Win32::Graphics::Dxgi::Common::DXGI_FORMAT_B8G8R8A8_UNORM;
use windows::Win32::Graphics::Gdi::{
    BI_RGB, BITMAPINFO, BITMAPINFOHEADER, BitBlt, CreateCompatibleDC, CreateDIBSection,
    DIB_RGB_COLORS, DeleteDC, DeleteObject, GdiFlush, GetDC, HBITMAP, HBRUSH, HDC, HGDIOBJ,
    ReleaseDC, SRCCOPY, SelectObject, ValidateRect,
};
use windows::Win32::System::LibraryLoader::{GetModuleHandleW, GetProcAddress, LoadLibraryW};
use windows::Win32::System::Threading::{AttachThreadInput, GetCurrentThreadId};
use windows::Win32::UI::Controls::MARGINS;
use windows::Win32::UI::Shell::DragAcceptFiles;
use windows::Win32::UI::WindowsAndMessaging::{
    BringWindowToTop, CS_DBLCLKS, CS_HREDRAW, CS_VREDRAW, CreateWindowExW, GetClientRect,
    GetForegroundWindow, GetWindowThreadProcessId, HWND_NOTOPMOST, HWND_TOPMOST, IDC_ARROW,
    IsWindow, IsWindowVisible, LoadCursorW, RegisterClassExW, SW_HIDE, SW_MAXIMIZE, SW_SHOW,
    SWP_FRAMECHANGED, SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOSIZE, SWP_NOZORDER, SWP_SHOWWINDOW,
    SetForegroundWindow, SetWindowPos, ShowWindow, WNDCLASSEXW, WS_CLIPCHILDREN, WS_EX_APPWINDOW,
    WS_EX_TOPMOST, WS_OVERLAPPEDWINDOW,
};
use windows::core::{HRESULT, Interface, PCSTR, PCWSTR};
use windows_numerics::Matrix3x2;

use super::{
    CLASS_OCR_RESULT, FOOTER_HEIGHT_BASE, FooterButton, HEADER_HEIGHT_BASE, HeaderAction,
    HeaderHitItem, OcrResultWindow, canvas_view, input, workbench_pane,
};
use crate::native_win::{
    TextDrawOptions, color_to_d2d, compute_effective_ui_scale, draw_themed_text_d2d,
    draw_themed_text_with_options_d2d, now_epoch_ms, to_wide_null, with_overlay_gfx,
};
use crate::overlay_i18n::OverlayI18n;
use crate::render::d2d::{
    SharedGraphics, TextAlign, TextParaAlign, TextWeight, rect_f, rgba,
    should_use_cleartype_for_scale,
};
use crate::render::svg_path::{IconCache, LucideIcon};
use crate::surface_host::mark_window_visible;
use crate::theme_sync::{
    MIN_ACCESSIBLE_FONT_PX, OverlayThemeHub, apply_overlay_rounded_corners, to_graphics_material,
};

/// 实机双缓冲离屏渲染表面（32-bit DIBSection + `ID2D1DCRenderTarget` + 原子 `BitBlt`）。
///
/// 相比传统 `ID2D1HwndRenderTarget`：
/// - 100% 写入标准 Win32 GDI 重定向表面，彻底免疫 Win11 Mica `#F3F3F3` 覆写与 `BeginPaint`/`EndPaint` 冲突；
/// - 缓存上一帧完整 DIB，即便 `WM_PAINT` 在互斥锁瞬态竞争时重入也能立刻呈现最近有效帧（0ms 空板）；
/// - 窗口关闭或冷路径释放时立即销毁 DIB 与 RenderTarget，保持 0 MB 闲置残留。
struct OcrOffscreenBackbuffer {
    mem_dc: HDC,
    dib: HBITMAP,
    old_obj: HGDIOBJ,
    bits: *mut c_void,
    width: i32,
    height: i32,
    dc_target: Option<ID2D1DCRenderTarget>,
    has_frame: bool,
}

impl Default for OcrOffscreenBackbuffer {
    fn default() -> Self {
        Self {
            mem_dc: HDC::default(),
            dib: HBITMAP::default(),
            old_obj: HGDIOBJ::default(),
            bits: null_mut(),
            width: 0,
            height: 0,
            dc_target: None,
            has_frame: false,
        }
    }
}

impl OcrOffscreenBackbuffer {
    fn reset_dib(&mut self) {
        unsafe {
            if !self.mem_dc.is_invalid() && !self.old_obj.0.is_null() {
                let _ = SelectObject(self.mem_dc, self.old_obj);
                self.old_obj = HGDIOBJ::default();
            }
            if !self.dib.0.is_null() {
                let _ = DeleteObject(self.dib.into());
                self.dib = HBITMAP::default();
            }
        }
        self.bits = null_mut();
        self.width = 0;
        self.height = 0;
        self.has_frame = false;
    }

    fn release(&mut self) {
        self.dc_target = None;
        self.reset_dib();
        unsafe {
            if !self.mem_dc.is_invalid() {
                let _ = DeleteDC(self.mem_dc);
                self.mem_dc = HDC::default();
            }
        }
    }

    fn ensure_dib(&mut self, width: i32, height: i32) -> Result<HDC, String> {
        let w = width.max(1);
        let h = height.max(1);
        unsafe {
            if self.mem_dc.is_invalid() {
                self.mem_dc = CreateCompatibleDC(None);
                if self.mem_dc.is_invalid() {
                    return Err("OcrOffscreenBackbuffer: CreateCompatibleDC failed".to_string());
                }
            }
            if self.width != w || self.height != h || self.dib.0.is_null() || self.bits.is_null() {
                self.reset_dib();
                let bmi = BITMAPINFO {
                    bmiHeader: BITMAPINFOHEADER {
                        biSize: size_of::<BITMAPINFOHEADER>() as u32,
                        biWidth: w,
                        biHeight: -h,
                        biPlanes: 1,
                        biBitCount: 32,
                        biCompression: BI_RGB.0,
                        ..Default::default()
                    },
                    ..Default::default()
                };
                let mut bits: *mut c_void = null_mut();
                let dib = CreateDIBSection(
                    Some(self.mem_dc),
                    &bmi,
                    DIB_RGB_COLORS,
                    &mut bits,
                    None,
                    0,
                )
                .map_err(|e| format!("OcrOffscreenBackbuffer: CreateDIBSection failed: {e}"))?;
                if bits.is_null() {
                    let _ = DeleteObject(dib.into());
                    return Err("OcrOffscreenBackbuffer: DIB bits null".to_string());
                }
                self.old_obj = SelectObject(self.mem_dc, dib.into());
                self.dib = dib;
                self.bits = bits;
                self.width = w;
                self.height = h;
            }
            Ok(self.mem_dc)
        }
    }

    fn ensure_dc_target(&mut self, gfx: &SharedGraphics) -> Result<ID2D1DCRenderTarget, String> {
        if let Some(ref rt) = self.dc_target {
            return Ok(rt.clone());
        }
        let make = |rt_type| {
            let props = D2D1_RENDER_TARGET_PROPERTIES {
                r#type: rt_type,
                pixelFormat: D2D1_PIXEL_FORMAT {
                    format: DXGI_FORMAT_B8G8R8A8_UNORM,
                    alphaMode: D2D1_ALPHA_MODE_PREMULTIPLIED,
                },
                dpiX: 96.0,
                dpiY: 96.0,
                usage: D2D1_RENDER_TARGET_USAGE_NONE,
                minLevel: Default::default(),
            };
            unsafe { gfx.d2d_factory.CreateDCRenderTarget(&props) }
        };
        let created = make(D2D1_RENDER_TARGET_TYPE_DEFAULT)
            .or_else(|_| make(D2D1_RENDER_TARGET_TYPE_SOFTWARE))
            .map_err(|e| format!("OcrOffscreenBackbuffer: CreateDCRenderTarget failed: {e}"))?;
        self.dc_target = Some(created.clone());
        Ok(created)
    }

    #[allow(clippy::too_many_arguments)]
    fn render_scene(
        &mut self,
        gfx: &SharedGraphics,
        icons: &mut IconCache,
        pw: u32,
        ph: u32,
        eff_scale: f32,
        win: &mut OcrResultWindow,
        palette: &ThemePalette,
    ) -> Result<(), String> {
        let w = pw.max(1) as i32;
        let h = ph.max(1) as i32;
        let mem_dc = self.ensure_dib(w, h)?;
        let bind_rect = RECT {
            left: 0,
            top: 0,
            right: w,
            bottom: h,
        };
        let aa_mode = if should_use_cleartype_for_scale(eff_scale) {
            D2D1_TEXT_ANTIALIAS_MODE_CLEARTYPE
        } else {
            D2D1_TEXT_ANTIALIAS_MODE_GRAYSCALE
        };

        for attempt in 0..2 {
            let dc_rt = self.ensure_dc_target(gfx)?;
            if let Err(e) = unsafe { dc_rt.BindDC(mem_dc, &bind_rect) } {
                self.dc_target = None;
                if attempt == 0 {
                    continue;
                }
                return Err(format!("OcrOffscreenBackbuffer: BindDC failed: {e}"));
            }
            let rt: ID2D1RenderTarget = dc_rt
                .cast()
                .map_err(|e| format!("OcrOffscreenBackbuffer: cast rt failed: {e}"))?;
            let brush = unsafe { rt.CreateSolidColorBrush(&rgba(1.0, 1.0, 1.0, 1.0), None) }
                .map_err(|e| format!("OcrOffscreenBackbuffer: CreateSolidColorBrush failed: {e}"))?;
            unsafe {
                rt.SetTextAntialiasMode(aa_mode);
                rt.BeginDraw();
                draw_ocr_workbench_scene_d2d(
                    gfx,
                    &rt,
                    &brush,
                    icons,
                    w as f32,
                    h as f32,
                    win,
                    palette,
                );
                match rt.EndDraw(None, None) {
                    Ok(()) => {
                        let _ = GdiFlush();
                        self.has_frame = true;
                        return Ok(());
                    }
                    Err(e) => {
                        self.dc_target = None;
                        if attempt == 0 {
                            continue;
                        }
                        return Err(format!("OcrOffscreenBackbuffer: EndDraw failed: {e}"));
                    }
                }
            }
        }
        Ok(())
    }

    fn blit_to_dc(&self, target_dc: HDC) -> bool {
        if !self.has_frame
            || self.mem_dc.is_invalid()
            || target_dc.is_invalid()
            || self.width <= 0
            || self.height <= 0
        {
            return false;
        }
        unsafe {
            BitBlt(
                target_dc,
                0,
                0,
                self.width,
                self.height,
                Some(self.mem_dc),
                0,
                0,
                SRCCOPY,
            )
            .is_ok()
        }
    }

    fn present_to_hwnd(&self, hwnd: HWND) -> bool {
        if !self.has_frame || hwnd.is_invalid() {
            return false;
        }
        unsafe {
            let wdc = GetDC(Some(hwnd));
            if wdc.is_invalid() {
                return false;
            }
            let ok = self.blit_to_dc(wdc);
            let _ = ReleaseDC(Some(hwnd), wdc);
            if ok {
                let _ = ValidateRect(Some(hwnd), None);
            }
            ok
        }
    }
}

impl Drop for OcrOffscreenBackbuffer {
    fn drop(&mut self) {
        self.release();
    }
}

thread_local! {
    static OCR_RENDER_SURFACES: RefCell<HashMap<isize, OcrOffscreenBackbuffer>> = RefCell::new(HashMap::new());
    static OCR_ICON_CACHE: RefCell<IconCache> = RefCell::new(IconCache::new());
}

#[inline]
fn rr(l: f32, t: f32, r: f32, b: f32, radius: f32) -> D2D1_ROUNDED_RECT {
    D2D1_ROUNDED_RECT {
        rect: rect_f(l, t, r, b),
        radiusX: radius,
        radiusY: radius,
    }
}

pub fn release_surface_for_hwnd(hwnd: HWND) {
    if hwnd.is_invalid() {
        return;
    }
    let key = hwnd.0 as isize;
    OCR_RENDER_SURFACES.with(|map| {
        if let Some(mut s) = map.borrow_mut().remove(&key) {
            s.release();
        }
    });
}

pub(crate) fn release_ocr_thread_local_caches() {
    OCR_RENDER_SURFACES.with(|map| {
        for surf in map.borrow_mut().values_mut() {
            surf.release();
        }
        map.borrow_mut().clear();
    });
    OCR_ICON_CACHE.with(|ic| ic.borrow().clear());
}

/// 当 `WM_PAINT` 在互斥锁竞争期重入时，立刻将最近完成的离屏帧原子贴出（0ms 白板防线）。
pub fn blit_cached_backbuffer_to_dc(hwnd: HWND, target_dc: HDC) -> bool {
    if hwnd.is_invalid() || target_dc.is_invalid() {
        return false;
    }
    let key = hwnd.0 as isize;
    OCR_RENDER_SURFACES.with(|map| {
        map.borrow()
            .get(&key)
            .is_some_and(|buf| buf.blit_to_dc(target_dc))
    })
}

type FnDwmExtendFrame = unsafe extern "system" fn(HWND, *const MARGINS) -> HRESULT;
type FnDwmSetWindowAttribute =
    unsafe extern "system" fn(HWND, u32, *const c_void, u32) -> HRESULT;

fn dynamic_dwm_extend_frame(hwnd: HWND) {
    static PROC: OnceLock<Option<FnDwmExtendFrame>> = OnceLock::new();
    let func_opt = *PROC.get_or_init(|| unsafe {
        let dll = to_wide_null("dwmapi.dll");
        let hmod = GetModuleHandleW(PCWSTR(dll.as_ptr()))
            .or_else(|_| LoadLibraryW(PCWSTR(dll.as_ptr())))
            .ok()?;
        let p = GetProcAddress(hmod, PCSTR(c"DwmExtendFrameIntoClientArea".as_ptr().cast()))?;
        Some(std::mem::transmute::<unsafe extern "system" fn() -> isize, FnDwmExtendFrame>(p))
    });
    if let Some(f) = func_opt {
        // 仅扩展 1px 底边保留 Win11 硬件圆角与原生立体阴影，绝不把 Mica 玻璃蔓延进实底自绘客户区
        let margins = MARGINS {
            cxLeftWidth: 0,
            cxRightWidth: 0,
            cyTopHeight: 0,
            cyBottomHeight: 1,
        };
        unsafe {
            let _ = f(hwnd, &margins);
        }
    }
}

/// 同步沉浸式暗色边框并强制禁用 `DWMSBT_MAINWINDOW` (Mica) 防止 Win11 DWM 将实底自绘窗覆写为 `#F3F3F3` 空板。
fn apply_opaque_dwm_frame_and_dark(hwnd: HWND, is_dark: bool) {
    if hwnd.is_invalid() || unsafe { !IsWindow(Some(hwnd)).as_bool() } {
        return;
    }
    static SET_ATTR: OnceLock<Option<FnDwmSetWindowAttribute>> = OnceLock::new();
    let func_opt = *SET_ATTR.get_or_init(|| unsafe {
        let dll = to_wide_null("dwmapi.dll");
        let hmod = GetModuleHandleW(PCWSTR(dll.as_ptr()))
            .or_else(|_| LoadLibraryW(PCWSTR(dll.as_ptr())))
            .ok()?;
        let p = GetProcAddress(hmod, PCSTR(c"DwmSetWindowAttribute".as_ptr().cast()))?;
        Some(std::mem::transmute::<unsafe extern "system" fn() -> isize, FnDwmSetWindowAttribute>(p))
    });
    if let Some(func) = func_opt {
        let dark_val: i32 = if is_dark { 1 } else { 0 };
        let none_backdrop: i32 = DWMSBT_NONE.0;
        unsafe {
            let _ = func(
                hwnd,
                DWMWA_USE_IMMERSIVE_DARK_MODE.0 as u32,
                (&dark_val as *const i32).cast(),
                size_of::<i32>() as u32,
            );
            let _ = func(
                hwnd,
                DWMWA_SYSTEMBACKDROP_TYPE.0 as u32,
                (&none_backdrop as *const i32).cast(),
                size_of::<i32>() as u32,
            );
        }
    }
    dynamic_dwm_extend_frame(hwnd);
}

fn raise_ocr_window_to_front(hwnd: HWND, always_on_top: bool) {
    unsafe {
        let _ = SetWindowPos(
            hwnd,
            Some(HWND_TOPMOST),
            0,
            0,
            0,
            0,
            SWP_NOMOVE | SWP_NOSIZE | SWP_SHOWWINDOW,
        );
        if !always_on_top {
            let _ = SetWindowPos(
                hwnd,
                Some(HWND_NOTOPMOST),
                0,
                0,
                0,
                0,
                SWP_NOMOVE | SWP_NOSIZE | SWP_SHOWWINDOW,
            );
        }
        let _ = BringWindowToTop(hwnd);
        let _ = SetForegroundWindow(hwnd);
        let fg = GetForegroundWindow();
        if fg != hwnd && !fg.is_invalid() {
            let fg_tid = GetWindowThreadProcessId(fg, None);
            let cur_tid = GetCurrentThreadId();
            if fg_tid != 0 && fg_tid != cur_tid {
                let attached = AttachThreadInput(cur_tid, fg_tid, true).as_bool();
                let _ = BringWindowToTop(hwnd);
                let _ = SetForegroundWindow(hwnd);
                if attached {
                    let _ = AttachThreadInput(cur_tid, fg_tid, false);
                }
            }
        }
    }
}

fn ensure_class_registered() {
    static CLASS_REG: OnceLock<()> = OnceLock::new();
    CLASS_REG.get_or_init(|| unsafe {
        let class_w = to_wide_null(CLASS_OCR_RESULT);
        let hinst: HINSTANCE = GetModuleHandleW(None).unwrap_or_default().into();
        let wc = WNDCLASSEXW {
            cbSize: std::mem::size_of::<WNDCLASSEXW>() as u32,
            style: CS_HREDRAW | CS_VREDRAW | CS_DBLCLKS,
            lpfnWndProc: Some(input::ocr_result_wnd_proc),
            hInstance: hinst,
            hCursor: LoadCursorW(None, IDC_ARROW).unwrap_or_default(),
            hbrBackground: HBRUSH::default(),
            lpszClassName: PCWSTR(class_w.as_ptr()),
            ..Default::default()
        };
        let _ = RegisterClassExW(&wc);
    });
}

pub fn ensure_ocr_host_window(win: &mut OcrResultWindow) -> Result<HWND, String> {
    if win.hwnd_raw != 0 {
        let existing = HWND(win.hwnd_raw as *mut c_void);
        if unsafe { IsWindow(Some(existing)).as_bool() } {
            return Ok(existing);
        }
        win.hwnd_raw = 0;
    }

    ensure_class_registered();
    let class_w = to_wide_null(CLASS_OCR_RESULT);
    let title_w = to_wide_null(
        &OverlayI18n::global().tr("Tools3000 OCR 工作台", "Tools3000 OCR Workbench"),
    );
    let hinst: HINSTANCE = unsafe { GetModuleHandleW(None).unwrap_or_default().into() };
    let ex_style = if win.always_on_top {
        WS_EX_APPWINDOW | WS_EX_TOPMOST
    } else {
        WS_EX_APPWINDOW
    };
    let style = WS_OVERLAPPEDWINDOW | WS_CLIPCHILDREN;

    let hwnd = unsafe {
        CreateWindowExW(
            ex_style,
            PCWSTR(class_w.as_ptr()),
            PCWSTR(title_w.as_ptr()),
            style,
            win.window_rect.x,
            win.window_rect.y,
            win.window_rect.width.max(480),
            win.window_rect.height.max(320),
            None,
            None,
            Some(hinst),
            None,
        )
    }
    .map_err(|e| format!("CreateWindowExW(OcrResultWindow) failed: {e}"))?;

    win.hwnd_raw = hwnd.0 as usize;
    unsafe {
        DragAcceptFiles(hwnd, true);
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

    let snap = OverlayThemeHub::global().snapshot();
    apply_opaque_dwm_frame_and_dark(hwnd, snap.effective_dark);

    win.dpi_scale = compute_effective_ui_scale(Some(hwnd));
    let radius = (10.0 * win.dpi_scale).round() as i32;
    let _ = apply_overlay_rounded_corners(
        hwnd,
        win.window_rect.width,
        win.window_rect.height,
        if win.is_window_zoomed_or_maximized() { 0 } else { radius },
    );

    Ok(hwnd)
}

/// 实机宿主窗口渲染入口（主动重绘）。
pub fn render_live_window(win: &mut OcrResultWindow) -> Result<(), String> {
    render_live_window_internal(win, None)
}

/// 供 `WM_PAINT` 直接在 `BeginPaint` 的 `HDC` 内原子贴图的渲染入口。
pub fn render_live_window_to_dc(win: &mut OcrResultWindow, target_dc: HDC) -> Result<(), String> {
    render_live_window_internal(win, Some(target_dc))
}

fn render_live_window_internal(
    win: &mut OcrResultWindow,
    target_dc: Option<HDC>,
) -> Result<(), String> {
    if !win.visible {
        return Ok(());
    }
    let hwnd = ensure_ocr_host_window(win)?;

    if cfg!(test) {
        unsafe {
            let _ = ShowWindow(hwnd, SW_HIDE);
        }
        return Ok(());
    }

    let eff_scale = compute_effective_ui_scale(Some(hwnd));
    win.dpi_scale = eff_scale;

    let snap = OverlayThemeHub::global().snapshot();
    let was_visible = unsafe { IsWindowVisible(hwnd).as_bool() };
    if !was_visible {
        unsafe {
            let _ = SetWindowPos(
                hwnd,
                None,
                win.window_rect.x,
                win.window_rect.y,
                win.window_rect.width.max(480),
                win.window_rect.height.max(320),
                SWP_NOZORDER | SWP_NOACTIVATE | SWP_FRAMECHANGED,
            );
        }
    }

    let mut cr = RECT::default();
    let _ = unsafe { GetClientRect(hwnd, &mut cr) };
    let pw = (cr.right - cr.left).max(1) as u32;
    let ph = (cr.bottom - cr.top).max(1) as u32;
    if !win.maximized {
        win.window_rect.width = pw as i32;
        win.window_rect.height = ph as i32;
    }

    let radius = if win.is_window_zoomed_or_maximized() {
        0
    } else {
        (10.0 * eff_scale).round() as i32
    };

    let palette = OverlayThemeHub::global().current_palette();
    let key = hwnd.0 as isize;
    // 关键防白板时序：先在离屏 DIB 完整绘出首帧，再 ShowWindow 并立即原子 BitBlt 呈递，
    // 彻底杜绝首次显示瞬间出现 1 帧空板或 WM_PAINT 锁竞争刷白！
    let rendered = with_overlay_gfx(|gfx| {
        OCR_RENDER_SURFACES.with(|map| {
            let mut map = map.borrow_mut();
            let surf = map.entry(key).or_default();
            OCR_ICON_CACHE.with(|ic| {
                let mut icons = ic.borrow_mut();
                surf.render_scene(gfx, &mut icons, pw, ph, eff_scale, win, &palette)
            })
        })
    });
    match rendered {
        Some(Ok(())) => {}
        Some(Err(err)) => return Err(err),
        None => return Err("SharedGraphics unavailable for OcrResultWindow".to_string()),
    }

    if !was_visible {
        unsafe {
            let _ = ShowWindow(hwnd, if win.maximized { SW_MAXIMIZE } else { SW_SHOW });
        }
        mark_window_visible(
            "ocr_result_window",
            hwnd,
            pw as i32,
            ph as i32,
            radius,
            now_epoch_ms(),
        );
        // mark_window_visible 会调用 DwmBackdropCache::sync_window；立即覆写 DWMSBT_NONE 防止 Win11 Mica 盖白客户区
        apply_opaque_dwm_frame_and_dark(hwnd, snap.effective_dark);
        let _ = apply_overlay_rounded_corners(hwnd, pw as i32, ph as i32, radius);
        raise_ocr_window_to_front(hwnd, win.always_on_top);
    } else {
        apply_opaque_dwm_frame_and_dark(hwnd, snap.effective_dark);
        let _ = apply_overlay_rounded_corners(hwnd, pw as i32, ph as i32, radius);
    }

    OCR_RENDER_SURFACES.with(|map| {
        if let Some(surf) = map.borrow().get(&key) {
            if let Some(hdc) = target_dc {
                let _ = surf.blit_to_dc(hdc);
            } else {
                let _ = surf.present_to_hwnd(hwnd);
            }
        }
    });
    Ok(())
}

/// 供防回归单测验证离屏双缓冲 `OcrOffscreenBackbuffer` 像素输出（返回 BGRA 原始字节与宽高）。
#[cfg(test)]
pub(crate) fn render_backbuffer_pixels_for_test(
    win: &mut OcrResultWindow,
    pw: u32,
    ph: u32,
) -> Result<Vec<u8>, String> {
    let palette = OverlayThemeHub::global().current_palette();
    let eff_scale = win.dpi_scale.max(1.0);
    with_overlay_gfx(|gfx| {
        let mut buf = OcrOffscreenBackbuffer::default();
        let mut icons = IconCache::new();
        buf.render_scene(gfx, &mut icons, pw, ph, eff_scale, win, &palette)?;
        let len = (buf.width as usize) * (buf.height as usize) * 4;
        let pixels = unsafe { std::slice::from_raw_parts(buf.bits as *const u8, len).to_vec() };
        buf.release();
        Ok(pixels)
    })
    .unwrap_or_else(|| Err("SharedGraphics unavailable in test".to_string()))
}

/// M4 `--snapshot-phase3` 离线 D2D 快照与单测共享渲染入口。
pub fn render_ocr_workbench_snapshot_to_d2d_impl(
    gfx: &SharedGraphics,
    rt: &ID2D1RenderTarget,
    rect: RectF,
    win: &mut OcrResultWindow,
    palette: &ThemePalette,
) {
    let w = rect.width().max(320.0);
    let h = rect.height().max(240.0);
    let prev_rect = win.window_rect;
    win.window_rect.width = w.round() as i32;
    win.window_rect.height = h.round() as i32;

    let Ok(brush) = (unsafe { rt.CreateSolidColorBrush(&rgba(1.0, 1.0, 1.0, 1.0), None) }) else {
        win.window_rect = prev_rect;
        return;
    };

    let mut prev_xf = Matrix3x2::identity();
    unsafe {
        rt.GetTransform(&mut prev_xf);
        let shift = Matrix3x2::translation(rect.left, rect.top);
        rt.SetTransform(&(shift * prev_xf));
    }

    OCR_ICON_CACHE.with(|ic| {
        let mut icons = ic.borrow_mut();
        draw_ocr_workbench_scene_d2d(gfx, rt, &brush, &mut icons, w, h, win, palette);
    });

    unsafe {
        rt.SetTransform(&prev_xf);
    }
    win.window_rect = prev_rect;
}

/// 实机窗与离线快照共用的纯 Direct2D 场景绘制。
#[allow(clippy::too_many_arguments)]
pub fn draw_ocr_workbench_scene_d2d(
    gfx: &SharedGraphics,
    rt: &ID2D1RenderTarget,
    brush: &ID2D1SolidColorBrush,
    icons: &mut IconCache,
    total_w: f32,
    total_h: f32,
    win: &mut OcrResultWindow,
    pal: &ThemePalette,
) {
    let s = OcrResultViewMath::safe_scale(win.dpi_scale);

    // 1. 整体窗口实底背景（强制 Alpha=1.0 杜绝 Mica/Acrylic 半透明色板在 DIB 中留残余透穿）+ WCAG AAA 外框描边
    unsafe {
        rt.Clear(Some(&color_to_d2d(pal.panel_bg.with_alpha(1.0))));
        brush.SetColor(&color_to_d2d(pal.panel_outer_border));
        rt.DrawRectangle(&rect_f(0.5, 0.5, total_w - 0.5, total_h - 0.5), brush, 1.0, None);
    }

    // 2. 顶部 44px 标题与主工具栏
    draw_header_bar(gfx, rt, brush, icons, total_w, win, pal, s);

    // 3. 左画布与右工作台区
    let canvas_pane = canvas_view::canvas_pane_rect_for_size(win, total_w, total_h);
    let wb_pane = workbench_pane::workbench_pane_rect_for_size(win, total_w, total_h);

    if canvas_pane.is_valid() {
        canvas_view::draw_canvas_pane(gfx, rt, brush, icons, canvas_pane, win, pal, s);
    }
    if win.view_mode == OcrViewMode::Split && canvas_pane.is_valid() && wb_pane.is_valid() {
        let mid_x = if OverlayI18n::global().is_rtl() {
            (wb_pane.right + canvas_pane.left) * 0.5
        } else {
            (canvas_pane.right + wb_pane.left) * 0.5
        };
        let div_h = ((canvas_pane.height() * 0.18).min(88.0 * s)).max(32.0 * s);
        let mid_y = (canvas_pane.top + canvas_pane.bottom) * 0.5;
        unsafe {
            brush.SetColor(&color_to_d2d(pal.divider.with_alpha(0.65)));
            rt.FillRoundedRectangle(
                &rr(
                    mid_x - 1.5 * s,
                    mid_y - div_h * 0.5,
                    mid_x + 1.5 * s,
                    mid_y + div_h * 0.5,
                    1.5 * s,
                ),
                brush,
            );
        }
    }
    if wb_pane.is_valid() {
        workbench_pane::draw_workbench_pane(gfx, rt, brush, icons, wb_pane, win, pal, s);
    }

    // 4. 底部状态栏与快捷主操作
    draw_footer_bar(gfx, rt, brush, icons, total_w, total_h, win, pal, s);
}

#[allow(clippy::too_many_arguments)]
fn draw_header_bar(
    gfx: &SharedGraphics,
    rt: &ID2D1RenderTarget,
    brush: &ID2D1SolidColorBrush,
    icons: &mut IconCache,
    total_w: f32,
    win: &mut OcrResultWindow,
    pal: &ThemePalette,
    s: f32,
) {
    win.cached_header_items.clear();
    let i18n = OverlayI18n::global();
    let header_h = HEADER_HEIGHT_BASE * s;

    unsafe {
        brush.SetColor(&color_to_d2d(pal.panel_bg));
        rt.FillRectangle(&rect_f(0.0, 0.0, total_w, header_h), brush);
        brush.SetColor(&color_to_d2d(pal.divider.with_alpha(0.60)));
        rt.FillRectangle(&rect_f(0.0, header_h - 1.0, total_w, header_h), brush);
    }

    let y0 = 7.0 * s;
    let bh = (header_h - 14.0 * s).max(26.0 * s);
    let mut lx = 12.0 * s;

    // 1:1 顶栏左端 `[历史 (N)]` 下拉菜单按钮（最近 20 条识别快照）
    if !win.history_entries.is_empty() {
        let hist_lbl = i18n.tr_fmt(
            "历史 ({0})",
            "History ({0})",
            &[&win.history_entries.len().to_string()],
        );
        let hw = estimate_pill_width(&hist_lbl, false, s).max(64.0 * s);
        let hr = FloatRect::new(lx, y0, lx + hw, y0 + bh);
        draw_header_pill_btn(
            gfx,
            rt,
            brush,
            icons,
            hr,
            &hist_lbl,
            None,
            false,
            win.hover_header_action == Some(HeaderAction::HistoryMenu),
            true,
            pal,
            s,
        );
        win.cached_header_items.push(HeaderHitItem {
            action: HeaderAction::HistoryMenu,
            rect: hr,
            label: hist_lbl,
            active: false,
            enabled: true,
        });
        lx = hr.right + 8.0 * s;
    }

    // 左端三视图切换胶囊：[原位 | 对照 | 文本]
    let view_specs = [
        (HeaderAction::ViewInPlace, i18n.tr("原位", "In-Place"), win.view_mode == OcrViewMode::InPlace),
        (HeaderAction::ViewSplit, i18n.tr("对照", "Split"), win.view_mode == OcrViewMode::Split),
        (HeaderAction::ViewText, i18n.tr("文本", "Text"), win.view_mode == OcrViewMode::Text),
    ];
    let group_start = lx;
    let mut seg_rects = Vec::with_capacity(3);
    for (_, label, _) in &view_specs {
        let w = estimate_pill_width(label, false, s).max(46.0 * s);
        seg_rects.push(FloatRect::new(lx, y0, lx + w, y0 + bh));
        lx += w + 2.0 * s;
    }
    let group_end = lx - 2.0 * s;
    unsafe {
        brush.SetColor(&color_to_d2d(pal.panel_hover_bg));
        rt.FillRoundedRectangle(
            &rr(group_start - 2.0 * s, y0 - 1.0 * s, group_end + 2.0 * s, y0 + bh + 1.0 * s, 8.0 * s),
            brush,
        );
    }
    for (idx, (act, label, active)) in view_specs.into_iter().enumerate() {
        let r = seg_rects[idx];
        let hov = win.hover_header_action == Some(act);
        if active || hov {
            unsafe {
                brush.SetColor(&color_to_d2d(if active {
                    pal.accent_soft_bg
                } else {
                    pal.hover_bg
                }));
                rt.FillRoundedRectangle(&rr(r.left, r.top, r.right, r.bottom, 6.5 * s), brush);
                if active {
                    brush.SetColor(&color_to_d2d(pal.accent_border));
                    rt.DrawRoundedRectangle(&rr(r.left, r.top, r.right, r.bottom, 6.5 * s), brush, 1.0 * s, None);
                }
            }
        }
        draw_themed_text_d2d(
            gfx,
            rt,
            &label,
            RectF::new(r.left, r.top, r.right, r.bottom),
            if active { pal.accent_text } else { pal.primary_text },
            (12.0 * s).max(MIN_ACCESSIBLE_FONT_PX),
            if active { TextWeight::SemiBold } else { TextWeight::Medium },
            TextAlign::Center,
            TextParaAlign::Center,
        );
        win.cached_header_items.push(HeaderHitItem {
            action: act,
            rect: r,
            label,
            active,
            enabled: true,
        });
    }
    lx = group_end + 8.0 * s;

    if win.view_mode != OcrViewMode::Text {
        let style_label = match win.inplace_style {
            OcrInPlaceStyle::Overlay => i18n.tr("底图", "Image"),
            OcrInPlaceStyle::CleanLayout => i18n.tr("版面", "Layout"),
        };
        let sw = estimate_pill_width(&style_label, true, s).max(58.0 * s);
        let sr = FloatRect::new(lx, y0, lx + sw, y0 + bh);
        let active = win.inplace_style == OcrInPlaceStyle::CleanLayout;
        draw_header_pill_btn(
            gfx,
            rt,
            brush,
            icons,
            sr,
            &style_label,
            Some(LucideIcon::Layers),
            active,
            win.hover_header_action == Some(HeaderAction::ToggleInPlaceStyle),
            true,
            pal,
            s,
        );
        win.cached_header_items.push(HeaderHitItem {
            action: HeaderAction::ToggleInPlaceStyle,
            rect: sr,
            label: style_label,
            active,
            enabled: true,
        });
        lx = sr.right + 8.0 * s;
    }

    let engine_label = format_engine_badge(win);
    let badge_w = estimate_pill_width(&engine_label, false, s).min(190.0 * s);
    let chrome = OcrResultViewMath::compute_window_chrome_buttons(total_w, 0.0, header_h, s);

    // 右端原生三连控矢量按钮
    let chrome_btns = [
        (HeaderAction::Close, chrome.close_rect, WindowChromeButton::Close, LucideIcon::Close, true),
        (
            HeaderAction::MaximizeRestore,
            chrome.maximize_rect,
            WindowChromeButton::MaximizeRestore,
            if win.is_window_zoomed_or_maximized() {
                LucideIcon::Restore
            } else {
                LucideIcon::Maximize
            },
            false,
        ),
        (HeaderAction::Minimize, chrome.minimize_rect, WindowChromeButton::Minimize, LucideIcon::Minus, false),
    ];
    for (act, r, _, ic, is_close) in chrome_btns {
        let hov = win.hover_header_action == Some(act);
        if hov {
            unsafe {
                brush.SetColor(&color_to_d2d(if is_close {
                    ColorF::from_hex(0xE11D48, 0.92)
                } else {
                    pal.hover_bg
                }));
                rt.FillRoundedRectangle(&rr(r.left, r.top, r.right, r.bottom, 6.0 * s), brush);
            }
        }
        let isz = 13.0 * s;
        let fg = if hov && is_close {
            ColorF::WHITE
        } else {
            pal.icon_default
        };
        icons.draw_icon(
            gfx,
            rt,
            brush,
            ic,
            (r.left + r.right - isz) * 0.5,
            (r.top + r.bottom - isz) * 0.5,
            isz,
            color_to_d2d(fg),
            1.5 * s,
            false,
        );
        win.cached_header_items.push(HeaderHitItem {
            action: act,
            rect: r,
            label: String::new(),
            active: false,
            enabled: true,
        });
    }

    // 置顶开关
    let mut rx = chrome.minimize_rect.left - 8.0 * s;
    let pin_w = 28.0 * s;
    let pin_top_rect = FloatRect::new(rx - pin_w, y0, rx, y0 + bh);
    let pin_hov = win.hover_header_action == Some(HeaderAction::PinTop);
    if win.always_on_top || pin_hov {
        unsafe {
            brush.SetColor(&color_to_d2d(if win.always_on_top {
                pal.accent_soft_bg
            } else {
                pal.hover_bg
            }));
            rt.FillRoundedRectangle(
                &rr(pin_top_rect.left, pin_top_rect.top, pin_top_rect.right, pin_top_rect.bottom, 7.0 * s),
                brush,
            );
        }
    }
    let pin_isz = 13.0 * s;
    icons.draw_icon(
        gfx,
        rt,
        brush,
        LucideIcon::Pin,
        (pin_top_rect.left + pin_top_rect.right - pin_isz) * 0.5,
        (pin_top_rect.top + pin_top_rect.bottom - pin_isz) * 0.5,
        pin_isz,
        color_to_d2d(if win.always_on_top { pal.accent_text } else { pal.secondary_text }),
        1.5 * s,
        win.always_on_top,
    );
    win.cached_header_items.push(HeaderHitItem {
        action: HeaderAction::PinTop,
        rect: pin_top_rect,
        label: i18n.tr("窗口置顶", "Always on Top").to_string(),
        active: win.always_on_top,
        enabled: true,
    });
    rx = pin_top_rect.left - 8.0 * s;

    let badge_opts = TextDrawOptions {
        wrap: false,
        ellipsis: true,
        allow_rtl: false,
        respect_text_scale: false,
        ..Default::default()
    };
    if rx - (lx + 12.0 * s) > badge_w + 18.0 * s {
        let br = FloatRect::new(lx, y0 + 2.0 * s, lx + badge_w, y0 + bh - 2.0 * s);
        unsafe {
            brush.SetColor(&color_to_d2d(pal.chip_bg));
            rt.FillRoundedRectangle(&rr(br.left, br.top, br.right, br.bottom, 6.0 * s), brush);
            brush.SetColor(&color_to_d2d(pal.chip_border));
            rt.DrawRoundedRectangle(&rr(br.left, br.top, br.right, br.bottom, 6.0 * s), brush, 0.8 * s, None);
        }
        draw_themed_text_with_options_d2d(
            gfx,
            rt,
            &engine_label,
            RectF::new(br.left + 6.0 * s, br.top, br.right - 6.0 * s, br.bottom),
            pal.secondary_text,
            (11.8 * s).max(MIN_ACCESSIBLE_FONT_PX),
            TextWeight::Medium,
            TextAlign::Center,
            TextParaAlign::Center,
            &badge_opts,
        );
        lx = br.right + 10.0 * s;
    }

    let is_text_mode = win.view_mode == OcrViewMode::Text || win.cached_source_bgra.is_none();
    let tr_label = if win.translate_in_flight || win.document.translation_pane.in_flight {
        i18n.tr("正在翻译...", "Translating...")
    } else if is_text_mode {
        if win.document.translation_pane.showing_translated {
            i18n.tr("显示原文", "Show Original")
        } else {
            i18n.tr("翻译文本", "Translate Text")
        }
    } else if win.showing_translated {
        i18n.tr("还原原文", "Reset")
    } else {
        i18n.tr("原位翻译", "Translate")
    };
    let pin_label = if is_text_mode {
        i18n.tr("贴为文本", "Pin Text")
    } else {
        i18n.tr("贴图", "Pin")
    };
    let copy_label = if !canvas_view::selected_canvas_text(win).is_empty()
        || !workbench_pane::selected_text_or_rows_utf8(win).is_empty()
    {
        i18n.tr("复制选区", "Copy Selected")
    } else if win.showing_translated || win.document.translation_pane.showing_translated {
        i18n.tr("复制译文", "Copy Trans.")
    } else {
        i18n.tr("复制全文", "Copy All")
    };

    let can_translate = if is_text_mode {
        !win.document.text_utf8().trim().is_empty()
    } else {
        !win.ocr_line_boxes.is_empty()
    };
    let can_pin = if is_text_mode {
        !win.document.text_utf8().trim().is_empty()
    } else {
        win.cached_source_bgra.is_some()
    };

    let mut action_pills: Vec<(HeaderAction, String, Option<LucideIcon>, bool, bool)> = vec![
        (HeaderAction::CopyAll, copy_label, Some(LucideIcon::Copy), false, true),
        (HeaderAction::ExportMd, i18n.tr("导出", "Export"), None, false, true),
        (HeaderAction::Pin, pin_label, Some(LucideIcon::Pin), false, can_pin),
        (HeaderAction::MergeLines, i18n.tr("合并段落", "Merge Lines"), None, win.merge_paragraphs, true),
        (
            HeaderAction::Translate,
            tr_label,
            None,
            win.showing_translated
                || win.translate_in_flight
                || win.document.translation_pane.showing_translated
                || win.document.translation_pane.in_flight,
            can_translate,
        ),
        (HeaderAction::ToggleFindReplace, i18n.tr("查找替换", "Find & Replace"), Some(LucideIcon::Search), win.show_find_bar, true),
    ];
    if win.document.has_table() {
        action_pills.insert(
            2,
            (
                HeaderAction::ToggleTable,
                i18n.tr("表格预览", "Table View"),
                Some(LucideIcon::Layers),
                win.table_preview_mode,
                true,
            ),
        );
    }

    for (act, label, icon, active, enabled) in action_pills {
        let w = estimate_pill_width(&label, icon.is_some(), s);
        if rx - w < lx + 28.0 * s {
            break;
        }
        let r = FloatRect::new(rx - w, y0, rx, y0 + bh);
        draw_header_pill_btn(
            gfx,
            rt,
            brush,
            icons,
            r,
            &label,
            icon,
            active,
            win.hover_header_action == Some(act),
            enabled,
            pal,
            s,
        );
        win.cached_header_items.push(HeaderHitItem {
            action: act,
            rect: r,
            label,
            active,
            enabled,
        });
        rx = r.left - 6.0 * s;
    }
}

#[allow(clippy::too_many_arguments)]
fn draw_header_pill_btn(
    gfx: &SharedGraphics,
    rt: &ID2D1RenderTarget,
    brush: &ID2D1SolidColorBrush,
    icons: &mut IconCache,
    r: FloatRect,
    label: &str,
    icon: Option<LucideIcon>,
    active: bool,
    hovered: bool,
    enabled: bool,
    pal: &ThemePalette,
    s: f32,
) {
    let fill = if active {
        pal.accent_soft_bg
    } else if hovered && enabled {
        pal.chip_hover_bg
    } else {
        pal.chip_bg
    };
    let border = if active {
        pal.accent_border
    } else if hovered && enabled {
        pal.chip_hover_border
    } else {
        pal.chip_border
    };
    unsafe {
        brush.SetColor(&color_to_d2d(fill));
        rt.FillRoundedRectangle(&rr(r.left, r.top, r.right, r.bottom, 7.0 * s), brush);
        brush.SetColor(&color_to_d2d(border));
        rt.DrawRoundedRectangle(&rr(r.left, r.top, r.right, r.bottom, 7.0 * s), brush, 1.0 * s, None);
    }

    let fg = if !enabled {
        pal.muted_text.with_alpha(0.45)
    } else if active {
        pal.accent_text
    } else {
        pal.chip_text
    };
    let mut tx = r.left + 7.0 * s;
    if let Some(ic) = icon {
        let isz = 12.5 * s;
        icons.draw_icon(
            gfx,
            rt,
            brush,
            ic,
            tx,
            r.top + (r.height() - isz) * 0.5,
            isz,
            color_to_d2d(fg),
            1.5 * s,
            false,
        );
        tx += isz + 4.0 * s;
    }
    let opts = TextDrawOptions {
        wrap: false,
        ellipsis: true,
        allow_rtl: true,
        respect_text_scale: false,
        ..Default::default()
    };
    draw_themed_text_with_options_d2d(
        gfx,
        rt,
        label,
        RectF::new(tx, r.top, r.right - 6.0 * s, r.bottom),
        fg,
        (11.8 * s).max(MIN_ACCESSIBLE_FONT_PX),
        if active { TextWeight::SemiBold } else { TextWeight::Medium },
        TextAlign::Center,
        TextParaAlign::Center,
        &opts,
    );
}

#[allow(clippy::too_many_arguments)]
fn draw_footer_bar(
    gfx: &SharedGraphics,
    rt: &ID2D1RenderTarget,
    brush: &ID2D1SolidColorBrush,
    icons: &mut IconCache,
    total_w: f32,
    total_h: f32,
    win: &mut OcrResultWindow,
    pal: &ThemePalette,
    s: f32,
) {
    let i18n = OverlayI18n::global();
    let snap = OverlayThemeHub::global().snapshot();
    let fh = FOOTER_HEIGHT_BASE * s;
    let fy0 = total_h - fh;
    unsafe {
        brush.SetColor(&color_to_d2d(pal.panel_bg));
        rt.FillRectangle(&rect_f(0.0, fy0, total_w, total_h), brush);
        brush.SetColor(&color_to_d2d(pal.divider.with_alpha(0.60)));
        rt.FillRectangle(&rect_f(0.0, fy0, total_w, fy0 + 1.0), brush);
    }

    let full_text = win.document.text_utf8();
    let char_cnt = full_text.chars().count();
    let line_cnt = win.document.rows().len();
    let stats_str = i18n.tr_fmt(
        "{0} 字符  |  {1} 行",
        "{0} chars  |  {1} lines",
        &[&char_cnt.to_string(), &line_cnt.to_string()],
    );

    let now_ms = now_epoch_ms();
    let has_notice = !win.transient_notice.is_empty() && now_ms < win.transient_notice_until_ms;

    let close_w = 66.0 * s;
    let md_w = 82.0 * s;
    let copy_w = 96.0 * s;
    let by0 = fy0 + 7.0 * s;
    let by1 = total_h - 7.0 * s;
    let close_r = FloatRect::new(total_w - 12.0 * s - close_w, by0, total_w - 12.0 * s, by1);
    let md_r = FloatRect::new(close_r.left - 8.0 * s - md_w, by0, close_r.left - 8.0 * s, by1);
    let copy_r = FloatRect::new(md_r.left - 8.0 * s - copy_w, by0, md_r.left - 8.0 * s, by1);
    win.cached_footer_close_rect = close_r;
    win.cached_footer_md_rect = md_r;
    win.cached_footer_copy_rect = copy_r;
    win.cached_footer_guide_rect = FloatRect::default();

    let mut status_right = (copy_r.left - 12.0 * s).max(160.0 * s);
    // 低精度引擎（windows_ocr）且宽度充足时展示「高精度离线 OCR」一键引导胶囊
    if (win.active_engine.is_empty() || win.active_engine == "windows_ocr")
        && status_right > 340.0 * s
    {
        let guide_lbl = i18n.tr("升级高精度离线 OCR", "Upgrade Offline OCR");
        let gw = estimate_pill_width(&guide_lbl, false, s).min(168.0 * s);
        let gr = FloatRect::new(status_right - gw, by0, status_right, by1);
        win.cached_footer_guide_rect = gr;
        draw_header_pill_btn(
            gfx,
            rt,
            brush,
            icons,
            gr,
            &guide_lbl,
            None,
            false,
            win.hover_footer_btn == FooterButton::OfflineGuide,
            true,
            pal,
            s,
        );
        status_right = gr.left - 10.0 * s;
    }

    let status_opts = TextDrawOptions {
        wrap: false,
        ellipsis: true,
        allow_rtl: true,
        respect_text_scale: false,
        ..Default::default()
    };
    let status_text = if win.loading_busy {
        i18n.tr("正在识别处理中...", "Processing OCR...")
    } else if has_notice {
        win.transient_notice.clone()
    } else if !win.status_detail.trim().is_empty() {
        format!("{stats_str}  ·  {}", win.status_detail.trim())
    } else {
        stats_str
    };
    draw_themed_text_with_options_d2d(
        gfx,
        rt,
        &status_text,
        RectF::new(14.0 * s, fy0, status_right.max(120.0 * s), total_h),
        if win.loading_busy || has_notice {
            pal.accent_text
        } else {
            pal.secondary_text
        },
        (11.8 * s).max(MIN_ACCESSIBLE_FONT_PX),
        if win.loading_busy || has_notice {
            TextWeight::SemiBold
        } else {
            TextWeight::Medium
        },
        TextAlign::Leading,
        TextParaAlign::Center,
        &status_opts,
    );

    let gp = GlassPanelStyle {
        is_dark: pal.is_dark,
        shadow_scale: s,
        fast_interactive_mode: false,
        overlay_style: FloatingOverlayStyle::Frosted,
        material: to_graphics_material(snap.surface_material),
    };
    draw_glass_panel(
        rt,
        RectF::new(copy_r.left, copy_r.top, copy_r.right, copy_r.bottom),
        7.0 * s,
        &gp,
        pal,
        None,
        snap.capabilities.transparency_enabled,
    );
    let copy_bg = if win.hover_footer_btn == FooterButton::CopyAll {
        pal.accent.with_alpha(0.86)
    } else {
        pal.accent
    };
    unsafe {
        brush.SetColor(&color_to_d2d(copy_bg));
        rt.FillRoundedRectangle(&rr(copy_r.left, copy_r.top, copy_r.right, copy_r.bottom, 7.0 * s), brush);
    }
    let isz = 12.5 * s;
    icons.draw_icon(
        gfx,
        rt,
        brush,
        LucideIcon::Copy,
        copy_r.left + 9.0 * s,
        (copy_r.top + copy_r.bottom - isz) * 0.5,
        isz,
        D2D1_COLOR_F {
            r: pal.on_accent.r,
            g: pal.on_accent.g,
            b: pal.on_accent.b,
            a: pal.on_accent.a,
        },
        1.6 * s,
        false,
    );
    draw_themed_text_d2d(
        gfx,
        rt,
        &i18n.tr("复制全文", "Copy All"),
        RectF::new(copy_r.left + 22.0 * s, copy_r.top, copy_r.right - 6.0 * s, copy_r.bottom),
        pal.on_accent,
        (11.8 * s).max(MIN_ACCESSIBLE_FONT_PX),
        TextWeight::SemiBold,
        TextAlign::Center,
        TextParaAlign::Center,
    );

    draw_header_pill_btn(
        gfx,
        rt,
        brush,
        icons,
        md_r,
        &i18n.tr("导出", "Export"),
        None,
        false,
        win.hover_footer_btn == FooterButton::ExportMd,
        true,
        pal,
        s,
    );
    draw_header_pill_btn(
        gfx,
        rt,
        brush,
        icons,
        close_r,
        &i18n.tr("关闭", "Close"),
        None,
        false,
        win.hover_footer_btn == FooterButton::Close,
        true,
        pal,
        s,
    );
}

fn estimate_pill_width(label: &str, has_icon: bool, s: f32) -> f32 {
    let text_w = label.chars().fold(0.0f32, |acc, c| {
        acc + if c.is_ascii() { 7.0 * s } else { 12.2 * s }
    });
    let icon_w = if has_icon { 16.0 * s } else { 0.0 };
    (text_w + icon_w + 18.0 * s).max(46.0 * s)
}

fn format_engine_badge(win: &OcrResultWindow) -> String {
    if !win.status_badge.trim().is_empty() {
        return win.status_badge.trim().to_string();
    }
    let i18n = OverlayI18n::global();
    let engine_disp = match win.active_engine.as_str() {
        "windows_ocr" | "" => i18n.tr("系统 OCR", "Windows OCR"),
        "ppocr_v6_medium" | "ppocr_v5" => "PP-OCR".to_string(),
        "rapidocr" => "RapidOCR".to_string(),
        other => other.to_string(),
    };
    if win.elapsed_ms > 0 {
        format!("{engine_disp} · {} · {}ms", win.source_lang_label, win.elapsed_ms)
    } else {
        format!("{engine_disp} · {}", win.source_lang_label)
    }
}

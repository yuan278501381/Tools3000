//! OCR 结果工作台共享 D2D 渲染管线与标准化宿主窗口管理 (`studio_ocr/ocr_result/render.rs`)：
//! - 双缓冲 `ID2D1DCRenderTarget` + 32-bit `DIBSection` + 原子 `BitBlt` + `DWMSBT_NONE` 防 Win11 Mica 覆写；
//! - 窗口圆角外描边 + 1px 内高光描边（贴合 Win11 圆角，最大化态半径归零）；
//! - 顶栏布局优先级 1:1 对齐 `main`：先从右预留核心动作胶囊，余宽紧贴引擎署名（悬停弹多行 `status_detail`）；
//!   三连控带常态柔底且关闭 hover 用柔和红底 (`#EF4444` 0.26/0.14)；`[历史 (N)]` 仅 `>1` 条展示；
//!   译图态隐藏 `[底图/版面]`；合并段落支持矢量对勾与 `single_line` 文案；
//! - 底栏：三视图均保留表格三按钮、主复制动态文案与成功绿态、高精度离线 OCR 升级进度胶囊 + 独立 `[x]`、左侧快捷引导；
//! - 顶层全局轻浮提示气泡 (`tooltip::draw_active_tooltip_bubble`)。

use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::ffi::c_void;
use std::mem::size_of;
use std::ptr::null_mut;
use std::sync::OnceLock;

use t3k_graphics::{ColorF, RectF, ThemePalette};
use t3k_ocr::policy::paragraph_merge::OcrLineBreakMode;
use t3k_ocr::types::FloatRect;
use t3k_ocr::ui::result_window::{
    OcrInPlaceStyle, OcrResultViewMath, OcrViewMode, WindowChromeButton,
};
use windows::Win32::Foundation::{HINSTANCE, HWND, RECT};
use windows::Win32::Graphics::Direct2D::Common::{
    D2D1_ALPHA_MODE_PREMULTIPLIED, D2D1_PIXEL_FORMAT,
};
use windows::Win32::Graphics::Direct2D::{
    D2D1_ANTIALIAS_MODE_PER_PRIMITIVE, D2D1_RENDER_TARGET_PROPERTIES,
    D2D1_RENDER_TARGET_TYPE_DEFAULT, D2D1_RENDER_TARGET_TYPE_SOFTWARE,
    D2D1_RENDER_TARGET_USAGE_NONE, D2D1_ROUNDED_RECT, D2D1_TEXT_ANTIALIAS_MODE_CLEARTYPE,
    D2D1_TEXT_ANTIALIAS_MODE_GRAYSCALE, ID2D1DCRenderTarget, ID2D1RenderTarget,
    ID2D1SolidColorBrush,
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
use windows_numerics::{Matrix3x2, Vector2};

use super::{
    CLASS_OCR_RESULT, FOOTER_HEIGHT_BASE, FooterButton, HEADER_HEIGHT_BASE, HeaderAction,
    HeaderHitItem, MIN_WINDOW_H_DIP, MIN_WINDOW_W_DIP, OcrResultWindow, canvas_view, input,
    rpc_actions, tooltip, workbench_pane,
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
use crate::theme_sync::{MIN_ACCESSIBLE_FONT_PX, OverlayThemeHub, apply_overlay_rounded_corners};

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
    static OCR_LAST_DWM_STATE: Cell<Option<(isize, u32, u32, i32, bool)>> = const { Cell::new(None) };
}

#[inline]
fn rr(l: f32, t: f32, r: f32, b: f32, radius: f32) -> D2D1_ROUNDED_RECT {
    D2D1_ROUNDED_RECT {
        rect: rect_f(l, t, r, b),
        radiusX: radius,
        radiusY: radius,
    }
}

#[inline]
fn pt(x: f32, y: f32) -> Vector2 {
    Vector2 { x, y }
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
            win.window_rect.width.max(MIN_WINDOW_W_DIP),
            win.window_rect.height.max(MIN_WINDOW_H_DIP),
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
        if win.is_window_zoomed_or_maximized() {
            0
        } else {
            radius
        },
    );

    Ok(hwnd)
}

pub fn render_live_window(win: &mut OcrResultWindow) -> Result<(), String> {
    render_live_window_internal(win, None)
}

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
                win.window_rect.width.max(MIN_WINDOW_W_DIP),
                win.window_rect.height.max(MIN_WINDOW_H_DIP),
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
        apply_opaque_dwm_frame_and_dark(hwnd, snap.effective_dark);
        let _ = apply_overlay_rounded_corners(hwnd, pw as i32, ph as i32, radius);
        OCR_LAST_DWM_STATE.with(|c| {
            c.set(Some((hwnd.0 as isize, pw, ph, radius, snap.effective_dark)));
        });
        raise_ocr_window_to_front(hwnd, win.always_on_top);
    } else {
        let next_dwm = (hwnd.0 as isize, pw, ph, radius, snap.effective_dark);
        let changed = OCR_LAST_DWM_STATE.with(|c| {
            if c.get() == Some(next_dwm) {
                false
            } else {
                c.set(Some(next_dwm));
                true
            }
        });
        if changed {
            apply_opaque_dwm_frame_and_dark(hwnd, snap.effective_dark);
            let _ = apply_overlay_rounded_corners(hwnd, pw as i32, ph as i32, radius);
        }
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
    let is_max = win.is_window_zoomed_or_maximized();
    let corner_r = OcrResultViewMath::effective_corner_radius(10.0, s, is_max);

    // 1. 整体实底背景（Alpha=1.0 杜绝 Mica 透穿）
    unsafe {
        rt.Clear(Some(&color_to_d2d(pal.panel_bg.with_alpha(1.0))));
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

    // 4. 底部状态栏、表格三按钮、离线 OCR 升级进度胶囊与快捷主操作
    draw_footer_bar(gfx, rt, brush, icons, total_w, total_h, win, pal, s);

    // 5. 圆角内高光描边 + 圆角外框描边（1:1 对齐 `main:1551-1562`，绝不削断 Win11 圆角！）
    unsafe {
        let inner_off = 1.5 * s;
        let inner_r = (corner_r - inner_off).max(0.0);
        brush.SetColor(&color_to_d2d(pal.panel_inner_highlight));
        rt.DrawRoundedRectangle(
            &rr(
                inner_off,
                inner_off,
                (total_w - inner_off).max(inner_off + 2.0),
                (total_h - inner_off).max(inner_off + 2.0),
                inner_r,
            ),
            brush,
            1.0,
            None,
        );
        brush.SetColor(&color_to_d2d(pal.panel_outer_border));
        rt.DrawRoundedRectangle(
            &rr(0.5, 0.5, (total_w - 0.5).max(1.5), (total_h - 0.5).max(1.5), corner_r),
            brush,
            1.0,
            None,
        );
    }

    // 6. 顶层全局轻浮提示气泡（悬停任意胶囊/三连控/缩放条/状态徽章详情）
    tooltip::draw_active_tooltip_bubble(gfx, rt, brush, total_w, total_h, win, pal, s);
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
    win.cached_status_badge_rect = FloatRect::default();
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

    // 1. 最右侧：原生三连控矢量按钮（常态带微底色，关闭 hover 用柔和红底 1:1 对齐 `main:ViewMath:763-866`）
    let chrome = OcrResultViewMath::compute_window_chrome_buttons(total_w, 0.0, header_h, s);
    let chrome_btns = [
        (
            HeaderAction::Close,
            chrome.close_rect,
            WindowChromeButton::Close,
            LucideIcon::Close,
            true,
        ),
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
        (
            HeaderAction::Minimize,
            chrome.minimize_rect,
            WindowChromeButton::Minimize,
            LucideIcon::Minus,
            false,
        ),
    ];
    for (act, r, _, ic, is_close) in chrome_btns {
        let hov = win.hover_header_action == Some(act);
        let fill = if hov {
            if is_close {
                ColorF::from_hex(0xEF4444, if pal.is_dark { 0.26 } else { 0.14 })
            } else {
                pal.chip_hover_bg
            }
        } else {
            pal.chip_bg
        };
        unsafe {
            brush.SetColor(&color_to_d2d(fill));
            rt.FillRoundedRectangle(&rr(r.left, r.top, r.right, r.bottom, 6.0 * s), brush);
        }
        let isz = 12.5 * s;
        let fg = if hov && is_close {
            if pal.is_dark {
                ColorF::from_hex(0xFECACA, 0.98)
            } else {
                ColorF::from_hex(0xDC2626, 0.98)
            }
        } else if hov {
            pal.primary_text
        } else {
            pal.muted_text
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
    unsafe {
        brush.SetColor(&color_to_d2d(if win.always_on_top {
            pal.accent_soft_bg
        } else if pin_hov {
            pal.chip_hover_bg
        } else {
            pal.chip_bg
        }));
        rt.FillRoundedRectangle(
            &rr(
                pin_top_rect.left,
                pin_top_rect.top,
                pin_top_rect.right,
                pin_top_rect.bottom,
                7.0 * s,
            ),
            brush,
        );
        if win.always_on_top {
            brush.SetColor(&color_to_d2d(pal.accent_border));
            rt.DrawRoundedRectangle(
                &rr(
                    pin_top_rect.left,
                    pin_top_rect.top,
                    pin_top_rect.right,
                    pin_top_rect.bottom,
                    7.0 * s,
                ),
                brush,
                1.0 * s,
                None,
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
        color_to_d2d(if win.always_on_top {
            pal.accent_text
        } else {
            pal.secondary_text
        }),
        1.5 * s,
        win.always_on_top,
    );
    win.cached_header_items.push(HeaderHitItem {
        action: HeaderAction::PinTop,
        rect: pin_top_rect,
        label: i18n.tr("窗口置顶", "Always on Top"),
        active: win.always_on_top,
        enabled: true,
    });
    rx = pin_top_rect.left - 8.0 * s;

    // 2. 左侧三视图切换胶囊：[原位 | 对照 | 文本]
    let view_specs = [
        (
            HeaderAction::ViewInPlace,
            i18n.tr("原位", "In-Place"),
            win.view_mode == OcrViewMode::InPlace,
        ),
        (
            HeaderAction::ViewSplit,
            i18n.tr("对照", "Split"),
            win.view_mode == OcrViewMode::Split,
        ),
        (
            HeaderAction::ViewText,
            i18n.tr("文本", "Text"),
            win.view_mode == OcrViewMode::Text,
        ),
    ];
    let group_start = lx;
    let mut seg_rects = Vec::with_capacity(3);
    for (_, label, _) in &view_specs {
        let w = estimate_pill_width(label, false, false, s).max(46.0 * s);
        seg_rects.push(FloatRect::new(lx, y0, lx + w, y0 + bh));
        lx += w + 2.0 * s;
    }
    let group_end = lx - 2.0 * s;
    unsafe {
        brush.SetColor(&color_to_d2d(pal.panel_hover_bg));
        rt.FillRoundedRectangle(
            &rr(
                group_start - 2.0 * s,
                y0 - 1.0 * s,
                group_end + 2.0 * s,
                y0 + bh + 1.0 * s,
                8.0 * s,
            ),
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
                    rt.DrawRoundedRectangle(
                        &rr(r.left, r.top, r.right, r.bottom, 6.5 * s),
                        brush,
                        1.0 * s,
                        None,
                    );
                }
            }
        }
        draw_themed_text_d2d(
            gfx,
            rt,
            &label,
            RectF::new(r.left, r.top, r.right, r.bottom),
            if active {
                pal.accent_text
            } else {
                pal.primary_text
            },
            (12.0 * s).max(MIN_ACCESSIBLE_FONT_PX),
            if active {
                TextWeight::SemiBold
            } else {
                TextWeight::Medium
            },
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

    // 3. P0-3b 核心布局优先级：先从右向左预留全部核心动作胶囊（「原位翻译」「查找替换」绝不被引擎徽章挤掉！）
    let is_text_mode = win.view_mode == OcrViewMode::Text || win.cached_source_bgra.is_none();
    let has_cached_tr = !win.translate_state.translated_lines.is_empty()
        || win.translate_state.rendered_translated.is_some();
    let tr_label = if win.translate_in_flight || win.document.translation_pane.in_flight {
        i18n.tr("正在翻译...", "Translating...")
    } else if is_text_mode {
        if win.document.translation_pane.showing_translated {
            i18n.tr("显示原文", "Show Original")
        } else {
            i18n.tr("翻译文本", "Translate Text")
        }
    } else if win.showing_translated {
        i18n.tr("还原原文", "Original")
    } else if has_cached_tr {
        i18n.tr("看译图", "Translated")
    } else {
        i18n.tr("原位翻译", "Translate")
    };
    let pin_label = if is_text_mode {
        i18n.tr("贴为文本", "Pin Text")
    } else {
        i18n.tr("贴图", "Pin")
    };
    let merge_label = if win.document.default_line_break_mode() == OcrLineBreakMode::SingleLine {
        i18n.tr("单行拼接", "Single Line")
    } else {
        i18n.tr("合并段落", "Merge Lines")
    };

    let can_translate = if is_text_mode {
        !win.document.text_utf8().trim().is_empty()
    } else {
        !win.ocr_line_boxes.is_empty() || has_cached_tr
    };
    let can_pin = if is_text_mode {
        !win.document.text_utf8().trim().is_empty()
    } else {
        win.cached_source_bgra.is_some()
    };

    // 核心动作按优先级从右向左排列（贴图 / 原位翻译 / 查找替换 / 合并段落 / 表格预览）
    let mut action_pills: Vec<(HeaderAction, String, Option<LucideIcon>, bool, bool, bool)> = vec![
        (
            HeaderAction::Pin,
            pin_label,
            Some(LucideIcon::Pin),
            false,
            can_pin,
            false,
        ),
        (
            HeaderAction::Translate,
            tr_label,
            None,
            win.showing_translated
                || win.translate_in_flight
                || win.document.translation_pane.showing_translated
                || win.document.translation_pane.in_flight,
            can_translate,
            false,
        ),
        (
            HeaderAction::ToggleFindReplace,
            i18n.tr("查找替换", "Find & Replace"),
            Some(LucideIcon::Search),
            win.show_find_bar,
            true,
            false,
        ),
    ];
    if win.view_mode != OcrViewMode::InPlace {
        action_pills.push((
            HeaderAction::MergeLines,
            merge_label,
            None,
            win.merge_paragraphs,
            true,
            true, // 激活态左侧绘矢量对勾（1:1 对齐 `main:renderTopPillButton`）
        ));
    }
    if win.document.has_table() {
        action_pills.push((
            HeaderAction::ToggleTable,
            i18n.tr("表格预览", "Table View"),
            Some(LucideIcon::Layers),
            win.table_preview_mode,
            true,
            false,
        ));
    }

    for (act, label, icon, active, enabled, checkmark) in action_pills {
        let w = estimate_pill_width(&label, icon.is_some(), checkmark && active, s);
        if rx - w < lx + 8.0 * s {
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
            checkmark,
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

    // 4. 左侧剩余空间依次摆放 `[底图/版面]`（译图态隐藏！）与 `[历史 (N)]`（仅 >1 条展示！）
    if win.view_mode != OcrViewMode::Text && !win.showing_translated {
        let style_label = match win.inplace_style {
            OcrInPlaceStyle::Overlay => i18n.tr("底图", "Image"),
            OcrInPlaceStyle::CleanLayout => i18n.tr("版面", "Layout"),
        };
        let sw = estimate_pill_width(&style_label, true, false, s).max(58.0 * s);
        if lx + sw + 8.0 * s < rx {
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
                false,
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
    }

    if win.history_entries.len() > 1 && !win.is_loading_state {
        let hist_lbl = i18n.tr_fmt(
            "历史 ({0})",
            "History ({0})",
            &[&win.history_entries.len().to_string()],
        );
        let hw = estimate_pill_width(&hist_lbl, false, false, s).max(62.0 * s);
        if lx + hw + 6.0 * s < rx {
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
                false,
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
    }

    // 5. 中间剩余空间：引擎微署名（或选行计数提示），紧贴文字宽度不吞拖拽标题栏
    let mid_avail = rx - lx - 6.0 * s;
    if mid_avail >= 64.0 * s && !win.is_loading_state {
        let mid_text = if win.has_row_selection() && win.view_mode != OcrViewMode::InPlace {
            let sel_rows = (win.selected_row_anchor - win.selected_row_end).unsigned_abs() + 1;
            i18n.tr_fmt(
                "· 已选 {0} 行 · Backspace 删除",
                "· {0} lines selected · Backspace to delete",
                &[&sel_rows.to_string()],
            )
        } else {
            format!("· {}", format_engine_badge(win))
        };
        let desired_w = estimate_pill_width(&mid_text, false, false, s).min(mid_avail);
        let br = FloatRect::new(lx, y0 + 2.0 * s, lx + desired_w, y0 + bh - 2.0 * s);
        if !win.status_detail.trim().is_empty() {
            win.cached_status_badge_rect = br;
            if win.hover_status_badge {
                unsafe {
                    brush.SetColor(&color_to_d2d(pal.chip_hover_bg));
                    rt.FillRoundedRectangle(
                        &rr(br.left - 2.0 * s, br.top, br.right + 2.0 * s, br.bottom, 5.5 * s),
                        brush,
                    );
                }
            }
        }
        let badge_opts = TextDrawOptions {
            wrap: false,
            ellipsis: true,
            allow_rtl: false,
            respect_text_scale: false,
            ..Default::default()
        };
        draw_themed_text_with_options_d2d(
            gfx,
            rt,
            &mid_text,
            RectF::new(br.left + 4.0 * s, br.top, br.right - 4.0 * s, br.bottom),
            if win.hover_status_badge {
                pal.primary_text
            } else {
                pal.muted_text
            },
            (11.8 * s).max(MIN_ACCESSIBLE_FONT_PX),
            TextWeight::Medium,
            TextAlign::Leading,
            TextParaAlign::Center,
            &badge_opts,
        );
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
    draw_checkmark: bool,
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
    let radius = (r.height() * 0.5).min(8.0 * s);
    unsafe {
        brush.SetColor(&color_to_d2d(fill));
        rt.FillRoundedRectangle(&rr(r.left, r.top, r.right, r.bottom, radius), brush);
        brush.SetColor(&color_to_d2d(border));
        rt.DrawRoundedRectangle(
            &rr(r.left, r.top, r.right, r.bottom, radius),
            brush,
            if active { 1.1 * s } else { 0.9 * s },
            None,
        );
    }

    let fg = if !enabled {
        pal.muted_text.with_alpha(0.45)
    } else if active {
        if pal.is_dark {
            pal.primary_text
        } else {
            pal.accent_text
        }
    } else {
        pal.chip_text
    };
    let mut tx = r.left + 7.0 * s;
    if draw_checkmark && active {
        let ck_x = r.left + 11.5 * s;
        let ck_y = (r.top + r.bottom) * 0.5;
        unsafe {
            brush.SetColor(&color_to_d2d(pal.accent));
            rt.DrawLine(
                pt(ck_x - 3.2 * s, ck_y + 0.2 * s),
                pt(ck_x - 0.8 * s, ck_y + 2.8 * s),
                brush,
                1.6 * s,
                None,
            );
            rt.DrawLine(
                pt(ck_x - 0.8 * s, ck_y + 2.8 * s),
                pt(ck_x + 4.0 * s, ck_y - 2.6 * s),
                brush,
                1.6 * s,
                None,
            );
        }
        tx += 12.0 * s;
    } else if let Some(ic) = icon {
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
        if active {
            TextWeight::SemiBold
        } else {
            TextWeight::Medium
        },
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
    win.cached_footer_guide_rect = FloatRect::default();
    win.cached_footer_guide_dismiss_rect = FloatRect::default();
    win.cached_footer_table_tsv_rect = FloatRect::default();
    win.cached_footer_table_md_rect = FloatRect::default();
    win.cached_footer_table_csv_rect = FloatRect::default();

    let i18n = OverlayI18n::global();
    let fh = FOOTER_HEIGHT_BASE * s;
    let fy0 = total_h - fh;
    unsafe {
        brush.SetColor(&color_to_d2d(pal.panel_bg));
        rt.FillRectangle(&rect_f(0.0, fy0, total_w, total_h), brush);
        brush.SetColor(&color_to_d2d(pal.divider.with_alpha(0.60)));
        rt.FillRectangle(&rect_f(0.0, fy0, total_w, fy0 + 1.0), brush);
    }

    let now_ms = now_epoch_ms();
    let has_notice = !win.transient_notice.is_empty() && now_ms < win.transient_notice_until_ms;
    let is_copy_feedback = now_ms < win.copied_feedback_until_ms
        && win.copied_line_index.is_none()
        && !win.copied_word_flag;

    let by0 = fy0 + 7.0 * s;
    let by1 = total_h - 7.0 * s;
    let gap = 7.0 * s;

    // 1. 最右端固定按钮：[关闭] <- [导出] <- [动态复制主按钮]
    let close_w = 64.0 * s;
    let md_w = 68.0 * s;
    let has_sel = win.has_any_selection_for_copy();
    let showing_trans_for_copy = if win.view_mode == OcrViewMode::InPlace {
        win.showing_translated
    } else {
        win.document.translation_pane.showing_translated
    };
    let copy_label = if is_copy_feedback {
        if win.copied_succeeded {
            if win.copied_selection_flag {
                i18n.tr("已复制选区", "Copied")
            } else {
                i18n.tr("已复制", "Copied")
            }
        } else {
            i18n.tr("复制失败", "Copy Failed")
        }
    } else if has_sel {
        i18n.tr("复制选区", "Copy Selected")
    } else if showing_trans_for_copy {
        i18n.tr("复制译文", "Copy Trans.")
    } else {
        i18n.tr("复制全文", "Copy All")
    };
    let copy_w = estimate_pill_width(&copy_label, true, false, s).max(96.0 * s);

    let close_r = FloatRect::new(total_w - 12.0 * s - close_w, by0, total_w - 12.0 * s, by1);
    let md_r = FloatRect::new(close_r.left - gap - md_w, by0, close_r.left - gap, by1);
    let copy_r = FloatRect::new(md_r.left - gap - copy_w, by0, md_r.left - gap, by1);
    win.cached_footer_close_rect = close_r;
    win.cached_footer_md_rect = md_r;
    win.cached_footer_copy_rect = copy_r;

    let mut left_limit = copy_r.left - gap;

    // 2. P0-3a 三视图均在底栏保留表格三按钮（复制表格 / MD 表格 / 导出 CSV，1:1 对齐 `main:1529-1537, 1990-2019`）
    if win.document.has_table() && !win.showing_translated && !win.is_loading_state {
        let tbl_specs = [
            (
                FooterButton::CopyTableTsv,
                i18n.tr("复制表格", "Copy Table"),
                80.0 * s,
            ),
            (
                FooterButton::CopyTableMd,
                i18n.tr("MD 表格", "MD Table"),
                72.0 * s,
            ),
            (
                FooterButton::ExportCsv,
                i18n.tr("导出 CSV", "Export CSV"),
                74.0 * s,
            ),
        ];
        for (fb, lbl, min_w) in tbl_specs {
            let bw = estimate_pill_width(&lbl, false, false, s).max(min_w);
            if left_limit - bw < 140.0 * s {
                break;
            }
            let r = FloatRect::new(left_limit - bw, by0, left_limit, by1);
            match fb {
                FooterButton::CopyTableTsv => win.cached_footer_table_tsv_rect = r,
                FooterButton::CopyTableMd => win.cached_footer_table_md_rect = r,
                FooterButton::ExportCsv => win.cached_footer_table_csv_rect = r,
                _ => {}
            }
            draw_header_pill_btn(
                gfx,
                rt,
                brush,
                icons,
                r,
                &lbl,
                None,
                false,
                win.hover_footer_btn == fb,
                true,
                false,
                pal,
                s,
            );
            left_limit = r.left - gap;
        }
    }

    // 3. 左侧：高精度离线 OCR 升级胶囊（带胶囊内进度条 / 失败重试 / 独立 [x] 关闭）
    let mut hint_left = 14.0 * s;
    if rpc_actions::is_deep_ocr_guide_visible(win) && left_limit - hint_left >= 124.0 * s {
        let guide_end = draw_deep_ocr_guide_capsule(
            gfx,
            rt,
            brush,
            win,
            hint_left,
            by0,
            left_limit,
            by1 - by0,
            pal,
            s,
        );
        if guide_end > hint_left {
            hint_left = guide_end + 10.0 * s;
        }
    }

    // 4. 左侧剩余空间：暂态提示 OR 快捷操作引导文案（1:1 对齐 `main:2049-2076`）
    let hint_avail = left_limit - hint_left;
    if hint_avail >= 72.0 * s {
        let status_opts = TextDrawOptions {
            wrap: false,
            ellipsis: true,
            allow_rtl: true,
            respect_text_scale: false,
            ..Default::default()
        };
        let (status_text, is_accent_text) = if win.loading_busy {
            (i18n.tr("正在识别处理中...", "Processing OCR..."), true)
        } else if has_notice {
            (win.transient_notice.clone(), true)
        } else {
            let has_tr = !win.translate_state.translated_lines.is_empty()
                || win.translate_state.rendered_translated.is_some();
            let full_hint = if win.view_mode == OcrViewMode::InPlace {
                if has_tr {
                    i18n.tr(
                        "框选/双击复制 · 滚轮缩放 · Tab 切译图 · Esc",
                        "Drag/Dbl-click copy · Wheel zoom · Tab · Esc",
                    )
                } else {
                    i18n.tr(
                        "点击/框选/双击复制 · 滚轮缩放 · Esc",
                        "Click/Drag/Dbl-click copy · Wheel zoom · Esc",
                    )
                }
            } else {
                let char_cnt = win.document.text_utf8().chars().count();
                let line_cnt = win.document.rows().len();
                if hint_avail > 320.0 * s {
                    format!(
                        "{} · {}",
                        i18n.tr(
                            "拖选/双击复制词 · 点击可微调 · Esc",
                            "Drag/Dbl-click copy · Click to edit · Esc"
                        ),
                        i18n.tr_fmt(
                            "{0} 字 / {1} 行",
                            "{0} chars / {1} lines",
                            &[&char_cnt.to_string(), &line_cnt.to_string()],
                        )
                    )
                } else {
                    i18n.tr(
                        "双击选词复制 · 可直接编辑 · Esc",
                        "Dbl-click copy · Click edit · Esc",
                    )
                }
            };
            (full_hint, false)
        };
        draw_themed_text_with_options_d2d(
            gfx,
            rt,
            &status_text,
            RectF::new(hint_left, fy0, left_limit, total_h),
            if is_accent_text {
                pal.accent_text
            } else {
                pal.muted_text
            },
            (11.8 * s).max(MIN_ACCESSIBLE_FONT_PX),
            if is_accent_text {
                TextWeight::SemiBold
            } else {
                TextWeight::Medium
            },
            TextAlign::Leading,
            TextParaAlign::Center,
            &status_opts,
        );
    }

    // 5. 绘制主复制按钮（支持成功绿态 #10B981 + 白色文案）
    let success_col = ColorF::from_hex(0x10B981, 0.92);
    let error_col = ColorF::from_hex(0xEF4444, 0.92);
    let (copy_bg, copy_fg) = if is_copy_feedback {
        if win.copied_succeeded {
            (success_col, ColorF::WHITE)
        } else {
            (error_col, ColorF::WHITE)
        }
    } else if win.hover_footer_btn == FooterButton::CopyAll {
        (pal.accent.with_alpha(0.88), pal.on_accent)
    } else {
        (pal.accent, pal.on_accent)
    };
    unsafe {
        brush.SetColor(&color_to_d2d(copy_bg));
        rt.FillRoundedRectangle(
            &rr(copy_r.left, copy_r.top, copy_r.right, copy_r.bottom, 7.0 * s),
            brush,
        );
    }
    let isz = 12.5 * s;
    icons.draw_icon(
        gfx,
        rt,
        brush,
        if is_copy_feedback && win.copied_succeeded {
            LucideIcon::CheckCircle
        } else {
            LucideIcon::Copy
        },
        copy_r.left + 9.0 * s,
        (copy_r.top + copy_r.bottom - isz) * 0.5,
        isz,
        color_to_d2d(copy_fg),
        1.6 * s,
        false,
    );
    draw_themed_text_d2d(
        gfx,
        rt,
        &copy_label,
        RectF::new(
            copy_r.left + 23.0 * s,
            copy_r.top,
            copy_r.right - 6.0 * s,
            copy_r.bottom,
        ),
        copy_fg,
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
        false,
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
        false,
        pal,
        s,
    );
}

#[allow(clippy::too_many_arguments)]
fn draw_deep_ocr_guide_capsule(
    gfx: &SharedGraphics,
    rt: &ID2D1RenderTarget,
    brush: &ID2D1SolidColorBrush,
    win: &mut OcrResultWindow,
    left: f32,
    top: f32,
    max_right: f32,
    height: f32,
    pal: &ThemePalette,
    s: f32,
) -> f32 {
    let i18n = OverlayI18n::global();
    let avail_w = max_right - left;
    if avail_w < 120.0 * s {
        return left;
    }

    let is_downloading = win.deep_ocr_downloading && !win.deep_ocr_rerunning;
    let is_error = win.deep_ocr_error && !is_downloading && !win.deep_ocr_rerunning;
    let pct = win.deep_ocr_progress.min(100);

    let label = if win.deep_ocr_rerunning {
        i18n.tr("高精度重识中...", "Re-recognizing...")
    } else if is_downloading {
        i18n.tr_fmt("下载中 {0}%", "Downloading {0}%", &[&pct.to_string()])
    } else if is_error {
        i18n.tr("下载失败 · 重试", "Download Failed · Retry")
    } else if avail_w >= 240.0 * s {
        i18n.tr("启用高精度离线 OCR (~30MB)", "Enable Offline HD OCR (~30MB)")
    } else {
        i18n.tr("高精度 OCR (~30MB)", "HD OCR (~30MB)")
    };

    let show_dismiss = !is_downloading && !win.deep_ocr_rerunning;
    let dismiss_w = if show_dismiss { 22.0 * s } else { 0.0 };
    let est_w = estimate_pill_width(&label, false, false, s) + dismiss_w;
    let pill_w = est_w.min(avail_w);
    let pill_h = height.min(28.0 * s);
    let pill_top = top + (height - pill_h) * 0.5;
    let full_rc = FloatRect::new(left, pill_top, left + pill_w, pill_top + pill_h);
    let pill_r = pill_h * 0.5;
    let pill_rr = rr(full_rc.left, full_rc.top, full_rc.right, full_rc.bottom, pill_r);

    win.cached_footer_guide_rect = if show_dismiss {
        FloatRect::new(full_rc.left, full_rc.top, full_rc.right - dismiss_w, full_rc.bottom)
    } else {
        full_rc
    };
    if show_dismiss {
        win.cached_footer_guide_dismiss_rect =
            FloatRect::new(full_rc.right - dismiss_w, full_rc.top, full_rc.right, full_rc.bottom);
    }

    let bg = if is_error {
        pal.danger_soft_bg
    } else if win.hover_footer_btn == FooterButton::OfflineGuide {
        pal.chip_hover_bg
    } else {
        pal.accent_soft_bg
    };
    unsafe {
        brush.SetColor(&color_to_d2d(bg));
        rt.FillRoundedRectangle(&pill_rr, brush);

        // 下载中在胶囊内部渲染平滑进度填充条（1:1 对齐 `main:2686-2695`）
        if is_downloading && pct > 0 {
            let fill_w = full_rc.width() * (pct as f32 / 100.0);
            let clip = rect_f(
                full_rc.left,
                full_rc.top,
                full_rc.left + fill_w,
                full_rc.bottom,
            );
            rt.PushAxisAlignedClip(&clip, D2D1_ANTIALIAS_MODE_PER_PRIMITIVE);
            brush.SetColor(&color_to_d2d(pal.accent.with_alpha(if pal.is_dark { 0.34 } else { 0.24 })));
            rt.FillRoundedRectangle(&pill_rr, brush);
            rt.PopAxisAlignedClip();
        }

        let border_col = if is_error {
            pal.danger_text.with_alpha(0.75)
        } else {
            pal.accent.with_alpha(if win.hover_footer_btn == FooterButton::OfflineGuide {
                0.90
            } else {
                0.58
            })
        };
        brush.SetColor(&color_to_d2d(border_col));
        rt.DrawRoundedRectangle(&pill_rr, brush, 1.0 * s, None);
    }

    let text_fg = if is_error {
        pal.danger_text
    } else if pal.is_dark {
        pal.primary_text
    } else {
        pal.accent_text
    };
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
        &label,
        RectF::new(
            full_rc.left + 9.0 * s,
            full_rc.top,
            (full_rc.right - dismiss_w - 4.0 * s).max(full_rc.left + 14.0 * s),
            full_rc.bottom,
        ),
        text_fg,
        (11.8 * s).max(MIN_ACCESSIBLE_FONT_PX),
        TextWeight::Medium,
        TextAlign::Center,
        TextParaAlign::Center,
        &opts,
    );

    // 独立 `[x]` 关闭按钮
    if show_dismiss {
        let dr = win.cached_footer_guide_dismiss_rect;
        let cx = (dr.left + dr.right) * 0.5 - 1.5 * s;
        let cy = (dr.top + dr.bottom) * 0.5;
        let half = 3.2 * s;
        let x_fg = if win.hover_footer_btn == FooterButton::OfflineGuideDismiss {
            pal.primary_text
        } else {
            pal.muted_text
        };
        unsafe {
            brush.SetColor(&color_to_d2d(x_fg));
            rt.DrawLine(pt(cx - half, cy - half), pt(cx + half, cy + half), brush, 1.25 * s, None);
            rt.DrawLine(pt(cx + half, cy - half), pt(cx - half, cy + half), brush, 1.25 * s, None);
        }
    }

    full_rc.right
}

fn estimate_pill_width(label: &str, has_icon: bool, has_checkmark: bool, s: f32) -> f32 {
    let text_w = label.chars().fold(0.0f32, |acc, c| {
        acc + if c.is_ascii() { 6.9 * s } else { 12.0 * s }
    });
    let icon_w = if has_icon {
        16.0 * s
    } else if has_checkmark {
        14.0 * s
    } else {
        0.0
    };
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
        format!(
            "{engine_disp} · {} · {}ms",
            win.source_lang_label, win.elapsed_ms
        )
    } else {
        format!("{engine_disp} · {}", win.source_lang_label)
    }
}

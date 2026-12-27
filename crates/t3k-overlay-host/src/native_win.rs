//! P3 原生 Win32 窗口创建、显示亲和性 (WDA_NONE / WDA_EXCLUDEFROMCAPTURE)、
//! 屏幕抓取与 Direct2D / LayeredPresenter 五档材质渲染公共底座 (`native_win.rs`)。

use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
use std::ffi::c_void;
use std::mem::size_of;
use std::ptr::null_mut;

use t3k_graphics::{
    BackdropCacheQuery, ColorF, FloatingOverlayStyle, GlassBackdropContext, GlassPanelStyle,
    ImageBuf, PixelFormat, RectF, RectI, ThemePalette, VectorIconGeometryCache, VectorIconId,
    draw_glass_panel,
};
use windows::Win32::Foundation::{COLORREF, HINSTANCE, HWND, LPARAM, LRESULT, POINT, RECT, SIZE, WPARAM};
use windows::Win32::Graphics::Direct2D::Common::{
    D2D_RECT_F, D2D_SIZE_U, D2D1_ALPHA_MODE_PREMULTIPLIED, D2D1_COLOR_F, D2D1_PIXEL_FORMAT,
};
use windows::Win32::Graphics::Direct2D::{
    D2D1_BITMAP_PROPERTIES, D2D1_DRAW_TEXT_OPTIONS_CLIP, ID2D1Bitmap, ID2D1Brush,
    ID2D1RenderTarget, ID2D1SolidColorBrush,
};
use windows::Win32::Graphics::DirectWrite::{DWRITE_FONT_STYLE_ITALIC, DWRITE_TEXT_RANGE};
use windows::Win32::Graphics::Dxgi::Common::DXGI_FORMAT_B8G8R8A8_UNORM;
use windows::Win32::Graphics::Gdi::{
    AC_SRC_ALPHA, AC_SRC_OVER, BI_RGB, BITMAPINFO, BITMAPINFOHEADER, BLENDFUNCTION, BitBlt,
    CreateCompatibleDC, CreateDIBSection, DIB_RGB_COLORS, DeleteDC, DeleteObject, GetDC,
    GetMonitorInfoW, HMONITOR, MONITOR_DEFAULTTONEAREST, MONITOR_DEFAULTTOPRIMARY, MONITORINFO,
    MonitorFromPoint, MonitorFromWindow, ReleaseDC, SRCCOPY, SelectObject,
};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::Threading::GetCurrentThreadId;
use windows::Win32::UI::HiDpi::{
    GetDpiForMonitor, GetDpiForSystem, GetDpiForWindow, MDT_EFFECTIVE_DPI,
};
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DestroyWindow, GetSystemMetrics, GetWindowThreadProcessId, IsWindow, IsWindowVisible, LoadCursorW, PostMessageW,
    RegisterClassExW, SM_CXSCREEN, SM_CXVIRTUALSCREEN, SM_CYSCREEN, SM_CYVIRTUALSCREEN,
    SM_XVIRTUALSCREEN, SM_YVIRTUALSCREEN, SPI_GETWORKAREA, SW_HIDE, SW_SHOWNOACTIVATE,
    SWP_NOACTIVATE, SWP_NOZORDER, SWP_SHOWWINDOW, SetWindowDisplayAffinity, SetWindowPos,
    ShowWindow, ShowWindowAsync, SystemParametersInfoW, ULW_ALPHA, UpdateLayeredWindow,
    WDA_EXCLUDEFROMCAPTURE, WDA_NONE, WM_CLOSE, WNDCLASSEXW, WNDPROC, WS_EX_LAYERED,
    WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW, WS_EX_TOPMOST, WS_EX_TRANSPARENT, WS_POPUP,
};
use windows::core::{Interface, PCWSTR};
use windows_numerics::Vector2;

use crate::layered_presenter::LayeredPresenter;
use crate::render::d2d::{SharedGraphics, TextAlign, TextParaAlign, TextWeight, rect_f};
use crate::surface_host::{mark_window_hidden, mark_window_visible};
use crate::theme_sync::{MIN_ACCESSIBLE_FONT_PX, OverlayThemeHub, to_graphics_material};

pub fn to_wide_null(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

#[inline]
pub fn now_epoch_ms() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

#[inline]
pub fn color_to_d2d(c: ColorF) -> D2D1_COLOR_F {
    D2D1_COLOR_F {
        r: c.r,
        g: c.g,
        b: c.b,
        a: c.a,
    }
}

#[allow(dead_code)]
#[inline]
pub fn rect_i_to_d2d(r: RectI) -> D2D_RECT_F {
    rect_f(r.left as f32, r.top as f32, r.right as f32, r.bottom as f32)
}

#[inline]
pub fn rect_f_to_d2d(r: RectF) -> D2D_RECT_F {
    rect_f(r.left, r.top, r.right, r.bottom)
}

thread_local! {
    static NATIVE_REGISTERED_CLASSES: RefCell<HashSet<String>> = RefCell::new(HashSet::new());
    static NATIVE_SHARED_GFX: RefCell<Option<SharedGraphics>> = const { RefCell::new(None) };
    static NATIVE_ICON_CACHE: RefCell<VectorIconGeometryCache> = RefCell::new(VectorIconGeometryCache::new());
    static NATIVE_PRESENTERS: RefCell<HashMap<isize, LayeredPresenter>> = RefCell::new(HashMap::new());
}

#[cfg(test)]
pub(crate) fn lock_test_ui() -> std::sync::MutexGuard<'static, ()> {
    static TEST_LOCK: std::sync::OnceLock<std::sync::Mutex<()>> = std::sync::OnceLock::new();
    TEST_LOCK
        .get_or_init(|| std::sync::Mutex::new(()))
        .lock()
        .unwrap_or_else(|p| p.into_inner())
}

pub fn with_overlay_gfx<F, R>(f: F) -> Option<R>
where
    F: FnOnce(&SharedGraphics) -> R,
{
    NATIVE_SHARED_GFX.with(|cell| {
        let mut guard = cell.borrow_mut();
        SharedGraphics::ensure(&mut guard).map(f)
    })
}

/// 使用线程局部 `VectorIconGeometryCache` 在 D2D RenderTarget 上渲染高保真 Lucide 矢量图标。
pub fn render_vector_icon_d2d(
    gfx: &SharedGraphics,
    rt: &ID2D1RenderTarget,
    icon: VectorIconId,
    target_rect: RectF,
    color: ColorF,
    stroke_override: Option<f32>,
) {
    let Ok(solid) = (unsafe { rt.CreateSolidColorBrush(&color_to_d2d(color), None) }) else {
        return;
    };
    let Ok(brush): Result<ID2D1Brush, _> = solid.cast() else {
        return;
    };
    NATIVE_ICON_CACHE.with(|cell| {
        let _ = cell.borrow_mut().render_icon(
            rt,
            &gfx.d2d_factory,
            icon,
            target_rect,
            &brush,
            stroke_override,
        );
    });
}

/// 进程/冷路径释放共享 D2D 工厂、呈现器与矢量图标缓存，保证 0 残留显存。
pub fn release_native_shared_gfx_cold_path() {
    NATIVE_PRESENTERS.with(|cell| {
        for pres in cell.borrow_mut().values_mut() {
            pres.release_cold_resources();
        }
        cell.borrow_mut().clear();
    });
    NATIVE_ICON_CACHE.with(|cell| {
        cell.borrow_mut().clear();
    });
    NATIVE_SHARED_GFX.with(|cell| {
        *cell.borrow_mut() = None;
    });
}

pub fn ensure_class_registered(
    class_name: &str,
    wnd_proc: WNDPROC,
    cursor_id: PCWSTR,
) -> Result<HINSTANCE, String> {
    let hmod = unsafe { GetModuleHandleW(PCWSTR::null()) }
        .map_err(|e| format!("GetModuleHandleW failed: {e}"))?;
    let hinst = HINSTANCE(hmod.0);
    let already = NATIVE_REGISTERED_CLASSES.with(|c| c.borrow().contains(class_name));
    if already {
        return Ok(hinst);
    }
    let wide = to_wide_null(class_name);
    let cursor = unsafe { LoadCursorW(None, cursor_id) }.unwrap_or_default();
    let wc = WNDCLASSEXW {
        cbSize: size_of::<WNDCLASSEXW>() as u32,
        lpfnWndProc: wnd_proc,
        hInstance: hinst,
        hCursor: cursor,
        lpszClassName: PCWSTR(wide.as_ptr()),
        ..Default::default()
    };
    let atom = unsafe { RegisterClassExW(&wc) };
    if atom == 0 {
        let err = unsafe { windows::Win32::Foundation::GetLastError() };
        if err.0 != 1410 {
            return Err(format!("RegisterClassExW({class_name}) failed: {err:?}"));
        }
    }
    NATIVE_REGISTERED_CLASSES.with(|c| {
        c.borrow_mut().insert(class_name.to_string());
    });
    Ok(hinst)
}

pub fn apply_display_affinity(hwnd: HWND, exclude_from_capture: bool) {
    if hwnd.is_invalid() || hwnd.0.is_null() {
        return;
    }
    let affinity = if exclude_from_capture {
        WDA_EXCLUDEFROMCAPTURE
    } else {
        WDA_NONE
    };
    unsafe {
        let _ = SetWindowDisplayAffinity(hwnd, affinity);
    }
}

pub fn query_virtual_screen_avoidance_rect() -> RectI {
    unsafe {
        let vx = GetSystemMetrics(SM_XVIRTUALSCREEN);
        let vy = GetSystemMetrics(SM_YVIRTUALSCREEN);
        let vw = GetSystemMetrics(SM_CXVIRTUALSCREEN).max(800);
        let vh = GetSystemMetrics(SM_CYVIRTUALSCREEN).max(600);
        // FocusAssistAvoidance: 物理尺寸缩减 1px 打破 Windows 专注助手全屏独占判定
        RectI::new(vx, vy, vx + (vw - 1).max(320), vy + (vh - 1).max(240))
    }
}

#[allow(dead_code)]
pub fn query_virtual_screen_full_rect() -> RectI {
    unsafe {
        let vx = GetSystemMetrics(SM_XVIRTUALSCREEN);
        let vy = GetSystemMetrics(SM_YVIRTUALSCREEN);
        let vw = GetSystemMetrics(SM_CXVIRTUALSCREEN).max(800);
        let vh = GetSystemMetrics(SM_CYVIRTUALSCREEN).max(600);
        RectI::new(vx, vy, vx + vw, vy + vh)
    }
}

pub fn query_primary_work_area() -> RectI {
    let mut rc = RECT::default();
    let ok = unsafe {
        SystemParametersInfoW(
            SPI_GETWORKAREA,
            0,
            Some((&mut rc as *mut RECT).cast()),
            Default::default(),
        )
    };
    if ok.is_ok() && rc.right > rc.left && rc.bottom > rc.top {
        RectI::new(rc.left, rc.top, rc.right, rc.bottom)
    } else {
        RectI::new(0, 0, 1920, 1040)
    }
}

/// 创建或复用 `WS_EX_LAYERED` 原生浮窗（支持点击穿透、不抢焦、隐藏/显式显示、显示亲和性与通用圆角）。
#[allow(clippy::too_many_arguments)]
pub fn ensure_layered_popup_window(
    existing: &mut usize,
    class_name: &str,
    title: &str,
    wnd_proc: WNDPROC,
    cursor_id: PCWSTR,
    rect: RectI,
    click_through: bool,
    no_activate: bool,
    exclude_from_capture: bool,
    param_lparam: isize,
) -> Result<HWND, String> {
    let hinst = ensure_class_registered(class_name, wnd_proc, cursor_id)?;
    let mut ex = WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_LAYERED;
    if no_activate {
        ex |= WS_EX_NOACTIVATE;
    }
    if click_through {
        ex |= WS_EX_TRANSPARENT;
    }

    let cur_tid = unsafe { GetCurrentThreadId() };
    let hwnd = if *existing != 0 {
        let h = HWND(*existing as *mut c_void);
        let owner_tid = unsafe { GetWindowThreadProcessId(h, None) };
        if unsafe { IsWindow(Some(h)).as_bool() } && owner_tid == cur_tid {
            h
        } else {
            *existing = 0;
            HWND::default()
        }
    } else {
        HWND::default()
    };

    let w = rect.width().max(1);
    let h = rect.height().max(1);

    let hwnd = if hwnd.0.is_null() {
        let cls_w = to_wide_null(class_name);
        let title_w = to_wide_null(title);
        let created = unsafe {
            CreateWindowExW(
                ex,
                PCWSTR(cls_w.as_ptr()),
                PCWSTR(title_w.as_ptr()),
                WS_POPUP,
                rect.left,
                rect.top,
                w,
                h,
                None,
                None,
                Some(hinst),
                Some(param_lparam as *const c_void),
            )
        }
        .map_err(|e| format!("CreateWindowExW({class_name}) failed: {e}"))?;
        *existing = created.0 as usize;
        created
    } else {
        let flags = if cfg!(test) {
            SWP_NOACTIVATE | SWP_NOZORDER
        } else if no_activate {
            SWP_NOACTIVATE | SWP_SHOWWINDOW
        } else {
            SWP_SHOWWINDOW
        };
        unsafe {
            let _ = SetWindowPos(hwnd, None, rect.left, rect.top, w, h, flags);
        }
        hwnd
    };

    apply_display_affinity(hwnd, exclude_from_capture);
    Ok(hwnd)
}

/// 显示并同步主题/材质/圆角/可见追踪（带可选 `GlassBackdropContext` 轻磨砂折射上下文）。
#[allow(clippy::too_many_arguments)]
pub fn present_layered_glass_d2d_window<F>(
    tag: &str,
    hwnd: HWND,
    rect: RectI,
    radius_px: i32,
    alpha: u8,
    no_activate: bool,
    backdrop_query: Option<&BackdropCacheQuery>,
    draw_fn: F,
) -> Result<(), String>
where
    F: FnOnce(
        &SharedGraphics,
        &ID2D1RenderTarget,
        &ThemePalette,
        FloatingOverlayStyle,
        Option<&GlassBackdropContext>,
    ),
{
    if hwnd.is_invalid() || hwnd.0.is_null() {
        return Ok(());
    }
    let hub = OverlayThemeHub::global();
    let snap = hub.snapshot();
    let palette = hub.current_palette();
    let floating_style = hub.current_floating_style();

    let effective_bq = backdrop_query.map(|q| {
        let is_vis = unsafe { IsWindowVisible(hwnd).as_bool() };
        BackdropCacheQuery {
            target_screen_rect: q.target_screen_rect,
            window_visible: is_vis,
            current_visible_window_rect: if is_vis { Some(q.target_screen_rect) } else { None },
            is_dragging: q.is_dragging,
            is_dark: snap.effective_dark,
            overlay_style: floating_style,
            material: to_graphics_material(snap.surface_material),
            high_contrast: snap.capabilities.high_contrast,
            transparency_enabled: snap.capabilities.transparency_enabled,
        }
    });

    with_overlay_gfx(|gfx| {
        NATIVE_PRESENTERS.with(|cell| {
            let mut map = cell.borrow_mut();
            let presenter = map
                .entry(hwnd.0 as isize)
                .or_insert_with(|| LayeredPresenter::new(hwnd));
            presenter.present_rect(gfx, rect, alpha, None, effective_bq.as_ref(), |rt, bg_ctx| {
                draw_fn(gfx, rt, &palette, floating_style, bg_ctx.as_ref());
            })
        })
    })
    .unwrap_or_else(|| Err("SharedGraphics unavailable".to_string()))?;

    unsafe {
        if cfg!(test) {
            let _ = ShowWindow(hwnd, SW_HIDE);
        } else if no_activate {
            let _ = ShowWindow(hwnd, SW_SHOWNOACTIVATE);
        } else {
            let _ = SetWindowPos(
                hwnd,
                None,
                rect.left,
                rect.top,
                rect.width().max(1),
                rect.height().max(1),
                SWP_SHOWWINDOW,
            );
        }
    }
    mark_window_visible(
        tag,
        hwnd,
        rect.width().max(1),
        rect.height().max(1),
        radius_px,
        now_epoch_ms(),
    );
    Ok(())
}

/// 显示并同步主题/材质/圆角/可见追踪。
#[allow(clippy::too_many_arguments)]
pub fn present_layered_d2d_window<F>(
    tag: &str,
    hwnd: HWND,
    rect: RectI,
    radius_px: i32,
    alpha: u8,
    no_activate: bool,
    backdrop_query: Option<&BackdropCacheQuery>,
    draw_fn: F,
) -> Result<(), String>
where
    F: FnOnce(&SharedGraphics, &ID2D1RenderTarget, &ThemePalette, FloatingOverlayStyle),
{
    present_layered_glass_d2d_window(
        tag,
        hwnd,
        rect,
        radius_px,
        alpha,
        no_activate,
        backdrop_query,
        |gfx, rt, palette, style, _bg_ctx| draw_fn(gfx, rt, palette, style),
    )
}

/// 零 D2D/DWrite COM 冷启开销的高速 BGRA 分层窗上屏路径（专为 50ms `overlay.restoreLedger` SHM 批量重建设计）。
pub fn present_bgra_layered_fast(
    tag: &str,
    hwnd: HWND,
    rect: RectI,
    radius_px: i32,
    alpha: u8,
    no_activate: bool,
    img: &ImageBuf,
) -> Result<(), String> {
    if hwnd.is_invalid() || hwnd.0.is_null() {
        return Ok(());
    }
    let w = rect.width().max(1);
    let h = rect.height().max(1);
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
    unsafe {
        let mem_dc = CreateCompatibleDC(None);
        if mem_dc.is_invalid() {
            return Err("CreateCompatibleDC failed".to_string());
        }
        let mut bits: *mut c_void = null_mut();
        let Ok(dib) = CreateDIBSection(Some(mem_dc), &bmi, DIB_RGB_COLORS, &mut bits, None, 0)
        else {
            let _ = DeleteDC(mem_dc);
            return Err("CreateDIBSection failed".to_string());
        };
        let old = SelectObject(mem_dc, dib.into());
        if !bits.is_null() && img.width() > 0 && img.height() > 0 {
            let dst_slice = std::slice::from_raw_parts_mut(bits as *mut u8, (w * h * 4) as usize);
            let sw = img.width() as usize;
            let sh = img.height() as usize;
            let src_stride = img.stride();
            let src_bytes = img.as_bytes();
            let is_premul = img.format() == PixelFormat::Bgra8Premul;
            let same_dim = sw == w as usize && sh == h as usize;
            for y in 0..(h as usize) {
                let sy = if same_dim { y } else { (y * sh) / (h as usize) };
                let srow = &src_bytes[sy * src_stride..];
                let drow = &mut dst_slice[y * (w as usize) * 4..(y + 1) * (w as usize) * 4];
                if same_dim && is_premul {
                    drow.copy_from_slice(&srow[..(w as usize) * 4]);
                } else {
                    for x in 0..(w as usize) {
                        let sx = if same_dim { x } else { (x * sw) / (w as usize) };
                        let so = sx * 4;
                        let doff = x * 4;
                        if is_premul {
                            drow[doff..doff + 4].copy_from_slice(&srow[so..so + 4]);
                        } else {
                            let a = srow[so + 3] as u16;
                            drow[doff] = ((srow[so] as u16 * a + 127) / 255) as u8;
                            drow[doff + 1] = ((srow[so + 1] as u16 * a + 127) / 255) as u8;
                            drow[doff + 2] = ((srow[so + 2] as u16 * a + 127) / 255) as u8;
                            drow[doff + 3] = a as u8;
                        }
                    }
                }
            }
        }
        let pt_dst = POINT {
            x: rect.left,
            y: rect.top,
        };
        let sz = SIZE { cx: w, cy: h };
        let pt_src = POINT { x: 0, y: 0 };
        let blend = BLENDFUNCTION {
            BlendOp: AC_SRC_OVER as u8,
            BlendFlags: 0,
            SourceConstantAlpha: alpha,
            AlphaFormat: AC_SRC_ALPHA as u8,
        };
        let _ = UpdateLayeredWindow(
            hwnd,
            None,
            Some(&pt_dst),
            Some(&sz),
            Some(mem_dc),
            Some(&pt_src),
            COLORREF(0),
            Some(&blend),
            ULW_ALPHA,
        );
        let _ = SelectObject(mem_dc, old);
        let _ = DeleteObject(dib.into());
        let _ = DeleteDC(mem_dc);
        if cfg!(test) {
            let _ = ShowWindow(hwnd, SW_HIDE);
        } else if no_activate {
            let _ = ShowWindow(hwnd, SW_SHOWNOACTIVATE);
        } else {
            let _ = SetWindowPos(hwnd, None, rect.left, rect.top, w, h, SWP_SHOWWINDOW);
        }
    }
    mark_window_visible(tag, hwnd, w, h, radius_px, now_epoch_ms());
    Ok(())
}

pub fn hide_native_window(tag: &str, hwnd_raw: usize) {
    if hwnd_raw == 0 {
        return;
    }
    let h = HWND(hwnd_raw as *mut c_void);
    NATIVE_PRESENTERS.with(|cell| {
        if let Some(pres) = cell.borrow_mut().get_mut(&(hwnd_raw as isize)) {
            pres.release_cold_resources();
        }
    });
    unsafe {
        if IsWindow(Some(h)).as_bool() {
            if GetWindowThreadProcessId(h, None) == GetCurrentThreadId() {
                let _ = ShowWindow(h, SW_HIDE);
            } else {
                let _ = ShowWindowAsync(h, SW_HIDE);
            }
        }
    }
    mark_window_hidden(tag, h, now_epoch_ms());
}

pub fn destroy_native_window(tag: &str, hwnd_raw: &mut usize) {
    let raw = *hwnd_raw;
    *hwnd_raw = 0;
    if raw == 0 {
        return;
    }
    NATIVE_PRESENTERS.with(|cell| {
        if let Some(mut pres) = cell.borrow_mut().remove(&(raw as isize)) {
            pres.release_cold_resources();
        }
    });
    let h = HWND(raw as *mut c_void);
    mark_window_hidden(tag, h, now_epoch_ms());
    unsafe {
        if IsWindow(Some(h)).as_bool() {
            if GetWindowThreadProcessId(h, None) == GetCurrentThreadId() {
                let _ = DestroyWindow(h);
            } else {
                let _ = PostMessageW(Some(h), WM_CLOSE, WPARAM(0), LPARAM(0));
            }
        }
    }
}

/// 绘制统一 5 档材质 + 微晶玻璃 (`FloatingGlassBar`) 面板背景（支持传入轻磨砂折射上下文，WCAG AAA 保护）。
pub fn draw_themed_card_with_backdrop_d2d(
    rt: &ID2D1RenderTarget,
    w: f32,
    h: f32,
    radius: f32,
    palette: &ThemePalette,
    floating_style: FloatingOverlayStyle,
    backdrop: Option<&GlassBackdropContext>,
) {
    let snap = OverlayThemeHub::global().snapshot();
    let gp_style = GlassPanelStyle {
        overlay_style: floating_style,
        material: to_graphics_material(snap.surface_material),
        is_dark: palette.is_dark,
        shadow_scale: 1.0,
        fast_interactive_mode: false,
    };
    draw_glass_panel(
        rt,
        RectF::new(0.0, 0.0, w.max(1.0), h.max(1.0)),
        radius,
        &gp_style,
        palette,
        backdrop,
        snap.capabilities.transparency_enabled,
    );
}

/// 绘制统一 5 档材质 + 微晶玻璃 (`FloatingGlassBar`) 面板背景（WCAG AAA 保护）。
pub fn draw_themed_card_d2d(
    rt: &ID2D1RenderTarget,
    w: f32,
    h: f32,
    radius: f32,
    palette: &ThemePalette,
    floating_style: FloatingOverlayStyle,
) {
    draw_themed_card_with_backdrop_d2d(rt, w, h, radius, palette, floating_style, None);
}

/// 高级 DirectWrite 文本绘制选项（供 `draw_themed_text_with_options_d2d` 使用）。
#[derive(Debug, Clone, Copy)]
pub struct TextDrawOptions<'a> {
    pub font_family: Option<&'a str>,
    pub italic: bool,
    pub underline: bool,
    pub wrap: bool,
    pub ellipsis: bool,
    pub allow_rtl: bool,
    pub respect_text_scale: bool,
}

impl Default for TextDrawOptions<'_> {
    fn default() -> Self {
        Self {
            font_family: None,
            italic: false,
            underline: false,
            wrap: true,
            ellipsis: true,
            allow_rtl: true,
            respect_text_scale: true,
        }
    }
}

/// 绘制受 `TextScaleFactor`、`>= 11.8px` 底线与 16 语种字体/RTL 保护的 DirectWrite 文本。
#[allow(clippy::too_many_arguments)]
pub fn draw_themed_text_d2d(
    gfx: &SharedGraphics,
    rt: &ID2D1RenderTarget,
    text: &str,
    rect: RectF,
    color: ColorF,
    base_font_px: f32,
    weight: TextWeight,
    align: TextAlign,
    para: TextParaAlign,
) {
    draw_themed_text_with_options_d2d(
        gfx,
        rt,
        text,
        rect,
        color,
        base_font_px,
        weight,
        align,
        para,
        &TextDrawOptions::default(),
    );
}

/// 带显式字体族、斜体、下划线、折行/省略号与 RTL 控制的 DirectWrite 文本绘制。
#[allow(clippy::too_many_arguments)]
pub fn draw_themed_text_with_options_d2d(
    gfx: &SharedGraphics,
    rt: &ID2D1RenderTarget,
    text: &str,
    rect: RectF,
    color: ColorF,
    base_font_px: f32,
    weight: TextWeight,
    align: TextAlign,
    para: TextParaAlign,
    opts: &TextDrawOptions<'_>,
) {
    if text.is_empty() || rect.width() <= 1.0 || rect.height() <= 1.0 {
        return;
    }
    let scaled_px = if opts.respect_text_scale {
        OverlayThemeHub::global()
            .scaled_font_px(base_font_px)
            .max(MIN_ACCESSIBLE_FONT_PX)
    } else {
        base_font_px.max(MIN_ACCESSIBLE_FONT_PX)
    };
    let i18n = crate::overlay_i18n::OverlayI18n::global();
    let family = opts
        .font_family
        .filter(|s| !s.trim().is_empty())
        .unwrap_or_else(|| i18n.preferred_font_family());
    let locale = i18n.dwrite_locale();
    let rtl = opts.allow_rtl && i18n.is_rtl();

    let Ok(fmt) = gfx
        .create_text_format_styled_raw(
            family,
            locale,
            scaled_px,
            weight,
            align,
            para,
            rtl,
            opts.wrap,
            opts.ellipsis,
        )
        .or_else(|_| {
            gfx.create_text_format_styled_raw(
                "Segoe UI",
                locale,
                scaled_px,
                weight,
                align,
                para,
                rtl,
                opts.wrap,
                opts.ellipsis,
            )
        })
    else {
        return;
    };
    let Ok(brush): Result<ID2D1SolidColorBrush, _> =
        (unsafe { rt.CreateSolidColorBrush(&color_to_d2d(color), None) })
    else {
        return;
    };
    let wide: Vec<u16> = text.encode_utf16().collect();
    let d2d_rc = rect_f_to_d2d(rect);
    if !opts.italic && !opts.underline {
        unsafe {
            rt.DrawText(
                &wide,
                &fmt,
                &d2d_rc,
                &brush,
                D2D1_DRAW_TEXT_OPTIONS_CLIP,
                Default::default(),
            );
        }
        return;
    }

    unsafe {
        if let Ok(layout) = gfx.dwrite_factory.CreateTextLayout(
            &wide,
            &fmt,
            rect.width().max(1.0),
            rect.height().max(1.0),
        ) {
            let range = DWRITE_TEXT_RANGE {
                startPosition: 0,
                length: wide.len() as u32,
            };
            if opts.italic {
                let _ = layout.SetFontStyle(DWRITE_FONT_STYLE_ITALIC, range);
            }
            if opts.underline {
                let _ = layout.SetUnderline(true, range);
            }
            rt.DrawTextLayout(
                Vector2 {
                    x: rect.left,
                    y: rect.top,
                },
                &layout,
                &brush,
                D2D1_DRAW_TEXT_OPTIONS_CLIP,
            );
        } else {
            rt.DrawText(
                &wide,
                &fmt,
                &d2d_rc,
                &brush,
                D2D1_DRAW_TEXT_OPTIONS_CLIP,
                Default::default(),
            );
        }
    }
}

/// 将 `ImageBuf` (BGRA8) 上传为 `ID2D1Bitmap` 并绘制到目标矩形。
pub fn draw_image_buf_d2d(
    rt: &ID2D1RenderTarget,
    img: &ImageBuf,
    dst: RectF,
    opacity: f32,
) {
    if img.width() == 0 || img.height() == 0 || dst.width() <= 0.0 || dst.height() <= 0.0 {
        return;
    }
    let premul: ImageBuf;
    let (src_bytes, src_stride) = match img.format() {
        PixelFormat::Bgra8Premul => (img.as_bytes(), img.stride()),
        PixelFormat::Bgra8Straight => {
            let mut tmp = img.clone();
            let px = tmp.as_bytes_mut();
            for chunk in px.as_chunks_mut::<4>().0 {
                let a = chunk[3] as u16;
                chunk[0] = ((chunk[0] as u16 * a + 127) / 255) as u8;
                chunk[1] = ((chunk[1] as u16 * a + 127) / 255) as u8;
                chunk[2] = ((chunk[2] as u16 * a + 127) / 255) as u8;
            }
            premul = tmp;
            (premul.as_bytes(), premul.stride())
        }
        PixelFormat::Bgr8 | PixelFormat::Gray8 => {
            premul = img.convert_to(PixelFormat::Bgra8Premul);
            (premul.as_bytes(), premul.stride())
        }
    };
    let props = D2D1_BITMAP_PROPERTIES {
        pixelFormat: D2D1_PIXEL_FORMAT {
            format: DXGI_FORMAT_B8G8R8A8_UNORM,
            alphaMode: D2D1_ALPHA_MODE_PREMULTIPLIED,
        },
        dpiX: 96.0,
        dpiY: 96.0,
    };
    let size = D2D_SIZE_U {
        width: img.width(),
        height: img.height(),
    };
    let Ok(bmp): Result<ID2D1Bitmap, _> = (unsafe {
        rt.CreateBitmap(
            size,
            Some(src_bytes.as_ptr().cast()),
            src_stride as u32,
            &props,
        )
    }) else {
        return;
    };
    let dst_rc = rect_f_to_d2d(dst);
    let safe_op = if opacity.is_finite() {
        opacity.clamp(0.05, 1.0)
    } else {
        1.0
    };
    unsafe {
        rt.DrawBitmap(
            &bmp,
            Some(&dst_rc),
            safe_op,
            windows::Win32::Graphics::Direct2D::D2D1_BITMAP_INTERPOLATION_MODE_LINEAR,
            None,
        );
    }
}

/// 捕获虚拟桌面区域为 BGRA8 `ImageBuf`（用于多屏冻屏取景底图与选区裁剪）。
pub fn capture_virtual_screen_bgra(bounds: RectI) -> Option<ImageBuf> {
    let w = bounds.width();
    let h = bounds.height();
    if w <= 0 || h <= 0 {
        return None;
    }
    unsafe {
        let screen_dc = GetDC(None);
        if screen_dc.is_invalid() {
            return None;
        }
        let mem_dc = CreateCompatibleDC(Some(screen_dc));
        if mem_dc.is_invalid() {
            let _ = ReleaseDC(None, screen_dc);
            return None;
        }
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
        let Ok(dib) = CreateDIBSection(Some(mem_dc), &bmi, DIB_RGB_COLORS, &mut bits, None, 0)
        else {
            let _ = DeleteDC(mem_dc);
            let _ = ReleaseDC(None, screen_dc);
            return None;
        };
        let old = SelectObject(mem_dc, dib.into());
        let ok = BitBlt(
            mem_dc,
            0,
            0,
            w,
            h,
            Some(screen_dc),
            bounds.left,
            bounds.top,
            SRCCOPY,
        )
        .is_ok();

        let out = if ok && !bits.is_null() {
            let mut img = ImageBuf::new_zeroed(w as u32, h as u32, PixelFormat::Bgra8Straight)?;
            let row_bytes = (w as usize) * 4;
            let src_slice = std::slice::from_raw_parts(bits as *const u8, row_bytes * (h as usize));
            let dst_stride = img.stride();
            for y in 0..(h as usize) {
                let srow = &src_slice[y * row_bytes..(y + 1) * row_bytes];
                let drow = &mut img.as_bytes_mut()[y * dst_stride..y * dst_stride + row_bytes];
                drow.copy_from_slice(srow);
                // 确保 GDI BitBlt 后 Alpha 通道为 255
                for px in drow.as_chunks_mut::<4>().0 {
                    px[3] = 255;
                }
            }
            Some(img)
        } else {
            None
        };

        let _ = SelectObject(mem_dc, old);
        let _ = DeleteObject(dib.into());
        let _ = DeleteDC(mem_dc);
        let _ = ReleaseDC(None, screen_dc);
        out
    }
}

/// 生成 `BackdropCacheQuery`（供轻量浮窗使用，0 自拍安全：窗口未显示前允许抓取，显示后 O(1) 复用）。
pub fn make_backdrop_query(rect: RectI, snap: &t3k_system::VisualThemeSnapshot) -> BackdropCacheQuery {
    BackdropCacheQuery {
        target_screen_rect: rect,
        window_visible: false,
        current_visible_window_rect: None,
        is_dragging: false,
        is_dark: snap.effective_dark,
        overlay_style: FloatingOverlayStyle::parse(&snap.floating_overlay_style),
        material: crate::theme_sync::to_graphics_material(snap.surface_material),
        high_contrast: snap.capabilities.high_contrast,
        transparency_enabled: snap.capabilities.transparency_enabled,
    }
}

/// 空白 `DefWindowProcW` 兜底工具。
#[allow(dead_code)]
#[inline]
pub fn def_wnd_proc(hwnd: HWND, msg: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) }
}

/// 从 `ImageBuf` 安全裁剪指定相对矩形（防 0 尺寸下溢并支持全部 `PixelFormat` 字节步长）。
pub fn crop_image_buf(src: &ImageBuf, rel_rect: RectI) -> Option<ImageBuf> {
    if src.width() == 0 || src.height() == 0 {
        return None;
    }
    let src_w = i32::try_from(src.width()).ok()?;
    let src_h = i32::try_from(src.height()).ok()?;
    let x0 = rel_rect.left.clamp(0, src_w - 1);
    let y0 = rel_rect.top.clamp(0, src_h - 1);
    let x1 = rel_rect.right.clamp(x0 + 1, src_w);
    let y1 = rel_rect.bottom.clamp(y0 + 1, src_h);
    let cw = (x1 - x0).max(1) as u32;
    let ch = (y1 - y0).max(1) as u32;
    let bpp = src.format().bytes_per_pixel();
    let mut dst = ImageBuf::new_zeroed(cw, ch, src.format())?;
    let row_bytes = (cw as usize).checked_mul(bpp)?;
    let x0_bytes = (x0 as usize).checked_mul(bpp)?;
    let src_stride = src.stride();
    let dst_stride = dst.stride();
    let src_bytes = src.as_bytes();
    for y in 0..(ch as usize) {
        let sy = (y0 as usize) + y;
        let s_start = sy.checked_mul(src_stride)?.checked_add(x0_bytes)?;
        let s_end = s_start.checked_add(row_bytes)?;
        let srow = src_bytes.get(s_start..s_end)?;
        let d_start = y * dst_stride;
        let drow = &mut dst.as_bytes_mut()[d_start..d_start + row_bytes];
        drow.copy_from_slice(srow);
    }
    Some(dst)
}

/// 从指定数据根目录按 `data_dir/config/config.json` -> `data_dir/config.json` 顺序读取沙箱配置。
pub fn load_sandbox_config_from_dir(app_dir: &std::path::Path) -> serde_json::Value {
    for cfg_path in [
        app_dir.join("config").join("config.json"),
        app_dir.join("config.json"),
    ] {
        if let Ok(raw) = std::fs::read_to_string(&cfg_path)
            && let Ok(v) = serde_json::from_str::<serde_json::Value>(&raw)
        {
            return v;
        }
    }
    serde_json::Value::Object(Default::default())
}

/// 读取当前隔离命名空间沙箱 `config.json`（优先 `data_dir/config/config.json`，回退 `data_dir/config.json`）。
pub fn load_sandbox_config() -> serde_json::Value {
    let ns = t3k_isolation::RuntimeNamespace::from_env();
    let app_dir = t3k_system::resolve_app_data_directory(&ns).path;
    load_sandbox_config_from_dir(&app_dir)
}

fn non_empty_str(v: Option<&serde_json::Value>) -> Option<&str> {
    v.and_then(|x| x.as_str())
        .map(str::trim)
        .filter(|s| !s.is_empty())
}

/// 从配置 JSON 解析截图输出目录（兼容 `saveDirectory` 与 `savePath`）。
pub fn resolve_capture_save_dir_from_cfg(
    cfg: &serde_json::Value,
    app_dir: &std::path::Path,
) -> std::path::PathBuf {
    let capture_obj = cfg.get("capture");
    let general_obj = cfg.get("general");
    let custom = non_empty_str(capture_obj.and_then(|c| c.get("saveDirectory")))
        .or_else(|| non_empty_str(capture_obj.and_then(|c| c.get("savePath"))))
        .or_else(|| non_empty_str(general_obj.and_then(|g| g.get("saveDirectory"))))
        .or_else(|| non_empty_str(general_obj.and_then(|g| g.get("savePath"))))
        .or_else(|| non_empty_str(cfg.get("saveDirectory")))
        .or_else(|| non_empty_str(cfg.get("savePath")));
    if let Some(p) = custom {
        std::path::PathBuf::from(p)
    } else {
        app_dir.join("Screenshots")
    }
}

/// 解析截图输出目录（兼容 `capture.saveDirectory` / `capture.savePath` / `general.saveDirectory` / `general.savePath`）。
pub fn resolve_capture_save_dir() -> std::path::PathBuf {
    let ns = t3k_isolation::RuntimeNamespace::from_env();
    let app_dir = t3k_system::resolve_app_data_directory(&ns).path;
    let cfg = load_sandbox_config_from_dir(&app_dir);
    let dir = resolve_capture_save_dir_from_cfg(&cfg, &app_dir);
    let _ = std::fs::create_dir_all(&dir);
    dir
}

/// 从配置 JSON 解析录屏输出目录（兼容 `saveDirectory` 与 `savePath`）。
pub fn resolve_recording_save_dir_from_cfg(
    cfg: &serde_json::Value,
    app_dir: &std::path::Path,
) -> std::path::PathBuf {
    let rec_obj = cfg.get("recording");
    let capture_obj = cfg.get("capture");
    let general_obj = cfg.get("general");
    let custom = non_empty_str(rec_obj.and_then(|r| r.get("saveDirectory")))
        .or_else(|| non_empty_str(rec_obj.and_then(|r| r.get("savePath"))))
        .or_else(|| non_empty_str(capture_obj.and_then(|c| c.get("recordingSaveDirectory"))))
        .or_else(|| non_empty_str(capture_obj.and_then(|c| c.get("recordingSavePath"))))
        .or_else(|| non_empty_str(general_obj.and_then(|g| g.get("saveDirectory"))))
        .or_else(|| non_empty_str(general_obj.and_then(|g| g.get("savePath"))))
        .or_else(|| non_empty_str(cfg.get("saveDirectory")))
        .or_else(|| non_empty_str(cfg.get("savePath")));
    if let Some(p) = custom {
        std::path::PathBuf::from(p)
    } else {
        app_dir.join("Videos")
    }
}

/// 解析录屏输出目录（兼容 `recording.saveDirectory` / `recording.savePath` / `capture.recordingSave*` / `general.save*`）。
pub fn resolve_recording_save_dir() -> std::path::PathBuf {
    let ns = t3k_isolation::RuntimeNamespace::from_env();
    let app_dir = t3k_system::resolve_app_data_directory(&ns).path;
    let cfg = load_sandbox_config_from_dir(&app_dir);
    let dir = resolve_recording_save_dir_from_cfg(&cfg, &app_dir);
    let _ = std::fs::create_dir_all(&dir);
    dir
}

fn parse_user_ui_scale_pref(raw: &str) -> Option<f32> {
    let trimmed = raw.trim().trim_end_matches('%').trim();
    if trimmed.is_empty()
        || trimmed.eq_ignore_ascii_case("auto")
        || trimmed.eq_ignore_ascii_case("system")
        || trimmed.eq_ignore_ascii_case("default")
    {
        return None;
    }
    let parsed: f32 = trimmed.parse().ok()?;
    if !parsed.is_finite() || parsed <= 0.0 {
        return None;
    }
    let ratio = if parsed > 3.0 { parsed / 100.0 } else { parsed };
    if (0.849..=1.501).contains(&ratio) {
        Some(ratio.clamp(0.85, 1.50))
    } else {
        None
    }
}

/// 纯函数：对齐 `DpiUtils.h::autoUiScaleForMonitorMetrics` 与 `test_capture_recording_e2e.ps1`
/// 的全栈有效 UI 缩放计算（`dpiScale * max(displayAutoScale, textBoost)`）。
pub fn compute_effective_ui_scale_from_metrics(
    phys_w: i32,
    phys_h: i32,
    dpi: u32,
    text_scale_factor: f32,
    user_ui_scale_override: Option<&str>,
) -> f32 {
    let dpi_scale = if dpi > 0 {
        (dpi as f32 / 96.0).clamp(1.0, 5.0)
    } else {
        1.0
    };
    if let Some(raw) = user_ui_scale_override
        && let Some(fixed) = parse_user_ui_scale_pref(raw)
    {
        return (dpi_scale * fixed).clamp(0.85, 6.0);
    }
    let long_edge = phys_w.max(phys_h).max(1);
    let short_edge = phys_w.min(phys_h).max(1);
    let logical_long = long_edge as f32 / dpi_scale;
    let logical_short = short_edge as f32 / dpi_scale;
    let display_auto_scale: f32 = if logical_long >= 3400.0 && logical_short >= 1800.0 {
        1.18
    } else if logical_long >= 2400.0 && logical_short >= 1350.0 {
        1.12
    } else if (logical_long >= 2000.0 && logical_short >= 1120.0)
        || (long_edge >= 2500 && short_edge >= 1400 && (1.49..1.99).contains(&dpi_scale))
    {
        1.08
    } else {
        1.0
    };
    let safe_text = if text_scale_factor.is_finite() {
        text_scale_factor.clamp(1.0, 1.30)
    } else {
        1.0
    };
    let user_auto_scale = display_auto_scale.max(safe_text).clamp(0.85, 1.50);
    (dpi_scale * user_auto_scale).clamp(0.85, 6.0)
}

/// 按显示器句柄计算全栈 `effectiveUiScale`（自动联动显示器逻辑分辨率、DPI 与系统 `TextScaleFactor`）。
// dpi-ssot: P3 native_win::compute_effective_ui_scale_for_monitor SSOT
pub fn compute_effective_ui_scale_for_monitor(monitor: HMONITOR) -> f32 {
    let mut phys_w = unsafe { GetSystemMetrics(SM_CXSCREEN) }.max(1);
    let mut phys_h = unsafe { GetSystemMetrics(SM_CYSCREEN) }.max(1);
    let mut info = MONITORINFO {
        cbSize: size_of::<MONITORINFO>() as u32,
        ..Default::default()
    };
    if !monitor.is_invalid() && unsafe { GetMonitorInfoW(monitor, &mut info).as_bool() } {
        phys_w = (info.rcMonitor.right - info.rcMonitor.left).max(1);
        phys_h = (info.rcMonitor.bottom - info.rcMonitor.top).max(1);
    }

    let mut dpi_x: u32 = 96;
    let mut dpi_y: u32 = 96;
    if monitor.is_invalid()
        || unsafe { GetDpiForMonitor(monitor, MDT_EFFECTIVE_DPI, &mut dpi_x, &mut dpi_y) }.is_err()
    {
        dpi_x = unsafe { GetDpiForSystem() }.max(96);
    }

    let text_scale = OverlayThemeHub::global().capabilities().text_scale_factor;
    let cfg = load_sandbox_config();
    let ui_scale_pref = cfg
        .get("general")
        .and_then(|g| g.get("uiScale"))
        .and_then(|v| v.as_str());
    compute_effective_ui_scale_from_metrics(phys_w, phys_h, dpi_x, text_scale, ui_scale_pref)
}

/// 按窗口句柄计算全栈 `effectiveUiScale`（`None` 或无效句柄时回退主显示器）。
// dpi-ssot: P3 native_win::compute_effective_ui_scale SSOT
#[allow(dead_code)]
pub fn compute_effective_ui_scale(hwnd: Option<HWND>) -> f32 {
    if let Some(h) = hwnd
        && !h.is_invalid()
        && unsafe { IsWindow(Some(h)).as_bool() }
    {
        let mon = unsafe { MonitorFromWindow(h, MONITOR_DEFAULTTONEAREST) };
        let mut dpi = unsafe { GetDpiForWindow(h) };
        if dpi == 0 {
            let mut dx = 96u32;
            let mut dy = 96u32;
            if unsafe { GetDpiForMonitor(mon, MDT_EFFECTIVE_DPI, &mut dx, &mut dy) }.is_ok() {
                dpi = dx;
            }
        }
        let mut phys_w = unsafe { GetSystemMetrics(SM_CXSCREEN) }.max(1);
        let mut phys_h = unsafe { GetSystemMetrics(SM_CYSCREEN) }.max(1);
        let mut info = MONITORINFO {
            cbSize: size_of::<MONITORINFO>() as u32,
            ..Default::default()
        };
        if !mon.is_invalid() && unsafe { GetMonitorInfoW(mon, &mut info).as_bool() } {
            phys_w = (info.rcMonitor.right - info.rcMonitor.left).max(1);
            phys_h = (info.rcMonitor.bottom - info.rcMonitor.top).max(1);
        }
        let text_scale = OverlayThemeHub::global().capabilities().text_scale_factor;
        let cfg = load_sandbox_config();
        let ui_scale_pref = cfg
            .get("general")
            .and_then(|g| g.get("uiScale"))
            .and_then(|v| v.as_str());
        return compute_effective_ui_scale_from_metrics(
            phys_w,
            phys_h,
            dpi.max(96),
            text_scale,
            ui_scale_pref,
        );
    }
    let primary_mon = unsafe { MonitorFromWindow(HWND::default(), MONITOR_DEFAULTTOPRIMARY) };
    compute_effective_ui_scale_for_monitor(primary_mon)
}

/// 按物理屏幕坐标点所在显示器计算全栈 `effectiveUiScale`（供多屏 Mixed-DPI 选区 HUD 调用）。
// dpi-ssot: P3 native_win::compute_effective_ui_scale_for_point SSOT
#[allow(dead_code)]
pub fn compute_effective_ui_scale_for_point(pt: (i32, i32)) -> f32 {
    let mon = unsafe { MonitorFromPoint(POINT { x: pt.0, y: pt.1 }, MONITOR_DEFAULTTONEAREST) };
    compute_effective_ui_scale_for_monitor(mon)
}

/// 解析录屏倒计时秒数（读取 `recording.countdownSeconds` / `recording.countdown`）。
pub fn resolve_recording_countdown_sec() -> u32 {
    let cfg = load_sandbox_config();
    cfg.get("recording")
        .and_then(|r| r.get("countdownSeconds").or_else(|| r.get("countdown")))
        .or_else(|| cfg.get("countdownSeconds"))
        .and_then(|v| v.as_u64())
        .map(|v| (v as u32).min(10))
        .unwrap_or(3)
}

/// 解析是否开启 Studio 演播室后处理模式。
pub fn resolve_studio_mode_enabled() -> bool {
    let cfg = load_sandbox_config();
    cfg.get("recording")
        .and_then(|r| r.get("studioMode"))
        .and_then(|v| v.as_bool())
        .unwrap_or(false)
}

/// 将 `ImageBuf` 无损编码为 PNG 并原子写入目标目录。
pub fn write_image_png_to_dir(
    img: &ImageBuf,
    dir: &std::path::Path,
    prefix: &str,
) -> Result<std::path::PathBuf, String> {
    let _ = std::fs::create_dir_all(dir);
    let png_bytes = t3k_capture_markup::encode_image_png_bytes(img, png::Compression::Fast)?;
    let ts = now_epoch_ms();
    let path = dir.join(format!("{prefix}_{ts}.png"));
    t3k_system::fs_atomic::atomic_write_bytes(&path, &png_bytes, false)
        .map_err(|e| e.to_string())?;
    Ok(path)
}

/// 将 `ImageBuf` 作为标准 32-bit `CF_DIB` 写入 Windows 系统剪贴板。
pub fn write_image_to_clipboard_dib(img: &ImageBuf) -> bool {
    use windows::Win32::Foundation::{GlobalFree, HANDLE, HGLOBAL};
    use windows::Win32::System::DataExchange::{
        CloseClipboard, EmptyClipboard, OpenClipboard, SetClipboardData,
    };
    use windows::Win32::System::Memory::{GMEM_MOVEABLE, GlobalAlloc, GlobalLock, GlobalUnlock};
    use windows::Win32::System::Ole::CF_DIB;

    let bgra = img.convert_to(PixelFormat::Bgra8Straight);
    let w = bgra.width() as usize;
    let h = bgra.height() as usize;
    if w == 0 || h == 0 {
        return false;
    }
    let hdr_size = size_of::<BITMAPINFOHEADER>();
    let px_bytes = w * h * 4;
    let total_bytes = hdr_size + px_bytes;
    unsafe {
        let Ok(hmem) = GlobalAlloc(GMEM_MOVEABLE, total_bytes) else {
            return false;
        };
        let ptr = GlobalLock(hmem) as *mut u8;
        if ptr.is_null() {
            let _ = GlobalFree(Some(hmem));
            return false;
        }
        let bih = BITMAPINFOHEADER {
            biSize: hdr_size as u32,
            biWidth: w as i32,
            biHeight: -(h as i32),
            biPlanes: 1,
            biBitCount: 32,
            biCompression: BI_RGB.0,
            biSizeImage: px_bytes as u32,
            ..Default::default()
        };
        std::ptr::copy_nonoverlapping(&bih as *const BITMAPINFOHEADER as *const u8, ptr, hdr_size);
        let dst = std::slice::from_raw_parts_mut(ptr.add(hdr_size), px_bytes);
        let stride = bgra.stride();
        let row_bytes = w * 4;
        for y in 0..h {
            let srow = &bgra.as_bytes()[y * stride..y * stride + row_bytes];
            dst[y * row_bytes..(y + 1) * row_bytes].copy_from_slice(srow);
        }
        let _ = GlobalUnlock(hmem);

        if OpenClipboard(None).is_err() {
            let _ = GlobalFree(Some(HGLOBAL(hmem.0)));
            return false;
        }
        let _ = EmptyClipboard();
        let ok = SetClipboardData(CF_DIB.0 as u32, Some(HANDLE(hmem.0))).is_ok();
        let _ = CloseClipboard();
        if !ok {
            let _ = GlobalFree(Some(HGLOBAL(hmem.0)));
        }
        ok
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn sandbox_config_prefers_config_subdir_and_resolves_save_directory_and_save_path() {
        let root = std::env::temp_dir().join(format!("t3k_nw_cfg_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let cfg_dir = root.join("config");
        std::fs::create_dir_all(&cfg_dir).unwrap();

        // 1. 仅存在 legacy root/config.json 时可回退读取
        std::fs::write(
            root.join("config.json"),
            r#"{"capture":{"savePath":"D:\\LegacyShots"},"recording":{"savePath":"D:\\LegacyVideos"}}"#,
        )
        .unwrap();
        let legacy_cfg = load_sandbox_config_from_dir(&root);
        assert_eq!(
            resolve_capture_save_dir_from_cfg(&legacy_cfg, &root),
            std::path::PathBuf::from(r"D:\LegacyShots")
        );
        assert_eq!(
            resolve_recording_save_dir_from_cfg(&legacy_cfg, &root),
            std::path::PathBuf::from(r"D:\LegacyVideos")
        );

        // 2. 存在 config/config.json 且使用 saveDirectory 时优先覆盖
        std::fs::write(
            cfg_dir.join("config.json"),
            r#"{"capture":{"saveDirectory":"D:\\ShotsV2"},"recording":{"saveDirectory":"D:\\VideosV2"}}"#,
        )
        .unwrap();
        let v2_cfg = load_sandbox_config_from_dir(&root);
        assert_eq!(
            resolve_capture_save_dir_from_cfg(&v2_cfg, &root),
            std::path::PathBuf::from(r"D:\ShotsV2")
        );
        assert_eq!(
            resolve_recording_save_dir_from_cfg(&v2_cfg, &root),
            std::path::PathBuf::from(r"D:\VideosV2")
        );

        // 3. 空配置安全回退默认 Screenshots / Videos
        let empty = json!({});
        assert_eq!(
            resolve_capture_save_dir_from_cfg(&empty, &root),
            root.join("Screenshots")
        );
        assert_eq!(
            resolve_recording_save_dir_from_cfg(&empty, &root),
            root.join("Videos")
        );

        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn effective_ui_scale_matches_dpi_utils_and_e2e_contract() {
        // 1080p @ 96 DPI (100%), textScale=1.0 -> 1.0
        assert!((compute_effective_ui_scale_from_metrics(1920, 1080, 96, 1.0, None) - 1.0).abs() < 1e-4);
        // 1080p @ 96 DPI, textScale=1.25 -> 1.25
        assert!((compute_effective_ui_scale_from_metrics(1920, 1080, 96, 1.25, None) - 1.25).abs() < 1e-4);
        // 1080p @ 96 DPI, textScale=1.75 -> textBoost 封顶 1.30
        assert!((compute_effective_ui_scale_from_metrics(1920, 1080, 96, 1.75, None) - 1.30).abs() < 1e-4);
        // 4K @ 96 DPI (100%) -> 1.18
        assert!((compute_effective_ui_scale_from_metrics(3840, 2160, 96, 1.0, None) - 1.18).abs() < 1e-4);
        // 4K @ 144 DPI (150%) -> 1.5 * 1.12 = 1.68
        assert!((compute_effective_ui_scale_from_metrics(3840, 2160, 144, 1.0, None) - 1.68).abs() < 1e-4);
        // 4K @ 192 DPI (200%) -> 2.0 * 1.0 = 2.0 (严防 224% 过度放大)
        assert!((compute_effective_ui_scale_from_metrics(3840, 2160, 192, 1.0, None) - 2.0).abs() < 1e-4);
        // 用户显式设置 125% @ 144 DPI -> 1.5 * 1.25 = 1.875
        assert!((compute_effective_ui_scale_from_metrics(1920, 1080, 144, 1.0, Some("125")) - 1.875).abs() < 1e-4);
    }

    #[test]
    fn crop_image_buf_handles_bgra_bgr_gray_and_clamped_bounds_without_panic() {
        // 1. 4BPP BGRA8
        let mut bgra = ImageBuf::new_zeroed(4, 4, PixelFormat::Bgra8Straight).unwrap();
        bgra.as_bytes_mut()[24..28].copy_from_slice(&[10, 20, 30, 255]);
        let cropped = crop_image_buf(&bgra, RectI::from_xywh(2, 1, 2, 2)).unwrap();
        assert_eq!((cropped.width(), cropped.height()), (2, 2));
        assert_eq!(&cropped.as_bytes()[0..4], &[10, 20, 30, 255]);

        // 2. 3BPP BGR8 (防止旧代码按 *4 越界 panic)
        let mut bgr = ImageBuf::new_zeroed(3, 3, PixelFormat::Bgr8).unwrap();
        let idx = (2 * bgr.stride()) + 3;
        bgr.as_bytes_mut()[idx..idx + 3].copy_from_slice(&[7, 8, 9]);
        let cropped_bgr = crop_image_buf(&bgr, RectI::from_xywh(1, 2, 5, 5)).unwrap();
        assert_eq!((cropped_bgr.width(), cropped_bgr.height()), (2, 1));
        assert_eq!(cropped_bgr.format(), PixelFormat::Bgr8);
        assert_eq!(&cropped_bgr.as_bytes()[0..3], &[7, 8, 9]);

        // 3. 1BPP Gray8 与越界负矩形安全裁剪
        let mut gray = ImageBuf::new_zeroed(3, 2, PixelFormat::Gray8).unwrap();
        gray.as_bytes_mut()[0] = 42;
        let cropped_gray = crop_image_buf(&gray, RectI::from_xywh(-10, -5, 2, 2)).unwrap();
        assert_eq!((cropped_gray.width(), cropped_gray.height()), (1, 1));
        assert_eq!(cropped_gray.format(), PixelFormat::Gray8);
        assert_eq!(cropped_gray.as_bytes()[0], 42);
    }
}

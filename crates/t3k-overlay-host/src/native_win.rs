//! P3 原生 Win32 窗口创建、显示亲和性 (WDA_NONE / WDA_EXCLUDEFROMCAPTURE)、
//! 屏幕抓取与 Direct2D / LayeredPresenter 五档材质渲染公共底座 (`native_win.rs`)。

use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
use std::ffi::c_void;
use std::mem::size_of;
use std::ptr::null_mut;
use std::sync::{Mutex, OnceLock};

use t3k_graphics::{
    BackdropCacheQuery, ColorF, FloatingOverlayStyle, GlassBackdropContext, GlassPanelStyle,
    ImageBuf, PixelFormat, RectF, RectI, ThemePalette, VectorIconGeometryCache, VectorIconId,
    draw_glass_panel,
};
use t3k_system::RuntimeCapabilitiesHub;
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
    GetMonitorInfoW, HBITMAP, HDC, HGDIOBJ, HMONITOR, MONITOR_DEFAULTTONEAREST,
    MONITOR_DEFAULTTOPRIMARY, MONITORINFO, MonitorFromPoint, MonitorFromWindow, ReleaseDC,
    SRCCOPY, SelectObject,
};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::Threading::GetCurrentThreadId;
use windows::Win32::UI::HiDpi::{
    GetDpiForMonitor, GetDpiForSystem, GetDpiForWindow, MDT_EFFECTIVE_DPI,
};
use windows::Win32::UI::WindowsAndMessaging::{
    CS_DBLCLKS, CreateWindowExW, DefWindowProcW, DestroyWindow, GWL_EXSTYLE, GetSystemMetrics,
    GetWindowDisplayAffinity, GetWindowLongW, GetWindowRect, GetWindowThreadProcessId,
    HWND_NOTOPMOST, HWND_TOPMOST, IsWindow, IsWindowVisible, LoadCursorW, PostMessageW,
    RegisterClassExW, SET_WINDOW_POS_FLAGS, SM_CXSCREEN, SM_CXVIRTUALSCREEN, SM_CYSCREEN,
    SM_CYVIRTUALSCREEN, SM_REMOTESESSION, SM_XVIRTUALSCREEN, SM_YVIRTUALSCREEN, SPI_GETWORKAREA,
    SW_HIDE, SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOOWNERZORDER, SWP_NOSIZE, SWP_NOZORDER,
    SWP_SHOWWINDOW, SetWindowDisplayAffinity, SetWindowPos, ShowWindow, ShowWindowAsync,
    SystemParametersInfoW, ULW_ALPHA, UpdateLayeredWindow, WDA_EXCLUDEFROMCAPTURE, WDA_NONE,
    WINDOW_DISPLAY_AFFINITY, WM_CLOSE, WNDCLASSEXW, WNDPROC, WS_CLIPCHILDREN, WS_CLIPSIBLINGS,
    WS_EX_APPWINDOW, WS_EX_LAYERED, WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW, WS_EX_TOPMOST,
    WS_EX_TRANSPARENT, WS_MAXIMIZEBOX, WS_MINIMIZEBOX, WS_POPUP, WS_THICKFRAME,
};
use windows::core::{Interface, PCWSTR};
use windows_numerics::Vector2;

use crate::layered_presenter::LayeredPresenter;
use crate::render::d2d::{SharedGraphics, TextAlign, TextParaAlign, TextWeight, rect_f};
use crate::surface_host::{mark_layered_window_visible, mark_window_hidden, mark_window_visible};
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

#[derive(Default)]
struct FastBgraScratch {
    mem_dc: HDC,
    dib: HBITMAP,
    old_obj: HGDIOBJ,
    bits: *mut c_void,
    w: i32,
    h: i32,
}

impl FastBgraScratch {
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
        self.w = 0;
        self.h = 0;
    }

    fn ensure(&mut self, w: i32, h: i32) -> Result<(HDC, *mut c_void), String> {
        unsafe {
            if self.mem_dc.is_invalid() {
                self.mem_dc = CreateCompatibleDC(None);
                if self.mem_dc.is_invalid() {
                    return Err("CreateCompatibleDC failed".to_string());
                }
            }
            if self.w != w || self.h != h || self.dib.0.is_null() || self.bits.is_null() {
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
                .map_err(|_| "CreateDIBSection failed".to_string())?;
                if bits.is_null() {
                    let _ = DeleteObject(dib.into());
                    return Err("CreateDIBSection bits null".to_string());
                }
                self.old_obj = SelectObject(self.mem_dc, dib.into());
                self.dib = dib;
                self.bits = bits;
                self.w = w;
                self.h = h;
            }
            Ok((self.mem_dc, self.bits))
        }
    }
}

impl Drop for FastBgraScratch {
    fn drop(&mut self) {
        self.reset_dib();
        unsafe {
            if !self.mem_dc.is_invalid() {
                let _ = DeleteDC(self.mem_dc);
                self.mem_dc = HDC::default();
            }
        }
    }
}

thread_local! {
    static NATIVE_WIDE_STR_CACHE: RefCell<HashMap<String, Vec<u16>>> = RefCell::new(HashMap::new());
    static NATIVE_SHARED_GFX: RefCell<Option<SharedGraphics>> = const { RefCell::new(None) };
    static NATIVE_ICON_CACHE: RefCell<VectorIconGeometryCache> = RefCell::new(VectorIconGeometryCache::new());
    static NATIVE_PRESENTERS: RefCell<HashMap<isize, LayeredPresenter>> = RefCell::new(HashMap::new());
    static NATIVE_FAST_BGRA_SCRATCH: RefCell<FastBgraScratch> = RefCell::new(FastBgraScratch::default());
}

fn process_hinstance() -> Result<HINSTANCE, String> {
    static HINST: OnceLock<isize> = OnceLock::new();
    if let Some(&raw) = HINST.get() {
        return Ok(HINSTANCE(raw as *mut c_void));
    }
    let hmod = unsafe { GetModuleHandleW(PCWSTR::null()) }
        .map_err(|e| format!("GetModuleHandleW failed: {e}"))?;
    let _ = HINST.set(hmod.0 as isize);
    Ok(HINSTANCE(hmod.0))
}

fn global_registered_classes() -> &'static Mutex<HashSet<String>> {
    static SET: OnceLock<Mutex<HashSet<String>>> = OnceLock::new();
    SET.get_or_init(|| Mutex::new(HashSet::new()))
}

#[cfg(test)]
pub(crate) struct TestUiGuard {
    _guard: Option<std::sync::MutexGuard<'static, ()>>,
}

#[cfg(test)]
impl Drop for TestUiGuard {
    fn drop(&mut self) {
        release_native_shared_gfx_cold_path();
        drop(self._guard.take());
    }
}

#[cfg(test)]
pub(crate) fn lock_test_ui() -> TestUiGuard {
    static TEST_LOCK: std::sync::OnceLock<std::sync::Mutex<()>> = std::sync::OnceLock::new();
    let guard = TEST_LOCK
        .get_or_init(|| std::sync::Mutex::new(()))
        .lock()
        .unwrap_or_else(|p| p.into_inner());
    TestUiGuard {
        _guard: Some(guard),
    }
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
    crate::dcomp_surface::release_all_dcomp_presenters_cold_path();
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
    NATIVE_FAST_BGRA_SCRATCH.with(|cell| {
        *cell.borrow_mut() = FastBgraScratch::default();
    });
    crate::render::d2d::clear_render_caches();
}

/// 仅释放指定 `HWND` 关联的 `LayeredPresenter` 缓存（供 Keycast 等独立浮窗淡出后快速回收 DIB/DC）。
pub fn release_native_presenter_for_hwnd(hwnd_raw: usize) {
    if hwnd_raw == 0 {
        return;
    }
    NATIVE_PRESENTERS.with(|cell| {
        if let Some(mut pres) = cell.borrow_mut().remove(&(hwnd_raw as isize)) {
            pres.release_cold_resources();
        }
    });
}

pub fn ensure_class_registered(
    class_name: &str,
    wnd_proc: WNDPROC,
    cursor_id: PCWSTR,
) -> Result<HINSTANCE, String> {
    let hinst = process_hinstance()?;
    {
        let reg = global_registered_classes().lock().unwrap_or_else(|p| p.into_inner());
        if reg.contains(class_name) {
            return Ok(hinst);
        }
    }
    let wide = to_wide_null(class_name);
    let cursor = unsafe { LoadCursorW(None, cursor_id) }.unwrap_or_default();
    let wc = WNDCLASSEXW {
        cbSize: size_of::<WNDCLASSEXW>() as u32,
        // 统一开启 CS_DBLCLKS：保障全仓原生窗（OCR 选词/改字、屏幕画笔、演播室、文件解锁、贴图家族等）
        // 均能稳定接收 WM_LBUTTONDBLCLK 双击消息。
        style: CS_DBLCLKS,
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
    {
        let mut reg = global_registered_classes().lock().unwrap_or_else(|p| p.into_inner());
        reg.insert(class_name.to_string());
    }
    NATIVE_WIDE_STR_CACHE.with(|c| {
        c.borrow_mut().entry(class_name.to_string()).or_insert(wide);
    });
    Ok(hinst)
}

/// 纯策略：1:1 对齐 `main:WinUtilsWindowDwm.cpp:477-490` 判定安全显示亲和性。
///
/// 仅当 `exclude_from_capture == true` 且非 RDP 远程会话且系统版本 `>= 19041` (Win10 2004+) 时
/// 方可请求 `WDA_EXCLUDEFROMCAPTURE`；其余场景一律安全降级为 `WDA_NONE`，杜绝黑框/隐身。
#[inline]
pub const fn resolve_safe_display_affinity(
    exclude_from_capture: bool,
    is_remote_session: bool,
    os_build: u32,
) -> WINDOW_DISPLAY_AFFINITY {
    if exclude_from_capture && !is_remote_session && os_build >= 19041 {
        WDA_EXCLUDEFROMCAPTURE
    } else {
        WDA_NONE
    }
}

pub fn apply_display_affinity(hwnd: HWND, exclude_from_capture: bool) {
    if hwnd.is_invalid() || hwnd.0.is_null() {
        return;
    }
    let caps = RuntimeCapabilitiesHub::global().snapshot();
    let is_remote = caps.is_remote_session || unsafe { GetSystemMetrics(SM_REMOTESESSION) != 0 };
    let desired = resolve_safe_display_affinity(exclude_from_capture, is_remote, caps.os_build);
    unsafe {
        // 相等短路：严禁高频重复写入相同亲和性触发 DWM 合成重定向闪烁
        let mut current = 0u32;
        if GetWindowDisplayAffinity(hwnd, &mut current).is_ok() && current == desired.0 {
            return;
        }
        if desired == WDA_EXCLUDEFROMCAPTURE
            && SetWindowDisplayAffinity(hwnd, WDA_EXCLUDEFROMCAPTURE).is_ok()
        {
            return;
        }
        if current != WDA_NONE.0 {
            let _ = SetWindowDisplayAffinity(hwnd, WDA_NONE);
        }
    }
}

/// 纯函数：将完整物理虚拟桌面矩形各缩减 1px，打破 Windows 专注助手全屏独占判定。
#[inline]
pub fn apply_focus_assist_avoidance_rect(full_rect: RectI) -> RectI {
    let vw = full_rect.width().max(800);
    let vh = full_rect.height().max(600);
    RectI::new(
        full_rect.left,
        full_rect.top,
        full_rect.left + (vw - 1).max(320),
        full_rect.top + (vh - 1).max(240),
    )
}

/// 查询完整物理虚拟桌面边界（零 1px 缩减，供冻屏抓屏、`Ctrl+A` 全选与多屏拓扑作为唯一真相源）。
#[allow(dead_code)]
pub fn full_virtual_screen_rect() -> RectI {
    query_virtual_screen_full_rect()
}

pub fn query_virtual_screen_avoidance_rect() -> RectI {
    apply_focus_assist_avoidance_rect(query_virtual_screen_full_rect())
}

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

/// 动态切换原生窗口置顶状态 (`HWND_TOPMOST` / `HWND_NOTOPMOST`)，不改变窗口几何与激活状态。
pub fn set_native_window_topmost(hwnd_raw: usize, topmost: bool) {
    if hwnd_raw == 0 {
        return;
    }
    let hwnd = HWND(hwnd_raw as *mut c_void);
    if !unsafe { IsWindow(Some(hwnd)).as_bool() } {
        return;
    }
    let insert_after = if topmost {
        HWND_TOPMOST
    } else {
        HWND_NOTOPMOST
    };
    unsafe {
        let _ = SetWindowPos(
            hwnd,
            Some(insert_after),
            0,
            0,
            0,
            0,
            SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE | SWP_NOOWNERZORDER,
        );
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
    ensure_layered_popup_window_ex(
        existing,
        class_name,
        title,
        wnd_proc,
        cursor_id,
        rect,
        click_through,
        no_activate,
        exclude_from_capture,
        true,
        false,
        false,
        param_lparam,
    )
}

/// 创建或复用 `WS_EX_LAYERED` 原生浮窗/可缩放工具窗（支持可选非强制 `TOPMOST`、任务栏 `WS_EX_APPWINDOW` 与 8 向拉伸）。
#[allow(clippy::too_many_arguments)]
pub fn ensure_layered_popup_window_ex(
    existing: &mut usize,
    class_name: &str,
    title: &str,
    wnd_proc: WNDPROC,
    cursor_id: PCWSTR,
    rect: RectI,
    click_through: bool,
    no_activate: bool,
    exclude_from_capture: bool,
    topmost: bool,
    app_window: bool,
    resizable: bool,
    param_lparam: isize,
) -> Result<HWND, String> {
    let hinst = ensure_class_registered(class_name, wnd_proc, cursor_id)?;
    let mut ex = WS_EX_LAYERED;
    if app_window {
        ex |= WS_EX_APPWINDOW;
    } else {
        ex |= WS_EX_TOOLWINDOW;
    }
    if topmost {
        ex |= WS_EX_TOPMOST;
    }
    if no_activate {
        ex |= WS_EX_NOACTIVATE;
    }
    if click_through {
        ex |= WS_EX_TRANSPARENT;
    }
    let style = if resizable {
        WS_POPUP | WS_THICKFRAME | WS_MINIMIZEBOX | WS_MAXIMIZEBOX | WS_CLIPCHILDREN | WS_CLIPSIBLINGS
    } else {
        WS_POPUP
    };

    let cur_tid = unsafe { GetCurrentThreadId() };
    let hwnd = if *existing != 0 {
        let h = HWND(*existing as *mut c_void);
        let owner_tid = unsafe { GetWindowThreadProcessId(h, None) };
        if unsafe { IsWindow(Some(h)).as_bool() } && owner_tid == cur_tid {
            // 若是账本批量恢复阶段创建的轻量 WS_CHILD 延迟占位子窗，则在首次异步 D2D 上屏前无缝升级为标准顶层 WS_POPUP 浮窗
            let cur_style = unsafe {
                windows::Win32::UI::WindowsAndMessaging::GetWindowLongW(
                    h,
                    windows::Win32::UI::WindowsAndMessaging::GWL_STYLE,
                ) as u32
            };
            if (cur_style & windows::Win32::UI::WindowsAndMessaging::WS_CHILD.0) != 0 {
                unsafe {
                    let _ = DestroyWindow(h);
                }
                *existing = 0;
                HWND::default()
            } else {
                h
            }
        } else {
            *existing = 0;
            HWND::default()
        }
    } else {
        HWND::default()
    };

    let w = rect.width().max(1);
    let h = rect.height().max(1);

    let was_created = hwnd.0.is_null();
    let owner_hwnd = if was_created
        && crate::overlay_shell_guard::should_attach_overlay_helper_owner(app_window, no_activate)
    {
        crate::overlay_shell_guard::ensure_overlay_helper_owner_window()
    } else {
        None
    };
    let hwnd = if was_created {
        let created = NATIVE_WIDE_STR_CACHE.with(|cache| {
            let mut map = cache.borrow_mut();
            if !map.contains_key(class_name) {
                map.insert(class_name.to_string(), to_wide_null(class_name));
            }
            if !map.contains_key(title) {
                map.insert(title.to_string(), to_wide_null(title));
            }
            let cls_ptr = map.get(class_name).unwrap().as_ptr();
            let title_ptr = map.get(title).unwrap().as_ptr();
            unsafe {
                CreateWindowExW(
                    ex,
                    PCWSTR(cls_ptr),
                    PCWSTR(title_ptr),
                    style,
                    rect.left,
                    rect.top,
                    w,
                    h,
                    owner_hwnd,
                    None,
                    Some(hinst),
                    Some(param_lparam as *const c_void),
                )
            }
        })
        .map_err(|e| format!("CreateWindowExW({class_name}) failed: {e}"))?;
        if crate::overlay_shell_guard::should_apply_non_rude_overlay_attrs(app_window) {
            crate::overlay_shell_guard::apply_taskbar_safe_overlay_attributes(
                created,
                click_through,
            );
        }
        *existing = created.0 as usize;
        created
    } else {
        // 几何与置顶状态均未变更时跳过冗余 SetWindowPos，杜绝高频重绘引发 DWM 合成抖动
        let mut cur_rc = RECT::default();
        let geom_same = unsafe { GetWindowRect(hwnd, &mut cur_rc).is_ok() }
            && cur_rc.left == rect.left
            && cur_rc.top == rect.top
            && (cur_rc.right - cur_rc.left) == w
            && (cur_rc.bottom - cur_rc.top) == h;
        let is_top =
            (unsafe { GetWindowLongW(hwnd, GWL_EXSTYLE) } as u32 & WS_EX_TOPMOST.0) != 0;
        let z_ok = cfg!(test) || !topmost || is_top;
        if !geom_same || !z_ok {
            // 严禁在 UpdateLayeredWindow 提交有效像素缓冲前提前携带 SWP_SHOWWINDOW，彻底消灭黑框闪现
            let flags = if cfg!(test) || !topmost {
                SWP_NOACTIVATE | SWP_NOZORDER
            } else {
                SWP_NOACTIVATE | SWP_NOOWNERZORDER
            };
            let insert_after = if cfg!(test) || !topmost {
                None
            } else {
                Some(HWND_TOPMOST)
            };
            unsafe {
                let _ = SetWindowPos(hwnd, insert_after, rect.left, rect.top, w, h, flags);
            }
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
    present_layered_glass_d2d_window_with_topmost(
        tag,
        hwnd,
        rect,
        radius_px,
        alpha,
        no_activate,
        Some(true),
        backdrop_query,
        draw_fn,
    )
}

/// 带可选 Z-Order 置顶控制的分层玻璃 D2D 上屏入口：
/// - `Some(true)`: 保持 `HWND_TOPMOST`；
/// - `Some(false)`: 首次展示置于 `HWND_NOTOPMOST`，已可见态保持当前 Z 序绝不强制置顶；
/// - `None`: 全程保持当前 Z 序 (`SWP_NOZORDER`)。
#[allow(clippy::too_many_arguments)]
pub fn present_layered_glass_d2d_window_with_topmost<F>(
    tag: &str,
    hwnd: HWND,
    rect: RectI,
    radius_px: i32,
    alpha: u8,
    no_activate: bool,
    topmost: Option<bool>,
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

    let is_vis = unsafe { IsWindowVisible(hwnd).as_bool() };
    let effective_bq = backdrop_query.map(|q| BackdropCacheQuery {
        target_screen_rect: q.target_screen_rect,
        window_visible: is_vis,
        current_visible_window_rect: if is_vis { Some(q.target_screen_rect) } else { None },
        is_dragging: q.is_dragging,
        is_dark: snap.effective_dark,
        overlay_style: floating_style,
        material: to_graphics_material(snap.surface_material),
        high_contrast: snap.capabilities.high_contrast,
        transparency_enabled: snap.capabilities.transparency_enabled,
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
        } else {
            let mut cur_rc = RECT::default();
            let geom_same = GetWindowRect(hwnd, &mut cur_rc).is_ok()
                && cur_rc.left == rect.left
                && cur_rc.top == rect.top
                && (cur_rc.right - cur_rc.left) == rect.width().max(1)
                && (cur_rc.bottom - cur_rc.top) == rect.height().max(1);
            let is_top = (GetWindowLongW(hwnd, GWL_EXSTYLE) as u32 & WS_EX_TOPMOST.0) != 0;
            let z_satisfied = match topmost {
                Some(true) => is_top,
                Some(false) => is_vis || !is_top,
                None => true,
            };
            if !(is_vis && geom_same && z_satisfied) {
                let (insert_after, z_flag) = match topmost {
                    Some(true) => (Some(HWND_TOPMOST), SET_WINDOW_POS_FLAGS(0)),
                    Some(false) => {
                        if is_vis {
                            (None, SWP_NOZORDER)
                        } else {
                            (Some(HWND_NOTOPMOST), SET_WINDOW_POS_FLAGS(0))
                        }
                    }
                    None => (None, SWP_NOZORDER),
                };
                let show_flags = if no_activate || is_vis {
                    SWP_SHOWWINDOW | SWP_NOACTIVATE | SWP_NOOWNERZORDER | z_flag
                } else {
                    SWP_SHOWWINDOW | SWP_NOOWNERZORDER | z_flag
                };
                let _ = SetWindowPos(
                    hwnd,
                    insert_after,
                    rect.left,
                    rect.top,
                    rect.width().max(1),
                    rect.height().max(1),
                    show_flags,
                );
            }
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
    present_bgra_layered_fast_inner(hwnd, rect, alpha, no_activate, img)?;
    let _ = radius_px;
    mark_layered_window_visible(tag, now_epoch_ms());
    Ok(())
}

/// 无独立可见追踪锁开销的高速 BGRA 分层窗上屏（供批量恢复结束时单锁汇总登记）。
pub(crate) fn present_bgra_layered_fast_untracked(
    hwnd: HWND,
    rect: RectI,
    alpha: u8,
    no_activate: bool,
    img: &ImageBuf,
) -> Result<(), String> {
    present_bgra_layered_fast_inner(hwnd, rect, alpha, no_activate, img)
}

/// 零除法精确预乘通道转换：`(((c * a + 128) + ((c * a + 128) >> 8)) >> 8)`，
/// 对全量 `(c, a) in 0..=255 x 0..=255` 与 `((c as u16 * a as u16 + 127) / 255) as u8` 逐值 100% 等价。
#[inline(always)]
pub(crate) fn premul_channel_u8(c: u8, a: u8) -> u8 {
    let t = (c as u32) * (a as u32) + 128;
    ((t + (t >> 8)) >> 8) as u8
}

/// 高速批量直通 BGRA8 -> 预乘 BGRA8（安全切片、零硬件除法、`a == 255` 原样拷贝、`a == 0` 归零）。
#[inline(always)]
fn premul_bgra_pixels(src: &[u8], dst: &mut [u8]) {
    for (s, d) in src.as_chunks::<4>().0.iter().zip(dst.as_chunks_mut::<4>().0.iter_mut()) {
        let a = s[3];
        if a == 255 {
            *d = *s;
        } else if a == 0 {
            *d = [0, 0, 0, 0];
        } else {
            *d = [
                premul_channel_u8(s[0], a),
                premul_channel_u8(s[1], a),
                premul_channel_u8(s[2], a),
                a,
            ];
        }
    }
}

fn present_bgra_layered_fast_inner(
    hwnd: HWND,
    rect: RectI,
    alpha: u8,
    no_activate: bool,
    img: &ImageBuf,
) -> Result<(), String> {
    if hwnd.is_invalid() || hwnd.0.is_null() {
        return Ok(());
    }
    let w = rect.width().max(1);
    let h = rect.height().max(1);
    NATIVE_FAST_BGRA_SCRATCH.with(|cell| {
        let mut scratch = cell.borrow_mut();
        let (mem_dc, bits) = scratch.ensure(w, h)?;
        unsafe {
            if img.width() > 0 && img.height() > 0 {
                let converted_opt;
                let img_ref = if img.format().bytes_per_pixel() == 4 {
                    img
                } else {
                    converted_opt = img.convert_to(PixelFormat::Bgra8Premul);
                    &converted_opt
                };
                let sw = img_ref.width() as usize;
                let sh = img_ref.height() as usize;
                let src_stride = img_ref.stride();
                let src_bytes = img_ref.as_bytes();
                let is_premul = img_ref.format() == PixelFormat::Bgra8Premul;
                let dst_w = w as usize;
                let dst_h = h as usize;
                let same_dim = sw == dst_w && sh == dst_h;
                let dst_row_bytes = dst_w * 4;
                let total_bytes = dst_row_bytes * dst_h;
                let min_src_bytes = if sh > 0 {
                    (sh - 1) * src_stride + sw * 4
                } else {
                    0
                };
                let Some(dst_nn) = std::ptr::NonNull::new(bits.cast::<u8>()) else {
                    return Err("layered_scratch_null_bits".to_string());
                };
                let dst_slice = std::slice::from_raw_parts_mut(dst_nn.as_ptr(), total_bytes);
                if same_dim && src_bytes.len() >= min_src_bytes {
                    if is_premul {
                        if src_stride == dst_row_bytes {
                            dst_slice.copy_from_slice(&src_bytes[..total_bytes]);
                        } else {
                            for y in 0..dst_h {
                                let s0 = y * src_stride;
                                let d0 = y * dst_row_bytes;
                                dst_slice[d0..d0 + dst_row_bytes]
                                    .copy_from_slice(&src_bytes[s0..s0 + dst_row_bytes]);
                            }
                        }
                    } else if src_stride == dst_row_bytes {
                        premul_bgra_pixels(&src_bytes[..total_bytes], dst_slice);
                    } else {
                        for y in 0..dst_h {
                            let s0 = y * src_stride;
                            let d0 = y * dst_row_bytes;
                            premul_bgra_pixels(
                                &src_bytes[s0..s0 + dst_row_bytes],
                                &mut dst_slice[d0..d0 + dst_row_bytes],
                            );
                        }
                    }
                } else if src_bytes.len() >= min_src_bytes {
                    for y in 0..dst_h {
                        let sy = (y * sh) / dst_h;
                        let srow = &src_bytes[sy * src_stride..];
                        let drow = &mut dst_slice[y * dst_row_bytes..(y + 1) * dst_row_bytes];
                        for (x, dpx) in drow.as_chunks_mut::<4>().0.iter_mut().enumerate() {
                            let sx = (x * sw) / dst_w;
                            let so = sx * 4;
                            if is_premul {
                                dpx.copy_from_slice(&srow[so..so + 4]);
                            } else {
                                let a = srow[so + 3];
                                if a == 255 {
                                    dpx.copy_from_slice(&srow[so..so + 4]);
                                } else if a == 0 {
                                    dpx.fill(0);
                                } else {
                                    dpx[0] = premul_channel_u8(srow[so], a);
                                    dpx[1] = premul_channel_u8(srow[so + 1], a);
                                    dpx[2] = premul_channel_u8(srow[so + 2], a);
                                    dpx[3] = a;
                                }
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
            UpdateLayeredWindow(
                hwnd,
                None,
                Some(&pt_dst),
                Some(&sz),
                Some(mem_dc),
                Some(&pt_src),
                COLORREF(0),
                Some(&blend),
                ULW_ALPHA,
            )
            .map_err(|e| format!("UpdateLayeredWindow(fast) failed: {e}"))?;
            if cfg!(test) {
                if IsWindowVisible(hwnd).as_bool() {
                    let _ = ShowWindow(hwnd, SW_HIDE);
                }
            } else {
                let show_flags = if no_activate {
                    SWP_SHOWWINDOW | SWP_NOACTIVATE | SWP_NOOWNERZORDER
                } else {
                    SWP_SHOWWINDOW | SWP_NOOWNERZORDER
                };
                let _ = SetWindowPos(hwnd, Some(HWND_TOPMOST), rect.left, rect.top, w, h, show_flags);
            }
        }
        Ok::<(), String>(())
    })
}

pub fn hide_native_window(tag: &str, hwnd_raw: usize) {
    if hwnd_raw == 0 {
        return;
    }
    let h = HWND(hwnd_raw as *mut c_void);
    crate::dcomp_surface::release_dcomp_surface_for_hwnd(hwnd_raw);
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
    crate::capture_visibility::unregister_window(raw);
    crate::dcomp_surface::destroy_dcomp_presenter_for_hwnd(raw);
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

/// 单次查询目标物理显示器的 `(physical_dpi_scale, effective_ui_scale)` 缩放对：
/// - `physical_dpi_scale`: 严格等于 `GetDpiForMonitor / 96.0`（`dp` 尺寸换算唯一真相源，不含文本放大/自动增益）；
/// - `effective_ui_scale`: `physical_dpi_scale * max(displayAutoScale, textScale)` 或用户缩放（供 HUD/工具栏排版）。
// dpi-ssot: P3 native_win::compute_monitor_scale_pair SSOT
pub fn compute_monitor_scale_pair(monitor: HMONITOR) -> (f32, f32) {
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
        || unsafe { GetDpiForMonitor(monitor, MDT_EFFECTIVE_DPI, &mut dpi_x, &mut dpi_y) }.is_err() // dpi-ssot: compute_monitor_scale_pair physical monitor DPI
    {
        dpi_x = unsafe { GetDpiForSystem() }.max(96); // dpi-ssot: compute_monitor_scale_pair fallback system DPI
    }

    let physical_dpi_scale = (dpi_x.max(96) as f32 / 96.0).clamp(1.0, 5.0);
    let text_scale = OverlayThemeHub::global().capabilities().text_scale_factor;
    let cfg = load_sandbox_config();
    let ui_scale_pref = cfg
        .get("general")
        .and_then(|g| g.get("uiScale"))
        .and_then(|v| v.as_str());
    let effective_ui_scale =
        compute_effective_ui_scale_from_metrics(phys_w, phys_h, dpi_x, text_scale, ui_scale_pref);
    (physical_dpi_scale, effective_ui_scale)
}

/// 仅查询显示器真实物理 DPI 缩放倍率 (`GetDpiForMonitor / 96.0`，严禁混入文本放大倍率)。
// dpi-ssot: P3 native_win::compute_physical_dpi_scale_for_monitor SSOT
#[allow(dead_code)]
pub fn compute_physical_dpi_scale_for_monitor(monitor: HMONITOR) -> f32 {
    compute_monitor_scale_pair(monitor).0
}

/// 按物理屏幕坐标点查询所在显示器真实物理 DPI 缩放倍率（供 SizeHUD `dp` 换算）。
// dpi-ssot: P3 native_win::compute_physical_dpi_scale_for_point SSOT
#[allow(dead_code)]
pub fn compute_physical_dpi_scale_for_point(pt: (i32, i32)) -> f32 {
    let mon = unsafe { MonitorFromPoint(POINT { x: pt.0, y: pt.1 }, MONITOR_DEFAULTTONEAREST) };
    compute_physical_dpi_scale_for_monitor(mon)
}

/// 按显示器句柄计算全栈 `effectiveUiScale`（自动联动显示器逻辑分辨率、DPI 与系统 `TextScaleFactor`）。
// dpi-ssot: P3 native_win::compute_effective_ui_scale_for_monitor SSOT
pub fn compute_effective_ui_scale_for_monitor(monitor: HMONITOR) -> f32 {
    compute_monitor_scale_pair(monitor).1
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
        let mut dpi = unsafe { GetDpiForWindow(h) }; // dpi-ssot: compute_effective_ui_scale window physical DPI
        if dpi == 0 {
            let mut dx = 96u32;
            let mut dy = 96u32;
            if unsafe { GetDpiForMonitor(mon, MDT_EFFECTIVE_DPI, &mut dx, &mut dy) }.is_ok() { // dpi-ssot: compute_effective_ui_scale monitor DPI fallback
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

/// 从配置 JSON 解析是否开启 Studio 演播室后处理模式（与正式版 v1.7.25 一致，缺省为 `true`）。
pub fn resolve_studio_mode_enabled_from_cfg(cfg: &serde_json::Value) -> bool {
    cfg.get("recording")
        .and_then(|r| r.get("studioMode"))
        .and_then(|v| v.as_bool())
        .unwrap_or(true)
}

/// 解析是否开启 Studio 演播室后处理模式（缺省为 `true`）。
pub fn resolve_studio_mode_enabled() -> bool {
    let cfg = load_sandbox_config();
    resolve_studio_mode_enabled_from_cfg(&cfg)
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

fn alloc_clipboard_hglobal(bytes: &[u8]) -> Option<windows::Win32::Foundation::HGLOBAL> {
    use windows::Win32::Foundation::GlobalFree;
    use windows::Win32::System::Memory::{GMEM_MOVEABLE, GlobalAlloc, GlobalLock, GlobalUnlock};

    if bytes.is_empty() {
        return None;
    }
    unsafe {
        let Ok(hmem) = GlobalAlloc(GMEM_MOVEABLE, bytes.len()) else {
            return None;
        };
        let ptr = GlobalLock(hmem) as *mut u8;
        if ptr.is_null() {
            let _ = GlobalFree(Some(hmem));
            return None;
        }
        std::ptr::copy_nonoverlapping(bytes.as_ptr(), ptr, bytes.len());
        let _ = GlobalUnlock(hmem);
        Some(hmem)
    }
}

/// 锁外单遍构造 `PNG` / `CF_DIBV5` / `CF_DIB` / 可选 `CF_HDROP` (`/capture/copyAsDropFile`) 并亚毫秒级持锁写入剪贴板。
pub fn write_image_to_clipboard_with_options(
    img: &ImageBuf,
    pre_encoded_png: Option<&[u8]>,
    preferred_file_path: Option<&std::path::Path>,
    copy_as_drop_file: Option<bool>,
) -> bool {
    use windows::Win32::Foundation::{GlobalFree, HANDLE};
    use windows::Win32::System::DataExchange::{
        CloseClipboard, EmptyClipboard, OpenClipboard, RegisterClipboardFormatW, SetClipboardData,
    };
    use windows::Win32::System::Ole::CF_DIB;
    use windows::core::w;

    const CF_DIBV5_FMT: u32 = 17;
    const CF_HDROP_FMT: u32 = 15;

    let want_drop = copy_as_drop_file.unwrap_or_else(|| {
        crate::capture::live_window::clipboard_pack::resolve_copy_as_drop_file_from_cfg(
            &load_sandbox_config(),
        )
    });
    let ns = t3k_isolation::RuntimeNamespace::from_env();
    let temp_dir = t3k_system::resolve_app_data_directory(&ns)
        .path
        .join("temp");
    let Some(pack) = crate::capture::live_window::clipboard_pack::prepare_clipboard_image_pack(
        img,
        pre_encoded_png,
        preferred_file_path,
        want_drop,
        &temp_dir,
    ) else {
        return false;
    };

    let fmt_png = unsafe { RegisterClipboardFormatW(w!("PNG")) };
    let h_png = if fmt_png != 0 {
        alloc_clipboard_hglobal(&pack.png_bytes)
    } else {
        None
    };
    let h_dib = pack.dib_bytes.as_deref().and_then(alloc_clipboard_hglobal);
    let h_dib5 = pack
        .dibv5_bytes
        .as_deref()
        .and_then(alloc_clipboard_hglobal);
    let h_drop = pack
        .hdrop_bytes
        .as_deref()
        .and_then(alloc_clipboard_hglobal);

    let mut opened = false;
    for retry in 0..8 {
        if unsafe { OpenClipboard(None) }.is_ok() {
            opened = true;
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(6 + retry * 4));
    }
    if !opened {
        for h in [h_png, h_dib, h_dib5, h_drop].into_iter().flatten() {
            let _ = unsafe { GlobalFree(Some(h)) };
        }
        return false;
    }

    unsafe {
        let _ = EmptyClipboard();
        let mut any_ok = false;
        let mut put = |fmt: u32, h_opt: Option<windows::Win32::Foundation::HGLOBAL>| {
            if let Some(h) = h_opt {
                if SetClipboardData(fmt, Some(HANDLE(h.0))).is_ok() {
                    any_ok = true;
                } else {
                    let _ = GlobalFree(Some(h));
                }
            }
        };
        if fmt_png != 0 {
            put(fmt_png, h_png);
        } else if let Some(h) = h_png {
            let _ = GlobalFree(Some(h));
        }
        put(CF_DIBV5_FMT, h_dib5);
        put(CF_DIB.0 as u32, h_dib);
        put(CF_HDROP_FMT, h_drop);
        let _ = CloseClipboard();
        any_ok
    }
}

/// 将 `ImageBuf` 多格式写入 Windows 系统剪贴板（兼容既有单参调用端，自动读取 `/capture/copyAsDropFile`）。
pub fn write_image_to_clipboard_dib(img: &ImageBuf) -> bool {
    write_image_to_clipboard_with_options(img, None, None, None)
}

/// 模态覆盖层强健夺取系统前台键盘焦点（Tier 1 常规解锁 + Tier 2 `AttachThreadInput` 跨线程抢锁 + Tier 3 无副作用掩码 Alt 破锁）。
///
/// 仅用于需要独占键盘交互（如 `Esc` 取消、快捷键标注、文字输入）的模态覆盖层（如 `Tools3000_CaptureOverlay`）；
/// 非模态/防抢焦悬浮窗（如贴图便签、聚光灯、按键回显）严禁调用。
pub fn claim_modal_overlay_foreground(hwnd: HWND) -> bool {
    use t3k_window_manager::core::constants::{
        SCAN_CODE_LMENU, SYNTHETIC_FG_UNLOCK_EXTRA_TAG, VK_ALT_MENU_SUPPRESS_MASK,
    };
    use windows::Win32::System::Threading::AttachThreadInput;
    use windows::Win32::UI::Input::KeyboardAndMouse::{
        GetAsyncKeyState, INPUT, INPUT_0, INPUT_KEYBOARD, KEYBD_EVENT_FLAGS, KEYBDINPUT,
        KEYEVENTF_KEYUP, SendInput, SetFocus, VIRTUAL_KEY, VK_LMENU, VK_MENU,
    };
    use windows::Win32::UI::WindowsAndMessaging::{
        ASFW_ANY, AllowSetForegroundWindow, BringWindowToTop, GetForegroundWindow, HWND_TOPMOST,
        IsHungAppWindow, LSFW_UNLOCK, LockSetForegroundWindow, SW_SHOW, SWP_NOMOVE, SWP_NOSIZE,
        SetForegroundWindow,
    };

    if hwnd.0.is_null() || !unsafe { IsWindow(Some(hwnd)).as_bool() } {
        return false;
    }

    let activate_once = |target: HWND| unsafe {
        let _ = SetWindowPos(
            target,
            Some(HWND_TOPMOST),
            0,
            0,
            0,
            0,
            SWP_NOMOVE | SWP_NOSIZE | SWP_SHOWWINDOW,
        );
        let _ = ShowWindow(target, SW_SHOW);
        let _ = BringWindowToTop(target);
        let _ = SetForegroundWindow(target);
        let _ = SetFocus(Some(target));
    };

    // Tier 1: 确保可见置顶并尝试常规前台解锁 + 激活
    unsafe {
        let _ = AllowSetForegroundWindow(ASFW_ANY);
        let _ = LockSetForegroundWindow(LSFW_UNLOCK);
    }
    activate_once(hwnd);
    if unsafe { GetForegroundWindow() } == hwnd {
        return true;
    }

    // Tier 2: 获取当前非卡死前台窗口，短时 AttachThreadInput 挂载输入队列后重夺前台
    let fg = unsafe { GetForegroundWindow() };
    if !fg.0.is_null()
        && unsafe { IsWindow(Some(fg)).as_bool() }
        && !unsafe { IsHungAppWindow(fg).as_bool() }
    {
        let fg_tid = unsafe { GetWindowThreadProcessId(fg, None) };
        let cur_tid = unsafe { GetCurrentThreadId() };
        if fg_tid != 0 && fg_tid != cur_tid {
            struct ThreadAttachGuard {
                cur_tid: u32,
                fg_tid: u32,
                attached: bool,
            }
            impl Drop for ThreadAttachGuard {
                fn drop(&mut self) {
                    if self.attached {
                        unsafe {
                            let _ = AttachThreadInput(self.cur_tid, self.fg_tid, false);
                        }
                    }
                }
            }
            let attached = unsafe { AttachThreadInput(cur_tid, fg_tid, true) }.as_bool();
            let _attach_guard = ThreadAttachGuard {
                cur_tid,
                fg_tid,
                attached,
            };
            activate_once(hwnd);
        }
    }
    if unsafe { GetForegroundWindow() } == hwnd {
        return true;
    }

    // Tier 3: 当物理 Alt 未按下且外部前台（如终端/不同焦点锁上下文）仍阻断切焦时，
    // 发送无副作用「LAlt + 0xE8 掩码键」脉冲解除系统前台锁后再次激活
    let async_alt_down = unsafe { (GetAsyncKeyState(VK_MENU.0 as i32) as u16 & 0x8000) != 0 };
    if !async_alt_down {
        let make_key = |vk: VIRTUAL_KEY, scan: u16, flags: KEYBD_EVENT_FLAGS| INPUT {
            r#type: INPUT_KEYBOARD,
            Anonymous: INPUT_0 {
                ki: KEYBDINPUT {
                    wVk: vk,
                    wScan: scan,
                    dwFlags: flags,
                    time: 0,
                    dwExtraInfo: SYNTHETIC_FG_UNLOCK_EXTRA_TAG,
                },
            },
        };
        let mask_vk = VIRTUAL_KEY(VK_ALT_MENU_SUPPRESS_MASK);
        let inputs = [
            make_key(VK_LMENU, SCAN_CODE_LMENU, KEYBD_EVENT_FLAGS(0)),
            make_key(mask_vk, 0, KEYBD_EVENT_FLAGS(0)),
            make_key(mask_vk, 0, KEYEVENTF_KEYUP),
            make_key(VK_LMENU, SCAN_CODE_LMENU, KEYEVENTF_KEYUP),
        ];
        unsafe {
            let _ = SendInput(&inputs, size_of::<INPUT>() as i32);
        }
        std::thread::sleep(std::time::Duration::from_millis(2));
        activate_once(hwnd);
    }

    unsafe { GetForegroundWindow() == hwnd }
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

    #[test]
    fn claim_modal_overlay_foreground_rejects_null_and_invalid_hwnd() {
        assert!(!claim_modal_overlay_foreground(HWND::default()));
        assert!(!claim_modal_overlay_foreground(HWND(0xDEAD_BEEFusize as *mut c_void)));
    }

    #[test]
    fn premul_channel_u8_matches_exact_rounding_division_for_all_inputs() {
        for c in 0..=255u16 {
            for a in 0..=255u16 {
                let exact = ((c * a + 127) / 255) as u8;
                let fast = premul_channel_u8(c as u8, a as u8);
                assert_eq!(fast, exact, "mismatch at c={c}, a={a}");
            }
        }

        let src = [
            100u8, 150, 200, 0, // a = 0 -> zeroed
            100, 150, 200, 255, // a = 255 -> verbatim
            100, 150, 200, 128, // intermediate alpha
        ];
        let mut dst = [0u8; 12];
        premul_bgra_pixels(&src, &mut dst);
        assert_eq!(&dst[0..4], &[0, 0, 0, 0]);
        assert_eq!(&dst[4..8], &[100, 150, 200, 255]);
        assert_eq!(
            &dst[8..12],
            &[
                ((100u16 * 128 + 127) / 255) as u8,
                ((150u16 * 128 + 127) / 255) as u8,
                ((200u16 * 128 + 127) / 255) as u8,
                128
            ]
        );
    }

    #[test]
    fn resolve_safe_display_affinity_handles_rdp_and_legacy_win10_fallback() {
        assert_eq!(resolve_safe_display_affinity(false, false, 22631), WDA_NONE);
        assert_eq!(resolve_safe_display_affinity(false, true, 22631), WDA_NONE);
        // RDP 会话强制回退 WDA_NONE，避免远控端全黑
        assert_eq!(resolve_safe_display_affinity(true, true, 22631), WDA_NONE);
        // Win10 < 19041 (e.g., 17763 / 18363) 强制回退 WDA_NONE
        assert_eq!(resolve_safe_display_affinity(true, false, 18363), WDA_NONE);
        assert_eq!(resolve_safe_display_affinity(true, false, 19040), WDA_NONE);
        // Win10 >= 19041 & Win11 非远程会话方允许 WDA_EXCLUDEFROMCAPTURE
        assert_eq!(
            resolve_safe_display_affinity(true, false, 19041),
            WDA_EXCLUDEFROMCAPTURE
        );
        assert_eq!(
            resolve_safe_display_affinity(true, false, 22631),
            WDA_EXCLUDEFROMCAPTURE
        );
    }

    #[test]
    fn focus_assist_avoidance_decouples_from_full_virtual_screen_rect() {
        let full = RectI::new(-1920, 0, 2560, 1440);
        let avoid = apply_focus_assist_avoidance_rect(full);
        assert_eq!(avoid.left, -1920);
        assert_eq!(avoid.top, 0);
        assert_eq!(avoid.width(), full.width() - 1);
        assert_eq!(avoid.height(), full.height() - 1);
    }
}

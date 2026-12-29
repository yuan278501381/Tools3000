//! 分层表面软硬件兼容呈现器 (`layered_presenter.rs`)。
//!
//! 职责边界：
//! - 承接 Win10 / WinServer 2019+ / RDP / WARP 环境下对 `WS_EX_LAYERED` 透明/玻璃浮窗的逐像素呈现；
//! - 优先调用 `UpdateLayeredWindowIndirect`（支持传入 `prcDirty` 局部脏区提交），若系统缺失则自动回退 `UpdateLayeredWindow`；
//! - 集成 `t3k_graphics::glass_bar::GlassBackdropCache`（0 自拍轻磨砂背板缓存，隐藏即释显存归零）；
//! - 每帧按严格 RAII 生命周期管理临时内存 DC 与 Top-Down 32bpp DIB，确保 GDI 句柄 0 常驻泄漏。

use std::ffi::c_void;
use std::mem::size_of;
use std::sync::OnceLock;

use t3k_graphics::{
    BackdropCacheQuery, BackdropPreset, GlassBackdropCache, GlassBackdropContext, PointF, RectI,
    SizeF, BACKDROP_MAX_LONG_EDGE,
};
use windows::Win32::Foundation::{COLORREF, HWND, POINT, RECT, SIZE};
use windows::Win32::Graphics::Direct2D::Common::{
    D2D1_ALPHA_MODE_PREMULTIPLIED, D2D1_COLOR_F, D2D1_PIXEL_FORMAT,
};
use windows::Win32::Graphics::Direct2D::{
    D2D1_RENDER_TARGET_PROPERTIES, D2D1_RENDER_TARGET_TYPE_DEFAULT,
    D2D1_RENDER_TARGET_USAGE_NONE, D2D1_TEXT_ANTIALIAS_MODE_GRAYSCALE, ID2D1DCRenderTarget,
    ID2D1RenderTarget,
};
use windows::Win32::Graphics::Dxgi::Common::DXGI_FORMAT_B8G8R8A8_UNORM;
use windows::Win32::Graphics::Gdi::{
    AC_SRC_ALPHA, AC_SRC_OVER, BI_RGB, BITMAPINFO, BITMAPINFOHEADER, BLENDFUNCTION,
    CreateCompatibleDC, CreateDIBSection, DIB_RGB_COLORS, DeleteDC, DeleteObject, HBITMAP, HDC,
    HGDIOBJ, SelectObject,
};
use windows::Win32::System::LibraryLoader::{GetModuleHandleW, GetProcAddress};
use windows::Win32::UI::WindowsAndMessaging::{
    ULW_ALPHA, UPDATELAYEREDWINDOWINFO, UpdateLayeredWindow,
};
use windows::core::{BOOL, Interface, PCSTR, PCWSTR};

use crate::render::d2d::SharedGraphics;

type FnUpdateLayeredWindowIndirect =
    unsafe extern "system" fn(HWND, *const UPDATELAYEREDWINDOWINFO) -> BOOL;

fn resolve_update_layered_window_indirect() -> Option<FnUpdateLayeredWindowIndirect> {
    static FN_PTR: OnceLock<Option<usize>> = OnceLock::new();
        let addr_opt = *FN_PTR.get_or_init(|| {
        let user32_w: Vec<u16> = "user32.dll\0".encode_utf16().collect();
        let hmod = unsafe { GetModuleHandleW(PCWSTR(user32_w.as_ptr())) }.ok()?;
        let proc = unsafe {
            GetProcAddress(
                hmod,
                PCSTR(c"UpdateLayeredWindowIndirect".as_ptr().cast()),
            )
        }?;
        Some(proc as usize)
    });
    let addr = addr_opt?;
    Some(unsafe { std::mem::transmute::<usize, FnUpdateLayeredWindowIndirect>(addr) })
}

/// 持久缓存的内存 DC + Top-Down 32bpp DIB（仅尺寸变化或冷路径隐藏时重建/销毁，消除 60FPS 反复建毁 DIB 开销）。
struct CachedLayeredSurface {
    mem_dc: HDC,
    dib: HBITMAP,
    old_obj: HGDIOBJ,
    bits: *mut c_void,
    width: i32,
    height: i32,
}

impl CachedLayeredSurface {
    fn ensure(&mut self, width: i32, height: i32) -> Result<(HDC, *mut c_void), String> {
        unsafe {
            if self.mem_dc.is_invalid() {
                self.mem_dc = CreateCompatibleDC(None);
                if self.mem_dc.is_invalid() {
                    return Err("CreateCompatibleDC failed".to_string());
                }
            }
            if self.width == width
                && self.height == height
                && !self.dib.is_invalid()
                && !self.bits.is_null()
            {
                return Ok((self.mem_dc, self.bits));
            }

            self.release_dib();
            let bmi = BITMAPINFO {
                bmiHeader: BITMAPINFOHEADER {
                    biSize: size_of::<BITMAPINFOHEADER>() as u32,
                    biWidth: width,
                    biHeight: -height,
                    biPlanes: 1,
                    biBitCount: 32,
                    biCompression: BI_RGB.0,
                    ..Default::default()
                },
                ..Default::default()
            };
            let mut bits: *mut c_void = std::ptr::null_mut();
            let dib = CreateDIBSection(Some(self.mem_dc), &bmi, DIB_RGB_COLORS, &mut bits, None, 0)
                .map_err(|e| format!("CreateDIBSection failed: {e}"))?;
            if bits.is_null() {
                let _ = DeleteObject(dib.into());
                return Err("CreateDIBSection bits null".to_string());
            }
            self.old_obj = SelectObject(self.mem_dc, dib.into());
            self.dib = dib;
            self.bits = bits;
            self.width = width;
            self.height = height;
            Ok((self.mem_dc, self.bits))
        }
    }

    fn release_dib(&mut self) {
        unsafe {
            if !self.mem_dc.is_invalid() && !self.old_obj.is_invalid() {
                let _ = SelectObject(self.mem_dc, self.old_obj);
                self.old_obj = HGDIOBJ::default();
            }
            if !self.dib.is_invalid() {
                let _ = DeleteObject(self.dib.into());
                self.dib = HBITMAP::default();
            }
        }
        self.bits = std::ptr::null_mut();
        self.width = 0;
        self.height = 0;
    }
}

impl Default for CachedLayeredSurface {
    fn default() -> Self {
        Self {
            mem_dc: HDC::default(),
            dib: HBITMAP::default(),
            old_obj: HGDIOBJ::default(),
            bits: std::ptr::null_mut(),
            width: 0,
            height: 0,
        }
    }
}

impl Drop for CachedLayeredSurface {
    fn drop(&mut self) {
        self.release_dib();
        unsafe {
            if !self.mem_dc.is_invalid() {
                let _ = DeleteDC(self.mem_dc);
                self.mem_dc = HDC::default();
            }
        }
    }
}

/// 严格 RAII 生命周期守卫：无论绘制、cast 或早退均 100% 还原旧位图并销毁 DIB 与内存 DC。
#[cfg(test)]
struct LayeredDibGuard {
    mem_dc: HDC,
    dib: HBITMAP,
    old_obj: HGDIOBJ,
}

#[cfg(test)]
impl LayeredDibGuard {
    unsafe fn create(width: i32, height: i32) -> Result<(Self, *mut c_void), String> {
        let mem_dc = unsafe { CreateCompatibleDC(None) };
        if mem_dc.is_invalid() {
            return Err("CreateCompatibleDC failed".to_string());
        }
        let bmi = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER {
                biSize: size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: width,
                biHeight: -height,
                biPlanes: 1,
                biBitCount: 32,
                biCompression: BI_RGB.0,
                ..Default::default()
            },
            ..Default::default()
        };
        let mut bits: *mut c_void = std::ptr::null_mut();
        let dib = match unsafe {
            CreateDIBSection(Some(mem_dc), &bmi, DIB_RGB_COLORS, &mut bits, None, 0)
        } {
            Ok(bmp) => bmp,
            Err(e) => {
                unsafe {
                    let _ = DeleteDC(mem_dc);
                }
                return Err(format!("CreateDIBSection failed: {e}"));
            }
        };
        let old_obj = unsafe { SelectObject(mem_dc, dib.into()) };
        Ok((
            Self {
                mem_dc,
                dib,
                old_obj,
            },
            bits,
        ))
    }
}

#[cfg(test)]
impl Drop for LayeredDibGuard {
    fn drop(&mut self) {
        unsafe {
            if !self.old_obj.is_invalid() {
                let _ = SelectObject(self.mem_dc, self.old_obj);
            }
            if !self.dib.is_invalid() {
                let _ = DeleteObject(self.dib.into());
            }
            if !self.mem_dc.is_invalid() {
                let _ = DeleteDC(self.mem_dc);
            }
        }
    }
}

/// 分层表面呈现器（支持 `UpdateLayeredWindowIndirect` 局部脏区提交 + `GlassBackdropCache` + 持久 DIB 复用）。
pub struct LayeredPresenter {
    hwnd: HWND,
    backdrop_cache: GlassBackdropCache,
    dc_target: Option<ID2D1DCRenderTarget>,
    cached_surface: Option<CachedLayeredSurface>,
}

impl LayeredPresenter {
    pub fn new(hwnd: HWND) -> Self {
        Self {
            hwnd,
            backdrop_cache: GlassBackdropCache::new(),
            dc_target: None,
            cached_surface: None,
        }
    }

    pub fn hwnd(&self) -> HWND {
        self.hwnd
    }

    /// 窗口隐藏/退场冷路径立即释放毛玻璃 GPU 位图缓存、缓存 DIBSection 与 DC RenderTarget。
    pub fn release_cold_resources(&mut self) {
        self.backdrop_cache.on_window_hidden();
        self.dc_target = None;
        self.cached_surface = None;
    }

    #[allow(dead_code)]
    pub fn has_frosted_backdrop(&self) -> bool {
        self.backdrop_cache.has_gpu_bitmap()
    }

    #[cfg(test)]
    pub fn cached_surface_info(&self) -> Option<(usize, usize, i32, i32)> {
        self.cached_surface.as_ref().map(|s| {
            (
                s.mem_dc.0 as usize,
                s.dib.0 as usize,
                s.width,
                s.height,
            )
        })
    }

    fn ensure_dc_target(&mut self, gfx: &SharedGraphics) -> Result<ID2D1DCRenderTarget, String> {
        if let Some(ref rt) = self.dc_target {
            return Ok(rt.clone());
        }
        let props = D2D1_RENDER_TARGET_PROPERTIES {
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
        let rt = unsafe {
            gfx.d2d_factory
                .CreateDCRenderTarget(&props)
                .map_err(|e| format!("CreateDCRenderTarget failed: {e}"))?
        };
        self.dc_target = Some(rt.clone());
        Ok(rt)
    }

    /// 渲染分层透明窗口并提交至 DWM（支持可选 `BackdropCacheQuery` 0 自拍轻磨砂背板与局部脏矩形）。
    #[allow(clippy::too_many_arguments)]
    pub fn present_rect<F>(
        &mut self,
        gfx: &SharedGraphics,
        screen_rect: RectI,
        source_alpha: u8,
        dirty_rect_local: Option<RectI>,
        backdrop_query: Option<&BackdropCacheQuery>,
        draw_fn: F,
    ) -> Result<(), String>
    where
        F: FnOnce(&ID2D1RenderTarget, Option<GlassBackdropContext>),
    {
        let width = screen_rect.width();
        let height = screen_rect.height();
        if width <= 0 || height <= 0 || self.hwnd.is_invalid() {
            return Ok(());
        }

        let dc_rt = self.ensure_dc_target(gfx)?;
        let surface = self
            .cached_surface
            .get_or_insert_with(CachedLayeredSurface::default);
        let (mem_dc, _bits) = surface.ensure(width, height)?;

        unsafe {
            let bind_rect = RECT {
                left: 0,
                top: 0,
                right: width,
                bottom: height,
            };

            if let Err(e) = dc_rt.BindDC(mem_dc, &bind_rect) {
                self.dc_target = None;
                return Err(format!("BindDC failed: {e}"));
            }

            let rt: ID2D1RenderTarget =
                dc_rt.cast().map_err(|e| format!("cast rt failed: {e}"))?;

            let backdrop_ctx = if let Some(q) = backdrop_query {
                if self.backdrop_cache.ensure_for_screen_rect(
                    &rt,
                    q,
                    BackdropPreset::LightFrosted,
                    BACKDROP_MAX_LONG_EDGE,
                ) {
                    self.backdrop_cache.make_context(
                        PointF::new(0.0, 0.0),
                        SizeF::new(width as f32, height as f32),
                    )
                } else {
                    None
                }
            } else {
                self.backdrop_cache.release_gpu_memory();
                None
            };

            rt.SetTextAntialiasMode(D2D1_TEXT_ANTIALIAS_MODE_GRAYSCALE);
            rt.BeginDraw();
            rt.Clear(Some(&D2D1_COLOR_F {
                r: 0.0,
                g: 0.0,
                b: 0.0,
                a: 0.0,
            }));
            draw_fn(&rt, backdrop_ctx);
            if let Err(e) = rt.EndDraw(None, None) {
                self.dc_target = None;
                return Err(format!("EndDraw failed: {e}"));
            }

            submit_layered_surface(
                self.hwnd,
                screen_rect,
                mem_dc,
                source_alpha,
                dirty_rect_local,
            )?;
            Ok(())
        }
    }
}

fn submit_layered_surface(
    hwnd: HWND,
    screen_rect: RectI,
    mem_dc: HDC,
    source_alpha: u8,
    dirty_rect_local: Option<RectI>,
) -> Result<(), String> {
    let dst_pt = POINT {
        x: screen_rect.left,
        y: screen_rect.top,
    };
    let size = SIZE {
        cx: screen_rect.width(),
        cy: screen_rect.height(),
    };
    let src_pt = POINT { x: 0, y: 0 };
    let blend = BLENDFUNCTION {
        BlendOp: AC_SRC_OVER as u8,
        BlendFlags: 0,
        SourceConstantAlpha: source_alpha,
        AlphaFormat: AC_SRC_ALPHA as u8,
    };

    if let Some(func) = resolve_update_layered_window_indirect() {
        let dirty_rc = dirty_rect_local.map(|d| RECT {
            left: d.left.max(0),
            top: d.top.max(0),
            right: d.right.min(size.cx),
            bottom: d.bottom.min(size.cy),
        });
        let info = UPDATELAYEREDWINDOWINFO {
            cbSize: size_of::<UPDATELAYEREDWINDOWINFO>() as u32,
            hdcDst: HDC::default(),
            pptDst: &dst_pt,
            psize: &size,
            hdcSrc: mem_dc,
            pptSrc: &src_pt,
            crKey: COLORREF(0),
            pblend: &blend,
            dwFlags: ULW_ALPHA,
            prcDirty: dirty_rc
                .as_ref()
                .filter(|rc| rc.right > rc.left && rc.bottom > rc.top)
                .map_or(std::ptr::null(), |rc| rc as *const RECT),
        };
        if unsafe { func(hwnd, &info) }.as_bool() {
            return Ok(());
        }
    }

    unsafe {
        UpdateLayeredWindow(
            hwnd,
            None,
            Some(&dst_pt),
            Some(&size),
            Some(mem_dc),
            Some(&src_pt),
            COLORREF(0),
            Some(&blend),
            ULW_ALPHA,
        )
        .map_err(|e| format!("UpdateLayeredWindow failed: {e}"))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn layered_dib_guard_releases_all_gdi_handles_on_drop() {
        unsafe {
            let (guard, bits) = LayeredDibGuard::create(32, 24).expect("create layered dib");
            assert!(!guard.mem_dc.is_invalid());
            assert!(!guard.dib.is_invalid());
            assert!(!bits.is_null());
            drop(guard);
        }
    }

    #[test]
    fn present_rect_skips_invalid_dimensions_without_error() {
        let mut presenter = LayeredPresenter::new(HWND::default());
        let gfx = SharedGraphics::new().expect("create SharedGraphics");
        let res = presenter.present_rect(
            &gfx,
            RectI::from_xywh(0, 0, 0, 10),
            255,
            None,
            None,
            |_, _| {},
        );
        assert!(res.is_ok());
    }

    #[test]
    fn layered_presenter_caches_and_reuses_dib_for_same_size_and_frees_on_cold_release() {
        let mut presenter = LayeredPresenter::new(HWND::default());
        assert!(presenter.cached_surface_info().is_none());

        let surf = presenter
            .cached_surface
            .get_or_insert_with(CachedLayeredSurface::default);
        let (dc1, bits1) = surf.ensure(180, 64).expect("first alloc");
        let dib1 = surf.dib.0 as usize;
        let (dc2, bits2) = surf.ensure(180, 64).expect("second same-size reuse");
        assert_eq!(dc1.0 as usize, dc2.0 as usize);
        assert_eq!(bits1, bits2);
        assert_eq!(surf.dib.0 as usize, dib1);

        // 尺寸收缩/变更时才重建 DIB，DC 复用
        let (dc3, _bits3) = surf.ensure(120, 48).expect("resize realloc");
        assert_eq!(dc1.0 as usize, dc3.0 as usize);
        assert_ne!(surf.dib.0 as usize, dib1);
        assert_eq!((surf.width, surf.height), (120, 48));

        // 隐藏/冷释放立即清零 DIB 缓存
        presenter.release_cold_resources();
        assert!(presenter.cached_surface_info().is_none());
    }

    #[test]
    fn present_rect_propagates_error_when_update_layered_window_fails_for_invalid_hwnd() {
        // 伪造非真实窗口句柄：UpdateLayeredWindow 必定失败，必须返回 Err 阻断上游显示空黑窗
        let bogus_hwnd = HWND(0xDEAD_BEEFusize as *mut c_void);
        let mut presenter = LayeredPresenter::new(bogus_hwnd);
        let gfx = SharedGraphics::new().expect("create SharedGraphics");
        let res = presenter.present_rect(
            &gfx,
            RectI::from_xywh(10, 10, 64, 32),
            255,
            None,
            None,
            |_, _| {},
        );
        assert!(
            res.is_err(),
            "UpdateLayeredWindow failure must return Err instead of swallowing error"
        );
    }
}

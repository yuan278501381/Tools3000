//! 独立窗口抗遮挡采集（WGC `Windows.Graphics.Capture` + `PrintWindow` 降级）、
//! UAC 安全桌面 (`OpenInputDesktop`) 检测与 DXGI HDR 色调映射采集辅助 (`window_capturer.rs`)。
//!
//! 工程约束：
//! - 零 `Cargo.toml` 改动：通过 `LoadLibraryExW(..., LOAD_LIBRARY_SEARCH_SYSTEM32)` + `GetProcAddress`
//!   按需动态解析 `OpenInputDesktop` / `PrintWindow` / WinRT `GraphicsCaptureItemInterop` / `CreateDirect3D11DeviceFromDXGIDevice`；
//! - 严禁在热路径调用 `trimWorkingSet`；
//! - 当目标窗口被其他窗口遮挡或处于后台时，WGC / `PrintWindow` 仍可独立抓取窗口表面而不混入上层遮挡窗体。

use std::ffi::c_void;
use std::mem::size_of;
use std::ptr::{null, null_mut};
use std::sync::OnceLock;
use std::time::{Duration, Instant};

use t3k_capture_record::{
    WindowCaptureBackendKind, is_capturable_window_filter_allowed, select_window_capture_backend,
};
use t3k_graphics::{DEFAULT_SDR_WHITE_NITS, HdrToneMap};
use windows::Win32::Foundation::{HMODULE, HWND, RECT};
use windows::Win32::Graphics::Direct3D::{D3D_DRIVER_TYPE_HARDWARE, D3D_FEATURE_LEVEL_11_0};
use windows::Win32::Graphics::Direct3D11::{
    D3D11_CPU_ACCESS_READ, D3D11_CREATE_DEVICE_BGRA_SUPPORT, D3D11_MAP_READ,
    D3D11_MAPPED_SUBRESOURCE, D3D11_SDK_VERSION, D3D11_TEXTURE2D_DESC, D3D11_USAGE_STAGING,
    D3D11CreateDevice, ID3D11Device, ID3D11DeviceContext, ID3D11Resource, ID3D11Texture2D,
};
use windows::Win32::Graphics::Dwm::{DWMWA_CLOAKED, DwmGetWindowAttribute};
use windows::Win32::Graphics::Dxgi::Common::{
    DXGI_COLOR_SPACE_RGB_FULL_G10_NONE_P709, DXGI_COLOR_SPACE_RGB_FULL_G2084_NONE_P2020,
    DXGI_FORMAT_B8G8R8A8_UNORM, DXGI_FORMAT_R10G10B10A2_UNORM, DXGI_FORMAT_R16G16B16A16_FLOAT,
    DXGI_SAMPLE_DESC,
};
use windows::Win32::Graphics::Dxgi::{
    CreateDXGIFactory1, DXGI_ERROR_WAIT_TIMEOUT, DXGI_OUTDUPL_FRAME_INFO, IDXGIDevice,
    IDXGIFactory1, IDXGIOutput5, IDXGIOutput6, IDXGIOutputDuplication, IDXGIResource,
};
use windows::Win32::Graphics::Gdi::{
    BI_RGB, BITMAPINFO, BITMAPINFOHEADER, CreateCompatibleDC, CreateDIBSection, DIB_RGB_COLORS,
    DeleteDC, DeleteObject, GetDC, HBITMAP, HDC, HGDIOBJ, ReleaseDC, SelectObject,
};
use windows::Win32::System::LibraryLoader::{
    GetModuleHandleW, GetProcAddress, LOAD_LIBRARY_SEARCH_SYSTEM32, LoadLibraryExW,
};
use windows::Win32::UI::WindowsAndMessaging::{
    GA_ROOT, GWL_EXSTYLE, GetAncestor, GetClassNameW, GetWindowLongW, GetWindowRect,
    GetWindowTextLengthW, IsIconic, IsWindow, IsWindowVisible, WS_EX_TOOLWINDOW,
};
use windows::core::{GUID, HRESULT, Interface, PCSTR, PCWSTR};

const DESKTOP_READOBJECTS: u32 = 0x0001;
const PW_RENDERFULLCONTENT: u32 = 0x0000_0002;
const RO_INIT_MULTITHREADED: u32 = 1;
const DIRECTX_PIXEL_FORMAT_B8G8R8A8_UINT_NORMALIZED: i32 = 87;

const IID_IGRAPHICS_CAPTURE_ITEM_INTEROP: GUID =
    GUID::from_u128(0x3628_e81b_3cac_4c60_b7f4_23ce_0e0c_3356);
const IID_IGRAPHICS_CAPTURE_ITEM: GUID =
    GUID::from_u128(0x79c3_f95b_31f7_4ec2_a464_632e_f5d3_0760);
const IID_IDIRECT3D11_CAPTURE_FRAME_POOL_STATICS2: GUID =
    GUID::from_u128(0x589b_103f_6bbc_5df5_a991_02e2_8b3b_66d5);
const IID_IDIRECT3D_DEVICE: GUID = GUID::from_u128(0xa376_24ab_8d5f_4650_9d3e_9eae_3d9b_c670);
const IID_IDIRECT3D_DXGI_INTERFACE_ACCESS: GUID =
    GUID::from_u128(0xa9b3_d012_3df2_4ee3_b8d1_8695_f457_d3c1);
const IID_IGRAPHICS_CAPTURE_SESSION2: GUID =
    GUID::from_u128(0x2c39_ae40_7d2e_5044_804e_8b67_99d4_cf9e);
const IID_IGRAPHICS_CAPTURE_SESSION3: GUID =
    GUID::from_u128(0xf2cd_d966_22ae_5ea1_9596_3a28_9344_c3be);
const IID_ICLOSABLE: GUID = GUID::from_u128(0x30d5_a829_7fa4_4026_83bb_d75b_ae4e_a99e);

#[repr(C)]
#[derive(Clone, Copy, Default)]
struct WinRtSizeInt32 {
    width: i32,
    height: i32,
}

struct WinRtComPtr(std::ptr::NonNull<c_void>);

unsafe impl Send for WinRtComPtr {}

impl WinRtComPtr {
    #[inline]
    fn from_raw(ptr: *mut c_void) -> Option<Self> {
        std::ptr::NonNull::new(ptr).map(Self)
    }

    #[inline]
    fn as_ptr(&self) -> *mut c_void {
        self.0.as_ptr()
    }

    unsafe fn vtbl(&self) -> *const *const c_void {
        unsafe { *(self.0.as_ptr() as *const *const *const c_void) }
    }

    unsafe fn query_interface(&self, iid: &GUID) -> Option<WinRtComPtr> {
        unsafe {
            let vtbl = self.vtbl();
            if vtbl.is_null() {
                return None;
            }
            let f: unsafe extern "system" fn(*mut c_void, *const GUID, *mut *mut c_void) -> HRESULT =
                std::mem::transmute(*vtbl.add(0));
            let mut out: *mut c_void = null_mut();
            if f(self.as_ptr(), iid, &mut out).is_ok() {
                WinRtComPtr::from_raw(out)
            } else {
                None
            }
        }
    }
}

impl Drop for WinRtComPtr {
    fn drop(&mut self) {
        unsafe {
            let vtbl = self.vtbl();
            if !vtbl.is_null() {
                let f: unsafe extern "system" fn(*mut c_void) -> u32 =
                    std::mem::transmute(*vtbl.add(2));
                let _ = f(self.as_ptr());
            }
        }
    }
}

fn load_system_module(name_utf16_nul: &[u16]) -> Option<HMODULE> {
    unsafe {
        if let Ok(h) = GetModuleHandleW(PCWSTR(name_utf16_nul.as_ptr()))
            && !h.is_invalid()
        {
            return Some(h);
        }
        LoadLibraryExW(
            PCWSTR(name_utf16_nul.as_ptr()),
            None,
            LOAD_LIBRARY_SEARCH_SYSTEM32,
        )
        .ok()
    }
}

/// 通过 `OpenInputDesktop(0, FALSE, DESKTOP_READOBJECTS)` 检测当前是否切入 UAC / 锁屏安全桌面。
pub(crate) fn is_desktop_temporarily_inaccessible() -> bool {
    type OpenInputDesktopFn = unsafe extern "system" fn(u32, i32, u32) -> *mut c_void;
    type CloseDesktopFn = unsafe extern "system" fn(*mut c_void) -> i32;

    static FNS: OnceLock<Option<(OpenInputDesktopFn, CloseDesktopFn)>> = OnceLock::new();
    let Some((open_fn, close_fn)) = FNS
        .get_or_init(|| {
            let u32_w: Vec<u16> = "user32.dll\0".encode_utf16().collect();
            let mod_u32 = load_system_module(&u32_w)?;
            unsafe {
                let p_open = GetProcAddress(mod_u32, PCSTR(c"OpenInputDesktop".as_ptr().cast()))?;
                let p_close = GetProcAddress(mod_u32, PCSTR(c"CloseDesktop".as_ptr().cast()))?;
                Some((
                    std::mem::transmute::<unsafe extern "system" fn() -> isize, OpenInputDesktopFn>(
                        p_open,
                    ),
                    std::mem::transmute::<unsafe extern "system" fn() -> isize, CloseDesktopFn>(
                        p_close,
                    ),
                ))
            }
        })
        .as_ref()
    else {
        return false;
    };

    unsafe {
        let hdesk = open_fn(0, 0, DESKTOP_READOBJECTS);
        if hdesk.is_null() {
            return true;
        }
        let _ = close_fn(hdesk);
        false
    }
}

/// 判断指定 `HWND` 是否允许作为独立窗口模式录制目标（排除自身浮层/桌面壳/最小化/Cloaked 窗口）。
pub(crate) fn is_capturable_top_level_window(hwnd: HWND) -> bool {
    if hwnd.0.is_null()
        || !unsafe { IsWindow(Some(hwnd)).as_bool() }
        || unsafe { GetAncestor(hwnd, GA_ROOT) } != hwnd
    {
        return false;
    }
    let is_visible = unsafe { IsWindowVisible(hwnd).as_bool() };
    let is_minimized = unsafe { IsIconic(hwnd).as_bool() };
    let ex_style = unsafe { GetWindowLongW(hwnd, GWL_EXSTYLE) } as u32;
    if (ex_style & WS_EX_TOOLWINDOW.0) != 0 {
        return false;
    }
    let mut cloaked: u32 = 0;
    let is_cloaked = unsafe {
        DwmGetWindowAttribute(
            hwnd,
            DWMWA_CLOAKED,
            (&mut cloaked as *mut u32).cast(),
            size_of::<u32>() as u32,
        )
        .is_ok()
    } && cloaked != 0;

    let mut cls_buf = [0u16; 96];
    let cls_len = unsafe { GetClassNameW(hwnd, &mut cls_buf) };
    if cls_len <= 0 {
        return false;
    }
    let cls_name = String::from_utf16_lossy(&cls_buf[..cls_len as usize]);
    let title_len = unsafe { GetWindowTextLengthW(hwnd) };
    if title_len <= 0 {
        return false;
    }
    let mut rc = RECT::default();
    if unsafe { GetWindowRect(hwnd, &mut rc) }.is_err() {
        return false;
    }
    is_capturable_window_filter_allowed(
        &cls_name,
        "window",
        is_visible,
        is_minimized,
        is_cloaked,
        rc.right - rc.left,
        rc.bottom - rc.top,
    )
}

fn call_print_window(hwnd: HWND, hdc: HDC) -> bool {
    type PrintWindowFn = unsafe extern "system" fn(HWND, HDC, u32) -> i32;
    static FN: OnceLock<Option<PrintWindowFn>> = OnceLock::new();
    let Some(pw_fn) = FN
        .get_or_init(|| {
            let u32_w: Vec<u16> = "user32.dll\0".encode_utf16().collect();
            let mod_u32 = load_system_module(&u32_w)?;
            unsafe {
                let p = GetProcAddress(mod_u32, PCSTR(c"PrintWindow".as_ptr().cast()))?;
                Some(std::mem::transmute::<
                    unsafe extern "system" fn() -> isize,
                    PrintWindowFn,
                >(p))
            }
        })
        .as_ref()
    else {
        return false;
    };
    unsafe { pw_fn(hwnd, hdc, PW_RENDERFULLCONTENT) != 0 || pw_fn(hwnd, hdc, 0) != 0 }
}

// ── WinRT WGC 动态探测与独立窗口抗遮挡帧池 ─────────────────────────────────────

struct WinRtWgcApis {
    ro_init: unsafe extern "system" fn(u32) -> HRESULT,
    ro_uninit: unsafe extern "system" fn(),
    ro_get_factory: unsafe extern "system" fn(*mut c_void, *const GUID, *mut *mut c_void) -> HRESULT,
    create_hstring: unsafe extern "system" fn(*const u16, u32, *mut *mut c_void) -> HRESULT,
    delete_hstring: unsafe extern "system" fn(*mut c_void) -> HRESULT,
    create_d3d11_winrt:
        unsafe extern "system" fn(*mut c_void, *mut *mut c_void) -> HRESULT,
}

fn winrt_wgc_apis() -> Option<&'static WinRtWgcApis> {
    static APIS: OnceLock<Option<WinRtWgcApis>> = OnceLock::new();
    APIS.get_or_init(|| {
        let combase_w: Vec<u16> = "combase.dll\0".encode_utf16().collect();
        let d3d11_w: Vec<u16> = "d3d11.dll\0".encode_utf16().collect();
        let combase = load_system_module(&combase_w)?;
        let d3d11 = load_system_module(&d3d11_w)?;
        unsafe {
            let p_ro_init = GetProcAddress(combase, PCSTR(c"RoInitialize".as_ptr().cast()))?;
            let p_ro_uninit = GetProcAddress(combase, PCSTR(c"RoUninitialize".as_ptr().cast()))?;
            let p_ro_fac =
                GetProcAddress(combase, PCSTR(c"RoGetActivationFactory".as_ptr().cast()))?;
            let p_new_str =
                GetProcAddress(combase, PCSTR(c"WindowsCreateString".as_ptr().cast()))?;
            let p_del_str =
                GetProcAddress(combase, PCSTR(c"WindowsDeleteString".as_ptr().cast()))?;
            let p_d3d_winrt = GetProcAddress(
                d3d11,
                PCSTR(c"CreateDirect3D11DeviceFromDXGIDevice".as_ptr().cast()),
            )?;
            type RoInitFn = unsafe extern "system" fn(u32) -> HRESULT;
            type RoUninitFn = unsafe extern "system" fn();
            type RoGetFactoryFn =
                unsafe extern "system" fn(*mut c_void, *const GUID, *mut *mut c_void) -> HRESULT;
            type CreateHStringFn =
                unsafe extern "system" fn(*const u16, u32, *mut *mut c_void) -> HRESULT;
            type DeleteHStringFn = unsafe extern "system" fn(*mut c_void) -> HRESULT;
            type CreateD3D11WinRtFn =
                unsafe extern "system" fn(*mut c_void, *mut *mut c_void) -> HRESULT;
            Some(WinRtWgcApis {
                ro_init: std::mem::transmute::<unsafe extern "system" fn() -> isize, RoInitFn>(
                    p_ro_init,
                ),
                ro_uninit: std::mem::transmute::<unsafe extern "system" fn() -> isize, RoUninitFn>(
                    p_ro_uninit,
                ),
                ro_get_factory: std::mem::transmute::<
                    unsafe extern "system" fn() -> isize,
                    RoGetFactoryFn,
                >(p_ro_fac),
                create_hstring: std::mem::transmute::<
                    unsafe extern "system" fn() -> isize,
                    CreateHStringFn,
                >(p_new_str),
                delete_hstring: std::mem::transmute::<
                    unsafe extern "system" fn() -> isize,
                    DeleteHStringFn,
                >(p_del_str),
                create_d3d11_winrt: std::mem::transmute::<
                    unsafe extern "system" fn() -> isize,
                    CreateD3D11WinRtFn,
                >(p_d3d_winrt),
            })
        }
    })
    .as_ref()
}

struct ScopedHString {
    raw: *mut c_void,
    del_fn: unsafe extern "system" fn(*mut c_void) -> HRESULT,
}

impl ScopedHString {
    fn create(apis: &WinRtWgcApis, s: &str) -> Option<Self> {
        let wide: Vec<u16> = s.encode_utf16().collect();
        let mut raw: *mut c_void = null_mut();
        let hr = unsafe { (apis.create_hstring)(wide.as_ptr(), wide.len() as u32, &mut raw) };
        if hr.is_ok() && !raw.is_null() {
            Some(Self {
                raw,
                del_fn: apis.delete_hstring,
            })
        } else {
            None
        }
    }
}

impl Drop for ScopedHString {
    fn drop(&mut self) {
        if !self.raw.is_null() {
            unsafe {
                let _ = (self.del_fn)(self.raw);
            }
            self.raw = null_mut();
        }
    }
}

pub(crate) fn is_wgc_window_capture_supported() -> bool {
    static SUPPORTED: OnceLock<bool> = OnceLock::new();
    *SUPPORTED.get_or_init(|| {
        let Some(apis) = winrt_wgc_apis() else {
            return false;
        };
        let ro_hr = unsafe { (apis.ro_init)(RO_INIT_MULTITHREADED) };
        let need_uninit = ro_hr.is_ok();
        let Some(class_str) =
            ScopedHString::create(apis, "Windows.Graphics.Capture.GraphicsCaptureItem")
        else {
            if need_uninit {
                unsafe { (apis.ro_uninit)() };
            }
            return false;
        };
        let mut interop_raw: *mut c_void = null_mut();
        let hr = unsafe {
            (apis.ro_get_factory)(
                class_str.raw,
                &IID_IGRAPHICS_CAPTURE_ITEM_INTEROP,
                &mut interop_raw,
            )
        };
        let ok = hr.is_ok() && !interop_raw.is_null();
        if let Some(interop) = WinRtComPtr::from_raw(interop_raw) {
            drop(interop);
        }
        if need_uninit {
            unsafe { (apis.ro_uninit)() };
        }
        ok
    })
}

fn create_d3d11_bgra_device() -> Option<(ID3D11Device, ID3D11DeviceContext)> {
    let levels = [D3D_FEATURE_LEVEL_11_0];
    let mut dev_opt: Option<ID3D11Device> = None;
    let mut ctx_opt: Option<ID3D11DeviceContext> = None;
    unsafe {
        D3D11CreateDevice(
            None,
            D3D_DRIVER_TYPE_HARDWARE,
            HMODULE::default(),
            D3D11_CREATE_DEVICE_BGRA_SUPPORT,
            Some(&levels),
            D3D11_SDK_VERSION,
            Some(&mut dev_opt),
            None,
            Some(&mut ctx_opt),
        )
        .ok()?;
    }
    Some((dev_opt?, ctx_opt?))
}

/// 基于 `Windows.Graphics.Capture` 的独立窗口抗遮挡采集器（仅录制目标窗口合成表面）。
struct RoInitGuard(Option<unsafe extern "system" fn()>);

impl Drop for RoInitGuard {
    fn drop(&mut self) {
        if let Some(uninit) = self.0.take() {
            unsafe { uninit() };
        }
    }
}

pub(crate) struct WgcWindowCapturer {
    target_hwnd: HWND,
    width: u32,
    height: u32,
    device: ID3D11Device,
    context: ID3D11DeviceContext,
    staging: Option<ID3D11Texture2D>,
    staging_dims: (u32, u32),
    frame_pool: WinRtComPtr,
    session: WinRtComPtr,
    _item: WinRtComPtr,
    _winrt_dev: WinRtComPtr,
    last_frame: Vec<u8>,
    has_valid_frame: bool,
    // 必须位于结构体最末字段：确保所有 D3D11 / WinRT COM 对象先按序 Drop，再执行 RoUninitialize
    _ro_guard: RoInitGuard,
}

impl WgcWindowCapturer {
    pub fn try_new(target_hwnd: HWND, width: u32, height: u32, include_cursor: bool) -> Option<Self> {
        if target_hwnd.0.is_null() || !unsafe { IsWindow(Some(target_hwnd)).as_bool() } {
            return None;
        }
        let apis = winrt_wgc_apis()?;
        let ro_hr = unsafe { (apis.ro_init)(RO_INIT_MULTITHREADED) };
        let _ro_guard = RoInitGuard(if ro_hr.is_ok() {
            Some(apis.ro_uninit)
        } else {
            None
        });

        let (device, context) = create_d3d11_bgra_device()?;
        let dxgi_dev: IDXGIDevice = device.cast().ok()?;
        let mut insp_raw: *mut c_void = null_mut();
        if unsafe { (apis.create_d3d11_winrt)(dxgi_dev.as_raw(), &mut insp_raw) }.is_err() {
            return None;
        }
        let insp = WinRtComPtr::from_raw(insp_raw)?;
        let winrt_dev = unsafe { insp.query_interface(&IID_IDIRECT3D_DEVICE) }?;

        let item_cls =
            ScopedHString::create(apis, "Windows.Graphics.Capture.GraphicsCaptureItem")?;
        let mut interop_raw: *mut c_void = null_mut();
        if unsafe {
            (apis.ro_get_factory)(
                item_cls.raw,
                &IID_IGRAPHICS_CAPTURE_ITEM_INTEROP,
                &mut interop_raw,
            )
        }
        .is_err()
        {
            return None;
        }
        let interop = WinRtComPtr::from_raw(interop_raw)?;
        let mut item_raw: *mut c_void = null_mut();
        unsafe {
            let vtbl = interop.vtbl();
            let create_for_win: unsafe extern "system" fn(
                *mut c_void,
                HWND,
                *const GUID,
                *mut *mut c_void,
            ) -> HRESULT = std::mem::transmute(*vtbl.add(3));
            if create_for_win(
                interop.as_ptr(),
                target_hwnd,
                &IID_IGRAPHICS_CAPTURE_ITEM,
                &mut item_raw,
            )
            .is_err()
            {
                return None;
            }
        }
        let item = WinRtComPtr::from_raw(item_raw)?;
        let mut item_size = WinRtSizeInt32 {
            width: width as i32,
            height: height as i32,
        };
        unsafe {
            let vtbl = item.vtbl();
            let get_size: unsafe extern "system" fn(*mut c_void, *mut WinRtSizeInt32) -> HRESULT =
                std::mem::transmute(*vtbl.add(7));
            let mut queried = WinRtSizeInt32::default();
            if get_size(item.as_ptr(), &mut queried).is_ok()
                && queried.width > 0
                && queried.height > 0
            {
                item_size = queried;
            }
        }

        let pool_cls =
            ScopedHString::create(apis, "Windows.Graphics.Capture.Direct3D11CaptureFramePool")?;
        let mut pool_statics_raw: *mut c_void = null_mut();
        if unsafe {
            (apis.ro_get_factory)(
                pool_cls.raw,
                &IID_IDIRECT3D11_CAPTURE_FRAME_POOL_STATICS2,
                &mut pool_statics_raw,
            )
        }
        .is_err()
        {
            return None;
        }
        let pool_statics = WinRtComPtr::from_raw(pool_statics_raw)?;
        let mut pool_raw: *mut c_void = null_mut();
        unsafe {
            let vtbl = pool_statics.vtbl();
            let create_free: unsafe extern "system" fn(
                *mut c_void,
                *mut c_void,
                i32,
                i32,
                WinRtSizeInt32,
                *mut *mut c_void,
            ) -> HRESULT = std::mem::transmute(*vtbl.add(6));
            if create_free(
                pool_statics.as_ptr(),
                winrt_dev.as_ptr(),
                DIRECTX_PIXEL_FORMAT_B8G8R8A8_UINT_NORMALIZED,
                2,
                item_size,
                &mut pool_raw,
            )
            .is_err()
            {
                return None;
            }
        }
        let frame_pool = WinRtComPtr::from_raw(pool_raw)?;

        let mut sess_raw: *mut c_void = null_mut();
        unsafe {
            let vtbl = frame_pool.vtbl();
            let create_sess: unsafe extern "system" fn(
                *mut c_void,
                *mut c_void,
                *mut *mut c_void,
            ) -> HRESULT = std::mem::transmute(*vtbl.add(10));
            if create_sess(frame_pool.as_ptr(), item.as_ptr(), &mut sess_raw).is_err() {
                return None;
            }
        }
        let session = WinRtComPtr::from_raw(sess_raw)?;

        if let Some(sess2) = unsafe { session.query_interface(&IID_IGRAPHICS_CAPTURE_SESSION2) } {
            unsafe {
                let vtbl = sess2.vtbl();
                let put_cursor: unsafe extern "system" fn(*mut c_void, u8) -> HRESULT =
                    std::mem::transmute(*vtbl.add(7));
                let _ = put_cursor(sess2.as_ptr(), u8::from(include_cursor));
            }
        }
        if let Some(sess3) = unsafe { session.query_interface(&IID_IGRAPHICS_CAPTURE_SESSION3) } {
            unsafe {
                let vtbl = sess3.vtbl();
                let put_border: unsafe extern "system" fn(*mut c_void, u8) -> HRESULT =
                    std::mem::transmute(*vtbl.add(7));
                let _ = put_border(sess3.as_ptr(), 0);
            }
        }

        unsafe {
            let vtbl = session.vtbl();
            let start_cap: unsafe extern "system" fn(*mut c_void) -> HRESULT =
                std::mem::transmute(*vtbl.add(6));
            if start_cap(session.as_ptr()).is_err() {
                return None;
            }
        }

        let frame_bytes = (width as usize).saturating_mul(height as usize).saturating_mul(4);
        Some(Self {
            target_hwnd,
            width,
            height,
            device,
            context,
            staging: None,
            staging_dims: (0, 0),
            frame_pool,
            session,
            _item: item,
            _winrt_dev: winrt_dev,
            last_frame: vec![0u8; frame_bytes],
            has_valid_frame: false,
            _ro_guard,
        })
    }

    pub fn capture_into_slice(&mut self, dst: &mut [u8]) -> bool {
        let frame_bytes = (self.width as usize).saturating_mul(self.height as usize).saturating_mul(4);
        if dst.len() < frame_bytes || !unsafe { IsWindow(Some(self.target_hwnd)).as_bool() } {
            return false;
        }

        // 排空队列取最新一帧，最小化采集延迟
        let mut latest_frame: Option<WinRtComPtr> = None;
        loop {
            let mut f_raw: *mut c_void = null_mut();
            let hr = unsafe {
                let vtbl = self.frame_pool.vtbl();
                let try_next: unsafe extern "system" fn(*mut c_void, *mut *mut c_void) -> HRESULT =
                    std::mem::transmute(*vtbl.add(7));
                try_next(self.frame_pool.as_ptr(), &mut f_raw)
            };
            if hr.is_err() {
                break;
            }
            let Some(frame) = WinRtComPtr::from_raw(f_raw) else {
                break;
            };
            latest_frame = Some(frame);
        }

        if let Some(frame) = latest_frame {
            let mut surf_raw: *mut c_void = null_mut();
            let ok = unsafe {
                let vtbl = frame.vtbl();
                let get_surf: unsafe extern "system" fn(*mut c_void, *mut *mut c_void) -> HRESULT =
                    std::mem::transmute(*vtbl.add(6));
                get_surf(frame.as_ptr(), &mut surf_raw).is_ok()
            };
            if ok && let Some(surf) = WinRtComPtr::from_raw(surf_raw) {
                if let Some(access) =
                    unsafe { surf.query_interface(&IID_IDIRECT3D_DXGI_INTERFACE_ACCESS) }
                {
                    let mut tex_raw: *mut c_void = null_mut();
                    let tex_ok = unsafe {
                        let vtbl = access.vtbl();
                        let get_iface: unsafe extern "system" fn(
                            *mut c_void,
                            *const GUID,
                            *mut *mut c_void,
                        ) -> HRESULT = std::mem::transmute(*vtbl.add(3));
                        get_iface(access.as_ptr(), &ID3D11Texture2D::IID, &mut tex_raw).is_ok()
                            && !tex_raw.is_null()
                    };
                    if tex_ok {
                        let tex = unsafe { ID3D11Texture2D::from_raw(tex_raw) };
                        if self.copy_texture_to_last_frame(&tex) {
                            self.has_valid_frame = true;
                        }
                    }
                }
            }
        }

        if self.has_valid_frame {
            dst[..frame_bytes].copy_from_slice(&self.last_frame[..frame_bytes]);
            true
        } else {
            false
        }
    }

    fn copy_texture_to_last_frame(&mut self, tex: &ID3D11Texture2D) -> bool {
        let mut desc = D3D11_TEXTURE2D_DESC::default();
        unsafe { tex.GetDesc(&mut desc) };
        if desc.Width == 0 || desc.Height == 0 {
            return false;
        }
        if self.staging.is_none() || self.staging_dims != (desc.Width, desc.Height) {
            let st_desc = D3D11_TEXTURE2D_DESC {
                Width: desc.Width,
                Height: desc.Height,
                MipLevels: 1,
                ArraySize: 1,
                Format: desc.Format,
                SampleDesc: DXGI_SAMPLE_DESC {
                    Count: 1,
                    Quality: 0,
                },
                Usage: D3D11_USAGE_STAGING,
                BindFlags: 0,
                CPUAccessFlags: D3D11_CPU_ACCESS_READ.0 as u32,
                MiscFlags: 0,
            };
            let mut st_opt: Option<ID3D11Texture2D> = None;
            if unsafe { self.device.CreateTexture2D(&st_desc, None, Some(&mut st_opt)) }.is_err() {
                return false;
            }
            self.staging = st_opt;
            self.staging_dims = (desc.Width, desc.Height);
        }
        let Some(ref st) = self.staging else {
            return false;
        };
        let dst_res: ID3D11Resource = match st.cast() {
            Ok(r) => r,
            Err(_) => return false,
        };
        let src_res: ID3D11Resource = match tex.cast() {
            Ok(r) => r,
            Err(_) => return false,
        };
        unsafe { self.context.CopyResource(&dst_res, &src_res) };

        let mut mapped = D3D11_MAPPED_SUBRESOURCE::default();
        if unsafe { self.context.Map(&dst_res, 0, D3D11_MAP_READ, 0, Some(&mut mapped)) }.is_err()
            || mapped.pData.is_null()
        {
            return false;
        }

        let copy_w = desc.Width.min(self.width) as usize;
        let copy_h = desc.Height.min(self.height) as usize;
        let dst_stride = (self.width as usize) * 4;
        let src_pitch = mapped.RowPitch as usize;
        let copy_bytes = copy_w * 4;

        if src_pitch >= copy_bytes {
            self.last_frame.fill(0);
            for y in 0..copy_h {
                let srow = unsafe {
                    std::slice::from_raw_parts((mapped.pData as *const u8).add(y * src_pitch), copy_bytes)
                };
                let drow = &mut self.last_frame[y * dst_stride..y * dst_stride + copy_bytes];
                drow.copy_from_slice(srow);
                for px in drow.as_chunks_mut::<4>().0 {
                    px[3] = 255;
                }
            }
        }
        unsafe { self.context.Unmap(&dst_res, 0) };
        src_pitch >= copy_bytes
    }
}

impl Drop for WgcWindowCapturer {
    fn drop(&mut self) {
        if let Some(closable) = unsafe { self.session.query_interface(&IID_ICLOSABLE) } {
            unsafe {
                let vtbl = closable.vtbl();
                let close_fn: unsafe extern "system" fn(*mut c_void) -> HRESULT =
                    std::mem::transmute(*vtbl.add(6));
                let _ = close_fn(closable.as_ptr());
            }
        }
        if let Some(closable) = unsafe { self.frame_pool.query_interface(&IID_ICLOSABLE) } {
            unsafe {
                let vtbl = closable.vtbl();
                let close_fn: unsafe extern "system" fn(*mut c_void) -> HRESULT =
                    std::mem::transmute(*vtbl.add(6));
                let _ = close_fn(closable.as_ptr());
            }
        }
    }
}

// ── PrintWindow 独立窗口采集降级路径 ───────────────────────────────────────────

pub(crate) struct PrintWindowCapturer {
    target_hwnd: HWND,
    width: i32,
    height: i32,
    screen_dc: HDC,
    mem_dc: HDC,
    dib: HBITMAP,
    old_obj: HGDIOBJ,
    bits: *mut u8,
}

impl PrintWindowCapturer {
    pub fn try_new(target_hwnd: HWND, width: i32, height: i32) -> Option<Self> {
        if target_hwnd.0.is_null()
            || !unsafe { IsWindow(Some(target_hwnd)).as_bool() }
            || width <= 0
            || height <= 0
        {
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
                    biWidth: width,
                    biHeight: -height,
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
            if bits.is_null() {
                let _ = DeleteObject(dib.into());
                let _ = DeleteDC(mem_dc);
                let _ = ReleaseDC(None, screen_dc);
                return None;
            }
            let old_obj = SelectObject(mem_dc, dib.into());
            Some(Self {
                target_hwnd,
                width,
                height,
                screen_dc,
                mem_dc,
                dib,
                old_obj,
                bits: bits.cast::<u8>(),
            })
        }
    }

    pub fn capture_into_slice(&mut self, dst: &mut [u8]) -> bool {
        let frame_bytes = (self.width as usize) * (self.height as usize) * 4;
        if dst.len() < frame_bytes || !unsafe { IsWindow(Some(self.target_hwnd)).as_bool() } {
            return false;
        }
        if !call_print_window(self.target_hwnd, self.mem_dc) {
            return false;
        }
        let src = unsafe { std::slice::from_raw_parts(self.bits, frame_bytes) };
        dst[..frame_bytes].copy_from_slice(src);
        for px in dst[..frame_bytes].as_chunks_mut::<4>().0 {
            px[3] = 255;
        }
        true
    }
}

impl Drop for PrintWindowCapturer {
    fn drop(&mut self) {
        unsafe {
            if !self.mem_dc.is_invalid() {
                if !self.old_obj.is_invalid() {
                    let _ = SelectObject(self.mem_dc, self.old_obj);
                }
                if !self.dib.is_invalid() {
                    let _ = DeleteObject(self.dib.into());
                }
                let _ = DeleteDC(self.mem_dc);
            }
            if !self.screen_dc.is_invalid() {
                let _ = ReleaseDC(None, self.screen_dc);
            }
        }
    }
}

// ── DXGI Desktop Duplication + HDR 色调映射桌面录屏采集器 ──────────────────────

pub(crate) struct DxgiHdrRegionCapturer {
    device: ID3D11Device,
    context: ID3D11DeviceContext,
    dupl: IDXGIOutputDuplication,
    output_rect: RECT,
    staging: Option<ID3D11Texture2D>,
    staging_dims: (u32, u32, u32),
    sdr_white_nits: f32,
}

impl DxgiHdrRegionCapturer {
    /// 仅当目标区域所在显示器处于 HDR (`G2084`/`G10`) 模式时激活 `DuplicateOutput1` HDR 色调映射管线。
    pub fn try_new_if_hdr_monitor(left: i32, top: i32, width: i32, height: i32) -> Option<Self> {
        let factory: IDXGIFactory1 = unsafe { CreateDXGIFactory1() }.ok()?;
        let cx = left + width / 2;
        let cy = top + height / 2;
        let mut a_idx = 0u32;
        while let Ok(adapter) = unsafe { factory.EnumAdapters1(a_idx) } {
            a_idx += 1;
            let mut o_idx = 0u32;
            while let Ok(output) = unsafe { adapter.EnumOutputs(o_idx) } {
                o_idx += 1;
                let Ok(out6) = output.cast::<IDXGIOutput6>() else {
                    continue;
                };
                let Ok(desc1) = (unsafe { out6.GetDesc1() }) else {
                    continue;
                };
                if desc1.AttachedToDesktop.as_bool()
                    && cx >= desc1.DesktopCoordinates.left
                    && cx < desc1.DesktopCoordinates.right
                    && cy >= desc1.DesktopCoordinates.top
                    && cy < desc1.DesktopCoordinates.bottom
                {
                    let is_hdr = desc1.ColorSpace == DXGI_COLOR_SPACE_RGB_FULL_G2084_NONE_P2020
                        || desc1.ColorSpace == DXGI_COLOR_SPACE_RGB_FULL_G10_NONE_P709;
                    if !is_hdr {
                        return None;
                    }
                    let (device, context) = create_d3d11_bgra_device()?;
                    let out5: IDXGIOutput5 = output.cast().ok()?;
                    let formats = [
                        DXGI_FORMAT_R16G16B16A16_FLOAT,
                        DXGI_FORMAT_R10G10B10A2_UNORM,
                        DXGI_FORMAT_B8G8R8A8_UNORM,
                    ];
                    let dupl = unsafe { out5.DuplicateOutput1(&device, 0, &formats) }.ok()?;
                    return Some(Self {
                        device,
                        context,
                        dupl,
                        output_rect: desc1.DesktopCoordinates,
                        staging: None,
                        staging_dims: (0, 0, 0),
                        sdr_white_nits: DEFAULT_SDR_WHITE_NITS,
                    });
                }
            }
        }
        None
    }

    pub fn capture_region_into_slice(
        &mut self,
        src_x: i32,
        src_y: i32,
        req_w: u32,
        req_h: u32,
        dst: &mut [u8],
    ) -> bool {
        let frame_bytes = (req_w as usize).saturating_mul(req_h as usize).saturating_mul(4);
        if dst.len() < frame_bytes {
            return false;
        }
        let mut desktop_res: Option<IDXGIResource> = None;
        let mut frame_info = DXGI_OUTDUPL_FRAME_INFO::default();
        let acquired = match unsafe { self.dupl.AcquireNextFrame(16, &mut frame_info, &mut desktop_res) } {
            Ok(()) => true,
            Err(e) if e.code() == DXGI_ERROR_WAIT_TIMEOUT => return false,
            Err(_) => return false,
        };
        if !acquired {
            return false;
        }
        let Some(res) = desktop_res else {
            unsafe { let _ = self.dupl.ReleaseFrame(); };
            return false;
        };
        let Ok(tex) = res.cast::<ID3D11Texture2D>() else {
            unsafe { let _ = self.dupl.ReleaseFrame(); };
            return false;
        };
        let mut desc = D3D11_TEXTURE2D_DESC::default();
        unsafe { tex.GetDesc(&mut desc) };
        if self.staging.is_none()
            || self.staging_dims != (desc.Width, desc.Height, desc.Format.0 as u32)
        {
            let st_desc = D3D11_TEXTURE2D_DESC {
                Width: desc.Width,
                Height: desc.Height,
                MipLevels: 1,
                ArraySize: 1,
                Format: desc.Format,
                SampleDesc: DXGI_SAMPLE_DESC {
                    Count: 1,
                    Quality: 0,
                },
                Usage: D3D11_USAGE_STAGING,
                BindFlags: 0,
                CPUAccessFlags: D3D11_CPU_ACCESS_READ.0 as u32,
                MiscFlags: 0,
            };
            let mut st_opt: Option<ID3D11Texture2D> = None;
            if unsafe { self.device.CreateTexture2D(&st_desc, None, Some(&mut st_opt)) }.is_err() {
                unsafe { let _ = self.dupl.ReleaseFrame(); };
                return false;
            }
            self.staging = st_opt;
            self.staging_dims = (desc.Width, desc.Height, desc.Format.0 as u32);
        }
        let Some(ref st) = self.staging else {
            unsafe { let _ = self.dupl.ReleaseFrame(); };
            return false;
        };
        let (Ok(dst_res), Ok(src_res)) = (st.cast::<ID3D11Resource>(), tex.cast::<ID3D11Resource>())
        else {
            unsafe { let _ = self.dupl.ReleaseFrame(); };
            return false;
        };
        unsafe {
            self.context.CopyResource(&dst_res, &src_res);
            let _ = self.dupl.ReleaseFrame();
        }

        let mut mapped = D3D11_MAPPED_SUBRESOURCE::default();
        if unsafe { self.context.Map(&dst_res, 0, D3D11_MAP_READ, 0, Some(&mut mapped)) }.is_err()
            || mapped.pData.is_null()
        {
            return false;
        }

        let off_x = (src_x - self.output_rect.left).max(0) as u32;
        let off_y = (src_y - self.output_rect.top).max(0) as u32;
        let copy_w = req_w.min(desc.Width.saturating_sub(off_x));
        let copy_h = req_h.min(desc.Height.saturating_sub(off_y));
        let pitch = mapped.RowPitch as usize;
        let dst_stride = (req_w as usize) * 4;

        if desc.Format == DXGI_FORMAT_R16G16B16A16_FLOAT {
            for y in 0..copy_h {
                let sy = (off_y + y) as usize;
                let src_row = unsafe {
                    std::slice::from_raw_parts(
                        (mapped.pData as *const u8)
                            .add(sy * pitch + (off_x as usize) * 8)
                            .cast::<u16>(),
                        (copy_w as usize) * 4,
                    )
                };
                let dst_row = &mut dst[(y as usize) * dst_stride..(y as usize) * dst_stride + (copy_w as usize) * 4];
                HdrToneMap::tone_map_scrgb_fp16_row(src_row, dst_row, self.sdr_white_nits);
            }
        } else if desc.Format == DXGI_FORMAT_R10G10B10A2_UNORM {
            for y in 0..copy_h {
                let sy = (off_y + y) as usize;
                let src_row = unsafe {
                    std::slice::from_raw_parts(
                        (mapped.pData as *const u8)
                            .add(sy * pitch + (off_x as usize) * 4)
                            .cast::<u32>(),
                        copy_w as usize,
                    )
                };
                let dst_row = &mut dst[(y as usize) * dst_stride..(y as usize) * dst_stride + (copy_w as usize) * 4];
                HdrToneMap::tone_map_hdr10_pq10_row(src_row, dst_row, self.sdr_white_nits);
            }
        } else if desc.Format == DXGI_FORMAT_B8G8R8A8_UNORM {
            let row_bytes = (copy_w as usize) * 4;
            for y in 0..copy_h {
                let sy = (off_y + y) as usize;
                let src_row = unsafe {
                    std::slice::from_raw_parts(
                        (mapped.pData as *const u8).add(sy * pitch + (off_x as usize) * 4),
                        row_bytes,
                    )
                };
                let dst_row = &mut dst[(y as usize) * dst_stride..(y as usize) * dst_stride + row_bytes];
                dst_row.copy_from_slice(src_row);
                for px in dst_row.as_chunks_mut::<4>().0 {
                    px[3] = 255;
                }
            }
        }

        unsafe { self.context.Unmap(&dst_res, 0) };
        copy_w > 0 && copy_h > 0
    }
}

/// 决定当前录屏泵应启用的独立窗口或桌面采集后端策略。
pub(crate) fn resolve_pump_window_backend_kind(
    window_capture_mode: bool,
    target_hwnd_raw: usize,
) -> WindowCaptureBackendKind {
    let has_valid_hwnd = target_hwnd_raw != 0 && {
        let h = HWND(target_hwnd_raw as *mut c_void);
        unsafe { IsWindow(Some(h)).as_bool() }
    };
    select_window_capture_backend(
        window_capture_mode,
        has_valid_hwnd,
        is_wgc_window_capture_supported(),
        true,
    )
}

/// 生成 TV-Black (`Y=16` 安全黑底 / BGRA `[16, 16, 16, 255]`) 或复用上一帧占位，确保 UAC/锁屏不断流。
pub(crate) fn fill_secure_desktop_placeholder(
    last_good_frame: &[u8],
    has_last_good: bool,
    dst: &mut [u8],
) -> bool {
    if has_last_good && last_good_frame.len() >= dst.len() {
        dst.copy_from_slice(&last_good_frame[..dst.len()]);
        true
    } else {
        for px in dst.as_chunks_mut::<4>().0 {
            px[0] = 16;
            px[1] = 16;
            px[2] = 16;
            px[3] = 255;
        }
        false
    }
}

#[allow(dead_code)]
pub(crate) fn is_recent_deadline(start: Instant, budget_ms: u64) -> bool {
    start.elapsed() < Duration::from_millis(budget_ms)
}

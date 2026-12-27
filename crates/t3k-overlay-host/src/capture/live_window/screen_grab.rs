//! 多屏物理监视器枚举、Mixed-DPI 缩放解析与 Per-Monitor HDR 冻屏采集管线 (`screen_grab.rs`)。
//!
//! 核心职责：
//! 1. 枚举真实物理显示器 (`EnumDisplayMonitors` + 每屏 `effectiveUiScale` + `rcWork` 工作区)；
//! 2. 探测各输出是否处于 HDR (`IDXGIOutput6::GetDesc1` + `DisplayConfigGetDeviceInfo` 读取真实 SDR 白点)；
//! 3. 对 HDR 输出走 `IDXGIOutput5::DuplicateOutput1` (`R16G16B16A16_FLOAT` / `R10G10B10A2_UNORM` +
//!    Staging 读回 + 首帧超时重试预算) 并调用 `t3k_capture_grab::backend::tone_map_hdr_fp16_surface` / `pq10`；
//! 4. 若在 RDP / WARP / 混合 GPU / 旋转屏 / 受限会话下 DXGI 失败，则平滑回退至
//!    `PerMonitorGdiSlice` (`compose_per_monitor_slices` + `capture_screen_rect_bgra`)，零自拍跳过负坐标死区；
//! 5. 严格遵守 Mixed-DPI 物理像素 1:1 画布与目标屏 HUD `effectiveUiScale` 动态缩放分离契约。

use std::ffi::c_void;
use std::mem::size_of;
use std::sync::OnceLock;

use t3k_capture_grab::backend::{
    HdrDisplayInfo, blit_slice_into_virtual_canvas, compose_per_monitor_slices,
    tone_map_hdr_fp16_surface, tone_map_hdr_pq10_surface,
};
use t3k_graphics::color_pipeline::DEFAULT_SDR_WHITE_NITS;
use t3k_graphics::glass_bar::capture_screen_rect_bgra;
use t3k_graphics::{
    HudAvoidanceEngine, ImageBuf, MonitorWorkArea, PixelFormat, RectF, RectI, SharedGpuContext,
};
use t3k_logging::{t3k_info, t3k_warn};
use t3k_system::RuntimeCapabilitiesHub;
use windows::Win32::Devices::Display::{
    DISPLAYCONFIG_DEVICE_INFO_GET_SDR_WHITE_LEVEL, DISPLAYCONFIG_DEVICE_INFO_GET_SOURCE_NAME,
    DISPLAYCONFIG_MODE_INFO, DISPLAYCONFIG_PATH_INFO, DISPLAYCONFIG_SDR_WHITE_LEVEL,
    DISPLAYCONFIG_SOURCE_DEVICE_NAME, DisplayConfigGetDeviceInfo, GetDisplayConfigBufferSizes,
    QDC_ONLY_ACTIVE_PATHS, QueryDisplayConfig,
};
use windows::Win32::Foundation::{HMODULE, LPARAM, RECT};
use windows::Win32::Graphics::Direct3D::{
    D3D_DRIVER_TYPE, D3D_DRIVER_TYPE_UNKNOWN, D3D_FEATURE_LEVEL, D3D_FEATURE_LEVEL_10_0,
    D3D_FEATURE_LEVEL_10_1, D3D_FEATURE_LEVEL_11_0, D3D_FEATURE_LEVEL_11_1,
};
use windows::Win32::Graphics::Direct3D11::{
    D3D11_CPU_ACCESS_READ, D3D11_CREATE_DEVICE_BGRA_SUPPORT, D3D11_MAP_READ,
    D3D11_MAPPED_SUBRESOURCE, D3D11_SDK_VERSION, D3D11_TEXTURE2D_DESC, D3D11_USAGE_STAGING,
    ID3D11Device, ID3D11DeviceContext, ID3D11Resource, ID3D11Texture2D,
};
use windows::Win32::Graphics::Dxgi::Common::{
    DXGI_COLOR_SPACE_RGB_FULL_G10_NONE_P709, DXGI_COLOR_SPACE_RGB_FULL_G2084_NONE_P2020,
    DXGI_COLOR_SPACE_TYPE, DXGI_FORMAT_B8G8R8A8_UNORM, DXGI_FORMAT_R10G10B10A2_UNORM,
    DXGI_FORMAT_R16G16B16A16_FLOAT, DXGI_MODE_ROTATION_IDENTITY,
    DXGI_MODE_ROTATION_UNSPECIFIED, DXGI_SAMPLE_DESC,
};
use windows::Win32::Graphics::Dxgi::{
    DXGI_ADAPTER_FLAG_SOFTWARE, DXGI_ERROR_NOT_FOUND, DXGI_ERROR_WAIT_TIMEOUT,
    DXGI_OUTDUPL_FRAME_INFO, IDXGIAdapter1, IDXGIFactory1, IDXGIOutput, IDXGIOutput5,
    IDXGIOutput6, IDXGIOutputDuplication, IDXGIResource,
};
use windows::Win32::Graphics::Gdi::{
    EnumDisplayMonitors, GetMonitorInfoW, HDC, HMONITOR, MONITORINFO, MONITORINFOEXW,
};
use windows::Win32::System::LibraryLoader::{GetModuleHandleW, GetProcAddress, LoadLibraryW};
use windows::core::{HRESULT, Interface, PCSTR, PCWSTR};

use crate::native_win::{
    capture_virtual_screen_bgra, compute_effective_ui_scale_for_monitor,
    compute_effective_ui_scale_for_point,
};

const HDR_DUPLICATE_RETRY_BUDGET: usize = 6;
const HDR_DUPLICATE_WAIT_MS: u32 = 24;

/// 物理显示器枚举快照（严格包含每屏全矩形、工作区 `rcWork` 与 `effectiveUiScale`）。
#[derive(Debug, Clone)]
pub struct MonitorTopologySnapshot {
    pub monitor_rects: Vec<RectI>,
    pub monitor_works: Vec<MonitorWorkArea>,
    pub effective_scales: Vec<f32>,
}

/// 冻屏采集结果（物理像素 1:1 BGRA 画布 + HDR 显示器元数据）。
#[derive(Debug, Clone)]
pub struct ScreenFreezeOutput {
    pub canvas: Option<ImageBuf>,
    pub hdr_displays: Vec<HdrDisplayInfo>,
    #[allow(dead_code)]
    pub used_hdr_tone_map: bool,
}

/// 枚举当前全部物理显示器及其独立工作区与 `effectiveUiScale`（完全支持负坐标副屏）。
pub fn enumerate_monitor_topology(fallback_bounds: RectI) -> MonitorTopologySnapshot {
    struct EnumCtx {
        rects: Vec<RectI>,
        works: Vec<MonitorWorkArea>,
        scales: Vec<f32>,
    }

    unsafe extern "system" fn enum_proc(
        hmon: HMONITOR,
        _hdc: HDC,
        rect: *mut RECT,
        lparam: LPARAM,
    ) -> windows::core::BOOL {
        if lparam.0 == 0 {
            return true.into();
        }
        let ctx = unsafe { &mut *(lparam.0 as *mut EnumCtx) };
        let mut info = MONITORINFOEXW::default();
        info.monitorInfo.cbSize = size_of::<MONITORINFOEXW>() as u32;
        let mon_rect = if unsafe { GetMonitorInfoW(hmon, &mut info.monitorInfo as *mut MONITORINFO) }.as_bool() {
            let rm = info.monitorInfo.rcMonitor;
            RectI::new(rm.left, rm.top, rm.right, rm.bottom)
        } else if !rect.is_null() {
            let r = unsafe { *rect };
            RectI::new(r.left, r.top, r.right, r.bottom)
        } else {
            return true.into();
        };
        if !mon_rect.is_valid() {
            return true.into();
        }
        let rw = info.monitorInfo.rcWork;
        let work_rect = if rw.right > rw.left && rw.bottom > rw.top {
            RectF::new(rw.left as f32, rw.top as f32, rw.right as f32, rw.bottom as f32)
        } else {
            mon_rect.to_rect_f()
        };
        let eff_scale = compute_effective_ui_scale_for_monitor(hmon).clamp(0.85, 6.0);
        ctx.rects.push(mon_rect);
        ctx.works.push(MonitorWorkArea::new(work_rect, eff_scale));
        ctx.scales.push(eff_scale);
        true.into()
    }

    let mut ctx = EnumCtx {
        rects: Vec::new(),
        works: Vec::new(),
        scales: Vec::new(),
    };
    unsafe {
        let _ = EnumDisplayMonitors(
            None,
            None,
            Some(enum_proc),
            LPARAM((&mut ctx as *mut EnumCtx) as isize),
        );
    }

    if ctx.rects.is_empty() {
        let s = compute_effective_ui_scale_for_point((
            fallback_bounds.left + fallback_bounds.width() / 2,
            fallback_bounds.top + fallback_bounds.height() / 2,
        ));
        ctx.rects.push(fallback_bounds);
        ctx.works
            .push(MonitorWorkArea::new(fallback_bounds.to_rect_f(), s));
        ctx.scales.push(s);
    }

    MonitorTopologySnapshot {
        monitor_rects: ctx.rects,
        monitor_works: ctx.works,
        effective_scales: ctx.scales,
    }
}

/// 按物理屏幕矩形/锚点解析目标监视器工作区与 Mixed-DPI 缩放倍率（绝不假设主屏 `(0, 0)`）。
pub fn resolve_monitor_work_for_rect(
    anchor: RectF,
    monitors: &[MonitorWorkArea],
    fallback_bounds: RectI,
) -> MonitorWorkArea {
    if let Some(mon) = HudAvoidanceEngine::select_monitor_for_anchor(anchor, monitors) {
        return mon;
    }
    let cx = ((anchor.left + anchor.right) * 0.5).round() as i32;
    let cy = ((anchor.top + anchor.bottom) * 0.5).round() as i32;
    let s = compute_effective_ui_scale_for_point((cx, cy));
    MonitorWorkArea::new(fallback_bounds.to_rect_f(), s)
}

/// 按物理屏幕坐标点解析所在监视器工作区与 `effectiveUiScale`。
pub fn resolve_monitor_work_for_point(
    pt: (i32, i32),
    monitors: &[MonitorWorkArea],
    fallback_bounds: RectI,
) -> MonitorWorkArea {
    let probe = RectF::new(pt.0 as f32, pt.1 as f32, pt.0 as f32 + 1.0, pt.1 as f32 + 1.0);
    resolve_monitor_work_for_rect(probe, monitors, fallback_bounds)
}

#[inline]
fn is_hdr_color_space(cs: DXGI_COLOR_SPACE_TYPE) -> bool {
    cs == DXGI_COLOR_SPACE_RGB_FULL_G2084_NONE_P2020 || cs == DXGI_COLOR_SPACE_RGB_FULL_G10_NONE_P709
}

fn wide_slice_to_string(buf: &[u16]) -> String {
    let len = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
    String::from_utf16_lossy(&buf[..len])
}

/// 通过 `DisplayConfigGetDeviceInfo(DISPLAYCONFIG_DEVICE_INFO_GET_SDR_WHITE_LEVEL)` 查询真实 SDR 白点亮度 (nits)。
fn query_display_sdr_white_nits(device_name: &[u16]) -> f32 {
    if device_name.is_empty() || device_name[0] == 0 {
        return DEFAULT_SDR_WHITE_NITS;
    }
    let mut path_count = 0u32;
    let mut mode_count = 0u32;
    let err = unsafe {
        GetDisplayConfigBufferSizes(QDC_ONLY_ACTIVE_PATHS, &mut path_count, &mut mode_count)
    };
    if err.0 != 0 || path_count == 0 {
        return DEFAULT_SDR_WHITE_NITS;
    }
    let mut paths = vec![DISPLAYCONFIG_PATH_INFO::default(); path_count as usize];
    let mut modes = vec![DISPLAYCONFIG_MODE_INFO::default(); mode_count as usize];
    let q_err = unsafe {
        QueryDisplayConfig(
            QDC_ONLY_ACTIVE_PATHS,
            &mut path_count,
            paths.as_mut_ptr(),
            &mut mode_count,
            modes.as_mut_ptr(),
            None,
        )
    };
    if q_err.0 != 0 {
        return DEFAULT_SDR_WHITE_NITS;
    }

    let target_name = wide_slice_to_string(device_name);
    for path in paths.iter().take(path_count as usize) {
        let mut src_name = DISPLAYCONFIG_SOURCE_DEVICE_NAME::default();
        src_name.header.r#type = DISPLAYCONFIG_DEVICE_INFO_GET_SOURCE_NAME;
        src_name.header.size = size_of::<DISPLAYCONFIG_SOURCE_DEVICE_NAME>() as u32;
        src_name.header.adapterId = path.sourceInfo.adapterId;
        src_name.header.id = path.sourceInfo.id;
        if unsafe { DisplayConfigGetDeviceInfo(&mut src_name.header) } != 0 {
            continue;
        }
        if !wide_slice_to_string(&src_name.viewGdiDeviceName).eq_ignore_ascii_case(&target_name) {
            continue;
        }
        let mut white_level = DISPLAYCONFIG_SDR_WHITE_LEVEL::default();
        white_level.header.r#type = DISPLAYCONFIG_DEVICE_INFO_GET_SDR_WHITE_LEVEL;
        white_level.header.size = size_of::<DISPLAYCONFIG_SDR_WHITE_LEVEL>() as u32;
        white_level.header.adapterId = path.targetInfo.adapterId;
        white_level.header.id = path.targetInfo.id;
        if unsafe { DisplayConfigGetDeviceInfo(&mut white_level.header) } == 0
            && white_level.SDRWhiteLevel > 0
        {
            let nits = 80.0 * (white_level.SDRWhiteLevel as f32 / 1000.0);
            return nits.clamp(80.0, 1000.0);
        }
        break;
    }
    DEFAULT_SDR_WHITE_NITS
}

type FnD3D11CreateDevice = unsafe extern "system" fn(
    *mut c_void,
    D3D_DRIVER_TYPE,
    HMODULE,
    u32,
    *const D3D_FEATURE_LEVEL,
    u32,
    u32,
    *mut *mut c_void,
    *mut D3D_FEATURE_LEVEL,
    *mut *mut c_void,
) -> HRESULT;

fn resolve_d3d11_create_device() -> Option<FnD3D11CreateDevice> {
    static FN_PTR: OnceLock<Option<usize>> = OnceLock::new();
    let addr = (*FN_PTR.get_or_init(|| {
        let dll_w: Vec<u16> = "d3d11.dll\0".encode_utf16().collect();
        let hmod = unsafe {
            GetModuleHandleW(PCWSTR(dll_w.as_ptr()))
                .or_else(|_| LoadLibraryW(PCWSTR(dll_w.as_ptr())))
                .ok()?
        };
        let proc = unsafe { GetProcAddress(hmod, PCSTR(c"D3D11CreateDevice".as_ptr().cast())) }?;
        Some(proc as usize)
    }))?;
    Some(unsafe { std::mem::transmute::<usize, FnD3D11CreateDevice>(addr) })
}

fn create_d3d11_device_for_adapter(
    adapter: &IDXGIAdapter1,
) -> Option<(ID3D11Device, ID3D11DeviceContext)> {
    let create_fn = resolve_d3d11_create_device()?;
    const LEVELS: [D3D_FEATURE_LEVEL; 4] = [
        D3D_FEATURE_LEVEL_11_1,
        D3D_FEATURE_LEVEL_11_0,
        D3D_FEATURE_LEVEL_10_1,
        D3D_FEATURE_LEVEL_10_0,
    ];
    let mut dev_ptr: *mut c_void = std::ptr::null_mut();
    let mut ctx_ptr: *mut c_void = std::ptr::null_mut();
    let mut selected = D3D_FEATURE_LEVEL_11_0;
    let hr = unsafe {
        create_fn(
            adapter.as_raw(),
            D3D_DRIVER_TYPE_UNKNOWN,
            HMODULE::default(),
            D3D11_CREATE_DEVICE_BGRA_SUPPORT.0,
            LEVELS.as_ptr(),
            LEVELS.len() as u32,
            D3D11_SDK_VERSION,
            &mut dev_ptr,
            &mut selected,
            &mut ctx_ptr,
        )
    };
    if hr.is_err() || dev_ptr.is_null() || ctx_ptr.is_null() {
        return None;
    }
    let device = unsafe { ID3D11Device::from_raw(dev_ptr) };
    let context = unsafe { ID3D11DeviceContext::from_raw(ctx_ptr) };
    Some((device, context))
}

struct DuplFrameGuard<'a>(&'a IDXGIOutputDuplication);

impl Drop for DuplFrameGuard<'_> {
    fn drop(&mut self) {
        unsafe {
            let _ = self.0.ReleaseFrame();
        }
    }
}

struct MappedSubresourceGuard<'a> {
    context: &'a ID3D11DeviceContext,
    res: &'a ID3D11Resource,
}

impl Drop for MappedSubresourceGuard<'_> {
    fn drop(&mut self) {
        unsafe {
            self.context.Unmap(self.res, 0);
        }
    }
}

#[inline]
fn validate_dxgi_mapped_layout(
    width: u32,
    height: u32,
    bpp: usize,
    row_pitch: usize,
) -> Option<(usize, usize)> {
    if width == 0 || height == 0 || bpp == 0 {
        return None;
    }
    let row_bytes = (width as usize).checked_mul(bpp)?;
    if row_pitch < row_bytes {
        return None;
    }
    let pixel_count = (width as usize).checked_mul(height as usize)?;
    let _ = pixel_count.checked_mul(bpp)?;
    let _ = row_pitch.checked_mul(height as usize)?;
    Some((row_bytes, pixel_count))
}

fn read_hdr_or_sdr_output_via_duplication1(
    device: &ID3D11Device,
    context: &ID3D11DeviceContext,
    output: &IDXGIOutput,
    sdr_white_nits: f32,
) -> Option<(ImageBuf, bool)> {
    let output5: IDXGIOutput5 = output.cast().ok()?;
    let formats = [
        DXGI_FORMAT_R16G16B16A16_FLOAT,
        DXGI_FORMAT_R10G10B10A2_UNORM,
        DXGI_FORMAT_B8G8R8A8_UNORM,
    ];
    let dupl: IDXGIOutputDuplication =
        unsafe { output5.DuplicateOutput1(device, 0, &formats) }.ok()?;

    let mut desktop_res: Option<IDXGIResource> = None;
    let mut acquired = false;
    for _attempt in 0..HDR_DUPLICATE_RETRY_BUDGET {
        desktop_res = None;
        let mut frame_info = DXGI_OUTDUPL_FRAME_INFO::default();
        match unsafe { dupl.AcquireNextFrame(HDR_DUPLICATE_WAIT_MS, &mut frame_info, &mut desktop_res) } {
            Ok(()) => {
                if frame_info.LastPresentTime == 0 {
                    unsafe {
                        let _ = dupl.ReleaseFrame();
                    }
                    continue;
                }
                acquired = true;
                break;
            }
            Err(e) if e.code() == DXGI_ERROR_WAIT_TIMEOUT => continue,
            Err(_) => return None,
        }
    }
    if !acquired {
        return None;
    }
    let frame_guard = DuplFrameGuard(&dupl);
    let res = desktop_res?;
    let tex: ID3D11Texture2D = res.cast().ok()?;
    let mut desc = D3D11_TEXTURE2D_DESC::default();
    unsafe { tex.GetDesc(&mut desc) };
    if desc.Width == 0 || desc.Height == 0 {
        return None;
    }

    let staging_desc = D3D11_TEXTURE2D_DESC {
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
    let mut staging: Option<ID3D11Texture2D> = None;
    if unsafe { device.CreateTexture2D(&staging_desc, None, Some(&mut staging)) }.is_err() {
        return None;
    }
    let staging = staging?;
    let dst_res: ID3D11Resource = staging.cast().ok()?;
    let src_res: ID3D11Resource = tex.cast().ok()?;
    unsafe {
        context.CopyResource(&dst_res, &src_res);
    }
    drop(frame_guard);

    let mut mapped = D3D11_MAPPED_SUBRESOURCE::default();
    if unsafe { context.Map(&dst_res, 0, D3D11_MAP_READ, 0, Some(&mut mapped)) }.is_err()
        || mapped.pData.is_null()
    {
        return None;
    }
    let _map_guard = MappedSubresourceGuard {
        context,
        res: &dst_res,
    };

    let bpp = if desc.Format == DXGI_FORMAT_R16G16B16A16_FLOAT {
        8
    } else if desc.Format == DXGI_FORMAT_R10G10B10A2_UNORM || desc.Format == DXGI_FORMAT_B8G8R8A8_UNORM {
        4
    } else {
        return None;
    };
    let w = desc.Width;
    let h = desc.Height;
    let pitch = mapped.RowPitch as usize;
    let (row_bytes, pixel_count) = validate_dxgi_mapped_layout(w, h, bpp, pitch)?;

    if desc.Format == DXGI_FORMAT_R16G16B16A16_FLOAT {
        let total_u16s = pixel_count.checked_mul(4)?;
        let mut packed = vec![0u16; total_u16s];
        let row_u16s = (w as usize).checked_mul(4)?;
        for y in 0..h as usize {
            let src_ptr = unsafe { (mapped.pData as *const u8).add(y * pitch) as *const u16 };
            let src_row = unsafe { std::slice::from_raw_parts(src_ptr, row_u16s) };
            packed[y * row_u16s..(y + 1) * row_u16s].copy_from_slice(src_row);
        }
        tone_map_hdr_fp16_surface(&packed, w, h, sdr_white_nits).map(|img| (img, true))
    } else if desc.Format == DXGI_FORMAT_R10G10B10A2_UNORM {
        let mut packed = vec![0u32; pixel_count];
        for y in 0..h as usize {
            let src_ptr = unsafe { (mapped.pData as *const u8).add(y * pitch) as *const u32 };
            let src_row = unsafe { std::slice::from_raw_parts(src_ptr, w as usize) };
            packed[y * (w as usize)..(y + 1) * (w as usize)].copy_from_slice(src_row);
        }
        tone_map_hdr_pq10_surface(&packed, w, h, sdr_white_nits).map(|img| (img, true))
    } else {
        let mut img = ImageBuf::new_zeroed(w, h, PixelFormat::Bgra8Straight)?;
        for y in 0..h as usize {
            let src_ptr = unsafe { (mapped.pData as *const u8).add(y * pitch) };
            let src_row = unsafe { std::slice::from_raw_parts(src_ptr, row_bytes) };
            let drow = img.row_mut(y as u32);
            drow[..row_bytes].copy_from_slice(src_row);
            for px in drow.as_chunks_mut::<4>().0 {
                px[3] = 255;
            }
        }
        Some((img, false))
    }
}

/// 采集多屏虚拟桌面冻屏底图（优先 Per-Monitor HDR `DuplicateOutput1` 色调映射，失败平滑回退 `PerMonitorGdiSlice`）。
pub fn capture_frozen_virtual_desktop(
    virtual_bounds: RectI,
    topology: &MonitorTopologySnapshot,
) -> ScreenFreezeOutput {
    if !virtual_bounds.is_valid() {
        return ScreenFreezeOutput {
            canvas: None,
            hdr_displays: Vec::new(),
            used_hdr_tone_map: false,
        };
    }

    let caps = RuntimeCapabilitiesHub::global().snapshot();
    let mut hdr_displays = Vec::new();
    let mut hdr_slices: Vec<(RectI, ImageBuf)> = Vec::new();
    let mut used_hdr_tone_map = false;

    // 仅在非 RDP / 非软件 WARP 环境下尝试 DXGI 1.6 HDR 探测与 DuplicateOutput1
    if !caps.is_remote_session
        && !caps.is_software_adapter
        && let Ok(bundle) = SharedGpuContext::global().acquire_d2d_device()
        && let Ok(factory1) = bundle.dxgi_factory.cast::<IDXGIFactory1>()
    {
        let mut adapter_idx = 0u32;
        loop {
            let adapter: IDXGIAdapter1 = match unsafe { factory1.EnumAdapters1(adapter_idx) } {
                Ok(a) => a,
                Err(e) if e.code() == DXGI_ERROR_NOT_FOUND => break,
                Err(_) => break,
            };
            adapter_idx += 1;

            if let Ok(ad_desc) = unsafe { adapter.GetDesc1() }
                && (ad_desc.Flags & DXGI_ADAPTER_FLAG_SOFTWARE.0 as u32) != 0
            {
                continue;
            }

            let mut dev_ctx: Option<(ID3D11Device, ID3D11DeviceContext)> = None;
            let mut out_idx = 0u32;
            loop {
                let output: IDXGIOutput = match unsafe { adapter.EnumOutputs(out_idx) } {
                    Ok(o) => o,
                    Err(e) if e.code() == DXGI_ERROR_NOT_FOUND => break,
                    Err(_) => break,
                };
                out_idx += 1;

                let Ok(out_desc) = (unsafe { output.GetDesc() }) else {
                    continue;
                };
                if !out_desc.AttachedToDesktop.as_bool() {
                    continue;
                }
                let mon_rc = RectI::new(
                    out_desc.DesktopCoordinates.left,
                    out_desc.DesktopCoordinates.top,
                    out_desc.DesktopCoordinates.right,
                    out_desc.DesktopCoordinates.bottom,
                );
                if !mon_rc.intersects(virtual_bounds) {
                    continue;
                }

                let Ok(output6) = output.cast::<IDXGIOutput6>() else {
                    continue;
                };
                let Ok(desc1) = (unsafe { output6.GetDesc1() }) else {
                    continue;
                };
                let is_hdr = is_hdr_color_space(desc1.ColorSpace);
                let sdr_white_nits = if is_hdr {
                    query_display_sdr_white_nits(&desc1.DeviceName)
                } else {
                    DEFAULT_SDR_WHITE_NITS
                };
                hdr_displays.push(HdrDisplayInfo {
                    device_name: wide_slice_to_string(&desc1.DeviceName),
                    desktop_rect: mon_rc,
                    sdr_white_nits,
                    is_hdr,
                });

                if !is_hdr {
                    continue;
                }
                if out_desc.Rotation != DXGI_MODE_ROTATION_IDENTITY
                    && out_desc.Rotation != DXGI_MODE_ROTATION_UNSPECIFIED
                {
                    continue;
                }

                if dev_ctx.is_none() {
                    dev_ctx = create_d3d11_device_for_adapter(&adapter);
                }
                if let Some((ref dev, ref ctx)) = dev_ctx
                    && let Some((slice_img, mapped_hdr)) =
                        read_hdr_or_sdr_output_via_duplication1(dev, ctx, &output, sdr_white_nits)
                {
                    if mapped_hdr {
                        used_hdr_tone_map = true;
                    }
                    hdr_slices.push((mon_rc, slice_img));
                }
            }
        }
    }

    if used_hdr_tone_map {
        t3k_info!(
            "CaptureScreenGrab: HDR DuplicateOutput1 tone-mapped {} display(s)",
            hdr_slices.len()
        );
    }

    let composed = compose_per_monitor_slices(virtual_bounds, &topology.monitor_rects, |slice| {
        let slice_rect = RectI::from_xywh(slice.screen_x, slice.screen_y, slice.width, slice.height);
        for (hdr_rc, hdr_img) in &hdr_slices {
            if *hdr_rc == slice_rect
                && hdr_img.width() as i32 == slice.width
                && hdr_img.height() as i32 == slice.height
            {
                return Ok(hdr_img.clone());
            }
        }
        capture_screen_rect_bgra(slice_rect).ok_or_else(|| {
            t3k_capture_grab::backend::CaptureBackendError::BackendFailure(
                "PerMonitorGdiSlice BitBlt failed".to_string(),
            )
        })
    });

    let canvas = match composed {
        Ok((mut img, _)) => {
            for (hdr_rc, hdr_img) in &hdr_slices {
                if hdr_rc.left >= virtual_bounds.left
                    && hdr_rc.top >= virtual_bounds.top
                    && hdr_rc.right <= virtual_bounds.right
                    && hdr_rc.bottom <= virtual_bounds.bottom
                {
                    let _ = blit_slice_into_virtual_canvas(
                        &mut img,
                        hdr_img,
                        hdr_rc.left - virtual_bounds.left,
                        hdr_rc.top - virtual_bounds.top,
                    );
                }
            }
            Some(img)
        }
        Err(err) => {
            t3k_warn!(
                "CaptureScreenGrab: per-monitor slice compose failed ({err}), falling back to virtual BitBlt"
            );
            capture_virtual_screen_bgra(virtual_bounds)
        }
    };

    ScreenFreezeOutput {
        canvas,
        hdr_displays,
        used_hdr_tone_map,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mixed_dpi_topology_selects_monitor_by_overlap_and_negative_coords() {
        let monitors = [
            MonitorWorkArea::new(RectF::new(-1920.0, 0.0, 0.0, 1080.0), 1.0),
            MonitorWorkArea::new(RectF::new(0.0, 0.0, 2560.0, 1440.0), 1.5),
        ];
        let left_mon = resolve_monitor_work_for_point((-800, 500), &monitors, RectI::new(-1920, 0, 2560, 1440));
        assert!((left_mon.dpi_scale - 1.0).abs() < 1e-4);
        assert_eq!(left_mon.bounds.left, -1920.0);

        let right_mon = resolve_monitor_work_for_rect(
            RectF::new(200.0, 100.0, 800.0, 600.0),
            &monitors,
            RectI::new(-1920, 0, 2560, 1440),
        );
        assert!((right_mon.dpi_scale - 1.5).abs() < 1e-4);
        assert_eq!(right_mon.bounds.right, 2560.0);
    }

    #[test]
    fn dxgi_mapped_layout_guards_pitch_and_overflow() {
        assert_eq!(validate_dxgi_mapped_layout(1920, 1080, 8, 1920 * 8), Some((1920 * 8, 1920 * 1080)));
        assert_eq!(validate_dxgi_mapped_layout(1920, 1080, 8, 1920 * 8 - 1), None);
        assert_eq!(validate_dxgi_mapped_layout(0, 1080, 4, 4096), None);
        assert_eq!(validate_dxgi_mapped_layout(u32::MAX, u32::MAX, 8, usize::MAX), None);
    }
}

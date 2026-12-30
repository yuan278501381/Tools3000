//! 零冷启动预载动态系统 DLL 解析器 (`mfplat.dll` / `mfreadwrite.dll` / `d3d11.dll` / `dxgi.dll`)
//! 与 `MFT_ENUM_FLAG_HARDWARE` 真实硬件编码器探针。

use std::ffi::{CStr, c_void};
use std::sync::OnceLock;

use windows::Win32::Foundation::{HMODULE, RPC_E_CHANGED_MODE, S_FALSE, S_OK};
use windows::Win32::Graphics::Direct3D::{
    D3D_DRIVER_TYPE, D3D_DRIVER_TYPE_UNKNOWN, D3D_FEATURE_LEVEL, D3D_FEATURE_LEVEL_11_0,
    D3D_FEATURE_LEVEL_11_1,
};
use windows::Win32::Graphics::Direct3D11::{
    D3D11_CREATE_DEVICE_BGRA_SUPPORT, D3D11_CREATE_DEVICE_VIDEO_SUPPORT, D3D11_SDK_VERSION,
    ID3D11Device, ID3D11DeviceContext, ID3D11Multithread,
};
use windows::Win32::Graphics::Dxgi::{
    DXGI_ADAPTER_DESC1, DXGI_ADAPTER_FLAG_SOFTWARE, IDXGIAdapter1, IDXGIFactory1,
};
use windows::Win32::Media::MediaFoundation::{
    IMFActivate, IMFAttributes, MF_FILE_ACCESSMODE, MF_FILE_FLAGS, MF_FILE_OPENMODE,
    MFMediaType_Video, MFT_CATEGORY_VIDEO_ENCODER, MFT_ENUM_FLAG_HARDWARE,
    MFT_ENUM_FLAG_SORTANDFILTER, MFT_ENUM_HARDWARE_URL_Attribute, MFT_FRIENDLY_NAME_Attribute,
    MFT_REGISTER_TYPE_INFO, MFVideoFormat_H264, MFVideoFormat_HEVC,
};
use windows::Win32::System::Com::{
    COINIT_MULTITHREADED, CoInitializeEx, CoTaskMemFree, CoUninitialize,
};
use windows::Win32::System::LibraryLoader::{
    GetModuleHandleW, GetProcAddress, LOAD_LIBRARY_SEARCH_SYSTEM32, LoadLibraryExW, LoadLibraryW,
};
use windows::core::{BOOL, GUID, HRESULT, Interface, PCSTR, PCWSTR, PWSTR};

use crate::constants::{MF_STARTUP_FULL, MF_STARTUP_LITE, MF_VERSION_WIN7_PLUS};
use crate::encoder_policy::GpuVendor;

use super::{MfHardwareEncoderProbeResult, is_microsoft_software_video_mft_name};

pub(crate) type FnMfStartup = unsafe extern "system" fn(u32, u32) -> HRESULT;
pub(crate) type FnMfShutdown = unsafe extern "system" fn() -> HRESULT;
pub(crate) type FnMftEnumEx = unsafe extern "system" fn(
    GUID,
    u32,
    *const MFT_REGISTER_TYPE_INFO,
    *const MFT_REGISTER_TYPE_INFO,
    *mut *mut *mut c_void,
    *mut u32,
) -> HRESULT;
pub(crate) type FnMfCreateAttributes = unsafe extern "system" fn(*mut *mut c_void, u32) -> HRESULT;
pub(crate) type FnMfCreateMediaType = unsafe extern "system" fn(*mut *mut c_void) -> HRESULT;
pub(crate) type FnMfCreateSample = unsafe extern "system" fn(*mut *mut c_void) -> HRESULT;
pub(crate) type FnMfCreateMemoryBuffer =
    unsafe extern "system" fn(u32, *mut *mut c_void) -> HRESULT;
pub(crate) type FnMfCreateDxgiSurfaceBuffer =
    unsafe extern "system" fn(*const GUID, *mut c_void, u32, BOOL, *mut *mut c_void) -> HRESULT;
pub(crate) type FnMfCreateDxgiDeviceManager =
    unsafe extern "system" fn(*mut u32, *mut *mut c_void) -> HRESULT;
pub(crate) type FnMfCreateFile = unsafe extern "system" fn(
    MF_FILE_ACCESSMODE,
    MF_FILE_OPENMODE,
    MF_FILE_FLAGS,
    PCWSTR,
    *mut *mut c_void,
) -> HRESULT;
pub(crate) type FnMfCreateSinkWriterFromUrl = unsafe extern "system" fn(
    PCWSTR,
    *mut c_void,
    *mut c_void,
    *mut *mut c_void,
) -> HRESULT;
pub(crate) type FnCreateDxgiFactory1 =
    unsafe extern "system" fn(*const GUID, *mut *mut c_void) -> HRESULT;
pub(crate) type FnD3d11CreateDevice = unsafe extern "system" fn(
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

pub(crate) struct MfAndD3dDynamicApi {
    pub(crate) loaded: bool,
    pub(crate) mf_startup: Option<FnMfStartup>,
    pub(crate) mf_shutdown: Option<FnMfShutdown>,
    pub(crate) mft_enum_ex: Option<FnMftEnumEx>,
    pub(crate) mf_create_attributes: Option<FnMfCreateAttributes>,
    pub(crate) mf_create_media_type: Option<FnMfCreateMediaType>,
    pub(crate) mf_create_sample: Option<FnMfCreateSample>,
    pub(crate) mf_create_memory_buffer: Option<FnMfCreateMemoryBuffer>,
    pub(crate) mf_create_dxgi_surface_buffer: Option<FnMfCreateDxgiSurfaceBuffer>,
    pub(crate) mf_create_dxgi_device_manager: Option<FnMfCreateDxgiDeviceManager>,
    pub(crate) mf_create_file: Option<FnMfCreateFile>,
    pub(crate) mf_create_sink_writer_from_url: Option<FnMfCreateSinkWriterFromUrl>,
    pub(crate) create_dxgi_factory1: Option<FnCreateDxgiFactory1>,
    pub(crate) d3d11_create_device: Option<FnD3d11CreateDevice>,
}

// SAFETY: 全部成员为只读系统 DLL 导出函数指针，随进程常驻，线程安全共享。
unsafe impl Send for MfAndD3dDynamicApi {}
unsafe impl Sync for MfAndD3dDynamicApi {}

fn load_system32_dll(name: &str) -> Option<HMODULE> {
    let wide: Vec<u16> = name.encode_utf16().chain(std::iter::once(0)).collect();
    // SAFETY: wide 为合法以 NUL 结尾的 UTF-16 系统 DLL 名。
    if let Ok(existing) = unsafe { GetModuleHandleW(PCWSTR(wide.as_ptr())) } {
        return Some(existing);
    }
    // SAFETY: 优先 LOAD_LIBRARY_SEARCH_SYSTEM32 防止 DLL 劫持，缺失返回 Err 无损降级。
    unsafe { LoadLibraryExW(PCWSTR(wide.as_ptr()), None, LOAD_LIBRARY_SEARCH_SYSTEM32) }
        .or_else(|_| unsafe { LoadLibraryW(PCWSTR(wide.as_ptr())) })
        .ok()
}

unsafe fn resolve_proc<T>(module: HMODULE, sym: &CStr) -> Option<T> {
    // SAFETY: 调用方保证 module 有效且 T 与对应系统函数指针 ABI 一致。
    let p = unsafe { GetProcAddress(module, PCSTR(sym.as_ptr().cast())) }?;
    Some(unsafe { std::mem::transmute_copy(&p) })
}

impl MfAndD3dDynamicApi {
    pub(crate) fn get() -> &'static Self {
        static INSTANCE: OnceLock<MfAndD3dDynamicApi> = OnceLock::new();
        INSTANCE.get_or_init(|| {
            let mfplat = load_system32_dll("mfplat.dll");
            let mfreadwrite = load_system32_dll("mfreadwrite.dll");
            let dxgi = load_system32_dll("dxgi.dll");
            let d3d11 = load_system32_dll("d3d11.dll");

            // SAFETY: 按微软官方文档签名动态解析系统 DLL 导出表。
            let mf_startup = mfplat.and_then(|m| unsafe { resolve_proc(m, c"MFStartup") });
            let mf_shutdown = mfplat.and_then(|m| unsafe { resolve_proc(m, c"MFShutdown") });
            let mft_enum_ex = mfplat.and_then(|m| unsafe { resolve_proc(m, c"MFTEnumEx") });
            let mf_create_attributes =
                mfplat.and_then(|m| unsafe { resolve_proc(m, c"MFCreateAttributes") });
            let mf_create_media_type =
                mfplat.and_then(|m| unsafe { resolve_proc(m, c"MFCreateMediaType") });
            let mf_create_sample =
                mfplat.and_then(|m| unsafe { resolve_proc(m, c"MFCreateSample") });
            let mf_create_memory_buffer =
                mfplat.and_then(|m| unsafe { resolve_proc(m, c"MFCreateMemoryBuffer") });
            let mf_create_dxgi_surface_buffer =
                mfplat.and_then(|m| unsafe { resolve_proc(m, c"MFCreateDXGISurfaceBuffer") });
            let mf_create_dxgi_device_manager =
                mfplat.and_then(|m| unsafe { resolve_proc(m, c"MFCreateDXGIDeviceManager") });
            let mf_create_file = mfplat.and_then(|m| unsafe { resolve_proc(m, c"MFCreateFile") });
            let mf_create_sink_writer_from_url = mfreadwrite
                .and_then(|m| unsafe { resolve_proc(m, c"MFCreateSinkWriterFromURL") });
            let create_dxgi_factory1 =
                dxgi.and_then(|m| unsafe { resolve_proc(m, c"CreateDXGIFactory1") });
            let d3d11_create_device =
                d3d11.and_then(|m| unsafe { resolve_proc(m, c"D3D11CreateDevice") });

            let loaded = mf_startup.is_some()
                && mf_shutdown.is_some()
                && mft_enum_ex.is_some()
                && mf_create_attributes.is_some()
                && mf_create_media_type.is_some()
                && mf_create_sample.is_some()
                && mf_create_memory_buffer.is_some()
                && mf_create_dxgi_surface_buffer.is_some()
                && mf_create_dxgi_device_manager.is_some()
                && mf_create_file.is_some()
                && mf_create_sink_writer_from_url.is_some();

            Self {
                loaded,
                mf_startup,
                mf_shutdown,
                mft_enum_ex,
                mf_create_attributes,
                mf_create_media_type,
                mf_create_sample,
                mf_create_memory_buffer,
                mf_create_dxgi_surface_buffer,
                mf_create_dxgi_device_manager,
                mf_create_file,
                mf_create_sink_writer_from_url,
                create_dxgi_factory1,
                d3d11_create_device,
            }
        })
    }
}

pub(crate) struct ScopedComAndMfSession {
    com_owned: bool,
    mf_owned: bool,
}

impl ScopedComAndMfSession {
    pub(crate) fn start() -> Result<Self, String> {
        let api = MfAndD3dDynamicApi::get();
        if !api.loaded {
            return Err("mf_runtime_dll_unavailable".to_string());
        }
        // SAFETY: 线程局部初始化 COM（若调用方已在 STA 初始化则返回 RPC_E_CHANGED_MODE，兼容放行）。
        let hr_com = unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) };
        let com_owned = if hr_com == S_OK || hr_com == S_FALSE {
            true
        } else if hr_com == RPC_E_CHANGED_MODE {
            false
        } else {
            return Err(format!("co_initialize_failed:0x{:08X}", hr_com.0 as u32));
        };

        let startup = api.mf_startup.ok_or("mf_startup_missing")?;
        // SAFETY: 按微软文档依次尝试 MFSTARTUP_LITE / MFSTARTUP_FULL。
        let mut hr_mf = unsafe { startup(MF_VERSION_WIN7_PLUS, MF_STARTUP_LITE) };
        if hr_mf.is_err() {
            hr_mf = unsafe { startup(MF_VERSION_WIN7_PLUS, MF_STARTUP_FULL) };
        }
        if hr_mf.is_err() {
            if com_owned {
                // SAFETY: 仅平衡本次成功调用的 CoInitializeEx。
                unsafe { CoUninitialize() };
            }
            return Err(format!("mf_startup_failed:0x{:08X}", hr_mf.0 as u32));
        }

        Ok(Self {
            com_owned,
            mf_owned: true,
        })
    }
}

impl Drop for ScopedComAndMfSession {
    fn drop(&mut self) {
        if self.mf_owned {
            if let Some(shutdown) = MfAndD3dDynamicApi::get().mf_shutdown {
                // SAFETY: 严格与成功 MFStartup 配对调用。
                unsafe {
                    let _ = shutdown();
                }
            }
            self.mf_owned = false;
        }
        if self.com_owned {
            // SAFETY: 严格与成功 CoInitializeEx 配对调用。
            unsafe { CoUninitialize() };
            self.com_owned = false;
        }
    }
}

pub(crate) fn read_mf_allocated_string(attrs: &IMFAttributes, key: &GUID) -> String {
    let mut raw = PWSTR::null();
    let mut len: u32 = 0;
    // SAFETY: COM GetAllocatedString 分配的缓冲随后立刻由 CoTaskMemFree 释放。
    let ok = unsafe { attrs.GetAllocatedString(key, &mut raw, &mut len) }.is_ok();
    if !ok || raw.0.is_null() {
        return String::new();
    }
    // SAFETY: GetAllocatedString 保证 raw 指向至少 len 个 UTF-16 码元。
    let slice = unsafe { std::slice::from_raw_parts(raw.0, len as usize) };
    let text = String::from_utf16_lossy(slice);
    // SAFETY: 由 COM 任务分配器分配的缓冲区。
    unsafe { CoTaskMemFree(Some(raw.0.cast())) };
    text
}

pub(crate) fn pick_primary_hardware_adapter(
    api: &MfAndD3dDynamicApi,
) -> Result<(IDXGIAdapter1, u32, u32, String), String> {
    let create_factory = api
        .create_dxgi_factory1
        .ok_or_else(|| "dxgi_dll_unavailable".to_string())?;
    let mut raw_factory: *mut c_void = std::ptr::null_mut();
    // SAFETY: 动态调用 CreateDXGIFactory1。
    let hr = unsafe { create_factory(&IDXGIFactory1::IID, &mut raw_factory) };
    if hr.is_err() || raw_factory.is_null() {
        return Err(format!("dxgi_factory_failed:0x{:08X}", hr.0 as u32));
    }
    // SAFETY: CreateDXGIFactory1 成功返回已 AddRef 的 COM 指针。
    let factory: IDXGIFactory1 = unsafe { IDXGIFactory1::from_raw(raw_factory) };

    let mut best: Option<(IDXGIAdapter1, u32, u32, String, usize, bool)> = None;
    for idx in 0..32u32 {
        // SAFETY: 有效 factory 枚举适配器。
        let Ok(cand) = (unsafe { factory.EnumAdapters1(idx) }) else {
            break;
        };
        // SAFETY: 有效 adapter 读取描述符。
        let Ok(desc): Result<DXGI_ADAPTER_DESC1, _> = (unsafe { cand.GetDesc1() }) else {
            continue;
        };
        let is_sw = (desc.Flags & (DXGI_ADAPTER_FLAG_SOFTWARE.0 as u32)) != 0
            || desc.VendorId == 0x1414;
        if is_sw || desc.VendorId == 0 {
            continue;
        }
        let vendor = GpuVendor::from_vendor_id(desc.VendorId);
        let is_discrete = matches!(vendor, GpuVendor::Nvidia | GpuVendor::Amd)
            && desc.DedicatedVideoMemory >= 256 * 1024 * 1024;
        let replace = match &best {
            None => true,
            Some((_, _, _, _, best_vram, best_disc)) => {
                (is_discrete && !*best_disc)
                    || (is_discrete == *best_disc && desc.DedicatedVideoMemory > *best_vram)
            }
        };
        if replace {
            let name_len = desc
                .Description
                .iter()
                .position(|&c| c == 0)
                .unwrap_or(desc.Description.len());
            let name = String::from_utf16_lossy(&desc.Description[..name_len]);
            best = Some((
                cand,
                desc.VendorId,
                desc.DeviceId,
                name,
                desc.DedicatedVideoMemory,
                is_discrete,
            ));
        }
    }

    best.map(|(a, vid, did, name, _, _)| (a, vid, did, name))
        .ok_or_else(|| "no_hardware_dxgi_adapter".to_string())
}

pub(crate) fn try_create_d3d11_device_for_adapter(
    api: &MfAndD3dDynamicApi,
    adapter: &IDXGIAdapter1,
) -> Result<(ID3D11Device, ID3D11DeviceContext, u32), String> {
    let create_dev = api
        .d3d11_create_device
        .ok_or_else(|| "d3d11_dll_unavailable".to_string())?;
    let levels = [D3D_FEATURE_LEVEL_11_1, D3D_FEATURE_LEVEL_11_0];
    let flags_video =
        D3D11_CREATE_DEVICE_BGRA_SUPPORT.0 | D3D11_CREATE_DEVICE_VIDEO_SUPPORT.0;
    let mut raw_dev: *mut c_void = std::ptr::null_mut();
    let mut raw_ctx: *mut c_void = std::ptr::null_mut();
    let mut chosen = D3D_FEATURE_LEVEL(0);

    // SAFETY: 动态调用 D3D11CreateDevice，优先启用 VIDEO_SUPPORT 以支持 GPU VideoProcessor。
    let mut hr = unsafe {
        create_dev(
            adapter.as_raw(),
            D3D_DRIVER_TYPE_UNKNOWN,
            HMODULE::default(),
            flags_video,
            levels.as_ptr(),
            levels.len() as u32,
            D3D11_SDK_VERSION,
            &mut raw_dev,
            &mut chosen,
            &mut raw_ctx,
        )
    };
    if hr.is_err() {
        raw_dev = std::ptr::null_mut();
        raw_ctx = std::ptr::null_mut();
        hr = unsafe {
            create_dev(
                adapter.as_raw(),
                D3D_DRIVER_TYPE_UNKNOWN,
                HMODULE::default(),
                D3D11_CREATE_DEVICE_BGRA_SUPPORT.0,
                levels.as_ptr(),
                levels.len() as u32,
                D3D11_SDK_VERSION,
                &mut raw_dev,
                &mut chosen,
                &mut raw_ctx,
            )
        };
    }
    if hr.is_err() || raw_dev.is_null() || raw_ctx.is_null() {
        return Err(format!("d3d11_create_device_failed:0x{:08X}", hr.0 as u32));
    }

    // SAFETY: D3D11CreateDevice 成功返回的已 AddRef 接口指针。
    let device: ID3D11Device = unsafe { ID3D11Device::from_raw(raw_dev) };
    let context: ID3D11DeviceContext = unsafe { ID3D11DeviceContext::from_raw(raw_ctx) };
    if let Ok(mt) = device.cast::<ID3D11Multithread>() {
        // SAFETY: 开启多线程保护以兼容异步硬件 MFT。
        unsafe {
            let _ = mt.SetMultithreadProtected(true);
        }
    }
    Ok((device, context, chosen.0 as u32))
}

fn enumerate_hardware_mft_names_for_subtype(
    api: &MfAndD3dDynamicApi,
    subtype: GUID,
) -> Vec<String> {
    let mut names = Vec::new();
    let Some(enum_fn) = api.mft_enum_ex else {
        return names;
    };
    let out_type = MFT_REGISTER_TYPE_INFO {
        guidMajorType: MFMediaType_Video,
        guidSubtype: subtype,
    };
    let mut raw_activates: *mut *mut c_void = std::ptr::null_mut();
    let mut count: u32 = 0;

    // SAFETY: 前置 MFT_ENUM_FLAG_HARDWARE 显式枚举真实硬件视频编码 MFT。
    let hr = unsafe {
        enum_fn(
            MFT_CATEGORY_VIDEO_ENCODER,
            (MFT_ENUM_FLAG_HARDWARE.0 | MFT_ENUM_FLAG_SORTANDFILTER.0) as u32,
            std::ptr::null(),
            &out_type,
            &mut raw_activates,
            &mut count,
        )
    };
    if hr.is_err() || raw_activates.is_null() || count == 0 {
        if !raw_activates.is_null() {
            // SAFETY: 由 MFTEnumEx 分配的数组。
            unsafe { CoTaskMemFree(Some(raw_activates.cast())) };
        }
        return names;
    }

    // SAFETY: raw_activates 包含 count 个 IMFActivate 指针，逐一接管释放。
    let ptrs = unsafe { std::slice::from_raw_parts(raw_activates, count as usize) };
    for &p in ptrs {
        if p.is_null() {
            continue;
        }
        // SAFETY: 接管 MFTEnumEx 提供的 IMFActivate 引用并在迭代结束自动 Release。
        let act: IMFActivate = unsafe { IMFActivate::from_raw(p) };
        if let Ok(attrs) = act.cast::<IMFAttributes>() {
            let friendly = read_mf_allocated_string(&attrs, &MFT_FRIENDLY_NAME_Attribute);
            let hw_url = read_mf_allocated_string(&attrs, &MFT_ENUM_HARDWARE_URL_Attribute);
            if !is_microsoft_software_video_mft_name(&friendly)
                && (!hw_url.is_empty() || !friendly.is_empty())
            {
                let label = if !friendly.is_empty() {
                    friendly
                } else {
                    hw_url
                };
                if !names.contains(&label) {
                    names.push(label);
                }
            }
        }
    }
    // SAFETY: 释放 MFTEnumEx 分配的指针数组本身。
    unsafe { CoTaskMemFree(Some(raw_activates.cast())) };
    names
}

/// 探测本机真实可用的 D3D11 设备与 `MFT_ENUM_FLAG_HARDWARE` 硬件视频编码 MFT（动态加载，N/KN 精简版零崩溃）。
pub fn probe_mf_d3d11_hardware_encoders() -> MfHardwareEncoderProbeResult {
    let mut res = MfHardwareEncoderProbeResult::default();
    let api = MfAndD3dDynamicApi::get();
    if !api.loaded {
        res.detail_error = "mf_runtime_dll_unavailable".to_string();
        return res;
    }
    res.mf_runtime_available = true;

    let _session = match ScopedComAndMfSession::start() {
        Ok(s) => s,
        Err(e) => {
            res.detail_error = e;
            return res;
        }
    };

    match pick_primary_hardware_adapter(api) {
        Ok((adapter, vid, did, name)) => {
            res.adapter_vendor_id = vid;
            res.adapter_device_id = did;
            res.adapter_name = name;
            match try_create_d3d11_device_for_adapter(api, &adapter) {
                Ok((_, _, fl)) => {
                    res.d3d11_available = true;
                    res.d3d11_feature_level = fl;
                }
                Err(e) => {
                    res.detail_error = e;
                }
            }
        }
        Err(e) => {
            res.detail_error = e;
        }
    }

    res.h264_mft_names = enumerate_hardware_mft_names_for_subtype(api, MFVideoFormat_H264);
    res.hevc_mft_names = enumerate_hardware_mft_names_for_subtype(api, MFVideoFormat_HEVC);
    res.h264_hardware_mft_available = !res.h264_mft_names.is_empty();
    res.hevc_hardware_mft_available = !res.hevc_mft_names.is_empty();
    res
}

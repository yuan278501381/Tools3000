//! 演播室媒体解码、音频 PCM 提取与缩略图异步管线。
//!
//! 工程约束：
//! - 严禁静态链接 `mfplat.dll` / `mfreadwrite.dll`，统一通过 `LoadLibraryExW(..., LOAD_LIBRARY_SEARCH_SYSTEM32)` + `GetProcAddress` 动态加载；
//! - 严禁使用 `CreateThread`，后台缩略图与音频提取统一使用 `std::thread::Builder` 并由 `generation_token` 防呆滞回写；
//! - `#556` 极扁与异常尺寸安全钳位统一委托 `t3k_capture_record::compute_safe_preview_canvas_size`。

use std::ffi::c_void;
use std::path::Path;
use std::ptr::{null, null_mut};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use std::thread::JoinHandle;

use t3k_capture_record::constants::STUDIO_PREVIEW_FAST_MAX_LONG_EDGE_PX;
use t3k_capture_record::{
    PcmStreamBuffer, StudioPreviewCanvasDimensions, compute_safe_preview_canvas_size,
    safe_clamp_f32, safe_clamp_f64,
};
use windows::Win32::Foundation::{HMODULE, HWND, LPARAM, WPARAM};
use windows::Win32::Graphics::Imaging::{
    CLSID_WICImagingFactory, GUID_WICPixelFormat32bppBGRA, IWICBitmapSource, IWICImagingFactory,
    WICBitmapDitherTypeNone, WICBitmapPaletteTypeCustom, WICDecodeMetadataCacheOnLoad,
};
use windows::Win32::System::Com::{
    CLSCTX_INPROC_SERVER, COINIT_APARTMENTTHREADED, COINIT_MULTITHREADED, CoCreateInstance,
    CoInitializeEx, CoUninitialize,
};
use windows::Win32::System::LibraryLoader::{
    GetModuleHandleW, GetProcAddress, LOAD_LIBRARY_SEARCH_SYSTEM32, LoadLibraryExW,
};
use windows::Win32::UI::WindowsAndMessaging::PostMessageW;
use windows::core::{GUID, HRESULT, Interface, PCSTR, PCWSTR};

use super::{WM_STUDIO_WORKER_EVENT, WorkerWakeEvent};

const MF_VERSION: u32 = 0x0002_0070;
const MFSTARTUP_LITE: u32 = 0x1;
const MF_SOURCE_READER_FIRST_VIDEO_STREAM: u32 = 0xFFFF_FFFC;
const MF_SOURCE_READER_FIRST_AUDIO_STREAM: u32 = 0xFFFF_FFFD;
const MF_SOURCE_READER_MEDIASOURCE: u32 = 0xFFFF_FFFF;
const MF_SOURCE_READERF_ENDOFSTREAM: u32 = 0x0000_0002;
const MF_SOURCE_READERF_CURRENTMEDIATYPECHANGED: u32 = 0x0000_0020;

const VT_I8: u16 = 20;

/// 限制单次会话 PCM 缓冲峰值（约 64 MB，防超长录屏内存失控）。
const MAX_PCM_F32_SAMPLES: usize = 16 * 1024 * 1024;
/// 时间轴胶片缩略图数量（24 帧高清画廊）与雕刻声学山峦波形桶数量（4096 精度）。
pub(crate) const FILMSTRIP_THUMB_COUNT: usize = 24;
pub(crate) const WAVEFORM_BUCKET_COUNT: usize = 4096;

const MF_SOURCE_READER_ENABLE_VIDEO_PROCESSING: GUID = GUID::from_values(
    0xfb394f3d,
    0xccf1,
    0x42ee,
    [0xbb, 0xb3, 0xf9, 0xb8, 0x45, 0xd5, 0x68, 0x1d],
);
const MF_MT_MAJOR_TYPE: GUID = GUID::from_values(
    0x48eba18e,
    0xf8c9,
    0x4687,
    [0xbf, 0x11, 0x0a, 0x74, 0xc9, 0xf9, 0x6a, 0x8f],
);
const MF_MT_SUBTYPE: GUID = GUID::from_values(
    0xf7e34c9a,
    0x42e8,
    0x4714,
    [0xb7, 0x4b, 0xcb, 0x29, 0xd7, 0x2c, 0x35, 0xe5],
);
const MF_MT_FRAME_SIZE: GUID = GUID::from_values(
    0x1652c33d,
    0xd6b2,
    0x4012,
    [0xb8, 0x34, 0x72, 0x03, 0x08, 0x49, 0xa3, 0x7d],
);
const MF_MT_DEFAULT_STRIDE: GUID = GUID::from_values(
    0x644b4e48,
    0x1e02,
    0x4516,
    [0xb0, 0xeb, 0xc0, 0x1c, 0xa9, 0xd4, 0x9a, 0xc6],
);
const MF_MT_AUDIO_NUM_CHANNELS: GUID = GUID::from_values(
    0x37e48bf5,
    0x645e,
    0x4c5b,
    [0x89, 0xde, 0xad, 0xa9, 0xe2, 0x9b, 0x69, 0x6a],
);
const MF_MT_AUDIO_SAMPLES_PER_SECOND: GUID = GUID::from_values(
    0x5faeeae7,
    0x0290,
    0x4c31,
    [0x9e, 0x8a, 0xc5, 0x34, 0xf6, 0x8d, 0x9d, 0xba],
);
const MF_PD_DURATION: GUID = GUID::from_values(
    0x6c990d33,
    0xbb8e,
    0x477a,
    [0x85, 0x98, 0x0d, 0x5d, 0x96, 0xfc, 0xd8, 0x8a],
);

const MF_MEDIA_TYPE_VIDEO: GUID = GUID::from_values(
    0x73646976,
    0x0000,
    0x0010,
    [0x80, 0x00, 0x00, 0xaa, 0x00, 0x38, 0x9b, 0x71],
);
const MF_MEDIA_TYPE_AUDIO: GUID = GUID::from_values(
    0x73647561,
    0x0000,
    0x0010,
    [0x80, 0x00, 0x00, 0xaa, 0x00, 0x38, 0x9b, 0x71],
);
const MF_VIDEO_FORMAT_RGB32: GUID = GUID::from_values(
    22,
    0x0000,
    0x0010,
    [0x80, 0x00, 0x00, 0xaa, 0x00, 0x38, 0x9b, 0x71],
);
const MF_AUDIO_FORMAT_FLOAT: GUID = GUID::from_values(
    3,
    0x0000,
    0x0010,
    [0x80, 0x00, 0x00, 0xaa, 0x00, 0x38, 0x9b, 0x71],
);
const MF_AUDIO_FORMAT_PCM: GUID = GUID::from_values(
    1,
    0x0000,
    0x0010,
    [0x80, 0x00, 0x00, 0xaa, 0x00, 0x38, 0x9b, 0x71],
);
const IID_IMF2D_BUFFER: GUID = GUID::from_values(
    0x7DC9D5F9,
    0x9ED9,
    0x44EC,
    [0x9B, 0xBF, 0x06, 0x00, 0xBB, 0x58, 0x9F, 0xBB],
);
const GUID_NULL: GUID = GUID::zeroed();

#[repr(C)]
struct RawPropVariantI64 {
    vt: u16,
    reserved1: u16,
    reserved2: u16,
    reserved3: u16,
    hval: i64,
    pad: u64,
}

impl RawPropVariantI64 {
    fn from_i64(val: i64) -> Self {
        Self {
            vt: VT_I8,
            reserved1: 0,
            reserved2: 0,
            reserved3: 0,
            hval: val,
            pad: 0,
        }
    }

    fn empty() -> Self {
        Self {
            vt: 0,
            reserved1: 0,
            reserved2: 0,
            reserved3: 0,
            hval: 0,
            pad: 0,
        }
    }
}

/// 轻量化非空 COM 指针 RAII 封装，脱离 `windows` feature 对 `Win32_Media_MediaFoundation` 的编译依赖。
///
/// 内部使用 `NonNull<c_void>` 从类型系统根除空指针解引用风险。
struct ComRawPtr(std::ptr::NonNull<c_void>);

unsafe impl Send for ComRawPtr {}

impl ComRawPtr {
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

    unsafe fn release_raw(ptr: std::ptr::NonNull<c_void>) {
        unsafe {
            let raw = ptr.as_ptr();
            let vtbl = *(raw as *const *const *const c_void);
            if !vtbl.is_null() {
                let f: unsafe extern "system" fn(*mut c_void) -> u32 =
                    std::mem::transmute(*vtbl.add(2));
                let _ = f(raw);
            }
        }
    }

    unsafe fn query_interface(&self, iid: &GUID) -> Option<ComRawPtr> {
        unsafe {
            let vtbl = self.vtbl();
            if vtbl.is_null() {
                return None;
            }
            let f: unsafe extern "system" fn(*mut c_void, *const GUID, *mut *mut c_void) -> HRESULT =
                std::mem::transmute(*vtbl.add(0));
            let mut out: *mut c_void = null_mut();
            if f(self.as_ptr(), iid, &mut out).is_ok() {
                ComRawPtr::from_raw(out)
            } else {
                None
            }
        }
    }
}

impl std::fmt::Debug for ComRawPtr {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "ComRawPtr({:?})", self.0)
    }
}

impl Drop for ComRawPtr {
    fn drop(&mut self) {
        unsafe { Self::release_raw(self.0) };
    }
}

type FnMfStartup = unsafe extern "system" fn(u32, u32) -> HRESULT;
type FnMfCreateAttributes = unsafe extern "system" fn(*mut *mut c_void, u32) -> HRESULT;
type FnMfCreateMediaType = unsafe extern "system" fn(*mut *mut c_void) -> HRESULT;
type FnMfCreateSourceReaderFromUrl =
    unsafe extern "system" fn(PCWSTR, *mut c_void, *mut *mut c_void) -> HRESULT;

struct MfRuntime {
    mf_create_attributes: FnMfCreateAttributes,
    mf_create_media_type: FnMfCreateMediaType,
    mf_create_source_reader_from_url: FnMfCreateSourceReaderFromUrl,
}

static MF_RUNTIME: OnceLock<Option<MfRuntime>> = OnceLock::new();

fn load_system_dll(wide_name: &[u16]) -> Option<HMODULE> {
    unsafe {
        if let Ok(h) = GetModuleHandleW(PCWSTR(wide_name.as_ptr()))
            && !h.is_invalid()
        {
            return Some(h);
        }
        LoadLibraryExW(PCWSTR(wide_name.as_ptr()), None, LOAD_LIBRARY_SEARCH_SYSTEM32).ok()
    }
}

fn mf_runtime() -> Option<&'static MfRuntime> {
    MF_RUNTIME
        .get_or_init(|| {
            let mfplat_w: Vec<u16> = "mfplat.dll\0".encode_utf16().collect();
            let mfreadwrite_w: Vec<u16> = "mfreadwrite.dll\0".encode_utf16().collect();
            let mfplat = load_system_dll(&mfplat_w)?;
            let mfreadwrite = load_system_dll(&mfreadwrite_w)?;
            unsafe {
                let p_startup = GetProcAddress(mfplat, PCSTR(c"MFStartup".as_ptr().cast()))?;
                let p_attrs =
                    GetProcAddress(mfplat, PCSTR(c"MFCreateAttributes".as_ptr().cast()))?;
                let p_mt = GetProcAddress(mfplat, PCSTR(c"MFCreateMediaType".as_ptr().cast()))?;
                let p_reader = GetProcAddress(
                    mfreadwrite,
                    PCSTR(c"MFCreateSourceReaderFromURL".as_ptr().cast()),
                )?;
                let mf_startup: FnMfStartup = std::mem::transmute(p_startup);
                let mf_create_attributes: FnMfCreateAttributes = std::mem::transmute(p_attrs);
                let mf_create_media_type: FnMfCreateMediaType = std::mem::transmute(p_mt);
                let mf_create_source_reader_from_url: FnMfCreateSourceReaderFromUrl =
                    std::mem::transmute(p_reader);
                if mf_startup(MF_VERSION, MFSTARTUP_LITE).is_err() {
                    return None;
                }
                Some(MfRuntime {
                    mf_create_attributes,
                    mf_create_media_type,
                    mf_create_source_reader_from_url,
                })
            }
        })
        .as_ref()
}

/// 独立线程 COM 初始化守卫（防止与其它库并发初始化模式冲突）。
#[derive(Debug)]
struct ComInitGuard {
    should_uninit: bool,
}

impl ComInitGuard {
    fn enter() -> Self {
        unsafe {
            let hr = CoInitializeEx(None, COINIT_MULTITHREADED);
            if hr.is_ok() {
                Self {
                    should_uninit: true,
                }
            } else if hr.0 == windows::Win32::Foundation::RPC_E_CHANGED_MODE.0 {
                let hr_sta = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
                Self {
                    should_uninit: hr_sta.is_ok(),
                }
            } else {
                Self {
                    should_uninit: false,
                }
            }
        }
    }
}

impl Drop for ComInitGuard {
    fn drop(&mut self) {
        if self.should_uninit {
            unsafe { CoUninitialize() };
        }
    }
}

// ── IMFAttributes / IMFMediaType / IMFSourceReader / IMFSample vtable 包装 ────

unsafe fn attr_set_uint32(obj: &ComRawPtr, key: &GUID, val: u32) -> bool {
    unsafe {
        let vtbl = obj.vtbl();
        let f: unsafe extern "system" fn(*mut c_void, *const GUID, u32) -> HRESULT =
            std::mem::transmute(*vtbl.add(21));
        f(obj.as_ptr(), key, val).is_ok()
    }
}

unsafe fn attr_set_guid(obj: &ComRawPtr, key: &GUID, val: &GUID) -> bool {
    unsafe {
        let vtbl = obj.vtbl();
        let f: unsafe extern "system" fn(*mut c_void, *const GUID, *const GUID) -> HRESULT =
            std::mem::transmute(*vtbl.add(24));
        f(obj.as_ptr(), key, val).is_ok()
    }
}

unsafe fn attr_get_uint32(obj: &ComRawPtr, key: &GUID) -> Option<u32> {
    unsafe {
        let vtbl = obj.vtbl();
        let f: unsafe extern "system" fn(*mut c_void, *const GUID, *mut u32) -> HRESULT =
            std::mem::transmute(*vtbl.add(7));
        let mut out = 0u32;
        f(obj.as_ptr(), key, &mut out).is_ok().then_some(out)
    }
}

unsafe fn attr_get_uint64(obj: &ComRawPtr, key: &GUID) -> Option<u64> {
    unsafe {
        let vtbl = obj.vtbl();
        let f: unsafe extern "system" fn(*mut c_void, *const GUID, *mut u64) -> HRESULT =
            std::mem::transmute(*vtbl.add(8));
        let mut out = 0u64;
        f(obj.as_ptr(), key, &mut out).is_ok().then_some(out)
    }
}

unsafe fn reader_set_stream_selection(reader: &ComRawPtr, stream: u32, selected: bool) -> bool {
    unsafe {
        let vtbl = reader.vtbl();
        let f: unsafe extern "system" fn(*mut c_void, u32, i32) -> HRESULT =
            std::mem::transmute(*vtbl.add(4));
        f(reader.as_ptr(), stream, if selected { 1 } else { 0 }).is_ok()
    }
}

unsafe fn reader_get_current_media_type(reader: &ComRawPtr, stream: u32) -> Option<ComRawPtr> {
    unsafe {
        let vtbl = reader.vtbl();
        let f: unsafe extern "system" fn(*mut c_void, u32, *mut *mut c_void) -> HRESULT =
            std::mem::transmute(*vtbl.add(6));
        let mut out = null_mut();
        if f(reader.as_ptr(), stream, &mut out).is_ok() {
            ComRawPtr::from_raw(out)
        } else {
            None
        }
    }
}

unsafe fn reader_set_current_media_type(
    reader: &ComRawPtr,
    stream: u32,
    media_type: &ComRawPtr,
) -> bool {
    unsafe {
        let vtbl = reader.vtbl();
        let f: unsafe extern "system" fn(*mut c_void, u32, *mut u32, *mut c_void) -> HRESULT =
            std::mem::transmute(*vtbl.add(7));
        f(reader.as_ptr(), stream, null_mut(), media_type.as_ptr()).is_ok()
    }
}

unsafe fn reader_set_current_position(reader: &ComRawPtr, pos_100ns: i64) -> bool {
    unsafe {
        let vtbl = reader.vtbl();
        let f: unsafe extern "system" fn(
            *mut c_void,
            *const GUID,
            *const RawPropVariantI64,
        ) -> HRESULT = std::mem::transmute(*vtbl.add(8));
        let pv = RawPropVariantI64::from_i64(pos_100ns.max(0));
        f(reader.as_ptr(), &GUID_NULL, &pv).is_ok()
    }
}

unsafe fn reader_read_sample(
    reader: &ComRawPtr,
    stream: u32,
) -> Option<(u32, i64, Option<ComRawPtr>)> {
    unsafe {
        let vtbl = reader.vtbl();
        let f: unsafe extern "system" fn(
            *mut c_void,
            u32,
            u32,
            *mut u32,
            *mut u32,
            *mut i64,
            *mut *mut c_void,
        ) -> HRESULT = std::mem::transmute(*vtbl.add(9));
        let mut actual_idx = 0u32;
        let mut flags = 0u32;
        let mut ts = 0i64;
        let mut sample: *mut c_void = null_mut();
        if f(
            reader.as_ptr(),
            stream,
            0,
            &mut actual_idx,
            &mut flags,
            &mut ts,
            &mut sample,
        )
        .is_err()
        {
            return None;
        }
        let sample_opt = ComRawPtr::from_raw(sample);
        Some((flags, ts, sample_opt))
    }
}

unsafe fn reader_get_presentation_attribute(
    reader: &ComRawPtr,
    stream: u32,
    key: &GUID,
) -> Option<RawPropVariantI64> {
    unsafe {
        let vtbl = reader.vtbl();
        let f: unsafe extern "system" fn(
            *mut c_void,
            u32,
            *const GUID,
            *mut RawPropVariantI64,
        ) -> HRESULT = std::mem::transmute(*vtbl.add(12));
        let mut pv = RawPropVariantI64::empty();
        if f(reader.as_ptr(), stream, key, &mut pv).is_ok() {
            Some(pv)
        } else {
            None
        }
    }
}

unsafe fn sample_convert_to_contiguous_buffer(sample: &ComRawPtr) -> Option<ComRawPtr> {
    unsafe {
        let vtbl = sample.vtbl();
        let f: unsafe extern "system" fn(*mut c_void, *mut *mut c_void) -> HRESULT =
            std::mem::transmute(*vtbl.add(41));
        let mut buf: *mut c_void = null_mut();
        if f(sample.as_ptr(), &mut buf).is_ok() {
            ComRawPtr::from_raw(buf)
        } else {
            None
        }
    }
}

unsafe fn sample_get_buffer_by_index(sample: &ComRawPtr, idx: u32) -> Option<ComRawPtr> {
    unsafe {
        let vtbl = sample.vtbl();
        let f: unsafe extern "system" fn(*mut c_void, u32, *mut *mut c_void) -> HRESULT =
            std::mem::transmute(*vtbl.add(40));
        let mut buf: *mut c_void = null_mut();
        if f(sample.as_ptr(), idx, &mut buf).is_ok() {
            ComRawPtr::from_raw(buf)
        } else {
            None
        }
    }
}

unsafe fn buffer_lock(buf: &ComRawPtr) -> Option<(*const u8, usize)> {
    unsafe {
        let vtbl = buf.vtbl();
        let f: unsafe extern "system" fn(*mut c_void, *mut *mut u8, *mut u32, *mut u32) -> HRESULT =
            std::mem::transmute(*vtbl.add(3));
        let mut data: *mut u8 = null_mut();
        let mut max_len = 0u32;
        let mut cur_len = 0u32;
        if f(buf.as_ptr(), &mut data, &mut max_len, &mut cur_len).is_ok() && !data.is_null() {
            Some((data as *const u8, cur_len as usize))
        } else {
            None
        }
    }
}

unsafe fn buffer_unlock(buf: &ComRawPtr) {
    unsafe {
        let vtbl = buf.vtbl();
        let f: unsafe extern "system" fn(*mut c_void) -> HRESULT =
            std::mem::transmute(*vtbl.add(4));
        let _ = f(buf.as_ptr());
    }
}

unsafe fn buffer2d_lock(buf2d: &ComRawPtr) -> Option<(*const u8, i32)> {
    unsafe {
        let vtbl = buf2d.vtbl();
        let f: unsafe extern "system" fn(*mut c_void, *mut *mut u8, *mut i32) -> HRESULT =
            std::mem::transmute(*vtbl.add(3));
        let mut scanline0: *mut u8 = null_mut();
        let mut pitch = 0i32;
        if f(buf2d.as_ptr(), &mut scanline0, &mut pitch).is_ok() && !scanline0.is_null() {
            Some((scanline0 as *const u8, pitch))
        } else {
            None
        }
    }
}

unsafe fn buffer2d_unlock(buf2d: &ComRawPtr) {
    unsafe {
        let vtbl = buf2d.vtbl();
        let f: unsafe extern "system" fn(*mut c_void) -> HRESULT =
            std::mem::transmute(*vtbl.add(4));
        let _ = f(buf2d.as_ptr());
    }
}

// ── 对外数据结构与解码器 ──────────────────────────────────────────────────────

#[derive(Debug, Clone)]
pub(crate) struct DecodedBgraFrame {
    pub width: u32,
    pub height: u32,
    pub timestamp_sec: f64,
    pub bgra: Vec<u8>,
    pub is_proxy: bool,
}

#[derive(Debug, Clone)]
pub(crate) struct ThumbnailEntry {
    pub timestamp_sec: f64,
    pub width: u32,
    pub height: u32,
    pub bgra: Vec<u8>,
}

#[derive(Debug, Default)]
pub(crate) struct StudioVideoDecoder {
    #[allow(dead_code)]
    pub path: String,
    pub source_width: u32,
    pub source_height: u32,
    pub duration_sec: f64,
    pub has_real_video: bool,
    pub has_audio_stream: bool,
    pub last_decoded_sec: f64,
    pub cached_frame: Option<DecodedBgraFrame>,
    pub thumbnails: Vec<ThumbnailEntry>,
    pub waveform_peaks: Vec<f32>,
    reader: Option<ComRawPtr>,
    stride_hint: i32,
    _com: Option<ComInitGuard>,
}

impl StudioVideoDecoder {
    pub fn open(path: &str, hint_w: u32, hint_h: u32, fast_preview: bool) -> Self {
        let mut dec = Self {
            path: path.to_string(),
            source_width: hint_w.max(16),
            source_height: hint_h.max(16),
            duration_sec: 5.0,
            has_real_video: false,
            has_audio_stream: false,
            last_decoded_sec: -1.0,
            cached_frame: None,
            thumbnails: Vec::new(),
            waveform_peaks: Vec::new(),
            reader: None,
            stride_hint: 0,
            _com: None,
        };

        let p = Path::new(path);
        let Ok(meta) = std::fs::metadata(p) else {
            dec.cached_frame = Some(build_synthetic_preview_frame(
                dec.source_width.min(640),
                dec.source_height.min(360),
                0.0,
            ));
            return dec;
        };
        if meta.len() < 128 {
            dec.cached_frame = Some(build_synthetic_preview_frame(
                dec.source_width.min(640),
                dec.source_height.min(360),
                0.0,
            ));
            return dec;
        }

        // 支持直接传入静态图片作兜底预览
        let lower = path.to_ascii_lowercase();
        if (lower.ends_with(".png")
            || lower.ends_with(".jpg")
            || lower.ends_with(".jpeg")
            || lower.ends_with(".bmp"))
            && let Some((w, h, bgra)) = load_image_bgra_wic(path)
        {
            dec.source_width = w;
            dec.source_height = h;
            dec.has_real_video = true;
            dec.cached_frame = Some(DecodedBgraFrame {
                width: w,
                height: h,
                timestamp_sec: 0.0,
                bgra,
                is_proxy: false,
            });
            return dec;
        }

        if dec.try_open_media_foundation(path, fast_preview).is_err()
            && dec.cached_frame.is_none()
        {
            dec.cached_frame = Some(build_synthetic_preview_frame(
                dec.source_width.min(640),
                dec.source_height.min(360),
                0.0,
            ));
        }
        dec
    }

    fn try_open_media_foundation(&mut self, path: &str, _fast_preview: bool) -> Result<(), String> {
        let rt = mf_runtime().ok_or_else(|| "MediaFoundation unavailable".to_string())?;
        let com = ComInitGuard::enter();
        let reader = open_mf_reader(rt, path)?;

        unsafe {
            // 查询总时长
            if let Some(pv) =
                reader_get_presentation_attribute(&reader, MF_SOURCE_READER_MEDIASOURCE, &MF_PD_DURATION)
                && pv.vt == VT_I8
                && pv.hval > 0
            {
                self.duration_sec = safe_clamp_f64((pv.hval as f64) / 10_000_000.0, 0.2, 7200.0);
            }

            // 配置视频输出为 MFVideoFormat_RGB32
            let mut mt_ptr: *mut c_void = null_mut();
            if (rt.mf_create_media_type)(&mut mt_ptr).is_err() {
                return Err("MFCreateMediaType failed".to_string());
            }
            let Some(mt) = ComRawPtr::from_raw(mt_ptr) else {
                return Err("MFCreateMediaType returned null".to_string());
            };
            let _ = attr_set_guid(&mt, &MF_MT_MAJOR_TYPE, &MF_MEDIA_TYPE_VIDEO);
            let _ = attr_set_guid(&mt, &MF_MT_SUBTYPE, &MF_VIDEO_FORMAT_RGB32);
            if !reader_set_current_media_type(&reader, MF_SOURCE_READER_FIRST_VIDEO_STREAM, &mt) {
                return Err("SetCurrentMediaType RGB32 failed".to_string());
            }

            if let Some(cur_mt) =
                reader_get_current_media_type(&reader, MF_SOURCE_READER_FIRST_VIDEO_STREAM)
            {
                if let Some(packed_size) = attr_get_uint64(&cur_mt, &MF_MT_FRAME_SIZE) {
                    let w = (packed_size >> 32) as u32;
                    let h = (packed_size & 0xFFFF_FFFF) as u32;
                    if w >= 16 && h >= 16 {
                        self.source_width = w;
                        self.source_height = h;
                    }
                }
                if let Some(stride_u) = attr_get_uint32(&cur_mt, &MF_MT_DEFAULT_STRIDE) {
                    self.stride_hint = stride_u as i32;
                }
            }
            if self.stride_hint == 0 {
                self.stride_hint = (self.source_width * 4) as i32;
            }
        }

        self.has_real_video = true;
        self._com = Some(com);
        self.reader = Some(reader);
        let _ = self.decode_frame_at_sec(0.0);
        Ok(())
    }

    pub fn decode_frame_at_sec(&mut self, target_sec: f64) -> Option<DecodedBgraFrame> {
        self.decode_frame_at_sec_tiered(target_sec, false)
    }

    /// 分层解码：快速拖动/播放期 (`prefer_proxy = true`) 允许按 `STUDIO_PREVIEW_FAST_MAX_LONG_EDGE_PX (1360px)`
    /// 降采样加速预览，停手/停播满 `65ms` 后由 `StudioFramePrefetcher` 自动升采样回原生全清帧 (`prefer_proxy = false`)。
    pub fn decode_frame_at_sec_tiered(
        &mut self,
        target_sec: f64,
        prefer_proxy: bool,
    ) -> Option<DecodedBgraFrame> {
        let clamped_sec = safe_clamp_f64(target_sec, 0.0, self.duration_sec.max(0.2));
        if self.last_decoded_sec >= 0.0
            && (clamped_sec - self.last_decoded_sec).abs() < 0.015
            && let Some(ref cached) = self.cached_frame
            && (prefer_proxy || !cached.is_proxy)
        {
            return Some(cached.clone());
        }
        let Some(ref reader) = self.reader else {
            return self.cached_frame.clone();
        };

        let frame = unsafe {
            let need_seek =
                self.last_decoded_sec < 0.0 || (clamped_sec - self.last_decoded_sec).abs() > 0.22;
            if need_seek {
                let pos_100ns = (clamped_sec * 10_000_000.0).round() as i64;
                let _ = reader_set_current_position(reader, pos_100ns);
            }

            let mut decoded: Option<DecodedBgraFrame> = None;
            for _step in 0..16 {
                let Some((flags, ts, sample_opt)) =
                    reader_read_sample(reader, MF_SOURCE_READER_FIRST_VIDEO_STREAM)
                else {
                    break;
                };
                if (flags & MF_SOURCE_READERF_CURRENTMEDIATYPECHANGED) != 0
                    && let Some(cur_mt) =
                        reader_get_current_media_type(reader, MF_SOURCE_READER_FIRST_VIDEO_STREAM)
                {
                    if let Some(packed_size) = attr_get_uint64(&cur_mt, &MF_MT_FRAME_SIZE) {
                        let w = (packed_size >> 32) as u32;
                        let h = (packed_size & 0xFFFF_FFFF) as u32;
                        if w >= 16 && h >= 16 {
                            self.source_width = w;
                            self.source_height = h;
                        }
                    }
                    if let Some(stride_u) = attr_get_uint32(&cur_mt, &MF_MT_DEFAULT_STRIDE) {
                        self.stride_hint = stride_u as i32;
                    }
                }
                if (flags & MF_SOURCE_READERF_ENDOFSTREAM) != 0 {
                    break;
                }
                let Some(sample) = sample_opt else {
                    continue;
                };
                let sample_sec = (ts.max(0) as f64) / 10_000_000.0;
                if need_seek && sample_sec + 0.035 < clamped_sec && _step < 14 {
                    continue;
                }
                if let Some(bgra) =
                    extract_bgra_from_sample(&sample, self.source_width, self.source_height, self.stride_hint)
                {
                    let long_edge = self.source_width.max(self.source_height);
                    if prefer_proxy && long_edge > STUDIO_PREVIEW_FAST_MAX_LONG_EDGE_PX {
                        let scale = (STUDIO_PREVIEW_FAST_MAX_LONG_EDGE_PX as f64) / (long_edge as f64);
                        let pw = (((self.source_width as f64) * scale).round() as u32).max(16);
                        let ph = (((self.source_height as f64) * scale).round() as u32).max(16);
                        let proxy_bgra = downsample_bgra(self.source_width, self.source_height, &bgra, pw, ph);
                        if !proxy_bgra.is_empty() {
                            decoded = Some(DecodedBgraFrame {
                                width: pw,
                                height: ph,
                                timestamp_sec: sample_sec,
                                bgra: proxy_bgra,
                                is_proxy: true,
                            });
                            break;
                        }
                    }
                    decoded = Some(DecodedBgraFrame {
                        width: self.source_width,
                        height: self.source_height,
                        timestamp_sec: sample_sec,
                        bgra,
                        is_proxy: false,
                    });
                    break;
                }
            }
            decoded
        };

        if let Some(f) = frame {
            self.last_decoded_sec = f.timestamp_sec;
            self.cached_frame = Some(f.clone());
            Some(f)
        } else {
            self.cached_frame.clone()
        }
    }
}

fn open_mf_reader(rt: &MfRuntime, path: &str) -> Result<ComRawPtr, String> {
    let mut attrs_ptr: *mut c_void = null_mut();
    unsafe {
        if (rt.mf_create_attributes)(&mut attrs_ptr, 1).is_err() {
            return Err("MFCreateAttributes failed".to_string());
        }
        let Some(attrs) = ComRawPtr::from_raw(attrs_ptr) else {
            return Err("MFCreateAttributes returned null".to_string());
        };
        let _ = attr_set_uint32(&attrs, &MF_SOURCE_READER_ENABLE_VIDEO_PROCESSING, 1);
        let mut wide: Vec<u16> = path.encode_utf16().collect();
        wide.push(0);
        let mut reader_ptr: *mut c_void = null_mut();
        let hr = (rt.mf_create_source_reader_from_url)(
            PCWSTR(wide.as_ptr()),
            attrs.as_ptr(),
            &mut reader_ptr,
        );
        if hr.is_err() {
            return Err(format!("MFCreateSourceReaderFromURL failed: 0x{:08X}", hr.0 as u32));
        }
        ComRawPtr::from_raw(reader_ptr)
            .ok_or_else(|| "MFCreateSourceReaderFromURL returned null".to_string())
    }
}

unsafe fn extract_bgra_from_sample(
    sample: &ComRawPtr,
    width: u32,
    height: u32,
    stride_hint: i32,
) -> Option<Vec<u8>> {
    if width == 0 || height == 0 {
        return None;
    }
    let row_bytes = (width as usize) * 4;
    let total_bytes = row_bytes.checked_mul(height as usize)?;
    let buf = unsafe { sample_get_buffer_by_index(sample, 0) }
        .or_else(|| unsafe { sample_convert_to_contiguous_buffer(sample) })?;

    if let Some(buf2d) = unsafe { buf.query_interface(&IID_IMF2D_BUFFER) }
        && let Some((scanline0, pitch)) = unsafe { buffer2d_lock(&buf2d) }
    {
        let mut out = vec![0u8; total_bytes];
        let abs_pitch = pitch.unsigned_abs() as usize;
        if abs_pitch >= row_bytes {
            for y in 0..height as usize {
                let src_row = unsafe {
                    if pitch >= 0 {
                        scanline0.add(y * abs_pitch)
                    } else {
                        scanline0.sub(y * abs_pitch)
                    }
                };
                let src_slice = unsafe { std::slice::from_raw_parts(src_row, row_bytes) };
                let dst_slice = &mut out[y * row_bytes..(y + 1) * row_bytes];
                dst_slice.copy_from_slice(src_slice);
                for px in dst_slice.as_chunks_mut::<4>().0 {
                    px[3] = 0xFF;
                }
            }
            unsafe { buffer2d_unlock(&buf2d) };
            return Some(out);
        }
        unsafe { buffer2d_unlock(&buf2d) };
    }

    let (ptr, len) = unsafe { buffer_lock(&buf) }?;
    let mut out = None;
    let default_stride = if stride_hint == 0 {
        row_bytes as i32
    } else {
        stride_hint
    };
    let abs_stride = (default_stride.unsigned_abs() as usize).max(row_bytes);
    if len >= abs_stride * (height as usize - 1) + row_bytes {
        let mut dst = vec![0u8; total_bytes];
        let src_slice = unsafe { std::slice::from_raw_parts(ptr, len) };
        let bottom_up = default_stride < 0;
        for y in 0..height as usize {
            let src_y = if bottom_up {
                (height as usize - 1) - y
            } else {
                y
            };
            let src_off = src_y * abs_stride;
            let dst_off = y * row_bytes;
            dst[dst_off..dst_off + row_bytes]
                .copy_from_slice(&src_slice[src_off..src_off + row_bytes]);
            for px in dst[dst_off..dst_off + row_bytes].as_chunks_mut::<4>().0 {
                px[3] = 0xFF;
            }
        }
        out = Some(dst);
    }
    unsafe { buffer_unlock(&buf) };
    out
}

/// 抽取源视频音轨 PCM（`PcmStreamBuffer`）与归一化波形柱。无音轨或解码失败时平滑降级为空。
pub(crate) fn extract_audio_pcm_and_peaks(
    path: &str,
    generation: u64,
    token: &AtomicU64,
) -> (Option<PcmStreamBuffer>, Vec<f32>) {
    let Some(rt) = mf_runtime() else {
        return (None, Vec::new());
    };
    let _com = ComInitGuard::enter();
    let Ok(reader) = open_mf_reader(rt, path) else {
        return (None, Vec::new());
    };

    unsafe {
        let _ = reader_set_stream_selection(&reader, MF_SOURCE_READER_FIRST_VIDEO_STREAM, false);
        if !reader_set_stream_selection(&reader, MF_SOURCE_READER_FIRST_AUDIO_STREAM, true) {
            return (None, Vec::new());
        }

        let mut mt_ptr: *mut c_void = null_mut();
        if (rt.mf_create_media_type)(&mut mt_ptr).is_err() {
            return (None, Vec::new());
        }
        let Some(mt) = ComRawPtr::from_raw(mt_ptr) else {
            return (None, Vec::new());
        };
        let _ = attr_set_guid(&mt, &MF_MT_MAJOR_TYPE, &MF_MEDIA_TYPE_AUDIO);
        let _ = attr_set_guid(&mt, &MF_MT_SUBTYPE, &MF_AUDIO_FORMAT_FLOAT);
        let mut is_float =
            reader_set_current_media_type(&reader, MF_SOURCE_READER_FIRST_AUDIO_STREAM, &mt);
        if !is_float {
            let _ = attr_set_guid(&mt, &MF_MT_SUBTYPE, &MF_AUDIO_FORMAT_PCM);
            if !reader_set_current_media_type(&reader, MF_SOURCE_READER_FIRST_AUDIO_STREAM, &mt) {
                return (None, Vec::new());
            }
            is_float = false;
        }

        let mut sample_rate = 48_000u32;
        let mut channels = 2u16;
        if let Some(cur) =
            reader_get_current_media_type(&reader, MF_SOURCE_READER_FIRST_AUDIO_STREAM)
        {
            if let Some(sr) = attr_get_uint32(&cur, &MF_MT_AUDIO_SAMPLES_PER_SECOND)
                && sr >= 8_000
            {
                sample_rate = sr;
            }
            if let Some(ch) = attr_get_uint32(&cur, &MF_MT_AUDIO_NUM_CHANNELS)
                && (1..=8).contains(&ch)
            {
                channels = ch as u16;
            }
        }

        let mut samples_f32: Vec<f32> = Vec::with_capacity(65_536);
        // 流式全长声学块 RMS 累加器：即使长视频 PCM 达到 64MB 播放缓冲上限，仍继续扫完音频包
        // 生成全片 4096 桶真实物理 RMS 波形，绝不截断长视频后半段声学山峦。
        let block_samples = (channels as usize).max(1) * 256;
        let mut stream_block_rms: Vec<f32> = Vec::with_capacity(8192);
        let mut acc_sq = 0.0f64;
        let mut acc_cnt = 0usize;

        let mut push_sample = |v: f32, pcm_out: &mut Vec<f32>, blocks_out: &mut Vec<f32>| {
            let safe_v = if v.is_finite() { v.clamp(-1.0, 1.0) } else { 0.0 };
            if pcm_out.len() < MAX_PCM_F32_SAMPLES {
                pcm_out.push(safe_v);
            }
            acc_sq += (safe_v as f64) * (safe_v as f64);
            acc_cnt += 1;
            if acc_cnt >= block_samples {
                let rms = (acc_sq / (acc_cnt as f64)).sqrt() as f32;
                blocks_out.push(rms.clamp(0.0, 1.0));
                acc_sq = 0.0;
                acc_cnt = 0;
            }
        };

        loop {
            if token.load(Ordering::Acquire) != generation {
                return (None, Vec::new());
            }
            let Some((flags, _ts, sample_opt)) =
                reader_read_sample(&reader, MF_SOURCE_READER_FIRST_AUDIO_STREAM)
            else {
                break;
            };
            if (flags & MF_SOURCE_READERF_ENDOFSTREAM) != 0 {
                break;
            }
            let Some(sample) = sample_opt else {
                continue;
            };
            let Some(buf) = sample_convert_to_contiguous_buffer(&sample) else {
                continue;
            };
            let Some((ptr, len)) = buffer_lock(&buf) else {
                continue;
            };
            let bytes = std::slice::from_raw_parts(ptr, len);
            if is_float {
                for ch in bytes.as_chunks::<4>().0 {
                    let v = f32::from_le_bytes(*ch);
                    push_sample(v, &mut samples_f32, &mut stream_block_rms);
                }
            } else {
                for ch in bytes.as_chunks::<2>().0 {
                    let s = i16::from_le_bytes(*ch);
                    push_sample((s as f32) / 32768.0, &mut samples_f32, &mut stream_block_rms);
                }
            }
            buffer_unlock(&buf);
        }
        if acc_cnt > 0 {
            let rms = (acc_sq / (acc_cnt as f64)).sqrt() as f32;
            stream_block_rms.push(rms.clamp(0.0, 1.0));
        }

        if samples_f32.is_empty() && stream_block_rms.is_empty() {
            return (None, Vec::new());
        }

        // 若流式块足够密集，直接从流式全长能量块聚合为 4096 桶真实物理 RMS；否则直接按原始 PCM 分桶
        let peaks = if stream_block_rms.len() >= 16 {
            resample_energy_blocks_to_buckets(&stream_block_rms, WAVEFORM_BUCKET_COUNT)
        } else {
            compute_waveform_peaks(&samples_f32, WAVEFORM_BUCKET_COUNT)
        };
        (
            (!samples_f32.is_empty()).then_some(PcmStreamBuffer {
                sample_rate,
                channels,
                samples_f32,
            }),
            peaks,
        )
    }
}

/// 将全长流式块 RMS 重采样聚合至目标桶数（保留精确物理 RMS `[0.0, 1.0]`，绝不抬高静音底噪）。
pub(crate) fn resample_energy_blocks_to_buckets(blocks: &[f32], bucket_count: usize) -> Vec<f32> {
    if blocks.is_empty() || bucket_count == 0 {
        return Vec::new();
    }
    let total = blocks.len();
    let target = bucket_count.min(total.max(64));
    let mut peaks = Vec::with_capacity(target);
    for i in 0..target {
        let start = (i * total) / target;
        let end = (((i + 1) * total) / target).max(start + 1).min(total);
        let mut peak = 0.0f32;
        let mut sum_sq = 0.0f64;
        let count = end - start;
        for &b in &blocks[start..end] {
            let v = if b.is_finite() { b.clamp(0.0, 1.0) } else { 0.0 };
            if v > peak {
                peak = v;
            }
            sum_sq += (v as f64) * (v as f64);
        }
        let rms = if count > 0 {
            (sum_sq / (count as f64)).sqrt() as f32
        } else {
            0.0
        };
        // 混合 65% RMS + 35% 局部瞬态峰，既保人声主干丰满又留齿音/敲击尖峰细节
        peaks.push(safe_clamp_f32(rms * 0.65 + peak * 0.35, 0.0, 1.0));
    }
    peaks
}

/// 基于原始 PCM 采样计算真实物理 RMS 波形桶（`[0.0, 1.0]`，保留真实静音区供雕刻波形自适应分析）。
pub(crate) fn compute_waveform_peaks(samples_f32: &[f32], bucket_count: usize) -> Vec<f32> {
    if samples_f32.is_empty() || bucket_count == 0 {
        return Vec::new();
    }
    let total = samples_f32.len();
    let target = bucket_count.min(total);
    let step = (total / target).max(1);
    let mut peaks = Vec::with_capacity(target);
    for i in 0..target {
        let start = (i * total) / target;
        let end = (((i + 1) * total) / target).max(start + 1).min(total);
        let mut sum_sq = 0.0f64;
        let mut local_peak = 0.0f32;
        let mut count = 0usize;
        let stride = (step / 64).max(1);
        let mut idx = start;
        while idx < end {
            let v = samples_f32[idx];
            if v.is_finite() {
                let a = v.abs().clamp(0.0, 1.0);
                if a > local_peak {
                    local_peak = a;
                }
                sum_sq += (a as f64) * (a as f64);
                count += 1;
            }
            idx += stride;
        }
        let rms = if count > 0 {
            (sum_sq / (count as f64)).sqrt() as f32
        } else {
            0.0
        };
        peaks.push(safe_clamp_f32(rms * 0.68 + local_peak * 0.32, 0.0, 1.0));
    }
    peaks
}

/// 通过 WIC (`IWICImagingFactory`) 加载静态图片为 BGRA8，供自定义背景图与水印 Logo 预览使用。
pub(crate) fn load_image_bgra_wic(path: &str) -> Option<(u32, u32, Vec<u8>)> {
    let _com = ComInitGuard::enter();
    let mut wide: Vec<u16> = path.encode_utf16().collect();
    wide.push(0);
    unsafe {
        let factory: IWICImagingFactory =
            CoCreateInstance(&CLSID_WICImagingFactory, None, CLSCTX_INPROC_SERVER).ok()?;
        let decoder = factory
            .CreateDecoderFromFilename(
                PCWSTR(wide.as_ptr()),
                None,
                windows::Win32::Foundation::GENERIC_READ,
                WICDecodeMetadataCacheOnLoad,
            )
            .ok()?;
        let frame = decoder.GetFrame(0).ok()?;
        let mut w = 0u32;
        let mut h = 0u32;
        frame.GetSize(&mut w, &mut h).ok()?;
        if w == 0 || h == 0 || w > 8192 || h > 8192 {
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
        let stride = w * 4;
        let mut buf = vec![0u8; (stride as usize) * (h as usize)];
        converter.CopyPixels(null(), stride, &mut buf).ok()?;
        Some((w, h, buf))
    }
}

/// 将源 BGRA 帧双线性/邻近降采样到缩略图尺寸。
pub(crate) fn downsample_bgra(
    src_w: u32,
    src_h: u32,
    src: &[u8],
    dst_w: u32,
    dst_h: u32,
) -> Vec<u8> {
    if src_w == 0 || src_h == 0 || dst_w == 0 || dst_h == 0 || src.len() < (src_w * src_h * 4) as usize {
        return Vec::new();
    }
    let mut out = vec![0u8; (dst_w * dst_h * 4) as usize];
    for dy in 0..dst_h as usize {
        let sy = ((dy * src_h as usize) / dst_h as usize).min(src_h as usize - 1);
        for dx in 0..dst_w as usize {
            let sx = ((dx * src_w as usize) / dst_w as usize).min(src_w as usize - 1);
            let s_idx = (sy * src_w as usize + sx) * 4;
            let d_idx = (dy * dst_w as usize + dx) * 4;
            out[d_idx..d_idx + 4].copy_from_slice(&src[s_idx..s_idx + 4]);
        }
    }
    out
}

/// 生成测试/缺省回退用渐进渲染帧（无文件或无编码轨时保障预览区永不黑屏）。
pub(crate) fn build_synthetic_preview_frame(w: u32, h: u32, phase_sec: f64) -> DecodedBgraFrame {
    let rw = w.clamp(64, 640);
    let rh = h.clamp(64, 360);
    let mut bgra = vec![0u8; (rw * rh * 4) as usize];
    let shift = ((phase_sec * 40.0) % 255.0) as u8;
    for y in 0..rh {
        let ty = y as f32 / rh as f32;
        for x in 0..rw {
            let tx = x as f32 / rw as f32;
            let idx = ((y * rw + x) * 4) as usize;
            let r = (24.0 + tx * 42.0 + (shift as f32) * 0.08).min(255.0) as u8;
            let g = (30.0 + ty * 48.0 + ((1.0 - tx) * 26.0)).min(255.0) as u8;
            let b = (52.0 + (1.0 - ty) * 64.0 + tx * 35.0).min(255.0) as u8;
            bgra[idx] = b;
            bgra[idx + 1] = g;
            bgra[idx + 2] = r;
            bgra[idx + 3] = 0xFF;
        }
    }
    DecodedBgraFrame {
        width: rw,
        height: rh,
        timestamp_sec: phase_sec,
        bgra,
        is_proxy: false,
    }
}

/// 启动后台缩略图条 + 音轨波形与 PCM 提取线程（强制 `std::thread::Builder` + `generation_token` 守卫）。
pub(crate) fn spawn_background_media_loader(
    path: String,
    hint_w: u32,
    hint_h: u32,
    generation: u64,
    token: Arc<AtomicU64>,
    events: Arc<Mutex<Vec<WorkerWakeEvent>>>,
    hwnd_raw: usize,
) -> Option<JoinHandle<()>> {
    std::thread::Builder::new()
        .name("t3k-studio-media".to_string())
        .spawn(move || {
            if token.load(Ordering::Acquire) != generation {
                return;
            }
            let p = Path::new(&path);
            let exists_valid = std::fs::metadata(p).map(|m| m.len() >= 1024).unwrap_or(false);
            if !exists_valid {
                return;
            }

            let mut dec = StudioVideoDecoder::open(&path, hint_w, hint_h, false);
            if token.load(Ordering::Acquire) != generation {
                return;
            }

            let dur = dec.duration_sec.max(0.5);
            let mut thumbs = Vec::with_capacity(FILMSTRIP_THUMB_COUNT);
            let tw = 96u32;
            let th = 54u32;
            for i in 0..FILMSTRIP_THUMB_COUNT {
                if token.load(Ordering::Acquire) != generation {
                    return;
                }
                let t = ((i as f64 + 0.5) / FILMSTRIP_THUMB_COUNT as f64) * dur;
                if let Some(frame) = dec.decode_frame_at_sec(t) {
                    let scaled = downsample_bgra(frame.width, frame.height, &frame.bgra, tw, th);
                    if !scaled.is_empty() {
                        thumbs.push((t, tw, th, scaled));
                    }
                }
            }

            if token.load(Ordering::Acquire) != generation {
                return;
            }

            let (audio_pcm, waveform_peaks) = extract_audio_pcm_and_peaks(&path, generation, &token);
            if token.load(Ordering::Acquire) != generation {
                return;
            }

            {
                let mut q = events.lock().unwrap_or_else(|e| e.into_inner());
                q.push(WorkerWakeEvent::MediaDecoded {
                    generation,
                    duration_ms: (dur * 1000.0).round().max(500.0) as u64,
                    width: dec.source_width,
                    height: dec.source_height,
                    thumbnails: thumbs,
                    waveform_peaks,
                    audio_pcm,
                });
            }
            if hwnd_raw != 0 {
                unsafe {
                    let _ = PostMessageW(
                        Some(HWND(hwnd_raw as *mut c_void)),
                        WM_STUDIO_WORKER_EVENT,
                        WPARAM(0),
                        LPARAM(0),
                    );
                }
            }
        })
        .ok()
}

/// `#556` 安全预览画布维度计算（透传 `t3k-capture-record` SSOT）。
pub fn compute_safe_preview_canvas_dims(
    source_w: u32,
    source_h: u32,
    viewport_w: u32,
    viewport_h: u32,
    fast_preview: bool,
) -> StudioPreviewCanvasDimensions {
    compute_safe_preview_canvas_size(source_w, source_h, viewport_w, viewport_h, fast_preview)
}

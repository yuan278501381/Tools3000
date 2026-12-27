//! 演播室导出真实媒体编解码管线（GIF / WebP / PNG / Media Foundation `IMFSourceReader` & `IMFSinkWriter`）。
//!
//! 架构红线：
//! - 严禁静态链接 FFmpeg 或冷启静态导入 `mfplat.dll` / `mfreadwrite.dll`；
//! - 所有 Media Foundation API 经 `LoadLibraryExW(..., LOAD_LIBRARY_SEARCH_SYSTEM32)` 按需惰性解析；
//! - MP4/HEVC 优先走 `MfD3d11Encoder` 硬件通道，缺失硬件 MFT 时无缝降级至原生 `IMFSinkWriter`；
//! - 严禁直接拷贝原片字节跳过时间轴合成与编码。

use std::ffi::{CStr, c_void};
use std::fs::File;
use std::io::BufReader;
use std::mem::ManuallyDrop;
use std::path::{Path, PathBuf};
use std::sync::OnceLock;

use gif::{ColorOutput, DecodeOptions, DisposalMethod};
use image_webp::{ColorType as WebpColorType, WebPDecoder, WebPEncoder};
use t3k_capture_markup::decode_png_bytes_to_bgra;
use t3k_capture_record::constants::{
    MF_HNS_PER_SECOND, MF_STARTUP_FULL, MF_STARTUP_LITE, MF_VERSION_WIN7_PLUS,
};
use t3k_capture_record::{
    GifPaletteOptimizer, LightweightGifEncoder, MfD3d11Encoder, MfD3d11EncoderConfig,
    MfPixelFormat, MfVideoCodec, StudioExportFormat, StudioExportOptions, StudioExportQuality,
    convert_bgr_to_nv12_bt709,
};
use t3k_graphics::{ImageBuf, PixelFormat};
use t3k_system::atomic_write_bytes;
use windows::Win32::Foundation::{HMODULE, RPC_E_CHANGED_MODE, S_FALSE, S_OK};
use windows::Win32::Media::MediaFoundation::{
    IMF2DBuffer, IMFAttributes, IMFByteStream, IMFMediaBuffer, IMFMediaType, IMFSample,
    IMFSinkWriter, IMFSourceReader, MF_ACCESSMODE_WRITE, MF_FILEFLAGS_NONE, MF_MT_AVG_BITRATE,
    MF_MT_DEFAULT_STRIDE, MF_MT_FRAME_RATE, MF_MT_FRAME_SIZE, MF_MT_INTERLACE_MODE,
    MF_MT_MAJOR_TYPE, MF_MT_PIXEL_ASPECT_RATIO, MF_MT_SUBTYPE, MF_OPENMODE_DELETE_IF_EXIST,
    MF_PD_DURATION, MF_READWRITE_ENABLE_HARDWARE_TRANSFORMS,
    MF_SOURCE_READER_ENABLE_VIDEO_PROCESSING, MF_SOURCE_READER_FIRST_VIDEO_STREAM,
    MF_SOURCE_READER_MEDIASOURCE, MF_SOURCE_READERF_ENDOFSTREAM, MF_TRANSCODE_CONTAINERTYPE,
    MFMediaType_Video, MFSampleExtension_CleanPoint, MFTranscodeContainerType_MPEG4,
    MFVideoFormat_H264, MFVideoFormat_HEVC, MFVideoFormat_NV12, MFVideoFormat_RGB32,
    MFVideoInterlace_Progressive,
};
use windows::Win32::System::Com::StructuredStorage::{
    PROPVARIANT, PROPVARIANT_0, PROPVARIANT_0_0, PROPVARIANT_0_0_0, PropVariantClear,
};
use windows::Win32::System::Com::{COINIT_MULTITHREADED, CoInitializeEx, CoUninitialize};
use windows::Win32::System::LibraryLoader::{
    GetModuleHandleW, GetProcAddress, LOAD_LIBRARY_SEARCH_SYSTEM32, LoadLibraryExW, LoadLibraryW,
};
use windows::Win32::System::Variant::{VT_I8, VT_UI8};
use windows::core::{GUID, HRESULT, Interface, PCSTR, PCWSTR};

const MAX_IN_MEMORY_DECODED_FRAMES: usize = 1800;

// ── 动态 Media Foundation API 表（零静态 DLL 导入） ───────────────────────────

type FnMfStartup = unsafe extern "system" fn(u32, u32) -> HRESULT;
type FnMfShutdown = unsafe extern "system" fn() -> HRESULT;
type FnMfCreateAttributes = unsafe extern "system" fn(*mut *mut c_void, u32) -> HRESULT;
type FnMfCreateMediaType = unsafe extern "system" fn(*mut *mut c_void) -> HRESULT;
type FnMfCreateSample = unsafe extern "system" fn(*mut *mut c_void) -> HRESULT;
type FnMfCreateMemoryBuffer = unsafe extern "system" fn(u32, *mut *mut c_void) -> HRESULT;
type FnMfCreateFile = unsafe extern "system" fn(
    windows::Win32::Media::MediaFoundation::MF_FILE_ACCESSMODE,
    windows::Win32::Media::MediaFoundation::MF_FILE_OPENMODE,
    windows::Win32::Media::MediaFoundation::MF_FILE_FLAGS,
    PCWSTR,
    *mut *mut c_void,
) -> HRESULT;
type FnMfCreateSourceReaderFromUrl =
    unsafe extern "system" fn(PCWSTR, *mut c_void, *mut *mut c_void) -> HRESULT;
type FnMfCreateSinkWriterFromUrl =
    unsafe extern "system" fn(PCWSTR, *mut c_void, *mut c_void, *mut *mut c_void) -> HRESULT;

struct DynamicMfApi {
    loaded: bool,
    mf_startup: Option<FnMfStartup>,
    mf_shutdown: Option<FnMfShutdown>,
    mf_create_attributes: Option<FnMfCreateAttributes>,
    mf_create_media_type: Option<FnMfCreateMediaType>,
    mf_create_sample: Option<FnMfCreateSample>,
    mf_create_memory_buffer: Option<FnMfCreateMemoryBuffer>,
    mf_create_file: Option<FnMfCreateFile>,
    mf_create_source_reader_from_url: Option<FnMfCreateSourceReaderFromUrl>,
    mf_create_sink_writer_from_url: Option<FnMfCreateSinkWriterFromUrl>,
}

unsafe impl Send for DynamicMfApi {}
unsafe impl Sync for DynamicMfApi {}

fn load_system32_dll(name: &str) -> Option<HMODULE> {
    let wide: Vec<u16> = name.encode_utf16().chain(std::iter::once(0)).collect();
    if let Ok(existing) = unsafe { GetModuleHandleW(PCWSTR(wide.as_ptr())) } {
        return Some(existing);
    }
    unsafe { LoadLibraryExW(PCWSTR(wide.as_ptr()), None, LOAD_LIBRARY_SEARCH_SYSTEM32) }
        .or_else(|_| unsafe { LoadLibraryW(PCWSTR(wide.as_ptr())) })
        .ok()
}

unsafe fn resolve_proc<T>(module: HMODULE, sym: &CStr) -> Option<T> {
    let p = unsafe { GetProcAddress(module, PCSTR(sym.as_ptr().cast())) }?;
    Some(unsafe { std::mem::transmute_copy(&p) })
}

impl DynamicMfApi {
    fn get() -> &'static Self {
        static INST: OnceLock<DynamicMfApi> = OnceLock::new();
        INST.get_or_init(|| {
            let mfplat = load_system32_dll("mfplat.dll");
            let mfreadwrite = load_system32_dll("mfreadwrite.dll");

            let mf_startup = mfplat.and_then(|m| unsafe { resolve_proc(m, c"MFStartup") });
            let mf_shutdown = mfplat.and_then(|m| unsafe { resolve_proc(m, c"MFShutdown") });
            let mf_create_attributes =
                mfplat.and_then(|m| unsafe { resolve_proc(m, c"MFCreateAttributes") });
            let mf_create_media_type =
                mfplat.and_then(|m| unsafe { resolve_proc(m, c"MFCreateMediaType") });
            let mf_create_sample =
                mfplat.and_then(|m| unsafe { resolve_proc(m, c"MFCreateSample") });
            let mf_create_memory_buffer =
                mfplat.and_then(|m| unsafe { resolve_proc(m, c"MFCreateMemoryBuffer") });
            let mf_create_file = mfplat.and_then(|m| unsafe { resolve_proc(m, c"MFCreateFile") });
            let mf_create_source_reader_from_url = mfreadwrite
                .and_then(|m| unsafe { resolve_proc(m, c"MFCreateSourceReaderFromURL") });
            let mf_create_sink_writer_from_url = mfreadwrite
                .and_then(|m| unsafe { resolve_proc(m, c"MFCreateSinkWriterFromURL") });

            let loaded = mf_startup.is_some()
                && mf_shutdown.is_some()
                && mf_create_attributes.is_some()
                && mf_create_media_type.is_some()
                && mf_create_sample.is_some()
                && mf_create_memory_buffer.is_some()
                && mf_create_file.is_some()
                && mf_create_source_reader_from_url.is_some()
                && mf_create_sink_writer_from_url.is_some();

            Self {
                loaded,
                mf_startup,
                mf_shutdown,
                mf_create_attributes,
                mf_create_media_type,
                mf_create_sample,
                mf_create_memory_buffer,
                mf_create_file,
                mf_create_source_reader_from_url,
                mf_create_sink_writer_from_url,
            }
        })
    }
}

struct ScopedMfSession {
    com_owned: bool,
    mf_owned: bool,
}

impl ScopedMfSession {
    fn start() -> Result<Self, String> {
        let api = DynamicMfApi::get();
        if !api.loaded {
            return Err("mf_runtime_dll_unavailable".to_string());
        }
        let hr_com = unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) };
        let com_owned = if hr_com == S_OK || hr_com == S_FALSE {
            true
        } else if hr_com == RPC_E_CHANGED_MODE {
            false
        } else {
            return Err(format!("co_initialize_failed:0x{:08X}", hr_com.0 as u32));
        };

        let startup = api.mf_startup.ok_or("mf_startup_missing")?;
        let mut hr_mf = unsafe { startup(MF_VERSION_WIN7_PLUS, MF_STARTUP_LITE) };
        if hr_mf.is_err() {
            hr_mf = unsafe { startup(MF_VERSION_WIN7_PLUS, MF_STARTUP_FULL) };
        }
        if hr_mf.is_err() {
            if com_owned {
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

impl Drop for ScopedMfSession {
    fn drop(&mut self) {
        if self.mf_owned {
            if let Some(shutdown) = DynamicMfApi::get().mf_shutdown {
                unsafe {
                    let _ = shutdown();
                }
            }
            self.mf_owned = false;
        }
        if self.com_owned {
            unsafe { CoUninitialize() };
            self.com_owned = false;
        }
    }
}

struct OwnedPropVar(PROPVARIANT);
impl Drop for OwnedPropVar {
    fn drop(&mut self) {
        unsafe {
            let _ = PropVariantClear(&mut self.0);
        }
    }
}

fn wide_null(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

#[inline]
fn pack_u32_pair(hi: u32, lo: u32) -> u64 {
    ((hi as u64) << 32) | (lo as u64)
}

#[inline]
fn unpack_u32_pair(v: u64) -> (u32, u32) {
    ((v >> 32) as u32, (v & 0xFFFF_FFFF) as u32)
}

// ── 真实视频/动图解码器 ───────────────────────────────────────────────────────

#[derive(Debug, Clone)]
pub(crate) struct TimedFrame {
    pub(crate) pts_ms: i64,
    pub(crate) frame: ImageBuf,
}

pub(crate) struct MfVideoReader {
    reader: IMFSourceReader,
    width: u32,
    height: u32,
    default_stride: i32,
    duration_ms: i64,
    current: Option<TimedFrame>,
    next: Option<TimedFrame>,
    eof: bool,
    // 必须放在最后字段，确保在 MFShutdown / CoUninitialize 之前先释放全部 COM 接口
    _session: ScopedMfSession,
}

impl MfVideoReader {
    fn open(path: &Path) -> Result<Self, String> {
        let session = ScopedMfSession::start()?;
        let api = DynamicMfApi::get();
        let create_attrs = api.mf_create_attributes.ok_or("mf_create_attributes_missing")?;
        let create_reader = api
            .mf_create_source_reader_from_url
            .ok_or("mf_create_source_reader_missing")?;
        let create_type = api.mf_create_media_type.ok_or("mf_create_media_type_missing")?;

        let mut raw_attrs: *mut c_void = std::ptr::null_mut();
        let hr = unsafe { create_attrs(&mut raw_attrs, 2) };
        if hr.is_err() || raw_attrs.is_null() {
            return Err(format!("mf_reader_attrs_failed:0x{:08X}", hr.0 as u32));
        }
        let attrs: IMFAttributes = unsafe { IMFAttributes::from_raw(raw_attrs) };
        unsafe {
            let _ = attrs.SetUINT32(&MF_SOURCE_READER_ENABLE_VIDEO_PROCESSING, 1);
        }

        let w_url = wide_null(&path.to_string_lossy());
        let mut raw_reader: *mut c_void = std::ptr::null_mut();
        let hr = unsafe { create_reader(PCWSTR(w_url.as_ptr()), attrs.as_raw(), &mut raw_reader) };
        if hr.is_err() || raw_reader.is_null() {
            return Err(format!("mf_open_source_reader_failed:0x{:08X}", hr.0 as u32));
        }
        let reader: IMFSourceReader = unsafe { IMFSourceReader::from_raw(raw_reader) };

        // 配置输出为 RGB32 (BGRA/BGRX 32bpp)
        let mut raw_type: *mut c_void = std::ptr::null_mut();
        if unsafe { create_type(&mut raw_type) }.is_err() || raw_type.is_null() {
            return Err("mf_create_reader_type_failed".to_string());
        }
        let out_type: IMFMediaType = unsafe { IMFMediaType::from_raw(raw_type) };
        unsafe {
            let _ = out_type.SetGUID(&MF_MT_MAJOR_TYPE, &MFMediaType_Video);
            let _ = out_type.SetGUID(&MF_MT_SUBTYPE, &MFVideoFormat_RGB32);
        }
        unsafe {
            reader.SetCurrentMediaType(
                MF_SOURCE_READER_FIRST_VIDEO_STREAM.0 as u32,
                None,
                &out_type,
            )
        }
        .map_err(|e| format!("mf_set_reader_rgb32_failed:0x{:08X}", e.code().0 as u32))?;

        let cur_type =
            unsafe { reader.GetCurrentMediaType(MF_SOURCE_READER_FIRST_VIDEO_STREAM.0 as u32) }
                .map_err(|e| format!("mf_get_current_type_failed:0x{:08X}", e.code().0 as u32))?;
        let packed_size = unsafe { cur_type.GetUINT64(&MF_MT_FRAME_SIZE) }
            .map_err(|e| format!("mf_get_frame_size_failed:0x{:08X}", e.code().0 as u32))?;
        let (width, height) = unpack_u32_pair(packed_size);
        if width < 2 || height < 2 {
            return Err("mf_invalid_source_dimensions".to_string());
        }

        let default_stride = unsafe { cur_type.GetUINT32(&MF_MT_DEFAULT_STRIDE) }
            .map(|v| v as i32)
            .unwrap_or((width as i32) * 4);

        let mut duration_ms = 0i64;
        if let Ok(pv) = unsafe {
            reader.GetPresentationAttribute(
                MF_SOURCE_READER_MEDIASOURCE.0 as u32,
                &MF_PD_DURATION,
            )
        } {
            let owned = OwnedPropVar(pv);
            unsafe {
                let vt = owned.0.Anonymous.Anonymous.vt;
                if vt == VT_UI8 {
                    duration_ms = (owned.0.Anonymous.Anonymous.Anonymous.uhVal / 10_000) as i64;
                } else if vt == VT_I8 {
                    duration_ms = owned.0.Anonymous.Anonymous.Anonymous.hVal / 10_000;
                }
            }
        }

        let mut me = Self {
            _session: session,
            reader,
            width,
            height,
            default_stride,
            duration_ms,
            current: None,
            next: None,
            eof: false,
        };
        me.next = me.read_next_decoded_frame()?;
        if let Some(first) = me.next.take() {
            me.current = Some(first);
            me.next = me.read_next_decoded_frame()?;
        } else {
            return Err("mf_source_contains_no_video_frames".to_string());
        }
        Ok(me)
    }

    fn read_next_decoded_frame(&mut self) -> Result<Option<TimedFrame>, String> {
        if self.eof {
            return Ok(None);
        }
        loop {
            let mut flags = 0u32;
            let mut ts_hns = 0i64;
            let mut sample_opt = None;
            unsafe {
                self.reader.ReadSample(
                    MF_SOURCE_READER_FIRST_VIDEO_STREAM.0 as u32,
                    0,
                    None,
                    Some(&mut flags),
                    Some(&mut ts_hns),
                    Some(&mut sample_opt),
                )
            }
            .map_err(|e| format!("mf_read_sample_failed:0x{:08X}", e.code().0 as u32))?;

            if (flags & (MF_SOURCE_READERF_ENDOFSTREAM.0 as u32)) != 0 {
                self.eof = true;
                return Ok(None);
            }
            let Some(sample) = sample_opt else {
                continue;
            };
            let buf: IMFMediaBuffer = unsafe { sample.ConvertToContiguousBuffer() }
                .map_err(|e| format!("mf_contiguous_buffer_failed:0x{:08X}", e.code().0 as u32))?;

            let mut img =
                ImageBuf::new_zeroed(self.width, self.height, PixelFormat::Bgra8Straight)
                    .ok_or_else(|| "alloc_decoded_frame_failed".to_string())?;
            let row_bytes = (self.width as usize) * 4;
            let top_down = self.default_stride >= 0;
            let abs_stride = (self.default_stride.unsigned_abs() as usize).max(row_bytes);

            if let Ok(b2d) = buf.cast::<IMF2DBuffer>() {
                let mut scan0: *mut u8 = std::ptr::null_mut();
                let mut pitch: i32 = 0;
                unsafe { b2d.Lock2D(&mut scan0, &mut pitch) }
                    .map_err(|e| format!("mf_lock2d_failed:0x{:08X}", e.code().0 as u32))?;
                let src_pitch_abs = pitch.unsigned_abs() as usize;
                for y in 0..self.height {
                    let src_ptr = unsafe {
                        if pitch >= 0 {
                            scan0.add((y as usize) * src_pitch_abs)
                        } else {
                            // 负 pitch 时 scan0 指向顶行但按负步长回退，或从首行逆序拷贝
                            scan0.offset((y as isize) * (pitch as isize))
                        }
                    };
                    let src_row = unsafe { std::slice::from_raw_parts(src_ptr, row_bytes) };
                    let dst_row = img.row_mut(y);
                    dst_row.copy_from_slice(src_row);
                    for px in dst_row.as_chunks_mut::<4>().0 {
                        px[3] = 255;
                    }
                }
                let _ = unsafe { b2d.Unlock2D() };
            } else {
                let mut ptr: *mut u8 = std::ptr::null_mut();
                let mut cur_len = 0u32;
                unsafe { buf.Lock(&mut ptr, None, Some(&mut cur_len)) }
                    .map_err(|e| format!("mf_buffer_lock_failed:0x{:08X}", e.code().0 as u32))?;
                let needed = abs_stride.saturating_mul(self.height as usize);
                if (cur_len as usize) < needed || ptr.is_null() {
                    let _ = unsafe { buf.Unlock() };
                    return Err("mf_decoded_buffer_truncated".to_string());
                }
                let raw = unsafe { std::slice::from_raw_parts(ptr, cur_len as usize) };
                for y in 0..self.height {
                    let sy = if top_down {
                        y as usize
                    } else {
                        (self.height - 1 - y) as usize
                    };
                    let s0 = sy * abs_stride;
                    let dst_row = img.row_mut(y);
                    dst_row.copy_from_slice(&raw[s0..s0 + row_bytes]);
                    for px in dst_row.as_chunks_mut::<4>().0 {
                        px[3] = 255;
                    }
                }
                let _ = unsafe { buf.Unlock() };
            }

            return Ok(Some(TimedFrame {
                pts_ms: (ts_hns / 10_000).max(0),
                frame: img,
            }));
        }
    }

    fn seek_ms(&mut self, target_ms: i64) -> Result<(), String> {
        let hns = target_ms.max(0) * 10_000;
        let pv = OwnedPropVar(PROPVARIANT {
            Anonymous: PROPVARIANT_0 {
                Anonymous: ManuallyDrop::new(PROPVARIANT_0_0 {
                    vt: VT_I8,
                    Anonymous: PROPVARIANT_0_0_0 { hVal: hns },
                    ..Default::default()
                }),
            },
        });
        unsafe { self.reader.SetCurrentPosition(&GUID::zeroed(), &pv.0) }
            .map_err(|e| format!("mf_seek_failed:0x{:08X}", e.code().0 as u32))?;
        self.eof = false;
        self.current = self.read_next_decoded_frame()?;
        self.next = self.read_next_decoded_frame()?;
        Ok(())
    }

    fn sample_at_ms(&mut self, target_ms: i64) -> Result<ImageBuf, String> {
        let cur_pts = self.current.as_ref().map_or(i64::MAX, |f| f.pts_ms);
        if target_ms < cur_pts {
            self.seek_ms(target_ms)?;
        } else if target_ms - cur_pts > 2500
            && self.next.as_ref().is_some_and(|n| target_ms - n.pts_ms > 2000)
        {
            let _ = self.seek_ms(target_ms);
        }

        while let Some(next) = self.next.as_ref() {
            if next.pts_ms <= target_ms {
                self.current = self.next.take();
                self.next = self.read_next_decoded_frame()?;
            } else {
                break;
            }
        }
        self.current
            .as_ref()
            .map(|f| f.frame.clone())
            .ok_or_else(|| "mf_no_frame_at_timestamp".to_string())
    }
}

pub(crate) enum StudioVideoDecoder {
    InMemory {
        frames: Vec<TimedFrame>,
        width: u32,
        height: u32,
        duration_ms: i64,
    },
    MediaFoundation(Box<MfVideoReader>),
}

impl StudioVideoDecoder {
    pub(crate) fn open(path: &Path) -> Result<Self, String> {
        if !path.is_file() {
            return Err(format!("missing_raw_input_media_file:{}", path.display()));
        }
        let header = std::fs::read(path)
            .map_err(|e| format!("read_raw_input_failed:{e}"))?;
        if header.len() < 8 {
            return Err("raw_input_file_too_small".to_string());
        }

        // 1. GIF89a / GIF87a
        if header.starts_with(b"GIF89a") || header.starts_with(b"GIF87a") {
            return Self::decode_gif_file(path);
        }

        // 2. WebP (RIFF....WEBP)
        if header.len() >= 12 && &header[0..4] == b"RIFF" && &header[8..12] == b"WEBP" {
            return Self::decode_webp_file(path);
        }

        // 3. PNG
        if header.starts_with(b"\x89PNG\r\n\x1a\n") {
            let img = decode_png_bytes_to_bgra(&header)
                .map_err(|e| format!("decode_png_input_failed:{e}"))?;
            let w = img.width();
            let h = img.height();
            return Ok(Self::InMemory {
                frames: vec![TimedFrame {
                    pts_ms: 0,
                    frame: img,
                }],
                width: w,
                height: h,
                duration_ms: 1000,
            });
        }

        // 4. MP4 / MOV / WMV / AVI / ASF -> Windows Media Foundation IMFSourceReader
        let reader = MfVideoReader::open(path)?;
        Ok(Self::MediaFoundation(Box::new(reader)))
    }

    fn decode_gif_file(path: &Path) -> Result<Self, String> {
        let file = File::open(path).map_err(|e| format!("open_gif_failed:{e}"))?;
        let mut opts = DecodeOptions::new();
        opts.set_color_output(ColorOutput::RGBA);
        let mut decoder = opts
            .read_info(BufReader::new(file))
            .map_err(|e| format!("decode_gif_header_failed:{e}"))?;

        let cw = decoder.width() as u32;
        let ch = decoder.height() as u32;
        if cw == 0 || ch == 0 {
            return Err("gif_zero_dimensions".to_string());
        }
        let mut canvas = vec![0u8; (cw as usize) * (ch as usize) * 4];
        let mut frames = Vec::new();
        let mut pts_ms = 0i64;

        while let Some(frame) = decoder
            .read_next_frame()
            .map_err(|e| format!("decode_gif_frame_failed:{e}"))?
        {
            let prev_backup = if frame.dispose == DisposalMethod::Previous {
                Some(canvas.clone())
            } else {
                None
            };

            let left = frame.left as u32;
            let top = frame.top as u32;
            let fw = frame.width as u32;
            let fh = frame.height as u32;
            let buf = frame.buffer.as_ref();
            for fy in 0..fh {
                let cy = top + fy;
                if cy >= ch {
                    break;
                }
                for fx in 0..fw {
                    let cx = left + fx;
                    if cx >= cw {
                        break;
                    }
                    let si = ((fy as usize) * (fw as usize) + (fx as usize)) * 4;
                    if si + 3 >= buf.len() {
                        continue;
                    }
                    let a = buf[si + 3];
                    if a > 0 {
                        let di = ((cy as usize) * (cw as usize) + (cx as usize)) * 4;
                        // RGBA -> BGRA
                        canvas[di] = buf[si + 2];
                        canvas[di + 1] = buf[si + 1];
                        canvas[di + 2] = buf[si];
                        canvas[di + 3] = 255;
                    }
                }
            }

            let img = ImageBuf::from_vec(cw, ch, (cw as usize) * 4, PixelFormat::Bgra8Straight, canvas.clone())
                .ok_or_else(|| "gif_canvas_to_imagebuf_failed".to_string())?;
            frames.push(TimedFrame { pts_ms, frame: img });
            let delay_ms = ((frame.delay as i64) * 10).max(20);
            pts_ms += delay_ms;

            match frame.dispose {
                DisposalMethod::Background => {
                    for fy in 0..fh {
                        let cy = top + fy;
                        if cy >= ch {
                            break;
                        }
                        for fx in 0..fw {
                            let cx = left + fx;
                            if cx >= cw {
                                break;
                            }
                            let di = ((cy as usize) * (cw as usize) + (cx as usize)) * 4;
                            canvas[di..di + 4].copy_from_slice(&[0, 0, 0, 255]);
                        }
                    }
                }
                DisposalMethod::Previous => {
                    if let Some(prev) = prev_backup {
                        canvas = prev;
                    }
                }
                _ => {}
            }

            if frames.len() >= MAX_IN_MEMORY_DECODED_FRAMES {
                break;
            }
        }

        if frames.is_empty() {
            return Err("gif_contains_no_frames".to_string());
        }
        Ok(Self::InMemory {
            frames,
            width: cw,
            height: ch,
            duration_ms: pts_ms.max(100),
        })
    }

    fn decode_webp_file(path: &Path) -> Result<Self, String> {
        let file = File::open(path).map_err(|e| format!("open_webp_failed:{e}"))?;
        let mut decoder =
            WebPDecoder::new(BufReader::new(file)).map_err(|e| format!("decode_webp_failed:{e}"))?;
        let (w, h) = decoder.dimensions();
        if w == 0 || h == 0 {
            return Err("webp_zero_dimensions".to_string());
        }
        let has_alpha = decoder.has_alpha();
        let ch = if has_alpha { 4usize } else { 3usize };
        let mut raw = vec![0u8; (w as usize) * (h as usize) * ch];
        let mut frames = Vec::new();
        let mut pts_ms = 0i64;

        let convert_rgba_or_rgb = |raw: &[u8]| -> Option<ImageBuf> {
            let mut bgra = vec![0u8; (w as usize) * (h as usize) * 4];
            for (i, dst) in bgra.as_chunks_mut::<4>().0.iter_mut().enumerate() {
                let s = i * ch;
                dst[0] = raw[s + 2];
                dst[1] = raw[s + 1];
                dst[2] = raw[s];
                dst[3] = 255;
            }
            ImageBuf::from_vec(w, h, (w as usize) * 4, PixelFormat::Bgra8Straight, bgra)
        };

        if decoder.is_animated() {
            let count = (decoder.num_frames() as usize).min(MAX_IN_MEMORY_DECODED_FRAMES);
            for _ in 0..count {
                match decoder.read_frame(&mut raw) {
                    Ok(delay) => {
                        let img = convert_rgba_or_rgb(&raw)
                            .ok_or_else(|| "webp_frame_alloc_failed".to_string())?;
                        frames.push(TimedFrame { pts_ms, frame: img });
                        pts_ms += (delay as i64).max(20);
                    }
                    Err(_) if !frames.is_empty() => break,
                    Err(e) => return Err(format!("webp_read_frame_failed:{e}")),
                }
            }
        } else {
            decoder
                .read_image(&mut raw)
                .map_err(|e| format!("webp_read_image_failed:{e}"))?;
            let img = convert_rgba_or_rgb(&raw)
                .ok_or_else(|| "webp_image_alloc_failed".to_string())?;
            frames.push(TimedFrame { pts_ms: 0, frame: img });
            pts_ms = 1000;
        }

        if frames.is_empty() {
            return Err("webp_contains_no_frames".to_string());
        }
        Ok(Self::InMemory {
            frames,
            width: w,
            height: h,
            duration_ms: pts_ms.max(100),
        })
    }

    pub(crate) fn dimensions(&self) -> (u32, u32) {
        match self {
            Self::InMemory { width, height, .. } => (*width, *height),
            Self::MediaFoundation(r) => (r.width, r.height),
        }
    }

    pub(crate) fn duration_ms(&self) -> i64 {
        match self {
            Self::InMemory { duration_ms, .. } => *duration_ms,
            Self::MediaFoundation(r) => r.duration_ms,
        }
    }

    pub(crate) fn sample_frame_at_ms(&mut self, pts_ms: i64) -> Result<ImageBuf, String> {
        match self {
            Self::InMemory { frames, .. } => {
                let idx = frames
                    .partition_point(|f| f.pts_ms <= pts_ms)
                    .saturating_sub(1);
                Ok(frames[idx].frame.clone())
            }
            Self::MediaFoundation(reader) => reader.sample_at_ms(pts_ms),
        }
    }
}

// ── 真实视频/动图编码器（GIF89a / Animated WebP / MP4 H.264/HEVC） ────────────

pub(crate) struct MfHybridMp4Writer {
    width: u32,
    height: u32,
    fps: u32,
    temp_path: PathBuf,
    final_path: PathBuf,
    byte_stream: Option<IMFByteStream>,
    sink_writer: Option<IMFSinkWriter>,
    video_stream_index: u32,
    last_pts: i64,
    y_buf: Vec<u8>,
    uv_buf: Vec<u8>,
    // 必须放在最后字段，确保先释放 sink_writer / byte_stream 再执行 MFShutdown / CoUninitialize
    _session: ScopedMfSession,
}

impl MfHybridMp4Writer {
    fn open(
        codec: MfVideoCodec,
        width: u32,
        height: u32,
        fps: u32,
        bitrate_bps: u64,
        final_path: &Path,
    ) -> Result<Self, String> {
        let session = ScopedMfSession::start()?;
        let api = DynamicMfApi::get();
        let create_file = api.mf_create_file.ok_or("mf_create_file_missing")?;
        let create_attrs = api.mf_create_attributes.ok_or("mf_create_attrs_missing")?;
        let create_writer = api
            .mf_create_sink_writer_from_url
            .ok_or("mf_create_writer_missing")?;
        let create_type = api.mf_create_media_type.ok_or("mf_create_type_missing")?;

        if let Some(parent) = final_path.parent()
            && !parent.as_os_str().is_empty()
        {
            let _ = std::fs::create_dir_all(parent);
        }
        let temp_path = final_path.with_file_name(format!(
            ".{}.tmp_{}.mp4",
            final_path
                .file_stem()
                .and_then(|s| s.to_str())
                .unwrap_or("studio"),
            std::process::id()
        ));

        let w_temp = wide_null(&temp_path.to_string_lossy());
        let mut raw_bs: *mut c_void = std::ptr::null_mut();
        let hr = unsafe {
            create_file(
                MF_ACCESSMODE_WRITE,
                MF_OPENMODE_DELETE_IF_EXIST,
                MF_FILEFLAGS_NONE,
                PCWSTR(w_temp.as_ptr()),
                &mut raw_bs,
            )
        };
        if hr.is_err() || raw_bs.is_null() {
            return Err(format!("mf_create_mp4_file_failed:0x{:08X}", hr.0 as u32));
        }
        let byte_stream: IMFByteStream = unsafe { IMFByteStream::from_raw(raw_bs) };

        let mut raw_attrs: *mut c_void = std::ptr::null_mut();
        let hr = unsafe { create_attrs(&mut raw_attrs, 4) };
        if hr.is_err() || raw_attrs.is_null() {
            return Err(format!("mf_writer_attrs_failed:0x{:08X}", hr.0 as u32));
        }
        let attrs: IMFAttributes = unsafe { IMFAttributes::from_raw(raw_attrs) };
        unsafe {
            let _ = attrs.SetUINT32(&MF_READWRITE_ENABLE_HARDWARE_TRANSFORMS, 1);
            let _ = attrs.SetGUID(&MF_TRANSCODE_CONTAINERTYPE, &MFTranscodeContainerType_MPEG4);
        }

        let hint = wide_null("studio_export.mp4");
        let mut raw_writer: *mut c_void = std::ptr::null_mut();
        let hr = unsafe {
            create_writer(
                PCWSTR(hint.as_ptr()),
                byte_stream.as_raw(),
                attrs.as_raw(),
                &mut raw_writer,
            )
        };
        if hr.is_err() || raw_writer.is_null() {
            return Err(format!("mf_create_sink_writer_failed:0x{:08X}", hr.0 as u32));
        }
        let sink_writer: IMFSinkWriter = unsafe { IMFSinkWriter::from_raw(raw_writer) };

        let mut raw_out_type: *mut c_void = std::ptr::null_mut();
        if unsafe { create_type(&mut raw_out_type) }.is_err() || raw_out_type.is_null() {
            return Err("mf_out_type_failed".to_string());
        }
        let out_type: IMFMediaType = unsafe { IMFMediaType::from_raw(raw_out_type) };
        let subtype = match codec {
            MfVideoCodec::H264 => MFVideoFormat_H264,
            MfVideoCodec::Hevc => MFVideoFormat_HEVC,
        };
        unsafe {
            let _ = out_type.SetGUID(&MF_MT_MAJOR_TYPE, &MFMediaType_Video);
            let _ = out_type.SetGUID(&MF_MT_SUBTYPE, &subtype);
            let _ = out_type.SetUINT32(
                &MF_MT_AVG_BITRATE,
                bitrate_bps.clamp(300_000, 80_000_000) as u32,
            );
            let _ = out_type.SetUINT32(&MF_MT_INTERLACE_MODE, MFVideoInterlace_Progressive.0 as u32);
            let _ = out_type.SetUINT64(&MF_MT_FRAME_SIZE, pack_u32_pair(width, height));
            let _ = out_type.SetUINT64(&MF_MT_FRAME_RATE, pack_u32_pair(fps, 1));
            let _ = out_type.SetUINT64(&MF_MT_PIXEL_ASPECT_RATIO, pack_u32_pair(1, 1));
        }
        let video_stream_index = unsafe { sink_writer.AddStream(&out_type) }
            .map_err(|e| format!("mf_add_stream_failed:0x{:08X}", e.code().0 as u32))?;

        let mut raw_in_type: *mut c_void = std::ptr::null_mut();
        if unsafe { create_type(&mut raw_in_type) }.is_err() || raw_in_type.is_null() {
            return Err("mf_in_type_failed".to_string());
        }
        let in_type: IMFMediaType = unsafe { IMFMediaType::from_raw(raw_in_type) };
        unsafe {
            let _ = in_type.SetGUID(&MF_MT_MAJOR_TYPE, &MFMediaType_Video);
            let _ = in_type.SetGUID(&MF_MT_SUBTYPE, &MFVideoFormat_NV12);
            let _ = in_type.SetUINT32(&MF_MT_INTERLACE_MODE, MFVideoInterlace_Progressive.0 as u32);
            let _ = in_type.SetUINT64(&MF_MT_FRAME_SIZE, pack_u32_pair(width, height));
            let _ = in_type.SetUINT64(&MF_MT_FRAME_RATE, pack_u32_pair(fps, 1));
            let _ = in_type.SetUINT64(&MF_MT_PIXEL_ASPECT_RATIO, pack_u32_pair(1, 1));
            let _ = in_type.SetUINT32(&MF_MT_DEFAULT_STRIDE, width);
        }
        unsafe { sink_writer.SetInputMediaType(video_stream_index, &in_type, None) }
            .map_err(|e| format!("mf_set_input_type_failed:0x{:08X}", e.code().0 as u32))?;
        unsafe { sink_writer.BeginWriting() }
            .map_err(|e| format!("mf_begin_writing_failed:0x{:08X}", e.code().0 as u32))?;

        Ok(Self {
            _session: session,
            width,
            height,
            fps,
            temp_path,
            final_path: final_path.to_path_buf(),
            byte_stream: Some(byte_stream),
            sink_writer: Some(sink_writer),
            video_stream_index,
            last_pts: -1,
            y_buf: vec![0u8; (width as usize) * (height as usize)],
            uv_buf: vec![0u8; (width as usize) * ((height as usize) / 2)],
        })
    }

    fn write_frame(&mut self, frame: &ImageBuf, frame_idx: i64) -> Result<(), String> {
        let sink_writer = self
            .sink_writer
            .as_ref()
            .ok_or_else(|| "mf_sink_writer_closed".to_string())?;
        if frame.width() != self.width || frame.height() != self.height {
            return Err("mf_frame_dimension_mismatch".to_string());
        }
        let ok_csc = convert_bgr_to_nv12_bt709(
            frame.as_bytes(),
            self.width,
            self.height,
            frame.stride(),
            frame.format().bytes_per_pixel(),
            &mut self.y_buf,
            self.width as usize,
            &mut self.uv_buf,
            self.width as usize,
        );
        if !ok_csc {
            return Err("mf_bt709_nv12_conversion_failed".to_string());
        }

        let total_bytes = (self.y_buf.len() + self.uv_buf.len()) as u32;
        let api = DynamicMfApi::get();
        let create_buf = api.mf_create_memory_buffer.ok_or("mf_create_buf_missing")?;
        let create_sample = api.mf_create_sample.ok_or("mf_create_sample_missing")?;

        let mut raw_buf: *mut c_void = std::ptr::null_mut();
        let hr = unsafe { create_buf(total_bytes, &mut raw_buf) };
        if hr.is_err() || raw_buf.is_null() {
            return Err(format!("mf_alloc_mem_buf_failed:0x{:08X}", hr.0 as u32));
        }
        let mb: IMFMediaBuffer = unsafe { IMFMediaBuffer::from_raw(raw_buf) };
        let mut dst_ptr: *mut u8 = std::ptr::null_mut();
        let mut max_len = 0u32;
        unsafe { mb.Lock(&mut dst_ptr, Some(&mut max_len), None) }
            .map_err(|e| format!("mf_lock_mem_buf_failed:0x{:08X}", e.code().0 as u32))?;
        if dst_ptr.is_null() || max_len < total_bytes {
            let _ = unsafe { mb.Unlock() };
            return Err("mf_mem_buf_too_small".to_string());
        }
        unsafe {
            std::ptr::copy_nonoverlapping(self.y_buf.as_ptr(), dst_ptr, self.y_buf.len());
            std::ptr::copy_nonoverlapping(
                self.uv_buf.as_ptr(),
                dst_ptr.add(self.y_buf.len()),
                self.uv_buf.len(),
            );
            let _ = mb.Unlock();
            let _ = mb.SetCurrentLength(total_bytes);
        }

        let mut raw_sample: *mut c_void = std::ptr::null_mut();
        let hr = unsafe { create_sample(&mut raw_sample) };
        if hr.is_err() || raw_sample.is_null() {
            return Err(format!("mf_create_sample_failed:0x{:08X}", hr.0 as u32));
        }
        let sample: IMFSample = unsafe { IMFSample::from_raw(raw_sample) };
        unsafe { sample.AddBuffer(&mb) }
            .map_err(|e| format!("mf_sample_add_buffer_failed:0x{:08X}", e.code().0 as u32))?;

        let pts = if self.last_pts >= 0 && frame_idx <= self.last_pts {
            self.last_pts + 1
        } else {
            frame_idx
        };
        self.last_pts = pts;

        let sample_time = (pts * MF_HNS_PER_SECOND) / (self.fps as i64);
        let sample_dur = (MF_HNS_PER_SECOND / (self.fps as i64)).max(1);
        unsafe {
            let _ = sample.SetSampleTime(sample_time);
            let _ = sample.SetSampleDuration(sample_dur);
            if pts == 0 || (pts as u32).is_multiple_of(self.fps.max(1)) {
                let _ = sample.SetUINT32(&MFSampleExtension_CleanPoint, 1);
            }
            sink_writer
                .WriteSample(self.video_stream_index, &sample)
                .map_err(|e| format!("mf_write_sample_failed:0x{:08X}", e.code().0 as u32))?;
        }
        Ok(())
    }

    fn finalize(mut self) -> Result<(), String> {
        let fin_res = if let Some(sw) = self.sink_writer.as_ref() {
            unsafe { sw.Finalize() }.map_err(|e| format!("mf_finalize_failed:0x{:08X}", e.code().0 as u32))
        } else {
            Err("mf_sink_writer_missing".to_string())
        };
        self.sink_writer.take();
        // 严格遵守 #536 红线：IMFSinkWriter::Finalize() 已关闭流，绝不再调 Flush()
        if fin_res.is_err()
            && let Some(bs) = self.byte_stream.take()
        {
            unsafe {
                let _ = bs.Close();
            }
        }
        self.byte_stream.take();
        fin_res?;
        if self.final_path.exists() {
            let _ = std::fs::remove_file(&self.final_path);
        }
        std::fs::rename(&self.temp_path, &self.final_path)
            .map_err(|e| format!("atomic_rename_mp4_failed:{e}"))?;
        Ok(())
    }
}

impl Drop for MfHybridMp4Writer {
    fn drop(&mut self) {
        self.sink_writer.take();
        if let Some(bs) = self.byte_stream.take() {
            unsafe {
                let _ = bs.Close();
            }
        }
        if self.temp_path.exists() {
            let _ = std::fs::remove_file(&self.temp_path);
        }
    }
}

pub(crate) enum StudioVideoEncoder {
    Gif {
        width: u32,
        height: u32,
        delay_cs: u16,
        loop_count: i32,
        output_path: PathBuf,
        frames: Vec<ImageBuf>,
        streaming: Option<Box<(GifPaletteOptimizer, LightweightGifEncoder)>>,
    },
    AnimatedWebp {
        width: u32,
        height: u32,
        frame_delay_ms: u32,
        output_path: PathBuf,
        vp8l_chunks: Vec<Vec<u8>>,
    },
    MfHardwareMp4 {
        inner: Box<MfD3d11Encoder>,
        codec: MfVideoCodec,
        fps: u32,
        bitrate_bps: u64,
        temp_path: PathBuf,
        final_path: PathBuf,
        width: u32,
        height: u32,
    },
    MfHybridMp4(Box<MfHybridMp4Writer>),
}

impl StudioVideoEncoder {
    pub(crate) fn create(
        width: u32,
        height: u32,
        opts: &StudioExportOptions,
        output_path: &Path,
    ) -> Result<Self, String> {
        let fps = opts.fps.clamp(1, 60);
        match opts.format {
            StudioExportFormat::GifWeChat | StudioExportFormat::GifHd => {
                let delay_cs = (100 / fps.clamp(1, 50)).max(2) as u16;
                Ok(Self::Gif {
                    width,
                    height,
                    delay_cs,
                    loop_count: opts.gif_loop_count,
                    output_path: output_path.to_path_buf(),
                    frames: Vec::new(),
                    streaming: None,
                })
            }
            StudioExportFormat::WebpAnimated => Ok(Self::AnimatedWebp {
                width,
                height,
                frame_delay_ms: (1000 / fps).max(16),
                output_path: output_path.to_path_buf(),
                vp8l_chunks: Vec::new(),
            }),
            StudioExportFormat::Mp4H264 | StudioExportFormat::Mp4Hevc => {
                let even_w = (width & !1).max(16);
                let even_h = (height & !1).max(16);
                let quality_mult = match opts.quality {
                    StudioExportQuality::High => 1.5,
                    StudioExportQuality::Compact => 0.65,
                    StudioExportQuality::Recommended => 1.0,
                };
                let bitrate_bps =
                    (((opts.base_bitrate_mbps.max(2) as f64) * 1_000_000.0 * quality_mult).round()
                        as u64)
                    .max(500_000);
                let codec = if opts.format == StudioExportFormat::Mp4Hevc {
                    MfVideoCodec::Hevc
                } else {
                    MfVideoCodec::H264
                };

                // 优先尝试硬件 D3D11 + MF 编码器（规避 NVENC/QSV/AMF 对 <160x120 极小分辨率的硬限）；
                // 无硬件 MFT 或极小分辨率时无缝切换原生 MF SinkWriter
                if even_w >= 160 && even_h >= 120 {
                    if let Some(parent) = output_path.parent()
                        && !parent.as_os_str().is_empty()
                    {
                        let _ = std::fs::create_dir_all(parent);
                    }
                    let hw_temp = output_path.with_file_name(format!(
                        ".{}.hw_tmp_{}.mp4",
                        output_path
                            .file_stem()
                            .and_then(|s| s.to_str())
                            .unwrap_or("studio"),
                        std::process::id()
                    ));
                    let mut hw = Box::new(MfD3d11Encoder::new());
                    let cfg = MfD3d11EncoderConfig {
                        codec,
                        width: even_w,
                        height: even_h,
                        fps,
                        bitrate_bps,
                        enable_audio: false,
                        audio_sample_rate: 48_000,
                        audio_channels: 2,
                        output_path_utf8: hw_temp.to_string_lossy().into_owned(),
                    };
                    if hw.initialize(cfg).is_ok() {
                        return Ok(Self::MfHardwareMp4 {
                            inner: hw,
                            codec,
                            fps,
                            bitrate_bps,
                            temp_path: hw_temp,
                            final_path: output_path.to_path_buf(),
                            width: even_w,
                            height: even_h,
                        });
                    }
                    let _ = std::fs::remove_file(&hw_temp);
                }

                let writer = MfHybridMp4Writer::open(
                    codec,
                    even_w,
                    even_h,
                    fps,
                    bitrate_bps,
                    output_path,
                )?;
                Ok(Self::MfHybridMp4(Box::new(writer)))
            }
            StudioExportFormat::WebmVp9 => Err("webm_vp9_encoder_unavailable".to_string()),
        }
    }

    pub(crate) fn push_frame(&mut self, frame: ImageBuf, frame_idx: i64) -> Result<(), String> {
        match self {
            Self::Gif {
                width,
                height,
                delay_cs,
                loop_count,
                frames,
                streaming,
                ..
            } => {
                if let Some(boxed) = streaming.as_deref_mut() {
                    let (opt, enc) = boxed;
                    let q = opt
                        .quantize_frame(&frame)
                        .ok_or_else(|| "gif_quantize_failed".to_string())?;
                    if !enc.add_quantized_frame(opt, &q, *delay_cs) {
                        return Err("gif_add_frame_failed".to_string());
                    }
                    return Ok(());
                }
                frames.push(frame);
                // 超过 90 帧自动锁定全局调色板并切换流式 LZW 写入，防止长视频爆内存
                if frames.len() >= 90 {
                    let w16 = u16::try_from(*width).map_err(|_| "gif_width_overflow".to_string())?;
                    let h16 = u16::try_from(*height).map_err(|_| "gif_height_overflow".to_string())?;
                    let mut opt = GifPaletteOptimizer::new(false, true, false);
                    opt.reset_histogram();
                    for f in frames.iter() {
                        opt.accumulate_histogram(f);
                    }
                    opt.finalize_palette_from_histogram();
                    let mut enc = LightweightGifEncoder::new(w16, h16, *loop_count)
                        .ok_or_else(|| "gif_encoder_init_failed".to_string())?;
                    for f in frames.drain(..) {
                        let q = opt
                            .quantize_frame(&f)
                            .ok_or_else(|| "gif_quantize_failed".to_string())?;
                        if !enc.add_quantized_frame(&opt, &q, *delay_cs) {
                            return Err("gif_add_frame_failed".to_string());
                        }
                    }
                    *streaming = Some(Box::new((opt, enc)));
                }
                Ok(())
            }
            Self::AnimatedWebp {
                width,
                height,
                vp8l_chunks,
                ..
            } => {
                if frame.width() != *width || frame.height() != *height {
                    return Err("webp_frame_dimension_mismatch".to_string());
                }
                let rgba = bgra_to_tight_rgba(&frame);
                let mut single = Vec::new();
                WebPEncoder::new(&mut single)
                    .encode(&rgba, *width, *height, WebpColorType::Rgba8)
                    .map_err(|e| format!("webp_encode_frame_failed:{e}"))?;
                // RIFF(4) + size(4) + WEBP(4) = 12 bytes header before VP8L/VP8 chunk
                if single.len() <= 20 {
                    return Err("webp_encoded_chunk_too_small".to_string());
                }
                vp8l_chunks.push(single);
                Ok(())
            }
            Self::MfHardwareMp4 {
                inner,
                codec,
                fps,
                bitrate_bps,
                temp_path,
                final_path,
                width,
                height,
            } => {
                let cropped = crop_or_pad_even_frame(&frame, *width, *height);
                if inner.write_video_frame(
                    cropped.as_bytes(),
                    *width,
                    *height,
                    cropped.stride(),
                    MfPixelFormat::Bgra32,
                    frame_idx,
                    frame_idx == 0,
                ) {
                    Ok(())
                } else if frame_idx == 0 {
                    // 首帧硬编被驱动拒绝（如特殊长宽比/分辨率），安全回退至原生 MF SinkWriter
                    let codec = *codec;
                    let w = *width;
                    let h = *height;
                    let fps = *fps;
                    let bps = *bitrate_bps;
                    let fin = final_path.clone();
                    let tmp = temp_path.clone();
                    inner.abort_and_close();
                    let _ = std::fs::remove_file(&tmp);
                    let mut fallback = MfHybridMp4Writer::open(codec, w, h, fps, bps, &fin)?;
                    fallback.write_frame(&cropped, frame_idx)?;
                    *self = Self::MfHybridMp4(Box::new(fallback));
                    Ok(())
                } else {
                    Err("mf_hw_write_frame_failed".to_string())
                }
            }
            Self::MfHybridMp4(writer) => {
                let cropped = crop_or_pad_even_frame(&frame, writer.width, writer.height);
                writer.write_frame(&cropped, frame_idx)
            }
        }
    }

    pub(crate) fn finalize(self) -> Result<(), String> {
        match self {
            Self::Gif {
                width,
                height,
                delay_cs,
                loop_count,
                output_path,
                frames,
                streaming,
            } => {
                let bytes = if let Some(boxed) = streaming {
                    boxed.1.finish()
                } else {
                    let w16 = u16::try_from(width).map_err(|_| "gif_width_overflow".to_string())?;
                    let h16 = u16::try_from(height).map_err(|_| "gif_height_overflow".to_string())?;
                    let mut opt = GifPaletteOptimizer::new(false, true, false);
                    opt.reset_histogram();
                    for f in &frames {
                        opt.accumulate_histogram(f);
                    }
                    opt.finalize_palette_from_histogram();
                    let mut enc = LightweightGifEncoder::new(w16, h16, loop_count)
                        .ok_or_else(|| "gif_encoder_init_failed".to_string())?;
                    for f in &frames {
                        let q = opt
                            .quantize_frame(f)
                            .ok_or_else(|| "gif_quantize_failed".to_string())?;
                        if !enc.add_quantized_frame(&opt, &q, delay_cs) {
                            return Err("gif_add_frame_failed".to_string());
                        }
                    }
                    enc.finish()
                };
                atomic_write_bytes(&output_path, &bytes, true)
                    .map_err(|e| format!("write_gif_failed:{e}"))
            }
            Self::AnimatedWebp {
                width,
                height,
                frame_delay_ms,
                output_path,
                vp8l_chunks,
            } => {
                if vp8l_chunks.is_empty() {
                    return Err("webp_no_frames_encoded".to_string());
                }
                let out_bytes = if vp8l_chunks.len() == 1 {
                    vp8l_chunks.into_iter().next().unwrap()
                } else {
                    mux_animated_webp(width, height, frame_delay_ms, &vp8l_chunks)
                };
                atomic_write_bytes(&output_path, &out_bytes, true)
                    .map_err(|e| format!("write_webp_failed:{e}"))
            }
            Self::MfHardwareMp4 {
                mut inner,
                temp_path,
                final_path,
                ..
            } => {
                let (ok, close_ok) = inner.finalize();
                drop(inner);
                if !ok || !close_ok {
                    let _ = std::fs::remove_file(&temp_path);
                    return Err("mf_hw_finalize_failed".to_string());
                }
                if final_path.exists() {
                    let _ = std::fs::remove_file(&final_path);
                }
                std::fs::rename(&temp_path, &final_path)
                    .map_err(|e| format!("atomic_rename_hw_mp4_failed:{e}"))
            }
            Self::MfHybridMp4(writer) => writer.finalize(),
        }
    }
}

fn bgra_to_tight_rgba(frame: &ImageBuf) -> Vec<u8> {
    let w = frame.width() as usize;
    let h = frame.height() as usize;
    let bpp = frame.format().bytes_per_pixel();
    let mut out = vec![255u8; w * h * 4];
    for y in 0..h {
        let srow = frame.row(y as u32);
        let drow = &mut out[y * w * 4..(y + 1) * w * 4];
        for x in 0..w {
            let so = x * bpp;
            let doff = x * 4;
            drow[doff] = srow[so + 2];
            drow[doff + 1] = srow[so + 1];
            drow[doff + 2] = srow[so];
            drow[doff + 3] = if bpp == 4 { srow[so + 3] } else { 255 };
        }
    }
    out
}

fn crop_or_pad_even_frame(frame: &ImageBuf, target_w: u32, target_h: u32) -> ImageBuf {
    if frame.width() == target_w && frame.height() == target_h {
        return frame.clone();
    }
    let mut out =
        ImageBuf::new_zeroed(target_w, target_h, PixelFormat::Bgra8Straight).unwrap();
    let copy_w = frame.width().min(target_w) as usize;
    let copy_h = frame.height().min(target_h);
    let bpp = frame.format().bytes_per_pixel();
    for y in 0..copy_h {
        let srow = frame.row(y);
        let drow = out.row_mut(y);
        for x in 0..copy_w {
            let so = x * bpp;
            let doff = x * 4;
            drow[doff] = srow[so];
            drow[doff + 1] = srow[so + 1];
            drow[doff + 2] = srow[so + 2];
            drow[doff + 3] = 255;
        }
    }
    out
}

fn mux_animated_webp(
    width: u32,
    height: u32,
    delay_ms: u32,
    single_riff_frames: &[Vec<u8>],
) -> Vec<u8> {
    let mut body = Vec::new();
    body.extend_from_slice(b"WEBP");

    // VP8X chunk (10 bytes): flags (animation 0x02 | alpha 0x10), reserved(3), canvas_w-1(3), canvas_h-1(3)
    body.extend_from_slice(b"VP8X");
    body.extend_from_slice(&10u32.to_le_bytes());
    body.extend_from_slice(&[0x12, 0x00, 0x00, 0x00]);
    let w_m1 = width.saturating_sub(1);
    let h_m1 = height.saturating_sub(1);
    body.extend_from_slice(&[
        (w_m1 & 0xFF) as u8,
        ((w_m1 >> 8) & 0xFF) as u8,
        ((w_m1 >> 16) & 0xFF) as u8,
    ]);
    body.extend_from_slice(&[
        (h_m1 & 0xFF) as u8,
        ((h_m1 >> 8) & 0xFF) as u8,
        ((h_m1 >> 16) & 0xFF) as u8,
    ]);

    // ANIM chunk (6 bytes): bg color BGRA(4) + loop count(2, 0 = infinite)
    body.extend_from_slice(b"ANIM");
    body.extend_from_slice(&6u32.to_le_bytes());
    body.extend_from_slice(&[0, 0, 0, 0, 0, 0]);

    let dur24 = delay_ms.clamp(1, 0x00FF_FFFF);
    for single in single_riff_frames {
        // single[12..] 是完整的 `VP8L <len> <payload> [pad]` 子块
        let frame_subchunk = &single[12..];
        let anmf_payload_len = 16 + frame_subchunk.len();
        body.extend_from_slice(b"ANMF");
        body.extend_from_slice(&(anmf_payload_len as u32).to_le_bytes());
        // x_offset/2 (3B), y_offset/2 (3B), w-1 (3B), h-1 (3B), duration (3B), flags (1B: 0x02 dispose=bg, no-blend)
        body.extend_from_slice(&[0, 0, 0, 0, 0, 0]);
        body.extend_from_slice(&[
            (w_m1 & 0xFF) as u8,
            ((w_m1 >> 8) & 0xFF) as u8,
            ((w_m1 >> 16) & 0xFF) as u8,
        ]);
        body.extend_from_slice(&[
            (h_m1 & 0xFF) as u8,
            ((h_m1 >> 8) & 0xFF) as u8,
            ((h_m1 >> 16) & 0xFF) as u8,
        ]);
        body.extend_from_slice(&[
            (dur24 & 0xFF) as u8,
            ((dur24 >> 8) & 0xFF) as u8,
            ((dur24 >> 16) & 0xFF) as u8,
            0x02,
        ]);
        body.extend_from_slice(frame_subchunk);
        if !anmf_payload_len.is_multiple_of(2) {
            body.push(0);
        }
    }

    let mut out = Vec::with_capacity(8 + body.len());
    out.extend_from_slice(b"RIFF");
    out.extend_from_slice(&(body.len() as u32).to_le_bytes());
    out.extend_from_slice(&body);
    out
}

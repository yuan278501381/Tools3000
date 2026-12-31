//! 演播室导出真实媒体编解码管线（GIF / WebP / PNG / Media Foundation MP4+AAC / 动态 FFmpeg WebM VP9+Opus）。
//!
//! 架构红线：
//! - 严禁静态链接 FFmpeg 或冷启静态导入 `mfplat.dll` / `mfreadwrite.dll`；
//! - 所有 Media Foundation API 经 `LoadLibraryExW(..., LOAD_LIBRARY_SEARCH_SYSTEM32)` 按需惰性解析；
//! - MP4/HEVC 优先走 `MfD3d11Encoder` 硬件通道（含原生 AAC 48kHz 立体声音轨），缺失硬件 MFT 或硬件不支持音频时
//!   无缝降级至支持 AAC 音轨的原生 `IMFSinkWriter`；
//! - `WebmVp9` 经 `FfmpegDynamicApi` 动态加载导出 `VP9 CQ + Opus`（缺失 DLL 返回明确可诊断错误，绝不崩溃）；
//! - 全格式先写同目录 `.tmp` 临时文件，封尾完成后原子重命名落盘；若目标被占用则自动追加 `_1`/`_2` 序号救援落盘。

use std::ffi::{CStr, c_void};
use std::fs::File;
use std::io::{BufReader, BufWriter, Write};
use std::mem::ManuallyDrop;
use std::path::{Path, PathBuf};
use std::sync::OnceLock;
use std::sync::atomic::{AtomicU64, Ordering};

use gif::{ColorOutput, DecodeOptions, DisposalMethod, Encoder as GifCrateEncoder, Frame as GifCrateFrame, Repeat as GifRepeat};
use image_webp::{ColorType as WebpColorType, WebPDecoder, WebPEncoder};
use t3k_capture_markup::decode_png_bytes_to_bgra;
use t3k_capture_record::constants::{
    MF_AAC_BITRATE_BYTES_PER_SEC, MF_HNS_PER_SECOND, MF_STARTUP_FULL, MF_STARTUP_LITE,
    MF_VERSION_WIN7_PLUS,
};
use t3k_capture_record::{
    GifPaletteOptimizer, MfD3d11Encoder, MfD3d11EncoderConfig, MfPixelFormat, MfVideoCodec,
    StudioExportFormat, StudioExportOptions, StudioExportQuality, convert_bgr_to_nv12_bt709,
};
use t3k_graphics::{ImageBuf, PixelFormat};

use crate::modes::studio_webm_mux::FfmpegWebmWriter;
use windows::Win32::Foundation::{HMODULE, RPC_E_CHANGED_MODE, S_FALSE, S_OK};
use windows::Win32::Media::MediaFoundation::{
    IMF2DBuffer, IMFAttributes, IMFByteStream, IMFMediaBuffer, IMFMediaType, IMFSample,
    IMFSinkWriter, IMFSourceReader, MF_ACCESSMODE_WRITE, MF_FILEFLAGS_NONE,
    MF_MT_AAC_AUDIO_PROFILE_LEVEL_INDICATION, MF_MT_AAC_PAYLOAD_TYPE,
    MF_MT_ALL_SAMPLES_INDEPENDENT, MF_MT_AUDIO_AVG_BYTES_PER_SECOND, MF_MT_AUDIO_BITS_PER_SAMPLE,
    MF_MT_AUDIO_NUM_CHANNELS, MF_MT_AUDIO_SAMPLES_PER_SECOND, MF_MT_AVG_BITRATE,
    MF_MT_DEFAULT_STRIDE, MF_MT_FRAME_RATE, MF_MT_FRAME_SIZE, MF_MT_INTERLACE_MODE,
    MF_MT_MAJOR_TYPE, MF_MT_PIXEL_ASPECT_RATIO, MF_MT_SUBTYPE, MF_OPENMODE_DELETE_IF_EXIST,
    MF_PD_DURATION, MF_READWRITE_ENABLE_HARDWARE_TRANSFORMS,
    MF_SOURCE_READER_ENABLE_VIDEO_PROCESSING, MF_SOURCE_READER_FIRST_VIDEO_STREAM,
    MF_SOURCE_READER_MEDIASOURCE, MF_SOURCE_READERF_ENDOFSTREAM, MF_TRANSCODE_CONTAINERTYPE,
    MFAudioFormat_AAC, MFAudioFormat_PCM, MFMediaType_Audio, MFMediaType_Video,
    MFSampleExtension_CleanPoint, MFTranscodeContainerType_MPEG4, MFVideoFormat_H264,
    MFVideoFormat_HEVC, MFVideoFormat_NV12, MFVideoFormat_RGB32, MFVideoInterlace_Progressive,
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
const STUDIO_AUDIO_SAMPLE_RATE: u32 = 48_000;
const STUDIO_AUDIO_CHANNELS: u32 = 2;
static TMP_FILE_COUNTER: AtomicU64 = AtomicU64::new(1);

// ── 原子临时文件构建与目标占用自动序号救援落盘 ────────────────────────────────

/// 在目标同目录构造唯一 `.tmp` 临时文件路径（确保与目标同卷，支持原子重命名）。
pub(crate) fn make_sibling_temp_path(final_path: &Path, tag: &str) -> PathBuf {
    let seq = TMP_FILE_COUNTER.fetch_add(1, Ordering::Relaxed);
    let stem = final_path
        .file_stem()
        .and_then(|s| s.to_str())
        .filter(|s| !s.is_empty())
        .unwrap_or("studio");
    let ext = final_path
        .extension()
        .and_then(|s| s.to_str())
        .filter(|s| !s.is_empty())
        .unwrap_or("bin");
    final_path.with_file_name(format!(".{stem}.{tag}_{}_{seq}.tmp.{ext}", std::process::id()))
}

/// 将已完整封尾的同目录 `.tmp` 文件原子重命名至 `final_path`；
/// 若目标文件被播放器/外部进程占用导致替换失败，自动尝试追加 `_1`/`_2`...`_99` 序号救援落盘，绝不白费渲染！
pub(crate) fn commit_temp_output_atomically_or_rescue(
    temp_path: &Path,
    final_path: &Path,
) -> Result<PathBuf, String> {
    if let Some(parent) = final_path.parent()
        && !parent.as_os_str().is_empty()
    {
        let _ = std::fs::create_dir_all(parent);
    }

    if try_atomic_replace(temp_path, final_path).is_ok() {
        return Ok(final_path.to_path_buf());
    }

    // 目标文件被占用：顺序尝试 `<stem>_1.<ext>`, `<stem>_2.<ext>` ... 救援落盘
    let stem = final_path
        .file_stem()
        .and_then(|s| s.to_str())
        .filter(|s| !s.is_empty())
        .unwrap_or("studio_export");
    let ext = final_path
        .extension()
        .and_then(|s| s.to_str())
        .filter(|s| !s.is_empty());

    let mut last_err = String::new();
    for idx in 1..=99u32 {
        let rescue_name = match ext {
            Some(e) => format!("{stem}_{idx}.{e}"),
            None => format!("{stem}_{idx}"),
        };
        let rescue_path = final_path.with_file_name(rescue_name);
        if rescue_path.exists() {
            continue;
        }
        match try_atomic_replace(temp_path, &rescue_path) {
            Ok(()) => return Ok(rescue_path),
            Err(e) => last_err = e,
        }
    }

    let _ = std::fs::remove_file(temp_path);
    Err(format!(
        "atomic_commit_and_rescue_failed(target={}): {last_err}",
        final_path.display()
    ))
}

#[cfg(windows)]
fn try_atomic_replace(temp_path: &Path, dest_path: &Path) -> Result<(), String> {
    use windows::Win32::Storage::FileSystem::{
        MOVEFILE_REPLACE_EXISTING, MOVEFILE_WRITE_THROUGH, MoveFileExW,
    };
    let w_src = wide_null(&temp_path.to_string_lossy());
    let w_dst = wide_null(&dest_path.to_string_lossy());
    unsafe {
        MoveFileExW(
            PCWSTR(w_src.as_ptr()),
            PCWSTR(w_dst.as_ptr()),
            MOVEFILE_REPLACE_EXISTING | MOVEFILE_WRITE_THROUGH,
        )
    }
    .map_err(|e| format!("MoveFileExW failed: {e}"))
}

#[cfg(not(windows))]
fn try_atomic_replace(temp_path: &Path, dest_path: &Path) -> Result<(), String> {
    std::fs::rename(temp_path, dest_path).map_err(|e| e.to_string())
}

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

pub(crate) struct DynamicMfApi {
    pub(crate) loaded: bool,
    pub(crate) mf_startup: Option<FnMfStartup>,
    pub(crate) mf_shutdown: Option<FnMfShutdown>,
    pub(crate) mf_create_attributes: Option<FnMfCreateAttributes>,
    pub(crate) mf_create_media_type: Option<FnMfCreateMediaType>,
    pub(crate) mf_create_sample: Option<FnMfCreateSample>,
    pub(crate) mf_create_memory_buffer: Option<FnMfCreateMemoryBuffer>,
    pub(crate) mf_create_file: Option<FnMfCreateFile>,
    pub(crate) mf_create_source_reader_from_url: Option<FnMfCreateSourceReaderFromUrl>,
    pub(crate) mf_create_sink_writer_from_url: Option<FnMfCreateSinkWriterFromUrl>,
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
    pub(crate) fn get() -> &'static Self {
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

pub(crate) struct ScopedMfSession {
    com_owned: bool,
    mf_owned: bool,
}

impl ScopedMfSession {
    pub(crate) fn start() -> Result<Self, String> {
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

pub(crate) struct OwnedPropVar(pub(crate) PROPVARIANT);
impl Drop for OwnedPropVar {
    fn drop(&mut self) {
        unsafe {
            let _ = PropVariantClear(&mut self.0);
        }
    }
}

pub(crate) fn wide_null(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

#[inline]
pub(crate) fn pack_u32_pair(hi: u32, lo: u32) -> u64 {
    ((hi as u64) << 32) | (lo as u64)
}

#[inline]
pub(crate) fn unpack_u32_pair(v: u64) -> (u32, u32) {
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
        let header = std::fs::read(path).map_err(|e| format!("read_raw_input_failed:{e}"))?;
        if header.len() < 8 {
            return Err("raw_input_file_too_small".to_string());
        }

        if header.starts_with(b"GIF89a") || header.starts_with(b"GIF87a") {
            return Self::decode_gif_file(path);
        }
        if header.len() >= 12 && &header[0..4] == b"RIFF" && &header[8..12] == b"WEBP" {
            return Self::decode_webp_file(path);
        }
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

// ── 真实有声视频/动图编码器（GIF89a / Animated WebP / MP4+AAC / WebM VP9+Opus）──

pub(crate) struct MfHybridMp4Writer {
    width: u32,
    height: u32,
    fps: u32,
    temp_path: PathBuf,
    final_path: PathBuf,
    byte_stream: Option<IMFByteStream>,
    sink_writer: Option<IMFSinkWriter>,
    video_stream_index: u32,
    audio_stream_index: Option<u32>,
    last_pts: i64,
    last_audio_pts: i64,
    y_buf: Vec<u8>,
    uv_buf: Vec<u8>,
    pcm_scratch: Vec<i16>,
    // 必须放在最后字段，确保先释放 sink_writer / byte_stream 再执行 MFShutdown / CoUninitialize
    _session: ScopedMfSession,
}

impl MfHybridMp4Writer {
    pub(crate) fn open(
        codec: MfVideoCodec,
        width: u32,
        height: u32,
        fps: u32,
        bitrate_bps: u64,
        enable_audio: bool,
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
        let temp_path = make_sibling_temp_path(final_path, "mf_mp4");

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

        // 1. 视频输出流 (H.264 / HEVC)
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

        // 2. 可选原生 AAC 48kHz 立体声音轨
        let mut audio_stream_index = None;
        if enable_audio {
            let mut raw_out_audio: *mut c_void = std::ptr::null_mut();
            let mut raw_in_audio: *mut c_void = std::ptr::null_mut();
            if unsafe { create_type(&mut raw_out_audio) }.is_ok()
                && !raw_out_audio.is_null()
                && unsafe { create_type(&mut raw_in_audio) }.is_ok()
                && !raw_in_audio.is_null()
            {
                let out_audio: IMFMediaType = unsafe { IMFMediaType::from_raw(raw_out_audio) };
                let in_audio: IMFMediaType = unsafe { IMFMediaType::from_raw(raw_in_audio) };
                let block_align = STUDIO_AUDIO_CHANNELS * 2;
                unsafe {
                    let _ = out_audio.SetGUID(&MF_MT_MAJOR_TYPE, &MFMediaType_Audio);
                    let _ = out_audio.SetGUID(&MF_MT_SUBTYPE, &MFAudioFormat_AAC);
                    let _ = out_audio.SetUINT32(&MF_MT_AUDIO_BITS_PER_SAMPLE, 16);
                    let _ = out_audio
                        .SetUINT32(&MF_MT_AUDIO_SAMPLES_PER_SECOND, STUDIO_AUDIO_SAMPLE_RATE);
                    let _ = out_audio.SetUINT32(&MF_MT_AUDIO_NUM_CHANNELS, STUDIO_AUDIO_CHANNELS);
                    let _ = out_audio.SetUINT32(
                        &MF_MT_AUDIO_AVG_BYTES_PER_SECOND,
                        MF_AAC_BITRATE_BYTES_PER_SEC,
                    );
                    let _ = out_audio.SetUINT32(&MF_MT_AAC_PAYLOAD_TYPE, 0);
                    let _ = out_audio.SetUINT32(&MF_MT_AAC_AUDIO_PROFILE_LEVEL_INDICATION, 0x29);

                    let _ = in_audio.SetGUID(&MF_MT_MAJOR_TYPE, &MFMediaType_Audio);
                    let _ = in_audio.SetGUID(&MF_MT_SUBTYPE, &MFAudioFormat_PCM);
                    let _ = in_audio.SetUINT32(&MF_MT_AUDIO_BITS_PER_SAMPLE, 16);
                    let _ = in_audio
                        .SetUINT32(&MF_MT_AUDIO_SAMPLES_PER_SECOND, STUDIO_AUDIO_SAMPLE_RATE);
                    let _ = in_audio.SetUINT32(&MF_MT_AUDIO_NUM_CHANNELS, STUDIO_AUDIO_CHANNELS);
                    let _ = in_audio.SetUINT32(&MF_MT_ALL_SAMPLES_INDEPENDENT, 1);
                    let _ = in_audio.SetUINT32(
                        &MF_MT_AUDIO_AVG_BYTES_PER_SECOND,
                        STUDIO_AUDIO_SAMPLE_RATE * block_align,
                    );
                }
                let a_idx = unsafe { sink_writer.AddStream(&out_audio) }.map_err(|e| {
                    format!("mf_add_audio_stream_failed:0x{:08X}", e.code().0 as u32)
                })?;
                unsafe { sink_writer.SetInputMediaType(a_idx, &in_audio, None) }.map_err(|e| {
                    format!("mf_set_audio_input_type_failed:0x{:08X}", e.code().0 as u32)
                })?;
                audio_stream_index = Some(a_idx);
            }
        }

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
            audio_stream_index,
            last_pts: -1,
            last_audio_pts: -1,
            y_buf: vec![0u8; (width as usize) * (height as usize)],
            uv_buf: vec![0u8; (width as usize) * ((height as usize) / 2)],
            pcm_scratch: Vec::new(),
        })
    }

    pub(crate) fn write_frame(&mut self, frame: &ImageBuf, frame_idx: i64) -> Result<(), String> {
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

    pub(crate) fn write_audio_samples(
        &mut self,
        interleaved_f32: &[f32],
        nb_samples: u32,
        channels: u32,
        pts_samples: i64,
    ) -> Result<(), String> {
        let Some(audio_idx) = self.audio_stream_index else {
            return Ok(());
        };
        let sink_writer = self
            .sink_writer
            .as_ref()
            .ok_or_else(|| "mf_sink_writer_closed".to_string())?;
        if nb_samples == 0 || channels != STUDIO_AUDIO_CHANNELS {
            return Ok(());
        }
        let total = (nb_samples as usize) * (channels as usize);
        if interleaved_f32.len() < total {
            return Err("mf_audio_pcm_truncated".to_string());
        }

        let safe_pts = if self.last_audio_pts >= 0 && pts_samples < self.last_audio_pts {
            self.last_audio_pts
        } else {
            pts_samples
        };
        self.last_audio_pts = safe_pts + (nb_samples as i64);

        self.pcm_scratch.resize(total, 0);
        for (dst, &src) in self.pcm_scratch.iter_mut().zip(interleaved_f32.iter().take(total)) {
            let c = if src.is_finite() { src.clamp(-1.0, 1.0) } else { 0.0 };
            *dst = (c * 32767.0).round() as i16;
        }

        let byte_count = (total * std::mem::size_of::<i16>()) as u32;
        let api = DynamicMfApi::get();
        let create_buf = api.mf_create_memory_buffer.ok_or("mf_create_buf_missing")?;
        let create_sample = api.mf_create_sample.ok_or("mf_create_sample_missing")?;

        let mut raw_buf: *mut c_void = std::ptr::null_mut();
        let hr = unsafe { create_buf(byte_count, &mut raw_buf) };
        if hr.is_err() || raw_buf.is_null() {
            return Err(format!("mf_alloc_audio_buf_failed:0x{:08X}", hr.0 as u32));
        }
        let mb: IMFMediaBuffer = unsafe { IMFMediaBuffer::from_raw(raw_buf) };
        let mut dst_ptr: *mut u8 = std::ptr::null_mut();
        let mut max_len = 0u32;
        unsafe { mb.Lock(&mut dst_ptr, Some(&mut max_len), None) }
            .map_err(|e| format!("mf_lock_audio_buf_failed:0x{:08X}", e.code().0 as u32))?;
        if dst_ptr.is_null() || max_len < byte_count {
            let _ = unsafe { mb.Unlock() };
            return Err("mf_audio_buf_too_small".to_string());
        }
        unsafe {
            std::ptr::copy_nonoverlapping(
                self.pcm_scratch.as_ptr().cast::<u8>(),
                dst_ptr,
                byte_count as usize,
            );
            let _ = mb.Unlock();
            let _ = mb.SetCurrentLength(byte_count);
        }

        let mut raw_sample: *mut c_void = std::ptr::null_mut();
        let hr = unsafe { create_sample(&mut raw_sample) };
        if hr.is_err() || raw_sample.is_null() {
            return Err(format!("mf_create_audio_sample_failed:0x{:08X}", hr.0 as u32));
        }
        let sample: IMFSample = unsafe { IMFSample::from_raw(raw_sample) };
        let sample_time = (safe_pts * MF_HNS_PER_SECOND) / (STUDIO_AUDIO_SAMPLE_RATE as i64);
        let sample_dur =
            ((nb_samples as i64) * MF_HNS_PER_SECOND) / (STUDIO_AUDIO_SAMPLE_RATE as i64);
        unsafe {
            sample
                .AddBuffer(&mb)
                .map_err(|e| format!("mf_audio_add_buf_failed:0x{:08X}", e.code().0 as u32))?;
            let _ = sample.SetSampleTime(sample_time);
            let _ = sample.SetSampleDuration(sample_dur.max(1));
            sink_writer
                .WriteSample(audio_idx, &sample)
                .map_err(|e| format!("mf_write_audio_sample_failed:0x{:08X}", e.code().0 as u32))?;
        }
        Ok(())
    }

    pub(crate) fn finalize(mut self) -> Result<PathBuf, String> {
        let fin_res = if let Some(sw) = self.sink_writer.as_ref() {
            unsafe { sw.Finalize() }
                .map_err(|e| format!("mf_finalize_failed:0x{:08X}", e.code().0 as u32))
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
        commit_temp_output_atomically_or_rescue(&self.temp_path, &self.final_path)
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

/// 写带合法 GCE 透明帧间差分与脏矩形裁剪的高效 GIF89a 文件到 `dest_path`。
pub(crate) fn write_gif_with_2pass_delta(
    frames: &[ImageBuf],
    width: u32,
    height: u32,
    delay_cs: u16,
    loop_count: i32,
    enable_dithering: bool,
    dest_path: &Path,
) -> Result<u64, String> {
    if frames.is_empty() {
        return Err("gif_no_frames_to_encode".to_string());
    }
    let w16 = u16::try_from(width).map_err(|_| "gif_width_overflow".to_string())?;
    let h16 = u16::try_from(height).map_err(|_| "gif_height_overflow".to_string())?;

    // 2-pass 多帧均匀采样直方图（最多采样 48 帧兼顾色彩全面性与速度）
    let mut opt = GifPaletteOptimizer::new(true, enable_dithering, true);
    opt.reset_histogram();
    let stride = (frames.len() / 48).max(1);
    for (idx, f) in frames.iter().enumerate() {
        if idx == 0 || idx + 1 == frames.len() || idx.is_multiple_of(stride) {
            opt.accumulate_histogram(f);
        }
    }
    opt.finalize_palette_from_histogram();

    let mut gct = Vec::with_capacity(256 * 3);
    for i in 0..256 {
        gct.push(opt.palette_r[i]);
        gct.push(opt.palette_g[i]);
        gct.push(opt.palette_b[i]);
    }

    if let Some(parent) = dest_path.parent()
        && !parent.as_os_str().is_empty()
    {
        let _ = std::fs::create_dir_all(parent);
    }

    let mut encoded = Vec::with_capacity(frames.len() * 1024 + 1024);
    {
        let mut enc = GifCrateEncoder::new(&mut encoded, w16, h16, &gct)
            .map_err(|e| format!("gif_encoder_init_failed:{e}"))?;
        if loop_count == 0 {
            let _ = enc.set_repeat(GifRepeat::Infinite);
        } else if loop_count > 0 {
            let _ = enc.set_repeat(GifRepeat::Finite((loop_count as u32).min(u16::MAX as u32) as u16));
        }

        for (idx, f) in frames.iter().enumerate() {
            let q = opt
                .quantize_frame(f)
                .ok_or_else(|| "gif_quantize_failed".to_string())?;
            let (left, top, fw, fh, sub_buf) = if idx == 0 {
                (0u16, 0u16, w16, h16, q.indices)
            } else {
                let dl = q.dirty_left.min(width.saturating_sub(1));
                let dt = q.dirty_top.min(height.saturating_sub(1));
                let dr = q.dirty_right.clamp(dl + 1, width);
                let db = q.dirty_bottom.clamp(dt + 1, height);
                let sub_w = (dr - dl) as usize;
                let sub_h = (db - dt) as usize;
                let mut cropped = Vec::with_capacity(sub_w * sub_h);
                for y in dt..db {
                    let row_start = (y as usize) * (width as usize) + (dl as usize);
                    cropped.extend_from_slice(&q.indices[row_start..row_start + sub_w]);
                }
                (dl as u16, dt as u16, sub_w as u16, sub_h as u16, cropped)
            };

            let mut gf = GifCrateFrame::from_indexed_pixels(fw, fh, sub_buf, if idx == 0 { None } else { Some(255) });
            gf.left = left;
            gf.top = top;
            gf.delay = delay_cs;
            gf.dispose = DisposalMethod::Keep;
            enc.write_frame(&gf)
                .map_err(|e| format!("gif_write_frame_failed:{e}"))?;
        }
    }

    std::fs::write(dest_path, &encoded).map_err(|e| format!("write_gif_temp_failed:{e}"))?;
    Ok(encoded.len() as u64)
}

pub(crate) struct StreamingGifState {
    optimizer: GifPaletteOptimizer,
    encoder: GifCrateEncoder<BufWriter<File>>,
    frames_written: u64,
}

impl StreamingGifState {
    fn open(
        width: u32,
        height: u32,
        loop_count: i32,
        enable_dithering: bool,
        warmup_frames: &[ImageBuf],
        dest_path: &Path,
    ) -> Result<Self, String> {
        let w16 = u16::try_from(width).map_err(|_| "gif_width_overflow".to_string())?;
        let h16 = u16::try_from(height).map_err(|_| "gif_height_overflow".to_string())?;
        let mut optimizer = GifPaletteOptimizer::new(true, enable_dithering, true);
        optimizer.reset_histogram();
        let stride = (warmup_frames.len() / 48).max(1);
        for (idx, f) in warmup_frames.iter().enumerate() {
            if idx == 0 || idx + 1 == warmup_frames.len() || idx.is_multiple_of(stride) {
                optimizer.accumulate_histogram(f);
            }
        }
        optimizer.finalize_palette_from_histogram();

        let mut gct = Vec::with_capacity(256 * 3);
        for i in 0..256 {
            gct.push(optimizer.palette_r[i]);
            gct.push(optimizer.palette_g[i]);
            gct.push(optimizer.palette_b[i]);
        }
        if let Some(parent) = dest_path.parent()
            && !parent.as_os_str().is_empty()
        {
            let _ = std::fs::create_dir_all(parent);
        }
        let file = File::create(dest_path).map_err(|e| format!("gif_temp_create_failed:{e}"))?;
        let mut encoder = GifCrateEncoder::new(BufWriter::new(file), w16, h16, &gct)
            .map_err(|e| format!("gif_encoder_init_failed:{e}"))?;
        if loop_count == 0 {
            let _ = encoder.set_repeat(GifRepeat::Infinite);
        } else if loop_count > 0 {
            let _ = encoder
                .set_repeat(GifRepeat::Finite((loop_count as u32).min(u16::MAX as u32) as u16));
        }
        Ok(Self {
            optimizer,
            encoder,
            frames_written: 0,
        })
    }

    fn push_frame(&mut self, frame: &ImageBuf, width: u32, height: u32, delay_cs: u16) -> Result<(), String> {
        let q = self
            .optimizer
            .quantize_frame(frame)
            .ok_or_else(|| "gif_quantize_failed".to_string())?;
        let is_first = self.frames_written == 0;
        let (left, top, fw, fh, sub_buf) = if is_first {
            (0u16, 0u16, width as u16, height as u16, q.indices)
        } else {
            let dl = q.dirty_left.min(width.saturating_sub(1));
            let dt = q.dirty_top.min(height.saturating_sub(1));
            let dr = q.dirty_right.clamp(dl + 1, width);
            let db = q.dirty_bottom.clamp(dt + 1, height);
            let sub_w = (dr - dl) as usize;
            let sub_h = (db - dt) as usize;
            let mut cropped = Vec::with_capacity(sub_w * sub_h);
            for y in dt..db {
                let row_start = (y as usize) * (width as usize) + (dl as usize);
                cropped.extend_from_slice(&q.indices[row_start..row_start + sub_w]);
            }
            (dl as u16, dt as u16, sub_w as u16, sub_h as u16, cropped)
        };
        let mut gf = GifCrateFrame::from_indexed_pixels(
            fw,
            fh,
            sub_buf,
            if is_first { None } else { Some(255) },
        );
        gf.left = left;
        gf.top = top;
        gf.delay = delay_cs;
        gf.dispose = DisposalMethod::Keep;
        self.encoder
            .write_frame(&gf)
            .map_err(|e| format!("gif_write_frame_failed:{e}"))?;
        self.frames_written += 1;
        Ok(())
    }

    fn finish(self) -> Result<(), String> {
        let mut bw = self
            .encoder
            .into_inner()
            .map_err(|e| format!("gif_finalize_flush_failed:{e}"))?;
        bw.flush().map_err(|e| format!("gif_bufwriter_flush_failed:{e}"))
    }
}

pub(crate) enum StudioVideoEncoder {
    Gif {
        width: u32,
        height: u32,
        delay_cs: u16,
        loop_count: i32,
        enable_dithering: bool,
        temp_path: PathBuf,
        final_path: PathBuf,
        frames: Vec<ImageBuf>,
        streaming: Option<Box<StreamingGifState>>,
    },
    AnimatedWebp {
        width: u32,
        height: u32,
        frame_delay_ms: u32,
        temp_path: PathBuf,
        final_path: PathBuf,
        vp8l_chunks: Vec<Vec<u8>>,
    },
    MfHardwareMp4 {
        inner: Box<MfD3d11Encoder>,
        codec: MfVideoCodec,
        fps: u32,
        bitrate_bps: u64,
        enable_audio: bool,
        temp_path: PathBuf,
        final_path: PathBuf,
        width: u32,
        height: u32,
    },
    MfHybridMp4(Box<MfHybridMp4Writer>),
    FfmpegWebm(Box<FfmpegWebmWriter>),
}

impl StudioVideoEncoder {
    /// 判断当前封装编码器是否原生支持 VFR 静态帧跳帧（仅 FFmpeg `libvpx-vp9` 支持；硬件 MFT 必须保持 CFR）。
    pub(crate) const fn supports_vfr(&self) -> bool {
        matches!(self, Self::FfmpegWebm(_))
    }

    pub(crate) fn create(
        width: u32,
        height: u32,
        opts: &StudioExportOptions,
        output_path: &Path,
        enable_audio: bool,
    ) -> Result<Self, String> {
        let fps = opts.fps.clamp(1, 60);
        match opts.format {
            StudioExportFormat::GifWeChat | StudioExportFormat::GifHd => {
                let delay_cs = (100 / fps.clamp(1, 50)).max(2) as u16;
                let enable_dithering = opts.quality != StudioExportQuality::Compact;
                Ok(Self::Gif {
                    width,
                    height,
                    delay_cs,
                    loop_count: opts.gif_loop_count,
                    enable_dithering,
                    temp_path: make_sibling_temp_path(output_path, "gif"),
                    final_path: output_path.to_path_buf(),
                    frames: Vec::new(),
                    streaming: None,
                })
            }
            StudioExportFormat::WebpAnimated => Ok(Self::AnimatedWebp {
                width,
                height,
                frame_delay_ms: (1000 / fps).max(16),
                temp_path: make_sibling_temp_path(output_path, "webp"),
                final_path: output_path.to_path_buf(),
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

                // 优先尝试硬件 D3D11 + MF 编码器（启用原生 AAC 音轨）；
                // 若硬件编码器不可用、分辨率过小或硬件初始化静默关闭了音频，无缝切换支持 AAC 的原生 MF SinkWriter！
                if even_w >= 160 && even_h >= 120 {
                    if let Some(parent) = output_path.parent()
                        && !parent.as_os_str().is_empty()
                    {
                        let _ = std::fs::create_dir_all(parent);
                    }
                    let hw_temp = make_sibling_temp_path(output_path, "hw_mp4");
                    let mut hw = Box::new(MfD3d11Encoder::new());
                    let cfg = MfD3d11EncoderConfig {
                        codec,
                        width: even_w,
                        height: even_h,
                        fps,
                        bitrate_bps,
                        enable_audio,
                        audio_sample_rate: STUDIO_AUDIO_SAMPLE_RATE,
                        audio_channels: STUDIO_AUDIO_CHANNELS,
                        output_path_utf8: hw_temp.to_string_lossy().into_owned(),
                    };
                    if hw.initialize(cfg).is_ok() && (!enable_audio || hw.is_audio_enabled()) {
                        return Ok(Self::MfHardwareMp4 {
                            inner: hw,
                            codec,
                            fps,
                            bitrate_bps,
                            enable_audio,
                            temp_path: hw_temp,
                            final_path: output_path.to_path_buf(),
                            width: even_w,
                            height: even_h,
                        });
                    }
                    hw.abort_and_close();
                    let _ = std::fs::remove_file(&hw_temp);
                }

                let writer = MfHybridMp4Writer::open(
                    codec,
                    even_w,
                    even_h,
                    fps,
                    bitrate_bps,
                    enable_audio,
                    output_path,
                )?;
                Ok(Self::MfHybridMp4(Box::new(writer)))
            }
            StudioExportFormat::WebmVp9 => {
                let even_w = (width & !1).max(16);
                let even_h = (height & !1).max(16);
                let writer = FfmpegWebmWriter::open(
                    even_w,
                    even_h,
                    fps,
                    opts.quality,
                    enable_audio,
                    output_path,
                )?;
                Ok(Self::FfmpegWebm(Box::new(writer)))
            }
        }
    }

    pub(crate) fn push_frame(&mut self, frame: ImageBuf, frame_idx: i64) -> Result<(), String> {
        match self {
            Self::Gif {
                width,
                height,
                delay_cs,
                loop_count,
                enable_dithering,
                temp_path,
                frames,
                streaming,
                ..
            } => {
                if let Some(st) = streaming.as_deref_mut() {
                    return st.push_frame(&frame, *width, *height, *delay_cs);
                }
                frames.push(frame);
                // 超过 90 帧自动锁定 2-pass 全局 255 色调色板并切换流式脏矩形写盘，防长视频 OOM
                if frames.len() >= 90 {
                    let mut st = StreamingGifState::open(
                        *width,
                        *height,
                        *loop_count,
                        *enable_dithering,
                        frames,
                        temp_path,
                    )?;
                    for f in frames.drain(..) {
                        st.push_frame(&f, *width, *height, *delay_cs)?;
                    }
                    *streaming = Some(Box::new(st));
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
                enable_audio,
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
                    let codec = *codec;
                    let w = *width;
                    let h = *height;
                    let fps = *fps;
                    let bps = *bitrate_bps;
                    let audio = *enable_audio;
                    let fin = final_path.clone();
                    let tmp = temp_path.clone();
                    inner.abort_and_close();
                    let _ = std::fs::remove_file(&tmp);
                    let mut fallback =
                        MfHybridMp4Writer::open(codec, w, h, fps, bps, audio, &fin)?;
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
            Self::FfmpegWebm(writer) => writer.write_frame(&frame, frame_idx),
        }
    }

    /// 向支持音轨的封装编码器推送交错 48kHz 立体声 f32 PCM 块（自动按 1024 帧分片喂送）。
    pub(crate) fn push_audio_chunk(
        &mut self,
        interleaved_f32: &[f32],
        pts_samples: i64,
    ) -> Result<(), String> {
        let ch = STUDIO_AUDIO_CHANNELS as usize;
        let total_frames = interleaved_f32.len() / ch;
        if total_frames == 0 {
            return Ok(());
        }
        const CHUNK_FRAMES: usize = 1024;
        let mut cursor = 0usize;
        while cursor < total_frames {
            let n = (total_frames - cursor).min(CHUNK_FRAMES);
            let slice = &interleaved_f32[cursor * ch..(cursor + n) * ch];
            let chunk_pts = pts_samples + (cursor as i64);
            match self {
                Self::MfHardwareMp4 { inner, .. } => {
                    if !inner.write_audio_samples(slice, n as u32, STUDIO_AUDIO_CHANNELS, chunk_pts)
                    {
                        return Err("mf_hw_write_audio_samples_failed".to_string());
                    }
                }
                Self::MfHybridMp4(writer) => {
                    writer.write_audio_samples(slice, n as u32, STUDIO_AUDIO_CHANNELS, chunk_pts)?;
                }
                Self::FfmpegWebm(writer) => {
                    writer.write_audio_samples(slice, n as u32, STUDIO_AUDIO_CHANNELS, chunk_pts)?;
                }
                Self::Gif { .. } | Self::AnimatedWebp { .. } => {}
            }
            cursor += n;
        }
        Ok(())
    }

    pub(crate) fn finalize(self) -> Result<PathBuf, String> {
        match self {
            Self::Gif {
                width,
                height,
                delay_cs,
                loop_count,
                enable_dithering,
                temp_path,
                final_path,
                frames,
                streaming,
            } => {
                if let Some(st) = streaming {
                    st.finish()?;
                } else {
                    write_gif_with_2pass_delta(
                        &frames,
                        width,
                        height,
                        delay_cs,
                        loop_count,
                        enable_dithering,
                        &temp_path,
                    )?;
                }
                commit_temp_output_atomically_or_rescue(&temp_path, &final_path)
            }
            Self::AnimatedWebp {
                width,
                height,
                frame_delay_ms,
                temp_path,
                final_path,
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
                if let Some(parent) = temp_path.parent()
                    && !parent.as_os_str().is_empty()
                {
                    let _ = std::fs::create_dir_all(parent);
                }
                std::fs::write(&temp_path, &out_bytes)
                    .map_err(|e| format!("write_webp_temp_failed:{e}"))?;
                commit_temp_output_atomically_or_rescue(&temp_path, &final_path)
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
                commit_temp_output_atomically_or_rescue(&temp_path, &final_path)
            }
            Self::MfHybridMp4(writer) => writer.finalize(),
            Self::FfmpegWebm(writer) => writer.finalize(),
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

pub(crate) fn crop_or_pad_even_frame(frame: &ImageBuf, target_w: u32, target_h: u32) -> ImageBuf {
    if frame.width() == target_w && frame.height() == target_h {
        return frame.clone();
    }
    let mut out = ImageBuf::new_zeroed(target_w, target_h, PixelFormat::Bgra8Straight).unwrap();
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

    body.extend_from_slice(b"ANIM");
    body.extend_from_slice(&6u32.to_le_bytes());
    body.extend_from_slice(&[0, 0, 0, 0, 0, 0]);

    let dur24 = delay_ms.clamp(1, 0x00FF_FFFF);
    for single in single_riff_frames {
        let frame_subchunk = &single[12..];
        let anmf_payload_len = 16 + frame_subchunk.len();
        body.extend_from_slice(b"ANMF");
        body.extend_from_slice(&(anmf_payload_len as u32).to_le_bytes());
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

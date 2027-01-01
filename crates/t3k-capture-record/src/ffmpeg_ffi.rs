//! 极薄安全 FFmpeg C-ABI 动态绑定层（0 静态链接 FFmpeg，仅按需动态加载）。
//!
//! 架构红线：
//! 1. **主进程零链接 FFmpeg**：不引入任何 `libavcodec` / `libavformat` / `libswscale` 静态链接库或 `#[link]`，
//!    全部符号仅在 `Tools3000_MediaWorker.exe` 运行期按需 `LoadLibraryExW` 动态加载，DLL 缺失时优雅降级纯 MF；
//! 2. **编译期根治 `#556` `394x64` 极扁录屏堆损坏 (`0xc0000374`)**：
//!    `SafeSwsScaler` 全部 `sws_scale` 入口**在类型系统层面只接受 `t3k_graphics::image_buf::AlignedSwsBuffer` /
//!    `SwsPreparedView`**（64B 首址对齐 + 64B 行步长对齐 + 尾部 `>= 128B` 清零安全垫），绝不暴露裸原始字节切片。

use std::ffi::{CStr, CString, c_char, c_int, c_void};
use std::path::{Path, PathBuf};
use std::sync::OnceLock;

#[cfg(feature = "full")]
use t3k_graphics::{AlignedSwsBuffer, PixelFormat, SWS_ROW_ALIGNMENT, SWS_TAIL_PADDING_BYTES, SwsPreparedView};
use t3k_logging::t3k_info;
use windows::Win32::Foundation::HMODULE;
use windows::Win32::System::LibraryLoader::{
    GetProcAddress, LOAD_LIBRARY_SEARCH_DEFAULT_DIRS, LOAD_LIBRARY_SEARCH_DLL_LOAD_DIR,
    LoadLibraryExW,
};
use windows::core::{PCSTR, PCWSTR};

/// `libswscale` 常用像素格式常量（与 FFmpeg `AVPixelFormat` ABI 严格一致）。
#[repr(i32)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AvPixelFormat {
    None = -1,
    Yuv420p = 0,
    Bgr24 = 3,
    Nv12 = 23,
    Bgra = 28,
}

/// `libswscale` 缩放滤波标志。
pub const SWS_BILINEAR: c_int = 2;
pub const SWS_BICUBIC: c_int = 4;

/// `AVHWDeviceType` 枚举值（与 FFmpeg `libavutil/hwcontext.h` 严格对齐）。
pub const AV_HWDEVICE_TYPE_D3D11VA: c_int = 7;

/// FFmpeg 编码/复用 ABI 常量。
pub const AVIO_FLAG_WRITE: c_int = 2;
pub const AVFMT_NOFILE: c_int = 0x0001;
pub const AVFMT_GLOBALHEADER: c_int = 0x0040;
pub const AV_CODEC_FLAG_GLOBAL_HEADER: i64 = 1 << 22;
pub const AV_OPT_SEARCH_CHILDREN: c_int = 1;
pub const AV_PICTURE_TYPE_NONE: c_int = 0;
pub const AV_PICTURE_TYPE_I: c_int = 1;
pub const AV_SAMPLE_FMT_FLT: c_int = 3;
pub const AV_SAMPLE_FMT_FLTP: c_int = 8;
pub const AV_CODEC_ID_H264: c_int = 27;
pub const AV_CODEC_ID_HEVC: c_int = 173;
pub const AV_CODEC_ID_VP9: c_int = 167;
pub const AV_CODEC_ID_AAC: c_int = 86018;
pub const AV_CODEC_ID_OPUS: c_int = 86076;
pub const AV_COL_SPC_BT709: c_int = 1;
pub const AV_COL_PRI_BT709: c_int = 1;
pub const AV_COL_TRC_BT709: c_int = 1;
pub const AV_COL_RANGE_MPEG: c_int = 1;
pub const AVERROR_EAGAIN: c_int = -11;
pub const AVERROR_EOF: c_int = -0x2046_4F45; // -(MKTAG('E','O','F',' '))

/// C-ABI `AVRational`。
#[repr(C)]
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct AvRational {
    pub num: c_int,
    pub den: c_int,
}

/// C-ABI `AVChannelLayout`（FFmpeg 7/8 `libavutil/channel_layout.h`）。
#[repr(C)]
#[derive(Debug, Clone, Copy)]
pub struct AvChannelLayout {
    pub order: c_int,
    pub nb_channels: c_int,
    pub u: u64,
    pub opaque: *mut c_void,
}

impl Default for AvChannelLayout {
    fn default() -> Self {
        Self {
            order: 0,
            nb_channels: 0,
            u: 0,
            opaque: std::ptr::null_mut(),
        }
    }
}

/// C-ABI `AVOutputFormat` 前导字段。
#[repr(C)]
pub struct AvOutputFormatPrefix {
    pub name: *const c_char,
    pub long_name: *const c_char,
    pub mime_type: *const c_char,
    pub extensions: *const c_char,
    pub audio_codec: c_int,
    pub video_codec: c_int,
    pub subtitle_codec: c_int,
    pub flags: c_int,
}

/// C-ABI `AVFormatContext` 前导字段。
#[repr(C)]
pub struct AvFormatContextPrefix {
    pub av_class: *const c_void,
    pub iformat: *const c_void,
    pub oformat: *const AvOutputFormatPrefix,
    pub priv_data: *mut c_void,
    pub pb: *mut c_void,
}

/// C-ABI `AVStream` 前导字段。
#[repr(C)]
pub struct AvStreamPrefix {
    pub av_class: *const c_void,
    pub index: c_int,
    pub id: c_int,
    pub codecpar: *mut c_void,
    pub priv_data: *mut c_void,
    pub time_base: AvRational,
}

/// C-ABI `AVPacket` 前导字段。
#[repr(C)]
pub struct AvPacketPrefix {
    pub buf: *mut c_void,
    pub pts: i64,
    pub dts: i64,
    pub data: *mut u8,
    pub size: c_int,
    pub stream_index: c_int,
    pub flags: c_int,
    pub _pad: c_int,
    pub side_data: *mut c_void,
    pub side_data_elems: c_int,
    pub _pad2: c_int,
    pub duration: i64,
    pub pos: i64,
}

/// C-ABI `AVFrame` 前导字段（与 FFmpeg 7/8 `libavutil/frame.h` 严格对齐）。
#[repr(C)]
pub struct AvFramePrefix {
    pub data: [*mut u8; 8],
    pub linesize: [c_int; 8],
    pub extended_data: *mut *mut u8,
    pub width: c_int,
    pub height: c_int,
    pub nb_samples: c_int,
    pub format: c_int,
    pub pict_type: c_int,
    pub sample_aspect_ratio: AvRational,
    pub pts: i64,
    pub pkt_dts: i64,
    pub time_base: AvRational,
    pub quality: c_int,
    pub opaque: *mut c_void,
    pub repeat_pict: c_int,
    pub sample_rate: c_int,
    pub buf: [*mut c_void; 8],
    pub extended_buf: *mut *mut c_void,
    pub nb_extended_buf: c_int,
    pub side_data: *mut *mut c_void,
    pub nb_side_data: c_int,
    pub flags: c_int,
    pub color_range: c_int,
    pub color_primaries: c_int,
    pub color_trc: c_int,
    pub colorspace: c_int,
    pub chroma_location: c_int,
    pub best_effort_timestamp: i64,
    pub metadata: *mut c_void,
    pub decode_error_flags: c_int,
    pub hw_frames_ctx: *mut c_void,
    pub opaque_ref: *mut c_void,
    pub crop_top: usize,
    pub crop_bottom: usize,
    pub crop_left: usize,
    pub crop_right: usize,
    pub private_ref: *mut c_void,
    pub ch_layout: AvChannelLayout,
    pub duration: i64,
}

// ── 动态解析的 FFmpeg C-ABI 函数指针签名 ──────────────────────────────────────

type FnAvcodecFindEncoderByName = unsafe extern "C" fn(*const c_char) -> *const c_void;
type FnAvcodecFindEncoder = unsafe extern "C" fn(c_int) -> *const c_void;
type FnAvcodecAllocContext3 = unsafe extern "C" fn(*const c_void) -> *mut c_void;
type FnAvcodecFreeContext = unsafe extern "C" fn(*mut *mut c_void);
type FnAvcodecOpen2 =
    unsafe extern "C" fn(*mut c_void, *const c_void, *mut *mut c_void) -> c_int;
type FnAvcodecSendFrame = unsafe extern "C" fn(*mut c_void, *const c_void) -> c_int;
type FnAvcodecReceivePacket = unsafe extern "C" fn(*mut c_void, *mut c_void) -> c_int;
type FnAvcodecParametersFromContext =
    unsafe extern "C" fn(*mut c_void, *const c_void) -> c_int;

type FnAvformatAllocOutputContext2 = unsafe extern "C" fn(
    *mut *mut c_void,
    *const c_void,
    *const c_char,
    *const c_char,
) -> c_int;
type FnAvformatNewStream = unsafe extern "C" fn(*mut c_void, *const c_void) -> *mut c_void;
type FnAvformatWriteHeader = unsafe extern "C" fn(*mut c_void, *mut *mut c_void) -> c_int;
type FnAvInterleavedWriteFrame = unsafe extern "C" fn(*mut c_void, *mut c_void) -> c_int;
type FnAvWriteTrailer = unsafe extern "C" fn(*mut c_void) -> c_int;
type FnAvformatFreeContext = unsafe extern "C" fn(*mut c_void);
type FnAvioOpen = unsafe extern "C" fn(*mut *mut c_void, *const c_char, c_int) -> c_int;
type FnAvioClosep = unsafe extern "C" fn(*mut *mut c_void) -> c_int;

type FnAvFrameAlloc = unsafe extern "C" fn() -> *mut c_void;
type FnAvFrameFree = unsafe extern "C" fn(*mut *mut c_void);
type FnAvFrameUnref = unsafe extern "C" fn(*mut c_void);
type FnAvFrameGetBuffer = unsafe extern "C" fn(*mut c_void, c_int) -> c_int;
type FnAvFrameMakeWritable = unsafe extern "C" fn(*mut c_void) -> c_int;

type FnAvPacketAlloc = unsafe extern "C" fn() -> *mut c_void;
type FnAvPacketFree = unsafe extern "C" fn(*mut *mut c_void);
type FnAvPacketUnref = unsafe extern "C" fn(*mut c_void);
type FnAvPacketRescaleTs = unsafe extern "C" fn(*mut c_void, AvRational, AvRational);

type FnAvDictSet =
    unsafe extern "C" fn(*mut *mut c_void, *const c_char, *const c_char, c_int) -> c_int;
type FnAvDictFree = unsafe extern "C" fn(*mut *mut c_void);
type FnAvOptSet =
    unsafe extern "C" fn(*mut c_void, *const c_char, *const c_char, c_int) -> c_int;
type FnAvOptSetInt = unsafe extern "C" fn(*mut c_void, *const c_char, i64, c_int) -> c_int;
type FnAvOptSetQ =
    unsafe extern "C" fn(*mut c_void, *const c_char, AvRational, c_int) -> c_int;
type FnAvOptSetImageSize =
    unsafe extern "C" fn(*mut c_void, *const c_char, c_int, c_int, c_int) -> c_int;
type FnAvOptSetPixelFmt =
    unsafe extern "C" fn(*mut c_void, *const c_char, c_int, c_int) -> c_int;
type FnAvOptSetSampleFmt =
    unsafe extern "C" fn(*mut c_void, *const c_char, c_int, c_int) -> c_int;
type FnAvOptSetChlayout =
    unsafe extern "C" fn(*mut c_void, *const c_char, *const AvChannelLayout, c_int) -> c_int;
type FnAvOptGetInt =
    unsafe extern "C" fn(*mut c_void, *const c_char, c_int, *mut i64) -> c_int;
type FnAvChannelLayoutDefault = unsafe extern "C" fn(*mut AvChannelLayout, c_int);
type FnAvChannelLayoutCopy =
    unsafe extern "C" fn(*mut AvChannelLayout, *const AvChannelLayout) -> c_int;
type FnAvChannelLayoutUninit = unsafe extern "C" fn(*mut AvChannelLayout);

type FnSwrAllocSetOpts2 = unsafe extern "C" fn(
    *mut *mut c_void,
    *const AvChannelLayout,
    c_int,
    c_int,
    *const AvChannelLayout,
    c_int,
    c_int,
    c_int,
    *mut c_void,
) -> c_int;
type FnSwrInit = unsafe extern "C" fn(*mut c_void) -> c_int;
type FnSwrConvert = unsafe extern "C" fn(
    *mut c_void,
    *const *mut u8,
    c_int,
    *const *const u8,
    c_int,
) -> c_int;
type FnSwrFree = unsafe extern "C" fn(*mut *mut c_void);

type FnAvHwdeviceFindTypeByName = unsafe extern "C" fn(*const c_char) -> c_int;
type FnSwsGetContext = unsafe extern "C" fn(
    c_int,
    c_int,
    c_int,
    c_int,
    c_int,
    c_int,
    c_int,
    *mut c_void,
    *mut c_void,
    *const f64,
) -> *mut c_void;
type FnSwsFreeContext = unsafe extern "C" fn(*mut c_void);
type FnSwsScale = unsafe extern "C" fn(
    *mut c_void,
    *const *const u8,
    *const c_int,
    c_int,
    c_int,
    *const *mut u8,
    *const c_int,
) -> c_int;
type FnAvformatOpenInput =
    unsafe extern "C" fn(*mut *mut c_void, *const c_char, *const c_void, *mut *mut c_void) -> c_int;
type FnAvformatCloseInput = unsafe extern "C" fn(*mut *mut c_void);
type FnAvformatFindStreamInfo = unsafe extern "C" fn(*mut c_void, *mut *mut c_void) -> c_int;

/// FFmpeg 编码/复用核心动态符号清单（供符号表审计与单测校验）。
pub const FFMPEG_ENCODE_MUX_REQUIRED_SYMBOLS: &[&str] = &[
    "avformat_alloc_output_context2",
    "avformat_new_stream",
    "avformat_write_header",
    "av_interleaved_write_frame",
    "av_write_trailer",
    "avformat_free_context",
    "avio_open",
    "avio_closep",
    "avcodec_alloc_context3",
    "avcodec_free_context",
    "avcodec_open2",
    "avcodec_send_frame",
    "avcodec_receive_packet",
    "avcodec_parameters_from_context",
    "av_frame_alloc",
    "av_frame_free",
    "av_frame_get_buffer",
    "av_packet_alloc",
    "av_packet_free",
    "av_packet_unref",
    "swr_alloc_set_opts2",
    "swr_init",
    "swr_convert",
    "swr_free",
];

/// 动态 FFmpeg 符号表审计摘要。
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct FfmpegSymbolAudit {
    pub loaded: bool,
    pub avutil_major: u32,
    pub avcodec_major: u32,
    pub avformat_major: u32,
    pub generation_consistent: bool,
    pub encode_mux_ready: bool,
    pub swscale_ready: bool,
    pub swresample_ready: bool,
    pub resolved_symbols: Vec<&'static str>,
    pub missing_symbols: Vec<&'static str>,
}

/// FFmpeg 8.0 编码/复用 ABI 所对应的严格主版本号 (`avutil-60`, `avcodec-62`, `avformat-62`, `swscale-9`, `swresample-6`)。
pub const FFMPEG_ENCODE_MUX_AVUTIL_MAJOR: u32 = 60;
pub const FFMPEG_ENCODE_MUX_AVCODEC_MAJOR: u32 = 62;
pub const FFMPEG_ENCODE_MUX_AVFORMAT_MAJOR: u32 = 62;
pub const FFMPEG_ENCODE_MUX_SWSCALE_MAJOR: u32 = 9;
pub const FFMPEG_ENCODE_MUX_SWRESAMPLE_MAJOR: u32 = 6;

/// 校验运行期动态加载的 FFmpeg 各子库主版本号是否同代一致，且 `AvFramePrefix` 对齐 FFmpeg 8 (`avutil-60`)。
pub const fn verify_encode_mux_abi_generation(
    avutil_major: u32,
    avcodec_major: u32,
    avformat_major: u32,
    swresample_major: Option<u32>,
) -> Result<(), &'static str> {
    if avutil_major != FFMPEG_ENCODE_MUX_AVUTIL_MAJOR {
        return Err("ffmpeg_avutil_major_mismatch_expected_60");
    }
    if avcodec_major != FFMPEG_ENCODE_MUX_AVCODEC_MAJOR {
        return Err("ffmpeg_avcodec_major_mismatch_expected_62");
    }
    if avformat_major != FFMPEG_ENCODE_MUX_AVFORMAT_MAJOR {
        return Err("ffmpeg_avformat_major_mismatch_expected_62");
    }
    if let Some(swr_maj) = swresample_major
        && swr_maj != FFMPEG_ENCODE_MUX_SWRESAMPLE_MAJOR
    {
        return Err("ffmpeg_swresample_major_mismatch_expected_6");
    }
    Ok(())
}

/// FFmpeg 动态加载状态。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FfmpegAvailability {
    /// 目标进程已按需加载有效 FFmpeg 共享库。
    Loaded,
    /// 当前目录与系统路径中不存在 FFmpeg DLL，自动优雅降级至纯 Windows Media Foundation。
    Unavailable,
}

/// 动态 FFmpeg 编解码能力探针结果（零静态链接）。
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct FfmpegCodecProbeResult {
    pub loaded: bool,
    pub d3d11va_available: bool,
    pub hardware_codecs: Vec<String>,
    pub software_codecs: Vec<String>,
}

/// 动态 FFmpeg C-ABI 函数表（全局惰性加载，永不静态链接，不卸载以防后台线程悬空引用）。
pub struct FfmpegDynamicApi {
    availability: FfmpegAvailability,
    avutil_major: u32,
    avcodec_major: u32,
    avformat_major: u32,
    swscale_major: u32,
    swresample_major: u32,
    generation_consistent: bool,
    avcodec_find_encoder_by_name: Option<FnAvcodecFindEncoderByName>,
    avcodec_find_encoder: Option<FnAvcodecFindEncoder>,
    avcodec_alloc_context3: Option<FnAvcodecAllocContext3>,
    avcodec_free_context: Option<FnAvcodecFreeContext>,
    avcodec_open2: Option<FnAvcodecOpen2>,
    avcodec_send_frame: Option<FnAvcodecSendFrame>,
    avcodec_receive_packet: Option<FnAvcodecReceivePacket>,
    avcodec_parameters_from_context: Option<FnAvcodecParametersFromContext>,
    avformat_alloc_output_context2: Option<FnAvformatAllocOutputContext2>,
    avformat_new_stream: Option<FnAvformatNewStream>,
    avformat_write_header: Option<FnAvformatWriteHeader>,
    av_interleaved_write_frame: Option<FnAvInterleavedWriteFrame>,
    av_write_trailer: Option<FnAvWriteTrailer>,
    avformat_free_context: Option<FnAvformatFreeContext>,
    avio_open: Option<FnAvioOpen>,
    avio_closep: Option<FnAvioClosep>,
    av_frame_alloc: Option<FnAvFrameAlloc>,
    av_frame_free: Option<FnAvFrameFree>,
    av_frame_unref: Option<FnAvFrameUnref>,
    av_frame_get_buffer: Option<FnAvFrameGetBuffer>,
    av_frame_make_writable: Option<FnAvFrameMakeWritable>,
    av_packet_alloc: Option<FnAvPacketAlloc>,
    av_packet_free: Option<FnAvPacketFree>,
    av_packet_unref: Option<FnAvPacketUnref>,
    av_packet_rescale_ts: Option<FnAvPacketRescaleTs>,
    av_dict_set: Option<FnAvDictSet>,
    av_dict_free: Option<FnAvDictFree>,
    av_opt_set: Option<FnAvOptSet>,
    av_opt_set_int: Option<FnAvOptSetInt>,
    av_opt_set_q: Option<FnAvOptSetQ>,
    av_opt_set_image_size: Option<FnAvOptSetImageSize>,
    av_opt_set_pixel_fmt: Option<FnAvOptSetPixelFmt>,
    av_opt_set_sample_fmt: Option<FnAvOptSetSampleFmt>,
    av_opt_set_chlayout: Option<FnAvOptSetChlayout>,
    av_opt_get_int: Option<FnAvOptGetInt>,
    av_channel_layout_default: Option<FnAvChannelLayoutDefault>,
    av_channel_layout_copy: Option<FnAvChannelLayoutCopy>,
    av_channel_layout_uninit: Option<FnAvChannelLayoutUninit>,
    swr_alloc_set_opts2: Option<FnSwrAllocSetOpts2>,
    swr_init: Option<FnSwrInit>,
    swr_convert: Option<FnSwrConvert>,
    swr_free: Option<FnSwrFree>,
    av_hwdevice_find_type_by_name: Option<FnAvHwdeviceFindTypeByName>,
    sws_get_context: Option<FnSwsGetContext>,
    sws_free_context: Option<FnSwsFreeContext>,
    sws_scale: Option<FnSwsScale>,
    avformat_open_input: Option<FnAvformatOpenInput>,
    avformat_close_input: Option<FnAvformatCloseInput>,
    avformat_find_stream_info: Option<FnAvformatFindStreamInfo>,
}

// SAFETY: 函数指针表初始化后只读，FFmpeg 模块句柄随进程常驻，线程安全共享。
unsafe impl Send for FfmpegDynamicApi {}
unsafe impl Sync for FfmpegDynamicApi {}

#[derive(Clone, Copy)]
struct FfmpegGenerationBundle {
    avutil_dll: &'static str,
    avcodec_dll: &'static str,
    avformat_dll: &'static str,
    swscale_dll: &'static str,
    swresample_dll: &'static str,
    expected_avutil_major: u32,
    expected_avcodec_major: u32,
    expected_avformat_major: u32,
    expected_swscale_major: u32,
    expected_swresample_major: u32,
}

const FFMPEG_GENERATION_BUNDLES: &[FfmpegGenerationBundle] = &[
    // 首选 FFmpeg 8.0 同代套件（与 AvFramePrefix / AvPacketPrefix / AvStreamPrefix 100% 对齐）
    FfmpegGenerationBundle {
        avutil_dll: "avutil-60.dll",
        avcodec_dll: "avcodec-62.dll",
        avformat_dll: "avformat-62.dll",
        swscale_dll: "swscale-9.dll",
        swresample_dll: "swresample-6.dll",
        expected_avutil_major: 60,
        expected_avcodec_major: 62,
        expected_avformat_major: 62,
        expected_swscale_major: 9,
        expected_swresample_major: 6,
    },
    // 兼容 FFmpeg 7.x 同代套件（仅用于 swscale / avformat_open_input 只读探针，绝不触发 AvFrame 写入）
    FfmpegGenerationBundle {
        avutil_dll: "avutil-59.dll",
        avcodec_dll: "avcodec-61.dll",
        avformat_dll: "avformat-61.dll",
        swscale_dll: "swscale-8.dll",
        swresample_dll: "swresample-5.dll",
        expected_avutil_major: 59,
        expected_avcodec_major: 61,
        expected_avformat_major: 61,
        expected_swscale_major: 8,
        expected_swresample_major: 5,
    },
    // 兼容 FFmpeg 6.x 同代套件（仅用于 swscale / avformat_open_input 只读探针，绝不触发 AvFrame 写入）
    FfmpegGenerationBundle {
        avutil_dll: "avutil-58.dll",
        avcodec_dll: "avcodec-60.dll",
        avformat_dll: "avformat-60.dll",
        swscale_dll: "swscale-7.dll",
        swresample_dll: "swresample-4.dll",
        expected_avutil_major: 58,
        expected_avcodec_major: 60,
        expected_avformat_major: 60,
        expected_swscale_major: 7,
        expected_swresample_major: 4,
    },
];

type FnLibVersion = unsafe extern "C" fn() -> u32;

fn query_module_major_version(module: HMODULE, sym: &CStr) -> Option<u32> {
    // SAFETY: FFmpeg 各子库导出无参 `<lib>_version() -> unsigned` 返回 `(major<<16)|(minor<<8)|micro`。
    let fn_ver: FnLibVersion = unsafe { load_sym(module, sym) }?;
    let raw = unsafe { fn_ver() };
    Some(raw >> 16)
}

fn try_load_single_dll(search_dir: Option<&Path>, name: &str) -> Option<HMODULE> {
    if let Some(dir) = search_dir {
        let full: PathBuf = dir.join(name);
        if full.is_file() {
            let wide: Vec<u16> = full
                .as_os_str()
                .to_string_lossy()
                .encode_utf16()
                .chain(std::iter::once(0))
                .collect();
            // SAFETY: wide 为合法以 NUL 结尾的完整路径。
            if let Ok(m) = unsafe {
                LoadLibraryExW(
                    PCWSTR(wide.as_ptr()),
                    None,
                    LOAD_LIBRARY_SEARCH_DLL_LOAD_DIR | LOAD_LIBRARY_SEARCH_DEFAULT_DIRS,
                )
            } {
                return Some(m);
            }
        }
    }
    let path = Path::new(name);
    let wide_name: Vec<u16> = name.encode_utf16().chain(std::iter::once(0)).collect();
    let flags = fallback_load_library_flags(path);
    // SAFETY: 仅按安全搜索标志尝试定位现存 FFmpeg DLL，绝不回退不安全的裸 LoadLibraryW。
    unsafe { LoadLibraryExW(PCWSTR(wide_name.as_ptr()), None, flags) }.ok()
}

#[inline]
fn fallback_load_library_flags(
    path: &Path,
) -> windows::Win32::System::LibraryLoader::LOAD_LIBRARY_FLAGS {
    if path.is_absolute() {
        LOAD_LIBRARY_SEARCH_DLL_LOAD_DIR | LOAD_LIBRARY_SEARCH_DEFAULT_DIRS
    } else {
        LOAD_LIBRARY_SEARCH_DEFAULT_DIRS
    }
}

#[derive(Default)]
struct SelectedFfmpegGeneration {
    avutil: Option<HMODULE>,
    avcodec: Option<HMODULE>,
    avformat: Option<HMODULE>,
    swscale: Option<HMODULE>,
    swresample: Option<HMODULE>,
    avutil_major: u32,
    avcodec_major: u32,
    avformat_major: u32,
    swscale_major: u32,
    swresample_major: u32,
    consistent: bool,
}

fn select_consistent_generation_modules(search_dir: Option<&Path>) -> SelectedFfmpegGeneration {
    for bundle in FFMPEG_GENERATION_BUNDLES {
        let Some(avutil) = try_load_single_dll(search_dir, bundle.avutil_dll) else {
            continue;
        };
        let avutil_maj = query_module_major_version(avutil, c"avutil_version").unwrap_or(0);
        if avutil_maj != bundle.expected_avutil_major {
            continue;
        }

        let avcodec = try_load_single_dll(search_dir, bundle.avcodec_dll).filter(|&m| {
            query_module_major_version(m, c"avcodec_version") == Some(bundle.expected_avcodec_major)
        });
        let avformat = try_load_single_dll(search_dir, bundle.avformat_dll).filter(|&m| {
            query_module_major_version(m, c"avformat_version")
                == Some(bundle.expected_avformat_major)
        });
        let swscale = try_load_single_dll(search_dir, bundle.swscale_dll).filter(|&m| {
            query_module_major_version(m, c"swscale_version") == Some(bundle.expected_swscale_major)
        });
        let swresample = try_load_single_dll(search_dir, bundle.swresample_dll).filter(|&m| {
            query_module_major_version(m, c"swresample_version")
                == Some(bundle.expected_swresample_major)
        });

        let avcodec_maj = avcodec
            .and_then(|m| query_module_major_version(m, c"avcodec_version"))
            .unwrap_or(0);
        let avformat_maj = avformat
            .and_then(|m| query_module_major_version(m, c"avformat_version"))
            .unwrap_or(0);
        let swscale_maj = swscale
            .and_then(|m| query_module_major_version(m, c"swscale_version"))
            .unwrap_or(0);
        let swresample_maj = swresample
            .and_then(|m| query_module_major_version(m, c"swresample_version"))
            .unwrap_or(0);

        let consistent = avutil_maj == bundle.expected_avutil_major
            && (avcodec.is_none() || avcodec_maj == bundle.expected_avcodec_major)
            && (avformat.is_none() || avformat_maj == bundle.expected_avformat_major)
            && (swscale.is_none() || swscale_maj == bundle.expected_swscale_major)
            && (swresample.is_none() || swresample_maj == bundle.expected_swresample_major);

        return SelectedFfmpegGeneration {
            avutil: Some(avutil),
            avcodec,
            avformat,
            swscale,
            swresample,
            avutil_major: avutil_maj,
            avcodec_major: avcodec_maj,
            avformat_major: avformat_maj,
            swscale_major: swscale_maj,
            swresample_major: swresample_maj,
            consistent,
        };
    }
    SelectedFfmpegGeneration::default()
}

unsafe fn load_sym<T>(module: HMODULE, sym: &CStr) -> Option<T> {
    // SAFETY: 调用方确保 module 有效且 T 尺寸与函数指针一致。
    let proc = unsafe { GetProcAddress(module, PCSTR(sym.as_ptr().cast())) }?;
    Some(unsafe { std::mem::transmute_copy(&proc) })
}

impl FfmpegDynamicApi {
    /// 进程级惰性获取动态 FFmpeg 绑定（首次按需探测可执行文件同级目录与系统路径）。
    pub fn global() -> &'static Self {
        static API: OnceLock<FfmpegDynamicApi> = OnceLock::new();
        API.get_or_init(|| {
            let exe_dir = std::env::current_exe()
                .ok()
                .and_then(|p| p.parent().map(Path::to_path_buf));
            Self::try_load_from_dir(exe_dir.as_deref())
        })
    }

    /// 显式从指定目录按需加载同代一致的 FFmpeg 动态库（绝不混载跨主版本 DLL）。
    pub fn try_load_from_dir(search_dir: Option<&Path>) -> Self {
        let SelectedFfmpegGeneration {
            avutil,
            avcodec,
            avformat,
            swscale,
            swresample,
            avutil_major,
            avcodec_major,
            avformat_major,
            swscale_major,
            swresample_major,
            consistent: generation_consistent,
        } = select_consistent_generation_modules(search_dir);

        // SAFETY: 仅在对应模块加载成功时按标准 C 导出名解析函数指针。
        let avcodec_find_encoder_by_name =
            avcodec.and_then(|m| unsafe { load_sym(m, c"avcodec_find_encoder_by_name") });
        let avcodec_find_encoder =
            avcodec.and_then(|m| unsafe { load_sym(m, c"avcodec_find_encoder") });
        let avcodec_alloc_context3 =
            avcodec.and_then(|m| unsafe { load_sym(m, c"avcodec_alloc_context3") });
        let avcodec_free_context =
            avcodec.and_then(|m| unsafe { load_sym(m, c"avcodec_free_context") });
        let avcodec_open2 = avcodec.and_then(|m| unsafe { load_sym(m, c"avcodec_open2") });
        let avcodec_send_frame =
            avcodec.and_then(|m| unsafe { load_sym(m, c"avcodec_send_frame") });
        let avcodec_receive_packet =
            avcodec.and_then(|m| unsafe { load_sym(m, c"avcodec_receive_packet") });
        let avcodec_parameters_from_context =
            avcodec.and_then(|m| unsafe { load_sym(m, c"avcodec_parameters_from_context") });

        let avformat_alloc_output_context2 =
            avformat.and_then(|m| unsafe { load_sym(m, c"avformat_alloc_output_context2") });
        let avformat_new_stream =
            avformat.and_then(|m| unsafe { load_sym(m, c"avformat_new_stream") });
        let avformat_write_header =
            avformat.and_then(|m| unsafe { load_sym(m, c"avformat_write_header") });
        let av_interleaved_write_frame =
            avformat.and_then(|m| unsafe { load_sym(m, c"av_interleaved_write_frame") });
        let av_write_trailer =
            avformat.and_then(|m| unsafe { load_sym(m, c"av_write_trailer") });
        let avformat_free_context =
            avformat.and_then(|m| unsafe { load_sym(m, c"avformat_free_context") });
        let avio_open = avformat.and_then(|m| unsafe { load_sym(m, c"avio_open") });
        let avio_closep = avformat.and_then(|m| unsafe { load_sym(m, c"avio_closep") });

        let av_frame_alloc = avutil.and_then(|m| unsafe { load_sym(m, c"av_frame_alloc") });
        let av_frame_free = avutil.and_then(|m| unsafe { load_sym(m, c"av_frame_free") });
        let av_frame_unref = avutil.and_then(|m| unsafe { load_sym(m, c"av_frame_unref") });
        let av_frame_get_buffer =
            avutil.and_then(|m| unsafe { load_sym(m, c"av_frame_get_buffer") });
        let av_frame_make_writable =
            avutil.and_then(|m| unsafe { load_sym(m, c"av_frame_make_writable") });

        let av_packet_alloc = avcodec.and_then(|m| unsafe { load_sym(m, c"av_packet_alloc") });
        let av_packet_free = avcodec.and_then(|m| unsafe { load_sym(m, c"av_packet_free") });
        let av_packet_unref = avcodec.and_then(|m| unsafe { load_sym(m, c"av_packet_unref") });
        let av_packet_rescale_ts =
            avcodec.and_then(|m| unsafe { load_sym(m, c"av_packet_rescale_ts") });

        let av_dict_set = avutil.and_then(|m| unsafe { load_sym(m, c"av_dict_set") });
        let av_dict_free = avutil.and_then(|m| unsafe { load_sym(m, c"av_dict_free") });
        let av_opt_set = avutil.and_then(|m| unsafe { load_sym(m, c"av_opt_set") });
        let av_opt_set_int = avutil.and_then(|m| unsafe { load_sym(m, c"av_opt_set_int") });
        let av_opt_set_q = avutil.and_then(|m| unsafe { load_sym(m, c"av_opt_set_q") });
        let av_opt_set_image_size =
            avutil.and_then(|m| unsafe { load_sym(m, c"av_opt_set_image_size") });
        let av_opt_set_pixel_fmt =
            avutil.and_then(|m| unsafe { load_sym(m, c"av_opt_set_pixel_fmt") });
        let av_opt_set_sample_fmt =
            avutil.and_then(|m| unsafe { load_sym(m, c"av_opt_set_sample_fmt") });
        let av_opt_set_chlayout =
            avutil.and_then(|m| unsafe { load_sym(m, c"av_opt_set_chlayout") });
        let av_opt_get_int = avutil.and_then(|m| unsafe { load_sym(m, c"av_opt_get_int") });
        let av_channel_layout_default =
            avutil.and_then(|m| unsafe { load_sym(m, c"av_channel_layout_default") });
        let av_channel_layout_copy =
            avutil.and_then(|m| unsafe { load_sym(m, c"av_channel_layout_copy") });
        let av_channel_layout_uninit =
            avutil.and_then(|m| unsafe { load_sym(m, c"av_channel_layout_uninit") });

        let swr_alloc_set_opts2 =
            swresample.and_then(|m| unsafe { load_sym(m, c"swr_alloc_set_opts2") });
        let swr_init = swresample.and_then(|m| unsafe { load_sym(m, c"swr_init") });
        let swr_convert = swresample.and_then(|m| unsafe { load_sym(m, c"swr_convert") });
        let swr_free = swresample.and_then(|m| unsafe { load_sym(m, c"swr_free") });

        let av_hwdevice_find_type_by_name =
            avutil.and_then(|m| unsafe { load_sym(m, c"av_hwdevice_find_type_by_name") });
        let sws_get_context = swscale.and_then(|m| unsafe { load_sym(m, c"sws_getContext") });
        let sws_free_context = swscale.and_then(|m| unsafe { load_sym(m, c"sws_freeContext") });
        let sws_scale = swscale.and_then(|m| unsafe { load_sym(m, c"sws_scale") });
        let avformat_open_input =
            avformat.and_then(|m| unsafe { load_sym(m, c"avformat_open_input") });
        let avformat_close_input =
            avformat.and_then(|m| unsafe { load_sym(m, c"avformat_close_input") });
        let avformat_find_stream_info =
            avformat.and_then(|m| unsafe { load_sym(m, c"avformat_find_stream_info") });

        let availability = if avcodec_find_encoder_by_name.is_some()
            || (sws_get_context.is_some() && sws_scale.is_some() && sws_free_context.is_some())
        {
            t3k_info!(
                "FfmpegDynamicApi: 已按需动态加载同代 FFmpeg 运行时 DLL (avutil={}, avcodec={}, avformat={}, swscale={}, swresample={})",
                avutil_major,
                avcodec_major,
                avformat_major,
                swscale_major,
                swresample_major
            );
            FfmpegAvailability::Loaded
        } else {
            FfmpegAvailability::Unavailable
        };

        Self {
            availability,
            avutil_major,
            avcodec_major,
            avformat_major,
            swscale_major,
            swresample_major,
            generation_consistent,
            avcodec_find_encoder_by_name,
            avcodec_find_encoder,
            avcodec_alloc_context3,
            avcodec_free_context,
            avcodec_open2,
            avcodec_send_frame,
            avcodec_receive_packet,
            avcodec_parameters_from_context,
            avformat_alloc_output_context2,
            avformat_new_stream,
            avformat_write_header,
            av_interleaved_write_frame,
            av_write_trailer,
            avformat_free_context,
            avio_open,
            avio_closep,
            av_frame_alloc,
            av_frame_free,
            av_frame_unref,
            av_frame_get_buffer,
            av_frame_make_writable,
            av_packet_alloc,
            av_packet_free,
            av_packet_unref,
            av_packet_rescale_ts,
            av_dict_set,
            av_dict_free,
            av_opt_set,
            av_opt_set_int,
            av_opt_set_q,
            av_opt_set_image_size,
            av_opt_set_pixel_fmt,
            av_opt_set_sample_fmt,
            av_opt_set_chlayout,
            av_opt_get_int,
            av_channel_layout_default,
            av_channel_layout_copy,
            av_channel_layout_uninit,
            swr_alloc_set_opts2,
            swr_init,
            swr_convert,
            swr_free,
            av_hwdevice_find_type_by_name,
            sws_get_context,
            sws_free_context,
            sws_scale,
            avformat_open_input,
            avformat_close_input,
            avformat_find_stream_info,
        }
    }

    pub const fn availability(&self) -> FfmpegAvailability {
        self.availability
    }

    pub const fn is_loaded(&self) -> bool {
        matches!(self.availability, FfmpegAvailability::Loaded)
    }

    pub const fn avutil_major(&self) -> u32 {
        self.avutil_major
    }

    pub const fn avcodec_major(&self) -> u32 {
        self.avcodec_major
    }

    pub const fn avformat_major(&self) -> u32 {
        self.avformat_major
    }

    pub const fn swscale_major(&self) -> u32 {
        self.swscale_major
    }

    pub const fn swresample_major(&self) -> u32 {
        self.swresample_major
    }

    pub const fn is_generation_consistent(&self) -> bool {
        self.generation_consistent
    }

    pub const fn has_swscale(&self) -> bool {
        self.sws_get_context.is_some()
            && self.sws_free_context.is_some()
            && self.sws_scale.is_some()
    }

    pub const fn has_avformat(&self) -> bool {
        self.avformat_open_input.is_some()
            && self.avformat_close_input.is_some()
            && self.avformat_find_stream_info.is_some()
    }

    pub const fn has_swresample(&self) -> bool {
        self.swr_alloc_set_opts2.is_some()
            && self.swr_init.is_some()
            && self.swr_convert.is_some()
            && self.swr_free.is_some()
    }

    /// 检查是否已就绪同代 FFmpeg 8 (`avutil-60`/`avcodec-62`/`avformat-62`) 音视频编码与封装 C-ABI 符号表。
    ///
    /// 严禁对 FFmpeg 6/7 (`avutil-58`/`59`) 放行编码路径，防止 `AvFramePrefix` 结构体偏移错位写穿内存。
    pub const fn has_encode_mux_api(&self) -> bool {
        let abi_ok = verify_encode_mux_abi_generation(
            self.avutil_major,
            self.avcodec_major,
            self.avformat_major,
            if self.swresample_major > 0 {
                Some(self.swresample_major)
            } else {
                None
            },
        )
        .is_ok();
        self.generation_consistent
            && abi_ok
            && self.avformat_alloc_output_context2.is_some()
            && self.avformat_new_stream.is_some()
            && self.avformat_write_header.is_some()
            && self.av_interleaved_write_frame.is_some()
            && self.av_write_trailer.is_some()
            && self.avformat_free_context.is_some()
            && self.avio_open.is_some()
            && self.avio_closep.is_some()
            && self.avcodec_alloc_context3.is_some()
            && self.avcodec_free_context.is_some()
            && self.avcodec_open2.is_some()
            && self.avcodec_send_frame.is_some()
            && self.avcodec_receive_packet.is_some()
            && self.avcodec_parameters_from_context.is_some()
            && self.av_frame_alloc.is_some()
            && self.av_frame_free.is_some()
            && self.av_frame_get_buffer.is_some()
            && self.av_packet_alloc.is_some()
            && self.av_packet_free.is_some()
            && self.av_packet_unref.is_some()
    }

    /// 生成完整的 FFmpeg 编码/封装符号解析审计表。
    pub fn symbol_audit(&self) -> FfmpegSymbolAudit {
        let checks: [(&'static str, bool); 24] = [
            ("avformat_alloc_output_context2", self.avformat_alloc_output_context2.is_some()),
            ("avformat_new_stream", self.avformat_new_stream.is_some()),
            ("avformat_write_header", self.avformat_write_header.is_some()),
            ("av_interleaved_write_frame", self.av_interleaved_write_frame.is_some()),
            ("av_write_trailer", self.av_write_trailer.is_some()),
            ("avformat_free_context", self.avformat_free_context.is_some()),
            ("avio_open", self.avio_open.is_some()),
            ("avio_closep", self.avio_closep.is_some()),
            ("avcodec_alloc_context3", self.avcodec_alloc_context3.is_some()),
            ("avcodec_free_context", self.avcodec_free_context.is_some()),
            ("avcodec_open2", self.avcodec_open2.is_some()),
            ("avcodec_send_frame", self.avcodec_send_frame.is_some()),
            ("avcodec_receive_packet", self.avcodec_receive_packet.is_some()),
            ("avcodec_parameters_from_context", self.avcodec_parameters_from_context.is_some()),
            ("av_frame_alloc", self.av_frame_alloc.is_some()),
            ("av_frame_free", self.av_frame_free.is_some()),
            ("av_frame_get_buffer", self.av_frame_get_buffer.is_some()),
            ("av_packet_alloc", self.av_packet_alloc.is_some()),
            ("av_packet_free", self.av_packet_free.is_some()),
            ("av_packet_unref", self.av_packet_unref.is_some()),
            ("swr_alloc_set_opts2", self.swr_alloc_set_opts2.is_some()),
            ("swr_init", self.swr_init.is_some()),
            ("swr_convert", self.swr_convert.is_some()),
            ("swr_free", self.swr_free.is_some()),
        ];
        let mut resolved = Vec::new();
        let mut missing = Vec::new();
        for (name, present) in checks {
            if present {
                resolved.push(name);
            } else {
                missing.push(name);
            }
        }
        FfmpegSymbolAudit {
            loaded: self.is_loaded(),
            avutil_major: self.avutil_major,
            avcodec_major: self.avcodec_major,
            avformat_major: self.avformat_major,
            generation_consistent: self.generation_consistent,
            encode_mux_ready: self.has_encode_mux_api(),
            swscale_ready: self.has_swscale(),
            swresample_ready: self.has_swresample(),
            resolved_symbols: resolved,
            missing_symbols: missing,
        }
    }

    pub fn find_encoder_by_name(&self, codec_name: &str) -> *const c_void {
        let Some(f) = self.avcodec_find_encoder_by_name else {
            return std::ptr::null();
        };
        let Ok(cstr) = CString::new(codec_name) else {
            return std::ptr::null();
        };
        unsafe { f(cstr.as_ptr()) }
    }

    pub fn find_encoder_by_id(&self, codec_id: c_int) -> *const c_void {
        let Some(f) = self.avcodec_find_encoder else {
            return std::ptr::null();
        };
        unsafe { f(codec_id) }
    }

    /// # Safety
    /// 调用方必须确保 `codec` 与返回值生命周期符合 FFmpeg C-ABI 约定。
    pub unsafe fn avcodec_alloc_context3(&self, codec: *const c_void) -> *mut c_void {
        self.avcodec_alloc_context3
            .map_or(std::ptr::null_mut(), |f| unsafe { f(codec) })
    }

    /// # Safety
    /// `ctx_ptr` 必须为有效双重指针。
    pub unsafe fn avcodec_free_context(&self, ctx_ptr: *mut *mut c_void) {
        if let Some(f) = self.avcodec_free_context {
            unsafe { f(ctx_ptr) };
        }
    }

    /// # Safety
    /// 参数必须为合法 FFmpeg `AVCodecContext*` 与 `AVCodec*`。
    pub unsafe fn avcodec_open2(
        &self,
        ctx: *mut c_void,
        codec: *const c_void,
        opts: *mut *mut c_void,
    ) -> c_int {
        self.avcodec_open2
            .map_or(-1, |f| unsafe { f(ctx, codec, opts) })
    }

    /// # Safety
    /// `ctx` 必须有效，`frame` 可为 null（冲刷）。
    pub unsafe fn avcodec_send_frame(&self, ctx: *mut c_void, frame: *const c_void) -> c_int {
        self.avcodec_send_frame
            .map_or(-1, |f| unsafe { f(ctx, frame) })
    }

    /// # Safety
    /// `ctx` 与 `pkt` 必须为有效 FFmpeg 上下文与包指针。
    pub unsafe fn avcodec_receive_packet(&self, ctx: *mut c_void, pkt: *mut c_void) -> c_int {
        self.avcodec_receive_packet
            .map_or(-1, |f| unsafe { f(ctx, pkt) })
    }

    /// # Safety
    /// `par` 与 `ctx` 必须为有效 `AVCodecParameters*` 与 `AVCodecContext*`。
    pub unsafe fn avcodec_parameters_from_context(
        &self,
        par: *mut c_void,
        ctx: *const c_void,
    ) -> c_int {
        self.avcodec_parameters_from_context
            .map_or(-1, |f| unsafe { f(par, ctx) })
    }

    /// # Safety
    /// 参数必须符合 `avformat_alloc_output_context2` C-ABI。
    pub unsafe fn avformat_alloc_output_context2(
        &self,
        ctx: *mut *mut c_void,
        oformat: *const c_void,
        format_name: *const c_char,
        filename: *const c_char,
    ) -> c_int {
        self.avformat_alloc_output_context2
            .map_or(-1, |f| unsafe { f(ctx, oformat, format_name, filename) })
    }

    /// # Safety
    /// `s` 必须为有效 `AVFormatContext*`。
    pub unsafe fn avformat_new_stream(
        &self,
        s: *mut c_void,
        c: *const c_void,
    ) -> *mut c_void {
        self.avformat_new_stream
            .map_or(std::ptr::null_mut(), |f| unsafe { f(s, c) })
    }

    /// # Safety
    /// `s` 必须为有效 `AVFormatContext*`。
    pub unsafe fn avformat_write_header(
        &self,
        s: *mut c_void,
        opts: *mut *mut c_void,
    ) -> c_int {
        self.avformat_write_header
            .map_or(-1, |f| unsafe { f(s, opts) })
    }

    /// # Safety
    /// `s` 与 `pkt` 必须为有效 `AVFormatContext*` 与 `AVPacket*`。
    pub unsafe fn av_interleaved_write_frame(
        &self,
        s: *mut c_void,
        pkt: *mut c_void,
    ) -> c_int {
        self.av_interleaved_write_frame
            .map_or(-1, |f| unsafe { f(s, pkt) })
    }

    /// # Safety
    /// `s` 必须为有效 `AVFormatContext*`。
    pub unsafe fn av_write_trailer(&self, s: *mut c_void) -> c_int {
        self.av_write_trailer.map_or(-1, |f| unsafe { f(s) })
    }

    /// # Safety
    /// `s` 必须为有效 `AVFormatContext*`。
    pub unsafe fn avformat_free_context(&self, s: *mut c_void) {
        if let Some(f) = self.avformat_free_context {
            unsafe { f(s) };
        }
    }

    /// # Safety
    /// `pb` 与 `url` 必须合法。
    pub unsafe fn avio_open(
        &self,
        pb: *mut *mut c_void,
        url: *const c_char,
        flags: c_int,
    ) -> c_int {
        self.avio_open
            .map_or(-1, |f| unsafe { f(pb, url, flags) })
    }

    /// # Safety
    /// `pb` 必须合法。
    pub unsafe fn avio_closep(&self, pb: *mut *mut c_void) -> c_int {
        self.avio_closep.map_or(-1, |f| unsafe { f(pb) })
    }

    pub fn av_frame_alloc(&self) -> *mut c_void {
        self.av_frame_alloc
            .map_or(std::ptr::null_mut(), |f| unsafe { f() })
    }

    /// # Safety
    /// `frame` 必须为有效 `AVFrame**`。
    pub unsafe fn av_frame_free(&self, frame: *mut *mut c_void) {
        if let Some(f) = self.av_frame_free {
            unsafe { f(frame) };
        }
    }

    /// # Safety
    /// `frame` 必须为有效 `AVFrame*`。
    pub unsafe fn av_frame_unref(&self, frame: *mut c_void) {
        if let Some(f) = self.av_frame_unref {
            unsafe { f(frame) };
        }
    }

    /// # Safety
    /// `frame` 必须为有效 `AVFrame*`。
    pub unsafe fn av_frame_get_buffer(&self, frame: *mut c_void, align: c_int) -> c_int {
        self.av_frame_get_buffer
            .map_or(-1, |f| unsafe { f(frame, align) })
    }

    /// # Safety
    /// `frame` 必须为有效 `AVFrame*`。
    pub unsafe fn av_frame_make_writable(&self, frame: *mut c_void) -> c_int {
        self.av_frame_make_writable
            .map_or(-1, |f| unsafe { f(frame) })
    }

    pub fn av_packet_alloc(&self) -> *mut c_void {
        self.av_packet_alloc
            .map_or(std::ptr::null_mut(), |f| unsafe { f() })
    }

    /// # Safety
    /// `pkt` 必须为有效 `AVPacket**`。
    pub unsafe fn av_packet_free(&self, pkt: *mut *mut c_void) {
        if let Some(f) = self.av_packet_free {
            unsafe { f(pkt) };
        }
    }

    /// # Safety
    /// `pkt` 必须为有效 `AVPacket*`。
    pub unsafe fn av_packet_unref(&self, pkt: *mut c_void) {
        if let Some(f) = self.av_packet_unref {
            unsafe { f(pkt) };
        }
    }

    /// # Safety
    /// `pkt` 必须为有效 `AVPacket*`。
    pub unsafe fn av_packet_rescale_ts(
        &self,
        pkt: *mut c_void,
        tb_src: AvRational,
        tb_dst: AvRational,
    ) {
        if let Some(f) = self.av_packet_rescale_ts {
            unsafe { f(pkt, tb_src, tb_dst) };
        }
    }

    /// # Safety
    /// `pm`, `key`, `value` 必须符合 `av_dict_set` 约定。
    pub unsafe fn av_dict_set(
        &self,
        pm: *mut *mut c_void,
        key: *const c_char,
        value: *const c_char,
        flags: c_int,
    ) -> c_int {
        self.av_dict_set
            .map_or(-1, |f| unsafe { f(pm, key, value, flags) })
    }

    /// # Safety
    /// `pm` 必须为有效 `AVDictionary**`。
    pub unsafe fn av_dict_free(&self, pm: *mut *mut c_void) {
        if let Some(f) = self.av_dict_free {
            unsafe { f(pm) };
        }
    }

    /// # Safety
    /// `obj` 必须指向首字段为 `AVClass*` 的 FFmpeg 对象。
    pub unsafe fn av_opt_set(
        &self,
        obj: *mut c_void,
        name: *const c_char,
        val: *const c_char,
        search_flags: c_int,
    ) -> c_int {
        self.av_opt_set
            .map_or(-1, |f| unsafe { f(obj, name, val, search_flags) })
    }

    /// # Safety
    /// `obj` 必须指向首字段为 `AVClass*` 的 FFmpeg 对象。
    pub unsafe fn av_opt_set_int(
        &self,
        obj: *mut c_void,
        name: *const c_char,
        val: i64,
        search_flags: c_int,
    ) -> c_int {
        self.av_opt_set_int
            .map_or(-1, |f| unsafe { f(obj, name, val, search_flags) })
    }

    /// # Safety
    /// `obj` 必须指向首字段为 `AVClass*` 的 FFmpeg 对象。
    pub unsafe fn av_opt_set_q(
        &self,
        obj: *mut c_void,
        name: *const c_char,
        val: AvRational,
        search_flags: c_int,
    ) -> c_int {
        self.av_opt_set_q
            .map_or(-1, |f| unsafe { f(obj, name, val, search_flags) })
    }

    /// # Safety
    /// `obj` 必须指向首字段为 `AVClass*` 的 FFmpeg 对象。
    pub unsafe fn av_opt_set_image_size(
        &self,
        obj: *mut c_void,
        name: *const c_char,
        w: c_int,
        h: c_int,
        search_flags: c_int,
    ) -> c_int {
        self.av_opt_set_image_size
            .map_or(-1, |f| unsafe { f(obj, name, w, h, search_flags) })
    }

    /// # Safety
    /// `obj` 必须指向首字段为 `AVClass*` 的 FFmpeg 对象。
    pub unsafe fn av_opt_set_pixel_fmt(
        &self,
        obj: *mut c_void,
        name: *const c_char,
        fmt: c_int,
        search_flags: c_int,
    ) -> c_int {
        self.av_opt_set_pixel_fmt
            .map_or(-1, |f| unsafe { f(obj, name, fmt, search_flags) })
    }

    /// # Safety
    /// `obj` 必须指向首字段为 `AVClass*` 的 FFmpeg 对象。
    pub unsafe fn av_opt_set_sample_fmt(
        &self,
        obj: *mut c_void,
        name: *const c_char,
        fmt: c_int,
        search_flags: c_int,
    ) -> c_int {
        self.av_opt_set_sample_fmt
            .map_or(-1, |f| unsafe { f(obj, name, fmt, search_flags) })
    }

    /// # Safety
    /// `obj` 必须指向首字段为 `AVClass*` 的 FFmpeg 对象。
    pub unsafe fn av_opt_set_chlayout(
        &self,
        obj: *mut c_void,
        name: *const c_char,
        layout: *const AvChannelLayout,
        search_flags: c_int,
    ) -> c_int {
        self.av_opt_set_chlayout
            .map_or(-1, |f| unsafe { f(obj, name, layout, search_flags) })
    }

    /// # Safety
    /// `obj` 必须指向首字段为 `AVClass*` 的 FFmpeg 对象。
    pub unsafe fn av_opt_get_int(
        &self,
        obj: *mut c_void,
        name: *const c_char,
        search_flags: c_int,
        out_val: *mut i64,
    ) -> c_int {
        self.av_opt_get_int
            .map_or(-1, |f| unsafe { f(obj, name, search_flags, out_val) })
    }

    /// # Safety
    /// `layout` 必须有效。
    pub unsafe fn av_channel_layout_default(
        &self,
        layout: *mut AvChannelLayout,
        nb_channels: c_int,
    ) {
        if let Some(f) = self.av_channel_layout_default {
            unsafe { f(layout, nb_channels) };
        }
    }

    /// # Safety
    /// `dst` 与 `src` 必须有效。
    pub unsafe fn av_channel_layout_copy(
        &self,
        dst: *mut AvChannelLayout,
        src: *const AvChannelLayout,
    ) -> c_int {
        self.av_channel_layout_copy
            .map_or(-1, |f| unsafe { f(dst, src) })
    }

    /// # Safety
    /// `layout` 必须有效。
    pub unsafe fn av_channel_layout_uninit(&self, layout: *mut AvChannelLayout) {
        if let Some(f) = self.av_channel_layout_uninit {
            unsafe { f(layout) };
        }
    }

    /// # Safety
    /// 参数必须符合 `swr_alloc_set_opts2` C-ABI。
    #[allow(clippy::too_many_arguments)]
    pub unsafe fn swr_alloc_set_opts2(
        &self,
        ps: *mut *mut c_void,
        out_ch_layout: *const AvChannelLayout,
        out_sample_fmt: c_int,
        out_sample_rate: c_int,
        in_ch_layout: *const AvChannelLayout,
        in_sample_fmt: c_int,
        in_sample_rate: c_int,
        log_offset: c_int,
        log_ctx: *mut c_void,
    ) -> c_int {
        self.swr_alloc_set_opts2.map_or(-1, |f| unsafe {
            f(
                ps,
                out_ch_layout,
                out_sample_fmt,
                out_sample_rate,
                in_ch_layout,
                in_sample_fmt,
                in_sample_rate,
                log_offset,
                log_ctx,
            )
        })
    }

    /// # Safety
    /// `s` 必须为有效 `SwrContext*`。
    pub unsafe fn swr_init(&self, s: *mut c_void) -> c_int {
        self.swr_init.map_or(-1, |f| unsafe { f(s) })
    }

    /// # Safety
    /// `s`, `out`, `in_buf` 必须符合 `swr_convert` 约定。
    pub unsafe fn swr_convert(
        &self,
        s: *mut c_void,
        out: *const *mut u8,
        out_count: c_int,
        in_buf: *const *const u8,
        in_count: c_int,
    ) -> c_int {
        self.swr_convert
            .map_or(-1, |f| unsafe { f(s, out, out_count, in_buf, in_count) })
    }

    /// # Safety
    /// `s` 必须为有效 `SwrContext**`。
    pub unsafe fn swr_free(&self, s: *mut *mut c_void) {
        if let Some(f) = self.swr_free {
            unsafe { f(s) };
        }
    }

    /// 检查动态 FFmpeg 是否编入了指定名称的编码器。
    pub fn has_encoder(&self, codec_name: &str) -> bool {
        let Some(find_fn) = self.avcodec_find_encoder_by_name else {
            return false;
        };
        let Ok(cname) = CString::new(codec_name) else {
            return false;
        };
        // SAFETY: cname 为有效以 NUL 结尾的 ASCII 字符串。
        let ptr = unsafe { find_fn(cname.as_ptr()) };
        !ptr.is_null()
    }

    /// 检查动态 FFmpeg 是否支持 `d3d11va` 硬件帧上下文。
    pub fn has_d3d11va(&self) -> bool {
        let Some(find_hw) = self.av_hwdevice_find_type_by_name else {
            return false;
        };
        // SAFETY: 静态 ASCII 字符串。
        let ty = unsafe { find_hw(c"d3d11va".as_ptr()) };
        ty == AV_HWDEVICE_TYPE_D3D11VA
    }

    /// 检查动态 `avformat` 是否可成功打开并解析输入媒体文件（仅用于 Worker 辅助探测）。
    pub fn can_open_media_file(&self, path_utf8: &str) -> bool {
        let (Some(open_fn), Some(find_fn), Some(close_fn)) = (
            self.avformat_open_input,
            self.avformat_find_stream_info,
            self.avformat_close_input,
        ) else {
            return false;
        };
        let Ok(cpath) = CString::new(path_utf8) else {
            return false;
        };
        let mut fmt_ctx: *mut c_void = std::ptr::null_mut();
        // SAFETY: 标准 avformat_open_input / avformat_find_stream_info / avformat_close_input 生命周期闭环。
        let open_res = unsafe {
            open_fn(
                &mut fmt_ctx,
                cpath.as_ptr(),
                std::ptr::null(),
                std::ptr::null_mut(),
            )
        };
        if open_res != 0 || fmt_ctx.is_null() {
            return false;
        }
        let info_ok = unsafe { find_fn(fmt_ctx, std::ptr::null_mut()) } >= 0;
        unsafe { close_fn(&mut fmt_ctx) };
        info_ok
    }
}

/// 执行无崩溃动态 FFmpeg 能力探针（若运行目录未部署 FFmpeg DLL，返回全空能力集供自动降级纯 MF）。
pub fn probe_dynamic_ffmpeg_codecs() -> FfmpegCodecProbeResult {
    let api = FfmpegDynamicApi::global();
    if !api.is_loaded() {
        return FfmpegCodecProbeResult::default();
    }
    let mut hw = Vec::new();
    for name in [
        "h264_nvenc",
        "h264_amf",
        "h264_qsv",
        "hevc_nvenc",
        "hevc_amf",
        "hevc_qsv",
    ] {
        if api.has_encoder(name) {
            hw.push(name.to_string());
        }
    }
    let mut sw = Vec::new();
    for name in ["libx264", "libopenh264", "libx265", "libvpx-vp9", "mpeg4"] {
        if api.has_encoder(name) {
            sw.push(name.to_string());
        }
    }
    FfmpegCodecProbeResult {
        loaded: true,
        d3d11va_available: api.has_d3d11va(),
        hardware_codecs: hw,
        software_codecs: sw,
    }
}

// ── 类型系统强制对齐的 SafeSwsScaler (#556 永久免疫层) ────────────────────────

#[cfg(feature = "full")]
mod safe_sws_impl {
    use super::*;

/// 对齐缓冲验证摘要（供 `#556` `394x64` 等极扁分辨率回归断言）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SafeSwsBufferAudit {
    pub width: u32,
    pub height: u32,
    pub bytes_per_pixel: usize,
    pub tight_row_bytes: usize,
    pub aligned_stride: usize,
    pub base_ptr_aligned_64: bool,
    pub stride_aligned_64: bool,
    pub tail_padding_bytes: usize,
    pub tail_padding_all_zero: bool,
}

/// 将任意紧凑像素缓冲（如 `394x64` BGR24，紧密行宽 `1182B`）安全拷贝进 `AlignedSwsBuffer`，
/// 确保 64B 首址对齐、64B 行步长对齐（`1182 -> 1216`）与尾部 `>= 128B` 清零安全垫。
pub fn stage_packed_source_into_aligned<'a>(
    scratch: &'a mut AlignedSwsBuffer,
    src: &[u8],
    src_stride: usize,
    width: u32,
    height: u32,
    format: PixelFormat,
) -> Option<SwsPreparedView<'a>> {
    scratch.copy_packed_rows(
        src,
        src_stride,
        width as usize,
        height as usize,
        format.bytes_per_pixel(),
    )
}

/// 审计 `SwsPreparedView` 的全部 `#556` 内存安全不变量。
pub fn audit_sws_prepared_view(
    view: &SwsPreparedView<'_>,
    width: u32,
    height: u32,
    format: PixelFormat,
) -> SafeSwsBufferAudit {
    let bpp = format.bytes_per_pixel();
    let tight_row_bytes = (width as usize).saturating_mul(bpp);
    let ptr_addr = view.as_ptr() as usize;
    let tail = view.tail_padding();
    SafeSwsBufferAudit {
        width,
        height,
        bytes_per_pixel: bpp,
        tight_row_bytes,
        aligned_stride: view.aligned_stride(),
        base_ptr_aligned_64: ptr_addr.is_multiple_of(SWS_ROW_ALIGNMENT),
        stride_aligned_64: view.aligned_stride().is_multiple_of(SWS_ROW_ALIGNMENT),
        tail_padding_bytes: tail.len(),
        tail_padding_all_zero: tail.len() >= SWS_TAIL_PADDING_BYTES
            && tail.iter().all(|&b| b == 0),
    }
}

/// `SafeSwsScaler` — 强制经 `AlignedSwsBuffer` / `SwsPreparedView` 调用动态 `libswscale` 的安全缩放器。
///
/// 类型系统红线：
/// `scale_aligned_views` 的源与目标参数**只能是 `&SwsPreparedView` 与 `&mut SwsPreparedView`**，
/// 彻底封堵裸指针或未对齐紧凑缓冲流入 `sws_scale` 引发 AVX2/SSE 写穿堆尾 (`0xc0000374`) 的可能。
pub struct SafeSwsScaler {
    ctx: *mut c_void,
    free_fn: FnSwsFreeContext,
    scale_fn: FnSwsScale,
    src_width: u32,
    src_height: u32,
    dst_width: u32,
    dst_height: u32,
    src_fmt: AvPixelFormat,
    dst_fmt: AvPixelFormat,
}

// SAFETY: SafeSwsScaler 独占 SwsContext，不与其他线程共享可变内部状态。
unsafe impl Send for SafeSwsScaler {}

impl SafeSwsScaler {
    /// 通过动态加载的 `swscale` 创建缩放上下文；FFmpeg 缺失时返回 `None` 供上层无损降级。
    #[allow(clippy::too_many_arguments)]
    pub fn try_new(
        api: &FfmpegDynamicApi,
        src_width: u32,
        src_height: u32,
        src_fmt: AvPixelFormat,
        dst_width: u32,
        dst_height: u32,
        dst_fmt: AvPixelFormat,
        flags: c_int,
    ) -> Option<Self> {
        if src_width == 0 || src_height == 0 || dst_width == 0 || dst_height == 0 {
            return None;
        }
        let get_fn = api.sws_get_context?;
        let free_fn = api.sws_free_context?;
        let scale_fn = api.sws_scale?;
        // SAFETY: 所有宽高均 > 0，像素格式为合法枚举值。
        let ctx = unsafe {
            get_fn(
                src_width as c_int,
                src_height as c_int,
                src_fmt as c_int,
                dst_width as c_int,
                dst_height as c_int,
                dst_fmt as c_int,
                flags,
                std::ptr::null_mut(),
                std::ptr::null_mut(),
                std::ptr::null(),
            )
        };
        if ctx.is_null() {
            return None;
        }
        Some(Self {
            ctx,
            free_fn,
            scale_fn,
            src_width,
            src_height,
            dst_width,
            dst_height,
            src_fmt,
            dst_fmt,
        })
    }

    pub const fn src_dimensions(&self) -> (u32, u32) {
        (self.src_width, self.src_height)
    }

    pub const fn dst_dimensions(&self) -> (u32, u32) {
        (self.dst_width, self.dst_height)
    }

    pub const fn formats(&self) -> (AvPixelFormat, AvPixelFormat) {
        (self.src_fmt, self.dst_fmt)
    }

    /// 唯一合法的 `sws_scale` 调用入口：强制仅接受 64B 首址 + 64B 行对齐 + `>=128B` 尾垫的 `SwsPreparedView`。
    pub fn scale_aligned_views(
        &mut self,
        src: &SwsPreparedView<'_>,
        dst: &mut SwsPreparedView<'_>,
    ) -> Result<u32, &'static str> {
        if src.height() < (self.src_height as usize) || dst.height() < (self.dst_height as usize) {
            return Err("sws_view_height_underflow");
        }
        if !src.aligned_stride().is_multiple_of(SWS_ROW_ALIGNMENT)
            || !dst.aligned_stride().is_multiple_of(SWS_ROW_ALIGNMENT)
        {
            return Err("sws_stride_not_64b_aligned");
        }
        if !(src.as_ptr() as usize).is_multiple_of(SWS_ROW_ALIGNMENT)
            || !(dst.as_ptr() as usize).is_multiple_of(SWS_ROW_ALIGNMENT)
        {
            return Err("sws_base_ptr_not_64b_aligned");
        }
        if src.tail_padding().len() < SWS_TAIL_PADDING_BYTES
            || dst.tail_padding().len() < SWS_TAIL_PADDING_BYTES
        {
            return Err("sws_tail_padding_insufficient");
        }

        let src_slices: [*const u8; 4] = [
            src.as_ptr(),
            std::ptr::null(),
            std::ptr::null(),
            std::ptr::null(),
        ];
        let src_strides: [c_int; 4] = [src.aligned_stride() as c_int, 0, 0, 0];
        let dst_slices: [*mut u8; 4] = [
            dst.as_mut_ptr(),
            std::ptr::null_mut(),
            std::ptr::null_mut(),
            std::ptr::null_mut(),
        ];
        let dst_strides: [c_int; 4] = [dst.aligned_stride() as c_int, 0, 0, 0];

        // SAFETY:
        // 1. src 与 dst 均来自 AlignedSwsBuffer::prepare，保证 64B 首址对齐、64B 行步长对齐与 >=128B 尾垫；
        // 2. 高度与步长已在上方做边界断言，免疫 SIMD 读写越界。
        let rows = unsafe {
            (self.scale_fn)(
                self.ctx,
                src_slices.as_ptr(),
                src_strides.as_ptr(),
                0,
                self.src_height as c_int,
                dst_slices.as_ptr(),
                dst_strides.as_ptr(),
            )
        };
        if rows <= 0 {
            Err("sws_scale_returned_non_positive")
        } else {
            Ok(rows as u32)
        }
    }
}

impl Drop for SafeSwsScaler {
    fn drop(&mut self) {
        if !self.ctx.is_null() {
            // SAFETY: ctx 由 sws_getContext 成功分配，仅在 Drop 时释放一次。
            unsafe { (self.free_fn)(self.ctx) };
            self.ctx = std::ptr::null_mut();
        }
    }
}

/// 纯 Rust 零依赖安全像素转换与缩放回退（当 FFmpeg 未部署时同样经 `AlignedSwsBuffer` 执行，保持 0 越界）。
#[allow(clippy::too_many_arguments)]
pub fn safe_fallback_scale_packed_bgra_or_bgr(
    src_scratch: &mut AlignedSwsBuffer,
    dst_scratch: &mut AlignedSwsBuffer,
    src_bytes: &[u8],
    src_stride: usize,
    src_width: u32,
    src_height: u32,
    src_format: PixelFormat,
    dst_width: u32,
    dst_height: u32,
    dst_format: PixelFormat,
) -> Option<(Vec<u8>, SafeSwsBufferAudit, SafeSwsBufferAudit)> {
    let (src_audit, src_aligned_stride, src_data_copy) = {
        let src_view = stage_packed_source_into_aligned(
            src_scratch,
            src_bytes,
            src_stride,
            src_width,
            src_height,
            src_format,
        )?;
        let audit = audit_sws_prepared_view(&src_view, src_width, src_height, src_format);
        let stride = src_view.aligned_stride();
        let copy = src_view.full_slice_with_padding().to_vec();
        (audit, stride, copy)
    };

    let dst_bpp = dst_format.bytes_per_pixel();
    let dst_tight_row = (dst_width as usize).checked_mul(dst_bpp)?;
    let dst_audit = {
        let mut dst_view = dst_scratch.prepare(dst_tight_row, dst_height as usize)?;
        let dst_aligned_stride = dst_view.aligned_stride();
        let src_bpp = src_format.bytes_per_pixel();

        {
            let dst_payload = dst_view.payload_mut();
            for dy in 0..(dst_height as usize) {
                let sy = (dy * (src_height as usize)) / (dst_height as usize);
                let s_row = &src_data_copy[sy * src_aligned_stride..];
                let d_row = &mut dst_payload[dy * dst_aligned_stride..];
                for dx in 0..(dst_width as usize) {
                    let sx = (dx * (src_width as usize)) / (dst_width as usize);
                    let sp = &s_row[sx * src_bpp..sx * src_bpp + src_bpp];
                    let (b, g, r, a) = match src_format {
                        PixelFormat::Bgra8Straight | PixelFormat::Bgra8Premul => {
                            (sp[0], sp[1], sp[2], sp[3])
                        }
                        PixelFormat::Bgr8 => (sp[0], sp[1], sp[2], 255),
                        PixelFormat::Gray8 => (sp[0], sp[0], sp[0], 255),
                    };
                    let dp = &mut d_row[dx * dst_bpp..dx * dst_bpp + dst_bpp];
                    match dst_format {
                        PixelFormat::Bgra8Straight | PixelFormat::Bgra8Premul => {
                            dp[0] = b;
                            dp[1] = g;
                            dp[2] = r;
                            dp[3] = a;
                        }
                        PixelFormat::Bgr8 => {
                            dp[0] = b;
                            dp[1] = g;
                            dp[2] = r;
                        }
                        PixelFormat::Gray8 => {
                            dp[0] = t3k_graphics::rgb_to_luma_u8(r, g, b);
                        }
                    }
                }
            }
        }

        audit_sws_prepared_view(&dst_view, dst_width, dst_height, dst_format)
    };
    let tight = dst_scratch.copy_to_tight_vec(dst_tight_row)?;
    Some((tight, src_audit, dst_audit))
}
}

#[cfg(feature = "full")]
pub use safe_sws_impl::*;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ffmpeg_symbol_table_audit_handles_missing_dir_gracefully() {
        let missing = Path::new("Z:\\__nonexistent_t3k_ffmpeg_dir__");
        let api = FfmpegDynamicApi::try_load_from_dir(Some(missing));
        let audit = api.symbol_audit();
        assert_eq!(
            audit.resolved_symbols.len() + audit.missing_symbols.len(),
            FFMPEG_ENCODE_MUX_REQUIRED_SYMBOLS.len()
        );
        // 若系统 PATH 下未安装 FFmpeg，必须安全降级且不崩溃
        if !audit.loaded {
            assert_eq!(api.availability(), FfmpegAvailability::Unavailable);
            assert!(!api.has_encode_mux_api());
            assert!(!api.has_encoder("libx264"));
            assert!(!api.can_open_media_file("nonexistent.mp4"));
        }
    }

    #[test]
    fn ffmpeg_abi_prefix_structs_have_expected_offsets() {
        assert_eq!(std::mem::size_of::<AvRational>(), 8);
        assert_eq!(std::mem::size_of::<AvChannelLayout>(), 24);
        assert_eq!(std::mem::offset_of!(AvFormatContextPrefix, oformat), 16);
        assert_eq!(std::mem::offset_of!(AvFormatContextPrefix, pb), 32);
        assert_eq!(std::mem::offset_of!(AvStreamPrefix, index), 8);
        assert_eq!(std::mem::offset_of!(AvStreamPrefix, codecpar), 16);
        assert_eq!(std::mem::offset_of!(AvStreamPrefix, time_base), 32);
        assert_eq!(std::mem::offset_of!(AvPacketPrefix, pts), 8);
        assert_eq!(std::mem::offset_of!(AvPacketPrefix, data), 24);
        assert_eq!(std::mem::offset_of!(AvPacketPrefix, size), 32);
        assert_eq!(std::mem::offset_of!(AvPacketPrefix, stream_index), 36);
        assert_eq!(std::mem::offset_of!(AvFramePrefix, linesize), 64);
        assert_eq!(std::mem::offset_of!(AvFramePrefix, width), 104);
        assert_eq!(std::mem::offset_of!(AvFramePrefix, height), 108);
        assert_eq!(std::mem::offset_of!(AvFramePrefix, nb_samples), 112);
        assert_eq!(std::mem::offset_of!(AvFramePrefix, format), 116);
        assert_eq!(std::mem::offset_of!(AvFramePrefix, pict_type), 120);
        assert_eq!(std::mem::offset_of!(AvFramePrefix, pts), 136);
        assert_eq!(std::mem::offset_of!(AvFramePrefix, sample_rate), 180);
        assert_eq!(std::mem::offset_of!(AvFramePrefix, color_range), 280);
        assert_eq!(std::mem::offset_of!(AvFramePrefix, color_primaries), 284);
        assert_eq!(std::mem::offset_of!(AvFramePrefix, color_trc), 288);
        assert_eq!(std::mem::offset_of!(AvFramePrefix, colorspace), 292);
        assert_eq!(std::mem::offset_of!(AvFramePrefix, ch_layout), 384);
        assert_eq!(std::mem::offset_of!(AvFramePrefix, duration), 408);
    }

    #[test]
    fn ffmpeg_version_gating_rejects_ffmpeg6_7_and_cross_major_mix() {
        // FFmpeg 8.0 同代套件放行
        assert!(verify_encode_mux_abi_generation(60, 62, 62, Some(6)).is_ok());
        assert!(verify_encode_mux_abi_generation(60, 62, 62, None).is_ok());

        // 严禁放行 FFmpeg 6 / FFmpeg 7（防止 AvFramePrefix 偏移错位写穿内存）
        assert_eq!(
            verify_encode_mux_abi_generation(59, 61, 61, Some(5)),
            Err("ffmpeg_avutil_major_mismatch_expected_60")
        );
        assert_eq!(
            verify_encode_mux_abi_generation(58, 60, 60, Some(4)),
            Err("ffmpeg_avutil_major_mismatch_expected_60")
        );

        // 严禁混载跨主版本子库
        assert_eq!(
            verify_encode_mux_abi_generation(60, 61, 62, Some(6)),
            Err("ffmpeg_avcodec_major_mismatch_expected_62")
        );
        assert_eq!(
            verify_encode_mux_abi_generation(60, 62, 61, Some(6)),
            Err("ffmpeg_avformat_major_mismatch_expected_62")
        );
        assert_eq!(
            verify_encode_mux_abi_generation(60, 62, 62, Some(5)),
            Err("ffmpeg_swresample_major_mismatch_expected_6")
        );

        // 校验同代组合表严格一一对应
        assert_eq!(FFMPEG_GENERATION_BUNDLES.len(), 3);
        assert_eq!(FFMPEG_GENERATION_BUNDLES[0].expected_avutil_major, 60);
        assert_eq!(FFMPEG_GENERATION_BUNDLES[0].expected_avcodec_major, 62);
        assert_eq!(FFMPEG_GENERATION_BUNDLES[0].expected_avformat_major, 62);
        assert_eq!(FFMPEG_GENERATION_BUNDLES[0].expected_swscale_major, 9);
        assert_eq!(FFMPEG_GENERATION_BUNDLES[0].expected_swresample_major, 6);
    }

    #[test]
    fn ffmpeg_fallback_load_flags_enforce_safe_search_dirs() {
        let rel_flags = fallback_load_library_flags(Path::new("avutil-60.dll"));
        assert_eq!(rel_flags, LOAD_LIBRARY_SEARCH_DEFAULT_DIRS);

        let abs_flags = fallback_load_library_flags(Path::new(r"C:\ffmpeg\bin\avutil-60.dll"));
        assert_eq!(
            abs_flags,
            LOAD_LIBRARY_SEARCH_DLL_LOAD_DIR | LOAD_LIBRARY_SEARCH_DEFAULT_DIRS
        );
    }
}

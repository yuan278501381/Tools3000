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

use t3k_graphics::{AlignedSwsBuffer, PixelFormat, SWS_ROW_ALIGNMENT, SWS_TAIL_PADDING_BYTES, SwsPreparedView};
use t3k_logging::t3k_info;
use windows::Win32::Foundation::HMODULE;
use windows::Win32::System::LibraryLoader::{
    GetProcAddress, LOAD_LIBRARY_SEARCH_DEFAULT_DIRS, LOAD_LIBRARY_SEARCH_DLL_LOAD_DIR,
    LoadLibraryExW, LoadLibraryW,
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

// ── 动态解析的 FFmpeg C-ABI 函数指针签名 ──────────────────────────────────────

type FnAvcodecFindEncoderByName = unsafe extern "C" fn(*const c_char) -> *const c_void;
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
    avcodec_find_encoder_by_name: Option<FnAvcodecFindEncoderByName>,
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

const AVCODEC_CANDIDATES: &[&str] = &["avcodec-62.dll", "avcodec-61.dll", "avcodec-60.dll"];
const AVFORMAT_CANDIDATES: &[&str] = &["avformat-62.dll", "avformat-61.dll", "avformat-60.dll"];
const AVUTIL_CANDIDATES: &[&str] = &["avutil-60.dll", "avutil-59.dll", "avutil-58.dll"];
const SWSCALE_CANDIDATES: &[&str] = &["swscale-9.dll", "swscale-8.dll", "swscale-7.dll"];

fn try_load_dll_in_dir(search_dir: Option<&Path>, names: &[&str]) -> Option<HMODULE> {
    for &name in names {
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
        let wide_name: Vec<u16> = name.encode_utf16().chain(std::iter::once(0)).collect();
        // SAFETY: 仅按需尝试定位现存 FFmpeg DLL，不存在直接返回 Err，绝不触发崩溃。
        if let Ok(m) = unsafe { LoadLibraryW(PCWSTR(wide_name.as_ptr())) } {
            return Some(m);
        }
    }
    None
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

    /// 显式从指定目录按需加载 FFmpeg 动态库（便于 Worker 或测试注入隔离路径）。
    pub fn try_load_from_dir(search_dir: Option<&Path>) -> Self {
        let avutil = try_load_dll_in_dir(search_dir, AVUTIL_CANDIDATES);
        let avcodec = try_load_dll_in_dir(search_dir, AVCODEC_CANDIDATES);
        let avformat = try_load_dll_in_dir(search_dir, AVFORMAT_CANDIDATES);
        let swscale = try_load_dll_in_dir(search_dir, SWSCALE_CANDIDATES);

        // SAFETY: 仅在对应模块加载成功时按标准 C 导出名解析函数指针。
        let avcodec_find_encoder_by_name =
            avcodec.and_then(|m| unsafe { load_sym(m, c"avcodec_find_encoder_by_name") });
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
            t3k_info!("FfmpegDynamicApi: 已按需动态加载 FFmpeg 运行时 DLL");
            FfmpegAvailability::Loaded
        } else {
            FfmpegAvailability::Unavailable
        };

        Self {
            availability,
            avcodec_find_encoder_by_name,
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

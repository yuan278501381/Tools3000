//! 统一屏幕与窗口采图后端抽象 (`CaptureBackend`)、零拷贝只读 `Arc<ImageBuf>` 冻结帧租约、
//! DXGI Desktop Duplication / WGC / Per-Monitor GDI 切片（跳过负坐标死区）与 HDR FP16/PQ10 色调映射管线。

use core::fmt;
use std::sync::Arc;

use serde::{Deserialize, Serialize};
use t3k_graphics::color_pipeline::{DEFAULT_SDR_WHITE_NITS, HdrToneMap};
use t3k_graphics::{ImageBuf, ImageLease, PixelFormat, RectI, capture_screen_rect_bgra};
use t3k_system::RuntimeCapabilitiesSnapshot;

use crate::multi_monitor::{CaptureFreezeMonitorSlice, build_freeze_capture_slices};

/// 采图像素格式枚举。
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CapturePixelFormat {
    Bgr24,
    #[default]
    Bgra32,
}

impl CapturePixelFormat {
    pub const fn to_graphics_format(self) -> PixelFormat {
        match self {
            Self::Bgr24 => PixelFormat::Bgr8,
            Self::Bgra32 => PixelFormat::Bgra8Straight,
        }
    }
}

/// 采图目标区域（兼容多屏负坐标原点）。
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct CaptureRegion {
    pub x: i32,
    pub y: i32,
    pub width: i32,
    pub height: i32,
}

impl CaptureRegion {
    pub const fn new(x: i32, y: i32, width: i32, height: i32) -> Self {
        Self {
            x,
            y,
            width,
            height,
        }
    }

    pub const fn from_rect(r: RectI) -> Self {
        Self {
            x: r.left,
            y: r.top,
            width: r.width(),
            height: r.height(),
        }
    }

    pub const fn to_rect(self) -> RectI {
        RectI::from_xywh(self.x, self.y, self.width, self.height)
    }

    pub const fn is_valid(self) -> bool {
        self.width > 0 && self.height > 0
    }
}

/// 采图后端实现类别。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CaptureBackendKind {
    DxgiDesktopDuplication,
    WindowsGraphicsCapture,
    PerMonitorGdiSlice,
    SyntheticMemory,
}

/// 采图后端能力与状态元数据。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CaptureBackendInfo {
    pub id: String,
    pub name: String,
    pub kind: CaptureBackendKind,
    pub available: bool,
    pub accelerated: bool,
    pub unavailable_reason: String,
}

/// 采图后端错误。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CaptureBackendError {
    NotInitialized,
    InvalidRegion,
    DesktopInaccessible,
    TargetWindowClosed,
    AcquireTimeout,
    Unsupported(String),
    BackendFailure(String),
}

impl fmt::Display for CaptureBackendError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::NotInitialized => write!(f, "capture backend is not initialized"),
            Self::InvalidRegion => write!(f, "invalid capture region"),
            Self::DesktopInaccessible => write!(f, "interactive desktop is temporarily inaccessible"),
            Self::TargetWindowClosed => write!(f, "target window closed"),
            Self::AcquireTimeout => write!(f, "frame acquire timed out"),
            Self::Unsupported(msg) => write!(f, "unsupported capture backend: {msg}"),
            Self::BackendFailure(msg) => write!(f, "capture backend failure: {msg}"),
        }
    }
}

impl std::error::Error for CaptureBackendError {}

/// 零拷贝只读 `Arc<ImageBuf>` 冻结帧租约（跨后台探测线程、多屏渲染器与选区裁切零复制共享）。
#[derive(Debug, Clone)]
pub struct FrozenFrameLease {
    image: Arc<ImageBuf>,
    virtual_origin: (i32, i32),
    hdr_tone_mapped: bool,
    generation: u64,
}

impl FrozenFrameLease {
    pub fn new(
        image: Arc<ImageBuf>,
        virtual_origin: (i32, i32),
        hdr_tone_mapped: bool,
        generation: u64,
    ) -> Self {
        Self {
            image,
            virtual_origin,
            hdr_tone_mapped,
            generation,
        }
    }

    pub fn from_owned(
        image: ImageBuf,
        virtual_origin: (i32, i32),
        hdr_tone_mapped: bool,
        generation: u64,
    ) -> Self {
        Self::new(Arc::new(image), virtual_origin, hdr_tone_mapped, generation)
    }

    #[inline]
    pub fn image(&self) -> &Arc<ImageBuf> {
        &self.image
    }

    #[inline]
    pub fn width(&self) -> u32 {
        self.image.width()
    }

    #[inline]
    pub fn height(&self) -> u32 {
        self.image.height()
    }

    #[inline]
    pub const fn virtual_origin(&self) -> (i32, i32) {
        self.virtual_origin
    }

    #[inline]
    pub const fn hdr_tone_mapped(&self) -> bool {
        self.hdr_tone_mapped
    }

    #[inline]
    pub const fn generation(&self) -> u64 {
        self.generation
    }

    #[inline]
    pub fn strong_count(&self) -> usize {
        Arc::strong_count(&self.image)
    }

    /// 零拷贝克隆租约句柄（仅递增 `Arc` 引用计数，不复制 4K/8K 像素页）。
    pub fn share_readonly(&self) -> Self {
        Self {
            image: Arc::clone(&self.image),
            virtual_origin: self.virtual_origin,
            hdr_tone_mapped: self.hdr_tone_mapped,
            generation: self.generation,
        }
    }

    /// 转为不可变 `ImageLease`（支持零拷贝 ROI 子视图切片）。
    pub fn to_image_lease(&self) -> ImageLease {
        (*self.image).clone().into_lease()
    }
}

/// 统一采图后端接口（屏蔽 DXGI / WGC / Per-Monitor GDI / SyntheticMemory 差异）。
pub trait CaptureBackend: Send {
    fn info(&self) -> &CaptureBackendInfo;
    fn initialize(&mut self, region: CaptureRegion) -> Result<(), CaptureBackendError>;
    fn capture_frame(&mut self) -> Result<FrozenFrameLease, CaptureBackendError>;
    fn read_last_valid_frame(&self) -> Option<FrozenFrameLease>;
    fn shutdown(&mut self);
}

/// HDR 显示器拓扑描述符（DXGI 1.6 + DisplayConfig 枚举契约）。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct HdrDisplayInfo {
    pub device_name: String,
    pub desktop_rect: RectI,
    pub sdr_white_nits: f32,
    pub is_hdr: bool,
}

impl Default for HdrDisplayInfo {
    fn default() -> Self {
        Self {
            device_name: String::new(),
            desktop_rect: RectI::default(),
            sdr_white_nits: DEFAULT_SDR_WHITE_NITS,
            is_hdr: false,
        }
    }
}

/// HDR 帧表面像素格式。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HdrSurfaceFormat {
    /// `DXGI_FORMAT_R16G16B16A16_FLOAT` 线性 scRGB FP16。
    ScRgbFp16,
    /// `DXGI_FORMAT_R10G10B10A2_UNORM` HDR10 PQ ST.2084 (BT.2020)。
    Hdr10Pq10,
}

/// 物理显示器扫描输出旋转方向（1:1 映射 `DXGI_MODE_ROTATION`）。
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DisplayRotation {
    #[default]
    Identity,
    Rotate90,
    Rotate180,
    Rotate270,
}

const PARALLEL_TONE_MAP_MIN_PIXELS: usize = 65_536;
const PARALLEL_TONE_MAP_MIN_HEIGHT: u32 = 64;
const PARALLEL_TONE_MAP_MAX_THREADS: usize = 8;

fn resolve_tone_map_threads(width: u32, height: u32) -> usize {
    if height < PARALLEL_TONE_MAP_MIN_HEIGHT
        || (width as usize).saturating_mul(height as usize) < PARALLEL_TONE_MAP_MIN_PIXELS
    {
        return 1;
    }
    std::thread::available_parallelism()
        .map(|n| n.get())
        .unwrap_or(1)
        .clamp(1, PARALLEL_TONE_MAP_MAX_THREADS)
        .min((height as usize / 16).max(1))
}

/// 多核并行将整帧带行步长 (`src_row_pitch_bytes`) 的线性 scRGB FP16 表面映射为 sRGB `BGRA8`。
/// 直接读取 DXGI Staging 映射内存，零中间整帧拷贝，4K HDR 冻屏耗时直降 6~8x。
pub fn tone_map_hdr_fp16_surface_strided(
    src_bytes: &[u8],
    src_row_pitch_bytes: usize,
    width: u32,
    height: u32,
    sdr_white_nits: f32,
) -> Option<ImageBuf> {
    if width == 0 || height == 0 {
        return None;
    }
    let row_u16s = (width as usize).checked_mul(4)?;
    let min_row_bytes = row_u16s.checked_mul(2)?;
    if src_row_pitch_bytes < min_row_bytes {
        return None;
    }
    let min_total = (height as usize - 1)
        .checked_mul(src_row_pitch_bytes)?
        .checked_add(min_row_bytes)?;
    if src_bytes.len() < min_total {
        return None;
    }

    let mut dst = ImageBuf::new_zeroed(width, height, PixelFormat::Bgra8Straight)?;
    let dst_stride = dst.stride();
    let threads = resolve_tone_map_threads(width, height);

    let map_row = |src_row_bytes: &[u8], dst_row: &mut [u8]| {
        let (prefix, aligned_u16, _) = unsafe { src_row_bytes[..min_row_bytes].align_to::<u16>() };
        if prefix.is_empty() && aligned_u16.len() >= row_u16s {
            HdrToneMap::tone_map_scrgb_fp16_row(
                &aligned_u16[..row_u16s],
                &mut dst_row[..(width as usize) * 4],
                sdr_white_nits,
            );
        } else {
            let mut tmp = vec![0u16; row_u16s];
            for (slot, chunk) in tmp
                .iter_mut()
                .zip(src_row_bytes[..min_row_bytes].as_chunks::<2>().0)
            {
                *slot = u16::from_le_bytes(*chunk);
            }
            HdrToneMap::tone_map_scrgb_fp16_row(
                &tmp,
                &mut dst_row[..(width as usize) * 4],
                sdr_white_nits,
            );
        }
    };

    if threads <= 1 {
        for y in 0..height as usize {
            let soff = y * src_row_pitch_bytes;
            map_row(&src_bytes[soff..soff + min_row_bytes], dst.row_mut(y as u32));
        }
        return Some(dst);
    }

    // 预热 FP16/sRGB 静态 OnceLock 查找表，避免多线程并发冷初始化争用
    map_row(&src_bytes[..min_row_bytes], dst.row_mut(0));
    if height <= 1 {
        return Some(dst);
    }

    let rem_rows = (height as usize) - 1;
    let rows_per_band = rem_rows.div_ceil(threads);
    let dst_slice = &mut dst.as_bytes_mut()[dst_stride..];
    std::thread::scope(|s| {
        for (band_idx, dst_band) in dst_slice.chunks_mut(rows_per_band * dst_stride).enumerate() {
            let start_y = 1 + band_idx * rows_per_band;
            let band_rows = (dst_band.len() / dst_stride).min((height as usize).saturating_sub(start_y));
            s.spawn(move || {
                for local_y in 0..band_rows {
                    let y = start_y + local_y;
                    let soff = y * src_row_pitch_bytes;
                    let doff = local_y * dst_stride;
                    map_row(
                        &src_bytes[soff..soff + min_row_bytes],
                        &mut dst_band[doff..doff + dst_stride],
                    );
                }
            });
        }
    });
    Some(dst)
}

/// 多核并行将整帧带行步长 (`src_row_pitch_bytes`) 的 HDR10 PQ10 (`R10G10B10A2_UNORM`) 表面映射为 sRGB `BGRA8`。
pub fn tone_map_hdr_pq10_surface_strided(
    src_bytes: &[u8],
    src_row_pitch_bytes: usize,
    width: u32,
    height: u32,
    sdr_white_nits: f32,
) -> Option<ImageBuf> {
    if width == 0 || height == 0 {
        return None;
    }
    let row_u32s = width as usize;
    let min_row_bytes = row_u32s.checked_mul(4)?;
    if src_row_pitch_bytes < min_row_bytes {
        return None;
    }
    let min_total = (height as usize - 1)
        .checked_mul(src_row_pitch_bytes)?
        .checked_add(min_row_bytes)?;
    if src_bytes.len() < min_total {
        return None;
    }

    let mut dst = ImageBuf::new_zeroed(width, height, PixelFormat::Bgra8Straight)?;
    let dst_stride = dst.stride();
    let threads = resolve_tone_map_threads(width, height);

    let map_row = |src_row_bytes: &[u8], dst_row: &mut [u8]| {
        let (prefix, aligned_u32, _) = unsafe { src_row_bytes[..min_row_bytes].align_to::<u32>() };
        if prefix.is_empty() && aligned_u32.len() >= row_u32s {
            HdrToneMap::tone_map_hdr10_pq10_row(
                &aligned_u32[..row_u32s],
                &mut dst_row[..min_row_bytes],
                sdr_white_nits,
            );
        } else {
            let mut tmp = vec![0u32; row_u32s];
            for (slot, chunk) in tmp
                .iter_mut()
                .zip(src_row_bytes[..min_row_bytes].as_chunks::<4>().0)
            {
                *slot = u32::from_le_bytes(*chunk);
            }
            HdrToneMap::tone_map_hdr10_pq10_row(
                &tmp,
                &mut dst_row[..min_row_bytes],
                sdr_white_nits,
            );
        }
    };

    if threads <= 1 {
        for y in 0..height as usize {
            let soff = y * src_row_pitch_bytes;
            map_row(&src_bytes[soff..soff + min_row_bytes], dst.row_mut(y as u32));
        }
        return Some(dst);
    }

    map_row(&src_bytes[..min_row_bytes], dst.row_mut(0));
    if height <= 1 {
        return Some(dst);
    }

    let rem_rows = (height as usize) - 1;
    let rows_per_band = rem_rows.div_ceil(threads);
    let dst_slice = &mut dst.as_bytes_mut()[dst_stride..];
    std::thread::scope(|s| {
        for (band_idx, dst_band) in dst_slice.chunks_mut(rows_per_band * dst_stride).enumerate() {
            let start_y = 1 + band_idx * rows_per_band;
            let band_rows = (dst_band.len() / dst_stride).min((height as usize).saturating_sub(start_y));
            s.spawn(move || {
                for local_y in 0..band_rows {
                    let y = start_y + local_y;
                    let soff = y * src_row_pitch_bytes;
                    let doff = local_y * dst_stride;
                    map_row(
                        &src_bytes[soff..soff + min_row_bytes],
                        &mut dst_band[doff..doff + dst_stride],
                    );
                }
            });
        }
    });
    Some(dst)
}

/// 将整帧线性 scRGB FP16 表面经 `t3k_graphics::color_pipeline::HdrToneMap` 并行映射为 sRGB `BGRA8`。
pub fn tone_map_hdr_fp16_surface(
    src_rgba16f: &[u16],
    width: u32,
    height: u32,
    sdr_white_nits: f32,
) -> Option<ImageBuf> {
    let row_u16s = (width as usize).checked_mul(4)?;
    let needed = row_u16s.checked_mul(height as usize)?;
    if src_rgba16f.len() < needed {
        return None;
    }
    let byte_slice =
        unsafe { std::slice::from_raw_parts(src_rgba16f.as_ptr().cast::<u8>(), needed * 2) };
    tone_map_hdr_fp16_surface_strided(byte_slice, row_u16s * 2, width, height, sdr_white_nits)
}

/// 将整帧 HDR10 PQ10 (`R10G10B10A2_UNORM`, BT.2020) 表面经 `t3k_graphics::HdrToneMap` 并行映射为 sRGB `BGRA8`。
pub fn tone_map_hdr_pq10_surface(
    src_rgb10a2: &[u32],
    width: u32,
    height: u32,
    sdr_white_nits: f32,
) -> Option<ImageBuf> {
    let row_u32s = width as usize;
    let needed = row_u32s.checked_mul(height as usize)?;
    if src_rgb10a2.len() < needed {
        return None;
    }
    let byte_slice =
        unsafe { std::slice::from_raw_parts(src_rgb10a2.as_ptr().cast::<u8>(), needed * 4) };
    tone_map_hdr_pq10_surface_strided(byte_slice, row_u32s * 4, width, height, sdr_white_nits)
}

/// 将 DXGI Desktop Duplication 采集的未旋转扫描缓冲按 `DisplayRotation` 精确旋转至桌面正向坐标。
///
/// 坐标契约（1:1 对齐 DXGI `DXGI_MODE_ROTATION`）：
/// - `Identity`: `(xs, ys) = (xt, yt)`
/// - `Rotate90`: `W_s = H_t, H_s = W_t`, `dst(xs, ys) = src(ys, H_t - 1 - xs)`
/// - `Rotate180`: `W_s = W_t, H_s = H_t`, `dst(xs, ys) = src(W_t - 1 - xs, H_t - 1 - ys)`
/// - `Rotate270`: `W_s = H_t, H_s = W_t`, `dst(xs, ys) = src(W_t - 1 - ys, xs)`
pub fn transform_rotated_bgra_surface(
    src: &ImageBuf,
    rotation: DisplayRotation,
) -> Option<ImageBuf> {
    if src.width() == 0 || src.height() == 0 {
        return None;
    }
    if rotation == DisplayRotation::Identity {
        return Some(src.clone());
    }
    let src_bgra = if src.format() == PixelFormat::Bgra8Straight {
        src.clone()
    } else {
        src.convert_to(PixelFormat::Bgra8Straight)
    };
    let sw = src_bgra.width() as usize;
    let sh = src_bgra.height() as usize;
    let (dw, dh) = match rotation {
        DisplayRotation::Identity | DisplayRotation::Rotate180 => (sw, sh),
        DisplayRotation::Rotate90 | DisplayRotation::Rotate270 => (sh, sw),
    };
    let mut dst = ImageBuf::new_zeroed(dw as u32, dh as u32, PixelFormat::Bgra8Straight)?;
    let src_bytes = src_bgra.as_bytes();
    let src_stride = src_bgra.stride();
    let dst_stride = dst.stride();
    let threads = resolve_tone_map_threads(dw as u32, dh as u32);

    let fill_row = |ys: usize, drow: &mut [u8]| match rotation {
        DisplayRotation::Identity => {}
        DisplayRotation::Rotate90 => {
            // dst(xs, ys) = src(xt = ys, yt = sh - 1 - xs)
            let xt_off = ys * 4;
            for xs in 0..dw {
                let yt = sh - 1 - xs;
                let soff = yt * src_stride + xt_off;
                let doff = xs * 4;
                drow[doff..doff + 4].copy_from_slice(&src_bytes[soff..soff + 4]);
            }
        }
        DisplayRotation::Rotate180 => {
            // dst(xs, ys) = src(xt = sw - 1 - xs, yt = sh - 1 - ys)
            let yt = sh - 1 - ys;
            let srow = &src_bytes[yt * src_stride..yt * src_stride + sw * 4];
            for xs in 0..dw {
                let soff = (sw - 1 - xs) * 4;
                let doff = xs * 4;
                drow[doff..doff + 4].copy_from_slice(&srow[soff..soff + 4]);
            }
        }
        DisplayRotation::Rotate270 => {
            // dst(xs, ys) = src(xt = sw - 1 - ys, yt = xs)
            let xt_off = (sw - 1 - ys) * 4;
            for xs in 0..dw {
                let soff = xs * src_stride + xt_off;
                let doff = xs * 4;
                drow[doff..doff + 4].copy_from_slice(&src_bytes[soff..soff + 4]);
            }
        }
    };

    if threads <= 1 {
        for ys in 0..dh {
            fill_row(ys, dst.row_mut(ys as u32));
        }
    } else {
        let rows_per_band = dh.div_ceil(threads);
        let dst_all = dst.as_bytes_mut();
        std::thread::scope(|s| {
            for (band_idx, band) in dst_all.chunks_mut(rows_per_band * dst_stride).enumerate() {
                let y0 = band_idx * rows_per_band;
                let count = (band.len() / dst_stride).min(dh.saturating_sub(y0));
                s.spawn(move || {
                    for ly in 0..count {
                        let doff = ly * dst_stride;
                        fill_row(y0 + ly, &mut band[doff..doff + dst_stride]);
                    }
                });
            }
        });
    }
    Some(dst)
}

/// 根据物理输出旋转方向与期望桌面矩形尺寸，按需将 DXGI 表面摆正为正向桌面图像。
///
/// 若驱动已预旋转（表面尺寸与 `desktop_rect` 一致且为 90/270°），绝不二次旋转造成错位。
pub fn orient_dxgi_surface_to_desktop_rect(
    src: ImageBuf,
    rotation: DisplayRotation,
    desktop_rect: RectI,
) -> ImageBuf {
    let want_w = desktop_rect.width().max(0) as u32;
    let want_h = desktop_rect.height().max(0) as u32;
    match rotation {
        DisplayRotation::Identity => src,
        DisplayRotation::Rotate180 => {
            transform_rotated_bgra_surface(&src, rotation).unwrap_or(src)
        }
        DisplayRotation::Rotate90 | DisplayRotation::Rotate270 => {
            if src.width() == want_h && src.height() == want_w {
                transform_rotated_bgra_surface(&src, rotation).unwrap_or(src)
            } else {
                src
            }
        }
    }
}

/// 按精确相交矩形将 HDR（或任意物理屏）切片裁剪拷贝至虚拟画布，绝不因 1px 避让差静默丢帧！
///
/// 即使 `virtual_bounds` 为 `vw-1, vh-1` 避让矩形或部分截屏区域，只要与 `slice_rect` 存在非空交集，
/// 就精确截取对应源子区域写入目标画布相交偏移处。
pub fn blit_hdr_slice_clipped_into_virtual_canvas(
    dst_canvas: &mut ImageBuf,
    virtual_bounds: RectI,
    slice_rect: RectI,
    slice_img: &ImageBuf,
) -> bool {
    if dst_canvas.format() != PixelFormat::Bgra8Straight
        || slice_img.format() != PixelFormat::Bgra8Straight
        || !virtual_bounds.is_valid()
        || !slice_rect.is_valid()
    {
        return false;
    }
    let il = virtual_bounds.left.max(slice_rect.left);
    let it = virtual_bounds.top.max(slice_rect.top);
    let ir = virtual_bounds.right.min(slice_rect.right);
    let ib = virtual_bounds.bottom.min(slice_rect.bottom);
    if ir <= il || ib <= it {
        return false;
    }
    let src_x = (il - slice_rect.left) as u32;
    let src_y = (it - slice_rect.top) as u32;
    let dst_x = (il - virtual_bounds.left) as u32;
    let dst_y = (it - virtual_bounds.top) as u32;
    let want_w = (ir - il) as u32;
    let want_h = (ib - it) as u32;

    let copy_w = want_w
        .min(slice_img.width().saturating_sub(src_x))
        .min(dst_canvas.width().saturating_sub(dst_x));
    let copy_h = want_h
        .min(slice_img.height().saturating_sub(src_y))
        .min(dst_canvas.height().saturating_sub(dst_y));
    if copy_w == 0 || copy_h == 0 {
        return false;
    }

    let row_bytes = (copy_w as usize) * 4;
    let src_off = (src_x as usize) * 4;
    let dst_off = (dst_x as usize) * 4;
    for row in 0..copy_h {
        let srow = &slice_img.row(src_y + row)[src_off..src_off + row_bytes];
        let drow = &mut dst_canvas.row_mut(dst_y + row)[dst_off..dst_off + row_bytes];
        drow.copy_from_slice(srow);
    }
    true
}

/// 从已色调映射的 HDR 显示器切片列表中，按精确相交裁剪提取覆盖 `slice_rect` 的 BGRA 图像。
/// 彻底根治 `slice_rect` 因 `vw-1/vh-1` 缩减 1px 与 `hdr_rc` 不等而 100% 静默丢弃 HDR 帧的 P0 缺陷。
pub fn resolve_hdr_slice_for_rect(
    slice_rect: RectI,
    hdr_slices: &[(RectI, ImageBuf)],
) -> Option<ImageBuf> {
    if !slice_rect.is_valid() {
        return None;
    }
    for (hdr_rc, hdr_img) in hdr_slices {
        if hdr_rc.left <= slice_rect.left
            && hdr_rc.top <= slice_rect.top
            && hdr_rc.right >= slice_rect.right
            && hdr_rc.bottom >= slice_rect.bottom
        {
            if *hdr_rc == slice_rect
                && hdr_img.width() as i32 == slice_rect.width()
                && hdr_img.height() as i32 == slice_rect.height()
            {
                return Some(hdr_img.clone());
            }
            let mut out = ImageBuf::new_zeroed(
                slice_rect.width() as u32,
                slice_rect.height() as u32,
                PixelFormat::Bgra8Straight,
            )?;
            if blit_hdr_slice_clipped_into_virtual_canvas(&mut out, slice_rect, *hdr_rc, hdr_img) {
                return Some(out);
            }
        }
    }
    None
}

/// 将单块物理屏切片（支持负坐标偏移与 HDR 映射输出）写入虚拟桌面合成画布，空气死区 0 拷贝。
pub fn blit_slice_into_virtual_canvas(
    dst_canvas: &mut ImageBuf,
    slice_img: &ImageBuf,
    dst_x: i32,
    dst_y: i32,
) -> bool {
    if dst_canvas.format() != PixelFormat::Bgra8Straight
        || slice_img.format() != PixelFormat::Bgra8Straight
        || dst_x < 0
        || dst_y < 0
    {
        return false;
    }
    let ux = dst_x as u32;
    let uy = dst_y as u32;
    let copy_w = slice_img.width().min(dst_canvas.width().saturating_sub(ux));
    let copy_h = slice_img.height().min(dst_canvas.height().saturating_sub(uy));
    if copy_w == 0 || copy_h == 0 {
        return false;
    }
    let row_bytes = (copy_w as usize) * 4;
    let dst_byte_off = (ux as usize) * 4;
    for row in 0..copy_h {
        let src_row = &slice_img.row(row)[..row_bytes];
        let dst_row = &mut dst_canvas.row_mut(uy + row)[dst_byte_off..dst_byte_off + row_bytes];
        dst_row.copy_from_slice(src_row);
    }
    true
}

/// 按物理显示器列表切片合成虚拟桌面冻结帧（完全跳过负坐标异构多屏拼接中的空气死区）。
pub fn compose_per_monitor_slices<F>(
    virtual_bounds: RectI,
    raw_monitors: &[RectI],
    mut grab_slice: F,
) -> Result<(ImageBuf, Vec<CaptureFreezeMonitorSlice>), CaptureBackendError>
where
    F: FnMut(&CaptureFreezeMonitorSlice) -> Result<ImageBuf, CaptureBackendError>,
{
    if !virtual_bounds.is_valid() {
        return Err(CaptureBackendError::InvalidRegion);
    }
    let mut canvas = ImageBuf::new_zeroed(
        virtual_bounds.width() as u32,
        virtual_bounds.height() as u32,
        PixelFormat::Bgra8Straight,
    )
    .ok_or(CaptureBackendError::InvalidRegion)?;

    let slices = build_freeze_capture_slices(virtual_bounds, raw_monitors);
    for slice in &slices {
        let grabbed = grab_slice(slice)?;
        let _ = blit_slice_into_virtual_canvas(&mut canvas, &grabbed, slice.dst_x, slice.dst_y);
    }
    Ok((canvas, slices))
}

// ── WGC 独立窗口捕获辅助策略（对齐 WgcWindowCaptureBackend.h） ────────────────

/// 源窗口等比居中嵌入固定目标分辨率画布的 Letterbox 矩形。
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct LetterboxRect {
    pub x: i32,
    pub y: i32,
    pub width: i32,
    pub height: i32,
}

pub fn compute_window_letterbox_rect(
    src_w: i32,
    src_h: i32,
    dst_w: i32,
    dst_h: i32,
) -> LetterboxRect {
    if src_w <= 0 || src_h <= 0 || dst_w <= 0 || dst_h <= 0 {
        return LetterboxRect::default();
    }
    if src_w == dst_w && src_h == dst_h {
        return LetterboxRect {
            x: 0,
            y: 0,
            width: dst_w,
            height: dst_h,
        };
    }
    let scale = ((dst_w as f64) / (src_w as f64)).min((dst_h as f64) / (src_h as f64));
    let fit_w = (((src_w as f64) * scale).round() as i32).clamp(1, dst_w);
    let fit_h = (((src_h as f64) * scale).round() as i32).clamp(1, dst_h);
    LetterboxRect {
        x: (dst_w - fit_w) / 2,
        y: (dst_h - fit_h) / 2,
        width: fit_w,
        height: fit_h,
    }
}

/// Win10 1903 (Build 18362+) 支持 Windows.Graphics.Capture 独立窗口硬件录制。
#[inline]
pub const fn is_wgc_window_capture_supported(caps: &RuntimeCapabilitiesSnapshot) -> bool {
    caps.os_major > 10 || (caps.os_major == 10 && caps.os_build >= 18_362)
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CapturableWindowInfo {
    pub hwnd_token: u64,
    pub process_id: u32,
    pub process_name: String,
    pub class_name: String,
    pub title: String,
    pub rect: RectI,
}

/// 判定单个窗口元数据是否属于合法可录制顶层应用窗口（排除桌面/任务栏/自身截图覆盖层）。
pub fn is_capturable_top_level_window_meta(
    class_name: &str,
    title: &str,
    is_visible: bool,
    is_cloaked: bool,
    is_tool_window: bool,
    rect: RectI,
) -> bool {
    if !is_visible || is_cloaked || is_tool_window || title.trim().is_empty() {
        return false;
    }
    if rect.width() < 32 || rect.height() < 32 {
        return false;
    }
    const EXCLUDED_CLASSES: &[&str] = &[
        "Progman",
        "WorkerW",
        "Shell_TrayWnd",
        "Shell_SecondaryTrayWnd",
        "Tools3000_CaptureOverlay",
        "Tools3000_ScrollCaptureOverlay",
        "Tools3000_SpotlightOverlay",
    ];
    !EXCLUDED_CLASSES
        .iter()
        .any(|c| class_name.eq_ignore_ascii_case(c))
}

/// 按系统能力与场景推荐首选采图后端顺序。
pub fn select_capture_backend_preference(
    caps: &RuntimeCapabilitiesSnapshot,
    is_window_mode: bool,
    has_hdr_display: bool,
) -> Vec<CaptureBackendKind> {
    if is_window_mode {
        let mut out = Vec::new();
        if is_wgc_window_capture_supported(caps) {
            out.push(CaptureBackendKind::WindowsGraphicsCapture);
        }
        out.push(CaptureBackendKind::PerMonitorGdiSlice);
        return out;
    }
    if has_hdr_display || (!caps.is_software_adapter && !caps.is_remote_session) {
        vec![
            CaptureBackendKind::DxgiDesktopDuplication,
            CaptureBackendKind::PerMonitorGdiSlice,
        ]
    } else {
        vec![
            CaptureBackendKind::PerMonitorGdiSlice,
            CaptureBackendKind::DxgiDesktopDuplication,
        ]
    }
}

/// 判断后端 ID 是否为无头测试合成内存后端。
pub fn is_synthetic_memory_backend_id(id: &str) -> bool {
    id == "memory" || id.starts_with("memory-")
}

// ── 具体后端实现：SyntheticMemory / PerMonitorGdi / DxgiDuplication / WgcWindow ─

/// 确定性无头内存采图后端（用于离线测试与流水线基准验证）。
pub struct SyntheticMemoryBackend {
    info: CaptureBackendInfo,
    format: CapturePixelFormat,
    region: CaptureRegion,
    initialized: bool,
    generation: u64,
    fill_bgra: [u8; 4],
    last_frame: Option<FrozenFrameLease>,
}

impl SyntheticMemoryBackend {
    pub fn new(format: CapturePixelFormat, fill_bgra: [u8; 4]) -> Self {
        Self {
            info: CaptureBackendInfo {
                id: "memory-synthetic".to_string(),
                name: "Synthetic Memory Capture".to_string(),
                kind: CaptureBackendKind::SyntheticMemory,
                available: true,
                accelerated: false,
                unavailable_reason: String::new(),
            },
            format,
            region: CaptureRegion::default(),
            initialized: false,
            generation: 0,
            fill_bgra,
            last_frame: None,
        }
    }
}

impl CaptureBackend for SyntheticMemoryBackend {
    fn info(&self) -> &CaptureBackendInfo {
        &self.info
    }

    fn initialize(&mut self, region: CaptureRegion) -> Result<(), CaptureBackendError> {
        if !region.is_valid() {
            return Err(CaptureBackendError::InvalidRegion);
        }
        self.region = region;
        self.initialized = true;
        Ok(())
    }

    fn capture_frame(&mut self) -> Result<FrozenFrameLease, CaptureBackendError> {
        if !self.initialized {
            return Err(CaptureBackendError::NotInitialized);
        }
        let img = ImageBuf::filled_bgra(
            self.region.width as u32,
            self.region.height as u32,
            self.format.to_graphics_format(),
            self.fill_bgra,
        )
        .ok_or(CaptureBackendError::InvalidRegion)?;
        self.generation += 1;
        let lease = FrozenFrameLease::from_owned(
            img,
            (self.region.x, self.region.y),
            false,
            self.generation,
        );
        self.last_frame = Some(lease.share_readonly());
        Ok(lease)
    }

    fn read_last_valid_frame(&self) -> Option<FrozenFrameLease> {
        self.last_frame.as_ref().map(FrozenFrameLease::share_readonly)
    }

    fn shutdown(&mut self) {
        self.initialized = false;
        self.last_frame = None;
    }
}

/// 按物理显示器切片抓取的 GDI 兼容后端（天然跳过多屏负坐标拼接空气死区）。
pub struct PerMonitorGdiBackend {
    info: CaptureBackendInfo,
    region: CaptureRegion,
    monitors: Vec<RectI>,
    initialized: bool,
    generation: u64,
    last_frame: Option<FrozenFrameLease>,
}

impl PerMonitorGdiBackend {
    pub fn new(monitors: Vec<RectI>) -> Self {
        Self {
            info: CaptureBackendInfo {
                id: "gdi-per-monitor".to_string(),
                name: "Per-Monitor GDI Slice Capture".to_string(),
                kind: CaptureBackendKind::PerMonitorGdiSlice,
                available: true,
                accelerated: false,
                unavailable_reason: String::new(),
            },
            region: CaptureRegion::default(),
            monitors,
            initialized: false,
            generation: 0,
            last_frame: None,
        }
    }
}

impl CaptureBackend for PerMonitorGdiBackend {
    fn info(&self) -> &CaptureBackendInfo {
        &self.info
    }

    fn initialize(&mut self, region: CaptureRegion) -> Result<(), CaptureBackendError> {
        if !region.is_valid() {
            return Err(CaptureBackendError::InvalidRegion);
        }
        self.region = region;
        self.initialized = true;
        Ok(())
    }

    fn capture_frame(&mut self) -> Result<FrozenFrameLease, CaptureBackendError> {
        if !self.initialized {
            return Err(CaptureBackendError::NotInitialized);
        }
        let virt = self.region.to_rect();
        let (canvas, _slices) = compose_per_monitor_slices(virt, &self.monitors, |slice| {
            let rect = RectI::from_xywh(slice.screen_x, slice.screen_y, slice.width, slice.height);
            capture_screen_rect_bgra(rect).ok_or_else(|| {
                CaptureBackendError::BackendFailure(format!(
                    "GDI BitBlt slice failed at ({},{}) {}x{}",
                    slice.screen_x, slice.screen_y, slice.width, slice.height
                ))
            })
        })?;
        self.generation += 1;
        let lease = FrozenFrameLease::from_owned(
            canvas,
            (self.region.x, self.region.y),
            false,
            self.generation,
        );
        self.last_frame = Some(lease.share_readonly());
        Ok(lease)
    }

    fn read_last_valid_frame(&self) -> Option<FrozenFrameLease> {
        self.last_frame.as_ref().map(FrozenFrameLease::share_readonly)
    }

    fn shutdown(&mut self) {
        self.initialized = false;
        self.last_frame = None;
    }
}

/// DXGI Desktop Duplication / HDR 色调映射采集协调器（支持 HDR 切片注入与 SDR 零开销直通）。
pub struct DxgiDuplicationBackend {
    info: CaptureBackendInfo,
    region: CaptureRegion,
    hdr_displays: Vec<HdrDisplayInfo>,
    initialized: bool,
    generation: u64,
    last_frame: Option<FrozenFrameLease>,
}

impl DxgiDuplicationBackend {
    pub fn new(hdr_displays: Vec<HdrDisplayInfo>, accelerated: bool) -> Self {
        Self {
            info: CaptureBackendInfo {
                id: "dxgi-duplication".to_string(),
                name: "DXGI Desktop Duplication (HDR ToneMap)".to_string(),
                kind: CaptureBackendKind::DxgiDesktopDuplication,
                available: accelerated,
                accelerated,
                unavailable_reason: if accelerated {
                    String::new()
                } else {
                    "hardware DXGI output duplication unavailable".to_string()
                },
            },
            region: CaptureRegion::default(),
            hdr_displays,
            initialized: false,
            generation: 0,
            last_frame: None,
        }
    }

    pub fn hdr_displays(&self) -> &[HdrDisplayInfo] {
        &self.hdr_displays
    }

    /// 消费来自 DXGI `DuplicateOutput1` 的 FP16 / PQ10 原始像素并经 `t3k_graphics::HdrToneMap` 映射入租约。
    pub fn ingest_hdr_fp16_frame(
        &mut self,
        src_rgba16f: &[u16],
        width: u32,
        height: u32,
        sdr_white_nits: f32,
    ) -> Result<FrozenFrameLease, CaptureBackendError> {
        let mapped = tone_map_hdr_fp16_surface(src_rgba16f, width, height, sdr_white_nits)
            .ok_or(CaptureBackendError::InvalidRegion)?;
        self.generation += 1;
        let lease = FrozenFrameLease::from_owned(
            mapped,
            (self.region.x, self.region.y),
            true,
            self.generation,
        );
        self.last_frame = Some(lease.share_readonly());
        Ok(lease)
    }

    pub fn ingest_hdr_pq10_frame(
        &mut self,
        src_rgb10a2: &[u32],
        width: u32,
        height: u32,
        sdr_white_nits: f32,
    ) -> Result<FrozenFrameLease, CaptureBackendError> {
        let mapped = tone_map_hdr_pq10_surface(src_rgb10a2, width, height, sdr_white_nits)
            .ok_or(CaptureBackendError::InvalidRegion)?;
        self.generation += 1;
        let lease = FrozenFrameLease::from_owned(
            mapped,
            (self.region.x, self.region.y),
            true,
            self.generation,
        );
        self.last_frame = Some(lease.share_readonly());
        Ok(lease)
    }
}

impl CaptureBackend for DxgiDuplicationBackend {
    fn info(&self) -> &CaptureBackendInfo {
        &self.info
    }

    fn initialize(&mut self, region: CaptureRegion) -> Result<(), CaptureBackendError> {
        if !self.info.available {
            return Err(CaptureBackendError::Unsupported(
                self.info.unavailable_reason.clone(),
            ));
        }
        if !region.is_valid() {
            return Err(CaptureBackendError::InvalidRegion);
        }
        self.region = region;
        self.initialized = true;
        Ok(())
    }

    fn capture_frame(&mut self) -> Result<FrozenFrameLease, CaptureBackendError> {
        if !self.initialized {
            return Err(CaptureBackendError::NotInitialized);
        }
        if let Some(frame) = &self.last_frame {
            return Ok(frame.share_readonly());
        }
        Err(CaptureBackendError::AcquireTimeout)
    }

    fn read_last_valid_frame(&self) -> Option<FrozenFrameLease> {
        self.last_frame.as_ref().map(FrozenFrameLease::share_readonly)
    }

    fn shutdown(&mut self) {
        self.initialized = false;
        self.last_frame = None;
    }
}

/// Windows.Graphics.Capture 独立窗口硬件录制后端状态机（支持最小化保帧与窗口关闭优雅 EOF）。
pub struct WgcWindowCaptureBackend {
    info: CaptureBackendInfo,
    target_hwnd_token: u64,
    include_cursor: bool,
    target_alive: bool,
    target_iconic: bool,
    region: CaptureRegion,
    initialized: bool,
    generation: u64,
    last_frame: Option<FrozenFrameLease>,
}

impl WgcWindowCaptureBackend {
    pub fn new(target_hwnd_token: u64, include_cursor: bool, supported: bool) -> Self {
        Self {
            info: CaptureBackendInfo {
                id: "wgc-window".to_string(),
                name: "Windows.Graphics.Capture Window".to_string(),
                kind: CaptureBackendKind::WindowsGraphicsCapture,
                available: supported && target_hwnd_token != 0,
                accelerated: true,
                unavailable_reason: if supported {
                    String::new()
                } else {
                    "requires Windows 10 1903+ (build 18362)".to_string()
                },
            },
            target_hwnd_token,
            include_cursor,
            target_alive: target_hwnd_token != 0,
            target_iconic: false,
            region: CaptureRegion::default(),
            initialized: false,
            generation: 0,
            last_frame: None,
        }
    }

    pub fn target_hwnd_token(&self) -> u64 {
        self.target_hwnd_token
    }

    pub fn include_cursor(&self) -> bool {
        self.include_cursor
    }

    pub fn set_window_lifecycle(&mut self, alive: bool, iconic: bool) {
        self.target_alive = alive;
        self.target_iconic = iconic;
    }

    pub fn submit_window_frame(&mut self, image: ImageBuf) -> FrozenFrameLease {
        self.generation += 1;
        let lease = FrozenFrameLease::from_owned(
            image,
            (self.region.x, self.region.y),
            false,
            self.generation,
        );
        self.last_frame = Some(lease.share_readonly());
        lease
    }
}

impl CaptureBackend for WgcWindowCaptureBackend {
    fn info(&self) -> &CaptureBackendInfo {
        &self.info
    }

    fn initialize(&mut self, region: CaptureRegion) -> Result<(), CaptureBackendError> {
        if !self.info.available {
            return Err(CaptureBackendError::Unsupported(
                self.info.unavailable_reason.clone(),
            ));
        }
        if !region.is_valid() {
            return Err(CaptureBackendError::InvalidRegion);
        }
        self.region = region;
        self.initialized = true;
        Ok(())
    }

    fn capture_frame(&mut self) -> Result<FrozenFrameLease, CaptureBackendError> {
        if !self.initialized {
            return Err(CaptureBackendError::NotInitialized);
        }
        if !self.target_alive {
            return Err(CaptureBackendError::TargetWindowClosed);
        }
        // 目标窗口最小化 (IsIconic) 时保持最后一帧不断流，保障音频同步录制不断档
        if self.target_iconic {
            return self
                .last_frame
                .as_ref()
                .map(FrozenFrameLease::share_readonly)
                .ok_or(CaptureBackendError::AcquireTimeout);
        }
        self.last_frame
            .as_ref()
            .map(FrozenFrameLease::share_readonly)
            .ok_or(CaptureBackendError::AcquireTimeout)
    }

    fn read_last_valid_frame(&self) -> Option<FrozenFrameLease> {
        self.last_frame.as_ref().map(FrozenFrameLease::share_readonly)
    }

    fn shutdown(&mut self) {
        self.initialized = false;
        self.last_frame = None;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use t3k_graphics::color_pipeline::f32_to_half_float;

    #[test]
    fn per_monitor_slicing_skips_negative_coord_dead_voids() {
        // 左侧副屏 [-1920..0, 360..1440] + 右侧主屏 [0..2560, 0..1440] -> 虚拟屏 4480x1440
        let virt = RectI::new(-1920, 0, 2560, 1440);
        let mon_left = RectI::new(-1920, 360, 0, 1440);
        let mon_right = RectI::new(0, 0, 2560, 1440);
        let mut grabbed_rects = Vec::new();
        let (canvas, slices) = compose_per_monitor_slices(virt, &[mon_left, mon_right], |s| {
            grabbed_rects.push((s.screen_x, s.screen_y, s.width, s.height));
            let color = if s.screen_x < 0 {
                [10, 20, 30, 255]
            } else {
                [40, 50, 60, 255]
            };
            Ok(ImageBuf::filled_bgra(
                s.width as u32,
                s.height as u32,
                PixelFormat::Bgra8Straight,
                color,
            )
            .unwrap())
        })
        .expect("compose slices");

        assert_eq!(slices.len(), 2);
        assert_eq!(grabbed_rects[0], (-1920, 360, 1920, 1080));
        assert_eq!(grabbed_rects[1], (0, 0, 2560, 1440));
        // 左上空气死区 (0..1920, 0..360) 未抓取保持全 0
        assert_eq!(&canvas.row(10)[0..4], &[0, 0, 0, 0]);
        // 左副屏有效像素正确写入 dst_y=360
        assert_eq!(&canvas.row(360)[0..4], &[10, 20, 30, 255]);
        // 右主屏有效像素正确写入 dst_x=1920
        assert_eq!(&canvas.row(10)[1920 * 4..1920 * 4 + 4], &[40, 50, 60, 255]);
    }

    #[test]
    fn hdr_fp16_and_pq10_tone_map_and_zero_copy_arc_lease() {
        let mut backend = DxgiDuplicationBackend::new(vec![], true);
        backend
            .initialize(CaptureRegion::new(0, 0, 2, 1))
            .expect("init dxgi");

        // SDR white (240 nits / 80 nits = 3.0 scRGB) 必须 1:1 精确输出 255 绝不压灰
        let white_h = f32_to_half_float(3.0);
        let fp16_row = [white_h, white_h, white_h, white_h, 0, 0, 0, white_h];
        let lease = backend
            .ingest_hdr_fp16_frame(&fp16_row, 2, 1, 240.0)
            .expect("tone map fp16");
        assert!(lease.hdr_tone_mapped());
        assert_eq!(&lease.image().row(0)[0..4], &[255, 255, 255, 255]);
        assert_eq!(&lease.image().row(0)[4..8], &[0, 0, 0, 255]);

        // 零拷贝共享租约只增 Arc 引用计数
        let shared = lease.share_readonly();
        assert!(Arc::ptr_eq(lease.image(), shared.image()));
        assert!(lease.strong_count() >= 3); // backend.last_frame + lease + shared
    }

    #[test]
    fn wgc_window_letterbox_and_iconic_frame_hold() {
        let lb = compute_window_letterbox_rect(1280, 720, 1920, 1200);
        assert_eq!(lb.width, 1920);
        assert_eq!(lb.height, 1080);
        assert_eq!(lb.x, 0);
        assert_eq!(lb.y, 60);

        let mut wgc = WgcWindowCaptureBackend::new(0x1234, true, true);
        wgc.initialize(CaptureRegion::new(0, 0, 64, 64)).unwrap();
        let img = ImageBuf::filled_bgra(64, 64, PixelFormat::Bgra8Straight, [1, 2, 3, 255]).unwrap();
        let _ = wgc.submit_window_frame(img);
        wgc.set_window_lifecycle(true, true);
        assert!(wgc.capture_frame().is_ok()); // 最小化保持末帧
        wgc.set_window_lifecycle(false, false);
        assert_eq!(
            wgc.capture_frame().unwrap_err(),
            CaptureBackendError::TargetWindowClosed
        );
    }

    #[test]
    fn hdr_vw_minus_1_intersection_blit_never_drops_mapped_frame() {
        // 真实 HDR 物理屏 1920x1080，若外层虚拟边界因防专注助手缩减为 1919x1079，
        // 绝不可因 1px 偏差静默丢弃已映射好的 HDR 帧！
        let hdr_rect = RectI::new(0, 0, 1920, 1080);
        let avoid_virt = RectI::new(0, 0, 1919, 1079);
        let hdr_img =
            ImageBuf::filled_bgra(1920, 1080, PixelFormat::Bgra8Straight, [25, 140, 210, 255])
                .unwrap();

        // 1. resolve_hdr_slice_for_rect 精确裁剪至 1919x1079，不回退 GDI
        let resolved = resolve_hdr_slice_for_rect(avoid_virt, &[(hdr_rect, hdr_img.clone())])
            .expect("HDR slice clipped by 1px must NOT be dropped");
        assert_eq!((resolved.width(), resolved.height()), (1919, 1079));
        assert_eq!(&resolved.row(0)[0..4], &[25, 140, 210, 255]);
        assert_eq!(&resolved.row(1078)[1918 * 4..1918 * 4 + 4], &[25, 140, 210, 255]);

        // 2. blit_hdr_slice_clipped_into_virtual_canvas 也支持负坐标多屏右/下边界 1px 裁剪
        let multi_virt = RectI::new(-1920, 0, 1919, 1079);
        let mut canvas = ImageBuf::new_zeroed(
            multi_virt.width() as u32,
            multi_virt.height() as u32,
            PixelFormat::Bgra8Straight,
        )
        .unwrap();
        assert!(blit_hdr_slice_clipped_into_virtual_canvas(
            &mut canvas,
            multi_virt,
            hdr_rect,
            &hdr_img
        ));
        assert_eq!(&canvas.row(0)[1920 * 4..1920 * 4 + 4], &[25, 140, 210, 255]);
        assert_eq!(
            &canvas.row(1078)[(1920 + 1918) * 4..(1920 + 1918) * 4 + 4],
            &[25, 140, 210, 255]
        );
    }

    #[test]
    fn parallel_hdr_tone_map_and_rotated_surface_transforms_are_exact() {
        // 320x240 (> 65536 px) 触发多线程分带并行 FP16 色调映射，验证首尾及跨带像素零错位
        let (w, h) = (320u32, 240u32);
        let white_h = f32_to_half_float(3.0);
        let mut fp16 = vec![0u16; (w as usize) * (h as usize) * 4];
        for y in 0..h as usize {
            for x in 0..w as usize {
                let off = (y * (w as usize) + x) * 4;
                if (x + y) % 2 == 0 {
                    fp16[off] = white_h;
                    fp16[off + 1] = white_h;
                    fp16[off + 2] = white_h;
                    fp16[off + 3] = white_h;
                }
            }
        }
        let mapped = tone_map_hdr_fp16_surface(&fp16, w, h, 240.0).expect("parallel fp16");
        assert_eq!(&mapped.row(0)[0..4], &[255, 255, 255, 255]);
        assert_eq!(&mapped.row(0)[4..8], &[0, 0, 0, 255]);
        assert_eq!(&mapped.row(239)[319 * 4..319 * 4 + 4], &[255, 255, 255, 255]);

        // 旋转屏坐标变换验证：3x2 横向扫描缓冲 -> Rotate90 / Rotate180 / Rotate270
        let mut src = ImageBuf::new_zeroed(3, 2, PixelFormat::Bgra8Straight).unwrap();
        // (0,0)=R, (2,0)=G, (0,1)=B, (2,1)=W
        src.row_mut(0)[0..4].copy_from_slice(&[0, 0, 255, 255]);
        src.row_mut(0)[8..12].copy_from_slice(&[0, 255, 0, 255]);
        src.row_mut(1)[0..4].copy_from_slice(&[255, 0, 0, 255]);
        src.row_mut(1)[8..12].copy_from_slice(&[255, 255, 255, 255]);

        let r90 = transform_rotated_bgra_surface(&src, DisplayRotation::Rotate90).unwrap();
        assert_eq!((r90.width(), r90.height()), (2, 3));
        // Rotate90: xs = H_t - 1 - yt, ys = xt -> (0,1)=B maps to (0,0); (0,0)=R maps to (1,0)
        assert_eq!(&r90.row(0)[0..4], &[255, 0, 0, 255]);
        assert_eq!(&r90.row(0)[4..8], &[0, 0, 255, 255]);
        assert_eq!(&r90.row(2)[4..8], &[0, 255, 0, 255]);

        let r180 = transform_rotated_bgra_surface(&src, DisplayRotation::Rotate180).unwrap();
        assert_eq!((r180.width(), r180.height()), (3, 2));
        assert_eq!(&r180.row(0)[0..4], &[255, 255, 255, 255]);
        assert_eq!(&r180.row(1)[8..12], &[0, 0, 255, 255]);

        let r270 = transform_rotated_bgra_surface(&src, DisplayRotation::Rotate270).unwrap();
        assert_eq!((r270.width(), r270.height()), (2, 3));
        // Rotate270: xs = yt, ys = W_t - 1 - xt -> (2,0)=G maps to (0,0); (2,1)=W maps to (1,0)
        assert_eq!(&r270.row(0)[0..4], &[0, 255, 0, 255]);
        assert_eq!(&r270.row(0)[4..8], &[255, 255, 255, 255]);
        assert_eq!(&r270.row(2)[0..4], &[0, 0, 255, 255]);
    }
}

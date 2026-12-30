//! 零 OpenCV 通用图像内存底座、不可变只读租约切片、64B/128B 安全 SWS 缓冲区与纯 Rust 高性能滤波引擎。
//!
//! 核心职责：
//! 1. 彻底替代原 C++ `cv::Mat` 与 `FrozenLeaseMatAllocator`，以 `ImageBuf` + `ImageLease` (`Arc<[u8]>`)
//!    提供线程安全零拷贝只读视图与 ROI 切片；
//! 2. `AlignedSwsBuffer` 固化 Issue `#556`（`394x64` 极扁分辨率 `STATUS_HEAP_CORRUPTION` 0xc0000374）
//!    永久免疫红线：起始地址 64B 对齐 + 行步长 64B 对齐 + 尾部 `>= 128B` 清零安全垫；
//! 3. 纯 Rust 可分离 1D 高斯模糊、3-Pass Box Blur、区域降采样、双线性升采样、色彩空间转换与
//!    饱和度提振（供 `FloatingGlassBar`、`BeautyShell`、`Collage` 共用）。

use std::sync::Arc;

use serde::{Deserialize, Serialize};

/// FFmpeg `libswscale` / SIMD（SSE / AVX2 / AVX-512 / NEON）强制起始地址与行步长对齐字节数。
pub const SWS_ROW_ALIGNMENT: usize = 64;

/// 尾部清零安全垫最小字节数（`>= 2 * AV_INPUT_BUFFER_PADDING_SIZE (64B)`，永久免疫 SIMD 末尾写穿/预读越界）。
pub const SWS_TAIL_PADDING_BYTES: usize = 128;

/// 图像最大安全维度上限（与 `FloatingGlassBar::captureScreenRectBgra` 保持一致，防恶意畸形尺寸 OOM）。
pub const MAX_SAFE_IMAGE_DIM: u32 = 32_768;

/// 统一像素内存布局枚举。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PixelFormat {
    /// 32bpp 预乘 Alpha BGRA（Direct2D / DirectComposition 原生首选格式）。
    Bgra8Premul,
    /// 32bpp 直通 Alpha BGRA（GDI DIBSection / PNG / 截屏原始帧缓冲格式）。
    Bgra8Straight,
    /// 24bpp 紧密 BGR（编码 / 视觉算法常用格式）。
    Bgr8,
    /// 8bpp 单通道灰度图。
    Gray8,
}

impl PixelFormat {
    /// 每像素字节数。
    #[inline]
    pub const fn bytes_per_pixel(self) -> usize {
        match self {
            Self::Bgra8Premul | Self::Bgra8Straight => 4,
            Self::Bgr8 => 3,
            Self::Gray8 => 1,
        }
    }

    #[inline]
    pub const fn has_alpha(self) -> bool {
        matches!(self, Self::Bgra8Premul | Self::Bgra8Straight)
    }

    #[inline]
    pub const fn is_premultiplied(self) -> bool {
        matches!(self, Self::Bgra8Premul)
    }
}

/// 拥有堆内存所有权的二维图像缓冲区（彻底替代 `cv::Mat`）。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ImageBuf {
    width: u32,
    height: u32,
    stride: usize,
    format: PixelFormat,
    data: Vec<u8>,
}

impl ImageBuf {
    /// 创建零填充的紧凑图像缓冲区（校验溢出与维度上限）。
    pub fn new_zeroed(width: u32, height: u32, format: PixelFormat) -> Option<Self> {
        if width == 0 || height == 0 || width > MAX_SAFE_IMAGE_DIM || height > MAX_SAFE_IMAGE_DIM {
            return None;
        }
        let stride = (width as usize).checked_mul(format.bytes_per_pixel())?;
        let total = stride.checked_mul(height as usize)?;
        Some(Self {
            width,
            height,
            stride,
            format,
            data: vec![0u8; total],
        })
    }

    /// 以显式字节缓冲与行步长构造图像缓冲区（严格校验缓冲长度 >= stride * height）。
    pub fn from_vec(
        width: u32,
        height: u32,
        stride: usize,
        format: PixelFormat,
        data: Vec<u8>,
    ) -> Option<Self> {
        if width == 0 || height == 0 || width > MAX_SAFE_IMAGE_DIM || height > MAX_SAFE_IMAGE_DIM {
            return None;
        }
        let min_row = (width as usize).checked_mul(format.bytes_per_pixel())?;
        if stride < min_row {
            return None;
        }
        let needed = stride.checked_mul(height as usize)?;
        if data.len() < needed {
            return None;
        }
        Some(Self {
            width,
            height,
            stride,
            format,
            data,
        })
    }

    /// 创建统一纯色填充图像（BGRA/BGR/Gray 均按对应通道数写入）。
    pub fn filled_bgra(width: u32, height: u32, format: PixelFormat, bgra: [u8; 4]) -> Option<Self> {
        let mut buf = Self::new_zeroed(width, height, format)?;
        let bpp = format.bytes_per_pixel();
        let gray = rgb_to_luma_u8(bgra[2], bgra[1], bgra[0]);
        for y in 0..height {
            let row = buf.row_mut(y);
            match format {
                PixelFormat::Bgra8Straight => {
                    for px in row.as_chunks_mut::<4>().0 {
                        *px = bgra;
                    }
                }
                PixelFormat::Bgra8Premul => {
                    let premul = premultiply_bgra_pixel(bgra);
                    for px in row.as_chunks_mut::<4>().0 {
                        *px = premul;
                    }
                }
                PixelFormat::Bgr8 => {
                    for px in row.chunks_exact_mut(bpp) {
                        px[0] = bgra[0];
                        px[1] = bgra[1];
                        px[2] = bgra[2];
                    }
                }
                PixelFormat::Gray8 => {
                    row.fill(gray);
                }
            }
        }
        Some(buf)
    }

    #[inline]
    pub const fn width(&self) -> u32 {
        self.width
    }

    #[inline]
    pub const fn height(&self) -> u32 {
        self.height
    }

    #[inline]
    pub const fn stride(&self) -> usize {
        self.stride
    }

    #[inline]
    pub const fn format(&self) -> PixelFormat {
        self.format
    }

    #[inline]
    pub fn tight_row_bytes(&self) -> usize {
        (self.width as usize) * self.format.bytes_per_pixel()
    }

    #[inline]
    pub fn is_tight(&self) -> bool {
        self.stride == self.tight_row_bytes()
    }

    #[inline]
    pub fn as_bytes(&self) -> &[u8] {
        &self.data
    }

    #[inline]
    pub fn as_bytes_mut(&mut self) -> &mut [u8] {
        &mut self.data
    }

    /// 读取第 `y` 行的有效像素切片（长度为 `width * bpp`）。
    #[inline]
    pub fn row(&self, y: u32) -> &[u8] {
        let start = (y as usize) * self.stride;
        let len = self.tight_row_bytes();
        &self.data[start..start + len]
    }

    /// 可变借用第 `y` 行的有效像素切片（长度为 `width * bpp`）。
    #[inline]
    pub fn row_mut(&mut self, y: u32) -> &mut [u8] {
        let start = (y as usize) * self.stride;
        let len = self.tight_row_bytes();
        &mut self.data[start..start + len]
    }

    /// 零拷贝移交底层缓冲为线程安全不可变只读租约 `ImageLease`（替代 `FrozenLeaseMatAllocator`）。
    pub fn into_lease(self) -> ImageLease {
        let shared: Arc<[u8]> = Arc::from(self.data);
        ImageLease {
            width: self.width,
            height: self.height,
            stride: self.stride,
            offset: 0,
            format: self.format,
            data: shared,
        }
    }

    /// 若步长含行尾填充则压紧为紧密连续 `ImageBuf`；若已紧密则直接克隆。
    pub fn to_tight(&self) -> Self {
        if self.is_tight() {
            return self.clone();
        }
        let tight_row = self.tight_row_bytes();
        let mut out = Vec::with_capacity(tight_row * (self.height as usize));
        for y in 0..self.height {
            out.extend_from_slice(self.row(y));
        }
        Self {
            width: self.width,
            height: self.height,
            stride: tight_row,
            format: self.format,
            data: out,
        }
    }

    /// 转换像素格式（支持 `Bgra8Premul` / `Bgra8Straight` / `Bgr8` / `Gray8` 全组合）。
    pub fn convert_to(&self, dst_format: PixelFormat) -> Self {
        convert_format(self, dst_format)
    }
}

/// 线程安全、零像素拷贝的不可变图像只读租约与 ROI 切片视图（替代 `FrozenLeaseMatAllocator`）。
///
/// 跨线程分享、ROI 裁切均仅递增 `Arc` 引用计数与调整 `offset`，绝不复制底层 4K/8K 像素页。
#[derive(Debug, Clone)]
pub struct ImageLease {
    width: u32,
    height: u32,
    stride: usize,
    offset: usize,
    format: PixelFormat,
    data: Arc<[u8]>,
}

impl ImageLease {
    /// 直接从共享 `Arc<[u8]>` 零拷贝构造不可变图像租约。
    pub fn from_arc(
        width: u32,
        height: u32,
        stride: usize,
        format: PixelFormat,
        data: Arc<[u8]>,
    ) -> Option<Self> {
        if width == 0 || height == 0 || width > MAX_SAFE_IMAGE_DIM || height > MAX_SAFE_IMAGE_DIM {
            return None;
        }
        let min_row = (width as usize).checked_mul(format.bytes_per_pixel())?;
        if stride < min_row {
            return None;
        }
        let required = stride
            .checked_mul((height - 1) as usize)?
            .checked_add(min_row)?;
        if data.len() < required {
            return None;
        }
        Some(Self {
            width,
            height,
            stride,
            offset: 0,
            format,
            data,
        })
    }

    #[inline]
    pub const fn width(&self) -> u32 {
        self.width
    }

    #[inline]
    pub const fn height(&self) -> u32 {
        self.height
    }

    #[inline]
    pub const fn stride(&self) -> usize {
        self.stride
    }

    #[inline]
    pub const fn format(&self) -> PixelFormat {
        self.format
    }

    /// 底层共享存储强引用计数（可用于零拷贝共享断言与冷路径内存回收监测）。
    #[inline]
    pub fn strong_count(&self) -> usize {
        Arc::strong_count(&self.data)
    }

    /// 底层共享缓冲起始指针（用于零拷贝地址一致性断言）。
    #[inline]
    pub fn backing_ptr(&self) -> *const u8 {
        self.data.as_ptr()
    }

    /// 零拷贝生成子矩形 ROI 只读租约切片（仅增加 `Arc` 计数与偏移，0 像素复制）。
    pub fn slice(&self, x: u32, y: u32, w: u32, h: u32) -> Option<Self> {
        if w == 0 || h == 0 {
            return None;
        }
        let end_x = x.checked_add(w)?;
        let end_y = y.checked_add(h)?;
        if end_x > self.width || end_y > self.height {
            return None;
        }
        let bpp = self.format.bytes_per_pixel();
        let rel_offset = (y as usize)
            .checked_mul(self.stride)?
            .checked_add((x as usize).checked_mul(bpp)?)?;
        let new_offset = self.offset.checked_add(rel_offset)?;
        Some(Self {
            width: w,
            height: h,
            stride: self.stride,
            offset: new_offset,
            format: self.format,
            data: Arc::clone(&self.data),
        })
    }

    /// 读取子切片的第 `y` 行有效像素字节。
    #[inline]
    pub fn row(&self, y: u32) -> &[u8] {
        let row_bytes = (self.width as usize) * self.format.bytes_per_pixel();
        let start = self.offset + (y as usize) * self.stride;
        &self.data[start..start + row_bytes]
    }

    /// 拷贝为独立紧密排布的可变 `ImageBuf`。
    pub fn to_owned_buf(&self) -> ImageBuf {
        let row_bytes = (self.width as usize) * self.format.bytes_per_pixel();
        let mut out = Vec::with_capacity(row_bytes * (self.height as usize));
        for y in 0..self.height {
            out.extend_from_slice(self.row(y));
        }
        ImageBuf {
            width: self.width,
            height: self.height,
            stride: row_bytes,
            format: self.format,
            data: out,
        }
    }
}

/// 将行字节数向上对齐至 64 字节边界，溢出或为 0 时返回 `None`。
#[inline]
pub const fn align_sws_stride_64(min_row_bytes: usize) -> Option<usize> {
    if min_row_bytes == 0 {
        return None;
    }
    let mask = SWS_ROW_ALIGNMENT - 1;
    match min_row_bytes.checked_add(mask) {
        Some(v) => Some(v & !mask),
        None => None,
    }
}

/// `AlignedSwsBuffer::prepare` 返回的安全借用视图（显式暴露对齐后的有效载荷切片与尾部安全垫）。
#[derive(Debug)]
pub struct SwsPreparedView<'a> {
    aligned_stride: usize,
    height: usize,
    payload_bytes: usize,
    slice_with_padding: &'a mut [u8],
}

impl<'a> SwsPreparedView<'a> {
    #[inline]
    pub const fn aligned_stride(&self) -> usize {
        self.aligned_stride
    }

    #[inline]
    pub const fn height(&self) -> usize {
        self.height
    }

    #[inline]
    pub const fn payload_bytes(&self) -> usize {
        self.payload_bytes
    }

    /// 返回 64 字节对齐首地址（用于传入 `libswscale` / SIMD FFI）。
    #[inline]
    pub fn as_ptr(&self) -> *const u8 {
        self.slice_with_padding.as_ptr()
    }

    /// 返回 64 字节对齐可变首地址（用于 `libswscale` 写入目标缓冲）。
    #[inline]
    pub fn as_mut_ptr(&mut self) -> *mut u8 {
        self.slice_with_padding.as_mut_ptr()
    }

    /// 仅有效载荷区（长度 `aligned_stride * height`）。
    #[inline]
    pub fn payload_mut(&mut self) -> &mut [u8] {
        &mut self.slice_with_padding[..self.payload_bytes]
    }

    /// 尾部 `>= 128B` 清零安全垫只读切片。
    #[inline]
    pub fn tail_padding(&self) -> &[u8] {
        &self.slice_with_padding[self.payload_bytes..]
    }

    /// 返回包含有效载荷与尾部安全垫的完整安全可读区间（长度 `payload_bytes + SWS_TAIL_PADDING_BYTES`）。
    #[inline]
    pub fn full_slice_with_padding(&self) -> &[u8] {
        self.slice_with_padding
    }
}

/// 可复用 64B 首址对齐 + 64B 行步长对齐 + 尾部 `>= 128B` 清零安全垫暂存缓冲区。
///
/// 永久根治 Issue `#556`（如 `394x64` BGR24 行宽 1182 字节触发 `libswscale` AVX2/SSE 写穿堆尾校验头）。
#[derive(Debug, Default)]
pub struct AlignedSwsBuffer {
    raw: Vec<u8>,
    aligned_offset: usize,
    stride: usize,
    height: usize,
    payload_bytes: usize,
}

impl AlignedSwsBuffer {
    pub const fn new() -> Self {
        Self {
            raw: Vec::new(),
            aligned_offset: 0,
            stride: 0,
            height: 0,
            payload_bytes: 0,
        }
    }

    /// 确保内部缓冲容纳 `height` 行（每行向上对齐至 64B 边界）+ 至少 128B 清零安全垫。
    ///
    /// - 首次或容量不足时按需扩容并全量清零；
    /// - 容量已足够时热路径零堆分配，仅清零尾部 128B 安全垫。
    pub fn prepare(&mut self, min_row_bytes: usize, height: usize) -> Option<SwsPreparedView<'_>> {
        if min_row_bytes == 0 || height == 0 {
            return None;
        }
        let stride = align_sws_stride_64(min_row_bytes)?;
        let payload_bytes = stride.checked_mul(height)?;
        let required_raw = payload_bytes
            .checked_add(SWS_TAIL_PADDING_BYTES)?
            .checked_add(SWS_ROW_ALIGNMENT)?;

        if self.raw.len() < required_raw {
            self.raw.clear();
            self.raw.resize(required_raw, 0u8);
        }

        let base_addr = self.raw.as_ptr() as usize;
        let mask = SWS_ROW_ALIGNMENT - 1;
        let aligned_addr = (base_addr + mask) & !mask;
        let aligned_offset = aligned_addr - base_addr;

        // 仅清零尾部安全垫，避免大帧全量 memset 拖慢热路径
        let tail_start = aligned_offset + payload_bytes;
        let tail_end = tail_start + SWS_TAIL_PADDING_BYTES;
        self.raw[tail_start..tail_end].fill(0u8);

        self.aligned_offset = aligned_offset;
        self.stride = stride;
        self.height = height;
        self.payload_bytes = payload_bytes;

        debug_assert!(self.verify_invariants());

        Some(SwsPreparedView {
            aligned_stride: stride,
            height,
            payload_bytes,
            slice_with_padding: &mut self.raw[aligned_offset..tail_end],
        })
    }

    /// 将紧凑/任意步长源缓冲安全拷贝进 64B 对齐区，并清零每行行尾 padding 与 128B 尾部安全垫。
    pub fn copy_packed_rows(
        &mut self,
        src: &[u8],
        src_stride: usize,
        width: usize,
        height: usize,
        bpp: usize,
    ) -> Option<SwsPreparedView<'_>> {
        if width == 0 || height == 0 || (bpp != 1 && bpp != 3 && bpp != 4) {
            return None;
        }
        let tight_row = width.checked_mul(bpp)?;
        if src_stride < tight_row {
            return None;
        }
        let min_src_len = src_stride
            .checked_mul(height - 1)?
            .checked_add(tight_row)?;
        if src.len() < min_src_len {
            return None;
        }

        let mut view = self.prepare(tight_row, height)?;
        let dst_stride = view.aligned_stride();
        let pad_per_row = dst_stride - tight_row;
        let dst_payload = view.payload_mut();
        for y in 0..height {
            let src_row = &src[y * src_stride..y * src_stride + tight_row];
            let dst_start = y * dst_stride;
            dst_payload[dst_start..dst_start + tight_row].copy_from_slice(src_row);
            if pad_per_row > 0 {
                dst_payload[dst_start + tight_row..dst_start + dst_stride].fill(0u8);
            }
        }
        Some(view)
    }

    /// 将当前 64B 对齐有效载荷逐行提取为紧凑连续字节数组。
    pub fn copy_to_tight_vec(&self, tight_row_bytes: usize) -> Option<Vec<u8>> {
        if self.height == 0 || tight_row_bytes == 0 || tight_row_bytes > self.stride {
            return None;
        }
        let mut out = Vec::with_capacity(tight_row_bytes.checked_mul(self.height)?);
        let base = self.aligned_offset;
        for y in 0..self.height {
            let start = base + y * self.stride;
            out.extend_from_slice(&self.raw[start..start + tight_row_bytes]);
        }
        Some(out)
    }

    /// 显式校验 64B 首址对齐、64B 行步长对齐与尾部 128B 全零安全垫不变量。
    pub fn verify_invariants(&self) -> bool {
        if self.height == 0 || self.stride == 0 {
            return true;
        }
        let Some(end) = self
            .aligned_offset
            .checked_add(self.payload_bytes)
            .and_then(|v| v.checked_add(SWS_TAIL_PADDING_BYTES))
        else {
            return false;
        };
        if end > self.raw.len() {
            return false;
        }
        let ptr_addr = self.raw.as_ptr() as usize + self.aligned_offset;
        if !ptr_addr.is_multiple_of(SWS_ROW_ALIGNMENT) {
            return false;
        }
        if !self.stride.is_multiple_of(SWS_ROW_ALIGNMENT) {
            return false;
        }
        let tail_start = self.aligned_offset + self.payload_bytes;
        self.raw[tail_start..tail_start + SWS_TAIL_PADDING_BYTES]
            .iter()
            .all(|&b| b == 0)
    }

    #[inline]
    pub fn capacity_bytes(&self) -> usize {
        self.raw.capacity()
    }

    #[inline]
    pub const fn aligned_stride(&self) -> usize {
        self.stride
    }

    /// 冷路径显式归还底层堆内存。
    pub fn release(&mut self) {
        self.raw.clear();
        self.raw.shrink_to_fit();
        self.aligned_offset = 0;
        self.stride = 0;
        self.height = 0;
        self.payload_bytes = 0;
    }
}

// ── 色彩空间转换与像素原语 ─────────────────────────────────────────────────────

#[inline]
pub fn rgb_to_luma_u8(r: u8, g: u8, b: u8) -> u8 {
    // Rec.709 精确整数近似: (54*R + 183*G + 19*B + 128) >> 8 (系数和 = 256)
    let y = (54u32 * (r as u32) + 183u32 * (g as u32) + 19u32 * (b as u32) + 128u32) >> 8;
    y.min(255) as u8
}

#[inline]
pub fn premultiply_bgra_pixel(bgra: [u8; 4]) -> [u8; 4] {
    let a = bgra[3] as u32;
    if a == 255 {
        return bgra;
    }
    if a == 0 {
        return [0, 0, 0, 0];
    }
    [
        ((bgra[0] as u32 * a + 127) / 255) as u8,
        ((bgra[1] as u32 * a + 127) / 255) as u8,
        ((bgra[2] as u32 * a + 127) / 255) as u8,
        bgra[3],
    ]
}

#[inline]
pub fn unpremultiply_bgra_pixel(bgra: [u8; 4]) -> [u8; 4] {
    let a = bgra[3] as u32;
    if a == 255 {
        return bgra;
    }
    if a == 0 {
        return [0, 0, 0, 0];
    }
    [
        ((bgra[0] as u32 * 255 + a / 2) / a).min(255) as u8,
        ((bgra[1] as u32 * 255 + a / 2) / a).min(255) as u8,
        ((bgra[2] as u32 * 255 + a / 2) / a).min(255) as u8,
        bgra[3],
    ]
}

/// 将任意 `ImageBuf` 转换为目标 `PixelFormat`（支持 BGRA Premul / Straight / BGR / Gray 全组合）。
pub fn convert_format(src: &ImageBuf, dst_format: PixelFormat) -> ImageBuf {
    if src.format == dst_format {
        return src.to_tight();
    }
    let w = src.width;
    let h = src.height;
    let mut dst = ImageBuf::new_zeroed(w, h, dst_format)
        .expect("source ImageBuf already validated dimensions");
    let src_bpp = src.format.bytes_per_pixel();
    let dst_bpp = dst_format.bytes_per_pixel();

    for y in 0..h {
        let srow = src.row(y);
        let drow = dst.row_mut(y);
        for x in 0..(w as usize) {
            let sp = &srow[x * src_bpp..(x + 1) * src_bpp];
            // 统一解码至直通 BGRA
            let straight = match src.format {
                PixelFormat::Bgra8Straight => [sp[0], sp[1], sp[2], sp[3]],
                PixelFormat::Bgra8Premul => unpremultiply_bgra_pixel([sp[0], sp[1], sp[2], sp[3]]),
                PixelFormat::Bgr8 => [sp[0], sp[1], sp[2], 255],
                PixelFormat::Gray8 => [sp[0], sp[0], sp[0], 255],
            };
            let dp = &mut drow[x * dst_bpp..(x + 1) * dst_bpp];
            match dst_format {
                PixelFormat::Bgra8Straight => dp.copy_from_slice(&straight),
                PixelFormat::Bgra8Premul => dp.copy_from_slice(&premultiply_bgra_pixel(straight)),
                PixelFormat::Bgr8 => {
                    dp[0] = straight[0];
                    dp[1] = straight[1];
                    dp[2] = straight[2];
                }
                PixelFormat::Gray8 => {
                    dp[0] = rgb_to_luma_u8(straight[2], straight[1], straight[0]);
                }
            }
        }
    }
    dst
}

/// 对 BGRA 图像执行原位色彩饱和度提振（例如 `factor = 1.22` 轻磨砂 Vibrancy 提振）。
pub fn boost_saturation_bgra(buf: &mut ImageBuf, factor: f32) {
    if !buf.format.has_alpha() || !factor.is_finite() || (factor - 1.0).abs() < 1e-4 {
        return;
    }
    let h = buf.height;
    let factor = factor.clamp(0.0, 3.0);
    for y in 0..h {
        let row = buf.row_mut(y);
        for px in row.as_chunks_mut::<4>().0 {
            let b = px[0] as f32;
            let g = px[1] as f32;
            let r = px[2] as f32;
            let luma = 0.2126 * r + 0.7152 * g + 0.0722 * b;
            px[0] = (luma + (b - luma) * factor).round().clamp(0.0, 255.0) as u8;
            px[1] = (luma + (g - luma) * factor).round().clamp(0.0, 255.0) as u8;
            px[2] = (luma + (r - luma) * factor).round().clamp(0.0, 255.0) as u8;
        }
    }
}

// ── 图像缩放（区域平均降采样 / 双线性插值）──────────────────────────────────────

/// 区域平均降采样（等价 `cv::INTER_AREA`，无摩尔纹锯齿；若放大则自动转双线性插值）。
pub fn resize_area(src: &ImageBuf, dst_w: u32, dst_h: u32) -> Option<ImageBuf> {
    if dst_w == 0 || dst_h == 0 || dst_w > MAX_SAFE_IMAGE_DIM || dst_h > MAX_SAFE_IMAGE_DIM {
        return None;
    }
    if dst_w == src.width && dst_h == src.height {
        return Some(src.to_tight());
    }
    if dst_w > src.width || dst_h > src.height {
        return resize_bilinear(src, dst_w, dst_h);
    }

    let mut dst = ImageBuf::new_zeroed(dst_w, dst_h, src.format)?;
    let bpp = src.format.bytes_per_pixel();
    let sw = src.width as f32;
    let sh = src.height as f32;
    let scale_x = sw / (dst_w as f32);
    let scale_y = sh / (dst_h as f32);

    for dy in 0..dst_h {
        let sy0 = (dy as f32) * scale_y;
        let sy1 = ((dy + 1) as f32 * scale_y).min(sh);
        let iy0 = sy0.floor() as u32;
        let iy1 = (sy1.ceil() as u32).min(src.height);
        let drow = dst.row_mut(dy);

        for dx in 0..dst_w {
            let sx0 = (dx as f32) * scale_x;
            let sx1 = ((dx + 1) as f32 * scale_x).min(sw);
            let ix0 = sx0.floor() as u32;
            let ix1 = (sx1.ceil() as u32).min(src.width);

            let mut acc = [0.0f32; 4];
            let mut weight_sum = 0.0f32;

            for sy in iy0..iy1 {
                let wy = ((sy as f32 + 1.0).min(sy1) - (sy as f32).max(sy0)).max(0.0);
                let srow = src.row(sy);
                for sx in ix0..ix1 {
                    let wx = ((sx as f32 + 1.0).min(sx1) - (sx as f32).max(sx0)).max(0.0);
                    let w = wx * wy;
                    weight_sum += w;
                    let sp = &srow[(sx as usize) * bpp..(sx as usize + 1) * bpp];
                    for c in 0..bpp {
                        acc[c] += (sp[c] as f32) * w;
                    }
                }
            }

            let inv = if weight_sum > 0.0 { 1.0 / weight_sum } else { 0.0 };
            let dp = &mut drow[(dx as usize) * bpp..(dx as usize + 1) * bpp];
            for c in 0..bpp {
                dp[c] = (acc[c] * inv).round().clamp(0.0, 255.0) as u8;
            }
        }
    }
    Some(dst)
}

/// 双线性插值缩放（等价 `cv::INTER_LINEAR`，凸组合保亮度走廊区间不变）。
pub fn resize_bilinear(src: &ImageBuf, dst_w: u32, dst_h: u32) -> Option<ImageBuf> {
    if dst_w == 0 || dst_h == 0 || dst_w > MAX_SAFE_IMAGE_DIM || dst_h > MAX_SAFE_IMAGE_DIM {
        return None;
    }
    if dst_w == src.width && dst_h == src.height {
        return Some(src.to_tight());
    }
    let mut dst = ImageBuf::new_zeroed(dst_w, dst_h, src.format)?;
    let bpp = src.format.bytes_per_pixel();
    let sw = src.width as f32;
    let sh = src.height as f32;
    let max_x = (src.width - 1) as usize;
    let max_y = src.height - 1;

    for dy in 0..dst_h {
        let fy = ((dy as f32 + 0.5) * sh / (dst_h as f32) - 0.5).clamp(0.0, max_y as f32);
        let y0 = fy.floor() as u32;
        let y1 = (y0 + 1).min(max_y);
        let ty = fy - (y0 as f32);
        let row0 = src.row(y0);
        let row1 = src.row(y1);
        let drow = dst.row_mut(dy);

        for dx in 0..dst_w {
            let fx = ((dx as f32 + 0.5) * sw / (dst_w as f32) - 0.5).clamp(0.0, max_x as f32);
            let x0 = fx.floor() as usize;
            let x1 = (x0 + 1).min(max_x);
            let tx = fx - (x0 as f32);

            let w00 = (1.0 - tx) * (1.0 - ty);
            let w10 = tx * (1.0 - ty);
            let w01 = (1.0 - tx) * ty;
            let w11 = tx * ty;

            let p00 = &row0[x0 * bpp..(x0 + 1) * bpp];
            let p10 = &row0[x1 * bpp..(x1 + 1) * bpp];
            let p01 = &row1[x0 * bpp..(x0 + 1) * bpp];
            let p11 = &row1[x1 * bpp..(x1 + 1) * bpp];
            let dp = &mut drow[(dx as usize) * bpp..(dx as usize + 1) * bpp];

            for c in 0..bpp {
                let v = p00[c] as f32 * w00
                    + p10[c] as f32 * w10
                    + p01[c] as f32 * w01
                    + p11[c] as f32 * w11;
                dp[c] = v.round().clamp(0.0, 255.0) as u8;
            }
        }
    }
    Some(dst)
}

// ── 纯 Rust 可分离 1D 高斯模糊 & 3-Pass Box Blur ─────────────────────────────────

fn build_gaussian_kernel_1d(sigma: f32) -> Vec<f32> {
    if !sigma.is_finite() || sigma <= 0.05 {
        return vec![1.0];
    }
    let radius = ((sigma * 3.0).ceil() as usize).clamp(1, 128);
    let len = radius * 2 + 1;
    let mut kernel = vec![0.0f32; len];
    let inv_two_sigma2 = 1.0 / (2.0 * sigma * sigma);
    let mut sum = 0.0f32;
    for (i, slot) in kernel.iter_mut().enumerate() {
        let d = (i as isize - radius as isize) as f32;
        let w = (-d * d * inv_two_sigma2).exp();
        *slot = w;
        sum += w;
    }
    let inv_sum = if sum > 0.0 { 1.0 / sum } else { 1.0 };
    for w in &mut kernel {
        *w *= inv_sum;
    }
    kernel
}

/// 纯 Rust 高精度可分离 1D 高斯模糊（水平 + 垂直两趟卷积，`BORDER_REPLICATE` 边界复制零黑边）。
pub fn gaussian_blur_separable(src: &ImageBuf, sigma_x: f32, sigma_y: f32) -> ImageBuf {
    let w = src.width as usize;
    let h = src.height as usize;
    let bpp = src.format.bytes_per_pixel();
    let kx = build_gaussian_kernel_1d(sigma_x);
    let ky = build_gaussian_kernel_1d(sigma_y);
    if kx.len() == 1 && ky.len() == 1 {
        return src.to_tight();
    }

    let rx = (kx.len() - 1) / 2;
    let ry = (ky.len() - 1) / 2;

    // 水平卷积 -> 浮点中间缓冲（保精度，无二次量化带纹）
    let mut temp = vec![0.0f32; w * h * bpp];
    for y in 0..h {
        let srow = src.row(y as u32);
        let trow = &mut temp[y * w * bpp..(y + 1) * w * bpp];
        if rx == 0 {
            for i in 0..w * bpp {
                trow[i] = srow[i] as f32;
            }
            continue;
        }
        for x in 0..w {
            let mut acc = [0.0f32; 4];
            for (ki, &weight) in kx.iter().enumerate() {
                let sx = (x as isize + ki as isize - rx as isize).clamp(0, (w - 1) as isize) as usize;
                let sp = &srow[sx * bpp..(sx + 1) * bpp];
                for c in 0..bpp {
                    acc[c] += (sp[c] as f32) * weight;
                }
            }
            let tp = &mut trow[x * bpp..(x + 1) * bpp];
            tp[..bpp].copy_from_slice(&acc[..bpp]);
        }
    }

    // 垂直卷积 -> 目标 ImageBuf
    let mut dst = ImageBuf::new_zeroed(src.width, src.height, src.format)
        .expect("source ImageBuf already validated dimensions");
    for y in 0..h {
        let drow = dst.row_mut(y as u32);
        if ry == 0 {
            let trow = &temp[y * w * bpp..(y + 1) * w * bpp];
            for i in 0..w * bpp {
                drow[i] = trow[i].round().clamp(0.0, 255.0) as u8;
            }
            continue;
        }
        for x in 0..w {
            let mut acc = [0.0f32; 4];
            for (ki, &weight) in ky.iter().enumerate() {
                let sy = (y as isize + ki as isize - ry as isize).clamp(0, (h - 1) as isize) as usize;
                let tp = &temp[(sy * w + x) * bpp..(sy * w + x + 1) * bpp];
                for c in 0..bpp {
                    acc[c] += tp[c] * weight;
                }
            }
            let dp = &mut drow[x * bpp..(x + 1) * bpp];
            for c in 0..bpp {
                dp[c] = acc[c].round().clamp(0.0, 255.0) as u8;
            }
        }
    }
    dst
}

/// 依据 Peter Kovesi 理论计算 3-Pass Box Blur 逼近给定高斯 `sigma` 的三趟盒半径。
fn kovesi_box_radii_for_sigma(sigma: f32) -> [usize; 3] {
    if !sigma.is_finite() || sigma <= 0.1 {
        return [0, 0, 0];
    }
    let n = 3.0f32;
    let w_ideal = ((12.0 * sigma * sigma / n) + 1.0).sqrt();
    let mut wl = w_ideal.floor() as usize;
    if wl.is_multiple_of(2) {
        wl = wl.saturating_sub(1);
    }
    let wl = wl.max(1);
    let wu = wl + 2;
    let m_ideal = (12.0 * sigma * sigma
        - n * (wl as f32) * (wl as f32)
        - 4.0 * n * (wl as f32)
        - 3.0 * n)
        / (-4.0 * (wl as f32) - 4.0);
    let m = (m_ideal.round() as isize).clamp(0, 3) as usize;
    let mut radii = [0usize; 3];
    for (i, slot) in radii.iter_mut().enumerate() {
        let width = if i < m { wl } else { wu };
        *slot = (width - 1) / 2;
    }
    radii
}

/// O(1) 每像素滑动窗口 3-Pass Box Blur（大核半径下极速逼近高斯模糊，供 BeautyShell / Collage / 大半径柔焦共用）。
pub fn box_blur_3pass(src: &ImageBuf, sigma: f32) -> ImageBuf {
    let radii = kovesi_box_radii_for_sigma(sigma);
    if radii == [0, 0, 0] {
        return src.to_tight();
    }

    let w = src.width as usize;
    let h = src.height as usize;
    let bpp = src.format.bytes_per_pixel();
    let mut buf_a = vec![0.0f32; w * h * bpp];
    let mut buf_b = vec![0.0f32; w * h * bpp];

    for y in 0..h {
        let srow = src.row(y as u32);
        let dst_row = &mut buf_a[y * w * bpp..(y + 1) * w * bpp];
        for i in 0..w * bpp {
            dst_row[i] = srow[i] as f32;
        }
    }

    for &r in &radii {
        if r == 0 {
            continue;
        }
        let inv_span = 1.0 / ((2 * r + 1) as f32);

        // 水平滑动窗口
        for y in 0..h {
            let src_row = &buf_a[y * w * bpp..(y + 1) * w * bpp];
            let dst_row = &mut buf_b[y * w * bpp..(y + 1) * w * bpp];
            let mut sum = [0.0f32; 4];
            for d in -(r as isize)..=(r as isize) {
                let idx = d.clamp(0, (w - 1) as isize) as usize;
                for c in 0..bpp {
                    sum[c] += src_row[idx * bpp + c];
                }
            }
            for x in 0..w {
                for c in 0..bpp {
                    dst_row[x * bpp + c] = sum[c] * inv_span;
                }
                let out_idx = (x as isize - r as isize).clamp(0, (w - 1) as isize) as usize;
                let in_idx = (x as isize + r as isize + 1).clamp(0, (w - 1) as isize) as usize;
                for c in 0..bpp {
                    sum[c] += src_row[in_idx * bpp + c] - src_row[out_idx * bpp + c];
                }
            }
        }

        // 垂直滑动窗口
        for x in 0..w {
            let mut sum = [0.0f32; 4];
            for d in -(r as isize)..=(r as isize) {
                let idx = d.clamp(0, (h - 1) as isize) as usize;
                let base = (idx * w + x) * bpp;
                for c in 0..bpp {
                    sum[c] += buf_b[base + c];
                }
            }
            for y in 0..h {
                let out_base = (y * w + x) * bpp;
                for c in 0..bpp {
                    buf_a[out_base + c] = sum[c] * inv_span;
                }
                let out_y = (y as isize - r as isize).clamp(0, (h - 1) as isize) as usize;
                let in_y = (y as isize + r as isize + 1).clamp(0, (h - 1) as isize) as usize;
                let sub_base = (out_y * w + x) * bpp;
                let add_base = (in_y * w + x) * bpp;
                for c in 0..bpp {
                    sum[c] += buf_b[add_base + c] - buf_b[sub_base + c];
                }
            }
        }
    }

    let mut dst = ImageBuf::new_zeroed(src.width, src.height, src.format)
        .expect("source ImageBuf already validated dimensions");
    for y in 0..h {
        let drow = dst.row_mut(y as u32);
        let srow = &buf_a[y * w * bpp..(y + 1) * w * bpp];
        for i in 0..w * bpp {
            drow[i] = srow[i].round().clamp(0.0, 255.0) as u8;
        }
    }
    dst
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn aligned_sws_buffer_guards_issue_556_394x64_and_odd_dimensions() {
        let mut sws = AlignedSwsBuffer::new();

        // Issue #556 致命回归用例：394x64 BGR8 行宽 = 1182（非 16/32/64 对齐）
        let src_w = 394usize;
        let src_h = 64usize;
        let bpp = 3usize;
        let tight_row = src_w * bpp; // 1182
        assert_eq!(align_sws_stride_64(tight_row), Some(1216));

        let mut src = vec![0u8; tight_row * src_h];
        for (i, b) in src.iter_mut().enumerate() {
            *b = ((i * 37 + 13) & 0xFF) as u8;
        }

        let view = sws
            .copy_packed_rows(&src, tight_row, src_w, src_h, bpp)
            .expect("394x64 copy_packed_rows must succeed");
        assert_eq!(view.aligned_stride(), 1216);
        assert_eq!(view.as_ptr() as usize % SWS_ROW_ALIGNMENT, 0);
        assert_eq!(view.aligned_stride() % SWS_ROW_ALIGNMENT, 0);
        assert!(view.tail_padding().len() >= SWS_TAIL_PADDING_BYTES);
        assert!(view.tail_padding().iter().all(|&b| b == 0));

        // 模拟 AVX2/AVX-512 在最后一行末尾超读 64 字节，必须在 full_slice_with_padding 合法区间内
        let full = view.full_slice_with_padding();
        let last_row_end = (src_h - 1) * view.aligned_stride() + tight_row;
        let simd_overread = &full[last_row_end..last_row_end + 64];
        assert!(simd_overread.iter().all(|&b| b == 0));
        assert!(sws.verify_invariants());

        // 无损还原紧凑行数据
        let unpacked = sws.copy_to_tight_vec(tight_row).unwrap();
        assert_eq!(unpacked, src);

        // 热路径二次复用较小尺寸不应触发扩容且尾部安全垫持续归零
        let cap_before = sws.capacity_bytes();
        let view2 = sws.prepare(13 * 3, 7).expect("13x7 prepare");
        assert_eq!(view2.aligned_stride(), 64);
        assert_eq!(view2.as_ptr() as usize % SWS_ROW_ALIGNMENT, 0);
        assert!(view2.tail_padding().iter().all(|&b| b == 0));
        assert_eq!(sws.capacity_bytes(), cap_before);

        // 冷路径释放内存
        sws.release();
        assert_eq!(sws.capacity_bytes(), 0);
        assert_eq!(align_sws_stride_64(0), None);
        assert_eq!(align_sws_stride_64(usize::MAX), None);
    }

    #[test]
    fn image_lease_provides_zero_copy_roi_slicing() {
        let mut buf = ImageBuf::new_zeroed(16, 12, PixelFormat::Bgra8Straight).unwrap();
        for y in 0..12 {
            let row = buf.row_mut(y);
            for x in 0..16 {
                row[x * 4] = x as u8;
                row[x * 4 + 1] = y as u8;
                row[x * 4 + 2] = 200;
                row[x * 4 + 3] = 255;
            }
        }
        let lease = buf.into_lease();
        assert_eq!(lease.strong_count(), 1);
        let roi = lease.slice(4, 3, 5, 4).expect("valid ROI");
        assert_eq!(lease.strong_count(), 2);
        assert_eq!(lease.backing_ptr(), roi.backing_ptr());
        assert_eq!(&roi.row(0)[0..4], &[4, 3, 200, 255]);
        assert_eq!(&roi.row(3)[16..20], &[8, 6, 200, 255]);
        assert!(lease.slice(12, 0, 5, 4).is_none());
    }

    #[test]
    fn pixel_format_conversions_preserve_channels_and_premul_roundtrip() {
        let src =
            ImageBuf::filled_bgra(8, 6, PixelFormat::Bgra8Straight, [40, 120, 200, 128]).unwrap();
        let premul = src.convert_to(PixelFormat::Bgra8Premul);
        assert_eq!(&premul.row(0)[0..4], &[20, 60, 100, 128]);

        let back = premul.convert_to(PixelFormat::Bgra8Straight);
        let p = &back.row(0)[0..4];
        assert!((p[0] as i32 - 40).abs() <= 1);
        assert!((p[1] as i32 - 120).abs() <= 1);
        assert!((p[2] as i32 - 200).abs() <= 1);
        assert_eq!(p[3], 128);

        let bgr = src.convert_to(PixelFormat::Bgr8);
        assert_eq!(&bgr.row(0)[0..3], &[40, 120, 200]);

        let gray = bgr.convert_to(PixelFormat::Gray8);
        let expected_luma = rgb_to_luma_u8(200, 120, 40);
        assert_eq!(gray.row(0)[0], expected_luma);
    }

    #[test]
    fn separable_gaussian_and_3pass_box_blur_are_accurate_and_energy_preserving() {
        // 1. 恒定纯色图模糊后能量严格守恒（零边界变暗）
        let solid =
            ImageBuf::filled_bgra(32, 24, PixelFormat::Bgra8Straight, [64, 140, 210, 255]).unwrap();
        let g_solid = gaussian_blur_separable(&solid, 2.0, 2.0);
        let b_solid = box_blur_3pass(&solid, 2.0);
        assert_eq!(g_solid.row(0)[0..4], [64, 140, 210, 255]);
        assert_eq!(b_solid.row(0)[0..4], [64, 140, 210, 255]);

        // 2. 阶跃边缘图上高斯模糊与 3-Pass Box Blur 相互吻合且平滑过渡
        let mut step = ImageBuf::new_zeroed(48, 24, PixelFormat::Gray8).unwrap();
        for y in 0..24 {
            let row = step.row_mut(y);
            for slot in &mut row[24..48] {
                *slot = 240;
            }
        }
        let g_step = gaussian_blur_separable(&step, 2.2, 2.2);
        let b_step = box_blur_3pass(&step, 2.2);
        // 中缝附近应平滑单调递增
        let mid_row = g_step.row(12);
        for x in 18..30 {
            assert!(mid_row[x] <= mid_row[x + 1]);
        }
        // 高斯与 3-Pass Box Blur 最大像素误差极小
        let mut max_diff = 0i32;
        for y in 0..24 {
            for x in 0..48 {
                let d = (g_step.row(y)[x] as i32 - b_step.row(y)[x] as i32).abs();
                max_diff = max_diff.max(d);
            }
        }
        assert!(
            max_diff <= 10,
            "3-pass box blur should closely approximate Gaussian blur, max_diff={max_diff}"
        );
    }

    #[test]
    fn area_downsample_and_saturation_boost_work_cleanly() {
        let mut src =
            ImageBuf::filled_bgra(64, 32, PixelFormat::Bgra8Straight, [60, 120, 200, 255]).unwrap();
        let down = resize_area(&src, 16, 8).unwrap();
        assert_eq!(down.width(), 16);
        assert_eq!(down.height(), 8);
        assert_eq!(&down.row(0)[0..4], &[60, 120, 200, 255]);

        let before_r = src.row(0)[2];
        let before_b = src.row(0)[0];
        boost_saturation_bgra(&mut src, 1.22);
        assert!(src.row(0)[2] > before_r);
        assert!(src.row(0)[0] < before_b);
    }
}

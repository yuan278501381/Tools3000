//! 零 OpenCV 通用图像内存底座（重导出自 `t3k_system::geom_types`）、64B/128B 安全 SWS 缓冲区与纯 Rust 高性能滤波引擎。

pub use t3k_system::geom_types::{
    ImageBuf, ImageLease, MAX_SAFE_IMAGE_DIM, PixelFormat, convert_format, premultiply_bgra_pixel,
    rgb_to_luma_u8, unpremultiply_bgra_pixel,
};

/// FFmpeg `libswscale` / SIMD（SSE / AVX2 / AVX-512 / NEON）强制起始地址与行步长对齐字节数。
pub const SWS_ROW_ALIGNMENT: usize = 64;

/// 尾部清零安全垫最小字节数（`>= 2 * AV_INPUT_BUFFER_PADDING_SIZE (64B)`，永久免疫 SIMD 末尾写穿/预读越界）。
pub const SWS_TAIL_PADDING_BYTES: usize = 128;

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

/// 对 BGRA 图像执行原位色彩饱和度提振（例如 `factor = 1.22` 轻磨砂 Vibrancy 提振）。
pub fn boost_saturation_bgra(buf: &mut ImageBuf, factor: f32) {
    if !buf.format().has_alpha() || !factor.is_finite() || (factor - 1.0).abs() < 1e-4 {
        return;
    }
    let h = buf.height();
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

// ── 图像缩放（区域平均降采样 / 双线性插值 — 统一收口至 crate::ops SIMD 引擎）──

/// 区域平均降采样（等价 `cv::INTER_AREA`，无摩尔纹锯齿；内部直通 AVX2/NEON `fast_image_resize` 引擎）。
pub fn resize_area(src: &ImageBuf, dst_w: u32, dst_h: u32) -> Option<ImageBuf> {
    crate::ops::resize_area_simd(src, dst_w, dst_h)
}

/// 双线性插值缩放（等价 `cv::INTER_LINEAR`，内部直通 AVX2/NEON `fast_image_resize` 引擎）。
pub fn resize_bilinear(src: &ImageBuf, dst_w: u32, dst_h: u32) -> Option<ImageBuf> {
    crate::ops::resize_bilinear_simd(src, dst_w, dst_h)
}

// ── 高性能可分离 1D 高斯模糊 & 3-Pass Box Blur（统一收口至 crate::ops SIMD 引擎）──

/// 高精度可分离 1D 高斯模糊（行主序 Cache-Friendly + AVX2+FMA/NEON + 按需多线程条带并行，`BORDER_REPLICATE` 零黑边）。
pub fn gaussian_blur_separable(src: &ImageBuf, sigma_x: f32, sigma_y: f32) -> ImageBuf {
    crate::ops::gaussian_blur_separable_fast(src, sigma_x, sigma_y)
}

/// O(1) 每像素滑动窗口 3-Pass Box Blur（大核半径下极速逼近高斯模糊，支持 AVX2/NEON 与条带并行）。
pub fn box_blur_3pass(src: &ImageBuf, sigma: f32) -> ImageBuf {
    crate::ops::box_blur_3pass_fast(src, sigma)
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

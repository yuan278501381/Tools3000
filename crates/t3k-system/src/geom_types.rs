//! 纯值几何、色彩、显示器工作区与图像缓冲区基础数据结构（零图形/GPU/Win32 依赖）。
//!
//! 供 `t3k-app` 及其轻量 `client` feature 依赖链（`t3k-overlays`、`t3k-capture-*`）直接复用，
//! 彻底避免因引用 `ColorF` / `RectI` / `ImageBuf` / `MonitorWorkArea` 而被拖入 `t3k-graphics`
//!（Direct2D / D3D11 / DXGI / tiny-skia / rustfft / fast_image_resize）。

use std::sync::Arc;

use serde::{Deserialize, Serialize};

/// 归一化浮点 RGBA 颜色（与 Direct2D `D2D1_COLOR_F` 内存语义 1:1 对齐）。
#[derive(Debug, Clone, Copy, Default, PartialEq, Serialize, Deserialize)]
pub struct ColorF {
    pub r: f32,
    pub g: f32,
    pub b: f32,
    pub a: f32,
}

impl ColorF {
    pub const TRANSPARENT: Self = Self::rgba(0.0, 0.0, 0.0, 0.0);
    pub const BLACK: Self = Self::rgba(0.0, 0.0, 0.0, 1.0);
    pub const WHITE: Self = Self::rgba(1.0, 1.0, 1.0, 1.0);

    #[inline]
    pub const fn rgba(r: f32, g: f32, b: f32, a: f32) -> Self {
        Self { r, g, b, a }
    }

    #[inline]
    pub const fn rgb_u8(r: u8, g: u8, b: u8, a: f32) -> Self {
        Self {
            r: (r as f32) / 255.0,
            g: (g as f32) / 255.0,
            b: (b as f32) / 255.0,
            a,
        }
    }

    #[inline]
    pub const fn from_hex(rgb_hex: u32, alpha: f32) -> Self {
        Self {
            r: (((rgb_hex >> 16) & 0xFF) as f32) / 255.0,
            g: (((rgb_hex >> 8) & 0xFF) as f32) / 255.0,
            b: ((rgb_hex & 0xFF) as f32) / 255.0,
            a: alpha,
        }
    }

    #[inline]
    pub fn with_alpha(self, alpha: f32) -> Self {
        Self {
            a: alpha.clamp(0.0, 1.0),
            ..self
        }
    }

    #[inline]
    pub fn scale_alpha(self, factor: f32) -> Self {
        Self {
            a: (self.a * factor).clamp(0.0, 1.0),
            ..self
        }
    }

    #[inline]
    pub fn shift_luminance(self, delta: f32, alpha: f32) -> Self {
        Self {
            r: (self.r + delta).clamp(0.0, 1.0),
            g: (self.g + delta).clamp(0.0, 1.0),
            b: (self.b + delta).clamp(0.0, 1.0),
            a: alpha.clamp(0.0, 1.0),
        }
    }

    #[inline]
    pub fn clamped(self) -> Self {
        Self {
            r: self.r.clamp(0.0, 1.0),
            g: self.g.clamp(0.0, 1.0),
            b: self.b.clamp(0.0, 1.0),
            a: self.a.clamp(0.0, 1.0),
        }
    }
}

/// 二维浮点坐标点。
#[derive(Debug, Clone, Copy, Default, PartialEq, Serialize, Deserialize)]
pub struct PointF {
    pub x: f32,
    pub y: f32,
}

impl PointF {
    #[inline]
    pub const fn new(x: f32, y: f32) -> Self {
        Self { x, y }
    }
}

/// 二维浮点尺寸。
#[derive(Debug, Clone, Copy, Default, PartialEq, Serialize, Deserialize)]
pub struct SizeF {
    pub width: f32,
    pub height: f32,
}

impl SizeF {
    #[inline]
    pub const fn new(width: f32, height: f32) -> Self {
        Self { width, height }
    }
}

/// 二维浮点矩形（原生支持多屏负坐标原点，严禁假设 `(0, 0)`）。
#[derive(Debug, Clone, Copy, Default, PartialEq, Serialize, Deserialize)]
pub struct RectF {
    pub left: f32,
    pub top: f32,
    pub right: f32,
    pub bottom: f32,
}

impl RectF {
    #[inline]
    pub const fn new(left: f32, top: f32, right: f32, bottom: f32) -> Self {
        Self {
            left,
            top,
            right,
            bottom,
        }
    }

    #[inline]
    pub const fn from_xywh(x: f32, y: f32, width: f32, height: f32) -> Self {
        Self {
            left: x,
            top: y,
            right: x + width,
            bottom: y + height,
        }
    }

    #[inline]
    pub const fn from_size(width: f32, height: f32) -> Self {
        Self {
            left: 0.0,
            top: 0.0,
            right: width,
            bottom: height,
        }
    }

    #[inline]
    pub fn width(self) -> f32 {
        self.right - self.left
    }

    #[inline]
    pub fn height(self) -> f32 {
        self.bottom - self.top
    }

    #[inline]
    pub fn is_valid(self) -> bool {
        self.right > self.left && self.bottom > self.top
    }

    #[inline]
    pub fn center(self) -> PointF {
        PointF::new(
            (self.left + self.right) * 0.5,
            (self.top + self.bottom) * 0.5,
        )
    }

    #[inline]
    pub fn contains_point(self, pt: PointF) -> bool {
        pt.x >= self.left && pt.x < self.right && pt.y >= self.top && pt.y < self.bottom
    }

    #[inline]
    pub fn intersects(self, other: Self) -> bool {
        self.is_valid()
            && other.is_valid()
            && self.left < other.right
            && self.right > other.left
            && self.top < other.bottom
            && self.bottom > other.top
    }

    #[inline]
    pub fn intersection_area(self, other: Self) -> f32 {
        let x1 = self.left.max(other.left);
        let y1 = self.top.max(other.top);
        let x2 = self.right.min(other.right);
        let y2 = self.bottom.min(other.bottom);
        if x2 <= x1 || y2 <= y1 {
            0.0
        } else {
            (x2 - x1) * (y2 - y1)
        }
    }

    #[inline]
    pub fn inset(self, dx: f32, dy: f32) -> Self {
        Self {
            left: self.left + dx,
            top: self.top + dy,
            right: self.right - dx,
            bottom: self.bottom - dy,
        }
    }

    #[inline]
    pub fn expand(self, dx: f32, dy: f32) -> Self {
        Self {
            left: self.left - dx,
            top: self.top - dy,
            right: self.right + dx,
            bottom: self.bottom + dy,
        }
    }
}

/// 物理像素整数矩形（兼容多屏负坐标）。
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct RectI {
    pub left: i32,
    pub top: i32,
    pub right: i32,
    pub bottom: i32,
}

impl RectI {
    #[inline]
    pub const fn new(left: i32, top: i32, right: i32, bottom: i32) -> Self {
        Self {
            left,
            top,
            right,
            bottom,
        }
    }

    #[inline]
    pub const fn from_xywh(x: i32, y: i32, width: i32, height: i32) -> Self {
        Self {
            left: x,
            top: y,
            right: x.saturating_add(width),
            bottom: y.saturating_add(height),
        }
    }

    #[inline]
    pub const fn width(self) -> i32 {
        self.right.saturating_sub(self.left)
    }

    #[inline]
    pub const fn height(self) -> i32 {
        self.bottom.saturating_sub(self.top)
    }

    #[inline]
    pub const fn is_valid(self) -> bool {
        self.right > self.left && self.bottom > self.top
    }

    #[inline]
    pub const fn contains_rect(self, inner: Self) -> bool {
        inner.left >= self.left
            && inner.top >= self.top
            && inner.right <= self.right
            && inner.bottom <= self.bottom
    }

    #[inline]
    pub const fn intersects(self, other: Self) -> bool {
        self.is_valid()
            && other.is_valid()
            && self.left < other.right
            && self.right > other.left
            && self.top < other.bottom
            && self.bottom > other.top
    }

    #[inline]
    pub const fn to_rect_f(self) -> RectF {
        RectF {
            left: self.left as f32,
            top: self.top as f32,
            right: self.right as f32,
            bottom: self.bottom as f32,
        }
    }
}

/// 单块物理显示器工作区描述符（含任意负坐标边界与独立混合 DPI 缩放）。
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct MonitorWorkArea {
    pub bounds: RectF,
    pub dpi_scale: f32,
}

impl MonitorWorkArea {
    #[inline]
    pub const fn new(bounds: RectF, dpi_scale: f32) -> Self {
        Self { bounds, dpi_scale }
    }
}

/// 图像最大安全维度上限（防恶意畸形尺寸 OOM）。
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

    /// 从紧密排布的 32bpp 直通 BGRA8 字节缓冲构造 `ImageBuf`。
    pub fn from_bgra8(width: u32, height: u32, data: Vec<u8>) -> Option<Self> {
        let stride = (width as usize).checked_mul(4)?;
        Self::from_vec(width, height, stride, PixelFormat::Bgra8Straight, data)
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

    /// 零拷贝移交底层缓冲为线程安全不可变只读租约 `ImageLease`。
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

/// 线程安全、零像素拷贝的不可变图像只读租约与 ROI 切片视图。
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

    #[inline]
    pub fn strong_count(&self) -> usize {
        Arc::strong_count(&self.data)
    }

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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pod_geometry_and_image_buf_from_bgra8_and_convert_to_work() {
        let r = RectI::from_xywh(-100, -50, 200, 100);
        assert!(r.is_valid());
        assert_eq!(r.width(), 200);
        assert_eq!(r.height(), 100);
        assert_eq!(r.to_rect_f(), RectF::new(-100.0, -50.0, 100.0, 50.0));

        let mon = MonitorWorkArea::new(r.to_rect_f(), 1.5);
        assert_eq!(mon.dpi_scale, 1.5);

        let raw = vec![10u8, 20, 30, 128, 40, 80, 120, 255];
        let img = ImageBuf::from_bgra8(2, 1, raw).expect("valid 2x1 bgra8");
        assert_eq!(img.width(), 2);
        assert_eq!(img.height(), 1);
        assert_eq!(img.format(), PixelFormat::Bgra8Straight);

        let premul = img.convert_to(PixelFormat::Bgra8Premul);
        assert_eq!(&premul.row(0)[0..4], &[5, 10, 15, 128]);
        assert_eq!(&premul.row(0)[4..8], &[40, 80, 120, 255]);

        let zero = ImageBuf::new_zeroed(4, 4, PixelFormat::Gray8).unwrap();
        assert_eq!(zero.as_bytes().len(), 16);
        assert!(ImageBuf::from_bgra8(2, 1, vec![0u8; 4]).is_none());
    }
}

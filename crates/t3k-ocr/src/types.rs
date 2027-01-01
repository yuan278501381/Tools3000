//! `t3k-ocr` 核心数据类型、轻量纯 Rust 图像缓冲与 UTF-8 码点字符盒辅助（SSOT）。
//!
//! 严格保持零 `t3k-graphics` 强依赖，使 `client` 与 `worker-ort` 独立于图形合成层编译；
//! 当启用 `ui` 特性时，提供与 `t3k_graphics::{ImageBuf, RectF, RectI, PointF}` 的零摩擦互转。

use core::fmt;
#[cfg(any(feature = "ui", feature = "worker-ort"))]
use std::cell::RefCell;

#[cfg(any(feature = "ui", feature = "worker-ort"))]
use fast_image_resize::images::{Image as FirImage, ImageRef as FirImageRef};
#[cfg(any(feature = "ui", feature = "worker-ort"))]
use fast_image_resize::{FilterType, PixelType, ResizeAlg, ResizeOptions, Resizer};
use serde::{Deserialize, Serialize};

#[cfg(any(feature = "ui", feature = "worker-ort"))]
thread_local! {
    static OCR_THREAD_RESIZER: RefCell<Resizer> = RefCell::new(Resizer::new());
}

/// OCR 图像维度安全上限（防止畸形载荷触发 OOM）。
pub const MAX_OCR_IMAGE_DIM: u32 = 32_768;

/// 整数像素矩形（支持多屏负坐标原点，语义与 `cv::Rect` 对齐）。
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct PixelRect {
    pub x: i32,
    pub y: i32,
    pub width: i32,
    pub height: i32,
}

impl PixelRect {
    #[inline]
    pub const fn new(x: i32, y: i32, width: i32, height: i32) -> Self {
        Self {
            x,
            y,
            width,
            height,
        }
    }

    #[inline]
    pub const fn from_ltrb(left: i32, top: i32, right: i32, bottom: i32) -> Self {
        Self {
            x: left,
            y: top,
            width: right.saturating_sub(left),
            height: bottom.saturating_sub(top),
        }
    }

    #[inline]
    pub const fn left(self) -> i32 {
        self.x
    }

    #[inline]
    pub const fn top(self) -> i32 {
        self.y
    }

    #[inline]
    pub const fn right(self) -> i32 {
        self.x.saturating_add(self.width)
    }

    #[inline]
    pub const fn bottom(self) -> i32 {
        self.y.saturating_add(self.height)
    }

    #[inline]
    pub const fn is_empty(self) -> bool {
        self.width <= 0 || self.height <= 0
    }

    #[inline]
    pub fn center_x(self) -> f32 {
        self.x as f32 + (self.width.max(0) as f32) * 0.5
    }

    #[inline]
    pub fn center_y(self) -> f32 {
        self.y as f32 + (self.height.max(0) as f32) * 0.5
    }

    #[inline]
    pub const fn area(self) -> i64 {
        if self.is_empty() {
            0
        } else {
            (self.width as i64) * (self.height as i64)
        }
    }

    /// 矩形交集；无交集返回空矩形。
    #[inline]
    pub fn intersect(self, other: Self) -> Self {
        if self.is_empty() || other.is_empty() {
            return Self::default();
        }
        let x1 = self.left().max(other.left());
        let y1 = self.top().max(other.top());
        let x2 = self.right().min(other.right());
        let y2 = self.bottom().min(other.bottom());
        if x2 <= x1 || y2 <= y1 {
            Self::default()
        } else {
            Self::from_ltrb(x1, y1, x2, y2)
        }
    }

    /// 矩形并集（忽略空矩形）。
    #[inline]
    pub fn union(self, other: Self) -> Self {
        if self.is_empty() {
            return other;
        }
        if other.is_empty() {
            return self;
        }
        let x1 = self.left().min(other.left());
        let y1 = self.top().min(other.top());
        let x2 = self.right().max(other.right());
        let y2 = self.bottom().max(other.bottom());
        Self::from_ltrb(x1, y1, x2, y2)
    }

    #[inline]
    pub fn clamp_to_bounds(self, max_w: i32, max_h: i32) -> Self {
        if max_w <= 0 || max_h <= 0 {
            return Self::default();
        }
        self.intersect(Self::new(0, 0, max_w, max_h))
    }
}

/// 二维浮点坐标点。
#[derive(Debug, Clone, Copy, Default, PartialEq, Serialize, Deserialize)]
pub struct Point2f {
    pub x: f32,
    pub y: f32,
}

impl Point2f {
    #[inline]
    pub const fn new(x: f32, y: f32) -> Self {
        Self { x, y }
    }

    #[inline]
    pub fn dist(self, other: Self) -> f32 {
        (self.x - other.x).hypot(self.y - other.y)
    }
}

/// 二维浮点矩形（兼容多屏负坐标）。
#[derive(Debug, Clone, Copy, Default, PartialEq, Serialize, Deserialize)]
pub struct FloatRect {
    pub left: f32,
    pub top: f32,
    pub right: f32,
    pub bottom: f32,
}

impl FloatRect {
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
    pub const fn from_xywh(x: f32, y: f32, w: f32, h: f32) -> Self {
        Self {
            left: x,
            top: y,
            right: x + w,
            bottom: y + h,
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
    pub fn contains_point(self, x: f32, y: f32) -> bool {
        self.is_valid() && x >= self.left && x <= self.right && y >= self.top && y <= self.bottom
    }

    #[inline]
    pub fn contains_expanded(self, x: f32, y: f32, pad: f32) -> bool {
        self.is_valid()
            && x >= self.left - pad
            && x <= self.right + pad
            && y >= self.top - pad
            && y <= self.bottom + pad
    }
}

/// 轻量图像像素格式。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum OcrPixelFormat {
    Gray8,
    Bgr8,
    Bgra8,
}

impl OcrPixelFormat {
    #[inline]
    pub const fn channels(self) -> usize {
        match self {
            Self::Gray8 => 1,
            Self::Bgr8 => 3,
            Self::Bgra8 => 4,
        }
    }
}

/// 纯 Rust 紧凑像素图像缓冲区（彻底替代 `cv::Mat`）。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OcrImage {
    pub width: u32,
    pub height: u32,
    pub format: OcrPixelFormat,
    pub data: Vec<u8>,
}

impl OcrImage {
    /// 创建零填充图像（严格校验维度上限与乘法溢出）。
    pub fn new_zeroed(width: u32, height: u32, format: OcrPixelFormat) -> Option<Self> {
        if width == 0 || height == 0 || width > MAX_OCR_IMAGE_DIM || height > MAX_OCR_IMAGE_DIM {
            return None;
        }
        let stride = (width as usize).checked_mul(format.channels())?;
        let total = stride.checked_mul(height as usize)?;
        Some(Self {
            width,
            height,
            format,
            data: vec![0u8; total],
        })
    }

    /// 用指定通道值填充整图。
    pub fn filled(width: u32, height: u32, format: OcrPixelFormat, pixel: [u8; 4]) -> Option<Self> {
        let mut img = Self::new_zeroed(width, height, format)?;
        let ch = format.channels();
        match ch {
            1 => img.data.fill(pixel[0]),
            3 => {
                for px in img.data.as_chunks_mut::<3>().0 {
                    px[0] = pixel[0];
                    px[1] = pixel[1];
                    px[2] = pixel[2];
                }
            }
            4 => {
                for px in img.data.as_chunks_mut::<4>().0 {
                    *px = pixel;
                }
            }
            _ => unreachable!(),
        }
        Some(img)
    }

    /// 从紧密缓冲构造图像。
    pub fn from_vec(
        width: u32,
        height: u32,
        format: OcrPixelFormat,
        data: Vec<u8>,
    ) -> Option<Self> {
        if width == 0 || height == 0 || width > MAX_OCR_IMAGE_DIM || height > MAX_OCR_IMAGE_DIM {
            return None;
        }
        let expected = (width as usize)
            .checked_mul(format.channels())?
            .checked_mul(height as usize)?;
        if data.len() != expected {
            return None;
        }
        Some(Self {
            width,
            height,
            format,
            data,
        })
    }

    #[inline]
    pub const fn is_empty(&self) -> bool {
        self.width == 0 || self.height == 0 || self.data.is_empty()
    }

    #[inline]
    pub const fn channels(&self) -> usize {
        self.format.channels()
    }

    #[inline]
    pub const fn stride(&self) -> usize {
        (self.width as usize) * self.format.channels()
    }

    #[inline]
    pub fn row(&self, y: u32) -> &[u8] {
        let s = self.stride();
        let off = (y as usize) * s;
        &self.data[off..off + s]
    }

    #[inline]
    pub fn row_mut(&mut self, y: u32) -> &mut [u8] {
        let s = self.stride();
        let off = (y as usize) * s;
        &mut self.data[off..off + s]
    }

    #[inline]
    pub fn pixel(&self, x: u32, y: u32) -> &[u8] {
        let ch = self.channels();
        let off = (y as usize) * self.stride() + (x as usize) * ch;
        &self.data[off..off + ch]
    }

    #[inline]
    pub fn set_pixel(&mut self, x: u32, y: u32, val: &[u8]) {
        let ch = self.channels();
        let off = (y as usize) * self.stride() + (x as usize) * ch;
        self.data[off..off + ch].copy_from_slice(&val[..ch]);
    }

    /// 按 BT.601 近似 `(29*B + 150*G + 77*R) >> 8` 转为单通道灰度图（与 C++ OCR 基线 1:1 对齐）。
    pub fn to_gray8(&self) -> Self {
        if self.format == OcrPixelFormat::Gray8 {
            return self.clone();
        }
        let ch = self.channels();
        let mut out = vec![0u8; (self.width as usize) * (self.height as usize)];
        for (idx, px) in self.data.chunks_exact(ch).enumerate() {
            let luma = (29u32 * (px[0] as u32) + 150u32 * (px[1] as u32) + 77u32 * (px[2] as u32))
                >> 8;
            out[idx] = luma.min(255) as u8;
        }
        Self {
            width: self.width,
            height: self.height,
            format: OcrPixelFormat::Gray8,
            data: out,
        }
    }

    /// 转为 24bpp BGR 图像。
    pub fn to_bgr8(&self) -> Self {
        match self.format {
            OcrPixelFormat::Bgr8 => self.clone(),
            OcrPixelFormat::Gray8 => {
                let mut out = Vec::with_capacity(self.data.len() * 3);
                for &g in &self.data {
                    out.extend_from_slice(&[g, g, g]);
                }
                Self {
                    width: self.width,
                    height: self.height,
                    format: OcrPixelFormat::Bgr8,
                    data: out,
                }
            }
            OcrPixelFormat::Bgra8 => {
                let mut out = Vec::with_capacity((self.width as usize) * (self.height as usize) * 3);
                for px in self.data.as_chunks::<4>().0 {
                    out.extend_from_slice(&[px[0], px[1], px[2]]);
                }
                Self {
                    width: self.width,
                    height: self.height,
                    format: OcrPixelFormat::Bgr8,
                    data: out,
                }
            }
        }
    }

    /// 转为 32bpp BGRA 图像（供 Windows.Media.Ocr `BitmapPixelFormat::Bgra8` 直通喂入）。
    pub fn to_bgra8(&self) -> Self {
        match self.format {
            OcrPixelFormat::Bgra8 => self.clone(),
            OcrPixelFormat::Bgr8 => {
                let mut out = Vec::with_capacity((self.width as usize) * (self.height as usize) * 4);
                for px in self.data.as_chunks::<3>().0 {
                    out.extend_from_slice(&[px[0], px[1], px[2], 255]);
                }
                Self {
                    width: self.width,
                    height: self.height,
                    format: OcrPixelFormat::Bgra8,
                    data: out,
                }
            }
            OcrPixelFormat::Gray8 => {
                let mut out = Vec::with_capacity(self.data.len() * 4);
                for &g in &self.data {
                    out.extend_from_slice(&[g, g, g, 255]);
                }
                Self {
                    width: self.width,
                    height: self.height,
                    format: OcrPixelFormat::Bgra8,
                    data: out,
                }
            }
        }
    }

    /// 区域平均降采样（放大时自动转双线性插值；`ui`/`worker-ort` 下启用 SIMD 加速，纯 `client` 下零外部依赖纯 Rust 实现）。
    pub fn resize_area(&self, dst_w: u32, dst_h: u32) -> Option<Self> {
        if dst_w == 0 || dst_h == 0 || dst_w > MAX_OCR_IMAGE_DIM || dst_h > MAX_OCR_IMAGE_DIM {
            return None;
        }
        if dst_w == self.width && dst_h == self.height {
            return Some(self.clone());
        }
        if dst_w > self.width || dst_h > self.height {
            return self.resize_bilinear(dst_w, dst_h);
        }
        #[cfg(any(feature = "ui", feature = "worker-ort"))]
        {
            self.resize_with_fir(dst_w, dst_h, FilterType::Box)
        }
        #[cfg(not(any(feature = "ui", feature = "worker-ort")))]
        {
            self.resize_area_pure(dst_w, dst_h)
        }
    }

    /// 双线性插值缩放（`ui`/`worker-ort` 下启用 SIMD 加速，纯 `client` 下零外部依赖纯 Rust 实现）。
    pub fn resize_bilinear(&self, dst_w: u32, dst_h: u32) -> Option<Self> {
        if dst_w == 0 || dst_h == 0 || dst_w > MAX_OCR_IMAGE_DIM || dst_h > MAX_OCR_IMAGE_DIM {
            return None;
        }
        if dst_w == self.width && dst_h == self.height {
            return Some(self.clone());
        }
        #[cfg(any(feature = "ui", feature = "worker-ort"))]
        {
            self.resize_with_fir(dst_w, dst_h, FilterType::Bilinear)
        }
        #[cfg(not(any(feature = "ui", feature = "worker-ort")))]
        {
            self.resize_bilinear_pure(dst_w, dst_h)
        }
    }

    #[cfg(any(feature = "ui", feature = "worker-ort"))]
    fn resize_with_fir(&self, dst_w: u32, dst_h: u32, filter: FilterType) -> Option<Self> {
        let pixel_type = match self.format {
            OcrPixelFormat::Gray8 => PixelType::U8,
            OcrPixelFormat::Bgr8 => PixelType::U8x3,
            OcrPixelFormat::Bgra8 => PixelType::U8x4,
        };
        let src_view = FirImageRef::new(self.width, self.height, &self.data, pixel_type).ok()?;
        let mut dst_img = FirImage::new(dst_w, dst_h, pixel_type);
        let options = ResizeOptions::new().resize_alg(ResizeAlg::Convolution(filter));
        let ok = OCR_THREAD_RESIZER
            .with(|cell| cell.borrow_mut().resize(&src_view, &mut dst_img, Some(&options)).is_ok());
        if !ok {
            return None;
        }
        Self::from_vec(dst_w, dst_h, self.format, dst_img.into_vec())
    }

    #[cfg(not(any(feature = "ui", feature = "worker-ort")))]
    fn resize_area_pure(&self, dst_w: u32, dst_h: u32) -> Option<Self> {
        let src_w = self.width as usize;
        let src_h = self.height as usize;
        let dw = dst_w as usize;
        let dh = dst_h as usize;
        let ch = self.channels();
        if src_w == 0
            || src_h == 0
            || self.width > MAX_OCR_IMAGE_DIM
            || self.height > MAX_OCR_IMAGE_DIM
            || self.data.len() != src_w.checked_mul(ch)?.checked_mul(src_h)?
        {
            return None;
        }

        let mut x_meta: Vec<(usize, usize, usize)> = Vec::with_capacity(dw);
        let mut x_weights: Vec<f32> = Vec::with_capacity(src_w + dw * 2);
        let scale_x = (src_w as f64) / (dw as f64);
        for dx in 0..dw {
            let sx0 = (dx as f64) * scale_x;
            let sx1 = ((dx + 1) as f64) * scale_x;
            let ix0 = (sx0.floor() as usize).min(src_w - 1);
            let ix1 = (sx1.ceil() as usize).clamp(ix0 + 1, src_w);
            let w_start = x_weights.len();
            let mut w_sum = 0.0f64;
            for sx in ix0..ix1 {
                let overlap = (sx1.min((sx + 1) as f64) - sx0.max(sx as f64)).max(0.0);
                x_weights.push(overlap as f32);
                w_sum += overlap;
            }
            if w_sum > 0.0 {
                let inv = (1.0 / w_sum) as f32;
                for w in &mut x_weights[w_start..] {
                    *w *= inv;
                }
            }
            x_meta.push((ix0, ix1, w_start));
        }

        let row_elems = dw.checked_mul(ch)?;
        let out_bytes = row_elems.checked_mul(dh)?;
        let mut out = vec![0u8; out_bytes];
        let mut accum = vec![0.0f32; row_elems];
        let scale_y = (src_h as f64) / (dh as f64);
        let src_stride = src_w * ch;

        for dy in 0..dh {
            let sy0 = (dy as f64) * scale_y;
            let sy1 = ((dy + 1) as f64) * scale_y;
            let iy0 = (sy0.floor() as usize).min(src_h - 1);
            let iy1 = (sy1.ceil() as usize).clamp(iy0 + 1, src_h);

            let mut wy_sum = 0.0f64;
            for sy in iy0..iy1 {
                wy_sum += (sy1.min((sy + 1) as f64) - sy0.max(sy as f64)).max(0.0);
            }
            let inv_y = if wy_sum > 0.0 { 1.0 / wy_sum } else { 1.0 };

            accum.fill(0.0);
            for sy in iy0..iy1 {
                let wy =
                    ((sy1.min((sy + 1) as f64) - sy0.max(sy as f64)).max(0.0) * inv_y) as f32;
                let srow = &self.data[sy * src_stride..(sy + 1) * src_stride];
                for (dx, &(ix0, ix1, w_start)) in x_meta.iter().enumerate() {
                    let dst_base = dx * ch;
                    let weights = &x_weights[w_start..w_start + (ix1 - ix0)];
                    for (k, sx) in (ix0..ix1).enumerate() {
                        let w = weights[k] * wy;
                        let src_base = sx * ch;
                        for c in 0..ch {
                            accum[dst_base + c] += (srow[src_base + c] as f32) * w;
                        }
                    }
                }
            }

            let drow = &mut out[dy * row_elems..(dy + 1) * row_elems];
            for (dst, &val) in drow.iter_mut().zip(accum.iter()) {
                *dst = val.round().clamp(0.0, 255.0) as u8;
            }
        }

        Self::from_vec(dst_w, dst_h, self.format, out)
    }

    #[cfg(not(any(feature = "ui", feature = "worker-ort")))]
    fn resize_bilinear_pure(&self, dst_w: u32, dst_h: u32) -> Option<Self> {
        let src_w = self.width as usize;
        let src_h = self.height as usize;
        let dw = dst_w as usize;
        let dh = dst_h as usize;
        let ch = self.channels();
        if src_w == 0
            || src_h == 0
            || self.width > MAX_OCR_IMAGE_DIM
            || self.height > MAX_OCR_IMAGE_DIM
            || self.data.len() != src_w.checked_mul(ch)?.checked_mul(src_h)?
        {
            return None;
        }

        let scale_x = (src_w as f64) / (dw as f64);
        let scale_y = (src_h as f64) / (dh as f64);
        let max_sx = (src_w - 1) as f64;
        let max_sy = (src_h - 1) as f64;

        let mut x_map: Vec<(usize, usize, f32)> = Vec::with_capacity(dw);
        for dx in 0..dw {
            let fx = (((dx as f64) + 0.5) * scale_x - 0.5).clamp(0.0, max_sx);
            let x0 = fx.floor() as usize;
            let x1 = (x0 + 1).min(src_w - 1);
            let wx = (fx - (x0 as f64)) as f32;
            x_map.push((x0 * ch, x1 * ch, wx));
        }

        let row_elems = dw.checked_mul(ch)?;
        let out_bytes = row_elems.checked_mul(dh)?;
        let mut out = vec![0u8; out_bytes];
        let src_stride = src_w * ch;

        for dy in 0..dh {
            let fy = (((dy as f64) + 0.5) * scale_y - 0.5).clamp(0.0, max_sy);
            let y0 = fy.floor() as usize;
            let y1 = (y0 + 1).min(src_h - 1);
            let wy = (fy - (y0 as f64)) as f32;
            let inv_wy = 1.0 - wy;

            let r0 = &self.data[y0 * src_stride..(y0 + 1) * src_stride];
            let r1 = &self.data[y1 * src_stride..(y1 + 1) * src_stride];
            let drow = &mut out[dy * row_elems..(dy + 1) * row_elems];

            for (dx, &(x0_off, x1_off, wx)) in x_map.iter().enumerate() {
                let inv_wx = 1.0 - wx;
                let dst_off = dx * ch;
                for c in 0..ch {
                    let top = (r0[x0_off + c] as f32) * inv_wx + (r0[x1_off + c] as f32) * wx;
                    let bot = (r1[x0_off + c] as f32) * inv_wx + (r1[x1_off + c] as f32) * wx;
                    drow[dst_off + c] =
                        (top * inv_wy + bot * wy).round().clamp(0.0, 255.0) as u8;
                }
            }
        }

        Self::from_vec(dst_w, dst_h, self.format, out)
    }

    /// 常数色四周留白（等价 `cv::copyMakeBorder(..., BORDER_CONSTANT)`）。
    pub fn pad_constant(&self, pad: u32, color: [u8; 4]) -> Option<Self> {
        if pad == 0 {
            return Some(self.clone());
        }
        let nw = self.width.checked_add(pad.checked_mul(2)?)?;
        let nh = self.height.checked_add(pad.checked_mul(2)?)?;
        let mut out = Self::filled(nw, nh, self.format, color)?;
        let ch = self.channels();
        let src_row_bytes = self.stride();
        let x_off = (pad as usize) * ch;
        for y in 0..self.height {
            let dst_row = out.row_mut(y + pad);
            dst_row[x_off..x_off + src_row_bytes].copy_from_slice(self.row(y));
        }
        Some(out)
    }

    /// 边缘像素复制留白（等价 `cv::copyMakeBorder(..., BORDER_REPLICATE)`）。
    pub fn pad_replicate(&self, pad: u32) -> Option<Self> {
        if pad == 0 {
            return Some(self.clone());
        }
        let nw = self.width.checked_add(pad.checked_mul(2)?)?;
        let nh = self.height.checked_add(pad.checked_mul(2)?)?;
        let mut out = Self::new_zeroed(nw, nh, self.format)?;
        let ch = self.channels();
        let max_sx = self.width - 1;
        let max_sy = self.height - 1;
        for dy in 0..nh {
            let sy = dy.saturating_sub(pad).min(max_sy);
            let srow = self.row(sy);
            let drow = out.row_mut(dy);
            for dx in 0..nw {
                let sx = dx.saturating_sub(pad).min(max_sx) as usize;
                let dst_off = (dx as usize) * ch;
                drow[dst_off..dst_off + ch].copy_from_slice(&srow[sx * ch..(sx + 1) * ch]);
            }
        }
        Some(out)
    }

    /// 色彩反相（保持 Alpha 通道不变）。
    pub fn invert(&self) -> Self {
        let mut out = self.clone();
        match out.format {
            OcrPixelFormat::Gray8 | OcrPixelFormat::Bgr8 => {
                for b in &mut out.data {
                    *b = 255u8.saturating_sub(*b);
                }
            }
            OcrPixelFormat::Bgra8 => {
                for px in out.data.as_chunks_mut::<4>().0 {
                    px[0] = 255u8.saturating_sub(px[0]);
                    px[1] = 255u8.saturating_sub(px[1]);
                    px[2] = 255u8.saturating_sub(px[2]);
                }
            }
        }
        out
    }

    /// 逆时针旋转 90°（用于竖排文本裁剪块拉平）。
    pub fn rotate_90_ccw(&self) -> Self {
        let mut out = Self::new_zeroed(self.height, self.width, self.format)
            .expect("validated dimensions cannot fail rotation");
        let ch = self.channels();
        for sy in 0..self.height {
            let srow = self.row(sy);
            for sx in 0..self.width {
                let dx = sy;
                let dy = self.width - 1 - sx;
                let sp = &srow[(sx as usize) * ch..(sx as usize + 1) * ch];
                out.set_pixel(dx, dy, sp);
            }
        }
        out
    }

    /// 裁切矩形 ROI（自动钳制至图像边界）。
    pub fn crop(&self, roi: PixelRect) -> Option<Self> {
        let clamped = roi.clamp_to_bounds(self.width as i32, self.height as i32);
        if clamped.is_empty() {
            return None;
        }
        let mut out = Self::new_zeroed(clamped.width as u32, clamped.height as u32, self.format)?;
        let ch = self.channels();
        let x0 = (clamped.x as usize) * ch;
        let row_bytes = (clamped.width as usize) * ch;
        for dy in 0..(clamped.height as u32) {
            let srow = self.row((clamped.y as u32) + dy);
            out.row_mut(dy).copy_from_slice(&srow[x0..x0 + row_bytes]);
        }
        Some(out)
    }
}

/// 单行 OCR 识别结果（含 UTF-32 码点 1:1 字符盒、版面分栏 ID 与对齐行 ID）。
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OcrResult {
    pub text: String,
    pub confidence: f32,
    pub box_rect: PixelRect,
    /// 与 `text.chars()` 码点序列 1:1 对应的原图物理像素子包围盒。
    pub char_boxes: Vec<PixelRect>,
    /// 所属版面分栏/局部 UI 区块 ID（同区域流式阅读，跨区域隔离防串行）。
    pub layout_region_id: i32,
    /// 严格水平对齐的逻辑行 ID（同区域且基线严格对齐时共享同一 ID）。
    pub aligned_row_id: i32,
}

impl OcrResult {
    pub fn new(text: impl Into<String>, confidence: f32, box_rect: PixelRect) -> Self {
        Self {
            text: text.into(),
            confidence,
            box_rect,
            char_boxes: Vec::new(),
            layout_region_id: 0,
            aligned_row_id: -1,
        }
    }
}

/// 二维码 / 条码识别结果。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OcrQrResult {
    pub text: String,
    pub bounding_box: PixelRect,
    pub corners: [Point2f; 4],
    /// 制式标识，如 `"QR_CODE"`, `"MICRO_QR_CODE"`, `"EAN_13"`, `"UPC_A"`, `"DATA_MATRIX"`, `"PDF_417"`, `"AZTEC"`。
    pub format: String,
}

impl Default for OcrQrResult {
    fn default() -> Self {
        Self {
            text: String::new(),
            bounding_box: PixelRect::default(),
            corners: [Point2f::default(); 4],
            format: "QR_CODE".to_string(),
        }
    }
}

/// 精确 OCR 引擎来源谱系条目。
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OcrEngineSource {
    /// 如 `"windows_ocr"`, `"ppocr_v6_small"`, `"ppocr_v6_medium"`, `"ppocr_v4_mobile"`, `"ppocr_v4_server"`, `"script_korean"` 等。
    pub id: String,
    /// 推理后端：`"ort_dml_gpu"`, `"ort_cpu"`, `"winml_dml_gpu"`, `"winml_cpu"`, `"system"`, `""`。
    pub backend: String,
    /// 高精度精修或自动扩展复核覆盖行数。
    pub refined_count: u32,
    /// 是否为辅助精修/扩展语种/补充降级源。
    pub is_auxiliary: bool,
}

/// 完整页面 OCR + 条码提取结果。
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OcrPageExtraction {
    pub lines: Vec<OcrResult>,
    pub qr_codes: Vec<OcrQrResult>,
    pub active_engine: String,
    pub engine_sources: Vec<OcrEngineSource>,
    pub elapsed_ms: i64,
    pub used_custom_vlm: bool,
    pub custom_vlm_attempted: bool,
    pub custom_vlm_has_bboxes: bool,
    pub fallback_reason: String,
}

/// WinRT OCR 或分词器产出的原始词块。
#[derive(Debug, Clone, Default, PartialEq)]
pub struct OcrWordToken {
    pub text: String,
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
    pub native_line_id: i32,
    pub native_line_top: f32,
    pub native_line_bottom: f32,
}

impl OcrWordToken {
    #[inline]
    pub fn cy(&self) -> f32 {
        self.y + self.h * 0.5
    }

    #[inline]
    pub fn right(&self) -> f32 {
        self.x + self.w
    }

    #[inline]
    pub fn bottom(&self) -> f32 {
        self.y + self.h
    }
}

/// 深度 OCR 单次运行分阶段耗时与诊断统计（与 `T3OR v4` `WireRunStats` 1:1 对齐）。
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DeepOcrRunStats {
    pub total_ms: i64,
    pub load_ms: i64,
    pub det_ms: i64,
    pub pack_ms: i64,
    pub rec_ms: i64,
    pub refine_ms: i64,
    pub detected_quads: u32,
    pub strip_count: u32,
    pub server_refine_candidate_count: u32,
    pub server_refined_count: u32,
    pub active_sessions: u32,
    pub auto_script_switched: bool,
    pub bucket_profile: String,
    pub detected_script: String,
    pub active_tier: String,
    pub engine_generation: String,
    pub active_backend: String,
}

/// 慢路径 OCR 实时阶段事件枚举（与 `OcrRecognitionStage` / `T3OR v4` 数值 1:1 锁定）。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[repr(u32)]
pub enum OcrRecognitionStage {
    Heartbeat = 0,
    LowConfidenceRefining = 1,
    AutoScriptSwitching = 2,
    DeepModelLoading = 3,
    DeepCpuInference = 4,
    DeepMultiLineRecognizing = 5,
}

impl OcrRecognitionStage {
    pub const fn from_u32(v: u32) -> Option<Self> {
        match v {
            0 => Some(Self::Heartbeat),
            1 => Some(Self::LowConfidenceRefining),
            2 => Some(Self::AutoScriptSwitching),
            3 => Some(Self::DeepModelLoading),
            4 => Some(Self::DeepCpuInference),
            5 => Some(Self::DeepMultiLineRecognizing),
            _ => None,
        }
    }
}

/// DBNet 检测概率图健康诊断快照（用于 `#477` 0-quad Canary 零误杀守卫）。
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct DetProbMapDiagnostics {
    pub is_empty: bool,
    pub has_non_finite: bool,
    pub min_val: f32,
    pub max_val: f32,
    pub mean_val: f32,
    pub total_pixels: usize,
    pub above_binary_thresh_pixels: usize,
}

impl Default for DetProbMapDiagnostics {
    fn default() -> Self {
        Self {
            is_empty: true,
            has_non_finite: false,
            min_val: 0.0,
            max_val: 0.0,
            mean_val: 0.0,
            total_pixels: 0,
            above_binary_thresh_pixels: 0,
        }
    }
}

impl DetProbMapDiagnostics {
    #[inline]
    pub const fn dynamic_range(&self) -> f32 {
        self.max_val - self.min_val
    }
}

/// DBNet 检测输出的四点文本框（顺时针 `[TL, TR, BR, BL]`）。
#[derive(Debug, Clone, Copy, Default, PartialEq, Serialize, Deserialize)]
pub struct DbDetectedQuad {
    pub corners: [Point2f; 4],
    pub score: f32,
}

/// SVTR / CRNN CTC Greedy 单字符解码片段。
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct CtcDecodedChar {
    pub utf8_char: String,
    pub confidence: f32,
    pub start_step: usize,
    pub peak_step: usize,
    pub end_step: usize,
    pub norm_left: f32,
    pub norm_right: f32,
}

/// SVTR / CRNN CTC Greedy 整行解码结果。
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct CtcDecodeOutput {
    pub text: String,
    pub confidence: f32,
    pub chars: Vec<CtcDecodedChar>,
}

/// `t3k-ocr` 统一错误类型。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum OcrError {
    InvalidInput(String),
    ProtocolError(String),
    IoError(String),
    EngineUnavailable(String),
    RuntimeFailure(String),
}

impl fmt::Display for OcrError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::InvalidInput(msg) => write!(f, "invalid ocr input: {msg}"),
            Self::ProtocolError(msg) => write!(f, "ocr ipc protocol error: {msg}"),
            Self::IoError(msg) => write!(f, "ocr io error: {msg}"),
            Self::EngineUnavailable(msg) => write!(f, "ocr engine unavailable: {msg}"),
            Self::RuntimeFailure(msg) => write!(f, "ocr runtime failure: {msg}"),
        }
    }
}

impl std::error::Error for OcrError {}

// ── UTF-8 码点拆分与比例字符盒单一事实源 ─────────────────────────────────────────

/// 将 UTF-8 字符串按 Unicode 标量值拆分为独立字符串切片。
pub fn split_utf8_codepoints(text: &str) -> Vec<String> {
    text.chars().map(|ch| ch.to_string()).collect()
}

/// 统计 UTF-8 字符串中的 Unicode 码点个数。
#[inline]
pub fn count_utf8_codepoints(text: &str) -> usize {
    text.chars().count()
}

/// 字符相对视觉宽度权重（CJK 全角 2.0，窄标点/空格 0.55，拉丁数字 1.0）。
#[inline]
pub fn visual_char_weight(ch: char) -> f32 {
    let cp = ch as u32;
    if (0x3400..=0x4DBF).contains(&cp)
        || (0x4E00..=0x9FFF).contains(&cp)
        || (0x3000..=0x30FF).contains(&cp)
        || (0xAC00..=0xD7AF).contains(&cp)
        || (0xF900..=0xFAFF).contains(&cp)
        || (0xFF01..=0xFF60).contains(&cp)
    {
        2.0
    } else if matches!(ch, ' ' | '\t' | 'i' | 'l' | 'I' | '.' | ',' | ':' | ';' | '!' | '|') {
        0.55
    } else {
        1.0
    }
}

/// 按字符视觉宽度比例为给定文本行和包围盒构造 1:1 对应的字符级子包围盒（SSOT）。
pub fn build_proportional_char_boxes(text: &str, bounds: PixelRect) -> Vec<PixelRect> {
    let chars: Vec<char> = text.chars().collect();
    if chars.is_empty() {
        return Vec::new();
    }
    if bounds.is_empty() {
        return vec![PixelRect::default(); chars.len()];
    }

    let weights: Vec<f32> = chars.iter().map(|&c| visual_char_weight(c)).collect();
    let total_weight: f32 = weights.iter().sum::<f32>().max(1e-5);
    let mut boxes = Vec::with_capacity(chars.len());
    let mut acc = 0.0f32;
    let bx = bounds.x as f32;
    let bw = bounds.width as f32;

    for w in weights {
        let x0 = (bx + (acc / total_weight) * bw).floor() as i32;
        acc += w;
        let x1 = (bx + (acc / total_weight) * bw).ceil() as i32;
        let clamped_x0 = x0.clamp(bounds.x, bounds.right().saturating_sub(1));
        let clamped_x1 = x1.max(clamped_x0 + 1).min(bounds.right());
        boxes.push(PixelRect::new(
            clamped_x0,
            bounds.y,
            (clamped_x1 - clamped_x0).max(1),
            bounds.height.max(1),
        ));
    }
    boxes
}

/// 计算非空字符盒列表的紧致外包围盒。
pub fn compute_tight_box(char_boxes: &[PixelRect], fallback: PixelRect) -> PixelRect {
    if char_boxes.is_empty() {
        return PixelRect::default();
    }
    let mut x1 = i32::MAX;
    let mut y1 = i32::MAX;
    let mut x2 = i32::MIN;
    let mut y2 = i32::MIN;
    for cb in char_boxes {
        x1 = x1.min(cb.x);
        y1 = y1.min(cb.y);
        x2 = x2.max(cb.x + cb.width.max(1));
        y2 = y2.max(cb.y + cb.height.max(1));
    }
    if x1 > x2 || y1 > y2 {
        fallback
    } else {
        PixelRect::new(x1, y1, (x2 - x1).max(1), (y2 - y1).max(1))
    }
}

#[cfg(feature = "ui")]
mod graphics_bridge {
    use super::{FloatRect, OcrImage, OcrPixelFormat, PixelRect, Point2f};
    use t3k_graphics::{
        ImageBuf, PixelFormat as GfxPixelFormat, PointF as GfxPointF, RectF as GfxRectF,
        RectI as GfxRectI,
    };

    impl From<PixelRect> for GfxRectI {
        #[inline]
        fn from(r: PixelRect) -> Self {
            Self::from_xywh(r.x, r.y, r.width, r.height)
        }
    }

    impl From<GfxRectI> for PixelRect {
        #[inline]
        fn from(r: GfxRectI) -> Self {
            Self::from_ltrb(r.left, r.top, r.right, r.bottom)
        }
    }

    impl From<FloatRect> for GfxRectF {
        #[inline]
        fn from(r: FloatRect) -> Self {
            Self::new(r.left, r.top, r.right, r.bottom)
        }
    }

    impl From<GfxRectF> for FloatRect {
        #[inline]
        fn from(r: GfxRectF) -> Self {
            Self::new(r.left, r.top, r.right, r.bottom)
        }
    }

    impl From<Point2f> for GfxPointF {
        #[inline]
        fn from(p: Point2f) -> Self {
            Self::new(p.x, p.y)
        }
    }

    impl From<GfxPointF> for Point2f {
        #[inline]
        fn from(p: GfxPointF) -> Self {
            Self::new(p.x, p.y)
        }
    }

    impl OcrImage {
        /// 从 `t3k_graphics::ImageBuf` 无损转换为 `OcrImage`。
        pub fn from_graphics_buf(buf: &ImageBuf) -> Option<Self> {
            let tight = buf.to_tight();
            let fmt = match tight.format() {
                GfxPixelFormat::Gray8 => OcrPixelFormat::Gray8,
                GfxPixelFormat::Bgr8 => OcrPixelFormat::Bgr8,
                GfxPixelFormat::Bgra8Straight | GfxPixelFormat::Bgra8Premul => {
                    OcrPixelFormat::Bgra8
                }
            };
            Self::from_vec(tight.width(), tight.height(), fmt, tight.as_bytes().to_vec())
        }

        /// 转换为 `t3k_graphics::ImageBuf`（供 Direct2D / 微晶工作台渲染消费）。
        pub fn to_graphics_buf(&self) -> Option<ImageBuf> {
            let fmt = match self.format {
                OcrPixelFormat::Gray8 => GfxPixelFormat::Gray8,
                OcrPixelFormat::Bgr8 => GfxPixelFormat::Bgr8,
                OcrPixelFormat::Bgra8 => GfxPixelFormat::Bgra8Straight,
            };
            ImageBuf::from_vec(
                self.width,
                self.height,
                self.stride(),
                fmt,
                self.data.clone(),
            )
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{MAX_OCR_IMAGE_DIM, OcrImage, OcrPixelFormat};

    #[test]
    fn resize_area_and_bilinear_support_all_pixel_formats_and_bounds() {
        for (fmt, pixel) in [
            (OcrPixelFormat::Gray8, [77, 0, 0, 0]),
            (OcrPixelFormat::Bgr8, [12, 128, 240, 0]),
            (OcrPixelFormat::Bgra8, [12, 128, 240, 200]),
        ] {
            let solid = OcrImage::filled(8, 8, fmt, pixel).unwrap();
            assert!(solid.resize_area(0, 4).is_none());
            assert!(solid.resize_area(4, 0).is_none());
            assert!(solid.resize_area(MAX_OCR_IMAGE_DIM + 1, 4).is_none());
            assert!(solid.resize_bilinear(4, MAX_OCR_IMAGE_DIM + 1).is_none());

            let same = solid.resize_area(8, 8).unwrap();
            assert_eq!(same, solid);

            let down = solid.resize_area(3, 5).unwrap();
            assert_eq!(down.width, 3);
            assert_eq!(down.height, 5);
            let ch = fmt.channels();
            for y in 0..5 {
                for x in 0..3 {
                    for c in 0..ch {
                        assert!(
                            down.pixel(x, y)[c].abs_diff(pixel[c]) <= 1,
                            "pixel mismatch at ({x}, {y}) ch {c}: {:?} vs {:?}",
                            down.pixel(x, y),
                            &pixel[..ch]
                        );
                    }
                }
            }

            let up = solid.resize_bilinear(13, 11).unwrap();
            assert_eq!(up.width, 13);
            assert_eq!(up.height, 11);
            for y in 0..11 {
                for x in 0..13 {
                    for c in 0..ch {
                        assert!(
                            up.pixel(x, y)[c].abs_diff(pixel[c]) <= 1,
                            "pixel mismatch at ({x}, {y}) ch {c}: {:?} vs {:?}",
                            up.pixel(x, y),
                            &pixel[..ch]
                        );
                    }
                }
            }

            // resize_area 放大时自动转双线性
            let up_via_area = solid.resize_area(10, 8).unwrap();
            assert_eq!(up_via_area.width, 10);
            assert_eq!(up_via_area.height, 8);
        }
    }

    #[test]
    fn resize_area_box_averages_blocks_and_bilinear_interpolates_gradient() {
        // 4x4 Gray8: 左半 0, 右半 200 -> 2x2 area 应分别为 0 和 200; 1x1 area 应为 100
        let mut img = OcrImage::new_zeroed(4, 4, OcrPixelFormat::Gray8).unwrap();
        for y in 0..4 {
            for x in 2..4 {
                img.set_pixel(x, y, &[200]);
            }
        }
        let d2 = img.resize_area(2, 2).unwrap();
        assert_eq!(d2.pixel(0, 0), &[0]);
        assert_eq!(d2.pixel(1, 0), &[200]);
        assert_eq!(d2.pixel(0, 1), &[0]);
        assert_eq!(d2.pixel(1, 1), &[200]);

        let d1 = img.resize_area(1, 1).unwrap();
        assert_eq!(d1.pixel(0, 0), &[100]);

        // 2x1 Bgra8: [0, 100, 200, 255] -> [100, 200, 0, 255] 放大到 3x1 中心点应为 [50, 150, 100, 255]
        let grad = OcrImage::from_vec(
            2,
            1,
            OcrPixelFormat::Bgra8,
            vec![0, 100, 200, 255, 100, 200, 0, 255],
        )
        .unwrap();
        let up3 = grad.resize_bilinear(3, 1).unwrap();
        assert_eq!(up3.pixel(0, 0), &[0, 100, 200, 255]);
        assert_eq!(up3.pixel(1, 0), &[50, 150, 100, 255]);
        assert_eq!(up3.pixel(2, 0), &[100, 200, 0, 255]);
    }
}

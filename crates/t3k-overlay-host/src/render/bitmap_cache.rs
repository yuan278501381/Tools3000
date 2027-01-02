//! 通用 Direct2D GPU 纹理与画刷缓存层 (`render/bitmap_cache.rs`)。
//!
//! 定位：纯通用图形底座，零业务反向依赖，可供拼图工作台、长图精修窗及后续任意多图画布统一复用：
//! - `D2dBitmapCache`：按 `(rt_raw, device_epoch)` 绑定生命周期、带容量与字节数双上限的有界 LRU 缓存；
//!   首次未命中时将 `ImageBuf` 一次性上传至 GPU `ID2D1Bitmap` 并同步预构建 `ID2D1BitmapBrush`，
//!   后续缩放 / 平移 / 拖拽 / 悬停 / 旋转均 0 次 CPU 像素拷贝、0 次软件旋转、0 次 PCIe 纹理重传；
//! - `compute_bitmap_brush_transform`：纯数学 2×3 仿射矩阵直接完成 `0° / 90° / 180° / 270°` 顺时针硬件旋转与缩放，
//!   配合 `ID2D1RenderTarget::FillRoundedRectangle` 单 DrawCall 直出圆角图像，彻底消灭 `PushLayer(geometricMask)` 离屏 Pass；
//! - `get_or_create_checkerboard_brush`：以极小 `2*cell × 2*cell` 常驻 `WRAP` 纹理画刷 1 次 DrawCall 替代数千次循环矩形填充。

use std::collections::VecDeque;

use t3k_graphics::{ImageBuf, PixelFormat, RectF, RectI};
use windows::Win32::Graphics::Direct2D::Common::{
    D2D1_ALPHA_MODE_PREMULTIPLIED, D2D1_PIXEL_FORMAT, D2D_SIZE_U,
};
use windows::Win32::Graphics::Direct2D::{
    D2D1_BITMAP_BRUSH_PROPERTIES, D2D1_BITMAP_INTERPOLATION_MODE_LINEAR,
    D2D1_BITMAP_INTERPOLATION_MODE_NEAREST_NEIGHBOR, D2D1_BITMAP_PROPERTIES,
    D2D1_EXTEND_MODE_CLAMP, D2D1_EXTEND_MODE_WRAP, ID2D1Bitmap, ID2D1BitmapBrush,
    ID2D1RenderTarget,
};
use windows::Win32::Graphics::Dxgi::Common::DXGI_FORMAT_B8G8R8A8_UNORM;
use windows::core::Interface;
use windows_numerics::Matrix3x2;

use crate::native_win::rect_f_to_d2d;
use crate::render::d2d::rounded_rect;

/// 单块 GPU 瓦片最大高度（严守 Direct2D 16384 纹理上限，4096px 兼顾超长图与显存粒度）。
pub const MAX_GPU_TILE_HEIGHT_PX: u32 = 4096;

/// O(1) 轻量图像缓存指纹（指针 + 尺寸 + 格式 + 稀疏像素采样，零全图扫描，用于自动识别图像内容替换）。
#[inline]
pub fn compute_image_buf_cache_key(img: &ImageBuf) -> u64 {
    let bytes = img.as_bytes();
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    let mix = |acc: &mut u64, v: u64| {
        *acc ^= v;
        *acc = acc.wrapping_mul(0x0100_0000_01b3);
    };
    mix(&mut h, bytes.as_ptr() as u64);
    mix(&mut h, bytes.len() as u64);
    mix(&mut h, img.width() as u64);
    mix(&mut h, img.height() as u64);
    mix(&mut h, img.stride() as u64);
    mix(&mut h, img.format() as u64);
    if !bytes.is_empty() {
        let step = (bytes.len() / 16).max(1);
        let mut idx = 0usize;
        for _ in 0..16 {
            mix(&mut h, bytes[idx] as u64);
            idx = (idx + step).min(bytes.len() - 1);
        }
        mix(&mut h, bytes[bytes.len() - 1] as u64);
    }
    h
}

/// 默认最大缓存条数上限（超出按 LRU 淘汰）。
pub const DEFAULT_BITMAP_CACHE_MAX_ENTRIES: usize = 48;
/// 默认最大 GPU 纹理字节预算（256 MiB，超出即按 LRU 淘汰最久未用项）。
pub const DEFAULT_BITMAP_CACHE_MAX_BYTES: usize = 256 * 1024 * 1024;

struct CachedBitmapEntry {
    key: u64,
    width: u32,
    height: u32,
    byte_size: usize,
    bitmap: ID2D1Bitmap,
    brush: ID2D1BitmapBrush,
}

struct CachedCheckerboard {
    cell_px: u32,
    color_a: [u8; 4],
    color_b: [u8; 4],
    brush: ID2D1BitmapBrush,
}

/// 与特定 `ID2D1RenderTarget` + `device_epoch` 严格绑定的有界 LRU GPU 纹理缓存。
pub struct D2dBitmapCache {
    bound_rt_raw: usize,
    bound_epoch: u64,
    max_entries: usize,
    max_bytes: usize,
    total_bytes: usize,
    entries: VecDeque<CachedBitmapEntry>,
    checkerboard: Option<CachedCheckerboard>,
}

impl Default for D2dBitmapCache {
    fn default() -> Self {
        Self::new(
            DEFAULT_BITMAP_CACHE_MAX_ENTRIES,
            DEFAULT_BITMAP_CACHE_MAX_BYTES,
        )
    }
}

impl D2dBitmapCache {
    pub fn new(max_entries: usize, max_bytes: usize) -> Self {
        Self {
            bound_rt_raw: 0,
            bound_epoch: 0,
            max_entries: max_entries.max(1),
            max_bytes: max_bytes.max(1024 * 1024),
            total_bytes: 0,
            entries: VecDeque::new(),
            checkerboard: None,
        }
    }

    /// 绑定并校验当前渲染目标与设备代际；若发生设备丢失重建或切换渲染目标，立即清空旧设备相关 COM 对象。
    pub fn sync_target(&mut self, rt: &ID2D1RenderTarget, device_epoch: u64) {
        let rt_raw = rt.as_raw() as usize;
        if self.bound_rt_raw != rt_raw || self.bound_epoch != device_epoch {
            self.clear();
            self.bound_rt_raw = rt_raw;
            self.bound_epoch = device_epoch;
        }
    }

    /// 清空全部缓存的 GPU `ID2D1Bitmap` / `ID2D1BitmapBrush` 并归还显存。
    pub fn clear(&mut self) {
        self.entries.clear();
        self.total_bytes = 0;
        self.checkerboard = None;
    }

    /// 仅保留仍活跃的纹理键，删除已移除图块对应显存。
    pub fn retain_keys(&mut self, active_keys: &[u64]) {
        self.entries.retain(|e| active_keys.contains(&e.key));
        self.total_bytes = self.entries.iter().map(|e| e.byte_size).sum();
    }

    #[allow(dead_code)]
    #[inline]
    pub fn len(&self) -> usize {
        self.entries.len()
    }

    #[allow(dead_code)]
    #[inline]
    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    #[allow(dead_code)]
    #[inline]
    pub fn total_bytes(&self) -> usize {
        self.total_bytes
    }

    /// 获取或一次性上传 `ImageBuf` 对应的 `(ID2D1Bitmap, ID2D1BitmapBrush)`。
    pub fn get_or_upload(
        &mut self,
        rt: &ID2D1RenderTarget,
        device_epoch: u64,
        key: u64,
        img: &ImageBuf,
    ) -> Option<(ID2D1Bitmap, ID2D1BitmapBrush)> {
        let w = img.width();
        let h = img.height();
        if w == 0 || h == 0 {
            return None;
        }
        self.sync_target(rt, device_epoch);

        if let Some(pos) = self
            .entries
            .iter()
            .position(|e| e.key == key && e.width == w && e.height == h)
        {
            if pos + 1 != self.entries.len()
                && let Some(entry) = self.entries.remove(pos)
            {
                self.entries.push_back(entry);
            }
            let back = self.entries.back()?;
            return Some((back.bitmap.clone(), back.brush.clone()));
        }

        // 若同 key 尺寸发生变化，先淘汰旧版本
        if let Some(old_pos) = self.entries.iter().position(|e| e.key == key)
            && let Some(old) = self.entries.remove(old_pos)
        {
            self.total_bytes = self.total_bytes.saturating_sub(old.byte_size);
        }

        let bitmap = upload_image_buf_to_d2d_bitmap(rt, img)?;
        let brush_props = D2D1_BITMAP_BRUSH_PROPERTIES {
            extendModeX: D2D1_EXTEND_MODE_CLAMP,
            extendModeY: D2D1_EXTEND_MODE_CLAMP,
            interpolationMode: D2D1_BITMAP_INTERPOLATION_MODE_LINEAR,
        };
        let brush = unsafe { rt.CreateBitmapBrush(&bitmap, Some(&brush_props), None) }.ok()?;

        let byte_size = (w as usize).saturating_mul(h as usize).saturating_mul(4);
        self.evict_for_budget(byte_size);
        self.total_bytes = self.total_bytes.saturating_add(byte_size);
        self.entries.push_back(CachedBitmapEntry {
            key,
            width: w,
            height: h,
            byte_size,
            bitmap: bitmap.clone(),
            brush: brush.clone(),
        });
        Some((bitmap, brush))
    }

    fn evict_for_budget(&mut self, incoming_bytes: usize) {
        while !self.entries.is_empty()
            && (self.entries.len() >= self.max_entries
                || self.total_bytes.saturating_add(incoming_bytes) > self.max_bytes)
        {
            if let Some(evicted) = self.entries.pop_front() {
                self.total_bytes = self.total_bytes.saturating_sub(evicted.byte_size);
            }
        }
    }

    /// 获取或创建常驻 `WRAP` 棋盘格画刷（`2*cell × 2*cell` 极小纹理，单 DrawCall 填充任意大透明画布）。
    pub fn get_or_create_checkerboard_brush(
        &mut self,
        rt: &ID2D1RenderTarget,
        device_epoch: u64,
        cell_px: u32,
        color_a_bgra: [u8; 4],
        color_b_bgra: [u8; 4],
    ) -> Option<ID2D1BitmapBrush> {
        let cell = cell_px.clamp(4, 128);
        self.sync_target(rt, device_epoch);

        if let Some(ref cb) = self.checkerboard
            && cb.cell_px == cell
            && cb.color_a == color_a_bgra
            && cb.color_b == color_b_bgra
        {
            return Some(cb.brush.clone());
        }

        let side = cell * 2;
        let stride = (side as usize) * 4;
        let mut pixels = vec![0u8; stride * (side as usize)];
        for y in 0..side {
            let row_off = (y as usize) * stride;
            let top_half = y < cell;
            for x in 0..side {
                let left_half = x < cell;
                let col = if top_half == left_half {
                    color_a_bgra
                } else {
                    color_b_bgra
                };
                let off = row_off + (x as usize) * 4;
                pixels[off..off + 4].copy_from_slice(&col);
            }
        }
        let props = D2D1_BITMAP_PROPERTIES {
            pixelFormat: D2D1_PIXEL_FORMAT {
                format: DXGI_FORMAT_B8G8R8A8_UNORM,
                alphaMode: D2D1_ALPHA_MODE_PREMULTIPLIED,
            },
            dpiX: 96.0,
            dpiY: 96.0,
        };
        let bmp = unsafe {
            rt.CreateBitmap(
                D2D_SIZE_U {
                    width: side,
                    height: side,
                },
                Some(pixels.as_ptr().cast()),
                stride as u32,
                &props,
            )
        }
        .ok()?;
        let bprops = D2D1_BITMAP_BRUSH_PROPERTIES {
            extendModeX: D2D1_EXTEND_MODE_WRAP,
            extendModeY: D2D1_EXTEND_MODE_WRAP,
            interpolationMode: D2D1_BITMAP_INTERPOLATION_MODE_NEAREST_NEIGHBOR,
        };
        let brush = unsafe { rt.CreateBitmapBrush(&bmp, Some(&bprops), None) }.ok()?;
        self.checkerboard = Some(CachedCheckerboard {
            cell_px: cell,
            color_a: color_a_bgra,
            color_b: color_b_bgra,
            brush: brush.clone(),
        });
        Some(brush)
    }

    /// 零 `PushLayer`、零 CPU 旋转、零重复上传绘制缓存图像：
    /// - `corner_radius <= 0.5 && rotation_quarter % 4 == 0`：直走 `rt.DrawBitmap`；
    /// - 带圆角或 90°/180°/270° 旋转：直接设置 `ID2D1BitmapBrush` 2×3 硬件仿射矩阵并单次 `FillRoundedRectangle` / `FillRectangle` 直出。
    #[allow(clippy::too_many_arguments)]
    pub fn draw_image_cached(
        &mut self,
        rt: &ID2D1RenderTarget,
        device_epoch: u64,
        key: u64,
        img: &ImageBuf,
        dst: RectF,
        corner_radius: f32,
        rotation_quarter: i32,
        opacity: f32,
    ) -> bool {
        if img.width() == 0 || img.height() == 0 || dst.width() <= 0.0 || dst.height() <= 0.0 {
            return false;
        }
        let Some((bmp, brush)) = self.get_or_upload(rt, device_epoch, key, img) else {
            return false;
        };
        let safe_op = if opacity.is_finite() {
            opacity.clamp(0.0, 1.0)
        } else {
            1.0
        };
        if safe_op <= 0.001 {
            return true;
        }
        let q = rotation_quarter.rem_euclid(4);
        let rad = corner_radius.max(0.0);
        let dst_rc = rect_f_to_d2d(dst);
        unsafe {
            if rad <= 0.5 && q == 0 {
                rt.DrawBitmap(
                    &bmp,
                    Some(&dst_rc),
                    safe_op,
                    D2D1_BITMAP_INTERPOLATION_MODE_LINEAR,
                    None,
                );
            } else {
                let tf = compute_bitmap_brush_transform(img.width(), img.height(), dst, q);
                brush.SetOpacity(safe_op);
                brush.SetTransform(&tf);
                if rad > 0.5 {
                    let rr = rounded_rect(dst_rc, rad);
                    rt.FillRoundedRectangle(&rr, &brush);
                } else {
                    rt.FillRectangle(&dst_rc, &brush);
                }
            }
        }
        true
    }

    /// 零每帧 CPU 裁切、零每帧纹理上传绘制任意尺寸图像的指定源子矩形（自动支持 > 4096px 超长图 4096px GPU 瓦片常驻）。
    ///
    /// - 常规尺寸（`img.height() <= 4096 && img.width() <= 4096`）：整图一次性驻留显存，单次 `DrawBitmap(dst, src)` 采样；
    /// - 超长图（`img.height() > 4096`）：仅对与 `src_rect` 相交的 4096px 水平瓦片惰性上传一次并驻留 LRU，
    ///   滚动/缩放/标注全程 0 CPU `crop_image_buf`、0 PCIe 重传、0 Direct2D 最大纹理溢出。
    #[allow(clippy::too_many_arguments)]
    pub fn draw_tiled_image_subrect_cached(
        &mut self,
        rt: &ID2D1RenderTarget,
        device_epoch: u64,
        base_key: u64,
        img: &ImageBuf,
        src_rect: RectF,
        dst_rect: RectF,
        opacity: f32,
    ) -> bool {
        let iw = img.width();
        let ih = img.height();
        if iw == 0
            || ih == 0
            || src_rect.width() <= 0.0
            || src_rect.height() <= 0.0
            || dst_rect.width() <= 0.0
            || dst_rect.height() <= 0.0
        {
            return false;
        }
        let safe_op = if opacity.is_finite() {
            opacity.clamp(0.0, 1.0)
        } else {
            1.0
        };
        if safe_op <= 0.001 {
            return true;
        }

        let iw_f = iw as f32;
        let ih_f = ih as f32;
        let sx0 = src_rect.left.clamp(0.0, iw_f);
        let sy0 = src_rect.top.clamp(0.0, ih_f);
        let sx1 = src_rect.right.clamp(sx0, iw_f);
        let sy1 = src_rect.bottom.clamp(sy0, ih_f);
        if sx1 - sx0 <= 0.0 || sy1 - sy0 <= 0.0 {
            return false;
        }

        if ih <= MAX_GPU_TILE_HEIGHT_PX && iw <= 8192 {
            let Some((bmp, _)) = self.get_or_upload(rt, device_epoch, base_key, img) else {
                return false;
            };
            let dst_d2d = rect_f_to_d2d(dst_rect);
            let src_d2d = rect_f_to_d2d(RectF::new(sx0, sy0, sx1, sy1));
            unsafe {
                rt.DrawBitmap(
                    &bmp,
                    Some(&dst_d2d),
                    safe_op,
                    D2D1_BITMAP_INTERPOLATION_MODE_LINEAR,
                    Some(&src_d2d),
                );
            }
            return true;
        }

        // 超长图按 4096px 水平条带惰性切片并缓存 GPU 纹理，仅绘制与视口相交的可见条带
        let scale_y = dst_rect.height() / (sy1 - sy0).max(1e-4);
        let first_tile = (sy0.floor() as u32) / MAX_GPU_TILE_HEIGHT_PX;
        let last_tile = ((sy1.ceil() as u32).saturating_sub(1)) / MAX_GPU_TILE_HEIGHT_PX;
        let mut drew_any = false;
        for tile_idx in first_tile..=last_tile {
            let tile_y0 = tile_idx.saturating_mul(MAX_GPU_TILE_HEIGHT_PX);
            if tile_y0 >= ih {
                break;
            }
            let tile_h = (ih - tile_y0).min(MAX_GPU_TILE_HEIGHT_PX);
            let tile_y1 = tile_y0 + tile_h;
            let inter_y0 = sy0.max(tile_y0 as f32);
            let inter_y1 = sy1.min(tile_y1 as f32);
            if inter_y1 <= inter_y0 {
                continue;
            }
            let tile_key = base_key ^ (((tile_idx as u64).wrapping_add(1)).rotate_left(48));
            self.sync_target(rt, device_epoch);
            let bmp_opt = if let Some(pos) = self
                .entries
                .iter()
                .position(|e| e.key == tile_key && e.width == iw && e.height == tile_h)
            {
                if pos + 1 != self.entries.len()
                    && let Some(entry) = self.entries.remove(pos)
                {
                    self.entries.push_back(entry);
                }
                self.entries.back().map(|e| e.bitmap.clone())
            } else {
                let slice_rect = RectI::from_xywh(0, tile_y0 as i32, iw as i32, tile_h as i32);
                crate::native_win::crop_image_buf(img, slice_rect)
                    .and_then(|slice_img| self.get_or_upload(rt, device_epoch, tile_key, &slice_img))
                    .map(|(bmp, _)| bmp)
            };
            if let Some(bmp) = bmp_opt {
                let dst_y0 = dst_rect.top + (inter_y0 - sy0) * scale_y;
                let dst_y1 = dst_rect.top + (inter_y1 - sy0) * scale_y;
                let dst_sub = rect_f_to_d2d(RectF::new(dst_rect.left, dst_y0, dst_rect.right, dst_y1));
                let src_sub = rect_f_to_d2d(RectF::new(
                    sx0,
                    inter_y0 - (tile_y0 as f32),
                    sx1,
                    inter_y1 - (tile_y0 as f32),
                ));
                unsafe {
                    rt.DrawBitmap(
                        &bmp,
                        Some(&dst_sub),
                        safe_op,
                        D2D1_BITMAP_INTERPOLATION_MODE_LINEAR,
                        Some(&src_sub),
                    );
                }
                drew_any = true;
            }
        }
        drew_any
    }
}

/// 纯数学计算将 `(src_w, src_h)` 源纹理经 `q * 90°` 顺时针旋转后精确映射至 `dst` 目标矩形的 D2D `Matrix3x2` 仿射矩阵。
///
/// Direct2D 行向量约定：`x' = x * m11 + y * m21 + m31`，`y' = x * m12 + y * m22 + m32`。
#[inline]
pub fn compute_bitmap_brush_transform(
    src_w: u32,
    src_h: u32,
    dst: RectF,
    rotation_quarter: i32,
) -> Matrix3x2 {
    let sw = (src_w.max(1)) as f32;
    let sh = (src_h.max(1)) as f32;
    let dw = dst.width().max(1e-4);
    let dh = dst.height().max(1e-4);
    match rotation_quarter.rem_euclid(4) {
        // 90° 顺时针：(0,0)->(R,T), (sw,0)->(R,B), (0,sh)->(L,T), (sw,sh)->(L,B)
        1 => Matrix3x2 {
            m11: 0.0,
            m12: dh / sw,
            m21: -dw / sh,
            m22: 0.0,
            m31: dst.right,
            m32: dst.top,
        },
        // 180°：(0,0)->(R,B), (sw,0)->(L,B), (0,sh)->(R,T), (sw,sh)->(L,T)
        2 => Matrix3x2 {
            m11: -dw / sw,
            m12: 0.0,
            m21: 0.0,
            m22: -dh / sh,
            m31: dst.right,
            m32: dst.bottom,
        },
        // 270° 顺时针（90° 逆时针）：(0,0)->(L,B), (sw,0)->(L,T), (0,sh)->(R,B), (sw,sh)->(R,T)
        3 => Matrix3x2 {
            m11: 0.0,
            m12: -dh / sw,
            m21: dw / sh,
            m22: 0.0,
            m31: dst.left,
            m32: dst.bottom,
        },
        // 0°：(0,0)->(L,T), (sw,0)->(R,T), (0,sh)->(L,B), (sw,sh)->(R,B)
        _ => Matrix3x2 {
            m11: dw / sw,
            m12: 0.0,
            m21: 0.0,
            m22: dh / sh,
            m31: dst.left,
            m32: dst.top,
        },
    }
}

/// 一次性将 `ImageBuf` 上传为 `ID2D1Bitmap`（全不透明 `Bgra8Straight` 零拷贝直传，仅含半透明像素时做一次预乘）。
fn upload_image_buf_to_d2d_bitmap(rt: &ID2D1RenderTarget, img: &ImageBuf) -> Option<ID2D1Bitmap> {
    let w = img.width();
    let h = img.height();
    if w == 0 || h == 0 {
        return None;
    }
    let premul_owned: ImageBuf;
    let (src_bytes, src_stride) = match img.format() {
        PixelFormat::Bgra8Premul => (img.as_bytes(), img.stride()),
        PixelFormat::Bgra8Straight => {
            let raw = img.as_bytes();
            let stride = img.stride();
            let row_bytes = (w as usize) * 4;
            let all_opaque = if stride == row_bytes {
                raw.as_chunks::<4>().0.iter().all(|px| px[3] == 255)
            } else {
                (0..h as usize).all(|y| {
                    let row = &raw[y * stride..y * stride + row_bytes];
                    row.as_chunks::<4>().0.iter().all(|px| px[3] == 255)
                })
            };
            if all_opaque {
                // 全不透明直通像素与预乘像素逐字节完全一致，零拷贝直传 GPU
                (raw, stride)
            } else {
                let mut tmp = img.clone();
                for chunk in tmp.as_bytes_mut().as_chunks_mut::<4>().0 {
                    let a = chunk[3] as u16;
                    chunk[0] = ((chunk[0] as u16 * a + 127) / 255) as u8;
                    chunk[1] = ((chunk[1] as u16 * a + 127) / 255) as u8;
                    chunk[2] = ((chunk[2] as u16 * a + 127) / 255) as u8;
                }
                premul_owned = tmp;
                (premul_owned.as_bytes(), premul_owned.stride())
            }
        }
        PixelFormat::Bgr8 | PixelFormat::Gray8 => {
            premul_owned = img.convert_to(PixelFormat::Bgra8Premul);
            (premul_owned.as_bytes(), premul_owned.stride())
        }
    };

    let props = D2D1_BITMAP_PROPERTIES {
        pixelFormat: D2D1_PIXEL_FORMAT {
            format: DXGI_FORMAT_B8G8R8A8_UNORM,
            alphaMode: D2D1_ALPHA_MODE_PREMULTIPLIED,
        },
        dpiX: 96.0,
        dpiY: 96.0,
    };
    unsafe {
        rt.CreateBitmap(
            D2D_SIZE_U {
                width: w,
                height: h,
            },
            Some(src_bytes.as_ptr().cast()),
            src_stride as u32,
            &props,
        )
        .ok()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::render::d2d::SharedGraphics;
    use crate::visual_snapshot::render_d2d_offscreen_premul;

    fn transform_pt(m: Matrix3x2, x: f32, y: f32) -> (f32, f32) {
        (x * m.m11 + y * m.m21 + m.m31, x * m.m12 + y * m.m22 + m.m32)
    }

    fn assert_pt_near(actual: (f32, f32), expected: (f32, f32)) {
        assert!(
            (actual.0 - expected.0).abs() < 1e-3 && (actual.1 - expected.1).abs() < 1e-3,
            "expected ({}, {}), got ({}, {})",
            expected.0,
            expected.1,
            actual.0,
            actual.1
        );
    }

    #[test]
    fn bitmap_brush_transform_maps_all_four_corners_accurately_for_all_rotations() {
        let dst = RectF::new(100.0, 200.0, 500.0, 400.0);
        let sw = 800u32;
        let sh = 400u32;

        // 0°
        let m0 = compute_bitmap_brush_transform(sw, sh, dst, 0);
        assert_pt_near(transform_pt(m0, 0.0, 0.0), (100.0, 200.0));
        assert_pt_near(transform_pt(m0, 800.0, 0.0), (500.0, 200.0));
        assert_pt_near(transform_pt(m0, 0.0, 400.0), (100.0, 400.0));
        assert_pt_near(transform_pt(m0, 800.0, 400.0), (500.0, 400.0));

        // 90° CW: (0,0)->(R,T), (sw,0)->(R,B), (0,sh)->(L,T), (sw,sh)->(L,B)
        let m1 = compute_bitmap_brush_transform(sw, sh, dst, 1);
        assert_pt_near(transform_pt(m1, 0.0, 0.0), (500.0, 200.0));
        assert_pt_near(transform_pt(m1, 800.0, 0.0), (500.0, 400.0));
        assert_pt_near(transform_pt(m1, 0.0, 400.0), (100.0, 200.0));
        assert_pt_near(transform_pt(m1, 800.0, 400.0), (100.0, 400.0));

        // 180°
        let m2 = compute_bitmap_brush_transform(sw, sh, dst, 2);
        assert_pt_near(transform_pt(m2, 0.0, 0.0), (500.0, 400.0));
        assert_pt_near(transform_pt(m2, 800.0, 0.0), (100.0, 400.0));
        assert_pt_near(transform_pt(m2, 0.0, 400.0), (500.0, 200.0));
        assert_pt_near(transform_pt(m2, 800.0, 400.0), (100.0, 200.0));

        // 270° CW (90° CCW): (0,0)->(L,B), (sw,0)->(L,T), (0,sh)->(R,B), (sw,sh)->(R,T)
        let m3 = compute_bitmap_brush_transform(sw, sh, dst, 3);
        assert_pt_near(transform_pt(m3, 0.0, 0.0), (100.0, 400.0));
        assert_pt_near(transform_pt(m3, 800.0, 0.0), (100.0, 200.0));
        assert_pt_near(transform_pt(m3, 0.0, 400.0), (500.0, 400.0));
        assert_pt_near(transform_pt(m3, 800.0, 400.0), (500.0, 200.0));
    }

    #[test]
    fn bitmap_cache_reuses_gpu_bitmap_evicts_lru_and_renders_rotated_rounded_and_checkerboard() {
        let gfx = SharedGraphics::new().expect("SharedGraphics");
        // 左上红、右上绿、左下蓝、右下白四象限 32x32 探测图
        let mut quad = ImageBuf::new_zeroed(32, 32, PixelFormat::Bgra8Straight).unwrap();
        for y in 0..32u32 {
            let row = quad.row_mut(y);
            for x in 0..32u32 {
                let bgra = match (x < 16, y < 16) {
                    (true, true) => [0, 0, 255, 255],       // 红 (TL)
                    (false, true) => [0, 255, 0, 255],      // 绿 (TR)
                    (true, false) => [255, 0, 0, 255],      // 蓝 (BL)
                    (false, false) => [255, 255, 255, 255], // 白 (BR)
                };
                let off = (x as usize) * 4;
                row[off..off + 4].copy_from_slice(&bgra);
            }
        }

        let mut cache = D2dBitmapCache::new(2, 1024 * 1024);
        let out = render_d2d_offscreen_premul(&gfx, 160, 120, |rt| {
            // 1. 首次上传 + 命中复用必须返回同一 COM ID2D1Bitmap 指针（零重复上传）
            let (b1, _) = cache.get_or_upload(rt, 1, 10, &quad).expect("first upload");
            let (b2, _) = cache.get_or_upload(rt, 1, 10, &quad).expect("cache hit");
            assert_eq!(b1.as_raw(), b2.as_raw());
            assert_eq!(cache.len(), 1);

            // 2. LRU 淘汰（max_entries = 2）
            let _ = cache.get_or_upload(rt, 1, 20, &quad).expect("k20");
            let _ = cache.get_or_upload(rt, 1, 30, &quad).expect("k30");
            assert_eq!(cache.len(), 2);

            // 3. retain_keys 立即回收已删除图块
            cache.retain_keys(&[30]);
            assert_eq!(cache.len(), 1);

            // 4. 单 DrawCall 棋盘格背景
            let cb = cache
                .get_or_create_checkerboard_brush(
                    rt,
                    1,
                    8,
                    [230, 230, 230, 255],
                    [180, 180, 180, 255],
                )
                .expect("checkerboard brush");
            unsafe {
                rt.FillRectangle(&rect_f_to_d2d(RectF::new(0.0, 0.0, 160.0, 120.0)), &cb);
            }

            // 5. 90° CW 硬件旋转 + 圆角绘制（0 PushLayer）
            assert!(cache.draw_image_cached(
                rt,
                1,
                30,
                &quad,
                RectF::new(20.0, 20.0, 100.0, 100.0),
                12.0,
                1,
                1.0,
            ));

            // 6. epoch 变更必须清空旧设备相关对象
            cache.sync_target(rt, 2);
            assert!(cache.is_empty());
        })
        .expect("offscreen render");

        // 校验 90° CW 旋转结果：原左上红 (TL) 旋转 90° CW 后应落于绘制区右上 (x=80, y=35)
        let tr_px = &out.row(35)[80 * 4..80 * 4 + 4];
        assert!(
            tr_px[2] > 200 && tr_px[1] < 40 && tr_px[0] < 40,
            "90° CW rotated TL-red must land in TR quadrant, got BGRA={tr_px:?}"
        );
        // 原左下蓝 (BL) 旋转 90° CW 后应落于绘制区左上 (x=35, y=35)
        let tl_px = &out.row(35)[35 * 4..35 * 4 + 4];
        assert!(
            tl_px[0] > 200 && tl_px[1] < 40 && tl_px[2] < 40,
            "90° CW rotated BL-blue must land in TL quadrant, got BGRA={tl_px:?}"
        );
        // 校验棋盘格像素确实呈现交替明暗两色（(2,2) 与 (10,2)）
        let c0 = &out.row(2)[2 * 4..2 * 4 + 4];
        let c1 = &out.row(2)[10 * 4..10 * 4 + 4];
        assert_ne!(c0[0], c1[0], "checkerboard adjacent cells must alternate colors");
    }

    #[test]
    fn tiled_image_subrect_cache_slices_tall_images_over_4096px_and_reuses_gpu_tiles() {
        let gfx = SharedGraphics::new().expect("SharedGraphics");
        // 构造高度 5000px (> MAX_GPU_TILE_HEIGHT_PX=4096) 双色带长图：
        // 0..4096 为纯红 (B=0,G=0,R=255)，4096..5000 为纯蓝 (B=255,G=0,R=0)
        let mut tall = ImageBuf::new_zeroed(32, 5000, PixelFormat::Bgra8Straight).unwrap();
        for y in 0..5000u32 {
            let px = if y < MAX_GPU_TILE_HEIGHT_PX {
                [0u8, 0, 255, 255]
            } else {
                [255u8, 0, 0, 255]
            };
            let row = tall.row_mut(y);
            for x in 0..32usize {
                row[x * 4..x * 4 + 4].copy_from_slice(&px);
            }
        }
        let key = compute_image_buf_cache_key(&tall);
        let mut cache = D2dBitmapCache::new(8, 32 * 1024 * 1024);

        // 跨越 4096px 瓦片接缝采样 [4046..4146) (100px 高，上半红、下半蓝)
        let out = render_d2d_offscreen_premul(&gfx, 32, 100, |rt| {
            assert!(cache.draw_tiled_image_subrect_cached(
                rt,
                1,
                key,
                &tall,
                RectF::new(0.0, 4046.0, 32.0, 4146.0),
                RectF::new(0.0, 0.0, 32.0, 100.0),
                1.0,
            ));
            let count_after_first = cache.len();
            assert_eq!(
                count_after_first, 2,
                "crossing 4096px seam must cache exactly 2 GPU tiles"
            );
            // 二次重绘完全复用已有 2 张瓦片，缓存条目数不增长
            assert!(cache.draw_tiled_image_subrect_cached(
                rt,
                1,
                key,
                &tall,
                RectF::new(0.0, 4046.0, 32.0, 4146.0),
                RectF::new(0.0, 0.0, 32.0, 100.0),
                1.0,
            ));
            assert_eq!(cache.len(), count_after_first);
        })
        .expect("offscreen tiled render");

        let top_px = &out.row(10)[16 * 4..16 * 4 + 4];
        assert!(
            top_px[2] > 200 && top_px[0] < 40,
            "rows < 4096 must render red from tile 0, got BGRA={top_px:?}"
        );
        let bot_px = &out.row(90)[16 * 4..16 * 4 + 4];
        assert!(
            bot_px[0] > 200 && bot_px[2] < 40,
            "rows >= 4096 must render blue from tile 1, got BGRA={bot_px:?}"
        );
    }
}

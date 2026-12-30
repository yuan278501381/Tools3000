//! 鼠标点击波纹/高亮合成 (`CursorOverlay`) 与进程内轻量 GIF 编码器 (`GifPaletteOptimizer` + `LightweightGifEncoder`)。
//!
//! 零 OpenCV、纯 Rust 实现：
//! 1. `CursorOverlay`：预计算欧氏距离表 + Screen Studio 弹性点击微缩放 + 双键点击波纹与聚光高亮环 +
//!    可回滚 `CursorOverlayPatch`；
//! 2. `GifPaletteOptimizer`：RGB555 32768 桶直方图 + Median-Cut 256 色自适应调色板（中性灰保真色差惩罚）+
//!    Sierra-2-4A 误差扩散抖动 + 帧间透明差分脏包围盒；
//! 3. `LightweightGifEncoder`：标准 GIF89a 封装（Netscape 2.0 循环扩展 + Graphic Control Extension + LZW 编码）。

use std::f32::consts::PI;
use std::sync::OnceLock;

use t3k_graphics::{ImageBuf, PixelFormat};

const SQRT_TABLE_SIZE: usize = 65_536;
const HIST_SIZE_RGB555: usize = 32_768;

fn sqrt_lookup_table() -> &'static [f32] {
    static TABLE: OnceLock<Vec<f32>> = OnceLock::new();
    TABLE.get_or_init(|| (0..SQRT_TABLE_SIZE).map(|i| (i as f32).sqrt()).collect())
}

/// 快速欧氏距离查表（`< 65536` 零 `sqrt` 开销）。
#[inline]
pub fn fast_distance(d2: i32) -> f32 {
    if d2 <= 0 {
        return 0.0;
    }
    let idx = d2 as usize;
    if idx < SQRT_TABLE_SIZE {
        sqrt_lookup_table()[idx]
    } else {
        (d2 as f32).sqrt()
    }
}

/// 计算 macOS / Screen Studio 风格弹性点击微缩放倍率 `t in [0.0..1.0] -> [0.78..1.38..1.00]`。
pub fn calculate_click_zoom_scale(t: f32) -> f32 {
    if !(0.0..1.0).contains(&t) {
        return 1.0;
    }
    if t < 0.18 {
        let p = t / 0.18;
        1.0 - 0.22 * (p * (PI * 0.5)).sin()
    } else if t < 0.50 {
        let p = (t - 0.18) / 0.32;
        0.78 + 0.60 * (p * (PI * 0.5)).sin()
    } else {
        let p = (t - 0.50) / 0.50;
        1.38 - 0.38 * (0.5 - 0.5 * (p * PI).cos())
    }
}

/// 点击波纹事件记录。
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ClickRippleEvent {
    pub x: i32,
    pub y: i32,
    pub started_ms: u64,
    pub is_right: bool,
}

/// 录制区域矩形（屏幕坐标）。
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct CaptureRegionRect {
    pub x: i32,
    pub y: i32,
    pub width: u32,
    pub height: u32,
}

/// 光标叠加补丁（备份覆盖前的原始像素区域，支持 `restore` 无损还原）。
#[derive(Debug, Clone)]
pub struct CursorOverlayPatch {
    pub x: u32,
    pub y: u32,
    pub width: u32,
    pub height: u32,
    bytes_per_pixel: usize,
    original_pixels: Vec<u8>,
}

impl CursorOverlayPatch {
    /// 将合成前的原始像素还原回 `ImageBuf`。
    pub fn restore_into(&self, frame: &mut ImageBuf) {
        if self.width == 0 || self.height == 0 || self.original_pixels.is_empty() {
            return;
        }
        if frame.format().bytes_per_pixel() != self.bytes_per_pixel {
            return;
        }
        let row_bytes = (self.width as usize) * self.bytes_per_pixel;
        let x_off = (self.x as usize) * self.bytes_per_pixel;
        for row in 0..self.height {
            let fy = self.y + row;
            if fy >= frame.height() {
                break;
            }
            let dst_row = frame.row_mut(fy);
            if x_off + row_bytes > dst_row.len() {
                break;
            }
            let src_start = (row as usize) * row_bytes;
            dst_row[x_off..x_off + row_bytes]
                .copy_from_slice(&self.original_pixels[src_start..src_start + row_bytes]);
        }
    }
}

/// 鼠标光标与点击波纹/高亮环合成器。
#[derive(Debug, Default, Clone)]
pub struct CursorOverlay {
    active_ripples: Vec<ClickRippleEvent>,
    ripple_duration_ms: u64,
}

impl CursorOverlay {
    pub const fn new() -> Self {
        Self {
            active_ripples: Vec::new(),
            ripple_duration_ms: 420,
        }
    }

    pub fn trigger_click(&mut self, x: i32, y: i32, now_ms: u64, is_right: bool) {
        self.active_ripples.push(ClickRippleEvent {
            x,
            y,
            started_ms: now_ms,
            is_right,
        });
    }

    pub fn active_ripple_count(&self) -> usize {
        self.active_ripples.len()
    }

    /// 将当前光标高亮环与活跃点击波纹合成到 `ImageBuf`，返回可回滚的 `CursorOverlayPatch`。
    #[allow(clippy::too_many_arguments)]
    pub fn apply_to_frame(
        &mut self,
        frame: &mut ImageBuf,
        region: CaptureRegionRect,
        cursor_screen_x: i32,
        cursor_screen_y: i32,
        now_ms: u64,
        show_highlight_halo: bool,
        show_click_effects: bool,
    ) -> Option<CursorOverlayPatch> {
        let duration = self.ripple_duration_ms.max(1);
        self.active_ripples
            .retain(|r| now_ms >= r.started_ms && (now_ms - r.started_ms) < duration);

        let fw = frame.width() as i32;
        let fh = frame.height() as i32;
        if fw <= 0 || fh <= 0 {
            return None;
        }
        let bpp = frame.format().bytes_per_pixel();
        if bpp != 3 && bpp != 4 {
            return None;
        }

        let rel_cx = cursor_screen_x - region.x;
        let rel_cy = cursor_screen_y - region.y;

        let mut min_x = fw;
        let mut min_y = fh;
        let mut max_x = 0i32;
        let mut max_y = 0i32;

        let mut include_circle = |cx: i32, cy: i32, radius: i32| {
            min_x = min_x.min(cx - radius - 2);
            min_y = min_y.min(cy - radius - 2);
            max_x = max_x.max(cx + radius + 2);
            max_y = max_y.max(cy + radius + 2);
        };

        if show_highlight_halo {
            include_circle(rel_cx, rel_cy, 22);
        }
        if show_click_effects {
            for ripple in &self.active_ripples {
                let rx = ripple.x - region.x;
                let ry = ripple.y - region.y;
                include_circle(rx, ry, 34);
            }
        }

        min_x = min_x.clamp(0, fw);
        min_y = min_y.clamp(0, fh);
        max_x = max_x.clamp(0, fw);
        max_y = max_y.clamp(0, fh);
        if min_x >= max_x || min_y >= max_y {
            return None;
        }

        let pw = (max_x - min_x) as u32;
        let ph = (max_y - min_y) as u32;
        let row_bytes = (pw as usize) * bpp;
        let mut backup = Vec::with_capacity(row_bytes * (ph as usize));
        for y in (min_y as u32)..(max_y as u32) {
            let row = frame.row(y);
            let start = (min_x as usize) * bpp;
            backup.extend_from_slice(&row[start..start + row_bytes]);
        }

        // 1. 光标柔和聚光环
        if show_highlight_halo {
            draw_filled_halo(frame, rel_cx, rel_cy, 20.0, [255, 220, 64], 88);
        }

        // 2. 活跃点击波纹（左键琥珀金 / 右键霓虹蓝）
        if show_click_effects {
            for ripple in &self.active_ripples {
                let progress = ((now_ms - ripple.started_ms) as f32 / (duration as f32)).clamp(0.0, 1.0);
                let radius = 6.0 + 24.0 * (1.0 - (1.0 - progress).powi(2));
                let alpha = ((1.0 - progress) * 210.0).round() as u8;
                let rgb = if ripple.is_right {
                    [56, 189, 248]
                } else {
                    [251, 191, 36]
                };
                draw_ring_aa(
                    frame,
                    ripple.x - region.x,
                    ripple.y - region.y,
                    radius,
                    2.6,
                    rgb,
                    alpha,
                );
            }
        }

        Some(CursorOverlayPatch {
            x: min_x as u32,
            y: min_y as u32,
            width: pw,
            height: ph,
            bytes_per_pixel: bpp,
            original_pixels: backup,
        })
    }
}

fn blend_pixel_rgb(frame: &mut ImageBuf, x: i32, y: i32, rgb: [u8; 3], alpha: u8) {
    if alpha == 0 || x < 0 || y < 0 || x >= (frame.width() as i32) || y >= (frame.height() as i32) {
        return;
    }
    let bpp = frame.format().bytes_per_pixel();
    let row = frame.row_mut(y as u32);
    let idx = (x as usize) * bpp;
    let a = alpha as u32;
    let inv = 255 - a;
    // Frame 像素为 BGRA / BGR 排布
    row[idx] = (((rgb[2] as u32) * a + (row[idx] as u32) * inv + 127) / 255) as u8;
    row[idx + 1] = (((rgb[1] as u32) * a + (row[idx + 1] as u32) * inv + 127) / 255) as u8;
    row[idx + 2] = (((rgb[0] as u32) * a + (row[idx + 2] as u32) * inv + 127) / 255) as u8;
    if bpp == 4 {
        row[idx + 3] = 255;
    }
}

fn draw_filled_halo(frame: &mut ImageBuf, cx: i32, cy: i32, radius: f32, rgb: [u8; 3], max_alpha: u8) {
    let r_ceil = radius.ceil() as i32;
    for dy in -r_ceil..=r_ceil {
        for dx in -r_ceil..=r_ceil {
            let d = fast_distance(dx * dx + dy * dy);
            if d <= radius {
                let falloff = (1.0 - d / radius).powf(1.6);
                let a = ((max_alpha as f32) * falloff).round() as u8;
                blend_pixel_rgb(frame, cx + dx, cy + dy, rgb, a);
            }
        }
    }
}

fn draw_ring_aa(
    frame: &mut ImageBuf,
    cx: i32,
    cy: i32,
    radius: f32,
    thickness: f32,
    rgb: [u8; 3],
    max_alpha: u8,
) {
    let half_t = (thickness * 0.5).max(0.75);
    let outer = (radius + half_t + 1.0).ceil() as i32;
    for dy in -outer..=outer {
        for dx in -outer..=outer {
            let d = fast_distance(dx * dx + dy * dy);
            let dist_to_ring = (d - radius).abs();
            if dist_to_ring <= half_t + 1.0 {
                let cov = (1.0 - (dist_to_ring - half_t).max(0.0)).clamp(0.0, 1.0);
                let a = ((max_alpha as f32) * cov).round() as u8;
                blend_pixel_rgb(frame, cx + dx, cy + dy, rgb, a);
            }
        }
    }
}

// ── Median-Cut 256 色量化 + Sierra-2-4A 误差扩散抖动 ───────────────────────────

#[derive(Debug, Clone)]
struct ColorBox {
    indices: Vec<u16>,
    min_r: u8,
    max_r: u8,
    min_g: u8,
    max_g: u8,
    min_b: u8,
    max_b: u8,
    total_weight: u64,
}

impl ColorBox {
    fn from_indices(indices: Vec<u16>, hist: &[u64]) -> Self {
        let mut min_r = 31u8;
        let mut max_r = 0u8;
        let mut min_g = 31u8;
        let mut max_g = 0u8;
        let mut min_b = 31u8;
        let mut max_b = 0u8;
        let mut total_weight = 0u64;
        for &c15 in &indices {
            let r5 = ((c15 >> 10) & 0x1F) as u8;
            let g5 = ((c15 >> 5) & 0x1F) as u8;
            let b5 = (c15 & 0x1F) as u8;
            min_r = min_r.min(r5);
            max_r = max_r.max(r5);
            min_g = min_g.min(g5);
            max_g = max_g.max(g5);
            min_b = min_b.min(b5);
            max_b = max_b.max(b5);
            total_weight = total_weight.saturating_add(hist[c15 as usize]);
        }
        Self {
            indices,
            min_r,
            max_r,
            min_g,
            max_g,
            min_b,
            max_b,
            total_weight,
        }
    }

    fn longest_axis_span(&self) -> (u8, u8) {
        let dr = self.max_r.saturating_sub(self.min_r);
        let dg = self.max_g.saturating_sub(self.min_g);
        let db = self.max_b.saturating_sub(self.min_b);
        if dg >= dr && dg >= db {
            (1, dg)
        } else if dr >= db {
            (0, dr)
        } else {
            (2, db)
        }
    }

    fn split_priority(&self) -> u64 {
        let (_, span) = self.longest_axis_span();
        if self.indices.len() <= 1 || span == 0 {
            return 0;
        }
        self.total_weight.saturating_mul(span as u64 + 1)
    }
}

/// 量化帧结果（含 256 色调色板与帧间透明差分脏包围盒）。
#[derive(Debug, Clone)]
pub struct QuantizedGifFrame {
    pub width: u32,
    pub height: u32,
    pub indices: Vec<u8>,
    pub dirty_left: u32,
    pub dirty_top: u32,
    pub dirty_right: u32,
    pub dirty_bottom: u32,
}

/// 进程内轻量 GIF 调色板优化器（Median-Cut 256 色 + Sierra-2-4A 抖动 + 帧间透明差分）。
pub struct GifPaletteOptimizer {
    pub palette_r: [u8; 256],
    pub palette_g: [u8; 256],
    pub palette_b: [u8; 256],
    color_map: Vec<u8>,
    accum_hist: Vec<u64>,
    accum_sum_r: Vec<u64>,
    accum_sum_g: Vec<u64>,
    accum_sum_b: Vec<u64>,
    pub valid_color_count: usize,
    pub reserve_transparent: bool,
    pub enable_dithering: bool,
    pub enable_frame_diff: bool,
    pub initialized: bool,
    prev_frame_bgr: Vec<u8>,
    prev_width: u32,
    prev_height: u32,
}

impl Default for GifPaletteOptimizer {
    fn default() -> Self {
        Self::new(false, true, false)
    }
}

impl GifPaletteOptimizer {
    pub fn new(reserve_transparent: bool, enable_dithering: bool, enable_frame_diff: bool) -> Self {
        Self {
            palette_r: [0u8; 256],
            palette_g: [0u8; 256],
            palette_b: [0u8; 256],
            color_map: vec![0u8; HIST_SIZE_RGB555],
            accum_hist: vec![0u64; HIST_SIZE_RGB555],
            accum_sum_r: vec![0u64; HIST_SIZE_RGB555],
            accum_sum_g: vec![0u64; HIST_SIZE_RGB555],
            accum_sum_b: vec![0u64; HIST_SIZE_RGB555],
            valid_color_count: if reserve_transparent { 255 } else { 256 },
            reserve_transparent,
            enable_dithering,
            enable_frame_diff,
            initialized: false,
            prev_frame_bgr: Vec::new(),
            prev_width: 0,
            prev_height: 0,
        }
    }

    /// 透明色索引（仅 `reserve_transparent == true` 时启用，固定为 `255`）。
    pub const fn transparent_index(&self) -> Option<u8> {
        if self.reserve_transparent {
            Some(255)
        } else {
            None
        }
    }

    pub fn reset_histogram(&mut self) {
        self.accum_hist.fill(0);
        self.accum_sum_r.fill(0);
        self.accum_sum_g.fill(0);
        self.accum_sum_b.fill(0);
    }

    /// 累加一帧 BGRA/BGR 图像的 RGB555 颜色直方图。
    pub fn accumulate_histogram(&mut self, frame: &ImageBuf) {
        let bpp = frame.format().bytes_per_pixel();
        if bpp != 3 && bpp != 4 {
            return;
        }
        for y in 0..frame.height() {
            let row = frame.row(y);
            for px in row.chunks_exact(bpp) {
                if self.reserve_transparent && bpp == 4 && px[3] < 128 {
                    continue;
                }
                let b = px[0] as usize;
                let g = px[1] as usize;
                let r = px[2] as usize;
                let c15 = ((r >> 3) << 10) | ((g >> 3) << 5) | (b >> 3);
                self.accum_hist[c15] += 1;
                self.accum_sum_r[c15] += r as u64;
                self.accum_sum_g[c15] += g as u64;
                self.accum_sum_b[c15] += b as u64;
            }
        }
    }

    /// 执行加权 Median-Cut 构建至多 256（或 255 + 透明槽）色调色板与 RGB555 查找表。
    pub fn finalize_palette_from_histogram(&mut self) {
        let max_colors = if self.reserve_transparent { 255 } else { 256 };
        let non_empty: Vec<u16> = self
            .accum_hist
            .iter()
            .enumerate()
            .filter_map(|(i, &cnt)| if cnt > 0 { Some(i as u16) } else { None })
            .collect();

        if non_empty.is_empty() {
            self.palette_r.fill(0);
            self.palette_g.fill(0);
            self.palette_b.fill(0);
            self.color_map.fill(0);
            self.valid_color_count = 1;
            self.initialized = true;
            return;
        }

        let mut boxes = vec![ColorBox::from_indices(non_empty, &self.accum_hist)];
        while boxes.len() < max_colors {
            let Some((best_idx, _)) = boxes
                .iter()
                .enumerate()
                .filter(|(_, b)| b.split_priority() > 0)
                .max_by_key(|(_, b)| b.split_priority())
            else {
                break;
            };

            let mut target = boxes.swap_remove(best_idx);
            let (axis, _) = target.longest_axis_span();
            target.indices.sort_unstable_by_key(|&c15| match axis {
                0 => (c15 >> 10) & 0x1F,
                1 => (c15 >> 5) & 0x1F,
                _ => c15 & 0x1F,
            });

            let half_weight = target.total_weight / 2;
            let mut acc = 0u64;
            let mut split_at = 1usize;
            for (idx, &c15) in target.indices.iter().enumerate() {
                acc += self.accum_hist[c15 as usize];
                if acc >= half_weight && idx + 1 < target.indices.len() {
                    split_at = idx + 1;
                    break;
                }
            }
            let right_indices = target.indices.split_off(split_at);
            boxes.push(ColorBox::from_indices(target.indices, &self.accum_hist));
            boxes.push(ColorBox::from_indices(right_indices, &self.accum_hist));
        }

        self.valid_color_count = boxes.len().min(max_colors);
        for (i, b) in boxes.iter().take(self.valid_color_count).enumerate() {
            let mut sum_r = 0u64;
            let mut sum_g = 0u64;
            let mut sum_b = 0u64;
            let mut cnt = 0u64;
            for &c15 in &b.indices {
                let idx = c15 as usize;
                sum_r += self.accum_sum_r[idx];
                sum_g += self.accum_sum_g[idx];
                sum_b += self.accum_sum_b[idx];
                cnt += self.accum_hist[idx];
            }
            if let Some(avg_r) = (sum_r + cnt / 2).checked_div(cnt) {
                self.palette_r[i] = avg_r.min(255) as u8;
                self.palette_g[i] = ((sum_g + cnt / 2) / cnt).min(255) as u8;
                self.palette_b[i] = ((sum_b + cnt / 2) / cnt).min(255) as u8;
            }
        }

        // 构建 32768 项感知加权 + 中性灰保真最近色映射表
        for c15 in 0..HIST_SIZE_RGB555 {
            let cnt = self.accum_hist[c15];
            let (r, g, b) = if let Some(avg_r) = (self.accum_sum_r[c15] + cnt / 2).checked_div(cnt)
            {
                (
                    avg_r as i32,
                    ((self.accum_sum_g[c15] + cnt / 2) / cnt) as i32,
                    ((self.accum_sum_b[c15] + cnt / 2) / cnt) as i32,
                )
            } else {
                let r5 = (c15 >> 10) & 0x1F;
                let g5 = (c15 >> 5) & 0x1F;
                let b5 = c15 & 0x1F;
                (
                    ((r5 << 3) | (r5 >> 2)) as i32,
                    ((g5 << 3) | (g5 >> 2)) as i32,
                    ((b5 << 3) | (b5 >> 2)) as i32,
                )
            };
            let src_chroma = r.max(g).max(b) - r.min(g).min(b);
            let mut best_idx = 0usize;
            let mut best_dist = i32::MAX;
            for i in 0..self.valid_color_count {
                let pr = self.palette_r[i] as i32;
                let pg = self.palette_g[i] as i32;
                let pb = self.palette_b[i] as i32;
                let dr = r - pr;
                let dg = g - pg;
                let db = b - pb;
                let mut dist = dr * dr * 3 + dg * dg * 4 + db * db * 3;
                if src_chroma <= 10 {
                    let pal_chroma = pr.max(pg).max(pb) - pr.min(pg).min(pb);
                    if pal_chroma > src_chroma + 3 {
                        let drg = (r - g) - (pr - pg);
                        let dgb = (g - b) - (pg - pb);
                        let dbr = (b - r) - (pb - pr);
                        dist += (drg * drg + dgb * dgb + dbr * dbr) * 5;
                    }
                }
                if dist < best_dist {
                    best_dist = dist;
                    best_idx = i;
                    if dist == 0 {
                        break;
                    }
                }
            }
            self.color_map[c15] = best_idx as u8;
        }
        self.initialized = true;
    }

    /// 量化单帧图像为 8-bit 调色板索引（可选 Sierra-2-4A 误差扩散抖动 + 帧间透明差分）。
    pub fn quantize_frame(&mut self, frame: &ImageBuf) -> Option<QuantizedGifFrame> {
        let w = frame.width() as usize;
        let h = frame.height() as usize;
        let bpp = frame.format().bytes_per_pixel();
        if w == 0 || h == 0 || (bpp != 3 && bpp != 4) {
            return None;
        }
        if !self.initialized {
            self.reset_histogram();
            self.accumulate_histogram(frame);
            self.finalize_palette_from_histogram();
        }

        let mut indices = vec![0u8; w * h];
        let use_diff = self.enable_frame_diff
            && self.reserve_transparent
            && self.prev_width == frame.width()
            && self.prev_height == frame.height()
            && self.prev_frame_bgr.len() == w * h * 3;

        let mut dirty_l = w;
        let mut dirty_t = h;
        let mut dirty_r = 0usize;
        let mut dirty_b = 0usize;

        // Sierra-2-4A 双行误差扩散缓冲 (R, G, B 固定点误差)
        let mut err_curr = vec![[0i32; 3]; w + 2];
        let mut err_next = vec![[0i32; 3]; w + 2];

        let mut next_prev_bgr = if self.enable_frame_diff && self.reserve_transparent {
            vec![0u8; w * h * 3]
        } else {
            Vec::new()
        };

        for y in 0..h {
            let row = frame.row(y as u32);
            err_next.fill([0i32; 3]);
            for x in 0..w {
                let px = &row[x * bpp..x * bpp + bpp];
                let b0 = px[0];
                let g0 = px[1];
                let r0 = px[2];

                if !next_prev_bgr.is_empty() {
                    let hidx = (y * w + x) * 3;
                    next_prev_bgr[hidx] = b0;
                    next_prev_bgr[hidx + 1] = g0;
                    next_prev_bgr[hidx + 2] = r0;
                }

                if self.reserve_transparent && bpp == 4 && px[3] < 128 {
                    indices[y * w + x] = 255;
                    continue;
                }

                if use_diff {
                    let hidx = (y * w + x) * 3;
                    let db = (b0 as i32 - self.prev_frame_bgr[hidx] as i32).abs();
                    let dg = (g0 as i32 - self.prev_frame_bgr[hidx + 1] as i32).abs();
                    let dr = (r0 as i32 - self.prev_frame_bgr[hidx + 2] as i32).abs();
                    if db <= 2 && dg <= 2 && dr <= 2 {
                        indices[y * w + x] = 255;
                        continue;
                    }
                }

                dirty_l = dirty_l.min(x);
                dirty_t = dirty_t.min(y);
                dirty_r = dirty_r.max(x + 1);
                dirty_b = dirty_b.max(y + 1);

                let (r, g, b) = if self.enable_dithering {
                    let e = err_curr[x + 1];
                    (
                        (r0 as i32 + e[0]).clamp(0, 255),
                        (g0 as i32 + e[1]).clamp(0, 255),
                        (b0 as i32 + e[2]).clamp(0, 255),
                    )
                } else {
                    (r0 as i32, g0 as i32, b0 as i32)
                };

                let c15 = (((r as usize) >> 3) << 10)
                    | (((g as usize) >> 3) << 5)
                    | ((b as usize) >> 3);
                let pal_idx = self.color_map[c15];
                indices[y * w + x] = pal_idx;

                if self.enable_dithering {
                    // Sierra-2-4A (分母 4): 右 +2/4, 左下 +1/4, 正下 +1/4，钳制防斑点过冲
                    let er = (r - self.palette_r[pal_idx as usize] as i32).clamp(-48, 48);
                    let eg = (g - self.palette_g[pal_idx as usize] as i32).clamp(-48, 48);
                    let eb = (b - self.palette_b[pal_idx as usize] as i32).clamp(-48, 48);

                    err_curr[x + 2][0] += er >> 1;
                    err_curr[x + 2][1] += eg >> 1;
                    err_curr[x + 2][2] += eb >> 1;

                    err_next[x][0] += er >> 2;
                    err_next[x][1] += eg >> 2;
                    err_next[x][2] += eb >> 2;

                    err_next[x + 1][0] += er >> 2;
                    err_next[x + 1][1] += eg >> 2;
                    err_next[x + 1][2] += eb >> 2;
                }
            }
            std::mem::swap(&mut err_curr, &mut err_next);
        }

        if !next_prev_bgr.is_empty() {
            self.prev_frame_bgr = next_prev_bgr;
            self.prev_width = frame.width();
            self.prev_height = frame.height();
        }

        if dirty_l >= dirty_r || dirty_t >= dirty_b {
            dirty_l = 0;
            dirty_t = 0;
            dirty_r = 1;
            dirty_b = 1;
        }

        Some(QuantizedGifFrame {
            width: frame.width(),
            height: frame.height(),
            indices,
            dirty_left: dirty_l as u32,
            dirty_top: dirty_t as u32,
            dirty_right: dirty_r as u32,
            dirty_bottom: dirty_b as u32,
        })
    }
}

/// 进程内轻量 GIF89a 编码器（支持多帧动画、循环次数控制、LZW 压缩，零外部依赖）。
pub struct LightweightGifEncoder {
    width: u16,
    height: u16,
    bytes: Vec<u8>,
    header_written: bool,
    transparent_index: Option<u8>,
    loop_count: i32,
}

impl LightweightGifEncoder {
    /// 创建 GIF89a 编码器（`loop_count`: `0` = 无限循环，`-1` = 仅播放一次，`> 0` = 重复 N 次）。
    pub fn new(width: u16, height: u16, loop_count: i32) -> Option<Self> {
        if width == 0 || height == 0 {
            return None;
        }
        Some(Self {
            width,
            height,
            bytes: Vec::with_capacity(4096),
            header_written: false,
            transparent_index: None,
            loop_count,
        })
    }

    fn write_header(&mut self, optimizer: &GifPaletteOptimizer) {
        if self.header_written {
            return;
        }
        self.transparent_index = optimizer.transparent_index();
        self.bytes.extend_from_slice(b"GIF89a");
        self.bytes.extend_from_slice(&self.width.to_le_bytes());
        self.bytes.extend_from_slice(&self.height.to_le_bytes());
        // Packed: GCT flag=1, ColorRes=7 (8bit), Sort=0, GCT Size=7 (256 colors) -> 0xF7
        self.bytes.push(0xF7);
        self.bytes.push(0x00); // Background Color Index
        self.bytes.push(0x00); // Pixel Aspect Ratio

        for i in 0..256 {
            self.bytes.push(optimizer.palette_r[i]);
            self.bytes.push(optimizer.palette_g[i]);
            self.bytes.push(optimizer.palette_b[i]);
        }

        // Netscape 2.0 Application Extension (控制循环次数)
        if self.loop_count >= 0 {
            self.bytes
                .extend_from_slice(&[0x21, 0xFF, 0x0B]);
            self.bytes.extend_from_slice(b"NETSCAPE2.0");
            let loops = (self.loop_count as u32).min(u16::MAX as u32) as u16;
            self.bytes.extend_from_slice(&[0x03, 0x01]);
            self.bytes.extend_from_slice(&loops.to_le_bytes());
            self.bytes.push(0x00);
        }
        self.header_written = true;
    }

    /// 写入一帧量化图像（`delay_cs` 为百分之一秒，如 `10` = 100ms）。
    pub fn add_quantized_frame(
        &mut self,
        optimizer: &GifPaletteOptimizer,
        frame: &QuantizedGifFrame,
        delay_cs: u16,
    ) -> bool {
        if frame.width != (self.width as u32)
            || frame.height != (self.height as u32)
            || frame.indices.len() != (self.width as usize) * (self.height as usize)
        {
            return false;
        }
        self.write_header(optimizer);

        // Graphic Control Extension
        let (packed_gce, trans_idx) = match self.transparent_index {
            Some(idx) => (0x05u8, idx), // Disposal = Do not dispose (1), Transparent Flag = 1
            None => (0x04u8, 0x00u8),
        };
        self.bytes
            .extend_from_slice(&[0x21, 0xF9, 0x04, packed_gce]);
        self.bytes.extend_from_slice(&delay_cs.to_le_bytes());
        self.bytes.push(trans_idx);
        self.bytes.push(0x00);

        // Image Descriptor
        self.bytes.push(0x2C);
        self.bytes.extend_from_slice(&0u16.to_le_bytes());
        self.bytes.extend_from_slice(&0u16.to_le_bytes());
        self.bytes.extend_from_slice(&self.width.to_le_bytes());
        self.bytes.extend_from_slice(&self.height.to_le_bytes());
        self.bytes.push(0x00); // No local color table, non-interlaced

        // LZW Minimum Code Size = 8
        let min_code_size = 8u8;
        self.bytes.push(min_code_size);
        let compressed = lzw_encode_gif(&frame.indices, min_code_size);
        for chunk in compressed.chunks(255) {
            self.bytes.push(chunk.len() as u8);
            self.bytes.extend_from_slice(chunk);
        }
        self.bytes.push(0x00); // Block terminator
        true
    }

    /// 完成封装并返回完整 GIF89a 字节流。
    pub fn finish(mut self) -> Vec<u8> {
        if self.header_written {
            self.bytes.push(0x3B); // GIF Trailer
        }
        self.bytes
    }
}

/// 标准 GIF LZW 变长码压缩器（支持 9..12-bit 自动位宽扩展与满表 CLEAR 重置）。
fn lzw_encode_gif(indices: &[u8], min_code_size: u8) -> Vec<u8> {
    let clear_code: u16 = 1u16 << min_code_size;
    let eoi_code: u16 = clear_code + 1;
    let mut code_size = min_code_size + 1;
    let mut next_code = eoi_code + 1;

    // 轻量哈希字典（12-bit 最多 4096 项，采用开放寻址表零堆碎片）
    const TABLE_CAP: usize = 8192;
    let mut keys = vec![u32::MAX; TABLE_CAP];
    let mut vals = vec![0u16; TABLE_CAP];

    let mut out = Vec::with_capacity(indices.len() / 2 + 16);
    let mut bit_buf: u32 = 0;
    let mut bit_count: u8 = 0;

    let mut emit = |code: u16, width: u8, out: &mut Vec<u8>| {
        bit_buf |= (code as u32) << bit_count;
        bit_count += width;
        while bit_count >= 8 {
            out.push((bit_buf & 0xFF) as u8);
            bit_buf >>= 8;
            bit_count -= 8;
        }
    };

    emit(clear_code, code_size, &mut out);
    if indices.is_empty() {
        emit(eoi_code, code_size, &mut out);
        if bit_count > 0 {
            out.push((bit_buf & 0xFF) as u8);
        }
        return out;
    }

    let mut prefix = indices[0] as u16;
    for &k in &indices[1..] {
        let key = ((prefix as u32) << 8) | (k as u32);
        let mut slot = ((key.wrapping_mul(2654435761u32)) as usize) & (TABLE_CAP - 1);
        let mut found = None;
        loop {
            let entry = keys[slot];
            if entry == key {
                found = Some(vals[slot]);
                break;
            }
            if entry == u32::MAX {
                break;
            }
            slot = (slot + 1) & (TABLE_CAP - 1);
        }

        if let Some(code) = found {
            prefix = code;
        } else {
            emit(prefix, code_size, &mut out);
            if next_code < 4096 {
                keys[slot] = key;
                vals[slot] = next_code;
                next_code += 1;
                if next_code > (1u16 << code_size) && code_size < 12 {
                    code_size += 1;
                }
            } else {
                emit(clear_code, code_size, &mut out);
                keys.fill(u32::MAX);
                code_size = min_code_size + 1;
                next_code = eoi_code + 1;
            }
            prefix = k as u16;
        }
    }

    emit(prefix, code_size, &mut out);
    emit(eoi_code, code_size, &mut out);
    if bit_count > 0 {
        out.push((bit_buf & 0xFF) as u8);
    }
    out
}

/// 便捷工具：将一组 BGRA/BGR `ImageBuf` 直接编码为标准 GIF89a 字节流。
pub fn encode_frames_to_gif89a(
    frames: &[ImageBuf],
    delay_cs: u16,
    loop_count: i32,
    enable_dithering: bool,
) -> Option<Vec<u8>> {
    let first = frames.first()?;
    let w = u16::try_from(first.width()).ok()?;
    let h = u16::try_from(first.height()).ok()?;
    let mut opt = GifPaletteOptimizer::new(false, enable_dithering, false);
    opt.reset_histogram();
    for f in frames {
        if f.width() != first.width() || f.height() != first.height() {
            return None;
        }
        opt.accumulate_histogram(f);
    }
    opt.finalize_palette_from_histogram();

    let mut enc = LightweightGifEncoder::new(w, h, loop_count)?;
    for f in frames {
        let q = opt.quantize_frame(f)?;
        if !enc.add_quantized_frame(&opt, &q, delay_cs) {
            return None;
        }
    }
    Some(enc.finish())
}

/// 将任意 `PixelFormat` 帧构造为 BGRA8 缓冲供光标叠加测试复用。
pub fn ensure_bgra_frame(width: u32, height: u32, bgra: [u8; 4]) -> Option<ImageBuf> {
    ImageBuf::filled_bgra(width, height, PixelFormat::Bgra8Straight, bgra)
}

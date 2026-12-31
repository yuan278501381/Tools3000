//! 2D 自由平移全景画布 `ScrollPanCanvas`（纯 Rust 零 OpenCV）。
//!
//! 完整纯 Rust 视觉配准与无缝合成管线：
//! 1. **粗匹配**：`fft_phase` 加窗 + 非加窗双路多峰 2D FFT 互功率谱相位相关 + 降采样活跃块 ZNCC 兜底；
//! 2. **精匹配**：高纹理 Patch 局部 ZNCC 精修 + 全重叠区内点率校验；
//! 3. **无缝合成**：四边双向自由扩容 + First-Write-Wins 覆盖掩膜 + Felzenszwalb-Huttenlocher
//!    精确欧氏距离变换 5px 交界窄带平滑羽化（零悬停脏帧污染）；
//! 4. **实时缩略胶片与金字塔缩放**：基于 `fast_image_resize` SIMD 加速（x64 AVX2/SSE + ARM64 NEON）；
//! 5. **有界撤销历史栈**：最多保留 8 步撤回且受内存预算封顶。
//!
//! Copyright (c) 2026 Yy1 (yuan278501381) & Tools3000 contributors. GPL-3.0 License.

use std::collections::VecDeque;

use fast_image_resize::images::Image as FirImage;
use fast_image_resize::{FilterType, PixelType, ResizeAlg, ResizeOptions, Resizer};
use serde::{Deserialize, Serialize};
use t3k_graphics::{ImageBuf, PixelFormat, RectI};

use crate::distance_transform::compute_seam_feather_weights;
use crate::fft_phase::{PhaseCorrelateOptions, phase_correlate_images};
use crate::scroll_1d::{compute_absdiff_stats, compute_frame_texture_std};
use crate::spill_store::{
    ScrollDiskSpillStore, ScrollSpillChunkHandle, decode_pan_snapshot_blob,
    encode_pan_snapshot_blob,
};
use crate::zncc_match::{find_primary_and_secondary_peaks, zncc_match_gray_u8};

pub const PAN_SEAM_FEATHER_PX: f32 = 5.0;
pub const PAN_SEAM_FEATHER_MAX_L1: i32 = 36;
pub const PAN_MAX_UNDO_STEPS: usize = 8;
pub const PAN_MAX_UNDO_BYTES: usize = 128 * 1024 * 1024;
pub const PAN_DEFAULT_BUDGET_BYTES: usize = 256 * 1024 * 1024;
pub const FILMSTRIP_MAX_WIDTH_PX: u32 = 420;

/// 2D 平移画布帧接入结果。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum PanAddResult {
    Updated,
    Unchanged,
    Lost,
    Limit,
    Relocated,
}

#[derive(Debug, Clone)]
enum PanUndoPayload {
    Resident {
        previous: ImageBuf,
        canvas: ImageBuf,
        valid_mask: Vec<u8>,
    },
    Spilled(ScrollSpillChunkHandle),
}

#[derive(Debug, Clone)]
struct PanUndoSnapshot {
    payload: PanUndoPayload,
    position: (i32, i32),
    last_view_rect: RectI,
    approx_bytes: usize,
}

/// 2D 全向 / 横向自由平移全景拼接画布。
pub struct ScrollPanCanvas {
    frame_size: (u32, u32),
    previous: Option<ImageBuf>,
    canvas: Option<ImageBuf>,
    valid_mask: Vec<u8>,
    position: (i32, i32),
    last_view_rect: RectI,
    last_add_new_pixels: usize,
    undo_stack: VecDeque<PanUndoSnapshot>,
    undo_bytes: usize,
    spill_store: ScrollDiskSpillStore,
}

impl Default for ScrollPanCanvas {
    fn default() -> Self {
        Self::new()
    }
}

impl ScrollPanCanvas {
    pub fn new() -> Self {
        Self {
            frame_size: (0, 0),
            previous: None,
            canvas: None,
            valid_mask: Vec::new(),
            position: (0, 0),
            last_view_rect: RectI::default(),
            last_add_new_pixels: 0,
            undo_stack: VecDeque::new(),
            undo_bytes: 0,
            spill_store: ScrollDiskSpillStore::new(),
        }
    }

    pub fn with_spill_base_dir(base_dir: &std::path::Path, threshold_bytes: usize) -> Self {
        Self {
            spill_store: ScrollDiskSpillStore::with_base_dir(base_dir, threshold_bytes),
            ..Self::new()
        }
    }

    pub fn spill_store(&self) -> &ScrollDiskSpillStore {
        &self.spill_store
    }

    pub const fn resident_undo_bytes(&self) -> usize {
        self.undo_bytes
    }

    pub fn image(&self) -> Option<&ImageBuf> {
        self.canvas.as_ref()
    }

    pub fn coverage_mask(&self) -> &[u8] {
        &self.valid_mask
    }

    pub const fn current_position(&self) -> (i32, i32) {
        self.position
    }

    pub const fn last_view_rect(&self) -> RectI {
        self.last_view_rect
    }

    pub const fn last_add_new_pixels(&self) -> usize {
        self.last_add_new_pixels
    }

    pub fn can_undo(&self) -> bool {
        !self.undo_stack.is_empty()
    }

    pub fn undo_depth(&self) -> usize {
        self.undo_stack.len()
    }

    /// 撤销最近一次成功的平移拼接增量（保留首帧）。
    pub fn undo_last(&mut self) -> bool {
        let Some(snap) = self.undo_stack.pop_back() else {
            return false;
        };
        let (previous, canvas, valid_mask) = match snap.payload {
            PanUndoPayload::Resident {
                previous,
                canvas,
                valid_mask,
            } => {
                self.undo_bytes = self.undo_bytes.saturating_sub(snap.approx_bytes);
                (previous, canvas, valid_mask)
            }
            PanUndoPayload::Spilled(handle) => {
                let restored = self
                    .spill_store
                    .restore_bytes(&handle)
                    .ok()
                    .and_then(|blob| decode_pan_snapshot_blob(&blob));
                self.spill_store.remove_chunk(&handle);
                let Some(decoded) = restored else {
                    return false;
                };
                decoded
            }
        };
        self.previous = Some(previous);
        self.canvas = Some(canvas);
        self.valid_mask = valid_mask;
        self.position = snap.position;
        self.last_view_rect = snap.last_view_rect;
        self.last_add_new_pixels = 0;
        true
    }

    /// 推入一帧新视口截图执行 2D（或横向锁定 `horizontal = true`）配准与 First-Write-Wins 无缝合成。
    pub fn add_frame(
        &mut self,
        frame: &ImageBuf,
        horizontal: bool,
        budget_bytes: usize,
    ) -> PanAddResult {
        self.last_add_new_pixels = 0;
        let bgr = to_tight_bgr8(frame);
        let fw = bgr.width();
        let fh = bgr.height();
        if fw < 24 || fh < 24 {
            return PanAddResult::Lost;
        }
        if (fw as usize).saturating_mul(fh as usize).saturating_mul(3) > budget_bytes {
            return PanAddResult::Limit;
        }

        // 首帧初始化
        let Some(prev) = self.previous.as_ref() else {
            self.frame_size = (fw, fh);
            self.previous = Some(bgr.clone());
            self.canvas = Some(bgr);
            self.valid_mask = vec![255u8; (fw as usize) * (fh as usize)];
            self.position = (0, 0);
            self.last_view_rect = RectI::from_xywh(0, 0, fw as i32, fh as i32);
            self.last_add_new_pixels = (fw as usize) * (fh as usize);
            return PanAddResult::Updated;
        };

        if (fw, fh) != self.frame_size {
            return PanAddResult::Lost;
        }
        if compute_absdiff_stats(prev, &bgr).is_static {
            return PanAddResult::Unchanged;
        }

        // 1. 粗匹配（2D FFT 相位相关）+ 精匹配（ZNCC + 内点率验证）
        let Some((dx, dy)) = estimate_pan_displacement(prev, &bgr, horizontal) else {
            return PanAddResult::Lost;
        };
        if dx == 0 && dy == 0 {
            return PanAddResult::Unchanged;
        }

        let new_origin = (self.position.0 + dx, self.position.1 + dy);
        let cur_canvas = self.canvas.as_ref().unwrap();
        let cur_w = cur_canvas.width() as i32;
        let cur_h = cur_canvas.height() as i32;

        let min_x = 0.min(new_origin.0);
        let min_y = 0.min(new_origin.1);
        let max_x = cur_w.max(new_origin.0 + fw as i32);
        let max_y = cur_h.max(new_origin.1 + fh as i32);
        let next_w = (max_x - min_x) as u32;
        let next_h = (max_y - min_y) as u32;

        if (next_w as usize)
            .saturating_mul(next_h as usize)
            .saturating_mul(3)
            > budget_bytes
        {
            return PanAddResult::Limit;
        }

        // First-Write-Wins 纯画布内回看快速路径：若目标视口已 100% 覆盖则不污染旧像素
        let shift_x = -min_x;
        let shift_y = -min_y;
        let expanded = next_w != cur_canvas.width() || next_h != cur_canvas.height();
        if !expanded {
            let mut all_covered = true;
            'check: for ry in 0..fh as usize {
                let cy = (new_origin.1 as usize) + ry;
                let row_off = cy * (cur_w as usize);
                for rx in 0..fw as usize {
                    if self.valid_mask[row_off + (new_origin.0 as usize) + rx] == 0 {
                        all_covered = false;
                        break 'check;
                    }
                }
            }
            if all_covered {
                self.position = new_origin;
                self.last_view_rect = RectI::from_xywh(new_origin.0, new_origin.1, fw as i32, fh as i32);
                self.previous = Some(bgr);
                return PanAddResult::Relocated;
            }
        }

        // 2. 记录撤回快照
        self.push_undo_snapshot();

        // 3. 四边双向扩容画布与掩膜
        if expanded {
            let Some(mut next_canvas) = ImageBuf::new_zeroed(next_w, next_h, PixelFormat::Bgr8) else {
                return PanAddResult::Limit;
            };
            let mut next_mask = vec![0u8; (next_w as usize) * (next_h as usize)];
            let old_canvas = self.canvas.as_ref().unwrap();
            let sx = shift_x as usize;
            let sy = shift_y as usize;
            let old_w = old_canvas.width() as usize;
            let old_h = old_canvas.height() as usize;

            for y in 0..old_h {
                let dst_row = next_canvas.row_mut((sy + y) as u32);
                dst_row[sx * 3..(sx + old_w) * 3].copy_from_slice(old_canvas.row(y as u32));
                let m_dst = (sy + y) * (next_w as usize) + sx;
                let m_src = y * old_w;
                next_mask[m_dst..m_dst + old_w]
                    .copy_from_slice(&self.valid_mask[m_src..m_src + old_w]);
            }
            self.canvas = Some(next_canvas);
            self.valid_mask = next_mask;
        }

        let dst_x = (new_origin.0 + shift_x) as usize;
        let dst_y = (new_origin.1 + shift_y) as usize;
        self.position = (dst_x as i32, dst_y as i32);
        self.last_view_rect = RectI::from_xywh(dst_x as i32, dst_y as i32, fw as i32, fh as i32);

        // 4. First-Write-Wins + Felzenszwalb-Huttenlocher 欧氏距离变换 5px 交界平滑羽化
        let canvas = self.canvas.as_mut().unwrap();
        let newly_covered = composite_first_write_wins_feathered(
            canvas,
            &mut self.valid_mask,
            dst_x,
            dst_y,
            &bgr,
        );
        self.last_add_new_pixels = newly_covered;
        self.previous = Some(bgr);
        PanAddResult::Updated
    }

    /// 导出实时全景胶片缩略图（`fast_image_resize` SIMD 高质量降采样）。
    pub fn build_filmstrip_thumbnail(&self, max_width: u32) -> Option<ImageBuf> {
        let canvas = self.canvas.as_ref()?;
        let cap_w = max_width.clamp(32, FILMSTRIP_MAX_WIDTH_PX);
        if canvas.width() <= cap_w {
            return Some(canvas.convert_to(PixelFormat::Bgra8Straight));
        }
        let scale = (cap_w as f64) / (canvas.width() as f64);
        let dst_h = ((canvas.height() as f64) * scale).round().max(1.0) as u32;
        resize_image_high_quality(
            &canvas.convert_to(PixelFormat::Bgra8Straight),
            cap_w,
            dst_h,
        )
    }

    fn push_undo_snapshot(&mut self) {
        let (Some(prev), Some(canvas)) = (self.previous.as_ref(), self.canvas.as_ref()) else {
            return;
        };
        let approx_bytes = prev.as_bytes().len() + canvas.as_bytes().len() + self.valid_mask.len();
        self.undo_bytes += approx_bytes;
        self.undo_stack.push_back(PanUndoSnapshot {
            payload: PanUndoPayload::Resident {
                previous: prev.clone(),
                canvas: canvas.clone(),
                valid_mask: self.valid_mask.clone(),
            },
            position: self.position,
            last_view_rect: self.last_view_rect,
            approx_bytes,
        });
        while self.undo_stack.len() > PAN_MAX_UNDO_STEPS
            || (self.undo_bytes > PAN_MAX_UNDO_BYTES && self.undo_stack.len() > 1)
        {
            if let Some(evicted) = self.undo_stack.pop_front() {
                match evicted.payload {
                    PanUndoPayload::Resident { .. } => {
                        self.undo_bytes = self.undo_bytes.saturating_sub(evicted.approx_bytes);
                    }
                    PanUndoPayload::Spilled(handle) => {
                        self.spill_store.remove_chunk(&handle);
                    }
                }
            }
        }
        // 当常驻撤销栈超过 32MB 阈值时，将最旧常驻快照溢写到磁盘临时目录
        if self.undo_bytes > self.spill_store.threshold_bytes() {
            for snap in &mut self.undo_stack {
                if self.undo_bytes <= self.spill_store.threshold_bytes() {
                    break;
                }
                if let PanUndoPayload::Resident {
                    previous,
                    canvas,
                    valid_mask,
                } = &snap.payload
                {
                    let blob = encode_pan_snapshot_blob(previous, canvas, valid_mask);
                    if let Ok(handle) = self.spill_store.spill_bytes(&blob) {
                        self.undo_bytes = self.undo_bytes.saturating_sub(snap.approx_bytes);
                        snap.payload = PanUndoPayload::Spilled(handle);
                    }
                }
            }
        }
    }
}

/// 基于 `fast_image_resize` 的 SIMD 加速高质量图像缩放（自动兼容 x64 与 ARM64 NEON）。
pub fn resize_image_high_quality(src: &ImageBuf, dst_w: u32, dst_h: u32) -> Option<ImageBuf> {
    if src.width() == 0 || src.height() == 0 || dst_w == 0 || dst_h == 0 {
        return None;
    }
    if src.width() == dst_w && src.height() == dst_h {
        return Some(src.to_tight());
    }

    let tight = src.to_tight();
    let pixel_type = match tight.format() {
        PixelFormat::Gray8 => PixelType::U8,
        PixelFormat::Bgr8 => PixelType::U8x3,
        PixelFormat::Bgra8Straight | PixelFormat::Bgra8Premul => PixelType::U8x4,
    };

    let src_img = FirImage::from_vec_u8(
        tight.width(),
        tight.height(),
        tight.as_bytes().to_vec(),
        pixel_type,
    )
    .ok()?;
    let mut dst_img = FirImage::new(dst_w, dst_h, pixel_type);
    let mut resizer = Resizer::new();
    let filter = if dst_w < tight.width() || dst_h < tight.height() {
        FilterType::Box
    } else {
        FilterType::CatmullRom
    };
    let options = ResizeOptions::new().resize_alg(ResizeAlg::Convolution(filter));
    resizer.resize(&src_img, &mut dst_img, Some(&options)).ok()?;

    let stride = (dst_w as usize) * tight.format().bytes_per_pixel();
    ImageBuf::from_vec(dst_w, dst_h, stride, tight.format(), dst_img.into_vec())
}

/// 粗匹配（多路 2D FFT 相位相关 + 去边缘核心区 FFT + 活跃块兜底）+ 精匹配（多块 ZNCC + 静态UI自屏蔽重叠验真）联合位移估计。
pub fn estimate_pan_displacement(
    prev: &ImageBuf,
    curr: &ImageBuf,
    horizontal: bool,
) -> Option<(i32, i32)> {
    let prev_bgr = to_tight_bgr8(prev);
    let curr_bgr = to_tight_bgr8(curr);
    let w = prev_bgr.width();
    let h = prev_bgr.height();
    if w < 24 || h < 24 || w != curr_bgr.width() || h != curr_bgr.height() {
        return None;
    }
    if compute_frame_texture_std(&prev_bgr) < 5.0 || compute_frame_texture_std(&curr_bgr) < 5.0 {
        return None;
    }

    let ga = prev_bgr.convert_to(PixelFormat::Gray8).to_tight();
    let gb = curr_bgr.convert_to(PixelFormat::Gray8).to_tight();

    // 降采样至最长边 <= 512 做高速多路 2D FFT 相位相关
    let max_side = w.max(h);
    let (small_prev, small_curr, sx, sy) = if max_side > 512 {
        let scale = 512.0 / (max_side as f64);
        let sw = ((w as f64) * scale).round().max(32.0) as u32;
        let sh = ((h as f64) * scale).round().max(32.0) as u32;
        let gp = resize_image_high_quality(&ga, sw, sh)?;
        let gc = resize_image_high_quality(&gb, sw, sh)?;
        (gp, gc, (w as f64) / (sw as f64), (h as f64) / (sh as f64))
    } else {
        (ga.clone(), gb.clone(), 1.0, 1.0)
    };

    let mut candidates: Vec<(i32, i32)> = Vec::new();
    let mut push_cand = |dx: i32, dy: i32| {
        let dy = if horizontal { 0 } else { dy };
        if (dx != 0 || dy != 0)
            && dx.abs() < (w as i32) - 16
            && dy.abs() < (h as i32) - 16
            && !candidates.iter().any(|&(cx, cy)| (cx - dx).abs() <= 2 && (cy - dy).abs() <= 2)
        {
            candidates.push((dx, dy));
        }
    };

    // 1a. 全幅 Hann 加窗 + 非加窗双路多峰 CPS
    for apply_hann in [true, false] {
        let peaks = phase_correlate_images(
            &small_prev,
            &small_curr,
            PhaseCorrelateOptions {
                apply_hann_window: apply_hann,
                suppress_zero_radius: 2,
                max_peaks: 5,
                min_response: 0.015,
            },
        );
        for pk in peaks {
            let dx = ((pk.dx as f64) * sx).round() as i32;
            let dy = ((pk.dy as f64) * sy).round() as i32;
            push_cand(dx, dy);
        }
    }

    // 1b. 剥离顶部吸顶栏与四边固定 Chrome 的核心区加窗 FFT（防止强对比固定黑条主导频谱）
    if small_prev.width() >= 96 && small_prev.height() >= 96 {
        let crop_x0 = (small_prev.width() / 10).min(24);
        let crop_y0 = (small_prev.height() / 6).min(48);
        let crop_x1 = small_prev.width().saturating_sub(crop_x0);
        let crop_y1 = small_prev.height().saturating_sub((small_prev.height() / 10).min(24));
        if crop_x1 > crop_x0 + 40 && crop_y1 > crop_y0 + 40 {
            let cw = crop_x1 - crop_x0;
            let ch = crop_y1 - crop_y0;
            if let (Some(core_a), Some(core_b)) = (
                crop_gray_u8(&small_prev, crop_x0, crop_y0, cw, ch),
                crop_gray_u8(&small_curr, crop_x0, crop_y0, cw, ch),
            ) {
                let peaks = phase_correlate_images(
                    &core_a,
                    &core_b,
                    PhaseCorrelateOptions {
                        apply_hann_window: true,
                        suppress_zero_radius: 2,
                        max_peaks: 5,
                        min_response: 0.015,
                    },
                );
                for pk in peaks {
                    let dx = ((pk.dx as f64) * sx).round() as i32;
                    let dy = ((pk.dy as f64) * sy).round() as i32;
                    push_cand(dx, dy);
                }
            }
        }
    }

    // 1c. 降采样活跃变化块 ZNCC 兜底粗搜（破除静态吸顶栏/侧栏 (0,0) 吸引盆）
    if let Some((adx, ady)) = coarse_active_block_zncc(&small_prev, &small_curr, sx, sy, horizontal) {
        push_cand(adx, ady);
    }

    if candidates.is_empty() {
        return None;
    }

    // 2. 精匹配：多块 ZNCC 精修 + 3 通道静态层自屏蔽重叠验真
    let radius = ((sx.max(sy) * 2.5).ceil() as i32).clamp(3, 12);
    let mut best: Option<((i32, i32), f64)> = None;
    for (cdx, cdy) in candidates {
        let mut eval_deltas = Vec::with_capacity(2);
        if let Some(refined) = refine_candidate_with_zncc(&ga, &gb, cdx, cdy, radius, horizontal) {
            eval_deltas.push(refined);
        }
        if !eval_deltas.contains(&(cdx, cdy)) {
            eval_deltas.push((cdx, cdy));
        }
        for (edx, edy) in eval_deltas {
            if edx == 0 && edy == 0 {
                continue;
            }
            if let Some(score) = verify_pan_overlap_score(&prev_bgr, &curr_bgr, edx, edy, horizontal)
                && best.is_none_or(|(_, bs)| score > bs)
            {
                best = Some(((edx, edy), score));
            }
        }
    }
    best.map(|(d, _)| d)
}

fn crop_gray_u8(src: &ImageBuf, x0: u32, y0: u32, w: u32, h: u32) -> Option<ImageBuf> {
    let mut out = ImageBuf::new_zeroed(w, h, PixelFormat::Gray8)?;
    for y in 0..h {
        let s = src.row(y0 + y);
        out.row_mut(y)
            .copy_from_slice(&s[(x0 as usize)..((x0 + w) as usize)]);
    }
    Some(out)
}

fn coarse_active_block_zncc(
    small_a: &ImageBuf,
    small_b: &ImageBuf,
    sx: f64,
    sy: f64,
    horizontal: bool,
) -> Option<(i32, i32)> {
    let sw = small_a.width();
    let sh = small_a.height();
    let tiny_scale = (200.0 / (sw.max(sh) as f64)).min(1.0);
    let tw = ((sw as f64) * tiny_scale).round().max(32.0) as u32;
    let th = ((sh as f64) * tiny_scale).round().max(24.0) as u32;
    let ta = resize_image_high_quality(small_a, tw, th)?;
    let tb = resize_image_high_quality(small_b, tw, th)?;

    let tpl_w = (tw / 3).clamp(16, 56);
    let tpl_h = (th / 3).clamp(14, 44);
    if tw <= tpl_w + 8 || th <= tpl_h + 8 {
        return None;
    }

    // 避开顶部 18% 吸顶栏区域选取帧间动态变化最显著的模板块
    let y_start = (th / 5).min(th - tpl_h - 4);
    let mut best_bx = (tw - tpl_w) / 2;
    let mut best_by = y_start;
    let mut best_energy = -1.0_f64;

    let step_x = ((tw - tpl_w) / 4).max(4);
    let step_y = ((th - y_start - tpl_h) / 3).max(4);
    let mut cy = y_start;
    while cy + tpl_h <= th - 2 {
        let mut cx = 4u32;
        while cx + tpl_w <= tw - 4 {
            let mut diff_sum = 0u64;
            let mut var_sum = 0i64;
            let mut mean_acc = 0i64;
            let cnt = (tpl_w * tpl_h) as i64;
            for py in 0..tpl_h {
                let ra = ta.row(cy + py);
                let rb = tb.row(cy + py);
                for px in 0..tpl_w {
                    let va = i64::from(ra[(cx + px) as usize]);
                    let vb = i64::from(rb[(cx + px) as usize]);
                    diff_sum += (va - vb).unsigned_abs();
                    mean_acc += vb;
                }
            }
            let mean_b = mean_acc / cnt.max(1);
            for py in 0..tpl_h {
                let rb = tb.row(cy + py);
                for px in 0..tpl_w {
                    let vb = i64::from(rb[(cx + px) as usize]);
                    var_sum += (vb - mean_b).abs();
                }
            }
            let score = (diff_sum as f64) * (var_sum as f64).sqrt();
            if score > best_energy {
                best_energy = score;
                best_bx = cx;
                best_by = cy;
            }
            cx += step_x;
        }
        cy += step_y;
    }
    if best_energy <= 0.0 {
        return None;
    }

    let mut tpl = Vec::with_capacity((tpl_w * tpl_h) as usize);
    for py in best_by..(best_by + tpl_h) {
        tpl.extend_from_slice(&tb.row(py)[best_bx as usize..(best_bx + tpl_w) as usize]);
    }
    let search_y0 = if horizontal { best_by } else { 0 };
    let search_h = if horizontal { tpl_h } else { th };
    let mut search = Vec::with_capacity((tw * search_h) as usize);
    for py in search_y0..(search_y0 + search_h) {
        search.extend_from_slice(&ta.row(py)[..tw as usize]);
    }
    let map = zncc_match_gray_u8(&search, tw as usize, search_h as usize, &tpl, tpl_w as usize, tpl_h as usize)?;
    let pk = find_primary_and_secondary_peaks(&map, 2, 2)?;
    if pk.peak < 0.72 {
        return None;
    }
    let tsx = sx * (sw as f64) / (tw as f64);
    let tsy = sy * (sh as f64) / (th as f64);
    let dx = (((pk.best_x as i32) - (best_bx as i32)) as f64 * tsx).round() as i32;
    let dy = if horizontal {
        0
    } else {
        ((((search_y0 as i32) + (pk.best_y as i32) - (best_by as i32)) as f64) * tsy).round() as i32
    };
    Some((dx, dy))
}

fn refine_candidate_with_zncc(
    ga: &ImageBuf,
    gb: &ImageBuf,
    cdx: i32,
    cdy: i32,
    radius: i32,
    horizontal: bool,
) -> Option<(i32, i32)> {
    let w = ga.width() as i32;
    let h = ga.height() as i32;
    let ov_x0 = 0.max(-cdx);
    let ov_y0 = 0.max(-cdy);
    let ov_x1 = w.min(w - cdx);
    let ov_y1 = h.min(h - cdy);
    let ov_w = ov_x1 - ov_x0;
    let ov_h = ov_y1 - ov_y0;
    if ov_w < 20 || ov_h < 20 {
        return None;
    }

    // 优先在避开顶部边缘吸顶区的多点候选 Patch 中挑选真实动态变化且具高纹理的 Patch 执行 ZNCC
    let tpl_w = ((ov_w * 2) / 5).clamp(16, 72);
    let tpl_h = ((ov_h * 2) / 5).clamp(16, 72);
    let cx = ov_x0 + (ov_w - tpl_w) / 2;
    let cy_mid = ov_y0 + (ov_h - tpl_h) / 2;
    let cy_low = ov_y0 + ((ov_h - tpl_h) * 3 / 4).max(0);
    let anchors = [
        (cx, cy_low),
        (cx, cy_mid),
        (ov_x0 + (ov_w - tpl_w) / 4, cy_low),
        (ov_x0 + ((ov_w - tpl_w) * 3 / 4).max(0), cy_low),
    ];

    let ry = if horizontal { 0 } else { radius };
    let mut votes: Vec<(i32, i32, f64)> = Vec::new();
    for &(bx, by) in &anchors {
        if bx + tpl_w > ov_x1 || by + tpl_h > ov_y1 {
            continue;
        }
        // 跳过同屏完全静止（疑似固定吸顶/侧栏）的 Patch
        if cdx != 0 || cdy != 0 {
            let mut static_diff = 0u64;
            let mut cnt = 0u64;
            for py in (0..tpl_h).step_by(3) {
                let ra = ga.row((by + py) as u32);
                let rb = gb.row((by + py) as u32);
                for px in (0..tpl_w).step_by(3) {
                    static_diff += (i32::from(ra[(bx + px) as usize]) - i32::from(rb[(bx + px) as usize])).unsigned_abs() as u64;
                    cnt += 1;
                }
            }
            if cnt > 0 && (static_diff as f64) / (cnt as f64) < 2.0 {
                continue;
            }
        }

        let ax_min = (bx + cdx - radius).clamp(0, w - tpl_w);
        let ay_min = (by + cdy - ry).clamp(0, h - tpl_h);
        let ax_max = (bx + cdx + radius + tpl_w).clamp(ax_min + tpl_w, w);
        let ay_max = (by + cdy + ry + tpl_h).clamp(ay_min + tpl_h, h);
        let sw = (ax_max - ax_min) as usize;
        let sh = (ay_max - ay_min) as usize;

        let mut search = Vec::with_capacity(sw * sh);
        for y in ay_min..ay_max {
            search.extend_from_slice(&ga.row(y as u32)[ax_min as usize..ax_max as usize]);
        }
        let mut tpl = Vec::with_capacity((tpl_w * tpl_h) as usize);
        for y in by..(by + tpl_h) {
            tpl.extend_from_slice(&gb.row(y as u32)[bx as usize..(bx + tpl_w) as usize]);
        }

        let Some(map) = zncc_match_gray_u8(&search, sw, sh, &tpl, tpl_w as usize, tpl_h as usize) else {
            continue;
        };
        let Some(pk) = find_primary_and_secondary_peaks(&map, 2, 2) else {
            continue;
        };
        if pk.peak < 0.65 {
            continue;
        }
        let exact_dx = ax_min + (pk.best_x as i32) - bx;
        let exact_dy = if horizontal {
            0
        } else {
            ay_min + (pk.best_y as i32) - by
        };
        votes.push((exact_dx, exact_dy, f64::from(pk.peak)));
    }

    votes
        .into_iter()
        .max_by(|a, b| a.2.partial_cmp(&b.2).unwrap_or(std::cmp::Ordering::Equal))
        .map(|(dx, dy, _)| (dx, dy))
}

/// 3 通道 `Bgr8` 重叠一致性验真 + Static-Layer Self-Masking（严格对照 `ScrollPanCanvas.h::verifyOverlap`）。
fn verify_pan_overlap_score(
    pa_bgr: &ImageBuf,
    pb_bgr: &ImageBuf,
    dx: i32,
    dy: i32,
    horizontal: bool,
) -> Option<f64> {
    let w = pa_bgr.width() as i32;
    let h = pa_bgr.height() as i32;
    let bx0 = 0.max(-dx);
    let by0 = 0.max(-dy);
    let bx1 = w.min(w - dx);
    let by1 = h.min(h - dy);
    let ov_w = bx1 - bx0;
    let ov_h = by1 - by0;
    let min_overlap_ok = if horizontal {
        ov_w >= (w / 6).max(20) && ov_h >= (h / 2).max(16)
    } else {
        (i64::from(ov_w) * i64::from(ov_h)) >= (i64::from(w) * i64::from(h) / 6).max(20 * 20)
            && ov_w >= 16
            && ov_h >= 16
    };
    if !min_overlap_ok {
        return None;
    }

    // 略微收缩边缘避开外框/滚动条微变
    let mx = if ov_w >= 160 { (ov_w / 50).min(6) } else { 0 };
    let my = if ov_h >= 160 { (ov_h / 50).min(6) } else { 0 };
    let ex0 = bx0 + mx;
    let ey0 = by0 + my;
    let ex1 = (bx1 - mx).max(ex0 + 12).min(bx1);
    let ey1 = (by1 - my).max(ey0 + 12).min(by1);
    let eval_w = ex1 - ex0;
    let eval_h = ey1 - ey0;
    if eval_w < 12 || eval_h < 12 {
        return None;
    }

    // 32-bin 通道直方图估计评估区主导背景色（绝不被文字/图片/黑条拉偏）
    let mut hist0 = [0u32; 32];
    let mut hist1 = [0u32; 32];
    let mut hist2 = [0u32; 32];
    let mut sum0 = 0u64;
    let mut sum1 = 0u64;
    let mut sum2 = 0u64;
    let mut bg_samples = 0u64;
    let bg_step = (eval_w.min(eval_h) / 64).max(2) as usize;
    let mut y = ey0 as usize;
    while y < ey1 as usize {
        let pb = pb_bgr.row(y as u32);
        let mut x = ex0 as usize;
        while x < ex1 as usize {
            let off = x * 3;
            let c0 = pb[off];
            let c1 = pb[off + 1];
            let c2 = pb[off + 2];
            hist0[(c0 >> 3) as usize] += 1;
            hist1[(c1 >> 3) as usize] += 1;
            hist2[(c2 >> 3) as usize] += 1;
            sum0 += u64::from(c0);
            sum1 += u64::from(c1);
            sum2 += u64::from(c2);
            bg_samples += 1;
            x += bg_step;
        }
        y += bg_step;
    }
    let mode_bin_center = |hist: &[u32; 32]| -> (i32, u32) {
        let mut best_bin = 0usize;
        let mut peak = 0u32;
        for (i, &c) in hist.iter().enumerate() {
            if c > peak {
                peak = c;
                best_bin = i;
            }
        }
        ((best_bin as i32) * 8 + 4, peak)
    };
    let (dom_bg0, peak0) = mode_bin_center(&hist0);
    let (dom_bg1, peak1) = mode_bin_center(&hist1);
    let (dom_bg2, peak2) = mode_bin_center(&hist2);
    let min_peak = peak0.min(peak1).min(peak2);
    let has_dominant_bg =
        bg_samples > 0 && ((min_peak as f64) / (bg_samples as f64)) >= 0.22;

    let bg0 = if has_dominant_bg { dom_bg0 } else { (sum0 / bg_samples.max(1)) as i32 };
    let bg1 = if has_dominant_bg { dom_bg1 } else { (sum1 / bg_samples.max(1)) as i32 };
    let bg2 = if has_dominant_bg { dom_bg2 } else { (sum2 / bg_samples.max(1)) as i32 };

    const PIXEL_INLIER_THRESH_SUM: i32 = 42;
    const STRONG_FG_STRICT_THRESH_SUM: i32 = 36;
    const MOVING_INLIER_THRESH_SUM: i32 = 54;
    const FG_DIFF_THRESH_SUM: i32 = 42;
    const STRONG_FG_DIFF_THRESH_SUM: i32 = 78;
    const STATIC_UI_SAME_POS_MAX_SUM: i32 = 18;
    const STATIC_NON_BG_MIN_L1: i32 = 18;
    const MOVING_SAME_POS_MIN_SUM: i32 = 24;

    let step = if i64::from(eval_w) * i64::from(eval_h) > 260_000 { 2usize } else { 1usize };
    let non_zero_delta = dx != 0 || dy != 0;
    let mut raw_total_px = 0u64;
    let mut static_ui_masked_px = 0u64;
    let mut total_px = 0u64;
    let mut inlier_px = 0u64;
    let mut inlier_l1_sum = 0u64;
    let mut fg_px = 0u64;
    let mut fg_inlier_px = 0u64;
    let mut strong_fg_px = 0u64;
    let mut strong_fg_inlier_px = 0u64;
    let mut strong_fg_strict_inlier_px = 0u64;
    let mut strong_fg_a_px = 0u64;
    let mut strong_fg_a_inlier_px = 0u64;
    let mut strong_fg_b_px = 0u64;
    let mut strong_fg_b_inlier_px = 0u64;
    let mut moving_px = 0u64;
    let mut moving_inlier_px = 0u64;

    #[inline]
    fn dist3(p: &[u8], off: usize, r0: i32, r1: i32, r2: i32) -> i32 {
        (i32::from(p[off]) - r0).abs()
            + (i32::from(p[off + 1]) - r1).abs()
            + (i32::from(p[off + 2]) - r2).abs()
    }

    let mut by = ey0 as usize;
    while by < ey1 as usize {
        let ay = (by as i32 + dy) as u32;
        let ra = pa_bgr.row(ay);
        let rb = pb_bgr.row(by as u32);
        let r_sa = pa_bgr.row(by as u32);
        let r_sb_at_a = pb_bgr.row(ay);
        let mut bx = ex0 as usize;
        while bx < ex1 as usize {
            let ax_off = ((bx as i32 + dx) as usize) * 3;
            let bx_off = bx * 3;
            raw_total_px += 1;

            let diff_sum = (i32::from(ra[ax_off]) - i32::from(rb[bx_off])).abs()
                + (i32::from(ra[ax_off + 1]) - i32::from(rb[bx_off + 1])).abs()
                + (i32::from(ra[ax_off + 2]) - i32::from(rb[bx_off + 2])).abs();
            let is_inlier = diff_sum <= PIXEL_INLIER_THRESH_SUM;

            let same_pos_diff_b = (i32::from(r_sa[bx_off]) - i32::from(rb[bx_off])).abs()
                + (i32::from(r_sa[bx_off + 1]) - i32::from(rb[bx_off + 1])).abs()
                + (i32::from(r_sa[bx_off + 2]) - i32::from(rb[bx_off + 2])).abs();
            let same_pos_diff_a = if non_zero_delta {
                (i32::from(ra[ax_off]) - i32::from(r_sb_at_a[ax_off])).abs()
                    + (i32::from(ra[ax_off + 1]) - i32::from(r_sb_at_a[ax_off + 1])).abs()
                    + (i32::from(ra[ax_off + 2]) - i32::from(r_sb_at_a[ax_off + 2])).abs()
            } else {
                same_pos_diff_b
            };

            let dom_dist_b = dist3(rb, bx_off, dom_bg0, dom_bg1, dom_bg2);
            let dom_dist_a = dist3(ra, ax_off, dom_bg0, dom_bg1, dom_bg2);
            let static_overlay_b = same_pos_diff_b <= STATIC_UI_SAME_POS_MAX_SUM
                && (!has_dominant_bg
                    || (dom_dist_b >= STATIC_NON_BG_MIN_L1
                        && dist3(r_sa, bx_off, dom_bg0, dom_bg1, dom_bg2) >= STATIC_NON_BG_MIN_L1));
            let static_overlay_a = non_zero_delta
                && same_pos_diff_a <= STATIC_UI_SAME_POS_MAX_SUM
                && (!has_dominant_bg
                    || (dom_dist_a >= STATIC_NON_BG_MIN_L1
                        && dist3(r_sb_at_a, ax_off, dom_bg0, dom_bg1, dom_bg2)
                            >= STATIC_NON_BG_MIN_L1));

            // Static-Layer Self-Masking：跳过同屏静止且偏离主导背景色的固定 UI / 吸顶栏 / 侧栏 / 水印像素
            if non_zero_delta && !is_inlier && (static_overlay_b || static_overlay_a) {
                static_ui_masked_px += 1;
                bx += step;
                continue;
            }

            let fg_dist_b = dist3(rb, bx_off, bg0, bg1, bg2);
            let fg_dist_a = dist3(ra, ax_off, bg0, bg1, bg2);
            let is_fg = fg_dist_b >= FG_DIFF_THRESH_SUM || fg_dist_a >= FG_DIFF_THRESH_SUM;
            let is_strong_fg_a = fg_dist_a >= STRONG_FG_DIFF_THRESH_SUM;
            let is_strong_fg_b = fg_dist_b >= STRONG_FG_DIFF_THRESH_SUM;
            let is_strong_fg = is_strong_fg_a || is_strong_fg_b;

            let either_non_bg = !has_dominant_bg || dom_dist_b >= 24 || dom_dist_a >= 24;
            if non_zero_delta && same_pos_diff_b >= MOVING_SAME_POS_MIN_SUM && either_non_bg {
                moving_px += 1;
                if diff_sum <= MOVING_INLIER_THRESH_SUM {
                    moving_inlier_px += 1;
                }
            }

            total_px += 1;
            if is_inlier {
                inlier_px += 1;
                inlier_l1_sum += diff_sum as u64;
            }
            if is_fg {
                fg_px += 1;
                if is_inlier {
                    fg_inlier_px += 1;
                }
            }
            if is_strong_fg {
                strong_fg_px += 1;
                if diff_sum <= MOVING_INLIER_THRESH_SUM {
                    strong_fg_inlier_px += 1;
                }
                if diff_sum <= STRONG_FG_STRICT_THRESH_SUM {
                    strong_fg_strict_inlier_px += 1;
                }
            }
            if is_strong_fg_a {
                strong_fg_a_px += 1;
                if diff_sum <= STRONG_FG_STRICT_THRESH_SUM {
                    strong_fg_a_inlier_px += 1;
                }
            }
            if is_strong_fg_b {
                strong_fg_b_px += 1;
                if diff_sum <= STRONG_FG_STRICT_THRESH_SUM {
                    strong_fg_b_inlier_px += 1;
                }
            }

            bx += step;
        }
        by += step;
    }

    if raw_total_px == 0 || total_px < 32 || inlier_px == 0 {
        return None;
    }
    if (static_ui_masked_px as f64) > (raw_total_px as f64) * 0.62 {
        return None;
    }

    let inlier_ratio = (inlier_px as f64) / (total_px as f64);
    let mean_inlier_l1 = (inlier_l1_sum as f64) / ((inlier_px * 3) as f64);
    let fg_inlier_ratio = if fg_px >= 48 {
        (fg_inlier_px as f64) / (fg_px as f64)
    } else {
        inlier_ratio
    };
    let strong_fg_inlier_ratio = if strong_fg_px >= 48 {
        (strong_fg_inlier_px as f64) / (strong_fg_px as f64)
    } else {
        fg_inlier_ratio
    };
    let strong_fg_strict_ratio = if strong_fg_px >= 48 {
        (strong_fg_strict_inlier_px as f64) / (strong_fg_px as f64)
    } else {
        strong_fg_inlier_ratio
    };
    let strong_fg_a_ratio = if strong_fg_a_px >= 32 {
        (strong_fg_a_inlier_px as f64) / (strong_fg_a_px as f64)
    } else {
        0.0
    };
    let strong_fg_b_ratio = if strong_fg_b_px >= 32 {
        (strong_fg_b_inlier_px as f64) / (strong_fg_b_px as f64)
    } else {
        0.0
    };
    let moving_match_ratio = if moving_px >= 48 {
        (moving_inlier_px as f64) / (moving_px as f64)
    } else {
        0.0
    };
    let static_masked_ratio = (static_ui_masked_px as f64) / (raw_total_px as f64);

    let is_local_transient_popup_occlusion = inlier_ratio >= 0.76
        && mean_inlier_l1 <= 2.5
        && strong_fg_a_px >= 32
        && strong_fg_b_px >= 32
        && strong_fg_a_ratio.max(strong_fg_b_ratio) >= 0.78;

    // 高对比度前景硬门禁：一票否决「仅网格线对齐但文字错位」的周期错拼
    if non_zero_delta && strong_fg_px >= 48 && !is_local_transient_popup_occlusion {
        let min_strong_fg = if static_masked_ratio < 0.02 { 0.64 } else { 0.50 };
        if strong_fg_inlier_ratio < min_strong_fg {
            return None;
        }
        if static_masked_ratio < 0.02 && strong_fg_strict_ratio < 0.56 {
            return None;
        }
    }

    let pass_classic = inlier_ratio >= 0.78
        && (fg_px < 48 || fg_inlier_ratio >= 0.60 || is_local_transient_popup_occlusion)
        && mean_inlier_l1 <= 12.0;
    let pass_moving_safe = non_zero_delta
        && moving_px >= 64
        && moving_match_ratio >= 0.70
        && inlier_ratio >= 0.78
        && mean_inlier_l1 <= 12.0;

    if !pass_classic && !pass_moving_safe {
        return None;
    }

    let effective_strong_fg = if is_local_transient_popup_occlusion {
        strong_fg_inlier_ratio.max(strong_fg_a_ratio.max(strong_fg_b_ratio))
    } else {
        strong_fg_inlier_ratio
    };
    let effective_fg = if is_local_transient_popup_occlusion {
        fg_inlier_ratio.max(strong_fg_a_ratio.max(strong_fg_b_ratio))
    } else {
        fg_inlier_ratio
    };
    let score = if non_zero_delta && moving_px >= 64 {
        moving_match_ratio * 0.36
            + effective_strong_fg * 0.32
            + inlier_ratio * 0.16
            + effective_fg * 0.08
            + (1.0 - mean_inlier_l1 / 12.0).max(0.0) * 0.08
    } else {
        inlier_ratio * 0.35
            + effective_strong_fg * 0.35
            + effective_fg * 0.20
            + (1.0 - mean_inlier_l1 / 12.0).max(0.0) * 0.10
    };
    Some(score)
}

/// First-Write-Wins + 精确 2D 欧氏距离变换 5px 交界窄带平滑羽化。
fn composite_first_write_wins_feathered(
    canvas: &mut ImageBuf,
    valid_mask: &mut [u8],
    dst_x: usize,
    dst_y: usize,
    src_bgr: &ImageBuf,
) -> usize {
    let cw = canvas.width() as usize;
    let pw = src_bgr.width() as usize;
    let ph = src_bgr.height() as usize;

    // 抽出目标局部掩膜片并统计新旧覆盖情况
    let mut patch_mask = vec![0u8; pw * ph];
    let mut covered_before = 0usize;
    for ry in 0..ph {
        let m_off = (dst_y + ry) * cw + dst_x;
        let row_slice = &valid_mask[m_off..m_off + pw];
        patch_mask[ry * pw..(ry + 1) * pw].copy_from_slice(row_slice);
        covered_before += row_slice.iter().filter(|&&m| m != 0).count();
    }
    let total_px = pw * ph;
    let new_px = total_px.saturating_sub(covered_before);
    if new_px == 0 {
        return 0;
    }

    // 1. 已覆盖区距新边界 1..=5px 窄带做防污染柔和羽化（基于精确 Felzenszwalb 欧氏距离变换）
    if covered_before > 0 {
        let weights = compute_seam_feather_weights(&patch_mask, pw, ph, PAN_SEAM_FEATHER_PX);
        for ry in 0..ph {
            let drow = canvas.row_mut((dst_y + ry) as u32);
            let srow = src_bgr.row(ry as u32);
            let w_off = ry * pw;
            for rx in 0..pw {
                let w_new = weights[w_off + rx];
                if w_new <= 0.0 {
                    continue;
                }
                let doff = (dst_x + rx) * 3;
                let soff = rx * 3;
                let l1 = (i32::from(drow[doff]) - i32::from(srow[soff])).abs()
                    + (i32::from(drow[doff + 1]) - i32::from(srow[soff + 1])).abs()
                    + (i32::from(drow[doff + 2]) - i32::from(srow[soff + 2])).abs();
                if l1 == 0 || l1 > PAN_SEAM_FEATHER_MAX_L1 {
                    continue;
                }
                let w_old = 1.0 - w_new;
                for c in 0..3 {
                    let v = f32::from(drow[doff + c]) * w_old + f32::from(srow[soff + c]) * w_new;
                    drow[doff + c] = v.round().clamp(0.0, 255.0) as u8;
                }
            }
        }
    }

    // 2. 严格 First-Write-Wins：仅将新像素写入未覆盖区 (mask == 0)
    for ry in 0..ph {
        let drow = canvas.row_mut((dst_y + ry) as u32);
        let srow = src_bgr.row(ry as u32);
        let m_off = (dst_y + ry) * cw + dst_x;
        for rx in 0..pw {
            if valid_mask[m_off + rx] == 0 {
                let doff = (dst_x + rx) * 3;
                let soff = rx * 3;
                drow[doff..doff + 3].copy_from_slice(&srow[soff..soff + 3]);
                valid_mask[m_off + rx] = 255;
            }
        }
    }
    new_px
}

fn to_tight_bgr8(img: &ImageBuf) -> ImageBuf {
    if img.format() == PixelFormat::Bgr8 {
        img.to_tight()
    } else {
        img.convert_to(PixelFormat::Bgr8).to_tight()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn build_2d_world(w: u32, h: u32) -> ImageBuf {
        let mut world = ImageBuf::new_zeroed(w, h, PixelFormat::Bgr8).unwrap();
        for y in 0..h {
            let row = world.row_mut(y);
            for x in 0..w {
                let hash = (x.wrapping_mul(73856093) ^ y.wrapping_mul(19349663)) >> 24;
                let grid = if x % 29 < 2 || y % 31 < 2 { 50 } else { 0 };
                let wave = (((x as f32) * 0.08).sin() * 45.0 + ((y as f32) * 0.11).cos() * 45.0) as i32;
                let off = (x as usize) * 3;
                row[off] = ((70 + (hash as i32) / 2 + grid + wave).clamp(0, 255)) as u8;
                row[off + 1] = ((90 + ((hash as i32) * 3 / 4) - grid + wave / 2).clamp(0, 255)) as u8;
                row[off + 2] = ((60 + (hash as i32) / 3 + grid * 2).clamp(0, 255)) as u8;
            }
        }
        world
    }

    fn crop_world(world: &ImageBuf, x0: u32, y0: u32, w: u32, h: u32) -> ImageBuf {
        let mut out = ImageBuf::new_zeroed(w, h, PixelFormat::Bgr8).unwrap();
        for y in 0..h {
            let s = world.row(y0 + y);
            out.row_mut(y)
                .copy_from_slice(&s[(x0 as usize) * 3..((x0 + w) as usize) * 3]);
        }
        out
    }

    #[test]
    fn scroll_pan_2d_stitches_multi_directional_pan_and_generates_filmstrip() {
        let world = build_2d_world(260, 220);
        // 3 帧 2D 路径：(40, 40) -> (72, 40) -> (72, 68) -> 回看 (40, 40)
        let f0 = crop_world(&world, 40, 40, 140, 120);
        let f1 = crop_world(&world, 72, 40, 140, 120);
        let f2 = crop_world(&world, 72, 68, 140, 120);

        let mut canvas = ScrollPanCanvas::new();
        assert_eq!(canvas.add_frame(&f0, false, PAN_DEFAULT_BUDGET_BYTES), PanAddResult::Updated);
        assert_eq!(canvas.add_frame(&f1, false, PAN_DEFAULT_BUDGET_BYTES), PanAddResult::Updated);
        assert_eq!(canvas.current_position(), (32, 0));
        assert_eq!(canvas.add_frame(&f2, false, PAN_DEFAULT_BUDGET_BYTES), PanAddResult::Updated);
        assert_eq!(canvas.current_position(), (32, 28));

        let stitched = canvas.image().expect("stitched 2d canvas");
        assert_eq!(stitched.width(), 172); // 140 + 32
        assert_eq!(stitched.height(), 148); // 120 + 28

        // 验证生成胶片条缩略图（fast_image_resize 路径）
        let thumb = canvas.build_filmstrip_thumbnail(96).expect("filmstrip");
        assert_eq!(thumb.width(), 96);
        assert!(thumb.height() > 60);

        // 撤回最后一步恢复至 172x120
        assert!(canvas.undo_last());
        assert_eq!(canvas.image().unwrap().height(), 120);
    }

    fn build_sticky_header_grid_world(w: u32, h: u32) -> ImageBuf {
        let mut world = ImageBuf::new_zeroed(w, h, PixelFormat::Bgr8).unwrap();
        for y in 0..h {
            let row = world.row_mut(y);
            for x in 0..w {
                let off = (x as usize) * 3;
                // 主导白底 + 周期淡灰网格 + 每格唯一编号色块与高对比文字笔迹（确保仅当真对齐时强前景一致）
                let gx = x / 100;
                let gy = y / 60;
                let lx = x % 100;
                let ly = y % 60;
                let is_grid_line = lx < 2 || ly < 2;
                let cell_id = gx * 31 + gy * 17;
                let glyph_x0 = 14 + ((cell_id * 11) % 38);
                let glyph_y0 = 14 + ((cell_id * 7) % 18);
                let is_ink = lx >= glyph_x0 && lx < glyph_x0 + 22 && ly >= glyph_y0 && ly < glyph_y0 + 16
                    && ((lx + ly + cell_id) % 3 != 0);
                if is_ink {
                    row[off] = ((cell_id * 41) % 140) as u8;
                    row[off + 1] = ((cell_id * 29 + 30) % 120) as u8;
                    row[off + 2] = ((cell_id * 53 + 20) % 150) as u8;
                } else if is_grid_line {
                    row[off] = 212;
                    row[off + 1] = 216;
                    row[off + 2] = 222;
                } else {
                    row[off] = 248;
                    row[off + 1] = 248;
                    row[off + 2] = 248;
                }
            }
        }
        world
    }

    fn stamp_sticky_black_header(frame: &mut ImageBuf, header_h: u32) {
        let w = frame.width();
        let h = frame.height().min(header_h);
        for y in 0..h {
            let row = frame.row_mut(y);
            for x in 0..w {
                let off = (x as usize) * 3;
                // 固定 32px 吸顶黑条 + 固定标题高亮像素（模拟 FIXED STICKY HEADER）
                if (10..=20).contains(&y) && (16..=220).contains(&x) && ((x / 6) % 2 == 0) {
                    row[off] = 240;
                    row[off + 1] = 240;
                    row[off + 2] = 240;
                } else {
                    row[off] = 28;
                    row[off + 1] = 26;
                    row[off + 2] = 24;
                }
            }
        }
    }

    #[test]
    fn scroll_pan_2d_masks_sticky_header_and_rejects_periodic_mismatch() {
        let world = build_sticky_header_grid_world(1400, 900);
        let vw = 800u32;
        let vh = 340u32;
        let mut canvas = ScrollPanCanvas::new();

        // 首帧 (0,0) + 横向 dx=140 3 步 + 纵向 dy=120 3 步，每帧叠带 32px 固定黑条
        let path = [
            (0u32, 0u32),
            (140, 0),
            (280, 0),
            (420, 0),
            (420, 120),
            (420, 240),
            (420, 360),
        ];
        for &(x, y) in &path {
            let mut f = crop_world(&world, x, y, vw, vh);
            stamp_sticky_black_header(&mut f, 32);
            assert_eq!(
                canvas.add_frame(&f, false, PAN_DEFAULT_BUDGET_BYTES),
                PanAddResult::Updated,
                "step ({x}, {y}) with sticky header must succeed"
            );
        }

        let stitched = canvas.image().expect("stitched omni canvas");
        assert_eq!(stitched.width(), vw + 420); // 1220
        assert_eq!(stitched.height(), vh + 360); // 700

        // 验证纯周期错位位移（网格线对齐、吸顶黑条被自屏蔽后仅剩文字错位）仍被严格拒绝
        let mut f_0 = crop_world(&world, 0, 0, vw, vh);
        let mut f_1 = crop_world(&world, 0, 120, vw, vh);
        stamp_sticky_black_header(&mut f_0, 32);
        stamp_sticky_black_header(&mut f_1, 32);
        assert!(verify_pan_overlap_score(&f_0, &f_1, 0, 120, false).is_some());
        assert!(
            verify_pan_overlap_score(&f_0, &f_1, 0, 60, false).is_none(),
            "periodic vertical grid misalignment (dy=60 vs true dy=120) must be rejected"
        );
        assert!(
            verify_pan_overlap_score(&f_0, &f_1, 100, 60, false).is_none(),
            "periodic 2d grid misalignment (dx=100, dy=60) must be rejected"
        );
    }
}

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
struct PanUndoSnapshot {
    previous: ImageBuf,
    canvas: ImageBuf,
    valid_mask: Vec<u8>,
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
        }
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
        self.undo_bytes = self.undo_bytes.saturating_sub(snap.approx_bytes);
        self.previous = Some(snap.previous);
        self.canvas = Some(snap.canvas);
        self.valid_mask = snap.valid_mask;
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
            previous: prev.clone(),
            canvas: canvas.clone(),
            valid_mask: self.valid_mask.clone(),
            position: self.position,
            last_view_rect: self.last_view_rect,
            approx_bytes,
        });
        while self.undo_stack.len() > PAN_MAX_UNDO_STEPS
            || (self.undo_bytes > PAN_MAX_UNDO_BYTES && self.undo_stack.len() > 1)
        {
            if let Some(evicted) = self.undo_stack.pop_front() {
                self.undo_bytes = self.undo_bytes.saturating_sub(evicted.approx_bytes);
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

/// 粗匹配（2D FFT 双路相位相关）+ 精匹配（局部 ZNCC + 重叠区内点率验真）联合位移估计。
pub fn estimate_pan_displacement(
    prev: &ImageBuf,
    curr: &ImageBuf,
    horizontal: bool,
) -> Option<(i32, i32)> {
    let w = prev.width();
    let h = prev.height();
    if w < 24 || h < 24 || w != curr.width() || h != curr.height() {
        return None;
    }
    if compute_frame_texture_std(prev) < 5.0 || compute_frame_texture_std(curr) < 5.0 {
        return None;
    }

    // 降采样至最长边 <= 512 做高速双路 2D FFT 相位相关
    let max_side = w.max(h);
    let (small_prev, small_curr, sx, sy) = if max_side > 512 {
        let scale = 512.0 / (max_side as f64);
        let sw = ((w as f64) * scale).round().max(32.0) as u32;
        let sh = ((h as f64) * scale).round().max(32.0) as u32;
        let gp = resize_image_high_quality(&prev.convert_to(PixelFormat::Gray8), sw, sh)?;
        let gc = resize_image_high_quality(&curr.convert_to(PixelFormat::Gray8), sw, sh)?;
        (gp, gc, (w as f64) / (sw as f64), (h as f64) / (sh as f64))
    } else {
        (
            prev.convert_to(PixelFormat::Gray8).to_tight(),
            curr.convert_to(PixelFormat::Gray8).to_tight(),
            1.0,
            1.0,
        )
    };

    let mut candidates: Vec<(i32, i32)> = Vec::new();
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
            let dy = if horizontal {
                0
            } else {
                ((pk.dy as f64) * sy).round() as i32
            };
            if (dx != 0 || dy != 0)
                && dx.abs() < (w as i32) - 16
                && dy.abs() < (h as i32) - 16
                && !candidates.iter().any(|&(cx, cy)| (cx - dx).abs() <= 2 && (cy - dy).abs() <= 2)
            {
                candidates.push((dx, dy));
            }
        }
    }

    if candidates.is_empty() {
        return None;
    }

    // 精匹配：对每个候选在原分辨率下执行局部 ZNCC 精修与全重叠区内点率评分
    let ga = prev.convert_to(PixelFormat::Gray8).to_tight();
    let gb = curr.convert_to(PixelFormat::Gray8).to_tight();
    let radius = ((sx.max(sy) * 2.5).ceil() as i32).clamp(3, 12);

    let mut best: Option<((i32, i32), f64)> = None;
    for (cdx, cdy) in candidates {
        let refined = refine_candidate_with_zncc(&ga, &gb, cdx, cdy, radius, horizontal)
            .unwrap_or((cdx, cdy));
        if let Some(score) = verify_pan_overlap_score(&ga, &gb, refined.0, refined.1)
            && best.is_none_or(|(_, bs)| score > bs)
        {
            best = Some((refined, score));
        }
    }
    best.map(|(d, _)| d)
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
    // 在重叠区域中心截取一块代表性 Patch 并在 ±radius 窗口内执行精确 ZNCC
    let ov_x0 = 0.max(-cdx);
    let ov_y0 = 0.max(-cdy);
    let ov_x1 = w.min(w - cdx);
    let ov_y1 = h.min(h - cdy);
    let ov_w = ov_x1 - ov_x0;
    let ov_h = ov_y1 - ov_y0;
    if ov_w < 20 || ov_h < 20 {
        return None;
    }

    let tpl_w = ((ov_w * 2) / 3).clamp(16, 80);
    let tpl_h = ((ov_h * 2) / 3).clamp(16, 80);
    let bx = ov_x0 + (ov_w - tpl_w) / 2;
    let by = ov_y0 + (ov_h - tpl_h) / 2;

    let ry = if horizontal { 0 } else { radius };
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

    let map = zncc_match_gray_u8(&search, sw, sh, &tpl, tpl_w as usize, tpl_h as usize)?;
    let pk = find_primary_and_secondary_peaks(&map, 2, 2)?;
    if pk.peak < 0.70 {
        return None;
    }
    let exact_dx = ax_min + (pk.best_x as i32) - bx;
    let exact_dy = if horizontal {
        0
    } else {
        ay_min + (pk.best_y as i32) - by
    };
    Some((exact_dx, exact_dy))
}

fn verify_pan_overlap_score(ga: &ImageBuf, gb: &ImageBuf, dx: i32, dy: i32) -> Option<f64> {
    let w = ga.width() as i32;
    let h = ga.height() as i32;
    let bx0 = 0.max(-dx);
    let by0 = 0.max(-dy);
    let bx1 = w.min(w - dx);
    let by1 = h.min(h - dy);
    let ov_w = bx1 - bx0;
    let ov_h = by1 - by0;
    if ov_w < 16 || ov_h < 16 {
        return None;
    }

    let step_x = (ov_w / 120).max(1) as usize;
    let step_y = (ov_h / 120).max(1) as usize;
    let mut inliers = 0u64;
    let mut total = 0u64;
    let mut err_sum = 0.0_f64;

    let mut by = by0 as usize;
    while by < by1 as usize {
        let ra = ga.row((by as i32 + dy) as u32);
        let rb = gb.row(by as u32);
        let mut bx = bx0 as usize;
        while bx < bx1 as usize {
            let d = (i32::from(ra[(bx as i32 + dx) as usize]) - i32::from(rb[bx])).abs();
            err_sum += f64::from(d);
            if d <= 14 {
                inliers += 1;
            }
            total += 1;
            bx += step_x;
        }
        by += step_y;
    }
    if total < 32 {
        return None;
    }
    let inlier_ratio = (inliers as f64) / (total as f64);
    let mean_err = err_sum / (total as f64);
    if inlier_ratio >= 0.78 && mean_err <= 12.0 {
        Some(inlier_ratio - mean_err * 0.01)
    } else {
        None
    }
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
}

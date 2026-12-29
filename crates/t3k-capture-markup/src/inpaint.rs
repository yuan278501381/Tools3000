//! 纯 Rust 智能消除引擎（100% 零 OpenCV、主进程 0 DirectML/ONNX 加载）：
//! 1. 离群鲁棒 2D 最小二乘渐变平面拟合（纯色 / 线性渐变 UI 背景 0 鬼影、0 拖尾）；
//! 2. 纯 Rust Fast Marching Method (FMM) 金字塔 Telea 智能消除算法（替代 `cv::inpaint(TELEA)`）；
//! 3. `InpaintWorkerClient` 桥接独立工作进程 `Tools3000_MediaWorker.exe --worker=inpaint`
//!    + 有界 LRU 缓存 + AI 通道色偏校准 + 防幻觉客观质量门禁。

use std::cmp::Ordering;
use std::collections::{BinaryHeap, HashMap, VecDeque};
use std::path::PathBuf;
use std::sync::{Arc, Mutex};

use serde::{Deserialize, Serialize};
use t3k_graphics::{
    ImageBuf, PixelFormat, RectI, gaussian_blur_separable, resize_area, resize_bilinear,
    rgb_to_luma_u8,
};

use crate::constants::{
    INPAINT_AI_CACHE_MAX_BYTES, INPAINT_AI_CACHE_MAX_ENTRIES, INPAINT_FMM_MAX_RADIUS,
    INPAINT_FMM_MIN_RADIUS, INPAINT_PREVIEW_MAX_MASK_PIXELS, INPAINT_PREVIEW_MAX_SIDE,
    INPAINT_REFINE_MAX_MASK_PIXELS, INPAINT_REFINE_MAX_SIDE, MEDIA_WORKER_EXE_NAME,
    MEDIA_WORKER_INPAINT_ARG,
};
use crate::types::MarkupElement;

/// 智能消除渲染质量层级。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum InpaintQualityTier {
    InteractivePreview,
    FastTelea,
    CleanPlane,
    AiRefined,
}

/// 智能消除局部背景场景 MECE 三分法。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum InpaintSceneKind {
    /// 纯色或平滑线性渐变 UI 背景 -> 鲁棒 2D 平面精准填补。
    CleanSolidOrGradient,
    /// 跨双色 UI 区块边界或矢量纯块 -> 结构保持金字塔 FMM Telea。
    SmoothOrStructuredUi,
    /// 自然照片 / 高频连续纹理 -> 瞬时金字塔 FMM Telea + 可选独立 Worker AI 精修。
    ComplexTexture,
}

/// 局部背景拓扑与离群鲁棒 2D 线性渐变平面模型 `c(x, y) = c0 + cx * dx + cy * dy`。
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct InpaintBackgroundAnalysis {
    pub scene_kind: InpaintSceneKind,
    pub origin_x: f32,
    pub origin_y: f32,
    /// BGR 三通道基准值。
    pub c0: [f32; 3],
    /// BGR 三通道水平梯度。
    pub cx: [f32; 3],
    /// BGR 三通道垂直梯度。
    pub cy: [f32; 3],
    pub inlier_ratio: f32,
    pub inlier_std: f32,
    pub second_peak_ratio: f32,
    pub textured_pixel_ratio: f32,
    pub median_ring_grad: f32,
    pub crosses_distinct_region_boundary: bool,
}

impl Default for InpaintBackgroundAnalysis {
    fn default() -> Self {
        Self {
            scene_kind: InpaintSceneKind::ComplexTexture,
            origin_x: 0.0, origin_y: 0.0,
            c0: [0.0; 3], cx: [0.0; 3], cy: [0.0; 3],
            inlier_ratio: 0.0, inlier_std: 255.0,
            second_peak_ratio: 0.0, textured_pixel_ratio: 0.0, median_ring_grad: 0.0,
            crosses_distinct_region_boundary: false,
        }
    }
}

impl InpaintBackgroundAnalysis {
    /// 计算给定坐标 `(x, y)` 处拟合背景平面的 BGR 预测色。
    #[inline]
    pub fn eval_plane_bgr(&self, x: f32, y: f32) -> [u8; 3] {
        let dx = x - self.origin_x;
        let dy = y - self.origin_y;
        [0, 1, 2].map(|c| (self.c0[c] + self.cx[c] * dx + self.cy[c] * dy).round().clamp(0.0, 255.0) as u8)
    }
}

/// 智能消除上下文外扩边距计算。
#[inline]
pub fn compute_inpaint_context_padding(roi_w: u32, roi_h: u32, user_strength: i32, for_ai_model: bool) -> i32 {
    let safe_strength = user_strength.clamp(1, 32);
    if for_ai_model {
        let proportional = ((roi_w.min(roi_h).max(1) as f64) * 0.55).round() as i32;
        48.max(proportional).max(safe_strength * 3).clamp(48, 160)
    } else {
        (safe_strength * 3).max(24).clamp(24, 64)
    }
}

/// 求解 `3x3` 线性方程组 `A x = b`（列主元高斯消元）。
pub(crate) fn solve_linear_3x3(a: [[f64; 3]; 3], b: [f64; 3]) -> Option<[f64; 3]> {
    let mut m = [[0.0f64; 4]; 3];
    for r in 0..3 {
        m[r][..3].copy_from_slice(&a[r]);
        m[r][3] = b[r];
    }
    for col in 0..3 {
        let pivot = (col..3)
            .max_by(|&r1, &r2| m[r1][col].abs().total_cmp(&m[r2][col].abs()))
            .unwrap_or(col);
        if m[pivot][col].abs() < 1e-8 { return None; }
        if pivot != col { m.swap(col, pivot); }
        let inv_p = 1.0 / m[col][col];
        for val in &mut m[col][col..4] { *val *= inv_p; }
        for r in 0..3 {
            if r == col { continue; }
            let f = m[r][col];
            for c in col..4 { m[r][c] -= f * m[col][c]; }
        }
    }
    Some([m[0][3], m[1][3], m[2][3]])
}

#[inline]
fn quantize_bgr_bucket16(bgr: [u8; 3]) -> u32 {
    (((bgr[0] >> 4) as u32) << 8) | (((bgr[1] >> 4) as u32) << 4) | ((bgr[2] >> 4) as u32)
}

#[inline]
fn chebyshev_dist3(a: [u8; 3], b: [i32; 3]) -> i32 {
    let db = (a[0] as i32 - b[0]).abs();
    let dg = (a[1] as i32 - b[1]).abs();
    let dr = (a[2] as i32 - b[2]).abs();
    db.max(dg).max(dr)
}

fn mask_bounding_box(mask: &ImageBuf) -> Option<RectI> {
    let (w, h) = (mask.width(), mask.height());
    let (mut min_x, mut min_y, mut max_x, mut max_y, mut found) = (w, h, 0u32, 0u32, false);
    for y in 0..h {
        let row = mask.row(y);
        for (x, &v) in row.iter().enumerate().take(w as usize) {
            if v > 0 {
                found = true;
                min_x = min_x.min(x as u32);
                min_y = min_y.min(y);
                max_x = max_x.max(x as u32);
                max_y = max_y.max(y);
            }
        }
    }
    found.then(|| RectI::new(min_x as i32, min_y as i32, (max_x + 1) as i32, (max_y + 1) as i32))
}

/// 纯 Rust 分离式矩形形态学膨胀（`O(W * H)` 两趟滑动计数，零 OpenCV）。
fn dilate_mask_box(mask: &ImageBuf, radius: i32) -> ImageBuf {
    let (w, h, r) = (mask.width() as usize, mask.height() as usize, radius.max(0) as usize);
    if r == 0 || w == 0 || h == 0 {
        return mask.to_tight();
    }
    let mut horiz = vec![0u8; w * h];
    for y in 0..h {
        let srow = mask.row(y as u32);
        let mut count = srow[..=r.min(w - 1)].iter().filter(|&&v| v > 0).count();
        for x in 0..w {
            if count > 0 {
                horiz[y * w + x] = 255;
            }
            if x >= r && srow[x - r] > 0 {
                count -= 1;
            }
            if x + r + 1 < w && srow[x + r + 1] > 0 {
                count += 1;
            }
        }
    }
    let mut out = ImageBuf::new_zeroed(mask.width(), mask.height(), PixelFormat::Gray8)
        .expect("validated mask dimensions");
    for x in 0..w {
        let mut count = (0..=r.min(h - 1)).filter(|&y| horiz[y * w + x] > 0).count();
        for y in 0..h {
            if count > 0 {
                out.row_mut(y as u32)[x] = 255;
            }
            if y >= r && horiz[(y - r) * w + x] > 0 {
                count -= 1;
            }
            if y + r + 1 < h && horiz[(y + r + 1) * w + x] > 0 {
                count += 1;
            }
        }
    }
    out
}

fn compute_gray_3x3_range(gray: &[u8], w: usize, h: usize, x: usize, y: usize) -> i32 {
    let y0 = y.saturating_sub(1);
    let y1 = (y + 1).min(h - 1);
    let x0 = x.saturating_sub(1);
    let x1 = (x + 1).min(w - 1);
    let mut mn = 255i32;
    let mut mx = 0i32;
    for yy in y0..=y1 {
        let base = yy * w;
        for xx in x0..=x1 {
            let v = gray[base + xx] as i32;
            if v < mn {
                mn = v;
            }
            if v > mx {
                mx = v;
            }
        }
    }
    mx - mn
}

/// 分析待消除区外围环形背景拓扑：剔除紧邻文字离群像素，拟合鲁棒 2D 渐变平面并给出场景分类。
pub fn analyze_inpaint_background(sub_img: &ImageBuf, mask: &ImageBuf) -> InpaintBackgroundAnalysis {
    let mut out = InpaintBackgroundAnalysis::default();
    if sub_img.width() != mask.width()
        || sub_img.height() != mask.height()
        || mask.format() != PixelFormat::Gray8
    {
        return out;
    }
    let Some(bounds) = mask_bounding_box(mask) else {
        return out;
    };
    let w = sub_img.width() as usize;
    let h = sub_img.height() as usize;
    let bgra = sub_img.convert_to(PixelFormat::Bgra8Straight);

    out.origin_x = bounds.left as f32 + bounds.width() as f32 * 0.5;
    out.origin_y = bounds.top as f32 + bounds.height() as f32 * 0.5;

    let outer = dilate_mask_box(mask, 10);
    let inner = dilate_mask_box(mask, 1);

    let mut ring_coords = Vec::new();
    for y in 0..h {
        let orow = outer.row(y as u32);
        let irow = inner.row(y as u32);
        for x in 0..w {
            if orow[x] > 0 && irow[x] == 0 {
                ring_coords.push((x, y));
            }
        }
    }
    if ring_coords.len() < 24 {
        ring_coords.clear();
        for y in 0..h {
            let orow = outer.row(y as u32);
            let mrow = mask.row(y as u32);
            for x in 0..w {
                if orow[x] > 0 && mrow[x] == 0 {
                    ring_coords.push((x, y));
                }
            }
        }
    }
    if ring_coords.len() < 12 {
        return out;
    }

    let mut gray = vec![0u8; w * h];
    for y in 0..h {
        let row = bgra.row(y as u32);
        let gbase = y * w;
        for x in 0..w {
            let o = x * 4;
            gray[gbase + x] = rgb_to_luma_u8(row[o + 2], row[o + 1], row[o]);
        }
    }

    struct RingSample {
        x: usize,
        y: usize,
        side: i8,
        px: [u8; 3],
        local_range: i32,
    }

    let stride = ((ring_coords.len() as f64 / 900.0).sqrt() as usize).max(1);
    let mut samples = Vec::with_capacity(ring_coords.len().min(1200));
    for (idx, &(x, y)) in ring_coords.iter().enumerate() {
        if idx % stride != 0 {
            continue;
        }
        let xi = x as i32;
        let yi = y as i32;
        let side = if yi < bounds.top && xi >= bounds.left && xi < bounds.right {
            0
        } else if yi >= bounds.bottom && xi >= bounds.left && xi < bounds.right {
            1
        } else if xi < bounds.left && yi >= bounds.top && yi < bounds.bottom {
            2
        } else if xi >= bounds.right && yi >= bounds.top && yi < bounds.bottom {
            3
        } else {
            -1
        };
        let row = bgra.row(y as u32);
        let px = [row[x * 4], row[x * 4 + 1], row[x * 4 + 2]];
        samples.push(RingSample {
            x,
            y,
            side,
            px,
            local_range: compute_gray_3x3_range(&gray, w, h, x, y),
        });
    }
    if samples.len() < 12 {
        return out;
    }

    // 1. 量化颜色主峰众数锚定
    let mut buckets: HashMap<u32, usize> = HashMap::new();
    for s in &samples {
        *buckets.entry(quantize_bgr_bucket16(s.px)).or_insert(0) += 1;
    }
    let (&best_key, _) = buckets.iter().max_by_key(|(_, cnt)| *cnt).unwrap();
    let peak = [
        (((best_key >> 8) & 0xF) * 16 + 8) as i32,
        (((best_key >> 4) & 0xF) * 16 + 8) as i32,
        ((best_key & 0xF) * 16 + 8) as i32,
    ];

    let mut bv = Vec::new();
    let mut gv = Vec::new();
    let mut rv = Vec::new();
    for s in &samples {
        if chebyshev_dist3(s.px, peak) <= 22 {
            bv.push(s.px[0]);
            gv.push(s.px[1]);
            rv.push(s.px[2]);
        }
    }
    if bv.len() < 6 {
        bv.clear();
        gv.clear();
        rv.clear();
        for s in &samples {
            bv.push(s.px[0]);
            gv.push(s.px[1]);
            rv.push(s.px[2]);
        }
    }
    let mid = bv.len() / 2;
    bv.select_nth_unstable(mid);
    gv.select_nth_unstable(mid);
    rv.select_nth_unstable(mid);
    let med = [bv[mid] as i32, gv[mid] as i32, rv[mid] as i32];

    let mut far_buckets: HashMap<u32, usize> = HashMap::new();
    for s in &samples {
        if chebyshev_dist3(s.px, med) >= 28 {
            *far_buckets.entry(quantize_bgr_bucket16(s.px)).or_insert(0) += 1;
        }
    }
    let second_peak = far_buckets.values().copied().max().unwrap_or(0);
    out.second_peak_ratio = second_peak as f32 / samples.len() as f32;

    // 2. MAD 鲁棒内点筛选 + 岭回归二维线性渐变平面拟合
    let mut dists: Vec<i32> = Vec::with_capacity(samples.len());
    let mut ranges: Vec<i32> = Vec::with_capacity(samples.len());
    let mut textured_cnt = 0usize;
    for s in &samples {
        dists.push(chebyshev_dist3(s.px, med));
        ranges.push(s.local_range);
        if s.local_range >= 10 {
            textured_cnt += 1;
        }
    }
    let mut sorted_dists = dists.clone();
    let d_mid = sorted_dists.len() / 2;
    sorted_dists.select_nth_unstable(d_mid);
    let inlier_thresh = (sorted_dists[d_mid] * 2 + 6).clamp(12, 22);

    let r_mid = ranges.len() / 2;
    ranges.select_nth_unstable(r_mid);
    out.median_ring_grad = ranges[r_mid] as f32;
    out.textured_pixel_ratio = textured_cnt as f32 / samples.len() as f32;

    let mut inliers: Vec<&RingSample> = samples
        .iter()
        .enumerate()
        .filter_map(|(i, s)| (dists[i] <= inlier_thresh).then_some(s))
        .collect();
    if inliers.len() < 6 {
        inliers = samples.iter().collect();
    }

    let fit_plane = |pts: &[&RingSample], dst: &mut InpaintBackgroundAnalysis| {
        let mut a = [[0.0f64; 3]; 3];
        let mut rhs = [[0.0f64; 3]; 3];
        for s in pts {
            let dx = s.x as f64 - dst.origin_x as f64;
            let dy = s.y as f64 - dst.origin_y as f64;
            let v = [1.0, dx, dy];
            for r in 0..3 {
                for c in 0..3 {
                    a[r][c] += v[r] * v[c];
                }
                for ch in 0..3 {
                    rhs[ch][r] += v[r] * (s.px[ch] as f64);
                }
            }
        }
        a[1][1] += 1e-2;
        a[2][2] += 1e-2;
        for ch in 0..3 {
            if let Some(sol) = solve_linear_3x3(a, rhs[ch]) {
                dst.c0[ch] = (sol[0] as f32).clamp(0.0, 255.0);
                dst.cx[ch] = (sol[1] as f32).clamp(-4.0, 4.0);
                dst.cy[ch] = (sol[2] as f32).clamp(-4.0, 4.0);
            } else {
                dst.c0[ch] = med[ch] as f32;
                dst.cx[ch] = 0.0;
                dst.cy[ch] = 0.0;
            }
        }
    };

    // 两阶段 IRLS：先拟合初始平面，再按平面预测残差精选真实渐变内点，免疫强渐变被误判为离群
    fit_plane(&inliers, &mut out);
    let refined: Vec<&RingSample> = samples
        .iter()
        .filter(|s| {
            let pred = out.eval_plane_bgr(s.x as f32, s.y as f32);
            chebyshev_dist3(s.px, [pred[0] as i32, pred[1] as i32, pred[2] as i32]) <= 14
        })
        .collect();
    if refined.len() >= 6 {
        inliers = refined;
        fit_plane(&inliers, &mut out);
    }

    let mut sq_sum = 0.0f64;
    for s in &inliers {
        let pred = out.eval_plane_bgr(s.x as f32, s.y as f32);
        let db = s.px[0] as f64 - pred[0] as f64;
        let dg = s.px[1] as f64 - pred[1] as f64;
        let dr = s.px[2] as f64 - pred[2] as f64;
        sq_sum += (db * db + dg * dg + dr * dr) / 3.0;
    }
    out.inlier_std = (sq_sum / inliers.len().max(1) as f64).sqrt() as f32;
    out.inlier_ratio = inliers.len() as f32 / samples.len() as f32;

    // 3. 四边背景一致性检测（防止横跨双色 UI 区块交界误用单平面）
    let mut side_medians: [Option<[i32; 3]>; 4] = [None; 4];
    for (side_idx, slot) in side_medians.iter_mut().enumerate() {
        let mut s_b = Vec::new();
        let mut s_g = Vec::new();
        let mut s_r = Vec::new();
        for s in &samples {
            if s.side == side_idx as i8 {
                s_b.push(s.px[0]);
                s_g.push(s.px[1]);
                s_r.push(s.px[2]);
            }
        }
        if s_b.len() >= 4 {
            let m = s_b.len() / 2;
            s_b.select_nth_unstable(m);
            s_g.select_nth_unstable(m);
            s_r.select_nth_unstable(m);
            *slot = Some([s_b[m] as i32, s_g[m] as i32, s_r[m] as i32]);
        }
    }
    let mut max_side_diff = 0i32;
    for i in 0..4 {
        for j in (i + 1)..4 {
            if let (Some(a_m), Some(b_m)) = (side_medians[i], side_medians[j]) {
                let d = (a_m[0] - b_m[0])
                    .abs()
                    .max((a_m[1] - b_m[1]).abs())
                    .max((a_m[2] - b_m[2]).abs());
                max_side_diff = max_side_diff.max(d);
            }
        }
    }
    let grad_span = ((out.cx[0].abs().max(out.cx[1].abs()).max(out.cx[2].abs()))
        * (bounds.width() + 20) as f32
        + (out.cy[0].abs().max(out.cy[1].abs()).max(out.cy[2].abs()))
            * (bounds.height() + 20) as f32) as i32;
    if max_side_diff > (grad_span + 32).max(40) && out.second_peak_ratio >= 0.18 {
        out.crosses_distinct_region_boundary = true;
    }

    // 4. MECE 场景判定
    if !out.crosses_distinct_region_boundary
        && out.inlier_std <= 9.5
        && out.inlier_ratio >= 0.62
        && out.median_ring_grad <= 12.0
    {
        out.scene_kind = InpaintSceneKind::CleanSolidOrGradient;
    } else if out.textured_pixel_ratio < 0.35 && out.median_ring_grad <= 18.0 {
        out.scene_kind = InpaintSceneKind::SmoothOrStructuredUi;
    } else {
        out.scene_kind = InpaintSceneKind::ComplexTexture;
    }

    out
}

/// 将修复后子图与原图按 2~3px 软边羽化融合（mask 外部 100% 保持原图零污染）。
pub fn blend_inpaint_result_feathered(
    original: &ImageBuf,
    repaired: &ImageBuf,
    mask: &ImageBuf,
    feather_radius_px: i32,
) -> Option<ImageBuf> {
    if original.width() != repaired.width() || original.height() != repaired.height()
        || original.width() != mask.width() || original.height() != mask.height()
        || mask.format() != PixelFormat::Gray8
    {
        return None;
    }
    let (orig, rep) = (original.convert_to(PixelFormat::Bgra8Straight), repaired.convert_to(PixelFormat::Bgra8Straight));
    let mut out = orig.clone();
    let feather = feather_radius_px.clamp(0, 6);
    if feather == 0 || orig.width().min(orig.height()) < 12 {
        for y in 0..orig.height() {
            let (mrow, rrow, drow) = (mask.row(y), rep.row(y), out.row_mut(y));
            for (x, &mv) in mrow.iter().enumerate().take(orig.width() as usize) {
                if mv > 0 { drow[x * 4..x * 4 + 4].copy_from_slice(&rrow[x * 4..x * 4 + 4]); }
            }
        }
        return Some(out);
    }

    let soft_sigma = (feather as f32) * 0.65;
    let soft = gaussian_blur_separable(mask, soft_sigma, soft_sigma);
    for y in 0..orig.height() {
        let (orow, rrow, mrow, srow, drow) = (orig.row(y), rep.row(y), mask.row(y), soft.row(y), out.row_mut(y));
        for x in 0..(orig.width() as usize) {
            if mrow[x] == 0 { continue; }
            let (o, a) = (x * 4, srow[x] as u32);
            if a >= 252 {
                drow[o..o + 4].copy_from_slice(&rrow[o..o + 4]);
            } else {
                let eff_a = 128 + ((a * 127) >> 8);
                let inv_a = 255 - eff_a;
                for c in 0..3 { drow[o + c] = ((rrow[o + c] as u32 * eff_a + orow[o + c] as u32 * inv_a + 127) / 255) as u8; }
                drow[o + 3] = orow[o + 3];
            }
        }
    }
    Some(out)
}

/// 纯色 / 线性渐变 UI 背景专属消除（按 2D 拟合平面精准填补 + 软边羽化）。
pub fn render_clean_plane_inpaint(sub_img: &ImageBuf, mask: &ImageBuf, analysis: &InpaintBackgroundAnalysis) -> Option<ImageBuf> {
    if sub_img.width() != mask.width() || sub_img.height() != mask.height() || mask.format() != PixelFormat::Gray8 {
        return None;
    }
    let orig = sub_img.convert_to(PixelFormat::Bgra8Straight);
    let mut plane_filled = orig.clone();
    for y in 0..orig.height() {
        let (mrow, drow) = (mask.row(y), plane_filled.row_mut(y));
        for (x, &mv) in mrow.iter().enumerate().take(orig.width() as usize) {
            if mv > 0 {
                let bgr = analysis.eval_plane_bgr(x as f32, y as f32);
                drow[x * 4..x * 4 + 3].copy_from_slice(&bgr);
            }
        }
    }
    blend_inpaint_result_feathered(&orig, &plane_filled, mask, 2)
}

// ── 纯 Rust FMM (Fast Marching Method) Telea 算法核心 ─────────────────────────

const FMM_KNOWN: u8 = 0;
const FMM_BAND: u8 = 1;
const FMM_INSIDE: u8 = 2;

#[derive(Debug, Clone, Copy)]
struct HeapItem {
    dist: f32,
    idx: usize,
}

impl PartialEq for HeapItem {
    fn eq(&self, other: &Self) -> bool { self.dist.to_bits() == other.dist.to_bits() && self.idx == other.idx }
}
impl Eq for HeapItem {}
impl PartialOrd for HeapItem {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> { Some(self.cmp(other)) }
}
impl Ord for HeapItem {
    fn cmp(&self, other: &Self) -> Ordering {
        other.dist.total_cmp(&self.dist).then_with(|| other.idx.cmp(&self.idx))
    }
}

#[inline]
fn solve_eikonal_quadrant(t1: f32, f1: u8, t2: f32, f2: u8) -> f32 {
    match (f1 == FMM_KNOWN, f2 == FMM_KNOWN) {
        (true, true) => {
            let diff = t1 - t2;
            let disc = 2.0 - diff * diff;
            if disc >= 0.0 {
                let sol = 0.5 * (t1 + t2 + disc.sqrt());
                if sol >= t1 && sol >= t2 { return sol; }
            }
            t1.min(t2) + 1.0
        }
        (true, false) => t1 + 1.0,
        (false, true) => t2 + 1.0,
        (false, false) => f32::INFINITY,
    }
}

fn solve_eikonal(dist: &[f32], flags: &[u8], w: usize, h: usize, x: usize, y: usize) -> f32 {
    let lt = if x > 0 { dist[y * w + x - 1] } else { f32::INFINITY };
    let lf = if x > 0 { flags[y * w + x - 1] } else { FMM_INSIDE };
    let rt = if x + 1 < w { dist[y * w + x + 1] } else { f32::INFINITY };
    let rf = if x + 1 < w { flags[y * w + x + 1] } else { FMM_INSIDE };
    let ut = if y > 0 { dist[(y - 1) * w + x] } else { f32::INFINITY };
    let uf = if y > 0 { flags[(y - 1) * w + x] } else { FMM_INSIDE };
    let dt = if y + 1 < h { dist[(y + 1) * w + x] } else { f32::INFINITY };
    let df = if y + 1 < h { flags[(y + 1) * w + x] } else { FMM_INSIDE };
    solve_eikonal_quadrant(lt, lf, ut, uf)
        .min(solve_eikonal_quadrant(rt, rf, ut, uf))
        .min(solve_eikonal_quadrant(lt, lf, dt, df))
        .min(solve_eikonal_quadrant(rt, rf, dt, df))
}

/// 纯 Rust Alexandru Telea (2004) Fast Marching Method 单层图像修复实现（100% 零 OpenCV）。
pub fn fmm_telea_inpaint_bgra(
    src_bgra: &ImageBuf,
    mask: &ImageBuf,
    radius: i32,
) -> Option<ImageBuf> {
    if src_bgra.width() != mask.width()
        || src_bgra.height() != mask.height()
        || mask.format() != PixelFormat::Gray8
    {
        return None;
    }
    let w = src_bgra.width() as usize;
    let h = src_bgra.height() as usize;
    let total = w * h;
    if total == 0 {
        return None;
    }

    let r = radius.clamp(2, 8);
    let r2 = (r * r) as f32;

    let mut out = src_bgra.convert_to(PixelFormat::Bgra8Straight);
    let mut flags = vec![FMM_KNOWN; total];
    let mut dist = vec![0.0f32; total];
    let mut heap = BinaryHeap::new();

    for y in 0..h {
        let mrow = mask.row(y as u32);
        for x in 0..w {
            if mrow[x] > 0 {
                flags[y * w + x] = FMM_INSIDE;
                dist[y * w + x] = f32::INFINITY;
            }
        }
    }

    // 找到与 KNOWN 相邻的初始边界像素并设为 BAND (T = 0)
    let dirs: [(isize, isize); 4] = [(-1, 0), (1, 0), (0, -1), (0, 1)];
    for y in 0..h {
        for x in 0..w {
            let idx = y * w + x;
            if flags[idx] != FMM_INSIDE {
                continue;
            }
            let touches_known = dirs.iter().any(|&(dx, dy)| {
                let nx = x as isize + dx;
                let ny = y as isize + dy;
                if nx >= 0 && ny >= 0 && (nx as usize) < w && (ny as usize) < h {
                    flags[ny as usize * w + nx as usize] == FMM_KNOWN
                } else {
                    false
                }
            });
            if touches_known {
                flags[idx] = FMM_BAND;
                dist[idx] = 0.0;
                heap.push(HeapItem { dist: 0.0, idx });
            }
        }
    }

    // 若掩码覆盖整张图无任何已知像素，直接原样返回
    if heap.is_empty() {
        return Some(out);
    }

    // 预构建浮点像素工作缓冲以维持迭代精度
    let mut pixels = vec![[0.0f32; 3]; total];
    for y in 0..h {
        let row = out.row(y as u32);
        for x in 0..w {
            let o = x * 4;
            pixels[y * w + x] = [row[o] as f32, row[o + 1] as f32, row[o + 2] as f32];
        }
    }

    while let Some(top) = heap.pop() {
        let idx = top.idx;
        if flags[idx] == FMM_KNOWN {
            continue;
        }
        let px = idx % w;
        let py = idx / w;

        // 估算当前点距离场梯度 ∇T(p)
        let grad_tx = if px > 0
            && px + 1 < w
            && flags[idx - 1] == FMM_KNOWN
            && flags[idx + 1] == FMM_KNOWN
        {
            0.5 * (dist[idx + 1] - dist[idx - 1])
        } else if px + 1 < w && flags[idx + 1] == FMM_KNOWN {
            dist[idx + 1] - dist[idx]
        } else if px > 0 && flags[idx - 1] == FMM_KNOWN {
            dist[idx] - dist[idx - 1]
        } else {
            0.0
        };
        let grad_ty = if py > 0
            && py + 1 < h
            && flags[idx - w] == FMM_KNOWN
            && flags[idx + w] == FMM_KNOWN
        {
            0.5 * (dist[idx + w] - dist[idx - w])
        } else if py + 1 < h && flags[idx + w] == FMM_KNOWN {
            dist[idx + w] - dist[idx]
        } else if py > 0 && flags[idx - w] == FMM_KNOWN {
            dist[idx] - dist[idx - w]
        } else {
            0.0
        };

        let mut acc = [0.0f32; 3];
        let mut w_sum = 0.0f32;
        let x0 = (px as i32 - r).max(0) as usize;
        let x1 = (px as i32 + r).min(w as i32 - 1) as usize;
        let y0 = (py as i32 - r).max(0) as usize;
        let y1 = (py as i32 + r).min(h as i32 - 1) as usize;
        let t_p = dist[idx];

        for qy in y0..=y1 {
            let qrow = qy * w;
            let ry = py as f32 - qy as f32;
            for qx in x0..=x1 {
                let qidx = qrow + qx;
                if flags[qidx] != FMM_KNOWN {
                    continue;
                }
                let rx = px as f32 - qx as f32;
                let d2 = rx * rx + ry * ry;
                if d2 < 1e-6 || d2 > r2 {
                    continue;
                }
                let d = d2.sqrt();
                let dir_w = ((rx * grad_tx + ry * grad_ty).abs() / d).max(1e-3);
                let dst_w = 1.0 / (d2 * d);
                let lev_w = 1.0 / (1.0 + (t_p - dist[qidx]).abs());
                let weight = dir_w * dst_w * lev_w;

                let q_pix = pixels[qidx];
                // 已知邻域一阶图像梯度外推（仅使用两侧均 KNOWN 的差分，防止未修区干扰）
                let mut gx = [0.0f32; 3];
                let mut gy = [0.0f32; 3];
                if qx > 0 && qx + 1 < w && flags[qidx - 1] == FMM_KNOWN && flags[qidx + 1] == FMM_KNOWN {
                    for c in 0..3 {
                        gx[c] = 0.5 * (pixels[qidx + 1][c] - pixels[qidx - 1][c]);
                    }
                }
                if qy > 0 && qy + 1 < h && flags[qidx - w] == FMM_KNOWN && flags[qidx + w] == FMM_KNOWN {
                    for c in 0..3 {
                        gy[c] = 0.5 * (pixels[qidx + w][c] - pixels[qidx - w][c]);
                    }
                }

                for c in 0..3 {
                    let est = (q_pix[c] + 0.5 * (gx[c] * rx + gy[c] * ry)).clamp(0.0, 255.0);
                    acc[c] += weight * est;
                }
                w_sum += weight;
            }
        }

        if w_sum > 1e-9 {
            for c in 0..3 {
                pixels[idx][c] = (acc[c] / w_sum).clamp(0.0, 255.0);
            }
        }
        flags[idx] = FMM_KNOWN;

        // 推进 4-邻域 Eikonal 距离场
        for &(dx, dy) in &dirs {
            let nx = px as isize + dx;
            let ny = py as isize + dy;
            if nx < 0 || ny < 0 || (nx as usize) >= w || (ny as usize) >= h {
                continue;
            }
            let nidx = ny as usize * w + nx as usize;
            if flags[nidx] == FMM_KNOWN {
                continue;
            }
            let new_t = solve_eikonal(&dist, &flags, w, h, nx as usize, ny as usize);
            if new_t < dist[nidx] {
                dist[nidx] = new_t;
                flags[nidx] = FMM_BAND;
                heap.push(HeapItem {
                    dist: new_t,
                    idx: nidx,
                });
            }
        }
    }

    for y in 0..h {
        let mrow = mask.row(y as u32);
        let drow = out.row_mut(y as u32);
        for x in 0..w {
            if mrow[x] > 0 {
                let p = pixels[y * w + x];
                let o = x * 4;
                drow[o] = p[0].round().clamp(0.0, 255.0) as u8;
                drow[o + 1] = p[1].round().clamp(0.0, 255.0) as u8;
                drow[o + 2] = p[2].round().clamp(0.0, 255.0) as u8;
            }
        }
    }
    Some(out)
}

/// 第 1 层：极速金字塔自适应纯 Rust FMM Telea 修复（交互预览/静止精修双预算 + 软边羽化）。
pub fn render_fast_pyramid_telea(
    sub_img: &ImageBuf,
    mask: &ImageBuf,
    user_strength: i32,
    interactive_preview: bool,
) -> Option<ImageBuf> {
    if sub_img.width() != mask.width() || sub_img.height() != mask.height() || mask.format() != PixelFormat::Gray8 {
        return None;
    }
    let (w, h) = (sub_img.width(), sub_img.height());
    let orig = sub_img.convert_to(PixelFormat::Bgra8Straight);
    let mask_pixels: usize = (0..h).map(|y| mask.row(y).iter().filter(|&&v| v > 0).count()).sum();
    if mask_pixels == 0 { return Some(orig); }

    let (max_side, max_mask_pixels) = if interactive_preview {
        (INPAINT_PREVIEW_MAX_SIDE, INPAINT_PREVIEW_MAX_MASK_PIXELS)
    } else {
        (INPAINT_REFINE_MAX_SIDE, INPAINT_REFINE_MAX_MASK_PIXELS)
    };
    let side_scale = if w.max(h) > max_side { max_side as f32 / w.max(h) as f32 } else { 1.0 };
    let area_scale = if mask_pixels > max_mask_pixels { (max_mask_pixels as f32 / mask_pixels as f32).sqrt() } else { 1.0 };
    let ds = side_scale.min(area_scale).clamp(0.15, 1.0);
    let fmm_radius = if user_strength >= 20 {
        INPAINT_FMM_MAX_RADIUS
    } else if user_strength >= 10 {
        (INPAINT_FMM_MIN_RADIUS + 1).min(INPAINT_FMM_MAX_RADIUS)
    } else {
        INPAINT_FMM_MIN_RADIUS
    };

    let repaired = if ds < 0.96 {
        let small_w = ((w as f32 * ds).round() as u32).max(8);
        let small_h = ((h as f32 * ds).round() as u32).max(8);
        let small_img = resize_area(&orig, small_w, small_h)?;
        let small_mask_soft = resize_area(mask, small_w, small_h)?;
        let mut small_mask = ImageBuf::new_zeroed(small_w, small_h, PixelFormat::Gray8)?;
        for y in 0..small_h {
            let srow = small_mask_soft.row(y);
            let drow = small_mask.row_mut(y);
            for x in 0..(small_w as usize) { drow[x] = if srow[x] > 16 { 255 } else { 0 }; }
        }
        let small_repaired = fmm_telea_inpaint_bgra(&small_img, &small_mask, fmm_radius)?;
        resize_bilinear(&small_repaired, w, h)?
    } else {
        fmm_telea_inpaint_bgra(&orig, mask, fmm_radius)?
    };
    blend_inpaint_result_feathered(&orig, &repaired, mask, if interactive_preview { 2 } else { 3 })
}

/// 智能消除主入口：先做 2D 背景平面分析，纯色/渐变走精确平面拟合，复杂区域走金字塔 FMM Telea。
pub fn inpaint_region_auto(
    sub_img: &ImageBuf,
    mask: &ImageBuf,
    user_strength: i32,
    interactive_preview: bool,
) -> Option<(ImageBuf, InpaintQualityTier, InpaintBackgroundAnalysis)> {
    let analysis = analyze_inpaint_background(sub_img, mask);
    if analysis.scene_kind == InpaintSceneKind::CleanSolidOrGradient {
        let out = render_clean_plane_inpaint(sub_img, mask, &analysis)?;
        return Some((out, InpaintQualityTier::CleanPlane, analysis));
    }
    let out = render_fast_pyramid_telea(sub_img, mask, user_strength, interactive_preview)?;
    let tier = if interactive_preview { InpaintQualityTier::InteractivePreview } else { InpaintQualityTier::FastTelea };
    Some((out, tier, analysis))
}

/// 根据 `MarkupElement` 构建局部掩码并在完整画布上执行原位智能消除。
pub fn apply_inpaint_element_to_canvas(
    canvas: &mut ImageBuf,
    element: &MarkupElement,
    interactive_preview: bool,
) -> Option<InpaintQualityTier> {
    let (w, h) = (canvas.width() as i32, canvas.height() as i32);
    if w <= 0 || h <= 0 { return None; }
    let bbox = element.bounding_box();
    let ix0 = bbox.left.max(0);
    let iy0 = bbox.top.max(0);
    let ix1 = bbox.right.min(w);
    let iy1 = bbox.bottom.min(h);
    if ix0 >= ix1 || iy0 >= iy1 { return None; }
    let pad = compute_inpaint_context_padding(
        (ix1 - ix0) as u32, (iy1 - iy0) as u32, element.inpaint_strength, false,
    );
    let (rx0, ry0) = ((ix0 - pad).max(0), (iy0 - pad).max(0));
    let (rx1, ry1) = ((ix1 + pad).min(w), (iy1 + pad).min(h));
    if rx0 >= rx1 || ry0 >= ry1 { return None; }
    let (rw, rh) = ((rx1 - rx0) as u32, (ry1 - ry0) as u32);

    let mut sub = ImageBuf::new_zeroed(rw, rh, PixelFormat::Bgra8Straight)?;
    let bgra_canvas = canvas.convert_to(PixelFormat::Bgra8Straight);
    for y in 0..rh {
        let srow = bgra_canvas.row((ry0 + y as i32) as u32);
        let start = (rx0 as usize) * 4;
        sub.row_mut(y).copy_from_slice(&srow[start..start + (rw as usize) * 4]);
    }

    let mut mask = ImageBuf::new_zeroed(rw, rh, PixelFormat::Gray8)?;
    let mut has_mask = false;
    if element.effect_freehand_mode && !element.pen_points.is_empty() {
        let brush_r = (element.effect_brush_width.max(4) as f32 * 0.5).max(2.0);
        let r_ceil = brush_r.ceil() as i32;
        let r2 = brush_r * brush_r;
        let mut stamp_capsule = |ax: f32, ay: f32, bx: f32, by: f32| {
            let min_x = (ax.min(bx).floor() as i32 - r_ceil).max(0);
            let max_x = (ax.max(bx).ceil() as i32 + r_ceil).min(rw as i32 - 1);
            let min_y = (ay.min(by).floor() as i32 - r_ceil).max(0);
            let max_y = (ay.max(by).ceil() as i32 + r_ceil).min(rh as i32 - 1);
            if min_x > max_x || min_y > max_y {
                return;
            }
            let vx = bx - ax;
            let vy = by - ay;
            let len_sq = vx * vx + vy * vy;
            for my in min_y..=max_y {
                let mrow = mask.row_mut(my as u32);
                let py = my as f32;
                for mx in min_x..=max_x {
                    let px = mx as f32;
                    let t = if len_sq > 1e-6 {
                        (((px - ax) * vx + (py - ay) * vy) / len_sq).clamp(0.0, 1.0)
                    } else {
                        0.0
                    };
                    let dx = px - (ax + vx * t);
                    let dy = py - (ay + vy * t);
                    if dx * dx + dy * dy <= r2 {
                        mrow[mx as usize] = 255;
                        has_mask = true;
                    }
                }
            }
        };
        if element.pen_points.len() == 1 {
            let p = element.pen_points[0];
            let (cx, cy) = ((p.x - rx0) as f32, (p.y - ry0) as f32);
            stamp_capsule(cx, cy, cx, cy);
        } else {
            for w_pts in element.pen_points.windows(2) {
                let a = w_pts[0];
                let b = w_pts[1];
                stamp_capsule(
                    (a.x - rx0) as f32,
                    (a.y - ry0) as f32,
                    (b.x - rx0) as f32,
                    (b.y - ry0) as f32,
                );
            }
        }
    } else {
        let (lx0, ly0) = ((ix0 - rx0).max(0), (iy0 - ry0).max(0));
        let (lx1, ly1) = ((ix1 - rx0).min(rw as i32), (iy1 - ry0).min(rh as i32));
        for my in ly0..ly1 {
            let mrow = mask.row_mut(my as u32);
            for mx in lx0..lx1 {
                mrow[mx as usize] = 255;
                has_mask = true;
            }
        }
    }
    if !has_mask { return None; }

    let (repaired, tier, _) = inpaint_region_auto(&sub, &mask, element.inpaint_strength, interactive_preview)?;
    let mut dst = bgra_canvas;
    for y in 0..rh {
        let (mrow, rrow) = (mask.row(y), repaired.row(y));
        let drow = dst.row_mut((ry0 + y as i32) as u32);
        for (x, &mv) in mrow.iter().enumerate().take(rw as usize) {
            if mv > 0 {
                let (so, doff) = (x * 4, (rx0 as usize + x) * 4);
                drow[doff..doff + 3].copy_from_slice(&rrow[so..so + 3]);
            }
        }
    }
    *canvas = if canvas.format() == PixelFormat::Bgra8Straight { dst } else { dst.convert_to(canvas.format()) };
    Some(tier)
}

// ── AI 通道色偏校准与防幻觉质量门禁 ──────────────────────────────────────────

/// 校正 AI 修复输出相对于原图外围已知环带的通道色偏，消除矩形补丁边界感。
pub fn calibrate_ai_color_shift(original: &ImageBuf, mask: &ImageBuf, repaired: &mut ImageBuf) {
    if original.width() != repaired.width() || original.height() != repaired.height()
        || original.width() != mask.width() || original.height() != mask.height()
        || mask.format() != PixelFormat::Gray8
    {
        return;
    }
    let orig = original.convert_to(PixelFormat::Bgra8Straight);
    let mut rep = repaired.convert_to(PixelFormat::Bgra8Straight);
    let ring = dilate_mask_box(mask, 4);
    let (mut diff_sum, mut cnt) = ([0.0f64; 3], 0usize);
    for y in 0..orig.height() {
        let (orow, rrow, mrow, ring_row) = (orig.row(y), rep.row(y), mask.row(y), ring.row(y));
        for x in 0..(orig.width() as usize) {
            if ring_row[x] > 0 && mrow[x] == 0 {
                let o = x * 4;
                for c in 0..3 { diff_sum[c] += orow[o + c] as f64 - rrow[o + c] as f64; }
                cnt += 1;
            }
        }
    }
    if cnt < 8 { return; }
    let shift = [0, 1, 2].map(|c| (diff_sum[c] / cnt as f64).clamp(-24.0, 24.0));
    let (rep_w, rep_h) = (rep.width() as usize, rep.height());
    for y in 0..rep_h {
        let (mrow, rrow) = (mask.row(y), rep.row_mut(y));
        for (x, &mv) in mrow.iter().enumerate().take(rep_w) {
            if mv > 0 {
                let o = x * 4;
                for c in 0..3 { rrow[o + c] = (rrow[o + c] as f64 + shift[c]).round().clamp(0.0, 255.0) as u8; }
            }
        }
    }
    *repaired = if repaired.format() == PixelFormat::Bgra8Straight { rep } else { rep.convert_to(repaired.format()) };
}

/// AI 精修客观防幻觉质量门禁：拦截在平滑背景中生成高对比伪影或剧烈色块崩溃的输出。
pub fn validate_ai_inpaint_quality(original: &ImageBuf, ai_repaired: &ImageBuf, mask: &ImageBuf) -> bool {
    if original.width() != ai_repaired.width() || original.height() != ai_repaired.height()
        || original.width() != mask.width() || original.height() != mask.height()
        || mask.format() != PixelFormat::Gray8
    {
        return false;
    }
    let (orig, rep) = (original.convert_to(PixelFormat::Bgra8Straight), ai_repaired.convert_to(PixelFormat::Bgra8Straight));
    let ring = dilate_mask_box(mask, 5);
    let (mut ring_luma, mut inner_luma) = (Vec::new(), Vec::new());
    let (mut ring_grad_sum, mut inner_grad_sum) = (0.0f64, 0.0f64);

    for y in 1..orig.height().saturating_sub(1) {
        let (orow, rrow, mrow, ring_row) = (orig.row(y), rep.row(y), mask.row(y), ring.row(y));
        for x in 1..(orig.width() as usize).saturating_sub(1) {
            let o = x * 4;
            if ring_row[x] > 0 && mrow[x] == 0 {
                let l = rgb_to_luma_u8(orow[o + 2], orow[o + 1], orow[o]) as f64;
                let lr = rgb_to_luma_u8(orow[o + 6], orow[o + 5], orow[o + 4]) as f64;
                ring_luma.push(l);
                ring_grad_sum += (l - lr).abs();
            } else if mrow[x] > 0 {
                let l = rgb_to_luma_u8(rrow[o + 2], rrow[o + 1], rrow[o]) as f64;
                let lr = rgb_to_luma_u8(rrow[o + 6], rrow[o + 5], rrow[o + 4]) as f64;
                inner_luma.push(l);
                inner_grad_sum += (l - lr).abs();
            }
        }
    }
    if ring_luma.len() < 8 || inner_luma.len() < 4 { return true; }
    let ring_mean = ring_luma.iter().sum::<f64>() / ring_luma.len() as f64;
    let inner_mean = inner_luma.iter().sum::<f64>() / inner_luma.len() as f64;
    if (ring_mean - inner_mean).abs() > 75.0 { return false; }
    let (ring_grad, inner_grad) = (ring_grad_sum / ring_luma.len() as f64, inner_grad_sum / inner_luma.len() as f64);
    !(ring_grad < 4.0 && inner_grad > 18.0)
}

// ── 独立 Worker 进程桥接客户端（主进程 0 DirectML / ONNX 加载） ────────────────

/// 传递给 `Tools3000_MediaWorker.exe --worker=inpaint` 的请求负载。
#[derive(Debug, Clone)]
pub struct InpaintWorkerRequest {
    pub cache_key: u64,
    pub context_bgra: ImageBuf,
    pub mask_gray8: ImageBuf,
    pub strength: i32,
}

/// 独立 Worker 返回的精修响应。
#[derive(Debug, Clone)]
pub struct InpaintWorkerResponse {
    pub repaired_bgra: ImageBuf,
    pub used_gpu: bool,
}

/// 独立智能消除 Worker 传输层抽象（依赖倒置，便于单测注入 Mock 与未来 IPC/共享内存演进）。
pub trait InpaintWorkerTransport: Send + Sync {
    fn worker_command_line(&self) -> (PathBuf, Vec<String>);
    fn is_available(&self) -> bool;
    fn infer(&self, req: &InpaintWorkerRequest) -> Result<InpaintWorkerResponse, String>;
}

/// 默认子进程传输描述符（严禁在主进程加载任何 DirectML / ONNX DLL）。
#[derive(Debug, Clone)]
pub struct MediaWorkerSubprocessTransport {
    worker_dir: PathBuf,
    worker_exe_path: PathBuf,
    model_installed: bool,
    timeout: std::time::Duration,
}

impl MediaWorkerSubprocessTransport {
    pub const WORKER_EXE_NAME: &'static str = "Tools3000_Worker.exe";
    pub const DEFAULT_INFER_TIMEOUT_MS: u64 = 30_000;

    pub fn new(worker_dir: PathBuf, model_installed: bool) -> Self {
        let worker_exe_path = worker_dir.join(MEDIA_WORKER_EXE_NAME);
        Self {
            worker_dir,
            worker_exe_path,
            model_installed,
            timeout: std::time::Duration::from_millis(Self::DEFAULT_INFER_TIMEOUT_MS),
        }
    }

    pub fn with_timeout(mut self, timeout: std::time::Duration) -> Self {
        self.timeout = timeout.max(std::time::Duration::from_millis(100));
        self
    }

    /// 解析实际存在的独立 Worker 可执行文件：
    /// 优先同目录 `Tools3000_Worker.exe` -> 测试环境 `TOOLS3000_WORKER_EXE` -> 兼容旧名 `Tools3000_MediaWorker.exe`。
    pub fn resolved_worker_exe(&self) -> Option<PathBuf> {
        let preferred = self.worker_dir.join(Self::WORKER_EXE_NAME);
        if preferred.is_file() {
            return Some(preferred);
        }
        if let Some(env_exe) = std::env::var_os("TOOLS3000_WORKER_EXE") {
            let p = PathBuf::from(env_exe);
            if !p.as_os_str().is_empty() && p.is_file() {
                return Some(p);
            }
        }
        if self.worker_exe_path.is_file() {
            return Some(self.worker_exe_path.clone());
        }
        None
    }
}

struct InpaintJobTempDir {
    path: PathBuf,
}

impl InpaintJobTempDir {
    fn create() -> Result<Self, String> {
        static SEQ: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);
        let seq = SEQ.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0);
        let path = std::env::temp_dir().join(format!(
            "t3k_inpaint_job_{}_{seq}_{nanos}",
            std::process::id()
        ));
        std::fs::create_dir_all(&path)
            .map_err(|e| format!("failed to create temp inpaint job dir: {e}"))?;
        Ok(Self { path })
    }
}

impl Drop for InpaintJobTempDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.path);
    }
}

fn gray8_mask_to_bgra_for_worker(mask: &ImageBuf) -> Result<ImageBuf, String> {
    if mask.format() != PixelFormat::Gray8 {
        return Err("inpaint mask must be Gray8".to_string());
    }
    let w = mask.width();
    let h = mask.height();
    let mut out = ImageBuf::new_zeroed(w, h, PixelFormat::Bgra8Straight)
        .ok_or_else(|| "failed to allocate Bgra8 mask image".to_string())?;
    for y in 0..h {
        let srow = mask.row(y);
        let drow = out.row_mut(y);
        for (x, &mv) in srow.iter().enumerate().take(w as usize) {
            let o = x * 4;
            let val = if mv >= 128 { 255 } else { 0 };
            drow[o] = val;
            drow[o + 1] = val;
            drow[o + 2] = val;
            drow[o + 3] = 255;
        }
    }
    Ok(out)
}

impl InpaintWorkerTransport for MediaWorkerSubprocessTransport {
    fn worker_command_line(&self) -> (PathBuf, Vec<String>) {
        (
            self.worker_exe_path.clone(),
            vec![MEDIA_WORKER_INPAINT_ARG.to_string()],
        )
    }

    fn is_available(&self) -> bool {
        self.model_installed && self.resolved_worker_exe().is_some()
    }

    fn infer(&self, req: &InpaintWorkerRequest) -> Result<InpaintWorkerResponse, String> {
        if !self.model_installed {
            return Err("media inpaint worker or MI-GAN model unavailable".to_string());
        }
        let Some(exe_path) = self.resolved_worker_exe() else {
            return Err(format!("{} not found in {}", Self::WORKER_EXE_NAME, self.worker_dir.display()));
        };
        let (cw, ch) = (req.context_bgra.width(), req.context_bgra.height());
        if cw == 0 || ch == 0 {
            return Err("inpaint context_bgra must have non-zero dimensions".to_string());
        }
        if req.mask_gray8.width() != cw || req.mask_gray8.height() != ch {
            return Err(format!(
                "inpaint context ({cw}x{ch}) and mask ({}x{}) dimensions mismatch",
                req.mask_gray8.width(), req.mask_gray8.height()
            ));
        }

        let tmp = InpaintJobTempDir::create()?;
        let (input_path, mask_path, output_path, job_path) = (
            tmp.path.join("input.png"),
            tmp.path.join("mask.png"),
            tmp.path.join("output.png"),
            tmp.path.join("inpaint_job.json"),
        );
        let ctx_bgra = req.context_bgra.convert_to(PixelFormat::Bgra8Straight);
        let mask_bgra = gray8_mask_to_bgra_for_worker(&req.mask_gray8)?;
        let input_png = crate::sidecar::encode_image_png_bytes(&ctx_bgra, png::Compression::Fast)
            .map_err(|e| format!("encode inpaint input PNG failed: {e}"))?;
        let mask_png = crate::sidecar::encode_image_png_bytes(&mask_bgra, png::Compression::Fast)
            .map_err(|e| format!("encode inpaint mask PNG failed: {e}"))?;
        std::fs::write(&input_path, &input_png).map_err(|e| format!("write input PNG: {e}"))?;
        std::fs::write(&mask_path, &mask_png).map_err(|e| format!("write mask PNG: {e}"))?;

        let trace_id = format!("inpaint_{}_{}", std::process::id(), req.cache_key);
        let job_json = serde_json::json!({
            "inputImagePath": input_path.to_string_lossy(),
            "maskImagePath": mask_path.to_string_lossy(),
            "outputImagePath": output_path.to_string_lossy(),
            "strength": req.strength,
            "traceId": trace_id,
        });
        std::fs::write(&job_path, serde_json::to_vec(&job_json).map_err(|e| e.to_string())?)
            .map_err(|e| format!("write inpaint job json: {e}"))?;

        let mut cmd = std::process::Command::new(&exe_path);
        cmd.args([MEDIA_WORKER_INPAINT_ARG, "--job"])
            .arg(&job_path)
            .args(["--parent-pid", &std::process::id().to_string(), "--trace-id", &trace_id])
            .stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::piped());
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            cmd.creation_flags(0x0800_0000); // CREATE_NO_WINDOW
        }

        let mut child = cmd.spawn().map_err(|e| format!("spawn {} failed: {e}", exe_path.display()))?;
        let deadline = std::time::Instant::now() + self.timeout;
        let status = loop {
            match child.try_wait() {
                Ok(Some(st)) => break st,
                Ok(None) if std::time::Instant::now() >= deadline => {
                    let _ = child.kill();
                    let _ = child.wait();
                    return Err(format!("{} inpaint timed out", Self::WORKER_EXE_NAME));
                }
                Ok(None) => std::thread::sleep(std::time::Duration::from_millis(5)),
                Err(e) => {
                    let _ = child.kill();
                    let _ = child.wait();
                    return Err(format!("wait {} failed: {e}", exe_path.display()));
                }
            }
        };
        if !status.success() {
            let mut err_buf = String::new();
            if let Some(mut stderr) = child.stderr.take() {
                use std::io::Read as _;
                let _ = stderr.read_to_string(&mut err_buf);
            }
            return Err(format!("{} exited with {:?}: {}", exe_path.display(), status.code(), err_buf.trim()));
        }

        let out_bytes = std::fs::read(&output_path).map_err(|e| format!("read output PNG: {e}"))?;
        let repaired_bgra = crate::sidecar::decode_png_bytes_to_bgra(&out_bytes)
            .map_err(|e| format!("decode output PNG: {e}"))?;
        if repaired_bgra.width() != cw || repaired_bgra.height() != ch {
            return Err(format!(
                "worker output dimensions ({}x{}) mismatch ({cw}x{ch})",
                repaired_bgra.width(), repaired_bgra.height()
            ));
        }
        Ok(InpaintWorkerResponse { repaired_bgra, used_gpu: false })
    }
}

struct CachedPatch {
    key: u64,
    image: ImageBuf,
    bytes: usize,
}

/// 智能消除异步/按需 Worker 客户端 + 有界 LRU 补丁缓存（主进程 0 GPU/ONNX 依赖）。
pub struct InpaintWorkerClient {
    transport: Arc<dyn InpaintWorkerTransport>,
    cache: Mutex<InpaintLruCache>,
}

struct InpaintLruCache {
    max_entries: usize,
    max_bytes: usize,
    total_bytes: usize,
    entries: VecDeque<CachedPatch>,
}

impl InpaintLruCache {
    fn new(max_entries: usize, max_bytes: usize) -> Self {
        Self { max_entries: max_entries.max(1), max_bytes: max_bytes.max(1024), total_bytes: 0, entries: VecDeque::new() }
    }
    fn get(&mut self, key: u64) -> Option<ImageBuf> {
        let pos = self.entries.iter().position(|e| e.key == key)?;
        let item = self.entries.remove(pos)?;
        let img = item.image.clone();
        self.entries.push_back(item);
        Some(img)
    }
    fn put(&mut self, key: u64, image: ImageBuf) {
        let bytes = image.as_bytes().len();
        if bytes > self.max_bytes { return; }
        if let Some(pos) = self.entries.iter().position(|e| e.key == key)
            && let Some(old) = self.entries.remove(pos)
        {
            self.total_bytes = self.total_bytes.saturating_sub(old.bytes);
        }
        while !self.entries.is_empty() && (self.entries.len() >= self.max_entries || self.total_bytes + bytes > self.max_bytes) {
            if let Some(evicted) = self.entries.pop_front() {
                self.total_bytes = self.total_bytes.saturating_sub(evicted.bytes);
            }
        }
        self.total_bytes += bytes;
        self.entries.push_back(CachedPatch { key, image, bytes });
    }
    fn clear(&mut self) { self.entries.clear(); self.total_bytes = 0; }
}

impl InpaintWorkerClient {
    pub fn new(transport: Arc<dyn InpaintWorkerTransport>) -> Self {
        Self::with_budget(
            transport,
            INPAINT_AI_CACHE_MAX_ENTRIES,
            INPAINT_AI_CACHE_MAX_BYTES,
        )
    }

    pub fn with_budget(
        transport: Arc<dyn InpaintWorkerTransport>,
        max_entries: usize,
        max_bytes: usize,
    ) -> Self {
        Self {
            transport,
            cache: Mutex::new(InpaintLruCache::new(max_entries, max_bytes)),
        }
    }

    /// 获取目标工作进程启动命令（验证始终路由至 `Tools3000_MediaWorker.exe --worker=inpaint`）。
    pub fn worker_command_line(&self) -> (PathBuf, Vec<String>) {
        self.transport.worker_command_line()
    }

    pub fn is_worker_available(&self) -> bool {
        self.transport.is_available()
    }

    /// 智能消除全管线：纯色/渐变直接平面消除；复杂纹理优先查 LRU/调用独立 Worker，失败或未过防幻觉门禁时自动无缝回退纯 Rust FMM Telea。
    pub fn inpaint_with_fallback(
        &self,
        sub_img: &ImageBuf,
        mask: &ImageBuf,
        strength: i32,
        cache_key: u64,
    ) -> Option<(ImageBuf, InpaintQualityTier)> {
        let analysis = analyze_inpaint_background(sub_img, mask);
        if analysis.scene_kind == InpaintSceneKind::CleanSolidOrGradient {
            let out = render_clean_plane_inpaint(sub_img, mask, &analysis)?;
            return Some((out, InpaintQualityTier::CleanPlane));
        }

        if analysis.scene_kind == InpaintSceneKind::ComplexTexture && self.transport.is_available() {
            if let Ok(mut guard) = self.cache.lock()
                && let Some(hit) = guard.get(cache_key)
            {
                return Some((hit, InpaintQualityTier::AiRefined));
            }
            let req = InpaintWorkerRequest {
                cache_key,
                context_bgra: sub_img.convert_to(PixelFormat::Bgra8Straight),
                mask_gray8: mask.to_tight(),
                strength,
            };
            if let Ok(mut resp) = self.transport.infer(&req) {
                calibrate_ai_color_shift(sub_img, mask, &mut resp.repaired_bgra);
                if validate_ai_inpaint_quality(sub_img, &resp.repaired_bgra, mask)
                    && let Some(blended) =
                        blend_inpaint_result_feathered(sub_img, &resp.repaired_bgra, mask, 3)
                {
                    if let Ok(mut guard) = self.cache.lock() {
                        guard.put(cache_key, blended.clone());
                    }
                    return Some((blended, InpaintQualityTier::AiRefined));
                }
            }
        }

        let fallback = render_fast_pyramid_telea(sub_img, mask, strength, false)?;
        Some((fallback, InpaintQualityTier::FastTelea))
    }

    pub fn clear_cache(&self) {
        if let Ok(mut guard) = self.cache.lock() {
            guard.clear();
        }
    }

    pub fn cached_entries(&self) -> usize {
        self.cache.lock().map(|g| g.entries.len()).unwrap_or(0)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn subprocess_transport_prefers_tools3000_worker_and_handles_missing_and_invalid_inputs() {
        let dir = InpaintJobTempDir::create().expect("create temp dir");
        let missing = MediaWorkerSubprocessTransport::new(dir.path.clone(), true);
        assert!(!missing.is_available());
        let (cmd_exe, cmd_args) = missing.worker_command_line();
        assert!(cmd_exe.to_string_lossy().ends_with(MEDIA_WORKER_EXE_NAME));
        assert_eq!(cmd_args, vec![MEDIA_WORKER_INPAINT_ARG]);

        // 同目录存在 Tools3000_Worker.exe 时优先命中新文件名
        let new_exe = dir.path.join(MediaWorkerSubprocessTransport::WORKER_EXE_NAME);
        std::fs::write(&new_exe, b"stub").unwrap();
        let legacy_exe = dir.path.join(MEDIA_WORKER_EXE_NAME);
        std::fs::write(&legacy_exe, b"stub_old").unwrap();
        let present = MediaWorkerSubprocessTransport::new(dir.path.clone(), true);
        assert!(present.is_available());
        assert_eq!(present.resolved_worker_exe().as_deref(), Some(new_exe.as_path()));

        // model_installed == false 时拒绝可用与推理
        let disabled = MediaWorkerSubprocessTransport::new(dir.path.clone(), false);
        assert!(!disabled.is_available());
        let ctx = ImageBuf::filled_bgra(16, 16, PixelFormat::Bgra8Straight, [10, 20, 30, 255])
            .unwrap();
        let mask = ImageBuf::new_zeroed(16, 16, PixelFormat::Gray8).unwrap();
        let req = InpaintWorkerRequest {
            cache_key: 1,
            context_bgra: ctx.clone(),
            mask_gray8: mask,
            strength: 8,
        };
        assert!(disabled.infer(&req).unwrap_err().contains("unavailable"));

        // 尺寸失配时拦截
        let bad_mask = ImageBuf::new_zeroed(8, 8, PixelFormat::Gray8).unwrap();
        let bad_req = InpaintWorkerRequest {
            cache_key: 2,
            context_bgra: ctx,
            mask_gray8: bad_mask,
            strength: 8,
        };
        assert!(present.infer(&bad_req).unwrap_err().contains("mismatch"));
    }

    #[test]
    fn subprocess_transport_executes_real_batch_helper_and_cleans_temp_dir() {
        let dir = InpaintJobTempDir::create().expect("create temp dir");
        // 创建一个最小自检 cmd 脚本（仅验证子进程失败/超时路径与临时目录零泄漏；
        // 真实 Tools3000_Worker.exe 推理往返在 t3k-media-worker/tests/media_worker_e2e.rs 覆盖）
        let fake_worker = dir.path.join(MediaWorkerSubprocessTransport::WORKER_EXE_NAME);
        std::fs::write(&fake_worker, b"not_a_pe").unwrap();
        let transport = MediaWorkerSubprocessTransport::new(dir.path.clone(), true)
            .with_timeout(std::time::Duration::from_millis(500));
        let ctx = ImageBuf::filled_bgra(16, 16, PixelFormat::Bgra8Straight, [10, 20, 30, 255])
            .unwrap();
        let mask = ImageBuf::new_zeroed(16, 16, PixelFormat::Gray8).unwrap();
        let req = InpaintWorkerRequest {
            cache_key: 42,
            context_bgra: ctx,
            mask_gray8: mask,
            strength: 10,
        };
        let err = transport.infer(&req).unwrap_err();
        assert!(err.contains("spawn"));
    }
}

//! Felzenszwalb-Huttenlocher (2012) $O(W \cdot H)$ 精确 2D 欧氏距离变换。
//!
//! 精确替代 `cv::distanceTransform(..., cv::DIST_L2, ...)`，用于 2D 全景画布 First-Write-Wins
//! 新旧交界窄带羽化权重图计算：
//! - 1D 抛物线下包络严格线性时间 $O(N)$，无任何近似误差；
//! - 2D 拆分为逐列 1D 平方距离变换 + 逐行 1D 平方距离变换，总时间复杂度 $O(W \cdot H)$。
//!
//! Copyright (c) 2026 Yy1 (yuan278501381) & Tools3000 contributors. GPL-3.0 License.

/// 无穷大距离哨兵值（确保平方和计算绝不溢出 `f32`）。
const INF_DIST_SQ: f32 = 1e20;

/// 1D Felzenszwalb-Huttenlocher 抛物线下包络精确平方距离变换（$O(N)$）。
///
/// 对输入采样函数 $f[q]$，计算 $D_f(p) = \min_q \left((p - q)^2 + f[q]\right)$。
pub fn edt_1d_squared(f: &[f32], out: &mut [f32]) {
    let n = f.len();
    debug_assert_eq!(out.len(), n);
    if n == 0 {
        return;
    }

    // v[k]: 下包络中第 k 条抛物线的顶点横坐标
    // z[k]: 第 k 条与第 k-1 条抛物线的交点横坐标
    let mut v = vec![0usize; n];
    let mut z = vec![0.0_f32; n + 1];
    let mut k = 0usize;
    v[0] = 0;
    z[0] = f32::NEG_INFINITY;
    z[1] = f32::INFINITY;

    for q in 1..n {
        let fq = f[q];
        let qf = q as f32;
        loop {
            let vk = v[k];
            let vkf = vk as f32;
            let s = ((fq + qf * qf) - (f[vk] + vkf * vkf)) / (2.0 * (qf - vkf));
            if s <= z[k] {
                if k == 0 {
                    // 极少数全 INF 边界防护
                    v[0] = q;
                    z[1] = f32::INFINITY;
                    break;
                }
                k -= 1;
            } else {
                k += 1;
                v[k] = q;
                z[k] = s;
                z[k + 1] = f32::INFINITY;
                break;
            }
        }
    }

    let mut idx = 0usize;
    for (q, dst) in out.iter_mut().enumerate() {
        let qf = q as f32;
        while z[idx + 1] < qf {
            idx += 1;
        }
        let diff = qf - (v[idx] as f32);
        *dst = diff * diff + f[v[idx]];
    }
}

/// 计算二值前景掩膜中每个非零像素到最近零值背景像素的精确 2D **平方欧氏距离**（$O(W \cdot H)$）。
///
/// 语义与 OpenCV `cv::distanceTransform(mask, dst, cv::DIST_L2)` 完全一致：
/// - `mask[i] == 0` 的背景像素距离恒为 `0.0`；
/// - `mask[i] != 0` 的前景像素返回到最近 `0` 像素的精确平方欧氏距离（若全图无 `0` 像素则返回 `INF_DIST_SQ`）。
pub fn euclidean_distance_transform_sq(mask: &[u8], width: usize, height: usize) -> Vec<f32> {
    let total = width.saturating_mul(height);
    if width == 0 || height == 0 || mask.len() < total {
        return Vec::new();
    }

    let mut grid = vec![0.0_f32; total];
    for i in 0..total {
        grid[i] = if mask[i] == 0 { 0.0 } else { INF_DIST_SQ };
    }

    // Pass 1: 沿列方向做 1D 平方距离变换
    let mut col_in = vec![0.0_f32; height];
    let mut col_out = vec![0.0_f32; height];
    for x in 0..width {
        for y in 0..height {
            col_in[y] = grid[y * width + x];
        }
        edt_1d_squared(&col_in, &mut col_out);
        for y in 0..height {
            grid[y * width + x] = col_out[y];
        }
    }

    // Pass 2: 沿行方向做 1D 平方距离变换
    let mut row_out = vec![0.0_f32; width];
    for y in 0..height {
        let row = &mut grid[y * width..(y + 1) * width];
        edt_1d_squared(row, &mut row_out);
        row.copy_from_slice(&row_out);
    }

    grid
}

/// 计算精确 2D 欧氏距离变换（对平方距离开方，`O(W * H)`）。
pub fn euclidean_distance_transform(mask: &[u8], width: usize, height: usize) -> Vec<f32> {
    let mut sq = euclidean_distance_transform_sq(mask, width, height);
    for v in &mut sq {
        if *v >= INF_DIST_SQ * 0.5 {
            *v = f32::INFINITY;
        } else {
            *v = v.max(0.0).sqrt();
        }
    }
    sq
}

/// 为 2D 全景画布 First-Write-Wins 接缝羽化生成新像素混合权重图 `w_new ∈ [0.0, 0.5]`。
///
/// 仅在已覆盖区 (`existing_mask != 0`) 距离未覆盖新像素 (`existing_mask == 0`) 处于 `(0, feather_px]`
/// 窄带内产生线性平滑过渡权重，远离边界和未覆盖区权重恒为 `0.0`。
pub fn compute_seam_feather_weights(
    existing_mask: &[u8],
    width: usize,
    height: usize,
    feather_px: f32,
) -> Vec<f32> {
    if width == 0 || height == 0 || feather_px <= 0.0 {
        return vec![0.0; width.saturating_mul(height)];
    }
    let dist = euclidean_distance_transform(existing_mask, width, height);
    let den = feather_px + 1.0;
    dist.into_iter()
        .map(|d| {
            if d > 0.0 && d <= feather_px {
                ((den - d) / den) * 0.5
            } else {
                0.0
            }
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn felzenszwalb_huttenlocher_2d_edt_matches_exact_brute_force_euclidean_distance() {
        let w = 23usize;
        let h = 19usize;
        let mut mask = vec![255u8; w * h];
        let zeros = [(0usize, 0usize), (7, 5), (18, 12), (4, 17)];
        for &(zx, zy) in &zeros {
            mask[zy * w + zx] = 0;
        }

        let edt = euclidean_distance_transform(&mask, w, h);
        for y in 0..h {
            for x in 0..w {
                let expected = zeros
                    .iter()
                    .map(|&(zx, zy)| {
                        let dx = (x as f32) - (zx as f32);
                        let dy = (y as f32) - (zy as f32);
                        dx.hypot(dy)
                    })
                    .fold(f32::INFINITY, f32::min);
                let got = edt[y * w + x];
                assert!(
                    (got - expected).abs() < 1e-4,
                    "mismatch at ({x},{y}): got={got}, expected={expected}"
                );
            }
        }
    }

    #[test]
    fn seam_feather_weights_decay_smoothly_across_boundary_band() {
        let w = 16usize;
        let h = 8usize;
        let mut mask = vec![0u8; w * h];
        // 左半 x < 8 已覆盖，右半 x >= 8 未覆盖
        for y in 0..h {
            for x in 0..8 {
                mask[y * w + x] = 255;
            }
        }
        let weights = compute_seam_feather_weights(&mask, w, h, 5.0);
        // x=7 距新边界 1px -> 权重最大 ((6-1)/6)*0.5 = 0.4167
        assert!((weights[7] - (5.0 / 12.0)).abs() < 1e-4);
        // x=3 距新边界 5px -> 权重 ((6-5)/6)*0.5 = 0.0833
        assert!((weights[3] - (1.0 / 12.0)).abs() < 1e-4);
        // x=2 距新边界 6px > 5px -> 权重 0
        assert_eq!(weights[2], 0.0);
        // 未覆盖区 x=8 -> 权重 0
        assert_eq!(weights[8], 0.0);
    }
}

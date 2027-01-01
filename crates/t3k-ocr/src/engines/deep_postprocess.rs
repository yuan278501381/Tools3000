//! 纯 Rust DBNet 检测后处理 + 3×3 透视拉平 + SVTR CTC Greedy 解码 + 二阶疑难行精修路由（彻底零 OpenCV）。
//!
//! 核心算法全栈纯 Rust 实现：
//! 1. 96×320 合成高对比度 Canary 自检图渲染 (`build_synthetic_ocr_canary_image`) 与概率图/CTC 校验；
//! 2. DBNet 8 邻域连通域标记 + Andrew 单调链凸包 + 旋转卡壳最小外接矩形 + 多边形概率均值打分 +
//!    DBNet Unclip 外扩 (`expand = max(min_side * 0.30, area * unclip_ratio / perimeter)`) + 四点顺时针排序；
//! 3. 纯 Rust 8×8 主元高斯消元求解 3×3 透视单应性矩阵 + 双线性透视变换拉平 + 竖排 90° 逆时针旋转；
//! 4. SVTR / CRNN CTC Greedy 解码（含 Softmax `> 0.5` 早停加速）+ UTF-32 单字符级精确时间步 X 切分 + 逆透视投影；
//! 5. 二阶疑难行精修路由器（`avg_conf < 0.85 || min_char_conf < 0.68` 叠加高均值信噪比门控与 GPU/CPU 条数上限）。

use std::collections::HashMap;

use crate::policy::compute::{DET_PROBE_MIN_PEAK_PROB, is_degenerate_constant_det_prob_map};
use crate::types::{
    CtcDecodeOutput, CtcDecodedChar, DbDetectedQuad, DetProbMapDiagnostics, OcrImage,
    OcrPixelFormat, PixelRect, Point2f, build_proportional_char_boxes, count_utf8_codepoints,
    split_utf8_codepoints,
};

pub const DET_BINARY_THRESH: f32 = 0.28;
pub const DET_BOX_SCORE_THRESH: f32 = 0.50;
pub const DET_UNCLIP_RATIO: f32 = 1.65;
pub const DET_MIN_BOX_SIDE_PX: f32 = 3.0;
pub const DET_MAX_CANDIDATES: usize = 1000;

/// 二阶高精度精修门控常量（与 C++ `DeepOcrConstants` 1:1 锁定）。
pub const SERVER_REFINE_AVG_CONF_THRESH: f32 = 0.85;
pub const SERVER_REFINE_MIN_CHAR_CONF_THRESH: f32 = 0.68;
pub const SERVER_REFINE_HIGH_AVG_SKIP_LOW_CHAR_THRESH: f32 = 0.94;
pub const SERVER_REFINE_EXTREME_MIN_CHAR_CONF_THRESH: f32 = 0.45;
pub const SERVER_REFINE_SHORT_LINE_CONF_THRESH: f32 = 0.88;
pub const SERVER_REFINE_MAX_PIECES_GPU: usize = 12;
pub const SERVER_REFINE_MAX_PIECES_CPU: usize = 6;

/// 提取 DBNet 概率图健康诊断快照（空/NaN/Inf/min/max/mean/前景像素数）。
pub fn analyze_det_probability_map(
    prob_map: &[f32],
    width: usize,
    height: usize,
    binary_thresh: f32,
) -> DetProbMapDiagnostics {
    let total = width.saturating_mul(height);
    if total == 0 || prob_map.len() < total {
        return DetProbMapDiagnostics::default();
    }
    let mut min_v = f32::MAX;
    let mut max_v = f32::MIN;
    let mut sum = 0.0f64;
    let mut above = 0usize;

    for &v in &prob_map[..total] {
        if !v.is_finite() {
            return DetProbMapDiagnostics {
                is_empty: false,
                has_non_finite: true,
                total_pixels: total,
                ..Default::default()
            };
        }
        min_v = min_v.min(v);
        max_v = max_v.max(v);
        sum += v as f64;
        if v >= binary_thresh {
            above += 1;
        }
    }
    DetProbMapDiagnostics {
        is_empty: false,
        has_non_finite: false,
        min_val: min_v,
        max_val: max_v,
        mean_val: (sum / (total as f64)) as f32,
        total_pixels: total,
        above_binary_thresh_pixels: above,
    }
}

/// 校验自检探针 DBNet 概率图是否有限、非恒定且具备有效文字响应峰值。
pub fn validate_det_probe_probability_map(
    prob_map: &[f32],
    width: usize,
    height: usize,
) -> Result<f32, String> {
    let diag = analyze_det_probability_map(prob_map, width, height, DET_BINARY_THRESH);
    if diag.is_empty {
        return Err("det_prob_empty_or_bad_shape".to_string());
    }
    if diag.has_non_finite {
        return Err("det_prob_non_finite".to_string());
    }
    if diag.max_val < DET_PROBE_MIN_PEAK_PROB {
        return Err(format!(
            "det_prob_peak_too_low={:.4}(min={:.4},mean={:.4})",
            diag.max_val, diag.min_val, diag.mean_val
        ));
    }
    if is_degenerate_constant_det_prob_map(&diag) {
        return Err(format!(
            "det_prob_constant_map={:.4}(min={:.4},max={:.4})",
            diag.mean_val, diag.min_val, diag.max_val
        ));
    }
    Ok(diag.max_val)
}

/// 校验自检探针 CTC 识别输出是否成功解码出有效非空白字符。
pub fn validate_rec_probe_decoded_output(decoded: &CtcDecodeOutput) -> Result<(), String> {
    let non_space = decoded
        .chars
        .iter()
        .filter(|c| !c.utf8_char.is_empty() && c.utf8_char != " " && c.utf8_char != "\t")
        .count();
    if non_space < 2 {
        return Err(format!("rec_decoded_too_short={non_space}"));
    }
    if !decoded.confidence.is_finite() || decoded.confidence < 0.30 {
        return Err(format!("rec_low_confidence={:.3}", decoded.confidence));
    }
    Ok(())
}

/// 构建 96×320 高对比度合成文字 Canary 自检图（纯 Rust 5×7 点阵放大渲染 `"TOOLS 2026"`，宽高均 32 对齐）。
pub fn build_synthetic_ocr_canary_image() -> OcrImage {
    const GLYPHS: &[(char, [u8; 7])] = &[
        ('T', [0b11111, 0b00100, 0b00100, 0b00100, 0b00100, 0b00100, 0b00100]),
        ('O', [0b01110, 0b10001, 0b10001, 0b10001, 0b10001, 0b10001, 0b01110]),
        ('L', [0b10000, 0b10000, 0b10000, 0b10000, 0b10000, 0b10000, 0b11111]),
        ('S', [0b01111, 0b10000, 0b10000, 0b01110, 0b00001, 0b00001, 0b11110]),
        ('2', [0b01110, 0b10001, 0b00001, 0b00110, 0b01000, 0b10000, 0b11111]),
        ('0', [0b01110, 0b10001, 0b10011, 0b10101, 0b11001, 0b10001, 0b01110]),
        ('6', [0b01110, 0b10000, 0b10000, 0b11110, 0b10001, 0b10001, 0b01110]),
        (' ', [0; 7]),
    ];

    let mut img = OcrImage::filled(320, 96, OcrPixelFormat::Bgr8, [255, 255, 255, 255])
        .expect("96x320 canary");
    let text = "TOOLS 2026";
    let scale = 4u32;
    let mut cursor_x = 24u32;
    let origin_y = 32u32;

    for ch in text.chars() {
        if let Some((_, rows)) = GLYPHS.iter().find(|(c, _)| *c == ch) {
            for (ry, &bits) in rows.iter().enumerate() {
                for rx in 0..5u32 {
                    if (bits >> (4 - rx)) & 1 != 0 {
                        for dy in 0..scale {
                            for dx in 0..scale {
                                let px = cursor_x + rx * scale + dx;
                                let py = origin_y + (ry as u32) * scale + dy;
                                if px < img.width && py < img.height {
                                    img.set_pixel(px, py, &[18, 18, 18]);
                                }
                            }
                        }
                    }
                }
            }
        }
        cursor_x += if ch == ' ' { 16 } else { 27 };
    }
    img
}

/// 将任意四点按顺时针序规范排列为 `[TL, TR, BR, BL]`。
pub fn order_quad_points_clockwise(raw: [Point2f; 4]) -> [Point2f; 4] {
    let mut pts = raw;
    pts.sort_by(|a, b| a.x.total_cmp(&b.x).then_with(|| a.y.total_cmp(&b.y)));
    let (tl, bl) = if pts[0].y <= pts[1].y {
        (pts[0], pts[1])
    } else {
        (pts[1], pts[0])
    };
    let (tr, br) = if pts[2].y <= pts[3].y {
        (pts[2], pts[3])
    } else {
        (pts[3], pts[2])
    };
    [tl, tr, br, bl]
}

fn cross_2d(o: Point2f, a: Point2f, b: Point2f) -> f32 {
    (a.x - o.x) * (b.y - o.y) - (a.y - o.y) * (b.x - o.x)
}

/// Andrew 单调链凸包（`O(n log n)`，返回逆时针凸包顶点序列）。
fn convex_hull(mut pts: Vec<Point2f>) -> Vec<Point2f> {
    if pts.len() <= 2 {
        return pts;
    }
    pts.sort_by(|a, b| a.x.total_cmp(&b.x).then_with(|| a.y.total_cmp(&b.y)));
    pts.dedup_by(|a, b| (a.x - b.x).abs() < 1e-4 && (a.y - b.y).abs() < 1e-4);
    if pts.len() <= 2 {
        return pts;
    }

    let mut lower: Vec<Point2f> = Vec::with_capacity(pts.len());
    for &p in &pts {
        while lower.len() >= 2 && cross_2d(lower[lower.len() - 2], lower[lower.len() - 1], p) <= 0.0
        {
            lower.pop();
        }
        lower.push(p);
    }
    let mut upper: Vec<Point2f> = Vec::with_capacity(pts.len());
    for &p in pts.iter().rev() {
        while upper.len() >= 2 && cross_2d(upper[upper.len() - 2], upper[upper.len() - 1], p) <= 0.0
        {
            upper.pop();
        }
        upper.push(p);
    }
    lower.pop();
    upper.pop();
    lower.extend(upper);
    lower
}

#[derive(Clone, Copy)]
struct MinAreaRect {
    center: Point2f,
    axis_u: Point2f,
    axis_v: Point2f,
    width: f32,
    height: f32,
}

impl MinAreaRect {
    fn corners_expanded(&self, expand_dist: f32) -> [Point2f; 4] {
        let hw = self.width * 0.5 + expand_dist;
        let hh = self.height * 0.5 + expand_dist;
        let mk = |su: f32, sv: f32| Point2f {
            x: self.center.x + self.axis_u.x * (su * hw) + self.axis_v.x * (sv * hh),
            y: self.center.y + self.axis_u.y * (su * hw) + self.axis_v.y * (sv * hh),
        };
        order_quad_points_clockwise([
            mk(-1.0, -1.0),
            mk(1.0, -1.0),
            mk(1.0, 1.0),
            mk(-1.0, 1.0),
        ])
    }
}

/// 旋转最小外接矩形求解（枚举凸包每条边的切向与法向投影）。
fn compute_min_area_rect(hull: &[Point2f]) -> Option<MinAreaRect> {
    if hull.is_empty() {
        return None;
    }
    if hull.len() == 1 {
        return Some(MinAreaRect {
            center: hull[0],
            axis_u: Point2f::new(1.0, 0.0),
            axis_v: Point2f::new(0.0, 1.0),
            width: 1.0,
            height: 1.0,
        });
    }
    let mut best: Option<(f32, MinAreaRect)> = None;
    let m = hull.len();
    for i in 0..m {
        let a = hull[i];
        let b = hull[(i + 1) % m];
        let dx = b.x - a.x;
        let dy = b.y - a.y;
        let len = dx.hypot(dy);
        if len < 1e-5 {
            continue;
        }
        let ux = dx / len;
        let uy = dy / len;
        let vx = -uy;
        let vy = ux;

        let (mut min_u, mut max_u) = (f32::MAX, f32::MIN);
        let (mut min_v, mut max_v) = (f32::MAX, f32::MIN);
        for &p in hull {
            let pu = p.x * ux + p.y * uy;
            let pv = p.x * vx + p.y * vy;
            min_u = min_u.min(pu);
            max_u = max_u.max(pu);
            min_v = min_v.min(pv);
            max_v = max_v.max(pv);
        }
        let w = (max_u - min_u).max(1.0);
        let h = (max_v - min_v).max(1.0);
        let area = w * h;
        if best.is_none_or(|(ba, _)| area < ba) {
            let cu = (min_u + max_u) * 0.5;
            let cv = (min_v + max_v) * 0.5;
            let center = Point2f::new(cu * ux + cv * vx, cu * uy + cv * vy);
            best = Some((
                area,
                MinAreaRect {
                    center,
                    axis_u: Point2f::new(ux, uy),
                    axis_v: Point2f::new(vx, vy),
                    width: w,
                    height: h,
                },
            ));
        }
    }
    best.map(|(_, r)| r)
}

fn polygon_area_and_perimeter(hull: &[Point2f]) -> (f32, f32) {
    if hull.len() < 3 {
        return (1.0, 4.0);
    }
    let mut area2 = 0.0f32;
    let mut perim = 0.0f32;
    for i in 0..hull.len() {
        let p0 = hull[i];
        let p1 = hull[(i + 1) % hull.len()];
        area2 += p0.x * p1.y - p1.x * p0.y;
        perim += p0.dist(p1);
    }
    ((area2.abs() * 0.5).max(1.0), perim.max(1.0))
}

/// 纯 Rust DBNet 概率图后处理：二值化、8 邻域连通域、凸包、旋转最小外接矩形、
/// 连通域均分打分、Unclip 法向外扩与原图坐标反投影。
#[allow(clippy::too_many_arguments)]
pub fn postprocess_db_map(
    prob_map: &[f32],
    map_w: usize,
    map_h: usize,
    orig_width: u32,
    orig_height: u32,
    ratio_w: f32,
    ratio_h: f32,
    binary_thresh: f32,
    box_score_thresh: f32,
    unclip_ratio: f32,
) -> Vec<DbDetectedQuad> {
    let total = map_w.saturating_mul(map_h);
    if total == 0 || prob_map.len() < total || orig_width == 0 || orig_height == 0 {
        return Vec::new();
    }

    // 稀疏检查是否需 Sigmoid 归一化
    let mut needs_sigmoid = false;
    let step_y = (map_h / 8).max(1);
    let step_x = (map_w / 8).max(1);
    'probe: for y in (0..map_h).step_by(step_y) {
        for x in (0..map_w).step_by(step_x) {
            let v = prob_map[y * map_w + x];
            if !(-0.02..=1.02).contains(&v) {
                needs_sigmoid = true;
                break 'probe;
            }
        }
    }

    let prob_val = |idx: usize| -> f32 {
        let v = prob_map[idx];
        if needs_sigmoid {
            1.0 / (1.0 + (-v).exp())
        } else {
            v
        }
    };

    // 8 邻域连通域（Union-Find 两遍扫描）
    let mut labels = vec![0u32; total];
    let mut parent: Vec<u32> = vec![0];
    let find_root = |parent: &mut [u32], mut x: u32| -> u32 {
        while parent[x as usize] != x {
            parent[x as usize] = parent[parent[x as usize] as usize];
            x = parent[x as usize];
        }
        x
    };
    let union = |parent: &mut [u32], a: u32, b: u32| {
        let ra = find_root(parent, a);
        let rb = find_root(parent, b);
        if ra != rb {
            let (lo, hi) = if ra < rb { (ra, rb) } else { (rb, ra) };
            parent[hi as usize] = lo;
        }
    };

    for y in 0..map_h {
        for x in 0..map_w {
            let idx = y * map_w + x;
            if prob_val(idx) < binary_thresh {
                continue;
            }
            let mut nbs = [0u32; 4];
            let mut nb_cnt = 0usize;
            if x > 0 && labels[idx - 1] != 0 {
                nbs[nb_cnt] = labels[idx - 1];
                nb_cnt += 1;
            }
            if y > 0 {
                let up = (y - 1) * map_w + x;
                if x > 0 && labels[up - 1] != 0 {
                    nbs[nb_cnt] = labels[up - 1];
                    nb_cnt += 1;
                }
                if labels[up] != 0 {
                    nbs[nb_cnt] = labels[up];
                    nb_cnt += 1;
                }
                if x + 1 < map_w && labels[up + 1] != 0 {
                    nbs[nb_cnt] = labels[up + 1];
                    nb_cnt += 1;
                }
            }
            if nb_cnt == 0 {
                let next_lbl = parent.len() as u32;
                parent.push(next_lbl);
                labels[idx] = next_lbl;
            } else {
                let mut min_lbl = find_root(&mut parent, nbs[0]);
                for &n in &nbs[1..nb_cnt] {
                    min_lbl = min_lbl.min(find_root(&mut parent, n));
                }
                labels[idx] = min_lbl;
                for &n in &nbs[..nb_cnt] {
                    union(&mut parent, min_lbl, n);
                }
            }
        }
    }

    struct CompAccum {
        prob_sum: f64,
        pixel_count: usize,
        boundary_pts: Vec<Point2f>,
    }
    let mut comps: HashMap<u32, CompAccum> = HashMap::new();
    for y in 0..map_h {
        for x in 0..map_w {
            let idx = y * map_w + x;
            let l = labels[idx];
            if l == 0 {
                continue;
            }
            let root = find_root(&mut parent, l);
            let is_boundary = x == 0
                || y == 0
                || x + 1 == map_w
                || y + 1 == map_h
                || labels[idx - 1] == 0
                || labels[idx + 1] == 0
                || labels[idx - map_w] == 0
                || labels[idx + map_w] == 0;
            let entry = comps.entry(root).or_insert_with(|| CompAccum {
                prob_sum: 0.0,
                pixel_count: 0,
                boundary_pts: Vec::new(),
            });
            entry.prob_sum += prob_val(idx) as f64;
            entry.pixel_count += 1;
            if is_boundary {
                entry.boundary_pts.push(Point2f::new(x as f32, y as f32));
            }
        }
    }

    let safe_rw = if ratio_w > 1e-5 { ratio_w } else { 1.0 };
    let safe_rh = if ratio_h > 1e-5 { ratio_h } else { 1.0 };
    let mut results = Vec::new();

    for comp in comps.into_values().take(DET_MAX_CANDIDATES) {
        if comp.pixel_count < 4 || comp.boundary_pts.len() < 4 {
            continue;
        }
        let score = (comp.prob_sum / (comp.pixel_count as f64)) as f32;
        if score < box_score_thresh {
            continue;
        }
        let hull = convex_hull(comp.boundary_pts);
        if hull.len() < 3 {
            continue;
        }
        let Some(min_rect) = compute_min_area_rect(&hull) else {
            continue;
        };
        let min_side = min_rect.width.min(min_rect.height);
        if min_side < DET_MIN_BOX_SIDE_PX {
            continue;
        }

        let (poly_area, poly_perim) = polygon_area_and_perimeter(&hull);
        let expand_dist = (min_side * 0.30).max((poly_area * unclip_ratio) / poly_perim);
        let mut corners = min_rect.corners_expanded(expand_dist);

        let (mut min_x, mut min_y, mut max_x, mut max_y) = (f32::MAX, f32::MAX, f32::MIN, f32::MIN);
        for pt in &mut corners {
            pt.x = (pt.x / safe_rw).clamp(0.0, orig_width as f32);
            pt.y = (pt.y / safe_rh).clamp(0.0, orig_height as f32);
            min_x = min_x.min(pt.x);
            min_y = min_y.min(pt.y);
            max_x = max_x.max(pt.x);
            max_y = max_y.max(pt.y);
        }
        if (max_x - min_x) < 3.0 || (max_y - min_y) < 3.0 {
            continue;
        }
        results.push(DbDetectedQuad { corners, score });
    }

    results.sort_by(|a, b| {
        let cy_a = (a.corners[0].y + a.corners[2].y) * 0.5;
        let cy_b = (b.corners[0].y + b.corners[2].y) * 0.5;
        let ha = (a.corners[3].y - a.corners[0].y).abs().max(4.0);
        let hb = (b.corners[3].y - b.corners[0].y).abs().max(4.0);
        if (cy_a - cy_b).abs() <= ha.min(hb) * 0.5 {
            a.corners[0].x.total_cmp(&b.corners[0].x)
        } else {
            cy_a.total_cmp(&cy_b)
        }
    });

    results
}

/// 3×3 透视单应性矩阵（行主序，满足 `[x', y', w']^T = H * [x, y, 1]^T`）。
pub type Homography3x3 = [[f64; 3]; 3];

/// 通过 8×8 部分主元高斯消元求解 4 点对应 3×3 透视单应性矩阵（`src -> dst`）。
pub fn solve_homography(src: [Point2f; 4], dst: [Point2f; 4]) -> Option<Homography3x3> {
    let mut a = [[0.0f64; 9]; 8];
    for i in 0..4 {
        let sx = src[i].x as f64;
        let sy = src[i].y as f64;
        let dx = dst[i].x as f64;
        let dy = dst[i].y as f64;

        let r0 = i * 2;
        a[r0] = [sx, sy, 1.0, 0.0, 0.0, 0.0, -dx * sx, -dx * sy, dx];
        let r1 = r0 + 1;
        a[r1] = [0.0, 0.0, 0.0, sx, sy, 1.0, -dy * sx, -dy * sy, dy];
    }

    for col in 0..8 {
        let mut pivot_row = col;
        let mut max_abs = a[col][col].abs();
        for (r, row) in a.iter().enumerate().skip(col + 1) {
            if row[col].abs() > max_abs {
                max_abs = row[col].abs();
                pivot_row = r;
            }
        }
        if max_abs < 1e-12 {
            return None;
        }
        if pivot_row != col {
            a.swap(col, pivot_row);
        }
        let pivot = a[col][col];
        for v in &mut a[col][col..9] {
            *v /= pivot;
        }
        for r in 0..8 {
            if r == col {
                continue;
            }
            let factor = a[r][col];
            if factor.abs() < 1e-15 {
                continue;
            }
            for c in col..9 {
                a[r][c] -= factor * a[col][c];
            }
        }
    }

    Some([
        [a[0][8], a[1][8], a[2][8]],
        [a[3][8], a[4][8], a[5][8]],
        [a[6][8], a[7][8], 1.0],
    ])
}

/// 应用 3×3 透视变换矩阵到二维点。
#[inline]
pub fn apply_homography(h: &Homography3x3, pt: Point2f) -> Point2f {
    let x = pt.x as f64;
    let y = pt.y as f64;
    let w = h[2][0] * x + h[2][1] * y + h[2][2];
    if w.abs() < 1e-12 {
        return Point2f::default();
    }
    let ox = (h[0][0] * x + h[0][1] * y + h[0][2]) / w;
    let oy = (h[1][0] * x + h[1][1] * y + h[1][2]) / w;
    Point2f::new(ox as f32, oy as f32)
}

/// 透视变换拉平结果（附逆透视矩阵 `dst -> src` 与是否经历了竖排 90° 旋转）。
#[derive(Debug, Clone)]
pub struct WarpedQuadCrop {
    pub image: OcrImage,
    pub inverse_homography: Homography3x3,
    pub rotated_vertical: bool,
}

/// 纯 Rust 透视变换裁剪并拉平四点文本框（支持逆透视矩阵反算单字符原图坐标）。
pub fn warp_perspective_quad(image: &OcrImage, quad: [Point2f; 4]) -> Option<WarpedQuadCrop> {
    if image.is_empty() {
        return None;
    }
    let w_top = quad[0].dist(quad[1]);
    let w_bot = quad[3].dist(quad[2]);
    let h_left = quad[0].dist(quad[3]);
    let h_right = quad[1].dist(quad[2]);

    let crop_w = (w_top.max(w_bot).round() as u32).max(4);
    let crop_h = (h_left.max(h_right).round() as u32).max(4);

    let dst_pts = [
        Point2f::new(0.0, 0.0),
        Point2f::new(crop_w as f32, 0.0),
        Point2f::new(crop_w as f32, crop_h as f32),
        Point2f::new(0.0, crop_h as f32),
    ];
    let inv_h = solve_homography(dst_pts, quad)?;

    let mut out = OcrImage::new_zeroed(crop_w, crop_h, image.format)?;
    let ch = image.channels();
    let max_sx = (image.width - 1) as f32;
    let max_sy = (image.height - 1) as f32;

    for dy in 0..crop_h {
        let drow = out.row_mut(dy);
        for dx in 0..crop_w {
            let sp = apply_homography(&inv_h, Point2f::new(dx as f32 + 0.5, dy as f32 + 0.5));
            let fx = (sp.x - 0.5).clamp(0.0, max_sx);
            let fy = (sp.y - 0.5).clamp(0.0, max_sy);
            let x0 = fx.floor() as u32;
            let y0 = fy.floor() as u32;
            let x1 = (x0 + 1).min(image.width - 1);
            let y1 = (y0 + 1).min(image.height - 1);
            let tx = fx - (x0 as f32);
            let ty = fy - (y0 as f32);

            let p00 = image.pixel(x0, y0);
            let p10 = image.pixel(x1, y0);
            let p01 = image.pixel(x0, y1);
            let p11 = image.pixel(x1, y1);
            let dst_px = &mut drow[(dx as usize) * ch..(dx as usize + 1) * ch];
            for c in 0..ch {
                let top = (p00[c] as f32) * (1.0 - tx) + (p10[c] as f32) * tx;
                let bot = (p01[c] as f32) * (1.0 - tx) + (p11[c] as f32) * tx;
                dst_px[c] = (top * (1.0 - ty) + bot * ty).round().clamp(0.0, 255.0) as u8;
            }
        }
    }

    let rotated_vertical = crop_h >= ((crop_w as f32) * 1.5) as u32 && crop_w >= 8;
    let final_img = if rotated_vertical {
        out.rotate_90_ccw()
    } else {
        out
    };

    Some(WarpedQuadCrop {
        image: final_img,
        inverse_homography: inv_h,
        rotated_vertical,
    })
}

/// 纯 Rust SVTR / CRNN CTC Greedy 解码 + UTF-32 单字符级精确时间步 X 区间切分。
///
/// `logits_or_probs` 按行主序排布 `[T, C]`，第 `0` 类固定为 CTC blank。
pub fn decode_ctc_greedy(
    logits_or_probs: &[f32],
    time_steps: usize,
    num_classes: usize,
    dict_keys: &[String],
    valid_width_ratio: f32,
) -> CtcDecodeOutput {
    if time_steps == 0
        || num_classes <= 1
        || logits_or_probs.len() < time_steps.saturating_mul(num_classes)
    {
        return CtcDecodeOutput::default();
    }

    let safe_ratio = valid_width_ratio.clamp(0.05, 1.0);
    let valid_steps = ((time_steps as f32) * safe_ratio).max(1.0);
    let scan_steps = if safe_ratio < 0.99 {
        ((valid_steps.ceil() as usize) + 2).min(time_steps)
    } else {
        time_steps
    };

    // 一次性检测 t=0 是否已为 Softmax 概率分布，开启 `> 0.5` 数学无损早停加速
    let row0 = &logits_or_probs[..num_classes];
    let mut min_v = row0[0];
    let mut sum_v = 0.0f64;
    for &v in row0 {
        min_v = min_v.min(v);
        sum_v += v as f64;
    }
    let is_prob = min_v >= -0.002 && (0.96..=1.04).contains(&sum_v);

    struct RawSpan {
        class_idx: usize,
        start_step: usize,
        end_step: usize,
        peak_step: usize,
        peak_prob: f32,
    }

    let mut spans: Vec<RawSpan> = Vec::new();
    let mut prev_idx = 0usize;

    for t in 0..scan_steps {
        let row = &logits_or_probs[t * num_classes..(t + 1) * num_classes];
        if is_prob && row[0] > 0.50 {
            prev_idx = 0;
            continue;
        }
        let mut best_idx = 0usize;
        let mut best_val = row[0];
        if is_prob {
            for (c, &v) in row.iter().enumerate().skip(1) {
                if v > best_val {
                    best_val = v;
                    best_idx = c;
                    if v > 0.50 {
                        break;
                    }
                }
            }
        } else {
            for (c, &v) in row.iter().enumerate().skip(1) {
                if v > best_val {
                    best_val = v;
                    best_idx = c;
                }
            }
        }

        if best_idx > 0 {
            let prob = if !is_prob && (best_val > 1.001 || row[0] < -0.001) {
                let sum_exp: f64 = row.iter().map(|&v| ((v - best_val) as f64).exp()).sum();
                if sum_exp > 0.0 {
                    (1.0 / sum_exp) as f32
                } else {
                    0.0
                }
            } else {
                best_val
            }
            .clamp(0.0, 1.0);

            if best_idx == prev_idx
                && let Some(back) = spans.last_mut()
            {
                back.end_step = t;
                if prob > back.peak_prob {
                    back.peak_prob = prob;
                    back.peak_step = t;
                }
            } else {
                spans.push(RawSpan {
                    class_idx: best_idx,
                    start_step: t,
                    end_step: t,
                    peak_step: t,
                    peak_prob: prob,
                });
            }
        }
        prev_idx = best_idx;
    }

    if spans.is_empty() {
        return CtcDecodeOutput::default();
    }

    let mut raw_chars: Vec<CtcDecodedChar> = Vec::with_capacity(spans.len());
    let mut prob_sum = 0.0f32;
    for sp in spans {
        let token = if sp.class_idx >= 1 && sp.class_idx <= dict_keys.len() {
            dict_keys[sp.class_idx - 1].clone()
        } else if sp.class_idx == dict_keys.len() + 1 {
            " ".to_string()
        } else {
            continue;
        };
        if token.is_empty() {
            continue;
        }
        prob_sum += sp.peak_prob;
        raw_chars.push(CtcDecodedChar {
            utf8_char: token,
            confidence: sp.peak_prob,
            start_step: sp.start_step,
            peak_step: sp.peak_step,
            end_step: sp.end_step,
            norm_left: 0.0,
            norm_right: 1.0,
        });
    }
    if raw_chars.is_empty() {
        return CtcDecodeOutput::default();
    }

    let n = raw_chars.len();
    let centers: Vec<f32> = raw_chars
        .iter()
        .map(|c| {
            let mid = 0.5 * ((c.start_step + c.end_step) as f32) + 0.5;
            (mid / valid_steps).clamp(0.0, 1.0)
        })
        .collect();

    for i in 0..n {
        let span_half =
            ((raw_chars[i].end_step - raw_chars[i].start_step + 1) as f32) / (2.0 * valid_steps);
        let neighbor_half = if n > 1 {
            if i == 0 {
                (centers[1] - centers[0]) * 0.5
            } else if i + 1 == n {
                (centers[n - 1] - centers[n - 2]) * 0.5
            } else {
                ((centers[i] - centers[i - 1]) + (centers[i + 1] - centers[i])) * 0.25
            }
        } else {
            0.45
        };
        let half_w = span_half.max(neighbor_half.max(0.005));
        let mut left = (centers[i] - half_w).max(0.0);
        let mut right = (centers[i] + half_w).min(1.0);
        if i > 0 {
            left = left.max(0.5 * (centers[i - 1] + centers[i]));
        }
        if i + 1 < n {
            right = right.min(0.5 * (centers[i] + centers[i + 1]));
        }
        if right <= left {
            right = (left + 1.0 / ((n + 1) as f32)).min(1.0);
            if right <= left {
                left = (right - 0.01).max(0.0);
            }
        }
        raw_chars[i].norm_left = left;
        raw_chars[i].norm_right = right;
    }

    // 严格保证 1 个 UTF-32 码点 = 1 个 CtcDecodedChar
    let mut output = CtcDecodeOutput {
        text: String::new(),
        confidence: prob_sum / (raw_chars.len() as f32),
        chars: Vec::with_capacity(raw_chars.len()),
    };
    for rc in raw_chars {
        output.text.push_str(&rc.utf8_char);
        let cps = split_utf8_codepoints(&rc.utf8_char);
        if cps.len() <= 1 {
            output.chars.push(rc);
        } else {
            let span = rc.norm_right - rc.norm_left;
            let k_total = cps.len() as f32;
            for (k, cp) in cps.into_iter().enumerate() {
                let mut sub = rc.clone();
                sub.utf8_char = cp;
                sub.norm_left = rc.norm_left + span * ((k as f32) / k_total);
                sub.norm_right = rc.norm_left + span * (((k + 1) as f32) / k_total);
                output.chars.push(sub);
            }
        }
    }
    output
}

/// 将解码字符的归一化区间经逆透视矩阵映射回原图物理像素包围盒。
#[allow(clippy::too_many_arguments)]
pub fn project_char_spans_to_image(
    line_text: &str,
    decoded_chars: &[CtcDecodedChar],
    crop_width: u32,
    crop_height: u32,
    rotated_180: bool,
    rotated_vertical: bool,
    inverse_homography: Option<&Homography3x3>,
    fallback_line_box: PixelRect,
    max_image_width: i32,
    max_image_height: i32,
) -> Vec<PixelRect> {
    let expected = count_utf8_codepoints(line_text);
    if expected == 0 {
        return Vec::new();
    }
    if decoded_chars.len() != expected || crop_width == 0 || crop_height == 0 {
        return build_proportional_char_boxes(line_text, fallback_line_box);
    }

    let clamp_box = |mut x1: i32, mut y1: i32, mut x2: i32, mut y2: i32| -> PixelRect {
        if max_image_width > 0 && max_image_height > 0 {
            x1 = x1.clamp(0, max_image_width - 1);
            y1 = y1.clamp(0, max_image_height - 1);
            x2 = x2.clamp(x1 + 1, max_image_width);
            y2 = y2.clamp(y1 + 1, max_image_height);
        } else {
            x2 = x2.max(x1 + 1);
            y2 = y2.max(y1 + 1);
        }
        PixelRect::new(x1, y1, x2 - x1, y2 - y1)
    };

    let Some(inv_h) = inverse_homography else {
        if !rotated_vertical && !fallback_line_box.is_empty() {
            let base_left = fallback_line_box.x as f32;
            let span_w = fallback_line_box.width as f32;
            return decoded_chars
                .iter()
                .map(|dc| {
                    let mut u0 = dc.norm_left.clamp(0.0, 1.0);
                    let mut u1 = dc.norm_right.clamp(u0, 1.0);
                    if rotated_180 {
                        let nu0 = 1.0 - u1;
                        let nu1 = 1.0 - u0;
                        u0 = nu0;
                        u1 = nu1;
                    }
                    let rx1 = (base_left + u0 * span_w).floor() as i32;
                    let rx2 = (base_left + u1 * span_w).ceil() as i32;
                    clamp_box(rx1, fallback_line_box.y, rx2, fallback_line_box.bottom())
                })
                .collect();
        }
        return build_proportional_char_boxes(line_text, fallback_line_box);
    };

    let unrot_w = if rotated_vertical {
        crop_height as f32
    } else {
        crop_width as f32
    };
    let unrot_h = if rotated_vertical {
        crop_width as f32
    } else {
        crop_height as f32
    };

    decoded_chars
        .iter()
        .map(|dc| {
            let mut u0 = dc.norm_left.clamp(0.0, 1.0);
            let mut u1 = dc.norm_right.clamp(u0, 1.0);
            if rotated_180 {
                let nu0 = 1.0 - u1;
                let nu1 = 1.0 - u0;
                u0 = nu0;
                u1 = nu1;
            }
            let local_pts = if rotated_vertical {
                // 逆时针 90° 旋转前的原正交框坐标还原
                [
                    Point2f::new(0.0, (1.0 - u1) * unrot_h),
                    Point2f::new(unrot_w, (1.0 - u1) * unrot_h),
                    Point2f::new(unrot_w, (1.0 - u0) * unrot_h),
                    Point2f::new(0.0, (1.0 - u0) * unrot_h),
                ]
            } else {
                [
                    Point2f::new(u0 * unrot_w, 0.0),
                    Point2f::new(u1 * unrot_w, 0.0),
                    Point2f::new(u1 * unrot_w, unrot_h),
                    Point2f::new(u0 * unrot_w, unrot_h),
                ]
            };
            let (mut x1, mut y1, mut x2, mut y2) = (f32::MAX, f32::MAX, f32::MIN, f32::MIN);
            for p in local_pts {
                let mapped = apply_homography(inv_h, p);
                x1 = x1.min(mapped.x);
                y1 = y1.min(mapped.y);
                x2 = x2.max(mapped.x);
                y2 = y2.max(mapped.y);
            }
            clamp_box(
                x1.floor() as i32,
                y1.floor() as i32,
                x2.ceil() as i32,
                y2.ceil() as i32,
            )
        })
        .collect()
}

/// 判断单行识别结果是否应进入二阶高精度 Server / Medium 模型精修队列。
pub fn should_route_line_to_server_refine(decoded: &CtcDecodeOutput) -> bool {
    if decoded.chars.is_empty() {
        return false;
    }
    let min_char_conf = decoded
        .chars
        .iter()
        .map(|c| c.confidence)
        .fold(1.0f32, f32::min);
    let low_avg = decoded.confidence < SERVER_REFINE_AVG_CONF_THRESH;
    let low_char = min_char_conf < SERVER_REFINE_MIN_CHAR_CONF_THRESH
        && (decoded.confidence < SERVER_REFINE_HIGH_AVG_SKIP_LOW_CHAR_THRESH
            || min_char_conf < SERVER_REFINE_EXTREME_MIN_CHAR_CONF_THRESH);
    let short_uncertain =
        decoded.chars.len() <= 2 && decoded.confidence < SERVER_REFINE_SHORT_LINE_CONF_THRESH;
    low_avg || low_char || short_uncertain
}

/// 从整页识别结果中按置信度优先级挑选二阶精修候选索引（遵守 GPU 12 条 / CPU 6 条预算上限）。
pub fn select_server_refine_candidates(
    lines: &[CtcDecodeOutput],
    using_gpu: bool,
) -> Vec<usize> {
    let max_pieces = if using_gpu {
        SERVER_REFINE_MAX_PIECES_GPU
    } else {
        SERVER_REFINE_MAX_PIECES_CPU
    };
    let mut cands: Vec<(usize, f32)> = lines
        .iter()
        .enumerate()
        .filter(|(_, d)| should_route_line_to_server_refine(d))
        .map(|(i, d)| (i, d.confidence))
        .collect();
    cands.sort_by(|a, b| a.1.total_cmp(&b.1));
    cands.truncate(max_pieces);
    cands.into_iter().map(|(i, _)| i).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::policy::compute::has_strong_text_like_edge_contrast;

    #[test]
    fn canary_image_passes_strong_text_contrast_check() {
        let canary = build_synthetic_ocr_canary_image();
        assert_eq!(canary.width, 320);
        assert_eq!(canary.height, 96);
        assert!(has_strong_text_like_edge_contrast(&canary));
    }

    #[test]
    fn dbnet_postprocess_detects_and_unclips_synthetic_text_blob() {
        // 160x80 概率图，中间 (30..110, 28..44) 写入 0.92 概率高响应矩形
        let (w, h) = (160usize, 80usize);
        let mut prob = vec![0.02f32; w * h];
        for y in 28..44 {
            for x in 30..110 {
                prob[y * w + x] = 0.92;
            }
        }
        assert!(validate_det_probe_probability_map(&prob, w, h).is_ok());

        let quads = postprocess_db_map(
            &prob,
            w,
            h,
            320,
            160,
            0.5,
            0.5,
            DET_BINARY_THRESH,
            DET_BOX_SCORE_THRESH,
            DET_UNCLIP_RATIO,
        );
        assert_eq!(quads.len(), 1);
        let q = quads[0];
        assert!(q.score > 0.85);
        // Unclip 外扩后，映射回 320x160 原图应比原始 (60..220, 56..88) 更宽更高
        assert!(q.corners[0].x < 60.0);
        assert!(q.corners[1].x > 220.0);
        assert!(q.corners[0].y < 56.0);
        assert!(q.corners[2].y > 88.0);
    }

    #[test]
    fn perspective_homography_and_warp_recovers_quad_and_projects_chars() {
        let mut img = OcrImage::filled(200, 100, OcrPixelFormat::Gray8, [240, 0, 0, 0]).unwrap();
        // 在 (40..140, 30..60) 填充暗色条带
        for y in 30..60 {
            for x in 40..140 {
                img.set_pixel(x, y, &[30]);
            }
        }
        let quad = [
            Point2f::new(40.0, 30.0),
            Point2f::new(140.0, 30.0),
            Point2f::new(140.0, 60.0),
            Point2f::new(40.0, 60.0),
        ];
        let warped = warp_perspective_quad(&img, quad).expect("warp should succeed");
        assert_eq!(warped.image.width, 100);
        assert_eq!(warped.image.height, 30);
        assert!(!warped.rotated_vertical);
        assert_eq!(warped.image.pixel(50, 15)[0], 30);

        // 构造 CTC 字符区间并逆透视投影回原图
        let dict = vec!["A".into(), "B".into()];
        let mut probs = vec![0.0f32; 8 * 3];
        // t=1,2 -> 'A' (class 1), t=5,6 -> 'B' (class 2), 其余 blank (class 0)
        for t in 0..8 {
            let cls = match t {
                1 | 2 => 1,
                5 | 6 => 2,
                _ => 0,
            };
            probs[t * 3 + cls] = 0.96;
            probs[t * 3 + ((cls + 1) % 3)] = 0.04;
        }
        let dec = decode_ctc_greedy(&probs, 8, 3, &dict, 1.0);
        assert_eq!(dec.text, "AB");
        assert_eq!(dec.chars.len(), 2);
        assert!(validate_rec_probe_decoded_output(&dec).is_ok());

        let char_boxes = project_char_spans_to_image(
            &dec.text,
            &dec.chars,
            warped.image.width,
            warped.image.height,
            false,
            warped.rotated_vertical,
            Some(&warped.inverse_homography),
            PixelRect::new(40, 30, 100, 30),
            200,
            100,
        );
        assert_eq!(char_boxes.len(), 2);
        assert!(char_boxes[0].x >= 40 && char_boxes[0].right() <= char_boxes[1].right());
        assert!(char_boxes[1].x >= char_boxes[0].x);
    }

    #[test]
    fn second_stage_server_refine_routing_rules() {
        let mk = |avg: f32, mins: &[f32]| CtcDecodeOutput {
            text: "x".repeat(mins.len()),
            confidence: avg,
            chars: mins
                .iter()
                .map(|&c| CtcDecodedChar {
                    utf8_char: "x".into(),
                    confidence: c,
                    ..Default::default()
                })
                .collect(),
        };
        // avg < 0.85 -> 进精修
        assert!(should_route_line_to_server_refine(&mk(0.82, &[0.85, 0.80, 0.81])));
        // min_char < 0.68 且 avg < 0.94 -> 进精修
        assert!(should_route_line_to_server_refine(&mk(0.90, &[0.95, 0.65, 0.98])));
        // 高信噪比门控：avg >= 0.94 且 min_char >= 0.45 -> 跳过精修防打扰
        assert!(!should_route_line_to_server_refine(&mk(0.96, &[0.98, 0.60, 0.99])));
        // 但若极低字符 < 0.45，即便 avg >= 0.94 也进精修
        assert!(should_route_line_to_server_refine(&mk(0.95, &[0.99, 0.40, 0.99])));

        let batch = vec![
            mk(0.96, &[0.98, 0.95, 0.97]),
            mk(0.70, &[0.70, 0.70, 0.70]),
            mk(0.55, &[0.55, 0.55, 0.55]),
        ];
        // 置信度越低优先级越靠前
        assert_eq!(select_server_refine_candidates(&batch, true), vec![2, 1]);
    }
}

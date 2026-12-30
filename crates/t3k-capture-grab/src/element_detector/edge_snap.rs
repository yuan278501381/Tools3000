//! 纯 Rust 零 OpenCV 冻屏边缘吸附器 & 3x3 Sobel/Canny + 形态学闭运算视觉卡片探测器。
//!
//! 完全替代传统 OpenCV `Canny` / `morphologyEx` / `findContours` 路径，直接基于 `t3k_graphics::ImageBuf` 运行，
//! 支持 x64 与 ARM64 跨架构且零外部原生库依赖。

use std::collections::VecDeque;

use t3k_graphics::{
    ImageBuf, PixelFormat, RectI, gaussian_blur_separable, resize_area, rgb_to_luma_u8,
};

pub const EDGE_SNAP_MIN_RECT_WIDTH_PX: i32 = 48;
pub const EDGE_SNAP_MIN_RECT_HEIGHT_PX: i32 = 36;
pub const EDGE_SNAP_MAX_TOP_AREA_PERCENT: i64 = 70;
pub const EDGE_SNAP_MAX_SEARCH_RADIUS_PX: i32 = 16;
pub const EDGE_SNAP_SAMPLE_COUNT: usize = 16;
pub const EDGE_SNAP_EDGE_TRIM_RATIO: f64 = 0.12;
pub const EDGE_SNAP_CURRENT_WEAK_CONTRAST_THRESHOLD: i32 = 16;
pub const EDGE_SNAP_CURRENT_WEAK_MAX_HIT_PERCENT: usize = 25;
pub const EDGE_SNAP_STRONG_EDGE_CONTRAST_THRESHOLD: i32 = 18;
pub const EDGE_SNAP_STRONG_EDGE_MIN_HIT_PERCENT: usize = 55;
pub const EDGE_SNAP_STRONG_EDGE_MIN_CONSISTENT_PERCENT: usize = 75;
pub const EDGE_SNAP_MIN_RESULT_SIDE_PX: i32 = 24;
pub const EDGE_SNAP_MAX_AXIS_CHANGE_PERCENT: i32 = 25;

fn sample_luma_u8(img: &ImageBuf, x: i32, y: i32) -> i32 {
    let cx = x.clamp(0, img.width() as i32 - 1) as u32;
    let cy = y.clamp(0, img.height() as i32 - 1) as u32;
    let row = img.row(cy);
    match img.format() {
        PixelFormat::Gray8 => row[cx as usize] as i32,
        PixelFormat::Bgr8 => {
            let off = (cx as usize) * 3;
            (29 * (row[off] as i32) + 150 * (row[off + 1] as i32) + 77 * (row[off + 2] as i32)) >> 8
        }
        PixelFormat::Bgra8Straight | PixelFormat::Bgra8Premul => {
            let off = (cx as usize) * 4;
            (29 * (row[off] as i32) + 150 * (row[off + 1] as i32) + 77 * (row[off + 2] as i32)) >> 8
        }
    }
}

#[derive(Default, Clone, Copy)]
struct EdgeContrastStats {
    samples: usize,
    weak_or_strong_hits: usize,
    pos_hits: usize,
    neg_hits: usize,
    total_abs_diff: i32,
}

impl EdgeContrastStats {
    fn strong_hits(&self) -> usize {
        self.pos_hits + self.neg_hits
    }

    fn dominant_hits(&self) -> usize {
        self.pos_hits.max(self.neg_hits)
    }

    fn is_visually_weak(&self) -> bool {
        self.samples > 0
            && self.weak_or_strong_hits * 100
                < self.samples * EDGE_SNAP_CURRENT_WEAK_MAX_HIT_PERCENT
    }

    fn is_strong_consistent_edge(&self) -> bool {
        if self.samples == 0 {
            return false;
        }
        let total_strong = self.strong_hits();
        if total_strong * 100 < self.samples * EDGE_SNAP_STRONG_EDGE_MIN_HIT_PERCENT {
            return false;
        }
        self.dominant_hits() * 100 >= total_strong * EDGE_SNAP_STRONG_EDGE_MIN_CONSISTENT_PERCENT
    }
}

fn measure_vertical_edge(
    img: &ImageBuf,
    out_x: i32,
    in_x: i32,
    span_start: i32,
    span_end: i32,
) -> EdgeContrastStats {
    let mut st = EdgeContrastStats::default();
    let span_len = span_end - span_start;
    let w = img.width() as i32;
    let h = img.height() as i32;
    if span_len < 4 || out_x < 0 || out_x >= w || in_x < 0 || in_x >= w {
        return st;
    }
    let trim = ((span_len as f64) * EDGE_SNAP_EDGE_TRIM_RATIO)
        .round()
        .max(1.0) as i32;
    let y0 = (span_start + trim).clamp(0, h - 1);
    let y1 = (span_end - 1 - trim).clamp(y0, h - 1);
    let eff_len = y1 - y0;
    let count = EDGE_SNAP_SAMPLE_COUNT.min((eff_len + 1) as usize);
    if count < 4 {
        return st;
    }
    for i in 0..count {
        let y = if count > 1 {
            y0 + ((i as i32) * eff_len) / ((count - 1) as i32)
        } else {
            y0
        };
        let diff = sample_luma_u8(img, out_x, y) - sample_luma_u8(img, in_x, y);
        let ad = diff.abs();
        st.samples += 1;
        st.total_abs_diff += ad;
        if ad >= EDGE_SNAP_CURRENT_WEAK_CONTRAST_THRESHOLD {
            st.weak_or_strong_hits += 1;
        }
        if diff >= EDGE_SNAP_STRONG_EDGE_CONTRAST_THRESHOLD {
            st.pos_hits += 1;
        } else if -diff >= EDGE_SNAP_STRONG_EDGE_CONTRAST_THRESHOLD {
            st.neg_hits += 1;
        }
    }
    st
}

fn measure_horizontal_edge(
    img: &ImageBuf,
    out_y: i32,
    in_y: i32,
    span_start: i32,
    span_end: i32,
) -> EdgeContrastStats {
    let mut st = EdgeContrastStats::default();
    let span_len = span_end - span_start;
    let w = img.width() as i32;
    let h = img.height() as i32;
    if span_len < 4 || out_y < 0 || out_y >= h || in_y < 0 || in_y >= h {
        return st;
    }
    let trim = ((span_len as f64) * EDGE_SNAP_EDGE_TRIM_RATIO)
        .round()
        .max(1.0) as i32;
    let x0 = (span_start + trim).clamp(0, w - 1);
    let x1 = (span_end - 1 - trim).clamp(x0, w - 1);
    let eff_len = x1 - x0;
    let count = EDGE_SNAP_SAMPLE_COUNT.min((eff_len + 1) as usize);
    if count < 4 {
        return st;
    }
    for i in 0..count {
        let x = if count > 1 {
            x0 + ((i as i32) * eff_len) / ((count - 1) as i32)
        } else {
            x0
        };
        let diff = sample_luma_u8(img, x, out_y) - sample_luma_u8(img, x, in_y);
        let ad = diff.abs();
        st.samples += 1;
        st.total_abs_diff += ad;
        if ad >= EDGE_SNAP_CURRENT_WEAK_CONTRAST_THRESHOLD {
            st.weak_or_strong_hits += 1;
        }
        if diff >= EDGE_SNAP_STRONG_EDGE_CONTRAST_THRESHOLD {
            st.pos_hits += 1;
        } else if -diff >= EDGE_SNAP_STRONG_EDGE_CONTRAST_THRESHOLD {
            st.neg_hits += 1;
        }
    }
    st
}

fn search_nearest_strong_edge<F>(orig_coord: i32, min_coord: i32, max_coord: i32, measure: F) -> i32
where
    F: Fn(i32) -> EdgeContrastStats,
{
    if orig_coord < min_coord || orig_coord > max_coord {
        return orig_coord;
    }
    if !measure(orig_coord).is_visually_weak() {
        return orig_coord;
    }
    for d in 1..=EDGE_SNAP_MAX_SEARCH_RADIUS_PX {
        let neg = orig_coord - d;
        let pos = orig_coord + d;
        let neg_st = (neg >= min_coord && neg <= max_coord).then(|| measure(neg));
        let pos_st = (pos >= min_coord && pos <= max_coord).then(|| measure(pos));
        let hit_neg = neg_st.is_some_and(|s| s.is_strong_consistent_edge());
        let hit_pos = pos_st.is_some_and(|s| s.is_strong_consistent_edge());
        if hit_neg && hit_pos {
            let ns = neg_st.unwrap();
            let ps = pos_st.unwrap();
            if ns.dominant_hits() != ps.dominant_hits() {
                return if ns.dominant_hits() > ps.dominant_hits() {
                    neg
                } else {
                    pos
                };
            }
            return if ns.total_abs_diff >= ps.total_abs_diff {
                neg
            } else {
                pos
            };
        }
        if hit_neg {
            return neg;
        }
        if hit_pos {
            return pos;
        }
    }
    orig_coord
}

fn is_axis_change_within_guard(orig_len: i32, next_len: i32) -> bool {
    orig_len > 0
        && next_len >= EDGE_SNAP_MIN_RESULT_SIDE_PX
        && (next_len - orig_len).abs() * 100 <= orig_len * EDGE_SNAP_MAX_AXIS_CHANGE_PERCENT
}

/// 纯 Rust 零 OpenCV 浏览器/Electron 冻屏视觉边缘吸附器（100% 对齐 `FrozenFrameEdgeSnap.h`）。
pub fn snap_browser_uia_rect_to_frozen_edges(
    frozen: &ImageBuf,
    uia_local_rect: RectI,
    top_local_bounds: RectI,
    local_cursor_pt: (i32, i32),
) -> Option<RectI> {
    let fw = frozen.width() as i32;
    let fh = frozen.height() as i32;
    if fw < EDGE_SNAP_MIN_RECT_WIDTH_PX || fh < EDGE_SNAP_MIN_RECT_HEIGHT_PX {
        return None;
    }
    let orig_w = uia_local_rect.width();
    let orig_h = uia_local_rect.height();
    if orig_w < EDGE_SNAP_MIN_RECT_WIDTH_PX || orig_h < EDGE_SNAP_MIN_RECT_HEIGHT_PX {
        return None;
    }
    let clamped_top = RectI::new(
        top_local_bounds.left.clamp(0, fw),
        top_local_bounds.top.clamp(0, fh),
        top_local_bounds.right.clamp(0, fw),
        top_local_bounds.bottom.clamp(0, fh),
    );
    if !clamped_top.is_valid() {
        return None;
    }
    let orig_area = (orig_w as i64) * (orig_h as i64);
    let top_area = (clamped_top.width() as i64) * (clamped_top.height() as i64);
    if orig_area * 100 >= top_area * EDGE_SNAP_MAX_TOP_AREA_PERCENT {
        return None;
    }

    let cand_left = search_nearest_strong_edge(
        uia_local_rect.left,
        clamped_top.left.max(1),
        (clamped_top.right - 1).min(fw - 1),
        |x| measure_vertical_edge(frozen, x - 1, x, uia_local_rect.top, uia_local_rect.bottom),
    );
    let cand_right = search_nearest_strong_edge(
        uia_local_rect.right,
        (clamped_top.left + 1).max(1),
        clamped_top.right.min(fw - 1),
        |x| measure_vertical_edge(frozen, x, x - 1, uia_local_rect.top, uia_local_rect.bottom),
    );

    let mut final_left = uia_local_rect.left;
    let mut final_right = uia_local_rect.right;
    if cand_left < cand_right
        && is_axis_change_within_guard(orig_w, cand_right - cand_left)
        && local_cursor_pt.0 >= cand_left
        && local_cursor_pt.0 < cand_right
    {
        final_left = cand_left;
        final_right = cand_right;
    } else {
        if cand_left != final_left
            && cand_left < final_right
            && is_axis_change_within_guard(orig_w, final_right - cand_left)
            && local_cursor_pt.0 >= cand_left
            && local_cursor_pt.0 < final_right
        {
            final_left = cand_left;
        }
        if cand_right != final_right
            && final_left < cand_right
            && is_axis_change_within_guard(orig_w, cand_right - final_left)
            && local_cursor_pt.0 >= final_left
            && local_cursor_pt.0 < cand_right
        {
            final_right = cand_right;
        }
    }

    let cand_top = search_nearest_strong_edge(
        uia_local_rect.top,
        clamped_top.top.max(1),
        (clamped_top.bottom - 1).min(fh - 1),
        |y| measure_horizontal_edge(frozen, y - 1, y, final_left, final_right),
    );
    let cand_bottom = search_nearest_strong_edge(
        uia_local_rect.bottom,
        (clamped_top.top + 1).max(1),
        clamped_top.bottom.min(fh - 1),
        |y| measure_horizontal_edge(frozen, y, y - 1, final_left, final_right),
    );

    let mut final_top = uia_local_rect.top;
    let mut final_bottom = uia_local_rect.bottom;
    if cand_top < cand_bottom
        && is_axis_change_within_guard(orig_h, cand_bottom - cand_top)
        && local_cursor_pt.1 >= cand_top
        && local_cursor_pt.1 < cand_bottom
    {
        final_top = cand_top;
        final_bottom = cand_bottom;
    } else {
        if cand_top != final_top
            && cand_top < final_bottom
            && is_axis_change_within_guard(orig_h, final_bottom - cand_top)
            && local_cursor_pt.1 >= cand_top
            && local_cursor_pt.1 < final_bottom
        {
            final_top = cand_top;
        }
        if cand_bottom != final_bottom
            && final_top < cand_bottom
            && is_axis_change_within_guard(orig_h, cand_bottom - final_top)
            && local_cursor_pt.1 >= final_top
            && local_cursor_pt.1 < cand_bottom
        {
            final_bottom = cand_bottom;
        }
    }

    let snapped = RectI::new(final_left, final_top, final_right, final_bottom);
    if snapped == uia_local_rect
        || !clamped_top.contains_rect(snapped)
        || local_cursor_pt.0 < snapped.left
        || local_cursor_pt.0 >= snapped.right
        || local_cursor_pt.1 < snapped.top
        || local_cursor_pt.1 >= snapped.bottom
        || !is_axis_change_within_guard(orig_w, snapped.width())
        || !is_axis_change_within_guard(orig_h, snapped.height())
    {
        return None;
    }
    Some(snapped)
}

/// 纯 Rust 轻量 3x3 Sobel + Canny 非极大抑制与双阈值滞回边缘图（零 OpenCV）。
pub fn compute_sobel_canny_edges_3x3(
    gray: &[u8],
    width: usize,
    height: usize,
    low_thresh: f32,
    high_thresh: f32,
) -> Vec<u8> {
    let n = width.saturating_mul(height);
    if width < 3 || height < 3 || gray.len() < n {
        return vec![0u8; n];
    }
    let mut mag = vec![0.0f32; n];
    let mut dir = vec![0u8; n]; // 0:0deg, 1:45deg, 2:90deg, 3:135deg

    for y in 1..(height - 1) {
        for x in 1..(width - 1) {
            let p = |xx: usize, yy: usize| -> i32 { gray[yy * width + xx] as i32 };
            let gx = -p(x - 1, y - 1) + p(x + 1, y - 1) - 2 * p(x - 1, y) + 2 * p(x + 1, y)
                - p(x - 1, y + 1)
                + p(x + 1, y + 1);
            let gy = -p(x - 1, y - 1) - 2 * p(x, y - 1) - p(x + 1, y - 1)
                + p(x - 1, y + 1)
                + 2 * p(x, y + 1)
                + p(x + 1, y + 1);
            let idx = y * width + x;
            mag[idx] = ((gx * gx + gy * gy) as f32).sqrt();
            let mut angle = (gy as f32).atan2(gx as f32).to_degrees();
            if angle < 0.0 {
                angle += 180.0;
            }
            dir[idx] = if !(22.5..157.5).contains(&angle) {
                0
            } else if angle < 67.5 {
                1
            } else if angle < 112.5 {
                2
            } else {
                3
            };
        }
    }

    // 非极大值抑制 + 双阈值标记（255 = 强边，128 = 弱边）
    let mut edges = vec![0u8; n];
    let mut queue: VecDeque<(usize, usize)> = VecDeque::new();
    for y in 1..(height - 1) {
        for x in 1..(width - 1) {
            let idx = y * width + x;
            let m = mag[idx];
            if m < low_thresh {
                continue;
            }
            let (m1, m2) = match dir[idx] {
                0 => (mag[y * width + x - 1], mag[y * width + x + 1]),
                1 => (mag[(y - 1) * width + x + 1], mag[(y + 1) * width + x - 1]),
                2 => (mag[(y - 1) * width + x], mag[(y + 1) * width + x]),
                _ => (mag[(y - 1) * width + x - 1], mag[(y + 1) * width + x + 1]),
            };
            if m >= m1 && m >= m2 {
                if m >= high_thresh {
                    edges[idx] = 255;
                    queue.push_back((x, y));
                } else {
                    edges[idx] = 128;
                }
            }
        }
    }

    // 8 邻域滞回连通强边扩展
    while let Some((cx, cy)) = queue.pop_front() {
        let y0 = cy.saturating_sub(1);
        let y1 = (cy + 1).min(height - 1);
        let x0 = cx.saturating_sub(1);
        let x1 = (cx + 1).min(width - 1);
        for ny in y0..=y1 {
            for nx in x0..=x1 {
                let nidx = ny * width + nx;
                if edges[nidx] == 128 {
                    edges[nidx] = 255;
                    queue.push_back((nx, ny));
                }
            }
        }
    }
    for px in &mut edges {
        if *px != 255 {
            *px = 0;
        }
    }
    edges
}

/// 纯 Rust 3x3 矩形核形态学膨胀。
pub fn morphological_dilate_3x3(src: &[u8], width: usize, height: usize) -> Vec<u8> {
    let mut dst = vec![0u8; width.saturating_mul(height)];
    if width < 3 || height < 3 || src.len() < dst.len() {
        return dst;
    }
    for y in 0..height {
        let y0 = y.saturating_sub(1);
        let y1 = (y + 1).min(height - 1);
        for x in 0..width {
            let x0 = x.saturating_sub(1);
            let x1 = (x + 1).min(width - 1);
            let mut hit = false;
            'kernel: for ny in y0..=y1 {
                for nx in x0..=x1 {
                    if src[ny * width + nx] != 0 {
                        hit = true;
                        break 'kernel;
                    }
                }
            }
            if hit {
                dst[y * width + x] = 255;
            }
        }
    }
    dst
}

/// 纯 Rust 3x3 矩形核形态学腐蚀。
pub fn morphological_erode_3x3(src: &[u8], width: usize, height: usize) -> Vec<u8> {
    let mut dst = vec![0u8; width.saturating_mul(height)];
    if width < 3 || height < 3 || src.len() < dst.len() {
        return dst;
    }
    for y in 1..(height - 1) {
        for x in 1..(width - 1) {
            let mut all_set = true;
            'kernel: for ny in (y - 1)..=(y + 1) {
                for nx in (x - 1)..=(x + 1) {
                    if src[ny * width + nx] == 0 {
                        all_set = false;
                        break 'kernel;
                    }
                }
            }
            if all_set {
                dst[y * width + x] = 255;
            }
        }
    }
    dst
}

/// 纯 Rust 3x3 形态学闭运算（先膨胀连接 1~2px 圆角断口，再腐蚀还原精确边位）。
pub fn morphological_close_3x3(src: &[u8], width: usize, height: usize) -> Vec<u8> {
    let dilated = morphological_dilate_3x3(src, width, height);
    morphological_erode_3x3(&dilated, width, height)
}

/// 视觉卡片几何紧凑度门禁常量（1:1 对齐 `main:WindowElementDetector.cpp:896-905`）。
pub const VISUAL_CARD_MIN_RECTANGULARITY: f64 = 0.90;
pub const VISUAL_CARD_MAX_PERIMETER_RATIO: f64 = 1.14;

/// 纯 Rust Moore-Neighbor 8 邻域外轮廓追踪 + 鞋带面积 + 欧氏周长计算（零 OpenCV）。
///
/// 给定闭合二值边缘图中的最上最左起点 `(sx, sy)`（确保 `(sx-1, sy)` 与 `(sx, sy-1)` 为 0），
/// 沿顺时针方向追踪该连通分量的外边界多边形并返回 `(contour_area, perimeter)`。
fn trace_outer_contour_area_and_perimeter(
    closed: &[u8],
    width: usize,
    height: usize,
    sx: usize,
    sy: usize,
    max_steps: usize,
) -> Option<(f64, f64)> {
    // 顺时针 8 邻域偏移：W, NW, N, NE, E, SE, S, SW
    const DIRS: [(isize, isize); 8] = [
        (-1, 0),
        (-1, -1),
        (0, -1),
        (1, -1),
        (1, 0),
        (1, 1),
        (0, 1),
        (-1, 1),
    ];

    let is_fg = |x: isize, y: isize| -> bool {
        if x < 0 || y < 0 || (x as usize) >= width || (y as usize) >= height {
            return false;
        }
        closed[(y as usize) * width + (x as usize)] != 0
    };

    let start = (sx as isize, sy as isize);
    let mut curr = start;
    // 起点 (sx, sy) 为行优先首个像素，其左侧 (sx-1, sy) 必为背景 0，对应方向索引 0 (W)
    let mut backtrack_dir: usize = 0;
    let mut points: Vec<(f64, f64)> = Vec::with_capacity(256);
    points.push((curr.0 as f64, curr.1 as f64));

    let mut first_step_dir: Option<usize> = None;

    for _ in 0..max_steps {
        let mut found_next: Option<(isize, isize, usize, usize)> = None;
        for step in 1..=8 {
            let dir_idx = (backtrack_dir + step) % 8;
            let (dx, dy) = DIRS[dir_idx];
            let nx = curr.0 + dx;
            let ny = curr.1 + dy;
            if is_fg(nx, ny) {
                // 新回溯像素为本次命中前一个背景邻居，位于新当前点的反向位置
                let prev_bg_dir = (dir_idx + 7) % 8;
                let (bx, by) = DIRS[prev_bg_dir];
                let rel_x = (curr.0 + bx) - nx;
                let rel_y = (curr.1 + by) - ny;
                let next_bt = DIRS
                    .iter()
                    .position(|&(ox, oy)| ox == rel_x && oy == rel_y)
                    .unwrap_or((dir_idx + 4) % 8);
                found_next = Some((nx, ny, dir_idx, next_bt));
                break;
            }
        }
        let Some((nx, ny, step_dir, next_bt)) = found_next else {
            break;
        };
        if let Some(first_dir) = first_step_dir {
            if curr == start && step_dir == first_dir {
                break;
            }
        } else {
            first_step_dir = Some(step_dir);
        }
        curr = (nx, ny);
        backtrack_dir = next_bt;
        if curr == start && points.len() >= 4 {
            // Jacob 终止前已回到起点，闭合结束
            break;
        }
        points.push((curr.0 as f64, curr.1 as f64));
    }

    if points.len() < 4 {
        return None;
    }

    let n = points.len();
    let mut twice_area = 0.0f64;
    let mut perimeter = 0.0f64;
    for i in 0..n {
        let (x0, y0) = points[i];
        let (x1, y1) = points[(i + 1) % n];
        twice_area += x0 * y1 - x1 * y0;
        perimeter += (x1 - x0).hypot(y1 - y0);
    }
    let area = 0.5 * twice_area.abs();
    Some((area, perimeter))
}

/// 纯 Rust 零 OpenCV 视觉闭合卡片区域探测（替代 `WindowElementDetector.cpp` 中 OpenCV Canny/findContours）。
///
/// 严格执行 1:1 几何门禁：
/// - 矩形度 `contour_area / box_area >= 0.90`（拒绝 L/T 形交叉伪外接框）；
/// - 周长紧凑度 `perimeter <= 2 * (bw + bh) * 1.14`（拒绝锯齿/杂乱图标块）；
/// - 四边连续性 `>= 68%`（拒绝虚构外接矩形）。
pub fn detect_visual_card_region_at_point(
    frozen: &ImageBuf,
    local_cursor: (i32, i32),
    bounding_limit: RectI,
) -> Option<RectI> {
    let fw = frozen.width() as i32;
    let fh = frozen.height() as i32;
    if fw < 40 || fh < 40 {
        return None;
    }
    let limit = RectI::new(
        bounding_limit.left.clamp(0, fw),
        bounding_limit.top.clamp(0, fh),
        bounding_limit.right.clamp(0, fw),
        bounding_limit.bottom.clamp(0, fh),
    );
    if limit.width() < 64
        || limit.height() < 64
        || local_cursor.0 < limit.left
        || local_cursor.0 >= limit.right
        || local_cursor.1 < limit.top
        || local_cursor.1 >= limit.bottom
    {
        return None;
    }

    let roi_x0 = limit.left.max(local_cursor.0 - 460);
    let roi_y0 = limit.top.max(local_cursor.1 - 360);
    let roi_x1 = limit.right.min(local_cursor.0 + 460);
    let roi_y1 = limit.bottom.min(local_cursor.1 + 360);
    let roi_w = (roi_x1 - roi_x0) as u32;
    let roi_h = (roi_y1 - roi_y0) as u32;
    if roi_w < 64 || roi_h < 64 {
        return None;
    }

    // 提取 ROI 灰度图
    let mut roi_gray = ImageBuf::new_zeroed(roi_w, roi_h, PixelFormat::Gray8)?;
    for y in 0..roi_h {
        let src_row = frozen.row(roi_y0 as u32 + y);
        let dst_row = roi_gray.row_mut(y);
        match frozen.format() {
            PixelFormat::Gray8 => {
                dst_row.copy_from_slice(
                    &src_row[roi_x0 as usize..(roi_x0 as usize + roi_w as usize)],
                );
            }
            PixelFormat::Bgr8 => {
                for (x, dst_px) in dst_row.iter_mut().enumerate().take(roi_w as usize) {
                    let off = (roi_x0 as usize + x) * 3;
                    *dst_px = rgb_to_luma_u8(src_row[off + 2], src_row[off + 1], src_row[off]);
                }
            }
            PixelFormat::Bgra8Straight | PixelFormat::Bgra8Premul => {
                for (x, dst_px) in dst_row.iter_mut().enumerate().take(roi_w as usize) {
                    let off = (roi_x0 as usize + x) * 4;
                    *dst_px = rgb_to_luma_u8(src_row[off + 2], src_row[off + 1], src_row[off]);
                }
            }
        }
    }

    let max_dim = roi_w.max(roi_h);
    let (work_gray, scale) = if max_dim > 480 {
        let s = 480.0 / (max_dim as f64);
        let nw = ((roi_w as f64 * s).round() as u32).max(16);
        let nh = ((roi_h as f64 * s).round() as u32).max(16);
        (resize_area(&roi_gray, nw, nh)?, s)
    } else {
        (roi_gray, 1.0)
    };

    let blurred = gaussian_blur_separable(&work_gray, 0.8, 0.8);
    let w = blurred.width() as usize;
    let h = blurred.height() as usize;
    let raw_edges = compute_sobel_canny_edges_3x3(blurred.as_bytes(), w, h, 28.0, 88.0);
    let closed = morphological_close_3x3(&raw_edges, w, h);
    let support = morphological_dilate_3x3(&closed, w, h);

    let cur_x = (((local_cursor.0 - roi_x0) as f64) * scale).round() as usize;
    let cur_y = (((local_cursor.1 - roi_y0) as f64) * scale).round() as usize;
    let limit_area_scaled = (limit.width() as f64) * (limit.height() as f64) * scale * scale;
    let min_side = (24.0 * scale).max(14.0) as usize;

    // 8 邻域边缘连通分量聚类 -> 提取外轮廓并强制校验矩形度 >= 0.90、周长比 <= 1.14 与四边 >= 68% 连续性
    let mut visited = vec![false; w * h];
    let mut best_box: Option<(usize, usize, usize, usize)> = None;
    let mut best_area = usize::MAX;
    let mut queue = VecDeque::new();

    for sy in 1..(h - 1) {
        for sx in 1..(w - 1) {
            let start_idx = sy * w + sx;
            if closed[start_idx] == 0 || visited[start_idx] {
                continue;
            }
            visited[start_idx] = true;
            queue.push_back((sx, sy));
            let (mut min_x, mut min_y, mut max_x, mut max_y) = (sx, sy, sx, sy);
            while let Some((cx, cy)) = queue.pop_front() {
                min_x = min_x.min(cx);
                min_y = min_y.min(cy);
                max_x = max_x.max(cx);
                max_y = max_y.max(cy);
                for ny in cy.saturating_sub(1)..=(cy + 1).min(h - 1) {
                    for nx in cx.saturating_sub(1)..=(cx + 1).min(w - 1) {
                        let nidx = ny * w + nx;
                        if closed[nidx] != 0 && !visited[nidx] {
                            visited[nidx] = true;
                            queue.push_back((nx, ny));
                        }
                    }
                }
            }

            let bw = max_x - min_x + 1;
            let bh = max_y - min_y + 1;
            if bw < min_side || bh < min_side {
                continue;
            }
            if cur_x < min_x || cur_x > max_x || cur_y < min_y || cur_y > max_y {
                continue;
            }
            let box_area = bw * bh;
            if (box_area as f64) >= limit_area_scaled * 0.82 {
                continue;
            }

            // 1:1 对齐 main:WindowElementDetector.cpp:896-905 严苛矩形度 >= 0.90 与周长比 <= 1.14 门禁
            let max_steps = 6 * (bw + bh) + 128;
            let Some((contour_area, perimeter)) =
                trace_outer_contour_area_and_perimeter(&closed, w, h, sx, sy, max_steps)
            else {
                continue;
            };
            if contour_area <= 0.0 {
                continue;
            }
            let rectangularity = contour_area / (box_area as f64);
            if rectangularity < VISUAL_CARD_MIN_RECTANGULARITY {
                continue;
            }
            let expected_perimeter = 2.0 * ((bw + bh) as f64);
            if perimeter <= 0.0 || perimeter > expected_perimeter * VISUAL_CARD_MAX_PERIMETER_RATIO
            {
                continue;
            }

            // 四边连续性核验（>= 68%）
            let inset_x = (bw / 8).min(3);
            let inset_y = (bh / 8).min(3);
            let step_x = ((max_x - min_x) / 28).max(1);
            let step_y = ((max_y - min_y) / 28).max(1);
            let (mut top_hit, mut bot_hit, mut h_samples) = (0usize, 0usize, 0usize);
            let mut x = min_x + inset_x;
            while x <= max_x.saturating_sub(inset_x) {
                h_samples += 1;
                if support[min_y * w + x] != 0 {
                    top_hit += 1;
                }
                if support[max_y * w + x] != 0 {
                    bot_hit += 1;
                }
                x += step_x;
            }
            let (mut left_hit, mut right_hit, mut v_samples) = (0usize, 0usize, 0usize);
            let mut y = min_y + inset_y;
            while y <= max_y.saturating_sub(inset_y) {
                v_samples += 1;
                if support[y * w + min_x] != 0 {
                    left_hit += 1;
                }
                if support[y * w + max_x] != 0 {
                    right_hit += 1;
                }
                y += step_y;
            }
            if h_samples >= 4
                && v_samples >= 4
                && top_hit * 100 >= h_samples * 68
                && bot_hit * 100 >= h_samples * 68
                && left_hit * 100 >= v_samples * 68
                && right_hit * 100 >= v_samples * 68
                && box_area < best_area
            {
                best_area = box_area;
                best_box = Some((min_x, min_y, max_x + 1, max_y + 1));
            }
        }
    }

    let (bx0, by0, bx1, by1) = best_box?;
    let inv = 1.0 / scale;
    let out = RectI::new(
        (roi_x0 + ((bx0 as f64) * inv).round() as i32).clamp(limit.left, limit.right),
        (roi_y0 + ((by0 as f64) * inv).round() as i32).clamp(limit.top, limit.bottom),
        (roi_x0 + ((bx1 as f64) * inv).round() as i32).clamp(limit.left, limit.right),
        (roi_y0 + ((by1 as f64) * inv).round() as i32).clamp(limit.top, limit.bottom),
    );
    out.is_valid().then_some(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pure_rust_zero_opencv_edge_snap_and_visual_card_detection() {
        // 构造 300x240 浅灰底 + 清晰深蓝矩形卡片 [60..200, 50..160]
        let mut img =
            ImageBuf::filled_bgra(300, 240, PixelFormat::Bgra8Straight, [240, 240, 240, 255])
                .unwrap();
        for y in 50..160 {
            let row = img.row_mut(y);
            for x in 60..200 {
                let off = x * 4;
                row[off..off + 4].copy_from_slice(&[120, 40, 25, 255]);
            }
        }

        // UIA 矩形偏差 6px：纯 Rust 边缘吸附器必须精确拉回真实卡片边缘 [60..200, 50..160]
        let drifted_uia = RectI::new(66, 56, 206, 166);
        let snapped = snap_browser_uia_rect_to_frozen_edges(
            &img,
            drifted_uia,
            RectI::new(0, 0, 300, 240),
            (120, 100),
        )
        .expect("should snap drifted browser card rect");
        assert_eq!(snapped, RectI::new(60, 50, 200, 160));

        // 纯 Rust 3x3 Sobel+Canny + 形态学闭运算视觉卡片探测
        let detected =
            detect_visual_card_region_at_point(&img, (120, 100), RectI::new(0, 0, 300, 240))
                .expect("should detect visual card without OpenCV");
        assert!((detected.left - 60).abs() <= 3);
        assert!((detected.top - 50).abs() <= 3);
        assert!((detected.right - 200).abs() <= 3);
        assert!((detected.bottom - 160).abs() <= 3);
    }

    #[test]
    fn visual_card_gate_rejects_non_rectangular_l_shape_contour() {
        // 构造 300x240 浅灰底 + L 形深色区域（缺掉右上 80x60 象限 -> 矩形度 ~= 0.69 < 0.90）
        let mut img =
            ImageBuf::filled_bgra(300, 240, PixelFormat::Bgra8Straight, [242, 242, 242, 255])
                .unwrap();
        for y in 40..170 {
            let row = img.row_mut(y);
            for x in 50..210 {
                if x >= 130 && y < 110 {
                    continue;
                }
                let off = x * 4;
                row[off..off + 4].copy_from_slice(&[90, 35, 20, 255]);
            }
        }
        // 光标位于 L 形内部，外接框矩形度不足 0.90 必须被拒绝
        let detected =
            detect_visual_card_region_at_point(&img, (90, 140), RectI::new(0, 0, 300, 240));
        assert!(
            detected.is_none(),
            "L-shape contour must be rejected by rectangularity >= 0.90 gate, got {detected:?}"
        );
    }

    #[test]
    fn morphological_close_bridges_single_pixel_corner_gap() {
        // 15x15 二值图上绘制带 1px 断口的水平边线，闭运算必须连通断口
        let (w, h) = (15usize, 15usize);
        let mut src = vec![0u8; w * h];
        for x in 2..=12 {
            if x != 7 {
                src[7 * w + x] = 255;
            }
        }
        let closed = morphological_close_3x3(&src, w, h);
        assert_eq!(closed[7 * w + 7], 255);
    }
}

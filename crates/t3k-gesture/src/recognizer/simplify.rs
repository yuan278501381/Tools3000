//! 几何段化简、圆角/发卡弯吸收、V/W/M 尖角双对角还原与路径转角补救引擎。
//!
//! 1:1 严格移植自 `main:src/gesture/GestureRecognizer.cpp`：
//! - `DirectionSegment` 完整保留 `(dir, length, dx, dy)` 几何段长与净位移向量，根治 Issue `#78` 斜臂误删；
//! - 支持 4 段平滑半圆弧还原（`R-DR-DL-L -> R-D-L` 等 8 种）、180° 急折发卡弯吸收（`L-R-D`）、
//!   V/∧/</>/W/M 尖角双对角还原 `resolve_sharp_diagonal_segments`、起笔/收笔短偏斜吸收、
//!   闭合矩形 5 段过冲比例裁剪（Issue `#499`）、迭代 RDP 拐点分析 `analyze_polyline_corners`
//!   与单段 L 型转角路径补救 `refine_code_with_path`。

use std::f64::consts::PI;

use crate::geometry::{
    TrackPoint, clamp_gesture_dpi_scale, compute_scaled_gesture_min_segment_px,
};

use super::{
    Direction, ProfileRecognitionHints, is_closed_ortho_box_directions,
};

/// 携带真实物理几何段长与起止净位移的方向段。
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct DirectionSegment {
    pub dir: Direction,
    pub length: f64,
    pub dx: f64,
    pub dy: f64,
}

impl DirectionSegment {
    pub const fn new(dir: Direction, length: f64, dx: f64, dy: f64) -> Self {
        Self {
            dir,
            length,
            dx,
            dy,
        }
    }

    pub const fn discrete(dir: Direction) -> Self {
        Self {
            dir,
            length: 1.0,
            dx: 0.0,
            dy: 0.0,
        }
    }
}

/// 迭代式 RDP 折线骨架与真实拐点分析指标。
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct PolylineCornerMetrics {
    pub vertex_count: usize,
    pub significant_corner_count: usize,
    pub max_corner_turn_deg: f64,
}

/// 全路径斜向弧线几何度量。
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct PathDiagonalMetrics {
    pub valid: bool,
    pub chord: f64,
    pub total_len: f64,
    pub straightness: f64,
    pub sagitta_ratio: f64,
    pub net_angle_deg: f64,
    pub end_turn_deg: f64,
}

impl Default for PathDiagonalMetrics {
    fn default() -> Self {
        Self {
            valid: false,
            chord: 0.0,
            total_len: 0.0,
            straightness: 0.0,
            sagitta_ratio: 1.0,
            net_angle_deg: 0.0,
            end_turn_deg: 180.0,
        }
    }
}

pub(crate) const MAX_TURN_SEGMENT_DISTANCE_PX: i32 = 16;

const SHARP_DIAGONAL_PAIR_MIN_TILT_DEG: f64 = 10.0;
const ARC_ARM_DIAGONAL_MERGE_MIN_TILT_DEG: f64 = 12.0;
const ARC_ARM_SHORT_BEND_MERGE_MIN_TILT_DEG: f64 = 8.0;
const ARC_ARM_SHORT_BEND_MAX_RATIO: f64 = 0.45;
const NARROW_CHEVRON_EACH_MIN_TILT_DEG: f64 = 15.0;
const NARROW_CHEVRON_TOTAL_SPREAD_DEG: f64 = 36.0;
const NARROW_CHEVRON_MIN_ARM_RATIO: f64 = 0.30;

// 相邻 45° 两段单笔微弧 vs 真实折角分界常量（根治 Issue #78 D / DR / D-R 混淆）
const ADJACENT_TWO_SEG_COLLINEAR_MAX_DELTA_DEG: f64 = 34.0;
const STRICT_DIAGONAL_ORTHO_MIN_TURN_DELTA_DEG: f64 = 38.0;
const STRICT_DIAGONAL_ORTHO_MAX_TARGET_ERR_DEG: f64 = 36.0;
const STRICT_DIAGONAL_ORTHO_MIN_END_TURN_DEG: f64 = 52.0;
const SHORT_TAIL_SKEW_MAX_DELTA_DEG: f64 = 28.0;
const SHORT_TAIL_SKEW_MAX_RATIO: f64 = 0.30;
const SHORT_HEAD_SKEW_MAX_RATIO: f64 = 0.22;

// 单斜向弧线几何保护常量：严格区分“自然微弧单斜线”与“有明显拐点的两段正交折线/圆角”
const SINGLE_DIAG_MAX_NET_ANGLE_ERR_DEG: f64 = 18.0;
const SINGLE_DIAG_TWO_SEG_DOMINANT_RATIO: f64 = 1.15;
const SINGLE_DIAG_TWO_SEG_MIN_STRAIGHTNESS: f64 = 0.92;
const SINGLE_DIAG_TWO_SEG_HIGH_STRAIGHTNESS: f64 = 0.955;
const SINGLE_DIAG_MIN_DIAG_SHARE: f64 = 0.42;
const SINGLE_DIAG_TRIPLET_MIN_STRAIGHTNESS: f64 = 0.925;
const SINGLE_DIAG_TRIPLET_DOMINANT_ARM_RATIO: f64 = 0.85;
const SINGLE_DIAG_PATH_MIN_STRAIGHTNESS: f64 = 0.93;
const SINGLE_DIAG_PATH_MAX_SAGITTA_RATIO: f64 = 0.145;
const SINGLE_DIAG_PATH_MAX_END_TURN_DEG: f64 = 46.0;

// 全点集浅斜弧复核常量（兜底捕获未切出中间对角段的平缓斜弧，同时严格保护 1/4 圆弧与直角 L）
const SHALLOW_ARC_MAX_NET_ANGLE_ERR_DEG: f64 = 16.0;
const SHALLOW_ARC_MIN_STRAIGHTNESS: f64 = 0.945;
const SHALLOW_ARC_MAX_SAGITTA_RATIO: f64 = 0.135;
const SHALLOW_ARC_MAX_END_TURN_DEG: f64 = 42.0;
const SHALLOW_ARC_END_WINDOW_FRACTION: f64 = 0.35;

#[inline]
pub(crate) fn circular_delta_deg(a: f64, b: f64) -> f64 {
    let mut d = (a - b).abs() % 360.0;
    if d > 180.0 {
        d = 360.0 - d;
    }
    d
}

#[inline]
pub(crate) fn segment_vector_angle_deg(dx: f64, dy: f64) -> f64 {
    let mut rad = (-dy).atan2(dx);
    if rad < 0.0 {
        rad += 2.0 * PI;
    }
    rad * 180.0 / PI
}

#[inline]
pub(crate) fn segment_has_geometry(seg: &DirectionSegment) -> bool {
    seg.dx.hypot(seg.dy) >= 1.0
}

#[inline]
pub(crate) fn angle_deg_to_direction_with_hints(
    angle_deg: f64,
    angle_tolerance_deg: f64,
    hints: ProfileRecognitionHints,
) -> Direction {
    let mut normalized = angle_deg % 360.0;
    if normalized < 0.0 {
        normalized += 360.0;
    }
    let cardinal_tolerance = if hints.has_any_diagonal() {
        (angle_tolerance_deg + 1.0).clamp(18.0, 25.0)
    } else {
        (angle_tolerance_deg + 5.5).clamp(22.5, 32.0)
    };
    if circular_delta_deg(normalized, 0.0) <= cardinal_tolerance {
        return Direction::Right;
    }
    if circular_delta_deg(normalized, 90.0) <= cardinal_tolerance {
        return Direction::Up;
    }
    if circular_delta_deg(normalized, 180.0) <= cardinal_tolerance {
        return Direction::Left;
    }
    if circular_delta_deg(normalized, 270.0) <= cardinal_tolerance {
        return Direction::Down;
    }
    if normalized < 90.0 {
        Direction::UpRight
    } else if normalized < 180.0 {
        Direction::UpLeft
    } else if normalized < 270.0 {
        Direction::DownLeft
    } else {
        Direction::DownRight
    }
}

#[inline]
fn shared_cardinal_between_diagonals(d1: Direction, d2: Direction) -> Direction {
    match (d1, d2) {
        (Direction::DownRight, Direction::DownLeft)
        | (Direction::DownLeft, Direction::DownRight) => Direction::Down,
        (Direction::UpRight, Direction::UpLeft) | (Direction::UpLeft, Direction::UpRight) => {
            Direction::Up
        }
        (Direction::DownRight, Direction::UpRight) | (Direction::UpRight, Direction::DownRight) => {
            Direction::Right
        }
        (Direction::DownLeft, Direction::UpLeft) | (Direction::UpLeft, Direction::DownLeft) => {
            Direction::Left
        }
        _ => Direction::None,
    }
}

#[inline]
fn is_diagonal_corner_fillet(a: Direction, b: Direction, c: Direction) -> bool {
    if !a.is_diagonal() || !c.is_diagonal() || a == c {
        return false;
    }
    let shared = shared_cardinal_between_diagonals(a, c);
    shared != Direction::None && b == shared
}

#[inline]
fn is_corner_fillet(a: Direction, b: Direction, c: Direction) -> bool {
    matches!(
        (a, b, c),
        (Direction::Down, Direction::DownRight, Direction::Right)
            | (Direction::Right, Direction::DownRight, Direction::Down)
            | (Direction::Down, Direction::DownLeft, Direction::Left)
            | (Direction::Left, Direction::DownLeft, Direction::Down)
            | (Direction::Up, Direction::UpRight, Direction::Right)
            | (Direction::Right, Direction::UpRight, Direction::Up)
            | (Direction::Up, Direction::UpLeft, Direction::Left)
            | (Direction::Left, Direction::UpLeft, Direction::Up)
    )
}

#[inline]
fn is_jitter_rebound(
    seg_a: &DirectionSegment,
    seg_b: &DirectionSegment,
    seg_c: &DirectionSegment,
    dpi_scale: f64,
) -> bool {
    let a = seg_a.dir;
    let b = seg_b.dir;
    let c = seg_c.dir;
    if a != c || a == Direction::None {
        return false;
    }
    let s = clamp_gesture_dpi_scale(dpi_scale);
    let has_geom =
        segment_has_geometry(seg_a) || segment_has_geometry(seg_b) || segment_has_geometry(seg_c);

    // 1. 180° 反向回弹抖动（覆盖全部 8 方向）：仅折叠极短手抖毛刺，绝不误杀 U-D-U / D-U-D
    if a.opposite() == b {
        let min_arm = seg_a.length.min(seg_c.length);
        return has_geom
            && seg_b.length > 1.5
            && seg_b.length <= 20.0 * s
            && min_arm >= 36.0 * s
            && seg_b.length < min_arm * 0.25;
    }

    // 2. 45° 正交 -> 邻近对角 -> 正交抖动（带几何长度保护，绝不吞掉 300px 主斜臂）
    let ortho_diag_ortho = matches!(
        (a, b),
        (Direction::Down, Direction::DownRight | Direction::DownLeft)
            | (Direction::Up, Direction::UpRight | Direction::UpLeft)
            | (Direction::Left, Direction::UpLeft | Direction::DownLeft)
            | (Direction::Right, Direction::UpRight | Direction::DownRight)
    );
    if ortho_diag_ortho {
        if !has_geom {
            return true;
        }
        let max_arm = seg_a.length.max(seg_c.length);
        let max_jitter_px = (44.0 * s).max((seg_a.length + seg_c.length) * 0.16);
        return seg_b.length <= max_jitter_px && seg_b.length < max_arm * 0.55;
    }

    // 3. 45° 对角 -> 邻近正交 -> 对角抖动（如 DR-D-DR；严防误伤 DR-UR-DR）
    let diag_ortho_diag = matches!(
        (a, b),
        (Direction::DownRight, Direction::Down | Direction::Right)
            | (Direction::DownLeft, Direction::Down | Direction::Left)
            | (Direction::UpRight, Direction::Up | Direction::Right)
            | (Direction::UpLeft, Direction::Up | Direction::Left)
    );
    if diag_ortho_diag {
        if !has_geom {
            return true;
        }
        let max_arm = seg_a.length.max(seg_c.length);
        let max_jitter_px = (44.0 * s).max((seg_a.length + seg_c.length) * 0.16);
        return seg_b.length <= max_jitter_px && seg_b.length < max_arm * 0.55;
    }

    false
}

#[inline]
fn complete_incomplete_fillet(known: Direction, diagonal: Direction) -> Option<Direction> {
    match (diagonal, known) {
        (Direction::DownRight, Direction::Down) => Some(Direction::Right),
        (Direction::DownRight, Direction::Right) => Some(Direction::Down),
        (Direction::DownLeft, Direction::Down) => Some(Direction::Left),
        (Direction::DownLeft, Direction::Left) => Some(Direction::Down),
        (Direction::UpRight, Direction::Up) => Some(Direction::Right),
        (Direction::UpRight, Direction::Right) => Some(Direction::Up),
        (Direction::UpLeft, Direction::Up) => Some(Direction::Left),
        (Direction::UpLeft, Direction::Left) => Some(Direction::Up),
        _ => None,
    }
}

#[inline]
pub(crate) fn is_adjacent_45_deg(a: Direction, b: Direction) -> bool {
    if a == Direction::None || b == Direction::None || a == b {
        return false;
    }
    circular_delta_deg(a.center_deg(), b.center_deg()) <= 46.0
}

#[inline]
fn orthogonal_pair_to_diagonal(code: &str) -> Direction {
    match code {
        "U-R" | "R-U" => Direction::UpRight,
        "U-L" | "L-U" => Direction::UpLeft,
        "D-R" | "R-D" => Direction::DownRight,
        "D-L" | "L-D" => Direction::DownLeft,
        _ => Direction::None,
    }
}

/// 迭代式 Ramer-Douglas-Peucker 折线骨架提取与真实拐点分析（零递归风险，支持 4096 点亚毫秒级计算）。
pub fn analyze_polyline_corners(pts: &[TrackPoint], dpi_scale: f64) -> PolylineCornerMetrics {
    let mut out = PolylineCornerMetrics::default();
    if pts.len() < 3 {
        return out;
    }

    let s = clamp_gesture_dpi_scale(dpi_scale);
    let first = pts[0];
    let last = *pts.last().unwrap();
    let net_dx = (last.x - first.x) as f64;
    let net_dy = (last.y - first.y) as f64;
    let chord = net_dx.hypot(net_dy);
    let mut total_len = 0.0;
    for w in pts.windows(2) {
        total_len += ((w[1].x - w[0].x) as f64).hypot((w[1].y - w[0].y) as f64);
    }
    if total_len < 12.0 * s {
        return out;
    }

    let eps = (chord.max(total_len * 0.5) * 0.085).clamp(10.0 * s, 26.0 * s);
    let mut keep = vec![0u8; pts.len()];
    keep[0] = 1;
    keep[pts.len() - 1] = 1;

    let mut stack = Vec::with_capacity(32);
    stack.push((0usize, pts.len() - 1));

    while let Some((start, end)) = stack.pop() {
        if end <= start + 1 {
            continue;
        }
        let ax = pts[start].x as f64;
        let ay = pts[start].y as f64;
        let bx = pts[end].x as f64;
        let by = pts[end].y as f64;
        let abx = bx - ax;
        let aby = by - ay;
        let ab_len = abx.hypot(aby);

        let mut max_dist = -1.0f64;
        let mut split_idx = start;
        for (i, pt) in pts.iter().enumerate().take(end).skip(start + 1) {
            let px = pt.x as f64 - ax;
            let py = pt.y as f64 - ay;
            let dist = if ab_len > 1e-6 {
                (px * aby - py * abx).abs() / ab_len
            } else {
                px.hypot(py)
            };
            if dist > max_dist {
                max_dist = dist;
                split_idx = i;
            }
        }
        if max_dist > eps && split_idx > start && split_idx < end {
            keep[split_idx] = 1;
            stack.push((start, split_idx));
            stack.push((split_idx, end));
        }
    }

    let mut verts = Vec::with_capacity(16);
    for (i, &k) in keep.iter().enumerate() {
        if k != 0 {
            verts.push(pts[i]);
        }
    }
    out.vertex_count = verts.len();
    if verts.len() < 3 {
        return out;
    }

    let min_arm_len = (16.0 * s).max(total_len * 0.12);
    for i in 1..(verts.len() - 1) {
        let dx1 = (verts[i].x - verts[i - 1].x) as f64;
        let dy1 = (verts[i].y - verts[i - 1].y) as f64;
        let dx2 = (verts[i + 1].x - verts[i].x) as f64;
        let dy2 = (verts[i + 1].y - verts[i].y) as f64;
        let l1 = dx1.hypot(dy1);
        let l2 = dx2.hypot(dy2);
        if l1 < 4.0 * s || l2 < 4.0 * s {
            continue;
        }
        let turn = circular_delta_deg(
            segment_vector_angle_deg(dx1, dy1),
            segment_vector_angle_deg(dx2, dy2),
        );
        if turn > out.max_corner_turn_deg {
            out.max_corner_turn_deg = turn;
        }
        if turn >= 36.0 && l1 >= min_arm_len && l2 >= min_arm_len {
            out.significant_corner_count += 1;
        }
    }
    out
}

pub(crate) fn compute_path_diagonal_metrics(pts: &[TrackPoint]) -> PathDiagonalMetrics {
    let mut m = PathDiagonalMetrics::default();
    if pts.len() < 4 {
        return m;
    }

    let first = pts[0];
    let last = *pts.last().unwrap();
    let net_dx = (last.x - first.x) as f64;
    let net_dy = (last.y - first.y) as f64;
    let chord = net_dx.hypot(net_dy);
    if chord < 1.0 {
        return m;
    }

    let mut cum_len = Vec::with_capacity(pts.len());
    cum_len.push(0.0);
    let mut total_len = 0.0;
    let mut max_perp_dist = 0.0f64;
    for i in 1..pts.len() {
        let seg_dx = (pts[i].x - pts[i - 1].x) as f64;
        let seg_dy = (pts[i].y - pts[i - 1].y) as f64;
        total_len += seg_dx.hypot(seg_dy);
        cum_len.push(total_len);

        let px = (pts[i].x - first.x) as f64;
        let py = (pts[i].y - first.y) as f64;
        let perp_dist = (px * net_dy - py * net_dx).abs() / chord;
        if perp_dist > max_perp_dist {
            max_perp_dist = perp_dist;
        }
    }
    if total_len < 1.0 {
        return m;
    }

    let start_target = total_len * SHALLOW_ARC_END_WINDOW_FRACTION;
    let end_target = total_len * (1.0 - SHALLOW_ARC_END_WINDOW_FRACTION);
    let mut start_idx = 1usize;
    while start_idx + 1 < pts.len() && cum_len[start_idx] < start_target {
        start_idx += 1;
    }
    let mut end_idx = pts.len() - 2;
    while end_idx > 0 && cum_len[end_idx] > end_target {
        end_idx -= 1;
    }

    let head_dx = (pts[start_idx].x - first.x) as f64;
    let head_dy = (pts[start_idx].y - first.y) as f64;
    let tail_dx = (last.x - pts[end_idx].x) as f64;
    let tail_dy = (last.y - pts[end_idx].y) as f64;
    if head_dx.hypot(head_dy) < 4.0 || tail_dx.hypot(tail_dy) < 4.0 {
        return m;
    }

    m.valid = true;
    m.chord = chord;
    m.total_len = total_len;
    m.straightness = chord / total_len;
    m.sagitta_ratio = max_perp_dist / chord;
    m.net_angle_deg = segment_vector_angle_deg(net_dx, net_dy);
    m.end_turn_deg = circular_delta_deg(
        segment_vector_angle_deg(head_dx, head_dy),
        segment_vector_angle_deg(tail_dx, tail_dy),
    );
    m
}

#[inline]
fn path_allows_single_diagonal(pts: Option<&[TrackPoint]>, target_diag: Direction) -> bool {
    let Some(pts) = pts else {
        return true;
    };
    if pts.len() < 4 {
        return true;
    }
    let m = compute_path_diagonal_metrics(pts);
    if !m.valid {
        return true;
    }
    circular_delta_deg(m.net_angle_deg, target_diag.center_deg())
        <= SINGLE_DIAG_MAX_NET_ANGLE_ERR_DEG
        && m.straightness >= SINGLE_DIAG_PATH_MIN_STRAIGHTNESS
        && m.sagitta_ratio <= SINGLE_DIAG_PATH_MAX_SAGITTA_RATIO
        && m.end_turn_deg <= SINGLE_DIAG_PATH_MAX_END_TURN_DEG
}

#[inline]
fn should_preserve_two_seg_diagonal(
    diag_seg: &DirectionSegment,
    card_seg: &DirectionSegment,
) -> bool {
    if !segment_has_geometry(diag_seg) || !segment_has_geometry(card_seg) {
        return false;
    }
    let net_dx = diag_seg.dx + card_seg.dx;
    let net_dy = diag_seg.dy + card_seg.dy;
    let chord = net_dx.hypot(net_dy);
    let path_len = diag_seg.length + card_seg.length;
    if chord < 1.0 || path_len < 1.0 {
        return false;
    }
    let diag_angle_err =
        circular_delta_deg(segment_vector_angle_deg(net_dx, net_dy), diag_seg.dir.center_deg());
    if diag_angle_err > SINGLE_DIAG_MAX_NET_ANGLE_ERR_DEG {
        return false;
    }
    let straightness = chord / path_len;
    let diag_share = diag_seg.length / path_len;
    if diag_seg.length >= card_seg.length * SINGLE_DIAG_TWO_SEG_DOMINANT_RATIO
        && straightness >= SINGLE_DIAG_TWO_SEG_MIN_STRAIGHTNESS
    {
        return true;
    }
    straightness >= SINGLE_DIAG_TWO_SEG_HIGH_STRAIGHTNESS
        && diag_share >= SINGLE_DIAG_MIN_DIAG_SHARE
}

#[inline]
fn should_preserve_triplet_diagonal(
    first_card: &DirectionSegment,
    mid_diag: &DirectionSegment,
    last_card: &DirectionSegment,
) -> bool {
    if !segment_has_geometry(first_card)
        || !segment_has_geometry(mid_diag)
        || !segment_has_geometry(last_card)
    {
        return false;
    }
    let net_dx = first_card.dx + mid_diag.dx + last_card.dx;
    let net_dy = first_card.dy + mid_diag.dy + last_card.dy;
    let chord = net_dx.hypot(net_dy);
    let path_len = first_card.length + mid_diag.length + last_card.length;
    if chord < 1.0 || path_len < 1.0 {
        return false;
    }
    let diag_angle_err =
        circular_delta_deg(segment_vector_angle_deg(net_dx, net_dy), mid_diag.dir.center_deg());
    if diag_angle_err > SINGLE_DIAG_MAX_NET_ANGLE_ERR_DEG {
        return false;
    }
    let straightness = chord / path_len;
    let diag_share = mid_diag.length / path_len;
    let max_arm = first_card.length.max(last_card.length);
    straightness >= SINGLE_DIAG_TRIPLET_MIN_STRAIGHTNESS
        && diag_share >= SINGLE_DIAG_MIN_DIAG_SHARE
        && mid_diag.length >= max_arm * SINGLE_DIAG_TRIPLET_DOMINANT_ARM_RATIO
}

#[inline]
fn merge_two_segments(
    target_dir: Direction,
    a: DirectionSegment,
    b: DirectionSegment,
) -> DirectionSegment {
    DirectionSegment {
        dir: target_dir,
        length: a.length + b.length,
        dx: a.dx + b.dx,
        dy: a.dy + b.dy,
    }
}

#[inline]
fn merge_three_segments(
    target_dir: Direction,
    a: DirectionSegment,
    b: DirectionSegment,
    c: DirectionSegment,
) -> DirectionSegment {
    DirectionSegment {
        dir: target_dir,
        length: a.length + b.length + c.length,
        dx: a.dx + b.dx + c.dx,
        dy: a.dy + b.dy + c.dy,
    }
}

#[inline]
fn sharp_diagonal_partner(cardinal: Direction, diagonal: Direction) -> Direction {
    match (cardinal, diagonal) {
        (Direction::Down, Direction::UpRight) => Direction::DownRight,
        (Direction::Down, Direction::UpLeft) => Direction::DownLeft,
        (Direction::Up, Direction::DownRight) => Direction::UpRight,
        (Direction::Up, Direction::DownLeft) => Direction::UpLeft,
        (Direction::Right, Direction::DownLeft) => Direction::DownRight,
        (Direction::Right, Direction::UpLeft) => Direction::UpRight,
        (Direction::Left, Direction::DownRight) => Direction::DownLeft,
        (Direction::Left, Direction::UpRight) => Direction::UpLeft,
        _ => Direction::None,
    }
}

#[inline]
fn tilt_toward_diagonal_deg(
    seg: &DirectionSegment,
    cardinal: Direction,
    target_diag: Direction,
) -> f64 {
    if seg.dx.hypot(seg.dy) < 1.0 {
        return 0.0;
    }
    let (primary, side) = match cardinal {
        Direction::Down => (
            seg.dy,
            match target_diag {
                Direction::DownRight => seg.dx,
                Direction::DownLeft => -seg.dx,
                _ => 0.0,
            },
        ),
        Direction::Up => (
            -seg.dy,
            match target_diag {
                Direction::UpRight => seg.dx,
                Direction::UpLeft => -seg.dx,
                _ => 0.0,
            },
        ),
        Direction::Right => (
            seg.dx,
            match target_diag {
                Direction::DownRight => seg.dy,
                Direction::UpRight => -seg.dy,
                _ => 0.0,
            },
        ),
        Direction::Left => (
            -seg.dx,
            match target_diag {
                Direction::DownLeft => seg.dy,
                Direction::UpLeft => -seg.dy,
                _ => 0.0,
            },
        ),
        _ => (0.0, 0.0),
    };
    if primary <= 1e-6 || side <= 0.0 {
        return 0.0;
    }
    side.atan2(primary) * 180.0 / PI
}

fn compress_segments(segs: &mut Vec<DirectionSegment>) {
    let mut out: Vec<DirectionSegment> = Vec::with_capacity(segs.len());
    for &s in segs.iter() {
        if s.dir == Direction::None || s.length <= 0.0 {
            continue;
        }
        if let Some(last) = out.last_mut()
            && last.dir == s.dir
        {
            last.length += s.length;
            last.dx += s.dx;
            last.dy += s.dy;
        } else {
            out.push(s);
        }
    }
    *segs = out;
}

#[inline]
fn segment_angle_or_center_deg(seg: &DirectionSegment) -> f64 {
    if segment_has_geometry(seg) {
        segment_vector_angle_deg(seg.dx, seg.dy)
    } else {
        seg.dir.center_deg()
    }
}

/// V / ∧ / < / > / W / M 尖角双对角还原（1:1 对齐 `resolveSharpDiagonalSegments`）。
pub fn resolve_sharp_diagonal_segments(current: &mut [DirectionSegment]) {
    if current.len() < 2 {
        return;
    }

    // 1. 正交 + 135° 反向跨象限对角（如手写 V 左笔稍陡初判 D-UR 或右笔稍陡初判 DR-U）
    let mut changed = true;
    while changed {
        changed = false;
        for i in 0..(current.len() - 1) {
            let a_dir = current[i].dir;
            let b_dir = current[i + 1].dir;
            if !a_dir.is_diagonal() && b_dir.is_diagonal() {
                let partner = sharp_diagonal_partner(a_dir, b_dir);
                if partner != Direction::None
                    && tilt_toward_diagonal_deg(&current[i], a_dir, partner)
                        >= SHARP_DIAGONAL_PAIR_MIN_TILT_DEG
                {
                    current[i].dir = partner;
                    changed = true;
                }
            } else if a_dir.is_diagonal() && !b_dir.is_diagonal() {
                let partner = sharp_diagonal_partner(b_dir, a_dir);
                if partner != Direction::None
                    && tilt_toward_diagonal_deg(&current[i + 1], b_dir, partner)
                        >= SHARP_DIAGONAL_PAIR_MIN_TILT_DEG
                {
                    current[i + 1].dir = partner;
                    changed = true;
                }
            }
        }
    }

    // 2. 两段 180° 反向正交且向同一侧大幅张开的对称窄尖角（带两臂最小长度比 >= 30% 护栏）
    if current.len() == 2 && current[0].dir.opposite_cardinal() == current[1].dir {
        let max_arm = current[0].length.max(current[1].length);
        let min_arm = current[0].length.min(current[1].length);
        let arms_balanced = (!segment_has_geometry(&current[0])
            && !segment_has_geometry(&current[1]))
            || (max_arm > 1e-6 && min_arm >= max_arm * NARROW_CHEVRON_MIN_ARM_RATIO);
        let try_promote = |segs: &mut [DirectionSegment], diag0: Direction, diag1: Direction| {
            if !arms_balanced {
                return false;
            }
            let t0 = tilt_toward_diagonal_deg(&segs[0], segs[0].dir, diag0);
            let t1 = tilt_toward_diagonal_deg(&segs[1], segs[1].dir, diag1);
            if t0 >= NARROW_CHEVRON_EACH_MIN_TILT_DEG
                && t1 >= NARROW_CHEVRON_EACH_MIN_TILT_DEG
                && (t0 + t1) >= NARROW_CHEVRON_TOTAL_SPREAD_DEG
            {
                segs[0].dir = diag0;
                segs[1].dir = diag1;
                true
            } else {
                false
            }
        };

        let pairs = match current[0].dir {
            Direction::Down => Some((
                (Direction::DownRight, Direction::UpRight),
                (Direction::DownLeft, Direction::UpLeft),
            )),
            Direction::Up => Some((
                (Direction::UpRight, Direction::DownRight),
                (Direction::UpLeft, Direction::DownLeft),
            )),
            Direction::Right => Some((
                (Direction::DownRight, Direction::DownLeft),
                (Direction::UpRight, Direction::UpLeft),
            )),
            Direction::Left => Some((
                (Direction::DownLeft, Direction::DownRight),
                (Direction::UpLeft, Direction::UpRight),
            )),
            _ => None,
        };
        if let Some(((a0, a1), (b0, b1))) = pairs
            && !try_promote(current, a0, a1)
        {
            let _ = try_promote(current, b0, b1);
        }
    }
}

/// 几何段完整化简管线（1:1 复刻 `simplifySegmentsDetailed`）。
pub fn simplify_segments_detailed(
    mut current: Vec<DirectionSegment>,
    raw_pts: Option<&[TrackPoint]>,
    dpi_scale: f64,
    angle_tolerance_deg: f64,
    hints: ProfileRecognitionHints,
) -> Vec<DirectionSegment> {
    let s = clamp_gesture_dpi_scale(dpi_scale);
    compress_segments(&mut current);

    // 预清洗：起笔极短相邻 45° 偏斜吸收进紧邻主斜臂（如 D:29px -> DL:382px -> ...）
    if current.len() >= 3
        && segment_has_geometry(&current[0])
        && segment_has_geometry(current.last().unwrap())
        && is_adjacent_45_deg(current[0].dir, current[1].dir)
        && !current[0].dir.is_diagonal()
        && current[1].dir.is_diagonal()
    {
        let delta = circular_delta_deg(
            segment_angle_or_center_deg(&current[0]),
            segment_angle_or_center_deg(&current[1]),
        );
        if current[0].length <= (36.0 * s).max(current[1].length * SHORT_HEAD_SKEW_MAX_RATIO)
            && current[1].length >= 80.0 * s
            && delta <= 48.0
        {
            let merged = merge_two_segments(current[1].dir, current[0], current[1]);
            current[1] = merged;
            current.remove(0);
        }
    }

    let mut modified = true;
    while modified && current.len() >= 3 {
        modified = false;
        let mut next: Vec<DirectionSegment> = Vec::with_capacity(current.len());
        let mut i = 0usize;
        while i < current.len() {
            // 1. 四段平滑半圆弧还原：R-DR-DL-L -> R-D-L（覆盖全部 8 种对称圆弧，带巨型双对角保护）
            if i + 3 < current.len() {
                let a = current[i].dir;
                let d1 = current[i + 1].dir;
                let d2 = current[i + 2].dir;
                let c = current[i + 3].dir;
                let shared = shared_cardinal_between_diagonals(d1, d2);
                let has_geom4 =
                    segment_has_geometry(&current[i]) && segment_has_geometry(&current[i + 3]);
                let mid_not_huge_chevron = !has_geom4
                    || ((current[i + 1].length + current[i + 2].length)
                        <= (260.0 * s)
                            .max((current[i].length + current[i + 3].length) * 2.2));
                if shared != Direction::None
                    && mid_not_huge_chevron
                    && is_corner_fillet(a, d1, shared)
                    && is_corner_fillet(shared, d2, c)
                {
                    next.push(current[i]);
                    next.push(merge_two_segments(shared, current[i + 1], current[i + 2]));
                    next.push(current[i + 3]);
                    i += 4;
                    modified = true;
                    continue;
                }
            }

            // 1b. 180° 急折发卡弯吸收（专治 L-R-D / R-L-D 等折返接正交第三笔的微弯毛刺）
            if i + 3 < current.len() {
                let a = current[i].dir;
                let b = current[i + 1].dir;
                let c = current[i + 2].dir;
                let d = current[i + 3].dir;
                let opp_a = a.opposite_cardinal();
                if opp_a != Direction::None && c == opp_a && d != a && d != c {
                    let b_is_minor_bend = (b.is_diagonal()
                        && (complete_incomplete_fillet(a, b).is_some()
                            || complete_incomplete_fillet(c, b).is_some()))
                        || (!b.is_diagonal() && b != a && b != c);
                    let arm_min = current[i].length.min(current[i + 2].length);
                    let d_len = current[i + 3].length;
                    let d_is_substantial_ortho = !d.is_diagonal()
                        || (complete_incomplete_fillet(c, d).is_some() && d_len >= 22.0 * s);
                    if b_is_minor_bend
                        && d_is_substantial_ortho
                        && current[i + 1].length <= 36.0 * s
                        && current[i + 1].length < arm_min * 0.42
                        && current[i + 1].length < d_len * 0.50
                    {
                        next.push(current[i]);
                        next.push(current[i + 2]);
                        next.push(current[i + 3]);
                        i += 4;
                        modified = true;
                        continue;
                    }
                }
            }

            if i + 2 < current.len() {
                let a = current[i].dir;
                let b = current[i + 1].dir;
                let c = current[i + 2].dir;
                let has_geom3 = segment_has_geometry(&current[i])
                    || segment_has_geometry(&current[i + 1])
                    || segment_has_geometry(&current[i + 2]);

                if is_jitter_rebound(&current[i], &current[i + 1], &current[i + 2], s) {
                    next.push(merge_three_segments(
                        a,
                        current[i],
                        current[i + 1],
                        current[i + 2],
                    ));
                    i += 3;
                    modified = true;
                    continue;
                }

                if is_corner_fillet(a, b, c) {
                    let allow_single_diag =
                        current.len() != 3 || path_allows_single_diagonal(raw_pts, b);
                    if allow_single_diag
                        && should_preserve_triplet_diagonal(
                            &current[i],
                            &current[i + 1],
                            &current[i + 2],
                        )
                    {
                        next.push(merge_three_segments(
                            b,
                            current[i],
                            current[i + 1],
                            current[i + 2],
                        ));
                        i += 3;
                        modified = true;
                        continue;
                    }
                    // 有界圆角保护（Issue #78）：中间斜臂压倒两侧极短过渡段时绝不删主斜臂
                    if has_geom3
                        && current[i + 1].length
                            > (110.0 * s).max((current[i].length + current[i + 2].length) * 0.68)
                    {
                        let min_side = current[i].length.min(current[i + 2].length);
                        if min_side <= 45.0 * s && min_side < current[i + 1].length * 0.25 {
                            if current[i].length <= current[i + 2].length {
                                next.push(merge_two_segments(b, current[i], current[i + 1]));
                                next.push(current[i + 2]);
                            } else {
                                next.push(current[i]);
                                next.push(merge_two_segments(b, current[i + 1], current[i + 2]));
                            }
                            i += 3;
                            modified = true;
                            continue;
                        }
                        // 三段均为巨幅有效段时完整保留，不强行抹杀长斜臂
                        next.push(current[i]);
                        i += 1;
                        continue;
                    }
                    next.push(current[i]);
                    next.push(current[i + 2]);
                    i += 3;
                    modified = true;
                    continue;
                }

                if is_diagonal_corner_fillet(a, b, c) {
                    let min_diag = current[i].length.min(current[i + 2].length);
                    let b_is_short_corner_arc =
                        !has_geom3 || current[i + 1].length <= (60.0 * s).max(min_diag * 0.50);
                    if b_is_short_corner_arc {
                        next.push(current[i]);
                        next.push(current[i + 2]);
                        i += 3;
                        modified = true;
                        continue;
                    }
                }

                // 回中点锐角对角过渡吸收（如 T 形 L-R-D 典型轨迹 L-R-DL-D）
                {
                    let opp_a = a.opposite_cardinal();
                    let b_not_huge_main_arm = !has_geom3
                        || current[i + 1].length
                            <= (120.0 * s).max((current[i].length + current[i + 2].length) * 0.90);
                    if opp_a != Direction::None
                        && b_not_huge_main_arm
                        && !c.is_diagonal()
                        && c != a
                        && c != opp_a
                        && b.is_diagonal()
                        && is_corner_fillet(opp_a, b, c)
                    {
                        next.push(current[i]);
                        next.push(merge_two_segments(c, current[i + 1], current[i + 2]));
                        i += 3;
                        modified = true;
                        continue;
                    }
                }

                // 反向夹心单对角圆弧：同时支持进弯与出弯对角（如 R-DR-L / R-DL-L -> R-D-L）
                let opp_a = a.opposite_cardinal();
                if opp_a != Direction::None && c == opp_a {
                    let mid = complete_incomplete_fillet(a, b)
                        .or_else(|| complete_incomplete_fillet(c, b));
                    if let Some(mid_dir) = mid {
                        next.push(current[i]);
                        next.push(DirectionSegment {
                            dir: mid_dir,
                            length: current[i + 1].length,
                            dx: current[i + 1].dx,
                            dy: current[i + 1].dy,
                        });
                        next.push(current[i + 2]);
                        i += 3;
                        modified = true;
                        continue;
                    }
                }

                // 三段未拉平圆弧双对角（如 R-DR-DL -> R-D-DL）或弧臂 V 合并
                let shared_tail = shared_cardinal_between_diagonals(b, c);
                if shared_tail != Direction::None && is_corner_fillet(a, b, shared_tail) {
                    let tilt_a = tilt_toward_diagonal_deg(&current[i], a, b);
                    let is_arc_arm_bend = tilt_a >= ARC_ARM_DIAGONAL_MERGE_MIN_TILT_DEG
                        || (tilt_a >= ARC_ARM_SHORT_BEND_MERGE_MIN_TILT_DEG
                            && current[i + 1].length
                                < current[i + 2].length * ARC_ARM_SHORT_BEND_MAX_RATIO);
                    if is_arc_arm_bend {
                        next.push(merge_two_segments(b, current[i], current[i + 1]));
                        next.push(current[i + 2]);
                        i += 3;
                        modified = true;
                        continue;
                    }
                    let b_not_huge_diag = !has_geom3
                        || current[i + 1].length <= (150.0 * s).max(current[i].length * 1.6);
                    if b_not_huge_diag {
                        next.push(current[i]);
                        next.push(DirectionSegment {
                            dir: shared_tail,
                            length: current[i + 1].length,
                            dx: current[i + 1].dx,
                            dy: current[i + 1].dy,
                        });
                        next.push(current[i + 2]);
                        i += 3;
                        modified = true;
                        continue;
                    }
                }
            }

            next.push(current[i]);
            i += 1;
        }
        current = next;
        compress_segments(&mut current);
    }

    // 尾段短微平惯性吸收（如 DL:423 -> DR:416(332°) -> R:52(347°)）
    if current.len() >= 3 {
        let prev = current[current.len() - 2];
        let tail = *current.last().unwrap();
        if segment_has_geometry(&prev)
            && segment_has_geometry(&tail)
            && prev.dir.is_diagonal()
            && !tail.dir.is_diagonal()
            && is_adjacent_45_deg(prev.dir, tail.dir)
        {
            let delta = circular_delta_deg(
                segment_angle_or_center_deg(&prev),
                segment_angle_or_center_deg(&tail),
            );
            if delta < SHORT_TAIL_SKEW_MAX_DELTA_DEG
                && tail.length <= (85.0 * s).max(prev.length * SHORT_TAIL_SKEW_MAX_RATIO)
            {
                let merged = merge_two_segments(prev.dir, prev, tail);
                let idx = current.len() - 2;
                current[idx] = merged;
                current.pop();
            }
        }
    }

    // 三路几何判别：处理 2 段相邻 45° 序列（如 D+DR 或 DR+R），根治“非 DR 即强改 D-R”悬崖误杀
    let resolve_two_seg_adjacent_45 = |segs: &mut Vec<DirectionSegment>, diag_is_second: bool| -> bool {
        let seg0 = segs[0];
        let seg1 = segs[1];
        let card_seg = if diag_is_second { seg0 } else { seg1 };
        let diag_seg = if diag_is_second { seg1 } else { seg0 };
        let Some(completed) = complete_incomplete_fillet(card_seg.dir, diag_seg.dir) else {
            return false;
        };

        let has_geom = segment_has_geometry(&seg0) && segment_has_geometry(&seg1);
        if !has_geom {
            if diag_is_second {
                segs[1].dir = completed;
            } else {
                segs[0].dir = completed;
            }
            return true;
        }

        let net_dx = seg0.dx + seg1.dx;
        let net_dy = seg0.dy + seg1.dy;
        let net_angle_deg = segment_vector_angle_deg(net_dx, net_dy);
        let seg_angle_delta = circular_delta_deg(
            segment_angle_or_center_deg(&seg0),
            segment_angle_or_center_deg(&seg1),
        );
        let path_metrics = raw_pts
            .map(compute_path_diagonal_metrics)
            .unwrap_or_default();
        let corner_metrics = raw_pts
            .map(|p| analyze_polyline_corners(p, s))
            .unwrap_or_default();

        // 情况 A：单斜线微弧保护 -> 直接合并为目标对角方向
        if path_allows_single_diagonal(raw_pts, diag_seg.dir)
            && should_preserve_two_seg_diagonal(&diag_seg, &card_seg)
        {
            segs[0] = merge_two_segments(diag_seg.dir, seg0, seg1);
            segs.pop();
            return true;
        }

        // 情况 B：单笔微弧/共线防误升格（Issue #78 核心防线）
        let tiny_bend_single_stroke = seg_angle_delta < ADJACENT_TWO_SEG_COLLINEAR_MAX_DELTA_DEG;
        let short_tail_drift = diag_is_second
            && seg1.length < (24.0 * s).max(seg0.length * 0.18)
            && seg_angle_delta < 40.0;
        let strict_diag_competition = hints.has_diagonal(diag_seg.dir);
        let mut blocked_by_strict_corner_gate = false;
        if strict_diag_competition && diag_is_second {
            let tail_err_to_target = circular_delta_deg(
                segment_angle_or_center_deg(&seg1),
                completed.center_deg(),
            );
            let has_real_corner = seg_angle_delta >= STRICT_DIAGONAL_ORTHO_MIN_TURN_DELTA_DEG
                && (tail_err_to_target <= STRICT_DIAGONAL_ORTHO_MAX_TARGET_ERR_DEG
                    || (path_metrics.valid
                        && path_metrics.end_turn_deg >= STRICT_DIAGONAL_ORTHO_MIN_END_TURN_DEG)
                    || corner_metrics.significant_corner_count > 0);
            if !has_real_corner {
                blocked_by_strict_corner_gate = true;
            }
        }

        if tiny_bend_single_stroke || short_tail_drift || blocked_by_strict_corner_gate {
            let single_dir =
                angle_deg_to_direction_with_hints(net_angle_deg, angle_tolerance_deg, hints);
            let resolved_dir = if single_dir == card_seg.dir || single_dir == diag_seg.dir {
                single_dir
            } else if circular_delta_deg(net_angle_deg, diag_seg.dir.center_deg())
                < circular_delta_deg(net_angle_deg, card_seg.dir.center_deg())
            {
                diag_seg.dir
            } else {
                card_seg.dir
            };
            segs[0] = merge_two_segments(resolved_dir, seg0, seg1);
            segs.pop();
            return true;
        }

        // 情况 C：确认存在真实折角，按原有圆角补全语义处理
        if diag_is_second {
            segs[1].dir = completed;
        } else if segs[0].length < segs[1].length * 0.40 {
            segs.remove(0);
        } else {
            segs[0].dir = completed;
        }
        true
    };

    let mut fillet_modified = true;
    while fillet_modified && current.len() >= 2 {
        fillet_modified = false;
        if current.len() == 2 {
            if complete_incomplete_fillet(current[0].dir, current[1].dir).is_some() {
                fillet_modified = resolve_two_seg_adjacent_45(&mut current, true);
            } else if complete_incomplete_fillet(current[1].dir, current[0].dir).is_some() {
                fillet_modified = resolve_two_seg_adjacent_45(&mut current, false);
            }
        } else if let Some(completed) =
            complete_incomplete_fillet(current[current.len() - 2].dir, current.last().unwrap().dir)
        {
            let prev_prev = current[current.len() - 3].dir;
            let opp_prev_prev = prev_prev.opposite_cardinal();
            let back = *current.last().unwrap();
            let prev_len = current[current.len() - 2].length;
            let has_geom_back = segment_has_geometry(&back);

            if opp_prev_prev != Direction::None && completed == opp_prev_prev {
                let min_reverse_len = if current.len() >= 5 {
                    (16.0 * s).max(prev_len * 0.14)
                } else {
                    16.0 * s
                };
                if !has_geom_back || back.length >= min_reverse_len {
                    current.last_mut().unwrap().dir = completed;
                } else {
                    current.pop();
                }
                fillet_modified = true;
            } else if completed == prev_prev {
                let is_short_droop =
                    !has_geom_back || back.length <= (95.0 * s).max(prev_len * 0.75);
                if is_short_droop {
                    current.pop();
                    fillet_modified = true;
                }
            } else if (opp_prev_prev != Direction::None
                && current[current.len() - 2].dir == opp_prev_prev
                && back.length >= 22.0 * s
                && back.length >= prev_len * 0.25)
                || (back.length >= 24.0 * s && back.length >= prev_len * 0.45)
            {
                current.last_mut().unwrap().dir = completed;
                fillet_modified = true;
            } else {
                current.pop();
                fillet_modified = true;
            }
        }

        if current.len() >= 3 {
            if let Some(invented) = complete_incomplete_fillet(current[1].dir, current[0].dir) {
                let is_reversing_three_seg = current[2].dir.opposite_cardinal() != Direction::None
                    && invented == current[2].dir.opposite_cardinal();
                let drop_ratio = if is_reversing_three_seg { 0.22 } else { 0.40 };
                if current[0].length < current[1].length * drop_ratio {
                    current.remove(0);
                } else {
                    current[0].dir = invented;
                }
                fillet_modified = true;
            } else if current.len() == 3
                && current[0].dir.is_diagonal()
                && !current[1].dir.is_diagonal()
                && !current[2].dir.is_diagonal()
            {
                // 首段微斜折返归一（实机轨迹 DL-R-D -> L-R-D）
                let opp_second = current[1].dir.opposite_cardinal();
                let err_to_opp = circular_delta_deg(
                    segment_angle_or_center_deg(&current[0]),
                    opp_second.center_deg(),
                );
                let allow_first_diag_normalize = !segment_has_geometry(&current[0])
                    || err_to_opp <= 38.0
                    || current[0].length <= current[1].length * 1.4;
                if opp_second != Direction::None
                    && allow_first_diag_normalize
                    && is_corner_fillet(opp_second, current[0].dir, current[2].dir)
                {
                    current[0].dir = opp_second;
                    fillet_modified = true;
                }
            }
        }
        compress_segments(&mut current);
    }

    resolve_sharp_diagonal_segments(&mut current);
    compress_segments(&mut current);

    // 比例闭合过冲裁剪（Issue #499）：大尺寸闭合方框收笔轻微越过起笔角形成第 5 段时安全裁除
    if current.len() == 5
        && segment_has_geometry(&current[0])
        && segment_has_geometry(&current[4])
        && is_closed_ortho_box_directions(
            current[0].dir,
            current[1].dir,
            current[2].dir,
            current[3].dir,
        )
        && current[4].dir == current[0].dir
    {
        let max_overshoot_len = current[0].length.min(current[2].length) * 0.25;
        if current[4].length <= max_overshoot_len && current[3].length >= current[1].length * 0.60 {
            current.pop();
        }
    }

    current
}

/// 离散方向段平滑与转弯圆弧折叠算法（无坐标静态兼容入口）。
pub fn simplify_directions(raw: &[Direction]) -> Vec<Direction> {
    let segs: Vec<DirectionSegment> = raw.iter().copied().map(DirectionSegment::discrete).collect();
    simplify_segments_detailed(segs, None, 1.0, 22.5, ProfileRecognitionHints::default())
        .into_iter()
        .map(|s| s.dir)
        .collect()
}

fn collapse_shallow_diagonal_arc(
    code: &str,
    pts: &[TrackPoint],
    min_segment_distance: i32,
    dpi_scale: f64,
    hints: ProfileRecognitionHints,
) -> String {
    let target_diag = orthogonal_pair_to_diagonal(code);
    if target_diag == Direction::None || pts.len() < 4 {
        return code.to_string();
    }

    let s = clamp_gesture_dpi_scale(dpi_scale);
    let m = compute_path_diagonal_metrics(pts);
    let min_required_len =
        compute_scaled_gesture_min_segment_px(min_segment_distance, s).max(24.0 * s);
    if !m.valid || m.chord < min_required_len || m.total_len < min_required_len {
        return code.to_string();
    }

    let has_diag = hints.has_diagonal(target_diag);
    let max_err = if has_diag {
        19.0
    } else {
        SHALLOW_ARC_MAX_NET_ANGLE_ERR_DEG
    };
    let min_straight = if has_diag {
        0.935
    } else {
        SHALLOW_ARC_MIN_STRAIGHTNESS
    };
    let max_sagitta = if has_diag {
        0.145
    } else {
        SHALLOW_ARC_MAX_SAGITTA_RATIO
    };
    let max_end_turn = if has_diag {
        45.0
    } else {
        SHALLOW_ARC_MAX_END_TURN_DEG
    };

    let net_angle_err = circular_delta_deg(m.net_angle_deg, target_diag.center_deg());
    if net_angle_err > max_err
        || m.straightness < min_straight
        || m.sagitta_ratio > max_sagitta
        || m.end_turn_deg > max_end_turn
    {
        return code.to_string();
    }

    target_diag.to_code().to_string()
}

/// 单段直角路径转角补救与两段浅斜弧复核（1:1 复刻 `refineCodeWithPath`）。
pub fn refine_code_with_path(
    code: &str,
    pts: &[TrackPoint],
    min_segment_distance: i32,
    dpi_scale: f64,
    hints: ProfileRecognitionHints,
) -> String {
    if code.is_empty() || pts.len() < 3 {
        return code.to_string();
    }
    if orthogonal_pair_to_diagonal(code) != Direction::None {
        return collapse_shallow_diagonal_arc(code, pts, min_segment_distance, dpi_scale, hints);
    }
    if code.contains('-') {
        return code.to_string();
    }
    if !matches!(code, "U" | "D" | "L" | "R") {
        return code.to_string();
    }

    let s = clamp_gesture_dpi_scale(dpi_scale);
    let min_seg = compute_scaled_gesture_min_segment_px(min_segment_distance, s).round() as i32;
    let turn_seg = min_seg.min(((MAX_TURN_SEGMENT_DISTANCE_PX as f64) * s).round() as i32);
    let user_turn_floor = if min_segment_distance > 32 {
        (min_seg as f64 * 0.55).round() as i32
    } else {
        turn_seg + (4.0 * s).round() as i32
    };

    let n = pts.len();
    let sx = pts[0].x;
    let sy = pts[0].y;
    let ex = pts[n - 1].x;
    let ey = pts[n - 1].y;

    let strict_diag = hints.has_any_diagonal();
    let mut best_score = -1i32;
    let mut best_second_ortho = 0i32;

    let mut consider_turn = |first_primary: i32,
                             first_ortho: i32,
                             second_primary: i32,
                             second_ortho: i32| {
        if first_primary < (turn_seg * 2).max(min_seg) {
            return;
        }
        let second_length = second_ortho.abs();
        let base_floor = if strict_diag {
            user_turn_floor.max(min_seg)
        } else {
            user_turn_floor
        };
        let required_length = base_floor.max(first_primary * 16 / 100);
        if second_length < required_length {
            return;
        }
        if first_ortho.abs() * 2 > first_primary {
            return;
        }
        if strict_diag {
            if second_length * 2 < second_primary.abs() * 5 {
                return;
            }
        } else if second_length * 4 < second_primary.abs() * 5 {
            return;
        }
        let score = first_primary + second_length - first_ortho.abs() - second_primary.abs();
        if score > best_score {
            best_score = score;
            best_second_ortho = second_ortho;
        }
    };

    if code == "D" || code == "U" {
        for pt in pts.iter().take(n - 1).skip(1) {
            let first_primary = if code == "D" { pt.y - sy } else { sy - pt.y };
            let first_ortho = pt.x - sx;
            let second_primary = if code == "D" { ey - pt.y } else { pt.y - ey };
            let second_ortho = ex - pt.x;
            consider_turn(first_primary, first_ortho, second_primary, second_ortho);
        }
        if best_score >= 0 {
            return if best_second_ortho >= 0 {
                format!("{code}-R")
            } else {
                format!("{code}-L")
            };
        }
    } else {
        for pt in pts.iter().take(n - 1).skip(1) {
            let first_primary = if code == "R" { pt.x - sx } else { sx - pt.x };
            let first_ortho = pt.y - sy;
            let second_primary = if code == "R" { ex - pt.x } else { pt.x - ex };
            let second_ortho = ey - pt.y;
            consider_turn(first_primary, first_ortho, second_primary, second_ortho);
        }
        if best_score >= 0 {
            return if best_second_ortho >= 0 {
                format!("{code}-D")
            } else {
                format!("{code}-U")
            };
        }
    }

    code.to_string()
}

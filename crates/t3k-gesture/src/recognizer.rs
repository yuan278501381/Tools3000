//! 8 方向轨迹识别、防误触死区、圆角/毛刺折叠、乱晃反悔取消与预编译曲线模板相似度匹配引擎。
//!
//! 严格对照原 C++ `src/gesture/GestureRecognizer.{h,cpp}`：
//! - 预分配 4096 点轨迹缓冲 + 超长轨迹原地 2x 保极值降采样（0 堆扩容、保物理包围盒）；
//! - DPI 尺度无关最小段阈值、8 方向均衡/正交磁吸扇区、防抖圆角折叠与单段转角补救；
//! - 预编译多段方向曲线模板，热路径 0 堆分配执行 `$1` 连续曲线相似度匹配。

use std::f64::consts::PI;

use serde::{Deserialize, Serialize};

use crate::constants::{GESTURE_SHAPE_SAMPLE_COUNT, MAX_GESTURE_POINTS};
use crate::geometry::{
    ScreenRect, ShapeSamplePoint, TrackPoint, clamp_gesture_dpi_scale,
    compute_scale_invariant_path_topology, compute_scaled_gesture_min_segment_px,
};
use crate::shapes::{
    normalize_32_to_zero_mean_unit_rms, resample_polyline_32, score_normalized_shape,
};

/// 8 方向枚举。
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[repr(u8)]
pub enum Direction {
    #[default]
    None = 0,
    Up = 1,
    Down = 2,
    Left = 3,
    Right = 4,
    UpLeft = 5,
    UpRight = 6,
    DownLeft = 7,
    DownRight = 8,
}

impl Direction {
    pub const fn to_code(self) -> &'static str {
        match self {
            Self::Up => "U",
            Self::Down => "D",
            Self::Left => "L",
            Self::Right => "R",
            Self::UpLeft => "UL",
            Self::UpRight => "UR",
            Self::DownLeft => "DL",
            Self::DownRight => "DR",
            Self::None => "",
        }
    }

    pub const fn to_arrow(self) -> &'static str {
        match self {
            Self::Up => "↑",
            Self::Down => "↓",
            Self::Left => "←",
            Self::Right => "→",
            Self::UpLeft => "↖",
            Self::UpRight => "↗",
            Self::DownLeft => "↙",
            Self::DownRight => "↘",
            Self::None => "",
        }
    }

    pub const fn is_diagonal(self) -> bool {
        matches!(
            self,
            Self::UpLeft | Self::UpRight | Self::DownLeft | Self::DownRight
        )
    }

    pub const fn opposite(self) -> Self {
        match self {
            Self::Up => Self::Down,
            Self::Down => Self::Up,
            Self::Left => Self::Right,
            Self::Right => Self::Left,
            Self::UpLeft => Self::DownRight,
            Self::DownRight => Self::UpLeft,
            Self::UpRight => Self::DownLeft,
            Self::DownLeft => Self::UpRight,
            Self::None => Self::None,
        }
    }

    pub const fn unit_vector_screen(self) -> (f64, f64) {
        const INV_SQRT2: f64 = std::f64::consts::FRAC_1_SQRT_2;
        match self {
            Self::Up => (0.0, -1.0),
            Self::Down => (0.0, 1.0),
            Self::Left => (-1.0, 0.0),
            Self::Right => (1.0, 0.0),
            Self::UpLeft => (-INV_SQRT2, -INV_SQRT2),
            Self::UpRight => (INV_SQRT2, -INV_SQRT2),
            Self::DownLeft => (-INV_SQRT2, INV_SQRT2),
            Self::DownRight => (INV_SQRT2, INV_SQRT2),
            Self::None => (0.0, 0.0),
        }
    }

    pub fn from_token(tok: &str) -> Self {
        match tok.trim().to_ascii_uppercase().as_str() {
            "U" => Self::Up,
            "D" => Self::Down,
            "L" => Self::Left,
            "R" => Self::Right,
            "UL" => Self::UpLeft,
            "UR" => Self::UpRight,
            "DL" => Self::DownLeft,
            "DR" => Self::DownRight,
            _ => Self::None,
        }
    }
}

/// 将最多 15 段方向序列打包为 64 位整数（零堆分配快速比较键）。
pub fn pack_directions(dirs: &[Direction]) -> u64 {
    let count = dirs.len().min(15);
    let mut bits = (count as u64) & 0x0F;
    for (i, &d) in dirs.iter().take(count).enumerate() {
        bits |= ((d as u64) & 0x0F) << (4 * (i + 1));
    }
    bits
}

pub fn unpack_directions(bits: u64) -> Vec<Direction> {
    let count = (bits & 0x0F) as usize;
    let mut out = Vec::with_capacity(count);
    for i in 0..count {
        let raw = ((bits >> (4 * (i + 1))) & 0x0F) as u8;
        let dir = match raw {
            1 => Direction::Up,
            2 => Direction::Down,
            3 => Direction::Left,
            4 => Direction::Right,
            5 => Direction::UpLeft,
            6 => Direction::UpRight,
            7 => Direction::DownLeft,
            8 => Direction::DownRight,
            _ => Direction::None,
        };
        if dir != Direction::None {
            out.push(dir);
        }
    }
    out
}

pub fn directions_to_code(dirs: &[Direction]) -> String {
    let mut code = String::with_capacity(dirs.len() * 3);
    for (i, &d) in dirs.iter().enumerate() {
        if i > 0 {
            code.push('-');
        }
        code.push_str(d.to_code());
    }
    code
}

pub fn code_to_directions(code: &str) -> Vec<Direction> {
    code.split('-')
        .map(Direction::from_token)
        .filter(|&d| d != Direction::None)
        .collect()
}

pub fn directions_to_arrow_string(dirs: &[Direction]) -> String {
    dirs.iter().map(|d| d.to_arrow()).collect()
}

/// 单段对角未单独绑定时扩展为对应的两段直角（`DR -> D-R`）。
pub fn expand_single_diagonal_code(code: &str) -> Option<&'static str> {
    match code {
        "DR" => Some("D-R"),
        "DL" => Some("D-L"),
        "UR" => Some("U-R"),
        "UL" => Some("U-L"),
        _ => None,
    }
}

/// 活跃 Profile 对角绑定提示（自适应 4/8 方向扇区均衡）。
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct ProfileRecognitionHints {
    pub active_diagonal_mask: u8,
}

impl ProfileRecognitionHints {
    pub const BIT_UR: u8 = 1 << 0;
    pub const BIT_UL: u8 = 1 << 1;
    pub const BIT_DL: u8 = 1 << 2;
    pub const BIT_DR: u8 = 1 << 3;

    #[inline]
    pub const fn has_any_diagonal(self) -> bool {
        self.active_diagonal_mask != 0
    }
}

/// 手势识别参数配置。
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct RecognizerConfig {
    pub min_segment_distance: i32,
    pub sampling_interval: i32,
    pub angle_tolerance_deg: f64,
    pub max_directions: usize,
    pub enable_scribble_cancel: bool,
    pub dpi_scale: f64,
    pub profile_hints: ProfileRecognitionHints,
}

impl Default for RecognizerConfig {
    fn default() -> Self {
        Self {
            min_segment_distance: 14,
            sampling_interval: 2,
            angle_tolerance_deg: 22.5,
            max_directions: 10,
            enable_scribble_cancel: true,
            dpi_scale: 1.0,
            profile_hints: ProfileRecognitionHints::default(),
        }
    }
}

/// 手势空间几何上下文（一等公民）。
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct GestureSpatialContext {
    pub screen_bounds: ScreenRect,
    pub dpi_scale: f64,
}

/// 识别完成结果。
#[derive(Debug, Clone, PartialEq)]
pub struct GestureResult {
    pub code: String,
    pub directions: Vec<Direction>,
    pub raw_points: Vec<TrackPoint>,
    pub total_distance: f64,
    pub screen_bounds: ScreenRect,
    pub dpi_scale: f64,
}

impl GestureResult {
    pub fn is_valid(&self) -> bool {
        !self.directions.is_empty()
    }

    pub fn spatial_context(&self) -> GestureSpatialContext {
        GestureSpatialContext {
            screen_bounds: self.screen_bounds,
            dpi_scale: self.dpi_scale,
        }
    }
}

fn circular_delta_deg(a: f64, b: f64) -> f64 {
    let mut d = (a - b).abs() % 360.0;
    if d > 180.0 {
        d = 360.0 - d;
    }
    d
}

fn angle_deg_to_direction(
    angle_deg: f64,
    angle_tolerance_deg: f64,
    hints: ProfileRecognitionHints,
) -> Direction {
    let mut norm = angle_deg % 360.0;
    if norm < 0.0 {
        norm += 360.0;
    }
    let cardinal_tol = if hints.has_any_diagonal() {
        (angle_tolerance_deg + 1.0).clamp(18.0, 25.0)
    } else {
        (angle_tolerance_deg + 5.5).clamp(22.5, 32.0)
    };
    if circular_delta_deg(norm, 0.0) <= cardinal_tol {
        return Direction::Right;
    }
    if circular_delta_deg(norm, 90.0) <= cardinal_tol {
        return Direction::Up;
    }
    if circular_delta_deg(norm, 180.0) <= cardinal_tol {
        return Direction::Left;
    }
    if circular_delta_deg(norm, 270.0) <= cardinal_tol {
        return Direction::Down;
    }
    if norm < 90.0 {
        Direction::UpRight
    } else if norm < 180.0 {
        Direction::UpLeft
    } else if norm < 270.0 {
        Direction::DownLeft
    } else {
        Direction::DownRight
    }
}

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

/// 离散方向段平滑与转弯圆弧折叠算法。
pub fn simplify_directions(raw: &[Direction]) -> Vec<Direction> {
    let mut dirs: Vec<Direction> = Vec::with_capacity(raw.len());
    for &d in raw {
        if d != Direction::None && dirs.last().copied() != Some(d) {
            dirs.push(d);
        }
    }
    let mut changed = true;
    while changed && dirs.len() >= 3 {
        changed = false;
        let mut i = 1;
        while i + 1 < dirs.len() {
            if is_corner_fillet(dirs[i - 1], dirs[i], dirs[i + 1]) {
                dirs.remove(i);
                changed = true;
                continue;
            }
            if dirs[i - 1] == dirs[i + 1] && !dirs[i - 1].is_diagonal() && dirs[i].is_diagonal() {
                dirs.remove(i);
                if i < dirs.len() && dirs[i] == dirs[i - 1] {
                    dirs.remove(i);
                }
                changed = true;
                continue;
            }
            i += 1;
        }
    }
    dirs
}

/// 预编译多段方向曲线模板（零堆分配连续曲线相似度兜底匹配）。
#[derive(Debug, Clone)]
pub struct CompiledDirectionTemplate {
    pub code: String,
    pub bare_direction: String,
    pub segment_count: usize,
    pub norm_poly: [ShapeSamplePoint; GESTURE_SHAPE_SAMPLE_COUNT],
}

/// 编译方向编码集合为预编译模板表（严格跳过单段直线，杜绝多段降维误配单段）。
pub fn compile_direction_templates(candidates: &[(String, String)]) -> Vec<CompiledDirectionTemplate> {
    let mut out = Vec::new();
    for (full_code, bare_dir) in candidates {
        let dirs = code_to_directions(bare_dir);
        if dirs.len() < 2 {
            continue;
        }
        let mut poly = Vec::with_capacity(dirs.len() + 1);
        let mut cur = ShapeSamplePoint::new(0.0, 0.0);
        poly.push(cur);
        for d in &dirs {
            let (vx, vy) = d.unit_vector_screen();
            cur = ShapeSamplePoint::new(cur.x + vx, cur.y + vy);
            poly.push(cur);
        }
        if let Some(r32) = resample_polyline_32(&poly)
            && let Some(norm) = normalize_32_to_zero_mean_unit_rms(&r32)
        {
            out.push(CompiledDirectionTemplate {
                code: full_code.clone(),
                bare_direction: bare_dir.clone(),
                segment_count: dirs.len(),
                norm_poly: norm,
            });
        }
    }
    out
}

/// 在预编译方向曲线模板集中执行热路径零堆分配连续曲线相似度匹配。
pub fn match_best_compiled_direction_template(
    raw_points: &[TrackPoint],
    templates: &[CompiledDirectionTemplate],
    threshold_percent: i32,
) -> Option<(String, i32)> {
    if raw_points.len() < 4 || templates.is_empty() || threshold_percent >= 100 {
        return None;
    }
    let fpts: Vec<ShapeSamplePoint> = raw_points
        .iter()
        .map(|p| ShapeSamplePoint::new(p.x as f64, p.y as f64))
        .collect();
    let r32 = resample_polyline_32(&fpts)?;
    let user_norm = normalize_32_to_zero_mean_unit_rms(&r32)?;

    let mut best: Option<(&str, f64)> = None;
    for tpl in templates {
        if tpl.segment_count < 2 {
            continue;
        }
        let sc = score_normalized_shape(&user_norm, &tpl.norm_poly);
        if best.is_none_or(|(_, b)| sc > b) {
            best = Some((tpl.code.as_str(), sc));
        }
    }
    let (code, sc) = best?;
    let pct = sc.round() as i32;
    if pct >= threshold_percent.clamp(50, 99) {
        Some((code.to_string(), pct))
    } else {
        None
    }
}

/// 核心鼠标手势识别器（预分配 4096 点零扩容、拐点推进 + 死区过滤 + 反悔取消）。
pub struct GestureRecognizer {
    config: RecognizerConfig,
    points: Vec<TrackPoint>,
    directions: Vec<Direction>,
    segment_start: TrackPoint,
    peak_point: TrackPoint,
    current_direction: Direction,
    has_segment_start: bool,
    exceeded_max_complexity: bool,
    dynamic_sample_scale: f64,
    has_bounds: bool,
    bounds: ScreenRect,
}

impl GestureRecognizer {
    pub fn new(config: RecognizerConfig) -> Self {
        Self {
            config,
            points: Vec::with_capacity(MAX_GESTURE_POINTS),
            directions: Vec::with_capacity(16),
            segment_start: TrackPoint::default(),
            peak_point: TrackPoint::default(),
            current_direction: Direction::None,
            has_segment_start: false,
            exceeded_max_complexity: false,
            dynamic_sample_scale: 1.0,
            has_bounds: false,
            bounds: ScreenRect::default(),
        }
    }

    pub fn reset(&mut self) {
        self.points.clear();
        self.directions.clear();
        self.segment_start = TrackPoint::default();
        self.peak_point = TrackPoint::default();
        self.current_direction = Direction::None;
        self.has_segment_start = false;
        self.exceeded_max_complexity = false;
        self.dynamic_sample_scale = 1.0;
        self.has_bounds = false;
        self.bounds = ScreenRect::default();
    }

    pub fn set_config(&mut self, config: RecognizerConfig) {
        self.config = config;
    }

    pub const fn config(&self) -> &RecognizerConfig {
        &self.config
    }

    pub fn effective_dpi_scale(&self) -> f64 {
        clamp_gesture_dpi_scale(self.config.dpi_scale)
    }

    pub fn scaled_min_segment_px(&self) -> f64 {
        compute_scaled_gesture_min_segment_px(
            self.config.min_segment_distance,
            self.effective_dpi_scale(),
        )
    }

    pub fn points(&self) -> &[TrackPoint] {
        &self.points
    }

    pub fn raw_screen_bounds(&self) -> ScreenRect {
        if self.has_bounds {
            self.bounds
        } else {
            ScreenRect::default()
        }
    }

    fn compact_points_in_place(&mut self) {
        if self.points.len() < 8 {
            return;
        }
        let mut write = 1usize;
        let last_idx = self.points.len() - 1;
        let mut i = 2usize;
        while i < last_idx {
            self.points[write] = self.points[i];
            write += 1;
            i += 2;
        }
        self.points[write] = self.points[last_idx];
        self.points.truncate(write + 1);
        self.dynamic_sample_scale = (self.dynamic_sample_scale * 2.0).min(16.0);
    }

    /// 注入一个采样轨迹点（热路径零堆分配）。
    pub fn add_point(&mut self, x: i32, y: i32) {
        let pt = TrackPoint::new(x, y);
        if !self.has_bounds {
            self.bounds = ScreenRect::new(x, y, x, y);
            self.has_bounds = true;
        } else {
            self.bounds.left = self.bounds.left.min(x);
            self.bounds.right = self.bounds.right.max(x);
            self.bounds.top = self.bounds.top.min(y);
            self.bounds.bottom = self.bounds.bottom.max(y);
        }

        if let Some(&last) = self.points.last() {
            let dist = ((x - last.x) as f64).hypot((y - last.y) as f64);
            let min_step =
                (self.config.sampling_interval.max(1) as f64) * self.effective_dpi_scale() * self.dynamic_sample_scale;
            if dist < min_step {
                return;
            }
        }

        if self.points.len() >= MAX_GESTURE_POINTS {
            self.compact_points_in_place();
        }
        self.points.push(pt);
        self.process_latest_point(pt);
    }

    fn process_latest_point(&mut self, cur: TrackPoint) {
        if !self.has_segment_start {
            self.segment_start = cur;
            self.peak_point = cur;
            self.has_segment_start = true;
            return;
        }

        let min_seg = self.scaled_min_segment_px();
        if self.current_direction == Direction::None {
            let dx = (cur.x - self.segment_start.x) as f64;
            let dy = (cur.y - self.segment_start.y) as f64;
            if dx.hypot(dy) >= min_seg {
                let ang = (-dy).atan2(dx) * 180.0 / PI;
                self.current_direction = angle_deg_to_direction(
                    ang,
                    self.config.angle_tolerance_deg,
                    self.config.profile_hints,
                );
                self.peak_point = cur;
            }
            return;
        }

        let (ux, uy) = self.current_direction.unit_vector_screen();
        let peak_dx = (cur.x - self.peak_point.x) as f64;
        let peak_dy = (cur.y - self.peak_point.y) as f64;
        let forward_proj = peak_dx * ux + peak_dy * uy;
        if forward_proj > 0.0 {
            let ang = (-peak_dy).atan2(peak_dx) * 180.0 / PI;
            let cand_dir = angle_deg_to_direction(
                ang,
                self.config.angle_tolerance_deg,
                self.config.profile_hints,
            );
            if cand_dir == self.current_direction {
                self.peak_point = cur;
                return;
            }
        }

        // 检测是否从拐点转向新方向并跨过防抖最小段距离
        if peak_dx.hypot(peak_dy) >= min_seg {
            let ang = (-peak_dy).atan2(peak_dx) * 180.0 / PI;
            let next_dir = angle_deg_to_direction(
                ang,
                self.config.angle_tolerance_deg,
                self.config.profile_hints,
            );
            if next_dir != Direction::None && next_dir != self.current_direction {
                if self.directions.len() >= self.config.max_directions.saturating_mul(3).max(16) {
                    self.exceeded_max_complexity = true;
                } else {
                    self.directions.push(self.current_direction);
                }
                self.segment_start = self.peak_point;
                self.peak_point = cur;
                self.current_direction = next_dir;
            }
        }
    }

    /// 判定当前轨迹是否属于乱晃/原地打圈反悔取消。
    pub fn is_scribble_canceled(&self) -> bool {
        if self.exceeded_max_complexity {
            return true;
        }
        let dirs = self.current_directions_simplified();
        if dirs.len() > self.config.max_directions {
            return true;
        }
        if !self.config.enable_scribble_cancel || self.points.len() < 12 {
            return false;
        }
        let topo = compute_scale_invariant_path_topology(&self.points, 10.0, self.effective_dpi_scale());
        // 明显多圈乱晃（总转角 >= 720 度且显著拐点 >= 6）或尾段原地密集画圈
        if topo.total_abs_turn_deg >= 720.0 && topo.significant_turns >= 6 {
            return true;
        }
        if topo.tail_abs_turn_deg >= 540.0
            && topo.tail_bbox_diag > 1.0
            && (topo.tail_path_len / topo.tail_bbox_diag) >= 3.8
        {
            return true;
        }
        false
    }

    pub fn current_directions_simplified(&self) -> Vec<Direction> {
        let mut raw = self.directions.clone();
        if self.current_direction != Direction::None {
            raw.push(self.current_direction);
        }
        simplify_directions(&raw)
    }

    /// 结束当前手势识别，返回结构化结果（死区内短轨迹或乱晃反悔返回 `None`）。
    pub fn finalize(&self) -> Option<GestureResult> {
        if self.points.len() < 2 || self.is_scribble_canceled() {
            return None;
        }
        let total_distance: f64 = self
            .points
            .windows(2)
            .map(|w| ((w[1].x - w[0].x) as f64).hypot((w[1].y - w[0].y) as f64))
            .sum();
        if total_distance < self.scaled_min_segment_px() {
            return None;
        }
        let dirs = self.current_directions_simplified();
        if dirs.is_empty() || dirs.len() > self.config.max_directions {
            return None;
        }
        let code = directions_to_code(&dirs);
        Some(GestureResult {
            code,
            directions: dirs,
            raw_points: self.points.clone(),
            total_distance,
            screen_bounds: self.raw_screen_bounds(),
            dpi_scale: self.effective_dpi_scale(),
        })
    }
}

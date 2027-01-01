//! 8 方向轨迹识别、防误触死区、几何段化简、乱晃反悔取消、起笔惯性修剪与多原型曲线模板匹配引擎。
//!
//! 1:1 严格移植自 `main:src/gesture/GestureRecognizer.{h,cpp}` 与 `GestureEngine.cpp`：
//! - 预分配 4096 点轨迹缓冲 + 超长轨迹原地 2x 保极值降采样（0 堆扩容、保精确物理包围盒）；
//! - 完整 `DirectionSegment(dir, length, dx, dy)` 几何段化简管线（Issue `#78` 斜臂保护、Issue `#499` 闭合矩形过冲裁剪、
//!   4 段平滑半圆弧、180° 发卡弯吸收、V/∧/</>/W/M 尖角双对角还原与单段路径转角补救）；
//! - 预编译多原型方向曲线模板（Chaikin 圆弧、2/3/4 段多比例原型、闭合方框单位框各向异性归一化、拓扑防降维、Top1/Top2 擦边保护）；
//! - 起笔惯性修剪 `try_trim_leading_inertia` / `resolve_stroke_mapping` 完整闭环。

mod shape_match;
mod simplify;
#[cfg(test)]
mod tests;

use std::f64::consts::PI;

use serde::{Deserialize, Serialize};

use crate::action::GestureMapping;
use crate::constants::MAX_GESTURE_POINTS;
use crate::geometry::{
    ScreenRect, TrackPoint, clamp_gesture_dpi_scale, compute_scale_invariant_path_topology,
    compute_scaled_gesture_min_segment_px,
};
use crate::input_policy::allows_bare_right_code_fallback;
use crate::profile::{EffectiveMappingOrigin, GestureProfile, resolve_effective_mapping};
use crate::reinject_guard::TriggerMode;
use crate::shapes::{
    CompiledNamedShapeTemplate, CustomGestureShape, compile_named_shape_template,
    extract_shape_id_from_code, match_best_named_shape_template,
};

pub use shape_match::{
    CompiledDirectionTemplate, CompiledShapePrototype, CompiledShapeTemplate, ShapeMatchCandidate,
    ShapeMatchDiagnostics, ShapeMatchResult, compile_direction_templates,
    compile_gesture_shape_templates, compute_gesture_shape_similarity,
    match_best_compiled_direction_template, match_best_compiled_gesture_shape,
    match_best_gesture_shape,
};
pub use simplify::{
    DirectionSegment, PolylineCornerMetrics, analyze_polyline_corners, refine_code_with_path,
    resolve_sharp_diagonal_segments, simplify_directions, simplify_segments_detailed,
};

use simplify::{
    MAX_TURN_SEGMENT_DISTANCE_PX, angle_deg_to_direction_with_hints, circular_delta_deg,
    is_adjacent_45_deg, segment_vector_angle_deg,
};

/// 起笔惯性修剪常量（1:1 对齐 `main:src/gesture/GestureEngine.cpp:85-88`）。
pub const LEADING_INERTIA_MAX_PX: f64 = 38.0;
pub const LEADING_INERTIA_LARGE_STROKE_RATIO: f64 = 0.12;
pub const LEADING_INERTIA_MAX_RATIO: f64 = 0.28;
pub const LEADING_INERTIA_MIN_SECOND_SEG_PX: f64 = 60.0;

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

    pub const fn opposite_cardinal(self) -> Self {
        match self {
            Self::Up => Self::Down,
            Self::Down => Self::Up,
            Self::Left => Self::Right,
            Self::Right => Self::Left,
            _ => Self::None,
        }
    }

    pub const fn center_deg(self) -> f64 {
        match self {
            Self::Right => 0.0,
            Self::UpRight => 45.0,
            Self::Up => 90.0,
            Self::UpLeft => 135.0,
            Self::Left => 180.0,
            Self::DownLeft => 225.0,
            Self::Down => 270.0,
            Self::DownRight => 315.0,
            Self::None => 0.0,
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

/// 判定 4 段方向序列是否为合法的正交闭合矩形循环（顺/逆时针 x 4 起笔角 = 8 种）。
pub const fn is_closed_ortho_box_directions(
    d0: Direction,
    d1: Direction,
    d2: Direction,
    d3: Direction,
) -> bool {
    matches!(
        (d0, d1, d2, d3),
        (
            Direction::Right,
            Direction::Down,
            Direction::Left,
            Direction::Up
        ) | (
            Direction::Down,
            Direction::Left,
            Direction::Up,
            Direction::Right
        ) | (
            Direction::Left,
            Direction::Up,
            Direction::Right,
            Direction::Down
        ) | (
            Direction::Up,
            Direction::Right,
            Direction::Down,
            Direction::Left
        ) | (
            Direction::Down,
            Direction::Right,
            Direction::Up,
            Direction::Left
        ) | (
            Direction::Right,
            Direction::Up,
            Direction::Left,
            Direction::Down
        ) | (
            Direction::Up,
            Direction::Left,
            Direction::Down,
            Direction::Right
        ) | (
            Direction::Left,
            Direction::Down,
            Direction::Right,
            Direction::Up
        )
    )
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
    pub const fn bit_for_diagonal(d: Direction) -> u8 {
        match d {
            Direction::UpRight => Self::BIT_UR,
            Direction::UpLeft => Self::BIT_UL,
            Direction::DownLeft => Self::BIT_DL,
            Direction::DownRight => Self::BIT_DR,
            _ => 0,
        }
    }

    #[inline]
    pub const fn has_diagonal(self, d: Direction) -> bool {
        (self.active_diagonal_mask & Self::bit_for_diagonal(d)) != 0
    }

    #[inline]
    pub const fn has_any_diagonal(self) -> bool {
        self.active_diagonal_mask != 0
    }
}

/// 按当前激活 Profile + 默认 Profile 扫描已启用方向手势，计算自适应 4/8 方向斜向感知掩码
/// （1:1 复刻 `v1.7.25` `GestureEngine.cpp::computeEffectiveProfileRecognitionHints`）。
pub fn compute_effective_profile_recognition_hints(
    app_profile: Option<&GestureProfile>,
    default_profile: Option<&GestureProfile>,
    required_prefix: &str,
    allow_bare_fallback: bool,
) -> ProfileRecognitionHints {
    let mut mask = 0u8;
    let mut scan_profile = |prof: &GestureProfile, is_fallback: bool| {
        for m in &prof.mappings {
            if !m.enabled || m.action.action_type == crate::action::ActionType::None {
                continue;
            }
            if is_fallback
                && let Some(app) = app_profile
                && app
                    .find_mapping(&m.gesture_code)
                    .is_some_and(|am| !am.enabled || am.action.action_type == crate::action::ActionType::None)
            {
                continue;
            }
            let bare_opt = if !required_prefix.is_empty() {
                m.gesture_code
                    .strip_prefix(required_prefix)
                    .or_else(|| allow_bare_fallback.then_some(m.gesture_code.as_str()))
            } else {
                Some(m.gesture_code.as_str())
            };
            let Some(bare) = bare_opt else {
                continue;
            };
            if bare.is_empty() || crate::shapes::is_shape_gesture_code(bare) || bare.contains('+') {
                continue;
            }
            for dir in code_to_directions(bare) {
                mask |= ProfileRecognitionHints::bit_for_diagonal(dir);
            }
        }
    };
    if let Some(app) = app_profile {
        scan_profile(app, false);
    }
    if let Some(def) = default_profile {
        scan_profile(def, true);
    }
    ProfileRecognitionHints {
        active_diagonal_mask: mask,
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

/// 单个识别方向段的诊断元数据（供起笔惯性修剪与日志复盘使用）。
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct RecognizedSegmentInfo {
    pub dir: Direction,
    pub length: f64,
    pub angle_deg: f64,
}

/// 实时预览与松手共用评估快照（保障实时悬浮提示与最终执行 100% 同源）。
#[derive(Debug, Clone, Default, PartialEq)]
pub struct LiveGestureEvaluation {
    pub code: String,
    pub directions: Vec<Direction>,
    pub simplified_segments: Vec<RecognizedSegmentInfo>,
    pub refined_by_path: bool,
}

/// 手势空间几何上下文（一等公民）。
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct GestureSpatialContext {
    pub screen_bounds: ScreenRect,
    pub dpi_scale: f64,
}

impl GestureSpatialContext {
    #[inline]
    pub const fn has_valid_screen_bounds(&self) -> bool {
        self.screen_bounds.is_valid()
    }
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
    pub raw_segments: Vec<RecognizedSegmentInfo>,
    pub simplified_segments: Vec<RecognizedSegmentInfo>,
    pub refined_by_path: bool,
    pub bbox_width: i32,
    pub bbox_height: i32,
}

impl GestureResult {
    pub fn is_valid(&self) -> bool {
        !self.directions.is_empty()
    }

    pub const fn has_valid_screen_bounds(&self) -> bool {
        self.screen_bounds.is_valid()
    }

    pub const fn spatial_context(&self) -> GestureSpatialContext {
        GestureSpatialContext {
            screen_bounds: self.screen_bounds,
            dpi_scale: self.dpi_scale,
        }
    }

    pub fn to_arrow_string(&self) -> String {
        directions_to_arrow_string(&self.directions)
    }

    pub fn format_diagnostic_summary(&self) -> String {
        let fmt_list = |segs: &[RecognizedSegmentInfo], with_angle: bool| -> String {
            let mut out = String::from("[");
            for (i, seg) in segs.iter().enumerate() {
                if i > 0 {
                    out.push(',');
                }
                out.push_str(seg.dir.to_code());
                out.push(':');
                out.push_str(&(seg.length.round() as i64).to_string());
                out.push_str("px");
                if with_angle {
                    out.push('(');
                    out.push_str(&(seg.angle_deg.round() as i64).to_string());
                    out.push_str("deg)");
                }
            }
            out.push(']');
            out
        };
        format!(
            "raw={}, simp={}, bbox={}x{}, pathRefined={}",
            fmt_list(&self.raw_segments, true),
            fmt_list(&self.simplified_segments, false),
            self.bbox_width,
            self.bbox_height,
            self.refined_by_path
        )
    }
}

/// 起笔惯性修剪候选结果（对应 `main:src/gesture/GestureEngine.cpp:191-214`）。
#[derive(Debug, Clone, PartialEq)]
pub struct LeadingInertiaTrimCandidate {
    pub trimmed_bare_code: String,
    pub trimmed_leading_len: f64,
}

/// 检查简化段序列首段是否满足「高速连划起笔微惯性回拉裁噪」条件。
pub fn try_trim_leading_inertia(
    simplified_segments: &[RecognizedSegmentInfo],
    dpi_scale: f64,
) -> Option<LeadingInertiaTrimCandidate> {
    if simplified_segments.len() < 3 {
        return None;
    }
    let s = clamp_gesture_dpi_scale(dpi_scale);
    let seg0 = &simplified_segments[0];
    let seg1 = &simplified_segments[1];
    let max_leading_px =
        (LEADING_INERTIA_MAX_PX * s).max(seg1.length * LEADING_INERTIA_LARGE_STROKE_RATIO);
    if seg0.length > 0.0
        && seg0.length <= max_leading_px
        && seg1.length >= LEADING_INERTIA_MIN_SECOND_SEG_PX * s
        && seg0.length <= seg1.length * LEADING_INERTIA_MAX_RATIO
    {
        let trimmed_dirs: Vec<Direction> = simplified_segments[1..].iter().map(|seg| seg.dir).collect();
        let trimmed_bare_code = directions_to_code(&trimmed_dirs);
        if !trimmed_bare_code.is_empty() {
            return Some(LeadingInertiaTrimCandidate {
                trimmed_bare_code,
                trimmed_leading_len: seg0.length,
            });
        }
    }
    None
}

/// 手势完整解析命中结果（统一涵盖精确命中、对角展开、自由形状、起笔惯性修剪与多原型方向兜底）。
#[derive(Debug, Clone, Default, PartialEq)]
pub struct ResolvedStrokeMapping {
    pub mapping: Option<GestureMapping>,
    pub matched_code: String,
    pub is_leading_inertia_trim: bool,
    pub trimmed_code: String,
    pub trimmed_leading_len: f64,
    pub is_shape_fallback: bool,
    pub shape_similarity: i32,
    pub shape_diag: ShapeMatchDiagnostics,
    pub blocked_by_app: bool,
}

/// 完整 5 级手势映射解析管线（1:1 复刻 `main:src/gesture/GestureEngine.cpp::resolveGestureMappingWithShapeFallback`）：
/// 1. 精确映射（含单段对角展开与单键替代模式裸码回退，严格遵守应用显式禁用阻断）；
/// 2. 32 点 `$1` 自由形状模板 (`SHAPE:*`)；
/// 3. 起笔微惯性回拉裁噪 (`is_leading_inertia_trim = true`)；
/// 4. 多原型连续方向曲线相似度兜底 (`is_shape_fallback = true`)。
#[allow(clippy::too_many_arguments)]
pub fn resolve_stroke_mapping(
    app_profile: Option<&GestureProfile>,
    default_profile: Option<&GestureProfile>,
    full_code: &str,
    bare_code: &str,
    required_prefix: &str,
    raw_points: &[TrackPoint],
    simplified_segments: Option<&[RecognizedSegmentInfo]>,
    shape_threshold_percent: i32,
    min_seg_dist: i32,
    dpi_scale: f64,
    trigger_mode: TriggerMode,
    right_trigger_enabled: bool,
    compiled_dir_templates: Option<&[CompiledShapeTemplate]>,
    compiled_named_templates: Option<&[CompiledNamedShapeTemplate]>,
    custom_shapes: &[CustomGestureShape],
) -> ResolvedStrokeMapping {
    let mut resolved = ResolvedStrokeMapping::default();
    let allow_bare =
        allows_bare_right_code_fallback(required_prefix, trigger_mode, right_trigger_enabled);

    let lookup_exact = |code: &str| -> (Option<GestureMapping>, bool) {
        let eff = resolve_effective_mapping(app_profile, default_profile, code);
        if eff.origin == EffectiveMappingOrigin::AppDisabled {
            return (None, true);
        }
        (eff.mapping, false)
    };

    let lookup_with_fallback = |full: &str, bare: &str| -> (Option<GestureMapping>, bool) {
        let (m, blocked) = lookup_exact(full);
        if blocked {
            return (None, true);
        }
        if m.is_some() {
            return (m, false);
        }
        if let Some(expanded) = expand_single_diagonal_code(bare) {
            let exp_full = format!("{required_prefix}{expanded}");
            let (em, eblocked) = lookup_exact(&exp_full);
            if eblocked {
                return (None, true);
            }
            if em.is_some() {
                return (em, false);
            }
        }
        if allow_bare && bare != full {
            let (bm, bblocked) = lookup_exact(bare);
            if bblocked {
                return (None, true);
            }
            if bm.is_some() {
                return (bm, false);
            }
            if let Some(expanded) = expand_single_diagonal_code(bare) {
                let (ebm, ebblocked) = lookup_exact(expanded);
                if ebblocked {
                    return (None, true);
                }
                if ebm.is_some() {
                    return (ebm, false);
                }
            }
        }
        (None, false)
    };

    // 第 1 级：精确匹配
    if !bare_code.is_empty() {
        let (m, blocked) = lookup_with_fallback(full_code, bare_code);
        if blocked {
            resolved.blocked_by_app = true;
            return resolved;
        }
        if let Some(mapping) = m {
            resolved.matched_code = mapping.gesture_code.clone();
            resolved.mapping = Some(mapping);
            return resolved;
        }
    }

    let s = clamp_gesture_dpi_scale(dpi_scale);

    // 第 1.5 级：32 点 `$1` 自由形状模板 (`SHAPE:*`)
    if raw_points.len() >= 4 {
        let named_threshold = if shape_threshold_percent >= 100 {
            crate::constants::DEFAULT_NAMED_SHAPE_MATCH_THRESHOLD
        } else {
            (shape_threshold_percent - 3).clamp(68, 85)
        };
        let owned_named: Vec<CompiledNamedShapeTemplate>;
        let named_slice: &[CompiledNamedShapeTemplate] = if let Some(tpls) = compiled_named_templates
        {
            tpls
        } else {
            owned_named = collect_named_templates_from_profiles(
                app_profile,
                default_profile,
                required_prefix,
                allow_bare,
                custom_shapes,
            );
            &owned_named
        };
        if !named_slice.is_empty()
            && let Some(hit) = match_best_named_shape_template(
                raw_points,
                named_slice,
                named_threshold,
                min_seg_dist,
                s,
            )
        {
            let (m, blocked) = lookup_exact(&hit.code);
            if !blocked
                && let Some(mapping) = m
            {
                resolved.matched_code = hit.code;
                resolved.mapping = Some(mapping);
                resolved.is_shape_fallback = true;
                resolved.shape_similarity = hit.similarity_percent;
                return resolved;
            }
        }
    }

    // 第 2 级：高速连划起笔微惯性回拉裁噪 (`is_leading_inertia_trim`)
    if let Some(segs) = simplified_segments
        && let Some(trim) = try_trim_leading_inertia(segs, s)
    {
        let trimmed_full = format!("{required_prefix}{}", trim.trimmed_bare_code);
        let (m, blocked) = lookup_with_fallback(&trimmed_full, &trim.trimmed_bare_code);
        if !blocked
            && let Some(mapping) = m
        {
            resolved.matched_code = mapping.gesture_code.clone();
            resolved.mapping = Some(mapping);
            resolved.is_leading_inertia_trim = true;
            resolved.trimmed_code = trim.trimmed_bare_code;
            resolved.trimmed_leading_len = trim.trimmed_leading_len;
            return resolved;
        }
    }

    // 第 3 级：多原型方向曲线相似度兜底
    if shape_threshold_percent >= 100 || raw_points.len() < 2 {
        return resolved;
    }
    let owned_dirs: Vec<CompiledShapeTemplate>;
    let dir_slice: &[CompiledShapeTemplate] = if let Some(tpls) = compiled_dir_templates {
        tpls
    } else {
        owned_dirs = collect_direction_templates_from_profiles(
            app_profile,
            default_profile,
            required_prefix,
            allow_bare,
        );
        &owned_dirs
    };
    if !dir_slice.is_empty() {
        let mut diag = ShapeMatchDiagnostics::default();
        if let Some(hit) = match_best_compiled_gesture_shape(
            raw_points,
            dir_slice,
            shape_threshold_percent,
            min_seg_dist,
            Some(&mut diag),
            s,
        ) {
            let (m, blocked) = lookup_exact(&hit.code);
            if !blocked
                && let Some(mapping) = m
            {
                resolved.matched_code = hit.code;
                resolved.mapping = Some(mapping);
                resolved.is_shape_fallback = true;
                resolved.shape_similarity = hit.similarity_percent;
                resolved.shape_diag = diag;
                return resolved;
            }
        }
        resolved.shape_diag = diag;
    }

    resolved
}

fn collect_named_templates_from_profiles(
    app_profile: Option<&GestureProfile>,
    default_profile: Option<&GestureProfile>,
    required_prefix: &str,
    allow_bare: bool,
    custom_shapes: &[CustomGestureShape],
) -> Vec<CompiledNamedShapeTemplate> {
    let mut out = Vec::new();
    let mut seen = Vec::new();
    for prof in [app_profile, default_profile].into_iter().flatten() {
        for m in &prof.mappings {
            if !m.enabled || m.action.action_type == crate::action::ActionType::None {
                continue;
            }
            if seen.iter().any(|c: &String| c == &m.gesture_code) {
                continue;
            }
            let bare_opt = if !required_prefix.is_empty() {
                m.gesture_code
                    .strip_prefix(required_prefix)
                    .or_else(|| allow_bare.then_some(m.gesture_code.as_str()))
            } else {
                Some(m.gesture_code.as_str())
            };
            if let Some(bare) = bare_opt
                && let Some(shape_id) = extract_shape_id_from_code(bare)
                && let Some(tpl) =
                    compile_named_shape_template(m.gesture_code.clone(), &shape_id, custom_shapes)
            {
                seen.push(m.gesture_code.clone());
                out.push(tpl);
            }
        }
    }
    out
}

fn collect_direction_templates_from_profiles(
    app_profile: Option<&GestureProfile>,
    default_profile: Option<&GestureProfile>,
    required_prefix: &str,
    allow_bare: bool,
) -> Vec<CompiledShapeTemplate> {
    let mut cands = Vec::new();
    let mut seen = Vec::new();
    for prof in [app_profile, default_profile].into_iter().flatten() {
        for m in &prof.mappings {
            if !m.enabled || m.action.action_type == crate::action::ActionType::None {
                continue;
            }
            if seen.iter().any(|c: &String| c == &m.gesture_code) {
                continue;
            }
            let bare_opt = if !required_prefix.is_empty() {
                m.gesture_code
                    .strip_prefix(required_prefix)
                    .or_else(|| allow_bare.then_some(m.gesture_code.as_str()))
            } else {
                Some(m.gesture_code.as_str())
            };
            if let Some(bare) = bare_opt
                && bare.contains('-')
                && !bare.contains('+')
                && extract_shape_id_from_code(bare).is_none()
            {
                seen.push(m.gesture_code.clone());
                cands.push(ShapeMatchCandidate {
                    code: m.gesture_code.clone(),
                    bare_direction: bare.to_string(),
                });
            }
        }
    }
    compile_gesture_shape_templates(&cands)
}

fn calculate_distance(x1: i32, y1: i32, x2: i32, y2: i32) -> f64 {
    ((x2 - x1) as f64).hypot((y2 - y1) as f64)
}

fn calculate_angle(x1: i32, y1: i32, x2: i32, y2: i32) -> f64 {
    (-(y2 - y1) as f64).atan2((x2 - x1) as f64)
}

fn segments_from(
    dirs: &[Direction],
    lengths: &[f64],
    deltas: &[TrackPoint],
    current_dir: Direction,
    current_len: f64,
    current_delta: TrackPoint,
) -> Vec<DirectionSegment> {
    let mut segs = Vec::with_capacity(dirs.len() + 1);
    for (i, &dir) in dirs.iter().enumerate() {
        let delta = deltas.get(i).copied().unwrap_or_default();
        let len = lengths.get(i).copied().unwrap_or(1.0);
        segs.push(DirectionSegment::new(
            dir,
            len,
            delta.x as f64,
            delta.y as f64,
        ));
    }
    if current_dir != Direction::None && segs.last().is_none_or(|s| s.dir != current_dir) {
        segs.push(DirectionSegment::new(
            current_dir,
            current_len.max(1.0),
            current_delta.x as f64,
            current_delta.y as f64,
        ));
    }
    segs
}

fn to_segment_diagnostics(segs: &[DirectionSegment]) -> Vec<RecognizedSegmentInfo> {
    segs.iter()
        .map(|s| {
            let angle_deg = if s.dx.hypot(s.dy) >= 1.0 {
                segment_vector_angle_deg(s.dx, s.dy)
            } else {
                s.dir.center_deg()
            };
            RecognizedSegmentInfo {
                dir: s.dir,
                length: s.length,
                angle_deg,
            }
        })
        .collect()
}

fn rebuild_diagnostics_for_refined_code(
    refined_dirs: &[Direction],
    pts: &[TrackPoint],
    original_simplified: &[DirectionSegment],
) -> Vec<RecognizedSegmentInfo> {
    if refined_dirs.len() == 1 {
        let mut total_len: f64 = original_simplified.iter().map(|s| s.length).sum();
        let mut angle_deg = refined_dirs[0].center_deg();
        if pts.len() >= 2 {
            let dx = (pts.last().unwrap().x - pts[0].x) as f64;
            let dy = (pts.last().unwrap().y - pts[0].y) as f64;
            let chord = dx.hypot(dy);
            if chord >= 1.0 {
                angle_deg = segment_vector_angle_deg(dx, dy);
                if total_len < 1.0 {
                    total_len = chord;
                }
            }
        }
        return vec![RecognizedSegmentInfo {
            dir: refined_dirs[0],
            length: total_len.max(1.0),
            angle_deg,
        }];
    }
    if refined_dirs.len() == 2 && pts.len() >= 3 {
        let sx = pts[0].x as f64;
        let sy = pts[0].y as f64;
        let ex = pts.last().unwrap().x as f64;
        let ey = pts.last().unwrap().y as f64;
        let abx = ex - sx;
        let aby = ey - sy;
        let ab_len = abx.hypot(aby);
        let mut corner_idx = pts.len() / 2;
        let mut best_dist = -1.0f64;
        for (i, pt) in pts.iter().enumerate().take(pts.len() - 1).skip(1) {
            let px = pt.x as f64 - sx;
            let py = pt.y as f64 - sy;
            let d = if ab_len > 1e-6 {
                (px * aby - py * abx).abs() / ab_len
            } else {
                px.hypot(py)
            };
            if d > best_dist {
                best_dist = d;
                corner_idx = i;
            }
        }
        let dx1 = (pts[corner_idx].x - pts[0].x) as f64;
        let dy1 = (pts[corner_idx].y - pts[0].y) as f64;
        let dx2 = (pts.last().unwrap().x - pts[corner_idx].x) as f64;
        let dy2 = (pts.last().unwrap().y - pts[corner_idx].y) as f64;
        let l1 = dx1.hypot(dy1).max(1.0);
        let l2 = dx2.hypot(dy2).max(1.0);
        return vec![
            RecognizedSegmentInfo {
                dir: refined_dirs[0],
                length: l1,
                angle_deg: if l1 > 1.0 {
                    segment_vector_angle_deg(dx1, dy1)
                } else {
                    refined_dirs[0].center_deg()
                },
            },
            RecognizedSegmentInfo {
                dir: refined_dirs[1],
                length: l2,
                angle_deg: if l2 > 1.0 {
                    segment_vector_angle_deg(dx2, dy2)
                } else {
                    refined_dirs[1].center_deg()
                },
            },
        ];
    }
    refined_dirs
        .iter()
        .map(|&d| RecognizedSegmentInfo {
            dir: d,
            length: 1.0,
            angle_deg: d.center_deg(),
        })
        .collect()
}

/// 核心鼠标手势识别器（预分配 4096 点零扩容、拐点推进 + 死区过滤 + 几何段记录 + 反悔取消）。
pub struct GestureRecognizer {
    config: RecognizerConfig,
    points: Vec<TrackPoint>,
    directions: Vec<Direction>,
    segment_lengths: Vec<f64>,
    segment_deltas: Vec<TrackPoint>,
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
            segment_lengths: Vec::with_capacity(16),
            segment_deltas: Vec::with_capacity(16),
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
        self.segment_lengths.clear();
        self.segment_deltas.clear();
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

    /// 异步 Profile 上下文到达时同步斜向提示；若提示变化且已采集轨迹点则轻量重放保证全程同源。
    pub fn update_profile_hints(&mut self, hints: ProfileRecognitionHints) {
        if self.config.profile_hints == hints {
            return;
        }
        self.config.profile_hints = hints;
        if self.points.is_empty() {
            return;
        }
        let was_exceeded = self.exceeded_max_complexity;
        let had_bounds = self.has_bounds;
        let saved_bounds = self.bounds;
        let saved_points = std::mem::replace(&mut self.points, Vec::with_capacity(MAX_GESTURE_POINTS));
        self.reset();
        for pt in saved_points {
            self.add_point(pt.x, pt.y);
        }
        if had_bounds {
            if !self.has_bounds {
                self.has_bounds = true;
                self.bounds = saved_bounds;
            } else {
                self.bounds.left = self.bounds.left.min(saved_bounds.left);
                self.bounds.right = self.bounds.right.max(saved_bounds.right);
                self.bounds.top = self.bounds.top.min(saved_bounds.top);
                self.bounds.bottom = self.bounds.bottom.max(saved_bounds.bottom);
            }
        }
        if was_exceeded {
            self.exceeded_max_complexity = true;
        }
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

    pub fn point_count(&self) -> usize {
        self.points.len()
    }

    pub fn raw_screen_bounds(&self) -> ScreenRect {
        if self.has_bounds {
            self.bounds
        } else {
            ScreenRect::default()
        }
    }

    fn angle_to_direction(&self, angle_rad: f64) -> Direction {
        let mut rad = angle_rad;
        if rad < 0.0 {
            rad += 2.0 * PI;
        }
        let angle_deg = rad * 180.0 / PI;
        angle_deg_to_direction_with_hints(
            angle_deg,
            self.config.angle_tolerance_deg,
            self.config.profile_hints,
        )
    }

    fn is_advancing(&self, dir: Direction, peak: TrackPoint, current: TrackPoint) -> bool {
        let dist = calculate_distance(peak.x, peak.y, current.x, current.y);
        if dist <= 0.5 {
            return true;
        }
        let mut angle = calculate_angle(peak.x, peak.y, current.x, current.y);
        if angle < 0.0 {
            angle += 2.0 * PI;
        }
        let deg = angle * 180.0 / PI;
        let cone = if self.config.profile_hints.has_any_diagonal() {
            if dir.is_diagonal() {
                (self.config.angle_tolerance_deg * 1.28).clamp(25.0, 30.0)
            } else {
                (self.config.angle_tolerance_deg * 1.30).clamp(26.0, 31.0)
            }
        } else if dir.is_diagonal() {
            (self.config.angle_tolerance_deg * 1.40).clamp(27.0, 33.0)
        } else {
            (self.config.angle_tolerance_deg * 1.55).clamp(30.0, 36.0)
        };
        circular_delta_deg(deg, dir.center_deg()) <= cone
    }

    /// 保极值原地 2x 降采样（保留 4 个极值坐标 + 偶索引 + 末点，倍率上限 8.0）。
    fn compact_points_in_place(&mut self) {
        if self.points.len() < 4 {
            return;
        }
        let (mut idx_min_x, mut idx_max_x, mut idx_min_y, mut idx_max_y) = (0, 0, 0, 0);
        for i in 1..self.points.len() {
            if self.points[i].x < self.points[idx_min_x].x {
                idx_min_x = i;
            }
            if self.points[i].x > self.points[idx_max_x].x {
                idx_max_x = i;
            }
            if self.points[i].y < self.points[idx_min_y].y {
                idx_min_y = i;
            }
            if self.points[i].y > self.points[idx_max_y].y {
                idx_max_y = i;
            }
        }
        let last_idx = self.points.len() - 1;
        let mut write = 0usize;
        for i in 0..self.points.len() {
            if (i & 1) == 0
                || i == last_idx
                || i == idx_min_x
                || i == idx_max_x
                || i == idx_min_y
                || i == idx_max_y
            {
                self.points[write] = self.points[i];
                write += 1;
            }
        }
        self.points.truncate(write);
        self.dynamic_sample_scale = (self.dynamic_sample_scale * 2.0).min(8.0);
    }

    /// 注入一个采样轨迹点（热路径零堆分配）。
    pub fn add_point(&mut self, x: i32, y: i32) {
        if !self.has_bounds {
            self.bounds = ScreenRect::new(x, y, x, y);
            self.has_bounds = true;
        } else {
            self.bounds.left = self.bounds.left.min(x);
            self.bounds.right = self.bounds.right.max(x);
            self.bounds.top = self.bounds.top.min(y);
            self.bounds.bottom = self.bounds.bottom.max(y);
        }

        let s = self.effective_dpi_scale();
        let base_sample_dist = ((self.config.sampling_interval as f64) * s).max(1.0);
        let min_sample_dist = base_sample_dist * self.dynamic_sample_scale;

        if let Some(&last) = self.points.last()
            && calculate_distance(last.x, last.y, x, y) < min_sample_dist
        {
            return;
        }

        if self.points.len() >= MAX_GESTURE_POINTS {
            self.compact_points_in_place();
        }
        let pt = TrackPoint::new(x, y);
        self.points.push(pt);

        if !self.has_segment_start {
            self.segment_start = pt;
            self.peak_point = pt;
            self.has_segment_start = true;
            return;
        }
        self.process_points();
    }

    fn process_points(&mut self) {
        if self.points.len() < 2 || !self.has_segment_start {
            return;
        }
        let s = self.effective_dpi_scale();
        let min_seg_px = self.scaled_min_segment_px();
        let max_turn_px = (MAX_TURN_SEGMENT_DISTANCE_PX as f64) * s;

        let current = *self.points.last().unwrap();
        let dist_from_peak =
            calculate_distance(self.peak_point.x, self.peak_point.y, current.x, current.y);
        let deadzone = ((self.config.sampling_interval.max(2) as f64) * 2.0 * s).max(4.0);

        // 阶段 1：尚未确定初始方向段
        if self.current_direction == Direction::None {
            let dist = calculate_distance(
                self.segment_start.x,
                self.segment_start.y,
                current.x,
                current.y,
            );
            if dist < min_seg_px {
                return;
            }
            let angle = calculate_angle(
                self.segment_start.x,
                self.segment_start.y,
                current.x,
                current.y,
            );
            let dir = self.angle_to_direction(angle);
            if dir != Direction::None {
                self.current_direction = dir;
                self.peak_point = current;
            }
            return;
        }

        // 微步不更新拐点：防 2dp 采样把峰值沿圆角爬进第二段
        if dist_from_peak < deadzone {
            return;
        }

        // 阶段 2：沿当前方向继续推进
        if self.is_advancing(self.current_direction, self.peak_point, current) {
            self.peak_point = current;
            return;
        }

        // 阶段 3：偏折拐弯检测
        let base_turn_min_dist = min_seg_px.min(max_turn_px);
        if dist_from_peak >= base_turn_min_dist {
            let turn_angle =
                calculate_angle(self.peak_point.x, self.peak_point.y, current.x, current.y);
            let turn_dir = self.angle_to_direction(turn_angle);
            if turn_dir != Direction::None && turn_dir != self.current_direction {
                let required_turn_dist = if is_adjacent_45_deg(self.current_direction, turn_dir) {
                    min_seg_px.max(max_turn_px)
                } else {
                    base_turn_min_dist
                };
                if dist_from_peak < required_turn_dist {
                    return;
                }
                let max_dirs = self.config.max_directions.max(1);
                let raw_dir_cap = (max_dirs * 4).max(48);
                if self.directions.len() + 1 < raw_dir_cap {
                    let len = calculate_distance(
                        self.segment_start.x,
                        self.segment_start.y,
                        self.peak_point.x,
                        self.peak_point.y,
                    );
                    self.directions.push(self.current_direction);
                    self.segment_lengths.push(len.max(1.0));
                    self.segment_deltas.push(TrackPoint::new(
                        self.peak_point.x - self.segment_start.x,
                        self.peak_point.y - self.segment_start.y,
                    ));
                    self.segment_start = self.peak_point;
                    self.current_direction = turn_dir;
                    self.peak_point = current;
                } else {
                    self.exceeded_max_complexity = true;
                }
            }
        }
    }

    fn build_raw_segments(&self) -> Vec<DirectionSegment> {
        let current_len = calculate_distance(
            self.segment_start.x,
            self.segment_start.y,
            self.peak_point.x,
            self.peak_point.y,
        );
        let current_delta = TrackPoint::new(
            self.peak_point.x - self.segment_start.x,
            self.peak_point.y - self.segment_start.y,
        );
        segments_from(
            &self.directions,
            &self.segment_lengths,
            &self.segment_deltas,
            self.current_direction,
            current_len,
            current_delta,
        )
    }

    /// 获取当前实时评估结果（与 `finalize()` 100% 同源）。
    pub fn current_evaluation(&self) -> LiveGestureEvaluation {
        let s = self.effective_dpi_scale();
        let raw_segs = self.build_raw_segments();
        let simplified_segs = simplify_segments_detailed(
            raw_segs,
            Some(&self.points),
            s,
            self.config.angle_tolerance_deg,
            self.config.profile_hints,
        );
        let mut simplified: Vec<Direction> = simplified_segs.iter().map(|seg| seg.dir).collect();
        let raw_code = directions_to_code(&simplified);
        let mut final_code = raw_code.clone();
        let mut refined = false;
        if (simplified.len() == 1 || simplified.len() == 2) && self.points.len() >= 3 {
            final_code = refine_code_with_path(
                &raw_code,
                &self.points,
                self.config.min_segment_distance,
                s,
                self.config.profile_hints,
            );
            if final_code != raw_code {
                refined = true;
                simplified = code_to_directions(&final_code);
            }
        }
        let seg_diag = if refined {
            rebuild_diagnostics_for_refined_code(&simplified, &self.points, &simplified_segs)
        } else {
            to_segment_diagnostics(&simplified_segs)
        };
        LiveGestureEvaluation {
            code: final_code,
            directions: simplified,
            simplified_segments: seg_diag,
            refined_by_path: refined,
        }
    }

    pub fn current_directions_simplified(&self) -> Vec<Direction> {
        self.current_evaluation().directions
    }

    pub fn current_packed_directions(&self) -> u64 {
        pack_directions(&self.current_evaluation().directions)
    }

    /// 判定当前轨迹是否属于乱晃/原地打圈反悔取消（1:1 复刻 `isScribbleCanceled`）。
    pub fn is_scribble_canceled(&self) -> bool {
        if self.exceeded_max_complexity {
            return true;
        }
        let s = self.effective_dpi_scale();
        let max_dirs = self.config.max_directions.max(1);
        let tail_extra = usize::from(
            self.current_direction != Direction::None
                && self.directions.last().copied() != Some(self.current_direction),
        );
        let total_dir_count = self.directions.len() + tail_extra;

        if total_dir_count > max_dirs {
            let raw_segs = self.build_raw_segments();
            let simplified_segs = simplify_segments_detailed(
                raw_segs,
                Some(&self.points),
                s,
                self.config.angle_tolerance_deg,
                self.config.profile_hints,
            );
            if simplified_segs.len() > max_dirs {
                return true;
            }
        }

        if !self.config.enable_scribble_cancel || self.points.len() < 6 {
            return false;
        }

        let mut total_dist = 0.0;
        let (mut min_x, mut max_x) = (self.points[0].x, self.points[0].x);
        let (mut min_y, mut max_y) = (self.points[0].y, self.points[0].y);
        for w in self.points.windows(2) {
            total_dist += calculate_distance(w[0].x, w[0].y, w[1].x, w[1].y);
            min_x = min_x.min(w[1].x);
            max_x = max_x.max(w[1].x);
            min_y = min_y.min(w[1].y);
            max_y = max_y.max(w[1].y);
        }
        let bbox_diag = calculate_distance(min_x, min_y, max_x, max_y);

        // 检测真实 180° 近似往复反转次数
        let current_seg_len = calculate_distance(
            self.segment_start.x,
            self.segment_start.y,
            self.peak_point.x,
            self.peak_point.y,
        );
        let dir_at = |idx: usize| -> Direction {
            if idx < self.directions.len() {
                self.directions[idx]
            } else {
                self.current_direction
            }
        };
        let seg_len_at = |idx: usize| -> f64 {
            if idx < self.segment_lengths.len() {
                self.segment_lengths[idx]
            } else {
                current_seg_len
            }
        };
        let min_large_reversal_len = if bbox_diag > 500.0 * s {
            bbox_diag * 0.03
        } else {
            0.0
        };
        let mut reversals = 0usize;
        for i in 2..total_dir_count {
            let prev = dir_at(i - 2);
            let curr = dir_at(i - 1);
            let next = dir_at(i);
            if prev == next
                && prev != curr
                && seg_len_at(i - 1) >= min_large_reversal_len
                && circular_delta_deg(prev.center_deg(), curr.center_deg()) >= 135.0
            {
                reversals += 1;
            }
        }

        let topo = compute_scale_invariant_path_topology(&self.points, 10.0, s);
        if reversals >= 3 {
            return true;
        }
        if total_dist > 100.0 * s && bbox_diag < 50.0 * s && reversals >= 2 {
            return true;
        }
        if topo.coarse_count >= 5 && topo.total_abs_turn_deg >= 600.0 {
            return true;
        }
        if topo.tail_path_len >= 160.0 * s
            && topo.tail_abs_turn_deg >= 420.0
            && (topo.tail_bbox_diag < 1.0 || (topo.tail_path_len / topo.tail_bbox_diag) >= 2.8)
        {
            return true;
        }
        false
    }

    /// 结束当前手势识别，返回完整结构化结果（死区内短轨迹或乱晃反悔返回 `None`）。
    pub fn finalize(&self) -> Option<GestureResult> {
        if self.points.len() < 2 || self.is_scribble_canceled() {
            return None;
        }
        let s = self.effective_dpi_scale();
        let raw_segs = self.build_raw_segments();
        let simplified_segs = simplify_segments_detailed(
            raw_segs.clone(),
            Some(&self.points),
            s,
            self.config.angle_tolerance_deg,
            self.config.profile_hints,
        );
        let simplified: Vec<Direction> = simplified_segs.iter().map(|seg| seg.dir).collect();
        if simplified.is_empty() {
            return None;
        }

        let mut total_distance = 0.0;
        let (mut min_x, mut max_x) = (self.points[0].x, self.points[0].x);
        let (mut min_y, mut max_y) = (self.points[0].y, self.points[0].y);
        for w in self.points.windows(2) {
            total_distance += calculate_distance(w[0].x, w[0].y, w[1].x, w[1].y);
            min_x = min_x.min(w[1].x);
            max_x = max_x.max(w[1].x);
            min_y = min_y.min(w[1].y);
            max_y = max_y.max(w[1].y);
        }
        if self.has_bounds {
            min_x = min_x.min(self.bounds.left);
            max_x = max_x.max(self.bounds.right);
            min_y = min_y.min(self.bounds.top);
            max_y = max_y.max(self.bounds.bottom);
        }
        let screen_bounds = ScreenRect::new(min_x, min_y, max_x, max_y);

        let raw_code = directions_to_code(&simplified);
        let final_code = refine_code_with_path(
            &raw_code,
            &self.points,
            self.config.min_segment_distance,
            s,
            self.config.profile_hints,
        );
        let refined_by_path = final_code != raw_code;
        let (final_dirs, final_simp_diag) = if !refined_by_path {
            (simplified, to_segment_diagnostics(&simplified_segs))
        } else {
            let dirs = code_to_directions(&final_code);
            let diag = rebuild_diagnostics_for_refined_code(&dirs, &self.points, &simplified_segs);
            (dirs, diag)
        };

        Some(GestureResult {
            code: final_code,
            directions: final_dirs,
            raw_points: self.points.clone(),
            total_distance,
            screen_bounds,
            dpi_scale: s,
            raw_segments: to_segment_diagnostics(&raw_segs),
            simplified_segments: final_simp_diag,
            refined_by_path,
            bbox_width: max_x - min_x,
            bbox_height: max_y - min_y,
        })
    }
}

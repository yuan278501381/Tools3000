//! 多原型连续曲线形状模板编译器与零堆分配相似度匹配引擎。
//!
//! 1:1 严格移植自 `main:src/gesture/GestureRecognizer.cpp`：
//! - 支持 Chaikin 3 阶平滑圆弧原型 (`chaikin_smooth`)；
//! - 支持 2 段非等长 L 形原型 `(1.0, 0.45) / (0.45, 1.0)`、3 段 180° 折返半回折原型 `(1.0, 0.5, 1.0)`、
//!   4 段闭合正交方框宽扁/窄高/缺口原型及单位框 `[0,1]x[0,1]` 各向异性归一化通道；
//! - 严格落实拓扑防降维保护（严禁多段/圆弧降维误配单段、严禁高复杂度多环误配 2~3 段简单手势）
//!   与 Top1/Top2 擦边歧义保护（`best - second < 2 && best < threshold + 4` 宁缺毋滥）。

use crate::constants::GESTURE_SHAPE_SAMPLE_COUNT;
use crate::geometry::{
    ScaleInvariantBoxMetrics, ShapeSamplePoint, TrackPoint, analyze_scale_invariant_box,
    clamp_gesture_dpi_scale, compute_scale_invariant_path_topology,
    compute_scaled_gesture_min_segment_px, shape_dist,
};
use crate::shapes::{normalize_32_to_zero_mean_unit_rms, resample_polyline_32};

use super::simplify::circular_delta_deg;
use super::{Direction, code_to_directions, is_closed_ortho_box_directions};

/// 单个预编译形状原型（折线 + 可选平滑圆弧）。
#[derive(Debug, Clone, Copy)]
pub struct CompiledShapePrototype {
    pub norm_poly: [ShapeSamplePoint; GESTURE_SHAPE_SAMPLE_COUNT],
    pub norm_arc: [ShapeSamplePoint; GESTURE_SHAPE_SAMPLE_COUNT],
    pub template_straightness: f64,
    pub has_poly: bool,
    pub has_arc: bool,
}

impl Default for CompiledShapePrototype {
    fn default() -> Self {
        Self {
            norm_poly: [ShapeSamplePoint::default(); GESTURE_SHAPE_SAMPLE_COUNT],
            norm_arc: [ShapeSamplePoint::default(); GESTURE_SHAPE_SAMPLE_COUNT],
            template_straightness: 1.0,
            has_poly: false,
            has_arc: false,
        }
    }
}

/// 预编译多原型方向曲线模板（向后兼容旧 `CompiledDirectionTemplate` 字段布局，同时内嵌完整多原型表）。
#[derive(Debug, Clone)]
pub struct CompiledDirectionTemplate {
    pub code: String,
    pub bare_direction: String,
    pub segment_count: usize,
    pub norm_poly: [ShapeSamplePoint; GESTURE_SHAPE_SAMPLE_COUNT],
    pub template_abs_turn_deg: f64,
    pub is_closed_ortho_box: bool,
    pub prototypes: [CompiledShapePrototype; 4],
    pub prototype_count: usize,
}

/// C++ 同名别名，便于外部直接按 `CompiledShapeTemplate` 引用。
pub type CompiledShapeTemplate = CompiledDirectionTemplate;

/// 几何形状相似度匹配候选项。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ShapeMatchCandidate {
    pub code: String,
    pub bare_direction: String,
}

/// 几何形状相似度匹配结果。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ShapeMatchResult {
    pub code: String,
    pub similarity_percent: i32,
    pub runner_up_code: String,
    pub runner_up_similarity_percent: i32,
}

/// 形状相似度匹配诊断信息（即使未达阈值亦记录 Top1/Top2 得分与歧义拒判原因）。
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ShapeMatchDiagnostics {
    pub top1_code: String,
    pub top1_percent: i32,
    pub top2_code: String,
    pub top2_percent: i32,
    pub rejected_by_ambiguity: bool,
    pub skipped_single_segment_candidates: bool,
}

fn polyline_length(pts: &[ShapeSamplePoint]) -> f64 {
    pts.windows(2).map(|w| shape_dist(w[0], w[1])).sum()
}

/// Chaikin 折角圆弧迭代平滑（生成自然弧线原型）。
pub(crate) fn chaikin_smooth(mut pts: Vec<ShapeSamplePoint>, iterations: usize) -> Vec<ShapeSamplePoint> {
    for _ in 0..iterations {
        if pts.len() < 3 {
            break;
        }
        let mut next = Vec::with_capacity(pts.len() * 2);
        next.push(pts[0]);
        for w in pts.windows(2) {
            let p0 = w[0];
            let p1 = w[1];
            next.push(ShapeSamplePoint::new(
                0.75 * p0.x + 0.25 * p1.x,
                0.75 * p0.y + 0.25 * p1.y,
            ));
            next.push(ShapeSamplePoint::new(
                0.25 * p0.x + 0.75 * p1.x,
                0.25 * p0.y + 0.75 * p1.y,
            ));
        }
        next.push(*pts.last().unwrap());
        pts = next;
    }
    pts
}

fn resample_and_normalize_poly(
    raw: &[ShapeSamplePoint],
) -> Option<[ShapeSamplePoint; GESTURE_SHAPE_SAMPLE_COUNT]> {
    let r32 = resample_polyline_32(raw)?;
    normalize_32_to_zero_mean_unit_rms(&r32)
}

/// 热路径零堆分配：栈上等弧长重采样原始轨迹点并零均值单位 RMS 归一化，同时输出总长与笔直度。
fn resample_track_points_and_normalize(
    raw: &[TrackPoint],
) -> Option<([ShapeSamplePoint; GESTURE_SHAPE_SAMPLE_COUNT], f64, f64)> {
    if raw.len() < 2 {
        return None;
    }
    let mut total_len = 0.0;
    for w in raw.windows(2) {
        total_len += ((w[1].x - w[0].x) as f64).hypot((w[1].y - w[0].y) as f64);
    }
    if !total_len.is_finite() || total_len < 1e-4 {
        return None;
    }
    let first = raw[0];
    let last = *raw.last().unwrap();
    let chord = ((last.x - first.x) as f64).hypot((last.y - first.y) as f64);
    let straightness = chord / total_len;

    let step = total_len / (GESTURE_SHAPE_SAMPLE_COUNT - 1) as f64;
    let mut out = [ShapeSamplePoint::default(); GESTURE_SHAPE_SAMPLE_COUNT];
    out[0] = ShapeSamplePoint::new(first.x as f64, first.y as f64);
    let mut out_idx = 1usize;
    let mut accum = 0.0;
    let mut prev = out[0];

    for &pt in &raw[1..] {
        if out_idx >= GESTURE_SHAPE_SAMPLE_COUNT {
            break;
        }
        let curr = ShapeSamplePoint::new(pt.x as f64, pt.y as f64);
        let mut seg_len = shape_dist(prev, curr);
        while seg_len > 1e-9 && accum + seg_len >= step && out_idx < GESTURE_SHAPE_SAMPLE_COUNT {
            let remain = step - accum;
            let t = remain / seg_len;
            let interp = ShapeSamplePoint::new(
                prev.x + (curr.x - prev.x) * t,
                prev.y + (curr.y - prev.y) * t,
            );
            out[out_idx] = interp;
            out_idx += 1;
            prev = interp;
            seg_len = shape_dist(prev, curr);
            accum = 0.0;
        }
        accum += seg_len;
        prev = curr;
    }
    while out_idx < GESTURE_SHAPE_SAMPLE_COUNT {
        out[out_idx] = ShapeSamplePoint::new(last.x as f64, last.y as f64);
        out_idx += 1;
    }

    let norm = normalize_32_to_zero_mean_unit_rms(&out)?;
    Some((norm, total_len, straightness))
}

/// 1:1 复刻 `GestureRecognizer.cpp::scoreNormalizedShapes`：
/// 位置 `0.44` + 全程切向 `0.36` + 端头方向 `0.20` + 局部最大偏差惩罚 + 尾段方向偏离惩罚。
fn score_normalized_shapes(
    u: &[ShapeSamplePoint; GESTURE_SHAPE_SAMPLE_COUNT],
    t: &[ShapeSamplePoint; GESTURE_SHAPE_SAMPLE_COUNT],
) -> f64 {
    let mut dist_sum = 0.0;
    let mut max_dist = 0.0f64;
    for i in 0..GESTURE_SHAPE_SAMPLE_COUNT {
        let d = shape_dist(u[i], t[i]);
        dist_sum += d;
        if d > max_dist {
            max_dist = d;
        }
    }
    let mean_dist = dist_sum / GESTURE_SHAPE_SAMPLE_COUNT as f64;
    let pos_score = (1.0 - mean_dist / 1.45).clamp(0.0, 1.0);

    let mut cos_sum = 0.0;
    let mut valid_tangents = 0usize;
    let mut tail_cos_sum = 0.0;
    let mut tail_tangents = 0usize;
    let tail_start = (GESTURE_SHAPE_SAMPLE_COUNT * 2) / 3;
    for i in 0..(GESTURE_SHAPE_SAMPLE_COUNT - 1) {
        let ux = u[i + 1].x - u[i].x;
        let uy = u[i + 1].y - u[i].y;
        let tx = t[i + 1].x - t[i].x;
        let ty = t[i + 1].y - t[i].y;
        let u_len = ux.hypot(uy);
        let t_len = tx.hypot(ty);
        if u_len > 1e-6 && t_len > 1e-6 {
            let c = (ux * tx + uy * ty) / (u_len * t_len);
            cos_sum += c;
            valid_tangents += 1;
            if i >= tail_start {
                tail_cos_sum += c;
                tail_tangents += 1;
            }
        }
    }
    let avg_cos = if valid_tangents > 0 {
        cos_sum / valid_tangents as f64
    } else {
        0.0
    };
    let dir_score = avg_cos.clamp(0.0, 1.0);

    let endpoint_cos = |a: usize, b: usize| -> f64 {
        let ux = u[b].x - u[a].x;
        let uy = u[b].y - u[a].y;
        let tx = t[b].x - t[a].x;
        let ty = t[b].y - t[a].y;
        let u_len = ux.hypot(uy);
        let t_len = tx.hypot(ty);
        if u_len <= 1e-6 || t_len <= 1e-6 {
            return 0.0;
        }
        ((ux * tx + uy * ty) / (u_len * t_len)).clamp(0.0, 1.0)
    };
    let span = 3usize;
    let start_cos = endpoint_cos(0, span);
    let end_cos = endpoint_cos(
        GESTURE_SHAPE_SAMPLE_COUNT - 1 - span,
        GESTURE_SHAPE_SAMPLE_COUNT - 1,
    );
    let endpoint_score = 0.5 * (start_cos + end_cos);

    let mut score = (0.44 * pos_score + 0.36 * dir_score + 0.20 * endpoint_score) * 100.0;

    if max_dist > 1.25 {
        let penalty = (1.0 - (max_dist - 1.25) * 0.28).clamp(0.55, 1.0);
        score *= penalty;
    }
    if tail_tangents >= 3 {
        let tail_avg_cos = tail_cos_sum / tail_tangents as f64;
        if tail_avg_cos < 0.15 {
            let tail_penalty = (0.68 + tail_avg_cos * 0.80).clamp(0.50, 0.88);
            score *= tail_penalty;
        }
    }
    score
}

fn compute_template_abs_turn_deg(dirs: &[Direction]) -> f64 {
    if dirs.len() < 2 {
        return 0.0;
    }
    dirs.windows(2)
        .map(|w| circular_delta_deg(w[0].center_deg(), w[1].center_deg()))
        .sum()
}

fn build_compiled_prototype(
    dirs: &[Direction],
    weights: &[f64],
    allow_arc_smooth: bool,
) -> Option<CompiledShapePrototype> {
    if dirs.is_empty() {
        return None;
    }
    let mut poly = Vec::with_capacity(dirs.len() + 1);
    let mut cur = ShapeSamplePoint::new(0.0, 0.0);
    poly.push(cur);
    for (i, &d) in dirs.iter().enumerate() {
        let w = weights.get(i).copied().unwrap_or(1.0);
        let (vx, vy) = d.unit_vector_screen();
        cur = ShapeSamplePoint::new(cur.x + vx * w, cur.y + vy * w);
        poly.push(cur);
    }
    let tpl_len = polyline_length(&poly);
    let straightness = if tpl_len > 1e-4 {
        shape_dist(poly[0], *poly.last().unwrap()) / tpl_len
    } else {
        1.0
    };
    let norm_poly = resample_and_normalize_poly(&poly)?;
    let mut proto = CompiledShapePrototype {
        norm_poly,
        norm_arc: [ShapeSamplePoint::default(); GESTURE_SHAPE_SAMPLE_COUNT],
        template_straightness: straightness,
        has_poly: true,
        has_arc: false,
    };
    if allow_arc_smooth
        && dirs.len() >= 2
        && let Some(norm_arc) = resample_and_normalize_poly(&chaikin_smooth(poly, 3))
    {
        proto.norm_arc = norm_arc;
        proto.has_arc = true;
    }
    Some(proto)
}

fn compile_single_shape_template(code: &str, bare_direction: &str) -> CompiledShapeTemplate {
    let dirs = code_to_directions(bare_direction);
    let mut tpl = CompiledShapeTemplate {
        code: code.to_string(),
        bare_direction: bare_direction.to_string(),
        segment_count: dirs.len(),
        norm_poly: [ShapeSamplePoint::default(); GESTURE_SHAPE_SAMPLE_COUNT],
        template_abs_turn_deg: compute_template_abs_turn_deg(&dirs),
        is_closed_ortho_box: false,
        prototypes: [CompiledShapePrototype::default(); 4],
        prototype_count: 0,
    };
    if dirs.is_empty() {
        return tpl;
    }

    let push_proto = |t: &mut CompiledShapeTemplate, weights: &[f64], allow_arc: bool| {
        if t.prototype_count >= t.prototypes.len() {
            return;
        }
        if let Some(proto) = build_compiled_prototype(&dirs, weights, allow_arc) {
            if t.prototype_count == 0 {
                t.norm_poly = proto.norm_poly;
            }
            t.prototypes[t.prototype_count] = proto;
            t.prototype_count += 1;
        }
    };

    let equal_weights = vec![1.0; dirs.len()];
    push_proto(&mut tpl, &equal_weights, true);

    // 2 段折线手势：对称覆盖「长起笔+短收笔」与「短起笔+长收笔」原型
    if dirs.len() == 2 {
        push_proto(&mut tpl, &[1.0, 0.45], false);
        push_proto(&mut tpl, &[0.45, 1.0], false);
    }
    // 3 段 180° 折返象形手势（如 T 形 L-R-D / R-L-D）：追加半回折原型
    if dirs.len() == 3
        && dirs[0].opposite_cardinal() != Direction::None
        && dirs[1] == dirs[0].opposite_cardinal()
        && dirs[2] != dirs[0]
        && dirs[2] != dirs[1]
    {
        push_proto(&mut tpl, &[1.0, 0.5, 1.0], false);
    }
    // 4 段正交闭合矩形手势（8 种 CW/CCW 起笔角）：宽扁/窄高/比例缺口多原型 + 单位框通道
    if dirs.len() == 4 && is_closed_ortho_box_directions(dirs[0], dirs[1], dirs[2], dirs[3]) {
        tpl.is_closed_ortho_box = true;
        push_proto(&mut tpl, &[2.4, 1.0, 2.4, 1.0], false);
        push_proto(&mut tpl, &[1.0, 2.4, 1.0, 2.4], false);
        push_proto(&mut tpl, &[1.0, 1.0, 1.0, 0.72], false);
    }
    tpl
}

fn score_compiled_template(
    norm_user: &[ShapeSamplePoint; GESTURE_SHAPE_SAMPLE_COUNT],
    user_straightness: f64,
    tpl: &CompiledShapeTemplate,
    unit_box: Option<&ScaleInvariantBoxMetrics>,
) -> i32 {
    if tpl.prototype_count == 0 || tpl.segment_count == 0 {
        return 0;
    }
    let mut best_score = 0.0f64;
    for proto in &tpl.prototypes[..tpl.prototype_count] {
        if !proto.has_poly {
            continue;
        }
        let mut score = score_normalized_shapes(norm_user, &proto.norm_poly);
        if proto.has_arc {
            score = score.max(score_normalized_shapes(norm_user, &proto.norm_arc));
        }
        // 直线/折弯形态防混淆护栏
        if (tpl.segment_count == 1 && user_straightness < 0.72)
            || (tpl.segment_count >= 2
                && proto.template_straightness < 0.88
                && user_straightness > 0.95)
        {
            score *= 0.72;
        }
        if score > best_score {
            best_score = score;
        }
    }

    // 4 边正交闭合方框单位框各向异性归一化打分（消除 2:1~5:1 宽扁/窄高矩形失分，严格区分 CW/CCW）
    if tpl.is_closed_ortho_box
        && let Some(ub) = unit_box
        && ub.is_valid_box
        && tpl.prototype_count > 0
    {
        let unit_proto = &tpl.prototypes[0];
        if unit_proto.has_poly {
            let mut unit_score = score_normalized_shapes(&ub.unit_norm, &unit_proto.norm_poly);
            if unit_proto.has_arc {
                unit_score =
                    unit_score.max(score_normalized_shapes(&ub.unit_norm, &unit_proto.norm_arc));
            }
            if unit_score > best_score {
                best_score = unit_score;
            }
        }
    }

    (best_score.round() as i32).clamp(0, 100)
}

/// 预编译候选手势为多原型零堆分配形状模板表（跳过单段直线，杜绝多段降维误配单段）。
pub fn compile_gesture_shape_templates(
    candidates: &[ShapeMatchCandidate],
) -> Vec<CompiledShapeTemplate> {
    let mut out = Vec::with_capacity(candidates.len());
    for cand in candidates {
        if cand.code.is_empty() || cand.bare_direction.is_empty() {
            continue;
        }
        let tpl = compile_single_shape_template(&cand.code, &cand.bare_direction);
        if tpl.segment_count >= 2 && tpl.prototype_count > 0 {
            out.push(tpl);
        }
    }
    out
}

/// 兼容旧签名：从 `(full_code, bare_dir)` 二元组编译多原型方向曲线模板表。
pub fn compile_direction_templates(
    candidates: &[(String, String)],
) -> Vec<CompiledDirectionTemplate> {
    let converted: Vec<ShapeMatchCandidate> = candidates
        .iter()
        .map(|(code, bare_direction)| ShapeMatchCandidate {
            code: code.clone(),
            bare_direction: bare_direction.clone(),
        })
        .collect();
    compile_gesture_shape_templates(&converted)
}

/// 计算原始轨迹与规范方向编码（折线 + 圆弧 + 非等长 + 单位方框多原型）的方向敏感几何相似度 `(0..=100)`。
pub fn compute_gesture_shape_similarity(
    raw_points: &[TrackPoint],
    bare_direction_code: &str,
) -> i32 {
    if raw_points.len() < 2 || bare_direction_code.is_empty() {
        return 0;
    }
    let Some((norm_user, total_len, user_straightness)) =
        resample_track_points_and_normalize(raw_points)
    else {
        return 0;
    };
    if total_len < 12.0 {
        return 0;
    }
    let tpl = compile_single_shape_template(bare_direction_code, bare_direction_code);
    if tpl.is_closed_ortho_box {
        let unit_box = analyze_scale_invariant_box(raw_points, 14, 1.0);
        score_compiled_template(&norm_user, user_straightness, &tpl, Some(&unit_box))
    } else {
        score_compiled_template(&norm_user, user_straightness, &tpl, None)
    }
}

/// 在预编译多原型模板集中执行零堆分配几何形状匹配（含拓扑保护与 Top1/Top2 擦边歧义保护）。
pub fn match_best_compiled_gesture_shape(
    raw_points: &[TrackPoint],
    compiled_templates: &[CompiledShapeTemplate],
    threshold_percent: i32,
    min_segment_distance: i32,
    out_diagnostics: Option<&mut ShapeMatchDiagnostics>,
    dpi_scale: f64,
) -> Option<ShapeMatchResult> {
    let mut local_diag = ShapeMatchDiagnostics {
        skipped_single_segment_candidates: true,
        ..ShapeMatchDiagnostics::default()
    };

    let finish_none = |diag_out: Option<&mut ShapeMatchDiagnostics>, diag: ShapeMatchDiagnostics| {
        if let Some(d) = diag_out {
            *d = diag;
        }
        None
    };

    let threshold = threshold_percent.clamp(50, 100);
    if threshold >= 100 || raw_points.len() < 2 || compiled_templates.is_empty() {
        return finish_none(out_diagnostics, local_diag);
    }

    let s = clamp_gesture_dpi_scale(dpi_scale);
    let Some((norm_user, total_len, user_straightness)) =
        resample_track_points_and_normalize(raw_points)
    else {
        return finish_none(out_diagnostics, local_diag);
    };
    let min_required_len =
        compute_scaled_gesture_min_segment_px(min_segment_distance, s).max(12.0 * s);
    if total_len < min_required_len {
        return finish_none(out_diagnostics, local_diag);
    }

    let user_topo = compute_scale_invariant_path_topology(raw_points, 12.0, s);
    let has_closed_box = compiled_templates.iter().any(|t| t.is_closed_ortho_box);
    let unit_box = if has_closed_box {
        analyze_scale_invariant_box(raw_points, min_segment_distance, s)
    } else {
        ScaleInvariantBoxMetrics::default()
    };

    let mut best_score = -1i32;
    let mut second_best_score = -1i32;
    let mut best_tpl: Option<&CompiledShapeTemplate> = None;
    let mut second_best_tpl: Option<&CompiledShapeTemplate> = None;

    for tpl in compiled_templates {
        // 拓扑保护铁律 1：绝不允许未命中的多段/圆弧轨迹通过形状相似度降维误触单段手势
        if tpl.segment_count <= 1 || tpl.prototype_count == 0 {
            continue;
        }
        // 拓扑保护铁律 2：绝不允许高复杂度/多环乱画轨迹借形状兜底降维错配 2~3 段简单手势
        if user_topo.total_abs_turn_deg > tpl.template_abs_turn_deg + 210.0 {
            continue;
        }
        if user_topo.significant_turns > tpl.segment_count + 2 {
            continue;
        }

        let box_opt = (tpl.is_closed_ortho_box && unit_box.is_valid_box).then_some(&unit_box);
        let score = score_compiled_template(&norm_user, user_straightness, tpl, box_opt);
        if score > best_score {
            if let Some(prev) = best_tpl
                && tpl.bare_direction != prev.bare_direction
            {
                second_best_score = best_score;
                second_best_tpl = best_tpl;
            }
            best_score = score;
            best_tpl = Some(tpl);
        } else if best_tpl.is_none_or(|prev| tpl.bare_direction != prev.bare_direction)
            && score > second_best_score
        {
            second_best_score = score;
            second_best_tpl = Some(tpl);
        }
    }

    local_diag.top1_code = best_tpl.map(|t| t.code.clone()).unwrap_or_default();
    local_diag.top1_percent = best_score.max(0);
    local_diag.top2_code = second_best_tpl.map(|t| t.code.clone()).unwrap_or_default();
    local_diag.top2_percent = second_best_score.max(0);

    let Some(winner) = best_tpl else {
        return finish_none(out_diagnostics, local_diag);
    };
    if best_score < threshold {
        return finish_none(out_diagnostics, local_diag);
    }

    // 防擦边歧义：两个不同手势同时紧贴阈值且分差 < 2% 时宁缺毋滥
    if second_best_score >= threshold
        && (best_score - second_best_score) < 2
        && best_score < threshold + 4
    {
        local_diag.rejected_by_ambiguity = true;
        return finish_none(out_diagnostics, local_diag);
    }

    if let Some(d) = out_diagnostics {
        *d = local_diag;
    }
    Some(ShapeMatchResult {
        code: winner.code.clone(),
        similarity_percent: best_score,
        runner_up_code: second_best_tpl.map(|t| t.code.clone()).unwrap_or_default(),
        runner_up_similarity_percent: second_best_score.max(0),
    })
}

/// 在候选项集合中寻找几何相似度最高且达到 `threshold_percent` 的多段手势。
pub fn match_best_gesture_shape(
    raw_points: &[TrackPoint],
    candidates: &[ShapeMatchCandidate],
    threshold_percent: i32,
    min_segment_distance: i32,
    out_diagnostics: Option<&mut ShapeMatchDiagnostics>,
    dpi_scale: f64,
) -> Option<ShapeMatchResult> {
    let threshold = threshold_percent.clamp(50, 100);
    if threshold >= 100 || raw_points.len() < 2 || candidates.is_empty() {
        if let Some(d) = out_diagnostics {
            *d = ShapeMatchDiagnostics {
                skipped_single_segment_candidates: true,
                ..ShapeMatchDiagnostics::default()
            };
        }
        return None;
    }
    let compiled = compile_gesture_shape_templates(candidates);
    match_best_compiled_gesture_shape(
        raw_points,
        &compiled,
        threshold_percent,
        min_segment_distance,
        out_diagnostics,
        dpi_scale,
    )
}

/// 兼容旧签名：在预编译方向曲线模板集中执行热路径零堆分配连续曲线相似度匹配。
pub fn match_best_compiled_direction_template(
    raw_points: &[TrackPoint],
    templates: &[CompiledDirectionTemplate],
    threshold_percent: i32,
) -> Option<(String, i32)> {
    if raw_points.len() < 4 || templates.is_empty() || threshold_percent >= 100 {
        return None;
    }
    let hit = match_best_compiled_gesture_shape(
        raw_points,
        templates,
        threshold_percent,
        14,
        None,
        1.0,
    )?;
    Some((hit.code, hit.similarity_percent))
}

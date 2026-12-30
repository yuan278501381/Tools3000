//! 32 点 `$1` 连续曲线几何与自由形状库及预编译热路径零堆分配匹配引擎。
//!
//! 严格对照原 C++ `src/gesture/GestureShapeLibrary.h` 完整移植：
//! - 支持 6 类内置几何形状（`circle` / `square` / `triangle` / `check` / `z_shape` / `alpha`）
//!   及最多 64 个用户自定义手绘形状（`SHAPE:custom_*`）；
//! - 方形自动融合 `analyze_scale_invariant_box` 单位框尺度/纵横比双重不变原型；
//! - 匹配热路径 100% 栈上定长 32 点零堆分配评分。

use std::f64::consts::PI;

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::constants::{
    DEFAULT_NAMED_SHAPE_MATCH_THRESHOLD, GESTURE_SHAPE_CODE_PREFIX, GESTURE_SHAPE_SAMPLE_COUNT,
};
use crate::geometry::{ShapeSamplePoint, TrackPoint, analyze_scale_invariant_box, shape_dist};

/// 内置几何形状元数据。
#[derive(Debug, Clone, PartialEq)]
pub struct BuiltinGestureShapeSpec {
    pub id: &'static str,
    pub code: &'static str,
    pub name_zh: &'static str,
    pub name_en: &'static str,
    pub description_zh: &'static str,
    pub description_en: &'static str,
    pub is_closed_loop: bool,
    pub preview_points: [ShapeSamplePoint; GESTURE_SHAPE_SAMPLE_COUNT],
}

/// 用户自定义手绘形状（持久化至 `/gesture/customShapes`）。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CustomGestureShape {
    pub id: String,
    pub name: String,
    pub points: Vec<ShapeSamplePoint>,
    #[serde(default)]
    pub created_at: i64,
}

/// 预编译命名形状模板（配置变更时一次性编译，热路径零堆分配打分）。
#[derive(Debug, Clone)]
pub struct CompiledNamedShapeTemplate {
    pub code: String,
    pub shape_id: String,
    pub is_closed_loop: bool,
    pub is_custom: bool,
    pub prototypes: Vec<[ShapeSamplePoint; GESTURE_SHAPE_SAMPLE_COUNT]>,
    pub unit_box_prototypes: Vec<[ShapeSamplePoint; GESTURE_SHAPE_SAMPLE_COUNT]>,
}

/// 形状匹配命中结果。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct NamedShapeMatchResult {
    pub code: String,
    pub shape_id: String,
    pub similarity_percent: i32,
}

fn polyline_len(pts: &[ShapeSamplePoint]) -> f64 {
    pts.windows(2).map(|w| shape_dist(w[0], w[1])).sum()
}

pub(crate) fn resample_polyline_32(
    raw: &[ShapeSamplePoint],
) -> Option<[ShapeSamplePoint; GESTURE_SHAPE_SAMPLE_COUNT]> {
    if raw.len() < 2 {
        return None;
    }
    let total_len = polyline_len(raw);
    if !total_len.is_finite() || total_len < 1e-4 {
        return None;
    }
    let step = total_len / (GESTURE_SHAPE_SAMPLE_COUNT - 1) as f64;
    let mut out = [ShapeSamplePoint::default(); GESTURE_SHAPE_SAMPLE_COUNT];
    out[0] = raw[0];
    let mut out_idx = 1usize;
    let mut accum = 0.0;
    let mut prev = raw[0];

    for &curr in &raw[1..] {
        if out_idx >= GESTURE_SHAPE_SAMPLE_COUNT {
            break;
        }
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
    let last = *raw.last().unwrap();
    while out_idx < GESTURE_SHAPE_SAMPLE_COUNT {
        out[out_idx] = last;
        out_idx += 1;
    }
    Some(out)
}

fn normalize_32_to_unit_box(pts: &mut [ShapeSamplePoint; GESTURE_SHAPE_SAMPLE_COUNT]) -> bool {
    let (mut min_x, mut max_x) = (pts[0].x, pts[0].x);
    let (mut min_y, mut max_y) = (pts[0].y, pts[0].y);
    for p in pts.iter() {
        if !p.x.is_finite() || !p.y.is_finite() {
            return false;
        }
        min_x = min_x.min(p.x);
        max_x = max_x.max(p.x);
        min_y = min_y.min(p.y);
        max_y = max_y.max(p.y);
    }
    let w = max_x - min_x;
    let h = max_y - min_y;
    let span = w.max(h);
    if span < 1e-4 {
        return false;
    }
    let margin = 0.08;
    let inner = 1.0 - 2.0 * margin;
    let scale = inner / span;
    let ox = margin + (inner - w * scale) * 0.5;
    let oy = margin + (inner - h * scale) * 0.5;
    for p in pts.iter_mut() {
        p.x = (p.x - min_x) * scale + ox;
        p.y = (p.y - min_y) * scale + oy;
    }
    true
}

pub(crate) fn normalize_32_to_zero_mean_unit_rms(
    input: &[ShapeSamplePoint; GESTURE_SHAPE_SAMPLE_COUNT],
) -> Option<[ShapeSamplePoint; GESTURE_SHAPE_SAMPLE_COUNT]> {
    let mut cx = 0.0;
    let mut cy = 0.0;
    for p in input {
        if !p.x.is_finite() || !p.y.is_finite() {
            return None;
        }
        cx += p.x;
        cy += p.y;
    }
    cx /= GESTURE_SHAPE_SAMPLE_COUNT as f64;
    cy /= GESTURE_SHAPE_SAMPLE_COUNT as f64;

    let mut out = [ShapeSamplePoint::default(); GESTURE_SHAPE_SAMPLE_COUNT];
    let mut sq_sum = 0.0;
    for i in 0..GESTURE_SHAPE_SAMPLE_COUNT {
        out[i].x = input[i].x - cx;
        out[i].y = input[i].y - cy;
        sq_sum += out[i].x * out[i].x + out[i].y * out[i].y;
    }
    let rms = (sq_sum / GESTURE_SHAPE_SAMPLE_COUNT as f64).sqrt();
    if !rms.is_finite() || rms < 1e-4 {
        return None;
    }
    for p in &mut out {
        p.x /= rms;
        p.y /= rms;
    }
    Some(out)
}

/// 位置 + 切向 + 端点方向融合 `$1` 相似度打分（0..=100，零堆分配）。
pub(crate) fn score_normalized_shape(
    u: &[ShapeSamplePoint; GESTURE_SHAPE_SAMPLE_COUNT],
    t: &[ShapeSamplePoint; GESTURE_SHAPE_SAMPLE_COUNT],
) -> f64 {
    let mut dist_sum = 0.0;
    let mut max_dist = 0.0f64;
    for i in 0..GESTURE_SHAPE_SAMPLE_COUNT {
        let d = shape_dist(u[i], t[i]);
        dist_sum += d;
        max_dist = max_dist.max(d);
    }
    let mean_dist = dist_sum / GESTURE_SHAPE_SAMPLE_COUNT as f64;
    let pos_score = (1.0 - mean_dist / 1.42).clamp(0.0, 1.0);

    let mut cos_sum = 0.0;
    let mut valid_tangents = 0usize;
    for i in 0..(GESTURE_SHAPE_SAMPLE_COUNT - 1) {
        let ux = u[i + 1].x - u[i].x;
        let uy = u[i + 1].y - u[i].y;
        let tx = t[i + 1].x - t[i].x;
        let ty = t[i + 1].y - t[i].y;
        let u_len = ux.hypot(uy);
        let t_len = tx.hypot(ty);
        if u_len > 1e-6 && t_len > 1e-6 {
            cos_sum += (ux * tx + uy * ty) / (u_len * t_len);
            valid_tangents += 1;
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
    let endpoint_score = 0.5
        * (endpoint_cos(0, 3)
            + endpoint_cos(GESTURE_SHAPE_SAMPLE_COUNT - 4, GESTURE_SHAPE_SAMPLE_COUNT - 1));

    let mut score = (0.46 * pos_score + 0.36 * dir_score + 0.18 * endpoint_score) * 100.0;
    if max_dist > 1.35 {
        let penalty = (1.0 - (max_dist - 1.35) * 0.25).clamp(0.55, 1.0);
        score *= penalty;
    }
    score
}

fn build_circle_points(start_angle_rad: f64, clockwise: bool) -> Vec<ShapeSamplePoint> {
    const STEPS: usize = 64;
    let mut pts = Vec::with_capacity(STEPS + 1);
    for i in 0..=STEPS {
        let frac = i as f64 / STEPS as f64;
        let dir = if clockwise { 1.0 } else { -1.0 };
        let ang = start_angle_rad + dir * 2.0 * PI * frac;
        pts.push(ShapeSamplePoint::new(
            0.5 + 0.42 * ang.cos(),
            0.5 + 0.42 * ang.sin(),
        ));
    }
    pts
}

fn build_polygon_cycle(
    verts: &[ShapeSamplePoint],
    start_idx: usize,
    reverse: bool,
) -> Vec<ShapeSamplePoint> {
    let n = verts.len();
    let mut pts = Vec::with_capacity(n + 1);
    for k in 0..=n {
        let idx = if reverse {
            (start_idx + n - (k % n)) % n
        } else {
            (start_idx + k) % n
        };
        pts.push(verts[idx]);
    }
    pts
}

fn build_alpha_points(reversed: bool) -> Vec<ShapeSamplePoint> {
    let mut pts = vec![
        ShapeSamplePoint::new(0.86, 0.20),
        ShapeSamplePoint::new(0.72, 0.36),
        ShapeSamplePoint::new(0.58, 0.56),
        ShapeSamplePoint::new(0.42, 0.76),
        ShapeSamplePoint::new(0.28, 0.84),
        ShapeSamplePoint::new(0.16, 0.78),
        ShapeSamplePoint::new(0.10, 0.62),
        ShapeSamplePoint::new(0.12, 0.42),
        ShapeSamplePoint::new(0.20, 0.24),
        ShapeSamplePoint::new(0.34, 0.18),
        ShapeSamplePoint::new(0.48, 0.26),
        ShapeSamplePoint::new(0.60, 0.44),
        ShapeSamplePoint::new(0.72, 0.64),
        ShapeSamplePoint::new(0.86, 0.82),
    ];
    if reversed {
        pts.reverse();
    }
    pts
}

fn push_proto(poly: &[ShapeSamplePoint], dest: &mut Vec<[ShapeSamplePoint; GESTURE_SHAPE_SAMPLE_COUNT]>) {
    if let Some(resampled) = resample_polyline_32(poly)
        && let Some(norm) = normalize_32_to_zero_mean_unit_rms(&resampled)
    {
        dest.push(norm);
    }
}

/// 拆分完整手势编码的 `[Edge+][Mods+][Trigger+]` 大写前缀与裸编码。
pub fn split_gesture_code_prefix_and_bare(code: &str) -> (String, String) {
    let trimmed = code.trim();
    match trimmed.rfind('+') {
        Some(pos) => (
            trimmed[..=pos].to_ascii_uppercase(),
            trimmed[pos + 1..].to_string(),
        ),
        None => (String::new(), trimmed.to_string()),
    }
}

/// 判定编码是否为自由形状编码（兼容 `SHAPE:*` 与 `Middle+SHAPE:*`）。
pub fn is_shape_gesture_code(code: &str) -> bool {
    let (_, bare) = split_gesture_code_prefix_and_bare(code);
    bare.len() > GESTURE_SHAPE_CODE_PREFIX.len()
        && bare[..GESTURE_SHAPE_CODE_PREFIX.len()].eq_ignore_ascii_case(GESTURE_SHAPE_CODE_PREFIX)
}

/// 从 `SHAPE:<id>` 中提取小写规范 `shape_id`。
pub fn extract_shape_id_from_code(code: &str) -> Option<String> {
    if !is_shape_gesture_code(code) {
        return None;
    }
    let (_, bare) = split_gesture_code_prefix_and_bare(code);
    Some(bare[GESTURE_SHAPE_CODE_PREFIX.len()..].to_ascii_lowercase())
}

/// 生成规范自由形状编码 `"SHAPE:<lower_id>"`。
pub fn format_shape_gesture_code(shape_id: &str) -> String {
    format!("{GESTURE_SHAPE_CODE_PREFIX}{}", shape_id.to_ascii_lowercase())
}

/// 清洗并规范化自定义形状 ID（仅保留 `[a-z0-9_-]`，自动补齐 `custom_` 前缀）。
pub fn sanitize_custom_shape_id(raw_id: &str) -> Option<String> {
    let tail = if is_shape_gesture_code(raw_id) {
        raw_id.rsplit_once(':').map_or(raw_id, |(_, t)| t)
    } else {
        raw_id
    };
    let mut clean: String = tail
        .chars()
        .filter(|c| c.is_ascii_alphanumeric() || *c == '_' || *c == '-')
        .take(48)
        .map(|c| c.to_ascii_lowercase())
        .collect();
    if clean.is_empty() {
        return None;
    }
    if !clean.starts_with("custom_") {
        clean = format!("custom_{clean}");
    }
    Some(clean)
}

/// 将浮点原始轨迹点等比归一化为 32 点 `[0.08..0.92]` 坐标。
pub fn normalize_raw_points_to_32(
    raw_points: &[ShapeSamplePoint],
) -> Option<[ShapeSamplePoint; GESTURE_SHAPE_SAMPLE_COUNT]> {
    let mut arr = resample_polyline_32(raw_points)?;
    if !normalize_32_to_unit_box(&mut arr) {
        return None;
    }
    Some(arr)
}

/// 将屏幕像素整数轨迹点归一化为 32 点 `[0.08..0.92]` 坐标。
pub fn normalize_track_points_to_32(
    raw_points: &[TrackPoint],
) -> Option<[ShapeSamplePoint; GESTURE_SHAPE_SAMPLE_COUNT]> {
    let fpts: Vec<ShapeSamplePoint> = raw_points
        .iter()
        .map(|p| ShapeSamplePoint::new(p.x as f64, p.y as f64))
        .collect();
    normalize_raw_points_to_32(&fpts)
}

/// 返回全部 6 类内置几何形状规范目录。
pub fn builtin_gesture_shapes() -> Vec<BuiltinGestureShapeSpec> {
    let sq_verts = [
        ShapeSamplePoint::new(0.10, 0.10),
        ShapeSamplePoint::new(0.90, 0.10),
        ShapeSamplePoint::new(0.90, 0.90),
        ShapeSamplePoint::new(0.10, 0.90),
    ];
    let tri_verts = [
        ShapeSamplePoint::new(0.50, 0.10),
        ShapeSamplePoint::new(0.90, 0.86),
        ShapeSamplePoint::new(0.10, 0.86),
    ];
    let check_poly = [
        ShapeSamplePoint::new(0.12, 0.54),
        ShapeSamplePoint::new(0.38, 0.84),
        ShapeSamplePoint::new(0.88, 0.18),
    ];
    let z_poly = [
        ShapeSamplePoint::new(0.12, 0.16),
        ShapeSamplePoint::new(0.88, 0.16),
        ShapeSamplePoint::new(0.14, 0.84),
        ShapeSamplePoint::new(0.88, 0.84),
    ];

    vec![
        BuiltinGestureShapeSpec {
            id: "circle",
            code: "SHAPE:circle",
            name_zh: "圆形",
            name_en: "Circle",
            description_zh: "一笔画圆（支持顺/逆时针及任意方位起笔）",
            description_en: "Draw a circle in one stroke (CW/CCW from any starting point)",
            is_closed_loop: true,
            preview_points: normalize_raw_points_to_32(&build_circle_points(-PI * 0.5, true))
                .unwrap_or([ShapeSamplePoint::default(); GESTURE_SHAPE_SAMPLE_COUNT]),
        },
        BuiltinGestureShapeSpec {
            id: "square",
            code: "SHAPE:square",
            name_zh: "方形",
            name_en: "Square",
            description_zh: "一笔画方框（支持顺/逆时针及任意角起笔）",
            description_en: "Draw a square in one stroke (CW/CCW from any corner)",
            is_closed_loop: true,
            preview_points: normalize_raw_points_to_32(&build_polygon_cycle(&sq_verts, 0, false))
                .unwrap_or([ShapeSamplePoint::default(); GESTURE_SHAPE_SAMPLE_COUNT]),
        },
        BuiltinGestureShapeSpec {
            id: "triangle",
            code: "SHAPE:triangle",
            name_zh: "三角形",
            name_en: "Triangle",
            description_zh: "一笔画三角形（支持顺/逆时针及任意顶点起笔）",
            description_en: "Draw a triangle in one stroke (CW/CCW from any vertex)",
            is_closed_loop: true,
            preview_points: normalize_raw_points_to_32(&build_polygon_cycle(&tri_verts, 0, false))
                .unwrap_or([ShapeSamplePoint::default(); GESTURE_SHAPE_SAMPLE_COUNT]),
        },
        BuiltinGestureShapeSpec {
            id: "check",
            code: "SHAPE:check",
            name_zh: "对勾",
            name_en: "Checkmark",
            description_zh: "向右下短顿再向右上长挑画出对勾",
            description_en: "Short stroke down-right followed by a long stroke up-right",
            is_closed_loop: false,
            preview_points: normalize_raw_points_to_32(&check_poly)
                .unwrap_or([ShapeSamplePoint::default(); GESTURE_SHAPE_SAMPLE_COUNT]),
        },
        BuiltinGestureShapeSpec {
            id: "z_shape",
            code: "SHAPE:z_shape",
            name_zh: "Z字形",
            name_en: "Z-Shape",
            description_zh: "从左上向右、斜向左下再向右画出 Z 字形",
            description_en: "Right, diagonal down-left, then right to draw a Z",
            is_closed_loop: false,
            preview_points: normalize_raw_points_to_32(&z_poly)
                .unwrap_or([ShapeSamplePoint::default(); GESTURE_SHAPE_SAMPLE_COUNT]),
        },
        BuiltinGestureShapeSpec {
            id: "alpha",
            code: "SHAPE:alpha",
            name_zh: "阿尔法环",
            name_en: "Alpha Loop",
            description_zh: "一笔画出 α 丝带环（支持正反绕向）",
            description_en: "Draw an alpha ribbon loop in one stroke (either winding direction)",
            is_closed_loop: false,
            preview_points: normalize_raw_points_to_32(&build_alpha_points(false))
                .unwrap_or([ShapeSamplePoint::default(); GESTURE_SHAPE_SAMPLE_COUNT]),
        },
    ]
}

/// 将内置形状元数据转为 JSON 供 `gesture.listShapes` 返回。
pub fn builtin_shape_to_json(spec: &BuiltinGestureShapeSpec) -> Value {
    let pts: Vec<Value> = spec
        .preview_points
        .iter()
        .map(|p| json!([p.x, p.y]))
        .collect();
    json!({
        "id": spec.id,
        "code": spec.code,
        "name": spec.name_zh,
        "nameZh": spec.name_zh,
        "nameEn": spec.name_en,
        "descriptionZh": spec.description_zh,
        "descriptionEn": spec.description_en,
        "builtin": true,
        "isClosedLoop": spec.is_closed_loop,
        "createdAt": 0,
        "points": pts,
    })
}

/// 编译单个命名形状（内置 6 类或自定义形状）为多原型热路径模板。
pub fn compile_named_shape_template(
    full_code: impl Into<String>,
    shape_id_raw: &str,
    custom_shapes: &[CustomGestureShape],
) -> Option<CompiledNamedShapeTemplate> {
    let shape_id = shape_id_raw.trim().to_ascii_lowercase();
    if shape_id.is_empty() {
        return None;
    }
    let mut tpl = CompiledNamedShapeTemplate {
        code: full_code.into(),
        shape_id: shape_id.clone(),
        is_closed_loop: false,
        is_custom: false,
        prototypes: Vec::new(),
        unit_box_prototypes: Vec::new(),
    };

    match shape_id.as_str() {
        "circle" => {
            tpl.is_closed_loop = true;
            for ang in [-PI * 0.5, 0.0, PI * 0.5, PI] {
                push_proto(&build_circle_points(ang, true), &mut tpl.prototypes);
                push_proto(&build_circle_points(ang, false), &mut tpl.prototypes);
            }
            Some(tpl)
        }
        "square" => {
            tpl.is_closed_loop = true;
            let verts = [
                ShapeSamplePoint::new(0.10, 0.10),
                ShapeSamplePoint::new(0.90, 0.10),
                ShapeSamplePoint::new(0.90, 0.90),
                ShapeSamplePoint::new(0.10, 0.90),
            ];
            let unit_verts = [
                ShapeSamplePoint::new(0.0, 0.0),
                ShapeSamplePoint::new(1.0, 0.0),
                ShapeSamplePoint::new(1.0, 1.0),
                ShapeSamplePoint::new(0.0, 1.0),
            ];
            for s in 0..4 {
                push_proto(&build_polygon_cycle(&verts, s, false), &mut tpl.prototypes);
                push_proto(&build_polygon_cycle(&verts, s, true), &mut tpl.prototypes);
                push_proto(
                    &build_polygon_cycle(&unit_verts, s, false),
                    &mut tpl.unit_box_prototypes,
                );
                push_proto(
                    &build_polygon_cycle(&unit_verts, s, true),
                    &mut tpl.unit_box_prototypes,
                );
            }
            Some(tpl)
        }
        "triangle" => {
            tpl.is_closed_loop = true;
            let verts = [
                ShapeSamplePoint::new(0.50, 0.10),
                ShapeSamplePoint::new(0.90, 0.86),
                ShapeSamplePoint::new(0.10, 0.86),
            ];
            for s in 0..3 {
                push_proto(&build_polygon_cycle(&verts, s, false), &mut tpl.prototypes);
                push_proto(&build_polygon_cycle(&verts, s, true), &mut tpl.prototypes);
            }
            Some(tpl)
        }
        "check" => {
            let poly = [
                ShapeSamplePoint::new(0.12, 0.54),
                ShapeSamplePoint::new(0.38, 0.84),
                ShapeSamplePoint::new(0.88, 0.18),
            ];
            push_proto(&poly, &mut tpl.prototypes);
            Some(tpl)
        }
        "z_shape" => {
            let poly = [
                ShapeSamplePoint::new(0.12, 0.16),
                ShapeSamplePoint::new(0.88, 0.16),
                ShapeSamplePoint::new(0.14, 0.84),
                ShapeSamplePoint::new(0.88, 0.84),
            ];
            push_proto(&poly, &mut tpl.prototypes);
            Some(tpl)
        }
        "alpha" => {
            push_proto(&build_alpha_points(false), &mut tpl.prototypes);
            push_proto(&build_alpha_points(true), &mut tpl.prototypes);
            Some(tpl)
        }
        _ => {
            let custom = custom_shapes
                .iter()
                .find(|c| c.id.eq_ignore_ascii_case(&shape_id))?;
            tpl.is_custom = true;
            push_proto(&custom.points, &mut tpl.prototypes);
            if tpl.prototypes.is_empty() {
                None
            } else {
                Some(tpl)
            }
        }
    }
}

/// 热路径零堆分配：栈上重采样原始轨迹为 32 点并零均值单位 RMS 归一化。
fn extract_user_norm_32(
    raw_points: &[TrackPoint],
) -> Option<([ShapeSamplePoint; GESTURE_SHAPE_SAMPLE_COUNT], f64)> {
    if raw_points.len() < 4 {
        return None;
    }
    let mut total_len = 0.0;
    let (mut min_x, mut max_x) = (raw_points[0].x, raw_points[0].x);
    let (mut min_y, mut max_y) = (raw_points[0].y, raw_points[0].y);
    for w in raw_points.windows(2) {
        total_len += ((w[1].x - w[0].x) as f64).hypot((w[1].y - w[0].y) as f64);
        min_x = min_x.min(w[1].x);
        max_x = max_x.max(w[1].x);
        min_y = min_y.min(w[1].y);
        max_y = max_y.max(w[1].y);
    }
    if !total_len.is_finite() || total_len < 1e-4 {
        return None;
    }
    let chord = ((raw_points.last().unwrap().x - raw_points[0].x) as f64)
        .hypot((raw_points.last().unwrap().y - raw_points[0].y) as f64);
    let diag = ((max_x - min_x) as f64).hypot((max_y - min_y) as f64);
    let closure_ratio = if diag > 1e-4 { chord / diag } else { 1.0 };

    let step = total_len / (GESTURE_SHAPE_SAMPLE_COUNT - 1) as f64;
    let mut resampled = [ShapeSamplePoint::default(); GESTURE_SHAPE_SAMPLE_COUNT];
    resampled[0] = ShapeSamplePoint::new(raw_points[0].x as f64, raw_points[0].y as f64);
    let mut out_idx = 1usize;
    let mut accum = 0.0;
    let mut prev = resampled[0];

    for &pt in &raw_points[1..] {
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
            resampled[out_idx] = interp;
            out_idx += 1;
            prev = interp;
            seg_len = shape_dist(prev, curr);
            accum = 0.0;
        }
        accum += seg_len;
        prev = curr;
    }
    let last = *raw_points.last().unwrap();
    while out_idx < GESTURE_SHAPE_SAMPLE_COUNT {
        resampled[out_idx] = ShapeSamplePoint::new(last.x as f64, last.y as f64);
        out_idx += 1;
    }

    let norm = normalize_32_to_zero_mean_unit_rms(&resampled)?;
    Some((norm, closure_ratio))
}

/// 在预编译命名形状模板集合中执行热路径零堆分配匹配。
pub fn match_best_named_shape_template(
    raw_points: &[TrackPoint],
    templates: &[CompiledNamedShapeTemplate],
    threshold_percent: i32,
    min_segment_distance: i32,
    dpi_scale: f64,
) -> Option<NamedShapeMatchResult> {
    let eff_threshold = if threshold_percent <= 0 {
        DEFAULT_NAMED_SHAPE_MATCH_THRESHOLD
    } else {
        threshold_percent.clamp(50, 100)
    };
    if eff_threshold >= 100 || templates.is_empty() {
        return None;
    }

    let (user_norm, closure_ratio) = extract_user_norm_32(raw_points)?;
    let box_metrics = analyze_scale_invariant_box(raw_points, min_segment_distance, dpi_scale);

    let mut best_code: Option<&str> = None;
    let mut best_id: Option<&str> = None;
    let mut best_score = 0.0f64;

    for tpl in templates {
        if tpl.is_closed_loop && closure_ratio > 0.55 && !box_metrics.is_valid_box {
            continue;
        }
        let mut tpl_best = 0.0f64;
        for proto in &tpl.prototypes {
            tpl_best = tpl_best.max(score_normalized_shape(&user_norm, proto));
        }
        if tpl.shape_id == "square" && box_metrics.is_valid_box {
            for uproto in &tpl.unit_box_prototypes {
                tpl_best = tpl_best.max(score_normalized_shape(&box_metrics.unit_norm, uproto));
            }
        }
        if tpl_best > best_score {
            best_score = tpl_best;
            best_code = Some(tpl.code.as_str());
            best_id = Some(tpl.shape_id.as_str());
        }
    }

    let pct = best_score.round() as i32;
    if pct >= eff_threshold {
        Some(NamedShapeMatchResult {
            code: best_code?.to_string(),
            shape_id: best_id?.to_string(),
            similarity_percent: pct.clamp(0, 100),
        })
    } else {
        None
    }
}

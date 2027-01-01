// ─────────────────────────────────────────────────────────────────────────────
// gesture_studio.rs — 世界级鼠标手势 GPU 矢量可视化与丝滑微动效引擎
//
// 核心美学与工程准则：
//   1. 全链路 `LineCap::Round` + `LineJoin::Round` 抗锯齿圆帽矢量路径，彻底杜绝尖刺与平头折线；
//   2. 180° 折返手势（如 R-L 全选、L-R 撤销、U-D-U 强制刷新、D-U-D 任务管理器）自动展开为
//      C1 连续平滑 U 型 / S 型发卡弯道，90°/135° 转角自动叠加二次贝塞尔圆角过渡；
//   3. 静态即清晰（起点同心锚点 + 柔和底轨 + 圆润主轨 + 终点方向箭头），列表默认静谧克制、
//      悬停单行即刻唤醒 4 段丝滑 GPU 彗星流光动效（起势 -> 缓动生长 -> 终点柔光 -> 丝滑淡出，零硬跳）；
//   4. 滚轮/单击手势采用真贝塞尔光滑胶囊鼠标轮廓（精确裁剪按键高亮区）+ 瀑布流交错雪弗龙动效；
//   5. 屏幕四边缘手势在微缩画布内侧呈现精致圆润发光感应条，移除画布外冗余堆叠大胶囊，保持全表等高对齐；
//   6. 禁用态规则自动降低色彩饱和度为静谧中性灰蓝，主次秩序一目了然。
// ─────────────────────────────────────────────────────────────────────────────

use std::cell::Cell;
use std::rc::Rc;
use std::time::Duration;

use gpui_kit::component::animation::ease_out_cubic;
use gpui_kit::{
    canvas, div, hsla, point, px, rgb, Animation, AnimationExt as _, Bounds, Div, ElementId, Hsla,
    IntoElement, LineCap, LineJoin, ParentElement as _, PathBuilder, PathStyle, Pixels,
    StrokeOptions, Styled as _, Window,
};

use crate::theme_bridge::{hex_alpha, GpuiPalette};
use crate::ui_primitives::R_CONTROL;

#[path = "gesture_studio/glyphs.rs"]
mod glyphs;
use glyphs::{
    classify_stroke_stage_layout, paint_chevron_pair, paint_mini_dot_connector,
    paint_mini_plus_connector, paint_mouse_button_tap_ripple, paint_sleek_mouse_glyph,
    paint_stroke_in_rect, paint_suffix_mouse_action, StrokeStageLayout,
};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GestureEdge {
    None,
    Top,
    Bottom,
    Left,
    Right,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GestureTriggerBtn {
    Right,
    Left,
    Middle,
    X1,
    X2,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RockerVisualKind {
    /// 按住右键点左键 (`RButton+LClick`)
    RightLeft,
    /// 按住左键点右键 (`LButton+RClick`)
    LeftRight,
    /// 按住右键点中键 (`RButton+MClick`)
    RightMiddle,
    /// 按住左键点中键 (`LButton+MClick`)
    LeftMiddle,
}

#[derive(Debug, Clone, PartialEq)]
pub enum GestureVisualKind {
    Stroke(Vec<(f32, f32)>),
    Wheel { up: bool },
    Click,
    /// 桌面/任务栏空白处左键双击 (`LDBL`)
    DoubleClick,
    /// 双键摇杆手势：向右摇杆 (`RButton+LClick`) / 向左摇杆 (`LButton+RClick`) / 右中摇杆 (`RButton+MClick`) / 左中摇杆 (`LButton+MClick`)
    Rocker(RockerVisualKind),
    Empty,
}

/// 交互式手势试画沙盒的识别命中结果
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GestureSandboxResult {
    pub code: String,
    pub matched: bool,
    pub action_name: String,
    pub action_detail: String,
    pub profile_name: String,
    pub backend_verified: bool,
}

/// 外观页交互式手势试画沙盒运行态（轻量纯内存态，仅在当前视图中存活）
#[derive(Debug, Clone)]
pub struct GestureSandboxState {
    pub drawing: bool,
    pub points: Vec<(f32, f32)>,
    pub live_code: String,
    pub result: Option<GestureSandboxResult>,
    pub profile_name: String,
    pub dark_bg: bool,
    pub canvas_origin: Rc<Cell<(f32, f32)>>,
}

impl Default for GestureSandboxState {
    fn default() -> Self {
        Self {
            drawing: false,
            points: Vec::new(),
            live_code: String::new(),
            result: None,
            profile_name: "default".to_string(),
            dark_bg: false,
            canvas_origin: Rc::new(Cell::new((0.0, 0.0))),
        }
    }
}

/// 交互式试画沙盒画笔样式（1:1 跟随用户当前轨迹配置）
#[derive(Debug, Clone, Copy)]
pub struct SandboxTrailStyle {
    pub show_trail: bool,
    pub stroke_color: Hsla,
    pub outline_color: Hsla,
    pub glow_color: Hsla,
    pub stroke_width: f32,
    pub outline_width: f32,
    pub dark_bg: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GestureSuffixKind {
    LeftClick,
    MiddleClick,
    RightClick,
    WheelUp,
    WheelDown,
    X1Click,
    X2Click,
}

#[cfg(test)]
impl GestureSuffixKind {
    pub const fn short_badge(self) -> &'static str {
        match self {
            Self::LeftClick => "+L",
            Self::MiddleClick => "+M",
            Self::RightClick => "+R",
            Self::WheelUp => "+W↑",
            Self::WheelDown => "+W↓",
            Self::X1Click => "+X1",
            Self::X2Click => "+X2",
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct GestureVisualSpec {
    pub edge: GestureEdge,
    pub trigger_button: GestureTriggerBtn,
    pub modifiers: Vec<&'static str>,
    pub kind: GestureVisualKind,
    pub suffix: Option<GestureSuffixKind>,
}

/// 预览画布渲染选项（单一配置结构体，避免调用端长布尔参数列表）
#[derive(Debug, Clone, Copy)]
pub struct GesturePreviewOptions {
    pub width: f32,
    pub height: f32,
    pub animate: bool,
    pub dimmed: bool,
    pub highlighted: bool,
    pub show_studio_grid: bool,
}

fn dir_vector(token: &str) -> Option<(f32, f32)> {
    match token {
        "R" => Some((1.0, 0.0)),
        "L" => Some((-1.0, 0.0)),
        "U" => Some((0.0, -1.0)),
        "D" => Some((0.0, 1.0)),
        "UR" | "RU" => Some((0.70710677, -0.70710677)),
        "UL" | "LU" => Some((-0.70710677, -0.70710677)),
        "DR" | "RD" => Some((0.70710677, 0.70710677)),
        "DL" | "LD" => Some((-0.70710677, 0.70710677)),
        _ => None,
    }
}

/// 将方向向量序列构造成带「180° 发卡 U 型弯分离」与「90°/135° 圆角过渡」的平滑轨迹点集
pub fn build_refined_stroke_points(dirs: &[(f32, f32)]) -> Vec<(f32, f32)> {
    if dirs.is_empty() {
        return Vec::new();
    }

    // 1. 先构造核心节点，遇到 180° 反向折返时插入平滑半圆 U 型弯（彻底解决 R-L / L-R / U-D-U / D-U-D 重叠成单线）
    let mut path: Vec<(f32, f32)> = vec![(0.0, 0.0)];
    let mut cx = 0.0f32;
    let mut cy = 0.0f32;
    let arm_len = 1.0f32;
    let hairpin_r = 0.21f32;

    // 标记哪些点是纯尖角交点（后续需要做二次贝塞尔圆角），发卡圆弧采样点本身已光滑
    let mut sharp_corners: Vec<bool> = vec![false];

    for (idx, &(dx, dy)) in dirs.iter().enumerate() {
        if idx > 0 {
            let (px_d, py_d) = dirs[idx - 1];
            let dot = px_d * dx + py_d * dy;
            if dot < -0.85 {
                // 180° 折返：选择统一自然展开侧（水平折返向下展开，竖直/斜向折返向右展开）
                let (nx, ny) = if px_d.abs() >= py_d.abs() {
                    (0.0f32, 1.0f32)
                } else {
                    (1.0f32, 0.0f32)
                };
                // 构造与前后方向 C1 切线连续的半圆发卡弯（中心位于 (cx + nx*r, cy + ny*r)）
                let center_x = cx + nx * hairpin_r;
                let center_y = cy + ny * hairpin_r;
                const ARC_STEPS: usize = 10;
                for s in 1..=ARC_STEPS {
                    let a = (s as f32 / ARC_STEPS as f32) * std::f32::consts::PI;
                    let sx = center_x + px_d * (hairpin_r * a.sin()) - nx * (hairpin_r * a.cos());
                    let sy = center_y + py_d * (hairpin_r * a.sin()) - ny * (hairpin_r * a.cos());
                    path.push((sx, sy));
                    sharp_corners.push(false);
                }
                cx += nx * (hairpin_r * 2.0);
                cy += ny * (hairpin_r * 2.0);
            } else if dot < 0.95 {
                // 常规转折角：标记上一顶点用于圆角柔化
                if let Some(last_flag) = sharp_corners.last_mut() {
                    *last_flag = true;
                }
            }
        }

        // 若本段末端即将进入发卡弯或刚离开发卡弯，微缩直臂 8% 让 U 型整体更紧凑舒展
        let next_is_hairpin = dirs
            .get(idx + 1)
            .is_some_and(|&(nx, ny)| dx * nx + dy * ny < -0.85);
        let seg_len = if next_is_hairpin { arm_len * 0.88 } else { arm_len };
        cx += dx * seg_len;
        cy += dy * seg_len;
        path.push((cx, cy));
        sharp_corners.push(false);
    }

    // 2. 对所有 90°/135° 常规转折角施加平滑二次贝塞尔圆角过渡
    if path.len() < 3 {
        return path;
    }
    let mut smooth: Vec<(f32, f32)> = Vec::with_capacity(path.len() * 2);
    smooth.push(path[0]);
    for i in 1..path.len() - 1 {
        if !sharp_corners[i] {
            smooth.push(path[i]);
            continue;
        }
        let prev = path[i - 1];
        let curr = path[i];
        let next = path[i + 1];
        let v1 = (curr.0 - prev.0, curr.1 - prev.1);
        let v2 = (next.0 - curr.0, next.1 - curr.1);
        let l1 = (v1.0 * v1.0 + v1.1 * v1.1).sqrt();
        let l2 = (v2.0 * v2.0 + v2.1 * v2.1).sqrt();
        let fillet = (l1.min(l2) * 0.24).clamp(0.04, 0.28);
        if l1 <= 1e-4 || l2 <= 1e-4 {
            smooth.push(curr);
            continue;
        }
        let p_in = (curr.0 - v1.0 / l1 * fillet, curr.1 - v1.1 / l1 * fillet);
        let p_out = (curr.0 + v2.0 / l2 * fillet, curr.1 + v2.1 / l2 * fillet);
        const FILLET_STEPS: usize = 6;
        for s in 0..=FILLET_STEPS {
            let t = s as f32 / FILLET_STEPS as f32;
            let omt = 1.0 - t;
            let qx = omt * omt * p_in.0 + 2.0 * omt * t * curr.0 + t * t * p_out.0;
            let qy = omt * omt * p_in.1 + 2.0 * omt * t * curr.1 + t * t * p_out.1;
            smooth.push((qx, qy));
        }
    }
    smooth.push(*path.last().unwrap());
    smooth
}

fn parse_suffix_kind(token_upper: &str) -> Option<GestureSuffixKind> {
    match token_upper {
        "LCLICK" => Some(GestureSuffixKind::LeftClick),
        "MCLICK" => Some(GestureSuffixKind::MiddleClick),
        "RCLICK" => Some(GestureSuffixKind::RightClick),
        "WHEELUP" => Some(GestureSuffixKind::WheelUp),
        "WHEELDOWN" => Some(GestureSuffixKind::WheelDown),
        "X1CLICK" => Some(GestureSuffixKind::X1Click),
        "X2CLICK" => Some(GestureSuffixKind::X2Click),
        _ => None,
    }
}

fn is_valid_stroke_track(token_upper: &str) -> bool {
    if token_upper.is_empty() {
        return false;
    }
    let mut count = 0usize;
    for seg in token_upper.split('-') {
        if dir_vector(seg).is_none() {
            return false;
        }
        count += 1;
    }
    count > 0
}

/// 严格对齐 C++ GestureEngine 与 GestureInputPolicy 规则编码解析（支持轨迹末端修饰后缀）
pub fn parse_gesture_visual_spec(raw_code: &str) -> GestureVisualSpec {
    let trimmed = raw_code.trim();
    let mut edge = GestureEdge::None;
    let mut trigger_button = GestureTriggerBtn::Right;
    let mut modifiers: Vec<&'static str> = Vec::new();

    if trimmed.is_empty() {
        return GestureVisualSpec {
            edge,
            trigger_button,
            modifiers,
            kind: GestureVisualKind::Empty,
            suffix: None,
        };
    }

    let mut rest_parts: Vec<&str> = Vec::new();
    let mut in_body = false;
    for part in trimmed.split('+').map(str::trim).filter(|s| !s.is_empty()) {
        if !in_body {
            match part.to_ascii_lowercase().as_str() {
                "topedge" | "top" => {
                    edge = GestureEdge::Top;
                    continue;
                }
                "bottomedge" | "bottom" => {
                    edge = GestureEdge::Bottom;
                    continue;
                }
                "leftedge" => {
                    edge = GestureEdge::Left;
                    continue;
                }
                "rightedge" => {
                    edge = GestureEdge::Right;
                    continue;
                }
                "right" | "rbtn" | "rbutton" => {
                    trigger_button = GestureTriggerBtn::Right;
                    continue;
                }
                "left" | "lbtn" | "lbutton" => {
                    trigger_button = GestureTriggerBtn::Left;
                    continue;
                }
                "middle" | "mbtn" => {
                    trigger_button = GestureTriggerBtn::Middle;
                    continue;
                }
                "x1" | "xbutton1" | "side1" => {
                    trigger_button = GestureTriggerBtn::X1;
                    continue;
                }
                "x2" | "xbutton2" | "side2" => {
                    trigger_button = GestureTriggerBtn::X2;
                    continue;
                }
                "ctrl" | "control" => {
                    if !modifiers.contains(&"Ctrl") {
                        modifiers.push("Ctrl");
                    }
                    continue;
                }
                "alt" => {
                    if !modifiers.contains(&"Alt") {
                        modifiers.push("Alt");
                    }
                    continue;
                }
                "shift" => {
                    if !modifiers.contains(&"Shift") {
                        modifiers.push("Shift");
                    }
                    continue;
                }
                _ => {
                    in_body = true;
                }
            }
        }
        rest_parts.push(part);
    }

    let mut suffix: Option<GestureSuffixKind> = None;
    let bare_upper = if rest_parts.len() >= 2 {
        let track_cand = rest_parts[rest_parts.len() - 2].to_ascii_uppercase();
        let tail_cand = rest_parts[rest_parts.len() - 1].to_ascii_uppercase();
        if is_valid_stroke_track(&track_cand) {
            if let Some(suf) = parse_suffix_kind(&tail_cand) {
                suffix = Some(suf);
                track_cand
            } else {
                tail_cand
            }
        } else {
            tail_cand
        }
    } else {
        rest_parts
            .last()
            .map(|s| s.to_ascii_uppercase())
            .unwrap_or_default()
    };

    let kind = match bare_upper.as_str() {
        "" => GestureVisualKind::Empty,
        "WHEELUP" => GestureVisualKind::Wheel { up: true },
        "WHEELDOWN" => GestureVisualKind::Wheel { up: false },
        "CLICK" => GestureVisualKind::Click,
        "LDBL" => {
            trigger_button = GestureTriggerBtn::Left;
            GestureVisualKind::DoubleClick
        }
        "LCLICK" => GestureVisualKind::Rocker(RockerVisualKind::RightLeft),
        "RCLICK" => GestureVisualKind::Rocker(RockerVisualKind::LeftRight),
        "MCLICK" => GestureVisualKind::Rocker(if trigger_button == GestureTriggerBtn::Left {
            RockerVisualKind::LeftMiddle
        } else {
            RockerVisualKind::RightMiddle
        }),
        _ => {
            let mut dirs: Vec<(f32, f32)> = Vec::new();
            for seg in bare_upper.split('-').filter(|s| !s.is_empty()) {
                if let Some(v) = dir_vector(seg) {
                    dirs.push(v);
                }
            }
            let pts = build_refined_stroke_points(&dirs);
            if pts.len() >= 2 {
                GestureVisualKind::Stroke(pts)
            } else {
                GestureVisualKind::Empty
            }
        }
    };

    if !matches!(kind, GestureVisualKind::Stroke(_)) {
        suffix = None;
    }

    GestureVisualSpec {
        edge,
        trigger_button,
        modifiers,
        kind,
        suffix,
    }
}

/// 将归一化点序列等比缩放并居中到 `(width, height)` 的安全绘制框内（支持非对称边缘安全内边距）
pub fn fit_polyline_to_box_insets(
    pts: &[(f32, f32)],
    width: f32,
    height: f32,
    pad_left: f32,
    pad_right: f32,
    pad_top: f32,
    pad_bottom: f32,
) -> Vec<(f32, f32)> {
    if pts.len() < 2 {
        return Vec::new();
    }
    let mut min_x = f32::INFINITY;
    let mut max_x = f32::NEG_INFINITY;
    let mut min_y = f32::INFINITY;
    let mut max_y = f32::NEG_INFINITY;
    for &(x, y) in pts {
        min_x = min_x.min(x);
        max_x = max_x.max(x);
        min_y = min_y.min(y);
        max_y = max_y.max(y);
    }
    let raw_w = (max_x - min_x).max(0.001);
    let raw_h = (max_y - min_y).max(0.001);
    let avail_w = (width - pad_left - pad_right).max(8.0);
    let avail_h = (height - pad_top - pad_bottom).max(8.0);
    let scale = (avail_w / raw_w).min(avail_h / raw_h);
    let off_x = pad_left + (avail_w - raw_w * scale) * 0.5 - min_x * scale;
    let off_y = pad_top + (avail_h - raw_h * scale) * 0.5 - min_y * scale;
    pts.iter()
        .map(|&(x, y)| (x * scale + off_x, y * scale + off_y))
        .collect()
}

/// 对称内边距便捷封装（供单测复用）
#[cfg(test)]
pub fn fit_polyline_to_box(
    pts: &[(f32, f32)],
    width: f32,
    height: f32,
    pad_x: f32,
    pad_y: f32,
) -> Vec<(f32, f32)> {
    fit_polyline_to_box_insets(pts, width, height, pad_x, pad_x, pad_y, pad_y)
}

/// 按弧长进度 `progress ∈ [0, 1]` 截取折线前缀，并返回 `(截取点集, 前沿坐标, 前沿切线单位向量)`
#[allow(clippy::type_complexity)]
pub fn sample_polyline_progress_with_tangent(
    pts: &[(f32, f32)],
    progress: f32,
) -> (Vec<(f32, f32)>, (f32, f32), (f32, f32)) {
    if pts.is_empty() {
        return (Vec::new(), (0.0, 0.0), (1.0, 0.0));
    }
    if pts.len() == 1 {
        return (pts.to_vec(), pts[0], (1.0, 0.0));
    }
    let p = progress.clamp(0.0, 1.0);
    let mut seg_lens = Vec::with_capacity(pts.len() - 1);
    let mut total_len = 0.0f32;
    for i in 0..pts.len() - 1 {
        let dx = pts[i + 1].0 - pts[i].0;
        let dy = pts[i + 1].1 - pts[i].1;
        let l = (dx * dx + dy * dy).sqrt();
        seg_lens.push(l);
        total_len += l;
    }
    if total_len <= 1e-4 {
        return (pts.to_vec(), *pts.last().unwrap(), (1.0, 0.0));
    }

    let target = total_len * p;
    let mut acc = 0.0f32;
    let mut out = vec![pts[0]];
    for (i, &l) in seg_lens.iter().enumerate() {
        let dx = pts[i + 1].0 - pts[i].0;
        let dy = pts[i + 1].1 - pts[i].1;
        let tangent = if l > 1e-4 {
            (dx / l, dy / l)
        } else {
            (1.0, 0.0)
        };
        if acc + l >= target || i + 1 == seg_lens.len() {
            let local_t = if l > 1e-4 {
                ((target - acc) / l).clamp(0.0, 1.0)
            } else {
                1.0
            };
            let tip = (pts[i].0 + dx * local_t, pts[i].1 + dy * local_t);
            out.push(tip);
            return (out, tip, tangent);
        }
        acc += l;
        out.push(pts[i + 1]);
    }
    let n = pts.len();
    let dx = pts[n - 1].0 - pts[n - 2].0;
    let dy = pts[n - 1].1 - pts[n - 2].1;
    let l = (dx * dx + dy * dy).sqrt().max(1e-4);
    (out, pts[n - 1], (dx / l, dy / l))
}

#[cfg(test)]
pub fn sample_polyline_progress(pts: &[(f32, f32)], progress: f32) -> (Vec<(f32, f32)>, (f32, f32)) {
    let (out, tip, _) = sample_polyline_progress_with_tangent(pts, progress);
    (out, tip)
}

fn ease_in_out_cubic(t: f32) -> f32 {
    let x = t.clamp(0.0, 1.0);
    if x < 0.5 {
        4.0 * x * x * x
    } else {
        1.0 - (-2.0 * x + 2.0).powi(3) * 0.5
    }
}

fn with_alpha(mut c: Hsla, alpha: f32) -> Hsla {
    c.a = alpha.clamp(0.0, 1.0);
    c
}

/// 构造原生圆帽圆角 PathBuilder（杜绝 GPUI 默认 Butt/Miter 导致的平头毛刺）
fn stroke_round(width: f32) -> PathBuilder {
    PathBuilder::fill().with_style(PathStyle::Stroke(StrokeOptions {
        line_width: width,
        line_cap: LineCap::Round,
        line_join: LineJoin::Round,
        miter_limit: 4.0,
    }))
}

fn paint_polyline_round(
    window: &mut Window,
    x0: f32,
    y0: f32,
    pts: &[(f32, f32)],
    width: f32,
    color: Hsla,
) {
    if pts.len() < 2 || color.a <= 0.004 {
        return;
    }
    let mut pb = stroke_round(width);
    for (i, &(px_v, py_v)) in pts.iter().enumerate() {
        let pt = point(px(x0 + px_v), px(y0 + py_v));
        if i == 0 {
            pb.move_to(pt);
        } else {
            pb.line_to(pt);
        }
    }
    if let Ok(path) = pb.build() {
        window.paint_path(path, color);
    }
}

fn paint_circle_fill(window: &mut Window, cx: f32, cy: f32, r: f32, color: Hsla) {
    if r <= 0.2 || color.a <= 0.004 {
        return;
    }
    // 4 段三次贝塞尔精确拟合圆（k = 0.5522848），比多边形更圆润丝滑
    let k = r * 0.5522848;
    let mut pb = PathBuilder::fill();
    pb.move_to(point(px(cx), px(cy - r)));
    pb.cubic_bezier_to(
        point(px(cx + r), px(cy)),
        point(px(cx + k), px(cy - r)),
        point(px(cx + r), px(cy - k)),
    );
    pb.cubic_bezier_to(
        point(px(cx), px(cy + r)),
        point(px(cx + r), px(cy + k)),
        point(px(cx + k), px(cy + r)),
    );
    pb.cubic_bezier_to(
        point(px(cx - r), px(cy)),
        point(px(cx - k), px(cy + r)),
        point(px(cx - r), px(cy + k)),
    );
    pb.cubic_bezier_to(
        point(px(cx), px(cy - r)),
        point(px(cx - r), px(cy - k)),
        point(px(cx - k), px(cy - r)),
    );
    pb.close();
    if let Ok(path) = pb.build() {
        window.paint_path(path, color);
    }
}

fn paint_ring_smooth(window: &mut Window, cx: f32, cy: f32, r: f32, stroke_w: f32, color: Hsla) {
    if r <= 0.2 || color.a <= 0.004 {
        return;
    }
    let k = r * 0.5522848;
    let mut pb = stroke_round(stroke_w);
    pb.move_to(point(px(cx), px(cy - r)));
    pb.cubic_bezier_to(
        point(px(cx + r), px(cy)),
        point(px(cx + k), px(cy - r)),
        point(px(cx + r), px(cy - k)),
    );
    pb.cubic_bezier_to(
        point(px(cx), px(cy + r)),
        point(px(cx + r), px(cy + k)),
        point(px(cx + k), px(cy + r)),
    );
    pb.cubic_bezier_to(
        point(px(cx - r), px(cy)),
        point(px(cx - k), px(cy + r)),
        point(px(cx - r), px(cy + k)),
    );
    pb.cubic_bezier_to(
        point(px(cx), px(cy - r)),
        point(px(cx - r), px(cy - k)),
        point(px(cx - k), px(cy - r)),
    );
    if let Ok(path) = pb.build() {
        window.paint_path(path, color);
    }
}

/// 绘制精致的圆润方向箭头（V 形雪弗龙，精确贴合终点切线方向）
fn paint_directional_arrowhead(
    window: &mut Window,
    tip_x: f32,
    tip_y: f32,
    dir: (f32, f32),
    arm_len: f32,
    stroke_w: f32,
    color: Hsla,
) {
    if color.a <= 0.004 {
        return;
    }
    let (dx, dy) = dir;
    // 翼角约 36°（cos 36° = 0.809, sin 36° = 0.588）
    let cos_a = 0.809017f32;
    let sin_a = 0.587785f32;
    // 向后旋转 ±36°
    let bx = -dx;
    let by = -dy;
    let left_x = tip_x + (bx * cos_a - by * sin_a) * arm_len;
    let left_y = tip_y + (bx * sin_a + by * cos_a) * arm_len;
    let right_x = tip_x + (bx * cos_a + by * sin_a) * arm_len;
    let right_y = tip_y + (-bx * sin_a + by * cos_a) * arm_len;

    let mut pb = stroke_round(stroke_w);
    pb.move_to(point(px(left_x), px(left_y)));
    pb.line_to(point(px(tip_x), px(tip_y)));
    pb.line_to(point(px(right_x), px(right_y)));
    if let Ok(path) = pb.build() {
        window.paint_path(path, color);
    }
}

/// 精致圆润的屏幕边缘发光感应条（内嵌在微缩画布边缘，带柔和外光晕，告别画布外丑陋大胶囊）
#[allow(clippy::too_many_arguments)]
fn paint_edge_sensor_bar(
    window: &mut Window,
    edge: GestureEdge,
    x0: f32,
    y0: f32,
    w: f32,
    h: f32,
    is_large: bool,
    primary: Hsla,
) {
    if edge == GestureEdge::None {
        return;
    }
    let inset = if is_large { 10.0 } else { 5.5 };
    let margin = if is_large { 4.2 } else { 2.8 };
    let core_w = if is_large { 3.2 } else { 2.4 };
    let glow_w = if is_large { 7.5 } else { 5.2 };

    let (p1, p2) = match edge {
        GestureEdge::None => return,
        GestureEdge::Top => (
            point(px(x0 + inset), px(y0 + margin)),
            point(px(x0 + w - inset), px(y0 + margin)),
        ),
        GestureEdge::Bottom => (
            point(px(x0 + inset), px(y0 + h - margin)),
            point(px(x0 + w - inset), px(y0 + h - margin)),
        ),
        GestureEdge::Left => (
            point(px(x0 + margin), px(y0 + inset)),
            point(px(x0 + margin), px(y0 + h - inset)),
        ),
        GestureEdge::Right => (
            point(px(x0 + w - margin), px(y0 + inset)),
            point(px(x0 + w - margin), px(y0 + h - inset)),
        ),
    };

    // 外层柔和光晕
    let mut glow = stroke_round(glow_w);
    glow.move_to(p1);
    glow.line_to(p2);
    if let Ok(path) = glow.build() {
        window.paint_path(path, with_alpha(primary, 0.20));
    }
    // 内层锐利圆帽感应条
    let mut core = stroke_round(core_w);
    core.move_to(p1);
    core.line_to(p2);
    if let Ok(path) = core.build() {
        window.paint_path(path, with_alpha(primary, 0.92));
    }
}

/// 编辑器大舞台底部的极微淡工作室点阵（对齐 Figma / Linear 设计感，极克制不喧宾夺主）
fn paint_studio_dot_grid(window: &mut Window, x0: f32, y0: f32, w: f32, h: f32, pal: GpuiPalette) {
    let dot_col = if pal.dark {
        hsla(0.0, 0.0, 1.0, 0.08)
    } else {
        hsla(220.0 / 360.0, 0.25, 0.45, 0.13)
    };
    let cols = 7usize;
    let rows = 4usize;
    for r in 0..rows {
        let fy = (r as f32 + 0.5) / rows as f32;
        for c in 0..cols {
            let fx = (c as f32 + 0.5) / cols as f32;
            paint_circle_fill(window, x0 + w * fx, y0 + h * fy, 1.05, dot_col);
        }
    }
}

/// 鼠标手势预览画布主色单一事实源：100% 实时跟随当前主题强调色（经 ICC 校色），禁用态柔化为低饱和石板灰蓝。
#[inline]
pub(super) fn resolve_gesture_preview_primary(dimmed: bool, pal: GpuiPalette) -> Hsla {
    if dimmed {
        if pal.dark {
            hsla(215.0 / 360.0, 0.14, 0.58, 0.72)
        } else {
            hsla(215.0 / 360.0, 0.16, 0.52, 0.76)
        }
    } else {
        pal.accent
    }
}

fn paint_gesture_canvas_frame(
    spec: GestureVisualSpec,
    delta: f32,
    animate: bool,
    opts: GesturePreviewOptions,
    pal: GpuiPalette,
) -> impl IntoElement {
    let is_large = opts.width >= 120.0;
    let primary = resolve_gesture_preview_primary(opts.dimmed, pal);
    let anchor_core_bg = if pal.dark {
        Hsla::from(rgb(0x161B26))
    } else {
        Hsla::from(rgb(0xFFFFFF))
    };

    canvas(
        |_bounds, _w, _cx| (),
        move |bounds: Bounds<Pixels>, _, window, _cx| {
            let x0 = f32::from(bounds.origin.x);
            let y0 = f32::from(bounds.origin.y);
            let w = f32::from(bounds.size.width).max(16.0);
            let h = f32::from(bounds.size.height).max(16.0);

            if opts.show_studio_grid {
                paint_studio_dot_grid(window, x0, y0, w, h, pal);
            }

            paint_edge_sensor_bar(window, spec.edge, x0, y0, w, h, is_large, primary);

            match &spec.kind {
                GestureVisualKind::Stroke(raw_pts) => {
                    let layout = classify_stroke_stage_layout(spec.trigger_button, spec.suffix);
                    let edge_l = if spec.edge == GestureEdge::Left { if is_large { 7.5 } else { 4.2 } } else { 0.0 };
                    let edge_r = if spec.edge == GestureEdge::Right { if is_large { 7.5 } else { 4.2 } } else { 0.0 };
                    let edge_t = if spec.edge == GestureEdge::Top { if is_large { 7.5 } else { 4.2 } } else { 0.0 };
                    let edge_b = if spec.edge == GestureEdge::Bottom { if is_large { 7.5 } else { 4.2 } } else { 0.0 };
                    let inner_x = x0 + edge_l;
                    let inner_y = y0 + edge_t;
                    let inner_w = (w - edge_l - edge_r).max(12.0);
                    let inner_h = (h - edge_t - edge_b).max(12.0);

                    let stroke_w = if is_large { 3.0 } else { 2.05 };
                    let arrow_arm = if is_large { 6.5 } else { 4.0 };
                    let anchor_r = if is_large { 4.0 } else { 2.55 };

                    match layout {
                        StrokeStageLayout::SingleStroke => {
                            let pad_x = if is_large { 28.0 } else { 15.0 };
                            let pad_y = if is_large { 20.0 } else { 8.5 };
                            let fade_out = if delta > 0.86 {
                                1.0 - ease_out_cubic((delta - 0.86) / 0.14)
                            } else {
                                1.0
                            };
                            let draw_t = if delta < 0.08 {
                                0.0
                            } else if delta < 0.64 {
                                ease_in_out_cubic((delta - 0.08) / 0.56)
                            } else {
                                1.0
                            };
                            let start_pulse = (delta < 0.26).then(|| (delta / 0.26).clamp(0.0, 1.0));
                            let bloom = (delta >= 0.64).then(|| ((delta - 0.64) / 0.22).clamp(0.0, 1.0));
                            paint_stroke_in_rect(
                                window,
                                raw_pts,
                                inner_x,
                                inner_y,
                                inner_w,
                                inner_h,
                                pad_x,
                                pad_x,
                                pad_y,
                                pad_y,
                                stroke_w,
                                arrow_arm,
                                anchor_r,
                                is_large,
                                animate,
                                draw_t,
                                start_pulse,
                                bloom,
                                fade_out,
                                primary,
                                anchor_core_bg,
                                pal,
                            );
                        }
                        StrokeStageLayout::LeadingTriggerAndStroke => {
                            // 左区物理鼠标高亮起手键（中键 / 侧键 X1/X2 / 左键）+ 右区完整轨迹
                            let mouse_scale = if is_large { 1.68 } else { 0.86 };
                            let mw = 14.8 * mouse_scale;
                            let mh = 22.8 * mouse_scale;
                            let left_w = inner_w * 0.36;
                            let shift_x = if matches!(spec.trigger_button, GestureTriggerBtn::X1 | GestureTriggerBtn::X2) {
                                1.4 * mouse_scale
                            } else {
                                0.0
                            };
                            let ox = inner_x + (left_w - mw) * 0.5 + (if is_large { 4.0 } else { 2.0 }) + shift_x;
                            let oy = inner_y + (inner_h - mh) * 0.5;
                            paint_sleek_mouse_glyph(
                                window,
                                ox,
                                oy,
                                mouse_scale,
                                spec.trigger_button,
                                GestureEdge::None,
                                false,
                                0.0,
                                primary,
                                pal,
                            );
                            if animate && delta < 0.28 {
                                let p = (delta / 0.28).clamp(0.0, 1.0);
                                paint_mouse_button_tap_ripple(
                                    window,
                                    ox,
                                    oy,
                                    mouse_scale,
                                    spec.trigger_button,
                                    true,
                                    p,
                                    0.78,
                                    primary,
                                    anchor_core_bg,
                                );
                            }
                            paint_mini_dot_connector(
                                window,
                                inner_x + left_w + (if is_large { 2.0 } else { 0.5 }),
                                inner_y + inner_h * 0.5,
                                if is_large { 1.55 } else { 1.0 },
                                pal,
                            );

                            let right_x = inner_x + left_w + (if is_large { 6.0 } else { 2.0 });
                            let right_w = (inner_w - left_w - (if is_large { 6.0 } else { 2.0 })).max(12.0);
                            let fade_out = if delta > 0.86 {
                                1.0 - ease_out_cubic((delta - 0.86) / 0.14)
                            } else {
                                1.0
                            };
                            let draw_t = if delta < 0.12 {
                                0.0
                            } else if delta < 0.68 {
                                ease_in_out_cubic((delta - 0.12) / 0.56)
                            } else {
                                1.0
                            };
                            let start_pulse = (0.08..0.34).contains(&delta).then(|| ((delta - 0.08) / 0.26).clamp(0.0, 1.0));
                            let bloom = (delta >= 0.68).then(|| ((delta - 0.68) / 0.20).clamp(0.0, 1.0));
                            paint_stroke_in_rect(
                                window,
                                raw_pts,
                                right_x,
                                inner_y,
                                right_w,
                                inner_h,
                                if is_large { 16.0 } else { 8.0 },
                                if is_large { 18.0 } else { 9.0 },
                                if is_large { 18.0 } else { 8.5 },
                                if is_large { 18.0 } else { 8.5 },
                                stroke_w,
                                arrow_arm * 0.96,
                                anchor_r * 0.94,
                                is_large,
                                animate,
                                draw_t,
                                start_pulse,
                                bloom,
                                fade_out,
                                primary,
                                anchor_core_bg,
                                pal,
                            );
                        }
                        StrokeStageLayout::StrokeAndSuffix => {
                            // 两段式时序纯矢量分镜：左区方向轨迹 + 中缝细 `+` + 右区物理鼠标动作（0 缩写 0 重叠）
                            let left_w = inner_w * 0.45;
                            let conn_x = inner_x + inner_w * 0.495;
                            let right_x = inner_x + inner_w * 0.53;
                            let right_w = (inner_w - inner_w * 0.53).max(14.0);

                            let fade_out = if delta > 0.90 {
                                1.0 - ease_out_cubic((delta - 0.90) / 0.10)
                            } else {
                                1.0
                            };
                            let draw_t = if delta < 0.06 {
                                0.0
                            } else if delta < 0.50 {
                                ease_in_out_cubic((delta - 0.06) / 0.44)
                            } else {
                                1.0
                            };
                            let start_pulse = (delta < 0.24).then(|| (delta / 0.24).clamp(0.0, 1.0));
                            let bloom = (0.50..0.68).contains(&delta).then(|| ((delta - 0.50) / 0.18).clamp(0.0, 1.0));
                            let suffix_phase = if (0.52..=0.92).contains(&delta) {
                                ((delta - 0.52) / 0.40).clamp(0.0, 1.0)
                            } else {
                                0.0
                            };

                            paint_stroke_in_rect(
                                window,
                                raw_pts,
                                inner_x,
                                inner_y,
                                left_w,
                                inner_h,
                                if is_large { 16.0 } else { 7.5 },
                                if is_large { 12.0 } else { 6.0 },
                                if is_large { 18.0 } else { 8.5 },
                                if is_large { 18.0 } else { 8.5 },
                                stroke_w * 0.96,
                                arrow_arm * 0.92,
                                anchor_r * 0.92,
                                is_large,
                                animate,
                                draw_t,
                                start_pulse,
                                bloom,
                                fade_out,
                                primary,
                                anchor_core_bg,
                                pal,
                            );
                            paint_mini_plus_connector(
                                window,
                                conn_x,
                                inner_y + inner_h * 0.5,
                                if is_large { 1.55 } else { 0.95 },
                                pal,
                            );
                            if let Some(suf) = spec.suffix {
                                let is_wheel_suf = matches!(
                                    suf,
                                    GestureSuffixKind::WheelUp | GestureSuffixKind::WheelDown
                                );
                                let m_scale = if is_large {
                                    if is_wheel_suf { 1.50 } else { 1.64 }
                                } else if is_wheel_suf {
                                    0.78
                                } else {
                                    0.86
                                };
                                paint_suffix_mouse_action(
                                    window,
                                    right_x,
                                    inner_y,
                                    right_w,
                                    inner_h,
                                    m_scale,
                                    suf,
                                    animate,
                                    suffix_phase,
                                    fade_out,
                                    primary,
                                    anchor_core_bg,
                                    pal,
                                );
                            }
                        }
                        StrokeStageLayout::LeadingTriggerStrokeAndSuffix => {
                            // 高阶三段纯矢量分镜：左起手物理鼠标 · 中方向轨迹 + 右末端物理鼠标动作
                            let left_w = inner_w * 0.28;
                            let mid_x = inner_x + inner_w * 0.30;
                            let mid_w = inner_w * 0.34;
                            let conn_x = inner_x + inner_w * 0.655;
                            let right_x = inner_x + inner_w * 0.69;
                            let right_w = (inner_w - inner_w * 0.69).max(14.0);

                            let lead_scale = if is_large { 1.32 } else { 0.72 };
                            let mw = 14.8 * lead_scale;
                            let mh = 22.8 * lead_scale;
                            let ox = inner_x + (left_w - mw) * 0.5 + (if is_large { 3.0 } else { 1.5 });
                            let oy = inner_y + (inner_h - mh) * 0.5;
                            paint_sleek_mouse_glyph(
                                window,
                                ox,
                                oy,
                                lead_scale,
                                spec.trigger_button,
                                GestureEdge::None,
                                false,
                                0.0,
                                primary,
                                pal,
                            );
                            paint_mini_dot_connector(
                                window,
                                inner_x + inner_w * 0.295,
                                inner_y + inner_h * 0.5,
                                if is_large { 1.35 } else { 0.85 },
                                pal,
                            );

                            let fade_out = if delta > 0.90 {
                                1.0 - ease_out_cubic((delta - 0.90) / 0.10)
                            } else {
                                1.0
                            };
                            let draw_t = if delta < 0.08 {
                                0.0
                            } else if delta < 0.52 {
                                ease_in_out_cubic((delta - 0.08) / 0.44)
                            } else {
                                1.0
                            };
                            let suffix_phase = if (0.54..=0.92).contains(&delta) {
                                ((delta - 0.54) / 0.38).clamp(0.0, 1.0)
                            } else {
                                0.0
                            };
                            paint_stroke_in_rect(
                                window,
                                raw_pts,
                                mid_x,
                                inner_y,
                                mid_w,
                                inner_h,
                                if is_large { 10.0 } else { 5.0 },
                                if is_large { 10.0 } else { 5.0 },
                                if is_large { 18.0 } else { 9.0 },
                                if is_large { 18.0 } else { 9.0 },
                                stroke_w * 0.88,
                                arrow_arm * 0.84,
                                anchor_r * 0.82,
                                is_large,
                                animate,
                                draw_t,
                                None,
                                None,
                                fade_out,
                                primary,
                                anchor_core_bg,
                                pal,
                            );
                            paint_mini_plus_connector(
                                window,
                                conn_x,
                                inner_y + inner_h * 0.5,
                                if is_large { 1.35 } else { 0.82 },
                                pal,
                            );
                            if let Some(suf) = spec.suffix {
                                let m_scale = if is_large { 1.28 } else { 0.70 };
                                paint_suffix_mouse_action(
                                    window,
                                    right_x,
                                    inner_y,
                                    right_w,
                                    inner_h,
                                    m_scale,
                                    suf,
                                    animate,
                                    suffix_phase,
                                    fade_out,
                                    primary,
                                    anchor_core_bg,
                                    pal,
                                );
                            }
                        }
                    }
                }
                GestureVisualKind::Wheel { up } => {
                    let scale = if is_large { 1.85 } else { 0.96 };
                    let mw = 14.8 * scale;
                    let mh = 22.8 * scale;
                    let shift_x = match spec.edge {
                        GestureEdge::Left => 2.2 * scale,
                        GestureEdge::Right => -2.2 * scale,
                        _ => 0.0,
                    };
                    let shift_y = match spec.edge {
                        GestureEdge::Top => 1.6 * scale,
                        GestureEdge::Bottom => -1.6 * scale,
                        _ => 0.0,
                    };
                    let ox = x0 + w * 0.34 - mw * 0.5 + shift_x;
                    let oy = y0 + (h - mh) * 0.5 + shift_y;
                    let dir_sign = if *up { -1.0f32 } else { 1.0f32 };
                    let wheel_slide = if animate {
                        (delta * std::f32::consts::TAU).sin() * 1.4 * scale * dir_sign
                    } else {
                        0.0
                    };
                    paint_sleek_mouse_glyph(
                        window,
                        ox,
                        oy,
                        scale,
                        spec.trigger_button,
                        spec.edge,
                        true,
                        wheel_slide,
                        primary,
                        pal,
                    );

                    // 右侧圆帽双雪弗龙（复用统一组件）
                    let ax = x0 + w * 0.68 + shift_x * 0.4;
                    let cy = y0 + h * 0.5 + shift_y;
                    paint_chevron_pair(
                        window,
                        ax,
                        cy,
                        *up,
                        scale,
                        animate,
                        delta,
                        1.0,
                        primary,
                    );
                }
                GestureVisualKind::Click => {
                    let scale = if is_large { 1.85 } else { 0.96 };
                    let mw = 14.8 * scale;
                    let mh = 22.8 * scale;
                    let shift_x = match spec.edge {
                        GestureEdge::Left => 2.2 * scale,
                        GestureEdge::Right => -2.2 * scale,
                        _ => 0.0,
                    };
                    let shift_y = match spec.edge {
                        GestureEdge::Top => 1.6 * scale,
                        GestureEdge::Bottom => -1.6 * scale,
                        _ => 0.0,
                    };
                    let ox = x0 + w * 0.34 - mw * 0.5 + shift_x;
                    let oy = y0 + (h - mh) * 0.5 + shift_y;
                    paint_sleek_mouse_glyph(
                        window,
                        ox,
                        oy,
                        scale,
                        spec.trigger_button,
                        spec.edge,
                        false,
                        0.0,
                        primary,
                        pal,
                    );

                    let cx_p = x0 + w * 0.68 + shift_x * 0.4;
                    let cy_p = y0 + h * 0.5 + shift_y;
                    if !animate {
                        paint_ring_smooth(window, cx_p, cy_p, 7.2 * scale, 1.3 * scale, with_alpha(primary, 0.28));
                        paint_ring_smooth(window, cx_p, cy_p, 4.4 * scale, 1.45 * scale, with_alpha(primary, 0.62));
                        paint_circle_fill(window, cx_p, cy_p, 2.2 * scale, primary);
                    } else {
                        for wave in 0..2 {
                            let p = (delta + wave as f32 * 0.5) % 1.0;
                            let r = (2.4 + ease_out_cubic(p) * 7.6) * scale;
                            let alpha = (p * std::f32::consts::PI).sin() * (1.0 - p * 0.55) * 0.85;
                            paint_ring_smooth(
                                window,
                                cx_p,
                                cy_p,
                                r,
                                (1.4 * scale).min(2.2),
                                with_alpha(primary, alpha),
                            );
                        }
                        paint_circle_fill(window, cx_p, cy_p, 2.3 * scale, primary);
                    }
                }
                GestureVisualKind::DoubleClick => {
                    let scale = if is_large { 1.85 } else { 0.96 };
                    let mw = 14.8 * scale;
                    let mh = 22.8 * scale;
                    let ox = x0 + w * 0.34 - mw * 0.5;
                    let oy = y0 + (h - mh) * 0.5;
                    paint_sleek_mouse_glyph(window, ox, oy, scale, GestureTriggerBtn::Left, GestureEdge::None, false, 0.0, primary, pal);
                    let cx_p = x0 + w * 0.68;
                    let cy_p = y0 + h * 0.5;
                    if !animate {
                        paint_ring_smooth(window, cx_p, cy_p, 8.2 * scale, 1.3 * scale, with_alpha(primary, 0.36));
                        paint_ring_smooth(window, cx_p, cy_p, 5.0 * scale, 1.55 * scale, with_alpha(primary, 0.78));
                        paint_circle_fill(window, cx_p, cy_p, 2.2 * scale, primary);
                    } else {
                        for wave in [0.0f32, 0.24f32] {
                            let p = (delta + wave) % 1.0;
                            let r = (2.4 + ease_out_cubic(p) * 7.8) * scale;
                            let alpha = (p * std::f32::consts::PI).sin() * (1.0 - p * 0.5) * 0.9;
                            paint_ring_smooth(window, cx_p, cy_p, r, (1.45 * scale).min(2.2), with_alpha(primary, alpha));
                        }
                        paint_circle_fill(window, cx_p, cy_p, 2.3 * scale, primary);
                    }
                }
                GestureVisualKind::Rocker(rk) => {
                    let scale = if is_large { 1.85 } else { 1.0 };
                    let mw = 14.8 * scale;
                    let mh = 22.8 * scale;
                    let ox = x0 + w * 0.34 - mw * 0.5;
                    let oy = y0 + (h - mh) * 0.5;
                    let hold_btn = match rk {
                        RockerVisualKind::RightLeft | RockerVisualKind::RightMiddle => {
                            GestureTriggerBtn::Right
                        }
                        RockerVisualKind::LeftRight | RockerVisualKind::LeftMiddle => {
                            GestureTriggerBtn::Left
                        }
                    };
                    paint_sleek_mouse_glyph(
                        window,
                        ox,
                        oy,
                        scale,
                        hold_btn,
                        spec.edge,
                        false,
                        0.0,
                        primary,
                        pal,
                    );

                    let hold_x = match rk {
                        RockerVisualKind::RightLeft | RockerVisualKind::RightMiddle => {
                            ox + mw * 0.75
                        }
                        RockerVisualKind::LeftRight | RockerVisualKind::LeftMiddle => {
                            ox + mw * 0.25
                        }
                    };

                    match rk {
                        RockerVisualKind::RightLeft | RockerVisualKind::LeftRight => {
                            let hold_right = matches!(rk, RockerVisualKind::RightLeft);
                            // 在被轻点的另一侧按键上方叠加精致点击锚点与脉冲涟漪环
                            let tap_x = if hold_right {
                                ox + mw * 0.25
                            } else {
                                ox + mw * 0.75
                            };
                            let tap_y = oy + mh * 0.26;
                            if !animate {
                                paint_ring_smooth(
                                    window,
                                    tap_x,
                                    tap_y,
                                    3.6 * scale,
                                    (1.25 * scale).clamp(1.1, 2.0),
                                    with_alpha(primary, 0.78),
                                );
                                paint_circle_fill(window, tap_x, tap_y, 1.55 * scale, primary);
                            } else {
                                let p = delta % 1.0;
                                let r = (1.8 + ease_out_cubic(p) * 4.8) * scale;
                                let a = (p * std::f32::consts::PI).sin() * 0.86;
                                paint_ring_smooth(
                                    window,
                                    tap_x,
                                    tap_y,
                                    r,
                                    (1.25 * scale).clamp(1.1, 2.0),
                                    with_alpha(primary, a),
                                );
                                paint_circle_fill(window, tap_x, tap_y, 1.75 * scale, primary);
                            }

                            // 右侧精致双向摇杆指向弧（清晰区分 R+L 与 L+R）
                            let ax = x0 + w * 0.73;
                            let ay = y0 + h * 0.5;
                            let dir_sign = if hold_right { -1.0f32 } else { 1.0f32 };
                            let span = 6.2 * scale;
                            let start_x = ax - dir_sign * span * 0.55;
                            let end_x = ax + dir_sign * span * 0.55;
                            let sw = (1.85 * scale).clamp(1.6, 2.6);
                            let mut arc_pb = stroke_round(sw);
                            arc_pb.move_to(point(px(start_x), px(ay + 2.2 * scale)));
                            arc_pb.line_to(point(px(ax), px(ay - 2.6 * scale)));
                            arc_pb.line_to(point(px(end_x), px(ay + 1.2 * scale)));
                            if let Ok(path) = arc_pb.build() {
                                window.paint_path(path, with_alpha(primary, 0.88));
                            }
                            paint_directional_arrowhead(
                                window,
                                end_x,
                                ay + 1.2 * scale,
                                (dir_sign * 0.82, 0.57),
                                3.6 * scale,
                                sw,
                                with_alpha(primary, 0.96),
                            );
                        }
                        RockerVisualKind::RightMiddle | RockerVisualKind::LeftMiddle => {
                            let hold_right = matches!(rk, RockerVisualKind::RightMiddle);
                            let side_sign = if hold_right { 1.0f32 } else { -1.0f32 };
                            // 在中键滚轮位置绘制高对比脉冲涟漪环与实心点
                            let tap_x = ox + mw * 0.5;
                            let tap_y = oy + mh * 0.25;
                            if !animate {
                                paint_ring_smooth(
                                    window,
                                    tap_x,
                                    tap_y,
                                    4.0 * scale,
                                    (1.35 * scale).clamp(1.15, 2.2),
                                    with_alpha(primary, 0.86),
                                );
                                paint_circle_fill(
                                    window,
                                    tap_x,
                                    tap_y,
                                    2.15 * scale,
                                    anchor_core_bg,
                                );
                                paint_circle_fill(window, tap_x, tap_y, 1.65 * scale, primary);
                            } else {
                                for wave in 0..2 {
                                    let p = (delta + wave as f32 * 0.5) % 1.0;
                                    let r = (2.1 + ease_out_cubic(p) * 5.0) * scale;
                                    let a = (p * std::f32::consts::PI).sin() * 0.90;
                                    paint_ring_smooth(
                                        window,
                                        tap_x,
                                        tap_y,
                                        r,
                                        (1.35 * scale).clamp(1.15, 2.2),
                                        with_alpha(primary, a),
                                    );
                                }
                                paint_circle_fill(
                                    window,
                                    tap_x,
                                    tap_y,
                                    2.25 * scale,
                                    anchor_core_bg,
                                );
                                paint_circle_fill(window, tap_x, tap_y, 1.75 * scale, primary);
                            }

                            // 右侧镜像绘制「按住右/左键指向中键滚轮」的矢量弧线箭头 + 中键锚点胶囊
                            let ax = x0 + w * 0.73;
                            let ay = y0 + h * 0.5;
                            let span = 6.2 * scale;
                            let start_x = ax + side_sign * span * 0.58;
                            let start_y = ay + 2.4 * scale;
                            let ctrl_x = ax + side_sign * span * 0.28;
                            let ctrl_y = ay - 3.6 * scale;
                            let end_x = ax - side_sign * span * 0.16;
                            let end_y = ay - 0.1 * scale;
                            let sw = (1.85 * scale).clamp(1.6, 2.6);

                            let mid_x = ax - side_sign * span * 0.44;
                            let mut mid_bar = stroke_round((2.4 * scale).clamp(2.0, 3.6));
                            mid_bar.move_to(point(px(mid_x), px(ay - 2.3 * scale)));
                            mid_bar.line_to(point(px(mid_x), px(ay + 2.3 * scale)));
                            if let Ok(path) = mid_bar.build() {
                                window.paint_path(path, with_alpha(primary, 0.36));
                            }
                            paint_circle_fill(
                                window,
                                mid_x,
                                ay,
                                1.25 * scale,
                                with_alpha(primary, 0.92),
                            );

                            let mut arc_pb = stroke_round(sw);
                            arc_pb.move_to(point(px(start_x), px(start_y)));
                            arc_pb.cubic_bezier_to(
                                point(px(end_x), px(end_y)),
                                point(px(start_x - side_sign * 0.6 * scale), px(ctrl_y)),
                                point(px(ctrl_x), px(ctrl_y)),
                            );
                            if let Ok(path) = arc_pb.build() {
                                window.paint_path(path, with_alpha(primary, 0.92));
                            }
                            paint_directional_arrowhead(
                                window,
                                end_x,
                                end_y,
                                (-side_sign * 0.82, 0.57),
                                3.5 * scale,
                                sw,
                                with_alpha(primary, 0.98),
                            );
                        }
                    }

                    // 按住侧小实心标点
                    paint_circle_fill(
                        window,
                        hold_x,
                        oy + mh * 0.26,
                        1.45 * scale,
                        with_alpha(primary, 0.92),
                    );
                }
                GestureVisualKind::Empty => {
                    let cx_p = x0 + w * 0.5;
                    let cy_p = y0 + h * 0.5;
                    let pulse = if animate {
                        (delta * std::f32::consts::TAU).sin() * 0.5 + 0.5
                    } else {
                        0.35
                    };
                    let outer_r = (14.0 + pulse * 6.0).min(h * 0.34);
                    paint_ring_smooth(
                        window,
                        cx_p,
                        cy_p,
                        outer_r,
                        1.4,
                        with_alpha(primary, if pal.dark { 0.32 } else { 0.24 } * (1.1 - pulse * 0.45)),
                    );
                    paint_circle_fill(window, cx_p, cy_p, 5.8, with_alpha(primary, 0.14));
                    paint_circle_fill(window, cx_p, cy_p, 3.0, primary);
                }
            }
        },
    )
    .size_full()
}

/// 渲染世界级微缩手势可视化画板（零画布外冗余胶囊，全列表严格等高对齐）
pub fn render_gesture_stroke_preview(
    id: impl Into<ElementId>,
    code: &str,
    opts: GesturePreviewOptions,
    pal: GpuiPalette,
) -> Div {
    let spec = parse_gesture_visual_spec(code);
    let is_large = opts.width >= 120.0;

    let well_bg = if opts.dimmed {
        if pal.dark {
            Hsla::from(rgb(0x141820))
        } else {
            Hsla::from(rgb(0xF6F6F7))
        }
    } else if opts.highlighted {
        if pal.dark {
            hex_alpha(pal.accent_hex, 0x1A)
        } else {
            hex_alpha(pal.accent_hex, 0x0C)
        }
    } else if pal.dark {
        Hsla::from(rgb(0x161922))
    } else {
        Hsla::from(rgb(0xFAFAFB))
    };

    let border_col = if opts.highlighted && !opts.dimmed {
        pal.accent_border
    } else if spec.edge != GestureEdge::None && !opts.dimmed {
        hex_alpha(pal.accent_hex, if pal.dark { 0x48 } else { 0x36 })
    } else {
        pal.border_hairline
    };

    let stage_box = div()
        .relative()
        .w(px(opts.width))
        .h(px(opts.height))
        .flex_shrink_0()
        .rounded(px(if is_large { 12.0 } else { R_CONTROL + 1.0 }))
        .bg(well_bg)
        .border_1()
        .border_color(border_col)
        .overflow_hidden();

    let inner_stage = if opts.animate {
        let anim_spec = spec;
        stage_box
            .with_animation(
                id,
                Animation::new(Duration::from_millis(1850)).repeat(),
                move |box_el, delta| {
                    box_el.child(paint_gesture_canvas_frame(
                        anim_spec.clone(),
                        delta,
                        true,
                        opts,
                        pal,
                    ))
                },
            )
            .into_any_element()
    } else {
        stage_box
            .child(paint_gesture_canvas_frame(
                spec, 0.0, false, opts, pal,
            ))
            .into_any_element()
    };

    div().flex_shrink_0().child(inner_stage)
}

/// 将屏幕位移向量量化为 8 方向手势编码之一（支持 45° 对角与正交 8 方向）
fn quantize_8dir(dx: f32, dy: f32) -> &'static str {
    let deg = dy.atan2(dx).to_degrees();
    if (-22.5..22.5).contains(&deg) {
        "R"
    } else if (22.5..67.5).contains(&deg) {
        "DR"
    } else if (67.5..112.5).contains(&deg) {
        "D"
    } else if (112.5..157.5).contains(&deg) {
        "DL"
    } else if !(-157.5..157.5).contains(&deg) {
        "L"
    } else if (-157.5..-112.5).contains(&deg) {
        "UL"
    } else if (-112.5..-67.5).contains(&deg) {
        "U"
    } else {
        "UR"
    }
}

/// 判断 `mid` 是否恰好是 `prev` 与 `next` 两个正交方向之间的对角过渡（如 D -> DR -> R）
fn is_corner_diagonal_bridge(prev: &str, mid: &str, next: &str) -> bool {
    matches!(
        (prev, mid, next),
        ("D", "DR", "R")
            | ("R", "DR", "D")
            | ("D", "DL", "L")
            | ("L", "DL", "D")
            | ("U", "UR", "R")
            | ("R", "UR", "U")
            | ("U", "UL", "L")
            | ("L", "UL", "U")
    )
}

/// 交互式沙盒自由手绘轨迹识别引擎：支持 8 方向与多段拐点（最多 8 段，自动滤除微抖动与圆角毛刺）
pub fn recognize_sandbox_stroke(points: &[(f32, f32)], min_segment_px: f32) -> String {
    if points.len() < 2 {
        return String::new();
    }
    let min_seg = min_segment_px.clamp(14.0, 48.0);

    // 1. 轻度空间去抖重采样（过滤 1~3px 鼠标微抖动）
    let mut clean: Vec<(f32, f32)> = Vec::with_capacity(points.len());
    clean.push(points[0]);
    for &(x, y) in &points[1..] {
        let last = *clean.last().unwrap();
        let dx = x - last.0;
        let dy = y - last.1;
        if dx * dx + dy * dy >= 16.0 {
            clean.push((x, y));
        }
    }
    if let Some(&last_raw) = points.last() {
        let last = *clean.last().unwrap();
        if (last_raw.0 - last.0).hypot(last_raw.1 - last.1) > 0.5 {
            clean.push(last_raw);
        }
    }
    if clean.len() < 2 {
        return String::new();
    }

    // 2. 总行程守卫（防止轻点被误识别）
    let mut total_len = 0.0f32;
    for w in clean.windows(2) {
        total_len += (w[1].0 - w[0].0).hypot(w[1].1 - w[0].1);
    }
    if total_len < min_seg {
        return String::new();
    }

    // 3. 沿路径切分为稳定方向步长（拐角明显转向时灵敏切段）
    let mut raw_runs: Vec<(&'static str, f32)> = Vec::new();
    let mut anchor = clean[0];
    let mut prev_dir_vec: Option<(f32, f32)> = None;
    for (idx, &(x, y)) in clean.iter().enumerate().skip(1) {
        let dx = x - anchor.0;
        let dy = y - anchor.1;
        let dist = dx.hypot(dy);
        let is_last = idx + 1 == clean.len();
        let sharp_turn = if dist >= min_seg * 0.65 {
            if let Some((px, py)) = prev_dir_vec {
                let ux = dx / dist.max(1e-4);
                let uy = dy / dist.max(1e-4);
                (px * ux + py * uy) < 0.78
            } else {
                false
            }
        } else {
            false
        };
        if dist >= min_seg || sharp_turn || (is_last && dist >= min_seg * 0.55) {
            let tok = quantize_8dir(dx, dy);
            raw_runs.push((tok, dist));
            prev_dir_vec = Some((dx / dist.max(1e-4), dy / dist.max(1e-4)));
            anchor = (x, y);
        }
    }
    if raw_runs.is_empty() {
        let first = clean[0];
        let last = *clean.last().unwrap();
        let dx = last.0 - first.0;
        let dy = last.1 - first.1;
        if dx.hypot(dy) >= min_seg * 0.75 {
            raw_runs.push((quantize_8dir(dx, dy), dx.hypot(dy)));
        } else {
            return String::new();
        }
    }

    // 4. 合并相邻同向段
    let merge_adjacent = |items: Vec<(&'static str, f32)>| -> Vec<(&'static str, f32)> {
        let mut merged: Vec<(&'static str, f32)> = Vec::new();
        for (tok, len) in items {
            if let Some(last) = merged.last_mut()
                && last.0 == tok {
                    last.1 += len;
                    continue;
                }
            merged.push((tok, len));
        }
        merged
    };

    let mut runs = merge_adjacent(raw_runs);

    // 5. 滤除拐角圆弧跨弦产生的短斜向毛刺段（例如 D -> 短 DR -> R 净化为 D-R，同时保留刻意拉长的真三段 D-DR-R）
    if runs.len() >= 3 {
        let bridge_cap = (min_seg * 1.65).max(36.0);
        let glitch_floor = (min_seg * 1.15).max(24.0);
        let mut filtered: Vec<(&'static str, f32)> = Vec::with_capacity(runs.len());
        for i in 0..runs.len() {
            let (tok, len) = runs[i];
            let is_interior = i > 0 && i + 1 < runs.len();
            if is_interior {
                let (prev_tok, prev_len) = runs[i - 1];
                let (next_tok, next_len) = runs[i + 1];
                let is_corner_bridge = is_corner_diagonal_bridge(prev_tok, tok, next_tok)
                    && len < bridge_cap
                    && len < (prev_len + next_len) * 0.34;
                let is_tiny_diag = tok.len() == 2
                    && len < glitch_floor
                    && prev_len >= len * 1.35
                    && next_len >= len * 1.35;
                if is_corner_bridge || is_tiny_diag {
                    continue;
                }
            }
            filtered.push((tok, len));
        }
        runs = merge_adjacent(filtered);
    }

    // 6. 滤除首尾极短起手/收尾抖动（仅当存在明确更长主段时）
    if runs.len() >= 2 {
        let max_len = runs.iter().map(|(_, l)| *l).fold(0.0f32, f32::max);
        let tail_floor = (min_seg * 0.72).min(max_len * 0.25);
        runs.retain(|(_, l)| *l >= tail_floor);
        runs = merge_adjacent(runs);
    }

    runs.into_iter()
        .take(8)
        .map(|(tok, _)| tok)
        .collect::<Vec<&'static str>>()
        .join("-")
}

/// 填充平滑圆角矩形（用于微缩桌面应用窗口轮廓与任务栏）
fn paint_rounded_rect_fill(
    window: &mut Window,
    x: f32,
    y: f32,
    w: f32,
    h: f32,
    r: f32,
    color: Hsla,
) {
    if w <= 0.5 || h <= 0.5 || color.a <= 0.003 {
        return;
    }
    let rad = r.min(w * 0.5).min(h * 0.5).max(0.0);
    let k = rad * 0.5522848;
    let mut pb = PathBuilder::fill();
    pb.move_to(point(px(x + rad), px(y)));
    pb.line_to(point(px(x + w - rad), px(y)));
    if rad > 0.1 {
        pb.cubic_bezier_to(
            point(px(x + w), px(y + rad)),
            point(px(x + w - rad + k), px(y)),
            point(px(x + w), px(y + rad - k)),
        );
    }
    pb.line_to(point(px(x + w), px(y + h - rad)));
    if rad > 0.1 {
        pb.cubic_bezier_to(
            point(px(x + w - rad), px(y + h)),
            point(px(x + w), px(y + h - rad + k)),
            point(px(x + w - rad + k), px(y + h)),
        );
    }
    pb.line_to(point(px(x + rad), px(y + h)));
    if rad > 0.1 {
        pb.cubic_bezier_to(
            point(px(x), px(y + h - rad)),
            point(px(x + rad - k), px(y + h)),
            point(px(x), px(y + h - rad + k)),
        );
    }
    pb.line_to(point(px(x), px(y + rad)));
    if rad > 0.1 {
        pb.cubic_bezier_to(
            point(px(x + rad), px(y)),
            point(px(x), px(y + rad - k)),
            point(px(x + rad - k), px(y)),
        );
    }
    pb.close();
    if let Ok(path) = pb.build() {
        window.paint_path(path, color);
    }
}

/// 描边平滑圆角矩形
#[allow(clippy::too_many_arguments)]
fn paint_rounded_rect_stroke(
    window: &mut Window,
    x: f32,
    y: f32,
    w: f32,
    h: f32,
    r: f32,
    stroke_w: f32,
    color: Hsla,
) {
    if w <= 0.5 || h <= 0.5 || color.a <= 0.003 {
        return;
    }
    let rad = r.min(w * 0.5).min(h * 0.5).max(0.0);
    let k = rad * 0.5522848;
    let mut pb = stroke_round(stroke_w);
    pb.move_to(point(px(x + rad), px(y)));
    pb.line_to(point(px(x + w - rad), px(y)));
    if rad > 0.1 {
        pb.cubic_bezier_to(
            point(px(x + w), px(y + rad)),
            point(px(x + w - rad + k), px(y)),
            point(px(x + w), px(y + rad - k)),
        );
    }
    pb.line_to(point(px(x + w), px(y + h - rad)));
    if rad > 0.1 {
        pb.cubic_bezier_to(
            point(px(x + w - rad), px(y + h)),
            point(px(x + w), px(y + h - rad + k)),
            point(px(x + w - rad + k), px(y + h)),
        );
    }
    pb.line_to(point(px(x + rad), px(y + h)));
    if rad > 0.1 {
        pb.cubic_bezier_to(
            point(px(x), px(y + h - rad)),
            point(px(x + rad - k), px(y + h)),
            point(px(x), px(y + h - rad + k)),
        );
    }
    pb.line_to(point(px(x), px(y + rad)));
    if rad > 0.1 {
        pb.cubic_bezier_to(
            point(px(x + rad), px(y)),
            point(px(x), px(y + rad - k)),
            point(px(x + rad - k), px(y)),
        );
    }
    if let Ok(path) = pb.build() {
        window.paint_path(path, color);
    }
}

/// 绘制真实微缩桌面语境（柔和主题壁纸微光 + 拟真半透明应用窗口顶栏与圆角轮廓 + 微缩任务栏）
fn paint_mini_desktop_backdrop(
    window: &mut Window,
    x0: f32,
    y0: f32,
    w: f32,
    h: f32,
    dark_bg: bool,
    pal: GpuiPalette,
) {
    // 1. 柔和双源主题壁纸微光（零位图纯矢量多层叠韵，告别纯灰/纯黑测试盒）
    let accent = pal.accent;
    let secondary_h = (accent.h + 0.10) % 1.0;
    let glow_a_base = if dark_bg { 0.042 } else { 0.028 };
    let glow_b_base = if dark_bg { 0.032 } else { 0.020 };
    for step in 0..5 {
        let frac = 1.0 - step as f32 * 0.17;
        let r_a = (w.min(h) * 0.72 * frac).max(16.0);
        paint_circle_fill(
            window,
            x0 + w * 0.18,
            y0 + h * 0.16,
            r_a,
            hsla(accent.h, (accent.s * 0.85).min(0.9), if dark_bg { 0.56 } else { 0.62 }, glow_a_base),
        );
        let r_b = (w.min(h) * 0.62 * frac).max(14.0);
        paint_circle_fill(
            window,
            x0 + w * 0.84,
            y0 + h * 0.80,
            r_b,
            hsla(secondary_h, (accent.s * 0.65).min(0.75), if dark_bg { 0.52 } else { 0.66 }, glow_b_base),
        );
    }

    // 2. 拟真半透明现代桌面应用窗口（居中展示真实软件工作区语境）
    let taskbar_h = 15.0f32.min(h * 0.085);
    let win_w = (w * 0.74).clamp(180.0, 560.0).min((w - 28.0).max(80.0));
    let win_h = (h - taskbar_h - 32.0).clamp(96.0, 178.0);
    let wx = x0 + (w - win_w) * 0.5;
    let wy = y0 + ((h - taskbar_h - win_h) * 0.44).max(12.0);
    let title_h = 24.0f32;

    // 轻盈窗口底层投影
    paint_rounded_rect_fill(
        window,
        wx,
        wy + 4.0,
        win_w,
        win_h,
        10.0,
        hsla(0.0, 0.0, 0.0, if dark_bg { 0.34 } else { 0.07 }),
    );
    // 半透明窗口主壳
    let win_bg = if dark_bg {
        hsla(222.0 / 360.0, 0.18, 0.15, 0.86)
    } else {
        hsla(0.0, 0.0, 1.0, 0.84)
    };
    let win_border = if dark_bg {
        hsla(0.0, 0.0, 1.0, 0.11)
    } else {
        hsla(220.0 / 360.0, 0.20, 0.25, 0.11)
    };
    paint_rounded_rect_fill(window, wx, wy, win_w, win_h, 10.0, win_bg);
    paint_rounded_rect_stroke(window, wx, wy, win_w, win_h, 10.0, 1.0, win_border);

    // 窗口顶栏与底部分隔线
    let bar_bg = if dark_bg {
        hsla(0.0, 0.0, 1.0, 0.035)
    } else {
        hsla(220.0 / 360.0, 0.25, 0.50, 0.045)
    };
    paint_rounded_rect_fill(window, wx + 1.0, wy + 1.0, win_w - 2.0, title_h, 9.0, bar_bg);
    let div_col = if dark_bg {
        hsla(0.0, 0.0, 1.0, 0.07)
    } else {
        hsla(220.0 / 360.0, 0.20, 0.30, 0.08)
    };
    paint_polyline_round(
        window,
        0.0,
        0.0,
        &[(wx + 1.0, wy + title_h), (wx + win_w - 1.0, wy + title_h)],
        1.0,
        div_col,
    );

    // 顶栏左侧：精简标签页胶囊；右侧：克制窗口控制微标
    let tab_bg = if dark_bg {
        hsla(0.0, 0.0, 1.0, 0.08)
    } else {
        hsla(0.0, 0.0, 1.0, 0.90)
    };
    paint_rounded_rect_fill(window, wx + 10.0, wy + 6.0, 62.0, 12.0, 4.0, tab_bg);
    paint_rounded_rect_fill(
        window,
        wx + 78.0,
        wy + 7.5,
        44.0,
        9.0,
        3.5,
        if dark_bg { hsla(0.0, 0.0, 1.0, 0.04) } else { hsla(220.0 / 360.0, 0.16, 0.40, 0.06) },
    );
    let ctrl_col = if dark_bg {
        hsla(0.0, 0.0, 1.0, 0.24)
    } else {
        hsla(220.0 / 360.0, 0.18, 0.32, 0.26)
    };
    for i in 0..3 {
        let cx_d = wx + win_w - 14.0 - i as f32 * 13.0;
        paint_circle_fill(window, cx_d, wy + title_h * 0.5, 2.2, ctrl_col);
    }

    // 窗口内部左侧迷你导航与右侧克制文档骨架（低对比，绝不干扰前景手势轨迹）
    let side_w = (win_w * 0.22).clamp(48.0, 96.0);
    paint_polyline_round(
        window,
        0.0,
        0.0,
        &[(wx + side_w, wy + title_h + 1.0), (wx + side_w, wy + win_h - 2.0)],
        1.0,
        div_col,
    );
    let skel_a = if dark_bg {
        hsla(0.0, 0.0, 1.0, 0.065)
    } else {
        hsla(220.0 / 360.0, 0.20, 0.35, 0.075)
    };
    let skel_b = if dark_bg {
        hsla(0.0, 0.0, 1.0, 0.038)
    } else {
        hsla(220.0 / 360.0, 0.20, 0.35, 0.045)
    };
    for r in 0..4 {
        let ry = wy + title_h + 12.0 + r as f32 * 16.0;
        if ry + 7.0 < wy + win_h - 8.0 {
            let rw = side_w - 20.0 - (r % 2) as f32 * 10.0;
            paint_rounded_rect_fill(
                window,
                wx + 10.0,
                ry,
                rw.max(16.0),
                6.0,
                3.0,
                if r == 0 { with_alpha(accent, if dark_bg { 0.22 } else { 0.16 }) } else { skel_a },
            );
        }
    }
    let body_x = wx + side_w + 14.0;
    let body_w = (win_w - side_w - 28.0).max(40.0);
    for (idx, frac) in [0.46f32, 0.88, 0.72, 0.60].iter().enumerate() {
        let ry = wy + title_h + 14.0 + idx as f32 * 18.0;
        if ry + 8.0 < wy + win_h - 10.0 {
            paint_rounded_rect_fill(
                window,
                body_x,
                ry,
                body_w * *frac,
                if idx == 0 { 8.0 } else { 6.0 },
                3.0,
                if idx == 0 { skel_a } else { skel_b },
            );
        }
    }

    // 3. 底部微缩任务栏条
    let tb_y = y0 + h - taskbar_h;
    let tb_bg = if dark_bg {
        hsla(222.0 / 360.0, 0.20, 0.10, 0.72)
    } else {
        hsla(0.0, 0.0, 1.0, 0.70)
    };
    paint_rounded_rect_fill(window, x0, tb_y, w, taskbar_h, 0.0, tb_bg);
    paint_polyline_round(
        window,
        0.0,
        0.0,
        &[(x0, tb_y), (x0 + w, tb_y)],
        1.0,
        div_col,
    );
    let icon_gap = 12.0f32;
    let start_ix = x0 + w * 0.5 - icon_gap * 1.5;
    for i in 0..4 {
        let ic = if i == 0 {
            with_alpha(accent, if dark_bg { 0.78 } else { 0.72 })
        } else {
            ctrl_col
        };
        paint_rounded_rect_fill(
            window,
            start_ix + i as f32 * icon_gap - 3.5,
            tb_y + (taskbar_h - 6.0) * 0.5,
            7.0,
            6.0,
            2.0,
            ic,
        );
    }
}

/// 生成「效果预览」态居中平滑 L 形 (`D-R`) 示范轨迹（自动适配画布尺寸，保证位于微缩应用窗口中央）
pub fn build_desktop_demo_stroke_points(w: f32, h: f32) -> Vec<(f32, f32)> {
    let raw = build_refined_stroke_points(&[(0.0, 1.0), (1.0, 0.0)]);
    let demo_w = (w * 0.34).clamp(110.0, 220.0);
    let demo_h = (h * 0.42).clamp(72.0, 118.0);
    let off_x = (w - demo_w) * 0.46;
    let off_y = (h - demo_h) * 0.42;
    fit_polyline_to_box_insets(&raw, demo_w, demo_h, 8.0, 8.0, 8.0, 8.0)
        .into_iter()
        .map(|(x, y)| (x + off_x, y + off_y))
        .collect()
}

/// 绘制核心轨迹（光晕 + 可选高对比外描边 + 圆帽抗锯齿主轨 + 起点同心锚点 + 终点方向箭头）
fn paint_styled_trail_polyline(
    window: &mut Window,
    x0: f32,
    y0: f32,
    points: &[(f32, f32)],
    style: SandboxTrailStyle,
    pal: GpuiPalette,
) {
    if points.len() < 2 {
        return;
    }
    let anchor_core = if style.dark_bg {
        Hsla::from(rgb(0x161B26))
    } else {
        Hsla::from(rgb(0xFFFFFF))
    };
    let stroke_w = style.stroke_width.clamp(1.0, 12.0);
    let outline_w = style.outline_width.clamp(0.0, 4.0);
    let start = points[0];
    let sx = x0 + start.0;
    let sy = y0 + start.1;
    let (_, end_pt, end_tan) = sample_polyline_progress_with_tangent(points, 1.0);
    let ex = x0 + end_pt.0;
    let ey = y0 + end_pt.1;

    if style.show_trail {
        paint_polyline_round(
            window,
            x0,
            y0,
            points,
            (stroke_w * 2.4).max(stroke_w + 5.0),
            style.glow_color,
        );
        if outline_w > 0.1 {
            paint_polyline_round(
                window,
                x0,
                y0,
                points,
                stroke_w + outline_w * 2.0,
                style.outline_color,
            );
        }
        paint_polyline_round(window, x0, y0, points, stroke_w, style.stroke_color);
        let sr = (stroke_w * 0.75 + 2.6).clamp(3.6, 7.5);
        paint_circle_fill(window, sx, sy, sr, anchor_core);
        paint_ring_smooth(window, sx, sy, sr, 1.7, style.stroke_color);
        let arrow_arm = (stroke_w * 1.55 + 4.2).clamp(6.0, 13.0);
        paint_circle_fill(window, ex, ey, sr * 1.45, style.glow_color);
        paint_directional_arrowhead(
            window,
            ex,
            ey,
            end_tan,
            arrow_arm,
            stroke_w.clamp(2.0, 5.5),
            style.stroke_color,
        );
    } else {
        let faint = with_alpha(pal.accent, if style.dark_bg { 0.28 } else { 0.22 });
        paint_polyline_round(window, x0, y0, points, 1.8, faint);
        paint_circle_fill(window, sx, sy, 3.0, faint);
        paint_circle_fill(window, ex, ey, 3.2, with_alpha(pal.accent, 0.45));
    }
}

/// 渲染现代「微缩桌面双态预览与试画舞台」GPU 画布：
/// - `preview_demo == true` 时在拟真半透明应用窗口上渲染平滑 C1 圆角 `↓ →` 示范轨迹与起止方向箭头；
/// - `preview_demo == false` 时在同一微缩桌面语境上实时绘制用户自由试画轨迹并回写画布原点。
pub fn paint_gesture_desktop_stage_canvas(
    points: Vec<(f32, f32)>,
    preview_demo: bool,
    style: SandboxTrailStyle,
    origin_cell: Rc<Cell<(f32, f32)>>,
    pal: GpuiPalette,
) -> impl IntoElement {
    canvas(
        |_bounds, _w, _cx| (),
        move |bounds: Bounds<Pixels>, _, window, _cx| {
            let x0 = f32::from(bounds.origin.x);
            let y0 = f32::from(bounds.origin.y);
            let w = f32::from(bounds.size.width).max(64.0);
            let h = f32::from(bounds.size.height).max(64.0);
            origin_cell.set((x0, y0));

            paint_mini_desktop_backdrop(window, x0, y0, w, h, style.dark_bg, pal);

            if preview_demo {
                let demo_pts = build_desktop_demo_stroke_points(w, h);
                paint_styled_trail_polyline(window, x0, y0, &demo_pts, style, pal);
            } else {
                paint_styled_trail_polyline(window, x0, y0, &points, style, pal);
            }
        },
    )
    .size_full()
}

/// 渲染交互式手势练习沙盒 GPU 画布（向后兼容包装，复用微缩桌面双态舞台）
pub fn paint_sandbox_trail_canvas(
    points: Vec<(f32, f32)>,
    style: SandboxTrailStyle,
    origin_cell: Rc<Cell<(f32, f32)>>,
    pal: GpuiPalette,
) -> impl IntoElement {
    paint_gesture_desktop_stage_canvas(points, false, style, origin_cell, pal)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn gesture_visual_spec_parses_strokes_edges_wheels_clicks_and_modifiers() {
        let s1 = parse_gesture_visual_spec("D-R");
        assert_eq!(s1.edge, GestureEdge::None);
        assert_eq!(s1.trigger_button, GestureTriggerBtn::Right);
        assert!(matches!(s1.kind, GestureVisualKind::Stroke(ref pts) if pts.len() >= 4));

        let s2 = parse_gesture_visual_spec("TopEdge+WheelUp");
        assert_eq!(s2.edge, GestureEdge::Top);
        assert_eq!(s2.kind, GestureVisualKind::Wheel { up: true });

        let s3 = parse_gesture_visual_spec("LeftEdge+Ctrl+Middle+Click");
        assert_eq!(s3.edge, GestureEdge::Left);
        assert_eq!(s3.trigger_button, GestureTriggerBtn::Middle);
        assert_eq!(s3.modifiers, vec!["Ctrl"]);
        assert_eq!(s3.kind, GestureVisualKind::Click);

        let s4 = parse_gesture_visual_spec("  ");
        assert_eq!(s4.kind, GestureVisualKind::Empty);

        let r1 = parse_gesture_visual_spec("RButton+LClick");
        assert_eq!(r1.trigger_button, GestureTriggerBtn::Right);
        assert_eq!(r1.kind, GestureVisualKind::Rocker(RockerVisualKind::RightLeft));

        let r2 = parse_gesture_visual_spec("LButton+RClick");
        assert_eq!(r2.trigger_button, GestureTriggerBtn::Left);
        assert_eq!(r2.kind, GestureVisualKind::Rocker(RockerVisualKind::LeftRight));

        let r3 = parse_gesture_visual_spec("RButton+MClick");
        assert_eq!(r3.trigger_button, GestureTriggerBtn::Right);
        assert_eq!(r3.kind, GestureVisualKind::Rocker(RockerVisualKind::RightMiddle));
        let r4 = parse_gesture_visual_spec("LButton+MClick");
        assert_eq!(r4.kind, GestureVisualKind::Rocker(RockerVisualKind::LeftMiddle));
        assert_eq!(r4.trigger_button, GestureTriggerBtn::Left);
        assert_eq!(r3.suffix, None);
    }

    #[test]
    fn gesture_visual_spec_parses_stroke_suffix_modifiers_and_preserves_rockers() {
        let u_l = parse_gesture_visual_spec("U+LClick");
        assert_eq!(u_l.edge, GestureEdge::None);
        assert_eq!(u_l.trigger_button, GestureTriggerBtn::Right);
        assert!(matches!(u_l.kind, GestureVisualKind::Stroke(ref pts) if pts.len() >= 2));
        assert_eq!(u_l.suffix, Some(GestureSuffixKind::LeftClick));
        assert_eq!(u_l.suffix.unwrap().short_badge(), "+L");

        let dr_wu = parse_gesture_visual_spec("D-R+WheelUp");
        assert!(matches!(dr_wu.kind, GestureVisualKind::Stroke(ref pts) if pts.len() >= 4));
        assert_eq!(dr_wu.suffix, Some(GestureSuffixKind::WheelUp));
        assert_eq!(dr_wu.suffix.unwrap().short_badge(), "+W↑");

        let mid_r_l = parse_gesture_visual_spec("Middle+R+LClick");
        assert_eq!(mid_r_l.trigger_button, GestureTriggerBtn::Middle);
        assert!(matches!(mid_r_l.kind, GestureVisualKind::Stroke(ref pts) if pts.len() >= 2));
        assert_eq!(mid_r_l.suffix, Some(GestureSuffixKind::LeftClick));

        let edge_x1 = parse_gesture_visual_spec("TopEdge+Ctrl+U-L+X1Click");
        assert_eq!(edge_x1.edge, GestureEdge::Top);
        assert_eq!(edge_x1.modifiers, vec!["Ctrl"]);
        assert!(matches!(edge_x1.kind, GestureVisualKind::Stroke(_)));
        assert_eq!(edge_x1.suffix, Some(GestureSuffixKind::X1Click));
        assert_eq!(edge_x1.suffix.unwrap().short_badge(), "+X1");

        let x2_wd = parse_gesture_visual_spec("X2+D+WheelDown");
        assert_eq!(x2_wd.trigger_button, GestureTriggerBtn::X2);
        assert!(matches!(x2_wd.kind, GestureVisualKind::Stroke(_)));
        assert_eq!(x2_wd.suffix, Some(GestureSuffixKind::WheelDown));
        assert_eq!(x2_wd.suffix.unwrap().short_badge(), "+W↓");

        let left_r = parse_gesture_visual_spec("Left+U+RClick");
        assert_eq!(left_r.trigger_button, GestureTriggerBtn::Left);
        assert!(matches!(left_r.kind, GestureVisualKind::Stroke(_)));
        assert_eq!(left_r.suffix, Some(GestureSuffixKind::RightClick));
        assert_eq!(left_r.suffix.unwrap().short_badge(), "+R");

        let d_m = parse_gesture_visual_spec("D+MClick");
        assert!(matches!(d_m.kind, GestureVisualKind::Stroke(_)));
        assert_eq!(d_m.suffix, Some(GestureSuffixKind::MiddleClick));
        assert_eq!(d_m.suffix.unwrap().short_badge(), "+M");

        let d_x2 = parse_gesture_visual_spec("D+X2Click");
        assert!(matches!(d_x2.kind, GestureVisualKind::Stroke(_)));
        assert_eq!(d_x2.suffix, Some(GestureSuffixKind::X2Click));
        assert_eq!(d_x2.suffix.unwrap().short_badge(), "+X2");

        // 无轨迹滚轮与双键摇杆绝不被误判为带轨迹后缀
        let wheel_only = parse_gesture_visual_spec("TopEdge+WheelUp");
        assert_eq!(wheel_only.kind, GestureVisualKind::Wheel { up: true });
        assert_eq!(wheel_only.suffix, None);

        let rocker_rl = parse_gesture_visual_spec("RButton+LClick");
        assert_eq!(rocker_rl.kind, GestureVisualKind::Rocker(RockerVisualKind::RightLeft));
        assert_eq!(rocker_rl.suffix, None);
    }

    #[test]
    fn sandbox_stroke_recognizer_detects_8_directions_turns_and_rejects_jitter() {
        // 微抖动不得触发识别
        assert_eq!(recognize_sandbox_stroke(&[(10.0, 10.0), (14.0, 12.0)], 24.0), "");

        // 直线与斜向 8 方向
        let right: Vec<(f32, f32)> = (0..10).map(|i| (i as f32 * 12.0, 50.0)).collect();
        assert_eq!(recognize_sandbox_stroke(&right, 24.0), "R");

        let down_right: Vec<(f32, f32)> = (0..10)
            .map(|i| (20.0 + i as f32 * 10.0, 20.0 + i as f32 * 10.0))
            .collect();
        assert_eq!(recognize_sandbox_stroke(&down_right, 24.0), "DR");

        let up_left: Vec<(f32, f32)> = (0..10)
            .map(|i| (150.0 - i as f32 * 10.0, 150.0 - i as f32 * 10.0))
            .collect();
        assert_eq!(recognize_sandbox_stroke(&up_left, 24.0), "UL");

        // 多段拐点：下折右 (D-R)，即使拐角带圆弧过渡也不误报斜向毛刺
        let mut dr_turn: Vec<(f32, f32)> = (0..8).map(|i| (40.0, 20.0 + i as f32 * 12.0)).collect();
        dr_turn.push((46.0, 112.0));
        for i in 1..=8 {
            dr_turn.push((46.0 + i as f32 * 12.0, 114.0));
        }
        assert_eq!(recognize_sandbox_stroke(&dr_turn, 24.0), "D-R");

        // 180° 折返：右折左 (R-L)
        let mut rl_turn: Vec<(f32, f32)> = (0..7).map(|i| (20.0 + i as f32 * 14.0, 60.0)).collect();
        for i in 1..=7 {
            rl_turn.push((104.0 - i as f32 * 14.0, 68.0));
        }
        assert_eq!(recognize_sandbox_stroke(&rl_turn, 24.0), "R-L");

        // 刻意拉长的真三段 D-DR-R 必须保留斜向中段
        let mut long_3seg: Vec<(f32, f32)> = (0..6).map(|i| (20.0, 10.0 + i as f32 * 12.0)).collect();
        for i in 1..=6 {
            long_3seg.push((20.0 + i as f32 * 11.0, 70.0 + i as f32 * 11.0));
        }
        for i in 1..=6 {
            long_3seg.push((86.0 + i as f32 * 12.0, 136.0));
        }
        assert_eq!(recognize_sandbox_stroke(&long_3seg, 24.0), "D-DR-R");
    }

    #[test]
    fn hairpin_reversal_gestures_separate_into_distinct_non_overlapping_curves() {
        let rl = parse_gesture_visual_spec("R-L");
        let GestureVisualKind::Stroke(pts_rl) = rl.kind else {
            panic!("R-L must produce stroke geometry");
        };
        let min_y = pts_rl.iter().map(|p| p.1).fold(f32::INFINITY, f32::min);
        let max_y = pts_rl.iter().map(|p| p.1).fold(f32::NEG_INFINITY, f32::max);
        assert!(
            max_y - min_y > 0.35,
            "R-L hairpin must open vertically into a clear U-turn, got span {}",
            max_y - min_y
        );

        let udu = parse_gesture_visual_spec("U-D-U");
        let GestureVisualKind::Stroke(pts_udu) = udu.kind else {
            panic!("U-D-U must produce stroke geometry");
        };
        let min_x = pts_udu.iter().map(|p| p.0).fold(f32::INFINITY, f32::min);
        let max_x = pts_udu.iter().map(|p| p.0).fold(f32::NEG_INFINITY, f32::max);
        assert!(
            max_x - min_x > 0.70,
            "U-D-U must expand horizontally into an S/N wave, got span {}",
            max_x - min_x
        );
    }

    #[test]
    fn polyline_fit_and_progress_sampling_stays_within_safe_bounds() {
        let pts = vec![(0.0, 0.0), (0.0, 1.0), (1.0, 1.0)];
        let fitted = fit_polyline_to_box(&pts, 64.0, 40.0, 10.0, 8.0);
        assert_eq!(fitted.len(), 3);
        for &(x, y) in &fitted {
            assert!((9.9..=54.1).contains(&x));
            assert!((7.9..=32.1).contains(&y));
        }
        let (mid_pts, tip) = sample_polyline_progress(&fitted, 0.5);
        assert!(mid_pts.len() >= 2);
        assert!((tip.0 - fitted[1].0).abs() < 0.2);
        assert!((tip.1 - fitted[1].1).abs() < 0.2);
    }

    #[test]
    fn gesture_preview_primary_always_follows_theme_accent_including_blue() {
        for accent in ["blue", "cyan", "amber", "mint", "coral", "violet"] {
            for dark in [false, true] {
                let pal = GpuiPalette::from_tokens(dark, accent);
                let primary = resolve_gesture_preview_primary(false, pal);
                assert!(
                    (primary.h - pal.accent.h).abs() < 1e-4
                        && (primary.s - pal.accent.s).abs() < 1e-4
                        && (primary.l - pal.accent.l).abs() < 1e-4,
                    "gesture preview color for accent={accent} dark={dark} must match pal.accent"
                );
            }
        }
    }

    #[test]
    fn stroke_stage_layout_separates_right_middle_side_and_suffix_gestures() {
        let right_u = parse_gesture_visual_spec("U");
        assert_eq!(
            classify_stroke_stage_layout(right_u.trigger_button, right_u.suffix),
            StrokeStageLayout::SingleStroke
        );
        let mid_u = parse_gesture_visual_spec("Middle+U");
        assert_eq!(
            classify_stroke_stage_layout(mid_u.trigger_button, mid_u.suffix),
            StrokeStageLayout::LeadingTriggerAndStroke
        );
        let x1_l = parse_gesture_visual_spec("X1+L");
        assert_eq!(
            classify_stroke_stage_layout(x1_l.trigger_button, x1_l.suffix),
            StrokeStageLayout::LeadingTriggerAndStroke
        );
        let u_wheel = parse_gesture_visual_spec("U+WheelUp");
        assert_eq!(
            classify_stroke_stage_layout(u_wheel.trigger_button, u_wheel.suffix),
            StrokeStageLayout::StrokeAndSuffix
        );
        let l_click = parse_gesture_visual_spec("L+LClick");
        assert_eq!(
            classify_stroke_stage_layout(l_click.trigger_button, l_click.suffix),
            StrokeStageLayout::StrokeAndSuffix
        );
        let mid_r_l = parse_gesture_visual_spec("Middle+R+LClick");
        assert_eq!(
            classify_stroke_stage_layout(mid_r_l.trigger_button, mid_r_l.suffix),
            StrokeStageLayout::LeadingTriggerStrokeAndSuffix
        );
    }

    #[test]
    fn desktop_demo_stroke_stays_centered_inside_stage_bounds() {
        let pts = build_desktop_demo_stroke_points(680.0, 240.0);
        assert!(pts.len() >= 4);
        for &(x, y) in &pts {
            assert!(x > 40.0 && x < 640.0, "demo x out of stage: {x}");
            assert!(y > 20.0 && y < 220.0, "demo y out of stage: {y}");
        }
        assert!(pts.last().unwrap().0 > pts.first().unwrap().0);
        assert!(pts.last().unwrap().1 > pts.first().unwrap().1);
    }
}

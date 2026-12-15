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

use std::time::Duration;

use gpui_kit::component::animation::ease_out_cubic;
use gpui_kit::{
    canvas, div, hsla, point, px, rgb, Animation, AnimationExt as _, Bounds, Div, ElementId, Hsla,
    IntoElement, LineCap, LineJoin, ParentElement as _, PathBuilder, PathStyle, Pixels,
    StrokeOptions, Styled as _, Window,
};

use crate::theme_bridge::{hex_alpha, GpuiPalette};
use crate::ui_primitives::R_CONTROL;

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

#[derive(Debug, Clone, PartialEq)]
pub enum GestureVisualKind {
    Stroke(Vec<(f32, f32)>),
    Wheel { up: bool },
    Click,
    Empty,
}

#[derive(Debug, Clone, PartialEq)]
pub struct GestureVisualSpec {
    pub edge: GestureEdge,
    pub trigger_button: GestureTriggerBtn,
    pub modifiers: Vec<&'static str>,
    pub kind: GestureVisualKind,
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

/// 严格对齐 C++ GestureEngine 与 WebView2 gestureModel.ts 规则编码解析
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
        };
    }

    let mut bare = String::new();
    for part in trimmed.split('+').map(str::trim).filter(|s| !s.is_empty()) {
        match part.to_ascii_lowercase().as_str() {
            "topedge" | "top" => edge = GestureEdge::Top,
            "bottomedge" | "bottom" => edge = GestureEdge::Bottom,
            "leftedge" => edge = GestureEdge::Left,
            "rightedge" => edge = GestureEdge::Right,
            "right" | "rbtn" | "rbutton" => trigger_button = GestureTriggerBtn::Right,
            "left" | "lbtn" => trigger_button = GestureTriggerBtn::Left,
            "middle" | "mbtn" => trigger_button = GestureTriggerBtn::Middle,
            "x1" | "xbutton1" | "side1" => trigger_button = GestureTriggerBtn::X1,
            "x2" | "xbutton2" | "side2" => trigger_button = GestureTriggerBtn::X2,
            "ctrl" | "control" => {
                if !modifiers.contains(&"Ctrl") {
                    modifiers.push("Ctrl");
                }
            }
            "alt" => {
                if !modifiers.contains(&"Alt") {
                    modifiers.push("Alt");
                }
            }
            "shift" => {
                if !modifiers.contains(&"Shift") {
                    modifiers.push("Shift");
                }
            }
            _ => bare = part.to_string(),
        }
    }

    let bare_upper = bare.to_ascii_uppercase();
    let kind = match bare_upper.as_str() {
        "" => GestureVisualKind::Empty,
        "WHEELUP" => GestureVisualKind::Wheel { up: true },
        "WHEELDOWN" => GestureVisualKind::Wheel { up: false },
        "CLICK" => GestureVisualKind::Click,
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

    GestureVisualSpec {
        edge,
        trigger_button,
        modifiers,
        kind,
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

/// 对称内边距便捷封装（保留公共 API 供外部与单测复用）
#[allow(dead_code)]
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

#[allow(dead_code)]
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

/// 绘制 Apple SF Symbols 级真贝塞尔光滑胶囊鼠标轮廓（彻底消灭旧版 8 边形菱角与溢出方块）
fn paint_sleek_mouse_glyph(
    window: &mut Window,
    ox: f32,
    oy: f32,
    scale: f32,
    trigger: GestureTriggerBtn,
    edge: GestureEdge,
    wheel_offset_y: f32,
    primary: Hsla,
    pal: GpuiPalette,
) {
    let mw = 14.8 * scale;
    let mh = 22.8 * scale;
    let r = mw * 0.5;
    let k = r * 0.5522848;
    let cx = ox + r;
    let top_cy = oy + r;
    let bot_cy = oy + mh - r;
    let split_y = oy + mh * 0.45;

    let body_fill = if pal.dark {
        Hsla::from(rgb(0x1B2230))
    } else {
        Hsla::from(rgb(0xFFFFFF))
    };
    let body_stroke = if pal.dark {
        hsla(0.0, 0.0, 1.0, 0.36)
    } else {
        hsla(215.0 / 360.0, 0.24, 0.42, 0.48)
    };
    let seam_col = if pal.dark {
        hsla(0.0, 0.0, 1.0, 0.18)
    } else {
        hsla(215.0 / 360.0, 0.20, 0.48, 0.26)
    };

    // 1. 胶囊本体底色（上下精确真圆弧贝塞尔）
    let build_capsule = |pb: &mut PathBuilder| {
        pb.move_to(point(px(ox), px(top_cy)));
        // 顶部左半弧 -> 顶中
        pb.cubic_bezier_to(
            point(px(cx), px(oy)),
            point(px(ox), px(top_cy - k)),
            point(px(cx - k), px(oy)),
        );
        // 顶部右半弧 -> 右上肩
        pb.cubic_bezier_to(
            point(px(ox + mw), px(top_cy)),
            point(px(cx + k), px(oy)),
            point(px(ox + mw), px(top_cy - k)),
        );
        // 右侧直边 -> 右下肩
        pb.line_to(point(px(ox + mw), px(bot_cy)));
        // 底部右半弧 -> 底中
        pb.cubic_bezier_to(
            point(px(cx), px(oy + mh)),
            point(px(ox + mw), px(bot_cy + k)),
            point(px(cx + k), px(oy + mh)),
        );
        // 底部左半弧 -> 左下肩
        pb.cubic_bezier_to(
            point(px(ox), px(bot_cy)),
            point(px(cx - k), px(oy + mh)),
            point(px(ox), px(bot_cy + k)),
        );
        pb.line_to(point(px(ox), px(top_cy)));
    };

    let mut fill_pb = PathBuilder::fill();
    build_capsule(&mut fill_pb);
    fill_pb.close();
    if let Ok(path) = fill_pb.build() {
        window.paint_path(path, body_fill);
    }

    // 2. 精确贴合圆弧的按键象限柔光高亮（绝不溢出圆角轮廓外！）
    let key_tint = with_alpha(primary, if pal.dark { 0.34 } else { 0.24 });
    if trigger == GestureTriggerBtn::Right && edge == GestureEdge::None {
        let mut pb = PathBuilder::fill();
        pb.move_to(point(px(cx), px(oy)));
        pb.cubic_bezier_to(
            point(px(ox + mw), px(top_cy)),
            point(px(cx + k), px(oy)),
            point(px(ox + mw), px(top_cy - k)),
        );
        pb.line_to(point(px(ox + mw), px(split_y)));
        pb.line_to(point(px(cx), px(split_y)));
        pb.close();
        if let Ok(path) = pb.build() {
            window.paint_path(path, key_tint);
        }
    } else if trigger == GestureTriggerBtn::Left {
        let mut pb = PathBuilder::fill();
        pb.move_to(point(px(cx), px(oy)));
        pb.cubic_bezier_to(
            point(px(ox), px(top_cy)),
            point(px(cx - k), px(oy)),
            point(px(ox), px(top_cy - k)),
        );
        pb.line_to(point(px(ox), px(split_y)));
        pb.line_to(point(px(cx), px(split_y)));
        pb.close();
        if let Ok(path) = pb.build() {
            window.paint_path(path, key_tint);
        }
    }

    // 3. 精致柔和按键分隔线（横线 + 中缝）
    let mut h_seam = stroke_round((0.95 * scale).clamp(0.85, 1.3));
    h_seam.move_to(point(px(ox + 1.0 * scale), px(split_y)));
    h_seam.line_to(point(px(ox + mw - 1.0 * scale), px(split_y)));
    if let Ok(path) = h_seam.build() {
        window.paint_path(path, seam_col);
    }
    let mut v_seam = stroke_round((0.95 * scale).clamp(0.85, 1.3));
    v_seam.move_to(point(px(cx), px(oy + 1.0 * scale)));
    v_seam.line_to(point(px(cx), px(split_y)));
    if let Ok(path) = v_seam.build() {
        window.paint_path(path, seam_col);
    }

    // 4. 光滑胶囊外轮廓描边
    let mut outline_pb = stroke_round((1.25 * scale).clamp(1.15, 1.8));
    build_capsule(&mut outline_pb);
    if let Ok(path) = outline_pb.build() {
        window.paint_path(path, body_stroke);
    }

    // 5. 圆帽胶囊滚轮（支持随滚轮动效微幅柔和滑动）
    let roller_w = (2.6 * scale).clamp(2.2, 4.0);
    let roller_len = (4.2 * scale).clamp(3.6, 6.8);
    let ry_center = oy + mh * 0.255 + wheel_offset_y;
    let mut roller = stroke_round(roller_w);
    roller.move_to(point(px(cx), px(ry_center - roller_len * 0.5)));
    roller.line_to(point(px(cx), px(ry_center + roller_len * 0.5)));
    if let Ok(path) = roller.build() {
        window.paint_path(path, primary);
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
                    let base_px = if is_large { 28.0 } else { 12.5 };
                    let base_py = if is_large { 20.0 } else { 9.5 };
                    let edge_extra = if is_large { 8.0 } else { 4.5 };
                    let pad_l = base_px + if spec.edge == GestureEdge::Left { edge_extra } else { 0.0 };
                    let pad_r = base_px + if spec.edge == GestureEdge::Right { edge_extra } else { 0.0 };
                    let pad_t = base_py + if spec.edge == GestureEdge::Top { edge_extra } else { 0.0 };
                    let pad_b = base_py + if spec.edge == GestureEdge::Bottom { edge_extra } else { 0.0 };

                    let fitted = fit_polyline_to_box_insets(raw_pts, w, h, pad_l, pad_r, pad_t, pad_b);
                    if fitted.len() < 2 {
                        return;
                    }

                    let stroke_w = if is_large { 3.0 } else { 2.15 };
                    let arrow_arm = if is_large { 6.8 } else { 4.3 };
                    let start = fitted[0];
                    let sx = x0 + start.0;
                    let sy = y0 + start.1;
                    let (_, end_pt, end_tan) = sample_polyline_progress_with_tangent(&fitted, 1.0);
                    let ex = x0 + end_pt.0;
                    let ey = y0 + end_pt.1;

                    if !animate {
                        // ── 静谧态：极致清晰克制，无任何抖动光标 ──────────────
                        // 1. 柔和外晕底衬
                        paint_polyline_round(
                            window,
                            x0,
                            y0,
                            &fitted,
                            stroke_w * 2.35,
                            with_alpha(primary, if pal.dark { 0.14 } else { 0.11 }),
                        );
                        // 2. 锐利圆帽主轨迹
                        paint_polyline_round(
                            window,
                            x0,
                            y0,
                            &fitted,
                            stroke_w,
                            with_alpha(primary, 0.94),
                        );
                        // 3. 起点极简同心锚点（白心 + 细环）
                        let sr = if is_large { 4.0 } else { 2.75 };
                        paint_circle_fill(window, sx, sy, sr, anchor_core_bg);
                        paint_ring_smooth(window, sx, sy, sr, if is_large { 1.7 } else { 1.45 }, primary);
                        // 4. 终点圆润方向箭头（一眼识别起止方向）
                        paint_directional_arrowhead(
                            window,
                            ex,
                            ey,
                            end_tan,
                            arrow_arm,
                            stroke_w,
                            with_alpha(primary, 0.96),
                        );
                    } else {
                        // ── 动效态：4 段丝滑 GPU 彗星流光循环（零硬跳） ────────
                        // 0.00..0.08 起势脉动 | 0.08..0.64 缓动流光绘制
                        // 0.64..0.86 终点柔光绽放 | 0.86..1.00 丝滑淡出归零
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

                        // 1. 底层安静基准淡轨道（全程稳定可见）
                        paint_polyline_round(
                            window,
                            x0,
                            y0,
                            &fitted,
                            stroke_w * 1.15,
                            with_alpha(primary, if pal.dark { 0.22 } else { 0.17 }),
                        );
                        // 弱提示终点静态微箭头，让用户预判终点位置
                        paint_directional_arrowhead(
                            window,
                            ex,
                            ey,
                            end_tan,
                            arrow_arm * 0.92,
                            stroke_w * 0.85,
                            with_alpha(primary, if pal.dark { 0.24 } else { 0.20 }),
                        );

                        // 2. 起势脉冲环（0.00..0.24 柔和散开）
                        if delta < 0.26 {
                            let pt = (delta / 0.26).clamp(0.0, 1.0);
                            let pr = (if is_large { 4.2 } else { 2.8 })
                                + ease_out_cubic(pt) * (if is_large { 8.0 } else { 4.8 });
                            paint_ring_smooth(
                                window,
                                sx,
                                sy,
                                pr,
                                if is_large { 1.5 } else { 1.2 },
                                with_alpha(primary, (1.0 - pt) * 0.48),
                            );
                        }

                        // 3. 动态生长主轨迹 + 柔性流光晕
                        if draw_t > 0.005 {
                            let (active_pts, tip, tan) =
                                sample_polyline_progress_with_tangent(&fitted, draw_t);
                            paint_polyline_round(
                                window,
                                x0,
                                y0,
                                &active_pts,
                                stroke_w * 2.5,
                                with_alpha(primary, (if pal.dark { 0.24 } else { 0.18 }) * fade_out),
                            );
                            paint_polyline_round(
                                window,
                                x0,
                                y0,
                                &active_pts,
                                stroke_w,
                                with_alpha(primary, 0.98 * fade_out),
                            );

                            let tx = x0 + tip.0;
                            let ty = y0 + tip.1;

                            // 4. 移动前沿：绘制阶段呈现发光彗星头，到达终点平滑转为锐利方向箭头 + 柔光波纹
                            if delta < 0.64 {
                                let head_r = if is_large { 3.5 } else { 2.45 };
                                paint_circle_fill(
                                    window,
                                    tx,
                                    ty,
                                    head_r * 2.15,
                                    with_alpha(primary, 0.22 * fade_out),
                                );
                                paint_circle_fill(
                                    window,
                                    tx,
                                    ty,
                                    head_r,
                                    with_alpha(primary, 0.96 * fade_out),
                                );
                                paint_circle_fill(
                                    window,
                                    tx,
                                    ty,
                                    head_r * 0.48,
                                    with_alpha(Hsla::from(rgb(0xFFFFFF)), 0.95 * fade_out),
                                );
                                // 前沿方向微翼提示行进方向
                                if draw_t > 0.14 {
                                    paint_directional_arrowhead(
                                        window,
                                        tx,
                                        ty,
                                        tan,
                                        arrow_arm * 0.88,
                                        stroke_w * 0.92,
                                        with_alpha(primary, 0.78 * fade_out),
                                    );
                                }
                            } else {
                                // 到达终点：清晰圆润方向箭头 + 柔光绽放环
                                let bloom_t = ((delta - 0.64) / 0.22).clamp(0.0, 1.0);
                                let bloom_r = (if is_large { 5.0 } else { 3.2 })
                                    + ease_out_cubic(bloom_t) * (if is_large { 9.5 } else { 5.5 });
                                paint_ring_smooth(
                                    window,
                                    ex,
                                    ey,
                                    bloom_r,
                                    if is_large { 1.5 } else { 1.2 },
                                    with_alpha(primary, (1.0 - bloom_t) * 0.52 * fade_out),
                                );
                                paint_directional_arrowhead(
                                    window,
                                    ex,
                                    ey,
                                    end_tan,
                                    arrow_arm,
                                    stroke_w,
                                    with_alpha(primary, 0.98 * fade_out),
                                );
                            }
                        }

                        // 5. 起点极简同心锚点（始终压在最上层，干净利落）
                        let sr = if is_large { 4.2 } else { 2.8 };
                        paint_circle_fill(window, sx, sy, sr, anchor_core_bg);
                        paint_ring_smooth(window, sx, sy, sr, if is_large { 1.7 } else { 1.45 }, primary);
                    }
                }
                GestureVisualKind::Wheel { up } => {
                    let scale = if is_large { 1.85 } else { 1.0 };
                    let mw = 14.8 * scale;
                    let mh = 22.8 * scale;
                    let shift_x = match spec.edge {
                        GestureEdge::Left => 2.2 * scale,
                        GestureEdge::Right => -2.2 * scale,
                        _ => 0.0,
                    };
                    let ox = x0 + w * 0.30 - mw * 0.5 + shift_x;
                    let oy = y0 + (h - mh) * 0.5;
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
                        wheel_slide,
                        primary,
                        pal,
                    );

                    // 右侧圆帽双雪弗龙（静态端庄，动效态为无缝交错瀑布流，彻底告别硬跳回弹）
                    let ax = x0 + w * 0.70 + shift_x * 0.4;
                    let cy = y0 + h * 0.5;
                    let arm = 4.6 * scale;
                    let sw = (2.05 * scale).clamp(1.8, 3.0);
                    let draw_chev = |window: &mut Window, y_mid: f32, alpha: f32, width_mul: f32| {
                        if alpha <= 0.01 {
                            return;
                        }
                        let mut pb = stroke_round(sw * width_mul);
                        let tip_off = if *up { -arm * 0.56 } else { arm * 0.56 };
                        pb.move_to(point(px(ax - arm), px(y_mid - tip_off)));
                        pb.line_to(point(px(ax), px(y_mid + tip_off)));
                        pb.line_to(point(px(ax + arm), px(y_mid - tip_off)));
                        if let Ok(path) = pb.build() {
                            window.paint_path(path, with_alpha(primary, alpha));
                        }
                    };

                    if !animate {
                        let gap = 3.2 * scale;
                        // 领头箭头亮，尾随箭头柔
                        draw_chev(window, cy + gap * dir_sign, 0.94, 1.0);
                        draw_chev(window, cy - gap * dir_sign, 0.40, 0.88);
                    } else {
                        let travel = 6.2 * scale;
                        for wave in 0..2 {
                            let p = (delta + wave as f32 * 0.5) % 1.0;
                            let y_mid = cy + (p * 2.0 - 1.0) * travel * dir_sign;
                            let env = (p * std::f32::consts::PI).sin().powf(0.85);
                            draw_chev(window, y_mid, 0.96 * env, 0.92 + 0.12 * env);
                        }
                    }
                }
                GestureVisualKind::Click => {
                    let scale = if is_large { 1.85 } else { 1.0 };
                    let mw = 14.8 * scale;
                    let mh = 22.8 * scale;
                    let shift_x = match spec.edge {
                        GestureEdge::Left => 2.2 * scale,
                        GestureEdge::Right => -2.2 * scale,
                        _ => 0.0,
                    };
                    let ox = x0 + w * 0.30 - mw * 0.5 + shift_x;
                    let oy = y0 + (h - mh) * 0.5;
                    paint_sleek_mouse_glyph(
                        window,
                        ox,
                        oy,
                        scale,
                        spec.trigger_button,
                        spec.edge,
                        0.0,
                        primary,
                        pal,
                    );

                    let cx_p = x0 + w * 0.70 + shift_x * 0.4;
                    let cy_p = y0 + h * 0.5;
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
        .w(px(opts.width))
        .h(px(opts.height))
        .flex_shrink_0()
        .rounded(px(if is_large { 12.0 } else { R_CONTROL + 1.0 }))
        .bg(well_bg)
        .border_1()
        .border_color(border_col)
        .overflow_hidden();

    if opts.animate {
        let anim_spec = spec;
        div().flex_shrink_0().child(stage_box.with_animation(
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
        ))
    } else {
        div().flex_shrink_0().child(stage_box.child(paint_gesture_canvas_frame(
            spec, 0.0, false, opts, pal,
        )))
    }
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
            assert!(x >= 9.9 && x <= 54.1);
            assert!(y >= 7.9 && y <= 32.1);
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
}

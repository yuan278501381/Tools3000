// ─────────────────────────────────────────────────────────────────────────────
// gesture_studio.rs — 鼠标手势 GPU 实时矢量动画预览引擎（对标并超越 WebView2 动效）
//
// 核心职责：
//   1. 精确解析 C++ GestureEngine 规范化手势编码（四边缘 / 按键 / 修饰键 / 8 方向 / 滚轮 / 单击）；
//   2. 使用 GPUI 原生 GPU PathBuilder 实时绘制丝滑 60~144FPS 手势生长动画：
//      - 方向折线：底层淡轨道 + 动态生长主色轨迹 + 起点鼠标按键指示器 + 沿轨滑动矢量鼠标光标；
//      - 滚轮手势：矢量圆角鼠标轮廓 + 上/下呼吸流动双雪弗龙箭头；
//      - 单击手势：矢量圆角鼠标轮廓 + 同心扩散脉冲水波纹；
//      - 屏幕四边缘手势：画布对应侧边主色高光条 + 紧凑边缘微徽标。
// ─────────────────────────────────────────────────────────────────────────────

use std::time::Duration;

use gpui_kit::component::animation::ease_out_cubic;
use gpui_kit::component::{h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    canvas, div, hsla, point, px, rgb, Animation, AnimationExt as _, Bounds, Div, ElementId,
    FontWeight, Hsla, IntoElement, ParentElement as _, PathBuilder, Pixels, Styled as _, Window,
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

impl GestureEdge {
    pub fn label_zh(self) -> Option<&'static str> {
        match self {
            Self::None => None,
            Self::Top => Some("上边缘"),
            Self::Bottom => Some("下边缘"),
            Self::Left => Some("左边缘"),
            Self::Right => Some("右边缘"),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GestureTriggerBtn {
    Right,
    Left,
    Middle,
    X1,
    X2,
}

impl GestureTriggerBtn {
    pub fn short_label_zh(self) -> &'static str {
        match self {
            Self::Right => "右键",
            Self::Left => "左键",
            Self::Middle => "中键",
            Self::X1 => "侧键X1",
            Self::X2 => "侧键X2",
        }
    }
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

fn dir_vector(token: &str) -> Option<(f32, f32)> {
    match token {
        "R" => Some((1.0, 0.0)),
        "L" => Some((-1.0, 0.0)),
        "U" => Some((0.0, -1.0)),
        "D" => Some((0.0, 1.0)),
        "UR" | "RU" => Some((0.7071, -0.7071)),
        "UL" | "LU" => Some((-0.7071, -0.7071)),
        "DR" | "RD" => Some((0.7071, 0.7071)),
        "DL" | "LD" => Some((-0.7071, 0.7071)),
        _ => None,
    }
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
            "right" | "rbtn" => trigger_button = GestureTriggerBtn::Right,
            "left" | "lbtn" => trigger_button = GestureTriggerBtn::Left,
            "middle" | "mbtn" => trigger_button = GestureTriggerBtn::Middle,
            "x1" | "xbutton1" => trigger_button = GestureTriggerBtn::X1,
            "x2" | "xbutton2" => trigger_button = GestureTriggerBtn::X2,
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
            let mut pts: Vec<(f32, f32)> = vec![(0.0, 0.0)];
            let mut cx = 0.0f32;
            let mut cy = 0.0f32;
            for seg in bare_upper.split('-').filter(|s| !s.is_empty()) {
                if let Some((dx, dy)) = dir_vector(seg) {
                    cx += dx;
                    cy += dy;
                    pts.push((cx, cy));
                }
            }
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

/// 将任意归一化方向点序列等比缩放并居中到 `(width, height)` 的安全绘制框内
pub fn fit_polyline_to_box(
    pts: &[(f32, f32)],
    width: f32,
    height: f32,
    pad_x: f32,
    pad_y: f32,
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
    let avail_w = (width - pad_x * 2.0).max(8.0);
    let avail_h = (height - pad_y * 2.0).max(8.0);
    let scale = (avail_w / raw_w).min(avail_h / raw_h);
    let off_x = (width - raw_w * scale) * 0.5 - min_x * scale;
    let off_y = (height - raw_h * scale) * 0.5 - min_y * scale;
    pts.iter()
        .map(|&(x, y)| (x * scale + off_x, y * scale + off_y))
        .collect()
}

/// 按弧长进度 `progress ∈ [0, 1]` 截取折线前缀，并返回 `(截取点集, 前沿坐标)`
pub fn sample_polyline_progress(pts: &[(f32, f32)], progress: f32) -> (Vec<(f32, f32)>, (f32, f32)) {
    if pts.is_empty() {
        return (Vec::new(), (0.0, 0.0));
    }
    if pts.len() == 1 {
        return (pts.to_vec(), pts[0]);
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
        return (pts.to_vec(), *pts.last().unwrap());
    }

    let target = total_len * p;
    let mut acc = 0.0f32;
    let mut out = vec![pts[0]];
    for (i, &l) in seg_lens.iter().enumerate() {
        if acc + l >= target || i + 1 == seg_lens.len() {
            let local_t = if l > 1e-4 {
                ((target - acc) / l).clamp(0.0, 1.0)
            } else {
                1.0
            };
            let tip = (
                pts[i].0 + (pts[i + 1].0 - pts[i].0) * local_t,
                pts[i].1 + (pts[i + 1].1 - pts[i].1) * local_t,
            );
            out.push(tip);
            return (out, tip);
        }
        acc += l;
        out.push(pts[i + 1]);
    }
    (out, *pts.last().unwrap())
}

fn paint_circle(window: &mut Window, cx: f32, cy: f32, r: f32, color: Hsla) {
    let mut pb = PathBuilder::fill();
    const STEPS: usize = 20;
    for i in 0..STEPS {
        let a = (i as f32 / STEPS as f32) * std::f32::consts::TAU;
        let pt = point(px(cx + r * a.cos()), px(cy + r * a.sin()));
        if i == 0 {
            pb.move_to(pt);
        } else {
            pb.line_to(pt);
        }
    }
    pb.close();
    if let Ok(path) = pb.build() {
        window.paint_path(path, color);
    }
}

fn paint_ring(window: &mut Window, cx: f32, cy: f32, r: f32, stroke_w: f32, color: Hsla) {
    let mut pb = PathBuilder::stroke(px(stroke_w));
    const STEPS: usize = 24;
    for i in 0..=STEPS {
        let a = (i as f32 / STEPS as f32) * std::f32::consts::TAU;
        let pt = point(px(cx + r * a.cos()), px(cy + r * a.sin()));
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

fn paint_rect_fill(window: &mut Window, x: f32, y: f32, w: f32, h: f32, color: Hsla) {
    let mut pb = PathBuilder::fill();
    pb.move_to(point(px(x), px(y)));
    pb.line_to(point(px(x + w), px(y)));
    pb.line_to(point(px(x + w), px(y + h)));
    pb.line_to(point(px(x), px(y + h)));
    pb.close();
    if let Ok(path) = pb.build() {
        window.paint_path(path, color);
    }
}

fn paint_edge_glow_bar(
    window: &mut Window,
    edge: GestureEdge,
    x0: f32,
    y0: f32,
    w: f32,
    h: f32,
    accent: Hsla,
) {
    let thick = (h * 0.085).clamp(2.4, 3.8);
    let inset = 4.0;
    match edge {
        GestureEdge::None => {}
        GestureEdge::Top => {
            paint_rect_fill(window, x0 + inset, y0 + 1.5, (w - inset * 2.0).max(6.0), thick, accent);
        }
        GestureEdge::Bottom => {
            paint_rect_fill(
                window,
                x0 + inset,
                y0 + h - thick - 1.5,
                (w - inset * 2.0).max(6.0),
                thick,
                accent,
            );
        }
        GestureEdge::Left => {
            paint_rect_fill(window, x0 + 1.5, y0 + inset, thick, (h - inset * 2.0).max(6.0), accent);
        }
        GestureEdge::Right => {
            paint_rect_fill(
                window,
                x0 + w - thick - 1.5,
                y0 + inset,
                thick,
                (h - inset * 2.0).max(6.0),
                accent,
            );
        }
    }
}

/// 绘制高精度矢量小鼠标轮廓（专用于滚轮与单击类手势）
fn paint_mini_mouse_glyph(
    window: &mut Window,
    ox: f32,
    oy: f32,
    scale: f32,
    trigger: GestureTriggerBtn,
    edge: GestureEdge,
    pal: GpuiPalette,
) {
    let mw = 16.0 * scale;
    let mh = 23.0 * scale;
    let mx = ox;
    let my = oy;
    let body_stroke = if pal.dark {
        hsla(0.0, 0.0, 1.0, 0.42)
    } else {
        hsla(0.0, 0.0, 0.0, 0.34)
    };
    let body_fill = if pal.dark {
        hsla(0.0, 0.0, 1.0, 0.06)
    } else {
        Hsla::from(rgb(0xFFFFFF))
    };

    // 圆角鼠标主体（八边形近似光滑胶囊）
    let r = (mw * 0.44).min(mh * 0.34);
    let outline_pts = [
        (mx + r, my),
        (mx + mw - r, my),
        (mx + mw, my + r),
        (mx + mw, my + mh - r),
        (mx + mw - r, my + mh),
        (mx + r, my + mh),
        (mx, my + mh - r),
        (mx, my + r),
    ];
    let mut fill_pb = PathBuilder::fill();
    for (i, &(px_v, py_v)) in outline_pts.iter().enumerate() {
        let pt = point(px(px_v), px(py_v));
        if i == 0 {
            fill_pb.move_to(pt);
        } else {
            fill_pb.line_to(pt);
        }
    }
    fill_pb.close();
    if let Ok(path) = fill_pb.build() {
        window.paint_path(path, body_fill);
    }

    // 按键区域淡高亮（右键 / 左键 / 中键）
    let tint = hex_alpha(pal.accent_hex, if pal.dark { 0x62 } else { 0x42 });
    let split_y = my + mh * 0.44;
    if trigger == GestureTriggerBtn::Right && edge == GestureEdge::None {
        paint_rect_fill(window, mx + mw * 0.5, my + 1.5, mw * 0.45, split_y - my - 1.5, tint);
    } else if trigger == GestureTriggerBtn::Left {
        paint_rect_fill(window, mx + 1.5, my + 1.5, mw * 0.45, split_y - my - 1.5, tint);
    }

    // 鼠标轮廓描边
    let mut stroke_pb = PathBuilder::stroke(px((1.35 * scale).clamp(1.2, 2.0)));
    for (i, &(px_v, py_v)) in outline_pts.iter().enumerate() {
        let pt = point(px(px_v), px(py_v));
        if i == 0 {
            stroke_pb.move_to(pt);
        } else {
            stroke_pb.line_to(pt);
        }
    }
    stroke_pb.line_to(point(px(outline_pts[0].0), px(outline_pts[0].1)));
    if let Ok(path) = stroke_pb.build() {
        window.paint_path(path, body_stroke);
    }

    // 中缝细线 + 滚轮高亮块
    let mut seam = PathBuilder::stroke(px((1.0 * scale).clamp(0.9, 1.4)));
    seam.move_to(point(px(mx + mw * 0.5), px(my + 1.0)));
    seam.line_to(point(px(mx + mw * 0.5), px(split_y)));
    if let Ok(path) = seam.build() {
        window.paint_path(path, body_stroke);
    }
    let roller_w = (3.2 * scale).max(2.6);
    let roller_h = (6.6 * scale).max(5.0);
    let roller_col = if trigger == GestureTriggerBtn::Middle {
        pal.accent
    } else {
        pal.accent_text
    };
    paint_rect_fill(
        window,
        mx + (mw - roller_w) * 0.5,
        my + mh * 0.16,
        roller_w,
        roller_h,
        roller_col,
    );
}

/// 绘制沿手势轨迹滑行的精美矢量小鼠标光标（白色主体 + 深色精描边，1:1 复刻 WebView2）
fn paint_cursor_pointer(window: &mut Window, tip_x: f32, tip_y: f32, scale: f32) {
    let raw: &[(f32, f32)] = &[
        (0.0, 0.0),
        (0.0, 9.2),
        (2.3, 7.0),
        (4.3, 10.8),
        (5.7, 10.0),
        (3.7, 6.2),
        (6.6, 6.2),
    ];
    let mut fill_pb = PathBuilder::fill();
    let mut stroke_pb = PathBuilder::stroke(px((1.05 * scale).clamp(0.9, 1.4)));
    for (i, &(dx, dy)) in raw.iter().enumerate() {
        let pt = point(px(tip_x + dx * scale), px(tip_y + dy * scale));
        if i == 0 {
            fill_pb.move_to(pt);
            stroke_pb.move_to(pt);
        } else {
            fill_pb.line_to(pt);
            stroke_pb.line_to(pt);
        }
    }
    fill_pb.close();
    stroke_pb.line_to(point(px(tip_x), px(tip_y)));
    if let Ok(path) = fill_pb.build() {
        window.paint_path(path, Hsla::from(rgb(0xFFFFFF)));
    }
    if let Ok(path) = stroke_pb.build() {
        window.paint_path(path, Hsla::from(rgb(0x1E293B)));
    }
}

fn paint_gesture_canvas_frame(
    spec: GestureVisualSpec,
    delta: f32,
    width: f32,
    _height: f32,
    pal: GpuiPalette,
) -> impl IntoElement {
    let is_large = width >= 120.0;
    canvas(
        |_bounds, _w, _cx| (),
        move |bounds: Bounds<Pixels>, _, window, _cx| {
            let x0 = f32::from(bounds.origin.x);
            let y0 = f32::from(bounds.origin.y);
            let w = f32::from(bounds.size.width).max(16.0);
            let h = f32::from(bounds.size.height).max(16.0);

            paint_edge_glow_bar(window, spec.edge, x0, y0, w, h, pal.accent);

            match &spec.kind {
                GestureVisualKind::Stroke(raw_pts) => {
                    let pad_x = if is_large { 26.0 } else { 11.0 };
                    let pad_y = if is_large { 18.0 } else { 9.0 };
                    let fitted = fit_polyline_to_box(raw_pts, w, h, pad_x, pad_y);
                    if fitted.len() < 2 {
                        return;
                    }

                    // 1. 底层淡轨迹参考线
                    let track_w = if is_large { 4.2 } else { 2.8 };
                    let track_col = hex_alpha(pal.accent_hex, if pal.dark { 0x36 } else { 0x26 });
                    let mut track_pb = PathBuilder::stroke(px(track_w));
                    for (i, &(px_v, py_v)) in fitted.iter().enumerate() {
                        let pt = point(px(x0 + px_v), px(y0 + py_v));
                        if i == 0 {
                            track_pb.move_to(pt);
                        } else {
                            track_pb.line_to(pt);
                        }
                    }
                    if let Ok(path) = track_pb.build() {
                        window.paint_path(path, track_col);
                    }

                    // 2. 动态生长的主色轨迹（0.0..0.72 生长，0.72..1.00 停顿展示终点光晕）
                    let draw_t = if delta < 0.72 {
                        ease_out_cubic(delta / 0.72)
                    } else {
                        1.0
                    };
                    let (active_pts, tip) = sample_polyline_progress(&fitted, draw_t);
                    if active_pts.len() >= 2 {
                        let stroke_w = if is_large { 3.2 } else { 2.2 };
                        let mut active_pb = PathBuilder::stroke(px(stroke_w));
                        for (i, &(px_v, py_v)) in active_pts.iter().enumerate() {
                            let pt = point(px(x0 + px_v), px(y0 + py_v));
                            if i == 0 {
                                active_pb.move_to(pt);
                            } else {
                                active_pb.line_to(pt);
                            }
                        }
                        if let Ok(path) = active_pb.build() {
                            window.paint_path(path, pal.accent);
                        }
                    }

                    // 3. 起点按键微指示器（右键/左键/中键/侧键视觉区分）
                    let start = fitted[0];
                    let sx = x0 + start.0;
                    let sy = y0 + start.1;
                    let sr = if is_large { 5.2 } else { 3.6 };
                    let start_bg = if pal.dark {
                        Hsla::from(rgb(0x1E2536))
                    } else {
                        Hsla::from(rgb(0xFFFFFF))
                    };
                    paint_circle(window, sx, sy, sr, start_bg);
                    paint_ring(window, sx, sy, sr, 1.3, pal.accent);
                    match spec.trigger_button {
                        GestureTriggerBtn::Right => {
                            paint_rect_fill(window, sx, sy - sr * 0.65, sr * 0.7, sr * 1.3, pal.accent);
                        }
                        GestureTriggerBtn::Left => {
                            paint_rect_fill(
                                window,
                                sx - sr * 0.7,
                                sy - sr * 0.65,
                                sr * 0.7,
                                sr * 1.3,
                                pal.accent,
                            );
                        }
                        GestureTriggerBtn::Middle => {
                            paint_rect_fill(
                                window,
                                sx - sr * 0.28,
                                sy - sr * 0.75,
                                sr * 0.56,
                                sr * 1.5,
                                pal.accent,
                            );
                        }
                        GestureTriggerBtn::X1 | GestureTriggerBtn::X2 => {
                            paint_circle(window, sx, sy, sr * 0.55, pal.accent);
                        }
                    }

                    // 4. 终点脉冲柔光（停顿阶段） + 沿轨迹滑行的矢量鼠标小箭头
                    let tx = x0 + tip.0;
                    let ty = y0 + tip.1;
                    if delta >= 0.72 {
                        let tail = ((delta - 0.72) / 0.28).clamp(0.0, 1.0);
                        let pulse_r = (if is_large { 7.0 } else { 4.5 }) + tail * (if is_large { 8.0 } else { 4.5 });
                        let alpha = ((1.0 - tail) * 0.45 * 255.0) as u8;
                        paint_ring(window, tx, ty, pulse_r, 1.4, hex_alpha(pal.accent_hex, alpha));
                    }
                    paint_cursor_pointer(window, tx, ty, if is_large { 1.18 } else { 0.9 });
                }
                GestureVisualKind::Wheel { up } => {
                    let scale = if is_large { 1.8 } else { 1.0 };
                    let mw = 16.0 * scale;
                    let mh = 23.0 * scale;
                    let ox = x0 + w * 0.24 - mw * 0.5;
                    let oy = y0 + (h - mh) * 0.5;
                    paint_mini_mouse_glyph(window, ox, oy, scale, spec.trigger_button, spec.edge, pal);

                    // 右侧双雪弗龙动态滚动箭头
                    let ax = x0 + w * 0.69;
                    let cy = y0 + h * 0.5;
                    let arm = 5.5 * scale;
                    let gap = 5.5 * scale;
                    let shift = (delta * 2.0 - 1.0) * 2.8 * scale * if *up { -1.0 } else { 1.0 };
                    let draw_chev = |window: &mut Window, y_center: f32, col: Hsla| {
                        let mut pb = PathBuilder::stroke(px((2.0 * scale).clamp(1.7, 3.0)));
                        let tip_off = if *up { -arm * 0.62 } else { arm * 0.62 };
                        pb.move_to(point(px(ax - arm), px(y_center - tip_off)));
                        pb.line_to(point(px(ax), px(y_center + tip_off)));
                        pb.line_to(point(px(ax + arm), px(y_center - tip_off)));
                        if let Ok(path) = pb.build() {
                            window.paint_path(path, col);
                        }
                    };
                    let phase_a = (0.38 + 0.62 * (delta * std::f32::consts::TAU).sin().abs()) * 255.0;
                    let phase_b = (0.38 + 0.62 * ((delta + 0.35) * std::f32::consts::TAU).sin().abs()) * 255.0;
                    draw_chev(
                        window,
                        cy - gap * 0.5 + shift,
                        hex_alpha(pal.accent_hex, phase_a as u8),
                    );
                    draw_chev(
                        window,
                        cy + gap * 0.5 + shift,
                        hex_alpha(pal.accent_hex, phase_b as u8),
                    );
                }
                GestureVisualKind::Click => {
                    let scale = if is_large { 1.8 } else { 1.0 };
                    let mw = 16.0 * scale;
                    let mh = 23.0 * scale;
                    let ox = x0 + w * 0.26 - mw * 0.5;
                    let oy = y0 + (h - mh) * 0.5;
                    paint_mini_mouse_glyph(window, ox, oy, scale, spec.trigger_button, spec.edge, pal);

                    // 右侧脉冲同心单击波纹
                    let cx_p = x0 + w * 0.69;
                    let cy_p = y0 + h * 0.5;
                    let r1 = (3.0 + delta * 8.5) * scale;
                    let r2 = (3.0 + ((delta + 0.5) % 1.0) * 8.5) * scale;
                    let a1 = ((1.0 - delta) * 0.72 * 255.0) as u8;
                    let a2 = ((1.0 - ((delta + 0.5) % 1.0)) * 0.72 * 255.0) as u8;
                    paint_ring(window, cx_p, cy_p, r1, (1.4 * scale).min(2.2), hex_alpha(pal.accent_hex, a1));
                    paint_ring(window, cx_p, cy_p, r2, (1.4 * scale).min(2.2), hex_alpha(pal.accent_hex, a2));
                    paint_circle(window, cx_p, cy_p, 2.4 * scale, pal.accent);
                }
                GestureVisualKind::Empty => {
                    let cx_p = x0 + w * 0.5;
                    let cy_p = y0 + h * 0.5;
                    let r = (12.0 + 4.0 * (delta * std::f32::consts::TAU).sin().abs()).min(h * 0.34);
                    paint_ring(
                        window,
                        cx_p,
                        cy_p,
                        r,
                        1.4,
                        hex_alpha(pal.accent_hex, if pal.dark { 0x48 } else { 0x35 }),
                    );
                    paint_circle(window, cx_p, cy_p, 3.0, pal.accent);
                }
            }
        },
    )
    .size_full()
}

/// 渲染带 GPU 实时生长/流动动画的手势微缩预览卡（供列表行左侧、编辑器大舞台与 9 方向教学卡通用）
pub fn render_gesture_stroke_preview(
    id: impl Into<ElementId>,
    code: &str,
    width: f32,
    height: f32,
    animate: bool,
    pal: GpuiPalette,
) -> Div {
    let spec = parse_gesture_visual_spec(code);
    let edge_label = spec.edge.label_zh();
    let well_bg = if pal.dark {
        Hsla::from(rgb(0x161A24))
    } else {
        Hsla::from(rgb(0xF3F6FB))
    };

    let stage_box = div()
        .w(px(width))
        .h(px(height))
        .flex_shrink_0()
        .rounded(px(if width >= 120.0 { 11.0 } else { R_CONTROL }))
        .bg(well_bg)
        .border_1()
        .border_color(if spec.edge != GestureEdge::None {
            pal.accent_border
        } else {
            pal.border_subtle
        })
        .overflow_hidden();

    let animated_stage = if animate {
        let anim_spec = spec.clone();
        stage_box
            .with_animation(
                id,
                Animation::new(Duration::from_millis(1900)).repeat(),
                move |box_el, delta| {
                    box_el.child(paint_gesture_canvas_frame(
                        anim_spec.clone(),
                        delta,
                        width,
                        height,
                        pal,
                    ))
                },
            )
            .into_any_element()
    } else {
        stage_box
            .child(paint_gesture_canvas_frame(spec.clone(), 0.78, width, height, pal))
            .into_any_element()
    };

    v_flex()
        .flex_shrink_0()
        .items_center()
        .gap(px(3.0))
        .child(animated_stage)
        .when(
            edge_label.is_some()
                || spec.trigger_button != GestureTriggerBtn::Right
                || !spec.modifiers.is_empty(),
            |col| {
                let mut parts: Vec<&str> = Vec::new();
                if let Some(el) = edge_label {
                    parts.push(el);
                }
                for m in &spec.modifiers {
                    parts.push(m);
                }
                if spec.trigger_button != GestureTriggerBtn::Right {
                    parts.push(spec.trigger_button.short_label_zh());
                }
                col.child(
                    h_flex()
                        .px(px(5.5))
                        .py(px(1.0))
                        .rounded(px(99.0))
                        .bg(pal.accent_soft)
                        .border_1()
                        .border_color(pal.accent_border)
                        .child(
                            div()
                                .text_size(px(11.8))
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(pal.accent_text)
                                .whitespace_nowrap()
                                .child(parts.join(" · ")),
                        ),
                )
            },
        )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn gesture_visual_spec_parses_strokes_edges_wheels_clicks_and_modifiers() {
        let s1 = parse_gesture_visual_spec("D-R");
        assert_eq!(s1.edge, GestureEdge::None);
        assert_eq!(s1.trigger_button, GestureTriggerBtn::Right);
        assert!(matches!(s1.kind, GestureVisualKind::Stroke(ref pts) if pts.len() == 3));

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
    fn polyline_fit_and_progress_sampling_stays_within_safe_bounds() {
        let pts = vec![(0.0, 0.0), (0.0, 1.0), (1.0, 1.0)];
        let fitted = fit_polyline_to_box(&pts, 68.0, 42.0, 10.0, 8.0);
        assert_eq!(fitted.len(), 3);
        for &(x, y) in &fitted {
            assert!(x >= 9.9 && x <= 58.1);
            assert!(y >= 7.9 && y <= 34.1);
        }
        let (mid_pts, tip) = sample_polyline_progress(&fitted, 0.5);
        assert!(mid_pts.len() >= 2);
        assert!((tip.0 - fitted[1].0).abs() < 0.2);
        assert!((tip.1 - fitted[1].1).abs() < 0.2);
    }
}

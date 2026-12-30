//! 屏幕实时画图/标注子系统 (`ScreenAnnotatorOverlay`)：矢量状态机、激光笔淡出、文本编辑与电影缩放桥接。
//!
//! 完整承载 `ScreenAnnotatorTypes.h` / `ScreenAnnotatorTextEditor.h` / `ScreenAnnotatorZoomBridge.cpp` 全部纯算法不变量：
//! - 8 大笔刷工具（画笔/荧光笔/直线/精工箭头/矩形/椭圆/文本备注/对象级橡皮擦）、6 款演示色、Shift 几何约束；
//! - Catmull-Rom 平滑贝塞尔、数位板压感笔锋、对象级橡皮擦解析命中、128 步可逆撤销/重做栈；
//! - 文本备注编辑缓冲（多行、选区、按词删除、IME 组合串展示、智能高反差描边色）；
//! - FocusAssistAvoidance (`vw - 1, vh - 1`) 画布几何与穿透态双击 Esc 450ms 逃生门控；
//! - Issue `#164` 电影放大态 `Alt + 左键` 瞬态激光画圈与 2.5s 驻留 + 350ms 淡出桥接。

use serde::{Deserialize, Serialize};
use t3k_graphics::{ColorF, RectF, RectI};

use crate::cinema_zoom::CinemaZoomEngine;

pub const DEFAULT_SCREEN_ANNOTATOR_HOTKEY: &str = "Ctrl+Alt+D";
pub const MIN_STROKE_WIDTH: f32 = 2.0;
pub const MAX_STROKE_WIDTH: f32 = 24.0;
pub const DEFAULT_STROKE_WIDTH: f32 = 4.0;
pub const MIN_FONT_SIZE: f32 = 14.0;
pub const MAX_FONT_SIZE: f32 = 72.0;
pub const DEFAULT_FONT_SIZE: f32 = 26.0;
pub const DEFAULT_HIGHLIGHTER_OPACITY: f32 = 0.36;
pub const MIN_HIGHLIGHTER_OPACITY: f32 = 0.15;
pub const MAX_HIGHLIGHTER_OPACITY: f32 = 0.75;
pub const HIGHLIGHTER_WIDTH_FACTOR: f32 = 3.2;

pub const PRESSURE_MIN_FACTOR: f32 = 0.45;
pub const PRESSURE_MAX_FACTOR: f32 = 1.65;
pub const MAX_PEN_PRESSURE_RAW: f32 = 1024.0;
pub const PRESSURE_SMOOTH_ALPHA: f32 = 0.35;

pub const MAX_HISTORY_DEPTH: usize = 128;
pub const MAX_STROKE_POINTS: usize = 16_384;
pub const MAX_TEXT_CHARS: usize = 2_000;
pub const DOUBLE_ESCAPE_WINDOW_MS: u64 = 450;

pub const ZOOM_LASER_HOLD_MS: u64 = 2_500;
pub const ZOOM_LASER_FADE_MS: u64 = 350;
pub const MAX_ZOOM_LASER_STROKES: usize = 32;

pub const EX_LAYERED_BIT: u64 = 0x0008_0000;
pub const EX_TRANSPARENT_BIT: u64 = 0x0000_0020;
pub const EX_NOACTIVATE_BIT: u64 = 0x0800_0000;

/// 画板 8 大工具枚举。
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AnnotatorTool {
    #[default]
    Pen = 0,
    Highlighter = 1,
    Line = 2,
    Arrow = 3,
    Rect = 4,
    Ellipse = 5,
    Text = 6,
    Eraser = 7,
}

impl AnnotatorTool {
    pub const COUNT: usize = 8;

    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Pen => "pen",
            Self::Highlighter => "highlighter",
            Self::Line => "line",
            Self::Arrow => "arrow",
            Self::Rect => "rect",
            Self::Ellipse => "ellipse",
            Self::Text => "text",
            Self::Eraser => "eraser",
        }
    }

    pub fn parse(raw: &str) -> Self {
        match raw.trim().to_ascii_lowercase().as_str() {
            "highlighter" => Self::Highlighter,
            "line" => Self::Line,
            "arrow" => Self::Arrow,
            "rect" | "rectangle" => Self::Rect,
            "ellipse" | "circle" => Self::Ellipse,
            "text" | "text_note" => Self::Text,
            "eraser" => Self::Eraser,
            _ => Self::Pen,
        }
    }

    pub const fn from_shortcut_vk(vk: u32) -> Option<Self> {
        match vk {
            0x31 | 0x61 => Some(Self::Pen),
            0x32 | 0x62 => Some(Self::Highlighter),
            0x33 | 0x63 => Some(Self::Line),
            0x34 | 0x64 => Some(Self::Arrow),
            0x35 | 0x65 => Some(Self::Rect),
            0x36 | 0x66 => Some(Self::Ellipse),
            0x37 | 0x67 | 0x54 => Some(Self::Text),
            0x38 | 0x68 => Some(Self::Eraser),
            _ => None,
        }
    }
}

/// 画板运行态枚举。
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AnnotatorMode {
    #[default]
    Inactive,
    Drawing,
    Passthrough,
}

/// 屏幕标注持久化设置（对齐 `/screenAnnotator/*`）。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ScreenAnnotatorSettings {
    pub enabled: bool,
    pub default_tool: String,
    pub default_color: String,
    pub default_stroke_width: f32,
    pub default_font_size: f32,
    pub highlighter_opacity: f32,
    pub exit_behavior: String,
    pub enable_pen_pressure: bool,
    pub show_toolbar: bool,
}

impl Default for ScreenAnnotatorSettings {
    fn default() -> Self {
        Self {
            enabled: true,
            default_tool: "pen".to_string(),
            default_color: "#EF4444".to_string(),
            default_stroke_width: DEFAULT_STROKE_WIDTH,
            default_font_size: DEFAULT_FONT_SIZE,
            highlighter_opacity: DEFAULT_HIGHLIGHTER_OPACITY,
            exit_behavior: "clear".to_string(),
            enable_pen_pressure: true,
            show_toolbar: true,
        }
    }
}

impl ScreenAnnotatorSettings {
    pub fn normalized(&self) -> Self {
        let mut s = self.clone();
        let tool = AnnotatorTool::parse(&s.default_tool);
        s.default_tool = if tool == AnnotatorTool::Eraser {
            "pen".to_string()
        } else {
            tool.as_str().to_string()
        };
        s.default_color = normalize_annotator_hex_color(&s.default_color, "#EF4444");
        s.default_stroke_width = clamp_stroke_width(s.default_stroke_width);
        s.default_font_size = clamp_font_size(s.default_font_size);
        s.highlighter_opacity = if s.highlighter_opacity.is_finite() {
            s.highlighter_opacity
                .clamp(MIN_HIGHLIGHTER_OPACITY, MAX_HIGHLIGHTER_OPACITY)
        } else {
            DEFAULT_HIGHLIGHTER_OPACITY
        };
        if s.exit_behavior != "keep" {
            s.exit_behavior = "clear".to_string();
        }
        s
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct AnnotatorColorPreset {
    pub hex: &'static str,
    pub shortcut_key: char,
    pub rgb: [u8; 3],
}

pub const ANNOTATOR_COLOR_PALETTE: [AnnotatorColorPreset; 6] = [
    AnnotatorColorPreset {
        hex: "#EF4444",
        shortcut_key: 'R',
        rgb: [0xEF, 0x44, 0x44],
    },
    AnnotatorColorPreset {
        hex: "#3B82F6",
        shortcut_key: 'B',
        rgb: [0x3B, 0x82, 0xF6],
    },
    AnnotatorColorPreset {
        hex: "#FACC15",
        shortcut_key: 'Y',
        rgb: [0xFA, 0xCC, 0x15],
    },
    AnnotatorColorPreset {
        hex: "#10B981",
        shortcut_key: 'G',
        rgb: [0x10, 0xB9, 0x81],
    },
    AnnotatorColorPreset {
        hex: "#F97316",
        shortcut_key: 'O',
        rgb: [0xF9, 0x73, 0x16],
    },
    AnnotatorColorPreset {
        hex: "#FFFFFF",
        shortcut_key: 'W',
        rgb: [0xFF, 0xFF, 0xFF],
    },
];

#[derive(Debug, Clone, Copy, Default, PartialEq, Serialize, Deserialize)]
pub struct AnnotatorPoint {
    pub x: f32,
    pub y: f32,
    pub pressure: f32,
}

impl AnnotatorPoint {
    pub const fn new(x: f32, y: f32, pressure: f32) -> Self {
        Self { x, y, pressure }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct AnnotatorStroke {
    pub id: u64,
    pub tool: AnnotatorTool,
    pub color: ColorF,
    pub stroke_width: f32,
    pub font_size: f32,
    pub variable_width: bool,
    pub points: Vec<AnnotatorPoint>,
    pub text: String,
}

impl Default for AnnotatorStroke {
    fn default() -> Self {
        Self {
            id: 0,
            tool: AnnotatorTool::Pen,
            color: ColorF::from_hex(0xEF4444, 1.0),
            stroke_width: DEFAULT_STROKE_WIDTH,
            font_size: DEFAULT_FONT_SIZE,
            variable_width: false,
            points: Vec::new(),
            text: String::new(),
        }
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct AnnotatorCubicSegment {
    pub p0: AnnotatorPoint,
    pub c1: AnnotatorPoint,
    pub c2: AnnotatorPoint,
    pub p1: AnnotatorPoint,
}

#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct AnnotatorArrowGeometry {
    pub valid: bool,
    pub shaft_start: AnnotatorPoint,
    pub shaft_end: AnnotatorPoint,
    pub tip: AnnotatorPoint,
    pub left_wing: AnnotatorPoint,
    pub notch: AnnotatorPoint,
    pub right_wing: AnnotatorPoint,
}

pub fn parse_annotator_hex_color(hex: &str, alpha: f32) -> Option<ColorF> {
    let trimmed = hex.trim();
    let stripped = trimmed.strip_prefix('#').unwrap_or(trimmed);
    if stripped.len() != 6 || !stripped.bytes().all(|b| b.is_ascii_hexdigit()) {
        return None;
    }
    let val = u32::from_str_radix(stripped, 16).ok()?;
    Some(ColorF::from_hex(val, alpha.clamp(0.0, 1.0)))
}

pub fn normalize_annotator_hex_color(raw: &str, fallback: &str) -> String {
    let Some(c) = parse_annotator_hex_color(raw, 1.0) else {
        return fallback.to_string();
    };
    let r = (c.r * 255.0).round().clamp(0.0, 255.0) as u8;
    let g = (c.g * 255.0).round().clamp(0.0, 255.0) as u8;
    let b = (c.b * 255.0).round().clamp(0.0, 255.0) as u8;
    format!("#{r:02X}{g:02X}{b:02X}")
}

pub fn resolve_annotator_color(hex: &str, alpha: f32) -> ColorF {
    parse_annotator_hex_color(hex, alpha).unwrap_or_else(|| {
        let p = ANNOTATOR_COLOR_PALETTE[0].rgb;
        ColorF::rgb_u8(p[0], p[1], p[2], alpha.clamp(0.0, 1.0))
    })
}

pub fn clamp_stroke_width(width: f32) -> f32 {
    if !width.is_finite() {
        return DEFAULT_STROKE_WIDTH;
    }
    width.clamp(MIN_STROKE_WIDTH, MAX_STROKE_WIDTH)
}

pub fn clamp_font_size(font_size: f32) -> f32 {
    if !font_size.is_finite() {
        return DEFAULT_FONT_SIZE;
    }
    font_size.round().clamp(MIN_FONT_SIZE, MAX_FONT_SIZE)
}

pub fn normalize_pen_pressure_raw(raw_pressure: u32) -> f32 {
    ((raw_pressure as f32) / MAX_PEN_PRESSURE_RAW).clamp(0.0, 1.0)
}

pub fn smooth_pen_pressure(prev: f32, curr: f32, alpha: f32) -> f32 {
    let a = alpha.clamp(0.05, 1.0);
    let p0 = prev.clamp(0.0, 1.0);
    let p1 = curr.clamp(0.0, 1.0);
    p0 + (p1 - p0) * a
}

pub fn compute_pressure_stroke_width(base_width: f32, pressure: f32, active: bool) -> f32 {
    let base = clamp_stroke_width(base_width);
    if !active {
        return base;
    }
    let p = pressure.clamp(0.0, 1.0);
    let curved = p.powf(0.85);
    let factor = PRESSURE_MIN_FACTOR + (PRESSURE_MAX_FACTOR - PRESSURE_MIN_FACTOR) * curved;
    (base * factor).clamp(1.0, MAX_STROKE_WIDTH * PRESSURE_MAX_FACTOR)
}

/// Shift 角度/等比约束（直线/箭头 45 度吸附，矩形/椭圆锁定正方形/正圆）。
pub fn constrain_shape_endpoint(
    tool: AnnotatorTool,
    start: AnnotatorPoint,
    raw_end: AnnotatorPoint,
    shift_held: bool,
) -> AnnotatorPoint {
    if !shift_held {
        return raw_end;
    }
    let dx = raw_end.x - start.x;
    let dy = raw_end.y - start.y;
    match tool {
        AnnotatorTool::Line | AnnotatorTool::Arrow => {
            let dist = dx.hypot(dy);
            if dist < 1e-4 {
                return raw_end;
            }
            let step = core::f32::consts::FRAC_PI_4;
            let snapped = (dy.atan2(dx) / step).round() * step;
            let (sin_a, cos_a) = snapped.sin_cos();
            let proj = (dx * cos_a + dy * sin_a).max(0.0);
            AnnotatorPoint::new(start.x + cos_a * proj, start.y + sin_a * proj, raw_end.pressure)
        }
        AnnotatorTool::Rect | AnnotatorTool::Ellipse => {
            let side = dx.abs().max(dy.abs());
            let sx = if dx < 0.0 { -1.0 } else { 1.0 };
            let sy = if dy < 0.0 { -1.0 } else { 1.0 };
            AnnotatorPoint::new(start.x + sx * side, start.y + sy * side, raw_end.pressure)
        }
        _ => raw_end,
    }
}

/// 现代精工锥形矢量箭头几何解析。
pub fn compute_arrow_geometry(
    start: AnnotatorPoint,
    end: AnnotatorPoint,
    stroke_width: f32,
) -> AnnotatorArrowGeometry {
    let dx = end.x - start.x;
    let dy = end.y - start.y;
    let len = dx.hypot(dy);
    if !len.is_finite() || len < 2.0 {
        return AnnotatorArrowGeometry::default();
    }
    let ux = dx / len;
    let uy = dy / len;
    let px = -uy;
    let py = ux;
    let sw = stroke_width.max(1.5);
    let head_len = (len * 0.65).min((sw * 3.8 + 8.0).clamp(14.0, 48.0));
    let head_hw = head_len * 0.44;
    let notch_off = head_len * 0.78;
    let shaft_trim = len.min(notch_off + sw * 0.15);
    let base_x = end.x - ux * head_len;
    let base_y = end.y - uy * head_len;

    AnnotatorArrowGeometry {
        valid: true,
        shaft_start: start,
        shaft_end: AnnotatorPoint::new(
            end.x - ux * shaft_trim,
            end.y - uy * shaft_trim,
            end.pressure,
        ),
        tip: end,
        left_wing: AnnotatorPoint::new(
            base_x + px * head_hw,
            base_y + py * head_hw,
            end.pressure,
        ),
        notch: AnnotatorPoint::new(
            end.x - ux * notch_off,
            end.y - uy * notch_off,
            end.pressure,
        ),
        right_wing: AnnotatorPoint::new(
            base_x - px * head_hw,
            base_y - py * head_hw,
            end.pressure,
        ),
    }
}

pub fn should_append_freehand_point(
    points: &[AnnotatorPoint],
    candidate: AnnotatorPoint,
    min_dist_px: f32,
) -> bool {
    let Some(last) = points.last() else {
        return true;
    };
    if points.len() >= MAX_STROKE_POINTS {
        return false;
    }
    let dx = candidate.x - last.x;
    let dy = candidate.y - last.y;
    dx * dx + dy * dy >= min_dist_px * min_dist_px
}

pub fn build_catmull_rom_cubic_segments(
    points: &[AnnotatorPoint],
    tension: f32,
) -> Vec<AnnotatorCubicSegment> {
    if points.len() < 2 {
        return Vec::new();
    }
    let k = tension.clamp(0.0, 1.0) / 3.0;
    let n = points.len();
    let mut segs = Vec::with_capacity(n - 1);
    for i in 0..n - 1 {
        let pm1 = if i == 0 { points[0] } else { points[i - 1] };
        let p0 = points[i];
        let p1 = points[i + 1];
        let p2 = if i + 2 < n { points[i + 2] } else { points[n - 1] };
        segs.push(AnnotatorCubicSegment {
            p0,
            c1: AnnotatorPoint::new(
                p0.x + (p1.x - pm1.x) * k,
                p0.y + (p1.y - pm1.y) * k,
                p0.pressure,
            ),
            c2: AnnotatorPoint::new(
                p1.x - (p2.x - p0.x) * k,
                p1.y - (p2.y - p0.y) * k,
                p1.pressure,
            ),
            p1,
        });
    }
    segs
}

pub fn distance_point_to_segment(px: f32, py: f32, ax: f32, ay: f32, bx: f32, by: f32) -> f32 {
    let abx = bx - ax;
    let aby = by - ay;
    let len_sq = abx * abx + aby * aby;
    if len_sq <= 1e-6 {
        return (px - ax).hypot(py - ay);
    }
    let t = (((px - ax) * abx + (py - ay) * aby) / len_sq).clamp(0.0, 1.0);
    (px - (ax + t * abx)).hypot(py - (ay + t * aby))
}

pub fn compute_stroke_bounds(stroke: &AnnotatorStroke) -> RectF {
    let Some(first) = stroke.points.first() else {
        return RectF::default();
    };
    if stroke.tool == AnnotatorTool::Text {
        let x0 = first.x;
        let y0 = first.y;
        let (x1, y1) = if stroke.points.len() >= 2 {
            (
                stroke.points[1].x.max(x0 + 16.0),
                stroke.points[1].y.max(y0 + 16.0),
            )
        } else {
            (
                x0 + (stroke.font_size * 1.4).max(24.0),
                y0 + (stroke.font_size * 1.35).max(24.0),
            )
        };
        return RectF::new(x0 - 4.0, y0 - 4.0, x1 + 4.0, y1 + 4.0);
    }
    let mut min_x = first.x;
    let mut min_y = first.y;
    let mut max_x = first.x;
    let mut max_y = first.y;
    for pt in &stroke.points[1..] {
        min_x = min_x.min(pt.x);
        min_y = min_y.min(pt.y);
        max_x = max_x.max(pt.x);
        max_y = max_y.max(pt.y);
    }
    let extra = match stroke.tool {
        AnnotatorTool::Highlighter => stroke.stroke_width * HIGHLIGHTER_WIDTH_FACTOR * 0.6,
        AnnotatorTool::Arrow => (stroke.stroke_width * 2.5).max(24.0),
        _ => stroke.stroke_width * PRESSURE_MAX_FACTOR,
    };
    RectF::new(min_x - extra, min_y - extra, max_x + extra, max_y + extra)
}

pub fn hit_test_stroke_point(stroke: &AnnotatorStroke, px: f32, py: f32, eraser_radius: f32) -> bool {
    if stroke.points.is_empty() {
        return false;
    }
    let half_w = if stroke.tool == AnnotatorTool::Highlighter {
        stroke.stroke_width * HIGHLIGHTER_WIDTH_FACTOR * 0.5
    } else {
        stroke.stroke_width * 0.5
    };
    let threshold = eraser_radius.max(half_w + 5.0);
    let bounds = compute_stroke_bounds(stroke);
    if px < bounds.left - threshold
        || px > bounds.right + threshold
        || py < bounds.top - threshold
        || py > bounds.bottom + threshold
    {
        return false;
    }
    match stroke.tool {
        AnnotatorTool::Pen | AnnotatorTool::Highlighter => {
            if stroke.points.len() == 1 {
                return (px - stroke.points[0].x).hypot(py - stroke.points[0].y) <= threshold;
            }
            stroke.points.windows(2).any(|w| {
                distance_point_to_segment(px, py, w[0].x, w[0].y, w[1].x, w[1].y) <= threshold
            })
        }
        AnnotatorTool::Line => {
            stroke.points.len() >= 2
                && distance_point_to_segment(
                    px,
                    py,
                    stroke.points[0].x,
                    stroke.points[0].y,
                    stroke.points[stroke.points.len() - 1].x,
                    stroke.points[stroke.points.len() - 1].y,
                ) <= threshold
        }
        AnnotatorTool::Arrow => {
            if stroke.points.len() < 2 {
                return false;
            }
            let a = stroke.points[0];
            let b = stroke.points[stroke.points.len() - 1];
            if distance_point_to_segment(px, py, a.x, a.y, b.x, b.y) <= threshold {
                return true;
            }
            let geo = compute_arrow_geometry(a, b, stroke.stroke_width);
            geo.valid
                && (distance_point_to_segment(
                    px,
                    py,
                    geo.tip.x,
                    geo.tip.y,
                    geo.left_wing.x,
                    geo.left_wing.y,
                ) <= threshold
                    || distance_point_to_segment(
                        px,
                        py,
                        geo.tip.x,
                        geo.tip.y,
                        geo.right_wing.x,
                        geo.right_wing.y,
                    ) <= threshold)
        }
        AnnotatorTool::Rect => {
            if stroke.points.len() < 2 {
                return false;
            }
            let a = stroke.points[0];
            let b = stroke.points[stroke.points.len() - 1];
            let (x0, x1) = (a.x.min(b.x), a.x.max(b.x));
            let (y0, y1) = (a.y.min(b.y), a.y.max(b.y));
            distance_point_to_segment(px, py, x0, y0, x1, y0) <= threshold
                || distance_point_to_segment(px, py, x1, y0, x1, y1) <= threshold
                || distance_point_to_segment(px, py, x1, y1, x0, y1) <= threshold
                || distance_point_to_segment(px, py, x0, y1, x0, y0) <= threshold
        }
        AnnotatorTool::Ellipse => {
            if stroke.points.len() < 2 {
                return false;
            }
            let a = stroke.points[0];
            let b = stroke.points[stroke.points.len() - 1];
            let cx = (a.x + b.x) * 0.5;
            let cy = (a.y + b.y) * 0.5;
            let rx = (b.x - a.x).abs() * 0.5;
            let ry = (b.y - a.y).abs() * 0.5;
            if rx < 1.0 || ry < 1.0 {
                return distance_point_to_segment(px, py, a.x, a.y, b.x, b.y) <= threshold;
            }
            let dx = px - cx;
            let dy = py - cy;
            let outer_rx = rx + threshold;
            let outer_ry = ry + threshold;
            if (dx * dx) / (outer_rx * outer_rx) + (dy * dy) / (outer_ry * outer_ry) > 1.0 {
                return false;
            }
            let inner_rx = rx - threshold;
            let inner_ry = ry - threshold;
            if inner_rx <= 0.0 || inner_ry <= 0.0 {
                return true;
            }
            (dx * dx) / (inner_rx * inner_rx) + (dy * dy) / (inner_ry * inner_ry) >= 1.0
        }
        AnnotatorTool::Text => {
            let pad = eraser_radius.min(6.0);
            px >= bounds.left - pad
                && px <= bounds.right + pad
                && py >= bounds.top - pad
                && py <= bounds.bottom + pad
        }
        AnnotatorTool::Eraser => false,
    }
}

pub fn hit_test_stroke_segment(
    stroke: &AnnotatorStroke,
    seg_start: AnnotatorPoint,
    seg_end: AnnotatorPoint,
    eraser_radius: f32,
) -> bool {
    let dist = (seg_end.x - seg_start.x).hypot(seg_end.y - seg_start.y);
    let step = (eraser_radius * 0.6).max(4.0);
    let samples = ((dist / step).ceil() as i32).max(1);
    for i in 0..=samples {
        let t = (i as f32) / (samples as f32);
        let sx = seg_start.x + (seg_end.x - seg_start.x) * t;
        let sy = seg_start.y + (seg_end.y - seg_start.y) * t;
        if hit_test_stroke_point(stroke, sx, sy, eraser_radius) {
            return true;
        }
    }
    false
}

/// 命令式撤销/重做文档栈（Add / Erase / Clear / Update 100% 可逆）。
#[derive(Debug, Clone, Default)]
pub struct AnnotatorHistoryDocument {
    next_stroke_id: u64,
    strokes: Vec<AnnotatorStroke>,
    undo_stack: Vec<HistoryAction>,
    redo_stack: Vec<HistoryAction>,
}

#[derive(Debug, Clone)]
enum HistoryAction {
    Add { index: usize, stroke: AnnotatorStroke },
    Erase { index: usize, stroke: AnnotatorStroke },
    ClearAll { snapshot: Vec<AnnotatorStroke> },
    Update { before: AnnotatorStroke, after: AnnotatorStroke },
}

impl AnnotatorHistoryDocument {
    pub fn add_stroke(&mut self, mut stroke: AnnotatorStroke) -> u64 {
        self.next_stroke_id += 1;
        stroke.id = self.next_stroke_id;
        let id = stroke.id;
        let index = self.strokes.len();
        self.strokes.push(stroke.clone());
        self.push_action(HistoryAction::Add { index, stroke });
        id
    }

    pub fn update_stroke_by_id(&mut self, id: u64, mut updated: AnnotatorStroke) -> bool {
        let Some(slot) = self.strokes.iter_mut().find(|s| s.id == id) else {
            return false;
        };
        updated.id = id;
        let before = slot.clone();
        *slot = updated.clone();
        self.push_action(HistoryAction::Update {
            before,
            after: updated,
        });
        true
    }

    pub fn erase_stroke_by_id(&mut self, id: u64) -> bool {
        let Some(index) = self.strokes.iter().position(|s| s.id == id) else {
            return false;
        };
        let stroke = self.strokes.remove(index);
        self.push_action(HistoryAction::Erase { index, stroke });
        true
    }

    pub fn find_topmost_hit_stroke(
        &self,
        from: AnnotatorPoint,
        to: AnnotatorPoint,
        eraser_radius: f32,
    ) -> Option<u64> {
        self.strokes
            .iter()
            .rev()
            .find(|s| hit_test_stroke_segment(s, from, to, eraser_radius))
            .map(|s| s.id)
    }

    pub fn clear_all(&mut self) -> bool {
        if self.strokes.is_empty() {
            return false;
        }
        let snapshot = std::mem::take(&mut self.strokes);
        self.push_action(HistoryAction::ClearAll { snapshot });
        true
    }

    pub fn reset_all(&mut self) {
        self.strokes.clear();
        self.undo_stack.clear();
        self.redo_stack.clear();
    }

    pub fn undo(&mut self) -> bool {
        let Some(act) = self.undo_stack.pop() else {
            return false;
        };
        match &act {
            HistoryAction::Add { stroke, .. } => {
                if let Some(pos) = self.strokes.iter().rposition(|s| s.id == stroke.id) {
                    self.strokes.remove(pos);
                }
            }
            HistoryAction::Erase { index, stroke } => {
                let pos = (*index).min(self.strokes.len());
                self.strokes.insert(pos, stroke.clone());
            }
            HistoryAction::ClearAll { snapshot } => {
                self.strokes = snapshot.clone();
            }
            HistoryAction::Update { before, .. } => {
                if let Some(slot) = self.strokes.iter_mut().find(|s| s.id == before.id) {
                    *slot = before.clone();
                }
            }
        }
        self.redo_stack.push(act);
        true
    }

    pub fn redo(&mut self) -> bool {
        let Some(act) = self.redo_stack.pop() else {
            return false;
        };
        match &act {
            HistoryAction::Add { index, stroke } => {
                let pos = (*index).min(self.strokes.len());
                self.strokes.insert(pos, stroke.clone());
            }
            HistoryAction::Erase { stroke, .. } => {
                if let Some(pos) = self.strokes.iter().position(|s| s.id == stroke.id) {
                    self.strokes.remove(pos);
                }
            }
            HistoryAction::ClearAll { .. } => {
                self.strokes.clear();
            }
            HistoryAction::Update { after, .. } => {
                if let Some(slot) = self.strokes.iter_mut().find(|s| s.id == after.id) {
                    *slot = after.clone();
                }
            }
        }
        self.undo_stack.push(act);
        true
    }

    pub fn strokes(&self) -> &[AnnotatorStroke] {
        &self.strokes
    }

    pub fn can_undo(&self) -> bool {
        !self.undo_stack.is_empty()
    }

    pub fn can_redo(&self) -> bool {
        !self.redo_stack.is_empty()
    }

    fn push_action(&mut self, act: HistoryAction) {
        self.redo_stack.clear();
        if self.undo_stack.len() >= MAX_HISTORY_DEPTH {
            self.undo_stack.remove(0);
        }
        self.undo_stack.push(act);
    }
}

/// FocusAssistAvoidance 画布矩形求解（严格执行 `vw - 1, vh - 1` 与最大纹理上限钳制）。
pub fn compute_focus_assist_safe_canvas_rect(
    virtual_bounds: RectI,
    max_texture_dim: i32,
) -> RectI {
    let safe_max = max_texture_dim.max(256);
    let w = (virtual_bounds.width() - 1).clamp(1, safe_max);
    let h = (virtual_bounds.height() - 1).clamp(1, safe_max);
    RectI::from_xywh(virtual_bounds.left, virtual_bounds.top, w, h)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ToggleTransitionDecision {
    pub next_mode: AnnotatorMode,
    pub should_clear_document: bool,
    pub should_release_resources: bool,
}

pub fn resolve_annotator_toggle_transition(
    current: AnnotatorMode,
    exit_behavior: &str,
    has_strokes: bool,
) -> ToggleTransitionDecision {
    match current {
        AnnotatorMode::Inactive | AnnotatorMode::Passthrough => ToggleTransitionDecision {
            next_mode: AnnotatorMode::Drawing,
            should_clear_document: false,
            should_release_resources: false,
        },
        AnnotatorMode::Drawing => {
            if exit_behavior == "keep" && has_strokes {
                ToggleTransitionDecision {
                    next_mode: AnnotatorMode::Passthrough,
                    should_clear_document: false,
                    should_release_resources: false,
                }
            } else {
                ToggleTransitionDecision {
                    next_mode: AnnotatorMode::Inactive,
                    should_clear_document: true,
                    should_release_resources: true,
                }
            }
        }
    }
}

pub const fn compute_canvas_ex_style_for_passthrough(
    current_ex_style: u64,
    passthrough: bool,
    using_hardware_canvas: bool,
) -> u64 {
    if passthrough {
        return current_ex_style | EX_LAYERED_BIT | EX_TRANSPARENT_BIT | EX_NOACTIVATE_BIT;
    }
    let mut clear_mask = EX_TRANSPARENT_BIT | EX_NOACTIVATE_BIT;
    if using_hardware_canvas {
        clear_mask |= EX_LAYERED_BIT;
    }
    let next = current_ex_style & !clear_mask;
    if using_hardware_canvas {
        next
    } else {
        next | EX_LAYERED_BIT
    }
}

pub const fn should_exit_passthrough_on_double_escape(
    prev_esc_tick_ms: u64,
    now_tick_ms: u64,
    window_ms: u64,
) -> bool {
    prev_esc_tick_ms != 0
        && now_tick_ms >= prev_esc_tick_ms
        && (now_tick_ms - prev_esc_tick_ms) <= window_ms
}

// ── 文本备注纯逻辑编辑器 (对齐 ScreenAnnotatorTextEditor.h) ────────────────────

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CompositionDisplaySnapshot {
    pub display_text: String,
    pub comp_start_chars: usize,
    pub comp_len_chars: usize,
    pub caret_chars: usize,
}

/// UTF-8 字符索引安全文本备注编辑缓冲（支持选区、多行、IME 组合串与字数上限）。
#[derive(Debug, Clone, Default)]
pub struct AnnotatorTextEditor {
    chars: Vec<char>,
    caret: usize,
    anchor: usize,
    ime_composition: String,
}

impl AnnotatorTextEditor {
    pub fn new(initial: &str) -> Self {
        let cleaned = Self::normalize_newlines(initial);
        let chars: Vec<char> = cleaned.chars().take(MAX_TEXT_CHARS).collect();
        let len = chars.len();
        Self {
            chars,
            caret: len,
            anchor: len,
            ime_composition: String::new(),
        }
    }

    pub fn text(&self) -> String {
        self.chars.iter().collect()
    }

    pub fn caret(&self) -> usize {
        self.caret
    }

    pub fn selection_range(&self) -> (usize, usize) {
        if self.caret <= self.anchor {
            (self.caret, self.anchor)
        } else {
            (self.anchor, self.caret)
        }
    }

    pub fn normalize_newlines(raw: &str) -> String {
        let mut out = String::with_capacity(raw.len());
        let mut iter = raw.chars().peekable();
        while let Some(ch) = iter.next() {
            if ch == '\r' {
                if iter.peek() == Some(&'\n') {
                    iter.next();
                }
                out.push('\n');
            } else if ch == '\n' || ch == '\t' || (ch as u32) >= 0x20 {
                out.push(ch);
            }
        }
        out
    }

    pub fn insert_text(&mut self, raw: &str) -> bool {
        let clean = Self::normalize_newlines(raw);
        let (start, end) = self.selection_range();
        let selected_len = end - start;
        let remaining = MAX_TEXT_CHARS.saturating_sub(self.chars.len() - selected_len);
        let clipped: Vec<char> = clean.chars().take(remaining).collect();
        if clipped.is_empty() && selected_len == 0 {
            return false;
        }
        let inserted = clipped.len();
        self.chars.splice(start..end, clipped);
        self.caret = start + inserted;
        self.anchor = self.caret;
        true
    }

    pub fn backspace(&mut self) -> bool {
        let (start, end) = self.selection_range();
        if start < end {
            self.chars.drain(start..end);
            self.caret = start;
            self.anchor = start;
            return true;
        }
        if self.caret == 0 {
            return false;
        }
        self.caret -= 1;
        self.chars.remove(self.caret);
        self.anchor = self.caret;
        true
    }

    pub fn select_all(&mut self) {
        self.anchor = 0;
        self.caret = self.chars.len();
    }

    pub fn set_ime_composition(&mut self, comp: &str) {
        self.ime_composition = comp.to_string();
    }

    pub fn composition_display(&self) -> CompositionDisplaySnapshot {
        let (start, end) = self.selection_range();
        if self.ime_composition.is_empty() {
            return CompositionDisplaySnapshot {
                display_text: self.text(),
                comp_start_chars: self.caret,
                comp_len_chars: 0,
                caret_chars: self.caret,
            };
        }
        let comp_len = self.ime_composition.chars().count();
        let mut display = String::new();
        for ch in &self.chars[..start] {
            display.push(*ch);
        }
        display.push_str(&self.ime_composition);
        for ch in &self.chars[end..] {
            display.push(*ch);
        }
        CompositionDisplaySnapshot {
            display_text: display,
            comp_start_chars: start,
            comp_len_chars: comp_len,
            caret_chars: start + comp_len,
        }
    }

    pub fn is_whitespace_only(&self) -> bool {
        self.chars.iter().all(|c| matches!(c, ' ' | '\t' | '\r' | '\n'))
    }
}

/// 智能高反差矢量文字描边色（深邃曜石黑 `#0F172A`，暗色字自动反白 `#FFFFFF`）。
pub fn resolve_high_contrast_outline_color(fill: ColorF) -> ColorF {
    let luma = 0.2126 * fill.r + 0.7152 * fill.g + 0.0722 * fill.b;
    if luma < 0.14 {
        ColorF::rgba(1.0, 1.0, 1.0, 0.96)
    } else {
        ColorF::rgb_u8(15, 23, 42, 0.94)
    }
}

// ── 激光笔淡出与电影级缩放桥接 (Issue #164) ────────────────────────────────────

#[derive(Debug, Clone)]
pub struct ZoomLaserStroke {
    pub stroke: AnnotatorStroke,
    pub drawing: bool,
    pub finished_tick_ms: u64,
}

/// 激光笔淡出曲线：驻留期 (`<= hold_ms`) 满不透明度，随后在 `fade_ms` 内二次平滑消散。
pub fn compute_zoom_laser_stroke_opacity(age_ms: u64, hold_ms: u64, fade_ms: u64) -> f32 {
    if age_ms <= hold_ms {
        return 1.0;
    }
    if fade_ms == 0 {
        return 0.0;
    }
    let elapsed = age_ms - hold_ms;
    if elapsed >= fade_ms {
        return 0.0;
    }
    let inv = 1.0 - (elapsed as f32 / fade_ms as f32).clamp(0.0, 1.0);
    inv * inv
}

/// 电影放大态反向倍率线宽补偿（`base / zoom^0.70`）。
pub fn compute_zoom_compensated_stroke_width(base_width: f32, zoom_level: f32) -> f32 {
    let safe_base = base_width.clamp(1.5, MAX_STROKE_WIDTH);
    let safe_zoom = zoom_level.max(1.0);
    let factor = 1.0 / safe_zoom.powf(0.70);
    (safe_base * factor).clamp(1.6, safe_base)
}

/// 屏幕画图覆盖层主状态机（统一管理持久画板、文本备注、激光笔淡出与缩放桥接）。
#[derive(Debug, Clone)]
pub struct ScreenAnnotatorOverlay {
    settings: ScreenAnnotatorSettings,
    mode: AnnotatorMode,
    active_tool: AnnotatorTool,
    active_color_hex: String,
    active_stroke_width: f32,
    active_font_size: f32,
    document: AnnotatorHistoryDocument,
    zoom_laser_strokes: Vec<ZoomLaserStroke>,
    zoom_quick_draw_active: bool,
    last_passthrough_esc_ms: u64,
}

impl Default for ScreenAnnotatorOverlay {
    fn default() -> Self {
        Self::new()
    }
}

impl ScreenAnnotatorOverlay {
    pub fn new() -> Self {
        let settings = ScreenAnnotatorSettings::default();
        Self {
            active_tool: AnnotatorTool::parse(&settings.default_tool),
            active_color_hex: settings.default_color.clone(),
            active_stroke_width: settings.default_stroke_width,
            active_font_size: settings.default_font_size,
            settings,
            mode: AnnotatorMode::Inactive,
            document: AnnotatorHistoryDocument::default(),
            zoom_laser_strokes: Vec::new(),
            zoom_quick_draw_active: false,
            last_passthrough_esc_ms: 0,
        }
    }

    pub fn settings(&self) -> &ScreenAnnotatorSettings {
        &self.settings
    }

    pub fn update_settings(&mut self, settings: ScreenAnnotatorSettings) {
        self.settings = settings.normalized();
    }

    pub fn mode(&self) -> AnnotatorMode {
        self.mode
    }

    pub fn document(&self) -> &AnnotatorHistoryDocument {
        &self.document
    }

    pub fn document_mut(&mut self) -> &mut AnnotatorHistoryDocument {
        &mut self.document
    }

    pub fn toggle(&mut self) -> AnnotatorMode {
        let dec = resolve_annotator_toggle_transition(
            self.mode,
            &self.settings.exit_behavior,
            !self.document.strokes().is_empty(),
        );
        self.mode = dec.next_mode;
        if dec.should_clear_document {
            self.document.reset_all();
        }
        self.mode
    }

    /// 强制退场并清空当前会话笔迹，严禁篡改用户持久化的 `settings.exit_behavior`。
    pub fn force_exit_and_clear(&mut self) {
        self.mode = AnnotatorMode::Inactive;
        self.document.reset_all();
        self.last_passthrough_esc_ms = 0;
        self.zoom_quick_draw_active = false;
        self.zoom_laser_strokes.clear();
    }

    pub fn on_passthrough_escape(&mut self, now_ms: u64) -> bool {
        if self.mode != AnnotatorMode::Passthrough {
            return false;
        }
        if should_exit_passthrough_on_double_escape(
            self.last_passthrough_esc_ms,
            now_ms,
            DOUBLE_ESCAPE_WINDOW_MS,
        ) {
            self.last_passthrough_esc_ms = 0;
            self.mode = AnnotatorMode::Inactive;
            self.document.reset_all();
            return true;
        }
        self.last_passthrough_esc_ms = now_ms;
        false
    }

    /// 电影放大态开始 Alt+左键激光画圈（自动暂停 `CinemaZoomEngine` 跟焦锁镜）。
    pub fn begin_zoom_laser_draw(
        &mut self,
        pt: (f32, f32),
        zoom_engine: &mut CinemaZoomEngine,
        now_ms: u64,
    ) -> bool {
        if !zoom_engine.is_active() || self.mode == AnnotatorMode::Drawing {
            return false;
        }
        self.zoom_quick_draw_active = true;
        zoom_engine.set_follow_cursor_paused(true);
        for s in &mut self.zoom_laser_strokes {
            if s.drawing {
                s.drawing = false;
                s.finished_tick_ms = now_ms;
            }
        }
        let width = compute_zoom_compensated_stroke_width(
            self.active_stroke_width.max(4.5),
            zoom_engine.current_visible_zoom(),
        );
        let stroke = AnnotatorStroke {
            id: 0,
            tool: AnnotatorTool::Pen,
            color: resolve_annotator_color(&self.active_color_hex, 1.0),
            stroke_width: width,
            font_size: self.active_font_size,
            variable_width: false,
            points: vec![AnnotatorPoint::new(pt.0, pt.1, 0.5)],
            text: String::new(),
        };
        self.zoom_laser_strokes.push(ZoomLaserStroke {
            stroke,
            drawing: true,
            finished_tick_ms: 0,
        });
        if self.zoom_laser_strokes.len() > MAX_ZOOM_LASER_STROKES {
            self.zoom_laser_strokes.remove(0);
        }
        true
    }

    pub fn append_zoom_laser_point(&mut self, pt: (f32, f32)) -> bool {
        if !self.zoom_quick_draw_active {
            return false;
        }
        let Some(last) = self.zoom_laser_strokes.last_mut() else {
            return false;
        };
        if !last.drawing {
            return false;
        }
        let cand = AnnotatorPoint::new(pt.0, pt.1, 0.5);
        if should_append_freehand_point(&last.stroke.points, cand, 1.75) {
            last.stroke.points.push(cand);
            return true;
        }
        false
    }

    /// 结束 Alt+左键激光画圈（立即恢复 `CinemaZoomEngine` 平滑跟焦并启动驻留淡出计时）。
    pub fn end_zoom_laser_draw(
        &mut self,
        commit: bool,
        zoom_engine: &mut CinemaZoomEngine,
        now_ms: u64,
    ) {
        self.zoom_quick_draw_active = false;
        zoom_engine.set_follow_cursor_paused(false);
        if let Some(last) = self.zoom_laser_strokes.last_mut()
            && last.drawing
        {
            if !commit {
                self.zoom_laser_strokes.pop();
            } else {
                last.drawing = false;
                last.finished_tick_ms = now_ms;
            }
        }
    }

    /// 推进激光笔淡出时钟，返回当前各笔迹有效不透明度，已彻底消散者自动清理。
    pub fn tick_zoom_laser_fade(&mut self, now_ms: u64) -> Vec<f32> {
        self.zoom_laser_strokes.retain(|item| {
            if item.drawing {
                return true;
            }
            let age = now_ms.saturating_sub(item.finished_tick_ms);
            age < ZOOM_LASER_HOLD_MS + ZOOM_LASER_FADE_MS
        });
        self.zoom_laser_strokes
            .iter()
            .map(|item| {
                if item.drawing {
                    1.0
                } else {
                    compute_zoom_laser_stroke_opacity(
                        now_ms.saturating_sub(item.finished_tick_ms),
                        ZOOM_LASER_HOLD_MS,
                        ZOOM_LASER_FADE_MS,
                    )
                }
            })
            .collect()
    }

    pub fn active_tool(&self) -> AnnotatorTool {
        self.active_tool
    }

    pub fn set_active_tool(&mut self, tool: AnnotatorTool) {
        self.active_tool = tool;
    }

    pub fn active_color_hex(&self) -> &str {
        &self.active_color_hex
    }

    pub fn set_active_color_hex(&mut self, hex: &str) {
        self.active_color_hex = normalize_annotator_hex_color(hex, "#EF4444");
    }

    pub fn zoom_laser_count(&self) -> usize {
        self.zoom_laser_strokes.len()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::cinema_zoom::CinemaZoomConfig;

    #[test]
    fn annotator_document_undo_redo_and_shift_constraints() {
        let mut doc = AnnotatorHistoryDocument::default();
        let snapped_line = constrain_shape_endpoint(
            AnnotatorTool::Line,
            AnnotatorPoint::new(0.0, 0.0, 0.5),
            AnnotatorPoint::new(100.0, 12.0, 0.5),
            true,
        );
        assert!(snapped_line.y.abs() < 1e-3);

        let id = doc.add_stroke(AnnotatorStroke {
            tool: AnnotatorTool::Line,
            points: vec![
                AnnotatorPoint::new(10.0, 10.0, 0.5),
                AnnotatorPoint::new(200.0, 10.0, 0.5),
            ],
            ..Default::default()
        });
        assert_eq!(
            doc.find_topmost_hit_stroke(
                AnnotatorPoint::new(100.0, 6.0, 0.5),
                AnnotatorPoint::new(100.0, 14.0, 0.5),
                10.0
            ),
            Some(id)
        );
        assert!(doc.erase_stroke_by_id(id));
        assert!(doc.strokes().is_empty());
        assert!(doc.undo());
        assert_eq!(doc.strokes().len(), 1);
        assert!(doc.redo());
        assert!(doc.strokes().is_empty());
    }

    #[test]
    fn annotator_text_editor_ime_and_zoom_laser_bridge() {
        let mut editor = AnnotatorTextEditor::new("Hello");
        editor.set_ime_composition("世界");
        let snap = editor.composition_display();
        assert_eq!(snap.display_text, "Hello世界");
        assert_eq!(snap.comp_start_chars, 5);
        assert_eq!(snap.comp_len_chars, 2);

        let mut zoom = CinemaZoomEngine::new();
        zoom.activate((500, 500), CinemaZoomConfig::default());
        let mut ann = ScreenAnnotatorOverlay::new();
        assert!(ann.begin_zoom_laser_draw((500.0, 500.0), &mut zoom, 1_000));
        assert!(zoom.is_follow_cursor_paused());
        assert!(ann.append_zoom_laser_point((520.0, 520.0)));
        ann.end_zoom_laser_draw(true, &mut zoom, 1_100);
        assert!(!zoom.is_follow_cursor_paused());

        let opacities_hold = ann.tick_zoom_laser_fade(2_000);
        assert_eq!(opacities_hold, vec![1.0]);
        let opacities_fade = ann.tick_zoom_laser_fade(1_100 + ZOOM_LASER_HOLD_MS + 175);
        assert!(opacities_fade[0] > 0.1 && opacities_fade[0] < 0.5);
        let opacities_done = ann.tick_zoom_laser_fade(1_100 + ZOOM_LASER_HOLD_MS + ZOOM_LASER_FADE_MS + 1);
        assert!(opacities_done.is_empty());

        let canvas = compute_focus_assist_safe_canvas_rect(RectI::new(0, 0, 1920, 1080), 16_384);
        assert_eq!(canvas.width(), 1919);
        assert_eq!(canvas.height(), 1079);
    }
}

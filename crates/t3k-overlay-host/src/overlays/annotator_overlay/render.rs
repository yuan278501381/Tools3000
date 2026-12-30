//! 屏幕实时画图 / 标注矢量渲染引擎 (`annotator_overlay/render.rs`)。
//!
//! 职责边界（1:1 对照 `ScreenAnnotatorOverlay.cpp` & `ScreenAnnotatorTextRenderer.cpp`）：
//! - 纯 D2D 场景渲染器 `render_annotator_scene_d2d`（同时服务实机 HWND 与 `--snapshot-phase4`）；
//! - 8 大矢量图元（Catmull-Rom 贝塞尔画笔/压感笔锋、无脏斑 `ID2D1Layer` 荧光笔、直线、精工锥形箭头、圆角矩形、椭圆、
//!   高反差外描边多行文本备注、以及渐变发光消散激光笔轨迹）；
//! - 白板 (`Whiteboard`) / 黑板 (`Blackboard`) / 透明幕布 (`Transparent`) 三态画板底色切换；
//! - 内联文本备注编辑器（微晶底框、选区高亮、IME 组合下划线、530ms 闪烁竖线光标与底部快捷键微晶提示胶囊）。

use std::mem::ManuallyDrop;

use t3k_graphics::{ColorF, PointF, RectF, ThemePalette};
use t3k_overlays::screen_annotator::HIGHLIGHTER_WIDTH_FACTOR;
use t3k_overlays::{
    AnnotatorPoint, AnnotatorStroke, AnnotatorTool, build_catmull_rom_cubic_segments,
    compute_arrow_geometry, compute_pressure_stroke_width, resolve_high_contrast_outline_color,
};
use windows::Win32::Graphics::Direct2D::Common::{
    D2D1_BEZIER_SEGMENT, D2D1_COLOR_F, D2D1_FIGURE_BEGIN_FILLED, D2D1_FIGURE_BEGIN_HOLLOW,
    D2D1_FIGURE_END_CLOSED, D2D1_FIGURE_END_OPEN,
};
use windows::Win32::Graphics::Direct2D::{
    D2D1_ANTIALIAS_MODE_PER_PRIMITIVE, D2D1_CAP_STYLE_ROUND, D2D1_DASH_STYLE_CUSTOM,
    D2D1_ELLIPSE, D2D1_LAYER_OPTIONS_NONE, D2D1_LAYER_PARAMETERS, D2D1_LINE_JOIN_ROUND,
    D2D1_ROUNDED_RECT, D2D1_STROKE_STYLE_PROPERTIES, ID2D1Factory, ID2D1RenderTarget,
    ID2D1SolidColorBrush, ID2D1StrokeStyle,
};
use windows::Win32::Graphics::DirectWrite::{
    DWRITE_HIT_TEST_METRICS, DWRITE_TEXT_RANGE, IDWriteTextLayout,
};
use windows_numerics::{Matrix3x2, Vector2};

use crate::native_win::{color_to_d2d, rect_f_to_d2d};
use crate::overlay_i18n::OverlayI18n;
use crate::overlays::shared_ui::{
    create_dwrite_layout, draw_badge_pill_d2d, draw_dwrite_layout, fill_rounded_rect,
    overlay_text_format,
};
use crate::render::d2d::{SharedGraphics, TextAlign, TextParaAlign, TextWeight, rect_f, rounded_rect};

/// 画板背景模式：透明幕布 / 演示白板 / 演示黑板。
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum AnnotatorBoardMode {
    #[default]
    Transparent,
    Whiteboard,
    Blackboard,
}

impl AnnotatorBoardMode {
    pub const fn next(self) -> Self {
        match self {
            Self::Transparent => Self::Whiteboard,
            Self::Whiteboard => Self::Blackboard,
            Self::Blackboard => Self::Transparent,
        }
    }

    pub fn label(self, i18n: &OverlayI18n) -> String {
        match self {
            Self::Transparent => i18n.tr("透明幕布", "Transparent"),
            Self::Whiteboard => i18n.tr("白板", "Whiteboard"),
            Self::Blackboard => i18n.tr("黑板", "Blackboard"),
        }
    }
}

/// 激活态内联文本编辑器渲染视图快照。
#[derive(Debug, Clone)]
pub struct ActiveTextEditorView {
    pub origin: AnnotatorPoint,
    pub display_text: String,
    pub comp_start_chars: usize,
    pub comp_len_chars: usize,
    pub caret_chars: usize,
    pub sel_start_chars: usize,
    pub sel_end_chars: usize,
    pub color: ColorF,
    pub font_size: f32,
    pub caret_visible: bool,
}

/// 绘画光标提示视图快照。
#[derive(Debug, Clone, Copy)]
pub struct AnnotatorCursorView {
    pub x: f32,
    pub y: f32,
    pub tool: AnnotatorTool,
    pub laser_active: bool,
    pub color: ColorF,
    pub stroke_width: f32,
}

/// 纯渲染场景描述（实机画布 HWND 与 `--snapshot-phase4` 共享同一管线）。
#[derive(Debug, Clone, Default)]
pub struct AnnotatorRenderScene {
    pub canvas_size: (f32, f32),
    pub board_mode: AnnotatorBoardMode,
    pub draw_hit_floor: bool,
    pub strokes: Vec<AnnotatorStroke>,
    pub active_stroke: Option<AnnotatorStroke>,
    pub laser_trails: Vec<(AnnotatorStroke, f32)>,
    pub hovered_erase_id: Option<u64>,
    pub hovered_text_id: Option<u64>,
    pub dragging_id: Option<u64>,
    pub drag_preview: Option<AnnotatorStroke>,
    pub active_text_edit: Option<ActiveTextEditorView>,
    pub cursor: Option<AnnotatorCursorView>,
    pub ui_scale: f32,
    pub status_toast: Option<String>,
}

#[inline]
fn v2(x: f32, y: f32) -> Vector2 {
    Vector2 { x, y }
}

fn create_dashed_stroke_style(factory: &ID2D1Factory) -> Option<ID2D1StrokeStyle> {
    let props = D2D1_STROKE_STYLE_PROPERTIES {
        startCap: D2D1_CAP_STYLE_ROUND,
        endCap: D2D1_CAP_STYLE_ROUND,
        dashCap: D2D1_CAP_STYLE_ROUND,
        lineJoin: D2D1_LINE_JOIN_ROUND,
        miterLimit: 10.0,
        dashStyle: D2D1_DASH_STYLE_CUSTOM,
        dashOffset: 0.0,
    };
    let dashes = [3.5f32, 3.5f32];
    unsafe { factory.CreateStrokeStyle(&props, Some(&dashes)).ok() }
}

/// 纯 D2D 场景渲染入口：绘制白板/黑板底衬、全矢量标注图元、激光笔淡出轨迹、内联文本框与光标圈。
pub fn render_annotator_scene_d2d(
    gfx: &SharedGraphics,
    rt: &ID2D1RenderTarget,
    scene: &AnnotatorRenderScene,
    palette: &ThemePalette,
    i18n: &OverlayI18n,
) {
    let w = scene.canvas_size.0.max(1.0);
    let h = scene.canvas_size.1.max(1.0);
    let s = scene.ui_scale.clamp(0.75, 4.0);

    // 1. 底板填充：透明幕布（分层命中兜底 1/255 alpha 或纯透明） / 白板 / 黑板
    match scene.board_mode {
        AnnotatorBoardMode::Transparent => {
            if scene.draw_hit_floor {
                unsafe {
                    rt.Clear(Some(&D2D1_COLOR_F {
                        r: 0.0,
                        g: 0.0,
                        b: 0.0,
                        a: 1.0 / 255.0,
                    }));
                }
            }
        }
        AnnotatorBoardMode::Whiteboard => {
            draw_board_backdrop(rt, w, h, true, s);
        }
        AnnotatorBoardMode::Blackboard => {
            draw_board_backdrop(rt, w, h, false, s);
        }
    }

    let Ok(brush) = (unsafe { rt.CreateSolidColorBrush(&color_to_d2d(ColorF::WHITE), None) }) else {
        return;
    };
    let round_style = gfx.get_or_create_round_stroke_style();
    let dashed_style = create_dashed_stroke_style(&gfx.d2d_factory);

    // 2. 持久文档图元（跳过当前正被内联编辑或拖拽预览的原图元）
    for stroke in &scene.strokes {
        if scene.dragging_id == Some(stroke.id) {
            continue;
        }
        if let Some(ref edit) = scene.active_text_edit {
            // 若原文本在编辑中且未保留旧影，由调用方或 dragging_id 抑制；常规通过 dragging_id / editing id 过滤
            let _ = edit;
        }
        let hl_erase = scene.hovered_erase_id == Some(stroke.id);
        if stroke.tool == AnnotatorTool::Text {
            let hl_hover = scene.active_text_edit.is_none()
                && scene.hovered_text_id == Some(stroke.id);
            render_text_stroke_d2d(
                gfx,
                rt,
                &brush,
                dashed_style.as_ref(),
                stroke,
                s,
                hl_erase,
                hl_hover,
                i18n,
            );
        } else {
            render_single_stroke_d2d(
                rt,
                &gfx.d2d_factory,
                &brush,
                round_style.as_ref(),
                stroke,
                hl_erase,
            );
        }
    }

    // 3. 拖拽移动中的预览图元
    if let Some(ref drag_stroke) = scene.drag_preview {
        if drag_stroke.tool == AnnotatorTool::Text {
            render_text_stroke_d2d(
                gfx,
                rt,
                &brush,
                dashed_style.as_ref(),
                drag_stroke,
                s,
                false,
                true,
                i18n,
            );
        } else {
            render_single_stroke_d2d(
                rt,
                &gfx.d2d_factory,
                &brush,
                round_style.as_ref(),
                drag_stroke,
                false,
            );
        }
    }

    // 4. 正在绘制的当前笔迹
    if let Some(ref active) = scene.active_stroke
        && !active.points.is_empty()
    {
        render_single_stroke_d2d(
            rt,
            &gfx.d2d_factory,
            &brush,
            round_style.as_ref(),
            active,
            false,
        );
    }

    // 5. 激光笔渐隐脉冲尾迹
    for (laser_stroke, opacity) in &scene.laser_trails {
        if *opacity > 0.01 && !laser_stroke.points.is_empty() {
            render_laser_trail_d2d(
                rt,
                &gfx.d2d_factory,
                &brush,
                round_style.as_ref(),
                laser_stroke,
                *opacity,
                s,
            );
        }
    }

    // 6. 内联文本编辑框与闪烁光标
    if let Some(ref editor) = scene.active_text_edit {
        render_active_text_editor_d2d(
            gfx,
            rt,
            &brush,
            round_style.as_ref(),
            dashed_style.as_ref(),
            editor,
            w,
            h,
            s,
            i18n,
        );
    }

    // 7. 绘画光标与橡皮擦圆环
    if let Some(cur) = scene.cursor {
        render_drawing_cursor_d2d(
            rt,
            &brush,
            dashed_style.as_ref(),
            cur,
            s,
        );
    }

    // 8. 瞬态反馈胶囊（例如保存/复制完成提示）
    if let Some(ref msg) = scene.status_toast
        && !msg.is_empty()
    {
        let pill_w = (msg.chars().count() as f32 * 11.0 * s + 48.0 * s).clamp(180.0 * s, 460.0 * s);
        let pill_h = 34.0 * s;
        let pill_x = ((w - pill_w) * 0.5).max(16.0);
        let pill_y = (h - 76.0 * s).max(20.0);
        draw_badge_pill_d2d(
            gfx,
            rt,
            RectF::from_xywh(pill_x, pill_y, pill_w, pill_h),
            10.0 * s,
            msg,
            palette.panel_bg.with_alpha(0.92),
            Some(palette.accent_border),
            palette.primary_text,
            12.8 * s,
            i18n,
        );
    }
}

fn draw_board_backdrop(rt: &ID2D1RenderTarget, w: f32, h: f32, is_white: bool, scale: f32) {
    let bg = if is_white {
        ColorF::from_hex(0xF8FAFC, 1.0)
    } else {
        ColorF::from_hex(0x0F172A, 1.0)
    };
    let grid_col = if is_white {
        ColorF::from_hex(0xCBD5E1, 0.36)
    } else {
        ColorF::from_hex(0x334155, 0.34)
    };
    unsafe {
        rt.Clear(Some(&color_to_d2d(bg)));
        if let Ok(br) = rt.CreateSolidColorBrush(&color_to_d2d(grid_col), None) {
            let step = (36.0 * scale).clamp(24.0, 96.0);
            let mut x = step;
            while x < w {
                rt.DrawLine(v2(x, 0.0), v2(x, h), &br, 0.75, None);
                x += step;
            }
            let mut y = step;
            while y < h {
                rt.DrawLine(v2(0.0, y), v2(w, y), &br, 0.75, None);
                y += step;
            }
        }
    }
}

fn draw_filled_polygon(
    rt: &ID2D1RenderTarget,
    factory: &ID2D1Factory,
    brush: &ID2D1SolidColorBrush,
    pts: &[Vector2],
) {
    if pts.len() < 3 {
        return;
    }
    unsafe {
        let Ok(geo) = factory.CreatePathGeometry() else {
            return;
        };
        let Ok(sink) = geo.Open() else {
            return;
        };
        sink.BeginFigure(pts[0], D2D1_FIGURE_BEGIN_FILLED);
        for &p in &pts[1..] {
            sink.AddLine(p);
        }
        sink.EndFigure(D2D1_FIGURE_END_CLOSED);
        if sink.Close().is_ok() {
            rt.FillGeometry(&geo, brush, None);
        }
    }
}

fn draw_freehand_stroke_d2d(
    rt: &ID2D1RenderTarget,
    factory: &ID2D1Factory,
    brush: &ID2D1SolidColorBrush,
    round_style: Option<&ID2D1StrokeStyle>,
    stroke: &AnnotatorStroke,
    effective_width: f32,
    width_delta: f32,
) {
    if stroke.points.is_empty() {
        return;
    }
    if stroke.points.len() == 1 {
        let r = ((effective_width + width_delta) * 0.5).max(1.0);
        unsafe {
            rt.FillEllipse(
                &D2D1_ELLIPSE {
                    point: v2(stroke.points[0].x, stroke.points[0].y),
                    radiusX: r,
                    radiusY: r,
                },
                brush,
            );
        }
        return;
    }

    let segs = build_catmull_rom_cubic_segments(&stroke.points, 0.5);
    if stroke.variable_width && stroke.tool == AnnotatorTool::Pen {
        const SUB_STEPS: usize = 4;
        for seg in &segs {
            let mut prev = v2(seg.p0.x, seg.p0.y);
            for s in 1..=SUB_STEPS {
                let t = (s as f32) / (SUB_STEPS as f32);
                let u = 1.0 - t;
                let cur = v2(
                    u * u * u * seg.p0.x
                        + 3.0 * u * u * t * seg.c1.x
                        + 3.0 * u * t * t * seg.c2.x
                        + t * t * t * seg.p1.x,
                    u * u * u * seg.p0.y
                        + 3.0 * u * u * t * seg.c1.y
                        + 3.0 * u * t * t * seg.c2.y
                        + t * t * t * seg.p1.y,
                );
                let p_interp = seg.p0.pressure + (seg.p1.pressure - seg.p0.pressure) * t;
                let seg_w = (compute_pressure_stroke_width(stroke.stroke_width, p_interp, true)
                    + width_delta)
                    .max(1.0);
                unsafe {
                    rt.DrawLine(prev, cur, brush, seg_w, round_style);
                }
                prev = cur;
            }
        }
        return;
    }

    let sw = (effective_width + width_delta).max(1.0);
    unsafe {
        if let Ok(geo) = factory.CreatePathGeometry()
            && let Ok(sink) = geo.Open()
        {
            sink.BeginFigure(v2(stroke.points[0].x, stroke.points[0].y), D2D1_FIGURE_BEGIN_HOLLOW);
            for seg in &segs {
                sink.AddBezier(&D2D1_BEZIER_SEGMENT {
                    point1: v2(seg.c1.x, seg.c1.y),
                    point2: v2(seg.c2.x, seg.c2.y),
                    point3: v2(seg.p1.x, seg.p1.y),
                });
            }
            sink.EndFigure(D2D1_FIGURE_END_OPEN);
            if sink.Close().is_ok() {
                rt.DrawGeometry(&geo, brush, sw, round_style);
                return;
            }
        }
        for pair in stroke.points.windows(2) {
            rt.DrawLine(
                v2(pair[0].x, pair[0].y),
                v2(pair[1].x, pair[1].y),
                brush,
                sw,
                round_style,
            );
        }
    }
}

fn draw_stroke_primitive_d2d(
    rt: &ID2D1RenderTarget,
    factory: &ID2D1Factory,
    brush: &ID2D1SolidColorBrush,
    round_style: Option<&ID2D1StrokeStyle>,
    stroke: &AnnotatorStroke,
    effective_width: f32,
    width_delta: f32,
) {
    let sw = (effective_width + width_delta).max(1.0);
    match stroke.tool {
        AnnotatorTool::Pen | AnnotatorTool::Highlighter => {
            draw_freehand_stroke_d2d(rt, factory, brush, round_style, stroke, effective_width, width_delta);
        }
        AnnotatorTool::Line => {
            if let (Some(a), Some(b)) = (stroke.points.first(), stroke.points.last()) {
                unsafe {
                    rt.DrawLine(v2(a.x, a.y), v2(b.x, b.y), brush, sw, round_style);
                }
            }
        }
        AnnotatorTool::Arrow => {
            if let (Some(&a), Some(&b)) = (stroke.points.first(), stroke.points.last()) {
                let geo = compute_arrow_geometry(a, b, stroke.stroke_width);
                if !geo.valid {
                    unsafe {
                        rt.DrawLine(v2(a.x, a.y), v2(b.x, b.y), brush, sw, round_style);
                    }
                    return;
                }
                unsafe {
                    rt.DrawLine(
                        v2(geo.shaft_start.x, geo.shaft_start.y),
                        v2(geo.shaft_end.x, geo.shaft_end.y),
                        brush,
                        sw,
                        round_style,
                    );
                }
                let head = [
                    v2(geo.tip.x, geo.tip.y),
                    v2(geo.left_wing.x, geo.left_wing.y),
                    v2(geo.notch.x, geo.notch.y),
                    v2(geo.right_wing.x, geo.right_wing.y),
                ];
                draw_filled_polygon(rt, factory, brush, &head);
            }
        }
        AnnotatorTool::Rect => {
            if let (Some(a), Some(b)) = (stroke.points.first(), stroke.points.last()) {
                let x0 = a.x.min(b.x);
                let y0 = a.y.min(b.y);
                let x1 = a.x.max(b.x);
                let y1 = a.y.max(b.y);
                let r = (stroke.stroke_width * 0.45).min(3.5);
                unsafe {
                    rt.DrawRoundedRectangle(
                        &D2D1_ROUNDED_RECT {
                            rect: rect_f(x0, y0, x1, y1),
                            radiusX: r,
                            radiusY: r,
                        },
                        brush,
                        sw,
                        round_style,
                    );
                }
            }
        }
        AnnotatorTool::Ellipse => {
            if let (Some(a), Some(b)) = (stroke.points.first(), stroke.points.last()) {
                let cx = (a.x + b.x) * 0.5;
                let cy = (a.y + b.y) * 0.5;
                let rx = (b.x - a.x).abs() * 0.5;
                let ry = (b.y - a.y).abs() * 0.5;
                unsafe {
                    rt.DrawEllipse(
                        &D2D1_ELLIPSE {
                            point: v2(cx, cy),
                            radiusX: rx,
                            radiusY: ry,
                        },
                        brush,
                        sw,
                        round_style,
                    );
                }
            }
        }
        AnnotatorTool::Text | AnnotatorTool::Eraser => {}
    }
}

pub fn render_single_stroke_d2d(
    rt: &ID2D1RenderTarget,
    factory: &ID2D1Factory,
    brush: &ID2D1SolidColorBrush,
    round_style: Option<&ID2D1StrokeStyle>,
    stroke: &AnnotatorStroke,
    highlight_for_erase: bool,
) {
    if stroke.points.is_empty() {
        return;
    }
    let is_hl = stroke.tool == AnnotatorTool::Highlighter;
    let eff_w = if is_hl {
        stroke.stroke_width * HIGHLIGHTER_WIDTH_FACTOR
    } else {
        stroke.stroke_width
    };

    if highlight_for_erase {
        unsafe {
            brush.SetColor(&color_to_d2d(ColorF::rgba(1.0, 0.25, 0.25, 0.42)));
        }
        draw_stroke_primitive_d2d(rt, factory, brush, round_style, stroke, eff_w, 8.0);
    }

    if is_hl {
        // 荧光笔单层透明合成 (PushLayer opacity)，杜绝自交叠脏斑
        if let Ok(layer) = unsafe { rt.CreateLayer(None) } {
            let mut params = D2D1_LAYER_PARAMETERS {
                contentBounds: rect_f(-100_000.0, -100_000.0, 100_000.0, 100_000.0),
                geometricMask: ManuallyDrop::new(None),
                maskAntialiasMode: D2D1_ANTIALIAS_MODE_PER_PRIMITIVE,
                maskTransform: Matrix3x2::identity(),
                opacity: stroke.color.a.clamp(0.08, 0.78),
                opacityBrush: ManuallyDrop::new(None),
                layerOptions: D2D1_LAYER_OPTIONS_NONE,
            };
            unsafe {
                rt.PushLayer(&params, &layer);
                brush.SetColor(&color_to_d2d(ColorF::rgba(
                    stroke.color.r,
                    stroke.color.g,
                    stroke.color.b,
                    1.0,
                )));
                draw_stroke_primitive_d2d(rt, factory, brush, round_style, stroke, eff_w, 0.0);
                rt.PopLayer();
                ManuallyDrop::drop(&mut params.geometricMask);
                ManuallyDrop::drop(&mut params.opacityBrush);
            }
            return;
        }
    }

    unsafe {
        brush.SetColor(&color_to_d2d(stroke.color));
    }
    draw_stroke_primitive_d2d(rt, factory, brush, round_style, stroke, eff_w, 0.0);
}

fn render_laser_trail_d2d(
    rt: &ID2D1RenderTarget,
    factory: &ID2D1Factory,
    brush: &ID2D1SolidColorBrush,
    round_style: Option<&ID2D1StrokeStyle>,
    stroke: &AnnotatorStroke,
    opacity: f32,
    scale: f32,
) {
    let op = opacity.clamp(0.0, 1.0);
    let base_c = stroke.color;
    // 外层辉光脉冲
    unsafe {
        brush.SetColor(&color_to_d2d(ColorF::rgba(base_c.r, base_c.g, base_c.b, op * 0.32)));
    }
    draw_freehand_stroke_d2d(
        rt,
        factory,
        brush,
        round_style,
        stroke,
        stroke.stroke_width + 7.5 * scale,
        0.0,
    );
    // 中层霓虹光柱
    unsafe {
        brush.SetColor(&color_to_d2d(ColorF::rgba(base_c.r, base_c.g, base_c.b, op * 0.88)));
    }
    draw_freehand_stroke_d2d(
        rt,
        factory,
        brush,
        round_style,
        stroke,
        stroke.stroke_width + 1.5 * scale,
        0.0,
    );
    // 内层高亮白芯
    unsafe {
        brush.SetColor(&color_to_d2d(ColorF::rgba(1.0, 0.96, 0.96, op * 0.95)));
    }
    draw_freehand_stroke_d2d(
        rt,
        factory,
        brush,
        round_style,
        stroke,
        (stroke.stroke_width * 0.42).max(1.6 * scale),
        0.0,
    );

    if let Some(tip) = stroke.points.last() {
        unsafe {
            brush.SetColor(&color_to_d2d(ColorF::rgba(base_c.r, base_c.g, base_c.b, op * 0.45)));
            rt.FillEllipse(
                &D2D1_ELLIPSE {
                    point: v2(tip.x, tip.y),
                    radiusX: 11.0 * scale,
                    radiusY: 11.0 * scale,
                },
                brush,
            );
            brush.SetColor(&color_to_d2d(ColorF::rgba(1.0, 1.0, 1.0, op)));
            rt.FillEllipse(
                &D2D1_ELLIPSE {
                    point: v2(tip.x, tip.y),
                    radiusX: 4.5 * scale,
                    radiusY: 4.5 * scale,
                },
                brush,
            );
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn draw_outlined_text_layout(
    rt: &ID2D1RenderTarget,
    layout: &IDWriteTextLayout,
    x: f32,
    y: f32,
    fill_color: ColorF,
    outline_color: ColorF,
    dpi: f32,
    highlight_for_erase: bool,
) {
    if highlight_for_erase {
        let mut tm = Default::default();
        if unsafe { layout.GetMetrics(&mut tm) }.is_ok() {
            let pad = 6.0 * dpi;
            let rc = RectF::from_xywh(
                x - pad,
                y - pad * 0.6,
                tm.widthIncludingTrailingWhitespace.max(24.0 * dpi) + pad * 2.0,
                tm.height.max(20.0 * dpi) + pad * 1.2,
            );
            fill_rounded_rect(rt, rc, 7.0 * dpi, ColorF::rgba(1.0, 0.25, 0.25, 0.35));
        }
    }
    // 高反差 8 向双层轮廓外描边 + 轻投影（1:1 对齐高可读外描边需求，浅色字落白底/深色字落黑底均清晰锐利）
    let stroke_r = (1.35 * dpi).clamp(1.0, 2.6);
    let diag = stroke_r * std::f32::consts::FRAC_1_SQRT_2;
    let ring_col = outline_color.with_alpha(0.88);
    let offsets = [
        (-stroke_r, 0.0),
        (stroke_r, 0.0),
        (0.0, -stroke_r),
        (0.0, stroke_r),
        (-diag, -diag),
        (diag, -diag),
        (-diag, diag),
        (diag, diag),
    ];
    for (ox, oy) in offsets {
        draw_dwrite_layout(rt, PointF::new(x + ox, y + oy), layout, ring_col);
    }
    let soft_shadow = outline_color.with_alpha(0.32);
    draw_dwrite_layout(
        rt,
        PointF::new(x + 1.2 * dpi, y + 1.5 * dpi),
        layout,
        soft_shadow,
    );
    draw_dwrite_layout(rt, PointF::new(x, y), layout, fill_color);
}

#[allow(clippy::too_many_arguments)]
fn render_text_stroke_d2d(
    gfx: &SharedGraphics,
    rt: &ID2D1RenderTarget,
    brush: &ID2D1SolidColorBrush,
    dashed_style: Option<&ID2D1StrokeStyle>,
    stroke: &AnnotatorStroke,
    dpi: f32,
    highlight_for_erase: bool,
    highlight_hover: bool,
    i18n: &OverlayI18n,
) {
    let Some(origin) = stroke.points.first() else {
        return;
    };
    if stroke.text.is_empty() {
        return;
    }
    let scaled_size = stroke.font_size.clamp(14.0, 72.0) * dpi;
    let Ok(fmt) = overlay_text_format(
        &gfx.dwrite_factory,
        None,
        scaled_size,
        TextWeight::Bold,
        TextAlign::Leading,
        TextParaAlign::Near,
        true,
        i18n,
    ) else {
        return;
    };
    let Ok(layout) = create_dwrite_layout(&gfx.dwrite_factory, &stroke.text, &fmt, 1200.0 * dpi, 4096.0)
    else {
        return;
    };

    if highlight_hover && !highlight_for_erase {
        let mut tm = Default::default();
        if unsafe { layout.GetMetrics(&mut tm) }.is_ok() {
            let pad = 6.0 * dpi;
            let bw = tm.widthIncludingTrailingWhitespace.max(24.0 * dpi);
            let bh = tm.height.max(scaled_size * 1.25);
            let rc = rect_f(
                origin.x - pad,
                origin.y - pad * 0.7,
                origin.x + bw + pad,
                origin.y + bh + pad * 0.7,
            );
            unsafe {
                brush.SetColor(&color_to_d2d(ColorF::rgb_u8(15, 23, 42, 0.22)));
                rt.FillRoundedRectangle(&rounded_rect(rc, 7.0 * dpi), brush);
                brush.SetColor(&color_to_d2d(ColorF::rgb_u8(96, 165, 250, 0.88)));
                rt.DrawRoundedRectangle(&rounded_rect(rc, 7.0 * dpi), brush, 1.3 * dpi, dashed_style);
            }
        }
    }

    let outline_c = resolve_high_contrast_outline_color(stroke.color);
    draw_outlined_text_layout(
        rt,
        &layout,
        origin.x,
        origin.y,
        stroke.color,
        outline_c,
        dpi,
        highlight_for_erase,
    );
}

#[allow(clippy::too_many_arguments)]
fn render_active_text_editor_d2d(
    gfx: &SharedGraphics,
    rt: &ID2D1RenderTarget,
    brush: &ID2D1SolidColorBrush,
    round_style: Option<&ID2D1StrokeStyle>,
    dashed_style: Option<&ID2D1StrokeStyle>,
    editor: &ActiveTextEditorView,
    canvas_w: f32,
    canvas_h: f32,
    dpi: f32,
    i18n: &OverlayI18n,
) {
    let scaled_size = editor.font_size.clamp(14.0, 72.0) * dpi;
    let max_w = (canvas_w - editor.origin.x - 24.0 * dpi).max(220.0 * dpi);
    let Ok(fmt) = overlay_text_format(
        &gfx.dwrite_factory,
        None,
        scaled_size,
        TextWeight::Bold,
        TextAlign::Leading,
        TextParaAlign::Near,
        true,
        i18n,
    ) else {
        return;
    };

    let layout = if !editor.display_text.is_empty() {
        create_dwrite_layout(&gfx.dwrite_factory, &editor.display_text, &fmt, max_w, 4096.0).ok()
    } else {
        None
    };

    if let Some(ref lay) = layout
        && editor.comp_len_chars > 0
    {
        let u16_start = editor
            .display_text
            .chars()
            .take(editor.comp_start_chars)
            .map(char::len_utf16)
            .sum::<usize>() as u32;
        let u16_len = editor
            .display_text
            .chars()
            .skip(editor.comp_start_chars)
            .take(editor.comp_len_chars)
            .map(char::len_utf16)
            .sum::<usize>() as u32;
        if u16_len > 0 {
            unsafe {
                let _ = lay.SetUnderline(
                    true,
                    DWRITE_TEXT_RANGE {
                        startPosition: u16_start,
                        length: u16_len,
                    },
                );
            }
        }
    }

    let (text_w, text_h) = if let Some(ref lay) = layout {
        let mut tm = Default::default();
        if unsafe { lay.GetMetrics(&mut tm) }.is_ok() {
            (
                tm.widthIncludingTrailingWhitespace.max(scaled_size * 0.9),
                tm.height.max(scaled_size * 1.32),
            )
        } else {
            (scaled_size * 2.0, scaled_size * 1.32)
        }
    } else {
        (scaled_size * 2.0, scaled_size * 1.32)
    };

    let pad_x = 10.0 * dpi;
    let pad_y = 6.0 * dpi;
    let box_rect = RectF::new(
        editor.origin.x - pad_x,
        editor.origin.y - pad_y,
        (editor.origin.x + text_w.max(148.0 * dpi)) + pad_x,
        editor.origin.y + text_h + pad_y,
    );
    let box_d2d = rect_f_to_d2d(box_rect);
    let rad = 9.0 * dpi;

    unsafe {
        brush.SetColor(&color_to_d2d(ColorF::rgb_u8(15, 23, 42, 0.42)));
        rt.FillRoundedRectangle(&rounded_rect(box_d2d, rad), brush);
        brush.SetColor(&color_to_d2d(ColorF::rgb_u8(96, 165, 250, 0.92)));
        rt.DrawRoundedRectangle(&rounded_rect(box_d2d, rad), brush, 1.35 * dpi, dashed_style);
    }

    // 选区高亮块
    if let Some(ref lay) = layout
        && editor.comp_len_chars == 0
        && editor.sel_end_chars > editor.sel_start_chars
    {
        let u16_start = editor
            .display_text
            .chars()
            .take(editor.sel_start_chars)
            .map(char::len_utf16)
            .sum::<usize>() as u32;
        let u16_len = editor
            .display_text
            .chars()
            .skip(editor.sel_start_chars)
            .take(editor.sel_end_chars - editor.sel_start_chars)
            .map(char::len_utf16)
            .sum::<usize>() as u32;
        let mut actual_count = 0u32;
        unsafe {
            let _ = lay.HitTestTextRange(
                u16_start,
                u16_len,
                editor.origin.x,
                editor.origin.y,
                None,
                &mut actual_count,
            );
            if actual_count > 0 {
                let mut hts = vec![DWRITE_HIT_TEST_METRICS::default(); actual_count as usize];
                if lay
                    .HitTestTextRange(
                        u16_start,
                        u16_len,
                        editor.origin.x,
                        editor.origin.y,
                        Some(&mut hts),
                        &mut actual_count,
                    )
                    .is_ok()
                {
                    brush.SetColor(&color_to_d2d(ColorF::rgb_u8(59, 130, 246, 0.42)));
                    for m in hts.iter().take(actual_count as usize) {
                        let hw = m.width.max(4.0 * dpi);
                        rt.FillRoundedRectangle(
                            &rounded_rect(rect_f(m.left, m.top, m.left + hw, m.top + m.height), 3.0 * dpi),
                            brush,
                        );
                    }
                }
            }
        }
    }

    // 文本或占位提示
    if let Some(ref lay) = layout {
        let outline_c = resolve_high_contrast_outline_color(editor.color);
        draw_outlined_text_layout(
            rt,
            lay,
            editor.origin.x,
            editor.origin.y,
            editor.color,
            outline_c,
            dpi,
            false,
        );
    } else {
        let placeholder = i18n.tr("输入文本备注...", "Type note...");
        if let Ok(ph_lay) = create_dwrite_layout(&gfx.dwrite_factory, &placeholder, &fmt, max_w, 128.0) {
            draw_dwrite_layout(
                rt,
                PointF::new(editor.origin.x, editor.origin.y),
                &ph_lay,
                ColorF::rgb_u8(226, 232, 240, 0.62),
            );
        }
    }

    // 闪烁竖线光标
    if editor.caret_visible {
        let mut cx = editor.origin.x;
        let mut cy = editor.origin.y;
        let mut line_h = scaled_size * 1.25;
        if let Some(ref lay) = layout {
            let u16_caret = editor
                .display_text
                .chars()
                .take(editor.caret_chars)
                .map(char::len_utf16)
                .sum::<usize>() as u32;
            let mut hx = 0.0f32;
            let mut hy = 0.0f32;
            let mut htm = DWRITE_HIT_TEST_METRICS::default();
            if unsafe { lay.HitTestTextPosition(u16_caret, false, &mut hx, &mut hy, &mut htm) }.is_ok() {
                cx = editor.origin.x + hx;
                cy = editor.origin.y + hy;
                if htm.height > 1.0 {
                    line_h = htm.height;
                }
            }
        }
        let top_y = cy + 1.0 * dpi;
        let bot_y = cy + (line_h - 2.0 * dpi).max(14.0 * dpi);
        unsafe {
            brush.SetColor(&color_to_d2d(ColorF::rgb_u8(15, 23, 42, 0.78)));
            rt.DrawLine(v2(cx, top_y), v2(cx, bot_y), brush, 3.6 * dpi, round_style);
            brush.SetColor(&color_to_d2d(ColorF::rgba(1.0, 1.0, 1.0, 0.98)));
            rt.DrawLine(v2(cx, top_y), v2(cx, bot_y), brush, 1.85 * dpi, round_style);
        }
    }

    // 底部轻提示胶囊
    let hint = i18n.tr(
        "Enter 换行 · Ctrl+Enter 完成 · 滚轮调字号",
        "Enter Newline · Ctrl+Enter Done · Scroll Size",
    );
    let hint_w = (hint.chars().count() as f32 * 9.6 * dpi + 28.0 * dpi).clamp(210.0 * dpi, 460.0 * dpi);
    let hint_h = 24.0 * dpi;
    let mut hint_x = box_rect.left;
    let mut hint_y = box_rect.bottom + 6.0 * dpi;
    if hint_y + hint_h > canvas_h - 8.0 * dpi {
        hint_y = (box_rect.top - hint_h - 6.0 * dpi).max(4.0 * dpi);
    }
    if hint_x + hint_w > canvas_w - 8.0 * dpi {
        hint_x = (canvas_w - hint_w - 8.0 * dpi).max(4.0 * dpi);
    }
    draw_badge_pill_d2d(
        gfx,
        rt,
        RectF::from_xywh(hint_x, hint_y, hint_w, hint_h),
        6.0 * dpi,
        &hint,
        ColorF::rgb_u8(15, 23, 42, 0.86),
        Some(ColorF::rgba(1.0, 1.0, 1.0, 0.16)),
        ColorF::rgb_u8(226, 232, 240, 0.95),
        11.8 * dpi,
        i18n,
    );
}

fn render_drawing_cursor_d2d(
    rt: &ID2D1RenderTarget,
    brush: &ID2D1SolidColorBrush,
    dashed_style: Option<&ID2D1StrokeStyle>,
    cur: AnnotatorCursorView,
    dpi: f32,
) {
    if cur.tool == AnnotatorTool::Text && !cur.laser_active {
        return;
    }
    if cur.laser_active {
        unsafe {
            brush.SetColor(&color_to_d2d(ColorF::rgba(cur.color.r, cur.color.g, cur.color.b, 0.28)));
            rt.FillEllipse(
                &D2D1_ELLIPSE {
                    point: v2(cur.x, cur.y),
                    radiusX: 11.0 * dpi,
                    radiusY: 11.0 * dpi,
                },
                brush,
            );
            brush.SetColor(&color_to_d2d(cur.color.with_alpha(0.95)));
            rt.FillEllipse(
                &D2D1_ELLIPSE {
                    point: v2(cur.x, cur.y),
                    radiusX: 4.0 * dpi,
                    radiusY: 4.0 * dpi,
                },
                brush,
            );
        }
        return;
    }
    if cur.tool == AnnotatorTool::Eraser {
        let er = 11.0 * dpi;
        unsafe {
            brush.SetColor(&color_to_d2d(ColorF::rgba(1.0, 0.28, 0.28, 0.16)));
            rt.FillEllipse(
                &D2D1_ELLIPSE {
                    point: v2(cur.x, cur.y),
                    radiusX: er,
                    radiusY: er,
                },
                brush,
            );
            brush.SetColor(&color_to_d2d(ColorF::rgba(1.0, 0.35, 0.35, 0.92)));
            rt.DrawEllipse(
                &D2D1_ELLIPSE {
                    point: v2(cur.x, cur.y),
                    radiusX: er,
                    radiusY: er,
                },
                brush,
                1.6 * dpi,
                dashed_style,
            );
        }
        return;
    }
    let r = if cur.tool == AnnotatorTool::Highlighter {
        cur.stroke_width * HIGHLIGHTER_WIDTH_FACTOR * 0.5
    } else {
        (cur.stroke_width * 0.5).max(3.5)
    };
    unsafe {
        brush.SetColor(&color_to_d2d(ColorF::rgba(0.05, 0.06, 0.08, 0.72)));
        rt.DrawEllipse(
            &D2D1_ELLIPSE {
                point: v2(cur.x, cur.y),
                radiusX: r + 1.0,
                radiusY: r + 1.0,
            },
            brush,
            2.2,
            None,
        );
        brush.SetColor(&color_to_d2d(cur.color.with_alpha(0.95)));
        rt.DrawEllipse(
            &D2D1_ELLIPSE {
                point: v2(cur.x, cur.y),
                radiusX: r,
                radiusY: r,
            },
            brush,
            1.5,
            None,
        );
    }
}

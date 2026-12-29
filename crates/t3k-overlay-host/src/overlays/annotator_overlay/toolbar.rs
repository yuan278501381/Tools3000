//! 屏幕实时画图可拖拽悬浮工具栏 (`annotator_overlay/toolbar.rs` — `Tools3000_ScreenAnnotatorToolbar`)。
//!
//! 1:1 复刻 `main:src/ui/ScreenAnnotatorTypes.h` 与 `ScreenAnnotatorOverlay.cpp::renderToolbar`：
//! - 精确 8 大工具 (`Pen` / `Highlighter` / `Line` / `Arrow` / `Rect` / `Ellipse` / `Text` / `Eraser`) 含 `1..8` 快捷键角标；
//! - 6 色高对比色板圆点 + 线宽/字号胶囊 + 5 动作键 (`TogglePassthrough` / `Undo` / `Redo` / `Clear` / `Close`)；
//! - 微晶磨砂炭黑胶囊（三层柔和投影、`rgb(26,29,38,0.94) -> rgb(14,16,22,0.96)`、穿透态冰蓝高光边框 `rgb(56,189,248,0.55)`）；
//! - 零多余下方状态胶囊与未授权按钮。

use t3k_graphics::{
    ColorF, FloatingOverlayStyle, GlassBackdropContext, PointF, RectF, RectI, ThemePalette,
    VectorIconId,
};
use t3k_overlays::screen_annotator::resolve_annotator_color;
use t3k_overlays::{ANNOTATOR_COLOR_PALETTE, AnnotatorMode, AnnotatorTool};
use windows::Win32::Graphics::Direct2D::Common::D2D1_GRADIENT_STOP;
use windows::Win32::Graphics::Direct2D::{
    D2D1_ELLIPSE, D2D1_EXTEND_MODE_CLAMP, D2D1_GAMMA_2_2, D2D1_LINEAR_GRADIENT_BRUSH_PROPERTIES,
    ID2D1RenderTarget,
};
use windows_numerics::Vector2;

use crate::native_win::{color_to_d2d, rect_f_to_d2d, render_vector_icon_d2d};
use crate::overlay_i18n::OverlayI18n;
use crate::overlays::annotator_overlay::render::AnnotatorBoardMode;
use crate::overlays::shared_ui::{
    draw_dwrite_text, draw_ellipse, draw_line, draw_rounded_rect, fill_ellipse, fill_rounded_rect,
    overlay_dpi_scaled_font_px, overlay_text_format, rtl_rect,
};
use crate::render::d2d::{SharedGraphics, TextAlign, TextParaAlign, TextWeight, rounded_rect};

/// 工具栏可交互项枚举（1:1 对齐 `main:ScreenAnnotatorTypes.h::ToolbarItemKind`）。
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum ToolbarItemKind {
    #[default]
    None,
    Grip,
    ToolPen,
    ToolHighlighter,
    ToolLine,
    ToolArrow,
    ToolRect,
    ToolEllipse,
    ToolText,
    ToolEraser,
    Color0,
    Color1,
    Color2,
    Color3,
    Color4,
    Color5,
    StrokeWidthBadge,
    TogglePassthrough,
    Undo,
    Redo,
    Clear,
    Close,
}

/// 跨 DPI / RTL 工具栏几何布局快照（1:1 对齐 `main:AnnotatorToolbarLayout`）。
#[derive(Debug, Clone, Default)]
pub struct AnnotatorToolbarLayout {
    pub window_width: i32,
    pub window_height: i32,
    pub corner_radius: f32,
    pub capsule_rect: RectF,
    pub grip_rect: RectF,
    pub tool_rects: [RectF; 8],
    pub color_rects: [RectF; 6],
    pub width_badge_rect: RectF,
    pub passthrough_rect: RectF,
    pub undo_rect: RectF,
    pub redo_rect: RectF,
    pub clear_rect: RectF,
    pub close_rect: RectF,
    pub divider_xs: [f32; 3],
}

/// 渲染悬浮工具栏所需完整只读状态。
#[derive(Debug, Clone)]
pub struct AnnotatorToolbarRenderState {
    pub mode: AnnotatorMode,
    pub active_tool: AnnotatorTool,
    pub laser_active: bool,
    pub color_hex: String,
    pub stroke_width: f32,
    pub font_size: f32,
    pub is_editing_text: bool,
    #[allow(dead_code)]
    pub board_mode: AnnotatorBoardMode,
    pub can_undo: bool,
    pub can_redo: bool,
    pub has_strokes: bool,
    pub hovered: ToolbarItemKind,
    pub pressed: ToolbarItemKind,
    pub dpi_scale: f32,
    #[allow(dead_code)]
    pub show_status_pill: bool,
}

/// 返回本地化工具名称（严格对齐 `SPEC.md` §4.2 键名）。
#[allow(dead_code)]
pub fn tool_localized_name(tool: AnnotatorTool, laser_active: bool, i18n: &OverlayI18n) -> String {
    if laser_active {
        return i18n.tr("激光笔", "Laser");
    }
    match tool {
        AnnotatorTool::Pen => i18n.tr("画笔", "Pen"),
        AnnotatorTool::Highlighter => i18n.tr("荧光划线", "Highlighter"),
        AnnotatorTool::Line => i18n.tr("直线", "Line"),
        AnnotatorTool::Arrow => i18n.tr("箭头", "Arrow"),
        AnnotatorTool::Rect => i18n.tr("矩形框", "Rectangle"),
        AnnotatorTool::Ellipse => i18n.tr("椭圆", "Ellipse"),
        AnnotatorTool::Text => i18n.tr("文本", "Text"),
        AnnotatorTool::Eraser => i18n.tr("橡皮擦", "Eraser"),
    }
}

#[allow(dead_code)]
pub fn mode_localized_name(mode: AnnotatorMode, i18n: &OverlayI18n) -> String {
    match mode {
        AnnotatorMode::Passthrough => i18n.tr("鼠标穿透 (F9)", "Passthrough (F9)"),
        AnnotatorMode::Drawing | AnnotatorMode::Inactive => i18n.tr("交互模式", "Interactive"),
    }
}

/// 返回屏幕画笔工具栏指定按钮的悬停提示文案与独立快捷键键帽（对齐 `main:ScreenAnnotatorTypes.h` 键位映射）。
pub fn toolbar_item_tooltip(
    item: ToolbarItemKind,
    is_text_mode: bool,
    passthrough: bool,
    i18n: &OverlayI18n,
) -> Option<(String, Option<&'static str>)> {
    match item {
        ToolbarItemKind::None => None,
        ToolbarItemKind::Grip => Some((i18n.tr("拖动工具栏", "Drag toolbar"), None)),
        ToolbarItemKind::ToolPen => Some((i18n.tr("画笔", "Pen"), Some("1"))),
        ToolbarItemKind::ToolHighlighter => Some((i18n.tr("荧光划线", "Highlighter"), Some("2"))),
        ToolbarItemKind::ToolLine => Some((i18n.tr("直线", "Line"), Some("3"))),
        ToolbarItemKind::ToolArrow => Some((i18n.tr("箭头", "Arrow"), Some("4"))),
        ToolbarItemKind::ToolRect => Some((i18n.tr("矩形框", "Rectangle"), Some("5"))),
        ToolbarItemKind::ToolEllipse => Some((i18n.tr("椭圆", "Ellipse"), Some("6"))),
        ToolbarItemKind::ToolText => Some((i18n.tr("文本", "Text"), Some("7"))),
        ToolbarItemKind::ToolEraser => Some((i18n.tr("橡皮擦", "Eraser"), Some("8"))),
        ToolbarItemKind::Color0 => Some((i18n.tr("红色", "Red"), Some("R"))),
        ToolbarItemKind::Color1 => Some((i18n.tr("蓝色", "Blue"), Some("B"))),
        ToolbarItemKind::Color2 => Some((i18n.tr("黄色", "Yellow"), Some("Y"))),
        ToolbarItemKind::Color3 => Some((i18n.tr("绿色", "Green"), Some("G"))),
        ToolbarItemKind::Color4 => Some((i18n.tr("橙色", "Orange"), Some("O"))),
        ToolbarItemKind::Color5 => Some((i18n.tr("白色", "White"), Some("W"))),
        ToolbarItemKind::StrokeWidthBadge => Some((
            if is_text_mode {
                i18n.tr("字号 · 点击/滚轮调节", "Font size · Click/Wheel")
            } else {
                i18n.tr("线宽 · 点击/滚轮调节", "Stroke width · Click/Wheel")
            },
            Some("[ / ]"),
        )),
        ToolbarItemKind::TogglePassthrough => Some((
            if passthrough {
                i18n.tr("恢复标注绘图", "Resume drawing")
            } else {
                i18n.tr("鼠标穿透桌面", "Mouse passthrough")
            },
            Some("F9"),
        )),
        ToolbarItemKind::Undo => Some((i18n.tr("撤销", "Undo"), Some("Ctrl+Z"))),
        ToolbarItemKind::Redo => Some((i18n.tr("重做", "Redo"), Some("Ctrl+Y"))),
        ToolbarItemKind::Clear => Some((i18n.tr("清空画布", "Clear canvas"), Some("E"))),
        ToolbarItemKind::Close => Some((i18n.tr("退出标注", "Exit annotator"), Some("Esc"))),
    }
}

/// 返回工具栏指定交互项的局部锚点矩形（供悬停 Tooltip 精确居中对齐防遮挡）。
pub fn toolbar_item_anchor_rect(
    layout: &AnnotatorToolbarLayout,
    item: ToolbarItemKind,
) -> Option<RectF> {
    match item {
        ToolbarItemKind::None => None,
        ToolbarItemKind::Grip => Some(layout.grip_rect),
        ToolbarItemKind::ToolPen => Some(layout.tool_rects[0]),
        ToolbarItemKind::ToolHighlighter => Some(layout.tool_rects[1]),
        ToolbarItemKind::ToolLine => Some(layout.tool_rects[2]),
        ToolbarItemKind::ToolArrow => Some(layout.tool_rects[3]),
        ToolbarItemKind::ToolRect => Some(layout.tool_rects[4]),
        ToolbarItemKind::ToolEllipse => Some(layout.tool_rects[5]),
        ToolbarItemKind::ToolText => Some(layout.tool_rects[6]),
        ToolbarItemKind::ToolEraser => Some(layout.tool_rects[7]),
        ToolbarItemKind::Color0 => Some(layout.color_rects[0]),
        ToolbarItemKind::Color1 => Some(layout.color_rects[1]),
        ToolbarItemKind::Color2 => Some(layout.color_rects[2]),
        ToolbarItemKind::Color3 => Some(layout.color_rects[3]),
        ToolbarItemKind::Color4 => Some(layout.color_rects[4]),
        ToolbarItemKind::Color5 => Some(layout.color_rects[5]),
        ToolbarItemKind::StrokeWidthBadge => Some(layout.width_badge_rect),
        ToolbarItemKind::TogglePassthrough => Some(layout.passthrough_rect),
        ToolbarItemKind::Undo => Some(layout.undo_rect),
        ToolbarItemKind::Redo => Some(layout.redo_rect),
        ToolbarItemKind::Clear => Some(layout.clear_rect),
        ToolbarItemKind::Close => Some(layout.close_rect),
    }
}

/// 求解跨 DPI / RTL 对齐的悬浮工具栏矩形布局（1:1 复刻 `main:ScreenAnnotatorTypes.h::computeAnnotatorToolbarLayout`）。
pub fn compute_annotator_toolbar_layout(dpi_scale: f32, is_rtl: bool) -> AnnotatorToolbarLayout {
    let s = dpi_scale.clamp(0.75, 4.0);
    let outer_margin = 10.0 * s;
    let pad_x = 10.0 * s;
    let cap_h = 44.0 * s;
    let btn_sz = 30.0 * s;
    let btn_gap = 3.0 * s;
    let color_sz = 22.0 * s;
    let color_gap = 4.0 * s;
    let grip_w = 14.0 * s;
    let width_badge_w = 40.0 * s;
    let div_gap = 11.0 * s;

    let mut x = outer_margin + pad_x;
    let top_y = outer_margin;
    let btn_y = top_y + (cap_h - btn_sz) * 0.5;
    let color_y = top_y + (cap_h - color_sz) * 0.5;

    let grip_ltr = RectF::from_xywh(x, btn_y, grip_w, btn_sz);
    x += grip_w + 4.0 * s;

    let mut tools_ltr = [RectF::default(); 8];
    for (i, slot) in tools_ltr.iter_mut().enumerate() {
        *slot = RectF::from_xywh(x, btn_y, btn_sz, btn_sz);
        x += btn_sz + if i + 1 < 8 { btn_gap } else { 0.0 };
    }

    let div0_ltr = x + div_gap * 0.5;
    x += div_gap;

    let mut colors_ltr = [RectF::default(); 6];
    for (i, slot) in colors_ltr.iter_mut().enumerate() {
        *slot = RectF::from_xywh(x, color_y, color_sz, color_sz);
        x += color_sz + if i + 1 < 6 { color_gap } else { 0.0 };
    }

    let div1_ltr = x + div_gap * 0.5;
    x += div_gap;

    let width_ltr = RectF::from_xywh(x, btn_y, width_badge_w, btn_sz);
    x += width_badge_w;

    let div2_ltr = x + div_gap * 0.5;
    x += div_gap;

    let passthrough_ltr = RectF::from_xywh(x, btn_y, btn_sz, btn_sz);
    x += btn_sz + btn_gap;
    let undo_ltr = RectF::from_xywh(x, btn_y, btn_sz, btn_sz);
    x += btn_sz + btn_gap;
    let redo_ltr = RectF::from_xywh(x, btn_y, btn_sz, btn_sz);
    x += btn_sz + btn_gap;
    let clear_ltr = RectF::from_xywh(x, btn_y, btn_sz, btn_sz);
    x += btn_sz + btn_gap;
    let close_ltr = RectF::from_xywh(x, btn_y, btn_sz, btn_sz);
    x += btn_sz + pad_x;

    let capsule_rect = RectF::new(outer_margin, top_y, x, top_y + cap_h);
    let win_w = (capsule_rect.right + outer_margin).ceil() as i32;
    let win_h = (capsule_rect.bottom + outer_margin).ceil() as i32;

    let mirror = |r: RectF| rtl_rect(capsule_rect, r, is_rtl);
    let mirror_div = |dx: f32| -> f32 {
        if is_rtl {
            capsule_rect.left + capsule_rect.width() - (dx - capsule_rect.left)
        } else {
            dx
        }
    };

    let mut tool_rects = [RectF::default(); 8];
    for (i, r) in tools_ltr.iter().enumerate() {
        tool_rects[i] = mirror(*r);
    }
    let mut color_rects = [RectF::default(); 6];
    for (i, r) in colors_ltr.iter().enumerate() {
        color_rects[i] = mirror(*r);
    }

    AnnotatorToolbarLayout {
        window_width: win_w,
        window_height: win_h,
        corner_radius: 14.0 * s,
        capsule_rect,
        grip_rect: mirror(grip_ltr),
        tool_rects,
        color_rects,
        width_badge_rect: mirror(width_ltr),
        passthrough_rect: mirror(passthrough_ltr),
        undo_rect: mirror(undo_ltr),
        redo_rect: mirror(redo_ltr),
        clear_rect: mirror(clear_ltr),
        close_rect: mirror(close_ltr),
        divider_xs: [
            mirror_div(div0_ltr),
            mirror_div(div1_ltr),
            mirror_div(div2_ltr),
        ],
    }
}

/// 坐标命中检测。
pub fn hit_test_toolbar_item(layout: &AnnotatorToolbarLayout, x: f32, y: f32) -> ToolbarItemKind {
    let contains = |r: RectF, pad: f32| {
        x >= r.left - pad && x <= r.right + pad && y >= r.top - pad && y <= r.bottom + pad
    };
    if contains(layout.grip_rect, 2.0) {
        return ToolbarItemKind::Grip;
    }
    let tool_kinds = [
        ToolbarItemKind::ToolPen,
        ToolbarItemKind::ToolHighlighter,
        ToolbarItemKind::ToolLine,
        ToolbarItemKind::ToolArrow,
        ToolbarItemKind::ToolRect,
        ToolbarItemKind::ToolEllipse,
        ToolbarItemKind::ToolText,
        ToolbarItemKind::ToolEraser,
    ];
    for (idx, r) in layout.tool_rects.iter().enumerate() {
        if contains(*r, 0.5) {
            return tool_kinds[idx];
        }
    }
    let color_kinds = [
        ToolbarItemKind::Color0,
        ToolbarItemKind::Color1,
        ToolbarItemKind::Color2,
        ToolbarItemKind::Color3,
        ToolbarItemKind::Color4,
        ToolbarItemKind::Color5,
    ];
    for (idx, r) in layout.color_rects.iter().enumerate() {
        if contains(*r, 1.5) {
            return color_kinds[idx];
        }
    }
    if contains(layout.width_badge_rect, 0.5) {
        return ToolbarItemKind::StrokeWidthBadge;
    }
    if contains(layout.passthrough_rect, 0.5) {
        return ToolbarItemKind::TogglePassthrough;
    }
    if contains(layout.undo_rect, 0.5) {
        return ToolbarItemKind::Undo;
    }
    if contains(layout.redo_rect, 0.5) {
        return ToolbarItemKind::Redo;
    }
    if contains(layout.clear_rect, 0.5) {
        return ToolbarItemKind::Clear;
    }
    if contains(layout.close_rect, 0.5) {
        return ToolbarItemKind::Close;
    }
    ToolbarItemKind::None
}

/// 计算默认工具栏停靠位置（顶部水平居中）。
pub fn compute_default_toolbar_position(
    work_area: RectI,
    win_w: i32,
    win_h: i32,
    dpi_scale: f32,
) -> RectI {
    let s = dpi_scale.clamp(0.75, 4.0);
    let top_offset = (14.0 * s).round() as i32;
    let work_w = work_area.width().max(win_w);
    let work_h = work_area.height().max(win_h);
    let x = work_area.left + (work_w - win_w) / 2;
    let max_y = (work_area.top + work_h - win_h).max(work_area.top);
    let y = (work_area.top + top_offset).clamp(work_area.top, max_y);
    RectI::from_xywh(x, y, win_w, win_h)
}

/// 纯 D2D 渲染悬浮工具栏（1:1 复刻 `main:src/ui/ScreenAnnotatorOverlay.cpp::renderToolbar`）。
#[allow(clippy::too_many_arguments)]
pub fn render_annotator_toolbar_scene_d2d(
    gfx: &SharedGraphics,
    rt: &ID2D1RenderTarget,
    origin: (f32, f32),
    layout: &AnnotatorToolbarLayout,
    state: &AnnotatorToolbarRenderState,
    _palette: &ThemePalette,
    _floating_style: FloatingOverlayStyle,
    _backdrop: Option<&GlassBackdropContext>,
    i18n: &OverlayI18n,
) {
    let s = state.dpi_scale.clamp(0.75, 4.0);
    let ox = origin.0;
    let oy = origin.1;
    let shift = |r: RectF| RectF::new(r.left + ox, r.top + oy, r.right + ox, r.bottom + oy);
    let cap = shift(layout.capsule_rect);
    let rad = layout.corner_radius;
    let passthrough = state.mode == AnnotatorMode::Passthrough;

    // 1. 三层柔和弥散外投影 + 微晶磨砂炭黑垂直渐变背景 + 穿透冰蓝/微光边框
    for i in (1..=3).rev() {
        let ex = (i as f32) * 1.8 * s;
        let oy_s = (i as f32) * 1.1 * s;
        let alpha = match i {
            1 => 0.24,
            2 => 0.14,
            _ => 0.07,
        };
        let sr = RectF::new(
            cap.left - ex,
            cap.top - ex * 0.5 + oy_s,
            cap.right + ex,
            cap.bottom + ex + oy_s,
        );
        fill_rounded_rect(rt, sr, rad + ex * 0.6, ColorF::rgba(0.0, 0.0, 0.0, alpha));
    }

    let bg_stops = [
        D2D1_GRADIENT_STOP {
            position: 0.0,
            color: color_to_d2d(ColorF::rgb_u8(26, 29, 38, 0.94)),
        },
        D2D1_GRADIENT_STOP {
            position: 1.0,
            color: color_to_d2d(ColorF::rgb_u8(14, 16, 22, 0.96)),
        },
    ];
    let bg_props = D2D1_LINEAR_GRADIENT_BRUSH_PROPERTIES {
        startPoint: Vector2 { x: 0.0, y: cap.top },
        endPoint: Vector2 {
            x: 0.0,
            y: cap.bottom,
        },
    };
    let mut filled_bg = false;
    unsafe {
        if let Ok(sc) = rt.CreateGradientStopCollection(
            &bg_stops,
            D2D1_GAMMA_2_2,
            D2D1_EXTEND_MODE_CLAMP,
        ) && let Ok(brush) = rt.CreateLinearGradientBrush(&bg_props, None, &sc)
        {
            rt.FillRoundedRectangle(&rounded_rect(rect_f_to_d2d(cap), rad), &brush);
            filled_bg = true;
        }
    }
    if !filled_bg {
        fill_rounded_rect(rt, cap, rad, ColorF::rgb_u8(20, 22, 30, 0.95));
    }

    let border_col = if passthrough {
        ColorF::rgb_u8(56, 189, 248, 0.55)
    } else {
        ColorF::rgba(1.0, 1.0, 1.0, 0.16)
    };
    draw_rounded_rect(rt, cap, rad, 1.15 * s, border_col);

    // 2. 左侧 6 点拖动手柄
    let grip_r = shift(layout.grip_rect);
    let grip_col = if state.hovered == ToolbarItemKind::Grip {
        ColorF::rgb_u8(226, 232, 240, 0.85)
    } else {
        ColorF::rgb_u8(148, 163, 184, 0.45)
    };
    for row in -1..=1 {
        for col in 0..=1 {
            let gx = grip_r.center().x + if col == 0 { -2.2 } else { 2.2 } * s;
            let gy = grip_r.center().y + (row as f32) * 4.2 * s;
            fill_ellipse(rt, PointF::new(gx, gy), 1.15 * s, 1.15 * s, grip_col);
        }
    }

    // 3. 8 大矢量工具按钮（1..8 快捷键角标）
    let tool_specs: [(ToolbarItemKind, VectorIconId, bool); 8] = [
        (
            ToolbarItemKind::ToolPen,
            VectorIconId::ToolPen,
            !passthrough && !state.laser_active && state.active_tool == AnnotatorTool::Pen,
        ),
        (
            ToolbarItemKind::ToolHighlighter,
            VectorIconId::ToolHighlight,
            !passthrough && !state.laser_active && state.active_tool == AnnotatorTool::Highlighter,
        ),
        (
            ToolbarItemKind::ToolLine,
            VectorIconId::ToolLine,
            !passthrough && !state.laser_active && state.active_tool == AnnotatorTool::Line,
        ),
        (
            ToolbarItemKind::ToolArrow,
            VectorIconId::ToolArrow,
            !passthrough && !state.laser_active && state.active_tool == AnnotatorTool::Arrow,
        ),
        (
            ToolbarItemKind::ToolRect,
            VectorIconId::ToolRectangle,
            !passthrough && !state.laser_active && state.active_tool == AnnotatorTool::Rect,
        ),
        (
            ToolbarItemKind::ToolEllipse,
            VectorIconId::ToolEllipse,
            !passthrough && !state.laser_active && state.active_tool == AnnotatorTool::Ellipse,
        ),
        (
            ToolbarItemKind::ToolText,
            VectorIconId::ToolText,
            !passthrough && !state.laser_active && state.active_tool == AnnotatorTool::Text,
        ),
        (
            ToolbarItemKind::ToolEraser,
            VectorIconId::ToolEraser,
            !passthrough && !state.laser_active && state.active_tool == AnnotatorTool::Eraser,
        ),
    ];

    let badge_fmt = overlay_text_format(
        &gfx.dwrite_factory,
        None,
        (8.5 * s).max(7.5),
        TextWeight::SemiBold,
        TextAlign::Trailing,
        TextParaAlign::Far,
        false,
        i18n,
    )
    .ok();

    for (idx, (kind, icon, selected)) in tool_specs.iter().enumerate() {
        let r = shift(layout.tool_rects[idx]);
        let hovered = state.hovered == *kind;
        let pressed = state.pressed == *kind;
        if *selected || hovered || pressed {
            let bg = if *selected {
                ColorF::rgb_u8(59, 130, 246, if pressed { 0.36 } else { 0.26 })
            } else {
                ColorF::rgba(1.0, 1.0, 1.0, if pressed { 0.18 } else { 0.10 })
            };
            fill_rounded_rect(rt, r, 8.0 * s, bg);
            if *selected {
                draw_rounded_rect(rt, r, 8.0 * s, 1.1 * s, ColorF::rgb_u8(96, 165, 250, 0.72));
            }
        }
        let icon_col = if *selected {
            ColorF::rgb_u8(248, 250, 252, 0.98)
        } else if hovered {
            ColorF::rgb_u8(241, 245, 249, 0.96)
        } else {
            ColorF::rgb_u8(203, 213, 225, 0.88)
        };
        let icon_rc = r.inset(7.2 * s, 7.2 * s);
        render_vector_icon_d2d(gfx, rt, *icon, icon_rc, icon_col, Some((1.55 * s).max(1.35)));
        if let Some(ref fmt) = badge_fmt {
            let num_str = (idx + 1).to_string();
            let badge_rc = RectF::new(r.left, r.top, r.right - 2.2 * s, r.bottom - 1.2 * s);
            let badge_col = if *selected {
                ColorF::rgb_u8(147, 197, 253, 0.92)
            } else {
                ColorF::rgb_u8(148, 163, 184, 0.52)
            };
            draw_dwrite_text(rt, &num_str, fmt, badge_rc, badge_col);
        }
    }

    // 4. 分割线与 6 款高对比演示色圆点
    for &dx in &layout.divider_xs {
        draw_line(
            rt,
            PointF::new(dx + ox, cap.top + 10.0 * s),
            PointF::new(dx + ox, cap.bottom - 10.0 * s),
            1.0 * s,
            ColorF::rgba(1.0, 1.0, 1.0, 0.13),
        );
    }

    for (idx, preset) in ANNOTATOR_COLOR_PALETTE.iter().enumerate() {
        let kind = match idx {
            0 => ToolbarItemKind::Color0,
            1 => ToolbarItemKind::Color1,
            2 => ToolbarItemKind::Color2,
            3 => ToolbarItemKind::Color3,
            4 => ToolbarItemKind::Color4,
            _ => ToolbarItemKind::Color5,
        };
        let r = shift(layout.color_rects[idx]);
        let cx = r.center().x;
        let cy = r.center().y;
        let selected = state.color_hex.eq_ignore_ascii_case(preset.hex);
        let hovered = state.hovered == kind;
        let dot_r = if selected {
            7.2 * s
        } else if hovered {
            6.8 * s
        } else {
            6.0 * s
        };
        if selected {
            draw_ellipse(
                rt,
                PointF::new(cx, cy),
                dot_r + 2.3 * s,
                dot_r + 2.3 * s,
                1.6 * s,
                ColorF::rgba(1.0, 1.0, 1.0, 0.95),
            );
        }
        let col = ColorF::rgb_u8(preset.rgb[0], preset.rgb[1], preset.rgb[2], 1.0);
        fill_ellipse(rt, PointF::new(cx, cy), dot_r, dot_r, col);
        if preset.rgb[0] > 230 && preset.rgb[1] > 230 && preset.rgb[2] > 230 {
            draw_ellipse(
                rt,
                PointF::new(cx, cy),
                dot_r,
                dot_r,
                0.8 * s,
                ColorF::rgb_u8(148, 163, 184, 0.55),
            );
        }
    }

    // 5. 线宽 / 字号实时微晶指示胶囊
    {
        let wr = shift(layout.width_badge_rect);
        let is_text = state.active_tool == AnnotatorTool::Text || state.is_editing_text;
        let bg = ColorF::rgba(
            1.0,
            1.0,
            1.0,
            if state.hovered == ToolbarItemKind::StrokeWidthBadge {
                0.14
            } else {
                0.07
            },
        );
        fill_rounded_rect(rt, wr, 8.0 * s, bg);
        let active_col = resolve_annotator_color(&state.color_hex, 0.95);
        if is_text {
            let cy = wr.center().y;
            let tx = wr.left + 9.5 * s;
            draw_line(
                rt,
                PointF::new(tx - 3.6 * s, cy - 4.2 * s),
                PointF::new(tx + 3.6 * s, cy - 4.2 * s),
                1.5 * s,
                active_col,
            );
            draw_line(
                rt,
                PointF::new(tx, cy - 4.2 * s),
                PointF::new(tx, cy + 4.4 * s),
                1.5 * s,
                active_col,
            );
        } else {
            let pr = (state.stroke_width * 0.32).clamp(2.0, 6.2) * s;
            if let Ok(br) = unsafe { rt.CreateSolidColorBrush(&color_to_d2d(active_col), None) } {
                unsafe {
                    rt.FillEllipse(
                        &D2D1_ELLIPSE {
                            point: Vector2 {
                                x: wr.left + 10.5 * s,
                                y: wr.center().y,
                            },
                            radiusX: pr,
                            radiusY: pr,
                        },
                        &br,
                    );
                }
            }
        }
        let val = if is_text {
            state.font_size.round() as i32
        } else {
            state.stroke_width.round() as i32
        };
        let txt = format!("{val}");
        if let Ok(fmt) = overlay_text_format(
            &gfx.dwrite_factory,
            None,
            overlay_dpi_scaled_font_px(11.8, s),
            TextWeight::SemiBold,
            TextAlign::Center,
            TextParaAlign::Center,
            false,
            i18n,
        ) {
            draw_dwrite_text(
                rt,
                &txt,
                &fmt,
                RectF::new(wr.left + 16.5 * s, wr.top, wr.right - 2.0 * s, wr.bottom),
                ColorF::rgb_u8(241, 245, 249, 0.94),
            );
        }
    }

    // 6. 5 个动作按钮：穿透 / 撤销 / 重做 / 清屏 / 关闭（1:1 对齐 main）
    let actions: [(ToolbarItemKind, RectF, VectorIconId, bool, bool, bool); 5] = [
        (
            ToolbarItemKind::TogglePassthrough,
            layout.passthrough_rect,
            VectorIconId::ActionClickThrough,
            true,
            passthrough,
            false,
        ),
        (
            ToolbarItemKind::Undo,
            layout.undo_rect,
            VectorIconId::ActionUndo,
            state.can_undo,
            false,
            false,
        ),
        (
            ToolbarItemKind::Redo,
            layout.redo_rect,
            VectorIconId::ActionRedo,
            state.can_redo,
            false,
            false,
        ),
        (
            ToolbarItemKind::Clear,
            layout.clear_rect,
            VectorIconId::ActionClear,
            state.has_strokes,
            false,
            true,
        ),
        (
            ToolbarItemKind::Close,
            layout.close_rect,
            VectorIconId::ActionClose,
            true,
            false,
            true,
        ),
    ];

    for (kind, rc, icon, enabled, accent_active, danger_hover) in actions {
        let r = shift(rc);
        let hovered = enabled && state.hovered == kind;
        let pressed = enabled && state.pressed == kind;
        if accent_active {
            fill_rounded_rect(
                rt,
                r,
                8.0 * s,
                ColorF::rgb_u8(14, 165, 233, if pressed { 0.36 } else { 0.24 }),
            );
            draw_rounded_rect(rt, r, 8.0 * s, 1.1 * s, ColorF::rgb_u8(56, 189, 248, 0.78));
        } else if hovered || pressed {
            let bg = if danger_hover {
                ColorF::rgb_u8(239, 68, 68, if pressed { 0.34 } else { 0.22 })
            } else {
                ColorF::rgba(1.0, 1.0, 1.0, if pressed { 0.18 } else { 0.10 })
            };
            fill_rounded_rect(rt, r, 8.0 * s, bg);
        }
        let icon_col = if !enabled {
            ColorF::rgb_u8(148, 163, 184, 0.32)
        } else if accent_active {
            ColorF::rgb_u8(125, 211, 252, 0.98)
        } else if danger_hover && hovered {
            ColorF::rgb_u8(252, 165, 165, 0.98)
        } else if hovered {
            ColorF::rgb_u8(248, 250, 252, 0.98)
        } else {
            ColorF::rgb_u8(203, 213, 225, 0.88)
        };
        let icon_rc = r.inset(7.2 * s, 7.2 * s);
        render_vector_icon_d2d(gfx, rt, icon, icon_rc, icon_col, Some((1.55 * s).max(1.35)));
        if kind == ToolbarItemKind::TogglePassthrough && passthrough {
            draw_ellipse(
                rt,
                PointF::new(r.center().x + 4.8 * s, r.center().y - 4.4 * s),
                2.1 * s,
                2.1 * s,
                (1.35 * s).max(1.1),
                icon_col,
            );
        }
    }
}

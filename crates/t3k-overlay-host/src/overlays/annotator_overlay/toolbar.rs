//! 屏幕实时画图可拖拽微晶玻璃悬浮工具栏 (`annotator_overlay/toolbar.rs` — `Tools3000_ScreenAnnotatorToolbar`)。
//!
//! 职责边界：
//! - 100% 接入 `shared_ui::draw_glass_capsule_d2d`、`draw_icon_pill_button_d2d`、`rtl_rect`、5 档材质、
//!   浅/深主题、WCAG AAA 高对比度 (`>= 7.0:1`) 与 16 语种词典；
//! - 承载 8 大标注工具 (`Pen` / `Highlighter` / `Line` / `Arrow` / `Rect` / `Ellipse` / `Text` / `Laser`) + `Eraser`、
//!   6 色高对比色板、线宽/字号胶囊、白板/黑板/透明切换、鼠标穿透 (`F9`)、128 步撤销/重做、清空、保存/复制与退出；
//! - 导出纯函数 `render_annotator_toolbar_scene_d2d`，供实机 HWND 与 `--snapshot-phase4` 共享。

use t3k_graphics::{
    ColorF, FloatingOverlayStyle, GlassBackdropContext, RectF, RectI, ThemePalette, VectorIconId,
};
use t3k_overlays::screen_annotator::resolve_annotator_color;
use t3k_overlays::{ANNOTATOR_COLOR_PALETTE, AnnotatorMode, AnnotatorTool};
use windows::Win32::Graphics::Direct2D::{D2D1_ELLIPSE, ID2D1RenderTarget};
use windows_numerics::Vector2;

use crate::native_win::{color_to_d2d, render_vector_icon_d2d};
use crate::overlay_i18n::OverlayI18n;
use crate::overlays::annotator_overlay::render::AnnotatorBoardMode;
use crate::overlays::shared_ui::{
    IconPillButtonParams, draw_badge_pill_d2d, draw_ellipse, draw_glass_capsule_d2d,
    draw_icon_pill_button_d2d, draw_line, fill_ellipse, fill_rounded_rect, overlay_text_format,
    draw_dwrite_text, rtl_rect,
};
use crate::render::d2d::{SharedGraphics, TextAlign, TextParaAlign, TextWeight};

/// 工具栏可交互项枚举。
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
    ToolLaser,
    ToolEraser,
    Color0,
    Color1,
    Color2,
    Color3,
    Color4,
    Color5,
    StrokeWidthBadge,
    BoardModeToggle,
    TogglePassthrough,
    Undo,
    Redo,
    Clear,
    SaveCopy,
    Close,
}

/// 跨 DPI / RTL 工具栏几何布局快照。
#[derive(Debug, Clone, Default)]
pub struct AnnotatorToolbarLayout {
    pub window_width: i32,
    pub window_height: i32,
    pub corner_radius: f32,
    pub capsule_rect: RectF,
    pub status_pill_rect: RectF,
    pub grip_rect: RectF,
    pub tool_rects: [RectF; 9],
    pub color_rects: [RectF; 6],
    pub width_badge_rect: RectF,
    pub board_mode_rect: RectF,
    pub passthrough_rect: RectF,
    pub undo_rect: RectF,
    pub redo_rect: RectF,
    pub clear_rect: RectF,
    pub save_rect: RectF,
    pub close_rect: RectF,
    pub divider_xs: [f32; 4],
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
    pub board_mode: AnnotatorBoardMode,
    pub can_undo: bool,
    pub can_redo: bool,
    pub has_strokes: bool,
    pub hovered: ToolbarItemKind,
    pub pressed: ToolbarItemKind,
    pub dpi_scale: f32,
    pub show_status_pill: bool,
}

/// 返回本地化工具名称（严格对齐 `SPEC.md` §4.2 键名）。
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

pub fn mode_localized_name(mode: AnnotatorMode, i18n: &OverlayI18n) -> String {
    match mode {
        AnnotatorMode::Passthrough => i18n.tr("鼠标穿透 (F9)", "Passthrough (F9)"),
        AnnotatorMode::Drawing | AnnotatorMode::Inactive => i18n.tr("交互模式", "Interactive"),
    }
}

/// 求解跨 DPI / RTL 对齐的悬浮工具栏矩形布局。
pub fn compute_annotator_toolbar_layout(dpi_scale: f32, is_rtl: bool) -> AnnotatorToolbarLayout {
    let s = dpi_scale.clamp(0.75, 4.0);
    let outer_margin = 12.0 * s;
    let pad_x = 10.0 * s;
    let cap_h = 46.0 * s;
    let btn_sz = 30.0 * s;
    let btn_gap = 4.0 * s;
    let color_sz = 22.0 * s;
    let color_gap = 4.0 * s;
    let grip_w = 16.0 * s;
    let width_badge_w = 44.0 * s;
    let div_gap = 12.0 * s;

    let mut x = outer_margin + pad_x;
    let top_y = outer_margin;
    let btn_y = top_y + (cap_h - btn_sz) * 0.5;
    let color_y = top_y + (cap_h - color_sz) * 0.5;

    let grip_ltr = RectF::from_xywh(x, btn_y, grip_w, btn_sz);
    x += grip_w + 5.0 * s;

    let mut tools_ltr = [RectF::default(); 9];
    for (i, slot) in tools_ltr.iter_mut().enumerate() {
        *slot = RectF::from_xywh(x, btn_y, btn_sz, btn_sz);
        x += btn_sz + if i + 1 < 9 { btn_gap } else { 0.0 };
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

    let board_ltr = RectF::from_xywh(x, btn_y, btn_sz, btn_sz);
    x += btn_sz + btn_gap;
    let passthrough_ltr = RectF::from_xywh(x, btn_y, btn_sz, btn_sz);
    x += btn_sz;

    let div3_ltr = x + div_gap * 0.5;
    x += div_gap;

    let undo_ltr = RectF::from_xywh(x, btn_y, btn_sz, btn_sz);
    x += btn_sz + btn_gap;
    let redo_ltr = RectF::from_xywh(x, btn_y, btn_sz, btn_sz);
    x += btn_sz + btn_gap;
    let clear_ltr = RectF::from_xywh(x, btn_y, btn_sz, btn_sz);
    x += btn_sz + btn_gap;
    let save_ltr = RectF::from_xywh(x, btn_y, btn_sz, btn_sz);
    x += btn_sz + btn_gap;
    let close_ltr = RectF::from_xywh(x, btn_y, btn_sz, btn_sz);
    x += btn_sz + pad_x;

    let capsule_rect = RectF::new(outer_margin, top_y, x, top_y + cap_h);
    let win_w = (capsule_rect.right + outer_margin).ceil() as i32;
    let status_h = 26.0 * s;
    let status_y = capsule_rect.bottom + 6.0 * s;
    let status_w = (260.0 * s).min(capsule_rect.width());
    let status_x = capsule_rect.left + (capsule_rect.width() - status_w) * 0.5;
    let status_pill_rect = RectF::from_xywh(status_x, status_y, status_w, status_h);
    let win_h = (status_pill_rect.bottom + outer_margin).ceil() as i32;

    let mirror = |r: RectF| rtl_rect(capsule_rect, r, is_rtl);
    let mirror_div = |dx: f32| -> f32 {
        if is_rtl {
            capsule_rect.left + capsule_rect.width() - (dx - capsule_rect.left)
        } else {
            dx
        }
    };

    let mut tool_rects = [RectF::default(); 9];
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
        status_pill_rect,
        grip_rect: mirror(grip_ltr),
        tool_rects,
        color_rects,
        width_badge_rect: mirror(width_ltr),
        board_mode_rect: mirror(board_ltr),
        passthrough_rect: mirror(passthrough_ltr),
        undo_rect: mirror(undo_ltr),
        redo_rect: mirror(redo_ltr),
        clear_rect: mirror(clear_ltr),
        save_rect: mirror(save_ltr),
        close_rect: mirror(close_ltr),
        divider_xs: [
            mirror_div(div0_ltr),
            mirror_div(div1_ltr),
            mirror_div(div2_ltr),
            mirror_div(div3_ltr),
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
        ToolbarItemKind::ToolLaser,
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
    if contains(layout.board_mode_rect, 0.5) {
        return ToolbarItemKind::BoardModeToggle;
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
    if contains(layout.save_rect, 0.5) {
        return ToolbarItemKind::SaveCopy;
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

/// 纯 D2D 渲染悬浮工具栏（5 档材质 + WCAG AAA + RTL + 全矢量图标 + 本地化状态胶囊）。
#[allow(clippy::too_many_arguments)]
pub fn render_annotator_toolbar_scene_d2d(
    gfx: &SharedGraphics,
    rt: &ID2D1RenderTarget,
    origin: (f32, f32),
    layout: &AnnotatorToolbarLayout,
    state: &AnnotatorToolbarRenderState,
    palette: &ThemePalette,
    floating_style: FloatingOverlayStyle,
    backdrop: Option<&GlassBackdropContext>,
    i18n: &OverlayI18n,
) {
    let s = state.dpi_scale.clamp(0.75, 4.0);
    let ox = origin.0;
    let oy = origin.1;
    let shift = |r: RectF| RectF::new(r.left + ox, r.top + oy, r.right + ox, r.bottom + oy);
    let cap = shift(layout.capsule_rect);

    // 1. 微晶玻璃主胶囊底板（支持 5 档材质 + WCAG AAA 高对比度）
    draw_glass_capsule_d2d(
        rt,
        cap,
        layout.corner_radius,
        palette,
        floating_style,
        backdrop,
        true,
    );

    let passthrough = state.mode == AnnotatorMode::Passthrough;

    // 2. 6 点拖拽手柄
    let grip_col = if state.hovered == ToolbarItemKind::Grip {
        palette.primary_text
    } else {
        palette.muted_text
    };
    render_vector_icon_d2d(
        gfx,
        rt,
        VectorIconId::ActionGripDots,
        shift(layout.grip_rect).inset(1.0 * s, 5.0 * s),
        grip_col,
        Some(1.8 * s),
    );

    // 3. 8 大工具 + 橡皮擦按钮
    let tool_specs: [(ToolbarItemKind, VectorIconId, bool); 9] = [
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
            ToolbarItemKind::ToolLaser,
            VectorIconId::ToolLaser,
            !passthrough && state.laser_active,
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
        (8.6 * s).max(8.0),
        TextWeight::SemiBold,
        TextAlign::Trailing,
        TextParaAlign::Far,
        false,
        i18n,
    )
    .ok();

    for (idx, (kind, icon, active)) in tool_specs.iter().enumerate() {
        let r = shift(layout.tool_rects[idx]);
        draw_icon_pill_button_d2d(
            gfx,
            rt,
            &IconPillButtonParams {
                rect: r,
                radius: 8.0 * s,
                icon: Some(*icon),
                hovered: state.hovered == *kind,
                active: *active,
                icon_size_dip: 15.5 * s,
                stroke_override: Some(1.7 * s),
                ..Default::default()
            },
            palette,
            i18n,
        );
        // 1:1 极简快捷键数字角标（1~9）
        if let Some(ref fmt) = badge_fmt {
            let num_str = (idx + 1).to_string();
            let badge_rc = RectF::new(
                r.left + 2.0 * s,
                r.top + 2.0 * s,
                r.right - 2.4 * s,
                r.bottom - 1.2 * s,
            );
            let badge_col = if *active {
                palette.accent_text.with_alpha(0.82)
            } else {
                palette.muted_text.with_alpha(0.74)
            };
            draw_dwrite_text(rt, &num_str, fmt, badge_rc, badge_col);
        }
    }

    // 4. 分割线
    for &dx in &layout.divider_xs {
        draw_line(
            rt,
            t3k_graphics::PointF::new(dx + ox, cap.top + 10.0 * s),
            t3k_graphics::PointF::new(dx + ox, cap.bottom - 10.0 * s),
            1.0 * s,
            palette.divider,
        );
    }

    // 5. 6 色高对比色板圆点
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
            7.4 * s
        } else if hovered {
            6.8 * s
        } else {
            6.0 * s
        };
        if selected {
            draw_ellipse(
                rt,
                t3k_graphics::PointF::new(cx, cy),
                dot_r + 2.4 * s,
                dot_r + 2.4 * s,
                1.7 * s,
                palette.primary_text,
            );
        }
        let col = ColorF::rgb_u8(preset.rgb[0], preset.rgb[1], preset.rgb[2], 1.0);
        fill_ellipse(rt, t3k_graphics::PointF::new(cx, cy), dot_r, dot_r, col);
        if preset.rgb[0] > 230 && preset.rgb[1] > 230 && preset.rgb[2] > 230 {
            draw_ellipse(
                rt,
                t3k_graphics::PointF::new(cx, cy),
                dot_r,
                dot_r,
                0.9 * s,
                palette.chip_border,
            );
        }
    }

    // 6. 线宽 / 字号胶囊
    {
        let wr = shift(layout.width_badge_rect);
        let is_text = state.active_tool == AnnotatorTool::Text || state.is_editing_text;
        let bg = if state.hovered == ToolbarItemKind::StrokeWidthBadge {
            palette.hover_bg
        } else {
            palette.chip_bg
        };
        fill_rounded_rect(rt, wr, 8.0 * s, bg);
        let active_col = resolve_annotator_color(&state.color_hex, 0.96);
        if is_text {
            render_vector_icon_d2d(
                gfx,
                rt,
                VectorIconId::ToolText,
                RectF::from_xywh(wr.left + 4.0 * s, wr.top + 8.0 * s, 14.0 * s, 14.0 * s),
                active_col,
                Some(1.6 * s),
            );
        } else {
            let pr = (state.stroke_width * 0.30).clamp(2.2, 6.2) * s;
            if let Ok(br) = unsafe { rt.CreateSolidColorBrush(&color_to_d2d(active_col), None) } {
                unsafe {
                    rt.FillEllipse(
                        &D2D1_ELLIPSE {
                            point: Vector2 {
                                x: wr.left + 11.5 * s,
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
            12.0 * s,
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
                RectF::new(wr.left + 17.0 * s, wr.top, wr.right - 3.0 * s, wr.bottom),
                palette.primary_text,
            );
        }
    }

    // 7. 白板/黑板/透明幕布切换 + 穿透模式 (F9)
    let board_icon = match state.board_mode {
        AnnotatorBoardMode::Whiteboard => VectorIconId::ActionWhiteboard,
        AnnotatorBoardMode::Blackboard => VectorIconId::ActionBlackboard,
        AnnotatorBoardMode::Transparent => VectorIconId::ActionSendToBack,
    };
    draw_icon_pill_button_d2d(
        gfx,
        rt,
        &IconPillButtonParams {
            rect: shift(layout.board_mode_rect),
            radius: 8.0 * s,
            icon: Some(board_icon),
            hovered: state.hovered == ToolbarItemKind::BoardModeToggle,
            active: state.board_mode != AnnotatorBoardMode::Transparent,
            icon_size_dip: 15.5 * s,
            stroke_override: Some(1.7 * s),
            ..Default::default()
        },
        palette,
        i18n,
    );

    draw_icon_pill_button_d2d(
        gfx,
        rt,
        &IconPillButtonParams {
            rect: shift(layout.passthrough_rect),
            radius: 8.0 * s,
            icon: Some(VectorIconId::ActionClickThrough),
            hovered: state.hovered == ToolbarItemKind::TogglePassthrough,
            active: passthrough,
            icon_size_dip: 15.5 * s,
            stroke_override: Some(1.7 * s),
            ..Default::default()
        },
        palette,
        i18n,
    );

    // 8. 撤销 / 重做 / 清空 / 保存复制 / 退出
    let actions: [(ToolbarItemKind, RectF, VectorIconId, bool, bool); 5] = [
        (
            ToolbarItemKind::Undo,
            layout.undo_rect,
            VectorIconId::ActionUndo,
            !state.can_undo,
            false,
        ),
        (
            ToolbarItemKind::Redo,
            layout.redo_rect,
            VectorIconId::ActionRedo,
            !state.can_redo,
            false,
        ),
        (
            ToolbarItemKind::Clear,
            layout.clear_rect,
            VectorIconId::ActionClear,
            !state.has_strokes,
            true,
        ),
        (
            ToolbarItemKind::SaveCopy,
            layout.save_rect,
            VectorIconId::ActionSave,
            false,
            false,
        ),
        (
            ToolbarItemKind::Close,
            layout.close_rect,
            VectorIconId::ActionClose,
            false,
            true,
        ),
    ];

    for (kind, rc, icon, disabled, danger) in actions {
        draw_icon_pill_button_d2d(
            gfx,
            rt,
            &IconPillButtonParams {
                rect: shift(rc),
                radius: 8.0 * s,
                icon: Some(icon),
                hovered: !disabled && state.hovered == kind,
                active: !disabled && state.pressed == kind,
                disabled,
                danger,
                icon_size_dip: 15.5 * s,
                stroke_override: Some(1.7 * s),
                ..Default::default()
            },
            palette,
            i18n,
        );
    }

    // 9. 下方 16 语种本地化状态微晶胶囊（显示当前激活工具与模式 + 底板状态）
    if state.show_status_pill {
        let tool_lbl = tool_localized_name(state.active_tool, state.laser_active, i18n);
        let mode_lbl = if state.board_mode != AnnotatorBoardMode::Transparent {
            state.board_mode.label(i18n)
        } else {
            mode_localized_name(state.mode, i18n)
        };
        let status_txt = i18n.tr_fmt("标注: {0} ({1})", "Annotator: {0} ({1})", &[&tool_lbl, &mode_lbl]);
        let sr = shift(layout.status_pill_rect);
        draw_badge_pill_d2d(
            gfx,
            rt,
            sr,
            8.0 * s,
            &status_txt,
            palette.panel_bg.with_alpha(0.90),
            Some(palette.chip_border),
            palette.secondary_text,
            11.8 * s,
            i18n,
        );
    }
}

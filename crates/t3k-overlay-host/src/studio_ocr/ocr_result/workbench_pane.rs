//! OCR 结果工作台右侧布局几何与 D2D 渲染 (`studio_ocr/ocr_result/workbench_pane.rs`)：
//! - 多行自动折行次级工具栏（绝不 `break` 丢弃按钮），动态计算 `sub_bar_height`；
//! - 窄窗自适应单/双行查找替换栏（绝不丢弃「替换/全部替换」），聚焦框绘制 `|` 光标与全选态；
//! - `16.0px * 1.5x` 均匀行距自动折行 DirectWrite 排版：`HitTestTextRange` 逐折行选区/查找/IME 下划线高亮、
//!   真实 `(cx, cy)` 光标定位、译文子行置底不压盖第 2 行；
//! - 斑马纹、整行选中 3px 左侧竖条与圆角描边、单行复制绿闪、`%02d` 行号、`4.5->6px` hover 滚动条、表格预览滚动条；
//! - 纯编辑/查找/选区/滚动算法位于 `workbench_edit.rs` 并全量重导出，外部调用路径 100% 兼容。

pub use super::workbench_edit::*;

use t3k_graphics::{
    ColorF, FloatingOverlayStyle, GlassPanelStyle, RectF, ThemePalette, draw_glass_panel,
};
use t3k_ocr::policy::table::OcrTableGrid;
use t3k_ocr::types::FloatRect;
use t3k_ocr::ui::result_window::{OcrResultViewMath, OcrViewMode};
use windows::Win32::Graphics::Direct2D::Common::{
    D2D_SIZE_F, D2D1_FIGURE_BEGIN_HOLLOW, D2D1_FIGURE_END_OPEN,
};
use windows::Win32::Graphics::Direct2D::{
    D2D1_ANTIALIAS_MODE_PER_PRIMITIVE, D2D1_ARC_SEGMENT, D2D1_ARC_SIZE_LARGE,
    D2D1_DRAW_TEXT_OPTIONS_CLIP, D2D1_ELLIPSE, D2D1_ROUNDED_RECT, D2D1_SWEEP_DIRECTION_CLOCKWISE,
    ID2D1RenderTarget, ID2D1SolidColorBrush,
};
use windows::Win32::Graphics::DirectWrite::{
    DWRITE_HIT_TEST_METRICS, DWRITE_LINE_SPACING_METHOD_UNIFORM, IDWriteTextFormat,
    IDWriteTextLayout,
};
use windows_numerics::Vector2;

use super::{
    FOOTER_HEIGHT_BASE, HEADER_HEIGHT_BASE, OcrResultWindow, SPLIT_GAP_BASE, SubBarAction,
    SubHitItem,
};
use crate::native_win::{
    TextDrawOptions, color_to_d2d, draw_themed_text_d2d, draw_themed_text_with_options_d2d,
    now_epoch_ms,
};
use crate::overlay_i18n::OverlayI18n;
use crate::render::d2d::{SharedGraphics, TextAlign, TextParaAlign, TextWeight, rect_f};
use crate::render::svg_path::{IconCache, LucideIcon};
use crate::theme_sync::{MIN_ACCESSIBLE_FONT_PX, OverlayThemeHub, to_graphics_material};

pub const GUTTER_WIDTH_BASE: f32 = 34.0;
pub const SUB_BAR_HEIGHT_BASE: f32 = 34.0;
pub const SUB_BAR_ROW_STEP_BASE: f32 = 28.0;
pub const FIND_BAR_HEIGHT_BASE: f32 = 34.0;
pub const FIND_BAR_TWO_ROW_HEIGHT_BASE: f32 = 64.0;
pub const BODY_FONT_BASE: f32 = 16.0;
pub const ROW_HEIGHT_BASE: f32 = 30.0;
pub const ROW_PAD_Y_BASE: f32 = 4.0;
pub const PARAGRAPH_GAP_BASE: f32 = 10.0;

#[inline]
fn rr(l: f32, t: f32, r: f32, b: f32, radius: f32) -> D2D1_ROUNDED_RECT {
    D2D1_ROUNDED_RECT {
        rect: rect_f(l, t, r, b),
        radiusX: radius,
        radiusY: radius,
    }
}

#[inline]
fn pt(x: f32, y: f32) -> Vector2 {
    Vector2 { x, y }
}

/// 计算右工作台面板在任意画幅下的边界矩形（适配 Split / Text 与 RTL 布局）。
pub fn workbench_pane_rect_for_size(
    win: &OcrResultWindow,
    total_w: f32,
    total_h: f32,
) -> FloatRect {
    if win.view_mode == OcrViewMode::InPlace {
        return FloatRect::default();
    }
    let s = OcrResultViewMath::safe_scale(win.dpi_scale);
    let pad = 12.0 * s;
    let header_h = HEADER_HEIGHT_BASE * s;
    let footer_h = FOOTER_HEIGHT_BASE * s;
    let top = header_h + 6.0 * s;
    let bottom = (total_h - footer_h - 6.0 * s).max(top + 80.0 * s);

    if win.view_mode == OcrViewMode::Text {
        return FloatRect::new(pad, top, (total_w - pad).max(pad + 160.0 * s), bottom);
    }

    let gap = SPLIT_GAP_BASE * s;
    let usable_w = (total_w - pad * 2.0 - gap).max(200.0 * s);
    let left_w = (usable_w * super::canvas_view::SPLIT_LEFT_RATIO)
        .floor()
        .max(160.0 * s);
    let right_w = (usable_w - left_w).max(160.0 * s);
    if OverlayI18n::global().is_rtl() {
        FloatRect::new(pad, top, pad + right_w, bottom)
    } else {
        let left = pad + left_w + gap;
        FloatRect::new(left, top, (total_w - pad).max(left + 160.0 * s), bottom)
    }
}

pub fn workbench_pane_rect(win: &OcrResultWindow) -> FloatRect {
    workbench_pane_rect_for_size(
        win,
        win.window_rect.width.max(320) as f32,
        win.window_rect.height.max(240) as f32,
    )
}

fn build_sub_bar_specs(
    win: &OcrResultWindow,
) -> Vec<(SubBarAction, String, bool, bool, Option<LucideIcon>)> {
    let i18n = OverlayI18n::global();
    let has_rows = !win.document.rows().is_empty();
    let mut specs: Vec<(SubBarAction, String, bool, bool, Option<LucideIcon>)> = vec![
        (
            SubBarAction::Undo,
            i18n.tr("撤销", "Undo"),
            false,
            win.document.can_undo(),
            None,
        ),
        (
            SubBarAction::Redo,
            i18n.tr("重做", "Redo"),
            false,
            win.document.can_redo(),
            None,
        ),
        (
            SubBarAction::RestoreOriginal,
            i18n.tr("还原原文", "Reset"),
            false,
            win.document.can_restore_original(),
            None,
        ),
        (
            SubBarAction::StripBlanks,
            i18n.tr("去空行", "Strip Blanks"),
            false,
            has_rows,
            None,
        ),
        (
            SubBarAction::CollapseSpaces,
            i18n.tr("去空格", "Trim Spaces"),
            false,
            has_rows,
            None,
        ),
        (
            SubBarAction::CleanCopy,
            i18n.tr("净化复制", "Clean Copy"),
            false,
            has_rows,
            None,
        ),
        (
            SubBarAction::ConvertChineseScript,
            i18n.tr("简繁", "Simp/Trad"),
            false,
            has_rows,
            None,
        ),
    ];
    if win.view_mode == OcrViewMode::Split {
        let tr_lbl = if win.document.translation_pane.in_flight {
            i18n.tr("翻译中...", "Translating...")
        } else if win.document.translation_pane.showing_translated {
            i18n.tr("原文", "Original")
        } else {
            i18n.tr("译文", "Translate")
        };
        let tr_active = win.document.translation_pane.showing_translated
            || win.document.translation_pane.in_flight;
        specs.push((
            SubBarAction::ToggleTextTranslation,
            tr_lbl,
            tr_active,
            tr_active || has_rows,
            None,
        ));
    }
    specs.push((
        SubBarAction::ToggleFindReplace,
        i18n.tr("查找替换", "Replace"),
        win.show_find_bar,
        true,
        Some(LucideIcon::Search),
    ));
    if win.view_mode == OcrViewMode::Text {
        specs.push((
            SubBarAction::SpeakTts,
            i18n.tr("朗读", "Speak"),
            false,
            has_rows,
            None,
        ));
        specs.push((
            SubBarAction::LookupSearch,
            i18n.tr("查词", "Lookup"),
            false,
            has_rows,
            None,
        ));
    }
    if win.document.has_table() {
        specs.push((
            SubBarAction::ToggleTable,
            i18n.tr("表格预览", "Table View"),
            win.table_preview_mode,
            true,
            Some(LucideIcon::Layers),
        ));
    }
    specs
}

fn measure_sub_pill_w(label: &str, has_icon: bool, s: f32) -> f32 {
    let char_w = label.chars().fold(0.0f32, |acc, c| {
        acc + if c.is_ascii() { 6.6 * s } else { 11.4 * s }
    });
    let icon_w = if has_icon { 15.0 * s } else { 0.0 };
    (char_w + icon_w + 15.0 * s).max(40.0 * s)
}

/// 动态计算多行自动折行后的次级工具栏高度（与绘制阶段 100% 同源，杜绝按钮截断）。
pub fn compute_sub_bar_height_for_pane(win: &OcrResultWindow, pane: FloatRect) -> f32 {
    if !pane.is_valid() || win.is_loading_state {
        return 0.0;
    }
    let s = OcrResultViewMath::safe_scale(win.dpi_scale);
    let specs = build_sub_bar_specs(win);
    let left = pane.left + 8.0 * s;
    let max_x = (pane.right - 8.0 * s).max(left + 60.0 * s);
    let gap = 5.0 * s;
    let mut x = left;
    let mut rows = 1usize;
    for (_, label, _, _, icon) in &specs {
        let bw = measure_sub_pill_w(label, icon.is_some(), s).min(max_x - left);
        if x > left + 1.0 && x + bw > max_x {
            rows += 1;
            x = left;
        }
        x += bw + gap;
    }
    SUB_BAR_HEIGHT_BASE * s + ((rows - 1) as f32) * (SUB_BAR_ROW_STEP_BASE * s)
}

/// 动态计算查找替换栏高度（宽窗单行 `34*s`，窄窗自动双行 `64*s` 绝不丢弃「替换 / 全部替换」）。
pub fn compute_find_bar_height_for_pane(win: &OcrResultWindow, pane: FloatRect) -> f32 {
    if !win.show_find_bar || !pane.is_valid() {
        return 0.0;
    }
    let s = OcrResultViewMath::safe_scale(win.dpi_scale);
    let bar_w = pane.width() - 16.0 * s;
    if bar_w < 470.0 * s {
        (FIND_BAR_TWO_ROW_HEIGHT_BASE + 6.0) * s
    } else {
        (FIND_BAR_HEIGHT_BASE + 6.0) * s
    }
}

/// 计算正文视口区域（动态扣除折行次级条、自适应单/双行查找栏、行号槽与右侧滚动条）。
pub fn text_content_viewport_rect(win: &OcrResultWindow, pane: FloatRect) -> FloatRect {
    if !pane.is_valid() {
        return FloatRect::default();
    }
    let s = OcrResultViewMath::safe_scale(win.dpi_scale);
    let sub_h = compute_sub_bar_height_for_pane(win, pane);
    let find_h = compute_find_bar_height_for_pane(win, pane);
    let top = pane.top + sub_h + find_h + 6.0 * s;
    let bottom = (pane.bottom - 8.0 * s).max(top + 24.0 * s);
    let gutter_w = if win.table_preview_mode && win.document.has_table() {
        0.0
    } else {
        GUTTER_WIDTH_BASE * s
    };
    FloatRect::new(
        pane.left + gutter_w + 8.0 * s,
        top,
        (pane.right - 14.0 * s).max(pane.left + gutter_w + 48.0 * s),
        bottom,
    )
}

/// 计算左侧行号槽矩形。
pub fn gutter_rect_for_pane(win: &OcrResultWindow, pane: FloatRect) -> FloatRect {
    if !pane.is_valid() || (win.table_preview_mode && win.document.has_table()) {
        return FloatRect::default();
    }
    let s = OcrResultViewMath::safe_scale(win.dpi_scale);
    let sub_h = compute_sub_bar_height_for_pane(win, pane);
    let find_h = compute_find_bar_height_for_pane(win, pane);
    let top = pane.top + sub_h + find_h + 6.0 * s;
    let bottom = (pane.bottom - 8.0 * s).max(top + 24.0 * s);
    FloatRect::new(pane.left, top, pane.left + GUTTER_WIDTH_BASE * s, bottom)
}

/// 1:1 对齐 `main:OcrResultStyle.h:29` + `OcrResultWindow.cpp:602-604`：`16.0px` 字号 + `1.50x` 均匀行距。
pub(crate) fn row_font_px(s: f32) -> f32 {
    (BODY_FONT_BASE * s).max(MIN_ACCESSIBLE_FONT_PX)
}

pub(crate) fn build_row_text_layout(
    gfx: &SharedGraphics,
    text: &str,
    max_width: f32,
    font_px: f32,
) -> Option<IDWriteTextLayout> {
    let i18n = OverlayI18n::global();
    let fam = i18n.preferred_font_family();
    let locale = i18n.dwrite_locale();
    let rtl = i18n.is_rtl();
    let fmt: IDWriteTextFormat = gfx
        .create_text_format_styled_raw(
            fam,
            locale,
            font_px,
            TextWeight::Medium,
            TextAlign::Leading,
            TextParaAlign::Near,
            rtl,
            true,
            false,
        )
        .ok()?;
    unsafe {
        let _ = fmt.SetLineSpacing(
            DWRITE_LINE_SPACING_METHOD_UNIFORM,
            font_px * 1.50,
            font_px * 1.20,
        );
    }
    let wide: Vec<u16> = text.encode_utf16().collect();
    unsafe {
        gfx.dwrite_factory
            .CreateTextLayout(&wide, &fmt, max_width.max(40.0), 10_000.0)
            .ok()
    }
}

pub(crate) fn measure_wrapped_text_height(
    gfx: &SharedGraphics,
    text: &str,
    max_width: f32,
    font_px: f32,
) -> f32 {
    let single_h = font_px * 1.50;
    if text.is_empty() {
        return single_h;
    }
    if let Some(layout) = build_row_text_layout(gfx, text, max_width, font_px) {
        let mut tm = Default::default();
        if unsafe { layout.GetMetrics(&mut tm) }.is_ok() {
            return tm.height.max(single_h);
        }
    }
    single_h
}

pub(crate) fn char_to_utf16_pos(s: &str, char_idx: usize) -> u32 {
    s.chars().take(char_idx).map(|c| c.len_utf16() as u32).sum()
}

/// 绘制右工作台面板完整内容，并同步刷新所有命中热区缓存。
#[allow(clippy::too_many_arguments)]
pub fn draw_workbench_pane(
    gfx: &SharedGraphics,
    rt: &ID2D1RenderTarget,
    brush: &ID2D1SolidColorBrush,
    icons: &mut IconCache,
    pane: FloatRect,
    win: &mut OcrResultWindow,
    pal: &ThemePalette,
    s: f32,
) {
    win.cached_sub_items.clear();
    win.cached_block_copy_rects.clear();
    win.cached_row_rects.clear();
    win.cached_row_metrics.clear();
    win.cached_find_rect = FloatRect::default();
    win.cached_replace_rect = FloatRect::default();
    win.cached_scrollbar_track = FloatRect::default();
    win.cached_scrollbar_thumb = FloatRect::default();

    if !pane.is_valid() {
        return;
    }

    let rbox = rr(pane.left, pane.top, pane.right, pane.bottom, 10.0 * s);
    unsafe {
        brush.SetColor(&color_to_d2d(
            pal.panel_bg.with_alpha(if pal.is_dark { 0.90 } else { 0.96 }),
        ));
        rt.FillRoundedRectangle(&rbox, brush);
        brush.SetColor(&color_to_d2d(pal.panel_border.with_alpha(0.70)));
        rt.DrawRoundedRectangle(&rbox, brush, 1.0 * s, None);
    }

    let sub_h = compute_sub_bar_height_for_pane(win, pane);
    let find_h = compute_find_bar_height_for_pane(win, pane);
    win.cached_sub_bar_height = sub_h;
    win.cached_find_bar_height = find_h;

    if !win.is_loading_state {
        draw_workbench_sub_bar(gfx, rt, brush, icons, pane, sub_h, win, pal, s);
        if win.show_find_bar {
            draw_find_replace_bar(gfx, rt, brush, icons, pane, sub_h, win, pal, s);
        }
    }

    if win.table_preview_mode && win.document.has_table() && !win.is_loading_state {
        draw_table_preview(gfx, rt, brush, pane, win, pal, s);
    } else {
        draw_rich_text_rows(gfx, rt, brush, icons, pane, win, pal, s);
    }
}

#[allow(clippy::too_many_arguments)]
fn draw_workbench_sub_bar(
    gfx: &SharedGraphics,
    rt: &ID2D1RenderTarget,
    brush: &ID2D1SolidColorBrush,
    icons: &mut IconCache,
    pane: FloatRect,
    sub_h: f32,
    win: &mut OcrResultWindow,
    pal: &ThemePalette,
    s: f32,
) {
    let bar_rect = rect_f(pane.left + 1.0, pane.top + 1.0, pane.right - 1.0, pane.top + sub_h);
    unsafe {
        brush.SetColor(&color_to_d2d(pal.panel_hover_bg.with_alpha(0.75)));
        rt.FillRectangle(&bar_rect, brush);
        brush.SetColor(&color_to_d2d(pal.divider.with_alpha(0.55)));
        rt.FillRectangle(
            &rect_f(
                pane.left + 8.0 * s,
                pane.top + sub_h,
                pane.right - 8.0 * s,
                pane.top + sub_h + 1.0,
            ),
            brush,
        );
    }

    let specs = build_sub_bar_specs(win);
    let left = pane.left + 8.0 * s;
    let max_x = (pane.right - 8.0 * s).max(left + 60.0 * s);
    let gap = 5.0 * s;
    let bh = 23.0 * s;
    let row_step = SUB_BAR_ROW_STEP_BASE * s;
    let mut x = left;
    let mut y0 = pane.top + 5.5 * s;

    let pill_opts = TextDrawOptions {
        wrap: false,
        ellipsis: true,
        allow_rtl: true,
        respect_text_scale: false,
        ..Default::default()
    };

    for (act, label, active, enabled, icon) in specs {
        let bw = measure_sub_pill_w(&label, icon.is_some(), s).min(max_x - left);
        if x > left + 1.0 && x + bw > max_x {
            x = left;
            y0 += row_step;
        }
        let rect = FloatRect::new(x, y0, x + bw, y0 + bh);
        let hovered = enabled && win.hover_sub_action == Some(act);
        let fill = if !enabled {
            pal.chip_bg.with_alpha(pal.chip_bg.a * 0.48)
        } else if active {
            pal.accent_soft_bg
        } else if hovered {
            pal.chip_hover_bg
        } else {
            pal.chip_bg
        };
        let border = if !enabled {
            pal.chip_border.with_alpha(pal.chip_border.a * 0.45)
        } else if active {
            pal.accent_border
        } else {
            pal.chip_border
        };
        let pill_r = bh * 0.5;
        unsafe {
            brush.SetColor(&color_to_d2d(fill));
            rt.FillRoundedRectangle(&rr(rect.left, rect.top, rect.right, rect.bottom, pill_r), brush);
            brush.SetColor(&color_to_d2d(border));
            rt.DrawRoundedRectangle(
                &rr(rect.left, rect.top, rect.right, rect.bottom, pill_r),
                brush,
                if active { 1.0 * s } else { 0.85 * s },
                None,
            );
        }

        let fg = if !enabled {
            pal.muted_text.with_alpha(0.45)
        } else if active {
            if pal.is_dark {
                pal.primary_text
            } else {
                pal.accent_text
            }
        } else {
            pal.chip_text
        };
        let mut tx = rect.left + 6.0 * s;
        if let Some(ic) = icon {
            let isz = 11.8 * s;
            icons.draw_icon(
                gfx,
                rt,
                brush,
                ic,
                tx,
                y0 + (bh - isz) * 0.5,
                isz,
                color_to_d2d(fg),
                1.5 * s,
                false,
            );
            tx += isz + 3.5 * s;
        }
        draw_themed_text_with_options_d2d(
            gfx,
            rt,
            &label,
            RectF::new(tx, rect.top, rect.right - 5.0 * s, rect.bottom),
            fg,
            (11.8 * s).max(MIN_ACCESSIBLE_FONT_PX),
            TextWeight::Medium,
            TextAlign::Center,
            TextParaAlign::Center,
            &pill_opts,
        );
        win.cached_sub_items.push(SubHitItem {
            action: act,
            rect,
            label,
            active,
            enabled,
        });
        x += bw + gap;
    }
}

#[allow(clippy::too_many_arguments)]
fn draw_find_replace_bar(
    gfx: &SharedGraphics,
    rt: &ID2D1RenderTarget,
    brush: &ID2D1SolidColorBrush,
    icons: &mut IconCache,
    pane: FloatRect,
    sub_h: f32,
    win: &mut OcrResultWindow,
    pal: &ThemePalette,
    s: f32,
) {
    let i18n = OverlayI18n::global();
    let snap = OverlayThemeHub::global().snapshot();
    let y0 = pane.top + sub_h + 4.0 * s;
    let bar_w = pane.width() - 16.0 * s;
    let two_rows = bar_w < 470.0 * s;
    let bar_h = if two_rows {
        FIND_BAR_TWO_ROW_HEIGHT_BASE * s
    } else {
        FIND_BAR_HEIGHT_BASE * s
    };
    let bar_r = FloatRect::new(pane.left + 8.0 * s, y0, pane.right - 8.0 * s, y0 + bar_h);
    let gp = GlassPanelStyle {
        is_dark: pal.is_dark,
        shadow_scale: s,
        fast_interactive_mode: false,
        overlay_style: FloatingOverlayStyle::Frosted,
        material: to_graphics_material(snap.surface_material),
    };
    draw_glass_panel(
        rt,
        RectF::new(bar_r.left, bar_r.top, bar_r.right, bar_r.bottom),
        8.0 * s,
        &gp,
        pal,
        None,
        snap.capabilities.transparency_enabled,
    );

    let count_str = if win.search_query.is_empty() || win.find_matches.is_empty() {
        "0/0".to_string()
    } else {
        format!("{}/{}", win.find_active_idx + 1, win.find_matches.len())
    };
    let regex_w = 26.0 * s;
    let count_w = 40.0 * s;
    let nav_w = 23.0 * s;
    let close_w = 22.0 * s;
    let rep1_w = 46.0 * s;
    let rep_all_w = 62.0 * s;
    let gap = 4.0 * s;

    let (find_rect, regex_rect, rep_rect, count_rect, prev_r, next_r, rep1_r, rep_all_r, close_r) =
        if two_rows {
            let r1_y0 = y0 + 5.0 * s;
            let r1_y1 = y0 + 29.0 * s;
            let r2_y0 = y0 + 34.0 * s;
            let r2_y1 = y0 + bar_h - 5.0 * s;

            let fixed_r1 = regex_w + count_w + nav_w * 2.0 + close_w + gap * 6.0 + 12.0 * s;
            let fw = (bar_r.width() - fixed_r1).max(60.0 * s);
            let f_r = FloatRect::new(bar_r.left + 6.0 * s, r1_y0, bar_r.left + 6.0 * s + fw, r1_y1);
            let rx_r = FloatRect::new(f_r.right + gap, r1_y0, f_r.right + gap + regex_w, r1_y1);
            let cnt_r = FloatRect::new(rx_r.right + gap, r1_y0, rx_r.right + gap + count_w, r1_y1);
            let p_r = FloatRect::new(cnt_r.right + gap, r1_y0, cnt_r.right + gap + nav_w, r1_y1);
            let n_r = FloatRect::new(p_r.right + gap, r1_y0, p_r.right + gap + nav_w, r1_y1);
            let cl_r = FloatRect::new(bar_r.right - 6.0 * s - close_w, r1_y0, bar_r.right - 6.0 * s, r1_y1);

            let fixed_r2 = rep1_w + rep_all_w + gap * 2.0 + 12.0 * s;
            let rw = (bar_r.width() - fixed_r2).max(60.0 * s);
            let rp_r = FloatRect::new(bar_r.left + 6.0 * s, r2_y0, bar_r.left + 6.0 * s + rw, r2_y1);
            let r1_r = FloatRect::new(rp_r.right + gap, r2_y0, rp_r.right + gap + rep1_w, r2_y1);
            let ra_r = FloatRect::new(
                r1_r.right + gap,
                r2_y0,
                (r1_r.right + gap + rep_all_w).min(bar_r.right - 6.0 * s),
                r2_y1,
            );
            (f_r, rx_r, rp_r, cnt_r, p_r, n_r, r1_r, ra_r, cl_r)
        } else {
            let in_y0 = y0 + 5.0 * s;
            let in_y1 = y0 + bar_h - 5.0 * s;
            let fixed = regex_w + count_w + nav_w * 2.0 + rep1_w + rep_all_w + close_w + gap * 8.0 + 12.0 * s;
            let avail = (bar_r.width() - fixed).max(110.0 * s);
            let fw = (avail * 0.52).max(56.0 * s);
            let rw = (avail - fw).max(52.0 * s);
            let f_r = FloatRect::new(bar_r.left + 6.0 * s, in_y0, bar_r.left + 6.0 * s + fw, in_y1);
            let rx_r = FloatRect::new(f_r.right + gap, in_y0, f_r.right + gap + regex_w, in_y1);
            let rp_r = FloatRect::new(rx_r.right + gap, in_y0, rx_r.right + gap + rw, in_y1);
            let cnt_r = FloatRect::new(rp_r.right + gap, in_y0, rp_r.right + gap + count_w, in_y1);
            let p_r = FloatRect::new(cnt_r.right + gap, in_y0, cnt_r.right + gap + nav_w, in_y1);
            let n_r = FloatRect::new(p_r.right + gap, in_y0, p_r.right + gap + nav_w, in_y1);
            let r1_r = FloatRect::new(n_r.right + gap, in_y0, n_r.right + gap + rep1_w, in_y1);
            let ra_r = FloatRect::new(r1_r.right + gap, in_y0, r1_r.right + gap + rep_all_w, in_y1);
            let cl_r = FloatRect::new(bar_r.right - 6.0 * s - close_w, in_y0, bar_r.right - 6.0 * s, in_y1);
            (f_r, rx_r, rp_r, cnt_r, p_r, n_r, r1_r, ra_r, cl_r)
        };

    win.cached_find_rect = find_rect;
    win.cached_replace_rect = rep_rect;

    let find_ime = if win.find_focus_field == 0 && win.ime_composing && !win.ime_comp_str.is_empty() {
        Some((win.ime_comp_str.as_str(), win.ime_comp_cursor_chars))
    } else {
        None
    };
    let rep_ime = if win.find_focus_field == 1 && win.ime_composing && !win.ime_comp_str.is_empty() {
        Some((win.ime_comp_str.as_str(), win.ime_comp_cursor_chars))
    } else {
        None
    };

    draw_mini_input_box(
        gfx,
        rt,
        brush,
        find_rect,
        &win.search_query,
        &i18n.tr("查找 / 正则", "Find / Regex"),
        win.find_focus_field == 0,
        win.find_cursor_char,
        win.find_select_all,
        find_ime,
        pal,
        s,
    );

    let regex_hov = win.hover_sub_action == Some(SubBarAction::ToggleRegexMode);
    unsafe {
        brush.SetColor(&color_to_d2d(if win.regex_mode {
            pal.accent_soft_bg
        } else if regex_hov {
            pal.chip_hover_bg
        } else {
            pal.chip_bg
        }));
        rt.FillRoundedRectangle(
            &rr(regex_rect.left, regex_rect.top, regex_rect.right, regex_rect.bottom, 5.0 * s),
            brush,
        );
        brush.SetColor(&color_to_d2d(if win.regex_mode {
            pal.accent_border
        } else {
            pal.chip_border
        }));
        rt.DrawRoundedRectangle(
            &rr(regex_rect.left, regex_rect.top, regex_rect.right, regex_rect.bottom, 5.0 * s),
            brush,
            0.85 * s,
            None,
        );
    }
    draw_themed_text_d2d(
        gfx,
        rt,
        ".*",
        RectF::new(regex_rect.left, regex_rect.top, regex_rect.right, regex_rect.bottom),
        if win.regex_mode {
            pal.accent_text
        } else {
            pal.secondary_text
        },
        (11.8 * s).max(MIN_ACCESSIBLE_FONT_PX),
        TextWeight::SemiBold,
        TextAlign::Center,
        TextParaAlign::Center,
    );
    win.cached_sub_items.push(SubHitItem {
        action: SubBarAction::ToggleRegexMode,
        rect: regex_rect,
        label: ".*".to_string(),
        active: win.regex_mode,
        enabled: true,
    });

    draw_mini_input_box(
        gfx,
        rt,
        brush,
        rep_rect,
        &win.replace_pattern,
        &i18n.tr("替换为", "Replace with"),
        win.find_focus_field == 1,
        win.replace_cursor_char,
        win.replace_select_all,
        rep_ime,
        pal,
        s,
    );

    let count_opts = TextDrawOptions {
        wrap: false,
        ellipsis: false,
        allow_rtl: false,
        respect_text_scale: false,
        ..Default::default()
    };
    draw_themed_text_with_options_d2d(
        gfx,
        rt,
        &count_str,
        RectF::new(count_rect.left, count_rect.top, count_rect.right, count_rect.bottom),
        if win.find_matches.is_empty() && !win.search_query.is_empty() {
            pal.danger_text
        } else {
            pal.secondary_text
        },
        (11.8 * s).max(MIN_ACCESSIBLE_FONT_PX),
        TextWeight::Medium,
        TextAlign::Center,
        TextParaAlign::Center,
        &count_opts,
    );

    let ctrl_specs = [
        (SubBarAction::FindPrev, "<".to_string(), prev_r),
        (SubBarAction::FindNext, ">".to_string(), next_r),
        (SubBarAction::ReplaceOne, i18n.tr("替换", "Replace"), rep1_r),
        (SubBarAction::ReplaceAll, i18n.tr("全部替换", "All"), rep_all_r),
    ];
    for (act, label, r) in ctrl_specs {
        let hovered = win.hover_sub_action == Some(act);
        unsafe {
            brush.SetColor(&color_to_d2d(if hovered {
                pal.accent_soft_bg
            } else {
                pal.chip_bg
            }));
            rt.FillRoundedRectangle(&rr(r.left, r.top, r.right, r.bottom, 5.0 * s), brush);
            brush.SetColor(&color_to_d2d(pal.chip_border));
            rt.DrawRoundedRectangle(&rr(r.left, r.top, r.right, r.bottom, 5.0 * s), brush, 0.8 * s, None);
        }
        draw_themed_text_d2d(
            gfx,
            rt,
            &label,
            RectF::new(r.left, r.top, r.right, r.bottom),
            pal.primary_text,
            (11.8 * s).max(MIN_ACCESSIBLE_FONT_PX),
            TextWeight::Medium,
            TextAlign::Center,
            TextParaAlign::Center,
        );
        win.cached_sub_items.push(SubHitItem {
            action: act,
            rect: r,
            label,
            active: false,
            enabled: true,
        });
    }

    let close_hov = win.hover_sub_action == Some(SubBarAction::CloseFind);
    if close_hov {
        unsafe {
            brush.SetColor(&color_to_d2d(pal.danger_soft_bg));
            rt.FillRoundedRectangle(
                &rr(close_r.left, close_r.top, close_r.right, close_r.bottom, 5.0 * s),
                brush,
            );
        }
    }
    let isz = 11.5 * s;
    icons.draw_icon(
        gfx,
        rt,
        brush,
        LucideIcon::Close,
        (close_r.left + close_r.right - isz) * 0.5,
        (close_r.top + close_r.bottom - isz) * 0.5,
        isz,
        color_to_d2d(if close_hov {
            pal.danger_text
        } else {
            pal.secondary_text
        }),
        1.5 * s,
        false,
    );
    win.cached_sub_items.push(SubHitItem {
        action: SubBarAction::CloseFind,
        rect: close_r,
        label: String::new(),
        active: false,
        enabled: true,
    });
}

#[allow(clippy::too_many_arguments)]
fn draw_mini_input_box(
    gfx: &SharedGraphics,
    rt: &ID2D1RenderTarget,
    brush: &ID2D1SolidColorBrush,
    r: FloatRect,
    value: &str,
    placeholder: &str,
    focused: bool,
    cursor_char: usize,
    select_all: bool,
    ime_comp: Option<(&str, usize)>,
    pal: &ThemePalette,
    s: f32,
) {
    unsafe {
        brush.SetColor(&color_to_d2d(if focused && select_all && !value.is_empty() {
            pal.accent_soft_bg
        } else {
            pal.panel_bg.with_alpha(0.95)
        }));
        rt.FillRoundedRectangle(&rr(r.left, r.top, r.right, r.bottom, 5.0 * s), brush);
        brush.SetColor(&color_to_d2d(if focused {
            pal.accent_border
        } else {
            pal.panel_border
        }));
        rt.DrawRoundedRectangle(
            &rr(r.left, r.top, r.right, r.bottom, 5.0 * s),
            brush,
            if focused { 1.4 * s } else { 0.9 * s },
            None,
        );
    }

    let is_empty = value.is_empty() && ime_comp.is_none();
    let display_owned: String;
    let (display, color) = if is_empty && !focused {
        (placeholder, pal.muted_text)
    } else if is_empty && focused {
        ("|", pal.primary_text)
    } else if focused {
        let safe_c = cursor_char.min(value.chars().count());
        let mut s_val = if let Some((comp, _)) = ime_comp {
            let b = char_to_byte_idx(value, safe_c);
            format!("{}[{}]{}", &value[..b], comp, &value[b..])
        } else {
            value.to_string()
        };
        if !select_all {
            let caret_idx = if let Some((_, c_off)) = ime_comp {
                safe_c + c_off + 1
            } else {
                safe_c
            };
            let b = char_to_byte_idx(&s_val, caret_idx);
            s_val.insert(b, '|');
        }
        display_owned = s_val;
        (display_owned.as_str(), pal.primary_text)
    } else {
        (value, pal.primary_text)
    };

    let opts = TextDrawOptions {
        wrap: false,
        ellipsis: !focused,
        allow_rtl: true,
        respect_text_scale: false,
        ..Default::default()
    };
    draw_themed_text_with_options_d2d(
        gfx,
        rt,
        display,
        RectF::new(r.left + 6.0 * s, r.top, r.right - 6.0 * s, r.bottom),
        color,
        (11.8 * s).max(MIN_ACCESSIBLE_FONT_PX),
        TextWeight::Medium,
        TextAlign::Leading,
        TextParaAlign::Center,
        &opts,
    );
}

#[allow(clippy::too_many_arguments)]
fn draw_rich_text_rows(
    gfx: &SharedGraphics,
    rt: &ID2D1RenderTarget,
    brush: &ID2D1SolidColorBrush,
    icons: &mut IconCache,
    pane: FloatRect,
    win: &mut OcrResultWindow,
    pal: &ThemePalette,
    s: f32,
) {
    let i18n = OverlayI18n::global();
    let gutter = gutter_rect_for_pane(win, pane);
    let vp = text_content_viewport_rect(win, pane);

    if win.is_loading_state {
        let cx = (pane.left + pane.right) * 0.5;
        let cy = (pane.top + pane.bottom) * 0.5 - 12.0 * s;
        let sr = 12.0 * s;
        unsafe {
            brush.SetColor(&color_to_d2d(pal.chip_bg));
            rt.DrawEllipse(
                &D2D1_ELLIPSE {
                    point: pt(cx, cy),
                    radiusX: sr,
                    radiusY: sr,
                },
                brush,
                2.4 * s,
                None,
            );
            if let Ok(geo) = gfx.d2d_factory.CreatePathGeometry()
                && let Ok(sink) = geo.Open()
            {
                let a0 = win.loading_spin_angle;
                let a1 = a0 + 4.3;
                sink.BeginFigure(
                    pt(cx + sr * a0.cos(), cy + sr * a0.sin()),
                    D2D1_FIGURE_BEGIN_HOLLOW,
                );
                sink.AddArc(&D2D1_ARC_SEGMENT {
                    point: pt(cx + sr * a1.cos(), cy + sr * a1.sin()),
                    size: D2D_SIZE_F {
                        width: sr,
                        height: sr,
                    },
                    rotationAngle: 0.0,
                    sweepDirection: D2D1_SWEEP_DIRECTION_CLOCKWISE,
                    arcSize: D2D1_ARC_SIZE_LARGE,
                });
                sink.EndFigure(D2D1_FIGURE_END_OPEN);
                if sink.Close().is_ok() {
                    brush.SetColor(&color_to_d2d(pal.accent));
                    rt.DrawGeometry(&geo, brush, 2.4 * s, None);
                }
            }
        }
        draw_themed_text_d2d(
            gfx,
            rt,
            &i18n.tr("正在识别文字...", "Recognizing text..."),
            RectF::new(pane.left + 16.0 * s, cy + 20.0 * s, pane.right - 16.0 * s, cy + 48.0 * s),
            pal.secondary_text,
            (13.0 * s).max(MIN_ACCESSIBLE_FONT_PX),
            TextWeight::Medium,
            TextAlign::Center,
            TextParaAlign::Center,
        );
        win.text_total_height = 0.0;
        win.text_max_scroll = 0.0;
        return;
    }

    unsafe {
        brush.SetColor(&color_to_d2d(pal.panel_hover_bg.with_alpha(0.50)));
        rt.FillRectangle(
            &rect_f(gutter.left, gutter.top, gutter.right, gutter.bottom),
            brush,
        );
        brush.SetColor(&color_to_d2d(pal.divider.with_alpha(0.45)));
        rt.FillRectangle(
            &rect_f(gutter.right, gutter.top, gutter.right + 1.0, gutter.bottom),
            brush,
        );
    }

    let rows_len = win.document.rows().len();
    if rows_len == 0 {
        let empty_msg = if win.document.has_original_content() {
            i18n.tr(
                "内容已清空  ·  按 Ctrl+Z 撤销或点击「还原原文」",
                "All lines removed  ·  Press Ctrl+Z to undo or Reset",
            )
        } else {
            i18n.tr("未识别到文字", "No text recognized")
        };
        draw_themed_text_d2d(
            gfx,
            rt,
            &empty_msg,
            RectF::new(vp.left + 8.0 * s, vp.top, vp.right - 8.0 * s, vp.bottom),
            pal.muted_text,
            (13.0 * s).max(MIN_ACCESSIBLE_FONT_PX),
            TextWeight::Medium,
            TextAlign::Center,
            TextParaAlign::Center,
        );
        win.text_total_height = 0.0;
        win.text_max_scroll = 0.0;
        return;
    }

    let font_px = row_font_px(s);
    let pad_y = ROW_PAD_Y_BASE * s;
    let para_gap = PARAGRAPH_GAP_BASE * s;
    let text_left = vp.left + 6.0 * s;
    let copy_btn_w = 24.0 * s;
    let text_right = (vp.right - copy_btn_w - 8.0 * s).max(text_left + 40.0 * s);
    let max_text_w = (text_right - text_left).max(40.0);
    let show_translated = win.showing_translated
        && !win.peeking_original
        && !win.translate_state.translated_lines.is_empty();
    let tr_sub_h = if show_translated { 20.0 * s } else { 0.0 };

    let mut row_text_heights: Vec<f32> = Vec::with_capacity(rows_len);
    let mut content_y = 6.0 * s;
    for (idx, row) in win.document.rows().iter().enumerate() {
        if idx > 0 && row.paragraph_break_before {
            content_y += para_gap;
        }
        let is_caret_row = win.has_caret && win.text_caret.line == idx as i32;
        let meas_str = if is_caret_row && win.ime_composing && !win.ime_comp_str.is_empty() {
            let b = char_to_byte_idx(&row.text, win.text_caret.offset);
            format!("{}{}{}", &row.text[..b], win.ime_comp_str, &row.text[b..])
        } else {
            row.text.clone()
        };
        let wrapped_h = measure_wrapped_text_height(gfx, &meas_str, max_text_w, font_px);
        let has_tr_sub = show_translated && {
            let tb = block_text_for_row(win, idx);
            !tb.is_empty() && tb != row.text
        };
        let step = (wrapped_h + pad_y * 2.0 + if has_tr_sub { tr_sub_h } else { 0.0 })
            .max(ROW_HEIGHT_BASE * s);
        win.cached_row_metrics.push((idx, content_y, step));
        row_text_heights.push(wrapped_h);
        content_y += step;
    }
    win.text_total_height = content_y + 8.0 * s;
    win.text_max_scroll = (win.text_total_height - vp.height()).max(0.0);
    win.text_scroll_y = win.text_scroll_y.clamp(0.0, win.text_max_scroll);

    let full_clip = rect_f(
        pane.left + 1.0,
        gutter.top,
        pane.right - 1.0,
        pane.bottom - 2.0 * s,
    );
    unsafe {
        rt.PushAxisAlignedClip(&full_clip, D2D1_ANTIALIAS_MODE_PER_PRIMITIVE);
    }

    let sel_pair = if win.has_caret && win.text_anchor != win.text_caret {
        if win.text_anchor <= win.text_caret {
            Some((win.text_anchor, win.text_caret))
        } else {
            Some((win.text_caret, win.text_anchor))
        }
    } else {
        None
    };

    let now_ms = now_epoch_ms();
    let ln_opts = TextDrawOptions {
        wrap: false,
        ellipsis: false,
        allow_rtl: false,
        respect_text_scale: false,
        ..Default::default()
    };
    let tr_opts = TextDrawOptions {
        wrap: false,
        ellipsis: true,
        allow_rtl: true,
        respect_text_scale: false,
        ..Default::default()
    };
    let success_col = ColorF::from_hex(0x10B981, 1.0);

    for idx in 0..rows_len {
        let (_, rel_top, row_step) = win.cached_row_metrics[idx];
        let wrapped_h = row_text_heights[idx];
        let row = &win.document.rows()[idx];
        let cur_y = vp.top + rel_top - win.text_scroll_y;
        let row_rect = FloatRect::new(
            gutter.left + 2.0 * s,
            cur_y,
            vp.right - 4.0 * s,
            cur_y + row_step,
        );
        win.cached_row_rects.push((idx, row_rect));

        let in_viewport =
            row_rect.bottom >= vp.top - row_step && row_rect.top <= vp.bottom + row_step;
        if !in_viewport {
            continue;
        }

        let row_sel = win.selected_row_anchor >= 0
            && win.selected_row_end >= 0
            && (idx as i32) >= win.selected_row_anchor.min(win.selected_row_end)
            && (idx as i32) <= win.selected_row_anchor.max(win.selected_row_end);
        let linked_canvas_hover = win
            .hover_canvas_line
            .is_some_and(|ci| row.source_ocr_line_ids.contains(&(ci as i32)))
            || win
                .selected_canvas_lines
                .iter()
                .any(|&ci| row.source_ocr_line_ids.contains(&(ci as i32)));
        let row_hovered = win.hover_line_index == Some(idx);
        let is_caret_row = win.has_caret && win.text_caret.line == idx as i32;
        let recently_copied = win.copied_line_index == Some(idx)
            && now_ms < win.copied_feedback_until_ms
            && win.copied_succeeded;

        let row_rr = rr(
            row_rect.left,
            row_rect.top,
            row_rect.right,
            row_rect.bottom,
            6.0 * s,
        );
        if recently_copied {
            unsafe {
                brush.SetColor(&color_to_d2d(success_col.with_alpha(0.24)));
                rt.FillRoundedRectangle(&row_rr, brush);
            }
        } else if row_sel {
            unsafe {
                brush.SetColor(&color_to_d2d(pal.accent_soft_bg));
                rt.FillRoundedRectangle(&row_rr, brush);
                brush.SetColor(&color_to_d2d(pal.accent.with_alpha(if pal.is_high_contrast {
                    1.0
                } else {
                    0.46
                })));
                rt.DrawRoundedRectangle(&row_rr, brush, 1.0 * s, None);
            }
        } else if linked_canvas_hover {
            unsafe {
                brush.SetColor(&color_to_d2d(pal.accent_soft_bg.with_alpha(0.75)));
                rt.FillRoundedRectangle(&row_rr, brush);
            }
        } else if (row_hovered && !win.is_selecting_text) || is_caret_row {
            unsafe {
                brush.SetColor(&color_to_d2d(pal.chip_bg));
                rt.FillRoundedRectangle(&row_rr, brush);
            }
        } else if idx % 2 == 1 {
            unsafe {
                brush.SetColor(&color_to_d2d(pal.chip_bg.with_alpha(pal.chip_bg.a * 0.45)));
                rt.FillRoundedRectangle(&row_rr, brush);
            }
        }

        if row_sel {
            let bar_inset_y = (3.5 * s).min(row_step * 0.18);
            unsafe {
                brush.SetColor(&color_to_d2d(pal.accent));
                rt.FillRoundedRectangle(
                    &rr(
                        row_rect.left + 1.5 * s,
                        cur_y + bar_inset_y,
                        row_rect.left + 4.5 * s,
                        cur_y + row_step - bar_inset_y,
                        1.5 * s,
                    ),
                    brush,
                );
            }
        }

        let ln_str = format!("{:02}", idx + 1);
        let ln_color = if row_sel || is_caret_row {
            pal.accent_text
        } else if win.hover_gutter_row == Some(idx) {
            pal.primary_text
        } else {
            pal.muted_text
        };
        draw_themed_text_with_options_d2d(
            gfx,
            rt,
            &ln_str,
            RectF::new(
                gutter.left + 4.0 * s,
                cur_y + pad_y,
                gutter.right - 5.0 * s,
                cur_y + pad_y + font_px * 1.50,
            ),
            ln_color,
            (11.8 * s).max(MIN_ACCESSIBLE_FONT_PX),
            if row_sel || is_caret_row {
                TextWeight::SemiBold
            } else {
                TextWeight::Medium
            },
            TextAlign::Trailing,
            TextParaAlign::Center,
            &ln_opts,
        );

        let display_text = if is_caret_row && win.ime_composing && !win.ime_comp_str.is_empty() {
            let b = char_to_byte_idx(&row.text, win.text_caret.offset);
            format!("{}{}{}", &row.text[..b], win.ime_comp_str, &row.text[b..])
        } else {
            row.text.clone()
        };

        if let Some(layout) = build_row_text_layout(gfx, &display_text, max_text_w, font_px) {
            let text_y = cur_y + pad_y;

            for (mi, m) in win.find_matches.iter().enumerate() {
                if m.row_idx != idx {
                    continue;
                }
                let c0 = byte_to_char_idx(&row.text, m.byte_start);
                let c1 = byte_to_char_idx(&row.text, m.byte_end);
                let col = if mi == win.find_active_idx {
                    pal.accent.with_alpha(0.45)
                } else {
                    ColorF::from_hex(0xF59E0B, 0.30)
                };
                highlight_char_span(
                    rt,
                    brush,
                    &layout,
                    &display_text,
                    text_left,
                    text_y,
                    c0,
                    c1,
                    col,
                    s,
                );
            }

            if let Some((sa, se)) = sel_pair
                && (idx as i32) >= sa.line
                && (idx as i32) <= se.line
            {
                let c0 = if idx as i32 == sa.line { sa.offset } else { 0 };
                let c1 = if idx as i32 == se.line {
                    se.offset
                } else {
                    row.text.chars().count()
                };
                if c0 < c1 {
                    highlight_char_span(
                        rt,
                        brush,
                        &layout,
                        &display_text,
                        text_left,
                        text_y,
                        c0,
                        c1,
                        pal.accent.with_alpha(0.30),
                        s,
                    );
                }
            }

            unsafe {
                brush.SetColor(&color_to_d2d(pal.primary_text));
                rt.DrawTextLayout(
                    pt(text_left, text_y),
                    &layout,
                    brush,
                    D2D1_DRAW_TEXT_OPTIONS_CLIP,
                );
            }

            if is_caret_row {
                if win.ime_composing && !win.ime_comp_str.is_empty() {
                    let c0 = win.text_caret.offset;
                    let c1 = c0 + win.ime_comp_str.chars().count();
                    underline_char_span(
                        rt,
                        brush,
                        &layout,
                        &display_text,
                        text_left,
                        text_y,
                        c0,
                        c1,
                        pal.accent,
                        s,
                    );
                }
                let caret_c = if win.ime_composing {
                    win.text_caret.offset + win.ime_comp_cursor_chars
                } else {
                    win.text_caret.offset
                };
                let u_caret = char_to_utf16_pos(&display_text, caret_c);
                let (mut cx, mut cy) = (0.0, 0.0);
                let mut cm = DWRITE_HIT_TEST_METRICS::default();
                if unsafe { layout.HitTestTextPosition(u_caret, false, &mut cx, &mut cy, &mut cm) }
                    .is_ok()
                {
                    let line_top = text_y + cy + 1.0 * s;
                    let line_h = if cm.height > 2.0 {
                        cm.height
                    } else {
                        font_px * 1.35
                    };
                    unsafe {
                        brush.SetColor(&color_to_d2d(pal.accent));
                        rt.FillRectangle(
                            &rect_f(
                                text_left + cx,
                                line_top,
                                text_left + cx + 1.8 * s,
                                line_top + (line_h - 2.0 * s).max(12.0 * s),
                            ),
                            brush,
                        );
                    }
                }
            }
        }

        if show_translated {
            let tr_block = block_text_for_row(win, idx);
            if !tr_block.is_empty() && tr_block != row.text {
                let tr_top = cur_y + pad_y + wrapped_h;
                draw_themed_text_with_options_d2d(
                    gfx,
                    rt,
                    &tr_block,
                    RectF::new(text_left + 8.0 * s, tr_top, text_right, cur_y + row_step),
                    pal.accent_text,
                    (11.8 * s).max(MIN_ACCESSIBLE_FONT_PX),
                    TextWeight::Medium,
                    TextAlign::Leading,
                    TextParaAlign::Center,
                    &tr_opts,
                );
            }
        }

        let copy_r = FloatRect::new(
            vp.right - copy_btn_w - 4.0 * s,
            cur_y + pad_y,
            vp.right - 4.0 * s,
            cur_y + pad_y + 22.0 * s,
        );
        win.cached_block_copy_rects.push((idx, copy_r));
        if row_hovered || win.hover_line_copy_btn == Some(idx) || recently_copied {
            let btn_hov = win.hover_line_copy_btn == Some(idx);
            unsafe {
                brush.SetColor(&color_to_d2d(if recently_copied {
                    success_col.with_alpha(0.22)
                } else if btn_hov {
                    pal.accent_soft_bg
                } else {
                    pal.chip_bg
                }));
                rt.FillRoundedRectangle(
                    &rr(copy_r.left, copy_r.top, copy_r.right, copy_r.bottom, 5.0 * s),
                    brush,
                );
            }
            let isz = 12.0 * s;
            icons.draw_icon(
                gfx,
                rt,
                brush,
                if recently_copied {
                    LucideIcon::CheckCircle
                } else {
                    LucideIcon::Copy
                },
                (copy_r.left + copy_r.right - isz) * 0.5,
                (copy_r.top + copy_r.bottom - isz) * 0.5,
                isz,
                color_to_d2d(if recently_copied {
                    success_col
                } else {
                    pal.primary_text
                }),
                1.5 * s,
                false,
            );
        }
    }

    draw_workbench_scrollbar(rt, brush, pane, vp, win, pal, s);

    unsafe {
        rt.PopAxisAlignedClip();
    }
}

/// 统一绘制滚动条（支持 `4.5 -> 6.0px` hover 宽度过渡，正文与表格预览共用）。
fn draw_workbench_scrollbar(
    rt: &ID2D1RenderTarget,
    brush: &ID2D1SolidColorBrush,
    pane: FloatRect,
    vp: FloatRect,
    win: &mut OcrResultWindow,
    pal: &ThemePalette,
    s: f32,
) {
    if win.text_max_scroll <= 0.5 {
        return;
    }
    let active = win.hover_scrollbar || win.dragging_scrollbar;
    let thumb_w = (if active { 6.0 } else { 4.5 }) * s;
    let right_edge = pane.right - 3.0 * s;
    let hit_track = FloatRect::new(
        right_edge - 9.0 * s,
        vp.top + 4.0 * s,
        right_edge + 1.0 * s,
        vp.bottom - 4.0 * s,
    );
    let track_h = hit_track.height().max(24.0);
    let thumb_h = ((vp.height() / win.text_total_height.max(1.0)) * track_h).clamp(24.0 * s, track_h);
    let ratio = (win.text_scroll_y / win.text_max_scroll.max(1.0)).clamp(0.0, 1.0);
    let thumb_top = hit_track.top + (track_h - thumb_h) * ratio;
    let vis_thumb = FloatRect::new(right_edge - thumb_w, thumb_top, right_edge, thumb_top + thumb_h);

    win.cached_scrollbar_track = hit_track;
    win.cached_scrollbar_thumb = FloatRect::new(hit_track.left, thumb_top, hit_track.right, thumb_top + thumb_h);

    unsafe {
        if active {
            brush.SetColor(&color_to_d2d(pal.divider.with_alpha(0.24)));
            rt.FillRoundedRectangle(
                &rr(
                    right_edge - thumb_w,
                    hit_track.top,
                    right_edge,
                    hit_track.bottom,
                    thumb_w * 0.5,
                ),
                brush,
            );
        }
        brush.SetColor(&color_to_d2d(if win.dragging_scrollbar {
            pal.accent.with_alpha(0.85)
        } else if win.hover_scrollbar {
            pal.primary_text.with_alpha(0.45)
        } else {
            pal.muted_text.with_alpha(0.48)
        }));
        rt.FillRoundedRectangle(
            &rr(
                vis_thumb.left,
                vis_thumb.top,
                vis_thumb.right,
                vis_thumb.bottom,
                thumb_w * 0.5,
            ),
            brush,
        );
    }
}

fn draw_table_preview(
    gfx: &SharedGraphics,
    rt: &ID2D1RenderTarget,
    brush: &ID2D1SolidColorBrush,
    pane: FloatRect,
    win: &mut OcrResultWindow,
    pal: &ThemePalette,
    s: f32,
) {
    let table: OcrTableGrid = win.document.effective_table();
    let vp = text_content_viewport_rect(win, pane);
    let area = FloatRect::new(pane.left + 10.0 * s, vp.top, pane.right - 14.0 * s, vp.bottom);
    let cols = table.col_count.max(1);
    let rows = table.cells.len().max(1);
    let row_h = (30.0 * s).max(26.0);
    let col_w = (area.width() / cols as f32).max(56.0 * s);

    win.text_total_height = (rows as f32) * row_h + 12.0 * s;
    win.text_max_scroll = (win.text_total_height - area.height()).max(0.0);
    win.text_scroll_y = win.text_scroll_y.clamp(0.0, win.text_max_scroll);

    let cell_opts = TextDrawOptions {
        wrap: false,
        ellipsis: true,
        allow_rtl: true,
        respect_text_scale: false,
        ..Default::default()
    };

    let clip = rect_f(pane.left + 1.0, area.top, pane.right - 1.0, area.bottom);
    unsafe {
        rt.PushAxisAlignedClip(&clip, D2D1_ANTIALIAS_MODE_PER_PRIMITIVE);
    }
    for (r_idx, row_cells) in table.cells.iter().enumerate() {
        let y0 = area.top + 4.0 * s + (r_idx as f32) * row_h - win.text_scroll_y;
        let y1 = y0 + row_h;
        if y1 < area.top || y0 > area.bottom {
            continue;
        }
        let bg = if r_idx == 0 {
            pal.accent_soft_bg
        } else if r_idx % 2 == 1 {
            pal.panel_hover_bg.with_alpha(0.55)
        } else {
            pal.panel_bg.with_alpha(0.35)
        };
        unsafe {
            brush.SetColor(&color_to_d2d(bg));
            rt.FillRectangle(&rect_f(area.left, y0, area.right, y1), brush);
            brush.SetColor(&color_to_d2d(pal.divider.with_alpha(0.45)));
            rt.DrawRectangle(&rect_f(area.left, y0, area.right, y1), brush, 0.8 * s, None);
        }
        for c_idx in 0..cols {
            let x0 = area.left + (c_idx as f32) * col_w;
            let x1 = (x0 + col_w).min(area.right);
            if c_idx > 0 {
                unsafe {
                    brush.SetColor(&color_to_d2d(pal.divider.with_alpha(0.38)));
                    rt.FillRectangle(&rect_f(x0, y0, x0 + 0.8 * s, y1), brush);
                }
            }
            let cell = row_cells.get(c_idx).map(String::as_str).unwrap_or("");
            draw_themed_text_with_options_d2d(
                gfx,
                rt,
                cell,
                RectF::new(x0 + 8.0 * s, y0, x1 - 6.0 * s, y1),
                pal.primary_text,
                (12.2 * s).max(MIN_ACCESSIBLE_FONT_PX),
                if r_idx == 0 {
                    TextWeight::SemiBold
                } else {
                    TextWeight::Medium
                },
                TextAlign::Leading,
                TextParaAlign::Center,
                &cell_opts,
            );
        }
    }

    draw_workbench_scrollbar(rt, brush, pane, area, win, pal, s);

    unsafe {
        rt.PopAxisAlignedClip();
    }
}

/// P0-7 修复：经 `IDWriteTextLayout::HitTestTextRange` 逐折行绘制精确多行字符选区/查找高亮！
#[allow(clippy::too_many_arguments)]
fn highlight_char_span(
    rt: &ID2D1RenderTarget,
    brush: &ID2D1SolidColorBrush,
    layout: &IDWriteTextLayout,
    text: &str,
    origin_x: f32,
    origin_y: f32,
    c0: usize,
    c1: usize,
    color: ColorF,
    s: f32,
) {
    if c1 <= c0 {
        return;
    }
    let u0 = char_to_utf16_pos(text, c0);
    let u1 = char_to_utf16_pos(text, c1);
    if u1 <= u0 {
        return;
    }
    let len = u1 - u0;
    let mut actual_count = 0u32;
    let _ = unsafe { layout.HitTestTextRange(u0, len, origin_x, origin_y, None, &mut actual_count) };
    if actual_count == 0 {
        return;
    }
    let mut metrics = vec![DWRITE_HIT_TEST_METRICS::default(); actual_count as usize];
    if unsafe {
        layout.HitTestTextRange(
            u0,
            len,
            origin_x,
            origin_y,
            Some(&mut metrics),
            &mut actual_count,
        )
    }
    .is_ok()
    {
        unsafe {
            brush.SetColor(&color_to_d2d(color));
            for hm in metrics.iter().take(actual_count as usize) {
                if hm.width <= 0.0 || hm.height <= 0.0 {
                    continue;
                }
                rt.FillRoundedRectangle(
                    &rr(
                        hm.left,
                        hm.top,
                        hm.left + hm.width,
                        hm.top + hm.height,
                        3.0 * s,
                    ),
                    brush,
                );
            }
        }
    }
}

/// P0-7 修复：经 `HitTestTextRange` 逐折行绘制 IME 组合串下划线（彻底支持跨折行 IME 输入）。
#[allow(clippy::too_many_arguments)]
fn underline_char_span(
    rt: &ID2D1RenderTarget,
    brush: &ID2D1SolidColorBrush,
    layout: &IDWriteTextLayout,
    text: &str,
    origin_x: f32,
    origin_y: f32,
    c0: usize,
    c1: usize,
    color: ColorF,
    s: f32,
) {
    if c1 <= c0 {
        return;
    }
    let u0 = char_to_utf16_pos(text, c0);
    let u1 = char_to_utf16_pos(text, c1);
    if u1 <= u0 {
        return;
    }
    let len = u1 - u0;
    let mut actual_count = 0u32;
    let _ = unsafe { layout.HitTestTextRange(u0, len, origin_x, origin_y, None, &mut actual_count) };
    if actual_count == 0 {
        return;
    }
    let mut metrics = vec![DWRITE_HIT_TEST_METRICS::default(); actual_count as usize];
    if unsafe {
        layout.HitTestTextRange(
            u0,
            len,
            origin_x,
            origin_y,
            Some(&mut metrics),
            &mut actual_count,
        )
    }
    .is_ok()
    {
        unsafe {
            brush.SetColor(&color_to_d2d(color));
            for hm in metrics.iter().take(actual_count as usize) {
                if hm.width <= 0.0 || hm.height <= 0.0 {
                    continue;
                }
                let uy = hm.top + hm.height - 2.0 * s;
                rt.FillRectangle(
                    &rect_f(hm.left, uy, hm.left + hm.width, uy + 1.8 * s),
                    brush,
                );
            }
        }
    }
}

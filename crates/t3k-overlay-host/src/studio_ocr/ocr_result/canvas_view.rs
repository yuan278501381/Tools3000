//! OCR 结果工作台左侧原图画布视图 (`studio_ocr/ocr_result/canvas_view.rs`)：
//! - 严格统一扣除 30px 上下文条的 `img_vp` 坐标系与 DPI 缩放 `bottom_clearance`；
//! - 50%~500% 光标中心缩放平移 + 底部微晶缩放条（四角矢量全览图标 + 等宽百分比 + 边界 0.36 灰显 + 修正高亮）；
//! - 双原位渲染风格 (`Overlay` 与 `CleanLayout`) 均支持单行与跨行精确字符级蓝色高亮；
//! - `hit_test_canvas_char` 空隙吸附最近行并返回 `0..=len` 中点判定，单/多行统一半开区间 `[start, end)`；
//! - ROI 顶部居中退出胶囊 + 虚线框 + 实时 `W x H` 像素尺寸角标；
//! - 译图态屏蔽原文行框、译文块虚线悬停提示、出界钳制内联改字框（支持全选/光标/IME/提示）；
//! - 加载/翻译/VLM/ROI 半透明柔和遮罩 + 居中微晶旋转动画胶囊。

use t3k_graphics::{
    ColorF, FloatingOverlayStyle, GlassPanelStyle, RectF, RectI, ThemePalette, draw_glass_panel,
};
use t3k_ocr::types::{FloatRect, OcrResult, PixelRect, build_proportional_char_boxes};
use t3k_ocr::ui::result_window::{
    OcrCanvasImageMetrics, OcrCanvasZoomBarLayout, OcrInPlaceStyle, OcrResultViewMath, OcrViewMode,
    OcrZoomBarButton,
};
use t3k_window_manager::core::constants::FONT_MONO_FAMILY;
use windows::Win32::Graphics::Direct2D::Common::{
    D2D_SIZE_F, D2D1_COLOR_F, D2D1_FIGURE_BEGIN_HOLLOW, D2D1_FIGURE_END_OPEN,
};
use windows::Win32::Graphics::Direct2D::{
    D2D1_ANTIALIAS_MODE_PER_PRIMITIVE, D2D1_ARC_SEGMENT, D2D1_ARC_SIZE_LARGE, D2D1_CAP_STYLE_FLAT,
    D2D1_DASH_STYLE_DASH, D2D1_ELLIPSE, D2D1_LINE_JOIN_MITER, D2D1_ROUNDED_RECT,
    D2D1_STROKE_STYLE_PROPERTIES, D2D1_SWEEP_DIRECTION_CLOCKWISE, ID2D1RenderTarget,
    ID2D1SolidColorBrush, ID2D1StrokeStyle,
};
use windows_numerics::Vector2;

use super::{
    CanvasBarAction, CanvasBarHitItem, FOOTER_HEIGHT_BASE, HEADER_HEIGHT_BASE, OcrResultWindow,
    SPLIT_GAP_BASE,
};
use crate::capture::inplace_translate_flow::OcrLineBox;
use crate::capture::pin_window_native::{
    draw_image_buf_high_quality_d2d, write_unicode_text_to_clipboard,
};
use crate::native_win::{
    TextDrawOptions, color_to_d2d, draw_themed_text_d2d, draw_themed_text_with_options_d2d,
    now_epoch_ms,
};
use crate::overlay_i18n::OverlayI18n;
use crate::render::d2d::{SharedGraphics, TextAlign, TextParaAlign, TextWeight, rect_f};
use crate::render::svg_path::IconCache;
use crate::theme_sync::{MIN_ACCESSIBLE_FONT_PX, OverlayThemeHub};

/// 画布上方 30px 上下文工具条基准高度（1:1 对齐 `main`）。
pub const CANVAS_BAR_HEIGHT_BASE: f32 = 30.0;
/// Split 视图左画布分栏比例（1:1 对齐 `main` 0.52 / 0.48）。
pub const SPLIT_LEFT_RATIO: f32 = 0.52;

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

#[inline]
fn pixel_to_rect_i(r: PixelRect) -> RectI {
    RectI::from_xywh(r.x, r.y, r.width.max(1), r.height.max(1))
}

/// 底部悬浮微晶缩放条为画布平移预留的 DPI 缩放净空高度（SSOT）。
#[inline]
pub fn canvas_bottom_clearance(s: f32) -> f32 {
    (OcrResultViewMath::ZOOM_BAR_HEIGHT_BASE + 14.0) * OcrResultViewMath::safe_scale(s)
}

fn create_dashed_stroke(gfx: &SharedGraphics) -> Option<ID2D1StrokeStyle> {
    let props = D2D1_STROKE_STYLE_PROPERTIES {
        startCap: D2D1_CAP_STYLE_FLAT,
        endCap: D2D1_CAP_STYLE_FLAT,
        dashCap: D2D1_CAP_STYLE_FLAT,
        lineJoin: D2D1_LINE_JOIN_MITER,
        miterLimit: 10.0,
        dashStyle: D2D1_DASH_STYLE_DASH,
        dashOffset: 0.0,
    };
    unsafe { gfx.d2d_factory.CreateStrokeStyle(&props, None).ok() }
}

/// 由 `OcrResult` 列表构造用于原位高亮/翻译的 `OcrLineBox`（保留逐字矩形，缺失时按字符等比插值）。
pub fn build_ocr_line_boxes(lines: &[OcrResult]) -> Vec<OcrLineBox> {
    lines
        .iter()
        .map(|l| {
            let char_boxes = if l.char_boxes.is_empty() && !l.text.is_empty() {
                build_proportional_char_boxes(&l.text, l.box_rect)
            } else {
                l.char_boxes.clone()
            };
            OcrLineBox {
                rect: pixel_to_rect_i(l.box_rect),
                text: l.text.clone(),
                char_boxes: char_boxes.into_iter().map(pixel_to_rect_i).collect(),
                detected_lang: infer_line_script_lang(&l.text),
            }
        })
        .collect()
}

fn infer_line_script_lang(text: &str) -> String {
    let mut cjk = 0usize;
    let mut jp = 0usize;
    let mut kr = 0usize;
    let mut latin = 0usize;
    for ch in text.chars() {
        if ('\u{3040}'..='\u{30FF}').contains(&ch) {
            jp += 1;
        } else if ('\u{AC00}'..='\u{D7AF}').contains(&ch) {
            kr += 1;
        } else if ('\u{4E00}'..='\u{9FFF}').contains(&ch) {
            cjk += 1;
        } else if ch.is_ascii_alphabetic() {
            latin += 1;
        }
    }
    if jp > 0 {
        "ja".to_string()
    } else if kr > 0 {
        "ko".to_string()
    } else if cjk > latin {
        "zh".to_string()
    } else if latin > 0 {
        "en".to_string()
    } else {
        "Auto".to_string()
    }
}

/// 根据显式总宽高计算左画布几何（适配窗口动态尺寸与离线 D2D 快照）。
pub fn canvas_pane_rect_for_size(
    win: &OcrResultWindow,
    total_w: f32,
    total_h: f32,
) -> FloatRect {
    if win.view_mode == OcrViewMode::Text {
        return FloatRect::default();
    }
    let s = OcrResultViewMath::safe_scale(win.dpi_scale);
    let pad = 12.0 * s;
    let header_h = HEADER_HEIGHT_BASE * s;
    let footer_h = FOOTER_HEIGHT_BASE * s;
    let top = header_h + 6.0 * s;
    let bottom = (total_h - footer_h - 6.0 * s).max(top + 80.0 * s);

    if win.view_mode == OcrViewMode::InPlace {
        return FloatRect::new(pad, top, (total_w - pad).max(pad + 120.0 * s), bottom);
    }

    let gap = SPLIT_GAP_BASE * s;
    let usable_w = (total_w - pad * 2.0 - gap).max(200.0 * s);
    let left_w = (usable_w * SPLIT_LEFT_RATIO).floor().max(160.0 * s);
    let right_w = (usable_w - left_w).max(160.0 * s);
    if OverlayI18n::global().is_rtl() {
        let left = pad + right_w + gap;
        FloatRect::new(left, top, (total_w - pad).max(left + 120.0 * s), bottom)
    } else {
        FloatRect::new(pad, top, pad + left_w, bottom)
    }
}

pub fn canvas_pane_rect(win: &OcrResultWindow) -> FloatRect {
    canvas_pane_rect_for_size(
        win,
        win.window_rect.width.max(320) as f32,
        win.window_rect.height.max(240) as f32,
    )
}

/// 扣除顶部 30px 上下文工具条后的画布有效图像视口（渲染、命中、缩放、平移、徽标唯一坐标系）。
pub fn canvas_image_viewport_for_pane(win: &OcrResultWindow, pane: FloatRect) -> FloatRect {
    if !pane.is_valid() {
        return FloatRect::default();
    }
    let s = OcrResultViewMath::safe_scale(win.dpi_scale);
    let bar_h = CANVAS_BAR_HEIGHT_BASE * s;
    FloatRect::new(
        pane.left,
        (pane.top + bar_h).min(pane.bottom),
        pane.right,
        pane.bottom,
    )
}

pub fn current_canvas_metrics_for_pane(
    win: &OcrResultWindow,
    pane: FloatRect,
) -> OcrCanvasImageMetrics {
    let Some(ref img) = win.image else {
        return OcrCanvasImageMetrics::default();
    };
    let s = OcrResultViewMath::safe_scale(win.dpi_scale);
    let img_vp = canvas_image_viewport_for_pane(win, pane);
    let bottom_clearance = canvas_bottom_clearance(s);
    OcrResultViewMath::compute_canvas_image_metrics(
        img_vp,
        img.width as i32,
        img.height as i32,
        win.zoom,
        win.pan_x,
        win.pan_y,
        s,
        bottom_clearance,
    )
}

/// 命中画布上的二维码/条码绿框热区索引（译图态屏蔽）。
pub fn hit_test_qr_code(win: &OcrResultWindow, pane: FloatRect, x: f32, y: f32) -> Option<usize> {
    if win.qr_codes.is_empty() || (win.showing_translated && !win.peeking_original) {
        return None;
    }
    let img_vp = canvas_image_viewport_for_pane(win, pane);
    if !img_vp.contains_point(x, y) {
        return None;
    }
    let metrics = current_canvas_metrics_for_pane(win, pane);
    if !metrics.valid {
        return None;
    }
    let pad = 4.0 * OcrResultViewMath::safe_scale(win.dpi_scale);
    for (idx, qr) in win.qr_codes.iter().enumerate() {
        let sr = image_rect_to_screen(
            &metrics,
            qr.box_rect.x,
            qr.box_rect.y,
            qr.box_rect.width,
            qr.box_rect.height,
        );
        if x >= sr.left - pad && x <= sr.right + pad && y >= sr.top - pad && y <= sr.bottom + pad {
            return Some(idx);
        }
    }
    None
}

/// 将画布屏幕拖框坐标转换为原图像素 `PixelRect`。
pub fn screen_marquee_to_image_rect(
    win: &OcrResultWindow,
    pane: FloatRect,
    x0: f32,
    y0: f32,
    x1: f32,
    y1: f32,
) -> Option<PixelRect> {
    let img = win.image.as_ref()?;
    let metrics = current_canvas_metrics_for_pane(win, pane);
    if !metrics.valid || metrics.effective_scale <= 0.001 {
        return None;
    }
    let sc = metrics.effective_scale;
    let ix0 = (((x0.min(x1) - metrics.image_rect.left) / sc).floor() as i32)
        .clamp(0, img.width as i32);
    let iy0 = (((y0.min(y1) - metrics.image_rect.top) / sc).floor() as i32)
        .clamp(0, img.height as i32);
    let ix1 = (((x0.max(x1) - metrics.image_rect.left) / sc).ceil() as i32)
        .clamp(0, img.width as i32);
    let iy1 = (((y0.max(y1) - metrics.image_rect.top) / sc).ceil() as i32)
        .clamp(0, img.height as i32);
    if ix1 > ix0 + 4 && iy1 > iy0 + 4 {
        Some(PixelRect::new(ix0, iy0, ix1 - ix0, iy1 - iy0))
    } else {
        None
    }
}

pub fn current_canvas_metrics(win: &OcrResultWindow) -> OcrCanvasImageMetrics {
    current_canvas_metrics_for_pane(win, canvas_pane_rect(win))
}

pub fn zoom_bar_layout_for_pane(win: &OcrResultWindow, pane: FloatRect) -> OcrCanvasZoomBarLayout {
    let s = OcrResultViewMath::safe_scale(win.dpi_scale);
    let img_vp = canvas_image_viewport_for_pane(win, pane);
    OcrResultViewMath::compute_canvas_zoom_bar_layout(img_vp, s, win.image.is_some())
}

pub fn zoom_bar_layout(win: &OcrResultWindow) -> OcrCanvasZoomBarLayout {
    zoom_bar_layout_for_pane(win, canvas_pane_rect(win))
}

#[inline]
pub fn image_rect_to_screen(
    metrics: &OcrCanvasImageMetrics,
    rx: i32,
    ry: i32,
    rw: i32,
    rh: i32,
) -> FloatRect {
    let sc = metrics.effective_scale;
    let x0 = metrics.image_rect.left + (rx as f32) * sc;
    let y0 = metrics.image_rect.top + (ry as f32) * sc;
    let x1 = x0 + (rw.max(1) as f32) * sc;
    let y1 = y0 + (rh.max(1) as f32) * sc;
    FloatRect::new(x0, y0, x1, y1)
}

#[inline]
pub fn image_rect_i_to_screen(metrics: &OcrCanvasImageMetrics, r: RectI) -> FloatRect {
    image_rect_to_screen(metrics, r.left, r.top, r.width(), r.height())
}

/// 命中画布上的原文 OCR 行索引（译图展示态自动屏蔽原文行框，避免误触发原文划选/光标）。
pub fn hit_test_canvas_line(
    win: &OcrResultWindow,
    pane: FloatRect,
    x: f32,
    y: f32,
) -> Option<usize> {
    if win.showing_translated && !win.peeking_original {
        return None;
    }
    let img_vp = canvas_image_viewport_for_pane(win, pane);
    if !img_vp.contains_point(x, y) {
        return None;
    }
    let metrics = current_canvas_metrics_for_pane(win, pane);
    if !metrics.valid {
        return None;
    }
    let pad = 3.0 * OcrResultViewMath::safe_scale(win.dpi_scale);
    for (idx, lb) in win.ocr_line_boxes.iter().enumerate() {
        let r = image_rect_i_to_screen(&metrics, lb.rect);
        if x >= r.left - pad && x <= r.right + pad && y >= r.top - pad && y <= r.bottom + pad {
            return Some(idx);
        }
    }
    None
}

/// 译图模式下命中可双击内联改字的译文块索引（1:1 对齐 `main:hitTestTranslatedBlock`）。
pub fn hit_test_translated_block(
    win: &OcrResultWindow,
    pane: FloatRect,
    x: f32,
    y: f32,
) -> Option<usize> {
    if !win.showing_translated || win.peeking_original || win.ocr_line_boxes.is_empty() {
        return None;
    }
    let img_vp = canvas_image_viewport_for_pane(win, pane);
    if !img_vp.contains_point(x, y) {
        return None;
    }
    let metrics = current_canvas_metrics_for_pane(win, pane);
    if !metrics.valid {
        return None;
    }
    let pad = 3.0 * OcrResultViewMath::safe_scale(win.dpi_scale);
    for (idx, lb) in win.ocr_line_boxes.iter().enumerate() {
        let r = image_rect_i_to_screen(&metrics, lb.rect);
        if x >= r.left - pad && x <= r.right + pad && y >= r.top - pad && y <= r.bottom + pad {
            return Some(idx);
        }
    }
    None
}

/// 命中画布字符边界 `(line_idx, char_boundary_0_to_len)`：
/// - 1:1 对齐 `main:OcrResultWindowWorkbench.cpp:544-578`：
///   空隙/越界拖拽时按 `dy * 4.0 + dx * 0.35` 吸附最近行绝不冻结，
///   行内按每个字符盒中点判定返回 `0..=len` 边界（彻底修复末字符永远选不到的问题！）。
pub fn hit_test_canvas_char(
    win: &OcrResultWindow,
    pane: FloatRect,
    x: f32,
    y: f32,
) -> Option<(usize, usize)> {
    if win.ocr_line_boxes.is_empty() || (win.showing_translated && !win.peeking_original) {
        return None;
    }
    let metrics = current_canvas_metrics_for_pane(win, pane);
    if !metrics.valid || metrics.effective_scale <= 0.001 {
        return None;
    }
    let img_x = (x - metrics.image_rect.left) / metrics.effective_scale;
    let img_y = (y - metrics.image_rect.top) / metrics.effective_scale;

    let best_line = hit_test_canvas_line(win, pane, x, y).or_else(|| {
        let mut best: Option<(usize, f32)> = None;
        for (i, lb) in win.ocr_line_boxes.iter().enumerate() {
            let b = lb.rect;
            if b.width() <= 0 || b.height() <= 0 {
                continue;
            }
            let cy = (b.top as f32) + (b.height() as f32) * 0.5;
            let dy = (img_y - cy).abs();
            let dx = if img_x < b.left as f32 {
                (b.left as f32) - img_x
            } else if img_x > b.right as f32 {
                img_x - (b.right as f32)
            } else {
                0.0
            };
            let score = dy * 4.0 + dx * 0.35;
            if best.is_none_or(|(_, bs)| score < bs) {
                best = Some((i, score));
            }
        }
        best.map(|(i, _)| i)
    })?;

    let lb = win.ocr_line_boxes.get(best_line)?;
    if lb.char_boxes.is_empty() {
        return Some((best_line, 0));
    }
    if img_x <= lb.char_boxes[0].left as f32 {
        return Some((best_line, 0));
    }
    for (ci, cb) in lb.char_boxes.iter().enumerate() {
        let mid_x = (cb.left as f32) + (cb.width().max(1) as f32) * 0.5;
        if img_x < mid_x {
            return Some((best_line, ci));
        }
    }
    Some((best_line, lb.char_boxes.len()))
}

/// 统一求解某一行在当前字符级选区（单行或跨行）中的半开字符区间 `[c0, c1)`。
pub fn canvas_char_selection_range_for_line(
    win: &OcrResultWindow,
    line_idx: usize,
    line_char_len: usize,
) -> Option<(usize, usize)> {
    if win.showing_translated && !win.peeking_original {
        return None;
    }
    let (anchor, caret) = (win.canvas_sel_anchor?, win.canvas_sel_caret?);
    if anchor == caret {
        return None;
    }
    let ((l0, c0), (l1, c1)) = if anchor <= caret {
        (anchor, caret)
    } else {
        (caret, anchor)
    };
    if line_idx < l0 || line_idx > l1 {
        return None;
    }
    let start = if line_idx == l0 {
        c0.min(line_char_len)
    } else {
        0
    };
    let end = if line_idx == l1 {
        c1.min(line_char_len)
    } else {
        line_char_len
    };
    if end > start {
        Some((start, end))
    } else {
        None
    }
}

/// 双击画布选中并立即复制词块（区分中文/西文/数字，1:1 对齐 `main:OcrResultWindowWorkbench.cpp:754-800`）。
pub fn select_and_copy_canvas_word_at(
    win: &mut OcrResultWindow,
    pane: FloatRect,
    x: f32,
    y: f32,
) -> Option<String> {
    let hit_line = hit_test_canvas_line(win, pane, x, y)?;
    let (_, pos_ci) = hit_test_canvas_char(win, pane, x, y)?;
    let text = win.ocr_line_boxes.get(hit_line)?.text.clone();
    let chars: Vec<char> = text.chars().collect();
    if chars.is_empty() {
        return None;
    }
    let mut pivot = if pos_ci >= chars.len() {
        chars.len() - 1
    } else {
        pos_ci
    };
    if super::workbench_pane::classify_word_char(chars[pivot]) == 0
        && pivot > 0
        && super::workbench_pane::classify_word_char(chars[pivot - 1]) != 0
    {
        pivot -= 1;
    }
    let cls = super::workbench_pane::classify_word_char(chars[pivot]);
    let (mut w_start, mut w_end) = if cls != 0 {
        let mut s = pivot;
        while s > 0 && super::workbench_pane::classify_word_char(chars[s - 1]) == cls {
            s -= 1;
        }
        let mut e = pivot + 1;
        while e < chars.len() && super::workbench_pane::classify_word_char(chars[e]) == cls {
            e += 1;
        }
        (s, e)
    } else {
        (0, chars.len())
    };
    if cls == 1 {
        while w_start < w_end && chars[w_start] == '.' {
            w_start += 1;
        }
        while w_end > w_start && chars[w_end - 1] == '.' {
            w_end -= 1;
        }
        if w_start >= w_end {
            w_start = pivot;
            w_end = pivot + 1;
        }
    }

    win.selected_canvas_lines.clear();
    win.canvas_sel_anchor = Some((hit_line, w_start));
    win.canvas_sel_caret = Some((hit_line, w_end));
    let word = selected_canvas_text(win);
    if !word.is_empty() {
        let ok = write_unicode_text_to_clipboard(&word);
        win.copied_succeeded = ok;
        win.copied_line_index = None;
        win.copied_selection_flag = false;
        win.copied_word_flag = true;
        if ok {
            win.copied_feedback_until_ms = now_epoch_ms().saturating_add(1500);
        }
        let i18n = OverlayI18n::global();
        win.set_transient_notice(
            if ok {
                i18n.tr("已复制词块", "Word copied")
            } else {
                i18n.tr("复制失败", "Copy failed")
            },
            1500,
        );
    }
    Some(word)
}

/// 拖拽框选画布内 OCR 行（支持单行逐字与跨行连续选择）。
pub fn select_canvas_lines_in_marquee(
    win: &mut OcrResultWindow,
    pane: FloatRect,
    x0: f32,
    y0: f32,
    x1: f32,
    y1: f32,
) {
    win.selected_canvas_lines.clear();
    win.canvas_sel_anchor = None;
    win.canvas_sel_caret = None;

    let metrics = current_canvas_metrics_for_pane(win, pane);
    if !metrics.valid {
        return;
    }

    let left = x0.min(x1);
    let right = x0.max(x1);
    let top = y0.min(y1);
    let bottom = y0.max(y1);

    let mut hit_lines = Vec::new();
    for (idx, lb) in win.ocr_line_boxes.iter().enumerate() {
        let r = image_rect_i_to_screen(&metrics, lb.rect);
        let overlaps = r.right >= left && r.left <= right && r.bottom >= top && r.top <= bottom;
        if overlaps {
            hit_lines.push(idx);
        }
    }

    if hit_lines.len() == 1 {
        let li = hit_lines[0];
        if let Some(lb) = win.ocr_line_boxes.get(li)
            && !lb.char_boxes.is_empty()
        {
            let mut min_c = usize::MAX;
            let mut max_c = 0usize;
            for (ci, cb) in lb.char_boxes.iter().enumerate() {
                let sr = image_rect_i_to_screen(&metrics, *cb);
                if sr.right >= left && sr.left <= right {
                    min_c = min_c.min(ci);
                    max_c = max_c.max(ci + 1);
                }
            }
            if min_c < max_c {
                win.canvas_sel_anchor = Some((li, min_c));
                win.canvas_sel_caret = Some((li, max_c));
            }
        }
    }
    win.selected_canvas_lines = hit_lines;
}

/// 返回左画布当前划选/高亮的纯文本（单/多行统一半开区间 `[start, end)`，1:1 对齐 `main:730-750`）。
pub fn selected_canvas_text(win: &OcrResultWindow) -> String {
    let line_text = |idx: usize| -> &str {
        if win.showing_translated && !win.peeking_original {
            if let Some(tr) = win.translate_state.translated_lines.get(idx)
                && !tr.trim().is_empty()
            {
                return tr.as_str();
            }
        }
        win.ocr_line_boxes
            .get(idx)
            .map(|b| b.text.as_str())
            .unwrap_or("")
    };

    if let (Some(anchor), Some(caret)) = (win.canvas_sel_anchor, win.canvas_sel_caret)
        && anchor != caret
        && !(win.showing_translated && !win.peeking_original)
    {
        let ((l0, c0), (l1, c1)) = if anchor <= caret {
            (anchor, caret)
        } else {
            (caret, anchor)
        };
        let max_line = win.ocr_line_boxes.len().saturating_sub(1);
        let s_line = l0.min(max_line);
        let e_line = l1.min(max_line);
        let mut parts = Vec::new();
        for li in s_line..=e_line {
            let txt = line_text(li);
            let len = txt.chars().count();
            let start = if li == s_line { c0.min(len) } else { 0 };
            let end = if li == e_line { c1.min(len) } else { len };
            if end > start {
                let seg: String = txt.chars().skip(start).take(end - start).collect();
                parts.push(seg);
            }
        }
        if !parts.is_empty() {
            return parts.join("\n");
        }
    }

    if win.selected_canvas_lines.is_empty() {
        return String::new();
    }
    let mut sorted = win.selected_canvas_lines.clone();
    sorted.sort_unstable();
    sorted.dedup();
    sorted
        .into_iter()
        .map(line_text)
        .filter(|s| !s.is_empty())
        .collect::<Vec<_>>()
        .join("\n")
}

/// 绘制左画布完整内容。
#[allow(clippy::too_many_arguments)]
pub fn draw_canvas_pane(
    gfx: &SharedGraphics,
    rt: &ID2D1RenderTarget,
    brush: &ID2D1SolidColorBrush,
    icons: &mut IconCache,
    pane: FloatRect,
    win: &mut OcrResultWindow,
    pal: &ThemePalette,
    s: f32,
) {
    win.cached_canvas_bar_items.clear();
    win.cached_inline_edit_rect = FloatRect::default();
    if !pane.is_valid() {
        return;
    }
    let i18n = OverlayI18n::global();
    let snap = OverlayThemeHub::global().snapshot();
    let pane_bg = pal.panel_hover_bg.with_alpha(if pal.is_dark { 0.86 } else { 0.92 });
    let rbox = rr(pane.left, pane.top, pane.right, pane.bottom, 10.0 * s);
    unsafe {
        brush.SetColor(&color_to_d2d(pane_bg));
        rt.FillRoundedRectangle(&rbox, brush);
        brush.SetColor(&color_to_d2d(pal.panel_border.with_alpha(0.68)));
        rt.DrawRoundedRectangle(&rbox, brush, 1.0 * s, None);
    }

    // 1. 顶部 30px 画布上下文工具条
    draw_canvas_context_bar(gfx, rt, brush, pane, win, pal, s);

    // 2. 扣除 30px 上下文条的有效图像视口
    let img_vp = canvas_image_viewport_for_pane(win, pane);
    let clip_rect = rect_f(
        img_vp.left + 1.0,
        img_vp.top + 1.0,
        img_vp.right - 1.0,
        img_vp.bottom - 1.0,
    );
    unsafe {
        rt.PushAxisAlignedClip(&clip_rect, D2D1_ANTIALIAS_MODE_PER_PRIMITIVE);
    }

    let metrics = current_canvas_metrics_for_pane(win, pane);
    if metrics.valid {
        let img_rc = RectF::new(
            metrics.image_rect.left,
            metrics.image_rect.top,
            metrics.image_rect.right,
            metrics.image_rect.bottom,
        );
        match win.inplace_style {
            OcrInPlaceStyle::Overlay => {
                if let Some(buf) = win.active_canvas_image_buf() {
                    draw_image_buf_high_quality_d2d(rt, buf, img_rc, 1.0);
                }
                draw_overlay_line_boxes(gfx, rt, brush, win, &metrics, pal, s);
                draw_qr_code_boxes(gfx, rt, brush, win, &metrics, img_vp, s);
                draw_inline_translated_editor(gfx, rt, brush, win, &metrics, img_vp, pal, s);
            }
            OcrInPlaceStyle::CleanLayout => {
                draw_clean_layout_canvas(gfx, rt, brush, win, &metrics, pal, s);
                draw_qr_code_boxes(gfx, rt, brush, win, &metrics, img_vp, s);
            }
        }
    } else {
        draw_themed_text_d2d(
            gfx,
            rt,
            &i18n.tr("未加载截图图像", "No image loaded"),
            RectF::new(
                img_vp.left + 16.0 * s,
                img_vp.top + 16.0 * s,
                img_vp.right - 16.0 * s,
                img_vp.bottom - 16.0 * s,
            ),
            pal.muted_text,
            (13.0 * s).max(MIN_ACCESSIBLE_FONT_PX),
            TextWeight::Medium,
            TextAlign::Center,
            TextParaAlign::Center,
        );
    }

    // 3. 普通框选矩形（非 ROI）
    if win.is_marquee_selecting && !win.roi_selecting {
        let mx0 = win.marquee_start.0.min(win.marquee_curr.0);
        let my0 = win.marquee_start.1.min(win.marquee_curr.1);
        let mx1 = win.marquee_start.0.max(win.marquee_curr.0);
        let my1 = win.marquee_start.1.max(win.marquee_curr.1);
        if (mx1 - mx0) > 2.0 && (my1 - my0) > 2.0 {
            let mr = rr(mx0, my0, mx1, my1, 3.0 * s);
            unsafe {
                brush.SetColor(&color_to_d2d(pal.accent.with_alpha(0.18)));
                rt.FillRoundedRectangle(&mr, brush);
                brush.SetColor(&color_to_d2d(pal.accent.with_alpha(0.90)));
                rt.DrawRoundedRectangle(&mr, brush, 1.4 * s, None);
            }
        }
    }

    // 4. ROI 局部重识视觉引导：顶部居中退出胶囊 + 虚线选区框 + 实时 `W x H` 像素角标
    if win.roi_selecting {
        draw_roi_guidance_overlay(gfx, rt, brush, win, pane, img_vp, pal, s);
    }

    // 5. 窥视原图状态徽标（严格相对 `img_vp.top + 10*s`，绝不被 clip 裁切！）
    if win.showing_translated && win.peeking_original {
        let peek_txt = i18n.tr("正在窥视原图 · 松开 Space 恢复译图", "Peeking Original · Release Space");
        let pw = (242.0 * s).min((img_vp.width() - 20.0 * s).max(120.0 * s));
        let ph = 24.0 * s;
        let px = img_vp.left + 10.0 * s;
        let py = img_vp.top + 10.0 * s;
        let prr = rr(px, py, px + pw, py + ph, ph * 0.5);
        unsafe {
            brush.SetColor(&color_to_d2d(pal.panel_bg.with_alpha(0.94)));
            rt.FillRoundedRectangle(&prr, brush);
            brush.SetColor(&color_to_d2d(pal.accent.with_alpha(0.85)));
            rt.DrawRoundedRectangle(&prr, brush, 1.0 * s, None);
        }
        let peek_opts = TextDrawOptions {
            wrap: false,
            ellipsis: true,
            allow_rtl: true,
            respect_text_scale: false,
            ..Default::default()
        };
        draw_themed_text_with_options_d2d(
            gfx,
            rt,
            &peek_txt,
            RectF::new(px + 8.0 * s, py, px + pw - 8.0 * s, py + ph),
            pal.primary_text,
            (11.8 * s).max(MIN_ACCESSIBLE_FONT_PX),
            TextWeight::Medium,
            TextAlign::Center,
            TextParaAlign::Center,
            &peek_opts,
        );
    }

    // 6. 底部悬浮微晶缩放条（四角矢量图标 + 等宽百分比 + 边界 0.36 灰显 + 修正高亮）
    let zbar = zoom_bar_layout_for_pane(win, pane);
    if zbar.visible {
        draw_zoom_bar(
            gfx,
            rt,
            brush,
            icons,
            &zbar,
            win,
            pal,
            s,
            snap.capabilities.transparency_enabled,
        );
    }

    // 7. 加载/翻译/AI识图/ROI重识 半透明遮罩 + 居中微晶旋转器胶囊
    if win.is_loading_state
        || win.translate_in_flight
        || win.vlm_in_flight
        || win.roi_in_flight
        || win.drop_in_flight
        || win.deep_ocr_rerunning
    {
        draw_canvas_loading_overlay(gfx, rt, brush, win, img_vp, pal, s);
    }

    unsafe {
        rt.PopAxisAlignedClip();
    }
}

#[allow(clippy::too_many_arguments)]
fn draw_roi_guidance_overlay(
    gfx: &SharedGraphics,
    rt: &ID2D1RenderTarget,
    brush: &ID2D1SolidColorBrush,
    win: &OcrResultWindow,
    pane: FloatRect,
    img_vp: FloatRect,
    pal: &ThemePalette,
    s: f32,
) {
    let i18n = OverlayI18n::global();
    let roi_hint = i18n.tr(
        "拖动框选局部区域重识 · Esc 退出",
        "Drag ROI to re-recognize (Esc to cancel)",
    );
    let hw = (264.0 * s).min((img_vp.width() - 16.0 * s).max(120.0 * s));
    let hh = 24.0 * s;
    let hx = (img_vp.left + img_vp.right - hw) * 0.5;
    let hy = img_vp.top + 8.0 * s;
    let hrr = rr(hx, hy, hx + hw, hy + hh, hh * 0.5);
    unsafe {
        brush.SetColor(&color_to_d2d(pal.panel_bg.with_alpha(0.94)));
        rt.FillRoundedRectangle(&hrr, brush);
        brush.SetColor(&color_to_d2d(pal.accent));
        rt.DrawRoundedRectangle(&hrr, brush, 1.0 * s, None);
    }
    let opts = TextDrawOptions {
        wrap: false,
        ellipsis: true,
        allow_rtl: true,
        respect_text_scale: false,
        ..Default::default()
    };
    draw_themed_text_with_options_d2d(
        gfx,
        rt,
        &roi_hint,
        RectF::new(hx + 8.0 * s, hy, hx + hw - 8.0 * s, hy + hh),
        pal.primary_text,
        (11.8 * s).max(MIN_ACCESSIBLE_FONT_PX),
        TextWeight::Medium,
        TextAlign::Center,
        TextParaAlign::Center,
        &opts,
    );

    if win.is_marquee_selecting {
        let mx0 = win.marquee_start.0.min(win.marquee_curr.0);
        let my0 = win.marquee_start.1.min(win.marquee_curr.1);
        let mx1 = win.marquee_start.0.max(win.marquee_curr.0);
        let my1 = win.marquee_start.1.max(win.marquee_curr.1);
        if (mx1 - mx0) > 2.0 && (my1 - my0) > 2.0 {
            let mr = rect_f(mx0, my0, mx1, my1);
            let dash = create_dashed_stroke(gfx);
            unsafe {
                brush.SetColor(&color_to_d2d(pal.accent.with_alpha(0.16)));
                rt.FillRectangle(&mr, brush);
                brush.SetColor(&color_to_d2d(pal.accent));
                rt.DrawRectangle(&mr, brush, 1.6 * s, dash.as_ref());
            }

            if let Some(img_roi) = screen_marquee_to_image_rect(win, pane, mx0, my0, mx1, my1) {
                let dim_txt = format!("{} x {}", img_roi.width, img_roi.height);
                let dw = 82.0 * s;
                let dh = 20.0 * s;
                let dx = mx0.clamp(
                    img_vp.left + 4.0 * s,
                    (img_vp.right - dw - 4.0 * s).max(img_vp.left + 4.0 * s),
                );
                let dy = if my0 - dh - 4.0 * s >= img_vp.top + 4.0 * s {
                    my0 - dh - 4.0 * s
                } else {
                    (my1 + 4.0 * s).min(img_vp.bottom - dh - 4.0 * s)
                };
                let drr = rr(dx, dy, dx + dw, dy + dh, 4.0 * s);
                unsafe {
                    brush.SetColor(&color_to_d2d(pal.panel_bg.with_alpha(0.95)));
                    rt.FillRoundedRectangle(&drr, brush);
                    brush.SetColor(&color_to_d2d(pal.accent));
                    rt.DrawRoundedRectangle(&drr, brush, 1.0 * s, None);
                }
                let dim_opts = TextDrawOptions {
                    font_family: Some(FONT_MONO_FAMILY),
                    wrap: false,
                    ellipsis: false,
                    allow_rtl: false,
                    respect_text_scale: false,
                    ..Default::default()
                };
                draw_themed_text_with_options_d2d(
                    gfx,
                    rt,
                    &dim_txt,
                    RectF::new(dx + 2.0 * s, dy, dx + dw - 2.0 * s, dy + dh),
                    pal.primary_text,
                    (11.8 * s).max(MIN_ACCESSIBLE_FONT_PX),
                    TextWeight::SemiBold,
                    TextAlign::Center,
                    TextParaAlign::Center,
                    &dim_opts,
                );
            }
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn draw_canvas_loading_overlay(
    gfx: &SharedGraphics,
    rt: &ID2D1RenderTarget,
    brush: &ID2D1SolidColorBrush,
    win: &OcrResultWindow,
    img_vp: FloatRect,
    pal: &ThemePalette,
    s: f32,
) {
    let i18n = OverlayI18n::global();
    unsafe {
        brush.SetColor(&color_to_d2d(ColorF::rgba(
            0.0,
            0.0,
            0.0,
            if pal.is_dark { 0.42 } else { 0.20 },
        )));
        rt.FillRectangle(
            &rect_f(img_vp.left, img_vp.top, img_vp.right, img_vp.bottom),
            brush,
        );
    }

    let pill_w = (218.0 * s).min((img_vp.width() - 24.0 * s).max(120.0 * s));
    let pill_h = 40.0 * s;
    let cx = (img_vp.left + img_vp.right) * 0.5;
    let cy = (img_vp.top + img_vp.bottom) * 0.5;
    let prc = FloatRect::new(
        cx - pill_w * 0.5,
        cy - pill_h * 0.5,
        cx + pill_w * 0.5,
        cy + pill_h * 0.5,
    );
    let prr = rr(prc.left, prc.top, prc.right, prc.bottom, pill_h * 0.5);
    unsafe {
        brush.SetColor(&color_to_d2d(pal.panel_bg.with_alpha(0.96)));
        rt.FillRoundedRectangle(&prr, brush);
        brush.SetColor(&color_to_d2d(pal.panel_border));
        rt.DrawRoundedRectangle(&prr, brush, 1.0 * s, None);
    }

    let spin_x = prc.left + 22.0 * s;
    let spin_r = 7.5 * s;
    unsafe {
        brush.SetColor(&color_to_d2d(pal.chip_bg));
        rt.DrawEllipse(
            &D2D1_ELLIPSE {
                point: pt(spin_x, cy),
                radiusX: spin_r,
                radiusY: spin_r,
            },
            brush,
            2.0 * s,
            None,
        );
        if let Ok(geo) = gfx.d2d_factory.CreatePathGeometry()
            && let Ok(sink) = geo.Open()
        {
            let a0 = win.loading_spin_angle;
            let a1 = a0 + 4.3;
            sink.BeginFigure(
                pt(spin_x + spin_r * a0.cos(), cy + spin_r * a0.sin()),
                D2D1_FIGURE_BEGIN_HOLLOW,
            );
            sink.AddArc(&D2D1_ARC_SEGMENT {
                point: pt(spin_x + spin_r * a1.cos(), cy + spin_r * a1.sin()),
                size: D2D_SIZE_F {
                    width: spin_r,
                    height: spin_r,
                },
                rotationAngle: 0.0,
                sweepDirection: D2D1_SWEEP_DIRECTION_CLOCKWISE,
                arcSize: D2D1_ARC_SIZE_LARGE,
            });
            sink.EndFigure(D2D1_FIGURE_END_OPEN);
            if sink.Close().is_ok() {
                brush.SetColor(&color_to_d2d(pal.accent));
                rt.DrawGeometry(&geo, brush, 2.0 * s, None);
            }
        }
    }

    let msg = if win.vlm_in_flight {
        i18n.tr("AI 识图中...", "AI recognizing...")
    } else if win.roi_in_flight {
        i18n.tr("正在局部重识...", "Recognizing ROI...")
    } else if win.deep_ocr_rerunning {
        i18n.tr("高精度重识中...", "Re-recognizing...")
    } else if win.drop_in_flight {
        i18n.tr("正在识别图片...", "Recognizing image...")
    } else if win.translate_in_flight {
        i18n.tr("正在原位翻译...", "Translating...")
    } else {
        i18n.tr("正在识别文字...", "Recognizing...")
    };
    let opts = TextDrawOptions {
        wrap: false,
        ellipsis: true,
        allow_rtl: true,
        respect_text_scale: false,
        ..Default::default()
    };
    draw_themed_text_with_options_d2d(
        gfx,
        rt,
        &msg,
        RectF::new(spin_x + 15.0 * s, prc.top, prc.right - 12.0 * s, prc.bottom),
        pal.primary_text,
        (12.2 * s).max(MIN_ACCESSIBLE_FONT_PX),
        TextWeight::Medium,
        TextAlign::Leading,
        TextParaAlign::Center,
        &opts,
    );
}

fn is_line_selected_in_workbench(win: &OcrResultWindow, ocr_line_idx: usize) -> bool {
    if win.showing_translated && !win.peeking_original {
        return false;
    }
    if win.hover_line_index == Some(ocr_line_idx) || win.hover_canvas_line == Some(ocr_line_idx) {
        return true;
    }
    if win.selected_canvas_lines.contains(&ocr_line_idx) {
        return true;
    }
    let line_id = ocr_line_idx as i32;
    if win.has_caret && win.text_caret.line >= 0 {
        let lines = win
            .document
            .ocr_lines_for_text_row(win.text_caret.line as usize);
        if lines.contains(&line_id) {
            return true;
        }
    }
    if win.selected_row_anchor >= 0 && win.selected_row_end >= 0 {
        let lo = win.selected_row_anchor.min(win.selected_row_end) as usize;
        let hi = win.selected_row_anchor.max(win.selected_row_end) as usize;
        for r in lo..=hi {
            if win.document.ocr_lines_for_text_row(r).contains(&line_id) {
                return true;
            }
        }
    }
    false
}

#[allow(clippy::too_many_arguments)]
fn draw_char_selection_boxes(
    rt: &ID2D1RenderTarget,
    brush: &ID2D1SolidColorBrush,
    lb: &OcrLineBox,
    metrics: &OcrCanvasImageMetrics,
    c_start: usize,
    c_end: usize,
    pal: &ThemePalette,
    s: f32,
) {
    if lb.char_boxes.is_empty() || c_end <= c_start {
        return;
    }
    let hi = c_end.min(lb.char_boxes.len());
    if hi <= c_start {
        return;
    }
    unsafe {
        brush.SetColor(&color_to_d2d(pal.accent.with_alpha(0.34)));
        for ci in c_start..hi {
            let cr = image_rect_i_to_screen(metrics, lb.char_boxes[ci]);
            rt.FillRoundedRectangle(
                &rr(cr.left, cr.top, cr.right, cr.bottom, 2.0 * s),
                brush,
            );
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn draw_overlay_line_boxes(
    gfx: &SharedGraphics,
    rt: &ID2D1RenderTarget,
    brush: &ID2D1SolidColorBrush,
    win: &OcrResultWindow,
    metrics: &OcrCanvasImageMetrics,
    pal: &ThemePalette,
    s: f32,
) {
    // 译图态：屏蔽原文 OCR 行框，仅在悬停可编辑译文块时绘虚线交互提示框
    if win.showing_translated && !win.peeking_original {
        if let Some(hov_idx) = win.hover_translated_block
            && win.editing_translated_block != Some(hov_idx)
            && let Some(lb) = win.ocr_line_boxes.get(hov_idx)
        {
            let sr = image_rect_i_to_screen(metrics, lb.rect);
            let rbox = rr(sr.left - 2.0 * s, sr.top - 2.0 * s, sr.right + 2.0 * s, sr.bottom + 2.0 * s, 4.0 * s);
            let dash = create_dashed_stroke(gfx);
            unsafe {
                brush.SetColor(&color_to_d2d(pal.accent.with_alpha(0.12)));
                rt.FillRoundedRectangle(&rbox, brush);
                brush.SetColor(&color_to_d2d(pal.accent.with_alpha(0.88)));
                rt.DrawRoundedRectangle(&rbox, brush, 1.4 * s, dash.as_ref());
            }
        }
        return;
    }

    for (idx, lb) in win.ocr_line_boxes.iter().enumerate() {
        let sr = image_rect_i_to_screen(metrics, lb.rect);
        let rbox = rr(sr.left, sr.top, sr.right, sr.bottom, 3.0 * s);
        let hovered = win.hover_canvas_line == Some(idx) || win.hover_line_index == Some(idx);
        let selected = is_line_selected_in_workbench(win, idx);
        let char_len = lb.char_boxes.len().max(lb.text.chars().count());

        if let Some((c_start, c_end)) = canvas_char_selection_range_for_line(win, idx, char_len) {
            draw_char_selection_boxes(rt, brush, lb, metrics, c_start, c_end, pal, s);
            unsafe {
                brush.SetColor(&color_to_d2d(pal.accent.with_alpha(0.65)));
                rt.DrawRoundedRectangle(&rbox, brush, 1.0 * s, None);
            }
        } else if selected {
            unsafe {
                brush.SetColor(&color_to_d2d(pal.accent.with_alpha(0.24)));
                rt.FillRoundedRectangle(&rbox, brush);
                brush.SetColor(&color_to_d2d(pal.accent.with_alpha(0.88)));
                rt.DrawRoundedRectangle(&rbox, brush, 1.5 * s, None);
            }
        } else if hovered {
            unsafe {
                brush.SetColor(&color_to_d2d(pal.accent.with_alpha(0.14)));
                rt.FillRoundedRectangle(&rbox, brush);
                brush.SetColor(&color_to_d2d(pal.accent.with_alpha(0.65)));
                rt.DrawRoundedRectangle(&rbox, brush, 1.1 * s, None);
            }
        } else {
            unsafe {
                brush.SetColor(&color_to_d2d(pal.accent.with_alpha(0.22)));
                rt.DrawRoundedRectangle(&rbox, brush, 0.8 * s, None);
            }
        }
    }
}

fn draw_clean_layout_canvas(
    gfx: &SharedGraphics,
    rt: &ID2D1RenderTarget,
    brush: &ID2D1SolidColorBrush,
    win: &OcrResultWindow,
    metrics: &OcrCanvasImageMetrics,
    pal: &ThemePalette,
    s: f32,
) {
    let paper_bg = if pal.is_dark {
        ColorF::from_hex(0x1E222A, 1.0)
    } else {
        ColorF::from_hex(0xFFFFFD, 1.0)
    };
    let paper_rc = rr(
        metrics.image_rect.left,
        metrics.image_rect.top,
        metrics.image_rect.right,
        metrics.image_rect.bottom,
        6.0 * s,
    );
    unsafe {
        brush.SetColor(&color_to_d2d(paper_bg));
        rt.FillRoundedRectangle(&paper_rc, brush);
        brush.SetColor(&color_to_d2d(pal.panel_border.with_alpha(0.75)));
        rt.DrawRoundedRectangle(&paper_rc, brush, 1.0 * s, None);
    }

    let text_color = if pal.is_dark {
        ColorF::from_hex(0xEBEEF5, 1.0)
    } else {
        ColorF::from_hex(0x181B22, 1.0)
    };

    let opts = TextDrawOptions {
        wrap: false,
        ellipsis: false,
        allow_rtl: true,
        respect_text_scale: false,
        ..Default::default()
    };

    for (idx, lb) in win.ocr_line_boxes.iter().enumerate() {
        let sr = image_rect_i_to_screen(metrics, lb.rect);
        let char_len = lb.char_boxes.len().max(lb.text.chars().count());
        let selected = is_line_selected_in_workbench(win, idx);

        // CleanLayout 完整支持单行与跨行精确字符级蓝色选区高亮
        if let Some((c_start, c_end)) = canvas_char_selection_range_for_line(win, idx, char_len) {
            draw_char_selection_boxes(rt, brush, lb, metrics, c_start, c_end, pal, s);
        } else if selected {
            let rbox = rr(
                sr.left - 2.0 * s,
                sr.top - 1.0 * s,
                sr.right + 2.0 * s,
                sr.bottom + 1.0 * s,
                3.0 * s,
            );
            unsafe {
                brush.SetColor(&color_to_d2d(pal.accent.with_alpha(0.22)));
                rt.FillRoundedRectangle(&rbox, brush);
                brush.SetColor(&color_to_d2d(pal.accent.with_alpha(0.75)));
                rt.DrawRoundedRectangle(&rbox, brush, 1.0 * s, None);
            }
        }

        let display_str = if win.showing_translated && !win.peeking_original {
            win.translate_state
                .translated_lines
                .get(idx)
                .filter(|t| !t.trim().is_empty())
                .map(String::as_str)
                .unwrap_or(lb.text.as_str())
        } else {
            lb.text.as_str()
        };
        let mut font_px = ((sr.height() * 0.72).max(MIN_ACCESSIBLE_FONT_PX)).min(48.0 * s);
        let box_w = sr.width().max(16.0);
        if !display_str.is_empty()
            && let Ok(fmt) = gfx.create_text_format_styled_raw(
                OverlayI18n::global().preferred_font_family(),
                OverlayI18n::global().dwrite_locale(),
                font_px,
                TextWeight::Medium,
                TextAlign::Leading,
                TextParaAlign::Center,
                OverlayI18n::global().is_rtl(),
                false,
                false,
            )
        {
            let wide: Vec<u16> = display_str.encode_utf16().collect();
            if let Ok(layout) = unsafe {
                gfx.dwrite_factory
                    .CreateTextLayout(&wide, &fmt, 4096.0, sr.height().max(24.0))
            } {
                let mut tm = Default::default();
                if unsafe { layout.GetMetrics(&mut tm) }.is_ok() && tm.width > box_w {
                    let shrink = (box_w / tm.width).clamp(0.62, 1.0);
                    font_px = (font_px * shrink).max(MIN_ACCESSIBLE_FONT_PX * 0.85);
                }
            }
        }
        draw_themed_text_with_options_d2d(
            gfx,
            rt,
            display_str,
            RectF::new(sr.left, sr.top, sr.right + 4.0 * s, sr.bottom + 2.0 * s),
            text_color,
            font_px,
            TextWeight::Medium,
            TextAlign::Leading,
            TextParaAlign::Center,
            &opts,
        );
    }
}

#[allow(clippy::too_many_arguments)]
fn draw_canvas_context_bar(
    gfx: &SharedGraphics,
    rt: &ID2D1RenderTarget,
    brush: &ID2D1SolidColorBrush,
    pane: FloatRect,
    win: &mut OcrResultWindow,
    pal: &ThemePalette,
    s: f32,
) {
    let i18n = OverlayI18n::global();
    let bar_h = CANVAS_BAR_HEIGHT_BASE * s;
    unsafe {
        brush.SetColor(&color_to_d2d(pal.panel_hover_bg.with_alpha(0.75)));
        rt.FillRectangle(
            &rect_f(pane.left + 1.0, pane.top + 1.0, pane.right - 1.0, pane.top + bar_h),
            brush,
        );
        brush.SetColor(&color_to_d2d(pal.divider.with_alpha(0.55)));
        rt.FillRectangle(
            &rect_f(
                pane.left + 8.0 * s,
                pane.top + bar_h,
                pane.right - 8.0 * s,
                pane.top + bar_h + 1.0,
            ),
            brush,
        );
    }

    let specs: Vec<(CanvasBarAction, String, bool, bool)> =
        if win.showing_translated && !win.peeking_original {
            vec![
                (
                    CanvasBarAction::CopyTranslatedImg,
                    i18n.tr("复制译图", "Copy Image"),
                    false,
                    win.active_canvas_image_buf().is_some(),
                ),
                (
                    CanvasBarAction::SaveTranslatedImg,
                    i18n.tr("保存译图", "Save Image"),
                    false,
                    win.active_canvas_image_buf().is_some(),
                ),
                (
                    CanvasBarAction::SpeakTts,
                    i18n.tr("朗读", "Speak"),
                    false,
                    !win.document.text_utf8().trim().is_empty()
                        || !win.translate_state.translated_lines.is_empty(),
                ),
            ]
        } else {
            vec![
                (
                    CanvasBarAction::RoiReOcr,
                    i18n.tr("局部重识", "ROI OCR"),
                    win.roi_selecting,
                    win.image.is_some() && !win.roi_in_flight,
                ),
                (
                    CanvasBarAction::VlmOcr,
                    i18n.tr("AI 识图", "AI Vision"),
                    win.vlm_in_flight,
                    win.image.is_some() && !win.vlm_in_flight,
                ),
                (
                    CanvasBarAction::SpeakTts,
                    i18n.tr("朗读", "Speak"),
                    false,
                    !win.document.text_utf8().trim().is_empty(),
                ),
                (
                    CanvasBarAction::LookupSearch,
                    i18n.tr("查词", "Lookup"),
                    false,
                    !win.document.text_utf8().trim().is_empty(),
                ),
            ]
        };

    let mut x = pane.left + 8.0 * s;
    let y0 = pane.top + 4.0 * s;
    let bh = (bar_h - 8.0 * s).max(20.0 * s);
    let opts = TextDrawOptions {
        wrap: false,
        ellipsis: true,
        allow_rtl: true,
        respect_text_scale: false,
        ..Default::default()
    };

    for (act, label, active, enabled) in specs {
        let cw = label.chars().fold(0.0f32, |acc, c| {
            acc + if c.is_ascii() { 6.6 * s } else { 11.4 * s }
        });
        let bw = (cw + 16.0 * s).max(46.0 * s);
        if x + bw > pane.right - 8.0 * s {
            break;
        }
        let r = FloatRect::new(x, y0, x + bw, y0 + bh);
        let hov = enabled && win.hover_canvas_bar == Some(act);
        let fill = if active {
            pal.accent_soft_bg
        } else if hov {
            pal.chip_hover_bg
        } else {
            pal.chip_bg
        };
        let border = if active {
            pal.accent_border
        } else {
            pal.chip_border
        };
        unsafe {
            brush.SetColor(&color_to_d2d(fill));
            rt.FillRoundedRectangle(&rr(r.left, r.top, r.right, r.bottom, 5.5 * s), brush);
            brush.SetColor(&color_to_d2d(border));
            rt.DrawRoundedRectangle(
                &rr(r.left, r.top, r.right, r.bottom, 5.5 * s),
                brush,
                0.85 * s,
                None,
            );
        }
        let fg = if !enabled {
            pal.muted_text.with_alpha(0.45)
        } else if active {
            pal.accent_text
        } else {
            pal.chip_text
        };
        draw_themed_text_with_options_d2d(
            gfx,
            rt,
            &label,
            RectF::new(r.left + 4.0 * s, r.top, r.right - 4.0 * s, r.bottom),
            fg,
            (11.8 * s).max(MIN_ACCESSIBLE_FONT_PX),
            TextWeight::Medium,
            TextAlign::Center,
            TextParaAlign::Center,
            &opts,
        );
        win.cached_canvas_bar_items.push(CanvasBarHitItem {
            action: act,
            rect: r,
            label,
            active,
            enabled,
        });
        x += bw + 5.0 * s;
    }

    // 1:1 对齐 main：译图常态提示放上下文条右侧（绝不叠在图像里被 clip 裁切）
    if win.showing_translated && !win.peeking_original && pane.right - x > 110.0 * s {
        let tip = if pane.right - x > 220.0 * s {
            i18n.tr("双击译文块改字 · Space 窥视原图", "Dbl-click edit · Space: Peek")
        } else {
            i18n.tr("双击改字 · Space 窥视", "Dbl-click · Space")
        };
        draw_themed_text_with_options_d2d(
            gfx,
            rt,
            &tip,
            RectF::new(x + 6.0 * s, y0, pane.right - 8.0 * s, y0 + bh),
            pal.muted_text,
            (11.8 * s).max(MIN_ACCESSIBLE_FONT_PX),
            TextWeight::Medium,
            TextAlign::Trailing,
            TextParaAlign::Center,
            &opts,
        );
    }
}

fn draw_qr_code_boxes(
    gfx: &SharedGraphics,
    rt: &ID2D1RenderTarget,
    brush: &ID2D1SolidColorBrush,
    win: &OcrResultWindow,
    metrics: &OcrCanvasImageMetrics,
    img_vp: FloatRect,
    s: f32,
) {
    if win.qr_codes.is_empty() || (win.showing_translated && !win.peeking_original) {
        return;
    }
    let qr_green = ColorF::from_hex(0x10B981, 1.0);
    for (idx, qr) in win.qr_codes.iter().enumerate() {
        let sr = image_rect_to_screen(
            metrics,
            qr.box_rect.x,
            qr.box_rect.y,
            qr.box_rect.width,
            qr.box_rect.height,
        );
        let hovered = win.hover_qr_index == Some(idx);
        let rbox = rr(sr.left, sr.top, sr.right, sr.bottom, 5.0 * s);
        unsafe {
            brush.SetColor(&color_to_d2d(
                qr_green.with_alpha(if hovered { 0.24 } else { 0.12 }),
            ));
            rt.FillRoundedRectangle(&rbox, brush);
            brush.SetColor(&color_to_d2d(qr_green.with_alpha(0.95)));
            rt.DrawRoundedRectangle(&rbox, brush, (if hovered { 2.4 } else { 1.8 }) * s, None);
        }
        // P0-4 修复："QR" 角标严格相对 `img_vp.top` 钳制，绝不被顶部 clip 裁切
        let tag_w = 42.0 * s;
        let tag_h = 16.0 * s;
        let tag_x = sr.left.clamp(
            img_vp.left + 4.0 * s,
            (img_vp.right - tag_w - 4.0 * s).max(img_vp.left + 4.0 * s),
        );
        let tag_y = (sr.top - tag_h - 2.0 * s).max(img_vp.top + 4.0 * s);
        let tag_r = RectF::from_xywh(tag_x, tag_y, tag_w, tag_h);
        unsafe {
            brush.SetColor(&color_to_d2d(qr_green));
            rt.FillRoundedRectangle(
                &rr(tag_r.left, tag_r.top, tag_r.right, tag_r.bottom, 4.0 * s),
                brush,
            );
        }
        draw_themed_text_d2d(
            gfx,
            rt,
            "QR",
            tag_r,
            ColorF::WHITE,
            (11.8 * s).max(MIN_ACCESSIBLE_FONT_PX),
            TextWeight::SemiBold,
            TextAlign::Center,
            TextParaAlign::Center,
        );
    }
}

#[allow(clippy::too_many_arguments)]
fn draw_inline_translated_editor(
    gfx: &SharedGraphics,
    rt: &ID2D1RenderTarget,
    brush: &ID2D1SolidColorBrush,
    win: &mut OcrResultWindow,
    metrics: &OcrCanvasImageMetrics,
    img_vp: FloatRect,
    pal: &ThemePalette,
    s: f32,
) {
    let Some(idx) = win.editing_translated_block else {
        return;
    };
    let Some(lb) = win.ocr_line_boxes.get(idx) else {
        return;
    };
    let sr = image_rect_i_to_screen(metrics, lb.rect);
    let min_w = 220.0 * s;
    let box_w = ((img_vp.width() - 16.0 * s).max(120.0 * s))
        .min((sr.width() + 24.0 * s).max(min_w));
    let input_h = 30.0 * s;
    let hint_h = 18.0 * s;
    let total_h = input_h + hint_h + 6.0 * s;

    // P0-8 出界钳制在 `img_vp` 内（1:1 对齐 `main:2458-2465`）
    let left = (sr.left - 4.0 * s).clamp(
        img_vp.left + 8.0 * s,
        (img_vp.right - 8.0 * s - box_w).max(img_vp.left + 8.0 * s),
    );
    let top = (sr.top - 4.0 * s).clamp(
        img_vp.top + 8.0 * s,
        (img_vp.bottom - 8.0 * s - total_h).max(img_vp.top + 8.0 * s),
    );
    let box_r = FloatRect::new(left, top, left + box_w, top + total_h);
    win.cached_inline_edit_rect = box_r;

    let edit_r = FloatRect::new(
        left + 6.0 * s,
        top + 4.0 * s,
        left + box_w - 6.0 * s,
        top + input_h,
    );
    unsafe {
        brush.SetColor(&color_to_d2d(pal.panel_bg.with_alpha(0.98)));
        rt.FillRoundedRectangle(&rr(box_r.left, box_r.top, box_r.right, box_r.bottom, 7.0 * s), brush);
        brush.SetColor(&color_to_d2d(pal.accent));
        rt.DrawRoundedRectangle(
            &rr(box_r.left, box_r.top, box_r.right, box_r.bottom, 7.0 * s),
            brush,
            1.6 * s,
            None,
        );
        brush.SetColor(&color_to_d2d(if win.inline_edit_select_all {
            pal.accent.with_alpha(0.28)
        } else {
            pal.chip_bg
        }));
        rt.FillRoundedRectangle(
            &rr(edit_r.left, edit_r.top, edit_r.right, edit_r.bottom, 4.5 * s),
            brush,
        );
    }

    let char_cnt = win.editing_translated_text.chars().count();
    let safe_caret = win.inline_edit_caret.min(char_cnt);
    let mut display = if win.ime_composing && !win.ime_comp_str.is_empty() {
        let b = super::workbench_pane::char_to_byte_idx(&win.editing_translated_text, safe_caret);
        format!(
            "{}[{}]{}",
            &win.editing_translated_text[..b],
            win.ime_comp_str,
            &win.editing_translated_text[b..]
        )
    } else {
        win.editing_translated_text.clone()
    };
    if !win.inline_edit_select_all {
        let caret_pos = if win.ime_composing && !win.ime_comp_str.is_empty() {
            safe_caret + win.ime_comp_cursor_chars + 1
        } else {
            safe_caret
        };
        let b = super::workbench_pane::char_to_byte_idx(&display, caret_pos);
        display.insert(b, '|');
    }

    let edit_opts = TextDrawOptions {
        wrap: false,
        ellipsis: false,
        allow_rtl: true,
        respect_text_scale: false,
        ..Default::default()
    };
    draw_themed_text_with_options_d2d(
        gfx,
        rt,
        &display,
        RectF::new(edit_r.left + 6.0 * s, edit_r.top, edit_r.right - 6.0 * s, edit_r.bottom),
        pal.primary_text,
        (12.4 * s).max(MIN_ACCESSIBLE_FONT_PX),
        TextWeight::Medium,
        TextAlign::Leading,
        TextParaAlign::Center,
        &edit_opts,
    );

    let i18n = OverlayI18n::global();
    let sub_tip = i18n.tr("Enter 保存并重绘 · Esc 取消", "Enter: Save · Esc: Cancel");
    let tip_opts = TextDrawOptions {
        wrap: false,
        ellipsis: true,
        allow_rtl: true,
        respect_text_scale: false,
        ..Default::default()
    };
    draw_themed_text_with_options_d2d(
        gfx,
        rt,
        &sub_tip,
        RectF::new(
            left + 8.0 * s,
            top + input_h + 2.0 * s,
            left + box_w - 8.0 * s,
            top + total_h - 2.0 * s,
        ),
        pal.muted_text,
        (11.8 * s).max(MIN_ACCESSIBLE_FONT_PX),
        TextWeight::Medium,
        TextAlign::Leading,
        TextParaAlign::Center,
        &tip_opts,
    );
}

#[allow(clippy::too_many_arguments)]
fn draw_zoom_bar(
    gfx: &SharedGraphics,
    rt: &ID2D1RenderTarget,
    brush: &ID2D1SolidColorBrush,
    _icons: &mut IconCache,
    zbar: &OcrCanvasZoomBarLayout,
    win: &OcrResultWindow,
    pal: &ThemePalette,
    s: f32,
    transparency_enabled: bool,
) {
    let b = zbar.bar_rect;
    let gp = GlassPanelStyle {
        is_dark: pal.is_dark,
        shadow_scale: s,
        fast_interactive_mode: false,
        overlay_style: FloatingOverlayStyle::Frosted,
        material: pal.material,
    };
    draw_glass_panel(
        rt,
        RectF::new(b.left, b.top, b.right, b.bottom),
        b.height() * 0.5,
        &gp,
        pal,
        None,
        transparency_enabled,
    );

    let clamped = OcrResultViewMath::clamp_zoom(win.zoom);
    let can_zoom_out = clamped > OcrResultViewMath::MIN_CANVAS_ZOOM + 0.005;
    let can_zoom_in = clamped < OcrResultViewMath::MAX_CANVAS_ZOOM - 0.005;
    let is_modified_view =
        (clamped - 1.0).abs() >= 0.005 || win.pan_x.abs() >= 0.5 || win.pan_y.abs() >= 0.5;
    let hover_fill = color_to_d2d(pal.accent.with_alpha(0.18));
    let btn_r = (zbar.zoom_out_rect.height() * 0.5).max(4.0);
    let half = 4.4 * s;
    let sw = 1.6 * s;

    // 1. [-] 缩小按钮（50% 边界 0.36 灰显禁用态）
    if win.hover_zoom_btn == OcrZoomBarButton::ZoomOut && can_zoom_out {
        let r = zbar.zoom_out_rect;
        unsafe {
            brush.SetColor(&hover_fill);
            rt.FillRoundedRectangle(&rr(r.left, r.top, r.right, r.bottom, btn_r), brush);
        }
    }
    {
        let fg = if win.hover_zoom_btn == OcrZoomBarButton::ZoomOut && can_zoom_out {
            pal.primary_text
        } else if !can_zoom_out {
            pal.muted_text.with_alpha(pal.muted_text.a * 0.36)
        } else {
            pal.muted_text
        };
        let cx = (zbar.zoom_out_rect.left + zbar.zoom_out_rect.right) * 0.5;
        let cy = (zbar.zoom_out_rect.top + zbar.zoom_out_rect.bottom) * 0.5;
        unsafe {
            brush.SetColor(&color_to_d2d(fg));
            rt.DrawLine(pt(cx - half, cy), pt(cx + half, cy), brush, sw, None);
        }
    }

    // 2. [100%] 等宽字体缩放百分比按钮（点击复位 1.0f + 归零平移）
    if win.hover_zoom_btn == OcrZoomBarButton::Reset {
        let r = zbar.reset_rect;
        unsafe {
            brush.SetColor(&hover_fill);
            rt.FillRoundedRectangle(&rr(r.left, r.top, r.right, r.bottom, 6.0 * s), brush);
        }
    }
    let pct_str = format!("{}%", OcrResultViewMath::zoom_percent(clamped));
    let pct_fg = if win.hover_zoom_btn == OcrZoomBarButton::Reset {
        pal.primary_text
    } else if is_modified_view && !pal.is_dark {
        pal.accent_text
    } else {
        pal.primary_text
    };
    let pct_opts = TextDrawOptions {
        font_family: Some(FONT_MONO_FAMILY),
        wrap: false,
        ellipsis: false,
        allow_rtl: false,
        respect_text_scale: false,
        ..Default::default()
    };
    draw_themed_text_with_options_d2d(
        gfx,
        rt,
        &pct_str,
        RectF::new(
            zbar.reset_rect.left,
            zbar.reset_rect.top,
            zbar.reset_rect.right,
            zbar.reset_rect.bottom,
        ),
        pct_fg,
        (12.0 * s).max(MIN_ACCESSIBLE_FONT_PX),
        TextWeight::SemiBold,
        TextAlign::Center,
        TextParaAlign::Center,
        &pct_opts,
    );

    // 3. [+] 放大按钮（500% 边界 0.36 灰显禁用态）
    if win.hover_zoom_btn == OcrZoomBarButton::ZoomIn && can_zoom_in {
        let r = zbar.zoom_in_rect;
        unsafe {
            brush.SetColor(&hover_fill);
            rt.FillRoundedRectangle(&rr(r.left, r.top, r.right, r.bottom, btn_r), brush);
        }
    }
    {
        let fg = if win.hover_zoom_btn == OcrZoomBarButton::ZoomIn && can_zoom_in {
            pal.primary_text
        } else if !can_zoom_in {
            pal.muted_text.with_alpha(pal.muted_text.a * 0.36)
        } else {
            pal.muted_text
        };
        let cx = (zbar.zoom_in_rect.left + zbar.zoom_in_rect.right) * 0.5;
        let cy = (zbar.zoom_in_rect.top + zbar.zoom_in_rect.bottom) * 0.5;
        unsafe {
            brush.SetColor(&color_to_d2d(fg));
            rt.DrawLine(pt(cx - half, cy), pt(cx + half, cy), brush, sw, None);
            rt.DrawLine(pt(cx, cy - half), pt(cx, cy + half), brush, sw, None);
        }
    }

    // 4. 分割线
    unsafe {
        let div: D2D1_COLOR_F = color_to_d2d(pal.divider.with_alpha(0.60));
        brush.SetColor(&div);
        rt.FillRectangle(
            &rect_f(
                zbar.divider_rect.left,
                zbar.divider_rect.top,
                zbar.divider_rect.right,
                zbar.divider_rect.bottom,
            ),
            brush,
        );
    }

    // 5. [适配] 四角矢量图标 + 中心方点（1:1 对齐 `main:ViewMath:972-1000`，仅在视图偏离默认态时高亮）
    if win.hover_zoom_btn == OcrZoomBarButton::Fit {
        let r = zbar.fit_rect;
        unsafe {
            brush.SetColor(&hover_fill);
            rt.FillRoundedRectangle(&rr(r.left, r.top, r.right, r.bottom, btn_r), brush);
        }
    }
    let fit_fg = if win.hover_zoom_btn == OcrZoomBarButton::Fit {
        pal.primary_text
    } else if is_modified_view {
        pal.accent_text
    } else {
        pal.muted_text
    };
    let cx = (zbar.fit_rect.left + zbar.fit_rect.right) * 0.5;
    let cy = (zbar.fit_rect.top + zbar.fit_rect.bottom) * 0.5;
    let hx = 5.0 * s;
    let hy = 4.2 * s;
    let arm = 2.8 * s;
    let fsw = 1.45 * s;
    let dot = 1.35 * s;
    unsafe {
        brush.SetColor(&color_to_d2d(fit_fg));
        // 左上角
        rt.DrawLine(pt(cx - hx, cy - hy + arm), pt(cx - hx, cy - hy), brush, fsw, None);
        rt.DrawLine(pt(cx - hx, cy - hy), pt(cx - hx + arm, cy - hy), brush, fsw, None);
        // 右上角
        rt.DrawLine(pt(cx + hx - arm, cy - hy), pt(cx + hx, cy - hy), brush, fsw, None);
        rt.DrawLine(pt(cx + hx, cy - hy), pt(cx + hx, cy - hy + arm), brush, fsw, None);
        // 左下角
        rt.DrawLine(pt(cx - hx, cy + hy - arm), pt(cx - hx, cy + hy), brush, fsw, None);
        rt.DrawLine(pt(cx - hx, cy + hy), pt(cx - hx + arm, cy + hy), brush, fsw, None);
        // 右下角
        rt.DrawLine(pt(cx + hx - arm, cy + hy), pt(cx + hx, cy + hy), brush, fsw, None);
        rt.DrawLine(pt(cx + hx, cy + hy), pt(cx + hx, cy + hy - arm), brush, fsw, None);
        // 中心定位小方点
        rt.FillRectangle(&rect_f(cx - dot, cy - dot, cx + dot, cy + dot), brush);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use t3k_ocr::types::{OcrImage, OcrPixelFormat};

    #[test]
    fn marquee_and_char_selection_cover_last_char_and_cross_lines() {
        let mut win = OcrResultWindow::default();
        win.view_mode = OcrViewMode::Split;
        win.window_rect = PixelRect::new(0, 0, 1040, 680);
        win.image = Some(OcrImage {
            width: 800,
            height: 600,
            format: OcrPixelFormat::Bgra8,
            data: vec![255; 800 * 600 * 4],
        });
        let lines = vec![
            OcrResult::new("HelloWorld", 0.99, PixelRect::new(40, 40, 200, 30)),
            OcrResult::new("SecondLine", 0.99, PixelRect::new(40, 120, 200, 30)),
        ];
        win.ocr_line_boxes = build_ocr_line_boxes(&lines);
        let pane = canvas_pane_rect(&win);
        let metrics = current_canvas_metrics_for_pane(&win, pane);
        let first_sr = image_rect_i_to_screen(&metrics, win.ocr_line_boxes[0].rect);

        // 命中行末右侧应返回 boundary == len (10)，确保末字符可被选中
        let end_hit = hit_test_canvas_char(&win, pane, first_sr.right + 12.0, (first_sr.top + first_sr.bottom) * 0.5)
            .expect("gap/edge snap must succeed");
        assert_eq!(end_hit, (0, 10));

        // 跨行统一半开区间 [start, end)
        win.canvas_sel_anchor = Some((0, 5));
        win.canvas_sel_caret = Some((1, 6));
        assert_eq!(selected_canvas_text(&win), "World\nSecond");
        assert_eq!(canvas_char_selection_range_for_line(&win, 0, 10), Some((5, 10)));
        assert_eq!(canvas_char_selection_range_for_line(&win, 1, 10), Some((0, 6)));

        // 行间空隙命中仍吸附最近行不冻结
        let gap_y = (first_sr.bottom + image_rect_i_to_screen(&metrics, win.ocr_line_boxes[1].rect).top) * 0.5;
        assert!(hit_test_canvas_char(&win, pane, first_sr.left + 20.0, gap_y).is_some());

        // 框选测试
        select_canvas_lines_in_marquee(
            &mut win,
            pane,
            first_sr.left + 1.0,
            first_sr.top + 2.0,
            first_sr.left + first_sr.width() * 0.45,
            first_sr.bottom - 2.0,
        );
        let single_sel = selected_canvas_text(&win);
        assert!(!single_sel.is_empty());
        assert!(single_sel.len() < "HelloWorld".len());

        let second_sr = image_rect_i_to_screen(&metrics, win.ocr_line_boxes[1].rect);
        select_canvas_lines_in_marquee(
            &mut win,
            pane,
            first_sr.left - 4.0,
            first_sr.top - 4.0,
            second_sr.right + 4.0,
            second_sr.bottom + 4.0,
        );
        assert_eq!(win.selected_canvas_lines, vec![0, 1]);
        assert_eq!(selected_canvas_text(&win), "HelloWorld\nSecondLine");
    }
}

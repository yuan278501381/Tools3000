//! OCR 结果工作台左侧原图画布视图：
//! - 50%~500% 光标中心缩放、防越界平移与底部微晶悬浮缩放条（纯矢量图标 + 等宽百分比）；
//! - 双原位渲染风格 (`Overlay` 原图叠加 vs `CleanLayout` 纯净版面还原)；
//! - `OcrLineBox` / `char_boxes` 悬停/点击双向高亮同步与拖拽框选文字；
//! - 原位译图展示与按住 `Space` 窥视原图。

use t3k_graphics::{
    ColorF, FloatingOverlayStyle, GlassPanelStyle, RectF, RectI, ThemePalette, draw_glass_panel,
};
use t3k_ocr::types::{FloatRect, OcrResult, PixelRect, build_proportional_char_boxes};
use t3k_ocr::ui::result_window::{
    OcrCanvasImageMetrics, OcrCanvasZoomBarLayout, OcrInPlaceStyle, OcrResultViewMath, OcrViewMode,
    OcrZoomBarButton,
};
use windows::Win32::Graphics::Direct2D::Common::D2D1_COLOR_F;
use windows::Win32::Graphics::Direct2D::{
    D2D1_ANTIALIAS_MODE_PER_PRIMITIVE, D2D1_ROUNDED_RECT, ID2D1RenderTarget,
    ID2D1SolidColorBrush,
};

use super::{
    CanvasBarAction, CanvasBarHitItem, FOOTER_HEIGHT_BASE, HEADER_HEIGHT_BASE, OcrResultWindow,
    SPLIT_GAP_BASE,
};

/// 画布上方 30px 上下文工具条基准高度（1:1 对齐 `main`）。
pub const CANVAS_BAR_HEIGHT_BASE: f32 = 30.0;
/// Split 视图左画布分栏比例（1:1 对齐 `main` 0.52 / 0.48）。
pub const SPLIT_LEFT_RATIO: f32 = 0.52;
use crate::capture::inplace_translate_flow::OcrLineBox;
use crate::capture::pin_window_native::draw_image_buf_high_quality_d2d;
use crate::native_win::{
    TextDrawOptions, color_to_d2d, draw_themed_text_d2d, draw_themed_text_with_options_d2d,
};
use crate::overlay_i18n::OverlayI18n;
use crate::render::d2d::{SharedGraphics, TextAlign, TextParaAlign, TextWeight, rect_f};
use crate::render::svg_path::{IconCache, LucideIcon};
use crate::theme_sync::{MIN_ACCESSIBLE_FONT_PX, OverlayThemeHub, to_graphics_material};

#[inline]
fn rr(l: f32, t: f32, r: f32, b: f32, radius: f32) -> D2D1_ROUNDED_RECT {
    D2D1_ROUNDED_RECT {
        rect: rect_f(l, t, r, b),
        radiusX: radius,
        radiusY: radius,
    }
}

#[inline]
fn pixel_to_rect_i(r: PixelRect) -> RectI {
    RectI::from_xywh(r.x, r.y, r.width.max(1), r.height.max(1))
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
    let left_w = (usable_w * SPLIT_LEFT_RATIO).max(160.0 * s);
    let right_w = (usable_w - left_w).max(160.0 * s);
    if OverlayI18n::global().is_rtl() {
        let left = pad + right_w + gap;
        FloatRect::new(left, top, (total_w - pad).max(left + 120.0 * s), bottom)
    } else {
        FloatRect::new(pad, top, pad + left_w, bottom)
    }
}

/// 当前窗口坐标下的左画布区域矩形。
pub fn canvas_pane_rect(win: &OcrResultWindow) -> FloatRect {
    canvas_pane_rect_for_size(
        win,
        win.window_rect.width.max(320) as f32,
        win.window_rect.height.max(240) as f32,
    )
}

/// 扣除顶部 30px 上下文工具条后的画布有效图像视口。
pub fn canvas_image_viewport_for_pane(win: &OcrResultWindow, pane: FloatRect) -> FloatRect {
    if !pane.is_valid() {
        return FloatRect::default();
    }
    let s = OcrResultViewMath::safe_scale(win.dpi_scale);
    let bar_h = CANVAS_BAR_HEIGHT_BASE * s;
    FloatRect::new(pane.left, (pane.top + bar_h).min(pane.bottom), pane.right, pane.bottom)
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
    let bottom_clearance = (OcrResultViewMath::ZOOM_BAR_HEIGHT_BASE + 14.0) * s;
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

/// 命中画布上的二维码/条码绿框热区索引。
pub fn hit_test_qr_code(win: &OcrResultWindow, pane: FloatRect, x: f32, y: f32) -> Option<usize> {
    if win.qr_codes.is_empty() || !pane.contains_point(x, y) {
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

/// 将画布屏幕拖框坐标转换为原图像素 `PixelRect`（供 ROI 局部重识裁切与 `apply_roi_re_recognize` 使用）。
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
    let ix0 = (((x0.min(x1) - metrics.image_rect.left) / sc).floor() as i32).clamp(0, img.width as i32);
    let iy0 = (((y0.min(y1) - metrics.image_rect.top) / sc).floor() as i32).clamp(0, img.height as i32);
    let ix1 = (((x0.max(x1) - metrics.image_rect.left) / sc).ceil() as i32).clamp(0, img.width as i32);
    let iy1 = (((y0.max(y1) - metrics.image_rect.top) / sc).ceil() as i32).clamp(0, img.height as i32);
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
    OcrResultViewMath::compute_canvas_zoom_bar_layout(pane, s, win.image.is_some())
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
pub fn image_rect_i_to_screen(
    metrics: &OcrCanvasImageMetrics,
    r: RectI,
) -> FloatRect {
    image_rect_to_screen(metrics, r.left, r.top, r.width(), r.height())
}

/// 命中画布上的 OCR 行索引。
pub fn hit_test_canvas_line(
    win: &OcrResultWindow,
    pane: FloatRect,
    x: f32,
    y: f32,
) -> Option<usize> {
    if !pane.contains_point(x, y) {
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

/// 命中画布上的单个字符 `(line_idx, char_idx)`。
pub fn hit_test_canvas_char(
    win: &OcrResultWindow,
    pane: FloatRect,
    x: f32,
    y: f32,
) -> Option<(usize, usize)> {
    let line_idx = hit_test_canvas_line(win, pane, x, y)?;
    let metrics = current_canvas_metrics_for_pane(win, pane);
    let lb = win.ocr_line_boxes.get(line_idx)?;
    if lb.char_boxes.is_empty() {
        return Some((line_idx, 0));
    }
    let mut best_idx = 0usize;
    let mut best_dist = f32::MAX;
    for (ci, cb) in lb.char_boxes.iter().enumerate() {
        let sr = image_rect_i_to_screen(&metrics, *cb);
        if sr.contains_point(x, y) {
            return Some((line_idx, ci));
        }
        let cx = (sr.left + sr.right) * 0.5;
        let d = (x - cx).abs();
        if d < best_dist {
            best_dist = d;
            best_idx = ci;
        }
    }
    Some((line_idx, best_idx))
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

/// 返回左画布当前划选/高亮的纯文本（供 `Copy All` / `Ctrl+C` 与右键复制优先消费）。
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

    if let (Some((la, ca)), Some((lc, cc))) = (win.canvas_sel_anchor, win.canvas_sel_caret)
        && !(win.showing_translated && !win.peeking_original)
    {
        if la == lc && ca != cc {
            let txt = line_text(la);
            let start = ca.min(cc);
            let end = ca.max(cc);
            let slice: String = txt.chars().skip(start).take(end.saturating_sub(start)).collect();
            if !slice.is_empty() {
                return slice;
            }
        } else if la != lc {
            let ((l0, c0), (l1, c1)) = if (la, ca) <= (lc, cc) {
                ((la, ca), (lc, cc))
            } else {
                ((lc, cc), (la, ca))
            };
            let mut parts = Vec::new();
            for li in l0..=l1.min(win.ocr_line_boxes.len().saturating_sub(1)) {
                let txt = line_text(li);
                let seg: String = if li == l0 {
                    txt.chars().skip(c0).collect()
                } else if li == l1 {
                    txt.chars().take(c1 + 1).collect()
                } else {
                    txt.to_string()
                };
                if !seg.is_empty() {
                    parts.push(seg);
                }
            }
            if !parts.is_empty() {
                return parts.join("\n");
            }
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

/// 绘制左画布完整内容（30px 上下文工具条、原图/版面、OCR 行框与二维码热区、内联译块编辑框、底部缩放条）。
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

    // 1:1 顶部 30px 画布上下文工具条（原文态：ROI/VLM/TTS/查词；译图态：复制译图/保存译图/TTS）
    draw_canvas_context_bar(gfx, rt, brush, pane, win, pal, s);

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
                draw_overlay_line_boxes(rt, brush, win, &metrics, pal, s);
                draw_qr_code_boxes(gfx, rt, brush, win, &metrics, s);
                draw_inline_translated_editor(gfx, rt, brush, win, &metrics, pal, s);
            }
            OcrInPlaceStyle::CleanLayout => {
                draw_clean_layout_canvas(gfx, rt, brush, win, &metrics, pal, s);
                draw_qr_code_boxes(gfx, rt, brush, win, &metrics, s);
            }
        }
    } else {
        draw_themed_text_d2d(
            gfx,
            rt,
            &i18n.tr("未加载截图图像", "No image loaded"),
            RectF::new(
                pane.left + 16.0 * s,
                pane.top + 16.0 * s,
                pane.right - 16.0 * s,
                pane.bottom - 16.0 * s,
            ),
            pal.muted_text,
            (13.0 * s).max(MIN_ACCESSIBLE_FONT_PX),
            TextWeight::Medium,
            TextAlign::Center,
            TextParaAlign::Center,
        );
    }

    // 框选矩形渲染
    if win.is_marquee_selecting {
        let mx0 = win.marquee_start.0.min(win.marquee_curr.0);
        let my0 = win.marquee_start.1.min(win.marquee_curr.1);
        let mx1 = win.marquee_start.0.max(win.marquee_curr.0);
        let my1 = win.marquee_start.1.max(win.marquee_curr.1);
        if (mx1 - mx0) > 2.0 && (my1 - my0) > 2.0 {
            let mr = rect_f(mx0, my0, mx1, my1);
            unsafe {
                brush.SetColor(&color_to_d2d(pal.accent.with_alpha(0.18)));
                rt.FillRectangle(&mr, brush);
                brush.SetColor(&color_to_d2d(pal.accent.with_alpha(0.90)));
                rt.DrawRectangle(&mr, brush, 1.5 * s, None);
            }
        }
    }

    // 右上角原位译图/窥视提示徽标
    if win.showing_translated || win.translate_in_flight {
        let badge_text = if win.translate_in_flight {
            i18n.tr("正在翻译...", "Translating...")
        } else if win.peeking_original {
            i18n.tr("按住 Space 窥视原图", "Peeking Original (Space)")
        } else {
            i18n.tr("原图对照 (Tab 切译图)", "Translated (Tab: Original)")
        };
        let bw = (176.0 * s).min((pane.width() - 24.0 * s).max(90.0 * s));
        let bh = 26.0 * s;
        let bx = pane.right - 10.0 * s - bw;
        let by = pane.top + 10.0 * s;
        let badge_rect = RectF::new(bx, by, bx + bw, by + bh);
        let gp = GlassPanelStyle {
            is_dark: pal.is_dark,
            shadow_scale: s,
            fast_interactive_mode: false,
            overlay_style: FloatingOverlayStyle::Frosted,
            material: to_graphics_material(snap.surface_material),
        };
        draw_glass_panel(
            rt,
            badge_rect,
            bh * 0.5,
            &gp,
            pal,
            None,
            snap.capabilities.transparency_enabled,
        );
        draw_themed_text_d2d(
            gfx,
            rt,
            &badge_text,
            RectF::new(bx + 8.0 * s, by, bx + bw - 8.0 * s, by + bh),
            pal.primary_text,
            (11.8 * s).max(MIN_ACCESSIBLE_FONT_PX),
            TextWeight::Medium,
            TextAlign::Center,
            TextParaAlign::Center,
        );
    }

    // 底部微晶悬浮缩放条（纯矢量 Lucide 图标 + 等宽百分比 + 全览）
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

    unsafe {
        rt.PopAxisAlignedClip();
    }
}

fn is_line_selected_in_workbench(win: &OcrResultWindow, ocr_line_idx: usize) -> bool {
    if win.hover_line_index == Some(ocr_line_idx) || win.hover_canvas_line == Some(ocr_line_idx) {
        return true;
    }
    if win.selected_canvas_lines.contains(&ocr_line_idx) {
        return true;
    }
    let line_id = ocr_line_idx as i32;
    if win.has_caret && win.text_caret.line >= 0 {
        let lines = win.document.ocr_lines_for_text_row(win.text_caret.line as usize);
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

fn draw_overlay_line_boxes(
    rt: &ID2D1RenderTarget,
    brush: &ID2D1SolidColorBrush,
    win: &OcrResultWindow,
    metrics: &OcrCanvasImageMetrics,
    pal: &ThemePalette,
    s: f32,
) {
    let single_char_sel = match (win.canvas_sel_anchor, win.canvas_sel_caret) {
        (Some((la, ca)), Some((lc, cc))) if la == lc && ca != cc => Some((la, ca.min(cc), ca.max(cc))),
        _ => None,
    };

    for (idx, lb) in win.ocr_line_boxes.iter().enumerate() {
        let sr = image_rect_i_to_screen(metrics, lb.rect);
        let rbox = rr(sr.left, sr.top, sr.right, sr.bottom, 3.0 * s);
        let hovered = win.hover_canvas_line == Some(idx) || win.hover_line_index == Some(idx);
        let selected = is_line_selected_in_workbench(win, idx);

        if let Some((sel_line, c_start, c_end)) = single_char_sel
            && sel_line == idx
            && !lb.char_boxes.is_empty()
        {
            unsafe {
                brush.SetColor(&color_to_d2d(pal.accent.with_alpha(0.32)));
                for ci in c_start..c_end.min(lb.char_boxes.len()) {
                    let cr = image_rect_i_to_screen(metrics, lb.char_boxes[ci]);
                    rt.FillRoundedRectangle(&rr(cr.left, cr.top, cr.right, cr.bottom, 2.0 * s), brush);
                }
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
        let selected = is_line_selected_in_workbench(win, idx);
        if selected {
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
        // P2 修复：CleanLayout 测量自然宽度防溢出邻列（按 box_w / tm.width 钳制至 [0.62, 1.0] 动态缩字）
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
            if let Ok(layout) =
                unsafe { gfx.dwrite_factory.CreateTextLayout(&wide, &fmt, 4096.0, sr.height().max(24.0)) }
            {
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
                (CanvasBarAction::SpeakTts, i18n.tr("朗读", "Speak"), false, true),
            ]
        } else {
            vec![
                (
                    CanvasBarAction::RoiReOcr,
                    i18n.tr("局部重识", "ROI OCR"),
                    win.roi_selecting,
                    win.image.is_some(),
                ),
                (
                    CanvasBarAction::VlmOcr,
                    i18n.tr("AI 识图", "AI Vision"),
                    win.loading_busy,
                    win.image.is_some(),
                ),
                (CanvasBarAction::SpeakTts, i18n.tr("朗读", "Speak"), false, true),
                (CanvasBarAction::LookupSearch, i18n.tr("查词", "Lookup"), false, true),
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
        let cw = label
            .chars()
            .fold(0.0f32, |acc, c| acc + if c.is_ascii() { 6.6 * s } else { 11.4 * s });
        let bw = (cw + 16.0 * s).max(46.0 * s);
        if x + bw > pane.right - 8.0 * s {
            break;
        }
        let r = FloatRect::new(x, y0, x + bw, y0 + bh);
        let hov = win.hover_canvas_bar == Some(act);
        let fill = if active {
            pal.accent_soft_bg
        } else if hov && enabled {
            pal.chip_hover_bg
        } else {
            pal.chip_bg
        };
        let border = if active { pal.accent_border } else { pal.chip_border };
        unsafe {
            brush.SetColor(&color_to_d2d(fill));
            rt.FillRoundedRectangle(&rr(r.left, r.top, r.right, r.bottom, 5.5 * s), brush);
            brush.SetColor(&color_to_d2d(border));
            rt.DrawRoundedRectangle(&rr(r.left, r.top, r.right, r.bottom, 5.5 * s), brush, 0.85 * s, None);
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

    if win.showing_translated && !win.peeking_original && pane.right - x > 110.0 * s {
        let tip = i18n.tr("双击译文块可改字", "Double-click to edit");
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
    s: f32,
) {
    if win.qr_codes.is_empty() {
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
            brush.SetColor(&color_to_d2d(qr_green.with_alpha(if hovered { 0.24 } else { 0.12 })));
            rt.FillRoundedRectangle(&rbox, brush);
            brush.SetColor(&color_to_d2d(qr_green.with_alpha(0.95)));
            rt.DrawRoundedRectangle(&rbox, brush, (if hovered { 2.4 } else { 1.8 }) * s, None);
        }
        let tag_r = RectF::from_xywh(sr.left, (sr.top - 18.0 * s).max(2.0), 42.0 * s, 16.0 * s);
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

fn draw_inline_translated_editor(
    gfx: &SharedGraphics,
    rt: &ID2D1RenderTarget,
    brush: &ID2D1SolidColorBrush,
    win: &OcrResultWindow,
    metrics: &OcrCanvasImageMetrics,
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
    let pad = 4.0 * s;
    let box_r = FloatRect::new(
        sr.left - pad,
        sr.top - pad,
        (sr.right + pad).max(sr.left + 120.0 * s),
        (sr.bottom + pad).max(sr.top + 28.0 * s),
    );
    unsafe {
        brush.SetColor(&color_to_d2d(pal.panel_bg.with_alpha(0.96)));
        rt.FillRoundedRectangle(&rr(box_r.left, box_r.top, box_r.right, box_r.bottom, 6.0 * s), brush);
        brush.SetColor(&color_to_d2d(pal.accent));
        rt.DrawRoundedRectangle(
            &rr(box_r.left, box_r.top, box_r.right, box_r.bottom, 6.0 * s),
            brush,
            1.8 * s,
            None,
        );
    }
    let display = format!("{}|", win.editing_translated_text);
    draw_themed_text_d2d(
        gfx,
        rt,
        &display,
        RectF::new(box_r.left + 6.0 * s, box_r.top, box_r.right - 6.0 * s, box_r.bottom),
        pal.primary_text,
        (12.6 * s).max(MIN_ACCESSIBLE_FONT_PX),
        TextWeight::Medium,
        TextAlign::Leading,
        TextParaAlign::Center,
    );
}

#[allow(clippy::too_many_arguments)]
fn draw_zoom_bar(
    gfx: &SharedGraphics,
    rt: &ID2D1RenderTarget,
    brush: &ID2D1SolidColorBrush,
    icons: &mut IconCache,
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

    let hover_fill = color_to_d2d(pal.accent.with_alpha(0.18));
    let icon_size = 13.5 * s;
    let stroke_w = 1.6 * s;

    // 缩小矢量 `-`
    if win.hover_zoom_btn == OcrZoomBarButton::ZoomOut {
        let r = zbar.zoom_out_rect;
        unsafe {
            brush.SetColor(&hover_fill);
            rt.FillRoundedRectangle(
                &rr(r.left, r.top, r.right, r.bottom, (r.height() * 0.45).max(4.0)),
                brush,
            );
        }
    }
    icons.draw_icon(
        gfx,
        rt,
        brush,
        LucideIcon::Minus,
        (zbar.zoom_out_rect.left + zbar.zoom_out_rect.right - icon_size) * 0.5,
        (zbar.zoom_out_rect.top + zbar.zoom_out_rect.bottom - icon_size) * 0.5,
        icon_size,
        color_to_d2d(pal.primary_text),
        stroke_w,
        false,
    );

    // 百分比复位按钮
    if win.hover_zoom_btn == OcrZoomBarButton::Reset {
        let r = zbar.reset_rect;
        unsafe {
            brush.SetColor(&hover_fill);
            rt.FillRoundedRectangle(&rr(r.left, r.top, r.right, r.bottom, 6.0 * s), brush);
        }
    }
    let pct_str = format!("{}%", OcrResultViewMath::zoom_percent(win.zoom));
    let pct_opts = TextDrawOptions {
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
        pal.primary_text,
        (12.0 * s).max(MIN_ACCESSIBLE_FONT_PX),
        TextWeight::SemiBold,
        TextAlign::Center,
        TextParaAlign::Center,
        &pct_opts,
    );

    // 放大矢量 `+`
    if win.hover_zoom_btn == OcrZoomBarButton::ZoomIn {
        let r = zbar.zoom_in_rect;
        unsafe {
            brush.SetColor(&hover_fill);
            rt.FillRoundedRectangle(
                &rr(r.left, r.top, r.right, r.bottom, (r.height() * 0.45).max(4.0)),
                brush,
            );
        }
    }
    icons.draw_icon(
        gfx,
        rt,
        brush,
        LucideIcon::Plus,
        (zbar.zoom_in_rect.left + zbar.zoom_in_rect.right - icon_size) * 0.5,
        (zbar.zoom_in_rect.top + zbar.zoom_in_rect.bottom - icon_size) * 0.5,
        icon_size,
        color_to_d2d(pal.primary_text),
        stroke_w,
        false,
    );

    // 分割线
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

    // 全览 Fit 按钮
    if win.hover_zoom_btn == OcrZoomBarButton::Fit {
        let r = zbar.fit_rect;
        unsafe {
            brush.SetColor(&hover_fill);
            rt.FillRoundedRectangle(
                &rr(r.left, r.top, r.right, r.bottom, (r.height() * 0.45).max(4.0)),
                brush,
            );
        }
    }
    let fit_text = OverlayI18n::global().tr("全览", "Fit");
    draw_themed_text_d2d(
        gfx,
        rt,
        &fit_text,
        RectF::new(
            zbar.fit_rect.left,
            zbar.fit_rect.top,
            zbar.fit_rect.right,
            zbar.fit_rect.bottom,
        ),
        if (win.zoom - 1.0).abs() < 0.01 && win.pan_x.abs() < 0.5 && win.pan_y.abs() < 0.5 {
            pal.accent_text
        } else {
            pal.secondary_text
        },
        (11.8 * s).max(MIN_ACCESSIBLE_FONT_PX),
        TextWeight::Medium,
        TextAlign::Center,
        TextParaAlign::Center,
    );
}

#[cfg(test)]
mod tests {
    use super::*;
    use t3k_ocr::types::{OcrImage, OcrPixelFormat};

    #[test]
    fn marquee_selects_single_line_char_range_and_multi_line() {
        let mut win = OcrResultWindow::default();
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

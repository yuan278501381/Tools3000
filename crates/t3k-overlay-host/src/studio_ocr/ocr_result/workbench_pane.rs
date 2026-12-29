//! OCR 结果工作台右侧富文本编辑、悬浮查找替换、表格重建预览与逐块复制面板：
//! - 30px 行号槽 + 双向行级溯源高亮 + 悬停逐块复制 (`Copy Block`) 微按钮；
//! - 实时文本编辑 (`WM_CHAR`, `WM_IME_*`, Backspace/Delete, Enter, Ctrl+C/A/V/Z/Y)、双击选词/三击选行、多行选区与滚动条；
//! - 悬浮查找与正则替换栏 (`Ctrl+F` / `Ctrl+H` / `F3` / `Shift+F3`)，实时匹配计数与高亮；
//! - 译文对齐对照与 `OcrTableGrid` 表格二维预览（TSV / Markdown / UTF-8 BOM CSV 导出）。

use t3k_graphics::{
    ColorF, FloatingOverlayStyle, GlassPanelStyle, RectF, ThemePalette, draw_glass_panel,
};
use t3k_ocr::policy::table::OcrTableGrid;
use t3k_ocr::types::FloatRect;
use t3k_ocr::ui::result_window::{OcrResultViewMath, OcrViewMode};
use t3k_ocr::ui::workbench_doc::DocumentTextPos;
use windows::Win32::Graphics::Direct2D::{
    D2D1_ANTIALIAS_MODE_PER_PRIMITIVE, D2D1_DRAW_TEXT_OPTIONS_CLIP, D2D1_ROUNDED_RECT,
    ID2D1RenderTarget, ID2D1SolidColorBrush,
};
use windows::Win32::Graphics::DirectWrite::{
    DWRITE_HIT_TEST_METRICS, IDWriteTextFormat, IDWriteTextLayout,
};
use windows::Win32::System::DataExchange::{CloseClipboard, GetClipboardData, OpenClipboard};
use windows::Win32::System::Memory::{GlobalLock, GlobalUnlock};
use windows::Win32::UI::Input::KeyboardAndMouse::GetDoubleClickTime;
use windows::Win32::UI::WindowsAndMessaging::GetMessageTime;
use windows_numerics::Vector2;

use super::{
    FOOTER_HEIGHT_BASE, FindMatchSpan, HEADER_HEIGHT_BASE, OcrResultWindow, SPLIT_GAP_BASE,
    SubBarAction, SubHitItem,
};
use crate::native_win::{
    TextDrawOptions, color_to_d2d, draw_themed_text_d2d, draw_themed_text_with_options_d2d,
    now_epoch_ms, with_overlay_gfx,
};
use crate::overlay_i18n::OverlayI18n;
use crate::render::d2d::{SharedGraphics, TextAlign, TextParaAlign, TextWeight, rect_f};
use crate::render::svg_path::{IconCache, LucideIcon};
use crate::theme_sync::{MIN_ACCESSIBLE_FONT_PX, OverlayThemeHub, to_graphics_material};

pub const GUTTER_WIDTH_BASE: f32 = 32.0;
pub const SUB_BAR_HEIGHT_BASE: f32 = 36.0;
pub const FIND_BAR_HEIGHT_BASE: f32 = 36.0;
pub const ROW_HEIGHT_BASE: f32 = 26.0;
pub const PARAGRAPH_GAP_BASE: f32 = 10.0;
const CF_UNICODETEXT_FMT: u32 = 13;

#[inline]
fn rr(l: f32, t: f32, r: f32, b: f32, radius: f32) -> D2D1_ROUNDED_RECT {
    D2D1_ROUNDED_RECT {
        rect: rect_f(l, t, r, b),
        radiusX: radius,
        radiusY: radius,
    }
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
    let left_w = (usable_w * super::canvas_view::SPLIT_LEFT_RATIO).max(160.0 * s);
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

/// 计算正文视口区域（扣除子工具栏、可选查找栏、30px 行号槽与右侧滚动条）。
pub fn text_content_viewport_rect(win: &OcrResultWindow, pane: FloatRect) -> FloatRect {
    if !pane.is_valid() {
        return FloatRect::default();
    }
    let s = OcrResultViewMath::safe_scale(win.dpi_scale);
    let sub_h = SUB_BAR_HEIGHT_BASE * s;
    let find_h = if win.show_find_bar {
        (FIND_BAR_HEIGHT_BASE + 6.0) * s
    } else {
        0.0
    };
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

/// 计算全行号槽矩形（用于点击/拖拽选整行）。
pub fn gutter_rect_for_pane(win: &OcrResultWindow, pane: FloatRect) -> FloatRect {
    if !pane.is_valid() || (win.table_preview_mode && win.document.has_table()) {
        return FloatRect::default();
    }
    let s = OcrResultViewMath::safe_scale(win.dpi_scale);
    let sub_h = SUB_BAR_HEIGHT_BASE * s;
    let find_h = if win.show_find_bar {
        (FIND_BAR_HEIGHT_BASE + 6.0) * s
    } else {
        0.0
    };
    let top = pane.top + sub_h + find_h + 6.0 * s;
    let bottom = (pane.bottom - 8.0 * s).max(top + 24.0 * s);
    FloatRect::new(pane.left, top, pane.left + GUTTER_WIDTH_BASE * s, bottom)
}

#[inline]
pub fn char_to_byte_idx(s: &str, char_idx: usize) -> usize {
    s.char_indices()
        .nth(char_idx)
        .map(|(b, _)| b)
        .unwrap_or(s.len())
}

#[inline]
pub fn byte_to_char_idx(s: &str, byte_idx: usize) -> usize {
    let clamped = byte_idx.min(s.len());
    let safe_b = if s.is_char_boundary(clamped) {
        clamped
    } else {
        s.char_indices()
            .take_while(|&(b, _)| b <= clamped)
            .last()
            .map(|(b, _)| b)
            .unwrap_or(0)
    };
    s[..safe_b].chars().count()
}

/// 将原串按 Unicode `char::to_lowercase()` 逐字符折叠并记录折叠字节到原串 UTF-8 字节的精确映射。
/// 返回原串 `haystack` 中所有大小写不敏感字面匹配的合法 UTF-8 字节区间 `(orig_start, orig_end)`。
pub fn find_literal_matches_in_str(haystack: &str, needle: &str) -> Vec<(usize, usize)> {
    let needle = needle.trim();
    if haystack.is_empty() || needle.is_empty() {
        return Vec::new();
    }
    let needle_folded = needle.to_lowercase();
    if needle_folded.is_empty() {
        return Vec::new();
    }

    let mut folded = String::with_capacity(haystack.len());
    let mut char_folded_offsets: Vec<(usize, usize)> = Vec::with_capacity(haystack.chars().count() + 1);
    for (orig_b, ch) in haystack.char_indices() {
        char_folded_offsets.push((folded.len(), orig_b));
        for lc in ch.to_lowercase() {
            folded.push(lc);
        }
    }
    char_folded_offsets.push((folded.len(), haystack.len()));

    let mut spans = Vec::new();
    let mut off = 0usize;
    while off < folded.len() {
        let Some(rel) = folded[off..].find(&needle_folded) else {
            break;
        };
        let f_start = off + rel;
        let f_end = f_start + needle_folded.len();
        if let (Ok(i0), Ok(i1)) = (
            char_folded_offsets.binary_search_by_key(&f_start, |&(fb, _)| fb),
            char_folded_offsets.binary_search_by_key(&f_end, |&(fb, _)| fb),
        ) && i0 < i1
        {
            let orig_start = char_folded_offsets[i0].1;
            let orig_end = char_folded_offsets[i1].1;
            if orig_start < orig_end {
                spans.push((orig_start, orig_end));
            }
            off = f_end;
        } else {
            // 若折叠边界落在单字符内部（如搜索 ASCII "i" 命中 'İ' 的前半折叠序列 "i\u{0307}"），跳至下一原始字符边界继续扫描
            let next_fb = char_folded_offsets
                .iter()
                .find(|&&(fb, _)| fb > f_start)
                .map(|&(fb, _)| fb)
                .unwrap_or(folded.len());
            off = next_fb.max(f_start + 1);
            while off < folded.len() && !folded.is_char_boundary(off) {
                off += 1;
            }
        }
    }
    spans
}

/// 统计工作台文档中所有匹配字面量 `needle` 的总命中次数（与高亮引擎 `recompute_find_matches` 100% 同源）。
pub fn count_literal_matches_in_doc(
    doc: &t3k_ocr::ui::workbench_doc::OcrWorkbenchDocument,
    needle: &str,
) -> usize {
    doc.rows()
        .iter()
        .map(|row| find_literal_matches_in_str(&row.text, needle).len())
        .sum()
}

/// 重新扫描当前文档中的查找匹配项（支持 `[.*]` 正则模式与非法正则自动回退 Unicode 安全字面量）。
pub fn recompute_find_matches(win: &mut OcrResultWindow) {
    win.find_matches.clear();
    let q = win.search_query.trim();
    if q.is_empty() {
        win.find_active_idx = 0;
        return;
    }

    if win.regex_mode
        && let Ok(found) = super::extras::find_regex_matches_in_rows(win, q)
    {
        win.find_matches = found;
    } else {
        for (row_idx, row) in win.document.rows().iter().enumerate() {
            for (byte_start, byte_end) in find_literal_matches_in_str(&row.text, q) {
                win.find_matches.push(FindMatchSpan {
                    row_idx,
                    byte_start,
                    byte_end,
                });
            }
        }
    }

    if win.find_matches.is_empty() || win.find_active_idx >= win.find_matches.len() {
        win.find_active_idx = 0;
    }
}

/// 跳转到上一个/下一个匹配项并高亮选中且滚动至视口可见。
pub fn jump_find_match(win: &mut OcrResultWindow, forward: bool) {
    if win.find_matches.is_empty() {
        recompute_find_matches(win);
    }
    if win.find_matches.is_empty() {
        let i18n = OverlayI18n::global();
        win.set_transient_notice(i18n.tr("未找到匹配项", "No match found"), 1600);
        return;
    }
    let len = win.find_matches.len();
    win.find_active_idx = if forward {
        (win.find_active_idx + 1) % len
    } else if win.find_active_idx == 0 {
        len - 1
    } else {
        win.find_active_idx - 1
    };
    select_active_find_match(win);
}

fn select_active_find_match(win: &mut OcrResultWindow) {
    let Some(m) = win.find_matches.get(win.find_active_idx).copied() else {
        return;
    };
    let Some(row) = win.document.rows().get(m.row_idx) else {
        return;
    };
    let c0 = byte_to_char_idx(&row.text, m.byte_start);
    let c1 = byte_to_char_idx(&row.text, m.byte_end);
    win.text_anchor = DocumentTextPos::new(m.row_idx as i32, c0);
    win.text_caret = DocumentTextPos::new(m.row_idx as i32, c1);
    win.has_caret = true;
    win.selected_row_anchor = -1;
    win.selected_row_end = -1;
    scroll_caret_into_view(win);
}

/// 替换当前高亮匹配项。
pub fn replace_current_match(win: &mut OcrResultWindow) -> bool {
    if win.search_query.is_empty() {
        return false;
    }
    if win.find_matches.is_empty() {
        recompute_find_matches(win);
    }
    let Some(m) = win.find_matches.get(win.find_active_idx).copied() else {
        return false;
    };
    let Some(row) = win.document.rows().get(m.row_idx) else {
        return false;
    };
    let c0 = byte_to_char_idx(&row.text, m.byte_start);
    let c1 = byte_to_char_idx(&row.text, m.byte_end);
    let rep = win.replace_pattern.clone();
    let out = win.document.insert_text(
        DocumentTextPos::new(m.row_idx as i32, c0),
        DocumentTextPos::new(m.row_idx as i32, c1),
        &rep,
    );
    if out.changed {
        win.text_anchor = out.new_anchor;
        win.text_caret = out.new_caret;
        win.has_caret = true;
        recompute_find_matches(win);
        if !win.find_matches.is_empty() {
            select_active_find_match(win);
        }
    }
    out.changed
}

/// 替换全部匹配项。
pub fn replace_all_matches(win: &mut OcrResultWindow) -> usize {
    if win.search_query.is_empty() {
        return 0;
    }
    let q = win.search_query.clone();
    let rep = win.replace_pattern.clone();
    win.apply_search_replace(&q, &rep)
}

/// 返回右工作台当前选区（字符级选区或整行选区）文本。
pub fn selected_text_or_rows_utf8(win: &OcrResultWindow) -> String {
    let rows = win.document.rows();
    if rows.is_empty() {
        return String::new();
    }
    if win.selected_row_anchor >= 0 && win.selected_row_end >= 0 {
        let lo = (win.selected_row_anchor.min(win.selected_row_end) as usize).min(rows.len() - 1);
        let hi = (win.selected_row_anchor.max(win.selected_row_end) as usize).min(rows.len() - 1);
        return rows[lo..=hi]
            .iter()
            .map(|r| r.text.as_str())
            .collect::<Vec<_>>()
            .join("\n");
    }
    if !win.has_caret || win.text_anchor == win.text_caret {
        return String::new();
    }
    let (start, end) = if win.text_anchor <= win.text_caret {
        (win.text_anchor, win.text_caret)
    } else {
        (win.text_caret, win.text_anchor)
    };
    if !start.is_valid() || !end.is_valid() {
        return String::new();
    }
    let r0 = (start.line as usize).min(rows.len() - 1);
    let r1 = (end.line as usize).min(rows.len() - 1);
    if r0 == r1 {
        let s = &rows[r0].text;
        let b0 = char_to_byte_idx(s, start.offset);
        let b1 = char_to_byte_idx(s, end.offset);
        return s[b0.min(b1)..b0.max(b1)].to_string();
    }
    let mut out = String::new();
    for r in r0..=r1 {
        if r > r0 {
            out.push('\n');
        }
        let s = &rows[r].text;
        if r == r0 {
            let b0 = char_to_byte_idx(s, start.offset);
            out.push_str(&s[b0..]);
        } else if r == r1 {
            let b1 = char_to_byte_idx(s, end.offset);
            out.push_str(&s[..b1]);
        } else {
            out.push_str(s);
        }
    }
    out
}

/// 复制第 `row_idx` 行文本（或处于译图模式且有对应译文时复制译文块）。
pub fn block_text_for_row(win: &OcrResultWindow, row_idx: usize) -> String {
    if win.showing_translated && !win.peeking_original && !win.translate_state.translated_lines.is_empty() {
        let ocr_ids = win.document.ocr_lines_for_text_row(row_idx);
        let translated: Vec<&str> = ocr_ids
            .iter()
            .filter_map(|&id| win.translate_state.translated_lines.get(id as usize))
            .map(String::as_str)
            .filter(|s| !s.trim().is_empty())
            .collect();
        if !translated.is_empty() {
            return translated.join(" ");
        }
    }
    win.document
        .rows()
        .get(row_idx)
        .map(|r| r.text.clone())
        .unwrap_or_default()
}

fn build_row_text_layout(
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
            true, // P2 修复：开启 DWrite 自动折行，彻底消除合并段落后长行横向裁切
            false,
        )
        .ok()?;
    let wide: Vec<u16> = text.encode_utf16().collect();
    unsafe {
        gfx.dwrite_factory
            .CreateTextLayout(&wide, &fmt, max_width.max(40.0), 10_000.0)
            .ok()
    }
}

fn measure_wrapped_row_height(
    gfx: &SharedGraphics,
    text: &str,
    max_width: f32,
    font_px: f32,
    min_h: f32,
    s: f32,
) -> f32 {
    if text.is_empty() {
        return min_h;
    }
    if let Some(layout) = build_row_text_layout(gfx, text, max_width, font_px) {
        let mut tm = Default::default();
        if unsafe { layout.GetMetrics(&mut tm) }.is_ok() {
            return (tm.height + 7.0 * s).max(min_h);
        }
    }
    min_h
}

/// 求解当前正文光标在客户区中的 `(x, y, line_h)`（供 IME 候选窗精确跟随）。
pub fn active_caret_client_pos(win: &OcrResultWindow, pane: FloatRect) -> Option<(i32, i32, i32)> {
    if !win.has_caret || !pane.is_valid() {
        return None;
    }
    let row_idx = win.text_caret.line.max(0) as usize;
    let row = win.document.rows().get(row_idx)?;
    let (_, row_rc) = win.cached_row_rects.iter().find(|&&(i, _)| i == row_idx).copied()?;
    let s = OcrResultViewMath::safe_scale(win.dpi_scale);
    let vp = text_content_viewport_rect(win, pane);
    let font_px = row_font_px(s);
    let text_left = vp.left + 6.0 * s;
    let max_w = (vp.width() - 48.0 * s).max(80.0);
    let text_y = row_rc.top + 3.0 * s;
    let caret_c = if win.ime_composing {
        win.text_caret.offset + win.ime_comp_cursor_chars
    } else {
        win.text_caret.offset
    };
    let display = if win.ime_composing && !win.ime_comp_str.is_empty() {
        let b = char_to_byte_idx(&row.text, win.text_caret.offset);
        format!("{}{}{}", &row.text[..b], win.ime_comp_str, &row.text[b..])
    } else {
        row.text.clone()
    };
    let pos = with_overlay_gfx(|gfx| {
        let layout = build_row_text_layout(gfx, &display, max_w, font_px)?;
        let u_pos = char_to_utf16_pos(&display, caret_c);
        let (mut cx, mut cy) = (0.0, 0.0);
        let mut m = DWRITE_HIT_TEST_METRICS::default();
        if unsafe { layout.HitTestTextPosition(u_pos, false, &mut cx, &mut cy, &mut m) }.is_ok() {
            Some((
                (text_left + cx) as i32,
                (text_y + cy) as i32,
                m.height.max(font_px + 4.0) as i32,
            ))
        } else {
            None
        }
    })
    .flatten();
    pos.or_else(|| Some((text_left as i32, text_y as i32, (font_px + 4.0) as i32)))
}

fn row_font_px(s: f32) -> f32 {
    (13.5 * s).max(MIN_ACCESSIBLE_FONT_PX)
}

fn row_display_metrics(win: &OcrResultWindow, s: f32) -> (f32, f32) {
    let row_h = ROW_HEIGHT_BASE * s;
    let para_gap = PARAGRAPH_GAP_BASE * s;
    let extra_tr = if win.showing_translated
        && !win.peeking_original
        && !win.translate_state.translated_lines.is_empty()
    {
        18.0 * s
    } else {
        0.0
    };
    (row_h + extra_tr, para_gap)
}

/// 根据视口坐标命中具体文档字符位置 `(line, offset)`（利用 DirectWrite 精确测量，无 DWrite 时等宽估算）。
pub fn hit_test_text_pos(
    win: &OcrResultWindow,
    pane: FloatRect,
    x: f32,
    y: f32,
) -> DocumentTextPos {
    let rows = win.document.rows();
    if rows.is_empty() {
        return DocumentTextPos::default();
    }
    let vp = text_content_viewport_rect(win, pane);
    let s = OcrResultViewMath::safe_scale(win.dpi_scale);
    let (row_step, para_gap) = row_display_metrics(win, s);

    let mut target_row = rows.len() - 1;
    let mut row_top_y = vp.top - win.text_scroll_y + 6.0 * s;
    if !win.cached_row_rects.is_empty() {
        let mut matched = false;
        for &(idx, r) in &win.cached_row_rects {
            if y >= r.top && y <= r.bottom {
                target_row = idx.min(rows.len() - 1);
                row_top_y = r.top;
                matched = true;
                break;
            }
        }
        if !matched {
            if let Some(&(first_i, first_r)) = win.cached_row_rects.first()
                && y < first_r.top
            {
                target_row = first_i.min(rows.len() - 1);
                row_top_y = first_r.top;
            } else if let Some(&(last_i, last_r)) = win.cached_row_rects.last() {
                target_row = last_i.min(rows.len() - 1);
                row_top_y = last_r.top;
            }
        }
    } else {
        let mut cur_y = vp.top - win.text_scroll_y + 6.0 * s;
        let mut found = false;
        for (idx, row) in rows.iter().enumerate() {
            if idx > 0 && row.paragraph_break_before {
                cur_y += para_gap;
            }
            let next_y = cur_y + row_step;
            if y < next_y || idx == rows.len() - 1 {
                target_row = idx;
                row_top_y = cur_y;
                found = true;
                break;
            }
            cur_y = next_y;
        }
        if !found && y < vp.top {
            target_row = 0;
        }
    }

    let line_str = &rows[target_row].text;
    let font_px = row_font_px(s);
    let text_left = vp.left + 6.0 * s;
    let max_w = (vp.width() - 48.0 * s).max(80.0);
    let char_count = line_str.chars().count();

    let mut hit_char: Option<usize> = None;
    let _ = with_overlay_gfx(|gfx| {
        if let Some(layout) = build_row_text_layout(gfx, line_str, max_w, font_px) {
            let mut trailing = windows::core::BOOL(0);
            let mut inside = windows::core::BOOL(0);
            let mut metrics = DWRITE_HIT_TEST_METRICS::default();
            let local_x = (x - text_left).max(0.0);
            let local_y = (y - (row_top_y + 3.0 * s)).max(0.0);
            if unsafe {
                layout.HitTestPoint(local_x, local_y, &mut trailing, &mut inside, &mut metrics)
            }
            .is_ok()
            {
                let mut u16_pos = metrics.textPosition as usize;
                if trailing.as_bool() {
                    u16_pos = u16_pos.saturating_add(metrics.length.max(1) as usize);
                }
                let mut u16_acc = 0usize;
                let mut c_idx = 0usize;
                for ch in line_str.chars() {
                    if u16_acc >= u16_pos {
                        break;
                    }
                    u16_acc += ch.len_utf16();
                    c_idx += 1;
                }
                hit_char = Some(c_idx.min(char_count));
            }
        }
    });

    let offset = hit_char.unwrap_or_else(|| {
        let approx_cw = font_px * 0.56;
        let dx = (x - text_left).max(0.0);
        ((dx / approx_cw).round() as usize).min(char_count)
    });

    DocumentTextPos::new(target_row as i32, offset)
}

pub fn select_word_at(win: &mut OcrResultWindow, pos: DocumentTextPos) {
    let Some(row) = win.document.rows().get(pos.line.max(0) as usize) else {
        return;
    };
    let chars: Vec<char> = row.text.chars().collect();
    if chars.is_empty() {
        win.text_anchor = DocumentTextPos::new(pos.line, 0);
        win.text_caret = DocumentTextPos::new(pos.line, 0);
        win.has_caret = true;
        return;
    }
    let idx = pos.offset.min(chars.len().saturating_sub(1));
    let is_word = |c: char| c.is_alphanumeric() || c == '_';
    let target_kind = is_word(chars[idx]);
    let mut lo = idx;
    while lo > 0 && is_word(chars[lo - 1]) == target_kind && chars[lo - 1] != ' ' {
        lo -= 1;
    }
    let mut hi = idx + 1;
    while hi < chars.len() && is_word(chars[hi]) == target_kind && chars[hi] != ' ' {
        hi += 1;
    }
    win.text_anchor = DocumentTextPos::new(pos.line, lo);
    win.text_caret = DocumentTextPos::new(pos.line, hi);
    win.has_caret = true;
    win.selected_row_anchor = -1;
    win.selected_row_end = -1;
}

pub fn select_line_at(win: &mut OcrResultWindow, row_idx: usize) {
    let Some(row) = win.document.rows().get(row_idx) else {
        return;
    };
    let len = row.text.chars().count();
    win.text_anchor = DocumentTextPos::new(row_idx as i32, 0);
    win.text_caret = DocumentTextPos::new(row_idx as i32, len);
    win.has_caret = true;
    win.selected_row_anchor = row_idx as i32;
    win.selected_row_end = row_idx as i32;
}

pub fn move_caret_h(win: &mut OcrResultWindow, delta: isize, extend_sel: bool) {
    let rows = win.document.rows();
    if rows.is_empty() {
        return;
    }
    let mut line = win.text_caret.line.clamp(0, (rows.len() - 1) as i32) as usize;
    let mut off = win.text_caret.offset.min(rows[line].text.chars().count());
    if delta < 0 {
        if off > 0 {
            off -= 1;
        } else if line > 0 {
            line -= 1;
            off = rows[line].text.chars().count();
        }
    } else if delta > 0 {
        let len = rows[line].text.chars().count();
        if off < len {
            off += 1;
        } else if line + 1 < rows.len() {
            line += 1;
            off = 0;
        }
    }
    let next = DocumentTextPos::new(line as i32, off);
    win.text_caret = next;
    if !extend_sel {
        win.text_anchor = next;
    }
    win.has_caret = true;
    win.selected_row_anchor = -1;
    win.selected_row_end = -1;
    scroll_caret_into_view(win);
}

pub fn move_caret_v(win: &mut OcrResultWindow, delta_lines: isize, extend_sel: bool) {
    let rows = win.document.rows();
    if rows.is_empty() {
        return;
    }
    let max_line = (rows.len() - 1) as isize;
    let next_line = (win.text_caret.line as isize + delta_lines).clamp(0, max_line) as usize;
    let next_off = win.text_caret.offset.min(rows[next_line].text.chars().count());
    let next = DocumentTextPos::new(next_line as i32, next_off);
    win.text_caret = next;
    if !extend_sel {
        win.text_anchor = next;
    }
    win.has_caret = true;
    win.selected_row_anchor = -1;
    win.selected_row_end = -1;
    scroll_caret_into_view(win);
}

pub fn move_caret_home_end(win: &mut OcrResultWindow, to_end: bool, extend_sel: bool) {
    let rows = win.document.rows();
    if rows.is_empty() {
        return;
    }
    let line = win.text_caret.line.clamp(0, (rows.len() - 1) as i32) as usize;
    let off = if to_end {
        rows[line].text.chars().count()
    } else {
        0
    };
    let next = DocumentTextPos::new(line as i32, off);
    win.text_caret = next;
    if !extend_sel {
        win.text_anchor = next;
    }
    win.has_caret = true;
    scroll_caret_into_view(win);
}

pub fn scroll_caret_into_view(win: &mut OcrResultWindow) {
    let pane = workbench_pane_rect(win);
    if !pane.is_valid() || !win.has_caret || win.text_caret.line < 0 {
        return;
    }
    let vp = text_content_viewport_rect(win, pane);
    let s = OcrResultViewMath::safe_scale(win.dpi_scale);
    let (row_step, para_gap) = row_display_metrics(win, s);
    let target_line = win.text_caret.line as usize;

    let mut y = 6.0 * s;
    for (idx, row) in win.document.rows().iter().enumerate() {
        if idx > 0 && row.paragraph_break_before {
            y += para_gap;
        }
        if idx == target_line {
            break;
        }
        y += row_step;
    }
    let view_h = vp.height().max(row_step);
    if y < win.text_scroll_y {
        win.text_scroll_y = y.max(0.0);
    } else if y + row_step > win.text_scroll_y + view_h {
        win.text_scroll_y = (y + row_step - view_h).clamp(0.0, win.text_max_scroll.max(y));
    }
}

/// 在查找栏或工作台正文中插入字符串（处理实时搜索栏与正文区双焦点）。
pub fn handle_text_char(win: &mut OcrResultWindow, text: &str) -> bool {
    if text.is_empty() {
        return false;
    }
    if win.show_find_bar && win.find_focus_field <= 1 {
        let cleaned: String = text.chars().filter(|&c| c != '\r' && c != '\n').collect();
        if cleaned.is_empty() {
            return false;
        }
        if win.find_focus_field == 0 {
            let b = char_to_byte_idx(&win.search_query, win.find_cursor_char);
            win.search_query.insert_str(b, &cleaned);
            win.find_cursor_char += cleaned.chars().count();
            recompute_find_matches(win);
        } else {
            let b = char_to_byte_idx(&win.replace_pattern, win.replace_cursor_char);
            win.replace_pattern.insert_str(b, &cleaned);
            win.replace_cursor_char += cleaned.chars().count();
        }
        return true;
    }

    if !win.has_caret {
        let last = win.document.rows().len().saturating_sub(1);
        let len = win
            .document
            .rows()
            .get(last)
            .map(|r| r.text.chars().count())
            .unwrap_or(0);
        let pos = DocumentTextPos::new(last as i32, len);
        win.text_anchor = pos;
        win.text_caret = pos;
        win.has_caret = true;
    }

    let out = win.document.insert_text(win.text_anchor, win.text_caret, text);
    if out.changed {
        win.text_anchor = out.new_anchor;
        win.text_caret = out.new_caret;
        win.selected_row_anchor = -1;
        win.selected_row_end = -1;
        recompute_find_matches(win);
        scroll_caret_into_view(win);
    }
    out.changed
}

pub fn handle_text_backspace(win: &mut OcrResultWindow) -> bool {
    if win.show_find_bar && win.find_focus_field <= 1 {
        if win.find_focus_field == 0 {
            if win.find_cursor_char > 0 {
                let b1 = char_to_byte_idx(&win.search_query, win.find_cursor_char);
                let b0 = char_to_byte_idx(&win.search_query, win.find_cursor_char - 1);
                win.search_query.replace_range(b0..b1, "");
                win.find_cursor_char -= 1;
                recompute_find_matches(win);
                return true;
            }
        } else if win.replace_cursor_char > 0 {
            let b1 = char_to_byte_idx(&win.replace_pattern, win.replace_cursor_char);
            let b0 = char_to_byte_idx(&win.replace_pattern, win.replace_cursor_char - 1);
            win.replace_pattern.replace_range(b0..b1, "");
            win.replace_cursor_char -= 1;
            return true;
        }
        return false;
    }

    if win.selected_row_anchor >= 0 && win.selected_row_end >= 0 {
        let out = win
            .document
            .delete_row_range(win.selected_row_anchor, win.selected_row_end);
        if out.changed {
            win.text_anchor = out.new_anchor;
            win.text_caret = out.new_caret;
            win.has_caret = out.new_caret.is_valid();
            win.selected_row_anchor = -1;
            win.selected_row_end = -1;
            recompute_find_matches(win);
        }
        return out.changed;
    }

    if !win.has_caret {
        return false;
    }
    let out = win.document.delete_backward(win.text_anchor, win.text_caret);
    if out.changed {
        win.text_anchor = out.new_anchor;
        win.text_caret = out.new_caret;
        recompute_find_matches(win);
        scroll_caret_into_view(win);
    }
    out.changed
}

pub fn handle_text_delete(win: &mut OcrResultWindow) -> bool {
    if win.show_find_bar && win.find_focus_field <= 1 {
        if win.find_focus_field == 0 {
            let count = win.search_query.chars().count();
            if win.find_cursor_char < count {
                let b0 = char_to_byte_idx(&win.search_query, win.find_cursor_char);
                let b1 = char_to_byte_idx(&win.search_query, win.find_cursor_char + 1);
                win.search_query.replace_range(b0..b1, "");
                recompute_find_matches(win);
                return true;
            }
        } else {
            let count = win.replace_pattern.chars().count();
            if win.replace_cursor_char < count {
                let b0 = char_to_byte_idx(&win.replace_pattern, win.replace_cursor_char);
                let b1 = char_to_byte_idx(&win.replace_pattern, win.replace_cursor_char + 1);
                win.replace_pattern.replace_range(b0..b1, "");
                return true;
            }
        }
        return false;
    }

    if !win.has_caret {
        return false;
    }
    if win.text_anchor != win.text_caret {
        return handle_text_backspace(win);
    }
    let rows = win.document.rows();
    if rows.is_empty() || win.text_caret.line < 0 {
        return false;
    }
    let line = win.text_caret.line as usize;
    let len = rows[line].text.chars().count();
    let del_end = if win.text_caret.offset < len {
        DocumentTextPos::new(win.text_caret.line, win.text_caret.offset + 1)
    } else if line + 1 < rows.len() {
        DocumentTextPos::new((line + 1) as i32, 0)
    } else {
        return false;
    };
    let out = win.document.insert_text(win.text_caret, del_end, "");
    if out.changed {
        win.text_anchor = out.new_anchor;
        win.text_caret = out.new_caret;
        recompute_find_matches(win);
    }
    out.changed
}

pub fn read_unicode_clipboard_text() -> Option<String> {
    unsafe {
        if OpenClipboard(None).is_err() {
            return None;
        }
        let result = (|| {
            let handle = GetClipboardData(CF_UNICODETEXT_FMT).ok()?;
            if handle.is_invalid() {
                return None;
            }
            let ptr = GlobalLock(windows::Win32::Foundation::HGLOBAL(handle.0)) as *const u16;
            if ptr.is_null() {
                return None;
            }
            let mut len = 0usize;
            while len < 131_072 && *ptr.add(len) != 0 {
                len += 1;
            }
            let slice = std::slice::from_raw_parts(ptr, len);
            let text = String::from_utf16_lossy(slice);
            let _ = GlobalUnlock(windows::Win32::Foundation::HGLOBAL(handle.0));
            Some(text)
        })();
        let _ = CloseClipboard();
        result
    }
}

pub fn paste_clipboard_into_workbench(win: &mut OcrResultWindow) -> bool {
    let Some(raw) = read_unicode_clipboard_text() else {
        return false;
    };
    let normalized = raw.replace("\r\n", "\n");
    handle_text_char(win, &normalized)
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
    win.cached_find_rect = FloatRect::default();
    win.cached_replace_rect = FloatRect::default();
    win.cached_scrollbar_track = FloatRect::default();
    win.cached_scrollbar_thumb = FloatRect::default();

    if !pane.is_valid() {
        return;
    }

    let rbox = rr(pane.left, pane.top, pane.right, pane.bottom, 10.0 * s);
    unsafe {
        brush.SetColor(&color_to_d2d(pal.panel_bg.with_alpha(if pal.is_dark { 0.90 } else { 0.96 })));
        rt.FillRoundedRectangle(&rbox, brush);
        brush.SetColor(&color_to_d2d(pal.panel_border.with_alpha(0.70)));
        rt.DrawRoundedRectangle(&rbox, brush, 1.0 * s, None);
    }

    draw_workbench_sub_bar(gfx, rt, brush, icons, pane, win, pal, s);
    if win.show_find_bar {
        draw_find_replace_bar(gfx, rt, brush, icons, pane, win, pal, s);
    }

    if win.table_preview_mode && win.document.has_table() {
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
    win: &mut OcrResultWindow,
    pal: &ThemePalette,
    s: f32,
) {
    let i18n = OverlayI18n::global();
    let sub_h = SUB_BAR_HEIGHT_BASE * s;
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

    let mut specs: Vec<(SubBarAction, String, bool, bool, Option<LucideIcon>)> = vec![
        (SubBarAction::Undo, i18n.tr("撤销", "Undo").to_string(), false, win.document.can_undo(), None),
        (SubBarAction::Redo, i18n.tr("重做", "Redo").to_string(), false, win.document.can_redo(), None),
        (SubBarAction::RestoreOriginal, i18n.tr("还原", "Reset").to_string(), false, !win.document.rows().is_empty(), None),
        (SubBarAction::StripBlanks, i18n.tr("去空行", "Strip Blanks").to_string(), false, true, None),
        (SubBarAction::CollapseSpaces, i18n.tr("去空格", "Trim Spaces").to_string(), false, true, None),
        (SubBarAction::ConvertChineseScript, i18n.tr("简繁", "Simp/Trad").to_string(), false, !win.document.rows().is_empty(), None),
        (SubBarAction::CleanCopy, i18n.tr("净化复制", "Clean Copy").to_string(), false, !win.document.rows().is_empty(), None),
        (SubBarAction::ToggleFindReplace, i18n.tr("查找替换", "Find & Replace").to_string(), win.show_find_bar, true, Some(LucideIcon::Search)),
    ];
    // Split 模式独立右侧文本译文/原文胶囊
    if win.view_mode == OcrViewMode::Split {
        let tr_lbl = if win.document.translation_pane.showing_translated {
            i18n.tr("原文", "Original")
        } else {
            i18n.tr("译文", "Translate")
        };
        specs.push((
            SubBarAction::ToggleTextTranslation,
            tr_lbl,
            win.document.translation_pane.showing_translated,
            !win.document.rows().is_empty(),
            None,
        ));
    }
    // Text 模式挂载朗读与查词至次级工具栏右侧
    if win.view_mode == OcrViewMode::Text {
        specs.push((SubBarAction::SpeakTts, i18n.tr("朗读", "Speak"), false, !win.document.rows().is_empty(), None));
        specs.push((SubBarAction::LookupSearch, i18n.tr("查词", "Lookup"), false, !win.document.rows().is_empty(), None));
    }
    if win.document.has_table() {
        specs.push((
            SubBarAction::ToggleTable,
            i18n.tr("表格预览", "Table View").to_string(),
            win.table_preview_mode,
            true,
            Some(LucideIcon::Layers),
        ));
        specs.push((
            SubBarAction::CopyTableTsv,
            i18n.tr("复制表格", "Table").to_string(),
            false,
            true,
            None,
        ));
        specs.push((
            SubBarAction::CopyTableMd,
            i18n.tr("复制 MD 表格", "Copy MD Table").to_string(),
            false,
            true,
            None,
        ));
        specs.push((
            SubBarAction::ExportCsv,
            i18n.tr("导出 CSV", "Export CSV").to_string(),
            false,
            true,
            None,
        ));
    }

    let mut x = pane.left + 8.0 * s;
    let y0 = pane.top + 5.0 * s;
    let bh = (sub_h - 10.0 * s).max(22.0 * s);
    let max_x = pane.right - 8.0 * s;
    let pill_opts = TextDrawOptions {
        wrap: false,
        ellipsis: true,
        allow_rtl: true,
        respect_text_scale: false,
        ..Default::default()
    };

    for (act, label, active, enabled, icon) in specs {
        let char_w = label
            .chars()
            .fold(0.0f32, |acc, c| acc + if c.is_ascii() { 6.8 * s } else { 11.5 * s });
        let icon_w = if icon.is_some() { 15.0 * s } else { 0.0 };
        let bw = (char_w + icon_w + 16.0 * s).max(46.0 * s);
        if x + bw > max_x {
            break;
        }
        let rect = FloatRect::new(x, y0, x + bw, y0 + bh);
        let hovered = win.hover_sub_action == Some(act);
        let fill = if active {
            pal.accent_soft_bg
        } else if hovered && enabled {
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
            rt.FillRoundedRectangle(&rr(rect.left, rect.top, rect.right, rect.bottom, 6.0 * s), brush);
            brush.SetColor(&color_to_d2d(border));
            rt.DrawRoundedRectangle(&rr(rect.left, rect.top, rect.right, rect.bottom, 6.0 * s), brush, 0.9 * s, None);
        }

        let fg = if !enabled {
            pal.muted_text.with_alpha(0.45)
        } else if active {
            pal.accent_text
        } else {
            pal.chip_text
        };
        let mut tx = rect.left + 6.0 * s;
        if let Some(ic) = icon {
            let isz = 12.0 * s;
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
            tx += isz + 4.0 * s;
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
        x += bw + 5.0 * s;
    }
}

#[allow(clippy::too_many_arguments)]
fn draw_find_replace_bar(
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
    let snap = OverlayThemeHub::global().snapshot();
    let y0 = pane.top + SUB_BAR_HEIGHT_BASE * s + 4.0 * s;
    let bar_h = FIND_BAR_HEIGHT_BASE * s;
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

    let total_w = bar_r.width();
    let btn_zone = 262.0 * s;
    let input_avail = (total_w - btn_zone - 24.0 * s).max(112.0 * s);
    let find_w = (input_avail * 0.52).max(58.0 * s);
    let rep_w = (input_avail - find_w - 6.0 * s).max(52.0 * s);

    let in_y0 = y0 + 5.0 * s;
    let in_y1 = y0 + bar_h - 5.0 * s;
    let find_rect = FloatRect::new(bar_r.left + 6.0 * s, in_y0, bar_r.left + 6.0 * s + find_w, in_y1);
    let regex_w = 26.0 * s;
    let regex_rect = FloatRect::new(find_rect.right + 4.0 * s, in_y0, find_rect.right + 4.0 * s + regex_w, in_y1);
    let rep_rect = FloatRect::new(regex_rect.right + 5.0 * s, in_y0, regex_rect.right + 5.0 * s + rep_w, in_y1);
    win.cached_find_rect = find_rect;
    win.cached_replace_rect = rep_rect;

    draw_mini_input_box(
        gfx,
        rt,
        brush,
        find_rect,
        &win.search_query,
        &i18n.tr("查找 / 正则", "Find / Regex"),
        win.find_focus_field == 0,
        pal,
        s,
    );
    // `[.*]` 真实正则模式开关按钮
    let regex_hov = win.hover_sub_action == Some(SubBarAction::ToggleRegexMode);
    unsafe {
        brush.SetColor(&color_to_d2d(if win.regex_mode {
            pal.accent_soft_bg
        } else if regex_hov {
            pal.chip_hover_bg
        } else {
            pal.chip_bg
        }));
        rt.FillRoundedRectangle(&rr(regex_rect.left, regex_rect.top, regex_rect.right, regex_rect.bottom, 5.0 * s), brush);
        brush.SetColor(&color_to_d2d(if win.regex_mode { pal.accent_border } else { pal.chip_border }));
        rt.DrawRoundedRectangle(&rr(regex_rect.left, regex_rect.top, regex_rect.right, regex_rect.bottom, 5.0 * s), brush, 0.85 * s, None);
    }
    draw_themed_text_d2d(
        gfx,
        rt,
        ".*",
        RectF::new(regex_rect.left, regex_rect.top, regex_rect.right, regex_rect.bottom),
        if win.regex_mode { pal.accent_text } else { pal.secondary_text },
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
        pal,
        s,
    );

    let mut cx = rep_rect.right + 6.0 * s;
    let count_str = if win.search_query.is_empty() || win.find_matches.is_empty() {
        "0/0".to_string()
    } else {
        format!("{}/{}", win.find_active_idx + 1, win.find_matches.len())
    };
    let count_w = 42.0 * s;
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
        RectF::new(cx, in_y0, cx + count_w, in_y1),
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
    cx += count_w + 4.0 * s;

    let ctrl_specs = [
        (SubBarAction::FindPrev, "<".to_string(), 24.0 * s),
        (SubBarAction::FindNext, ">".to_string(), 24.0 * s),
        (SubBarAction::ReplaceOne, i18n.tr("替换", "Replace").to_string(), 48.0 * s),
        (SubBarAction::ReplaceAll, i18n.tr("全部替换", "Replace All").to_string(), 62.0 * s),
    ];
    for (act, label, w) in ctrl_specs {
        if cx + w > bar_r.right - 28.0 * s {
            break;
        }
        let r = FloatRect::new(cx, in_y0, cx + w, in_y1);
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
        cx += w + 4.0 * s;
    }

    let close_r = FloatRect::new(bar_r.right - 24.0 * s, in_y0, bar_r.right - 4.0 * s, in_y1);
    let close_hov = win.hover_sub_action == Some(SubBarAction::CloseFind);
    if close_hov {
        unsafe {
            brush.SetColor(&color_to_d2d(pal.danger_soft_bg));
            rt.FillRoundedRectangle(&rr(close_r.left, close_r.top, close_r.right, close_r.bottom, 5.0 * s), brush);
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
        color_to_d2d(if close_hov { pal.danger_text } else { pal.secondary_text }),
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
    pal: &ThemePalette,
    s: f32,
) {
    unsafe {
        brush.SetColor(&color_to_d2d(pal.panel_bg.with_alpha(0.95)));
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
    let display = if value.is_empty() { placeholder } else { value };
    let color = if value.is_empty() {
        pal.muted_text
    } else {
        pal.primary_text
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

    unsafe {
        brush.SetColor(&color_to_d2d(pal.panel_hover_bg.with_alpha(0.50)));
        rt.FillRectangle(&rect_f(gutter.left, gutter.top, gutter.right, gutter.bottom), brush);
        brush.SetColor(&color_to_d2d(pal.divider.with_alpha(0.45)));
        rt.FillRectangle(&rect_f(gutter.right, gutter.top, gutter.right + 1.0, gutter.bottom), brush);
    }

    let rows_len = win.document.rows().len();
    if rows_len == 0 {
        draw_themed_text_d2d(
            gfx,
            rt,
            &i18n.tr("未识别到文字", "No text recognized"),
            RectF::new(vp.left, vp.top, vp.right, vp.bottom),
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

    let (base_row_step, para_gap) = row_display_metrics(win, s);
    let font_px = row_font_px(s);
    let text_left = vp.left + 6.0 * s;
    let copy_btn_w = 24.0 * s;
    let text_right = (vp.right - copy_btn_w - 8.0 * s).max(text_left + 40.0 * s);
    let max_text_w = (text_right - text_left).max(40.0);
    let extra_tr_h = if win.showing_translated
        && !win.peeking_original
        && !win.translate_state.translated_lines.is_empty()
    {
        18.0 * s
    } else {
        0.0
    };

    // P2 修复：按自动折行实测每行动态高度，合并长段落完整换行零裁切
    let mut row_heights: Vec<f32> = Vec::with_capacity(rows_len);
    let mut total_h = 12.0 * s;
    for (idx, row) in win.document.rows().iter().enumerate() {
        if idx > 0 && row.paragraph_break_before {
            total_h += para_gap;
        }
        let dyn_h = measure_wrapped_row_height(gfx, &row.text, max_text_w, font_px, ROW_HEIGHT_BASE * s, s)
            + extra_tr_h;
        let step = dyn_h.max(base_row_step);
        row_heights.push(step);
        total_h += step;
    }
    win.text_total_height = total_h;
    win.text_max_scroll = (total_h - vp.height()).max(0.0);
    win.text_scroll_y = win.text_scroll_y.clamp(0.0, win.text_max_scroll);

    let full_clip = rect_f(pane.left + 1.0, gutter.top, pane.right - 1.0, pane.bottom - 2.0 * s);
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
    let show_translated =
        win.showing_translated && !win.peeking_original && !win.translate_state.translated_lines.is_empty();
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

    let mut cur_y = vp.top - win.text_scroll_y + 6.0 * s;
    for idx in 0..rows_len {
        let row_step = row_heights[idx];
        let row = &win.document.rows()[idx];
        if idx > 0 && row.paragraph_break_before {
            cur_y += para_gap;
        }
        let row_rect = FloatRect::new(gutter.left + 2.0 * s, cur_y, vp.right - 4.0 * s, cur_y + row_step);
        win.cached_row_rects.push((idx, row_rect));

        let in_viewport = row_rect.bottom >= vp.top - row_step && row_rect.top <= vp.bottom + row_step;
        if in_viewport {
            let row_sel = win.selected_row_anchor >= 0
                && win.selected_row_end >= 0
                && (idx as i32) >= win.selected_row_anchor.min(win.selected_row_end)
                && (idx as i32) <= win.selected_row_anchor.max(win.selected_row_end);
            let linked_canvas_hover = win
                .hover_canvas_line
                .is_some_and(|ci| row.source_ocr_line_ids.contains(&(ci as i32)));
            let row_hovered = win.hover_line_index == Some(idx) || linked_canvas_hover;
            let is_caret_row = win.has_caret && win.text_caret.line == idx as i32;

            if row_sel || linked_canvas_hover {
                unsafe {
                    brush.SetColor(&color_to_d2d(pal.accent.with_alpha(if row_sel { 0.20 } else { 0.14 })));
                    rt.FillRoundedRectangle(
                        &rr(row_rect.left, row_rect.top, row_rect.right, row_rect.bottom, 5.0 * s),
                        brush,
                    );
                }
            } else if row_hovered || is_caret_row {
                unsafe {
                    brush.SetColor(&color_to_d2d(pal.accent.with_alpha(0.08)));
                    rt.FillRoundedRectangle(
                        &rr(row_rect.left, row_rect.top, row_rect.right, row_rect.bottom, 5.0 * s),
                        brush,
                    );
                }
            }

            let ln_str = format!("{}", idx + 1);
            draw_themed_text_with_options_d2d(
                gfx,
                rt,
                &ln_str,
                RectF::new(
                    gutter.left + 2.0 * s,
                    cur_y,
                    gutter.right - 5.0 * s,
                    cur_y + ROW_HEIGHT_BASE * s,
                ),
                if is_caret_row || row_hovered {
                    pal.accent_text
                } else {
                    pal.muted_text
                },
                (11.8 * s).max(MIN_ACCESSIBLE_FONT_PX),
                if is_caret_row || row_hovered {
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
                let text_y = cur_y + 3.0 * s;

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
                        font_px,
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
                        row.text.chars().count().max(1)
                    };
                    if c0 < c1 {
                        highlight_char_span(
                            rt,
                            brush,
                            &layout,
                            &display_text,
                            text_left,
                            text_y,
                            font_px,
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
                        Vector2 {
                            x: text_left,
                            y: text_y,
                        },
                        &layout,
                        brush,
                        D2D1_DRAW_TEXT_OPTIONS_CLIP,
                    );
                }

                if is_caret_row {
                    let caret_c = if win.ime_composing {
                        win.text_caret.offset + win.ime_comp_cursor_chars
                    } else {
                        win.text_caret.offset
                    };
                    if win.ime_composing && !win.ime_comp_str.is_empty() {
                        let c0 = win.text_caret.offset;
                        let c1 = c0 + win.ime_comp_str.chars().count();
                        let u0 = char_to_utf16_pos(&display_text, c0);
                        let u1 = char_to_utf16_pos(&display_text, c1);
                        let (mut x0, mut y0, mut x1, mut y1) = (0.0, 0.0, 0.0, 0.0);
                        let (mut m0, mut m1) = (
                            DWRITE_HIT_TEST_METRICS::default(),
                            DWRITE_HIT_TEST_METRICS::default(),
                        );
                        if unsafe {
                            layout.HitTestTextPosition(u0, false, &mut x0, &mut y0, &mut m0).is_ok()
                                && layout.HitTestTextPosition(u1, false, &mut x1, &mut y1, &mut m1).is_ok()
                        } {
                            unsafe {
                                brush.SetColor(&color_to_d2d(pal.accent));
                                rt.FillRectangle(
                                    &rect_f(
                                        text_left + x0.min(x1),
                                        text_y + font_px + 2.0,
                                        text_left + x0.max(x1),
                                        text_y + font_px + 3.8,
                                    ),
                                    brush,
                                );
                            }
                        }
                    }
                    let u_caret = char_to_utf16_pos(&display_text, caret_c);
                    let (mut cx, mut cy) = (0.0, 0.0);
                    let mut cm = DWRITE_HIT_TEST_METRICS::default();
                    if unsafe { layout.HitTestTextPosition(u_caret, false, &mut cx, &mut cy, &mut cm) }.is_ok() {
                        unsafe {
                            brush.SetColor(&color_to_d2d(pal.accent));
                            rt.FillRectangle(
                                &rect_f(
                                    text_left + cx,
                                    text_y + 1.0,
                                    text_left + cx + 1.8 * s,
                                    text_y + font_px + 3.0,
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
                    draw_themed_text_with_options_d2d(
                        gfx,
                        rt,
                        &tr_block,
                        RectF::new(
                            text_left + 8.0 * s,
                            cur_y + ROW_HEIGHT_BASE * s - 2.0 * s,
                            text_right,
                            cur_y + row_step,
                        ),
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
                cur_y + 3.0 * s,
                vp.right - 4.0 * s,
                cur_y + 23.0 * s,
            );
            win.cached_block_copy_rects.push((idx, copy_r));
            let recently_copied = win.copied_line_index == Some(idx) && now_ms < win.copied_feedback_until_ms;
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
                    if recently_copied { LucideIcon::CheckCircle } else { LucideIcon::Copy },
                    (copy_r.left + copy_r.right - isz) * 0.5,
                    (copy_r.top + copy_r.bottom - isz) * 0.5,
                    isz,
                    color_to_d2d(if recently_copied { success_col } else { pal.primary_text }),
                    1.5 * s,
                    false,
                );
            }
        }
        cur_y += row_step;
    }

    if win.text_max_scroll > 0.5 {
        let track = FloatRect::new(
            pane.right - 9.0 * s,
            vp.top + 4.0 * s,
            pane.right - 3.0 * s,
            vp.bottom - 4.0 * s,
        );
        let track_h = track.height().max(24.0);
        let thumb_h = ((vp.height() / win.text_total_height.max(1.0)) * track_h).clamp(24.0 * s, track_h);
        let ratio = (win.text_scroll_y / win.text_max_scroll.max(1.0)).clamp(0.0, 1.0);
        let thumb_top = track.top + (track_h - thumb_h) * ratio;
        let thumb = FloatRect::new(track.left, thumb_top, track.right, thumb_top + thumb_h);
        win.cached_scrollbar_track = track;
        win.cached_scrollbar_thumb = thumb;
        unsafe {
            brush.SetColor(&color_to_d2d(pal.divider.with_alpha(0.28)));
            rt.FillRoundedRectangle(&rr(track.left, track.top, track.right, track.bottom, 3.0 * s), brush);
            brush.SetColor(&color_to_d2d(if win.dragging_scrollbar {
                pal.accent.with_alpha(0.85)
            } else {
                pal.muted_text.with_alpha(0.55)
            }));
            rt.FillRoundedRectangle(&rr(thumb.left, thumb.top, thumb.right, thumb.bottom, 3.0 * s), brush);
        }
    }

    unsafe {
        rt.PopAxisAlignedClip();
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
    let area = FloatRect::new(pane.left + 10.0 * s, vp.top, pane.right - 10.0 * s, vp.bottom);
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

    let clip = rect_f(area.left, area.top, area.right, area.bottom);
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
                if r_idx == 0 { TextWeight::SemiBold } else { TextWeight::Medium },
                TextAlign::Leading,
                TextParaAlign::Center,
                &cell_opts,
            );
        }
    }
    unsafe {
        rt.PopAxisAlignedClip();
    }
}

#[allow(clippy::too_many_arguments)]
fn highlight_char_span(
    rt: &ID2D1RenderTarget,
    brush: &ID2D1SolidColorBrush,
    layout: &IDWriteTextLayout,
    text: &str,
    origin_x: f32,
    origin_y: f32,
    font_px: f32,
    c0: usize,
    c1: usize,
    color: ColorF,
    s: f32,
) {
    let u0 = char_to_utf16_pos(text, c0);
    let u1 = char_to_utf16_pos(text, c1);
    let (mut x0, mut y0, mut x1, mut y1) = (0.0, 0.0, 0.0, 0.0);
    let (mut m0, mut m1) = (DWRITE_HIT_TEST_METRICS::default(), DWRITE_HIT_TEST_METRICS::default());
    if unsafe {
        layout.HitTestTextPosition(u0, false, &mut x0, &mut y0, &mut m0).is_ok()
            && layout.HitTestTextPosition(u1, false, &mut x1, &mut y1, &mut m1).is_ok()
    } {
        let l = origin_x + x0.min(x1);
        let r = origin_x + x0.max(x1).max(x0.min(x1) + 4.0 * s);
        unsafe {
            brush.SetColor(&color_to_d2d(color));
            rt.FillRoundedRectangle(
                &rr(l, origin_y - 1.0, r, origin_y + font_px + 4.0, 3.0 * s),
                brush,
            );
        }
    }
}

fn char_to_utf16_pos(s: &str, char_idx: usize) -> u32 {
    s.chars().take(char_idx).map(|c| c.len_utf16() as u32).sum()
}

/// 利用系统双击时间阈值判定多击连击次数（1=单击，2=双击选词，3=三击选行）。
pub struct MultiClickTracker {
    last_time: i32,
    last_x: i32,
    last_y: i32,
    clicks: u8,
}

impl Default for MultiClickTracker {
    fn default() -> Self {
        Self {
            last_time: 0,
            last_x: i32::MIN / 2,
            last_y: i32::MIN / 2,
            clicks: 0,
        }
    }
}

impl MultiClickTracker {
    pub fn register_click(&mut self, x: i32, y: i32) -> u8 {
        let now = unsafe { GetMessageTime() };
        let dbl_ms = unsafe { GetDoubleClickTime() as i32 }.max(250);
        let dt = now.wrapping_sub(self.last_time);
        let dx = (x - self.last_x).abs();
        let dy = (y - self.last_y).abs();
        if dt >= 0 && dt <= dbl_ms && dx <= 6 && dy <= 6 {
            self.clicks = (self.clicks % 3) + 1;
        } else {
            self.clicks = 1;
        }
        self.last_time = now;
        self.last_x = x;
        self.last_y = y;
        self.clicks
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use t3k_ocr::types::{OcrImage, OcrPixelFormat, OcrResult, PixelRect};

    #[test]
    fn find_replace_live_edit_and_block_copy_work() {
        let _ui_guard = crate::native_win::lock_test_ui();
        let mut win = OcrResultWindow::default();
        let img = OcrImage {
            width: 640,
            height: 400,
            format: OcrPixelFormat::Bgra8,
            data: vec![250; 640 * 400 * 4],
        };
        let page = t3k_ocr::types::OcrPageExtraction {
            lines: vec![
                OcrResult::new("Alpha beta gamma", 0.99, PixelRect::new(10, 10, 160, 24)),
                OcrResult::new("Beta delta", 0.98, PixelRect::new(10, 46, 120, 24)),
            ],
            ..Default::default()
        };
        win.open_with_extraction(img, page);
        win.search_query = "beta".to_string();
        win.replace_pattern = "OMEGA".to_string();
        recompute_find_matches(&mut win);
        assert_eq!(win.find_matches.len(), 2);

        jump_find_match(&mut win, true);
        assert!(replace_current_match(&mut win));
        assert!(win.document.text_utf8().contains("OMEGA"));

        assert_eq!(block_text_for_row(&win, 0), win.document.rows()[0].text);
        select_word_at(&mut win, DocumentTextPos::new(0, 1));
        assert_eq!(selected_text_or_rows_utf8(&win), "Alpha");
        win.close();
        crate::native_win::destroy_native_window("ocr_result_window", &mut win.hwnd_raw);
    }

    #[test]
    fn literal_find_and_replace_handles_regex_metachars_and_unicode_case_folding() {
        let _ui_guard = crate::native_win::lock_test_ui();
        let mut win = OcrResultWindow::default();
        let img = OcrImage {
            width: 640,
            height: 400,
            format: OcrPixelFormat::Bgra8,
            data: vec![248; 640 * 400 * 4],
        };
        let page = t3k_ocr::types::OcrPageExtraction {
            lines: vec![
                OcrResult::new("Use C++ 1.0 and 1X0", 0.99, PixelRect::new(10, 10, 220, 24)),
                OcrResult::new("İstanbul test İab STRAẞE tail", 0.98, PixelRect::new(10, 44, 260, 24)),
            ],
            ..Default::default()
        };
        win.open_with_extraction(img, page);

        // 1. 字面量 "C++" 与 "1.0" 不得因正则元字符报错或误吞 "1X0"
        win.search_query = "C++".to_string();
        recompute_find_matches(&mut win);
        assert_eq!(win.find_matches.len(), 1);
        assert_eq!(
            &win.document.rows()[0].text[win.find_matches[0].byte_start..win.find_matches[0].byte_end],
            "C++"
        );
        assert_eq!(win.apply_search_replace("C++", "Rust$1"), 1);
        assert!(win.document.rows()[0].text.contains("Rust$1 1.0 and 1X0"));

        win.search_query = "1.0".to_string();
        recompute_find_matches(&mut win);
        assert_eq!(win.find_matches.len(), 1);
        assert_eq!(win.apply_search_replace("1.0", "2.0"), 1);
        assert_eq!(win.document.rows()[0].text, "Use Rust$1 2.0 and 1X0");

        // 2. Unicode 大小写折叠变长字符 ('İ' 2B->3B, 'ẞ' 3B->2B) 后方偏移必须精准映射回原串字节
        win.search_query = "test".to_string();
        recompute_find_matches(&mut win);
        assert_eq!(win.find_matches.len(), 1);
        let m_test = win.find_matches[0];
        assert_eq!(
            &win.document.rows()[1].text[m_test.byte_start..m_test.byte_end],
            "test"
        );

        win.search_query = "ab".to_string();
        recompute_find_matches(&mut win);
        assert_eq!(win.find_matches.len(), 1);
        let m_ab = win.find_matches[0];
        assert_eq!(
            &win.document.rows()[1].text[m_ab.byte_start..m_ab.byte_end],
            "ab"
        );

        win.search_query = "tail".to_string();
        recompute_find_matches(&mut win);
        assert_eq!(win.find_matches.len(), 1);
        let m_tail = win.find_matches[0];
        assert_eq!(
            &win.document.rows()[1].text[m_tail.byte_start..m_tail.byte_end],
            "tail"
        );

        // 搜索 "ß" 在 "STRAẞE" 中精准高亮 'ẞ'（并支持替换）
        win.search_query = "ß".to_string();
        recompute_find_matches(&mut win);
        assert_eq!(win.find_matches.len(), 1);
        let m_sz = win.find_matches[0];
        assert_eq!(
            &win.document.rows()[1].text[m_sz.byte_start..m_sz.byte_end],
            "ẞ"
        );

        assert_eq!(win.apply_search_replace("İstanbul", "Istanbul"), 1);
        assert!(win.document.rows()[1].text.starts_with("Istanbul test"));

        win.close();
        crate::native_win::destroy_native_window("ocr_result_window", &mut win.hwnd_raw);
    }
}

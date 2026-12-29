//! OCR 结果工作台右侧文本编辑、查找替换、光标与选区逻辑 (`studio_ocr/ocr_result/workbench_edit.rs`)。
//!
//! 职责：
//! - 中/西/数字词块分类与双击选词即复制；
//! - 统一 `regex::Regex` 查找与 `$1` 捕获组单处/全文替换；
//! - 查找/替换输入框独立键盘焦点隔离（绝不误操后台正文）；
//! - 字符/行级选区提取、水平选区折叠、基于实测 `cached_row_metrics` 的滚入视口；
//! - DirectWrite `HitTestPoint` / `HitTestTextPosition` 精准命中与 IME 光标定位；
//! - Unicode 剪贴板粘贴与多击追踪器 `MultiClickTracker`。

use t3k_ocr::types::FloatRect;
use t3k_ocr::ui::result_window::OcrResultViewMath;
use t3k_ocr::ui::workbench_doc::DocumentTextPos;
use windows::Win32::Graphics::DirectWrite::DWRITE_HIT_TEST_METRICS;
use windows::Win32::System::DataExchange::{CloseClipboard, GetClipboardData, OpenClipboard};
use windows::Win32::System::Memory::{GlobalLock, GlobalUnlock};
use windows::Win32::UI::Input::KeyboardAndMouse::{
    GetDoubleClickTime, VIRTUAL_KEY, VK_BACK, VK_DELETE, VK_END, VK_ESCAPE, VK_HOME, VK_LEFT,
    VK_RETURN, VK_RIGHT, VK_TAB,
};
use windows::Win32::UI::WindowsAndMessaging::GetMessageTime;

use super::workbench_pane::{
    PARAGRAPH_GAP_BASE, ROW_HEIGHT_BASE, ROW_PAD_Y_BASE, build_row_text_layout, char_to_utf16_pos,
    measure_wrapped_text_height, row_font_px, text_content_viewport_rect, workbench_pane_rect,
};
use super::{FindMatchSpan, OcrResultWindow};
use crate::capture::pin_window_native::write_unicode_text_to_clipboard;
use crate::native_win::{now_epoch_ms, with_overlay_gfx};
use crate::overlay_i18n::OverlayI18n;

const CF_UNICODETEXT_FMT: u32 = 13;

/// 1:1 对齐 `main:OcrResultWindowHelpers.h:117-125` 词块字符分类（0=空白，1=西文/数字，2=中日韩，3=其它标点）。
#[inline]
pub fn classify_word_char(ch: char) -> u8 {
    if ch.is_whitespace() {
        return 0;
    }
    let cp = ch as u32;
    if (0x4E00..=0x9FFF).contains(&cp)
        || (0x3400..=0x4DBF).contains(&cp)
        || (0x3040..=0x30FF).contains(&cp)
        || (0xAC00..=0xD7AF).contains(&cp)
    {
        return 2;
    }
    if ch.is_alphanumeric() || matches!(ch, '_' | '-' | '.' | '/') {
        return 1;
    }
    3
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
    let mut char_folded_offsets: Vec<(usize, usize)> =
        Vec::with_capacity(haystack.chars().count() + 1);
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

pub fn count_literal_matches_in_doc(
    doc: &t3k_ocr::ui::workbench_doc::OcrWorkbenchDocument,
    needle: &str,
) -> usize {
    doc.rows()
        .iter()
        .map(|row| find_literal_matches_in_str(&row.text, needle).len())
        .sum()
}

/// 重新扫描查找匹配项（与替换 100% 共用 `OcrWorkbenchDocument::find_regex_matches` `regex::Regex` 引擎）。
pub fn recompute_find_matches(win: &mut OcrResultWindow) {
    win.find_matches.clear();
    let q = win.search_query.trim();
    if q.is_empty() {
        win.find_active_idx = 0;
        return;
    }

    if win.regex_mode
        && let Ok(found) = win.document.find_regex_matches(q, true)
    {
        win.find_matches = found
            .into_iter()
            .map(|(row_idx, byte_start, byte_end)| FindMatchSpan {
                row_idx,
                byte_start,
                byte_end,
            })
            .collect();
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

/// 单匹配替换（支持正则模式下 `$1`/`$2`/`$0` 捕获组展开）。
pub fn replace_current_match(win: &mut OcrResultWindow) -> bool {
    let q = win.search_query.trim().to_string();
    if q.is_empty() {
        return false;
    }
    if win.find_matches.is_empty() {
        recompute_find_matches(win);
    }
    let Some(m) = win.find_matches.get(win.find_active_idx).copied() else {
        return false;
    };
    let rep = win.replace_pattern.clone();
    let out = win.document.replace_single_match(
        m.row_idx,
        m.byte_start,
        m.byte_end,
        &q,
        &rep,
        win.regex_mode,
        true,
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

pub fn replace_all_matches(win: &mut OcrResultWindow) -> usize {
    if win.search_query.is_empty() {
        return 0;
    }
    let q = win.search_query.clone();
    let rep = win.replace_pattern.clone();
    win.apply_search_replace(&q, &rep)
}

/// P0-9 查找/替换输入框独立键盘隔离：拦截 Left/Right/Home/End/Ctrl+A/C/X/V/Back/Delete/Tab/Enter/Esc，绝不误操后台正文！
pub fn handle_find_field_key_down(
    win: &mut OcrResultWindow,
    vk: VIRTUAL_KEY,
    ctrl: bool,
    shift: bool,
) -> bool {
    if !win.show_find_bar || win.find_focus_field > 1 {
        return false;
    }
    let is_find = win.find_focus_field == 0;

    if ctrl {
        match vk.0 {
            0x41 => {
                if is_find {
                    win.find_select_all = !win.search_query.is_empty();
                    win.find_cursor_char = win.search_query.chars().count();
                } else {
                    win.replace_select_all = !win.replace_pattern.is_empty();
                    win.replace_cursor_char = win.replace_pattern.chars().count();
                }
                return true;
            }
            0x43 => {
                let txt = if is_find {
                    &win.search_query
                } else {
                    &win.replace_pattern
                };
                if !txt.is_empty() {
                    let _ = write_unicode_text_to_clipboard(txt);
                }
                return true;
            }
            0x58 => {
                if is_find {
                    if !win.search_query.is_empty() {
                        let _ = write_unicode_text_to_clipboard(&win.search_query);
                        win.search_query.clear();
                        win.find_cursor_char = 0;
                        win.find_select_all = false;
                        recompute_find_matches(win);
                    }
                } else if !win.replace_pattern.is_empty() {
                    let _ = write_unicode_text_to_clipboard(&win.replace_pattern);
                    win.replace_pattern.clear();
                    win.replace_cursor_char = 0;
                    win.replace_select_all = false;
                }
                return true;
            }
            0x56 => {
                let _ = paste_clipboard_into_workbench(win);
                return true;
            }
            _ => return false,
        }
    }

    match vk {
        VK_ESCAPE => {
            win.show_find_bar = false;
            win.find_focus_field = 255;
            win.find_select_all = false;
            win.replace_select_all = false;
            true
        }
        VK_TAB => {
            win.find_focus_field = if is_find { 1 } else { 0 };
            win.find_select_all = false;
            win.replace_select_all = false;
            if win.find_focus_field == 0 {
                win.find_cursor_char = win.search_query.chars().count();
            } else {
                win.replace_cursor_char = win.replace_pattern.chars().count();
            }
            true
        }
        VK_RETURN => {
            if is_find {
                jump_find_match(win, !shift);
            } else {
                let _ = replace_current_match(win);
            }
            true
        }
        VK_LEFT => {
            if is_find {
                win.find_select_all = false;
                win.find_cursor_char = win.find_cursor_char.saturating_sub(1);
            } else {
                win.replace_select_all = false;
                win.replace_cursor_char = win.replace_cursor_char.saturating_sub(1);
            }
            true
        }
        VK_RIGHT => {
            if is_find {
                win.find_select_all = false;
                let max_c = win.search_query.chars().count();
                win.find_cursor_char = (win.find_cursor_char + 1).min(max_c);
            } else {
                win.replace_select_all = false;
                let max_c = win.replace_pattern.chars().count();
                win.replace_cursor_char = (win.replace_cursor_char + 1).min(max_c);
            }
            true
        }
        VK_HOME => {
            if is_find {
                win.find_select_all = false;
                win.find_cursor_char = 0;
            } else {
                win.replace_select_all = false;
                win.replace_cursor_char = 0;
            }
            true
        }
        VK_END => {
            if is_find {
                win.find_select_all = false;
                win.find_cursor_char = win.search_query.chars().count();
            } else {
                win.replace_select_all = false;
                win.replace_cursor_char = win.replace_pattern.chars().count();
            }
            true
        }
        VK_BACK => {
            let _ = handle_text_backspace(win);
            true
        }
        VK_DELETE => {
            let _ = handle_text_delete(win);
            true
        }
        _ => false,
    }
}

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

pub fn block_text_for_row(win: &OcrResultWindow, row_idx: usize) -> String {
    if win.showing_translated
        && !win.peeking_original
        && !win.translate_state.translated_lines.is_empty()
    {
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

pub fn active_caret_client_pos(win: &OcrResultWindow, pane: FloatRect) -> Option<(i32, i32, i32)> {
    if !win.has_caret || !pane.is_valid() {
        return None;
    }
    let row_idx = win.text_caret.line.max(0) as usize;
    let row = win.document.rows().get(row_idx)?;
    let (_, row_rc) = win
        .cached_row_rects
        .iter()
        .find(|&&(i, _)| i == row_idx)
        .copied()?;
    let s = OcrResultViewMath::safe_scale(win.dpi_scale);
    let vp = text_content_viewport_rect(win, pane);
    let font_px = row_font_px(s);
    let text_left = vp.left + 6.0 * s;
    let max_w = (vp.width() - 48.0 * s).max(80.0);
    let text_y = row_rc.top + ROW_PAD_Y_BASE * s;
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
                m.height.max(font_px * 1.35) as i32,
            ))
        } else {
            None
        }
    })
    .flatten();
    pos.or(Some((
        text_left as i32,
        text_y as i32,
        (font_px * 1.35) as i32,
    )))
}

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
        let step = ROW_HEIGHT_BASE * s;
        let mut cur_y = vp.top - win.text_scroll_y + 6.0 * s;
        for (idx, row) in rows.iter().enumerate() {
            if idx > 0 && row.paragraph_break_before {
                cur_y += PARAGRAPH_GAP_BASE * s;
            }
            if y < cur_y + step || idx == rows.len() - 1 {
                target_row = idx;
                row_top_y = cur_y;
                break;
            }
            cur_y += step;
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
            let local_y = (y - (row_top_y + ROW_PAD_Y_BASE * s)).max(0.0);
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

/// 双击选词（区分中文/西文/数字，1:1 对齐 `main:OcrResultWindowTextEditingImpl.h:148-199`）并立即复制词块！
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
    let mut pivot = pos.offset.min(chars.len().saturating_sub(1));
    if classify_word_char(chars[pivot]) == 0
        && pivot > 0
        && classify_word_char(chars[pivot - 1]) != 0
    {
        pivot -= 1;
    }
    let cls = classify_word_char(chars[pivot]);
    if cls == 0 {
        return;
    }
    let mut lo = pivot;
    while lo > 0 && classify_word_char(chars[lo - 1]) == cls {
        lo -= 1;
    }
    let mut hi = pivot + 1;
    while hi < chars.len() && classify_word_char(chars[hi]) == cls {
        hi += 1;
    }
    if cls == 1 {
        while lo < hi && chars[lo] == '.' {
            lo += 1;
        }
        while hi > lo && chars[hi - 1] == '.' {
            hi -= 1;
        }
        if lo >= hi {
            lo = pivot;
            hi = pivot + 1;
        }
    }
    win.text_anchor = DocumentTextPos::new(pos.line, lo);
    win.text_caret = DocumentTextPos::new(pos.line, hi);
    win.has_caret = true;
    win.selected_row_anchor = -1;
    win.selected_row_end = -1;

    let word = selected_text_or_rows_utf8(win);
    if !word.is_empty() {
        let ok = write_unicode_text_to_clipboard(&word);
        win.copied_succeeded = ok;
        win.copied_line_index = None;
        win.copied_selection_flag = false;
        win.copied_word_flag = true;
        if ok {
            win.copied_feedback_until_ms = now_epoch_ms().saturating_add(1500);
            win.arm_feedback_timer(1550);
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
}

pub fn select_line_at(win: &mut OcrResultWindow, row_idx: usize) {
    let Some(row) = win.document.rows().get(row_idx) else {
        return;
    };
    let len = row.text.chars().count();
    win.text_anchor = DocumentTextPos::new(row_idx as i32, 0);
    win.text_caret = DocumentTextPos::new(row_idx as i32, len);
    win.has_caret = true;
    win.selected_row_anchor = -1;
    win.selected_row_end = -1;
}

/// 水平移动光标（无 Shift 且已有字符选区时先折叠到选区首/尾，1:1 对齐 `main:3348-3365`）。
pub fn move_caret_h(win: &mut OcrResultWindow, delta: isize, extend_sel: bool) {
    let rows = win.document.rows();
    if rows.is_empty() {
        return;
    }
    if !extend_sel && win.has_char_selection() {
        let collapsed = if delta < 0 {
            win.text_anchor.min(win.text_caret)
        } else {
            win.text_anchor.max(win.text_caret)
        };
        win.text_anchor = collapsed;
        win.text_caret = collapsed;
        win.has_caret = true;
        win.selected_row_anchor = -1;
        win.selected_row_end = -1;
        scroll_caret_into_view(win);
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

/// 滚动目标行至视口可见（严格消费实测 `cached_row_metrics` `top_y / height`，1:1 对齐 `main:802-818`）。
pub fn scroll_row_into_view(win: &mut OcrResultWindow, target_line: usize) {
    let pane = workbench_pane_rect(win);
    if !pane.is_valid() {
        return;
    }
    let vp = text_content_viewport_rect(win, pane);
    let s = OcrResultViewMath::safe_scale(win.dpi_scale);
    let view_h = vp.height().max(ROW_HEIGHT_BASE * s);

    let (item_top, item_h) = if let Some(&(_, ty, h)) = win
        .cached_row_metrics
        .iter()
        .find(|&&(i, _, _)| i == target_line)
    {
        (ty, h)
    } else {
        let font_px = row_font_px(s);
        let max_w = (vp.width() - 48.0 * s).max(80.0);
        let mut y = 6.0 * s;
        let mut found_h = ROW_HEIGHT_BASE * s;
        let _ = with_overlay_gfx(|gfx| {
            for (idx, row) in win.document.rows().iter().enumerate() {
                if idx > 0 && row.paragraph_break_before {
                    y += PARAGRAPH_GAP_BASE * s;
                }
                let h = (measure_wrapped_text_height(gfx, &row.text, max_w, font_px)
                    + ROW_PAD_Y_BASE * 2.0 * s)
                    .max(ROW_HEIGHT_BASE * s);
                if idx == target_line {
                    found_h = h;
                    break;
                }
                y += h;
            }
        });
        (y, found_h)
    };

    if item_top < win.text_scroll_y {
        win.text_scroll_y = (item_top - 8.0 * s).clamp(0.0, win.text_max_scroll.max(item_top));
    } else if item_top + item_h > win.text_scroll_y + view_h {
        win.text_scroll_y =
            (item_top + item_h - view_h + 8.0 * s).clamp(0.0, win.text_max_scroll.max(item_top));
    }
}

pub fn scroll_caret_into_view(win: &mut OcrResultWindow) {
    if !win.has_caret || win.text_caret.line < 0 {
        return;
    }
    scroll_row_into_view(win, win.text_caret.line as usize);
}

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
            if win.find_select_all {
                win.search_query.clear();
                win.find_cursor_char = 0;
                win.find_select_all = false;
            }
            let b = char_to_byte_idx(&win.search_query, win.find_cursor_char);
            win.search_query.insert_str(b, &cleaned);
            win.find_cursor_char += cleaned.chars().count();
            recompute_find_matches(win);
        } else {
            if win.replace_select_all {
                win.replace_pattern.clear();
                win.replace_cursor_char = 0;
                win.replace_select_all = false;
            }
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
            if win.find_select_all {
                win.search_query.clear();
                win.find_cursor_char = 0;
                win.find_select_all = false;
                recompute_find_matches(win);
                return true;
            }
            if win.find_cursor_char > 0 {
                let b1 = char_to_byte_idx(&win.search_query, win.find_cursor_char);
                let b0 = char_to_byte_idx(&win.search_query, win.find_cursor_char - 1);
                win.search_query.replace_range(b0..b1, "");
                win.find_cursor_char -= 1;
                recompute_find_matches(win);
                return true;
            }
        } else {
            if win.replace_select_all {
                win.replace_pattern.clear();
                win.replace_cursor_char = 0;
                win.replace_select_all = false;
                return true;
            }
            if win.replace_cursor_char > 0 {
                let b1 = char_to_byte_idx(&win.replace_pattern, win.replace_cursor_char);
                let b0 = char_to_byte_idx(&win.replace_pattern, win.replace_cursor_char - 1);
                win.replace_pattern.replace_range(b0..b1, "");
                win.replace_cursor_char -= 1;
                return true;
            }
        }
        return false;
    }

    if win.has_row_selection() {
        let out = win
            .document
            .delete_row_range(win.selected_row_anchor, win.selected_row_end);
        if out.changed {
            let total = win.document.rows().len();
            if total > 0 && out.first_affected_row >= 0 {
                let next_r = (out.first_affected_row as usize).min(total - 1) as i32;
                win.selected_row_anchor = next_r;
                win.selected_row_end = next_r;
            } else {
                win.selected_row_anchor = -1;
                win.selected_row_end = -1;
            }
            win.has_caret = false;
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
            if win.find_select_all {
                win.search_query.clear();
                win.find_cursor_char = 0;
                win.find_select_all = false;
                recompute_find_matches(win);
                return true;
            }
            let count = win.search_query.chars().count();
            if win.find_cursor_char < count {
                let b0 = char_to_byte_idx(&win.search_query, win.find_cursor_char);
                let b1 = char_to_byte_idx(&win.search_query, win.find_cursor_char + 1);
                win.search_query.replace_range(b0..b1, "");
                recompute_find_matches(win);
                return true;
            }
        } else {
            if win.replace_select_all {
                win.replace_pattern.clear();
                win.replace_cursor_char = 0;
                win.replace_select_all = false;
                return true;
            }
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

    if win.has_row_selection() {
        return handle_text_backspace(win);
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
    use super::super::workbench_pane::{
        FIND_BAR_HEIGHT_BASE, SUB_BAR_HEIGHT_BASE, compute_find_bar_height_for_pane,
        compute_sub_bar_height_for_pane,
    };
    use super::*;
    use t3k_ocr::types::{OcrImage, OcrPixelFormat, OcrResult, PixelRect};
    use t3k_ocr::ui::result_window::OcrViewMode;

    #[test]
    fn find_replace_live_edit_word_class_and_capture_group_replace_work() {
        let _ui_guard = crate::native_win::lock_test_ui();
        let mut win = OcrResultWindow::default();
        win.view_mode = OcrViewMode::Split;
        let img = OcrImage {
            width: 640,
            height: 400,
            format: OcrPixelFormat::Bgra8,
            data: vec![250; 640 * 400 * 4],
        };
        let page = t3k_ocr::types::OcrPageExtraction {
            lines: vec![
                OcrResult::new("Alpha中文123 beta", 0.99, PixelRect::new(10, 10, 220, 24)),
                OcrResult::new("Beta-42 delta", 0.98, PixelRect::new(10, 46, 160, 24)),
            ],
            ..Default::default()
        };
        win.open_with_extraction(img, page);

        select_word_at(&mut win, DocumentTextPos::new(0, 1));
        assert_eq!(selected_text_or_rows_utf8(&win), "Alpha");
        select_word_at(&mut win, DocumentTextPos::new(0, 5));
        assert_eq!(selected_text_or_rows_utf8(&win), "中文");

        move_caret_h(&mut win, -1, false);
        assert_eq!(win.text_anchor, DocumentTextPos::new(0, 5));
        assert_eq!(win.text_caret, DocumentTextPos::new(0, 5));

        win.regex_mode = true;
        win.search_query = r"(Beta)-(\d+)".to_string();
        win.replace_pattern = "$2:$1".to_string();
        recompute_find_matches(&mut win);
        assert_eq!(win.find_matches.len(), 1);
        assert!(replace_current_match(&mut win));
        assert!(win.document.rows()[1].text.starts_with("42:Beta"));

        let narrow_pane = FloatRect::new(0.0, 0.0, 380.0, 500.0);
        win.show_find_bar = true;
        assert!(compute_sub_bar_height_for_pane(&win, narrow_pane) > SUB_BAR_HEIGHT_BASE);
        assert!(compute_find_bar_height_for_pane(&win, narrow_pane) > FIND_BAR_HEIGHT_BASE + 10.0);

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

        win.search_query = "C++".to_string();
        recompute_find_matches(&mut win);
        assert_eq!(win.find_matches.len(), 1);
        assert_eq!(win.apply_search_replace("C++", "Rust$1"), 1);
        assert!(win.document.rows()[0].text.contains("Rust$1 1.0 and 1X0"));

        win.search_query = "1.0".to_string();
        recompute_find_matches(&mut win);
        assert_eq!(win.find_matches.len(), 1);
        assert_eq!(win.apply_search_replace("1.0", "2.0"), 1);
        assert_eq!(win.document.rows()[0].text, "Use Rust$1 2.0 and 1X0");

        win.search_query = "ß".to_string();
        recompute_find_matches(&mut win);
        assert_eq!(win.find_matches.len(), 1);
        assert_eq!(
            &win.document.rows()[1].text[win.find_matches[0].byte_start..win.find_matches[0].byte_end],
            "ẞ"
        );

        assert_eq!(win.apply_search_replace("İstanbul", "Istanbul"), 1);
        assert!(win.document.rows()[1].text.starts_with("Istanbul test"));

        win.close();
        crate::native_win::destroy_native_window("ocr_result_window", &mut win.hwnd_raw);
    }
}

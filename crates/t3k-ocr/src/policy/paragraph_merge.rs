//! OCR 文本来源隔离与 2D 几何 / 纯文本双轨三档段落合并策略（SSOT）。
//!
//! 严格对齐 `/ocr/lineBreakMode` 三档配置：`preserve` / `smart_merge` / `single_line`。

use std::collections::HashMap;

use serde::{Deserialize, Serialize};

use crate::policy::layout_xycut::should_seamless_join_soft_wrapped_line;
use crate::types::{OcrQrResult, OcrResult, PixelRect};

pub const LINE_BREAK_MODE_CONFIG_KEY: &str = "/ocr/lineBreakMode";
pub const LINE_BREAK_MODE_PRESERVE: &str = "preserve";
pub const LINE_BREAK_MODE_SMART_MERGE: &str = "smart_merge";
pub const LINE_BREAK_MODE_SINGLE_LINE: &str = "single_line";

/// OCR 文本内容来源（防止非正文内容被误合并）。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum OcrTextSource {
    Body,
    QrCode,
    Selection,
    Translation,
    Loading,
    #[default]
    Notice,
}

/// 三档 OCR 换行模式。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum OcrLineBreakMode {
    #[default]
    Preserve,
    SmartMerge,
    SingleLine,
}

impl OcrLineBreakMode {
    pub fn parse(raw: &str) -> Self {
        match raw.trim() {
            LINE_BREAK_MODE_SMART_MERGE => Self::SmartMerge,
            LINE_BREAK_MODE_SINGLE_LINE => Self::SingleLine,
            _ => Self::Preserve,
        }
    }

    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Preserve => LINE_BREAK_MODE_PRESERVE,
            Self::SmartMerge => LINE_BREAK_MODE_SMART_MERGE,
            Self::SingleLine => LINE_BREAK_MODE_SINGLE_LINE,
        }
    }

    pub fn is_valid_str(raw: &str) -> bool {
        matches!(
            raw,
            LINE_BREAK_MODE_PRESERVE | LINE_BREAK_MODE_SMART_MERGE | LINE_BREAK_MODE_SINGLE_LINE
        )
    }
}

/// 页面收集到的正文与来源标签。
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct OcrPageText {
    pub text: String,
    pub source: OcrTextSource,
}

/// 段落格式化输出（同时返回物理行到合并后显示行的映射表，空行映射为 `-1`）。
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct MergedTextOutput {
    pub text: String,
    pub line_to_paragraph: Vec<i32>,
}

/// 仅当来源为 `Body` 且包含非空白字符时，才视作可参与自动段落合并的正文。
#[inline]
pub fn is_ocr_body(text: &str, source: OcrTextSource) -> bool {
    source == OcrTextSource::Body && text.chars().any(|c| !matches!(c, ' ' | '\t' | '\r' | '\n'))
}

/// 统一收集页面 OCR 正文（无有效正文时回退二维码载荷，并标注 `OcrTextSource`）。
pub fn collect_ocr_page_text(
    lines: &[OcrResult],
    qr_codes: &[OcrQrResult],
    trailing_crlf: bool,
) -> OcrPageText {
    let mut text = String::new();
    for line in lines {
        if !trailing_crlf && !text.is_empty() {
            text.push_str("\r\n");
        }
        text.push_str(&line.text);
        if trailing_crlf {
            text.push_str("\r\n");
        }
    }
    if is_ocr_body(&text, OcrTextSource::Body) {
        return OcrPageText {
            text,
            source: OcrTextSource::Body,
        };
    }

    text.clear();
    for qr in qr_codes {
        if !trailing_crlf && !text.is_empty() {
            text.push_str("\r\n");
        }
        text.push_str(&qr.text);
        if trailing_crlf {
            text.push_str("\r\n");
        }
    }
    if !text.is_empty() {
        return OcrPageText {
            text,
            source: OcrTextSource::QrCode,
        };
    }
    OcrPageText {
        text,
        source: OcrTextSource::Notice,
    }
}

fn is_cjk_or_fullwidth(ch: char) -> bool {
    let cp = ch as u32;
    (0x3400..=0x4DBF).contains(&cp)
        || (0x4E00..=0x9FFF).contains(&cp)
        || (0x2E80..=0x2FDF).contains(&cp)
        || (0x3000..=0x33FF).contains(&cp)
        || (0xAC00..=0xD7AF).contains(&cp)
        || (0xF900..=0xFAFF).contains(&cp)
        || (0xFE10..=0xFE6F).contains(&cp)
        || (0xFF00..=0xFFEF).contains(&cp)
}

fn is_sentence_terminal_punct(ch: char) -> bool {
    matches!(
        ch,
        '。' | '！' | '？' | '；' | '：' | '.' | '!' | '?' | ';' | ':'
    )
}

fn looks_like_list_or_heading(trimmed: &str) -> bool {
    let mut chars = trimmed.chars();
    let Some(c0) = chars.next() else {
        return false;
    };
    if matches!(c0, '#' | '•' | '·' | '●' | '○' | '▪' | '▫' | '—') {
        return true;
    }
    if matches!(c0, '-' | '*' | '+') && chars.next() == Some(' ') {
        return true;
    }

    let rest = if matches!(c0, '(' | '（' | '[') {
        &trimmed[c0.len_utf8()..]
    } else {
        trimmed
    };
    let mut digits = 0usize;
    let mut byte_idx = 0usize;
    for (idx, ch) in rest.char_indices() {
        if ch.is_ascii_digit() && digits < 4 {
            digits += 1;
            byte_idx = idx + ch.len_utf8();
        } else {
            break;
        }
    }
    if digits > 0 && byte_idx < rest.len() {
        let mut after = rest[byte_idx..].chars();
        if let Some(sep) = after.next()
            && matches!(sep, '.' | ')' | '）' | ']' | '、')
        {
            return match after.next() {
                None => true,
                Some(' ') => true,
                Some(nc) => is_cjk_or_fullwidth(nc),
            };
        }
    }
    false
}

fn trim_ocr_line(s: &str) -> &str {
    s.trim_matches([' ', '\t', '\r'])
}

fn append_smart_joined_segment(out: &mut String, cur: &str) {
    let Some(prev_last) = out.chars().next_back() else {
        out.push_str(cur);
        return;
    };
    let Some(cur_first) = cur.chars().next() else {
        return;
    };
    if prev_last == '-' {
        let mut rev = out.chars().rev();
        let _ = rev.next();
        if rev.next().is_some_and(|c| c.is_ascii_alphabetic()) && cur_first.is_ascii_lowercase() {
            out.pop();
            out.push_str(cur);
            return;
        }
    }
    if !is_cjk_or_fullwidth(prev_last) && !is_cjk_or_fullwidth(cur_first) {
        out.push(' ');
    }
    out.push_str(cur);
}

fn percentile_f32(mut vals: Vec<f32>, ratio: f32) -> f32 {
    if vals.is_empty() {
        return 0.0;
    }
    vals.sort_by(|a, b| a.total_cmp(b));
    let idx = ((vals.len() - 1) as f32 * ratio.clamp(0.0, 1.0)).floor() as usize;
    vals[idx]
}

#[derive(Clone, Copy)]
struct RegionGeometryStats {
    valid_count: usize,
    body_count: usize,
    median_h: f32,
    col_left: f32,
    col_right: f32,
    col_width: f32,
    median_gap: f32,
}

fn analyze_region_geometries(lines: &[OcrResult]) -> HashMap<i32, RegionGeometryStats> {
    let mut buckets: HashMap<i32, (Vec<usize>, Vec<f32>)> = HashMap::new();
    for (i, line) in lines.iter().enumerate() {
        if trim_ocr_line(&line.text).is_empty() || line.box_rect.is_empty() {
            continue;
        }
        let entry = buckets.entry(line.layout_region_id).or_default();
        entry.0.push(i);
        entry.1.push(line.box_rect.height as f32);
    }

    let mut stats = HashMap::new();
    for (rid, (indices, heights)) in buckets {
        let median_h = percentile_f32(heights, 0.50).max(8.0);
        let mut body_lefts = Vec::new();
        let mut body_rights = Vec::new();
        let mut gaps = Vec::new();
        let mut prev_box: Option<PixelRect> = None;

        for &idx in &indices {
            let b = lines[idx].box_rect;
            if (b.height as f32) <= median_h * 1.25 {
                body_lefts.push(b.x as f32);
                body_rights.push(b.right() as f32);
            }
            if let Some(pb) = prev_box {
                let dy = (b.y - pb.bottom()) as f32;
                if dy >= -median_h * 0.25 && dy <= median_h * 2.5 {
                    gaps.push(dy.max(0.0));
                }
            }
            prev_box = Some(b);
        }
        if body_lefts.is_empty() {
            for &idx in &indices {
                let b = lines[idx].box_rect;
                body_lefts.push(b.x as f32);
                body_rights.push(b.right() as f32);
            }
        }
        let body_count = body_lefts.len();
        let col_left = percentile_f32(body_lefts, 0.20);
        let col_right = if body_rights.len() <= 3 {
            body_rights.into_iter().fold(f32::MIN, f32::max)
        } else {
            percentile_f32(body_rights, 0.90)
        };
        let col_width = (col_right - col_left).max(1.0);
        let median_gap = if gaps.is_empty() {
            median_h * 0.25
        } else {
            let q = if gaps.len() >= 2 { 0.40 } else { 0.50 };
            percentile_f32(gaps, q)
        };
        stats.insert(
            rid,
            RegionGeometryStats {
                valid_count: indices.len(),
                body_count,
                median_h,
                col_left,
                col_right,
                col_width,
                median_gap,
            },
        );
    }
    stats
}

/// 纯文本启发式智能段落合并。
pub fn smart_merge_paragraphs_text(raw_multi_line: &str) -> MergedTextOutput {
    if raw_multi_line.is_empty() {
        return MergedTextOutput::default();
    }
    let lines: Vec<&str> = raw_multi_line
        .split('\n')
        .map(|s| s.strip_suffix('\r').unwrap_or(s))
        .collect();
    let mut map = vec![-1i32; lines.len()];
    if lines.len() <= 1 {
        if !trim_ocr_line(lines[0]).is_empty() {
            map[0] = 0;
        }
        return MergedTextOutput {
            text: raw_multi_line.to_string(),
            line_to_paragraph: map,
        };
    }

    let max_len = lines
        .iter()
        .filter(|l| !l.contains('\t'))
        .map(|l| l.chars().count())
        .max()
        .unwrap_or(0);

    let mut out = String::with_capacity(raw_multi_line.len());
    let mut pending_break = false;
    let mut paragraph = -1i32;
    let mut prev_raw_len = 0usize;
    let mut prev_had_tab = false;
    let mut prev_was_heading = false;

    for (i, &raw_line) in lines.iter().enumerate() {
        let cur = trim_ocr_line(raw_line);
        if cur.is_empty() {
            pending_break = !out.is_empty();
            prev_raw_len = 0;
            prev_had_tab = false;
            prev_was_heading = false;
            continue;
        }
        let cur_has_tab = raw_line.contains('\t');
        let cur_is_list = looks_like_list_or_heading(cur);
        let leading_spaces = raw_line.chars().take_while(|&c| c == ' ').count();
        let indented = leading_spaces >= 4 || cur.starts_with('\u{3000}');
        let displayed = if cur_has_tab || indented {
            raw_line
        } else {
            cur
        };

        if out.is_empty() || pending_break {
            if pending_break {
                out.push_str("\n\n");
            }
            paragraph += 1;
            out.push_str(displayed);
        } else if prev_had_tab || cur_has_tab || prev_was_heading {
            paragraph += 1;
            out.push('\n');
            out.push_str(displayed);
        } else {
            let prev_short_ended = out.chars().next_back().is_some_and(is_sentence_terminal_punct)
                && max_len >= 16
                && prev_raw_len * 100 < max_len * 68;
            if should_seamless_join_soft_wrapped_line(&out, cur, None, None) {
                out.push_str(cur);
            } else if cur_is_list || indented || prev_short_ended {
                paragraph += 1;
                out.push('\n');
                out.push_str(displayed);
            } else {
                append_smart_joined_segment(&mut out, cur);
            }
        }

        map[i] = paragraph;
        pending_break = false;
        prev_raw_len = cur.chars().count();
        prev_had_tab = cur_has_tab;
        prev_was_heading = cur.starts_with('#');
    }

    MergedTextOutput {
        text: out,
        line_to_paragraph: map,
    }
}

/// 2D 几何排版优先智能段落合并（无有效几何框时自动无缝回退纯文本启发式）。
pub fn smart_merge_paragraphs_with_layout(
    lines: &[OcrResult],
    explicit_blank_before: Option<&[bool]>,
) -> MergedTextOutput {
    if lines.is_empty() {
        return MergedTextOutput::default();
    }
    let valid_boxes = lines
        .iter()
        .filter(|l| !trim_ocr_line(&l.text).is_empty() && !l.box_rect.is_empty())
        .count();
    if valid_boxes < 2 {
        let mut joined = String::new();
        for (i, line) in lines.iter().enumerate() {
            if i > 0 {
                let blank = explicit_blank_before
                    .and_then(|v| v.get(i))
                    .copied()
                    .unwrap_or(false);
                joined.push_str(if blank { "\n\n" } else { "\n" });
            }
            joined.push_str(line.text.strip_suffix('\r').unwrap_or(&line.text));
        }
        let text_merged = smart_merge_paragraphs_text(&joined);
        let mut line_map = vec![-1i32; lines.len()];
        let mut phys_idx = 0usize;
        for (i, slot) in line_map.iter_mut().enumerate() {
            if i > 0
                && explicit_blank_before
                    .and_then(|v| v.get(i))
                    .copied()
                    .unwrap_or(false)
            {
                phys_idx += 1;
            }
            if let Some(&p) = text_merged.line_to_paragraph.get(phys_idx) {
                *slot = p;
            }
            phys_idx += 1;
        }
        return MergedTextOutput {
            text: text_merged.text,
            line_to_paragraph: line_map,
        };
    }

    let region_stats = analyze_region_geometries(lines);
    let mut map = vec![-1i32; lines.len()];
    let mut out = String::new();
    let mut paragraph = -1i32;
    let mut prev_idx: Option<usize> = None;
    let mut prev_had_tab = false;
    let mut prev_was_heading = false;

    for (i, line) in lines.iter().enumerate() {
        let raw_line = line.text.strip_suffix('\r').unwrap_or(&line.text);
        let cur = trim_ocr_line(raw_line);
        if cur.is_empty() {
            continue;
        }

        let cur_has_tab = raw_line.contains('\t');
        let cur_is_list = looks_like_list_or_heading(cur);
        let leading_spaces = raw_line.chars().take_while(|&c| c == ' ').count();
        let text_indented = leading_spaces >= 4 || cur.starts_with('\u{3000}');
        let displayed = if cur_has_tab || text_indented {
            raw_line
        } else {
            cur
        };

        let st = region_stats.get(&line.layout_region_id).copied();
        let cur_box = line.box_rect;
        let cur_has_box = !cur_box.is_empty();

        let mut cur_is_large_heading = false;
        let mut cur_is_centered_heading = false;
        if let Some(s) = st
            && cur_has_box
        {
            cur_is_large_heading = s.valid_count >= 2
                && s.col_width >= s.median_h * 4.0
                && (cur_box.height as f32) > s.median_h * 1.28;
            if s.body_count >= 3
                && s.col_width >= s.median_h * 8.0
                && (cur_box.width as f32) < s.col_width * 0.72
            {
                let left_margin = (cur_box.x as f32) - s.col_left;
                let right_margin = s.col_right - (cur_box.right() as f32);
                let sym_tol = (s.median_h * 1.5).max(s.col_width * 0.14);
                cur_is_centered_heading = left_margin >= s.median_h * 1.8
                    && right_margin >= s.median_h * 1.8
                    && (left_margin - right_margin).abs() <= sym_tol;
            }
        }
        let cur_is_heading =
            cur.starts_with('#') || cur_is_large_heading || cur_is_centered_heading;
        let explicit_blank = explicit_blank_before
            .and_then(|v| v.get(i))
            .copied()
            .unwrap_or(false);

        if out.is_empty() {
            paragraph += 1;
            out.push_str(displayed);
        } else if let Some(pidx) = prev_idx {
            let prev_line = &lines[pidx];
            let prev_box = prev_line.box_rect;
            let prev_has_box = !prev_box.is_empty();
            let cross_region = line.layout_region_id != prev_line.layout_region_id;

            let mut has_visual_gap = false;
            let mut geom_indent = false;
            let mut prev_short_geom = false;
            if !cross_region
                && let Some(s) = st
                && cur_has_box
                && prev_has_box
            {
                let dy = (cur_box.y - prev_box.bottom()) as f32;
                has_visual_gap = dy >= (s.median_gap * 2.15).max(s.median_h * 0.58)
                    && (dy - s.median_gap) >= 4.0f32.max(s.median_h * 0.28);
                if s.col_width >= s.median_h * 6.0 {
                    let cur_indent = (cur_box.x as f32) - s.col_left;
                    let step_indent = (cur_box.x - prev_box.x) as f32;
                    geom_indent = !cur_is_centered_heading
                        && cur_indent >= s.median_h * 1.35
                        && step_indent >= s.median_h * 0.85;
                    let prev_right_gap = s.col_right - (prev_box.right() as f32);
                    let prev_reached_edge =
                        prev_right_gap <= (s.median_h * 2.2).max(s.col_width * 0.18);
                    prev_short_geom = !prev_reached_edge
                        && out.chars().next_back().is_some_and(is_sentence_terminal_punct);
                }
            }

            if explicit_blank || cross_region || has_visual_gap {
                paragraph += 1;
                out.push_str("\n\n");
                out.push_str(displayed);
            } else if prev_had_tab || cur_has_tab || prev_was_heading || cur_is_heading {
                paragraph += 1;
                out.push('\n');
                out.push_str(displayed);
            } else if should_seamless_join_soft_wrapped_line(
                &out,
                cur,
                prev_has_box.then_some(&prev_box),
                cur_has_box.then_some(&cur_box),
            ) {
                out.push_str(cur);
            } else if cur_is_list || text_indented || geom_indent || prev_short_geom {
                paragraph += 1;
                out.push('\n');
                out.push_str(displayed);
            } else {
                append_smart_joined_segment(&mut out, cur);
            }
        }

        map[i] = paragraph;
        prev_idx = Some(i);
        prev_had_tab = cur_has_tab;
        prev_was_heading = cur_is_heading;
    }

    MergedTextOutput {
        text: out,
        line_to_paragraph: map,
    }
}

/// 按三档模式格式化纯文本并输出物理行映射。
pub fn format_text_for_line_break_mode(
    raw_multi_line: &str,
    mode: OcrLineBreakMode,
) -> MergedTextOutput {
    if raw_multi_line.is_empty() {
        return MergedTextOutput::default();
    }
    match mode {
        OcrLineBreakMode::Preserve => {
            let mut map = Vec::new();
            let mut row = 0i32;
            for seg in raw_multi_line.split('\n') {
                let s = seg.strip_suffix('\r').unwrap_or(seg);
                if s.is_empty() {
                    map.push(-1);
                } else {
                    map.push(row);
                    row += 1;
                }
            }
            MergedTextOutput {
                text: raw_multi_line.to_string(),
                line_to_paragraph: map,
            }
        }
        OcrLineBreakMode::SmartMerge => smart_merge_paragraphs_text(raw_multi_line),
        OcrLineBreakMode::SingleLine => {
            let mut out = String::with_capacity(raw_multi_line.len());
            let mut map = Vec::new();
            for seg in raw_multi_line.split('\n') {
                let cur = trim_ocr_line(seg);
                if cur.is_empty() {
                    map.push(-1);
                    continue;
                }
                map.push(0);
                if out.is_empty()
                    || should_seamless_join_soft_wrapped_line(&out, cur, None, None)
                {
                    out.push_str(cur);
                } else {
                    append_smart_joined_segment(&mut out, cur);
                }
            }
            MergedTextOutput {
                text: out,
                line_to_paragraph: map,
            }
        }
    }
}

/// 按三档模式格式化带 2D 几何信息的 OCR 行列表。
pub fn format_layout_for_line_break_mode(
    lines: &[OcrResult],
    mode: OcrLineBreakMode,
    explicit_blank_before: Option<&[bool]>,
) -> MergedTextOutput {
    if lines.is_empty() {
        return MergedTextOutput::default();
    }
    match mode {
        OcrLineBreakMode::SmartMerge => {
            smart_merge_paragraphs_with_layout(lines, explicit_blank_before)
        }
        OcrLineBreakMode::Preserve => {
            let mut out = String::new();
            let mut map = Vec::with_capacity(lines.len());
            let mut row = 0i32;
            for (i, line) in lines.iter().enumerate() {
                let s = line.text.strip_suffix('\r').unwrap_or(&line.text);
                if i > 0 {
                    let blank = explicit_blank_before
                        .and_then(|v| v.get(i))
                        .copied()
                        .unwrap_or(false);
                    out.push_str(if blank { "\r\n\r\n" } else { "\r\n" });
                }
                out.push_str(s);
                if s.is_empty() {
                    map.push(-1);
                } else {
                    map.push(row);
                    row += 1;
                }
            }
            MergedTextOutput {
                text: out,
                line_to_paragraph: map,
            }
        }
        OcrLineBreakMode::SingleLine => {
            let mut out = String::new();
            let mut map = vec![-1i32; lines.len()];
            for (i, line) in lines.iter().enumerate() {
                let cur = trim_ocr_line(&line.text);
                if cur.is_empty() {
                    continue;
                }
                map[i] = 0;
                if out.is_empty()
                    || should_seamless_join_soft_wrapped_line(&out, cur, None, None)
                {
                    out.push_str(cur);
                } else {
                    append_smart_joined_segment(&mut out, cur);
                }
            }
            MergedTextOutput {
                text: out,
                line_to_paragraph: map,
            }
        }
    }
}

/// 校验 `raw_text` 非空物理行是否与 `layout_lines` 逐一对齐，并输出每行前是否含显式空行。
pub fn align_raw_text_with_ocr_lines(
    raw_text: &str,
    layout_lines: &[OcrResult],
) -> Option<Vec<bool>> {
    if layout_lines.is_empty() {
        return None;
    }
    let mut explicit_blank = vec![false; layout_lines.len()];
    let mut matched_idx = 0usize;
    let mut saw_blank = false;

    for raw_seg in raw_text.split('\n') {
        let seg = raw_seg.strip_suffix('\r').unwrap_or(raw_seg);
        if trim_ocr_line(seg).is_empty() {
            saw_blank = true;
            continue;
        }
        while matched_idx < layout_lines.len()
            && trim_ocr_line(&layout_lines[matched_idx].text).is_empty()
        {
            matched_idx += 1;
        }
        if matched_idx >= layout_lines.len() || layout_lines[matched_idx].text != seg {
            return None;
        }
        explicit_blank[matched_idx] = saw_blank;
        matched_idx += 1;
        saw_blank = false;
    }

    while matched_idx < layout_lines.len()
        && trim_ocr_line(&layout_lines[matched_idx].text).is_empty()
    {
        matched_idx += 1;
    }
    if matched_idx == layout_lines.len() {
        Some(explicit_blank)
    } else {
        None
    }
}

/// 按来源与三档模式格式化待写入剪贴板的文本（非 `Body` 来源 100% 原样保留）。
pub fn format_ocr_text_for_clipboard(
    raw: &str,
    source: OcrTextSource,
    mode: OcrLineBreakMode,
    layout_lines: Option<&[OcrResult]>,
) -> String {
    if !is_ocr_body(raw, source) || mode == OcrLineBreakMode::Preserve {
        return raw.to_string();
    }
    if mode == OcrLineBreakMode::SmartMerge
        && let Some(lines) = layout_lines
        && let Some(explicit_blank) = align_raw_text_with_ocr_lines(raw, lines)
    {
        return smart_merge_paragraphs_with_layout(lines, Some(&explicit_blank)).text;
    }
    format_text_for_line_break_mode(raw, mode).text
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn three_line_break_modes_and_source_isolation() {
        let qr_raw = "WIFI:T:WPA;\nS:Office;\nP:Secret;;";
        // 二维码来源在 single_line 模式下也 100% 保持原样
        assert_eq!(
            format_ocr_text_for_clipboard(
                qr_raw,
                OcrTextSource::QrCode,
                OcrLineBreakMode::SingleLine,
                None
            ),
            qr_raw
        );

        let zh_body = "这是第一行正文内容\n这是同一段的续行\n\n- 列表项一";
        let smart = format_text_for_line_break_mode(zh_body, OcrLineBreakMode::SmartMerge);
        assert_eq!(smart.text, "这是第一行正文内容这是同一段的续行\n\n- 列表项一");
        assert_eq!(smart.line_to_paragraph, vec![0, 0, -1, 1]);

        let single = format_text_for_line_break_mode(
            "Hello\nworld\ninter-\nnational\n中文\n测试",
            OcrLineBreakMode::SingleLine,
        );
        assert_eq!(single.text, "Hello world international中文测试");

        let preserve = format_text_for_line_break_mode("A\nB", OcrLineBreakMode::Preserve);
        assert_eq!(preserve.text, "A\nB");
    }

    #[test]
    fn layout_2d_smart_merge_respects_paragraph_gap_and_region_boundary() {
        let lines = vec![
            OcrResult {
                text: "第一段上行文字".into(),
                box_rect: PixelRect::new(20, 10, 260, 20),
                layout_region_id: 0,
                ..Default::default()
            },
            OcrResult {
                text: "第一段续行文字".into(),
                box_rect: PixelRect::new(20, 34, 240, 20),
                layout_region_id: 0,
                ..Default::default()
            },
            OcrResult {
                text: "第二段起始文字".into(),
                box_rect: PixelRect::new(20, 76, 260, 20),
                layout_region_id: 0,
                ..Default::default()
            },
            OcrResult {
                text: "右栏独立段落".into(),
                box_rect: PixelRect::new(340, 10, 200, 20),
                layout_region_id: 1,
                ..Default::default()
            },
        ];
        let out = smart_merge_paragraphs_with_layout(&lines, None);
        assert_eq!(
            out.text,
            "第一段上行文字第一段续行文字\n\n第二段起始文字\n\n右栏独立段落"
        );
        assert_eq!(out.line_to_paragraph, vec![0, 0, 1, 2]);
    }
}

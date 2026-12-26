//! Issue `#463` OCR 文本工作台不可变底稿、行级多对多溯源、事务级 Undo/Redo、
//! 查找正则替换、译文对照与表格同步状态机（SSOT）。

use regex::Regex;

use crate::policy::paragraph_merge::{
    OcrLineBreakMode, OcrTextSource, align_raw_text_with_ocr_lines, format_layout_for_line_break_mode,
    format_text_for_line_break_mode,
};
use crate::policy::table::{OcrTableGrid, reconstruct_table};
use crate::types::{OcrResult, PixelRect};

/// 撤销栈最大深度。
pub const MAX_UNDO_DEPTH: usize = 64;

/// 文档逻辑行（携带原图多对多物理行溯源与段间空行语义，杜绝幽灵空行）。
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct DocumentRow {
    pub text: String,
    pub source_ocr_line_ids: Vec<i32>,
    pub paragraph_break_before: bool,
}

/// 事务级文档快照。
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct DocumentSnapshot {
    pub rows: Vec<DocumentRow>,
    pub merge_paragraphs: bool,
    pub preserve_raw_exact: bool,
}

/// 文档字符级光标/选区定位（`offset` 按 Unicode 标量值索引）。
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, PartialOrd, Ord)]
pub struct DocumentTextPos {
    pub line: i32,
    pub offset: usize,
}

impl DocumentTextPos {
    pub const fn new(line: i32, offset: usize) -> Self {
        Self { line, offset }
    }
    #[inline]
    pub const fn is_valid(self) -> bool {
        self.line >= 0
    }
}

/// 文档编辑操作结果。
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct DocumentEditOutcome {
    pub changed: bool,
    pub new_anchor: DocumentTextPos,
    pub new_caret: DocumentTextPos,
    pub first_affected_row: i32,
    pub last_affected_row: i32,
}

/// `#463` OCR 工作台右侧文本区「译文 / 原文」切换与防竞态缓存状态机。
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct OcrTextPaneTranslationState {
    pub showing_translated: bool,
    pub in_flight: bool,
    pub request_id: u64,
    pub original_snapshot: String,
    pub translated_text: String,
    pub target_lang_label: String,
}

impl OcrTextPaneTranslationState {
    pub fn reset(&mut self) {
        self.showing_translated = false;
        self.in_flight = false;
        self.request_id = self.request_id.wrapping_add(1);
        self.original_snapshot.clear();
        self.translated_text.clear();
        self.target_lang_label.clear();
    }

    pub fn has_fresh_cache_for(&self, current_original_utf8: &str) -> bool {
        !self.translated_text.is_empty()
            && !self.original_snapshot.is_empty()
            && self.original_snapshot == current_original_utf8
    }

    pub fn can_reuse_workbench_translation(
        current_original_utf8: &str,
        immutable_original_raw_utf8: &str,
        document_modified_from_original: bool,
        workbench_translated_text: &str,
    ) -> bool {
        if workbench_translated_text.is_empty() {
            return false;
        }
        if !document_modified_from_original {
            return true;
        }
        !immutable_original_raw_utf8.is_empty()
            && current_original_utf8 == immutable_original_raw_utf8
    }

    pub fn begin_request(&mut self, source_snapshot_utf8: impl Into<String>) -> u64 {
        self.in_flight = true;
        self.original_snapshot = source_snapshot_utf8.into();
        self.request_id = self.request_id.wrapping_add(1);
        self.request_id
    }

    #[inline]
    pub const fn is_current_request(&self, id: u64) -> bool {
        self.in_flight && id == self.request_id
    }

    pub fn complete_request(
        &mut self,
        id: u64,
        new_translated_text: impl Into<String>,
        new_target_lang_label: impl Into<String>,
    ) -> bool {
        if !self.is_current_request(id) {
            return false;
        }
        self.in_flight = false;
        let text = new_translated_text.into();
        if text.is_empty() {
            return false;
        }
        self.translated_text = text;
        self.target_lang_label = new_target_lang_label.into();
        self.showing_translated = true;
        true
    }

    pub fn fail_request(&mut self, id: u64) -> bool {
        if !self.is_current_request(id) {
            return false;
        }
        self.in_flight = false;
        true
    }
}

#[derive(Debug, Clone, Default)]
pub struct OcrWorkbenchDocument {
    original_ocr_lines: Vec<OcrResult>,
    original_raw_text: String,
    original_source: OcrTextSource,
    default_line_break_mode: OcrLineBreakMode,
    layout_aligned: bool,
    original_explicit_blank_before: Vec<bool>,
    original_table: OcrTableGrid,
    baseline_preserve_rows: Vec<DocumentRow>,
    baseline_merged_rows: Vec<DocumentRow>,

    rows: Vec<DocumentRow>,
    merge_paragraphs: bool,
    preserve_raw_exact: bool,
    undo_stack: Vec<DocumentSnapshot>,
    redo_stack: Vec<DocumentSnapshot>,
    cached_utf8: String,
    pub translation_pane: OcrTextPaneTranslationState,
}

fn is_space_like(ch: char) -> bool {
    matches!(ch, ' ' | '\t' | '\u{00A0}' | '\u{3000}')
}

fn is_cjk_ideograph_or_kana(ch: char) -> bool {
    let cp = ch as u32;
    (0x3400..=0x4DBF).contains(&cp)
        || (0x4E00..=0x9FFF).contains(&cp)
        || (0x3040..=0x30FF).contains(&cp)
        || (0xAC00..=0xD7AF).contains(&cp)
        || (0xF900..=0xFAFF).contains(&cp)
}

fn is_cjk_fullwidth_punct(ch: char) -> bool {
    let cp = ch as u32;
    (0x3001..=0x303F).contains(&cp)
        || (0xFF01..=0xFF0F).contains(&cp)
        || (0xFF1A..=0xFF20).contains(&cp)
        || (0xFF3B..=0xFF40).contains(&cp)
        || (0xFF5B..=0xFF65).contains(&cp)
        || matches!(ch, '—' | '–' | '…' | '“' | '”' | '‘' | '’' | '·' | '•')
}

fn collapse_segment_spaces_smart(seg: &str) -> String {
    let mut collapsed = String::with_capacity(seg.len());
    let mut in_space = true;
    for ch in seg.chars() {
        if is_space_like(ch) {
            if !in_space {
                collapsed.push(' ');
                in_space = true;
            }
        } else {
            collapsed.push(ch);
            in_space = false;
        }
    }
    if collapsed.ends_with(' ') {
        collapsed.pop();
    }
    let chars: Vec<char> = collapsed.chars().collect();
    if chars.len() < 3 {
        return collapsed;
    }
    let mut out = String::with_capacity(collapsed.len());
    for i in 0..chars.len() {
        if chars[i] == ' ' && !out.is_empty() && i + 1 < chars.len() {
            let prev = out.chars().next_back().unwrap();
            let next = chars[i + 1];
            let p_cjk = is_cjk_ideograph_or_kana(prev);
            let n_cjk = is_cjk_ideograph_or_kana(next);
            let p_p = is_cjk_fullwidth_punct(prev);
            let n_p = is_cjk_fullwidth_punct(next);
            if (p_cjk && n_cjk) || (p_cjk && n_p) || (p_p && n_cjk) || (p_p && n_p) {
                continue;
            }
        }
        out.push(chars[i]);
    }
    out
}

fn merge_sorted_unique_ids(a: &[i32], b: &[i32]) -> Vec<i32> {
    let mut out = Vec::with_capacity(a.len() + b.len());
    out.extend_from_slice(a);
    out.extend_from_slice(b);
    out.sort_unstable();
    out.dedup();
    out
}

fn char_to_byte_idx(s: &str, char_idx: usize) -> usize {
    s.char_indices()
        .nth(char_idx)
        .map(|(b, _)| b)
        .unwrap_or(s.len())
}

fn build_rows_from_merged(
    merged_text: &str,
    line_to_paragraph: &[i32],
    has_ocr_mapping: bool,
) -> Vec<DocumentRow> {
    let mut rows = Vec::new();
    if merged_text.is_empty() {
        return rows;
    }
    let mut pending_blank = false;
    for raw_seg in merged_text.split('\n') {
        let seg = raw_seg.strip_suffix('\r').unwrap_or(raw_seg);
        if seg.is_empty() {
            if !rows.is_empty() {
                pending_blank = true;
            }
        } else {
            rows.push(DocumentRow {
                text: seg.to_string(),
                source_ocr_line_ids: Vec::new(),
                paragraph_break_before: pending_blank,
            });
            pending_blank = false;
        }
    }
    if has_ocr_mapping {
        for (ocr_idx, &row_idx) in line_to_paragraph.iter().enumerate() {
            if row_idx >= 0 && (row_idx as usize) < rows.len() {
                rows[row_idx as usize]
                    .source_ocr_line_ids
                    .push(ocr_idx as i32);
            }
        }
    }
    rows
}

impl OcrWorkbenchDocument {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn is_blank_line(line: &str) -> bool {
        line.chars()
            .all(|c| matches!(c, ' ' | '\t' | '\r' | '\n' | '\u{00A0}' | '\u{3000}'))
    }

    /// 单行智能去多余空格（清理 CJK 误插空格、保护 `\t` 表格分列与代码缩进）。
    pub fn smart_collapse_spaces_in_line(line: &str, preserve_structured_indent: bool) -> String {
        let trimmed_end = line.trim_end_matches(|c: char| is_space_like(c) || c == '\r' || c == '\n');
        if trimmed_end.is_empty() {
            return String::new();
        }
        let lead_bytes: usize = trimmed_end
            .chars()
            .take_while(|&c| is_space_like(c))
            .map(char::len_utf8)
            .sum();
        let leading = &trimmed_end[..lead_bytes];
        let body = &trimmed_end[lead_bytes..];

        let mut preserved_indent = String::new();
        if !leading.is_empty() {
            let starts_tab = leading.starts_with('\t');
            let multi_indent = leading.chars().count() >= 2;
            if starts_tab || (multi_indent && preserve_structured_indent) {
                for ch in leading.chars() {
                    preserved_indent.push(if ch == '\t' { '\t' } else { ' ' });
                }
            }
        }

        if body.contains('\t') {
            let mut res = preserved_indent;
            for (idx, cell) in body.split('\t').enumerate() {
                if idx > 0 {
                    res.push('\t');
                }
                res.push_str(&collapse_segment_spaces_smart(cell));
            }
            return res;
        }
        format!("{preserved_indent}{}", collapse_segment_spaces_smart(body))
    }

    /// 纯函数正则查找替换（非法正则表达式安全返回原文并置 `ok = false`）。
    pub fn regex_replace_ocr_text(input: &str, pattern: &str, replacement: &str) -> (String, bool) {
        if pattern.is_empty() {
            return (input.to_string(), false);
        }
        match Regex::new(pattern) {
            Ok(re) => (re.replace_all(input, replacement).into_owned(), true),
            Err(_) => (input.to_string(), false),
        }
    }

    pub fn clear(&mut self) {
        *self = Self::default();
    }

    /// 载入新一轮识别结果，冻结不可变原始底稿并初始化工作台文档行与表格基线。
    pub fn load(
        &mut self,
        ocr_lines: Vec<OcrResult>,
        raw_text: String,
        source: OcrTextSource,
        default_mode: OcrLineBreakMode,
        initial_merge_paragraphs: bool,
    ) {
        self.clear();
        self.original_ocr_lines = ocr_lines;
        self.original_raw_text = raw_text;
        self.original_source = source;
        self.default_line_break_mode = default_mode;
        self.original_table = reconstruct_table(&self.original_ocr_lines);

        if let Some(blanks) =
            align_raw_text_with_ocr_lines(&self.original_raw_text, &self.original_ocr_lines)
        {
            self.layout_aligned = true;
            self.original_explicit_blank_before = blanks;
        }

        self.baseline_preserve_rows = self.build_baseline_rows(false);
        self.baseline_merged_rows = self.build_baseline_rows(true);

        self.merge_paragraphs = initial_merge_paragraphs;
        self.preserve_raw_exact = !initial_merge_paragraphs;
        self.rows = if initial_merge_paragraphs {
            self.baseline_merged_rows.clone()
        } else {
            self.baseline_preserve_rows.clone()
        };
        self.sync_serialized_cache();
    }

    fn build_baseline_rows(&self, merged: bool) -> Vec<DocumentRow> {
        let mode = if merged {
            OcrLineBreakMode::SmartMerge
        } else {
            OcrLineBreakMode::Preserve
        };
        if self.layout_aligned && !self.original_ocr_lines.is_empty() {
            let out = format_layout_for_line_break_mode(
                &self.original_ocr_lines,
                mode,
                Some(&self.original_explicit_blank_before),
            );
            build_rows_from_merged(&out.text, &out.line_to_paragraph, true)
        } else {
            let out = format_text_for_line_break_mode(&self.original_raw_text, mode);
            build_rows_from_merged(&out.text, &out.line_to_paragraph, false)
        }
    }

    fn capture_snapshot(&self) -> DocumentSnapshot {
        DocumentSnapshot {
            rows: self.rows.clone(),
            merge_paragraphs: self.merge_paragraphs,
            preserve_raw_exact: self.preserve_raw_exact,
        }
    }

    fn restore_snapshot(&mut self, snap: DocumentSnapshot) {
        self.rows = snap.rows;
        self.merge_paragraphs = snap.merge_paragraphs;
        self.preserve_raw_exact = snap.preserve_raw_exact;
        self.sync_serialized_cache();
    }

    fn push_undo_snapshot(&mut self) {
        let snap = self.capture_snapshot();
        if self.undo_stack.len() >= MAX_UNDO_DEPTH {
            self.undo_stack.remove(0);
        }
        self.undo_stack.push(snap);
        self.redo_stack.clear();
    }

    fn sync_serialized_cache(&mut self) {
        if self.preserve_raw_exact && !self.merge_paragraphs {
            self.cached_utf8 = self.original_raw_text.clone();
            return;
        }
        let mut out = String::new();
        for (i, row) in self.rows.iter().enumerate() {
            if i > 0 {
                out.push_str(if row.paragraph_break_before { "\n\n" } else { "\n" });
            }
            out.push_str(&row.text);
        }
        self.cached_utf8 = out;
    }

    /// 切换「保留换行 / 智能合并段落」（绝不污染不可变底稿）。
    pub fn set_merge_paragraphs(&mut self, enabled: bool) -> bool {
        if self.merge_paragraphs == enabled {
            return false;
        }
        self.push_undo_snapshot();
        self.merge_paragraphs = enabled;
        self.preserve_raw_exact = !enabled && !self.is_modified_from_original();
        self.rows = if enabled {
            self.baseline_merged_rows.clone()
        } else {
            self.baseline_preserve_rows.clone()
        };
        self.sync_serialized_cache();
        true
    }

    /// 去除空行并清除段间空行标志（无变化返回 `false` 且不入撤销栈）。
    pub fn strip_blank_lines(&mut self) -> bool {
        let mut next = Vec::with_capacity(self.rows.len());
        let mut changed = false;
        for row in &self.rows {
            if Self::is_blank_line(&row.text) {
                changed = true;
                continue;
            }
            let mut r = row.clone();
            if r.paragraph_break_before {
                r.paragraph_break_before = false;
                changed = true;
            }
            next.push(r);
        }
        if !changed {
            return false;
        }
        self.push_undo_snapshot();
        self.preserve_raw_exact = false;
        self.rows = next;
        self.sync_serialized_cache();
        true
    }

    /// 智能去多余空格（100% 保留行级溯源；无变化不入撤销栈）。
    pub fn collapse_extra_spaces(&mut self) -> bool {
        let mut next = self.rows.clone();
        let mut changed = false;
        for row in &mut next {
            let cleaned = Self::smart_collapse_spaces_in_line(&row.text, false);
            if cleaned != row.text {
                row.text = cleaned;
                changed = true;
            }
        }
        if !changed {
            return false;
        }
        self.push_undo_snapshot();
        self.preserve_raw_exact = false;
        self.rows = next;
        self.sync_serialized_cache();
        true
    }

    /// 逐行正则查找替换（支持替换产生拆行并继承父行溯源；正则非法或无变化不入撤销栈）。
    pub fn regex_replace(&mut self, pattern: &str, replacement: &str) -> (bool, bool) {
        if pattern.is_empty() {
            return (false, false);
        }
        let Ok(re) = Regex::new(pattern) else {
            return (false, false);
        };
        let mut next_rows = Vec::with_capacity(self.rows.len());
        let mut changed = false;
        for row in &self.rows {
            let replaced = re.replace_all(&row.text, replacement);
            if replaced.as_ref() != row.text {
                changed = true;
                for (sub_idx, part) in replaced.split('\n').enumerate() {
                    next_rows.push(DocumentRow {
                        text: part.strip_suffix('\r').unwrap_or(part).to_string(),
                        source_ocr_line_ids: row.source_ocr_line_ids.clone(),
                        paragraph_break_before: if sub_idx == 0 {
                            row.paragraph_break_before
                        } else {
                            false
                        },
                    });
                }
            } else {
                next_rows.push(row.clone());
            }
        }
        if !changed {
            return (false, true);
        }
        self.push_undo_snapshot();
        self.preserve_raw_exact = false;
        self.rows = next_rows;
        self.sync_serialized_cache();
        (true, true)
    }

    /// 在指定选区/光标处插入文本（支持多行拆行并继承父行溯源）。
    pub fn insert_text(
        &mut self,
        anchor: DocumentTextPos,
        caret: DocumentTextPos,
        text: &str,
    ) -> DocumentEditOutcome {
        if self.rows.is_empty() && text.is_empty() {
            return DocumentEditOutcome::default();
        }
        let (start, end) = if anchor <= caret {
            (anchor, caret)
        } else {
            (caret, anchor)
        };
        if !start.is_valid() || !end.is_valid() || (start.line as usize) >= self.rows.len() {
            return DocumentEditOutcome::default();
        }
        let s_row = start.line as usize;
        let e_row = (end.line as usize).min(self.rows.len() - 1);
        let s_byte = char_to_byte_idx(&self.rows[s_row].text, start.offset);
        let e_byte = char_to_byte_idx(&self.rows[e_row].text, end.offset);

        let prefix = self.rows[s_row].text[..s_byte].to_string();
        let suffix = self.rows[e_row].text[e_byte..].to_string();
        let mut combined_ids = Vec::new();
        for r in &self.rows[s_row..=e_row] {
            combined_ids = merge_sorted_unique_ids(&combined_ids, &r.source_ocr_line_ids);
        }
        let first_break = self.rows[s_row].paragraph_break_before;

        let combined = format!("{prefix}{text}{suffix}");
        let pieces: Vec<&str> = combined.split('\n').collect();
        let mut inserted_rows = Vec::with_capacity(pieces.len());
        for (idx, p) in pieces.iter().enumerate() {
            inserted_rows.push(DocumentRow {
                text: p.strip_suffix('\r').unwrap_or(p).to_string(),
                source_ocr_line_ids: combined_ids.clone(),
                paragraph_break_before: if idx == 0 { first_break } else { false },
            });
        }

        let insert_parts: Vec<&str> = text.split('\n').collect();
        let new_line = (s_row + insert_parts.len() - 1) as i32;
        let new_offset = if insert_parts.len() == 1 {
            prefix.chars().count() + insert_parts[0].chars().count()
        } else {
            insert_parts.last().unwrap().chars().count()
        };

        self.push_undo_snapshot();
        self.preserve_raw_exact = false;
        self.rows.splice(s_row..=e_row, inserted_rows);
        self.sync_serialized_cache();

        let pos = DocumentTextPos::new(new_line, new_offset);
        DocumentEditOutcome {
            changed: true,
            new_anchor: pos,
            new_caret: pos,
            first_affected_row: s_row as i32,
            last_affected_row: new_line,
        }
    }

    /// Backspace 删字 / 删选区 / 合并上一行（并行取 `source_ocr_line_ids` 去重并集）。
    pub fn delete_backward(
        &mut self,
        anchor: DocumentTextPos,
        caret: DocumentTextPos,
    ) -> DocumentEditOutcome {
        if anchor != caret {
            return self.insert_text(anchor, caret, "");
        }
        if !caret.is_valid() || (caret.line as usize) >= self.rows.len() {
            return DocumentEditOutcome::default();
        }
        let row_idx = caret.line as usize;
        if caret.offset > 0 {
            return self.insert_text(
                DocumentTextPos::new(caret.line, caret.offset - 1),
                caret,
                "",
            );
        }
        if row_idx == 0 {
            return DocumentEditOutcome::default();
        }
        let prev_len = self.rows[row_idx - 1].text.chars().count();
        self.insert_text(DocumentTextPos::new((row_idx - 1) as i32, prev_len), caret, "")
    }

    /// 删除闭区间 `[start_row, end_row]` 的整行（自动归一化顺序与边界钳制，入撤销栈）。
    pub fn delete_row_range(&mut self, start_row: i32, end_row: i32) -> DocumentEditOutcome {
        if self.rows.is_empty() {
            return DocumentEditOutcome::default();
        }
        let lo = start_row.min(end_row).clamp(0, (self.rows.len() - 1) as i32) as usize;
        let hi = start_row.max(end_row).clamp(0, (self.rows.len() - 1) as i32) as usize;
        self.push_undo_snapshot();
        self.preserve_raw_exact = false;
        self.rows.drain(lo..=hi);
        self.sync_serialized_cache();
        if self.rows.is_empty() {
            return DocumentEditOutcome {
                changed: true,
                new_anchor: DocumentTextPos::new(-1, 0),
                new_caret: DocumentTextPos::new(-1, 0),
                first_affected_row: -1,
                last_affected_row: -1,
            };
        }
        let next_row = lo.min(self.rows.len() - 1) as i32;
        let pos = DocumentTextPos::new(next_row, 0);
        DocumentEditOutcome {
            changed: true,
            new_anchor: pos,
            new_caret: pos,
            first_affected_row: next_row,
            last_affected_row: next_row,
        }
    }

    /// ROI 局部重识结果按原图坐标原位替换重叠行（入撤销栈可一键撤销）。
    pub fn apply_roi_re_recognize(
        &mut self,
        image_roi: PixelRect,
        roi_lines: &[OcrResult],
        roi_text: &str,
    ) -> DocumentEditOutcome {
        let mut replacement_texts: Vec<String> = roi_lines
            .iter()
            .map(|l| l.text.clone())
            .filter(|s| !s.trim().is_empty())
            .collect();
        if replacement_texts.is_empty() && !roi_text.trim().is_empty() {
            replacement_texts = roi_text
                .lines()
                .map(|s| s.trim().to_string())
                .filter(|s| !s.is_empty())
                .collect();
        }
        if replacement_texts.is_empty() {
            return DocumentEditOutcome::default();
        }

        let mut hit_rows: Vec<usize> = Vec::new();
        for (row_idx, row) in self.rows.iter().enumerate() {
            let overlaps = row.source_ocr_line_ids.iter().any(|&oid| {
                self.original_ocr_lines
                    .get(oid as usize)
                    .is_some_and(|ol| !ol.box_rect.intersect(image_roi).is_empty())
            });
            if overlaps {
                hit_rows.push(row_idx);
            }
        }

        self.push_undo_snapshot();
        self.preserve_raw_exact = false;
        let new_rows: Vec<DocumentRow> = replacement_texts
            .into_iter()
            .map(|t| DocumentRow {
                text: t,
                source_ocr_line_ids: Vec::new(),
                paragraph_break_before: false,
            })
            .collect();
        let inserted_count = new_rows.len();

        let insert_at = if let (Some(&first), Some(&last)) = (hit_rows.first(), hit_rows.last()) {
            self.rows.splice(first..=last, new_rows);
            first
        } else {
            let pos = self.rows.len();
            self.rows.extend(new_rows);
            pos
        };
        self.sync_serialized_cache();

        DocumentEditOutcome {
            changed: true,
            new_anchor: DocumentTextPos::new(insert_at as i32, 0),
            new_caret: DocumentTextPos::new((insert_at + inserted_count - 1) as i32, 0),
            first_affected_row: insert_at as i32,
            last_affected_row: (insert_at + inserted_count - 1) as i32,
        }
    }

    pub fn undo(&mut self) -> bool {
        let Some(prev) = self.undo_stack.pop() else {
            return false;
        };
        self.redo_stack.push(self.capture_snapshot());
        self.restore_snapshot(prev);
        true
    }

    pub fn redo(&mut self) -> bool {
        let Some(next) = self.redo_stack.pop() else {
            return false;
        };
        self.undo_stack.push(self.capture_snapshot());
        self.restore_snapshot(next);
        true
    }

    /// 还原为冻结的不可变原始识别底稿（入撤销栈以支持反悔）。
    pub fn restore_original(&mut self) -> bool {
        if !self.is_modified_from_original() {
            return false;
        }
        self.push_undo_snapshot();
        self.rows = if self.merge_paragraphs {
            self.baseline_merged_rows.clone()
        } else {
            self.baseline_preserve_rows.clone()
        };
        self.preserve_raw_exact = !self.merge_paragraphs;
        self.sync_serialized_cache();
        true
    }

    #[inline]
    pub fn can_undo(&self) -> bool {
        !self.undo_stack.is_empty()
    }

    #[inline]
    pub fn can_redo(&self) -> bool {
        !self.redo_stack.is_empty()
    }

    pub fn is_modified_from_original(&self) -> bool {
        let baseline = if self.merge_paragraphs {
            &self.baseline_merged_rows
        } else {
            &self.baseline_preserve_rows
        };
        self.rows != *baseline
    }

    pub fn rows(&self) -> &[DocumentRow] {
        &self.rows
    }

    pub fn text_utf8(&self) -> &str {
        &self.cached_utf8
    }

    pub fn original_raw_text_utf8(&self) -> &str {
        &self.original_raw_text
    }

    pub fn has_table(&self) -> bool {
        self.original_table.is_table
    }

    pub fn effective_table(&self) -> OcrTableGrid {
        self.original_table.clone()
    }

    pub fn text_rows_for_ocr_line(&self, ocr_line_id: i32) -> Vec<usize> {
        self.rows
            .iter()
            .enumerate()
            .filter(|(_, r)| r.source_ocr_line_ids.contains(&ocr_line_id))
            .map(|(i, _)| i)
            .collect()
    }

    pub fn ocr_lines_for_text_row(&self, text_row: usize) -> Vec<i32> {
        self.rows
            .get(text_row)
            .map(|r| r.source_ocr_line_ids.clone())
            .unwrap_or_default()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn issue_463_workbench_undo_redo_regex_and_translation_pane_guard() {
        let lines = vec![
            OcrResult::new("第一行  文字", 0.98, PixelRect::new(10, 10, 120, 20)),
            OcrResult::new("   ", 0.90, PixelRect::new(10, 35, 20, 20)),
            OcrResult::new("第二行 foo123", 0.96, PixelRect::new(10, 60, 140, 20)),
        ];
        let raw = "第一行  文字\n   \n第二行 foo123".to_string();
        let mut doc = OcrWorkbenchDocument::new();
        doc.load(
            lines,
            raw.clone(),
            OcrTextSource::Body,
            OcrLineBreakMode::Preserve,
            false,
        );

        assert!(doc.strip_blank_lines());
        assert_eq!(doc.rows().len(), 2);
        assert!(doc.collapse_extra_spaces());
        assert_eq!(doc.rows()[0].text, "第一行文字");

        // 非法正则安全拦截，不污染撤销栈
        let (changed_bad, valid_bad) = doc.regex_replace("[invalid", "X");
        assert!(!changed_bad);
        assert!(!valid_bad);

        // 合法正则替换 + 撤销/重做/还原不可变底稿
        let (changed_ok, valid_ok) = doc.regex_replace(r"foo(\d+)", "bar-$1");
        assert!(changed_ok && valid_ok);
        assert_eq!(doc.rows()[1].text, "第二行 bar-123");

        assert!(doc.undo());
        assert_eq!(doc.rows()[1].text, "第二行 foo123");
        assert!(doc.redo());
        assert_eq!(doc.rows()[1].text, "第二行 bar-123");
        assert!(doc.restore_original());
        assert_eq!(doc.text_utf8(), raw);

        // #463 译文对照竞态请求令牌防过期覆写
        let snap = doc.text_utf8().to_string();
        let id1 = doc.translation_pane.begin_request(snap.clone());
        let id2 = doc.translation_pane.begin_request(snap);
        assert!(!doc.translation_pane.complete_request(id1, "stale", "EN"));
        assert!(doc.translation_pane.complete_request(id2, "fresh translation", "EN"));
        assert!(doc.translation_pane.showing_translated);
        assert!(doc.translation_pane.has_fresh_cache_for(doc.text_utf8()));

        // ROI 局部重识原位替换 + 整行删除 + 撤销恢复
        let roi_out = doc.apply_roi_re_recognize(
            PixelRect::new(0, 0, 150, 30),
            &[OcrResult::new("局部重识结果", 0.99, PixelRect::new(10, 10, 100, 20))],
            "",
        );
        assert!(roi_out.changed);
        assert_eq!(doc.rows()[0].text, "局部重识结果");
        assert!(doc.undo());
        assert_eq!(doc.text_utf8(), raw);

        let del = doc.delete_row_range(0, 0);
        assert!(del.changed);
        assert_eq!(doc.rows().len(), 2);
        assert!(doc.undo());
        assert_eq!(doc.rows().len(), 3);
    }
}

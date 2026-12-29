//! Issue `#463` OCR 文本工作台不可变底稿、行级多对多溯源、事务级 Undo/Redo、
//! 查找正则替换、译文对照与表格同步状态机（SSOT）。

use std::collections::HashMap;

use regex::Regex;

use crate::policy::paragraph_merge::{
    OcrLineBreakMode, OcrTextSource, align_raw_text_with_ocr_lines, format_layout_for_line_break_mode,
    format_text_for_line_break_mode,
};
use crate::policy::table::{MIN_TABLE_COLS, MIN_TABLE_ROWS, OcrTableGrid, reconstruct_table};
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

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct CellProvenance {
    ocr_line_id: i32,
    tab_sub_index: i32,
}

impl Default for CellProvenance {
    fn default() -> Self {
        Self {
            ocr_line_id: -1,
            tab_sub_index: 0,
        }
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
    table_cell_provenance: Vec<Vec<CellProvenance>>,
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

fn split_tabs_trimmed(s: &str) -> Vec<String> {
    s.split('\t')
        .map(|part| part.trim_matches(|c: char| matches!(c, ' ' | '\r' | '\n')).to_string())
        .collect()
}

fn is_list_indent_body(body: &str) -> bool {
    let b = body.as_bytes();
    if b.len() >= 2 && matches!(b[0], b'-' | b'*' | b'+') && b[1] == b' ' {
        return true;
    }
    if body.starts_with("• ") || body.starts_with("· ") {
        return true;
    }
    let digits = body.bytes().take_while(|c| c.is_ascii_digit()).count();
    digits > 0
        && digits <= 4
        && b.get(digits).is_some_and(|&c| c == b'.' || c == b')')
        && b.get(digits + 1) == Some(&b' ')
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
            let list_indent = multi_indent && is_list_indent_body(body);
            if starts_tab || list_indent || (multi_indent && preserve_structured_indent) {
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
        self.index_original_table_provenance();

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

    /// 初始化独立纯文本文档（用于原/译双文档物理隔离，互不干扰撤销栈与行级溯源）。
    pub fn load_plain_text_document(&mut self, text: &str) {
        self.clear();
        self.original_raw_text = text.to_string();
        self.original_source = OcrTextSource::Translation;
        self.default_line_break_mode = OcrLineBreakMode::Preserve;
        self.baseline_preserve_rows = build_rows_from_merged(text, &[], false);
        self.baseline_merged_rows = self.build_baseline_rows(true);
        self.merge_paragraphs = false;
        self.preserve_raw_exact = true;
        self.rows = self.baseline_preserve_rows.clone();
        self.sync_serialized_cache();
    }

    fn build_baseline_rows(&self, merged: bool) -> Vec<DocumentRow> {
        let mode = if merged {
            if self.default_line_break_mode == OcrLineBreakMode::SingleLine {
                OcrLineBreakMode::SingleLine
            } else {
                OcrLineBreakMode::SmartMerge
            }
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

    fn index_original_table_provenance(&mut self) {
        self.table_cell_provenance.clear();
        if !self.original_table.is_table || self.original_table.cells.is_empty() {
            return;
        }
        struct SourceSeg {
            ocr_line_id: i32,
            tab_sub_index: i32,
            text: String,
            claimed: bool,
        }
        let mut segs: Vec<SourceSeg> = Vec::with_capacity(self.original_ocr_lines.len() * 2);
        for (i, ol) in self.original_ocr_lines.iter().enumerate() {
            let parts = split_tabs_trimmed(&ol.text);
            for (p, part) in parts.into_iter().enumerate() {
                if !part.is_empty() {
                    segs.push(SourceSeg {
                        ocr_line_id: i as i32,
                        tab_sub_index: p as i32,
                        text: part,
                        claimed: false,
                    });
                }
            }
        }
        let row_cnt = self.original_table.row_count.min(self.original_table.cells.len());
        let col_cnt = self.original_table.col_count;
        self.table_cell_provenance = vec![vec![CellProvenance::default(); col_cnt]; row_cnt];
        for r in 0..row_cnt {
            for c in 0..col_cnt {
                let Some(cell_text) = self.original_table.cells[r].get(c) else {
                    continue;
                };
                if cell_text.is_empty() {
                    continue;
                }
                let mut matched = segs.iter().position(|s| !s.claimed && s.text == *cell_text);
                if matched.is_none() {
                    matched = segs.iter().position(|s| {
                        !s.claimed
                            && (s.text.contains(cell_text.as_str())
                                || cell_text.contains(s.text.as_str()))
                    });
                }
                if let Some(m_idx) = matched {
                    segs[m_idx].claimed = true;
                    self.table_cell_provenance[r][c] = CellProvenance {
                        ocr_line_id: segs[m_idx].ocr_line_id,
                        tab_sub_index: segs[m_idx].tab_sub_index,
                    };
                }
            }
        }
    }

    fn has_multi_line_structured_indentation(&self) -> bool {
        let mut deep_count = 0usize;
        for r in &self.rows {
            let lead = r
                .text
                .chars()
                .take_while(|&c| matches!(c, ' ' | '\t'))
                .count();
            let total = r.text.chars().count();
            if lead >= 4 && lead < total {
                deep_count += 1;
                if deep_count >= 2 {
                    return true;
                }
            }
        }
        false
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

    /// 切换「保留换行 / 智能合并段落」（未编辑时复用 2D 几何合并基线；已编辑时保留用户修改合并并入撤销栈）。
    pub fn set_merge_paragraphs(&mut self, enabled: bool) -> bool {
        if self.merge_paragraphs == enabled {
            return false;
        }
        let edited = self.is_modified_from_original();
        self.push_undo_snapshot();
        if !edited {
            self.merge_paragraphs = enabled;
            self.preserve_raw_exact = !enabled;
            self.rows = if enabled {
                self.baseline_merged_rows.clone()
            } else {
                self.baseline_preserve_rows.clone()
            };
            self.sync_serialized_cache();
            return true;
        }
        if enabled {
            let effective_mode = if self.default_line_break_mode == OcrLineBreakMode::SingleLine {
                OcrLineBreakMode::SingleLine
            } else {
                OcrLineBreakMode::SmartMerge
            };
            let mut current_joined = String::new();
            let mut phys_line_to_row: Vec<Option<usize>> = Vec::with_capacity(self.rows.len() * 2);
            for (r, row) in self.rows.iter().enumerate() {
                if r > 0 {
                    if row.paragraph_break_before {
                        current_joined.push_str("\n\n");
                        phys_line_to_row.push(None);
                    } else {
                        current_joined.push('\n');
                    }
                }
                current_joined.push_str(&row.text);
                phys_line_to_row.push(Some(r));
            }
            let out = format_text_for_line_break_mode(&current_joined, effective_mode);
            let mut merged_rows = build_rows_from_merged(&out.text, &[], false);
            for (p, &target_row) in out.line_to_paragraph.iter().enumerate() {
                if target_row >= 0
                    && (target_row as usize) < merged_rows.len()
                    && let Some(Some(src_row)) = phys_line_to_row.get(p)
                {
                    let combined = merge_sorted_unique_ids(
                        &merged_rows[target_row as usize].source_ocr_line_ids,
                        &self.rows[*src_row].source_ocr_line_ids,
                    );
                    merged_rows[target_row as usize].source_ocr_line_ids = combined;
                }
            }
            self.rows = merged_rows;
            self.merge_paragraphs = true;
            self.preserve_raw_exact = false;
        } else {
            // 已编辑合并态切回保留换行：恢复底稿分行视图（Ctrl+Z 可立即退回切前编辑态）
            self.merge_paragraphs = false;
            self.preserve_raw_exact = true;
            self.rows = self.baseline_preserve_rows.clone();
        }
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

    /// 智能去多余空格（100% 保留行级溯源与代码/列表多行缩进；无变化不入撤销栈）。
    pub fn collapse_extra_spaces(&mut self) -> bool {
        let structured_indent = self.has_multi_line_structured_indentation();
        let mut next = self.rows.clone();
        let mut changed = false;
        for row in &mut next {
            let cleaned = Self::smart_collapse_spaces_in_line(&row.text, structured_indent);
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

    /// 使用统一 `regex::Regex` 引擎在文档行中查找所有非空匹配（返回 `(row_idx, byte_start, byte_end)`）。
    #[allow(clippy::result_unit_err)]
    pub fn find_regex_matches(
        &self,
        pattern: &str,
        case_insensitive: bool,
    ) -> Result<Vec<(usize, usize, usize)>, ()> {
        if pattern.is_empty() {
            return Ok(Vec::new());
        }
        let eff_pat = if case_insensitive && !pattern.starts_with("(?") {
            format!("(?i){pattern}")
        } else {
            pattern.to_string()
        };
        let re = Regex::new(&eff_pat).map_err(|_| ())?;
        let mut spans = Vec::new();
        for (row_idx, row) in self.rows.iter().enumerate() {
            for m in re.find_iter(&row.text) {
                if m.start() < m.end() {
                    spans.push((row_idx, m.start(), m.end()));
                }
            }
        }
        Ok(spans)
    }

    /// 单处匹配替换（正则模式支持 `$1`/`$2`/`$0` 捕获组展开，与全文正则替换 100% 共用 `regex::Regex`）。
    #[allow(clippy::too_many_arguments)]
    pub fn replace_single_match(
        &mut self,
        row_idx: usize,
        byte_start: usize,
        byte_end: usize,
        pattern: &str,
        replacement: &str,
        regex_mode: bool,
        case_insensitive: bool,
    ) -> DocumentEditOutcome {
        let Some(row) = self.rows.get(row_idx) else {
            return DocumentEditOutcome::default();
        };
        if byte_start >= byte_end
            || byte_end > row.text.len()
            || !row.text.is_char_boundary(byte_start)
            || !row.text.is_char_boundary(byte_end)
        {
            return DocumentEditOutcome::default();
        }
        let slice = &row.text[byte_start..byte_end];
        let expanded = if regex_mode && !pattern.is_empty() {
            let eff_pat = if case_insensitive && !pattern.starts_with("(?") {
                format!("(?i){pattern}")
            } else {
                pattern.to_string()
            };
            match Regex::new(&eff_pat) {
                Ok(re) => re.replace(slice, replacement).into_owned(),
                Err(_) => replacement.to_string(),
            }
        } else {
            replacement.to_string()
        };
        let c0 = row.text[..byte_start].chars().count();
        let c1 = row.text[..byte_end].chars().count();
        self.insert_text(
            DocumentTextPos::new(row_idx as i32, c0),
            DocumentTextPos::new(row_idx as i32, c1),
            &expanded,
        )
    }

    /// 用 AI / VLM 识图文本替换当前工作台文档（可一键 `Ctrl+Z` 撤销，保留段间空行语义）。
    pub fn replace_with_ai_text(&mut self, ai_text: &str) -> bool {
        let trimmed = ai_text.trim();
        if trimmed.is_empty() {
            return false;
        }
        let next_rows = build_rows_from_merged(trimmed, &[], false);
        if next_rows.is_empty() {
            return false;
        }
        self.push_undo_snapshot();
        self.preserve_raw_exact = false;
        self.rows = next_rows;
        self.sync_serialized_cache();
        true
    }

    /// 逐行原地更新简繁转换结果（行数一致时 100% 保留每行 `source_ocr_line_ids` 与 `paragraph_break_before`）。
    pub fn convert_rows_preserving_provenance(&mut self, converted_rows: Vec<String>) -> bool {
        if converted_rows.len() != self.rows.len() || self.rows.is_empty() {
            return false;
        }
        let mut changed = false;
        let mut next = self.rows.clone();
        for (row, new_text) in next.iter_mut().zip(converted_rows) {
            if row.text != new_text {
                row.text = new_text;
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

    /// 在指定选区/光标处插入文本（支持空文档起写、多行拆行并继承父行溯源）。
    pub fn insert_text(
        &mut self,
        anchor: DocumentTextPos,
        caret: DocumentTextPos,
        text: &str,
    ) -> DocumentEditOutcome {
        if self.rows.is_empty() {
            if text.is_empty() {
                return DocumentEditOutcome::default();
            }
            let pieces: Vec<&str> = text.split('\n').collect();
            let inserted_rows: Vec<DocumentRow> = pieces
                .iter()
                .map(|p| DocumentRow {
                    text: p.strip_suffix('\r').unwrap_or(p).to_string(),
                    source_ocr_line_ids: Vec::new(),
                    paragraph_break_before: false,
                })
                .collect();
            let new_line = (inserted_rows.len() - 1) as i32;
            let new_offset = inserted_rows.last().map_or(0, |r| r.text.chars().count());
            self.push_undo_snapshot();
            self.preserve_raw_exact = false;
            self.rows = inserted_rows;
            self.sync_serialized_cache();
            let pos = DocumentTextPos::new(new_line, new_offset);
            return DocumentEditOutcome {
                changed: true,
                new_anchor: pos,
                new_caret: pos,
                first_affected_row: 0,
                last_affected_row: new_line,
            };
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

    /// ROI 局部重识结果按 0.35 重叠阈值原位替换（保留 `source_ocr_line_ids`）或按原图 Y 坐标有序插入（入撤销栈）。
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

        // 1. 按 0.35 面积重叠或中心落入 ROI 且横向重叠 >= 0.35 识别关联的原图 OCR 行
        let mut overlapping_ocr_ids: Vec<i32> = Vec::new();
        let roi_cy = (image_roi.y as f32) + (image_roi.height as f32) * 0.5;
        for (i, ol) in self.original_ocr_lines.iter().enumerate() {
            let b = ol.box_rect;
            if b.width <= 0 || b.height <= 0 {
                continue;
            }
            let inter = b.intersect(image_roi);
            if inter.is_empty() {
                continue;
            }
            let box_area = ((b.width as i64) * (b.height as i64)).max(1) as f32;
            let inter_area = ((inter.width as i64) * (inter.height as i64)).max(0) as f32;
            let area_overlap = inter_area / box_area;
            let b_cy = (b.y as f32) + (b.height as f32) * 0.5;
            let center_in_roi_y =
                b_cy >= (image_roi.y as f32) && b_cy <= ((image_roi.y + image_roi.height) as f32);
            let horiz_ratio = (inter.width as f32) / (b.width.max(1) as f32);
            if area_overlap >= 0.35 || (center_in_roi_y && horiz_ratio >= 0.35) {
                overlapping_ocr_ids.push(i as i32);
            }
        }

        let mut first_hit: Option<usize> = None;
        let mut last_hit: Option<usize> = None;
        for &oid in &overlapping_ocr_ids {
            for r in self.text_rows_for_ocr_line(oid) {
                first_hit = Some(first_hit.map_or(r, |cur| cur.min(r)));
                last_hit = Some(last_hit.map_or(r, |cur| cur.max(r)));
            }
        }

        self.push_undo_snapshot();
        self.preserve_raw_exact = false;

        let rep_len = replacement_texts.len();
        let mut new_rows: Vec<DocumentRow> = replacement_texts
            .into_iter()
            .enumerate()
            .map(|(i, t)| {
                let ids = if overlapping_ocr_ids.is_empty() {
                    Vec::new()
                } else if rep_len == overlapping_ocr_ids.len() {
                    vec![overlapping_ocr_ids[i]]
                } else {
                    overlapping_ocr_ids.clone()
                };
                DocumentRow {
                    text: t,
                    source_ocr_line_ids: ids,
                    paragraph_break_before: false,
                }
            })
            .collect();
        let inserted_count = new_rows.len();

        let insert_at = if let (Some(first), Some(last)) = (first_hit, last_hit)
            && first <= last
            && last < self.rows.len()
        {
            let keep_break = self.rows[first].paragraph_break_before;
            new_rows[0].paragraph_break_before = keep_break;
            self.rows.splice(first..=last, new_rows);
            first
        } else {
            // 无重叠行时，按原图纵向中心 Y 序找到有序插入点（绝不盲目追加至末尾）
            let mut pos = self.rows.len();
            for (r, row) in self.rows.iter().enumerate() {
                let mut row_top_cy: Option<f32> = None;
                for &oid in &row.source_ocr_line_ids {
                    if let Some(ol) = self.original_ocr_lines.get(oid as usize)
                        && ol.box_rect.height > 0
                    {
                        let cy = (ol.box_rect.y as f32) + (ol.box_rect.height as f32) * 0.5;
                        row_top_cy = Some(row_top_cy.map_or(cy, |cur| cur.min(cy)));
                    }
                }
                if let Some(cy) = row_top_cy
                    && cy > roi_cy
                {
                    pos = r;
                    break;
                }
            }
            self.rows.splice(pos..pos, new_rows);
            pos
        };
        self.sync_serialized_cache();

        let end_row = insert_at + inserted_count - 1;
        let end_col = self.rows[end_row].text.chars().count();
        DocumentEditOutcome {
            changed: true,
            new_anchor: DocumentTextPos::new(insert_at as i32, 0),
            new_caret: DocumentTextPos::new(end_row as i32, end_col),
            first_affected_row: insert_at as i32,
            last_affected_row: end_row as i32,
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
        if !self.can_restore_original() {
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

    pub fn can_restore_original(&self) -> bool {
        if self.original_raw_text.is_empty() && self.original_ocr_lines.is_empty() {
            return false;
        }
        self.is_modified_from_original()
    }

    #[inline]
    pub fn default_line_break_mode(&self) -> OcrLineBreakMode {
        self.default_line_break_mode
    }

    #[inline]
    pub fn is_merge_paragraphs(&self) -> bool {
        self.merge_paragraphs
    }

    #[inline]
    pub fn original_source(&self) -> OcrTextSource {
        self.original_source
    }

    #[inline]
    pub fn has_original_content(&self) -> bool {
        !self.original_raw_text.is_empty() || !self.original_ocr_lines.is_empty()
    }

    pub fn is_modified_from_original(&self) -> bool {
        if self.preserve_raw_exact && !self.merge_paragraphs {
            return false;
        }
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

    /// 实时同步用户文本编辑到重建表格单元格（无编辑时 0 开销直接复用原始表格）。
    pub fn effective_table(&self) -> OcrTableGrid {
        if !self.original_table.is_table {
            return OcrTableGrid::default();
        }
        if !self.is_modified_from_original() {
            return self.original_table.clone();
        }

        let mut ocr_to_rows: HashMap<i32, Vec<usize>> = HashMap::new();
        for (r, row) in self.rows.iter().enumerate() {
            for &oid in &row.source_ocr_line_ids {
                ocr_to_rows.entry(oid).or_default().push(r);
            }
        }

        let resolve_updated = |ocr_id: i32| -> Option<String> {
            let row_indices = ocr_to_rows.get(&ocr_id)?;
            if row_indices.is_empty() {
                return None;
            }
            if row_indices.len() == 1 {
                let doc_row = &self.rows[row_indices[0]];
                if doc_row.source_ocr_line_ids.len() == 1 {
                    return Some(doc_row.text.clone());
                }
                let parts = split_tabs_trimmed(&doc_row.text);
                if let Some(pos) = doc_row.source_ocr_line_ids.iter().position(|&id| id == ocr_id)
                    && let Some(part) = parts.get(pos)
                {
                    return Some(part.clone());
                }
                return Some(doc_row.text.clone());
            }
            let mut combined = String::new();
            for &r_idx in row_indices {
                let t = &self.rows[r_idx].text;
                if !combined.is_empty() && !t.is_empty() {
                    combined.push(' ');
                }
                combined.push_str(t);
            }
            Some(combined)
        };

        let row_cnt = self.original_table.row_count.min(self.original_table.cells.len());
        let col_cnt = self.original_table.col_count;
        let mut synced = OcrTableGrid {
            is_table: true,
            row_count: 0,
            col_count: col_cnt,
            cells: Vec::with_capacity(row_cnt),
        };

        for r in 0..row_cnt {
            let mut row_cells = self.original_table.cells[r].clone();
            let mut row_had_tracked = false;
            let mut row_has_surviving = false;
            for c in 0..col_cnt {
                let Some(&prov) = self
                    .table_cell_provenance
                    .get(r)
                    .and_then(|pr| pr.get(c))
                else {
                    continue;
                };
                if prov.ocr_line_id < 0
                    || (prov.ocr_line_id as usize) >= self.original_ocr_lines.len()
                {
                    continue;
                }
                row_had_tracked = true;
                let Some(latest_line) = resolve_updated(prov.ocr_line_id) else {
                    if let Some(slot) = row_cells.get_mut(c) {
                        slot.clear();
                    }
                    continue;
                };
                row_has_surviving = true;
                let orig_parts =
                    split_tabs_trimmed(&self.original_ocr_lines[prov.ocr_line_id as usize].text);
                let latest_parts = split_tabs_trimmed(&latest_line);
                if let Some(slot) = row_cells.get_mut(c) {
                    if orig_parts.len() <= 1 {
                        *slot = latest_parts.first().cloned().unwrap_or_default();
                    } else if prov.tab_sub_index >= 0
                        && (prov.tab_sub_index as usize) < latest_parts.len()
                    {
                        *slot = latest_parts[prov.tab_sub_index as usize].clone();
                    } else if latest_parts.len() == 1 && prov.tab_sub_index == 0 {
                        *slot = latest_parts[0].clone();
                    }
                }
            }
            if row_had_tracked && !row_has_surviving {
                continue;
            }
            synced.cells.push(row_cells);
        }

        synced.row_count = synced.cells.len();
        if synced.row_count < MIN_TABLE_ROWS || synced.col_count < MIN_TABLE_COLS {
            return self.original_table.clone();
        }
        synced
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

    #[test]
    fn phase4_parity_table_sync_merge_preserve_roi_provenance_indent_and_regex_capture() {
        // 1. 表格动态同步 + 合并段落保留编辑 + 单处正则 $1 捕获替换
        let lines = vec![
            OcrResult::new("Item", 0.99, PixelRect::new(10, 10, 80, 20)),
            OcrResult::new("Price", 0.99, PixelRect::new(160, 10, 80, 20)),
            OcrResult::new("Apple", 0.99, PixelRect::new(10, 50, 80, 20)),
            OcrResult::new("10.5", 0.99, PixelRect::new(160, 50, 80, 20)),
        ];
        let raw = "Item\nPrice\nApple\n10.5".to_string();
        let mut doc = OcrWorkbenchDocument::new();
        doc.load(lines, raw, OcrTextSource::Body, OcrLineBreakMode::Preserve, false);
        assert!(doc.has_table());
        assert!(!doc.can_restore_original());

        // 编辑 "Apple" -> "Mango"：effective_table() 必须实时反映 "Mango"
        let out = doc.insert_text(
            DocumentTextPos::new(2, 0),
            DocumentTextPos::new(2, 5),
            "Mango",
        );
        assert!(out.changed);
        assert!(doc.can_restore_original());
        let tbl = doc.effective_table();
        assert_eq!(tbl.cells[1][0], "Mango");

        // 切换合并段落保留用户编辑 "Mango"
        assert!(doc.set_merge_paragraphs(true));
        assert!(doc.text_utf8().contains("Mango"));

        // 2. ROI 0.35 重叠原位替换保留 source_ocr_line_ids，无重叠按 Y 序插入
        assert!(doc.undo()); // 回到分行态
        let roi_hit = doc.apply_roi_re_recognize(
            PixelRect::new(5, 45, 90, 30),
            &[OcrResult::new("Peach", 0.99, PixelRect::new(10, 50, 80, 20))],
            "",
        );
        assert!(roi_hit.changed);
        assert_eq!(doc.rows()[2].text, "Peach");
        assert_eq!(doc.rows()[2].source_ocr_line_ids, vec![2]);

        let roi_mid = doc.apply_roi_re_recognize(
            PixelRect::new(300, 28, 60, 14),
            &[OcrResult::new("MidRow", 0.99, PixelRect::new(300, 28, 60, 14))],
            "",
        );
        assert!(roi_mid.changed);
        assert_eq!(roi_mid.first_affected_row, 2); // 插入在 Y=20 (row 0,1) 与 Y=60 (row 2,3) 之间
        assert_eq!(doc.rows()[2].text, "MidRow");

        // 3. 单处正则 $1 捕获组替换与统一正则查找
        let matches = doc.find_regex_matches(r"(\d+)\.(\d+)", true).unwrap();
        assert_eq!(matches.len(), 1);
        let (r, b0, b1) = matches[0];
        let rep = doc.replace_single_match(r, b0, b1, r"(\d+)\.(\d+)", "$2-$1", true, true);
        assert!(rep.changed);
        assert_eq!(doc.rows()[r].text, "5-10");

        // 4. 智能去空格保留多行代码缩进
        let code_lines = vec![
            OcrResult::new("    fn  main() {", 0.99, PixelRect::new(10, 10, 200, 20)),
            OcrResult::new("        let  x = 1;", 0.99, PixelRect::new(10, 36, 200, 20)),
        ];
        let mut code_doc = OcrWorkbenchDocument::new();
        code_doc.load(
            code_lines,
            "    fn  main() {\n        let  x = 1;".to_string(),
            OcrTextSource::Body,
            OcrLineBreakMode::Preserve,
            false,
        );
        assert!(code_doc.collapse_extra_spaces());
        assert_eq!(code_doc.rows()[0].text, "    fn main() {");
        assert_eq!(code_doc.rows()[1].text, "        let x = 1;");
    }
}

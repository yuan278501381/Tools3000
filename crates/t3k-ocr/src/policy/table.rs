//! OCR 表格行列聚类与 TSV / GFM Markdown / HTML / CF_HTML / RFC 4180 CSV 重建引擎（SSOT）。

use serde::{Deserialize, Serialize};

use crate::types::{OcrResult, PixelRect, build_proportional_char_boxes};

pub const MIN_TABLE_ROWS: usize = 2;
pub const MIN_TABLE_COLS: usize = 2;
pub const MIN_MULTI_COL_ROWS: usize = 2;

/// 重建完成的二维表格网格。
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OcrTableGrid {
    pub is_table: bool,
    pub row_count: usize,
    pub col_count: usize,
    pub cells: Vec<Vec<String>>,
}

impl OcrTableGrid {
    /// 序列化为制表符分隔纯文本（TSV）。
    pub fn to_tsv(&self, line_ending: &str) -> String {
        if !self.is_table || self.cells.is_empty() || self.col_count == 0 {
            return String::new();
        }
        let mut out = String::new();
        for (r, row) in self.cells.iter().enumerate() {
            if r > 0 {
                out.push_str(line_ending);
            }
            for c in 0..self.col_count {
                if c > 0 {
                    out.push('\t');
                }
                if let Some(cell) = row.get(c) {
                    out.push_str(&sanitize_tsv_cell(cell));
                }
            }
        }
        out
    }

    /// 序列化为语义纯净、带 HTML 实体转义的 `<table>...</table>` 片段。
    pub fn to_html_table(&self) -> String {
        if !self.is_table || self.cells.is_empty() || self.col_count == 0 {
            return String::new();
        }
        let mut html = String::from(
            "<table border=\"1\" cellspacing=\"0\" cellpadding=\"4\" style=\"border-collapse:collapse;\"><tbody>",
        );
        for row in &self.cells {
            html.push_str("<tr>");
            for c in 0..self.col_count {
                html.push_str("<td>");
                if let Some(cell) = row.get(c) {
                    html.push_str(&escape_html(&sanitize_tsv_cell(cell)));
                }
                html.push_str("</td>");
            }
            html.push_str("</tr>");
        }
        html.push_str("</tbody></table>");
        html
    }

    /// 序列化为 GFM 标准 Markdown 表格（管道符转义为 `\|`，换行转为空格）。
    pub fn to_markdown(&self) -> String {
        if !self.is_table || self.cells.is_empty() || self.col_count == 0 {
            return String::new();
        }
        let mut out = String::new();
        let append_row = |buf: &mut String, row: &[String], cols: usize| {
            buf.push('|');
            for c in 0..cols {
                buf.push(' ');
                if let Some(cell) = row.get(c) {
                    buf.push_str(&escape_markdown_cell(cell));
                }
                buf.push_str(" |");
            }
        };
        append_row(&mut out, &self.cells[0], self.col_count);
        out.push('\n');
        out.push('|');
        for _ in 0..self.col_count {
            out.push_str(" --- |");
        }
        for row in &self.cells[1..] {
            out.push('\n');
            append_row(&mut out, row, self.col_count);
        }
        out
    }

    /// 序列化为严格 RFC 4180 CSV（可选前导 UTF-8 BOM 以兼容 Windows Excel 双击直开）。
    pub fn to_csv(&self, with_utf8_bom: bool) -> String {
        if !self.is_table || self.cells.is_empty() || self.col_count == 0 {
            return String::new();
        }
        let mut out = String::new();
        if with_utf8_bom {
            out.push('\u{FEFF}');
        }
        for (r, row) in self.cells.iter().enumerate() {
            if r > 0 {
                out.push_str("\r\n");
            }
            for c in 0..self.col_count {
                if c > 0 {
                    out.push(',');
                }
                if let Some(cell) = row.get(c) {
                    out.push_str(&escape_csv_cell(cell));
                }
            }
        }
        out
    }
}

/// HTML 特殊字符安全转义（`&`, `<`, `>`, `"`, `'`）。
pub fn escape_html(text: &str) -> String {
    let mut out = String::with_capacity(text.len() + 16);
    for ch in text.chars() {
        match ch {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&#39;"),
            _ => out.push(ch),
        }
    }
    out
}

/// 将 HTML 片段封装为标准 Windows `CF_HTML` (`HTML Format`) 剪贴板字节流（精确 10 位字节偏移头）。
pub fn build_cf_html_clipboard_payload(html_fragment: &str) -> String {
    let header_len =
        "Version:0.9\r\nStartHTML:0000000000\r\nEndHTML:0000000000\r\nStartFragment:0000000000\r\nEndFragment:0000000000\r\n"
            .len();
    const DOC_PREFIX: &str = "<html>\r\n<body>\r\n<!--StartFragment-->";
    const DOC_SUFFIX: &str = "<!--EndFragment-->\r\n</body>\r\n</html>";
    let start_html = header_len;
    let start_fragment = start_html + DOC_PREFIX.len();
    let end_fragment = start_fragment + html_fragment.len();
    let end_html = end_fragment + DOC_SUFFIX.len();
    format!(
        "Version:0.9\r\nStartHTML:{start_html:010}\r\nEndHTML:{end_html:010}\r\nStartFragment:{start_fragment:010}\r\nEndFragment:{end_fragment:010}\r\n{DOC_PREFIX}{html_fragment}{DOC_SUFFIX}"
    )
}

fn sanitize_tsv_cell(sv: &str) -> String {
    let mut out = String::with_capacity(sv.len());
    for ch in sv.chars() {
        if matches!(ch, '\t' | '\r' | '\n') {
            if !out.ends_with(' ') {
                out.push(' ');
            }
        } else {
            out.push(ch);
        }
    }
    let mut trimmed = out.trim().to_string();
    let bytes = trimmed.as_bytes();
    if bytes.len() >= 3
        && bytes[bytes.len() - 2] == b' '
        && matches!(bytes[bytes.len() - 1], b',' | b'.' | b'|' | b'_')
    {
        trimmed.truncate(trimmed.len() - 2);
        trimmed = trimmed.trim().to_string();
    }
    trimmed
}

fn is_pure_separator_noise(sv: &str) -> bool {
    sv.chars().all(|ch| {
        matches!(
            ch,
            ' ' | '\t'
                | ','
                | '.'
                | '-'
                | '_'
                | '|'
                | ':'
                | ';'
                | '\''
                | '`'
                | '·'
                | '、'
                | '。'
        )
    })
}

fn escape_markdown_cell(sv: &str) -> String {
    let mut flat = String::with_capacity(sv.len() + 8);
    let mut prev_space = false;
    for ch in sv.chars() {
        if matches!(ch, '\r' | '\n' | '\t') {
            if !flat.is_empty() && !prev_space {
                flat.push(' ');
                prev_space = true;
            }
        } else {
            flat.push(ch);
            prev_space = ch == ' ';
        }
    }
    let trimmed = flat.trim();
    let mut out = String::with_capacity(trimmed.len() + 4);
    for ch in trimmed.chars() {
        if ch == '|' {
            out.push_str("\\|");
        } else {
            out.push(ch);
        }
    }
    out
}

fn escape_csv_cell(sv: &str) -> String {
    if !sv.contains([',', '"', '\r', '\n']) {
        return sv.to_string();
    }
    let mut out = String::with_capacity(sv.len() + 6);
    out.push('"');
    for ch in sv.chars() {
        if ch == '"' {
            out.push_str("\"\"");
        } else {
            out.push(ch);
        }
    }
    out.push('"');
    out
}

#[derive(Debug, Clone)]
struct CellToken {
    text: String,
    box_rect: PixelRect,
}

impl CellToken {
    #[inline]
    fn left(&self) -> f32 {
        self.box_rect.x as f32
    }
    #[inline]
    fn right(&self) -> f32 {
        (self.box_rect.x + self.box_rect.width.max(1)) as f32
    }
    #[inline]
    fn cx(&self) -> f32 {
        self.box_rect.x as f32 + (self.box_rect.width.max(1) as f32) * 0.5
    }
    #[inline]
    fn cy(&self) -> f32 {
        self.box_rect.y as f32 + (self.box_rect.height.max(1) as f32) * 0.5
    }
    #[inline]
    fn h(&self) -> f32 {
        self.box_rect.height.max(1) as f32
    }
}

fn expand_blocks_to_cell_tokens(blocks: &[OcrResult]) -> Vec<CellToken> {
    let mut tokens = Vec::with_capacity(blocks.len() * 2);
    for blk in blocks {
        if blk.text.is_empty() {
            continue;
        }
        if !blk.text.contains('\t') {
            let cleaned = sanitize_tsv_cell(&blk.text);
            if !cleaned.is_empty() && !is_pure_separator_noise(&cleaned) {
                let safe_box = PixelRect::new(
                    blk.box_rect.x,
                    blk.box_rect.y,
                    blk.box_rect.width.max(1),
                    if blk.box_rect.height > 0 {
                        blk.box_rect.height
                    } else {
                        16
                    },
                );
                tokens.push(CellToken {
                    text: cleaned,
                    box_rect: safe_box,
                });
            }
            continue;
        }

        let chars: Vec<char> = blk.text.chars().collect();
        let cboxes = if blk.char_boxes.len() == chars.len() {
            blk.char_boxes.clone()
        } else {
            build_proportional_char_boxes(&blk.text, blk.box_rect)
        };

        let mut cur_seg = String::new();
        let (mut min_x, mut min_y, mut max_x, mut max_y) = (i32::MAX, i32::MAX, i32::MIN, i32::MIN);
        let mut has_rect = false;

        let flush = |seg: &mut String,
                     min_x: &mut i32,
                     min_y: &mut i32,
                     max_x: &mut i32,
                     max_y: &mut i32,
                     has_rect: &mut bool,
                     out: &mut Vec<CellToken>| {
            let cleaned = sanitize_tsv_cell(seg);
            if !cleaned.is_empty() && !is_pure_separator_noise(&cleaned) {
                let seg_box = if *has_rect {
                    PixelRect::new(
                        *min_x,
                        *min_y,
                        (*max_x - *min_x).max(1),
                        (*max_y - *min_y).max(1),
                    )
                } else {
                    blk.box_rect
                };
                out.push(CellToken {
                    text: cleaned,
                    box_rect: seg_box,
                });
            }
            seg.clear();
            *min_x = i32::MAX;
            *min_y = i32::MAX;
            *max_x = i32::MIN;
            *max_y = i32::MIN;
            *has_rect = false;
        };

        for (i, &ch) in chars.iter().enumerate() {
            if ch == '\t' {
                flush(
                    &mut cur_seg,
                    &mut min_x,
                    &mut min_y,
                    &mut max_x,
                    &mut max_y,
                    &mut has_rect,
                    &mut tokens,
                );
                continue;
            }
            cur_seg.push(ch);
            if ch != ' '
                && let Some(&cb) = cboxes.get(i)
            {
                min_x = min_x.min(cb.x);
                min_y = min_y.min(cb.y);
                max_x = max_x.max(cb.x + cb.width.max(1));
                max_y = max_y.max(cb.y + cb.height.max(1));
                has_rect = true;
            }
        }
        flush(
            &mut cur_seg,
            &mut min_x,
            &mut min_y,
            &mut max_x,
            &mut max_y,
            &mut has_rect,
            &mut tokens,
        );
    }
    tokens
}

struct VisualRow {
    cells: Vec<CellToken>,
    sum_cy: f32,
    sum_h: f32,
}

impl VisualRow {
    fn avg_cy(&self) -> f32 {
        if self.cells.is_empty() {
            0.0
        } else {
            self.sum_cy / (self.cells.len() as f32)
        }
    }
    fn avg_h(&self) -> f32 {
        if self.cells.is_empty() {
            16.0
        } else {
            self.sum_h / (self.cells.len() as f32)
        }
    }
}

#[derive(Clone, Copy, Default)]
struct ColumnCluster {
    min_left: f32,
    max_right: f32,
    sum_left: f32,
    sum_center: f32,
    sum_right: f32,
    count: usize,
}

impl ColumnCluster {
    fn avg_left(&self) -> f32 {
        if self.count > 0 {
            self.sum_left / (self.count as f32)
        } else {
            self.min_left
        }
    }
    fn avg_center(&self) -> f32 {
        if self.count > 0 {
            self.sum_center / (self.count as f32)
        } else {
            (self.min_left + self.max_right) * 0.5
        }
    }
    fn avg_right(&self) -> f32 {
        if self.count > 0 {
            self.sum_right / (self.count as f32)
        } else {
            self.max_right
        }
    }
    fn absorb(&mut self, tok: &CellToken) {
        if self.count == 0 {
            self.min_left = tok.left();
            self.max_right = tok.right();
        } else {
            self.min_left = self.min_left.min(tok.left());
            self.max_right = self.max_right.max(tok.right());
        }
        self.sum_left += tok.left();
        self.sum_center += tok.cx();
        self.sum_right += tok.right();
        self.count += 1;
    }
    fn merge_from(&mut self, other: &Self) {
        if other.count == 0 {
            return;
        }
        if self.count == 0 {
            *self = *other;
            return;
        }
        self.min_left = self.min_left.min(other.min_left);
        self.max_right = self.max_right.max(other.max_right);
        self.sum_left += other.sum_left;
        self.sum_center += other.sum_center;
        self.sum_right += other.sum_right;
        self.count += other.count;
    }
}

fn compute_horizontal_match_cost(tok: &CellToken, col: &ColumnCluster, med_h: f32) -> f32 {
    let overlap = tok.right().min(col.max_right) - tok.left().max(col.min_left);
    let min_span = (tok.right() - tok.left())
        .min(col.max_right - col.min_left)
        .max(1.0);
    let min_align = (tok.left() - col.avg_left())
        .abs()
        .min((tok.cx() - col.avg_center()).abs())
        .min((tok.right() - col.avg_right()).abs());
    if overlap > min_span * 0.20 {
        min_align * 0.45
    } else if min_align <= 20.0f32.max(med_h * 1.90) {
        min_align
    } else {
        f32::MAX
    }
}

/// 自动分析 OCR 识别结果列表，若满足 `>= 2 行 x 2 列` 对齐特征则重建二维表格网格。
pub fn reconstruct_table(blocks: &[OcrResult]) -> OcrTableGrid {
    let mut tokens = expand_blocks_to_cell_tokens(blocks);
    if tokens.len() < MIN_TABLE_ROWS * MIN_TABLE_COLS {
        return OcrTableGrid::default();
    }

    let mut heights: Vec<f32> = tokens.iter().map(|t| t.h()).collect();
    heights.sort_by(|a, b| a.total_cmp(b));
    let med_h = heights[heights.len() / 2].max(8.0);

    tokens.sort_by(|a, b| a.cy().total_cmp(&b.cy()));
    let mut rows: Vec<VisualRow> = Vec::new();
    for tok in tokens {
        let mut best_row: Option<(usize, f32)> = None;
        for (i, row) in rows.iter().enumerate().rev() {
            let ref_h = row.avg_h().min(tok.h()).max(8.0);
            let dy = (tok.cy() - row.avg_cy()).abs();
            if dy <= ref_h * 0.60 && best_row.is_none_or(|(_, bd)| dy < bd) {
                best_row = Some((i, dy));
            }
        }
        if let Some((idx, _)) = best_row {
            rows[idx].sum_cy += tok.cy();
            rows[idx].sum_h += tok.h();
            rows[idx].cells.push(tok);
        } else {
            let cy = tok.cy();
            let h = tok.h();
            rows.push(VisualRow {
                cells: vec![tok],
                sum_cy: cy,
                sum_h: h,
            });
        }
    }
    if rows.len() < MIN_TABLE_ROWS {
        return OcrTableGrid::default();
    }
    rows.sort_by(|a, b| a.avg_cy().total_cmp(&b.avg_cy()));

    let mut global_min_x = i32::MAX;
    let mut global_max_x = i32::MIN;
    for row in &mut rows {
        row.cells.sort_by(|a, b| a.left().total_cmp(&b.left()));
        let mut merged: Vec<CellToken> = Vec::with_capacity(row.cells.len());
        for c in row.cells.drain(..) {
            if let Some(prev) = merged.last_mut() {
                let gap = c.left() - prev.right();
                let local_h = ((prev.h() + c.h()) * 0.5).max(8.0);
                if gap < local_h * 0.95 {
                    prev.text.push(' ');
                    prev.text.push_str(&c.text);
                    prev.box_rect = prev.box_rect.union(c.box_rect);
                    continue;
                }
            }
            merged.push(c);
        }
        for cell in &merged {
            global_min_x = global_min_x.min(cell.box_rect.x);
            global_max_x = global_max_x.max(cell.box_rect.x + cell.box_rect.width.max(1));
        }
        row.cells = merged;
    }

    // 1D 跨行垂直空白走廊投影：缝合非贯穿列走廊的断词
    if rows.len() >= 3 && global_max_x > global_min_x + 16 && (global_max_x - global_min_x) <= 16_384
    {
        let span_w = (global_max_x - global_min_x + 4) as usize;
        let mut x_occ = vec![0u16; span_w];
        for r in &rows {
            let mut last_marked = -1i32;
            for cell in &r.cells {
                let x0 = (cell.box_rect.x - global_min_x).clamp(0, (span_w - 1) as i32);
                let x1 = (cell.box_rect.x + cell.box_rect.width.max(1) - global_min_x)
                    .clamp(x0, (span_w - 1) as i32);
                let start_x = x0.max(last_marked + 1);
                if start_x <= x1 {
                    for slot in &mut x_occ[(start_x as usize)..=(x1 as usize)] {
                        *slot = slot.saturating_add(1);
                    }
                    last_marked = last_marked.max(x1);
                }
            }
        }
        let non_gutter_floor = (rows.len() / 4).max(2) as u16;
        for r in &mut rows {
            if r.cells.len() < 2 {
                continue;
            }
            let mut stitched: Vec<CellToken> = Vec::with_capacity(r.cells.len());
            for c in r.cells.drain(..) {
                if let Some(prev) = stitched.last_mut() {
                    let gap = c.left() - prev.right();
                    let local_h = ((prev.h() + c.h()) * 0.5).max(8.0);
                    if gap >= 0.0 && gap < local_h * 2.85 {
                        let gx0 =
                            (prev.right().floor() as i32 - global_min_x).clamp(0, (span_w - 1) as i32);
                        let gx1 = (c.left().ceil() as i32 - global_min_x)
                            .clamp(gx0, (span_w - 1) as i32);
                        let min_occ = x_occ[(gx0 as usize)..=(gx1 as usize)]
                            .iter()
                            .copied()
                            .min()
                            .unwrap_or(0);
                        if min_occ >= non_gutter_floor {
                            prev.text.push(' ');
                            prev.text.push_str(&c.text);
                            prev.box_rect = prev.box_rect.union(c.box_rect);
                            continue;
                        }
                    }
                }
                stitched.push(c);
            }
            r.cells = stitched;
        }
    }

    let mut multi_col_rows = 0usize;
    let mut seed_row_idx = 0usize;
    let mut max_row_cols = 0usize;
    let mut col_hist = [0usize; 33];
    for (r, row) in rows.iter().enumerate() {
        let rc = row.cells.len();
        if rc >= MIN_TABLE_COLS {
            multi_col_rows += 1;
            if rc < col_hist.len() {
                col_hist[rc] += 1;
            }
            if rc > max_row_cols {
                max_row_cols = rc;
                seed_row_idx = r;
            }
        }
    }
    if multi_col_rows < MIN_MULTI_COL_ROWS || max_row_cols < MIN_TABLE_COLS {
        return OcrTableGrid::default();
    }

    let stable_seed_cols = (MIN_TABLE_COLS..=max_row_cols.min(col_hist.len() - 1))
        .rev()
        .find(|&k| col_hist[k] >= 2)
        .unwrap_or(0);
    if stable_seed_cols >= MIN_TABLE_COLS
        && let Some(idx) = rows.iter().position(|r| r.cells.len() == stable_seed_cols)
    {
        seed_row_idx = idx;
    }

    let mut columns: Vec<ColumnCluster> = rows[seed_row_idx]
        .cells
        .iter()
        .map(|cell| {
            let mut cc = ColumnCluster::default();
            cc.absorb(cell);
            cc
        })
        .collect();

    for (r, row) in rows.iter().enumerate() {
        if r == seed_row_idx || row.cells.len() < 2 {
            continue;
        }
        let mut col_used = vec![false; columns.len()];
        for cell in &row.cells {
            let mut best: Option<(usize, f32)> = None;
            for (c, col) in columns.iter().enumerate() {
                if col_used[c] {
                    continue;
                }
                let cost = compute_horizontal_match_cost(cell, col, med_h);
                if cost < f32::MAX && best.is_none_or(|(_, bc)| cost < bc) {
                    best = Some((c, cost));
                }
            }
            if let Some((c, _)) = best {
                columns[c].absorb(cell);
                col_used[c] = true;
            } else if columns.len() < 32 {
                let mut new_col = ColumnCluster::default();
                new_col.absorb(cell);
                let ins = columns
                    .iter()
                    .position(|ex| ex.avg_center() >= new_col.avg_center())
                    .unwrap_or(columns.len());
                columns.insert(ins, new_col);
                col_used.insert(ins, true);
            }
        }
    }
    columns.sort_by(|a, b| a.avg_center().total_cmp(&b.avg_center()));

    let assign_best_col = |cell: &CellToken, cols: &[ColumnCluster]| -> usize {
        let mut best_col = 0usize;
        let mut best_score = f32::MAX;
        for (c, col) in cols.iter().enumerate() {
            let cost = compute_horizontal_match_cost(cell, col, med_h);
            let fallback = (cell.left() - col.avg_left())
                .abs()
                .min((cell.cx() - col.avg_center()).abs())
                .min((cell.right() - col.avg_right()).abs());
            let score = if cost < f32::MAX {
                cost
            } else {
                10_000.0 + fallback
            };
            if score < best_score {
                best_score = score;
                best_col = c;
            }
        }
        best_col
    };

    // 同行互斥重叠列簇归并
    let mut merged_any = true;
    while merged_any && columns.len() > MIN_TABLE_COLS {
        merged_any = false;
        for c in 0..(columns.len() - 1) {
            let lcol = columns[c];
            let rcol = columns[c + 1];
            let overlap = lcol.max_right.min(rcol.max_right) - lcol.min_left.max(rcol.min_left);
            let min_anchor = (lcol.avg_left() - rcol.avg_left())
                .abs()
                .min((lcol.avg_center() - rcol.avg_center()).abs())
                .min((lcol.avg_right() - rcol.avg_right()).abs());
            let sparse_outlier =
                lcol.count.min(rcol.count) <= (rows.len() / 5).max(1) && lcol.count.max(rcol.count) >= 3;
            let related = overlap > -med_h * if sparse_outlier { 2.50 } else { 0.45 }
                || min_anchor
                    <= if sparse_outlier { 52.0f32 } else { 24.0f32 }
                        .max(med_h * if sparse_outlier { 4.60 } else { 2.15 });
            if !related {
                continue;
            }
            let cooccurs = rows.iter().any(|r| {
                let mut has_c = false;
                let mut has_next = false;
                for cell in &r.cells {
                    let a = assign_best_col(cell, &columns);
                    if a == c {
                        has_c = true;
                    } else if a == c + 1 {
                        has_next = true;
                    }
                }
                has_c && has_next
            });
            if !cooccurs {
                columns[c].merge_from(&rcol);
                columns.remove(c + 1);
                merged_any = true;
                break;
            }
        }
    }

    let stable_cols = columns.iter().filter(|c| c.count >= 2).count();
    if columns.len() < MIN_TABLE_COLS || stable_cols < MIN_TABLE_COLS {
        return OcrTableGrid::default();
    }

    let num_rows = rows.len();
    let num_cols = columns.len();
    let mut grid = vec![vec![String::new(); num_cols]; num_rows];
    for (r, row) in rows.iter().enumerate() {
        for cell in &row.cells {
            let best_col = assign_best_col(cell, &columns);
            if !grid[r][best_col].is_empty() {
                grid[r][best_col].push(' ');
            }
            grid[r][best_col].push_str(&cell.text);
        }
    }

    OcrTableGrid {
        is_table: true,
        row_count: num_rows,
        col_count: num_cols,
        cells: grid,
    }
}

/// 快速判定一组 OCR 结果是否包含有效表格结构。
pub fn has_table_structure(blocks: &[OcrResult]) -> bool {
    reconstruct_table(blocks).is_table
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reconstructs_3x3_table_with_missing_cell_and_exports_tsv_md_html_csv() {
        // 第 2 行缺中间列，验证对位补齐不串列
        let blocks = vec![
            OcrResult::new("名称", 0.99, PixelRect::new(10, 10, 60, 20)),
            OcrResult::new("数量", 0.99, PixelRect::new(140, 10, 60, 20)),
            OcrResult::new("备注", 0.99, PixelRect::new(260, 10, 80, 20)),
            OcrResult::new("A|B", 0.99, PixelRect::new(10, 44, 60, 20)),
            OcrResult::new("x<y", 0.99, PixelRect::new(260, 44, 80, 20)),
            OcrResult::new("苹果", 0.99, PixelRect::new(10, 78, 60, 20)),
            OcrResult::new("12", 0.99, PixelRect::new(140, 78, 60, 20)),
            OcrResult::new("新鲜,特级", 0.99, PixelRect::new(260, 78, 90, 20)),
        ];

        let grid = reconstruct_table(&blocks);
        assert!(grid.is_table);
        assert_eq!(grid.row_count, 3);
        assert_eq!(grid.col_count, 3);
        assert_eq!(grid.cells[1], vec!["A|B", "", "x<y"]);

        let tsv = grid.to_tsv("\n");
        assert_eq!(tsv, "名称\t数量\t备注\nA|B\t\tx<y\n苹果\t12\t新鲜,特级");

        let md = grid.to_markdown();
        assert!(md.contains("| A\\|B |  | x<y |"));
        assert!(md.contains("| --- | --- | --- |"));

        let html = grid.to_html_table();
        assert!(html.contains("<td>x&lt;y</td>"));
        let cf = build_cf_html_clipboard_payload(&html);
        assert!(cf.starts_with("Version:0.9\r\nStartHTML:"));
        assert!(cf.contains("<!--StartFragment--><table"));

        let csv = grid.to_csv(true);
        assert!(csv.starts_with('\u{FEFF}'));
        assert!(csv.contains("\"新鲜,特级\""));
    }

    #[test]
    fn reconstruct_table_handles_overlapping_out_of_order_and_zero_width_cells_without_panic() {
        // HIST-099 回归：同排重叠单元格（第二块落在 last_marked 之内导致 start_x > x1）、
        // 乱序 X、零宽/1px 极窄块必须安全跳过切片不 panic
        let blocks = vec![
            OcrResult::new("ColA", 0.99, PixelRect::new(20, 10, 100, 20)),
            OcrResult::new("Overlap", 0.95, PixelRect::new(40, 10, 40, 20)),
            OcrResult::new("ColB", 0.99, PixelRect::new(200, 10, 80, 20)),
            OcrResult::new("", 0.90, PixelRect::new(10, 45, 0, 20)),
            OcrResult::new("V1", 0.99, PixelRect::new(20, 45, 80, 20)),
            OcrResult::new("|", 0.90, PixelRect::new(25, 45, 1, 20)),
            OcrResult::new("V2", 0.99, PixelRect::new(200, 45, 80, 20)),
            OcrResult::new("V3", 0.99, PixelRect::new(20, 80, 80, 20)),
            OcrResult::new("V4", 0.99, PixelRect::new(200, 80, 80, 20)),
        ];
        let grid = reconstruct_table(&blocks);
        assert!(grid.is_table);
        assert_eq!(grid.row_count, 3);
        assert!(grid.col_count >= 2);
    }
}

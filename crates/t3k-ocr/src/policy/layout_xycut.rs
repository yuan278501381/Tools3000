//! 递归 XY-Cut 多栏版面分析、同步表格保护、水平基线锁行聚类与软折行拼接策略（SSOT）。

use crate::types::{
    OcrImage, OcrResult, OcrWordToken, PixelRect, build_proportional_char_boxes, compute_tight_box,
};

#[derive(Debug, Clone)]
struct AtomicLayoutBlock {
    text: String,
    chars: Vec<char>,
    confidence: f32,
    box_rect: PixelRect,
    char_boxes: Vec<PixelRect>,
    native_line_id: i32,
}

impl AtomicLayoutBlock {
    #[inline]
    fn left(&self) -> f32 {
        self.box_rect.x as f32
    }
    #[inline]
    fn right(&self) -> f32 {
        self.box_rect.right() as f32
    }
    #[inline]
    fn top(&self) -> f32 {
        self.box_rect.y as f32
    }
    #[inline]
    fn bottom(&self) -> f32 {
        self.box_rect.bottom() as f32
    }
    #[inline]
    fn w(&self) -> f32 {
        self.box_rect.width.max(1) as f32
    }
    #[inline]
    fn h(&self) -> f32 {
        self.box_rect.height.max(1) as f32
    }
    #[inline]
    fn cx(&self) -> f32 {
        self.box_rect.center_x()
    }
    #[inline]
    fn cy(&self) -> f32 {
        self.box_rect.center_y()
    }
}

fn compute_median_block_height(blocks: &[AtomicLayoutBlock]) -> f32 {
    if blocks.is_empty() {
        return 16.0;
    }
    let mut hs: Vec<f32> = blocks.iter().map(|b| b.h()).collect();
    hs.sort_by(|a, b| a.total_cmp(b));
    hs[hs.len() / 2].max(8.0)
}

fn is_cjk_or_fullwidth(ch: char) -> bool {
    let cp = ch as u32;
    (0x3400..=0x4DBF).contains(&cp)
        || (0x4E00..=0x9FFF).contains(&cp)
        || (0x3000..=0x30FF).contains(&cp)
        || (0xAC00..=0xD7AF).contains(&cp)
        || (0xF900..=0xFAFF).contains(&cp)
        || (0xFF00..=0xFFEF).contains(&cp)
}

fn cluster_row_centers_strict(blocks: &[AtomicLayoutBlock], med_h: f32) -> Vec<f32> {
    if blocks.is_empty() {
        return Vec::new();
    }
    let mut cys: Vec<f32> = blocks.iter().map(|b| b.cy()).collect();
    cys.sort_by(|a, b| a.total_cmp(b));
    let tol = 4.0f32.max(med_h * 0.34);
    let mut centers = Vec::new();
    let mut group_start = cys[0];
    let mut sum = cys[0];
    let mut cnt = 1usize;
    for &cy in &cys[1..] {
        if cy - group_start <= tol {
            sum += cy;
            cnt += 1;
        } else {
            centers.push(sum / (cnt as f32));
            group_start = cy;
            sum = cy;
            cnt = 1;
        }
    }
    centers.push(sum / (cnt as f32));
    centers
}

/// 扫描原图中的长竖向 UI 窗格分割线（未穿过任何文字块内部的空白列）。
fn detect_vertical_ui_dividers(
    source_image: Option<&OcrImage>,
    blocks: &[AtomicLayoutBlock],
) -> Vec<f32> {
    let Some(img) = source_image else {
        return Vec::new();
    };
    if img.width < 64 || img.height < 64 || blocks.len() < 2 {
        return Vec::new();
    }
    let gray = img.to_gray8();
    let w = gray.width as usize;
    let h = gray.height as usize;

    let mut occupied = vec![false; w];
    for b in blocks {
        if b.box_rect.width <= 0 || b.box_rect.height <= 0 {
            continue;
        }
        // 窄块（宽 <= 4）严禁向内各缩 2px，否则 x0 > x1 触发切片越界 panic
        let (raw_x0, raw_x1) = if b.box_rect.width > 4 {
            (b.box_rect.x + 2, b.box_rect.right() - 2)
        } else {
            (b.box_rect.x, b.box_rect.right() - 1)
        };
        if raw_x1 < 0 || raw_x0 >= w as i32 {
            continue;
        }
        let x0 = raw_x0.clamp(0, (w - 1) as i32) as usize;
        let x1 = raw_x1.clamp(0, (w - 1) as i32) as usize;
        if x0 <= x1 {
            for slot in &mut occupied[x0..=x1] {
                *slot = true;
            }
        }
    }

    let y_step = if h > 900 { 2 } else { 1 };
    let min_samples = 48.max((h / y_step) * 32 / 100);
    let mut raw_candidates = Vec::new();

    for x in 8..w.saturating_sub(8) {
        if occupied[x] {
            continue;
        }
        let mut edge_hits = 0usize;
        let mut max_run = 0usize;
        let mut cur_run = 0usize;
        let mut miss_allowance = 0u8;
        let mut y = y_step;
        while y + y_step < h {
            let row = gray.row(y as u32);
            let prev_row = gray.row((y - y_step) as u32);
            let c = row[x] as i32;
            let horiz = (c - row[x - 1] as i32).abs().max((c - row[x + 1] as i32).abs());
            let vert = (c - prev_row[x] as i32).abs();
            if horiz >= 9 && vert <= 5 {
                edge_hits += 1;
                cur_run += 1;
                miss_allowance = 3;
                max_run = max_run.max(cur_run);
            } else if miss_allowance > 0 {
                miss_allowance -= 1;
            } else {
                cur_run = 0;
            }
            y += y_step;
        }
        if edge_hits >= min_samples && max_run >= min_samples / 2 {
            raw_candidates.push(x as i32);
        }
    }

    let mut dividers = Vec::new();
    let mut i = 0usize;
    while i < raw_candidates.len() {
        let mut j = i + 1;
        let mut sum_x = raw_candidates[i];
        while j < raw_candidates.len() && raw_candidates[j] - raw_candidates[j - 1] <= 6 {
            sum_x += raw_candidates[j];
            j += 1;
        }
        dividers.push((sum_x as f32) / ((j - i) as f32));
        i = j;
    }
    dividers
}

/// 检测代码编辑器左侧连续递增行号槽（如 `1, 2, 3, ...`）与右侧代码体之间的分割 X 坐标。
fn detect_code_line_number_gutter_divider(
    blocks: &[AtomicLayoutBlock],
    med_h: f32,
) -> Option<f32> {
    if blocks.len() < 6 {
        return None;
    }
    let row_tol = 4.0f32.max(med_h * 0.34);
    let mut sorted: Vec<&AtomicLayoutBlock> = blocks.iter().collect();
    sorted.sort_by(|a, b| a.cy().total_cmp(&b.cy()).then_with(|| a.left().total_cmp(&b.left())));

    let mut rows: Vec<Vec<&AtomicLayoutBlock>> = Vec::new();
    for blk in sorted {
        if let Some(last) = rows.last_mut()
            && (blk.cy() - last[0].cy()).abs() <= row_tol
        {
            last.push(blk);
        } else {
            rows.push(vec![blk]);
        }
    }
    if rows.len() < 3 {
        return None;
    }

    let mut gutter_nums: Vec<u32> = Vec::new();
    let mut gutter_rights: Vec<f32> = Vec::new();
    let mut code_lefts: Vec<f32> = Vec::new();
    let mut min_gutter_left = f32::MAX;

    for r in &mut rows {
        r.sort_by(|a, b| a.left().total_cmp(&b.left()));
        if r.len() < 2 {
            continue;
        }
        let first = r[0];
        let txt = first.text.trim();
        if txt.is_empty()
            || txt.len() > 4
            || (txt.len() > 1 && txt.starts_with('0'))
            || !txt.bytes().all(|b| b.is_ascii_digit())
        {
            continue;
        }
        let Ok(num) = txt.parse::<u32>() else {
            continue;
        };
        if num == 0 || num > 9999 {
            continue;
        }
        let second = r[1];
        let gap = second.left() - first.right();
        if gap < 4.0 {
            continue;
        }
        min_gutter_left = min_gutter_left.min(first.left());
        gutter_nums.push(num);
        gutter_rights.push(first.right());
        code_lefts.push(second.left());
    }

    if gutter_nums.len() < 3 {
        return None;
    }
    let mut step_one_hits = 0usize;
    for w in gutter_nums.windows(2) {
        if w[1] == w[0] + 1 {
            step_one_hits += 1;
        } else if w[1] <= w[0] {
            return None;
        }
    }
    let transitions = gutter_nums.len() - 1;
    if step_one_hits * 4 < transitions * 3 {
        return None;
    }

    let max_gutter_right = gutter_rights.iter().copied().fold(f32::MIN, f32::max);
    let min_code_left = code_lefts.iter().copied().fold(f32::MAX, f32::min);
    if min_code_left <= max_gutter_right + 3.0 {
        return None;
    }
    if (max_gutter_right - min_gutter_left) > med_h * 4.2 {
        return None;
    }
    Some((max_gutter_right + min_code_left) * 0.5)
}

fn find_best_horizontal_split(blocks: &[AtomicLayoutBlock], med_h: f32) -> Option<f32> {
    if blocks.len() < 2 {
        return None;
    }
    let mut intervals: Vec<(f32, f32)> = blocks.iter().map(|b| (b.top(), b.bottom())).collect();
    intervals.sort_by(|a, b| a.0.total_cmp(&b.0).then_with(|| a.1.total_cmp(&b.1)));
    let mut merged: Vec<(f32, f32)> = Vec::new();
    for iv in intervals {
        if let Some(last) = merged.last_mut()
            && iv.0 <= last.1
        {
            last.1 = last.1.max(iv.1);
            continue;
        }
        merged.push(iv);
    }
    if merged.len() < 2 {
        return None;
    }

    let min_gap = 28.0f32.max(med_h * 1.9);
    let mut best: Option<(f32, f32)> = None;
    for w in merged.windows(2) {
        let gap = w[1].0 - w[0].1;
        if gap >= min_gap && best.is_none_or(|(bg, _)| gap > bg) {
            best = Some((gap, (w[0].1 + w[1].0) * 0.5));
        }
    }
    best.map(|(_, y)| y)
}

fn find_best_vertical_split(
    blocks: &[AtomicLayoutBlock],
    med_h: f32,
    dividers: &[f32],
    code_gutter_x: Option<f32>,
    merge_word_tokens: bool,
) -> Option<f32> {
    if blocks.len() < 2 {
        return None;
    }
    let mut intervals: Vec<(f32, f32)> = Vec::with_capacity(blocks.len());
    let mut min_x = f32::MAX;
    let mut max_x = f32::MIN;
    for b in blocks {
        let l = b.left();
        let r = b.right().max(l + 1.0);
        intervals.push((l, r));
        min_x = min_x.min(l);
        max_x = max_x.max(r);
    }
    if max_x - min_x < med_h * 4.0 {
        return None;
    }
    intervals.sort_by(|a, b| a.0.total_cmp(&b.0).then_with(|| a.1.total_cmp(&b.1)));
    let mut merged: Vec<(f32, f32)> = Vec::new();
    for iv in intervals {
        if let Some(last) = merged.last_mut()
            && iv.0 <= last.1
        {
            last.1 = last.1.max(iv.1);
            continue;
        }
        merged.push(iv);
    }
    if merged.len() < 2 {
        return None;
    }

    let min_cand_gap = if code_gutter_x.is_some() {
        (med_h * 0.70).clamp(4.0, 10.0)
    } else {
        10.0f32.max(med_h * 0.70)
    };
    let classic_corridor = 14.0f32.max(med_h * 1.55);
    let sync_tol = 3.6f32.max(med_h * 0.24);
    let mut best: Option<(f32, f32)> = None;

    for w in merged.windows(2) {
        let gap_l = w[0].1;
        let gap_r = w[1].0;
        let gap_w = gap_r - gap_l;
        let is_code_gutter_split =
            code_gutter_x.is_some_and(|gx| gx >= gap_l - 3.0 && gx <= gap_r + 3.0);
        if gap_w < min_cand_gap || (!is_code_gutter_split && gap_w < 10.0f32.max(med_h * 0.70)) {
            continue;
        }
        let mid_x = (gap_l + gap_r) * 0.5;
        let has_ui_divider = dividers.iter().any(|&dx| dx >= gap_l - 3.0 && dx <= gap_r + 3.0);

        let mut left_blocks = Vec::new();
        let mut right_blocks = Vec::new();
        let (mut l_min_x, mut l_max_x, mut l_min_y, mut l_max_y) =
            (f32::MAX, f32::MIN, f32::MAX, f32::MIN);
        let (mut r_min_x, mut r_max_x, mut r_min_y, mut r_max_y) =
            (f32::MAX, f32::MIN, f32::MAX, f32::MIN);
        for b in blocks {
            if b.cx() < mid_x {
                l_min_x = l_min_x.min(b.left());
                l_max_x = l_max_x.max(b.right());
                l_min_y = l_min_y.min(b.top());
                l_max_y = l_max_y.max(b.bottom());
                left_blocks.push(b.clone());
            } else {
                r_min_x = r_min_x.min(b.left());
                r_max_x = r_max_x.max(b.right());
                r_min_y = r_min_y.min(b.top());
                r_max_y = r_max_y.max(b.bottom());
                right_blocks.push(b.clone());
            }
        }
        if left_blocks.is_empty() || right_blocks.is_empty() {
            continue;
        }
        let vert_overlap = l_max_y.min(r_max_y) - l_min_y.max(r_min_y);
        if !has_ui_divider && vert_overlap <= 0.0 {
            continue;
        }

        let left_cys = cluster_row_centers_strict(&left_blocks, med_h);
        let right_cys = cluster_row_centers_strict(&right_blocks, med_h);
        let (mut li, mut ri, mut matched) = (0usize, 0usize, 0usize);
        while li < left_cys.len() && ri < right_cys.len() {
            let diff = left_cys[li] - right_cys[ri];
            if diff.abs() <= sync_tol {
                matched += 1;
                li += 1;
                ri += 1;
            } else if diff < 0.0 {
                li += 1;
            } else {
                ri += 1;
            }
        }
        let max_rows = left_cys.len().max(right_cys.len());
        let min_rows = left_cys.len().min(right_cys.len());
        let global_sync = if max_rows > 0 {
            (matched as f32) / (max_rows as f32)
        } else {
            0.0
        };
        let min_sync = if min_rows > 0 {
            (matched as f32) / (min_rows as f32)
        } else {
            0.0
        };
        let left_span_w = (l_max_x - l_min_x).max(0.0);
        let right_span_w = (r_max_x - r_min_x).max(0.0);

        let left_multi_col = count_multi_col_rows(&left_blocks, med_h, merge_word_tokens);
        let is_wide_grid =
            left_multi_col >= 2 && left_cys.len() == right_cys.len() && global_sync >= 0.90;
        let looks_two_col = !is_wide_grid
            && min_rows >= 2
            && gap_w >= med_h * 3.2
            && left_span_w >= med_h * 8.2
            && right_span_w >= med_h * 8.2;
        let is_sync_table = !has_ui_divider
            && !looks_two_col
            && min_rows >= 2
            && global_sync >= 0.65
            && min_sync >= 0.85;

        let should_split = if is_code_gutter_split
            || gap_w >= 440.0f32.max(med_h * 24.0)
            || (has_ui_divider && global_sync < 0.68 && max_rows >= 2)
        {
            true
        } else if min_rows >= 2 {
            if gap_w >= 260.0f32.max(med_h * 16.0) {
                !is_sync_table || left_cys.len() != right_cys.len() || global_sync < 0.90
            } else if gap_w >= 165.0f32.max(med_h * 10.5) && !is_sync_table {
                true
            } else {
                gap_w >= classic_corridor && !is_sync_table
            }
        } else {
            false
        };

        if should_split {
            let score = gap_w
                + if has_ui_divider { med_h * 8.0 } else { 0.0 }
                + (1.0 - global_sync) * med_h * 3.5;
            if best.is_none_or(|(bs, _)| score > bs) {
                best = Some((score, mid_x));
            }
        }
    }
    best.map(|(_, x)| x)
}

fn count_multi_col_rows(
    side_blocks: &[AtomicLayoutBlock],
    med_h: f32,
    merge_word_tokens: bool,
) -> usize {
    if side_blocks.len() < 2 {
        return 0;
    }
    let row_tol = 3.8f32.max(med_h * 0.28);
    let sub_col_gap = if merge_word_tokens {
        12.0f32.max(med_h * 0.85)
    } else {
        6.0f32.max(med_h * 0.38)
    };
    let mut idx: Vec<usize> = (0..side_blocks.len()).collect();
    idx.sort_by(|&a, &b| side_blocks[a].cy().total_cmp(&side_blocks[b].cy()));
    let mut multi = 0usize;
    let mut i = 0usize;
    while i < idx.len() {
        let base_cy = side_blocks[idx[i]].cy();
        let mut group = vec![idx[i]];
        let mut j = i + 1;
        while j < idx.len() && (side_blocks[idx[j]].cy() - base_cy) <= row_tol {
            group.push(idx[j]);
            j += 1;
        }
        if group.len() >= 2 {
            group.sort_by(|&a, &b| side_blocks[a].left().total_cmp(&side_blocks[b].left()));
            if group
                .windows(2)
                .any(|w| side_blocks[w[1]].left() - side_blocks[w[0]].right() >= sub_col_gap)
            {
                multi += 1;
            }
        }
        i = j;
    }
    multi
}

fn append_horizontal_block(dst: &mut AtomicLayoutBlock, next: AtomicLayoutBlock, ref_h: f32) {
    let gap = next.left() - dst.right();
    let insert_space = if let (Some(&prev_ch), Some(&next_ch)) =
        (dst.chars.last(), next.chars.first())
    {
        if is_cjk_or_fullwidth(prev_ch) && is_cjk_or_fullwidth(next_ch) {
            gap >= ref_h * 0.65
        } else {
            gap >= ref_h * 0.14
        }
    } else {
        false
    };

    if insert_space {
        let sp_x = dst.box_rect.right();
        let sp_w = (next.box_rect.x - sp_x).max(1);
        dst.text.push(' ');
        dst.chars.push(' ');
        dst.char_boxes
            .push(PixelRect::new(sp_x, dst.box_rect.y, sp_w, dst.box_rect.height));
    }

    dst.text.push_str(&next.text);
    dst.chars.extend(next.chars);
    dst.char_boxes.extend(next.char_boxes);
    dst.confidence = (dst.confidence + next.confidence) * 0.5;
    dst.box_rect = compute_tight_box(&dst.char_boxes, dst.box_rect.union(next.box_rect));
}

fn cluster_aligned_rows_in_region(
    mut blocks: Vec<AtomicLayoutBlock>,
    region_id: i32,
    next_aligned_row_id: &mut i32,
    merge_word_tokens: bool,
    out_results: &mut Vec<OcrResult>,
) {
    if blocks.is_empty() {
        return;
    }
    let med_h = compute_median_block_height(&blocks);
    blocks.sort_by(|a, b| a.cy().total_cmp(&b.cy()).then_with(|| a.left().total_cmp(&b.left())));

    struct RowGroup {
        cells: Vec<AtomicLayoutBlock>,
        min_cy: f32,
        max_cy: f32,
        sum_cy: f32,
        sum_h: f32,
    }
    impl RowGroup {
        fn avg_cy(&self) -> f32 {
            self.sum_cy / (self.cells.len().max(1) as f32)
        }
        fn avg_h(&self) -> f32 {
            self.sum_h / (self.cells.len().max(1) as f32)
        }
    }

    let mut rows: Vec<RowGroup> = Vec::new();
    for blk in blocks {
        let mut best_row: Option<(usize, f32)> = None;
        for (idx, row) in rows.iter().enumerate().rev() {
            let row_h = row.avg_h();
            let min_h = row_h.min(blk.h()).max(8.0);
            let max_h = row_h.max(blk.h());
            if min_h < max_h * 0.52 {
                continue;
            }
            let horiz_clash = row.cells.iter().any(|ex| {
                let ox = ex.right().min(blk.right()) - ex.left().max(blk.left());
                let min_w = ex.w().min(blk.w());
                ox > 4.0f32.max(min_w * 0.25)
            });
            if horiz_clash {
                continue;
            }
            let new_min_cy = row.min_cy.min(blk.cy());
            let new_max_cy = row.max_cy.max(blk.cy());
            let cy_span = new_max_cy - new_min_cy;
            let dy = (blk.cy() - row.avg_cy()).abs();
            let same_native =
                blk.native_line_id >= 0 && row.cells.iter().any(|c| c.native_line_id == blk.native_line_id);
            let tol = if same_native {
                min_h * 0.55
            } else {
                4.2f32.max(min_h * 0.42)
            };
            if dy <= tol && cy_span <= tol * 1.4 && best_row.is_none_or(|(_, bd)| dy < bd) {
                best_row = Some((idx, dy));
            }
        }
        if let Some((r_idx, _)) = best_row {
            let r = &mut rows[r_idx];
            r.min_cy = r.min_cy.min(blk.cy());
            r.max_cy = r.max_cy.max(blk.cy());
            r.sum_cy += blk.cy();
            r.sum_h += blk.h();
            r.cells.push(blk);
        } else {
            let cy = blk.cy();
            let h = blk.h();
            rows.push(RowGroup {
                cells: vec![blk],
                min_cy: cy,
                max_cy: cy,
                sum_cy: cy,
                sum_h: h,
            });
        }
    }

    rows.sort_by(|a, b| a.avg_cy().total_cmp(&b.avg_cy()));

    let tab_gap_thresh = if merge_word_tokens {
        16.0f32.max(med_h * 1.15)
    } else {
        12.0f32.max(med_h * 0.90)
    };

    for mut row in rows {
        row.cells
            .sort_by(|a, b| a.left().total_cmp(&b.left()).then_with(|| a.top().total_cmp(&b.top())));
        let row_id = *next_aligned_row_id;
        *next_aligned_row_id += 1;

        let mut iter = row.cells.into_iter();
        let Some(mut merged) = iter.next() else {
            continue;
        };

        for next in iter {
            let gap = next.left() - merged.right();
            let ref_h = merged.h().max(next.h()).max(10.0);
            if gap >= tab_gap_thresh {
                let tab_x = merged.box_rect.right();
                let tab_w = (next.box_rect.x - tab_x).max(1);
                merged.text.push('\t');
                merged.chars.push('\t');
                merged.char_boxes.push(PixelRect::new(
                    tab_x,
                    merged.box_rect.y,
                    tab_w,
                    merged.box_rect.height,
                ));
                merged.text.push_str(&next.text);
                merged.chars.extend(next.chars);
                merged.char_boxes.extend(next.char_boxes);
                merged.confidence = (merged.confidence + next.confidence) * 0.5;
                merged.box_rect =
                    compute_tight_box(&merged.char_boxes, merged.box_rect.union(next.box_rect));
            } else {
                append_horizontal_block(&mut merged, next, ref_h);
            }
        }

        out_results.push(OcrResult {
            text: merged.text,
            confidence: merged.confidence,
            box_rect: merged.box_rect,
            char_boxes: merged.char_boxes,
            layout_region_id: region_id,
            aligned_row_id: row_id,
        });
    }
}

struct XyCutConfig<'a> {
    dividers: &'a [f32],
    code_gutter_x: Option<f32>,
    merge_word_tokens: bool,
}

struct XyCutAccumulator<'a> {
    next_region_id: &'a mut i32,
    next_aligned_row_id: &'a mut i32,
    out_results: &'a mut Vec<OcrResult>,
}

fn recursive_xy_cut(
    blocks: Vec<AtomicLayoutBlock>,
    cfg: &XyCutConfig<'_>,
    depth: u32,
    acc: &mut XyCutAccumulator<'_>,
) {
    if blocks.is_empty() {
        return;
    }
    if blocks.len() == 1 || depth >= 10 {
        let rid = *acc.next_region_id;
        *acc.next_region_id += 1;
        cluster_aligned_rows_in_region(
            blocks,
            rid,
            acc.next_aligned_row_id,
            cfg.merge_word_tokens,
            acc.out_results,
        );
        return;
    }

    let med_h = compute_median_block_height(&blocks);

    // 1. 优先检查垂直分栏走廊（多栏正文/双面板/代码行号槽），再检查水平跨栏大间距（页眉/正栏/页脚）
    if let Some(split_x) = find_best_vertical_split(
        &blocks,
        med_h,
        cfg.dividers,
        cfg.code_gutter_x,
        cfg.merge_word_tokens,
    ) {
        let has_both = blocks.iter().any(|b| b.cx() < split_x)
            && blocks.iter().any(|b| b.cx() >= split_x);
        if has_both {
            let (left, right): (Vec<_>, Vec<_>) = blocks.into_iter().partition(|b| b.cx() < split_x);
            recursive_xy_cut(left, cfg, depth + 1, acc);
            recursive_xy_cut(right, cfg, depth + 1, acc);
            return;
        }
    }

    if let Some(split_y) = find_best_horizontal_split(&blocks, med_h) {
        let has_both = blocks.iter().any(|b| b.cy() < split_y)
            && blocks.iter().any(|b| b.cy() >= split_y);
        if has_both {
            let (top, bot): (Vec<_>, Vec<_>) = blocks.into_iter().partition(|b| b.cy() < split_y);
            recursive_xy_cut(top, cfg, depth + 1, acc);
            recursive_xy_cut(bot, cfg, depth + 1, acc);
            return;
        }
    }

    let rid = *acc.next_region_id;
    *acc.next_region_id += 1;
    cluster_aligned_rows_in_region(
        blocks,
        rid,
        acc.next_aligned_row_id,
        cfg.merge_word_tokens,
        acc.out_results,
    );
}

/// 将 WinRT OCR 词块经递归 XY-Cut 聚类为有序行结果并生成精确字符级 `char_boxes`。
pub fn assemble_lines_with_xycut(
    tokens: Vec<OcrWordToken>,
    scale_factor: f32,
    border_pad: i32,
    max_image_width: i32,
    max_image_height: i32,
    source_image: Option<&OcrImage>,
) -> Vec<OcrResult> {
    let inv_scale = if scale_factor > 1e-4 {
        1.0 / scale_factor
    } else {
        1.0
    };
    let mut blocks = Vec::with_capacity(tokens.len());
    for tok in tokens {
        let trimmed = tok.text.trim();
        if trimmed.is_empty() {
            continue;
        }
        let mut x = ((tok.x - border_pad as f32) * inv_scale).round() as i32;
        let mut y = ((tok.y - border_pad as f32) * inv_scale).round() as i32;
        let mut w = (tok.w * inv_scale).round().max(1.0) as i32;
        let mut h = (tok.h * inv_scale).round().max(1.0) as i32;
        if max_image_width > 0 && max_image_height > 0 {
            x = x.clamp(0, max_image_width - 1);
            y = y.clamp(0, max_image_height - 1);
            w = w.min(max_image_width - x).max(1);
            h = h.min(max_image_height - y).max(1);
        }
        let rect = PixelRect::new(x, y, w, h);
        let char_boxes = build_proportional_char_boxes(trimmed, rect);
        blocks.push(AtomicLayoutBlock {
            chars: trimmed.chars().collect(),
            text: trimmed.to_string(),
            confidence: 0.95,
            box_rect: rect,
            char_boxes,
            native_line_id: tok.native_line_id,
        });
    }

    let dividers = detect_vertical_ui_dividers(source_image, &blocks);
    let med_h = compute_median_block_height(&blocks);
    let code_gutter_x = detect_code_line_number_gutter_divider(&blocks, med_h);
    let mut out = Vec::new();
    let mut next_region = 0;
    let mut next_row = 0;
    let cfg = XyCutConfig {
        dividers: &dividers,
        code_gutter_x,
        merge_word_tokens: true,
    };
    let mut acc = XyCutAccumulator {
        next_region_id: &mut next_region,
        next_aligned_row_id: &mut next_row,
        out_results: &mut out,
    };
    recursive_xy_cut(blocks, &cfg, 0, &mut acc);
    out
}

/// 对深度 OCR / 外部识别产出的文本块执行 XY-Cut 分栏聚类与对齐行组装。
pub fn assemble_recognized_blocks_with_layout(
    raw_blocks: Vec<OcrResult>,
    source_image: Option<&OcrImage>,
) -> Vec<OcrResult> {
    let mut blocks = Vec::with_capacity(raw_blocks.len());
    for blk in raw_blocks {
        if blk.text.trim().is_empty() {
            continue;
        }
        let chars: Vec<char> = blk.text.chars().collect();
        let char_boxes = if blk.char_boxes.len() == chars.len() {
            blk.char_boxes
        } else {
            build_proportional_char_boxes(&blk.text, blk.box_rect)
        };
        blocks.push(AtomicLayoutBlock {
            text: blk.text,
            chars,
            confidence: blk.confidence,
            box_rect: blk.box_rect,
            char_boxes,
            native_line_id: -1,
        });
    }
    let dividers = detect_vertical_ui_dividers(source_image, &blocks);
    let med_h = compute_median_block_height(&blocks);
    let code_gutter_x = detect_code_line_number_gutter_divider(&blocks, med_h);
    let mut out = Vec::new();
    let mut next_region = 0;
    let mut next_row = 0;
    let cfg = XyCutConfig {
        dividers: &dividers,
        code_gutter_x,
        merge_word_tokens: false,
    };
    let mut acc = XyCutAccumulator {
        next_region_id: &mut next_region,
        next_aligned_row_id: &mut next_row,
        out_results: &mut out,
    };
    recursive_xy_cut(blocks, &cfg, 0, &mut acc);
    out
}

/// 将含 `\t` 的同行结果无损拆解为保留 `layout_region_id` / `aligned_row_id` 的紧凑原子块。
pub fn split_into_atomic_blocks(lines: &[OcrResult]) -> Vec<OcrResult> {
    let mut out = Vec::with_capacity(lines.len());
    for line in lines {
        if !line.text.contains('\t') {
            out.push(line.clone());
            continue;
        }
        let chars: Vec<char> = line.text.chars().collect();
        let boxes = if line.char_boxes.len() == chars.len() {
            line.char_boxes.clone()
        } else {
            build_proportional_char_boxes(&line.text, line.box_rect)
        };
        let mut cur_text = String::new();
        let mut cur_boxes = Vec::new();
        for (idx, &ch) in chars.iter().enumerate() {
            if ch == '\t' {
                if !cur_text.trim().is_empty() {
                    let tight = compute_tight_box(&cur_boxes, line.box_rect);
                    out.push(OcrResult {
                        text: std::mem::take(&mut cur_text),
                        confidence: line.confidence,
                        box_rect: tight,
                        char_boxes: std::mem::take(&mut cur_boxes),
                        layout_region_id: line.layout_region_id,
                        aligned_row_id: line.aligned_row_id,
                    });
                } else {
                    cur_text.clear();
                    cur_boxes.clear();
                }
            } else {
                cur_text.push(ch);
                cur_boxes.push(boxes[idx]);
            }
        }
        if !cur_text.trim().is_empty() {
            let tight = compute_tight_box(&cur_boxes, line.box_rect);
            out.push(OcrResult {
                text: cur_text,
                confidence: line.confidence,
                box_rect: tight,
                char_boxes: cur_boxes,
                layout_region_id: line.layout_region_id,
                aligned_row_id: line.aligned_row_id,
            });
        }
    }
    out
}

/// 对已识别文本块集合执行 XY-Cut 分栏阅读序重排与软折行无缝拼接。
pub fn order_text_blocks_with_xycut(blocks: &[OcrResult], line_ending: &str) -> String {
    let ordered = assemble_recognized_blocks_with_layout(blocks.to_vec(), None);
    let mut combined = String::new();
    for (i, line) in ordered.iter().enumerate() {
        if i > 0 {
            let prev_box = &ordered[i - 1].box_rect;
            if !should_seamless_join_soft_wrapped_line(
                &combined,
                &line.text,
                Some(prev_box),
                Some(&line.box_rect),
            ) {
                combined.push_str(line_ending);
            }
        }
        combined.push_str(&line.text);
    }
    combined
}

fn is_json_key_start(s: &str, start: usize) -> bool {
    let bytes = s.as_bytes();
    if start >= bytes.len() || bytes[start] != b'"' {
        return false;
    }
    let mut j = start + 1;
    let mut key_len = 0usize;
    while j < bytes.len() && bytes[j] != b'"' && bytes[j] != b'\r' && bytes[j] != b'\n' {
        if bytes[j] < 0x20 {
            return false;
        }
        j += 1;
        key_len += 1;
        if key_len > 96 {
            return false;
        }
    }
    if key_len == 0 || j >= bytes.len() || bytes[j] != b'"' {
        return false;
    }
    let mut k = j + 1;
    while k < bytes.len() && matches!(bytes[k], b' ' | b'\t') {
        k += 1;
    }
    k < bytes.len() && bytes[k] == b':'
}

fn is_url_char(b: u8) -> bool {
    b.is_ascii_alphanumeric()
        || matches!(
            b,
            b'/' | b':'
                | b'.'
                | b'-'
                | b'_'
                | b'?'
                | b'&'
                | b'='
                | b'%'
                | b'#'
                | b'~'
                | b'+'
                | b'@'
                | b'!'
                | b'$'
                | b','
                | b';'
                | b'('
                | b')'
        )
}

/// 判定累计文本与下一行是否属于软折行续行（未闭合 JSON 字符串 / 长 URL / Windows 路径 `\`），
/// 附带物理同栏邻接校验与漏引号防跨键误粘护栏。
pub fn should_seamless_join_soft_wrapped_line(
    accumulated_text: &str,
    next_line_text: &str,
    prev_box: Option<&PixelRect>,
    next_box: Option<&PixelRect>,
) -> bool {
    if accumulated_text.is_empty() || next_line_text.is_empty() {
        return false;
    }

    // 1. 物理同栏邻接校验
    if let (Some(pb), Some(nb)) = (prev_box, next_box)
        && !pb.is_empty()
        && !nb.is_empty()
    {
        let max_h = pb.height.max(nb.height);
        if nb.y < pb.y - max_h / 2 {
            return false;
        }
        let v_gap = nb.y - pb.bottom();
        let max_gap = 22.max(((max_h as f32) * 2.4).round() as i32);
        if v_gap > max_gap {
            return false;
        }
        let h_overlap = pb.right().min(nb.right()) - pb.left().max(nb.left());
        if h_overlap <= 0 {
            return false;
        }
    }

    // 2. 精确双引号状态机（跳过 \" 与 \\ 转义）
    let mut in_string = false;
    let mut escaped = false;
    let mut has_json_ctx = false;
    let mut last_open_after_json_punct = false;
    let mut last_non_space_outside = 0u8;
    let bytes = accumulated_text.as_bytes();
    for (i, &ch) in bytes.iter().enumerate() {
        if in_string {
            if escaped {
                escaped = false;
                continue;
            }
            if ch == b'\\' {
                escaped = true;
                continue;
            }
            if ch == b'"' {
                in_string = false;
                last_non_space_outside = b'"';
            }
            continue;
        }
        if ch == b'"' {
            if !has_json_ctx && is_json_key_start(accumulated_text, i) {
                has_json_ctx = true;
            }
            last_open_after_json_punct =
                matches!(last_non_space_outside, b':' | b',' | b'[' | b'{');
            in_string = true;
            escaped = false;
            continue;
        }
        if ch == b':' && last_non_space_outside == b'"' {
            has_json_ctx = true;
        }
        if !matches!(ch, b' ' | b'\t' | b'\r' | b'\n') {
            last_non_space_outside = ch;
        }
    }

    if in_string && (has_json_ctx || last_open_after_json_punct) {
        let next_trim_start = next_line_text.trim_start_matches([' ', '\t']);
        return !next_trim_start.is_empty() && !is_json_key_start(next_trim_start, 0);
    }

    // 3. 长 URL 与 Windows 路径软折行续接
    let prev_line = accumulated_text
        .rsplit(['\r', '\n'])
        .next()
        .unwrap_or(accumulated_text)
        .trim_end_matches([' ', '\t']);
    let next_trim = next_line_text.trim_matches([' ', '\t']);
    if prev_line.is_empty() || next_trim.is_empty() || next_trim.contains('\t') {
        return false;
    }
    let prev_tail = prev_line
        .rsplit([' ', '\t'])
        .next()
        .unwrap_or(prev_line);
    let prev_tail_lower = prev_tail.to_ascii_lowercase();
    let next_trim_lower = next_trim.to_ascii_lowercase();

    let prev_is_url =
        prev_tail_lower.starts_with("https://") || prev_tail_lower.starts_with("http://");
    let next_new_url =
        next_trim_lower.starts_with("https://") || next_trim_lower.starts_with("http://");
    if prev_is_url && !next_new_url && !next_trim.contains(' ') {
        let all_url = next_trim.bytes().all(is_url_char);
        let next_has_url_punct = next_trim
            .bytes()
            .any(|b| matches!(b, b'/' | b'?' | b'&' | b'=' | b'%' | b'#' | b'.'));
        let prev_ends_delim = prev_tail
            .bytes()
            .last()
            .is_some_and(|b| matches!(b, b'/' | b'?' | b'&' | b'=' | b'%' | b'#' | b'-' | b'_'));
        if all_url && (prev_ends_delim || (prev_tail.len() >= 28 && next_has_url_punct)) {
            return true;
        }
    }

    let is_win_path = |s: &str| -> bool {
        let b = s.as_bytes();
        (b.len() >= 3 && b[0].is_ascii_alphabetic() && b[1] == b':' && b[2] == b'\\')
            || (b.len() >= 2 && b[0] == b'\\' && b[1] == b'\\')
    };
    prev_tail.len() >= 4
        && is_win_path(prev_tail)
        && prev_tail.ends_with('\\')
        && !is_win_path(next_trim)
        && !next_new_url
        && !next_trim.starts_with('\\')
        && !next_trim.starts_with('"')
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn xycut_separates_two_columns_in_reading_order() {
        // 左栏 x=20..220 (3行，行距不同), 右栏 x=320..520 (2行)，中间 100px 空白走廊
        let blocks = vec![
            OcrResult::new("L1", 0.95, PixelRect::new(20, 20, 200, 22)),
            OcrResult::new("R1", 0.95, PixelRect::new(320, 30, 200, 22)),
            OcrResult::new("L2", 0.95, PixelRect::new(20, 60, 200, 22)),
            OcrResult::new("R2", 0.95, PixelRect::new(320, 95, 200, 22)),
            OcrResult::new("L3", 0.95, PixelRect::new(20, 100, 200, 22)),
        ];
        let ordered = assemble_recognized_blocks_with_layout(blocks, None);
        let texts: Vec<&str> = ordered.iter().map(|r| r.text.as_str()).collect();
        assert_eq!(texts, vec!["L1", "L2", "L3", "R1", "R2"]);
        assert_ne!(ordered[0].layout_region_id, ordered[3].layout_region_id);
    }

    #[test]
    fn soft_wrapped_json_url_and_winpath_join_safely() {
        assert!(should_seamless_join_soft_wrapped_line(
            "{\"url\": \"https://example.com/",
            "api/v1/ocr\"}",
            None,
            None
        ));
        // 漏掉闭合引号时遇到新 JSON 键严禁误粘
        assert!(!should_seamless_join_soft_wrapped_line(
            "{\"name\": \"broken",
            "\"nextKey\": 123}",
            None,
            None
        ));
        assert!(should_seamless_join_soft_wrapped_line(
            "https://github.com/yuan278501381/",
            "tools3000/releases",
            None,
            None
        ));
        assert!(should_seamless_join_soft_wrapped_line(
            r"C:\repo\Tools3000\",
            r"crates\t3k-ocr\Cargo.toml",
            None,
            None
        ));
    }

    #[test]
    fn narrow_blocks_width_1_2_3_and_oob_never_panic_during_divider_detection() {
        use crate::types::{OcrImage, OcrPixelFormat};

        // 构造 >= 64x64 含竖向分割线的源图，强制触发 detect_vertical_ui_dividers
        let mut img = OcrImage::filled(480, 120, OcrPixelFormat::Gray8, [250, 0, 0, 0]).unwrap();
        for y in 0..120 {
            img.set_pixel(240, y, &[160]);
        }

        // 混合宽为 1, 2, 3, 4 的窄词块（如单字符 I/1/竖线伪框），以及右边缘和越界块
        let raw_blocks = vec![
            OcrResult::new("I", 0.95, PixelRect::new(351, 20, 1, 18)),
            OcrResult::new("1", 0.95, PixelRect::new(100, 20, 2, 18)),
            OcrResult::new("|", 0.95, PixelRect::new(180, 20, 3, 18)),
            OcrResult::new("!", 0.95, PixelRect::new(200, 20, 4, 18)),
            OcrResult::new("X", 0.95, PixelRect::new(478, 20, 2, 18)),
            OcrResult::new("CellA", 0.95, PixelRect::new(20, 60, 80, 20)),
            OcrResult::new("CellB", 0.95, PixelRect::new(280, 60, 90, 20)),
        ];
        let ordered = assemble_recognized_blocks_with_layout(raw_blocks, Some(&img));
        assert_eq!(ordered.len(), 4);

        // 同时验证 WinRT token 路径 assemble_lines_with_xycut 遇到 width=1,2,3 窄块不崩溃
        let tokens = vec![
            OcrWordToken {
                text: "1".into(),
                x: 351.0,
                y: 20.0,
                w: 1.0,
                h: 18.0,
                native_line_id: 0,
                native_line_top: 20.0,
                native_line_bottom: 38.0,
            },
            OcrWordToken {
                text: "I".into(),
                x: 120.0,
                y: 20.0,
                w: 2.0,
                h: 18.0,
                native_line_id: 0,
                native_line_top: 20.0,
                native_line_bottom: 38.0,
            },
            OcrWordToken {
                text: ":".into(),
                x: 160.0,
                y: 20.0,
                w: 3.0,
                h: 18.0,
                native_line_id: 0,
                native_line_top: 20.0,
                native_line_bottom: 38.0,
            },
        ];
        let winrt_lines = assemble_lines_with_xycut(tokens, 1.0, 0, 480, 120, Some(&img));
        assert!(!winrt_lines.is_empty());
    }

    #[test]
    fn code_line_number_gutter_is_isolated_into_separate_layout_region() {
        let blocks = vec![
            OcrResult::new("10", 0.96, PixelRect::new(12, 20, 18, 18)),
            OcrResult::new("fn main() {", 0.96, PixelRect::new(46, 20, 120, 18)),
            OcrResult::new("11", 0.96, PixelRect::new(12, 46, 18, 18)),
            OcrResult::new("    let x = 42;", 0.96, PixelRect::new(46, 46, 140, 18)),
            OcrResult::new("12", 0.96, PixelRect::new(12, 72, 18, 18)),
            OcrResult::new("}", 0.96, PixelRect::new(46, 72, 14, 18)),
        ];
        let ordered = assemble_recognized_blocks_with_layout(blocks, None);
        let texts: Vec<&str> = ordered.iter().map(|r| r.text.as_str()).collect();
        assert_eq!(texts, vec!["10", "11", "12", "fn main() {", "    let x = 42;", "}"]);
        assert_ne!(ordered[0].layout_region_id, ordered[3].layout_region_id);
    }
}

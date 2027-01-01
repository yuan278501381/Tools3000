//! Issue `#559` 跨相邻独立检测框边界重叠字符去重纯策略（SSOT）。
//!
//! 针对 DBNet 文本检测在紧邻块间各自执行 Unclip 外扩后右侧框吃进左侧框末尾 1~3 个字符
//! （如「好的弹出尺寸」+「寸bug」）的现象，执行「文本严格一致 + 原图 `char_boxes` 物理空间重叠」
//! 双重校验，精准剥离侵入侧重复边界字并 1:1 同步更新 `text`、`char_boxes` 与紧致 `box_rect`，
//! 同时 100% 保护像素不重叠的合法叠词（如「尺寸」「人人」「刚刚」）。

use crate::types::{OcrResult, PixelRect, compute_tight_box};

pub const MAX_BOUNDARY_CHARS: usize = 3;
pub const MIN_BLOCK_VERTICAL_OVERLAP_RATIO: f32 = 0.45;
pub const MIN_CHAR_VERTICAL_OVERLAP_RATIO: f32 = 0.45;
pub const MIN_CHAR_HORIZ_OVERLAP_RATIO: f32 = 0.35;
pub const MAX_CHAR_CENTER_DIST_RATIO: f32 = 0.65;
pub const MAX_BLOCK_GAP_HEIGHT_MULTIPLIER: f32 = 1.5;
pub const MIN_BLOCK_GAP_PRUNE_PX: f32 = 12.0;
pub const INNER_GAP_ADVANTAGE_MIN_PX: f32 = 2.5;
pub const INNER_GAP_ADVANTAGE_HEIGHT_RATIO: f32 = 0.18;
pub const CONFIDENCE_ADVANTAGE_EPSILON: f32 = 0.08;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ScriptKind {
    Other,
    Cjk,
    Latin,
    Digit,
}

#[inline]
pub fn is_space_char(ch: char) -> bool {
    matches!(ch, ' ' | '\t' | '\n' | '\r' | '\u{00A0}' | '\u{3000}')
}

#[inline]
pub fn classify_script(ch: char) -> ScriptKind {
    let cp = ch as u32;
    if (0x3400..=0x4DBF).contains(&cp)
        || (0x4E00..=0x9FFF).contains(&cp)
        || (0x3040..=0x30FF).contains(&cp)
        || (0xAC00..=0xD7AF).contains(&cp)
        || (0xF900..=0xFAFF).contains(&cp)
        || (0x20000..=0x2A6DF).contains(&cp)
    {
        ScriptKind::Cjk
    } else if ch.is_ascii_alphabetic() || (0x00C0..=0x024F).contains(&cp) {
        ScriptKind::Latin
    } else if ch.is_ascii_digit() || (0xFF10..=0xFF19).contains(&cp) {
        ScriptKind::Digit
    } else {
        ScriptKind::Other
    }
}

#[inline]
pub fn same_word_script(a: char, b: char) -> bool {
    let ka = classify_script(a);
    ka != ScriptKind::Other && ka == classify_script(b)
}

/// 校验两个字符的原图物理像素包围盒是否满足 DBNet 扩框重复识别的空间重叠条件。
pub fn are_char_boxes_spatially_overlapping(r1: PixelRect, r2: PixelRect) -> bool {
    if r1.is_empty() || r2.is_empty() {
        return false;
    }
    let min_h = r1.height.min(r2.height) as f32;
    let ov_y = r1.bottom().min(r2.bottom()) - r1.top().max(r2.top());
    if (ov_y as f32) < MIN_CHAR_VERTICAL_OVERLAP_RATIO * min_h {
        return false;
    }

    let min_w = r1.width.min(r2.width) as f32;
    let ov_x = r1.right().min(r2.right()) - r1.left().max(r2.left());
    if (ov_x as f32) >= MIN_CHAR_HORIZ_OVERLAP_RATIO * min_w {
        return true;
    }

    let avg_w = ((r1.width + r2.width) as f32) * 0.5;
    (r1.center_x() - r2.center_x()).abs() <= MAX_CHAR_CENTER_DIST_RATIO * avg_w
}

/// 对 `OcrResult` 集合就地执行跨相邻独立检测框边界重叠字符去重，返回实际剥离次数。
pub fn deduplicate_cross_block_overlaps(blocks: &mut Vec<OcrResult>) -> usize {
    if blocks.len() < 2 {
        return 0;
    }

    struct WorkState {
        chars: Vec<char>,
        eligible: bool,
        removed: bool,
    }

    let mut states: Vec<WorkState> = blocks
        .iter()
        .map(|b| {
            let chars: Vec<char> = b.text.chars().collect();
            let eligible = !chars.is_empty()
                && !b.box_rect.is_empty()
                && b.char_boxes.len() == chars.len();
            WorkState {
                chars,
                eligible,
                removed: false,
            }
        })
        .collect();

    let mut order: Vec<usize> = (0..blocks.len()).collect();
    order.sort_by(|&a, &b| {
        blocks[a]
            .box_rect
            .x
            .cmp(&blocks[b].box_rect.x)
            .then_with(|| blocks[a].box_rect.y.cmp(&blocks[b].box_rect.y))
            .then_with(|| blocks[a].box_rect.width.cmp(&blocks[b].box_rect.width))
    });

    let sync_block = |idx: usize, blocks: &mut [OcrResult], states: &mut [WorkState]| {
        if states[idx].chars.is_empty() || blocks[idx].char_boxes.is_empty() {
            blocks[idx].text.clear();
            blocks[idx].char_boxes.clear();
            blocks[idx].box_rect = PixelRect::default();
            states[idx].chars.clear();
            states[idx].eligible = false;
            states[idx].removed = true;
            return;
        }
        blocks[idx].text = states[idx].chars.iter().collect();
        blocks[idx].box_rect = compute_tight_box(&blocks[idx].char_boxes, blocks[idx].box_rect);
    };

    let mut dedup_count = 0usize;

    for oi in 0..order.len() {
        let raw_a = order[oi];
        if !states[raw_a].eligible || states[raw_a].removed {
            continue;
        }
        for &raw_b in &order[(oi + 1)..] {
            if !states[raw_a].eligible || states[raw_a].removed {
                break;
            }
            if !states[raw_b].eligible || states[raw_b].removed {
                continue;
            }

            let (idx_l, idx_r) = {
                let ba = blocks[raw_a].box_rect;
                let bb = blocks[raw_b].box_rect;
                if ba.x > bb.x || (ba.x == bb.x && ba.center_x() > bb.center_x()) {
                    (raw_b, raw_a)
                } else {
                    (raw_a, raw_b)
                }
            };

            let box_l = blocks[idx_l].box_rect;
            let box_r = blocks[idx_r].box_rect;
            if box_l.is_empty() || box_r.is_empty() {
                continue;
            }

            let min_h = box_l.height.min(box_r.height) as f32;
            let max_h = box_l.height.max(box_r.height) as f32;
            let block_ov_y = box_l.bottom().min(box_r.bottom()) - box_l.top().max(box_r.top());
            if (block_ov_y as f32) < MIN_BLOCK_VERTICAL_OVERLAP_RATIO * min_h {
                continue;
            }

            let max_allowed_gap = MIN_BLOCK_GAP_PRUNE_PX.max(MAX_BLOCK_GAP_HEIGHT_MULTIPLIER * max_h);
            let block_gap = (box_r.x - box_l.right()) as f32;
            if block_gap > max_allowed_gap {
                continue;
            }

            let chars_l = &states[idx_l].chars;
            let chars_r = &states[idx_r].chars;
            let cboxes_l = &blocks[idx_l].char_boxes;
            let cboxes_r = &blocks[idx_r].char_boxes;

            let mut eff_end_l = chars_l.len();
            while eff_end_l > 0 && is_space_char(chars_l[eff_end_l - 1]) {
                eff_end_l -= 1;
            }
            let mut eff_start_r = 0usize;
            while eff_start_r < chars_r.len() && is_space_char(chars_r[eff_start_r]) {
                eff_start_r += 1;
            }
            if eff_end_l == 0 || eff_start_r >= chars_r.len() {
                continue;
            }

            let eff_len_r = chars_r.len() - eff_start_r;
            let max_k = MAX_BOUNDARY_CHARS.min(eff_end_l).min(eff_len_r);
            let mut matched_k = 0usize;
            for k in (1..=max_k).rev() {
                let start_l = eff_end_l - k;
                let mut all_match = true;
                let mut has_non_space = false;
                for t in 0..k {
                    let cl = chars_l[start_l + t];
                    let cr = chars_r[eff_start_r + t];
                    if cl != cr {
                        all_match = false;
                        break;
                    }
                    if is_space_char(cl) {
                        continue;
                    }
                    has_non_space = true;
                    if !are_char_boxes_spatially_overlapping(
                        cboxes_l[start_l + t],
                        cboxes_r[eff_start_r + t],
                    ) {
                        all_match = false;
                        break;
                    }
                }
                if all_match && has_non_space {
                    matched_k = k;
                    break;
                }
            }
            if matched_k == 0 {
                continue;
            }

            let start_l = eff_end_l - matched_k;
            let strip_right = decide_strip_right_side(
                chars_l,
                cboxes_l,
                start_l,
                eff_end_l,
                blocks[idx_l].confidence,
                chars_r,
                cboxes_r,
                eff_start_r,
                matched_k,
                blocks[idx_r].confidence,
                min_h,
            );

            if strip_right {
                let erase_count = eff_start_r + matched_k;
                states[idx_r].chars.drain(0..erase_count);
                blocks[idx_r].char_boxes.drain(0..erase_count);
                let mut lead = 0usize;
                while lead < states[idx_r].chars.len()
                    && lead < blocks[idx_r].char_boxes.len()
                    && is_space_char(states[idx_r].chars[lead])
                {
                    lead += 1;
                }
                if lead > 0 {
                    states[idx_r].chars.drain(0..lead);
                    blocks[idx_r].char_boxes.drain(0..lead);
                }
                sync_block(idx_r, blocks, &mut states);
            } else {
                states[idx_l].chars.truncate(start_l);
                blocks[idx_l].char_boxes.truncate(start_l);
                while let Some(&last) = states[idx_l].chars.last() {
                    if !is_space_char(last) || blocks[idx_l].char_boxes.is_empty() {
                        break;
                    }
                    states[idx_l].chars.pop();
                    blocks[idx_l].char_boxes.pop();
                }
                sync_block(idx_l, blocks, &mut states);
            }
            dedup_count += 1;
        }
    }

    if dedup_count > 0 {
        let mut idx = 0usize;
        blocks.retain(|b| {
            let keep = !states[idx].removed && !b.text.is_empty();
            idx += 1;
            keep
        });
    }
    dedup_count
}

#[allow(clippy::too_many_arguments)]
fn decide_strip_right_side(
    chars_l: &[char],
    cboxes_l: &[PixelRect],
    dup_start_l: usize,
    eff_end_l: usize,
    conf_l: f32,
    chars_r: &[char],
    cboxes_r: &[PixelRect],
    eff_start_r: usize,
    matched_k: usize,
    conf_r: f32,
    min_h: f32,
) -> bool {
    let mut eff_len_r = chars_r.len();
    while eff_len_r > eff_start_r && is_space_char(chars_r[eff_len_r - 1]) {
        eff_len_r -= 1;
    }
    let body_len_l = eff_end_l;
    let body_len_r = eff_len_r.saturating_sub(eff_start_r);

    let left_only_dup = dup_start_l == 0;
    let right_only_dup = eff_start_r + matched_k >= eff_len_r;
    if left_only_dup && !right_only_dup {
        return false;
    }
    if right_only_dup && !left_only_dup {
        return true;
    }
    if left_only_dup && right_only_dup {
        return !matches!(
            conf_r.partial_cmp(&(conf_l + 0.01)),
            Some(std::cmp::Ordering::Greater)
        );
    }

    let left_space_before = is_space_char(chars_l[dup_start_l - 1]);
    let right_space_after = is_space_char(chars_r[eff_start_r + matched_k]);
    if !left_space_before && right_space_after {
        return true;
    }
    if left_space_before && !right_space_after {
        return false;
    }

    let mut prev_non_space_l = dup_start_l;
    while prev_non_space_l > 0 && is_space_char(chars_l[prev_non_space_l - 1]) {
        prev_non_space_l -= 1;
    }
    let mut next_non_space_r = eff_start_r + matched_k;
    while next_non_space_r < eff_len_r && is_space_char(chars_r[next_non_space_r]) {
        next_non_space_r += 1;
    }
    let has_inner_l = prev_non_space_l > 0;
    let has_inner_r = next_non_space_r < eff_len_r;

    let dup_first = chars_l[dup_start_l];
    let dup_last = chars_l[dup_start_l + matched_k - 1];
    let left_cont = has_inner_l && same_word_script(chars_l[prev_non_space_l - 1], dup_first);
    let right_cont = has_inner_r && same_word_script(dup_last, chars_r[next_non_space_r]);
    if left_cont && !right_cont {
        return true;
    }
    if !left_cont && right_cont {
        return false;
    }

    if has_inner_l && has_inner_r {
        let inner_l = cboxes_l[prev_non_space_l - 1];
        let dup_first_box_l = cboxes_l[dup_start_l];
        let dup_last_box_r = cboxes_r[eff_start_r + matched_k - 1];
        let inner_r = cboxes_r[next_non_space_r];
        let gap_l = (dup_first_box_l.x - inner_l.right()).max(0) as f32;
        let gap_r = (inner_r.x - dup_last_box_r.right()).max(0) as f32;
        let gap_thresh = INNER_GAP_ADVANTAGE_MIN_PX.max(INNER_GAP_ADVANTAGE_HEIGHT_RATIO * min_h);
        if gap_l + gap_thresh < gap_r {
            return true;
        }
        if gap_r + gap_thresh < gap_l {
            return false;
        }
    }

    if conf_l > conf_r + CONFIDENCE_ADVANTAGE_EPSILON {
        return true;
    }
    if conf_r > conf_l + CONFIDENCE_ADVANTAGE_EPSILON {
        return false;
    }

    if body_len_l > body_len_r {
        return true;
    }
    if body_len_r > body_len_l {
        return false;
    }
    true
}

#[cfg(test)]
mod tests {
    use super::*;

    fn make_block(text: &str, char_xs: &[i32], char_w: i32, y: i32, h: i32, conf: f32) -> OcrResult {
        let char_boxes: Vec<PixelRect> = char_xs
            .iter()
            .map(|&x| PixelRect::new(x, y, char_w, h))
            .collect();
        let box_rect = compute_tight_box(&char_boxes, PixelRect::default());
        OcrResult {
            text: text.to_string(),
            confidence: conf,
            box_rect,
            char_boxes,
            layout_region_id: 0,
            aligned_row_id: -1,
        }
    }

    #[test]
    fn issue_559_strips_invading_right_boundary_char_preserving_script() {
        // 「好的弹出尺寸」与「寸bug」，「寸」在 x=100 像素重合
        let left = make_block("好的弹出尺寸", &[0, 20, 40, 60, 80, 100], 20, 10, 24, 0.96);
        let right = make_block("寸bug", &[102, 126, 140, 154], 18, 10, 24, 0.94);
        let mut blocks = vec![left, right];
        let count = deduplicate_cross_block_overlaps(&mut blocks);
        assert_eq!(count, 1);
        assert_eq!(blocks.len(), 2);
        assert_eq!(blocks[0].text, "好的弹出尺寸");
        assert_eq!(blocks[1].text, "bug");
        assert_eq!(blocks[1].char_boxes.len(), 3);
    }

    #[test]
    fn preserves_legitimate_non_overlapping_reduplicated_chars() {
        // 「人」在 x=40，右侧块「人好」在 x=64（不重叠），合法叠词 100% 保留
        let left = make_block("好人", &[20, 40], 18, 10, 24, 0.95);
        let right = make_block("人好", &[64, 84], 18, 10, 24, 0.95);
        let mut blocks = vec![left, right];
        assert_eq!(deduplicate_cross_block_overlaps(&mut blocks), 0);
        assert_eq!(blocks[0].text, "好人");
        assert_eq!(blocks[1].text, "人好");
    }
}

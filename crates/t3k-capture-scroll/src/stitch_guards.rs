//! 1D 长截图计算机视觉守卫加固（1:1 对齐 `main:src/capture/{ScrollStitchGuards.h,ScrollCapture.cpp}`）。
//!
//! 职责：
//! 1. 加固 2：`verify_and_clamp_sticky_bottom_trim` — 固定底栏裁剪双帧原地静止实证锁 + 反动态正文上移校验 + 首次从 0 跳高纯色底边防护；
//! 2. 加固 3：`is_short_duplicate_segment_in_tail`（`24..=55px`）与 `is_duplicate_segment_in_tail`（`>= 56px`）— 紧邻尾部防重与周期性重复表格豁免。
//!
//! Copyright (c) 2026 Yy1 (yuan278501381) & Tools3000 contributors. GPL-3.0 License.

use serde::{Deserialize, Serialize};
use t3k_graphics::{ImageBuf, PixelFormat};

use crate::scroll_1d::{
    LONG_DUP_SEGMENT_ROWS, MIN_SHORT_DUP_SEGMENT_ROWS, compute_content_horiz_roi,
    compute_frame_texture_std, compute_row_activity, crop_rect_bgr, crop_rows_bgr,
    evaluate_overlap_on_x_range, to_tight_bgr8,
};
use crate::zncc_match::zncc_match_gray_u8;

/// 加固 2：固定底栏 `trimPrevRows` 裁剪双帧原地静止实证锁核验结果（1:1 对齐 `main:ScrollStitchGuards.h`）。
#[derive(Debug, Clone, Copy, Default, PartialEq, Serialize, Deserialize)]
pub struct StickyBottomVerifyResult {
    pub verified_trim_rows: i32,
    pub static_row_ratio: f64,
    pub overall_zero_mad: f64,
    pub active_rows: i32,
    pub shifted_matched_active_rows: i32,
    pub rejected_as_moving_content: bool,
}

/// 加固 2：固定底栏 `trimPrevRows` 裁剪「双帧原地静止实证锁」（1:1 对齐 `main:ScrollStitchGuards.h:616-742`）。
///
/// 在执行固定底栏裁剪前，对双帧底部候选区域做逐行原地静止 + 反动态正文上移双重实证核验：
/// - 排除右侧滚动条后逐行核验静止比例 `>= 85%` 且整体均差 `<= 4.0`；
/// - 若候选底部行在 `prev_frame` 中包含有效纹理且在 `curr_frame[y - scroll_delta]` 处高度吻合（随滚动上移的正文），
///   自动向下收缩跳过这些动态正文行，或直接归零，杜绝普通无底栏页面正文腰斩截断；
/// - 首次「从 0 突然跳高」防护：尚未确认底栏历史且候选区 0 有效纹理行（大段纯色底边）时直接拒绝。
pub fn verify_and_clamp_sticky_bottom_trim(
    prev_frame: &ImageBuf,
    curr_frame: &ImageBuf,
    proposed_trim_rows: i32,
    scroll_delta: i32,
    known_sticky_bottom_hits: i32,
) -> StickyBottomVerifyResult {
    let mut out = StickyBottomVerifyResult {
        overall_zero_mad: 999.0,
        ..Default::default()
    };
    if proposed_trim_rows <= 0
        || prev_frame.width() == 0
        || prev_frame.height() == 0
        || prev_frame.width() != curr_frame.width()
        || prev_frame.height() != curr_frame.height()
    {
        return out;
    }

    let prev_bgr = to_tight_bgr8(prev_frame);
    let curr_bgr = to_tight_bgr8(curr_frame);
    let rows = curr_bgr.height() as usize;
    let cols = curr_bgr.width() as usize;
    let cand_max = (proposed_trim_rows as usize).min(rows.saturating_sub(1));
    if cand_max == 0 {
        return out;
    }

    let (roi_x_u, roi_w_u) = compute_content_horiz_roi(cols as u32);
    let roi_x = roi_x_u as usize;
    let roi_w = roi_w_u as usize;
    if roi_w == 0 {
        return out;
    }

    let start_y = rows - cand_max;
    let num_blocks = (roi_w / 32).clamp(1, 8);
    let step_x = (roi_w / 240).max(1);

    let Some(prev_bot_roi) = crop_rect_bgr(&prev_bgr, roi_x, start_y, roi_w, cand_max) else {
        return out;
    };
    let prev_bot_act = compute_row_activity(&prev_bot_roi);

    let mut zero_mad = vec![999.0_f64; cand_max];
    let mut row_static = vec![0u8; cand_max];
    let mut shifted_mad = vec![999.0_f64; cand_max];
    let mut row_shifted_match = vec![0u8; cand_max];

    for i in 0..cand_max {
        let y = start_y + i;
        let p_row = prev_bgr.row(y as u32);
        let c_row = curr_bgr.row(y as u32);

        let mut row_sum = 0.0_f64;
        let mut static_blocks = 0usize;
        for b in 0..num_blocks {
            let x0 = (b * roi_w) / num_blocks;
            let x1 = ((b + 1) * roi_w) / num_blocks;
            let bw = x1.saturating_sub(x0).max(1);
            let mut b_sum = 0.0_f64;
            for x in x0..x1 {
                let off = (roi_x + x) * 3;
                b_sum += ((i32::from(p_row[off]) - i32::from(c_row[off])).abs()
                    + (i32::from(p_row[off + 1]) - i32::from(c_row[off + 1])).abs()
                    + (i32::from(p_row[off + 2]) - i32::from(c_row[off + 2])).abs()) as f64
                    / 3.0;
            }
            row_sum += b_sum;
            if b_sum / (bw as f64) < 2.8 {
                static_blocks += 1;
            }
        }

        let z_mad = row_sum / (roi_w as f64);
        zero_mad[i] = z_mad;
        if z_mad <= 3.6 || (static_blocks * 4 >= num_blocks * 3 && z_mad <= 5.5) {
            row_static[i] = 1;
        }

        if prev_bot_act[i] != 0 && scroll_delta >= 3 && y >= (scroll_delta as usize) {
            let c_shift_row = curr_bgr.row((y - scroll_delta as usize) as u32);
            let mut s_sum = 0.0_f64;
            let mut s_cnt = 0usize;
            let mut x = 0usize;
            while x < roi_w {
                let off = (roi_x + x) * 3;
                s_sum += ((i32::from(p_row[off]) - i32::from(c_shift_row[off])).abs()
                    + (i32::from(p_row[off + 1]) - i32::from(c_shift_row[off + 1])).abs()
                    + (i32::from(p_row[off + 2]) - i32::from(c_shift_row[off + 2])).abs()) as f64
                    / 3.0;
                s_cnt += 1;
                x += step_x;
            }
            let s_mad = if s_cnt > 0 { s_sum / (s_cnt as f64) } else { 999.0 };
            shifted_mad[i] = s_mad;
            if s_mad <= 4.5 {
                row_shifted_match[i] = 1;
            }
        }
    }

    // 1. 从候选区域顶边向下收缩：剥离任何非静止行或已实证随滚动上移的动态纹理正文行
    let mut keep_start_idx = 0usize;
    while keep_start_idx < cand_max {
        let is_moving_text_top = prev_bot_act[keep_start_idx] != 0
            && row_shifted_match[keep_start_idx] != 0
            && (known_sticky_bottom_hits == 0
                || shifted_mad[keep_start_idx] + 0.5 < zero_mad[keep_start_idx]);
        if row_static[keep_start_idx] == 0 || is_moving_text_top {
            keep_start_idx += 1;
            continue;
        }
        break;
    }

    // 尚未确认固定底栏历史时，检查上方纯色间隙下方是否紧接 >= 2 条随滚动上移的正文行
    if known_sticky_bottom_hits == 0 && keep_start_idx < cand_max {
        let mut last_moving_idx: Option<usize> = None;
        let mut moving_count = 0usize;
        for i in keep_start_idx..cand_max {
            if prev_bot_act[i] != 0 && row_shifted_match[i] != 0 {
                moving_count += 1;
                last_moving_idx = Some(i);
            }
        }
        if moving_count >= 2
            && let Some(lmi) = last_moving_idx
        {
            keep_start_idx = lmi + 1;
            while keep_start_idx < cand_max && row_static[keep_start_idx] == 0 {
                keep_start_idx += 1;
            }
        }
    }

    let final_h = cand_max.saturating_sub(keep_start_idx);
    if final_h == 0 {
        out.rejected_as_moving_content = true;
        return out;
    }

    let mut static_count = 0usize;
    let mut zero_mad_sum = 0.0_f64;
    let mut active_count = 0usize;
    let mut shifted_match_count = 0usize;
    for i in keep_start_idx..cand_max {
        if row_static[i] != 0 {
            static_count += 1;
        }
        zero_mad_sum += zero_mad[i];
        if prev_bot_act[i] != 0 {
            active_count += 1;
            if row_shifted_match[i] != 0 {
                shifted_match_count += 1;
            }
        }
    }

    out.static_row_ratio = (static_count as f64) / (final_h as f64);
    out.overall_zero_mad = zero_mad_sum / (final_h as f64);
    out.active_rows = active_count as i32;
    out.shifted_matched_active_rows = shifted_match_count as i32;

    // 2. 全局双帧原地静止实证锁：静止比例 >= 85% 且整体均差 <= 4.0
    if out.static_row_ratio < 0.85 || out.overall_zero_mad > 4.0 {
        out.rejected_as_moving_content = true;
        return out;
    }

    // 3. 反动态正文移动校验：若超过半数纹理行实际随滚动上移了 scroll_delta，绝非固定底栏
    if active_count >= 3 && shifted_match_count * 100 >= active_count * 50 {
        out.rejected_as_moving_content = true;
        return out;
    }

    // 4. 首次“从 0 突然跳高”防护：无有效纹理行（纯色底边）绝不腰斩正文
    if known_sticky_bottom_hits == 0 && active_count == 0 {
        out.rejected_as_moving_content = true;
        return out;
    }

    out.verified_trim_rows = final_h as i32;
    out
}

/// 加固 3：24~55px 短段紧邻尾部防重核验（1:1 对齐 `main:ScrollStitchGuards.h:748-857`）。
///
/// 返回 `(is_duplicate, best_zncc_score)`，拦截 2~3 行文字重影并 100% 豁免周期重复表格与低纹理空白。
pub fn is_short_duplicate_segment_in_tail(
    tail_window: &ImageBuf,
    new_dynamic: &ImageBuf,
) -> (bool, f64) {
    if tail_window.width() == 0
        || new_dynamic.width() == 0
        || tail_window.width() != new_dynamic.width()
    {
        return (false, 0.0);
    }

    let tail_bgr = to_tight_bgr8(tail_window);
    let dyn_bgr = to_tight_bgr8(new_dynamic);
    let new_h = dyn_bgr.height() as usize;
    let tail_h = tail_bgr.height() as usize;
    if (new_h as i32) < MIN_SHORT_DUP_SEGMENT_ROWS
        || (new_h as i32) >= LONG_DUP_SEGMENT_ROWS
        || tail_h < new_h + 6
    {
        return (false, 0.0);
    }

    let (roi_x_u, roi_w_u) = compute_content_horiz_roi(dyn_bgr.width());
    let roi_x = roi_x_u as usize;
    let roi_w = roi_w_u as usize;
    if roi_w < 48 {
        return (false, 0.0);
    }

    let Some(dyn_roi) = crop_rect_bgr(&dyn_bgr, roi_x, 0, roi_w, new_h) else {
        return (false, 0.0);
    };
    if compute_frame_texture_std(&dyn_roi) < 3.5 {
        return (false, 0.0);
    }

    let dyn_act = compute_row_activity(&dyn_roi);
    let dyn_active_count = dyn_act.iter().filter(|&&f| f != 0).count();
    if dyn_active_count < 8 {
        return (false, 0.0);
    }

    let dyn_gray = dyn_roi.convert_to(PixelFormat::Gray8).to_tight();

    // 1. 段内自相似周期表格豁免（适配行高极密的重复数据行）
    if new_h >= 32 {
        let probe_h = (new_h / 2).clamp(14, 24);
        let search_start = (new_h - probe_h).min(10usize.max(probe_h / 2));
        let search_h = new_h.saturating_sub(search_start);
        if search_h >= probe_h
            && let Some(self_tpl_bgr) = crop_rows_bgr(&dyn_roi, 0, probe_h)
            && compute_frame_texture_std(&self_tpl_bgr) >= 3.0
        {
            let tpl_slice = &dyn_gray.as_bytes()[..roi_w * probe_h];
            let search_slice = &dyn_gray.as_bytes()[roi_w * search_start..roi_w * new_h];
            if let Some(self_map) =
                zncc_match_gray_u8(search_slice, roi_w, search_h, tpl_slice, roi_w, probe_h)
            {
                let self_max = self_map
                    .scores
                    .iter()
                    .copied()
                    .fold(f32::NEG_INFINITY, f32::max);
                if self_max >= 0.90 {
                    return (false, 0.0);
                }
            }
        }
    }

    // 2. 仅搜索已拼接长图最末尾 min(tail_h, max(new_h * 4, 240)) 像素的紧邻局部窗口
    let local_win_h = tail_h.min((new_h * 4).max(240));
    if local_win_h < new_h {
        return (false, 0.0);
    }
    let Some(local_tail) = crop_rect_bgr(&tail_bgr, roi_x, tail_h - local_win_h, roi_w, local_win_h)
    else {
        return (false, 0.0);
    };
    let tail_gray = local_tail.convert_to(PixelFormat::Gray8).to_tight();

    let Some(res) = zncc_match_gray_u8(
        tail_gray.as_bytes(),
        roi_w,
        local_win_h,
        dyn_gray.as_bytes(),
        roi_w,
        new_h,
    ) else {
        return (false, 0.0);
    };

    let mut best_score = -1.0_f64;
    let mut best_y = 0usize;
    for (y, &sc) in res.scores.iter().enumerate() {
        let sc_f = f64::from(sc);
        if sc_f > best_score {
            best_score = sc_f;
            best_y = y;
        }
    }
    if best_score < 0.94 {
        return (false, best_score.max(0.0));
    }

    // 3. 局部尾部多峰周期表格豁免：若 <= 240px 尾部出现 >= 2 个独立高相关峰 (>= 0.90)，绝不误拦截
    {
        let mut work = res.scores.clone();
        let sup_radius = 12usize.max((new_h / 2).min(24));
        let mut high_peak_count = 0usize;
        for _ in 0..4 {
            let mut pk_val = -1.0_f32;
            let mut pk_y = 0usize;
            for (y, &v) in work.iter().enumerate() {
                if v > pk_val {
                    pk_val = v;
                    pk_y = y;
                }
            }
            if pk_val < 0.90 {
                break;
            }
            high_peak_count += 1;
            let s_top = pk_y.saturating_sub(sup_radius);
            let s_bot = work.len().min(pk_y + sup_radius + 1);
            for slot in &mut work[s_top..s_bot] {
                *slot = -1.0;
            }
        }
        if high_peak_count >= 2 {
            return (false, best_score);
        }
    }

    // 4. 原分辨率严苛逐像素双轨核验
    let Some(matched_patch) = crop_rows_bgr(&local_tail, best_y, new_h) else {
        return (false, best_score);
    };
    let patch_act = compute_row_activity(&matched_patch);
    let dup_ver = evaluate_overlap_on_x_range(
        &matched_patch,
        &dyn_roi,
        &patch_act,
        &dyn_act,
        0,
        new_h,
        0,
        0,
        roi_w,
    );
    if dup_ver.active_rows < 8
        || dup_ver.active_ncc < 0.97
        || dup_ver.active_inlier_ratio < 0.97
        || dup_ver.active_trimmed_mad > 3.5
    {
        return (false, best_score);
    }

    // 5. 全纹理行严检：误匹配率 <= 2%，杜绝放过 1 行不同文字的近似卡片
    let mut mismatched_active_rows = 0i32;
    for r in 0..new_h {
        if patch_act[r] == 0 && dyn_act[r] == 0 {
            continue;
        }
        if row_mean_absdiff_bgr(matched_patch.row(r as u32), dyn_roi.row(r as u32)) > 3.5 {
            mismatched_active_rows += 1;
        }
    }
    let is_dup = mismatched_active_rows * 100 <= dup_ver.active_rows * 2;
    (is_dup, best_score)
}

/// 统一尾部防重检测入口（1:1 对齐 `main:ScrollCapture.cpp:655-755`）：
/// - `24..=55px` 短段转发 `is_short_duplicate_segment_in_tail`；
/// - `>= 56px` 长段执行周期表格豁免 + 排除接缝末 6px + ZNCC + 双轨严检 + 全纹理行 `<= 3%` 复核。
pub fn is_duplicate_segment_in_tail(
    tail_window: &ImageBuf,
    new_dynamic: &ImageBuf,
) -> (bool, f64) {
    if tail_window.width() == 0
        || new_dynamic.width() == 0
        || tail_window.width() != new_dynamic.width()
    {
        return (false, 0.0);
    }
    let new_h = new_dynamic.height() as i32;
    if (MIN_SHORT_DUP_SEGMENT_ROWS..LONG_DUP_SEGMENT_ROWS).contains(&new_h) {
        return is_short_duplicate_segment_in_tail(tail_window, new_dynamic);
    }
    let tail_h = tail_window.height() as i32;
    if new_h < LONG_DUP_SEGMENT_ROWS || tail_h < new_h + 24 {
        return (false, 0.0);
    }

    let tail_bgr = to_tight_bgr8(tail_window);
    let dyn_bgr = to_tight_bgr8(new_dynamic);
    let new_hu = new_h as usize;
    let tail_hu = tail_h as usize;
    let (roi_x_u, roi_w_u) = compute_content_horiz_roi(dyn_bgr.width());
    let roi_x = roi_x_u as usize;
    let roi_w = roi_w_u as usize;
    if roi_w < 48 {
        return (false, 0.0);
    }

    let Some(dyn_roi) = crop_rect_bgr(&dyn_bgr, roi_x, 0, roi_w, new_hu) else {
        return (false, 0.0);
    };
    if compute_frame_texture_std(&dyn_roi) < 3.5 {
        return (false, 0.0);
    }

    let dyn_act = compute_row_activity(&dyn_roi);
    let dyn_active_count = dyn_act.iter().filter(|&&f| f != 0).count();
    if dyn_active_count < 14 {
        return (false, 0.0);
    }
    let dyn_gray = dyn_roi.convert_to(PixelFormat::Gray8).to_tight();

    // 周期性重复表格豁免检测
    if new_hu >= 80 {
        let probe_h = (new_hu / 3).clamp(24, 48);
        let search_start = (new_hu - probe_h).min(14usize.max(probe_h / 2));
        let search_h = new_hu.saturating_sub(search_start);
        if search_h >= probe_h
            && let Some(self_tpl_bgr) = crop_rows_bgr(&dyn_roi, 0, probe_h)
            && compute_frame_texture_std(&self_tpl_bgr) >= 3.0
        {
            let tpl_slice = &dyn_gray.as_bytes()[..roi_w * probe_h];
            let search_slice = &dyn_gray.as_bytes()[roi_w * search_start..roi_w * new_hu];
            if let Some(self_map) =
                zncc_match_gray_u8(search_slice, roi_w, search_h, tpl_slice, roi_w, probe_h)
            {
                let self_max = self_map
                    .scores
                    .iter()
                    .copied()
                    .fold(f32::NEG_INFINITY, f32::max);
                if self_max >= 0.90 {
                    return (false, 0.0);
                }
            }
        }
    }

    // 排除距离最末尾 < 6px 的接缝边界自身
    let search_limit_h = tail_hu.saturating_sub(6);
    if search_limit_h < new_hu {
        return (false, 0.0);
    }
    let Some(tail_roi) = crop_rect_bgr(&tail_bgr, roi_x, 0, roi_w, search_limit_h) else {
        return (false, 0.0);
    };
    let tail_gray = tail_roi.convert_to(PixelFormat::Gray8).to_tight();

    let Some(full_res) = zncc_match_gray_u8(
        tail_gray.as_bytes(),
        roi_w,
        search_limit_h,
        dyn_gray.as_bytes(),
        roi_w,
        new_hu,
    ) else {
        return (false, 0.0);
    };

    let mut best_score = -1.0_f64;
    let mut best_y = 0usize;
    for (y, &sc) in full_res.scores.iter().enumerate() {
        let sc_f = f64::from(sc);
        if sc_f > best_score {
            best_score = sc_f;
            best_y = y;
        }
    }
    if best_score < 0.89 {
        return (false, best_score.max(0.0));
    }

    let Some(matched_patch) = crop_rows_bgr(&tail_roi, best_y, new_hu) else {
        return (false, best_score);
    };
    let patch_act = compute_row_activity(&matched_patch);
    let dup_ver = evaluate_overlap_on_x_range(
        &matched_patch,
        &dyn_roi,
        &patch_act,
        &dyn_act,
        0,
        new_hu,
        0,
        0,
        roi_w,
    );
    if dup_ver.active_rows < 12
        || dup_ver.active_ncc < 0.96
        || dup_ver.active_inlier_ratio < 0.96
        || dup_ver.active_trimmed_mad > 4.2
    {
        return (false, best_score);
    }

    let mut mismatched_active_rows = 0i32;
    for r in 0..new_hu {
        if patch_act[r] == 0 && dyn_act[r] == 0 {
            continue;
        }
        if row_mean_absdiff_bgr(matched_patch.row(r as u32), dyn_roi.row(r as u32)) > 4.5 {
            mismatched_active_rows += 1;
        }
    }
    let is_dup = mismatched_active_rows * 100 <= dup_ver.active_rows * 3;
    (is_dup, best_score)
}

fn row_mean_absdiff_bgr(a: &[u8], b: &[u8]) -> f64 {
    let n = a.len().min(b.len());
    if n == 0 {
        return 999.0;
    }
    let mut sum = 0u64;
    for i in 0..n {
        sum += u64::from(a[i].abs_diff(b[i]));
    }
    (sum as f64) / (n as f64)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn make_unique_doc(w: u32, h: u32) -> ImageBuf {
        let mut doc = ImageBuf::new_zeroed(w, h, PixelFormat::Bgr8).unwrap();
        for y in 0..h {
            let row = doc.row_mut(y);
            for x in 0..w {
                let hval = (x.wrapping_mul(374_761_393) ^ y.wrapping_mul(668_265_263)) >> 24;
                let line_band = if (y % 18) >= 4 && (y % 18) <= 12 {
                    let word = ((x.wrapping_add(y.wrapping_mul(13))) % 23) < 9;
                    if word { 110 } else { 18 }
                } else {
                    0
                };
                let off = (x as usize) * 3;
                row[off] = ((45 + (hval % 70) + line_band) % 255) as u8;
                row[off + 1] = ((55 + ((hval * 5) % 80) + line_band / 2) % 255) as u8;
                row[off + 2] = ((65 + ((hval * 11) % 90) + (y % 37)) % 255) as u8;
            }
        }
        doc
    }

    #[test]
    fn guard2_sticky_bottom_double_frame_lock_rejects_moving_body_and_solid_jump() {
        let doc = make_unique_doc(240, 420);
        let view_h = 180u32;
        let delta = 40i32;

        // 场景 A：无固定底栏、底部正文正常随滚动上移 40px -> 双帧锁必须归零拒绝
        let prev = crop_rows_bgr(&doc, 0, view_h as usize).unwrap();
        let curr = crop_rows_bgr(&doc, delta as usize, view_h as usize).unwrap();
        let res_moving = verify_and_clamp_sticky_bottom_trim(&prev, &curr, 44, delta, 0);
        assert_eq!(res_moving.verified_trim_rows, 0);
        assert!(res_moving.rejected_as_moving_content);

        // 场景 B：首次从 0 突然跳高，底部为 40px 纯色空白（0 有效纹理行）-> 绝不可误判固定底栏腰斩正文
        let mut prev_blank = prev.clone();
        let mut curr_blank = curr.clone();
        for y in (view_h - 40)..view_h {
            prev_blank.row_mut(y).fill(245);
            curr_blank.row_mut(y).fill(245);
        }
        let res_blank = verify_and_clamp_sticky_bottom_trim(&prev_blank, &curr_blank, 40, delta, 0);
        assert_eq!(res_blank.verified_trim_rows, 0);
        assert!(res_blank.rejected_as_moving_content);

        // 场景 C：真实固定底栏（36px 高含真实图标/文字纹理，原地静止）-> 精确放行 ~36px，并自动剥离上方动态正文行
        let mut prev_footer = prev.clone();
        let mut curr_footer = curr.clone();
        for y in (view_h - 36)..view_h {
            for target in [&mut prev_footer, &mut curr_footer] {
                let row = target.row_mut(y);
                for x in 0..240u32 {
                    let off = (x as usize) * 3;
                    let is_btn = (30..=110).contains(&x)
                        && ((view_h - 28)..=(view_h - 10)).contains(&y)
                        && ((x + y) % 4 == 0);
                    let px = if is_btn { [240, 210, 80] } else { [34, 38, 46] };
                    row[off..off + 3].copy_from_slice(&px);
                }
            }
        }
        let res_footer =
            verify_and_clamp_sticky_bottom_trim(&prev_footer, &curr_footer, 54, delta, 0);
        assert!(
            !res_footer.rejected_as_moving_content,
            "true static textured footer must be verified: {res_footer:?}"
        );
        assert!(
            (32..=38).contains(&res_footer.verified_trim_rows),
            "expected ~36px verified footer, got {}",
            res_footer.verified_trim_rows
        );
    }

    #[test]
    fn guard3_short_duplicate_blocks_24_to_55px_repeat_and_exempts_periodic_table() {
        let doc = make_unique_doc(240, 320);
        let tail = crop_rows_bgr(&doc, 0, 240).unwrap();

        // 1. 真正重复的 36px 短段（已在尾部第 170..206 行出现）-> 必须拦截
        let dup_36 = crop_rows_bgr(&tail, 170, 36).unwrap();
        let (is_dup, score) = is_short_duplicate_segment_in_tail(&tail, &dup_36);
        assert!(is_dup, "36px repeated segment must be blocked (score={score})");
        assert!(score >= 0.94);

        // 2. 全新的 36px 唯一正文段 -> 必须放行
        let fresh_36 = crop_rows_bgr(&doc, 260, 36).unwrap();
        let (is_fresh_dup, _) = is_short_duplicate_segment_in_tail(&tail, &fresh_36);
        assert!(!is_fresh_dup, "fresh 36px segment must pass");

        // 3. 周期性重复表格（每 18px 行高完全相同）-> 必须豁免（绝不误拦合法重复表格）
        let row_unit = crop_rows_bgr(&doc, 40, 18).unwrap();
        let mut periodic_tail = ImageBuf::new_zeroed(240, 216, PixelFormat::Bgr8).unwrap();
        for rep in 0..12u32 {
            for r in 0..18u32 {
                periodic_tail
                    .row_mut(rep * 18 + r)
                    .copy_from_slice(row_unit.row(r));
            }
        }
        let periodic_new_36 = crop_rows_bgr(&periodic_tail, 0, 36).unwrap();
        let (is_table_dup, _) =
            is_short_duplicate_segment_in_tail(&periodic_tail, &periodic_new_36);
        assert!(
            !is_table_dup,
            "periodic table rows must be exempted from short duplicate blocking"
        );
    }
}

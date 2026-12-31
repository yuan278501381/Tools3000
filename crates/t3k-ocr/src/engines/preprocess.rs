//! OCR 图像抗干扰预处理管线（纯 Rust，零 OpenCV 依赖）：
//! - 红章通道抑制 (`suppress_red_stamp_for_ocr`)
//! - 斜向浅色水印抑制 (`suppress_diagonal_watermark_for_ocr`)
//! - 局部暗条 / 暗底代码徽章对比度救援 (`enhance_local_dark_bands_for_ocr`)
//! - 代码编辑器左侧行号槽隔离 (`isolate_code_gutter_for_ocr` + 版面行号槽检测)

use crate::engines::winrt_ocr::{apply_clahe_gray8, is_dark_background_image};
use crate::policy::homoglyph::estimate_region_background_color;
use crate::types::{OcrImage, OcrPixelFormat, PixelRect};

/// OCR 预处理流水线执行诊断报告。
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct OcrPreprocessReport {
    pub red_stamp_suppressed: bool,
    pub watermark_suppressed: bool,
    pub local_dark_bands_enhanced: bool,
    pub code_gutter_x: Option<u32>,
}

impl OcrPreprocessReport {
    #[inline]
    pub const fn any_applied(&self) -> bool {
        self.red_stamp_suppressed
            || self.watermark_suppressed
            || self.local_dark_bands_enhanced
            || self.code_gutter_x.is_some()
    }
}

#[inline]
fn is_pure_red_stamp_pixel(b: u8, g: u8, r: u8) -> bool {
    let gb_max = g.max(b);
    let excess = r.saturating_sub(gb_max);
    r >= 135
        && excess >= 45
        && (u32::from(r) * 100) >= (u32::from(g) * 138)
        && (u32::from(r) * 100) >= (u32::from(b) * 138)
}

#[inline]
fn is_red_halo_pixel(b: u8, g: u8, r: u8) -> bool {
    let gb_max = g.max(b);
    r >= 115 && r.saturating_sub(gb_max) >= 26
}

/// 红章通道抑制：当检测到显著红章墨迹时，提取红通道并抬升纯红印泥至纸白底，
/// 同时保留印章覆盖下的黑/深蓝正文笔画（`R` 低亮度不被漂白）。
pub fn suppress_red_stamp_for_ocr(image: &OcrImage) -> (OcrImage, bool) {
    if image.is_empty() || image.format == OcrPixelFormat::Gray8 {
        return (image.clone(), false);
    }
    let ch = image.channels();
    let step = ((image.width.max(image.height)) / 240).max(1);
    let mut red_hits = 0usize;
    let mut total_samples = 0usize;

    let mut y = 0u32;
    while y < image.height {
        let row = image.row(y);
        let mut x = 0u32;
        while x < image.width {
            let px = &row[(x as usize) * ch..(x as usize + 1) * ch];
            if is_pure_red_stamp_pixel(px[0], px[1], px[2]) {
                red_hits += 1;
            }
            total_samples += 1;
            x += step;
        }
        y += step;
    }

    if total_samples == 0 || red_hits < 6 || (red_hits * 1000) < total_samples * 2 {
        return (image.clone(), false);
    }

    // 估计周围纸张安全亮底（作为印章漂白目标上限）
    let bg = estimate_region_background_color(
        image,
        PixelRect::new(0, 0, image.width as i32, image.height as i32),
        64,
        64,
    );
    let paper_luma = if bg.valid {
        let pb = bg.color[0];
        let pg = bg.color[1];
        let pr = bg.color[2];
        let bg_luma = ((29 * u32::from(pb) + 150 * u32::from(pg) + 77 * u32::from(pr)) >> 8) as u8;
        bg_luma.max(225)
    } else {
        245
    };

    let mut out = image.clone();
    let out_w = out.width as usize;
    let out_h = out.height;
    let mut modified_pixels = 0usize;
    for py in 0..out_h {
        let row = out.row_mut(py);
        for px_idx in 0..out_w {
            let off = px_idx * ch;
            let b = row[off];
            let g = row[off + 1];
            let r = row[off + 2];

            if is_pure_red_stamp_pixel(b, g, r) {
                let gb_max = g.max(b);
                let excess = r.saturating_sub(gb_max);
                // 纯红印泥：高 R 且低 G/B -> 抬升至纸张亮底；被红章叠加的深黑字迹 (r < 145 && gb_max < 80) 保持暗红通道值
                let target = if r >= 152 && gb_max <= 125 {
                    let lifted = f32::from(r) + f32::from(excess) * 0.65;
                    (lifted.round() as u8).clamp(215, paper_luma)
                } else {
                    // 红章覆盖下的深色印刷文字笔画：仅提取偏暗的红通道，避免与红印泥混色
                    ((u32::from(r) * 7 + u32::from(gb_max) * 3) / 10).min(255) as u8
                };
                row[off] = target;
                row[off + 1] = target;
                row[off + 2] = target;
                modified_pixels += 1;
            } else if is_red_halo_pixel(b, g, r) {
                let lifted = r.max(195).min(paper_luma);
                row[off] = lifted;
                row[off + 1] = lifted;
                row[off + 2] = lifted;
                modified_pixels += 1;
            }
        }
    }

    if modified_pixels < 16 {
        return (image.clone(), false);
    }
    (out, true)
}

/// 斜向浅色水印抑制：针对亮底文档上的中浅灰斜向水印（与深色正文存在明显亮度分层），
/// 在确认 5x5 邻域无深色文字核心像素（保护反锯齿边缘）后将其平滑回纸白底。
pub fn suppress_diagonal_watermark_for_ocr(image: &OcrImage) -> (OcrImage, bool) {
    if image.is_empty() || image.width < 24 || image.height < 24 || is_dark_background_image(image)
    {
        return (image.clone(), false);
    }
    let gray = image.to_gray8();
    let w = gray.width as usize;
    let h = gray.height as usize;

    // 统计亮度分位数与背景亮度
    let mut hist = [0u32; 256];
    for &v in &gray.data {
        hist[v as usize] += 1;
    }
    let total = gray.data.len() as u32;
    if total == 0 {
        return (image.clone(), false);
    }

    let mut acc = 0u32;
    let mut bg_luma = 250u8;
    let mut dark_core_count = 0u32;
    let mut mid_wm_candidates = 0u32;
    for (lum, &cnt) in hist.iter().enumerate() {
        acc += cnt;
        if lum < 115 {
            dark_core_count += cnt;
        } else if (162..=226).contains(&lum) {
            mid_wm_candidates += cnt;
        }
        if acc >= (total * 85) / 100 && bg_luma == 250 {
            bg_luma = lum as u8;
        }
    }

    // 必须处于亮底环境且同时存在深色正文核与一定比例的浅色水印候选像素
    if bg_luma < 215
        || dark_core_count < (total / 400).max(16)
        || mid_wm_candidates < (total / 160).max(40)
    {
        return (image.clone(), false);
    }

    let wm_low = 160u8;
    let wm_high = bg_luma.saturating_sub(18);
    if wm_high <= wm_low + 8 {
        return (image.clone(), false);
    }

    // 标记受保护的深色文字核心及 2px 反锯齿护城河（5x5 邻域）
    let mut protected = vec![false; w * h];
    for y in 0..h {
        let row = gray.row(y as u32);
        for (x, &luma) in row.iter().enumerate() {
            if luma < 125 {
                let y0 = y.saturating_sub(2);
                let y1 = (y + 2).min(h - 1);
                let x0 = x.saturating_sub(2);
                let x1 = (x + 2).min(w - 1);
                for py in y0..=y1 {
                    let base = py * w;
                    for slot in &mut protected[base + x0..=base + x1] {
                        *slot = true;
                    }
                }
            }
        }
    }

    let mut out = image.clone();
    let ch = out.channels();
    let mut suppressed = 0usize;
    let paper_floor = bg_luma.saturating_sub(10);
    for y in 0..h {
        let g_row = gray.row(y as u32);
        let d_row = out.row_mut(y as u32);
        let y_up = y.saturating_sub(10);
        let y_dn = (y + 10).min(h - 1);
        let up_row = gray.row(y_up as u32);
        let dn_row = gray.row(y_dn as u32);
        for (x, &v) in g_row.iter().enumerate() {
            if !protected[y * w + x] && v >= wm_low && v <= wm_high {
                // 仅抑制细/中斜线水印笔画，绝不漂白大块纯色灰底侧栏/行号槽
                let x_lt = x.saturating_sub(10);
                let x_rt = (x + 10).min(w - 1);
                let near_paper = g_row[x_lt] >= paper_floor
                    || g_row[x_rt] >= paper_floor
                    || up_row[x] >= paper_floor
                    || dn_row[x] >= paper_floor;
                if !near_paper {
                    continue;
                }
                suppressed += 1;
                let off = x * ch;
                for c in 0..ch.min(3) {
                    d_row[off + c] = bg_luma;
                }
            }
        }
    }

    if suppressed < 48 {
        return (image.clone(), false);
    }
    (out, true)
}

/// 局部暗条对比度救援：专门针对亮色网页/文档中嵌入的局部深色代码徽章/暗色侧栏/深底横条，
/// 对全局亮图中的局部暗区块（`tile_mean < 100 && dark_ratio >= 0.52`）单独执行反相与 8x8 CLAHE，
/// 使浅灰/亮色字转为清晰黑底白字翻转态，避免全图平均亮度掩盖局部暗块。
pub fn enhance_local_dark_bands_for_ocr(image: &OcrImage) -> (OcrImage, bool) {
    if image.is_empty() || image.width < 32 || image.height < 20 {
        return (image.clone(), false);
    }
    // 全图已属暗底时交由通用暗底增强流程，此处专注混合明暗图的局部暗条救援
    if is_dark_background_image(image) {
        return (image.clone(), false);
    }

    let gray = image.to_gray8();
    let w = gray.width as usize;
    let h = gray.height as usize;

    let tile_w = 24usize.min(w.max(16));
    let tile_h = 16usize.min(h.max(12));
    let gx_cnt = w.div_ceil(tile_w);
    let gy_cnt = h.div_ceil(tile_h);
    let mut is_dark_tile = vec![false; gx_cnt * gy_cnt];
    let mut is_seed_tile = vec![false; gx_cnt * gy_cnt];
    let mut dark_tile_hits = 0usize;

    for gy in 0..gy_cnt {
        let y0 = gy * tile_h;
        let y1 = (y0 + tile_h).min(h);
        for gx in 0..gx_cnt {
            let x0 = gx * tile_w;
            let x1 = (x0 + tile_w).min(w);
            let mut sum = 0u64;
            let mut dark_cnt = 0u64;
            let mut bright_cnt = 0u64;
            let mut cnt = 0u64;
            for y in y0..y1 {
                let row = gray.row(y as u32);
                for &v in &row[x0..x1] {
                    sum += u64::from(v);
                    if v < 95 {
                        dark_cnt += 1;
                    } else if v > 135 {
                        bright_cnt += 1;
                    }
                    cnt += 1;
                }
            }
            if cnt > 0 {
                let mean = (sum as f32) / (cnt as f32);
                let dark_ratio = (dark_cnt as f32) / (cnt as f32);
                let bright_ratio = (bright_cnt as f32) / (cnt as f32);
                if mean < 105.0 && dark_ratio >= 0.45 {
                    is_dark_tile[gy * gx_cnt + gx] = true;
                    if bright_ratio >= 0.025 {
                        is_seed_tile[gy * gx_cnt + gx] = true;
                        dark_tile_hits += 1;
                    }
                }
            }
        }
    }

    if dark_tile_hits == 0 {
        return (image.clone(), false);
    }

    // 仅保留与“含亮字暗块种子”相连通的暗底块，避免纯黑装饰条被误反相，同时覆盖徽章内边距暗边
    let mut active_tile = is_seed_tile.clone();
    for gy in 0..gy_cnt {
        for gx in 0..gx_cnt {
            let idx = gy * gx_cnt + gx;
            if !is_dark_tile[idx] || active_tile[idx] {
                continue;
            }
            let mut has_seed_nb = false;
            for dy in -1isize..=1 {
                for dx in -1isize..=1 {
                    if dy == 0 && dx == 0 {
                        continue;
                    }
                    let ny = gy as isize + dy;
                    let nx = gx as isize + dx;
                    if ny >= 0
                        && nx >= 0
                        && (ny as usize) < gy_cnt
                        && (nx as usize) < gx_cnt
                        && is_seed_tile[(ny as usize) * gx_cnt + (nx as usize)]
                    {
                        has_seed_nb = true;
                    }
                }
            }
            if has_seed_nb {
                active_tile[idx] = true;
            }
        }
    }

    let mut roi_x0 = w;
    let mut roi_y0 = h;
    let mut roi_x1 = 0usize;
    let mut roi_y1 = 0usize;
    for gy in 0..gy_cnt {
        for gx in 0..gx_cnt {
            if active_tile[gy * gx_cnt + gx] {
                roi_x0 = roi_x0.min(gx * tile_w);
                roi_y0 = roi_y0.min(gy * tile_h);
                roi_x1 = roi_x1.max(((gx + 1) * tile_w).min(w));
                roi_y1 = roi_y1.max(((gy + 1) * tile_h).min(h));
            }
        }
    }
    let roi = PixelRect::new(
        roi_x0 as i32,
        roi_y0 as i32,
        (roi_x1 - roi_x0) as i32,
        (roi_y1 - roi_y0) as i32,
    );
    let roi_inv = gray.crop(roi).map(|c| c.invert()).unwrap_or_else(|| gray.invert());
    let roi_clahe = apply_clahe_gray8(&roi_inv, 2.2, 4, 4);

    let mut out = image.clone();
    let ch = out.channels();

    for gy in 0..gy_cnt {
        let y0 = gy * tile_h;
        let y1 = (y0 + tile_h).min(h);
        for gx in 0..gx_cnt {
            if !active_tile[gy * gx_cnt + gx] {
                continue;
            }
            let x0 = gx * tile_w;
            let x1 = (x0 + tile_w).min(w);
            for y in y0..y1 {
                let ry = (y - roi_y0) as u32;
                let inv_row = roi_inv.row(ry);
                let cl_row = roi_clahe.row(ry);
                let d_row = out.row_mut(y as u32);
                for x in x0..x1 {
                    let rx = x - roi_x0;
                    let v_inv = inv_row[rx];
                    // 局部暗背景反相后若属亮背景区 (>=190)，高权重保留反相亮底，避免 CLAHE 直方图裁剪把纯白底拉灰
                    let v = if v_inv >= 190 {
                        v_inv
                    } else {
                        ((f32::from(cl_row[rx]) * 0.45 + f32::from(v_inv) * 0.55).round() as u8)
                            .clamp(0, 255)
                    };
                    let off = x * ch;
                    for c in 0..ch.min(3) {
                        d_row[off + c] = v;
                    }
                }
            }
        }
    }

    (out, true)
}

/// 代码编辑器左侧行号槽图像级隔离：扫描左边缘 `3%..22%` 区域内的长竖向行号槽背景跃变/细分隔线，
/// 在该分隔位置插入 3px 亮色隔离带，避免 DBNet / WinRT 将左侧行号粘连进右侧代码词块。
pub fn isolate_code_gutter_for_ocr(image: &OcrImage) -> (OcrImage, Option<u32>) {
    if image.is_empty() || image.width < 120 || image.height < 64 {
        return (image.clone(), None);
    }
    let gray = image.to_gray8();
    let w = gray.width as usize;
    let h = gray.height as usize;

    let x_min = (w * 3 / 100).max(16);
    let x_max = (w * 22 / 100).min(w.saturating_sub(24));
    if x_max <= x_min + 4 {
        return (image.clone(), None);
    }

    let min_rule_hits = (h * 65) / 100;
    let mut best_gutter: Option<(usize, usize)> = None;

    for x in x_min..x_max {
        let mut edge_hits = 0usize;
        let mut step_same_sign = 0usize;
        let mut left_sum = 0i64;
        let mut right_sum = 0i64;
        for y in 0..h {
            let row = gray.row(y as u32);
            let l = i32::from(row[x - 2]);
            let c = i32::from(row[x]);
            let r = i32::from(row[x + 2]);
            left_sum += i64::from(l);
            right_sum += i64::from(r);
            let local_edge = (c - l).abs().max((c - r).abs());
            if local_edge >= 8 && (c - i32::from(row[x.saturating_sub(1)])).abs() >= 3 {
                edge_hits += 1;
            }
            if (r - l).abs() >= 10 {
                step_same_sign += 1;
            }
        }
        let avg_diff = ((right_sum - left_sum).abs() / (h as i64)) as usize;
        let score = if edge_hits >= min_rule_hits || (step_same_sign >= min_rule_hits && avg_diff >= 10)
        {
            edge_hits + avg_diff * 2
        } else {
            0
        };
        if score > 0 && best_gutter.is_none_or(|(_, bs)| score > bs) {
            best_gutter = Some((x, score));
        }
    }

    let Some((gx, _)) = best_gutter else {
        return (image.clone(), None);
    };

    // 用周围代码区主背景亮色刷写 3px 垂直隔离槽
    let bg = estimate_region_background_color(
        image,
        PixelRect::new(
            (gx + 4) as i32,
            0,
            ((w - gx - 4).min(64)) as i32,
            h as i32,
        ),
        32,
        48,
    );
    let fill = if bg.valid { bg.color } else { [255, 255, 255, 255] };

    let mut out = image.clone();
    let ch = out.channels();
    let x0 = gx.saturating_sub(1);
    let x1 = (gx + 1).min(w - 1);
    for y in 0..h {
        let row = out.row_mut(y as u32);
        for x in x0..=x1 {
            let off = x * ch;
            row[off..off + ch].copy_from_slice(&fill[..ch]);
        }
    }
    (out, Some(gx as u32))
}

/// 组合执行全量 OCR 抗干扰预处理（红章抑制 + 代码行号槽隔离 + 斜水印抑制 + 局部暗条对比度救援）。
pub fn preprocess_image_for_ocr(image: &OcrImage) -> (OcrImage, OcrPreprocessReport) {
    let mut report = OcrPreprocessReport::default();
    let (step1, red_applied) = suppress_red_stamp_for_ocr(image);
    report.red_stamp_suppressed = red_applied;

    let (step2, gutter_x) = isolate_code_gutter_for_ocr(&step1);
    report.code_gutter_x = gutter_x;

    let (step3, wm_applied) = suppress_diagonal_watermark_for_ocr(&step2);
    report.watermark_suppressed = wm_applied;

    let (step4, dark_applied) = enhance_local_dark_bands_for_ocr(&step3);
    report.local_dark_bands_enhanced = dark_applied;

    (step4, report)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn red_stamp_suppression_clears_red_seal_and_keeps_black_text() {
        let mut img =
            OcrImage::filled(120, 60, OcrPixelFormat::Bgr8, [250, 250, 250, 255]).unwrap();
        // 绘制红色印章圆环/印记 (BGR: [30, 35, 220])
        for y in 10..50 {
            for x in 20..100 {
                if (y <= 14 || y >= 45) || (x <= 24 || x >= 95) {
                    img.set_pixel(x, y, &[30, 35, 220]);
                }
            }
        }
        // 在红章正下方压盖黑色印刷字笔画 (BGR: [18, 18, 22])
        for y in 22..38 {
            for x in 40..44 {
                img.set_pixel(x, y, &[18, 18, 22]);
            }
        }
        // 印章与黑字交界处被半透明红墨覆盖的黑字 (BGR: [20, 20, 90])
        for x in 40..44 {
            img.set_pixel(x, 12, &[20, 20, 90]);
        }

        let (cleaned, applied) = suppress_red_stamp_for_ocr(&img);
        assert!(applied);
        // 纯红印章像素应被抬升接近白底 (>210)
        assert!(cleaned.pixel(22, 12)[0] >= 210);
        assert!(cleaned.pixel(22, 12)[2] >= 210);
        // 黑字笔画应保留低亮度深色 (<60)
        assert!(cleaned.pixel(41, 30)[0] < 60);
        // 被红印章压盖的半透明交叠黑字依然保持明显比纸白暗 (<110)
        assert!(cleaned.pixel(41, 12)[0] < 110);
    }

    #[test]
    fn diagonal_watermark_suppression_erases_faint_diagonal_without_harming_dark_text() {
        let mut img =
            OcrImage::filled(160, 120, OcrPixelFormat::Gray8, [252, 0, 0, 0]).unwrap();
        // 斜向浅灰水印 (luma=196)
        for i in 10..110 {
            img.set_pixel(i, i, &[196]);
            img.set_pixel(i + 1, i, &[198]);
            img.set_pixel(i, i + 1, &[198]);
        }
        // 深色正文笔画 + 反锯齿边缘 (core=20, halo=185)
        for y in 20..40 {
            for x in 80..120 {
                if x % 6 == 0 {
                    img.set_pixel(x, y, &[20]);
                    img.set_pixel(x + 1, y, &[185]);
                }
            }
        }

        let (cleaned, applied) = suppress_diagonal_watermark_for_ocr(&img);
        assert!(applied);
        // 远离深色正文像素的孤立斜水印应被抬升到背景亮色 (>240)
        assert!(cleaned.pixel(20, 20)[0] >= 240);
        // 深色正文核心与紧邻反锯齿边缘必须保持原样
        assert_eq!(cleaned.pixel(84, 30)[0], 20);
        assert_eq!(cleaned.pixel(85, 30)[0], 185);
    }

    #[test]
    fn local_dark_band_enhancement_rescues_dark_badge_inside_light_page() {
        // 全局是亮白文档，但在 y=30..70, x=20..120 嵌有一块黑底白字代码徽章
        let mut img =
            OcrImage::filled(160, 120, OcrPixelFormat::Bgr8, [248, 248, 248, 255]).unwrap();
        for y in 30..70 {
            for x in 20..120 {
                img.set_pixel(x, y, &[22, 22, 24]);
            }
        }
        for y in 42..58 {
            for x in 36..100 {
                if x % 4 == 0 {
                    img.set_pixel(x, y, &[225, 225, 225]);
                }
            }
        }
        assert!(!is_dark_background_image(&img));

        let (enhanced, applied) = enhance_local_dark_bands_for_ocr(&img);
        assert!(applied);
        // 亮区保持亮白
        assert!(enhanced.pixel(5, 5)[0] >= 240);
        // 原暗块核心区域背景被反相为亮底，原亮字变为深色笔画
        assert!(enhanced.pixel(40, 34)[0] > 180);
        assert!(enhanced.pixel(40, 50)[0] < 90);
    }

    #[test]
    fn code_gutter_isolation_cleans_vertical_gutter_boundary() {
        // 左侧行号槽灰底 (218) vs 右侧代码区白底 (252)，分界在 x=32
        let mut img =
            OcrImage::filled(200, 100, OcrPixelFormat::Bgr8, [252, 252, 252, 255]).unwrap();
        for y in 0..100 {
            for x in 0..32 {
                img.set_pixel(x, y, &[218, 218, 218]);
            }
            img.set_pixel(32, y, &[180, 180, 180]);
        }

        let (isolated, gutter_x) = isolate_code_gutter_for_ocr(&img);
        assert_eq!(gutter_x, Some(32));
        // 分界线处已刷为洁净代码区背景色
        assert!(isolated.pixel(32, 50)[0] >= 245);
    }

    #[test]
    fn preprocess_pipeline_handles_real_dark_markdown_codebadges_fixture() {
        // 构造确定性混合页图像（左侧行号槽 + 局部暗底代码徽章 + 红章 + 浅灰斜水印），
        // 直接调用 preprocess_image_for_ocr() 并断言各通道报告与前后像素实际变化
        let mut mixed =
            OcrImage::filled(240, 140, OcrPixelFormat::Bgr8, [250, 250, 250, 255]).unwrap();
        // 1. 左侧代码行号槽 (x < 34) + 分隔竖线 (x = 34)
        for y in 0..140 {
            for x in 0..34 {
                mixed.set_pixel(x, y, &[220, 220, 220]);
            }
            mixed.set_pixel(34, y, &[170, 170, 170]);
        }
        // 2. 局部暗底代码徽章 (y=20..76, x=56..190) + 浅色代码笔画
        for y in 20..76 {
            for x in 56..190 {
                mixed.set_pixel(x, y, &[24, 24, 28]);
            }
        }
        for y in 36..58 {
            for x in 72..172 {
                if x % 4 == 0 {
                    mixed.set_pixel(x, y, &[228, 228, 228]);
                }
            }
        }
        // 3. 亮区黑字正文 + 斜向浅灰水印
        for y in 92..120 {
            for x in 60..140 {
                if x % 6 == 0 {
                    mixed.set_pixel(x, y, &[20, 20, 20]);
                }
            }
        }
        for i in 12..130 {
            let wx = i + 80;
            if wx < 236 {
                mixed.set_pixel(wx, i, &[196, 196, 196]);
            }
        }
        // 4. 红章印迹
        for y in 88..126 {
            for x in 160..226 {
                if y <= 92 || y >= 122 || x <= 164 || x >= 222 {
                    mixed.set_pixel(x, y, &[28, 30, 222]);
                }
            }
        }

        let (out, report) = preprocess_image_for_ocr(&mixed);
        assert!(report.any_applied());
        assert!(report.red_stamp_suppressed);
        assert!(report.local_dark_bands_enhanced);
        assert!(report.code_gutter_x.is_some());
        assert_ne!(out.data, mixed.data);
        // 红章处应被抬升至亮白底
        assert!(out.pixel(162, 90)[0] >= 210);
        // 原暗底代码徽章内部暗底内边距与字间暗背景已被反相为亮底
        assert!(out.pixel(80, 24)[0] >= 180);
        assert!(out.pixel(81, 40)[0] >= 180);
        // 行号槽分界线已刷净
        assert!(out.pixel(34, 10)[0] >= 240);
    }
}

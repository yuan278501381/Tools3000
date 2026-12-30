//! 局部放大镜 (`MarkupTool::Magnifier`) 1:1 学术级 CPU 导出渲染引擎 (`magnifier.rs`)。
//!
//! 1:1 复刻 `main:src/capture/MarkupEngineEffects.cpp:2490-3030`：
//! 1. 纯净源区域采样 + `BORDER_REPLICATE` 边界复制（0 黑边、0 拉伸变形）；
//! 2. 分离式 Lanczos-4 (a=4) sinc 窗口重采样 + 3x3 局部极值包络钳制对比度自适应锐化 (Clamped CAS)；
//! 3. 严格图层序：「先画引出线 + 源取景框 + 光学微十字 -> 再画镜面（10 层柔影 + 放大画面 + 内壁景深 + 玻璃高光弧 + 三明治金属镜圈 + 宝石锚点 + 真字体倍率角标）」；
//! 4. 完整支持圆镜 (`Circle`) 与圆角方镜 (`RoundedSquare`) 双形态，半径与角标严格按 `dpi_scale` 缩放且角标字号 `>= 11.8px`。

use std::f32::consts::PI;

use t3k_graphics::{ImageBuf, PixelFormat, gaussian_blur_separable};
use tiny_skia::{
    BlendMode, Color, FillRule, GradientStop, LineCap, LineJoin, LinearGradient, Paint, Path,
    PathBuilder, Pixmap, Point, Rect, SpreadMode, Stroke, Transform,
};

use crate::constants::{MAGNIFIER_MAX_SCALE, MAGNIFIER_MIN_SCALE};
use crate::geometry::{
    AdaptiveDashResult, build_ellipse_float_contour, compute_loupe_boundary_distance,
    solve_closed_smooth_adaptive_dash, solve_open_adaptive_dash, solve_rect_adaptive_dash,
};
use crate::preview_bridge::compute_magnifier_badge_layout;
use crate::rasterizer::{
    build_ellipse_path, build_rounded_rect_path, image_buf_to_pixmap, pixmap_to_image_buf,
};
use crate::text_raster::{TextRasterStyle, draw_centered_text_onto_canvas};
use crate::types::{
    LineStyle, MagnifierCalloutStyle, MarkupColor, MarkupElement, NumberBadgeShape, TextAlign,
};

#[inline]
fn lanczos4_kernel(x: f32) -> f32 {
    let ax = x.abs();
    if ax < 1e-6 {
        return 1.0;
    }
    if ax >= 4.0 {
        return 0.0;
    }
    let px = PI * ax;
    let px4 = px * 0.25;
    (px.sin() / px) * (px4.sin() / px4)
}

/// 从源图以 `BORDER_REPLICATE` 提取 `[src_x0..src_x0+sw, src_y0..src_y0+sh]` 区域，
/// 再执行分离式 Lanczos-4 高质量放大到 `(dst_w, dst_h)`。
pub fn sample_and_upscale_lanczos4_replicate(
    src: &ImageBuf,
    src_center: (f32, f32),
    src_half: (f32, f32),
    dst_w: u32,
    dst_h: u32,
) -> Option<ImageBuf> {
    if src.width() == 0 || src.height() == 0 || dst_w == 0 || dst_h == 0 {
        return None;
    }
    let bgra = src.convert_to(PixelFormat::Bgra8Straight);
    let sw = bgra.width() as i32;
    let sh = bgra.height() as i32;
    let dw = dst_w as usize;
    let dh = dst_h as usize;

    let src_left = src_center.0 - src_half.0;
    let src_top = src_center.1 - src_half.1;
    let scale_x = (src_half.0 * 2.0) / dst_w as f32;
    let scale_y = (src_half.1 * 2.0) / dst_h as f32;

    // 确定垂直方向需要参与的源行窗口，减少无谓计算
    let min_sy = ((src_top - 5.0).floor() as i32).clamp(0, sh - 1);
    let max_sy = ((src_top + src_half.1 * 2.0 + 5.0).ceil() as i32).clamp(min_sy, sh - 1);
    let band_h = (max_sy - min_sy + 1) as usize;

    // 1. 水平 Pass：将 band 内每行重采样到 dst_w（f32 精度防二次量化）
    let mut horiz = vec![[0.0f32; 3]; band_h * dw];
    let mut x_taps: Vec<(i32, [f32; 8])> = Vec::with_capacity(dw);
    for dx in 0..dw {
        let sx = src_left + (dx as f32 + 0.5) * scale_x - 0.5;
        let base = sx.floor() as i32 - 3;
        let mut weights = [0.0f32; 8];
        let mut wsum = 0.0f32;
        for (k, w) in weights.iter_mut().enumerate() {
            let v = lanczos4_kernel(sx - (base + k as i32) as f32);
            *w = v;
            wsum += v;
        }
        if wsum.abs() > 1e-6 {
            for w in &mut weights {
                *w /= wsum;
            }
        }
        x_taps.push((base, weights));
    }

    for (bi, sy) in (min_sy..=max_sy).enumerate() {
        let srow = bgra.row(sy as u32);
        let hrow = &mut horiz[bi * dw..(bi + 1) * dw];
        for (dx, &(base, weights)) in x_taps.iter().enumerate() {
            let mut acc = [0.0f32; 3];
            for (k, &w) in weights.iter().enumerate() {
                if w == 0.0 {
                    continue;
                }
                let cx = (base + k as i32).clamp(0, sw - 1) as usize;
                let o = cx * 4;
                acc[0] += srow[o] as f32 * w;
                acc[1] += srow[o + 1] as f32 * w;
                acc[2] += srow[o + 2] as f32 * w;
            }
            hrow[dx] = acc;
        }
    }

    // 2. 垂直 Pass：按 Lanczos-4 合并水平结果
    let mut out = ImageBuf::new_zeroed(dst_w, dst_h, PixelFormat::Bgra8Straight)?;
    for dy in 0..dh {
        let sy = src_top + (dy as f32 + 0.5) * scale_y - 0.5;
        let base = sy.floor() as i32 - 3;
        let mut weights = [0.0f32; 8];
        let mut wsum = 0.0f32;
        for (k, w) in weights.iter_mut().enumerate() {
            let v = lanczos4_kernel(sy - (base + k as i32) as f32);
            *w = v;
            wsum += v;
        }
        if wsum.abs() > 1e-6 {
            for w in &mut weights {
                *w /= wsum;
            }
        }
        let drow = out.row_mut(dy as u32);
        for dx in 0..dw {
            let mut acc = [0.0f32; 3];
            for (k, &w) in weights.iter().enumerate() {
                if w == 0.0 {
                    continue;
                }
                let cy = (base + k as i32).clamp(min_sy, max_sy);
                let bi = (cy - min_sy) as usize;
                let px = horiz[bi * dw + dx];
                acc[0] += px[0] * w;
                acc[1] += px[1] * w;
                acc[2] += px[2] * w;
            }
            let o = dx * 4;
            drow[o] = acc[0].round().clamp(0.0, 255.0) as u8;
            drow[o + 1] = acc[1].round().clamp(0.0, 255.0) as u8;
            drow[o + 2] = acc[2].round().clamp(0.0, 255.0) as u8;
            drow[o + 3] = 255;
        }
    }
    Some(out)
}

/// 3x3 局部极值包络钳制对比度自适应锐化 (Clamped CAS)，1:1 对齐 `main:MarkupEngineEffects.cpp:2513-2526`。
fn apply_clamped_cas_sharpen(img: &mut ImageBuf, zoom: f32) {
    let w = img.width();
    let h = img.height();
    if zoom < 1.25 || w < 36 || h < 36 {
        return;
    }
    let orig = img.convert_to(PixelFormat::Bgra8Straight);
    let soft = gaussian_blur_separable(&orig, 0.88, 0.88);
    let gain = (0.58 + (zoom - 1.5) * 0.16).clamp(0.45, 0.96);
    let mut out = orig.clone();
    let wi = w as i32;
    let hi = h as i32;

    for y in 0..hi {
        let drow = out.row_mut(y as u32);
        let orow = orig.row(y as u32);
        let srow = soft.row(y as u32);
        for x in 0..wi {
            let mut lmin = [255u8; 3];
            let mut lmax = [0u8; 3];
            for ny in (y - 1).max(0)..=(y + 1).min(hi - 1) {
                let nrow = orig.row(ny as u32);
                for nx in (x - 1).max(0)..=(x + 1).min(wi - 1) {
                    let no = (nx as usize) * 4;
                    for c in 0..3 {
                        lmin[c] = lmin[c].min(nrow[no + c]);
                        lmax[c] = lmax[c].max(nrow[no + c]);
                    }
                }
            }
            let o = (x as usize) * 4;
            for c in 0..3 {
                let sharp = orow[o + c] as f32 * (1.0 + gain) - srow[o + c] as f32 * gain;
                let lo = lmin[c].saturating_sub(3) as f32;
                let hi_v = lmax[c].saturating_add(3) as f32;
                drow[o + c] = sharp.clamp(lo, hi_v).round().clamp(0.0, 255.0) as u8;
            }
        }
    }
    *img = out;
}

#[inline]
fn make_paint(c: MarkupColor) -> Paint<'static> {
    let mut p = Paint::default();
    p.set_color(Color::from_rgba8(c.r, c.g, c.b, c.a));
    p.anti_alias = true;
    p.blend_mode = BlendMode::SourceOver;
    p
}

#[inline]
fn round_stroke(width: f32) -> Stroke {
    Stroke {
        width: width.max(0.5),
        miter_limit: 4.0,
        line_cap: LineCap::Round,
        line_join: LineJoin::Round,
        dash: None,
    }
}

fn draw_adaptive_dash_pixmap(
    pm: &mut Pixmap,
    dash: &AdaptiveDashResult,
    halo_color: MarkupColor,
    halo_w: f32,
    main_color: MarkupColor,
    main_w: f32,
) {
    let hp = make_paint(halo_color);
    let mp = make_paint(main_color);
    let hs = round_stroke(halo_w);
    let ms = round_stroke(main_w);
    for seg in &dash.segments {
        if seg.len() < 2 {
            continue;
        }
        let mut pb = PathBuilder::new();
        pb.move_to(seg[0].0, seg[0].1);
        for &pt in &seg[1..] {
            pb.line_to(pt.0, pt.1);
        }
        if let Some(path) = pb.finish() {
            pm.stroke_path(&path, &hp, &hs, Transform::identity(), None);
            pm.stroke_path(&path, &mp, &ms, Transform::identity(), None);
        }
    }
}

fn draw_jewel_anchor(
    pm: &mut Pixmap,
    ax: f32,
    ay: f32,
    jewel_r: f32,
    rim_color: MarkupColor,
    rim_lum: f32,
    sqrt_dpi: f32,
) {
    let halo_p = make_paint(MarkupColor::rgba(8, 12, 22, 135));
    let main_p = make_paint(MarkupColor::rgba(rim_color.r, rim_color.g, rim_color.b, 252));
    let core_p = make_paint(if rim_lum > 0.72 {
        MarkupColor::rgba(30, 41, 59, 240)
    } else {
        MarkupColor::rgba(255, 255, 255, 250)
    });
    let hr = jewel_r + 1.25 * sqrt_dpi;
    let cr = (jewel_r * 0.45).max(1.1);
    if let Some(p) = build_ellipse_path(ax, ay + 0.4 * sqrt_dpi, hr, hr) {
        pm.fill_path(&p, &halo_p, FillRule::Winding, Transform::identity(), None);
    }
    if let Some(p) = build_ellipse_path(ax, ay, jewel_r, jewel_r) {
        pm.fill_path(&p, &main_p, FillRule::Winding, Transform::identity(), None);
    }
    if let Some(p) = build_ellipse_path(ax, ay, cr, cr) {
        pm.fill_path(&p, &core_p, FillRule::Winding, Transform::identity(), None);
    }
}

fn lens_shape_path(
    cx: f32,
    cy: f32,
    rx: f32,
    ry: f32,
    corner_r: f32,
    is_square: bool,
) -> Option<Path> {
    if is_square {
        Rect::from_ltrb(cx - rx, cy - ry, cx + rx, cy + ry)
            .and_then(|r| build_rounded_rect_path(r, corner_r))
    } else {
        build_ellipse_path(cx, cy, rx, ry)
    }
}

/// 抗锯齿圆角矩形 / 椭圆覆盖率（用于亚像素平滑嵌入放大镜镜面）。
#[inline]
fn lens_pixel_coverage(
    dx: f32,
    dy: f32,
    rx: f32,
    ry: f32,
    corner_r: f32,
    is_square: bool,
) -> f32 {
    if is_square {
        let cr = corner_r.clamp(0.0, rx.min(ry));
        let qx = dx.abs() - (rx - cr);
        let qy = dy.abs() - (ry - cr);
        let sdf = qx.max(0.0).hypot(qy.max(0.0)) + qx.max(qy).min(0.0) - cr;
        (0.5 - sdf).clamp(0.0, 1.0)
    } else {
        let nx = dx / rx.max(1.0);
        let ny = dy / ry.max(1.0);
        let norm = nx.hypot(ny);
        // 近似欧氏有符号距离：沿局部梯度的像素宽度反比
        let grad = (nx / rx.max(1.0)).hypot(ny / ry.max(1.0));
        let sdf = if grad > 1e-6 {
            (norm - 1.0) / grad
        } else {
            -rx.min(ry)
        };
        (0.5 - sdf).clamp(0.0, 1.0)
    }
}

/// 渲染局部放大镜图元到 `canvas`（严格先画引出线 -> 再画镜面，彻底根治引出线穿心、锯齿与黑边）。
pub fn render_magnifier_element(canvas: &mut ImageBuf, elem: &MarkupElement) {
    let source = canvas.convert_to(PixelFormat::Bgra8Straight);
    render_magnifier_element_from_source(canvas, &source, elem);
}

/// 从指定纯净光学采样源 `source`（底图 + 全部非放大镜标注合成层）放大并渲染局部放大镜到 `canvas`。
///
/// 多个放大镜共享同一份纯净 `source`，彻底防止放大镜间互相自采样递归污染，并与 D2D 实时预览 100% 同构。
pub fn render_magnifier_element_from_source(
    canvas: &mut ImageBuf,
    source: &ImageBuf,
    elem: &MarkupElement,
) {
    let w = canvas.width() as i32;
    let h = canvas.height() as i32;
    if w <= 0 || h <= 0 {
        return;
    }

    let dpi = elem.dpi_scale.clamp(1.0, 4.0);
    let sqrt_dpi = dpi.sqrt();
    let zoom = elem
        .magnifier_scale
        .clamp(MAGNIFIER_MIN_SCALE, MAGNIFIER_MAX_SCALE);
    let (rx, ry) = elem.effective_magnifier_radii_px();
    let rxf = rx as f32;
    let ryf = ry as f32;
    let src_rx = (rxf / zoom).max(2.0);
    let src_ry = (ryf / zoom).max(2.0);

    let src_c = elem.start_pt;
    let dst_c = elem.magnifier_lens_center();
    let (sx, sy) = (src_c.x as f32, src_c.y as f32);
    let (lx, ly) = (dst_c.x as f32, dst_c.y as f32);
    let is_square = elem.number_shape == NumberBadgeShape::RoundedSquare;
    let min_rf = rxf.min(ryf);
    let corner_r = (min_rf * 0.28).clamp(8.0 * dpi, 32.0 * dpi);
    let border_w = ((1.55 + elem.thickness * 0.34) * sqrt_dpi).clamp(2.2, 4.8 * sqrt_dpi);
    let rim_lum = (0.299 * elem.color.r as f32
        + 0.587 * elem.color.g as f32
        + 0.114 * elem.color.b as f32)
        / 255.0;

    // ── 阶段 1：先从纯净合成基底 `source` 提取源区域 + BORDER_REPLICATE + Lanczos-4 + Clamped CAS ──
    let mut enlarged = match sample_and_upscale_lanczos4_replicate(
        source,
        (sx, sy),
        (src_rx, src_ry),
        (rx * 2) as u32,
        (ry * 2) as u32,
    ) {
        Some(img) => img,
        None => return,
    };
    apply_clamped_cas_sharpen(&mut enlarged, zoom);

    let mut out = canvas.convert_to(PixelFormat::Bgra8Straight);

    // ── 阶段 2：先绘制引出线、源取景框与光学微十字（严禁在镜面之后画，彻底杜绝引出线穿心）──
    let callout_dist = (lx - sx).hypot(ly - sy);
    let mut has_leader_bridge = false;
    let mut leader_ux = 0.0f32;
    let mut leader_uy = 0.0f32;
    let mut lens_edge_dist = min_rf;

    if elem.magnifier_callout_mode
        && callout_dist > 8.0
        && let Some(mut pm) = image_buf_to_pixmap(&out)
    {
            let srxf = src_rx.clamp(8.0, (rxf * 0.66).max(10.0));
            let sryf = src_ry.clamp(8.0, (ryf * 0.66).max(10.0));
            let src_corner_r = if is_square {
                (srxf.min(sryf) * 0.28).clamp(3.5 * sqrt_dpi, 14.0 * sqrt_dpi)
            } else {
                0.0
            };
            let dx = lx - sx;
            let dy = ly - sy;
            leader_ux = dx / callout_dist;
            leader_uy = dy / callout_dist;
            lens_edge_dist = compute_loupe_boundary_distance(
                -leader_ux, -leader_uy, rxf, ryf, corner_r, is_square,
            );
            let src_edge_dist = compute_loupe_boundary_distance(
                leader_ux, leader_uy, srxf, sryf, src_corner_r, is_square,
            );

            let halo_c = if rim_lum > 0.72 {
                MarkupColor::rgba(15, 23, 42, 155)
            } else {
                MarkupColor::rgba(8, 12, 22, 125)
            };
            let main_c = MarkupColor::rgba(elem.color.r, elem.color.g, elem.color.b, 250);
            let halo_p = make_paint(halo_c);
            let main_p = make_paint(main_c);

            let draw_source_aperture = |pm: &mut Pixmap, dashed_box: bool| {
                if dashed_box {
                    let dt = (1.35 * sqrt_dpi).max(1.35);
                    let box_dash = if is_square {
                        solve_rect_adaptive_dash(
                            sx - srxf,
                            sy - sryf,
                            srxf * 2.0,
                            sryf * 2.0,
                            src_corner_r,
                            dt,
                            LineStyle::Dashed,
                            0.0,
                        )
                    } else {
                        let ell = build_ellipse_float_contour(sx, sy, srxf, sryf, 0.0);
                        solve_closed_smooth_adaptive_dash(&ell, dt, LineStyle::Dashed, 0.0, 4)
                    };
                    draw_adaptive_dash_pixmap(
                        pm,
                        &box_dash,
                        halo_c,
                        2.5 * sqrt_dpi,
                        main_c,
                        1.35 * sqrt_dpi,
                    );
                } else if let Some(sp) =
                    lens_shape_path(sx, sy, srxf, sryf, src_corner_r, is_square)
                {
                    pm.stroke_path(
                        &sp,
                        &halo_p,
                        &round_stroke(2.5 * sqrt_dpi),
                        Transform::identity(),
                        None,
                    );
                    pm.stroke_path(
                        &sp,
                        &main_p,
                        &round_stroke(1.35 * sqrt_dpi),
                        Transform::identity(),
                        None,
                    );
                }
                // 源中心光学微十字 '+'
                let arm = (srxf.min(sryf) * 0.24).clamp(3.0 * sqrt_dpi, 5.2 * sqrt_dpi);
                let mut pb = PathBuilder::new();
                pb.move_to(sx - arm, sy);
                pb.line_to(sx + arm, sy);
                pb.move_to(sx, sy - arm);
                pb.line_to(sx, sy + arm);
                if let Some(cp) = pb.finish() {
                    pm.stroke_path(
                        &cp,
                        &halo_p,
                        &round_stroke(2.1 * sqrt_dpi),
                        Transform::identity(),
                        None,
                    );
                    pm.stroke_path(
                        &cp,
                        &main_p,
                        &round_stroke(1.15 * sqrt_dpi),
                        Transform::identity(),
                        None,
                    );
                }
            };

            match elem.magnifier_callout_style {
                MagnifierCalloutStyle::CenterPointer => {
                    if callout_dist > lens_edge_dist + 4.0 * sqrt_dpi {
                        has_leader_bridge = true;
                        let p_lens = (lx - leader_ux * lens_edge_dist, ly - leader_uy * lens_edge_dist);
                        let span_len = callout_dist - lens_edge_dist;
                        let (dir_x, dir_y) = (-leader_ux, -leader_uy);
                        let (norm_x, norm_y) = (-dir_y, dir_x);
                        let pin_r = 2.6 * sqrt_dpi;
                        let tip_dist = pin_r + 0.8 * sqrt_dpi;
                        let head_len = (span_len * 0.32).clamp(7.5 * sqrt_dpi, 11.5 * sqrt_dpi);
                        let head_half_w = head_len * 0.43;
                        let show_arrow = span_len > head_len + tip_dist + 4.0 * sqrt_dpi;
                        let p_shaft_end = if show_arrow {
                            (
                                sx - dir_x * (tip_dist + head_len * 0.68),
                                sy - dir_y * (tip_dist + head_len * 0.68),
                            )
                        } else {
                            (sx, sy)
                        };
                        let mut pb = PathBuilder::new();
                        pb.move_to(p_lens.0, p_lens.1);
                        pb.line_to(p_shaft_end.0, p_shaft_end.1);
                        if let Some(lp) = pb.finish() {
                            pm.stroke_path(
                                &lp,
                                &halo_p,
                                &round_stroke(3.1 * sqrt_dpi),
                                Transform::identity(),
                                None,
                            );
                            pm.stroke_path(
                                &lp,
                                &main_p,
                                &round_stroke(1.85 * sqrt_dpi),
                                Transform::identity(),
                                None,
                            );
                        }
                        if show_arrow {
                            let tip = (sx - dir_x * tip_dist, sy - dir_y * tip_dist);
                            let base = (tip.0 - dir_x * head_len, tip.1 - dir_y * head_len);
                            let notch = (
                                tip.0 - dir_x * head_len * 0.74,
                                tip.1 - dir_y * head_len * 0.74,
                            );
                            let w1 = (base.0 + norm_x * head_half_w, base.1 + norm_y * head_half_w);
                            let w2 = (base.0 - norm_x * head_half_w, base.1 - norm_y * head_half_w);
                            let mut ap = PathBuilder::new();
                            ap.move_to(tip.0, tip.1);
                            ap.line_to(w1.0, w1.1);
                            ap.line_to(notch.0, notch.1);
                            ap.line_to(w2.0, w2.1);
                            ap.close();
                            if let Some(arrow_p) = ap.finish() {
                                pm.stroke_path(
                                    &arrow_p,
                                    &halo_p,
                                    &round_stroke(1.6 * sqrt_dpi),
                                    Transform::identity(),
                                    None,
                                );
                                pm.fill_path(
                                    &arrow_p,
                                    &main_p,
                                    FillRule::Winding,
                                    Transform::identity(),
                                    None,
                                );
                            }
                        }
                        draw_jewel_anchor(&mut pm, sx, sy, pin_r, elem.color, rim_lum, sqrt_dpi);
                    }
                }
                MagnifierCalloutStyle::ElbowLeader => {
                    draw_source_aperture(&mut pm, false);
                    if callout_dist > lens_edge_dist + src_edge_dist + 4.0 * sqrt_dpi {
                        let sign_x = if dx >= 0.0 { 1.0 } else { -1.0 };
                        let sign_y = if dy >= 0.0 { 1.0 } else { -1.0 };
                        let diag_ux = sign_x * std::f32::consts::FRAC_1_SQRT_2;
                        let diag_uy = sign_y * std::f32::consts::FRAC_1_SQRT_2;
                        let src_diag = compute_loupe_boundary_distance(
                            diag_ux, diag_uy, srxf, sryf, src_corner_r, is_square,
                        );
                        let p_src = (sx + diag_ux * src_diag, sy + diag_uy * src_diag);
                        let p_lens = (lx - leader_ux * lens_edge_dist, ly - leader_uy * lens_edge_dist);
                        let step = (p_lens.0 - p_src.0).abs().min((p_lens.1 - p_src.1).abs()) * 0.65;
                        let p_elbow = (p_src.0 + sign_x * step, p_src.1 + sign_y * step);
                        let mut pb = PathBuilder::new();
                        pb.move_to(p_src.0, p_src.1);
                        pb.line_to(p_elbow.0, p_elbow.1);
                        pb.line_to(p_lens.0, p_lens.1);
                        if let Some(lp) = pb.finish() {
                            pm.stroke_path(
                                &lp,
                                &halo_p,
                                &round_stroke(2.6 * sqrt_dpi),
                                Transform::identity(),
                                None,
                            );
                            pm.stroke_path(
                                &lp,
                                &main_p,
                                &round_stroke(1.45 * sqrt_dpi),
                                Transform::identity(),
                                None,
                            );
                        }
                    }
                }
                MagnifierCalloutStyle::DashedDirect => {
                    draw_source_aperture(&mut pm, true);
                    if callout_dist > lens_edge_dist + src_edge_dist + 3.0 * sqrt_dpi {
                        let p_src = (sx + leader_ux * src_edge_dist, sy + leader_uy * src_edge_dist);
                        let p_lens = (lx - leader_ux * lens_edge_dist, ly - leader_uy * lens_edge_dist);
                        let line_dash = solve_open_adaptive_dash(
                            &[p_src, p_lens],
                            (1.35 * sqrt_dpi).max(1.35),
                            LineStyle::Dashed,
                            0.0,
                            0.0,
                            true,
                            true,
                        );
                        draw_adaptive_dash_pixmap(
                            &mut pm,
                            &line_dash,
                            halo_c,
                            2.5 * sqrt_dpi,
                            main_c,
                            1.35 * sqrt_dpi,
                        );
                    }
                }
                MagnifierCalloutStyle::TangentFrustum => {
                    draw_source_aperture(&mut pm, false);
                    if callout_dist > lens_edge_dist + 2.0 * sqrt_dpi {
                        let (nx, ny) = (-leader_uy, leader_ux);
                        let r_small = 0.5 * (srxf + sryf);
                        let r_large = 0.5 * (rxf + ryf);
                        let sin_t = ((r_large - r_small) / callout_dist.max(1.0)).clamp(-0.82, 0.82);
                        let cos_t = (1.0 - sin_t * sin_t).max(0.05).sqrt();
                        for side in [-1.0f32, 1.0f32] {
                            let vx = -sin_t * leader_ux + side * cos_t * nx;
                            let vy = -sin_t * leader_uy + side * cos_t * ny;
                            let s_dist = compute_loupe_boundary_distance(
                                vx, vy, srxf, sryf, src_corner_r, is_square,
                            );
                            let l_dist = compute_loupe_boundary_distance(
                                vx, vy, rxf, ryf, corner_r, is_square,
                            );
                            let mut pb = PathBuilder::new();
                            pb.move_to(sx + vx * s_dist, sy + vy * s_dist);
                            pb.line_to(lx + vx * l_dist, ly + vy * l_dist);
                            if let Some(lp) = pb.finish() {
                                pm.stroke_path(
                                    &lp,
                                    &halo_p,
                                    &round_stroke(2.5 * sqrt_dpi),
                                    Transform::identity(),
                                    None,
                                );
                                pm.stroke_path(
                                    &lp,
                                    &main_p,
                                    &round_stroke(1.35 * sqrt_dpi),
                                    Transform::identity(),
                                    None,
                                );
                            }
                        }
                    }
                }
            }
            out = pixmap_to_image_buf(&pm);
    }

    // ── 阶段 3：绘制 10 层悬浮柔影（严格在放大镜面下方）──
    if let Some(mut pm) = image_buf_to_pixmap(&out) {
        const SHADOWS: &[(f32, f32, u8)] = &[
            (1.0, 0.8, 48),
            (2.0, 1.8, 40),
            (3.2, 3.2, 32),
            (4.6, 4.8, 25),
            (6.2, 6.8, 19),
            (8.0, 9.0, 14),
            (9.8, 11.4, 10),
            (11.6, 14.0, 7),
            (13.4, 16.8, 4),
            (15.0, 19.6, 2),
        ];
        for &(dy, expand, alpha) in SHADOWS {
            let ex = expand * sqrt_dpi;
            let sh_p = make_paint(MarkupColor::rgba(6, 10, 20, alpha));
            if let Some(sp) =
                lens_shape_path(lx, ly + dy * sqrt_dpi, rxf + ex, ryf + ex, corner_r + ex, is_square)
            {
                pm.fill_path(&sp, &sh_p, FillRule::Winding, Transform::identity(), None);
            }
        }
        out = pixmap_to_image_buf(&pm);
    }

    // ── 阶段 4：亚像素平滑嵌入 Lanczos-4 + CAS 放大画面（支持圆镜/椭圆与圆角方镜）──
    for ly_i in 0..(ry * 2) {
        let gy = dst_c.y - ry + ly_i;
        if gy < 0 || gy >= h {
            continue;
        }
        let srow = enlarged.row(ly_i as u32);
        let drow = out.row_mut(gy as u32);
        let dy_f = (ly_i as f32 + 0.5) - ryf;
        for lx_i in 0..(rx * 2) {
            let gx = dst_c.x - rx + lx_i;
            if gx < 0 || gx >= w {
                continue;
            }
            let dx_f = (lx_i as f32 + 0.5) - rxf;
            let cov = lens_pixel_coverage(dx_f, dy_f, rxf, ryf, corner_r, is_square);
            if cov <= 1e-4 {
                continue;
            }
            let so = (lx_i as usize) * 4;
            let doff = (gx as usize) * 4;
            if cov >= 0.999 {
                drow[doff..doff + 4].copy_from_slice(&[srow[so], srow[so + 1], srow[so + 2], 255]);
            } else {
                let inv = 1.0 - cov;
                for c in 0..3 {
                    drow[doff + c] = (srow[so + c] as f32 * cov + drow[doff + c] as f32 * inv)
                        .round()
                        .clamp(0.0, 255.0) as u8;
                }
                drow[doff + 3] = 255;
            }
        }
    }

    // ── 阶段 5：叠加内壁景深暗环、顶部蓝宝石高光弧、三明治金属镜圈、透镜宝石锚点与角标底衬 ──
    let mut badge_pill_rect: Option<(f32, f32, f32, f32, String)> = None;
    if let Some(mut pm) = image_buf_to_pixmap(&out) {
        // (a) 内壁微凹景深环
        if rx.min(ry) >= 24 {
            let vig_rx1 = (rxf - border_w * 0.55 - 1.2).max(6.0);
            let vig_ry1 = (ryf - border_w * 0.55 - 1.2).max(6.0);
            let vig_rx2 = (vig_rx1 - 2.2 * sqrt_dpi).max(5.0);
            let vig_ry2 = (vig_ry1 - 2.2 * sqrt_dpi).max(5.0);
            if let Some(p1) = lens_shape_path(
                lx,
                ly,
                vig_rx1,
                vig_ry1,
                (corner_r - 1.5).max(3.0),
                is_square,
            ) {
                pm.stroke_path(
                    &p1,
                    &make_paint(MarkupColor::rgba(8, 12, 24, 36)),
                    &round_stroke(2.4 * sqrt_dpi),
                    Transform::identity(),
                    None,
                );
            }
            if let Some(p2) = lens_shape_path(
                lx,
                ly,
                vig_rx2,
                vig_ry2,
                (corner_r - 3.5).max(2.0),
                is_square,
            ) {
                pm.stroke_path(
                    &p2,
                    &make_paint(MarkupColor::rgba(8, 12, 24, 15)),
                    &round_stroke(2.6 * sqrt_dpi),
                    Transform::identity(),
                    None,
                );
            }
        }

        // (b) 顶部蓝宝石玻璃高光弧
        if rx.min(ry) >= 28 {
            let glare_p = make_paint(MarkupColor::rgba(255, 255, 255, 58));
            let glare_s = round_stroke((1.6 * sqrt_dpi).max(1.3));
            if !is_square {
                let grx = rxf - border_w * 0.85 - 1.8 * sqrt_dpi;
                let gry = ryf - border_w * 0.85 - 1.8 * sqrt_dpi;
                if grx > 8.0 && gry > 8.0 {
                    let mut pb = PathBuilder::new();
                    let steps = 24usize;
                    for i in 0..=steps {
                        let deg = 214.0 + 112.0 * (i as f32 / steps as f32);
                        let rad = deg.to_radians();
                        let px = lx + grx * rad.cos();
                        let py = ly + gry * rad.sin();
                        if i == 0 {
                            pb.move_to(px, py);
                        } else {
                            pb.line_to(px, py);
                        }
                    }
                    if let Some(gp) = pb.finish() {
                        pm.stroke_path(&gp, &glare_p, &glare_s, Transform::identity(), None);
                    }
                }
            } else {
                let inset = border_w * 0.85 + 2.2 * sqrt_dpi;
                let mut pb = PathBuilder::new();
                pb.move_to(lx - rxf + corner_r * 0.9, ly - ryf + inset);
                pb.line_to(lx + rxf - corner_r * 0.9, ly - ryf + inset);
                if let Some(gp) = pb.finish() {
                    pm.stroke_path(&gp, &glare_p, &glare_s, Transform::identity(), None);
                }
            }
        }

        // (c) 倍率微晶角标胶囊底衬（与 D2D 实时预览共用 SSOT 定位，安全避让选中态底部 Bottom 圆柄）
        if let Some(badge) = compute_magnifier_badge_layout(elem)
            && let Some(pr) = Rect::from_xywh(badge.left, badge.top, badge.width, badge.height)
            && let Some(pp) = build_rounded_rect_path(pr, badge.height * 0.5)
        {
            pm.fill_path(
                &pp,
                &make_paint(MarkupColor::rgba(15, 23, 42, 212)),
                FillRule::Winding,
                Transform::identity(),
                None,
            );
            pm.stroke_path(
                &pp,
                &make_paint(MarkupColor::rgba(255, 255, 255, 96)),
                &round_stroke(1.0 * sqrt_dpi),
                Transform::identity(),
                None,
            );
            badge_pill_rect = Some((
                badge.left + badge.width * 0.5,
                badge.top + badge.height * 0.5,
                badge.width,
                badge.height,
                badge.label,
            ));
        }

        // (d) 三明治阳极氧化精密金属镜圈
        let top_c = Color::from_rgba8(
            elem.color.r.saturating_add(22),
            elem.color.g.saturating_add(22),
            elem.color.b.saturating_add(22),
            252,
        );
        let bot_c = Color::from_rgba8(
            elem.color.r.saturating_sub(18),
            elem.color.g.saturating_sub(18),
            elem.color.b.saturating_sub(18),
            252,
        );
        let main_paint = if let Some(sh) = LinearGradient::new(
            Point::from_xy(lx, ly - ryf - 2.0),
            Point::from_xy(lx, ly + ryf + 2.0),
            vec![GradientStop::new(0.0, top_c), GradientStop::new(1.0, bot_c)],
            SpreadMode::Pad,
            Transform::identity(),
        ) {
            Paint {
                shader: sh,
                anti_alias: true,
                ..Default::default()
            }
        } else {
            make_paint(MarkupColor::rgba(elem.color.r, elem.color.g, elem.color.b, 252))
        };
        let outer_contour_p = make_paint(MarkupColor::rgba(8, 12, 22, 125));
        let inner_rim_p = make_paint(if rim_lum > 0.72 {
            MarkupColor::rgba(15, 23, 42, 88)
        } else {
            MarkupColor::rgba(255, 255, 255, 155)
        });
        let in_rx = (rxf - border_w * 0.52).max(4.0);
        let in_ry = (ryf - border_w * 0.52).max(4.0);
        let out_rx = rxf + border_w * 0.45;
        let out_ry = ryf + border_w * 0.45;

        if let Some(p_main) = lens_shape_path(lx, ly, rxf, ryf, corner_r, is_square) {
            pm.stroke_path(
                &p_main,
                &outer_contour_p,
                &round_stroke(border_w + 1.8 * sqrt_dpi),
                Transform::identity(),
                None,
            );
            pm.stroke_path(
                &p_main,
                &main_paint,
                &round_stroke(border_w),
                Transform::identity(),
                None,
            );
        }
        if let Some(p_in) = lens_shape_path(
            lx,
            ly,
            in_rx,
            in_ry,
            (corner_r - border_w * 0.5).max(2.0),
            is_square,
        ) {
            pm.stroke_path(
                &p_in,
                &inner_rim_p,
                &round_stroke(0.95 * sqrt_dpi),
                Transform::identity(),
                None,
            );
        }
        if rim_lum <= 0.72
            && let Some(p_out) =
                lens_shape_path(lx, ly, out_rx, out_ry, corner_r + border_w * 0.45, is_square)
        {
            pm.stroke_path(
                &p_out,
                &make_paint(MarkupColor::rgba(255, 255, 255, 55)),
                &round_stroke(0.75),
                Transform::identity(),
                None,
            );
        }

        // (e) 透镜端宝石卡扣锚点
        if has_leader_bridge {
            let ax = lx - leader_ux * lens_edge_dist;
            let ay = ly - leader_uy * lens_edge_dist;
            draw_jewel_anchor(&mut pm, ax, ay, 2.9 * sqrt_dpi, elem.color, rim_lum, sqrt_dpi);
        }

        out = pixmap_to_image_buf(&pm);
    }

    // ── 阶段 6：使用 DirectWrite 真字体绘制倍率角标文字（严格 >= 12.0 * dpi >= 11.8px）──
    if let Some((bcx, bcy, bw, bh, zoom_text)) = badge_pill_rect {
        let style = TextRasterStyle {
            font_family: "Segoe UI".to_string(),
            font_size: (12.0 * dpi).max(11.8),
            bold: true,
            italic: false,
            underline: false,
            align: TextAlign::Center,
            color: MarkupColor::rgba(248, 250, 252, 248),
            max_width: 0.0,
            outline: false,
            outline_color: MarkupColor::BLACK,
            outline_thickness: 0.0,
            shadow: false,
        };
        draw_centered_text_onto_canvas(&mut out, bcx, bcy, bw, bh, &zoom_text, &style, 0.0);
    }

    *canvas = if canvas.format() == PixelFormat::Bgra8Straight {
        out
    } else {
        out.convert_to(canvas.format())
    };
}

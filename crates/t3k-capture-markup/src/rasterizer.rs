//! 基于 `tiny-skia` + Windows DirectWrite 真字体 + `t3k-graphics::image_buf` 的纯 Rust 抗锯齿矢量标注光栅化引擎（100% 零 OpenCV）。
//!
//! 1:1 对齐 `main`：
//! 1. 严格 3 层合成顺序：滤镜层 (`Mosaic`/`Blur`/`Inpaint`) -> 聚光灯并集联合遮罩层 -> 前景矢量层；
//! 2. 彻底消灭 5x7 点阵字模，全面接入 `text_raster.rs` DirectWrite 真字体光栅化；
//! 3. 完整支持 10 种端点端帽与空心主线回缩、箭头外描边、`SweepFade` 尾无黑印、锁角虚线与全工具 `Wavy` 波浪线；
//! 4. 自由荧光笔与多点折线真实消费 `pen_points`、深/浅底自适应 Multiply/Screen、Catmull-Rom 平滑画笔、
//!    曲线文字弧长 LUT 防倒立渲染、序号徽章胶囊拉宽/空心引出外缘起笔与连续胶囊自由涂抹滤镜。

use t3k_graphics::{
    ImageBuf, PixelFormat, RectI, gaussian_blur_separable, premultiply_bgra_pixel,
    unpremultiply_bgra_pixel,
};
use tiny_skia::{
    BlendMode, Color, FillRule, GradientStop, LineCap, LineJoin, LinearGradient, Paint, Path,
    PathBuilder, Pixmap, Point, Rect, SpreadMode, Stroke, Transform,
};

use crate::curved_text::{
    build_curved_path_lut, layout_curved_glyphs, resolve_curved_text_control_points,
};
use crate::geometry::{
    AdaptiveDashResult, build_ellipse_float_contour, build_line_or_curve_path,
    build_rounded_rect_float_contour, compute_cap_trim_metrics, generate_catmull_rom_spline,
    needs_catmull_rom_smoothing, resolve_effective_line_caps, solve_closed_smooth_adaptive_dash,
    solve_open_adaptive_dash, solve_phase_locked_wavy_polyline, solve_rect_adaptive_dash,
    trim_polyline_ends,
};
use crate::inpaint::apply_inpaint_element_to_canvas;
use crate::magnifier::{render_magnifier_element, render_magnifier_element_from_source};
use crate::text_raster::{
    TextRasterStyle, draw_centered_text_onto_canvas, draw_text_onto_canvas, measure_char_advances,
    measure_text_layout,
};
use crate::text_replace::{TextReplaceEngine, TextReplaceRenderSpec};
use crate::types::{
    ArrowStyle, LineCapStyle, LineStyle, MarkupColor, MarkupElement, MarkupTool, NumberBadgeShape,
    NumberFormat, TextAlign, TextMarkupMode,
};

/// 将直通 `Bgra8Straight` `ImageBuf` 转换为 `tiny_skia::Pixmap`（预乘 RGBA）。
pub fn image_buf_to_pixmap(img: &ImageBuf) -> Option<Pixmap> {
    let w = img.width();
    let h = img.height();
    let straight = img.convert_to(PixelFormat::Bgra8Straight);
    let mut pixmap = Pixmap::new(w, h)?;
    let dst = pixmap.data_mut();
    for y in 0..h {
        let srow = straight.row(y);
        let drow_off = (y as usize) * (w as usize) * 4;
        for x in 0..(w as usize) {
            let so = x * 4;
            let pre = premultiply_bgra_pixel([srow[so], srow[so + 1], srow[so + 2], srow[so + 3]]);
            let doff = drow_off + x * 4;
            dst[doff] = pre[2];
            dst[doff + 1] = pre[1];
            dst[doff + 2] = pre[0];
            dst[doff + 3] = pre[3];
        }
    }
    Some(pixmap)
}

/// 将 `tiny_skia::Pixmap`（预乘 RGBA）还原为直通 `Bgra8Straight` `ImageBuf`。
pub fn pixmap_to_image_buf(pixmap: &Pixmap) -> ImageBuf {
    let w = pixmap.width();
    let h = pixmap.height();
    let mut out = ImageBuf::new_zeroed(w, h, PixelFormat::Bgra8Straight)
        .expect("pixmap dimensions are valid");
    let src = pixmap.data();
    for y in 0..h {
        let srow_off = (y as usize) * (w as usize) * 4;
        let drow = out.row_mut(y);
        for x in 0..(w as usize) {
            let so = srow_off + x * 4;
            let straight = unpremultiply_bgra_pixel([src[so + 2], src[so + 1], src[so], src[so + 3]]);
            let doff = x * 4;
            drow[doff..doff + 4].copy_from_slice(&straight);
        }
    }
    out
}

#[inline]
fn to_skia_color(c: MarkupColor) -> Color {
    Color::from_rgba8(c.r, c.g, c.b, c.a)
}

#[inline]
fn make_paint(c: MarkupColor, blend: BlendMode) -> Paint<'static> {
    let mut paint = Paint::default();
    paint.set_color(to_skia_color(c));
    paint.anti_alias = true;
    paint.blend_mode = blend;
    paint
}

#[inline]
fn round_stroke(width: f32) -> Stroke {
    Stroke {
        width: width.max(1.0),
        miter_limit: 4.0,
        line_cap: LineCap::Round,
        line_join: LineJoin::Round,
        dash: None,
    }
}

fn build_polyline_path(pts: &[(f32, f32)], closed: bool) -> Option<Path> {
    if pts.len() < 2 {
        return None;
    }
    let mut pb = PathBuilder::new();
    pb.move_to(pts[0].0, pts[0].1);
    for &p in &pts[1..] {
        pb.line_to(p.0, p.1);
    }
    if closed {
        pb.close();
    }
    pb.finish()
}

fn stroke_adaptive_dash(
    pixmap: &mut Pixmap,
    dash: &AdaptiveDashResult,
    paint: &Paint<'_>,
    width: f32,
    tf: Transform,
) {
    let st = round_stroke(width);
    for seg in &dash.segments {
        if let Some(p) = build_polyline_path(seg, false) {
            pixmap.stroke_path(&p, paint, &st, tf, None);
        }
    }
    let dot_r = (width * 0.52).max(0.8);
    for &(dx, dy) in &dash.dots {
        if let Some(dot) = build_ellipse_path(dx, dy, dot_r, dot_r) {
            pixmap.fill_path(&dot, paint, FillRule::Winding, tf, None);
        }
    }
}

/// 构建圆角矩形矢量路径（半径自动夹紧至短边一半）。
pub fn build_rounded_rect_path(rect: Rect, radius: f32) -> Option<Path> {
    let r = radius.clamp(0.0, rect.width().min(rect.height()) * 0.5);
    let mut pb = PathBuilder::new();
    let x0 = rect.left();
    let y0 = rect.top();
    let x1 = rect.right();
    let y1 = rect.bottom();
    if r <= 0.25 {
        pb.push_rect(rect);
        return pb.finish();
    }
    const KAPPA: f32 = 0.552_284_8;
    let k = r * KAPPA;
    pb.move_to(x0 + r, y0);
    pb.line_to(x1 - r, y0);
    pb.cubic_to(x1 - r + k, y0, x1, y0 + r - k, x1, y0 + r);
    pb.line_to(x1, y1 - r);
    pb.cubic_to(x1, y1 - r + k, x1 - r + k, y1, x1 - r, y1);
    pb.line_to(x0 + r, y1);
    pb.cubic_to(x0 + r - k, y1, x0, y1 - r + k, x0, y1 - r);
    pb.line_to(x0, y0 + r);
    pb.cubic_to(x0, y0 + r - k, x0 + r - k, y0, x0 + r, y0);
    pb.close();
    pb.finish()
}

/// 构建高精度 4 段三次贝塞尔椭圆路径。
pub fn build_ellipse_path(cx: f32, cy: f32, rx: f32, ry: f32) -> Option<Path> {
    if rx <= 0.25 || ry <= 0.25 {
        return None;
    }
    const KAPPA: f32 = 0.552_284_8;
    let kx = rx * KAPPA;
    let ky = ry * KAPPA;
    let mut pb = PathBuilder::new();
    pb.move_to(cx, cy - ry);
    pb.cubic_to(cx + kx, cy - ry, cx + rx, cy - ky, cx + rx, cy);
    pb.cubic_to(cx + rx, cy + ky, cx + kx, cy + ry, cx, cy + ry);
    pb.cubic_to(cx - kx, cy + ry, cx - rx, cy + ky, cx - rx, cy);
    pb.cubic_to(cx - rx, cy - ky, cx - kx, cy - ry, cx, cy - ry);
    pb.close();
    pb.finish()
}

pub use crate::arrows::{
    CubicRibbonArrowMesh, SweepFadeArrowMesh, TaperedArrowMesh, build_cubic_ribbon_arrow_mesh,
    build_sweep_fade_arrow_mesh, build_tapered_arrow_mesh, eval_cubic_bezier_frame,
    eval_curved_text_points, eval_wavy_points, resolve_cubic_ribbon_points,
    resolve_sweep_fade_points,
};

#[allow(clippy::too_many_arguments)]
fn draw_line_cap(
    pixmap: &mut Pixmap,
    tip: (f32, f32),
    dir: (f32, f32),
    cap: LineCapStyle,
    thickness: f32,
    max_head_len: f32,
    color: MarkupColor,
    tf: Transform,
) {
    if cap == LineCapStyle::None {
        return;
    }
    let len = dir.0.hypot(dir.1);
    if len < 1e-4 {
        return;
    }
    let (ux, uy) = (dir.0 / len, dir.1 / len);
    let (nx, ny) = (-uy, ux);
    let t = thickness.max(1.0);
    let mut head_len = (t * 3.5).max(12.0);
    if max_head_len > 4.0 && head_len > max_head_len {
        head_len = max_head_len;
    }
    let head_w = head_len * 0.56;
    let paint = make_paint(color, BlendMode::SourceOver);
    let outline_w = (t * 0.85).max(1.2);
    let stroke = round_stroke(outline_w);

    match cap {
        LineCapStyle::None => {}
        LineCapStyle::OpenArrow => {
            let mut pb = PathBuilder::new();
            pb.move_to(tip.0 - ux * head_len + nx * head_w, tip.1 - uy * head_len + ny * head_w);
            pb.line_to(tip.0, tip.1);
            pb.line_to(tip.0 - ux * head_len - nx * head_w, tip.1 - uy * head_len - ny * head_w);
            if let Some(p) = pb.finish() {
                pixmap.stroke_path(&p, &paint, &round_stroke(t), tf, None);
            }
        }
        LineCapStyle::SolidTriangle | LineCapStyle::HollowTriangle => {
            let mut tri_len = if cap == LineCapStyle::HollowTriangle {
                (t * 3.8).max(15.0)
            } else {
                head_len
            };
            if max_head_len > 4.0 && tri_len > max_head_len {
                tri_len = max_head_len;
            }
            let tri_w = tri_len * 0.56;
            let mut pb = PathBuilder::new();
            pb.move_to(tip.0, tip.1);
            pb.line_to(tip.0 - ux * tri_len + nx * tri_w, tip.1 - uy * tri_len + ny * tri_w);
            pb.line_to(tip.0 - ux * tri_len - nx * tri_w, tip.1 - uy * tri_len - ny * tri_w);
            pb.close();
            if let Some(p) = pb.finish() {
                if cap == LineCapStyle::SolidTriangle {
                    pixmap.fill_path(&p, &paint, FillRule::Winding, tf, None);
                } else {
                    pixmap.stroke_path(&p, &paint, &stroke, tf, None);
                }
            }
        }
        LineCapStyle::StealthArrow => {
            let mut pb = PathBuilder::new();
            pb.move_to(tip.0, tip.1);
            pb.line_to(tip.0 - ux * head_len + nx * head_w, tip.1 - uy * head_len + ny * head_w);
            pb.line_to(tip.0 - ux * (head_len * 0.70), tip.1 - uy * (head_len * 0.70));
            pb.line_to(tip.0 - ux * head_len - nx * head_w, tip.1 - uy * head_len - ny * head_w);
            pb.close();
            if let Some(p) = pb.finish() {
                pixmap.fill_path(&p, &paint, FillRule::Winding, tf, None);
            }
        }
        LineCapStyle::SolidCircle => {
            let mut r = (t * 1.45).max(4.5);
            if max_head_len > 4.0 && r * 1.6 > max_head_len {
                r = (max_head_len / 1.6).max(2.5);
            }
            let cx = tip.0 - ux * r * 0.6;
            let cy = tip.1 - uy * r * 0.6;
            if let Some(p) = build_ellipse_path(cx, cy, r, r) {
                pixmap.fill_path(&p, &paint, FillRule::Winding, tf, None);
            }
        }
        LineCapStyle::HollowCircle => {
            let mut r = (t * 1.65).max(5.5);
            if max_head_len > 4.0 && r * 2.0 > max_head_len {
                r = (max_head_len * 0.5).max(2.5);
            }
            let cx = tip.0 - ux * r;
            let cy = tip.1 - uy * r;
            if let Some(p) = build_ellipse_path(cx, cy, r, r) {
                pixmap.stroke_path(&p, &paint, &stroke, tf, None);
            }
        }
        LineCapStyle::SolidDiamond | LineCapStyle::HollowDiamond => {
            let mut d_len = if cap == LineCapStyle::HollowDiamond {
                head_len * 1.05
            } else {
                head_len * 0.96
            };
            if max_head_len > 4.0 && d_len > max_head_len {
                d_len = max_head_len;
            }
            let half_w = d_len * 0.42;
            let mid = (tip.0 - ux * d_len * 0.5, tip.1 - uy * d_len * 0.5);
            let tail = (tip.0 - ux * d_len, tip.1 - uy * d_len);
            let mut pb = PathBuilder::new();
            pb.move_to(tip.0, tip.1);
            pb.line_to(mid.0 + nx * half_w, mid.1 + ny * half_w);
            pb.line_to(tail.0, tail.1);
            pb.line_to(mid.0 - nx * half_w, mid.1 - ny * half_w);
            pb.close();
            if let Some(p) = pb.finish() {
                if cap == LineCapStyle::SolidDiamond {
                    pixmap.fill_path(&p, &paint, FillRule::Winding, tf, None);
                } else {
                    pixmap.stroke_path(&p, &paint, &stroke, tf, None);
                }
            }
        }
        LineCapStyle::BarStop => {
            let half = (t * 2.0).clamp(5.0, 22.0);
            let mut pb = PathBuilder::new();
            pb.move_to(tip.0 + nx * half, tip.1 + ny * half);
            pb.line_to(tip.0 - nx * half, tip.1 - ny * half);
            if let Some(p) = pb.finish() {
                pixmap.stroke_path(&p, &paint, &round_stroke(t), tf, None);
            }
        }
    }
}

fn rotation_transform(elem: &MarkupElement) -> Transform {
    if !elem.supports_rotation() || elem.rotation_deg.abs() < 0.05 {
        return Transform::identity();
    }
    let bbox = elem.bounding_box();
    let cx = (bbox.left + bbox.right) as f32 * 0.5;
    let cy = (bbox.top + bbox.bottom) as f32 * 0.5;
    Transform::from_rotate_at(elem.rotation_deg, cx, cy)
}

/// 纯 Rust 块马赛克滤镜（结合 `ImageBuf` 区域块均值，支持连续胶囊自由涂抹与旋转矩形）。
pub fn apply_mosaic_effect(canvas: &mut ImageBuf, elem: &MarkupElement) {
    let w = canvas.width() as i32;
    let h = canvas.height() as i32;
    if w <= 0 || h <= 0 {
        return;
    }
    let block = elem.mosaic_block_size.clamp(2, 64);
    let mask = build_effect_region_mask(w as u32, h as u32, elem);
    let (x0, y0, x1, y1) = compute_mask_bounds(&mask, w, h);
    if x0 >= x1 || y0 >= y1 {
        return;
    }
    let mut bgra = canvas.convert_to(PixelFormat::Bgra8Straight);

    let mut by = (y0 / block) * block;
    while by < y1 {
        let by_end = (by + block).min(h);
        let mut bx = (x0 / block) * block;
        while bx < x1 {
            let bx_end = (bx + block).min(w);
            let mut sum = [0u64; 3];
            let mut cnt = 0u64;
            for py in by..by_end {
                let row = bgra.row(py as u32);
                let mrow = mask.row(py as u32);
                for px in bx..bx_end {
                    if mrow[px as usize] > 0 {
                        let o = (px as usize) * 4;
                        sum[0] += row[o] as u64;
                        sum[1] += row[o + 1] as u64;
                        sum[2] += row[o + 2] as u64;
                        cnt += 1;
                    }
                }
            }
            if let Some(avg_b) = sum[0].checked_div(cnt) {
                let avg = [
                    avg_b as u8,
                    sum[1].checked_div(cnt).unwrap_or(0) as u8,
                    sum[2].checked_div(cnt).unwrap_or(0) as u8,
                ];
                for py in by..by_end {
                    let mrow = mask.row(py as u32);
                    let drow = bgra.row_mut(py as u32);
                    for px in bx..bx_end {
                        if mrow[px as usize] > 0 {
                            let o = (px as usize) * 4;
                            drow[o] = avg[0];
                            drow[o + 1] = avg[1];
                            drow[o + 2] = avg[2];
                        }
                    }
                }
            }
            bx += block;
        }
        by += block;
    }

    *canvas = if canvas.format() == PixelFormat::Bgra8Straight {
        bgra
    } else {
        bgra.convert_to(canvas.format())
    };
}

/// 纯 Rust 区域高斯模糊滤镜（基于 `t3k_graphics::gaussian_blur_separable`，零 OpenCV，支持连续胶囊自由涂抹）。
pub fn apply_blur_effect(canvas: &mut ImageBuf, elem: &MarkupElement) {
    let w = canvas.width() as i32;
    let h = canvas.height() as i32;
    if w <= 0 || h <= 0 {
        return;
    }
    let mask = build_effect_region_mask(w as u32, h as u32, elem);
    let (ix0, iy0, ix1, iy1) = compute_mask_bounds(&mask, w, h);
    if ix0 >= ix1 || iy0 >= iy1 {
        return;
    }
    let sigma = elem.blur_radius.clamp(1.0, 48.0) * 0.55;
    let pad = (sigma * 3.0).ceil() as i32 + 2;
    let rx0 = (ix0 - pad).max(0);
    let ry0 = (iy0 - pad).max(0);
    let rx1 = (ix1 + pad).min(w);
    let ry1 = (iy1 + pad).min(h);
    if rx0 >= rx1 || ry0 >= ry1 {
        return;
    }
    let rw = (rx1 - rx0) as u32;
    let rh = (ry1 - ry0) as u32;

    let mut bgra = canvas.convert_to(PixelFormat::Bgra8Straight);
    let Some(mut sub) = ImageBuf::new_zeroed(rw, rh, PixelFormat::Bgra8Straight) else {
        return;
    };
    for y in 0..rh {
        let srow = bgra.row((ry0 + y as i32) as u32);
        let drow = sub.row_mut(y);
        let off = (rx0 as usize) * 4;
        drow.copy_from_slice(&srow[off..off + (rw as usize) * 4]);
    }
    let blurred = gaussian_blur_separable(&sub, sigma, sigma);
    for y in 0..rh {
        let gy = (ry0 + y as i32) as u32;
        let mrow = mask.row(gy);
        let brow = blurred.row(y);
        let drow = bgra.row_mut(gy);
        for x in 0..(rw as usize) {
            let gx = rx0 as usize + x;
            if mrow[gx] > 0 {
                let so = x * 4;
                let doff = gx * 4;
                drow[doff..doff + 3].copy_from_slice(&brow[so..so + 3]);
            }
        }
    }
    *canvas = if canvas.format() == PixelFormat::Bgra8Straight {
        bgra
    } else {
        bgra.convert_to(canvas.format())
    };
}

fn compute_mask_bounds(mask: &ImageBuf, w: i32, h: i32) -> (i32, i32, i32, i32) {
    let mut x0 = w;
    let mut y0 = h;
    let mut x1 = 0;
    let mut y1 = 0;
    for y in 0..h {
        let row = mask.row(y as u32);
        for x in 0..w {
            if row[x as usize] > 0 {
                x0 = x0.min(x);
                y0 = y0.min(y);
                x1 = x1.max(x + 1);
                y1 = y1.max(y + 1);
            }
        }
    }
    (x0, y0, x1, y1)
}

/// 构造滤镜区域掩码：自由涂抹改为连续胶囊线段扫掠（彻底去断孔珠串！），矩形模式支持旋转。
fn build_effect_region_mask(w: u32, h: u32, elem: &MarkupElement) -> ImageBuf {
    let mut mask = ImageBuf::new_zeroed(w, h, PixelFormat::Gray8).expect("valid canvas");
    let wi = w as i32;
    let hi = h as i32;
    if wi <= 0 || hi <= 0 {
        return mask;
    }
    if elem.effect_freehand_mode && !elem.pen_points.is_empty() {
        let r = (elem.effect_brush_width.max(4) as f32 * 0.5).max(2.0);
        let r_ceil = r.ceil() as i32;
        let r2 = r * r;
        let mut stamp_capsule = |ax: f32, ay: f32, bx: f32, by: f32| {
            let min_x = (ax.min(bx).floor() as i32 - r_ceil).max(0);
            let max_x = (ax.max(bx).ceil() as i32 + r_ceil).min(wi - 1);
            let min_y = (ay.min(by).floor() as i32 - r_ceil).max(0);
            let max_y = (ay.max(by).ceil() as i32 + r_ceil).min(hi - 1);
            if min_x > max_x || min_y > max_y {
                return;
            }
            let vx = bx - ax;
            let vy = by - ay;
            let len_sq = vx * vx + vy * vy;
            for y in min_y..=max_y {
                let row = mask.row_mut(y as u32);
                let py = y as f32;
                for x in min_x..=max_x {
                    let px = x as f32;
                    let t = if len_sq > 1e-6 {
                        (((px - ax) * vx + (py - ay) * vy) / len_sq).clamp(0.0, 1.0)
                    } else {
                        0.0
                    };
                    let dx = px - (ax + vx * t);
                    let dy = py - (ay + vy * t);
                    if dx * dx + dy * dy <= r2 {
                        row[x as usize] = 255;
                    }
                }
            }
        };
        if elem.pen_points.len() == 1 {
            let p = elem.pen_points[0];
            stamp_capsule(p.x as f32, p.y as f32, p.x as f32, p.y as f32);
        } else {
            for seg in elem.pen_points.windows(2) {
                stamp_capsule(
                    seg[0].x as f32,
                    seg[0].y as f32,
                    seg[1].x as f32,
                    seg[1].y as f32,
                );
            }
        }
    } else {
        let bbox = elem.bounding_box();
        if elem.supports_rotation() && elem.rotation_deg.abs() >= 0.05 {
            let cx = (bbox.left + bbox.right) as f32 * 0.5;
            let cy = (bbox.top + bbox.bottom) as f32 * 0.5;
            let half_w = bbox.width() as f32 * 0.5;
            let half_h = bbox.height() as f32 * 0.5;
            let rad = (-elem.rotation_deg).to_radians();
            let (s, c) = rad.sin_cos();
            let diag = half_w.hypot(half_h).ceil() as i32 + 2;
            let x0 = (cx.floor() as i32 - diag).max(0);
            let y0 = (cy.floor() as i32 - diag).max(0);
            let x1 = (cx.ceil() as i32 + diag).min(wi);
            let y1 = (cy.ceil() as i32 + diag).min(hi);
            for y in y0..y1 {
                let row = mask.row_mut(y as u32);
                let dy = y as f32 + 0.5 - cy;
                for x in x0..x1 {
                    let dx = x as f32 + 0.5 - cx;
                    let lx = dx * c - dy * s;
                    let ly = dx * s + dy * c;
                    if lx.abs() <= half_w && ly.abs() <= half_h {
                        row[x as usize] = 255;
                    }
                }
            }
        } else {
            let x0 = bbox.left.max(0);
            let y0 = bbox.top.max(0);
            let x1 = bbox.right.min(wi);
            let y1 = bbox.bottom.min(hi);
            if x0 < x1 && y0 < y1 {
                for y in y0..y1 {
                    mask.row_mut(y as u32)[x0 as usize..x1 as usize].fill(255);
                }
            }
        }
    }
    mask
}

/// 采样 `ImageBuf` 指定区域平均感知亮度 `[0.0, 1.0]`，用于文字自适应描边色与荧光笔深/浅底自适应混合。
pub fn sample_region_luminance(img: &ImageBuf, rect: RectI) -> f32 {
    let w = img.width() as i32;
    let h = img.height() as i32;
    if w <= 0 || h <= 0 {
        return 0.5;
    }
    let x0 = rect.left.clamp(0, w - 1);
    let y0 = rect.top.clamp(0, h - 1);
    let x1 = rect.right.clamp(x0 + 1, w);
    let y1 = rect.bottom.clamp(y0 + 1, h);
    let bgra = img.convert_to(PixelFormat::Bgra8Straight);
    let step_x = ((x1 - x0) / 16).max(1);
    let step_y = ((y1 - y0) / 16).max(1);
    let mut sum = 0.0f64;
    let mut cnt = 0usize;
    let mut y = y0;
    while y < y1 {
        let row = bgra.row(y as u32);
        let mut x = x0;
        while x < x1 {
            let o = (x as usize) * 4;
            let luma = (0.2126 * row[o + 2] as f64
                + 0.7152 * row[o + 1] as f64
                + 0.0722 * row[o] as f64)
                / 255.0;
            sum += luma;
            cnt += 1;
            x += step_x;
        }
        y += step_y;
    }
    if cnt == 0 {
        0.5
    } else {
        (sum / cnt as f64) as f32
    }
}

/// 根据文字色与背景亮度求解高对比自适应描边色。
pub fn compute_adaptive_text_outline_color(text_color: MarkupColor, bg_luma: f32) -> MarkupColor {
    let text_luma = (0.2126 * text_color.r as f32
        + 0.7152 * text_color.g as f32
        + 0.0722 * text_color.b as f32)
        / 255.0;
    if text_luma > 0.55 {
        MarkupColor::rgba(15, 23, 42, 255)
    } else if (text_luma < 0.35 && bg_luma < 0.50) || bg_luma < 0.45 {
        MarkupColor::WHITE
    } else {
        MarkupColor::rgba(15, 23, 42, 255)
    }
}

/// 矢量与特效统一光栅化引擎。
pub struct MarkupRasterizer;

impl MarkupRasterizer {
    /// 按光学同构层序渲染全部标注图元（与 D2D 实时预览 100% 同构）：
    /// - **Layer 1A（前置基础滤镜层）**：排在首个前景标注之前的 `Mosaic`/`Blur`/`Inpaint`；
    /// - **Layer 1B（多聚光灯联合遮罩层）**：多聚光灯亮区求几何并集，一次性压暗背景，绝不二次压黑；
    /// - **Layer 1C（常规前景与后置滤镜层）**：按创建顺序渲染全部非放大镜前景图元（文字/矢量/荧光笔/序号/原位改字）
    ///   以及盖在早先文字/图形之上的后置 `Mosaic`/`Blur`/`Inpaint`（自然遮挡早先标注）；
    /// - **Layer 2（光学放大镜层）**：全部 `Magnifier` 置于常规标注之上，统一从纯净的 Layer 1 完整合成快照采样，
    ///   确保无论先写字后放放大镜还是先放放大镜后写字均 100% 放大画面上的一切标注，且多放大镜互不自采样递归。
    pub fn composite(base: &ImageBuf, elements: &[MarkupElement]) -> Option<ImageBuf> {
        let mut canvas = base.convert_to(PixelFormat::Bgra8Straight);
        if elements.is_empty() {
            return Some(canvas);
        }

        let is_base_filter = |t: MarkupTool| {
            matches!(t, MarkupTool::Mosaic | MarkupTool::Blur | MarkupTool::Inpaint)
        };
        let is_regular_fg = |t: MarkupTool| {
            !is_base_filter(t)
                && !matches!(
                    t,
                    MarkupTool::Spotlight
                        | MarkupTool::Magnifier
                        | MarkupTool::Eraser
                        | MarkupTool::Watermark
                )
        };

        let first_fg_idx = elements
            .iter()
            .position(|e| is_regular_fg(e.tool))
            .unwrap_or(elements.len());

        let mut spotlights: Vec<&MarkupElement> = Vec::new();
        let mut magnifiers: Vec<&MarkupElement> = Vec::new();

        // Layer 1A: 排在首个常规前景之前的初始隐私滤镜
        for (idx, elem) in elements.iter().enumerate() {
            if elem.tool == MarkupTool::Spotlight {
                spotlights.push(elem);
            } else if elem.tool == MarkupTool::Magnifier {
                magnifiers.push(elem);
            } else if idx < first_fg_idx && is_base_filter(elem.tool) {
                Self::render_element(&mut canvas, elem);
            }
        }

        // Layer 1B: 多聚光灯联合遮罩层（亮区几何并集一次性压暗背景）
        if !spotlights.is_empty() {
            Self::render_unified_spotlights(&mut canvas, &spotlights);
        }

        // Layer 1C: 常规前景标注 + 排在常规前景之后的后置隐私滤镜（自然遮挡早先文字/图形）
        for (idx, elem) in elements.iter().enumerate() {
            if matches!(elem.tool, MarkupTool::Spotlight | MarkupTool::Magnifier) {
                continue;
            }
            if idx < first_fg_idx && is_base_filter(elem.tool) {
                continue;
            }
            Self::render_element(&mut canvas, elem);
        }

        // Layer 2: 光学放大镜层（统一采集纯净 Layer 1 完整合成画面，互不递归自采样）
        if !magnifiers.is_empty() {
            let optical_source = canvas.clone();
            for elem in magnifiers {
                render_magnifier_element_from_source(&mut canvas, &optical_source, elem);
            }
        }
        Some(canvas)
    }

    /// 渲染单个图元至目标 `ImageBuf`（原位修改）。
    pub fn render_element(canvas: &mut ImageBuf, elem: &MarkupElement) {
        match elem.tool {
            MarkupTool::Mosaic => {
                apply_mosaic_effect(canvas, elem);
                return;
            }
            MarkupTool::Blur => {
                apply_blur_effect(canvas, elem);
                return;
            }
            MarkupTool::Inpaint => {
                let _ = apply_inpaint_element_to_canvas(canvas, elem, false);
                return;
            }
            MarkupTool::TextReplace => {
                let spec = TextReplaceRenderSpec {
                    source_rect: elem.bounding_box(),
                    char_boxes: elem.replace_char_boxes.clone(),
                    original_text: elem.replace_original_text.clone(),
                    new_text: elem.text.clone(),
                    text_color: elem.color,
                    font_size_px: elem.font_size,
                    font_weight: if elem.font_bold { 700 } else { 400 },
                    font_class: elem.replace_font_class,
                    offset_x: 0.0,
                    offset_y: 0.0,
                    bg_mode: elem.replace_bg_mode,
                    style_initialized: false,
                    reflow_right_tail: false,
                    right_tail_rect: RectI::default(),
                };
                let _ = TextReplaceEngine::render_replacement(canvas, &spec);
                return;
            }
            MarkupTool::Magnifier => {
                render_magnifier_element(canvas, elem);
                return;
            }
            MarkupTool::Spotlight => {
                Self::render_unified_spotlights(canvas, &[elem]);
                return;
            }
            MarkupTool::Highlight => {
                Self::render_highlight_canvas(canvas, elem);
                return;
            }
            MarkupTool::Text | MarkupTool::CurvedText => {
                let bg_luma = sample_region_luminance(canvas, elem.bounding_box());
                Self::render_text_canvas(canvas, elem, bg_luma);
                return;
            }
            MarkupTool::Number => {
                Self::render_number_canvas(canvas, elem);
                return;
            }
            MarkupTool::Eraser | MarkupTool::Watermark => {
                return;
            }
            _ => {}
        }

        let Some(mut pixmap) = image_buf_to_pixmap(canvas) else {
            return;
        };
        let tf = rotation_transform(elem);
        match elem.tool {
            MarkupTool::Rectangle | MarkupTool::RoundedRectangle => {
                Self::render_rectangle(&mut pixmap, elem, tf);
            }
            MarkupTool::Ellipse => {
                Self::render_ellipse(&mut pixmap, elem, tf);
            }
            MarkupTool::Line | MarkupTool::DashedLine => {
                Self::render_line(&mut pixmap, elem, tf);
            }
            MarkupTool::Arrow | MarkupTool::CurvedArrow => {
                Self::render_arrow(&mut pixmap, elem, tf);
            }
            MarkupTool::Pen => {
                Self::render_pen(&mut pixmap, elem, tf);
            }
            _ => {}
        }
        *canvas = pixmap_to_image_buf(&pixmap);
    }

    /// 多聚光灯联合遮罩层：将所有聚光灯亮区绘制到单张 Alpha 掩膜求几何并集，一次性压暗亮区外背景。
    fn render_unified_spotlights(canvas: &mut ImageBuf, spotlights: &[&MarkupElement]) {
        let w = canvas.width();
        let h = canvas.height();
        if w == 0 || h == 0 || spotlights.is_empty() {
            return;
        }
        let Some(mut lit_pm) = Pixmap::new(w, h) else {
            return;
        };
        let white_paint = make_paint(MarkupColor::WHITE, BlendMode::SourceOver);
        let mut max_dim_alpha = 0.0f32;

        for &elem in spotlights {
            max_dim_alpha = max_dim_alpha.max(elem.spotlight_dim_alpha.clamp(0.15, 0.85));
            let bbox = elem.bounding_box();
            let Some(hole) = Rect::from_ltrb(
                bbox.left as f32,
                bbox.top as f32,
                bbox.right as f32,
                bbox.bottom as f32,
            ) else {
                continue;
            };
            let tf = rotation_transform(elem);
            let path = if elem.spotlight_ellipse {
                build_ellipse_path(
                    (hole.left() + hole.right()) * 0.5,
                    (hole.top() + hole.bottom()) * 0.5,
                    hole.width() * 0.5,
                    hole.height() * 0.5,
                )
            } else {
                build_rounded_rect_path(hole, elem.corner_radius)
            };
            if let Some(p) = path {
                lit_pm.fill_path(&p, &white_paint, FillRule::Winding, tf, None);
            }
        }

        // 对亮区之外像素一次性压暗 `max_dim_alpha`（亮区交并区域 100% 保持原亮度零二次压黑）
        let mut bgra = canvas.convert_to(PixelFormat::Bgra8Straight);
        let mdata = lit_pm.data();
        for y in 0..h {
            let drow = bgra.row_mut(y);
            let mrow_off = (y as usize) * (w as usize) * 4;
            for x in 0..(w as usize) {
                let lit_cov = mdata[mrow_off + x * 4 + 3] as f32 / 255.0;
                let dim = (1.0 - lit_cov) * max_dim_alpha;
                if dim <= 1e-4 {
                    continue;
                }
                let inv = 1.0 - dim;
                let o = x * 4;
                drow[o] = (drow[o] as f32 * inv).round().clamp(0.0, 255.0) as u8;
                drow[o + 1] = (drow[o + 1] as f32 * inv).round().clamp(0.0, 255.0) as u8;
                drow[o + 2] = (drow[o + 2] as f32 * inv).round().clamp(0.0, 255.0) as u8;
            }
        }

        // 绘制各聚光灯可选高亮边框
        let any_border = spotlights.iter().any(|e| e.spotlight_border);
        if any_border && let Some(mut pm) = image_buf_to_pixmap(&bgra) {
            for &elem in spotlights {
                if !elem.spotlight_border {
                    continue;
                }
                let bbox = elem.bounding_box();
                let Some(hole) = Rect::from_ltrb(
                    bbox.left as f32,
                    bbox.top as f32,
                    bbox.right as f32,
                    bbox.bottom as f32,
                ) else {
                    continue;
                };
                let tf = rotation_transform(elem);
                let sw = elem.thickness.max(2.0) * elem.dpi_scale.clamp(1.0, 4.0);
                let paint = make_paint(elem.color, BlendMode::SourceOver);
                if elem.spotlight_ellipse {
                    let (cx, cy) = ((hole.left() + hole.right()) * 0.5, (hole.top() + hole.bottom()) * 0.5);
                    let (rx, ry) = (hole.width() * 0.5, hole.height() * 0.5);
                    Self::stroke_ellipse_styled(&mut pm, cx, cy, rx, ry, sw, elem.line_style, &paint, tf);
                } else {
                    Self::stroke_rect_styled(
                        &mut pm,
                        hole,
                        elem.corner_radius,
                        sw,
                        elem.line_style,
                        &paint,
                        tf,
                    );
                }
            }
            bgra = pixmap_to_image_buf(&pm);
        }

        *canvas = if canvas.format() == PixelFormat::Bgra8Straight {
            bgra
        } else {
            bgra.convert_to(canvas.format())
        };
    }

    fn stroke_rect_styled(
        pixmap: &mut Pixmap,
        rect: Rect,
        radius: f32,
        width: f32,
        style: LineStyle,
        paint: &Paint<'_>,
        tf: Transform,
    ) {
        match style {
            LineStyle::Solid => {
                if let Some(p) = build_rounded_rect_path(rect, radius) {
                    pixmap.stroke_path(&p, paint, &round_stroke(width), tf, None);
                }
            }
            LineStyle::Wavy => {
                let contour = build_rounded_rect_float_contour(
                    rect.left(),
                    rect.top(),
                    rect.width(),
                    rect.height(),
                    radius,
                    10,
                );
                let wavy = solve_phase_locked_wavy_polyline(&contour, true, width, 0.0, 0.0);
                if let Some(p) = build_polyline_path(&wavy, true) {
                    pixmap.stroke_path(&p, paint, &round_stroke(width), tf, None);
                }
            }
            LineStyle::Dashed | LineStyle::Dotted | LineStyle::DashDot => {
                let dash = solve_rect_adaptive_dash(
                    rect.left(),
                    rect.top(),
                    rect.width(),
                    rect.height(),
                    radius,
                    width,
                    style,
                    0.0,
                );
                stroke_adaptive_dash(pixmap, &dash, paint, width, tf);
            }
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn stroke_ellipse_styled(
        pixmap: &mut Pixmap,
        cx: f32,
        cy: f32,
        rx: f32,
        ry: f32,
        width: f32,
        style: LineStyle,
        paint: &Paint<'_>,
        tf: Transform,
    ) {
        match style {
            LineStyle::Solid => {
                if let Some(p) = build_ellipse_path(cx, cy, rx, ry) {
                    pixmap.stroke_path(&p, paint, &round_stroke(width), tf, None);
                }
            }
            LineStyle::Wavy => {
                let contour = build_ellipse_float_contour(cx, cy, rx, ry, 0.0);
                let wavy = solve_phase_locked_wavy_polyline(&contour, true, width, 0.0, 0.0);
                if let Some(p) = build_polyline_path(&wavy, true) {
                    pixmap.stroke_path(&p, paint, &round_stroke(width), tf, None);
                }
            }
            LineStyle::Dashed | LineStyle::Dotted | LineStyle::DashDot => {
                let contour = build_ellipse_float_contour(cx, cy, rx, ry, 0.0);
                let dash = solve_closed_smooth_adaptive_dash(&contour, width, style, 0.0, 4);
                stroke_adaptive_dash(pixmap, &dash, paint, width, tf);
            }
        }
    }

    /// 矩形/圆角矩形：彻底移除 `text_shadow`/`arrow_shadow` 污染，支持锁角虚线与全工具波浪线。
    fn render_rectangle(pixmap: &mut Pixmap, elem: &MarkupElement, tf: Transform) {
        let bbox = elem.bounding_box();
        let Some(rect) = Rect::from_ltrb(
            bbox.left as f32,
            bbox.top as f32,
            bbox.right as f32,
            bbox.bottom as f32,
        ) else {
            return;
        };
        let radius = if elem.tool == MarkupTool::RoundedRectangle {
            elem.corner_radius.max(8.0)
        } else {
            elem.corner_radius
        };
        let border_w = if elem.shape_border_width > 0.0 {
            elem.shape_border_width
        } else {
            elem.thickness
        } * elem.dpi_scale.clamp(1.0, 4.0);

        if elem.fill
            && let Some(path) = build_rounded_rect_path(rect, radius)
        {
            let fill_color = if elem.shape_fill_color.is_auto() {
                elem.color
            } else {
                elem.shape_fill_color
            };
            let paint = make_paint(fill_color, BlendMode::SourceOver);
            pixmap.fill_path(&path, &paint, FillRule::Winding, tf, None);
        }
        if elem.shape_border_enabled || !elem.fill {
            let border_color = if elem.shape_border_color.is_auto() {
                elem.color
            } else {
                elem.shape_border_color
            };
            let paint = make_paint(border_color, BlendMode::SourceOver);
            Self::stroke_rect_styled(pixmap, rect, radius, border_w, elem.line_style, &paint, tf);
        }
    }

    /// 椭圆：彻底移除 `text_shadow`/`arrow_shadow` 污染，支持锁相虚线与波浪线。
    fn render_ellipse(pixmap: &mut Pixmap, elem: &MarkupElement, tf: Transform) {
        let bbox = elem.bounding_box();
        let cx = (bbox.left + bbox.right) as f32 * 0.5;
        let cy = (bbox.top + bbox.bottom) as f32 * 0.5;
        let rx = bbox.width() as f32 * 0.5;
        let ry = bbox.height() as f32 * 0.5;
        let border_w = if elem.shape_border_width > 0.0 {
            elem.shape_border_width
        } else {
            elem.thickness
        } * elem.dpi_scale.clamp(1.0, 4.0);

        if elem.fill
            && let Some(path) = build_ellipse_path(cx, cy, rx, ry)
        {
            let fill_color = if elem.shape_fill_color.is_auto() {
                elem.color
            } else {
                elem.shape_fill_color
            };
            let paint = make_paint(fill_color, BlendMode::SourceOver);
            pixmap.fill_path(&path, &paint, FillRule::Winding, tf, None);
        }
        if elem.shape_border_enabled || !elem.fill {
            let border_color = if elem.shape_border_color.is_auto() {
                elem.color
            } else {
                elem.shape_border_color
            };
            let paint = make_paint(border_color, BlendMode::SourceOver);
            Self::stroke_ellipse_styled(pixmap, cx, cy, rx, ry, border_w, elem.line_style, &paint, tf);
        }
    }

    /// 渲染带起终点 10 种端帽、主线回缩防穿心、锁角虚线与波浪线的折线/曲线（直线与标准箭头共用）。
    #[allow(clippy::too_many_arguments)]
    fn render_polyline_with_caps(
        pixmap: &mut Pixmap,
        pts: &[(f32, f32)],
        s_cap: LineCapStyle,
        e_cap: LineCapStyle,
        thickness: f32,
        style: LineStyle,
        color: MarkupColor,
        tf: Transform,
    ) {
        if pts.len() < 2 {
            return;
        }
        let mut total_len = 0.0f32;
        for w in pts.windows(2) {
            total_len += (w[1].0 - w[0].0).hypot(w[1].1 - w[0].1);
        }
        if total_len < 1.5 {
            return;
        }

        let dual_caps = s_cap != LineCapStyle::None && e_cap != LineCapStyle::None;
        let max_head_len = if dual_caps {
            ((total_len - thickness * 1.2) * 0.42).max(4.0)
        } else {
            total_len * 0.45
        };
        let lookback = max_head_len.min((thickness * 3.0).max(10.0));

        // 起点外指切线
        let mut s_ref = pts[1];
        let mut acc = 0.0f32;
        for i in 1..pts.len() {
            acc += (pts[i].0 - pts[i - 1].0).hypot(pts[i].1 - pts[i - 1].1);
            s_ref = pts[i];
            if acc >= lookback {
                break;
            }
        }
        let start_dir = (pts[0].0 - s_ref.0, pts[0].1 - s_ref.1);

        // 终点外指切线
        let mut e_ref = pts[pts.len() - 2];
        acc = 0.0;
        for i in (1..pts.len()).rev() {
            acc += (pts[i].0 - pts[i - 1].0).hypot(pts[i].1 - pts[i - 1].1);
            e_ref = pts[i - 1];
            if acc >= lookback {
                break;
            }
        }
        let last = *pts.last().unwrap();
        let end_dir = (last.0 - e_ref.0, last.1 - e_ref.1);

        let s_met = compute_cap_trim_metrics(s_cap, thickness, max_head_len);
        let e_met = compute_cap_trim_metrics(e_cap, thickness, max_head_len);
        let paint = make_paint(color, BlendMode::SourceOver);

        match style {
            LineStyle::Dashed | LineStyle::Dotted | LineStyle::DashDot => {
                let dash = solve_open_adaptive_dash(
                    pts,
                    thickness,
                    style,
                    s_met.dashed_visual_edge,
                    e_met.dashed_visual_edge,
                    s_met.dashed_clean_gap,
                    e_met.dashed_clean_gap,
                );
                stroke_adaptive_dash(pixmap, &dash, &paint, thickness, tf);
            }
            LineStyle::Wavy => {
                let trimmed = trim_polyline_ends(pts, s_met.solid_trim, e_met.solid_trim);
                if trimmed.len() >= 2 {
                    let wavy = solve_phase_locked_wavy_polyline(&trimmed, false, thickness, 0.0, 0.0);
                    if let Some(p) = build_polyline_path(&wavy, false) {
                        pixmap.stroke_path(&p, &paint, &round_stroke(thickness), tf, None);
                    }
                }
            }
            LineStyle::Solid => {
                let trimmed = trim_polyline_ends(pts, s_met.solid_trim, e_met.solid_trim);
                if let Some(p) = build_polyline_path(&trimmed, false) {
                    pixmap.stroke_path(&p, &paint, &round_stroke(thickness), tf, None);
                }
            }
        }

        draw_line_cap(pixmap, pts[0], start_dir, s_cap, thickness, max_head_len, color, tf);
        draw_line_cap(pixmap, last, end_dir, e_cap, thickness, max_head_len, color, tf);
    }

    fn render_line(pixmap: &mut Pixmap, elem: &MarkupElement, tf: Transform) {
        let pts = build_line_or_curve_path(elem);
        let style = if elem.tool == MarkupTool::DashedLine && elem.line_style == LineStyle::Solid {
            LineStyle::Dashed
        } else {
            elem.line_style
        };
        let w = elem.thickness * elem.dpi_scale.clamp(1.0, 4.0);
        let (s_cap, e_cap) = resolve_effective_line_caps(elem);
        Self::render_polyline_with_caps(pixmap, &pts, s_cap, e_cap, w, style, elem.color, tf);
    }

    /// 箭头：严格只判 `elem.arrow_shadow`（消除 `text_shadow` 污染），补齐全部外描边、`SweepFade` 尾无黑印、
    /// 全部 10 种端帽真实渲染、主线回缩不穿心与 `Wavy` 波浪线。
    fn render_arrow(pixmap: &mut Pixmap, elem: &MarkupElement, tf: Transform) {
        let p0 = (elem.start_pt.x as f32, elem.start_pt.y as f32);
        let p1 = (elem.end_pt.x as f32, elem.end_pt.y as f32);
        let eff_dpi = elem.dpi_scale.clamp(1.0, 4.0);
        let w = (elem.thickness * eff_dpi).max(2.0 * eff_dpi);
        let border_w = if elem.arrow_outline_width > 0.05 {
            elem.arrow_outline_width.clamp(0.0, 12.0) * eff_dpi
        } else {
            0.0
        };
        let has_shadow = elem.arrow_shadow;
        let outline_col = if elem.arrow_outline_color.is_auto() {
            let lum = (0.299 * elem.color.r as f32
                + 0.587 * elem.color.g as f32
                + 0.114 * elem.color.b as f32)
                / 255.0;
            if lum > 0.78 {
                MarkupColor::rgba(30, 41, 59, 255)
            } else {
                MarkupColor::WHITE
            }
        } else {
            elem.arrow_outline_color
        };

        if elem.arrow_style == ArrowStyle::SweepFade {
            let pts = resolve_sweep_fade_points(elem);
            let mesh = build_sweep_fade_arrow_mesh(pts[0], pts[1], pts[2], w);
            if mesh.valid
                && let Some(path) = build_polyline_path(&mesh.outline, true)
            {
                let base_a = if elem.color.a > 0 { elem.color.a } else { 255 };
                let op = base_a as f32 / 255.0;
                // 1. 轴向透明渐隐投影（尾部严格 0 alpha，根治尾部黑印！）
                if has_shadow {
                    let sh_mid = (42.0 * op).round() as u8;
                    let sh_end = (74.0 * op).round() as u8;
                    if let Some(sh_grad) = LinearGradient::new(
                        Point::from_xy(mesh.fade_start.0, mesh.fade_start.1),
                        Point::from_xy(mesh.fade_end.0, mesh.fade_end.1),
                        vec![
                            GradientStop::new(0.0, Color::from_rgba8(12, 18, 30, 0)),
                            GradientStop::new(0.36, Color::from_rgba8(12, 18, 30, sh_mid)),
                            GradientStop::new(mesh.opaque_stop, Color::from_rgba8(12, 18, 30, sh_end)),
                            GradientStop::new(1.0, Color::from_rgba8(12, 18, 30, sh_end)),
                        ],
                        SpreadMode::Pad,
                        Transform::identity(),
                    ) {
                        let sh_paint = Paint {
                            shader: sh_grad,
                            anti_alias: true,
                            ..Default::default()
                        };
                        pixmap.fill_path(
                            &path,
                            &sh_paint,
                            FillRule::Winding,
                            tf.post_translate(2.0 * eff_dpi, 2.8 * eff_dpi),
                            None,
                        );
                    }
                }
                // 2. 轴向透明渐隐外描边（尾部同步 0 alpha 融入背景）
                if border_w > 0.05 {
                    let b_max = ((if outline_col.a > 0 { outline_col.a } else { 255 }) as f32 * op)
                        .round() as u8;
                    let b_mid = (b_max as f32 * 0.55).round() as u8;
                    if let Some(b_grad) = LinearGradient::new(
                        Point::from_xy(mesh.fade_start.0, mesh.fade_start.1),
                        Point::from_xy(mesh.fade_end.0, mesh.fade_end.1),
                        vec![
                            GradientStop::new(0.0, Color::from_rgba8(outline_col.r, outline_col.g, outline_col.b, 0)),
                            GradientStop::new(0.38, Color::from_rgba8(outline_col.r, outline_col.g, outline_col.b, b_mid)),
                            GradientStop::new(mesh.opaque_stop, Color::from_rgba8(outline_col.r, outline_col.g, outline_col.b, b_max)),
                            GradientStop::new(1.0, Color::from_rgba8(outline_col.r, outline_col.g, outline_col.b, b_max)),
                        ],
                        SpreadMode::Pad,
                        Transform::identity(),
                    ) {
                        let bp = Paint {
                            shader: b_grad,
                            anti_alias: true,
                            ..Default::default()
                        };
                        pixmap.stroke_path(&path, &bp, &round_stroke(border_w * 1.85), tf, None);
                    }
                }
                // 3. 主体轴向渐隐填充
                let mid_a = (base_a as f32 * 0.56).round() as u8;
                if let Some(sh) = LinearGradient::new(
                    Point::from_xy(mesh.fade_start.0, mesh.fade_start.1),
                    Point::from_xy(mesh.fade_end.0, mesh.fade_end.1),
                    vec![
                        GradientStop::new(0.0, Color::from_rgba8(elem.color.r, elem.color.g, elem.color.b, 0)),
                        GradientStop::new(0.34, Color::from_rgba8(elem.color.r, elem.color.g, elem.color.b, mid_a)),
                        GradientStop::new(mesh.opaque_stop, Color::from_rgba8(elem.color.r, elem.color.g, elem.color.b, base_a)),
                        GradientStop::new(1.0, Color::from_rgba8(elem.color.r, elem.color.g, elem.color.b, base_a)),
                    ],
                    SpreadMode::Pad,
                    Transform::identity(),
                ) {
                    let paint = Paint {
                        shader: sh,
                        anti_alias: true,
                        ..Default::default()
                    };
                    pixmap.fill_path(&path, &paint, FillRule::Winding, tf, None);
                }
            }
            return;
        }

        if elem.arrow_style == ArrowStyle::CubicRibbon {
            let pts = resolve_cubic_ribbon_points(elem);
            let mesh = build_cubic_ribbon_arrow_mesh(pts[0], pts[1], pts[2], pts[3], w);
            if mesh.valid
                && let Some(path) = build_polyline_path(&mesh.outline, true)
            {
                if has_shadow {
                    let sh1 = make_paint(MarkupColor::rgba(10, 15, 28, 36), BlendMode::SourceOver);
                    let sh2 = make_paint(MarkupColor::rgba(10, 15, 28, 62), BlendMode::SourceOver);
                    pixmap.fill_path(&path, &sh1, FillRule::Winding, tf.post_translate(3.2 * eff_dpi, 4.4 * eff_dpi), None);
                    pixmap.fill_path(&path, &sh2, FillRule::Winding, tf.post_translate(1.8 * eff_dpi, 2.6 * eff_dpi), None);
                }
                if border_w > 0.05 {
                    let bp = make_paint(outline_col, BlendMode::SourceOver);
                    pixmap.stroke_path(&path, &bp, &round_stroke(border_w * 1.9), tf, None);
                }
                let paint = make_paint(elem.color, BlendMode::SourceOver);
                pixmap.fill_path(&path, &paint, FillRule::Winding, tf, None);
            }
            return;
        }

        if elem.arrow_style.is_tapered() {
            let mesh = build_tapered_arrow_mesh(p0, p1, w);
            if mesh.valid
                && let Some(path) = build_polyline_path(&mesh.vertices, true)
            {
                let paint = make_paint(elem.color, BlendMode::SourceOver);
                let stroke_w = w.clamp(1.6 * eff_dpi, 7.0 * eff_dpi);
                if elem.arrow_style == ArrowStyle::SolidTapered {
                    if has_shadow {
                        let sh = make_paint(MarkupColor::rgba(12, 18, 30, 66), BlendMode::SourceOver);
                        pixmap.fill_path(&path, &sh, FillRule::Winding, tf.post_translate(1.8 * eff_dpi, 2.8 * eff_dpi), None);
                    }
                    if border_w > 0.05 {
                        let bp = make_paint(outline_col, BlendMode::SourceOver);
                        pixmap.stroke_path(&path, &bp, &round_stroke(border_w * 2.0), tf, None);
                    }
                    pixmap.fill_path(&path, &paint, FillRule::Winding, tf, None);
                } else {
                    if has_shadow {
                        let sh = make_paint(MarkupColor::rgba(12, 18, 30, 72), BlendMode::SourceOver);
                        pixmap.stroke_path(&path, &sh, &round_stroke(stroke_w + border_w * 2.0), tf.post_translate(2.0 * eff_dpi, 3.0 * eff_dpi), None);
                    }
                    if border_w > 0.05 {
                        let bp = make_paint(outline_col, BlendMode::SourceOver);
                        pixmap.stroke_path(&path, &bp, &round_stroke(stroke_w + border_w * 2.0), tf, None);
                    }
                    pixmap.stroke_path(&path, &paint, &round_stroke(stroke_w), tf, None);
                }
            }
            return;
        }

        // 标准 / 细线 / 科技 / 双端 / 自定义 10 端帽箭头（支持弯曲、外描边、阴影与波浪线）
        let pts = build_line_or_curve_path(elem);
        let (s_cap, e_cap) = resolve_effective_line_caps(elem);
        if has_shadow {
            let sh_tf = tf.post_translate(2.0 * eff_dpi, 3.0 * eff_dpi);
            let sh_c = MarkupColor::rgba(12, 18, 30, 72);
            Self::render_polyline_with_caps(
                pixmap,
                &pts,
                s_cap,
                e_cap,
                w + border_w * 2.0,
                elem.line_style,
                sh_c,
                sh_tf,
            );
        }
        if border_w > 0.05 {
            Self::render_polyline_with_caps(
                pixmap,
                &pts,
                s_cap,
                e_cap,
                w + border_w * 2.0,
                LineStyle::Solid,
                outline_col,
                tf,
            );
        }
        Self::render_polyline_with_caps(pixmap, &pts, s_cap, e_cap, w, elem.line_style, elem.color, tf);
    }

    /// 自由画笔：采用均段长 `> 4.5px` Catmull-Rom 拟合（1:1 对齐 `main`），支持全线型（含 `Wavy` 与自适应虚线）。
    fn render_pen(pixmap: &mut Pixmap, elem: &MarkupElement, tf: Transform) {
        if elem.pen_points.is_empty() {
            return;
        }
        let w = elem.thickness * elem.dpi_scale.clamp(1.0, 4.0);
        let paint = make_paint(elem.color, BlendMode::SourceOver);
        if elem.pen_points.len() == 1 {
            let p = elem.pen_points[0];
            if let Some(dot) = build_ellipse_path(p.x as f32, p.y as f32, w * 0.5, w * 0.5) {
                pixmap.fill_path(&dot, &paint, FillRule::Winding, tf, None);
            }
            return;
        }
        let raw: Vec<(f32, f32)> = elem
            .pen_points
            .iter()
            .map(|p| (p.x as f32, p.y as f32))
            .collect();
        let pts = if needs_catmull_rom_smoothing(&elem.pen_points, elem.smooth_curve) {
            generate_catmull_rom_spline(&raw, 8)
        } else {
            raw
        };
        match elem.line_style {
            LineStyle::Solid => {
                if let Some(path) = build_polyline_path(&pts, false) {
                    pixmap.stroke_path(&path, &paint, &round_stroke(w), tf, None);
                }
            }
            LineStyle::Wavy => {
                let wavy = solve_phase_locked_wavy_polyline(&pts, false, w, 0.0, 0.0);
                if let Some(path) = build_polyline_path(&wavy, false) {
                    pixmap.stroke_path(&path, &paint, &round_stroke(w), tf, None);
                }
            }
            LineStyle::Dashed | LineStyle::Dotted | LineStyle::DashDot => {
                let dash = solve_open_adaptive_dash(&pts, w, elem.line_style, 0.0, 0.0, false, false);
                stroke_adaptive_dash(pixmap, &dash, &paint, w, tf);
            }
        }
    }

    /// 荧光笔/文字划词批注：完整消费 `text_spans` 与自由涂抹 `pen_points`，浅底 Multiply / 深底 Screen 自适应，下划线乘 `dpi_scale`。
    fn render_highlight_canvas(canvas: &mut ImageBuf, elem: &MarkupElement) {
        let w = canvas.width();
        let h = canvas.height();
        if w == 0 || h == 0 {
            return;
        }
        let dpi = elem.dpi_scale.clamp(1.0, 4.0);

        // 1. 直线下划线 / 波浪下划线
        if matches!(
            elem.text_markup_mode,
            TextMarkupMode::StraightUnderline | TextMarkupMode::WavyUnderline
        ) {
            let spans = if !elem.text_spans.is_empty() {
                elem.text_spans.clone()
            } else {
                vec![elem.bounding_box()]
            };
            if let Some(mut pm) = image_buf_to_pixmap(canvas) {
                let paint = make_paint(elem.color, BlendMode::SourceOver);
                let sw = (elem.thickness.max(1.8) * dpi).max(1.8 * dpi);
                let tf = rotation_transform(elem);
                for r in spans {
                    if elem.text_markup_mode == TextMarkupMode::StraightUnderline {
                        if let Some(p) = build_polyline_path(
                            &[(r.left as f32, r.bottom as f32), (r.right as f32, r.bottom as f32)],
                            false,
                        ) {
                            pm.stroke_path(&p, &paint, &round_stroke(sw), tf, None);
                        }
                    } else {
                        let wavy = eval_wavy_points(
                            (r.left as f32, r.bottom as f32),
                            (r.right as f32, r.bottom as f32),
                            2.5 * dpi,
                            10.0 * dpi,
                        );
                        if let Some(p) = build_polyline_path(&wavy, false) {
                            pm.stroke_path(&p, &paint, &round_stroke(sw), tf, None);
                        }
                    }
                }
                *canvas = pixmap_to_image_buf(&pm);
            }
            return;
        }

        // 2. 构建无重影统一 Alpha 掩码（支持 text_spans / 自由涂抹 pen_points / 矩形区域）
        let Some(mut mask_pm) = Pixmap::new(w, h) else {
            return;
        };
        let white_p = make_paint(MarkupColor::WHITE, BlendMode::SourceOver);
        let tf = rotation_transform(elem);

        let region_for_luma: RectI = if !elem.text_spans.is_empty() {
            for r in &elem.text_spans {
                if let Some(sk) =
                    Rect::from_ltrb(r.left as f32, r.top as f32, r.right as f32, r.bottom as f32)
                    && let Some(path) = build_rounded_rect_path(sk, 3.0 * dpi)
                {
                    mask_pm.fill_path(&path, &white_p, FillRule::Winding, Transform::identity(), None);
                }
            }
            elem.bounding_box()
        } else if !elem.pen_points.is_empty() && elem.text_markup_mode != TextMarkupMode::RectRegion
        {
            let band_w = (elem.thickness * dpi * 3.5).max(14.0 * dpi);
            if elem.pen_points.len() == 1 {
                let p = elem.pen_points[0];
                if let Some(dot) = build_ellipse_path(p.x as f32, p.y as f32, band_w * 0.5, band_w * 0.5)
                {
                    mask_pm.fill_path(&dot, &white_p, FillRule::Winding, Transform::identity(), None);
                }
            } else {
                let fpts: Vec<(f32, f32)> = elem
                    .pen_points
                    .iter()
                    .map(|p| (p.x as f32, p.y as f32))
                    .collect();
                if let Some(path) = build_polyline_path(&fpts, false) {
                    mask_pm.stroke_path(&path, &white_p, &round_stroke(band_w), Transform::identity(), None);
                }
            }
            elem.bounding_box()
        } else {
            let r = elem.bounding_box();
            if let Some(sk) =
                Rect::from_ltrb(r.left as f32, r.top as f32, r.right as f32, r.bottom as f32)
                && let Some(path) = build_rounded_rect_path(sk, 3.0 * dpi)
            {
                mask_pm.fill_path(&path, &white_p, FillRule::Winding, tf, None);
            }
            r
        };

        // 3. 亮度自适应 Multiply（浅底保持黑字浓黑）/ Screen（深底清透提亮绝不发黑）
        let bg_luma = sample_region_luminance(canvas, region_for_luma);
        let light_bg = bg_luma >= 0.36;
        let user_scale = if elem.color.a > 0 && elem.color.a < 180 {
            elem.color.a as f32 / 220.0
        } else {
            1.0
        }
        .clamp(0.25, 1.25);
        let strength = if light_bg { 0.43 } else { 0.34 } * user_scale;
        let (hr, hg, hb) = (elem.color.r as u32, elem.color.g as u32, elem.color.b as u32);

        let mut bgra = canvas.convert_to(PixelFormat::Bgra8Straight);
        let mdata = mask_pm.data();
        for y in 0..h {
            let drow = bgra.row_mut(y);
            let moff_row = (y as usize) * (w as usize) * 4;
            for x in 0..(w as usize) {
                let cov = mdata[moff_row + x * 4 + 3];
                if cov == 0 {
                    continue;
                }
                let a256 = (cov as f32 * strength).round().clamp(0.0, 255.0) as u32;
                if a256 == 0 {
                    continue;
                }
                let inv = 255 - a256;
                let o = x * 4;
                let (b, g, r) = (drow[o] as u32, drow[o + 1] as u32, drow[o + 2] as u32);
                if light_bg {
                    let mb = (b * hb + 127) / 255;
                    let mg = (g * hg + 127) / 255;
                    let mr = (r * hr + 127) / 255;
                    drow[o] = ((b * inv + mb * a256 + 127) / 255) as u8;
                    drow[o + 1] = ((g * inv + mg * a256 + 127) / 255) as u8;
                    drow[o + 2] = ((r * inv + mr * a256 + 127) / 255) as u8;
                } else {
                    let sb = 255 - ((255 - b) * (255 - hb) + 127) / 255;
                    let sg = 255 - ((255 - g) * (255 - hg) + 127) / 255;
                    let sr = 255 - ((255 - r) * (255 - hr) + 127) / 255;
                    drow[o] = ((b * inv + sb * a256 + 127) / 255) as u8;
                    drow[o + 1] = ((g * inv + sg * a256 + 127) / 255) as u8;
                    drow[o + 2] = ((r * inv + sr * a256 + 127) / 255) as u8;
                }
            }
        }
        *canvas = if canvas.format() == PixelFormat::Bgra8Straight {
            bgra
        } else {
            bgra.convert_to(canvas.format())
        };
    }

    /// 序号徽章：支持 0.20x..3.00x 无最小锁死、多字符胶囊自动拉宽、空心引出外缘起笔绝不穿心、DirectWrite 真字体（完美支持中文序号）。
    fn render_number_canvas(canvas: &mut ImageBuf, elem: &MarkupElement) {
        let cx = elem.start_pt.x as f32;
        let cy = elem.start_pt.y as f32;
        let eff_scale = elem.effective_number_scale();
        let radius = (15.0 * eff_scale).max(1.0);
        let label = if elem.hide_number_label {
            String::new()
        } else {
            elem.number_format.format_value(elem.number_value)
        };
        let char_len = label.chars().count();
        let prefer_cjk = elem.number_format == NumberFormat::Chinese;
        let font_sz = if prefer_cjk {
            if char_len >= 3 {
                12.0
            } else if char_len == 2 {
                13.2
            } else {
                15.0
            }
        } else if char_len >= 4 {
            12.0
        } else if char_len == 3 {
            12.5
        } else if char_len == 2 {
            13.8
        } else {
            16.0
        } * eff_scale;

        let font_family = if prefer_cjk {
            "Microsoft YaHei UI"
        } else {
            "Segoe UI"
        };
        let measure_style = TextRasterStyle {
            font_family: font_family.to_string(),
            font_size: font_sz.max(6.0),
            bold: true,
            align: TextAlign::Center,
            ..Default::default()
        };
        let text_w = if label.is_empty() {
            0.0
        } else {
            measure_text_layout(&label, &measure_style).width
        };

        let box_h = radius * 2.0;
        let box_w = if label.is_empty() {
            box_h
        } else if elem.number_shape == NumberBadgeShape::RoundedSquare {
            box_h.max((text_w + 14.0 * eff_scale).ceil())
        } else if char_len >= 4 || text_w > box_h - 6.0 * eff_scale {
            box_h.max((text_w + 12.0 * eff_scale).ceil())
        } else {
            box_h
        };
        let half_w = box_w * 0.5;
        let half_h = box_h * 0.5;

        let mut out = canvas.convert_to(PixelFormat::Bgra8Straight);
        if let Some(mut pm) = image_buf_to_pixmap(&out) {
            // 1. 引出箭头从徽章真实外缘起笔（彻底根治空心徽章引出线穿圆心！）
            if elem.has_leader_arrow && elem.end_pt != elem.start_pt {
                let dx = elem.end_pt.x as f32 - cx;
                let dy = elem.end_pt.y as f32 - cy;
                let dist = dx.hypot(dy);
                let ux = dx / dist.max(1e-4);
                let uy = dy / dist.max(1e-4);
                let corner_r = if elem.number_shape == NumberBadgeShape::RoundedSquare {
                    (6.5 * eff_scale).min(box_h * 0.45)
                } else {
                    half_h
                };
                let edge_dist = crate::geometry::compute_loupe_boundary_distance(
                    ux,
                    uy,
                    half_w,
                    half_h,
                    corner_r,
                    true,
                );
                if dist > edge_dist + 2.0 {
                    let arrow_thick = (2.2 * eff_scale).max(2.0);
                    let start_edge = (cx + ux * edge_dist, cy + uy * edge_dist);
                    let end_p = (elem.end_pt.x as f32, elem.end_pt.y as f32);
                    Self::render_polyline_with_caps(
                        &mut pm,
                        &[start_edge, end_p],
                        LineCapStyle::None,
                        LineCapStyle::SolidTriangle,
                        arrow_thick,
                        elem.line_style,
                        elem.color,
                        Transform::identity(),
                    );
                }
            }

            // 2. 徽章本体（实心带柔和投影与精致内环；空心 100% 透明中空；hide_label 纯色圆点无影无环）
            let corner_r = if elem.number_shape == NumberBadgeShape::RoundedSquare {
                (6.5 * eff_scale).min(box_h * 0.45)
            } else {
                half_h
            };
            let badge_path = Rect::from_ltrb(cx - half_w, cy - half_h, cx + half_w, cy + half_h)
                .and_then(|r| build_rounded_rect_path(r, corner_r));
            let draw_chrome = !elem.hide_number_label;
            let lum = (0.299 * elem.color.r as f32
                + 0.587 * elem.color.g as f32
                + 0.114 * elem.color.b as f32)
                / 255.0;

            if let Some(path) = badge_path {
                if elem.fill {
                    if draw_chrome {
                        let sh_p = make_paint(MarkupColor::rgba(0, 0, 0, 95), BlendMode::SourceOver);
                        pm.fill_path(
                            &path,
                            &sh_p,
                            FillRule::Winding,
                            Transform::from_translate(1.5 * eff_scale, 2.5 * eff_scale),
                            None,
                        );
                    }
                    let fill_p = make_paint(elem.color, BlendMode::SourceOver);
                    pm.fill_path(&path, &fill_p, FillRule::Winding, Transform::identity(), None);
                    if draw_chrome {
                        let ring_c = if lum > 0.72 {
                            MarkupColor::rgba(15, 23, 42, 75)
                        } else {
                            MarkupColor::rgba(255, 255, 255, 220)
                        };
                        let inset = 1.0 * eff_scale;
                        if let Some(ir) = Rect::from_ltrb(
                            cx - half_w + inset,
                            cy - half_h + inset,
                            cx + half_w - inset,
                            cy + half_h - inset,
                        ) && let Some(ip) = build_rounded_rect_path(ir, (corner_r - inset).max(0.5))
                        {
                            pm.stroke_path(
                                &ip,
                                &make_paint(ring_c, BlendMode::SourceOver),
                                &round_stroke((1.2 * eff_scale).max(0.8)),
                                Transform::identity(),
                                None,
                            );
                        }
                    }
                } else {
                    let hollow_w = if elem.hide_number_label {
                        (2.2 * eff_scale).max(1.0)
                    } else {
                        2.2 * eff_scale
                    };
                    let paint = make_paint(elem.color, BlendMode::SourceOver);
                    pm.stroke_path(&path, &paint, &round_stroke(hollow_w), Transform::identity(), None);
                }
            }
            out = pixmap_to_image_buf(&pm);
        }

        // 3. DirectWrite 真字体居中绘制序号文字
        if !label.is_empty() {
            let label_color = if elem.fill {
                let lum = (0.2126 * elem.color.r as f32
                    + 0.7152 * elem.color.g as f32
                    + 0.0722 * elem.color.b as f32)
                    / 255.0;
                if lum > 0.62 {
                    MarkupColor::BLACK
                } else {
                    MarkupColor::WHITE
                }
            } else {
                elem.color
            };
            let style = TextRasterStyle {
                font_family: font_family.to_string(),
                font_size: font_sz.max(6.0),
                bold: true,
                align: TextAlign::Center,
                color: label_color,
                ..Default::default()
            };
            draw_centered_text_onto_canvas(&mut out, cx, cy, box_w, box_h, &label, &style, 0.0);
        }

        *canvas = if canvas.format() == PixelFormat::Bgra8Straight {
            out
        } else {
            out.convert_to(canvas.format())
        };
    }

    /// 普通文字与曲线文字：全部使用 DirectWrite 真字体光栅化（中文/CJK/标点/粗斜体/下划线/自动换行/多行对齐/描边/双层柔影）。
    fn render_text_canvas(canvas: &mut ImageBuf, elem: &MarkupElement, bg_luma: f32) {
        if elem.is_curved_text || elem.tool == MarkupTool::CurvedText {
            Self::render_curved_text_canvas(canvas, elem, bg_luma);
            return;
        }
        let eff_dpi = elem.dpi_scale.clamp(1.0, 4.0);
        let font_sz = (elem.font_size * eff_dpi).max(8.0);
        let outline_color = if elem.text_outline_color.is_auto() {
            compute_adaptive_text_outline_color(elem.color, bg_luma)
        } else {
            elem.text_outline_color
        };
        let style = TextRasterStyle {
            font_family: elem.font_family.clone(),
            font_size: font_sz,
            bold: elem.font_bold,
            italic: elem.font_italic,
            underline: elem.font_underline,
            align: elem.text_align,
            color: elem.color,
            max_width: if elem.text_max_width > 10.0 {
                elem.text_max_width * eff_dpi
            } else {
                0.0
            },
            outline: elem.text_outline,
            outline_color,
            outline_thickness: elem.outline_thickness.clamp(0.5, 8.0) * eff_dpi,
            shadow: elem.text_shadow && !(elem.text_box_fill || elem.text_box_border),
        };

        let measured = measure_text_layout(&elem.text, &style);
        let bbox = elem.bounding_box();
        let box_w = (bbox.width() as f32).max(measured.width).max(24.0);
        let box_h = (bbox.height() as f32).max(measured.height).max(font_sz * 1.3);
        let pad = 6.0 * eff_dpi;
        let has_box = elem.text_box_fill || elem.text_box_border;

        let mut out = canvas.convert_to(PixelFormat::Bgra8Straight);
        if has_box
            && let Some(mut pm) = image_buf_to_pixmap(&out)
            && let Some(rc) = Rect::from_ltrb(
                bbox.left as f32 - pad,
                bbox.top as f32 - pad,
                bbox.left as f32 + box_w + pad,
                bbox.top as f32 + box_h + pad,
            )
        {
            let tf = if elem.rotation_deg.abs() >= 0.05 {
                Transform::from_rotate_at(
                    elem.rotation_deg,
                    bbox.left as f32 + box_w * 0.5,
                    bbox.top as f32 + box_h * 0.5,
                )
            } else {
                Transform::identity()
            };
            let cr = elem.text_box_corner_radius * eff_dpi;
            // 1. 盒体双层柔影（1:1 对齐 main:MarkupEngineEffects.cpp:369-378）
            if elem.text_shadow
                && let Some(bp) = build_rounded_rect_path(rc, cr)
            {
                pm.fill_path(
                    &bp,
                    &make_paint(MarkupColor::rgba(15, 23, 42, 42), BlendMode::SourceOver),
                    FillRule::Winding,
                    tf.post_translate(1.5 * eff_dpi, 2.8 * eff_dpi),
                    None,
                );
                pm.fill_path(
                    &bp,
                    &make_paint(MarkupColor::rgba(15, 23, 42, 58), BlendMode::SourceOver),
                    FillRule::Winding,
                    tf.post_translate(0.8 * eff_dpi, 1.6 * eff_dpi),
                    None,
                );
            }
            if elem.text_box_fill
                && let Some(bp) = build_rounded_rect_path(rc, cr)
            {
                pm.fill_path(
                    &bp,
                    &make_paint(elem.text_box_fill_color, BlendMode::SourceOver),
                    FillRule::Winding,
                    tf,
                    None,
                );
            }
            if elem.text_box_border {
                let bp = make_paint(elem.text_box_border_color, BlendMode::SourceOver);
                let bw = elem.text_box_border_width.max(1.0) * eff_dpi;
                Self::stroke_rect_styled(&mut pm, rc, cr, bw, elem.text_box_border_style, &bp, tf);
            }
            out = pixmap_to_image_buf(&pm);
        }

        if !elem.text.is_empty() {
            let rot_center = Some((bbox.left as f32 + box_w * 0.5, bbox.top as f32 + box_h * 0.5));
            draw_text_onto_canvas(
                &mut out,
                bbox.left as f32,
                bbox.top as f32,
                box_w,
                box_h,
                &elem.text,
                &style,
                elem.rotation_deg,
                rot_center,
            );
        }

        *canvas = if canvas.format() == PixelFormat::Bgra8Straight {
            out
        } else {
            out.convert_to(canvas.format())
        };
    }

    /// 曲线文字：1:1 对齐 `main:MarkupCurvedText.h` 弧长 LUT + 防倒立 + 曲率补偿 + DirectWrite 真字形逐字旋转渲染。
    fn render_curved_text_canvas(canvas: &mut ImageBuf, elem: &MarkupElement, bg_luma: f32) {
        let cp = resolve_curved_text_control_points(elem);
        let lut = build_curved_path_lut(cp, 128);
        if lut.is_empty() {
            return;
        }
        let eff_dpi = elem.dpi_scale.clamp(1.0, 4.0);
        let path_w = elem.text_box_border_width.clamp(1.5, 8.0) * eff_dpi;

        let mut out = canvas.convert_to(PixelFormat::Bgra8Straight);
        // 1. 曲线路径底线与端点圆点
        if elem.curved_text_show_path
            && let Some(mut pm) = image_buf_to_pixmap(&out)
        {
            let paint = make_paint(elem.text_box_border_color, BlendMode::SourceOver);
            let dot_r = (path_w * 1.45).max(3.8 * eff_dpi);
            let trim = if elem.curved_text_show_end_dots {
                let cm = compute_cap_trim_metrics(LineCapStyle::SolidCircle, path_w, 0.0);
                (dot_r * 1.05).max(cm.dashed_visual_edge)
            } else {
                0.0
            };
            match elem.curved_text_path_style {
                LineStyle::Solid => {
                    let trimmed = trim_polyline_ends(&lut.points, trim, trim);
                    if let Some(p) = build_polyline_path(&trimmed, false) {
                        pm.stroke_path(&p, &paint, &round_stroke(path_w), Transform::identity(), None);
                    }
                }
                LineStyle::Wavy => {
                    let trimmed = trim_polyline_ends(&lut.points, trim, trim);
                    let wavy = solve_phase_locked_wavy_polyline(&trimmed, false, path_w, 0.0, 0.0);
                    if let Some(p) = build_polyline_path(&wavy, false) {
                        pm.stroke_path(&p, &paint, &round_stroke(path_w), Transform::identity(), None);
                    }
                }
                LineStyle::Dashed | LineStyle::Dotted | LineStyle::DashDot => {
                    let dash = solve_open_adaptive_dash(
                        &lut.points,
                        path_w,
                        elem.curved_text_path_style,
                        trim,
                        trim,
                        elem.curved_text_show_end_dots,
                        elem.curved_text_show_end_dots,
                    );
                    stroke_adaptive_dash(&mut pm, &dash, &paint, path_w, Transform::identity());
                }
            }
            if elem.curved_text_show_end_dots {
                for &ep in &[cp[0], cp[3]] {
                    if let Some(dot) = build_ellipse_path(ep.0, ep.1, dot_r, dot_r) {
                        pm.fill_path(&dot, &paint, FillRule::Winding, Transform::identity(), None);
                    }
                }
            }
            out = pixmap_to_image_buf(&pm);
        }

        // 2. 逐字沿曲线等距弧长排布 + DirectWrite 真字体旋转渲染
        let chars: Vec<char> = elem.text.chars().filter(|&c| c != '\r' && c != '\n').collect();
        if chars.is_empty() {
            *canvas = out;
            return;
        }
        let font_sz = (elem.font_size * eff_dpi).max(10.0);
        let outline_color = if elem.text_outline_color.is_auto() {
            compute_adaptive_text_outline_color(elem.color, bg_luma)
        } else {
            elem.text_outline_color
        };
        let outline_pad = if elem.text_outline {
            elem.outline_thickness.clamp(0.5, 8.0) * eff_dpi
        } else {
            0.0
        };
        let style = TextRasterStyle {
            font_family: elem.font_family.clone(),
            font_size: font_sz,
            bold: elem.font_bold,
            italic: elem.font_italic,
            underline: false,
            align: TextAlign::Center,
            color: elem.color,
            max_width: 0.0,
            outline: elem.text_outline,
            outline_color,
            outline_thickness: outline_pad,
            shadow: elem.text_shadow,
        };

        let advances = measure_char_advances(&chars, &style);
        let placements = layout_curved_glyphs(
            &lut,
            &advances,
            elem.text_align,
            font_sz,
            elem.curved_text_show_path,
            path_w,
            outline_pad,
        );
        for (ch, pl) in chars.into_iter().zip(placements) {
            let mut s_buf = [0u8; 4];
            let s = ch.encode_utf8(&mut s_buf);
            let cell_w = (pl.advance * 1.4).max(font_sz * 1.2);
            let cell_h = font_sz * 1.45;
            draw_centered_text_onto_canvas(
                &mut out,
                pl.cx,
                pl.cy,
                cell_w,
                cell_h,
                s,
                &style,
                pl.angle_deg,
            );
        }

        *canvas = if canvas.format() == PixelFormat::Bgra8Straight {
            out
        } else {
            out.convert_to(canvas.format())
        };
    }
}

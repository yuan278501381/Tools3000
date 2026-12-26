//! 基于 `tiny-skia` + `t3k-graphics::image_buf` 的纯 Rust 抗锯齿矢量标注光栅化引擎（100% 零 OpenCV）。
//!
//! 职责：
//! 1. 完整替代 C++ `MarkupEngineShapes/Arrows/Effects` 的 OpenCV 矢量与滤镜绘图；
//! 2. 实现矩形/圆角矩形/椭圆/直线/虚线/箭头/曲线箭头/自由画笔/荧光笔/序号徽章/聚光灯/
//!    马赛克/高斯模糊/文字/曲面文字/放大镜/智能消除/原位改字的高精度抗锯齿光栅化；
//! 3. 精确处理 `ImageBuf (Bgra8Straight)` 与 `tiny_skia::Pixmap (RGBA Premultiplied)` 的无损互转，
//!    为 `#464` 黑/白双底真透明 Alpha 反解提供逐像素确定性渲染保障。

use std::f32::consts::PI;

use t3k_graphics::{
    ImageBuf, PixelFormat, RectI, gaussian_blur_separable, premultiply_bgra_pixel,
    unpremultiply_bgra_pixel,
};
use tiny_skia::{
    BlendMode, Color, FillRule, LineCap, LineJoin, Paint, Path, PathBuilder, Pixmap, Rect, Stroke,
    StrokeDash, Transform,
};

use crate::inpaint::apply_inpaint_element_to_canvas;
use crate::text_replace::{TextReplaceEngine, TextReplaceRenderSpec};
use crate::types::{
    ArrowStyle, LineCapStyle, LineStyle, MagnifierCalloutStyle, MarkupColor, MarkupElement,
    MarkupTool, NumberBadgeShape, PointI, TextMarkupMode,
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
            // tiny-skia Pixmap 存储顺序为 [R, G, B, A] 预乘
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
            // 预乘 RGBA -> 预乘 BGRA -> 解预乘直通 BGRA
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

fn make_stroke(width: f32, line_style: LineStyle) -> Stroke {
    let w = width.max(1.0);
    let dash = match line_style {
        LineStyle::Solid | LineStyle::Wavy => None,
        LineStyle::Dashed => StrokeDash::new(vec![w * 3.2, w * 2.0], 0.0),
        LineStyle::Dotted => StrokeDash::new(vec![w * 0.9, w * 1.8], 0.0),
        LineStyle::DashDot => StrokeDash::new(vec![w * 3.0, w * 1.5, w * 0.9, w * 1.5], 0.0),
    };
    Stroke {
        width: w,
        miter_limit: 4.0,
        line_cap: LineCap::Round,
        line_join: LineJoin::Round,
        dash,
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

fn build_wavy_path(p0: (f32, f32), p1: (f32, f32), amplitude: f32, wavelength: f32) -> Option<Path> {
    let dx = p1.0 - p0.0;
    let dy = p1.1 - p0.1;
    let len = (dx * dx + dy * dy).sqrt();
    if len < 1.0 {
        return None;
    }
    let ux = dx / len;
    let uy = dy / len;
    let nx = -uy;
    let ny = ux;
    let steps = ((len / 2.0).ceil() as usize).clamp(8, 512);
    let mut pb = PathBuilder::new();
    for i in 0..=steps {
        let t = i as f32 / steps as f32;
        let dist = t * len;
        let wave = (dist * 2.0 * PI / wavelength.max(4.0)).sin() * amplitude;
        let x = p0.0 + ux * dist + nx * wave;
        let y = p0.1 + uy * dist + ny * wave;
        if i == 0 {
            pb.move_to(x, y);
        } else {
            pb.line_to(x, y);
        }
    }
    pb.finish()
}

fn draw_line_cap(
    pixmap: &mut Pixmap,
    tip: (f32, f32),
    dir: (f32, f32),
    cap: LineCapStyle,
    thickness: f32,
    color: MarkupColor,
) {
    if cap == LineCapStyle::None {
        return;
    }
    let len = (dir.0 * dir.0 + dir.1 * dir.1).sqrt();
    if len < 1e-4 {
        return;
    }
    let ux = dir.0 / len;
    let uy = dir.1 / len;
    let nx = -uy;
    let ny = ux;
    let head_len = (thickness * 3.6).clamp(10.0, 36.0);
    let head_w = head_len * 0.58;
    let paint = make_paint(color, BlendMode::SourceOver);
    let stroke = make_stroke(thickness.max(1.5), LineStyle::Solid);

    match cap {
        LineCapStyle::None => {}
        LineCapStyle::OpenArrow => {
            let mut pb = PathBuilder::new();
            pb.move_to(
                tip.0 - ux * head_len + nx * head_w,
                tip.1 - uy * head_len + ny * head_w,
            );
            pb.line_to(tip.0, tip.1);
            pb.line_to(
                tip.0 - ux * head_len - nx * head_w,
                tip.1 - uy * head_len - ny * head_w,
            );
            if let Some(p) = pb.finish() {
                pixmap.stroke_path(&p, &paint, &stroke, Transform::identity(), None);
            }
        }
        LineCapStyle::SolidTriangle | LineCapStyle::HollowTriangle => {
            let mut pb = PathBuilder::new();
            pb.move_to(tip.0, tip.1);
            pb.line_to(
                tip.0 - ux * head_len + nx * head_w,
                tip.1 - uy * head_len + ny * head_w,
            );
            pb.line_to(
                tip.0 - ux * head_len - nx * head_w,
                tip.1 - uy * head_len - ny * head_w,
            );
            pb.close();
            if let Some(p) = pb.finish() {
                if cap == LineCapStyle::SolidTriangle {
                    pixmap.fill_path(&p, &paint, FillRule::Winding, Transform::identity(), None);
                } else {
                    pixmap.stroke_path(&p, &paint, &stroke, Transform::identity(), None);
                }
            }
        }
        LineCapStyle::StealthArrow => {
            let mut pb = PathBuilder::new();
            pb.move_to(tip.0, tip.1);
            pb.line_to(
                tip.0 - ux * head_len + nx * head_w,
                tip.1 - uy * head_len + ny * head_w,
            );
            pb.line_to(tip.0 - ux * (head_len * 0.72), tip.1 - uy * (head_len * 0.72));
            pb.line_to(
                tip.0 - ux * head_len - nx * head_w,
                tip.1 - uy * head_len - ny * head_w,
            );
            pb.close();
            if let Some(p) = pb.finish() {
                pixmap.fill_path(&p, &paint, FillRule::Winding, Transform::identity(), None);
            }
        }
        LineCapStyle::SolidCircle | LineCapStyle::HollowCircle => {
            let r = (thickness * 1.4).clamp(4.0, 14.0);
            if let Some(p) = build_ellipse_path(tip.0, tip.1, r, r) {
                if cap == LineCapStyle::SolidCircle {
                    pixmap.fill_path(&p, &paint, FillRule::Winding, Transform::identity(), None);
                } else {
                    pixmap.stroke_path(&p, &paint, &stroke, Transform::identity(), None);
                }
            }
        }
        LineCapStyle::SolidDiamond | LineCapStyle::HollowDiamond => {
            let r = (thickness * 1.8).clamp(5.0, 18.0);
            let mut pb = PathBuilder::new();
            pb.move_to(tip.0 + ux * r * 0.5, tip.1 + uy * r * 0.5);
            pb.line_to(tip.0 - ux * r * 0.5 + nx * r * 0.7, tip.1 - uy * r * 0.5 + ny * r * 0.7);
            pb.line_to(tip.0 - ux * r * 1.5, tip.1 - uy * r * 1.5);
            pb.line_to(tip.0 - ux * r * 0.5 - nx * r * 0.7, tip.1 - uy * r * 0.5 - ny * r * 0.7);
            pb.close();
            if let Some(p) = pb.finish() {
                if cap == LineCapStyle::SolidDiamond {
                    pixmap.fill_path(&p, &paint, FillRule::Winding, Transform::identity(), None);
                } else {
                    pixmap.stroke_path(&p, &paint, &stroke, Transform::identity(), None);
                }
            }
        }
        LineCapStyle::BarStop => {
            let half = (thickness * 2.0).clamp(5.0, 18.0);
            let mut pb = PathBuilder::new();
            pb.move_to(tip.0 + nx * half, tip.1 + ny * half);
            pb.line_to(tip.0 - nx * half, tip.1 - ny * half);
            if let Some(p) = pb.finish() {
                pixmap.stroke_path(&p, &paint, &stroke, Transform::identity(), None);
            }
        }
    }
}

/// 计算绕图元中心顺时针旋转的 `tiny_skia::Transform`。
fn rotation_transform(elem: &MarkupElement) -> Transform {
    if elem.rotation_deg.abs() < 0.05 {
        return Transform::identity();
    }
    let bbox = elem.bounding_box();
    let cx = (bbox.left + bbox.right) as f32 * 0.5;
    let cy = (bbox.top + bbox.bottom) as f32 * 0.5;
    Transform::from_rotate_at(elem.rotation_deg, cx, cy)
}

/// 纯 Rust 块马赛克滤镜（结合 `ImageBuf` 区域块均值，支持矩形或自由笔刷路径）。
pub fn apply_mosaic_effect(canvas: &mut ImageBuf, elem: &MarkupElement) {
    let w = canvas.width() as i32;
    let h = canvas.height() as i32;
    if w <= 0 || h <= 0 {
        return;
    }
    let block = elem.mosaic_block_size.clamp(2, 64);
    let mut bgra = canvas.convert_to(PixelFormat::Bgra8Straight);

    let mask = build_effect_region_mask(w as u32, h as u32, elem);
    let bbox = elem.bounding_box();
    let x0 = bbox.left.clamp(0, w - 1);
    let y0 = bbox.top.clamp(0, h - 1);
    let x1 = bbox.right.clamp(x0 + 1, w);
    let y1 = bbox.bottom.clamp(y0 + 1, h);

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

/// 纯 Rust 区域高斯模糊滤镜（基于 `t3k_graphics::gaussian_blur_separable`，零 OpenCV）。
pub fn apply_blur_effect(canvas: &mut ImageBuf, elem: &MarkupElement) {
    let w = canvas.width() as i32;
    let h = canvas.height() as i32;
    if w <= 0 || h <= 0 {
        return;
    }
    let sigma = elem.blur_radius.clamp(1.0, 48.0) * 0.55;
    let pad = (sigma * 3.0).ceil() as i32 + 2;
    let bbox = elem.bounding_box();
    let rx0 = (bbox.left - pad).clamp(0, w - 1);
    let ry0 = (bbox.top - pad).clamp(0, h - 1);
    let rx1 = (bbox.right + pad).clamp(rx0 + 1, w);
    let ry1 = (bbox.bottom + pad).clamp(ry0 + 1, h);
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
    let mask = build_effect_region_mask(w as u32, h as u32, elem);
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

fn build_effect_region_mask(w: u32, h: u32, elem: &MarkupElement) -> ImageBuf {
    let mut mask = ImageBuf::new_zeroed(w, h, PixelFormat::Gray8).expect("valid canvas");
    if elem.effect_freehand_mode && !elem.pen_points.is_empty() {
        let r = (elem.effect_brush_width.max(4) / 2).max(2);
        let r2 = r * r;
        for pt in &elem.pen_points {
            let y0 = (pt.y - r).clamp(0, h as i32 - 1);
            let y1 = (pt.y + r).clamp(0, h as i32 - 1);
            let x0 = (pt.x - r).clamp(0, w as i32 - 1);
            let x1 = (pt.x + r).clamp(0, w as i32 - 1);
            for y in y0..=y1 {
                let row = mask.row_mut(y as u32);
                let dy = y - pt.y;
                for x in x0..=x1 {
                    let dx = x - pt.x;
                    if dx * dx + dy * dy <= r2 {
                        row[x as usize] = 255;
                    }
                }
            }
        }
    } else {
        let bbox = elem.bounding_box();
        let x0 = bbox.left.clamp(0, w as i32 - 1);
        let y0 = bbox.top.clamp(0, h as i32 - 1);
        let x1 = bbox.right.clamp(x0 + 1, w as i32);
        let y1 = bbox.bottom.clamp(y0 + 1, h as i32);
        for y in y0..y1 {
            let row = mask.row_mut(y as u32);
            for x in x0..x1 {
                row[x as usize] = 255;
            }
        }
    }
    mask
}

// ── 离线 5x7 矢量字符栅格（零系统字体依赖，确保离线测试与高对比文字/序号/水印 100% 确定性绘制） ──

pub(crate) fn glyph_5x7_rows(ch: char) -> [u8; 7] {
    match ch.to_ascii_uppercase() {
        '0' => [0x0E, 0x11, 0x13, 0x15, 0x19, 0x11, 0x0E],
        '1' => [0x04, 0x0C, 0x04, 0x04, 0x04, 0x04, 0x0E],
        '2' => [0x0E, 0x11, 0x01, 0x06, 0x08, 0x10, 0x1F],
        '3' => [0x1F, 0x02, 0x04, 0x06, 0x01, 0x11, 0x0E],
        '4' => [0x02, 0x06, 0x0A, 0x12, 0x1F, 0x02, 0x02],
        '5' => [0x1F, 0x10, 0x1E, 0x01, 0x01, 0x11, 0x0E],
        '6' => [0x06, 0x08, 0x10, 0x1E, 0x11, 0x11, 0x0E],
        '7' => [0x1F, 0x01, 0x02, 0x04, 0x08, 0x08, 0x08],
        '8' => [0x0E, 0x11, 0x11, 0x0E, 0x11, 0x11, 0x0E],
        '9' => [0x0E, 0x11, 0x11, 0x0F, 0x01, 0x02, 0x0C],
        'A' => [0x0E, 0x11, 0x11, 0x1F, 0x11, 0x11, 0x11],
        'B' => [0x1E, 0x11, 0x11, 0x1E, 0x11, 0x11, 0x1E],
        'C' => [0x0E, 0x11, 0x10, 0x10, 0x10, 0x11, 0x0E],
        'D' => [0x1C, 0x12, 0x11, 0x11, 0x11, 0x12, 0x1C],
        'E' => [0x1F, 0x10, 0x10, 0x1E, 0x10, 0x10, 0x1F],
        'F' => [0x1F, 0x10, 0x10, 0x1E, 0x10, 0x10, 0x10],
        'G' => [0x0E, 0x11, 0x10, 0x17, 0x11, 0x11, 0x0F],
        'H' => [0x11, 0x11, 0x11, 0x1F, 0x11, 0x11, 0x11],
        'I' => [0x0E, 0x04, 0x04, 0x04, 0x04, 0x04, 0x0E],
        'J' => [0x07, 0x02, 0x02, 0x02, 0x02, 0x12, 0x0C],
        'K' => [0x11, 0x12, 0x14, 0x18, 0x14, 0x12, 0x11],
        'L' => [0x10, 0x10, 0x10, 0x10, 0x10, 0x10, 0x1F],
        'M' => [0x11, 0x1B, 0x15, 0x15, 0x11, 0x11, 0x11],
        'N' => [0x11, 0x19, 0x15, 0x13, 0x11, 0x11, 0x11],
        'O' => [0x0E, 0x11, 0x11, 0x11, 0x11, 0x11, 0x0E],
        'P' => [0x1E, 0x11, 0x11, 0x1E, 0x10, 0x10, 0x10],
        'Q' => [0x0E, 0x11, 0x11, 0x11, 0x15, 0x12, 0x0D],
        'R' => [0x1E, 0x11, 0x11, 0x1E, 0x14, 0x12, 0x11],
        'S' => [0x0F, 0x10, 0x10, 0x0E, 0x01, 0x01, 0x1E],
        'T' => [0x1F, 0x04, 0x04, 0x04, 0x04, 0x04, 0x04],
        'U' => [0x11, 0x11, 0x11, 0x11, 0x11, 0x11, 0x0E],
        'V' => [0x11, 0x11, 0x11, 0x11, 0x11, 0x0A, 0x04],
        'W' => [0x11, 0x11, 0x11, 0x15, 0x15, 0x1B, 0x11],
        'X' => [0x11, 0x11, 0x0A, 0x04, 0x0A, 0x11, 0x11],
        'Y' => [0x11, 0x11, 0x0A, 0x04, 0x04, 0x04, 0x04],
        'Z' => [0x1F, 0x01, 0x02, 0x04, 0x08, 0x10, 0x1F],
        '-' => [0x00, 0x00, 0x00, 0x1F, 0x00, 0x00, 0x00],
        ':' => [0x00, 0x04, 0x04, 0x00, 0x04, 0x04, 0x00],
        '.' => [0x00, 0x00, 0x00, 0x00, 0x00, 0x0C, 0x0C],
        '/' => [0x01, 0x02, 0x02, 0x04, 0x08, 0x08, 0x10],
        ' ' => [0x00; 7],
        // 非 ASCII（例如 CJK 字符）渲染紧凑规范方格字块，确保离线矢量排版占位精确可读
        _ => [0x1F, 0x15, 0x1F, 0x11, 0x1F, 0x15, 0x1F],
    }
}

/// 将单行文本以抗锯齿矢量小方块绘制到 `tiny_skia::Pixmap` 上（支持旋转与缩放变换）。
pub(crate) fn draw_vector_text_line(
    pixmap: &mut Pixmap,
    text: &str,
    origin_x: f32,
    origin_y: f32,
    font_size: f32,
    color: MarkupColor,
    transform: Transform,
) {
    if text.is_empty() || color.a == 0 {
        return;
    }
    let cell = (font_size / 7.5).clamp(1.2, 24.0);
    let advance = cell * 6.0;
    let paint = make_paint(color, BlendMode::SourceOver);
    let mut pb = PathBuilder::new();
    let mut cur_x = origin_x;

    for ch in text.chars() {
        let rows = glyph_5x7_rows(ch);
        for (ry, &bits) in rows.iter().enumerate() {
            for rx in 0..5 {
                if (bits & (1 << (4 - rx))) != 0
                    && let Some(r) = Rect::from_xywh(
                        cur_x + rx as f32 * cell,
                        origin_y + ry as f32 * cell,
                        cell * 0.96,
                        cell * 0.96,
                    )
                {
                    pb.push_rect(r);
                }
            }
        }
        cur_x += advance;
    }

    if let Some(path) = pb.finish() {
        pixmap.fill_path(&path, &paint, FillRule::Winding, transform, None);
    }
}

/// 采样 `ImageBuf` 指定区域平均感知亮度 `[0.0, 1.0]`，用于文字自适应描边色。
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
    /// 将所有标注图元按顺序渲染至底图副本并返回合成结果（直通 `Bgra8Straight`）。
    pub fn composite(base: &ImageBuf, elements: &[MarkupElement]) -> Option<ImageBuf> {
        let mut canvas = base.convert_to(PixelFormat::Bgra8Straight);
        if elements.is_empty() {
            return Some(canvas);
        }
        for elem in elements {
            Self::render_element(&mut canvas, elem);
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
                Self::render_magnifier(canvas, elem);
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
            MarkupTool::Highlight => {
                Self::render_highlight(&mut pixmap, elem, tf);
            }
            MarkupTool::Number => {
                Self::render_number(&mut pixmap, elem, tf);
            }
            MarkupTool::Spotlight => {
                Self::render_spotlight(&mut pixmap, elem);
            }
            MarkupTool::Text | MarkupTool::CurvedText => {
                let bg_luma = sample_region_luminance(canvas, elem.bounding_box());
                Self::render_text(&mut pixmap, elem, bg_luma, tf);
            }
            _ => {}
        }
        *canvas = pixmap_to_image_buf(&pixmap);
    }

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
        let Some(path) = build_rounded_rect_path(rect, radius) else {
            return;
        };
        if elem.fill {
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
            let border_w = if elem.shape_border_width > 0.0 {
                elem.shape_border_width
            } else {
                elem.thickness
            };
            let paint = make_paint(border_color, BlendMode::SourceOver);
            let stroke = make_stroke(border_w * elem.dpi_scale.clamp(1.0, 4.0), elem.line_style);
            pixmap.stroke_path(&path, &paint, &stroke, tf, None);
        }
    }

    fn render_ellipse(pixmap: &mut Pixmap, elem: &MarkupElement, tf: Transform) {
        let bbox = elem.bounding_box();
        let cx = (bbox.left + bbox.right) as f32 * 0.5;
        let cy = (bbox.top + bbox.bottom) as f32 * 0.5;
        let rx = bbox.width() as f32 * 0.5;
        let ry = bbox.height() as f32 * 0.5;
        let Some(path) = build_ellipse_path(cx, cy, rx, ry) else {
            return;
        };
        if elem.fill {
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
            let border_w = if elem.shape_border_width > 0.0 {
                elem.shape_border_width
            } else {
                elem.thickness
            };
            let paint = make_paint(border_color, BlendMode::SourceOver);
            let stroke = make_stroke(border_w * elem.dpi_scale.clamp(1.0, 4.0), elem.line_style);
            pixmap.stroke_path(&path, &paint, &stroke, tf, None);
        }
    }

    fn render_line(pixmap: &mut Pixmap, elem: &MarkupElement, tf: Transform) {
        let p0 = (elem.start_pt.x as f32, elem.start_pt.y as f32);
        let p1 = (elem.end_pt.x as f32, elem.end_pt.y as f32);
        let style = if elem.tool == MarkupTool::DashedLine && elem.line_style == LineStyle::Solid {
            LineStyle::Dashed
        } else {
            elem.line_style
        };
        let w = elem.thickness * elem.dpi_scale.clamp(1.0, 4.0);
        let path = if style == LineStyle::Wavy {
            build_wavy_path(p0, p1, (w * 1.4).max(3.0), (w * 4.5).max(12.0))
        } else {
            let mut pb = PathBuilder::new();
            pb.move_to(p0.0, p0.1);
            pb.line_to(p1.0, p1.1);
            pb.finish()
        };
        if let Some(p) = path {
            let paint = make_paint(elem.color, BlendMode::SourceOver);
            let stroke = make_stroke(w, style);
            pixmap.stroke_path(&p, &paint, &stroke, tf, None);
        }
        draw_line_cap(
            pixmap,
            p0,
            (p0.0 - p1.0, p0.1 - p1.1),
            elem.start_cap,
            w,
            elem.color,
        );
        if elem.tool == MarkupTool::Line && elem.end_cap != LineCapStyle::None {
            draw_line_cap(
                pixmap,
                p1,
                (p1.0 - p0.0, p1.1 - p0.1),
                elem.end_cap,
                w,
                elem.color,
            );
        }
    }

    fn render_arrow(pixmap: &mut Pixmap, elem: &MarkupElement, tf: Transform) {
        let p0 = (elem.start_pt.x as f32, elem.start_pt.y as f32);
        let p1 = (elem.end_pt.x as f32, elem.end_pt.y as f32);
        let w = elem.thickness * elem.dpi_scale.clamp(1.0, 4.0);
        let paint = make_paint(elem.color, BlendMode::SourceOver);
        let stroke = make_stroke(w, elem.line_style);

        let is_curved = elem.tool == MarkupTool::CurvedArrow
            || elem.smooth_curve
            || matches!(
                elem.arrow_style,
                ArrowStyle::SweepFade | ArrowStyle::CubicRibbon
            );

        let (end_dir, start_dir) = if is_curved {
            let (ctrl_x, ctrl_y) = if elem.pen_points.len() >= 3 {
                let mid = elem.pen_points[elem.pen_points.len() / 2];
                (mid.x as f32, mid.y as f32)
            } else {
                let mx = (p0.0 + p1.0) * 0.5;
                let my = (p0.1 + p1.1) * 0.5;
                let dx = p1.0 - p0.0;
                let dy = p1.1 - p0.1;
                (mx - dy * 0.25, my + dx * 0.25)
            };
            let mut pb = PathBuilder::new();
            pb.move_to(p0.0, p0.1);
            pb.quad_to(ctrl_x, ctrl_y, p1.0, p1.1);
            if let Some(p) = pb.finish() {
                pixmap.stroke_path(&p, &paint, &stroke, tf, None);
            }
            ((p1.0 - ctrl_x, p1.1 - ctrl_y), (p0.0 - ctrl_x, p0.1 - ctrl_y))
        } else if elem.arrow_style.is_tapered() {
            // 6 顶点渐变锥形尖尾箭头（空心/实心）
            let dx = p1.0 - p0.0;
            let dy = p1.1 - p0.1;
            let len = (dx * dx + dy * dy).sqrt().max(1.0);
            let ux = dx / len;
            let uy = dy / len;
            let nx = -uy;
            let ny = ux;
            let head_len = (w * 3.8).clamp(12.0, len * 0.45);
            let neck_w = (w * 1.15).max(3.0);
            let barb_w = (w * 2.5).max(8.0);
            let neck_x = p1.0 - ux * head_len;
            let neck_y = p1.1 - uy * head_len;
            let mut pb = PathBuilder::new();
            pb.move_to(p0.0, p0.1);
            pb.line_to(neck_x + nx * neck_w, neck_y + ny * neck_w);
            pb.line_to(neck_x + nx * barb_w, neck_y + ny * barb_w);
            pb.line_to(p1.0, p1.1);
            pb.line_to(neck_x - nx * barb_w, neck_y - ny * barb_w);
            pb.line_to(neck_x - nx * neck_w, neck_y - ny * neck_w);
            pb.close();
            if let Some(p) = pb.finish() {
                if elem.arrow_style == ArrowStyle::SolidTapered {
                    pixmap.fill_path(&p, &paint, FillRule::Winding, tf, None);
                } else {
                    let s = make_stroke(w.max(2.0), LineStyle::Solid);
                    pixmap.stroke_path(&p, &paint, &s, tf, None);
                }
            }
            return;
        } else {
            let mut pb = PathBuilder::new();
            pb.move_to(p0.0, p0.1);
            pb.line_to(p1.0, p1.1);
            if let Some(p) = pb.finish() {
                pixmap.stroke_path(&p, &paint, &stroke, tf, None);
            }
            ((p1.0 - p0.0, p1.1 - p0.1), (p0.0 - p1.0, p0.1 - p1.1))
        };

        let end_cap = match elem.arrow_style {
            ArrowStyle::Thin => LineCapStyle::OpenArrow,
            ArrowStyle::Standard => LineCapStyle::SolidTriangle,
            _ => LineCapStyle::StealthArrow,
        };
        draw_line_cap(pixmap, p1, end_dir, end_cap, w, elem.color);
        if elem.arrow_style == ArrowStyle::DoubleEnded {
            draw_line_cap(pixmap, p0, start_dir, end_cap, w, elem.color);
        }
    }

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
        let mut pb = PathBuilder::new();
        pb.move_to(elem.pen_points[0].x as f32, elem.pen_points[0].y as f32);
        if elem.smooth_curve && elem.pen_points.len() >= 3 {
            for i in 1..elem.pen_points.len() - 1 {
                let curr = elem.pen_points[i];
                let next = elem.pen_points[i + 1];
                let mx = (curr.x + next.x) as f32 * 0.5;
                let my = (curr.y + next.y) as f32 * 0.5;
                pb.quad_to(curr.x as f32, curr.y as f32, mx, my);
            }
            let last = *elem.pen_points.last().unwrap();
            pb.line_to(last.x as f32, last.y as f32);
        } else {
            for pt in &elem.pen_points[1..] {
                pb.line_to(pt.x as f32, pt.y as f32);
            }
        }
        if let Some(path) = pb.finish() {
            let stroke = make_stroke(w, elem.line_style);
            pixmap.stroke_path(&path, &paint, &stroke, tf, None);
        }
    }

    fn render_highlight(pixmap: &mut Pixmap, elem: &MarkupElement, tf: Transform) {
        let hl_color = MarkupColor::rgba(
            elem.color.r,
            elem.color.g,
            elem.color.b,
            if elem.color.a == 255 { 110 } else { elem.color.a },
        );
        let spans = if !elem.text_spans.is_empty() {
            elem.text_spans.clone()
        } else {
            vec![elem.bounding_box()]
        };

        match elem.text_markup_mode {
            TextMarkupMode::Highlight | TextMarkupMode::RectRegion => {
                let paint = make_paint(hl_color, BlendMode::Multiply);
                for r in spans {
                    if let Some(sk) = Rect::from_ltrb(
                        r.left as f32,
                        r.top as f32,
                        r.right as f32,
                        r.bottom as f32,
                    ) && let Some(path) = build_rounded_rect_path(sk, 3.0)
                    {
                        pixmap.fill_path(&path, &paint, FillRule::Winding, tf, None);
                    }
                }
            }
            TextMarkupMode::StraightUnderline => {
                let paint = make_paint(elem.color, BlendMode::SourceOver);
                let stroke = make_stroke(elem.thickness.max(2.0), LineStyle::Solid);
                for r in spans {
                    let mut pb = PathBuilder::new();
                    pb.move_to(r.left as f32, r.bottom as f32);
                    pb.line_to(r.right as f32, r.bottom as f32);
                    if let Some(path) = pb.finish() {
                        pixmap.stroke_path(&path, &paint, &stroke, tf, None);
                    }
                }
            }
            TextMarkupMode::WavyUnderline => {
                let paint = make_paint(elem.color, BlendMode::SourceOver);
                let stroke = make_stroke(elem.thickness.max(1.8), LineStyle::Solid);
                for r in spans {
                    if let Some(path) = build_wavy_path(
                        (r.left as f32, r.bottom as f32),
                        (r.right as f32, r.bottom as f32),
                        2.5,
                        10.0,
                    ) {
                        pixmap.stroke_path(&path, &paint, &stroke, tf, None);
                    }
                }
            }
        }
    }

    fn render_number(pixmap: &mut Pixmap, elem: &MarkupElement, tf: Transform) {
        let cx = elem.start_pt.x as f32;
        let cy = elem.start_pt.y as f32;
        let r = elem.effective_number_radius_px() as f32;

        if elem.has_leader_arrow && elem.end_pt != elem.start_pt {
            let mut arrow = elem.clone();
            arrow.tool = MarkupTool::Arrow;
            Self::render_arrow(pixmap, &arrow, tf);
        }

        let badge_path = match elem.number_shape {
            NumberBadgeShape::Circle => build_ellipse_path(cx, cy, r, r),
            NumberBadgeShape::RoundedSquare => Rect::from_ltrb(cx - r, cy - r, cx + r, cy + r)
                .and_then(|rc| build_rounded_rect_path(rc, r * 0.35)),
        };
        if let Some(path) = badge_path {
            if elem.fill {
                let paint = make_paint(elem.color, BlendMode::SourceOver);
                pixmap.fill_path(&path, &paint, FillRule::Winding, tf, None);
            } else {
                let paint = make_paint(elem.color, BlendMode::SourceOver);
                let stroke = make_stroke((r * 0.18).max(2.0), LineStyle::Solid);
                pixmap.stroke_path(&path, &paint, &stroke, tf, None);
            }
        }

        if !elem.hide_number_label {
            let label = elem.number_format.format_value(elem.number_value);
            let font_sz = (r * 1.15).clamp(10.0, 48.0);
            let cell = (font_sz / 7.5).clamp(1.2, 24.0);
            let text_w = label.chars().count() as f32 * cell * 6.0 - cell;
            let text_h = cell * 7.0;
            let label_color = if elem.fill {
                let luma = (0.2126 * elem.color.r as f32
                    + 0.7152 * elem.color.g as f32
                    + 0.0722 * elem.color.b as f32)
                    / 255.0;
                if luma > 0.62 {
                    MarkupColor::BLACK
                } else {
                    MarkupColor::WHITE
                }
            } else {
                elem.color
            };
            draw_vector_text_line(
                pixmap,
                &label,
                cx - text_w * 0.5,
                cy - text_h * 0.5,
                font_sz,
                label_color,
                tf,
            );
        }
    }

    fn render_spotlight(pixmap: &mut Pixmap, elem: &MarkupElement) {
        let w = pixmap.width() as f32;
        let h = pixmap.height() as f32;
        let bbox = elem.bounding_box();
        let Some(hole_rect) = Rect::from_ltrb(
            bbox.left as f32,
            bbox.top as f32,
            bbox.right as f32,
            bbox.bottom as f32,
        ) else {
            return;
        };
        let mut pb = PathBuilder::new();
        if let Some(full) = Rect::from_xywh(0.0, 0.0, w, h) {
            pb.push_rect(full);
        }
        if elem.spotlight_ellipse {
            let cx = (hole_rect.left() + hole_rect.right()) * 0.5;
            let cy = (hole_rect.top() + hole_rect.bottom()) * 0.5;
            let rx = hole_rect.width() * 0.5;
            let ry = hole_rect.height() * 0.5;
            if let Some(ell) = build_ellipse_path(cx, cy, rx, ry) {
                for seg in ell.segments() {
                    match seg {
                        tiny_skia::PathSegment::MoveTo(p) => pb.move_to(p.x, p.y),
                        tiny_skia::PathSegment::LineTo(p) => pb.line_to(p.x, p.y),
                        tiny_skia::PathSegment::QuadTo(p1, p2) => pb.quad_to(p1.x, p1.y, p2.x, p2.y),
                        tiny_skia::PathSegment::CubicTo(p1, p2, p3) => {
                            pb.cubic_to(p1.x, p1.y, p2.x, p2.y, p3.x, p3.y)
                        }
                        tiny_skia::PathSegment::Close => pb.close(),
                    }
                }
            }
        } else if let Some(rr) = build_rounded_rect_path(hole_rect, elem.corner_radius) {
            for seg in rr.segments() {
                match seg {
                    tiny_skia::PathSegment::MoveTo(p) => pb.move_to(p.x, p.y),
                    tiny_skia::PathSegment::LineTo(p) => pb.line_to(p.x, p.y),
                    tiny_skia::PathSegment::QuadTo(p1, p2) => pb.quad_to(p1.x, p1.y, p2.x, p2.y),
                    tiny_skia::PathSegment::CubicTo(p1, p2, p3) => {
                        pb.cubic_to(p1.x, p1.y, p2.x, p2.y, p3.x, p3.y)
                    }
                    tiny_skia::PathSegment::Close => pb.close(),
                }
            }
        }

        if let Some(mask_path) = pb.finish() {
            let dim_a = (elem.spotlight_dim_alpha.clamp(0.15, 0.85) * 255.0).round() as u8;
            let paint = make_paint(MarkupColor::rgba(0, 0, 0, dim_a), BlendMode::SourceOver);
            pixmap.fill_path(
                &mask_path,
                &paint,
                FillRule::EvenOdd,
                Transform::identity(),
                None,
            );
        }

        if elem.spotlight_border {
            let border = if elem.spotlight_ellipse {
                build_ellipse_path(
                    (hole_rect.left() + hole_rect.right()) * 0.5,
                    (hole_rect.top() + hole_rect.bottom()) * 0.5,
                    hole_rect.width() * 0.5,
                    hole_rect.height() * 0.5,
                )
            } else {
                build_rounded_rect_path(hole_rect, elem.corner_radius)
            };
            if let Some(bp) = border {
                let paint = make_paint(elem.color, BlendMode::SourceOver);
                let stroke = make_stroke(elem.thickness.max(2.0), elem.line_style);
                pixmap.stroke_path(&bp, &paint, &stroke, Transform::identity(), None);
            }
        }
    }

    fn render_text(pixmap: &mut Pixmap, elem: &MarkupElement, bg_luma: f32, tf: Transform) {
        if elem.is_curved_text || elem.tool == MarkupTool::CurvedText {
            Self::render_curved_text(pixmap, elem, bg_luma, tf);
            return;
        }
        let bbox = elem.bounding_box();
        let pad = 6.0f32;
        let box_rect = Rect::from_ltrb(
            bbox.left as f32 - pad,
            bbox.top as f32 - pad,
            (bbox.right as f32 + pad).max(bbox.left as f32 + 24.0),
            (bbox.bottom as f32 + pad).max(bbox.top as f32 + elem.font_size + pad * 2.0),
        );
        if let Some(rc) = box_rect
            && let Some(path) = build_rounded_rect_path(rc, elem.text_box_corner_radius)
        {
            if elem.text_box_fill {
                let paint = make_paint(elem.text_box_fill_color, BlendMode::SourceOver);
                pixmap.fill_path(&path, &paint, FillRule::Winding, tf, None);
            }
            if elem.text_box_border {
                let paint = make_paint(elem.text_box_border_color, BlendMode::SourceOver);
                let stroke = make_stroke(elem.text_box_border_width, elem.text_box_border_style);
                pixmap.stroke_path(&path, &paint, &stroke, tf, None);
            }
        }

        let font_sz = elem.font_size * elem.dpi_scale.clamp(1.0, 4.0);
        let line_h = font_sz * 1.3;
        let outline_color = if elem.text_outline_color.is_auto() {
            compute_adaptive_text_outline_color(elem.color, bg_luma)
        } else {
            elem.text_outline_color
        };

        for (line_idx, line) in elem.text.lines().enumerate() {
            let x = bbox.left as f32;
            let y = bbox.top as f32 + line_idx as f32 * line_h;
            if elem.text_shadow {
                draw_vector_text_line(
                    pixmap,
                    line,
                    x + 1.5,
                    y + 1.5,
                    font_sz,
                    MarkupColor::rgba(0, 0, 0, 120),
                    tf,
                );
            }
            if elem.text_outline {
                for &(ox, oy) in &[(-1.0, 0.0), (1.0, 0.0), (0.0, -1.0), (0.0, 1.0)] {
                    draw_vector_text_line(pixmap, line, x + ox, y + oy, font_sz, outline_color, tf);
                }
            }
            draw_vector_text_line(pixmap, line, x, y, font_sz, elem.color, tf);
        }
    }

    fn render_curved_text(pixmap: &mut Pixmap, elem: &MarkupElement, bg_luma: f32, tf: Transform) {
        let pts = if elem.pen_points.len() >= 4 {
            [
                elem.pen_points[0],
                elem.pen_points[1],
                elem.pen_points[2],
                elem.pen_points[3],
            ]
        } else {
            let p0 = elem.start_pt;
            let p3 = elem.end_pt;
            let mid_x = (p0.x + p3.x) / 2;
            let mid_y = (p0.y + p3.y) / 2 - 40;
            [
                p0,
                PointI::new((p0.x + mid_x) / 2, mid_y),
                PointI::new((p3.x + mid_x) / 2, mid_y),
                p3,
            ]
        };

        if elem.curved_text_show_path {
            let mut pb = PathBuilder::new();
            pb.move_to(pts[0].x as f32, pts[0].y as f32);
            pb.cubic_to(
                pts[1].x as f32,
                pts[1].y as f32,
                pts[2].x as f32,
                pts[2].y as f32,
                pts[3].x as f32,
                pts[3].y as f32,
            );
            if let Some(p) = pb.finish() {
                let paint = make_paint(elem.text_box_border_color, BlendMode::SourceOver);
                let stroke = make_stroke(2.0, elem.curved_text_path_style);
                pixmap.stroke_path(&p, &paint, &stroke, tf, None);
            }
            if elem.curved_text_show_end_dots {
                let paint = make_paint(elem.text_box_border_color, BlendMode::SourceOver);
                for &end_p in &[pts[0], pts[3]] {
                    if let Some(dot) = build_ellipse_path(end_p.x as f32, end_p.y as f32, 3.5, 3.5) {
                        pixmap.fill_path(&dot, &paint, FillRule::Winding, tf, None);
                    }
                }
            }
        }

        let chars: Vec<char> = elem.text.chars().collect();
        if chars.is_empty() {
            return;
        }
        let font_sz = elem.font_size * elem.dpi_scale.clamp(1.0, 4.0);
        let outline_color = if elem.text_outline_color.is_auto() {
            compute_adaptive_text_outline_color(elem.color, bg_luma)
        } else {
            elem.text_outline_color
        };

        let eval_cubic = |t: f32| -> (f32, f32, f32) {
            let u = 1.0 - t;
            let x = u * u * u * pts[0].x as f32
                + 3.0 * u * u * t * pts[1].x as f32
                + 3.0 * u * t * t * pts[2].x as f32
                + t * t * t * pts[3].x as f32;
            let y = u * u * u * pts[0].y as f32
                + 3.0 * u * u * t * pts[1].y as f32
                + 3.0 * u * t * t * pts[2].y as f32
                + t * t * t * pts[3].y as f32;
            let dx = 3.0 * u * u * (pts[1].x - pts[0].x) as f32
                + 6.0 * u * t * (pts[2].x - pts[1].x) as f32
                + 3.0 * t * t * (pts[3].x - pts[2].x) as f32;
            let dy = 3.0 * u * u * (pts[1].y - pts[0].y) as f32
                + 6.0 * u * t * (pts[2].y - pts[1].y) as f32
                + 3.0 * t * t * (pts[3].y - pts[2].y) as f32;
            (x, y, dy.atan2(dx).to_degrees())
        };

        let n = chars.len();
        for (i, ch) in chars.into_iter().enumerate() {
            let t = if n == 1 {
                0.5
            } else {
                0.08 + 0.84 * (i as f32 / (n - 1) as f32)
            };
            let (px, py, angle_deg) = eval_cubic(t);
            let char_tf = tf.post_concat(Transform::from_rotate_at(angle_deg, px, py));
            let s = ch.to_string();
            if elem.text_outline {
                draw_vector_text_line(pixmap, &s, px - 1.0, py - font_sz, font_sz, outline_color, char_tf);
            }
            draw_vector_text_line(pixmap, &s, px, py - font_sz, font_sz, elem.color, char_tf);
        }
    }

    fn render_magnifier(canvas: &mut ImageBuf, elem: &MarkupElement) {
        let w = canvas.width() as i32;
        let h = canvas.height() as i32;
        if w <= 0 || h <= 0 {
            return;
        }
        let scale = elem.magnifier_scale.clamp(1.5, 6.0);
        let rx = elem.magnifier_radius.clamp(20, 240);
        let ry = if elem.magnifier_radius_y > 0 {
            elem.magnifier_radius_y.clamp(20, 240)
        } else {
            rx
        };
        let src_cx = elem.start_pt.x;
        let src_cy = elem.start_pt.y;
        let dst_cx = if elem.magnifier_callout_mode && elem.end_pt != elem.start_pt {
            elem.end_pt.x
        } else {
            src_cx
        };
        let dst_cy = if elem.magnifier_callout_mode && elem.end_pt != elem.start_pt {
            elem.end_pt.y
        } else {
            src_cy
        };

        let orig = canvas.convert_to(PixelFormat::Bgra8Straight);
        let mut out = orig.clone();
        for dy in -ry..=ry {
            let gy = dst_cy + dy;
            if gy < 0 || gy >= h {
                continue;
            }
            let drow = out.row_mut(gy as u32);
            for dx in -rx..=rx {
                let gx = dst_cx + dx;
                if gx < 0 || gx >= w {
                    continue;
                }
                let nx = dx as f32 / rx as f32;
                let ny = dy as f32 / ry as f32;
                if nx * nx + ny * ny > 1.0 {
                    continue;
                }
                let sx = (src_cx as f32 + dx as f32 / scale).round() as i32;
                let sy = (src_cy as f32 + dy as f32 / scale).round() as i32;
                if sx >= 0 && sx < w && sy >= 0 && sy < h {
                    let srow = orig.row(sy as u32);
                    let so = (sx as usize) * 4;
                    let doff = (gx as usize) * 4;
                    drow[doff..doff + 4].copy_from_slice(&srow[so..so + 4]);
                }
            }
        }

        if let Some(mut pixmap) = image_buf_to_pixmap(&out) {
            let paint = make_paint(elem.color, BlendMode::SourceOver);
            let stroke = make_stroke(elem.thickness.clamp(1.5, 8.0), LineStyle::Solid);
            if elem.magnifier_callout_mode && (dst_cx != src_cx || dst_cy != src_cy) {
                let line_style = match elem.magnifier_callout_style {
                    MagnifierCalloutStyle::DashedDirect => LineStyle::Dashed,
                    _ => LineStyle::Solid,
                };
                let mut pb = PathBuilder::new();
                pb.move_to(src_cx as f32, src_cy as f32);
                pb.line_to(dst_cx as f32, dst_cy as f32);
                if let Some(line) = pb.finish() {
                    let ls = make_stroke(1.8, line_style);
                    pixmap.stroke_path(&line, &paint, &ls, Transform::identity(), None);
                }
            }
            if let Some(ring) = build_ellipse_path(dst_cx as f32, dst_cy as f32, rx as f32, ry as f32)
            {
                pixmap.stroke_path(&ring, &paint, &stroke, Transform::identity(), None);
            }
            out = pixmap_to_image_buf(&pixmap);
        }

        *canvas = if canvas.format() == PixelFormat::Bgra8Straight {
            out
        } else {
            out.convert_to(canvas.format())
        };
    }
}

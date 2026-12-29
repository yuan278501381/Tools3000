//! 截图原位无痕改字核心引擎 (`TextReplaceEngine`，100% 零 OpenCV)。
//!
//! 职责：
//! 1. 6 维视觉 DNA 逆向提取：背景 2D 渐变平面与复杂度、文字前景色、视觉字号/字重/字体族与基线；
//! 2. 原位背景擦除（纯色/渐变走 2D 平面拟合，复杂纹理自动走纯 Rust FMM Telea）；
//! 3. 新文字重绘布局（支持同行右侧原图顺延让位 `reflow_right_tail` 与编辑态焦框/光标测算）。

use t3k_graphics::{ImageBuf, PixelFormat, RectF, RectI, rgb_to_luma_u8};

use crate::inpaint::{
    InpaintSceneKind, analyze_inpaint_background, render_clean_plane_inpaint,
    render_fast_pyramid_telea,
};
use crate::text_raster::{TextRasterStyle, draw_text_onto_canvas, measure_text_layout};
use crate::types::{MarkupColor, TextAlign, TextReplaceBgMode, TextReplaceFontClass};

/// 2D 线性渐变背景平面 `c(x, y) = c0 + cx * dx + cy * dy`。
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct LinearBgPlane {
    pub c0: [f32; 3],
    pub cx: [f32; 3],
    pub cy: [f32; 3],
    pub origin_x: f32,
    pub origin_y: f32,
    /// 外围环带残差标准差（`<= 11.0` 为纯色/平滑渐变，`> 11.0` 为复杂纹理）。
    pub complexity: f32,
}

impl Default for LinearBgPlane {
    fn default() -> Self {
        Self {
            c0: [255.0; 3],
            cx: [0.0; 3],
            cy: [0.0; 3],
            origin_x: 0.0,
            origin_y: 0.0,
            complexity: 0.0,
        }
    }
}

impl LinearBgPlane {
    #[inline]
    pub fn eval_bgr(&self, x: f32, y: f32) -> [u8; 3] {
        let dx = x - self.origin_x;
        let dy = y - self.origin_y;
        [
            (self.c0[0] + self.cx[0] * dx + self.cy[0] * dy)
                .round()
                .clamp(0.0, 255.0) as u8,
            (self.c0[1] + self.cx[1] * dx + self.cy[1] * dy)
                .round()
                .clamp(0.0, 255.0) as u8,
            (self.c0[2] + self.cx[2] * dx + self.cy[2] * dy)
                .round()
                .clamp(0.0, 255.0) as u8,
        ]
    }
}

/// 6 维逆向克隆的视觉风格 DNA。
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ExtractedTextStyle {
    pub bg_plane: LinearBgPlane,
    pub text_color: MarkupColor,
    pub font_size_px: f32,
    pub font_weight: i32,
    pub font_class: TextReplaceFontClass,
    pub baseline_y: f32,
    pub avg_char_advance_px: f32,
    pub dark_background: bool,
    pub complex_background: bool,
}

/// 编辑态交互叠加几何（用于 60FPS 焦框、选区高亮与光标定位）。
#[derive(Debug, Clone, Default, PartialEq)]
pub struct TextReplaceEditOverlayMetrics {
    pub valid: bool,
    pub box_rect: RectF,
    pub draw_text_x: f32,
    pub draw_text_y: f32,
    pub caret_x: f32,
    pub caret_top: f32,
    pub caret_bottom: f32,
    pub dark_background: bool,
}

/// 原位改字单次渲染参数包。
#[derive(Debug, Clone, PartialEq)]
pub struct TextReplaceRenderSpec {
    pub source_rect: RectI,
    pub char_boxes: Vec<RectI>,
    pub original_text: String,
    pub new_text: String,
    pub text_color: MarkupColor,
    pub font_size_px: f32,
    pub font_weight: i32,
    pub font_class: TextReplaceFontClass,
    pub offset_x: f32,
    pub offset_y: f32,
    pub bg_mode: TextReplaceBgMode,
    pub style_initialized: bool,
    pub reflow_right_tail: bool,
    pub right_tail_rect: RectI,
}

/// 截图原位无痕改字主引擎。
pub struct TextReplaceEngine;

impl TextReplaceEngine {
    /// 从画布目标区域逆向提取背景平面、字色、字号、字重与字体族。
    pub fn extract_style(
        canvas: &ImageBuf,
        source_rect: RectI,
        char_boxes: &[RectI],
        original_text: &str,
    ) -> ExtractedTextStyle {
        let w = canvas.width() as i32;
        let h = canvas.height() as i32;
        let ix0 = source_rect.left.max(0);
        let iy0 = source_rect.top.max(0);
        let ix1 = source_rect.right.min(w);
        let iy1 = source_rect.bottom.min(h);
        if w <= 0 || h <= 0 || !source_rect.is_valid() || ix0 >= ix1 || iy0 >= iy1 {
            let box_h = source_rect.height().max(8) as f32;
            let char_count = original_text.chars().count().max(1) as f32;
            return ExtractedTextStyle {
                bg_plane: LinearBgPlane::default(),
                text_color: MarkupColor::BLACK,
                font_size_px: (box_h * 0.82).clamp(10.0, 96.0),
                font_weight: 400,
                font_class: TextReplaceFontClass::UiSans,
                baseline_y: source_rect.top as f32 + box_h * 0.82,
                avg_char_advance_px: (source_rect.width().max(1) as f32 / char_count).max(4.0),
                dark_background: false,
                complex_background: false,
            };
        }
        let pad = 12;
        let rx0 = (ix0 - pad).max(0);
        let ry0 = (iy0 - pad).max(0);
        let rx1 = (ix1 + pad).min(w);
        let ry1 = (iy1 + pad).min(h);
        let rw = (rx1 - rx0) as u32;
        let rh = (ry1 - ry0) as u32;

        let bgra = canvas.convert_to(PixelFormat::Bgra8Straight);
        let mut sub = ImageBuf::new_zeroed(rw, rh, PixelFormat::Bgra8Straight)
            .expect("valid text replace ROI");
        let mut mask = ImageBuf::new_zeroed(rw, rh, PixelFormat::Gray8).expect("valid mask");
        for y in 0..rh {
            let gy = (ry0 + y as i32) as u32;
            let srow = bgra.row(gy);
            let drow = sub.row_mut(y);
            let off = (rx0 as usize) * 4;
            let len = (rw as usize) * 4;
            if off + len <= srow.len() {
                drow.copy_from_slice(&srow[off..off + len]);
            }
        }
        let lx0 = (ix0 - rx0).max(0);
        let ly0 = (iy0 - ry0).max(0);
        let lx1 = (ix1 - rx0).min(rw as i32);
        let ly1 = (iy1 - ry0).min(rh as i32);
        for y in ly0..ly1 {
            let mrow = mask.row_mut(y as u32);
            for x in lx0..lx1 {
                mrow[x as usize] = 255;
            }
        }

        let analysis = analyze_inpaint_background(&sub, &mask);
        let bg_plane = LinearBgPlane {
            c0: analysis.c0,
            cx: analysis.cx,
            cy: analysis.cy,
            origin_x: analysis.origin_x + rx0 as f32,
            origin_y: analysis.origin_y + ry0 as f32,
            complexity: analysis.inlier_std,
        };
        let bg_luma = rgb_to_luma_u8(
            analysis.c0[2].round().clamp(0.0, 255.0) as u8,
            analysis.c0[1].round().clamp(0.0, 255.0) as u8,
            analysis.c0[0].round().clamp(0.0, 255.0) as u8,
        );
        let dark_background = bg_luma < 128;

        // 统计 source_rect 内部与拟合背景色差最大的前 25% 墨水像素，取平均作为精确文字颜色
        let mut ink_candidates: Vec<(i32, [u8; 3])> = Vec::new();
        for y in ly0..ly1 {
            let srow = sub.row(y as u32);
            for x in lx0..lx1 {
                let o = (x as usize) * 4;
                let pred = analysis.eval_plane_bgr(x as f32, y as f32);
                let dist = (srow[o] as i32 - pred[0] as i32).abs()
                    + (srow[o + 1] as i32 - pred[1] as i32).abs()
                    + (srow[o + 2] as i32 - pred[2] as i32).abs();
                if dist >= 36 {
                    ink_candidates.push((dist, [srow[o], srow[o + 1], srow[o + 2]]));
                }
            }
        }

        let text_color = if !ink_candidates.is_empty() {
            ink_candidates.sort_by_key(|a| std::cmp::Reverse(a.0));
            let take = (ink_candidates.len() / 4).max(1);
            let mut sum = [0u64; 3];
            for &(_, px) in &ink_candidates[..take] {
                sum[0] += px[0] as u64;
                sum[1] += px[1] as u64;
                sum[2] += px[2] as u64;
            }
            MarkupColor::rgba(
                (sum[2] / take as u64) as u8,
                (sum[1] / take as u64) as u8,
                (sum[0] / take as u64) as u8,
                255,
            )
        } else if dark_background {
            MarkupColor::WHITE
        } else {
            MarkupColor::BLACK
        };

        let box_h = source_rect.height().max(8) as f32;
        let font_size_px = (box_h * 0.82).clamp(10.0, 96.0);
        let ink_ratio = ink_candidates.len() as f32 / ((lx1 - lx0) * (ly1 - ly0)).max(1) as f32;
        let font_weight = if ink_ratio > 0.28 { 700 } else { 400 };

        // 基于字符盒宽方差启发式判断等宽字体
        let font_class = if char_boxes.len() >= 4 {
            let widths: Vec<f32> = char_boxes.iter().map(|b| b.width().max(1) as f32).collect();
            let mean = widths.iter().sum::<f32>() / widths.len() as f32;
            let var = widths.iter().map(|w| (w - mean).powi(2)).sum::<f32>() / widths.len() as f32;
            if mean > 3.0 && var.sqrt() / mean < 0.14 {
                TextReplaceFontClass::Monospace
            } else {
                TextReplaceFontClass::UiSans
            }
        } else {
            TextReplaceFontClass::UiSans
        };

        let char_count = original_text.chars().count().max(1) as f32;
        let avg_char_advance_px = (source_rect.width().max(1) as f32 / char_count).max(4.0);

        ExtractedTextStyle {
            bg_plane,
            text_color,
            font_size_px,
            font_weight,
            font_class,
            baseline_y: source_rect.top as f32 + box_h * 0.82,
            avg_char_advance_px,
            dark_background,
            complex_background: analysis.inlier_std > 11.0
                || analysis.scene_kind == InpaintSceneKind::ComplexTexture,
        }
    }

    /// 渲染原位无痕改字至 `canvas`，返回最终覆盖外接矩形。
    pub fn render_replacement(canvas: &mut ImageBuf, spec: &TextReplaceRenderSpec) -> Option<RectI> {
        if !spec.source_rect.is_valid() {
            return None;
        }
        let w = canvas.width() as i32;
        let h = canvas.height() as i32;
        let ix0 = spec.source_rect.left.max(0);
        let iy0 = spec.source_rect.top.max(0);
        let ix1 = spec.source_rect.right.min(w);
        let iy1 = spec.source_rect.bottom.min(h);
        if w <= 0 || h <= 0 || ix0 >= ix1 || iy0 >= iy1 {
            return None;
        }
        let style = if spec.style_initialized {
            None
        } else {
            Some(Self::extract_style(
                canvas,
                spec.source_rect,
                &spec.char_boxes,
                &spec.original_text,
            ))
        };

        let effective_color = style.map(|s| s.text_color).unwrap_or(spec.text_color);
        let effective_size = style
            .map(|s| s.font_size_px)
            .unwrap_or(spec.font_size_px)
            .clamp(10.0, 96.0);

        // 1. 提取原位擦除上下文 ROI
        let pad = 16;
        let rx0 = (ix0 - pad).max(0);
        let ry0 = (iy0 - pad).max(0);
        let rx1 = (ix1 + pad).min(w);
        let ry1 = (iy1 + pad).min(h);
        let rw = (rx1 - rx0) as u32;
        let rh = (ry1 - ry0) as u32;

        let mut bgra = canvas.convert_to(PixelFormat::Bgra8Straight);
        let mut sub = ImageBuf::new_zeroed(rw, rh, PixelFormat::Bgra8Straight)?;
        let mut mask = ImageBuf::new_zeroed(rw, rh, PixelFormat::Gray8)?;
        for y in 0..rh {
            let srow = bgra.row((ry0 + y as i32) as u32);
            let drow = sub.row_mut(y);
            let off = (rx0 as usize) * 4;
            drow.copy_from_slice(&srow[off..off + (rw as usize) * 4]);
        }
        let lx0 = (ix0 - rx0).max(0);
        let ly0 = (iy0 - ry0).max(0);
        let lx1 = (ix1 - rx0).min(rw as i32);
        let ly1 = (iy1 - ry0).min(rh as i32);
        for y in ly0..ly1 {
            let mrow = mask.row_mut(y as u32);
            for x in lx0..lx1 {
                mrow[x as usize] = 255;
            }
        }

        let analysis = analyze_inpaint_background(&sub, &mask);
        let erased = match spec.bg_mode {
            TextReplaceBgMode::CleanPlane => render_clean_plane_inpaint(&sub, &mask, &analysis)?,
            TextReplaceBgMode::AiInpaint => render_fast_pyramid_telea(&sub, &mask, 12, false)?,
            TextReplaceBgMode::Auto => {
                if analysis.scene_kind == InpaintSceneKind::CleanSolidOrGradient {
                    render_clean_plane_inpaint(&sub, &mask, &analysis)?
                } else {
                    render_fast_pyramid_telea(&sub, &mask, 12, false)?
                }
            }
        };

        // 写回擦除背景
        for y in ly0..ly1 {
            let erow = erased.row(y as u32);
            let drow = bgra.row_mut((ry0 + y) as u32);
            for x in lx0..lx1 {
                let so = (x as usize) * 4;
                let doff = ((rx0 + x) as usize) * 4;
                drow[doff..doff + 3].copy_from_slice(&erow[so..so + 3]);
            }
        }

        // 2. 重绘替换文字（DirectWrite 真字体光栅化，完美支持中文/CJK/等宽/衬线/粗细）
        let draw_x = spec.source_rect.left as f32 + spec.offset_x;
        let draw_y = spec.source_rect.top as f32 + spec.offset_y;
        let font_family = match style.map(|s| s.font_class).unwrap_or(spec.font_class) {
            TextReplaceFontClass::Monospace => "Cascadia Mono",
            TextReplaceFontClass::Serif => "SimSun",
            TextReplaceFontClass::UiSans => "Microsoft YaHei UI",
        };
        let font_weight = style.map(|s| s.font_weight).unwrap_or(spec.font_weight);
        let text_style = TextRasterStyle {
            font_family: font_family.to_string(),
            font_size: effective_size,
            bold: font_weight >= 600,
            align: TextAlign::Left,
            color: effective_color,
            ..Default::default()
        };
        let measured = measure_text_layout(&spec.new_text, &text_style);
        let new_text_w = measured.width.ceil() as i32;

        // 同行右侧原图顺延让位（当替换文案更长且右侧存在同行尾文字时平滑右移）
        if spec.reflow_right_tail && spec.right_tail_rect.is_valid() {
            let extra = (draw_x.round() as i32 + new_text_w + 4) - spec.right_tail_rect.left;
            if extra > 0 {
                let tail = spec.right_tail_rect;
                let tw = tail.width().clamp(0, w - tail.left);
                let th = tail.height().clamp(0, h - tail.top);
                if tw > 0 && th > 0 {
                    let mut saved_tail =
                        ImageBuf::new_zeroed(tw as u32, th as u32, PixelFormat::Bgra8Straight)?;
                    for ty in 0..th {
                        let srow = bgra.row((tail.top + ty) as u32);
                        let drow = saved_tail.row_mut(ty as u32);
                        let off = (tail.left as usize) * 4;
                        drow.copy_from_slice(&srow[off..off + (tw as usize) * 4]);
                    }
                    // 用背景平面填充原 tail 位置
                    for ty in 0..th {
                        let drow = bgra.row_mut((tail.top + ty) as u32);
                        for tx in 0..tw {
                            let bgr = analysis.eval_plane_bgr(
                                (tail.left + tx - rx0) as f32,
                                (tail.top + ty - ry0) as f32,
                            );
                            let doff = ((tail.left + tx) as usize) * 4;
                            drow[doff..doff + 3].copy_from_slice(&bgr);
                        }
                    }
                    // 右移贴回
                    let new_left = tail.left + extra;
                    for ty in 0..th {
                        let srow = saved_tail.row(ty as u32);
                        let drow = bgra.row_mut((tail.top + ty) as u32);
                        for tx in 0..tw {
                            let gx = new_left + tx;
                            if gx >= 0 && gx < w {
                                let so = (tx as usize) * 4;
                                let doff = (gx as usize) * 4;
                                drow[doff..doff + 4].copy_from_slice(&srow[so..so + 4]);
                            }
                        }
                    }
                }
            }
        }

        if !spec.new_text.is_empty() {
            draw_text_onto_canvas(
                &mut bgra,
                draw_x,
                draw_y,
                measured.width.max(spec.source_rect.width() as f32),
                measured.height.max(spec.source_rect.height() as f32),
                &spec.new_text,
                &text_style,
                0.0,
                None,
            );
        }

        *canvas = if canvas.format() == PixelFormat::Bgra8Straight {
            bgra
        } else {
            bgra.convert_to(canvas.format())
        };

        let out_right = (draw_x.round() as i32 + new_text_w).max(spec.source_rect.right);
        Some(RectI::new(
            spec.source_rect.left,
            spec.source_rect.top,
            out_right.min(w),
            spec.source_rect.bottom.min(h),
        ))
    }

    /// 计算编辑态焦框与插入光标坐标（纯矢量计算，0 像素修改）。
    pub fn compute_edit_overlay_metrics(
        spec: &TextReplaceRenderSpec,
        caret_char_index: usize,
        dark_background: bool,
    ) -> TextReplaceEditOverlayMetrics {
        if !spec.source_rect.is_valid() {
            return TextReplaceEditOverlayMetrics::default();
        }
        let font_sz = spec.font_size_px.clamp(10.0, 96.0);
        let cell = (font_sz / 7.5).clamp(1.2, 24.0);
        let advance = cell * 6.0;
        let char_count = spec.new_text.chars().count();
        let clamped_caret = caret_char_index.min(char_count);
        let draw_x = spec.source_rect.left as f32 + spec.offset_x;
        let draw_y = spec.source_rect.top as f32 + spec.offset_y;
        let box_w = (char_count as f32 * advance).max(spec.source_rect.width() as f32);
        let box_h = (cell * 7.0).max(spec.source_rect.height() as f32);

        TextReplaceEditOverlayMetrics {
            valid: true,
            box_rect: RectF::new(draw_x - 3.0, draw_y - 2.0, draw_x + box_w + 4.0, draw_y + box_h + 2.0),
            draw_text_x: draw_x,
            draw_text_y: draw_y,
            caret_x: draw_x + clamped_caret as f32 * advance,
            caret_top: draw_y,
            caret_bottom: draw_y + box_h,
            dark_background,
        }
    }
}

//! 演播室导出全量标注图元与清晰中英文文本/序号光栅化模块。
//!
//! 职责：
//! 1. 将 `StudioAnnotationItem` 精确投影至当前镜头缩放裁剪坐标系（并支持出场/退场柔和透明度）；
//! 2. 完整渲染全部标注类型：
//!    - `BlurMask`：真实局部马赛克 + 多遍盒式模糊隐私遮罩（非纯灰块）；
//!    - `Spotlight`：外围柔和暗角压暗 + 选区内部 100% 透亮；
//!    - `Arrow` / `BoldArrow`：抗锯齿 SDF 箭杆 + 真实实心填充三角形箭头头；
//!    - `DashedLine` / `GlowLine`：真实虚线段与多层霓虹发光线；
//!    - `Rectangle` / `RoundedBox` / `CircleRing` / `SketchCircle`：抗锯齿对应样式；
//!    - `StepBadge`：实心圆徽章 + 居中清晰数字渲染；
//!    - `Text` / `TextPlain` / `TextBubble` / `TextDashed` / `TextNeon`：经 Win32 GDI
//!      `with_gdi_raster_lock` 双底差分抗锯齿光栅化真实中/英文文字；
//!    - `HandPointer` / `Magnifier`：矢量指示手标与圆框局部放大镜。

use std::ffi::c_void;

use t3k_capture_record::{
    StudioAnnotationItem, StudioAnnotationKind, StudioCameraFrameState, StudioFrameShellLayout,
    resolve_safe_annotation_pixel_rect, safe_clamp_i32,
};
use t3k_graphics::ImageBuf;

#[cfg(windows)]
use crate::modes::gdi_rasterizer::{draw_text_w_nul_safe, with_gdi_raster_lock};

/// 内部像素 Alpha 混合原语（BGRA8 Straight）。
#[inline]
pub(crate) fn blend_px_bgra(dst: &mut [u8], src_b: u8, src_g: u8, src_r: u8, alpha_01: f32) {
    let a = alpha_01.clamp(0.0, 1.0);
    if a <= 0.001 {
        return;
    }
    let inv = 1.0 - a;
    dst[0] = ((src_b as f32) * a + (dst[0] as f32) * inv)
        .round()
        .clamp(0.0, 255.0) as u8;
    dst[1] = ((src_g as f32) * a + (dst[1] as f32) * inv)
        .round()
        .clamp(0.0, 255.0) as u8;
    dst[2] = ((src_r as f32) * a + (dst[2] as f32) * inv)
        .round()
        .clamp(0.0, 255.0) as u8;
    dst[3] = 255;
}

/// 解析 `#RRGGBB` 或 `#RRGGBBAA` 为 BGRA8。
pub(crate) fn parse_hex_bgra(hex: &str, default_bgra: [u8; 4]) -> [u8; 4] {
    let s = hex.trim().trim_start_matches('#');
    if s.len() == 6
        && let (Ok(r), Ok(g), Ok(b)) = (
            u8::from_str_radix(&s[0..2], 16),
            u8::from_str_radix(&s[2..4], 16),
            u8::from_str_radix(&s[4..6], 16),
        )
    {
        return [b, g, r, 255];
    }
    if s.len() == 8
        && let (Ok(r), Ok(g), Ok(b), Ok(a)) = (
            u8::from_str_radix(&s[0..2], 16),
            u8::from_str_radix(&s[2..4], 16),
            u8::from_str_radix(&s[4..6], 16),
            u8::from_str_radix(&s[6..8], 16),
        )
    {
        return [b, g, r, a];
    }
    default_bgra
}

/// 计算点 `(px, py)` 到矩形 `[0..w, 0..h]` 圆角边界的有向距离（负值在内部，正值在外部）。
#[inline]
pub(crate) fn rounded_rect_sdf(px: f32, py: f32, w: f32, h: f32, radius: f32) -> f32 {
    let r = radius.clamp(0.0, (w.min(h) * 0.5).max(0.0));
    let hw = w * 0.5 - r;
    let hh = h * 0.5 - r;
    let qx = (px - w * 0.5).abs() - hw;
    let qy = (py - h * 0.5).abs() - hh;
    let out_dist = qx.max(0.0).hypot(qy.max(0.0));
    let in_dist = qx.max(qy).min(0.0);
    out_dist + in_dist - r
}

/// 计算点到线段的欧氏距离。
#[inline]
pub(crate) fn point_to_segment_dist(px: f32, py: f32, x0: f32, y0: f32, x1: f32, y1: f32) -> f32 {
    let vx = x1 - x0;
    let vy = y1 - y0;
    let len_sq = vx * vx + vy * vy;
    if len_sq <= 1e-6 {
        return (px - x0).hypot(py - y0);
    }
    let t = (((px - x0) * vx + (py - y0) * vy) / len_sq).clamp(0.0, 1.0);
    let cx = x0 + vx * t;
    let cy = y0 + vy * t;
    (px - cx).hypot(py - cy)
}

/// 抗锯齿实心圆绘制（带柔和边缘覆盖）。
pub(crate) fn draw_filled_circle_aa(
    canvas: &mut ImageBuf,
    cx: f32,
    cy: f32,
    radius: f32,
    bgr: [u8; 3],
    max_alpha: f32,
) {
    let r_ceil = (radius + 1.5).ceil() as i32;
    let w = canvas.width() as i32;
    let h = canvas.height() as i32;
    let min_y = (cy.floor() as i32 - r_ceil).max(0);
    let max_y = (cy.ceil() as i32 + r_ceil).min(h - 1);
    let min_x = (cx.floor() as i32 - r_ceil).max(0);
    let max_x = (cx.ceil() as i32 + r_ceil).min(w - 1);
    for py in min_y..=max_y {
        let dy = (py as f32) + 0.5 - cy;
        let row = canvas.row_mut(py as u32);
        for px in min_x..=max_x {
            let dx = (px as f32) + 0.5 - cx;
            let d = dx.hypot(dy);
            let cov = (radius + 0.5 - d).clamp(0.0, 1.0);
            if cov > 0.001 {
                let off = (px as usize) * 4;
                blend_px_bgra(&mut row[off..off + 4], bgr[0], bgr[1], bgr[2], max_alpha * cov);
            }
        }
    }
}

/// 抗锯齿圆环绘制。
pub(crate) fn draw_ring_aa(
    canvas: &mut ImageBuf,
    cx: f32,
    cy: f32,
    radius: f32,
    thickness: f32,
    bgr: [u8; 3],
    max_alpha: f32,
) {
    let half_t = (thickness * 0.5).max(0.6);
    let outer = (radius + half_t + 1.5).ceil() as i32;
    let w = canvas.width() as i32;
    let h = canvas.height() as i32;
    let min_y = (cy.floor() as i32 - outer).max(0);
    let max_y = (cy.ceil() as i32 + outer).min(h - 1);
    let min_x = (cx.floor() as i32 - outer).max(0);
    let max_x = (cx.ceil() as i32 + outer).min(w - 1);
    for py in min_y..=max_y {
        let dy = (py as f32) + 0.5 - cy;
        let row = canvas.row_mut(py as u32);
        for px in min_x..=max_x {
            let dx = (px as f32) + 0.5 - cx;
            let dist_ring = (dx.hypot(dy) - radius).abs();
            let cov = (half_t + 0.6 - dist_ring).clamp(0.0, 1.0);
            if cov > 0.001 {
                let off = (px as usize) * 4;
                blend_px_bgra(&mut row[off..off + 4], bgr[0], bgr[1], bgr[2], max_alpha * cov);
            }
        }
    }
}

/// 抗锯齿 SDF 线段绘制（圆端帽，平滑无串珠锯齿）。
#[allow(clippy::too_many_arguments)]
pub(crate) fn draw_segment_aa(
    canvas: &mut ImageBuf,
    x0: f32,
    y0: f32,
    x1: f32,
    y1: f32,
    thickness: f32,
    bgr: [u8; 3],
    alpha: f32,
) {
    let half_t = (thickness * 0.5).max(0.6);
    let pad = (half_t + 2.0).ceil() as i32;
    let w = canvas.width() as i32;
    let h = canvas.height() as i32;
    let min_x = (x0.min(x1).floor() as i32 - pad).max(0);
    let max_x = (x0.max(x1).ceil() as i32 + pad).min(w - 1);
    let min_y = (y0.min(y1).floor() as i32 - pad).max(0);
    let max_y = (y0.max(y1).ceil() as i32 + pad).min(h - 1);
    for py in min_y..=max_y {
        let fy = (py as f32) + 0.5;
        let row = canvas.row_mut(py as u32);
        for px in min_x..=max_x {
            let fx = (px as f32) + 0.5;
            let d = point_to_segment_dist(fx, fy, x0, y0, x1, y1);
            let cov = (half_t + 0.65 - d).clamp(0.0, 1.0);
            if cov > 0.001 {
                let off = (px as usize) * 4;
                blend_px_bgra(&mut row[off..off + 4], bgr[0], bgr[1], bgr[2], alpha * cov);
            }
        }
    }
}

/// 抗锯齿实心三角形填充（2x2 超采样边缘平滑）。
fn draw_filled_triangle_aa(
    canvas: &mut ImageBuf,
    p0: (f32, f32),
    p1: (f32, f32),
    p2: (f32, f32),
    bgr: [u8; 3],
    alpha: f32,
) {
    let w = canvas.width() as i32;
    let h = canvas.height() as i32;
    let min_x = (p0.0.min(p1.0).min(p2.0).floor() as i32 - 1).max(0);
    let max_x = (p0.0.max(p1.0).max(p2.0).ceil() as i32 + 1).min(w - 1);
    let min_y = (p0.1.min(p1.1).min(p2.1).floor() as i32 - 1).max(0);
    let max_y = (p0.1.max(p1.1).max(p2.1).ceil() as i32 + 1).min(h - 1);

    let edge = |a: (f32, f32), b: (f32, f32), c: (f32, f32)| -> f32 {
        (c.0 - a.0) * (b.1 - a.1) - (c.1 - a.1) * (b.0 - a.0)
    };
    let area = edge(p0, p1, p2);
    if area.abs() < 1e-4 {
        return;
    }
    let sign = if area > 0.0 { 1.0 } else { -1.0 };

    const OFFSETS: [(f32, f32); 4] = [(0.25, 0.25), (0.75, 0.25), (0.25, 0.75), (0.75, 0.75)];
    for py in min_y..=max_y {
        let row = canvas.row_mut(py as u32);
        for px in min_x..=max_x {
            let mut inside = 0u32;
            for &(ox, oy) in &OFFSETS {
                let pt = (px as f32 + ox, py as f32 + oy);
                if edge(p0, p1, pt) * sign >= 0.0
                    && edge(p1, p2, pt) * sign >= 0.0
                    && edge(p2, p0, pt) * sign >= 0.0
                {
                    inside += 1;
                }
            }
            if inside > 0 {
                let cov = (inside as f32) * 0.25;
                let off = (px as usize) * 4;
                blend_px_bgra(&mut row[off..off + 4], bgr[0], bgr[1], bgr[2], alpha * cov);
            }
        }
    }
}

/// 抗锯齿圆角矩形填充与可选描边。
#[allow(clippy::too_many_arguments)]
fn draw_rounded_box_aa(
    canvas: &mut ImageBuf,
    x0: i32,
    y0: i32,
    x1: i32,
    y1: i32,
    radius: f32,
    fill_bgr: Option<([u8; 3], f32)>,
    stroke_bgr: Option<([u8; 3], f32, f32)>,
    dashed: bool,
) {
    let bw = (x1 - x0).max(1) as f32;
    let bh = (y1 - y0).max(1) as f32;
    let w = canvas.width() as i32;
    let h = canvas.height() as i32;
    let pad = stroke_bgr.map_or(2, |(_, sw, _)| sw.ceil() as i32 + 2);
    let min_x = (x0 - pad).max(0);
    let max_x = (x1 + pad).min(w - 1);
    let min_y = (y0 - pad).max(0);
    let max_y = (y1 + pad).min(h - 1);

    for py in min_y..=max_y {
        let ly = (py - y0) as f32 + 0.5;
        let row = canvas.row_mut(py as u32);
        for px in min_x..=max_x {
            let lx = (px - x0) as f32 + 0.5;
            let sdf = rounded_rect_sdf(lx, ly, bw, bh, radius);
            let off = (px as usize) * 4;
            if let Some((fbgr, fa)) = fill_bgr {
                let cov = (0.5 - sdf).clamp(0.0, 1.0);
                if cov > 0.001 {
                    blend_px_bgra(&mut row[off..off + 4], fbgr[0], fbgr[1], fbgr[2], fa * cov);
                }
            }
            if let Some((sbgr, sw, sa)) = stroke_bgr {
                let half_w = (sw * 0.5).max(0.6);
                let dist_border = sdf.abs();
                let cov = (half_w + 0.6 - dist_border).clamp(0.0, 1.0);
                if cov > 0.001 {
                    let keep = if dashed {
                        let peri_coord = ((px + py) / ((sw * 2.4).round() as i32).max(5)) & 1;
                        peri_coord == 0
                    } else {
                        true
                    };
                    if keep {
                        blend_px_bgra(&mut row[off..off + 4], sbgr[0], sbgr[1], sbgr[2], sa * cov);
                    }
                }
            }
        }
    }
}

/// 快速局部多遍可分离盒式模糊（对矩形区域 `[cx0..=cx1, cy0..=cy1]` 原地处理，用于 BlurMask 与背景景深模糊）。
pub(crate) fn box_blur_region_in_place(
    canvas: &mut ImageBuf,
    cx0: u32,
    cy0: u32,
    cx1: u32,
    cy1: u32,
    radius: u32,
    passes: u32,
) {
    if radius == 0 || passes == 0 || cx0 >= cx1 || cy0 >= cy1 {
        return;
    }
    let rw = (cx1 - cx0 + 1) as usize;
    let rh = (cy1 - cy0 + 1) as usize;
    if rw < 2 || rh < 2 {
        return;
    }
    let r = (radius as usize).min(64);
    let mut buf_a = vec![0u8; rw * rh * 4];
    let mut buf_b = vec![0u8; rw * rh * 4];

    for y in 0..rh {
        let srow = canvas.row(cy0 + y as u32);
        let src_start = (cx0 as usize) * 4;
        buf_a[y * rw * 4..(y + 1) * rw * 4].copy_from_slice(&srow[src_start..src_start + rw * 4]);
    }

    for _ in 0..passes {
        // 水平滑动窗口
        for y in 0..rh {
            let s_off = y * rw * 4;
            let d_off = y * rw * 4;
            let mut sum_b = 0u32;
            let mut sum_g = 0u32;
            let mut sum_r = 0u32;
            let win = (r * 2 + 1) as u32;
            for k in -(r as isize)..=(r as isize) {
                let sx = k.clamp(0, (rw - 1) as isize) as usize;
                let p = s_off + sx * 4;
                sum_b += buf_a[p] as u32;
                sum_g += buf_a[p + 1] as u32;
                sum_r += buf_a[p + 2] as u32;
            }
            for x in 0..rw {
                let dp = d_off + x * 4;
                buf_b[dp] = (sum_b / win) as u8;
                buf_b[dp + 1] = (sum_g / win) as u8;
                buf_b[dp + 2] = (sum_r / win) as u8;
                buf_b[dp + 3] = 255;

                let out_x = (x as isize - r as isize).clamp(0, (rw - 1) as isize) as usize;
                let in_x = (x as isize + r as isize + 1).clamp(0, (rw - 1) as isize) as usize;
                let po = s_off + out_x * 4;
                let pi = s_off + in_x * 4;
                sum_b = sum_b + (buf_a[pi] as u32) - (buf_a[po] as u32);
                sum_g = sum_g + (buf_a[pi + 1] as u32) - (buf_a[po + 1] as u32);
                sum_r = sum_r + (buf_a[pi + 2] as u32) - (buf_a[po + 2] as u32);
            }
        }
        // 垂直滑动窗口
        for x in 0..rw {
            let mut sum_b = 0u32;
            let mut sum_g = 0u32;
            let mut sum_r = 0u32;
            let win = (r * 2 + 1) as u32;
            for k in -(r as isize)..=(r as isize) {
                let sy = k.clamp(0, (rh - 1) as isize) as usize;
                let p = (sy * rw + x) * 4;
                sum_b += buf_b[p] as u32;
                sum_g += buf_b[p + 1] as u32;
                sum_r += buf_b[p + 2] as u32;
            }
            for y in 0..rh {
                let dp = (y * rw + x) * 4;
                buf_a[dp] = (sum_b / win) as u8;
                buf_a[dp + 1] = (sum_g / win) as u8;
                buf_a[dp + 2] = (sum_r / win) as u8;
                buf_a[dp + 3] = 255;

                let out_y = (y as isize - r as isize).clamp(0, (rh - 1) as isize) as usize;
                let in_y = (y as isize + r as isize + 1).clamp(0, (rh - 1) as isize) as usize;
                let po = (out_y * rw + x) * 4;
                let pi = (in_y * rw + x) * 4;
                sum_b = sum_b + (buf_b[pi] as u32) - (buf_b[po] as u32);
                sum_g = sum_g + (buf_b[pi + 1] as u32) - (buf_b[po + 1] as u32);
                sum_r = sum_r + (buf_b[pi + 2] as u32) - (buf_b[po + 2] as u32);
            }
        }
    }

    for y in 0..rh {
        let drow = canvas.row_mut(cy0 + y as u32);
        let dst_start = (cx0 as usize) * 4;
        drow[dst_start..dst_start + rw * 4].copy_from_slice(&buf_a[y * rw * 4..(y + 1) * rw * 4]);
    }
}

/// 通过 Win32 GDI 在纯黑背景上绘制纯白文字以提取精准 8-bit 抗锯齿字形蒙版（支持中文/英文/数字）。
#[cfg(windows)]
fn rasterize_text_alpha_mask_gdi(
    text: &str,
    box_w: u32,
    box_h: u32,
    font_px: i32,
    bold: bool,
    single_line_center: bool,
) -> Option<Vec<u8>> {
    use windows::Win32::Foundation::{COLORREF, RECT};
    use windows::Win32::Graphics::Gdi::{
        ANTIALIASED_QUALITY, BI_RGB, BITMAPINFO, BITMAPINFOHEADER, CLIP_DEFAULT_PRECIS,
        CreateCompatibleDC, CreateDIBSection, CreateFontW, CreateSolidBrush, DEFAULT_CHARSET,
        DEFAULT_PITCH, DIB_RGB_COLORS, DT_CENTER, DT_END_ELLIPSIS, DT_NOPREFIX, DT_SINGLELINE,
        DT_VCENTER, DT_WORDBREAK, DeleteDC, DeleteObject, FF_SWISS, FillRect, GdiFlush, HBITMAP,
        HGDIOBJ, OUT_TT_PRECIS, SelectObject, SetBkMode, SetTextColor, TRANSPARENT,
    };

    if text.trim().is_empty() || box_w == 0 || box_h == 0 {
        return None;
    }

    with_gdi_raster_lock(|| {
        let hdc = unsafe { CreateCompatibleDC(None) };
        if hdc.is_invalid() {
            return None;
        }
        let bmi = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER {
                biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: box_w as i32,
                biHeight: -(box_h as i32),
                biPlanes: 1,
                biBitCount: 32,
                biCompression: BI_RGB.0,
                ..Default::default()
            },
            bmiColors: [Default::default()],
        };
        let mut bits_ptr: *mut c_void = std::ptr::null_mut();
        let Ok(hbm): Result<HBITMAP, _> = (unsafe {
            CreateDIBSection(Some(hdc), &bmi, DIB_RGB_COLORS, &mut bits_ptr, None, 0)
        }) else {
            unsafe {
                let _ = DeleteDC(hdc);
            }
            return None;
        };
        if hbm.is_invalid() || bits_ptr.is_null() {
            unsafe {
                if !hbm.is_invalid() {
                    let _ = DeleteObject(HGDIOBJ(hbm.0));
                }
                let _ = DeleteDC(hdc);
            }
            return None;
        }

        let prev_bm = unsafe { SelectObject(hdc, HGDIOBJ(hbm.0)) };
        let bg_brush = unsafe { CreateSolidBrush(COLORREF(0x0000_0000)) };
        let full_rc = RECT {
            left: 0,
            top: 0,
            right: box_w as i32,
            bottom: box_h as i32,
        };
        unsafe {
            let _ = FillRect(hdc, &full_rc, bg_brush);
            let _ = DeleteObject(HGDIOBJ(bg_brush.0));
        }

        let face = if text.chars().any(|c| ('\u{4E00}'..='\u{9FFF}').contains(&c)) {
            "Microsoft YaHei UI"
        } else {
            "Segoe UI"
        };
        let mut face_buf = [0u16; 32];
        for (dst, src) in face_buf.iter_mut().zip(face.encode_utf16().take(31)) {
            *dst = src;
        }
        let hfont = unsafe {
            CreateFontW(
                -font_px.clamp(9, 72),
                0,
                0,
                0,
                if bold { 700 } else { 500 },
                0,
                0,
                0,
                DEFAULT_CHARSET,
                OUT_TT_PRECIS,
                CLIP_DEFAULT_PRECIS,
                ANTIALIASED_QUALITY,
                (FF_SWISS.0 | DEFAULT_PITCH.0) as u32,
                windows::core::PCWSTR(face_buf.as_ptr()),
            )
        };
        let prev_font = unsafe { SelectObject(hdc, HGDIOBJ(hfont.0)) };
        unsafe {
            SetBkMode(hdc, TRANSPARENT);
            SetTextColor(hdc, COLORREF(0x00FF_FFFF));
        }

        let mut draw_rc = RECT {
            left: 2,
            top: 1,
            right: (box_w as i32 - 2).max(3),
            bottom: (box_h as i32 - 1).max(2),
        };
        let fmt = if single_line_center {
            DT_CENTER | DT_VCENTER | DT_SINGLELINE | DT_NOPREFIX
        } else {
            DT_CENTER | DT_WORDBREAK | DT_END_ELLIPSIS | DT_NOPREFIX
        };
        unsafe {
            draw_text_w_nul_safe(hdc, text, &mut draw_rc, fmt);
            let _ = GdiFlush();
        }

        let pixel_count = (box_w as usize) * (box_h as usize);
        let raw = unsafe { std::slice::from_raw_parts(bits_ptr.cast::<u8>(), pixel_count * 4) };
        let mut mask = Vec::with_capacity(pixel_count);
        for px in raw.as_chunks::<4>().0 {
            // 白字画在纯黑底上，灰度亮度即精准抗锯齿覆盖率
            let lum = ((px[0] as u16 + px[1] as u16 * 2 + px[2] as u16) / 4) as u8;
            mask.push(lum);
        }

        unsafe {
            let _ = SelectObject(hdc, prev_font);
            let _ = DeleteObject(HGDIOBJ(hfont.0));
            let _ = SelectObject(hdc, prev_bm);
            let _ = DeleteObject(HGDIOBJ(hbm.0));
            let _ = DeleteDC(hdc);
        }
        Some(mask)
    })
}

#[cfg(not(windows))]
fn rasterize_text_alpha_mask_gdi(
    _text: &str,
    _box_w: u32,
    _box_h: u32,
    _font_px: i32,
    _bold: bool,
    _single_line_center: bool,
) -> Option<Vec<u8>> {
    None
}

/// 将光栅化文字蒙版合成到画布（支持柔和暗色投影与主文字颜色）。
#[allow(clippy::too_many_arguments)]
pub(crate) fn blit_text_mask_onto_canvas(
    canvas: &mut ImageBuf,
    mask: &[u8],
    mask_w: u32,
    mask_h: u32,
    dst_x: i32,
    dst_y: i32,
    text_bgr: [u8; 3],
    alpha: f32,
    with_shadow: bool,
) {
    let cw = canvas.width() as i32;
    let ch = canvas.height() as i32;
    let mw = mask_w as usize;

    if with_shadow {
        for y in 0..mask_h as i32 {
            let py = dst_y + y + 1;
            if py < 0 || py >= ch {
                continue;
            }
            let row = canvas.row_mut(py as u32);
            for x in 0..mask_w as i32 {
                let px = dst_x + x + 1;
                if px < 0 || px >= cw {
                    continue;
                }
                let m = mask[(y as usize) * mw + (x as usize)];
                if m > 4 {
                    let a = (m as f32 / 255.0) * alpha * 0.55;
                    let off = (px as usize) * 4;
                    blend_px_bgra(&mut row[off..off + 4], 12, 12, 16, a);
                }
            }
        }
    }

    for y in 0..mask_h as i32 {
        let py = dst_y + y;
        if py < 0 || py >= ch {
            continue;
        }
        let row = canvas.row_mut(py as u32);
        for x in 0..mask_w as i32 {
            let px = dst_x + x;
            if px < 0 || px >= cw {
                continue;
            }
            let m = mask[(y as usize) * mw + (x as usize)];
            if m > 4 {
                let a = (m as f32 / 255.0) * alpha;
                let off = (px as usize) * 4;
                blend_px_bgra(&mut row[off..off + 4], text_bgr[0], text_bgr[1], text_bgr[2], a);
            }
        }
    }
}

/// 绘制实心矢量箭头（抗锯齿箭杆 + 实心三角形箭头头，箭杆精准止于箭头底边防穿尖）。
#[allow(clippy::too_many_arguments)]
fn draw_vector_arrow(
    canvas: &mut ImageBuf,
    x0: f32,
    y0: f32,
    x1: f32,
    y1: f32,
    thickness: f32,
    bgr: [u8; 3],
    alpha: f32,
    bold: bool,
) {
    let dx = x1 - x0;
    let dy = y1 - y0;
    let len = dx.hypot(dy);
    if len < 2.0 {
        return;
    }
    let ux = dx / len;
    let uy = dy / len;
    let px = -uy;
    let py = ux;

    let eff_thick = if bold {
        (thickness * 1.65).clamp(4.0, 16.0)
    } else {
        thickness.clamp(2.0, 10.0)
    };
    let head_len = (eff_thick * if bold { 3.4 } else { 3.8 }).clamp(10.0, len * 0.48);
    let head_half_w = head_len * if bold { 0.62 } else { 0.52 };

    let base_x = x1 - ux * head_len * 0.85;
    let base_y = y1 - uy * head_len * 0.85;

    // 轻微暗底投影提升对比度
    draw_segment_aa(
        canvas,
        x0 + 1.0,
        y0 + 1.5,
        base_x + 1.0,
        base_y + 1.5,
        eff_thick + 1.0,
        [16, 16, 20],
        alpha * 0.30,
    );
    draw_segment_aa(canvas, x0, y0, base_x, base_y, eff_thick, bgr, alpha);

    let tip = (x1, y1);
    let wing_l = (
        x1 - ux * head_len + px * head_half_w,
        y1 - uy * head_len + py * head_half_w,
    );
    let wing_r = (
        x1 - ux * head_len - px * head_half_w,
        y1 - uy * head_len - py * head_half_w,
    );
    draw_filled_triangle_aa(
        canvas,
        (tip.0 + 1.0, tip.1 + 1.5),
        (wing_l.0 + 1.0, wing_l.1 + 1.5),
        (wing_r.0 + 1.0, wing_r.1 + 1.5),
        [16, 16, 20],
        alpha * 0.28,
    );
    draw_filled_triangle_aa(canvas, tip, wing_l, wing_r, bgr, alpha);
}

/// 绘制真实虚线。
#[allow(clippy::too_many_arguments)]
fn draw_dashed_line(
    canvas: &mut ImageBuf,
    x0: f32,
    y0: f32,
    x1: f32,
    y1: f32,
    thickness: f32,
    bgr: [u8; 3],
    alpha: f32,
) {
    let dx = x1 - x0;
    let dy = y1 - y0;
    let total_len = dx.hypot(dy);
    if total_len < 1.0 {
        return;
    }
    let ux = dx / total_len;
    let uy = dy / total_len;
    let dash_len = (thickness * 3.2).clamp(8.0, 26.0);
    let gap_len = (thickness * 2.1).clamp(5.0, 18.0);
    let mut dist = 0.0_f32;
    while dist < total_len {
        let seg_end = (dist + dash_len).min(total_len);
        draw_segment_aa(
            canvas,
            x0 + ux * dist,
            y0 + uy * dist,
            x0 + ux * seg_end,
            y0 + uy * seg_end,
            thickness,
            bgr,
            alpha,
        );
        dist += dash_len + gap_len;
    }
}

/// 绘制手绘有机风格椭圆圈（SketchCircle）。
#[allow(clippy::too_many_arguments)]
fn draw_sketch_circle(
    canvas: &mut ImageBuf,
    cx: f32,
    cy: f32,
    rx: f32,
    ry: f32,
    thickness: f32,
    bgr: [u8; 3],
    alpha: f32,
) {
    let segs = 54usize;
    let total_angle = std::f32::consts::TAU * 1.12;
    let mut prev: Option<(f32, f32)> = None;
    for i in 0..=segs {
        let t = (i as f32) / (segs as f32);
        let a = t * total_angle - 0.35;
        let wobble_x = 1.0 + 0.055 * (a * 3.0 + 0.7).sin() + 0.025 * (a * 5.0).cos();
        let wobble_y = 1.0 + 0.05 * (a * 2.0 - 0.4).cos() + 0.02 * t;
        let px = cx + rx * wobble_x * a.cos();
        let py = cy + ry * wobble_y * a.sin();
        if let Some((px0, py0)) = prev {
            draw_segment_aa(canvas, px0, py0, px, py, thickness, bgr, alpha);
        }
        prev = Some((px, py));
    }
}

/// 在当前摄像机视口内绘制单条演播室标注（支持所有 18 种 `StudioAnnotationKind`）。
#[allow(clippy::too_many_arguments)]
pub(crate) fn draw_studio_annotation(
    canvas: &mut ImageBuf,
    ann: &StudioAnnotationItem,
    auto_step_index: usize,
    pts_ms: i64,
    layout: &StudioFrameShellLayout,
    cam: &StudioCameraFrameState,
    src_w: u32,
    src_h: u32,
) {
    if !ann.enabled || pts_ms < ann.start_ms || pts_ms > ann.end_ms {
        return;
    }

    // 出场/退场平滑透明度包络（120ms，短于 240ms 的标注自动缩短避免削弱主视觉）
    let span = (ann.end_ms - ann.start_ms).max(1) as f32;
    let fade_ms = (span * 0.2).clamp(1.0, 120.0);
    let in_t = ((pts_ms - ann.start_ms) as f32 / fade_ms).clamp(0.0, 1.0);
    let out_t = ((ann.end_ms - pts_ms) as f32 / fade_ms).clamp(0.0, 1.0);
    let anim_alpha = in_t.min(out_t).clamp(0.15, 1.0);

    let bgra = parse_hex_bgra(&ann.color_hex, [68, 68, 239, 255]);
    let bgr = [bgra[0], bgra[1], bgra[2]];
    let base_alpha = (bgra[3] as f32 / 255.0) * anim_alpha;

    // 归一化源坐标 -> 当前缩放裁剪视口坐标
    let map_xf = |nx: f32| -> f32 {
        let sx = nx.clamp(0.0, 1.0) * (src_w as f32);
        let u = (sx - cam.crop_x) / cam.crop_w.max(1.0);
        (layout.pad_x as f32) + u * (layout.inner_w as f32)
    };
    let map_yf = |ny: f32| -> f32 {
        let sy = ny.clamp(0.0, 1.0) * (src_h as f32);
        let v = (sy - cam.crop_y) / cam.crop_h.max(1.0);
        (layout.pad_y as f32) + v * (layout.inner_h as f32)
    };

    let (x0, y0, x1, y1) = if (cam.zoom - 1.0).abs() <= 0.01 {
        let (rx0, ry0, rx1, ry1) =
            resolve_safe_annotation_pixel_rect(ann, layout.inner_w, layout.inner_h);
        (
            layout.pad_x as i32 + rx0,
            layout.pad_y as i32 + ry0,
            layout.pad_x as i32 + rx1,
            layout.pad_y as i32 + ry1,
        )
    } else {
        let ax0 = map_xf(ann.x0).round() as i32;
        let ay0 = map_yf(ann.y0).round() as i32;
        let ax1 = map_xf(ann.x1).round() as i32;
        let ay1 = map_yf(ann.y1).round() as i32;
        (ax0.min(ax1), ay0.min(ay1), ax0.max(ax1), ay0.max(ay1))
    };

    let min_x = layout.pad_x as i32;
    let min_y = layout.pad_y as i32;
    let max_x = (layout.pad_x + layout.inner_w).saturating_sub(1) as i32;
    let max_y = (layout.pad_y + layout.inner_h).saturating_sub(1) as i32;
    let cx0 = safe_clamp_i32(x0, min_x, max_x);
    let cy0 = safe_clamp_i32(y0, min_y, max_y);
    let cx1 = safe_clamp_i32(x1, min_x, max_x);
    let cy1 = safe_clamp_i32(y1, min_y, max_y);

    let dpi_scale = ((layout.inner_h as f32) / 720.0).clamp(0.55, 2.5);
    let stroke = (ann.stroke_width * dpi_scale).clamp(1.5, 14.0);

    match ann.kind {
        StudioAnnotationKind::BlurMask => {
            if cx0 >= cx1 || cy0 >= cy1 {
                return;
            }
            // 先执行真实区域马赛克均值采样（绝非单点或纯灰块），再叠加 2 遍盒式模糊柔化过渡
            let block = (((cx1 - cx0).min(cy1 - cy0) / 8).clamp(5, 14)) as i32;
            let mut y = cy0;
            while y <= cy1 {
                let by_end = (y + block).min(cy1 + 1);
                let mut x = cx0;
                while x <= cx1 {
                    let bx_end = (x + block).min(cx1 + 1);
                    let mut sb = 0u64;
                    let mut sg = 0u64;
                    let mut sr = 0u64;
                    let mut cnt = 0u64;
                    for yy in y..by_end {
                        let row = canvas.row(yy as u32);
                        for xx in x..bx_end {
                            let off = (xx as usize) * 4;
                            sb += row[off] as u64;
                            sg += row[off + 1] as u64;
                            sr += row[off + 2] as u64;
                            cnt += 1;
                        }
                    }
                    if let Some(ab) = sb.checked_div(cnt) {
                        let ab = ab as u8;
                        let ag = (sg / cnt) as u8;
                        let ar = (sr / cnt) as u8;
                        for yy in y..by_end {
                            let row = canvas.row_mut(yy as u32);
                            for xx in x..bx_end {
                                let off = (xx as usize) * 4;
                                row[off] = ab;
                                row[off + 1] = ag;
                                row[off + 2] = ar;
                                row[off + 3] = 255;
                            }
                        }
                    }
                    x += block;
                }
                y += block;
            }
            let blur_r = ((block as u32) / 2).clamp(2, 8);
            box_blur_region_in_place(canvas, cx0 as u32, cy0 as u32, cx1 as u32, cy1 as u32, blur_r, 2);
        }
        StudioAnnotationKind::Spotlight => {
            if cx0 >= cx1 || cy0 >= cy1 {
                return;
            }
            // 周边柔暗角 + 选区内部 100% 透亮，圆角过渡边缘
            let bw = (cx1 - cx0).max(1) as f32;
            let bh = (cy1 - cy0).max(1) as f32;
            let rad = (bw.min(bh) * 0.14).clamp(4.0, 20.0);
            let feather = (rad * 0.7).clamp(4.0, 14.0);
            let dim_strength = 0.58 * base_alpha;
            for py in min_y..=max_y {
                let ly = (py - cy0) as f32 + 0.5;
                let row = canvas.row_mut(py as u32);
                for px in min_x..=max_x {
                    let lx = (px - cx0) as f32 + 0.5;
                    let sdf = rounded_rect_sdf(lx, ly, bw, bh, rad);
                    if sdf > 0.0 {
                        let t = (sdf / feather).clamp(0.0, 1.0);
                        let a = t * dim_strength;
                        let off = (px as usize) * 4;
                        blend_px_bgra(&mut row[off..off + 4], 8, 8, 12, a);
                    }
                }
            }
            // 轻微高光描边凸显聚光区域
            draw_rounded_box_aa(
                canvas,
                cx0,
                cy0,
                cx1,
                cy1,
                rad,
                None,
                Some(([255, 255, 255], (stroke * 0.65).clamp(1.2, 3.0), 0.55 * base_alpha)),
                false,
            );
        }
        StudioAnnotationKind::Arrow => {
            let sx = map_xf(ann.x0).clamp(min_x as f32, max_x as f32);
            let sy = map_yf(ann.y0).clamp(min_y as f32, max_y as f32);
            let ex = map_xf(ann.x1).clamp(min_x as f32, max_x as f32);
            let ey = map_yf(ann.y1).clamp(min_y as f32, max_y as f32);
            draw_vector_arrow(canvas, sx, sy, ex, ey, stroke, bgr, base_alpha, false);
        }
        StudioAnnotationKind::BoldArrow => {
            let sx = map_xf(ann.x0).clamp(min_x as f32, max_x as f32);
            let sy = map_yf(ann.y0).clamp(min_y as f32, max_y as f32);
            let ex = map_xf(ann.x1).clamp(min_x as f32, max_x as f32);
            let ey = map_yf(ann.y1).clamp(min_y as f32, max_y as f32);
            draw_vector_arrow(canvas, sx, sy, ex, ey, stroke, bgr, base_alpha, true);
        }
        StudioAnnotationKind::DashedLine => {
            let sx = map_xf(ann.x0).clamp(min_x as f32, max_x as f32);
            let sy = map_yf(ann.y0).clamp(min_y as f32, max_y as f32);
            let ex = map_xf(ann.x1).clamp(min_x as f32, max_x as f32);
            let ey = map_yf(ann.y1).clamp(min_y as f32, max_y as f32);
            draw_dashed_line(canvas, sx, sy, ex, ey, stroke, bgr, base_alpha);
        }
        StudioAnnotationKind::GlowLine => {
            let sx = map_xf(ann.x0).clamp(min_x as f32, max_x as f32);
            let sy = map_yf(ann.y0).clamp(min_y as f32, max_y as f32);
            let ex = map_xf(ann.x1).clamp(min_x as f32, max_x as f32);
            let ey = map_yf(ann.y1).clamp(min_y as f32, max_y as f32);
            draw_segment_aa(canvas, sx, sy, ex, ey, stroke * 3.2, bgr, base_alpha * 0.22);
            draw_segment_aa(canvas, sx, sy, ex, ey, stroke * 1.9, bgr, base_alpha * 0.45);
            draw_segment_aa(canvas, sx, sy, ex, ey, stroke, [255, 255, 255], base_alpha * 0.92);
        }
        StudioAnnotationKind::Rectangle => {
            if cx0 >= cx1 || cy0 >= cy1 {
                return;
            }
            draw_rounded_box_aa(
                canvas,
                cx0,
                cy0,
                cx1,
                cy1,
                0.0,
                None,
                Some((bgr, stroke, base_alpha)),
                false,
            );
        }
        StudioAnnotationKind::RoundedBox => {
            if cx0 >= cx1 || cy0 >= cy1 {
                return;
            }
            let rad = (((cx1 - cx0).min(cy1 - cy0) as f32) * 0.18).clamp(4.0, 22.0);
            draw_rounded_box_aa(
                canvas,
                cx0,
                cy0,
                cx1,
                cy1,
                rad,
                Some((bgr, base_alpha * 0.12)),
                Some((bgr, stroke, base_alpha)),
                false,
            );
        }
        StudioAnnotationKind::CircleRing => {
            if cx0 >= cx1 || cy0 >= cy1 {
                return;
            }
            let rcx = ((cx0 + cx1) as f32) * 0.5;
            let rcy = ((cy0 + cy1) as f32) * 0.5;
            let rad = (((cx1 - cx0).min(cy1 - cy0)) as f32 * 0.5).max(3.0);
            draw_ring_aa(canvas, rcx, rcy, rad, stroke, bgr, base_alpha);
        }
        StudioAnnotationKind::SketchCircle => {
            if cx0 >= cx1 || cy0 >= cy1 {
                return;
            }
            let rcx = ((cx0 + cx1) as f32) * 0.5;
            let rcy = ((cy0 + cy1) as f32) * 0.5;
            let rx = (((cx1 - cx0) as f32) * 0.5).max(4.0);
            let ry = (((cy1 - cy0) as f32) * 0.5).max(4.0);
            draw_sketch_circle(canvas, rcx, rcy, rx, ry, stroke, bgr, base_alpha);
        }
        StudioAnnotationKind::StepBadge => {
            let rcx = ((cx0 + cx1) as f32) * 0.5;
            let rcy = ((cy0 + cy1) as f32) * 0.5;
            let box_r = (((cx1 - cx0).min(cy1 - cy0)) as f32 * 0.5).max(0.0);
            let rad = box_r.clamp((13.0 * dpi_scale).clamp(9.0, 24.0), 34.0);
            // 柔和阴影 + 白色描边 + 实心徽章底
            draw_filled_circle_aa(canvas, rcx + 1.0, rcy + 2.0, rad + 1.5, [12, 12, 18], base_alpha * 0.35);
            draw_filled_circle_aa(canvas, rcx, rcy, rad + 1.8, [255, 255, 255], base_alpha * 0.95);
            draw_filled_circle_aa(canvas, rcx, rcy, rad, bgr, base_alpha);

            let label = if ann.text.trim().is_empty() {
                auto_step_index.max(1).to_string()
            } else {
                ann.text.trim().to_string()
            };
            let box_side = ((rad * 1.9).round() as u32).max(12);
            let font_px = ((rad * 1.15).round() as i32).clamp(10, 42);
            if let Some(mask) =
                rasterize_text_alpha_mask_gdi(&label, box_side, box_side, font_px, true, true)
            {
                let dx = (rcx - (box_side as f32) * 0.5).round() as i32;
                let dy = (rcy - (box_side as f32) * 0.5).round() as i32;
                blit_text_mask_onto_canvas(
                    canvas,
                    &mask,
                    box_side,
                    box_side,
                    dx,
                    dy,
                    [255, 255, 255],
                    base_alpha,
                    false,
                );
            }
        }
        StudioAnnotationKind::Text
        | StudioAnnotationKind::TextPlain
        | StudioAnnotationKind::TextBubble
        | StudioAnnotationKind::TextDashed
        | StudioAnnotationKind::TextNeon => {
            draw_text_callout_annotation(
                canvas,
                ann,
                cx0,
                cy0,
                cx1,
                cy1,
                bgr,
                stroke,
                base_alpha,
                dpi_scale,
            );
        }
        StudioAnnotationKind::HandPointer => {
            let sx = map_xf(ann.x0).clamp(min_x as f32, max_x as f32);
            let sy = map_yf(ann.y0).clamp(min_y as f32, max_y as f32);
            let ex = map_xf(ann.x1).clamp(min_x as f32, max_x as f32);
            let ey = map_yf(ann.y1).clamp(min_y as f32, max_y as f32);
            draw_vector_arrow(canvas, sx, sy, ex, ey, stroke * 1.2, bgr, base_alpha, true);
            draw_ring_aa(canvas, ex, ey, 9.0 * dpi_scale, 2.2, [255, 255, 255], base_alpha * 0.9);
        }
        StudioAnnotationKind::Magnifier => {
            if cx0 >= cx1 || cy0 >= cy1 {
                return;
            }
            let rcx = ((cx0 + cx1) as f32) * 0.5;
            let rcy = ((cy0 + cy1) as f32) * 0.5;
            let rad = (((cx1 - cx0).min(cy1 - cy0)) as f32 * 0.5).clamp(12.0, 180.0);
            draw_magnifier_lens(canvas, rcx, rcy, rad, 1.75, bgr, stroke, base_alpha);
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn draw_text_callout_annotation(
    canvas: &mut ImageBuf,
    ann: &StudioAnnotationItem,
    cx0: i32,
    cy0: i32,
    cx1: i32,
    cy1: i32,
    bgr: [u8; 3],
    stroke: f32,
    alpha: f32,
    dpi_scale: f32,
) {
    let bw = (cx1 - cx0).max(36);
    let bh = (cy1 - cy0).max(22);
    let bx1 = (cx0 + bw).min(canvas.width().saturating_sub(1) as i32);
    let by1 = (cy0 + bh).min(canvas.height().saturating_sub(1) as i32);
    let eff_w = (bx1 - cx0).max(12) as u32;
    let eff_h = (by1 - cy0).max(12) as u32;
    let rad = ((eff_h as f32) * 0.24).clamp(4.0, 14.0);

    match ann.kind {
        StudioAnnotationKind::TextPlain => {
            // 无框纯文字：仅渲染带暗色投影的高清晰文字
        }
        StudioAnnotationKind::TextBubble => {
            draw_rounded_box_aa(
                canvas,
                cx0,
                cy0,
                bx1,
                by1,
                rad,
                Some(([28, 24, 22], alpha * 0.86)),
                Some((bgr, (stroke * 0.85).clamp(1.5, 4.0), alpha)),
                false,
            );
            // 底部小尖角
            let tip_x = (cx0 + bx1) as f32 * 0.5;
            let tail_h = (8.0 * dpi_scale).clamp(5.0, 14.0);
            draw_filled_triangle_aa(
                canvas,
                (tip_x - tail_h * 0.7, by1 as f32 - 1.0),
                (tip_x + tail_h * 0.7, by1 as f32 - 1.0),
                (tip_x, (by1 as f32 + tail_h).min(canvas.height().saturating_sub(1) as f32)),
                bgr,
                alpha * 0.92,
            );
        }
        StudioAnnotationKind::TextDashed => {
            draw_rounded_box_aa(
                canvas,
                cx0,
                cy0,
                bx1,
                by1,
                rad,
                Some(([26, 22, 20], alpha * 0.76)),
                Some((bgr, (stroke * 0.8).clamp(1.5, 4.0), alpha)),
                true,
            );
        }
        StudioAnnotationKind::TextNeon => {
            // 多层霓虹发光外框
            draw_rounded_box_aa(
                canvas,
                cx0,
                cy0,
                bx1,
                by1,
                rad,
                None,
                Some((bgr, (stroke * 2.8).clamp(5.0, 14.0), alpha * 0.25)),
                false,
            );
            draw_rounded_box_aa(
                canvas,
                cx0,
                cy0,
                bx1,
                by1,
                rad,
                Some(([22, 16, 18], alpha * 0.88)),
                Some((bgr, (stroke * 1.1).clamp(2.0, 5.0), alpha * 0.96)),
                false,
            );
        }
        _ => {
            // StudioAnnotationKind::Text 默认高级胶囊标签框
            draw_rounded_box_aa(
                canvas,
                cx0,
                cy0,
                bx1,
                by1,
                rad,
                Some(([30, 26, 24], alpha * 0.84)),
                Some((bgr, (stroke * 0.8).clamp(1.5, 4.0), alpha)),
                false,
            );
        }
    }

    let label = ann.text.trim();
    if label.is_empty() {
        return;
    }

    let pad_x = ((eff_w as f32) * 0.08).round().clamp(3.0, 12.0) as u32;
    let pad_y = ((eff_h as f32) * 0.10).round().clamp(2.0, 8.0) as u32;
    let text_w = eff_w.saturating_sub(pad_x * 2).max(8);
    let text_h = eff_h.saturating_sub(pad_y * 2).max(10);
    let single_line = !label.contains('\n') && text_h <= 42;
    let font_px = if single_line {
        ((text_h as f32) * 0.72).round() as i32
    } else {
        ((16.0 * dpi_scale).round() as i32).min((text_h as i32) / 2).max(11)
    };
    let text_bgr = if ann.kind == StudioAnnotationKind::TextPlain {
        bgr
    } else {
        [255, 255, 255]
    };

    if let Some(mask) =
        rasterize_text_alpha_mask_gdi(label, text_w, text_h, font_px.clamp(10, 48), true, single_line)
    {
        blit_text_mask_onto_canvas(
            canvas,
            &mask,
            text_w,
            text_h,
            cx0 + pad_x as i32,
            cy0 + pad_y as i32,
            text_bgr,
            alpha,
            true,
        );
    }
}

/// 圆形局部放大镜标注渲染。
#[allow(clippy::too_many_arguments)]
fn draw_magnifier_lens(
    canvas: &mut ImageBuf,
    cx: f32,
    cy: f32,
    radius: f32,
    zoom: f32,
    border_bgr: [u8; 3],
    stroke: f32,
    alpha: f32,
) {
    let w = canvas.width() as i32;
    let h = canvas.height() as i32;
    let r_ceil = (radius + 2.0).ceil() as i32;
    let min_x = (cx.floor() as i32 - r_ceil).max(0);
    let max_x = (cx.ceil() as i32 + r_ceil).min(w - 1);
    let min_y = (cy.floor() as i32 - r_ceil).max(0);
    let max_y = (cy.ceil() as i32 + r_ceil).min(h - 1);
    if min_x >= max_x || min_y >= max_y {
        return;
    }

    let snapshot = canvas.clone();
    let inv_zoom = 1.0 / zoom.max(1.1);
    for py in min_y..=max_y {
        let dy = (py as f32) + 0.5 - cy;
        let row = canvas.row_mut(py as u32);
        for px in min_x..=max_x {
            let dx = (px as f32) + 0.5 - cx;
            let d = dx.hypot(dy);
            let cov = (radius + 0.5 - d).clamp(0.0, 1.0);
            if cov <= 0.001 {
                continue;
            }
            let sx = (cx + dx * inv_zoom).clamp(0.0, (w - 1) as f32);
            let sy = (cy + dy * inv_zoom).clamp(0.0, (h - 1) as f32);
            let sx0 = sx.floor() as u32;
            let sy0 = sy.floor() as u32;
            let sx1 = (sx0 + 1).min((w - 1) as u32);
            let sy1 = (sy0 + 1).min((h - 1) as u32);
            let fx = sx - sx0 as f32;
            let fy = sy - sy0 as f32;

            let r0 = snapshot.row(sy0);
            let r1 = snapshot.row(sy1);
            let p00 = &r0[(sx0 as usize) * 4..(sx0 as usize) * 4 + 4];
            let p10 = &r0[(sx1 as usize) * 4..(sx1 as usize) * 4 + 4];
            let p01 = &r1[(sx0 as usize) * 4..(sx0 as usize) * 4 + 4];
            let p11 = &r1[(sx1 as usize) * 4..(sx1 as usize) * 4 + 4];

            let b = ((p00[0] as f32 * (1.0 - fx) + p10[0] as f32 * fx) * (1.0 - fy)
                + (p01[0] as f32 * (1.0 - fx) + p11[0] as f32 * fx) * fy)
                .round()
                .clamp(0.0, 255.0) as u8;
            let g = ((p00[1] as f32 * (1.0 - fx) + p10[1] as f32 * fx) * (1.0 - fy)
                + (p01[1] as f32 * (1.0 - fx) + p11[1] as f32 * fx) * fy)
                .round()
                .clamp(0.0, 255.0) as u8;
            let r = ((p00[2] as f32 * (1.0 - fx) + p10[2] as f32 * fx) * (1.0 - fy)
                + (p01[2] as f32 * (1.0 - fx) + p11[2] as f32 * fx) * fy)
                .round()
                .clamp(0.0, 255.0) as u8;

            let off = (px as usize) * 4;
            blend_px_bgra(&mut row[off..off + 4], b, g, r, cov * alpha);
        }
    }
    draw_ring_aa(canvas, cx, cy, radius, stroke, border_bgr, alpha);
}

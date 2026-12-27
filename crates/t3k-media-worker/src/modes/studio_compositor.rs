//! 演播室导出高质量合成管线（背景预设、圆角裁剪、阴影边框、聚焦压暗、鼠标与点击波纹、标注与水印）。

use std::path::Path;

use t3k_capture_markup::{
    WatermarkConfig, WatermarkContext, WatermarkMode, WatermarkRenderer, decode_png_bytes_to_bgra,
};
use t3k_capture_record::{
    StudioAnnotationItem, StudioAnnotationKind, StudioClickEvent, StudioCursorKind,
    StudioEvaluatedFrame, StudioRenderConfig, resolve_safe_annotation_pixel_rect,
    resolve_safe_frame_shell_layout, resolve_safe_studio_crop_rect, safe_clamp_f32,
    safe_clamp_i32,
};
use t3k_graphics::{ImageBuf, PixelFormat};

/// 解析 `#RRGGBB` 或 `#RRGGBBAA` 为 BGRA8；解析失败返回默认色。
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

fn lerp_u8(a: u8, b: u8, t: f32) -> u8 {
    let clamped = t.clamp(0.0, 1.0);
    ((a as f32) + ((b as f32) - (a as f32)) * clamped)
        .round()
        .clamp(0.0, 255.0) as u8
}

#[inline]
fn blend_px(dst: &mut [u8], src_b: u8, src_g: u8, src_r: u8, alpha_01: f32) {
    let a = alpha_01.clamp(0.0, 1.0);
    if a <= 0.001 {
        return;
    }
    let inv = 1.0 - a;
    dst[0] = ((src_b as f32) * a + (dst[0] as f32) * inv).round().clamp(0.0, 255.0) as u8;
    dst[1] = ((src_g as f32) * a + (dst[1] as f32) * inv).round().clamp(0.0, 255.0) as u8;
    dst[2] = ((src_r as f32) * a + (dst[2] as f32) * inv).round().clamp(0.0, 255.0) as u8;
    dst[3] = 255;
}

/// 生成或缩放缓存背景图像。
pub(crate) fn build_studio_background_canvas(
    canvas_w: u32,
    canvas_h: u32,
    config: &StudioRenderConfig,
    custom_bg: Option<&ImageBuf>,
) -> Option<ImageBuf> {
    let mut canvas = ImageBuf::new_zeroed(canvas_w, canvas_h, PixelFormat::Bgra8Straight)?;
    if let Some(bg) = custom_bg
        && bg.width() > 0
        && bg.height() > 0
    {
        let bw = bg.width();
        let bh = bg.height();
        let bpp = bg.format().bytes_per_pixel();
        if bpp == 3 || bpp == 4 {
            for y in 0..canvas_h {
                let sy = ((y as u64) * (bh as u64) / (canvas_h.max(1) as u64))
                    .min((bh - 1) as u64) as u32;
                let srow = bg.row(sy);
                let drow = canvas.row_mut(y);
                for x in 0..canvas_w {
                    let sx = ((x as u64) * (bw as u64) / (canvas_w.max(1) as u64))
                        .min((bw - 1) as u64) as u32;
                    let so = (sx as usize) * bpp;
                    let doff = (x as usize) * 4;
                    drow[doff] = srow[so];
                    drow[doff + 1] = srow[so + 1];
                    drow[doff + 2] = srow[so + 2];
                    drow[doff + 3] = 255;
                }
            }
            return Some(canvas);
        }
    }

    let key = config.background_preset_key.trim().to_ascii_lowercase();
    if key.starts_with('#') {
        let solid = parse_hex_bgra(&key, [42, 46, 58, 255]);
        return ImageBuf::filled_bgra(canvas_w, canvas_h, PixelFormat::Bgra8Straight, solid);
    }

    // (top_left_bgra, bottom_right_bgra, accent_glow_bgra)
    let (c0, c1, c2) = match key.as_str() {
        "abyssal_indigo" | "aurora_night" => (
            [62, 28, 22, 255],
            [118, 46, 48, 255],
            [168, 92, 62, 255],
        ),
        "mint_porcelain" | "airy_glacier" => (
            [236, 244, 228, 255],
            [248, 238, 212, 255],
            [220, 235, 246, 255],
        ),
        "obsidian_gold" => (
            [24, 22, 26, 255],
            [42, 54, 72, 255],
            [62, 118, 168, 255],
        ),
        "pure_minimal" | "paper_chalk" => (
            [246, 245, 243, 255],
            [234, 236, 240, 255],
            [242, 244, 248, 255],
        ),
        "studio_slate" | "midnight_graphite" => (
            [56, 46, 40, 255],
            [86, 68, 56, 255],
            [114, 92, 74, 255],
        ),
        // mesh_champagne_gold 默认高雅暖金网格渐变
        _ => (
            [178, 206, 236, 255],
            [144, 174, 218, 255],
            [208, 226, 246, 255],
        ),
    };

    let inv_w = 1.0 / (canvas_w.max(1) as f32);
    let inv_h = 1.0 / (canvas_h.max(1) as f32);
    for y in 0..canvas_h {
        let ty = (y as f32) * inv_h;
        let row = canvas.row_mut(y);
        for x in 0..canvas_w {
            let tx = (x as f32) * inv_w;
            let diag = (tx * 0.6 + ty * 0.4).clamp(0.0, 1.0);
            let glow = ((1.0 - ((tx - 0.72).powi(2) + (ty - 0.25).powi(2)).sqrt() * 1.4).max(0.0))
                * 0.35;
            let b0 = lerp_u8(c0[0], c1[0], diag);
            let g0 = lerp_u8(c0[1], c1[1], diag);
            let r0 = lerp_u8(c0[2], c1[2], diag);
            let off = (x as usize) * 4;
            row[off] = lerp_u8(b0, c2[0], glow);
            row[off + 1] = lerp_u8(g0, c2[1], glow);
            row[off + 2] = lerp_u8(r0, c2[2], glow);
            row[off + 3] = 255;
        }
    }
    Some(canvas)
}

/// 尝试从 `config.custom_background_path` 加载自定义背景图（仅 PNG）。
pub(crate) fn try_load_custom_background(path_str: &str) -> Option<ImageBuf> {
    let p = path_str.trim();
    if p.is_empty() {
        return None;
    }
    let bytes = std::fs::read(Path::new(p)).ok()?;
    decode_png_bytes_to_bgra(&bytes).ok()
}

/// 计算点 `(px, py)` 到矩形 `[0..w, 0..h]` 圆角边界的有向距离（负值在内部，正值在外部）。
#[inline]
fn rounded_rect_sdf(px: f32, py: f32, w: f32, h: f32, radius: f32) -> f32 {
    let r = radius.clamp(0.0, (w.min(h) * 0.5).max(0.0));
    let hw = w * 0.5 - r;
    let hh = h * 0.5 - r;
    let qx = (px - w * 0.5).abs() - hw;
    let qy = (py - h * 0.5).abs() - hh;
    let out_dist = qx.max(0.0).hypot(qy.max(0.0));
    let in_dist = qx.max(qy).min(0.0);
    out_dist + in_dist - r
}

/// 演播室单帧完整合成（自定义/预设背景 + 圆角阴影边框 + 运镜裁剪 + 聚焦压暗 + 鼠标点击波纹 + 标注 + 水印 + GIF进度条）。
#[allow(clippy::too_many_arguments)]
pub(crate) fn compose_studio_export_frame(
    raw_frame: &ImageBuf,
    eval: &StudioEvaluatedFrame,
    config: &StudioRenderConfig,
    target_w: u32,
    target_h: u32,
    annotations: &[StudioAnnotationItem],
    click_events: &[StudioClickEvent],
    cached_bg: Option<&ImageBuf>,
    progress01: Option<f64>,
) -> Option<ImageBuf> {
    let layout = resolve_safe_frame_shell_layout(target_w.max(2), target_h.max(2), config);
    let mut canvas = if let Some(bg) = cached_bg
        && bg.width() == layout.canvas_w
        && bg.height() == layout.canvas_h
    {
        bg.clone()
    } else {
        build_studio_background_canvas(layout.canvas_w, layout.canvas_h, config, cached_bg)?
    };

    let iw = layout.inner_w as f32;
    let ih = layout.inner_h as f32;
    let radius = layout.safe_corner_radius;
    let border_w = if config.auto_frame_enabled {
        safe_clamp_f32(config.inset_border_width, 0.0, (iw.min(ih) * 0.12).max(0.0))
    } else {
        0.0
    };
    let border_bgra = parse_hex_bgra(&config.inset_border_color_hex, [255, 255, 255, 255]);

    // 1. 柔和投影（仅在有留白边框时绘制，避免全屏无边框无意义开销）
    let shadow_alpha = if config.auto_frame_enabled && layout.pad_x > 2 && layout.pad_y > 2 {
        safe_clamp_f32(config.shadow_intensity, 0.0, 1.0)
    } else {
        0.0
    };
    if shadow_alpha > 0.02 {
        let spread = ((layout.pad_x.min(layout.pad_y) as f32) * 0.65).clamp(4.0, 26.0);
        let y_off = (spread * 0.28).round() as i32;
        let sx0 = (layout.pad_x as i32 - spread as i32).max(0) as u32;
        let sy0 = (layout.pad_y as i32 - spread as i32 + y_off).max(0) as u32;
        let sx1 = (layout.pad_x + layout.inner_w + spread as u32).min(layout.canvas_w);
        let sy1 = (layout.pad_y + layout.inner_h + spread as u32 + y_off.max(0) as u32)
            .min(layout.canvas_h);
        for cy in sy0..sy1 {
            let row = canvas.row_mut(cy);
            let local_y = (cy as f32) - (layout.pad_y as f32) - (y_off as f32) + 0.5;
            for cx in sx0..sx1 {
                let local_x = (cx as f32) - (layout.pad_x as f32) + 0.5;
                let sdf = rounded_rect_sdf(local_x, local_y, iw, ih, radius);
                if sdf > 0.0 && sdf < spread {
                    let falloff = (1.0 - sdf / spread).powi(2) * shadow_alpha * 0.42;
                    let off = (cx as usize) * 4;
                    blend_px(&mut row[off..off + 4], 16, 12, 10, falloff);
                }
            }
        }
    }

    // 2. 视口裁剪 + 圆角蒙版 + 内边框 + 聚光压暗
    let sw = raw_frame.width();
    let sh = raw_frame.height();
    let bpp = raw_frame.format().bytes_per_pixel();
    if sw == 0 || sh == 0 || (bpp != 3 && bpp != 4) {
        return Some(canvas);
    }
    let safe_cam = resolve_safe_studio_crop_rect(
        sw,
        sh,
        eval.camera.center_x,
        eval.camera.center_y,
        eval.camera.zoom.max(1.0),
    );

    let spot_dim = safe_clamp_f32(eval.spotlight_alpha, 0.0, 0.65);
    let focus_u = ((eval.smooth_cursor_x - safe_cam.crop_x) / safe_cam.crop_w.max(1.0)).clamp(0.0, 1.0);
    let focus_v = ((eval.smooth_cursor_y - safe_cam.crop_y) / safe_cam.crop_h.max(1.0)).clamp(0.0, 1.0);

    for dy in 0..layout.inner_h {
        let sy_f = safe_cam.crop_y
            + ((dy as f32) + 0.5) * (safe_cam.crop_h / ih);
        let sy = safe_clamp_i32(sy_f.floor() as i32, 0, (sh as i32).saturating_sub(1)) as u32;
        let src_row = raw_frame.row(sy);
        let dst_row = canvas.row_mut(layout.pad_y + dy);
        let v_norm = ((dy as f32) + 0.5) / ih;

        for dx in 0..layout.inner_w {
            let sdf = rounded_rect_sdf((dx as f32) + 0.5, (dy as f32) + 0.5, iw, ih, radius);
            if sdf >= 0.75 {
                continue;
            }
            let cov = (0.75 - sdf).clamp(0.0, 1.0);

            let sx_f = safe_cam.crop_x
                + ((dx as f32) + 0.5) * (safe_cam.crop_w / iw);
            let sx = safe_clamp_i32(sx_f.floor() as i32, 0, (sw as i32).saturating_sub(1)) as u32;
            let s_off = (sx as usize) * bpp;
            let mut pb = src_row[s_off];
            let mut pg = src_row[s_off + 1];
            let mut pr = src_row[s_off + 2];

            // 缩放聚焦期微弱暗角压暗非聚焦外围
            if spot_dim > 0.01 {
                let u_norm = ((dx as f32) + 0.5) / iw;
                let dist = (u_norm - focus_u).hypot(v_norm - focus_v);
                if dist > 0.24 {
                    let dim_t = ((dist - 0.24) / 0.48).clamp(0.0, 1.0) * spot_dim;
                    let keep = 1.0 - dim_t;
                    pb = ((pb as f32) * keep).round() as u8;
                    pg = ((pg as f32) * keep).round() as u8;
                    pr = ((pr as f32) * keep).round() as u8;
                }
            }

            // 内框高光描边
            if border_w > 0.4 && sdf > -border_w {
                let b_cov = ((sdf + border_w).min(1.0)).clamp(0.0, 1.0) * 0.85;
                let inv_b = 1.0 - b_cov;
                pb = ((border_bgra[0] as f32) * b_cov + (pb as f32) * inv_b).round() as u8;
                pg = ((border_bgra[1] as f32) * b_cov + (pg as f32) * inv_b).round() as u8;
                pr = ((border_bgra[2] as f32) * b_cov + (pr as f32) * inv_b).round() as u8;
            }

            let d_off = ((layout.pad_x + dx) as usize) * 4;
            blend_px(&mut dst_row[d_off..d_off + 4], pb, pg, pr, cov);
        }
    }

    // 3. 叠加标注图元（精确映射到缩放裁剪后的视口坐标）
    for ann in annotations {
        if !ann.enabled || eval.pts_ms < ann.start_ms || eval.pts_ms > ann.end_ms {
            continue;
        }
        draw_annotation_in_viewport(&mut canvas, ann, &layout, &safe_cam, sw, sh);
    }

    // 4. 叠加鼠标高光环、点击波纹与缩放指针
    if eval.cursor_kind != StudioCursorKind::Hidden {
        let cur_u = (eval.smooth_cursor_x - safe_cam.crop_x) / safe_cam.crop_w.max(1.0);
        let cur_v = (eval.smooth_cursor_y - safe_cam.crop_y) / safe_cam.crop_h.max(1.0);
        if (-0.05..=1.05).contains(&cur_u) && (-0.05..=1.05).contains(&cur_v) {
            let cx = (layout.pad_x as f32 + cur_u * iw).round() as i32;
            let cy = (layout.pad_y as f32 + cur_v * ih).round() as i32;
            let scale = safe_clamp_f32(config.cursor_scale, 0.5, 3.0);

            if config.cursor_highlight_halo {
                draw_filled_circle_aa(&mut canvas, cx, cy, 16.0 * scale, [64, 220, 255], 0.28);
            }
            if config.show_click_ripple {
                for clk in click_events {
                    let dt = eval.pts_ms - clk.pts_ms;
                    if (0..420).contains(&dt) {
                        let p = (dt as f32) / 420.0;
                        let ku = (clk.x - safe_cam.crop_x) / safe_cam.crop_w.max(1.0);
                        let kv = (clk.y - safe_cam.crop_y) / safe_cam.crop_h.max(1.0);
                        let rx = (layout.pad_x as f32 + ku * iw).round() as i32;
                        let ry = (layout.pad_y as f32 + kv * ih).round() as i32;
                        let ring_r = (6.0 + 24.0 * (1.0 - (1.0 - p).powi(2))) * scale.sqrt();
                        let rgb = if clk.is_right {
                            [248, 189, 56]
                        } else {
                            [36, 191, 251]
                        };
                        draw_ring_aa(&mut canvas, rx, ry, ring_r, 2.4, rgb, (1.0 - p) * 0.82);
                    }
                }
            }
            draw_cursor_pointer(&mut canvas, cx, cy, scale);
        }
    }

    // 5. 水印合成（若启用）
    if config.watermark.enabled {
        let mode = match config.watermark.mode {
            0 => WatermarkMode::ImageLogo,
            1 => WatermarkMode::CornerText,
            _ => WatermarkMode::TiledTraceability,
        };
        let wm_cfg = WatermarkConfig {
            enabled: true,
            mode,
            image_path: config.watermark.image_path_utf8.clone(),
            text_template: config.watermark.text_template.clone(),
            scale: config.watermark.scale,
            opacity: config.watermark.opacity,
            margin_ratio: config.watermark.margin_ratio,
            ..WatermarkConfig::default()
        };
        let wm_ctx = WatermarkContext::default();
        let resolved = WatermarkRenderer::resolve_dynamic_text(&wm_cfg.text_template, &wm_ctx);
        let logo_img = try_load_custom_background(&wm_cfg.image_path);
        WatermarkRenderer::apply_in_place(&mut canvas, &wm_cfg, &resolved, logo_img.as_ref());
    }

    // 6. 可选 GIF 底部进度条
    if let Some(p01) = progress01 {
        let bar_h = (layout.canvas_h / 96).clamp(2, 5);
        let fill_w = ((layout.canvas_w as f64) * p01.clamp(0.0, 1.0)).round() as u32;
        for y in (layout.canvas_h - bar_h)..layout.canvas_h {
            let row = canvas.row_mut(y);
            for x in 0..fill_w.min(layout.canvas_w) {
                let off = (x as usize) * 4;
                blend_px(&mut row[off..off + 4], 246, 130, 59, 0.88);
            }
        }
    }

    Some(canvas)
}

fn draw_annotation_in_viewport(
    canvas: &mut ImageBuf,
    ann: &StudioAnnotationItem,
    layout: &t3k_capture_record::StudioFrameShellLayout,
    cam: &t3k_capture_record::StudioCameraFrameState,
    sw: u32,
    sh: u32,
) {
    let bgra = parse_hex_bgra(&ann.color_hex, [68, 68, 239, 255]);
    // 归一化源坐标 -> 当前摄像机视口内坐标
    let map_x = |nx: f32| -> i32 {
        let sx = nx.clamp(0.0, 1.0) * (sw as f32);
        let u = (sx - cam.crop_x) / cam.crop_w.max(1.0);
        (layout.pad_x as f32 + u * (layout.inner_w as f32)).round() as i32
    };
    let map_y = |ny: f32| -> i32 {
        let sy = ny.clamp(0.0, 1.0) * (sh as f32);
        let v = (sy - cam.crop_y) / cam.crop_h.max(1.0);
        (layout.pad_y as f32 + v * (layout.inner_h as f32)).round() as i32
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
        let ax0 = map_x(ann.x0);
        let ay0 = map_y(ann.y0);
        let ax1 = map_x(ann.x1);
        let ay1 = map_y(ann.y1);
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
    if cx0 >= cx1 || cy0 >= cy1 {
        return;
    }

    let stroke = (ann.stroke_width.round() as i32).clamp(1, 10);
    match ann.kind {
        StudioAnnotationKind::BlurMask => {
            // 马赛克块状隐私遮罩
            let block = 8i32;
            let mut y = cy0;
            while y <= cy1 {
                let by_end = (y + block).min(cy1 + 1);
                let mut x = cx0;
                while x <= cx1 {
                    let bx_end = (x + block).min(cx1 + 1);
                    let mid_row = canvas.row(((y + by_end) / 2) as u32);
                    let mid_off = (((x + bx_end) / 2) as usize) * 4;
                    let avg = [mid_row[mid_off], mid_row[mid_off + 1], mid_row[mid_off + 2]];
                    for yy in y..by_end {
                        let row = canvas.row_mut(yy as u32);
                        for xx in x..bx_end {
                            let off = (xx as usize) * 4;
                            row[off] = avg[0];
                            row[off + 1] = avg[1];
                            row[off + 2] = avg[2];
                            row[off + 3] = 255;
                        }
                    }
                    x += block;
                }
                y += block;
            }
        }
        StudioAnnotationKind::CircleRing | StudioAnnotationKind::SketchCircle => {
            let rcx = ((cx0 + cx1) as f32) * 0.5;
            let rcy = ((cy0 + cy1) as f32) * 0.5;
            let rad = (((cx1 - cx0).min(cy1 - cy0)) as f32 * 0.5).max(3.0);
            draw_ring_aa(
                canvas,
                rcx.round() as i32,
                rcy.round() as i32,
                rad,
                stroke as f32,
                [bgra[0], bgra[1], bgra[2]],
                0.95,
            );
        }
        StudioAnnotationKind::Arrow
        | StudioAnnotationKind::BoldArrow
        | StudioAnnotationKind::GlowLine
        | StudioAnnotationKind::DashedLine => {
            let sx = map_x(ann.x0).clamp(min_x, max_x);
            let sy = map_y(ann.y0).clamp(min_y, max_y);
            let ex = map_x(ann.x1).clamp(min_x, max_x);
            let ey = map_y(ann.y1).clamp(min_y, max_y);
            draw_thick_line(canvas, sx, sy, ex, ey, stroke as f32, [bgra[0], bgra[1], bgra[2]]);
        }
        StudioAnnotationKind::StepBadge => {
            let rcx = (cx0 + cx1) / 2;
            let rcy = (cy0 + cy1) / 2;
            draw_filled_circle_aa(canvas, rcx, rcy, 12.0, [bgra[0], bgra[1], bgra[2]], 0.95);
        }
        _ => {
            // Rectangle / RoundedBox / Spotlight / Text box outline
            for t in 0..stroke {
                let lx0 = (cx0 + t).min(cx1) as u32;
                let ly0 = (cy0 + t).min(cy1) as u32;
                let lx1 = (cx1 - t).max(cx0) as u32;
                let ly1 = (cy1 - t).max(cy0) as u32;
                for x in lx0..=lx1 {
                    let top = canvas.row_mut(ly0);
                    let o = (x as usize) * 4;
                    top[o..o + 4].copy_from_slice(&bgra);
                    let bot = canvas.row_mut(ly1);
                    bot[o..o + 4].copy_from_slice(&bgra);
                }
                for y in ly0..=ly1 {
                    let row = canvas.row_mut(y);
                    let o0 = (lx0 as usize) * 4;
                    let o1 = (lx1 as usize) * 4;
                    row[o0..o0 + 4].copy_from_slice(&bgra);
                    row[o1..o1 + 4].copy_from_slice(&bgra);
                }
            }
        }
    }
}

fn draw_filled_circle_aa(
    canvas: &mut ImageBuf,
    cx: i32,
    cy: i32,
    radius: f32,
    bgr: [u8; 3],
    max_alpha: f32,
) {
    let r_ceil = (radius + 1.0).ceil() as i32;
    let w = canvas.width() as i32;
    let h = canvas.height() as i32;
    for dy in -r_ceil..=r_ceil {
        let py = cy + dy;
        if py < 0 || py >= h {
            continue;
        }
        let row = canvas.row_mut(py as u32);
        for dx in -r_ceil..=r_ceil {
            let px = cx + dx;
            if px < 0 || px >= w {
                continue;
            }
            let d = ((dx * dx + dy * dy) as f32).sqrt();
            if d <= radius + 0.5 {
                let falloff = (1.0 - d / (radius + 0.5)).clamp(0.0, 1.0);
                let off = (px as usize) * 4;
                blend_px(&mut row[off..off + 4], bgr[0], bgr[1], bgr[2], max_alpha * falloff);
            }
        }
    }
}

fn draw_ring_aa(
    canvas: &mut ImageBuf,
    cx: i32,
    cy: i32,
    radius: f32,
    thickness: f32,
    bgr: [u8; 3],
    max_alpha: f32,
) {
    let half_t = (thickness * 0.5).max(0.75);
    let outer = (radius + half_t + 1.0).ceil() as i32;
    let w = canvas.width() as i32;
    let h = canvas.height() as i32;
    for dy in -outer..=outer {
        let py = cy + dy;
        if py < 0 || py >= h {
            continue;
        }
        let row = canvas.row_mut(py as u32);
        for dx in -outer..=outer {
            let px = cx + dx;
            if px < 0 || px >= w {
                continue;
            }
            let d = ((dx * dx + dy * dy) as f32).sqrt();
            let dist_ring = (d - radius).abs();
            if dist_ring <= half_t + 1.0 {
                let cov = (1.0 - (dist_ring - half_t).max(0.0)).clamp(0.0, 1.0);
                let off = (px as usize) * 4;
                blend_px(&mut row[off..off + 4], bgr[0], bgr[1], bgr[2], max_alpha * cov);
            }
        }
    }
}

fn draw_thick_line(
    canvas: &mut ImageBuf,
    x0: i32,
    y0: i32,
    x1: i32,
    y1: i32,
    thickness: f32,
    bgr: [u8; 3],
) {
    let steps = ((x1 - x0).abs().max((y1 - y0).abs())).max(1);
    let r = (thickness * 0.5).max(0.8);
    for i in 0..=steps {
        let t = (i as f32) / (steps as f32);
        let px = (x0 as f32 + (x1 - x0) as f32 * t).round() as i32;
        let py = (y0 as f32 + (y1 - y0) as f32 * t).round() as i32;
        draw_filled_circle_aa(canvas, px, py, r, bgr, 0.95);
    }
}

/// 绘制高对比度白色描边黑色指针箭头（按 `cursor_scale` 缩放）。
fn draw_cursor_pointer(canvas: &mut ImageBuf, tip_x: i32, tip_y: i32, scale: f32) {
    let h = (14.0 * scale).round().clamp(6.0, 42.0) as i32;
    let w = canvas.width() as i32;
    let ch = canvas.height() as i32;
    for row_dy in 0..h {
        let py = tip_y + row_dy;
        if py < 0 || py >= ch {
            continue;
        }
        let max_dx = ((row_dy as f32) * 0.68).round() as i32;
        let row = canvas.row_mut(py as u32);
        for dx in 0..=max_dx {
            let px = tip_x + dx;
            if px < 0 || px >= w {
                continue;
            }
            let is_border = dx == 0 || dx == max_dx || row_dy == h - 1;
            let off = (px as usize) * 4;
            if is_border {
                row[off..off + 4].copy_from_slice(&[255, 255, 255, 255]);
            } else {
                row[off..off + 4].copy_from_slice(&[24, 24, 28, 255]);
            }
        }
    }
}

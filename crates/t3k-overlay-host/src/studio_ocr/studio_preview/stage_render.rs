//! 演播室中央预览舞台、标注/水印叠加、摄像机平滑裁切与壁纸目录查询 (`studio_preview/stage_render.rs`)。
//!
//! 从 `render.rs` 拆出以保持单文件严守 `<= 2200` 行上限并隔离舞台与顶栏/布局职责。

use t3k_capture_record::{
    StudioAnnotationKind, StudioBackdropPreset, StudioClickEffectStyle, StudioCursorKind,
    StudioCursorSample, StudioEvaluatedFrame, StudioRenderConfig, StudioTimelineAnalyzer,
    StudioTimelineData, StudioZoomMode, StudioZoomSegment, resolve_safe_studio_crop_rect,
    resolve_studio_backdrop_preset, safe_clamp_f32,
};
use windows::Win32::Graphics::Direct2D::Common::{
    D2D_RECT_F, D2D_SIZE_F, D2D1_BORDER_MODE_SOFT, D2D1_COLOR_F, D2D1_COMPOSITE_MODE_SOURCE_OVER,
    D2D1_FIGURE_BEGIN_FILLED, D2D1_FIGURE_END_CLOSED,
};
use windows::Win32::Graphics::Direct2D::{
    CLSID_D2D13DPerspectiveTransform, D2D1_3DPERSPECTIVETRANSFORM_INTERPOLATION_MODE_LINEAR,
    D2D1_3DPERSPECTIVETRANSFORM_PROP_BORDER_MODE, D2D1_3DPERSPECTIVETRANSFORM_PROP_DEPTH,
    D2D1_3DPERSPECTIVETRANSFORM_PROP_INTERPOLATION_MODE,
    D2D1_3DPERSPECTIVETRANSFORM_PROP_PERSPECTIVE_ORIGIN,
    D2D1_3DPERSPECTIVETRANSFORM_PROP_ROTATION, D2D1_3DPERSPECTIVETRANSFORM_PROP_ROTATION_ORIGIN,
    D2D1_ANTIALIAS_MODE_PER_PRIMITIVE, D2D1_BITMAP_INTERPOLATION_MODE_LINEAR,
    D2D1_COMBINE_MODE_EXCLUDE, D2D1_COMPATIBLE_RENDER_TARGET_OPTIONS_NONE, D2D1_ELLIPSE,
    D2D1_INTERPOLATION_MODE_LINEAR, D2D1_LAYER_OPTIONS_NONE, D2D1_LAYER_PARAMETERS,
    D2D1_PROPERTY_TYPE_ENUM, D2D1_PROPERTY_TYPE_FLOAT, D2D1_PROPERTY_TYPE_VECTOR2,
    D2D1_PROPERTY_TYPE_VECTOR3, ID2D1Bitmap, ID2D1DeviceContext, ID2D1Geometry, ID2D1Image,
    ID2D1RenderTarget, ID2D1SolidColorBrush,
};
use windows::core::Interface;
use windows_numerics::{Matrix3x2, Vector2};

use crate::overlay_i18n::OverlayI18n;
use crate::render::d2d::{SharedGraphics, TextAlign, TextParaAlign, TextWeight, rounded_rect};

use super::drawers::rgb_f32_to_d2d;
use super::luxury_primitives::{
    draw_optical_shutter_spinner, fill_linear_vgrad_rounded, with_alpha,
};
use super::render::{
    StudioPreviewSnapshot, StudioUiPalette, color_from_hex, draw_studio_text, fill_pill,
    fill_stroke_pill, pt, rect_xywh, rgba_u32,
};

#[allow(clippy::too_many_arguments)]
pub(crate) fn draw_stage(
    gfx: &SharedGraphics,
    rt: &ID2D1RenderTarget,
    brush: &ID2D1SolidColorBrush,
    pal: &StudioUiPalette,
    snap: &StudioPreviewSnapshot,
    stage_rect: D2D_RECT_F,
    canvas_rect: D2D_RECT_F,
    stage_bmp: Option<&ID2D1Bitmap>,
    custom_bg_bmp: Option<&ID2D1Bitmap>,
    preset_bg_bmp: Option<&ID2D1Bitmap>,
    watermark_bmp: Option<&ID2D1Bitmap>,
    selected_zoom_idx: Option<usize>,
    selected_annot_idx: Option<usize>,
) {
    fill_pill(rt, brush, stage_rect, 0.0, pal.stage_bg);
    // 1:1 v1.7.25 舞台精密 24px 微点阵底纹 + 顶部 8px 内凹景深阴影
    draw_stage_micro_dot_matrix(rt, brush, pal, stage_rect);
    fill_linear_vgrad_rounded(
        rt,
        rect_xywh(
            stage_rect.left,
            stage_rect.top,
            stage_rect.right - stage_rect.left,
            8.0,
        ),
        0.0,
        D2D1_COLOR_F {
            r: 0.01,
            g: 0.02,
            b: 0.05,
            a: if pal.is_dark { 0.34 } else { 0.075 },
        },
        D2D1_COLOR_F {
            r: 0.01,
            g: 0.02,
            b: 0.05,
            a: 0.0,
        },
    );
    if canvas_rect.right <= canvas_rect.left || canvas_rect.bottom <= canvas_rect.top {
        return;
    }

    let rc = &snap.render_config;
    let cw = canvas_rect.right - canvas_rect.left;
    let ch = canvas_rect.bottom - canvas_rect.top;

    // 作品画布双层接触微影，呈现浮空舞台层次感
    let sh1 = rect_xywh(canvas_rect.left - 3.0, canvas_rect.top + 8.0, cw + 6.0, ch + 6.0);
    let sh2 = rect_xywh(canvas_rect.left - 1.0, canvas_rect.top + 2.5, cw + 2.0, ch + 2.0);
    fill_pill(
        rt,
        brush,
        sh1,
        14.0,
        D2D1_COLOR_F {
            r: 0.01,
            g: 0.02,
            b: 0.05,
            a: if pal.is_dark { 0.42 } else { 0.14 },
        },
    );
    fill_pill(
        rt,
        brush,
        sh2,
        11.0,
        D2D1_COLOR_F {
            r: 0.01,
            g: 0.02,
            b: 0.05,
            a: if pal.is_dark { 0.28 } else { 0.09 },
        },
    );

    fill_stroke_pill(rt, brush, canvas_rect, 10.0, pal.track_bg, pal.hairline, 0.9);
    // 画布外轮廓圆角几何裁切，杜绝背景四直角溢出 10px 作品框
    let pushed_canvas_layer = if let Ok(rr_c) = unsafe {
        gfx.d2d_factory
            .CreateRoundedRectangleGeometry(&rounded_rect(canvas_rect, 10.0))
    } && let Ok(c_layer) = unsafe { rt.CreateLayer(None) }
    {
        let geom_iface: windows::Win32::Graphics::Direct2D::ID2D1Geometry = rr_c.into();
        let params = D2D1_LAYER_PARAMETERS {
            contentBounds: canvas_rect,
            geometricMask: std::mem::ManuallyDrop::new(Some(geom_iface)),
            maskAntialiasMode: D2D1_ANTIALIAS_MODE_PER_PRIMITIVE,
            maskTransform: Matrix3x2::identity(),
            opacity: 1.0,
            opacityBrush: std::mem::ManuallyDrop::new(None),
            layerOptions: D2D1_LAYER_OPTIONS_NONE,
        };
        unsafe { rt.PushLayer(&params, &c_layer) };
        let mut p_drop = params;
        unsafe {
            std::mem::ManuallyDrop::drop(&mut p_drop.geometricMask);
            std::mem::ManuallyDrop::drop(&mut p_drop.opacityBrush);
        }
        true
    } else {
        unsafe { rt.PushAxisAlignedClip(&canvas_rect, D2D1_ANTIALIAS_MODE_PER_PRIMITIVE) };
        false
    };

    if !snap.raw_mode_preview {
        if let Some(bg_bmp) = custom_bg_bmp.or(preset_bg_bmp) {
            unsafe {
                rt.DrawBitmap(
                    bg_bmp,
                    Some(&canvas_rect),
                    1.0,
                    D2D1_BITMAP_INTERPOLATION_MODE_LINEAR,
                    None,
                );
            }
        } else {
            let preset = backdrop_preset_by_key(&rc.background_preset_key);
            fill_pill(
                rt,
                brush,
                canvas_rect,
                0.0,
                rgb_f32_to_d2d(preset.mesh_spec.base_rgb, 1.0),
            );
        }
    }

    let shell_rect = compute_stage_shell_rect(canvas_rect, rc.padding_ratio, snap.raw_mode_preview);
    let corner_r = if snap.raw_mode_preview {
        0.0
    } else {
        safe_clamp_f32(rc.corner_radius * (cw / 1000.0).max(0.45), 0.0, 40.0)
    };

    if !snap.raw_mode_preview && rc.shadow_intensity > 0.02 {
        // 五层指数衰减柔和接触投影（远高于旧两层粗块，且在 WARP 环境下零损耗）
        let base_a = safe_clamp_f32(rc.shadow_intensity * 0.44, 0.0, 0.56);
        let sw_r = shell_rect.right - shell_rect.left;
        let sh_r = shell_rect.bottom - shell_rect.top;
        for (spread, y_off, weight) in [
            (24.0f32, 16.0f32, 0.14f32),
            (16.0, 11.0, 0.18),
            (10.0, 6.5, 0.22),
            (5.5, 3.2, 0.26),
            (2.0, 1.2, 0.24),
        ] {
            let sr = rect_xywh(
                shell_rect.left - spread * 0.48,
                shell_rect.top + y_off - spread * 0.16,
                sw_r + spread * 0.96,
                sh_r + spread * 0.72,
            );
            fill_pill(
                rt,
                brush,
                sr,
                corner_r + spread * 0.36,
                D2D1_COLOR_F {
                    r: 0.01,
                    g: 0.02,
                    b: 0.05,
                    a: base_a * weight,
                },
            );
        }
    }

    // kept-time -> 源视频时间戳映射（跳过已删段并跟随片段倍速）
    let kept_ms = (snap.playhead_sec * 1000.0).round().max(0.0) as i64;
    let cur_ms = StudioTimelineAnalyzer::map_kept_to_source_ms(&snap.video_clips, kept_ms);
    let sw_u = snap.source_width.max(16);
    let sh_u = snap.source_height.max(16);
    let sw = sw_u as f32;
    let sh = sh_u as f32;
    let cam = evaluate_stage_camera_crop(snap, cur_ms, selected_zoom_idx);

    // 若处于 3D 运镜倾斜态且硬件 D2D DeviceContext 可用，则使用硬件 CLSID_D2D13DPerspectiveTransform 零拷贝实时透视合成
    let drew_3d_frame = if !snap.raw_mode_preview
        && rc.zoom_mode == StudioZoomMode::Motion3D
        && (cam.tilt_yaw_deg.abs() > 0.05 || cam.tilt_pitch_deg.abs() > 0.05)
        && t3k_graphics::gpu_ops::is_hardware_gpu_ops_allowed()
        && let Some(bmp) = stage_bmp
    {
        let inset_bd = if rc.inset_border_width > 0.2 {
            let mut bd_c = color_from_hex(&rc.inset_border_color_hex, 0x66FFFFFF);
            if bd_c.a > 0.99 {
                bd_c.a = 0.45;
            }
            Some((rc.inset_border_width, bd_c))
        } else {
            None
        };
        try_draw_stage_frame_3d_perspective(
            gfx,
            rt,
            bmp,
            shell_rect,
            corner_r,
            &cam,
            inset_bd,
        )
    } else {
        false
    };

    // 真圆角几何掩膜裁切 (`ID2D1Layer` + `CreateRoundedRectangleGeometry`)，杜绝直角穿透
    let pushed_rounded_layer = if corner_r > 0.5 {
        if let Ok(rr_geom) = unsafe {
            gfx.d2d_factory
                .CreateRoundedRectangleGeometry(&rounded_rect(shell_rect, corner_r))
        } && let Ok(layer) = unsafe { rt.CreateLayer(None) }
        {
            let geom_iface: windows::Win32::Graphics::Direct2D::ID2D1Geometry = rr_geom.into();
            let params = D2D1_LAYER_PARAMETERS {
                contentBounds: shell_rect,
                geometricMask: std::mem::ManuallyDrop::new(Some(geom_iface)),
                maskAntialiasMode: D2D1_ANTIALIAS_MODE_PER_PRIMITIVE,
                maskTransform: Matrix3x2::identity(),
                opacity: 1.0,
                opacityBrush: std::mem::ManuallyDrop::new(None),
                layerOptions: D2D1_LAYER_OPTIONS_NONE,
            };
            unsafe { rt.PushLayer(&params, &layer) };
            // 释放 ManuallyDrop 中持有的 COM 引用（PushLayer 内部已 AddRef）
            let mut p_drop = params;
            unsafe {
                std::mem::ManuallyDrop::drop(&mut p_drop.geometricMask);
                std::mem::ManuallyDrop::drop(&mut p_drop.opacityBrush);
            }
            true
        } else {
            unsafe { rt.PushAxisAlignedClip(&shell_rect, D2D1_ANTIALIAS_MODE_PER_PRIMITIVE) };
            false
        }
    } else {
        unsafe { rt.PushAxisAlignedClip(&shell_rect, D2D1_ANTIALIAS_MODE_PER_PRIMITIVE) };
        false
    };

    if !drew_3d_frame {
        if let Some(bmp) = stage_bmp {
            let src_rect = if !snap.raw_mode_preview && cam.zoom > 1.01 {
                Some(D2D_RECT_F {
                    left: cam.crop_x,
                    top: cam.crop_y,
                    right: cam.crop_x + cam.crop_w,
                    bottom: cam.crop_y + cam.crop_h,
                })
            } else {
                None
            };
            unsafe {
                rt.DrawBitmap(
                    bmp,
                    Some(&shell_rect),
                    1.0,
                    D2D1_BITMAP_INTERPOLATION_MODE_LINEAR,
                    src_rect.as_ref().map(|r| r as *const D2D_RECT_F),
                );
            }
        } else {
            fill_pill(rt, brush, shell_rect, corner_r, pal.card_bg);
        }
    }

    let sh_w = shell_rect.right - shell_rect.left;
    let sh_h = shell_rect.bottom - shell_rect.top;
    if !snap.raw_mode_preview
        && cam.spotlight_alpha > 0.005
        && cam.spotlight_half_w > 1.0
        && cam.spotlight_half_h > 1.0
    {
        draw_stage_focus_spotlight(gfx, rt, brush, shell_rect, &cam);
    }
    // 标注坐标同步跟随镜头缩放裁切变换（保证缩放预览与导出 0 漂移）
    let map_norm_to_stage = |nx: f32, ny: f32| -> (f32, f32) {
        let sx = nx * sw;
        let sy = ny * sh;
        let u = (sx - cam.crop_x) / cam.crop_w.max(1.0);
        let v = (sy - cam.crop_y) / cam.crop_h.max(1.0);
        (shell_rect.left + u * sh_w, shell_rect.top + v * sh_h)
    };

    for (idx, ann) in snap.timeline.annotations.iter().enumerate() {
        if !ann.enabled || cur_ms < ann.start_ms || cur_ms > ann.end_ms {
            continue;
        }
        let is_sel = selected_annot_idx == Some(idx);
        let (p0x, p0y) = map_norm_to_stage(ann.x0, ann.y0);
        let (p1x, p1y) = map_norm_to_stage(ann.x1, ann.y1);
        let ax0 = p0x.min(p1x);
        let ay0 = p0y.min(p1y);
        let aw = (p1x - p0x).abs().max(20.0);
        let ah = (p1y - p0y).abs().max(20.0);
        let ar = rect_xywh(ax0, ay0, aw, ah);
        let col = color_from_hex(&ann.color_hex, 0xFFEF4444);
        match ann.kind {
            StudioAnnotationKind::Rectangle | StudioAnnotationKind::RoundedBox => unsafe {
                brush.SetColor(&col);
                rt.DrawRoundedRectangle(
                    &rounded_rect(ar, 5.0),
                    brush,
                    ann.stroke_width.max(2.0),
                    None,
                );
            },
            StudioAnnotationKind::CircleRing | StudioAnnotationKind::SketchCircle => {
                let ell = D2D1_ELLIPSE {
                    point: pt(ax0 + aw * 0.5, ay0 + ah * 0.5),
                    radiusX: aw * 0.5,
                    radiusY: ah * 0.5,
                };
                unsafe {
                    brush.SetColor(&col);
                    rt.DrawEllipse(&ell, brush, ann.stroke_width.max(2.0), None);
                }
            }
            StudioAnnotationKind::Arrow
            | StudioAnnotationKind::BoldArrow
            | StudioAnnotationKind::GlowLine
            | StudioAnnotationKind::DashedLine => unsafe {
                let sw_px = ann.stroke_width.max(2.5);
                brush.SetColor(&col);
                rt.DrawLine(pt(p0x, p0y), pt(p1x, p1y), brush, sw_px, None);
                if matches!(
                    ann.kind,
                    StudioAnnotationKind::Arrow | StudioAnnotationKind::BoldArrow
                ) {
                    let dx = p1x - p0x;
                    let dy = p1y - p0y;
                    let len = dx.hypot(dy);
                    if len > 4.0 {
                        let ux = dx / len;
                        let uy = dy / len;
                        let head_len = (sw_px * 4.2).clamp(11.0, 22.0);
                        let head_w = head_len * 0.52;
                        let base_x = p1x - ux * head_len;
                        let base_y = p1y - uy * head_len;
                        let left_pt = pt(base_x - uy * head_w, base_y + ux * head_w);
                        let right_pt = pt(base_x + uy * head_w, base_y - ux * head_w);
                        if let Ok(pg) = gfx.d2d_factory.CreatePathGeometry()
                            && let Ok(sink) = pg.Open()
                        {
                            sink.BeginFigure(pt(p1x, p1y), D2D1_FIGURE_BEGIN_FILLED);
                            sink.AddLines(&[left_pt, right_pt]);
                            sink.EndFigure(D2D1_FIGURE_END_CLOSED);
                            if sink.Close().is_ok() {
                                rt.FillGeometry(&pg, brush, None);
                            }
                        }
                    }
                }
            },
            StudioAnnotationKind::Text
            | StudioAnnotationKind::TextPlain
            | StudioAnnotationKind::TextBubble
            | StudioAnnotationKind::TextDashed
            | StudioAnnotationKind::TextNeon => {
                fill_stroke_pill(rt, brush, ar, 6.0, pal.badge_bg, col, 1.5);
                draw_studio_text(
                    gfx,
                    rt,
                    &ann.text,
                    ar,
                    14.0,
                    col,
                    TextAlign::Center,
                    TextParaAlign::Center,
                    TextWeight::Bold,
                    false,
                );
            }
            StudioAnnotationKind::StepBadge => {
                let side = safe_clamp_f32(aw.min(ah), 24.0, 40.0);
                let sr = rect_xywh(ax0, ay0, side, side);
                fill_pill(rt, brush, sr, side * 0.5, col);
                draw_studio_text(
                    gfx,
                    rt,
                    &ann.text,
                    sr,
                    13.0,
                    rgba_u32(0xFFFFFFFF),
                    TextAlign::Center,
                    TextParaAlign::Center,
                    TextWeight::Bold,
                    true,
                );
            }
            StudioAnnotationKind::BlurMask => {
                // 棋盘像素化马赛克格纹视觉反馈（清晰区分打码遮罩与普通色块）
                let cell = 8.0f32;
                let cols = ((aw / cell).ceil() as usize).clamp(1, 32);
                let rows = ((ah / cell).ceil() as usize).clamp(1, 32);
                let cw_cell = aw / (cols as f32);
                let ch_cell = ah / (rows as f32);
                for r in 0..rows {
                    for c in 0..cols {
                        let tone = if (r + c) % 2 == 0 { 0.22 } else { 0.34 };
                        fill_pill(
                            rt,
                            brush,
                            rect_xywh(
                                ax0 + (c as f32) * cw_cell,
                                ay0 + (r as f32) * ch_cell,
                                cw_cell + 0.4,
                                ch_cell + 0.4,
                            ),
                            0.0,
                            D2D1_COLOR_F {
                                r: tone,
                                g: tone + 0.02,
                                b: tone + 0.05,
                                a: 0.88,
                            },
                        );
                    }
                }
                unsafe {
                    brush.SetColor(&pal.border);
                    rt.DrawRoundedRectangle(&rounded_rect(ar, 4.0), brush, 1.0, None);
                }
            }
            StudioAnnotationKind::Spotlight => {
                fill_stroke_pill(
                    rt,
                    brush,
                    ar,
                    8.0,
                    D2D1_COLOR_F {
                        r: 1.0,
                        g: 1.0,
                        b: 1.0,
                        a: 0.08,
                    },
                    col,
                    2.0,
                );
            }
            StudioAnnotationKind::HandPointer | StudioAnnotationKind::Magnifier => {
                let mut hc = col;
                hc.a = 0.36;
                fill_stroke_pill(rt, brush, ar, 6.0, hc, col, 1.5);
            }
        }
        if is_sel {
            unsafe {
                brush.SetColor(&pal.accent);
                rt.DrawRectangle(
                    &rect_xywh(ax0 - 3.0, ay0 - 3.0, aw + 6.0, ah + 6.0),
                    brush,
                    1.5,
                    None,
                );
            }
            let is_dir = matches!(
                ann.kind,
                StudioAnnotationKind::Arrow
                    | StudioAnnotationKind::BoldArrow
                    | StudioAnnotationKind::GlowLine
                    | StudioAnnotationKind::DashedLine
            );
            let (hx0, hy0, hx1, hy1) = if is_dir {
                (p0x, p0y, p1x, p1y)
            } else {
                (ax0 - 3.0, ay0 - 3.0, ax0 + aw + 3.0, ay0 + ah + 3.0)
            };
            for (hx, hy) in [(hx0, hy0), (hx1, hy1)] {
                fill_stroke_pill(
                    rt,
                    brush,
                    rect_xywh(hx - 4.5, hy - 4.5, 9.0, 9.0),
                    4.5,
                    rgba_u32(0xFFFFFFFF),
                    pal.accent,
                    1.6,
                );
            }
        }
    }

    if !snap.raw_mode_preview {
        draw_stage_cursor_and_ripples(
            gfx,
            rt,
            brush,
            rc,
            &snap.timeline,
            shell_rect,
            &cam,
            sw,
            sh,
            cur_ms,
        );
    }

    if let Some(zi) = selected_zoom_idx
        && let Some(z) = snap.timeline.zoom_segments.get(zi)
    {
        draw_stage_panoramic_viewfinder(
            gfx,
            rt,
            brush,
            pal,
            shell_rect,
            &cam,
            sw,
            sh,
            z,
            snap.dragging_zoom_focus,
        );
    }

    if rc.watermark.enabled && !snap.raw_mode_preview {
        draw_watermark_overlay(gfx, rt, brush, shell_rect, watermark_bmp, &rc.watermark);
    }

    if pushed_rounded_layer {
        unsafe { rt.PopLayer() };
    } else {
        unsafe { rt.PopAxisAlignedClip() };
    }

    if !snap.raw_mode_preview && !drew_3d_frame && rc.inset_border_width > 0.2 {
        let mut bd_c = color_from_hex(&rc.inset_border_color_hex, 0x66FFFFFF);
        if bd_c.a > 0.99 {
            bd_c.a = 0.45;
        }
        unsafe {
            brush.SetColor(&bd_c);
            rt.DrawRoundedRectangle(
                &rounded_rect(shell_rect, corner_r),
                brush,
                rc.inset_border_width,
                None,
            );
        }
    }

    if pushed_canvas_layer {
        unsafe { rt.PopLayer() };
    } else {
        unsafe { rt.PopAxisAlignedClip() };
    }
    // 最外层极细 CNC 发丝边界勾勒，使画布边缘在任意背景上都锋利利落
    unsafe {
        brush.SetColor(&D2D1_COLOR_F {
            r: if pal.is_dark { 1.0 } else { 0.06 },
            g: if pal.is_dark { 1.0 } else { 0.09 },
            b: if pal.is_dark { 1.0 } else { 0.16 },
            a: if pal.is_dark { 0.12 } else { 0.14 },
        });
        rt.DrawRoundedRectangle(&rounded_rect(canvas_rect, 10.0), brush, 0.9, None);
    }
}

/// 舞台底槽 24px 精密微点阵（1:1 复刻 `v1.7.25` Apple Keynote / Figma 空间网格质感）。
fn draw_stage_micro_dot_matrix(
    rt: &ID2D1RenderTarget,
    brush: &ID2D1SolidColorBrush,
    pal: &StudioUiPalette,
    stage_rect: D2D_RECT_F,
) {
    let step = 24.0f32;
    let dot_col = if pal.is_dark {
        D2D1_COLOR_F { r: 0.78, g: 0.85, b: 0.96, a: 0.085 }
    } else {
        D2D1_COLOR_F { r: 0.16, g: 0.24, b: 0.38, a: 0.115 }
    };
    unsafe {
        rt.PushAxisAlignedClip(&stage_rect, D2D1_ANTIALIAS_MODE_PER_PRIMITIVE);
        brush.SetColor(&dot_col);
        let mut y = stage_rect.top + 14.0;
        while y < stage_rect.bottom - 6.0 {
            let mut x = stage_rect.left + 14.0;
            while x < stage_rect.right - 6.0 {
                rt.FillEllipse(
                    &D2D1_ELLIPSE {
                        point: pt(x, y),
                        radiusX: 0.95,
                        radiusY: 0.95,
                    },
                    brush,
                );
                x += step;
            }
            y += step;
        }
        rt.PopAxisAlignedClip();
    }
}

/// 基于 Direct2D 硬件 `CLSID_D2D13DPerspectiveTransform` 零拷贝渲染 3D 运镜透视画面（含玻璃内描边同源 3D 透视 + 40px 防裁切安全边距）。
fn try_draw_stage_frame_3d_perspective(
    gfx: &SharedGraphics,
    rt: &ID2D1RenderTarget,
    bmp: &ID2D1Bitmap,
    shell_rect: D2D_RECT_F,
    corner_r: f32,
    cam: &StageCameraView,
    inset_border: Option<(f32, D2D1_COLOR_F)>,
) -> bool {
    let sw = (shell_rect.right - shell_rect.left).max(16.0);
    let sh = (shell_rect.bottom - shell_rect.top).max(16.0);
    let pad = 42.0f32;
    let cw = sw + pad * 2.0;
    let ch = sh + pad * 2.0;
    unsafe {
        let Ok(dc) = rt.cast::<ID2D1DeviceContext>() else {
            return false;
        };
        let Ok(compat) = rt.CreateCompatibleRenderTarget(
            Some(&D2D_SIZE_F { width: cw, height: ch }),
            None,
            None,
            D2D1_COMPATIBLE_RENDER_TARGET_OPTIONS_NONE,
        ) else {
            return false;
        };
        compat.BeginDraw();
        compat.Clear(Some(&D2D1_COLOR_F { r: 0.0, g: 0.0, b: 0.0, a: 0.0 }));
        let local_rc = rect_xywh(pad, pad, sw, sh);
        let pushed_rr = if corner_r > 0.5
            && let Ok(rr_g) = gfx
                .d2d_factory
                .CreateRoundedRectangleGeometry(&rounded_rect(local_rc, corner_r))
            && let Ok(ly) = compat.CreateLayer(None)
        {
            let geom_iface: windows::Win32::Graphics::Direct2D::ID2D1Geometry = rr_g.into();
            let params = D2D1_LAYER_PARAMETERS {
                contentBounds: local_rc,
                geometricMask: std::mem::ManuallyDrop::new(Some(geom_iface)),
                maskAntialiasMode: D2D1_ANTIALIAS_MODE_PER_PRIMITIVE,
                maskTransform: Matrix3x2::identity(),
                opacity: 1.0,
                opacityBrush: std::mem::ManuallyDrop::new(None),
                layerOptions: D2D1_LAYER_OPTIONS_NONE,
            };
            compat.PushLayer(&params, &ly);
            let mut p_drop = params;
            std::mem::ManuallyDrop::drop(&mut p_drop.geometricMask);
            std::mem::ManuallyDrop::drop(&mut p_drop.opacityBrush);
            true
        } else {
            false
        };
        let src_rect = if cam.zoom > 1.01 {
            Some(D2D_RECT_F {
                left: cam.crop_x,
                top: cam.crop_y,
                right: cam.crop_x + cam.crop_w,
                bottom: cam.crop_y + cam.crop_h,
            })
        } else {
            None
        };
        compat.DrawBitmap(
            bmp,
            Some(&local_rc),
            1.0,
            D2D1_BITMAP_INTERPOLATION_MODE_LINEAR,
            src_rect.as_ref().map(|r| r as *const D2D_RECT_F),
        );
        if pushed_rr {
            compat.PopLayer();
        }
        // 玻璃内描边同源绘制在 3D 离屏卡片上，随视频一起接受真透视倾斜，彻底消除错位分离
        if let Some((bd_w, bd_c)) = inset_border
            && let Ok(bd_br) = compat.CreateSolidColorBrush(&bd_c, None)
        {
            compat.DrawRoundedRectangle(&rounded_rect(local_rc, corner_r), &bd_br, bd_w, None);
        }
        if compat.EndDraw(None, None).is_err() {
            return false;
        }
        let Ok(off_bmp) = compat.GetBitmap() else {
            return false;
        };
        let Ok(fx) = dc.CreateEffect(&CLSID_D2D13DPerspectiveTransform) else {
            return false;
        };
        let img: ID2D1Image = off_bmp.into();
        fx.SetInput(0, Some(&img), true);

        let rot: [f32; 3] = [cam.tilt_pitch_deg, cam.tilt_yaw_deg, 0.0];
        let origin2: [f32; 2] = [cw * 0.5, ch * 0.5];
        let origin3: [f32; 3] = [cw * 0.5, ch * 0.5, 0.0];
        let depth: f32 = 1350.0;
        let interp: u32 = D2D1_3DPERSPECTIVETRANSFORM_INTERPOLATION_MODE_LINEAR.0 as u32;
        let bmode: u32 = D2D1_BORDER_MODE_SOFT.0 as u32;

        let _ = fx.SetValue(
            D2D1_3DPERSPECTIVETRANSFORM_PROP_ROTATION.0 as u32,
            D2D1_PROPERTY_TYPE_VECTOR3,
            std::slice::from_raw_parts(rot.as_ptr().cast::<u8>(), 12),
        );
        let _ = fx.SetValue(
            D2D1_3DPERSPECTIVETRANSFORM_PROP_PERSPECTIVE_ORIGIN.0 as u32,
            D2D1_PROPERTY_TYPE_VECTOR2,
            std::slice::from_raw_parts(origin2.as_ptr().cast::<u8>(), 8),
        );
        let _ = fx.SetValue(
            D2D1_3DPERSPECTIVETRANSFORM_PROP_ROTATION_ORIGIN.0 as u32,
            D2D1_PROPERTY_TYPE_VECTOR3,
            std::slice::from_raw_parts(origin3.as_ptr().cast::<u8>(), 12),
        );
        let _ = fx.SetValue(
            D2D1_3DPERSPECTIVETRANSFORM_PROP_DEPTH.0 as u32,
            D2D1_PROPERTY_TYPE_FLOAT,
            &depth.to_ne_bytes(),
        );
        let _ = fx.SetValue(
            D2D1_3DPERSPECTIVETRANSFORM_PROP_INTERPOLATION_MODE.0 as u32,
            D2D1_PROPERTY_TYPE_ENUM,
            &interp.to_ne_bytes(),
        );
        let _ = fx.SetValue(
            D2D1_3DPERSPECTIVETRANSFORM_PROP_BORDER_MODE.0 as u32,
            D2D1_PROPERTY_TYPE_ENUM,
            &bmode.to_ne_bytes(),
        );

        let Ok(out_img) = fx.GetOutput() else {
            return false;
        };
        let target_offset = Vector2 {
            x: shell_rect.left - pad,
            y: shell_rect.top - pad,
        };
        dc.DrawImage(
            &out_img,
            Some(&target_offset),
            None,
            D2D1_INTERPOLATION_MODE_LINEAR,
            D2D1_COMPOSITE_MODE_SOURCE_OVER,
        );
        true
    }
}

pub(crate) fn draw_watermark_overlay(
    gfx: &SharedGraphics,
    rt: &ID2D1RenderTarget,
    brush: &ID2D1SolidColorBrush,
    shell_rect: D2D_RECT_F,
    watermark_bmp: Option<&ID2D1Bitmap>,
    wm: &t3k_capture_record::StudioWatermarkConfig,
) {
    let sh_w = shell_rect.right - shell_rect.left;
    let sh_h = shell_rect.bottom - shell_rect.top;
    let op = safe_clamp_f32(wm.opacity, 0.05, 1.0);
    let txt = if wm.text_template.trim().is_empty() {
        "Tools3000 Studio"
    } else {
        wm.text_template.as_str()
    };

    if wm.mode == 2 {
        let cols = 3usize;
        let rows = 3usize;
        for r in 0..rows {
            for c in 0..cols {
                let wx = shell_rect.left + ((c as f32 + 0.5) / cols as f32) * sh_w - 75.0;
                let wy = shell_rect.top + ((r as f32 + 0.5) / rows as f32) * sh_h - 14.0;
                draw_studio_text(
                    gfx,
                    rt,
                    txt,
                    rect_xywh(wx, wy, 150.0, 28.0),
                    13.0,
                    D2D1_COLOR_F {
                        r: 1.0,
                        g: 1.0,
                        b: 1.0,
                        a: op * 0.65,
                    },
                    TextAlign::Center,
                    TextParaAlign::Center,
                    TextWeight::SemiBold,
                    false,
                );
            }
        }
        return;
    }

    let box_w = (sh_w * safe_clamp_f32(wm.scale * 0.2, 0.08, 0.45)).max(84.0);
    let box_h = 34.0;
    let (xr, yr) = match wm.anchor {
        0 => (0.06, 0.06),
        1 => (0.94, 0.06),
        2 => (0.06, 0.94),
        3 => (0.94, 0.94),
        _ => (
            safe_clamp_f32(wm.custom_norm_x, 0.04, 0.96),
            safe_clamp_f32(wm.custom_norm_y, 0.04, 0.96),
        ),
    };
    let wx = shell_rect.left + xr * (sh_w - box_w);
    let wy = shell_rect.top + yr * (sh_h - box_h);
    let r = rect_xywh(wx, wy, box_w, box_h);
    if let Some(bmp) = watermark_bmp
        && wm.mode == 0
    {
        unsafe {
            rt.DrawBitmap(
                bmp,
                Some(&r),
                op,
                D2D1_BITMAP_INTERPOLATION_MODE_LINEAR,
                None,
            );
        }
    } else {
        fill_pill(
            rt,
            brush,
            r,
            6.0,
            D2D1_COLOR_F {
                r: 0.0,
                g: 0.0,
                b: 0.0,
                a: op * 0.45,
            },
        );
        draw_studio_text(
            gfx,
            rt,
            txt,
            r,
            13.0,
            D2D1_COLOR_F {
                r: 1.0,
                g: 1.0,
                b: 1.0,
                a: op,
            },
            TextAlign::Center,
            TextParaAlign::Center,
            TextWeight::SemiBold,
            false,
        );
    }
}

pub(crate) fn draw_preparing_overlay(
    gfx: &SharedGraphics,
    rt: &ID2D1RenderTarget,
    brush: &ID2D1SolidColorBrush,
    pal: &StudioUiPalette,
    stage_rect: D2D_RECT_F,
    anim_sec: f32,
) {
    let i18n = OverlayI18n::global();
    let card_w = 324.0f32.min(stage_rect.right - stage_rect.left - 32.0);
    let card_h = 128.0;
    let cx = stage_rect.left + (stage_rect.right - stage_rect.left - card_w) * 0.5;
    let cy = stage_rect.top + (stage_rect.bottom - stage_rect.top - card_h) * 0.5;
    let card = rect_xywh(cx, cy, card_w, card_h);

    // 浮空双层柔和阴影 + 微晶玻璃加载卡片
    fill_pill(
        rt,
        brush,
        rect_xywh(cx - 2.0, cy + 5.0, card_w + 4.0, card_h + 4.0),
        15.0,
        D2D1_COLOR_F {
            r: 0.01,
            g: 0.02,
            b: 0.05,
            a: if pal.is_dark { 0.48 } else { 0.16 },
        },
    );
    fill_stroke_pill(rt, brush, card, 13.0, pal.badge_bg, pal.border, 1.0);

    // 双环旋转光学快门弧线
    let outer_c = if pal.is_dark {
        D2D1_COLOR_F { r: 0.88, g: 0.92, b: 0.98, a: 0.94 }
    } else {
        pal.primary_btn_bg
    };
    let inner_c = pal.emerald;
    draw_optical_shutter_spinner(
        gfx,
        rt,
        brush,
        cx + card_w * 0.5,
        cy + 34.0,
        15.0,
        anim_sec * 3.1,
        outer_c,
        inner_c,
    );

    let stage_phase = ((anim_sec * 0.55) as usize) % 3;
    let subtitle = match stage_phase {
        0 => i18n.tr("正在索引关键帧与电影胶片画廊...", "Indexing keyframes & filmstrip..."),
        1 => i18n.tr("正在提取 4096 精度声学山峦波形...", "Extracting 4096-bucket acoustic waveform..."),
        _ => i18n.tr("正在同步硬件 GPU 舞台渲染管线...", "Synchronizing GPU stage pipeline..."),
    };
    draw_studio_text(
        gfx,
        rt,
        &i18n.tr("正在准备演播室工作区", "Preparing Studio Workspace"),
        rect_xywh(cx + 16.0, cy + 58.0, card_w - 32.0, 22.0),
        13.2,
        pal.text_primary,
        TextAlign::Center,
        TextParaAlign::Center,
        TextWeight::Bold,
        false,
    );
    draw_studio_text(
        gfx,
        rt,
        &subtitle,
        rect_xywh(cx + 16.0, cy + 80.0, card_w - 32.0, 18.0),
        11.8,
        pal.text_secondary,
        TextAlign::Center,
        TextParaAlign::Center,
        TextWeight::Medium,
        false,
    );

    // 4px 往返流光进度槽
    let bar_x = cx + 28.0;
    let bar_w = (card_w - 56.0).max(40.0);
    let bar_y = cy + 108.0;
    fill_pill(rt, brush, rect_xywh(bar_x, bar_y, bar_w, 4.0), 2.0, pal.trough_bg);
    let seg_w = bar_w * 0.34;
    let osc = 0.5 - 0.5 * (anim_sec * 2.4).cos();
    let seg_x = bar_x + osc * (bar_w - seg_w);
    fill_pill(rt, brush, rect_xywh(seg_x, bar_y, seg_w, 4.0), 2.0, with_alpha(outer_c, 0.85));
}

pub(crate) struct StageCameraView {
    pub(crate) zoom: f32,
    pub(crate) crop_x: f32,
    pub(crate) crop_y: f32,
    pub(crate) crop_w: f32,
    pub(crate) crop_h: f32,
    pub(crate) tilt_yaw_deg: f32,
    pub(crate) tilt_pitch_deg: f32,
    pub(crate) smooth_cursor_x: Option<f32>,
    pub(crate) smooth_cursor_y: Option<f32>,
    pub(crate) cursor_kind: Option<StudioCursorKind>,
    pub(crate) click_scale: f32,
    pub(crate) click_tilt_deg: f32,
    pub(crate) spotlight_alpha: f32,
    pub(crate) spotlight_center_x: f32,
    pub(crate) spotlight_center_y: f32,
    pub(crate) spotlight_half_w: f32,
    pub(crate) spotlight_half_h: f32,
}

pub(crate) fn compute_stage_shell_rect(
    canvas_rect: D2D_RECT_F,
    padding_ratio: f32,
    raw_mode_preview: bool,
) -> D2D_RECT_F {
    let cw = (canvas_rect.right - canvas_rect.left).max(1.0);
    let ch = (canvas_rect.bottom - canvas_rect.top).max(1.0);
    let pad_ratio = if raw_mode_preview {
        0.0
    } else {
        safe_clamp_f32(padding_ratio, 0.0, 0.30)
    };
    let pad_x = cw * pad_ratio * 0.5;
    let pad_y = ch * pad_ratio * 0.5;
    rect_xywh(
        canvas_rect.left + pad_x,
        canvas_rect.top + pad_y,
        (cw - pad_x * 2.0).max(24.0),
        (ch - pad_y * 2.0).max(24.0),
    )
}

fn smoothstep01(t: f32) -> f32 {
    let x = safe_clamp_f32(t, 0.0, 1.0);
    x * x * (3.0 - 2.0 * x)
}

fn evaluate_stage_camera_crop(
    snap: &StudioPreviewSnapshot,
    cur_ms: i64,
    selected_zoom_idx: Option<usize>,
) -> StageCameraView {
    evaluate_stage_camera_crop_for(
        snap.source_width,
        snap.source_height,
        &snap.render_config,
        &snap.timeline,
        snap.raw_mode_preview,
        snap.playing,
        cur_ms,
        selected_zoom_idx,
        snap.evaluated_frame.as_ref(),
    )
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn evaluate_stage_camera_crop_for(
    source_width: u32,
    source_height: u32,
    rc: &StudioRenderConfig,
    timeline: &StudioTimelineData,
    raw_mode_preview: bool,
    playing: bool,
    cur_ms: i64,
    selected_zoom_idx: Option<usize>,
    evaluated_frame: Option<&StudioEvaluatedFrame>,
) -> StageCameraView {
    let sw_u = source_width.max(16);
    let sh_u = source_height.max(16);
    let sw = sw_u as f32;
    let sh = sh_u as f32;

    if raw_mode_preview {
        return StageCameraView {
            zoom: 1.0,
            crop_x: 0.0,
            crop_y: 0.0,
            crop_w: sw,
            crop_h: sh,
            tilt_yaw_deg: 0.0,
            tilt_pitch_deg: 0.0,
            smooth_cursor_x: None,
            smooth_cursor_y: None,
            cursor_kind: None,
            click_scale: 1.0,
            click_tilt_deg: 0.0,
            spotlight_alpha: 0.0,
            spotlight_center_x: sw * 0.5,
            spotlight_center_y: sh * 0.5,
            spotlight_half_w: 0.0,
            spotlight_half_h: 0.0,
        };
    }

    let (smooth_cx, smooth_cy, smooth_kind, click_scale, click_tilt) = match evaluated_frame {
        Some(ev) => (
            rc.smooth_cursor_enabled.then_some(ev.smooth_cursor_x),
            rc.smooth_cursor_enabled.then_some(ev.smooth_cursor_y),
            Some(ev.cursor_kind),
            if ev.click_scale > 0.05 { ev.click_scale } else { 1.0 },
            ev.click_tilt_deg,
        ),
        None => (None, None, None, 1.0, 0.0),
    };

    if rc.zoom_mode == StudioZoomMode::None {
        return StageCameraView {
            zoom: 1.0,
            crop_x: 0.0,
            crop_y: 0.0,
            crop_w: sw,
            crop_h: sh,
            tilt_yaw_deg: 0.0,
            tilt_pitch_deg: 0.0,
            smooth_cursor_x: smooth_cx,
            smooth_cursor_y: smooth_cy,
            cursor_kind: smooth_kind,
            click_scale,
            click_tilt_deg: click_tilt,
            spotlight_alpha: 0.0,
            spotlight_center_x: sw * 0.5,
            spotlight_center_y: sh * 0.5,
            spotlight_half_w: 0.0,
            spotlight_half_h: 0.0,
        };
    }

    // 优先消费预烘焙弹簧帧态（与 P4 导出同源 8 路临界阻尼弹簧 + 三脚架锁镜 + 3D 微倾 + 局部聚光）
    if let Some(ev) = evaluated_frame
        && (playing || ev.camera.zoom > 1.01 || selected_zoom_idx.is_none())
    {
        let (yaw_deg, pitch_deg) = if rc.zoom_mode == StudioZoomMode::Motion3D {
            (ev.camera.tilt_yaw_deg, ev.camera.tilt_pitch_deg)
        } else {
            (0.0, 0.0)
        };
        let spot_alpha = if rc.focus_spotlight_dim > 0.005 {
            ev.spotlight_alpha.clamp(0.0, 0.75)
        } else {
            0.0
        };
        return StageCameraView {
            zoom: ev.camera.zoom.max(1.0),
            crop_x: ev.camera.crop_x,
            crop_y: ev.camera.crop_y,
            crop_w: ev.camera.crop_w.max(2.0),
            crop_h: ev.camera.crop_h.max(2.0),
            tilt_yaw_deg: yaw_deg,
            tilt_pitch_deg: pitch_deg,
            smooth_cursor_x: smooth_cx,
            smooth_cursor_y: smooth_cy,
            cursor_kind: smooth_kind,
            click_scale,
            click_tilt_deg: click_tilt,
            spotlight_alpha: spot_alpha,
            spotlight_center_x: ev.spotlight_center_x,
            spotlight_center_y: ev.spotlight_center_y,
            spotlight_half_w: ev.spotlight_half_w,
            spotlight_half_h: ev.spotlight_half_h,
        };
    }

    let pacing = safe_clamp_f32(rc.zoom_pacing, 0.0, 1.0);
    let ramp_ms = (320.0 - 150.0 * pacing).max(80.0);

    let mut best_weight = 0.0f32;
    let mut best_seg: Option<&StudioZoomSegment> = None;
    for seg in &timeline.zoom_segments {
        if !seg.enabled {
            continue;
        }
        let s = seg.start_ms as f32;
        let e = seg.end_ms.max(seg.start_ms + 1) as f32;
        let t = cur_ms as f32;
        let w = if t >= s && t <= e {
            let in_w = smoothstep01((t - s) / ramp_ms);
            let out_w = smoothstep01((e + ramp_ms - t) / ramp_ms);
            in_w.min(out_w).max(0.25)
        } else if t >= s - ramp_ms && t < s {
            smoothstep01((t - (s - ramp_ms)) / ramp_ms)
        } else if t > e && t <= e + ramp_ms {
            smoothstep01((e + ramp_ms - t) / ramp_ms)
        } else {
            0.0
        };
        if w > best_weight {
            best_weight = w;
            best_seg = Some(seg);
        }
    }

    if best_seg.is_none()
        && !playing
        && let Some(zi) = selected_zoom_idx
        && let Some(seg) = timeline.zoom_segments.get(zi)
    {
        best_seg = Some(seg);
        best_weight = 1.0;
    }

    if let Some(seg) = best_seg
        && best_weight > 0.005
    {
        let target_z = safe_clamp_f32(seg.target_zoom, 1.0, 3.0);
        let z = 1.0 + (target_z - 1.0) * best_weight;
        let target_fx = safe_clamp_f32(seg.focus_x, 0.0, sw);
        let target_fy = safe_clamp_f32(seg.focus_y, 0.0, sh);
        let cx = sw * 0.5 + (target_fx - sw * 0.5) * best_weight;
        let cy = sh * 0.5 + (target_fy - sh * 0.5) * best_weight;
        let cam = resolve_safe_studio_crop_rect(sw_u, sh_u, cx, cy, z);
        let (yaw_deg, pitch_deg) = if rc.zoom_mode == StudioZoomMode::Motion3D && z > 1.02 {
            let norm_dx = safe_clamp_f32((cx - sw * 0.5) / (sw * 0.45).max(1.0), -1.0, 1.0);
            let norm_dy = safe_clamp_f32((cy - sh * 0.5) / (sh * 0.45).max(1.0), -1.0, 1.0);
            if norm_dx.abs() < 0.14 && norm_dy.abs() < 0.14 {
                (3.4 * best_weight, -1.6 * best_weight)
            } else {
                (
                    safe_clamp_f32(-norm_dx * 6.0, -8.0, 8.0) * best_weight,
                    safe_clamp_f32(norm_dy * 4.0, -6.0, 6.0) * best_weight,
                )
            }
        } else {
            (0.0, 0.0)
        };
        let spot_zoom_blend = safe_clamp_f32((cam.zoom - 1.0) / 0.6, 0.0, 1.0);
        return StageCameraView {
            zoom: cam.zoom,
            crop_x: cam.crop_x,
            crop_y: cam.crop_y,
            crop_w: cam.crop_w,
            crop_h: cam.crop_h,
            tilt_yaw_deg: yaw_deg,
            tilt_pitch_deg: pitch_deg,
            smooth_cursor_x: smooth_cx,
            smooth_cursor_y: smooth_cy,
            cursor_kind: smooth_kind,
            click_scale,
            click_tilt_deg: click_tilt,
            spotlight_alpha: safe_clamp_f32(rc.focus_spotlight_dim, 0.0, 0.65) * best_weight,
            spotlight_center_x: cx,
            spotlight_center_y: cy,
            spotlight_half_w: (0.30 * (1.0 - spot_zoom_blend) + 0.42 * spot_zoom_blend) * cam.crop_w,
            spotlight_half_h: (0.32 * (1.0 - spot_zoom_blend) + 0.44 * spot_zoom_blend) * cam.crop_h,
        };
    }

    StageCameraView {
        zoom: 1.0,
        crop_x: 0.0,
        crop_y: 0.0,
        crop_w: sw,
        crop_h: sh,
        tilt_yaw_deg: 0.0,
        tilt_pitch_deg: 0.0,
        smooth_cursor_x: smooth_cx,
        smooth_cursor_y: smooth_cy,
        cursor_kind: smooth_kind,
        click_scale,
        click_tilt_deg: click_tilt,
        spotlight_alpha: 0.0,
        spotlight_center_x: sw * 0.5,
        spotlight_center_y: sh * 0.5,
        spotlight_half_w: 0.0,
        spotlight_half_h: 0.0,
    }
}

#[allow(clippy::too_many_arguments)]
fn draw_stage_cursor_and_ripples(
    gfx: &SharedGraphics,
    rt: &ID2D1RenderTarget,
    brush: &ID2D1SolidColorBrush,
    rc: &StudioRenderConfig,
    timeline: &StudioTimelineData,
    shell_rect: D2D_RECT_F,
    cam: &StageCameraView,
    sw: f32,
    sh: f32,
    cur_ms: i64,
) {
    let sh_w = (shell_rect.right - shell_rect.left).max(1.0);
    let sh_h = (shell_rect.bottom - shell_rect.top).max(1.0);
    let scale = safe_clamp_f32(rc.cursor_scale, 0.5, 3.0);

    if rc.show_click_ripple {
        for clk in &timeline.click_events {
            let dt = cur_ms - clk.pts_ms;
            if !(0..=450).contains(&dt) {
                continue;
            }
            let p = (dt as f32) / 450.0;
            let u = (clk.x - cam.crop_x) / cam.crop_w.max(1.0);
            let v = (clk.y - cam.crop_y) / cam.crop_h.max(1.0);
            if !(-0.1..=1.1).contains(&u) || !(-0.1..=1.1).contains(&v) {
                continue;
            }
            let rx = shell_rect.left + u * sh_w;
            let ry = shell_rect.top + v * sh_h;
            let ring_r = (7.0 + 24.0 * (1.0 - (1.0 - p).powi(2))) * scale.sqrt();
            let mut col = if clk.is_right {
                rgba_u32(0xFFF59E0B)
            } else {
                rgba_u32(0xFF38BDF8)
            };
            col.a = (1.0 - p) * 0.85;
            let stroke_w = match rc.click_effect_style {
                StudioClickEffectStyle::SoftTouch => 1.6,
                StudioClickEffectStyle::TactileOnly => 1.2,
                _ => 2.4,
            };
            let ell = D2D1_ELLIPSE {
                point: pt(rx, ry),
                radiusX: ring_r,
                radiusY: ring_r,
            };
            unsafe {
                brush.SetColor(&col);
                rt.DrawEllipse(&ell, brush, stroke_w, None);
            }
            if rc.click_effect_style == StudioClickEffectStyle::DualRipple && p > 0.12 {
                let inner_r = ring_r * 0.58;
                let ell2 = D2D1_ELLIPSE {
                    point: pt(rx, ry),
                    radiusX: inner_r,
                    radiusY: inner_r,
                };
                col.a *= 0.65;
                unsafe {
                    brush.SetColor(&col);
                    rt.DrawEllipse(&ell2, brush, 1.5, None);
                }
            }
        }
    }

    let sampled = if let (Some(sx), Some(sy)) = (cam.smooth_cursor_x, cam.smooth_cursor_y)
        && rc.smooth_cursor_enabled
    {
        Some((
            safe_clamp_f32(sx, 0.0, sw),
            safe_clamp_f32(sy, 0.0, sh),
            cam.cursor_kind.unwrap_or(StudioCursorKind::Arrow),
        ))
    } else {
        sample_cursor_position(&timeline.cursor_samples, cur_ms, sw, sh)
    };

    if let Some((cx_src, cy_src, kind)) = sampled
        && kind != StudioCursorKind::Hidden
    {
        let u = (cx_src - cam.crop_x) / cam.crop_w.max(1.0);
        let v = (cy_src - cam.crop_y) / cam.crop_h.max(1.0);
        if (-0.05..=1.05).contains(&u) && (-0.05..=1.05).contains(&v) {
            let px = shell_rect.left + u * sh_w;
            let py = shell_rect.top + v * sh_h;
            let eff_scale = scale * cam.click_scale.clamp(0.65, 1.35);
            if rc.cursor_highlight_halo {
                let halo_r = 16.0 * eff_scale;
                let ell = D2D1_ELLIPSE {
                    point: pt(px, py),
                    radiusX: halo_r,
                    radiusY: halo_r,
                };
                unsafe {
                    brush.SetColor(&D2D1_COLOR_F {
                        r: 0.25,
                        g: 0.86,
                        b: 1.0,
                        a: 0.26,
                    });
                    rt.FillEllipse(&ell, brush);
                }
            }
            let sz = 13.5 * eff_scale;
            let rot = |dx: f32, dy: f32| {
                let rad = cam.click_tilt_deg.to_radians();
                let (s, c) = rad.sin_cos();
                pt(px + dx * c - dy * s, py + dx * s + dy * c)
            };
            let p0 = pt(px, py);
            let p1 = rot(0.0, sz * 1.15);
            let p2 = rot(sz * 0.34, sz * 0.84);
            let p3 = rot(sz * 0.82, sz * 0.82);
            if let Ok(pg) = unsafe { gfx.d2d_factory.CreatePathGeometry() }
                && let Ok(sink) = unsafe { pg.Open() }
            {
                unsafe {
                    sink.BeginFigure(p0, D2D1_FIGURE_BEGIN_FILLED);
                    sink.AddLines(&[p1, p2, p3]);
                    sink.EndFigure(D2D1_FIGURE_END_CLOSED);
                    if sink.Close().is_ok() {
                        brush.SetColor(&rgba_u32(0xFFFFFFFF));
                        rt.FillGeometry(&pg, brush, None);
                        brush.SetColor(&rgba_u32(0xFF0F172A));
                        rt.DrawGeometry(&pg, brush, 1.4, None);
                    }
                }
            }
        }
    }
}

/// 绘制非焦点局部聚光压暗 (`focus_spotlight_dim` + `spotlight_center_x/y/half_w/half_h`)。
fn draw_stage_focus_spotlight(
    gfx: &SharedGraphics,
    rt: &ID2D1RenderTarget,
    brush: &ID2D1SolidColorBrush,
    shell_rect: D2D_RECT_F,
    cam: &StageCameraView,
) {
    let sh_w = (shell_rect.right - shell_rect.left).max(1.0);
    let sh_h = (shell_rect.bottom - shell_rect.top).max(1.0);
    let u = (cam.spotlight_center_x - cam.crop_x) / cam.crop_w.max(1.0);
    let v = (cam.spotlight_center_y - cam.crop_y) / cam.crop_h.max(1.0);
    let rx = (cam.spotlight_half_w / cam.crop_w.max(1.0)) * sh_w;
    let ry = (cam.spotlight_half_h / cam.crop_h.max(1.0)) * sh_h;
    let sx = shell_rect.left + u * sh_w;
    let sy = shell_rect.top + v * sh_h;
    let spot_rc = D2D_RECT_F {
        left: (sx - rx).clamp(shell_rect.left, shell_rect.right),
        top: (sy - ry).clamp(shell_rect.top, shell_rect.bottom),
        right: (sx + rx).clamp(shell_rect.left, shell_rect.right),
        bottom: (sy + ry).clamp(shell_rect.top, shell_rect.bottom),
    };
    if spot_rc.right <= spot_rc.left + 4.0 || spot_rc.bottom <= spot_rc.top + 4.0 {
        return;
    }
    let spot_r = ((spot_rc.right - spot_rc.left).min(spot_rc.bottom - spot_rc.top) * 0.22)
        .clamp(10.0, 28.0);
    let dim_col = D2D1_COLOR_F {
        r: 0.01,
        g: 0.02,
        b: 0.05,
        a: cam.spotlight_alpha.clamp(0.0, 0.72),
    };
    if let Ok(outer_g) = unsafe { gfx.d2d_factory.CreateRectangleGeometry(&shell_rect) }
        && let Ok(inner_g) =
            unsafe { gfx.d2d_factory.CreateRoundedRectangleGeometry(&rounded_rect(spot_rc, spot_r)) }
        && let Ok(pg) = unsafe { gfx.d2d_factory.CreatePathGeometry() }
        && let Ok(sink) = unsafe { pg.Open() }
    {
        let outer_iface: ID2D1Geometry = outer_g.into();
        let inner_iface: ID2D1Geometry = inner_g.into();
        unsafe {
            if outer_iface
                .CombineWithGeometry(
                    &inner_iface,
                    D2D1_COMBINE_MODE_EXCLUDE,
                    None,
                    0.25,
                    &sink,
                )
                .is_ok()
                && sink.Close().is_ok()
            {
                brush.SetColor(&dim_col);
                rt.FillGeometry(&pg, brush, None);
            }
            brush.SetColor(&D2D1_COLOR_F {
                r: 1.0,
                g: 1.0,
                b: 1.0,
                a: (cam.spotlight_alpha * 0.35).clamp(0.04, 0.22),
            });
            rt.DrawRoundedRectangle(&rounded_rect(spot_rc, spot_r), brush, 1.2, None);
        }
    }
}

/// 1:1 复刻 `v1.7.25` 拖拽准星「全景光学取景框 (Panoramic Optical Viewfinder)」。
#[allow(clippy::too_many_arguments)]
fn draw_stage_panoramic_viewfinder(
    gfx: &SharedGraphics,
    rt: &ID2D1RenderTarget,
    brush: &ID2D1SolidColorBrush,
    pal: &StudioUiPalette,
    shell_rect: D2D_RECT_F,
    cam: &StageCameraView,
    sw: f32,
    sh: f32,
    seg: &StudioZoomSegment,
    dragging: bool,
) {
    let sh_w = (shell_rect.right - shell_rect.left).max(1.0);
    let sh_h = (shell_rect.bottom - shell_rect.top).max(1.0);
    let fx_src = safe_clamp_f32(seg.focus_x, 0.0, sw);
    let fy_src = safe_clamp_f32(seg.focus_y, 0.0, sh);
    let u = (fx_src - cam.crop_x) / cam.crop_w.max(1.0);
    let v = (fy_src - cam.crop_y) / cam.crop_h.max(1.0);
    let fx = shell_rect.left + safe_clamp_f32(u, 0.0, 1.0) * sh_w;
    let fy = shell_rect.top + safe_clamp_f32(v, 0.0, 1.0) * sh_h;

    let z_val = safe_clamp_f32(seg.target_zoom, 1.0, 3.0);
    let fov_cam = resolve_safe_studio_crop_rect(sw.round() as u32, sh.round() as u32, fx_src, fy_src, z_val);
    let x0 = shell_rect.left + ((fov_cam.crop_x - cam.crop_x) / cam.crop_w.max(1.0)) * sh_w;
    let y0 = shell_rect.top + ((fov_cam.crop_y - cam.crop_y) / cam.crop_h.max(1.0)) * sh_h;
    let x1 = shell_rect.left
        + ((fov_cam.crop_x + fov_cam.crop_w - cam.crop_x) / cam.crop_w.max(1.0)) * sh_w;
    let y1 = shell_rect.top
        + ((fov_cam.crop_y + fov_cam.crop_h - cam.crop_y) / cam.crop_h.max(1.0)) * sh_h;
    let vf_rc = D2D_RECT_F {
        left: x0.clamp(shell_rect.left, shell_rect.right),
        top: y0.clamp(shell_rect.top, shell_rect.bottom),
        right: x1.clamp(shell_rect.left, shell_rect.right),
        bottom: y1.clamp(shell_rect.top, shell_rect.bottom),
    };

    if dragging && vf_rc.right > vf_rc.left + 8.0 && vf_rc.bottom > vf_rc.top + 8.0 {
        if let Ok(outer_g) = unsafe { gfx.d2d_factory.CreateRectangleGeometry(&shell_rect) }
            && let Ok(inner_g) =
                unsafe { gfx.d2d_factory.CreateRoundedRectangleGeometry(&rounded_rect(vf_rc, 6.0)) }
            && let Ok(pg) = unsafe { gfx.d2d_factory.CreatePathGeometry() }
            && let Ok(sink) = unsafe { pg.Open() }
        {
            let outer_iface: ID2D1Geometry = outer_g.into();
            let inner_iface: ID2D1Geometry = inner_g.into();
            unsafe {
                if outer_iface
                    .CombineWithGeometry(
                        &inner_iface,
                        D2D1_COMBINE_MODE_EXCLUDE,
                        None,
                        0.25,
                        &sink,
                    )
                    .is_ok()
                    && sink.Close().is_ok()
                {
                    brush.SetColor(&D2D1_COLOR_F {
                        r: 0.01,
                        g: 0.02,
                        b: 0.05,
                        a: 0.28,
                    });
                    rt.FillGeometry(&pg, brush, None);
                }
            }
        }
        unsafe {
            brush.SetColor(&with_alpha(pal.accent, 0.72));
            rt.DrawRoundedRectangle(&rounded_rect(vf_rc, 6.0), brush, 1.4, None);
        }
        let brk = 12.0f32.min((vf_rc.right - vf_rc.left) * 0.25).min((vf_rc.bottom - vf_rc.top) * 0.25);
        unsafe {
            brush.SetColor(&pal.accent);
            for (cx, cy, dx, dy) in [
                (vf_rc.left, vf_rc.top, brk, brk),
                (vf_rc.right, vf_rc.top, -brk, brk),
                (vf_rc.left, vf_rc.bottom, brk, -brk),
                (vf_rc.right, vf_rc.bottom, -brk, -brk),
            ] {
                rt.DrawLine(pt(cx, cy), pt(cx + dx, cy), brush, 2.2, None);
                rt.DrawLine(pt(cx, cy), pt(cx, cy + dy), brush, 2.2, None);
            }
        }
        let badge_txt = OverlayI18n::global()
            .tr("运镜特写视野 %.1fx", "Zoom Frame %.1fx")
            .replacen("%.1f", &format!("{z_val:.1}"), 1);
        let bw = (badge_txt.chars().count() as f32 * 8.2 + 22.0).clamp(112.0, 220.0);
        let bx = (vf_rc.left + 8.0).min((shell_rect.right - bw - 8.0).max(shell_rect.left + 4.0));
        let by = if vf_rc.top - 26.0 >= shell_rect.top + 4.0 {
            vf_rc.top - 26.0
        } else {
            vf_rc.top + 8.0
        };
        let badge_rc = rect_xywh(bx, by, bw, 22.0);
        fill_stroke_pill(
            rt,
            brush,
            badge_rc,
            11.0,
            with_alpha(pal.panel_bg, 0.92),
            with_alpha(pal.accent, 0.85),
            1.1,
        );
        draw_studio_text(
            gfx,
            rt,
            &badge_txt,
            badge_rc,
            11.8,
            pal.text_primary,
            TextAlign::Center,
            TextParaAlign::Center,
            TextWeight::SemiBold,
            true,
        );
    }

    let ret = rect_xywh(fx - 14.0, fy - 14.0, 28.0, 28.0);
    fill_stroke_pill(
        rt,
        brush,
        ret,
        14.0,
        D2D1_COLOR_F {
            r: 0.0,
            g: 0.0,
            b: 0.0,
            a: 0.20,
        },
        pal.accent,
        2.0,
    );
    fill_pill(rt, brush, rect_xywh(fx - 3.0, fy - 3.0, 6.0, 6.0), 3.0, pal.accent);
}

fn sample_cursor_position(
    samples: &[StudioCursorSample],
    pts_ms: i64,
    sw: f32,
    sh: f32,
) -> Option<(f32, f32, StudioCursorKind)> {
    if samples.is_empty() {
        return None;
    }
    if pts_ms <= samples[0].pts_ms {
        let s = samples[0];
        return Some((
            safe_clamp_f32(s.x, 0.0, sw),
            safe_clamp_f32(s.y, 0.0, sh),
            s.kind,
        ));
    }
    for pair in samples.windows(2) {
        let a = pair[0];
        let b = pair[1];
        if pts_ms >= a.pts_ms && pts_ms <= b.pts_ms {
            let span = (b.pts_ms - a.pts_ms).max(1) as f32;
            let t = safe_clamp_f32((pts_ms - a.pts_ms) as f32 / span, 0.0, 1.0);
            let x = a.x + (b.x - a.x) * t;
            let y = a.y + (b.y - a.y) * t;
            return Some((
                safe_clamp_f32(x, 0.0, sw),
                safe_clamp_f32(y, 0.0, sh),
                a.kind,
            ));
        }
    }
    let last = *samples.last()?;
    Some((
        safe_clamp_f32(last.x, 0.0, sw),
        safe_clamp_f32(last.y, 0.0, sh),
        last.kind,
    ))
}

pub(crate) fn backdrop_preset_by_key(key: &str) -> &'static StudioBackdropPreset {
    let low = key.trim().to_ascii_lowercase();
    if let Some(rest) = low.strip_prefix("preset_")
        && let Ok(idx) = rest.parse::<usize>()
        && let Some(p) = t3k_capture_record::STUDIO_BACKDROP_PRESETS.get(idx)
    {
        return p;
    }
    resolve_studio_backdrop_preset(key)
}

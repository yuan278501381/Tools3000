//! Phase 3 视觉像素级离线自检入口 (`--snapshot-phase3`)。
//!
//! 直接复用 `visual_snapshot.rs` D2D 离屏预乘合成管线与 M1/M2/M3 真实渲染函数
//! (`render_studio_preview_snapshot_to_d2d` / `render_ocr_workbench_snapshot_to_d2d` /
//! `render_scroll_capture_snapshot_to_d2d` / `render_collage_editor_snapshot_to_d2d`)，
//! 在 1920x1080 拟真桌面底图上一次性生成 4 张高清 PNG 快照：
//! 1. `studio_preview_dark.png`
//! 2. `ocr_workbench_split.png`
//! 3. `scroll_capture_dock_bar.png`
//! 4. `collage_editor_grid.png`

use std::path::Path;

use t3k_capture_record::{
    StudioAnnotationItem, StudioAnnotationKind, StudioExportOptions, StudioPreviewCanvasDimensions,
    StudioRenderConfig, StudioTimelineData, StudioVideoClip, StudioZoomMode, StudioZoomSegment,
};
use t3k_capture_scroll::{
    CollageBackgroundStyle, CollageLayoutMode, CollageStyleOptions, CollageTileItem,
};
use t3k_graphics::{ColorF, ImageBuf, PixelFormat, PointF, RectF, RectI, VectorIconId};
use t3k_logging::{t3k_error, t3k_info};
use t3k_ocr::policy::paragraph_merge::{OcrLineBreakMode, OcrTextSource};
use t3k_ocr::types::{OcrImage, OcrPixelFormat, OcrResult, PixelRect};
use t3k_ocr::ui::result_window::{OcrInPlaceStyle, OcrViewMode};
use t3k_system::SurfaceMaterialKind;
use windows::Win32::Graphics::Direct2D::Common::{D2D_RECT_F, D2D1_COLOR_F, D2D1_GRADIENT_STOP};
use windows::Win32::Graphics::Direct2D::{
    D2D1_ELLIPSE, D2D1_EXTEND_MODE_CLAMP, D2D1_GAMMA_2_2, D2D1_LINEAR_GRADIENT_BRUSH_PROPERTIES,
    ID2D1RenderTarget,
};
use windows::Win32::System::Com::{COINIT_APARTMENTTHREADED, CoInitializeEx, CoUninitialize};
use windows_numerics::Vector2;

use crate::capture::collage_editor::{CollageEditorWindow, render_collage_editor_snapshot_to_d2d};
use crate::capture::scroll_overlay::{
    ScrollCaptureOverlay, ScrollCropRange, ScrollOverlayMode, ScrollRuntimeState,
    render_scroll_capture_snapshot_to_d2d,
};
use crate::native_win::{
    TextDrawOptions, crop_image_buf, draw_themed_text_with_options_d2d, render_vector_icon_d2d,
};
use crate::overlay_i18n::OverlayI18n;
use crate::render::d2d::{
    SharedGraphics, TextAlign, TextParaAlign, TextWeight, rect_f, rounded_rect,
};
use crate::studio_ocr::ocr_result::canvas_view::build_ocr_line_boxes;
use crate::studio_ocr::ocr_result::{
    OcrResultWindow, render_ocr_workbench_snapshot_to_d2d, workbench_pane,
};
use crate::studio_ocr::studio_preview::drawers::{BackdropCategory, DrawerTab};
use crate::studio_ocr::studio_preview::{
    StudioPreviewSnapshot, render_studio_preview_snapshot_to_d2d,
};
use crate::theme_sync::OverlayThemeHub;
use crate::visual_snapshot::{
    apply_snapshot_theme, build_frosted_ctx_for_region, build_simulated_desktop_bg,
    composite_premul_onto, render_d2d_offscreen_premul, save_image_png,
};

const CANVAS_W: u32 = 1920;
const CANVAS_H: u32 = 1080;

#[inline]
fn color_to_d2d(c: ColorF) -> D2D1_COLOR_F {
    D2D1_COLOR_F { r: c.r, g: c.g, b: c.b, a: c.a }
}

#[allow(clippy::too_many_arguments)]
fn fill_round(rt: &ID2D1RenderTarget, l: f32, t: f32, r: f32, b: f32, rad: f32, hex: u32, al: f32) {
    unsafe {
        if let Ok(br) = rt.CreateSolidColorBrush(&color_to_d2d(ColorF::from_hex(hex, al)), None) {
            rt.FillRoundedRectangle(&rounded_rect(rect_f(l, t, r, b), rad), &br);
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn stroke_round(
    rt: &ID2D1RenderTarget,
    l: f32,
    t: f32,
    r: f32,
    b: f32,
    rad: f32,
    hex: u32,
    al: f32,
    w: f32,
) {
    unsafe {
        if let Ok(br) = rt.CreateSolidColorBrush(&color_to_d2d(ColorF::from_hex(hex, al)), None) {
            rt.DrawRoundedRectangle(&rounded_rect(rect_f(l, t, r, b), rad), &br, w, None);
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn draw_txt(
    gfx: &SharedGraphics,
    rt: &ID2D1RenderTarget,
    text: &str,
    rc: RectF,
    hex: u32,
    px: f32,
    wt: TextWeight,
    align: TextAlign,
    mono: bool,
) {
    draw_themed_text_with_options_d2d(
        gfx,
        rt,
        text,
        rc,
        ColorF::from_hex(hex, 1.0),
        px.max(11.8),
        wt,
        align,
        TextParaAlign::Center,
        &TextDrawOptions {
            font_family: if mono { Some("Consolas") } else { None },
            wrap: false,
            ellipsis: true,
            respect_text_scale: false,
            allow_rtl: false,
            ..Default::default()
        },
    );
}

fn build_studio_demo_stage_frame(gfx: &SharedGraphics, w: u32, h: u32) -> Result<ImageBuf, String> {
    render_d2d_offscreen_premul(gfx, w, h, |rt| {
        let fw = w as f32;
        let fh = h as f32;
        fill_round(rt, 0.0, 0.0, fw, fh, 0.0, 0x0F172A, 1.0);
        // 顶部窗口栏
        fill_round(rt, 16.0, 14.0, fw - 16.0, fh - 14.0, 12.0, 0x161E2E, 1.0);
        stroke_round(rt, 16.0, 14.0, fw - 16.0, fh - 14.0, 12.0, 0x334155, 0.85, 1.0);
        fill_round(rt, 16.0, 14.0, fw - 16.0, 56.0, 12.0, 0x1E293B, 1.0);
        for (idx, dot_hex) in [0xEF4444u32, 0xF59E0B, 0x10B981].iter().enumerate() {
            unsafe {
                if let Ok(b) = rt.CreateSolidColorBrush(&color_to_d2d(ColorF::from_hex(*dot_hex, 0.95)), None) {
                    rt.FillEllipse(
                        &D2D1_ELLIPSE {
                            point: Vector2 { x: 38.0 + (idx as f32) * 18.0, y: 35.0 },
                            radiusX: 5.5,
                            radiusY: 5.5,
                        },
                        &b,
                    );
                }
            }
        }
        draw_txt(
            gfx,
            rt,
            "Tools3000 Rust Studio · 实时录屏与运镜演示工作区",
            RectF::new(108.0, 20.0, fw - 140.0, 50.0),
            0xE2E8F0,
            13.5,
            TextWeight::SemiBold,
            TextAlign::Leading,
            false,
        );
        // 左侧导航
        fill_round(rt, 28.0, 70.0, 214.0, fh - 28.0, 10.0, 0x0F172A, 0.88);
        let nav_items = [
            ("实时性能概览", true),
            ("Direct2D 渲染管线", false),
            ("智能运镜曲线", false),
            ("音频双轨波形", false),
            ("GPU 编码导出", false),
        ];
        for (i, (lbl, act)) in nav_items.iter().enumerate() {
            let y0 = 84.0 + (i as f32) * 42.0;
            if *act {
                fill_round(rt, 36.0, y0, 206.0, y0 + 34.0, 8.0, 0x2563EB, 0.28);
                stroke_round(rt, 36.0, y0, 206.0, y0 + 34.0, 8.0, 0x60A5FA, 0.65, 1.0);
            }
            draw_txt(
                gfx,
                rt,
                lbl,
                RectF::new(48.0, y0, 198.0, y0 + 34.0),
                if *act { 0xEFF6FF } else { 0x94A3B8 },
                12.4,
                if *act { TextWeight::SemiBold } else { TextWeight::Medium },
                TextAlign::Leading,
                false,
            );
        }
        // 右侧主面板：3 枚 KPI + 柱状图 + 代码片
        let cl = 232.0;
        let cr = fw - 30.0;
        let kw = (cr - cl - 24.0) / 3.0;
        for (i, (title, val, hex)) in [
            ("采集帧率", "60.0 FPS", 0x38BDF8u32),
            ("关键帧延迟", "1.42 ms", 0x34D399u32),
            ("H.264 码率", "18.5 Mbps", 0xA78BFAu32),
        ]
        .iter()
        .enumerate()
        {
            let x0 = cl + (i as f32) * (kw + 12.0);
            fill_round(rt, x0, 70.0, x0 + kw, 148.0, 10.0, 0x1E293B, 0.92);
            fill_round(rt, x0, 82.0, x0 + 4.5, 136.0, 2.0, *hex, 1.0);
            draw_txt(gfx, rt, title, RectF::new(x0 + 16.0, 78.0, x0 + kw - 10.0, 104.0), 0x94A3B8, 12.0, TextWeight::Medium, TextAlign::Leading, false);
            draw_txt(gfx, rt, val, RectF::new(x0 + 16.0, 104.0, x0 + kw - 10.0, 140.0), 0xF8FAFC, 18.0, TextWeight::Bold, TextAlign::Leading, false);
        }
        // 图表区
        fill_round(rt, cl, 166.0, cr, fh - 30.0, 10.0, 0x0B1220, 0.92);
        draw_txt(gfx, rt, "帧编码耗时与动态弹簧缩放轨迹 (ms)", RectF::new(cl + 16.0, 176.0, cr - 16.0, 204.0), 0xCBD5E1, 13.0, TextWeight::SemiBold, TextAlign::Leading, false);
        let heights = [0.42f32, 0.58, 0.48, 0.72, 0.88, 0.65, 0.79, 0.92, 0.61, 0.54, 0.84, 0.76];
        let colors = [0x3B82F6u32, 0x0EA5E9, 0x10B981, 0xF59E0B];
        let bar_area_w = cr - cl - 48.0;
        let step_x = bar_area_w / (heights.len() as f32);
        let base_y = fh - 58.0;
        for (idx, hfrac) in heights.iter().enumerate() {
            let bx = cl + 24.0 + (idx as f32) * step_x;
            let bw = (step_x * 0.62).min(28.0);
            let bh = (base_y - 220.0) * (*hfrac);
            fill_round(rt, bx, base_y - bh, bx + bw, base_y, 4.0, colors[idx % colors.len()], 0.92);
        }
    })
}

fn generate_studio_preview_dark(gfx: &SharedGraphics, out_dir: &Path) -> Result<(u64, u32, u32), String> {
    apply_snapshot_theme(true, SurfaceMaterialKind::Mica, "mica");
    let mut canvas = build_simulated_desktop_bg(gfx, CANVAS_W, CANVAS_H, true)?;
    let stage_w = 960u32;
    let stage_h = 540u32;
    let stage_img = build_studio_demo_stage_frame(gfx, stage_w, stage_h)?;

    // 2048 桶真实抑扬顿挫人声包络（含清晰说话起伏与 1.4s 静音气口，用于完整验收雕刻声学山峦波形）
    let mut peaks = vec![0.004f32; 2048];
    for (i, slot) in peaks.iter_mut().enumerate() {
        let u = (i as f32) / 2048.0;
        for &(s, e, amp) in &[
            (0.03f32, 0.27f32, 0.80f32),
            (0.38, 0.56, 0.88),
            (0.68, 0.83, 0.74),
            (0.86, 0.97, 0.66),
        ] {
            if u >= s && u <= e {
                let loc = (u - s) / (e - s);
                let env = (loc * std::f32::consts::PI).sin().powf(0.45);
                let mod_v = 0.44 + 0.34 * (u * 76.0).sin().abs() + 0.22 * (u * 184.0).cos().abs();
                *slot = (0.04 + amp * env * mod_v).clamp(0.0, 0.95);
                break;
            }
        }
    }

    let mut cfg = StudioRenderConfig {
        auto_zoom_enabled: true,
        zoom_mode: StudioZoomMode::Motion3D,
        default_zoom_factor: 1.55,
        background_preset_key: "blossom_silk".to_string(),
        corner_radius: 16.0,
        shadow_intensity: 0.76,
        padding_ratio: 0.088,
        smooth_cursor_enabled: true,
        cursor_scale: 1.35,
        show_click_ripple: true,
        ..Default::default()
    };
    cfg.watermark.enabled = true;
    cfg.watermark.text_template = "Tools3000 演播室".to_string();

    let timeline = StudioTimelineData {
        region_x: 0,
        region_y: 0,
        source_width: 1920,
        source_height: 1080,
        fps: 60,
        duration_ms: 12_400,
        zoom_segments: vec![
            StudioZoomSegment {
                start_ms: 2_100,
                end_ms: 6_200,
                focus_x: (stage_w as f32) * 0.54,
                focus_y: (stage_h as f32) * 0.48,
                target_zoom: 1.24,
                enabled: true,
                manual_inserted: false,
            },
            StudioZoomSegment {
                start_ms: 7_800,
                end_ms: 10_600,
                focus_x: (stage_w as f32) * 0.38,
                focus_y: (stage_h as f32) * 0.42,
                target_zoom: 1.65,
                enabled: true,
                manual_inserted: true,
            },
        ],
        annotations: vec![
            StudioAnnotationItem {
                kind: StudioAnnotationKind::Rectangle,
                start_ms: 1_500,
                end_ms: 7_200,
                x0: 0.25,
                y0: 0.34,
                x1: 0.88,
                y1: 0.88,
                color_hex: "#38BDF8".to_string(),
                text: "渲染管线峰值区间".to_string(),
                stroke_width: 3.0,
                enabled: true,
                custom_step_text: false,
            },
            StudioAnnotationItem {
                kind: StudioAnnotationKind::Text,
                start_ms: 3_000,
                end_ms: 9_800,
                x0: 0.52,
                y0: 0.20,
                x1: 0.78,
                y1: 0.31,
                color_hex: "#F59E0B".to_string(),
                text: "60 FPS 零丢帧".to_string(),
                stroke_width: 2.5,
                enabled: true,
                custom_step_text: false,
            },
        ],
        audio_waveform_peaks: peaks.clone(),
        ..Default::default()
    };

    let snap = StudioPreviewSnapshot {
        raw_video_path: "Tools3000_架构演进演示.mp4".to_string(),
        source_width: stage_w,
        source_height: stage_h,
        preview_canvas: StudioPreviewCanvasDimensions {
            width: 1380,
            height: 850,
        },
        preparing_session: false,
        playing: false,
        playhead_sec: 4.15,
        duration_sec: 12.4,
        playback_speed: 1.0,
        loop_playback: false,
        preview_volume: 0.9,
        preview_muted: false,
        has_audio: true,
        audio_gain: 1.0,
        mic_gain: 0.85,
        timeline,
        video_clips: vec![
            StudioVideoClip { src_start_ms: 0, src_end_ms: 6_800, speed: 1.0 },
            StudioVideoClip { src_start_ms: 6_800, src_end_ms: 12_400, speed: 1.25 },
        ],
        render_config: cfg,
        export_opts: StudioExportOptions::default(),
        export_dir: r"C:\Users\Tools3000\Videos".to_string(),
        export_name: "Tools3000_架构演进演示".to_string(),
        active_drawer: DrawerTab::Background,
        drawer_collapsed: false,
        backdrop_category: BackdropCategory::All,
        waveform_peaks: peaks,
        stage_preview_bgra: Some((stage_w, stage_h, stage_img.as_bytes().to_vec())),
        ..Default::default()
    };

    let win_w = 1440u32;
    let win_h = 880u32;
    let win_img = render_d2d_offscreen_premul(gfx, win_w, win_h, |rt| {
        let rc = D2D_RECT_F {
            left: 0.0,
            top: 0.0,
            right: win_w as f32,
            bottom: win_h as f32,
        };
        if let Err(err) = render_studio_preview_snapshot_to_d2d(gfx, rt, rc, &snap) {
            t3k_error!("render_studio_preview_snapshot_to_d2d failed: {err}");
        }
    })?;
    composite_premul_onto(&mut canvas, &win_img, ((CANVAS_W - win_w) / 2) as i32, ((CANVAS_H - win_h) / 2) as i32);
    let out_path = out_dir.join("studio_preview_dark.png");
    let bytes = save_image_png(&canvas, &out_path)?;
    Ok((bytes, CANVAS_W, CANVAS_H))
}

fn build_ocr_demo_document(gfx: &SharedGraphics) -> Result<(OcrImage, Vec<OcrResult>), String> {
    let w = 740u32;
    let h = 540u32;
    let img_premul = render_d2d_offscreen_premul(gfx, w, h, |rt| {
        let fw = w as f32;
        let fh = h as f32;
        fill_round(rt, 0.0, 0.0, fw, fh, 0.0, 0xFFFFFF, 1.0);
        // 顶部蓝色报告头
        fill_round(rt, 24.0, 20.0, fw - 24.0, 102.0, 10.0, 0xEFF6FF, 1.0);
        stroke_round(rt, 24.0, 20.0, fw - 24.0, 102.0, 10.0, 0xBFDBFE, 1.0, 1.0);
        draw_txt(
            gfx,
            rt,
            "Tools3000 架构升级与 OCR 性能基准清单",
            RectF::new(40.0, 30.0, fw - 40.0, 62.0),
            0x0F172A,
            19.0,
            TextWeight::Bold,
            TextAlign::Leading,
            false,
        );
        draw_txt(
            gfx,
            rt,
            "版本: v3.4.0-rust | 渲染通道: Direct2D + ClearType | 测试日期: 2026-12-28",
            RectF::new(40.0, 66.0, fw - 40.0, 92.0),
            0x475569,
            12.8,
            TextWeight::Medium,
            TextAlign::Leading,
            false,
        );

        // 表格区域
        fill_round(rt, 24.0, 124.0, fw - 24.0, 336.0, 8.0, 0xF8FAFC, 1.0);
        stroke_round(rt, 24.0, 124.0, fw - 24.0, 336.0, 8.0, 0xCBD5E1, 1.0, 1.0);
        fill_round(rt, 24.0, 124.0, fw - 24.0, 166.0, 8.0, 0xE2E8F0, 1.0);

        let cols = [40.0f32, 230.0, 440.0, 585.0];
        let headers = ["子系统模块", "加速方案", "平均耗时", "吞吐状态"];
        for (c, htxt) in headers.iter().enumerate() {
            draw_txt(
                gfx,
                rt,
                htxt,
                RectF::new(cols[c], 128.0, cols[c] + 165.0, 162.0),
                0x0F172A,
                13.5,
                TextWeight::Bold,
                TextAlign::Leading,
                false,
            );
        }
        let rows = [
            ["OCR 对照工作台", "Direct2D 分屏渲染", "28 ms", "正常 (60Hz)"],
            ["PP-OCRv6 引擎", "ONNX + SimSIMD", "34 ms", "高精度 99.2%"],
            ["长截图拼接流", "1D/2D 特征对齐", "19 ms", "零接缝断层"],
            ["演播室合成导出", "MediaFoundation 硬编", "142 ms", "4K 60fps 就绪"],
        ];
        for (r_idx, row) in rows.iter().enumerate() {
            let y0 = 172.0 + (r_idx as f32) * 40.0;
            if r_idx % 2 == 1 {
                fill_round(rt, 28.0, y0, fw - 28.0, y0 + 36.0, 4.0, 0xF1F5F9, 1.0);
            }
            for (c, cell) in row.iter().enumerate() {
                draw_txt(
                    gfx,
                    rt,
                    cell,
                    RectF::new(cols[c], y0, cols[c] + 170.0, y0 + 34.0),
                    0x1E293B,
                    12.8,
                    TextWeight::Medium,
                    TextAlign::Leading,
                    false,
                );
            }
        }

        // 底部摘要段落
        fill_round(rt, 24.0, 356.0, fw - 24.0, 512.0, 8.0, 0xF0FDF4, 1.0);
        stroke_round(rt, 24.0, 356.0, fw - 24.0, 512.0, 8.0, 0xBBF7D0, 1.0, 1.0);
        draw_txt(
            gfx,
            rt,
            "摘要结论: Direct2D 工作台已接管原位高亮、正则查找替换与表格一键导出。",
            RectF::new(40.0, 372.0, fw - 40.0, 404.0),
            0x14532D,
            13.2,
            TextWeight::SemiBold,
            TextAlign::Leading,
            false,
        );
        draw_txt(
            gfx,
            rt,
            "支持按住 Tab 瞬时切换原图对照，双击译文块即可复制到剪贴板。",
            RectF::new(40.0, 412.0, fw - 40.0, 444.0),
            0x166534,
            12.8,
            TextWeight::Medium,
            TextAlign::Leading,
            false,
        );
        draw_txt(
            gfx,
            rt,
            "Contact: support@tools3000.dev  |  License: GPL-3.0",
            RectF::new(40.0, 456.0, fw - 40.0, 488.0),
            0x334155,
            12.2,
            TextWeight::Medium,
            TextAlign::Leading,
            true,
        );
    })?;

    let straight = img_premul.convert_to(PixelFormat::Bgra8Straight);
    let ocr_img = OcrImage {
        width: w,
        height: h,
        format: OcrPixelFormat::Bgra8,
        data: straight.as_bytes().to_vec(),
    };

    let lines = vec![
        OcrResult::new("Tools3000 架构升级与 OCR 性能基准清单", 0.99, PixelRect::new(40, 32, 430, 28)),
        OcrResult::new("版本: v3.4.0-rust | 渲染通道: Direct2D + ClearType | 测试日期: 2026-12-28", 0.98, PixelRect::new(40, 68, 620, 22)),
        OcrResult::new("子系统模块", 0.99, PixelRect::new(40, 132, 110, 24)),
        OcrResult::new("加速方案", 0.99, PixelRect::new(230, 132, 95, 24)),
        OcrResult::new("平均耗时", 0.99, PixelRect::new(440, 132, 95, 24)),
        OcrResult::new("吞吐状态", 0.99, PixelRect::new(585, 132, 95, 24)),
        OcrResult::new("OCR 对照工作台", 0.98, PixelRect::new(40, 178, 135, 22)),
        OcrResult::new("Direct2D 分屏渲染", 0.98, PixelRect::new(230, 178, 155, 22)),
        OcrResult::new("28 ms", 0.99, PixelRect::new(440, 178, 65, 22)),
        OcrResult::new("正常 (60Hz)", 0.97, PixelRect::new(585, 178, 105, 22)),
        OcrResult::new("PP-OCRv6 引擎", 0.98, PixelRect::new(40, 218, 130, 22)),
        OcrResult::new("ONNX + SimSIMD", 0.99, PixelRect::new(230, 218, 145, 22)),
        OcrResult::new("34 ms", 0.99, PixelRect::new(440, 218, 65, 22)),
        OcrResult::new("高精度 99.2%", 0.98, PixelRect::new(585, 218, 115, 22)),
        OcrResult::new("长截图拼接流", 0.98, PixelRect::new(40, 258, 120, 22)),
        OcrResult::new("1D/2D 特征对齐", 0.97, PixelRect::new(230, 258, 140, 22)),
        OcrResult::new("19 ms", 0.99, PixelRect::new(440, 258, 65, 22)),
        OcrResult::new("零接缝断层", 0.98, PixelRect::new(585, 258, 100, 22)),
        OcrResult::new("演播室合成导出", 0.98, PixelRect::new(40, 298, 135, 22)),
        OcrResult::new("MediaFoundation 硬编", 0.97, PixelRect::new(230, 298, 175, 22)),
        OcrResult::new("142 ms", 0.99, PixelRect::new(440, 298, 72, 22)),
        OcrResult::new("4K 60fps 就绪", 0.98, PixelRect::new(585, 298, 115, 22)),
        OcrResult::new("摘要结论: Direct2D 工作台已接管原位高亮、正则查找替换与表格一键导出。", 0.99, PixelRect::new(40, 376, 610, 24)),
        OcrResult::new("支持按住 Tab 瞬时切换原图对照，双击译文块即可复制到剪贴板。", 0.98, PixelRect::new(40, 416, 560, 22)),
        OcrResult::new("Contact: support@tools3000.dev  |  License: GPL-3.0", 0.99, PixelRect::new(40, 460, 480, 22)),
    ];
    Ok((ocr_img, lines))
}

fn generate_ocr_workbench_split(gfx: &SharedGraphics, out_dir: &Path) -> Result<(u64, u32, u32), String> {
    apply_snapshot_theme(false, SurfaceMaterialKind::Mica, "frosted");
    let mut canvas = build_simulated_desktop_bg(gfx, CANVAS_W, CANVAS_H, false)?;
    let (ocr_img, lines) = build_ocr_demo_document(gfx)?;
    let bgra_buf = ImageBuf::from_vec(
        ocr_img.width,
        ocr_img.height,
        (ocr_img.width as usize) * 4,
        PixelFormat::Bgra8Straight,
        ocr_img.data.clone(),
    );

    let mut win = OcrResultWindow {
        visible: true,
        view_mode: OcrViewMode::Split,
        inplace_style: OcrInPlaceStyle::Overlay,
        active_engine: "ppocr_v6_medium".to_string(),
        elapsed_ms: 34,
        source_lang_label: "zh-CN".to_string(),
        target_lang_label: "en-US".to_string(),
        show_find_bar: true,
        search_query: "Direct2D".to_string(),
        replace_pattern: "D2D1RenderTarget".to_string(),
        ocr_lines: lines.clone(),
        ocr_line_boxes: build_ocr_line_boxes(&lines),
        selected_canvas_lines: vec![0, 7],
        cached_source_bgra: bgra_buf,
        image: Some(ocr_img),
        ..Default::default()
    };
    let raw_text = lines
        .iter()
        .map(|l| l.text.as_str())
        .collect::<Vec<_>>()
        .join("\n");
    win.document.load(
        lines,
        raw_text,
        OcrTextSource::Body,
        OcrLineBreakMode::Preserve,
        false,
    );
    workbench_pane::recompute_find_matches(&mut win);

    let win_w = 1340u32;
    let win_h = 820u32;
    let palette = OverlayThemeHub::global().current_palette();
    let win_img = render_d2d_offscreen_premul(gfx, win_w, win_h, |rt| {
        render_ocr_workbench_snapshot_to_d2d(
            gfx,
            rt,
            RectF::new(0.0, 0.0, win_w as f32, win_h as f32),
            &mut win,
            &palette,
        );
    })?;

    composite_premul_onto(&mut canvas, &win_img, ((CANVAS_W - win_w) / 2) as i32, ((CANVAS_H - win_h) / 2) as i32);
    let out_path = out_dir.join("ocr_workbench_split.png");
    let bytes = save_image_png(&canvas, &out_path)?;
    Ok((bytes, CANVAS_W, CANVAS_H))
}

fn build_tall_webpage_doc(gfx: &SharedGraphics, w: u32, h: u32) -> Result<ImageBuf, String> {
    let img = render_d2d_offscreen_premul(gfx, w, h, |rt| {
        let fw = w as f32;
        let fh = h as f32;
        fill_round(rt, 0.0, 0.0, fw, fh, 0.0, 0xF8FAFC, 1.0);
        // 浏览器顶栏
        fill_round(rt, 0.0, 0.0, fw, 52.0, 0.0, 0xFFFFFF, 1.0);
        fill_round(rt, 160.0, 10.0, fw - 140.0, 42.0, 16.0, 0xF1F5F9, 1.0);
        draw_txt(gfx, rt, "https://docs.tools3000.dev/architecture/scroll-capture-engine", RectF::new(180.0, 10.0, fw - 160.0, 42.0), 0x475569, 12.2, TextWeight::Medium, TextAlign::Leading, true);
        // Hero Banner
        let stops = [
            D2D1_GRADIENT_STOP { position: 0.0, color: color_to_d2d(ColorF::from_hex(0x2563EB, 1.0)) },
            D2D1_GRADIENT_STOP { position: 1.0, color: color_to_d2d(ColorF::from_hex(0x7C3AED, 1.0)) },
        ];
        let props = D2D1_LINEAR_GRADIENT_BRUSH_PROPERTIES {
            startPoint: Vector2 { x: 32.0, y: 72.0 },
            endPoint: Vector2 { x: fw - 32.0, y: 240.0 },
        };
        unsafe {
            if let Ok(sc) = rt.CreateGradientStopCollection(&stops, D2D1_GAMMA_2_2, D2D1_EXTEND_MODE_CLAMP)
                && let Ok(br) = rt.CreateLinearGradientBrush(&props, None, &sc)
            {
                rt.FillRoundedRectangle(&rounded_rect(rect_f(32.0, 72.0, fw - 32.0, 240.0), 14.0), &br);
            }
        }
        draw_txt(gfx, rt, "Tools3000 长截图无缝拼接管线 (1D / 横向 / 2D 全向全景)", RectF::new(60.0, 96.0, fw - 60.0, 146.0), 0xFFFFFF, 22.0, TextWeight::Bold, TextAlign::Leading, false);
        draw_txt(gfx, rt, "零 OpenCV 纯 Rust 特征块对齐 · 64 字节 SIMD 加速 · 实时全景预览胶片舱与 1:1 裁切放大镜", RectF::new(60.0, 154.0, fw - 60.0, 194.0), 0xDBEAFE, 13.5, TextWeight::Medium, TextAlign::Leading, false);

        // 连续滚动章节卡片（高度贯穿整个 1560px 长网页，保证缩略图和拼接帧每段特征丰富且互异）
        let section_colors = [0x3B82F6u32, 0x10B981, 0xF59E0B, 0x8B5CF6, 0xEC4899, 0x06B6D4, 0x6366F1];
        let titles = [
            "第 1 章 · 垂直滚动条带匹配 (VerticalScrollStitcher)",
            "第 2 章 · 横向宽表向右自动拼接 (Horizontal1D)",
            "第 3 章 · 懒加载网页渐进刷新与驻留兜底",
            "第 4 章 · 全向 2D 平移画布 (PanCanvas2D)",
            "第 5 章 · Channel 2 1000Hz 滚轮/快捷键零延迟监听",
            "第 6 章 · 预览胶片舱双向裁剪边线与放大镜微调",
            "第 7 章 · WIC 无损编码输出与剪贴板 DIB 交付",
        ];
        for (i, title) in titles.iter().enumerate() {
            let y0 = 266.0 + (i as f32) * 182.0;
            if y0 + 160.0 > fh {
                break;
            }
            let accent = section_colors[i % section_colors.len()];
            fill_round(rt, 32.0, y0, fw - 32.0, y0 + 160.0, 12.0, 0xFFFFFF, 1.0);
            stroke_round(rt, 32.0, y0, fw - 32.0, y0 + 160.0, 12.0, 0xE2E8F0, 1.0, 1.0);
            fill_round(rt, 32.0, y0 + 16.0, 38.0, y0 + 144.0, 3.0, accent, 1.0);
            draw_txt(gfx, rt, title, RectF::new(58.0, y0 + 16.0, fw - 220.0, y0 + 48.0), 0x0F172A, 15.5, TextWeight::Bold, TextAlign::Leading, false);
            fill_round(rt, fw - 180.0, y0 + 18.0, fw - 54.0, y0 + 46.0, 12.0, accent, 0.14);
            draw_txt(gfx, rt, &format!("段落 #0{} · 已验证", i + 1), RectF::new(fw - 180.0, y0 + 18.0, fw - 54.0, y0 + 46.0), accent, 11.8, TextWeight::SemiBold, TextAlign::Center, false);
            draw_txt(
                gfx,
                rt,
                "通过滑动窗口指纹比对与亚像素边界重对齐算法，确保滚动过快或回滚时无接缝错位。",
                RectF::new(58.0, y0 + 54.0, fw - 58.0, y0 + 84.0),
                0x475569,
                12.8,
                TextWeight::Medium,
                TextAlign::Leading,
                false,
            );
            // 彩色数据条 + 代码示意增加高频纹理特征
            fill_round(rt, 58.0, y0 + 94.0, fw - 58.0, y0 + 142.0, 8.0, 0xF1F5F9, 1.0);
            for b in 0..5 {
                let bx = 74.0 + (b as f32) * 168.0;
                fill_round(rt, bx, y0 + 106.0, bx + 110.0 + ((i * 19 + b * 11) % 36) as f32, y0 + 130.0, 6.0, section_colors[(i + b) % section_colors.len()], 0.24);
                draw_txt(gfx, rt, &format!("frame[{}].seg_{}", i, b), RectF::new(bx + 8.0, y0 + 106.0, bx + 145.0, y0 + 130.0), 0x1E293B, 11.8, TextWeight::Medium, TextAlign::Leading, true);
            }
        }
    })?;
    Ok(img.convert_to(PixelFormat::Bgra8Straight))
}

fn generate_scroll_capture_dock_bar(gfx: &SharedGraphics, out_dir: &Path) -> Result<(u64, u32, u32), String> {
    apply_snapshot_theme(false, SurfaceMaterialKind::Acrylic, "acrylic");
    let mut canvas = build_simulated_desktop_bg(gfx, CANVAS_W, CANVAS_H, false)?;

    let frame_rect = RectI::new(98, 86, 1006, 826); // 908 x 740
    let fw = frame_rect.width() as u32;
    let fh = frame_rect.height() as u32;
    let tall_doc = build_tall_webpage_doc(gfx, fw, 1520)?;

    // 将网页首页铺入目标取景框区域，形成真实网页取景质感
    if let Some(first_view) = crop_image_buf(&tall_doc, RectI::from_xywh(0, 0, fw as i32, fh as i32)) {
        composite_premul_onto(&mut canvas, &first_view.convert_to(PixelFormat::Bgra8Premul), frame_rect.left, frame_rect.top);
    }
    let desktop_ref = canvas.clone();

    let mut ov = ScrollCaptureOverlay {
        visible: true,
        paused: false,
        mode: ScrollOverlayMode::Vertical1D,
        capture_frame_rect: frame_rect,
        control_bar_rect: RectI::from_xywh(frame_rect.left + 94, frame_rect.bottom + 24, 720, 56),
        thumbnail_rect: RectI::new(1402, 74, 1838, 956),
        loupe_rect: Some(RectI::new(1030, 146, 1378, 304)),
        dpi_scale: 1.0,
        runtime_state: ScrollRuntimeState::AutoScrolling,
        loupe_visible: true,
        crop_modified: true,
        active_crop_edge: 1,
        ..Default::default()
    };
    for offset_y in [0i32, 340, 680] {
        if let Some(slice) = crop_image_buf(&tall_doc, RectI::from_xywh(0, offset_y, fw as i32, fh as i32)) {
            let _ = ov.stitcher.push_frame(&slice);
        }
    }
    ov.stitched_frames = ov.stitcher.segment_count().max(3);
    ov.cached_stitched_full = ov.stitcher.build_stitched_image().or(Some(tall_doc));
    if let Some(ref full) = ov.cached_stitched_full {
        ov.crop = ScrollCropRange {
            top_row: 78,
            bottom_row: (full.height() as i32 - 42).max(120),
            left_col: 0,
            right_col: full.width() as i32,
        };
    }

    let overlay_img = render_d2d_offscreen_premul(gfx, CANVAS_W, CANVAS_H, |rt| {
        render_scroll_capture_snapshot_to_d2d(gfx, rt, &ov, Some(&desktop_ref), 1.0);
    })?;
    composite_premul_onto(&mut canvas, &overlay_img, 0, 0);
    let out_path = out_dir.join("scroll_capture_dock_bar.png");
    let bytes = save_image_png(&canvas, &out_path)?;
    Ok((bytes, CANVAS_W, CANVAS_H))
}

#[allow(clippy::too_many_arguments)]
fn build_collage_sample_tile(
    gfx: &SharedGraphics,
    w: u32,
    h: u32,
    bg_hex: u32,
    accent_hex: u32,
    title: &str,
    subtitle: &str,
    icon: VectorIconId,
) -> Result<ImageBuf, String> {
    let premul = render_d2d_offscreen_premul(gfx, w, h, |rt| {
        let fw = w as f32;
        let fh = h as f32;
        fill_round(rt, 0.0, 0.0, fw, fh, 0.0, bg_hex, 1.0);
        // 顶部强调条
        fill_round(rt, 18.0, 18.0, fw - 18.0, 72.0, 10.0, accent_hex, 0.14);
        let icon_box = RectF::from_xywh(28.0, 27.0, 36.0, 36.0);
        fill_round(rt, icon_box.left, icon_box.top, icon_box.right, icon_box.bottom, 8.0, accent_hex, 0.95);
        render_vector_icon_d2d(gfx, rt, icon, icon_box.inset(7.0, 7.0), ColorF::WHITE, Some(1.8));
        draw_txt(gfx, rt, title, RectF::new(76.0, 22.0, fw - 28.0, 48.0), 0x0F172A, 15.0, TextWeight::Bold, TextAlign::Leading, false);
        draw_txt(gfx, rt, subtitle, RectF::new(76.0, 46.0, fw - 28.0, 68.0), 0x475569, 11.8, TextWeight::Medium, TextAlign::Leading, false);
        // 中部统计条与图形块
        fill_round(rt, 18.0, 88.0, fw - 18.0, fh - 18.0, 10.0, 0xFFFFFF, 0.92);
        stroke_round(rt, 18.0, 88.0, fw - 18.0, fh - 18.0, 10.0, 0xCBD5E1, 0.85, 1.0);
        let bars = [0.46f32, 0.78, 0.62, 0.91, 0.68, 0.84];
        let bw = (fw - 86.0) / (bars.len() as f32);
        for (i, frac) in bars.iter().enumerate() {
            let x0 = 36.0 + (i as f32) * (bw + 4.0);
            let bh = (fh - 134.0) * (*frac);
            fill_round(rt, x0, fh - 34.0 - bh, x0 + bw - 6.0, fh - 34.0, 4.0, accent_hex, 0.35 + (i as f32) * 0.1);
        }
    })?;
    Ok(premul.convert_to(PixelFormat::Bgra8Straight))
}

fn generate_collage_editor_grid(gfx: &SharedGraphics, out_dir: &Path) -> Result<(u64, u32, u32), String> {
    apply_snapshot_theme(false, SurfaceMaterialKind::Mica, "frosted");
    let mut canvas = build_simulated_desktop_bg(gfx, CANVAS_W, CANVAS_H, false)?;
    let desktop_ref = canvas.clone();

    let tiles = vec![
        build_collage_sample_tile(
            gfx, 440, 290, 0xEFF6FF, 0x2563EB,
            "系统渲染遥测", "60 FPS Direct2D 合成指标", VectorIconId::ActionSnapshot,
        )?,
        build_collage_sample_tile(
            gfx, 440, 290, 0xECFDF5, 0x059669,
            "OCR 多语对照", "PP-OCRv6 与正则查找替换", VectorIconId::ActionExtractText,
        )?,
        build_collage_sample_tile(
            gfx, 440, 290, 0xFFFBEB, 0xD97706,
            "桌面贴图队列", "无损矢量标注重绘与置顶", VectorIconId::ActionPin,
        )?,
        build_collage_sample_tile(
            gfx, 440, 290, 0xF5F3FF, 0x7C3AED,
            "演播室时间轴", "关键帧运镜与 H.264 导出", VectorIconId::ActionRecordVideo,
        )?,
    ];

    let mut editor = CollageEditorWindow {
        visible: true,
        tiles: tiles.into_iter().map(CollageTileItem::new).collect(),
        options: CollageStyleOptions {
            mode: CollageLayoutMode::Grid2,
            uniform_align: true,
            gap_px: 18,
            padding_px: 26,
            corner_radius_px: 12,
            drop_shadow: true,
            background: CollageBackgroundStyle::GradientSky,
        },
        selected_tile: Some(1),
        ..Default::default()
    };
    editor.recompute_layout();

    let win_w = 1320u32;
    let win_h = 840u32;
    let win_x = ((CANVAS_W - win_w) / 2) as i32;
    let win_y = ((CANVAS_H - win_h) / 2) as i32;
    let win_rect = RectI::from_xywh(win_x, win_y, win_w as i32, win_h as i32);

    let win_img = render_d2d_offscreen_premul(gfx, win_w, win_h, |rt| {
        let bg_ctx = build_frosted_ctx_for_region(
            rt,
            &desktop_ref,
            win_rect,
            false,
            win_w as f32,
            win_h as f32,
            PointF::new(0.0, 0.0),
        );
        render_collage_editor_snapshot_to_d2d(
            gfx,
            rt,
            &editor,
            RectF::new(0.0, 0.0, win_w as f32, win_h as f32),
            1.0,
            bg_ctx.as_ref(),
        );
    })?;

    composite_premul_onto(&mut canvas, &win_img, win_x, win_y);
    let out_path = out_dir.join("collage_editor_grid.png");
    let bytes = save_image_png(&canvas, &out_path)?;
    Ok((bytes, CANVAS_W, CANVAS_H))
}

/// 生成 4 张 Phase 3 真实像素级离线视觉自检 PNG（1920x1080）。
pub fn run_snapshot_phase3(out_dir: &Path) -> i32 {
    unsafe {
        let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
    }
    OverlayI18n::global().set_language("zh-CN");
    if let Err(err) = std::fs::create_dir_all(out_dir) {
        t3k_error!("无法创建 Phase 3 快照输出目录 {}: {}", out_dir.display(), err);
        unsafe { CoUninitialize(); }
        return 1;
    }

    let gfx = match SharedGraphics::new() {
        Ok(g) => g,
        Err(err) => {
            t3k_error!("Phase 3 快照初始化 SharedGraphics 失败: {}", err);
            unsafe { CoUninitialize(); }
            return 2;
        }
    };

    type SnapshotJobFn = fn(&SharedGraphics, &Path) -> Result<(u64, u32, u32), String>;
    let jobs: [(&str, SnapshotJobFn); 4] = [
        ("studio_preview_dark.png", generate_studio_preview_dark),
        ("ocr_workbench_split.png", generate_ocr_workbench_split),
        ("scroll_capture_dock_bar.png", generate_scroll_capture_dock_bar),
        ("collage_editor_grid.png", generate_collage_editor_grid),
    ];

    let mut exit_code = 0;
    for (name, func) in jobs {
        match func(&gfx, out_dir) {
            Ok((bytes, w, h)) => {
                t3k_info!(
                    "[OK] Phase 3 快照已生成: {} ({}x{}, {} bytes)",
                    out_dir.join(name).display(),
                    w,
                    h,
                    bytes
                );
            }
            Err(err) => {
                t3k_error!("[ERROR] Phase 3 快照 {} 生成失败: {}", name, err);
                exit_code = 3;
            }
        }
    }

    unsafe {
        CoUninitialize();
    }
    exit_code
}

//! Phase 4 视觉像素级离线自检入口 (`--snapshot-phase4`)。
//!
//! 直接复用 `visual_snapshot.rs` D2D 离屏预乘合成管线与 M1/M2/M3 真实渲染函数，
//! 在高分辨率拟真中文桌面工作区上生成 4 张高清 PNG 自检图（100% 简体中文，零占位英文）：
//! 1. `annotator_and_spotlight.png` (1920x1080)
//! 2. `gesture_and_keycast.png` (1600x960)
//! 3. `dialog_ribbon_and_translate.png` (1680x960)
//! 4. `locksmith_queue_toast.png` (1680x960)

use std::path::Path;

use t3k_dialog::DialogMode;
use t3k_gesture::{HotZone, TrackPoint};
use t3k_graphics::{ColorF, ImageBuf, PointF, RectF, RectI};
use t3k_keycast::{
    KeycastAnchor, KeycastForegroundContext, KeycastKeyEvent, KeycastSettings, KeycastStateMachine,
    resolve_style_tokens,
};
use t3k_logging::{t3k_error, t3k_info};
use t3k_overlays::{
    AnnotatorMode, AnnotatorPoint, AnnotatorStroke, AnnotatorTool, ClickRipple,
    FileLockProcessInfo, FileLockScanResult, LockProcessRisk, PasteQueueButtonId,
    PasteQueueOverlay, PasteQueueSnapshot, QuickTranslatePopupState, SpotlightAnimState,
    TrailParticle, TrailParticleKind,
};
use t3k_system::SurfaceMaterialKind;
use windows::Win32::Graphics::Direct2D::Common::D2D1_COLOR_F;
use windows::Win32::Graphics::Direct2D::{D2D1_ELLIPSE, D2D1_ROUNDED_RECT, ID2D1RenderTarget};
use windows::Win32::System::Com::{COINIT_APARTMENTTHREADED, CoInitializeEx, CoUninitialize};
use windows_numerics::Vector2;

use crate::native_win::{TextDrawOptions, draw_themed_text_with_options_d2d};
use crate::overlay_i18n::OverlayI18n;
use crate::overlays::annotator_overlay::{
    AnnotatorBoardMode, AnnotatorRenderScene, AnnotatorToolbarRenderState, ToolbarItemKind,
    compute_annotator_toolbar_layout, render_annotator_scene_d2d,
    render_annotator_toolbar_scene_d2d,
};
use crate::overlays::dialog_and_tools::{
    DialogRibbonSceneModel, FileLocksmithSceneModel, QuickDictionaryEntry,
    QuickTranslateSceneModel, render_dialog_ribbon_scene_d2d, render_file_locksmith_scene_d2d,
    render_quick_translate_scene_d2d, render_selection_badge_scene_d2d,
};
use crate::overlays::gesture_hotzone::{
    GestureTrailRenderParams, HotZoneRenderParams, render_gesture_trail_scene_d2d,
    render_hotzone_scene_d2d,
};
use crate::overlays::keycast_mouse_widget::{
    KeycastMouseWidgetState, measure_mouse_widget_capsule, render_skeuomorphic_mouse_capsule_d2d,
};
use crate::overlays::keycast_overlay::{KeycastSceneRenderParams, render_keycast_scene_d2d};
use crate::overlays::spotlight_zoom::{
    SpotlightRenderScene, render_cinemazoom_scene_d2d, render_spotlight_scene_d2d,
};
use crate::overlays::toast_and_queue::{
    ClipboardHoverPreviewItem, ClipboardHoverPreviewSceneModel, HoverPreviewKind,
    PasteQueueSceneModel, ToastSceneModel, ToastTone, render_clipboard_hover_preview_scene_d2d,
    render_paste_queue_scene_d2d, render_toast_scene_d2d,
};
use crate::render::d2d::{SharedGraphics, TextAlign, TextParaAlign, TextWeight, rect_f, rounded_rect};
use crate::theme_sync::OverlayThemeHub;
use crate::visual_snapshot::{
    apply_snapshot_theme, build_frosted_ctx_for_region, build_simulated_desktop_bg,
    composite_premul_onto, render_d2d_offscreen_premul, save_image_png,
};

#[inline]
fn color_to_d2d(c: ColorF) -> D2D1_COLOR_F {
    D2D1_COLOR_F {
        r: c.r,
        g: c.g,
        b: c.b,
        a: c.a,
    }
}

#[allow(clippy::too_many_arguments)]
fn fill_round(rt: &ID2D1RenderTarget, x1: f32, y1: f32, x2: f32, y2: f32, r: f32, hex: u32, a: f32) {
    unsafe {
        if let Ok(b) = rt.CreateSolidColorBrush(&color_to_d2d(ColorF::from_hex(hex, a)), None) {
            if r <= 0.5 {
                rt.FillRectangle(&rect_f(x1, y1, x2, y2), &b);
            } else {
                rt.FillRoundedRectangle(&rounded_rect(rect_f(x1, y1, x2, y2), r), &b);
            }
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn stroke_round(
    rt: &ID2D1RenderTarget,
    x1: f32,
    y1: f32,
    x2: f32,
    y2: f32,
    r: f32,
    hex: u32,
    a: f32,
    w: f32,
) {
    unsafe {
        if let Ok(b) = rt.CreateSolidColorBrush(&color_to_d2d(ColorF::from_hex(hex, a)), None) {
            rt.DrawRoundedRectangle(&rounded_rect(rect_f(x1, y1, x2, y2), r), &b, w, None);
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

fn draw_soft_shadow_on_canvas(
    gfx: &SharedGraphics,
    canvas: &mut ImageBuf,
    target_rect: RectI,
    corner_r: f32,
) -> Result<(), String> {
    let pad = 20i32;
    let sw = (target_rect.width() + pad * 2) as u32;
    let sh = (target_rect.height() + pad * 2) as u32;
    let shadow_img = render_d2d_offscreen_premul(gfx, sw, sh, |rt| {
        let p = pad as f32;
        let w = target_rect.width() as f32;
        let h = target_rect.height() as f32;
        for (expand, dy, alpha) in [
            (12.0, 9.0, 0.025),
            (8.0, 6.0, 0.035),
            (4.0, 4.0, 0.045),
            (1.0, 2.0, 0.055),
        ] {
            let rr = D2D1_ROUNDED_RECT {
                rect: rect_f(
                    p - expand,
                    p - expand + dy,
                    p + w + expand,
                    p + h + expand + dy,
                ),
                radiusX: corner_r + expand * 0.65,
                radiusY: corner_r + expand * 0.65,
            };
            unsafe {
                if let Ok(b) = rt.CreateSolidColorBrush(&color_to_d2d(ColorF::from_hex(0x0F172A, alpha)), None) {
                    rt.FillRoundedRectangle(&rr, &b);
                }
            }
        }
    })?;
    composite_premul_onto(canvas, &shadow_img, target_rect.left - pad, target_rect.top - pad);
    Ok(())
}

/// 在桌面底图上绘制高清拟真工作窗（代码/架构看板），增强聚光灯、电影放大与标注对照效果。
fn paint_rich_workspace_backdrop(
    gfx: &SharedGraphics,
    canvas: &mut ImageBuf,
    w: u32,
    h: u32,
    dark: bool,
) -> Result<(), String> {
    let overlay = render_d2d_offscreen_premul(gfx, w, h, |rt| {
        let fw = w as f32;
        let fh = h as f32;
        // 主编辑窗
        let win_x1 = 74.0;
        let win_y1 = 56.0;
        let win_x2 = (fw - 96.0).min(1380.0);
        let win_y2 = (fh - 110.0).min(900.0);
        let (bg, title_bg, border, text_hi, text_lo, card_bg) = if dark {
            (0x0F172A, 0x1E293B, 0x334155, 0xF1F5F9, 0x94A3B8, 0x162032)
        } else {
            (0xFFFFFF, 0xF1F5F9, 0xCBD5E1, 0x0F172A, 0x475569, 0xF8FAFC)
        };
        fill_round(rt, win_x1, win_y1, win_x2, win_y2, 14.0, bg, 0.96);
        stroke_round(rt, win_x1, win_y1, win_x2, win_y2, 14.0, border, 0.9, 1.2);
        fill_round(rt, win_x1, win_y1, win_x2, win_y1 + 44.0, 14.0, title_bg, 0.98);
        for (idx, dot) in [0xEF4444u32, 0xF59E0B, 0x10B981].iter().enumerate() {
            unsafe {
                if let Ok(b) = rt.CreateSolidColorBrush(&color_to_d2d(ColorF::from_hex(*dot, 0.92)), None) {
                    rt.FillEllipse(
                        &D2D1_ELLIPSE {
                            point: Vector2 {
                                x: win_x1 + 22.0 + (idx as f32) * 18.0,
                                y: win_y1 + 22.0,
                            },
                            radiusX: 5.2,
                            radiusY: 5.2,
                        },
                        &b,
                    );
                }
            }
        }
        draw_txt(
            gfx,
            rt,
            "Tools3000 架构与渲染管线总览 · Direct2D 1.1 / ClearType",
            RectF::new(win_x1 + 86.0, win_y1 + 8.0, win_x2 - 36.0, win_y1 + 38.0),
            text_hi,
            13.5,
            TextWeight::SemiBold,
            TextAlign::Leading,
            false,
        );

        // 左侧结构树卡片
        fill_round(rt, win_x1 + 20.0, win_y1 + 62.0, win_x1 + 276.0, win_y2 - 20.0, 10.0, card_bg, 0.96);
        stroke_round(rt, win_x1 + 20.0, win_y1 + 62.0, win_x1 + 276.0, win_y2 - 20.0, 10.0, border, 0.65, 1.0);
        let modules = [
            ("核心管线 orchestrator.rs", true),
            ("径向聚光 spotlight_render.rs", false),
            ("屏幕批注 annotator_overlay", false),
            ("手势轨迹 trail_render.rs", false),
            ("快捷键提示 keycast_overlay.rs", false),
            ("路径丝带 dialog_ribbon.rs", false),
            ("划词翻译 quick_translate.rs", false),
        ];
        for (i, (label, active)) in modules.iter().enumerate() {
            let y0 = win_y1 + 80.0 + (i as f32) * 40.0;
            if *active {
                fill_round(rt, win_x1 + 30.0, y0, win_x1 + 266.0, y0 + 32.0, 7.0, 0x2563EB, 0.16);
                stroke_round(rt, win_x1 + 30.0, y0, win_x1 + 266.0, y0 + 32.0, 7.0, 0x3B82F6, 0.55, 1.0);
            }
            draw_txt(
                gfx,
                rt,
                label,
                RectF::new(win_x1 + 42.0, y0, win_x1 + 258.0, y0 + 32.0),
                if *active { 0x2563EB } else { text_lo },
                12.2,
                if *active { TextWeight::SemiBold } else { TextWeight::Medium },
                TextAlign::Leading,
                false,
            );
        }

        // 居中核心指标与代码卡片（聚光灯聚焦区）
        fill_round(rt, win_x1 + 296.0, win_y1 + 62.0, win_x2 - 20.0, win_y1 + 276.0, 10.0, card_bg, 0.96);
        stroke_round(rt, win_x1 + 296.0, win_y1 + 62.0, win_x2 - 20.0, win_y1 + 276.0, 10.0, border, 0.65, 1.0);
        let cards = [
            ("端到端帧延迟", "1.4 ms", 0x0EA5E9),
            ("热路径内存修剪", "0 次", 0x10B981),
            ("对比度 WCAG", "AAA >= 7.0", 0x6366F1),
        ];
        for (i, (title, val, col)) in cards.iter().enumerate() {
            let cx = win_x1 + 318.0 + (i as f32) * 238.0;
            fill_round(rt, cx, win_y1 + 84.0, cx + 216.0, win_y1 + 196.0, 10.0, bg, 0.96);
            stroke_round(rt, cx, win_y1 + 84.0, cx + 216.0, win_y1 + 196.0, 10.0, *col, 0.45, 1.1);
            draw_txt(
                gfx,
                rt,
                title,
                RectF::new(cx + 16.0, win_y1 + 98.0, cx + 200.0, win_y1 + 124.0),
                text_lo,
                12.4,
                TextWeight::Medium,
                TextAlign::Leading,
                false,
            );
            draw_txt(
                gfx,
                rt,
                val,
                RectF::new(cx + 16.0, win_y1 + 132.0, cx + 200.0, win_y1 + 178.0),
                *col,
                22.0,
                TextWeight::Bold,
                TextAlign::Leading,
                false,
            );
        }

        // 代码片段区域（CinemaZoom 放大目标区）
        fill_round(rt, win_x1 + 296.0, win_y1 + 294.0, win_x2 - 20.0, win_y2 - 20.0, 10.0, card_bg, 0.96);
        stroke_round(rt, win_x1 + 296.0, win_y1 + 294.0, win_x2 - 20.0, win_y2 - 20.0, 10.0, border, 0.65, 1.0);
        let lines = [
            "01  pub fn toggle_by_hotkey(&mut self, cursor_pt: (i32, i32)) -> bool {",
            "02      let virt = query_virtual_screen_avoidance_rect(); // vw - 1, vh - 1",
            "03      self.update_virtual_desktop(virt, 16384);",
            "04      match self.mode {",
            "05          CinemaZoomMode::Spotlight => self.trigger_spotlight(cursor_pt, false),",
            "06          CinemaZoomMode::CinemaZoom => self.trigger_cinema_zoom(2.2),",
            "07      }",
            "08  }",
        ];
        for (i, line) in lines.iter().enumerate() {
            let y0 = win_y1 + 322.0 + (i as f32) * 32.0;
            draw_txt(
                gfx,
                rt,
                line,
                RectF::new(win_x1 + 320.0, y0, win_x2 - 40.0, y0 + 26.0),
                if i == 5 { 0x0EA5E9 } else { text_hi },
                13.0,
                TextWeight::Medium,
                TextAlign::Leading,
                true,
            );
        }
    })?;
    composite_premul_onto(canvas, &overlay, 0, 0);
    Ok(())
}

/// 快照 1：`annotator_and_spotlight.png` (1920x1080)
/// 展示径向柔边聚光灯 + CinemaZoom 2.2x 电影放大镜 + 屏幕批注多矢量图形 + 悬浮微晶工具栏。
fn generate_annotator_and_spotlight(gfx: &SharedGraphics, out_dir: &Path) -> Result<(u64, u32, u32), String> {
    let w = 1920u32;
    let h = 1080u32;
    apply_snapshot_theme(false, SurfaceMaterialKind::Mica, "frosted");
    let snap = OverlayThemeHub::global().snapshot();
    let palette = OverlayThemeHub::global().current_palette();
    let floating_style = OverlayThemeHub::global().current_floating_style();
    let i18n = OverlayI18n::global();

    let mut canvas = build_simulated_desktop_bg(gfx, w, h, false)?;
    paint_rich_workspace_backdrop(gfx, &mut canvas, w, h, false)?;
    let zoom_source_snapshot = canvas.clone();

    // 1. 径向柔边聚光灯层（聚焦于左侧核心性能卡片区）
    let spot_scene = SpotlightRenderScene {
        canvas_size: (w as f32, h as f32),
        center_local: (540.0, 290.0),
        radius_px: 196.0,
        dim_opacity: 0.56,
        anim_alpha: 1.0,
        focus_progress: 1.0,
        anim_state: SpotlightAnimState::Holding,
        ring_only_mode: false,
        cinema_zoom_level: 1.0,
        spotlight_color_spec: "#3B82F6".to_string(),
        accent_id: "blue".to_string(),
        ui_scale: 1.0,
        now_ms: 1200,
        ripples: vec![ClickRipple {
            x: 540,
            y: 290,
            start_ms: 980,
            max_radius: 72.0,
            duration_ms: 520.0,
        }],
        trail: vec![
            TrailParticle {
                x: 472,
                y: 332,
                time_ms: 1080,
                kind: TrailParticleKind::OrbMain,
                size: 11.0,
                duration_ms: 360.0,
            },
            TrailParticle {
                x: 506,
                y: 310,
                time_ms: 1140,
                kind: TrailParticleKind::Sparklet,
                size: 8.5,
                duration_ms: 320.0,
            },
        ],
        show_hint_pill: false,
        clear_transparent: true,
    };
    let spot_img = render_d2d_offscreen_premul(gfx, w, h, |rt| {
        render_spotlight_scene_d2d(gfx, rt, &spot_scene, &palette, i18n);
    })?;
    composite_premul_onto(&mut canvas, &spot_img, 0, 0);

    // 2. CinemaZoom 电影级 2.2x 镜头预览卡片（右上角，零重叠）
    let cz_rect = RectI::from_xywh(1248, 76, 596, 360);
    draw_soft_shadow_on_canvas(gfx, &mut canvas, cz_rect, 16.0)?;
    let cz_img = render_d2d_offscreen_premul(gfx, cz_rect.width() as u32, cz_rect.height() as u32, |rt| {
        let local_dst = RectF::from_xywh(0.0, 0.0, cz_rect.width() as f32, cz_rect.height() as f32);
        let bg_ctx = build_frosted_ctx_for_region(
            rt,
            &zoom_source_snapshot,
            cz_rect,
            matches!(snap.surface_material, SurfaceMaterialKind::Solid | SurfaceMaterialKind::Warm),
            local_dst.width(),
            local_dst.height(),
            PointF::new(0.0, 0.0),
        );
        render_cinemazoom_scene_d2d(
            gfx,
            rt,
            Some(&zoom_source_snapshot),
            local_dst,
            (660.0, 500.0),
            2.2,
            &palette,
            floating_style,
            bg_ctx.as_ref(),
            i18n,
        );
        stroke_round(
            rt,
            1.0,
            1.0,
            local_dst.width() - 1.0,
            local_dst.height() - 1.0,
            16.0,
            0x60A5FA,
            0.85,
            2.0,
        );
    })?;
    composite_premul_onto(&mut canvas, &cz_img, cz_rect.left, cz_rect.top);

    // 3. 屏幕批注矢量图形层（透明幕布、箭头、框选、荧光高亮、中文文本、渐隐激光尾迹）
    let annot_scene = AnnotatorRenderScene {
        canvas_size: (w as f32, h as f32),
        board_mode: AnnotatorBoardMode::Transparent,
        draw_hit_floor: false,
        strokes: vec![
            AnnotatorStroke {
                id: 1,
                tool: AnnotatorTool::Rect,
                color: ColorF::from_hex(0xEF4444, 1.0),
                stroke_width: 3.5,
                points: vec![
                    AnnotatorPoint::new(820.0, 520.0, 1.0),
                    AnnotatorPoint::new(1180.0, 690.0, 1.0),
                ],
                ..Default::default()
            },
            AnnotatorStroke {
                id: 2,
                tool: AnnotatorTool::Arrow,
                color: ColorF::from_hex(0xF59E0B, 1.0),
                stroke_width: 4.0,
                points: vec![
                    AnnotatorPoint::new(720.0, 440.0, 1.0),
                    AnnotatorPoint::new(824.0, 526.0, 1.0),
                ],
                ..Default::default()
            },
            AnnotatorStroke {
                id: 3,
                tool: AnnotatorTool::Highlighter,
                color: ColorF::from_hex(0xFACC15, 0.55),
                stroke_width: 18.0,
                points: vec![
                    AnnotatorPoint::new(412.0, 562.0, 1.0),
                    AnnotatorPoint::new(780.0, 562.0, 1.0),
                ],
                ..Default::default()
            },
            AnnotatorStroke {
                id: 4,
                tool: AnnotatorTool::Text,
                color: ColorF::from_hex(0xDC2626, 1.0),
                font_size: 20.0,
                points: vec![AnnotatorPoint::new(828.0, 706.0, 1.0)],
                text: "零拷贝高通透渲染核心".to_string(),
                ..Default::default()
            },
        ],
        laser_trails: vec![(
            AnnotatorStroke {
                id: 5,
                tool: AnnotatorTool::Pen,
                color: ColorF::from_hex(0xFF2D55, 1.0),
                stroke_width: 5.0,
                points: vec![
                    AnnotatorPoint::new(1240.0, 540.0, 1.0),
                    AnnotatorPoint::new(1340.0, 590.0, 1.0),
                    AnnotatorPoint::new(1460.0, 560.0, 1.0),
                    AnnotatorPoint::new(1580.0, 620.0, 1.0),
                ],
                ..Default::default()
            },
            0.92,
        )],
        ui_scale: 1.0,
        status_toast: None,
        ..Default::default()
    };
    let annot_img = render_d2d_offscreen_premul(gfx, w, h, |rt| {
        render_annotator_scene_d2d(gfx, rt, &annot_scene, &palette, i18n);
    })?;
    composite_premul_onto(&mut canvas, &annot_img, 0, 0);

    // 4. 底部悬浮批注工具栏（纯矢量图标 + 状态胶囊）
    let tb_layout = compute_annotator_toolbar_layout(1.0, i18n.is_rtl());
    let tb_w = tb_layout.window_width.max(400) as u32;
    let tb_h = tb_layout.window_height.max(64) as u32;
    let tb_x = ((w as i32) - (tb_w as i32)) / 2;
    let tb_y = (h as i32) - (tb_h as i32) - 42;
    let tb_rect = RectI::from_xywh(tb_x, tb_y, tb_w as i32, tb_h as i32);
    let tb_state = AnnotatorToolbarRenderState {
        mode: AnnotatorMode::Drawing,
        active_tool: AnnotatorTool::Arrow,
        laser_active: false,
        color_hex: "#F59E0B".to_string(),
        stroke_width: 4.0,
        font_size: 20.0,
        is_editing_text: false,
        board_mode: AnnotatorBoardMode::Transparent,
        can_undo: true,
        can_redo: false,
        has_strokes: true,
        hovered: ToolbarItemKind::ToolArrow,
        pressed: ToolbarItemKind::None,
        dpi_scale: 1.0,
        show_status_pill: false,
    };
    let tb_img = render_d2d_offscreen_premul(gfx, tb_w, tb_h, |rt| {
        let bg_ctx = build_frosted_ctx_for_region(
            rt,
            &canvas,
            tb_rect,
            matches!(snap.surface_material, SurfaceMaterialKind::Solid | SurfaceMaterialKind::Warm),
            tb_w as f32,
            tb_h as f32,
            PointF::new(0.0, 0.0),
        );
        render_annotator_toolbar_scene_d2d(
            gfx,
            rt,
            (0.0, 0.0),
            &tb_layout,
            &tb_state,
            &palette,
            floating_style,
            bg_ctx.as_ref(),
            i18n,
        );
    })?;
    composite_premul_onto(&mut canvas, &tb_img, tb_x, tb_y);

    let out_path = out_dir.join("annotator_and_spotlight.png");
    let bytes = save_image_png(&canvas, &out_path)?;
    Ok((bytes, w, h))
}

/// 快照 2：`gesture_and_keycast.png` (1600x960)
/// 展示 C1 连续渐变手势轨迹 + HUD 动作胶囊 + 右上/左边触发角指示器 + 3D 键帽按键回显与鼠标波纹。
fn generate_gesture_and_keycast(gfx: &SharedGraphics, out_dir: &Path) -> Result<(u64, u32, u32), String> {
    let w = 1600u32;
    let h = 960u32;
    apply_snapshot_theme(true, SurfaceMaterialKind::Mica, "frosted");
    let snap = OverlayThemeHub::global().snapshot();
    let palette = OverlayThemeHub::global().current_palette();
    let floating_style = OverlayThemeHub::global().current_floating_style();
    let i18n = OverlayI18n::global();

    let mut canvas = build_simulated_desktop_bg(gfx, w, h, true)?;
    paint_rich_workspace_backdrop(gfx, &mut canvas, w, h, true)?;

    // 1. 手势轨迹层（左半侧流畅 L 形折线轨迹 + 识别结果微晶胶囊）
    let trail_rect = RectI::from_xywh(120, 140, 740, 620);
    let points = vec![
        TrackPoint::new(220, 240),
        TrackPoint::new(310, 236),
        TrackPoint::new(410, 238),
        TrackPoint::new(500, 248),
        TrackPoint::new(534, 290),
        TrackPoint::new(542, 370),
        TrackPoint::new(544, 468),
        TrackPoint::new(546, 562),
    ];
    let trail_img = render_d2d_offscreen_premul(
        gfx,
        trail_rect.width() as u32,
        trail_rect.height() as u32,
        |rt| {
            let bg_ctx = build_frosted_ctx_for_region(
                rt,
                &canvas,
                trail_rect,
                matches!(snap.surface_material, SurfaceMaterialKind::Solid | SurfaceMaterialKind::Warm),
                trail_rect.width() as f32,
                trail_rect.height() as f32,
                PointF::new(0.0, 0.0),
            );
            let mut params = GestureTrailRenderParams::new(
                &points,
                (trail_rect.left, trail_rect.top),
                (trail_rect.width() as f32, trail_rect.height() as f32),
            );
            params.dpi_scale = 1.0;
            params.hud_label = "关闭当前标签页";
            params.gesture_code = "R-D";
            params.is_recognized = true;
            params.is_fading = true;
            params.pulse_intensity = 0.85;
            params.fade_alpha = 1.0;
            render_gesture_trail_scene_d2d(
                gfx,
                rt,
                &params,
                &palette,
                floating_style,
                bg_ctx.as_ref(),
                i18n,
            );
        },
    )?;
    composite_premul_onto(&mut canvas, &trail_img, trail_rect.left, trail_rect.top);

    // 2. 触发角与贴边指示器（右上角 + 左边缘，互不遮挡）
    let hz_tr_rect = RectI::from_xywh((w as i32) - 340, 12, 328, 72);
    let hz_tr_img = render_d2d_offscreen_premul(
        gfx,
        hz_tr_rect.width() as u32,
        hz_tr_rect.height() as u32,
        |rt| {
            let bg_ctx = build_frosted_ctx_for_region(
                rt,
                &canvas,
                hz_tr_rect,
                matches!(snap.surface_material, SurfaceMaterialKind::Solid | SurfaceMaterialKind::Warm),
                hz_tr_rect.width() as f32,
                hz_tr_rect.height() as f32,
                PointF::new(0.0, 0.0),
            );
            let params = HotZoneRenderParams {
                zone: HotZone::TopRight,
                origin: (0.0, 0.0),
                rect_size: (hz_tr_rect.width() as f32, hz_tr_rect.height() as f32),
                dpi_scale: 1.0,
                dwell_progress: 0.78,
                pulsed: true,
                action_label: "显示桌面",
                show_label_capsule: true,
            };
            render_hotzone_scene_d2d(
                gfx,
                rt,
                &params,
                &palette,
                floating_style,
                bg_ctx.as_ref(),
                i18n,
            );
        },
    )?;
    composite_premul_onto(&mut canvas, &hz_tr_img, hz_tr_rect.left, hz_tr_rect.top);

    let hz_left_rect = RectI::from_xywh(10, 260, 240, 260);
    let hz_left_img = render_d2d_offscreen_premul(
        gfx,
        hz_left_rect.width() as u32,
        hz_left_rect.height() as u32,
        |rt| {
            let bg_ctx = build_frosted_ctx_for_region(
                rt,
                &canvas,
                hz_left_rect,
                matches!(snap.surface_material, SurfaceMaterialKind::Solid | SurfaceMaterialKind::Warm),
                hz_left_rect.width() as f32,
                hz_left_rect.height() as f32,
                PointF::new(0.0, 0.0),
            );
            let params = HotZoneRenderParams {
                zone: HotZone::LeftEdge,
                origin: (0.0, 0.0),
                rect_size: (hz_left_rect.width() as f32, hz_left_rect.height() as f32),
                dpi_scale: 1.0,
                dwell_progress: 0.62,
                pulsed: false,
                action_label: "快捷窗口切换",
                show_label_capsule: true,
            };
            render_hotzone_scene_d2d(
                gfx,
                rt,
                &params,
                &palette,
                floating_style,
                bg_ctx.as_ref(),
                i18n,
            );
        },
    )?;
    composite_premul_onto(&mut canvas, &hz_left_img, hz_left_rect.left, hz_left_rect.top);

    // 3. Keycast 1:1 键帽胶囊（含 12 种矢量图标、连击 ×N、用户配色）+ 拟物鼠标四态对比展示区
    let settings = KeycastSettings {
        enabled: true,
        text_color: "#F8FAFC".to_string(),
        background_color: "#0F172A".to_string(),
        modifier_keycap_color: "#2563EB".to_string(),
        modifier_text_color: "#FFFFFF".to_string(),
        opacity: 92,
        font_size: 40,
        ..Default::default()
    };
    let mut machine = KeycastStateMachine::new(settings.clone());
    let fg = KeycastForegroundContext::default();
    let ev_combo = KeycastKeyEvent::from_combo_str("Ctrl + Shift + K");
    let _ = machine.push_key(&ev_combo, 1000, &fg);
    let _ = machine.push_key(&ev_combo, 1090, &fg);
    let _ = machine.push_key(&ev_combo, 1180, &fg);
    let _ = machine.push_key(&KeycastKeyEvent::from_combo_str("Win + Backspace"), 2600, &fg);
    let _ = machine.push_key(&KeycastKeyEvent::from_combo_str("Alt + VolumeUp"), 2850, &fg);
    for step in 1..=26 {
        let _ = machine.tick(2850 + step * 16, 0.016);
    }
    let tokens = resolve_style_tokens(&settings, "#3B82F6", false, false);

    let mut live_mouse = KeycastMouseWidgetState::default();
    live_mouse.left.pressed = true;
    live_mouse.left.intensity = 1.0;
    live_mouse.wheel.direction = 1;
    live_mouse.wheel.intensity = 1.0;
    live_mouse.wheel.arrow_pulse = 0.72;
    live_mouse.opacity = 1.0;
    live_mouse.scale = 1.0;
    live_mouse.badge_repeat_count = 2;
    live_mouse.badge_scale = 1.0;
    live_mouse.badge_opacity = 1.0;

    let kc_rect = RectI::from_xywh(820, 390, 740, 520);
    let kc_img = render_d2d_offscreen_premul(
        gfx,
        kc_rect.width() as u32,
        kc_rect.height() as u32,
        |rt| {
            let bg_ctx = build_frosted_ctx_for_region(
                rt,
                &canvas,
                kc_rect,
                matches!(snap.surface_material, SurfaceMaterialKind::Solid | SurfaceMaterialKind::Warm),
                kc_rect.width() as f32,
                kc_rect.height() as f32,
                PointF::new(0.0, 0.0),
            );
            // 上半区：真实多行键盘胶囊 + 并发拟物鼠标（左键 + 上滑 ×2）
            let params = KeycastSceneRenderParams {
                rows: machine.rows(),
                mouse_widget: Some(&live_mouse),
                status_banner: None,
                settings: &settings,
                tokens: &tokens,
                anchor: KeycastAnchor::TopRight,
                viewport_size: (kc_rect.width() as f32, 340.0),
                dpi_scale: 1.0,
                docked: false,
            };
            render_keycast_scene_d2d(
                gfx,
                rt,
                &params,
                &palette,
                floating_style,
                bg_ctx.as_ref(),
                i18n,
            );

            // 下半区：独立清晰展示拟物鼠标 5 通道状态（左键蓝 / 右键暖琥珀 / 中键翠绿 / 上滑箭头 / 下滑箭头）
            let metrics = t3k_keycast::compute_capsule_metrics(48, 1.0);
            let mut m_left = KeycastMouseWidgetState {
                opacity: 1.0,
                scale: 1.0,
                badge_repeat_count: 2,
                badge_scale: 1.0,
                badge_opacity: 1.0,
                ..Default::default()
            };
            m_left.left.pressed = true;
            m_left.left.intensity = 1.0;

            let mut m_right = KeycastMouseWidgetState {
                opacity: 1.0,
                scale: 1.0,
                ..Default::default()
            };
            m_right.right.pressed = true;
            m_right.right.intensity = 1.0;

            let mut m_mid = KeycastMouseWidgetState {
                opacity: 1.0,
                scale: 1.0,
                ..Default::default()
            };
            m_mid.middle.pressed = true;
            m_mid.middle.intensity = 1.0;

            let mut m_up = KeycastMouseWidgetState {
                opacity: 1.0,
                scale: 1.0,
                ..Default::default()
            };
            m_up.wheel.direction = 1;
            m_up.wheel.intensity = 1.0;
            m_up.wheel.arrow_pulse = 0.85;

            let mut m_down = KeycastMouseWidgetState {
                opacity: 1.0,
                scale: 1.0,
                ..Default::default()
            };
            m_down.wheel.direction = -1;
            m_down.wheel.intensity = 1.0;
            m_down.wheel.arrow_pulse = 0.85;

            let states = [&m_left, &m_right, &m_mid, &m_up, &m_down];
            let dims: Vec<(f32, f32)> = states
                .iter()
                .map(|st| measure_mouse_widget_capsule(gfx, st, &metrics, 1.0, i18n))
                .collect();
            let gap = 14.0_f32;
            let row_w: f32 =
                dims.iter().map(|(w, _)| *w).sum::<f32>() + ((states.len() - 1) as f32) * gap;
            let mut sx = (kc_rect.width() as f32 - 12.0 - row_w).max(12.0);
            let sy = 380.0_f32;
            for (st, (mw, mh)) in states.iter().zip(dims.iter()) {
                render_skeuomorphic_mouse_capsule_d2d(
                    gfx,
                    rt,
                    st,
                    RectF::from_xywh(sx, sy, *mw, *mh),
                    &metrics,
                    &settings,
                    &tokens,
                    &palette,
                    1.0,
                    i18n,
                );
                sx += *mw + gap;
            }
        },
    )?;
    composite_premul_onto(&mut canvas, &kc_img, kc_rect.left, kc_rect.top);

    let out_path = out_dir.join("gesture_and_keycast.png");
    let bytes = save_image_png(&canvas, &out_path)?;
    Ok((bytes, w, h))
}

/// 快照 3：`dialog_ribbon_and_translate.png` (1680x960)
/// 展示附着式文件对话框快捷路径丝带 + 划词翻译悬浮球与双语辞典结果卡。
fn generate_dialog_ribbon_and_translate(
    gfx: &SharedGraphics,
    out_dir: &Path,
) -> Result<(u64, u32, u32), String> {
    let w = 1680u32;
    let h = 960u32;
    apply_snapshot_theme(false, SurfaceMaterialKind::Mica, "frosted");
    let snap = OverlayThemeHub::global().snapshot();
    let palette = OverlayThemeHub::global().current_palette();
    let floating_style = OverlayThemeHub::global().current_floating_style();
    let i18n = OverlayI18n::global();

    let mut canvas = build_simulated_desktop_bg(gfx, w, h, false)?;

    // 1. 左侧模拟 Win32「另存为」文件对话框窗体 + 顶部快捷路径丝带
    let dlg_rect = RectI::from_xywh(64, 152, 772, 520);
    draw_soft_shadow_on_canvas(gfx, &mut canvas, dlg_rect, 12.0)?;
    let dlg_img = render_d2d_offscreen_premul(gfx, dlg_rect.width() as u32, dlg_rect.height() as u32, |rt| {
        let dw = dlg_rect.width() as f32;
        let dh = dlg_rect.height() as f32;
        fill_round(rt, 0.0, 0.0, dw, dh, 12.0, 0xFFFFFF, 0.98);
        stroke_round(rt, 0.5, 0.5, dw - 0.5, dh - 0.5, 12.0, 0xCBD5E1, 0.95, 1.0);
        fill_round(rt, 0.0, 0.0, dw, 42.0, 12.0, 0xF1F5F9, 1.0);
        draw_txt(
            gfx,
            rt,
            "另存为 · Tools3000_Release_v5.1.0_Notes.md",
            RectF::new(18.0, 6.0, dw - 96.0, 38.0),
            0x0F172A,
            13.2,
            TextWeight::SemiBold,
            TextAlign::Leading,
            false,
        );
        // 地址栏
        fill_round(rt, 18.0, 54.0, dw - 18.0, 90.0, 8.0, 0xF8FAFC, 1.0);
        stroke_round(rt, 18.0, 54.0, dw - 18.0, 90.0, 8.0, 0xCBD5E1, 0.85, 1.0);
        draw_txt(
            gfx,
            rt,
            r"D:\Projects\Tools3000\docs\releases\2026-10",
            RectF::new(32.0, 56.0, dw - 32.0, 88.0),
            0x334155,
            12.4,
            TextWeight::Medium,
            TextAlign::Leading,
            false,
        );
        // 文件列表模拟区
        fill_round(rt, 18.0, 104.0, 196.0, dh - 72.0, 8.0, 0xF8FAFC, 1.0);
        fill_round(rt, 210.0, 104.0, dw - 18.0, dh - 72.0, 8.0, 0xFFFFFF, 1.0);
        stroke_round(rt, 210.0, 104.0, dw - 18.0, dh - 72.0, 8.0, 0xE2E8F0, 0.9, 1.0);
        for (i, item) in ["桌面", "下载", "Tools3000Rust", "发布归档", "架构文档"].iter().enumerate() {
            let y0 = 118.0 + (i as f32) * 34.0;
            draw_txt(
                gfx,
                rt,
                item,
                RectF::new(32.0, y0, 184.0, y0 + 28.0),
                if i == 2 { 0x2563EB } else { 0x475569 },
                12.2,
                if i == 2 { TextWeight::SemiBold } else { TextWeight::Medium },
                TextAlign::Leading,
                false,
            );
        }
        for (i, item) in [
            "RELEASE_NOTES_v5.1.0.md          24 KB",
            "CHANGELOG_16_LOCALES.json       182 KB",
            "Tools3000_Overlay.exe           3.8 MB",
            "SHA256SUMS.txt.sig              512 B",
        ]
        .iter()
        .enumerate()
        {
            let y0 = 122.0 + (i as f32) * 38.0;
            if i == 0 {
                fill_round(rt, 222.0, y0 - 2.0, dw - 30.0, y0 + 30.0, 6.0, 0xEFF6FF, 1.0);
            }
            draw_txt(
                gfx,
                rt,
                item,
                RectF::new(236.0, y0, dw - 42.0, y0 + 28.0),
                0x1E293B,
                12.4,
                TextWeight::Medium,
                TextAlign::Leading,
                true,
            );
        }
        // 底部保存按钮区
        fill_round(rt, dw - 210.0, dh - 52.0, dw - 116.0, dh - 18.0, 7.0, 0x2563EB, 1.0);
        draw_txt(
            gfx,
            rt,
            "保存 (S)",
            RectF::new(dw - 210.0, dh - 52.0, dw - 116.0, dh - 18.0),
            0xFFFFFF,
            12.4,
            TextWeight::SemiBold,
            TextAlign::Center,
            false,
        );
        fill_round(rt, dw - 106.0, dh - 52.0, dw - 20.0, dh - 18.0, 7.0, 0xE2E8F0, 1.0);
        draw_txt(
            gfx,
            rt,
            "取消",
            RectF::new(dw - 106.0, dh - 52.0, dw - 20.0, dh - 18.0),
            0x334155,
            12.4,
            TextWeight::Medium,
            TextAlign::Center,
            false,
        );
    })?;
    composite_premul_onto(&mut canvas, &dlg_img, dlg_rect.left, dlg_rect.top);

    let ribbon_rect = RectI::from_xywh(64, 96, 772, 46);
    draw_soft_shadow_on_canvas(gfx, &mut canvas, ribbon_rect, 14.0)?;
    let ribbon_model = DialogRibbonSceneModel {
        mode: DialogMode::SaveFile,
        current_folder: r"D:\Projects\Tools3000\docs".to_string(),
        explorer_folders: vec![
            r"D:\Projects\源码".to_string(),
            r"C:\Users\Yy1\桌面".to_string(),
        ],
        favorite_folders: vec![
            r"D:\Workspace\发布".to_string(),
            r"E:\素材".to_string(),
        ],
        recent_folders: vec![r"D:\Docs\归档".to_string()],
        pinned: true,
        collapsed: false,
        search_open: false,
        search_query: String::new(),
        hovered_button: None,
        current_starred: true,
        scale: 1.0,
    };
    let ribbon_img = render_d2d_offscreen_premul(
        gfx,
        ribbon_rect.width() as u32,
        ribbon_rect.height() as u32,
        |rt| {
            let bounds = RectF::from_xywh(0.0, 0.0, ribbon_rect.width() as f32, ribbon_rect.height() as f32);
            let bg_ctx = build_frosted_ctx_for_region(
                rt,
                &canvas,
                ribbon_rect,
                matches!(snap.surface_material, SurfaceMaterialKind::Solid | SurfaceMaterialKind::Warm),
                bounds.width(),
                bounds.height(),
                PointF::new(0.0, 0.0),
            );
            let _ = render_dialog_ribbon_scene_d2d(
                gfx,
                rt,
                bounds,
                &ribbon_model,
                &palette,
                floating_style,
                bg_ctx.as_ref(),
                i18n,
            );
        },
    )?;
    composite_premul_onto(&mut canvas, &ribbon_img, ribbon_rect.left, ribbon_rect.top);

    // 2. 右侧模拟阅读器选中文本 + 划词翻译小图标 (`SelectionTranslateBadge`)
    let doc_rect = RectI::from_xywh(884, 96, 720, 176);
    draw_soft_shadow_on_canvas(gfx, &mut canvas, doc_rect, 12.0)?;
    let doc_img = render_d2d_offscreen_premul(gfx, doc_rect.width() as u32, doc_rect.height() as u32, |rt| {
        let dw = doc_rect.width() as f32;
        let dh = doc_rect.height() as f32;
        fill_round(rt, 0.0, 0.0, dw, dh, 12.0, 0xFFFFFF, 0.96);
        stroke_round(rt, 0.5, 0.5, dw - 0.5, dh - 0.5, 12.0, 0xCBD5E1, 0.9, 1.0);
        draw_txt(
            gfx,
            rt,
            "技术文档选区划词场景预览",
            RectF::new(22.0, 16.0, dw - 22.0, 44.0),
            0x475569,
            12.4,
            TextWeight::SemiBold,
            TextAlign::Leading,
            false,
        );
        fill_round(rt, 20.0, 58.0, 520.0, 96.0, 6.0, 0xBFDBFE, 0.72);
        draw_txt(
            gfx,
            rt,
            "resilient zero-copy rendering pipeline",
            RectF::new(30.0, 60.0, 512.0, 94.0),
            0x0F172A,
            14.2,
            TextWeight::SemiBold,
            TextAlign::Leading,
            false,
        );
        draw_txt(
            gfx,
            rt,
            "悬停或点击右侧微晶翻译浮球即可即时弹出双语词典与音标卡",
            RectF::new(22.0, 114.0, dw - 22.0, 146.0),
            0x64748B,
            12.2,
            TextWeight::Medium,
            TextAlign::Leading,
            false,
        );
    })?;
    composite_premul_onto(&mut canvas, &doc_img, doc_rect.left, doc_rect.top);

    let orb_rect = RectI::from_xywh(1426, 152, 38, 38);
    let orb_img = render_d2d_offscreen_premul(gfx, 38, 38, |rt| {
        let bg_ctx = build_frosted_ctx_for_region(
            rt,
            &canvas,
            orb_rect,
            matches!(snap.surface_material, SurfaceMaterialKind::Solid | SurfaceMaterialKind::Warm),
            38.0,
            38.0,
            PointF::new(0.0, 0.0),
        );
        render_selection_badge_scene_d2d(
            gfx,
            rt,
            RectF::from_xywh(0.0, 0.0, 38.0, 38.0),
            true,
            &palette,
            floating_style,
            bg_ctx.as_ref(),
            i18n,
        );
    })?;
    composite_premul_onto(&mut canvas, &orb_img, orb_rect.left, orb_rect.top);

    // 3. 右侧下方轻量划词翻译结果卡 (`QuickTranslateSceneModel`)
    let tr_rect = RectI::from_xywh(920, 310, 500, 340);
    draw_soft_shadow_on_canvas(gfx, &mut canvas, tr_rect, 14.0)?;
    let tr_model = QuickTranslateSceneModel {
        state: QuickTranslatePopupState::Ready,
        pinned: true,
        source_lang: "en".to_string(),
        detected_source_lang: "en".to_string(),
        target_lang: "zh-CN".to_string(),
        engine_label: "DeepL 引擎".to_string(),
        source_text: "resilient zero-copy rendering pipeline".to_string(),
        source_expanded: true,
        translated_text: "具备高容错恢复能力的零拷贝渲染管线".to_string(),
        error_message: String::new(),
        dictionary: Some(QuickDictionaryEntry {
            word: "resilient".to_string(),
            phonetic: "/rɪˈzɪliənt/".to_string(),
            part_of_speech: "adj.".to_string(),
            definitions: vec![
                "有弹性的；能迅速恢复的；高容错的".to_string(),
                "适应力强的（系统架构）".to_string(),
            ],
            examples: vec!["A resilient rendering pipeline recovers within milliseconds.".to_string()],
        }),
        tts_speaking: false,
        copied_feedback: true,
        in_vocab: true,
        is_traditional_chinese: false,
        hovered: None,
        spinner_phase: 0.0,
        scale: 1.0,
    };
    let tr_img = render_d2d_offscreen_premul(gfx, tr_rect.width() as u32, tr_rect.height() as u32, |rt| {
        let bounds = RectF::from_xywh(0.0, 0.0, tr_rect.width() as f32, tr_rect.height() as f32);
        let bg_ctx = build_frosted_ctx_for_region(
            rt,
            &canvas,
            tr_rect,
            matches!(snap.surface_material, SurfaceMaterialKind::Solid | SurfaceMaterialKind::Warm),
            bounds.width(),
            bounds.height(),
            PointF::new(0.0, 0.0),
        );
        let _ = render_quick_translate_scene_d2d(
            gfx,
            rt,
            bounds,
            &tr_model,
            &palette,
            floating_style,
            bg_ctx.as_ref(),
            i18n,
        );
    })?;
    composite_premul_onto(&mut canvas, &tr_img, tr_rect.left, tr_rect.top);

    let out_path = out_dir.join("dialog_ribbon_and_translate.png");
    let bytes = save_image_png(&canvas, &out_path)?;
    Ok((bytes, w, h))
}

/// 快照 4：`locksmith_queue_toast.png` (1680x960)
/// 展示文件占用扫描解锁面板 + 剪贴板悬停富媒体预览卡 + 粘贴队列胶囊 + 双态 Toast 通知。
fn generate_locksmith_queue_toast(
    gfx: &SharedGraphics,
    out_dir: &Path,
) -> Result<(u64, u32, u32), String> {
    let w = 1680u32;
    let h = 960u32;
    apply_snapshot_theme(false, SurfaceMaterialKind::Mica, "frosted");
    let snap = OverlayThemeHub::global().snapshot();
    let palette = OverlayThemeHub::global().current_palette();
    let floating_style = OverlayThemeHub::global().current_floating_style();
    let i18n = OverlayI18n::global();

    let mut canvas = build_simulated_desktop_bg(gfx, w, h, false)?;

    // 1. 左侧 File Locksmith 文件占用解锁面板（充足宽度防按钮/保护徽标裁切）
    let lock_rect = RectI::from_xywh(56, 76, 824, 560);
    draw_soft_shadow_on_canvas(gfx, &mut canvas, lock_rect, 14.0)?;
    let lock_model = FileLocksmithSceneModel {
        target_path: r"D:\Projects\Tools3000\target\release\Tools3000_Core.dll".to_string(),
        scanning: false,
        pinned: true,
        is_elevated: true,
        scan_result: FileLockScanResult {
            ok: true,
            is_directory: false,
            restart_manager_loaded: true,
            elapsed_ms: 14,
            target_path: r"D:\Projects\Tools3000\target\release\Tools3000_Core.dll".to_string(),
            processes: vec![
                FileLockProcessInfo {
                    pid: 14280,
                    exe_name: "Code.exe".to_string(),
                    exe_path: r"C:\Users\Yy1\AppData\Local\Programs\Microsoft VS Code\Code.exe".to_string(),
                    display_name: "Visual Studio Code 语言服务器".to_string(),
                    locked_paths: vec![r"D:\Projects\Tools3000\target\release\Tools3000_Core.dll".to_string()],
                    risk: LockProcessRisk::Normal,
                    via_restart_manager: true,
                    via_handle_scan: false,
                },
                FileLockProcessInfo {
                    pid: 6412,
                    exe_name: "explorer.exe".to_string(),
                    exe_path: r"C:\Windows\explorer.exe".to_string(),
                    display_name: "Windows 资源管理器缩略图宿主".to_string(),
                    locked_paths: vec![r"D:\Projects\Tools3000\target\release\Tools3000_Core.dll".to_string()],
                    risk: LockProcessRisk::Explorer,
                    via_restart_manager: true,
                    via_handle_scan: true,
                },
                FileLockProcessInfo {
                    pid: 1024,
                    exe_name: "svchost.exe".to_string(),
                    exe_path: r"C:\Windows\System32\svchost.exe".to_string(),
                    display_name: "Windows 系统核心服务宿主".to_string(),
                    locked_paths: vec![r"D:\Projects\Tools3000\target\release\Tools3000_Core.dll".to_string()],
                    risk: LockProcessRisk::CriticalSystem,
                    via_restart_manager: false,
                    via_handle_scan: true,
                },
            ],
        },
        status_banner: "已识别 3 个占用句柄（系统关键进程已自动启用保护拦截）".to_string(),
        scroll_y: 0.0,
        hovered: None,
        scale: 1.0,
    };
    let lock_img = render_d2d_offscreen_premul(gfx, lock_rect.width() as u32, lock_rect.height() as u32, |rt| {
        let bounds = RectF::from_xywh(0.0, 0.0, lock_rect.width() as f32, lock_rect.height() as f32);
        let bg_ctx = build_frosted_ctx_for_region(
            rt,
            &canvas,
            lock_rect,
            matches!(snap.surface_material, SurfaceMaterialKind::Solid | SurfaceMaterialKind::Warm),
            bounds.width(),
            bounds.height(),
            PointF::new(0.0, 0.0),
        );
        let _ = render_file_locksmith_scene_d2d(
            gfx,
            rt,
            bounds,
            &lock_model,
            &palette,
            floating_style,
            bg_ctx.as_ref(),
            i18n,
        );
    })?;
    composite_premul_onto(&mut canvas, &lock_img, lock_rect.left, lock_rect.top);

    // 2. 右上剪贴板悬停富媒体预览卡 (`ClipboardHoverPreviewSceneModel`)
    let hover_rect = RectI::from_xywh(924, 76, 440, 290);
    draw_soft_shadow_on_canvas(gfx, &mut canvas, hover_rect, 14.0)?;
    let hover_model = ClipboardHoverPreviewSceneModel {
        item: ClipboardHoverPreviewItem {
            id: 42,
            kind: HoverPreviewKind::Code,
            title: "Rust Direct2D 离屏预乘管线".to_string(),
            content: "pub fn render_frosted_glass(rt: &ID2D1RenderTarget) {\n    // 64B 对齐安全垫 + 微晶折射层\n    draw_glass_capsule_d2d(rt, bounds, 14.0, palette);\n}".to_string(),
            source_app: "Visual Studio Code".to_string(),
            timestamp_label: "刚刚".to_string(),
            language_hint: "Rust".to_string(),
            char_count: 138,
            line_count: 4,
            image_width: 0,
            image_height: 0,
            image_path: None,
            image_buf: None,
            file_paths: Vec::new(),
            ..Default::default()
        },
        scale: 1.0,
    };
    let hover_img = render_d2d_offscreen_premul(gfx, hover_rect.width() as u32, hover_rect.height() as u32, |rt| {
        let rw = hover_rect.width() as f32;
        let rh = hover_rect.height() as f32;
        let bg_ctx = build_frosted_ctx_for_region(
            rt,
            &canvas,
            hover_rect,
            matches!(snap.surface_material, SurfaceMaterialKind::Solid | SurfaceMaterialKind::Warm),
            rw,
            rh,
            PointF::new(0.0, 0.0),
        );
        render_clipboard_hover_preview_scene_d2d(
            gfx,
            rt,
            rw,
            rh,
            &hover_model,
            &palette,
            floating_style,
            bg_ctx.as_ref(),
        );
    })?;
    composite_premul_onto(&mut canvas, &hover_img, hover_rect.left, hover_rect.top);

    // 3. 右中粘贴队列交互胶囊 (`PasteQueueSceneModel`)
    let pq_layout = PasteQueueOverlay::compute_layout_metrics(1.0, 1.0, w as i32);
    let pq_rect = RectI::from_xywh(924, 412, pq_layout.window_width, pq_layout.window_height);
    let pq_model = PasteQueueSceneModel {
        snapshot: PasteQueueSnapshot {
            active: true,
            recording: true,
            auto_filling: true,
            current_index: 1,
            total_count: 4,
            next_preview_text: "订单编号 #T3K-20261028".to_string(),
        },
        layout: pq_layout,
        hovered_button: PasteQueueButtonId::PasteNext,
        pulse_phase: 0.65,
        scale: 1.0,
    };
    let pq_img = render_d2d_offscreen_premul(gfx, pq_rect.width() as u32, pq_rect.height() as u32, |rt| {
        let rw = pq_rect.width() as f32;
        let rh = pq_rect.height() as f32;
        let bg_ctx = build_frosted_ctx_for_region(
            rt,
            &canvas,
            pq_rect,
            matches!(snap.surface_material, SurfaceMaterialKind::Solid | SurfaceMaterialKind::Warm),
            rw,
            rh,
            PointF::new(0.0, 0.0),
        );
        render_paste_queue_scene_d2d(
            gfx,
            rt,
            rw,
            rh,
            &pq_model,
            &palette,
            floating_style,
            bg_ctx.as_ref(),
        );
    })?;
    composite_premul_onto(&mut canvas, &pq_img, pq_rect.left, pq_rect.top);

    // 4. 右下双态 Toast 轻提示胶囊堆栈
    let toast_specs = [
        (
            RectI::from_xywh(924, 536, 480, 74),
            ToastTone::Success,
            "已释放 2 个非系统进程的文件句柄锁定",
        ),
        (
            RectI::from_xywh(924, 626, 480, 74),
            ToastTone::Info,
            "粘贴队列录制中：按 Ctrl+V 顺序出队下一项",
        ),
    ];
    for (trc, tone, msg) in toast_specs {
        let t_model = ToastSceneModel {
            message: msg.to_string(),
            tone,
            opacity: 1.0,
            scale: 1.0,
        };
        let t_img = render_d2d_offscreen_premul(gfx, trc.width() as u32, trc.height() as u32, |rt| {
            let rw = trc.width() as f32;
            let rh = trc.height() as f32;
            let bg_ctx = build_frosted_ctx_for_region(
                rt,
                &canvas,
                trc,
                matches!(snap.surface_material, SurfaceMaterialKind::Solid | SurfaceMaterialKind::Warm),
                rw,
                rh,
                PointF::new(0.0, 0.0),
            );
            render_toast_scene_d2d(
                gfx,
                rt,
                rw,
                rh,
                &t_model,
                &palette,
                floating_style,
                bg_ctx.as_ref(),
            );
        })?;
        composite_premul_onto(&mut canvas, &t_img, trc.left, trc.top);
    }

    let out_path = out_dir.join("locksmith_queue_toast.png");
    let bytes = save_image_png(&canvas, &out_path)?;
    Ok((bytes, w, h))
}

/// 生成 4 张 Phase 4 高清中文像素级离线视觉自检 PNG。
pub fn run_snapshot_phase4(out_dir: &Path) -> i32 {
    unsafe {
        let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
    }
    OverlayI18n::global().set_language("zh-CN");
    if let Err(err) = std::fs::create_dir_all(out_dir) {
        t3k_error!("无法创建 Phase 4 快照输出目录 {}: {}", out_dir.display(), err);
        unsafe {
            CoUninitialize();
        }
        return 1;
    }

    let gfx = match SharedGraphics::new() {
        Ok(g) => g,
        Err(err) => {
            t3k_error!("Phase 4 快照初始化 SharedGraphics 失败: {}", err);
            unsafe {
                CoUninitialize();
            }
            return 2;
        }
    };

    type SnapshotJobFn = fn(&SharedGraphics, &Path) -> Result<(u64, u32, u32), String>;
    let jobs: [(&str, SnapshotJobFn); 4] = [
        ("annotator_and_spotlight.png", generate_annotator_and_spotlight),
        ("gesture_and_keycast.png", generate_gesture_and_keycast),
        ("dialog_ribbon_and_translate.png", generate_dialog_ribbon_and_translate),
        ("locksmith_queue_toast.png", generate_locksmith_queue_toast),
    ];

    let mut exit_code = 0;
    for (name, func) in jobs {
        match func(&gfx, out_dir) {
            Ok((bytes, w, h)) => {
                t3k_info!(
                    "[OK] Phase 4 快照已生成: {} ({}x{}, {} bytes)",
                    out_dir.join(name).display(),
                    w,
                    h,
                    bytes
                );
            }
            Err(err) => {
                t3k_error!("[ERROR] Phase 4 快照 {} 生成失败: {}", name, err);
                exit_code = 3;
            }
        }
    }

    unsafe {
        CoUninitialize();
    }
    exit_code
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn phase4_visual_snapshots_render_all_four_pngs_cleanly() {
        let _guard = crate::native_win::lock_test_ui();
        let dir = std::env::temp_dir().join(format!("t3k_phase4_snap_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);

        let code = run_snapshot_phase4(&dir);
        assert_eq!(code, 0, "run_snapshot_phase4 must exit with 0");

        let expected = [
            ("annotator_and_spotlight.png", 1440u64, 900u64),
            ("gesture_and_keycast.png", 1280, 760),
            ("dialog_ribbon_and_translate.png", 1440, 860),
            ("locksmith_queue_toast.png", 1440, 860),
        ];
        for (name, _min_w, _min_h) in expected {
            let p = dir.join(name);
            assert!(p.exists(), "missing phase4 png: {}", p.display());
            let bytes = std::fs::read(&p).expect("read phase4 png");
            assert!(bytes.len() > 20_000, "png too small: {}", p.display());
            assert_eq!(&bytes[0..8], b"\x89PNG\r\n\x1a\n", "invalid PNG signature for {name}");
            let w = u32::from_be_bytes([bytes[16], bytes[17], bytes[18], bytes[19]]);
            let h = u32::from_be_bytes([bytes[20], bytes[21], bytes[22], bytes[23]]);
            assert!(w >= _min_w as u32 && h >= _min_h as u32, "unexpected PNG dimensions {w}x{h} for {name}");
        }

        let _ = std::fs::remove_dir_all(&dir);
    }
}

//! 径向柔边聚光灯 D2D 渲染引擎 (`spotlight_zoom/spotlight_render.rs`)。
//!
//! 职责边界（1:1 对照 `SpotlightOverlayRenderer.cpp`，彻底消灭旧版四矩形硬切方块）：
//! - 使用 `ID2D1RadialGradientBrush` (`D2D1_EXTEND_MODE_CLAMP`) 实现真正全屏柔边径向开孔；
//! - 绘制 3D 晶莹光晕球体、主题强调色边缘描边与电影放大伴随双层高通透定位光环；
//! - 支持鼠标点击水波纹、光流轨迹粒子与底部 16 语种微晶提示胶囊；
//! - 导出纯函数 `render_spotlight_scene_d2d`，供实机 `Tools3000_SpotlightOverlay` 与 `--snapshot-phase4` 共享。

use t3k_graphics::{ColorF, PointF, RectF, ThemePalette};
use t3k_overlays::{
    CinemaZoomInputPolicy, ClickRipple, SpotlightAnimState, TrailParticle, TrailParticleKind,
    hsl_to_rgb, resolve_spotlight_color,
};
use windows::Win32::Graphics::Direct2D::Common::D2D1_GRADIENT_STOP;
use windows::Win32::Graphics::Direct2D::{
    D2D1_ELLIPSE, D2D1_EXTEND_MODE_CLAMP, D2D1_GAMMA_2_2, D2D1_RADIAL_GRADIENT_BRUSH_PROPERTIES,
    ID2D1RenderTarget,
};
use windows_numerics::Vector2;

use crate::native_win::color_to_d2d;
use crate::overlay_i18n::OverlayI18n;
use crate::overlays::shared_ui::{draw_badge_pill_d2d, draw_ellipse, fill_ellipse};
use crate::render::d2d::{SharedGraphics, rect_f};

/// 默认背景暗幕不透明度。
pub const DEFAULT_SPOTLIGHT_DIM_OPACITY: f32 = 0.62;
/// 最小/最大聚光灯半径 (DIP)。
pub const MIN_SPOTLIGHT_RADIUS: f32 = 48.0;
pub const MAX_SPOTLIGHT_RADIUS: f32 = 520.0;
/// 最小/最大背景弱化度。
pub const MIN_DIM_OPACITY: f32 = 0.15;
pub const MAX_DIM_OPACITY: f32 = 0.90;

/// 纯 D2D 聚光灯场景描述。
#[derive(Debug, Clone)]
pub struct SpotlightRenderScene {
    pub canvas_size: (f32, f32),
    pub center_local: (f32, f32),
    pub radius_px: f32,
    pub dim_opacity: f32,
    pub anim_alpha: f32,
    pub focus_progress: f32,
    pub anim_state: SpotlightAnimState,
    pub ring_only_mode: bool,
    pub cinema_zoom_level: f32,
    pub spotlight_color_spec: String,
    pub accent_id: String,
    pub ui_scale: f32,
    pub now_ms: u64,
    pub ripples: Vec<ClickRipple>,
    pub trail: Vec<TrailParticle>,
    pub show_hint_pill: bool,
    pub clear_transparent: bool,
}

impl Default for SpotlightRenderScene {
    fn default() -> Self {
        Self {
            canvas_size: (1920.0, 1080.0),
            center_local: (960.0, 540.0),
            radius_px: 150.0,
            dim_opacity: DEFAULT_SPOTLIGHT_DIM_OPACITY,
            anim_alpha: 1.0,
            focus_progress: 1.0,
            anim_state: SpotlightAnimState::Holding,
            ring_only_mode: false,
            cinema_zoom_level: 1.0,
            spotlight_color_spec: "auto".to_string(),
            accent_id: "blue".to_string(),
            ui_scale: 1.0,
            now_ms: 0,
            ripples: Vec::new(),
            trail: Vec::new(),
            show_hint_pill: true,
            clear_transparent: true,
        }
    }
}

#[inline]
fn v2(x: f32, y: f32) -> Vector2 {
    Vector2 { x, y }
}

/// 纯 D2D 径向柔边聚光灯场景渲染器（实机窗口与 `--snapshot-phase4` 共用）。
pub fn render_spotlight_scene_d2d(
    gfx: &SharedGraphics,
    rt: &ID2D1RenderTarget,
    scene: &SpotlightRenderScene,
    palette: &ThemePalette,
    i18n: &OverlayI18n,
) {
    let w = scene.canvas_size.0.max(1.0);
    let h = scene.canvas_size.1.max(1.0);
    let s = scene.ui_scale.clamp(0.75, 4.0);
    let cx = scene.center_local.0;
    let cy = scene.center_local.1;
    let alpha = scene.anim_alpha.clamp(0.0, 1.0);
    let accent = resolve_spotlight_color(
        &scene.spotlight_color_spec,
        &scene.accent_id,
        palette.is_dark,
        1.0,
    );

    if scene.clear_transparent {
        unsafe {
            rt.Clear(Some(&color_to_d2d(ColorF::rgba(0.0, 0.0, 0.0, 0.0))));
        }
    }

    let is_cursor_only = !scene.ring_only_mode && scene.cinema_zoom_level > 1.01;
    if alpha > 0.01 {
        if is_cursor_only {
            // CinemaZoom 纯光标跟踪模式：不压暗桌面、不画聚光灯圆环，仅透传 Esc/滚轮交互与点击特效。
        } else if scene.ring_only_mode {
            // 电影放大伴随光环：绝不压暗全屏，只渲染反向倍率补偿双层高亮定位环
            let ring_zoom_scale =
                CinemaZoomInputPolicy::compute_zoom_compensated_ring_scale(scene.cinema_zoom_level);
            let u = s * ring_zoom_scale;
            let ring_r = 22.0 * u;
            let halo_r = 29.0 * u;
            draw_ellipse(
                rt,
                PointF::new(cx, cy),
                halo_r,
                halo_r,
                (5.2 * u).max(1.2),
                accent.with_alpha(0.30 * alpha),
            );
            draw_ellipse(
                rt,
                PointF::new(cx, cy),
                ring_r,
                ring_r,
                (2.4 * u).max(1.0),
                accent.with_alpha(0.92 * alpha),
            );
            draw_ellipse(
                rt,
                PointF::new(cx, cy),
                (ring_r - 1.6 * u).max(3.0),
                (ring_r - 1.6 * u).max(3.0),
                (1.1 * u).max(0.7),
                ColorF::rgba(1.0, 1.0, 1.0, 0.55 * alpha),
            );
        } else {
            let radius = (scene.radius_px * s).clamp(MIN_SPOTLIGHT_RADIUS, MAX_SPOTLIGHT_RADIUS * s);
            let dim_a = (scene.dim_opacity.clamp(MIN_DIM_OPACITY, MAX_DIM_OPACITY) * alpha)
                .clamp(0.0, 0.94);

            // 1. 真正径向渐变压暗开孔（D2D1_EXTEND_MODE_CLAMP 自动向全屏外延展满暗幕，0 硬边接缝）
            let outer_r = (radius * 1.24).max(radius + 18.0 * s);
            let inner_stop = (radius * 0.72 / outer_r).clamp(0.10, 0.78);
            let mid1_stop = (inner_stop + (1.0 - inner_stop) * 0.38).min(0.90);
            let mid2_stop = (inner_stop + (1.0 - inner_stop) * 0.74).min(0.97);
            let dim_stops = [
                windows::Win32::Graphics::Direct2D::Common::D2D1_GRADIENT_STOP {
                    position: 0.0,
                    color: color_to_d2d(ColorF::rgba(0.0, 0.0, 0.0, 0.0)),
                },
                windows::Win32::Graphics::Direct2D::Common::D2D1_GRADIENT_STOP {
                    position: inner_stop,
                    color: color_to_d2d(ColorF::rgba(0.0, 0.0, 0.0, 0.0)),
                },
                windows::Win32::Graphics::Direct2D::Common::D2D1_GRADIENT_STOP {
                    position: mid1_stop,
                    color: color_to_d2d(ColorF::rgba(0.0, 0.0, 0.0, dim_a * 0.30)),
                },
                windows::Win32::Graphics::Direct2D::Common::D2D1_GRADIENT_STOP {
                    position: mid2_stop,
                    color: color_to_d2d(ColorF::rgba(0.0, 0.0, 0.0, dim_a * 0.76)),
                },
                windows::Win32::Graphics::Direct2D::Common::D2D1_GRADIENT_STOP {
                    position: 1.0,
                    color: color_to_d2d(ColorF::rgba(0.0, 0.0, 0.0, dim_a)),
                },
            ];
            unsafe {
                if let Ok(sc) = rt.CreateGradientStopCollection(
                    &dim_stops,
                    D2D1_GAMMA_2_2,
                    D2D1_EXTEND_MODE_CLAMP,
                ) && let Ok(radial) = rt.CreateRadialGradientBrush(
                    &D2D1_RADIAL_GRADIENT_BRUSH_PROPERTIES {
                        center: v2(cx, cy),
                        gradientOriginOffset: v2(0.0, 0.0),
                        radiusX: outer_r,
                        radiusY: outer_r,
                    },
                    None,
                    &sc,
                ) {
                    rt.FillRectangle(&rect_f(0.0, 0.0, w, h), &radial);
                }
            }

            // 2. 柔光 3D 珍珠边缘高光球体与双层发光环
            let sphere_fade = if scene.anim_state == SpotlightAnimState::FadeOut {
                (1.0 - scene.focus_progress).clamp(0.0, 1.0).powi(3)
            } else {
                1.0
            };
            let sphere_alpha = alpha * sphere_fade;
            if sphere_alpha > 0.02 {
                let rim_stops = [
                    D2D1_GRADIENT_STOP {
                        position: 0.0,
                        color: color_to_d2d(ColorF::rgba(0.0, 0.0, 0.0, 0.0)),
                    },
                    D2D1_GRADIENT_STOP {
                        position: 0.78,
                        color: color_to_d2d(accent.with_alpha(0.04 * sphere_alpha)),
                    },
                    D2D1_GRADIENT_STOP {
                        position: 0.94,
                        color: color_to_d2d(accent.with_alpha(0.24 * sphere_alpha)),
                    },
                    D2D1_GRADIENT_STOP {
                        position: 1.0,
                        color: color_to_d2d(ColorF::rgba(0.0, 0.0, 0.0, 0.0)),
                    },
                ];
                unsafe {
                    if let Ok(sc) = rt.CreateGradientStopCollection(
                        &rim_stops,
                        D2D1_GAMMA_2_2,
                        D2D1_EXTEND_MODE_CLAMP,
                    ) && let Ok(rim_brush) = rt.CreateRadialGradientBrush(
                        &D2D1_RADIAL_GRADIENT_BRUSH_PROPERTIES {
                            center: v2(cx, cy),
                            gradientOriginOffset: v2(-radius * 0.12, -radius * 0.12),
                            radiusX: radius * 1.08,
                            radiusY: radius * 1.08,
                        },
                        None,
                        &sc,
                    ) {
                        rt.FillEllipse(
                            &D2D1_ELLIPSE {
                                point: v2(cx, cy),
                                radiusX: radius * 1.08,
                                radiusY: radius * 1.08,
                            },
                            &rim_brush,
                        );
                    }
                }

                // 外层柔光圈 + 内层清晰高亮框
                draw_ellipse(
                    rt,
                    PointF::new(cx, cy),
                    radius + 2.0 * s,
                    radius + 2.0 * s,
                    4.5 * s,
                    accent.with_alpha(0.22 * sphere_alpha),
                );
                draw_ellipse(
                    rt,
                    PointF::new(cx, cy),
                    radius,
                    radius,
                    1.8 * s,
                    accent.with_alpha(0.86 * sphere_alpha),
                );
            }

            // 3. 入场向心引力双环动效
            if scene.anim_state == SpotlightAnimState::FadeIn {
                let inv = (1.0 - scene.focus_progress).clamp(0.0, 1.0);
                let r1 = radius + inv.powf(1.4) * 120.0 * s;
                draw_ellipse(
                    rt,
                    PointF::new(cx, cy),
                    r1,
                    r1,
                    2.0 * s,
                    accent.with_alpha((0.3 + 0.6 * scene.focus_progress) * alpha),
                );
            }
        }
    }

    // 4. 光流轨迹粒子
    for (idx, p) in scene.trail.iter().enumerate() {
        let el = scene.now_ms.saturating_sub(p.time_ms) as f32;
        let prog = (el / p.duration_ms.max(1.0)).clamp(0.0, 1.0);
        let op = (1.0 - prog) * (1.0 - prog) * 0.82;
        if op <= 0.01 {
            continue;
        }
        let hue = ((idx as f32) * 26.0) % 360.0;
        let col = hsl_to_rgb(hue, 0.86, 0.62, op);
        let px = p.x as f32;
        let py = p.y as f32;
        match p.kind {
            TrailParticleKind::SonarRing => {
                let r = 4.0 * s + p.size * prog;
                draw_ellipse(rt, PointF::new(px, py), r, r, 1.5 * s, col);
            }
            _ => {
                let r = (p.size * (1.0 - prog * 0.5)).max(1.5);
                fill_ellipse(rt, PointF::new(px, py), r, r, col);
            }
        }
    }

    // 5. 点击水波纹特效
    for rip in &scene.ripples {
        let el = scene.now_ms.saturating_sub(rip.start_ms) as f32;
        let prog = (el / rip.duration_ms.max(1.0)).clamp(0.0, 1.0);
        let ease = 1.0 - (1.0 - prog).powi(3);
        let r = 6.0 * s + rip.max_radius * ease;
        let op = (1.0 - ease) * 0.90;
        if op > 0.01 {
            draw_ellipse(
                rt,
                PointF::new(rip.x as f32, rip.y as f32),
                r,
                r,
                (3.0 * s * (1.0 - ease * 0.6)).max(1.0),
                accent.with_alpha(op),
            );
        }
    }

    // 6. 底部 16 语种微晶快捷键提示条
    if scene.show_hint_pill && !scene.ring_only_mode && !is_cursor_only && alpha > 0.15 {
        let hint = i18n.tr(
            "滚轮调径 · Alt+滚轮调暗 · Esc 退出",
            "Scroll: Resize · Alt+Scroll: Dim · Esc: Exit",
        );
        let pill_w = (hint.chars().count() as f32 * 9.8 * s + 34.0 * s).clamp(240.0 * s, w - 32.0);
        let pill_h = 30.0 * s;
        let pill_x = ((w - pill_w) * 0.5).max(16.0);
        let pill_y = (h - 54.0 * s).max(16.0);
        draw_badge_pill_d2d(
            gfx,
            rt,
            RectF::from_xywh(pill_x, pill_y, pill_w, pill_h),
            10.0 * s,
            &hint,
            palette.panel_bg.with_alpha(0.88 * alpha),
            Some(palette.chip_border.with_alpha(0.75 * alpha)),
            palette.primary_text.with_alpha(0.96 * alpha),
            12.2 * s,
            i18n,
        );
    }
}

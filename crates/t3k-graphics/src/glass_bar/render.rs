//! `FloatingGlassBar` Direct2D 微晶玻璃绘制原语子模块。
//!
//! 包含：高对比度 WCAG AAA 实底直绘、单画刷复用多层投影、零 `ID2D1Layer` `ID2D1BitmapBrush`
//! 单 Pass 圆角折射、WARP 快交互直绘、全天候双层微晶白边、多态按钮胶囊、停止胶囊与分隔线。

use windows::Win32::Graphics::Direct2D::Common::D2D1_GRADIENT_STOP;
use windows::Win32::Graphics::Direct2D::{
    D2D1_BITMAP_BRUSH_PROPERTIES, D2D1_BITMAP_INTERPOLATION_MODE_LINEAR, D2D1_BRUSH_PROPERTIES,
    D2D1_ELLIPSE, D2D1_EXTEND_MODE_CLAMP, D2D1_GAMMA_2_2, D2D1_LINEAR_GRADIENT_BRUSH_PROPERTIES,
    D2D1_ROUNDED_RECT, ID2D1RenderTarget,
};
use windows_numerics::Vector2;

use crate::palette::{
    CaptureHudRimTokens, SurfaceMaterial, ThemePalette, should_use_frosted_backdrop,
};
use crate::types::{ColorF, D2dTypeExt, PointF, RectF, SizeF};

use super::{
    ButtonPillState, GlassBackdropContext, GlassPanelStyle, compute_backdrop_brush_transform,
    resolve_glass_panel_render_plan,
};

struct ShadowStep {
    dx: f32,
    dy: f32,
    expand: f32,
    alpha: f32,
}

const KEY_SHADOW_STEPS: [ShadowStep; 3] = [
    ShadowStep { dx: 0.0, dy: 1.0, expand: 0.4, alpha: 0.050 },
    ShadowStep { dx: 0.0, dy: 2.2, expand: 1.4, alpha: 0.036 },
    ShadowStep { dx: 0.0, dy: 3.6, expand: 2.8, alpha: 0.022 },
];

const AMBIENT_SHADOW_STEPS: [ShadowStep; 4] = [
    ShadowStep { dx: 0.0, dy: 4.5, expand: 4.2, alpha: 0.026 },
    ShadowStep { dx: 0.0, dy: 7.5, expand: 8.2, alpha: 0.018 },
    ShadowStep { dx: 0.0, dy: 11.0, expand: 13.5, alpha: 0.012 },
    ShadowStep { dx: 0.0, dy: 15.0, expand: 20.0, alpha: 0.006 },
];

const FAST_SHADOW_STEPS: [ShadowStep; 2] = [
    ShadowStep { dx: 0.0, dy: 8.0, expand: 10.0, alpha: 0.036 },
    ShadowStep { dx: 0.0, dy: 2.2, expand: 1.8, alpha: 0.072 },
];

/// 绘制通用微晶玻璃浮岛底板（高对比度实底保护 + 单画刷外投影 + 零 Layer `ID2D1BitmapBrush` 折射 + 顶棱微光）。
pub fn draw_glass_panel(
    rt: &ID2D1RenderTarget,
    rect: RectF,
    radius: f32,
    style: &GlassPanelStyle,
    palette: &ThemePalette,
    backdrop: Option<&GlassBackdropContext>,
    transparency_enabled: bool,
) {
    if !rect.is_valid() {
        return;
    }
    let ss = style.shadow_scale.clamp(1.0, 4.0);
    let full_surface_mode = rect.left <= 0.5 && rect.top <= 0.5;
    let rr = D2D1_ROUNDED_RECT {
        rect: rect.to_d2d(),
        radiusX: radius,
        radiusY: radius,
    };

    if palette.is_high_contrast {
        unsafe {
            if full_surface_mode {
                let clear = ColorF::TRANSPARENT.to_d2d();
                rt.Clear(Some(&clear));
            }
            let bg = palette.panel_bg.to_d2d();
            if let Ok(brush) = rt.CreateSolidColorBrush(&bg, None) {
                rt.FillRoundedRectangle(&rr, &brush);
                let bw = 1.75 * ss;
                let inset = bw * 0.5;
                let b_rect = rect.inset(inset, inset);
                if b_rect.is_valid() {
                    let border_col = palette.panel_outer_border.to_d2d();
                    brush.SetColor(&border_col);
                    let brr = D2D1_ROUNDED_RECT {
                        rect: b_rect.to_d2d(),
                        radiusX: (radius - inset).max(1.0),
                        radiusY: (radius - inset).max(1.0),
                    };
                    rt.DrawRoundedRectangle(&brr, &brush, bw, None);
                }
            }
        }
        return;
    }

    let has_live_backdrop = should_use_frosted_backdrop(
        style.overlay_style,
        style.material,
        false,
        transparency_enabled,
    ) && backdrop.is_some_and(|ctx| ctx.canvas_size.width > 1.0 && ctx.canvas_size.height > 1.0);

    let plan = resolve_glass_panel_render_plan(
        full_surface_mode,
        has_live_backdrop,
        style.fast_interactive_mode,
    );

    unsafe {
        if full_surface_mode {
            let clear = ColorF::TRANSPARENT.to_d2d();
            rt.Clear(Some(&clear));
        } else {
            let shadow_mul = if style.is_dark { 1.28 } else { 0.96 };
            let (sr, sg, sb) = if style.is_dark {
                (0.0, 0.0, 0.0)
            } else {
                (10.0 / 255.0, 18.0 / 255.0, 34.0 / 255.0)
            };
            let init = ColorF::rgba(sr, sg, sb, 0.0).to_d2d();
            if let Ok(shadow_brush) = rt.CreateSolidColorBrush(&init, None) {
                let draw_steps = |steps: &[ShadowStep]| {
                    for st in steps {
                        let c = ColorF::rgba(sr, sg, sb, (st.alpha * shadow_mul).min(0.65)).to_d2d();
                        shadow_brush.SetColor(&c);
                        let exp = st.expand * ss;
                        let dx = st.dx * ss;
                        let dy = st.dy * ss;
                        let s_rect = RectF::new(
                            rect.left - exp + dx,
                            rect.top - exp + dy,
                            rect.right + exp + dx,
                            rect.bottom + exp + dy,
                        );
                        let s_rr = D2D1_ROUNDED_RECT {
                            rect: s_rect.to_d2d(),
                            radiusX: radius + exp,
                            radiusY: radius + exp,
                        };
                        rt.FillRoundedRectangle(&s_rr, &shadow_brush);
                    }
                };
                if plan.shadow_layer_count <= 2 {
                    draw_steps(&FAST_SHADOW_STEPS);
                } else {
                    draw_steps(&AMBIENT_SHADOW_STEPS);
                    draw_steps(&KEY_SHADOW_STEPS);
                }
            }
        }

        let mut backdrop_drawn = false;
        if plan.use_live_backdrop_brush
            && let Some(ctx) = backdrop
        {
            let d2d_bmp_size = ctx.blurred_bitmap.GetSize();
            let bmp_size = SizeF::new(d2d_bmp_size.width, d2d_bmp_size.height);
            if bmp_size.width > 1.0 && bmp_size.height > 1.0 {
                let inv_w = 1.0 / ctx.canvas_size.width;
                let inv_h = 1.0 / ctx.canvas_size.height;
                let rel_l = (rect.left - ctx.canvas_origin.x) * inv_w;
                let rel_t = (rect.top - ctx.canvas_origin.y) * inv_h;
                let rel_r = (rect.right - ctx.canvas_origin.x) * inv_w;
                let rel_b = (rect.bottom - ctx.canvas_origin.y) * inv_h;
                if rel_r > 0.0 && rel_l < 1.0 && rel_b > 0.0 && rel_t < 1.0 {
                    let xf = compute_backdrop_brush_transform(
                        ctx.canvas_origin,
                        ctx.canvas_size,
                        bmp_size,
                    );
                    let bmp_props = D2D1_BITMAP_BRUSH_PROPERTIES {
                        extendModeX: D2D1_EXTEND_MODE_CLAMP,
                        extendModeY: D2D1_EXTEND_MODE_CLAMP,
                        interpolationMode: D2D1_BITMAP_INTERPOLATION_MODE_LINEAR,
                    };
                    let brush_props = D2D1_BRUSH_PROPERTIES {
                        opacity: 1.0,
                        transform: xf,
                    };
                    if let Ok(bmp_brush) = rt.CreateBitmapBrush(
                        &ctx.blurred_bitmap,
                        Some(&bmp_props),
                        Some(&brush_props),
                    ) {
                        rt.FillRoundedRectangle(&rr, &bmp_brush);
                        backdrop_drawn = true;
                    }
                }
            }
        }

        if !plan.use_body_gradient {
            let fast_body = if backdrop_drawn {
                let a = match style.material {
                    SurfaceMaterial::Acrylic => if style.is_dark { 0.61 } else { 0.53 },
                    SurfaceMaterial::WarmPaper => if style.is_dark { 0.725 } else { 0.65 },
                    _ => if style.is_dark { 0.68 } else { 0.59 },
                };
                if style.is_dark {
                    palette.panel_bg.shift_luminance(0.008, a)
                } else if style.material == SurfaceMaterial::WarmPaper {
                    ColorF::from_hex(0xFFFDF8, a)
                } else {
                    ColorF::rgb_u8(252, 253, 255, a)
                }
            } else if style.material == SurfaceMaterial::WarmPaper {
                ColorF::from_hex(if style.is_dark { 0x26211F } else { 0xFFFDF8 }, 1.0)
            } else if style.is_dark {
                ColorF::from_hex(0x181A20, 1.0)
            } else {
                ColorF::WHITE
            };

            let body_c = fast_body.to_d2d();
            if let Ok(brush) = rt.CreateSolidColorBrush(&body_c, None) {
                rt.FillRoundedRectangle(&rr, &brush);
                let inner = rect.inset(0.55, 0.55);
                if inner.is_valid() {
                    let rim_c =
                        ColorF::rgba(1.0, 1.0, 1.0, if style.is_dark { 0.16 } else { 0.80 })
                            .to_d2d();
                    brush.SetColor(&rim_c);
                    let irr = D2D1_ROUNDED_RECT {
                        rect: inner.to_d2d(),
                        radiusX: (radius - 0.55).max(1.0),
                        radiusY: (radius - 0.55).max(1.0),
                    };
                    rt.DrawRoundedRectangle(&irr, &brush, 1.0, None);
                }
                let outer_c = if style.is_dark {
                    ColorF::rgba(0.0, 0.0, 0.0, if full_surface_mode { 0.42 } else { 0.50 })
                        .to_d2d()
                } else {
                    ColorF::rgb_u8(15, 23, 42, if full_surface_mode { 0.13 } else { 0.12 })
                        .to_d2d()
                };
                brush.SetColor(&outer_c);
                let (out_r, rad) = if full_surface_mode {
                    (rect.inset(0.5, 0.5), (radius - 0.5).max(1.0))
                } else {
                    (rect.expand(0.45, 0.45), radius + 0.45)
                };
                let orr = D2D1_ROUNDED_RECT {
                    rect: out_r.to_d2d(),
                    radiusX: rad,
                    radiusY: rad,
                };
                rt.DrawRoundedRectangle(&orr, &brush, 0.95, None);
            }
            return;
        }

        let (body_top, body_bot) = if backdrop_drawn {
            let (ta, ba) = match style.material {
                SurfaceMaterial::Acrylic => {
                    if style.is_dark { (0.58, 0.64) } else { (0.56, 0.50) }
                }
                SurfaceMaterial::WarmPaper => {
                    if style.is_dark { (0.70, 0.75) } else { (0.68, 0.62) }
                }
                _ => if style.is_dark { (0.66, 0.70) } else { (0.62, 0.56) },
            };
            if style.is_dark {
                (
                    palette.panel_bg.shift_luminance(0.020, ta),
                    palette.panel_bg.shift_luminance(-0.012, ba),
                )
            } else if style.material == SurfaceMaterial::WarmPaper {
                (ColorF::from_hex(0xFFFDF8, ta), ColorF::from_hex(0xFBF7EC, ba))
            } else {
                (ColorF::rgba(1.0, 1.0, 1.0, ta), ColorF::rgb_u8(248, 250, 253, ba))
            }
        } else if style.material == SurfaceMaterial::WarmPaper {
            if style.is_dark {
                (ColorF::from_hex(0x2B2523, 1.0), ColorF::from_hex(0x231E1C, 1.0))
            } else {
                (ColorF::from_hex(0xFFFDF8, 1.0), ColorF::from_hex(0xFBF8F0, 1.0))
            }
        } else if style.is_dark {
            (ColorF::from_hex(0x1E2129, 1.0), ColorF::from_hex(0x16181E, 1.0))
        } else {
            (ColorF::WHITE, ColorF::WHITE)
        };

        let body_stops = [
            D2D1_GRADIENT_STOP { position: 0.0, color: body_top.to_d2d() },
            D2D1_GRADIENT_STOP { position: 1.0, color: body_bot.to_d2d() },
        ];
        let body_props = D2D1_LINEAR_GRADIENT_BRUSH_PROPERTIES {
            startPoint: Vector2 { x: rect.left, y: rect.top },
            endPoint: Vector2 { x: rect.left, y: rect.bottom },
        };
        if let Ok(sc) =
            rt.CreateGradientStopCollection(&body_stops, D2D1_GAMMA_2_2, D2D1_EXTEND_MODE_CLAMP)
            && let Ok(grad) = rt.CreateLinearGradientBrush(&body_props, None, &sc)
        {
            rt.FillRoundedRectangle(&rr, &grad);
        } else {
            let fallback = body_top.to_d2d();
            if let Ok(b) = rt.CreateSolidColorBrush(&fallback, None) {
                rt.FillRoundedRectangle(&rr, &b);
            }
        }

        let inner = rect.inset(0.55, 0.55);
        if inner.is_valid() {
            let rim_stops = [
                D2D1_GRADIENT_STOP {
                    position: 0.0,
                    color: ColorF::rgba(1.0, 1.0, 1.0, if style.is_dark { 0.22 } else { 0.92 })
                        .to_d2d(),
                },
                D2D1_GRADIENT_STOP {
                    position: 0.42,
                    color: ColorF::rgba(1.0, 1.0, 1.0, if style.is_dark { 0.08 } else { 0.45 })
                        .to_d2d(),
                },
                D2D1_GRADIENT_STOP {
                    position: 1.0,
                    color: if style.is_dark {
                        ColorF::rgba(1.0, 1.0, 1.0, 0.04)
                    } else {
                        ColorF::rgb_u8(226, 232, 240, 0.34)
                    }
                    .to_d2d(),
                },
            ];
            let rim_props = D2D1_LINEAR_GRADIENT_BRUSH_PROPERTIES {
                startPoint: Vector2 { x: inner.left, y: inner.top },
                endPoint: Vector2 { x: inner.left, y: inner.bottom },
            };
            if let Ok(sc) =
                rt.CreateGradientStopCollection(&rim_stops, D2D1_GAMMA_2_2, D2D1_EXTEND_MODE_CLAMP)
                && let Ok(grad) = rt.CreateLinearGradientBrush(&rim_props, None, &sc)
            {
                let irr = D2D1_ROUNDED_RECT {
                    rect: inner.to_d2d(),
                    radiusX: (radius - 0.55).max(1.0),
                    radiusY: (radius - 0.55).max(1.0),
                };
                rt.DrawRoundedRectangle(&irr, &grad, 1.0, None);
            }
        }

        let outer_c = if style.is_dark {
            ColorF::rgba(0.0, 0.0, 0.0, if full_surface_mode { 0.42 } else { 0.50 }).to_d2d()
        } else {
            ColorF::rgb_u8(15, 23, 42, if full_surface_mode { 0.13 } else { 0.12 }).to_d2d()
        };
        if let Ok(outer_brush) = rt.CreateSolidColorBrush(&outer_c, None) {
            let (out_r, rad) = if full_surface_mode {
                (rect.inset(0.5, 0.5), (radius - 0.5).max(1.0))
            } else {
                (rect.expand(0.45, 0.45), radius + 0.45)
            };
            let orr = D2D1_ROUNDED_RECT {
                rect: out_r.to_d2d(),
                radiusX: rad,
                radiusY: rad,
            };
            rt.DrawRoundedRectangle(&orr, &outer_brush, 0.95, None);
        }
    }
}

/// 绘制全天候明暗自适应双层微晶白边（1:1 对齐 `CaptureHudRimStyle.h::drawAllWeatherWhiteRim`）。
pub fn draw_all_weather_white_rim(
    rt: &ID2D1RenderTarget,
    rect: RectF,
    radius: f32,
    scale: f32,
    tokens: &CaptureHudRimTokens,
    opacity_multiplier: f32,
) {
    let op = opacity_multiplier.clamp(0.0, 1.0);
    if !rect.is_valid() || op <= 0.005 {
        return;
    }
    let s = scale.max(0.5);
    unsafe {
        let out_off = tokens.outer_offset * s;
        let outer_rect = rect.expand(out_off, out_off);
        let outer_col = tokens.outer_hairline_color.scale_alpha(op).to_d2d();
        if let Ok(brush) = rt.CreateSolidColorBrush(&outer_col, None) {
            let orr = D2D1_ROUNDED_RECT {
                rect: outer_rect.to_d2d(),
                radiusX: radius + out_off,
                radiusY: radius + out_off,
            };
            rt.DrawRoundedRectangle(&orr, &brush, tokens.outer_stroke * s, None);
        }

        let in_off = tokens.inner_inset * s;
        let inner_rect = rect.inset(in_off, in_off);
        if !inner_rect.is_valid() {
            return;
        }
        let inner_r = (radius - in_off).max(0.5);
        let stops = [
            D2D1_GRADIENT_STOP { position: 0.0, color: tokens.inner_top_white.scale_alpha(op).to_d2d() },
            D2D1_GRADIENT_STOP { position: 0.5, color: tokens.inner_mid_white.scale_alpha(op).to_d2d() },
            D2D1_GRADIENT_STOP { position: 1.0, color: tokens.inner_bottom_white.scale_alpha(op).to_d2d() },
        ];
        let props = D2D1_LINEAR_GRADIENT_BRUSH_PROPERTIES {
            startPoint: Vector2 { x: inner_rect.left, y: inner_rect.top },
            endPoint: Vector2 { x: inner_rect.left, y: inner_rect.bottom },
        };
        let irr = D2D1_ROUNDED_RECT {
            rect: inner_rect.to_d2d(),
            radiusX: inner_r,
            radiusY: inner_r,
        };
        if let Ok(sc) =
            rt.CreateGradientStopCollection(&stops, D2D1_GAMMA_2_2, D2D1_EXTEND_MODE_CLAMP)
            && let Ok(grad) = rt.CreateLinearGradientBrush(&props, None, &sc)
        {
            rt.DrawRoundedRectangle(&irr, &grad, tokens.inner_stroke * s, None);
        }
    }
}

/// 绘制多态微晶按键胶囊（Hover / Active / Danger / Confirm）。
pub fn draw_button_pill(
    rt: &ID2D1RenderTarget,
    rect: RectF,
    radius: f32,
    state: &ButtonPillState,
    palette: &ThemePalette,
) {
    let alpha = state.alpha.clamp(0.0, 1.0);
    if !rect.is_valid() || alpha <= 0.01 {
        return;
    }
    let rr = D2D1_ROUNDED_RECT {
        rect: rect.to_d2d(),
        radiusX: radius,
        radiusY: radius,
    };
    unsafe {
        if state.is_confirm {
            let base = palette.accent.with_alpha(alpha);
            let boost = if state.is_hovered { 0.06 } else { 0.0 };
            let top = ColorF::rgba(
                (base.r + (1.0 - base.r) * (0.06 + boost)).clamp(0.0, 1.0),
                (base.g + (1.0 - base.g) * (0.06 + boost)).clamp(0.0, 1.0),
                (base.b + (1.0 - base.b) * (0.06 + boost)).clamp(0.0, 1.0),
                alpha,
            );
            let bot = ColorF::rgba(
                (base.r * (0.94 + boost * 0.45)).clamp(0.0, 1.0),
                (base.g * (0.94 + boost * 0.45)).clamp(0.0, 1.0),
                (base.b * (0.94 + boost * 0.45)).clamp(0.0, 1.0),
                alpha,
            );
            let stops = [
                D2D1_GRADIENT_STOP { position: 0.0, color: top.to_d2d() },
                D2D1_GRADIENT_STOP { position: 1.0, color: bot.to_d2d() },
            ];
            let props = D2D1_LINEAR_GRADIENT_BRUSH_PROPERTIES {
                startPoint: Vector2 { x: rect.left, y: rect.top },
                endPoint: Vector2 { x: rect.left, y: rect.bottom },
            };
            if let Ok(sc) =
                rt.CreateGradientStopCollection(&stops, D2D1_GAMMA_2_2, D2D1_EXTEND_MODE_CLAMP)
                && let Ok(grad) = rt.CreateLinearGradientBrush(&props, None, &sc)
            {
                rt.FillRoundedRectangle(&rr, &grad);
            }
            return;
        }
        if state.is_danger {
            if !state.is_hovered && !state.is_active {
                return;
            }
            let bg_a = if state.is_hovered {
                if palette.is_dark { 0.24 } else { 0.14 }
            } else if palette.is_dark {
                0.14
            } else {
                0.08
            } * alpha;
            let bg_c = ColorF::rgba(0.95, 0.25, 0.36, bg_a).to_d2d();
            if let Ok(b) = rt.CreateSolidColorBrush(&bg_c, None) {
                rt.FillRoundedRectangle(&rr, &b);
                let bd_c = ColorF::rgba(
                    0.95,
                    0.30,
                    0.40,
                    if state.is_hovered { 0.34 } else { 0.20 } * alpha,
                )
                .to_d2d();
                b.SetColor(&bd_c);
                rt.DrawRoundedRectangle(&rr, &b, 0.85, None);
            }
            return;
        }
        if state.is_active {
            // 1:1 复刻 main:FloatingGlassBar.cpp:1416-1449 高定立体微晶胶囊选中态
            // （浅色：底柔影 + 88% 瓷白浮片 + 7.5% 主题微晕 + 融合边框 + 顶部 0.75px 白高光；深色：11% 白透底 + 14% 主题微晕 + 18% 亮边）
            let unit = ((rect.bottom - rect.top) / 32.0).max(0.5);
            let theme = palette.accent;
            if palette.is_dark {
                let bg = ColorF::rgba(1.0, 1.0, 1.0, 0.11 * alpha).to_d2d();
                let tint = ColorF::rgba(theme.r, theme.g, theme.b, 0.14 * alpha).to_d2d();
                let bd = ColorF::rgba(1.0, 1.0, 1.0, 0.18 * alpha).to_d2d();
                if let Ok(b) = rt.CreateSolidColorBrush(&bg, None) {
                    rt.FillRoundedRectangle(&rr, &b);
                    b.SetColor(&tint);
                    rt.FillRoundedRectangle(&rr, &b);
                    b.SetColor(&bd);
                    rt.DrawRoundedRectangle(&rr, &b, 0.85 * unit, None);
                }
            } else {
                let sh = ColorF::rgba(15.0 / 255.0, 23.0 / 255.0, 42.0 / 255.0, 0.055 * alpha).to_d2d();
                let bg = ColorF::rgba(1.0, 1.0, 1.0, 0.88 * alpha).to_d2d();
                let tint = ColorF::rgba(theme.r, theme.g, theme.b, 0.075 * alpha).to_d2d();
                let bd = ColorF::rgba(
                    theme.r * 0.55 + 0.45 * (15.0 / 255.0),
                    theme.g * 0.55 + 0.45 * (23.0 / 255.0),
                    theme.b * 0.55 + 0.45 * (42.0 / 255.0),
                    0.18 * alpha,
                )
                .to_d2d();
                let sheen = ColorF::rgba(1.0, 1.0, 1.0, 0.82 * alpha).to_d2d();
                if let Ok(b) = rt.CreateSolidColorBrush(&sh, None) {
                    let sh_rr = D2D1_ROUNDED_RECT {
                        rect: RectF::new(rect.left, rect.top + 0.7 * unit, rect.right, rect.bottom + 1.0 * unit).to_d2d(),
                        radiusX: radius,
                        radiusY: radius,
                    };
                    rt.FillRoundedRectangle(&sh_rr, &b);
                    b.SetColor(&bg);
                    rt.FillRoundedRectangle(&rr, &b);
                    b.SetColor(&tint);
                    rt.FillRoundedRectangle(&rr, &b);
                    b.SetColor(&bd);
                    rt.DrawRoundedRectangle(&rr, &b, 0.85 * unit, None);
                    if rect.width() > radius * 1.4 {
                        b.SetColor(&sheen);
                        let y_line = rect.top + 0.85 * unit;
                        rt.DrawLine(
                            Vector2 { x: rect.left + radius * 0.65, y: y_line },
                            Vector2 { x: rect.right - radius * 0.65, y: y_line },
                            &b,
                            0.75 * unit,
                            None,
                        );
                    }
                }
            }
            return;
        }
        if state.is_hovered {
            let hc = palette.hover_bg.scale_alpha(alpha).to_d2d();
            if let Ok(b) = rt.CreateSolidColorBrush(&hc, None) {
                rt.FillRoundedRectangle(&rr, &b);
            }
        }
    }
}

/// 绘制录屏停止主行动胶囊（珊瑚绯红垂直渐变 + 顶部内高光环）。
pub fn draw_stop_action_pill(
    rt: &ID2D1RenderTarget,
    rect: RectF,
    radius: f32,
    is_hovered: bool,
    alpha: f32,
) {
    let alpha = alpha.clamp(0.0, 1.0);
    if !rect.is_valid() || alpha <= 0.01 {
        return;
    }
    let rr = D2D1_ROUNDED_RECT {
        rect: rect.to_d2d(),
        radiusX: radius,
        radiusY: radius,
    };
    let top = if is_hovered {
        ColorF::rgb_u8(251, 75, 102, alpha)
    } else {
        ColorF::rgb_u8(244, 63, 94, 0.96 * alpha)
    };
    let bot = if is_hovered {
        ColorF::rgb_u8(216, 24, 66, alpha)
    } else {
        ColorF::rgb_u8(225, 29, 72, 0.96 * alpha)
    };
    unsafe {
        let stops = [
            D2D1_GRADIENT_STOP { position: 0.0, color: top.to_d2d() },
            D2D1_GRADIENT_STOP { position: 1.0, color: bot.to_d2d() },
        ];
        let props = D2D1_LINEAR_GRADIENT_BRUSH_PROPERTIES {
            startPoint: Vector2 { x: rect.left, y: rect.top },
            endPoint: Vector2 { x: rect.left, y: rect.bottom },
        };
        if let Ok(sc) =
            rt.CreateGradientStopCollection(&stops, D2D1_GAMMA_2_2, D2D1_EXTEND_MODE_CLAMP)
            && let Ok(grad) = rt.CreateLinearGradientBrush(&props, None, &sc)
        {
            rt.FillRoundedRectangle(&rr, &grad);
        }
        let sheen = ColorF::rgba(1.0, 1.0, 1.0, 0.28 * alpha).to_d2d();
        if let Ok(b) = rt.CreateSolidColorBrush(&sheen, None) {
            let inner = rect.inset(0.6, 0.6);
            if inner.is_valid() {
                let irr = D2D1_ROUNDED_RECT {
                    rect: inner.to_d2d(),
                    radiusX: (radius - 0.6).max(1.0),
                    radiusY: (radius - 0.6).max(1.0),
                };
                rt.DrawRoundedRectangle(&irr, &b, 0.9, None);
            }
        }
    }
}

/// 绘制纵向渐隐发丝级微晶分隔线。
pub fn draw_separator(
    rt: &ID2D1RenderTarget,
    x: f32,
    top: f32,
    bottom: f32,
    alpha: f32,
    is_dark: bool,
) {
    let alpha = alpha.clamp(0.0, 1.0);
    if bottom <= top || alpha <= 0.01 {
        return;
    }
    let base = if is_dark {
        ColorF::rgba(1.0, 1.0, 1.0, 0.165 * alpha)
    } else {
        ColorF::rgb_u8(15, 23, 42, 0.165 * alpha)
    };
    let edge = base.with_alpha(0.01 * alpha);
    let stops = [
        D2D1_GRADIENT_STOP { position: 0.0, color: edge.to_d2d() },
        D2D1_GRADIENT_STOP { position: 0.5, color: base.to_d2d() },
        D2D1_GRADIENT_STOP { position: 1.0, color: edge.to_d2d() },
    ];
    let props = D2D1_LINEAR_GRADIENT_BRUSH_PROPERTIES {
        startPoint: Vector2 { x, y: top },
        endPoint: Vector2 { x, y: bottom },
    };
    unsafe {
        if let Ok(sc) =
            rt.CreateGradientStopCollection(&stops, D2D1_GAMMA_2_2, D2D1_EXTEND_MODE_CLAMP)
            && let Ok(grad) = rt.CreateLinearGradientBrush(&props, None, &sc)
        {
            rt.DrawLine(Vector2 { x, y: top }, Vector2 { x, y: bottom }, &grad, 1.0, None);
        }
    }
}

/// 便捷构造 Direct2D 椭圆结构。
#[inline]
pub const fn d2d_ellipse(center: PointF, rx: f32, ry: f32) -> D2D1_ELLIPSE {
    D2D1_ELLIPSE {
        point: Vector2 {
            x: center.x,
            y: center.y,
        },
        radiusX: rx,
        radiusY: ry,
    }
}

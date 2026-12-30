//! 截图微晶玻璃背板缓存与高定矢量控件原语 (`popover_widgets.rs`)。
//!
//! 1:1 对齐原版 `e3fb5d09` (`CaptureRendererPopovers.cpp` / `CaptureStylePopover.cpp` / `FloatingGlassBar.cpp`)：
//! - 实时冻屏高斯模糊透光背板缓存 (`acquire_capture_frosted_backdrop` / `clear_capture_frosted_backdrop`)，
//!   为截图主/副工具栏与全部 9 类子菜单注入真实背景折射 + 7 层柔和环境阴影 + 1px 顶棱高光；
//! - Apple Segmented Control 内凹分段轨道、圆润滑动胶囊 Switch、主题色数值胶囊徽章、发光纯白滑块圆钮；
//! - 线型 / 8 种箭头 / 美化外壳双色渐变圆球 / 美化样式微缩图 / 放大镜引出 / 序号圆章 / 宽高比线框图实时 D2D 矢量预览。

use std::cell::RefCell;
use std::collections::HashSet;
use std::sync::OnceLock;

use t3k_capture_grab::AspectRatioPreset;
use t3k_capture_markup::{
    ArrowStyle, BeautyBackgroundType, BeautyShellStyle, LineCapStyle, LineStyle,
    MagnifierCalloutStyle, MarkupColor, resolve_beauty_palette_rgb,
};
use t3k_graphics::{
    BACKDROP_MAX_LONG_EDGE, BACKDROP_VIBRANCY_BOOST, BackdropPreset, ColorF, FloatingOverlayStyle,
    GlassBackdropContext, GlassPanelStyle, ImageBuf, PixelFormat, PointF, RectF, RectI, SizeF,
    SurfaceMaterial, ThemePalette, VectorIconGeometryCache, VectorIconId, build_frosted_backdrop,
    d2d_ellipse, draw_glass_panel, remap_pixel_to_luminosity_corridor, upload_backdrop_bitmap,
};
#[allow(unused_imports)]
pub use t3k_graphics::{
    CAPTURE_FIRST_RUN_GUIDE_TIP_ID, CaptureFirstRunGuideState, FIRST_RUN_GUIDE_BUTTON_COUNT,
    FirstRunGuideActiveColors, FirstRunGuideClickOutcome, FirstRunGuideGateInput,
    FirstRunGuideHit, FirstRunGuideLabels, FirstRunGuideTextWidths, apply_first_run_guide_click,
    compute_first_run_guide_layout, hit_test_first_run_guide,
    resolve_first_run_guide_active_button_colors, resolve_first_run_guide_labels,
    should_show_capture_first_run_guide,
};
use windows::Win32::Graphics::Direct2D::Common::{
    D2D_SIZE_F, D2D_SIZE_U, D2D1_ALPHA_MODE_IGNORE, D2D1_ALPHA_MODE_PREMULTIPLIED,
    D2D1_BORDER_MODE_HARD, D2D1_COMPOSITE_MODE_SOURCE_OVER, D2D1_GRADIENT_STOP,
    D2D1_PIXEL_FORMAT,
};
use windows::Win32::Graphics::Direct2D::{
    CLSID_D2D1GaussianBlur, D2D1_ANTIALIAS_MODE_PER_PRIMITIVE,
    D2D1_BITMAP_INTERPOLATION_MODE_LINEAR, D2D1_BITMAP_INTERPOLATION_MODE_NEAREST_NEIGHBOR,
    D2D1_BITMAP_PROPERTIES, D2D1_CAP_STYLE_ROUND, D2D1_COMPATIBLE_RENDER_TARGET_OPTIONS_NONE,
    D2D1_DASH_STYLE_CUSTOM, D2D1_DASH_STYLE_DASH, D2D1_DASH_STYLE_DASH_DOT, D2D1_DASH_STYLE_DOT,
    D2D1_GAMMA_2_2, D2D1_GAUSSIANBLUR_OPTIMIZATION_SPEED, D2D1_GAUSSIANBLUR_PROP_BORDER_MODE,
    D2D1_GAUSSIANBLUR_PROP_OPTIMIZATION, D2D1_GAUSSIANBLUR_PROP_STANDARD_DEVIATION,
    D2D1_INTERPOLATION_MODE_LINEAR, D2D1_LAYER_OPTIONS_NONE, D2D1_LAYER_PARAMETERS,
    D2D1_LINEAR_GRADIENT_BRUSH_PROPERTIES, D2D1_LINE_JOIN_ROUND, D2D1_PROPERTY_TYPE_ENUM,
    D2D1_PROPERTY_TYPE_FLOAT, D2D1_STROKE_STYLE_PROPERTIES, ID2D1Bitmap, ID2D1DeviceContext,
    ID2D1Effect, ID2D1Geometry, ID2D1Image, ID2D1Layer, ID2D1RenderTarget,
    ID2D1RoundedRectangleGeometry, ID2D1StrokeStyle,
};
use windows::Win32::Graphics::Direct2D::Common::{D2D1_FIGURE_BEGIN_FILLED, D2D1_FIGURE_END_CLOSED};
use windows::Win32::Graphics::DirectWrite::{IDWriteFactory, IDWriteFontCollection};
use windows::Win32::Graphics::Dxgi::Common::DXGI_FORMAT_B8G8R8A8_UNORM;
use windows::core::{Interface, w};
use windows_numerics::Vector2;

use crate::capture::live_window::popover_types::DROPDOWN_FONT_FAMILIES;
use crate::native_win::{
    TextDrawOptions, color_to_d2d, draw_themed_text_with_options_d2d, rect_f_to_d2d,
    with_overlay_gfx,
};
use crate::render::d2d::{SharedGraphics, TextAlign, TextParaAlign, TextWeight, rect_f, rounded_rect};

struct CachedCaptureBackdrop {
    frozen_key: u64,
    is_dark: bool,
    blurred_img: Option<ImageBuf>,
    rt_ptr: usize,
    bitmap: Option<ID2D1Bitmap>,
}

struct CachedFrozenCanvasBitmap {
    frozen_key: u64,
    rt_ptr: usize,
    bitmap: ID2D1Bitmap,
}

struct CachedDimmedCanvasBitmap {
    frozen_key: u64,
    rt_ptr: usize,
    dim_alpha_bucket: u16,
    bitmap: ID2D1Bitmap,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct RoundedHoleGeoKey {
    factory_raw: usize,
    left_q: i32,
    top_q: i32,
    right_q: i32,
    bottom_q: i32,
    radius_q: i32,
}

thread_local! {
    static CAPTURE_FROSTED_BACKDROP: RefCell<Option<CachedCaptureBackdrop>> = const { RefCell::new(None) };
    static CAPTURE_FROZEN_BITMAP: RefCell<Option<CachedFrozenCanvasBitmap>> = const { RefCell::new(None) };
    static CAPTURE_DIMMED_BITMAP: RefCell<Option<CachedDimmedCanvasBitmap>> = const { RefCell::new(None) };
    static CACHED_ROUNDED_HOLE_GEO: RefCell<Option<(RoundedHoleGeoKey, ID2D1RoundedRectangleGeometry)>> = const { RefCell::new(None) };
    static CACHED_ROUNDED_HOLE_LAYER: RefCell<Option<(usize, ID2D1Layer)>> = const { RefCell::new(None) };
    static ACCENT_ICON_CACHE: RefCell<VectorIconGeometryCache> = RefCell::new(VectorIconGeometryCache::new());
}

/// 渲染支持双色装饰的矢量图标（真实接线 `VectorIconGeometryCache::render_icon_with_accent`）。
#[allow(clippy::too_many_arguments)]
pub fn render_vector_icon_with_accent_d2d(
    gfx: &SharedGraphics,
    rt: &ID2D1RenderTarget,
    icon: VectorIconId,
    target_rect: RectF,
    primary_color: ColorF,
    accent_color: ColorF,
    stroke_override: Option<f32>,
) {
    let Ok(primary_solid) = (unsafe { rt.CreateSolidColorBrush(&color_to_d2d(primary_color), None) }) else {
        return;
    };
    let Ok(accent_solid) = (unsafe { rt.CreateSolidColorBrush(&color_to_d2d(accent_color), None) }) else {
        return;
    };
    let Ok(primary_brush): Result<windows::Win32::Graphics::Direct2D::ID2D1Brush, _> = primary_solid.cast() else {
        return;
    };
    let Ok(accent_brush): Result<windows::Win32::Graphics::Direct2D::ID2D1Brush, _> = accent_solid.cast() else {
        return;
    };
    ACCENT_ICON_CACHE.with(|cell| {
        let _ = cell.borrow_mut().render_icon_with_accent(
            rt,
            &gfx.d2d_factory,
            icon,
            target_rect,
            &primary_brush,
            &accent_brush,
            stroke_override,
        );
    });
}

/// 1:1 真实矢量绘制全部 10 种箭头/线段起终点端点样式 (`LineCapStyle`)。
/// `is_start == true` 时端点朝左（轴线向右延伸）；`is_start == false` 时端点朝右（轴线向左延伸）。
pub fn draw_line_cap_preview_d2d(
    gfx: &SharedGraphics,
    rt: &ID2D1RenderTarget,
    rect: RectF,
    cap: LineCapStyle,
    is_start: bool,
    scale: f32,
    color: ColorF,
) {
    let Ok(br) = (unsafe { rt.CreateSolidColorBrush(&color_to_d2d(color), None) }) else {
        return;
    };
    let stroke = gfx.get_or_create_round_stroke_style();
    let cy = (rect.top + rect.bottom) * 0.5;
    let pad = 4.0 * scale;
    let left_x = rect.left + pad;
    let right_x = rect.right - pad;
    if right_x <= left_x + 4.0 * scale {
        return;
    }
    let tip_x = if is_start { left_x + 2.0 * scale } else { right_x - 2.0 * scale };
    let dir: f32 = if is_start { 1.0 } else { -1.0 }; // 指向轴线内侧的方向
    let sw = (1.65 * scale).max(1.2);
    let head_len = 6.2 * scale;
    let half_w = 3.8 * scale;

    let draw_poly = |pts: &[Vector2], fill: bool, stroke_w: f32| {
        if let Ok(geo) = unsafe { gfx.d2d_factory.CreatePathGeometry() }
            && let Ok(sink) = unsafe { geo.Open() }
        {
            unsafe {
                sink.BeginFigure(
                    pts[0],
                    if fill {
                        D2D1_FIGURE_BEGIN_FILLED
                    } else {
                        windows::Win32::Graphics::Direct2D::Common::D2D1_FIGURE_BEGIN_HOLLOW
                    },
                );
                for &pt in &pts[1..] {
                    sink.AddLine(pt);
                }
                sink.EndFigure(if fill || stroke_w > 0.0 && pts.len() >= 3 && cap != LineCapStyle::OpenArrow {
                    D2D1_FIGURE_END_CLOSED
                } else {
                    windows::Win32::Graphics::Direct2D::Common::D2D1_FIGURE_END_OPEN
                });
                if sink.Close().is_ok() {
                    if fill {
                        rt.FillGeometry(&geo, &br, None);
                    }
                    if stroke_w > 0.0 {
                        rt.DrawGeometry(&geo, &br, stroke_w, stroke.as_ref());
                    }
                }
            }
        }
    };

    // 轴线（按端点类型精裁起点防穿帮）
    let shaft_start = match cap {
        LineCapStyle::None => tip_x,
        LineCapStyle::OpenArrow => tip_x + dir * 1.2 * scale,
        LineCapStyle::SolidTriangle | LineCapStyle::HollowTriangle => tip_x + dir * head_len,
        LineCapStyle::StealthArrow => tip_x + dir * (head_len * 0.68),
        LineCapStyle::SolidCircle | LineCapStyle::HollowCircle => tip_x + dir * (6.4 * scale),
        LineCapStyle::SolidDiamond | LineCapStyle::HollowDiamond => tip_x + dir * (7.2 * scale),
        LineCapStyle::BarStop => tip_x + dir * 1.0 * scale,
    };
    let shaft_end = if is_start { right_x } else { left_x };
    unsafe {
        rt.DrawLine(
            Vector2 { x: shaft_start, y: cy },
            Vector2 { x: shaft_end, y: cy },
            &br,
            sw,
            stroke.as_ref(),
        );
    }

    match cap {
        LineCapStyle::None => {}
        LineCapStyle::OpenArrow => {
            draw_poly(
                &[
                    Vector2 { x: tip_x + dir * head_len, y: cy - half_w },
                    Vector2 { x: tip_x, y: cy },
                    Vector2 { x: tip_x + dir * head_len, y: cy + half_w },
                ],
                false,
                sw,
            );
        }
        LineCapStyle::SolidTriangle => {
            draw_poly(
                &[
                    Vector2 { x: tip_x, y: cy },
                    Vector2 { x: tip_x + dir * head_len, y: cy - half_w },
                    Vector2 { x: tip_x + dir * head_len, y: cy + half_w },
                ],
                true,
                0.0,
            );
        }
        LineCapStyle::HollowTriangle => {
            draw_poly(
                &[
                    Vector2 { x: tip_x, y: cy },
                    Vector2 { x: tip_x + dir * head_len, y: cy - half_w },
                    Vector2 { x: tip_x + dir * head_len, y: cy + half_w },
                ],
                false,
                sw * 0.92,
            );
        }
        LineCapStyle::StealthArrow => {
            draw_poly(
                &[
                    Vector2 { x: tip_x, y: cy },
                    Vector2 { x: tip_x + dir * (head_len * 1.12), y: cy - half_w },
                    Vector2 { x: tip_x + dir * (head_len * 0.64), y: cy },
                    Vector2 { x: tip_x + dir * (head_len * 1.12), y: cy + half_w },
                ],
                true,
                0.0,
            );
        }
        LineCapStyle::SolidCircle => {
            let r = 3.2 * scale;
            let cx = tip_x + dir * r;
            unsafe {
                rt.FillEllipse(&d2d_ellipse(PointF::new(cx, cy), r, r), &br);
            }
        }
        LineCapStyle::HollowCircle => {
            let r = 3.2 * scale;
            let cx = tip_x + dir * r;
            unsafe {
                rt.DrawEllipse(&d2d_ellipse(PointF::new(cx, cy), r, r), &br, sw * 0.92, None);
            }
        }
        LineCapStyle::SolidDiamond => {
            let d = 3.6 * scale;
            let cx = tip_x + dir * d;
            draw_poly(
                &[
                    Vector2 { x: cx - d, y: cy },
                    Vector2 { x: cx, y: cy - d },
                    Vector2 { x: cx + d, y: cy },
                    Vector2 { x: cx, y: cy + d },
                ],
                true,
                0.0,
            );
        }
        LineCapStyle::HollowDiamond => {
            let d = 3.6 * scale;
            let cx = tip_x + dir * d;
            draw_poly(
                &[
                    Vector2 { x: cx - d, y: cy },
                    Vector2 { x: cx, y: cy - d },
                    Vector2 { x: cx + d, y: cy },
                    Vector2 { x: cx, y: cy + d },
                ],
                false,
                sw * 0.92,
            );
        }
        LineCapStyle::BarStop => {
            let bh = 4.6 * scale;
            unsafe {
                rt.DrawLine(
                    Vector2 { x: tip_x, y: cy - bh },
                    Vector2 { x: tip_x, y: cy + bh },
                    &br,
                    sw * 1.15,
                    stroke.as_ref(),
                );
            }
        }
    }
}

/// 属性色卡底部指示条（支持常规真色、关闭态微缩棋盘格+醒目红斜杠、Auto 模式黑白双拼条）。
pub fn draw_color_swatch_bar_d2d(
    rt: &ID2D1RenderTarget,
    bar_rc: RectF,
    swatch: MarkupColor,
    disabled: bool,
    auto_dual_band: bool,
    scale: f32,
    palette: &ThemePalette,
) {
    let rad = 1.6 * scale;
    if disabled {
        // 关闭态：微缩透明棋盘格底纹 + 边框 + 清晰红斜杠
        let light_c = if palette.is_dark {
            ColorF::rgba(1.0, 1.0, 1.0, 0.24)
        } else {
            ColorF::rgba(0.85, 0.88, 0.92, 0.95)
        };
        let dark_c = if palette.is_dark {
            ColorF::rgba(1.0, 1.0, 1.0, 0.08)
        } else {
            ColorF::rgba(0.65, 0.70, 0.78, 0.75)
        };
        if let (Ok(lb), Ok(db)) = unsafe {
            (
                rt.CreateSolidColorBrush(&color_to_d2d(light_c), None),
                rt.CreateSolidColorBrush(&color_to_d2d(dark_c), None),
            )
        } {
            let cell = (bar_rc.height() * 0.55).max(1.8 * scale);
            let cols = ((bar_rc.width() / cell).ceil() as i32).clamp(2, 14);
            for c in 0..cols {
                let x0 = bar_rc.left + (c as f32) * cell;
                let x1 = (x0 + cell).min(bar_rc.right);
                let br = if c % 2 == 0 { &lb } else { &db };
                unsafe {
                    rt.FillRectangle(&rect_f(x0, bar_rc.top, x1, bar_rc.bottom), br);
                }
            }
        }
        if let Ok(slash_br) =
            unsafe { rt.CreateSolidColorBrush(&color_to_d2d(ColorF::from_hex(0xEF4444, 0.96)), None) }
        {
            unsafe {
                rt.DrawLine(
                    Vector2 { x: bar_rc.left + 0.8 * scale, y: bar_rc.bottom + 0.5 * scale },
                    Vector2 { x: bar_rc.right - 0.8 * scale, y: bar_rc.top - 0.5 * scale },
                    &slash_br,
                    1.4 * scale,
                    None,
                );
            }
        }
        return;
    }

    if auto_dual_band {
        // Auto 描边双拼条：左黑右白，直观表达自适应反差描边
        let mid = (bar_rc.left + bar_rc.right) * 0.5;
        if let (Ok(b_br), Ok(w_br)) = unsafe {
            (
                rt.CreateSolidColorBrush(&color_to_d2d(ColorF::from_hex(0x0F172A, 0.96)), None),
                rt.CreateSolidColorBrush(&color_to_d2d(ColorF::from_hex(0xFFFFFF, 0.98)), None),
            )
        } {
            unsafe {
                rt.FillRectangle(&rect_f(bar_rc.left, bar_rc.top, mid, bar_rc.bottom), &b_br);
                rt.FillRectangle(&rect_f(mid, bar_rc.top, bar_rc.right, bar_rc.bottom), &w_br);
            }
        }
        if let Ok(rim) =
            unsafe { rt.CreateSolidColorBrush(&color_to_d2d(ColorF::rgba(0.45, 0.52, 0.62, 0.58)), None) }
        {
            unsafe {
                rt.DrawRoundedRectangle(&rounded_rect(rect_f_to_d2d(bar_rc), rad), &rim, 0.75 * scale, None);
            }
        }
        return;
    }

    if let Ok(br) = unsafe { rt.CreateSolidColorBrush(&color_to_d2d(swatch.to_color_f()), None) } {
        unsafe {
            rt.FillRoundedRectangle(&rounded_rect(rect_f_to_d2d(bar_rc), rad), &br);
        }
        let luma = 0.299 * (swatch.r as f32 / 255.0)
            + 0.587 * (swatch.g as f32 / 255.0)
            + 0.114 * (swatch.b as f32 / 255.0);
        if luma > 0.85
            && let Ok(rim) = unsafe {
                rt.CreateSolidColorBrush(&color_to_d2d(ColorF::rgba(0.45, 0.52, 0.62, 0.55)), None)
            }
        {
            unsafe {
                rt.DrawRoundedRectangle(&rounded_rect(rect_f_to_d2d(bar_rc), rad), &rim, 0.75 * scale, None);
            }
        }
    }
}

fn compute_frozen_cache_key(img: &ImageBuf) -> u64 {
    let bytes = img.as_bytes();
    let ptr = bytes.as_ptr() as usize as u64;
    let len = bytes.len() as u64;
    let mid = bytes.get(bytes.len() / 2).copied().unwrap_or(0) as u64;
    let head = bytes.first().copied().unwrap_or(0) as u64;
    let dims = ((img.width() as u64) << 32) | (img.height() as u64);
    ptr.wrapping_mul(0x9E37_79B9_7F4A_7C15)
        ^ dims
        ^ len.wrapping_shl(7)
        ^ (head << 16)
        ^ mid
}

/// 优先直连活跃 DXGI GPU 零拷贝冻屏位图（0 字节上传），否则按 `D2D1_ALPHA_MODE_IGNORE` 零转换上传 CPU 底图。
fn ensure_cached_frozen_bitmap_opt(
    rt: &ID2D1RenderTarget,
    img_opt: Option<&ImageBuf>,
) -> Option<(u64, ID2D1Bitmap)> {
    if let Some((tok, gpu_bmp)) =
        crate::capture::live_window::gpu_freeze::acquire_active_gpu_d2d_bitmap(rt)
    {
        return Some((tok ^ 0xA5A5_5A5A_0000_0000, gpu_bmp));
    }
    let img = img_opt?;
    if img.width() == 0 || img.height() == 0 {
        return None;
    }
    let key = compute_frozen_cache_key(img);
    let rt_ptr = rt.as_raw() as usize;
    CAPTURE_FROZEN_BITMAP.with(|cell| {
        let mut slot = cell.borrow_mut();
        if let Some(cached) = slot.as_ref()
            && cached.frozen_key == key
            && cached.rt_ptr == rt_ptr
        {
            return Some((key, cached.bitmap.clone()));
        }
        // 不透明冻屏严格走 D2D1_ALPHA_MODE_IGNORE（1:1 对齐 9eec225:CaptureRenderer.cpp），
        // 彻底消灭 3.5K/4K 30MB Bgra8Straight -> Bgra8Premul 内存拷贝与 746 万次乘法循环！
        let props = D2D1_BITMAP_PROPERTIES {
            pixelFormat: D2D1_PIXEL_FORMAT {
                format: DXGI_FORMAT_B8G8R8A8_UNORM,
                alphaMode: D2D1_ALPHA_MODE_IGNORE,
            },
            dpiX: 96.0,
            dpiY: 96.0,
        };
        let created = unsafe {
            rt.CreateBitmap(
                D2D_SIZE_U {
                    width: img.width(),
                    height: img.height(),
                },
                Some(img.as_bytes().as_ptr().cast()),
                img.stride() as u32,
                &props,
            )
            .ok()
        }?;
        *slot = Some(CachedFrozenCanvasBitmap {
            frozen_key: key,
            rt_ptr,
            bitmap: created.clone(),
        });
        Some((key, created))
    })
}

fn ensure_cached_frozen_bitmap(rt: &ID2D1RenderTarget, img: &ImageBuf) -> Option<ID2D1Bitmap> {
    ensure_cached_frozen_bitmap_opt(rt, Some(img)).map(|(_, b)| b)
}

/// GPU 离屏预烘焙暗化冻屏位图 (`CAPTURE_DIMMED_BITMAP`)：
/// 同一冻屏会话仅烘焙 1 次，彻底消除每帧 3.5K 全屏 Alpha 暗幕混合与圆角布尔几何裁剪！
fn ensure_cached_dimmed_bitmap(
    rt: &ID2D1RenderTarget,
    key: u64,
    bright_bmp: &ID2D1Bitmap,
    dim_alpha: f32,
) -> Option<ID2D1Bitmap> {
    let rt_ptr = rt.as_raw() as usize;
    let alpha_bucket = (dim_alpha.clamp(0.0, 1.0) * 1000.0).round() as u16;
    CAPTURE_DIMMED_BITMAP.with(|cell| {
        let mut slot = cell.borrow_mut();
        if let Some(cached) = slot.as_ref()
            && cached.frozen_key == key
            && cached.rt_ptr == rt_ptr
            && cached.dim_alpha_bucket == alpha_bucket
        {
            return Some(cached.bitmap.clone());
        }
        let sz_u = unsafe { bright_bmp.GetPixelSize() };
        let w = sz_u.width.max(1);
        let h = sz_u.height.max(1);
        let pf = D2D1_PIXEL_FORMAT {
            format: DXGI_FORMAT_B8G8R8A8_UNORM,
            alphaMode: D2D1_ALPHA_MODE_PREMULTIPLIED,
        };
        let sz_f = D2D_SIZE_F {
            width: w as f32,
            height: h as f32,
        };
        let compat = unsafe {
            rt.CreateCompatibleRenderTarget(
                Some(&sz_f),
                Some(&sz_u),
                Some(&pf),
                D2D1_COMPATIBLE_RENDER_TARGET_OPTIONS_NONE,
            )
            .ok()?
        };
        let crt: ID2D1RenderTarget = compat.cast().ok()?;
        let dim_br = unsafe {
            crt.CreateSolidColorBrush(
                &color_to_d2d(ColorF::rgba(0.0, 0.0, 0.0, dim_alpha.clamp(0.0, 1.0))),
                None,
            )
            .ok()?
        };
        let full_rc = rect_f(0.0, 0.0, w as f32, h as f32);
        unsafe {
            crt.BeginDraw();
            crt.DrawBitmap(
                bright_bmp,
                Some(&full_rc),
                1.0,
                D2D1_BITMAP_INTERPOLATION_MODE_NEAREST_NEIGHBOR,
                None,
            );
            crt.FillRectangle(&full_rc, &dim_br);
            if crt.EndDraw(None, None).is_err() {
                return None;
            }
        }
        let dimmed = unsafe { compat.GetBitmap().ok()? };
        *slot = Some(CachedDimmedCanvasBitmap {
            frozen_key: key,
            rt_ptr,
            dim_alpha_bucket: alpha_bucket,
            bitmap: dimmed.clone(),
        });
        Some(dimmed)
    })
}

fn get_or_create_rounded_hole_geometry(
    gfx: &SharedGraphics,
    hole: RectF,
    rad: f32,
) -> Option<ID2D1RoundedRectangleGeometry> {
    let key = RoundedHoleGeoKey {
        factory_raw: gfx.d2d_factory.as_raw() as usize,
        left_q: (hole.left * 4.0).round() as i32,
        top_q: (hole.top * 4.0).round() as i32,
        right_q: (hole.right * 4.0).round() as i32,
        bottom_q: (hole.bottom * 4.0).round() as i32,
        radius_q: (rad * 4.0).round() as i32,
    };
    CACHED_ROUNDED_HOLE_GEO.with(|cell| {
        let mut slot = cell.borrow_mut();
        if let Some((k, geo)) = slot.as_ref()
            && *k == key
        {
            return Some(geo.clone());
        }
        let created = unsafe {
            gfx.d2d_factory
                .CreateRoundedRectangleGeometry(&rounded_rect(rect_f_to_d2d(hole), rad))
                .ok()?
        };
        *slot = Some((key, created.clone()));
        Some(created)
    })
}

fn get_or_create_rounded_hole_layer(rt: &ID2D1RenderTarget) -> Option<ID2D1Layer> {
    let rt_ptr = rt.as_raw() as usize;
    CACHED_ROUNDED_HOLE_LAYER.with(|cell| {
        let mut slot = cell.borrow_mut();
        if let Some((ptr, layer)) = slot.as_ref()
            && *ptr == rt_ptr
        {
            return Some(layer.clone());
        }
        let created = unsafe { rt.CreateLayer(None).ok()? };
        *slot = Some((rt_ptr, created.clone()));
        Some(created)
    })
}

#[inline]
fn draw_bitmap_subrect_clipped(
    rt: &ID2D1RenderTarget,
    bmp: &ID2D1Bitmap,
    region: RectF,
    clip: Option<RectF>,
    interp: windows::Win32::Graphics::Direct2D::D2D1_BITMAP_INTERPOLATION_MODE,
) {
    let eff = if let Some(c) = clip {
        let l = region.left.max(c.left);
        let t = region.top.max(c.top);
        let r = region.right.min(c.right);
        let b = region.bottom.min(c.bottom);
        if r <= l || b <= t {
            return;
        }
        RectF::new(l, t, r, b)
    } else if region.is_valid() {
        region
    } else {
        return;
    };
    let d2d = rect_f_to_d2d(eff);
    unsafe {
        rt.DrawBitmap(bmp, Some(&d2d), 1.0, interp, Some(&d2d));
    }
}

/// 复用已上传或活跃 GPU 零拷贝 `CAPTURE_FROZEN_BITMAP` 直接绘制任意子区域（0 CPU 拷贝）。
pub fn draw_cached_frozen_subrect_opt_d2d(
    rt: &ID2D1RenderTarget,
    img_opt: Option<&ImageBuf>,
    src: RectF,
    dst: RectF,
    nearest: bool,
) {
    if !src.is_valid() || !dst.is_valid() {
        return;
    }
    if let Some((_, bmp)) = ensure_cached_frozen_bitmap_opt(rt, img_opt) {
        let src_d2d = rect_f_to_d2d(src);
        let dst_d2d = rect_f_to_d2d(dst);
        let mode = if nearest {
            D2D1_BITMAP_INTERPOLATION_MODE_NEAREST_NEIGHBOR
        } else {
            D2D1_BITMAP_INTERPOLATION_MODE_LINEAR
        };
        unsafe {
            rt.DrawBitmap(&bmp, Some(&dst_d2d), 1.0, mode, Some(&src_d2d));
        }
    }
}

/// 复用已上传的 GPU `CAPTURE_FROZEN_BITMAP` 直接绘制任意子区域（供美壳预览与亮区贴图 0 CPU 拷贝复用）。
pub fn draw_cached_frozen_subrect_d2d(
    rt: &ID2D1RenderTarget,
    img: &ImageBuf,
    src: RectF,
    dst: RectF,
    nearest: bool,
) {
    draw_cached_frozen_subrect_opt_d2d(rt, Some(img), src, dst, nearest);
}

/// 同一截图会话内将整屏冻屏底图仅上传 GPU 显存 1 次 (`ID2D1Bitmap`)，后续 1000Hz 交互帧
/// 全走 0 CPU 拷贝、0 像素预乘、0 显存重传硬件直绘 (`< 0.15ms`)，彻底根治截图卡顿。
pub fn draw_cached_frozen_canvas_opt_d2d(
    rt: &ID2D1RenderTarget,
    img_opt: Option<&ImageBuf>,
    dst: RectF,
) {
    if dst.width() <= 0.0 || dst.height() <= 0.0 {
        return;
    }
    if let Some((_, bmp)) = ensure_cached_frozen_bitmap_opt(rt, img_opt) {
        let sz = unsafe { bmp.GetPixelSize() };
        let dst_d2d = rect_f_to_d2d(dst);
        let mode = if (dst.width() - sz.width as f32).abs() < 0.5
            && (dst.height() - sz.height as f32).abs() < 0.5
        {
            D2D1_BITMAP_INTERPOLATION_MODE_NEAREST_NEIGHBOR
        } else {
            D2D1_BITMAP_INTERPOLATION_MODE_LINEAR
        };
        unsafe {
            rt.DrawBitmap(&bmp, Some(&dst_d2d), 1.0, mode, None);
        }
    }
}

pub fn draw_cached_frozen_canvas_d2d(
    rt: &ID2D1RenderTarget,
    img: &ImageBuf,
    dst: RectF,
) {
    draw_cached_frozen_canvas_opt_d2d(rt, Some(img), dst);
}

/// GPU 预烘焙暗化背景 + 精确亮图选区开孔绘制（支持纯 GPU 零拷贝 `frozen == None` 与常规 `ImageBuf` 双轨）。
#[allow(clippy::too_many_arguments)]
pub fn draw_cached_dimmed_backdrop_with_hole_opt_d2d(
    gfx: &SharedGraphics,
    rt: &ID2D1RenderTarget,
    img_opt: Option<&ImageBuf>,
    full_w: f32,
    full_h: f32,
    hole_rect: Option<RectF>,
    hole_rad: f32,
    dim_alpha: f32,
    clip_local: Option<RectF>,
) -> bool {
    let Some((key, bright_bmp)) = ensure_cached_frozen_bitmap_opt(rt, img_opt) else {
        return false;
    };
    let Some(dimmed_bmp) = ensure_cached_dimmed_bitmap(rt, key, &bright_bmp, dim_alpha) else {
        return false;
    };
    let interp = D2D1_BITMAP_INTERPOLATION_MODE_NEAREST_NEIGHBOR;
    let full_rc = RectF::new(0.0, 0.0, full_w, full_h);

    let Some(hole) = hole_rect else {
        draw_bitmap_subrect_clipped(rt, &dimmed_bmp, full_rc, clip_local, interp);
        return true;
    };

    let lx = hole.left.clamp(0.0, full_w);
    let ty = hole.top.clamp(0.0, full_h);
    let rx = hole.right.clamp(lx, full_w);
    let by = hole.bottom.clamp(ty, full_h);
    let clamped_hole = RectF::new(lx, ty, rx, by);

    if hole_rad <= 0.5 || !clamped_hole.is_valid() {
        // 矩形选区：4 条带贴预烘焙暗图 + 选区内贴亮图，全程 NEAREST_NEIGHBOR 1x 写带宽 0 Alpha 混合！
        if ty > 0.0 {
            draw_bitmap_subrect_clipped(rt, &dimmed_bmp, RectF::new(0.0, 0.0, full_w, ty), clip_local, interp);
        }
        if by < full_h {
            draw_bitmap_subrect_clipped(rt, &dimmed_bmp, RectF::new(0.0, by, full_w, full_h), clip_local, interp);
        }
        if lx > 0.0 && by > ty {
            draw_bitmap_subrect_clipped(rt, &dimmed_bmp, RectF::new(0.0, ty, lx, by), clip_local, interp);
        }
        if rx < full_w && by > ty {
            draw_bitmap_subrect_clipped(rt, &dimmed_bmp, RectF::new(rx, ty, full_w, by), clip_local, interp);
        }
        if clamped_hole.is_valid() {
            draw_bitmap_subrect_clipped(rt, &bright_bmp, clamped_hole, clip_local, interp);
        }
        return true;
    }

    // 圆角选区：先贴暗化背景，再复用缓存的圆角几何 + ID2D1Layer 精确贴亮图，0 每帧布尔 CombineWithGeometry！
    draw_bitmap_subrect_clipped(rt, &dimmed_bmp, full_rc, clip_local, interp);
    if let Some(rr_geo) = get_or_create_rounded_hole_geometry(gfx, clamped_hole, hole_rad)
        && let Ok(mask_geo) = rr_geo.cast::<ID2D1Geometry>()
        && let Some(layer) = get_or_create_rounded_hole_layer(rt)
    {
        let mut params = D2D1_LAYER_PARAMETERS {
            contentBounds: rect_f_to_d2d(clamped_hole),
            geometricMask: std::mem::ManuallyDrop::new(Some(mask_geo)),
            maskAntialiasMode: D2D1_ANTIALIAS_MODE_PER_PRIMITIVE,
            maskTransform: windows_numerics::Matrix3x2::identity(),
            opacity: 1.0,
            opacityBrush: std::mem::ManuallyDrop::new(None),
            layerOptions: D2D1_LAYER_OPTIONS_NONE,
        };
        unsafe {
            rt.PushLayer(&params, &layer);
        }
        draw_bitmap_subrect_clipped(rt, &bright_bmp, clamped_hole, clip_local, interp);
        unsafe {
            rt.PopLayer();
            std::mem::ManuallyDrop::drop(&mut params.geometricMask);
            std::mem::ManuallyDrop::drop(&mut params.opacityBrush);
        }
        return true;
    }
    draw_bitmap_subrect_clipped(rt, &bright_bmp, clamped_hole, clip_local, interp);
    true
}

/// 兼容旧签名入口：接受 `&ImageBuf` 直接委托至 `draw_cached_dimmed_backdrop_with_hole_opt_d2d`。
#[allow(clippy::too_many_arguments)]
pub fn draw_cached_dimmed_backdrop_with_hole_d2d(
    gfx: &SharedGraphics,
    rt: &ID2D1RenderTarget,
    img: &ImageBuf,
    full_w: f32,
    full_h: f32,
    hole_rect: Option<RectF>,
    hole_rad: f32,
    dim_alpha: f32,
    clip_local: Option<RectF>,
) -> bool {
    draw_cached_dimmed_backdrop_with_hole_opt_d2d(
        gfx,
        rt,
        Some(img),
        full_w,
        full_h,
        hole_rect,
        hole_rad,
        dim_alpha,
        clip_local,
    )
}

const CAPTURE_BACKDROP_MAX_LONG_EDGE_FAST_HW: u32 = 512;
const CAPTURE_BACKDROP_MAX_LONG_EDGE_FAST_SW: u32 = 384;
const CAPTURE_BACKDROP_MAX_LONG_EDGE_HD_SW: u32 = 640;
const CAPTURE_BACKDROP_BOX_RADIUS: usize = 2;

/// 极速构建截图覆层微晶毛玻璃透光背板（单趟 2x2 整数下采样 + 3-Pass 拟高斯滑动模糊 + Luminosity 走廊）。
///
/// 保持 `512x320` / `384x240` 与 Debug `< 200ms` 快速契约（兼容 `input_handler` 性能门禁），
/// 同时由 2-Pass 升级为 3-Pass 滑动盒式收敛至平滑高斯核，显著消除块状残影。
pub fn build_capture_frosted_backdrop_fast(
    img: &ImageBuf,
    is_dark: bool,
    fast_software: bool,
) -> Option<ImageBuf> {
    let sw = img.width();
    let sh = img.height();
    if sw < 2 || sh < 2 {
        return None;
    }
    let max_edge = if fast_software {
        CAPTURE_BACKDROP_MAX_LONG_EDGE_FAST_SW
    } else {
        CAPTURE_BACKDROP_MAX_LONG_EDGE_FAST_HW
    };
    let long_edge = sw.max(sh);
    let (dw, dh) = if long_edge > max_edge {
        let ratio = (max_edge as f32) / (long_edge as f32);
        (
            ((sw as f32 * ratio).round() as u32).max(2),
            ((sh as f32 * ratio).round() as u32).max(2),
        )
    } else {
        (sw, sh)
    };

    let bpp = img.format().bytes_per_pixel();
    if bpp < 3 {
        return None;
    }
    let is_premul = img.format() == PixelFormat::Bgra8Premul;
    let has_alpha = img.format().has_alpha();
    let mut down = ImageBuf::new_zeroed(dw, dh, PixelFormat::Bgra8Straight)?;

    let sw_usize = sw as usize;
    let sh_usize = sh as usize;
    let dw_usize = dw as usize;
    let dh_usize = dh as usize;
    let sample_px = |x: usize, y: usize| -> [u32; 3] {
        let row = img.row(y as u32);
        let off = x * bpp;
        let b = row[off] as u32;
        let g = row[off + 1] as u32;
        let r = row[off + 2] as u32;
        if is_premul && has_alpha {
            let a = row[off + 3] as u32;
            if a == 255 {
                [b, g, r]
            } else {
                let half = a / 2;
                [
                    (b * 255 + half).checked_div(a).unwrap_or(0).min(255),
                    (g * 255 + half).checked_div(a).unwrap_or(0).min(255),
                    (r * 255 + half).checked_div(a).unwrap_or(0).min(255),
                ]
            }
        } else {
            [b, g, r]
        }
    };

    for dy in 0..dh_usize {
        let sy0 = ((dy * sh_usize) / dh_usize).min(sh_usize - 1);
        let sy1 = (((dy + 1) * sh_usize).saturating_sub(1) / dh_usize).min(sh_usize - 1);
        let sy_a = sy0 + (sy1 - sy0) / 4;
        let sy_b = sy0 + ((sy1 - sy0) * 3) / 4;
        let drow = down.row_mut(dy as u32);
        for dx in 0..dw_usize {
            let sx0 = ((dx * sw_usize) / dw_usize).min(sw_usize - 1);
            let sx1 = (((dx + 1) * sw_usize).saturating_sub(1) / dw_usize).min(sw_usize - 1);
            let sx_a = sx0 + (sx1 - sx0) / 4;
            let sx_b = sx0 + ((sx1 - sx0) * 3) / 4;
            let p00 = sample_px(sx_a, sy_a);
            let p10 = sample_px(sx_b, sy_a);
            let p01 = sample_px(sx_a, sy_b);
            let p11 = sample_px(sx_b, sy_b);
            let out = &mut drow[dx * 4..dx * 4 + 4];
            out[0] = ((p00[0] + p10[0] + p01[0] + p11[0] + 2) >> 2) as u8;
            out[1] = ((p00[1] + p10[1] + p01[1] + p11[1] + 2) >> 2) as u8;
            out[2] = ((p00[2] + p10[2] + p01[2] + p11[2] + 2) >> 2) as u8;
            out[3] = 255;
        }
    }

    // 3-Pass O(1) 滑动窗口盒式模糊收敛至高斯核（中心极限定理，零浮点卷积开销）
    let radius = CAPTURE_BACKDROP_BOX_RADIUS;
    let span = (radius * 2 + 1) as u32;
    let half_span = span / 2;
    let mut temp = vec![0u8; dw_usize * dh_usize * 4];
    for _pass in 0..3 {
        for y in 0..dh_usize {
            let srow = down.row(y as u32);
            let trow = &mut temp[y * dw_usize * 4..(y + 1) * dw_usize * 4];
            let (mut sb, mut sg, mut sr) = (0u32, 0u32, 0u32);
            for d in -(radius as isize)..=(radius as isize) {
                let ix = d.clamp(0, (dw_usize - 1) as isize) as usize * 4;
                sb += srow[ix] as u32;
                sg += srow[ix + 1] as u32;
                sr += srow[ix + 2] as u32;
            }
            for x in 0..dw_usize {
                let dst = x * 4;
                trow[dst] = ((sb + half_span) / span) as u8;
                trow[dst + 1] = ((sg + half_span) / span) as u8;
                trow[dst + 2] = ((sr + half_span) / span) as u8;
                trow[dst + 3] = 255;
                let out_x =
                    (x as isize - radius as isize).clamp(0, (dw_usize - 1) as isize) as usize * 4;
                let in_x = (x as isize + radius as isize + 1)
                    .clamp(0, (dw_usize - 1) as isize) as usize
                    * 4;
                sb = sb + srow[in_x] as u32 - srow[out_x] as u32;
                sg = sg + srow[in_x + 1] as u32 - srow[out_x + 1] as u32;
                sr = sr + srow[in_x + 2] as u32 - srow[out_x + 2] as u32;
            }
        }
        let row_bytes = dw_usize * 4;
        for x in 0..dw_usize {
            let x_off = x * 4;
            let (mut sb, mut sg, mut sr) = (0u32, 0u32, 0u32);
            for d in -(radius as isize)..=(radius as isize) {
                let iy = d.clamp(0, (dh_usize - 1) as isize) as usize;
                let idx = iy * row_bytes + x_off;
                sb += temp[idx] as u32;
                sg += temp[idx + 1] as u32;
                sr += temp[idx + 2] as u32;
            }
            for y in 0..dh_usize {
                let drow = down.row_mut(y as u32);
                drow[x_off] = ((sb + half_span) / span) as u8;
                drow[x_off + 1] = ((sg + half_span) / span) as u8;
                drow[x_off + 2] = ((sr + half_span) / span) as u8;
                drow[x_off + 3] = 255;
                let out_y =
                    (y as isize - radius as isize).clamp(0, (dh_usize - 1) as isize) as usize;
                let in_y = (y as isize + radius as isize + 1)
                    .clamp(0, (dh_usize - 1) as isize) as usize;
                let out_idx = out_y * row_bytes + x_off;
                let in_idx = in_y * row_bytes + x_off;
                sb = sb + temp[in_idx] as u32 - temp[out_idx] as u32;
                sg = sg + temp[in_idx + 1] as u32 - temp[out_idx + 1] as u32;
                sr = sr + temp[in_idx + 2] as u32 - temp[out_idx + 2] as u32;
            }
        }
    }

    let vib = BACKDROP_VIBRANCY_BOOST;
    for y in 0..dh {
        for px in down.row_mut(y).as_chunks_mut::<4>().0 {
            let b = px[0] as f32;
            let g = px[1] as f32;
            let r = px[2] as f32;
            let luma = 0.2126 * r + 0.7152 * g + 0.0722 * b;
            let boosted = [
                (luma + (b - luma) * vib).round().clamp(0.0, 255.0) as u8,
                (luma + (g - luma) * vib).round().clamp(0.0, 255.0) as u8,
                (luma + (r - luma) * vib).round().clamp(0.0, 255.0) as u8,
                255,
            ];
            *px = remap_pixel_to_luminosity_corridor(boosted, is_dark);
        }
    }
    Some(down)
}

/// 高定 1280px 高斯金字塔背板构建（[3.13] 1:1 对齐 `main` 光学配方，供硬件加速路径缓存复用）。
pub fn build_capture_frosted_backdrop_hd(
    img: &ImageBuf,
    is_dark: bool,
    fast_software: bool,
) -> Option<ImageBuf> {
    if img.width() < 2 || img.height() < 2 {
        return None;
    }
    let max_edge = if fast_software {
        CAPTURE_BACKDROP_MAX_LONG_EDGE_HD_SW
    } else {
        BACKDROP_MAX_LONG_EDGE
    };
    build_frosted_backdrop(img, is_dark, BackdropPreset::LightFrosted, max_edge)
}

/// GPU 硬件高斯模糊微晶背板构建（Direct2D `CLSID_D2D1GaussianBlur`，~1.5ms，0 CPU 像素拷贝）。
fn build_capture_frosted_backdrop_gpu_d2d(
    rt: &ID2D1RenderTarget,
    bright_bmp: &ID2D1Bitmap,
    is_dark: bool,
) -> Option<ID2D1Bitmap> {
    let src_sz = unsafe { bright_bmp.GetPixelSize() };
    if src_sz.width < 2 || src_sz.height < 2 {
        return None;
    }
    let long_edge = src_sz.width.max(src_sz.height);
    let max_edge = CAPTURE_BACKDROP_MAX_LONG_EDGE_FAST_HW;
    let ratio = if long_edge > max_edge {
        (max_edge as f32) / (long_edge as f32)
    } else {
        1.0
    };
    let dw = ((src_sz.width as f32 * ratio).round() as u32).max(2);
    let dh = ((src_sz.height as f32 * ratio).round() as u32).max(2);
    let pf = D2D1_PIXEL_FORMAT {
        format: DXGI_FORMAT_B8G8R8A8_UNORM,
        alphaMode: D2D1_ALPHA_MODE_PREMULTIPLIED,
    };
    let sz_f = D2D_SIZE_F {
        width: dw as f32,
        height: dh as f32,
    };
    let sz_u = D2D_SIZE_U {
        width: dw,
        height: dh,
    };

    // Pass 1：GPU 双线性降采样到 512px 离屏位图（~0.2ms）
    let down_rt = unsafe {
        rt.CreateCompatibleRenderTarget(
            Some(&sz_f),
            Some(&sz_u),
            Some(&pf),
            D2D1_COMPATIBLE_RENDER_TARGET_OPTIONS_NONE,
        )
        .ok()?
    };
    let down_rc = rect_f(0.0, 0.0, dw as f32, dh as f32);
    unsafe {
        down_rt.BeginDraw();
        down_rt.DrawBitmap(
            bright_bmp,
            Some(&down_rc),
            1.0,
            D2D1_BITMAP_INTERPOLATION_MODE_LINEAR,
            None,
        );
        if down_rt.EndDraw(None, None).is_err() {
            return None;
        }
    }
    let down_bmp = unsafe { down_rt.GetBitmap().ok()? };

    // Pass 2：GPU CLSID_D2D1GaussianBlur 着色器柔焦 + 亮度走廊微晶托底（~1.0ms）
    let out_rt = unsafe {
        rt.CreateCompatibleRenderTarget(
            Some(&sz_f),
            Some(&sz_u),
            Some(&pf),
            D2D1_COMPATIBLE_RENDER_TARGET_OPTIONS_NONE,
        )
        .ok()?
    };
    let out_dc: ID2D1DeviceContext = out_rt.cast().ok()?;
    let blur_fx: ID2D1Effect = unsafe { out_dc.CreateEffect(&CLSID_D2D1GaussianBlur).ok()? };
    let down_img: ID2D1Image = down_bmp.cast().ok()?;
    let sigma = (22.0f32 * ratio).clamp(3.2, 8.5);
    let border_hard = D2D1_BORDER_MODE_HARD.0 as u32;
    let opt_speed = D2D1_GAUSSIANBLUR_OPTIMIZATION_SPEED.0 as u32;
    unsafe {
        blur_fx.SetInput(0, &down_img, true);
        let _ = blur_fx.SetValue(
            D2D1_GAUSSIANBLUR_PROP_STANDARD_DEVIATION.0 as u32,
            D2D1_PROPERTY_TYPE_FLOAT,
            &sigma.to_ne_bytes(),
        );
        let _ = blur_fx.SetValue(
            D2D1_GAUSSIANBLUR_PROP_BORDER_MODE.0 as u32,
            D2D1_PROPERTY_TYPE_ENUM,
            &border_hard.to_ne_bytes(),
        );
        let _ = blur_fx.SetValue(
            D2D1_GAUSSIANBLUR_PROP_OPTIMIZATION.0 as u32,
            D2D1_PROPERTY_TYPE_ENUM,
            &opt_speed.to_ne_bytes(),
        );
    }
    let out_img: ID2D1Image = unsafe { blur_fx.GetOutput().ok()? };
    // 叠加亮度走廊光学托底，与 CPU Luminosity 走廊视觉一致（深色深邃不泛白、浅色通透不脏灰）
    let corridor_tint = if is_dark {
        ColorF::rgba(18.0 / 255.0, 22.0 / 255.0, 30.0 / 255.0, 0.52)
    } else {
        ColorF::rgba(250.0 / 255.0, 252.0 / 255.0, 255.0 / 255.0, 0.56)
    };
    let tint_br = unsafe { out_dc.CreateSolidColorBrush(&color_to_d2d(corridor_tint), None).ok()? };
    unsafe {
        out_dc.BeginDraw();
        out_dc.DrawImage(
            &out_img,
            None,
            None,
            D2D1_INTERPOLATION_MODE_LINEAR,
            D2D1_COMPOSITE_MODE_SOURCE_OVER,
        );
        out_dc.FillRectangle(&down_rc, &tint_br);
        if out_dc.EndDraw(None, None).is_err() {
            return None;
        }
    }
    unsafe { out_rt.GetBitmap().ok() }
}

/// 为当前冻屏画面按需构建并缓存实时高斯模糊微晶背板（优先 GPU 硬件 `CLSID_D2D1GaussianBlur` ~1.5ms，失败走 512px 3-Pass 快速回退）。
pub fn acquire_capture_frosted_backdrop(
    rt: &ID2D1RenderTarget,
    frozen: Option<&ImageBuf>,
    bounds: RectI,
    is_dark: bool,
    fast_software: bool,
) -> Option<GlassBackdropContext> {
    let rt_ptr = rt.as_raw() as usize;
    let canvas_size = SizeF::new(
        bounds.width().max(1) as f32,
        bounds.height().max(1) as f32,
    );

    let gpu_bright = if !fast_software {
        ensure_cached_frozen_bitmap_opt(rt, frozen)
    } else {
        None
    };

    let key = if let Some((k, _)) = &gpu_bright {
        *k
    } else {
        let img = frozen?;
        if img.width() < 2 || img.height() < 2 {
            return None;
        }
        compute_frozen_cache_key(img)
    };

    CAPTURE_FROSTED_BACKDROP.with(|cell| {
        let mut slot = cell.borrow_mut();
        if let Some(entry) = slot.as_ref()
            && entry.frozen_key == key
            && entry.is_dark == is_dark
            && entry.rt_ptr == rt_ptr
            && let Some(ref bmp) = entry.bitmap
        {
            return Some(GlassBackdropContext {
                blurred_bitmap: bmp.clone(),
                canvas_origin: PointF::new(0.0, 0.0),
                canvas_size,
            });
        }

        // 1. 硬件加速快路径：Direct2D GPU 高斯模糊（~1.5ms，0 CPU 像素搬运，支持纯 GPU 零拷贝首帧！）
        if let Some((_, ref bright_bmp)) = gpu_bright
            && let Some(gpu_blurred) = build_capture_frosted_backdrop_gpu_d2d(rt, bright_bmp, is_dark)
        {
            *slot = Some(CachedCaptureBackdrop {
                frozen_key: key,
                is_dark,
                blurred_img: None,
                rt_ptr,
                bitmap: Some(gpu_blurred.clone()),
            });
            return Some(GlassBackdropContext {
                blurred_bitmap: gpu_blurred,
                canvas_origin: PointF::new(0.0, 0.0),
                canvas_size,
            });
        }

        // 2. 兼容降级路径：512px/384px 3-Pass 滑动窗口拟高斯（~3ms，杜绝 1280px 标量 80ms 阻塞）
        let img = frozen?;
        if img.width() < 2 || img.height() < 2 {
            return None;
        }
        let need_rebuild_img = slot.as_ref().is_none_or(|c| {
            c.frozen_key != key || c.is_dark != is_dark || c.blurred_img.is_none()
        });
        if need_rebuild_img {
            let blurred = build_capture_frosted_backdrop_fast(img, is_dark, fast_software)?;
            *slot = Some(CachedCaptureBackdrop {
                frozen_key: key,
                is_dark,
                blurred_img: Some(blurred),
                rt_ptr: 0,
                bitmap: None,
            });
        }

        let entry = slot.as_mut()?;
        if entry.rt_ptr != rt_ptr || entry.bitmap.is_none() {
            let bimg = entry.blurred_img.as_ref()?;
            entry.bitmap = upload_backdrop_bitmap(rt, bimg).ok();
            entry.rt_ptr = rt_ptr;
        }
        entry.bitmap.as_ref().map(|bmp| GlassBackdropContext {
            blurred_bitmap: bmp.clone(),
            canvas_origin: PointF::new(0.0, 0.0),
            canvas_size,
        })
    })
}

/// 隐藏或关闭截图浮层时立即释放微晶模糊背板、预烘焙暗化位图、圆角缓存、GPU 零拷贝冻屏纹理与整屏冻屏 GPU `ID2D1Bitmap`，确保冷态 0 显存残留。
pub fn clear_capture_frosted_backdrop() {
    crate::capture::live_window::gpu_freeze::clear_active_gpu_frozen();
    CAPTURE_FROSTED_BACKDROP.with(|cell| {
        *cell.borrow_mut() = None;
    });
    CAPTURE_FROZEN_BITMAP.with(|cell| {
        *cell.borrow_mut() = None;
    });
    CAPTURE_DIMMED_BITMAP.with(|cell| {
        *cell.borrow_mut() = None;
    });
    CACHED_ROUNDED_HOLE_GEO.with(|cell| {
        *cell.borrow_mut() = None;
    });
    CACHED_ROUNDED_HOLE_LAYER.with(|cell| {
        *cell.borrow_mut() = None;
    });
    ACCENT_ICON_CACHE.with(|cell| {
        cell.borrow_mut().clear();
    });
    crate::capture::markup_d2d::clear_roi_bitmap_cache();
}

/// 绘制像素对齐的水平微晶分隔线（完整兼容浅/深主题与 WCAG AAA 高对比度）。
pub fn draw_popover_divider_themed_d2d(
    rt: &ID2D1RenderTarget,
    left: f32,
    right: f32,
    y: f32,
    scale: f32,
    palette: &ThemePalette,
) {
    let col = if palette.is_high_contrast {
        palette.divider
    } else if palette.is_dark {
        ColorF::rgba(1.0, 1.0, 1.0, 0.11)
    } else {
        ColorF::rgba(15.0 / 255.0, 23.0 / 255.0, 42.0 / 255.0, 0.09)
    };
    if let Ok(br) = unsafe { rt.CreateSolidColorBrush(&color_to_d2d(col), None) } {
        let ly = y.floor() + 0.5;
        let width = if palette.is_high_contrast {
            (1.25 * scale).max(1.25)
        } else {
            (1.0 * scale).max(1.0)
        };
        unsafe {
            rt.DrawLine(
                Vector2 { x: left, y: ly },
                Vector2 { x: right, y: ly },
                &br,
                width,
                None,
            );
        }
    }
}

/// 绘制像素对齐的水平微晶分隔线（兼容旧签名，高对比度自动透传全局 `ThemePalette`）。
pub fn draw_popover_divider_d2d(
    rt: &ID2D1RenderTarget,
    left: f32,
    right: f32,
    y: f32,
    scale: f32,
    is_dark: bool,
) {
    let mut pal = crate::theme_sync::OverlayThemeHub::global().current_palette();
    if !pal.is_high_contrast {
        pal.is_dark = is_dark;
    }
    draw_popover_divider_themed_d2d(rt, left, right, y, scale, &pal);
}

/// 绘制 Apple Segmented Control 高定内凹微晶分段轨道底槽（兼容高对比度 WCAG AAA）。
pub fn draw_segmented_track_themed_d2d(
    rt: &ID2D1RenderTarget,
    rect: RectF,
    radius: f32,
    scale: f32,
    palette: &ThemePalette,
) {
    if !rect.is_valid() {
        return;
    }
    let (bg_col, rim_col, rim_w) = if palette.is_high_contrast {
        (palette.panel_bg, palette.panel_border, (1.35 * scale).max(1.35))
    } else if palette.is_dark {
        (
            ColorF::rgba(0.0, 0.0, 0.0, 0.30),
            ColorF::rgba(1.0, 1.0, 1.0, 0.14),
            0.9 * scale,
        )
    } else {
        (
            ColorF::rgba(15.0 / 255.0, 23.0 / 255.0, 42.0 / 255.0, 0.088),
            ColorF::rgba(15.0 / 255.0, 23.0 / 255.0, 42.0 / 255.0, 0.14),
            0.9 * scale,
        )
    };
    let rr = rounded_rect(rect_f_to_d2d(rect), radius);
    if let Ok(bg) = unsafe { rt.CreateSolidColorBrush(&color_to_d2d(bg_col), None) } {
        unsafe {
            rt.FillRoundedRectangle(&rr, &bg);
        }
    }
    if let Ok(rim) = unsafe { rt.CreateSolidColorBrush(&color_to_d2d(rim_col), None) } {
        unsafe {
            rt.DrawRoundedRectangle(&rr, &rim, rim_w, None);
        }
    }
}

/// 绘制 Apple Segmented Control 高定内凹微晶分段轨道底槽（兼容旧签名）。
pub fn draw_segmented_track_d2d(
    rt: &ID2D1RenderTarget,
    rect: RectF,
    radius: f32,
    scale: f32,
    is_dark: bool,
) {
    let mut pal = crate::theme_sync::OverlayThemeHub::global().current_palette();
    if !pal.is_high_contrast {
        pal.is_dark = is_dark;
    }
    draw_segmented_track_themed_d2d(rt, rect, radius, scale, &pal);
}

/// 绘制 Apple Segmented Control 选中态悬浮卡（完整兼容高对比度 WCAG AAA 实底强边）。
pub fn draw_segmented_active_card_themed_d2d(
    rt: &ID2D1RenderTarget,
    rect: RectF,
    radius: f32,
    scale: f32,
    palette: &ThemePalette,
) {
    if !rect.is_valid() {
        return;
    }
    let rr = rounded_rect(rect_f_to_d2d(rect), radius);
    if palette.is_high_contrast {
        if let Ok(bg) = unsafe { rt.CreateSolidColorBrush(&color_to_d2d(palette.accent_soft_bg), None) } {
            unsafe {
                rt.FillRoundedRectangle(&rr, &bg);
            }
        }
        if let Ok(rim) = unsafe { rt.CreateSolidColorBrush(&color_to_d2d(palette.accent_border), None) } {
            unsafe {
                rt.DrawRoundedRectangle(&rr, &rim, (1.8 * scale).max(1.8), None);
            }
        }
        return;
    }
    let shadow_col = if palette.is_dark {
        ColorF::rgba(0.0, 0.0, 0.0, 0.36)
    } else {
        ColorF::rgba(15.0 / 255.0, 23.0 / 255.0, 42.0 / 255.0, 0.12)
    };
    let card_col = if palette.is_dark {
        ColorF::rgb_u8(48, 56, 74, 0.98)
    } else {
        ColorF::rgba(1.0, 1.0, 1.0, 0.98)
    };
    let tint_col = palette.accent.with_alpha(if palette.is_dark { 0.22 } else { 0.13 });
    let rim_col = palette.accent.with_alpha(if palette.is_dark { 0.76 } else { 0.62 });
    let sh_rc = RectF::new(
        rect.left,
        rect.top + 0.9 * scale,
        rect.right,
        rect.bottom + 1.1 * scale,
    );
    if let Ok(sh) = unsafe { rt.CreateSolidColorBrush(&color_to_d2d(shadow_col), None) } {
        unsafe {
            rt.FillRoundedRectangle(&rounded_rect(rect_f_to_d2d(sh_rc), radius), &sh);
        }
    }
    if let Ok(bg) = unsafe { rt.CreateSolidColorBrush(&color_to_d2d(card_col), None) } {
        unsafe {
            rt.FillRoundedRectangle(&rr, &bg);
            bg.SetColor(&color_to_d2d(tint_col));
            rt.FillRoundedRectangle(&rr, &bg);
        }
    }
    if let Ok(rim) = unsafe { rt.CreateSolidColorBrush(&color_to_d2d(rim_col), None) } {
        unsafe {
            rt.DrawRoundedRectangle(&rr, &rim, (1.25 * scale).max(1.15), None);
        }
    }
}

/// 绘制 Apple Segmented Control 选中态悬浮白卡（兼容旧签名）。
pub fn draw_segmented_active_card_d2d(
    rt: &ID2D1RenderTarget,
    rect: RectF,
    radius: f32,
    scale: f32,
    is_dark: bool,
) {
    let mut pal = crate::theme_sync::OverlayThemeHub::global().current_palette();
    if !pal.is_high_contrast {
        pal.is_dark = is_dark;
    }
    draw_segmented_active_card_themed_d2d(rt, rect, radius, scale, &pal);
}

/// 绘制精致圆润胶囊 Switch 开关（替代生硬「开/关」文字方块）。
pub fn draw_capsule_switch_d2d(
    rt: &ID2D1RenderTarget,
    rect: RectF,
    on: bool,
    hovered: bool,
    scale: f32,
    palette: &ThemePalette,
) {
    let w = (32.0 * scale).min(rect.width());
    let h = (18.0 * scale).min(rect.height());
    let sx = rect.right - w;
    let sy = (rect.top + rect.bottom - h) * 0.5;
    let pill = RectF::from_xywh(sx, sy, w, h);
    let r = h * 0.5;

    let track_col = if on {
        if palette.is_high_contrast {
            palette.toggle_on_bg
        } else if hovered {
            palette.accent.shift_luminance(0.04, 1.0)
        } else {
            palette.accent
        }
    } else if palette.is_high_contrast {
        palette.toggle_off_bg
    } else if palette.is_dark {
        ColorF::rgba(1.0, 1.0, 1.0, if hovered { 0.24 } else { 0.16 })
    } else {
        ColorF::rgba(100.0 / 255.0, 116.0 / 255.0, 139.0 / 255.0, if hovered { 0.36 } else { 0.26 })
    };
    let pill_rr = rounded_rect(rect_f_to_d2d(pill), r);
    if let Ok(br) = unsafe { rt.CreateSolidColorBrush(&color_to_d2d(track_col), None) } {
        unsafe {
            rt.FillRoundedRectangle(&pill_rr, &br);
        }
    }
    if palette.is_high_contrast
        && let Ok(rim) = unsafe { rt.CreateSolidColorBrush(&color_to_d2d(palette.panel_border), None) }
    {
        unsafe {
            rt.DrawRoundedRectangle(&pill_rr, &rim, (1.25 * scale).max(1.25), None);
        }
    }

    let pad = 2.2 * scale;
    let knob_r = (h * 0.5 - pad).max(3.0);
    let knob_x = if on { pill.right - pad - knob_r } else { pill.left + pad + knob_r };
    let knob_y = (pill.top + pill.bottom) * 0.5;

    if !palette.is_high_contrast
        && let Ok(sh) = unsafe {
            rt.CreateSolidColorBrush(&color_to_d2d(ColorF::rgba(0.0, 0.0, 0.0, 0.22)), None)
        }
    {
        unsafe {
            rt.FillEllipse(
                &d2d_ellipse(PointF::new(knob_x, knob_y + 0.8 * scale), knob_r, knob_r),
                &sh,
            );
        }
    }
    // 高对比度下使用 `on_accent`（深色高对比度黄底配纯黑圆球，对比度 >15:1 严守 WCAG AAA）
    let knob_col = if palette.is_high_contrast {
        if on { palette.on_accent } else { palette.primary_text }
    } else {
        ColorF::WHITE
    };
    if let Ok(kb) = unsafe { rt.CreateSolidColorBrush(&color_to_d2d(knob_col), None) } {
        unsafe {
            rt.FillEllipse(&d2d_ellipse(PointF::new(knob_x, knob_y), knob_r, knob_r), &kb);
        }
    }
}

/// 绘制主题色圆角数值徽章（如 `3 px` / `80%` / `自动`）。
pub fn draw_value_badge_d2d(
    gfx: &SharedGraphics,
    rt: &ID2D1RenderTarget,
    rect: RectF,
    text: &str,
    scale: f32,
    palette: &ThemePalette,
) {
    if let Ok(bg) = unsafe { rt.CreateSolidColorBrush(&color_to_d2d(palette.accent_soft_bg), None) } {
        unsafe {
            rt.FillRoundedRectangle(&rounded_rect(rect_f_to_d2d(rect), 4.5 * scale), &bg);
        }
    }
    draw_themed_text_with_options_d2d(
        gfx,
        rt,
        text,
        rect,
        palette.accent_text,
        (11.8 * scale).max(11.8),
        TextWeight::SemiBold,
        TextAlign::Center,
        TextParaAlign::Center,
        &TextDrawOptions {
            respect_text_scale: false,
            wrap: false,
            ellipsis: true,
            ..Default::default()
        },
    );
}

/// 绘制高定矢量勾选对勾（圆头抗锯齿，严格对齐 `CaptureRendererPopovers.cpp`）。
pub fn draw_checkmark_d2d(
    gfx: &SharedGraphics,
    rt: &ID2D1RenderTarget,
    cx: f32,
    cy: f32,
    scale: f32,
    color: ColorF,
) {
    let Ok(br) = (unsafe { rt.CreateSolidColorBrush(&color_to_d2d(color), None) }) else {
        return;
    };
    let stroke = gfx.get_or_create_round_stroke_style();
    let p1 = Vector2 { x: cx - 4.2 * scale, y: cy + 0.2 * scale };
    let p2 = Vector2 { x: cx - 1.2 * scale, y: cy + 3.2 * scale };
    let p3 = Vector2 { x: cx + 4.8 * scale, y: cy - 3.0 * scale };
    let sw = 1.85 * scale;
    unsafe {
        rt.DrawLine(p1, p2, &br, sw, stroke.as_ref());
        rt.DrawLine(p2, p3, &br, sw, stroke.as_ref());
    }
}

/// 绘制工具栏带子菜单按钮右下角精致微型下拉箭头 (`chevron`)。
pub fn draw_dropdown_chevron_d2d(
    gfx: &SharedGraphics,
    rt: &ID2D1RenderTarget,
    cx: f32,
    cy: f32,
    scale: f32,
    color: ColorF,
) {
    let Ok(br) = (unsafe { rt.CreateSolidColorBrush(&color_to_d2d(color), None) }) else {
        return;
    };
    let stroke = gfx.get_or_create_round_stroke_style();
    let w = 2.4 * scale;
    let h = 1.45 * scale;
    let p1 = Vector2 { x: cx - w, y: cy - h * 0.5 };
    let p2 = Vector2 { x: cx, y: cy + h * 0.5 };
    let p3 = Vector2 { x: cx + w, y: cy - h * 0.5 };
    unsafe {
        rt.DrawLine(p1, p2, &br, 1.25 * scale, stroke.as_ref());
        rt.DrawLine(p2, p3, &br, 1.25 * scale, stroke.as_ref());
    }
}

/// 绘制高定发光白钮滑块（轨道 + 主题色已填进度 + 柔和微光晕 + 纯白圆钮 + 主题色精边）。
pub fn draw_polished_slider_d2d(
    rt: &ID2D1RenderTarget,
    track_hit_rc: RectF,
    norm: f32,
    hovered: bool,
    scale: f32,
    palette: &ThemePalette,
) {
    let cy = (track_hit_rc.top + track_hit_rc.bottom) * 0.5;
    let bar_h = 5.0 * scale;
    let bar_rc = rect_f(
        track_hit_rc.left,
        cy - bar_h * 0.5,
        track_hit_rc.right,
        cy + bar_h * 0.5,
    );
    let n = norm.clamp(0.0, 1.0);
    let knob_x = track_hit_rc.left + track_hit_rc.width() * n;
    let track_bg = if palette.is_high_contrast {
        palette.toggle_off_bg
    } else if palette.is_dark {
        ColorF::rgba(1.0, 1.0, 1.0, 0.14)
    } else {
        ColorF::rgb_u8(203, 213, 225, 0.96)
    };
    let bar_rr = rounded_rect(bar_rc, bar_h * 0.5);
    if let Ok(bg) = unsafe { rt.CreateSolidColorBrush(&color_to_d2d(track_bg), None) } {
        unsafe {
            rt.FillRoundedRectangle(&bar_rr, &bg);
        }
    }
    if palette.is_high_contrast
        && let Ok(rim) = unsafe { rt.CreateSolidColorBrush(&color_to_d2d(palette.panel_border), None) }
    {
        unsafe {
            rt.DrawRoundedRectangle(&bar_rr, &rim, (1.0 * scale).max(1.0), None);
        }
    }
    if knob_x > track_hit_rc.left
        && let Ok(fg) = unsafe { rt.CreateSolidColorBrush(&color_to_d2d(palette.accent), None) }
    {
        unsafe {
            rt.FillRoundedRectangle(
                &rounded_rect(rect_f(track_hit_rc.left, bar_rc.top, knob_x, bar_rc.bottom), bar_h * 0.5),
                &fg,
            );
        }
    }
    let knob_r = (if hovered { 6.6 } else { 5.8 }) * scale;
    if !palette.is_high_contrast
        && let Ok(glow) = unsafe { rt.CreateSolidColorBrush(&color_to_d2d(palette.accent_soft_bg), None) }
    {
        unsafe {
            rt.FillEllipse(
                &d2d_ellipse(PointF::new(knob_x, cy), knob_r + 2.6 * scale, knob_r + 2.6 * scale),
                &glow,
            );
        }
    }
    // 高对比度下使用 `on_accent`（深色高对比度黄轨配深黑拇指球 + 强外边）杜绝白压黄对比度崩坏
    let knob_fill = if palette.is_high_contrast {
        palette.on_accent
    } else {
        ColorF::WHITE
    };
    let knob_rim = if palette.is_high_contrast {
        palette.accent_border
    } else {
        palette.accent
    };
    if let Ok(kb) = unsafe { rt.CreateSolidColorBrush(&color_to_d2d(knob_fill), None) } {
        unsafe {
            rt.FillEllipse(&d2d_ellipse(PointF::new(knob_x, cy), knob_r, knob_r), &kb);
        }
    }
    if let Ok(rim) = unsafe { rt.CreateSolidColorBrush(&color_to_d2d(knob_rim), None) } {
        unsafe {
            rt.DrawEllipse(
                &d2d_ellipse(PointF::new(knob_x, cy), knob_r, knob_r),
                &rim,
                if palette.is_high_contrast { 2.0 * scale } else { 1.6 * scale },
                None,
            );
        }
    }
}

/// 美化外壳 8 款主题渐变双色预览色板（单一事实源 SSOT：直取 `t3k_capture_markup::resolve_beauty_palette_rgb`）。
pub fn beauty_bg_swatch_colors(bg: BeautyBackgroundType) -> (ColorF, ColorF) {
    let spec = resolve_beauty_palette_rgb(bg);
    (
        ColorF::rgb_u8(spec.c1[0], spec.c1[1], spec.c1[2], 1.0),
        ColorF::rgb_u8(spec.c3[0], spec.c3[1], spec.c3[2], 1.0),
    )
}

/// 绘制 12px 真实三色对角渐变圆球 Swatch（严格与 `BeautyShell` 导出色板 1:1 零偏差）。
pub fn draw_beauty_bg_swatch_d2d(
    rt: &ID2D1RenderTarget,
    cx: f32,
    cy: f32,
    radius: f32,
    bg: BeautyBackgroundType,
    is_dark: bool,
) {
    let spec = resolve_beauty_palette_rgb(bg);
    let c1 = ColorF::rgb_u8(spec.c1[0], spec.c1[1], spec.c1[2], 1.0);
    let c2 = ColorF::rgb_u8(spec.c2[0], spec.c2[1], spec.c2[2], 1.0);
    let c3 = ColorF::rgb_u8(spec.c3[0], spec.c3[1], spec.c3[2], 1.0);
    let stops = [
        D2D1_GRADIENT_STOP { position: 0.0, color: color_to_d2d(c1) },
        D2D1_GRADIENT_STOP { position: 0.5, color: color_to_d2d(c2) },
        D2D1_GRADIENT_STOP { position: 1.0, color: color_to_d2d(c3) },
    ];
    let ellipse = d2d_ellipse(PointF::new(cx, cy), radius, radius);
    unsafe {
        if let Ok(sc) = rt.CreateGradientStopCollection(&stops, D2D1_GAMMA_2_2, Default::default()) {
            let props = D2D1_LINEAR_GRADIENT_BRUSH_PROPERTIES {
                startPoint: Vector2 { x: cx - radius, y: cy - radius },
                endPoint: Vector2 { x: cx + radius, y: cy + radius },
            };
            if let Ok(lgb) = rt.CreateLinearGradientBrush(&props, None, &sc) {
                rt.FillEllipse(&ellipse, &lgb);
            }
        }
        let rim = if is_dark {
            ColorF::rgba(1.0, 1.0, 1.0, 0.24)
        } else {
            ColorF::rgba(0.0, 0.0, 0.0, 0.16)
        };
        if let Ok(rb) = rt.CreateSolidColorBrush(&color_to_d2d(rim), None) {
            rt.DrawEllipse(&ellipse, &rb, 1.0, None);
        }
    }
}

/// 绘制真实矢量线型预览（实线 / 虚线 / 点线 / 点划线 / 正弦波浪线）。
pub fn draw_line_style_preview_d2d(
    gfx: &SharedGraphics,
    rt: &ID2D1RenderTarget,
    rc: RectF,
    style: LineStyle,
    scale: f32,
    color: ColorF,
) {
    let Ok(br) = (unsafe { rt.CreateSolidColorBrush(&color_to_d2d(color), None) }) else {
        return;
    };
    let cy = (rc.top + rc.bottom) * 0.5;
    let sw = 1.9 * scale;
    if style == LineStyle::Wavy {
        let round = gfx.get_or_create_round_stroke_style();
        let steps = 12usize;
        let dx = rc.width() / (steps as f32);
        let amp = 2.6 * scale;
        let mut prev = Vector2 { x: rc.left, y: cy };
        for i in 1..=steps {
            let t = (i as f32) / (steps as f32);
            let x = rc.left + (i as f32) * dx;
            let y = cy + (t * std::f32::consts::TAU * 2.0).sin() * amp;
            let next = Vector2 { x, y };
            unsafe {
                rt.DrawLine(prev, next, &br, sw, round.as_ref());
            }
            prev = next;
        }
        return;
    }

    let dash_style: Option<ID2D1StrokeStyle> = match style {
        LineStyle::Solid => gfx.get_or_create_round_stroke_style(),
        LineStyle::Dashed => make_dash_stroke(gfx, D2D1_DASH_STYLE_DASH, None),
        LineStyle::Dotted => make_dash_stroke(gfx, D2D1_DASH_STYLE_DOT, None),
        LineStyle::DashDot => make_dash_stroke(gfx, D2D1_DASH_STYLE_DASH_DOT, None),
        LineStyle::Wavy => None,
    };
    unsafe {
        rt.DrawLine(
            Vector2 { x: rc.left, y: cy },
            Vector2 { x: rc.right, y: cy },
            &br,
            sw,
            dash_style.as_ref(),
        );
    }
}

fn make_dash_stroke(
    gfx: &SharedGraphics,
    dash: windows::Win32::Graphics::Direct2D::D2D1_DASH_STYLE,
    custom: Option<&[f32]>,
) -> Option<ID2D1StrokeStyle> {
    let props = D2D1_STROKE_STYLE_PROPERTIES {
        startCap: D2D1_CAP_STYLE_ROUND,
        endCap: D2D1_CAP_STYLE_ROUND,
        dashCap: D2D1_CAP_STYLE_ROUND,
        lineJoin: D2D1_LINE_JOIN_ROUND,
        miterLimit: 4.0,
        dashStyle: if custom.is_some() {
            D2D1_DASH_STYLE_CUSTOM
        } else {
            dash
        },
        dashOffset: 0.0,
    };
    unsafe { gfx.d2d_factory.CreateStrokeStyle(&props, custom).ok() }
}

/// 绘制 8 种箭头风格的真实 D2D 矢量微缩预览（实心箭头填充几何）。
pub fn draw_arrow_style_preview_d2d(
    gfx: &SharedGraphics,
    rt: &ID2D1RenderTarget,
    rc: RectF,
    style: ArrowStyle,
    scale: f32,
    color: ColorF,
) {
    let Ok(br) = (unsafe { rt.CreateSolidColorBrush(&color_to_d2d(color), None) }) else {
        return;
    };
    let round = gfx.get_or_create_round_stroke_style();
    let cy = (rc.top + rc.bottom) * 0.5;
    let x0 = rc.left + 1.0 * scale;
    let x1 = rc.right - 1.5 * scale;
    let head = 4.6 * scale;

    let fill_poly = |pts: &[Vector2]| {
        if pts.len() < 3 {
            return;
        }
        if let Ok(geo) = unsafe { gfx.d2d_factory.CreatePathGeometry() }
            && let Ok(sink) = unsafe { geo.Open() }
        {
            unsafe {
                sink.BeginFigure(pts[0], D2D1_FIGURE_BEGIN_FILLED);
                for &pt in &pts[1..] {
                    sink.AddLine(pt);
                }
                sink.EndFigure(D2D1_FIGURE_END_CLOSED);
                if sink.Close().is_ok() {
                    rt.FillGeometry(&geo, &br, None);
                }
            }
        }
    };
    let stroke_poly = |pts: &[Vector2], sw: f32| {
        if pts.len() < 3 {
            return;
        }
        if let Ok(geo) = unsafe { gfx.d2d_factory.CreatePathGeometry() }
            && let Ok(sink) = unsafe { geo.Open() }
        {
            unsafe {
                sink.BeginFigure(pts[0], D2D1_FIGURE_BEGIN_FILLED);
                for &pt in &pts[1..] {
                    sink.AddLine(pt);
                }
                sink.EndFigure(D2D1_FIGURE_END_CLOSED);
                if sink.Close().is_ok() {
                    rt.DrawGeometry(&geo, &br, sw, round.as_ref());
                }
            }
        }
    };

    match style {
        ArrowStyle::Thin => unsafe {
            rt.DrawLine(Vector2 { x: x0, y: cy }, Vector2 { x: x1, y: cy }, &br, 1.35 * scale, round.as_ref());
            rt.DrawLine(Vector2 { x: x1 - head, y: cy - head * 0.65 }, Vector2 { x: x1, y: cy }, &br, 1.35 * scale, round.as_ref());
            rt.DrawLine(Vector2 { x: x1 - head, y: cy + head * 0.65 }, Vector2 { x: x1, y: cy }, &br, 1.35 * scale, round.as_ref());
        },
        ArrowStyle::DoubleEnded => {
            unsafe {
                rt.DrawLine(
                    Vector2 { x: x0 + head * 0.55, y: cy },
                    Vector2 { x: x1 - head * 0.55, y: cy },
                    &br,
                    1.75 * scale,
                    round.as_ref(),
                );
            }
            fill_poly(&[
                Vector2 { x: x0, y: cy },
                Vector2 { x: x0 + head * 0.95, y: cy - head * 0.62 },
                Vector2 { x: x0 + head * 0.68, y: cy },
                Vector2 { x: x0 + head * 0.95, y: cy + head * 0.62 },
            ]);
            fill_poly(&[
                Vector2 { x: x1, y: cy },
                Vector2 { x: x1 - head * 0.95, y: cy - head * 0.62 },
                Vector2 { x: x1 - head * 0.68, y: cy },
                Vector2 { x: x1 - head * 0.95, y: cy + head * 0.62 },
            ]);
        }
        ArrowStyle::SweepFade | ArrowStyle::CubicRibbon => {
            let steps = 8usize;
            let mut prev = Vector2 { x: x0, y: cy + 2.4 * scale };
            for i in 1..=steps {
                let t = (i as f32) / (steps as f32);
                let x = x0 + (x1 - head * 0.45 - x0) * t;
                let y = if style == ArrowStyle::SweepFade {
                    cy + 2.4 * scale - (t * std::f32::consts::FRAC_PI_2).sin() * 4.2 * scale
                } else {
                    cy + (t * std::f32::consts::TAU).sin() * 2.6 * scale
                };
                let next = Vector2 { x, y };
                let sw = (1.1 + t * 1.35) * scale;
                unsafe {
                    rt.DrawLine(prev, next, &br, sw, round.as_ref());
                }
                prev = next;
            }
            let tip = Vector2 { x: x1, y: prev.y - 0.5 * scale };
            fill_poly(&[
                tip,
                Vector2 { x: tip.x - head, y: tip.y - head * 0.58 },
                Vector2 { x: tip.x - head * 0.68, y: tip.y },
                Vector2 { x: tip.x - head * 0.92, y: tip.y + head * 0.64 },
            ]);
        }
        ArrowStyle::HollowTapered | ArrowStyle::SolidTapered => {
            let pts = [
                Vector2 { x: x0, y: cy },
                Vector2 { x: x1 - head * 0.88, y: cy - 1.6 * scale },
                Vector2 { x: x1 - head * 1.15, y: cy - head * 0.72 },
                Vector2 { x: x1, y: cy },
                Vector2 { x: x1 - head * 1.15, y: cy + head * 0.72 },
                Vector2 { x: x1 - head * 0.88, y: cy + 1.6 * scale },
            ];
            if style == ArrowStyle::SolidTapered {
                fill_poly(&pts);
            } else {
                stroke_poly(&pts, 1.35 * scale);
            }
        }
        ArrowStyle::Tech => {
            unsafe {
                rt.DrawLine(
                    Vector2 { x: x0, y: cy },
                    Vector2 { x: x1 - head * 0.65, y: cy },
                    &br,
                    1.8 * scale,
                    round.as_ref(),
                );
            }
            fill_poly(&[
                Vector2 { x: x1, y: cy },
                Vector2 { x: x1 - head * 1.15, y: cy - head * 0.70 },
                Vector2 { x: x1 - head * 0.72, y: cy },
                Vector2 { x: x1 - head * 1.15, y: cy + head * 0.70 },
            ]);
        }
        ArrowStyle::Standard => {
            unsafe {
                rt.DrawLine(
                    Vector2 { x: x0, y: cy },
                    Vector2 { x: x1 - head * 0.75, y: cy },
                    &br,
                    1.95 * scale,
                    round.as_ref(),
                );
            }
            fill_poly(&[
                Vector2 { x: x1, y: cy },
                Vector2 { x: x1 - head, y: cy - head * 0.72 },
                Vector2 { x: x1 - head, y: cy + head * 0.72 },
            ]);
        }
    }
}

/// 绘制美化外壳 4 种样式微缩示意图（画布衬底 / macOS 三色红黄绿灯窗口 / 边框柔影 / 撕裂底边）。
pub fn draw_beauty_style_preview_d2d(
    rt: &ID2D1RenderTarget,
    rc: RectF,
    style: BeautyShellStyle,
    scale: f32,
    color: ColorF,
) {
    let Ok(br) = (unsafe { rt.CreateSolidColorBrush(&color_to_d2d(color), None) }) else {
        return;
    };
    let box_rc = rc.inset(1.0 * scale, 1.5 * scale);
    unsafe {
        rt.DrawRoundedRectangle(&rounded_rect(rect_f_to_d2d(box_rc), 2.5 * scale), &br, 1.3 * scale, None);
    }
    match style {
        BeautyShellStyle::Canvas => {
            let inner = box_rc.inset(3.0 * scale, 2.5 * scale);
            unsafe {
                rt.FillRoundedRectangle(&rounded_rect(rect_f_to_d2d(inner), 1.5 * scale), &br);
            }
        }
        BeautyShellStyle::MacOsWindow => {
            let dots = [
                ColorF::from_hex(0xEF4444, 1.0),
                ColorF::from_hex(0xF59E0B, 1.0),
                ColorF::from_hex(0x22C55E, 1.0),
            ];
            let r = 1.25 * scale;
            let dy = box_rc.top + 3.2 * scale;
            for (i, c) in dots.iter().enumerate() {
                if let Ok(db) = unsafe { rt.CreateSolidColorBrush(&color_to_d2d(*c), None) } {
                    let dx = box_rc.left + 3.5 * scale + (i as f32) * 3.4 * scale;
                    unsafe {
                        rt.FillEllipse(&d2d_ellipse(PointF::new(dx, dy), r, r), &db);
                    }
                }
            }
        }
        BeautyShellStyle::MinimalFrame => {
            let sh = RectF::new(
                box_rc.left + 2.0 * scale,
                box_rc.top + 2.0 * scale,
                box_rc.right + 1.5 * scale,
                box_rc.bottom + 1.5 * scale,
            );
            if let Ok(sb) = unsafe { rt.CreateSolidColorBrush(&color_to_d2d(color.with_alpha(0.35)), None) } {
                unsafe {
                    rt.DrawRoundedRectangle(&rounded_rect(rect_f_to_d2d(sh), 2.5 * scale), &sb, 1.1 * scale, None);
                }
            }
        }
        BeautyShellStyle::TornEdge => {
            let steps = 4usize;
            let step_w = box_rc.width() / (steps as f32);
            let y_base = box_rc.bottom - 1.5 * scale;
            let mut prev = Vector2 { x: box_rc.left + 1.0 * scale, y: y_base };
            for i in 1..=steps {
                let x = box_rc.left + (i as f32) * step_w;
                let y = if i % 2 == 1 { y_base - 2.2 * scale } else { y_base };
                let next = Vector2 { x, y };
                unsafe {
                    rt.DrawLine(prev, next, &br, 1.3 * scale, None);
                }
                prev = next;
            }
        }
    }
}

/// 绘制放大镜 4 种引出样式微缩图标。
pub fn draw_magnifier_style_preview_d2d(
    gfx: &SharedGraphics,
    rt: &ID2D1RenderTarget,
    rc: RectF,
    style: MagnifierCalloutStyle,
    scale: f32,
    color: ColorF,
) {
    let Ok(br) = (unsafe { rt.CreateSolidColorBrush(&color_to_d2d(color), None) }) else {
        return;
    };
    let round = gfx.get_or_create_round_stroke_style();
    let cy = (rc.top + rc.bottom) * 0.5;
    let src = PointF::new(rc.left + 3.5 * scale, cy + 1.5 * scale);
    let dst = PointF::new(rc.right - 4.5 * scale, cy - 1.0 * scale);
    unsafe {
        rt.FillEllipse(&d2d_ellipse(src, 2.0 * scale, 2.0 * scale), &br);
        rt.DrawEllipse(&d2d_ellipse(dst, 3.8 * scale, 3.8 * scale), &br, 1.4 * scale, None);
    }
    match style {
        MagnifierCalloutStyle::TangentFrustum => unsafe {
            rt.DrawLine(Vector2 { x: src.x, y: src.y - 1.5 * scale }, Vector2 { x: dst.x - 1.0 * scale, y: dst.y - 3.6 * scale }, &br, 1.2 * scale, round.as_ref());
            rt.DrawLine(Vector2 { x: src.x, y: src.y + 1.5 * scale }, Vector2 { x: dst.x - 1.0 * scale, y: dst.y + 3.6 * scale }, &br, 1.2 * scale, round.as_ref());
        },
        MagnifierCalloutStyle::ElbowLeader => {
            let mid = Vector2 { x: (src.x + dst.x) * 0.5, y: dst.y };
            unsafe {
                rt.DrawLine(Vector2 { x: src.x, y: src.y }, mid, &br, 1.3 * scale, round.as_ref());
                rt.DrawLine(mid, Vector2 { x: dst.x - 3.8 * scale, y: dst.y }, &br, 1.3 * scale, round.as_ref());
            }
        }
        MagnifierCalloutStyle::DashedDirect => {
            let dash = make_dash_stroke(gfx, D2D1_DASH_STYLE_DOT, None);
            unsafe {
                rt.DrawLine(Vector2 { x: src.x + 2.0 * scale, y: src.y }, Vector2 { x: dst.x - 3.8 * scale, y: dst.y }, &br, 1.35 * scale, dash.as_ref());
            }
        }
        MagnifierCalloutStyle::CenterPointer => unsafe {
            rt.DrawLine(Vector2 { x: src.x + 1.5 * scale, y: src.y }, Vector2 { x: dst.x - 3.8 * scale, y: dst.y }, &br, 1.5 * scale, round.as_ref());
        },
    }
}

/// 绘制等比例微缩矩形线框图（供比例菜单 `AspectRatioPopup` 每项左侧视觉识别）。
pub fn draw_aspect_ratio_preview_d2d(
    rt: &ID2D1RenderTarget,
    rc: RectF,
    preset: AspectRatioPreset,
    scale: f32,
    color: ColorF,
) {
    let Ok(br) = (unsafe { rt.CreateSolidColorBrush(&color_to_d2d(color), None) }) else {
        return;
    };
    let ratio: f32 = match preset {
        AspectRatioPreset::Ratio1x1 => 1.0,
        AspectRatioPreset::Ratio16x9 => 16.0 / 9.0,
        AspectRatioPreset::Ratio9x16 => 9.0 / 16.0,
        AspectRatioPreset::Ratio4x3 => 4.0 / 3.0,
        AspectRatioPreset::Ratio3x4 => 3.0 / 4.0,
        AspectRatioPreset::Ratio3x2 => 3.0 / 2.0,
        AspectRatioPreset::Ratio2x3 => 2.0 / 3.0,
        AspectRatioPreset::Ratio21x9 => 21.0 / 9.0,
        AspectRatioPreset::RatioGolden => (1.0 + 5.0_f32.sqrt()) * 0.5,
        AspectRatioPreset::Ratio16x10 => 16.0 / 10.0,
        AspectRatioPreset::Free => 1.35,
    };
    let max_w = rc.width().max(8.0);
    let max_h = rc.height().max(8.0);
    let (w, h) = if ratio >= 1.0 {
        let w = max_w;
        let h = (w / ratio).clamp(5.0 * scale, max_h);
        (w, h)
    } else {
        let h = max_h;
        let w = (h * ratio).clamp(5.0 * scale, max_w);
        (w, h)
    };
    let cx = (rc.left + rc.right) * 0.5;
    let cy = (rc.top + rc.bottom) * 0.5;
    let box_rc = RectF::from_xywh(cx - w * 0.5, cy - h * 0.5, w, h);
    unsafe {
        rt.DrawRoundedRectangle(&rounded_rect(rect_f_to_d2d(box_rc), 1.8 * scale), &br, 1.3 * scale, None);
    }
}

/// 1:1 复刻 `main:CaptureFirstRunGuide.h::drawCaptureFirstRunGuide`：
/// 绘制首次截图顶部微晶引导胶囊（单行/双行自适应 + WCAG 激活态保护 + 实时毛玻璃折射）。
#[allow(clippy::too_many_arguments)]
pub fn draw_capture_first_run_guide_d2d(
    gfx: &SharedGraphics,
    rt: &ID2D1RenderTarget,
    origin_offset: (f32, f32),
    state: &CaptureFirstRunGuideState,
    labels: &FirstRunGuideLabels,
    current_granularity: &str,
    current_after_action: &str,
    dpi_scale: f32,
    palette: &ThemePalette,
    floating_style: FloatingOverlayStyle,
    material: SurfaceMaterial,
    backdrop: Option<&GlassBackdropContext>,
    transparency_enabled: bool,
    fast_software: bool,
) {
    if !state.active_in_session || !state.panel_rect.is_valid() {
        return;
    }
    let s = dpi_scale.clamp(1.0, 5.0);
    let to_local = |r: RectF| -> RectF {
        RectF::new(
            r.left + origin_offset.0,
            r.top + origin_offset.1,
            r.right + origin_offset.0,
            r.bottom + origin_offset.1,
        )
    };
    let panel_local = to_local(state.panel_rect);
    let panel_r = if state.two_row_layout { 12.0 * s } else { 19.0 * s };
    let btn_r = 7.5 * s;

    let gp_style = GlassPanelStyle {
        is_dark: palette.is_dark,
        shadow_scale: s,
        fast_interactive_mode: fast_software,
        overlay_style: floating_style,
        material,
    };
    draw_glass_panel(
        rt,
        panel_local,
        panel_r,
        &gp_style,
        palette,
        backdrop,
        transparency_enabled,
    );

    let border_col = if palette.is_dark {
        ColorF::rgba(1.0, 1.0, 1.0, 0.15)
    } else {
        ColorF::rgba(0.06, 0.09, 0.16, 0.13)
    };
    let divider_col = if palette.is_dark {
        ColorF::rgba(1.0, 1.0, 1.0, 0.14)
    } else {
        ColorF::rgba(0.06, 0.09, 0.16, 0.12)
    };
    let hover_col = if palette.is_dark {
        ColorF::rgba(1.0, 1.0, 1.0, 0.11)
    } else {
        ColorF::rgba(0.06, 0.09, 0.16, 0.07)
    };
    let dismiss_col = if palette.is_dark {
        ColorF::rgba(1.0, 1.0, 1.0, 0.08)
    } else {
        ColorF::rgba(0.06, 0.09, 0.16, 0.05)
    };
    let label_col = if palette.is_dark {
        ColorF::rgba(0.68, 0.74, 0.84, 0.92)
    } else {
        ColorF::rgba(0.35, 0.41, 0.51, 0.92)
    };
    let text_norm = if palette.is_dark {
        ColorF::rgba(0.91, 0.94, 0.98, 0.96)
    } else {
        ColorF::rgba(0.09, 0.13, 0.21, 0.96)
    };
    let active_colors = resolve_first_run_guide_active_button_colors(palette.is_dark, palette.accent);

    if !state.two_row_layout && state.divider_x > state.panel_rect.left {
        if let Ok(div_br) = unsafe { rt.CreateSolidColorBrush(&color_to_d2d(divider_col), None) } {
            unsafe {
                rt.DrawLine(
                    Vector2 {
                        x: state.divider_x + origin_offset.0,
                        y: state.divider_top + origin_offset.1,
                    },
                    Vector2 {
                        x: state.divider_x + origin_offset.0,
                        y: state.divider_bottom + origin_offset.1,
                    },
                    &div_br,
                    1.0 * s,
                    None,
                );
            }
        }
    }

    let font_px = (12.0 * s).max(11.8);
    let label_opts = TextDrawOptions {
        respect_text_scale: false,
        wrap: false,
        ellipsis: false,
        ..Default::default()
    };
    draw_themed_text_with_options_d2d(
        gfx,
        rt,
        &labels.group_snap,
        to_local(state.group1_label_rect),
        label_col,
        font_px,
        TextWeight::Medium,
        TextAlign::Leading,
        TextParaAlign::Center,
        &label_opts,
    );
    draw_themed_text_with_options_d2d(
        gfx,
        rt,
        &labels.group_after,
        to_local(state.group2_label_rect),
        label_col,
        font_px,
        TextWeight::Medium,
        TextAlign::Leading,
        TextParaAlign::Center,
        &label_opts,
    );

    let is_fine = current_granularity.eq_ignore_ascii_case("fine");
    let active_flags: [bool; FIRST_RUN_GUIDE_BUTTON_COUNT] = [
        !is_fine,
        is_fine,
        current_after_action == "toolbar"
            || !matches!(current_after_action, "copy" | "pin" | "ocr" | "translate"),
        current_after_action == "copy",
        current_after_action == "pin",
        current_after_action == "ocr",
        current_after_action == "translate",
        false,
    ];

    for (i, &rc) in state.btn_rects.iter().enumerate() {
        if !rc.is_valid() {
            continue;
        }
        let local_rc = to_local(rc);
        let active = active_flags[i];
        let hovered = state.hovered.button_index() == Some(i);
        let is_dismiss = i == 7;

        let fill_col = if active {
            Some(active_colors.fill)
        } else if hovered {
            Some(hover_col)
        } else if is_dismiss {
            Some(dismiss_col)
        } else {
            None
        };
        if let Some(fc) = fill_col
            && let Ok(br) = unsafe { rt.CreateSolidColorBrush(&color_to_d2d(fc), None) }
        {
            unsafe {
                rt.FillRoundedRectangle(&rounded_rect(rect_f_to_d2d(local_rc), btn_r), &br);
            }
        }
        if is_dismiss
            && let Ok(br) = unsafe { rt.CreateSolidColorBrush(&color_to_d2d(border_col), None) }
        {
            unsafe {
                rt.DrawRoundedRectangle(
                    &rounded_rect(rect_f_to_d2d(local_rc), btn_r),
                    &br,
                    1.0 * s,
                    None,
                );
            }
        }
        let fg = if active { active_colors.text } else { text_norm };
        draw_themed_text_with_options_d2d(
            gfx,
            rt,
            &labels.buttons[i],
            local_rc,
            fg,
            font_px,
            if active { TextWeight::SemiBold } else { TextWeight::Medium },
            TextAlign::Center,
            TextParaAlign::Center,
            &label_opts,
        );
    }
}

/// 构建本机真实安装字体列表（[3.13] 首项为空串表示「系统默认字体」，精选字体置顶 + DirectWrite 实机枚举去重排序）。
pub(crate) fn build_system_font_family_list(dwrite: Option<&IDWriteFactory>) -> Vec<String> {
    let mut out: Vec<String> = Vec::with_capacity(64);
    let mut seen: HashSet<String> = HashSet::new();
    out.push(String::new());
    for &fam in DROPDOWN_FONT_FAMILIES.iter().skip(1) {
        if seen.insert(fam.to_ascii_lowercase()) {
            out.push(fam.to_string());
        }
    }
    let Some(factory) = dwrite else {
        return out;
    };
    let mut collection: Option<IDWriteFontCollection> = None;
    if unsafe { factory.GetSystemFontCollection(&mut collection, false) }.is_err() {
        return out;
    }
    let Some(coll) = collection else {
        return out;
    };
    let count = unsafe { coll.GetFontFamilyCount() };
    let mut discovered: Vec<String> = Vec::with_capacity(count as usize);
    for i in 0..count {
        let Ok(family) = (unsafe { coll.GetFontFamily(i) }) else {
            continue;
        };
        let Ok(names) = (unsafe { family.GetFamilyNames() }) else {
            continue;
        };
        let mut idx = 0u32;
        let mut exists = windows::core::BOOL(0);
        let found_zh = unsafe { names.FindLocaleName(w!("zh-cn"), &mut idx, &mut exists) }.is_ok()
            && exists.as_bool();
        if !found_zh {
            exists = windows::core::BOOL(0);
            let found_en =
                unsafe { names.FindLocaleName(w!("en-us"), &mut idx, &mut exists) }.is_ok()
                    && exists.as_bool();
            if !found_en {
                idx = 0;
            }
        }
        let Ok(len) = (unsafe { names.GetStringLength(idx) }) else {
            continue;
        };
        if len == 0 || len > 256 {
            continue;
        }
        let mut buf = vec![0u16; len as usize + 1];
        if unsafe { names.GetString(idx, &mut buf) }.is_ok() {
            let name = String::from_utf16_lossy(&buf[..len as usize]).trim().to_string();
            if !name.is_empty() && !name.starts_with('@') && seen.insert(name.to_ascii_lowercase())
            {
                discovered.push(name);
            }
        }
    }
    discovered.sort_by_key(|s| s.to_ascii_lowercase());
    out.extend(discovered);
    out
}

/// 枚举并进程级缓存本机真实安装字体列表（首项为空串表示「系统默认字体」）。
pub fn enumerate_system_font_families(dwrite: Option<&IDWriteFactory>) -> &'static [String] {
    static CACHED_FONTS: OnceLock<Vec<String>> = OnceLock::new();
    CACHED_FONTS
        .get_or_init(|| build_system_font_family_list(dwrite))
        .as_slice()
}

/// 返回字体下拉列表完整字体族（首次按需通过共享 DirectWrite 工厂枚举系统字体）。
pub fn dropdown_font_families_list() -> &'static [String] {
    static INIT_ONCE: OnceLock<&'static [String]> = OnceLock::new();
    INIT_ONCE.get_or_init(|| {
        with_overlay_gfx(|gfx| enumerate_system_font_families(Some(&gfx.dwrite_factory)))
            .unwrap_or_else(|| enumerate_system_font_families(None))
    })
}

/// 返回字体下拉列表真实总项数（供 1B `input_handler.rs` 滚轮翻页钳制使用）。
#[inline]
pub fn dropdown_font_total_count() -> usize {
    dropdown_font_families_list().len()
}

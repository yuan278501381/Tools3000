// ─────────────────────────────────────────────────────────────────────────────
// renderer/helpers.rs — Direct2D / DirectWrite / 几何体构建辅助工具
// ─────────────────────────────────────────────────────────────────────────────

use super::StaticGeometries;
use crate::types::RectF;
use windows::Foundation::Numerics::{Matrix3x2, Vector2 as D2D_POINT_2F};
use windows::Win32::Foundation::D2DERR_RECREATE_TARGET;
use windows::Win32::Graphics::Direct2D::Common::{
    D2D1_ALPHA_MODE_PREMULTIPLIED, D2D1_COLOR_F, D2D1_FIGURE_BEGIN_FILLED,
    D2D1_FIGURE_BEGIN_HOLLOW, D2D1_FIGURE_END_CLOSED, D2D1_FIGURE_END_OPEN, D2D1_GRADIENT_STOP,
    D2D1_PIXEL_FORMAT, D2D_RECT_F, D2D_SIZE_F, D2D_SIZE_U,
};
use windows::Win32::Graphics::Direct2D::{
    D2D1_ARC_SEGMENT, D2D1_ARC_SIZE_LARGE, D2D1_ARC_SIZE_SMALL, D2D1_BITMAP_BRUSH_PROPERTIES1,
    D2D1_BITMAP_OPTIONS_NONE, D2D1_BITMAP_PROPERTIES1, D2D1_BRUSH_PROPERTIES,
    D2D1_BUFFER_PRECISION_8BPC_UNORM, D2D1_COLOR_INTERPOLATION_MODE_STRAIGHT, D2D1_COLOR_SPACE_SRGB,
    D2D1_EXTEND_MODE_CLAMP, D2D1_EXTEND_MODE_WRAP, D2D1_INTERPOLATION_MODE_NEAREST_NEIGHBOR,
    D2D1_LINEAR_GRADIENT_BRUSH_PROPERTIES, D2D1_QUADRATIC_BEZIER_SEGMENT,
    D2D1_SWEEP_DIRECTION_CLOCKWISE, D2D1_SWEEP_DIRECTION_COUNTER_CLOCKWISE, ID2D1Bitmap1,
    ID2D1BitmapBrush1, ID2D1DeviceContext, ID2D1Factory1, ID2D1LinearGradientBrush,
    ID2D1PathGeometry,
};
use windows::Win32::Graphics::DirectWrite::{
    DWRITE_FONT_STRETCH_NORMAL, DWRITE_FONT_STYLE_NORMAL, DWRITE_PARAGRAPH_ALIGNMENT_CENTER,
    DWRITE_PARAGRAPH_ALIGNMENT_NEAR, DWRITE_READING_DIRECTION_RIGHT_TO_LEFT,
    DWRITE_TEXT_ALIGNMENT_CENTER, DWRITE_TEXT_ALIGNMENT_LEADING, DWRITE_TRIMMING,
    DWRITE_TRIMMING_GRANULARITY_CHARACTER, DWRITE_WORD_WRAPPING_NO_WRAP,
    DWRITE_WORD_WRAPPING_WRAP, IDWriteFactory, IDWriteTextFormat,
};
use windows::Win32::Graphics::Dxgi::Common::DXGI_FORMAT_B8G8R8A8_UNORM;
use windows::Win32::Graphics::Dxgi::{DXGI_ERROR_DEVICE_REMOVED, DXGI_ERROR_DEVICE_RESET};
use windows::core::{HRESULT, PCWSTR};


pub(super) fn color_f(c: [f32; 4]) -> D2D1_COLOR_F {
    D2D1_COLOR_F {
        r: c[0],
        g: c[1],
        b: c[2],
        a: c[3],
    }
}

pub(super) fn color_alpha(c: [f32; 4], alpha_mul: f32) -> D2D1_COLOR_F {
    D2D1_COLOR_F {
        r: c[0],
        g: c[1],
        b: c[2],
        a: (c[3] * alpha_mul).clamp(0.0, 1.0),
    }
}

pub(super) fn to_d2d_rect(r: RectF) -> D2D_RECT_F {
    D2D_RECT_F {
        left: r.left,
        top: r.top,
        right: r.right,
        bottom: r.bottom,
    }
}

pub(super) fn to_wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(Some(0)).collect()
}

// 先按真实比例居中取景，再缩放至胶片格。只裁缩略图，不改变原图或主画布。
pub(super) fn thumbnail_source(width: f32, height: f32, slot: RectF) -> D2D_RECT_F {
    let scale = (width / slot.width().max(0.01)).min(height / slot.height().max(0.01));
    let dx = (width - slot.width() * scale).max(0.0) * 0.5;
    let dy = (height - slot.height() * scale).max(0.0) * 0.5;
    D2D_RECT_F { left: dx, top: dy, right: width - dx, bottom: height - dy }
}

pub(super) fn p2(x: f32, y: f32) -> D2D_POINT_2F {
    D2D_POINT_2F { x, y }
}

pub(super) fn matrix_scale(sx: f32, sy: f32) -> Matrix3x2 {
    Matrix3x2 {
        m11: sx,
        m12: 0.0,
        m21: 0.0,
        m22: sy,
        m31: 0.0,
        m32: 0.0,
    }
}

pub(super) fn lerp_rgba(a: [f32; 4], b: [f32; 4], t: f32) -> [f32; 4] {
    let k = t.clamp(0.0, 1.0);
    [
        a[0] + (b[0] - a[0]) * k,
        a[1] + (b[1] - a[1]) * k,
        a[2] + (b[2] - a[2]) * k,
        a[3] + (b[3] - a[3]) * k,
    ]
}

/// 渲染管线错误（显式区分 GPU 设备丢失/重置，供宿主自动无感重建渲染器）
#[derive(Debug, Clone)]
pub enum RenderError {
    DeviceLost(String),
    Other(String),
}

impl std::fmt::Display for RenderError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::DeviceLost(s) | Self::Other(s) => f.write_str(s),
        }
    }
}

#[inline]
pub(super) fn is_device_lost_hr(hr: HRESULT) -> bool {
    hr == D2DERR_RECREATE_TARGET
        || hr == DXGI_ERROR_DEVICE_REMOVED
        || hr == DXGI_ERROR_DEVICE_RESET
}

pub(super) fn classify_win_err(context: &str, err: windows::core::Error) -> RenderError {
    let msg = format!("{context}: {err}");
    if is_device_lost_hr(err.code()) {
        RenderError::DeviceLost(msg)
    } else {
        RenderError::Other(msg)
    }
}

pub(super) unsafe fn create_gpu_checker_brush(d2d_ctx: &ID2D1DeviceContext) -> Result<ID2D1BitmapBrush1, String> { unsafe {
    const SZ: usize = 20;
    const HALF: usize = 10;
    let mut pixels = [0u8; SZ * SZ * 4];
    for y in 0..SZ {
        for x in 0..SZ {
            let light = ((x / HALF) + (y / HALF)) % 2 == 1;
            let (b, g, r) = if light { (66u8, 60u8, 56u8) } else { (48u8, 43u8, 40u8) };
            let off = (y * SZ + x) * 4;
            pixels[off] = b;
            pixels[off + 1] = g;
            pixels[off + 2] = r;
            pixels[off + 3] = 255;
        }
    }
    let props = D2D1_BITMAP_PROPERTIES1 {
        pixelFormat: D2D1_PIXEL_FORMAT {
            format: DXGI_FORMAT_B8G8R8A8_UNORM,
            alphaMode: D2D1_ALPHA_MODE_PREMULTIPLIED,
        },
        dpiX: 96.0,
        dpiY: 96.0,
        bitmapOptions: D2D1_BITMAP_OPTIONS_NONE,
        ..Default::default()
    };
    let bmp = d2d_ctx
        .CreateBitmap(
            D2D_SIZE_U {
                width: SZ as u32,
                height: SZ as u32,
            },
            Some(pixels.as_ptr() as *const _),
            (SZ * 4) as u32,
            &props,
        )
        .map_err(|e| format!("创建棋盘格 GPU 位图失败: {e}"))?;

    let bb_props = D2D1_BITMAP_BRUSH_PROPERTIES1 {
        extendModeX: D2D1_EXTEND_MODE_WRAP,
        extendModeY: D2D1_EXTEND_MODE_WRAP,
        interpolationMode: D2D1_INTERPOLATION_MODE_NEAREST_NEIGHBOR,
    };
    d2d_ctx
        .CreateBitmapBrush(&bmp, Some(&bb_props), None)
        .map_err(|e| format!("创建棋盘格 GPU 画刷失败: {e}"))
}}

/// 高精度高斯误差函数 `erf(x)`（Abramowitz-Stegun 7.1.26，最大误差 < 1.5e-7），
/// 用于数学解析烘焙精确 2D 盒式高斯阴影贴图
#[inline]
pub(super) fn erf_approx(x: f32) -> f32 {
    let sign = if x < 0.0 { -1.0f32 } else { 1.0f32 };
    let ax = x.abs();
    let t = 1.0 / (1.0 + 0.3275911 * ax);
    let poly = t
        * (0.254_829_6
            + t * (-0.284_496_72
                + t * (1.421_413_8 + t * (-1.453_152_1 + t * 1.061_405_4))));
    sign * (1.0 - poly * (-ax * ax).exp())
}

/// 烘焙 192x192 精确解析 2D 高斯模糊阴影 9-Slice GPU 纹理（耗时 < 0.3ms，显存仅 144KB）
pub(super) unsafe fn create_gaussian_shadow_9slice_bitmap(
    d2d_ctx: &ID2D1DeviceContext,
) -> Result<ID2D1Bitmap1, String> { unsafe {
    const SZ: usize = 192;
    const BOX_MIN: f32 = 56.0;
    const BOX_MAX: f32 = 136.0; // 内核 80x80，外扩羽化 56px（> 3.5 * sigma），四角 100% 平滑衰减至 0
    const SIGMA: f32 = 16.0;
    let inv_sqrt2_sigma = 1.0 / (std::f32::consts::SQRT_2 * SIGMA);

    let mut lut_1d = [0.0f32; SZ];
    for (i, slot) in lut_1d.iter_mut().enumerate() {
        let p = i as f32 + 0.5;
        let v = 0.5
            * (erf_approx((p - BOX_MIN) * inv_sqrt2_sigma)
                - erf_approx((p - BOX_MAX) * inv_sqrt2_sigma));
        *slot = v.clamp(0.0, 1.0);
    }

    let mut pixels = vec![0u8; SZ * SZ * 4];
    for (y, &ay) in lut_1d.iter().enumerate() {
        for (x, &ax) in lut_1d.iter().enumerate() {
            let a = (ax * ay).clamp(0.0, 1.0);
            // 边缘 2px 软归零防止双线性采样钳制出微弱黑边
            let edge_fade_x = (x.min(SZ - 1 - x) as f32 / 2.0).min(1.0);
            let edge_fade_y = (y.min(SZ - 1 - y) as f32 / 2.0).min(1.0);
            let alpha_u8 = ((a * edge_fade_x * edge_fade_y) * 255.0).round().clamp(0.0, 255.0) as u8;
            let off = (y * SZ + x) * 4;
            // 预乘纯黑 BGRA (0, 0, 0, alpha)
            pixels[off] = 0;
            pixels[off + 1] = 0;
            pixels[off + 2] = 0;
            pixels[off + 3] = alpha_u8;
        }
    }

    let props = D2D1_BITMAP_PROPERTIES1 {
        pixelFormat: D2D1_PIXEL_FORMAT {
            format: DXGI_FORMAT_B8G8R8A8_UNORM,
            alphaMode: D2D1_ALPHA_MODE_PREMULTIPLIED,
        },
        dpiX: 96.0,
        dpiY: 96.0,
        bitmapOptions: D2D1_BITMAP_OPTIONS_NONE,
        ..Default::default()
    };
    d2d_ctx
        .CreateBitmap(
            D2D_SIZE_U {
                width: SZ as u32,
                height: SZ as u32,
            },
            Some(pixels.as_ptr() as *const _),
            (SZ * 4) as u32,
            &props,
        )
        .map_err(|e| format!("创建 2D 高斯阴影 9-Slice GPU 位图失败: {e}"))
}}

pub(super) fn resolve_available_font<'a>(
    dwrite: &IDWriteFactory,
    preferred: &'a str,
    fallback: &'a str,
) -> &'a str {
    unsafe {
        let mut collection = None;
        if dwrite.GetSystemFontCollection(&mut collection, false).is_ok()
            && let Some(col) = collection {
                let wpref = to_wide(preferred);
                let mut index = 0u32;
                let mut exists = windows::core::BOOL(0);
                if col
                    .FindFamilyName(PCWSTR(wpref.as_ptr()), &mut index, &mut exists)
                    .is_ok()
                    && exists.as_bool()
                {
                    return preferred;
                }
            }
    }
    fallback
}

#[allow(clippy::too_many_arguments)]
pub(super) fn create_text_format(
    dwrite: &IDWriteFactory,
    family: &str,
    size: f32,
    weight: windows::Win32::Graphics::DirectWrite::DWRITE_FONT_WEIGHT,
    center: bool,
    locale_tag: &str,
    rtl: bool,
    ellipsis: bool,
) -> Result<IDWriteTextFormat, String> {
    unsafe {
        let wfam = to_wide(family);
        let wloc = to_wide(locale_tag);
        let fmt = dwrite
            .CreateTextFormat(
                PCWSTR(wfam.as_ptr()),
                None,
                weight,
                DWRITE_FONT_STYLE_NORMAL,
                DWRITE_FONT_STRETCH_NORMAL,
                size,
                PCWSTR(wloc.as_ptr()),
            )
            .map_err(|e| format!("CreateTextFormat 失败: {e}"))?;
        if rtl {
            let _ = fmt.SetReadingDirection(DWRITE_READING_DIRECTION_RIGHT_TO_LEFT);
        }
        let _ = fmt.SetTextAlignment(if center {
            DWRITE_TEXT_ALIGNMENT_CENTER
        } else {
            DWRITE_TEXT_ALIGNMENT_LEADING
        });
        let _ = fmt.SetParagraphAlignment(DWRITE_PARAGRAPH_ALIGNMENT_CENTER);
        let _ = fmt.SetWordWrapping(DWRITE_WORD_WRAPPING_NO_WRAP);
        if ellipsis {
            let trim = DWRITE_TRIMMING {
                granularity: DWRITE_TRIMMING_GRANULARITY_CHARACTER,
                delimiter: 0,
                delimiterCount: 0,
            };
            if let Ok(sign) = dwrite.CreateEllipsisTrimmingSign(&fmt) {
                let _ = fmt.SetTrimming(&trim, &sign);
            }
        }
        Ok(fmt)
    }
}

pub(super) fn create_wrapped_text_format(
    dwrite: &IDWriteFactory,
    family: &str,
    size: f32,
    weight: windows::Win32::Graphics::DirectWrite::DWRITE_FONT_WEIGHT,
    locale_tag: &str,
    rtl: bool,
) -> Result<IDWriteTextFormat, String> {
    unsafe {
        let wfam = to_wide(family);
        let wloc = to_wide(locale_tag);
        let fmt = dwrite
            .CreateTextFormat(
                PCWSTR(wfam.as_ptr()),
                None,
                weight,
                DWRITE_FONT_STYLE_NORMAL,
                DWRITE_FONT_STRETCH_NORMAL,
                size,
                PCWSTR(wloc.as_ptr()),
            )
            .map_err(|e| format!("CreateTextFormat(wrap) 失败: {e}"))?;
        if rtl {
            let _ = fmt.SetReadingDirection(DWRITE_READING_DIRECTION_RIGHT_TO_LEFT);
        }
        let _ = fmt.SetTextAlignment(DWRITE_TEXT_ALIGNMENT_CENTER);
        let _ = fmt.SetParagraphAlignment(DWRITE_PARAGRAPH_ALIGNMENT_NEAR);
        let _ = fmt.SetWordWrapping(DWRITE_WORD_WRAPPING_WRAP);
        Ok(fmt)
    }
}

pub(super) unsafe fn create_linear_gradient_brush(
    d2d_ctx: &ID2D1DeviceContext,
    start: D2D_POINT_2F,
    end: D2D_POINT_2F,
    stops: &[(f32, [f32; 4])],
    alpha: f32,
) -> Option<ID2D1LinearGradientBrush> { unsafe {
    let d2d_stops: Vec<D2D1_GRADIENT_STOP> = stops
        .iter()
        .map(|(pos, col)| D2D1_GRADIENT_STOP {
            position: *pos,
            color: color_alpha(*col, alpha),
        })
        .collect();
    let col = d2d_ctx
        .CreateGradientStopCollection(
            &d2d_stops,
            D2D1_COLOR_SPACE_SRGB,
            D2D1_COLOR_SPACE_SRGB,
            D2D1_BUFFER_PRECISION_8BPC_UNORM,
            D2D1_EXTEND_MODE_CLAMP,
            D2D1_COLOR_INTERPOLATION_MODE_STRAIGHT,
        )
        .ok()?;
    let props = D2D1_LINEAR_GRADIENT_BRUSH_PROPERTIES {
        startPoint: start,
        endPoint: end,
    };
    let bprops = D2D1_BRUSH_PROPERTIES {
        opacity: 1.0,
        transform: Matrix3x2::identity(),
    };
    d2d_ctx
        .CreateLinearGradientBrush(&props, Some(&bprops), &col)
        .ok()
}}

unsafe fn build_polygon_geometry_with(
    factory: &ID2D1Factory1,
    pts: &[D2D_POINT_2F],
) -> Option<ID2D1PathGeometry> { unsafe {
    if pts.len() < 3 {
        return None;
    }
    let geom = factory.CreatePathGeometry().ok()?;
    let sink = geom.Open().ok()?;
    sink.BeginFigure(pts[0], D2D1_FIGURE_BEGIN_FILLED);
    for p in &pts[1..] {
        sink.AddLine(*p);
    }
    sink.EndFigure(D2D1_FIGURE_END_CLOSED);
    sink.Close().ok()?;
    Some(geom.into())
}}

pub(super) unsafe fn build_arc_geometry_with(
    factory: &ID2D1Factory1,
    start: D2D_POINT_2F,
    end: D2D_POINT_2F,
    radius: f32,
    clockwise: bool,
    large_arc: bool,
) -> Option<ID2D1PathGeometry> { unsafe {
    let geom = factory.CreatePathGeometry().ok()?;
    let sink = geom.Open().ok()?;
    sink.BeginFigure(start, D2D1_FIGURE_BEGIN_HOLLOW);
    sink.AddArc(&D2D1_ARC_SEGMENT {
        point: end,
        size: D2D_SIZE_F {
            width: radius,
            height: radius,
        },
        rotationAngle: 0.0,
        sweepDirection: if clockwise {
            D2D1_SWEEP_DIRECTION_CLOCKWISE
        } else {
            D2D1_SWEEP_DIRECTION_COUNTER_CLOCKWISE
        },
        arcSize: if large_arc {
            D2D1_ARC_SIZE_LARGE
        } else {
            D2D1_ARC_SIZE_SMALL
        },
    });
    sink.EndFigure(D2D1_FIGURE_END_OPEN);
    sink.Close().ok()?;
    Some(geom.into())
}}

unsafe fn build_unit_crystal_cap(factory: &ID2D1Factory1) -> Option<ID2D1PathGeometry> { unsafe {
    // 单位半径 r = 1.0，对应默认半径 ~21.4 DIP 的比例
    let y_off = -2.2f32 / 21.4f32;
    let dx = (1.0 - y_off * y_off).max(0.01).sqrt();
    let left_pt = p2(-dx, y_off);
    let right_pt = p2(dx, y_off);
    let geom = factory.CreatePathGeometry().ok()?;
    let sink = geom.Open().ok()?;
    sink.BeginFigure(left_pt, D2D1_FIGURE_BEGIN_FILLED);
    sink.AddArc(&D2D1_ARC_SEGMENT {
        point: right_pt,
        size: D2D_SIZE_F {
            width: 1.0,
            height: 1.0,
        },
        rotationAngle: 0.0,
        sweepDirection: D2D1_SWEEP_DIRECTION_CLOCKWISE,
        arcSize: D2D1_ARC_SIZE_SMALL,
    });
    sink.AddQuadraticBezier(&D2D1_QUADRATIC_BEZIER_SEGMENT {
        point1: p2(0.0, -6.5 / 21.4),
        point2: left_pt,
    });
    sink.EndFigure(D2D1_FIGURE_END_CLOSED);
    sink.Close().ok()?;
    Some(geom.into())
}}

/// 预烘焙 OCR 图标的四角圆润取景扫描框路径（中心原点，总宽 12.8 x 高 11.6 DIP）
unsafe fn build_ocr_frame_geometry(factory: &ID2D1Factory1) -> Option<ID2D1PathGeometry> { unsafe {
    let hx = 6.4f32;
    let hy = 5.8f32;
    let arm = 3.2f32;
    let r = 1.6f32;
    let arc_sz = D2D_SIZE_F {
        width: r,
        height: r,
    };

    let geom = factory.CreatePathGeometry().ok()?;
    let sink = geom.Open().ok()?;

    // 左上角
    sink.BeginFigure(p2(-hx, -hy + arm), D2D1_FIGURE_BEGIN_HOLLOW);
    sink.AddLine(p2(-hx, -hy + r));
    sink.AddArc(&D2D1_ARC_SEGMENT {
        point: p2(-hx + r, -hy),
        size: arc_sz,
        rotationAngle: 0.0,
        sweepDirection: D2D1_SWEEP_DIRECTION_CLOCKWISE,
        arcSize: D2D1_ARC_SIZE_SMALL,
    });
    sink.AddLine(p2(-hx + arm, -hy));
    sink.EndFigure(D2D1_FIGURE_END_OPEN);

    // 右上角
    sink.BeginFigure(p2(hx - arm, -hy), D2D1_FIGURE_BEGIN_HOLLOW);
    sink.AddLine(p2(hx - r, -hy));
    sink.AddArc(&D2D1_ARC_SEGMENT {
        point: p2(hx, -hy + r),
        size: arc_sz,
        rotationAngle: 0.0,
        sweepDirection: D2D1_SWEEP_DIRECTION_CLOCKWISE,
        arcSize: D2D1_ARC_SIZE_SMALL,
    });
    sink.AddLine(p2(hx, -hy + arm));
    sink.EndFigure(D2D1_FIGURE_END_OPEN);

    // 右下角
    sink.BeginFigure(p2(hx, hy - arm), D2D1_FIGURE_BEGIN_HOLLOW);
    sink.AddLine(p2(hx, hy - r));
    sink.AddArc(&D2D1_ARC_SEGMENT {
        point: p2(hx - r, hy),
        size: arc_sz,
        rotationAngle: 0.0,
        sweepDirection: D2D1_SWEEP_DIRECTION_CLOCKWISE,
        arcSize: D2D1_ARC_SIZE_SMALL,
    });
    sink.AddLine(p2(hx - arm, hy));
    sink.EndFigure(D2D1_FIGURE_END_OPEN);

    // 左下角
    sink.BeginFigure(p2(-hx + arm, hy), D2D1_FIGURE_BEGIN_HOLLOW);
    sink.AddLine(p2(-hx + r, hy));
    sink.AddArc(&D2D1_ARC_SEGMENT {
        point: p2(-hx, hy - r),
        size: arc_sz,
        rotationAngle: 0.0,
        sweepDirection: D2D1_SWEEP_DIRECTION_CLOCKWISE,
        arcSize: D2D1_ARC_SIZE_SMALL,
    });
    sink.AddLine(p2(-hx, hy - arm));
    sink.EndFigure(D2D1_FIGURE_END_OPEN);

    sink.Close().ok()?;
    Some(geom.into())
}}

/// 预烘焙极简高辨识度打印机矢量路径（中心原点，总宽 12.8 x 高 12.0 DIP，致敬 Lucide printer 轮廓）
unsafe fn build_printer_icon_geometry(factory: &ID2D1Factory1) -> Option<ID2D1PathGeometry> { unsafe {
    let geom = factory.CreatePathGeometry().ok()?;
    let sink = geom.Open().ok()?;
    let body_r = 1.6f32;
    let body_arc = D2D_SIZE_F {
        width: body_r,
        height: body_r,
    };

    // 1. 顶部进纸盒（三边开放下接机身顶沿 y = -2.2）
    sink.BeginFigure(p2(-3.7, -2.2), D2D1_FIGURE_BEGIN_HOLLOW);
    sink.AddLine(p2(-3.7, -5.8));
    sink.AddLine(p2(3.7, -5.8));
    sink.AddLine(p2(3.7, -2.2));
    sink.EndFigure(D2D1_FIGURE_END_OPEN);

    // 2. 圆角主体机身（底边中央为出纸页留出干净缺口 -3.7..3.7）
    sink.BeginFigure(p2(-3.7, 3.2), D2D1_FIGURE_BEGIN_HOLLOW);
    sink.AddLine(p2(-6.4 + body_r, 3.2));
    sink.AddArc(&D2D1_ARC_SEGMENT {
        point: p2(-6.4, 3.2 - body_r),
        size: body_arc,
        rotationAngle: 0.0,
        sweepDirection: D2D1_SWEEP_DIRECTION_CLOCKWISE,
        arcSize: D2D1_ARC_SIZE_SMALL,
    });
    sink.AddLine(p2(-6.4, -2.2 + body_r));
    sink.AddArc(&D2D1_ARC_SEGMENT {
        point: p2(-6.4 + body_r, -2.2),
        size: body_arc,
        rotationAngle: 0.0,
        sweepDirection: D2D1_SWEEP_DIRECTION_CLOCKWISE,
        arcSize: D2D1_ARC_SIZE_SMALL,
    });
    sink.AddLine(p2(6.4 - body_r, -2.2));
    sink.AddArc(&D2D1_ARC_SEGMENT {
        point: p2(6.4, -2.2 + body_r),
        size: body_arc,
        rotationAngle: 0.0,
        sweepDirection: D2D1_SWEEP_DIRECTION_CLOCKWISE,
        arcSize: D2D1_ARC_SIZE_SMALL,
    });
    sink.AddLine(p2(6.4, 3.2 - body_r));
    sink.AddArc(&D2D1_ARC_SEGMENT {
        point: p2(6.4 - body_r, 3.2),
        size: body_arc,
        rotationAngle: 0.0,
        sweepDirection: D2D1_SWEEP_DIRECTION_CLOCKWISE,
        arcSize: D2D1_ARC_SIZE_SMALL,
    });
    sink.AddLine(p2(3.7, 3.2));
    sink.EndFigure(D2D1_FIGURE_END_OPEN);

    // 3. 底部出纸页（闭合精致矩形，横跨机身下口至 y = 5.9）
    sink.BeginFigure(p2(-3.7, 1.0), D2D1_FIGURE_BEGIN_HOLLOW);
    sink.AddLine(p2(3.7, 1.0));
    sink.AddLine(p2(3.7, 5.9));
    sink.AddLine(p2(-3.7, 5.9));
    sink.EndFigure(D2D1_FIGURE_END_CLOSED);

    sink.Close().ok()?;
    Some(geom.into())
}}

pub(super) unsafe fn build_static_geometries(factory: &ID2D1Factory1) -> StaticGeometries { unsafe {
    let play_tri_unit = build_polygon_geometry_with(
        factory,
        &[p2(-0.62, -0.84), p2(0.90, 0.0), p2(-0.62, 0.84)],
    );
    let crystal_cap_unit = build_unit_crystal_cap(factory);

    let make_wing = |dir: f32| {
        build_polygon_geometry_with(
            factory,
            &[
                p2(dir * 15.0, -6.2),
                p2(dir * 36.8, -6.2),
                p2(dir * 36.8, -14.8),
                p2(dir * 53.2, 0.0),
                p2(dir * 36.8, 14.8),
                p2(dir * 36.8, 6.2),
                p2(dir * 15.0, 6.2),
            ],
        )
    };
    let wing_left = make_wing(-1.0);
    let wing_right = make_wing(1.0);

    let r = 5.5f32;
    let oy = 1.5f32;
    let a0_ccw = 162.0f32.to_radians();
    let a0_cw = 18.0f32.to_radians();
    let a1 = 270.0f32.to_radians();
    let ed_y = oy + r * a1.sin();
    let rot_ccw_arc = build_arc_geometry_with(
        factory,
        p2(r * a0_ccw.cos(), oy + r * a0_ccw.sin()),
        p2(r * a1.cos(), ed_y),
        r,
        false,
        true,
    );
    let rot_ccw_head = build_polygon_geometry_with(
        factory,
        &[
            p2(-3.4, ed_y - 0.15),
            p2(1.2, ed_y - 3.6),
            p2(1.2, ed_y + 3.3),
        ],
    );
    let rot_cw_arc = build_arc_geometry_with(
        factory,
        p2(r * a0_cw.cos(), oy + r * a0_cw.sin()),
        p2(r * a1.cos(), ed_y),
        r,
        true,
        true,
    );
    let rot_cw_head = build_polygon_geometry_with(
        factory,
        &[
            p2(3.4, ed_y - 0.15),
            p2(-1.2, ed_y - 3.6),
            p2(-1.2, ed_y + 3.3),
        ],
    );

    let flip_h_left =
        build_polygon_geometry_with(factory, &[p2(-2.3, -5.0), p2(-7.8, 4.8), p2(-2.3, 4.8)]);
    let flip_h_right =
        build_polygon_geometry_with(factory, &[p2(2.3, -5.0), p2(7.8, 4.8), p2(2.3, 4.8)]);
    let flip_v_top =
        build_polygon_geometry_with(factory, &[p2(-5.2, -2.2), p2(5.0, -7.0), p2(5.0, -2.2)]);
    let flip_v_bot =
        build_polygon_geometry_with(factory, &[p2(-5.2, 2.2), p2(5.0, 7.0), p2(5.0, 2.2)]);
    let ocr_frame = build_ocr_frame_geometry(factory);
    let printer_icon = build_printer_icon_geometry(factory);

    StaticGeometries {
        play_tri_unit,
        crystal_cap_unit,
        wing_left,
        wing_right,
        rot_ccw_arc,
        rot_ccw_head,
        rot_cw_arc,
        rot_cw_head,
        flip_h_left,
        flip_h_right,
        flip_v_top,
        flip_v_bot,
        ocr_frame,
        printer_icon,
    }
}}

/// 极小图标 / 像素画（最大边 <= 128px）在精确整数倍放大（2x / 3x / 4x...）下采用邻近像素点对点渲染，
/// 杜绝 Favicon / 像素艺术被高阶滤波涂抹发虚；普通照片与非整数倍放大走 GPU HighQualityCubic 细腻平滑。
#[inline]
#[allow(dead_code)]
pub(crate) fn should_use_crisp_nearest_neighbor(
    img_w: f32,
    img_h: f32,
    zoom: f32,
    is_exact_1to1: bool,
    is_downsampled: bool,
) -> bool {
    if is_exact_1to1 {
        return true;
    }
    if is_downsampled {
        return false;
    }
    if zoom >= 4.0 {
        return true;
    }
    let is_small_icon = img_w.max(img_h) <= 128.0;
    let is_integer_upscale = zoom >= 1.98 && (zoom - zoom.round()).abs() < 0.02;
    is_small_icon && is_integer_upscale
}


//! 纯 CPU Windows DirectWrite + Direct2D Software 真实抗锯齿字形光栅化引擎 (`text_raster.rs`)。
//!
//! 彻底取代离线 5x7 点阵字模，1:1 同构于 Direct2D 预览引擎：
//! - 原生支持中文 / CJK / 日韩文 / 全角半角标点 / 粗体 / 斜体 / 下划线 / 自动换行 / 左中右多行对齐；
//! - 采用精确圆形欧氏距离场膨胀 + 离屏分层合成实现任意宽度平滑抗锯齿文字描边（0 斜角撕裂、半透明文字 0 描边内透）；
//! - 支持双层柔影、任意角度旋转（曲线文字逐字旋转）及精确字符前进宽测量 (`measure_char_advances`)；
//! - 采用 `D2D1_RENDER_TARGET_TYPE_SOFTWARE` + 32-bit DIB Section，零 GPU/驱动依赖，单测/无头环境 100% 稳定。

use std::cell::RefCell;
use std::mem::ManuallyDrop;

#[link(name = "ntdll")]
unsafe extern "system" {
    fn RtlDllShutdownInProgress() -> u8;
}

#[inline]
fn is_process_shutting_down() -> bool {
    unsafe { RtlDllShutdownInProgress() != 0 }
}

use t3k_graphics::{ImageBuf, PixelFormat, unpremultiply_bgra_pixel};
use windows::Foundation::Numerics::{Matrix3x2, Vector2};
use windows::Win32::Foundation::RECT;
use windows::Win32::Graphics::Direct2D::Common::{
    D2D_RECT_F, D2D1_ALPHA_MODE_PREMULTIPLIED, D2D1_COLOR_F, D2D1_PIXEL_FORMAT,
};
use windows::Win32::Graphics::Direct2D::{
    D2D1_DRAW_TEXT_OPTIONS_ENABLE_COLOR_FONT, D2D1_DRAW_TEXT_OPTIONS_NONE,
    D2D1_FACTORY_OPTIONS, D2D1_FACTORY_TYPE_SINGLE_THREADED, D2D1_FEATURE_LEVEL_DEFAULT,
    D2D1_RENDER_TARGET_PROPERTIES, D2D1_RENDER_TARGET_TYPE_SOFTWARE,
    D2D1_RENDER_TARGET_USAGE_GDI_COMPATIBLE, D2D1_TEXT_ANTIALIAS_MODE_GRAYSCALE,
    D2D1CreateFactory, ID2D1DCRenderTarget, ID2D1Factory, ID2D1RenderTarget,
};
use windows::Win32::Graphics::DirectWrite::{
    DWRITE_FACTORY_TYPE_SHARED, DWRITE_FONT_STRETCH_NORMAL, DWRITE_FONT_STYLE_ITALIC,
    DWRITE_FONT_STYLE_NORMAL, DWRITE_FONT_WEIGHT_BOLD, DWRITE_FONT_WEIGHT_NORMAL,
    DWRITE_PARAGRAPH_ALIGNMENT_CENTER, DWRITE_PARAGRAPH_ALIGNMENT_NEAR,
    DWRITE_TEXT_ALIGNMENT_CENTER, DWRITE_TEXT_ALIGNMENT_LEADING, DWRITE_TEXT_ALIGNMENT_TRAILING,
    DWRITE_TEXT_METRICS, DWRITE_TEXT_RANGE, DWRITE_WORD_WRAPPING_NO_WRAP,
    DWRITE_WORD_WRAPPING_WRAP, DWriteCreateFactory, IDWriteFactory, IDWriteTextFormat,
    IDWriteTextLayout,
};
use windows::Win32::Graphics::Dxgi::Common::DXGI_FORMAT_B8G8R8A8_UNORM;
use windows::Win32::Graphics::Gdi::{
    BI_RGB, BITMAPINFO, BITMAPINFOHEADER, CreateCompatibleDC, CreateDIBSection, DIB_RGB_COLORS,
    DeleteDC, DeleteObject, SelectObject,
};
use windows::core::{Interface, PCWSTR};

use crate::types::{MarkupColor, TextAlign};

/// 纯 CPU DirectWrite 字形光栅化样式描述符。
#[derive(Debug, Clone)]
pub struct TextRasterStyle {
    pub font_family: String,
    pub font_size: f32,
    pub bold: bool,
    pub italic: bool,
    pub underline: bool,
    pub align: TextAlign,
    pub color: MarkupColor,
    /// 若 `> 10.0` 则启用自动换行并以此作为最大行宽（物理像素）。
    pub max_width: f32,
    pub outline: bool,
    pub outline_color: MarkupColor,
    pub outline_thickness: f32,
    pub shadow: bool,
}

impl Default for TextRasterStyle {
    fn default() -> Self {
        Self {
            font_family: String::new(),
            font_size: 22.0,
            bold: false,
            italic: false,
            underline: false,
            align: TextAlign::Left,
            color: MarkupColor::WHITE,
            max_width: 0.0,
            outline: false,
            outline_color: MarkupColor::BLACK,
            outline_thickness: 2.0,
            shadow: false,
        }
    }
}

/// 文本排版真实测量结果（物理像素）。
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct TextLayoutMetrics {
    pub width: f32,
    pub height: f32,
    pub line_count: u32,
}

/// 仅缓存轻量的 `IDWriteFactory` 用于文本测量与排版；
/// `ID2D1Factory` / `ID2D1DCRenderTarget` 绝不常驻 TLS，改由光栅化栈上 RAII 严格逆序即用即释。
/// 进程进入 `LdrShutdownProcess` 卸载阶段时经 `RtlDllShutdownInProgress()` 自动跳过危险 COM `Release()`，
/// 彻底根治未显式清理调用方在进程退出期触发 `STATUS_INVALID_PARAMETER (0xC000000D)` 的崩溃。
struct ThreadDWriteContext {
    dwrite_factory: ManuallyDrop<IDWriteFactory>,
}

impl Drop for ThreadDWriteContext {
    fn drop(&mut self) {
        if !is_process_shutting_down() {
            unsafe {
                ManuallyDrop::drop(&mut self.dwrite_factory);
            }
        }
    }
}

/// 栈上按需软件 Direct2D 目标守卫：严格先释放子对象 `dc_rt`，再释放父工厂 `d2d_factory`。
struct ScopedSoftwareD2dTarget {
    dc_rt: ManuallyDrop<ID2D1DCRenderTarget>,
    d2d_factory: ManuallyDrop<ID2D1Factory>,
}

impl ScopedSoftwareD2dTarget {
    fn create() -> Option<Self> {
        unsafe {
            let d2d_factory: ID2D1Factory = D2D1CreateFactory(
                D2D1_FACTORY_TYPE_SINGLE_THREADED,
                Some(&D2D1_FACTORY_OPTIONS::default()),
            )
            .ok()?;
            let props = D2D1_RENDER_TARGET_PROPERTIES {
                r#type: D2D1_RENDER_TARGET_TYPE_SOFTWARE,
                pixelFormat: D2D1_PIXEL_FORMAT {
                    format: DXGI_FORMAT_B8G8R8A8_UNORM,
                    alphaMode: D2D1_ALPHA_MODE_PREMULTIPLIED,
                },
                dpiX: 96.0,
                dpiY: 96.0,
                usage: D2D1_RENDER_TARGET_USAGE_GDI_COMPATIBLE,
                minLevel: D2D1_FEATURE_LEVEL_DEFAULT,
            };
            let dc_rt = d2d_factory.CreateDCRenderTarget(&props).ok()?;
            Some(Self {
                dc_rt: ManuallyDrop::new(dc_rt),
                d2d_factory: ManuallyDrop::new(d2d_factory),
            })
        }
    }
}

impl Drop for ScopedSoftwareD2dTarget {
    fn drop(&mut self) {
        if !is_process_shutting_down() {
            unsafe {
                ManuallyDrop::drop(&mut self.dc_rt);
                ManuallyDrop::drop(&mut self.d2d_factory);
            }
        }
    }
}

thread_local! {
    static DWRITE_CTX: RefCell<Option<ThreadDWriteContext>> = const { RefCell::new(None) };
}

/// 显式清空当前线程的 DirectWrite TLS 缓存（宿主冷路径与进程正常退出前主动调用）。
pub fn clear_text_raster_tls_cache() {
    let _ = DWRITE_CTX.try_with(|cell| {
        if let Ok(mut slot) = cell.try_borrow_mut() {
            *slot = None;
        }
    });
}

fn with_dwrite_ctx<R>(f: impl FnOnce(&ThreadDWriteContext) -> Option<R>) -> Option<R> {
    DWRITE_CTX
        .try_with(|cell| {
            if cell.borrow().is_none() {
                let created = create_dwrite_context();
                *cell.borrow_mut() = created;
            }
            let guard = cell.borrow();
            let ctx = guard.as_ref()?;
            f(ctx)
        })
        .ok()
        .flatten()
}

fn create_dwrite_context() -> Option<ThreadDWriteContext> {
    unsafe {
        let dwrite_factory: IDWriteFactory =
            DWriteCreateFactory(DWRITE_FACTORY_TYPE_SHARED).ok()?;
        Some(ThreadDWriteContext {
            dwrite_factory: ManuallyDrop::new(dwrite_factory),
        })
    }
}

fn to_wide_null(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

fn resolve_font_family(raw: &str) -> &str {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        "Microsoft YaHei UI"
    } else {
        trimmed
    }
}

fn create_text_format(
    dw: &IDWriteFactory,
    style: &TextRasterStyle,
    center_para: bool,
) -> Option<IDWriteTextFormat> {
    let fam_w = to_wide_null(resolve_font_family(&style.font_family));
    let loc_w = to_wide_null("zh-CN");
    let weight = if style.bold {
        DWRITE_FONT_WEIGHT_BOLD
    } else {
        DWRITE_FONT_WEIGHT_NORMAL
    };
    let fstyle = if style.italic {
        DWRITE_FONT_STYLE_ITALIC
    } else {
        DWRITE_FONT_STYLE_NORMAL
    };
    unsafe {
        let fmt = dw
            .CreateTextFormat(
                PCWSTR(fam_w.as_ptr()),
                None,
                weight,
                fstyle,
                DWRITE_FONT_STRETCH_NORMAL,
                style.font_size.clamp(6.0, 256.0),
                PCWSTR(loc_w.as_ptr()),
            )
            .ok()?;
        let _ = fmt.SetWordWrapping(if style.max_width > 10.0 {
            DWRITE_WORD_WRAPPING_WRAP
        } else {
            DWRITE_WORD_WRAPPING_NO_WRAP
        });
        let _ = fmt.SetTextAlignment(match style.align {
            TextAlign::Left => DWRITE_TEXT_ALIGNMENT_LEADING,
            TextAlign::Center => DWRITE_TEXT_ALIGNMENT_CENTER,
            TextAlign::Right => DWRITE_TEXT_ALIGNMENT_TRAILING,
        });
        let _ = fmt.SetParagraphAlignment(if center_para {
            DWRITE_PARAGRAPH_ALIGNMENT_CENTER
        } else {
            DWRITE_PARAGRAPH_ALIGNMENT_NEAR
        });
        Some(fmt)
    }
}

fn create_text_layout(
    dw: &IDWriteFactory,
    text: &str,
    style: &TextRasterStyle,
    max_w: f32,
    max_h: f32,
    center_para: bool,
) -> Option<IDWriteTextLayout> {
    let fmt = create_text_format(dw, style, center_para)?;
    let wide: Vec<u16> = text.encode_utf16().collect();
    unsafe {
        let layout = dw
            .CreateTextLayout(&wide, &fmt, max_w.max(8.0), max_h.max(8.0))
            .ok()?;
        if style.underline && !wide.is_empty() {
            let _ = layout.SetUnderline(
                true,
                DWRITE_TEXT_RANGE {
                    startPosition: 0,
                    length: wide.len() as u32,
                },
            );
        }
        Some(layout)
    }
}

/// 精确测量文本排版真实尺寸（支持中文/CJK/标点/粗斜体/自动换行）。
pub fn measure_text_layout(text: &str, style: &TextRasterStyle) -> TextLayoutMetrics {
    if text.is_empty() {
        return TextLayoutMetrics {
            width: 0.0,
            height: style.font_size.max(8.0) * 1.25,
            line_count: 1,
        };
    }
    with_dwrite_ctx(|ctx| {
        let max_w = if style.max_width > 10.0 {
            style.max_width
        } else {
            8192.0
        };
        let layout = create_text_layout(&ctx.dwrite_factory, text, style, max_w, 8192.0, false)?;
        let mut tm = DWRITE_TEXT_METRICS::default();
        unsafe { layout.GetMetrics(&mut tm).ok()? };
        Some(TextLayoutMetrics {
            width: tm.widthIncludingTrailingWhitespace.max(tm.width),
            height: tm.height.max(style.font_size * 1.1),
            line_count: tm.lineCount.max(1),
        })
    })
    .unwrap_or_else(|| TextLayoutMetrics {
        width: text.chars().count() as f32 * style.font_size * 0.65,
        height: style.font_size * 1.3,
        line_count: text.lines().count().max(1) as u32,
    })
}

/// 精确测量每个字符的前进宽度（用于曲线文字 `CurvedText` 零重叠等距排布）。
pub fn measure_char_advances(chars: &[char], style: &TextRasterStyle) -> Vec<f32> {
    if chars.is_empty() {
        return Vec::new();
    }
    let mut single_style = style.clone();
    single_style.max_width = 0.0;
    single_style.align = TextAlign::Left;
    with_dwrite_ctx(|ctx| {
        let fmt = create_text_format(&ctx.dwrite_factory, &single_style, false)?;
        let mut out = Vec::with_capacity(chars.len());
        let mut u16_buf = [0u16; 2];
        for &ch in chars {
            let slice = ch.encode_utf16(&mut u16_buf);
            let adv = unsafe {
                ctx.dwrite_factory
                    .CreateTextLayout(slice, &fmt, 1024.0, 1024.0)
                    .ok()
                    .and_then(|layout| {
                        let mut tm = DWRITE_TEXT_METRICS::default();
                        layout.GetMetrics(&mut tm).ok()?;
                        Some(tm.widthIncludingTrailingWhitespace.max(tm.width))
                    })
            }
            .unwrap_or(style.font_size * 0.6)
            .max(style.font_size * 0.28);
            out.push(adv);
        }
        Some(out)
    })
    .unwrap_or_else(|| {
        chars
            .iter()
            .map(|&ch| {
                if ch.is_ascii() {
                    style.font_size * 0.58
                } else {
                    style.font_size * 0.98
                }
            })
            .collect()
    })
}

/// 将 `IDWriteTextLayout` 以纯白抗锯齿 Alpha 蒙版光栅化为单通道 `u8` 数组 (`w * h`)。
#[allow(clippy::too_many_arguments)]
fn rasterize_layout_alpha_mask(
    _ctx: &ThreadDWriteContext,
    layout: &IDWriteTextLayout,
    width: u32,
    height: u32,
    draw_x: f32,
    draw_y: f32,
    rotation_deg: f32,
    rot_cx: f32,
    rot_cy: f32,
) -> Option<Vec<u8>> {
    if width == 0 || height == 0 || width > 4096 || height > 4096 {
        return None;
    }
    let d2d_target = ScopedSoftwareD2dTarget::create()?;
    unsafe {
        let mem_dc = CreateCompatibleDC(None);
        if mem_dc.is_invalid() {
            return None;
        }
        let bmi = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER {
                biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: width as i32,
                biHeight: -(height as i32),
                biPlanes: 1,
                biBitCount: 32,
                biCompression: BI_RGB.0,
                ..Default::default()
            },
            ..Default::default()
        };
        let mut bits = std::ptr::null_mut();
        let Ok(dib) = CreateDIBSection(Some(mem_dc), &bmi, DIB_RGB_COLORS, &mut bits, None, 0)
        else {
            let _ = DeleteDC(mem_dc);
            return None;
        };
        if bits.is_null() {
            let _ = DeleteObject(dib.into());
            let _ = DeleteDC(mem_dc);
            return None;
        }
        let old_obj = SelectObject(mem_dc, dib.into());
        let bind_rc = RECT {
            left: 0,
            top: 0,
            right: width as i32,
            bottom: height as i32,
        };
        let mut mask_out = None;
        if d2d_target.dc_rt.BindDC(mem_dc, &bind_rc).is_ok()
            && let Ok(rt) = d2d_target.dc_rt.cast::<ID2D1RenderTarget>()
        {
            let white_c = D2D1_COLOR_F {
                r: 1.0,
                g: 1.0,
                b: 1.0,
                a: 1.0,
            };
            let clear_c = D2D1_COLOR_F {
                r: 0.0,
                g: 0.0,
                b: 0.0,
                a: 0.0,
            };
            if let Ok(brush) = rt.CreateSolidColorBrush(&white_c, None) {
                rt.BeginDraw();
                rt.SetTextAntialiasMode(D2D1_TEXT_ANTIALIAS_MODE_GRAYSCALE);
                rt.Clear(Some(&clear_c));
                let tf = if rotation_deg.abs() > 0.05 {
                    let (s, c) = rotation_deg.to_radians().sin_cos();
                    Matrix3x2 {
                        m11: c,
                        m12: s,
                        m21: -s,
                        m22: c,
                        m31: rot_cx - rot_cx * c + rot_cy * s,
                        m32: rot_cy - rot_cx * s - rot_cy * c,
                    }
                } else {
                    Matrix3x2 {
                        m11: 1.0,
                        m12: 0.0,
                        m21: 0.0,
                        m22: 1.0,
                        m31: 0.0,
                        m32: 0.0,
                    }
                };
                rt.SetTransform(&tf);
                rt.DrawTextLayout(
                    Vector2 {
                        x: draw_x,
                        y: draw_y,
                    },
                    layout,
                    &brush,
                    D2D1_DRAW_TEXT_OPTIONS_NONE,
                );
                rt.SetTransform(&Matrix3x2 {
                    m11: 1.0,
                    m12: 0.0,
                    m21: 0.0,
                    m22: 1.0,
                    m31: 0.0,
                    m32: 0.0,
                });
                if rt.EndDraw(None, None).is_ok() {
                    let px_count = (width as usize) * (height as usize);
                    let raw = std::slice::from_raw_parts(bits as *const u8, px_count * 4);
                    let mut alpha = vec![0u8; px_count];
                    for i in 0..px_count {
                        // 预乘白字：Alpha 通道即为精确抗锯齿覆盖率；同时取 max(R, G, B, A) 兼容驱动差异
                        let a = raw[i * 4 + 3];
                        let r = raw[i * 4 + 2];
                        alpha[i] = a.max(r);
                    }
                    mask_out = Some(alpha);
                }
            }
        }
        let _ = SelectObject(mem_dc, old_obj);
        let _ = DeleteObject(dib.into());
        let _ = DeleteDC(mem_dc);
        drop(d2d_target);
        mask_out
    }
}

/// 对单通道 Alpha 蒙版执行精确圆形欧氏距离亚像素膨胀（用于任意宽度的零撕裂平滑文字描边）。
fn dilate_alpha_disk(alpha: &[u8], w: usize, h: usize, radius: f32) -> Vec<u8> {
    if radius <= 0.1 || w == 0 || h == 0 {
        return alpha.to_vec();
    }
    let r_clamped = radius.clamp(0.5, 16.0);
    let r_ceil = r_clamped.ceil() as i32;
    let mut offsets: Vec<(i32, i32, f32)> = Vec::new();
    for dy in -r_ceil..=r_ceil {
        for dx in -r_ceil..=r_ceil {
            let d = (dx as f32).hypot(dy as f32);
            if d <= r_clamped + 0.5 {
                let weight = (r_clamped + 0.5 - d).clamp(0.0, 1.0);
                if weight > 0.02 {
                    offsets.push((dx, dy, weight));
                }
            }
        }
    }

    let mut out = vec![0u8; w * h];
    let wi = w as i32;
    let hi = h as i32;
    for y in 0..hi {
        let row_base = (y as usize) * w;
        for x in 0..wi {
            let mut max_v = alpha[row_base + x as usize] as f32;
            if max_v >= 254.5 {
                out[row_base + x as usize] = 255;
                continue;
            }
            for &(dx, dy, weight) in &offsets {
                let sx = x + dx;
                let sy = y + dy;
                if sx >= 0 && sx < wi && sy >= 0 && sy < hi {
                    let v = alpha[(sy as usize) * w + sx as usize] as f32 * weight;
                    if v > max_v {
                        max_v = v;
                        if max_v >= 254.5 {
                            break;
                        }
                    }
                }
            }
            out[row_base + x as usize] = max_v.round().clamp(0.0, 255.0) as u8;
        }
    }
    out
}

#[inline]
fn composite_premul_over_straight_bgra(
    dst: &mut [u8],
    src_r: u8,
    src_g: u8,
    src_b: u8,
    src_alpha_01: f32,
) {
    let sa = src_alpha_01.clamp(0.0, 1.0);
    if sa <= 1e-4 {
        return;
    }
    let da = dst[3] as f32 / 255.0;
    let out_a = sa + da * (1.0 - sa);
    if out_a <= 1e-5 {
        return;
    }
    let k_src = sa / out_a;
    let k_dst = (da * (1.0 - sa)) / out_a;
    dst[0] = (src_b as f32 * k_src + dst[0] as f32 * k_dst)
        .round()
        .clamp(0.0, 255.0) as u8;
    dst[1] = (src_g as f32 * k_src + dst[1] as f32 * k_dst)
        .round()
        .clamp(0.0, 255.0) as u8;
    dst[2] = (src_r as f32 * k_src + dst[2] as f32 * k_dst)
        .round()
        .clamp(0.0, 255.0) as u8;
    dst[3] = (out_a * 255.0).round().clamp(0.0, 255.0) as u8;
}

/// 将文字以真实 DirectWrite 字形（含描边、双层柔影、自动换行、多行对齐与旋转）合成到 `canvas`。
#[allow(clippy::too_many_arguments)]
pub fn draw_text_onto_canvas(
    canvas: &mut ImageBuf,
    origin_x: f32,
    origin_y: f32,
    box_width: f32,
    box_height: f32,
    text: &str,
    style: &TextRasterStyle,
    rotation_deg: f32,
    rot_center_world: Option<(f32, f32)>,
) {
    if text.is_empty() || style.color.a == 0 {
        return;
    }
    let cw = canvas.width() as i32;
    let ch = canvas.height() as i32;
    if cw <= 0 || ch <= 0 {
        return;
    }

    let layout_w = if style.max_width > 10.0 {
        style.max_width
    } else {
        box_width.max(style.font_size * 2.0)
    };
    let layout_h = box_height.max(style.font_size * 1.5);
    let metrics = measure_text_layout(text, style);
    let eff_w = layout_w.max(metrics.width).ceil();
    let eff_h = layout_h.max(metrics.height).ceil();

    let outline_r = if style.outline {
        style.outline_thickness.clamp(0.5, 12.0)
    } else {
        0.0
    };
    let shadow_pad = if style.shadow { 6.0f32 } else { 0.0 };
    let rot_extra = if rotation_deg.abs() > 0.05 {
        (eff_w.hypot(eff_h) * 0.5 + 8.0).ceil()
    } else {
        0.0
    };
    let pad = (outline_r + shadow_pad + style.font_size * 0.35 + 8.0 + rot_extra).ceil() as i32;

    let roi_x0 = (origin_x.floor() as i32 - pad).max(0);
    let roi_y0 = (origin_y.floor() as i32 - pad).max(0);
    let roi_x1 = ((origin_x + eff_w).ceil() as i32 + pad).min(cw);
    let roi_y1 = ((origin_y + eff_h).ceil() as i32 + pad).min(ch);
    if roi_x0 >= roi_x1 || roi_y0 >= roi_y1 {
        return;
    }
    let rw = (roi_x1 - roi_x0) as u32;
    let rh = (roi_y1 - roi_y0) as u32;

    let draw_x = origin_x - roi_x0 as f32;
    let draw_y = origin_y - roi_y0 as f32;
    let (rcx, rcy) = match rot_center_world {
        Some((wx, wy)) => (wx - roi_x0 as f32, wy - roi_y0 as f32),
        None => (draw_x + eff_w * 0.5, draw_y + eff_h * 0.5),
    };

    let Some(glyph_alpha) = with_dwrite_ctx(|ctx| {
        let layout =
            create_text_layout(&ctx.dwrite_factory, text, style, eff_w, eff_h * 2.0, false)?;
        rasterize_layout_alpha_mask(ctx, &layout, rw, rh, draw_x, draw_y, rotation_deg, rcx, rcy)
    }) else {
        return;
    };

    let rw_u = rw as usize;
    let rh_u = rh as usize;
    let outline_alpha = if style.outline && outline_r > 0.1 {
        Some(dilate_alpha_disk(&glyph_alpha, rw_u, rh_u, outline_r))
    } else {
        None
    };

    // 合成顺序：1) 柔和投影 -> 2) 离屏不透明描边+字形主体按 master_alpha 统一覆盖（半透明文字零描边内透！）
    let master_a = style.color.a as f32 / 255.0;
    let mut bgra = canvas.convert_to(PixelFormat::Bgra8Straight);

    if style.shadow {
        let src_mask = outline_alpha.as_deref().unwrap_or(&glyph_alpha);
        for &(dx, dy, sh_peak) in &[(2i32, 3i32, 0.28f32), (1i32, 2i32, 0.34f32)] {
            for ly in 0..rh_u {
                let sy = ly as i32 - dy;
                if sy < 0 || sy >= rh as i32 {
                    continue;
                }
                let srow = (sy as usize) * rw_u;
                let gy = (roi_y0 + ly as i32) as u32;
                let drow = bgra.row_mut(gy);
                for lx in 0..rw_u {
                    let sx = lx as i32 - dx;
                    if sx < 0 || sx >= rw as i32 {
                        continue;
                    }
                    let cov = src_mask[srow + sx as usize];
                    if cov == 0 {
                        continue;
                    }
                    let sa = (cov as f32 / 255.0) * sh_peak * master_a;
                    let doff = (roi_x0 as usize + lx) * 4;
                    composite_premul_over_straight_bgra(&mut drow[doff..doff + 4], 15, 23, 42, sa);
                }
            }
        }
    }

    let out_c = style.outline_color;
    let out_a_scale = if out_c.a > 0 {
        out_c.a as f32 / 255.0
    } else {
        1.0
    };
    let fg_c = style.color;

    for ly in 0..rh_u {
        let row_off = ly * rw_u;
        let gy = (roi_y0 + ly as i32) as u32;
        let drow = bgra.row_mut(gy);
        for lx in 0..rw_u {
            let ga = glyph_alpha[row_off + lx] as f32 / 255.0;
            let oa = outline_alpha
                .as_ref()
                .map_or(0.0, |m| m[row_off + lx] as f32 / 255.0 * out_a_scale);
            if ga <= 1e-4 && oa <= 1e-4 {
                continue;
            }
            // 先在离屏不透明层混合「底描边 + 顶字形」，再整体乘 master_a 叠到底图，杜绝半透明字形内透描边色
            let combined_a = ga + oa * (1.0 - ga);
            if combined_a <= 1e-4 {
                continue;
            }
            let k_fg = ga / combined_a;
            let k_out = (oa * (1.0 - ga)) / combined_a;
            let mr = (fg_c.r as f32 * k_fg + out_c.r as f32 * k_out)
                .round()
                .clamp(0.0, 255.0) as u8;
            let mg = (fg_c.g as f32 * k_fg + out_c.g as f32 * k_out)
                .round()
                .clamp(0.0, 255.0) as u8;
            let mb = (fg_c.b as f32 * k_fg + out_c.b as f32 * k_out)
                .round()
                .clamp(0.0, 255.0) as u8;
            let doff = (roi_x0 as usize + lx) * 4;
            composite_premul_over_straight_bgra(
                &mut drow[doff..doff + 4],
                mr,
                mg,
                mb,
                combined_a * master_a,
            );
        }
    }

    *canvas = if canvas.format() == PixelFormat::Bgra8Straight {
        bgra
    } else {
        bgra.convert_to(canvas.format())
    };
}

/// 以 `(cx, cy)` 为视觉中心绘制居中单行/短文本（用于序号徽章、放大镜倍率角标、水印角标等）。
#[allow(clippy::too_many_arguments)]
pub fn draw_centered_text_onto_canvas(
    canvas: &mut ImageBuf,
    cx: f32,
    cy: f32,
    box_w: f32,
    box_h: f32,
    text: &str,
    style: &TextRasterStyle,
    rotation_deg: f32,
) {
    if text.is_empty() || style.color.a == 0 {
        return;
    }
    let mut centered_style = style.clone();
    centered_style.align = TextAlign::Center;
    centered_style.max_width = 0.0;

    let cw = canvas.width() as i32;
    let ch = canvas.height() as i32;
    if cw <= 0 || ch <= 0 {
        return;
    }

    let outline_r = if centered_style.outline {
        centered_style.outline_thickness.clamp(0.5, 12.0)
    } else {
        0.0
    };
    let bw = box_w.max(centered_style.font_size * 1.4).ceil();
    let bh = box_h.max(centered_style.font_size * 1.4).ceil();
    let pad = (outline_r + centered_style.font_size * 0.5 + 8.0 + if rotation_deg.abs() > 0.05 {
        bw.hypot(bh) * 0.5
    } else {
        0.0
    })
    .ceil() as i32;

    let roi_x0 = ((cx - bw * 0.5).floor() as i32 - pad).max(0);
    let roi_y0 = ((cy - bh * 0.5).floor() as i32 - pad).max(0);
    let roi_x1 = ((cx + bw * 0.5).ceil() as i32 + pad).min(cw);
    let roi_y1 = ((cy + bh * 0.5).ceil() as i32 + pad).min(ch);
    if roi_x0 >= roi_x1 || roi_y0 >= roi_y1 {
        return;
    }
    let rw = (roi_x1 - roi_x0) as u32;
    let rh = (roi_y1 - roi_y0) as u32;
    let local_cx = cx - roi_x0 as f32;
    let local_cy = cy - roi_y0 as f32;
    let draw_x = local_cx - bw * 0.5;
    let draw_y = local_cy - bh * 0.5;

    let Some(glyph_alpha) = with_dwrite_ctx(|ctx| {
        let layout =
            create_text_layout(&ctx.dwrite_factory, text, &centered_style, bw, bh, true)?;
        rasterize_layout_alpha_mask(
            ctx,
            &layout,
            rw,
            rh,
            draw_x,
            draw_y,
            rotation_deg,
            local_cx,
            local_cy,
        )
    }) else {
        return;
    };

    let rw_u = rw as usize;
    let rh_u = rh as usize;
    let outline_alpha = if centered_style.outline && outline_r > 0.1 {
        Some(dilate_alpha_disk(&glyph_alpha, rw_u, rh_u, outline_r))
    } else {
        None
    };

    let master_a = centered_style.color.a as f32 / 255.0;
    let out_c = centered_style.outline_color;
    let out_a_scale = if out_c.a > 0 {
        out_c.a as f32 / 255.0
    } else {
        1.0
    };
    let fg_c = centered_style.color;
    let mut bgra = canvas.convert_to(PixelFormat::Bgra8Straight);

    if centered_style.shadow {
        let src_mask = outline_alpha.as_deref().unwrap_or(&glyph_alpha);
        for ly in 0..rh_u {
            let sy = ly as i32 - 2;
            if sy < 0 || sy >= rh as i32 {
                continue;
            }
            let srow = (sy as usize) * rw_u;
            let gy = (roi_y0 + ly as i32) as u32;
            let drow = bgra.row_mut(gy);
            for lx in 0..rw_u {
                let sx = lx as i32 - 1;
                if sx < 0 || sx >= rw as i32 {
                    continue;
                }
                let cov = src_mask[srow + sx as usize];
                if cov == 0 {
                    continue;
                }
                let sa = (cov as f32 / 255.0) * 0.34 * master_a;
                let doff = (roi_x0 as usize + lx) * 4;
                composite_premul_over_straight_bgra(&mut drow[doff..doff + 4], 15, 23, 42, sa);
            }
        }
    }

    for ly in 0..rh_u {
        let row_off = ly * rw_u;
        let gy = (roi_y0 + ly as i32) as u32;
        let drow = bgra.row_mut(gy);
        for lx in 0..rw_u {
            let ga = glyph_alpha[row_off + lx] as f32 / 255.0;
            let oa = outline_alpha
                .as_ref()
                .map_or(0.0, |m| m[row_off + lx] as f32 / 255.0 * out_a_scale);
            if ga <= 1e-4 && oa <= 1e-4 {
                continue;
            }
            let combined_a = ga + oa * (1.0 - ga);
            if combined_a <= 1e-4 {
                continue;
            }
            let k_fg = ga / combined_a;
            let k_out = (oa * (1.0 - ga)) / combined_a;
            let mr = (fg_c.r as f32 * k_fg + out_c.r as f32 * k_out)
                .round()
                .clamp(0.0, 255.0) as u8;
            let mg = (fg_c.g as f32 * k_fg + out_c.g as f32 * k_out)
                .round()
                .clamp(0.0, 255.0) as u8;
            let mb = (fg_c.b as f32 * k_fg + out_c.b as f32 * k_out)
                .round()
                .clamp(0.0, 255.0) as u8;
            let doff = (roi_x0 as usize + lx) * 4;
            composite_premul_over_straight_bgra(
                &mut drow[doff..doff + 4],
                mr,
                mg,
                mb,
                combined_a * master_a,
            );
        }
    }

    *canvas = if canvas.format() == PixelFormat::Bgra8Straight {
        bgra
    } else {
        bgra.convert_to(canvas.format())
    };
}

/// 将单行/多行文本直接以指定角度光栅化为单通道 Alpha 蒙版瓦片（供斜向平铺合规水印高效复刻使用）。
pub fn rasterize_text_alpha_tile(
    text: &str,
    style: &TextRasterStyle,
    angle_deg: f32,
) -> Option<(u32, u32, Vec<u8>)> {
    if text.is_empty() {
        return None;
    }
    let m = measure_text_layout(text, style);
    let tw = m.width.ceil().max(16.0);
    let th = m.height.ceil().max(style.font_size * 1.2);
    let rad = angle_deg.to_radians();
    let (s, c) = (rad.sin().abs(), rad.cos().abs());
    let rot_w = (tw * c + th * s).ceil() as u32 + 12;
    let rot_h = (tw * s + th * c).ceil() as u32 + 12;
    let cx = rot_w as f32 * 0.5;
    let cy = rot_h as f32 * 0.5;

    let alpha = with_dwrite_ctx(|ctx| {
        let layout = create_text_layout(&ctx.dwrite_factory, text, style, tw + 4.0, th + 4.0, false)?;
        rasterize_layout_alpha_mask(
            ctx,
            &layout,
            rot_w,
            rot_h,
            cx - tw * 0.5,
            cy - th * 0.5,
            angle_deg,
            cx,
            cy,
        )
    })?;
    Some((rot_w, rot_h, alpha))
}

#[allow(dead_code)]
fn _keep_imports_used() {
    let _ = (
        D2D1_DRAW_TEXT_OPTIONS_ENABLE_COLOR_FONT,
        D2D_RECT_F::default(),
        unpremultiply_bgra_pixel([0, 0, 0, 0]),
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn clear_text_raster_tls_cache_is_idempotent_and_rebuilds_cleanly() {
        let style = TextRasterStyle {
            font_size: 20.0,
            ..Default::default()
        };
        let (w1, h1, alpha1) =
            rasterize_text_alpha_tile("Tools3000 清晰渲染", &style, 0.0).expect("first raster");
        assert!(w1 > 16 && h1 > 12);
        assert!(alpha1.iter().any(|&a| a > 128), "中文与英文光栅化必须产出有效非零 Alpha");

        // 连续多次显式清空 TLS 缓存必须幂等无崩溃
        clear_text_raster_tls_cache();
        clear_text_raster_tls_cache();

        // 清空后再次光栅化可无缝按需重建 IDWriteFactory，且退出测试进程时不显式清理也不应触发 0xC000000D
        let (w2, h2, alpha2) =
            rasterize_text_alpha_tile("Tools3000 清晰渲染", &style, 0.0).expect("rebuild raster");
        assert_eq!((w1, h1), (w2, h2));
        assert_eq!(alpha1.len(), alpha2.len());
        assert!(alpha2.iter().any(|&a| a > 128));
    }
}

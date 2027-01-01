#![allow(dead_code)]
//! Phase 4 原生浮层共享渲染、排版、DPI、RTL 与工作区几何原语 (`overlays/shared_ui.rs`)。
//!
//! 职责边界（供 M1 / M2 / M3 / M4 统一只读复用，杜绝重复实现）：
//! 1. **DPI / 缩放单一事实源**：`overlay_effective_scale` 严格委托 `native_win::compute_effective_ui_scale`；
//! 2. **16 语种 & RTL DirectWrite 排版**：`overlay_text_format` 强制 `>= 11.8px`、`weight >= Medium(500)`、
//!    行高 `>= 1.4`（折行多行态）、BCP-47 locale 与 `ar-SA` `DWRITE_READING_DIRECTION_RIGHT_TO_LEFT`；
//! 3. **5 档材质微晶胶囊 / 窗卡**：消费 `OverlayThemeHub` (`Solid` / `Warm` / `Mica` / `MicaAlt` / `Acrylic`)、
//!    明暗主题自适应、多层柔阴影、轻磨砂折射背板、顶部高光镜面棱线与 WCAG AAA (`>= 7.0:1`) 实底降级；
//! 4. **纯矢量按钮胶囊 & 多屏负坐标安全定位**：`draw_icon_pill_button_d2d`（`VectorIconId` + `rtl_x` 镜像）
//!    与 `clamp_popup_rect_to_work_area`（支持负坐标副屏与边缘自动翻转）。

use std::mem::size_of;

use t3k_graphics::{
    ColorF, D2dTypeExt, FloatingOverlayStyle, GlassBackdropContext, PointF, RectF, RectI, SizeF,
    SurfaceMaterial, ThemePalette, Vector2Ext, VectorIconId, Win32RectExt,
    compute_backdrop_brush_transform, ensure_accessible_accent_text, rect_from_win32,
    should_use_frosted_backdrop, size_from_d2d, wcag_contrast_ratio,
};
use t3k_system::VisualThemeSnapshot;
use windows::Win32::Foundation::{HWND, POINT};
use windows::Win32::Graphics::Direct2D::Common::D2D1_GRADIENT_STOP;
use windows::Win32::Graphics::Direct2D::{
    D2D1_ANTIALIAS_MODE_PER_PRIMITIVE, D2D1_BITMAP_BRUSH_PROPERTIES,
    D2D1_BITMAP_INTERPOLATION_MODE_LINEAR, D2D1_BRUSH_PROPERTIES, D2D1_DRAW_TEXT_OPTIONS_CLIP,
    D2D1_ELLIPSE, D2D1_EXTEND_MODE_CLAMP, D2D1_GAMMA_2_2,
    D2D1_LINEAR_GRADIENT_BRUSH_PROPERTIES, D2D1_ROUNDED_RECT, ID2D1RenderTarget,
    ID2D1SolidColorBrush,
};
use windows::Win32::Graphics::DirectWrite::{
    DWRITE_FONT_STRETCH_NORMAL, DWRITE_FONT_STYLE_NORMAL, DWRITE_FONT_WEIGHT_BOLD,
    DWRITE_FONT_WEIGHT_MEDIUM, DWRITE_FONT_WEIGHT_SEMI_BOLD, DWRITE_LINE_SPACING_METHOD_UNIFORM,
    DWRITE_MEASURING_MODE_NATURAL, DWRITE_PARAGRAPH_ALIGNMENT_CENTER,
    DWRITE_PARAGRAPH_ALIGNMENT_FAR, DWRITE_PARAGRAPH_ALIGNMENT_NEAR,
    DWRITE_READING_DIRECTION_RIGHT_TO_LEFT, DWRITE_TEXT_ALIGNMENT_CENTER,
    DWRITE_TEXT_ALIGNMENT_LEADING, DWRITE_TEXT_ALIGNMENT_TRAILING, DWRITE_TEXT_METRICS,
    DWRITE_TRIMMING, DWRITE_TRIMMING_GRANULARITY_CHARACTER, DWRITE_WORD_WRAPPING_NO_WRAP,
    DWRITE_WORD_WRAPPING_WRAP, IDWriteFactory, IDWriteTextFormat, IDWriteTextLayout,
};
use windows::Win32::Graphics::Gdi::{
    GetMonitorInfoW, MONITOR_DEFAULTTONEAREST, MONITORINFO, MonitorFromPoint, MonitorFromRect,
};
use windows::core::PCWSTR;
use windows_numerics::Vector2;

use crate::native_win::{
    color_to_d2d, compute_effective_ui_scale, compute_effective_ui_scale_for_point,
    query_primary_work_area, rect_f_to_d2d, render_vector_icon_d2d, to_wide_null,
};
use crate::overlay_i18n::OverlayI18n;
use crate::render::d2d::{SharedGraphics, TextAlign, TextParaAlign, TextWeight, rounded_rect};
use crate::theme_sync::{MIN_ACCESSIBLE_FONT_PX, OverlayThemeHub, to_graphics_material};

/// 多行文本最小行高倍率（工程规范 §3.2：`>= 1.4`）。
pub const MIN_ACCESSIBLE_LINE_HEIGHT_RATIO: f32 = 1.4;
/// 常规文本 WCAG AA+ 强调保底，高对比度态强制 `>= 7.0:1`。
pub const WCAG_AAA_RATIO: f32 = 7.0;
const ACCESSIBLE_NORMAL_RATIO: f32 = 4.5;

struct ShadowLayerSpec {
    dx: f32,
    dy: f32,
    expand: f32,
    alpha: f32,
}

const CAPSULE_AMBIENT_SHADOW: [ShadowLayerSpec; 3] = [
    ShadowLayerSpec { dx: 0.0, dy: 4.0, expand: 3.5, alpha: 0.032 },
    ShadowLayerSpec { dx: 0.0, dy: 8.0, expand: 8.0, alpha: 0.022 },
    ShadowLayerSpec { dx: 0.0, dy: 13.0, expand: 14.0, alpha: 0.012 },
];

const CAPSULE_KEY_SHADOW: [ShadowLayerSpec; 2] = [
    ShadowLayerSpec { dx: 0.0, dy: 1.0, expand: 0.5, alpha: 0.055 },
    ShadowLayerSpec { dx: 0.0, dy: 2.4, expand: 1.6, alpha: 0.038 },
];

const CARD_AMBIENT_SHADOW: [ShadowLayerSpec; 4] = [
    ShadowLayerSpec { dx: 0.0, dy: 4.5, expand: 4.2, alpha: 0.028 },
    ShadowLayerSpec { dx: 0.0, dy: 8.0, expand: 8.8, alpha: 0.020 },
    ShadowLayerSpec { dx: 0.0, dy: 12.0, expand: 14.0, alpha: 0.013 },
    ShadowLayerSpec { dx: 0.0, dy: 16.0, expand: 20.0, alpha: 0.007 },
];

// ── 1. DPI 与系统主题/工作区探测 SSOT ──────────────────────────────────────────

/// 严格委托 `native_win::compute_effective_ui_scale`（全仓唯一 DPI/缩放真源）。
#[inline]
pub fn overlay_effective_scale(hwnd: Option<HWND>) -> f32 {
    compute_effective_ui_scale(hwnd)
}

/// 按物理桌面坐标点查询所属显示器有效 UI 缩放。
#[inline]
pub fn overlay_effective_scale_for_point(pt: (i32, i32)) -> f32 {
    compute_effective_ui_scale_for_point(pt)
}

/// 计算受 `TextScaleFactor` 与 `MIN_ACCESSIBLE_FONT_PX (>= 11.8px)` 保护的安全字号。
#[inline]
pub fn overlay_scaled_font_px(base_dip: f32) -> f32 {
    OverlayThemeHub::global().scaled_font_px(base_dip)
}

/// 计算同时乘以 `TextScaleFactor` 与物理 `dpi_scale` 的安全字号（适配 96 DPI `LayeredPresenter`）。
#[inline]
pub fn overlay_dpi_scaled_font_px(base_dip: f32, dpi_scale: f32) -> f32 {
    let safe_dpi = if dpi_scale.is_finite() {
        dpi_scale.clamp(0.75, 4.0)
    } else {
        1.0
    };
    (overlay_scaled_font_px(base_dip) * safe_dpi).max(MIN_ACCESSIBLE_FONT_PX)
}

/// 原子读取当前浮层主题快照、5 档材质调色板与悬浮窗体风格。
#[inline]
pub fn overlay_theme_parts() -> (VisualThemeSnapshot, ThemePalette, FloatingOverlayStyle) {
    let hub = OverlayThemeHub::global();
    (
        hub.snapshot(),
        hub.current_palette(),
        hub.current_floating_style(),
    )
}

/// 查询物理坐标点所在显示器的 `rcWork` 工作区（原生兼容负坐标副屏）。
pub fn query_monitor_work_area_at_point(pt: (i32, i32)) -> RectI {
    let mon = unsafe { MonitorFromPoint(POINT { x: pt.0, y: pt.1 }, MONITOR_DEFAULTTONEAREST) };
    query_work_area_from_hmonitor(mon)
}

/// 查询任意桌面矩形所在最近显示器的 `rcWork` 工作区（原生兼容负坐标副屏）。
pub fn query_monitor_work_area_for_rect(rect: RectI) -> RectI {
    let win_rc = rect.to_win32();
    let mon = unsafe { MonitorFromRect(&win_rc, MONITOR_DEFAULTTONEAREST) };
    query_work_area_from_hmonitor(mon)
}

fn query_work_area_from_hmonitor(mon: windows::Win32::Graphics::Gdi::HMONITOR) -> RectI {
    if !mon.is_invalid() {
        let mut info = MONITORINFO {
            cbSize: size_of::<MONITORINFO>() as u32,
            ..Default::default()
        };
        if unsafe { GetMonitorInfoW(mon, &mut info).as_bool() }
            && info.rcWork.right > info.rcWork.left
            && info.rcWork.bottom > info.rcWork.top
        {
            return rect_from_win32(info.rcWork);
        }
    }
    query_primary_work_area()
}

// ── 2. 16 语种 RTL 镜像坐标与多屏弹出定位 ──────────────────────────────────────

/// 16 语种 RTL 水平镜像坐标：当 `is_rtl == true` 时将容器内 LTR 子项 X 坐标镜像。
#[inline]
pub const fn rtl_x(
    container_x: f32,
    container_w: f32,
    child_x_ltr: f32,
    child_w: f32,
    is_rtl: bool,
) -> f32 {
    if is_rtl {
        container_x + container_w - (child_x_ltr - container_x) - child_w
    } else {
        child_x_ltr
    }
}

/// 整数像素级 RTL 水平镜像坐标（供布局/命中区使用）。
#[inline]
pub const fn rtl_x_i32(
    container_left: i32,
    container_w: i32,
    child_left_ltr: i32,
    child_w: i32,
    is_rtl: bool,
) -> i32 {
    if is_rtl {
        container_left + container_w - (child_left_ltr - container_left) - child_w
    } else {
        child_left_ltr
    }
}

/// 16 语种 RTL 子矩形镜像。
#[inline]
pub const fn rtl_rect(container: RectF, child_ltr: RectF, is_rtl: bool) -> RectF {
    let cw = container.right - container.left;
    let w = child_ltr.right - child_ltr.left;
    let h = child_ltr.bottom - child_ltr.top;
    let x = rtl_x(container.left, cw, child_ltr.left, w, is_rtl);
    RectF::from_xywh(x, child_ltr.top, w, h)
}

/// 将浮窗矩形安全钳位至目标显示器工作区（支持负坐标副屏与围绕锚点/光标的边缘自动翻转）。
///
/// 策略：
/// 1. 若提供了 `anchor`：当右侧或底侧越出 `work_area` 且反向（左侧或顶侧）越界更少时自动翻转；
/// 2. 对翻转后坐标执行严格 `[work_area.left + margin, work_area.right - margin - w]` 与垂直钳位；
/// 3. 保留原有弹窗尺寸 `(w, h)`，仅在工作区比弹窗更小时收敛起始边至 `work_area.{left,top} + safe_margin`。
pub fn clamp_popup_rect_to_work_area(
    desired: RectI,
    anchor: Option<RectI>,
    work_area: RectI,
    margin: i32,
) -> RectI {
    let w = desired.width().max(1);
    let h = desired.height().max(1);
    if !work_area.is_valid() {
        return RectI::from_xywh(desired.left, desired.top, w, h);
    }

    let safe_margin = margin.max(0);
    let min_x = work_area.left.saturating_add(safe_margin);
    let min_y = work_area.top.saturating_add(safe_margin);
    let max_right = work_area.right.saturating_sub(safe_margin);
    let max_bottom = work_area.bottom.saturating_sub(safe_margin);
    let max_x = max_right.saturating_sub(w).max(min_x);
    let max_y = max_bottom.saturating_sub(h).max(min_y);

    let mut left = desired.left;
    let mut top = desired.top;

    if let Some(anc) = anchor {
        // 水平方向翻转：右侧贴边越界时尝试翻转到锚点左侧；左侧越界时尝试翻转到锚点右侧
        if left >= anc.left && left.saturating_add(w) > max_right {
            let gap = left.saturating_sub(anc.right).max(0);
            let flipped = anc.left.saturating_sub(gap).saturating_sub(w);
            if flipped >= min_x {
                left = flipped;
            }
        } else if left.saturating_add(w) <= anc.right && left < min_x {
            let gap = anc.left.saturating_sub(left.saturating_add(w)).max(0);
            let flipped = anc.right.saturating_add(gap);
            if flipped.saturating_add(w) <= max_right {
                left = flipped;
            }
        }

        // 垂直方向翻转：底侧越界时尝试翻转到锚点上方；顶侧越界时尝试翻转到锚点下方
        if top >= anc.top && top.saturating_add(h) > max_bottom {
            let gap = top.saturating_sub(anc.bottom).max(0);
            let flipped = anc.top.saturating_sub(gap).saturating_sub(h);
            if flipped >= min_y {
                top = flipped;
            }
        } else if top.saturating_add(h) <= anc.bottom && top < min_y {
            let gap = anc.top.saturating_sub(top.saturating_add(h)).max(0);
            let flipped = anc.bottom.saturating_add(gap);
            if flipped.saturating_add(h) <= max_bottom {
                top = flipped;
            }
        }
    }

    let clamped_x = left.clamp(min_x, max_x);
    let clamped_y = top.clamp(min_y, max_y);
    RectI::from_xywh(clamped_x, clamped_y, w, h)
}

/// 在光标坐标旁安全放置浮窗（自动考虑屏幕边缘翻转与负坐标副屏钳位）。
#[inline]
pub fn place_popup_near_cursor(
    cursor: (i32, i32),
    popup_size: (i32, i32),
    offset: (i32, i32),
    work_area: RectI,
    margin: i32,
) -> RectI {
    let w = popup_size.0.max(1);
    let h = popup_size.1.max(1);
    let anchor = RectI::from_xywh(cursor.0, cursor.1, 1, 1);
    let desired = RectI::from_xywh(
        cursor.0.saturating_add(offset.0),
        cursor.1.saturating_add(offset.1),
        w,
        h,
    );
    clamp_popup_rect_to_work_area(desired, Some(anchor), work_area, margin)
}

// ── 3. DirectWrite 16 语种 & RTL 排版原语 ──────────────────────────────────────

/// 构造严格遵守无障碍底线 (`>= 11.8px`, `weight >= Medium(500)`, locale, RTL 方向与行高) 的 `IDWriteTextFormat`。
///
/// 当 `wrap == false` 时默认启用末尾字符级 `...` 省略号裁剪；若需彻底禁用省略号（如 Keycast 键帽与 `×N` 连击徽章），
/// 请调用 [`overlay_text_format_with_ellipsis`] 并传入 `ellipsis = false`。
#[allow(clippy::too_many_arguments)]
pub fn overlay_text_format(
    dwrite: &IDWriteFactory,
    family: Option<&str>,
    size_dip: f32,
    weight: TextWeight,
    align: TextAlign,
    para_align: TextParaAlign,
    wrap: bool,
    i18n: &OverlayI18n,
) -> Result<IDWriteTextFormat, String> {
    overlay_text_format_with_ellipsis(
        dwrite,
        family,
        size_dip,
        weight,
        align,
        para_align,
        wrap,
        !wrap,
        i18n,
    )
}

/// 带显式 `ellipsis` 开关的 `IDWriteTextFormat` 构造器（Keycast 严禁挂载省略号裁剪标志）。
#[allow(clippy::too_many_arguments)]
pub fn overlay_text_format_with_ellipsis(
    dwrite: &IDWriteFactory,
    family: Option<&str>,
    size_dip: f32,
    weight: TextWeight,
    align: TextAlign,
    para_align: TextParaAlign,
    wrap: bool,
    ellipsis: bool,
    i18n: &OverlayI18n,
) -> Result<IDWriteTextFormat, String> {
    let safe_size = if size_dip.is_finite() {
        size_dip.max(MIN_ACCESSIBLE_FONT_PX)
    } else {
        MIN_ACCESSIBLE_FONT_PX
    };
    let primary_family = family
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| i18n.preferred_font_family());
    let locale = i18n.dwrite_locale();
    let is_rtl = i18n.is_rtl();

    create_text_format_core(
        dwrite,
        primary_family,
        locale,
        safe_size,
        weight,
        align,
        para_align,
        wrap,
        ellipsis,
        is_rtl,
    )
    .or_else(|_| {
        create_text_format_core(
            dwrite,
            "Segoe UI",
            locale,
            safe_size,
            weight,
            align,
            para_align,
            wrap,
            ellipsis,
            is_rtl,
        )
    })
}

#[allow(clippy::too_many_arguments)]
fn create_text_format_core(
    dwrite: &IDWriteFactory,
    family: &str,
    locale: &str,
    safe_size: f32,
    weight: TextWeight,
    align: TextAlign,
    para_align: TextParaAlign,
    wrap: bool,
    ellipsis: bool,
    is_rtl: bool,
) -> Result<IDWriteTextFormat, String> {
    let fam_w = to_wide_null(family);
    let loc_w = to_wide_null(locale);
    let dw_weight = match weight {
        TextWeight::Medium => DWRITE_FONT_WEIGHT_MEDIUM,
        TextWeight::SemiBold => DWRITE_FONT_WEIGHT_SEMI_BOLD,
        TextWeight::Bold => DWRITE_FONT_WEIGHT_BOLD,
    };

    unsafe {
        let fmt = dwrite
            .CreateTextFormat(
                PCWSTR(fam_w.as_ptr()),
                None,
                dw_weight,
                DWRITE_FONT_STYLE_NORMAL,
                DWRITE_FONT_STRETCH_NORMAL,
                safe_size,
                PCWSTR(loc_w.as_ptr()),
            )
            .map_err(|e| format!("CreateTextFormat({family}) failed: {e}"))?;

        let _ = fmt.SetWordWrapping(if wrap {
            DWRITE_WORD_WRAPPING_WRAP
        } else {
            DWRITE_WORD_WRAPPING_NO_WRAP
        });
        if is_rtl {
            let _ = fmt.SetReadingDirection(DWRITE_READING_DIRECTION_RIGHT_TO_LEFT);
        }
        let _ = fmt.SetTextAlignment(match align {
            TextAlign::Leading => DWRITE_TEXT_ALIGNMENT_LEADING,
            TextAlign::Center => DWRITE_TEXT_ALIGNMENT_CENTER,
            TextAlign::Trailing => DWRITE_TEXT_ALIGNMENT_TRAILING,
        });
        let _ = fmt.SetParagraphAlignment(match para_align {
            TextParaAlign::Near => DWRITE_PARAGRAPH_ALIGNMENT_NEAR,
            TextParaAlign::Center => DWRITE_PARAGRAPH_ALIGNMENT_CENTER,
            TextParaAlign::Far => DWRITE_PARAGRAPH_ALIGNMENT_FAR,
        });
        if wrap {
            let line_spacing = safe_size * MIN_ACCESSIBLE_LINE_HEIGHT_RATIO;
            let baseline = safe_size * 1.12;
            let _ = fmt.SetLineSpacing(DWRITE_LINE_SPACING_METHOD_UNIFORM, line_spacing, baseline);
        } else if ellipsis
            && let Ok(sign) = dwrite.CreateEllipsisTrimmingSign(&fmt)
        {
            let trimming = DWRITE_TRIMMING {
                granularity: DWRITE_TRIMMING_GRANULARITY_CHARACTER,
                delimiter: 0,
                delimiterCount: 0,
            };
            let _ = fmt.SetTrimming(&trimming, &sign);
        }
        Ok(fmt)
    }
}

/// 构造支持折行测量与局部富文本样式的 `IDWriteTextLayout`。
pub fn create_dwrite_layout(
    dwrite: &IDWriteFactory,
    text: &str,
    format: &IDWriteTextFormat,
    max_width: f32,
    max_height: f32,
) -> Result<IDWriteTextLayout, String> {
    let wide: Vec<u16> = text.encode_utf16().collect();
    let w = if max_width.is_finite() {
        max_width.max(1.0)
    } else {
        4096.0
    };
    let h = if max_height.is_finite() {
        max_height.max(1.0)
    } else {
        4096.0
    };
    unsafe {
        dwrite
            .CreateTextLayout(&wide, format, w, h)
            .map_err(|e| format!("CreateTextLayout failed: {e}"))
    }
}

/// 测量单行文本渲染宽度 (DIP)。
pub fn measure_text_width_dip(
    dwrite: &IDWriteFactory,
    text: &str,
    format: &IDWriteTextFormat,
) -> f32 {
    if text.is_empty() {
        return 0.0;
    }
    let Ok(layout) = create_dwrite_layout(dwrite, text, format, 4096.0, 256.0) else {
        return (text.chars().count() as f32) * 8.0;
    };
    let mut metrics = DWRITE_TEXT_METRICS::default();
    if unsafe { layout.GetMetrics(&mut metrics) }.is_ok() {
        metrics.widthIncludingTrailingWhitespace.max(metrics.width)
    } else {
        (text.chars().count() as f32) * 8.0
    }
}

/// 测量限定宽度内的多行文本布局尺寸 `(width, height)` (DIP)。
pub fn measure_text_size_dip(
    dwrite: &IDWriteFactory,
    text: &str,
    format: &IDWriteTextFormat,
    max_width: f32,
) -> (f32, f32) {
    if text.is_empty() {
        return (0.0, 0.0);
    }
    let Ok(layout) = create_dwrite_layout(dwrite, text, format, max_width, 4096.0) else {
        return (max_width.min(120.0), MIN_ACCESSIBLE_FONT_PX * 1.4);
    };
    let mut metrics = DWRITE_TEXT_METRICS::default();
    if unsafe { layout.GetMetrics(&mut metrics) }.is_ok() {
        (
            metrics.widthIncludingTrailingWhitespace.max(metrics.width),
            metrics.height,
        )
    } else {
        (max_width.min(120.0), MIN_ACCESSIBLE_FONT_PX * 1.4)
    }
}

/// 在目标矩形内绘制 DirectWrite 文本。
pub fn draw_dwrite_text(
    rt: &ID2D1RenderTarget,
    text: &str,
    format: &IDWriteTextFormat,
    rect: RectF,
    color: ColorF,
) {
    if text.is_empty() || !rect.is_valid() || color.a <= 0.002 {
        return;
    }
    let Some(brush) = create_solid_brush(rt, color) else {
        return;
    };
    let wide: Vec<u16> = text.encode_utf16().collect();
    let d2d_rc = rect_f_to_d2d(rect);
    unsafe {
        rt.DrawText(
            &wide,
            format,
            &d2d_rc,
            &brush,
            D2D1_DRAW_TEXT_OPTIONS_CLIP,
            DWRITE_MEASURING_MODE_NATURAL,
        );
    }
}

/// 在目标原点绘制预先排版的 `IDWriteTextLayout`。
pub fn draw_dwrite_layout(
    rt: &ID2D1RenderTarget,
    origin: PointF,
    layout: &IDWriteTextLayout,
    color: ColorF,
) {
    if color.a <= 0.002 {
        return;
    }
    let Some(brush) = create_solid_brush(rt, color) else {
        return;
    };
    unsafe {
        rt.DrawTextLayout(
            origin.to_vector2(),
            layout,
            &brush,
            D2D1_DRAW_TEXT_OPTIONS_CLIP,
        );
    }
}

// ── 4. 基础 Direct2D 画刷与几何绘制原语 ──────────────────────────────────────────

#[inline]
pub fn create_solid_brush(rt: &ID2D1RenderTarget, color: ColorF) -> Option<ID2D1SolidColorBrush> {
    unsafe { rt.CreateSolidColorBrush(&color_to_d2d(color), None).ok() }
}

pub fn fill_rounded_rect(rt: &ID2D1RenderTarget, rect: RectF, radius: f32, color: ColorF) {
    if !rect.is_valid() || color.a <= 0.002 {
        return;
    }
    let Some(brush) = create_solid_brush(rt, color) else {
        return;
    };
    let r = radius.clamp(0.0, rect.width().min(rect.height()) * 0.5);
    unsafe {
        if r <= 0.25 {
            rt.FillRectangle(&rect_f_to_d2d(rect), &brush);
        } else {
            rt.FillRoundedRectangle(&rounded_rect(rect_f_to_d2d(rect), r), &brush);
        }
    }
}

pub fn draw_rounded_rect(
    rt: &ID2D1RenderTarget,
    rect: RectF,
    radius: f32,
    stroke_width: f32,
    color: ColorF,
) {
    if !rect.is_valid() || stroke_width <= 0.0 || color.a <= 0.002 {
        return;
    }
    let Some(brush) = create_solid_brush(rt, color) else {
        return;
    };
    let r = radius.clamp(0.0, rect.width().min(rect.height()) * 0.5);
    unsafe {
        if r <= 0.25 {
            rt.DrawRectangle(&rect_f_to_d2d(rect), &brush, stroke_width, None);
        } else {
            rt.DrawRoundedRectangle(&rounded_rect(rect_f_to_d2d(rect), r), &brush, stroke_width, None);
        }
    }
}

pub fn fill_ellipse(rt: &ID2D1RenderTarget, center: PointF, rx: f32, ry: f32, color: ColorF) {
    if rx <= 0.0 || ry <= 0.0 || color.a <= 0.002 {
        return;
    }
    let Some(brush) = create_solid_brush(rt, color) else {
        return;
    };
    let ell = D2D1_ELLIPSE {
        point: center.to_vector2(),
        radiusX: rx,
        radiusY: ry,
    };
    unsafe {
        rt.FillEllipse(&ell, &brush);
    }
}

pub fn draw_ellipse(
    rt: &ID2D1RenderTarget,
    center: PointF,
    rx: f32,
    ry: f32,
    stroke_width: f32,
    color: ColorF,
) {
    if rx <= 0.0 || ry <= 0.0 || stroke_width <= 0.0 || color.a <= 0.002 {
        return;
    }
    let Some(brush) = create_solid_brush(rt, color) else {
        return;
    };
    let ell = D2D1_ELLIPSE {
        point: center.to_vector2(),
        radiusX: rx,
        radiusY: ry,
    };
    unsafe {
        rt.DrawEllipse(&ell, &brush, stroke_width, None);
    }
}

pub fn draw_line(
    rt: &ID2D1RenderTarget,
    p0: PointF,
    p1: PointF,
    stroke_width: f32,
    color: ColorF,
) {
    if stroke_width <= 0.0 || color.a <= 0.002 {
        return;
    }
    let Some(brush) = create_solid_brush(rt, color) else {
        return;
    };
    unsafe {
        rt.DrawLine(p0.to_vector2(), p1.to_vector2(), &brush, stroke_width, None);
    }
}

/// 保证前景颜色在指定背景色上达到 WCAG 对比度底线（高对比度 `>= 7.0:1`，常规 `>= 4.5:1`）。
#[inline]
pub fn resolve_wcag_accessible_fg(fg: ColorF, bg: ColorF, palette: &ThemePalette) -> ColorF {
    let min_ratio = if palette.is_high_contrast {
        WCAG_AAA_RATIO
    } else {
        ACCESSIBLE_NORMAL_RATIO
    };
    if wcag_contrast_ratio(fg, bg) >= min_ratio {
        fg
    } else {
        ensure_accessible_accent_text(fg, bg, palette.is_dark, min_ratio)
    }
}

// ── 5. 五档材质微晶玻璃胶囊 & 窗口底板 (Solid/Warm/Mica/MicaAlt/Acrylic) ──────

/// `draw_glass_surface_d2d` 配置项。
#[derive(Clone, Copy)]
pub struct GlassSurfaceOptions<'a> {
    pub overlay_style: FloatingOverlayStyle,
    pub backdrop: Option<&'a GlassBackdropContext>,
    pub transparency_enabled: bool,
    pub draw_shadow: bool,
    pub shadow_scale: f32,
    pub is_capsule: bool,
    pub border_width: f32,
}

impl Default for GlassSurfaceOptions<'_> {
    fn default() -> Self {
        Self {
            overlay_style: FloatingOverlayStyle::Solid,
            backdrop: None,
            transparency_enabled: true,
            draw_shadow: true,
            shadow_scale: 1.0,
            is_capsule: false,
            border_width: 1.0,
        }
    }
}

/// 计算五档材质 (`PurePorcelain`/`WarmPaper`/`Mica`/`MicaAlt`/`Acrylic`) 的顶部/底部垂直渐变色彩对。
///
/// 在 `backdrop_drawn == true` 时保留光学半透走廊让下方模糊壁纸柔和透出；
/// 在实底模式（`PurePorcelain` / `WarmPaper` / 无背板）下保持全不透明清晰对比度。
pub fn overlay_material_tint_pair(
    material: SurfaceMaterial,
    is_dark: bool,
    backdrop_drawn: bool,
    panel_bg: ColorF,
) -> (ColorF, ColorF) {
    if backdrop_drawn {
        let (ta, ba) = match material {
            SurfaceMaterial::Acrylic => {
                if is_dark { (0.58, 0.65) } else { (0.56, 0.50) }
            }
            SurfaceMaterial::MicaAlt => {
                if is_dark { (0.68, 0.74) } else { (0.66, 0.60) }
            }
            SurfaceMaterial::WarmPaper => {
                if is_dark { (0.72, 0.76) } else { (0.68, 0.62) }
            }
            SurfaceMaterial::Mica | SurfaceMaterial::PurePorcelain => {
                if is_dark { (0.65, 0.71) } else { (0.62, 0.56) }
            }
        };
        if is_dark {
            (
                panel_bg.shift_luminance(0.022, ta),
                panel_bg.shift_luminance(-0.012, ba),
            )
        } else if material == SurfaceMaterial::WarmPaper {
            (ColorF::from_hex(0xFFFDF8, ta), ColorF::from_hex(0xFBF7EC, ba))
        } else if material == SurfaceMaterial::MicaAlt {
            (ColorF::from_hex(0xF6F8FC, ta), ColorF::from_hex(0xEDF2F9, ba))
        } else {
            (ColorF::rgba(1.0, 1.0, 1.0, ta), ColorF::rgb_u8(248, 250, 253, ba))
        }
    } else {
        match material {
            SurfaceMaterial::PurePorcelain => {
                if is_dark {
                    (ColorF::from_hex(0x1D2028, 1.0), ColorF::from_hex(0x16181E, 1.0))
                } else {
                    (ColorF::WHITE, ColorF::from_hex(0xF9FAFB, 1.0))
                }
            }
            SurfaceMaterial::WarmPaper => {
                if is_dark {
                    (ColorF::from_hex(0x2B2523, 1.0), ColorF::from_hex(0x231E1C, 1.0))
                } else {
                    (ColorF::from_hex(0xFFFDF8, 1.0), ColorF::from_hex(0xFAF5E8, 1.0))
                }
            }
            SurfaceMaterial::Mica => {
                if is_dark {
                    (ColorF::from_hex(0x1F232C, 0.96), ColorF::from_hex(0x171A21, 0.96))
                } else {
                    (ColorF::from_hex(0xFCFDFF, 0.96), ColorF::from_hex(0xF3F6FB, 0.96))
                }
            }
            SurfaceMaterial::MicaAlt => {
                if is_dark {
                    (ColorF::from_hex(0x191D26, 0.965), ColorF::from_hex(0x12151C, 0.965))
                } else {
                    (ColorF::from_hex(0xF4F7FC, 0.965), ColorF::from_hex(0xE9EFF8, 0.965))
                }
            }
            SurfaceMaterial::Acrylic => {
                if is_dark {
                    (ColorF::from_hex(0x1A1E28, 0.915), ColorF::from_hex(0x13161E, 0.925))
                } else {
                    (ColorF::from_hex(0xFAFCFF, 0.915), ColorF::from_hex(0xEFF4FB, 0.925))
                }
            }
        }
    }
}

/// 绘制多层物理柔和外投影（单画刷复用，零额外 COM 分配）。
pub fn draw_soft_shadow_d2d(
    rt: &ID2D1RenderTarget,
    rect: RectF,
    radius: f32,
    shadow_scale: f32,
    is_dark: bool,
    capsule: bool,
) {
    if !rect.is_valid() {
        return;
    }
    let ss = shadow_scale.clamp(0.5, 4.0);
    let shadow_mul = if is_dark { 1.28 } else { 0.96 };
    let (sr, sg, sb) = if is_dark {
        (0.0, 0.0, 0.0)
    } else {
        (10.0 / 255.0, 18.0 / 255.0, 34.0 / 255.0)
    };
    let Some(brush) = create_solid_brush(rt, ColorF::rgba(sr, sg, sb, 0.0)) else {
        return;
    };

    let ambient = if capsule {
        &CAPSULE_AMBIENT_SHADOW[..]
    } else {
        &CARD_AMBIENT_SHADOW[..]
    };
    unsafe {
        for st in ambient.iter().chain(CAPSULE_KEY_SHADOW.iter()) {
            let c = ColorF::rgba(sr, sg, sb, (st.alpha * shadow_mul).min(0.65)).to_d2d();
            brush.SetColor(&c);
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
            rt.FillRoundedRectangle(&s_rr, &brush);
        }
    }
}

/// 绘制统一 5 档材质微晶玻璃表面（自动处理高对比度 WCAG AAA 实底、外投影、毛玻璃背板、渐变本体与顶部高光）。
pub fn draw_glass_surface_d2d(
    rt: &ID2D1RenderTarget,
    rect: RectF,
    radius: f32,
    palette: &ThemePalette,
    opts: &GlassSurfaceOptions<'_>,
) {
    if !rect.is_valid() {
        return;
    }
    let safe_r = radius.clamp(0.0, rect.width().min(rect.height()) * 0.5);
    let rr = D2D1_ROUNDED_RECT {
        rect: rect.to_d2d(),
        radiusX: safe_r,
        radiusY: safe_r,
    };

    // WCAG AAA 高对比度路径：零半透明、零投影、纯实底 + 强对比度粗边框
    if palette.is_high_contrast {
        unsafe {
            if let Some(brush) = create_solid_brush(rt, palette.panel_bg) {
                rt.FillRoundedRectangle(&rr, &brush);
                let bw = opts.border_width.max(1.75);
                let inset = bw * 0.5;
                let b_rect = rect.inset(inset, inset);
                if b_rect.is_valid() {
                    brush.SetColor(&color_to_d2d(palette.panel_outer_border));
                    let brr = D2D1_ROUNDED_RECT {
                        rect: b_rect.to_d2d(),
                        radiusX: (safe_r - inset).max(0.5),
                        radiusY: (safe_r - inset).max(0.5),
                    };
                    rt.DrawRoundedRectangle(&brr, &brush, bw, None);
                }
            }
        }
        return;
    }

    if opts.draw_shadow {
        draw_soft_shadow_d2d(
            rt,
            rect,
            safe_r,
            opts.shadow_scale,
            palette.is_dark,
            opts.is_capsule,
        );
    }

    let mut backdrop_drawn = false;
    let use_frosted = should_use_frosted_backdrop(
        opts.overlay_style,
        palette.material,
        false,
        opts.transparency_enabled,
    );
    if use_frosted
        && let Some(ctx) = opts.backdrop
        && ctx.canvas_size.width > 1.0
        && ctx.canvas_size.height > 1.0
    {
        unsafe {
            let bmp_size: SizeF = size_from_d2d(ctx.blurred_bitmap.GetSize());
            if bmp_size.width > 1.0 && bmp_size.height > 1.0 {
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

    let (body_top, body_bot) = overlay_material_tint_pair(
        palette.material,
        palette.is_dark,
        backdrop_drawn,
        palette.panel_bg,
    );
    unsafe {
        let stops = [
            D2D1_GRADIENT_STOP {
                position: 0.0,
                color: body_top.to_d2d(),
            },
            D2D1_GRADIENT_STOP {
                position: 1.0,
                color: body_bot.to_d2d(),
            },
        ];
        let props = D2D1_LINEAR_GRADIENT_BRUSH_PROPERTIES {
            startPoint: Vector2 {
                x: rect.left,
                y: rect.top,
            },
            endPoint: Vector2 {
                x: rect.left,
                y: rect.bottom,
            },
        };
        if let Ok(sc) =
            rt.CreateGradientStopCollection(&stops, D2D1_GAMMA_2_2, D2D1_EXTEND_MODE_CLAMP)
            && let Ok(grad) = rt.CreateLinearGradientBrush(&props, None, &sc)
        {
            rt.FillRoundedRectangle(&rr, &grad);
        } else {
            fill_rounded_rect(rt, rect, safe_r, body_top);
        }

        // 顶部镜面内高光棱线 (Specular Top Rim)
        let inner = rect.inset(0.55, 0.55);
        if inner.is_valid() {
            let rim_stops = [
                D2D1_GRADIENT_STOP {
                    position: 0.0,
                    color: ColorF::rgba(1.0, 1.0, 1.0, if palette.is_dark { 0.24 } else { 0.92 })
                        .to_d2d(),
                },
                D2D1_GRADIENT_STOP {
                    position: 0.42,
                    color: ColorF::rgba(1.0, 1.0, 1.0, if palette.is_dark { 0.08 } else { 0.42 })
                        .to_d2d(),
                },
                D2D1_GRADIENT_STOP {
                    position: 1.0,
                    color: if palette.is_dark {
                        ColorF::rgba(1.0, 1.0, 1.0, 0.03)
                    } else {
                        ColorF::rgb_u8(226, 232, 240, 0.30)
                    }
                    .to_d2d(),
                },
            ];
            let rim_props = D2D1_LINEAR_GRADIENT_BRUSH_PROPERTIES {
                startPoint: Vector2 {
                    x: inner.left,
                    y: inner.top,
                },
                endPoint: Vector2 {
                    x: inner.left,
                    y: inner.bottom,
                },
            };
            if let Ok(sc) =
                rt.CreateGradientStopCollection(&rim_stops, D2D1_GAMMA_2_2, D2D1_EXTEND_MODE_CLAMP)
                && let Ok(grad) = rt.CreateLinearGradientBrush(&rim_props, None, &sc)
            {
                let irr = D2D1_ROUNDED_RECT {
                    rect: inner.to_d2d(),
                    radiusX: (safe_r - 0.55).max(0.5),
                    radiusY: (safe_r - 0.55).max(0.5),
                };
                rt.DrawRoundedRectangle(&irr, &grad, 1.0, None);
            }
        }

        // 外轮廓发丝描边
        let outer_col = if palette.is_dark {
            ColorF::rgba(0.0, 0.0, 0.0, 0.46)
        } else {
            ColorF::rgb_u8(15, 23, 42, 0.13)
        };
        let outer_rect = rect.inset(0.45, 0.45);
        if outer_rect.is_valid() {
            draw_rounded_rect(
                rt,
                outer_rect,
                (safe_r - 0.45).max(0.5),
                opts.border_width.max(0.85),
                outer_col,
            );
        }
    }
}

/// 绘制悬浮微晶玻璃胶囊（工具栏、HUD 状态条、Toast、PasteQueue、Keycast 底座）。
pub fn draw_glass_capsule_d2d(
    rt: &ID2D1RenderTarget,
    rect: RectF,
    radius: f32,
    palette: &ThemePalette,
    floating_style: FloatingOverlayStyle,
    backdrop: Option<&GlassBackdropContext>,
    draw_shadow: bool,
) {
    let snap = OverlayThemeHub::global().snapshot();
    draw_glass_surface_d2d(
        rt,
        rect,
        radius,
        palette,
        &GlassSurfaceOptions {
            overlay_style: floating_style,
            backdrop,
            transparency_enabled: snap.capabilities.transparency_enabled,
            draw_shadow,
            shadow_scale: 1.0,
            is_capsule: true,
            border_width: 0.95,
        },
    );
}

/// 绘制主题自适应原生窗口卡片（DialogRibbon、QuickTranslate、FileLocksmith、ClipboardHoverPreview）。
pub fn draw_themed_window_card_d2d(
    rt: &ID2D1RenderTarget,
    rect: RectF,
    radius: f32,
    palette: &ThemePalette,
    floating_style: FloatingOverlayStyle,
    backdrop: Option<&GlassBackdropContext>,
    draw_shadow: bool,
) {
    let snap = OverlayThemeHub::global().snapshot();
    draw_glass_surface_d2d(
        rt,
        rect,
        radius,
        palette,
        &GlassSurfaceOptions {
            overlay_style: floating_style,
            backdrop,
            transparency_enabled: snap.capabilities.transparency_enabled,
            draw_shadow,
            shadow_scale: 1.0,
            is_capsule: false,
            border_width: 1.0,
        },
    );
}

/// 按当前 `OverlayThemeHub` 与 `GlassBackdropContext` 一键绘制玻璃卡片（简化调用方样板）。
pub fn draw_hub_glass_card_d2d(
    rt: &ID2D1RenderTarget,
    rect: RectF,
    radius: f32,
    backdrop: Option<&GlassBackdropContext>,
    draw_shadow: bool,
) {
    let (snap, palette, floating_style) = overlay_theme_parts();
    draw_glass_surface_d2d(
        rt,
        rect,
        radius,
        &palette,
        &GlassSurfaceOptions {
            overlay_style: floating_style,
            backdrop,
            transparency_enabled: snap.capabilities.transparency_enabled,
            draw_shadow,
            shadow_scale: 1.0,
            is_capsule: false,
            border_width: 1.0,
        },
    );
    let _ = to_graphics_material(snap.surface_material);
}

// ── 6. 多态矢量图标胶囊按钮 & 徽章原语 ──────────────────────────────────────────

/// 矢量图标胶囊按钮配置参数。
#[derive(Debug, Clone, Copy)]
pub struct IconPillButtonParams<'a> {
    pub rect: RectF,
    pub radius: f32,
    pub icon: Option<VectorIconId>,
    pub label: Option<&'a str>,
    pub hovered: bool,
    pub active: bool,
    pub disabled: bool,
    pub danger: bool,
    pub accent_override: Option<ColorF>,
    pub font_size_dip: f32,
    pub icon_size_dip: f32,
    pub stroke_override: Option<f32>,
    /// 尾侧内缩像素（LTR 右侧 / RTL 左侧），用于下拉胶囊避让右侧 chevron 箭头。
    pub trailing_inset_px: f32,
}

impl<'a> Default for IconPillButtonParams<'a> {
    fn default() -> Self {
        Self {
            rect: RectF::default(),
            radius: 8.0,
            icon: None,
            label: None,
            hovered: false,
            active: false,
            disabled: false,
            danger: false,
            accent_override: None,
            font_size_dip: 12.5,
            icon_size_dip: 15.0,
            stroke_override: None,
            trailing_inset_px: 0.0,
        }
    }
}

/// 纯函数：推导按钮胶囊的 `(bg, border, fg)` 视觉令牌（严格保障禁用态可见性与 WCAG AAA）。
pub fn resolve_pill_button_colors(
    hovered: bool,
    active: bool,
    disabled: bool,
    danger: bool,
    accent_override: Option<ColorF>,
    palette: &ThemePalette,
) -> (ColorF, Option<ColorF>, ColorF) {
    let accent = accent_override.unwrap_or(palette.accent);
    if palette.is_high_contrast {
        let (bg, border, fg) = if disabled {
            (
                palette.panel_bg,
                Some(palette.muted_text),
                palette.muted_text,
            )
        } else if danger && (hovered || active) {
            (
                palette.danger_soft_bg,
                Some(palette.danger_text),
                palette.danger_text,
            )
        } else if active {
            (accent, Some(palette.panel_outer_border), palette.on_accent)
        } else if hovered {
            (
                palette.hover_bg,
                Some(palette.accent_border),
                palette.primary_text,
            )
        } else {
            (
                palette.chip_bg,
                Some(palette.chip_border),
                palette.primary_text,
            )
        };
        return (bg, border, fg);
    }

    let alpha_scale = if disabled { 0.45 } else { 1.0 };
    if danger {
        let bg = if active {
            ColorF::rgba(0.92, 0.22, 0.32, if palette.is_dark { 0.30 } else { 0.16 })
        } else if hovered && !disabled {
            palette.danger_soft_bg
        } else {
            ColorF::rgba(0.92, 0.22, 0.32, if palette.is_dark { 0.10 } else { 0.06 })
        }
        .scale_alpha(alpha_scale);
        let border = Some(
            ColorF::rgba(0.94, 0.28, 0.38, if hovered || active { 0.45 } else { 0.20 })
                .scale_alpha(alpha_scale),
        );
        let fg = palette.danger_text.scale_alpha(alpha_scale);
        return (bg, border, fg);
    }

    if active {
        let bg = if accent_override.is_some() {
            accent.with_alpha(if palette.is_dark { 0.26 } else { 0.16 })
        } else {
            palette.accent_soft_bg
        }
        .scale_alpha(alpha_scale);
        let border = Some(accent.with_alpha(0.55).scale_alpha(alpha_scale));
        let fg = if accent_override.is_some() {
            ensure_accessible_accent_text(accent, palette.panel_bg, palette.is_dark, 5.0)
        } else {
            palette.accent_text
        }
        .scale_alpha(alpha_scale);
        return (bg, border, fg);
    }

    if hovered && !disabled {
        return (
            palette.hover_bg,
            Some(palette.chip_border),
            palette.icon_hover,
        );
    }

    (
        palette.chip_bg.scale_alpha(alpha_scale),
        Some(palette.chip_border.scale_alpha(alpha_scale)),
        palette.primary_text.scale_alpha(alpha_scale),
    )
}

fn compute_icon_pill_icon_and_text_rects(
    rect: RectF,
    icon_sz: f32,
    raw_text_w: f32,
    is_rtl: bool,
) -> (RectF, RectF) {
    let pad_x = 8.0;
    let gap = 6.0;
    let margin_x = if rect.width() >= 56.0 { pad_x } else { 4.0 };
    let max_text_w = (rect.width() - margin_x * 2.0 - icon_sz - gap).max(8.0);
    let visual_text_w = (raw_text_w + 0.5).ceil().min(max_text_w);
    let group_w = icon_sz + gap + visual_text_w;
    let group_left = rect.left + ((rect.width() - group_w) * 0.5).max(margin_x);
    let icon_y = rect.top + (rect.height() - icon_sz) * 0.5;
    let icon_x = rtl_x(rect.left, rect.width(), group_left, icon_sz, is_rtl);
    let icon_rect = RectF::from_xywh(icon_x, icon_y, icon_sz, icon_sz);

    let text_rect = if is_rtl {
        let text_right = (icon_x - gap).max(rect.left + 1.0);
        let text_left = (rect.left + margin_x)
            .min(text_right - 1.0)
            .max(rect.left);
        RectF::new(text_left, rect.top, text_right, rect.bottom)
    } else {
        let text_left = group_left + icon_sz + gap;
        let text_right = (rect.right - margin_x).clamp(text_left + 1.0, rect.right);
        RectF::new(text_left, rect.top, text_right, rect.bottom)
    };
    (icon_rect, text_rect)
}

/// 绘制支持 `VectorIconId`、可选文字标签、悬停/激活/禁用/危险态、强调色与 `rtl_x` 镜像的矢量胶囊按钮。
pub fn draw_icon_pill_button_d2d(
    gfx: &SharedGraphics,
    rt: &ID2D1RenderTarget,
    params: &IconPillButtonParams<'_>,
    palette: &ThemePalette,
    i18n: &OverlayI18n,
) {
    let rect = params.rect;
    if !rect.is_valid() {
        return;
    }

    let (bg, border, fg) = resolve_pill_button_colors(
        params.hovered,
        params.active,
        params.disabled,
        params.danger,
        params.accent_override,
        palette,
    );
    let safe_r = params.radius.clamp(0.0, rect.width().min(rect.height()) * 0.5);
    fill_rounded_rect(rt, rect, safe_r, bg);
    if let Some(bc) = border {
        let bw = if palette.is_high_contrast { 1.5 } else { 1.0 };
        draw_rounded_rect(rt, rect.inset(bw * 0.5, bw * 0.5), (safe_r - bw * 0.5).max(0.5), bw, bc);
    }

    let label = params.label.map(str::trim).filter(|s| !s.is_empty());
    let is_rtl = i18n.is_rtl();
    let trailing = if params.trailing_inset_px.is_finite() {
        params
            .trailing_inset_px
            .max(0.0)
            .min((rect.width() - 8.0).max(0.0))
    } else {
        0.0
    };
    let content_rect = if trailing > 0.0 {
        if is_rtl {
            RectF::new(rect.left + trailing, rect.top, rect.right, rect.bottom)
        } else {
            RectF::new(rect.left, rect.top, rect.right - trailing, rect.bottom)
        }
    } else {
        rect
    };
    let icon_sz = params
        .icon_size_dip
        .clamp(12.0, (content_rect.height() - 4.0).max(12.0));

    match (params.icon, label) {
        (Some(icon), Some(text)) => {
            let Ok(fmt) = overlay_text_format(
                &gfx.dwrite_factory,
                None,
                params.font_size_dip,
                if params.active {
                    TextWeight::SemiBold
                } else {
                    TextWeight::Medium
                },
                TextAlign::Leading,
                TextParaAlign::Center,
                false,
                i18n,
            ) else {
                return;
            };
            let raw_text_w = measure_text_width_dip(&gfx.dwrite_factory, text, &fmt);
            let (icon_rect, text_rect) =
                compute_icon_pill_icon_and_text_rects(content_rect, icon_sz, raw_text_w, is_rtl);

            render_vector_icon_d2d(
                gfx,
                rt,
                icon,
                icon_rect,
                fg,
                params.stroke_override,
            );
            draw_dwrite_text(rt, text, &fmt, text_rect, fg);
        }
        (Some(icon), None) => {
            let icon_x = content_rect.left + (content_rect.width() - icon_sz) * 0.5;
            let icon_y = content_rect.top + (content_rect.height() - icon_sz) * 0.5;
            render_vector_icon_d2d(
                gfx,
                rt,
                icon,
                RectF::from_xywh(icon_x, icon_y, icon_sz, icon_sz),
                fg,
                params.stroke_override,
            );
        }
        (None, Some(text)) => {
            if let Ok(fmt) = overlay_text_format(
                &gfx.dwrite_factory,
                None,
                params.font_size_dip,
                if params.active {
                    TextWeight::SemiBold
                } else {
                    TextWeight::Medium
                },
                if trailing > 0.0 {
                    TextAlign::Leading
                } else {
                    TextAlign::Center
                },
                TextParaAlign::Center,
                false,
                i18n,
            ) {
                let pad_l = if is_rtl && trailing > 0.0 { 2.0 } else { 6.0 };
                let pad_r = if !is_rtl && trailing > 0.0 { 2.0 } else { 6.0 };
                let text_rc = RectF::new(
                    (content_rect.left + pad_l).min(content_rect.right),
                    content_rect.top,
                    (content_rect.right - pad_r).max(content_rect.left + 1.0),
                    content_rect.bottom,
                );
                draw_dwrite_text(rt, text, &fmt, text_rc, fg);
            }
        }
        (None, None) => {}
    }
}

/// 绘制语义徽章 / 键帽 / 连击计数胶囊（如 `×2`、`2.0x`、`PID 4021`）。
#[allow(clippy::too_many_arguments)]
pub fn draw_badge_pill_d2d(
    gfx: &SharedGraphics,
    rt: &ID2D1RenderTarget,
    rect: RectF,
    radius: f32,
    text: &str,
    bg: ColorF,
    border: Option<ColorF>,
    fg: ColorF,
    font_size_dip: f32,
    i18n: &OverlayI18n,
) {
    if !rect.is_valid() {
        return;
    }
    let safe_r = radius.clamp(0.0, rect.width().min(rect.height()) * 0.5);
    fill_rounded_rect(rt, rect, safe_r, bg);
    if let Some(bc) = border {
        draw_rounded_rect(rt, rect.inset(0.5, 0.5), (safe_r - 0.5).max(0.5), 1.0, bc);
    }
    if !text.is_empty()
        && let Ok(fmt) = overlay_text_format(
            &gfx.dwrite_factory,
            None,
            font_size_dip,
            TextWeight::SemiBold,
            TextAlign::Center,
            TextParaAlign::Center,
            false,
            i18n,
        )
    {
        draw_dwrite_text(rt, text, &fmt, rect.inset(4.0, 0.0), fg);
    }
}

// ── 7. 统一微晶玻璃悬浮 Tooltip & 快捷键键帽胶囊原语 (High-DPI + RTL + 防裁切) ────

/// 悬浮 Tooltip 气泡布局与渲染规格（统一复用于丝带、翻译浮窗、屏幕画笔工具栏与文件解锁窗）。
#[derive(Debug, Clone, Copy)]
pub struct FloatingTooltipSpec<'a> {
    pub label: &'a str,
    pub shortcut: Option<&'a str>,
    pub anchor: RectF,
    pub bounds: RectF,
    pub scale: f32,
    pub font_base_dip: f32,
    pub prefer_above: bool,
    pub multiline: bool,
    pub max_width_dip: f32,
    pub gap_dip: f32,
}

impl<'a> FloatingTooltipSpec<'a> {
    pub fn single_line(
        label: &'a str,
        shortcut: Option<&'a str>,
        anchor: RectF,
        bounds: RectF,
        scale: f32,
        prefer_above: bool,
    ) -> Self {
        Self {
            label,
            shortcut,
            anchor,
            bounds,
            scale,
            font_base_dip: 11.8,
            prefer_above,
            multiline: false,
            max_width_dip: 320.0,
            gap_dip: 5.0,
        }
    }
}

/// 判定括号内 ASCII 文本是否为快捷键提示（如 `Ctrl+G`、`Esc`、`F5`、`1`、`[ / ]`），防止误拆普通英文备注。
fn is_shortcut_keycap_token(candidate: &str) -> bool {
    let t = candidate.trim();
    if t.is_empty() || t.len() > 24 || !t.is_ascii() {
        return false;
    }
    let upper = t.to_ascii_uppercase();
    if upper.contains("CTRL")
        || upper.contains("ALT")
        || upper.contains("SHIFT")
        || upper.contains("WIN")
        || upper.contains("ESC")
        || upper.contains("TAB")
        || upper.contains("ENTER")
        || upper.contains("SPACE")
        || upper.contains("DEL")
        || upper == "[ / ]"
    {
        return true;
    }
    if t.len() == 1 && t.chars().all(|c| c.is_ascii_alphanumeric()) {
        return true;
    }
    if let Some(rest) = upper.strip_prefix('F')
        && !rest.is_empty()
        && rest.len() <= 2
        && rest.chars().all(|c| c.is_ascii_digit())
    {
        return true;
    }
    false
}

/// 将 `"即搜即跳 (Ctrl+G)"` 等带尾部快捷键的提示拆分为 `(主文案, Some(快捷键键帽))`。
pub fn split_tooltip_shortcut(raw: &str) -> (&str, Option<&str>) {
    let trimmed = raw.trim();
    if let Some(no_close) = trimmed.strip_suffix(')')
        && let Some(open_idx) = no_close.rfind('(')
    {
        let label = no_close[..open_idx].trim_end();
        let inner = no_close[open_idx + 1..].trim();
        if !label.is_empty() && is_shortcut_keycap_token(inner) {
            return (label, Some(inner));
        }
    }
    (trimmed, None)
}

/// 独立悬浮 Tooltip 窗口四边为柔阴影预留的安全留白（像素）。
#[inline]
pub fn floating_tooltip_shadow_pad_px(scale: f32) -> f32 {
    let s = if scale.is_finite() {
        scale.clamp(0.75, 4.0)
    } else {
        1.0
    };
    (6.0 * s).ceil()
}

/// 精确测量微晶 Tooltip 气泡（含可选独立键帽胶囊与多行折行）所需物理尺寸 `(width, height)`。
#[allow(clippy::too_many_arguments)]
pub fn measure_floating_tooltip_d2d(
    gfx: &SharedGraphics,
    label: &str,
    shortcut: Option<&str>,
    scale: f32,
    font_base_dip: f32,
    multiline: bool,
    max_width_dip: f32,
    i18n: &OverlayI18n,
) -> Option<(f32, f32)> {
    let trimmed_lbl = label.trim();
    let kbd = shortcut.map(str::trim).filter(|k| !k.is_empty());
    if trimmed_lbl.is_empty() && kbd.is_none() {
        return None;
    }
    let s = if scale.is_finite() {
        scale.clamp(0.75, 4.0)
    } else {
        1.0
    };
    let label_font_px = overlay_dpi_scaled_font_px(font_base_dip, s);
    let kbd_font_px = overlay_dpi_scaled_font_px(11.8, s);
    let pad_x = 9.0 * s;
    let pad_y = if multiline { 6.0 * s } else { 5.0 * s };
    let max_w = (max_width_dip * s).max(120.0 * s);

    let (kbd_w, kbd_h, kbd_gap) = if let Some(k) = kbd {
        let kw = overlay_text_format_with_ellipsis(
            &gfx.dwrite_factory,
            None,
            kbd_font_px,
            TextWeight::SemiBold,
            TextAlign::Center,
            TextParaAlign::Center,
            false,
            false,
            i18n,
        )
        .map(|f| measure_text_width_dip(&gfx.dwrite_factory, k, &f))
        .unwrap_or((k.chars().count() as f32) * kbd_font_px * 0.65);
        let pill_w = (kw + 11.0 * s).max(20.0 * s);
        let pill_h = (kbd_font_px + 5.0 * s).max(18.0 * s);
        (pill_w, pill_h, if trimmed_lbl.is_empty() { 0.0 } else { 7.0 * s })
    } else {
        (0.0, 0.0, 0.0)
    };

    let avail_lbl_w = (max_w - pad_x * 2.0 - kbd_w - kbd_gap).max(48.0 * s);
    let (lbl_w, lbl_h) = if trimmed_lbl.is_empty() {
        (0.0, 0.0)
    } else if multiline {
        let fmt = overlay_text_format(
            &gfx.dwrite_factory,
            None,
            label_font_px,
            TextWeight::Medium,
            TextAlign::Leading,
            TextParaAlign::Near,
            true,
            i18n,
        )
        .ok()?;
        let (tw, th) = measure_text_size_dip(&gfx.dwrite_factory, trimmed_lbl, &fmt, avail_lbl_w);
        (tw.min(avail_lbl_w), th.clamp(label_font_px * 1.25, 96.0 * s))
    } else {
        let fmt = overlay_text_format(
            &gfx.dwrite_factory,
            None,
            label_font_px,
            TextWeight::Medium,
            TextAlign::Leading,
            TextParaAlign::Center,
            false,
            i18n,
        )
        .ok()?;
        let tw = measure_text_width_dip(&gfx.dwrite_factory, trimmed_lbl, &fmt);
        (tw.min(avail_lbl_w), (label_font_px * 1.35).max(16.0 * s))
    };

    let total_w = (pad_x * 2.0 + lbl_w + kbd_gap + kbd_w + 2.0 * s).clamp(44.0 * s, max_w);
    let total_h = (lbl_h.max(kbd_h) + pad_y * 2.0).clamp(24.0 * s, 112.0 * s);
    Some((total_w.ceil(), total_h.ceil()))
}

/// 纯几何：将悬浮气泡对齐至锚点中线并严格钳位在容器边界内（越界时自动上下翻转，100% 防裁切）。
pub fn compute_floating_tooltip_rect(
    tip_w: f32,
    tip_h: f32,
    anchor: RectF,
    bounds: RectF,
    gap_px: f32,
    prefer_above: bool,
) -> RectF {
    let w = tip_w.max(1.0);
    let h = tip_h.max(1.0);
    let min_x = bounds.left;
    let max_x = (bounds.right - w).max(min_x);
    let left = ((anchor.left + anchor.right - w) * 0.5).clamp(min_x, max_x);

    let above_y = anchor.top - h - gap_px;
    let below_y = anchor.bottom + gap_px;
    let raw_top = if prefer_above {
        if above_y >= bounds.top {
            above_y
        } else if below_y + h <= bounds.bottom {
            below_y
        } else {
            above_y
        }
    } else if below_y + h <= bounds.bottom {
        below_y
    } else if above_y >= bounds.top {
        above_y
    } else {
        below_y
    };

    let min_y = bounds.top;
    let max_y = (bounds.bottom - h).max(min_y);
    let top = raw_top.clamp(min_y, max_y);
    RectF::from_xywh(left, top, w, h)
}

/// 在任意 Direct2D 表面顶层绘制微晶玻璃悬浮 Tooltip 气泡（支持独立快捷键键帽、RTL 镜像、高对比与 `PushAxisAlignedClip` 防溢出）。
pub fn draw_floating_tooltip_bubble_d2d(
    gfx: &SharedGraphics,
    rt: &ID2D1RenderTarget,
    spec: &FloatingTooltipSpec<'_>,
    palette: &ThemePalette,
    i18n: &OverlayI18n,
) -> Option<RectF> {
    let s = if spec.scale.is_finite() {
        spec.scale.clamp(0.75, 4.0)
    } else {
        1.0
    };
    let max_w_dip = spec
        .max_width_dip
        .min((spec.bounds.width() / s).max(120.0));
    let (tip_w, tip_h) = measure_floating_tooltip_d2d(
        gfx,
        spec.label,
        spec.shortcut,
        s,
        spec.font_base_dip,
        spec.multiline,
        max_w_dip,
        i18n,
    )?;
    let tip_rc = compute_floating_tooltip_rect(
        tip_w,
        tip_h,
        spec.anchor,
        spec.bounds,
        spec.gap_dip * s,
        spec.prefer_above,
    );
    draw_floating_tooltip_at_rect_d2d(
        gfx,
        rt,
        tip_rc,
        spec.label,
        spec.shortcut,
        s,
        spec.font_base_dip,
        spec.multiline,
        palette,
        i18n,
    );
    Some(tip_rc)
}

/// 在已确定矩形 `tip_rc` 内绘制微晶玻璃 Tooltip 气泡本体（供内部气泡与独立弹窗共用）。
#[allow(clippy::too_many_arguments)]
pub fn draw_floating_tooltip_at_rect_d2d(
    gfx: &SharedGraphics,
    rt: &ID2D1RenderTarget,
    tip_rc: RectF,
    label: &str,
    shortcut: Option<&str>,
    scale: f32,
    font_base_dip: f32,
    multiline: bool,
    palette: &ThemePalette,
    i18n: &OverlayI18n,
) {
    if !tip_rc.is_valid() {
        return;
    }
    let s = if scale.is_finite() {
        scale.clamp(0.75, 4.0)
    } else {
        1.0
    };
    let radius = (if multiline { 7.5 } else { 7.0 }) * s;
    let is_rtl = i18n.is_rtl();

    if !palette.is_high_contrast {
        let sh_rc = RectF::new(
            tip_rc.left - 1.0 * s,
            tip_rc.top + 1.5 * s,
            tip_rc.right + 1.0 * s,
            tip_rc.bottom + 3.0 * s,
        );
        fill_rounded_rect(
            rt,
            sh_rc,
            radius + 1.0 * s,
            ColorF::rgba(0.0, 0.0, 0.0, if palette.is_dark { 0.34 } else { 0.14 }),
        );
    }

    let bg_base = if palette.is_high_contrast {
        palette.panel_bg.with_alpha(1.0)
    } else if palette.is_dark {
        ColorF::rgb_u8(22, 26, 36, 0.96)
    } else {
        ColorF::rgb_u8(252, 253, 255, 0.97)
    };
    let border_col = if palette.is_high_contrast {
        palette.panel_outer_border
    } else if palette.is_dark {
        ColorF::rgba(1.0, 1.0, 1.0, 0.18)
    } else {
        ColorF::rgba(15.0 / 255.0, 23.0 / 255.0, 42.0 / 255.0, 0.14)
    };
    fill_rounded_rect(rt, tip_rc, radius, bg_base);
    if !palette.is_high_contrast {
        fill_rounded_rect(rt, tip_rc, radius, palette.accent_soft_bg.with_alpha(0.18));
    }
    draw_rounded_rect(
        rt,
        tip_rc.inset(0.5, 0.5),
        (radius - 0.5).max(1.0),
        if palette.is_high_contrast {
            (1.5 * s).max(1.4)
        } else {
            (0.95 * s).max(0.9)
        },
        border_col,
    );

    let pad_x = 9.0 * s;
    let pad_y = if multiline { 6.0 * s } else { 4.5 * s };
    let kbd = shortcut.map(str::trim).filter(|k| !k.is_empty());
    let label_font_px = overlay_dpi_scaled_font_px(font_base_dip, s);
    let kbd_font_px = overlay_dpi_scaled_font_px(11.8, s);
    let fg_col = resolve_wcag_accessible_fg(palette.primary_text, bg_base, palette);

    let clip_rc = tip_rc.inset((pad_x * 0.4).min(tip_rc.width() * 0.2), 2.0 * s);
    unsafe {
        rt.PushAxisAlignedClip(&rect_f_to_d2d(clip_rc), D2D1_ANTIALIAS_MODE_PER_PRIMITIVE);
    }

    let mut reserved_kbd_w = 0.0f32;
    if let Some(k) = kbd
        && let Ok(kbd_fmt) = overlay_text_format_with_ellipsis(
            &gfx.dwrite_factory,
            None,
            kbd_font_px,
            TextWeight::SemiBold,
            TextAlign::Center,
            TextParaAlign::Center,
            false,
            false,
            i18n,
        )
    {
        let kw = measure_text_width_dip(&gfx.dwrite_factory, k, &kbd_fmt);
        let min_pill_w = 20.0 * s;
        let max_pill_w = (tip_rc.width() - pad_x * 2.0).max(min_pill_w);
        let pill_w = (kw + 11.0 * s).clamp(min_pill_w, max_pill_w);
        let min_pill_h = 18.0 * s;
        let max_pill_h = (tip_rc.height() - 4.0 * s).max(min_pill_h);
        let pill_h = (kbd_font_px + 5.0 * s).clamp(min_pill_h, max_pill_h);
        let pill_ltr = RectF::from_xywh(
            tip_rc.right - pad_x - pill_w,
            tip_rc.top + (tip_rc.height() - pill_h) * 0.5,
            pill_w,
            pill_h,
        );
        let pill_rc = rtl_rect(tip_rc, pill_ltr, is_rtl);
        let kbg = if palette.is_high_contrast {
            palette.chip_bg
        } else if palette.is_dark {
            ColorF::from_hex(0x373B46, 1.0)
        } else {
            ColorF::rgb_u8(241, 245, 249, 1.0)
        };
        let krim = if palette.is_high_contrast {
            palette.accent_border
        } else if palette.is_dark {
            ColorF::rgba(1.0, 1.0, 1.0, 0.20)
        } else {
            ColorF::rgba(15.0 / 255.0, 23.0 / 255.0, 42.0 / 255.0, 0.16)
        };
        let kfg = resolve_wcag_accessible_fg(palette.primary_text, kbg, palette);
        fill_rounded_rect(rt, pill_rc, 4.5 * s, kbg);
        draw_rounded_rect(
            rt,
            pill_rc.inset(0.4, 0.4),
            (4.5 * s - 0.4).max(1.0),
            (0.85 * s).max(0.8),
            krim,
        );
        draw_dwrite_text(rt, k, &kbd_fmt, pill_rc, kfg);
        reserved_kbd_w = pill_w + 7.0 * s;
    }

    let trimmed_lbl = label.trim();
    if !trimmed_lbl.is_empty()
        && let Ok(lbl_fmt) = overlay_text_format(
            &gfx.dwrite_factory,
            None,
            label_font_px,
            TextWeight::Medium,
            TextAlign::Leading,
            if multiline {
                TextParaAlign::Near
            } else {
                TextParaAlign::Center
            },
            multiline,
            i18n,
        )
    {
        let lbl_w = (tip_rc.width() - pad_x * 2.0 - reserved_kbd_w).max(12.0 * s);
        let lbl_ltr = RectF::new(
            tip_rc.left + pad_x,
            tip_rc.top + if multiline { pad_y } else { 0.0 },
            (tip_rc.left + pad_x + lbl_w).min(tip_rc.right - pad_x),
            tip_rc.bottom - if multiline { pad_y } else { 0.0 },
        );
        let lbl_rc = rtl_rect(tip_rc, lbl_ltr, is_rtl);
        draw_dwrite_text(rt, trimmed_lbl, &lbl_fmt, lbl_rc, fg_col);
    }

    unsafe {
        rt.PopAxisAlignedClip();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;
    use t3k_i18n::UiLanguage;
    use windows::Win32::Graphics::DirectWrite::{
        DWRITE_READING_DIRECTION_LEFT_TO_RIGHT, DWRITE_READING_DIRECTION_RIGHT_TO_LEFT,
    };

    fn test_i18n(lang: UiLanguage) -> OverlayI18n {
        let cat = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .parent()
            .and_then(|p| p.parent())
            .map(|root| root.join("resources").join("locales").join("native"));
        OverlayI18n::with_dirs(cat, None, lang)
    }

    #[test]
    fn overlay_effective_scale_delegates_to_ssot_and_stays_in_valid_bounds() {
        let scale = overlay_effective_scale(None);
        assert!(scale.is_finite() && (0.85..=6.0).contains(&scale));
        let pt_scale = overlay_effective_scale_for_point((100, 100));
        assert!(pt_scale.is_finite() && (0.85..=6.0).contains(&pt_scale));
    }

    #[test]
    fn overlay_text_format_enforces_font_floor_weight_locale_and_rtl() {
        let gfx = SharedGraphics::new().expect("SharedGraphics::new");
        let ar = test_i18n(UiLanguage::ArSA);
        let fmt_ar = overlay_text_format(
            &gfx.dwrite_factory,
            None,
            6.0, // intentionally below 11.8px floor
            TextWeight::Medium,
            TextAlign::Leading,
            TextParaAlign::Center,
            false,
            &ar,
        )
        .expect("ar format");

        unsafe {
            assert!(
                fmt_ar.GetFontSize() >= MIN_ACCESSIBLE_FONT_PX,
                "font floor violated: {}",
                fmt_ar.GetFontSize()
            );
            assert_eq!(
                fmt_ar.GetReadingDirection(),
                DWRITE_READING_DIRECTION_RIGHT_TO_LEFT
            );
            let mut loc = [0u16; 32];
            fmt_ar.GetLocaleName(&mut loc).expect("locale name");
            let len = loc.iter().position(|&c| c == 0).unwrap_or(loc.len());
            assert!(
                String::from_utf16_lossy(&loc[..len]).eq_ignore_ascii_case("ar-SA"),
                "expected ar-SA locale"
            );
        }

        let zh = test_i18n(UiLanguage::ZhCN);
        let fmt_zh = overlay_text_format(
            &gfx.dwrite_factory,
            Some("NonExistentFont_FallbackCheck"),
            13.0,
            TextWeight::SemiBold,
            TextAlign::Leading,
            TextParaAlign::Near,
            true,
            &zh,
        )
        .expect("zh wrapped format");
        unsafe {
            assert_eq!(
                fmt_zh.GetReadingDirection(),
                DWRITE_READING_DIRECTION_LEFT_TO_RIGHT
            );
            assert!(fmt_zh.GetFontSize() >= 13.0);
        }
    }

    #[test]
    fn clamp_popup_rect_supports_negative_multi_monitor_and_edge_flipping() {
        // 左侧副屏负坐标工作区 [-1920, 0, 0, 1080]
        let left_work = RectI::new(-1920, 0, 0, 1040);
        let cursor = (-60, 1010);
        let placed = place_popup_near_cursor(cursor, (240, 180), (12, 16), left_work, 12);
        assert!(placed.left >= left_work.left + 12);
        assert!(placed.right <= left_work.right - 12);
        assert!(placed.top >= left_work.top + 12);
        assert!(placed.bottom <= left_work.bottom - 12);
        // 靠近底边应向上翻转至光标上方
        assert!(placed.bottom <= cursor.1);

        // 顶部副屏负 Y 坐标 [0, -1440, 2560, -40]
        let top_work = RectI::new(0, -1440, 2560, -40);
        let top_anchor = RectI::from_xywh(100, -1430, 80, 20);
        let desired_above = RectI::from_xywh(100, -1520, 220, 80);
        let flipped_down = clamp_popup_rect_to_work_area(desired_above, Some(top_anchor), top_work, 8);
        assert!(flipped_down.top >= top_anchor.bottom);
        assert!(flipped_down.bottom <= top_work.bottom - 8);
    }

    #[test]
    fn rtl_mirror_and_five_material_glass_cards_and_buttons_render_cleanly() {
        let container = RectF::from_xywh(20.0, 10.0, 200.0, 40.0);
        let child = RectF::from_xywh(30.0, 16.0, 24.0, 24.0);
        let mirrored = rtl_rect(container, child, true);
        assert!((mirrored.left - 186.0).abs() < 1e-4);
        assert_eq!(rtl_rect(container, child, false), child);

        let gfx = SharedGraphics::new().expect("SharedGraphics::new");
        let i18n = test_i18n(UiLanguage::ZhCN);
        let i18n_ar = test_i18n(UiLanguage::ArSA);

        let img = crate::visual_snapshot::render_d2d_offscreen_premul(&gfx, 520, 320, |rt| {
            for (idx, &mat) in SurfaceMaterial::ALL.iter().enumerate() {
                let pal = ThemePalette::resolve_for_state(idx % 2 == 1, false, mat, "blue");
                let card = RectF::from_xywh(16.0 + (idx as f32) * 96.0, 20.0, 84.0, 100.0);
                draw_themed_window_card_d2d(
                    rt,
                    card,
                    12.0,
                    &pal,
                    FloatingOverlayStyle::Solid,
                    None,
                    true,
                );
            }

            let hc_pal = ThemePalette::resolve_for_state(true, true, SurfaceMaterial::Acrylic, "cyan");
            assert!(wcag_contrast_ratio(hc_pal.primary_text, hc_pal.panel_bg) >= WCAG_AAA_RATIO);
            let cap = RectF::from_xywh(20.0, 150.0, 480.0, 56.0);
            draw_glass_capsule_d2d(
                rt,
                cap,
                14.0,
                &hc_pal,
                FloatingOverlayStyle::Frosted,
                None,
                true,
            );

            draw_icon_pill_button_d2d(
                &gfx,
                rt,
                &IconPillButtonParams {
                    rect: RectF::from_xywh(32.0, 162.0, 140.0, 32.0),
                    radius: 8.0,
                    icon: Some(VectorIconId::ActionSwap),
                    label: Some("互换"),
                    hovered: true,
                    active: true,
                    ..Default::default()
                },
                &hc_pal,
                &i18n,
            );

            let light_pal = ThemePalette::resolve_for_state(false, false, SurfaceMaterial::Mica, "blue");
            draw_icon_pill_button_d2d(
                &gfx,
                rt,
                &IconPillButtonParams {
                    rect: RectF::from_xywh(184.0, 162.0, 140.0, 32.0),
                    radius: 8.0,
                    icon: Some(VectorIconId::ActionStarFilled),
                    label: Some("تبديل"),
                    hovered: false,
                    active: false,
                    ..Default::default()
                },
                &light_pal,
                &i18n_ar,
            );

            draw_badge_pill_d2d(
                &gfx,
                rt,
                RectF::from_xywh(336.0, 166.0, 52.0, 24.0),
                6.0,
                "×3",
                light_pal.accent_soft_bg,
                Some(light_pal.accent_border),
                light_pal.accent_text,
                12.0,
                &i18n,
            );
        })
        .expect("render offscreen shared_ui");

        assert_eq!((img.width(), img.height()), (520, 320));
    }

    #[test]
    fn icon_pill_button_does_not_truncate_label_with_generous_width() {
        use windows::Win32::Graphics::DirectWrite::DWRITE_LINE_METRICS;

        let gfx = SharedGraphics::new().expect("SharedGraphics::new");
        let i18n_zh = test_i18n(UiLanguage::ZhCN);
        let fmt = overlay_text_format(
            &gfx.dwrite_factory,
            None,
            11.8,
            TextWeight::Medium,
            TextAlign::Leading,
            TextParaAlign::Center,
            false,
            &i18n_zh,
        )
        .expect("zh format");

        let label = "系统关键进程(受保护)";
        let pill_rect = RectF::from_xywh(560.0, 200.0, 238.0, 30.0);
        let raw_w = measure_text_width_dip(&gfx.dwrite_factory, label, &fmt);
        let (icon_rc, text_rc) =
            compute_icon_pill_icon_and_text_rects(pill_rect, 13.0, raw_w, false);

        assert!(icon_rc.left > pill_rect.left + 8.0);
        assert!(text_rc.width() > raw_w + 10.0, "text_rc should retain generous spare width");
        assert!(text_rc.right <= pill_rect.right - 8.0 + 1e-4);

        let layout = create_dwrite_layout(
            &gfx.dwrite_factory,
            label,
            &fmt,
            text_rc.width(),
            text_rc.height(),
        )
        .expect("layout");
        let mut line_metrics = [DWRITE_LINE_METRICS::default(); 2];
        let mut line_count = 0u32;
        unsafe {
            layout
                .GetLineMetrics(Some(&mut line_metrics), &mut line_count)
                .expect("GetLineMetrics");
        }
        assert_eq!(line_count, 1);
        assert!(
            !line_metrics[0].isTrimmed.as_bool(),
            "label '{}' must not be trimmed inside 238px pill (text_rc.width={}, raw_w={})",
            label,
            text_rc.width(),
            raw_w
        );

        let (icon_rtl, text_rtl) =
            compute_icon_pill_icon_and_text_rects(pill_rect, 13.0, raw_w, true);
        assert!(text_rtl.right <= icon_rtl.left - 6.0 + 1e-4);
        assert!(text_rtl.width() > raw_w + 10.0);
    }

    #[test]
    fn overlay_dpi_scaled_font_px_scales_with_dpi_and_respects_floor() {
        let base_1x = overlay_dpi_scaled_font_px(12.0, 1.0);
        let base_2x = overlay_dpi_scaled_font_px(12.0, 2.0);
        assert!(base_1x >= MIN_ACCESSIBLE_FONT_PX);
        assert!((base_2x - base_1x * 2.0).abs() < 1e-3);
        assert!(overlay_dpi_scaled_font_px(8.0, 0.5) >= MIN_ACCESSIBLE_FONT_PX);
        assert!(overlay_dpi_scaled_font_px(12.0, f32::NAN) >= MIN_ACCESSIBLE_FONT_PX);
    }

    #[test]
    fn floating_tooltip_splits_shortcuts_flips_on_edge_and_scales_at_high_dpi() {
        assert_eq!(split_tooltip_shortcut("即搜即跳 (Ctrl+G)"), ("即搜即跳", Some("Ctrl+G")));
        assert_eq!(split_tooltip_shortcut("关闭 (Esc)"), ("关闭", Some("Esc")));
        assert_eq!(split_tooltip_shortcut("重新扫描 (F5)"), ("重新扫描", Some("F5")));
        assert_eq!(
            split_tooltip_shortcut("最近使用的文件夹（展开菜单）"),
            ("最近使用的文件夹（展开菜单）", None)
        );
        assert_eq!(
            split_tooltip_shortcut("Edge Translate (Free)"),
            ("Edge Translate (Free)", None)
        );

        let bounds = RectF::new(10.0, 10.0, 410.0, 210.0);
        let top_anchor = RectF::from_xywh(360.0, 12.0, 32.0, 26.0);
        let placed = compute_floating_tooltip_rect(120.0, 28.0, top_anchor, bounds, 6.0, true);
        // 顶部空间不足时自动翻转至锚点下方，并严格钳位在右边界内防裁切
        assert!(placed.top >= top_anchor.bottom);
        assert!(placed.right <= bounds.right + 1e-3);
        assert!(placed.left >= bounds.left - 1e-3);

        let gfx = SharedGraphics::new().expect("SharedGraphics::new");
        let i18n = test_i18n(UiLanguage::ZhCN);
        let (w1, h1) =
            measure_floating_tooltip_d2d(&gfx, "即搜即跳", Some("Ctrl+G"), 1.0, 11.8, false, 320.0, &i18n)
                .expect("1x tooltip");
        let (w2, h2) =
            measure_floating_tooltip_d2d(&gfx, "即搜即跳", Some("Ctrl+G"), 2.0, 11.8, false, 320.0, &i18n)
                .expect("2x tooltip");
        assert!(w2 > w1 * 1.7, "200% DPI tooltip width {w2} should scale cleanly vs {w1}");
        assert!(h2 > h1 * 1.7, "200% DPI tooltip height {h2} should scale cleanly vs {h1}");
    }
}

//! 截图序号徽章单一事实源样式、度量与视觉规范 (SSOT)。
//!
//! 1:1 对齐 C++ 稳定基线 `NumberBadgeMetrics.h` / `MarkupEngineEffects.cpp` / `CaptureRenderer.cpp`，
//! 供 D2D 实时预览、幽灵光标预览、CPU 离线栅格化、命中检测与缩放控制柄五路 100% 共用，
//! 彻底消除预览与导出视觉分叉、双乘 DPI 放大以及隐藏序号残留边框/阴影等缺陷。
//!
//! 版权声明: Copyright (c) 2026 Yy1 (yuan278501381) & Tools3000 contributors. GPL-3.0 License.

use crate::types::{MarkupColor, MarkupElement, NumberBadgeShape, NumberFormat};

/// 序号徽章基准半径（逻辑像素，96 DPI 1.00x 时直径 30px）。
pub const NUMBER_BADGE_BASE_RADIUS_PX: f32 = 15.0;
/// 序号徽章最小缩放倍率（对应约 6px 极小纯色圆点）。
pub const NUMBER_BADGE_MIN_SCALE: f32 = 0.20;
/// 序号徽章最大缩放倍率。
pub const NUMBER_BADGE_MAX_SCALE: f32 = 3.00;
/// 选区内悬停「下一序号幽灵光标」默认透明度（对齐 C++ `kNumberGhostCursorOpacity`）。
pub const NUMBER_GHOST_CURSOR_OPACITY: f32 = 0.72;
/// 实心徽章判定为亮色底的感知亮度阈值（超出则内环与文字切为深靛色，保障对比度）。
pub const NUMBER_BADGE_BRIGHT_LUMA_THRESHOLD: f32 = 0.72;
/// 实心有序号徽章柔和投影 Alpha（0..255）。
pub const NUMBER_BADGE_SHADOW_ALPHA: f32 = 95.0;
/// 实心有序号徽章柔和投影水平偏移（乘以 `eff_scale`）。
pub const NUMBER_BADGE_SHADOW_OFFSET_X: f32 = 1.5;
/// 实心有序号徽章柔和投影垂直偏移（乘以 `eff_scale`）。
pub const NUMBER_BADGE_SHADOW_OFFSET_Y: f32 = 2.5;
/// 实心有序号徽章暗/中色底内环白边 Alpha（0..255）。
pub const NUMBER_BADGE_RING_LIGHT_ALPHA: f32 = 220.0;
/// 实心有序号徽章亮色底内环深边 Alpha（0..255）。
pub const NUMBER_BADGE_RING_DARK_ALPHA: f32 = 75.0;
/// 实心有序号徽章内环向内缩进基数（乘以 `eff_scale`，在外缘保留主题色边框，形成边框与填充间的清晰间隙）。
pub const NUMBER_BADGE_INNER_RING_INSET: f32 = 1.0;
/// 圆形实心徽章内环描边宽度基数（乘以 `eff_scale`）。
pub const NUMBER_BADGE_CIRCLE_RING_WIDTH: f32 = 1.5;
/// 圆角方形实心徽章内环描边宽度基数（乘以 `eff_scale`）。
pub const NUMBER_BADGE_SQUARE_RING_WIDTH: f32 = 1.2;
/// 圆角方形徽章角半径基数（乘以 `eff_scale`）。
pub const NUMBER_BADGE_SQUARE_CORNER_RADIUS: f32 = 6.5;
/// 空心徽章外环描边宽度基数（乘以 `eff_scale`）。
pub const NUMBER_BADGE_HOLLOW_STROKE_FACTOR: f32 = 2.2;
/// 引出箭头线宽基数（乘以 `eff_scale`）。
pub const NUMBER_BADGE_LEADER_STROKE_FACTOR: f32 = 2.2;

/// 序号尺寸 11 档精细预设（支持从 0.20x 小圆点到 3.00x 大徽章平滑滚轮步进）。
pub const NUMBER_BADGE_SIZE_PRESETS: [f32; 11] = [
    0.20, 0.35, 0.50, 0.70, 0.84, 1.00, 1.25, 1.50, 2.00, 2.50, 3.00,
];

/// 序号徽章实心/透明空心与隐藏文字样式策略单一事实源。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct NumberBadgeRenderStyle {
    /// 实心模式填充主色；空心模式恒为 `false`（100% 透明中空）。
    pub fill_interior: bool,
    /// 空心模式严禁填充任何内部白底/深底（恒为 `false`，直接透出底图）。
    pub fill_hollow_backdrop: bool,
    /// 仅实心且显示编号时绘制柔和投影；隐藏编号纯圆点/方点与空心模式均关闭。
    pub draw_solid_shadow: bool,
    /// 仅实心且显示编号时绘制精致内高光间隙环；隐藏编号纯圆点/方点与空心模式均关闭。
    pub draw_solid_inner_ring: bool,
    /// 空心模式绘制纯矢量彩色外环。
    pub draw_hollow_outline: bool,
}

/// 解析序号徽章渲染样式策略：
/// - 实心 + 显示序号：主色实心填充 + 柔和投影 + 精致内高光间隙环（形成外边框、间隙、内填充层次）；
/// - 实心 + 隐藏序号：纯色圆点/圆角方点，关闭投影与内高光间隙环（无边框）；
/// - 空心（无论是否隐藏序号）：100% 透明中空，仅绘制主色矢量外环。
#[inline]
pub const fn resolve_number_badge_render_style(
    fill_badge: bool,
    hide_label: bool,
) -> NumberBadgeRenderStyle {
    let draw_chrome = !hide_label;
    NumberBadgeRenderStyle {
        fill_interior: fill_badge,
        fill_hollow_backdrop: false,
        draw_solid_shadow: fill_badge && draw_chrome,
        draw_solid_inner_ring: fill_badge && draw_chrome,
        draw_hollow_outline: !fill_badge,
    }
}

/// 计算不含 DPI 的纯序号缩放系数：若显式指定 `explicit_scale > 0` 则优先使用，
/// 否则向后兼容旧整数 `thickness` 线性映射。
#[inline]
pub fn resolve_number_size_scale(thickness: f32, explicit_scale: f32) -> f32 {
    if explicit_scale > 0.0 {
        return explicit_scale.clamp(NUMBER_BADGE_MIN_SCALE, NUMBER_BADGE_MAX_SCALE);
    }
    let thick = if thickness > 0.0 { thickness } else { 2.0 };
    (0.76 + thick * 0.08).clamp(0.80, NUMBER_BADGE_MAX_SCALE)
}

/// 在 11 档精细预设上步进一档（支持任意连续缩放值自动吸附最近邻档位）。
#[inline]
pub fn step_number_size_scale(current_scale: f32, delta: i32) -> f32 {
    let clamped = current_scale.clamp(NUMBER_BADGE_MIN_SCALE, NUMBER_BADGE_MAX_SCALE);
    if delta == 0 {
        return clamped;
    }
    let mut nearest_idx = 0usize;
    let mut best_dist = (clamped - NUMBER_BADGE_SIZE_PRESETS[0]).abs();
    for (i, &preset) in NUMBER_BADGE_SIZE_PRESETS.iter().enumerate().skip(1) {
        let d = (clamped - preset).abs();
        if d < best_dist {
            best_dist = d;
            nearest_idx = i;
        }
    }
    let next_idx = if delta > 0 {
        (nearest_idx + 1).min(NUMBER_BADGE_SIZE_PRESETS.len() - 1)
    } else {
        nearest_idx.saturating_sub(1)
    };
    NUMBER_BADGE_SIZE_PRESETS[next_idx]
}

/// 空心描边自适应线宽：避免 `0.20x` 小圆点下固定粗环堵死成实心。
#[inline]
pub fn resolve_number_hollow_stroke_width(eff_scale: f32, hide_label: bool) -> f32 {
    let safe = if eff_scale > 0.0 { eff_scale } else { 1.0 };
    let base = NUMBER_BADGE_HOLLOW_STROKE_FACTOR * safe;
    if !hide_label {
        base
    } else {
        base.max(1.0)
    }
}

/// 计算 BT.601 感知亮度（0.0..=1.0），与 C++ `MarkupEngineEffects.cpp` 保持 1:1 一致。
#[inline]
pub fn compute_badge_color_luminance(color: MarkupColor) -> f32 {
    (0.299 * color.r as f32 + 0.587 * color.g as f32 + 0.114 * color.b as f32) / 255.0
}

/// 序号徽章完整视觉与几何渲染规格（D2D 实时预览、幽灵光标、CPU 导出、命中框全链路单一事实源）。
#[derive(Debug, Clone, PartialEq)]
pub struct NumberBadgeVisualSpec {
    /// 综合缩放系数（`size_scale * dpi_scale`，已含单次 DPI）。
    pub eff_scale: f32,
    /// 徽章基准半径（物理像素）。
    pub radius: f32,
    /// 徽章半宽（多字符胶囊会自动延展）。
    pub half_w: f32,
    /// 徽章半高（等于 `radius`）。
    pub half_h: f32,
    /// 徽章圆角半径（圆形胶囊等于 `half_h`，圆角方形对齐 `min(6.5 * eff_scale, box_h * 0.45)`）。
    pub corner_r: f32,
    /// 是否圆角方形（`false` 表示圆形或跑道形胶囊）。
    pub is_rounded_square: bool,
    /// 样式开关策略（由 `resolve_number_badge_render_style` 产生）。
    pub style: NumberBadgeRenderStyle,
    /// 显示文本（`hide_number_label == true` 时为空字符串）。
    pub label: String,
    /// 推荐字体家族（中文序号优先 `Microsoft YaHei UI`，其余 `Segoe UI`）。
    pub font_family: &'static str,
    /// 逻辑绘制字号（已乘 `eff_scale`）。
    pub font_size: f32,
    /// 柔和投影偏移 `(dx, dy)`。
    pub shadow_offset: (f32, f32),
    /// 柔和投影颜色（已乘元素整体透明度 `eff_alpha`）。
    pub shadow_color: MarkupColor,
    /// 实心内高光间隙环向内缩进量（外沿保留主题色边缘 + 投影，内侧形成清晰白/深间隙环）。
    pub inner_ring_inset: f32,
    /// 实心内高光间隙环描边宽度。
    pub inner_ring_stroke_width: f32,
    /// 实心内高光间隙环颜色（暗底亮白 / 亮底深灰，均乘 `eff_alpha`）。
    pub inner_ring_color: MarkupColor,
    /// 空心外环描边宽度。
    pub hollow_stroke_width: f32,
    /// 空心外环向内缩进量（`hollow_stroke_width * 0.5`，保证外轮廓严格贴合外框）。
    pub hollow_inset: f32,
    /// 序号文字颜色（已乘 `eff_alpha`）。
    pub label_color: MarkupColor,
    /// 文本光学水平微调（阿拉伯数字 `1` 微向左校准视觉重心）。
    pub optical_offset_x: f32,
    /// 文本光学垂直微调。
    pub optical_offset_y: f32,
    /// 引出箭头杆身线宽（跟随徽章缩放）。
    pub leader_stroke_width: f32,
}

/// 仅凭图元参数计算序号文字排版字号与字体家族（供调用方在构造最终 `NumberBadgeVisualSpec` 前做真字体宽度测量）。
pub fn resolve_number_badge_typography(elem: &MarkupElement) -> (String, &'static str, f32) {
    let eff_scale = elem.effective_number_scale();
    let label = if elem.hide_number_label {
        String::new()
    } else {
        elem.number_format.format_value(elem.number_value)
    };
    let char_len = label.chars().count();
    let prefer_cjk = elem.number_format == NumberFormat::Chinese;
    let base_em = if prefer_cjk {
        if char_len >= 3 {
            12.0
        } else if char_len == 2 {
            13.2
        } else {
            15.0
        }
    } else if char_len >= 4 {
        12.0
    } else if char_len == 3 {
        12.5
    } else if char_len == 2 {
        13.8
    } else {
        16.0
    };
    let font_family = if prefer_cjk {
        "Microsoft YaHei UI"
    } else {
        "Segoe UI"
    };
    let font_size = (base_em * eff_scale).max(4.0);
    (label, font_family, font_size)
}

/// 解析序号徽章完整视觉与几何渲染规格。
///
/// - `measured_text_width`：若调用方已用 DirectWrite 测出真实文本宽度则传入 `Some(w)`，
///   确保 D2D 实时预览与 CPU 导出胶囊宽度亚像素级一致；
///   若在纯几何上下文（如 `hit_test` / 选中外环）调用则传 `None`，自动采用与 C++ 同源的字符宽度估算。
pub fn resolve_number_badge_visual_spec(
    elem: &MarkupElement,
    measured_text_width: Option<f32>,
) -> NumberBadgeVisualSpec {
    let eff_scale = elem.effective_number_scale();
    let radius = (NUMBER_BADGE_BASE_RADIUS_PX * eff_scale).max(1.0);
    let (label, font_family, font_size) = resolve_number_badge_typography(elem);
    let char_len = label.chars().count();
    let is_rounded_square = elem.number_shape == NumberBadgeShape::RoundedSquare;

    let text_w = match measured_text_width {
        Some(w) if !label.is_empty() => w.max(0.0),
        _ if label.is_empty() => 0.0,
        _ => {
            let per_char = if elem.number_format == NumberFormat::Chinese {
                12.2
            } else {
                8.2
            };
            char_len as f32 * per_char * eff_scale
        }
    };

    let box_h = radius * 2.0;
    let box_w = if label.is_empty() {
        box_h
    } else if is_rounded_square {
        if char_len >= 2 || text_w > box_h - 10.0 * eff_scale {
            box_h.max((text_w + 14.0 * eff_scale).ceil())
        } else {
            box_h
        }
    } else if char_len >= 4 || text_w > box_h - 6.0 * eff_scale {
        box_h.max((text_w + 12.0 * eff_scale).ceil())
    } else {
        box_h
    };
    let half_w = box_w * 0.5;
    let half_h = box_h * 0.5;
    let corner_r = if is_rounded_square {
        (NUMBER_BADGE_SQUARE_CORNER_RADIUS * eff_scale).min(box_h * 0.45)
    } else {
        half_h
    };

    let style = resolve_number_badge_render_style(elem.fill, elem.hide_number_label);
    let lum = compute_badge_color_luminance(elem.color);
    let is_bright = lum > NUMBER_BADGE_BRIGHT_LUMA_THRESHOLD;
    let eff_alpha = (elem.color.a as f32 / 255.0).clamp(0.0, 1.0);

    let shadow_alpha = (NUMBER_BADGE_SHADOW_ALPHA * eff_alpha).round().clamp(0.0, 255.0) as u8;
    let shadow_color = MarkupColor::rgba(0, 0, 0, shadow_alpha);
    let shadow_offset = (
        NUMBER_BADGE_SHADOW_OFFSET_X * eff_scale,
        NUMBER_BADGE_SHADOW_OFFSET_Y * eff_scale,
    );

    let inner_ring_inset = (NUMBER_BADGE_INNER_RING_INSET * eff_scale).min(half_h * 0.35);
    let raw_ring_w = if is_rounded_square {
        NUMBER_BADGE_SQUARE_RING_WIDTH * eff_scale
    } else {
        NUMBER_BADGE_CIRCLE_RING_WIDTH * eff_scale
    };
    let inner_ring_stroke_width = raw_ring_w.clamp(0.8, (half_h * 0.45).max(0.8));
    let inner_ring_color = if is_bright {
        let a = (NUMBER_BADGE_RING_DARK_ALPHA * eff_alpha)
            .round()
            .clamp(0.0, 255.0) as u8;
        MarkupColor::rgba(15, 23, 42, a)
    } else {
        let a = (NUMBER_BADGE_RING_LIGHT_ALPHA * eff_alpha)
            .round()
            .clamp(0.0, 255.0) as u8;
        MarkupColor::rgba(255, 255, 255, a)
    };

    let hollow_stroke_width = resolve_number_hollow_stroke_width(eff_scale, elem.hide_number_label);
    let hollow_inset = (hollow_stroke_width * 0.5).min(half_h * 0.48);

    let label_color = if elem.fill {
        if is_bright {
            MarkupColor::rgba(15, 23, 42, elem.color.a)
        } else {
            MarkupColor::rgba(255, 255, 255, elem.color.a)
        }
    } else {
        elem.color
    };

    let optical_offset_x = if elem.number_format == NumberFormat::Arabic && elem.number_value == 1 {
        -0.35 * eff_scale
    } else {
        0.0
    };
    let optical_offset_y = -0.25 * eff_scale;
    let leader_stroke_width = (NUMBER_BADGE_LEADER_STROKE_FACTOR * eff_scale).max(2.0);

    NumberBadgeVisualSpec {
        eff_scale,
        radius,
        half_w,
        half_h,
        corner_r,
        is_rounded_square,
        style,
        label,
        font_family,
        font_size,
        shadow_offset,
        shadow_color,
        inner_ring_inset,
        inner_ring_stroke_width,
        inner_ring_color,
        hollow_stroke_width,
        hollow_inset,
        label_color,
        optical_offset_x,
        optical_offset_y,
        leader_stroke_width,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::types::{MarkupTool, PointI};

    #[test]
    fn render_style_truth_table_matches_cpp_ssot() {
        // 1. 实心 + 显示序号：启用填充、柔和投影、精致内高光间隙环
        let solid_labeled = resolve_number_badge_render_style(true, false);
        assert!(solid_labeled.fill_interior);
        assert!(!solid_labeled.fill_hollow_backdrop);
        assert!(solid_labeled.draw_solid_shadow);
        assert!(solid_labeled.draw_solid_inner_ring);
        assert!(!solid_labeled.draw_hollow_outline);

        // 2. 实心 + 隐藏序号：纯色圆点/方点，严禁绘制投影与内环边框
        let solid_hidden = resolve_number_badge_render_style(true, true);
        assert!(solid_hidden.fill_interior);
        assert!(!solid_hidden.fill_hollow_backdrop);
        assert!(!solid_hidden.draw_solid_shadow);
        assert!(!solid_hidden.draw_solid_inner_ring);
        assert!(!solid_hidden.draw_hollow_outline);

        // 3. 空心 + 显示序号：100% 透明中空，仅绘制彩色矢量外环
        let hollow_labeled = resolve_number_badge_render_style(false, false);
        assert!(!hollow_labeled.fill_interior);
        assert!(!hollow_labeled.fill_hollow_backdrop);
        assert!(!hollow_labeled.draw_solid_shadow);
        assert!(!hollow_labeled.draw_solid_inner_ring);
        assert!(hollow_labeled.draw_hollow_outline);

        // 4. 空心 + 隐藏序号：100% 透明中空，仅绘制彩色矢量外环
        let hollow_hidden = resolve_number_badge_render_style(false, true);
        assert!(!hollow_hidden.fill_interior);
        assert!(!hollow_hidden.fill_hollow_backdrop);
        assert!(!hollow_hidden.draw_solid_shadow);
        assert!(!hollow_hidden.draw_solid_inner_ring);
        assert!(hollow_hidden.draw_hollow_outline);
    }

    #[test]
    fn visual_spec_applies_dpi_exactly_once_and_scales_alpha() {
        let mut elem = MarkupElement::new(1, MarkupTool::Number);
        elem.start_pt = PointI::new(100, 100);
        elem.dpi_scale = 2.0;
        elem.number_size_scale = 1.0;
        elem.color = MarkupColor::rgba(239, 68, 68, 184); // 幽灵半透明红
        elem.fill = true;
        elem.hide_number_label = false;
        elem.number_shape = NumberBadgeShape::Circle;

        let spec = resolve_number_badge_visual_spec(&elem, None);
        assert!((spec.eff_scale - 2.0).abs() < 1e-4, "eff_scale must apply dpi once");
        assert!((spec.radius - 30.0).abs() < 1e-4, "radius must be 15 * 2.0 = 30.0, not 60.0");
        assert!((spec.half_h - 30.0).abs() < 1e-4);
        assert!(spec.style.draw_solid_inner_ring);
        assert!(spec.style.draw_solid_shadow);
        // 内环半透明叠加必须跟随元素透明度衰减，而非满不透明
        assert!(spec.inner_ring_color.a < 180 && spec.inner_ring_color.a > 140);
        assert!(spec.shadow_color.a < 80 && spec.shadow_color.a > 55);
        assert_eq!(spec.label_color.a, 184);
    }

    #[test]
    fn visual_spec_bright_fill_uses_dark_ring_and_dark_text() {
        let mut elem = MarkupElement::new(2, MarkupTool::Number);
        elem.dpi_scale = 1.0;
        elem.number_size_scale = 1.0;
        elem.color = MarkupColor::rgba(254, 240, 138, 255); // 高亮浅黄
        elem.fill = true;
        elem.hide_number_label = false;
        elem.number_shape = NumberBadgeShape::RoundedSquare;

        let spec = resolve_number_badge_visual_spec(&elem, None);
        assert_eq!(spec.inner_ring_color, MarkupColor::rgba(15, 23, 42, 75));
        assert_eq!(spec.label_color, MarkupColor::rgba(15, 23, 42, 255));
        assert!((spec.corner_r - 6.5).abs() < 1e-4);
        assert!((spec.inner_ring_inset - 1.0).abs() < 1e-4);
    }

    #[test]
    fn step_number_size_scale_traverses_presets_cleanly() {
        assert!((step_number_size_scale(1.0, 1) - 1.25).abs() < 1e-4);
        assert!((step_number_size_scale(1.0, -1) - 0.84).abs() < 1e-4);
        assert!((step_number_size_scale(0.20, -1) - 0.20).abs() < 1e-4);
        assert!((step_number_size_scale(3.00, 1) - 3.00).abs() < 1e-4);
    }

    #[test]
    fn hit_test_and_handle_drag_do_not_double_apply_dpi_on_high_dpi() {
        let mut elem = MarkupElement::new(9, MarkupTool::Number);
        elem.start_pt = PointI::new(200, 200);
        elem.end_pt = elem.start_pt;
        elem.dpi_scale = 2.0;
        elem.thickness = 3.0; // default size_scale = 0.76 + 3 * 0.08 = 1.00
        elem.number_size_scale = 0.0;
        elem.number_shape = NumberBadgeShape::Circle;
        elem.number_value = 1;

        let (hw, hh) = crate::hit_test::compute_number_badge_half_extents(&elem);
        assert!((hw - 30.0).abs() < 0.5, "expected 30px at dpi=2.0, got {hw}");
        assert!((hh - 30.0).abs() < 0.5, "expected 30px at dpi=2.0, got {hh}");

        // 沿右上 45° 小位移 (dx=1, dy=-1) 拖拽缩放柄：缩放倍率从 1.0 微增至 ~1.05，绝不得因 dpi=2.0 跳变到 2.0x
        let dragged = crate::handle_drag::apply_element_drag_handle(
            &elem,
            crate::SelectionHandle::RightTop,
            1,
            -1,
        );
        assert!(
            dragged.number_size_scale > 1.0 && dragged.number_size_scale < 1.15,
            "small drag must gently scale from ~1.0 without dpi jump, got {}",
            dragged.number_size_scale
        );
    }
}
